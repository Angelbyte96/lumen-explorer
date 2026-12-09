//! Files dragged over the window from other apps, and dropped on it, on X11.
//!
//! The twin of `wayland_dnd`: the frames light the folder under the drag as for
//! a drag inside Lumen and answer whether it would be taken. winit's own XDND
//! handling cannot do that: it answers every `XdndPosition` with accept and
//! `XdndActionPrivate`, drops the position and lets nobody tell it otherwise.
//! So Lumen speaks XDND (version 5, the target side) itself, on an X connection
//! of its own that a thread owns.
//!
//! XDND client messages are sent with an empty event mask, so only the client
//! that owns the target window ever gets them, and that is winit's connection.
//! The thread therefore creates a hidden window of its own and names it with
//! `XdndProxy` on winit's window: a source that follows the proxy (GTK, Qt and
//! Chromium all do) sends its messages to the hidden window, which this
//! connection owns.
//!
//! The source waits for the `XdndStatus` of a position before it sends the next
//! one, and what the answer is comes from the next frame: a position marks the
//! hover pending and asks for a repaint, and the frame's `answer` sends the
//! status. During such a drag the source holds the pointer: winit and egui get
//! no pointer events, so the position here is the only one there is.

use std::os::fd::AsRawFd;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::Duration;

use eframe::egui;
use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{self, AtomEnum, ClientMessageEvent, ConnectionExt as _, CreateWindowAux, EventMask, KeyButMask, PropMode, WindowClass};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

use crate::drag::{Drag, Keys};
use crate::fs::transfer::Mode;
use crate::ui::dnd::Outside;
use crate::wayland_dnd::parse_uri_list;

x11rb::atom_manager! {
    Atoms: AtomsCookie {
        XdndAware,
        XdndEnter,
        XdndPosition,
        XdndStatus,
        XdndLeave,
        XdndDrop,
        XdndFinished,
        XdndTypeList,
        XdndSelection,
        XdndProxy,
        XdndActionCopy,
        XdndActionMove,
        INCR,
        URI_LIST: b"text/uri-list",
        LUMEN_DND: b"LUMEN_DND",
    }
}

/// The XDND version spoken: 5 is the newest, and what winit announces.
const VERSION: u32 = 5;
/// The most of a list that is read: a drop of a few thousand files fits.
const MAX_LIST: usize = 4 << 20;
/// How long the thread waits on the socket before it looks at the stop flag.
const TICK: Duration = Duration::from_millis(50);
/// The most types read from a source's `XdndTypeList`.
const MAX_TYPES: u32 = 1024;

/// What an `XdndEnter` says.
#[derive(Debug, PartialEq, Eq)]
struct Enter {
    /// The window the drag comes from.
    source: u32,
    /// The XDND version of the source, at most `VERSION`.
    version: u32,
    /// The types it offers, when there are up to three of them.
    types: Vec<u32>,
    /// It offers more: they are in the source's `XdndTypeList`.
    listed: bool,
}

/// The data words of an `XdndEnter`: the source, its version in the top byte
/// of the next word (bit 0 set: more than three types, in `XdndTypeList`) and
/// up to three types.
fn parse_enter(data: [u32; 5]) -> Enter {
    Enter {
        source: data[0],
        version: (data[1] >> 24).min(VERSION),
        // 0 is no atom: an unused slot.
        types: data[2..5].iter().copied().filter(|&atom| atom != 0).collect(),
        listed: data[1] & 1 != 0,
    }
}

/// A root-window position packed as `x << 16 | y` in an `XdndPosition`.
fn unpack(word: u32) -> (i32, i32) {
    // Two signed 16-bit halves, though the protocol calls them unsigned.
    ((word >> 16) as u16 as i16 as i32, word as u16 as i16 as i32)
}

/// The keys held, from the modifier mask of the pointer.
fn keys_of(mask: u16) -> Keys {
    Keys { ctrl: mask & u16::from(KeyButMask::CONTROL) != 0, shift: mask & u16::from(KeyButMask::SHIFT) != 0 }
}

