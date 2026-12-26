//! The system clipboard on Windows: carries the files of a `Board` to and from
//! it, as File Explorer does: the files (`CF_HDROP`) and whether they were
//! copied or cut (`Preferred DropEffect`). No text of the paths goes with
//! them: File Explorer offers none, and egui would paste it into a field.
//!
//! All on the UI thread, in `poll`. The data is handed to Windows at once (no
//! delayed rendering), so it stays after Lumen closes and no window procedure
//! is needed. What another app copies is seen by the clipboard's sequence
//! number on the next frame: any key, pointer move or focus change paints one,
//! and `poll` runs before the keys are read, so a Paste never misses it.
//!
//! Each such change is a selection with an id of its own. While the clipboard
//! is busy the frames hear `Reading` of it, so nothing older is pasted.
//!
//! A list is only read when that number changed. An app that renders it on
//! demand (File Explorer does) is asked for it then, and Windows makes the UI
//! thread wait for its answer: a hung one holds the frame until Windows gives
//! up on it. Reading on another thread would not free the clipboard meanwhile.
//!
//! Lumen never tells the app that cut the files that it moved them (no
//! `Performed DropEffect`, no `Paste Succeeded`): that app deletes nothing.

use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use eframe::egui;
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardOwner, GetClipboardSequenceNumber,
    IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::{CF_HDROP, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE};
use windows::Win32::UI::Shell::HDROP;
use windows::core::w;

use crate::clipboard::{Board, Clip, Content, Order, Whose};
use crate::fs::transfer::Mode;

/// How often a clipboard another process holds is tried, and how far apart.
const TRIES: u32 = 10;
const RETRY: Duration = Duration::from_millis(50);

/// The most another app's list may hold: a longer one pastes nothing.
const MAX_FILES: usize = 50_000;
const MAX_BYTES: usize = 8 << 20;

/// The bytes of a `DROPFILES` header: where the list starts, a point, two flags.
const HEADER: usize = 20;

/// The tries left on a busy clipboard, and when the next one is.
#[derive(Clone, Copy)]
struct Retry {
    left: u32,
    at: Instant,
}

impl Retry {
    fn new(now: Instant) -> Self {
        Self { left: TRIES, at: now }
    }

    /// How long until the next try; `None` when it is due.
    fn wait(&self, now: Instant) -> Option<Duration> {
        (self.at > now).then(|| self.at - now)
    }

    /// A try found it busy: how long until the next, `None` after the last.
    fn failed(&mut self, now: Instant) -> Option<Duration> {
        self.left = self.left.saturating_sub(1);
        self.at = now + RETRY;
        (self.left > 0).then_some(RETRY)
    }
}

/// A `CF_HDROP` block: the header (wide), each name and its NUL, one more NUL.
fn hdrop(names: &[Vec<u16>]) -> Vec<u8> {
    // Where the list starts, the drop point, `fNC`, `fWide`.
    let header = [HEADER as u32, 0, 0, 0, 1];
    let list = names.iter().flat_map(|name| name.iter().copied().chain([0])).chain([0]);
    header.into_iter().flat_map(u32::to_le_bytes).chain(list.flat_map(u16::to_le_bytes)).collect()
}

#[derive(Debug, PartialEq)]
enum Listed {
    Wide(Vec<Vec<u16>>),
    /// In the system's code page: `DragQueryFileW` converts it.
    Ansi,
}

/// The list of a `CF_HDROP` block; `None` when it is empty, cut short,
/// malformed or too long. Wide names are read here, not by `DragQueryFileW`,
/// which starts over for each name and reads past a block with no end.
fn listed(block: &[u8]) -> Option<Listed> {
    let field = |at: usize| Some(u32::from_le_bytes(block.get(at..at + 4)?.try_into().ok()?));
    let start = field(0)? as usize;
    let wide = field(16)? != 0;
    let list = block.get(start..).filter(|_| start >= HEADER)?;
    if !wide {
        let ends = list.first().is_some_and(|&b| b != 0) && list.windows(2).any(|two| two == [0, 0]);
        return ends.then_some(Listed::Ansi);
    }
    let (mut names, mut name) = (Vec::new(), Vec::new());
    for unit in list.as_chunks::<2>().0.iter().map(|&two| u16::from_le_bytes(two)) {
        if unit != 0 {
            name.push(unit);
        } else if name.is_empty() {
            return (!names.is_empty()).then_some(Listed::Wide(names));
        } else if names.len() == MAX_FILES {
            return None;
        } else {
            names.push(std::mem::take(&mut name));
        }
    }
    None
}

