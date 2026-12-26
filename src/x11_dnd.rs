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
//! A drag carried inside Lumen that leaves the window becomes one as well: the
//! thread owns `XdndSelection` on a hidden window of its own and answers for
//! the files (`text/uri-list`, the document portal's kinds, the paths as text,
//! `TARGETS`). It asks the server for a time, finds the target under the root
//! pointer (`XdndAware`, through `XdndProxy`), and sends `XdndEnter`,
//! `XdndPosition` (one in flight, the newest after its status), `XdndDrop` only
//! where a status accepted, or `XdndLeave`; Escape and a deadline end it.
//!
//! What the source allows is its `XdndActionList`, read when the drag enters,
//! and then the action each position suggests: a copy-only source is never
//! answered with a move (Lumen takes the same keys as Windows: a copy). A hover
//! that is not let go must end on its own anyway: the source's window dying
//! (`DestroyNotify`) or its file list never arriving (a timeout) forgets it.
//!
//! The wire is the thread's: the frames only change state (`Drags`, `DragOut`)
//! and never call the X server, for a drag out or for the answer to a drag in
//! (queued for the thread, which a wake takes out of its wait), and no lock is
//! held across a call to the server, so a slow server stalls the thread and
//! never a frame. A
//! request for the files of a drag out is always answered (refused when the drag
//! is over or too many are being served), and when the thread ends, what the
//! drags owed their sources, and the answers still queued, are settled under the
//! same lock the frames answer under (`Shared::close`); a drag out the thread
//! carried is left and let go of (`Shared::end_out`).
//!
//! The rules live in `Drags`, which speaks no X: the events move it, the frames
//! draw it and answer for it, and each step says what the wire is to do.

use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use eframe::egui;
use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use x11rb::connection::{Connection, RequestConnection};
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{
    self, AtomEnum, ChangeWindowAttributesAux, ClientMessageEvent, ConnectionExt as _, CreateWindowAux, EventMask, KeyButMask, PropMode, WindowClass,
};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

use crate::drag::{Drag, Keys};
use crate::fs::transfer::Mode;
use crate::portal::Transfer;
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
        TARGETS: b"TARGETS",
        UTF8_STRING: b"UTF8_STRING",
        TEXT_PLAIN: b"text/plain",
        TEXT_PLAIN_UTF8: b"text/plain;charset=utf-8",
        PORTAL_FILE_TRANSFER: b"application/vnd.portal.filetransfer",
        PORTAL_FILES: b"application/vnd.portal.files",
        LUMEN_TIME: b"LUMEN_TIME",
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
/// frame is still going (a cross-disk copy could lose the file, and a move
/// that fails half way would lose what the source then deletes).
///
/// A source that offers no copy (move only) is told nothing was performed:
/// XDND has no "the target moved it itself", so `XdndFinished` never says
/// `Move` for a drop Lumen runs, and the source is never free to delete before
/// Lumen's batch has ended. Waiting for the batch to end and then saying `Move`
/// would still delete whatever the batch failed to move. This is what
/// `windows_drop` does for a move (`DROPEFFECT_NONE`, "Performed DropEffect"
/// none): the files are Lumen's to move.
fn finished_action(done: Option<Mode>, allowed: Allowed) -> Option<Mode> {
    done?;
    allowed.copy.then_some(Mode::Copy)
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

// -- dragging entries out to another app -------------------------------------

/// How often the thread looks at the pointer while a drag out runs: the frames
/// no longer carry it, and this is a frame of its own.
const OUT_TICK: Duration = Duration::from_millis(16);
/// A source whose drop is never finished, or whose last position is never
/// answered after the release, must not hold `XdndSelection` forever. A drag
/// still held by the user is not subject to it.
const OUT_TIMEOUT: Duration = Duration::from_secs(10);
/// How deep the walk from the root for the window under the pointer goes.
const MAX_CHAIN: usize = 16;

/// A window of the chain under the pointer, as far as a drag out is concerned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Link {
    window: u32,
    /// Its `XdndAware` version, when it has one.
    aware: Option<u32>,
    /// Its `XdndProxy`, when it names one.
    proxy: Option<u32>,
}

/// The window an out drag talks to: the deepest one under the pointer that
/// takes a drop, and the proxy its messages go to instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Target {
    /// The window that takes the drop.
    window: u32,
    /// Where the messages go: `window`, or the window its `XdndProxy` names.
    /// Both are kept to tell a status of this target from a stale one: a target
    /// answers with its own window, a proxy that stands in for one with itself.
    dest: u32,
    /// The version spoken: ours or the target's, whichever is lower.
    version: u32,
}

/// The target in `chain` (root first): the deepest window that has `XdndAware`.
fn target_in(chain: &[Link]) -> Option<Target> {
    chain.iter().rev().find_map(|link| {
        link.aware.map(|aware| Target {
            window: link.window,
            dest: link.proxy.filter(|&proxy| proxy != 0).unwrap_or(link.window),
            version: aware.min(VERSION),
        })
    })
}

/// A root-window position packed for an `XdndPosition`: x in the high half, y
/// in the low one, two's complement, though the protocol calls them unsigned.
fn pack(at: (i32, i32)) -> u32 {
    ((at.0 as u32) & 0xffff) << 16 | ((at.1 as u32) & 0xffff)
}

/// The data words of an `XdndEnter`: our source window, the version spoken
/// (the target's at most, ours) with bit 0 set when the types do not fit the
/// three inline slots (they are then all in `XdndTypeList`), and those slots.
fn enter_words(source: u32, target: Target, types: &[u32]) -> [u32; 5] {
    let mut data = [source, (target.version << 24) | u32::from(types.len() > 3), 0, 0, 0];
    for (slot, &atom) in data[2..].iter_mut().zip(types) {
        *slot = atom;
    }
    data
}

/// The data words of an `XdndPosition`: our source window, no flags, the root
/// pointer packed, a server time and the action suggested.
fn position_words(source: u32, at: (i32, i32), time: u32, action: u32) -> [u32; 5] {
    [source, 0, pack(at), time, action]
}

/// The data words of an `XdndLeave`: only our source window.
fn leave_words(source: u32) -> [u32; 5] {
    [source, 0, 0, 0, 0]
}

/// The data words of an `XdndDrop`: our source window and the server time.
fn drop_words(source: u32, time: u32) -> [u32; 5] {
    [source, 0, time, 0, 0]
}

/// Whether a target's `XdndStatus` accepted the drag: bit 0 of its second word.
fn status_accepted(data: [u32; 5]) -> bool {
    data[1] & 1 != 0
}

/// The action an out drag suggests from the pointer's modifier mask: Copy, or
/// Move with Shift held (Ctrl asks for the same copy, and wins when both are).
fn out_action(mask: u16) -> Mode {
    let keys = keys_of(mask);
    if keys.shift && !keys.ctrl { Mode::Move } else { Mode::Copy }
}

/// Whether the primary button is still held, from the pointer's mask: the
/// release that ends a drag out.
fn button_held(mask: u16) -> bool {
    mask & u16::from(KeyButMask::BUTTON1) != 0
}

/// Where the pointer is while a drag out runs and whether the button that
/// started it is still held.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Pointer {
    at: (i32, i32),
    mask: u16,
    /// The window under the pointer that takes a drop.
    target: Option<Target>,
}

/// Where the pointer of a drag out is on the root and what it suggests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Spot {
    at: (i32, i32),
    action: Mode,
}

/// What the source decides the wire is to send, in order.
#[derive(Debug, PartialEq, Eq)]
enum Step {
    /// Leave the target at this window (its proxy when it has one).
    Leave(u32),
    Enter(Target),
    Position { dest: u32, spot: Spot },
    /// Let go where a status accepted: the target is to take the files.
    Drop(u32),
    /// The drag is over: the selection is given up.
    End,
}

/// The drag Lumen carries out: the paths it offers, the target under the
/// pointer and the one position the target waits for a status of.
struct DragOut {
    paths: Arc<Vec<PathBuf>>,
    /// The portal transfers of these paths, one per request, as on Wayland.
    transfer: Arc<Transfer>,
    /// When the button came up, if it did: a target that never answers the
    /// last position must not hold the selection forever.
    released_at: Option<Instant>,
    /// When the drop went, if it did: the `XdndFinished` is waited for a while
    /// and then given up on.
    dropped_at: Option<Instant>,
    /// A server time to own the selection and time the positions with.
    time: u32,
    /// The time was asked of the server and is on its way (`PropertyNotify`).
    waiting: bool,
    /// The server told a time: the selection can be owned.
    ready: bool,
    /// The selection is owned, with its type and action lists on our window.
    owned: bool,
    /// The target under the pointer.
    target: Option<Target>,
    /// The newest position the pointer asked for, not sent yet.
    wanted: Option<Spot>,
    /// The position the target waits for the status of.
    sent: Option<Spot>,
    /// The last position sent: the same one is not sent twice.
    last: Option<Spot>,
    /// The last status accepted the drag.
    accepted: bool,
    /// The button is up, and a drop or a leave is still owed.
    released: bool,
    /// The drop was sent: waiting for `XdndFinished` (or the deadline).
    dropped: bool,
    /// A frame asked to cancel (Escape): the thread, which owns the wire, ends
    /// the drag at its next tick.
    cancelled: bool,
}

/// What the tick of a drag out is to do next. Decided under the lock of the
/// drag, done with it let go: the server is never called with a lock held, or a
/// slow server would stall every frame that looks at the drag.
#[derive(Debug, PartialEq, Eq)]
enum Next {
    Nothing,
    /// Ask the server for the time the drag starts with.
    AskTime,
    /// Own the selection at this time.
    Own(u32),
    /// Look at the pointer, then `follow` it.
    Follow,
    /// Send these steps.
    Steps(Vec<Step>),
}

impl DragOut {
    fn new(paths: Vec<PathBuf>) -> DragOut {
        DragOut {
            paths: Arc::new(paths),
            transfer: Arc::new(Transfer::new()),
            released_at: None,
            dropped_at: None,
            time: 0,
            waiting: false,
            ready: false,
            owned: false,
            target: None,
            wanted: None,
            sent: None,
            last: None,
            accepted: false,
            released: false,
            dropped: false,
            cancelled: false,
        }
    }

    /// What the tick does next: state only, nothing here calls the server.
    fn next(&mut self, now: Instant) -> Next {
        if self.cancelled {
            return Next::Steps(self.cancel());
        }
        if !self.ready {
            if self.waiting {
                return Next::Nothing;
            }
            self.waiting = true;
            return Next::AskTime;
        }
        if !self.owned {
            // Taken now: a request can only come once the thread owns it.
            self.owned = true;
            return Next::Own(self.time);
        }
        if self.overdue(now) {
            // Past the limit the drag ends, dropping what is still told: a drop
            // that was sent is not left again.
            return Next::Steps(if self.dropped { vec![Step::End] } else { self.cancel() });
        }
        if self.released || self.dropped {
            // Either the status of the position in flight still decides, or the
            // target has the files and only its `XdndFinished` (or the limit) ends it.
            return Next::Nothing;
        }
        Next::Follow
    }

    /// The pointer a tick looked at, with the lock let go in between: where the
    /// drag is aimed, and the drop or leave when the button is up. `None`: the
    /// server could not say.
    fn follow(&mut self, pointer: Option<Pointer>) -> Vec<Step> {
        if self.cancelled {
            return self.cancel();
        }
        let Some(pointer) = pointer else { return Vec::new() };
        // The position of this tick goes first: a target entered on the tick of
        // the release must have a status to decide the drop with.
        let mut steps = self.aimed(pointer.target.map(|target| (target, Spot { at: pointer.at, action: out_action(pointer.mask) })));
        if !button_held(pointer.mask) {
            steps.extend(self.release());
        }
        steps
    }

