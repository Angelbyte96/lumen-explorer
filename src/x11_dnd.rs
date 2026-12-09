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
//! connection owns. However the thread ends, that name is taken off and the
//! hidden window destroyed, and the frames stop answering for it: a proxy left
//! behind would leave every later drag without a status.
//!
//! The source waits for the `XdndStatus` of a position before it sends the next
//! one, and what the answer is comes from the next frame: a position marks the
//! hover pending and asks for a repaint, and the frame's `answer` sends the
//! status. During such a drag the source holds the pointer: winit and egui get
//! no pointer events, so the position here is the only one there is.
//!
//! What the source allows is its `XdndActionList`, read when the drag enters,
//! and then the action each position suggests: a copy-only source is never
//! answered with a move (Lumen takes the same keys as Windows: a copy). A hover
//! that is not let go must end on its own anyway: the source's window dying
//! (`DestroyNotify`) or its file list never arriving (a timeout) forgets it.
//!
//! The rules live in `Drags`, which speaks no X: the events move it, the frames
//! draw it and answer for it, and each step says what the wire is to do.

use std::os::fd::AsRawFd;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use eframe::egui;
use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{
    self, AtomEnum, ChangeWindowAttributesAux, ClientMessageEvent, ConnectionExt as _, CreateWindowAux, EventMask, KeyButMask, PropMode, WindowClass,
};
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
        XdndActionList,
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
/// The most actions read from a source's `XdndActionList`.
const MAX_ACTIONS: u32 = 16;
/// How long a source has to answer the file list before its drag is refused and
/// forgotten: one that never answers must not hold the hover forever.
const LIST_TIMEOUT: Duration = Duration::from_secs(5);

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

/// The keys that act on the drag: a source that allows no move takes a copy
/// whatever is held, as Windows does (`windows_drop::keys_of`), or a Ctrl-less
/// drag would move files the source only meant to copy.
fn keys_for(mask: u16, allowed_move: bool) -> Keys {
    if !allowed_move {
        return Keys { ctrl: true, shift: false };
    }
    keys_of(mask)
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

/// The action to answer the source with: what the drop does, unless the source
/// does not offer it, and then nothing (as Windows' `effect_of`). Answering an
/// action the source did not offer is a protocol error, and Lumen does the
/// action it answers, never another.
fn agreed(verdict: Option<Mode>, keys: Keys, allowed: Allowed) -> Option<Mode> {
    let wanted = action_for(verdict, keys)?;
    allowed.allows(wanted).then_some(wanted)
}

/// How a taken drop is reported to its source: `Copy` whenever the source
/// offers it, whatever the mode, because Lumen has already made the copy or the
/// move itself and the source must delete nothing. A source that deletes its
/// originals on `Move` would do it now, while the batch Lumen runs after this
/// frame is still going (a cross-disk copy could lose the file). A source that
/// offers no copy is answered with its move only when that is what Lumen did:
/// nothing else is invented.
fn finished_action(done: Option<Mode>, allowed: Allowed) -> Option<Mode> {
    let mode = done?;
    if allowed.copy {
        return Some(Mode::Copy);
    }
    (mode == Mode::Move && allowed.mov).then_some(Mode::Move)
}

/// The action an `XdndPosition` suggests: the source's own keys, usually.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Suggested {
    Copy,
    Move,
    /// None of them: ask, link, or no action at all.
    Other,
}

fn suggested(action: u32, copy: u32, mov: u32) -> Suggested {
    if action == copy {
        Suggested::Copy
    } else if action == mov {
        Suggested::Move
    } else {
        Suggested::Other
    }
}

/// Which of the two actions a source offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Allowed {
    copy: bool,
    mov: bool,
}

impl Allowed {
    /// A source that says nothing offers both.
    const BOTH: Allowed = Allowed { copy: true, mov: true };

    /// The actions of a source's `XdndActionList`.
    fn of(list: &[u32], copy: u32, mov: u32) -> Allowed {
        Allowed { copy: list.contains(&copy), mov: list.contains(&mov) }
    }

    fn allows(self, mode: Mode) -> bool {
        match mode {
            Mode::Copy => self.copy,
            Mode::Move => self.mov,
        }
    }

    /// Narrowed by a position's suggested action, for a source that listed no
    /// action (from `BOTH` at each position): it cannot suggest a move it does not allow. A source that listed
    /// its actions is not narrowed here: its suggestion is just its own keys.
    fn by_suggestion(self, suggested: Suggested) -> Allowed {
        match suggested {
            Suggested::Copy => Allowed { copy: self.copy, mov: false },
            Suggested::Move => Allowed { copy: false, mov: self.mov },
            Suggested::Other => self,
        }
    }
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
    /// The time the list was asked for at, and when: a source that never
    /// answers must not hold the drag forever.
    asked: Option<(u32, Instant)>,
    /// Window-local, physical pixels.
    at: (i32, i32),
    /// The modifier mask of the last position.
    mask: u16,
    /// What the source offers: an answer is never one it does not.
    allowed: Allowed,
    /// The actions come from the source's `XdndActionList`: its suggested
    /// action is then its own keys and says nothing of what it offers.
    listed: bool,
    /// A position the source waits for the status of.
    pending: bool,
    /// The last action told.
    answered: Option<Option<Mode>>,
    /// The last status accepted.
    accepted: bool,
    /// Let go over the window: the next frame decides.
    released: bool,
}

impl Hover {
    fn new(id: u64, source: u32, window: u32, version: u32, list: List) -> Hover {
        Hover {
            id,
            source,
            window,
            version,
            list,
            asked: None,
            at: (0, 0),
            mask: 0,
            allowed: Allowed::BOTH,
            listed: false,
            pending: false,
            answered: None,
            accepted: false,
            released: false,
        }
    }