/// `path` as the apps that read the clipboard take it: backslashes only, and
/// without the `\\?\` prefix they refuse. `None` when the plain form would name something else,
/// as Windows drops the dots and spaces that end a name.
fn plain(path: &[u16]) -> Option<Vec<u16>> {
    let after = |prefix: &str| path.strip_prefix(prefix.encode_utf16().collect::<Vec<_>>().as_slice());
    let is = |unit: u16, c: char| unit == c as u16;
    let (name, verbatim) = if let Some(share) = after(r"\\?\UNC\") {
        (r"\\".encode_utf16().chain(share.iter().copied()).collect(), true)
    } else if let Some(rest) = after(r"\\?\") {
        // A drive's path only: a volume by its id has no plain form.
        if !(rest.len() >= 3 && is(rest[1], ':') && is(rest[2], '\\')) {
            return None;
        }
        (rest.to_vec(), true)
    } else {
        (path.to_vec(), false)
    };
    let trimmed = name.split(|&unit| is(unit, '\\') || is(unit, '/')).any(|part| {
        let dots = matches!(part, [a] if is(*a, '.')) || matches!(part, [a, b] if is(*a, '.') && is(*b, '.'));
        part.last().is_some_and(|&last| is(last, '.') || is(last, ' ')) && (verbatim || !dots)
    });
    let slashed = |unit| if is(unit, '/') { u16::from(b'\\') } else { unit };
    (!trimmed && !name.contains(&0)).then(|| name.into_iter().map(slashed).collect())
}

/// The `Preferred DropEffect` File Explorer puts up for `mode`.
fn effect_for(mode: Mode) -> u32 {
    match mode {
        Mode::Copy => DROPEFFECT_COPY.0 | DROPEFFECT_LINK.0,
        Mode::Move => DROPEFFECT_MOVE.0,
    }
}

/// A cut only when the effect says move and not copy; with none, a copy.
fn mode_of(effect: Option<u32>) -> Mode {
    match effect {
        Some(effect) if effect & DROPEFFECT_MOVE.0 != 0 && effect & DROPEFFECT_COPY.0 == 0 => Mode::Move,
        _ => Mode::Copy,
    }
}

/// Whether a changed number still holds what Lumen put up: Windows may count
/// on after a write. Owning it (`ours`) is not enough, as a shell menu item is
/// run for Lumen's window and may write as it.
fn is_own(ours: bool, there: Option<&Clip>, held: Option<&Clip>) -> bool {
    ours && there.is_some() && there == held
}

/// Whether `about` is still on the clipboard: it is what the frames know
/// (`held`), and the number is the same, or else what is there still is it
/// (Windows counts on). Lumen's own also has to be Lumen's window's (`ours`).
fn still_up(about: Whose, held: Option<&(Whose, Clip)>, unchanged: bool, ours: bool, there: impl FnOnce() -> Option<Clip>) -> bool {
    held.is_some_and(|(whose, clip)| {
        *whose == about && (unchanged || ((about != Whose::Lumen || ours) && there().as_ref() == Some(clip)))
    })
}

/// What the frames are told of a change the clipboard is too busy to show:
/// `Reading` at the first try, `Nothing` once the tries ran out. None of a
/// change Lumen's own window made (Windows counting on, mostly), which is Lumen's
/// files still.
fn while_busy(first: bool, over: bool, ours: bool) -> Option<Content> {
    match (ours, first, over) {
        (false, true, _) => Some(Content::Reading),
        (false, _, true) => Some(Content::Nothing),
        _ => None,
    }
}

#[derive(Default)]
pub struct Backend {
    up: Option<Up>,
}

impl Backend {
    /// Every frame, before the keys are read. Connects to `board` on the first
    /// frame whose window is a Windows one; does nothing on any other.
    pub fn poll(&mut self, frame: &eframe::Frame, ctx: &egui::Context, board: &Board) {
        if self.up.is_none() {
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            let Ok(handle) = frame.window_handle() else { return };
            let RawWindowHandle::Win32(win32) = handle.as_raw() else { return };
            // Orders are published after this poll: they need another frame.
            let woken = ctx.clone();
            board.connect(move || woken.request_repaint());
            self.up = Some(Up::new(board.clone(), win32.hwnd.get()));
        }
        if let Some(up) = &mut self.up {
            up.poll(ctx, Instant::now());
        }
    }

