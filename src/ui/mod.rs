pub mod confirm;
pub mod app_menu;
pub mod backdrop;
pub mod caption;
pub mod context_menu;
pub mod dnd;
pub mod drives_view;
pub mod file_icons;
pub mod file_list;
pub mod folder_menu;
pub mod grid;
pub mod icon_grid;
pub mod icons;
pub mod layout_box;
pub mod list_view;
pub mod options;
pub mod path_popup;
pub mod preview;
mod scenes;
pub mod recycle_view;
pub mod setup_view;
mod shortcuts_page;
pub mod sidebar;
pub mod status_bar;
pub mod tab_search;
pub mod tabs;
pub mod theme;
pub mod thumbnails;
pub mod toolbar;
pub mod tree;
pub mod user_themes;
pub mod view_picker;
pub mod view_size;

use eframe::egui;

/// The panels whose border drags to resize them: egui makes that border a
/// Tab stop although it does nothing with keys. The inspector's panel is a
/// right one or a bottom one (Inspector Layout), hence its two ids.
pub const RESIZABLE_PANELS: [&str; 3] = ["sidebar", "preview", "preview_bottom"];

/// Passes the keyboard focus over a panel's resize border, the way Tab or
/// Shift+Tab was going. Call each frame before the panels are drawn.
pub fn skip_panel_borders(ctx: &egui::Context) {
    let back_id = egui::Id::new("lumen_tab_back");
    let tab = ctx.input(|i| {
        i.events.iter().rev().find_map(|e| match e {
            egui::Event::Key { key: egui::Key::Tab, pressed: true, modifiers, .. } => Some(modifiers.shift),
            _ => None,
        })
    });
    if let Some(back) = tab {
        ctx.data_mut(|d| d.insert_temp(back_id, back));
    }
    let Some(focused) = ctx.memory(|m| m.focused()) else { return };
    if RESIZABLE_PANELS.iter().any(|&panel| egui::Id::new(panel).with("__resize") == focused) {
        let back = ctx.data(|d| d.get_temp::<bool>(back_id)).unwrap_or(false);
        let way = if back { egui::FocusDirection::Previous } else { egui::FocusDirection::Next };
        ctx.memory_mut(|m| m.move_focus(way));
    }
}

/// Shift+Tab while nothing has the focus (after a click on a row): starts
/// from the list, so it goes to the side panel, as Tab goes to the first tab.
/// Call each frame before any widget is drawn.
pub fn shift_tab_from_list(ctx: &egui::Context) {
    let back = ctx.input(|i| {
        i.events.iter().any(|e| matches!(e, egui::Event::Key { key: egui::Key::Tab, pressed: true, modifiers, .. } if modifiers.shift_only()))
    });
    // egui's own Shift+Tab from nothing lands on the last widget it saw.
    if back && ctx.memory(|m| m.focused()).is_none() {
        ctx.memory_mut(|m| m.request_focus(file_list::focus_id()));
    }
}

/// A ring round `response` while it has the keyboard focus, so it shows
/// where Tab landed and what Enter or Space will press.
pub fn focus_ring(ui: &egui::Ui, response: &egui::Response) {
    if response.has_focus() {
        let stroke = ui.visuals().selection.stroke;
        ui.painter().rect_stroke(response.rect, 3, stroke, egui::StrokeKind::Inside);
    }
}

/// Drives egui frame by frame, with real pointer events, for UI tests.
#[cfg(test)]
pub mod testing {
    use eframe::egui::{self, Event, PointerButton, Pos2, RawInput};

