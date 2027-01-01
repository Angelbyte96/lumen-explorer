//! The Lumen Setup screen: the logo, the
//! version, where Lumen is installed, four switches, then Modify (or
//! Install), then Uninstall and Back side by side in one row, and the note
//! as a card under them. What the switches do is the platform's [`System`];
//! this only shows the machine's state and asks for changes. Where Lumen
//! comes from its installer the switches are read-only, and Modify and
//! Install give way to the download page, beside the update check for the
//! installer's own install. A window too short for that column
//! gets a compact one: a small logo beside the name, smaller gaps, the path
//! and the buttons in shared rows.

use std::path::PathBuf;

use eframe::egui;

use crate::i18n::tr;
use crate::menu::MenuIcon;
use crate::setup::{Origin, Switches, System};
use crate::ui::theme;

/// The column the screen is drawn in.
const WIDTH: f32 = 560.0;
/// The size of the logo's side.
const LOGO: f32 = 132.0;
/// The same in the compact layout, and the height of its header.
const SMALL_LOGO: f32 = 60.0;
/// Between the small logo and the name.
const LOGO_GAP: f32 = 14.0;
/// The size of the big text buttons (Modify, Uninstall, Back).
const BUTTON_TEXT: f32 = 22.0;
/// The side of a bottom action (Back, Uninstall): a round icon button.
const BADGE: f32 = 44.0;
/// Between the two bottom actions.
const ACTION_GAP: f32 = 20.0;
/// How much of its action's colour a badge shows at rest: see-through, light.
const BADGE_IDLE: f32 = 0.28;
/// How much of it a hovered badge shows: stronger, so the pointer shows.
const BADGE_HOVER: f32 = 0.55;
/// The size of the note's text.
const NOTE_TEXT: f32 = 16.0;
/// The side of the note's mark.
const NOTE_ICON: f32 = 18.0;
/// Between the note's mark and its text.
const NOTE_GAP: f32 = 10.0;
/// Around the note's text, inside its card.
const NOTE_PAD: egui::Vec2 = egui::vec2(14.0, 10.0);
/// How round the note's card is.
const NOTE_CORNERS: u8 = 8;
/// How much of the strong colour the note's card shows over the panel: barely
/// lighter in a dark scheme, barely darker in a light one.
const NOTE_FILL: f32 = 0.06;
/// How long the update button spins before Install is sent, so the
/// spinner is seen before the copy holds the window.
const SPIN_LEAD: f64 = 0.25;
/// How long the check takes to draw itself.
const CHECK_DRAW: f64 = 0.35;
/// What the user asked for, read by [`SetupScreen::handle`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetupEvent {
    Back,
    /// Apply the switches.
    Modify,
    /// Copy the running Lumen to the folder (a first install or an update).
    Install,
    /// Uninstall was pressed: ask first.
    AskUninstall,
    CancelUninstall,
    Uninstall,
    /// The folder button: show where Lumen is installed.
    OpenFolder,
    /// After uninstalling the running copy: close Lumen.
    Close,
    /// The update button: ask GitHub for a newer release.
    #[cfg(any(windows, target_os = "linux"))]
    CheckForUpdates,
    /// The update button: download the newer release and restart into it.
    #[cfg(any(windows, target_os = "linux"))]
    Update,
    /// Show the page to download from: a newer release Setup does not
    /// install, or the releases where Lumen comes from its installer.
    OpenDownloadPage,
    /// The update waits after a failed operation: restart into it now.
    #[cfg(any(windows, target_os = "linux"))]
    Restart,
}

/// What the check for updates shows, kept by the app across openings of Setup.
#[cfg(any(windows, target_os = "linux"))]
#[derive(Debug, Clone, Default)]
pub struct UpdateCheck {
    pub status: crate::setup::update::Status,
    /// A file operation runs: the restart waits for it.
    pub working: bool,
    /// Setup can put the new version in place itself (on x86_64).
    pub installs: bool,
    /// The automatic restart was called off.
    pub held: bool,
}

/// What the app does after an event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Back to the folder list.
    Back,
    /// Back to the folder list, in this folder.
    OpenFolder(PathBuf),
    /// Close the window.
    Close,
}

/// The update button ("Install this copy over …"): idle, installing, or done.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Update {
    Idle,
    /// Pressed at `since`: the spinner turns, and Install is sent once, [`SPIN_LEAD`] later.
    Busy { since: f64, sent: bool },
    /// Installed. `since` is stamped by the first frame that draws it, the
    /// check is drawn from there.
    Done { since: Option<f64> },
}

/// The line under the buttons after a change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Note {
    Done(String),
    Failed(String),
}

pub struct SetupScreen {
    origin: Origin,
    /// The switches as the machine has them.
    now: Switches,
    /// The switches as shown: Modify makes `now` this.
    pub want: Switches,
    /// The folder Install copies Lumen to, as typed.
    pub dir: String,
    note: Option<Note>,
    asking_uninstall: bool,
    /// The question was just asked: the next frame scrolls to its answers.
    reveal_question: bool,
    /// The running copy was uninstalled: only Close is left.
    uninstalled: bool,
    /// Lumen comes from its installer ([`crate::setup::BY_INSTALLER`]): of
    /// what Setup does, only Uninstall changes the machine.
    by_installer: bool,
    /// The installer's own uninstaller removes the installed copy.
    has_uninstaller: bool,
    update: Update,
    #[cfg(any(windows, target_os = "linux"))]
    pub check: UpdateCheck,
    /// When "up to date" was first drawn: its check draws itself from there.
    #[cfg(any(windows, target_os = "linux"))]
    checked_at: Option<f64>,
    logo: Option<egui::TextureHandle>,
    /// How much taller than its viewport the last frame's content was.
    #[cfg(test)]
    overflow: f32,
}

impl SetupScreen {
    pub fn open(system: &dyn System) -> Self {
        let origin = system.origin();
        let now = system.read();
        let has_uninstaller = system.has_uninstaller();
        let (want, dir) = match &origin {
            Origin::NotInstalled { default_dir } => {
                (Switches::INSTALL, default_dir.display().to_string())
            }
            Origin::Installed { record, .. } => (now, record.dir.display().to_string()),
            Origin::Package { exe } => (now, exe.parent().unwrap_or(exe).display().to_string()),
        };
        Self {
            origin,
            now,
            want,
            dir,
            note: None,
            asking_uninstall: false,
            reveal_question: false,
            uninstalled: false,
            by_installer: false,
            has_uninstaller,
            update: Update::Idle,
            #[cfg(any(windows, target_os = "linux"))]
            check: UpdateCheck::default(),
            #[cfg(any(windows, target_os = "linux"))]
            checked_at: None,
            logo: None,
            #[cfg(test)]
            overflow: 0.0,
        }
    }

    /// The screen of a Lumen that comes from its installer, or not.
    pub fn by_installer(self, by_installer: bool) -> Self {
        Self { by_installer, ..self }
    }

    #[cfg(test)]
    pub fn origin(&self) -> &Origin {
        &self.origin
    }

    #[cfg(test)]
    pub fn note(&self) -> Option<&Note> {
        self.note.as_ref()
    }

    #[cfg(test)]
    pub fn update(&self) -> Update {
        self.update
    }

    /// The update button was pressed at `now`: it spins and [`Self::tick`]
    /// sends Install.
    fn press_update(&mut self, now: f64) {
        if self.update == Update::Idle {
            self.update = Update::Busy { since: now, sent: false };
        }
    }

    /// Moves the update button on at `now`; Install once the spinner has shown.
    fn tick(&mut self, now: f64) -> Option<SetupEvent> {
        match &mut self.update {
            Update::Busy { since, sent } if !*sent && now - *since >= SPIN_LEAD => {
                *sent = true;
                Some(SetupEvent::Install)
            }
            Update::Done { since: since @ None } => {
                *since = Some(now);
                None
            }
            _ => None,
        }
    }

    /// Whether Install now means the update button: another copy is installed.
    fn updating(&self) -> bool {
        matches!(self.origin, Origin::Installed { running_it: false, .. })
    }

    /// Reads the machine again, keeping the note.
    fn reload(&mut self, system: &dyn System) {
        let note = self.note.take();
        *self = Self {
            note,
            by_installer: self.by_installer,
            update: self.update,
            logo: self.logo.take(),
            ..Self::open(system)
        };
    }

    /// The folder Install copies Lumen to: the installed one, else as typed.
    fn install_dir(&self) -> PathBuf {
        match &self.origin {
            Origin::Installed { record, .. } => record.dir.clone(),
            _ => PathBuf::from(self.dir.trim()),
        }
    }

    /// The folder of the installed copy, when it is the one running.
    #[cfg(any(windows, target_os = "linux"))]
    pub fn installed_dir(&self) -> Option<PathBuf> {
        match &self.origin {
            Origin::Installed { record, running_it: true } => Some(record.dir.clone()),
            _ => None,
        }
    }

    /// Shows why the check, the update or the download page failed.
    pub fn fail(&mut self, why: String) {
        self.note = Some(Note::Failed(why));
    }

    /// Shows how something begun before this screen covered the list ended.
    #[cfg(target_os = "linux")]
    pub fn tell(&mut self, text: String) {
        self.note = Some(Note::Done(text));
    }

    pub fn handle(&mut self, system: &dyn System, event: SetupEvent) -> Option<Outcome> {
        match event {
            #[cfg(any(windows, target_os = "linux"))]
            // The app runs these: here the last failure just leaves the screen.
            SetupEvent::CheckForUpdates | SetupEvent::Update | SetupEvent::Restart => self.note = None,
            SetupEvent::OpenDownloadPage => self.note = None,
            SetupEvent::Back => return Some(Outcome::Back),
            SetupEvent::Close => return Some(Outcome::Close),
            SetupEvent::OpenFolder => return Some(Outcome::OpenFolder(PathBuf::from(&self.dir))),
            SetupEvent::AskUninstall => {
                // The installer may have run since Setup opened: the question is about what is there now.
                if self.by_installer {
                    self.reload(system);
                }
                self.asking_uninstall = true;
                self.reveal_question = true;
            }
            SetupEvent::CancelUninstall => self.asking_uninstall = false,
            // The installer does both.
            SetupEvent::Modify | SetupEvent::Install if self.by_installer => {}
            SetupEvent::Modify => {
                self.note = Some(match system.apply(self.want) {
                    Ok(()) => Note::Done(tr!("Changes applied.").into()),
                    Err(err) => Note::Failed(err),
                });
                // After a failure the switches show what the machine has.
                self.reload(system);
            }
            SetupEvent::Install => {
                let dir = self.install_dir();
                let want = self.want;
                let update = self.updating();
                let result = system.install(&dir, want);
                self.update = match &result {
                    Ok(()) if update => Update::Done { since: None },
                    _ => Update::Idle,
                };
                self.note = Some(match result {
                    Ok(()) => Note::Done(tr!("Lumen {0} is installed in {1}.", env!("CARGO_PKG_VERSION"), dir.display())),
                    Err(err) => Note::Failed(err),
                });
                let typed = self.dir.clone();
                self.reload(system);
                if matches!(self.origin, Origin::NotInstalled { .. }) {
                    // A failed install keeps what was typed and chosen.
                    (self.dir, self.want) = (typed, want);
                }
            }
            // Changed while the question was up: it is asked again, about what there is now.
            SetupEvent::Uninstall if self.by_installer && self.has_uninstaller != system.has_uninstaller() => {
                self.reload(system);
                self.asking_uninstall = true;
                self.reveal_question = true;
            }
            SetupEvent::Uninstall => {
                let running_it = matches!(
                    self.origin,
                    Origin::Installed {
                        running_it: true,
                        ..
                    }
                );
                match system.uninstall() {
                    // Only started: it waits for this Lumen to close.
                    Ok(()) if self.has_uninstaller && running_it => return Some(Outcome::Close),
                    Ok(()) if self.has_uninstaller => self.note = Some(Note::Done(tr!("Lumen's uninstaller is open.").into())),
                    Ok(()) if running_it => {
                        self.uninstalled = true;
                        self.note = Some(Note::Done(
                            tr!("Lumen was uninstalled; your settings stay. Close Lumen to finish.")
                                .into(),
                        ));
                    }
                    Ok(()) => {
                        self.note = Some(Note::Done(
                            tr!("Lumen was uninstalled; your settings stay.").into(),
                        ));
                        self.reload(system);
                    }
                    Err(err) => {
                        self.note = Some(Note::Failed(err));
                        self.reload(system);
                    }
                }
                self.asking_uninstall = false;
            }
        }
        None
    }

