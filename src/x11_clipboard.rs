//! The system clipboard on X11: carries the files of a `Board` to and from it.
//!
//! The twin of `x11_dnd` for the `CLIPBOARD` selection, on a connection, a
//! thread and a hidden window of its own. That thread is the only one to talk to
//! the X server. Others only make the payloads asked for (a portal kind waits
//! for the session bus) and hand them back to it.
//!
//! XFIXES tells every change of owner, and the frames hear of another app's at
//! once, as `Reading`, before it is asked anything. Its list is read into a
//! window made for that one read, so whatever comes late for an older owner
//! finds no window. Lumen's own list is served on request while its window owns
//! the selection. An order that acts only on what is still up is checked and
//! carried out with the server grabbed, so no app takes the selection between.

use std::os::fd::AsRawFd;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use eframe::egui;
use raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
use x11rb::connection::{Connection, RequestConnection};
use x11rb::protocol::Event;
use x11rb::protocol::xfixes::{self, ConnectionExt as _, SelectionEventMask};
use x11rb::protocol::xproto::{
    self, AtomEnum, ChangeWindowAttributesAux, ConnectionExt as _, CreateWindowAux, EventMask, PropMode, Property, WindowClass,
};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

use crate::clipboard::{Board, Clip, Content, Order, Whose};
use crate::file_clip::{self, GNOME_FILES};
use crate::fs::transfer::Mode;
use crate::portal::Transfer;
use crate::wayland_dnd::{OFFERED, parse_uri_list, payload_for};
use crate::x11_dnd::{Slot, Wake, fits, targets_for, wait};

x11rb::atom_manager! {
    Atoms: AtomsCookie {
        CLIPBOARD,
        TARGETS,
        TIMESTAMP,
        MULTIPLE,
        ATOM_PAIR,
        INCR,
        LUMEN_CLIP,
        LUMEN_TIME,
        URI_LIST: b"text/uri-list",
        GNOME: GNOME_FILES.as_bytes(),
    }
}

/// How long an owner has to hand its list over, and a requestor to take each
/// piece of ours.
const LIST_TIMEOUT: Duration = Duration::from_secs(5);
/// The most of a list that is read, as for a drop.
const MAX_LIST: usize = 4 << 20;
/// How often the thread looks for orders when nothing can wake it.
const TICK: Duration = Duration::from_millis(50);
/// The longest `poll` can wait: with nothing due the thread blocks.
const IDLE: Duration = Duration::from_millis(i32::MAX as u64);
/// How many requests have a payload in the making at once: an app may ask for
/// every target it was offered in a row.
const MAX_SERVING: usize = 16;
/// The most conversions one `MULTIPLE` asks for.
const MAX_PAIRS: u32 = 32;
/// The most payloads going out in increments at once.
const MAX_SENDS: usize = 8;
/// The most of one increment.
const PIECE: usize = 256 << 10;

/// What the thread is started with.
struct Config {
    /// `None`: the session's own.
    display: Option<String>,
    limit: Duration,
    /// Lowers the most one property write carries, to try the increments.
    max_property: Option<usize>,
}

impl Default for Config {
    fn default() -> Config {
        Config { display: None, limit: LIST_TIMEOUT, max_property: None }
    }
}

/// What a conversion of the selection writes to the requestor's property.
struct Answer {
    kind: u32,
    format: u8,
    data: Vec<u8>,
}

impl Answer {
    fn words(kind: AtomEnum, words: &[u32]) -> Answer {
        Answer { kind: kind.into(), format: 32, data: words.iter().flat_map(|word| word.to_ne_bytes()).collect() }
    }
}

/// The targets the selection answers to.
struct Offer {
    targets: u32,
    timestamp: u32,
    multiple: u32,
    /// Each target that carries the files, and the kind whose payload it takes.
    kinds: Vec<(u32, &'static str)>,
}

impl Offer {
    /// The answer to `target` for the `clip` owned since `time`, or `None` to
    /// refuse. A portal kind blocks on the session bus.
    fn answer(&self, target: u32, clip: &Clip, time: u32, transfer: &Transfer) -> Option<Answer> {
        if target == self.targets {
            let mut list = vec![self.targets, self.timestamp, self.multiple];
            list.extend(self.kinds.iter().map(|(atom, _)| *atom));
            return Some(Answer::words(AtomEnum::ATOM, &list));
        }
        if target == self.timestamp {
            return Some(Answer::words(AtomEnum::INTEGER, &[time]));
        }
        let kind = self.kinds.iter().find(|(atom, _)| *atom == target)?.1;
        let data = if kind == GNOME_FILES { file_clip::encode(clip) } else { payload_for(kind, &clip.paths, transfer)? };
        Some(Answer { kind: target, format: 8, data })
    }
}

/// Whether server time `a` is before `b`: the clock wraps around.
fn earlier(a: u32, b: u32) -> bool {
    (a.wrapping_sub(b) as i32) < 0
}

/// Whether a change XFIXES told of (the `owner` it set and the time it was
/// `taken` at) is to be read, given the `current` owner: not `ours`, not our own
/// emptying of it at `cleared`, and not one a later change already replaced.
fn tells(owner: u32, taken: u32, current: u32, ours: u32, cleared: Option<u32>) -> bool {
    owner == current && current != ours && !(current == x11rb::NONE && cleared == Some(taken))
}

/// The list to read among the targets offered: the one that says cut first.
fn pick(offered: &[u32], gnome: u32, uri_list: u32) -> Option<u32> {
    [gnome, uri_list].into_iter().find(|target| offered.contains(target))
}

/// What the list read holds.
fn content_of(gnome: bool, data: &[u8]) -> Content {
    let clip = if gnome {
        file_clip::decode(data)
    } else {
        let paths = parse_uri_list(data);
        (!paths.is_empty()).then_some(Clip { paths, mode: Mode::Copy })
    };
    clip.map_or(Content::Nothing, Content::Files)
}

#[derive(Debug, PartialEq)]
enum Added {
    More,
    Done,
    TooLong,
}

/// Adds an increment of a list: the empty one ends it, and a list reaching the
/// cap is refused, as its last line may be cut short into another file's name.
fn add(data: &mut Vec<u8>, value: &[u8], bytes_after: u32) -> Added {
    if bytes_after > 0 || data.len() + value.len() >= MAX_LIST {
        return Added::TooLong;
    }
    if value.is_empty() {
        return Added::Done;
    }
    data.extend_from_slice(value);
    Added::More
}

/// The next increment of `data`: empty once all of it went, which ends it.
fn chunk<'a>(data: &'a [u8], sent: &mut usize, most: usize) -> &'a [u8] {
    let piece = &data[*sent..data.len().min(*sent + most)];
    *sent += piece.len();
    piece
}

/// How long the thread may block: up to what is due next, if anything.
fn pause(now: Instant, deadline: Option<Instant>, wakeable: bool) -> Duration {
    // `poll` counts whole milliseconds: one more, or it returns just before.
    let pause = deadline.map_or(IDLE, |due| due.saturating_duration_since(now) + Duration::from_millis(1)).min(IDLE);
    if wakeable { pause } else { pause.min(TICK) }
}

/// Another app's list on its way.
struct Incoming {
    /// Made for this read alone.
    window: u32,
    time: u32,
    /// `TARGETS`, then the list.
    target: u32,
    data: Vec<u8>,
    /// The list comes in increments (`INCR`).
    increments: bool,
    deadline: Instant,
}

/// The files Lumen's window owns the selection with.
#[derive(Clone)]
struct Owned {
    clip: Arc<Clip>,
    time: u32,
    transfer: Arc<Transfer>,
}

/// A `SelectionRequest` and the (target, property) pairs it asks for.
struct Request {
    event: xproto::SelectionRequestEvent,
    pairs: Vec<(u32, u32)>,
}

/// A request and the answers made for its pairs.
type Served = (Request, Vec<Option<Answer>>);

/// A payload going out in increments.
struct Outgoing {
    requestor: u32,
    property: u32,
    kind: u32,
    data: Vec<u8>,
    sent: usize,
    deadline: Instant,
}