    /// The target under the pointer is `at` (with the keys held), or `None`:
    /// leave the target before, enter and move to the new one, or move over the
    /// same one. Only one position is in flight at a time: the newest waits for
    /// its status, and the same spot is never sent twice.
    fn aimed(&mut self, at: Option<(Target, Spot)>) -> Vec<Step> {
        if self.dropped || self.released {
            return Vec::new();
        }
        let mut out = Vec::new();
        let Some((target, spot)) = at else {
            if let Some(old) = self.target.take() {
                self.sent = None;
                self.wanted = None;
                self.last = None;
                self.accepted = false;
                out.push(Step::Leave(old.dest));
            }
            return out;
        };
        if self.target != Some(target) {
            if let Some(old) = self.target.replace(target) {
                out.push(Step::Leave(old.dest));
                self.accepted = false;
                self.sent = None;
                self.wanted = None;
                self.last = None;
            }
            out.push(Step::Enter(target));
        }
        self.wanted = Some(spot);
        out.extend(self.send_wanted(target.dest));
        out
    }

    /// The position the pointer asked for, when the target waits for no other:
    /// the same spot is never sent twice.
    fn send_wanted(&mut self, dest: u32) -> Vec<Step> {
        if self.sent.is_some() {
            return Vec::new();
        }
        let Some(spot) = self.wanted else { return Vec::new() };
        if self.last == Some(spot) {
            return Vec::new();
        }
        self.wanted = None;
        self.sent = Some(spot);
        self.last = Some(spot);
        vec![Step::Position { dest, spot }]
    }

    /// Whether the drop goes to the target, now that the button is up and no
    /// status is on its way: accepted, or a leave and the end.
    fn decide(&mut self) -> Vec<Step> {
        let Some(target) = self.target else { return vec![Step::End] };
        if self.accepted {
            self.dropped = true;
            self.dropped_at = Some(Instant::now());
            return vec![Step::Drop(target.dest)];
        }
        self.target = None;
        vec![Step::Leave(target.dest), Step::End]
    }

    /// The status of the position in flight: the next one, the newest position
    /// sent after it, or the release the status was waited for.
    fn statused(&mut self, accepted: bool) -> Vec<Step> {
        if self.dropped {
            return Vec::new();
        }
        self.sent = None;
        self.accepted = accepted;
        if self.released {
            return self.decide();
        }
        match self.target {
            Some(target) => self.send_wanted(target.dest),
            None => Vec::new(),
        }
    }

    /// The button is up: the drop goes to a target whose last status accepted,
    /// a leave to one that refused, and nothing over no target.
    fn release(&mut self) -> Vec<Step> {
        if self.released || self.dropped {
            return Vec::new();
        }
        self.released = true;
        self.released_at = Some(Instant::now());
        if self.sent.is_some() {
            // The status of the last position decides what a drop would be.
            return Vec::new();
        }
        self.decide()
    }

    /// Escape mid-drag: leave the target, if any, and end.
    fn cancel(&mut self) -> Vec<Step> {
        // A drop that was sent is not left again: the target has the files.
        if self.dropped {
            return vec![Step::End];
        }
        let mut out = Vec::new();
        if let Some(target) = self.target.take() {
            out.push(Step::Leave(target.dest));
        }
        out.push(Step::End);
        out
    }

    /// Whether the drag waits past `OUT_TIMEOUT` for a target that will not
    /// answer: after the release or after the drop.
    fn overdue(&self, now: Instant) -> bool {
        // A drag still in the hand of the user is not late; one that waits for
        // a target to finish its drop, or for a status after the release, is.
        let waiting = self.dropped_at.or(self.released_at);
        waiting.is_some_and(|since| now.saturating_duration_since(since) >= OUT_TIMEOUT)
    }

    /// Whether `data[0]` of a status or a finished names this drag's target.
    fn is_target(&self, window: u32) -> bool {
        self.target.is_some_and(|target| window == target.window || window == target.dest)
    }
}

/// The X11 target names that carry `kind`, the mime a Wayland receiver knows:
/// GTK asks `UTF8_STRING` and `STRING` where Wayland says the text kinds, and a
/// browser asks the portal kinds by their own names.
pub(crate) fn targets_for(kind: &str) -> &'static [&'static str] {
    match kind {
        "text/uri-list" => &["text/uri-list"],
        "text/plain;charset=utf-8" => &["text/plain;charset=utf-8", "UTF8_STRING"],
        "text/plain" => &["text/plain", "STRING"],
        kind if kind == crate::portal::FILE_TRANSFER => &["application/vnd.portal.filetransfer"],
        kind if kind == crate::portal::FILES => &["application/vnd.portal.files"],
        _ => &[],
    }
}

/// The atom of an X11 target name, as this client interns it.
fn name_atom(atoms: &Atoms, name: &str) -> u32 {
    match name {
        "text/uri-list" => atoms.URI_LIST,
        "text/plain;charset=utf-8" => atoms.TEXT_PLAIN_UTF8,
        "text/plain" => atoms.TEXT_PLAIN,
        "UTF8_STRING" => atoms.UTF8_STRING,
        // The one atom X defines itself.
        "STRING" => u32::from(AtomEnum::STRING),
        "TARGETS" => atoms.TARGETS,
        _ if name == crate::portal::FILE_TRANSFER => atoms.PORTAL_FILE_TRANSFER,
        _ if name == crate::portal::FILES => atoms.PORTAL_FILES,
        _ => 0,
    }
}

