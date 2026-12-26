//! The system clipboard on Wayland: carries the files of a `Board` to and from it.
//!
//! As `wayland_dnd`, a thread with a queue of its own on winit's display. The
//! `wl_data_device` is `wayland_dnd`'s, on loan (see `wayland_dnd::borrow`):
//! GNOME tells the selection to one data device of a client only.
//! `set_selection` takes the serial of a recent input event sent to this client,
//! which winit does not give out, so the thread keeps its own `wl_keyboard` and
//! `wl_pointer` (Copy may come from a menu).
//!
//! The compositor sends a client its own selection back: a private kind,
//! offered next to the files, tells it from another app's.

use std::io::Read;
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use eframe::egui;
use raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
use wayland_client::backend::WaylandError;
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_data_device_manager::WlDataDeviceManager;
use wayland_client::protocol::wl_data_offer::WlDataOffer;
use wayland_client::protocol::wl_data_source::{self, WlDataSource};
use wayland_client::protocol::wl_keyboard::{self, KeyState, WlKeyboard};
use wayland_client::protocol::wl_pointer::{self, ButtonState, WlPointer};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::protocol::wl_seat::{self, Capability, WlSeat};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum, delegate_noop};

use crate::clipboard::{Board, Clip, Content, Order, Whose};
use crate::file_clip::{self, GNOME_FILES};
use crate::fs::transfer::Mode;
use crate::portal::Transfer;
use crate::wayland_dnd::{self, Borrow, Borrowed, MAX_LIST, OFFERED, Told, WRITE_LIMIT, parse_uri_list, payload_for, pipe, write_within};

const URI_LIST: &str = "text/uri-list";
/// How long another app has to write its whole list.
const READ_LIMIT: Duration = Duration::from_secs(10);
/// As in `wayland_dnd`: another reader of the socket files our events without waking us.
const TICK: Duration = Duration::from_millis(50);

/// The Wayland side of the clipboard: nothing until the first frame shows a
/// Wayland window, nothing at all on X11.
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
    Running { stop: Arc<AtomicBool>, wake: Arc<Wake>, thread: JoinHandle<()> },
}

impl Backend {
    /// Every frame, before the keys are read. Connects to `board` on the first
    /// frame whose window is a Wayland one; does nothing on any other.
    pub fn poll(&mut self, frame: &eframe::Frame, ctx: &egui::Context, board: &Board) {
        if !matches!(self.state, Setup::Waiting) {
            return;
        }
        match frame.display_handle().map(|handle| handle.as_raw()) {
            Ok(RawDisplayHandle::Wayland(_)) => self.state = start(ctx, board),
            Ok(_) => self.state = Setup::Off,
            // No handle yet: look again next frame.
            Err(_) => {}
        }
    }

    /// Before the window goes: the thread must not touch the display once winit
    /// has closed it.
    pub fn stop(&mut self) {
        if let Setup::Running { stop, wake, thread } = std::mem::replace(&mut self.state, Setup::Off) {
            stop.store(true, Ordering::Relaxed);
            wake.notify();
            let _ = thread.join();
        }
    }
}

fn off(err: impl std::fmt::Display) -> Setup {
    eprintln!("[lumen] the system clipboard is off: {err}");
    Setup::Off
}

fn start(ctx: &egui::Context, board: &Board) -> Setup {
    let wake = match Wake::new() {
        Ok(wake) => Arc::new(wake),
        Err(err) => return off(err),
    };
    let stop = Arc::new(AtomicBool::new(false));
    let thread = {
        let (ctx, board, wake, stop) = (ctx.clone(), board.clone(), wake.clone(), stop.clone());
        std::thread::Builder::new().name("lumen-wayland-clipboard".into()).spawn(move || {
            if let Err(err) = run(ctx, board, wake, &stop) {
                eprintln!("[lumen] the system clipboard stopped: {err}");
            }
        })
    };
    match thread {
        Ok(thread) => Setup::Running { stop, wake, thread },
        Err(err) => off(err),
    }
}

/// A kind no other process offers.
fn private_kind() -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    format!("application/x-lumen-clipboard-{}-{}", std::process::id(), now.as_nanos())
}

/// Disconnects the board however the thread ends, so Lumen's own clipboard
/// works alone from then on.
struct Gone(Board, egui::Context);

impl Drop for Gone {
    fn drop(&mut self) {
        self.0.disconnect();
        // A paste may wait for the list this was reading.
        self.1.request_repaint();
    }
}

/// An eventfd: wakes the thread out of its wait without ever blocking the waker.
struct Wake(OwnedFd);