    /// The keys that act on the drag.
    fn keys(&self) -> Keys {
        keys_for(self.mask, self.allowed.mov)
    }

    /// Whether `action` is to be told to the source: the list is read, the drag
    /// is not let go, and a position waits for its status or the action changed
    /// since it was told.
    fn needs_status(&self, action: Option<Mode>) -> bool {
        matches!(self.list, List::Read(_)) && !self.released && (self.pending || self.answered.is_some_and(|told| told != action))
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
    Some(Outside { drag: Drag { paths: paths.clone() }, at: to_points(hover.at, ppp), keys: hover.keys(), released: hover.released })
}

/// What the state decided the wire is to do.
#[derive(Debug, PartialEq, Eq)]
enum Out {
    /// A status for the source of the drag: the action, or `None` to refuse.
    Status { window: u32, source: u32, action: Option<Mode> },
    /// The drop is over for the source: whether it was taken, and how.
    Finished { window: u32, source: u32, version: u32, action: Option<Mode> },
    /// Ask the source of the drag for its file list, converted at `time`.
    Convert { time: u32 },
    /// Learn when the window of `source` dies (`on`), or stop learning.
    Watch { window: u32, on: bool },
    /// The frames have something to draw.
    Repaint,
}

/// The parts of a `SelectionNotify` this needs, without X.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Converted {
    requestor: u32,
    selection: u32,
    target: u32,
    property: u32,
    time: u32,
}

/// The drags over the window: the protocol's order and what each message means,
/// with no X and no display. The events move it, the frames draw it and answer
/// for it, and every step says what the wire is to do (`Out`).
#[derive(Default)]
struct Drags {
    /// The drag over the window: not let go yet, or let go and waiting for the
    /// frame that answers it.
    hover: Option<Hover>,
    /// The id of the last drag: tells a drag from the one before it.
    last: u64,
}

impl Drags {
    fn hover(&self) -> Option<&Hover> {
        self.hover.as_ref()
    }

    /// Ends the drag over the window, if any: a source whose drop was let go but
    /// never answered is told it was not taken first, or it would wait for its
    /// `XdndFinished` forever. Its window is not watched any more either.
    fn forget(&mut self) -> Vec<Out> {
        let Some(hover) = self.hover.take() else { return Vec::new() };
        let mut out = Vec::with_capacity(2);
        if hover.released {
            out.push(Out::Finished { window: hover.window, source: hover.source, version: hover.version, action: None });
        }
        out.push(Out::Watch { window: hover.source, on: false });
        out
    }

    /// A drag enters the window, replacing the one before it.
    fn enter(&mut self, _now: Instant, window: u32, enter: &Enter, offers_files: bool, allowed: Option<Allowed>) -> Vec<Out> {
        let mut out = self.forget();
        self.last += 1;
        let list = if offers_files { List::New } else { List::Failed };
        let mut hover = Hover::new(self.last, enter.source, window, enter.version, list);
        hover.allowed = allowed.unwrap_or(Allowed::BOTH);
        hover.listed = allowed.is_some();
        if offers_files {
            out.push(Out::Watch { window: enter.source, on: true });
        }
        self.hover = Some(hover);
        out.push(Out::Repaint);
        out
    }

    /// The pointer of the drag moved: where it is, the mask held and the action
    /// the source suggests.
    fn position(&mut self, now: Instant, source: u32, at: Option<(i32, i32)>, mask: Option<u16>, suggested: Suggested, time: u32) -> Vec<Out> {
        let Some(hover) = self.hover.as_mut().filter(|hover| hover.source == source && !hover.released) else { return Vec::new() };
        if let Some(at) = at {
            hover.at = at;
        }
        if let Some(mask) = mask {
            hover.mask = mask;
        }
        // A source that listed its actions keeps them: its suggestion is just
        // its own keys. One that listed none cannot suggest a move it does not
        // allow, so its suggestion is all there is to go by: this position's
        // alone, never narrowed further from the last one, since keys pressed
        // or let go in the dragging app change it mid-drag.
        if !hover.listed {
            hover.allowed = Allowed::BOTH.by_suggestion(suggested);
        }
        hover.pending = true;
        let mut out = Vec::new();
        if hover.list == List::New {
            hover.list = List::Asked;
            hover.asked = Some((time, now));
            out.push(Out::Convert { time });
        }
        if hover.list == List::Failed {
            // Nothing a frame could add: say no now.
            hover.pending = false;
            hover.answered = Some(None);
            out.push(Out::Status { window: hover.window, source, action: None });
        }
        out.push(Out::Repaint);
        out
    }

    /// The source's answer to the list conversion: the paths, or that the list
    /// could not be read.
    fn list(&mut self, list: Option<Vec<PathBuf>>) -> Vec<Out> {
        let asked = self.hover.as_ref().is_some_and(|hover| hover.list == List::Asked);
        if !asked {
            return Vec::new();
        }
        match list {
            Some(paths) => {
                if let Some(hover) = self.hover.as_mut() {
                    hover.list = List::Read(paths);
                }
                vec![Out::Repaint]
            }
            None => self.refused(),
        }
    }

    /// The list cannot be read: the drag is refused from now on, and a position
    /// waiting for its status is answered now.
    fn refused(&mut self) -> Vec<Out> {
        let Some(hover) = self.hover.as_mut() else { return Vec::new() };
        hover.list = List::Failed;
        let mut out = Vec::new();
        if hover.pending {
            hover.pending = false;
            hover.answered = Some(None);
            out.push(Out::Status { window: hover.window, source: hover.source, action: None });
        }
        out.push(Out::Repaint);
        out
    }