    /// Draws the screen; Escape is Back.
    pub fn show(&mut self, ui: &mut egui::Ui) -> Option<SetupEvent> {
        let mut event = None;
        let escape = !self.uninstalled
            && ui.ctx().memory(|m| m.focused().is_none())
            && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        if escape {
            event = Some(SetupEvent::Back);
        }
        let now = ui.input(|i| i.time);
        if let Some(e) = self.tick(now) {
            event = Some(e);
        }
        // Measured every frame, so the choice follows the window and the screen's state at once.
        let compact = self.roomy_height(ui) > ui.available_height();
        let scrolled = egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| self.column(ui, compact));
        #[cfg(test)]
        {
            self.overflow = scrolled.content_size.y - scrolled.inner_rect.height();
        }
        scrolled.inner.or(event)
    }

    /// The height the roomy layout takes here, from a pass nobody sees.
    fn roomy_height(&mut self, ui: &mut egui::Ui) -> f32 {
        let mut unseen = ui.new_child(egui::UiBuilder::new().id_salt("lumen_setup_measure").invisible());
        // Its labels stay out of a text selection.
        unseen.style_mut().interaction.selectable_labels = false;
        self.column(&mut unseen, false);
        unseen.min_rect().height()
    }

    /// The screen's one column, roomy or `compact`.
    fn column(&mut self, ui: &mut egui::Ui, compact: bool) -> Option<SetupEvent> {
        let mut event = None;
        let gap = |roomy: f32, small: f32| if compact { small } else { roomy };
        ui.vertical_centered(|ui| {
            // As wide as the switches when they are wider (Spanish's
            // names), so everything centres on the same line.
            let switches = switches_width(ui);
            ui.set_max_width(WIDTH.max(switches));
            ui.add_space(gap(16.0, 2.0));
            self.header(ui, compact);
            ui.add_space(gap(12.0, 4.0));
            ui.separator();
            ui.add_space(gap(12.0, 4.0));
            // Not installed by the installer: no folder to type, no switches to choose.
            if !(self.by_installer && matches!(self.origin, Origin::NotInstalled { .. })) {
                if let Some(e) = self.place(ui, compact) {
                    event = Some(e);
                }
                ui.add_space(gap(14.0, 8.0));
                self.switches(ui, gap(12.0, 6.0));
                ui.add_space(gap(18.0, 8.0));
            }
            if let Some(e) = self.actions(ui, compact) {
                event = Some(e);
            }
            if let Some(note) = &self.note {
                ui.add_space(gap(12.0, 8.0));
                note_card(ui, note);
            }
            ui.add_space(gap(16.0, 4.0));
        });
        event
    }

    /// The logo, the name and the version line; `compact`, a small logo left
    /// of the other two, which stay on the column's centre line.
    fn header(&mut self, ui: &mut egui::Ui, compact: bool) {
        let logo = self.logo.get_or_insert_with(|| {
            let icon = eframe::icon_data::from_png_bytes(include_bytes!("../../assets/lumen.png"))
                .expect("assets/lumen.png is a valid PNG");
            let image = egui::ColorImage::from_rgba_unmultiplied(
                [icon.width as usize, icon.height as usize],
                &icon.rgba,
            );
            ui.ctx()
                .load_texture("lumen_setup_logo", image, egui::TextureOptions::LINEAR)
        });
        let logo = egui::Image::new(&*logo);
        let version = version_parts(&self.origin, self.uninstalled);
        let name = egui::RichText::new("LUMEN")
            .size(30.0)
            .strong()
            .extra_letter_spacing(2.0);
        if !compact {
            ui.add(logo.fit_to_exact_size(egui::vec2(LOGO, LOGO)));
            ui.add_space(6.0);
            ui.label(name);
            ui.add_space(12.0);
            version_row(ui, &version);
            return;
        }
        let row = egui::Rect::from_min_size(ui.cursor().min, egui::vec2(ui.available_width(), SMALL_LOGO));
        let mut lines = ui.new_child(egui::UiBuilder::new().max_rect(row).layout(egui::Layout::top_down(egui::Align::Center)));
        lines.spacing_mut().item_spacing.y = 0.0;
        let name = lines.label(name).rect;
        let version = version_row(&mut lines, &version);
        // A font with tall lines takes more room than the logo.
        let height = SMALL_LOGO.max(version.bottom() - row.top());
        let (row, _) = ui.allocate_exact_size(egui::vec2(row.width(), height), egui::Sense::hover());
        let left = name.left().min(version.left()) - LOGO_GAP - SMALL_LOGO;
        let rect = egui::Rect::from_min_size(egui::pos2(left, row.center().y - SMALL_LOGO / 2.0), egui::vec2(SMALL_LOGO, SMALL_LOGO));
        logo.paint_at(ui, rect);
    }

    /// "Installed Path:", the folder button and the path.
    /// `compact`, all three share one row.
    fn place(&mut self, ui: &mut egui::Ui, compact: bool) -> Option<SetupEvent> {
        let mut event = None;
        let editable = matches!(self.origin, Origin::NotInstalled { .. }) && !self.uninstalled;
        let folder = !editable && !self.uninstalled;
        ui.horizontal(|ui| {
            let label = if editable {
                tr!("Install Path:")
            } else {
                tr!("Installed Path:")
            };
            ui.label(egui::RichText::new(label).size(20.0));
            if compact {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if folder && folder_button(ui) {
                        event = Some(SetupEvent::OpenFolder);
                    }
                    self.path_field(ui, editable);
                });
            } else if folder {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if folder_button(ui) {
                        event = Some(SetupEvent::OpenFolder);
                    }
                });
            }
        });
        if !compact {
            ui.add_space(4.0);
            self.path_field(ui, editable);
        }
        event
    }

    /// The folder's path, as wide as the room left; typed into before a first install.
    fn path_field(&mut self, ui: &mut egui::Ui, editable: bool) {
        let width = ui.available_width();
        if editable {
            ui.add(
                egui::TextEdit::singleline(&mut self.dir)
                    .desired_width(width)
                    .id_salt("lumen_setup_dir"),
            );
        } else {
            ui.add(
                egui::TextEdit::singleline(&mut self.dir.as_str())
                    .desired_width(width)
                    .id_salt("lumen_setup_dir"),
            );
        }
    }

    /// The four switches, two by two.
    fn switches(&mut self, ui: &mut egui::Ui, between: f32) {
        let off = self.uninstalled || self.by_installer;
        let package = matches!(self.origin, Origin::Package { .. });
        let [left, right] = switch_columns(ui);
        let width = switches_width(ui);
        // Set before the row is filled: one that grows as names are added centres each lower than the last.
        let height = ui.fonts_mut(|f| f.row_height(&egui::FontId::proportional(SWITCH_TEXT))).max(crate::ui::options::SWITCH.y).ceil();
        // `name` (English) keeps the switch's id, `shown` is what it says.
        let pair = |ui: &mut egui::Ui, column: f32, name: &str, shown: &str, on: &mut bool, enabled: bool| {
            let cell = egui::vec2(column, height);
            ui.allocate_ui_with_layout(cell, egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.set_min_size(cell);
                ui.add(egui::Label::new(egui::RichText::new(shown).size(SWITCH_TEXT)).wrap_mode(egui::TextWrapMode::Extend));
            });
            ui.add_space(SWITCH_GAP);
            ui.add_enabled(enabled, Toggle(on, name, shown));
        };
        let row = |ui: &mut egui::Ui, f: &mut dyn FnMut(&mut egui::Ui)| {
            ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), height), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.set_min_height(height);
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.add_space(((ui.available_width() - width) / 2.0).max(0.0));
                f(ui);
            });
        };
        row(ui, &mut |ui| {
            pair(ui, left, "Desktop shortcut:", tr!("Desktop shortcut:"), &mut self.want.desktop_shortcut, !off);
            ui.add_space(COLUMN_GAP);
            pair(ui, right, "Set as default:", tr!("Set as default:"), &mut self.want.default, !off);
        });
        ui.add_space(between);
        row(ui, &mut |ui| {
            pair(ui, left, "Right-click entries:", tr!("Right-click entries:"), &mut self.want.right_click, !off);
            ui.add_space(COLUMN_GAP);
            // apt's /usr/bin is always on the PATH.
            pair(ui, right, "Add to PATH:", tr!("Add to PATH:"), &mut self.want.path, !off && !package);
        });
    }

    /// "Check for updates", and what it leads to: the update itself where
    /// Setup `installs` it, else the release's page.
    #[cfg(any(windows, target_os = "linux"))]
    fn check_state(&mut self, ui: &egui::Ui, installs: bool) -> Check {
        use crate::setup::update::Status;
        let now = ui.input(|i| i.time);
        let status = &self.check.status;
        if *status != Status::UpToDate {
            self.checked_at = None;
        }
        let (label, glyph, event) = match status {
            Status::Idle => (tr!("Check for updates").to_owned(), Glyph::Download, Some(SetupEvent::CheckForUpdates)),
            Status::Checking => (tr!("Checking…").to_owned(), Glyph::Spinner, None),
            Status::UpToDate => {
                let since = *self.checked_at.get_or_insert(now);
                (tr!("Lumen is up to date").to_owned(), Glyph::Check { since: Some(since) }, Some(SetupEvent::CheckForUpdates))
            }
            Status::Available { version } if installs => (tr!("Update to v{0}", version), Glyph::Download, Some(SetupEvent::Update)),
            Status::Available { .. } => (tr!("Open the download page").to_owned(), Glyph::Download, Some(SetupEvent::OpenDownloadPage)),
            Status::Downloading { percent } => (tr!("Downloading… {0}%", percent), Glyph::Spinner, None),
            Status::Ready if self.check.held => (tr!("Restart to update").to_owned(), Glyph::Download, Some(SetupEvent::Restart)),
            Status::Ready if self.check.working => (tr!("Waiting for file operations to finish…").to_owned(), Glyph::Spinner, None),
            Status::Installing | Status::Ready => (tr!("Installing…").to_owned(), Glyph::Spinner, None),
        };
        let available = match status {
            Status::Available { version } if !installs => Some(tr!("Lumen {0} is available.", version)),
            _ => None,
        };
        Check { label, glyph, event, available }
    }

    /// The update check, where Setup offers one. apt owns its files: there a
    /// newer version is only pointed at.
    #[cfg(any(windows, target_os = "linux"))]
    fn update_check(&mut self, ui: &egui::Ui) -> Option<Check> {
        if !crate::setup::offers_updates(&self.origin, self.by_installer, self.has_uninstaller) {
            return None;
        }
        let installs = self.check.installs && !matches!(self.origin, Origin::Package { .. });
        Some(self.check_state(ui, installs))
    }

    /// Where the installer installs: its page, and for its own install the
    /// update check; `compact`, side by side.
    fn installer_actions(&mut self, ui: &mut egui::Ui, compact: bool) -> Option<SetupEvent> {
        let mut event = None;
        #[cfg(any(windows, target_os = "linux"))]
        let check = self.update_check(ui);
        #[cfg(any(windows, target_os = "linux"))]
        let updates = check.is_some();
        #[cfg(not(any(windows, target_os = "linux")))]
        let updates = false;
        ui.label(match self.origin {
            Origin::NotInstalled { .. } => tr!("On Windows, Lumen is installed with its installer: download the file ending in -setup.exe and run it."),
            _ if updates => tr!("To change these switches, run its installer again."),
            _ => tr!("To update Lumen or change these switches, run its installer again."),
        });
        ui.add_space(if compact { 2.0 } else { 6.0 });
        let page = tr!("Open the download page");
        #[cfg(any(windows, target_os = "linux"))]
        if let Some(line) = check.as_ref().and_then(|check| check.available.as_deref()) {
            ui.label(line);
        }
        // Where Setup cannot install the version found, the page's button is the one.
        #[cfg(any(windows, target_os = "linux"))]
        let check = check.filter(|check| check.event != Some(SetupEvent::OpenDownloadPage));
        // Side by side, past the column when the longest labels need it: stacked,
        // the screen would not fit its window. Stacked only if the window cannot.
        #[cfg(any(windows, target_os = "linux"))]
        let width = check
            .as_ref()
            .filter(|_| compact)
            .map(|check| pill_width(ui, &check.label, &usual_check_labels()) + 4.0 + ui.spacing().item_spacing.x * 2.0 + pill_width(ui, page, &[]))
            .filter(|width| *width <= ui.clip_rect().width());
        #[cfg(not(any(windows, target_os = "linux")))]
        let width: Option<f32> = None;
        let mut buttons = |ui: &mut egui::Ui| {
            #[cfg(any(windows, target_os = "linux"))]
            if let Some(check) = &check {
                if pill(ui, &check.label, &usual_check_labels(), check.glyph, check.event.is_some()) {
                    event = check.event;
                }
                ui.add_space(4.0);
            }
            if pill(ui, page, &[], Glyph::Download, true) {
                event = Some(SetupEvent::OpenDownloadPage);
            }
        };
        match width {
            Some(width) => drop(ui.allocate_ui_with_layout(egui::vec2(width, PILL_HEIGHT), egui::Layout::left_to_right(egui::Align::Center), buttons)),
            None => buttons(ui),
        }
        event
    }

    /// Modify or Install, and the update check; `compact`, side by side.
    fn changes(&mut self, ui: &mut egui::Ui, compact: bool) -> Option<SetupEvent> {
        let mut event = None;
        let (label, enabled, asks) = match &self.origin {
            Origin::NotInstalled { .. } => (tr!("Install"), !self.dir.trim().is_empty(), SetupEvent::Install),
            _ => (tr!("Modify"), self.want != self.now, SetupEvent::Modify),
        };
        let over = match &self.origin {
            Origin::Installed { record, running_it: false } => {
                Some(tr!("Install this copy (v{0}) over v{1}", env!("CARGO_PKG_VERSION"), record.version))
            }
            _ => None,
        };
        #[cfg(any(windows, target_os = "linux"))]
        let check = self.update_check(ui);
        let width = compact.then(|| {
            let pill = over.as_deref().map(|over| pill_width(ui, over, &update_labels(over)));
            #[cfg(any(windows, target_os = "linux"))]
            let pill = pill.or_else(|| check.as_ref().map(|check| pill_width(ui, &check.label, &usual_check_labels())));
            big_width(ui, label) + pill.map_or(0.0, |pill| pill + 4.0 + ui.spacing().item_spacing.x)
        });
        // Over the shared row, where it has no room beside its button.
        #[cfg(any(windows, target_os = "linux"))]
        if compact && let Some(line) = check.as_ref().and_then(|check| check.available.as_deref()) {
            ui.label(line);
        }
        shared_row(ui, width, |ui| {
            if big_button(ui, label, enabled) {
                event = Some(asks);
            }
            if let Some(over) = &over {
                ui.add_space(4.0);
                if update_button(ui, over, self.update) {
                    let now = ui.input(|i| i.time);
                    self.press_update(now);
                }
            }
            #[cfg(any(windows, target_os = "linux"))]
            if let Some(check) = &check {
                ui.add_space(4.0);
                if !compact && let Some(line) = &check.available {
                    ui.label(line);
                    ui.add_space(4.0);
                }
                // Wide enough for the usual labels, so it keeps its size while it changes.
                if pill(ui, &check.label, &usual_check_labels(), check.glyph, check.event.is_some()) {
                    event = check.event.or(event);
                }
            }
        });
        event
    }

    /// Modify or Install (or the installer's page), then Uninstall (or apt's
    /// note) and Back in one centred row, each with its icon in an
    /// action-coloured badge.
    fn actions(&mut self, ui: &mut egui::Ui, compact: bool) -> Option<SetupEvent> {
        let mut event = None;
        if self.uninstalled {
            if big_button(ui, tr!("Close Lumen"), true) {
                event = Some(SetupEvent::Close);
            };
            return event;
        }
        let asked = if self.by_installer { self.installer_actions(ui, compact) } else { self.changes(ui, compact) };
        if let Some(e) = asked {
            event = Some(e);
        }
        ui.add_space(if compact { 2.0 } else { 6.0 });
        ui.separator();
        ui.add_space(if compact { 4.0 } else { 10.0 });
        // Uninstall and Back share the row; without Uninstall, Back is alone in it.
        let alone = [Action::Back];
        let pair = [Action::Back, Action::Uninstall];
        let mut row: &[Action] = &alone;
        match &self.origin {
            Origin::Installed { running_it, .. } if self.asking_uninstall => {
                ui.label(match (self.has_uninstaller, running_it) {
                    (true, true) => tr!("Lumen will close and its uninstaller will open. Your settings stay."),
                    (true, false) => tr!("Lumen's uninstaller will open. Your settings stay."),
                    (false, _) => tr!("Uninstall Lumen and remove its shortcuts? Your settings stay."),
                });
                let answers = ui
                    .horizontal(|ui| {
                        // Centred: the two buttons' width, around the middle.
                        ui.add_space((ui.available_width() - 260.0).max(0.0) / 2.0);
                        let danger = theme::danger(ui.visuals());
                        let yes = egui::Button::new(
                            egui::RichText::new(tr!("Uninstall"))
                                .size(BUTTON_TEXT)
                                .color(danger),
                        )
                        .frame(false);
                        let yes = ui.add(yes);
                        crate::ui::focus_ring(ui, &yes);
                        ui.add_space(24.0);
                        if yes.clicked() {
                            Some(SetupEvent::Uninstall)
                        } else if big_button(ui, tr!("Cancel"), true) {
                            Some(SetupEvent::CancelUninstall)
                        } else {
                            None
                        }
                    });
                if ui.is_visible() && std::mem::take(&mut self.reveal_question) {
                    answers.response.scroll_to_me(None);
                }
                if answers.inner.is_some() {
                    event = answers.inner;
                }
                // Back stays available below the question.
                if !compact {
                    ui.add_space(10.0);
                }
            }
            Origin::Installed { .. } => {
                row = &pair;
            }
            Origin::Package { .. } => {
                ui.label(tr!("Lumen was installed with apt. To uninstall it, run:"));
                ui.add(
                    egui::Label::new(egui::RichText::new(APT_REMOVE).monospace()).selectable(ui.is_visible()),
                );
                ui.add_space(if compact { 4.0 } else { 10.0 });
            }
            Origin::NotInstalled { .. } => {}
        }
        if let Some(e) = action_row(ui, row) {
            event = Some(e);
        }
        event
    }
}

