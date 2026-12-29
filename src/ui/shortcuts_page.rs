//! The Options window's Keyboard Shortcuts page: every action with its keys,
//! changed by pressing the new ones. What it changes goes to the `keymap` file.

use eframe::egui::{self, Event, Key, Modifiers};

use crate::i18n::tr;
use crate::keymap::{self, Chord, Keymap, Refusal, Shortcut};
use crate::ui::options::{self, FolderRequest};

/// A line of the page that the arrows and Enter go through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Line {
    Action(Shortcut),
    RestoreAll,
    OpenFile,
}

/// What a key or a click asked for.
enum Ask {
    Use(Line),
    /// The "+" of a row.
    Add(Shortcut),
    /// The "×" of a row.
    Remove(Shortcut),
    /// The "↺" of a row.
    Restore(Shortcut),
}

/// The row waiting for its new keys.
struct Recording {
    shortcut: Shortcut,
    /// One more key, instead of the ones it has.
    add: bool,
    /// A chord another action has, waiting for Enter.
    conflict: Option<(Chord, Shortcut)>,
    /// The last chord pressed that cannot be used.
    refused: Option<(Chord, Refusal)>,
}

#[derive(Default)]
pub(super) struct Page {
    search: String,
    /// The line Up/Down picked: Enter uses it.
    picked: usize,
    recording: Option<Recording>,
    /// Restore Every Shortcut was used once: the next use does it.
    confirming: bool,
    /// Why the last save failed.
    error: Option<String>,
}

/// Where the window goes after a frame of the page.
pub(super) enum Leave {
    Stay,
    /// Back to the options.
    Back,
    Close,
    /// Close and show the shortcuts file.
    Show(FolderRequest),
}

/// The keys the page reads itself, before its search field sees them.
struct Keys {
    up: bool,
    down: bool,
    enter: bool,
    escape: bool,
    reset: bool,
}

impl Keys {
    fn read(ctx: &egui::Context) -> Self {
        ctx.input_mut(|i| {
            // A key still held after it was recorded must not act again.
            let mut once = |modifiers: Modifiers, wanted: Key| {
                let mut pressed = false;
                i.events.retain(|event| match event {
                    Event::Key { key, pressed: true, repeat, modifiers: held, .. } if *key == wanted && held.matches_logically(modifiers) => {
                        pressed |= !repeat;
                        false
                    }
                    _ => true,
                });
                pressed
            };
            let (enter, reset) = (once(Modifiers::NONE, Key::Enter), once(Modifiers::COMMAND, Key::R));
            Self { enter, reset, up: i.consume_key(Modifiers::NONE, Key::ArrowUp), down: i.consume_key(Modifiers::NONE, Key::ArrowDown), escape: i.consume_key(Modifiers::NONE, Key::Escape) }
        })
    }
}

fn field_id() -> egui::Id {
    egui::Id::new("lumen_shortcuts_field")
}

fn shown_keys(shortcut: Shortcut) -> String {
    keymap::with(|keymap| keymap.chords(shortcut).iter().map(|c| c.shown()).collect::<Vec<_>>().join("  "))
}

fn is_custom(shortcut: Shortcut) -> bool {
    keymap::with(|keymap| keymap.chords(shortcut) != shortcut.defaults())
}

/// The line under the lines.
fn footer_text() -> &'static str {
    tr!("Up Down to navigate · Enter to change · Ctrl+R to reset · Escape to go back")
}

impl Page {
    pub(super) fn recording(&self) -> bool {
        self.recording.is_some()
    }

    pub(super) fn stop_recording(&mut self) {
        self.recording = None;
    }

    /// The actions the search leaves, by their name in the language shown or
    /// in English, their word in the file or their keys; then the two lines.
    fn lines(&self) -> Vec<Line> {
        let words: Vec<String> = self.search.split_whitespace().map(str::to_lowercase).collect();
        let found = |shortcut: &Shortcut| {
            let texts = [shortcut.label(), shortcut.english(), shortcut.id(), &shown_keys(*shortcut)].map(str::to_lowercase);
            words.iter().all(|word| texts.iter().any(|text| text.contains(word.as_str())))
        };
        let custom = keymap::with(|keymap| *keymap != Keymap::default());
        Shortcut::ALL.into_iter().filter(found).map(Line::Action).chain(custom.then_some(Line::RestoreAll)).chain([Line::OpenFile]).collect()
    }

    /// Takes every key while a row waits for its new ones: nothing else reads them.
    fn record(&mut self, ctx: &egui::Context) {
        let (chords, lost) = ctx.input_mut(|i| {
            let held = i.modifiers;
            let pressed = i.events.iter().any(|e| matches!(e, Event::Key { pressed: true, .. }));
            let (mut chords, mut lost) = (Vec::new(), false);
            i.events.retain(|event| match event {
                Event::Key { pressed: true, .. } | Event::Copy | Event::Cut => {
                    chords.extend(crate::input::chord_of(event, held).filter(|(_, repeat)| !repeat).map(|(chord, _)| chord));
                    false
                }
                // Text for a paste with no press before it: a Ctrl+V all the same.
                Event::Paste(_) => {
                    if !pressed {
                        chords.push(Chord::new(Modifiers { command: true, ..held }, Key::V));
                    }
                    false
                }
                Event::Text(_) => false,
                Event::WindowFocused(false) => {
                    lost = true;
                    true
                }
                _ => true,
            });
            (chords, lost)
        });
        // egui moves the focus with Tab and the arrows at the end of the frame.
        ctx.memory_mut(|m| {
            if let Some(focused) = m.focused() {
                m.surrender_focus(focused);
            }
            m.move_focus(egui::FocusDirection::None);
        });
        if lost {
            self.recording = None;
        }
        for chord in chords {
            self.judge(chord);
        }
    }