/// A position in window-local physical pixels, in egui points.
fn to_points(at: (i32, i32), ppp: f32) -> egui::Pos2 {
    if ppp <= 0.0 {
        return egui::pos2(at.0 as f32, at.1 as f32);
    }
    egui::pos2(at.0 as f32 / ppp, at.1 as f32 / ppp)
}

/// The action a drop would do: Ctrl forces a copy, Shift a move (Ctrl wins
/// when both are held), else what the target takes with no key held. `None`:
/// the target takes nothing.
fn action_for(verdict: Option<Mode>, keys: Keys) -> Option<Mode> {
    verdict?;
    Some(if keys.ctrl {
        Mode::Copy
    } else if keys.shift {
        Mode::Move
    } else {
        verdict?
    })
}

/// The atoms of the two actions Lumen answers with.
#[derive(Clone, Copy)]
struct Actions {
    copy: u32,
    mov: u32,
}

impl Actions {
    fn atom(self, mode: Mode) -> u32 {
        match mode {
            Mode::Copy => self.copy,
            Mode::Move => self.mov,
        }
    }
}

/// The data words of an `XdndStatus`: our window, accept bit and "keep sending
/// positions" bit, no rectangle, the action (0 when refused).
fn status_words(window: u32, action: Option<Mode>, actions: Actions) -> [u32; 5] {
    [window, u32::from(action.is_some()) | 2, 0, 0, action.map_or(0, |mode| actions.atom(mode))]
}

/// The data words of an `XdndFinished`: our window, whether the drop was
/// taken and the action done (0 when it was not).
fn finished_words(window: u32, action: Option<Mode>, actions: Actions) -> [u32; 5] {
    [window, u32::from(action.is_some()), action.map_or(0, |mode| actions.atom(mode)), 0, 0]
}

/// The paths in the property the source converted its list into, or `None`
/// when it cannot be taken whole: sent in increments (`INCR`), or reaching the
/// cap (its last line may be cut short into another file's name).
fn list_from(kind: u32, incr: u32, value: &[u8], bytes_after: u32) -> Option<Vec<PathBuf>> {
    // Type None: the property is not there.
    if kind == u32::from(AtomEnum::NONE) || kind == incr || bytes_after > 0 || value.len() >= MAX_LIST {
        return None;
    }
    Some(parse_uri_list(value))
}

/// What is known of the list of files of a drag.
#[derive(Debug, PartialEq, Eq)]
enum List {
    /// Not asked for yet: the first position does.
    New,
    /// Asked for: the answer is on its way.
    Asked,
    Read(Vec<PathBuf>),
    /// Not offered as files, or could not be read: the drag is refused.
    Failed,
}

/// A drag over the window.
struct Hover {
    /// Tells this drag from the one before it.
    id: u64,
    source: u32,
    /// The window the source addressed (the proxy, or winit's own): what its
    /// messages are answered from.
    window: u32,
    version: u32,
    list: List,
    /// Window-local, physical pixels.
    at: (i32, i32),
    keys: Keys,
    /// The time of the last position, for the selection.
    time: u32,
    /// A position the source waits for the status of.
    pending: bool,
    /// The last verdict told.
    answered: Option<Option<Mode>>,
    /// The last status accepted.
    accepted: bool,
    /// Let go over the window: the next frame decides.
    released: bool,
}

impl Hover {
    fn new(id: u64, source: u32, window: u32, version: u32, list: List) -> Hover {
        Hover { id, source, window, version, list, at: (0, 0), keys: Keys::default(), time: 0, pending: false, answered: None, accepted: false, released: false }
    }

    /// Whether the frame's verdict is to be told to the source: the list is
    /// read, the drag is not let go, and a position waits for its status or the
    /// verdict changed since it was told.
    fn needs_status(&self, verdict: Option<Mode>) -> bool {
        matches!(self.list, List::Read(_)) && !self.released && (self.pending || self.answered.is_some_and(|told| told != verdict))
    }