/// A frameless button in big text; true when clicked.
fn big_button(ui: &mut egui::Ui, text: &str, enabled: bool) -> bool {
    let button = egui::Button::new(egui::RichText::new(text).size(BUTTON_TEXT)).frame(false);
    let response = ui.add_enabled(enabled, button);
    crate::ui::focus_ring(ui, &response);
    response.clicked()
}

/// The width of a [`big_button`] saying `text`.
fn big_width(ui: &egui::Ui, text: &str) -> f32 {
    let font = egui::FontId::proportional(BUTTON_TEXT);
    let text = ui.painter().layout_no_wrap(text.to_owned(), font, egui::Color32::WHITE);
    text.size().x
}

/// Draws `contents` in the column, or in one centred row `width` wide.
fn shared_row(ui: &mut egui::Ui, width: Option<f32>, contents: impl FnOnce(&mut egui::Ui)) {
    match width {
        Some(width) => {
            let row = egui::vec2(width.min(ui.available_width()), PILL_HEIGHT);
            ui.allocate_ui_with_layout(row, egui::Layout::left_to_right(egui::Align::Center), contents);
        }
        None => contents(ui),
    }
}

/// The folder button, showing where Lumen is installed; true when clicked.
fn folder_button(ui: &mut egui::Ui) -> bool {
    let side = 28.0;
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(side, side), egui::Sense::click());
    let color = if response.hovered() {
        ui.visuals().strong_text_color()
    } else {
        ui.visuals().text_color()
    };
    crate::ui::icons::menu_icon(
        ui.painter(),
        rect.shrink(3.0),
        MenuIcon::Open,
        color,
    );
    crate::ui::focus_ring(ui, &response);
    response.on_hover_text(tr!("Open this folder")).clicked()
}

/// A button at the bottom of the screen: it colours its icon's badge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    /// Removes Lumen for good: [`theme::danger`]'s red.
    Uninstall,
    /// Leaves the screen: the theme's link blue.
    Back,
}

impl Action {
    /// Its name, which keeps its id.
    fn name(self) -> &'static str {
        match self {
            Action::Uninstall => "uninstall",
            Action::Back => "back",
        }
    }

    /// The colour its badge is tinted with: the one its action means.
    fn tint(self, visuals: &egui::Visuals) -> egui::Color32 {
        match self {
            Action::Uninstall => theme::danger(visuals),
            Action::Back => visuals.hyperlink_color,
        }
    }

    /// What it does: its tooltip and its name for assistive tools.
    fn label(self) -> &'static str {
        match self {
            Action::Uninstall => tr!("Uninstall"),
            Action::Back => tr!("Back"),
        }
    }

    /// What pressing it asks for.
    fn event(self) -> SetupEvent {
        match self {
            Action::Uninstall => SetupEvent::AskUninstall,
            Action::Back => SetupEvent::Back,
        }
    }

    /// Draws its icon in `rect`.
    fn icon(self, painter: &egui::Painter, rect: egui::Rect, color: egui::Color32) {
        match self {
            Action::Uninstall => crate::ui::icons::menu_icon(painter, rect, MenuIcon::Trash, color),
            Action::Back => crate::ui::icons::paint_arrow_left(painter, rect, color),
        }
    }
}

fn action_id(action: Action) -> egui::Id {
    egui::Id::new(("lumen_setup_action", action.name()))
}

/// The names of the bottom actions the last frame drew, Back first.
#[cfg(test)]
pub fn drawn_actions(ctx: &egui::Context) -> Vec<&'static str> {
    [Action::Back, Action::Uninstall]
        .into_iter()
        .filter(|a| ctx.read_response(action_id(*a)).is_some())
        .map(Action::label)
        .collect()
}

/// An action's badge: its fill, see-through, and the icon's colour on it. The
/// fill is its action's colour over the panel, lighter at rest (`hovered` 0)
/// and stronger under the pointer (1); the icon is a mark, so it takes
/// whichever of the theme's colours reads best on the badge.
fn badge(visuals: &egui::Visuals, action: Action, hovered: f32) -> (egui::Color32, egui::Color32) {
    let shown = egui::lerp(BADGE_IDLE..=BADGE_HOVER, hovered.clamp(0.0, 1.0));
    let fill = action.tint(visuals).gamma_multiply(shown);
    let behind = theme::over(fill, visuals.panel_fill);
    let ink = [visuals.strong_text_color(), visuals.panel_fill]
        .into_iter()
        .max_by(|a, b| theme::contrast(*a, behind).total_cmp(&theme::contrast(*b, behind)))
        .unwrap_or_else(|| visuals.strong_text_color());
    (fill, ink)
}

/// The bottom actions in one row, side by side, the row centred on the
/// column: round icon buttons in their action's colour, named by a tooltip.
fn action_row(ui: &mut egui::Ui, actions: &[Action]) -> Option<SetupEvent> {
    let count = actions.len() as f32;
    let total = BADGE * count + ACTION_GAP * (count - 1.0).max(0.0);
    let (row, _) = ui.allocate_exact_size(egui::vec2(total.min(ui.available_width()), BADGE), egui::Sense::hover());
    let mut event = None;
    // The measuring pass only takes the room: the buttons' ids are used once.
    if !ui.is_visible() {
        return event;
    }
    for (i, action) in actions.iter().enumerate() {
        let left = row.left() + i as f32 * (BADGE + ACTION_GAP);
        let rect = egui::Rect::from_min_size(egui::pos2(left, row.top()), egui::vec2(BADGE, BADGE));
        if action_button(ui, *action, rect) {
            event = Some(action.event());
        }
    }
    event
}

/// One bottom action, drawn in `rect`: a round button in its action's colour
/// with its icon, stronger under the pointer, its name in a tooltip. True when clicked.
fn action_button(ui: &mut egui::Ui, action: Action, rect: egui::Rect) -> bool {
    let response = ui.interact(rect, action_id(action), egui::Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), action.label()));
    let hovered = ui.ctx().animate_bool_responsive(response.id, response.hovered() || response.has_focus());
    let (fill, glyph) = badge(ui.visuals(), action, hovered);
    let painter = ui.painter();
    painter.circle_filled(rect.center(), BADGE / 2.0, theme::over(fill, ui.visuals().panel_fill));
    action.icon(painter, rect.shrink(BADGE * 0.28), glyph);
    crate::ui::focus_ring(ui, &response);
    response.on_hover_text(action.label()).clicked()
}

/// The note under the buttons, as a toast: a rounded card that stays until
/// the screen replaces it, with a mark and its text.
fn note_card(ui: &mut egui::Ui, note: &Note) {
    let failed = matches!(note, Note::Failed(_));
    let text = match note {
        Note::Done(text) | Note::Failed(text) => text.clone(),
    };
    let (card, ink, mark) = note_colors(ui.visuals(), failed);
    let room = (ui.available_width() - NOTE_PAD.x * 2.0 - NOTE_ICON - NOTE_GAP).max(1.0);
    let text = ui.painter().layout(text, egui::FontId::proportional(NOTE_TEXT), ink, room);
    let size = egui::vec2(
        text.size().x + NOTE_ICON + NOTE_GAP + NOTE_PAD.x * 2.0,
        text.size().y + NOTE_PAD.y * 2.0,
    );
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let border = ui.visuals().widgets.inactive.bg_stroke;
    let painter = ui.painter();
    painter.rect(rect, NOTE_CORNERS, card, border, egui::StrokeKind::Inside);
    let icon = egui::Rect::from_center_size(
        egui::pos2(rect.left() + NOTE_PAD.x + NOTE_ICON / 2.0, rect.center().y),
        egui::vec2(NOTE_ICON, NOTE_ICON),
    );
    if failed {
        crate::ui::icons::menu_icon(painter, icon, MenuIcon::Delete, mark);
    } else {
        crate::ui::icons::paint_check(painter, icon, mark);
    }
    painter.galley(
        egui::pos2(icon.right() + NOTE_GAP, rect.center().y - text.size().y / 2.0),
        text,
        ink,
    );
}

/// The note's card, the colour of its text and the one of its mark: the
/// theme's [`theme::danger`] for a failure and its accent for a done note
/// where they stand out from the card, its error or link colour where they
/// do not, and the strong text colour as the last resort (the card is close
/// to the panel, where Lumen's and Space's accents read below 3.0). The card
/// is the panel lifted by [`NOTE_FILL`] of the strong colour: Lumen's own
/// faint fill is additive, not something text can be measured on.
fn note_colors(visuals: &egui::Visuals, failed: bool) -> (egui::Color32, egui::Color32, egui::Color32) {
    let card = theme::over(visuals.strong_text_color().gamma_multiply(NOTE_FILL), visuals.panel_fill);
    let ink = visuals.strong_text_color();
    let preferred = if failed { theme::danger(visuals) } else { theme::accent(visuals) };
    let fallback = if failed { visuals.error_fg_color } else { visuals.hyperlink_color };
    let mark = [preferred, fallback, ink]
        .into_iter()
        .find(|colour| theme::contrast(*colour, card) >= theme::STANDS_OUT)
        .unwrap_or(ink);
    (card, ink, mark)
}

/// What [`update_button`] says: idle, installing and done.
fn update_labels(idle: &str) -> [&str; 3] {
    [idle, tr!("Installing…"), tr!("Installed: reopen Lumen")]
}

/// The check button's usual labels.
#[cfg(any(windows, target_os = "linux"))]
fn usual_check_labels() -> [&'static str; 4] {
    [tr!("Check for updates"), tr!("Checking…"), tr!("Lumen is up to date"), tr!("Installing…")]
}

/// The check button as it stands.
#[cfg(any(windows, target_os = "linux"))]
struct Check {
    label: String,
    glyph: Glyph,
    event: Option<SetupEvent>,
    /// The line naming a newer release that Setup does not install.
    available: Option<String>,
}

/// The update button: idle it shows a download arrow; pressed, a spinner and
/// "Installing…"; done, a check that draws itself and "Installed: reopen
/// Lumen". True when clicked while idle.
fn update_button(ui: &mut egui::Ui, idle: &str, state: Update) -> bool {
    let [_, installing, done] = update_labels(idle);
    let (label, glyph) = match state {
        Update::Idle => (idle, Glyph::Download),
        Update::Busy { .. } => (installing, Glyph::Spinner),
        Update::Done { since } => (done, Glyph::Check { since }),
    };
    let clicked = pill(ui, label, &update_labels(idle), glyph, state == Update::Idle);
    if matches!(state, Update::Done { since: None }) {
        // The next frame stamps when the check starts.
        ui.ctx().request_repaint();
    }
    clicked
}

/// What a [`pill`] shows before its label.
#[derive(Debug, Clone, Copy)]
enum Glyph {
    Download,
    Spinner,
    /// A check drawing itself from `since`.
    Check { since: Option<f64> },
}

const PILL_TEXT: f32 = 18.0;
const PILL_ICON: f32 = 20.0;
const PILL_GAP: f32 = 10.0;
const PILL_PAD: f32 = 22.0;
const PILL_HEIGHT: f32 = 40.0;

/// The width a [`pill`] asks for.
fn pill_width(ui: &egui::Ui, label: &str, others: &[&str]) -> f32 {
    let widest = others
        .iter()
        .chain([&label])
        .map(|text| ui.painter().layout_no_wrap((*text).to_owned(), egui::FontId::proportional(PILL_TEXT), egui::Color32::WHITE).size().x)
        .fold(0.0, f32::max);
    widest + PILL_ICON + PILL_GAP + PILL_PAD * 2.0
}

/// A filled pill with an icon and `label`, as wide as the widest of it and
/// `others`. True when clicked while `clickable`.
fn pill(ui: &mut egui::Ui, label: &str, others: &[&str], glyph: Glyph, clickable: bool) -> bool {
    const ICON: f32 = PILL_ICON;
    const GAP: f32 = PILL_GAP;
    let (lit, on_accent) = lit_colors(ui.visuals());
    let galley = |ui: &egui::Ui, text: &str| {
        ui.painter().layout_no_wrap(text.to_owned(), egui::FontId::proportional(PILL_TEXT), on_accent)
    };
    let size = egui::vec2(pill_width(ui, label, others).min(ui.available_width()), PILL_HEIGHT);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), label));
    let lift = ui.ctx().animate_bool_responsive(response.id, clickable && response.hovered());
    let fill = if lift > 0.0 {
        let hovered = lit_hover(ui.visuals(), lit, true);
        let base = theme::over(lit, ui.visuals().panel_fill);
        egui::Color32::from_rgb(
            egui::lerp(base.r() as f32..=hovered.r() as f32, lift) as u8,
            egui::lerp(base.g() as f32..=hovered.g() as f32, lift) as u8,
            egui::lerp(base.b() as f32..=hovered.b() as f32, lift) as u8,
        )
    } else {
        lit
    };
    let painter = ui.painter();
    painter.rect_filled(rect, rect.height() / 2.0, fill);
    let text = galley(ui, label);
    let content = ICON + GAP + text.size().x;
    let left = rect.center().x - content / 2.0;
    let icon = egui::Rect::from_center_size(egui::pos2(left + ICON / 2.0, rect.center().y), egui::vec2(ICON, ICON));
    let stroke = egui::Stroke::new(2.2, on_accent);
    let now = ui.input(|i| i.time);
    match glyph {
        Glyph::Download => {
            // A download arrow over a base line.
            let (c, h) = (icon.center(), ICON / 2.0);
            painter.line_segment([c + egui::vec2(0.0, -h * 0.85), c + egui::vec2(0.0, h * 0.35)], stroke);
            painter.line(
                vec![c + egui::vec2(-h * 0.5, -h * 0.1), c + egui::vec2(0.0, h * 0.4), c + egui::vec2(h * 0.5, -h * 0.1)],
                stroke,
            );
            painter.line_segment([c + egui::vec2(-h * 0.7, h * 0.85), c + egui::vec2(h * 0.7, h * 0.85)], stroke);
        }
        Glyph::Spinner => {
            // A three-quarter arc going round.
            let start = (now * std::f64::consts::TAU * 1.1) as f32;
            let r = ICON * 0.4;
            let points = (0..=24)
                .map(|i| {
                    let a = start + i as f32 / 24.0 * std::f32::consts::PI * 1.5;
                    icon.center() + r * egui::vec2(a.cos(), a.sin())
                })
                .collect();
            painter.add(egui::Shape::line(points, stroke));
            ui.ctx().request_repaint();
        }
        Glyph::Check { since } => {
            let t = since.map_or(0.0, |since| ((now - since) / CHECK_DRAW).clamp(0.0, 1.0)) as f32;
            let t = egui::emath::easing::cubic_out(t);
            let c = icon.center();
            let h = ICON / 2.0;
            let points = [c + egui::vec2(-h * 0.7, 0.0), c + egui::vec2(-h * 0.2, h * 0.5), c + egui::vec2(h * 0.75, -h * 0.55)];
            painter.add(egui::Shape::line(partial_path(&points, t), egui::Stroke::new(2.6, on_accent)));
            if t < 1.0 {
                ui.ctx().request_repaint();
            }
        }
    }
    painter.galley(egui::pos2(left + ICON + GAP, rect.center().y - text.size().y / 2.0), text, on_accent);
    crate::ui::focus_ring(ui, &response);
    clickable && response.clicked()
}