    /// A chord pressed while recording.
    fn judge(&mut self, chord: Chord) {
        let Some(recording) = &mut self.recording else { return };
        if chord.key == Key::Escape {
            self.recording = None;
            return;
        }
        if let Some((pending, _)) = recording.conflict
            && chord == Chord::new(Modifiers::NONE, Key::Enter)
        {
            self.give(pending);
            return;
        }
        match chord.refusal() {
            // Held on the way to a chord.
            Some(Refusal::Modifier) => {}
            Some(refusal) => (recording.refused, recording.conflict) = (Some((chord, refusal)), None),
            None => match keymap::with(|keymap| keymap.holder(&chord)) {
                Some(holder) if holder == recording.shortcut => self.recording = None,
                Some(holder) => (recording.refused, recording.conflict) = (None, Some((chord, holder))),
                None => self.give(chord),
            },
        }
    }

    /// Saves `chord` for the recording row and stops recording.
    fn give(&mut self, chord: Chord) {
        let Some(Recording { shortcut, add, .. }) = self.recording.take() else { return };
        self.save(|text| {
            let mut chords = if add { Keymap::read(text).0.chords(shortcut).to_vec() } else { Vec::new() };
            chords.push(chord);
            keymap::assign(text, shortcut, &chords)
        });
    }

    fn save(&mut self, change: impl FnOnce(&str) -> String) {
        self.error = keymap::save(change).err();
    }

    fn act(&mut self, ask: Ask) -> Leave {
        let confirmed = std::mem::take(&mut self.confirming);
        let record = |shortcut, add| Some(Recording { shortcut, add, conflict: None, refused: None });
        match ask {
            Ask::Use(Line::Action(shortcut)) => {
                if self.recording.as_ref().is_none_or(|r| r.shortcut != shortcut) {
                    self.recording = record(shortcut, false);
                }
            }
            Ask::Add(shortcut) => self.recording = record(shortcut, true),
            Ask::Remove(shortcut) => self.save(|text| keymap::assign(text, shortcut, &[])),
            Ask::Restore(shortcut) => self.save(|text| keymap::assign(text, shortcut, shortcut.defaults())),
            Ask::Use(Line::RestoreAll) if confirmed => self.save(|text| keymap::edit(text, &Shortcut::ALL.map(|s| (s, None)))),
            Ask::Use(Line::RestoreAll) => self.confirming = true,
            Ask::Use(Line::OpenFile) => match keymap::file() {
                Ok(path) => {
                    if let Some(folder) = path.parent() {
                        return Leave::Show(FolderRequest { folder: folder.to_path_buf(), file: Some(path) });
                    }
                }
                Err(error) => self.error = Some(error),
            },
        }
        Leave::Stay
    }

    /// One frame of the page.
    pub(super) fn show(&mut self, ctx: &egui::Context) -> Leave {
        if self.recording() {
            self.record(ctx);
        }
        let keys = Keys::read(ctx);
        let lines = self.lines();
        let count = lines.len();
        self.picked = self.picked.min(count - 1);
        if keys.up || keys.down {
            // As in the options' rows: the arrows must not move the focus.
            ctx.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
            self.picked = (self.picked + if keys.down { 1 } else { count - 1 }) % count;
            self.confirming = false;
        }
        let picked = lines[self.picked];
        let ask = if keys.escape {
            if !std::mem::take(&mut self.confirming) {
                return Leave::Back;
            }
            None
        } else if keys.reset {
            self.confirming = false;
            match picked {
                Line::Action(shortcut) if is_custom(shortcut) => Some(Ask::Restore(shortcut)),
                _ => None,
            }
        } else {
            keys.enter.then_some(Ask::Use(picked))
        };
        if let Some(ask) = ask {
            match self.act(ask) {
                Leave::Stay => {}
                leave => return leave,
            }
        }
        self.draw(ctx, keys.up || keys.down)
    }

