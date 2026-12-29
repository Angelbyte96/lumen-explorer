//! The bar above the list: back, forward and up buttons, the saved view
//! lock, the bookmark star, the current path as clickable crumbs
//! ("angelbyte › Descargas"), and the folder menu's ⋮ at the end.
//! Ctrl+L or a click on the empty part turns the crumbs into a text field.

use std::path::{Path, PathBuf};

use eframe::egui;

use crate::folder_views::Scope;
use crate::i18n::tr;
use crate::keymap::{self, Shortcut};
pub use crate::ui::folder_menu::{FolderMenuEvent, FolderState};


pub const BACK: &str = "⏴";
pub const FORWARD: &str = "⏵";
pub const UP: &str = "⏶";
pub const BOOKMARKED: &str = "★";
pub const NOT_BOOKMARKED: &str = "☆";
pub const SEPARATOR: &str = "›";

/// What the buttons can do right now.
pub struct Nav<'a> {
    pub current: &'a Path,
    /// Where the crumbs start inside it: the home folder with Display Compact
    /// Paths on, `None` for every path from the root.
    pub home: Option<&'a Path>,
    /// Display Path Breadcrumbs: the deepest folder visited below `current`,
    /// whose crumbs follow the current one dimmed; `None` with it off.
    pub trail: Option<&'a Path>,
    pub can_back: bool,
    pub can_forward: bool,
    pub bookmarked: bool,
    pub saved_view: SavedView,
    /// The Empty Trash button: shown while the trash is on screen, enabled
    /// while something is in it; `None` elsewhere.
    pub empty_trash: Option<bool>,
    /// What the folder menu's rows show.
    pub folder: FolderState,
}

/// The folder's saved view settings, as the lock's menu shows them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SavedView {
    /// The folder's own rule.
    pub own: Option<Scope>,
    /// The folder above whose rule covers this one, when it has none.
    pub covered_by: Option<PathBuf>,
    /// The view and order shown are already the default.
    pub is_default: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolbarEvent {
    Back,
    Forward,
    Up,
    ToggleBookmark,
    /// A crumb was clicked.
    Go(PathBuf),
    /// Ctrl+L's box: a click on the empty part of the crumb bar.
    EditPath,
    /// The lock's menu: save the view and order shown for this folder (with
    /// its subfolders or not), or forget its rule with `None`.
    SaveView(Option<Scope>),
    /// The lock's menu: the view and order shown become the default.
    SetDefaultView,
    /// Empty Trash: everything in the trash on screen goes for good, after a question.
    EmptyTrash,
    /// A row of the folder menu (the ⋮ at the bar's end).
    Folder(FolderMenuEvent),
}

/// One clickable piece of the path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Crumb {
    pub label: String,
    pub path: PathBuf,
}

/// The crumbs for `path`. Inside the home folder they start at it, named after
/// it; elsewhere they start at the root ("/").
pub fn crumbs(path: &Path, home: Option<&Path>) -> Vec<Crumb> {
    if let Some(label) = crate::places::marker_label(path) {
        return vec![Crumb { label: label.into(), path: path.to_path_buf() }];
    }
    let named = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned());
    let (base, label) = match home {
        Some(home) if path.starts_with(home) && named(home).is_some() => {
            (home.to_path_buf(), named(home).unwrap_or_default())
        }
        _ => {
            // "/" on Unix, "C:\" on Windows.
            let root = path.ancestors().last().unwrap_or(path).to_path_buf();
            let label = root.display().to_string();
            let trimmed = label.trim_end_matches(['/', '\\']);
            let label = if trimmed.is_empty() { label.clone() } else { trimmed.to_owned() };
            (root, label)
        }
    };
    let mut crumbs = vec![Crumb { label, path: base.clone() }];
    let mut at = base.clone();
    for part in path.strip_prefix(&base).into_iter().flat_map(Path::components) {
        at.push(part);
        crumbs.push(Crumb { label: part.as_os_str().to_string_lossy().into_owned(), path: at.clone() });
    }
    crumbs
}

/// The crumbs for `current` followed by those of the folders visited below it
/// on the way to `trail`, and the index of the current folder's crumb. A
/// trail not below `current` adds nothing.
pub fn crumbs_with_trail(current: &Path, home: Option<&Path>, trail: Option<&Path>) -> (Vec<Crumb>, usize) {
    let mut all = crumbs(current, home);
    let at = all.len().saturating_sub(1);
    if crate::places::is_marker(current) {
        return (all, at);
    }
    let mut path = current.to_path_buf();
    for part in trail.and_then(|t| t.strip_prefix(current).ok()).into_iter().flat_map(Path::components) {
        path.push(part);
        all.push(Crumb { label: part.as_os_str().to_string_lossy().into_owned(), path: path.clone() });
    }
    (all, at)
}

/// A tab's trail once it lands on `to`: kept while `to` is on it (the trail's
/// end or a folder above it), else `to` starts a new one.
pub fn trail_after(trail: Option<&Path>, to: &Path) -> PathBuf {
    match trail {
        Some(trail) if trail.starts_with(to) && !crate::places::is_marker(trail) && !crate::places::is_marker(to) => trail.to_path_buf(),
        _ => to.to_path_buf(),
    }
}