impl Wake {
    fn new() -> std::io::Result<Wake> {
        // SAFETY: eventfd takes no pointers.
        let fd = unsafe { libc::eventfd(0, libc::EFD_NONBLOCK | libc::EFD_CLOEXEC) };
        if fd < 0 {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: a descriptor just made and owned by nobody else.
        Ok(Wake(unsafe { OwnedFd::from_raw_fd(fd) }))
    }

    fn notify(&self) {
        let one = 1u64.to_ne_bytes();
        // SAFETY: eight bytes from a live buffer, to an open eventfd. A full
        // counter (EAGAIN) already says "woken".
        unsafe { libc::write(self.0.as_raw_fd(), one.as_ptr().cast(), one.len()) };
    }

    fn drain(&self) {
        let mut count = [0u8; 8];
        // SAFETY: eight bytes into a live buffer, from an open eventfd that
        // never blocks.
        unsafe { libc::read(self.0.as_raw_fd(), count.as_mut_ptr().cast(), count.len()) };
    }
}

/// The lists the reader threads are done with, each with the generation of its offer.
type Lists = Arc<Mutex<Vec<(u64, Content)>>>;

/// What `wayland_dnd`'s thread told, not looked at yet.
type Inbox = Arc<Mutex<Vec<Told>>>;

/// What the thread owns. Only it posts to the board, so what it posts is in the
/// order it learned it.
struct State {
    borrowed: Borrowed,
    ctx: egui::Context,
    board: Board,
    wake: Arc<Wake>,
    lists: Lists,
    manager: WlDataDeviceManager,
    keyboard: Option<WlKeyboard>,
    pointer: Option<WlPointer>,
    serial: Serial,
    ledger: Ledger,
    sources: Sources<WlDataSource>,
    /// The offer of the current selection, destroyed when the next one comes.
    offer: Option<WlDataOffer>,
    logged: bool,
}

/// What a source of Lumen's serves.
struct SourceData {
    order: u64,
    clip: Arc<Clip>,
    transfer: Arc<Transfer>,
}

/// Gives the data device back however the thread ends.
struct GiveBack;

impl Drop for GiveBack {
    fn drop(&mut self) {
        wayland_dnd::give_back();
    }
}

/// The thread: borrows the data device once `wayland_dnd` has it, then lives in
/// its queue until told to stop.
fn run(ctx: egui::Context, board: Board, wake: Arc<Wake>, stop: &AtomicBool) -> Result<(), String> {
    let inbox = Inbox::default();
    let (borrowed, held) = loop {
        let (inbox, wake) = (inbox.clone(), wake.clone());
        let listen = move |told| {
            inbox.lock().unwrap_or_else(PoisonError::into_inner).push(told);
            wake.notify();
        };
        match wayland_dnd::borrow(listen) {
            Borrow::Lent(borrowed, held) => break (borrowed, held),
            // `wayland_dnd` has said why.
            Borrow::Gone => return Ok(()),
            Borrow::NotYet if stop.load(Ordering::Relaxed) => return Ok(()),
            Borrow::NotYet => std::thread::sleep(TICK),
        }
    };
    let _loan = GiveBack;
    let failed = |err: &dyn std::fmt::Display| err.to_string();
    let (globals, mut queue): (_, EventQueue<State>) = registry_queue_init(&borrowed.conn).map_err(|err| failed(&err))?;
    let qh = queue.handle();
    // Its events bring the keyboard and the pointer.
    globals.bind::<WlSeat, _, _>(&qh, 1..=5, ()).map_err(|err| failed(&err))?;
    let manager = globals.bind::<WlDataDeviceManager, _, _>(&qh, 1..=3, ()).map_err(|err| failed(&err))?;
    let state = State {
        borrowed,
        ctx,
        board: board.clone(),
        wake: wake.clone(),
        lists: Arc::default(),
        manager,
        keyboard: None,
        pointer: None,
        serial: Serial::default(),
        ledger: Ledger::new(private_kind()),
        sources: Sources::default(),
        offer: None,
        logged: false,
    };
    let notify = wake.clone();
    board.connect(move || notify.notify());
    let _gone = Gone(board, state.ctx.clone());
    live(state, &mut queue, &inbox, held.into_iter().collect(), stop)
}

/// Carries the board and the clipboard to each other until told to stop.
fn live(mut state: State, queue: &mut EventQueue<State>, inbox: &Inbox, mut told: Vec<Told>, stop: &AtomicBool) -> Result<(), String> {
    let qh = queue.handle();
    let failed = |err: &dyn std::fmt::Display| err.to_string();
    loop {
        // Taken before the dispatch: a `cancelled` sent before an answer in
        // here is in our queue by now, and is seen first.
        told.append(&mut inbox.lock().unwrap_or_else(PoisonError::into_inner));
        queue.dispatch_pending(&mut state).map_err(|err| failed(&err))?;
        if stop.load(Ordering::Relaxed) {
            break;
        }
        if !told.drain(..).all(|told| state.heed(told)) {
            return Ok(());
        }
        state.deliver();
        if let Some(order) = state.board.take_order() {
            match order.needs() {
                None => {
                    // Numbered before the dispatch: a selection that waits is older
                    // than the order. The event of the key that gave it may wait too.
                    let number = state.ledger.order();
                    queue.dispatch_pending(&mut state).map_err(|err| failed(&err))?;
                    state.carry_out(number, order, &qh);
                }
                Some(about) => {
                    // Decided on the newest selection the compositor told of.
                    told.append(&mut inbox.lock().unwrap_or_else(PoisonError::into_inner));
                    queue.dispatch_pending(&mut state).map_err(|err| failed(&err))?;
                    if !told.drain(..).all(|told| state.heed(told)) {
                        return Ok(());
                    }
                    if state.ledger.up(about, state.sources.current().is_some()) {
                        let number = state.ledger.order();
                        state.carry_out(number, order, &qh);
                    }
                }
            }
        }
        match state.borrowed.conn.flush() {
            Ok(()) | Err(WaylandError::Io(_)) => {}
            Err(err) => return Err(failed(&err)),
        }
        // None: events are waiting in the queue already.
        let Some(guard) = queue.prepare_read() else { continue };
        let mut fds = [guard.connection_fd().as_raw_fd(), state.wake.0.as_raw_fd()].map(|fd| libc::pollfd { fd, events: libc::POLLIN, revents: 0 });
        // SAFETY: two valid pollfds, and the count says so.
        let ready = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, TICK.as_millis() as i32) };
        if ready > 0 && fds[0].revents != 0 {
            match guard.read() {
                Ok(_) => {}
                // Another reader took what was there.
                Err(WaylandError::Io(err)) if err.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(err) => return Err(failed(&err)),
            }
        }
        // Without data the guard is dropped, which cancels the read.
        if ready > 0 && fds[1].revents != 0 {
            state.wake.drain();
        }
    }
    state.close();
    Ok(())
}