    /// Before the window goes.
    pub fn stop(&mut self) {
        let Some(mut up) = self.up.take() else { return };
        // No frame is left to try again from: waiting here is all there is.
        let waiting = up.order.take().map(|waiting| waiting.order);
        let order = match up.board.take_order() {
            Some(order) => Some(order.after(waiting.as_ref())),
            None => waiting,
        };
        if let Some(order) = order {
            for _ in 0..TRIES {
                if up.carry_out(&order) {
                    break;
                }
                std::thread::sleep(RETRY);
            }
        }
        up.board.disconnect();
    }
}

/// An order not carried out yet: the clipboard was busy.
struct Waiting {
    order: Order,
    /// The clipboard's sequence number when the order was taken.
    since: u32,
    retry: Retry,
}

/// A change not read yet, the clipboard being busy.
#[derive(Clone, Copy)]
struct Look {
    /// The clipboard's sequence number then.
    of: u32,
    /// The id of that selection.
    id: u64,
    retry: Retry,
}

/// A connected backend.
struct Up {
    board: Board,
    /// Lumen's window: the clipboard's owner once Lumen wrote to it.
    window: isize,
    /// The sequence number of what the frames know; `None` before the first look.
    seen: Option<u32>,
    /// The files that number holds, if any, and whose they are.
    held: Option<(Whose, Clip)>,
    order: Option<Waiting>,
    look: Option<Look>,
    /// The id of the last change looked at.
    id: u64,
}

impl Up {
    fn new(board: Board, window: isize) -> Self {
        Self { board, window, seen: None, held: None, order: None, look: None, id: 0 }
    }

    fn poll(&mut self, ctx: &egui::Context, now: Instant) {
        if let Some(order) = self.board.take_order() {
            let order = order.after(self.order.as_ref().map(|waiting| &waiting.order));
            if order.needs().is_none() {
                self.look = None;
            }
            self.order = Some(Waiting { order, since: sequence(), retry: Retry::new(now) });
        }
        if let Some(mut waiting) = self.order.take() {
            let wait = match waiting.retry.wait(now) {
                Some(wait) => Some(wait),
                None if self.carry_out(&waiting.order) => None,
                None => waiting.retry.failed(now).or_else(|| {
                    eprintln!("[lumen] the system clipboard stayed busy: it does not have what Lumen did");
                    // What was there is older than a `Put`: not news. A later
                    // change is.
                    if waiting.order.needs().is_none() {
                        self.seen = Some(waiting.since);
                        self.held = None;
                    }
                    None
                }),
            };
            if let Some(wait) = wait {
                // Only a `Put` is newer than whatever is there: around the
                // others a newer copy is still looked for.
                let put = waiting.order.needs().is_none();
                self.order = Some(waiting);
                ctx.request_repaint_after(wait);
                if put {
                    return;
                }
            }
        }
        self.look(ctx, now);
    }

    /// Writes `order` to the clipboard. `false`: it is busy, nothing was done.
    fn carry_out(&mut self, order: &Order) -> bool {
        let Some(open) = Open::new(self.window) else { return false };
        if let Some(about) = order.needs() {
            let unchanged = self.seen == Some(sequence());
            if !still_up(about, self.held.as_ref(), unchanged, owner_is(self.window), || open.files()) {
                return true;
            }
        }
        match order {
            Order::Put(clip) | Order::Rest(clip) => self.held = open.put(clip).map(|up| (Whose::Lumen, up)),
            Order::Clear(_) => {
                open.empty();
                self.held = None;
            }
        }
        // Read while still open: no other app's change can be taken for this one.
        self.seen = Some(sequence());
        true
    }

    /// Tells the frames what another app put up since the last look.
    fn look(&mut self, ctx: &egui::Context, now: Instant) {
        let changed = sequence();
        if self.seen == Some(changed) {
            self.look = None;
            return;
        }
        let mut look = match self.look {
            Some(look) if look.of == changed => look,
            _ => {
                self.id += 1;
                Look { of: changed, id: self.id, retry: Retry::new(now) }
            }
        };
        // The tries ran out: looked at again when a frame comes, none asked for.
        let over = look.retry.left == 0;
        if !over && let Some(wait) = look.retry.wait(now) {
            ctx.request_repaint_after(wait);
            return;
        }
        let Some(open) = Open::new(self.window) else {
            if over {
                return;
            }
            let first = look.retry.left == TRIES;
            let wait = look.retry.failed(now);
            self.look = Some(look);
            if let Some(content) = while_busy(first, wait.is_none(), owner_is(self.window)) {
                // Not read: the frames are to hold nothing of before it.
                self.held = None;
                self.board.post(look.id, content);
                ctx.request_repaint();
            }
            if let Some(wait) = wait {
                ctx.request_repaint_after(wait);
            }
            return;
        };
        // Changed before it was opened: another selection. Open, no app changes it.
        if sequence() != look.of {
            self.id += 1;
            look.id = self.id;
        }
        let files = open.files();
        // After the read: rendering on demand may count as a change.
        let read = sequence();
        drop(open);
        let own = self.held.as_ref().filter(|(whose, _)| *whose == Whose::Lumen).map(|(_, clip)| clip);
        if is_own(owner_is(self.window), files.as_ref(), own) {
            self.seen = Some(read);
            self.look = None;
            return;
        }
        let held = files.clone().map(|clip| (Whose::Other(look.id), clip));
        // Refused while a `Put` waits: then it stays unseen and is read again.
        if self.board.post(look.id, files.map_or(Content::Nothing, Content::Files)) {
            self.seen = Some(read);
            self.held = held;
            self.look = None;
        }
        ctx.request_repaint();
    }
}

