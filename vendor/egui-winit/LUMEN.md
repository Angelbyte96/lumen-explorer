# egui-winit, patched for Lumen

This is egui-winit 0.36.2 from crates.io (MIT OR Apache-2.0, see the license
files) with two changes. The Menu key (`NamedKey::ContextMenu`, next to the
right Ctrl) used to be dropped because egui has no key for it. It now arrives
as Shift+F10, its keyboard equivalent on Windows and GTK, so Lumen opens its
right-click menu with either. And a paste (Ctrl+V) used to arrive only as the
clipboard's text, so with none (files, for instance) it was dropped, and a held
key could not be told from new presses: its key press now arrives first, with
`repeat` filled in by egui, then `Event::Paste` when there is text, as before.
Lumen pastes files on that press. The text is read only while a text field has
the keyboard (`text_edit_focused`): reading blocks until the app that owns the
clipboard answers, and a press handled after that wait would paste what was
copied or cut during it. With a text field focused and an app that does not
answer, the wait is as upstream's. Lumen's test
`a_field_takes_a_paste_only_once_it_has_the_keyboard` holds what this relies on.
Search `src/lib.rs` for "Lumen patch".

Lumen's `Cargo.toml` uses it through `[patch.crates-io]`. When eframe moves to
a new egui-winit, Cargo ignores this copy with only a warning; Lumen's test
`the_patched_egui_winit_is_the_one_built` then fails. To redo it:

1. Copy the new egui-winit from `~/.cargo/registry/src/*/egui-winit-<version>`
   over this folder (keep this file and the license files).
2. Re-apply the "Lumen patch" blocks in `on_keyboard_input`, `menu_key_event` and `paste_events`.
3. Run `cargo test` and
   `cargo test --manifest-path vendor/egui-winit/Cargo.toml --lib lumen_patch`.
