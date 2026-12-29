//! The tab bar, which is also the window's title bar (see `caption`): one tab
//! per open folder, a × to close each (when there is more than one) and a +
//! for a new one. The tabs take only their own width; the empty space after
//! them is left to the bar, which moves the window.

use std::path::{Path, PathBuf};

use eframe::egui;

use crate::i18n::tr;
use crate::keymap::{self, Shortcut};


#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TabEvent {
    Select(usize),
    Close(usize),
    New,
}

/// A tab's title: the folder's name, or the whole path for the root.
pub fn tab_label(path: &Path) -> String {
    path.file_name()
        .map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned())
}

/// Each tab's own id; its whole area is clickable.
pub fn tab_id(index: usize) -> egui::Id {
    egui::Id::new(("lumen_tab", index))
}

/// The id of the + that opens a new tab.
pub fn new_id() -> egui::Id {
    egui::Id::new("lumen_tab_new")
}

/// The id of a tab's ×.
pub fn close_id(index: usize) -> egui::Id {
    egui::Id::new(("lumen_tab_close", index))
}

/// How much of the strong text colour lights up behind a hovered × or +: enough
/// to show on a plain tab and on the lit active one.
pub const ICON_HOVER_OPACITY: f32 = 0.2;

/// The fill behind the × or the + under the pointer.
pub fn icon_hover(visuals: &egui::Visuals) -> egui::Color32 {
    visuals.strong_text_color().gamma_multiply(ICON_HOVER_OPACITY)
}

/// The ×: a square as tall as a line of text, with a known id. Under the
/// pointer a rounded fill lights up behind it and its strokes turn strong; on
/// the active tab they read in [`on_picked`](crate::ui::theme::on_picked), as
/// its name.
fn close_button(ui: &mut egui::Ui, index: usize, active: bool) -> egui::Response {
    let side = ui.text_style_height(&egui::TextStyle::Body);
    let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(side), egui::Sense::hover());
    // Not a Tab stop: Ctrl+W closes the tab with the keyboard.
    let response = ui.interact(rect, close_id(index), egui::Sense::CLICK);
    let visuals = ui.visuals();
    if response.hovered() {
        ui.painter().rect_filled(rect, 3, icon_hover(visuals));
    }
    let color = if active || response.hovered() { crate::ui::theme::on_picked(visuals) } else { visuals.text_color() };
    crate::ui::icons::paint_tab_close(ui.painter(), rect, color);
    response
}

/// The +: a square as tall as a tab, with a known id, its icon the size of
/// the tabs' ×. Under the pointer a rounded fill lights up behind it and its
/// strokes turn strong. A Tab stop, with the focus ring.
fn new_button(ui: &mut egui::Ui) -> egui::Response {
    let line = ui.text_style_height(&egui::TextStyle::Body);
    let side = line + f32::from(TAB_MARGIN.top + TAB_MARGIN.bottom);
    let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(side), egui::Sense::hover());
    let response = ui.interact(rect, new_id(), egui::Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, new_hint()));
    let visuals = ui.visuals();
    if response.hovered() {
        ui.painter().rect_filled(rect, 4, icon_hover(visuals));
    }
    let color = if response.hovered() { visuals.strong_text_color() } else { visuals.text_color() };
    crate::ui::icons::paint_tab_new(ui.painter(), egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(line)), color);
    crate::ui::focus_ring(ui, &response);
    response
}

/// The +'s hover text and name.
pub(crate) fn new_hint() -> String {
    keymap::with_key(tr!("New tab"), Shortcut::NewTab)
}

/// A tab's × hover text.
pub(crate) fn close_hint() -> String {
    keymap::with_key(tr!("Close tab"), Shortcut::CloseTab)
}

/// The room around a tab's name and ×.
const TAB_MARGIN: egui::Margin = egui::Margin::symmetric(8, 3);