    /// Draws the window and runs what a click asked for; `follow` brings the
    /// line the arrows picked into view.
    fn draw(&mut self, ctx: &egui::Context, follow: bool) -> Leave {
        let lines = self.lines();
        self.picked = self.picked.min(lines.len() - 1);
        let frame = egui::Frame::popup(&ctx.global_style());
        let width = options::WIDTH.min(ctx.content_rect().width() - frame.total_margin().sum().x).max(0.0);
        let mut ask = None;
        let mut back = false;
        let mut typed = false;
        // Where the recording row and the restore line are: a click elsewhere drops them.
        let (mut recording_at, mut restore_at) = (None, None);
        let (picked, recording, confirming, error) = (self.picked, self.recording.as_ref(), self.confirming, self.error.as_deref());
        let search = &mut self.search;
        let modal = egui::Modal::new(egui::Id::new("lumen_options")).frame(frame).show(ctx, |ui| {
            ui.set_width(width);
            ui.style_mut().interaction.selectable_labels = false;
            back = options::header(ui, tr!("Keyboard Shortcuts"));
            ui.horizontal(|ui| {
                crate::ui::icons::magnifier(ui);
                let field = egui::TextEdit::singleline(search).id(field_id()).hint_text(tr!("Search shortcuts…")).desired_width(f32::INFINITY).frame(egui::Frame::NONE).show(ui);
                if recording.is_some() {
                    field.response.surrender_focus();
                } else if !field.response.has_focus() {
                    field.response.request_focus();
                }
                typed = field.response.changed();
            });
            ui.separator();
            if let Some(error) = error {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
            let room = (ctx.content_rect().height() - options::CHROME - 30.0).max(0.0);
            egui::ScrollArea::vertical().max_height(room).min_scrolled_height(room).show(ui, |ui| {
                for (index, &line) in lines.iter().enumerate() {
                    let lit = picked == index;
                    let response = match line {
                        Line::Action(shortcut) => {
                            let recording = recording.filter(|r| r.shortcut == shortcut);
                            let (asked, response) = action_row(ui, shortcut, lit, recording);
                            ask = asked.or(ask.take());
                            if recording.is_some() {
                                recording_at = Some(response.rect);
                            }
                            response
                        }
                        Line::RestoreAll | Line::OpenFile => {
                            let text = match line {
                                Line::OpenFile => tr!("Open the shortcuts file"),
                                _ if confirming => tr!("Use again to restore every shortcut"),
                                _ => tr!("Restore every shortcut"),
                            };
                            if line == Line::OpenFile {
                                ui.separator();
                            }
                            let response = text_row(ui, text, lit);
                            if response.clicked() {
                                ask = Some(Ask::Use(line));
                            }
                            if line == Line::RestoreAll {
                                restore_at = Some(response.rect);
                            }
                            response
                        }
                    };
                    if follow && lit {
                        response.scroll_to_me(None);
                    }
                }
                for note in keymap::notes() {
                    ui.colored_label(ui.visuals().warn_fg_color, note);
                }
            });
            ui.separator();
            ui.label(options::hints(ui.style(), footer_text()));
        });
        if typed {
            (self.picked, self.confirming) = (0, false);
        }
        // On the release, not the press: dropping the recording moves the rows.
        if let Some(at) = ctx.input(|i| i.pointer.any_click().then(|| i.pointer.interact_pos()).flatten()) {
            if recording_at.is_none_or(|rect| !rect.contains(at)) {
                self.recording = None;
            }
            if restore_at.is_none_or(|rect| !rect.contains(at)) {
                self.confirming = false;
            }
        }
        if back {
            return Leave::Back;
        }
        if let Some(ask) = ask {
            // What it changed shows next frame.
            ctx.request_repaint();
            match self.act(ask) {
                Leave::Stay => {}
                leave => return leave,
            }
        }
        if modal.should_close() { Leave::Close } else { Leave::Stay }
    }
}

/// A line of the page as a row that can be clicked, lit while picked.
fn row(ui: &mut egui::Ui, id: egui::Id, picked: bool, contents: impl FnOnce(&mut egui::Ui)) -> egui::Response {
    let line = egui::UiBuilder::new().id(id).sense(egui::Sense::click());
    ui.scope_builder(line, |ui| {
        ui.set_min_width(ui.available_width());
        let fill = options::light_if_picked(ui, picked);
        egui::Frame::new().fill(fill).corner_radius(crate::ui::theme::corners(ui.visuals(), 4)).inner_margin(egui::Margin::symmetric(8, 4)).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            contents(ui);
        });
    })
    .response
}

fn text_row(ui: &mut egui::Ui, text: &str, picked: bool) -> egui::Response {
    row(ui, egui::Id::new(("lumen_shortcuts_line", text)), picked, |ui| {
        ui.label(text);
    })
}