impl State {
    /// `false`: `wayland_dnd`'s thread ended, and this one has nothing left.
    fn heed(&mut self, told: Told) -> bool {
        match told {
            Told::Selection(offer) => self.selected(offer),
            Told::Settled(number) => self.settled(number),
            Told::Gone => {
                self.close();
                return false;
            }
        }
        true
    }

    fn post(&self, id: u64, content: Content) {
        if self.board.post(id, content) {
            self.ctx.request_repaint();
        }
    }

    /// Posts the lists that were read, unless something newer came meanwhile.
    fn deliver(&mut self) {
        let lists = std::mem::take(&mut *self.lists.lock().unwrap_or_else(PoisonError::into_inner));
        for (generation, content) in lists {
            if self.ledger.current(generation) {
                self.post(generation, content);
            }
        }
    }

    fn carry_out(&mut self, number: u64, order: Order, qh: &QueueHandle<Self>) {
        match (order, self.serial.0) {
            (Order::Put(clip) | Order::Rest(clip), Some(serial)) => {
                let data = SourceData { order: number, clip: Arc::new(clip), transfer: Arc::new(Transfer::new()) };
                let source = self.manager.create_data_source(qh, data);
                for kind in offered(self.ledger.own_kind()) {
                    source.offer(kind);
                }
                self.borrowed.device.set_selection(Some(&source), serial);
                destroy(self.sources.put(number, source));
            }
            (Order::Clear(_), Some(serial)) => {
                self.borrowed.device.set_selection(None, serial);
                self.drop_sources();
            }
            (_, None) => {
                self.drop_sources();
                self.fail("no key or button press to copy with yet");
            }
        }
        // Answered once the compositor has processed the order: what comes
        // before the answer is older than it.
        self.borrowed.sync(number);
    }

    fn fail(&mut self, why: &str) {
        if !std::mem::replace(&mut self.logged, true) {
            eprintln!("[lumen] copying to the system clipboard failed: {why}");
        }
    }

    fn settled(&mut self, number: u64) {
        self.ledger.settle(number);
        destroy(self.sources.settled(number));
    }

    /// Whether there was a source to destroy.
    fn drop_sources(&mut self) -> bool {
        let sources = self.sources.clear();
        let any = !sources.is_empty();
        destroy(sources);
        any
    }

    /// Something else is on the clipboard now.
    fn displaced(&mut self) {
        if self.drop_sources() {
            self.ledger.lost();
        }
    }

    fn selected(&mut self, offer: Option<(WlDataOffer, Vec<String>)>) {
        if let Some(old) = self.offer.take() {
            old.destroy();
        }
        let (offer, kinds) = offer.unzip();
        match self.ledger.selection(kinds.as_deref()) {
            Selection::Earlier | Selection::Own => {}
            Selection::Nothing(generation) => {
                self.displaced();
                self.post(generation, Content::Nothing);
            }
            Selection::Read(kind, generation) => {
                self.displaced();
                self.post(generation, Content::Reading);
                if let Some(Err(err)) = offer.as_ref().map(|offer| self.read(offer, kind, generation)) {
                    eprintln!("[lumen] reading the clipboard failed: {err}");
                    self.post(generation, Content::Nothing);
                }
            }
        }
        self.offer = offer;
    }