/// The hover texts of Back, Forward and Up.
pub(crate) fn history_hints() -> [String; 3] {
    [(tr!("Back"), Shortcut::Back), (tr!("Forward"), Shortcut::Forward), (tr!("Up to the parent folder"), Shortcut::Up)].map(|(text, shortcut)| keymap::with_key(text, shortcut))
}

/// The star's hover text.
pub(crate) fn bookmark_hint(bookmarked: bool) -> String {
    keymap::with_key(if bookmarked { tr!("Remove from bookmarks") } else { tr!("Add to bookmarks") }, Shortcut::ToggleBookmark)
}

/// The hover text of the address bar's empty rest.
pub(crate) fn edit_path_hint() -> String {
    keymap::with_key(tr!("Edit the path"), Shortcut::FocusPath)
}

/// Whether the Up button has a folder to go to from `path`.
fn can_go_up(path: &Path) -> bool {
    path.parent().is_some() && !crate::places::is_marker(path)
}

pub fn show(ui: &mut egui::Ui, nav: &Nav<'_>) -> Option<ToolbarEvent> {
    let mut event = None;
    ui.horizontal(|ui| {
        let [back, forward, up] = history_hints();
        let buttons = [
            (BACK, nav.can_back, back, ToolbarEvent::Back),
            (FORWARD, nav.can_forward, forward, ToolbarEvent::Forward),
            (UP, can_go_up(nav.current), up, ToolbarEvent::Up),
        ];
        for (glyph, enabled, hint, on_click) in buttons {
            let button = egui::Button::new(egui::RichText::new(glyph).size(16.0)).frame(false);
            let button = ui.add_enabled(enabled, button);
            crate::ui::focus_ring(ui, &button);
            if button.on_hover_text(hint).clicked() {
                event = Some(on_click);
            }
        }
        if let Some(chosen) = lock(ui, &nav.saved_view) {
            event = Some(chosen);
        }
        ui.separator();
        let star = if nav.bookmarked { BOOKMARKED } else { NOT_BOOKMARKED };
        let hint = bookmark_hint(nav.bookmarked);
        let star = egui::Button::new(egui::RichText::new(star).size(16.0)).frame(false);
        let star = ui.add(star);
        crate::ui::focus_ring(ui, &star);
        if star.on_hover_text(hint).clicked() {
            event = Some(ToolbarEvent::ToggleBookmark);
        }
        ui.separator();
        let Some(enabled) = nav.empty_trash else {
            // The crumbs, then the folder menu's ⋮ at the right end: in that
            // order, so Tab reaches the ⋮ after the address bar.
            let menu = ui.spacing().interact_size.y + 4.0 + ui.spacing().item_spacing.x;
            let size = egui::vec2((ui.available_width() - menu).max(0.0), ui.spacing().interact_size.y);
            ui.allocate_ui_with_layout(size, egui::Layout::left_to_right(egui::Align::Center), |ui| {
                if let Some(go) = crumb_bar(ui, nav) {
                    event = Some(go);
                }
            });
            if let Some(chosen) = crate::ui::folder_menu::show(ui, &nav.folder, cfg!(windows)) {
                event = Some(ToolbarEvent::Folder(chosen));
            }
            return;
        };
        // The ⋮ and Empty Trash at the right end; the crumbs take what is left of the bar.
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if let Some(chosen) = crate::ui::folder_menu::show(ui, &nav.folder, cfg!(windows)) {
                event = Some(ToolbarEvent::Folder(chosen));
            }
            let button = ui.add_enabled(enabled, egui::Button::new(tr!("Empty Trash")));
            crate::ui::focus_ring(ui, &button);
            let button = button.on_disabled_hover_text(tr!("The trash is empty"));
            if button.on_hover_text(tr!("Delete everything in the trash for good")).clicked() {
                event = Some(ToolbarEvent::EmptyTrash);
            }
            ui.separator();
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                if let Some(go) = crumb_bar(ui, nav) {
                    event = Some(go);
                }
            });
        });
    });
    event
}

pub(crate) fn lock_id() -> egui::Id {
    egui::Id::new("lumen_saved_view_lock")
}

/// The lock's menu, as `Popup::menu` names it.
fn lock_menu_id() -> egui::Id {
    lock_id().with("popup")
}

/// Whether the lock's menu is open.
pub fn lock_menu_open(ctx: &egui::Context) -> bool {
    egui::Popup::is_id_open(ctx, lock_menu_id())
}

/// Closes the lock's menu on Escape and uses that Escape up; false when the
/// menu was closed. Runs before the app reads its keys, which may drop an
/// Escape that moved the focus.
pub fn close_lock_menu_on_escape(ctx: &egui::Context) -> bool {
    if !lock_menu_open(ctx) || !ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        return false;
    }
    egui::Popup::close_id(ctx, lock_menu_id());
    true
}