    /// Whether a drop is to be held for the next frame to decide: a status
    /// accepted it and the files are known. Else it is refused at once.
    fn takes_drop(&self) -> bool {
        self.accepted && matches!(&self.list, List::Read(paths) if !paths.is_empty())
    }
}

/// What the frames see of `hover`, or `None` while there is nothing to light
/// (the list is not read yet, or names no file here).
fn outside_of(hover: &Hover, ppp: f32) -> Option<Outside> {
    let List::Read(paths) = &hover.list else { return None };
    if paths.is_empty() {
        return None;
    }
    Some(Outside { drag: Drag { paths: paths.clone() }, at: to_points(hover.at, ppp), keys: hover.keys, released: hover.released })
}

/// The X side: the connection and what it made.
struct Wire {
    conn: RustConnection,
    atoms: Atoms,
    root: u32,
    /// The hidden window that takes the messages.
    proxy: u32,
    /// winit's window.
    window: u32,
}

/// What the thread and the frames share.
struct Shared {
    ctx: egui::Context,
    /// winit's window.
    window: u32,
    hover: Mutex<Option<Hover>>,
    /// Set by the thread once connected.
    wire: OnceLock<Wire>,
}

/// The X11 side of drag and drop in: nothing until the first frame shows an X11
/// window, nothing at all on Wayland and Windows.
#[derive(Default)]
pub struct Receiver {
    state: Setup,
}

#[derive(Default)]
enum Setup {
    /// No frame has told yet what the display is.
    #[default]
    Waiting,
    /// Not X11, or X11 without what is needed: nothing to do.
    Off,
    Running(Worker),
}

struct Worker {
    shared: Arc<Shared>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    /// The drag the frame that was just drawn saw let go: `answer` ends it.
    releasing: Option<u64>,
}

impl Receiver {
    /// Starts listening on the first frame whose window is an X11 one, and
    /// gives the drag from another app over the window, once its file list is
    /// read: where it is (in egui points), the keys held, and whether it was
    /// let go.
    pub fn poll(&mut self, frame: &eframe::Frame, ctx: &egui::Context) -> Option<Outside> {
        if matches!(self.state, Setup::Waiting) {
            match frame.display_handle().map(|handle| handle.as_raw()) {
                Ok(RawDisplayHandle::Xlib(_) | RawDisplayHandle::Xcb(_)) => {
                    let window = match frame.window_handle().map(|handle| handle.as_raw()) {
                        Ok(RawWindowHandle::Xlib(handle)) => handle.window as u32,
                        Ok(RawWindowHandle::Xcb(handle)) => handle.window.get(),
                        Ok(_) => 0,
                        // No handle yet: look again next frame.
                        Err(_) => return None,
                    };
                    self.state = if window == 0 { Setup::Off } else { Worker::start(window, ctx) };
                }
                Ok(_) => self.state = Setup::Off,
                Err(_) => {}
            }
        }
        let Setup::Running(worker) = &mut self.state else { return None };
        let ppp = ctx.pixels_per_point();
        let hover = worker.shared.hover.lock().ok()?;
        let outside = hover.as_ref().and_then(|hover| outside_of(hover, ppp));
        worker.releasing = hover.as_ref().filter(|hover| hover.released && outside.is_some()).map(|hover| hover.id);
        outside
    }

    /// After a frame, with the action its target takes with no key held
    /// (`None`: no target takes the files) and whether a target took the drop
    /// that frame. Tells the source when that changed, which shows its cursor
    /// of the action or the no-drop one; ends a drop that was let go.
    pub fn answer(&mut self, verdict: Option<Mode>, took: bool) {
        let Setup::Running(worker) = &mut self.state else { return };
        let releasing = worker.releasing.take();
        let Some(wire) = worker.shared.wire.get() else { return };
        let Ok(mut hover) = worker.shared.hover.lock() else { return };
        if let Some(id) = releasing {
            // The one the frame saw let go: a newer drag is not ended by it.
            if hover.as_ref().is_some_and(|hover| hover.id == id)
                && let Some(hover) = hover.take()
            {
                wire.finished(&hover, took.then(|| action_for(verdict, hover.keys)).flatten());
            }
        } else if let Some(hover) = hover.as_mut().filter(|hover| hover.needs_status(verdict)) {
            let action = action_for(verdict, hover.keys);
            wire.status(hover, action);
            hover.answered = Some(verdict);
            hover.pending = false;
            hover.accepted = action.is_some();
        }
        drop(hover);
        wire.flush();
    }