    /// Asks for `kind` of `offer` and reads it on a thread of its own.
    fn read(&self, offer: &WlDataOffer, kind: &'static str, generation: u64) -> std::io::Result<()> {
        let (read, write) = pipe().ok_or_else(std::io::Error::last_os_error)?;
        offer.receive(kind.into(), write.as_fd());
        // The other end is the source's now; ours must close or the read never ends.
        drop(write);
        let _ = self.borrowed.conn.flush();
        let (lists, wake) = (self.lists.clone(), self.wake.clone());
        std::thread::Builder::new().name("lumen-wayland-clipboard-read".into()).spawn(move || {
            let content = match read_within(read, READ_LIMIT, MAX_LIST) {
                Ok(data) => content_of(kind, &data),
                Err(err) => {
                    eprintln!("[lumen] reading the clipboard failed: {err}");
                    Content::Nothing
                }
            };
            lists.lock().unwrap_or_else(PoisonError::into_inner).push((generation, content));
            wake.notify();
        })?;
        Ok(())
    }

    /// The source of order `number` is no longer the clipboard's.
    fn cancelled(&mut self, number: u64) {
        // A replaced source is cancelled too: that one is no news.
        if self.sources.current() != Some(number) {
            return;
        }
        match self.ledger.cancelled(number) {
            Cancelled::Refused => {
                destroy(self.sources.refused(number));
                self.fail("the compositor refused it");
            }
            Cancelled::Superseded => self.displaced(),
            Cancelled::Taken => {
                self.displaced();
                let generation = self.ledger.emptied();
                self.post(generation, Content::Nothing);
            }
        }
    }

    fn close(&mut self) {
        self.drop_sources();
        if let Some(offer) = self.offer.take() {
            offer.destroy();
        }
        if let Some(keyboard) = self.keyboard.take().filter(|keyboard| keyboard.version() >= 3) {
            keyboard.release();
        }
        if let Some(pointer) = self.pointer.take().filter(|pointer| pointer.version() >= 3) {
            pointer.release();
        }
        let _ = self.borrowed.conn.flush();
    }
}

fn destroy(sources: impl IntoIterator<Item = WlDataSource>) {
    sources.into_iter().for_each(|source| source.destroy());
}

/// The kinds a source of Lumen's offers, in the order of preference.
fn offered(own: String) -> Vec<String> {
    std::iter::once(GNOME_FILES).chain(OFFERED).map(String::from).chain([own]).collect()
}

/// What to write to an app that asked for `kind`; `None` writes nothing.
fn payload(kind: &str, clip: &Clip, transfer: &Transfer) -> Option<Vec<u8>> {
    if kind == GNOME_FILES { Some(file_clip::encode(clip)) } else { payload_for(kind, &clip.paths, transfer) }
}

/// Writes on a thread of its own, as `wayland_dnd` does for a drag.
fn serve(data: &SourceData, kind: String, fd: OwnedFd) {
    let (clip, transfer) = (data.clip.clone(), data.transfer.clone());
    let writer = std::thread::Builder::new().name("lumen-wayland-clipboard-write".into()).spawn(move || {
        // Nothing to write (the private kind, a portal that failed): the descriptor closes.
        let Some(bytes) = payload(&kind, &clip, &transfer) else { return };
        match write_within(fd, &bytes, WRITE_LIMIT) {
            Ok(()) => {}
            // The receiver closed its end: it has what it wanted, or gave up.
            Err(err) if err.kind() == std::io::ErrorKind::BrokenPipe => {}
            Err(err) => eprintln!("[lumen] sending the copied files failed: {err}"),
        }
    });
    if let Err(err) = writer {
        eprintln!("[lumen] sending the copied files failed: {err}");
    }
}

/// The kind to ask another app for: GNOME's list says whether the files were cut.
fn kind_to_read(offered: &[String]) -> Option<&'static str> {
    [GNOME_FILES, URI_LIST].into_iter().find(|&kind| offered.iter().any(|offer| offer == kind))
}

/// All that is written to the pipe `fd`, given up on after `limit` and refused
/// from `cap` bytes on: a list cut short may name another file.
fn read_within(fd: OwnedFd, limit: Duration, cap: u64) -> std::io::Result<Vec<u8>> {
    let end = Instant::now() + limit;
    let mut source = std::fs::File::from(fd);
    let mut data = Vec::new();
    let mut chunk = [0u8; 16 << 10];
    loop {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(std::io::ErrorKind::TimedOut.into());
        }
        let mut pollfd = libc::pollfd { fd: source.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        // SAFETY: one valid pollfd, and the count says so. Rounded up so a
        // fraction of a millisecond left is not a busy loop.
        let ready = unsafe { libc::poll(&mut pollfd, 1, left.as_millis().min(i32::MAX as u128 - 1) as i32 + 1) };
        // Nothing yet, or interrupted: the time left decides.
        if ready <= 0 {
            continue;
        }
        // Data or the source's end closed: this read does not block.
        let read = source.read(&mut chunk)?;
        if read == 0 {
            return Ok(data);
        }
        data.extend_from_slice(&chunk[..read]);
        if data.len() as u64 >= cap {
            return Err(std::io::Error::other("the list of files is too long"));
        }
    }
}

