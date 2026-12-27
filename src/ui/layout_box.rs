//! The layouts box (☰ ▸ Load Layout / Save Layout), after Search Tabs. Load
//! lists the saved layouts: Enter or a click loads one, each row can be
//! deleted and the active one updated. Save asks for a new or existing name.

use eframe::egui;
use eframe::egui::text::{CCursor, CCursorRange};

use crate::i18n::tr;
use crate::layouts::{Layout, clean_name, same_name};
use crate::menu::MenuIcon;

/// What the box asks the app to do.
#[derive(Debug, Clone, PartialEq)]
pub enum LayoutEvent {
    Load(Layout),
    /// Keep the open tabs under this name: Save, Update, or the update icon.
    Save(String),
    /// Delete this layout, once confirmed.
    Delete(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Load,
    Save,
}

/// What a click on a row landed on.
enum Click {
    Row,
    Update,
    Delete,
}

/// Keys the box reads itself, before its field sees them.
struct Keys {
    up: bool,
    down: bool,
    enter: bool,
    close: bool,
}

impl Keys {
    fn read(ctx: &egui::Context, mode: Mode) -> Self {
        use egui::{Key, Modifiers};
        // In Save the up and down arrows stay the field's.
        let load = mode == Mode::Load;
        ctx.input_mut(|i| {
            // An Enter held since the menu or the delete question chooses nothing here.
            i.events.retain(|e| !matches!(e, egui::Event::Key { key: Key::Enter, repeat: true, .. }));
            Self {
                up: load && i.consume_key(Modifiers::NONE, Key::ArrowUp),
                down: load && i.consume_key(Modifiers::NONE, Key::ArrowDown),
                enter: i.consume_key(Modifiers::NONE, Key::Enter),
                close: i.consume_key(Modifiers::NONE, Key::Escape),
            }
        })
    }
}

fn field_id() -> egui::Id {
    egui::Id::new("lumen_layout_box_field")
}

fn row_id(index: usize) -> egui::Id {
    egui::Id::new(("lumen_layout_row", index))
}

fn update_id(index: usize) -> egui::Id {
    egui::Id::new(("lumen_layout_update", index))
}

fn delete_id(index: usize) -> egui::Id {
    egui::Id::new(("lumen_layout_delete", index))
}

/// The indexes of the layouts whose name holds every word of `search`, in any case.
fn listed(layouts: &[Layout], search: &str) -> Vec<usize> {
    let words: Vec<String> = search.split_whitespace().map(str::to_lowercase).collect();
    let holds = |layout: &Layout| {
        let name = layout.name.to_lowercase();
        words.iter().all(|word| name.contains(word))
    };
    (0..layouts.len()).filter(|&i| holds(&layouts[i])).collect()
}

const WIDTH: f32 = 520.0;
/// The box's height besides its rows: field, separators, footer and margins.
const CHROME: f32 = 140.0;

#[derive(Default)]
pub struct LayoutBox {
    /// `None` while closed.
    mode: Option<Mode>,
    /// The saved layouts, as read when the box opened.
    layouts: Vec<Layout>,
    /// The search in Load, the name in Save.
    text: String,
    /// The listed row Up/Down picked: Enter loads it.
    picked: usize,
}

impl LayoutBox {
    /// Opens the box to load one of `layouts`, with the `active` one picked.
    pub fn open_load(&mut self, layouts: Vec<Layout>, active: Option<&str>) {
        let picked = active.and_then(|name| layouts.iter().position(|l| same_name(&l.name, name))).unwrap_or(0);
        *self = Self { mode: Some(Mode::Load), layouts, picked, ..Self::default() };
    }

    /// Opens the box to name the open tabs, over the `layouts` there are.
    pub fn open_save(&mut self, layouts: Vec<Layout>) {
        *self = Self { mode: Some(Mode::Save), layouts, ..Self::default() };
    }

    pub fn is_open(&self) -> bool {
        self.mode.is_some()
    }

    fn close(&mut self) {
        *self = Self::default();
    }