fn sequence() -> u32 {
    // SAFETY: a plain query.
    unsafe { GetClipboardSequenceNumber() }
}

fn owner_is(window: isize) -> bool {
    // SAFETY: a plain query.
    unsafe { GetClipboardOwner() }.is_ok_and(|owner| owner.0 as isize == window)
}

fn preferred_effect() -> u32 {
    // SAFETY: a constant name.
    unsafe { RegisterClipboardFormatW(w!("Preferred DropEffect")) }
}

/// The clipboard while this thread has it open; closed when dropped.
struct Open;

impl Open {
    /// `None` while another window has it.
    fn new(window: isize) -> Option<Self> {
        // SAFETY: a live window of this thread; `Drop` closes what opened.
        unsafe { OpenClipboard(Some(HWND(window as *mut core::ffi::c_void))) }.ok().map(|()| Open)
    }

    fn empty(&self) -> bool {
        // SAFETY: open, by this thread.
        unsafe { EmptyClipboard() }.is_ok()
    }

    fn set(&self, format: u32, bytes: &[u8]) -> bool {
        let Some(block) = crate::windows_drop::global_block(bytes) else { return false };
        // SAFETY: open and emptied by this thread. The block is the clipboard's
        // once it takes it, and still ours to free if it does not.
        unsafe {
            if format == 0 || SetClipboardData(format, Some(HANDLE(block.0))).is_err() {
                let _ = GlobalFree(Some(block));
                return false;
            }
        }
        true
    }

    /// Replaces the clipboard with `clip`, and gives it as it reads back (the
    /// `plain` paths). `None` when its files are not up: the clipboard is then
    /// left empty rather than with an older list.
    fn put(&self, clip: &Clip) -> Option<Clip> {
        if !self.empty() {
            return None;
        }
        let names: Option<Vec<_>> =
            clip.paths.iter().map(|path| plain(&path.as_os_str().encode_wide().collect::<Vec<_>>())).collect();
        let Some(names) = names.filter(|names| !names.is_empty()) else {
            eprintln!("[lumen] other apps cannot take these paths: they are not on the system clipboard");
            return None;
        };
        // The effect first: a cut must never be up without it, read as a copy.
        let up = self.set(preferred_effect(), &effect_for(clip.mode).to_le_bytes())
            && self.set(u32::from(CF_HDROP.0), &hdrop(&names));
        if !up {
            // The effect may be up alone.
            self.empty();
        }
        up.then(|| Clip { paths: names.iter().map(|name| std::ffi::OsString::from_wide(name).into()).collect(), mode: clip.mode })
    }

    /// A copy of the block of `format`, unless it is over `MAX_BYTES`.
    fn data(&self, format: u32) -> Option<Vec<u8>> {
        // SAFETY: open, so the block stays the clipboard's while it is copied,
        // within the size Windows gives for it; it is never freed here.
        unsafe {
            IsClipboardFormatAvailable(format).ok()?;
            let block = HGLOBAL(GetClipboardData(format).ok()?.0);
            let size = GlobalSize(block);
            if size == 0 || size > MAX_BYTES {
                return None;
            }
            let at = GlobalLock(block);
            if at.is_null() {
                return None;
            }
            let bytes = std::slice::from_raw_parts(at.cast::<u8>(), size).to_vec();
            let _ = GlobalUnlock(block);
            Some(bytes)
        }
    }