/// An action: its name, its keys and the buttons that change them; while it
/// records, what it waits for instead.
fn action_row(ui: &mut egui::Ui, shortcut: Shortcut, picked: bool, recording: Option<&Recording>) -> (Option<Ask>, egui::Response) {
    let mut ask = None;
    let response = row(ui, egui::Id::new(("lumen_shortcuts_row", shortcut.id())), picked, |ui| {
        ui.horizontal(|ui| {
            ui.label(shortcut.label());
            if recording.is_some() {
                return;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let slot = egui::Vec2::splat(ui.spacing().interact_size.y);
                let button = |ui: &mut egui::Ui, what: &str, symbol, hint| options::symbol_button(ui, egui::Id::new((what, shortcut.id())), symbol, hint).clicked();
                let keys = shown_keys(shortcut);
                // Right to left; an absent button keeps its slot, so the rows line up.
                if !is_custom(shortcut) {
                    ui.allocate_space(slot);
                } else if button(ui, "lumen_shortcuts_reset", options::RESET, tr!("Restore default setting.")) {
                    ask = Some(Ask::Restore(shortcut));
                }
                if keys.is_empty() {
                    ui.allocate_space(slot);
                } else if button(ui, "lumen_shortcuts_remove", options::REMOVE, tr!("Remove its keys")) {
                    ask = Some(Ask::Remove(shortcut));
                }
                if button(ui, "lumen_shortcuts_add", options::MORE, tr!("Add another key")) {
                    ask = Some(Ask::Add(shortcut));
                }
                if keys.is_empty() { ui.weak(tr!("None")) } else { ui.label(keys) };
            });
        });
        let Some(recording) = recording else { return };
        if let Some((chord, holder)) = recording.conflict {
            ui.label(tr!("{0} runs {1}: Enter gives it to {2}, Escape cancels", chord.shown(), holder.label(), shortcut.label()));
            return;
        }
        if let Some((chord, refusal)) = recording.refused {
            ui.colored_label(ui.visuals().warn_fg_color, tr!("{0} cannot be used: {1}", chord.shown(), refusal.reason()));
        }
        ui.label(tr!("Press the new keys, Escape cancels"));
    });
    if ask.is_none() && response.clicked() {
        ask = Some(Ask::Use(Line::Action(shortcut)));
    }
    (ask, response)
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use eframe::egui::{self, Color32, Event, Key, Modifiers};

    use crate::appearance::Appearance;
    use crate::behavior::Behavior;
    use crate::keymap::{self, Keymap, Shortcut};
    use crate::ui::options::{FolderRequest, Options};
    use crate::ui::testing::{run_on, shown_colour};
    use crate::ui::theme::Schemes;

    /// Tall enough for every row of the window and of the page.
    const SCREEN: egui::Rect = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(800.0, 2200.0));

    const ROW: &str = "Keyboard Shortcuts";
    const PROMPT: &str = "Press the new keys, Escape cancels";
    const RESTORE_ALL: &str = "Restore every shortcut";
    const CONFIRM: &str = "Use again to restore every shortcut";
    const OPEN_FILE: &str = "Open the shortcuts file";
    const FOOTER: &str = "Up Down to navigate · Enter to change · Ctrl+R to reset · Escape to go back";

    type Texts = Vec<(String, egui::Rect, Color32)>;

    struct Window {
        ctx: egui::Context,
        options: Options,
        schemes: Schemes,
        behavior: Behavior,
        /// The keymap file, in a folder of the test's own.
        path: PathBuf,
        /// The keys and texts the window left unread in the last frame.
        left: usize,
    }

    impl Window {
        /// The Options window on its rows, `file` as the keymap file.
        fn new(name: &str, file: Option<&[u8]>) -> Self {
            let path = crate::fs::ops::tests::fresh_fixture(name).join("keymap");
            if let Some(file) = file {
                std::fs::write(&path, file).unwrap();
            }
            keymap::open(path.clone());
            let mut window = Window { ctx: egui::Context::default(), options: Options::default(), schemes: Schemes::default(), behavior: Behavior::default(), path, left: 0 };
            // No fade: texts show in their own colours at once.
            window.ctx.all_styles_mut(|s| s.animation_time = 0.0);
            window.options.open();
            window.step(vec![]);
            window.step(vec![]);
            window
        }

        /// The window on the shortcuts page.
        fn page(name: &str, file: Option<&str>) -> Self {
            let mut window = Self::new(name, file.map(str::as_bytes));
            window.click(ROW);
            window
        }

        fn step(&mut self, events: Vec<Event>) -> Texts {
            let Window { ctx, options, schemes, behavior, left, .. } = self;
            let shapes = run_on(ctx, SCREEN, events, |ui| {
                options.show(ui.ctx(), schemes, &mut Appearance::default(), behavior, Path::new("/"), false);
                *left = ui.ctx().input(|i| i.events.iter().filter(|e| matches!(e, Event::Key { pressed: true, .. } | Event::Text(_) | Event::Copy | Event::Cut | Event::Paste(_))).count());
            })
            .1;
            fn collect(shape: &egui::Shape, texts: &mut Texts) {
                match shape {
                    egui::Shape::Text(t) => texts.push((t.galley.text().to_owned(), t.galley.rect.translate(t.pos.to_vec2()), shown_colour(t))),
                    egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| collect(s, texts)),
                    _ => {}
                }
            }
            let mut texts = Vec::new();
            shapes.iter().for_each(|s| collect(&s.shape, &mut texts));
            texts
        }

        fn draw(&mut self) -> Texts {
            self.step(vec![]);
            self.step(vec![])
        }

        fn click_at(&mut self, pos: egui::Pos2) -> Texts {
            let button = |pressed| Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
            self.step(vec![Event::PointerMoved(pos), button(true), button(false)]);
            self.draw()
        }

        fn click(&mut self, text: &str) -> Texts {
            let texts = self.draw();
            self.click_at(at(&texts, text).center())
        }

        /// Clicks the `symbol` button on the row of `label`.
        fn button(&mut self, label: &str, symbol: &str) -> Texts {
            let texts = self.draw();
            let row = at(&texts, label).center().y;
            let found = texts.iter().find(|(t, r, _)| t == symbol && (r.center().y - row).abs() < 4.0);
            let pos = found.unwrap_or_else(|| panic!("no {symbol} on {label:?}: {texts:?}")).1.center();
            self.click_at(pos)
        }

        /// A key pressed and let go.
        fn key(&mut self, modifiers: Modifiers, key: Key) -> Texts {
            let event = |pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers };
            self.step(vec![Event::ModifiersChanged(modifiers), event(true), event(false), Event::ModifiersChanged(Modifiers::NONE)]);
            self.draw()
        }

        fn file(&self) -> String {
            std::fs::read_to_string(&self.path).unwrap()
        }
    }

    const CTRL: Modifiers = Modifiers::COMMAND;

    fn at(texts: &Texts, text: &str) -> egui::Rect {
        texts.iter().find(|(t, ..)| t == text).map(|(_, r, _)| *r).unwrap_or_else(|| panic!("{text:?} not painted: {:?}", words(texts)))
    }

    fn painted(texts: &Texts, text: &str) -> bool {
        texts.iter().any(|(t, ..)| t == text)
    }

    fn words(texts: &Texts) -> Vec<&str> {
        texts.iter().map(|(t, ..)| t.as_str()).collect()
    }

    fn colour(texts: &Texts, text: &str) -> Color32 {
        texts.iter().find(|(t, ..)| t == text).map(|(.., c)| *c).unwrap_or_else(|| panic!("{text:?} not painted: {:?}", words(texts)))
    }

    /// What the row of `label` shows on its right, left to right.
    fn row(texts: &Texts, label: &str) -> Vec<String> {
        let name = at(texts, label);
        let mut right: Vec<_> = texts.iter().filter(|(_, r, _)| r.left() > name.right() && (r.center().y - name.center().y).abs() < 4.0).collect();
        right.sort_by(|a, b| a.1.left().total_cmp(&b.1.left()));
        right.into_iter().map(|(t, ..)| t.clone()).collect()
    }

    fn in_use(shortcut: Shortcut) -> String {
        keymap::with(|k| k.chords(shortcut).iter().map(|c| c.written()).collect::<Vec<_>>().join(" "))
    }

    #[test]
    fn the_options_row_is_the_last_and_says_whether_the_shortcuts_are_the_default_ones() {
        // The control sits halfway down the row's two lines.
        let on_row = |texts: &Texts, control: &str| {
            let (control, name) = (at(texts, control), at(texts, ROW));
            control.left() > name.right() && control.top() >= name.top() && control.top() < name.bottom() + name.height()
        };
        let mut window = Window::new("shortcuts-row-default", None);
        let texts = window.draw();
        assert!(!painted(&texts, "Custom ›"));
        assert!(texts.iter().any(|(t, r, _)| t == "Default ›" && r.top() > at(&texts, ROW).top() && r.top() < at(&texts, ROW).bottom() + 20.0));
        assert!(at(&texts, ROW).top() > at(&texts, "Show File Extension").top(), "after the other behavior rows");
        let mut window = Window::new("shortcuts-row-custom", Some(b"new_tab = Ctrl+J"));
        let texts = window.draw();
        assert!(on_row(&texts, "Custom ›"));
        assert!(!painted(&texts, "↺"), "no reset icon on the row");
    }

    #[test]
    fn ctrl_r_on_the_options_row_changes_nothing() {
        let mut window = Window::new("shortcuts-row-ctrl-r", Some(b"new_tab = Ctrl+J"));
        window.step(vec![Event::Text("shortcut".into())]);
        window.key(CTRL, Key::R);
        assert_eq!((window.file(), in_use(Shortcut::NewTab)), ("new_tab = Ctrl+J".to_owned(), "Ctrl+J".to_owned()));
    }

    #[test]
    fn the_options_row_is_found_by_its_words_in_english_and_spanish() {
        for search in ["key", "keyboard", "shortcut", "hotkey", "keymap", "binding", "tecla", "teclado", "atajo", "combinación"] {
            let mut window = Window::new("shortcuts-row-search", None);
            window.step(vec![Event::Text(search.into())]);
            let texts = window.draw();
            assert!(painted(&texts, ROW), "{search}: {:?}", words(&texts));
        }
    }

    #[test]
    fn the_page_lists_every_action_in_order_with_its_keys_under_a_back_button() {
        let mut window = Window::page("shortcuts-page", Some("toggle_hidden = none"));
        let texts = window.draw();
        for text in ["‹", ROW, "Search shortcuts…", OPEN_FILE, FOOTER] {
            at(&texts, text);
        }
        assert!(!painted(&texts, "Show File Extension"), "instead of the options");
        let tops: Vec<f32> = Shortcut::ALL.iter().map(|s| at(&texts, s.label()).top()).collect();
        assert!(tops.windows(2).all(|w| w[0] < w[1]), "in reading order: {tops:?}");
        assert!(tops[tops.len() - 1] < at(&texts, OPEN_FILE).top());
        assert_eq!(row(&texts, "Zoom In"), ["Ctrl++  Ctrl+=", "+", "×"], "every key");
        assert_eq!(row(&texts, "Hidden Files"), ["None", "+", "↺"], "no keys: nothing to remove");
        assert_eq!(row(&texts, "New Tab"), ["Ctrl+T", "+", "×"], "default: nothing to restore");
        assert_eq!(colour(&texts, "None"), window.ctx.global_style().visuals.weak_text_color(), "faint");
    }

    #[test]
    fn restore_every_shortcut_is_offered_only_when_something_is_custom() {
        let mut window = Window::page("shortcuts-page-default", None);
        assert!(!painted(&window.draw(), RESTORE_ALL));
        let mut window = Window::page("shortcuts-page-custom", Some("new_tab = Ctrl+J"));
        let texts = window.draw();
        assert!(at(&texts, RESTORE_ALL).top() < at(&texts, OPEN_FILE).top());
    }

    #[test]
    fn the_back_button_and_escape_leave_the_page_for_its_row() {
        for leave in [0, 1] {
            let mut window = Window::page("shortcuts-page-back", None);
            let texts = if leave == 0 { window.click("‹") } else { window.key(Modifiers::NONE, Key::Escape) };
            assert!(painted(&texts, "Show File Extension") && !painted(&texts, OPEN_FILE), "back on the rows");
            assert!(window.options.is_open());
            let texts = window.key(Modifiers::NONE, Key::Enter);
            assert!(painted(&texts, OPEN_FILE), "the row is still the picked one");
        }
    }

    #[test]
    fn the_search_narrows_the_actions_by_label_file_word_and_keys() {
        let shown = |search: &str| {
            let mut window = Window::page("shortcuts-search", None);
            window.step(vec![Event::Text(search.into())]);
            let texts = window.draw();
            Shortcut::ALL.iter().filter(|s| painted(&texts, s.label())).map(|s| s.id()).collect::<Vec<_>>()
        };
        assert_eq!(shown("closed tab"), ["reopen_tab"], "by label");
        assert_eq!(shown("TOGGLE_SIDE"), ["toggle_side_panel"], "by the file's word, any case");
        assert_eq!(shown("ctrl+shift+n"), ["new_folder"], "by keys");
        assert_eq!(shown("zzz"), Vec::<&str>::new());
        crate::i18n::set(crate::i18n::Lang::Es);
        let mut window = Window::new("shortcuts-search-es", None);
        window.click("Atajos de teclado");
        window.step(vec![Event::Text("reopen".into())]);
        let by_english = window.draw();
        let mut window = Window::new("shortcuts-search-es", None);
        window.click("Atajos de teclado");
        window.step(vec![Event::Text("volver cerrada".into())]);
        let by_spanish = window.draw();
        crate::i18n::set(crate::i18n::Lang::En);
        for texts in [by_english, by_spanish] {
            assert!(painted(&texts, "Volver a abrir la pestaña cerrada") && !painted(&texts, "Cerrar pestaña"), "{:?}", words(&texts));
        }
    }

    #[test]
    fn a_click_on_a_row_records_keys_that_replace_its_keys_and_saves_them_at_once() {
        let mut window = Window::page("shortcuts-record", Some("# mine\nzoom_in = Ctrl+J Ctrl+K\nfly = 1\n"));
        let texts = window.click("Zoom In");
        assert!(at(&texts, PROMPT).top() > at(&texts, "Zoom In").top());
        assert_eq!(row(&texts, "Zoom In"), Vec::<String>::new());
        let texts = window.key(CTRL, Key::U);
        assert_eq!(window.file(), "# mine\nzoom_in = Ctrl+U\nfly = 1\n");
        assert_eq!(in_use(Shortcut::ZoomIn), "Ctrl+U");
        assert!(!painted(&texts, PROMPT), "it stops");
        assert_eq!(row(&texts, "Zoom In"), ["Ctrl+U", "+", "×", "↺"]);
    }

    #[test]
    fn enter_records_the_picked_row_and_neither_it_nor_a_key_repeat_counts() {
        let mut window = Window::page("shortcuts-record-enter", None);
        let ctrl_j = Event::Key { key: Key::J, physical_key: None, pressed: true, repeat: false, modifiers: CTRL };
        // Held since before the recording: egui marks its next presses as repeats.
        window.step(vec![ctrl_j.clone()]);
        window.key(Modifiers::NONE, Key::ArrowDown);
        let held = |repeat| Event::Key { key: Key::Enter, physical_key: None, pressed: true, repeat, modifiers: Modifiers::NONE };
        window.step(vec![held(false)]);
        window.step(vec![held(true)]);
        let texts = window.draw();
        assert!(at(&texts, PROMPT).top() > at(&texts, "Toggle Fullscreen").top() && at(&texts, PROMPT).top() < at(&texts, "Go To").top(), "the second row");
        let texts = window.step(vec![ctrl_j]);
        assert!(painted(&texts, PROMPT), "still waiting");
        assert!(!window.path.exists(), "nothing saved");
    }

    #[test]
    fn a_missing_file_is_started_from_the_commented_one() {
        let mut window = Window::page("shortcuts-record-new-file", None);
        window.click("Close Tab");
        window.key(CTRL, Key::J);
        assert_eq!(window.file(), format!("{}close_tab = Ctrl+J\n", keymap::starter()));
    }

    #[test]
    fn plus_records_one_more_key() {
        let mut window = Window::page("shortcuts-add", Some("new_tab = Ctrl+J\n"));
        window.button("New Tab", "+");
        let texts = window.key(CTRL, Key::K);
        assert_eq!(window.file(), "new_tab = Ctrl+J Ctrl+K\n");
        assert_eq!(row(&texts, "New Tab"), ["Ctrl+J  Ctrl+K", "+", "×", "↺"]);
    }

    #[test]
    fn while_recording_nothing_else_reads_the_keyboard() {
        let mut window = Window::page("shortcuts-record-only", None);
        window.click("New Tab");
        window.step(vec![Event::Text("zzz".into())]);
        assert_eq!(window.left, 0);
        window.key(Modifiers::NONE, Key::ArrowDown);
        let texts = window.draw();
        assert!(painted(&texts, "Close Tab") && painted(&texts, "Search shortcuts…"), "the search took no text and the pick did not move");
        window.step(vec![Event::ModifiersChanged(CTRL), Event::Key { key: Key::R, physical_key: None, pressed: true, repeat: false, modifiers: CTRL }]);
        assert_eq!(window.left, 0);
        assert_eq!(in_use(Shortcut::NewTab), "Ctrl+R", "Ctrl+R is a key to record there, not a reset");
    }

    #[test]
    fn escape_stops_recording_and_keeps_the_window_and_the_keys() {
        let mut window = Window::page("shortcuts-record-escape", None);
        window.click("New Tab");
        let texts = window.key(CTRL, Key::Escape);
        assert!(!painted(&texts, PROMPT) && painted(&texts, OPEN_FILE), "still on the page");
        assert!(!window.path.exists() && in_use(Shortcut::NewTab) == "Ctrl+T");
    }

    #[test]
    fn modifier_keys_alone_are_waited_for() {
        let mut window = Window::page("shortcuts-record-modifiers", None);
        window.click("New Tab");
        let mut texts = Vec::new();
        for key in [Key::ControlLeft, Key::ShiftRight, Key::AltLeft] {
            texts = window.key(CTRL, key);
        }
        assert!(painted(&texts, PROMPT));
        assert!(!texts.iter().any(|(t, ..)| t.contains("cannot be used")), "{:?}", words(&texts));
    }

    #[test]
    fn the_clipboard_events_and_a_lone_paste_count_as_their_keys() {
        for (event, held, written, runs) in [
            (Event::Copy, CTRL, "Ctrl+C", "Copy"),
            (Event::Cut, CTRL, "Ctrl+X", "Cut"),
            (Event::Paste("text".into()), CTRL, "Ctrl+V", "Paste"),
        ] {
            let mut window = Window::page("shortcuts-record-clipboard", None);
            window.click("New Tab");
            window.step(vec![Event::ModifiersChanged(held), event]);
            assert_eq!(window.left, 0, "{written}");
            let texts = window.draw();
            at(&texts, &format!("{written} runs {runs}: Enter gives it to New Tab, Escape cancels"));
        }
    }

    #[test]
    fn a_refused_chord_says_why_and_keeps_recording() {
        let mut window = Window::page("shortcuts-record-refused", None);
        window.click("New Tab");
        let texts = window.key(Modifiers::NONE, Key::J);
        at(&texts, "J cannot be used: a key that types text needs Ctrl or Alt");
        assert!(painted(&texts, PROMPT) && !window.path.exists());
        let texts = window.key(Modifiers::NONE, Key::Enter);
        at(&texts, "Enter cannot be used: it is one of the keys that move around");
        window.key(CTRL, Key::J);
        assert_eq!(in_use(Shortcut::NewTab), "Ctrl+J", "the next one counts");
    }

    #[test]
    fn a_chord_another_action_has_is_given_only_after_enter() {
        let mut window = Window::page("shortcuts-conflict", Some("# mine\nfly = 1\nnew_tab = Ctrl+J\n"));
        window.click("Close Tab");
        let texts = window.key(CTRL, Key::J);
        at(&texts, "Ctrl+J runs New Tab: Enter gives it to Close Tab, Escape cancels");
        assert_eq!(window.file(), "# mine\nfly = 1\nnew_tab = Ctrl+J\n", "not yet");
        let texts = window.key(Modifiers::NONE, Key::Enter);
        assert_eq!(window.file(), "# mine\nfly = 1\nnew_tab = none\nclose_tab = Ctrl+J\n");
        assert_eq!((in_use(Shortcut::CloseTab), in_use(Shortcut::NewTab)), ("Ctrl+J".to_owned(), String::new()));
        assert_eq!((row(&texts, "Close Tab")[0].as_str(), row(&texts, "New Tab")[0].as_str()), ("Ctrl+J", "None"));
    }

    #[test]
    fn a_conflict_is_left_with_escape_or_judged_anew_with_another_chord() {
        let mut window = Window::page("shortcuts-conflict-escape", None);
        window.click("Close Tab");
        window.key(CTRL, Key::T);
        let texts = window.key(Modifiers::NONE, Key::Escape);
        assert!(!painted(&texts, PROMPT) && painted(&texts, OPEN_FILE) && !window.path.exists());
        window.click("Close Tab");
        window.key(CTRL, Key::T);
        let texts = window.key(CTRL, Key::H);
        at(&texts, "Ctrl+H runs Hidden Files: Enter gives it to Close Tab, Escape cancels");
        assert!(!texts.iter().any(|(t, ..)| t.starts_with("Ctrl+T runs")), "only the last one");
        let texts = window.key(CTRL, Key::J);
        assert!(!painted(&texts, PROMPT), "a free one is saved at once");
        assert!(window.file().ends_with("\nclose_tab = Ctrl+J\n"));
    }

    #[test]
    fn a_chord_the_action_already_has_just_stops() {
        let mut window = Window::page("shortcuts-record-own", None);
        window.click("Zoom In");
        let texts = window.key(CTRL, Key::Equals);
        assert!(!painted(&texts, PROMPT) && !window.path.exists());
        assert_eq!(in_use(Shortcut::ZoomIn), "Ctrl+Plus Ctrl+=", "both kept");
    }

    #[test]
    fn a_click_elsewhere_or_the_window_losing_the_focus_stops_recording() {
        let mut window = Window::page("shortcuts-record-stops", None);
        window.click("New Tab");
        assert!(!painted(&window.click(FOOTER), PROMPT));
        window.click("New Tab");
        let texts = window.click("Search shortcuts…");
        assert!(!painted(&texts, PROMPT));
        window.click("New Tab");
        window.step(vec![Event::WindowFocused(false)]);
        assert!(!painted(&window.draw(), PROMPT));
        window.click("New Tab");
        let texts = window.click("Close Tab");
        assert!(at(&texts, PROMPT).top() > at(&texts, "Close Tab").top(), "a click on another row records that one");
        window.key(CTRL, Key::J);
        assert_eq!(in_use(Shortcut::CloseTab), "Ctrl+J");
        assert_eq!(in_use(Shortcut::NewTab), "Ctrl+T");
    }

    #[test]
    fn the_cross_removes_an_actions_keys_and_the_arrow_restores_them() {
        let mut window = Window::page("shortcuts-remove", Some("# mine\n"));
        let texts = window.button("New Tab", "×");
        assert_eq!(window.file(), "# mine\nnew_tab = none\n");
        assert_eq!(row(&texts, "New Tab"), ["None", "+", "↺"]);
        assert!(!painted(&texts, PROMPT), "a button does not record");
        let texts = window.button("New Tab", "↺");
        assert_eq!(window.file(), "# mine\n");
        assert_eq!((row(&texts, "New Tab"), in_use(Shortcut::NewTab)), (vec!["Ctrl+T".to_owned(), "+".to_owned(), "×".to_owned()], "Ctrl+T".to_owned()));
    }

    #[test]
    fn ctrl_r_restores_the_picked_row_only() {
        let mut window = Window::page("shortcuts-ctrl-r", Some("minimize = F3\ntoggle_maximize = F4\n"));
        window.key(CTRL, Key::R);
        assert_eq!(window.file(), "toggle_maximize = F4\n");
        assert_eq!((in_use(Shortcut::Minimize), in_use(Shortcut::ToggleMaximize)), ("Alt+M".to_owned(), "F4".to_owned()));
        window.key(CTRL, Key::R);
        assert_eq!(window.file(), "toggle_maximize = F4\n", "nothing to restore there");
    }

    #[test]
    fn restore_every_shortcut_asks_once_more_and_keeps_the_other_lines() {
        let file = "# mine\nfly = 1\nnew_tab = Ctrl+J\nclose_tab = none\n";
        let mut window = Window::page("shortcuts-restore-all", Some(file));
        let texts = window.click(RESTORE_ALL);
        at(&texts, CONFIRM);
        assert_eq!(window.file(), file, "not yet");
        let texts = window.click(CONFIRM);
        assert_eq!(window.file(), "# mine\nfly = 1\n");
        assert_eq!(keymap::with(Keymap::clone), Keymap::default());
        assert!(!painted(&texts, RESTORE_ALL) && !painted(&texts, CONFIRM), "nothing custom left");
    }

    #[test]
    fn anything_else_cancels_the_confirmation_and_enter_twice_confirms_it() {
        let file = "new_tab = Ctrl+J\n";
        for other in ["arrow", "escape", "click", "typing", "row"] {
            let mut window = Window::page("shortcuts-restore-cancel", Some(file));
            window.click(RESTORE_ALL);
            let texts = match other {
                "arrow" => window.key(Modifiers::NONE, Key::ArrowDown),
                "escape" => window.key(Modifiers::NONE, Key::Escape),
                "click" => window.click(FOOTER),
                "row" => window.click("New Tab"),
                _ => {
                    window.step(vec![Event::Text("e".into())]);
                    window.draw()
                }
            };
            assert!(painted(&texts, RESTORE_ALL) && !painted(&texts, CONFIRM), "{other}: {:?}", words(&texts));
            assert!(painted(&texts, OPEN_FILE), "{other}: still on the page");
            assert_eq!(window.file(), file, "{other}");
        }
        let mut window = Window::page("shortcuts-restore-keys", Some(file));
        // Up from the first row wraps to the last line, the one before it restores.
        window.key(Modifiers::NONE, Key::ArrowUp);
        window.key(Modifiers::NONE, Key::ArrowUp);
        at(&window.key(Modifiers::NONE, Key::Enter), CONFIRM);
        window.key(Modifiers::NONE, Key::Enter);
        assert_eq!(window.file(), "");
    }

    #[test]
    fn open_the_shortcuts_file_makes_it_closes_the_window_and_asks_for_its_folder() {
        let mut window = Window::page("shortcuts-open", None);
        window.click(OPEN_FILE);
        assert!(!window.options.is_open());
        assert_eq!(window.file(), keymap::starter());
        let folder = window.path.parent().unwrap().to_path_buf();
        assert_eq!(window.options.take_folder_request(), Some(FolderRequest { folder, file: Some(window.path.clone()) }));
        let mut window = Window::page("shortcuts-open-existing", Some("# mine"));
        window.click(OPEN_FILE);
        assert_eq!(window.file(), "# mine", "left as it is");
        assert!(window.options.take_folder_request().is_some());
    }

    #[test]
    fn the_files_notes_show_under_the_lines_in_the_warning_colour() {
        let mut window = Window::page("shortcuts-notes", Some("fly = Ctrl+J"));
        let texts = window.draw();
        let note = "line 1: unknown action “fly”";
        assert!(at(&texts, note).top() > at(&texts, OPEN_FILE).top());
        assert_eq!(colour(&texts, note), window.ctx.global_style().visuals.warn_fg_color);
    }

    #[test]
    fn a_save_that_fails_says_why_and_changes_neither_the_file_nor_the_keys() {
        let file = "new_tab = Ctrl+J\n";
        let mut window = Window::page("shortcuts-write-fails", Some(file));
        // The temporary file the write goes through cannot be made.
        std::fs::create_dir(window.path.with_file_name("keymap.lumen-tmp")).unwrap();
        window.click("New Tab");
        let texts = window.key(CTRL, Key::K);
        let said = texts.iter().find(|(t, ..)| t.starts_with("Cannot write ")).unwrap_or_else(|| panic!("{:?}", words(&texts)));
        assert_eq!(said.2, window.ctx.global_style().visuals.error_fg_color);
        assert_eq!((window.file(), in_use(Shortcut::NewTab)), (file.to_owned(), "Ctrl+J".to_owned()));
        assert!(!painted(&texts, PROMPT) && window.options.is_open());
        std::fs::remove_dir(window.path.with_file_name("keymap.lumen-tmp")).unwrap();
        let texts = window.button("New Tab", "×");
        assert!(!texts.iter().any(|(t, ..)| t.starts_with("Cannot write ")), "gone once a save works");
    }

    #[test]
    fn a_file_that_cannot_be_read_is_not_overwritten() {
        let mut window = Window::page("shortcuts-unreadable", Some("new_tab = Ctrl+J\n"));
        std::fs::write(&window.path, b"new_tab = \xff").unwrap();
        let texts = window.button("New Tab", "×");
        let said = "the file cannot be read: it is not UTF-8 text";
        assert_eq!(colour(&texts, said), window.ctx.global_style().visuals.error_fg_color);
        assert_eq!(std::fs::read(&window.path).unwrap(), b"new_tab = \xff");
        assert_eq!(in_use(Shortcut::NewTab), "Ctrl+J");
    }

    #[test]
    fn without_a_settings_folder_a_change_says_it_cannot_be_kept() {
        // No `keymap::open`: there is nowhere to write.
        let mut window = Window { ctx: egui::Context::default(), options: Options::default(), schemes: Schemes::default(), behavior: Behavior::default(), path: PathBuf::new(), left: 0 };
        window.options.open();
        window.draw();
        window.click(ROW);
        let texts = window.button("New Tab", "×");
        at(&texts, "there is no settings folder to keep the file in");
        assert_eq!(in_use(Shortcut::NewTab), "Ctrl+T");
        let texts = window.click(OPEN_FILE);
        assert!(window.options.is_open() && painted(&texts, "there is no settings folder to keep the file in"));
    }

    #[cfg(unix)]
    #[test]
    fn a_save_writes_through_a_link_to_the_file() {
        let mut window = Window::page("shortcuts-link", None);
        let target = window.path.with_file_name("dotfiles-keymap");
        std::fs::write(&target, "# mine\n").unwrap();
        std::os::unix::fs::symlink(&target, &window.path).unwrap();
        window.click("New Tab");
        window.key(CTRL, Key::J);
        assert!(window.path.is_symlink());
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "# mine\nnew_tab = Ctrl+J\n");
    }
}
