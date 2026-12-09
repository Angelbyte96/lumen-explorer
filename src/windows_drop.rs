//! Files dropped on Lumen from other apps on Windows (File Explorer, the
//! desktop, a browser's downloads). Lumen's own OLE drop target replaces the
//! one winit registers on the window, which gives no position and always
//! answers "copy": the folder under the pointer lights up with the label, as
//! for a drag from another app on Wayland (`ui::dnd::Outside`), and the drop
//! lands there.
//!
//! OLE calls the target on the window's thread between frames: it only
//! records what it was told and asks for a frame, and answers with the
//! verdict the last frame gave.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use eframe::egui;
use windows::Win32::Foundation::{HWND, POINT, POINTL};
use windows::Win32::System::Com::{DVASPECT_CONTENT, FORMATETC, IDataObject, STGMEDIUM, TYMED_HGLOBAL};
use windows::Win32::System::Ole::{
    CF_HDROP, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_MOVE, DROPEFFECT_NONE, IDropTarget, IDropTarget_Impl,
    RegisterDragDrop, ReleaseStgMedium, RevokeDragDrop,
};
use windows::Win32::System::SystemServices::{MK_CONTROL, MK_SHIFT, MODIFIERKEYS_FLAGS};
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
    /// The action the last frame gave for the target under the pointer.
    verdict: Option<Mode>,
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
        let shared = self.shared.lock().ok()?;
        outside_of(shared.track.as_ref()?, origin, ctx.pixels_per_point())
    }

    /// After every target: `verdict` is what the target under the pointer
    /// takes (`ui::dnd::finish`), told to the dragging app from now on. A
    /// drag let go is over.
    pub fn answer(&mut self, verdict: Option<Mode>) {
        let Ok(mut shared) = self.shared.lock() else { return };
        if shared.track.as_ref().is_some_and(|track| track.released) {
            shared.track = None;
            shared.verdict = None;
        } else {
            let keys = shared.track.as_ref().map(|track| track.keys).unwrap_or_default();
            shared.verdict = with_keys(verdict, keys);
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
    todo!("{track:?} {origin:?} {ppp}")
}

/// The keys that act on a drag: Ctrl and Shift as held, but a copy when the
/// dragging app allows no move (a browser's download, a read-only place).
fn keys_of(state: MODIFIERKEYS_FLAGS, allowed: DROPEFFECT) -> Keys {
    todo!("{state:?} {allowed:?}")
}

/// The action the target takes with `keys` held, from the one it takes with
/// none (`ui::dnd::finish`): Ctrl copies, Shift moves, as `Drag::mode_for`.
fn with_keys(preferred: Option<Mode>, keys: Keys) -> Option<Mode> {
    todo!("{preferred:?} {keys:?}")
}

/// The cursor the dragging app shows for `verdict`: nothing it does not allow.
fn effect_of(verdict: Option<Mode>, allowed: DROPEFFECT) -> DROPEFFECT {
    todo!("{verdict:?} {allowed:?}")
}

/// The paths of `object`'s file drop (`CF_HDROP`), none if it has none.
fn file_drop(object: &IDataObject) -> Vec<PathBuf> {
    use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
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
        let drop = HDROP(medium.u.hGlobal.0);
        let count = DragQueryFileW(drop, u32::MAX, None);
        let paths = (0..count)
            .map(|i| {
                let mut name = vec![0u16; DragQueryFileW(drop, i, None) as usize + 1];
                let len = DragQueryFileW(drop, i, Some(&mut name)) as usize;
                PathBuf::from(String::from_utf16_lossy(&name[..len]))
            })
            .collect();
        ReleaseStgMedium(&mut medium);
        paths
    }
}

/// Tells the dragging app it must not delete the files: Lumen moved them
/// itself (an optimized move). Without it, a source that reads a move
/// deletes the originals, which Lumen's move may still be copying.
fn moved_here(object: &IDataObject) {
    todo!("{object:?}")
}

#[implement(IDropTarget)]
struct Target {
    shared: Arc<Mutex<Shared>>,
    ctx: egui::Context,
}