/// What the thread owns. Dropped however it ends: the requests in hand are
/// refused, the windows destroyed and the board disconnected.
struct Session {
    conn: RustConnection,
    atoms: Atoms,
    offer: Arc<Offer>,
    root: u32,
    /// The hidden window that owns the selection and is told of its changes.
    window: u32,
    /// The most one property request may carry.
    max_property: usize,
    limit: Duration,
    board: Board,
    ctx: egui::Context,
    wake: Arc<Wake>,
    owned: Option<Owned>,
    /// The order waiting for the server to tell the time.
    pending: Option<Order>,
    /// The time Lumen last emptied the selection at.
    cleared: Option<u32>,
    /// The id of the selection last looked at: another app's, or none at all.
    id: u64,
    read: Option<Incoming>,
    serving: Arc<AtomicUsize>,
    /// The requests whose payload is in the making.
    waiting: Vec<xproto::SelectionRequestEvent>,
    served: (Sender<Served>, Receiver<Served>),
    sends: Vec<Outgoing>,
    /// Taking the selection failed once: not told again.
    failed: bool,
}

type Failure = Box<dyn std::error::Error>;

impl Session {
    /// Connects and asks to be told of every change of the selection. Without
    /// XFIXES there is no telling, and nothing is shared.
    fn connect(config: Config, board: Board, ctx: egui::Context, wake: Arc<Wake>) -> Result<Session, Failure> {
        let (conn, screen) = x11rb::connect(config.display.as_deref())?;
        conn.extension_information(xfixes::X11_EXTENSION_NAME)?.ok_or("the display has no XFIXES")?;
        conn.xfixes_query_version(5, 0)?.reply()?;
        let atoms = Atoms::new(&conn)?.reply()?;
        let mut kinds = vec![(atoms.GNOME, GNOME_FILES)];
        for kind in OFFERED {
            for name in targets_for(kind) {
                kinds.push((conn.intern_atom(false, name.as_bytes())?.reply()?.atom, kind));
            }
        }
        let offer = Arc::new(Offer { targets: atoms.TARGETS, timestamp: atoms.TIMESTAMP, multiple: atoms.MULTIPLE, kinds });
        let root = conn.setup().roots.get(screen).ok_or("no screen")?.root;
        let max_property = config.max_property.unwrap_or(usize::MAX).min(conn.maximum_request_bytes());
        let window = conn.generate_id()?;
        let session = Session {
            conn,
            atoms,
            offer,
            root,
            window,
            max_property,
            limit: config.limit,
            board,
            ctx,
            wake,
            owned: None,
            pending: None,
            cleared: None,
            id: 0,
            read: None,
            serving: Arc::new(AtomicUsize::new(0)),
            waiting: Vec::new(),
            served: channel(),
            sends: Vec::new(),
            failed: false,
        };
        // A failure from here on closes the connection, and the window with it.
        session.hidden(window)?;
        let changes = SelectionEventMask::SET_SELECTION_OWNER
            | SelectionEventMask::SELECTION_WINDOW_DESTROY
            | SelectionEventMask::SELECTION_CLIENT_CLOSE;
        session.conn.xfixes_select_selection_input(window, session.atoms.CLIPBOARD, changes)?.check()?;
        Ok(session)
    }