/// The first `t` (0 to 1) of the line through `points`, by length.
fn partial_path(points: &[egui::Pos2], t: f32) -> Vec<egui::Pos2> {
    let total: f32 = points.windows(2).map(|w| w[0].distance(w[1])).sum();
    let mut left = total * t;
    let mut out = vec![points[0]];
    for w in points.windows(2) {
        let length = w[0].distance(w[1]);
        if left >= length {
            out.push(w[1]);
            left -= length;
        } else {
            if left > 0.0 {
                out.push(w[0] + (w[1] - w[0]) * (left / length));
            }
            break;
        }
    }
    out
}

/// The command apt's Lumen is removed with.
pub const APT_REMOVE: &str = "sudo apt remove lumen";

/// [`version_line`] around its version number: before, the number, after.
fn version_parts(origin: &Origin, uninstalled: bool) -> (String, String, String) {
    let line = version_line(origin, uninstalled);
    let version = match origin {
        Origin::Installed { record, .. } if !uninstalled => record.version.clone(),
        _ => env!("CARGO_PKG_VERSION").to_owned(),
    };
    match line.rfind(&version) {
        Some(at) => (line[..at].to_owned(), version.clone(), line[at + version.len()..].to_owned()),
        None => (line, String::new(), String::new()),
    }
}

/// The version line, centred, its number on a badge in [`lit_colors`]; its rect.
fn version_row(ui: &mut egui::Ui, (before, version, after): &(String, String, String)) -> egui::Rect {
    const SIZE: f32 = 16.0;
    const PAD: egui::Vec2 = egui::vec2(8.0, 2.0);
    let text = ui.visuals().text_color();
    let (fill, ink) = lit_colors(ui.visuals());
    let layout = |ui: &egui::Ui, s: &str, color| ui.painter().layout_no_wrap(s.to_owned(), egui::FontId::proportional(SIZE), color);
    let (before, number, after) = (layout(ui, before, text), layout(ui, version, ink), layout(ui, after, text));
    let badge = if version.is_empty() { egui::Vec2::ZERO } else { number.size() + PAD * 2.0 };
    let gap = if version.is_empty() { 0.0 } else { 2.0 };
    let width = before.size().x + gap + badge.x + gap + after.size().x;
    let height = before.size().y.max(badge.y);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
    let mid = rect.center().y;
    let painter = ui.painter();
    let mut x = rect.left();
    let before_w = before.size().x;
    painter.galley(egui::pos2(x, mid - before.size().y / 2.0), before, text);
    x += before_w + gap;
    if !version.is_empty() {
        let pill = egui::Rect::from_min_size(egui::pos2(x, mid - badge.y / 2.0), badge);
        painter.rect_filled(pill, badge.y / 2.0, fill);
        painter.galley(pill.min + PAD, number, ink);
        x += badge.x + gap;
    }
    painter.galley(egui::pos2(x, mid - after.size().y / 2.0), after, text);
    rect
}

/// The fill and the text of what Setup lights: the update button and the
/// version badge. The same pair as the active tab ([`theme::lit_fill`] and
/// [`theme::on_picked`]): the solid accent only where the text reads on it.
fn lit_colors(visuals: &egui::Visuals) -> (egui::Color32, egui::Color32) {
    (theme::lit_fill(visuals), theme::on_picked(visuals))
}

/// [`lit_colors`]'s fill, lit a little more under the pointer.
fn lit_hover(visuals: &egui::Visuals, fill: egui::Color32, hovered: bool) -> egui::Color32 {
    if hovered {
        theme::over(theme::on_picked(visuals).gamma_multiply(0.08), theme::over(fill, visuals.panel_fill))
    } else {
        fill
    }
}

/// The size of the switches' names.
const SWITCH_TEXT: f32 = 17.0;
/// Between a switch's name and the switch.
const SWITCH_GAP: f32 = 14.0;
/// Between the left pair of switches and the right one.
const COLUMN_GAP: f32 = 28.0;

/// The widths of the two columns of switch names: the widest name in each.
fn switch_columns(ui: &egui::Ui) -> [f32; 2] {
    let width = |text: &str| {
        ui.painter()
            .layout_no_wrap(text.to_owned(), egui::FontId::proportional(SWITCH_TEXT), egui::Color32::WHITE)
            .size()
            .x
    };
    [
        width(tr!("Desktop shortcut:")).max(width(tr!("Right-click entries:"))).ceil(),
        width(tr!("Set as default:")).max(width(tr!("Add to PATH:"))).ceil(),
    ]
}

/// The width of the four switches, two by two, with their names.
fn switches_width(ui: &egui::Ui) -> f32 {
    let [left, right] = switch_columns(ui);
    left + right + 2.0 * (SWITCH_GAP + crate::ui::options::SWITCH.x) + COLUMN_GAP
}

/// "Installed version 0.7.0." and the like.
fn version_line(origin: &Origin, uninstalled: bool) -> String {
    let own = env!("CARGO_PKG_VERSION");
    match origin {
        _ if uninstalled => tr!("Lumen {0} was uninstalled.", own),
        Origin::Installed { record, .. } => tr!("Installed version {0}.", record.version),
        Origin::Package { .. } => tr!("Installed version {0} (apt).", own),
        Origin::NotInstalled { .. } => tr!("Lumen {0} is not installed.", own),
    }
}

fn toggle_id(name: &str) -> egui::Id {
    egui::Id::new(("lumen_setup_switch", name))
}

/// A switch drawn as the Options window's ([`crate::ui::options::paint_switch`]).
/// Its `name` (English) keeps its id, `shown` is the name it has for assistive tools.
struct Toggle<'a>(&'a mut bool, &'a str, &'a str);