    pub const SCREEN: egui::Rect = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(800.0, 600.0));

    /// Runs one frame with these events; returns what `draw` returned.
    pub fn frame<R>(ctx: &egui::Context, events: Vec<Event>, mut draw: impl FnMut(&mut egui::Ui) -> R) -> R {
        let mut out = None;
        let input = RawInput { events, screen_rect: Some(SCREEN), ..RawInput::default() };
        ctx.run_ui(input, |root| {
            egui::CentralPanel::default().show(root, |ui| out = Some(draw(ui)));
        })
        .drop_without_applying_deltas();
        out.expect("the frame ran")
    }

    /// Lays out, then presses and releases the primary button at `pos`;
    /// returns what `ui` returned on the release frame.
    pub fn click<R>(ctx: &egui::Context, pos: Pos2, mut ui: impl FnMut(&mut egui::Ui) -> R) -> R {
        frame(ctx, vec![Event::PointerMoved(pos)], &mut ui);
        frame(ctx, vec![button(pos, true, egui::Modifiers::NONE)], &mut ui);
        frame(ctx, vec![button(pos, false, egui::Modifiers::NONE)], &mut ui)
    }

    /// The colour a text shape shows: its override, else the colour its
    /// layout chose, else the painter's fallback.
    pub fn shown_colour(text: &egui::epaint::TextShape) -> egui::Color32 {
        let laid = text.galley.job.sections.first().map_or(egui::Color32::PLACEHOLDER, |s| s.format.color);
        text.override_text_color.unwrap_or(if laid == egui::Color32::PLACEHOLDER { text.fallback_color } else { laid })
    }

    /// Like `frame`, with the shapes it drew too.
    pub fn run<R>(ctx: &egui::Context, events: Vec<Event>, draw: impl FnMut(&mut egui::Ui) -> R) -> (R, Vec<egui::epaint::ClippedShape>) {
        run_on(ctx, SCREEN, events, draw)
    }

    /// Like `run`, on a screen of another size: a window with more rows than
    /// the usual test screen shows scrolls them, and they are not painted.
    pub fn run_on<R>(ctx: &egui::Context, screen: egui::Rect, events: Vec<Event>, mut draw: impl FnMut(&mut egui::Ui) -> R) -> (R, Vec<egui::epaint::ClippedShape>) {
        let mut out = None;
        let input = RawInput { events, screen_rect: Some(screen), ..RawInput::default() };
        let mut output = ctx.run_ui(input, |root| {
            egui::CentralPanel::default().show(root, |ui| out = Some(draw(ui)));
        });
        output.textures_delta.clear();
        (out.expect("the frame ran"), output.shapes)
    }

    /// The primary button pressed or let go at `at` with `modifiers` down.
    fn button(at: Pos2, pressed: bool, modifiers: egui::Modifiers) -> Event {
        Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers }
    }

    /// Carries `paths` as a drag from the corner of the screen (a list's empty
    /// space) and holds it at `to` with `modifiers` down, long enough for the
    /// label by the pointer to show; the shapes of the last frame.
    pub fn lift<R>(ctx: &egui::Context, paths: &[std::path::PathBuf], to: Pos2, modifiers: egui::Modifiers, mut draw: impl FnMut(&mut egui::Ui) -> R) -> Vec<egui::epaint::ClippedShape> {
        let from = egui::pos2(790.0, 590.0);
        run(ctx, vec![Event::ModifiersChanged(modifiers), Event::PointerMoved(from), button(from, true, modifiers)], &mut draw);
        egui::DragAndDrop::set_payload(ctx, crate::drag::Drag { paths: paths.to_vec() });
        run(ctx, vec![Event::PointerMoved(to)], &mut draw);
        // The label is laid out the frame it first shows.
        run(ctx, vec![], &mut draw).1
    }

    /// Lets the button go at `at`; what `draw` returned that frame and the shapes.
    pub fn let_go<R>(ctx: &egui::Context, at: Pos2, modifiers: egui::Modifiers, draw: impl FnMut(&mut egui::Ui) -> R) -> (R, Vec<egui::epaint::ClippedShape>) {
        run(ctx, vec![Event::ModifiersChanged(modifiers), Event::PointerMoved(at), button(at, false, modifiers)], draw)
    }

    /// The rects filled the colour a folder that takes the drop is.
    pub fn lit(ctx: &egui::Context, shapes: &[egui::epaint::ClippedShape]) -> Vec<egui::Rect> {
        let fill = crate::ui::dnd::lit_fill(&ctx.global_style().visuals);
        shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Rect(r) if r.fill == fill => Some(r.rect),
                _ => None,
            })
            .collect()
    }

    /// Every rect fill painted, nested shapes included.
    pub fn fills(shapes: &[egui::epaint::ClippedShape]) -> Vec<egui::Color32> {
        fn collect(shape: &egui::Shape, fills: &mut Vec<egui::Color32>) {
            match shape {
                egui::Shape::Rect(r) => fills.push(r.fill),
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| collect(s, fills)),
                _ => {}
            }
        }
        let mut fills = Vec::new();
        shapes.iter().for_each(|s| collect(&s.shape, &mut fills));
        fills
    }

    /// A picked row is lit in the see-through accent, never the solid one.
    pub fn assert_picked_see_through(ctx: &egui::Context, shapes: &[egui::epaint::ClippedShape]) {
        let visuals = ctx.global_style().visuals.clone();
        let fills = fills(shapes);
        assert!(fills.contains(&crate::ui::theme::row_picked(&visuals)), "the picked row is lit: {fills:?}");
        assert!(!fills.contains(&visuals.selection.bg_fill), "no solid accent: {fills:?}");
    }

    /// The selected part of the popup field showing `text` is painted in
    /// [`crate::ui::theme::popup_text_selection`]: the see-through accent
    /// behind, the strong text colour on it.
    pub fn assert_selection_see_through(ctx: &egui::Context, shapes: &[egui::epaint::ClippedShape], text: &str) {
        fn find(shape: &egui::Shape, text: &str) -> Option<std::sync::Arc<egui::Galley>> {
            match shape {
                egui::Shape::Text(t) if t.galley.text() == text => Some(t.galley.clone()),
                egui::Shape::Vec(shapes) => shapes.iter().find_map(|s| find(s, text)),
                _ => None,
            }
        }
        let galley = shapes.iter().find_map(|s| find(&s.shape, text)).unwrap_or_else(|| panic!("{text:?} not painted"));
        let colors: Vec<egui::Color32> = galley.rows.iter().flat_map(|r| r.visuals.mesh.vertices.iter().map(|v| v.color)).collect();
        let visuals = ctx.global_style().visuals.clone();
        let (fill, selected) = crate::ui::theme::popup_text_selection(&visuals);
        assert!(colors.contains(&fill), "see-through accent behind: {colors:?}");
        assert!(colors.contains(&selected), "strong text on it: {colors:?}");
        assert!(!colors.contains(&visuals.selection.bg_fill), "no solid accent: {colors:?}");
        assert!(!colors.contains(&visuals.selection.stroke.color), "not the on-accent text: {colors:?}");
    }

    /// The text of the label by the pointer, if one is drawn.
    pub fn label(shapes: &[egui::epaint::ClippedShape]) -> Option<String> {
        shapes.iter().find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.text().contains(" item") || t.galley.text().contains("drop here") => {
                Some(t.galley.text().to_owned())
            }
            _ => None,
        })
    }
}