    /// An unmapped window that tells of its properties.
    fn hidden(&self, window: u32) -> Result<(), Failure> {
        let events = CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE);
        self.conn.create_window(0, window, self.root, 0, 0, 1, 1, 0, WindowClass::INPUT_ONLY, 0, &events)?;
        Ok(())
    }

    /// Reads what is there, then carries orders out and answers events until
    /// told to stop.
    fn serve(&mut self, stop: &AtomicBool) -> Result<(), Failure> {
        let owner = self.owner()?;
        self.look(owner, x11rb::CURRENT_TIME)?;
        let fd = self.conn.stream().as_raw_fd();
        while !stop.load(Ordering::Relaxed) {
            self.expire(Instant::now())?;
            // One at a time: the time asked for is a round trip to the server.
            if self.pending.is_none()
                && let Some(order) = self.board.take_order()
            {
                self.order(order)?;
                continue;
            }
            while let Ok((request, answers)) = self.served.1.try_recv() {
                self.deliver(request, answers)?;
            }
            if let Some(event) = self.conn.poll_for_event()? {
                self.handle(event)?;
                continue;
            }
            self.conn.flush()?;
            // A flush that had to wait may have read events in, which the
            // socket would not wake for.
            if let Some(event) = self.conn.poll_for_event()? {
                self.handle(event)?;
                continue;
            }
            let pause = pause(Instant::now(), self.deadline(), self.wake.fd() >= 0);
            if wait(fd, self.wake.fd(), pause) {
                self.wake.drain();
            }
        }
        Ok(())
    }

    fn handle(&mut self, event: Event) -> Result<(), Failure> {
        match event {
            Event::XfixesSelectionNotify(change) if change.selection == self.atoms.CLIPBOARD => {
                // While a `Put` waits for its time, what it replaces is no news.
                if !matches!(self.pending, Some(Order::Put(_))) {
                    let current = self.owner()?;
                    if tells(change.owner, change.selection_timestamp, current, self.window, self.cleared) {
                        self.look(current, change.timestamp)?;
                    }
                }
            }
            Event::SelectionNotify(notify) => self.converted(notify)?,
            Event::PropertyNotify(notify) => self.property(notify)?,
            Event::SelectionRequest(request) => self.request(request)?,
            // Unless it is of an ownership taken again since.
            Event::SelectionClear(clear) if clear.selection == self.atoms.CLIPBOARD && self.owner()? != self.window => {
                self.owned = None;
            }
            // A requestor that died takes no more increments.
            Event::DestroyNotify(destroy) => self.sends.retain(|send| send.requestor != destroy.window),
            // An error is of a requestor or an owner that is gone: its own loss.
            _ => {}
        }
        Ok(())
    }

    fn owner(&self) -> Result<u32, Failure> {
        Ok(self.conn.get_selection_owner(self.atoms.CLIPBOARD)?.reply()?.owner)
    }

    /// Tells the frames, unless a `Put` of theirs is newer.
    fn post(&self, content: Content) {
        if self.board.post(self.id, content) {
            self.ctx.request_repaint();
        }
    }

    // -- another app's files ---------------------------------------------------

    /// The selection has `owner` since `time`: asks what it holds, dropping the
    /// read of the one before. Another app's is `Reading` from here, or a paste
    /// would take what was there before while it is slow to answer.
    fn look(&mut self, owner: u32, time: u32) -> Result<(), Failure> {
        self.forget_read()?;
        if owner == self.window {
            return Ok(());
        }
        self.id += 1;
        if owner == x11rb::NONE {
            self.post(Content::Nothing);
        } else {
            self.post(Content::Reading);
            let window = self.conn.generate_id()?;
            self.hidden(window)?;
            let (clipboard, targets) = (self.atoms.CLIPBOARD, self.atoms.TARGETS);
            self.conn.convert_selection(window, clipboard, targets, self.atoms.LUMEN_CLIP, time)?;
            let deadline = Instant::now() + self.limit;
            self.read = Some(Incoming { window, time, target: targets, data: Vec::new(), increments: false, deadline });
        }
        Ok(())
    }

    fn forget_read(&mut self) -> Result<(), Failure> {
        if let Some(read) = self.read.take() {
            self.conn.destroy_window(read.window)?;
        }
        Ok(())
    }

    /// The read is over.
    fn finish(&mut self, content: Content) -> Result<(), Failure> {
        self.forget_read()?;
        self.post(content);
        Ok(())
    }

    /// The property a conversion was written to, deleted as it is read; `None`
    /// when it cannot be read.
    fn take_property(&self, window: u32) -> Option<xproto::GetPropertyReply> {
        let words = (MAX_LIST / 4) as u32;
        self.conn.get_property(true, window, self.atoms.LUMEN_CLIP, AtomEnum::ANY, 0, words).ok()?.reply().ok()
    }

    /// The owner answered a conversion.
    fn converted(&mut self, notify: xproto::SelectionNotifyEvent) -> Result<(), Failure> {
        let expected = |read: &&Incoming| {
            notify.requestor == read.window
                && notify.selection == self.atoms.CLIPBOARD
                && notify.target == read.target
                && !read.increments
        };
        let Some(read) = self.read.as_ref().filter(expected) else { return Ok(()) };
        let (window, target) = (read.window, read.target);
        let reply = if notify.property == self.atoms.LUMEN_CLIP { self.take_property(window) } else { None };
        let Some(reply) = reply else { return self.finish(Content::Nothing) };
        if target == self.atoms.TARGETS {
            let offered: Vec<u32> = reply.value32().map(Iterator::collect).unwrap_or_default();
            let Some(list) = pick(&offered, self.atoms.GNOME, self.atoms.URI_LIST) else { return self.finish(Content::Nothing) };
            if let Some(read) = self.read.as_mut() {
                read.target = list;
                self.conn.convert_selection(window, self.atoms.CLIPBOARD, list, self.atoms.LUMEN_CLIP, read.time)?;
            }
        } else if reply.type_ == self.atoms.INCR {
            // Deleting it, just done, asks for the first increment.
            if let Some(read) = self.read.as_mut() {
                read.increments = true;
            }
        } else if reply.type_ == x11rb::NONE || reply.bytes_after > 0 || reply.value.len() >= MAX_LIST {
            return self.finish(Content::Nothing);
        } else {
            return self.finish(content_of(target == self.atoms.GNOME, &reply.value));
        }
        Ok(())
    }

    /// The owner wrote an increment of its list.
    fn piece(&mut self, window: u32) -> Result<(), Failure> {
        // Nothing there: this told of a write already read.
        let Some(reply) = self.take_property(window).filter(|reply| reply.type_ != x11rb::NONE) else { return Ok(()) };
        let Some(read) = self.read.as_mut() else { return Ok(()) };
        match add(&mut read.data, &reply.value, reply.bytes_after) {
            Added::More => Ok(()),
            Added::Done => {
                let content = content_of(read.target == self.atoms.GNOME, &read.data);
                self.finish(content)
            }
            Added::TooLong => self.finish(Content::Nothing),
        }
    }

    fn property(&mut self, notify: xproto::PropertyNotifyEvent) -> Result<(), Failure> {
        let written = notify.state == Property::NEW_VALUE;
        if notify.window == self.window {
            // The time asked for.
            if written && notify.atom == self.atoms.LUMEN_TIME && let Some(order) = self.pending.take() {
                self.carry(order, notify.time)?;
            }
        } else if written {
            let reading = self.read.as_ref().is_some_and(|read| read.increments && read.window == notify.window);
            if reading && notify.atom == self.atoms.LUMEN_CLIP {
                self.piece(notify.window)?;
            }
        } else {
            self.send_piece(notify.window, notify.atom)?;
        }
        Ok(())
    }

    // -- Lumen's files -----------------------------------------------------------

    /// Asks the server for a time to act on the selection at (the
    /// `PropertyNotify` of a change on our window carries one). What the user
    /// does last wins: a `Put` drops the read under way.
    fn order(&mut self, order: Order) -> Result<(), Failure> {
        if order.needs().is_none() {
            self.forget_read()?;
        }
        self.pending = Some(order);
        self.conn.change_property8(PropMode::REPLACE, self.window, self.atoms.LUMEN_TIME, AtomEnum::STRING, b"1")?;
        Ok(())
    }

    fn carry(&mut self, order: Order, time: u32) -> Result<(), Failure> {
        let Some(about) = order.needs() else { return self.act(order, time) };
        self.conn.grab_server()?;
        // Every change made before the grab has been told once this is
        // answered: heard first, so the ids are those of what is up.
        let owner = self.owner()?;
        while let Some(event) = self.conn.poll_for_event()? {
            self.handle(event)?;
        }
        let up = match about {
            Whose::Lumen => self.owned.is_some() && owner == self.window,
            Whose::Other(id) => self.id == id && owner != self.window && owner != x11rb::NONE,
        };
        if up {
            self.act(order, time)?;
        }
        self.conn.ungrab_server()?;
        self.conn.flush()?;
        Ok(())
    }

    /// Carries `order` out on the selection, whatever it holds.
    fn act(&mut self, order: Order, time: u32) -> Result<(), Failure> {
        let clipboard = self.atoms.CLIPBOARD;
        // Taken for a clear too: only the owner's own emptying empties it.
        self.conn.set_selection_owner(self.window, clipboard, time)?;
        self.owned = None;
        match order {
            Order::Put(clip) | Order::Rest(clip) => {
                if self.owner()? == self.window {
                    self.owned = Some(Owned { clip: Arc::new(clip), time, transfer: Arc::new(Transfer::new()) });
                } else if !std::mem::replace(&mut self.failed, true) {
                    eprintln!("[lumen] the system clipboard could not be taken: the files are only Lumen's");
                }
            }
            Order::Clear(_) => {
                self.conn.set_selection_owner(x11rb::NONE, clipboard, time)?;
                self.cleared = Some(time);
            }
        }
        Ok(())
    }

    /// Tells a requestor where its data is, or no with `property` `NONE`.
    fn notify(&self, request: &xproto::SelectionRequestEvent, property: u32) -> Result<(), Failure> {
        let event = xproto::SelectionNotifyEvent {
            response_type: xproto::SELECTION_NOTIFY_EVENT,
            sequence: 0,
            time: request.time,
            requestor: request.requestor,
            selection: request.selection,
            target: request.target,
            property,
        };
        self.conn.send_event(false, request.requestor, EventMask::NO_EVENT, event)?;
        Ok(())
    }

    /// What `event` asks to convert, or `None` when that cannot be told.
    fn pairs(&self, event: &xproto::SelectionRequestEvent) -> Option<Vec<(u32, u32)>> {
        if event.target != self.atoms.MULTIPLE {
            // An old client names no property: its target is one.
            let property = if event.property == x11rb::NONE { event.target } else { event.property };
            return Some(vec![(event.target, property)]);
        }
        if event.property == x11rb::NONE {
            return None;
        }
        let words = 2 * MAX_PAIRS;
        let reply = self.conn.get_property(false, event.requestor, event.property, AtomEnum::ANY, 0, words).ok()?.reply().ok()?;
        let atoms: Vec<u32> = reply.value32()?.collect();
        let (pairs, odd) = atoms.as_chunks::<2>();
        let whole = reply.bytes_after == 0 && !pairs.is_empty() && odd.is_empty();
        whole.then(|| pairs.iter().map(|&[target, property]| (target, property)).collect())
    }

    /// Another app asks for Lumen's files. Their payloads are made on a thread of
    /// their own; the request is refused at once when the selection is not ours,
    /// was not at the time asked about, or too many are being served.
    fn request(&mut self, event: xproto::SelectionRequestEvent) -> Result<(), Failure> {
        let owned = self.owned.as_ref().filter(|owned| {
            event.selection == self.atoms.CLIPBOARD && (event.time == x11rb::CURRENT_TIME || !earlier(event.time, owned.time))
        });
        let Some(owned) = owned.cloned() else { return self.notify(&event, x11rb::NONE) };
        let Some(pairs) = self.pairs(&event) else { return self.notify(&event, x11rb::NONE) };
        let Some(slot) = Slot::take(&self.serving, MAX_SERVING) else { return self.notify(&event, x11rb::NONE) };
        let (offer, served, wake) = (self.offer.clone(), self.served.0.clone(), self.wake.clone());
        let made = std::thread::Builder::new().name("lumen-x11-clipboard-serve".into()).spawn(move || {
            let _slot = slot;
            let answer = |&(target, _): &(u32, u32)| offer.answer(target, &owned.clip, owned.time, &owned.transfer);
            let answers = pairs.iter().map(answer).collect();
            // No one to hand it to once the thread ended: it refused this then.
            let _ = served.send((Request { event, pairs }, answers));
            wake.notify();
        });
        match made {
            Ok(_) => self.waiting.push(event),
            Err(err) => {
                eprintln!("[lumen] answering for the copied files failed: {err}");
                self.notify(&event, x11rb::NONE)?;
            }
        }
        Ok(())
    }

    /// Writes the payloads made for a request and tells its requestor.
    fn deliver(&mut self, request: Request, answers: Vec<Option<Answer>>) -> Result<(), Failure> {
        let Request { event, mut pairs } = request;
        let asked = |event: &xproto::SelectionRequestEvent| (event.requestor, event.target, event.property, event.time);
        if let Some(at) = self.waiting.iter().position(|waiting| asked(waiting) == asked(&event)) {
            self.waiting.swap_remove(at);
        }
        for ((_, property), answer) in pairs.iter_mut().zip(answers) {
            let written = match answer {
                Some(answer) => self.write(event.requestor, *property, answer)?,
                None => false,
            };
            if !written {
                *property = x11rb::NONE;
            }
        }
        if event.target != self.atoms.MULTIPLE {
            return self.notify(&event, pairs.first().map_or(x11rb::NONE, |&(_, property)| property));
        }
        // The list of pairs says which could not be converted.
        let list: Vec<u32> = pairs.iter().flat_map(|&(target, property)| [target, property]).collect();
        self.conn.change_property32(PropMode::REPLACE, event.requestor, event.property, self.atoms.ATOM_PAIR, &list)?;
        self.notify(&event, event.property)
    }

    /// Puts `answer` in the requestor's property, or starts sending it in
    /// increments when one request cannot carry it.
    fn write(&mut self, requestor: u32, property: u32, answer: Answer) -> Result<bool, Failure> {
        let Answer { kind, format, data } = answer;
        if fits(data.len(), self.max_property) {
            let items = (data.len() / usize::from(format / 8)) as u32;
            self.conn.change_property(PropMode::REPLACE, requestor, property, kind, format, items, &data)?;
            return Ok(true);
        }
        if self.sends.len() >= MAX_SENDS {
            eprintln!("[lumen] the copied files were not handed over: too many are on their way");
            return Ok(false);
        }
        let events = ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE | EventMask::STRUCTURE_NOTIFY);
        self.conn.change_window_attributes(requestor, &events)?;
        self.conn.change_property32(PropMode::REPLACE, requestor, property, self.atoms.INCR, &[data.len() as u32])?;
        let deadline = Instant::now() + self.limit;
        self.sends.push(Outgoing { requestor, property, kind, data, sent: 0, deadline });
        Ok(true)
    }

    /// A requestor took what was in `property`: the next increment goes.
    fn send_piece(&mut self, requestor: u32, property: u32) -> Result<(), Failure> {
        let most = self.max_property.saturating_sub(24).clamp(1, PIECE);
        let Some(at) = self.sends.iter().position(|send| send.requestor == requestor && send.property == property) else {
            return Ok(());
        };
        let send = &mut self.sends[at];
        let piece = chunk(&send.data, &mut send.sent, most);
        let last = piece.is_empty();
        self.conn.change_property8(PropMode::REPLACE, requestor, property, send.kind, piece)?;
        send.deadline = Instant::now() + self.limit;
        if last {
            self.sends.remove(at);
            self.unwatch(requestor)?;
        }
        Ok(())
    }

    fn unwatch(&self, requestor: u32) -> Result<(), Failure> {
        if !self.sends.iter().any(|send| send.requestor == requestor) {
            let none = ChangeWindowAttributesAux::new().event_mask(EventMask::NO_EVENT);
            self.conn.change_window_attributes(requestor, &none)?;
        }
        Ok(())
    }

    // -- time limits -------------------------------------------------------------

    fn deadline(&self) -> Option<Instant> {
        self.read.iter().map(|read| read.deadline).chain(self.sends.iter().map(|send| send.deadline)).min()
    }

    fn expire(&mut self, now: Instant) -> Result<(), Failure> {
        if self.read.as_ref().is_some_and(|read| now >= read.deadline) {
            eprintln!("[lumen] reading the copied files failed: the app that has them did not answer");
            self.finish(Content::Nothing)?;
        }
        while let Some(at) = self.sends.iter().position(|send| now >= send.deadline) {
            let requestor = self.sends.remove(at).requestor;
            self.unwatch(requestor)?;
        }
        Ok(())
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        for event in std::mem::take(&mut self.waiting) {
            let _ = self.notify(&event, x11rb::NONE);
        }
        let _ = self.forget_read();
        let _ = self.conn.destroy_window(self.window);
        let _ = self.conn.flush();
        self.board.disconnect();
        // A paste may wait for the list this was reading.
        self.ctx.request_repaint();
        self.wake.close();
    }
}