    /// After the list is drawn. Dragging files out of Lumen on X11 is not
    /// there yet: nothing is handed over.
    pub fn carry_out(&mut self, _ctx: &egui::Context) -> bool {
        false
    }

    /// Stops the thread, which takes `XdndProxy` off winit's window and
    /// destroys its own. Before the window goes: it must not touch the display
    /// once winit has closed it.
    pub fn stop(&mut self) {
        if let Setup::Running(worker) = std::mem::take(&mut self.state) {
            worker.stop.store(true, Ordering::Relaxed);
            if let Some(thread) = worker.thread {
                let _ = thread.join();
            }
        }
        self.state = Setup::Off;
    }
}

impl Worker {
    fn start(window: u32, ctx: &egui::Context) -> Setup {
        let shared = Arc::new(Shared { ctx: ctx.clone(), window, hover: Mutex::new(None), wire: OnceLock::new() });
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let (shared, stop) = (shared.clone(), stop.clone());
            std::thread::Builder::new().name("lumen-x11-dnd".into()).spawn(move || run(shared, stop))
        };
        match thread {
            Ok(thread) => Setup::Running(Worker { shared, stop, thread: Some(thread), releasing: None }),
            Err(err) => {
                eprintln!("[lumen] drag and drop from other apps is off: {err}");
                Setup::Off
            }
        }
    }
}

impl Wire {
    /// Connects, makes the hidden window and names it as winit's window's proxy.
    fn connect(window: u32) -> Result<Wire, Box<dyn std::error::Error>> {
        let (conn, screen) = x11rb::connect(None)?;
        let atoms = Atoms::new(&conn)?.reply()?;
        let root = conn.setup().roots.get(screen).ok_or("no screen")?.root;
        let proxy = conn.generate_id()?;
        // Input only, 1x1, never mapped: it exists to be named.
        conn.create_window(0, proxy, root, 0, 0, 1, 1, 0, WindowClass::INPUT_ONLY, 0, &CreateWindowAux::new())?;
        conn.change_property32(PropMode::REPLACE, proxy, atoms.XdndAware, AtomEnum::ATOM, &[VERSION])?;
        conn.change_property32(PropMode::REPLACE, proxy, atoms.XdndProxy, AtomEnum::WINDOW, &[proxy])?;
        // A source reads this on the window under the pointer, then checks that the proxy names itself.
        conn.change_property32(PropMode::REPLACE, window, atoms.XdndProxy, AtomEnum::WINDOW, &[proxy])?.check()?;
        conn.flush()?;
        Ok(Wire { conn, atoms, root, proxy, window })
    }

    fn actions(&self) -> Actions {
        Actions { copy: self.atoms.XdndActionCopy, mov: self.atoms.XdndActionMove }
    }

    fn flush(&self) {
        let _ = self.conn.flush();
    }

    /// Sends a client message of 32-bit words to `to`, with no event mask:
    /// the way XDND has it.
    fn send(&self, to: u32, kind: u32, data: [u32; 5]) {
        let _ = self.conn.send_event(false, to, EventMask::NO_EVENT, ClientMessageEvent::new(32, to, kind, data));
    }

    fn status(&self, hover: &Hover, action: Option<Mode>) {
        self.send(hover.source, self.atoms.XdndStatus, status_words(hover.window, action, self.actions()));
    }

    /// Tells the source the drop is over. Version 1 sources know no
    /// `XdndFinished`.
    fn finished(&self, hover: &Hover, action: Option<Mode>) {
        if hover.version >= 2 {
            self.send(hover.source, self.atoms.XdndFinished, finished_words(hover.window, action, self.actions()));
        }
    }
}

