//! Files dropped on Lumen from other apps on Windows (File Explorer, the
//! desktop, a browser's downloads). Lumen's own OLE drop target replaces the
//! one winit registers on the window, which gives no position and always
//! answers "copy": the folder under the pointer lights up with the label, as
//! for a drag from another app on Wayland (`ui::dnd::Outside`), and the drop
//! lands there.
//!
//! OLE calls the target on the window's thread between frames: the hover
//! records what it was told, asks for a frame and answers from the point and
//! the keys OLE passes it, against the targets the last painted frame drew
//! (`ui::dnd::folder_at`) and the drag's own paths, as a release does. So
//! entering and moving show what a drop there would do, a drop that arrives
//! before the next frame is still resolved, and that frame recomputes the same
//! folder and writes the drop `run_drop` runs.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use eframe::egui;
use windows::Win32::Foundation::{GlobalFree, HGLOBAL, HWND, POINT, POINTL};
use windows::Win32::System::Com::{DVASPECT_CONTENT, FORMATETC, IDataObject, STGMEDIUM, STGMEDIUM_0, TYMED_HGLOBAL};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::System::Ole::{
    CF_HDROP, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_MOVE, DROPEFFECT_NONE, IDropTarget, IDropTarget_Impl,
    RegisterDragDrop, ReleaseStgMedium, RevokeDragDrop,
};
use windows::Win32::System::SystemServices::{MK_CONTROL, MK_SHIFT, MODIFIERKEYS_FLAGS};
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
use windows::core::{Ref, implement};

use crate::drag::{Drag, Keys};
use crate::fs::transfer::Mode;
use crate::ui::dnd::Outside;

/// A drag from another app over the window, as OLE told it.
#[derive(Clone, Debug, Default, PartialEq)]
struct Track {
    /// The files it carries (`CF_HDROP`), read when it entered.
    paths: Vec<PathBuf>,
    /// Screen pixels.
    at: (i32, i32),
    /// Ctrl and Shift held in the drag, or what the source allows forcing them.
    keys: Keys,
    /// The effects the dragging app allows.
    allowed: DROPEFFECT,
    /// Let go over the window, on a target that took it.
    released: bool,
}

/// What the drop target and the frames share.
#[derive(Default)]
struct Shared {
    track: Option<Track>,
    /// Where the window's client area starts, in screen pixels, as the last
    /// frame measured it: a release between frames converts its point with it.
    origin: (i32, i32),
}

/// Lumen's drop target, once registered on the window.
#[derive(Default)]
pub struct Receiver {
    shared: Arc<Mutex<Shared>>,
    /// The window it is registered on (or tried once and failed).
    window: Option<isize>,
}

impl Receiver {
    /// At the top of each frame: registers the drop target on `window` the
    /// first time it is known, and gives the drag from another app over it.
    pub fn poll(&mut self, ctx: &egui::Context, window: Option<isize>) -> Option<Outside> {
        if self.window.is_none()
            && let Some(window) = window
        {
            self.window = Some(window);
            if let Err(err) = register(window, &self.shared, ctx) {
                eprintln!("[lumen] files dropped from other apps cannot be taken: {err}");
            }
        }
        let origin = self.window.map_or((0, 0), client_origin);
        let ppp = ctx.pixels_per_point();
        let mut shared = self.shared.lock().ok()?;
        // Where the client area is, for a release that arrives before the next
        // frame has measured it (`Drop`).
        shared.origin = origin;
        outside_of(shared.track.as_ref()?, origin, ppp)
    }

    /// After every target: a drag let go is over. Its frame has run `run_drop`,
    /// so the track goes; each OLE call resolved its own effect from the targets.
    pub fn answer(&mut self, _verdict: Option<Mode>) {
        let Ok(mut shared) = self.shared.lock() else { return };
        if shared.track.as_ref().is_some_and(|track| track.released) {
            shared.track = None;
        }
    }

    /// When the window closes: the drop target goes.
    pub fn stop(&mut self) {
        if let Some(window) = self.window.take() {
            // SAFETY: the window is still alive while the app exits.
            let _ = unsafe { RevokeDragDrop(HWND(window as *mut core::ffi::c_void)) };
        }
    }
}

/// Puts Lumen's drop target on `window` in place of winit's. On the window's
/// thread, where winit already set OLE up.
fn register(window: isize, shared: &Arc<Mutex<Shared>>, ctx: &egui::Context) -> Result<(), String> {
    let hwnd = HWND(window as *mut core::ffi::c_void);
    let target: IDropTarget = Target { shared: shared.clone(), ctx: ctx.clone() }.into();
    // SAFETY: Lumen's live window, on its own thread.
    unsafe {
        // winit's, if it put one; none is fine.
        let _ = RevokeDragDrop(hwnd);
        RegisterDragDrop(hwnd, &target).map_err(|e| e.to_string())
    }
}

/// The screen position of the window's client area.
fn client_origin(window: isize) -> (i32, i32) {
    use windows::Win32::Graphics::Gdi::ClientToScreen;
    let mut origin = POINT::default();
    // SAFETY: a plain query on Lumen's window.
    let _ = unsafe { ClientToScreen(HWND(window as *mut core::ffi::c_void), &mut origin) };
    (origin.x, origin.y)
}