    /// Whether a `SelectionNotify` is the answer to the list of the drag now
    /// over the window: one of a drag that is over is stale and ignored.
    fn expects(&self, notify: &Converted, proxy: u32, selection: u32, target: u32) -> bool {
        self.hover.as_ref().is_some_and(|hover| {
            hover.list == List::Asked
                && hover.asked.is_some_and(|(time, _)| time == notify.time)
                && notify.requestor == proxy
                && notify.selection == selection
                && notify.target == target
        })
    }

    /// A source that never answers the list conversion must not hold the drag.
    fn deadline(&mut self, now: Instant) -> Vec<Out> {
        let late = self.hover.as_ref().is_some_and(|hover| {
            hover.list == List::Asked && hover.asked.is_some_and(|(_, asked)| now.saturating_duration_since(asked) >= LIST_TIMEOUT)
        });
        if !late {
            return Vec::new();
        }
        let mut out = self.refused();
        out.extend(self.forget());
        out
    }

    /// The window of the source died: nothing will end that drag on its own.
    fn destroyed(&mut self, window: u32) -> Vec<Out> {
        if !self.hover.as_ref().is_some_and(|hover| hover.source == window) {
            return Vec::new();
        }
        self.hover = None;
        vec![Out::Repaint]
    }

    /// The drag left the window, or was cancelled. One that was let go is not
    /// ended here: it still owes its source an `XdndFinished`.
    fn leave(&mut self, source: u32) -> Vec<Out> {
        if !self.hover.as_ref().is_some_and(|hover| hover.source == source && !hover.released) {
            return Vec::new();
        }
        let mut out = self.forget();
        out.push(Out::Repaint);
        out
    }

    /// The files were let go over the window: the next frame decides. Not if no
    /// status accepted them, or the files are not known: that drop is refused
    /// at once.
    fn dropped(&mut self, source: u32) -> Vec<Out> {
        let Some(hover) = self.hover.as_mut().filter(|hover| hover.source == source) else { return Vec::new() };
        if hover.takes_drop() {
            hover.released = true;
            return vec![Out::Repaint];
        }
        // No status accepted it, or its files are not known: the drop is
        // refused now, and nothing is held for a frame.
        let mut out = Vec::with_capacity(3);
        if let Some(hover) = self.hover.take() {
            out.push(Out::Finished { window: hover.window, source: hover.source, version: hover.version, action: None });
            out.push(Out::Watch { window: hover.source, on: false });
        }
        out.push(Out::Repaint);
        out
    }

    /// What a frame decided for the drag it saw, `id`: the action its target
    /// takes with no key held (`None`: nothing takes it) and whether a target
    /// took the drop.
    fn answered(&mut self, id: u64, verdict: Option<Mode>, took: bool) -> Vec<Out> {
        let Some(hover) = self.hover.as_mut().filter(|hover| hover.id == id) else { return Vec::new() };
        if hover.released {
            let done = took.then(|| agreed(verdict, hover.keys(), hover.allowed)).flatten();
            let action = finished_action(done, hover.allowed);
            let (window, source, version) = (hover.window, hover.source, hover.version);
            self.hover = None;
            return vec![Out::Watch { window: source, on: false }, Out::Finished { window, source, version, action }];
        }
        let action = agreed(verdict, hover.keys(), hover.allowed);
        if !hover.needs_status(action) {
            return Vec::new();
        }
        hover.answered = Some(action);
        hover.pending = false;
        hover.accepted = action.is_some();
        vec![Out::Status { window: hover.window, source: hover.source, action }]
    }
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

/// What a half-made proxy left behind, undone when it stops short: a hidden
/// window, and winit's window naming one. Both must go however `connect` ends,
/// or every later drag is sent to a window nobody answers for.
struct Undone<'a> {
    conn: &'a RustConnection,
    window: u32,
    xdnd_proxy: Option<u32>,
    proxy: Option<u32>,
}

impl Drop for Undone<'_> {
    fn drop(&mut self) {
        if let Some(atom) = self.xdnd_proxy {
            let _ = self.conn.delete_property(self.window, atom);
        }
        if let Some(proxy) = self.proxy {
            let _ = self.conn.destroy_window(proxy);
        }
        let _ = self.conn.flush();
    }
}

/// What the thread and the frames share.
struct Shared {
    ctx: egui::Context,
    /// winit's window.
    window: u32,
    drags: Mutex<Drags>,
    /// Set by the thread once connected.
    wire: OnceLock<Wire>,
    /// Whether the thread still serves the wire: a frame must not answer through
    /// a connection nobody reads.
    alive: AtomicBool,
}

impl Shared {
    fn new(window: u32, ctx: egui::Context) -> Shared {
        Shared { ctx, window, drags: Mutex::new(Drags::default()), wire: OnceLock::new(), alive: AtomicBool::new(true) }
    }

    /// Does what the state decided of the wire. Returns what the state decided
    /// next, when asking for the list could not even be asked for.
    fn apply(&self, out: Vec<Out>) -> Vec<Out> {
        let mut next = Vec::new();
        let Some(wire) = self.wire.get() else { return next };
        for out in out {
            match out {
                Out::Status { window, source, action } => wire.status(window, source, action),
                Out::Finished { window, source, version, action } => wire.finished(window, source, version, action),
                Out::Convert { time } => {
                    if !wire.convert(time) {
                        eprintln!("[lumen] reading the dragged files failed");
                        if let Ok(mut drags) = self.drags.lock() {
                            next.extend(drags.refused());
                        }
                    }
                }
                Out::Watch { window, on } => wire.watch(window, on),
                Out::Repaint => self.ctx.request_repaint(),
            }
        }
        wire.flush();
        next
    }

    /// Applies what the state decided, and in turn what applying it decided.
    fn dispatch(&self, out: Vec<Out>) {
        let mut next = self.apply(out);
        for _ in 0..4 {
            if next.is_empty() {
                return;
            }
            next = self.apply(next);
        }
    }
}