/// The thread: connects, then handles the events of the connection until told to stop.
fn run(shared: Arc<Shared>, stop: Arc<AtomicBool>) {
    match Wire::connect(shared.window) {
        Ok(wire) => {
            let _ = shared.wire.set(wire);
        }
        Err(err) => {
            eprintln!("[lumen] drag and drop from other apps is off: {err}");
            return;
        }
    }
    let Some(wire) = shared.wire.get() else { return };
    let mut events = Events { shared: &shared, wire, last: 0 };
    let fd = wire.conn.stream().as_raw_fd();
    while !stop.load(Ordering::Relaxed) {
        loop {
            match wire.conn.poll_for_event() {
                Ok(Some(event)) => events.handle(event),
                Ok(None) => break,
                Err(err) => {
                    eprintln!("[lumen] drag and drop from other apps stopped: {err}");
                    return;
                }
            }
        }
        wire.flush();
        let mut ready = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
        // SAFETY: one valid pollfd, and a count of one.
        unsafe { libc::poll(&mut ready, 1, TICK.as_millis() as i32) };
    }
    // Winit's window outlives this: no proxy left on it, and the hidden one goes.
    let _ = wire.conn.delete_property(wire.window, wire.atoms.XdndProxy);
    let _ = wire.conn.destroy_window(wire.proxy);
    wire.flush();
}

/// What the event handlers keep between events.
struct Events<'a> {
    shared: &'a Shared,
    wire: &'a Wire,
    /// The id of the last drag.
    last: u64,
}