/// A tab's narrowest and widest content, between its margins.
const TAB_MIN_WIDTH: f32 = 110.0;
const TAB_MAX_WIDTH: f32 = 180.0;

pub fn show(ui: &mut egui::Ui, labels: &[String], active: usize) -> Option<TabEvent> {
    let mut event = None;
    egui::ScrollArea::horizontal()
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                for (i, label) in labels.iter().enumerate() {
                    let selected = i == active;
                    let frame = egui::Frame::new()
                        .fill(if selected { crate::ui::theme::lit_fill(ui.visuals()) } else { ui.visuals().faint_bg_color })
                        // Square on top while Round Corners is off.
                        .corner_radius(if crate::ui::theme::rounded(ui.visuals()) { egui::CornerRadius { nw: 4, ne: 4, sw: 0, se: 0 } } else { egui::CornerRadius::ZERO })
                        .inner_margin(TAB_MARGIN);
                    let mut close_clicked = false;
                    // The whole tab senses clicks, below its × so the × keeps its own.
                    let area = egui::UiBuilder::new().id(tab_id(i)).sense(egui::Sense::click());
                    let tab = ui.scope_builder(area, |ui| {
                        frame.show(ui, |ui| {
                            let text = egui::RichText::new(label);
                            let text = if selected { text.color(crate::ui::theme::on_picked(ui.visuals())) } else { text };
                            // The name takes what the × leaves, so the × sits at
                            // the tab's right edge however long the name is.
                            let closable = labels.len() > 1;
                            let cross = if closable { ui.spacing().item_spacing.x + ui.text_style_height(&egui::TextStyle::Body) } else { 0.0 };
                            let natural = egui::WidgetText::from(text.clone())
                                .into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, egui::TextStyle::Body)
                                .size()
                                .x;
                            let name_width = (natural + cross).clamp(TAB_MIN_WIDTH, TAB_MAX_WIDTH) - cross;
                            let name = ui
                                .scope(|ui| {
                                    ui.set_max_width(name_width);
                                    ui.add(egui::Label::new(text).truncate().selectable(false).sense(egui::Sense::hover()))
                                })
                                .inner;
                            let rest = name_width - name.rect.width();
                            if rest > 0.0 {
                                ui.add_space(rest);
                            }
                            if closable {
                                close_clicked = close_button(ui, i, selected).on_hover_text(close_hint()).clicked();
                            }
                        });
                    });
                    crate::ui::focus_ring(ui, &tab.response);
                    if close_clicked {
                        event = Some(TabEvent::Close(i));
                    } else if tab.response.on_hover_text(label).clicked() {
                        event = Some(TabEvent::Select(i));
                    }
                }
                if new_button(ui).on_hover_text(new_hint()).clicked() {
                    event = Some(TabEvent::New);
                }
            });
        });
    event
}