impl Target {
    /// Records the pointer and keys, asks for a frame when they changed, and
    /// gives the effect to show.
    fn hover(&self, state: MODIFIERKEYS_FLAGS, pt: &POINTL) -> DROPEFFECT {
        todo!("{state:?} {pt:?}")
    }
}

impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(&self, object: Ref<IDataObject>, state: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        todo!("{:?} {state:?} {pt:?} {effect:?}", object.is_null())
    }

    fn DragOver(&self, state: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        todo!("{state:?} {pt:?} {effect:?}")
    }

    fn DragLeave(&self) -> windows::core::Result<()> {
        todo!()
    }

    fn Drop(&self, object: Ref<IDataObject>, state: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        todo!("{:?} {state:?} {pt:?} {effect:?}", object.is_null())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fs::ops::tests::fresh_fixture;
    use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};

    const HELD: MODIFIERKEYS_FLAGS = MODIFIERKEYS_FLAGS(1); // MK_LBUTTON
    const ALL: DROPEFFECT = DROPEFFECT(DROPEFFECT_COPY.0 | DROPEFFECT_MOVE.0);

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
    fn the_verdict_follows_the_keys_and_the_effect_what_the_source_allows() {
        let none = Keys::default();
        let ctrl = Keys { ctrl: true, shift: false };
        let shift = Keys { ctrl: false, shift: true };
        assert_eq!(with_keys(Some(Mode::Move), none), Some(Mode::Move));
        assert_eq!(with_keys(Some(Mode::Move), ctrl), Some(Mode::Copy));
        assert_eq!(with_keys(Some(Mode::Copy), shift), Some(Mode::Move));
        assert_eq!(with_keys(None, ctrl), None, "a refused target stays refused");
        assert_eq!(effect_of(Some(Mode::Copy), ALL), DROPEFFECT_COPY);
        assert_eq!(effect_of(Some(Mode::Move), ALL), DROPEFFECT_MOVE);
        assert_eq!(effect_of(None, ALL), DROPEFFECT_NONE);
        assert_eq!(effect_of(Some(Mode::Move), DROPEFFECT_COPY), DROPEFFECT_NONE);
        assert_eq!(effect_of(Some(Mode::Copy), DROPEFFECT_MOVE), DROPEFFECT_NONE);
    }

    /// The "Performed DropEffect" `object` was told, if any.
    fn performed(object: &IDataObject) -> Option<u32> {
        use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
        use windows::Win32::System::Memory::{GlobalLock, GlobalUnlock};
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
        let given = file.clone();
        with_ole(move || {
            let object = crate::windows_drag::data_object(&[given.clone()]).expect("the shell builds a data object");
            let ctx = egui::Context::default();
            let mut receiver = Receiver::default();
            let target: IDropTarget = Target { shared: receiver.shared.clone(), ctx: ctx.clone() }.into();
            let pt = POINTL { x: 40, y: 30 };
            let mut effect = ALL;
            // SAFETY: the calls OLE makes, on a thread with OLE.
            unsafe { target.DragEnter(&object, HELD, pt, &mut effect).unwrap() };
            assert_eq!(effect, DROPEFFECT_NONE, "no frame has given a verdict yet");
            let outside = receiver.poll(&ctx, None).expect("the drag is seen");
            let real = |p: &PathBuf| std::fs::canonicalize(p).unwrap();
            assert_eq!(outside.drag.paths.iter().map(real).collect::<Vec<_>>(), vec![real(&given)]);
            assert_eq!(outside.at, egui::pos2(40.0, 30.0));
            assert!(!outside.released);

            receiver.answer(Some(Mode::Copy));
            let mut effect = ALL;
            unsafe { target.DragOver(HELD, POINTL { x: 50, y: 30 }, &mut effect).unwrap() };
            assert_eq!(effect, DROPEFFECT_COPY);
            assert_eq!(receiver.poll(&ctx, None).unwrap().at, egui::pos2(50.0, 30.0));
            receiver.answer(Some(Mode::Move));
            let mut effect = ALL;
            unsafe { target.DragOver(HELD, POINTL { x: 50, y: 30 }, &mut effect).unwrap() };
            assert_eq!(effect, DROPEFFECT_MOVE, "the cursor shows a move");
            // Ctrl held: the same target copies.
            let mut effect = ALL;
            unsafe { target.DragOver(MODIFIERKEYS_FLAGS(HELD.0 | MK_CONTROL.0), POINTL { x: 50, y: 30 }, &mut effect).unwrap() };
            assert_eq!(receiver.poll(&ctx, None).unwrap().keys, Keys { ctrl: true, shift: false });
            receiver.answer(Some(Mode::Move));
            let mut effect = ALL;
            unsafe { target.DragOver(HELD, POINTL { x: 50, y: 30 }, &mut effect).unwrap() };
            receiver.answer(Some(Mode::Move));

            // Let go on a target that moves: Lumen moves the file itself.
            let mut effect = ALL;
            unsafe { target.Drop(&object, MODIFIERKEYS_FLAGS(0), POINTL { x: 50, y: 30 }, &mut effect).unwrap() };
            assert_ne!(effect, DROPEFFECT_MOVE, "a move answered to the source would delete the originals");
            assert_eq!(performed(&object), Some(DROPEFFECT_NONE.0), "the source is told Lumen moved them");
            let outside = receiver.poll(&ctx, None).expect("the drop reaches the next frame");
            assert!(outside.released);
            receiver.answer(Some(Mode::Move));
            assert_eq!(receiver.poll(&ctx, None), None, "the drag is over after the frame of its drop");
        });
        assert!(file.exists(), "the drop target itself moves nothing");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_copy_drop_answers_copy_and_a_refused_or_left_drag_drops_nothing() {
        let dir = fresh_fixture("windows-drop-refused");
        let file = dir.join("a.txt");
        std::fs::write(&file, "x").unwrap();
        with_ole(move || {
            let object = crate::windows_drag::data_object(&[file]).unwrap();
            let ctx = egui::Context::default();
            let mut receiver = Receiver::default();
            let target: IDropTarget = Target { shared: receiver.shared.clone(), ctx: ctx.clone() }.into();
            let pt = POINTL { x: 1, y: 1 };
            // A copy.
            let mut effect = ALL;
            unsafe { target.DragEnter(&object, HELD, pt, &mut effect).unwrap() };
            receiver.poll(&ctx, None);
            receiver.answer(Some(Mode::Copy));
            let mut effect = ALL;
            unsafe { target.Drop(&object, MODIFIERKEYS_FLAGS(0), pt, &mut effect).unwrap() };
            assert_eq!(effect, DROPEFFECT_COPY);
            assert!(receiver.poll(&ctx, None).unwrap().released);
            receiver.answer(None);
            // Refused: let go over nothing that takes it.
            let mut effect = ALL;
            unsafe { target.DragEnter(&object, HELD, pt, &mut effect).unwrap() };
            receiver.poll(&ctx, None);
            receiver.answer(None);
            let mut effect = ALL;
            unsafe { target.Drop(&object, MODIFIERKEYS_FLAGS(0), pt, &mut effect).unwrap() };
            assert_eq!(effect, DROPEFFECT_NONE);
            assert_eq!(receiver.poll(&ctx, None), None, "nothing is dropped");
            // Left the window.
            let mut effect = ALL;
            unsafe { target.DragEnter(&object, HELD, pt, &mut effect).unwrap() };
            receiver.answer(Some(Mode::Copy));
            unsafe { target.DragLeave().unwrap() };
            assert_eq!(receiver.poll(&ctx, None), None);
            let mut effect = ALL;
            unsafe { target.DragEnter(&object, HELD, pt, &mut effect).unwrap() };
            assert_eq!(effect, DROPEFFECT_NONE, "a new drag starts without the old verdict");
        });
        let _ = std::fs::remove_dir_all(&dir);
    }
}