/// The lock: bright while a saved rule covers the folder; a click opens
/// "Saved view settings".
fn lock(ui: &mut egui::Ui, saved: &SavedView) -> Option<ToolbarEvent> {
    let side = ui.spacing().interact_size.y;
    let (_, rect) = ui.allocate_space(egui::vec2(side, side));
    // A fixed id: the app closes the menu on Escape by it.
    let button = ui.interact(rect, lock_id(), egui::Sense::click());
    let saved_here = saved.own.is_some() || saved.covered_by.is_some();
    let color = if saved_here || button.hovered() { ui.visuals().strong_text_color() } else { ui.visuals().weak_text_color() };
    crate::ui::icons::paint_lock(ui.painter(), rect.shrink(side * 0.15), color);
    crate::ui::focus_ring(ui, &button);
    let button = button.on_hover_text(tr!("Saved view settings"));
    let mut chosen = None;
    // Tab took the focus out of the lock and its menu: nothing else closes it.
    let ctx = ui.ctx().clone();
    let menu_layer = egui::LayerId::new(egui::Order::Foreground, lock_menu_id());
    let outside = ctx
        .memory(|m| m.focused())
        .filter(|&id| id != lock_id())
        .is_some_and(|id| ctx.read_response(id).is_none_or(|focused| focused.layer_id != menu_layer));
    if outside && lock_menu_open(&ctx) {
        egui::Popup::close_id(&ctx, lock_menu_id());
    }
    egui::Popup::menu(&button).show(|ui| {
        ui.label(egui::RichText::new(tr!("Saved view settings")).strong());
        if let Some(above) = &saved.covered_by {
            let name = above.file_name().map_or_else(|| above.display().to_string(), |n| n.to_string_lossy().into_owned());
            ui.weak(tr!("Saved with {0} and its subfolders", name));
        }
        let choices = [(None, tr!("None")), (Some(Scope::Folder), tr!("This folder")), (Some(Scope::Tree), tr!("This folder and subfolders"))];
        for (scope, label) in choices {
            if ui.radio(saved.own == scope, label).clicked() {
                chosen = Some(ToolbarEvent::SaveView(scope));
            }
        }
        ui.separator();
        let set = ui.add_enabled(!saved.is_default, egui::Button::new(tr!("Set as default")));
        if set.on_disabled_hover_text(tr!("The view and order shown are the default")).clicked() {
            chosen = Some(ToolbarEvent::SetDefaultView);
        }
    });
    chosen
}