/// However the thread ends, the frames stop answering for it and what it made
/// of X goes: a setup or connection error ends it as `stop` does.
struct End<'a>(&'a Shared);

impl Drop for End<'_> {
    fn drop(&mut self) {
        self.0.alive.store(false, Ordering::Relaxed);
        if let Some(wire) = self.0.wire.get() {
            wire.undo();
        }
    }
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
    /// The drag the frame that was just drawn saw, with its list read: `answer`
    /// speaks for that one only.
    seen: Option<u64>,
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
        // A thread that ended answers nothing: its drag is nobody's to draw.
        if !worker.shared.alive.load(Ordering::Relaxed) {
            return None;
        }
        let ppp = ctx.pixels_per_point();
        let drags = worker.shared.drags.lock().ok()?;
        let hover = drags.hover();
        // What this frame saw, and all `answer` may speak for: a list that
        // arrives between this frame and its answer must not make it refuse a
        // drag it never drew.
        worker.seen = hover.filter(|hover| matches!(hover.list, List::Read(_))).map(|hover| hover.id);
        hover.and_then(|hover| outside_of(hover, ppp))
    }

    /// After a frame, with the action its target takes with no key held
    /// (`None`: no target takes the files) and whether a target took the drop
    /// that frame. Tells the source when that changed, which shows its cursor
    /// of the action or the no-drop one; ends a drop that was let go.
    pub fn answer(&mut self, verdict: Option<Mode>, took: bool) {
        let Setup::Running(worker) = &mut self.state else { return };
        let seen = worker.seen.take();
        if !worker.shared.alive.load(Ordering::Relaxed) {
            return;
        }
        let Some(id) = seen else { return };
        let out = match worker.shared.drags.lock() {
            Ok(mut drags) => drags.answered(id, verdict, took),
            Err(_) => return,
        };
        worker.shared.dispatch(out);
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
        let shared = Arc::new(Shared::new(window, ctx.clone()));
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let (shared, stop) = (shared.clone(), stop.clone());
            std::thread::Builder::new().name("lumen-x11-dnd".into()).spawn(move || run(shared, stop))
        };
        match thread {
            Ok(thread) => Setup::Running(Worker { shared, stop, thread: Some(thread), seen: None }),
            Err(err) => {
                eprintln!("[lumen] drag and drop from other apps is off: {err}");
                Setup::Off
            }
        }
    }
}

impl Wire {
    /// Connects, makes the hidden window and names it as winit's window's proxy.
    /// Whatever fails on the way, what was made is undone: a window of ours left
    /// behind would take every later drag and answer none.
    fn connect(window: u32) -> Result<Wire, Box<dyn std::error::Error>> {
        let (conn, screen) = x11rb::connect(None)?;
        let mut undone = Undone { conn: &conn, window, xdnd_proxy: None, proxy: None };
        let atoms = Atoms::new(&conn)?.reply()?;
        let root = conn.setup().roots.get(screen).ok_or("no screen")?.root;
        let proxy = conn.generate_id()?;
        undone.proxy = Some(proxy);
        // Input only, 1x1, never mapped: it exists to be named.
        conn.create_window(0, proxy, root, 0, 0, 1, 1, 0, WindowClass::INPUT_ONLY, 0, &CreateWindowAux::new())?;
        conn.change_property32(PropMode::REPLACE, proxy, atoms.XdndAware, AtomEnum::ATOM, &[VERSION])?;
        conn.change_property32(PropMode::REPLACE, proxy, atoms.XdndProxy, AtomEnum::WINDOW, &[proxy])?;
        // A source reads this on the window under the pointer, then checks that the proxy names itself.
        conn.change_property32(PropMode::REPLACE, window, atoms.XdndProxy, AtomEnum::WINDOW, &[proxy])?.check()?;
        undone.xdnd_proxy = Some(atoms.XdndProxy);
        conn.flush()?;
        // Whole: there is nothing left to undo.
        undone.xdnd_proxy = None;
        undone.proxy = None;
        drop(undone);
        Ok(Wire { conn, atoms, root, proxy, window })
    }

    /// Undoes what `connect` made: winit's window no longer names a window that
    /// is gone, and the hidden one is destroyed.
    fn undo(&self) {
        drop(Undone { conn: &self.conn, window: self.window, xdnd_proxy: Some(self.atoms.XdndProxy), proxy: Some(self.proxy) });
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

    fn status(&self, window: u32, source: u32, action: Option<Mode>) {
        self.send(source, self.atoms.XdndStatus, status_words(window, action, self.actions()));
    }

    /// Tells the source the drop is over. Version 1 sources know no
    /// `XdndFinished`.
    fn finished(&self, window: u32, source: u32, version: u32, action: Option<Mode>) {
        if version >= 2 {
            self.send(source, self.atoms.XdndFinished, finished_words(window, action, self.actions()));
        }
    }

    /// Asks the source of the drag to convert its list into our property at
    /// `time`: `false` when the request could not even be made.
    fn convert(&self, time: u32) -> bool {
        self.conn.convert_selection(self.proxy, self.atoms.XdndSelection, self.atoms.URI_LIST, self.atoms.LUMEN_DND, time).is_ok()
    }

    /// Learns when the window of a source dies, or stops: on its own client's
    /// mask, so winit's is untouched.
    fn watch(&self, window: u32, on: bool) {
        let mask = if on { EventMask::STRUCTURE_NOTIFY } else { EventMask::NO_EVENT };
        let _ = self.conn.change_window_attributes(window, &ChangeWindowAttributesAux::new().event_mask(mask));
    }
}

/// The thread: connects, then handles the events of the connection until told to stop.
fn run(shared: Arc<Shared>, stop: Arc<AtomicBool>) {
    let wire = match Wire::connect(shared.window) {
        // A setup error undoes what it made: nothing is left naming this thread.
        Ok(wire) => wire,
        Err(err) => {
            eprintln!("[lumen] drag and drop from other apps is off: {err}");
            return;
        }
    };
    // Whatever ends this thread, the frames stop answering for it and the wire
    // is undone, as `stop` would have it.
    let _end = End(shared.as_ref());
    if shared.wire.set(wire).is_err() {
        return;
    }
    let Some(wire) = shared.wire.get() else { return };
    let mut events = Events { shared: shared.as_ref(), wire };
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
        // A source that never answers the list conversion must not hold the
        // drag: past the limit its position is refused and the drag forgotten.
        let out = match shared.drags.lock() {
            Ok(mut drags) => drags.deadline(Instant::now()),
            Err(_) => Vec::new(),
        };
        shared.dispatch(out);
        wire.flush();
        let mut ready = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
        // SAFETY: one valid pollfd, and a count of one.
        unsafe { libc::poll(&mut ready, 1, TICK.as_millis() as i32) };
    }
}