/// While entries are dragged, the tab whose folder takes the drop lights up.
/// Call it right after `show`, with each tab's folder in order.
pub fn drop_targets(ui: &egui::Ui, folders: &[PathBuf]) {
    for (i, folder) in folders.iter().enumerate() {
        let Some(tab) = ui.ctx().read_response(tab_id(i)) else { continue };
        if crate::ui::dnd::over_dir(ui.ctx(), ui.clip_rect(), tab.rect, folder) {
            ui.painter().add(crate::ui::dnd::lit_shape(ui.ctx(), tab.rect));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::testing::{click, frame};

    #[test]
    fn tabs_are_named_after_their_folder() {
        assert_eq!(tab_label(Path::new("/home/u/Descargas")), "Descargas");
        assert_eq!(tab_label(Path::new("/")), "/");
    }

    fn tab_rect(ctx: &egui::Context, index: usize) -> egui::Rect {
        ctx.read_response(tab_id(index)).expect("the tab was drawn").rect
    }

    #[test]
    fn a_click_anywhere_on_a_tab_selects_it() {
        let ctx = egui::Context::default();
        let labels = ["a".to_string(), "b".to_string()];
        frame(&ctx, vec![], |ui| show(ui, &labels, 0));
        let rect = tab_rect(&ctx, 1);
        // The empty space after the short name, and the margin before it.
        for pos in [rect.center() - egui::vec2(10.0, 0.0), rect.left_center() + egui::vec2(2.0, 0.0)] {
            assert_eq!(click(&ctx, pos, |ui| show(ui, &labels, 0)), Some(TabEvent::Select(1)), "at {pos:?}");
        }
        // On the name itself too.
        let name = rect.left_center() + egui::vec2(12.0, 0.0);
        assert_eq!(click(&ctx, name, |ui| show(ui, &labels, 0)), Some(TabEvent::Select(1)));
    }

    /// The solid accent under the theme's light text read at 3.22 in
    /// Gentleman (2.41 in Dracula, 4.42 in Regulus): the active tab is lit
    /// with `lit_fill` instead — the see-through accent there, the solid one
    /// in Lumen and Space — and its name and × read in the strong colour.
    #[test]
    fn the_active_tab_is_lit_with_lit_fill_and_its_name_and_cross_read_on_it() {
        for (scheme, theme) in [(crate::ui::theme::Scheme::Gentleman, egui::Theme::Dark), (crate::ui::theme::Scheme::Lumen, egui::Theme::Light)] {
            let ctx = egui::Context::default();
            ctx.set_visuals(scheme.visuals(theme));
            let labels = ["a".to_string(), "b".to_string()];
            let draw = |ui: &mut egui::Ui| show(ui, &labels, 0);
            run(&ctx, vec![], draw);
            let (_, shapes) = run(&ctx, vec![], draw);
            let v = ctx.global_style().visuals.clone();
            let (accent, lit, text) = (crate::ui::theme::accent(&v), crate::ui::theme::lit_fill(&v), crate::ui::theme::on_picked(&v));
            let fills: Vec<egui::Color32> = shapes.iter().filter_map(|s| match &s.shape {
                egui::Shape::Rect(r) => Some(r.fill),
                _ => None,
            }).collect();
            assert_eq!(fills.iter().filter(|f| **f == lit).count(), 1, "{scheme:?} {theme:?}: the active tab alone: {fills:?}");
            let lit_rect = shapes.iter().find_map(|s| match &s.shape {
                egui::Shape::Rect(r) if r.fill == lit => Some(r.rect),
                _ => None,
            });
            let active = ctx.read_response(tab_id(0)).expect("the tab was drawn").rect;
            assert!(lit_rect.is_some_and(|r| r.contains(active.center())), "{scheme:?} {theme:?}: the fill is the active tab's: {lit_rect:?} for {active:?}");
            if lit != accent {
                assert!(!fills.contains(&accent), "{scheme:?} {theme:?}: no solid accent: {fills:?}");
            }
            let colour = |wanted: &str| shapes.iter().find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == wanted => Some(crate::ui::testing::shown_colour(t)),
                _ => None,
            });
            assert_eq!(colour("a"), Some(text), "{scheme:?} {theme:?}: the active tab's name");
            let (_, crosses) = cross_shapes(&ctx, &shapes, 0);
            assert!(!crosses.is_empty() && crosses.iter().all(|c| *c == text), "{scheme:?} {theme:?}: the active tab's ×: {crosses:?}");
        }
    }

    /// The × of every tab sits at its right edge, past a short name or a long,
    /// truncated one alike.
    #[test]
    fn the_cross_sits_at_the_right_edge_of_its_tab() {
        let ctx = egui::Context::default();
        let labels = ["a".to_string(), "a much longer folder name that is truncated".to_string(), "medium name".to_string()];
        run(&ctx, vec![], |ui| show(ui, &labels, 0));
        for i in 0..labels.len() {
            let tab = tab_rect(&ctx, i);
            let cross = ctx.read_response(close_id(i)).expect("the × was drawn").rect;
            let margin = tab.right() - cross.right();
            assert!((margin - 8.0).abs() < 0.5, "tab {i}: {margin} from its right edge ({cross:?} in {tab:?})");
            assert!((cross.center().y - tab.center().y).abs() < 0.5, "tab {i}: centred in height");
        }
    }

    /// What lies on the × of tab `i`: the fills behind its centre and the
    /// colours of its strokes.
    fn cross_shapes(ctx: &egui::Context, shapes: &[egui::epaint::ClippedShape], i: usize) -> (Vec<egui::Color32>, Vec<egui::Color32>) {
        let cross = ctx.read_response(close_id(i)).expect("the × was drawn").rect;
        let tab = tab_rect(ctx, i);
        let fills = shapes.iter().filter_map(|s| match &s.shape {
            egui::Shape::Rect(r) if r.rect.contains(cross.center()) && !r.rect.contains(tab.left_center() + egui::vec2(2.0, 0.0)) => Some(r.fill),
            _ => None,
        }).collect();
        let strokes = shapes.iter().filter_map(|s| match &s.shape {
            egui::Shape::LineSegment { points, stroke } if cross.contains(points[0]) && cross.contains(points[1]) => Some(stroke.color),
            _ => None,
        }).collect();
        (fills, strokes)
    }

    /// The × is an icon of two strokes; under the pointer a fill lights up
    /// behind it, on the active tab and on the others.
    #[test]
    fn the_cross_lights_up_under_the_pointer() {
        let ctx = egui::Context::default();
        let labels = ["a".to_string(), "b".to_string()];
        let draw = |ui: &mut egui::Ui| show(ui, &labels, 0);
        run(&ctx, vec![], draw);
        let v = ctx.global_style().visuals.clone();
        for i in 0..2 {
            let (_, shapes) = run(&ctx, vec![egui::Event::PointerGone], draw);
            let (fills, strokes) = cross_shapes(&ctx, &shapes, i);
            assert!(fills.is_empty(), "tab {i}: nothing behind the × at rest: {fills:?}");
            assert_eq!(strokes.len(), 2, "tab {i}: two strokes");
            let rest = strokes[0];
            let at = ctx.read_response(close_id(i)).expect("the × was drawn").rect.center();
            run(&ctx, vec![egui::Event::PointerMoved(at)], draw);
            let (_, shapes) = run(&ctx, vec![], draw);
            let (fills, strokes) = cross_shapes(&ctx, &shapes, i);
            assert_eq!(fills, vec![icon_hover(&v)], "tab {i}: the hover fill behind the ×");
            assert!(strokes.iter().all(|c| *c == crate::ui::theme::on_picked(&v)), "tab {i}: strong under the pointer: {strokes:?}");
            if i == 0 {
                assert_eq!(rest, crate::ui::theme::on_picked(&v), "the active tab's × reads on its fill at rest too");
            } else {
                assert_eq!(rest, v.text_color(), "another tab's × is plain at rest");
            }
        }
    }

    /// What lies on the + : the fills behind its centre and its strokes.
    fn plus_shapes(ctx: &egui::Context, shapes: &[egui::epaint::ClippedShape]) -> (Vec<egui::Color32>, Vec<egui::Color32>) {
        let plus = ctx.read_response(new_id()).expect("the + was drawn").rect;
        let fills = shapes.iter().filter_map(|s| match &s.shape {
            egui::Shape::Rect(r) if plus.contains_rect(r.rect) && r.fill != egui::Color32::TRANSPARENT => Some(r.fill),
            _ => None,
        }).collect();
        let strokes = shapes.iter().filter_map(|s| match &s.shape {
            egui::Shape::LineSegment { points, stroke } if plus.contains(points[0]) && plus.contains(points[1]) => Some(stroke.color),
            _ => None,
        }).collect();
        (fills, strokes)
    }

    /// The + is an icon of two strokes, as tall as a tab and centred with
    /// them; under the pointer a fill lights up behind it and it turns strong,
    /// in Gentleman too; a click opens a new tab.
    #[test]
    fn the_plus_lights_up_under_the_pointer_and_opens_a_tab() {
        for (scheme, theme) in [(crate::ui::theme::Scheme::Gentleman, egui::Theme::Dark), (crate::ui::theme::Scheme::Lumen, egui::Theme::Light)] {
            let ctx = egui::Context::default();
            ctx.set_visuals(scheme.visuals(theme));
            let labels = ["a".to_string(), "b".to_string()];
            let draw = |ui: &mut egui::Ui| show(ui, &labels, 0);
            run(&ctx, vec![], draw);
            let v = ctx.global_style().visuals.clone();
            let (_, shapes) = run(&ctx, vec![egui::Event::PointerGone], draw);
            let (fills, strokes) = plus_shapes(&ctx, &shapes);
            assert!(fills.is_empty(), "{scheme:?} {theme:?}: nothing behind the + at rest: {fills:?}");
            assert_eq!(strokes, vec![v.text_color(); 2], "{scheme:?} {theme:?}: two plain strokes at rest");
            let plus = ctx.read_response(new_id()).expect("the + was drawn").rect;
            let tab = tab_rect(&ctx, 1);
            assert!((plus.height() - tab.height()).abs() < 0.5, "{scheme:?} {theme:?}: as tall as a tab: {plus:?} {tab:?}");
            assert!((plus.center().y - tab.center().y).abs() < 0.5, "{scheme:?} {theme:?}: centred with the tabs");
            run(&ctx, vec![egui::Event::PointerMoved(plus.center())], draw);
            let (_, shapes) = run(&ctx, vec![], draw);
            let (fills, strokes) = plus_shapes(&ctx, &shapes);
            assert_eq!(fills, vec![icon_hover(&v)], "{scheme:?} {theme:?}: the hover fill behind the +");
            assert_eq!(strokes, vec![v.strong_text_color(); 2], "{scheme:?} {theme:?}: strong under the pointer");
            assert_eq!(click(&ctx, plus.center(), draw), Some(TabEvent::New), "{scheme:?} {theme:?}");
        }
    }

    #[test]
    fn the_cross_closes_its_tab_without_selecting_it() {
        let ctx = egui::Context::default();
        let labels = ["a".to_string(), "b".to_string()];
        frame(&ctx, vec![], |ui| show(ui, &labels, 0));
        let cross = ctx.read_response(close_id(1)).expect("the × was drawn").rect.center();
        assert_eq!(click(&ctx, cross, |ui| show(ui, &labels, 0)), Some(TabEvent::Close(1)));
    }

    use crate::drag::Keys;
    use crate::fs::ops::tests::fresh_fixture;
    use crate::ui::testing::{label, let_go, lift, lit, run};

    const NONE: egui::Modifiers = egui::Modifiers::NONE;
    const CTRL: egui::Modifiers = egui::Modifiers { ctrl: true, command: true, ..egui::Modifiers::NONE };

    /// Two tabs, a and b, in a fresh folder with a file `f.txt` beside them
    /// and another inside b.
    fn two_tabs(name: &str) -> (PathBuf, Vec<PathBuf>) {
        let dir = fresh_fixture(name);
        std::fs::create_dir_all(dir.join("a")).unwrap();
        std::fs::create_dir_all(dir.join("b")).unwrap();
        std::fs::write(dir.join("f.txt"), "f").unwrap();
        std::fs::write(dir.join("b/g.txt"), "g").unwrap();
        let folders = vec![dir.join("a"), dir.join("b")];
        (dir, folders)
    }

    /// The tab bar with its drop targets, as the app draws it.
    fn bar(folders: &[PathBuf]) -> impl FnMut(&mut egui::Ui) -> Option<TabEvent> + '_ {
        let labels: Vec<String> = folders.iter().map(|f| tab_label(f)).collect();
        move |ui| {
            let event = show(ui, &labels, 0);
            drop_targets(ui, folders);
            crate::ui::dnd::finish(ui.ctx());
            event
        }
    }

    /// What a drop took, as the app would read it.
    fn taken(ctx: &egui::Context) -> Option<(Vec<PathBuf>, PathBuf, Keys)> {
        crate::ui::dnd::take_drop(ctx).map(|d| (d.drag.paths, d.target, d.keys))
    }

    #[test]
    fn a_tab_under_dragged_entries_lights_up_names_the_action_and_takes_the_drop() {
        let (dir, folders) = two_tabs("dnd-tabs-drop");
        let ctx = egui::Context::default();
        run(&ctx, vec![], bar(&folders));
        let (a, b) = (tab_rect(&ctx, 0), tab_rect(&ctx, 1));
        let file = dir.join("f.txt");
        let shapes = lift(&ctx, std::slice::from_ref(&file), b.center(), NONE, bar(&folders));
        let lit_rects = lit(&ctx, &shapes);
        assert!(lit_rects.iter().any(|r| r.contains(b.center())), "the tab under the pointer lights up: {lit_rects:?}");
        assert!(!lit_rects.iter().any(|r| r.contains(a.center())), "and only it");
        assert_eq!(label(&shapes).as_deref(), Some("Move 1 item to b"), "same disk: a move");
        let (event, _) = let_go(&ctx, b.center(), NONE, bar(&folders));
        assert_eq!(event, None, "letting go on a tab does not select it");
        assert_eq!(taken(&ctx), Some((vec![file.clone()], dir.join("b"), Keys::default())));
        assert!(taken(&ctx).is_none(), "taken once");

        // Ctrl copies; the tab's × is part of the tab, not a close.
        let cross = ctx.read_response(close_id(0)).expect("the × was drawn").rect.center();
        let shapes = lift(&ctx, std::slice::from_ref(&file), cross, CTRL, bar(&folders));
        assert_eq!(label(&shapes).as_deref(), Some("Copy 1 item to a"));
        let (event, _) = let_go(&ctx, cross, CTRL, bar(&folders));
        assert_eq!(event, None, "the × does not close the tab on a drop");
        assert_eq!(taken(&ctx), Some((vec![file], dir.join("a"), Keys { ctrl: true, shift: false })));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_tab_showing_the_trash_or_a_folder_in_it_takes_nothing() {
        let (dir, _) = two_tabs("dnd-tabs-trash");
        let trash = dir.join("Trash/files");
        std::fs::create_dir_all(trash.join("old")).unwrap();
        let folders = vec![trash.clone(), trash.join("old"), dir.join("a")];
        let ctx = egui::Context::default();
        crate::ui::dnd::set_trash(&ctx, Some(&trash));
        run(&ctx, vec![], bar(&folders));
        let file = vec![dir.join("f.txt")];
        for i in 0..2 {
            let at = tab_rect(&ctx, i).center();
            for keys in [NONE, CTRL] {
                let shapes = lift(&ctx, &file, at, keys, bar(&folders));
                assert!(lit(&ctx, &shapes).is_empty(), "tab {i} stays dark");
                assert_eq!(label(&shapes).as_deref(), Some("1 item"), "no folder named");
                let (event, _) = let_go(&ctx, at, keys, bar(&folders));
                assert_eq!((event, taken(&ctx)), (None, None), "nothing dropped on tab {i}");
            }
        }
        // A folder outside the trash still takes it.
        let at = tab_rect(&ctx, 2).center();
        lift(&ctx, &file, at, NONE, bar(&folders));
        let_go(&ctx, at, NONE, bar(&folders));
        assert_eq!(taken(&ctx), Some((file, dir.join("a"), Keys::default())));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_tab_that_would_refuse_the_drop_stays_dark_and_takes_nothing() {
        let (dir, mut folders) = two_tabs("dnd-tabs-refused");
        folders.push(dir.join("gone"));
        let ctx = egui::Context::default();
        run(&ctx, vec![], bar(&folders));
        let (a, b, gone) = (tab_rect(&ctx, 0), tab_rect(&ctx, 1), tab_rect(&ctx, 2));
        // The folder itself, and a folder that is no longer there.
        for (paths, at) in [(vec![dir.join("a")], a.center()), (vec![dir.join("f.txt")], gone.center())] {
            let shapes = lift(&ctx, &paths, at, NONE, bar(&folders));
            assert!(lit(&ctx, &shapes).is_empty(), "nothing lights up over {at:?}");
            assert_eq!(label(&shapes).as_deref(), Some("1 item"), "no folder named");
            let (event, _) = let_go(&ctx, at, NONE, bar(&folders));
            assert_eq!((event, taken(&ctx)), (None, None), "nothing dropped over {at:?}");
        }
        // A move into the folder the entry is in does nothing; Ctrl copies there.
        let inside = vec![dir.join("b/g.txt")];
        let shapes = lift(&ctx, &inside, b.center(), NONE, bar(&folders));
        assert!(lit(&ctx, &shapes).is_empty());
        let_go(&ctx, b.center(), NONE, bar(&folders));
        assert_eq!(taken(&ctx), None);
        let shapes = lift(&ctx, &inside, b.center(), CTRL, bar(&folders));
        assert_eq!(label(&shapes).as_deref(), Some("Copy 1 item to b"));
        let_go(&ctx, b.center(), CTRL, bar(&folders));
        assert_eq!(taken(&ctx), Some((inside, dir.join("b"), Keys { ctrl: true, shift: false })));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn without_a_drag_a_tab_still_selects_on_a_click_and_closes_on_its_cross_and_never_lights() {
        let (dir, folders) = two_tabs("dnd-tabs-plain");
        let ctx = egui::Context::default();
        run(&ctx, vec![], bar(&folders));
        let name = tab_rect(&ctx, 1).left_center() + egui::vec2(12.0, 0.0);
        assert_eq!(click(&ctx, name, bar(&folders)), Some(TabEvent::Select(1)));
        let cross = ctx.read_response(close_id(1)).expect("the × was drawn").rect.center();
        assert_eq!(click(&ctx, cross, bar(&folders)), Some(TabEvent::Close(1)));
        let (_, shapes) = run(&ctx, vec![egui::Event::PointerMoved(name)], bar(&folders));
        assert!(lit(&ctx, &shapes).is_empty(), "hovering a tab lights nothing");
        assert_eq!(taken(&ctx), None, "and nothing was dropped");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn files_dragged_in_from_another_app_light_the_tab_under_them_and_drop_on_it() {
        let (dir, folders) = two_tabs("dnd-tabs-outside");
        let ctx = egui::Context::default();
        run(&ctx, vec![], bar(&folders));
        let b = tab_rect(&ctx, 1);
        let file = dir.join("f.txt");
        let outside = |released| {
            let drag = crate::drag::Drag { paths: vec![file.clone()] };
            crate::ui::dnd::set_outside(&ctx, Some(crate::ui::dnd::Outside { drag, at: b.center(), keys: Keys::default(), released }));
        };
        outside(false);
        run(&ctx, vec![], bar(&folders));
        let (_, shapes) = run(&ctx, vec![], bar(&folders));
        assert!(lit(&ctx, &shapes).iter().any(|r| r.contains(b.center())), "the tab lights up");
        assert_eq!(label(&shapes).as_deref(), Some("Move 1 item to b"));
        outside(true);
        run(&ctx, vec![], bar(&folders));
        assert_eq!(taken(&ctx), Some((vec![file], dir.join("b"), Keys::default())));
        crate::ui::dnd::set_outside(&ctx, None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