/// What the frames see of `track`: the window's client area starts at the
/// screen pixel `origin`, `ppp` pixels to a point. `None` when it carries no file.
fn outside_of(track: &Track, origin: (i32, i32), ppp: f32) -> Option<Outside> {
    if track.paths.is_empty() {
        return None;
    }
    let at = point_at(track.at, origin, ppp);
    Some(Outside { drag: Drag { paths: track.paths.clone() }, at, keys: track.keys, released: track.released })
}

/// `at`, a screen pixel, in egui points: the window's client area starts at the
/// screen pixel `origin`, `ppp` pixels to a point.
fn point_at(at: (i32, i32), origin: (i32, i32), ppp: f32) -> egui::Pos2 {
    egui::pos2((at.0 - origin.0) as f32 / ppp, (at.1 - origin.1) as f32 / ppp)
}

/// The keys that act on a drag: Ctrl and Shift as held, but a copy when the
/// dragging app allows no move (a browser's download, a read-only place).
fn keys_of(state: MODIFIERKEYS_FLAGS, allowed: DROPEFFECT) -> Keys {
    if allowed.0 & DROPEFFECT_MOVE.0 == 0 {
        return Keys { ctrl: true, shift: false };
    }
    Keys { ctrl: state.0 & MK_CONTROL.0 != 0, shift: state.0 & MK_SHIFT.0 != 0 }
}

/// The cursor the dragging app shows for `verdict`: nothing it does not allow.
fn effect_of(verdict: Option<Mode>, allowed: DROPEFFECT) -> DROPEFFECT {
    let wanted = match verdict {
        Some(Mode::Copy) => DROPEFFECT_COPY,
        Some(Mode::Move) => DROPEFFECT_MOVE,
        None => return DROPEFFECT_NONE,
    };
    if allowed.0 & wanted.0 != 0 { wanted } else { DROPEFFECT_NONE }
}

/// What a release of `paths` at `at` with `keys` would do, from the targets the
/// last painted frame drew: the folder and the mode, or nothing that takes it
/// (no target, the trash, a folder that refuses it). From the drag's own paths,
/// never `ui::dnd::outside`: OLE calls the target between frames, and before the
/// first `Receiver::poll` of a drag there is no outside drag to read them from.
fn aimed(ctx: &egui::Context, at: egui::Pos2, keys: Keys, paths: &[PathBuf]) -> Option<(PathBuf, Mode)> {
    let folder = crate::ui::dnd::folder_at(ctx, at)?;
    let drag = Drag { paths: paths.to_vec() };
    // The rules `over` applies: what the no-key action refuses is refused for
    // good, as another app's keys are its own to choose.
    drag.mode_for(&folder, Keys::default())?;
    let mode = drag.mode_for(&folder, keys)?;
    Some((folder, mode))
}

/// The paths of `object`'s file drop (`CF_HDROP`), none if it has none.
fn file_drop(object: &IDataObject) -> Vec<PathBuf> {
    let format = FORMATETC {
        cfFormat: CF_HDROP.0,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    };
    // SAFETY: the medium is read while held and released once.
    unsafe {
        let Ok(mut medium) = object.GetData(&format) else { return Vec::new() };
        let paths = drop_names(HDROP(medium.u.hGlobal.0))
            .map(|name| PathBuf::from(String::from_utf16_lossy(&name)))
            .collect();
        ReleaseStgMedium(&mut medium);
        paths
    }
}

/// The names in a file drop.
///
/// # Safety
/// `drop` is a `CF_HDROP` block, alive while the iterator is.
pub(crate) unsafe fn drop_names(drop: HDROP) -> impl Iterator<Item = Vec<u16>> {
    // SAFETY: the caller's block; the name's buffer is as long as it asked for.
    let count = unsafe { DragQueryFileW(drop, u32::MAX, None) };
    (0..count).map(move |i| unsafe {
        let mut name = vec![0u16; DragQueryFileW(drop, i, None) as usize + 1];
        let len = DragQueryFileW(drop, i, Some(&mut name)) as usize;
        name.truncate(len);
        name
    })
}

/// A moveable global block holding `bytes`, to hand to the clipboard or a data
/// object; the caller frees it if that refuses it.
pub(crate) fn global_block(bytes: &[u8]) -> Option<HGLOBAL> {
    // SAFETY: a new block at least as long as `bytes`, filled while locked.
    unsafe {
        let handle = GlobalAlloc(GMEM_MOVEABLE, bytes.len()).ok()?;
        let at = GlobalLock(handle);
        if at.is_null() {
            let _ = GlobalFree(Some(handle));
            return None;
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), at.cast::<u8>(), bytes.len());
        let _ = GlobalUnlock(handle);
        Some(handle)
    }
}