/// What a drag out offers: every target of every kind `wayland_dnd` offers, in
/// its order, each atom naming the kind whose payload answers it (a target has
/// one kind, several targets may share one).
fn offers(atoms: &Atoms) -> Vec<(u32, &'static str)> {
    let mut found: Vec<(u32, &'static str)> = Vec::new();
    for kind in crate::wayland_dnd::OFFERED {
        for name in targets_for(kind) {
            let atom = name_atom(atoms, name);
            if atom != 0 && !found.iter().any(|(seen, _)| *seen == atom) {
                found.push((atom, kind));
            }
        }
    }
    found
}

/// The targets a `TARGETS` request is answered with: `TARGETS` itself and
/// every target offered.
fn targets_reply(kinds: &[(u32, &'static str)], targets: u32) -> Vec<u32> {
    let mut out = vec![targets];
    for &(atom, _) in kinds {
        if !out.contains(&atom) {
            out.push(atom);
        }
    }
    out
}

/// Whether a payload fits one property request: the header is 24 bytes, and the
/// server's maximum request length is the rest. Nothing is sent in increments
/// (`INCR`), as Lumen's own dropping side refuses an incremental list too: a
/// payload past this is refused whole.
pub(crate) fn fits(payload: usize, maximum: usize) -> bool {
    payload.saturating_add(24) <= maximum
}

/// How many requests for the data of a drag out are served at once: a browser
/// asks a few targets in a row, and a misbehaving client must not be able to
/// ask for a thread each.
const MAX_SERVING: usize = 4;

/// A place among the threads serving requests: given back when it is dropped.
pub(crate) struct Slot(Arc<AtomicUsize>);

impl Slot {
    /// A place, unless `most` are taken.
    pub(crate) fn take(serving: &Arc<AtomicUsize>, most: usize) -> Option<Slot> {
        let mut taken = serving.load(Ordering::Acquire);
        loop {
            if taken >= most {
                return None;
            }
            match serving.compare_exchange_weak(taken, taken + 1, Ordering::AcqRel, Ordering::Acquire) {
                Ok(_) => return Some(Slot(serving.clone())),
                Err(now) => taken = now,
            }
        }
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// What a request for the data of the drag out is answered with.
enum Reply {
    /// A `SelectionNotify` with no property: the requestor is told no.
    Refuse,
    /// The data of the drag out.
    Serve { paths: Arc<Vec<PathBuf>>, transfer: Arc<Transfer> },
}

/// What to answer a `SelectionRequest` for `selection` with, given the drag out
/// that is going, if any: every request gets an answer, as ICCCM has it, so
/// one that comes after the drag out was cleared is refused, not left waiting.
fn reply_to(selection: u32, xdnd_selection: u32, drag: Option<&DragOut>) -> Reply {
    if selection != xdnd_selection {
        return Reply::Refuse;
    }
    match drag.filter(|drag| drag.owned) {
        Some(drag) => Reply::Serve { paths: drag.paths.clone(), transfer: drag.transfer.clone() },
        None => Reply::Refuse,
    }
}

/// The X side: the connection and what it made.
struct Wire {
    conn: RustConnection,
    atoms: Atoms,
    root: u32,
    /// The hidden window that takes the messages of a drag in.
    proxy: u32,
    /// The hidden window that owns `XdndSelection` and is named by our drag
    /// out: its own time and type and action lists live on it.
    source: u32,
    /// winit's window.
    window: u32,
    /// Every target a drag out offers, in preference order.
    types: Vec<u32>,
    /// What each offered target answers: several targets may name one kind
    /// (`UTF8_STRING` and the text kind it stands for).
    kinds: Vec<(u32, &'static str)>,
    /// The most one property request may carry, from the server's setup.
    max_request: usize,
}

/// What a half-made proxy left behind, undone when it stops short: a hidden
/// window, and winit's window naming one. Both must go however `connect` ends,
/// or every later drag is sent to a window nobody answers for.
struct Undone<'a> {
    conn: &'a RustConnection,
    window: u32,
    xdnd_proxy: Option<u32>,
    proxy: Option<u32>,
    source: Option<u32>,
}

impl Drop for Undone<'_> {
    fn drop(&mut self) {
        if let Some(atom) = self.xdnd_proxy {
            let _ = self.conn.delete_property(self.window, atom);
        }
        if let Some(proxy) = self.proxy {
            let _ = self.conn.destroy_window(proxy);
        }
        if let Some(source) = self.source {
            let _ = self.conn.destroy_window(source);
        }
        let _ = self.conn.flush();
    }
}

/// What wakes the thread out of its wait for the display: a frame has work for
/// it (a drag out that begins, an answer to a drag in) and must not wait for the
/// slow tick. An eventfd, polled beside the connection: Linux only, like the
/// rest of this module. With none (the call failed) the thread is still woken by
/// its tick, as before.
pub(crate) struct Wake(Mutex<Option<OwnedFd>>);

impl Wake {
    pub(crate) fn new() -> Wake {
        // SAFETY: eventfd takes no pointers; the fd it returns is ours alone.
        let fd = unsafe { libc::eventfd(0, libc::EFD_NONBLOCK | libc::EFD_CLOEXEC) };
        // SAFETY: a non-negative fd just made and owned by nobody else.
        Wake(Mutex::new((fd >= 0).then(|| unsafe { OwnedFd::from_raw_fd(fd) })))
    }

    /// Makes the wait return now, or at once when it is next entered: the count
    /// stays until `drain`, so a wake sent while the thread works is not lost.
    pub(crate) fn notify(&self) {
        let Ok(fd) = self.0.lock() else { return };
        if let Some(fd) = fd.as_ref() {
            let one = 1u64.to_ne_bytes();
            // SAFETY: eight bytes from a live buffer, to an open eventfd. A full
            // counter (EAGAIN) already says "woken".
            unsafe { libc::write(fd.as_raw_fd(), one.as_ptr().cast(), one.len()) };
        }
    }

    /// The fd to poll, or -1 (which `poll` skips) once closed or when none was made.
    pub(crate) fn fd(&self) -> RawFd {
        self.0.lock().ok().and_then(|fd| fd.as_ref().map(AsRawFd::as_raw_fd)).unwrap_or(-1)
    }

    /// Takes the wakes that came: the wait blocks again until the next one.
    pub(crate) fn drain(&self) {
        let Ok(fd) = self.0.lock() else { return };
        if let Some(fd) = fd.as_ref() {
            let mut count = [0u8; 8];
            // SAFETY: eight bytes into a live buffer, from an open eventfd that
            // never blocks.
            unsafe { libc::read(fd.as_raw_fd(), count.as_mut_ptr().cast(), count.len()) };
        }
    }

    /// The thread ended: the fd is closed, and a later `notify` finds none.
    pub(crate) fn close(&self) {
        if let Ok(mut fd) = self.0.lock() {
            *fd = None;
        }
    }
}

/// Waits for the connection (`conn`) to have something to read, a wake (`wake`)
/// or `tick`, whichever is first. Returns whether it was the wake.
pub(crate) fn wait(conn: RawFd, wake: RawFd, tick: Duration) -> bool {
    let mut fds = [libc::pollfd { fd: conn, events: libc::POLLIN, revents: 0 }, libc::pollfd { fd: wake, events: libc::POLLIN, revents: 0 }];
    // SAFETY: two valid pollfds, and a count of two.
    unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, tick.as_millis() as i32) };
    fds[1].revents & libc::POLLIN != 0
}

/// What the thread and the frames share.
struct Shared {
    ctx: egui::Context,
    /// winit's window.
    window: u32,
    drags: Mutex<Drags>,
    /// The drag Lumen carries out, while it is going.
    out: Mutex<Option<DragOut>>,
    /// Set by the thread once connected.
    wire: OnceLock<Wire>,
    /// Whether the thread still serves the wire: a frame must not answer through
    /// a connection nobody reads. Only flipped under the `drags` lock (`close`),
    /// and read under it where a frame acts on it.
    alive: AtomicBool,
    /// The threads serving requests for the data of a drag out right now.
    serving: Arc<AtomicUsize>,
    /// Wakes the thread out of its wait: see `Wake`.
    wake: Wake,
    /// What the frames decided for the drags in, for the thread to send: a
    /// frame never talks to the X server. Pushed under the `drags` lock, with
    /// the decision; emptied by the thread (and by `close`, for the end).
    answers: Mutex<Vec<Out>>,
    /// A drag out could not be started: not tried again for this window. Set by
    /// the thread when the server fails it, and by a frame when it cannot be
    /// begun; read by the frames.
    out_failed: AtomicBool,
}

impl Shared {
    fn new(window: u32, ctx: egui::Context) -> Shared {
        Shared {
            ctx,
            window,
            drags: Mutex::new(Drags::default()),
            out: Mutex::new(None),
            wire: OnceLock::new(),
            alive: AtomicBool::new(true),
            serving: Arc::new(AtomicUsize::new(0)),
            wake: Wake::new(),
            answers: Mutex::new(Vec::new()),
            out_failed: AtomicBool::new(false),
        }
    }

    /// Dragging out is off for this window: the frames stop trying.
    fn fail_out(&self) {
        self.out_failed.store(true, Ordering::Release);
        self.ctx.request_repaint();
    }

    fn out_failed(&self) -> bool {
        self.out_failed.load(Ordering::Acquire)
    }

    /// The thread ends: the frames stop answering for it, and what the drags
    /// owed their sources is returned for the wire to send (a source whose drop
    /// was let go waits for its `XdndFinished`). The flip and the settling are
    /// one step under the `drags` lock, which every frame's answer takes: a
    /// frame answers before it, whole, or finds the thread gone and says nothing.
    fn close(&self) -> Vec<Out> {
        let mut out = match self.drags.lock() {
            Ok(mut drags) => {
                self.alive.store(false, Ordering::Release);
                // What the frames answered and the thread did not send yet goes
                // first: it was decided before the drags were forgotten.
                let mut out = self.take_answers();
                out.extend(drags.forget());
                out
            }
            Err(_) => {
                self.alive.store(false, Ordering::Release);
                self.take_answers()
            }
        };
        // After the flip: a drag out that begins now sees it and is refused.
        if let Ok(mut drag) = self.out.lock() {
            *drag = None;
        }
        if !out.is_empty() {
            out.push(Out::Repaint);
        }
        out
    }

    /// What a frame decided for the drag `id` it saw: what the wire is to do,
    /// queued for the thread (the wire is its, and a frame never talks to the X
    /// server) and the thread woken to send it at once. Nothing once the thread
    /// ended. Decided and queued under the `drags` lock, which `close` takes
    /// to flip `alive` and to take the queue: an answer is queued before the
    /// end, whole, and sent by it, or finds the thread gone and says nothing.
    fn answer_drag(&self, id: u64, verdict: Option<Mode>, took: bool) {
        let Ok(mut drags) = self.drags.lock() else { return };
        if !self.alive.load(Ordering::Acquire) {
            return;
        }
        let out = drags.answered(id, verdict, took);
        if out.is_empty() {
            return;
        }
        if let Ok(mut answers) = self.answers.lock() {
            answers.extend(out);
        }
        drop(drags);
        self.wake.notify();
    }

    /// The thread sends what the frames answered since it last looked.
    fn send_answers(&self) {
        let out = self.take_answers();
        if !out.is_empty() {
            self.dispatch(out);
        }
    }

    /// The drag out is over because the thread ends: the target it is over (if
    /// its drop was not sent) is left, and the selection given up if owned.
    fn end_out(&self) -> Option<Settled> {
        let mut out = self.out.lock().ok()?;
        let steps = out.as_mut()?.cancel();
        settle(&mut out, steps)
    }

    /// What the frames decided and the thread has not sent yet.
    fn take_answers(&self) -> Vec<Out> {
        self.answers.lock().map(|mut answers| std::mem::take(&mut *answers)).unwrap_or_default()
    }

    /// Whether a drag out is going: the pointer and the selection are its.
    fn out_running(&self) -> bool {
        self.out.lock().is_ok_and(|out| out.is_some())
    }

    /// Hands `paths` to another app, once the thread has connected: the thread
    /// asks the server for the time the selection is taken at when it next
    /// looks. The frames hand egui's own drag off only once this took.
    fn begin_out(&self, paths: Vec<PathBuf>) -> bool {
        if self.wire.get().is_none() {
            return false;
        }
        let began = self.begin_state(paths);
        if began {
            self.ctx.request_repaint();
        }
        began
    }

    /// The state of a drag out that begins: false when the thread ended, since
    /// nobody would follow it.
    fn begin_state(&self, paths: Vec<PathBuf>) -> bool {
        let Ok(mut out) = self.out.lock() else { return false };
        if !self.alive.load(Ordering::Acquire) {
            return false;
        }
        *out = Some(DragOut::new(paths));
        // The thread starts it now, not at the end of its wait.
        self.wake.notify();
        true
    }

    /// Escape during a drag out: the thread leaves the target, if any, and gives
    /// up the selection at its next tick (a dropped drag is not left again). A
    /// frame only says so: the wire is the thread's.
    fn cancel_out(&self) {
        let Ok(mut out) = self.out.lock() else { return };
        if let Some(drag) = out.as_mut() {
            drag.cancelled = true;
        }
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
        // A drag out is left (its target would wait for a source that is gone) and
        // its selection given up; what the drags owed goes out too, all while the
        // hidden windows exist.
        let left = self.0.end_out();
        let owed = self.0.close();
        if let (Some(settled), Some(wire)) = (left, self.0.wire.get()) {
            send(wire, settled);
        }
        self.0.apply(owed);
        if let Some(wire) = self.0.wire.get() {
            wire.undo();
        }
        self.0.wake.close();
    }
}

/// The X11 side of drag and drop in: nothing until the first frame shows an X11
/// window, nothing at all on Wayland and Windows.
#[derive(Default)]
pub struct Receiver {
    state: Setup,
    /// Escape was pressed in the frame's raw input: a drag out in progress is
    /// cancelled by it. Read before egui's own widgets run, because egui takes
    /// Escape to close its popups and the event is gone by the end of the frame.
    escape: bool,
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
        let ppp = ctx.pixels_per_point();
        let drags = worker.shared.drags.lock().ok()?;
        // A thread that ended answers nothing: its drag is nobody's to draw.
        if !worker.shared.alive.load(Ordering::Acquire) {
            return None;
        }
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
    /// of the action or the no-drop one; ends a drop that was let go. Only
    /// decides: the thread sends it, woken at once.
    pub fn answer(&mut self, verdict: Option<Mode>, took: bool) {
        let Setup::Running(worker) = &mut self.state else { return };
        let Some(id) = worker.seen.take() else { return };
        worker.shared.answer_drag(id, verdict, took);
    }

    /// After the list is drawn: when an entry carried inside Lumen is leaving
    /// (past the window's edge, or Alt held, as on Wayland), hands it to another
    /// app as an XDND v5 drag out, once per press, and ends egui's own drag.
    /// Returns whether it did. During the drag out the frames read Escape to
    /// cancel it; the thread finds the release under the pointer.
    pub fn carry_out(&mut self, ctx: &egui::Context) -> bool {
        let escape = std::mem::take(&mut self.escape);
        let Setup::Running(worker) = &mut self.state else { return false };
        if !worker.shared.alive.load(Ordering::Acquire) {
            return false;
        }
        if worker.shared.out_running() {
            if escape {
                worker.shared.cancel_out();
            }
            return false;
        }
        if worker.shared.out_failed() {
            return false;
        }
        let Some(drag) = crate::ui::dnd::carried_inside(ctx) else { return false };
        if !crate::wayland_dnd::leaving(ctx) {
            return false;
        }
        // egui keeps the drag until the drag out is really going: the release
        // is still its own, and handing it off before owning the selection
        // would lose the files.
        if worker.shared.begin_out(drag.paths) {
            crate::ui::dnd::hand_off(ctx);
            true
        } else if worker.shared.wire.get().is_none() {
            // The thread has not connected yet: look again soon.
            ctx.request_repaint_after(TICK);
            false
        } else {
            eprintln!("[lumen] dragging files out is off: the drag could not be started");
            worker.shared.fail_out();
            false
        }
    }

    /// The frame's raw input, before egui's widgets run: an Escape press is
    /// remembered so `carry_out` can cancel a drag out with it (egui closes its
    /// own popups with Escape and the event is consumed before the frame ends).
    pub fn escape(&mut self, raw_input: &egui::RawInput) {
        if raw_input.events.iter().any(|event| matches!(event, egui::Event::Key { key: egui::Key::Escape, pressed: true, .. })) {
            self.escape = true;
        }
    }

    /// Whether a drag out is going: `None` while no X11 thread runs, so the
    /// frames never end a drag another backend carries.
    pub fn out_running(&self) -> Option<bool> {
        let Setup::Running(worker) = &self.state else { return None };
        Some(worker.shared.out_running())
    }

    /// A receiver whose thread carries a drag out, with no display.
    #[cfg(test)]
    pub fn with_drag_out() -> Self {
        let shared = Arc::new(Shared::new(0, egui::Context::default()));
        assert!(shared.begin_state(vec![PathBuf::from("a.txt")]), "a live thread takes a drag out");
        let worker = Worker { shared, stop: Arc::new(AtomicBool::new(false)), thread: None, seen: None };
        Receiver { state: Setup::Running(worker), escape: false }
    }

    /// The drag out of `with_drag_out` ended: dropped, finished or cancelled.
    #[cfg(test)]
    pub fn end_drag_out(&self) {
        if let Setup::Running(worker) = &self.state
            && let Ok(mut out) = worker.shared.out.lock()
        {
            *out = None;
        }
    }

    /// Stops the thread, which takes `XdndProxy` off winit's window and
    /// destroys its own. Before the window goes: it must not touch the display
    /// once winit has closed it.
    pub fn stop(&mut self) {
        if let Setup::Running(worker) = std::mem::take(&mut self.state) {
            worker.stop.store(true, Ordering::Relaxed);
            // Out of its wait now, not at the end of the tick.
            worker.shared.wake.notify();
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
        let mut undone = Undone { conn: &conn, window, xdnd_proxy: None, proxy: None, source: None };
        let atoms = Atoms::new(&conn)?.reply()?;
        let root = conn.setup().roots.get(screen).ok_or("no screen")?.root;
        let proxy = conn.generate_id()?;
        undone.proxy = Some(proxy);
        // The window a drag out owns the selection with: its own, so the proxy
        // above keeps its mask for a drag in (a source that dies is watched on
        // the same window a drag out writes its properties to).
        let source = conn.generate_id()?;
        undone.source = Some(source);
        // Input only, 1x1, never mapped: they exist to be named and written to.
        conn.create_window(0, proxy, root, 0, 0, 1, 1, 0, WindowClass::INPUT_ONLY, 0, &CreateWindowAux::new())?;
        conn.create_window(0, source, root, 0, 0, 1, 1, 0, WindowClass::INPUT_ONLY, 0, &CreateWindowAux::new())?;
        // The time a drag out starts with is the one of a property change here.
        conn.change_window_attributes(source, &ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE | EventMask::STRUCTURE_NOTIFY))?;
        conn.change_property32(PropMode::REPLACE, proxy, atoms.XdndAware, AtomEnum::ATOM, &[VERSION])?;
        conn.change_property32(PropMode::REPLACE, proxy, atoms.XdndProxy, AtomEnum::WINDOW, &[proxy])?;
        // A target that follows a source's proxy reaches this one and no other.
        conn.change_property32(PropMode::REPLACE, source, atoms.XdndProxy, AtomEnum::WINDOW, &[source])?;
        // A source reads this on the window under the pointer, then checks that the proxy names itself.
        conn.change_property32(PropMode::REPLACE, window, atoms.XdndProxy, AtomEnum::WINDOW, &[proxy])?.check()?;
        undone.xdnd_proxy = Some(atoms.XdndProxy);
        conn.flush()?;
        let kinds = offers(&atoms);
        let types = kinds.iter().map(|(atom, _)| *atom).collect();
        let max_request = conn.maximum_request_bytes();
        // Whole: there is nothing left to undo.
        undone.xdnd_proxy = None;
        undone.proxy = None;
        undone.source = None;
        drop(undone);
        Ok(Wire { conn, atoms, root, proxy, source, window, types, kinds, max_request })
    }

    /// Undoes what `connect` made: winit's window no longer names a window that
    /// is gone, and the hidden ones are destroyed.
    fn undo(&self) {
        drop(Undone {
            conn: &self.conn,
            window: self.window,
            xdnd_proxy: Some(self.atoms.XdndProxy),
            proxy: Some(self.proxy),
            source: Some(self.source),
        });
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

    /// Asks the server for a time: the `PropertyNotify` of a change on our
    /// source window carries one, and no other request of the core protocol
    /// hands one out. It is the time the selection is taken at and the
    /// positions are timed with. The mask is set again each time: a drag in
    /// that came from this very window (Lumen's own window dragged back over)
    /// is watched by `watch`, which replaces it.
    fn request_time(&self) -> bool {
        let mask = EventMask::PROPERTY_CHANGE | EventMask::STRUCTURE_NOTIFY;
        let _ = self.conn.change_window_attributes(self.source, &ChangeWindowAttributesAux::new().event_mask(mask));
        self.conn.change_property8(PropMode::REPLACE, self.source, self.atoms.LUMEN_TIME, AtomEnum::STRING, b"1").is_ok()
    }

    /// Owns `XdndSelection` at `time` and puts the type and action lists on
    /// our source window: the targets another app reads when it enters.
    fn start_source(&self, time: u32) -> bool {
        let copies = [self.atoms.XdndActionCopy, self.atoms.XdndActionMove];
        let queued = self.conn.set_selection_owner(self.source, self.atoms.XdndSelection, time).is_ok()
            && self.conn.change_property32(PropMode::REPLACE, self.source, self.atoms.XdndTypeList, AtomEnum::ATOM, &self.types).is_ok()
            && self.conn.change_property32(PropMode::REPLACE, self.source, self.atoms.XdndActionList, AtomEnum::ATOM, &copies).is_ok();
        self.flush();
        queued
    }

    /// Gives the selection up: the window is no longer its owner.
    fn give_up_selection(&self, time: u32) {
        let _ = self.conn.set_selection_owner(x11rb::NONE, self.atoms.XdndSelection, time);
        self.flush();
    }

    /// The kind whose payload answers an offered target.
    fn kind_of(&self, target: u32) -> Option<&'static str> {
        self.kinds.iter().find(|(atom, _)| *atom == target).map(|(_, kind)| *kind)
    }

    /// Sends the steps a drag out decided, in order: requests with no reply, so
    /// no round trip; the flush after them is the only call that can wait.
    fn apply_steps(&self, time: u32, steps: &[Step]) {
        for step in steps {
            match step {
                Step::Leave(dest) => self.send(*dest, self.atoms.XdndLeave, leave_words(self.source)),
                Step::Enter(target) => self.send(target.dest, self.atoms.XdndEnter, enter_words(self.source, *target, &self.types)),
                Step::Position { dest, spot } => {
                    let action = self.actions().atom(spot.action);
                    self.send(*dest, self.atoms.XdndPosition, position_words(self.source, spot.at, time, action));
                }
                Step::Drop(dest) => self.send(*dest, self.atoms.XdndDrop, drop_words(self.source, time)),
                // What came before (a leave) must go out with the end.
                Step::End => break,
            }
        }
        self.flush();
    }

    /// Where the pointer is, whether the button that started the drag is still
    /// held and the window under it that takes a drop: walk down from the
    /// root's child, through each window's child under the pointer, and take
    /// the deepest one that has `XdndAware` (a window manager's frame has none,
    /// its client does).
    fn pointer(&self) -> Option<Pointer> {
        let reply = self.conn.query_pointer(self.root).ok()?.reply().ok()?;
        if !reply.same_screen {
            return None;
        }
        let mut chain = Vec::new();
        let mut window = reply.child;
        while window != 0 && chain.len() < MAX_CHAIN {
            chain.push(Link { window, aware: self.aware_of(window), proxy: self.proxy_of(window) });
            let child = self.conn.query_pointer(window).ok()?.reply().ok()?.child;
            if child == window {
                break;
            }
            window = child;
        }
        Some(Pointer { at: (reply.root_x as i32, reply.root_y as i32), mask: u16::from(reply.mask), target: target_in(&chain) })
    }

    /// The `XdndAware` version of a window, when it has one.
    fn aware_of(&self, window: u32) -> Option<u32> {
        let reply = self.conn.get_property(false, window, self.atoms.XdndAware, AtomEnum::ANY, 0, 1).ok()?.reply().ok()?;
        reply.value32().and_then(|mut values| values.next())
    }

    /// The `XdndProxy` of a window, when it names one.
    fn proxy_of(&self, window: u32) -> Option<u32> {
        let reply = self.conn.get_property(false, window, self.atoms.XdndProxy, AtomEnum::WINDOW, 0, 1).ok()?.reply().ok()?;
        reply.value32().and_then(|mut values| values.next())
    }

    /// Answers a selection conversion of a drag out: `property` 0 refuses it.
    fn notify(&self, requestor: u32, selection: u32, target: u32, property: u32, time: u32) {
        let event = xproto::SelectionNotifyEvent {
            response_type: xproto::SELECTION_NOTIFY_EVENT,
            sequence: 0,
            time,
            requestor,
            selection,
            target,
            property,
        };
        let _ = self.conn.send_event(false, requestor, EventMask::NO_EVENT, event);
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
    let mut events = Events { shared: &shared, wire };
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
        // What the frames answered goes out first: a status must not wait.
        shared.send_answers();
        let now = Instant::now();
        // A source that never answers the list conversion must not hold the
        // drag: past the limit its position is refused and the drag forgotten.
        let out = match shared.drags.lock() {
            Ok(mut drags) => drags.deadline(now),
            Err(_) => Vec::new(),
        };
        shared.dispatch(out);
        // The drag out is followed here: winit keeps the pointer (its implicit
        // grab while the button is held), but only this thread asks the server
        // where it is, whether it was let go and which window is under it.
        tick_out(&shared, wire, now);
        wire.flush();
        // A drag out is followed about every frame; otherwise the slow tick.
        let tick = if shared.out_running() { OUT_TICK } else { TICK };
        if wait(fd, shared.wake.fd(), tick) {
            shared.wake.drain();
        }
    }
}

/// The X calls the drag out makes: a seam, so that its tick runs with no display.
trait Server {
    fn request_time(&self) -> bool;
    fn start_source(&self, time: u32) -> bool;
    fn pointer(&self) -> Option<Pointer>;
    /// Sends the steps, in order.
    fn apply_steps(&self, time: u32, steps: &[Step]);
    fn give_up_selection(&self, time: u32);
}

impl Server for Wire {
    fn request_time(&self) -> bool {
        Wire::request_time(self)
    }
    fn start_source(&self, time: u32) -> bool {
        Wire::start_source(self, time)
    }
    fn pointer(&self) -> Option<Pointer> {
        Wire::pointer(self)
    }
    fn apply_steps(&self, time: u32, steps: &[Step]) {
        Wire::apply_steps(self, time, steps)
    }
    fn give_up_selection(&self, time: u32) {
        Wire::give_up_selection(self, time)
    }
}

/// Steps a drag out decided, with what sending them needs once the lock of the
/// drag is let go.
struct Settled {
    steps: Vec<Step>,
    time: u32,
    /// The drag is over: the selection is given up after the steps.
    end: bool,
    /// The selection was taken: only then is there one to give up (giving up
    /// one never owned would take another app's).
    owned: bool,
}

/// Takes `steps` from the drag `out` holds: when they end it, the drag is
/// cleared at once, so that nothing sees it half over while they are sent.
fn settle(out: &mut Option<DragOut>, steps: Vec<Step>) -> Option<Settled> {
    let drag = out.as_ref()?;
    let settled = Settled { end: steps.contains(&Step::End), time: drag.time, owned: drag.owned, steps };
    if settled.end {
        *out = None;
    }
    Some(settled)
}

/// Sends what `settle` took, with no lock held.
fn send(server: &impl Server, settled: Settled) {
    server.apply_steps(settled.time, &settled.steps);
    if settled.end && settled.owned {
        server.give_up_selection(settled.time);
    }
}

/// Drives the drag out of Lumen, when there is one: asks the server for the
/// time it starts with, then follows the pointer until the button is up, a
/// status accepts or refuses, and the drop is finished.
///
/// The lock of the drag is held for state only: what to do is decided under
/// it, the server is called with it let go. Frames look at the drag every time
/// they run, and none of them may wait for the X server.
///
/// Returns whether the drag could not be started (the server gave no time, or
/// the selection could not be owned): it is gone, and the caller marks dragging
/// out as failed for the window, as a frame does when it cannot begin one.
fn source_tick(out: &Mutex<Option<DragOut>>, server: &impl Server, now: Instant) -> bool {
    let next = match out.lock() {
        Ok(mut out) => out.as_mut().map_or(Next::Nothing, |drag| drag.next(now)),
        Err(_) => return false,
    };
    let steps = match next {
        Next::Nothing => return false,
        Next::AskTime => {
            if !server.request_time() {
                eprintln!("[lumen] dragging files out is off: the display gave no time");
                if let Ok(mut out) = out.lock() {
                    *out = None;
                }
                return true;
            }
            return false;
        }
        Next::Own(time) => {
            if !server.start_source(time) {
                eprintln!("[lumen] dragging files out is off: the selection could not be owned");
                if let Ok(mut out) = out.lock() {
                    *out = None;
                }
                return true;
            }
            return false;
        }
        Next::Steps(steps) => steps,
        Next::Follow => {
            // The round trips to the server, with nothing held.
            let pointer = server.pointer();
            match out.lock() {
                Ok(mut out) => out.as_mut().map_or(Vec::new(), |drag| drag.follow(pointer)),
                Err(_) => return false,
            }
        }
    };
    let settled = match out.lock() {
        Ok(mut out) => settle(&mut out, steps),
        Err(_) => return false,
    };
    if let Some(settled) = settled {
        send(server, settled);
    }
    false
}

/// What the thread does of the drag out at each of its looks: follows it, and
/// tells the frames dragging out is off for the window when the server could
/// not start it, as a frame that cannot begin one does.
fn tick_out(shared: &Shared, server: &impl Server, now: Instant) {
    if source_tick(&shared.out, server, now) {
        shared.fail_out();
    }
}

/// The events of the connection, turned into what the state decides and what
/// the wire is to do.
struct Events<'a> {
    shared: &'a Arc<Shared>,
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
                } else if message.type_ == atoms.XdndStatus {
                    self.status(data);
                } else if message.type_ == atoms.XdndFinished {
                    self.finished(data[0]);
                }
            }
            Event::SelectionNotify(notify) => self.converted(notify),
            // Another app converted the selection a drag out owns.
            Event::SelectionRequest(request) => self.request(request),
            // The time the server was asked for, for a drag out.
            Event::PropertyNotify(notify) => self.property(notify),
            // Another app took `XdndSelection`: our drag out is over.
            Event::SelectionClear(clear) => self.cleared(clear),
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

    /// A target answered the position in flight: the newest position goes
    /// after it, or the release decides the drop.
    fn status(&mut self, data: [u32; 5]) {
        let settled = {
            let Ok(mut out) = self.shared.out.lock() else { return };
            let Some(drag) = out.as_mut() else { return };
            // A status of a target the drag is not over any more is stale.
            if !drag.is_target(data[0]) {
                return;
            }
            let steps = drag.statused(status_accepted(data));
            settle(&mut out, steps)
        };
        if let Some(settled) = settled {
            send(self.wire, settled);
        }
    }

    /// The target finished with the drop: the drag out is over and the
    /// selection is given up.
    fn finished(&mut self, window: u32) {
        let settled = {
            let Ok(mut out) = self.shared.out.lock() else { return };
            let Some(drag) = out.as_ref() else { return };
            if !drag.is_target(window) {
                return;
            }
            settle(&mut out, vec![Step::End])
        };
        if let Some(settled) = settled {
            send(self.wire, settled);
        }
    }

    /// The server told the time the drag out starts at: owning `XdndSelection`
    /// with it is the thread's next step.
    fn property(&mut self, notify: xproto::PropertyNotifyEvent) {
        if notify.window != self.wire.source || notify.atom != self.wire.atoms.LUMEN_TIME {
            return;
        }
        if let Ok(mut out) = self.shared.out.lock()
            && let Some(drag) = out.as_mut().filter(|drag| !drag.ready)
        {
            drag.time = notify.time;
            drag.ready = true;
            drag.waiting = false;
        }
    }

    /// Another app took `XdndSelection` from our source window: whatever was
    /// left of the drag out is over.
    fn cleared(&mut self, clear: xproto::SelectionClearEvent) {
        if clear.selection != self.wire.atoms.XdndSelection || clear.owner != self.wire.source {
            return;
        }
        if let Ok(mut out) = self.shared.out.lock() {
            *out = None;
        }
    }

    /// Another app asks for the data of the drag out: the payload is written to
    /// its property and `SelectionNotify` sent, off the X thread (a portal
    /// kind waits for the session bus, and a slow request must not stop the
    /// pointer being followed). `TARGETS` answers the list of every target;
    /// a target never offered, or a payload past what one request may carry,
    /// is refused with no property, and so is any request that comes when no
    /// drag out is going (it ended, or this is not our selection) or when
    /// `MAX_SERVING` requests are being served: a requestor is never left
    /// waiting, and never given a thread of its own without bound.
    fn request(&mut self, request: xproto::SelectionRequestEvent) {
        let reply = {
            let out = self.shared.out.lock();
            reply_to(request.selection, self.wire.atoms.XdndSelection, out.as_ref().ok().and_then(|out| out.as_ref()))
        };
        let (paths, transfer) = match reply {
            Reply::Refuse => return self.refuse(&request),
            Reply::Serve { paths, transfer } => (paths, transfer),
        };
        let Some(slot) = Slot::take(&self.shared.serving, MAX_SERVING) else { return self.refuse(&request) };
        let shared = self.shared.clone();
        // A client that names no property (an old one) is answered in its target.
        let property = if request.property == 0 { request.target } else { request.property };
        let writer = std::thread::Builder::new().name("lumen-x11-dnd-serve".into()).spawn(move || {
            // The place is given back when this thread is done, however it ends.
            let _slot = slot;
            let Some(wire) = shared.wire.get() else { return };
            let targets = wire.atoms.TARGETS;
            if request.target == targets {
                let reply = targets_reply(&wire.kinds, targets);
                let _ = wire.conn.change_property32(PropMode::REPLACE, request.requestor, property, AtomEnum::ATOM, &reply);
                wire.notify(request.requestor, request.selection, request.target, property, request.time);
            } else if let Some(kind) = wire.kind_of(request.target)
                && let Some(payload) = crate::wayland_dnd::payload_for(kind, &paths, &transfer)
                && fits(payload.len(), wire.max_request)
            {
                let _ = wire.conn.change_property8(PropMode::REPLACE, request.requestor, property, request.target, &payload);
                wire.notify(request.requestor, request.selection, request.target, property, request.time);
            } else {
                wire.notify(request.requestor, request.selection, request.target, x11rb::NONE, request.time);
            }
            wire.flush();
        });
        if let Err(err) = writer {
            eprintln!("[lumen] answering the dragged files failed: {err}");
            self.refuse(&request);
        }
    }

    /// Tells a requestor no: a `SelectionNotify` with no property.
    fn refuse(&self, request: &xproto::SelectionRequestEvent) {
        self.wire.notify(request.requestor, request.selection, request.target, x11rb::NONE, request.time);
        self.wire.flush();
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
        assert_eq!(
            finished_action(Some(Mode::Move), move_only),
            None,
            "a move-only source is never told a move finished: it would delete its files while Lumen's batch is still running"
        );
    }

    #[test]
    fn a_move_only_source_is_finished_as_not_performed_and_deletes_nothing() {
        let move_only = Allowed { copy: false, mov: true };
        let mut drags = Drags::default();
        drags.enter(Instant::now(), 0x600002, &enter(0x400001), true, Some(move_only));
        drags.position(Instant::now(), 0x400001, Some((1, 2)), Some(0), Suggested::Other, 99);
        drags.list(Some(vec![PathBuf::from("/a")]));
        let id = drags.hover().expect("the drag").id;
        assert_eq!(
            drags.answered(id, Some(Mode::Move), false),
            vec![Out::Status { window: 0x600002, source: 0x400001, action: Some(Mode::Move) }],
            "the move it offers is accepted while hovering"
        );
        drags.dropped(0x400001);
        let out = drags.answered(id, Some(Mode::Move), true);
        assert_eq!(
            out,
            vec![
                Out::Watch { window: 0x400001, on: false },
                Out::Finished { window: 0x600002, source: 0x400001, version: 5, action: None },
            ],
            "Lumen moves the files itself: the source is told the drop was not performed, never a move"
        );
        assert_eq!(finished_words(0x600002, None, ACTIONS), [0x600002, 0, 0, 0, 0], "not accepted, no action: nothing for the source to delete");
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

    fn target(window: u32) -> Target {
        Target { window, dest: window, version: 5 }
    }

    fn spot(at: (i32, i32), action: Mode) -> Spot {
        Spot { at, action }
    }

    fn out(paths: &[&str]) -> DragOut {
        let mut out = DragOut::new(paths.iter().map(PathBuf::from).collect());
        out.ready = true;
        out.owned = true;
        out
    }

    fn fake_atoms() -> Atoms {
        Atoms {
            XdndAware: 1,
            XdndEnter: 2,
            XdndPosition: 3,
            XdndStatus: 4,
            XdndLeave: 5,
            XdndDrop: 6,
            XdndFinished: 7,
            XdndTypeList: 8,
            XdndActionList: 9,
            XdndSelection: 10,
            XdndProxy: 11,
            XdndActionCopy: 12,
            XdndActionMove: 13,
            INCR: 14,
            TARGETS: 15,
            UTF8_STRING: 16,
            TEXT_PLAIN: 17,
            TEXT_PLAIN_UTF8: 18,
            PORTAL_FILE_TRANSFER: 19,
            PORTAL_FILES: 20,
            LUMEN_TIME: 21,
            URI_LIST: 22,
            LUMEN_DND: 23,
        }
    }

    #[test]
    fn the_target_is_the_deepest_window_under_the_pointer_that_takes_a_drop() {
        let frame = |window, aware, proxy| Link { window, aware, proxy };
        assert_eq!(target_in(&[]), None, "nothing under the pointer");
        assert_eq!(target_in(&[frame(1, None, None)]), None, "the root's child has no XdndAware");
        assert_eq!(
            target_in(&[frame(1, None, None), frame(2, Some(5), None)]),
            Some(Target { window: 2, dest: 2, version: 5 }),
            "the window manager's frame has none, its client does"
        );
        assert_eq!(
            target_in(&[frame(1, None, None), frame(2, Some(3), None), frame(3, Some(5), None)]),
            Some(Target { window: 3, dest: 3, version: 5 }),
            "the deepest one wins"
        );
        assert_eq!(
            target_in(&[frame(1, None, None), frame(2, Some(5), Some(9))]),
            Some(Target { window: 2, dest: 9, version: 5 }),
            "messages go to its proxy"
        );
    }

    #[test]
    fn the_version_spoken_is_ours_or_the_targets_whichever_is_lower() {
        let target = |aware: u32| Target { window: 2, dest: 2, version: aware.min(VERSION) };
        assert_eq!(target_in(&[Link { window: 2, aware: Some(3), proxy: None }]), Some(target(3)));
        assert_eq!(target_in(&[Link { window: 2, aware: Some(7), proxy: None }]), Some(target(5)));
    }

    #[test]
    fn an_enter_names_our_window_and_puts_up_to_three_types_inline() {
        assert_eq!(enter_words(0x600001, target(0x400001), &[11, 12]), [0x600001, 5 << 24, 11, 12, 0], "the empty slot is no type");
        assert_eq!(enter_words(0x600001, Target { version: 3, ..target(0x400001) }, &[11, 12, 13]), [0x600001, 3 << 24, 11, 12, 13]);
        assert_eq!(enter_words(0x600001, target(0x400001), &[11, 12, 13, 14]), [0x600001, 5 << 24 | 1, 11, 12, 13], "more are in XdndTypeList");
    }

    #[test]
    fn a_position_packs_the_root_pointer_and_names_the_suggested_action() {
        assert_eq!(pack((100, 50)), 100 << 16 | 50);
        assert_eq!(unpack(pack((65535, 65535))), (-1, -1), "two's complement");
        assert_eq!(unpack(pack((-4, 5))), (-4, 5));
        assert_eq!(position_words(0x600001, (100, 50), 99, 72), [0x600001, 0, 100 << 16 | 50, 99, 72]);
    }

    #[test]
    fn a_leave_and_a_drop_carry_only_the_source_and_a_time() {
        assert_eq!(leave_words(0x600001), [0x600001, 0, 0, 0, 0]);
        assert_eq!(drop_words(0x600001, 99), [0x600001, 0, 99, 0, 0]);
    }

    #[test]
    fn a_status_is_accepted_by_its_first_bit() {
        assert!(status_accepted([0x600002, 3, 0, 0, 72]));
        assert!(!status_accepted([0x600002, 2, 0, 0, 0]), "not accepted");
    }

    #[test]
    fn the_suggested_action_is_a_copy_unless_shift_is_held() {
        let shift = u16::from(KeyButMask::SHIFT);
        let control = u16::from(KeyButMask::CONTROL);
        assert_eq!(out_action(0), Mode::Copy);
        assert_eq!(out_action(shift), Mode::Move);
        assert_eq!(out_action(control), Mode::Copy, "Ctrl asks the same copy");
        assert_eq!(out_action(shift | control), Mode::Copy, "Ctrl wins");
        assert_eq!(out_action(u16::from(KeyButMask::BUTTON1)), Mode::Copy);
    }

    #[test]
    fn the_primary_button_held_in_the_mask_is_the_drag_still_down() {
        assert!(!button_held(0));
        assert!(button_held(u16::from(KeyButMask::BUTTON1)));
        assert!(!button_held(u16::from(KeyButMask::BUTTON3)), "another button is not this drag");
        assert!(button_held(u16::from(KeyButMask::BUTTON1 | KeyButMask::SHIFT)));
    }

    #[test]
    fn one_position_is_in_flight_and_the_newest_waits_for_its_status() {
        let mut out = out(&["/a"]);
        let first = spot((10, 20), Mode::Copy);
        assert_eq!(out.aimed(Some((target(2), first))), vec![Step::Enter(target(2)), Step::Position { dest: 2, spot: first }]);
        assert_eq!(out.aimed(Some((target(2), spot((11, 20), Mode::Copy)))), Vec::new(), "one in flight");
        let newest = spot((12, 20), Mode::Copy);
        assert_eq!(out.aimed(Some((target(2), newest))), Vec::new());
        assert_eq!(out.statused(true), vec![Step::Position { dest: 2, spot: newest }], "the newest after the status");
        assert_eq!(out.statused(true), Vec::new(), "nothing new");
        assert_eq!(out.aimed(Some((target(2), newest))), Vec::new(), "the same spot is not sent twice");
        assert!(out.accepted);
    }

    #[test]
    fn leaving_the_target_says_leave_and_moving_between_targets_enters_the_new_one() {
        let mut out = out(&["/a"]);
        let first = spot((1, 2), Mode::Copy);
        out.aimed(Some((target(2), first)));
        out.statused(true);
        let next = spot((3, 4), Mode::Move);
        assert_eq!(
            out.aimed(Some((target(3), next))),
            vec![Step::Leave(2), Step::Enter(target(3)), Step::Position { dest: 3, spot: next }],
            "leave the one before, enter the new one"
        );
        assert!(!out.accepted, "the new target accepted nothing yet");
        assert_eq!(out.aimed(None), vec![Step::Leave(3)], "over nothing, leave it");
        assert_eq!(out.aimed(None), Vec::new(), "already gone");
    }

    #[test]
    fn a_release_drops_only_where_the_last_status_accepted() {
        let mut out = out(&["/a"]);
        let at = spot((1, 2), Mode::Copy);
        out.aimed(Some((target(2), at)));
        out.statused(true);
        assert_eq!(out.release(), vec![Step::Drop(2)], "accepted: it takes the files");
        assert!(out.dropped);
        assert_eq!(out.aimed(Some((target(3), at))), Vec::new(), "nothing moves once let go");
        assert_eq!(out.release(), Vec::new(), "once is enough");

        let mut out = self::out(&["/a"]);
        out.aimed(Some((target(2), at)));
        out.statused(false);
        assert_eq!(out.release(), vec![Step::Leave(2), Step::End], "refused: a leave, no drop");
        assert!(!out.dropped);

        let mut out = self::out(&["/a"]);
        assert_eq!(out.release(), vec![Step::End], "let go over no target");
    }

    #[test]
    fn a_release_waits_for_the_status_of_the_position_in_flight() {
        let mut out = out(&["/a"]);
        out.aimed(Some((target(2), spot((1, 2), Mode::Copy))));
        assert_eq!(out.release(), Vec::new(), "its status is still on its way");
        assert_eq!(out.aimed(Some((target(2), spot((9, 9), Mode::Copy)))), Vec::new(), "no new position after the release");
        assert_eq!(out.statused(true), vec![Step::Drop(2)], "accepted: the drop goes now");
        assert!(out.dropped);

        let mut out = self::out(&["/a"]);
        out.aimed(Some((target(2), spot((1, 2), Mode::Copy))));
        out.release();
        assert_eq!(out.statused(false), vec![Step::Leave(2), Step::End], "refused: a leave, no drop");
    }

    #[test]
    fn a_cancel_leaves_the_target_and_ends_the_drag() {
        let mut out = out(&["/a"]);
        assert_eq!(out.cancel(), vec![Step::End], "nothing to leave");
        let mut out = self::out(&["/a"]);
        out.aimed(Some((target(2), spot((1, 2), Mode::Copy))));
        assert_eq!(out.cancel(), vec![Step::Leave(2), Step::End]);
        assert_eq!(out.cancel(), vec![Step::End], "nothing left to leave");
        // A drop that was sent is not left again: the target has the files.
        let mut out = self::out(&["/a"]);
        out.aimed(Some((target(2), spot((1, 2), Mode::Copy))));
        out.statused(true);
        out.release();
        assert_eq!(out.cancel(), vec![Step::End], "no leave after a drop");
    }

    #[test]
    fn a_drag_that_is_never_finished_ends_on_its_own() {
        // Held, a drag is the user's, however long it takes.
        let out = out(&["/a"]);
        assert!(!out.overdue(Instant::now() + Duration::from_secs(600)), "a slow drag is not late");
        // Let go where none accepted: it ends at once, nothing waits.
        let mut out = self::out(&["/a"]);
        out.aimed(Some((target(2), spot((1, 2), Mode::Copy))));
        out.statused(false);
        assert_eq!(out.release(), vec![Step::Leave(2), Step::End]);
        // A drop whose `XdndFinished` never comes is given up on, not kept.
        let mut out = self::out(&["/a"]);
        out.aimed(Some((target(2), spot((1, 2), Mode::Copy))));
        out.statused(true);
        assert_eq!(out.release(), vec![Step::Drop(2)]);
        let dropped = out.dropped_at.expect("the drop went");
        assert!(!out.overdue(dropped));
        assert!(!out.overdue(dropped + OUT_TIMEOUT - Duration::from_millis(1)));
        assert!(out.overdue(dropped + OUT_TIMEOUT));
        // A release whose position is never answered ends too.
        let mut out = self::out(&["/a"]);
        out.aimed(Some((target(2), spot((1, 2), Mode::Copy))));
        assert_eq!(out.release(), Vec::new(), "the status is still on its way");
        let released = out.released_at.expect("the button is up");
        assert!(!out.overdue(released + OUT_TIMEOUT - Duration::from_millis(1)));
        assert!(out.overdue(released + OUT_TIMEOUT));
    }

    #[test]
    fn a_status_of_another_target_is_not_this_drags() {
        let mut out = out(&["/a"]);
        assert!(!out.is_target(2), "no target yet");
        out.aimed(Some((Target { window: 2, dest: 9, version: 5 }, spot((1, 2), Mode::Copy))));
        assert!(out.is_target(2), "the target window");
        assert!(out.is_target(9), "or the proxy that stands in for it");
        assert!(!out.is_target(3), "another window");
    }

    #[test]
    fn every_offered_kind_has_an_x11_target_and_the_text_has_the_iconv_aliases() {
        assert_eq!(targets_for("text/uri-list"), &["text/uri-list"]);
        assert_eq!(targets_for("application/vnd.portal.filetransfer"), &["application/vnd.portal.filetransfer"]);
        assert_eq!(targets_for("application/vnd.portal.files"), &["application/vnd.portal.files"]);
        assert_eq!(targets_for("text/plain;charset=utf-8"), &["text/plain;charset=utf-8", "UTF8_STRING"]);
        assert_eq!(targets_for("text/plain"), &["text/plain", "STRING"]);
        assert_eq!(targets_for("image/png"), &[] as &[&str], "a kind never offered is no target");
        for kind in crate::wayland_dnd::OFFERED {
            assert!(!targets_for(kind).is_empty(), "{kind} is offered but has no X11 target");
        }
    }

    #[test]
    fn a_drag_out_offers_one_atom_a_kind_and_the_aliases_after_it() {
        let atoms = fake_atoms();
        let offered = offers(&atoms);
        let atoms_of = |found: &[(u32, &'static str)]| found.iter().map(|(atom, kind)| (*atom, *kind)).collect::<Vec<_>>();
        assert_eq!(
            atoms_of(&offered),
            vec![
                (atoms.URI_LIST, "text/uri-list"),
                (atoms.PORTAL_FILE_TRANSFER, "application/vnd.portal.filetransfer"),
                (atoms.PORTAL_FILES, "application/vnd.portal.files"),
                (atoms.TEXT_PLAIN_UTF8, "text/plain;charset=utf-8"),
                (atoms.UTF8_STRING, "text/plain;charset=utf-8"),
                (atoms.TEXT_PLAIN, "text/plain"),
                (u32::from(AtomEnum::STRING), "text/plain"),
            ],
            "the files first, then the portal kinds, then the text and its aliases"
        );
        assert_eq!(name_atom(&atoms, "TARGETS"), atoms.TARGETS);
        assert_eq!(name_atom(&atoms, "STRING"), u32::from(AtomEnum::STRING));
        assert_eq!(name_atom(&atoms, "nonsense"), 0);
    }

    #[test]
    fn a_targets_request_answers_targets_itself_and_every_offered_target() {
        let kinds = [(22, "text/uri-list"), (17, "text/plain")];
        assert_eq!(targets_reply(&kinds, 15), vec![15, 22, 17], "TARGETS, then every target, once");
        let twice = [(22, "text/uri-list"), (22, "text/uri-list")];
        assert_eq!(targets_reply(&twice, 15), vec![15, 22]);
    }

    #[test]
    fn a_payload_past_the_server_maximum_is_refused() {
        assert!(fits(0, 4096));
        assert!(fits(4096 - 24, 4096), "the request header fits too");
        assert!(!fits(4096 - 23, 4096), "one byte past the maximum");
        assert!(!fits(5000, 1024));
    }

    #[test]
    fn an_escape_press_of_the_frame_is_remembered_to_cancel_a_drag_out() {
        let mut receiver = Receiver::default();
        let key = |key, pressed| egui::RawInput {
            events: vec![egui::Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers: egui::Modifiers::NONE }],
            ..egui::RawInput::default()
        };
        receiver.escape(&key(egui::Key::A, true));
        assert!(!receiver.escape, "another key is not the cancel");
        receiver.escape(&key(egui::Key::Escape, false));
        assert!(!receiver.escape, "the release alone is not the press");
        receiver.escape(&key(egui::Key::Escape, true));
        assert!(receiver.escape, "an Escape press is");
        // It is taken by the frame, so a stray one never cancels a later drag.
        let escape = std::mem::take(&mut receiver.escape);
        assert!(escape);
        assert!(!receiver.escape);
    }

    /// A display that is never reached while the drag out's lock is held: every
    /// call looks at the lock, as a frame waiting for it would.
    struct Lockless<'a> {
        out: &'a Mutex<Option<DragOut>>,
        pointer: Option<Pointer>,
        calls: std::cell::RefCell<Vec<&'static str>>,
        /// The call the server fails, if any.
        refuses: Option<&'static str>,
    }

    impl Lockless<'_> {
        fn reached(&self, call: &'static str) {
            self.calls.borrow_mut().push(call);
            assert!(self.out.try_lock().is_ok(), "{call}: the X server was called with the lock of the drag out held: a frame would wait for it");
        }
    }

    impl Server for Lockless<'_> {
        fn request_time(&self) -> bool {
            self.reached("request_time");
            self.refuses != Some("request_time")
        }
        fn start_source(&self, _time: u32) -> bool {
            self.reached("start_source");
            self.refuses != Some("start_source")
        }
        fn pointer(&self) -> Option<Pointer> {
            self.reached("pointer");
            self.pointer
        }
        fn apply_steps(&self, _time: u32, _steps: &[Step]) {
            self.reached("apply_steps");
        }
        fn give_up_selection(&self, _time: u32) {
            self.reached("give_up_selection");
        }
    }

    #[test]
    fn the_tick_of_a_drag_out_never_calls_the_server_with_the_lock_held() {
        let out = Mutex::new(Some(DragOut::new(vec![PathBuf::from("/a")])));
        let held = Pointer { at: (10, 20), mask: u16::from(KeyButMask::BUTTON1), target: Some(target(2)) };
        let display = Lockless { out: &out, pointer: Some(held), calls: Default::default(), refuses: None };
        let now = Instant::now();
        source_tick(&out, &display, now);
        assert_eq!(*display.calls.borrow(), ["request_time"], "the time is asked of the server first");
        {
            let mut guard = out.lock().expect("the lock");
            let drag = guard.as_mut().expect("the drag");
            drag.time = 5;
            drag.ready = true;
            drag.waiting = false;
        }
        source_tick(&out, &display, now);
        assert_eq!(display.calls.borrow().last(), Some(&"start_source"), "then the selection is owned");
        source_tick(&out, &display, now);
        assert!(display.calls.borrow().contains(&"pointer"), "then the pointer is followed");
        assert!(display.calls.borrow().contains(&"apply_steps"), "and what it decided is sent");
        // The release ends the drag: the selection is given up, still unlocked.
        let released = Pointer { mask: 0, target: None, ..held };
        let display = Lockless { pointer: Some(released), ..display };
        source_tick(&out, &display, now);
        assert!(out.lock().expect("the lock").is_none(), "the drag ended");
        assert!(display.calls.borrow().contains(&"give_up_selection"));
    }

    #[test]
    fn a_drag_out_the_server_cannot_start_is_reported_failed_not_dropped_silently() {
        for refused in ["request_time", "start_source"] {
            let out = Mutex::new(Some(DragOut::new(vec![PathBuf::from("/a")])));
            let display = Lockless { out: &out, pointer: None, calls: Default::default(), refuses: Some(refused) };
            let now = Instant::now();
            if refused == "start_source" {
                let mut guard = out.lock().expect("the lock");
                let drag = guard.as_mut().expect("the drag");
                drag.time = 5;
                drag.ready = true;
                drag.waiting = false;
            }
            assert!(source_tick(&out, &display, now), "{refused}: the tick says the drag could not be started");
            assert_eq!(display.calls.borrow().last(), Some(&refused));
            assert!(out.lock().expect("the lock").is_none(), "{refused}: the drag is gone, and the frames are told why");
        }
        // A tick that does well says nothing of the kind.
        let out = Mutex::new(Some(DragOut::new(vec![PathBuf::from("/a")])));
        let display = Lockless { out: &out, pointer: None, calls: Default::default(), refuses: None };
        assert!(!source_tick(&out, &display, Instant::now()));
        assert!(!source_tick(&Mutex::new(None), &display, Instant::now()), "no drag, nothing failed");
    }

    #[test]
    fn the_tick_of_the_thread_turns_a_drag_out_the_server_cannot_start_into_a_failure() {
        for refused in ["request_time", "start_source"] {
            let shared = Shared::new(0x600002, egui::Context::default());
            assert!(shared.begin_state(vec![PathBuf::from("/a")]));
            if refused == "start_source" {
                // The time the server was asked for arrived: owning the selection is next.
                let mut guard = shared.out.lock().expect("the lock");
                let drag = guard.as_mut().expect("the drag");
                drag.time = 5;
                drag.ready = true;
                drag.waiting = false;
            }
            let display = Lockless { out: &shared.out, pointer: None, calls: Default::default(), refuses: Some(refused) };
            assert!(!shared.out_failed(), "nothing failed yet");
            tick_out(&shared, &display, Instant::now());
            assert_eq!(display.calls.borrow().last(), Some(&refused));
            assert!(shared.out_failed(), "{refused}: the thread says so, and the frames stop trying to drag out");
        }
        // A look that does well leaves dragging out on for the window.
        let shared = Shared::new(0x600002, egui::Context::default());
        assert!(shared.begin_state(vec![PathBuf::from("/a")]));
        let display = Lockless { out: &shared.out, pointer: None, calls: Default::default(), refuses: None };
        tick_out(&shared, &display, Instant::now());
        assert_eq!(*display.calls.borrow(), ["request_time"], "the drag was started");
        assert!(!shared.out_failed(), "it started: nothing failed");
        // And no drag at all is no failure either.
        let idle = Shared::new(0x600002, egui::Context::default());
        let display = Lockless { out: &idle.out, pointer: None, calls: Default::default(), refuses: None };
        tick_out(&idle, &display, Instant::now());
        assert!(display.calls.borrow().is_empty());
        assert!(!idle.out_failed());
    }

    /// A receiver whose thread has no connection: `carry_out` can get as far
    /// as asking to begin.
    fn unconnected(shared: Arc<Shared>) -> Receiver {
        let worker = Worker { shared, stop: Arc::new(AtomicBool::new(false)), thread: None, seen: None };
        Receiver { state: Setup::Running(worker), escape: false }
    }

    /// One frame in which Lumen carries a drag held with Alt (so it is leaving),
    /// with `carry_out` called in it: whether `carry_out` handed the drag off, and
    /// whether it asked the frame to come again (an unconnected thread is waited for).
    fn frame_that_carries_out(receiver: &mut Receiver) -> (bool, bool) {
        let ctx = egui::Context::default();
        let alt = egui::RawInput {
            events: vec![egui::Event::ModifiersChanged(egui::Modifiers { alt: true, ..egui::Modifiers::NONE })],
            screen_rect: Some(crate::ui::testing::SCREEN),
            ..egui::RawInput::default()
        };
        ctx.run_ui(alt, |_| ()).drop_without_applying_deltas();
        egui::DragAndDrop::set_payload(&ctx, Drag { paths: vec![PathBuf::from("/tmp/a")] });
        let mut carried = false;
        let input = egui::RawInput { screen_rect: Some(crate::ui::testing::SCREEN), ..egui::RawInput::default() };
        ctx.run_ui(input.clone(), |_| carried = receiver.carry_out(&ctx)).drop_without_applying_deltas();
        // The causes of the pass that ran are read on the next one.
        ctx.run_ui(input, |_| ()).drop_without_applying_deltas();
        let again = ctx.repaint_causes().iter().any(|cause| cause.file.ends_with("x11_dnd.rs"));
        (carried, again)
    }

    #[test]
    fn once_the_thread_reports_a_drag_out_failed_the_frames_do_not_begin_another() {
        let shared = Arc::new(Shared::new(0x600002, egui::Context::default()));
        let mut receiver = unconnected(shared.clone());
        let (carried, again) = frame_that_carries_out(&mut receiver);
        assert!(!carried);
        assert!(again, "not connected yet: the frame looks again soon");
        shared.fail_out();
        assert!(shared.out_failed());
        let (carried, again) = frame_that_carries_out(&mut receiver);
        assert!(!carried, "dragging out is off for this window");
        assert!(!again, "and no frame waits to try it again");
    }

    /// Whether `fd` has something to read right now.
    fn readable(fd: RawFd) -> bool {
        let mut ready = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
        // SAFETY: one valid pollfd, and a count of one.
        unsafe { libc::poll(&mut ready, 1, 0) };
        ready.revents & libc::POLLIN != 0
    }

    #[test]
    fn a_drag_out_that_begins_wakes_the_thread_instead_of_waiting_for_its_tick() {
        let shared = Shared::new(0x600002, egui::Context::default());
        assert!(!readable(shared.wake.fd()), "nobody woke it yet");
        assert!(shared.begin_state(vec![PathBuf::from("/a")]));
        assert!(readable(shared.wake.fd()), "the thread's wait ends at once");
        // A drag out the thread refuses (it ended) wakes nobody.
        let ended = Shared::new(0x600002, egui::Context::default());
        ended.close();
        assert!(!ended.begin_state(vec![PathBuf::from("/a")]));
        assert!(!readable(ended.wake.fd()));
    }

    #[test]
    fn the_wait_of_the_thread_returns_at_once_for_a_wake_and_after_the_tick_for_none() {
        let (conn, wake) = (Wake::new(), Wake::new());
        let started = Instant::now();
        assert!(!wait(conn.fd(), wake.fd(), Duration::from_millis(60)), "nothing came: the tick ended it");
        assert!(started.elapsed() >= Duration::from_millis(50), "the whole tick was waited: {:?}", started.elapsed());
        wake.notify();
        let started = Instant::now();
        assert!(wait(conn.fd(), wake.fd(), Duration::from_secs(5)), "the wake ended it");
        assert!(started.elapsed() < Duration::from_secs(2), "at once, not at the tick: {:?}", started.elapsed());
        // The wake stays until the thread takes it: one that came while it worked is not lost.
        assert!(wait(conn.fd(), wake.fd(), Duration::from_secs(5)));
        wake.drain();
        assert!(!wait(conn.fd(), wake.fd(), Duration::from_millis(20)), "taken: the wait blocks again");
        // The connection ends the wait too, with no wake.
        conn.notify();
        let started = Instant::now();
        assert!(!wait(conn.fd(), wake.fd(), Duration::from_secs(5)));
        assert!(started.elapsed() < Duration::from_secs(2), "an event of the display ends it at once: {:?}", started.elapsed());
    }

    #[test]
    fn a_closed_wake_has_no_fd_and_notifying_it_is_harmless() {
        let wake = Wake::new();
        assert!(wake.fd() >= 0);
        wake.close();
        assert_eq!(wake.fd(), -1, "poll skips a negative fd");
        wake.notify();
        wake.drain();
        assert!(!wait(-1, wake.fd(), Duration::from_millis(10)), "nothing to wait on but the tick");
    }

    #[test]
    fn a_thread_that_ends_closes_its_wake() {
        let shared = Shared::new(0x600002, egui::Context::default());
        assert!(shared.wake.fd() >= 0);
        drop(End(&shared));
        assert_eq!(shared.wake.fd(), -1);
    }

    #[test]
    fn a_drag_out_asks_for_its_time_then_owns_the_selection_once_each() {
        let now = Instant::now();
        let mut drag = DragOut::new(vec![PathBuf::from("/a")]);
        assert_eq!(drag.next(now), Next::AskTime);
        assert_eq!(drag.next(now), Next::Nothing, "asked: the answer is on its way");
        drag.time = 7;
        drag.ready = true;
        drag.waiting = false;
        assert_eq!(drag.next(now), Next::Own(7));
        assert_eq!(drag.next(now), Next::Follow, "owned: the pointer is followed");
        drag.released = true;
        assert_eq!(drag.next(now), Next::Nothing, "let go: only a status or the deadline moves it");
        assert_eq!(drag.next(now + OUT_TIMEOUT + Duration::from_secs(1)), Next::Nothing, "the deadline counts from the release");
    }

    #[test]
    fn escape_from_a_frame_ends_the_drag_at_the_next_tick_without_a_frame_touching_the_wire() {
        let shared = Shared::new(0x600002, egui::Context::default());
        assert!(shared.begin_state(vec![PathBuf::from("/a")]));
        {
            let mut out = shared.out.lock().expect("the lock");
            let drag = out.as_mut().expect("the drag");
            drag.ready = true;
            drag.owned = true;
            drag.aimed(Some((target(2), spot((1, 2), Mode::Copy))));
        }
        shared.cancel_out();
        assert!(shared.out_running(), "a frame only says so: the thread ends it");
        let display = Lockless { out: &shared.out, pointer: None, calls: Default::default(), refuses: None };
        source_tick(&shared.out, &display, Instant::now());
        assert_eq!(*display.calls.borrow(), ["apply_steps", "give_up_selection"], "the leave and the end go out, then the selection is given up");
        assert!(!shared.out_running());
    }

    #[test]
    fn the_thread_ending_leaves_the_target_of_a_drag_out_and_gives_up_the_selection() {
        let shared = Shared::new(0x600002, egui::Context::default());
        assert!(shared.begin_state(vec![PathBuf::from("/a")]));
        {
            let mut out = shared.out.lock().expect("the lock");
            let drag = out.as_mut().expect("the drag");
            drag.ready = true;
            drag.owned = true;
            drag.aimed(Some((target(2), spot((1, 2), Mode::Copy))));
        }
        let settled = shared.end_out().expect("a drag out was going");
        assert_eq!(settled.steps, vec![Step::Leave(2), Step::End], "the target is told the drag is gone");
        assert!(!shared.out_running(), "cleared with the steps, before they are sent");
        let display = Lockless { out: &shared.out, pointer: None, calls: Default::default(), refuses: None };
        send(&display, settled);
        assert_eq!(*display.calls.borrow(), ["apply_steps", "give_up_selection"], "the leave goes while the source window exists, then the selection is given up");
        assert!(shared.end_out().is_none(), "nothing left to end");
    }

    #[test]
    fn the_thread_ending_does_not_leave_a_target_that_has_the_drop_or_one_there_never_was() {
        let shared = Shared::new(0x600002, egui::Context::default());
        let mut dropped = out(&["/a"]);
        dropped.aimed(Some((target(2), spot((1, 2), Mode::Copy))));
        dropped.statused(true);
        dropped.release();
        assert!(dropped.dropped, "the drop went");
        *shared.out.lock().expect("the lock") = Some(dropped);
        assert_eq!(shared.end_out().expect("a drag out").steps, vec![Step::End], "a drop that was sent is not left again");
        *shared.out.lock().expect("the lock") = Some(out(&["/a"]));
        assert_eq!(shared.end_out().expect("a drag out").steps, vec![Step::End], "no target: nothing to leave");
        // Not owned yet: only a selection that was taken is given up.
        let mut unowned = DragOut::new(vec![PathBuf::from("/a")]);
        unowned.aimed(Some((target(2), spot((1, 2), Mode::Copy))));
        *shared.out.lock().expect("the lock") = Some(unowned);
        let display = Lockless { out: &shared.out, pointer: None, calls: Default::default(), refuses: None };
        send(&display, shared.end_out().expect("a drag out"));
        assert_eq!(*display.calls.borrow(), ["apply_steps"]);
    }

    #[test]
    fn the_end_of_the_thread_clears_the_drag_out_whatever_it_could_send() {
        let shared = Shared::new(0x600002, egui::Context::default());
        assert!(shared.begin_state(vec![PathBuf::from("/a")]));
        drop(End(&shared));
        assert!(!shared.out_running(), "no wire to send the leave with, but nobody follows the drag any more");
    }

    #[test]
    fn a_selection_never_owned_is_not_given_up() {
        let out = Mutex::new(Some(DragOut::new(vec![PathBuf::from("/a")])));
        out.lock().expect("the lock").as_mut().expect("the drag").cancelled = true;
        let display = Lockless { out: &out, pointer: None, calls: Default::default(), refuses: None };
        source_tick(&out, &display, Instant::now());
        assert_eq!(*display.calls.borrow(), ["apply_steps"], "setting the owner to none would take another app's selection");
        assert!(out.lock().expect("the lock").is_none());
    }

    #[test]
    fn a_status_or_a_finish_settles_the_drag_with_the_lock_let_go_before_the_wire() {
        let mut slot = Some(out(&["/a"]));
        let settled = settle(&mut slot, vec![Step::Drop(2)]).expect("a drag");
        assert!(!settled.end && slot.is_some(), "a drop is not the end: the target still has to finish");
        assert_eq!((settled.time, settled.owned), (0, true));
        let settled = settle(&mut slot, vec![Step::Leave(2), Step::End]).expect("a drag");
        assert!(settled.end && settled.owned);
        assert!(slot.is_none(), "cleared with the steps, before they are sent");
        assert!(settle(&mut slot, vec![Step::End]).is_none(), "nothing to settle once it is gone");
    }

    #[test]
    fn a_request_after_the_drag_out_was_cleared_is_refused_not_ignored() {
        const XDND: u32 = 10;
        assert!(matches!(reply_to(XDND, XDND, None), Reply::Refuse), "no drag out any more: the requestor is told no");
        let mut drag = out(&["/a"]);
        assert!(matches!(reply_to(XDND, XDND, Some(&drag)), Reply::Serve { .. }), "while it goes it is served");
        drag.owned = false;
        assert!(matches!(reply_to(XDND, XDND, Some(&drag)), Reply::Refuse), "not owned yet: nothing to serve");
        assert!(matches!(reply_to(XDND + 1, XDND, None), Reply::Refuse), "another selection is not ours either: told no, not left waiting");
    }

    #[test]
    fn requests_are_served_by_a_bounded_number_of_threads() {
        let serving = Arc::new(AtomicUsize::new(0));
        let slots: Vec<Slot> = (0..MAX_SERVING).map(|_| Slot::take(&serving, MAX_SERVING).expect("a free place")).collect();
        assert_eq!(serving.load(Ordering::Acquire), MAX_SERVING);
        assert!(Slot::take(&serving, MAX_SERVING).is_none(), "past the limit the request is refused, not given a thread of its own");
        assert_eq!(serving.load(Ordering::Acquire), MAX_SERVING, "a refused request holds no place");
        drop(slots);
        assert_eq!(serving.load(Ordering::Acquire), 0, "every place is given back when its thread is done");
        assert!(Slot::take(&serving, MAX_SERVING).is_some());
    }

    /// A released drop of a source, waiting for the frame that decides it.
    fn released(shared: &Shared) -> u64 {
        let mut drags = shared.drags.lock().expect("the lock");
        drags.enter(Instant::now(), 0x600002, &enter(0x400001), true, None);
        let hover = drags.hover.as_mut().expect("the drag entered");
        hover.list = read(&["/a"]);
        hover.accepted = true;
        let (id, source) = (hover.id, hover.source);
        drags.dropped(source);
        id
    }

    #[test]
    fn the_thread_ending_answers_the_drop_it_owed_and_the_frames_after_it_answer_nothing() {
        let shared = Shared::new(0x600002, egui::Context::default());
        let id = released(&shared);
        assert_eq!(
            shared.close(),
            vec![Out::Finished { window: 0x600002, source: 0x400001, version: 5, action: None }, Out::Watch { window: 0x400001, on: false }, Out::Repaint],
            "a source whose drop was let go is told it was not taken, or it waits for its XdndFinished"
        );
        assert!(!shared.alive.load(Ordering::Acquire));
        assert!(shared.drags.lock().expect("the lock").hover().is_none(), "nothing is left for a frame to answer");
        shared.answer_drag(id, Some(Mode::Move), true);
        assert!(shared.take_answers().is_empty(), "a frame that comes after the end answers nothing: no second Finished");
        assert!(!readable(shared.wake.fd()), "and wakes nobody");
    }

    #[test]
    fn a_frame_queues_its_answer_for_the_thread_and_wakes_it_without_touching_the_wire() {
        let shared = Shared::new(0x600002, egui::Context::default());
        let id = released(&shared);
        assert!(!readable(shared.wake.fd()));
        shared.answer_drag(id, Some(Mode::Move), true);
        let answers = shared.take_answers();
        assert!(answers.contains(&Out::Finished { window: 0x600002, source: 0x400001, version: 5, action: Some(Mode::Copy) }), "{answers:?}");
        assert!(shared.take_answers().is_empty(), "taken once");
        assert!(readable(shared.wake.fd()), "the status must not wait for the tick");
    }

    #[test]
    fn the_answer_of_the_receiver_is_queued_and_not_sent_by_the_frame() {
        let shared = Arc::new(Shared::new(0x600002, egui::Context::default()));
        let id = released(&shared);
        let mut receiver = unconnected(shared.clone());
        let Setup::Running(worker) = &mut receiver.state else { unreachable!() };
        worker.seen = Some(id);
        receiver.answer(Some(Mode::Copy), true);
        assert!(!shared.take_answers().is_empty(), "the frame only decided: the thread sends it");
    }

    #[test]
    fn what_the_frames_queued_goes_out_before_what_the_end_owed() {
        let shared = Shared::new(0x600002, egui::Context::default());
        released(&shared);
        // A status for the drag in flight, queued and not yet sent.
        shared.answers.lock().expect("the lock").push(Out::Status { window: 0x600002, source: 0x400001, action: Some(Mode::Copy) });
        let owed = shared.close();
        assert_eq!(owed.first(), Some(&Out::Status { window: 0x600002, source: 0x400001, action: Some(Mode::Copy) }), "{owed:?}");
        assert!(owed.contains(&Out::Finished { window: 0x600002, source: 0x400001, version: 5, action: None }), "{owed:?}");
        assert!(shared.take_answers().is_empty());
    }

    #[test]
    fn a_frame_that_answered_before_the_end_leaves_nothing_owed() {
        let shared = Shared::new(0x600002, egui::Context::default());
        let id = released(&shared);
        shared.answer_drag(id, Some(Mode::Move), true);
        // The thread has not sent it yet when it ends: the end sends it, once.
        let owed = shared.close();
        let finished = Out::Finished { window: 0x600002, source: 0x400001, version: 5, action: Some(Mode::Copy) };
        assert_eq!(owed.iter().filter(|out| **out == finished).count(), 1, "answered once, finished once: {owed:?}");
        assert!(shared.take_answers().is_empty(), "the end took what was queued");
    }

    #[test]
    fn concurrent_frames_answering_while_the_thread_ends_send_exactly_one_finished() {
        for round in 0..300 {
            let shared = Arc::new(Shared::new(0x600002, egui::Context::default()));
            let id = released(&shared);
            let (done, answered) = std::sync::mpsc::channel();
            let frames: Vec<JoinHandle<()>> = (0..4)
                .map(|_| {
                    let (shared, done) = (shared.clone(), done.clone());
                    std::thread::spawn(move || {
                        // Both kinds of answer: the drop taken, and one nothing takes.
                        shared.answer_drag(id, Some(Mode::Move), true);
                        shared.answer_drag(id, None, false);
                        let _ = done.send(());
                    })
                })
                .collect();
            // The thread ends while the frames answer: what it owes goes out once.
            let mut out = shared.close();
            for _ in 0..frames.len() {
                answered.recv_timeout(Duration::from_secs(10)).expect("the frames answered while the thread ended: no deadlock");
            }
            for frame in frames {
                frame.join().expect("no frame panicked holding a lock");
            }
            out.extend(shared.take_answers());
            let finished = out.iter().filter(|out| matches!(out, Out::Finished { .. })).count();
            assert_eq!(finished, 1, "round {round}: the source is finished once, by the frame or by the end: {out:?}");
        }
    }

    /// A server that answers at once and sends nothing anywhere: the thread's
    /// side of a drag out with no display, counting what it was asked to send.
    struct Quiet(AtomicUsize);

    impl Server for Quiet {
        fn request_time(&self) -> bool {
            true
        }
        fn start_source(&self, _time: u32) -> bool {
            true
        }
        fn pointer(&self) -> Option<Pointer> {
            None
        }
        fn apply_steps(&self, _time: u32, _steps: &[Step]) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
        fn give_up_selection(&self, _time: u32) {}
    }

    #[test]
    fn frames_and_the_thread_never_deadlock_or_double_answer() {
        let shared = Arc::new(Shared::new(0x600002, egui::Context::default()));
        let id = released(&shared);
        let quiet = Quiet(AtomicUsize::new(0));
        let (done, worked) = std::sync::mpsc::channel();
        let frames: Vec<JoinHandle<()>> = (0..3)
            .map(|frame| {
                let (shared, done) = (shared.clone(), done.clone());
                std::thread::spawn(move || {
                    for step in 0..2000 {
                        match (step + frame) % 5 {
                            0 => shared.answer_drag(id, Some(Mode::Copy), true),
                            1 => shared.answer_drag(id, None, false),
                            2 => {
                                shared.begin_state(vec![PathBuf::from("/a")]);
                            }
                            3 => shared.cancel_out(),
                            _ => assert!(!shared.out_failed(), "the server answers: nothing failed"),
                        }
                    }
                    let _ = done.send(());
                })
            })
            .collect();
        // The thread's side of it, step by step, with no lock held across another.
        let mut out = Vec::new();
        for step in 0..2000 {
            match step % 6 {
                0 => out.extend(shared.take_answers()),
                1 | 5 => tick_out(&shared, &quiet, Instant::now()),
                2 => {
                    if let Some(settled) = shared.end_out() {
                        send(&quiet, settled);
                    }
                }
                3 => {
                    if let Ok(mut drags) = shared.drags.lock() {
                        out.extend(drags.forget());
                    }
                }
                _ => {
                    shared.wake.notify();
                    shared.wake.drain();
                }
            }
        }
        for _ in 0..frames.len() {
            worked.recv_timeout(Duration::from_secs(10)).expect("the frames and the thread never waited on each other");
        }
        for frame in frames {
            frame.join().expect("no frame panicked holding a lock");
        }
        // A drag out ended after the churn, so the steps of one are sent for certain.
        assert!(shared.begin_state(vec![PathBuf::from("/b")]), "the thread has not ended yet");
        if let Some(settled) = shared.end_out() {
            send(&quiet, settled);
        }
        assert!(quiet.0.load(Ordering::Relaxed) >= 1, "the steps of a drag out go to the server, with no lock held");
        out.extend(shared.close());
        let finished = out.iter().filter(|out| matches!(out, Out::Finished { .. })).count();
        assert_eq!(finished, 1, "the drop that was let go is finished once: {out:?}");
        assert!(shared.drags.lock().is_ok(), "no frame panicked with the lock held");
        assert!(shared.answers.lock().is_ok());
        assert!(shared.out.lock().is_ok());
    }

    #[test]
    fn a_drag_out_cannot_begin_on_a_thread_that_ended() {
        let shared = Shared::new(0x600002, egui::Context::default());
        shared.close();
        assert!(!shared.begin_state(vec![PathBuf::from("/a")]), "nobody would follow it");
        assert!(!shared.out_running());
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