/// The crumbs, kept scrolled to the end so the current folder is always visible.
fn crumb_bar(ui: &mut egui::Ui, nav: &Nav<'_>) -> Option<ToolbarEvent> {
    let mut event = None;
    let height = ui.spacing().interact_size.y;
    let (crumbs, current) = crumbs_with_trail(nav.current, nav.home, nav.trail);
    egui::ScrollArea::horizontal()
        .stick_to_right(true)
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                for (i, crumb) in crumbs.iter().enumerate() {
                    if i > 0 {
                        ui.weak(SEPARATOR);
                    }
                    let text = egui::RichText::new(&crumb.label);
                    // The current folder bold, the visited ones below it dimmed.
                    let text = match i.cmp(&current) {
                        std::cmp::Ordering::Less => text,
                        std::cmp::Ordering::Equal => text.strong(),
                        std::cmp::Ordering::Greater => text.weak(),
                    };
                    let hint = crumb.path.display().to_string();
                    // Not Tab stops: the bar is one, and Enter edits the path.
                    let button = egui::Button::new(text).frame(false).sense(egui::Sense::CLICK);
                    if ui.add(button).on_hover_text(hint).clicked() {
                        event = Some(ToolbarEvent::Go(crumb.path.clone()));
                    }
                }
                // The empty rest of the bar edits the path, like Ctrl+L.
                let rest = egui::vec2(ui.available_width().max(40.0), height);
                let response = ui.allocate_response(rest, egui::Sense::click());
                crate::ui::focus_ring(ui, &response);
                if response.on_hover_text(edit_path_hint()).clicked() {
                    event = Some(ToolbarEvent::EditPath);
                }
            });
        });
    event
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(path: &str, home: Option<&str>) -> Vec<(String, PathBuf)> {
        crumbs(Path::new(path), home.map(Path::new))
            .into_iter()
            .map(|c| (c.label, c.path))
            .collect()
    }

    fn c(label: &str, path: &str) -> (String, PathBuf) {
        (label.into(), PathBuf::from(path))
    }

    #[test]
    fn this_pc_is_one_crumb_with_no_parent_to_go_up_to() {
        let pc = crate::places::this_pc();
        assert_eq!(labels("This PC", Some("/home/u")), [c("This PC", "This PC")]);
        assert_eq!(crumbs(&pc, None).len(), 1);
        assert!(!can_go_up(&pc));
        assert!(can_go_up(Path::new("/home/u")));
        assert!(!can_go_up(Path::new("/")), "the root has none");
    }

    #[test]
    fn the_recycle_bin_is_one_crumb_with_no_parent_to_go_up_to() {
        let bin = crate::places::recycle_bin();
        assert_eq!(labels("Recycle Bin", Some("/home/u")), [c("Recycle Bin", "Recycle Bin")]);
        assert_eq!(crumbs(&bin, None).len(), 1);
        assert!(!can_go_up(&bin));
    }

    #[test]
    fn a_click_on_the_empty_crumb_bar_opens_the_path_box() {
        use crate::ui::testing::{click, frame};
        let ctx = egui::Context::default();
        let nav = Nav {
            current: Path::new("/home/u/Descargas"),
            home: Some(Path::new("/home/u")),
            trail: None,
            can_back: false,
            can_forward: false,
            bookmarked: false,
            saved_view: SavedView::default(),
            empty_trash: None,
            folder: FolderState::default(),
        };
        frame(&ctx, vec![], |ui| show(ui, &nav));
        assert_eq!(click(&ctx, egui::pos2(700.0, 18.0), |ui| show(ui, &nav)), Some(ToolbarEvent::EditPath));
    }

    #[test]
    fn the_empty_trash_button_shows_only_on_the_trash_and_clicks_only_while_something_is_in_it() {
        use crate::ui::testing::{click, run};
        let trash = Path::new("/home/u/.local/share/Trash/files");
        let nav = |empty_trash| Nav {
            current: trash,
            home: Some(Path::new("/home/u")),
            trail: None,
            can_back: false,
            can_forward: false,
            bookmarked: false,
            saved_view: SavedView::default(),
            empty_trash,
            folder: FolderState::default(),
        };
        let button = |shapes: &[egui::epaint::ClippedShape]| {
            shapes.iter().find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == "Empty Trash" => Some(t.galley.rect.translate(t.pos.to_vec2())),
                _ => None,
            })
        };
        let ctx = egui::Context::default();
        let (_, shapes) = run(&ctx, vec![], |ui| show(ui, &nav(None)));
        assert_eq!(button(&shapes), None, "not on the trash: no button");

        let ctx = egui::Context::default();
        let (_, shapes) = run(&ctx, vec![], |ui| show(ui, &nav(Some(true))));
        let at = button(&shapes).expect("on the trash: the button");
        assert!(at.left() > 600.0, "at the right end of the bar: {at:?}");
        assert_eq!(click(&ctx, at.center(), |ui| show(ui, &nav(Some(true)))), Some(ToolbarEvent::EmptyTrash));
        let crumb = egui::pos2(at.left() - 30.0, at.center().y);
        assert_eq!(click(&ctx, crumb, |ui| show(ui, &nav(Some(true)))), Some(ToolbarEvent::EditPath), "the crumb bar still takes the rest");

        let ctx = egui::Context::default();
        let (_, shapes) = run(&ctx, vec![], |ui| show(ui, &nav(Some(false))));
        let at = button(&shapes).expect("an empty trash still shows it");
        assert_eq!(click(&ctx, at.center(), |ui| show(ui, &nav(Some(false)))), None, "disabled while the trash is empty");
    }

    #[test]
    fn the_folder_menu_button_ends_the_bar_right_of_the_crumbs_and_of_empty_trash() {
        use crate::ui::testing::{click, frame, run};
        let menu = |ctx: &egui::Context| ctx.read_response(crate::ui::folder_menu::button_id()).expect("⋮ drawn").rect;
        let ctx = egui::Context::default();
        let nav = nav_with(SavedView::default());
        frame(&ctx, vec![], |ui| show(ui, &nav));
        let button = menu(&ctx);
        assert!(button.right() > 780.0, "at the right end of the bar: {button:?}");
        let crumb = egui::pos2(button.left() - 30.0, button.center().y);
        assert_eq!(click(&ctx, crumb, |ui| show(ui, &nav)), Some(ToolbarEvent::EditPath), "the crumb bar takes the rest, left of it");

        let ctx = egui::Context::default();
        let trash = Nav { current: Path::new("/home/u/.local/share/Trash/files"), empty_trash: Some(true), ..nav_with(SavedView::default()) };
        let (_, shapes) = run(&ctx, vec![], |ui| show(ui, &trash));
        let empty = shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == "Empty Trash" => Some(t.galley.rect.translate(t.pos.to_vec2())),
                _ => None,
            })
            .expect("Empty Trash drawn");
        assert!(menu(&ctx).left() > empty.right(), "⋮ right of Empty Trash");
    }

    #[test]
    fn a_row_of_the_folder_menu_is_a_toolbar_event() {
        let ctx = egui::Context::default();
        let nav = Nav { folder: FolderState { subfolders: Some(false), can_close_tab: true, ..FolderState::default() }, ..nav_with(SavedView::default()) };
        bar(&ctx, &nav, vec![]);
        let button = ctx.read_response(crate::ui::folder_menu::button_id()).expect("⋮ drawn").rect;
        assert_eq!(bar(&ctx, &nav, pointer_click(button.center())).0, None, "opening chooses nothing");
        let (_, texts) = bar(&ctx, &nav, vec![]);
        let (event, _) = bar(&ctx, &nav, pointer_click(at(&texts, "Hidden Files").center()));
        assert_eq!(event, Some(ToolbarEvent::Folder(FolderMenuEvent::ToggleHidden)));
    }

    #[test]
    fn inside_home_the_crumbs_start_at_it() {
        assert_eq!(
            labels("/home/u/Descargas/fotos", Some("/home/u")),
            [c("u", "/home/u"), c("Descargas", "/home/u/Descargas"), c("fotos", "/home/u/Descargas/fotos")]
        );
        assert_eq!(labels("/home/u", Some("/home/u")), [c("u", "/home/u")]);
    }

    #[test]
    fn outside_home_the_crumbs_start_at_the_root() {
        assert_eq!(labels("/usr/bin", Some("/home/u")), [c("/", "/"), c("usr", "/usr"), c("bin", "/usr/bin")]);
        assert_eq!(labels("/home", Some("/home/u")), [c("/", "/"), c("home", "/home")]);
        assert_eq!(labels("/home/user2", Some("/home/u")), [c("/", "/"), c("home", "/home"), c("user2", "/home/user2")]);
        assert_eq!(labels("/", Some("/home/u")), [c("/", "/")]);
        assert_eq!(labels("/srv", None), [c("/", "/"), c("srv", "/srv")]);
    }

    #[test]
    fn without_compact_paths_a_folder_in_home_starts_at_the_root() {
        assert_eq!(
            labels("/home/u/Descargas", None),
            [c("/", "/"), c("home", "/home"), c("u", "/home/u"), c("Descargas", "/home/u/Descargas")]
        );
        let ctx = egui::Context::default();
        let nav = Nav { current: Path::new("/home/u/Descargas"), home: None, ..nav_with(SavedView::default()) };
        bar(&ctx, &nav, vec![]);
        let (_, texts) = bar(&ctx, &nav, vec![]);
        assert!(at(&texts, "home").left() < at(&texts, "u").left(), "the full path is painted: {texts:?}");
    }

    #[test]
    fn the_trail_is_kept_while_on_it_and_replaced_off_it() {
        let p = PathBuf::from;
        let trail = p("/home/u/a/b/c");
        assert_eq!(trail_after(Some(&trail), Path::new("/home/u/a")), trail, "up two levels: kept");
        assert_eq!(trail_after(Some(&trail), Path::new("/home/u/a/b/c")), trail, "back at its end: kept");
        assert_eq!(trail_after(Some(&trail), Path::new("/")), trail, "up to the root: kept");
        assert_eq!(trail_after(Some(&trail), Path::new("/home/u/a/x")), p("/home/u/a/x"), "another subfolder: replaced");
        assert_eq!(trail_after(Some(&trail), Path::new("/home/u/a/b/c/d")), p("/home/u/a/b/c/d"), "deeper: it grows");
        assert_eq!(trail_after(Some(&trail), Path::new("/srv")), p("/srv"), "elsewhere: replaced");
        assert_eq!(trail_after(Some(&trail), Path::new("/home/u/a/bc")), p("/home/u/a/bc"), "a sibling sharing a prefix is off it");
        assert_eq!(trail_after(None, Path::new("/home/u")), p("/home/u"), "a new tab starts its own");
        let pc = crate::places::this_pc();
        assert_eq!(trail_after(Some(&trail), &pc), pc, "This PC: replaced");
        assert_eq!(trail_after(Some(&pc), Path::new("/home/u")), p("/home/u"), "out of This PC: replaced");
    }

    #[test]
    fn the_trail_below_the_current_folder_follows_its_crumbs() {
        let home = Some(Path::new("/home/u"));
        let shown = |current: &str, trail: Option<&str>| {
            let (crumbs, at) = crumbs_with_trail(Path::new(current), home, trail.map(Path::new));
            (crumbs.into_iter().map(|c| (c.label, c.path)).collect::<Vec<_>>(), at)
        };
        let (crumbs, at) = shown("/home/u/a", Some("/home/u/a/b/c"));
        assert_eq!(crumbs, [c("u", "/home/u"), c("a", "/home/u/a"), c("b", "/home/u/a/b"), c("c", "/home/u/a/b/c")]);
        assert_eq!(at, 1, "a is the current folder");
        assert_eq!(shown("/home/u/a", None), (vec![c("u", "/home/u"), c("a", "/home/u/a")], 1), "breadcrumbs off: no trail");
        assert_eq!(shown("/home/u/a", Some("/home/u/a")).0.len(), 2, "at the trail's end: nothing more");
        assert_eq!(shown("/home/u/a", Some("/srv/x")).0.len(), 2, "a trail off the current folder shows nothing");
        let (crumbs, at) = crumbs_with_trail(Path::new("/home"), home, Some(Path::new("/home/u/a")));
        let crumbs: Vec<_> = crumbs.into_iter().map(|c| (c.label, c.path)).collect();
        assert_eq!(crumbs, [c("/", "/"), c("home", "/home"), c("u", "/home/u"), c("a", "/home/u/a")], "above home: from the root");
        assert_eq!(at, 1);
    }

    #[test]
    fn the_visited_crumbs_are_dimmed_after_the_bold_current_one_and_a_click_goes_there() {
        let ctx = egui::Context::default();
        let nav = Nav { current: Path::new("/home/u/a"), trail: Some(Path::new("/home/u/a/b/c")), ..nav_with(SavedView::default()) };
        bar(&ctx, &nav, vec![]);
        let input = egui::RawInput { screen_rect: Some(crate::ui::testing::SCREEN), ..Default::default() };
        let output = ctx.run_ui(input, |root| {
            egui::Panel::top("toolbar").show(root, |ui| show(ui, &nav));
        });
        let visuals = ctx.global_style().visuals.clone();
        let ink = |text: &str| {
            output.shapes.iter().find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == text => Some(t.galley.job.sections[0].format.color),
                _ => None,
            })
            .unwrap_or_else(|| panic!("{text:?} not painted"))
        };
        assert_eq!(ink("a"), visuals.strong_text_color(), "the current folder is bold");
        assert_eq!(ink("b"), visuals.weak_text_color(), "visited: dimmed");
        assert_eq!(ink("c"), visuals.weak_text_color(), "visited: dimmed");
        assert_ne!(ink("u"), visuals.weak_text_color(), "above the current folder: as before");
        let (_, texts) = bar(&ctx, &nav, vec![]);
        let (event, _) = bar(&ctx, &nav, pointer_click(at(&texts, "c").center()));
        assert_eq!(event, Some(ToolbarEvent::Go(PathBuf::from("/home/u/a/b/c"))));
    }

    /// Events and shapes of one frame of the tab bar and the toolbar, drawn
    /// in the window's order.
    #[derive(Debug, PartialEq)]
    enum Pressed {
        Tab(crate::ui::tabs::TabEvent),
        Bar(ToolbarEvent),
    }

    fn window(ctx: &egui::Context, nav: &Nav<'_>, events: Vec<egui::Event>) -> (Option<Pressed>, Vec<egui::epaint::ClippedShape>) {
        let labels = ["a".to_string(), "b".to_string()];
        let mut pressed = None;
        let input = egui::RawInput { events, screen_rect: Some(crate::ui::testing::SCREEN), ..Default::default() };
        let mut output = ctx.run_ui(input, |root| {
            egui::Panel::top("tabs").show(root, |ui| {
                if let Some(e) = crate::ui::tabs::show(ui, &labels, 0) {
                    pressed = Some(Pressed::Tab(e));
                }
            });
            egui::Panel::top("toolbar").show(root, |ui| {
                if let Some(e) = show(ui, nav) {
                    pressed = Some(Pressed::Bar(e));
                }
            });
        });
        output.textures_delta.clear();
        (pressed, output.shapes)
    }

    fn key(key: egui::Key, pressed: bool, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }
    }

    /// Presses and releases `k`; returns what was pressed and the shapes drawn meanwhile.
    fn tap(ctx: &egui::Context, nav: &Nav<'_>, k: egui::Key, modifiers: egui::Modifiers) -> (Option<Pressed>, Vec<egui::epaint::ClippedShape>) {
        let down = window(ctx, nav, vec![key(k, true, modifiers)]);
        let up = window(ctx, nav, vec![key(k, false, modifiers)]);
        (down.0.or(up.0), up.1)
    }

    fn rings(ctx: &egui::Context, shapes: &[egui::epaint::ClippedShape]) -> usize {
        let ring = ctx.global_style().visuals.selection.stroke.color;
        shapes.iter().filter(|s| matches!(&s.shape, egui::Shape::Rect(r) if r.stroke.width > 0.0 && r.stroke.color == ring)).count()
    }

    #[test]
    fn tab_walks_the_tabs_then_the_toolbar_and_enter_or_space_presses_each() {
        use crate::ui::tabs::TabEvent;
        let ctx = egui::Context::default();
        let nav = Nav {
            current: Path::new("/home/u/Descargas"),
            home: Some(Path::new("/home/u")),
            trail: None,
            can_back: true,
            can_forward: true,
            bookmarked: false,
            saved_view: SavedView::default(),
            empty_trash: None,
            folder: FolderState { subfolders: Some(false), ..FolderState::default() },
        };
        let (_, shapes) = window(&ctx, &nav, vec![]);
        assert_eq!(rings(&ctx, &shapes), 0, "no ring before Tab");
        let stops = [
            Pressed::Tab(TabEvent::Select(0)),
            Pressed::Tab(TabEvent::Select(1)),
            Pressed::Tab(TabEvent::New),
            Pressed::Bar(ToolbarEvent::Back),
            Pressed::Bar(ToolbarEvent::Forward),
            Pressed::Bar(ToolbarEvent::Up),
            // The lock, which opens a menu instead.
            Pressed::Bar(ToolbarEvent::SaveView(None)),
            Pressed::Bar(ToolbarEvent::ToggleBookmark),
            Pressed::Bar(ToolbarEvent::EditPath),
            // The folder menu's ⋮, which opens a menu instead.
            Pressed::Bar(ToolbarEvent::Folder(FolderMenuEvent::ToggleSubfolders)),
        ];
        for (n, stop) in stops.into_iter().enumerate() {
            let (pressed, shapes) = tap(&ctx, &nav, egui::Key::Tab, egui::Modifiers::NONE);
            assert_eq!(pressed, None, "Tab only moves the focus");
            assert_eq!(rings(&ctx, &shapes), 1, "one ring on stop {n}");
            let key = if n % 2 == 0 { egui::Key::Enter } else { egui::Key::Space };
            if stop == Pressed::Bar(ToolbarEvent::SaveView(None)) {
                continue; // The lock opens its menu: see the next test.
            }
            if let Pressed::Bar(ToolbarEvent::Folder(_)) = stop {
                // Enter opens the menu on its first row, and Enter again runs it.
                assert_eq!(tap(&ctx, &nav, egui::Key::Enter, egui::Modifiers::NONE).0, None, "opening chooses nothing");
                assert!(crate::ui::folder_menu::is_open(&ctx));
                window(&ctx, &nav, vec![]);
                window(&ctx, &nav, vec![]);
                assert_eq!(tap(&ctx, &nav, egui::Key::Enter, egui::Modifiers::NONE).0, Some(stop), "Enter runs its first row");
                continue;
            }
            assert_eq!(tap(&ctx, &nav, key, egui::Modifiers::NONE).0, Some(stop), "{key:?} on stop {n}");
        }
        // Past the ⋮ it starts again; Shift+Tab goes back.
        ctx.memory_mut(|m| m.request_focus(crate::ui::folder_menu::button_id()));
        window(&ctx, &nav, vec![]);
        tap(&ctx, &nav, egui::Key::Tab, egui::Modifiers::NONE);
        assert_eq!(tap(&ctx, &nav, egui::Key::Enter, egui::Modifiers::NONE).0, Some(Pressed::Tab(TabEvent::Select(0))));
        tap(&ctx, &nav, egui::Key::Tab, egui::Modifiers::SHIFT);
        window(&ctx, &nav, vec![]);
        assert_eq!(tap(&ctx, &nav, egui::Key::Space, egui::Modifiers::NONE).0, None, "the ⋮: its menu opens");
        assert!(crate::ui::folder_menu::is_open(&ctx));
    }
    #[test]
    fn enter_or_space_on_the_lock_opens_its_menu_and_escape_closes_it() {
        let ctx = egui::Context::default();
        let nav = Nav { can_back: true, can_forward: true, ..nav_with(SavedView::default()) };
        let menu_open = |shapes: &[egui::epaint::ClippedShape]| shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == "Saved view settings"));
        for key in [egui::Key::Enter, egui::Key::Space] {
            window(&ctx, &nav, vec![]);
            // Three tab stops, then back, forward, up: the lock is the seventh.
            for _ in 0..7 {
                tap(&ctx, &nav, egui::Key::Tab, egui::Modifiers::NONE);
            }
            let (pressed, shapes) = tap(&ctx, &nav, key, egui::Modifiers::NONE);
            assert_eq!(pressed, None, "{key:?} on the lock chooses nothing");
            assert!(menu_open(&shapes), "{key:?} on the lock opens its menu");
            let (_, shapes) = tap(&ctx, &nav, egui::Key::Escape, egui::Modifiers::NONE);
            assert!(!menu_open(&shapes), "Escape closes it");
        }
    }

    #[test]
    fn tab_out_of_the_lock_menu_closes_it() {
        let ctx = egui::Context::default();
        let nav = Nav { can_back: true, can_forward: true, ..nav_with(SavedView::default()) };
        let menu_open = |shapes: &[egui::epaint::ClippedShape]| shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == "Saved view settings"));
        window(&ctx, &nav, vec![]);
        for _ in 0..7 {
            tap(&ctx, &nav, egui::Key::Tab, egui::Modifiers::NONE);
        }
        assert!(menu_open(&tap(&ctx, &nav, egui::Key::Enter, egui::Modifiers::NONE).1));
        // The menu itself, None, This folder, This folder and subfolders, Set as default, then the star.
        let mut open_on = Vec::new();
        for _ in 0..6 {
            let (_, shapes) = tap(&ctx, &nav, egui::Key::Tab, egui::Modifiers::NONE);
            open_on.push(menu_open(&shapes));
        }
        assert!(open_on[..5].iter().all(|open| *open), "moving inside the menu keeps it open: {open_on:?}");
        assert!(!open_on[5], "the focus left the menu, so it closed: {open_on:?}");
        assert_eq!(tap(&ctx, &nav, egui::Key::Enter, egui::Modifiers::NONE).0, Some(Pressed::Bar(ToolbarEvent::ToggleBookmark)), "the star has the focus");
    }

    #[test]
    fn a_click_opens_the_lock_menu_even_while_another_widget_has_the_focus() {
        let ctx = egui::Context::default();
        let nav = Nav { can_back: true, can_forward: true, ..nav_with(SavedView::default()) };
        let menu_open = |shapes: &[egui::epaint::ClippedShape]| shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == "Saved view settings"));
        window(&ctx, &nav, vec![]);
        // Three tab stops, back, forward, up, the lock: the star is the eighth.
        for _ in 0..8 {
            tap(&ctx, &nav, egui::Key::Tab, egui::Modifiers::NONE);
        }
        let lock = ctx.read_response(lock_id()).expect("the lock was drawn").rect.center();
        let star = ctx.memory(|m| m.focused());
        assert!(star.is_some_and(|id| id != lock_id()), "another widget has the focus");
        window(&ctx, &nav, pointer_click(lock));
        for frame in 0..3 {
            assert!(menu_open(&window(&ctx, &nav, vec![]).1), "still open on frame {frame}");
        }
    }

    #[test]
    fn escape_closes_the_lock_menu_before_the_app_reads_it() {
        let ctx = egui::Context::default();
        let nav = nav_with(SavedView::default());
        let (_, texts) = bar(&ctx, &nav, vec![]);
        bar(&ctx, &nav, pointer_click(at(&texts, LOCK).center()));
        assert!(lock_menu_open(&ctx));
        let escape = |pressed| egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
        let input = egui::RawInput { events: vec![escape(true)], screen_rect: Some(crate::ui::testing::SCREEN), ..Default::default() };
        let mut left_for_the_app = true;
        let _ = ctx.run_ui(input, |root| {
            assert!(close_lock_menu_on_escape(root.ctx()), "it was open");
            left_for_the_app = root.ctx().input(|i| i.key_pressed(egui::Key::Escape));
        });
        assert!(!left_for_the_app, "that Escape is used up: it does not also unselect");
        assert!(!lock_menu_open(&ctx));
        let input = egui::RawInput { events: vec![escape(true)], screen_rect: Some(crate::ui::testing::SCREEN), ..Default::default() };
        let _ = ctx.run_ui(input, |root| {
            assert!(!close_lock_menu_on_escape(root.ctx()), "closed: nothing to do");
            left_for_the_app = root.ctx().input(|i| i.key_pressed(egui::Key::Escape));
        });
        assert!(left_for_the_app, "with the menu closed Escape is the app's");
    }

    fn nav_with(saved_view: SavedView) -> Nav<'static> {
        Nav { current: Path::new("/home/u/Fotos"), home: Some(Path::new("/home/u")), trail: None, can_back: false, can_forward: false, bookmarked: false, saved_view, empty_trash: None, folder: FolderState::default() }
    }

    /// One frame of the bar with `events`; what it returned and the texts painted.
    fn bar(ctx: &egui::Context, nav: &Nav<'_>, events: Vec<egui::Event>) -> (Option<ToolbarEvent>, Vec<(String, egui::Rect)>) {
        let input = egui::RawInput { events, screen_rect: Some(crate::ui::testing::SCREEN), ..Default::default() };
        let mut event = None;
        let mut output = ctx.run_ui(input, |root| {
            egui::Panel::top("toolbar").show(root, |ui| event = show(ui, nav));
        });
        output.textures_delta.clear();
        let texts = output
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) => Some((t.galley.text().to_owned(), t.galley.rect.translate(t.pos.to_vec2()))),
                // The lock is drawn: its body stands for it.
                egui::Shape::Rect(r) if r.corner_radius == egui::CornerRadius::same(crate::ui::icons::LOCK_ROUNDING) && r.fill.a() > 0 => {
                    Some((LOCK.to_owned(), r.rect))
                }
                _ => None,
            })
            .collect();
        (event, texts)
    }

    /// The name tests give the drawn lock among the painted texts.
    const LOCK: &str = "<lock>";

    fn pointer_click(pos: egui::Pos2) -> Vec<egui::Event> {
        let button = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        vec![egui::Event::PointerMoved(pos), button(true), button(false)]
    }

    fn at(texts: &[(String, egui::Rect)], text: &str) -> egui::Rect {
        texts.iter().find(|(t, _)| t == text).map(|(_, r)| *r).unwrap_or_else(|| panic!("{text:?} not painted: {texts:?}"))
    }

    /// Clicks the lock, then `choice` in its menu; returns what the bar said.
    fn choose(saved: SavedView, choice: &str) -> (Option<ToolbarEvent>, Vec<(String, egui::Rect)>) {
        let ctx = egui::Context::default();
        let nav = nav_with(saved);
        let (_, texts) = bar(&ctx, &nav, vec![]);
        let lock = at(&texts, LOCK);
        assert_eq!(bar(&ctx, &nav, pointer_click(lock.center())).0, None, "opening chooses nothing");
        let (_, menu) = bar(&ctx, &nav, vec![]);
        let item = at(&menu, choice);
        let (event, _) = bar(&ctx, &nav, pointer_click(item.center()));
        (event, menu)
    }

    #[test]
    fn the_lock_sits_after_up_and_opens_saved_view_settings() {
        let ctx = egui::Context::default();
        let nav = nav_with(SavedView::default());
        let (_, texts) = bar(&ctx, &nav, vec![]);
        assert!(at(&texts, LOCK).left() > at(&texts, UP).right(), "after the up arrow");
        assert!(at(&texts, LOCK).right() < at(&texts, NOT_BOOKMARKED).left(), "before the star");
        let (_, menu) = choose(SavedView::default(), "None");
        let items = ["Saved view settings", "None", "This folder", "This folder and subfolders", "Set as default"];
        let tops: Vec<f32> = items.iter().map(|item| at(&menu, item).top()).collect();
        assert!(tops.windows(2).all(|w| w[0] < w[1]), "top to bottom in this order: {tops:?}");
    }

    #[test]
    fn each_choice_of_the_lock_menu_is_an_event() {
        assert_eq!(choose(SavedView::default(), "This folder").0, Some(ToolbarEvent::SaveView(Some(Scope::Folder))));
        assert_eq!(choose(SavedView::default(), "This folder and subfolders").0, Some(ToolbarEvent::SaveView(Some(Scope::Tree))));
        let own = SavedView { own: Some(Scope::Folder), ..SavedView::default() };
        assert_eq!(choose(own, "None").0, Some(ToolbarEvent::SaveView(None)));
        assert_eq!(choose(SavedView::default(), "Set as default").0, Some(ToolbarEvent::SetDefaultView));
    }

    #[test]
    fn set_as_default_is_greyed_while_the_view_is_already_the_default() {
        let already = SavedView { is_default: true, ..SavedView::default() };
        assert_eq!(choose(already, "Set as default").0, None);
    }

    #[test]
    fn a_folder_covered_from_above_names_that_folder_in_the_menu() {
        let covered = SavedView { covered_by: Some(PathBuf::from("/home/u")), ..SavedView::default() };
        let (_, menu) = choose(covered, "None");
        at(&menu, "Saved with u and its subfolders");
    }
}