    /// Draws the box while open; `active` is the name of the layout this
    /// window last loaded or saved.
    pub fn show(&mut self, ctx: &egui::Context, active: Option<&str>) -> Option<LayoutEvent> {
        let mode = self.mode?;
        let keys = Keys::read(ctx, mode);
        if keys.close {
            self.close();
            return None;
        }
        if keys.up || keys.down {
            // egui moves the focus with the arrows at the end of the frame:
            // cancel that move, or the box would lose the keyboard.
            ctx.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
        }
        let frame = egui::Frame::popup(&ctx.global_style());
        let width = WIDTH.min(ctx.content_rect().width() - frame.total_margin().sum().x).max(0.0);
        // Rows past a short window scroll; the footer stays in view.
        let room = (ctx.content_rect().height() - CHROME).max(0.0);
        let modal = egui::Modal::new(egui::Id::new("lumen_layout_box")).frame(frame).show(ctx, |ui| {
            ui.set_width(width);
            ui.style_mut().interaction.selectable_labels = false;
            match mode {
                Mode::Load => self.load_ui(ui, &keys, active, room),
                Mode::Save => self.save_ui(ui, &keys, room),
            }
        });
        let closed = modal.should_close();
        let event = modal.inner;
        if event.is_some() || closed {
            self.close();
        }
        event
    }

    fn load_ui(&mut self, ui: &mut egui::Ui, keys: &Keys, active: Option<&str>, room: f32) -> Option<LayoutEvent> {
        // Before the rows: Enter in the frame of the last letter loads what it finds.
        let typed = ui
            .horizontal(|ui| {
                crate::ui::icons::magnifier(ui);
                field(ui, &mut self.text, tr!("Search layouts..."))
            })
            .inner;
        if typed {
            self.picked = 0;
        }
        let rows = listed(&self.layouts, &self.text);
        let count = rows.len();
        self.picked = self.picked.min(count.saturating_sub(1));
        if count > 0 && keys.down {
            self.picked = (self.picked + 1) % count;
        }
        if count > 0 && keys.up {
            self.picked = (self.picked + count - 1) % count;
        }
        let load = |index: usize| LayoutEvent::Load(self.layouts[index].clone());
        let mut event = rows.get(self.picked).filter(|_| keys.enter).map(|&i| load(i));
        let active = active.and_then(|name| self.layouts.iter().position(|l| same_name(&l.name, name)));
        ui.separator();
        egui::ScrollArea::vertical().max_height(room).show(ui, |ui| {
            if self.layouts.is_empty() {
                ui.weak(tr!("No layouts yet. Use Save Layout in the ☰ menu to keep the open tabs."));
            }
            for (row, &index) in rows.iter().enumerate() {
                let layout = &self.layouts[index];
                let (response, click) = layout_row(ui, layout, index, self.picked == row, Some(active == Some(index)));
                if (keys.up || keys.down) && self.picked == row {
                    response.scroll_to_me(None);
                }
                event = match click {
                    Some(Click::Row) => Some(LayoutEvent::Load(layout.clone())),
                    Some(Click::Update) => Some(LayoutEvent::Save(layout.name.clone())),
                    Some(Click::Delete) => Some(LayoutEvent::Delete(layout.name.clone())),
                    None => event.take(),
                };
            }
        });
        ui.separator();
        ui.weak(tr!("Up Down to navigate · Enter to load · Escape to dismiss"));
        event
    }