/// What a list of `kind` puts on Lumen's clipboard.
fn content_of(kind: &str, data: &[u8]) -> Content {
    let clip = if kind == GNOME_FILES {
        file_clip::decode(data)
    } else {
        let paths = parse_uri_list(data);
        (!paths.is_empty()).then_some(Clip { paths, mode: Mode::Copy })
    };
    clip.map_or(Content::Nothing, Content::Files)
}

/// The newest serial of an input event sent to Lumen. They count up and wrap.
#[derive(Default)]
struct Serial(Option<u32>);

impl Serial {
    fn saw(&mut self, serial: u32) {
        if self.0.is_none_or(|newest| serial.wrapping_sub(newest) < u32::MAX / 2) {
            self.0 = Some(serial);
        }
    }
}

/// What a new selection asks for.
#[derive(Debug, PartialEq)]
enum Selection {
    /// Older than an order of Lumen's: ignored.
    Earlier,
    Own,
    /// Files of another app: read this kind, for this generation.
    Read(&'static str, u64),
    /// No files, as of this generation.
    Nothing(u64),
}

/// Why a source was cancelled.
#[derive(Debug, PartialEq)]
enum Cancelled {
    /// Before the compositor answered for it: it never was on the clipboard.
    Refused,
    /// A newer order of Lumen's is on its way.
    Superseded,
    /// Another app took the clipboard, or cleared it.
    Taken,
}

/// Lumen's sources, each with the number of the order that made it. The one
/// before the newest is kept until the compositor answered for the newest: a
/// window without focus is refused, and destroying what it replaces would leave
/// GNOME's own text copy of it on the clipboard.
struct Sources<T> {
    newest: Option<(u64, T)>,
    before: Option<(u64, T)>,
}

impl<T> Default for Sources<T> {
    fn default() -> Self {
        Sources { newest: None, before: None }
    }
}

impl<T> Sources<T> {
    /// The order whose source Lumen has on the clipboard.
    fn current(&self) -> Option<u64> {
        self.newest.as_ref().map(|(order, _)| *order)
    }

    /// Returns the source to destroy, as do the rest.
    fn put(&mut self, order: u64, source: T) -> Option<T> {
        let older = std::mem::replace(&mut self.before, self.newest.replace((order, source)));
        older.map(|(_, source)| source)
    }

    fn settled(&mut self, order: u64) -> Option<T> {
        if self.current() != Some(order) {
            return None;
        }
        self.before.take().map(|(_, source)| source)
    }

    fn refused(&mut self, order: u64) -> Option<T> {
        if self.current() != Some(order) {
            return None;
        }
        std::mem::replace(&mut self.newest, self.before.take()).map(|(_, source)| source)
    }

    fn clear(&mut self) -> Vec<T> {
        [self.newest.take(), self.before.take()].into_iter().flatten().map(|(_, source)| source).collect()
    }
}

/// Which of Lumen's orders and the system's selections is the newest.
#[derive(Default)]
struct Ledger {
    id: String,
    /// Moves when another app takes the clipboard from Lumen, so a clipboard
    /// manager offering again what Lumen had is not mistaken for Lumen.
    taken: u64,
    /// Moves with every selection and order: a list read for an older one is
    /// dropped. It is the id the frames know another app's selection by.
    generation: u64,
    /// The generation of the selection up, when it is not Lumen's.
    theirs: Option<u64>,
    /// Orders taken, and the last one the compositor answered for.
    ordered: u64,
    settled: u64,
}

impl Ledger {
    fn new(id: String) -> Ledger {
        Ledger { id, ..Ledger::default() }
    }

    fn own_kind(&self) -> String {
        format!("{}-{}", self.id, self.taken)
    }

    fn order(&mut self) -> u64 {
        self.generation += 1;
        self.ordered += 1;
        self.theirs = None;
        self.ordered
    }

    fn settle(&mut self, order: u64) {
        self.settled = order;
    }

    /// A selection with these kinds, `None` for an empty clipboard.
    fn selection(&mut self, offered: Option<&[String]>) -> Selection {
        if self.ordered > self.settled {
            return Selection::Earlier;
        }
        let generation = self.emptied();
        let Some(offered) = offered else { return Selection::Nothing(generation) };
        if offered.contains(&self.own_kind()) {
            self.theirs = None;
            return Selection::Own;
        }
        kind_to_read(offered).map_or(Selection::Nothing(generation), |kind| Selection::Read(kind, generation))
    }