/// The thread.
fn run(config: Config, board: Board, ctx: egui::Context, wake: Arc<Wake>, stop: Arc<AtomicBool>) {
    let mut session = match Session::connect(config, board, ctx, wake.clone()) {
        Ok(session) => session,
        Err(err) => {
            eprintln!("[lumen] sharing the clipboard with other apps is off: {err}");
            return;
        }
    };
    session.board.connect(move || wake.notify());
    if let Err(err) = session.serve(&stop) {
        eprintln!("[lumen] sharing the clipboard with other apps stopped: {err}");
    }
}

/// The X11 side of the clipboard: nothing until the first frame shows an X11
/// window, nothing at all on Wayland.
#[derive(Default)]
pub struct Backend {
    state: Setup,
}

#[derive(Default)]
enum Setup {
    /// No frame has told yet what the display is.
    #[default]
    Waiting,
    Off,
    Running(Worker),
}

struct Worker {
    stop: Arc<AtomicBool>,
    wake: Arc<Wake>,
    thread: Option<JoinHandle<()>>,
}

impl Worker {
    fn start(config: Config, ctx: &egui::Context, board: &Board) -> Setup {
        let (stop, wake) = (Arc::new(AtomicBool::new(false)), Arc::new(Wake::new()));
        let thread = {
            let (board, ctx, wake, stop) = (board.clone(), ctx.clone(), wake.clone(), stop.clone());
            std::thread::Builder::new().name("lumen-x11-clipboard".into()).spawn(move || run(config, board, ctx, wake, stop))
        };
        match thread {
            Ok(thread) => Setup::Running(Worker { stop, wake, thread: Some(thread) }),
            Err(err) => {
                eprintln!("[lumen] sharing the clipboard with other apps is off: {err}");
                Setup::Off
            }
        }
    }
}

impl Backend {
    /// Every frame, before the keys are read. Connects to `board` on the first
    /// frame whose window is a X11 one; does nothing on any other.
    pub fn poll(&mut self, frame: &eframe::Frame, ctx: &egui::Context, board: &Board) {
        if !matches!(self.state, Setup::Waiting) {
            return;
        }
        match frame.display_handle().map(|handle| handle.as_raw()) {
            Ok(RawDisplayHandle::Xlib(_) | RawDisplayHandle::Xcb(_)) => self.state = Worker::start(Config::default(), ctx, board),
            Ok(_) => self.state = Setup::Off,
            // No handle yet: look again next frame.
            Err(_) => {}
        }
    }