    fn save_ui(&mut self, ui: &mut egui::Ui, keys: &Keys, room: f32) -> Option<LayoutEvent> {
        let shown = clean_name(&self.text);
        let exists = shown.as_deref().is_some_and(|name| self.layouts.iter().any(|l| same_name(&l.name, name)));
        let mut save = keys.enter;
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let label = if exists { tr!("Update") } else { tr!("Save") };
                save |= ui.add_enabled(shown.is_some(), egui::Button::new(label)).clicked();
                field(ui, &mut self.text, tr!("Type a new or existing layout name to update"));
            });
        });
        // Read after the field took this frame's input: text may come with the Enter.
        let name = clean_name(&self.text);
        let matching = listed(&self.layouts, &self.text);
        let mut filled = None;
        if !matching.is_empty() {
            ui.separator();
            egui::ScrollArea::vertical().max_height(room).show(ui, |ui| {
                for index in matching {
                    let layout = &self.layouts[index];
                    if layout_row(ui, layout, index, false, None).1.is_some() {
                        filled = Some(layout.name.clone());
                    }
                }
            });
        }
        ui.separator();
        ui.weak(tr!("Enter to save · Escape to dismiss"));
        if let Some(name) = filled {
            // The cursor goes to the end of the name filled in.
            let mut state = egui::TextEdit::load_state(ui.ctx(), field_id()).unwrap_or_default();
            state.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(name.chars().count()))));
            egui::TextEdit::store_state(ui.ctx(), field_id(), state);
            self.text = name;
        }
        name.filter(|_| save).map(LayoutEvent::Save)
    }
}

/// The box's text field, which keeps the keyboard while the box is open;
/// returns whether its text changed.
fn field(ui: &mut egui::Ui, text: &mut String, hint: &str) -> bool {
    let field = ui
        .scope(|ui| {
            crate::ui::theme::see_through_text_selection(ui);
            egui::TextEdit::singleline(text).id(field_id()).hint_text(hint).desired_width(f32::INFINITY).frame(egui::Frame::NONE).show(ui)
        })
        .inner;
    if !field.response.has_focus() {
        field.response.request_focus();
    }
    field.response.changed()
}

/// A layout's row: its icon and name, and on the right how many tabs it holds.
/// In Load (`active` is `Some`) also the Active mark and the update icon on
/// the active one, and the trash icon.
fn layout_row(ui: &mut egui::Ui, layout: &Layout, index: usize, picked: bool, active: Option<bool>) -> (egui::Response, Option<Click>) {
    let line = egui::UiBuilder::new().id(row_id(index)).sense(egui::Sense::click());
    let mut click = None;
    let response = ui
        .scope_builder(line, |ui| {
            ui.set_min_width(ui.available_width());
            let fill = if picked { crate::ui::theme::row_picked(ui.visuals()) } else { egui::Color32::TRANSPARENT };
            egui::Frame::new().fill(fill).corner_radius(crate::ui::theme::corners(ui.visuals(), 4)).inner_margin(egui::Margin::symmetric(8, 4)).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if let Some(active) = active {
                            if icon_button(ui, delete_id(index), MenuIcon::Trash, tr!("Delete Layout")) {
                                click = Some(Click::Delete);
                            }
                            if active {
                                if icon_button(ui, update_id(index), MenuIcon::Refresh, tr!("Update with the open tabs")) {
                                    click = Some(Click::Update);
                                }
                                ui.weak(tr!("Active"));
                            }
                        }
                        ui.weak(match layout.tabs.len() {
                            1 => tr!("1 tab").to_owned(),
                            n => tr!("{0} tabs", n),
                        });
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            let side = ui.text_style_height(&egui::TextStyle::Body);
                            let (rect, _) = ui.allocate_exact_size(egui::vec2(side, side), egui::Sense::hover());
                            crate::ui::icons::menu_icon(ui.painter(), rect, MenuIcon::LoadLayout, ui.visuals().weak_text_color());
                            ui.add(egui::Label::new(egui::RichText::new(&layout.name).strong()).truncate());
                        });
                    });
                });
            });
        })
        .response;
    if response.clicked() {
        click = Some(Click::Row);
    }
    (response, click)
}