    /// Another app's selection is up from here, or none: its generation.
    fn emptied(&mut self) -> u64 {
        self.generation += 1;
        self.theirs = Some(self.generation);
        self.generation
    }

    /// Whether `about` is still on the clipboard, as far as the compositor told;
    /// `holds`: a source of Lumen's is on it.
    fn up(&self, about: Whose, holds: bool) -> bool {
        match about {
            Whose::Lumen => holds,
            Whose::Other(id) => self.theirs == Some(id),
        }
    }

    fn cancelled(&self, order: u64) -> Cancelled {
        if order > self.settled {
            Cancelled::Refused
        } else if self.ordered > self.settled {
            Cancelled::Superseded
        } else {
            Cancelled::Taken
        }
    }

    fn lost(&mut self) {
        self.taken += 1;
    }


    fn current(&self, generation: u64) -> bool {
        self.generation == generation
    }
}

impl Dispatch<WlDataSource, SourceData> for State {
    fn event(state: &mut Self, _: &WlDataSource, event: wl_data_source::Event, data: &SourceData, _: &Connection, _: &QueueHandle<Self>) {
        match event {
            wl_data_source::Event::Send { mime_type, fd } => serve(data, mime_type, fd),
            wl_data_source::Event::Cancelled => state.cancelled(data.order),
            _ => {}
        }
    }
}

impl Dispatch<WlSeat, ()> for State {
    fn event(state: &mut Self, seat: &WlSeat, event: wl_seat::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        let wl_seat::Event::Capabilities { capabilities: WEnum::Value(capabilities) } = event else { return };
        match (capabilities.contains(Capability::Keyboard), state.keyboard.is_some()) {
            (true, false) => state.keyboard = Some(seat.get_keyboard(qh, ())),
            (false, true) => {
                if let Some(keyboard) = state.keyboard.take().filter(|keyboard| keyboard.version() >= 3) {
                    keyboard.release();
                }
            }
            _ => {}
        }
        match (capabilities.contains(Capability::Pointer), state.pointer.is_some()) {
            (true, false) => state.pointer = Some(seat.get_pointer(qh, ())),
            (false, true) => {
                if let Some(pointer) = state.pointer.take().filter(|pointer| pointer.version() >= 3) {
                    pointer.release();
                }
            }
            _ => {}
        }
    }
}

/// Only the serials; the keymap's descriptor closes when its event is dropped.
impl Dispatch<WlKeyboard, ()> for State {
    fn event(state: &mut Self, _: &WlKeyboard, event: wl_keyboard::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match event {
            wl_keyboard::Event::Enter { serial, .. } => state.serial.saw(serial),
            wl_keyboard::Event::Key { serial, state: WEnum::Value(KeyState::Pressed), .. } => state.serial.saw(serial),
            _ => {}
        }
    }
}

impl Dispatch<WlPointer, ()> for State {
    fn event(state: &mut Self, _: &WlPointer, event: wl_pointer::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let wl_pointer::Event::Button { serial, state: WEnum::Value(ButtonState::Pressed), .. } = event {
            state.serial.saw(serial);
        }
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(_: &mut Self, _: &WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}

delegate_noop!(State: WlDataDeviceManager);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clipboard::Clip;
    use crate::file_clip::GNOME_FILES;
    use crate::fs::transfer::Mode;
    use crate::wayland_dnd::pipe;
    use std::io::Write;
    use std::time::Instant;

    fn kinds(mimes: &[&str]) -> Vec<String> {
        mimes.iter().map(|m| m.to_string()).collect()
    }

    #[test]
    fn the_gnome_list_is_read_first_then_the_uri_list_and_text_is_no_file() {
        assert_eq!(kind_to_read(&kinds(&["text/plain", "text/uri-list", GNOME_FILES])), Some(GNOME_FILES), "it says cut");
        assert_eq!(kind_to_read(&kinds(&["text/plain", "text/uri-list"])), Some("text/uri-list"));
        assert_eq!(kind_to_read(&kinds(&["text/plain;charset=utf-8", "UTF8_STRING", "text/plain"])), None);
        assert_eq!(kind_to_read(&[]), None);
    }

    #[test]
    fn a_list_of_either_kind_becomes_files_and_one_naming_none_is_nothing() {
        let files = |mode| Content::Files(Clip { paths: vec!["/a".into()], mode });
        assert_eq!(content_of(GNOME_FILES, b"cut\nfile:///a"), files(Mode::Move));
        assert_eq!(content_of("text/uri-list", b"file:///a\r\n"), files(Mode::Copy));
        assert_eq!(content_of("text/uri-list", b"https://x/a\r\n"), Content::Nothing);
        assert_eq!(content_of(GNOME_FILES, b""), Content::Nothing);
    }

    #[test]
    fn a_list_is_read_until_the_source_closes() {
        let (read, write) = pipe().expect("a pipe");
        let writer = std::thread::spawn(move || {
            let mut write = std::fs::File::from(write);
            write.write_all(b"copy\n").unwrap();
            std::thread::sleep(Duration::from_millis(30));
            write.write_all(b"file:///a").unwrap();
        });
        assert_eq!(read_within(read, Duration::from_secs(5), 1 << 20).unwrap(), b"copy\nfile:///a");
        writer.join().unwrap();
    }

    #[test]
    fn a_source_that_never_finishes_writing_is_given_up_on() {
        let (read, write) = pipe().expect("a pipe");
        let mut write = std::fs::File::from(write);
        write.write_all(b"copy\nfile:///a").unwrap();
        let started = Instant::now();
        let err = read_within(read, Duration::from_millis(200), 1 << 20).expect_err("still open");
        assert_eq!(err.kind(), std::io::ErrorKind::TimedOut);
        assert!(started.elapsed() < Duration::from_secs(5));
        drop(write);
    }

    #[test]
    fn a_list_that_reaches_the_cap_is_refused() {
        let (read, write) = pipe().expect("a pipe");
        std::fs::File::from(write).write_all(&[b'x'; 64]).unwrap();
        assert!(read_within(read, Duration::from_secs(5), 64).is_err());
        let (read, write) = pipe().expect("a pipe");
        std::fs::File::from(write).write_all(&[b'x'; 63]).unwrap();
        assert_eq!(read_within(read, Duration::from_secs(5), 64).unwrap().len(), 63);
    }

    #[test]
    fn the_newest_serial_is_kept_even_across_the_wrap() {
        let mut serial = Serial::default();
        assert_eq!(serial.0, None);
        serial.saw(10);
        serial.saw(12);
        serial.saw(11);
        assert_eq!(serial.0, Some(12));
        serial.saw(u32::MAX - 1);
        assert_eq!(serial.0, Some(12), "older than 12, before the wrap");
        let mut serial = Serial(Some(u32::MAX - 1));
        serial.saw(3);
        assert_eq!(serial.0, Some(3), "after the wrap");
    }

    fn ledger() -> Ledger {
        Ledger::new("application/x-lumen-test".into())
    }

    fn files() -> Vec<String> {
        kinds(&[GNOME_FILES, "text/uri-list"])
    }

    #[test]
    fn another_apps_files_are_read_and_anything_else_is_nothing() {
        let mut ledger = ledger();
        let Selection::Read(kind, generation) = ledger.selection(Some(&files())) else { panic!("files") };
        assert_eq!(kind, GNOME_FILES);
        assert!(ledger.current(generation));
        let Selection::Nothing(text) = ledger.selection(Some(&kinds(&["text/plain"]))) else { panic!("no files") };
        let Selection::Nothing(empty) = ledger.selection(None) else { panic!("empty") };
        assert!(generation < text && text < empty, "each selection has a newer id");
    }

    #[test]
    fn a_cut_is_taken_off_only_while_it_is_still_the_one_up() {
        let mut ledger = ledger();
        let Selection::Read(_, first) = ledger.selection(Some(&files())) else { panic!("files") };
        assert!(ledger.up(Whose::Other(first), false));
        let Selection::Read(_, second) = ledger.selection(Some(&files())) else { panic!("files") };
        assert!(!ledger.up(Whose::Other(first), false), "a newer selection");
        assert!(ledger.up(Whose::Other(second), false));
        let order = ledger.order();
        assert!(!ledger.up(Whose::Other(second), true), "Lumen's order took its place");
        assert!(ledger.up(Whose::Lumen, true));
        ledger.settle(order);
        let own = vec![ledger.own_kind()];
        assert_eq!(ledger.selection(Some(&own)), Selection::Own);
        assert!(!ledger.up(Whose::Other(second), true), "Lumen's own is up");
        assert!(!ledger.up(Whose::Lumen, false), "its source is gone");
        let emptied = ledger.emptied();
        assert!(ledger.up(Whose::Other(emptied), false) && !ledger.up(Whose::Other(second), false));
    }

    #[test]
    fn a_slow_read_never_overwrites_a_newer_selection_or_order() {
        let mut ledger = ledger();
        let Selection::Read(_, first) = ledger.selection(Some(&files())) else { panic!("files") };
        let Selection::Read(_, second) = ledger.selection(Some(&files())) else { panic!("files") };
        assert!(!ledger.current(first), "a newer selection");
        assert!(ledger.current(second));
        ledger.order();
        assert!(!ledger.current(second), "a newer order");
        ledger.selection(None);
        assert!(!ledger.current(second));
    }

    #[test]
    fn lumens_own_selection_is_not_news_and_another_lumens_is() {
        let mut ledger = ledger();
        let mut own = files();
        own.push(ledger.own_kind());
        assert_eq!(ledger.selection(Some(&own)), Selection::Own);
        let mut other = files();
        other.push("application/x-lumen-other".into());
        assert!(matches!(ledger.selection(Some(&other)), Selection::Read(..)));
    }

    #[test]
    fn once_another_app_took_the_clipboard_a_copy_of_lumens_old_offer_is_news() {
        // A clipboard manager that offers again every kind it saw.
        let mut ledger = ledger();
        let mut mirrored = files();
        mirrored.push(ledger.own_kind());
        ledger.lost();
        assert!(matches!(ledger.selection(Some(&mirrored)), Selection::Read(..)));
    }

    #[test]
    fn selections_from_before_an_order_was_processed_are_ignored() {
        let mut ledger = ledger();
        let first = ledger.order();
        assert_eq!(ledger.selection(Some(&files())), Selection::Earlier);
        let second = ledger.order();
        ledger.settle(first);
        assert_eq!(ledger.selection(None), Selection::Earlier, "the second order still waits");
        ledger.settle(second);
        assert!(matches!(ledger.selection(Some(&files())), Selection::Read(..)));
    }

    #[test]
    fn a_new_source_replaces_the_old_one_only_once_the_compositor_took_it() {
        let mut sources = Sources::default();
        assert_eq!(sources.put(1, "a"), None);
        assert_eq!(sources.settled(1), None);
        assert_eq!(sources.put(2, "b"), None, "a is kept until b is answered for");
        assert_eq!(sources.settled(2), Some("a"));
        assert_eq!(sources.put(3, "c"), None);
        assert_eq!(sources.refused(3), Some("c"), "refused: b is still the clipboard's");
        assert_eq!(sources.current(), Some(2));
        assert_eq!(sources.settled(3), None);
        assert_eq!(sources.clear(), ["b"]);
        assert_eq!(sources.current(), None);
    }

    #[test]
    fn clearing_drops_every_source_and_an_older_answer_drops_none() {
        let mut sources = Sources::default();
        sources.put(1, "a");
        sources.put(2, "b");
        assert_eq!(sources.settled(1), None, "a newer one waits");
        assert_eq!(sources.put(3, "c"), Some("a"), "two back: gone");
        assert_eq!(sources.clear(), ["c", "b"]);
        assert_eq!(sources.refused(3), None);
    }

    #[test]
    fn a_cancelled_source_was_refused_superseded_or_taken_over() {
        let mut ledger = ledger();
        let first = ledger.order();
        assert_eq!(ledger.cancelled(first), Cancelled::Refused, "before the compositor processed it");
        ledger.settle(first);
        assert_eq!(ledger.cancelled(first), Cancelled::Taken);
        ledger.order();
        assert_eq!(ledger.cancelled(first), Cancelled::Superseded, "Lumen's newer order wins");
    }

    #[test]
    fn the_gnome_list_is_offered_first_then_what_a_drag_offers_and_the_private_kind() {
        let kinds = offered("application/x-lumen-test-0".into());
        assert_eq!(kinds[0], GNOME_FILES);
        assert_eq!(kinds[1..kinds.len() - 1], OFFERED);
        assert_eq!(kinds.last().unwrap(), "application/x-lumen-test-0");
    }

    #[test]
    fn each_kind_is_answered_with_its_own_form_and_the_private_one_with_nothing() {
        let clip = Clip { paths: vec!["/a b".into()], mode: Mode::Move };
        let transfer = Transfer::with(Box::new(|_| Err("no bus".into())));
        assert_eq!(payload(GNOME_FILES, &clip, &transfer), Some(b"cut\nfile:///a%20b".to_vec()));
        assert_eq!(payload("text/uri-list", &clip, &transfer), Some(b"file:///a%20b\r\n".to_vec()));
        assert_eq!(payload("text/plain", &clip, &transfer), Some(b"/a b".to_vec()));
        assert_eq!(payload("application/x-lumen-test-0", &clip, &transfer), None);
    }

    #[test]
    fn a_thread_that_ends_leaves_lumens_clipboard_working_alone() {
        let board = Board::default();
        board.connect(|| {});
        drop(Gone(board.clone(), egui::Context::default()));
        assert!(!board.post(1, Content::Nothing));
    }

    #[test]
    fn a_wake_sent_before_the_wait_is_not_lost() {
        let wake = Wake::new().expect("an eventfd");
        wake.notify();
        wake.notify();
        let ready = || {
            let mut fd = libc::pollfd { fd: wake.0.as_raw_fd(), events: libc::POLLIN, revents: 0 };
            // SAFETY: one valid pollfd, and the count says so.
            unsafe { libc::poll(&mut fd, 1, 0) }
        };
        assert_eq!(ready(), 1);
        wake.drain();
        assert_eq!(ready(), 0);
    }
}