impl Events<'_> {
    fn handle(&mut self, event: Event) {
        match event {
            Event::ClientMessage(message) if message.format == 32 => {
                let atoms = &self.wire.atoms;
                let data = message.data.as_data32();
                if message.type_ == atoms.XdndEnter {
                    self.entered(message.window, data);
                } else if message.type_ == atoms.XdndPosition {
                    self.moved(data);
                } else if message.type_ == atoms.XdndLeave {
                    self.left(data[0]);
                } else if message.type_ == atoms.XdndDrop {
                    self.dropped(data[0]);
                }
            }
            Event::SelectionNotify(notify) => self.converted(notify),
            _ => {}
        }
    }

    /// A drag enters `window`: follows it when it offers files; any other is
    /// refused as it moves. It replaces the one before.
    fn entered(&mut self, window: u32, data: [u32; 5]) {
        let enter = parse_enter(data);
        let (atoms, conn) = (&self.wire.atoms, &self.wire.conn);
        let mut types = enter.types;
        if enter.listed {
            let list = conn.get_property(false, enter.source, atoms.XdndTypeList, AtomEnum::ATOM, 0, MAX_TYPES).ok().and_then(|cookie| cookie.reply().ok());
            types = list.and_then(|reply| reply.value32().map(|atoms| atoms.collect())).unwrap_or_default();
        }
        let list = if types.contains(&atoms.URI_LIST) { List::New } else { List::Failed };
        self.last += 1;
        if let Ok(mut hover) = self.shared.hover.lock() {
            *hover = Some(Hover::new(self.last, enter.source, window, enter.version, list));
        }
    }

    /// The pointer of the drag moved: where it is in winit's window and which
    /// keys are held, then the status is due. The first position asks for the files.
    fn moved(&mut self, data: [u32; 5]) {
        let (wire, shared) = (self.wire, self.shared);
        let source = data[0];
        if !shared.hover.lock().is_ok_and(|hover| hover.as_ref().is_some_and(|hover| hover.source == source)) {
            return;
        }
        let (x, y) = unpack(data[2]);
        let at = wire.conn.translate_coordinates(wire.root, wire.window, x as i16, y as i16).ok().and_then(|cookie| cookie.reply().ok()).map(|reply| (reply.dst_x as i32, reply.dst_y as i32));
        let keys = wire.conn.query_pointer(wire.root).ok().and_then(|cookie| cookie.reply().ok()).map(|reply| keys_of(u16::from(reply.mask)));
        let Ok(mut hover) = shared.hover.lock() else { return };
        let Some(hover) = hover.as_mut().filter(|hover| hover.source == source && !hover.released) else { return };
        hover.at = at.unwrap_or(hover.at);
        hover.keys = keys.unwrap_or(hover.keys);
        hover.time = data[3];
        hover.pending = true;
        if hover.list == List::New {
            let asked = wire.conn.convert_selection(wire.proxy, wire.atoms.XdndSelection, wire.atoms.URI_LIST, wire.atoms.LUMEN_DND, hover.time);
            hover.list = if asked.is_ok() { List::Asked } else { List::Failed };
        }
        if hover.list == List::Failed {
            // Nothing a frame could add: say no now.
            wire.status(hover, None);
            hover.pending = false;
        }
        wire.flush();
        shared.ctx.request_repaint();
    }

    /// The files of the drag arrived in our property, or could not.
    fn converted(&mut self, notify: xproto::SelectionNotifyEvent) {
        let (wire, shared) = (self.wire, self.shared);
        let atoms = &wire.atoms;
        if notify.requestor != wire.proxy || notify.selection != atoms.XdndSelection || notify.target != atoms.URI_LIST {
            return;
        }
        let list = if notify.property == u32::from(AtomEnum::NONE) {
            None
        } else {
            let reply = wire.conn.get_property(true, wire.proxy, notify.property, AtomEnum::ANY, 0, (MAX_LIST / 4) as u32).ok().and_then(|cookie| cookie.reply().ok());
            reply.and_then(|reply| list_from(reply.type_, atoms.INCR, &reply.value, reply.bytes_after))
        };
        let Ok(mut hover) = shared.hover.lock() else { return };
        let Some(hover) = hover.as_mut().filter(|hover| hover.list == List::Asked) else { return };
        match list {
            Some(paths) => hover.list = List::Read(paths),
            None => {
                eprintln!("[lumen] reading the dragged files failed");
                hover.list = List::Failed;
                if hover.pending {
                    wire.status(hover, None);
                    hover.pending = false;
                    wire.flush();
                }
            }
        }
        shared.ctx.request_repaint();
    }

    /// The drag left the window (or was cancelled).
    fn left(&mut self, source: u32) {
        let Ok(mut hover) = self.shared.hover.lock() else { return };
        // Let go: the frame that saw it ends the drop, which a leave sent
        // after the drop must not take away.
        if hover.as_ref().is_some_and(|hover| hover.source != source || hover.released) {
            return;
        }
        *hover = None;
        drop(hover);
        self.shared.ctx.request_repaint();
    }

    /// The files were let go over the window: the next frame decides whether a
    /// target takes them. Not if no status accepted them, or the files are not known.
    fn dropped(&mut self, source: u32) {
        let Ok(mut hover) = self.shared.hover.lock() else { return };
        let Some(current) = hover.as_mut().filter(|hover| hover.source == source) else { return };
        if current.takes_drop() {
            current.released = true;
        } else if let Some(hover) = hover.take() {
            self.wire.finished(&hover, None);
            self.wire.flush();
        }
        drop(hover);
        self.shared.ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ACTIONS: Actions = Actions { copy: 71, mov: 72 };

    fn hover(list: List) -> Hover {
        Hover::new(1, 0x400001, 0x600002, 5, list)
    }

    fn read(paths: &[&str]) -> List {
        List::Read(paths.iter().map(PathBuf::from).collect())
    }

    #[test]
    fn an_enter_names_its_source_its_version_and_up_to_three_types() {
        let enter = parse_enter([0x400001, 5 << 24, 11, 12, 0]);
        assert_eq!(enter, Enter { source: 0x400001, version: 5, types: vec![11, 12], listed: false }, "the empty slot is no type");
        let enter = parse_enter([0x400001, 3 << 24, 11, 12, 13]);
        assert_eq!(enter, Enter { source: 0x400001, version: 3, types: vec![11, 12, 13], listed: false });
    }

    #[test]
    fn more_than_three_types_are_in_the_type_list() {
        let enter = parse_enter([0x400001, 5 << 24 | 1, 11, 12, 13]);
        assert!(enter.listed);
        assert_eq!(enter.version, 5, "bit 0 is not part of the version");
    }

    #[test]
    fn a_newer_version_is_spoken_as_ours() {
        assert_eq!(parse_enter([1, 9 << 24, 0, 0, 0]).version, 5);
        assert_eq!(parse_enter([1, 2 << 24, 0, 0, 0]).version, 2);
    }

    #[test]
    fn a_position_is_packed_x_then_y_and_may_be_negative() {
        assert_eq!(unpack(100 << 16 | 50), (100, 50));
        assert_eq!(unpack(0), (0, 0));
        assert_eq!(unpack(0xFFFF_0005), (-1, 5), "left of the screen's origin");
        assert_eq!(unpack(7 << 16 | 0xFFFE), (7, -2), "above it");
    }

    #[test]
    fn shift_and_control_in_the_mask_are_the_keys() {
        let shift = u16::from(KeyButMask::SHIFT);
        let control = u16::from(KeyButMask::CONTROL);
        assert_eq!(keys_of(0), Keys::default());
        assert_eq!(keys_of(shift), Keys { ctrl: false, shift: true });
        assert_eq!(keys_of(control), Keys { ctrl: true, shift: false });
        assert_eq!(keys_of(shift | control), Keys { ctrl: true, shift: true });
        let others = u16::from(KeyButMask::MOD1 | KeyButMask::LOCK | KeyButMask::BUTTON1);
        assert_eq!(keys_of(others), Keys::default(), "Alt, Caps Lock and the button are not keys of the drag");
    }

    #[test]
    fn pixels_become_points_whatever_the_scale_and_the_zoom() {
        assert_eq!(to_points((100, 50), 1.0), egui::pos2(100.0, 50.0));
        assert_eq!(to_points((100, 50), 2.0), egui::pos2(50.0, 25.0));
        assert_eq!(to_points((100, 50), 0.5), egui::pos2(200.0, 100.0), "zoomed out");
        assert_eq!(to_points((-4, 50), 1.0), egui::pos2(-4.0, 50.0));
        assert_eq!(to_points((100, 50), 0.0), egui::pos2(100.0, 50.0), "no scale yet: unchanged");
    }

    #[test]
    fn the_keys_force_the_action_else_the_verdict_stands() {
        let (none, shift, ctrl) = (Keys::default(), Keys { ctrl: false, shift: true }, Keys { ctrl: true, shift: false });
        assert_eq!(action_for(Some(Mode::Move), none), Some(Mode::Move));
        assert_eq!(action_for(Some(Mode::Copy), none), Some(Mode::Copy));
        assert_eq!(action_for(Some(Mode::Copy), shift), Some(Mode::Move), "Shift forces a move");
        assert_eq!(action_for(Some(Mode::Move), ctrl), Some(Mode::Copy), "Ctrl forces a copy");
        assert_eq!(action_for(Some(Mode::Move), Keys { ctrl: true, shift: true }), Some(Mode::Copy), "Ctrl wins");
        assert_eq!(action_for(None, none), None);
        assert_eq!(action_for(None, shift), None, "a refusal stays one whatever is held");
        assert_eq!(action_for(None, ctrl), None);
    }

    #[test]
    fn a_status_accepts_with_the_action_and_asks_for_more_positions_or_refuses() {
        assert_eq!(status_words(0x600002, Some(Mode::Move), ACTIONS), [0x600002, 3, 0, 0, 72]);
        assert_eq!(status_words(0x600002, Some(Mode::Copy), ACTIONS), [0x600002, 3, 0, 0, 71]);
        assert_eq!(status_words(0x600002, None, ACTIONS), [0x600002, 2, 0, 0, 0], "not accepted, action 0");
    }

    #[test]
    fn a_finished_says_whether_the_drop_was_taken_and_how() {
        assert_eq!(finished_words(0x600002, Some(Mode::Move), ACTIONS), [0x600002, 1, 72, 0, 0]);
        assert_eq!(finished_words(0x600002, Some(Mode::Copy), ACTIONS), [0x600002, 1, 71, 0, 0]);
        assert_eq!(finished_words(0x600002, None, ACTIONS), [0x600002, 0, 0, 0, 0]);
    }

    #[test]
    fn nothing_is_lit_until_the_list_has_arrived() {
        for list in [List::New, List::Asked, List::Failed, read(&[])] {
            assert!(outside_of(&hover(list), 1.0).is_none());
        }
        let mut hover = hover(read(&["/a", "/b"]));
        hover.at = (100, 50);
        hover.keys = Keys { ctrl: true, shift: false };
        let outside = outside_of(&hover, 2.0).expect("the list is known");
        assert_eq!(outside.drag.paths, [PathBuf::from("/a"), PathBuf::from("/b")]);
        assert_eq!(outside.at, egui::pos2(50.0, 25.0));
        assert_eq!(outside.keys, Keys { ctrl: true, shift: false });
        assert!(!outside.released);
        hover.released = true;
        assert!(outside_of(&hover, 2.0).expect("still known").released);
    }

    #[test]
    fn a_status_is_due_for_a_position_or_a_changed_verdict_once_the_list_is_read() {
        let mut hover = hover(read(&["/a"]));
        assert!(!hover.needs_status(Some(Mode::Move)), "nothing is pending and nothing was told: the list had no position yet");
        hover.pending = true;
        assert!(hover.needs_status(Some(Mode::Move)), "a position waits for its status");
        hover.pending = false;
        hover.answered = Some(Some(Mode::Move));
        assert!(!hover.needs_status(Some(Mode::Move)), "the same verdict is not told again");
        assert!(hover.needs_status(Some(Mode::Copy)), "a changed verdict is");
        assert!(hover.needs_status(None), "a refusal is a change too");
        hover.answered = Some(None);
        assert!(!hover.needs_status(None));
        hover.pending = true;
        assert!(hover.needs_status(None), "a position is answered even with the same refusal");
    }

    #[test]
    fn no_status_is_due_before_the_list_is_read_or_once_let_go() {
        for list in [List::New, List::Asked, List::Failed] {
            let mut hover = hover(list);
            hover.pending = true;
            assert!(!hover.needs_status(Some(Mode::Move)));
        }
        let mut hover = hover(read(&["/a"]));
        hover.pending = true;
        hover.released = true;
        assert!(!hover.needs_status(Some(Mode::Move)), "after the drop a status is not expected");
    }

    #[test]
    fn a_drop_is_held_only_if_a_status_accepted_it_and_the_files_are_known() {
        let mut hover = hover(read(&["/a"]));
        assert!(!hover.takes_drop(), "no status accepted yet");
        hover.accepted = true;
        assert!(hover.takes_drop());
        for list in [List::New, List::Asked, List::Failed, read(&[])] {
            let mut hover = self::hover(list);
            hover.accepted = true;
            assert!(!hover.takes_drop());
        }
    }

    #[test]
    fn a_list_is_the_paths_of_its_file_uris() {
        let value = b"# a comment\r\nfile:///tmp/a%20b.txt\r\nfile://localhost/tmp/c\r\nhttps://example.com/x\r\n";
        assert_eq!(list_from(31, 99, value, 0), Some(vec![PathBuf::from("/tmp/a b.txt"), PathBuf::from("/tmp/c")]));
        assert_eq!(list_from(31, 99, b"", 0), Some(vec![]), "a list naming no file");
    }

    #[test]
    fn a_list_sent_in_increments_or_cut_at_the_cap_is_refused_whole() {
        assert_eq!(list_from(99, 99, b"file:///a\n", 0), None, "INCR");
        assert_eq!(list_from(31, 99, b"file:///a\n", 5), None, "more is left in the property");
        let long = vec![b'a'; MAX_LIST];
        assert_eq!(list_from(31, 99, &long, 0), None, "it reached the cap");
        assert!(list_from(31, 99, &long[..MAX_LIST - 1], 0).is_some(), "just under it");
    }

    #[test]
    fn a_list_of_none_is_no_list() {
        // A source that refuses the conversion sets the property to None (0).
        assert_eq!(list_from(0, 99, b"", 0), None);
    }
}