/// Tells the dragging app it must not delete the files: Lumen moved them
/// itself (an optimized move). Without it, a source that reads a move
/// deletes the originals, which Lumen's move may still be copying.
/// Whether the dragging app took the word: without it, the drop must not move.
fn moved_here(object: &IDataObject) -> bool {
    use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
    use windows::core::w;
    let Some(handle) = global_block(&DROPEFFECT_NONE.0.to_le_bytes()) else { return false };
    // SAFETY: the block is handed to the dragging app's data object, which
    // releases it.
    unsafe {
        let format = FORMATETC {
            cfFormat: RegisterClipboardFormatW(w!("Performed DropEffect")) as u16,
            ptd: std::ptr::null_mut(),
            dwAspect: DVASPECT_CONTENT.0,
            lindex: -1,
            tymed: TYMED_HGLOBAL.0 as u32,
        };
        let medium = STGMEDIUM {
            tymed: TYMED_HGLOBAL.0 as u32,
            u: STGMEDIUM_0 { hGlobal: handle },
            pUnkForRelease: std::mem::ManuallyDrop::new(None),
        };
        // `fRelease`: the data object frees the medium once it read it. If it
        // refused it, the block is still ours to free.
        if format.cfFormat == 0 || object.SetData(&format, &medium, true).is_err() {
            let _ = GlobalFree(Some(handle));
            return false;
        }
        true
    }
}

#[implement(IDropTarget)]
struct Target {
    shared: Arc<Mutex<Shared>>,
    ctx: egui::Context,
}

impl Target {
    /// Gives up the drag: nothing took the release.
    fn end(&self) {
        if let Ok(mut shared) = self.shared.lock() {
            shared.track = None;
        }
        self.ctx.request_repaint();
    }

    /// Records the pointer and keys, asks for a frame when they changed, and
    /// gives the effect to show: what a release at that point with those keys
    /// would do, from the drag's own paths and the targets the last painted
    /// frame drew (`aimed`).
    fn resolve(&self, state: MODIFIERKEYS_FLAGS, pt: &POINTL) -> DROPEFFECT {
        let Ok(mut shared) = self.shared.lock() else { return DROPEFFECT_NONE };
        let origin = shared.origin;
        let Some(track) = shared.track.as_mut() else { return DROPEFFECT_NONE };
        let (at, keys) = ((pt.x, pt.y), keys_of(state, track.allowed));
        if track.at != at || track.keys != keys {
            track.at = at;
            track.keys = keys;
            self.ctx.request_repaint();
        }
        let ppp = self.ctx.pixels_per_point();
        effect_of(aimed(&self.ctx, point_at(at, origin, ppp), keys, &track.paths).map(|(_, mode)| mode), track.allowed)
    }
}

impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(&self, object: Ref<IDataObject>, state: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        // On entry the effect given is what the dragging app allows.
        // SAFETY: OLE passes a live effect for every call of the target; a
        // refused answer must never be a move.
        let allowed = unsafe { *effect };
        // SAFETY: as above. Nothing is taken until a frame says so.
        unsafe { *effect = DROPEFFECT_NONE };
        let paths = object.as_ref().map(file_drop).unwrap_or_default();
        if let Ok(mut shared) = self.shared.lock() {
            // A fresh drag: the last drag's targets are its own.
            shared.track = (!paths.is_empty()).then(|| Track {
                paths,
                at: (pt.x, pt.y),
                keys: keys_of(state, allowed),
                allowed,
                released: false,
            });
            drop(shared);
            self.ctx.request_repaint();
        }
        // What a release at the entry point with the keys held would do, the
        // same a `DragOver` answers: OLE reads a refusing enter as a refusal
        // of the whole drag, which would lose a drag let go before a move.
        // SAFETY: as above.
        unsafe { *effect = self.resolve(state, pt) };
        Ok(())
    }

    fn DragOver(&self, state: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        // SAFETY: OLE passes a live effect for every call of the target.
        unsafe { *effect = self.resolve(state, pt) };
        Ok(())
    }
    fn DragLeave(&self) -> windows::core::Result<()> {
        let Ok(mut shared) = self.shared.lock() else { return Ok(()) };
        // A leave after the drop is the drag ending, not the pointer going.
        if shared.track.as_ref().is_some_and(|track| track.released) {
            return Ok(());
        }
        shared.track = None;
        drop(shared);
        self.ctx.request_repaint();
        Ok(())
    }

    fn Drop(&self, object: Ref<IDataObject>, state: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        // SAFETY: OLE passes a live effect for every call of the target; a
        // refused answer must never be a move.
        unsafe { *effect = DROPEFFECT_NONE };
        // The point and the keys of the release, not those of the last frame: a
        // quick drop arrives before a frame painted what is under it.
        let at = (pt.x, pt.y);
        let (allowed, target) = {
            let Ok(mut shared) = self.shared.lock() else { return Ok(()) };
            let origin = shared.origin;
            let Some(track) = shared.track.as_mut() else { return Ok(()) };
            let keys = keys_of(state, track.allowed);
            track.at = at;
            track.keys = keys;
            let ppp = self.ctx.pixels_per_point();
            (track.allowed, aimed(&self.ctx, point_at(at, origin, ppp), keys, &track.paths))
        };
        // What the targets of the last painted frame make of the release: the
        // folder it lands on and the mode, or nothing that takes it.
        let Some((_, mode)) = target else {
            // Nothing there takes it (over the toolbar, the trash, a folder that
            // refuses it): nothing is dropped.
            self.end();
            return Ok(());
        };
        // A move never answers DROPEFFECT_MOVE: Lumen moves the files itself,
        // and the source would delete the originals. Only a source told so
        // (Performed DropEffect) gets a move.
        // Not under the lock: a call into another app's object may pump
        // messages, and OLE could call this target again meanwhile.
        let marked = mode == Mode::Move && object.as_ref().is_some_and(moved_here);
        if !marked && (allowed.0 & DROPEFFECT_COPY.0) == 0 {
            // Lumen copies what it is not told it moved, and the source keeps
            // its own: one that allows no copy would delete files Lumen never
            // moved.
            self.end();
            return Ok(());
        }
        {
            let Ok(mut shared) = self.shared.lock() else { return Ok(()) };
            let Some(track) = shared.track.as_mut() else { return Ok(()) };
            // Kept at the drop point and let go, so the next frame's `over`
            // recomputes this folder and writes the drop `run_drop` runs; its
            // `Receiver::answer` then ends the drag without overwriting it.
            track.at = at;
            track.released = true;
            if mode == Mode::Move && !marked {
                // Lumen copies: the source keeps its files.
                track.keys = Keys { ctrl: true, shift: false };
            }
        }
        self.ctx.request_repaint();
        // SAFETY: as above.
        unsafe { *effect = if marked { DROPEFFECT_NONE } else { DROPEFFECT_COPY } };
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fs::ops::tests::fresh_fixture;
    use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};

    const HELD: MODIFIERKEYS_FLAGS = MODIFIERKEYS_FLAGS(1); // MK_LBUTTON
    const ALL: DROPEFFECT = DROPEFFECT(DROPEFFECT_COPY.0 | DROPEFFECT_MOVE.0);
    /// Where the frames of the tests draw a folder row: it holds every point
    /// the drops of the tests use.
    const ROW: egui::Rect = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(400.0, 300.0));

    /// One frame of the window while the drag from `receiver` hangs there, with
    /// `folder`'s row at `ROW` (nothing, when `None`): the targets a release is
    /// resolved from are those that frame drew.
    fn painted(receiver: &mut Receiver, ctx: &egui::Context, folder: Option<&std::path::Path>) {
        crate::ui::dnd::set_outside(ctx, receiver.poll(ctx, None));
        crate::ui::testing::run(ctx, vec![], |ui| {
            if let Some(folder) = folder {
                crate::ui::dnd::over_dir(ui.ctx(), ui.clip_rect(), ROW, folder);
            }
        });
    }

    /// The same frame with `folder` as the folder on screen (the list's body).
    fn painted_body(receiver: &mut Receiver, ctx: &egui::Context, folder: &std::path::Path) {
        crate::ui::dnd::set_outside(ctx, receiver.poll(ctx, None));
        crate::ui::testing::run(ctx, vec![], |ui| crate::ui::dnd::background(ui, ROW, folder));
    }

    /// One frame of the window before any drag is over it (no `poll`, so no
    /// outside drag): what the first enter of one is resolved from.
    fn painted_before(ctx: &egui::Context, folder: Option<&std::path::Path>) {
        crate::ui::dnd::set_outside(ctx, None);
        crate::ui::testing::run(ctx, vec![], |ui| {
            if let Some(folder) = folder {
                crate::ui::dnd::over_dir(ui.ctx(), ui.clip_rect(), ROW, folder);
            }
        });
    }

    fn track(paths: Vec<PathBuf>, at: (i32, i32)) -> Track {
        Track { paths, at, keys: Keys::default(), allowed: ALL, released: false }
    }

    #[test]
    fn the_position_is_in_points_from_the_client_area() {
        let t = track(vec![PathBuf::from(r"C:\a.txt")], (1150, 640));
        let outside = outside_of(&t, (1000, 500), 1.5).expect("a drag with a file");
        assert_eq!(outside.at, egui::pos2(100.0, 140.0 / 1.5));
        assert_eq!(outside.drag.paths, vec![PathBuf::from(r"C:\a.txt")]);
        assert!(!outside.released);
        let held = Track { keys: Keys { ctrl: true, shift: false }, released: true, ..t.clone() };
        let outside = outside_of(&held, (0, 0), 1.0).unwrap();
        assert_eq!(outside.keys, Keys { ctrl: true, shift: false });
        assert!(outside.released);
        assert_eq!(outside_of(&track(Vec::new(), (5, 5)), (0, 0), 1.0), None, "no file: nothing lights");
    }

    #[test]
    fn ctrl_and_shift_act_and_a_source_that_allows_no_move_gets_a_copy() {
        assert_eq!(keys_of(HELD, ALL), Keys::default());
        assert_eq!(keys_of(MODIFIERKEYS_FLAGS(HELD.0 | MK_CONTROL.0), ALL), Keys { ctrl: true, shift: false });
        assert_eq!(keys_of(MODIFIERKEYS_FLAGS(HELD.0 | MK_SHIFT.0), ALL), Keys { ctrl: false, shift: true });
        assert_eq!(keys_of(MODIFIERKEYS_FLAGS(HELD.0 | MK_SHIFT.0), DROPEFFECT_COPY), Keys { ctrl: true, shift: false });
        assert_eq!(keys_of(HELD, DROPEFFECT_COPY), Keys { ctrl: true, shift: false });
    }

    #[test]
    fn the_effect_follows_what_the_target_takes_and_the_source_allows() {
        assert_eq!(effect_of(Some(Mode::Copy), ALL), DROPEFFECT_COPY);
        assert_eq!(effect_of(Some(Mode::Move), ALL), DROPEFFECT_MOVE);
        assert_eq!(effect_of(None, ALL), DROPEFFECT_NONE);
        assert_eq!(effect_of(Some(Mode::Move), DROPEFFECT_COPY), DROPEFFECT_NONE);
        assert_eq!(effect_of(Some(Mode::Copy), DROPEFFECT_MOVE), DROPEFFECT_NONE);
    }

    /// The "Performed DropEffect" `object` was told, if any.
    fn performed(object: &IDataObject) -> Option<u32> {
        use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
        use windows::core::w;
        // SAFETY: the medium is read while held and released once.
        unsafe {
            let format = FORMATETC {
                cfFormat: RegisterClipboardFormatW(w!("Performed DropEffect")) as u16,
                ptd: std::ptr::null_mut(),
                dwAspect: DVASPECT_CONTENT.0,
                lindex: -1,
                tymed: TYMED_HGLOBAL.0 as u32,
            };
            let mut medium: STGMEDIUM = object.GetData(&format).ok()?;
            let value = *(GlobalLock(medium.u.hGlobal) as *const u32);
            let _ = GlobalUnlock(medium.u.hGlobal);
            ReleaseStgMedium(&mut medium);
            Some(value)
        }
    }

    /// Runs `body` on a thread of its own with OLE, as the window's thread has.
    fn with_ole<T: Send + 'static>(body: impl FnOnce() -> T + Send + 'static) -> T {
        std::thread::spawn(move || {
            // SAFETY: OLE for this thread, undone once `body` is over.
            let _ = unsafe { OleInitialize(None) };
            let out = body();
            // SAFETY: undoes the call above.
            unsafe { OleUninitialize() };
            out
        })
        .join()
        .unwrap()
    }

    #[test]
    fn a_drag_from_another_app_is_seen_answered_and_dropped_without_the_source_deleting_it() {
        let dir = fresh_fixture("windows-drop-in");
        let file = dir.join("photo.png");
        std::fs::write(&file, "x").unwrap();
        let dest = dir.join("dest");
        std::fs::create_dir(&dest).unwrap();
        let given = file.clone();
        with_ole(move || {
            let object = crate::windows_drag::data_object(std::slice::from_ref(&given)).expect("the shell builds a data object");
            let ctx = egui::Context::default();
            let mut receiver = Receiver::default();
            let target: IDropTarget = Target { shared: receiver.shared.clone(), ctx: ctx.clone() }.into();
            let pt = POINTL { x: 40, y: 30 };
            let mut effect = ALL;
            // A frame painted before the drag entered drew the folder's row:
            // the first enter is answered from it, not refused.
            painted_before(&ctx, Some(&dest));
            // SAFETY: the calls OLE makes, on a thread with OLE.
            unsafe { target.DragEnter(&object, HELD, pt, &mut effect).unwrap() };
            assert_eq!(effect, DROPEFFECT_MOVE, "the first enter of the drag resolves the target");
            let outside = receiver.poll(&ctx, None).expect("the drag is seen");
            let real = |p: &PathBuf| std::fs::canonicalize(p).unwrap();
            assert_eq!(outside.drag.paths.iter().map(real).collect::<Vec<_>>(), vec![real(&given)]);
            assert_eq!(outside.at, egui::pos2(40.0, 30.0));
            assert!(!outside.released);

            // A frame paints the folder row under the pointer: what the cursor
            // shows is what a release there would do, resolved from that frame.
            painted(&mut receiver, &ctx, Some(&dest));
            let mut effect = ALL;
            unsafe { target.DragOver(HELD, POINTL { x: 50, y: 30 }, &mut effect).unwrap() };
            assert_eq!(effect, DROPEFFECT_MOVE, "one disk, no key: a move");
            assert_eq!(receiver.poll(&ctx, None).unwrap().at, egui::pos2(50.0, 30.0));
            // Ctrl held: the same target copies.
            let mut effect = ALL;
            unsafe { target.DragOver(MODIFIERKEYS_FLAGS(HELD.0 | MK_CONTROL.0), POINTL { x: 50, y: 30 }, &mut effect).unwrap() };
            assert_eq!(effect, DROPEFFECT_COPY, "the cursor shows a copy");
            assert_eq!(receiver.poll(&ctx, None).unwrap().keys, Keys { ctrl: true, shift: false });
            // Over nothing that takes a drop: the cursor refuses.
            let mut effect = ALL;
            unsafe { target.DragOver(HELD, POINTL { x: 900, y: 700 }, &mut effect).unwrap() };
            assert_eq!(effect, DROPEFFECT_NONE);

            // An enter over the painted row says what a hover says, not a
            // refusal OLE would read as the whole drag.
            painted(&mut receiver, &ctx, Some(&dest));
            let mut effect = ALL;
            unsafe { target.DragEnter(&object, HELD, POINTL { x: 50, y: 30 }, &mut effect).unwrap() };
            assert_eq!(effect, DROPEFFECT_MOVE, "an enter is answered, not refused");
            let mut effect = ALL;
            unsafe { target.DragEnter(&object, MODIFIERKEYS_FLAGS(HELD.0 | MK_CONTROL.0), POINTL { x: 50, y: 30 }, &mut effect).unwrap() };
            assert_eq!(effect, DROPEFFECT_COPY, "Ctrl held in the drag");
            // Entered over nothing that takes it: nothing to take.
            painted(&mut receiver, &ctx, None);
            let mut effect = ALL;
            unsafe { target.DragEnter(&object, HELD, POINTL { x: 900, y: 700 }, &mut effect).unwrap() };
            assert_eq!(effect, DROPEFFECT_NONE, "over nothing there is nothing to take");

            // Let go on a target that moves: Lumen moves the file itself.
            painted(&mut receiver, &ctx, Some(&dest));
            let mut effect = ALL;
            unsafe { target.Drop(&object, MODIFIERKEYS_FLAGS(0), POINTL { x: 50, y: 30 }, &mut effect).unwrap() };
            assert_ne!(effect, DROPEFFECT_MOVE, "a move answered to the source would delete the originals");
            assert_eq!(performed(&object), Some(DROPEFFECT_NONE.0), "the source is told Lumen moved them");
            let outside = receiver.poll(&ctx, None).expect("the drop reaches the next frame");
            assert!(outside.released);
            receiver.answer(None);
            assert_eq!(receiver.poll(&ctx, None), None, "the drag is over after the frame of its drop");
        });
        assert!(file.exists(), "the drop target itself moves nothing");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A dragging app's data object that keeps its files but takes no word
    /// back (SetData refused), as a limited or read-only source does.
    #[implement(IDataObject)]
    struct Deaf(IDataObject);

    impl windows::Win32::System::Com::IDataObject_Impl for Deaf_Impl {
        fn GetData(&self, format: *const FORMATETC) -> windows::core::Result<STGMEDIUM> {
            unsafe { self.0.GetData(format) }
        }
        fn GetDataHere(&self, _: *const FORMATETC, _: *mut STGMEDIUM) -> windows::core::Result<()> {
            Err(windows::Win32::Foundation::E_NOTIMPL.into())
        }
        fn QueryGetData(&self, format: *const FORMATETC) -> windows::core::HRESULT {
            unsafe { self.0.QueryGetData(format) }
        }
        fn GetCanonicalFormatEtc(&self, _: *const FORMATETC, _: *mut FORMATETC) -> windows::core::HRESULT {
            windows::Win32::Foundation::E_NOTIMPL
        }
        fn SetData(&self, _: *const FORMATETC, _: *const STGMEDIUM, _: windows::core::BOOL) -> windows::core::Result<()> {
            Err(windows::Win32::Foundation::E_NOTIMPL.into())
        }
        fn EnumFormatEtc(&self, direction: u32) -> windows::core::Result<windows::Win32::System::Com::IEnumFORMATETC> {
            unsafe { self.0.EnumFormatEtc(direction) }
        }
        fn DAdvise(&self, _: *const FORMATETC, _: u32, _: Ref<windows::Win32::System::Com::IAdviseSink>) -> windows::core::Result<u32> {
            Err(windows::Win32::Foundation::E_NOTIMPL.into())
        }
        fn DUnadvise(&self, _: u32) -> windows::core::Result<()> {
            Err(windows::Win32::Foundation::E_NOTIMPL.into())
        }
        fn EnumDAdvise(&self) -> windows::core::Result<windows::Win32::System::Com::IEnumSTATDATA> {
            Err(windows::Win32::Foundation::E_NOTIMPL.into())
        }
    }

    #[test]
    fn a_move_onto_a_source_that_takes_no_word_back_becomes_a_copy() {
        let dir = fresh_fixture("windows-drop-deaf");
        let file = dir.join("a.txt");
        std::fs::write(&file, "x").unwrap();
        let dest = dir.join("dest");
        std::fs::create_dir(&dest).unwrap();
        with_ole(move || {
            let shell = crate::windows_drag::data_object(std::slice::from_ref(&file)).unwrap();
            let object: IDataObject = Deaf(shell).into();
            let ctx = egui::Context::default();
            let mut receiver = Receiver::default();
            let target: IDropTarget = Target { shared: receiver.shared.clone(), ctx: ctx.clone() }.into();
            let pt = POINTL { x: 1, y: 1 };
            let mut effect = ALL;
            unsafe { target.DragEnter(&object, HELD, pt, &mut effect).unwrap() };
            assert!(receiver.poll(&ctx, None).is_some(), "its files are read");
            receiver.answer(None);
            painted(&mut receiver, &ctx, Some(&dest));
            let mut effect = ALL;
            unsafe { target.Drop(&object, MODIFIERKEYS_FLAGS(0), pt, &mut effect).unwrap() };
            assert_eq!(effect, DROPEFFECT_COPY, "never a move the source could finish by deleting");
            let outside = receiver.poll(&ctx, None).expect("the drop reaches the next frame");
            assert!(outside.released);
            assert_eq!(outside.keys, Keys { ctrl: true, shift: false }, "Lumen copies: the originals stay");
            // A source that allows only a move and takes no word back: nothing is dropped.
            let mut effect = DROPEFFECT_MOVE;
            receiver.answer(None);
            unsafe { target.DragEnter(&object, HELD, pt, &mut effect).unwrap() };
            painted(&mut receiver, &ctx, Some(&dest));
            let mut effect = DROPEFFECT_MOVE;
            unsafe { target.Drop(&object, MODIFIERKEYS_FLAGS(0), pt, &mut effect).unwrap() };
            assert_eq!(effect, DROPEFFECT_NONE, "a move it cannot mark, with no copy allowed, is refused");
            assert_eq!(receiver.poll(&ctx, None), None, "nothing is dropped");
        });
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_first_enter_of_a_drag_is_answered_from_the_frame_before_it() {
        let dir = fresh_fixture("windows-drop-enter");
        let file = dir.join("a.txt");
        std::fs::write(&file, "x").unwrap();
        let dest = dir.join("dest");
        std::fs::create_dir(&dest).unwrap();
        let given = file.clone();
        with_ole(move || {
            let object = crate::windows_drag::data_object(std::slice::from_ref(&given)).unwrap();
            let ctx = egui::Context::default();
            let mut receiver = Receiver::default();
            let target: IDropTarget = Target { shared: receiver.shared.clone(), ctx: ctx.clone() }.into();
            // The window painted the folder's row before the drag existed, and
            // no `poll` has run for this drag: there is no outside drag to read
            // the paths from. OLE reads a refusing enter as a refusal of the
            // whole drag, which loses one let go before any `DragOver`.
            painted_before(&ctx, Some(&dest));
            let mut effect = ALL;
            unsafe { target.DragEnter(&object, HELD, POINTL { x: 50, y: 30 }, &mut effect).unwrap() };
            assert_eq!(effect, DROPEFFECT_MOVE, "one disk, no key: the enter says a move");
            assert!(receiver.poll(&ctx, None).is_some(), "the drag is over the window");
            // Ctrl held in the drag: the same enter copies.
            painted_before(&ctx, Some(&dest));
            let mut effect = ALL;
            unsafe { target.DragEnter(&object, MODIFIERKEYS_FLAGS(HELD.0 | MK_CONTROL.0), POINTL { x: 50, y: 30 }, &mut effect).unwrap() };
            assert_eq!(effect, DROPEFFECT_COPY, "Ctrl held in the drag: the enter says a copy");
            // Over nothing that takes a drop: nothing to take.
            painted_before(&ctx, None);
            let mut effect = ALL;
            unsafe { target.DragEnter(&object, HELD, POINTL { x: 50, y: 30 }, &mut effect).unwrap() };
            assert_eq!(effect, DROPEFFECT_NONE, "over nothing there is nothing to take");
            // Let go straight after an enter, before any frame has run: the
            // drop still lands, and the next frame sees it released.
            painted_before(&ctx, Some(&dest));
            let mut effect = ALL;
            unsafe { target.DragEnter(&object, HELD, POINTL { x: 50, y: 30 }, &mut effect).unwrap() };
            assert_eq!(effect, DROPEFFECT_MOVE);
            let mut effect = ALL;
            unsafe { target.Drop(&object, MODIFIERKEYS_FLAGS(0), POINTL { x: 50, y: 30 }, &mut effect).unwrap() };
            assert_eq!(effect, DROPEFFECT_NONE, "a move answered to the source would delete the originals");
            assert_eq!(performed(&object), Some(DROPEFFECT_NONE.0), "the source is told Lumen moved them");
            let outside = receiver.poll(&ctx, None).expect("the drop reaches the next frame");
            assert!(outside.released, "the frame of the drop sees the release");
            receiver.answer(None);
            assert_eq!(receiver.poll(&ctx, None), None, "the drag is over after the frame of its drop");
        });
        assert!(file.exists(), "the drop target itself moves nothing");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_drop_before_the_next_frame_resolves_the_folder_under_the_point_from_the_keys_at_release() {
        let dir = fresh_fixture("windows-drop-quick");
        let file = dir.join("a.txt");
        std::fs::write(&file, "x").unwrap();
        let dest = dir.join("dest");
        std::fs::create_dir(&dest).unwrap();
        let given = file.clone();
        with_ole(move || {
            let object = crate::windows_drag::data_object(std::slice::from_ref(&given)).unwrap();
            let ctx = egui::Context::default();
            let mut receiver = Receiver::default();
            let target: IDropTarget = Target { shared: receiver.shared.clone(), ctx: ctx.clone() }.into();
            let pt = POINTL { x: 50, y: 30 };
            // A frame painted the folder under the pointer; this one ran before any did.
            let mut effect = ALL;
            unsafe { target.DragEnter(&object, HELD, pt, &mut effect).unwrap() };
            assert_eq!(effect, DROPEFFECT_NONE, "no frame has said what is under it");
            painted(&mut receiver, &ctx, Some(&dest));
            // Let go with no key held: one disk, so Lumen moves it itself.
            let mut effect = ALL;
            unsafe { target.Drop(&object, MODIFIERKEYS_FLAGS(0), pt, &mut effect).unwrap() };
            assert_eq!(effect, DROPEFFECT_NONE, "a move answered to the source would delete the originals");
            assert_eq!(performed(&object), Some(DROPEFFECT_NONE.0), "the source is told Lumen moved them");
            // The frame that follows recomputes the same folder and runs that move.
            painted(&mut receiver, &ctx, Some(&dest));
            let dropped = crate::ui::dnd::take_drop(&ctx).expect("the drop reaches the next frame");
            assert_eq!((dropped.drag.paths, dropped.target, dropped.keys), (vec![given.clone()], dest.clone(), Keys::default()));
            receiver.answer(None);
            assert_eq!(receiver.poll(&ctx, None), None, "the drag is over after the frame of its drop");
            // Ctrl held at the release: a copy, as asked.
            let mut effect = ALL;
            unsafe { target.DragEnter(&object, HELD, pt, &mut effect).unwrap() };
            painted(&mut receiver, &ctx, Some(&dest));
            let mut effect = ALL;
            unsafe { target.Drop(&object, MODIFIERKEYS_FLAGS(MK_CONTROL.0), pt, &mut effect).unwrap() };
            assert_eq!(effect, DROPEFFECT_COPY);
            let outside = receiver.poll(&ctx, None).expect("the drop reaches the next frame");
            assert!(outside.released);
            assert_eq!(outside.keys, Keys { ctrl: true, shift: false });
            receiver.answer(None);
            // Over nothing that takes it: nothing is dropped.
            let mut effect = ALL;
            unsafe { target.DragEnter(&object, HELD, pt, &mut effect).unwrap() };
            painted(&mut receiver, &ctx, None);
            let mut effect = ALL;
            unsafe { target.Drop(&object, MODIFIERKEYS_FLAGS(0), pt, &mut effect).unwrap() };
            assert_eq!(effect, DROPEFFECT_NONE);
            assert_eq!(receiver.poll(&ctx, None), None, "nothing is dropped");
            assert!(crate::ui::dnd::take_drop(&ctx).is_none(), "and no frame gets a drop to run");
        });
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_copy_drop_answers_copy_and_a_refused_or_left_drag_drops_nothing() {
        let dir = fresh_fixture("windows-drop-refused");
        let file = dir.join("a.txt");
        std::fs::write(&file, "x").unwrap();
        let dest = dir.join("dest");
        std::fs::create_dir(&dest).unwrap();
        let trash = dir.join("trash");
        std::fs::create_dir(&trash).unwrap();
        with_ole(move || {
            let object = crate::windows_drag::data_object(std::slice::from_ref(&file)).unwrap();
            let ctx = egui::Context::default();
            let mut receiver = Receiver::default();
            let target: IDropTarget = Target { shared: receiver.shared.clone(), ctx: ctx.clone() }.into();
            let pt = POINTL { x: 50, y: 30 };
            // A copy: Ctrl held at the release, over a folder that takes it.
            let mut effect = ALL;
            unsafe { target.DragEnter(&object, HELD, pt, &mut effect).unwrap() };
            painted(&mut receiver, &ctx, Some(&dest));
            let mut effect = ALL;
            unsafe { target.Drop(&object, MODIFIERKEYS_FLAGS(MK_CONTROL.0), pt, &mut effect).unwrap() };
            assert_eq!(effect, DROPEFFECT_COPY);
            assert!(receiver.poll(&ctx, None).unwrap().released);
            receiver.answer(None);
            // Refused: let go over nothing that takes it.
            let mut effect = ALL;
            unsafe { target.DragEnter(&object, HELD, pt, &mut effect).unwrap() };
            painted(&mut receiver, &ctx, None);
            let mut effect = ALL;
            unsafe { target.Drop(&object, MODIFIERKEYS_FLAGS(0), pt, &mut effect).unwrap() };
            assert_eq!(effect, DROPEFFECT_NONE);
            assert_eq!(receiver.poll(&ctx, None), None, "nothing is dropped");
            assert!(crate::ui::dnd::take_drop(&ctx).is_none(), "and no frame gets a drop to run");
            // The trash takes nothing either, though the frame drew it.
            let mut effect = ALL;
            unsafe { target.DragEnter(&object, HELD, pt, &mut effect).unwrap() };
            crate::ui::dnd::set_trash(&ctx, Some(&trash));
            painted_body(&mut receiver, &ctx, &trash);
            let mut effect = ALL;
            unsafe { target.Drop(&object, MODIFIERKEYS_FLAGS(0), pt, &mut effect).unwrap() };
            assert_eq!(effect, DROPEFFECT_NONE, "the trash refuses the drop");
            assert_eq!(receiver.poll(&ctx, None), None, "nothing is dropped");
            assert!(crate::ui::dnd::take_drop(&ctx).is_none());
            crate::ui::dnd::set_trash(&ctx, None);
            // Left the window.
            let mut effect = ALL;
            unsafe { target.DragEnter(&object, HELD, pt, &mut effect).unwrap() };
            receiver.answer(Some(Mode::Copy));
            unsafe { target.DragLeave().unwrap() };
            assert_eq!(receiver.poll(&ctx, None), None);
            let mut effect = ALL;
            unsafe { target.DragEnter(&object, HELD, pt, &mut effect).unwrap() };
            assert_eq!(effect, DROPEFFECT_NONE, "a new drag starts with no painted target");
        });
        let _ = std::fs::remove_dir_all(&dir);
    }
}