fn icon_button(ui: &mut egui::Ui, id: egui::Id, icon: MenuIcon, hint: &str) -> bool {
    let button = crate::ui::app_menu::square(ui, id, false, |painter, rect, color| crate::ui::icons::menu_icon(painter, rect.shrink(4.0), icon, color));
    button.on_hover_text(hint).clicked()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layouts::LayoutTab;
    use crate::ui::testing::run;
    use eframe::egui::{Event, Key, Modifiers};

    type Texts = Vec<(String, egui::Rect)>;

    fn texts_of(shapes: &[egui::epaint::ClippedShape]) -> Texts {
        fn collect(shape: &egui::epaint::Shape, texts: &mut Texts) {
            match shape {
                egui::epaint::Shape::Text(t) => texts.push((t.galley.text().to_owned(), t.galley.rect.translate(t.pos.to_vec2()))),
                egui::epaint::Shape::Vec(shapes) => shapes.iter().for_each(|s| collect(s, texts)),
                _ => {}
            }
        }
        let mut texts = Vec::new();
        shapes.iter().for_each(|s| collect(&s.shape, &mut texts));
        texts
    }

    fn at(texts: &Texts, text: &str) -> egui::Rect {
        texts.iter().find(|(t, _)| t == text).map(|(_, r)| *r).unwrap_or_else(|| panic!("{text:?} not painted: {texts:?}"))
    }

    fn painted(texts: &Texts, text: &str) -> bool {
        texts.iter().any(|(t, _)| t == text)
    }

    fn layout(name: &str, tabs: usize) -> Layout {
        Layout { name: name.into(), tabs: vec![LayoutTab { folder: "/x".into(), ..Default::default() }; tabs], ..Default::default() }
    }

    fn layouts() -> Vec<Layout> {
        vec![layout("Work", 3), layout("Photos", 1), layout("Work old", 2)]
    }

    struct Boxed {
        ctx: egui::Context,
        layouts: LayoutBox,
        active: Option<&'static str>,
    }

    impl Boxed {
        /// Opened by `open` and drawn, so its field has the focus.
        fn new(active: Option<&'static str>, open: impl FnOnce(&mut LayoutBox)) -> Self {
            let mut boxed = Self { ctx: egui::Context::default(), layouts: LayoutBox::default(), active };
            open(&mut boxed.layouts);
            boxed.step(vec![]);
            boxed.step(vec![]);
            boxed
        }

        fn load(active: Option<&'static str>) -> Self {
            Self::new(active, |b| b.open_load(layouts(), active))
        }

        fn save() -> Self {
            Self::new(None, |b| b.open_save(layouts()))
        }

        fn step(&mut self, events: Vec<Event>) -> (Option<LayoutEvent>, Texts) {
            let (layouts, active) = (&mut self.layouts, self.active);
            let (event, shapes) = run(&self.ctx, events, |ui| layouts.show(ui.ctx(), active));
            (event, texts_of(&shapes))
        }

        fn texts(&mut self) -> Texts {
            self.step(vec![]).1
        }

        fn click(&mut self, pos: egui::Pos2) -> Option<LayoutEvent> {
            let button = |pressed| Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
            self.step(vec![Event::PointerMoved(pos)]);
            let pressed = self.step(vec![button(true)]).0;
            pressed.or(self.step(vec![button(false)]).0)
        }

        fn widget(&mut self, id: egui::Id) -> Option<egui::Rect> {
            // Between frames egui answers from the frame before the last.
            self.step(vec![]);
            self.ctx.read_response(id).map(|r| r.rect)
        }

        fn key(&mut self, key: Key) -> Option<LayoutEvent> {
            let event = |pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
            self.step(vec![event(true), event(false)]).0
        }

        fn type_text(&mut self, text: &str) {
            self.step(vec![Event::Text(text.into())]);
            self.step(vec![]);
        }
    }

    fn loaded(event: Option<LayoutEvent>) -> String {
        match event {
            Some(LayoutEvent::Load(layout)) => layout.name,
            other => panic!("not a load: {other:?}"),
        }
    }

    fn saved(name: &str) -> Option<LayoutEvent> {
        Some(LayoutEvent::Save(name.into()))
    }

    #[test]
    fn load_lists_each_layout_with_its_tabs_and_marks_the_active_one() {
        let mut boxed = Boxed::load(Some("photos"));
        let texts = boxed.texts();
        for (name, tabs) in [("Work", "3 tabs"), ("Photos", "1 tab"), ("Work old", "2 tabs")] {
            let (name, tabs) = (at(&texts, name), at(&texts, tabs));
            assert!(tabs.left() > name.right() && (tabs.center().y - name.center().y).abs() < 1.0, "on its name's row");
        }
        assert!((at(&texts, "Active").center().y - at(&texts, "Photos").center().y).abs() < 2.0, "the mark is on the active row");
        assert!(boxed.widget(update_id(1)).is_some(), "update on the active one");
        assert!(boxed.widget(update_id(0)).is_none(), "and on no other");
        assert!(boxed.widget(update_id(2)).is_none(), "and on no other");
        for row in 0..3 {
            assert!(boxed.widget(delete_id(row)).is_some(), "trash on every row");
        }
    }

    #[test]
    fn with_none_active_no_row_is_marked_or_updatable() {
        let mut boxed = Boxed::load(None);
        assert!(!painted(&boxed.texts(), "Active"));
        assert!((0..3).all(|row| boxed.widget(update_id(row)).is_none()));
    }

    #[test]
    fn enter_loads_the_active_one_and_the_arrows_pick_another() {
        let pick = |keys: &[Key]| {
            let mut boxed = Boxed::load(Some("Photos"));
            for &k in keys {
                assert_eq!(boxed.key(k), None);
            }
            let name = loaded(boxed.key(Key::Enter));
            assert!(!boxed.layouts.is_open(), "loading closes the box");
            name
        };
        assert_eq!(pick(&[]), "Photos");
        assert_eq!(pick(&[Key::ArrowDown]), "Work old");
        assert_eq!(pick(&[Key::ArrowDown, Key::ArrowDown]), "Work", "round the end");
        assert_eq!(pick(&[Key::ArrowUp]), "Work");
    }

    #[test]
    fn typing_narrows_the_rows_and_a_click_loads_one() {
        let mut boxed = Boxed::load(None);
        boxed.type_text("pho");
        let texts = boxed.texts();
        assert!(painted(&texts, "Photos") && !painted(&texts, "Work") && !painted(&texts, "Work old"));
        assert_eq!(loaded(boxed.key(Key::Enter)), "Photos");
        let mut boxed = Boxed::load(None);
        let texts = boxed.texts();
        assert_eq!(loaded(boxed.click(at(&texts, "Work old").center())), "Work old");
        assert!(!boxed.layouts.is_open());
    }

    #[test]
    fn the_icons_update_and_delete_without_loading_the_row() {
        let mut boxed = Boxed::load(Some("Work"));
        let update = boxed.widget(update_id(0)).expect("update drawn");
        assert_eq!(boxed.click(update.center()), saved("Work"));
        assert!(!boxed.layouts.is_open());
        let mut boxed = Boxed::load(Some("Work"));
        let trash = boxed.widget(delete_id(1)).expect("trash drawn");
        assert_eq!(boxed.click(trash.center()), Some(LayoutEvent::Delete("Photos".into())));
        assert!(!boxed.layouts.is_open(), "the question takes its place");
    }

    #[test]
    fn the_icons_say_what_they_do() {
        for (id, hint) in [(update_id(0), "Update with the open tabs"), (delete_id(0), "Delete Layout")] {
            let mut boxed = Boxed::load(Some("Work"));
            let icon = boxed.widget(id).expect("drawn").center();
            boxed.step(vec![Event::PointerMoved(icon)]);
            let shown = (0..120).any(|_| painted(&boxed.texts(), hint));
            assert!(shown, "{hint}");
        }
    }

    #[test]
    fn with_no_layouts_load_tells_to_save_one_and_enter_does_nothing() {
        let mut boxed = Boxed::new(None, |b| b.open_load(Vec::new(), None));
        let texts = boxed.texts();
        assert!(texts.iter().any(|(t, _)| t.contains("Use Save Layout")), "{texts:?}");
        assert_eq!(boxed.key(Key::Enter), None);
        assert!(boxed.layouts.is_open());
    }

    #[test]
    fn escape_closes_either_box() {
        for mut boxed in [Boxed::load(None), Boxed::save()] {
            assert_eq!(boxed.key(Key::Escape), None);
            assert!(!boxed.layouts.is_open());
            assert!(!painted(&boxed.texts(), "Work"));
        }
    }

    #[test]
    fn save_asks_for_a_name_and_an_empty_one_does_nothing() {
        let mut boxed = Boxed::save();
        let texts = boxed.texts();
        at(&texts, "Type a new or existing layout name to update");
        assert!(painted(&texts, "Photos") && painted(&texts, "Save"));
        assert_eq!(boxed.key(Key::Enter), None);
        assert_eq!(boxed.click(at(&texts, "Save").center()), None);
        boxed.type_text("  ");
        assert_eq!(boxed.key(Key::Enter), None);
        assert!(boxed.layouts.is_open());
    }

    #[test]
    fn a_new_name_reads_save_and_an_existing_one_update_and_enter_or_the_button_keep_it() {
        let mut boxed = Boxed::save();
        boxed.type_text("Music");
        let texts = boxed.texts();
        assert!(painted(&texts, "Save") && !painted(&texts, "Update") && !painted(&texts, "Photos"));
        assert_eq!(boxed.key(Key::Enter), saved("Music"));
        assert!(!boxed.layouts.is_open());
        let mut boxed = Boxed::save();
        boxed.type_text(" work ");
        let texts = boxed.texts();
        assert!(painted(&texts, "Update") && !painted(&texts, "Save"));
        assert_eq!(boxed.click(at(&texts, "Update").center()), saved("work"));
        assert!(!boxed.layouts.is_open());
    }

    #[test]
    fn enter_in_the_same_frame_as_the_text_saves_the_whole_name() {
        let enter = |text: &str| {
            let key = Event::Key { key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
            vec![Event::Text(text.into()), key]
        };
        let mut boxed = Boxed::save();
        assert_eq!(boxed.step(enter("Music")).0, saved("Music"));
        let mut boxed = Boxed::save();
        boxed.type_text("Work");
        assert_eq!(boxed.step(enter(" 2")).0, saved("Work 2"), "not the name of the frame before");
    }

    #[test]
    fn enter_in_the_same_frame_as_the_search_loads_what_it_finds() {
        let mut boxed = Boxed::load(None);
        let key = Event::Key { key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
        let (event, _) = boxed.step(vec![Event::Text("photos".into()), key]);
        assert_eq!(event, Some(LayoutEvent::Load(layout("Photos", 1))), "not the row picked before");
    }

    #[test]
    fn save_draws_no_second_separator_when_no_layout_matches() {
        let lines = |boxed: &mut Boxed| {
            let (layouts, active) = (&mut boxed.layouts, boxed.active);
            let shapes = run(&boxed.ctx, vec![], |ui| layouts.show(ui.ctx(), active)).1;
            shapes.iter().filter(|s| matches!(s.shape, egui::Shape::LineSegment { points, .. } if points[0].y == points[1].y && (points[1].x - points[0].x).abs() > 300.0)).count()
        };
        let mut boxed = Boxed::save();
        assert_eq!(lines(&mut boxed), 2, "above the matches and above the footer");
        boxed.type_text("zzz");
        assert_eq!(lines(&mut boxed), 1);
    }

    #[test]
    fn a_click_on_a_matching_layout_fills_its_name() {
        let mut boxed = Boxed::save();
        boxed.type_text("ol");
        let texts = boxed.texts();
        assert!(painted(&texts, "Work old") && !painted(&texts, "Photos"), "the matching ones");
        assert_eq!(boxed.click(at(&texts, "Work old").center()), None, "nothing saved yet");
        boxed.step(vec![]);
        boxed.type_text("er");
        assert_eq!(boxed.key(Key::Enter), saved("Work older"), "typing goes on at its end");
    }
}