    /// The names of an ANSI file drop, already known to end within its block.
    fn ansi_names(&self) -> Option<Vec<Vec<u16>>> {
        // SAFETY: open, so the block is alive for the whole read.
        unsafe {
            let block = GetClipboardData(u32::from(CF_HDROP.0)).ok()?;
            let names: Vec<_> = crate::windows_drop::drop_names(HDROP(block.0)).take(MAX_FILES + 1).collect();
            (!names.is_empty() && names.len() <= MAX_FILES).then_some(names)
        }
    }

    /// The files on the clipboard; `None` when it has none or their list is
    /// not to be trusted.
    fn files(&self) -> Option<Clip> {
        let names = match listed(&self.data(u32::from(CF_HDROP.0))?)? {
            Listed::Wide(names) => names,
            Listed::Ansi => self.ansi_names()?,
        };
        let paths: Vec<PathBuf> = names.iter().map(|name| std::ffi::OsString::from_wide(name).into()).collect();
        if !paths.iter().all(|path| path.is_absolute()) {
            return None;
        }
        let effect = self
            .data(preferred_effect())
            .and_then(|bytes| Some(u32::from_le_bytes(bytes.get(..4)?.try_into().ok()?)));
        Some(Clip { paths, mode: mode_of(effect) })
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        // SAFETY: opened by this thread, closed once.
        let _ = unsafe { CloseClipboard() };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    fn clip(path: &str, mode: Mode) -> Clip {
        Clip { paths: vec![path.into()], mode }
    }

    #[test]
    fn a_file_drop_block_keeps_every_name_and_ends_with_two_nuls() {
        // An unpaired surrogate is a legal name on NTFS.
        let odd = vec![0x43, 0x3A, 0x5C, 0xD800, 0x41];
        let names = vec![wide(r"C:\a b\ñandú 🎉.txt"), odd, wide(r"\\server\share\x")];
        let block = hdrop(&names);
        assert_eq!(block[..4], 20u32.to_le_bytes(), "the list follows the header");
        assert_eq!(block[4..16], [0; 12], "no point, a client drop");
        assert_eq!(block[16..20], 1u32.to_le_bytes(), "wide");
        assert_eq!(block[block.len() - 4..], [0; 4]);
        assert_eq!(listed(&block), Some(Listed::Wide(names)));
        assert_eq!(hdrop(&[wide("A")]), [20u32, 0, 0, 0, 1].into_iter().flat_map(u32::to_le_bytes).chain([b'A', 0, 0, 0, 0, 0]).collect::<Vec<_>>());
    }

    #[test]
    fn a_list_that_is_empty_cut_short_malformed_or_too_long_is_refused() {
        let block = hdrop(&[wide(r"C:\a"), wide(r"C:\b")]);
        for cut in 0..block.len() {
            assert_eq!(listed(&block[..cut]), None, "cut at {cut}");
        }
        assert_eq!(listed(&hdrop(&[])), None, "no file");
        let mut before_the_header = block.clone();
        before_the_header[0] = 4;
        assert_eq!(listed(&before_the_header), None);
        let mut past_the_end = block.clone();
        past_the_end[..4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(listed(&past_the_end), None);
        assert!(listed(&hdrop(&vec![wide("a"); MAX_FILES])).is_some());
        assert_eq!(listed(&hdrop(&vec![wide("a"); MAX_FILES + 1])), None);
        let ansi = |list: &[u8]| {
            let header = [20u32, 0, 0, 0, 0].into_iter().flat_map(u32::to_le_bytes);
            listed(&header.chain(list.iter().copied()).collect::<Vec<_>>())
        };
        assert_eq!(ansi(b"C:\\a\0\0"), Some(Listed::Ansi));
        assert_eq!(ansi(b"C:\\a\0"), None);
        assert_eq!(ansi(b"\0\0"), None);
    }

    #[test]
    fn a_long_path_prefix_is_dropped_only_where_the_plain_path_names_the_same() {
        let of = |path: &str| plain(&wide(path));
        assert_eq!(of(r"C:\dir\a.txt"), Some(wide(r"C:\dir\a.txt")));
        assert_eq!(of(r"C:\"), Some(wide(r"C:\")));
        assert_eq!(of(r"C:\a\..\b\."), Some(wide(r"C:\a\..\b\.")));
        assert_eq!(of(r"C:/dir\a.txt"), Some(wide(r"C:\dir\a.txt")));
        assert_eq!(of(r"\\server\share\a"), Some(wide(r"\\server\share\a")));
        assert_eq!(of(r"\\?\C:\dir\a.txt"), Some(wide(r"C:\dir\a.txt")));
        assert_eq!(of(r"\\?\UNC\server\share\a"), Some(wide(r"\\server\share\a")));
        assert_eq!(of(r"\\?\Volume{0f1e}\a"), None);
        for other_name in [r"C:\dir\name.", r"C:\dir\name ", r"C:\dir.\a", r"\\?\C:\dir\name.", r"\\?\C:\dir\..", "C:\\a\0b"] {
            assert_eq!(of(other_name), None, "{other_name:?}");
        }
    }

    #[test]
    fn only_a_move_without_copy_is_a_cut() {
        assert_eq!(effect_for(Mode::Copy), DROPEFFECT_COPY.0 | DROPEFFECT_LINK.0);
        assert_eq!(effect_for(Mode::Move), DROPEFFECT_MOVE.0);
        assert_eq!(mode_of(Some(DROPEFFECT_MOVE.0)), Mode::Move);
        assert_eq!(mode_of(Some(DROPEFFECT_MOVE.0 | DROPEFFECT_LINK.0)), Mode::Move);
        for copy in [None, Some(0), Some(DROPEFFECT_COPY.0), Some(DROPEFFECT_LINK.0), Some(effect_for(Mode::Copy)), Some(DROPEFFECT_COPY.0 | DROPEFFECT_MOVE.0)] {
            assert_eq!(mode_of(copy), Mode::Copy, "{copy:?}");
        }
    }

    #[test]
    fn only_what_lumen_put_up_and_still_owns_is_not_news_once_counted_on() {
        let cut = clip(r"C:\a", Mode::Move);
        assert!(is_own(true, Some(&cut), Some(&cut)));
        assert!(!is_own(false, Some(&cut), Some(&cut)), "another app's same cut");
        assert!(!is_own(true, None, Some(&cut)), "text written as Lumen's window");
        assert!(!is_own(true, Some(&clip(r"C:\b", Mode::Move)), Some(&cut)));
        assert!(!is_own(true, None, None));
    }

    #[test]
    fn an_order_acts_only_on_what_the_frames_know_and_is_still_up() {
        let cut = clip(r"C:\a", Mode::Move);
        for about in [Whose::Lumen, Whose::Other(3)] {
            let held = (about, cut.clone());
            assert!(still_up(about, Some(&held), true, false, || panic!("unchanged: not read")));
            assert!(still_up(about, Some(&held), false, true, || Some(cut.clone())), "counted on, the same cut");
            assert!(!still_up(about, Some(&held), false, true, || Some(clip(r"C:\a", Mode::Copy))));
            assert!(!still_up(about, Some(&held), false, true, || None), "another app's text");
            assert!(!still_up(about, None, true, true, || None), "not up, or not read yet");
        }
        let own = (Whose::Lumen, cut.clone());
        assert!(!still_up(Whose::Lumen, Some(&own), false, false, || Some(cut.clone())), "the same cut, another app's");
        let theirs = (Whose::Other(4), cut.clone());
        assert!(!still_up(Whose::Other(3), Some(&theirs), true, false, || None), "a newer selection");
        assert!(!still_up(Whose::Lumen, Some(&theirs), true, false, || None));
        assert!(!still_up(Whose::Other(4), Some(&own), true, true, || None), "Lumen's own since");
    }

    #[test]
    fn a_busy_change_is_reading_then_nothing_unless_lumens_window_made_it() {
        assert_eq!(while_busy(true, false, false), Some(Content::Reading));
        assert_eq!(while_busy(false, false, false), None, "once");
        assert_eq!(while_busy(false, true, false), Some(Content::Nothing));
        for (first, over) in [(true, false), (false, false), (false, true)] {
            assert_eq!(while_busy(first, over, true), None);
        }
    }

    #[test]
    fn a_busy_clipboard_is_tried_a_few_times_apart() {
        let start = Instant::now();
        let mut retry = Retry::new(start);
        assert_eq!(retry.wait(start), None, "at once");
        for attempt in 1..TRIES {
            let now = start + RETRY * (attempt - 1);
            assert_eq!(retry.failed(now), Some(RETRY), "try {attempt}");
            assert_eq!(retry.wait(now), Some(RETRY), "not before its time");
            assert_eq!(retry.wait(now + RETRY), None);
        }
        assert_eq!(retry.failed(start), None, "the last");
    }

    // The rest use the real clipboard, one at a time: it is the whole session's.

    use std::sync::{Mutex, MutexGuard, PoisonError};
    use windows::Win32::System::Ole::CF_UNICODETEXT;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, HWND_MESSAGE, WINDOW_EX_STYLE, WINDOW_STYLE,
    };

    fn alone() -> MutexGuard<'static, ()> {
        static CLIPBOARD: Mutex<()> = Mutex::new(());
        CLIPBOARD.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A window of this thread with nothing on screen, to own the clipboard.
    struct Window(isize);

    impl Window {
        fn new() -> Self {
            // SAFETY: a message-only window of a system class, destroyed on drop.
            let hwnd = unsafe {
                CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    w!("STATIC"),
                    w!("lumen clipboard test"),
                    WINDOW_STYLE(0),
                    0,
                    0,
                    0,
                    0,
                    Some(HWND_MESSAGE),
                    None,
                    None,
                    None,
                )
            };
            Self(hwnd.expect("a window").0 as isize)
        }
    }

    impl Drop for Window {
        fn drop(&mut self) {
            // SAFETY: created by this thread, destroyed once.
            let _ = unsafe { DestroyWindow(HWND(self.0 as *mut core::ffi::c_void)) };
        }
    }

    fn open(window: &Window) -> Open {
        for _ in 0..200 {
            if let Some(open) = Open::new(window.0) {
                return open;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("the clipboard stayed busy");
    }

    /// Another process with the clipboard open: a thread of its own, until the
    /// answer is called. It takes no ownership, so no message is sent to it.
    fn hold() -> impl FnOnce() {
        let (taken, wait) = std::sync::mpsc::channel();
        let (release, released) = std::sync::mpsc::channel::<()>();
        let thread = std::thread::spawn(move || {
            let window = Window::new();
            let _open = open(&window);
            taken.send(()).expect("the test waits");
            let _ = released.recv();
        });
        wait.recv().expect("the clipboard is taken");
        move || {
            drop(release);
            thread.join().expect("the holder ends");
        }
    }

    /// What another app does when it copies.
    fn put_up(other: &Window, formats: &[(u32, Vec<u8>)]) {
        let open = open(other);
        assert!(open.empty());
        for (format, bytes) in formats {
            assert!(open.set(*format, bytes), "format {format}");
        }
    }

    fn files(names: &[&str], effect: Option<u32>) -> Vec<(u32, Vec<u8>)> {
        let names: Vec<_> = names.iter().map(|name| wide(name)).collect();
        let mut formats = vec![(u32::from(CF_HDROP.0), hdrop(&names))];
        formats.extend(effect.map(|effect| (preferred_effect(), effect.to_le_bytes().to_vec())));
        formats
    }

    fn available(format: u32) -> bool {
        // SAFETY: a plain query.
        unsafe { IsClipboardFormatAvailable(format) }.is_ok()
    }

    /// Frames until `done`: the runner's clipboard may be busy for a moment.
    fn until<T>(up: &mut Up, mut done: impl FnMut(&mut Up) -> Option<T>) -> T {
        let ctx = egui::Context::default();
        for _ in 0..200 {
            up.poll(&ctx, Instant::now());
            if let Some(out) = done(up) {
                return out;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("the clipboard stayed busy");
    }

    /// The next content that is not `Reading`.
    fn told(up: &mut Up) -> Content {
        until(up, |up| up.board.news().filter(|(_, news)| *news != Content::Reading)).1
    }

    /// A backend that has had its first look.
    fn connected(window: &Window) -> Up {
        let board = Board::default();
        board.connect(|| {});
        let mut up = Up::new(board, window.0);
        told(&mut up);
        up
    }

    fn publish(up: &mut Up, order: Order) {
        up.board.publish(order);
        until(up, |up| up.order.is_none().then_some(()));
        assert_eq!(up.board.news(), None, "Lumen's own doing is not news");
    }

    fn clear(up: &mut Up, about: Whose) {
        publish(up, Order::Clear(about));
    }

    #[test]
    fn what_lumen_puts_up_is_a_file_drop_with_its_effect_and_no_text() {
        let _alone = alone();
        let (mine, other) = (Window::new(), Window::new());
        let mut up = connected(&mine);
        let paths = [r"\\?\C:\lumen test\ñandú.txt", r"\\server\share\b"].map(PathBuf::from);
        for mode in [Mode::Copy, Mode::Move] {
            publish(&mut up, Order::Put(Clip { paths: paths.to_vec(), mode }));
            let open = open(&other);
            assert_eq!(open.data(preferred_effect()).expect("an effect")[..4], effect_for(mode).to_le_bytes());
            // As the shell reads it.
            // SAFETY: the clipboard is open while its block is read.
            let names: Vec<_> = unsafe {
                let block = GetClipboardData(u32::from(CF_HDROP.0)).expect("a file drop");
                crate::windows_drop::drop_names(HDROP(block.0)).collect()
            };
            assert_eq!(names, [wide(r"C:\lumen test\ñandú.txt"), wide(r"\\server\share\b")]);
            assert!(!available(u32::from(CF_UNICODETEXT.0)));
        }
    }

    #[test]
    fn another_apps_files_and_text_are_told_and_nothing_it_cut_them_in_is() {
        let _alone = alone();
        let (mine, other) = (Window::new(), Window::new());
        let mut up = connected(&mine);
        put_up(&other, &files(&[r"C:\a.txt", r"C:\dir"], Some(DROPEFFECT_MOVE.0)));
        let cut = Clip { paths: vec![r"C:\a.txt".into(), r"C:\dir".into()], mode: Mode::Move };
        assert_eq!(told(&mut up), Content::Files(cut));
        put_up(&other, &files(&[r"C:\a.txt"], None));
        assert_eq!(told(&mut up), Content::Files(clip(r"C:\a.txt", Mode::Copy)));
        put_up(&other, &files(&["relative.txt"], None));
        assert_eq!(told(&mut up), Content::Nothing);
        put_up(&other, &[(u32::from(CF_UNICODETEXT.0), vec![b'a', 0, 0, 0])]);
        assert_eq!(told(&mut up), Content::Nothing);
        // A shell menu item writes as the window it was run for: Lumen's.
        publish(&mut up, Order::Put(clip(r"C:\a", Mode::Move)));
        put_up(&mine, &[(u32::from(CF_UNICODETEXT.0), vec![b'a', 0, 0, 0])]);
        assert_eq!(told(&mut up), Content::Nothing);
    }

    #[test]
    fn a_clear_empties_the_files_it_knows_and_leaves_a_newer_copy() {
        let _alone = alone();
        let (mine, other) = (Window::new(), Window::new());
        let mut up = connected(&mine);
        publish(&mut up, Order::Put(clip(r"C:\a", Mode::Move)));
        clear(&mut up, Whose::Lumen);
        assert!(!available(u32::from(CF_HDROP.0)));
        // Another app's cut, pasted by Lumen: emptied, with no word back to it.
        put_up(&other, &files(&[r"C:\b"], Some(DROPEFFECT_MOVE.0)));
        told(&mut up);
        let theirs = Whose::Other(up.id);
        clear(&mut up, theirs);
        assert!(!available(u32::from(CF_HDROP.0)));
        // Copied elsewhere after Lumen's cut, not yet seen.
        publish(&mut up, Order::Put(clip(r"C:\a", Mode::Move)));
        put_up(&other, &files(&[r"C:\c"], None));
        up.board.publish(Order::Clear(Whose::Lumen));
        assert_eq!(told(&mut up), Content::Files(clip(r"C:\c", Mode::Copy)));
        assert!(available(u32::from(CF_HDROP.0)));
    }

    #[test]
    fn a_busy_clipboard_is_read_and_written_once_it_is_free() {
        let _alone = alone();
        let (mine, other) = (Window::new(), Window::new());
        let mut up = connected(&mine);
        let ctx = egui::Context::default();
        put_up(&other, &files(&[r"C:\a"], None));
        let start = Instant::now();
        let release = hold();
        up.poll(&ctx, start);
        assert!(matches!(up.board.news(), Some((_, Content::Reading))));
        up.poll(&ctx, start);
        assert_eq!(up.board.news(), None, "once, and not before the next try");
        release();
        assert_eq!(told(&mut up), Content::Files(clip(r"C:\a", Mode::Copy)));
        // Held past the last try: nothing.
        put_up(&other, &files(&[r"C:\b"], None));
        let release = hold();
        let start = Instant::now();
        for attempt in 0..TRIES {
            up.poll(&ctx, start + RETRY * attempt);
        }
        assert!(matches!(up.board.news(), Some((_, Content::Nothing))));
        // Not read for good: a later frame looks again.
        release();
        assert_eq!(told(&mut up), Content::Files(clip(r"C:\b", Mode::Copy)));
        let release = hold();
        // An order waits for it, and leaving carries it out.
        up.board.publish(Order::Put(clip(r"C:\mine", Mode::Copy)));
        up.poll(&ctx, start);
        assert!(up.order.is_some());
        release();
        let mut backend = Backend { up: Some(up) };
        backend.stop();
        let open = open(&other);
        assert_eq!(open.files(), Some(clip(r"C:\mine", Mode::Copy)));
    }
}