#[cfg(test)]
mod tests {
    use eframe::egui::{self, FontId};

    /// egui's default fonts lack many symbols (arrows, most emoji); a missing
    /// one is drawn as an empty box. Every symbol the UI writes is listed here.
    #[test]
    fn every_symbol_the_ui_writes_is_in_the_default_fonts() {
        let ctx = egui::Context::default();
        ctx.run_ui(egui::RawInput::default(), |_| {}).drop_without_applying_deltas();
        let symbols = [
            super::toolbar::BACK,
            super::toolbar::FORWARD,
            super::toolbar::UP,
            super::toolbar::BOOKMARKED,
            super::toolbar::NOT_BOOKMARKED,
            super::toolbar::SEPARATOR,
            super::app_menu::MENU,
            super::sidebar::DISK,
            super::sidebar::COMPUTER,
            super::sidebar::TRASH,
            super::file_list::SORT_ASCENDING,
            super::file_list::SORT_DESCENDING,
            super::context_menu::CLOSED,
            super::context_menu::OPEN,
            crate::menu::SEARCH_SEPARATOR,
            // Punctuation in messages: “name”, Calculating…, Copying 3/10 — 45%, 1 · 2, 640 × 360.
            "“”…—·×",
        ];
        let font = FontId::proportional(14.0);
        for symbol in symbols {
            assert!(ctx.fonts_mut(|f| f.has_glyphs(&font, symbol)), "{symbol:?} has no glyph");
        }
    }