    /// Before the window goes.
    pub fn stop(&mut self) {
        if let Setup::Running(worker) = std::mem::replace(&mut self.state, Setup::Off) {
            worker.stop.store(true, Ordering::Relaxed);
            worker.wake.notify();
            if let Some(thread) = worker.thread {
                let _ = thread.join();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader};
    use std::path::PathBuf;
    use std::process::{Child, ChildStdout, Command, Stdio};
    use std::sync::Mutex;
    use std::sync::mpsc;

    use super::*;

    // The decisions, with no display.

    fn clip(mode: Mode, paths: &[&str]) -> Clip {
        Clip { paths: paths.iter().map(PathBuf::from).collect(), mode }
    }

    fn offer() -> Offer {
        Offer {
            targets: 10,
            timestamp: 11,
            multiple: 12,
            kinds: vec![
                (20, crate::file_clip::GNOME_FILES),
                (21, "text/uri-list"),
                (22, crate::portal::FILE_TRANSFER),
                (23, "text/plain;charset=utf-8"),
                (24, "text/plain;charset=utf-8"),
            ],
        }
    }

    fn words(data: &[u8]) -> Vec<u32> {
        data.as_chunks::<4>().0.iter().map(|&word| u32::from_ne_bytes(word)).collect()
    }

    #[test]
    fn server_times_compare_across_the_wrap() {
        assert!(earlier(1, 2) && earlier(u32::MAX, 5));
        assert!(!earlier(2, 1) && !earlier(2, 2) && !earlier(5, u32::MAX));
    }

    #[test]
    fn a_change_is_news_when_it_is_the_newest_and_not_our_own() {
        let ours = 7;
        assert!(tells(9, 100, 9, ours, None), "another app copied");
        assert!(tells(0, 100, 0, ours, None), "nobody owns it now");
        assert!(!tells(ours, 100, ours, ours, None), "our own copy");
        assert!(!tells(9, 100, 8, ours, None), "a later change will tell");
        assert!(!tells(ours, 100, 0, ours, Some(100)), "our own Clear, taking it");
        assert!(!tells(0, 100, 0, ours, Some(100)), "our own Clear, giving it up");
        assert!(tells(0, 101, 0, ours, Some(100)), "emptied since");
    }

    #[test]
    fn the_gnome_list_is_preferred_as_it_says_cut() {
        assert_eq!(pick(&[1, 30, 40], 40, 30), Some(40));
        assert_eq!(pick(&[1, 30], 40, 30), Some(30));
        assert_eq!(pick(&[1, 2], 40, 30), None);
    }

    #[test]
    fn a_list_read_is_files_or_nothing() {
        assert_eq!(content_of(true, b"cut\nfile:///a"), Content::Files(clip(Mode::Move, &["/a"])));
        assert_eq!(content_of(false, b"file:///a\r\n"), Content::Files(clip(Mode::Copy, &["/a"])));
        for (gnome, data) in [(true, &b"cut\nhttp://x/a"[..]), (false, b""), (false, b"cut\nhello")] {
            assert_eq!(content_of(gnome, data), Content::Nothing, "{data:?}");
        }
    }

    #[test]
    fn every_target_listed_is_answered_and_no_other() {
        let (offer, cut) = (offer(), clip(Mode::Move, &["/a", "/b c"]));
        let transfer = Transfer::with(Box::new(|_| Ok("key".into())));
        let answer = |target| offer.answer(target, &cut, 1234, &transfer);
        let targets = answer(10).expect("TARGETS");
        assert_eq!((targets.kind, targets.format), (u32::from(AtomEnum::ATOM), 32));
        assert_eq!(words(&targets.data), [10, 11, 12, 20, 21, 22, 23, 24]);
        let time = answer(11).expect("TIMESTAMP");
        assert_eq!((time.kind, time.format, words(&time.data)), (u32::from(AtomEnum::INTEGER), 32, vec![1234]));
        let data = |target| answer(target).map(|answer| (answer.kind, answer.format, answer.data));
        assert_eq!(data(20), Some((20, 8, b"cut\nfile:///a\nfile:///b%20c".to_vec())));
        assert_eq!(data(21), Some((21, 8, b"file:///a\r\nfile:///b%20c\r\n".to_vec())));
        assert_eq!(data(22), Some((22, 8, b"key\0".to_vec())));
        assert_eq!(data(24), Some((24, 8, b"/a\n/b c".to_vec())), "the atom asked for is the type");
        assert_eq!(data(99), None);
        let refused = Transfer::with(Box::new(|_| Err("no portal".into())));
        assert!(offer.answer(22, &cut, 1234, &refused).is_none());
    }

    #[test]
    fn increments_add_up_until_the_empty_one_and_stop_at_the_cap() {
        let mut data = Vec::new();
        assert_eq!(add(&mut data, b"ab", 0), Added::More);
        assert_eq!(add(&mut data, b"c", 0), Added::More);
        assert_eq!(add(&mut data, b"", 0), Added::Done);
        assert_eq!(data, b"abc");
        assert_eq!(add(&mut data, &vec![b'x'; MAX_LIST], 0), Added::TooLong);
        assert_eq!(add(&mut Vec::new(), b"ab", 1), Added::TooLong, "cut short by the server");
    }

    #[test]
    fn a_payload_goes_out_in_pieces_ending_with_an_empty_one() {
        let (data, mut sent) = (b"abcde", 0);
        let pieces: Vec<&[u8]> = std::iter::from_fn(|| Some(chunk(data, &mut sent, 2))).take(4).collect();
        assert_eq!(pieces, [&b"ab"[..], b"cd", b"e", b""]);
    }

    #[test]
    fn with_nothing_due_the_thread_blocks() {
        let now = Instant::now();
        assert!(pause(now, None, true) >= Duration::from_secs(24 * 3600));
        assert!(pause(now, None, true).as_millis() <= i32::MAX as u128);
        let due = pause(now, Some(now + Duration::from_micros(10_500)), true);
        assert!(due >= Duration::from_micros(10_500) && due < Duration::from_millis(13), "{due:?}");
        assert!(pause(now, None, false) <= TICK, "nothing can wake it: it looks");
    }

    // The thread against an X server of its own (never the session's):
    // cargo test --offline x11_clipboard -- --ignored

    struct Xvfb {
        child: Child,
        name: String,
        _stdout: BufReader<ChildStdout>,
    }

    impl Xvfb {
        fn start(extra: &[&str]) -> Xvfb {
            let mut child = Command::new("Xvfb")
                .args(["-displayfd", "1", "-screen", "0", "64x64x24", "-nolisten", "tcp", "-noreset"])
                .args(extra)
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .expect("Xvfb");
            let mut stdout = BufReader::new(child.stdout.take().unwrap());
            let mut number = String::new();
            stdout.read_line(&mut number).unwrap();
            let number: u32 = number.trim().parse().expect("a display number");
            Xvfb { child, name: format!(":{number}"), _stdout: stdout }
        }
    }

    impl Drop for Xvfb {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    const WAIT: Duration = Duration::from_secs(5);

    fn until<T>(what: &str, mut ready: impl FnMut() -> Option<T>) -> T {
        let end = Instant::now() + WAIT;
        loop {
            if let Some(value) = ready() {
                return value;
            }
            assert!(Instant::now() < end, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// Lumen's side: the board and the backend's thread.
    struct Lumen {
        board: Board,
        backend: Backend,
        repaints: Arc<AtomicUsize>,
    }

    impl Lumen {
        fn start(x: &Xvfb, limit: Duration, max_property: Option<usize>) -> Lumen {
            let (board, ctx, repaints) = (Board::default(), egui::Context::default(), Arc::new(AtomicUsize::new(0)));
            let count = repaints.clone();
            ctx.set_request_repaint_callback(move |_| {
                count.fetch_add(1, Ordering::Relaxed);
            });
            let config = Config { display: Some(x.name.clone()), limit, max_property };
            let backend = Backend { state: Worker::start(config, &ctx, &board) };
            Lumen { board, backend, repaints }
        }

        /// Up and past what was there at start, on an empty clipboard.
        fn on_empty(x: &Xvfb) -> Lumen {
            let lumen = Lumen::start(x, LIST_TIMEOUT, None);
            assert_eq!(lumen.news(), Content::Nothing);
            lumen
        }

        fn selection(&self) -> (u64, Content) {
            until("news", || self.board.news())
        }

        fn news(&self) -> Content {
            self.selection().1
        }

        /// Ends the app holding the clipboard: nothing holds it then.
        fn gone(&self, owner: Owner) {
            drop(owner);
            assert_eq!(self.news(), Content::Nothing);
        }

        /// The news that ends a read, and its selection's id.
        fn ended(&self) -> (u64, Content) {
            until("a list", || self.board.news().filter(|(_, news)| *news != Content::Reading))
        }

        fn settled(&self) -> Content {
            self.ended().1
        }

        fn quiet(&self) {
            std::thread::sleep(Duration::from_millis(300));
            assert_eq!(self.board.news(), None);
        }
    }

    impl Drop for Lumen {
        fn drop(&mut self) {
            self.backend.stop();
        }
    }

    /// Another app: a connection and a window of its own.
    struct Client {
        conn: RustConnection,
        window: u32,
    }

    impl Client {
        fn new(display: &str) -> Client {
            let (conn, screen) = x11rb::connect(Some(display)).unwrap();
            let root = conn.setup().roots[screen].root;
            let window = conn.generate_id().unwrap();
            let events = CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE);
            conn.create_window(0, window, root, 0, 0, 1, 1, 0, WindowClass::INPUT_ONLY, 0, &events).unwrap().check().unwrap();
            Client { conn, window }
        }

        fn atom(&self, name: &str) -> u32 {
            self.conn.intern_atom(false, name.as_bytes()).unwrap().reply().unwrap().atom
        }

        fn owner(&self) -> u32 {
            self.conn.get_selection_owner(self.atom("CLIPBOARD")).unwrap().reply().unwrap().owner
        }

        fn wait<T>(&self, what: &str, mut wanted: impl FnMut(Event) -> Option<T>) -> T {
            self.conn.flush().unwrap();
            until(what, || {
                while let Some(event) = self.conn.poll_for_event().unwrap() {
                    if let Some(found) = wanted(event) {
                        return Some(found);
                    }
                }
                None
            })
        }

        fn property(&self, window: u32, property: u32) -> xproto::GetPropertyReply {
            self.conn.get_property(true, window, property, AtomEnum::ANY, 0, u32::MAX / 4).unwrap().reply().unwrap()
        }

        /// Reads the property a conversion was written to, in increments when
        /// it says so: whether it did, the type and the data.
        fn take(&self, property: u32) -> (bool, u32, Vec<u8>) {
            let reply = self.property(self.window, property);
            if reply.type_ != self.atom("INCR") {
                return (false, reply.type_, reply.value);
            }
            let (mut kind, mut data) = (0, Vec::new());
            loop {
                self.wait("an increment", |event| match event {
                    Event::PropertyNotify(e) if e.window == self.window && e.atom == property && e.state == Property::NEW_VALUE => {
                        Some(())
                    }
                    _ => None,
                });
                let reply = self.property(self.window, property);
                if reply.type_ == 0 {
                    continue;
                }
                if reply.value.is_empty() {
                    return (true, kind, data);
                }
                kind = reply.type_;
                data.extend(reply.value);
            }
        }

        fn answered(&self, what: &str) -> xproto::SelectionNotifyEvent {
            self.wait(what, |event| match event {
                Event::SelectionNotify(e) if e.requestor == self.window => Some(e),
                _ => None,
            })
        }

        /// Asks the clipboard's owner for `target`; `None` when refused.
        fn fetch(&self, target: &str) -> Option<(bool, u32, Vec<u8>)> {
            let (clipboard, property) = (self.atom("CLIPBOARD"), self.atom("PEER"));
            // Events of an earlier read must not be taken for this one's.
            while self.conn.poll_for_event().unwrap().is_some() {}
            self.conn.convert_selection(self.window, clipboard, self.atom(target), property, x11rb::CURRENT_TIME).unwrap();
            let notify = self.answered(target);
            (notify.property != 0).then(|| self.take(property))
        }

        fn data(&self, target: &str) -> Option<Vec<u8>> {
            self.fetch(target).map(|(_, _, data)| data)
        }
    }

    /// What an app holding the clipboard does when asked for one of its kinds.
    #[derive(Clone, Copy, PartialEq)]
    enum How {
        Gives,
        Refuses,
        /// Keeps the request until `Owner::release`.
        Holds,
        /// Never answers, not even `TARGETS`.
        Mute,
        /// In increments of this many bytes.
        Increments(usize),
    }

    struct Owner {
        stop: Arc<AtomicBool>,
        release: mpsc::Sender<()>,
        asked: Arc<Mutex<usize>>,
        thread: Option<JoinHandle<()>>,
    }

    impl Owner {
        fn new(x: &Xvfb, offers: &[(&str, &[u8])], how: How) -> Owner {
            let stop = Arc::new(AtomicBool::new(false));
            let asked = Arc::new(Mutex::new(0));
            let (release, released) = mpsc::channel();
            let (ready, is_ready) = mpsc::channel();
            let offers: Vec<(String, Vec<u8>)> = offers.iter().map(|(name, data)| (name.to_string(), data.to_vec())).collect();
            let (display, stopping, count) = (x.name.clone(), stop.clone(), asked.clone());
            let thread = std::thread::spawn(move || serve(&display, &offers, how, &stopping, &released, &ready, &count));
            is_ready.recv_timeout(WAIT).expect("the peer owns the clipboard");
            Owner { stop, release, asked, thread: Some(thread) }
        }

        /// How many times a kind of data was asked for.
        fn asked(&self) -> usize {
            *self.asked.lock().unwrap()
        }

        fn release(&self) {
            self.release.send(()).unwrap();
        }
    }

    impl Drop for Owner {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            let _ = self.thread.take().map(JoinHandle::join);
        }
    }

    fn serve(
        display: &str,
        offers: &[(String, Vec<u8>)],
        how: How,
        stop: &AtomicBool,
        released: &mpsc::Receiver<()>,
        ready: &mpsc::Sender<()>,
        asked: &Mutex<usize>,
    ) {
        let peer = Client::new(display);
        let (clipboard, targets, incr) = (peer.atom("CLIPBOARD"), peer.atom("TARGETS"), peer.atom("INCR"));
        let offers: Vec<(u32, &[u8])> = offers.iter().map(|(name, data)| (peer.atom(name), &data[..])).collect();
        peer.conn.set_selection_owner(peer.window, clipboard, x11rb::CURRENT_TIME).unwrap();
        assert_eq!(peer.owner(), peer.window);
        ready.send(()).unwrap();
        let notify = |request: &xproto::SelectionRequestEvent, property: u32| {
            let event = xproto::SelectionNotifyEvent {
                response_type: xproto::SELECTION_NOTIFY_EVENT,
                sequence: 0,
                time: request.time,
                requestor: request.requestor,
                selection: request.selection,
                target: request.target,
                property,
            };
            let _ = peer.conn.send_event(false, request.requestor, EventMask::NO_EVENT, event);
        };
        // The reader may be gone already: its errors are no concern here.
        let give = |request: &xproto::SelectionRequestEvent, data: &[u8]| {
            let _ = peer.conn.change_property8(PropMode::REPLACE, request.requestor, request.property, request.target, data);
            notify(request, request.property);
        };
        let mut held = Vec::new();
        // Requestor, property, type, data and how much went.
        let mut sending: Vec<(u32, u32, u32, &[u8], usize)> = Vec::new();
        while !stop.load(Ordering::Relaxed) {
            if released.try_recv().is_ok() {
                for (request, data) in held.drain(..) {
                    give(&request, data);
                }
            }
            match peer.conn.poll_for_event() {
                Ok(Some(Event::SelectionRequest(request))) => {
                    let data = offers.iter().find(|(atom, _)| *atom == request.target).map(|(_, data)| *data);
                    if how == How::Mute {
                    } else if request.target == targets {
                        let mut list = vec![targets];
                        list.extend(offers.iter().map(|(atom, _)| *atom));
                        let _ = peer.conn.change_property32(PropMode::REPLACE, request.requestor, request.property, AtomEnum::ATOM, &list);
                        notify(&request, request.property);
                    } else if let Some(data) = data {
                        *asked.lock().unwrap() += 1;
                        match how {
                            How::Gives => give(&request, data),
                            How::Refuses => notify(&request, 0),
                            How::Holds => held.push((request, data)),
                            How::Increments(_) => {
                                let events = ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE);
                                let _ = peer.conn.change_window_attributes(request.requestor, &events);
                                let size = [data.len() as u32];
                                let _ = peer.conn.change_property32(PropMode::REPLACE, request.requestor, request.property, incr, &size);
                                sending.push((request.requestor, request.property, request.target, data, 0));
                                notify(&request, request.property);
                            }
                            How::Mute => {}
                        }
                    } else {
                        notify(&request, 0);
                    }
                }
                Ok(Some(Event::PropertyNotify(e))) if e.state == Property::DELETE => {
                    let How::Increments(most) = how else { continue };
                    if let Some(at) = sending.iter().position(|send| send.0 == e.window && send.1 == e.atom) {
                        let (window, property, kind, data, sent) = &mut sending[at];
                        let piece = &data[*sent..data.len().min(*sent + most)];
                        *sent += piece.len();
                        let last = piece.is_empty();
                        let _ = peer.conn.change_property8(PropMode::REPLACE, *window, *property, *kind, piece);
                        if last {
                            sending.remove(at);
                        }
                    }
                }
                Ok(Some(_)) => {}
                Ok(None) => {
                    let _ = peer.conn.flush();
                    std::thread::sleep(Duration::from_millis(2));
                }
                Err(_) => return,
            }
        }
    }

    const GNOME: &str = crate::file_clip::GNOME_FILES;
    const URIS: &str = "text/uri-list";

    #[test]
    #[ignore = "needs Xvfb"]
    fn what_is_there_at_start_is_read() {
        let x = Xvfb::start(&[]);
        let _owner = Owner::new(&x, &[(GNOME, b"cut\nfile:///a")], How::Gives);
        let lumen = Lumen::start(&x, LIST_TIMEOUT, None);
        assert_eq!(lumen.settled(), Content::Files(clip(Mode::Move, &["/a"])));
        assert!(lumen.repaints.load(Ordering::Relaxed) > 0);
    }

    #[test]
    #[ignore = "needs Xvfb"]
    fn each_new_owner_is_told() {
        let x = Xvfb::start(&[]);
        let lumen = Lumen::on_empty(&x);
        let uris = Owner::new(&x, &[(URIS, b"file:///u\r\n")], How::Gives);
        assert_eq!(lumen.settled(), Content::Files(clip(Mode::Copy, &["/u"])));
        drop(uris);
        assert_eq!(lumen.news(), Content::Nothing, "the app that owned it is gone");
        let _both = Owner::new(&x, &[(URIS, b"file:///u\r\n"), (GNOME, b"cut\nfile:///g")], How::Gives);
        assert_eq!(lumen.settled(), Content::Files(clip(Mode::Move, &["/g"])));
        let text = Owner::new(&x, &[("UTF8_STRING", b"hello")], How::Gives);
        assert_eq!(lumen.settled(), Content::Nothing);
        assert_eq!(text.asked(), 0, "text is not read");
    }

    #[test]
    #[ignore = "needs Xvfb"]
    fn reading_is_told_while_the_list_is_on_its_way() {
        let x = Xvfb::start(&[]);
        let lumen = Lumen::on_empty(&x);
        let owner = Owner::new(&x, &[(GNOME, b"copy\nfile:///a")], How::Holds);
        assert_eq!(lumen.news(), Content::Reading);
        until("the list to be asked for", || (owner.asked() == 1).then_some(()));
        owner.release();
        assert_eq!(lumen.news(), Content::Files(clip(Mode::Copy, &["/a"])));
    }

    #[test]
    #[ignore = "needs Xvfb"]
    fn a_list_that_cannot_be_read_is_nothing() {
        let x = Xvfb::start(&[]);
        let lumen = Lumen::start(&x, Duration::from_millis(500), None);
        assert_eq!(lumen.news(), Content::Nothing);
        for (data, how) in [
            (&b"copy\nfile:///a"[..], How::Refuses),
            (b"copy\nhttp://x/a", How::Gives),
            (b"copy\nfile:///a", How::Holds),
            (b"copy\nfile:///a", How::Mute),
        ] {
            let owner = Owner::new(&x, &[(GNOME, data)], how);
            assert_eq!(lumen.settled(), Content::Nothing);
            assert_eq!(owner.asked(), usize::from(how != How::Mute), "read, or the case is not tried");
            lumen.quiet();
            lumen.gone(owner);
        }
    }

    #[test]
    #[ignore = "needs Xvfb"]
    fn a_list_in_increments_is_read_up_to_the_cap() {
        let x = Xvfb::start(&[]);
        let lumen = Lumen::on_empty(&x);
        let paths: Vec<PathBuf> = (0..5000).map(|i| PathBuf::from(format!("/folder/a-rather-long-file-name-{i:05}"))).collect();
        let list = crate::file_clip::encode(&Clip { paths: paths.clone(), mode: Mode::Copy });
        let _big = Owner::new(&x, &[(GNOME, &list)], How::Increments(4000));
        assert_eq!(lumen.settled(), Content::Files(Clip { paths, mode: Mode::Copy }));
        let endless: Vec<u8> = b"file:///a\n".iter().copied().cycle().take(MAX_LIST + 10).collect();
        for how in [How::Increments(100_000), How::Gives] {
            let over = Owner::new(&x, &[(URIS, &endless)], how);
            assert_eq!(lumen.news(), Content::Reading);
            assert_eq!(lumen.settled(), Content::Nothing);
            assert_eq!(over.asked(), 1);
            lumen.quiet();
            lumen.gone(over);
        }
    }

    #[test]
    #[ignore = "needs Xvfb"]
    fn a_late_answer_for_an_older_owner_is_ignored() {
        let x = Xvfb::start(&[]);
        let lumen = Lumen::on_empty(&x);
        let old = Owner::new(&x, &[(GNOME, b"cut\nfile:///old")], How::Holds);
        assert_eq!(lumen.news(), Content::Reading);
        until("the list to be asked for", || (old.asked() == 1).then_some(()));
        let new = Owner::new(&x, &[(GNOME, b"copy\nfile:///new")], How::Holds);
        assert_eq!(lumen.news(), Content::Reading);
        until("the newer list to be asked for", || (new.asked() == 1).then_some(()));
        old.release();
        lumen.quiet();
        new.release();
        assert_eq!(lumen.news(), Content::Files(clip(Mode::Copy, &["/new"])));
    }

    #[test]
    #[ignore = "needs Xvfb"]
    fn an_order_wins_over_a_list_still_being_read() {
        let x = Xvfb::start(&[]);
        let lumen = Lumen::on_empty(&x);
        let old = Owner::new(&x, &[(GNOME, b"cut\nfile:///old")], How::Holds);
        assert_eq!(lumen.news(), Content::Reading);
        until("the list to be asked for", || (old.asked() == 1).then_some(()));
        lumen.board.publish(Order::Put(clip(Mode::Copy, &["/mine"])));
        let reader = Client::new(&x.name);
        until("Lumen's clip", || (reader.data(GNOME)? == b"copy\nfile:///mine").then_some(()));
        old.release();
        lumen.quiet();
    }

    #[test]
    #[ignore = "needs Xvfb"]
    fn what_lumen_puts_is_read_by_another_app() {
        let x = Xvfb::start(&[]);
        let lumen = Lumen::on_empty(&x);
        let reader = Client::new(&x.name);
        lumen.board.publish(Order::Put(clip(Mode::Move, &["/a", "/b c"])));
        until("an owner", || (reader.owner() != 0).then_some(()));
        assert_eq!(reader.data(GNOME).unwrap(), b"cut\nfile:///a\nfile:///b%20c");
        assert_eq!(reader.data(URIS).unwrap(), b"file:///a\r\nfile:///b%20c\r\n");
        for text in ["UTF8_STRING", "STRING", "text/plain", "text/plain;charset=utf-8"] {
            assert_eq!(reader.data(text).unwrap(), b"/a\n/b c", "{text}");
        }
        let targets = words(&reader.data("TARGETS").unwrap());
        let portal = [crate::portal::FILE_TRANSFER, crate::portal::FILES];
        for name in ["TARGETS", "TIMESTAMP", "MULTIPLE", GNOME, URIS, "UTF8_STRING", "STRING"].into_iter().chain(portal) {
            assert!(targets.contains(&reader.atom(name)), "{name}");
        }
        assert_ne!(words(&reader.data("TIMESTAMP").unwrap()), [0]);
        assert_eq!(reader.data("image/png"), None, "refused, not left waiting");

        // MULTIPLE: each pair is converted, and one that cannot is named None.
        let (first, second, pairs) = (reader.atom("ONE"), reader.atom("TWO"), reader.atom("PAIRS"));
        let asked = [reader.atom(GNOME), first, reader.atom("image/png"), second];
        reader.conn.change_property32(PropMode::REPLACE, reader.window, pairs, reader.atom("ATOM_PAIR"), &asked).unwrap();
        let clipboard = reader.atom("CLIPBOARD");
        reader.conn.convert_selection(reader.window, clipboard, reader.atom("MULTIPLE"), pairs, x11rb::CURRENT_TIME).unwrap();
        assert_eq!(reader.answered("MULTIPLE").property, pairs);
        assert_eq!(words(&reader.property(reader.window, pairs).value), [asked[0], first, asked[2], 0]);
        assert_eq!(reader.property(reader.window, first).value, b"cut\nfile:///a\nfile:///b%20c");

        lumen.board.publish(Order::Put(clip(Mode::Copy, &["/c"])));
        until("the newer clip", || (reader.data(GNOME)? == b"copy\nfile:///c").then_some(()));
        lumen.quiet();
    }

    #[test]
    #[ignore = "needs Xvfb"]
    fn a_payload_past_one_request_goes_in_increments() {
        let x = Xvfb::start(&[]);
        let lumen = Lumen::start(&x, LIST_TIMEOUT, Some(1000));
        assert_eq!(lumen.news(), Content::Nothing);
        let paths: Vec<PathBuf> = (0..200).map(|i| PathBuf::from(format!("/folder/file-{i:05}"))).collect();
        let put = Clip { paths, mode: Mode::Copy };
        lumen.board.publish(Order::Put(put.clone()));
        let reader = Client::new(&x.name);
        until("an owner", || (reader.owner() != 0).then_some(()));
        for _ in 0..2 {
            let (increments, kind, data) = reader.fetch(GNOME).unwrap();
            assert!(increments);
            assert_eq!(kind, reader.atom(GNOME));
            assert_eq!(data, crate::file_clip::encode(&put));
        }
    }

    #[test]
    #[ignore = "needs Xvfb"]
    fn clear_empties_the_clipboard_and_is_no_news() {
        let x = Xvfb::start(&[]);
        let lumen = Lumen::on_empty(&x);
        let reader = Client::new(&x.name);
        let other = Owner::new(&x, &[(GNOME, b"cut\nfile:///a")], How::Gives);
        let (id, content) = lumen.ended();
        assert_eq!(content, Content::Files(clip(Mode::Move, &["/a"])));
        lumen.board.publish(Order::Clear(Whose::Other(id)));
        until("another app's to be emptied", || (reader.owner() == 0).then_some(()));
        lumen.quiet();
        drop(other);
        lumen.board.publish(Order::Put(clip(Mode::Move, &["/b"])));
        until("Lumen's clip", || (reader.owner() != 0).then_some(()));
        lumen.board.publish(Order::Clear(Whose::Lumen));
        until("Lumen's to be emptied", || (reader.owner() == 0).then_some(()));
        lumen.quiet();
    }

    #[test]
    #[ignore = "needs Xvfb"]
    fn a_new_owner_is_told_as_reading_before_it_answers() {
        let x = Xvfb::start(&[]);
        let lumen = Lumen::on_empty(&x);
        let _slow = Owner::new(&x, &[(GNOME, b"copy\nfile:///new")], How::Mute);
        let started = Instant::now();
        assert_eq!(lumen.news(), Content::Reading);
        assert!(started.elapsed() < LIST_TIMEOUT / 2, "not only once it is given up on");
    }

    #[test]
    #[ignore = "needs Xvfb"]
    fn each_selection_has_a_newer_id_and_its_read_ends_with_it() {
        let x = Xvfb::start(&[]);
        let lumen = Lumen::start(&x, LIST_TIMEOUT, None);
        let (empty, _) = lumen.selection();
        let owner = Owner::new(&x, &[(GNOME, b"copy\nfile:///a")], How::Holds);
        let (first, reading) = lumen.selection();
        assert_eq!(reading, Content::Reading);
        until("the list to be asked for", || (owner.asked() == 1).then_some(()));
        owner.release();
        assert_eq!(lumen.selection(), (first, Content::Files(clip(Mode::Copy, &["/a"]))));
        let _again = Owner::new(&x, &[(GNOME, b"copy\nfile:///a")], How::Gives);
        let (second, _) = lumen.ended();
        assert!(empty < first && first < second, "{empty} {first} {second}");
    }

    #[test]
    #[ignore = "needs Xvfb"]
    fn an_order_on_what_is_no_longer_up_leaves_the_newer_copy_and_its_news() {
        let x = Xvfb::start(&[]);
        let lumen = Lumen::on_empty(&x);
        let reader = Client::new(&x.name);
        let old = Owner::new(&x, &[(GNOME, b"cut\nfile:///other")], How::Gives);
        let (seen, _) = lumen.ended();
        lumen.gone(old);
        for order in [Order::Clear(Whose::Lumen), Order::Rest(clip(Mode::Move, &["/rest"])), Order::Clear(Whose::Other(seen))] {
            lumen.board.publish(Order::Put(clip(Mode::Move, &["/old"])));
            until("Lumen's clip", || (reader.data(GNOME)? == b"cut\nfile:///old").then_some(()));
            let newer = Owner::new(&x, &[(GNOME, b"copy\nfile:///new")], How::Holds);
            let theirs = reader.owner();
            // At once: most likely before the thread heard of the change.
            lumen.board.publish(order.clone());
            std::thread::sleep(Duration::from_millis(300));
            assert_eq!(reader.owner(), theirs, "intact after {order:?}");
            until("the list to be asked for", || (newer.asked() == 1).then_some(()));
            newer.release();
            assert_eq!(lumen.settled(), Content::Files(clip(Mode::Copy, &["/new"])), "still read after {order:?}");
            lumen.gone(newer);
        }
    }

    #[test]
    #[ignore = "needs Xvfb"]
    fn an_order_that_does_not_act_keeps_the_read_under_way() {
        let x = Xvfb::start(&[]);
        let lumen = Lumen::on_empty(&x);
        let owner = Owner::new(&x, &[(GNOME, b"copy\nfile:///new")], How::Holds);
        assert_eq!(lumen.news(), Content::Reading);
        until("the list to be asked for", || (owner.asked() == 1).then_some(()));
        lumen.board.publish(Order::Clear(Whose::Lumen));
        lumen.quiet();
        owner.release();
        assert_eq!(lumen.news(), Content::Files(clip(Mode::Copy, &["/new"])));
    }

    #[test]
    #[ignore = "needs Xvfb"]
    fn what_stayed_of_a_cut_replaces_lumens_own() {
        let x = Xvfb::start(&[]);
        let lumen = Lumen::on_empty(&x);
        let reader = Client::new(&x.name);
        lumen.board.publish(Order::Put(clip(Mode::Move, &["/a", "/b"])));
        until("an owner", || (reader.owner() != 0).then_some(()));
        lumen.board.publish(Order::Rest(clip(Mode::Move, &["/b"])));
        until("what stayed", || (reader.data(GNOME)? == b"cut\nfile:///b").then_some(()));
        lumen.quiet();
    }

    #[test]
    #[ignore = "needs Xvfb"]
    fn once_another_app_takes_over_a_late_request_is_refused() {
        let x = Xvfb::start(&[]);
        let lumen = Lumen::on_empty(&x);
        let reader = Client::new(&x.name);
        lumen.board.publish(Order::Put(clip(Mode::Move, &["/a"])));
        until("an owner", || (reader.owner() != 0).then_some(()));
        let ours = reader.owner();
        let _other = Owner::new(&x, &[("UTF8_STRING", b"text")], How::Gives);
        assert_eq!(lumen.settled(), Content::Nothing);
        let request = xproto::SelectionRequestEvent {
            response_type: xproto::SELECTION_REQUEST_EVENT,
            sequence: 0,
            time: x11rb::CURRENT_TIME,
            owner: ours,
            requestor: reader.window,
            selection: reader.atom("CLIPBOARD"),
            target: reader.atom(GNOME),
            property: reader.atom("PEER"),
        };
        reader.conn.send_event(false, ours, EventMask::NO_EVENT, request).unwrap();
        assert_eq!(reader.answered("a refusal").property, 0);
    }

    #[test]
    #[ignore = "needs Xvfb"]
    fn stopping_disconnects_the_board_and_gives_the_clipboard_up() {
        let x = Xvfb::start(&[]);
        let mut lumen = Lumen::on_empty(&x);
        let reader = Client::new(&x.name);
        lumen.board.publish(Order::Put(clip(Mode::Copy, &["/a"])));
        until("an owner", || (reader.owner() != 0).then_some(()));
        lumen.backend.stop();
        assert!(!lumen.board.post(1, Content::Nothing), "disconnected");
        until("its window to be gone", || (reader.owner() == 0).then_some(()));
    }

    #[test]
    #[ignore = "needs Xvfb"]
    fn a_display_that_goes_leaves_lumens_clipboard_alone() {
        let x = Xvfb::start(&[]);
        let lumen = Lumen::on_empty(&x);
        drop(x);
        until("the board to be disconnected", || (!lumen.board.post(1, Content::Nothing)).then_some(()));
    }

    #[test]
    #[ignore = "needs Xvfb"]
    fn without_xfixes_the_board_is_not_connected() {
        let x = Xvfb::start(&["-extension", "XFIXES"]);
        let lumen = Lumen::start(&x, LIST_TIMEOUT, None);
        let Setup::Running(worker) = &lumen.backend.state else { panic!("a thread") };
        until("the thread to give up", || worker.thread.as_ref().is_some_and(JoinHandle::is_finished).then_some(()));
        assert!(!lumen.board.post(1, Content::Nothing));
    }
}