impl egui::Widget for Toggle<'_> {
    fn ui(self, ui: &mut egui::Ui) -> egui::Response {
        let Toggle(on, name, shown) = self;
        // The measuring pass only takes the room: the switch's id is used once.
        if !ui.is_visible() {
            return ui.allocate_response(crate::ui::options::SWITCH, egui::Sense::hover());
        }
        let rect = ui.allocate_space(crate::ui::options::SWITCH).1;
        let mut response = ui.interact(rect, toggle_id(name), egui::Sense::click());
        if response.clicked() {
            *on = !*on;
            response.mark_changed();
        }
        response.widget_info(|| {
            egui::WidgetInfo::selected(egui::WidgetType::Checkbox, ui.is_enabled(), *on, shown)
        });
        let t = ui.ctx().animate_bool_responsive(response.id, *on);
        crate::ui::options::paint_switch(ui.painter(), rect, t, ui.visuals());
        crate::ui::focus_ring(ui, &response);
        response
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::path::Path;

    use super::*;
    use crate::setup::Record;

    /// A machine in memory: what it has, and what was asked of it.
    struct Fake {
        origin: RefCell<Origin>,
        has: RefCell<Switches>,
        /// What apply leaves on despite being asked (a failing switch).
        stuck: Option<Switches>,
        calls: RefCell<Vec<String>>,
        /// The installed copy has the installer's own uninstaller.
        uninstaller: bool,
        /// Why uninstall fails.
        uninstall_err: Option<String>,
    }

    impl Fake {
        fn new(origin: Origin, has: Switches) -> Self {
            Self {
                origin: RefCell::new(origin),
                has: RefCell::new(has),
                stuck: None,
                calls: RefCell::new(Vec::new()),
                uninstaller: false,
                uninstall_err: None,
            }
        }
    }

    fn record(dir: &str) -> Record {
        Record {
            dir: PathBuf::from(dir),
            version: "0.6.0".into(),
        }
    }

    impl System for Fake {
        fn origin(&self) -> Origin {
            self.origin.borrow().clone()
        }
        fn read(&self) -> Switches {
            *self.has.borrow()
        }
        fn apply(&self, want: Switches) -> Result<(), String> {
            self.calls.borrow_mut().push(format!("apply {want:?}"));
            if let Some(stuck) = self.stuck {
                *self.has.borrow_mut() = stuck;
                return Err("Cannot write mimeapps.list".into());
            }
            *self.has.borrow_mut() = want;
            Ok(())
        }
        fn install(&self, dir: &Path, want: Switches) -> Result<(), String> {
            self.calls
                .borrow_mut()
                .push(format!("install {}", dir.display()));
            if dir.as_os_str().is_empty() || dir.is_relative() {
                return Err(format!("Choose a full path, not {}", dir.display()));
            }
            *self.origin.borrow_mut() = Origin::Installed {
                record: Record {
                    dir: dir.to_path_buf(),
                    version: "0.6.0".into(),
                },
                running_it: false,
            };
            *self.has.borrow_mut() = want;
            Ok(())
        }
        fn has_uninstaller(&self) -> bool {
            self.uninstaller
        }
        fn uninstall(&self) -> Result<(), String> {
            self.calls.borrow_mut().push("uninstall".into());
            if let Some(err) = &self.uninstall_err {
                return Err(err.clone());
            }
            if self.uninstaller {
                // Only started: the machine changes when the user goes through it.
                return Ok(());
            }
            *self.origin.borrow_mut() = Origin::NotInstalled {
                default_dir: PathBuf::from("/home/me/.local/share/lumen"),
            };
            *self.has.borrow_mut() = Switches::default();
            Ok(())
        }
    }

    fn installed(running_it: bool, has: Switches) -> Fake {
        Fake::new(
            Origin::Installed {
                record: record("/home/me/.local/share/lumen"),
                running_it,
            },
            has,
        )
    }

    /// The text of every label and button the screen drew.
    /// The icon buttons drawn count by their names (Back, Uninstall).
    fn texts(screen: &mut SetupScreen) -> String {
        let ctx = egui::Context::default();
        let (_, shapes) = crate::ui::testing::run(&ctx, Vec::new(), |ui| screen.show(ui));
        let mut out = Vec::new();
        for clipped in shapes {
            collect_text(&clipped.shape, &mut out);
        }
        out.extend(drawn_actions(&ctx).into_iter().map(String::from));
        out.join("|")
    }

    fn collect_text(shape: &egui::epaint::Shape, out: &mut Vec<String>) {
        match shape {
            egui::epaint::Shape::Text(text) => out.push(text.galley.text().to_owned()),
            egui::epaint::Shape::Vec(shapes) => shapes.iter().for_each(|s| collect_text(s, out)),
            _ => {}
        }
    }

    #[test]
    fn the_switches_start_as_the_machine_has_them() {
        let has = Switches {
            desktop_shortcut: false,
            default: true,
            right_click: true,
            path: true,
        };
        let screen = SetupScreen::open(&installed(true, has));
        assert_eq!(screen.want, has);
        assert_eq!(screen.dir, "/home/me/.local/share/lumen");
    }

    #[test]
    fn the_installed_screen_shows_its_lines() {
        let mut screen = SetupScreen::open(&installed(true, Switches::default()));
        let shown = texts(&mut screen);
        for line in [
            "LUMEN",
            "Installed version ",
            "0.6.0",
            "Installed Path:",
            "/home/me/.local/share/lumen",
            "Desktop shortcut:",
            "Set as default:",
            "Right-click entries:",
            "Add to PATH:",
            "Modify",
            "Uninstall",
            "Back",
        ] {
            assert!(
                shown.split('|').any(|t| t == line),
                "{line} missing from {shown}"
            );
        }
        assert!(!shown.contains("Install this copy"), "{shown}");
    }

    #[test]
    fn modify_applies_the_switches_as_shown() {
        let fake = installed(true, Switches::default());
        let mut screen = SetupScreen::open(&fake);
        screen.want.default = true;
        assert_eq!(screen.handle(&fake, SetupEvent::Modify), None);
        assert_eq!(
            fake.read(),
            Switches {
                default: true,
                ..Switches::default()
            }
        );
        assert_eq!(screen.note(), Some(&Note::Done("Changes applied.".into())));
        assert_eq!(screen.want, fake.read());
    }

    #[test]
    fn a_switch_that_failed_shows_what_the_machine_kept() {
        let mut fake = installed(true, Switches::default());
        fake.stuck = Some(Switches {
            right_click: true,
            ..Switches::default()
        });
        let mut screen = SetupScreen::open(&fake);
        screen.want = Switches {
            default: true,
            right_click: true,
            ..Switches::default()
        };
        screen.handle(&fake, SetupEvent::Modify);
        assert_eq!(
            screen.note(),
            Some(&Note::Failed("Cannot write mimeapps.list".into()))
        );
        assert_eq!(
            screen.want,
            Switches {
                right_click: true,
                ..Switches::default()
            }
        );
    }

    #[test]
    fn not_installed_it_offers_install_with_its_presets() {
        let fake = Fake::new(
            Origin::NotInstalled {
                default_dir: PathBuf::from("/home/me/.local/share/lumen"),
            },
            Switches::default(),
        );
        let mut screen = SetupScreen::open(&fake);
        assert_eq!(
            screen.want,
            Switches {
                desktop_shortcut: false,
                default: true,
                right_click: true,
                path: true
            }
        );
        let shown = texts(&mut screen);
        for line in [
            "Lumen ",
            env!("CARGO_PKG_VERSION"),
            " is not installed.",
            "Install Path:",
            "Install",
            "Back",
        ] {
            assert!(
                shown.split('|').any(|t| t == line),
                "{line} missing from {shown}"
            );
        }
        assert!(
            !shown.split('|').any(|t| t == "Uninstall" || t == "Modify"),
            "{shown}"
        );
    }

    /// A full path on this platform (the fake refuses a relative one).
    fn apps_dir() -> PathBuf {
        if cfg!(windows) { PathBuf::from(r"C:\Users\me\Apps\Lumen") } else { PathBuf::from("/home/me/Apps/Lumen") }
    }

    #[test]
    fn install_copies_to_the_folder_typed_and_shows_the_installed_screen() {
        let fake = Fake::new(
            Origin::NotInstalled {
                default_dir: PathBuf::from("/home/me/.local/share/lumen"),
            },
            Switches::default(),
        );
        let mut screen = SetupScreen::open(&fake);
        screen.dir = format!(" {} ", apps_dir().display());
        screen.want.desktop_shortcut = true;
        screen.handle(&fake, SetupEvent::Install);
        assert_eq!(*fake.calls.borrow(), [format!("install {}", apps_dir().display())]);
        assert_eq!(
            fake.read(),
            Switches {
                desktop_shortcut: true,
                ..Switches::INSTALL
            }
        );
        assert_eq!(
            screen.note(),
            Some(&Note::Done(
                format!("Lumen {} is installed in {}.", env!("CARGO_PKG_VERSION"), apps_dir().display())
            ))
        );
        assert!(matches!(screen.origin(), Origin::Installed { .. }));
        assert_eq!(screen.want, fake.read());
    }

    #[test]
    fn a_failed_install_keeps_what_was_typed() {
        let fake = Fake::new(
            Origin::NotInstalled {
                default_dir: PathBuf::from("/home/me/.local/share/lumen"),
            },
            Switches::default(),
        );
        let mut screen = SetupScreen::open(&fake);
        screen.dir = "Apps".into();
        screen.want.desktop_shortcut = true;
        screen.handle(&fake, SetupEvent::Install);
        assert_eq!(
            screen.note(),
            Some(&Note::Failed("Choose a full path, not Apps".into()))
        );
        assert_eq!(screen.dir, "Apps");
        assert!(screen.want.desktop_shortcut);
    }

    fn not_installed_fake() -> Fake {
        Fake::new(
            Origin::NotInstalled {
                default_dir: PathBuf::from("/home/me/.local/share/lumen"),
            },
            Switches::default(),
        )
    }

    const BY_INSTALLER_MISSING: &str = "On Windows, Lumen is installed with its installer: download the file ending in -setup.exe and run it.";
    const BY_INSTALLER_INSTALLED: &str = "To update Lumen or change these switches, run its installer again.";
    const SWITCHES: [&str; 4] = ["Desktop shortcut:", "Set as default:", "Right-click entries:", "Add to PATH:"];

    fn has_line(shown: &str, line: &str) -> bool {
        shown.split('|').any(|t| t == line)
    }

    /// Clicks the text `label`; what the screen asked for.
    fn click_text(screen: &mut SetupScreen, label: &str) -> Option<SetupEvent> {
        let (ctx, shapes) = drawn(screen);
        let at = text_rect(&shapes, label).center();
        crate::ui::testing::click(&ctx, at, |ui| screen.show(ui))
    }

    #[test]
    fn by_installer_a_lumen_not_installed_only_points_at_the_installer() {
        let mut screen = SetupScreen::open(&not_installed_fake()).by_installer(true);
        let shown = texts(&mut screen);
        for line in ["Lumen ", " is not installed.", BY_INSTALLER_MISSING, "Open the download page", "Back"] {
            assert!(has_line(&shown, line), "{line} missing from {shown}");
        }
        for line in ["Install Path:", "Install", "Modify", "Uninstall", "/home/me/.local/share/lumen", BY_INSTALLER_INSTALLED] {
            assert!(!has_line(&shown, line), "{line} in {shown}");
        }
        for name in SWITCHES {
            assert!(!has_line(&shown, name), "{name} in {shown}");
        }
        assert_eq!(click_text(&mut screen, "Open the download page"), Some(SetupEvent::OpenDownloadPage));
    }

    #[test]
    fn by_installer_an_installed_lumen_is_shown_and_points_at_the_installer() {
        for running_it in [false, true] {
            let fake = installed(running_it, Switches::INSTALL);
            let mut screen = SetupScreen::open(&fake).by_installer(true);
            let shown = texts(&mut screen);
            for line in ["Installed Path:", "/home/me/.local/share/lumen", BY_INSTALLER_INSTALLED, "Open the download page", "Uninstall", "Back"].into_iter().chain(SWITCHES) {
                assert!(has_line(&shown, line), "{line} missing from {shown}; running it: {running_it}");
            }
            for line in ["Install", "Modify", "Check for updates", BY_INSTALLER_MISSING] {
                assert!(!has_line(&shown, line), "{line} in {shown}; running it: {running_it}");
            }
            assert!(!shown.contains("Install this copy"), "{shown}");
            assert_eq!(click_text(&mut screen, "Open the download page"), Some(SetupEvent::OpenDownloadPage));
            assert_eq!(screen.handle(&fake, SetupEvent::OpenFolder), Some(Outcome::OpenFolder(PathBuf::from("/home/me/.local/share/lumen"))));
        }
    }

    #[test]
    fn by_installer_a_click_on_a_switch_changes_nothing() {
        let fake = installed(true, Switches::INSTALL);
        let mut screen = SetupScreen::open(&fake).by_installer(true);
        let ctx = egui::Context::default();
        settle(&ctx, &mut screen);
        for name in SWITCHES {
            let rect = ctx.read_response(toggle_id(name)).expect("the switch was drawn").rect;
            crate::ui::testing::click(&ctx, rect.center(), |ui| screen.show(ui));
            assert_eq!(screen.want, Switches::INSTALL, "{name}");
        }
    }

    #[test]
    fn by_installer_install_and_modify_do_nothing() {
        for fake in [installed(false, Switches::INSTALL), installed(true, Switches::INSTALL), not_installed_fake()] {
            let mut screen = SetupScreen::open(&fake).by_installer(true);
            // A reload would bring the machine's switches back.
            screen.want.desktop_shortcut = true;
            let (want, origin) = (screen.want, screen.origin().clone());
            for event in [SetupEvent::Modify, SetupEvent::Install] {
                assert_eq!(screen.handle(&fake, event), None);
                assert_eq!(screen.note(), None, "{event:?}");
                assert_eq!((screen.want, screen.update()), (want, Update::Idle), "{event:?}");
                assert_eq!(screen.origin(), &origin, "{event:?}");
            }
            assert!(fake.calls.borrow().is_empty(), "{:?}", fake.calls.borrow());
        }
    }

    /// An install the installer made: it has the installer's own uninstaller.
    fn by_setup_exe(running_it: bool) -> Fake {
        Fake { uninstaller: true, ..installed(running_it, Switches::INSTALL) }
    }

    #[test]
    fn uninstalling_the_running_copy_opens_the_installers_uninstaller_and_closes_lumen() {
        let fake = by_setup_exe(true);
        let mut screen = SetupScreen::open(&fake).by_installer(true);
        screen.handle(&fake, SetupEvent::AskUninstall);
        let shown = texts(&mut screen);
        assert!(has_line(&shown, "Lumen will close and its uninstaller will open. Your settings stay."), "{shown}");
        assert!(!shown.contains("remove its shortcuts"), "{shown}");
        assert!(fake.calls.borrow().is_empty());
        assert_eq!(screen.handle(&fake, SetupEvent::Uninstall), Some(Outcome::Close));
        assert_eq!(*fake.calls.borrow(), ["uninstall"]);
    }

    #[test]
    fn uninstalling_from_another_copy_opens_the_installers_uninstaller_and_stays() {
        let fake = by_setup_exe(false);
        let mut screen = SetupScreen::open(&fake).by_installer(true);
        screen.handle(&fake, SetupEvent::AskUninstall);
        let shown = texts(&mut screen);
        assert!(has_line(&shown, "Lumen's uninstaller will open. Your settings stay."), "{shown}");
        assert!(!shown.contains("will close") && !shown.contains("remove its shortcuts"), "{shown}");
        assert_eq!(screen.handle(&fake, SetupEvent::Uninstall), None);
        assert_eq!(*fake.calls.borrow(), ["uninstall"]);
        assert_eq!(screen.note(), Some(&Note::Done("Lumen's uninstaller is open.".into())));
        let shown = texts(&mut screen);
        assert!(has_line(&shown, "Uninstall") && has_line(&shown, BY_INSTALLER_INSTALLED), "{shown}");
        assert!(!shown.contains("will open") && !has_line(&shown, "Close Lumen"), "{shown}");
    }

    #[test]
    fn an_uninstaller_that_appears_while_setup_is_open_is_not_reported_as_done() {
        let mut fake = installed(false, Switches::INSTALL);
        let mut screen = SetupScreen::open(&fake).by_installer(true);
        fake.uninstaller = true;
        screen.handle(&fake, SetupEvent::AskUninstall);
        let shown = texts(&mut screen);
        assert!(has_line(&shown, "Lumen's uninstaller will open. Your settings stay."), "{shown}");
        assert_eq!(screen.handle(&fake, SetupEvent::Uninstall), None);
        assert_eq!(*fake.calls.borrow(), ["uninstall"]);
        assert_eq!(screen.note(), Some(&Note::Done("Lumen's uninstaller is open.".into())));
    }

    #[test]
    fn an_uninstaller_that_comes_or_goes_under_the_question_is_asked_about_again() {
        for before in [false, true] {
            let mut fake = Fake { uninstaller: before, ..installed(true, Switches::INSTALL) };
            let mut screen = SetupScreen::open(&fake).by_installer(true);
            screen.handle(&fake, SetupEvent::AskUninstall);
            fake.uninstaller = !before;
            assert_eq!(screen.handle(&fake, SetupEvent::Uninstall), None);
            assert!(fake.calls.borrow().is_empty(), "nothing removed on the old question");
            let shown = texts(&mut screen);
            let question = if before { "Uninstall Lumen and remove its shortcuts? Your settings stay." } else { "Lumen will close and its uninstaller will open. Your settings stay." };
            assert!(has_line(&shown, question), "{shown}");
            screen.handle(&fake, SetupEvent::Uninstall);
            assert_eq!(*fake.calls.borrow(), ["uninstall"]);
        }
    }

    #[test]
    fn an_uninstaller_that_cannot_start_keeps_lumen_open() {
        for running_it in [false, true] {
            let fake = Fake { uninstall_err: Some("Cannot open unins000.exe: denied".into()), ..by_setup_exe(running_it) };
            let mut screen = SetupScreen::open(&fake).by_installer(true);
            screen.handle(&fake, SetupEvent::AskUninstall);
            assert_eq!(screen.handle(&fake, SetupEvent::Uninstall), None);
            assert_eq!(screen.note(), Some(&Note::Failed("Cannot open unins000.exe: denied".into())));
            assert!(matches!(screen.origin(), Origin::Installed { .. }));
            let shown = texts(&mut screen);
            assert!(has_line(&shown, "Uninstall") && has_line(&shown, "Back"), "{shown}");
            assert!(!has_line(&shown, "Close Lumen") && !shown.contains("uninstaller will open"), "{shown}");
        }
    }

    #[test]
    fn by_installer_a_script_install_is_uninstalled_as_before() {
        const QUESTION: &str = "Uninstall Lumen and remove its shortcuts? Your settings stay.";
        let fake = installed(true, Switches::INSTALL);
        let mut screen = SetupScreen::open(&fake).by_installer(true);
        screen.handle(&fake, SetupEvent::AskUninstall);
        assert!(has_line(&texts(&mut screen), QUESTION));
        assert_eq!(screen.handle(&fake, SetupEvent::Uninstall), None);
        assert_eq!(screen.note(), Some(&Note::Done("Lumen was uninstalled; your settings stay. Close Lumen to finish.".into())));
        assert!(has_line(&texts(&mut screen), "Close Lumen"));

        // From another copy: the screen reloads, still pointing at the installer.
        let fake = installed(false, Switches::INSTALL);
        let mut screen = SetupScreen::open(&fake).by_installer(true);
        screen.handle(&fake, SetupEvent::Uninstall);
        assert_eq!(screen.note(), Some(&Note::Done("Lumen was uninstalled; your settings stay.".into())));
        let shown = texts(&mut screen);
        assert!(has_line(&shown, BY_INSTALLER_MISSING) && !has_line(&shown, "Install"), "{shown}");
        assert_eq!(*fake.calls.borrow(), ["uninstall"]);
    }

    #[test]
    fn uninstall_asks_first_and_cancel_changes_nothing() {
        let fake = installed(false, Switches::INSTALL);
        let mut screen = SetupScreen::open(&fake);
        screen.handle(&fake, SetupEvent::AskUninstall);
        let shown = texts(&mut screen);
        assert!(
            shown.contains("Uninstall Lumen and remove its shortcuts? Your settings stay."),
            "{shown}"
        );
        screen.handle(&fake, SetupEvent::CancelUninstall);
        assert!(fake.calls.borrow().is_empty());
        assert!(!texts(&mut screen).contains("Uninstall Lumen and remove"));
    }

    #[test]
    fn uninstalling_the_running_copy_leaves_only_close() {
        let fake = installed(true, Switches::INSTALL);
        let mut screen = SetupScreen::open(&fake);
        screen.handle(&fake, SetupEvent::AskUninstall);
        screen.handle(&fake, SetupEvent::Uninstall);
        assert_eq!(*fake.calls.borrow(), ["uninstall"]);
        assert_eq!(
            screen.note(),
            Some(&Note::Done(
                "Lumen was uninstalled; your settings stay. Close Lumen to finish.".into()
            ))
        );
        let shown = texts(&mut screen);
        assert!(shown.split('|').any(|t| t == "Close Lumen"), "{shown}");
        assert!(
            !shown
                .split('|')
                .any(|t| t == "Back" || t == "Install" || t == "Modify"),
            "{shown}"
        );
        assert_eq!(
            screen.handle(&fake, SetupEvent::Close),
            Some(Outcome::Close)
        );
    }

    #[test]
    fn uninstalling_from_another_copy_offers_install_again() {
        let fake = installed(false, Switches::INSTALL);
        let mut screen = SetupScreen::open(&fake);
        screen.handle(&fake, SetupEvent::Uninstall);
        assert!(matches!(screen.origin(), Origin::NotInstalled { .. }));
        assert_eq!(
            screen.note(),
            Some(&Note::Done(
                "Lumen was uninstalled; your settings stay.".into()
            ))
        );
    }

    #[test]
    fn another_copy_can_be_installed_over_the_installed_one() {
        let fake = installed(false, Switches::INSTALL);
        let mut screen = SetupScreen::open(&fake);
        let shown = texts(&mut screen);
        assert!(
            shown.contains(&format!("Install this copy (v{}) over v0.6.0", env!("CARGO_PKG_VERSION"))),
            "{shown}"
        );
        screen.handle(&fake, SetupEvent::Install);
        assert_eq!(
            *fake.calls.borrow(),
            ["install /home/me/.local/share/lumen"]
        );
    }

    #[test]
    fn from_apt_it_names_the_remove_command_instead_of_uninstall() {
        let fake = Fake::new(
            Origin::Package {
                exe: PathBuf::from("/usr/bin/lumen"),
            },
            Switches {
                path: true,
                ..Switches::default()
            },
        );
        let mut screen = SetupScreen::open(&fake);
        let shown = texts(&mut screen);
        for line in [
            "Installed version ",
            env!("CARGO_PKG_VERSION"),
            " (apt).",
            "/usr/bin",
            "Lumen was installed with apt. To uninstall it, run:",
            APT_REMOVE,
            "Modify",
            "Back",
        ] {
            assert!(
                shown.split('|').any(|t| t == line),
                "{line} missing from {shown}"
            );
        }
        assert!(
            !shown.split('|').any(|t| t == "Uninstall" || t == "Install"),
            "{shown}"
        );
    }

    #[test]
    fn back_and_the_folder_button_leave_the_screen() {
        let fake = installed(true, Switches::default());
        let mut screen = SetupScreen::open(&fake);
        assert_eq!(screen.handle(&fake, SetupEvent::Back), Some(Outcome::Back));
        assert_eq!(
            screen.handle(&fake, SetupEvent::OpenFolder),
            Some(Outcome::OpenFolder(PathBuf::from(
                "/home/me/.local/share/lumen"
            )))
        );
    }

    #[test]
    fn escape_is_back() {
        let mut screen = SetupScreen::open(&installed(true, Switches::default()));
        let ctx = egui::Context::default();
        // A first frame lays the grid out (egui runs it twice, the second without input).
        crate::ui::testing::frame(&ctx, Vec::new(), |ui| screen.show(ui));
        let escape = egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let event = crate::ui::testing::frame(&ctx, vec![escape], |ui| screen.show(ui));
        assert_eq!(event, Some(SetupEvent::Back));
    }

    /// Frames until the layout stops moving: the grid's sizing pass, then its centring.
    fn settle(ctx: &egui::Context, screen: &mut SetupScreen) {
        for _ in 0..3 {
            crate::ui::testing::frame(ctx, Vec::new(), |ui| screen.show(ui));
        }
    }

    #[test]
    fn clicking_a_switch_flips_it() {
        let mut screen = SetupScreen::open(&installed(true, Switches::default()));
        let ctx = egui::Context::default();
        settle(&ctx, &mut screen);
        let rect = ctx
            .read_response(toggle_id("Desktop shortcut:"))
            .expect("the switch was drawn")
            .rect;
        crate::ui::testing::click(&ctx, rect.center(), |ui| screen.show(ui));
        assert_eq!(
            screen.want,
            Switches {
                desktop_shortcut: true,
                ..Switches::default()
            }
        );
    }

    #[test]
    fn from_apt_add_to_path_cannot_be_turned_off() {
        let fake = Fake::new(
            Origin::Package {
                exe: PathBuf::from("/usr/bin/lumen"),
            },
            Switches {
                path: true,
                ..Switches::default()
            },
        );
        let mut screen = SetupScreen::open(&fake);
        let ctx = egui::Context::default();
        settle(&ctx, &mut screen);
        let rect = ctx
            .read_response(toggle_id("Add to PATH:"))
            .expect("the switch was drawn")
            .rect;
        crate::ui::testing::click(&ctx, rect.center(), |ui| screen.show(ui));
        assert!(screen.want.path);
    }

    fn over_label() -> String {
        format!("Install this copy (v{}) over v0.6.0", env!("CARGO_PKG_VERSION"))
    }

    #[test]
    fn pressing_update_spins_before_it_installs_and_installs_once() {
        let fake = installed(false, Switches::INSTALL);
        let mut screen = SetupScreen::open(&fake);
        screen.press_update(10.0);
        assert_eq!(screen.update(), Update::Busy { since: 10.0, sent: false });
        assert_eq!(screen.tick(10.1), None);
        assert!(fake.calls.borrow().is_empty(), "nothing installed yet");
        let shown = texts(&mut screen);
        assert!(shown.split('|').any(|t| t == "Installing…"), "{shown}");
        assert!(!shown.contains(&over_label()), "{shown}");
        assert_eq!(screen.tick(10.0 + SPIN_LEAD), Some(SetupEvent::Install));
        assert_eq!(screen.tick(11.0), None, "Install is sent once");
        screen.press_update(11.0);
        assert_eq!(screen.update(), Update::Busy { since: 10.0, sent: true }, "a busy button ignores presses");
    }

    #[test]
    fn a_finished_update_turns_into_a_check_to_reopen_lumen() {
        // A full path on this platform: the fake refuses a relative one, as
        // "/home/me/..." is on Windows.
        let fake = Fake::new(Origin::Installed { record: Record { dir: apps_dir(), version: "0.6.0".into() }, running_it: false }, Switches::INSTALL);
        let mut screen = SetupScreen::open(&fake);
        screen.press_update(0.0);
        screen.handle(&fake, SetupEvent::Install);
        assert_eq!(*fake.calls.borrow(), [format!("install {}", apps_dir().display())]);
        assert_eq!(screen.update(), Update::Done { since: None });
        let shown = texts(&mut screen);
        assert!(shown.split('|').any(|t| t == "Installed: reopen Lumen"), "{shown}");
        assert!(!shown.contains(&over_label()), "{shown}");
        screen.press_update(5.0);
        assert_eq!(screen.tick(500.0), None, "no second install");
        assert!(matches!(screen.update(), Update::Done { .. }), "it stays done until Lumen is reopened");
    }

    #[test]
    fn a_failed_update_shows_why_and_offers_the_button_again() {
        let fake = Fake::new(Origin::Installed { record: record("relative/lumen"), running_it: false }, Switches::INSTALL);
        let mut screen = SetupScreen::open(&fake);
        screen.press_update(0.0);
        screen.handle(&fake, SetupEvent::Install);
        assert_eq!(screen.update(), Update::Idle);
        assert_eq!(screen.note(), Some(&Note::Failed("Choose a full path, not relative/lumen".into())));
        let shown = texts(&mut screen);
        assert!(shown.contains(&over_label()), "{shown}");
    }

    #[test]
    fn clicking_install_over_starts_the_spinner_and_a_busy_button_takes_no_click() {
        let fake = installed(false, Switches::INSTALL);
        let mut screen = SetupScreen::open(&fake);
        let (ctx, shapes) = drawn(&mut screen);
        let at = text_rect(&shapes, &over_label()).center();
        assert_eq!(crate::ui::testing::click(&ctx, at, |ui| screen.show(ui)), None);
        assert!(matches!(screen.update(), Update::Busy { sent: false, .. }), "{:?}", screen.update());
        let busy = screen.update();
        assert_eq!(crate::ui::testing::click(&ctx, at, |ui| screen.show(ui)), None);
        assert_eq!(screen.update(), busy);
        assert!(fake.calls.borrow().is_empty());
    }

    #[test]
    fn a_first_install_leaves_the_update_button_alone() {
        let fake = not_installed_fake();
        let mut screen = SetupScreen::open(&fake);
        screen.handle(&fake, SetupEvent::Install);
        assert_eq!(screen.update(), Update::Idle);
    }

    #[test]
    fn installing_over_from_the_installed_copy_has_no_update_button() {
        let fake = installed(true, Switches::INSTALL);
        let mut screen = SetupScreen::open(&fake);
        let shown = texts(&mut screen);
        assert!(!shown.contains("over v0.6.0"), "{shown}");
        assert!(!shown.contains("Installing"), "{shown}");
    }

    #[test]
    fn the_version_is_split_out_to_be_highlighted() {
        let fake = installed(true, Switches::default());
        let origin = fake.origin();
        assert_eq!(version_parts(&origin, false), ("Installed version ".into(), "0.6.0".into(), ".".into()));
        let own = env!("CARGO_PKG_VERSION");
        assert_eq!(version_parts(&origin, true), ("Lumen ".into(), own.into(), " was uninstalled.".into()));
        crate::i18n::set(crate::i18n::Lang::Es);
        let spanish = version_parts(&origin, false);
        crate::i18n::set(crate::i18n::Lang::En);
        assert_eq!(spanish, ("Versión instalada ".into(), "0.6.0".into(), ".".into()));
    }

    #[test]
    fn the_update_button_and_the_version_badge_read_in_every_scheme() {
        use crate::ui::theme::{Scheme, contrast, over, READABLE};
        use egui::Theme;
        for scheme in Scheme::ALL {
            for theme in [Theme::Dark, Theme::Light] {
                let v = scheme.visuals(theme);
                let (fill, ink) = lit_colors(&v);
                for hovered in [false, true] {
                    let under = over(lit_hover(&v, fill, hovered), v.panel_fill);
                    let c = contrast(ink, under);
                    assert!(c >= READABLE, "{scheme:?} {theme:?} hovered {hovered}: {c:.2}");
                }
            }
        }
    }

    #[test]
    fn the_switches_are_the_size_of_the_options_ones() {
        let fake = installed(true, Switches::INSTALL);
        let mut screen = SetupScreen::open(&fake);
        let ctx = egui::Context::default();
        crate::ui::testing::run(&ctx, Vec::new(), |ui| screen.show(ui));
        let rect = ctx.read_response(toggle_id("Add to PATH:")).expect("the switch was drawn").rect;
        assert_eq!(rect.size(), crate::ui::options::SWITCH);
    }

    /// Where the text `text` was drawn.
    fn text_rect(shapes: &[egui::epaint::ClippedShape], text: &str) -> egui::Rect {
        fn find(shape: &egui::epaint::Shape, text: &str) -> Option<egui::Rect> {
            match shape {
                egui::epaint::Shape::Text(t) if t.galley.text() == text => Some(t.galley.rect.translate(t.pos.to_vec2())),
                egui::epaint::Shape::Vec(shapes) => shapes.iter().find_map(|s| find(s, text)),
                _ => None,
            }
        }
        shapes.iter().find_map(|c| find(&c.shape, text)).unwrap_or_else(|| panic!("{text} not drawn"))
    }

    /// The bottom actions are icons only: Back first, then Uninstall, on
    /// one row, no label drawn, in both languages.
    #[test]
    fn back_then_uninstall_as_icons_on_one_row() {
        let fake = installed(true, Switches::INSTALL);
        for (lang, uninstall, back) in [
            (crate::i18n::Lang::En, "Uninstall", "Back"),
            (crate::i18n::Lang::Es, "Desinstalar", "Atrás"),
        ] {
            crate::i18n::set(lang);
            let mut screen = SetupScreen::open(&fake);
            let (ctx, shapes) = drawn(&mut screen);
            let mut words = Vec::new();
            shapes.iter().for_each(|c| collect_text(&c.shape, &mut words));
            assert!(!words.iter().any(|t| t == uninstall || t == back), "{lang:?}: no label drawn: {words:?}");
            let first = ctx.read_response(action_id(Action::Back)).expect("Back was drawn").rect;
            let second = ctx.read_response(action_id(Action::Uninstall)).expect("Uninstall was drawn").rect;
            assert!(first.right() < second.left(), "{lang:?}: Back before Uninstall, {first:?} {second:?}");
            assert!((first.center().y - second.center().y).abs() < 1.0, "{lang:?}: one row");
            assert_eq!((first.size(), second.size()), (egui::vec2(BADGE, BADGE), egui::vec2(BADGE, BADGE)), "{lang:?}: round icon buttons");
        }
        crate::i18n::set(crate::i18n::Lang::En);
    }

    /// Hovering an action names it in a tooltip.
    #[test]
    fn hovering_an_action_shows_its_name() {
        let fake = installed(true, Switches::INSTALL);
        for (action, name) in [(Action::Back, "Back"), (Action::Uninstall, "Uninstall")] {
            let mut screen = SetupScreen::open(&fake);
            let (ctx, _) = drawn(&mut screen);
            ctx.all_styles_mut(|style| style.interaction.tooltip_delay = 0.0);
            let at = ctx.read_response(action_id(action)).expect("drawn").rect.center();
            let mut words = Vec::new();
            for _ in 0..3 {
                let (_, shapes) = crate::ui::testing::run(&ctx, vec![egui::Event::PointerMoved(at)], |ui| screen.show(ui));
                words.clear();
                shapes.iter().for_each(|c| collect_text(&c.shape, &mut words));
            }
            assert!(words.iter().any(|t| t == name), "{name} in a tooltip: {words:?}");
        }
    }

    /// A machine with Lumen from apt.
    fn package_fake() -> Fake {
        Fake::new(
            Origin::Package {
                exe: PathBuf::from("/usr/bin/lumen"),
            },
            Switches {
                path: true,
                ..Switches::default()
            },
        )
    }

    /// The context and the shapes of a frame of the settled screen.
    fn drawn(screen: &mut SetupScreen) -> (egui::Context, Vec<egui::epaint::ClippedShape>) {
        let ctx = egui::Context::default();
        settle(&ctx, screen);
        let (_, shapes) = crate::ui::testing::run(&ctx, Vec::new(), |ui| screen.show(ui));
        (ctx, shapes)
    }

    /// Uninstall and Back on one centred row, in both languages; Back alone
    /// and still centred where there is nothing to uninstall.
    #[test]
    fn the_bottom_actions_are_one_centred_row() {
        for lang in [crate::i18n::Lang::En, crate::i18n::Lang::Es] {
            crate::i18n::set(lang);
            let mut screen = SetupScreen::open(&installed(true, Switches::INSTALL));
            let (ctx, shapes) = drawn(&mut screen);
            let lumen = text_rect(&shapes, "LUMEN").center().x;
            let left = ctx.read_response(action_id(Action::Back)).expect("Back was drawn").rect;
            let right = ctx
                .read_response(action_id(Action::Uninstall))
                .unwrap_or_else(|| panic!("{lang:?}: Uninstall was not drawn"))
                .rect;
            assert!(left.right() < right.left(), "{lang:?}: Back must be left of Uninstall, {left:?} {right:?}");
            assert!((left.center().y - right.center().y).abs() < 1.0, "{lang:?}: one row, at y {:.1} and {:.1}", left.center().y, right.center().y);
            let pair = (left.left() + right.right()) / 2.0;
            assert!((pair - lumen).abs() < 1.5, "{lang:?}: the pair centred at {pair:.1}, the column at {lumen:.1}");
        }
        crate::i18n::set(crate::i18n::Lang::En);
        for fake in [not_installed_fake(), package_fake()] {
            let mut screen = SetupScreen::open(&fake);
            let (ctx, shapes) = drawn(&mut screen);
            let lumen = text_rect(&shapes, "LUMEN").center().x;
            assert!(ctx.read_response(action_id(Action::Uninstall)).is_none(), "nothing to uninstall");
            let back = ctx.read_response(action_id(Action::Back)).expect("Back was drawn").rect;
            assert!((back.center().x - lumen).abs() < 1.5, "Back alone centred at {:.1}, the column at {lumen:.1}", back.center().x);
            assert!((back.height() - BADGE).abs() < 0.5, "the same style: {back:?}");
        }
    }

    /// The row's buttons still ask to uninstall and still leave; Back stays
    /// available under the question.
    #[test]
    fn the_bottom_actions_still_ask_to_uninstall_and_go_back() {
        let fake = installed(false, Switches::INSTALL);
        let mut screen = SetupScreen::open(&fake);
        let (ctx, _) = drawn(&mut screen);
        let rect = ctx.read_response(action_id(Action::Uninstall)).expect("Uninstall was drawn").rect;
        let event = crate::ui::testing::click(&ctx, rect.center(), |ui| screen.show(ui));
        assert_eq!(event, Some(SetupEvent::AskUninstall), "still asking first");
        screen.handle(&fake, SetupEvent::AskUninstall);
        assert!(screen.asking_uninstall);
        let (ctx, _) = drawn(&mut screen);
        let rect = ctx.read_response(action_id(Action::Back)).expect("Back stays while asking").rect;
        // Under the question the row reaches the test window's bottom edge: click its visible part.
        let at = egui::pos2(rect.center().x, rect.center().y.min(crate::ui::testing::SCREEN.bottom() - 8.0));
        let event = crate::ui::testing::click(&ctx, at, |ui| screen.show(ui));
        assert_eq!(event, Some(SetupEvent::Back));
        assert!(fake.calls.borrow().is_empty(), "nothing was removed: {:?}", fake.calls.borrow());
    }

    /// Each bottom action's badged icon stands out from its badge, at rest and
    /// under the pointer, and its label reads on the panel in every scheme:
    /// red for the permanent delete, the link's blue for leaving.
    #[test]
    fn the_action_badges_and_their_labels_read_in_every_scheme() {
        use crate::ui::theme::{contrast, over, Scheme, STANDS_OUT};
        for scheme in Scheme::ALL {
            for theme in [egui::Theme::Dark, egui::Theme::Light] {
                let v = scheme.visuals(theme);
                assert_eq!(Action::Uninstall.tint(&v), theme::danger(&v), "{scheme:?} {theme:?}: red to uninstall");
                assert_eq!(Action::Back.tint(&v), v.hyperlink_color, "{scheme:?} {theme:?}: the link's blue to leave");
                for action in [Action::Uninstall, Action::Back] {
                    let mut shown = Vec::new();
                    for hovered in [0.0, 1.0] {
                        let (fill, ink) = badge(&v, action, hovered);
                        let behind = over(fill, v.panel_fill);
                        let stands = contrast(ink, behind);
                        assert!(stands >= STANDS_OUT, "{scheme:?} {theme:?} {action:?} hovered {hovered}: the icon on its badge {stands:.2}");
                        shown.push(contrast(behind, v.panel_fill));
                    }
                    assert!(shown[1] > shown[0], "{scheme:?} {theme:?} {action:?}: the hovered badge {:.2} stronger than at rest {:.2}", shown[1], shown[0]);
                }
            }
        }
    }

    /// The note's card: its text reads at AA and its mark stands out on it,
    /// done and failed, in every scheme.
    #[test]
    fn the_note_card_reads_in_every_scheme() {
        use crate::ui::theme::{contrast, Scheme, READABLE, STANDS_OUT};
        for scheme in Scheme::ALL {
            for theme in [egui::Theme::Dark, egui::Theme::Light] {
                let v = scheme.visuals(theme);
                for failed in [false, true] {
                    let (card, text, mark) = note_colors(&v, failed);
                    let lift = contrast(card, v.panel_fill);
                    assert!(lift >= 1.05, "{scheme:?} {theme:?}: the card on the panel {lift:.2}");
                    let reads = contrast(text, card);
                    assert!(reads >= READABLE, "{scheme:?} {theme:?} failed {failed}: the note {reads:.2}");
                    let stands = contrast(mark, card);
                    assert!(stands >= STANDS_OUT, "{scheme:?} {theme:?} failed {failed}: its mark {stands:.2}");
                }
            }
        }
    }

    /// The note shows as a card centred under the buttons, and stays frame
    /// after frame until the screen replaces it.
    #[test]
    fn the_note_is_a_card_under_the_buttons_that_stays() {
        let fake = installed(true, Switches::INSTALL);
        let mut screen = SetupScreen::open(&fake);
        screen.want.default = true;
        screen.handle(&fake, SetupEvent::Modify);
        let note = Note::Done("Changes applied.".into());
        assert_eq!(screen.note(), Some(&note));
        let (ctx, shapes) = drawn(&mut screen);
        let lumen = text_rect(&shapes, "LUMEN").center().x;
        let back = ctx.read_response(action_id(Action::Back)).expect("Back was drawn").rect;
        for _ in 0..3 {
            let (_, shapes) = crate::ui::testing::run(&ctx, Vec::new(), |ui| screen.show(ui));
            let text = text_rect(&shapes, "Changes applied.");
            assert!(text.center().y > back.bottom(), "the note sits under the buttons: {text:?} {back:?}");
            // The card is centred; its text starts after its mark.
            let centred = lumen + (NOTE_ICON + NOTE_GAP) / 2.0;
            assert!((text.center().x - centred).abs() < 1.5, "the card centred on the column: the note at {:.1}, the column at {centred:.1}", text.center().x);
            assert_eq!(screen.note(), Some(&note), "it stays until replaced");
        }
    }

    #[test]
    fn in_spanish_the_header_and_the_buttons_centre_on_the_switches() {
        crate::i18n::set(crate::i18n::Lang::Es);
        let fake = installed(false, Switches::INSTALL);
        let mut screen = SetupScreen::open(&fake);
        let ctx = egui::Context::default();
        crate::ui::testing::run(&ctx, Vec::new(), |ui| screen.show(ui));
        let (_, shapes) = crate::ui::testing::run(&ctx, Vec::new(), |ui| screen.show(ui));
        let left = text_rect(&shapes, "Acceso directo en el escritorio:").left();
        let right = ctx.read_response(toggle_id("Set as default:")).expect("drawn").rect.right();
        let lumen = text_rect(&shapes, "LUMEN").center().x;
        let uninstall = ctx.read_response(action_id(Action::Uninstall)).expect("Uninstall was drawn").rect;
        let back = ctx.read_response(action_id(Action::Back)).expect("Back was drawn").rect;
        crate::i18n::set(crate::i18n::Lang::En);
        let switches = (left + right) / 2.0;
        assert!((lumen - switches).abs() < 1.5, "LUMEN at {lumen}, switches at {switches}");
        // The pair of buttons, not either label: each has its badge on its left.
        let pair = (uninstall.left() + back.right()) / 2.0;
        assert!((pair - switches).abs() < 1.5, "the buttons at {pair}, switches at {switches}");
    }

    /// The laptop's window (1184x650 pixels at 125%) and Lumen's first one, in points.
    const WINDOWS: [egui::Vec2; 2] = [egui::vec2(947.0, 520.0), egui::vec2(960.0, 640.0)];

    /// One frame of a window of `size` as `LumenApp::show_setup` draws it (the
    /// caption strip, then the screen): the room the screen got and the shapes.
    fn window(ctx: &egui::Context, screen: &mut SetupScreen, size: egui::Vec2, events: Vec<egui::Event>) -> (egui::Rect, Vec<egui::epaint::ClippedShape>) {
        let mut view = egui::Rect::NOTHING;
        let input = egui::RawInput { events, screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)), ..Default::default() };
        let mut output = ctx.run_ui(input, |root| {
            egui::Panel::top("setup_caption").frame(crate::ui::caption::frame(root.style())).show_separator_line(false).show(root, |ui| crate::ui::caption::show(ui, |ui| ui.add_space(24.0)));
            egui::CentralPanel::default_margins().show(root, |ui| {
                view = ui.max_rect();
                screen.show(ui);
            });
        });
        output.textures_delta.clear();
        (view, output.shapes)
    }

    fn app_context() -> egui::Context {
        let ctx = egui::Context::default();
        crate::appearance::Appearance::default().apply(&ctx);
        ctx
    }

    const LONG_FAILURE: &str = "Cannot write /home/me/.config/mimeapps.list: Permission denied (os error 13). The other switches were applied; open Lumen Setup again to retry.";

    /// Every state of the screen, named, with the texts it must show.
    fn every_state() -> Vec<(String, SetupScreen, Vec<String>)> {
        let notes = [None, Some(Note::Done("Changes applied.".into())), Some(Note::Failed(LONG_FAILURE.into()))];
        #[cfg(any(windows, target_os = "linux"))]
        let checks = {
            use crate::setup::update::Status;
            let check = |status, installs, working, held| UpdateCheck { status, working, installs, held };
            let available = Status::Available { version: "9.0.0".into() };
            [
                (check(Status::Idle, true, false, false), tr!("Check for updates").to_owned()),
                (check(available.clone(), true, false, false), tr!("Update to v{0}", "9.0.0")),
                (check(available, false, false, false), tr!("Lumen {0} is available.", "9.0.0")),
                (check(Status::Ready, true, true, false), tr!("Waiting for file operations to finish…").to_owned()),
                (check(Status::Downloading { percent: 100 }, true, false, false), tr!("Downloading… {0}%", 100)),
                (check(Status::Ready, true, false, true), tr!("Restart to update").to_owned()),
                (check(Status::UpToDate, true, false, false), tr!("Lumen is up to date").to_owned()),
            ]
        };
        #[cfg(not(any(windows, target_os = "linux")))]
        let checks = [((), String::new())];
        // The machine, by_installer, the installer's uninstaller.
        let mut machines = Vec::new();
        for by_installer in [false, true] {
            machines.push(("not installed", by_installer, false));
            for uninstaller in [false, true] {
                if by_installer || !uninstaller {
                    machines.push(("installed, running it", by_installer, uninstaller));
                    machines.push(("installed, another copy", by_installer, uninstaller));
                }
            }
        }
        machines.push(("apt", false, false));
        let mut states = Vec::new();
        for (kind, by_installer, uninstaller) in machines {
            let installed_kind = kind.starts_with("installed");
            let fake = Fake {
                uninstaller,
                ..match kind {
                    "not installed" => not_installed_fake(),
                    "apt" => package_fake(),
                    _ => installed(kind == "installed, running it", Switches::INSTALL),
                }
            };
            // Where the installer installs, only its own install is offered updates.
            let checked = if by_installer { kind == "installed, running it" && uninstaller } else { matches!(kind, "apt" | "installed, running it") };
            for (i, (check, checked_text)) in checks.iter().take(if checked { checks.len() } else { 1 }).enumerate() {
                // apt's files are apt's: it never offers to install one.
                if kind == "apt" && i == 1 {
                    continue;
                }
                for note in &notes {
                    for asking in [false, true] {
                        if asking && !installed_kind {
                            continue;
                        }
                        let mut screen = SetupScreen::open(&fake).by_installer(by_installer);
                        screen.note = note.clone();
                        screen.asking_uninstall = asking;
                        #[cfg(any(windows, target_os = "linux"))]
                        {
                            screen.check = check.clone();
                        }
                        #[cfg(not(any(windows, target_os = "linux")))]
                        let _ = check;
                        let mut shown: Vec<String> = vec!["LUMEN".into()];
                        if let Some(Note::Done(text) | Note::Failed(text)) = note {
                            shown.push(text.clone());
                        }
                        if !(by_installer && kind == "not installed") {
                            shown.extend([tr!("Desktop shortcut:"), tr!("Set as default:"), tr!("Right-click entries:"), tr!("Add to PATH:")].map(String::from));
                        }
                        if checked && cfg!(any(windows, target_os = "linux")) {
                            shown.push(checked_text.clone());
                        }
                        if by_installer {
                            shown.push(tr!("Open the download page").into());
                            if checked {
                                shown.push(tr!("To change these switches, run its installer again.").into());
                            }
                        } else {
                            shown.push(if kind == "not installed" { tr!("Install") } else { tr!("Modify") }.into());
                            if kind == "installed, another copy" {
                                shown.push(tr!("Install this copy (v{0}) over v{1}", env!("CARGO_PKG_VERSION"), "0.6.0"));
                            }
                        }
                        if kind == "apt" {
                            shown.push(APT_REMOVE.into());
                        }
                        if asking {
                            shown.extend([tr!("Uninstall"), tr!("Cancel")].map(String::from));
                        }
                        let note = note.as_ref().map(|n| matches!(n, Note::Failed(_)));
                        let name = format!("{kind}; by_installer {by_installer}; uninstaller {uninstaller}; asking {asking}; failed note {note:?}; {checked_text}");
                        states.push((name, screen, shown));
                    }
                }
            }
        }
        // After uninstalling the running copy.
        let fake = installed(true, Switches::INSTALL);
        for by_installer in [false, true] {
            let mut screen = SetupScreen::open(&installed(true, Switches::INSTALL)).by_installer(by_installer);
            screen.handle(&fake, SetupEvent::Uninstall);
            *fake.origin.borrow_mut() = installed(true, Switches::INSTALL).origin();
            states.push((format!("uninstalled; by_installer {by_installer}"), screen, vec!["LUMEN".into(), tr!("Close Lumen").into()]));
        }
        states
    }

    /// What of the frame is not wholly in `view`, or was not drawn at all.
    fn out_of_view(screen: &SetupScreen, view: egui::Rect, shapes: &[egui::epaint::ClippedShape], shown: &[String]) -> Vec<String> {
        let mut problems = Vec::new();
        if screen.overflow > 0.5 {
            problems.push(format!("the content is {} points taller than its viewport", screen.overflow));
        }
        let mut words = Vec::new();
        shapes.iter().for_each(|c| collect_text(&c.shape, &mut words));
        problems.extend(shown.iter().filter(|line| !words.contains(line)).map(|line| format!("{line} not drawn")));
        let room = view.expand(0.5);
        for clipped in shapes {
            let rect = clipped.shape.visual_bounding_rect();
            // Not the caption strip above the screen, nor the panel behind it.
            if rect.is_positive() && rect.bottom() > view.top() + 1.0 && rect.height() < view.height() && !room.contains_rect(rect) {
                let mut text = Vec::new();
                collect_text(&clipped.shape, &mut text);
                problems.push(format!("{text:?} at {rect:?}, outside {view:?}"));
            }
        }
        problems
    }

    /// S21: in the laptop's window and in the first one nothing is cut off, in
    /// either language and any state, from the first frame on.
    #[test]
    fn every_state_fits_the_window_without_scrolling() {
        let mut failures = Vec::new();
        for lang in [crate::i18n::Lang::En, crate::i18n::Lang::Es] {
            crate::i18n::set(lang);
            for size in WINDOWS {
                for (name, mut screen, shown) in every_state() {
                    let ctx = app_context();
                    for frame in 0..3 {
                        let (view, shapes) = window(&ctx, &mut screen, size, Vec::new());
                        let problems = out_of_view(&screen, view, &shapes, &shown);
                        if !problems.is_empty() {
                            failures.push(format!("{lang:?} {size:?} frame {frame} [{name}]: {}", problems.join("; ")));
                            break;
                        }
                    }
                }
            }
        }
        crate::i18n::set(crate::i18n::Lang::En);
        assert!(failures.is_empty(), "{} states cut off, first ones:\n{}", failures.len(), failures[..failures.len().min(12)].join("\n"));
    }

    /// Where there is room the screen keeps the big logo over the name and the
    /// path under its label; a resize changes the layout in its own frame.
    #[test]
    fn a_tall_window_keeps_the_present_layout_and_a_resize_is_followed() {
        let mut screen = SetupScreen::open(&installed(true, Switches::INSTALL));
        let ctx = app_context();
        for (size, tall) in [(egui::vec2(960.0, 900.0), true), (WINDOWS[0], false), (egui::vec2(960.0, 900.0), true)] {
            let (view, shapes) = window(&ctx, &mut screen, size, Vec::new());
            let name = text_rect(&shapes, "LUMEN");
            let label = text_rect(&shapes, "Installed Path:");
            let path = text_rect(&shapes, "/home/me/.local/share/lumen");
            if tall {
                assert!(name.top() >= view.top() + 16.0 + LOGO, "the logo above the name: {name:?} in {view:?}");
                assert!((name.center().x - view.center().x).abs() < 1.5, "the name centred: {name:?}");
                assert!(path.top() >= label.bottom(), "the path under its label: {label:?} {path:?}");
            } else {
                assert!(name.top() < view.top() + LOGO / 2.0, "a small logo beside the name: {name:?} in {view:?}");
                assert!(path.top() < label.bottom() && path.left() > label.right(), "one row: {label:?} {path:?}");
            }
        }
    }

    /// The bundled fonts, `scale` times as big: some families have much taller lines.
    fn tall_font(ctx: &egui::Context, scale: f32) {
        let mut fonts = egui::FontDefinitions::default();
        for data in fonts.font_data.values_mut() {
            std::sync::Arc::make_mut(data).tweak.scale *= scale;
        }
        ctx.set_fonts(fonts);
    }

    /// The compact header ends above the separator, the version's badge included,
    /// however tall the user's font is.
    #[test]
    fn the_version_badge_stays_above_the_separator() {
        for scale in [1.0, 1.3] {
            let mut screen = SetupScreen::open(&installed(true, Switches::INSTALL));
            let ctx = app_context();
            tall_font(&ctx, scale);
            let (_, shapes) = window(&ctx, &mut screen, WINDOWS[0], Vec::new());
            let number = text_rect(&shapes, "0.6.0");
            let badge = shapes
                .iter()
                .filter_map(|c| match &c.shape {
                    egui::epaint::Shape::Rect(r) if r.rect.contains_rect(number) && r.rect.height() < number.height() + 10.0 => Some(r.rect),
                    _ => None,
                })
                .next()
                .expect("the badge was drawn");
            let line = shapes
                .iter()
                .filter_map(|c| match &c.shape {
                    egui::epaint::Shape::LineSegment { points, .. } if points[0].y == points[1].y && points[0].y > number.top() => Some(points[0].y),
                    _ => None,
                })
                .fold(f32::INFINITY, f32::min);
            assert!(line.is_finite(), "a separator was drawn");
            assert!(badge.bottom() < line, "the badge {badge:?} over the separator at {line}");
        }
    }

    /// The two switches of a row, and their names, sit on one line.
    #[test]
    fn both_columns_of_switches_share_their_line() {
        for lang in [crate::i18n::Lang::En, crate::i18n::Lang::Es] {
            crate::i18n::set(lang);
            for (size, scale) in [(WINDOWS[0], 1.0), (WINDOWS[0], 1.3), (egui::vec2(960.0, 900.0), 1.0)] {
                let mut screen = SetupScreen::open(&installed(true, Switches::INSTALL));
                let ctx = app_context();
                tall_font(&ctx, scale);
                let (_, shapes) = window(&ctx, &mut screen, size, Vec::new());
                for (left, left_name, right, right_name) in [
                    ("Desktop shortcut:", tr!("Desktop shortcut:"), "Set as default:", tr!("Set as default:")),
                    ("Right-click entries:", tr!("Right-click entries:"), "Add to PATH:", tr!("Add to PATH:")),
                ] {
                    let switch = |name| ctx.read_response(toggle_id(name)).expect("the switch was drawn").rect.center().y;
                    let ys = [text_rect(&shapes, left_name).center().y, switch(left), text_rect(&shapes, right_name).center().y, switch(right)];
                    assert!(ys.iter().all(|y| (y - ys[0]).abs() < 0.6), "{lang:?} {size:?} font x{scale} {left} / {right}: {ys:?}");
                }
            }
        }
        crate::i18n::set(crate::i18n::Lang::En);
    }

    /// Side by side in the compact layout, Modify and the update button are
    /// centred on the column together.
    #[test]
    fn the_shared_row_of_modify_and_the_update_button_is_centred() {
        let mut screen = SetupScreen::open(&installed(false, Switches::INSTALL));
        let ctx = app_context();
        let (view, shapes) = window(&ctx, &mut screen, WINDOWS[0], Vec::new());
        let modify = text_rect(&shapes, "Modify");
        let label = text_rect(&shapes, &over_label());
        assert!((modify.center().y - label.center().y).abs() < 1.5, "one row: {modify:?} {label:?}");
        // The pill ends its padding after its label.
        let middle = (modify.left() + label.right() + PILL_PAD) / 2.0;
        assert!((middle - view.center().x).abs() < 1.5, "centred at {middle}, the column at {}", view.center().x);
    }

    /// Below the target size the screen scrolls, and a question just asked is
    /// scrolled to, once.
    #[test]
    fn in_a_small_window_the_question_is_scrolled_into_view_once() {
        let fake = installed(true, Switches::INSTALL);
        let mut screen = SetupScreen::open(&fake);
        let ctx = app_context();
        let size = egui::Vec2::from(crate::config::MIN_WINDOW);
        let settle = |screen: &mut SetupScreen, events: Vec<egui::Event>| {
            window(&ctx, screen, size, events);
            (0..30).map(|_| window(&ctx, screen, size, Vec::new())).last().expect("frames ran")
        };
        settle(&mut screen, Vec::new());
        assert!(screen.overflow > 0.5, "it scrolls: {}", screen.overflow);
        screen.handle(&fake, SetupEvent::AskUninstall);
        let (view, shapes) = settle(&mut screen, Vec::new());
        for answer in ["Uninstall", "Cancel"] {
            let rect = text_rect(&shapes, answer);
            assert!(view.contains_rect(rect), "{answer} in view: {rect:?} in {view:?}");
        }
        let up = egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, 2000.0), phase: egui::TouchPhase::Move, modifiers: egui::Modifiers::NONE };
        let (view, shapes) = settle(&mut screen, vec![egui::Event::PointerMoved(view.center()), up]);
        assert!(text_rect(&shapes, "LUMEN").top() >= view.top(), "scrolled back to the top, and it stays there");
    }

    #[cfg(any(windows, target_os = "linux"))]
    mod update {
        use super::*;
        use crate::setup::update::Status;

        fn check(status: Status) -> UpdateCheck {
            UpdateCheck { status, working: false, installs: true, held: false }
        }

        fn available() -> Status {
            Status::Available { version: "9.0.0".into() }
        }

        fn shows(screen: &mut SetupScreen, text: &str) -> bool {
            texts(screen).split('|').any(|t| t == text)
        }

        /// Clicks the text `label`; what the screen asked for.
        fn click_on(screen: &mut SetupScreen, label: &str) -> Option<SetupEvent> {
            let (ctx, shapes) = drawn(screen);
            let at = text_rect(&shapes, label).center();
            crate::ui::testing::click(&ctx, at, |ui| screen.show(ui))
        }

        #[test]
        fn check_for_updates_is_offered_to_the_installed_copy_and_to_apts_only() {
            for (fake, offered) in [(installed(true, Switches::INSTALL), true), (package_fake(), true), (installed(false, Switches::INSTALL), false), (not_installed_fake(), false)] {
                let mut screen = SetupScreen::open(&fake);
                screen.check = check(Status::Idle);
                let origin = screen.origin().clone();
                assert_eq!(shows(&mut screen, "Check for updates"), offered, "{origin:?}");
            }
        }

        #[test]
        fn the_update_button_says_where_the_update_stands_and_asks_for_the_next_step() {
            let fake = installed(true, Switches::INSTALL);
            let mut screen = SetupScreen::open(&fake);
            screen.check = check(Status::Idle);
            assert_eq!(click_on(&mut screen, "Check for updates"), Some(SetupEvent::CheckForUpdates));
            screen.check = check(Status::UpToDate);
            assert_eq!(click_on(&mut screen, "Lumen is up to date"), Some(SetupEvent::CheckForUpdates), "it can ask again");
            screen.check = check(available());
            assert_eq!(click_on(&mut screen, "Update to v9.0.0"), Some(SetupEvent::Update));
            for (status, working, label) in [
                (Status::Checking, false, "Checking…"),
                (Status::Downloading { percent: 42 }, false, "Downloading… 42%"),
                (Status::Installing, false, "Installing…"),
                (Status::Ready, false, "Installing…"),
                (Status::Ready, true, "Waiting for file operations to finish…"),
            ] {
                screen.check = UpdateCheck { status, working, installs: true, held: false };
                assert_eq!(click_on(&mut screen, label), None, "{label}");
            }
        }

        #[test]
        fn a_called_off_restart_offers_to_restart_whatever_runs() {
            let fake = installed(true, Switches::INSTALL);
            let mut screen = SetupScreen::open(&fake);
            for working in [false, true] {
                screen.check = UpdateCheck { status: Status::Ready, working, installs: true, held: true };
                assert_eq!(click_on(&mut screen, "Restart to update"), Some(SetupEvent::Restart), "working: {working}");
            }
            screen.check = UpdateCheck { status: available(), working: false, installs: true, held: true };
            assert!(shows(&mut screen, "Update to v9.0.0"), "only a staged update is restarted into");
        }

        #[test]
        fn a_newer_version_setup_does_not_install_offers_its_download_page() {
            for (fake, installs) in [(package_fake(), true), (installed(true, Switches::INSTALL), false)] {
                let mut screen = SetupScreen::open(&fake);
                screen.check = UpdateCheck { status: available(), working: false, installs, held: false };
                let shown = texts(&mut screen);
                assert!(shown.contains("Lumen 9.0.0 is available.") && !shown.contains("Update to"), "{shown}");
                assert_eq!(click_on(&mut screen, "Open the download page"), Some(SetupEvent::OpenDownloadPage));
            }
        }

        #[test]
        fn a_failure_is_a_note_and_a_new_try_clears_it() {
            let fake = installed(true, Switches::INSTALL);
            let mut screen = SetupScreen::open(&fake);
            assert_eq!(screen.installed_dir(), Some(PathBuf::from("/home/me/.local/share/lumen")));
            assert_eq!(SetupScreen::open(&installed(false, Switches::INSTALL)).installed_dir(), None);
            screen.fail("Cannot check for updates: offline".into());
            assert_eq!(screen.note(), Some(&Note::Failed("Cannot check for updates: offline".into())));
            screen.handle(&fake, SetupEvent::CheckForUpdates);
            assert_eq!(screen.note(), None);
            assert!(fake.calls.borrow().is_empty(), "the machine is not touched");
        }

        const CHANGE: &str = "To change these switches, run its installer again.";

        #[test]
        fn by_installer_only_its_own_running_install_is_offered_updates() {
            for (running_it, uninstaller) in [(true, true), (true, false), (false, true), (false, false)] {
                let fake = Fake { uninstaller, ..installed(running_it, Switches::INSTALL) };
                let mut screen = SetupScreen::open(&fake).by_installer(true);
                screen.check = check(Status::Idle);
                let offered = running_it && uninstaller;
                let case = format!("running it: {running_it}, uninstaller: {uninstaller}");
                assert_eq!(shows(&mut screen, "Check for updates"), offered, "{case}");
                assert_eq!(shows(&mut screen, CHANGE), offered, "{case}");
                assert_eq!(shows(&mut screen, BY_INSTALLER_INSTALLED), !offered, "{case}");
                assert!(shows(&mut screen, "Open the download page"), "{case}");
                assert!(!shows(&mut screen, "Modify"), "{case}");
            }
            let mut screen = SetupScreen::open(&not_installed_fake()).by_installer(true);
            assert!(!shows(&mut screen, "Check for updates") && shows(&mut screen, BY_INSTALLER_MISSING));
        }

        #[test]
        fn by_installer_the_update_button_and_the_download_page_ask_for_their_own() {
            let fake = Fake { uninstaller: true, ..installed(true, Switches::INSTALL) };
            let mut screen = SetupScreen::open(&fake).by_installer(true);
            screen.check = check(Status::Idle);
            assert_eq!(click_on(&mut screen, "Check for updates"), Some(SetupEvent::CheckForUpdates));
            assert_eq!(click_on(&mut screen, "Open the download page"), Some(SetupEvent::OpenDownloadPage));
            screen.check = check(available());
            assert_eq!(click_on(&mut screen, "Update to v9.0.0"), Some(SetupEvent::Update));
            assert_eq!(click_on(&mut screen, "Open the download page"), Some(SetupEvent::OpenDownloadPage));
            screen.check = UpdateCheck { status: Status::Ready, working: true, installs: true, held: true };
            assert_eq!(click_on(&mut screen, "Restart to update"), Some(SetupEvent::Restart));
            assert_eq!(screen.installed_dir(), Some(PathBuf::from("/home/me/.local/share/lumen")));
        }

        /// S21: the fit test sees only the window; a row too narrow would squeeze a button.
        #[test]
        fn by_installer_the_two_buttons_hold_their_labels_and_never_overlap() {
            for lang in [crate::i18n::Lang::En, crate::i18n::Lang::Es] {
                crate::i18n::set(lang);
                for size in WINDOWS {
                    for (status, held, label) in [
                        (Status::Idle, false, tr!("Check for updates").to_owned()),
                        (available(), false, tr!("Update to v{0}", "9.0.0")),
                        (Status::Ready, false, tr!("Waiting for file operations to finish…").to_owned()),
                        (Status::Ready, true, tr!("Restart to update").to_owned()),
                    ] {
                        let fake = Fake { uninstaller: true, ..installed(true, Switches::INSTALL) };
                        let mut screen = SetupScreen::open(&fake).by_installer(true);
                        screen.check = UpdateCheck { status, working: true, installs: true, held };
                        let ctx = app_context();
                        window(&ctx, &mut screen, size, Vec::new());
                        let (_, shapes) = window(&ctx, &mut screen, size, Vec::new());
                        let pills: Vec<egui::Rect> = shapes
                            .iter()
                            .filter_map(|c| match &c.shape {
                                egui::epaint::Shape::Rect(r) if (r.rect.height() - PILL_HEIGHT).abs() < 0.5 => Some(r.rect),
                                _ => None,
                            })
                            .collect();
                        let case = format!("{lang:?} {size:?} {label}: {pills:?}");
                        assert_eq!(pills.len(), 2, "{case}");
                        assert!(!pills[0].intersects(pills[1]), "{case}");
                        for text in [label.as_str(), tr!("Open the download page")] {
                            let text = text_rect(&shapes, text);
                            assert!(pills.iter().any(|pill| pill.contains_rect(text)), "{case}: {text:?}");
                        }
                    }
                }
            }
            crate::i18n::set(crate::i18n::Lang::En);
        }

        #[test]
        fn by_installer_a_version_setup_cannot_install_is_named_over_the_one_download_button() {
            let fake = Fake { uninstaller: true, ..installed(true, Switches::INSTALL) };
            let mut screen = SetupScreen::open(&fake).by_installer(true);
            screen.check = UpdateCheck { status: available(), working: false, installs: false, held: false };
            let shown = texts(&mut screen);
            assert!(has_line(&shown, "Lumen 9.0.0 is available.") && !shown.contains("Update to"), "{shown}");
            assert_eq!(shown.split('|').filter(|line| *line == "Open the download page").count(), 1, "{shown}");
        }
    }
}