/// The events of the connection, turned into what the state decides and what
/// the wire is to do.
struct Events<'a> {
    shared: &'a Shared,
    wire: &'a Wire,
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
            // A source that dies mid-drag leaves nothing to end the hover.
            Event::DestroyNotify(destroy) => self.ended(destroy.window),
            _ => {}
        }
    }

    /// A drag enters `window`: follows it when it offers files; any other is
    /// refused as it moves. It replaces the one before.
    fn entered(&mut self, window: u32, data: [u32; 5]) {
        let enter = parse_enter(data);
        let (atoms, conn) = (&self.wire.atoms, &self.wire.conn);
        let mut types = enter.types.clone();
        if enter.listed {
            let list = conn.get_property(false, enter.source, atoms.XdndTypeList, AtomEnum::ATOM, 0, MAX_TYPES).ok().and_then(|cookie| cookie.reply().ok());
            types = list.and_then(|reply| reply.value32().map(|atoms| atoms.collect())).unwrap_or_default();
        }
        let offers = types.contains(&atoms.URI_LIST);
        // What the source offers, when it says: with no list (a version 1 source,
        // or one that keeps quiet) only its suggested actions will tell, and then
        // nothing is narrowed but by them.
        let allowed = if enter.version >= 2 && offers {
            conn.get_property(false, enter.source, atoms.XdndActionList, AtomEnum::ATOM, 0, MAX_ACTIONS)
                .ok()
                .and_then(|cookie| cookie.reply().ok())
                .and_then(|reply| reply.value32().map(|actions| actions.collect::<Vec<u32>>()))
                .map(|actions| Allowed::of(&actions, atoms.XdndActionCopy, atoms.XdndActionMove))
        } else {
            None
        };
        let out = match self.shared.drags.lock() {
            Ok(mut drags) => drags.enter(Instant::now(), window, &enter, offers, allowed),
            Err(_) => return,
        };
        self.shared.dispatch(out);
    }

    /// The pointer of the drag moved: where it is in winit's window and which
    /// keys are held, then the status is due. The first position asks for the files.
    fn moved(&mut self, data: [u32; 5]) {
        let (wire, shared) = (self.wire, self.shared);
        let source = data[0];
        let current = shared.drags.lock().is_ok_and(|drags| drags.hover().is_some_and(|hover| hover.source == source && !hover.released));
        if !current {
            return;
        }
        let (x, y) = unpack(data[2]);
        let at = wire.conn.translate_coordinates(wire.root, wire.window, x as i16, y as i16).ok().and_then(|cookie| cookie.reply().ok()).map(|reply| (reply.dst_x as i32, reply.dst_y as i32));
        let mask = wire.conn.query_pointer(wire.root).ok().and_then(|cookie| cookie.reply().ok()).map(|reply| u16::from(reply.mask));
        let wanted = suggested(data[4], wire.atoms.XdndActionCopy, wire.atoms.XdndActionMove);
        let out = match shared.drags.lock() {
            Ok(mut drags) => drags.position(Instant::now(), source, at, mask, wanted, data[3]),
            Err(_) => return,
        };
        shared.dispatch(out);
    }

    /// The files of the drag arrived in our property, or could not.
    fn converted(&mut self, notify: xproto::SelectionNotifyEvent) {
        let (wire, shared) = (self.wire, self.shared);
        let atoms = &wire.atoms;
        let converted = Converted { requestor: notify.requestor, selection: notify.selection, target: notify.target, property: notify.property, time: notify.time };
        let expected = shared.drags.lock().is_ok_and(|drags| drags.expects(&converted, wire.proxy, atoms.XdndSelection, atoms.URI_LIST));
        if !expected {
            return;
        }
        let list = if notify.property == u32::from(AtomEnum::NONE) {
            None
        } else {
            let reply = wire.conn.get_property(true, wire.proxy, notify.property, AtomEnum::ANY, 0, (MAX_LIST / 4) as u32).ok().and_then(|cookie| cookie.reply().ok());
            reply.and_then(|reply| list_from(reply.type_, atoms.INCR, &reply.value, reply.bytes_after))
        };
        if list.is_none() {
            eprintln!("[lumen] reading the dragged files failed");
        }
        let out = match shared.drags.lock() {
            Ok(mut drags) => drags.list(list),
            Err(_) => return,
        };
        shared.dispatch(out);
    }

    /// The drag left the window (or was cancelled).
    fn left(&mut self, source: u32) {
        let out = match self.shared.drags.lock() {
            Ok(mut drags) => drags.leave(source),
            Err(_) => return,
        };
        self.shared.dispatch(out);
    }

    /// The files were let go over the window: the next frame decides whether a
    /// target takes them. Not if no status accepted them, or the files are not known.
    fn dropped(&mut self, source: u32) {
        let out = match self.shared.drags.lock() {
            Ok(mut drags) => drags.dropped(source),
            Err(_) => return,
        };
        self.shared.dispatch(out);
    }

    /// The window of the source died mid-drag: no `XdndLeave` is coming, so the
    /// hover ends here and the lit row goes with it.
    fn ended(&mut self, window: u32) {
        let out = match self.shared.drags.lock() {
            Ok(mut drags) => drags.destroyed(window),
            Err(_) => return,
        };
        self.shared.dispatch(out);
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

    fn enter(source: u32) -> Enter {
        Enter { source, version: 5, types: vec![], listed: false }
    }

    fn dragging(list: List) -> Drags {
        let mut drags = Drags::default();
        drags.enter(Instant::now(), 0x600002, &enter(0x400001), true, None);
        drags.hover.as_mut().expect("the drag entered").list = list;
        drags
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
    fn the_keys_are_a_copy_when_the_source_allows_no_move() {
        assert_eq!(keys_for(0, false), Keys { ctrl: true, shift: false });
        assert_eq!(keys_for(u16::from(KeyButMask::SHIFT), false), Keys { ctrl: true, shift: false }, "Shift asks for a move it does not offer");
        assert_eq!(keys_for(0, true), Keys::default());
        assert_eq!(keys_for(u16::from(KeyButMask::CONTROL), true), Keys { ctrl: true, shift: false }, "the keys a move-allowing source is read as");
    }

    #[test]
    fn the_actions_of_a_source_are_the_ones_it_lists() {
        assert_eq!(Allowed::of(&[71], 71, 72), Allowed { copy: true, mov: false });
        assert_eq!(Allowed::of(&[72], 71, 72), Allowed { copy: false, mov: true });
        assert_eq!(Allowed::of(&[71, 72], 71, 72), Allowed::BOTH);
        assert_eq!(Allowed::of(&[], 71, 72), Allowed { copy: false, mov: false }, "it offers nothing Lumen does");
    }

    #[test]
    fn a_suggestion_narrows_a_source_that_lists_no_action_only() {
        assert_eq!(Allowed::BOTH.by_suggestion(Suggested::Copy), Allowed { copy: true, mov: false });
        assert_eq!(Allowed::BOTH.by_suggestion(Suggested::Move), Allowed { copy: false, mov: true });
        assert_eq!(Allowed::BOTH.by_suggestion(Suggested::Other), Allowed::BOTH, "ask, link or nothing says nothing");
        assert_eq!(suggested(71, 71, 72), Suggested::Copy);
        assert_eq!(suggested(72, 71, 72), Suggested::Move);
        assert_eq!(suggested(0, 71, 72), Suggested::Other);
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
    fn nothing_is_answered_or_finished_with_an_action_the_source_did_not_offer() {
        let shift = Keys { ctrl: false, shift: true };
        let copy_only = Allowed { copy: true, mov: false };
        assert_eq!(agreed(Some(Mode::Move), keys_for(0, false), copy_only), Some(Mode::Copy), "a copy-only source and a plain drag: a copy, as Windows does");
        assert_eq!(agreed(Some(Mode::Copy), keys_for(u16::from(KeyButMask::SHIFT), false), copy_only), Some(Mode::Copy), "Shift cannot ask for a move it does not offer");
        assert_eq!(agreed(Some(Mode::Move), shift, Allowed::BOTH), Some(Mode::Move));
        let move_only = Allowed { copy: false, mov: true };
        assert_eq!(agreed(Some(Mode::Copy), Keys { ctrl: true, shift: false }, move_only), None, "a copy is not offered, and Lumen does not answer a move it is not doing");
        assert_eq!(agreed(Some(Mode::Move), Keys::default(), move_only), Some(Mode::Move));
        assert_eq!(agreed(None, Keys::default(), Allowed::BOTH), None);
    }

    #[test]
    fn a_taken_drop_is_reported_as_a_copy_whatever_the_mode() {
        for mode in [Mode::Copy, Mode::Move] {
            assert_eq!(finished_action(Some(mode), Allowed::BOTH), Some(Mode::Copy), "{mode:?}: the source must delete nothing while Lumen's own batch runs");
        }
        assert_eq!(finished_action(None, Allowed::BOTH), None, "a drop nothing took");
        let move_only = Allowed { copy: false, mov: true };
        assert_eq!(finished_action(Some(Mode::Copy), move_only), None, "a copy is not offered");
        assert_eq!(finished_action(Some(Mode::Move), move_only), Some(Mode::Move), "its own move, and what the drop did");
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
        hover.mask = u16::from(KeyButMask::CONTROL);
        let outside = outside_of(&hover, 2.0).expect("the list is known");
        assert_eq!(outside.drag.paths, [PathBuf::from("/a"), PathBuf::from("/b")]);
        assert_eq!(outside.at, egui::pos2(50.0, 25.0));
        assert_eq!(outside.keys, Keys { ctrl: true, shift: false });
        assert!(!outside.released);
        hover.released = true;
        assert!(outside_of(&hover, 2.0).expect("still known").released);
    }

    #[test]
    fn a_copy_only_source_is_lit_with_the_copy_keys() {
        let mut hover = hover(read(&["/a"]));
        hover.allowed = Allowed { copy: true, mov: false };
        assert_eq!(outside_of(&hover, 1.0).expect("the list is known").keys, Keys { ctrl: true, shift: false }, "the lit label and the drop say Copy");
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

    #[test]
    fn an_enter_replaces_the_drag_before_it_and_finishes_a_released_one() {
        let now = Instant::now();
        let mut drags = Drags::default();
        assert_eq!(
            drags.enter(now, 0x600002, &enter(0x400001), true, Some(Allowed::BOTH)),
            vec![Out::Watch { window: 0x400001, on: true }, Out::Repaint],
            "a source whose window dies must end its own drag"
        );
        let hover = drags.hover.as_mut().expect("the drag entered");
        hover.list = read(&["/a"]);
        hover.accepted = true;
        hover.released = true;
        assert_eq!(
            drags.enter(now, 0x600002, &enter(0x400003), true, None),
            vec![
                Out::Finished { window: 0x600002, source: 0x400001, version: 5, action: None },
                Out::Watch { window: 0x400001, on: false },
                Out::Watch { window: 0x400003, on: true },
                Out::Repaint,
            ],
            "the source of the drop that was let go is told it was not taken, and the new drag is watched instead"
        );
        let hover = drags.hover().expect("the new drag");
        assert_eq!(hover.source, 0x400003);
        assert_eq!(hover.list, List::New, "the new drag reads its own list");
        assert!(!hover.released);
    }

    #[test]
    fn a_leave_after_a_drop_does_not_clear_the_drop() {
        let mut drags = dragging(read(&["/a"]));
        drags.hover.as_mut().expect("the drag").accepted = true;
        assert_eq!(drags.dropped(0x400001), vec![Out::Repaint], "held for the next frame to decide");
        assert!(drags.leave(0x400001).is_empty(), "a leave that follows the drop must not take it away");
        assert!(drags.hover().is_some());
        assert!(drags.leave(0x400009).is_empty());
        assert!(drags.hover().is_some(), "nor does the leave of another drag");
    }

    #[test]
    fn a_leave_before_a_drop_ends_the_drag_and_stops_watching_the_source() {
        let mut drags = dragging(read(&["/a"]));
        assert_eq!(drags.leave(0x400001), vec![Out::Watch { window: 0x400001, on: false }, Out::Repaint]);
        assert!(drags.hover().is_none());
        assert!(drags.leave(0x400001).is_empty(), "nothing is left to end");
    }

    #[test]
    fn a_drop_without_an_accepted_status_is_refused_at_once() {
        let mut drags = dragging(read(&["/a"]));
        assert_eq!(
            drags.dropped(0x400001),
            vec![
                Out::Finished { window: 0x600002, source: 0x400001, version: 5, action: None },
                Out::Watch { window: 0x400001, on: false },
                Out::Repaint,
            ],
            "nothing is held for a frame that never accepted it"
        );
        assert!(drags.hover().is_none());
    }

    #[test]
    fn a_drop_of_a_slow_source_is_never_answered_with_a_move_it_does_not_offer() {
        let now = Instant::now();
        let mut drags = Drags::default();
        drags.enter(now, 0x600002, &enter(0x400001), true, Some(Allowed { copy: true, mov: false }));
        drags.position(now, 0x400001, Some((1, 2)), Some(u16::from(KeyButMask::SHIFT)), Suggested::Other, 99);
        drags.list(Some(vec![PathBuf::from("/a")]));
        let id = drags.hover().expect("the drag").id;
        assert_eq!(
            drags.answered(id, Some(Mode::Move), false),
            vec![Out::Status { window: 0x600002, source: 0x400001, action: Some(Mode::Copy) }],
            "the target would move it, the source only copies: a copy is what is answered"
        );
    }

    #[test]
    fn a_source_without_an_action_list_is_taken_from_its_suggested_action() {
        let now = Instant::now();
        let mut drags = Drags::default();
        drags.enter(now, 0x600002, &enter(0x400001), true, None);
        drags.position(now, 0x400001, Some((1, 2)), Some(u16::from(KeyButMask::SHIFT)), Suggested::Copy, 99);
        let hover = drags.hover().expect("the drag");
        assert_eq!(hover.allowed, Allowed { copy: true, mov: false });
        assert_eq!(hover.keys(), Keys { ctrl: true, shift: false }, "Shift asks for a move it does not suggest");
        // A source that listed its actions keeps them: its suggestion is its own keys.
        let mut drags = Drags::default();
        drags.enter(now, 0x600002, &enter(0x400001), true, Some(Allowed::BOTH));
        drags.position(now, 0x400001, Some((1, 2)), Some(u16::from(KeyButMask::SHIFT)), Suggested::Copy, 99);
        assert_eq!(drags.hover().expect("the drag").allowed, Allowed::BOTH);
    }

    #[test]
    fn each_suggestion_stands_alone_when_the_keys_change_mid_drag() {
        let now = Instant::now();
        let mut drags = Drags::default();
        drags.enter(now, 0x600002, &enter(0x400001), true, None);
        drags.position(now, 0x400001, Some((1, 2)), Some(0), Suggested::Move, 99);
        assert_eq!(drags.hover().expect("the drag").allowed, Allowed { copy: false, mov: true });
        // Ctrl pressed in the dragging app: it suggests a copy now.
        drags.position(now, 0x400001, Some((1, 3)), Some(u16::from(KeyButMask::CONTROL)), Suggested::Copy, 100);
        assert_eq!(drags.hover().expect("the drag").allowed, Allowed { copy: true, mov: false }, "not narrowed to nothing");
        drags.list(Some(vec![PathBuf::from("/a")]));
        let id = drags.hover().expect("the drag").id;
        assert_eq!(
            drags.answered(id, Some(Mode::Move), false),
            vec![Out::Status { window: 0x600002, source: 0x400001, action: Some(Mode::Copy) }],
            "the copy it suggests now is taken"
        );
        // Ctrl let go, a move suggested again: no longer narrowed to a copy.
        drags.position(now, 0x400001, Some((1, 4)), Some(0), Suggested::Move, 101);
        assert_eq!(drags.hover().expect("the drag").allowed, Allowed { copy: false, mov: true });
    }

    #[test]
    fn a_list_that_never_arrives_is_refused_and_the_drag_forgotten() {
        let now = Instant::now();
        let mut drags = Drags::default();
        drags.enter(now, 0x600002, &enter(0x400001), true, None);
        assert_eq!(
            drags.position(now, 0x400001, Some((10, 20)), Some(0), Suggested::Other, 99),
            vec![Out::Convert { time: 99 }, Out::Repaint],
            "the first position asks for the list"
        );
        assert!(drags.deadline(now + LIST_TIMEOUT - Duration::from_millis(1)).is_empty(), "not past the limit yet");
        assert_eq!(
            drags.deadline(now + LIST_TIMEOUT),
            vec![Out::Status { window: 0x600002, source: 0x400001, action: None }, Out::Repaint, Out::Watch { window: 0x400001, on: false }],
            "the position waiting for a status is refused, and the drag goes"
        );
        assert!(drags.hover().is_none());
    }

    #[test]
    fn a_list_that_could_not_be_read_answers_the_pending_position() {
        let now = Instant::now();
        let mut drags = Drags::default();
        drags.enter(now, 0x600002, &enter(0x400001), true, None);
        drags.position(now, 0x400001, None, None, Suggested::Other, 99);
        assert_eq!(
            drags.list(None),
            vec![Out::Status { window: 0x600002, source: 0x400001, action: None }, Out::Repaint],
            "the source is not left waiting for a status"
        );
        let hover = drags.hover().expect("the drag stays, refused");
        assert_eq!(hover.list, List::Failed);
        assert!(!hover.pending);
    }

    #[test]
    fn a_stale_selection_notify_is_ignored() {
        let now = Instant::now();
        let mut drags = Drags::default();
        drags.enter(now, 0x600002, &enter(0x400001), true, None);
        drags.position(now, 0x400001, None, None, Suggested::Other, 99);
        let notify = Converted { requestor: 0x700003, selection: 11, target: 12, property: 13, time: 99 };
        assert!(drags.expects(&notify, 0x700003, 11, 12), "the answer to this drag's own conversion");
        assert!(!drags.expects(&Converted { time: 98, ..notify }, 0x700003, 11, 12), "another time: a drag that is over");
        assert!(!drags.expects(&notify, 0x700004, 11, 12), "a requestor that is not our window");
        assert!(!drags.expects(&notify, 0x700003, 10, 12), "another selection");
        assert!(!drags.expects(&notify, 0x700003, 11, 10), "another target");
        // Once the list is read, an older answer of the same drag is stale too.
        drags.list(Some(vec![PathBuf::from("/a")]));
        assert!(!drags.expects(&notify, 0x700003, 11, 12));
    }

    #[test]
    fn the_window_of_a_source_that_dies_ends_its_drag() {
        let mut drags = dragging(read(&["/a"]));
        assert!(drags.destroyed(0x400009).is_empty(), "another window");
        assert_eq!(drags.destroyed(0x400001), vec![Out::Repaint], "the lit row goes with it");
        assert!(drags.hover().is_none());
    }

    #[test]
    fn a_frame_answers_only_the_drag_it_saw() {
        let mut drags = dragging(read(&["/a"]));
        let id = drags.hover().expect("the drag").id;
        drags.hover.as_mut().expect("the drag").pending = true;
        assert!(drags.answered(id + 1, Some(Mode::Move), false).is_empty(), "a drag the frame did not draw is not answered");
        assert!(drags.hover().expect("the drag").pending, "and its position waits for the frame that sees it");
        assert_eq!(
            drags.answered(id, Some(Mode::Move), false),
            vec![Out::Status { window: 0x600002, source: 0x400001, action: Some(Mode::Move) }]
        );
        assert!(!drags.hover().expect("the drag").pending);
    }

    #[test]
    fn a_frame_finishes_a_drop_that_was_let_go_with_a_copy() {
        let mut drags = dragging(read(&["/a"]));
        let id = drags.hover().expect("the drag").id;
        drags.hover.as_mut().expect("the drag").accepted = true;
        drags.dropped(0x400001);
        assert_eq!(
            drags.answered(id, Some(Mode::Move), true),
            vec![
                Out::Watch { window: 0x400001, on: false },
                Out::Finished { window: 0x600002, source: 0x400001, version: 5, action: Some(Mode::Copy) },
            ],
            "a taken move still answers Copy: Lumen moved the files itself"
        );
        assert!(drags.hover().is_none(), "the drop is over");
        assert!(drags.answered(id, Some(Mode::Move), true).is_empty(), "and it is answered once");
    }

    #[test]
    fn a_frame_that_took_nothing_finishes_the_drop_as_not_taken() {
        let mut drags = dragging(read(&["/a"]));
        let id = drags.hover().expect("the drag").id;
        drags.hover.as_mut().expect("the drag").accepted = true;
        drags.dropped(0x400001);
        let out = drags.answered(id, None, false);
        assert!(out.contains(&Out::Finished { window: 0x600002, source: 0x400001, version: 5, action: None }), "{out:?}");
    }

    #[test]
    fn a_thread_that_ends_itself_stops_the_frames_from_answering_for_it() {
        let shared = Shared::new(0x600002, egui::Context::default());
        assert!(shared.alive.load(Ordering::Relaxed));
        drop(End(&shared));
        assert!(!shared.alive.load(Ordering::Relaxed), "the frames must not answer through a connection nobody reads");
        assert!(shared.wire.get().is_none(), "nothing was made to undo");
        // Nothing to send, and no panic, without a wire.
        shared.dispatch(vec![Out::Status { window: 0x600002, source: 0x400001, action: None }, Out::Repaint]);
    }
}