    /// The Spanish catalog reaches what the views draw, by the same code paths English takes.
    #[test]
    fn the_views_speak_spanish_once_the_language_is_set() {
        use std::time::Duration;

        use super::status_bar::{PickedSize, count_text, filter_placeholder, picked_text, progress_text};
        use crate::fs::transfer::{Mode, Progress};
        use crate::i18n::{Lang, set};
        use crate::places::Usage;

        let ctx = egui::Context::default();
        let progress = Progress { files_done: 3, files_total: 10, bytes_done: 45, bytes_total: 100 };
        set(Lang::Es);
        let (_, shapes) = super::testing::run(&ctx, vec![], |ui| {
            super::drives_view::show(ui, &[], None, None, &super::drives_view::DEFAULT_WIDTHS);
        });
        let drawn: Vec<String> = shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) => Some(t.galley.text().to_owned()),
                _ => None,
            })
            .collect();
        let said = [
            count_text(12, false),
            filter_placeholder(10),
            picked_text(5, &PickedSize { bytes: 0, uncounted: 2 }).unwrap_or_default(),
            progress_text(Mode::Copy, &progress, Some((2, 5))),
            super::tab_search::ago(Some(Duration::from_secs(300))),
            super::sidebar::usage_text(&Usage { free: 512, total: 2048 }),
            super::file_list::column_label("Date Modified").to_owned(),
            super::view_size::shown("XL Icons").to_owned(),
            super::caption::Button::Minimize.hint().0.to_owned(),
        ];
        set(Lang::En);
        assert!(drawn.iter().any(|t| t == "No hay unidades"), "{drawn:?}");
        assert_eq!(
            said,
            [
                "12 elementos",
                "Filtrar 10 archivos…",
                "5 seleccionados · 2 carpetas",
                "Copiando elemento 2 de 5: 3/10 — 45%",
                "hace 5 min",
                "512 B disponibles de 2.0 KB",
                "Fecha de modificación",
                "Iconos XL",
                "Minimizar ventana",
            ]
        );
    }

    /// Catches a symbol added anywhere in UI code without updating the list
    /// above: every non-ASCII character outside tests and comments must draw.
    #[test]
    fn no_source_file_writes_a_character_the_fonts_lack() {
        let ctx = egui::Context::default();
        ctx.run_ui(egui::RawInput::default(), |_| {}).drop_without_applying_deltas();
        let sources = [
            ("app.rs", include_str!("../app.rs")),
            ("app/flat.rs", include_str!("../app/flat.rs")),
            ("app/rows.rs", include_str!("../app/rows.rs")),
            ("app/tabs.rs", include_str!("../app/tabs.rs")),
            ("app/view.rs", include_str!("../app/view.rs")),
            ("config.rs", include_str!("../config.rs")),
            ("places.rs", include_str!("../places.rs")),
            ("recycle_bin.rs", include_str!("../recycle_bin.rs")),
            ("fs/count.rs", include_str!("../fs/count.rs")),
            ("fs/ops.rs", include_str!("../fs/ops.rs")),
            ("fs/preview.rs", include_str!("../fs/preview.rs")),
            ("fs/transfer.rs", include_str!("../fs/transfer.rs")),
            ("fs/lister.rs", include_str!("../fs/lister.rs")),
            ("keymap.rs", include_str!("../keymap.rs")),
            ("menu.rs", include_str!("../menu.rs")),
            ("ui/app_menu.rs", include_str!("app_menu.rs")),
            ("ui/context_menu.rs", include_str!("context_menu.rs")),
            ("ui/confirm.rs", include_str!("confirm.rs")),
            ("ui/drives_view.rs", include_str!("drives_view.rs")),
            ("ui/theme.rs", include_str!("theme.rs")),
            ("ui/file_list.rs", include_str!("file_list.rs")),
            ("ui/options.rs", include_str!("options.rs")),
            ("ui/path_popup.rs", include_str!("path_popup.rs")),
            ("ui/preview.rs", include_str!("preview.rs")),
            ("ui/recycle_view.rs", include_str!("recycle_view.rs")),
            ("ui/setup_view.rs", include_str!("setup_view.rs")),
            ("ui/shortcuts_page.rs", include_str!("shortcuts_page.rs")),
            ("ui/sidebar.rs", include_str!("sidebar.rs")),
            ("ui/status_bar.rs", include_str!("status_bar.rs")),
            ("ui/tabs.rs", include_str!("tabs.rs")),
            ("ui/toolbar.rs", include_str!("toolbar.rs")),
            ("ui/user_themes.rs", include_str!("user_themes.rs")),
            ("i18n/es/app.rs", include_str!("../i18n/es/app.rs")),
            ("i18n/es/mod.rs", include_str!("../i18n/es/mod.rs")),
            ("i18n/es/options.rs", include_str!("../i18n/es/options.rs")),
            ("i18n/es/system.rs", include_str!("../i18n/es/system.rs")),
            ("i18n/es/ui.rs", include_str!("../i18n/es/ui.rs")),
        ];
        let font = FontId::proportional(14.0);
        for (name, source) in sources {
            let code = source.split("#[cfg(test)]").next().unwrap_or(source);
            for line in code.lines() {
                let line = line.split("//").next().unwrap_or(line);
                for c in line.chars().filter(|c| !c.is_ascii()) {
                    assert!(ctx.fonts_mut(|f| f.has_glyph(&font, c)), "{name}: {c:?} in {line:?} has no glyph");
                }
            }
        }
    }

    /// Every text Lumen prints with a shortcut in it, one line per place.
    fn printed() -> Vec<String> {
        use crate::app::{Sort, nothing_to_paste, paste_cancelled, too_many_folders};
        use crate::menu::{self, Command, Item, Kind};
        use crate::shell_menu;
        use super::{app_menu, caption::Button, folder_menu, sidebar, status_bar, tabs, toolbar};
        fn keyed(items: &[Item], out: &mut Vec<String>) {
            for item in items {
                if let Kind::Sub(sub) = &item.kind {
                    keyed(sub, out);
                } else if let Some(key) = item.shortcut
                    // Lumen's own only off Windows.
                    && item.kind != Kind::Run(Command::Properties)
                {
                    out.push(format!("{} [{key}]", item.label));
                }
            }
        }
        let line = |items: Vec<Item>| {
            let mut out = Vec::new();
            keyed(&items, &mut out);
            out.join(" · ")
        };
        let folder = crate::menu::tests::entry("src", true);
        let shell = || vec![Item::run("Shell", None, true, Command::Shell(0))];
        let lumens = [Command::Cut, Command::Copy, Command::Paste, Command::Trash, Command::Rename, Command::NewFolder];
        let columns = menu::column_menu(1, &super::file_list::ALL_SHOWN, &super::file_list::DEFAULT_ORDER);
        let rows: Vec<String> = app_menu::groups().iter().flatten().filter(|row| !row.2.is_empty()).map(|row| format!("{} [{}]", row.1, row.2)).collect();
        let state = folder_menu::FolderState { subfolders: Some(false), can_close_tab: true, here: true, ..Default::default() };
        let folder_rows: Vec<String> = folder_menu::groups(&state, true).iter().flatten().filter(|i| !i.shortcut.is_empty()).map(|i| format!("{} [{}]", i.name, i.shortcut)).collect();
        let [back, forward, up] = toolbar::history_hints();
        vec![
            line(menu::entry_menu(&[&folder], false, &[])),
            line(columns),
            line(menu::drives_column_menu(1)),
            line(menu::recycle_menu()),
            line(menu::background_menu(true, Sort::default(), &[])),
            line(shell_menu::entry_menu(shell(), &[&folder], false, true)),
            line(shell_menu::background_menu(shell(), true, Sort::default())),
            lumens.iter().map(|c| format!("{c:?} [{}]", shell_menu::shortcut_for(c).unwrap_or_default())).collect::<Vec<_>>().join(" · "),
            rows.join(" · "),
            folder_rows.join(" · "),
            [Button::SearchTabs].into_iter().chain(Button::ALL).map(|b| format!("{} [{}]", b.hint().0, b.hint().1)).collect::<Vec<_>>().join(" · "),
            [tabs::new_hint(), tabs::close_hint()].join(" · "),
            [back, forward, up, toolbar::bookmark_hint(false), toolbar::bookmark_hint(true), toolbar::edit_path_hint()].join(" · "),
            sidebar::no_bookmarks_text(),
            status_bar::hidden_text(3),
            nothing_to_paste(),
            paste_cancelled(),
            too_many_folders(),
        ]
    }

    #[test]
    fn without_a_keymap_file_every_printed_shortcut_reads_as_before_in_both_languages() {
        assert_eq!(
            printed(),
            [
                "Open [Enter] · Cut [Ctrl+X] · Copy [Ctrl+C] · Copy Path [Ctrl+Shift+C] · Rename [F2] · Move to Trash [Delete] · Delete Permanently [Shift+Delete] · Calculate Size [Alt+R]",
                "Close Column [Middle click] · Size All Columns To Fit [Ctrl+Shift+F]",
                "Size All Columns To Fit [Ctrl+Shift+F]",
                "Delete Permanently [Delete]",
                "Paste [Ctrl+V] · Folder [Ctrl+Shift+N]",
                "Rename [F2] · Copy Path [Ctrl+Shift+C] · Delete Permanently [Shift+Delete] · Calculate Size [Alt+R]",
                "Paste [Ctrl+V]",
                "Cut [Ctrl+X] · Copy [Ctrl+C] · Paste [Ctrl+V] · Trash [Delete] · Rename [F2] · NewFolder [Ctrl+Shift+N]",
                "Go To [Ctrl+L] · Commands [Ctrl+Shift+P] · Options [Ctrl+,]",
                "Toggle Subfolders [Ctrl+E] · Preview Panel [Space] · New Tab [Ctrl+T] · Close Tab [Ctrl+W] · Hidden Files [Ctrl+H]",
                "Search Tabs [Ctrl+Shift+A] · Minimize Window [Alt+M] · Toggle Fullscreen [F11] · Close Window [Alt+F4]",
                "New tab (Ctrl+T) · Close tab (Ctrl+W)",
                "Back (Alt+Left) · Forward (Alt+Right) · Up to the parent folder (Alt+Up) · Add to bookmarks (Ctrl+D) · Remove from bookmarks (Ctrl+D) · Edit the path (Ctrl+L)",
                "Ctrl+D or ☆ adds the folder you are in",
                "(3 hidden, Ctrl+H to show)",
                "Nothing to paste: Ctrl+C or Ctrl+X first",
                "Paste cancelled: press Ctrl+V again",
                "Too many folders to watch: press F5 to refresh",
            ]
        );
        crate::i18n::set(crate::i18n::Lang::Es);
        let spanish = printed();
        crate::i18n::set(crate::i18n::Lang::En);
        assert_eq!(
            spanish,
            [
                "Abrir [Intro] · Cortar [Ctrl+X] · Copiar [Ctrl+C] · Copiar ruta [Ctrl+Shift+C] · Cambiar nombre [F2] · Mover a la papelera [Delete] · Eliminar permanentemente [Shift+Delete] · Calcular tamaño [Alt+R]",
                "Cerrar columna [Clic central] · Ajustar todas las columnas al contenido [Ctrl+Shift+F]",
                "Ajustar todas las columnas al contenido [Ctrl+Shift+F]",
                "Eliminar permanentemente [Delete]",
                "Pegar [Ctrl+V] · Carpeta [Ctrl+Shift+N]",
                "Cambiar nombre [F2] · Copiar ruta [Ctrl+Shift+C] · Eliminar permanentemente [Shift+Delete] · Calcular tamaño [Alt+R]",
                "Pegar [Ctrl+V]",
                "Cut [Ctrl+X] · Copy [Ctrl+C] · Paste [Ctrl+V] · Trash [Delete] · Rename [F2] · NewFolder [Ctrl+Shift+N]",
                "Ir a [Ctrl+L] · Comandos [Ctrl+Shift+P] · Opciones [Ctrl+,]",
                "Mostrar u ocultar subcarpetas [Ctrl+E] · Panel de vista previa [Space] · Nueva pestaña [Ctrl+T] · Cerrar pestaña [Ctrl+W] · Archivos ocultos [Ctrl+H]",
                "Buscar pestañas [Ctrl+Shift+A] · Minimizar ventana [Alt+M] · Alternar pantalla completa [F11] · Cerrar ventana [Alt+F4]",
                "Nueva pestaña (Ctrl+T) · Cerrar pestaña (Ctrl+W)",
                "Atrás (Alt+Left) · Adelante (Alt+Right) · Subir a la carpeta superior (Alt+Up) · Añadir a marcadores (Ctrl+D) · Quitar de marcadores (Ctrl+D) · Editar la ruta (Ctrl+L)",
                "Ctrl+D o ☆ añade la carpeta en la que estás",
                "(3 ocultos, Ctrl+H para mostrar)",
                "No hay nada que pegar: pulsa antes Ctrl+C o Ctrl+X",
                "Pegado cancelado: pulsa Ctrl+V otra vez",
                "Hay demasiadas carpetas que vigilar: pulsa F5 para actualizar",
            ]
        );
    }

    #[test]
    fn every_printed_shortcut_is_the_key_in_use() {
        crate::keymap::set(crate::keymap::Keymap::read(
            "cut = F13\ncopy = F14\ncopy_path = F15\nrename = F16\ntrash = F17\ndelete_forever = F18\ncalculate_size = F19\nfit_columns = F20\npaste = F21\nnew_folder = F22\n\
             focus_path = F23\noptions = F24\ntoggle_subfolders = F25\nnew_tab = F26\nclose_tab = F27\ntoggle_hidden = F28\nsearch_tabs = F29\nminimize = F30\ntoggle_maximize = F31\n\
             back = F32\nforward = F33\nup = F34\ntoggle_bookmark = F35\nreload = Ctrl+F1",
        ).0);
        assert_eq!(
            printed(),
            [
                "Open [Enter] · Cut [F13] · Copy [F14] · Copy Path [F15] · Rename [F16] · Move to Trash [F17] · Delete Permanently [F18] · Calculate Size [F19]",
                "Close Column [Middle click] · Size All Columns To Fit [F20]",
                "Size All Columns To Fit [F20]",
                "Delete Permanently [F17]",
                "Paste [F21] · Folder [F22]",
                "Rename [F16] · Copy Path [F15] · Delete Permanently [F18] · Calculate Size [F19]",
                "Paste [F21]",
                "Cut [F13] · Copy [F14] · Paste [F21] · Trash [F17] · Rename [F16] · NewFolder [F22]",
                "Go To [F23] · Commands [Ctrl+Shift+P] · Options [F24]",
                "Toggle Subfolders [F25] · Preview Panel [Space] · New Tab [F26] · Close Tab [F27] · Hidden Files [F28]",
                "Search Tabs [F29] · Minimize Window [F30] · Toggle Fullscreen [F31] · Close Window [Alt+F4]",
                "New tab (F26) · Close tab (F27)",
                "Back (F32) · Forward (F33) · Up to the parent folder (F34) · Add to bookmarks (F35) · Remove from bookmarks (F35) · Edit the path (F23)",
                "F35 or ☆ adds the folder you are in",
                "(3 hidden, F28 to show)",
                "Nothing to paste: F14 or F13 first",
                "Paste cancelled: press F21 again",
                "Too many folders to watch: press Ctrl+F1 to refresh",
            ]
        );
    }

    /// The defaults with these actions left without a key.
    fn without(ids: &[&str]) {
        let file: String = ids.iter().map(|id| format!("{id} = none\n")).collect();
        crate::keymap::set(crate::keymap::Keymap::read(&file).0);
    }

    #[test]
    fn a_text_whose_action_has_no_key_names_none() {
        without(&crate::keymap::Shortcut::ALL.map(crate::keymap::Shortcut::id));
        let expected = [
            "Open [Enter]",
            "Close Column [Middle click]",
            "",
            "",
            "",
            "",
            "",
            "Cut [] · Copy [] · Paste [] · Trash [] · Rename [] · NewFolder []",
            "Commands [Ctrl+Shift+P]",
            "Preview Panel [Space]",
            "Search Tabs [] · Minimize Window [] · Toggle Fullscreen [] · Close Window [Alt+F4]",
            "New tab · Close tab",
            "Back · Forward · Up to the parent folder · Add to bookmarks · Remove from bookmarks · Edit the path",
            "☆ adds the folder you are in",
            "(3 hidden)",
            "Nothing to paste: copy or cut something first",
            "Paste cancelled: paste again",
            "Too many folders to watch: refresh to read them again",
        ];
        assert_eq!(printed(), expected);
        crate::i18n::set(crate::i18n::Lang::Es);
        let spanish = printed();
        crate::i18n::set(crate::i18n::Lang::En);
        assert_eq!(
            spanish[11..],
            [
                "Nueva pestaña · Cerrar pestaña",
                "Atrás · Adelante · Subir a la carpeta superior · Añadir a marcadores · Quitar de marcadores · Editar la ruta",
                "☆ añade la carpeta en la que estás",
                "(3 ocultos)",
                "No hay nada que pegar: copia o corta algo antes",
                "Pegado cancelado: vuelve a pegar",
                "Hay demasiadas carpetas que vigilar: actualiza para leerlas de nuevo",
            ]
        );
        for (one, key) in [("cut", "Ctrl+C"), ("copy", "Ctrl+X")] {
            without(&[one]);
            assert_eq!(crate::app::nothing_to_paste(), format!("Nothing to paste: {key} first"), "{one} has no key");
        }
    }
}
