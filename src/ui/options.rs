//! The Options window: Ctrl+, (or ☰ ▸ Options) opens it
//! centred on the window. A search box on top narrows the rows by name and by
//! the words that point to them; each row names its option, says what it
//! does and holds its control, with a reset icon while it differs from the
//! default. Up/Down pick a row, Enter uses it, Left/Right step a number row
//! while the search box is empty (with text in it they move the caret), and
//! Escape closes (or goes back from a list of choices). The font rows open a
//! short list of the families Lumen offers, with a last line that shows every
//! other installed family, read once per session.

use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};

use eframe::egui;

use crate::appearance::{Appearance, BackdropMotion, FONT_SIZES, INSPECTOR_FONT_SIZES, InspectorLayout, SPACINGS};
use crate::behavior::{Behavior, CharKey, NewTab, Startup};
use crate::fonts::Catalogue;
use crate::i18n::{Language, tr};
use crate::keymap::{self, Keymap};
use crate::ui::theme::{Scheme, Schemes};
use crate::ui::{shortcuts_page, user_themes};

/// Every setting the window edits.
#[derive(Clone, PartialEq, Default)]
struct Prefs {
    schemes: Schemes,
    appearance: Appearance,
    behavior: Behavior,
}

/// One option, a row of the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Opt {
    /// The interface's language, first so it is found in any language.
    Language,
    /// "System Light / Dark Scheme": a switch.
    System,
    /// One scheme for both system themes.
    Scheme,
    /// The scheme for the light and the dark system theme, with the switch on.
    Light,
    Dark,
    /// The scheme's moving scene behind see-through panels: listed only while a scheme that has one is in use.
    Backdrop,
    /// How much it moves: listed only while it is on.
    Motion,
    /// The appearance options: the fonts of the whole UI and of the
    /// inspector, their sizes, the space between list items, the corners, the
    /// animations and the tooltips, and where the inspector opens.
    Font,
    FontSize,
    InspectorFont,
    InspectorFontSize,
    Spacing,
    Animations,
    RoundCorners,
    Tooltips,
    InspectorLayout,
    Overscroll,
    ReverseScroll,
    CharKey,
    Startup,
    /// Linux only: one look for a newer release at start.
    CheckUpdates,
    NewTab,
    CompactPaths,
    Breadcrumbs,
    Extensions,
    /// Windows only: the protected (hidden and system) entries.
    SystemFiles,
    /// The page where the keys are changed; they are not kept with the settings.
    Shortcuts,
}

/// The appearance rows, between the color schemes and the behavior, in File
/// Pilot's order.
const APPEARANCE: [Opt; 9] = [Opt::Font, Opt::FontSize, Opt::InspectorFont, Opt::InspectorFontSize, Opt::Spacing, Opt::Animations, Opt::RoundCorners, Opt::Tooltips, Opt::InspectorLayout];

/// A number a row edits and how: its value, the range it stays in (its own,
/// never another row's) and the control that edits it. Every row steps by one.
#[derive(Debug, Clone)]
struct Number {
    value: u8,
    range: RangeInclusive<u8>,
    control: Control,
}

/// How a number row is edited.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Control {
    /// The "− n +" stepper.
    Stepper,
    /// The slider, its track 0 to 10.
    Slider,
}

/// The behavior rows, after the color schemes and the appearance options.
const BEHAVIOR: [Opt; 11] = [Opt::Overscroll, Opt::ReverseScroll, Opt::CharKey, Opt::Startup, Opt::CheckUpdates, Opt::NewTab, Opt::CompactPaths, Opt::Breadcrumbs, Opt::Extensions, Opt::SystemFiles, Opt::Shortcuts];

impl Opt {
    fn label(self) -> &'static str {
        match self {
            Opt::Language => tr!("Language"),
            Opt::System => tr!("System Light / Dark Scheme"),
            Opt::Scheme => tr!("Color Scheme"),
            Opt::Light => tr!("Light Color Scheme"),
            Opt::Dark => tr!("Dark Color Scheme"),
            Opt::Backdrop => tr!("Animated Backdrop"),
            Opt::Motion => tr!("Backdrop Motion"),
            Opt::Font => tr!("Font"),
            Opt::FontSize => tr!("Font Size"),
            Opt::InspectorFont => tr!("Inspector Font"),
            Opt::InspectorFontSize => tr!("Inspector Font Size"),
            Opt::Spacing => tr!("Spacing"),
            Opt::Animations => tr!("Animations"),
            Opt::RoundCorners => tr!("Round Corners"),
            Opt::Tooltips => tr!("Show Tooltips"),
            Opt::InspectorLayout => tr!("Inspector Layout"),
            Opt::Overscroll => tr!("Scroll Beyond Last Item"),
            Opt::ReverseScroll => tr!("Reverse Scroll Direction"),
            Opt::CharKey => tr!("Character Key Action"),
            Opt::Startup => tr!("Load On Startup"),
            Opt::CheckUpdates => tr!("Check for updates on startup"),
            Opt::NewTab => tr!("New Tab Show"),
            Opt::CompactPaths => tr!("Display Compact Paths"),
            Opt::Breadcrumbs => tr!("Display Path Breadcrumbs"),
            Opt::Extensions => tr!("Show File Extension"),
            Opt::SystemFiles => tr!("Show System Files"),
            Opt::Shortcuts => tr!("Keyboard Shortcuts"),
        }
    }

    /// Words the search also finds the row by, lowercase, in English and
    /// Spanish whatever the interface's language.
    fn aliases(self) -> &'static [&'static str] {
        match self {
            Opt::Language => &["language", "english", "spanish", "translation", "idioma", "lenguaje", "español", "inglés", "traducción"],
            Opt::System => &["theme", "dark", "light", "system", "tema", "oscuro", "claro", "sistema"],
            Opt::Scheme | Opt::Light | Opt::Dark => &["theme", "color", "palette", "tema", "paleta"],
            Opt::Backdrop => &["aurora", "backdrop", "background", "animated", "translucent", "motion", "fondo", "animado", "translúcido", "movimiento"],
            Opt::Motion => &["aurora", "backdrop", "motion", "animation", "fps", "speed", "smooth", "fluid", "battery", "fondo", "movimiento", "fluido", "suave", "batería"],
            Opt::Font => &["font", "typeface", "family", "fuente", "tipografía", "letra"],
            Opt::FontSize => &["size", "scale", "zoom", "text", "font", "tamaño", "escala", "letra", "fuente"],
            Opt::InspectorFont => &["inspector", "preview", "font", "family", "fuente", "vista previa", "previsualización"],
            Opt::InspectorFontSize => &["size", "inspector", "preview", "tamaño", "fuente", "vista previa"],
            Opt::Spacing => &["spacing", "gap", "space", "espacio", "separación"],
            Opt::Animations => &["animation", "motion", "blink", "animación"],
            Opt::RoundCorners => &["corner", "round", "radius", "esquina", "redondeado"],
            Opt::Tooltips => &["tooltip", "hint", "hover", "ayuda", "sugerencia"],
            Opt::InspectorLayout => &["layout", "inspector", "preview", "side", "panel", "disposición", "posición", "lado"],
            Opt::Overscroll => &["scroll", "overscroll", "space", "end", "desplazar", "espacio", "final"],
            Opt::ReverseScroll => &["scroll", "wheel", "invert", "natural", "desplazar", "rueda", "invertir"],
            Opt::CharKey => &["key", "letter", "type", "filter", "hotkey", "jump", "tecla", "letra", "escribir", "filtro", "atajo", "saltar"],
            Opt::Startup => &["start", "startup", "launch", "session", "open", "inicio", "iniciar", "sesión", "abrir"],
            Opt::CheckUpdates => &["update", "upgrade", "version", "release", "startup", "github", "actualizar", "actualizaciones", "versión", "inicio"],
            Opt::NewTab => &["tab", "open", "root", "home", "pestaña", "abrir", "raíz", "personal"],
            Opt::CompactPaths => &["path", "address", "compact", "short", "trim", "home", "ruta", "dirección", "compacta", "corta", "recortar"],
            Opt::Breadcrumbs => &["path", "address", "breadcrumb", "crumb", "visited", "subfolder", "ruta", "dirección", "migas", "visitadas", "subcarpeta"],
            Opt::Extensions => &["extension", "file", "name", "type", "extensión", "archivo", "nombre", "tipo"],
            Opt::SystemFiles => &["system", "protected", "os", "windows", "sistema", "protegido", "oculto"],
            Opt::Shortcuts => &["key", "keyboard", "shortcut", "hotkey", "keymap", "binding", "tecla", "teclado", "atajo", "combinación"],
        }
    }

    fn about(self) -> &'static str {
        match self {
            Opt::Language => tr!("The language of the interface: the system's, or one chosen."),
            Opt::System => tr!("Automatically adapt between light and dark color schemes based on system settings."),
            Opt::Scheme => tr!("Applies a color palette to all UI elements."),
            Opt::Light => tr!("Color theme applied when the system uses bright colors."),
            Opt::Dark => tr!("Color theme applied when the system uses dark colors."),
            Opt::Backdrop => tr!("Shows the color scheme's moving scene behind see-through panels."),
            Opt::Motion => tr!("How smoothly the scene moves. It rests after two minutes without use, and slows down on battery."),
            Opt::Font => tr!("The system-installed font name that is applied to the entire UI."),
            Opt::FontSize => tr!("Determines the scale of the whole UI."),
            Opt::InspectorFont => tr!("The system-installed font used when previewing text contents in the inspector."),
            Opt::InspectorFontSize => tr!("Specifies the font size used to display text contents in the inspector."),
            Opt::Spacing => tr!("Defines the space between items in a list."),
            Opt::Animations => tr!("Applies animations to new popups, view scrolling, text cursor, etc."),
            Opt::RoundCorners => tr!("Applies rounding to the corners of UI elements such as popups, buttons, and selections."),
            Opt::Tooltips => tr!("Show tooltips when hovering over files, folders and interface elements."),
            Opt::InspectorLayout => tr!("Default layout for opening the new inspector."),
            Opt::Overscroll => tr!("Allows scrolling past the last item for extra space."),
            Opt::ReverseScroll => tr!("Reverses the scroll direction in scrollable views."),
            Opt::CharKey => tr!("Determines the action when you press raw character keys without modifiers."),
            Opt::Startup => tr!("Previous session or location to load on startup."),
            Opt::CheckUpdates => tr!("Asks GitHub once when Lumen starts whether there is a newer version."),
            Opt::NewTab => tr!("Location to open in a new tab."),
            Opt::CompactPaths => tr!("Trim paths from the first recognized folder."),
            Opt::Breadcrumbs => tr!("Show previously visited subfolders in the address bar."),
            Opt::Extensions => tr!("Toggle the visibility of file extensions."),
            Opt::SystemFiles => tr!("Toggle the visibility of system files."),
            Opt::Shortcuts => tr!("Choose the keys of Lumen's actions."),
        }
    }

    /// A switch's state; None for a row that opens a list.
    fn switched(self, prefs: &Prefs) -> Option<bool> {
        match self {
            Opt::System => Some(prefs.schemes.follow_system),
            Opt::Backdrop => Some(prefs.appearance.animated_backdrop),
            Opt::Animations => Some(prefs.appearance.animations),
            Opt::RoundCorners => Some(prefs.appearance.round_corners),
            Opt::Tooltips => Some(prefs.appearance.tooltips),
            Opt::Overscroll => Some(prefs.behavior.overscroll),
            Opt::ReverseScroll => Some(prefs.behavior.reverse_scroll),
            Opt::CompactPaths => Some(prefs.behavior.compact_paths),
            Opt::Breadcrumbs => Some(prefs.behavior.path_breadcrumbs),
            Opt::Extensions => Some(prefs.behavior.show_extensions),
            Opt::SystemFiles => Some(prefs.behavior.show_system),
            Opt::CheckUpdates => Some(prefs.behavior.check_updates),
            _ => None,
        }
    }

    fn flip(self, prefs: &mut Prefs) {
        match self {
            Opt::System => prefs.schemes.follow_system = !prefs.schemes.follow_system,
            Opt::Backdrop => prefs.appearance.animated_backdrop = !prefs.appearance.animated_backdrop,
            Opt::Animations => prefs.appearance.animations = !prefs.appearance.animations,
            Opt::RoundCorners => prefs.appearance.round_corners = !prefs.appearance.round_corners,
            Opt::Tooltips => prefs.appearance.tooltips = !prefs.appearance.tooltips,
            Opt::Overscroll => prefs.behavior.overscroll = !prefs.behavior.overscroll,
            Opt::ReverseScroll => prefs.behavior.reverse_scroll = !prefs.behavior.reverse_scroll,
            Opt::CompactPaths => prefs.behavior.compact_paths = !prefs.behavior.compact_paths,
            Opt::Breadcrumbs => prefs.behavior.path_breadcrumbs = !prefs.behavior.path_breadcrumbs,
            Opt::Extensions => prefs.behavior.show_extensions = !prefs.behavior.show_extensions,
            Opt::SystemFiles => prefs.behavior.show_system = !prefs.behavior.show_system,
            Opt::CheckUpdates => prefs.behavior.check_updates = !prefs.behavior.check_updates,
            _ => {}
        }
    }

    /// What a row that opens a list offers: the startup folders are the
    /// current tab's (`here`) and the one already chosen, if another.
    fn choices(self, prefs: &Prefs, here: &Path) -> Vec<Choice> {
        match self {
            Opt::Language => Language::ALL.map(Choice::Language).to_vec(),
            Opt::Scheme | Opt::Light | Opt::Dark => {
                let mut all: Vec<Choice> = Scheme::ALL.into_iter().chain(user_themes::listed()).map(Choice::Scheme).collect();
                if user_themes::folder().is_some() {
                    all.extend([Choice::NewTheme, Choice::ThemesFolder]);
                }
                all
            }
            Opt::CharKey => CharKey::ALL.map(Choice::CharKey).to_vec(),
            Opt::NewTab => NewTab::ALL.map(Choice::NewTab).to_vec(),
            Opt::InspectorLayout => InspectorLayout::ALL.map(Choice::Layout).to_vec(),
            Opt::Motion => BackdropMotion::ALL.map(Choice::Motion).to_vec(),
            Opt::Startup => {
                let mut all = vec![Startup::LastSession, Startup::Home, Startup::Folder(here.to_path_buf())];
                if let Startup::Folder(chosen) = &prefs.behavior.startup
                    && chosen != here
                {
                    all.push(Startup::Folder(chosen.clone()));
                }
                all.into_iter().map(Choice::Startup).collect()
            }
            Opt::System | Opt::Overscroll | Opt::ReverseScroll | Opt::Extensions | Opt::SystemFiles | Opt::Shortcuts => Vec::new(),
            Opt::CompactPaths | Opt::Breadcrumbs | Opt::CheckUpdates => Vec::new(),
            Opt::Font | Opt::InspectorFont | Opt::Backdrop => Vec::new(),
            Opt::FontSize | Opt::InspectorFontSize | Opt::Spacing | Opt::Animations | Opt::RoundCorners | Opt::Tooltips => Vec::new(),
        }
    }

    /// The number a row holds and edits, if it holds one: the Font Size and
    /// Inspector Font Size steppers and the Spacing slider. Each row names its
    /// own range and control, so none can inherit another's.
    fn number(self, prefs: &Prefs) -> Option<Number> {
        let number = match self {
            Opt::FontSize => Number { value: prefs.appearance.font_size, range: FONT_SIZES, control: Control::Stepper },
            Opt::InspectorFontSize => Number { value: prefs.appearance.inspector_font_size, range: INSPECTOR_FONT_SIZES, control: Control::Stepper },
            Opt::Spacing => Number { value: prefs.appearance.spacing, range: SPACINGS, control: Control::Slider },
            _ => return None,
        };
        Some(number)
    }

    /// Puts the number at `value`, kept in its own range: a button at either
    /// end asks for one past it and the number stays where it is.
    fn set_number(self, prefs: &mut Prefs, value: u8) {
        let Some(number) = self.number(prefs) else { return };
        let value = value.clamp(*number.range.start(), *number.range.end());
        match self {
            Opt::FontSize => prefs.appearance.font_size = value,
            Opt::InspectorFontSize => prefs.appearance.inspector_font_size = value,
            Opt::Spacing => prefs.appearance.spacing = value,
            _ => {}
        }
    }

    /// One step up or down, the ends holding.
    fn step(self, prefs: &mut Prefs, up: bool) {
        let Some(number) = self.number(prefs) else { return };
        self.set_number(prefs, if up { number.value.saturating_add(1) } else { number.value.saturating_sub(1) });
    }

    /// The family a font row chooses, if it is one: `None` is egui's own.
    fn family(self, prefs: &Prefs) -> Option<&str> {
        match self {
            Opt::Font => prefs.appearance.fonts.ui.as_deref(),
            Opt::InspectorFont => prefs.appearance.fonts.inspector.as_deref(),
            _ => None,
        }
    }

    /// Whether the row opens the installed families instead of `choices`.
    fn is_font(self) -> bool {
        matches!(self, Opt::Font | Opt::InspectorFont)
    }

    /// The families added to this row's list, in the order they were added.
    fn custom(self, prefs: &Prefs) -> &[String] {
        match self {
            Opt::Font => &prefs.appearance.custom_fonts,
            Opt::InspectorFont => &prefs.appearance.custom_inspector_fonts,
            _ => &[],
        }
    }

    /// The same, to add one or take one off; None for a row without a list.
    fn custom_mut(self, prefs: &mut Prefs) -> Option<&mut Vec<String>> {
        match self {
            Opt::Font => Some(&mut prefs.appearance.custom_fonts),
            Opt::InspectorFont => Some(&mut prefs.appearance.custom_inspector_fonts),
            _ => None,
        }
    }

    /// What a row that opens a list shows on its right: the choice in use.
    fn shown(self, prefs: &Prefs) -> Option<String> {
        if self == Opt::Shortcuts {
            let custom = keymap::with(|keymap| *keymap != Keymap::default());
            return Some(if custom { tr!("Custom") } else { tr!("Default") }.to_owned());
        }
        match self {
            Opt::Font | Opt::InspectorFont => Some(self.family(prefs).unwrap_or_else(|| tr!("Default")).to_owned()),
            _ => self.chosen(prefs).map(|choice| choice.short()),
        }
    }

    /// The value a row that opens a list holds.
    fn chosen(self, prefs: &Prefs) -> Option<Choice> {
        match self {
            Opt::Scheme => Some(Choice::Scheme(prefs.schemes.scheme)),
            Opt::Light => Some(Choice::Scheme(prefs.schemes.light)),
            Opt::Dark => Some(Choice::Scheme(prefs.schemes.dark)),
            Opt::CharKey => Some(Choice::CharKey(prefs.behavior.char_key)),
            Opt::Startup => Some(Choice::Startup(prefs.behavior.startup.clone())),
            Opt::NewTab => Some(Choice::NewTab(prefs.behavior.new_tab)),
            Opt::Language => Some(Choice::Language(prefs.behavior.language)),
            Opt::InspectorLayout => Some(Choice::Layout(prefs.appearance.inspector_layout)),
            Opt::Motion => Some(Choice::Motion(prefs.appearance.backdrop_motion)),
            Opt::System | Opt::Overscroll | Opt::ReverseScroll | Opt::Extensions | Opt::SystemFiles | Opt::Shortcuts => None,
            Opt::CompactPaths | Opt::Breadcrumbs | Opt::CheckUpdates => None,
            Opt::Font | Opt::InspectorFont | Opt::Backdrop => None,
            Opt::FontSize | Opt::InspectorFontSize | Opt::Spacing | Opt::Animations | Opt::RoundCorners | Opt::Tooltips => None,
        }
    }

    fn choose(self, prefs: &mut Prefs, choice: Choice) {
        match (self, choice) {
            (Opt::Scheme, Choice::Scheme(s)) => prefs.schemes.scheme = s,
            (Opt::Light, Choice::Scheme(s)) => prefs.schemes.light = s,
            (Opt::Dark, Choice::Scheme(s)) => prefs.schemes.dark = s,
            (Opt::CharKey, Choice::CharKey(c)) => prefs.behavior.char_key = c,
            (Opt::Startup, Choice::Startup(s)) => prefs.behavior.startup = s,
            (Opt::NewTab, Choice::NewTab(n)) => prefs.behavior.new_tab = n,
            (Opt::Language, Choice::Language(l)) => prefs.behavior.language = l,
            (Opt::InspectorLayout, Choice::Layout(layout)) => prefs.appearance.inspector_layout = layout,
            (Opt::Motion, Choice::Motion(motion)) => prefs.appearance.backdrop_motion = motion,
            _ => {}
        }
    }

    fn is_default(self, prefs: &Prefs) -> bool {
        let mut restored = prefs.clone();
        self.restore(&mut restored);
        restored == *prefs
    }

    /// Puts this option's default back, leaving the others.
    fn restore(self, prefs: &mut Prefs) {
        let default = Prefs::default();
        let (schemes, appearance, behavior) = (&mut prefs.schemes, &mut prefs.appearance, &mut prefs.behavior);
        match self {
            Opt::System => schemes.follow_system = default.schemes.follow_system,
            Opt::Scheme => schemes.scheme = default.schemes.scheme,
            Opt::Light => schemes.light = default.schemes.light,
            Opt::Dark => schemes.dark = default.schemes.dark,
            Opt::Backdrop => appearance.animated_backdrop = default.appearance.animated_backdrop,
            Opt::Motion => appearance.backdrop_motion = default.appearance.backdrop_motion,
            Opt::Font => appearance.fonts.ui = default.appearance.fonts.ui.clone(),
            Opt::FontSize => appearance.font_size = default.appearance.font_size,
            Opt::InspectorFont => appearance.fonts.inspector = default.appearance.fonts.inspector.clone(),
            Opt::InspectorFontSize => appearance.inspector_font_size = default.appearance.inspector_font_size,
            Opt::Spacing => appearance.spacing = default.appearance.spacing,
            Opt::Animations => appearance.animations = default.appearance.animations,
            Opt::RoundCorners => appearance.round_corners = default.appearance.round_corners,
            Opt::Tooltips => appearance.tooltips = default.appearance.tooltips,
            Opt::InspectorLayout => appearance.inspector_layout = default.appearance.inspector_layout,
            Opt::Overscroll => behavior.overscroll = default.behavior.overscroll,
            Opt::ReverseScroll => behavior.reverse_scroll = default.behavior.reverse_scroll,
            Opt::CharKey => behavior.char_key = default.behavior.char_key,
            Opt::Startup => behavior.startup = default.behavior.startup,
            Opt::NewTab => behavior.new_tab = default.behavior.new_tab,
            Opt::Language => behavior.language = default.behavior.language,
            Opt::CompactPaths => behavior.compact_paths = default.behavior.compact_paths,
            Opt::Breadcrumbs => behavior.path_breadcrumbs = default.behavior.path_breadcrumbs,
            Opt::Extensions => behavior.show_extensions = default.behavior.show_extensions,
            Opt::SystemFiles => behavior.show_system = default.behavior.show_system,
            Opt::CheckUpdates => behavior.check_updates = default.behavior.check_updates,
            // Its page restores them, in their own file.
            Opt::Shortcuts => {}
        }
    }
}

/// A value in the list a row opens.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Choice {
    Scheme(Scheme),
    CharKey(CharKey),
    Startup(Startup),
    NewTab(NewTab),
    Language(Language),
    Layout(InspectorLayout),
    Motion(BackdropMotion),
    /// The two lines after the schemes: actions, never the one in use.
    NewTheme,
    ThemesFolder,
}

impl Choice {
    /// Its line in the list.
    fn name(&self) -> String {
        match self {
            Choice::Scheme(s) => s.name().to_owned(),
            Choice::CharKey(c) => c.name().to_owned(),
            Choice::NewTab(n) => n.name().to_owned(),
            Choice::Language(l) => l.name().to_owned(),
            Choice::Layout(layout) => layout.name().to_owned(),
            Choice::Motion(motion) => motion.line().to_owned(),
            Choice::Startup(Startup::LastSession) => tr!("Last Session").to_owned(),
            Choice::Startup(Startup::Home) => tr!("Home").to_owned(),
            Choice::Startup(Startup::Folder(path)) => tr!("Folder: {0}", path.display()),
            Choice::NewTheme => tr!("Create a theme…").to_owned(),
            Choice::ThemesFolder => tr!("Open themes folder").to_owned(),
        }
    }

    /// Its short form on the row: a folder by its own name.
    fn short(&self) -> String {
        match self {
            Choice::Startup(Startup::Folder(path)) => folder_name(path),
            Choice::Motion(motion) => motion.name().to_owned(),
            other => other.name(),
        }
    }
}

fn folder_name(path: &Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned())
}

/// A folder Options asks the app to open (the themes', the shortcuts file's),
/// with the file in it to select, if any.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderRequest {
    pub folder: PathBuf,
    pub file: Option<PathBuf>,
}

/// The rows the window shows: the options that apply now (the ones of
/// `windows`, the platform, and of the system's theme) whose name or an
/// alias holds every word of `search`, in any case.
fn listed(prefs: &Prefs, search: &str, windows: bool) -> Vec<Opt> {
    let schemes: &[Opt] = if prefs.schemes.follow_system { &[Opt::System, Opt::Light, Opt::Dark] } else { &[Opt::System, Opt::Scheme] };
    let in_use = prefs.schemes;
    let scene = [egui::Theme::Light, egui::Theme::Dark].into_iter().any(|theme| in_use.for_theme(theme).scene().is_some());
    let words: Vec<String> = search.split_whitespace().map(str::to_lowercase).collect();
    [Opt::Language]
        .iter()
        .chain(schemes)
        .chain(scene.then_some(&Opt::Backdrop))
        .chain((scene && prefs.appearance.animated_backdrop).then_some(&Opt::Motion))
        .chain(APPEARANCE.iter())
        .chain(BEHAVIOR.iter())
        .copied()
        .filter(|opt| *opt != Opt::SystemFiles || windows)
        .filter(|opt| *opt != Opt::CheckUpdates || !windows)
        .filter(|opt| words.iter().all(|w| opt.label().to_lowercase().contains(w) || opt.aliases().iter().any(|a| a.contains(w))))
        .collect()
}

/// Keys the window reads itself, before its search field sees them.
struct Keys {
    up: bool,
    down: bool,
    enter: bool,
    escape: bool,
    /// Ctrl+R: the picked row (or the listed option) back to its default.
    reset: bool,
}

impl Keys {
    fn read(ctx: &egui::Context) -> Self {
        use egui::{Key, Modifiers};
        ctx.input_mut(|i| Self {
            up: i.consume_key(Modifiers::NONE, Key::ArrowUp),
            down: i.consume_key(Modifiers::NONE, Key::ArrowDown),
            enter: i.consume_key(Modifiers::NONE, Key::Enter),
            escape: i.consume_key(Modifiers::NONE, Key::Escape),
            reset: i.consume_key(Modifiers::COMMAND, Key::R),
        })
    }
}

/// What a click in the window asked for.
enum Ask {
    /// The row or choice at this index.
    Use(usize),
    /// The reset icon of a row.
    Reset(Opt),
    /// A number row's new value: a step from its button, or where its slider
    /// was let go.
    Number(Opt, u8),
    /// The "×" of an added family: takes it off the row's list.
    RemoveFamily(String),
    /// The back button of the list.
    Back,
}

pub(super) const WIDTH: f32 = 520.0;
/// Room kept on a row's right for its control.
const CONTROL: f32 = 170.0;
pub(super) const RESET: &str = "↺";
const BACK: &str = "‹";
/// The "×" of an added family in a font list.
pub(super) const REMOVE: &str = "×";
/// The Font Size stepper's buttons, either side of the number.
const LESS: &str = "−";
pub(super) const MORE: &str = "+";
/// Marks the scheme in use in the list (the fonts have no check mark).
const CURRENT: &str = "•";
/// The window's height besides its rows: search box, separators, footer and margins.
pub(super) const CHROME: f32 = 140.0;
/// The footer's hints, between " · ".
fn footer_text() -> &'static str {
    tr!("Up Down to navigate · Enter to use · Ctrl+R to reset · Escape to dismiss")
}

fn footer(style: &egui::Style) -> egui::text::LayoutJob {
    hints(style, footer_text())
}

/// A footer: faint hints, the separators between them in plain text
/// color (a faint middle dot is barely visible).
pub(super) fn hints(style: &egui::Style, text: &str) -> egui::text::LayoutJob {
    let font = egui::TextStyle::Body.resolve(style);
    let format = |color| egui::TextFormat::simple(font.clone(), color);
    let mut job = egui::text::LayoutJob::default();
    for (index, hint) in text.split(" · ").enumerate() {
        if index > 0 {
            job.append(" · ", 0.0, format(style.visuals.text_color()));
        }
        job.append(hint, 0.0, format(style.visuals.weak_text_color()));
    }
    job
}

fn field_id() -> egui::Id {
    egui::Id::new("lumen_options_field")
}

#[derive(Default)]
pub struct Options {
    open: bool,
    search: String,
    /// The option whose choices the window lists, instead of the rows.
    list: Option<Opt>,
    /// The row (or choice of the list) Up/Down picked: Enter uses it.
    picked: usize,
    /// Whether the platform is Windows, where the Show System Files row shows.
    windows: bool,
    /// What a font list filters its families by; it starts empty each time.
    list_search: String,
    /// Whether the font list shows every family the short list does not, to add
    /// one, instead of the short list.
    all_fonts: bool,
    /// The installed families, scanned once and kept for the session.
    catalogue: Catalogue,
    /// Why the last theme action failed, shown in the scheme list.
    theme_error: Option<String>,
    /// The folder to open, until the app takes it.
    folder_request: Option<FolderRequest>,
    /// The Keyboard Shortcuts page, while `list` is its row.
    shortcuts: shortcuts_page::Page,
}

impl Options {
    pub fn open(&mut self) {
        // The families are scanned once a session: opening again keeps them.
        let catalogue = std::mem::take(&mut self.catalogue);
        *self = Self { open: true, catalogue, ..Self::default() };
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Whether a shortcut is being recorded: every key is the recording's.
    pub fn recording(&self) -> bool {
        self.open && self.shortcuts.recording()
    }

    pub fn stop_recording(&mut self) {
        self.shortcuts.stop_recording();
    }

    /// The folder a line of a scheme list or of the shortcuts page asked for, once.
    pub fn take_folder_request(&mut self) -> Option<FolderRequest> {
        self.folder_request.take()
    }

    /// "Create a theme…": writes a file that starts from the colors of the
    /// row's scheme, chooses it in that row and closes to show the file.
    fn new_theme(&mut self, prefs: &mut Prefs, row: Opt, system: egui::Theme) {
        let Some(Choice::Scheme(current)) = row.chosen(prefs) else { return };
        let theme = match row {
            Opt::Light => egui::Theme::Light,
            Opt::Dark => egui::Theme::Dark,
            _ => system,
        };
        match user_themes::create(&current.visuals(theme)) {
            Ok((scheme, file)) => {
                row.choose(prefs, Choice::Scheme(scheme));
                self.close();
                self.folder_request = user_themes::folder().map(|folder| FolderRequest { folder, file: Some(file) });
            }
            Err(error) => self.theme_error = Some(error),
        }
    }

    /// "Open themes folder": makes it if needed and closes to show it.
    fn themes_folder(&mut self) {
        match user_themes::make_folder() {
            Ok(folder) => {
                self.close();
                self.folder_request = Some(FolderRequest { folder, file: None });
            }
            Err(error) => self.theme_error = Some(error),
        }
    }

    fn close(&mut self) {
        // Closing only hides the window: the families stay for the session,
        // and a folder asked for stays until the app takes it.
        let catalogue = std::mem::take(&mut self.catalogue);
        let folder_request = self.folder_request.take();
        *self = Self { catalogue, folder_request, ..Self::default() };
    }

    /// Enter or a click on the row (or choice) `index`, the system using
    /// the `system` theme.
    fn use_row(&mut self, prefs: &mut Prefs, here: &Path, index: usize, system: egui::Theme) {
        if let Some(opt) = self.list {
            if opt.is_font() {
                self.choose_font(prefs, opt, index);
            } else if let Some(choice) = opt.choices(prefs, here).into_iter().nth(index) {
                self.theme_error = None;
                match choice {
                    Choice::NewTheme => self.new_theme(prefs, opt, system),
                    Choice::ThemesFolder => self.themes_folder(),
                    choice => opt.choose(prefs, choice),
                }
            }
            return;
        }
        let Some(&opt) = listed(prefs, &self.search, self.windows).get(index) else { return };
        if opt.switched(prefs).is_some() {
            opt.flip(prefs);
        } else if opt == Opt::Shortcuts {
            self.list = Some(opt);
            self.shortcuts = Default::default();
        } else if opt.is_font() {
            // The list shows the families as soon as the scan lands: start it.
            self.list = Some(opt);
            self.all_fonts = false;
            self.list_search.clear();
            self.catalogue.start();
            self.picked = self.family_index(prefs, opt);
        } else if !opt.choices(prefs, here).is_empty() {
            // A number row has nothing to open: Enter leaves it alone.
            self.list = Some(opt);
            let chosen = opt.chosen(prefs);
            self.picked = opt.choices(prefs, here).iter().position(|c| Some(c) == chosen.as_ref()).unwrap_or(0);
        }
    }

    /// The short list of a font row: "Default", the families Lumen offers for
    /// it, the added ones, the family in use and the line that shows every
    /// other family.
    fn short_rows<'a>(&'a self, prefs: &'a Prefs, opt: Opt) -> Vec<FontRow<'a>> {
        font_rows(opt, prefs, self.catalogue.families().unwrap_or(&[]), false, "")
    }

    /// The lines the open font list shows, in order: the short list, or every
    /// installed family it does not name, narrowed by the all-fonts view's own
    /// search.
    fn open_rows<'a>(&'a self, prefs: &'a Prefs, opt: Opt) -> Vec<FontRow<'a>> {
        let search = if self.all_fonts { self.list_search.as_str() } else { "" };
        font_rows(opt, prefs, self.catalogue.families().unwrap_or(&[]), self.all_fonts, search)
    }

    /// What the `index`th line of the open font list is.
    fn font_pick(&self, prefs: &Prefs, opt: Opt, index: usize) -> Option<FontPick> {
        self.open_rows(prefs, opt).get(index).map(|row| match row {
            FontRow::Default => FontPick::Default,
            FontRow::Family { name, .. } => FontPick::Family((*name).to_owned()),
            FontRow::All => FontPick::All,
        })
    }

    /// Where the family a font row uses sits in its short list: "Default" is 0.
    fn family_index(&self, prefs: &Prefs, opt: Opt) -> usize {
        let Some(family) = opt.family(prefs) else { return 0 };
        self.short_rows(prefs, opt).iter().position(|row| row.is_family(family)).unwrap_or(0)
    }

    /// Uses the `index`th line of the open font list: sets that family, opens
    /// the all-fonts view, or adds a family from it and applies it.
    fn choose_font(&mut self, prefs: &mut Prefs, opt: Opt, index: usize) {
        let adding = self.all_fonts;
        match self.font_pick(prefs, opt, index) {
            Some(FontPick::All) => self.show_all_fonts(),
            Some(FontPick::Default) => self.set_family(prefs, opt, None),
            Some(FontPick::Family(family)) if adding => self.add_family(prefs, opt, &family),
            Some(FontPick::Family(family)) => self.set_family(prefs, opt, Some(family)),
            None => {}
        }
    }

    /// Sets the family of a font row (`None` is egui's own font).
    fn set_family(&mut self, prefs: &mut Prefs, opt: Opt, family: Option<String>) {
        match opt {
            Opt::Font => prefs.appearance.fonts.ui = family,
            Opt::InspectorFont => prefs.appearance.fonts.inspector = family,
            _ => {}
        }
    }

    /// Shows every installed family the short list does not, to add one.
    fn show_all_fonts(&mut self) {
        self.all_fonts = true;
        self.list_search.clear();
        self.picked = 0;
    }

    /// Leaves the all-fonts view for the short list, picked on the family in
    /// use.
    fn short_list(&mut self, prefs: &Prefs) {
        self.all_fonts = false;
        self.list_search.clear();
        if let Some(opt) = self.list.filter(|opt| opt.is_font()) {
            self.picked = self.family_index(prefs, opt);
        }
    }

    /// Adds `family` to the row's own list, applies it at once and goes back
    /// to the short list picked on it.
    fn add_family(&mut self, prefs: &mut Prefs, opt: Opt, family: &str) {
        if let Some(added) = opt.custom_mut(prefs)
            && !added.iter().any(|name| name.eq_ignore_ascii_case(family))
        {
            added.push(family.to_owned());
        }
        self.set_family(prefs, opt, Some(family.to_owned()));
        self.all_fonts = false;
        self.list_search.clear();
        self.picked = self.family_index(prefs, opt);
    }

    /// Takes `family` off the row's own list; the row goes back to Default when
    /// that was the family in use.
    fn remove_family(&mut self, prefs: &mut Prefs, opt: Opt, family: &str) {
        let in_use = opt.family(prefs).is_some_and(|current| current.eq_ignore_ascii_case(family));
        if let Some(added) = opt.custom_mut(prefs) {
            added.retain(|name| !name.eq_ignore_ascii_case(family));
        }
        if in_use {
            self.set_family(prefs, opt, None);
        }
    }

    /// How many rows (or choices of the list) Up/Down go through.
    fn count(&self, prefs: &Prefs, here: &Path) -> usize {
        match self.list {
            // The lines of the font list, the short one or every other family.
            Some(opt) if opt.is_font() => self.open_rows(prefs, opt).len(),
            Some(opt) => opt.choices(prefs, here).len(),
            None => listed(prefs, &self.search, self.windows).len(),
        }
    }

    /// Keeps the pick on a row that is there.
    fn clamp_picked(&mut self, prefs: &Prefs, here: &Path) {
        self.picked = self.picked.min(self.count(prefs, here).saturating_sub(1));
    }

    /// Leaves the list for the rows, with the row it came from picked.
    fn back(&mut self, prefs: &Prefs) {
        self.all_fonts = false;
        self.list_search.clear();
        self.theme_error = None;
        if let Some(opt) = self.list.take() {
            self.picked = listed(prefs, &self.search, self.windows).iter().position(|&o| o == opt).unwrap_or(0);
        }
    }

    /// Draws the window while open; a change to `schemes`, to `appearance` or
    /// to the language is applied at once, one to the rest of `behavior` acts
    /// from the next frame. `here` is the current tab's folder, which Load On
    /// Startup offers; `windows` is the platform, where the Show System Files
    /// row shows.
    pub fn show(&mut self, ctx: &egui::Context, schemes: &mut Schemes, appearance: &mut Appearance, behavior: &mut Behavior, here: &Path, windows: bool) {
        if !self.open {
            return;
        }
        self.windows = windows;
        let mut prefs = Prefs { schemes: *schemes, appearance: appearance.clone(), behavior: behavior.clone() };
        self.frame(ctx, &mut prefs, here);
        // The scheme sets the corners and the cursor blink again: it goes first.
        if prefs.schemes != *schemes || prefs.appearance != *appearance {
            *schemes = prefs.schemes;
            *appearance = prefs.appearance;
            schemes.apply(ctx);
            appearance.apply(ctx);
        }
        if prefs.behavior.language != behavior.language {
            prefs.behavior.language.apply();
        }
        *behavior = prefs.behavior;
    }

    fn shortcuts_frame(&mut self, ctx: &egui::Context, prefs: &Prefs) {
        match self.shortcuts.show(ctx) {
            shortcuts_page::Leave::Stay => {}
            shortcuts_page::Leave::Back => self.back(prefs),
            shortcuts_page::Leave::Close => self.close(),
            shortcuts_page::Leave::Show(request) => {
                self.close();
                self.folder_request = Some(request);
            }
        }
    }

    fn frame(&mut self, ctx: &egui::Context, prefs: &mut Prefs, here: &Path) {
        // The page reads its own keys.
        if self.list == Some(Opt::Shortcuts) {
            return self.shortcuts_frame(ctx, prefs);
        }
        let keys = Keys::read(ctx);
        // The families land on their own thread: take them as soon as they do.
        let landed = self.catalogue.poll();
        if self.catalogue.loading() {
            ctx.request_repaint();
        }
        if landed && let Some(opt) = self.list.filter(|opt| opt.is_font()) {
            // The list opened before the scan did: pick the family in use.
            self.picked = if self.all_fonts { 0 } else { self.family_index(prefs, opt) };
        }
        if keys.escape {
            if self.all_fonts {
                // The all-fonts view goes back to the short list, not to the rows.
                self.short_list(prefs);
            } else if self.list.is_some() {
                self.back(prefs);
            } else {
                self.close();
                return;
            }
        } else {
            if keys.up || keys.down {
                // egui moves the focus with the arrows at the end of the frame:
                // cancel that move, or the window would lose the keyboard.
                ctx.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
            }
            self.clamp_picked(prefs, here);
            let count = self.count(prefs, here);
            if count > 0 && keys.down {
                self.picked = (self.picked + 1) % count;
            }
            if count > 0 && keys.up {
                self.picked = (self.picked + count - 1) % count;
            }
            if keys.enter {
                self.use_row(prefs, here, self.picked, ctx.theme());
                // A theme action closed the window: draw no more of it.
                if !self.open {
                    return;
                }
                if self.list == Some(Opt::Shortcuts) {
                    return self.shortcuts_frame(ctx, prefs);
                }
            }
            if keys.reset {
                let opt = self.list.or_else(|| listed(prefs, &self.search, self.windows).get(self.picked).copied());
                if let Some(opt) = opt {
                    opt.restore(prefs);
                }
            }
        }
        // Enter may have opened or left the list: pick within what shows now.
        self.clamp_picked(prefs, here);
        // A number row takes the left and right arrows from the search field,
        // whose caret keeps them while any other row is picked or the search
        // holds text: only with an empty search do they step it.
        if self.list.is_none() && self.search.is_empty() {
            let opt = listed(prefs, &self.search, self.windows).get(self.picked).copied();
            if let Some(opt) = opt.filter(|opt| opt.number(prefs).is_some()) {
                let (left, right) = ctx
                    .input_mut(|i| (i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowLeft), i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowRight)));
                if left || right {
                    // As above: the arrows must not move the focus at the end of the frame.
                    ctx.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
                    opt.step(prefs, right);
                }
            }
        }
        let rows = listed(prefs, &self.search, self.windows);

        let frame = egui::Frame::popup(&ctx.global_style());
        let width = WIDTH.min(ctx.content_rect().width() - frame.total_margin().sum().x).max(0.0);
        let (picked, list) = (self.picked, self.list);
        // The families the scan found and whether it still runs: the font list
        // builds its lines from them, borrowed, both to draw and to choose.
        let families = self.catalogue.families().unwrap_or(&[]);
        let loading = self.catalogue.loading();
        let all = self.all_fonts;
        // The arrows bring the row they pick into view; the wheel is left alone.
        let follow = keys.up || keys.down;
        let theme_error = self.theme_error.as_deref();
        let search = &mut self.search;
        let list_search = &mut self.list_search;
        let mut ask = None;
        let mut typed = false;
        let shown: &Prefs = prefs;
        let modal = egui::Modal::new(egui::Id::new("lumen_options")).frame(frame).show(ctx, |ui| {
            ui.set_width(width);
            ui.style_mut().interaction.selectable_labels = false;
            match list {
                Some(opt) if opt.is_font() => {
                    // The search of the rows gives way to the list's own.
                    ctx.memory_mut(|m| m.surrender_focus(field_id()));
                    let (asked, filter_typed) = font_list(ui, opt, shown, FontList { families, loading, search: list_search, picked, follow, all });
                    ask = asked;
                    typed |= filter_typed;
                }
                Some(opt) => {
                    ctx.memory_mut(|m| m.surrender_focus(field_id()));
                    ask = list_of(ui, opt, shown, here, OpenList { picked, follow, error: theme_error });
                }
                None => {
                    ui.horizontal(|ui| {
                        crate::ui::icons::magnifier(ui);
                        let field = egui::TextEdit::singleline(search)
                            .id(field_id())
                            .hint_text(tr!("Select an option…"))
                            .desired_width(f32::INFINITY)
                            .frame(egui::Frame::NONE)
                            .show(ui);
                        // The search keeps the keyboard while the rows show.
                        if !field.response.has_focus() {
                            field.response.request_focus();
                        }
                        typed = field.response.changed();
                    });
                    ui.separator();
                    // Rows past a short window scroll; the footer stays in view.
                    let room = (ctx.content_rect().height() - CHROME).max(0.0);
                    egui::ScrollArea::vertical().max_height(room).min_scrolled_height(room).show(ui, |ui| {
                        for (index, &opt) in rows.iter().enumerate() {
                            let (asked, row) = option_row(ui, opt, shown, index, picked == index);
                            if follow && picked == index {
                                row.scroll_to_me(None);
                            }
                            if let Some(asked) = asked {
                                ask = Some(asked);
                            }
                        }
                    });
                }
            }
            ui.separator();
            ui.label(footer(ui.style()));
        });
        if typed {
            self.picked = 0;
        }
        match ask {
            Some(Ask::Use(index)) => {
                self.picked = index;
                self.use_row(prefs, here, index, ctx.theme());
                // The line that says why an action failed shows next frame.
                ctx.request_repaint();
            }
            Some(Ask::Reset(opt)) => opt.restore(prefs),
            Some(Ask::Number(opt, value)) => opt.set_number(prefs, value),
            Some(Ask::RemoveFamily(family)) => {
                if let Some(opt) = self.list.filter(|opt| opt.is_font()) {
                    self.remove_family(prefs, opt, &family);
                }
            }
            Some(Ask::Back) => {
                // The back button of the all-fonts view leaves that view only.
                if self.all_fonts {
                    self.short_list(prefs);
                } else {
                    self.back(prefs);
                }
            }
            None => {}
        }
        if modal.should_close() {
            self.close();
        }
    }
}

/// A square symbol that is a button: `hint` names it on hover.
pub(super) fn symbol_button(ui: &mut egui::Ui, id: egui::Id, symbol: &str, hint: &str) -> egui::Response {
    let galley = egui::WidgetText::from(symbol).into_galley(ui, None, f32::INFINITY, egui::TextStyle::Button);
    let side = ui.spacing().interact_size.y;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(side, side), egui::Sense::hover());
    let response = ui.interact(rect, id, egui::Sense::click());
    let color = if response.hovered() { ui.visuals().strong_text_color() } else { ui.visuals().text_color() };
    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, color);
    response.on_hover_text(hint)
}

/// The switch's track: a pill twice as long as it is high, nearly.
pub const SWITCH: egui::Vec2 = egui::vec2(34.0, 18.0);
/// The gap between the knob and the track's edge.
const KNOB_GAP: f32 = 2.5;

/// A switch, on or off: the knob rests at the right end when on.
fn switch(ui: &mut egui::Ui, on: bool) {
    let (rect, _) = ui.allocate_exact_size(SWITCH, egui::Sense::hover());
    paint_switch(ui.painter(), rect, if on { 1.0 } else { 0.0 }, ui.visuals());
}

/// A switch in `rect`, `t` of the way from off (0) to on (1): Lumen Setup's
/// switches slide, these snap.
pub fn paint_switch(painter: &egui::Painter, rect: egui::Rect, t: f32, visuals: &egui::Visuals) {
    let fill = if t >= 0.5 { visuals.selection.bg_fill } else { visuals.widgets.inactive.bg_fill };
    let end = rect.height() / 2.0;
    painter.rect_filled(rect, end, fill);
    let knob = egui::lerp((rect.left() + end)..=(rect.right() - end), t);
    painter.circle_filled(egui::pos2(knob, rect.center().y), end - KNOB_GAP, visuals.strong_text_color());
}

/// A row of the window: the name over what it does, the control on the right
/// and, while the option is not at its default, the reset icon after it.
/// Returns what a click asked for and the row itself.
fn option_row(ui: &mut egui::Ui, opt: Opt, prefs: &Prefs, index: usize, picked: bool) -> (Option<Ask>, egui::Response) {
    let mut ask = None;
    let line = egui::UiBuilder::new().id(egui::Id::new(("lumen_options_row", opt.label()))).sense(egui::Sense::click());
    let row = ui.scope_builder(line, |ui| {
        ui.set_min_width(ui.available_width());
        let fill = light_if_picked(ui, picked);
        egui::Frame::new().fill(fill).corner_radius(crate::ui::theme::corners(ui.visuals(), 4)).inner_margin(egui::Margin::symmetric(8, 6)).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            let width = ui.available_width();
            let text = (width - CONTROL).max(0.0);
            let left = ui.allocate_ui_with_layout(egui::vec2(text, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                ui.set_width(text);
                ui.label(egui::RichText::new(opt.label()).strong());
                // The faint colour vanishes on the accent: the picked row's
                // words all take the strong one.
                if picked { ui.label(opt.about()) } else { ui.weak(opt.about()) };
            });
            let at = left.response.rect;
            let right = egui::Rect::from_min_max(egui::pos2(at.right(), at.top()), egui::pos2(at.left() + width, at.bottom()));
            let controls = egui::UiBuilder::new().max_rect(right).layout(egui::Layout::right_to_left(egui::Align::Center));
            ui.scope_builder(controls, |ui| {
                // The reset slot is always taken, so the controls line up.
                if opt.is_default(prefs) {
                    ui.allocate_space(egui::vec2(ui.spacing().interact_size.y, ui.spacing().interact_size.y));
                } else if symbol_button(ui, egui::Id::new(("lumen_options_reset", opt.label())), RESET, tr!("Restore default setting.")).clicked() {
                    ask = Some(Ask::Reset(opt));
                }
                match opt.switched(prefs) {
                    Some(on) => switch(ui, on),
                    None => match opt.number(prefs) {
                        Some(number) => number_control(ui, opt, number, &mut ask),
                        None => {
                            ui.label(format!("{} ›", opt.shown(prefs).unwrap_or_default()));
                        }
                    },
                }
            });
        });
    });
    if ask.is_none() && row.response.clicked() {
        ask = Some(Ask::Use(index));
    }
    (ask, row.response)
}

/// The control of a number row: the "− n +" stepper or the slider, as the
/// row's own [`Number`] says. Both report the value asked for, kept in the
/// row's range.
fn number_control(ui: &mut egui::Ui, opt: Opt, number: Number, ask: &mut Option<Ask>) {
    if number.control == Control::Slider {
        let mut value = number.value;
        if ui.add(egui::Slider::new(&mut value, number.range.clone())).changed() {
            *ask = Some(Ask::Number(opt, value));
        }
        return;
    }
    // Right to left, so they read "− n +": the plus first, then the number,
    // then the minus.
    if symbol_button(ui, egui::Id::new(("lumen_options_more", opt.label())), MORE, tr!("Larger")).clicked() {
        *ask = Some(Ask::Number(opt, number.value.saturating_add(1)));
    }
    ui.label(number.value.to_string());
    if symbol_button(ui, egui::Id::new(("lumen_options_less", opt.label())), LESS, tr!("Smaller")).clicked() {
        *ask = Some(Ask::Number(opt, number.value.saturating_sub(1)));
    }
}

/// Lights a picked row like a picked file, with the see-through accent, and
/// writes its words in the strong text colour, which reads on it in every
/// scheme (the solid accent with the ordinary or faint text did not).
/// Returns the row's fill.
pub(super) fn light_if_picked(ui: &mut egui::Ui, picked: bool) -> egui::Color32 {
    if !picked {
        return egui::Color32::TRANSPARENT;
    }
    let visuals = ui.visuals_mut();
    visuals.override_text_color = Some(visuals.strong_text_color());
    crate::ui::theme::row_picked(visuals)
}

/// The top of a list: the back button and the option's name.
fn list_header(ui: &mut egui::Ui, opt: Opt) -> Option<Ask> {
    header(ui, opt.label()).then_some(Ask::Back)
}

/// The back button and a title over a line; whether the button was clicked.
pub(super) fn header(ui: &mut egui::Ui, title: &str) -> bool {
    let mut back = false;
    ui.horizontal(|ui| {
        back = symbol_button(ui, egui::Id::new("lumen_options_back"), BACK, tr!("Back (Escape)")).clicked();
        ui.label(egui::RichText::new(title).strong());
    });
    ui.separator();
    back
}

/// One line of a list: its name, lit while picked and marked (•) while it is
/// the one in use. Returns what a click asked for and the line itself.
fn choice_row(ui: &mut egui::Ui, name: &str, marked: bool, picked: bool, index: usize) -> (Option<Ask>, egui::Response) {
    let line = egui::UiBuilder::new().id(egui::Id::new(("lumen_options_choice", index))).sense(egui::Sense::click());
    let row = ui.scope_builder(line, |ui| {
        ui.set_min_width(ui.available_width());
        let fill = light_if_picked(ui, picked);
        egui::Frame::new().fill(fill).corner_radius(crate::ui::theme::corners(ui.visuals(), 4)).inner_margin(egui::Margin::symmetric(8, 4)).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(name);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if marked {
                        ui.label(CURRENT);
                    }
                });
            });
        });
    });
    (row.response.clicked().then_some(Ask::Use(index)), row.response)
}

/// What a list of choices draws besides them: the line picked, whether the
/// arrows picked it (to bring it into view) and why a theme action failed.
struct OpenList<'a> {
    picked: usize,
    follow: bool,
    error: Option<&'a str>,
}

/// The choices for `opt`, under a back button and its name; a color scheme's
/// list ends with what is wrong with the user's themes.
fn list_of(ui: &mut egui::Ui, opt: Opt, prefs: &Prefs, here: &Path, list: OpenList<'_>) -> Option<Ask> {
    let mut ask = list_header(ui, opt);
    // Over the lines, so it shows wherever they are scrolled to.
    let top = ui.cursor().top();
    if let Some(error) = list.error {
        ui.colored_label(ui.visuals().error_fg_color, error);
    }
    let current = opt.chosen(prefs);
    let room = (ui.ctx().content_rect().height() - CHROME - (ui.cursor().top() - top)).max(0.0);
    let scroll = egui::ScrollArea::vertical().id_salt(("lumen_options_choices", opt.label())).max_height(room).min_scrolled_height(room);
    scroll.show(ui, |ui| {
        for (index, choice) in opt.choices(prefs, here).into_iter().enumerate() {
            let name = choice.name();
            let (clicked, line) = choice_row(ui, &name, current.as_ref() == Some(&choice), list.picked == index, index);
            if list.follow && list.picked == index {
                line.scroll_to_me(None);
            }
            if clicked.is_some() {
                ask = clicked;
            }
        }
        if let Some(Choice::Scheme(chosen)) = current {
            let gone = user_themes::is_missing(chosen).then(|| tr!("{0}: no file in the themes folder can be used for it, so Lumen's colors show", chosen.name()));
            for line in user_themes::notes().into_iter().chain(gone) {
                ui.colored_label(ui.visuals().warn_fg_color, line);
            }
        }
    });
    ask
}

/// One line of a font list.
#[derive(Debug, Clone, PartialEq, Eq)]
enum FontRow<'a> {
    /// egui's own font: the line that puts the row back to Default.
    Default,
    /// A family, `custom` when the user added it (it can be taken off the
    /// list).
    Family { name: &'a str, custom: bool },
    /// The last line of the short list: shows every other installed family.
    All,
}

impl FontRow<'_> {
    /// Whether this line is `family`'s, in any case.
    fn is_family(&self, family: &str) -> bool {
        matches!(self, Self::Family { name, .. } if name.eq_ignore_ascii_case(family))
    }
}

/// What using a line of a font list does.
#[derive(Debug, Clone, PartialEq, Eq)]
enum FontPick {
    /// egui's own font.
    Default,
    /// A family: set in the short list, added to it from the all-fonts view.
    Family(String),
    /// The line that shows every other installed family.
    All,
}

/// The installed family named `wanted`, matched in any case: the name that is
/// kept is the installed one.
fn installed_named<'a>(families: &'a [String], wanted: &str) -> Option<&'a str> {
    families.iter().find(|name| name.eq_ignore_ascii_case(wanted)).map(String::as_str)
}

/// Adds `name` after the ones there unless it already is, in any case.
fn push_unique<'a>(names: &mut Vec<&'a str>, name: &'a str) -> bool {
    if names.iter().any(|kept| kept.eq_ignore_ascii_case(name)) {
        return false;
    }
    names.push(name);
    true
}

/// The lines a font list shows, in order. The short list is "Default", then
/// the curated families of `opt` that are installed (in their priority order,
/// at most [`crate::fonts::CURATED_LIMIT`]), then the families the user added,
/// then the family in use, whatever it is, and last the line that shows all the
/// others. The all-fonts view is every installed family the short list does not
/// name, narrowed by `search` (a substring, in any case). Drawing and choosing
/// both read the lines from here, so an index means the same line in both.
fn font_rows<'a>(opt: Opt, prefs: &'a Prefs, families: &'a [String], all: bool, search: &str) -> Vec<FontRow<'a>> {
    let custom = opt.custom(prefs);
    let mut short: Vec<&'a str> = Vec::new();
    let mut curated = 0;
    for wanted in crate::fonts::curated(opt == Opt::Font) {
        if curated == crate::fonts::CURATED_LIMIT {
            break;
        }
        if let Some(name) = installed_named(families, wanted)
            && push_unique(&mut short, name)
        {
            curated += 1;
        }
    }
    for added in custom {
        // As installed when it is; the added name otherwise, so a family taken
        // off the system keeps its line while it is on the list.
        let name = installed_named(families, added).unwrap_or(added.as_str());
        push_unique(&mut short, name);
    }
    if let Some(in_use) = opt.family(prefs) {
        push_unique(&mut short, in_use);
    }
    if !all {
        let mut rows: Vec<FontRow<'a>> = Vec::with_capacity(short.len() + 2);
        rows.push(FontRow::Default);
        rows.extend(short.into_iter().map(|name| FontRow::Family { name, custom: custom.iter().any(|added| added.eq_ignore_ascii_case(name)) }));
        rows.push(FontRow::All);
        return rows;
    }
    let filter = search.to_lowercase();
    families
        .iter()
        .filter(|name| name.to_lowercase().contains(&filter))
        .filter(|name| !short.iter().any(|kept| kept.eq_ignore_ascii_case(name)))
        .map(|name| FontRow::Family { name, custom: false })
        .collect()
}

/// One line of a font list: its name, lit while picked, marked (•) while it is
/// the family in use and, for an added family, ended by the "×" that takes it
/// off the list. Returns what a click asked for and the line itself.
fn family_row(ui: &mut egui::Ui, name: &str, marked: bool, removable: bool, picked: bool, index: usize) -> (Option<Ask>, egui::Response) {
    let line = egui::UiBuilder::new().id(egui::Id::new(("lumen_options_family", index))).sense(egui::Sense::click());
    let mut removed = None;
    let row = ui.scope_builder(line, |ui| {
        ui.set_min_width(ui.available_width());
        let fill = light_if_picked(ui, picked);
        egui::Frame::new().fill(fill).corner_radius(crate::ui::theme::corners(ui.visuals(), 4)).inner_margin(egui::Margin::symmetric(8, 4)).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(name);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if removable && symbol_button(ui, egui::Id::new(("lumen_options_remove", name)), REMOVE, tr!("Remove from the list")).clicked() {
                        removed = Some(Ask::RemoveFamily(name.to_owned()));
                    }
                    if marked {
                        ui.label(CURRENT);
                    }
                });
            });
        });
    });
    let ask = removed.or_else(|| row.response.clicked().then_some(Ask::Use(index)));
    (ask, row.response)
}

/// What a font list draws: the families the scan found, whether the scan is
/// still running, the filter of the all-fonts view, the row picked, whether the
/// arrows picked it (to bring it into view), and whether it shows the short
/// list or every other family.
struct FontList<'a> {
    families: &'a [String],
    loading: bool,
    search: &'a mut String,
    picked: usize,
    follow: bool,
    all: bool,
}

fn font_field_id() -> egui::Id {
    egui::Id::new("lumen_options_font_field")
}

/// The font list: its name under a back button, the search of the all-fonts
/// view (the short list has none) and its lines, from [`font_rows`]. Returns
/// what a click asked for and whether the search changed.
fn font_list(ui: &mut egui::Ui, opt: Opt, prefs: &Prefs, list: FontList<'_>) -> (Option<Ask>, bool) {
    let mut ask = list_header(ui, opt);
    let mut typed = false;
    if list.all {
        ui.horizontal(|ui| {
            crate::ui::icons::magnifier(ui);
            let field = egui::TextEdit::singleline(&mut *list.search)
                .id(font_field_id())
                .hint_text(tr!("Search fonts…"))
                .desired_width(f32::INFINITY)
                .frame(egui::Frame::NONE)
                .show(ui);
            // The list's search keeps the keyboard while the list shows.
            if !field.response.has_focus() {
                field.response.request_focus();
            }
            typed = field.response.changed();
        });
        ui.separator();
    }
    let current = opt.family(prefs);
    let filter = if list.all { list.search.as_str() } else { "" };
    let rows = font_rows(opt, prefs, list.families, list.all, filter);
    // Hundreds of families: the list scrolls like the rows, and the arrows
    // bring the one they pick into view.
    let room = (ui.ctx().content_rect().height() - CHROME).max(0.0);
    egui::ScrollArea::vertical().max_height(room).min_scrolled_height(room).show(ui, |ui| {
        for (index, row) in rows.iter().enumerate() {
            let (name, marked, removable) = match row {
                FontRow::Default => (tr!("Default"), current.is_none(), false),
                FontRow::Family { name, custom } => (*name, current.is_some_and(|chosen| chosen.eq_ignore_ascii_case(name)), *custom),
                FontRow::All => (tr!("Add custom font…"), false, false),
            };
            let (clicked, line) = family_row(ui, name, marked, removable, list.picked == index, index);
            if list.follow && list.picked == index {
                line.scroll_to_me(None);
            }
            if clicked.is_some() {
                ask = clicked;
            }
        }
        if list.loading {
            ui.weak(tr!("Loading fonts…"));
        }
    });
    (ask, typed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::appearance::{DEFAULT_FONT_SIZE, DEFAULT_INSPECTOR_FONT_SIZE, DEFAULT_SPACING, INSPECTOR_FONT_SIZES, InspectorLayout};
    use crate::fonts::{CURATED_LIMIT, Catalogue, Fonts, curated};
    use crate::ui::testing::run_on;
    use crate::ui::theme::Scheme;
    use crate::ui::user_themes;
    use eframe::egui::{Event, Key, Modifiers};

    const SYSTEM: &str = "System Light / Dark Scheme";

    /// The window has more rows than the usual test screen shows: on a screen
    /// this tall they all paint, so the rows can be read where they are.
    const SCREEN: egui::Rect = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(800.0, 1400.0));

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

    fn step(ctx: &egui::Context, options: &mut Options, schemes: &mut Schemes, events: Vec<Event>) -> Texts {
        // The scheme and language tests: `Window` is what carries an appearance too.
        texts_of(&run_on(ctx, SCREEN, events, |ui| options.show(ui.ctx(), schemes, &mut Appearance::default(), &mut Behavior::default(), Path::new("/"), false)).1)
    }

    /// The window opened and drawn, so its rows are laid out and the search has the focus.
    fn opened(schemes: Schemes) -> (egui::Context, Options, Schemes) {
        let ctx = egui::Context::default();
        let mut options = Options::default();
        let mut schemes = schemes;
        options.open();
        step(&ctx, &mut options, &mut schemes, vec![]);
        step(&ctx, &mut options, &mut schemes, vec![]);
        (ctx, options, schemes)
    }

    fn at(texts: &Texts, text: &str) -> egui::Rect {
        texts.iter().find(|(t, _)| t == text).map(|(_, r)| *r).unwrap_or_else(|| panic!("{text:?} not painted: {texts:?}"))
    }

    fn painted(texts: &Texts, text: &str) -> bool {
        texts.iter().any(|(t, _)| t == text)
    }

    fn key(key: Key) -> Vec<Event> {
        vec![Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }, Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE }]
    }

    fn click_at(pos: egui::Pos2) -> Vec<Event> {
        let button = |pressed| Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        vec![Event::PointerMoved(pos), button(true), button(false)]
    }

    /// Clicks the text `text` and returns what the next frame paints.
    fn click_on(ctx: &egui::Context, options: &mut Options, schemes: &mut Schemes, text: &str) -> Texts {
        let texts = step(ctx, options, schemes, vec![]);
        step(ctx, options, schemes, click_at(at(&texts, text).center()));
        step(ctx, options, schemes, vec![])
    }

    fn typed(schemes: Schemes, search: &str) -> Texts {
        let (ctx, mut options, mut schemes) = opened(schemes);
        step(&ctx, &mut options, &mut schemes, vec![Event::Text(search.into())]);
        step(&ctx, &mut options, &mut schemes, vec![])
    }

    fn system_on() -> Schemes {
        Schemes { follow_system: true, ..Schemes::default() }
    }

    #[test]
    fn with_the_system_switch_off_the_rows_are_the_switch_and_one_color_scheme() {
        let (ctx, mut options, mut schemes) = opened(Schemes::default());
        let texts = step(&ctx, &mut options, &mut schemes, vec![]);
        for text in [
            "Select an option…",
            SYSTEM,
            "Automatically adapt between light and dark color schemes based on system settings.",
            "Color Scheme",
            "Applies a color palette to all UI elements.",
            "Lumen ›",
            footer_text(),
        ] {
            at(&texts, text);
        }
        assert!(at(&texts, SYSTEM).top() < at(&texts, "Color Scheme").top(), "the switch first");
        assert!(at(&texts, "Automatically adapt between light and dark color schemes based on system settings.").top() > at(&texts, SYSTEM).bottom() - 1.0, "the description under its name");
        for text in ["Light Color Scheme", "Dark Color Scheme"] {
            assert!(!painted(&texts, text), "{text} only with the switch on");
        }
    }

    #[test]
    fn with_the_system_switch_on_the_rows_are_the_switch_and_a_light_and_a_dark_scheme() {
        let (ctx, mut options, mut schemes) = opened(system_on());
        let texts = step(&ctx, &mut options, &mut schemes, vec![]);
        for text in [
            SYSTEM,
            "Light Color Scheme",
            "Color theme applied when the system uses bright colors.",
            "Dark Color Scheme",
            "Color theme applied when the system uses dark colors.",
            footer_text(),
        ] {
            at(&texts, text);
        }
        assert!(!painted(&texts, "Color Scheme"), "one scheme for both only with the switch off");
        let tops: Vec<f32> = [SYSTEM, "Light Color Scheme", "Dark Color Scheme"].iter().map(|t| at(&texts, t).top()).collect();
        assert!(tops.windows(2).all(|w| w[0] < w[1]), "in this order: {tops:?}");
    }

    #[test]
    fn the_search_narrows_the_rows_by_their_name_and_by_their_aliases() {
        let shown = |texts: &Texts| [SYSTEM, "Color Scheme"].map(|row| painted(texts, row));
        assert_eq!(shown(&typed(Schemes::default(), "color")), [false, true], "by name");
        assert_eq!(shown(&typed(Schemes::default(), "PALETTE")), [false, true], "by an alias of Color Scheme, any case");
        assert_eq!(shown(&typed(Schemes::default(), "system")), [true, false], "by an alias of the switch");
        assert_eq!(shown(&typed(Schemes::default(), "dark")), [true, false], "another alias of the switch");
        assert_eq!(shown(&typed(Schemes::default(), "theme")), [true, true], "an alias both share");
        let light = typed(system_on(), "light");
        assert_eq!([SYSTEM, "Light Color Scheme", "Dark Color Scheme"].map(|row| painted(&light, row)), [true, true, false]);
    }

    #[test]
    fn a_search_that_matches_nothing_shows_no_rows() {
        let texts = typed(Schemes::default(), "zzz");
        for row in [SYSTEM, "Color Scheme", "Light Color Scheme", "Dark Color Scheme"] {
            assert!(!painted(&texts, row), "{row} does not match");
        }
        assert!(painted(&texts, footer_text()), "the footer stays");
        assert_eq!(footer_text(), "Up Down to navigate · Enter to use · Ctrl+R to reset · Escape to dismiss", "the footer, with Lumen's reset key");
    }

    #[test]
    fn the_footers_separators_stand_out_from_its_faint_hints() {
        for scheme in Scheme::ALL {
            let style = egui::Style { visuals: scheme.visuals(egui::Theme::Dark), ..Default::default() };
            let job = footer(&style);
            assert_eq!(job.text, footer_text(), "{scheme:?}");
            let (weak, text) = (style.visuals.weak_text_color(), style.visuals.text_color());
            for section in &job.sections {
                let part = &job.text[section.byte_range.start.0..section.byte_range.end.0];
                let color = if part.trim() == "·" { text } else { weak };
                assert_eq!(section.format.color, color, "{scheme:?}: {part:?}");
            }
            assert_eq!(job.sections.iter().filter(|s| job.text[s.byte_range.start.0..s.byte_range.end.0].trim() == "·").count(), 3, "{scheme:?}");
        }
    }

    /// The fills of the rectangles `shapes` paint, and the colour of each text.
    fn fills_and_inks(shapes: &[egui::epaint::ClippedShape]) -> (Vec<egui::Color32>, Vec<(String, egui::Color32)>) {
        fn collect(shape: &egui::epaint::Shape, fills: &mut Vec<egui::Color32>, inks: &mut Vec<(String, egui::Color32)>) {
            match shape {
                egui::epaint::Shape::Rect(r) => fills.push(r.fill),
                egui::epaint::Shape::Text(t) => {
                    // A placeholder vertex is painted in the shape's fallback colour.
                    let ink = t.galley.rows.iter().flat_map(|r| r.visuals.mesh.vertices.first()).next().map(|v| v.color).filter(|&c| c != egui::Color32::PLACEHOLDER).unwrap_or(t.fallback_color);
                    inks.push((t.galley.text().to_owned(), t.override_text_color.unwrap_or(ink)));
                }
                egui::epaint::Shape::Vec(shapes) => shapes.iter().for_each(|s| collect(s, fills, inks)),
                _ => {}
            }
        }
        let (mut fills, mut inks) = (Vec::new(), Vec::new());
        shapes.iter().for_each(|s| collect(&s.shape, &mut fills, &mut inks));
        (fills, inks)
    }

    #[test]
    fn the_picked_row_is_lit_like_a_picked_file_and_all_its_words_read_on_it_in_every_scheme() {
        for scheme in Scheme::ALL {
            let visuals = scheme.visuals(egui::Theme::Dark);
            let (ctx, mut options, mut schemes) = opened(Schemes::default());
            ctx.set_visuals(visuals.clone());
            // No fade: the window shows at full strength at once.
            ctx.all_styles_mut(|s| s.animation_time = 0.0);
            // Every switch off, so a solid accent could only be the picked row's.
            let mut off = Behavior { show_extensions: false, compact_paths: false, path_breadcrumbs: false, ..Behavior::default() };
            // Every appearance switch off too: their pills are the accent when on.
            let mut look = Appearance { animations: false, round_corners: false, tooltips: false, ..Appearance::default() };
            let mut draw = |events| run_on(&ctx, SCREEN, events, |ui| options.show(ui.ctx(), &mut schemes, &mut look, &mut off, Path::new("/"), false)).1;
            draw(vec![]);
            for (view, shapes) in [("rows", draw(vec![])), ("choices", {
                draw(key(Key::Enter));
                draw(vec![])
            })] {
                let (fills, inks) = fills_and_inks(&shapes);
                let (picked, strong) = (crate::ui::theme::row_picked(&visuals), visuals.strong_text_color());
                assert!(fills.contains(&picked), "{scheme:?} {view}: the picked row is see-through: {fills:?}");
                assert!(!fills.contains(&crate::ui::theme::accent(&visuals)), "{scheme:?} {view}: no solid accent");
                let ink = |text: &str| inks.iter().find(|(t, _)| t == text).map(|(_, c)| *c).unwrap_or_else(|| panic!("{scheme:?} {view}: {text:?} not painted"));
                let words: &[&str] = if view == "rows" { &["Language", "The language of the interface: the system's, or one chosen."] } else { &["System"] };
                for text in words {
                    assert_eq!(ink(text), strong, "{scheme:?} {view}: {text:?} in the strong text colour");
                }
            }
        }
    }

    #[test]
    fn a_color_scheme_row_opens_the_list_marking_the_current_scheme_and_a_choice_applies_at_once() {
        let (ctx, mut options, mut schemes) = opened(Schemes::default());
        let list = click_on(&ctx, &mut options, &mut schemes, "Color Scheme");
        for scheme in Scheme::ALL {
            at(&list, scheme.name());
        }
        assert!(!painted(&list, SYSTEM), "the rows give way to the list");
        let mark = |list: &Texts, scheme: Scheme| (at(list, CURRENT).center().y - at(list, scheme.name()).center().y).abs() < 1.0;
        assert!(mark(&list, Scheme::Lumen), "the current scheme is marked");
        assert_eq!(list.iter().filter(|(t, _)| t == CURRENT).count(), 1, "and only that one");
        let list = click_on(&ctx, &mut options, &mut schemes, "Dracula");
        assert_eq!(schemes.scheme, Scheme::Dracula);
        for theme in [egui::Theme::Dark, egui::Theme::Light] {
            assert_eq!(ctx.style_of(theme).visuals, Scheme::Dracula.visuals(theme), "applied to {theme:?} at once");
        }
        assert!(mark(&list, Scheme::Dracula), "the mark follows the choice");
        assert!(options.is_open());
    }

    #[test]
    fn the_light_and_dark_rows_choose_their_own_scheme() {
        let (ctx, mut options, mut schemes) = opened(system_on());
        click_on(&ctx, &mut options, &mut schemes, "Light Color Scheme");
        click_on(&ctx, &mut options, &mut schemes, "Altair");
        assert_eq!((schemes.light, schemes.dark, schemes.scheme), (Scheme::Altair, Scheme::Lumen, Scheme::Lumen));
        assert_eq!(ctx.style_of(egui::Theme::Light).visuals, Scheme::Altair.visuals(egui::Theme::Light));
        key_back(&ctx, &mut options, &mut schemes);
        click_on(&ctx, &mut options, &mut schemes, "Dark Color Scheme");
        click_on(&ctx, &mut options, &mut schemes, "Gentleman");
        assert_eq!((schemes.light, schemes.dark), (Scheme::Altair, Scheme::Gentleman));
        assert_eq!(ctx.style_of(egui::Theme::Dark).visuals, Scheme::Gentleman.visuals(egui::Theme::Dark));
    }

    fn key_back(ctx: &egui::Context, options: &mut Options, schemes: &mut Schemes) -> Texts {
        step(ctx, options, schemes, key(Key::Escape));
        step(ctx, options, schemes, vec![])
    }

    #[test]
    fn the_system_switch_toggles_and_the_light_and_dark_schemes_take_over() {
        let chosen = Schemes { scheme: Scheme::Dracula, follow_system: false, light: Scheme::Altair, dark: Scheme::Gentleman };
        let (ctx, mut options, mut schemes) = opened(chosen);
        let rows = click_on(&ctx, &mut options, &mut schemes, SYSTEM);
        assert!(schemes.follow_system);
        assert_eq!(ctx.style_of(egui::Theme::Dark).visuals, Scheme::Gentleman.visuals(egui::Theme::Dark), "applied at once");
        assert_eq!(ctx.style_of(egui::Theme::Light).visuals, Scheme::Altair.visuals(egui::Theme::Light));
        assert!(painted(&rows, "Light Color Scheme") && !painted(&rows, "Color Scheme"));
        let rows = click_on(&ctx, &mut options, &mut schemes, SYSTEM);
        assert!(!schemes.follow_system);
        assert_eq!(ctx.style_of(egui::Theme::Dark).visuals, Scheme::Dracula.visuals(egui::Theme::Dark));
        assert!(painted(&rows, "Color Scheme") && !painted(&rows, "Light Color Scheme"));
        assert_eq!((schemes.scheme, schemes.light, schemes.dark), (Scheme::Dracula, Scheme::Altair, Scheme::Gentleman), "the other choices are kept");
    }

    #[test]
    fn the_reset_icon_is_on_a_changed_row_only_and_puts_the_default_back() {
        let (ctx, mut options, mut schemes) = opened(Schemes::default());
        assert!(!painted(&step(&ctx, &mut options, &mut schemes, vec![]), RESET), "nothing changed, nothing to reset");
        click_on(&ctx, &mut options, &mut schemes, "Color Scheme");
        click_on(&ctx, &mut options, &mut schemes, "Dracula");
        let rows = key_back(&ctx, &mut options, &mut schemes);
        let icon = at(&rows, RESET);
        assert_eq!(rows.iter().filter(|(t, _)| t == RESET).count(), 1, "on the changed row alone");
        assert!(icon.center().y > at(&rows, "Color Scheme").top() && icon.center().y < at(&rows, "Applies a color palette to all UI elements.").bottom(), "on the Color Scheme row");
        assert!(icon.left() > at(&rows, "Color Scheme").right(), "on its right");
        let rows = click_on(&ctx, &mut options, &mut schemes, RESET);
        assert_eq!(schemes, Schemes::default());
        assert_eq!(ctx.style_of(egui::Theme::Dark).visuals, Scheme::Lumen.visuals(egui::Theme::Dark), "Lumen's colors are back at once");
        assert!(!painted(&rows, RESET), "the row is at its default again");
        assert!(options.is_open());
    }

    #[test]
    fn the_reset_icon_of_the_switch_turns_it_off_and_keeps_the_schemes() {
        let chosen = Schemes { scheme: Scheme::Dracula, follow_system: true, light: Scheme::Lumen, dark: Scheme::Lumen };
        let (ctx, mut options, mut schemes) = opened(chosen);
        let rows = step(&ctx, &mut options, &mut schemes, vec![]);
        assert_eq!(rows.iter().filter(|(t, _)| t == RESET).count(), 1, "only the switch differs from its default");
        assert!(at(&rows, RESET).center().y < at(&rows, "Light Color Scheme").top(), "on the switch's row");
        click_on(&ctx, &mut options, &mut schemes, RESET);
        assert_eq!(schemes, Schemes { follow_system: false, ..chosen });
    }

    #[test]
    fn escape_goes_back_from_the_list_and_then_closes_the_window() {
        let (ctx, mut options, mut schemes) = opened(Schemes::default());
        click_on(&ctx, &mut options, &mut schemes, "Color Scheme");
        let rows = key_back(&ctx, &mut options, &mut schemes);
        assert!(options.is_open(), "the first Escape only leaves the list");
        assert!(painted(&rows, SYSTEM) && !painted(&rows, "Dracula"));
        step(&ctx, &mut options, &mut schemes, key(Key::Escape));
        assert!(!options.is_open(), "the second closes");
        assert!(!painted(&step(&ctx, &mut options, &mut schemes, vec![]), footer_text()));
    }

    #[test]
    fn the_back_button_leaves_the_list() {
        let (ctx, mut options, mut schemes) = opened(Schemes::default());
        click_on(&ctx, &mut options, &mut schemes, "Color Scheme");
        let rows = click_on(&ctx, &mut options, &mut schemes, "‹");
        assert!(options.is_open() && painted(&rows, SYSTEM));
    }

    #[test]
    fn the_arrows_pick_rows_and_enter_uses_them() {
        let (ctx, mut options, mut schemes) = opened(Schemes::default());
        // Language is the first row: one down to the switch, Enter flips it.
        step(&ctx, &mut options, &mut schemes, key(Key::ArrowDown));
        step(&ctx, &mut options, &mut schemes, key(Key::Enter));
        assert!(schemes.follow_system);
        step(&ctx, &mut options, &mut schemes, key(Key::Enter));
        assert!(!schemes.follow_system);
        // Down to Color Scheme, Enter opens its list on the current scheme.
        step(&ctx, &mut options, &mut schemes, key(Key::ArrowDown));
        let list = step(&ctx, &mut options, &mut schemes, key(Key::Enter));
        assert!(painted(&list, "Dracula") && !painted(&list, SYSTEM));
        // Down from Lumen to Regulus, Enter chooses it.
        step(&ctx, &mut options, &mut schemes, key(Key::ArrowDown));
        step(&ctx, &mut options, &mut schemes, key(Key::Enter));
        assert_eq!(schemes.scheme, Scheme::Regulus);
        assert!(options.is_open(), "the arrows and Enter never closed it");
        // Back on the rows with Color Scheme picked: Up goes to the switch, then Language, Up again wraps to
        // the last row (Keyboard Shortcuts), and past Show File Extension and the two path switches reaches New Tab Show.
        key_back(&ctx, &mut options, &mut schemes);
        for _ in 0..7 {
            step(&ctx, &mut options, &mut schemes, key(Key::ArrowUp));
        }
        let list = step(&ctx, &mut options, &mut schemes, key(Key::Enter));
        assert!(painted(&list, "Root") && painted(&list, "Current"), "wrapped to New Tab Show, before the last row");
        // Back, and down past the two path switches and the last two rows wraps to Language, then the switch.
        key_back(&ctx, &mut options, &mut schemes);
        for _ in 0..6 {
            step(&ctx, &mut options, &mut schemes, key(Key::ArrowDown));
        }
        step(&ctx, &mut options, &mut schemes, key(Key::Enter));
        assert!(schemes.follow_system, "wrapped to the switch");
        // On Color Scheme's list, five up from Regulus wraps round to the last.
        step(&ctx, &mut options, &mut schemes, key(Key::Enter));
        let mut chosen = Schemes { follow_system: false, ..schemes };
        let (ctx, mut options, _) = opened(chosen);
        step(&ctx, &mut options, &mut chosen, key(Key::ArrowDown));
        step(&ctx, &mut options, &mut chosen, key(Key::ArrowDown));
        step(&ctx, &mut options, &mut chosen, key(Key::Enter));
        for _ in 0..5 {
            step(&ctx, &mut options, &mut chosen, key(Key::ArrowUp));
        }
        step(&ctx, &mut options, &mut chosen, key(Key::Enter));
        assert_eq!(Some(&chosen.scheme), Scheme::ALL.last());
    }

    /// The window with behavior options as they are kept between frames.
    struct Window {
        ctx: egui::Context,
        options: Options,
        schemes: Schemes,
        appearance: Appearance,
        behavior: Behavior,
        here: std::path::PathBuf,
        /// Whether the platform is Windows: Show System Files shows only there.
        windows: bool,
        screen: egui::Rect,
    }

    impl Window {
        fn opened(behavior: Behavior) -> Self {
            Self::on(behavior, false)
        }

        /// The window as the appearance options left it.
        fn appearing(appearance: Appearance) -> Self {
            Self::with(Behavior::default(), false, appearance)
        }

        /// The window for a Windows (`windows`) or another platform: the
        /// Show System Files row shows only on Windows.
        fn on(behavior: Behavior, windows: bool) -> Self {
            Self::with(behavior, windows, Appearance::default())
        }

        /// The window with the font families a font list offers: tests never
        /// depend on the fonts installed on the machine that runs them.
        fn fonts(mut self, families: &[&str]) -> Self {
            self.options.catalogue = Catalogue::ready(families.iter().map(|family| (*family).to_owned()).collect());
            self
        }

        fn with(behavior: Behavior, windows: bool, appearance: Appearance) -> Self {
            let mut window = Window { ctx: egui::Context::default(), options: Options::default(), schemes: Schemes::default(), appearance, behavior, here: "/srv/work".into(), windows, screen: SCREEN };
            window.options.open();
            window.step(vec![]);
            window.step(vec![]);
            window
        }

        fn step(&mut self, events: Vec<Event>) -> Texts {
            let Window { ctx, options, schemes, appearance, behavior, here, windows, screen } = self;
            texts_of(&run_on(ctx, *screen, events, |ui| options.show(ui.ctx(), schemes, appearance, behavior, here, *windows)).1)
        }

        fn click_on(&mut self, text: &str) -> Texts {
            let texts = self.step(vec![]);
            self.step(click_at(at(&texts, text).center()));
            self.step(vec![])
        }

        fn back(&mut self) -> Texts {
            self.step(key(Key::Escape));
            self.step(vec![])
        }
    }

    const BACKDROP: &str = "Animated Backdrop";

    /// A window under `schemes`, drawn.
    fn under(schemes: Schemes) -> Window {
        let mut window = Window::opened(Behavior::default());
        window.schemes = schemes;
        window.step(vec![]);
        window
    }

    #[test]
    fn the_backdrop_row_shows_only_while_aurora_is_a_scheme_in_use() {
        let aurora = Schemes { scheme: Scheme::Aurora, ..Schemes::default() };
        let texts = under(aurora).step(vec![]);
        at(&texts, "Shows the color scheme's moving scene behind see-through panels.");
        let tops: Vec<f32> = ["Color Scheme", BACKDROP, FONT].iter().map(|t| at(&texts, t).top()).collect();
        assert!(tops.windows(2).all(|w| w[0] < w[1]), "right after the color scheme: {tops:?}");
        for dark in [false, true] {
            let mut schemes = Schemes { follow_system: true, ..Schemes::default() };
            *if dark { &mut schemes.dark } else { &mut schemes.light } = Scheme::Aurora;
            let texts = under(schemes).step(vec![]);
            let tops: Vec<f32> = ["Dark Color Scheme", BACKDROP, FONT].iter().map(|t| at(&texts, t).top()).collect();
            assert!(tops.windows(2).all(|w| w[0] < w[1]), "after both: {tops:?}");
        }
        let unused = [
            Schemes::default(),
            // Kept aside by the system switch, or for the system switch.
            Schemes { follow_system: true, scheme: Scheme::Aurora, ..Schemes::default() },
            Schemes { follow_system: false, light: Scheme::Aurora, dark: Scheme::Aurora, ..Schemes::default() },
        ];
        for schemes in unused {
            assert!(!painted(&under(schemes).step(vec![]), BACKDROP), "{schemes:?}");
        }
    }

    #[test]
    fn the_backdrops_motion_is_chosen_from_a_list_shown_only_while_the_backdrop_is_on() {
        const MOTION: &str = "Backdrop Motion";
        let mut window = under(Schemes { scheme: Scheme::Aurora, ..Schemes::default() });
        assert!(!painted(&window.step(vec![]), MOTION), "the backdrop is off");
        let texts = window.click_on(BACKDROP);
        assert!(at(&texts, BACKDROP).top() < at(&texts, MOTION).top() && at(&texts, MOTION).top() < at(&texts, FONT).top());
        at(&texts, "Smooth ›");
        let texts = window.click_on(MOTION);
        let lines = ["Fluid: up to 60 fps, uses more CPU", "Smooth: up to 20 fps", "Calm: up to 12 fps, easier on the battery", "Still: no motion, costs nothing"];
        let tops: Vec<f32> = lines.iter().map(|t| at(&texts, t).top()).collect();
        assert!(tops.windows(2).all(|w| w[0] < w[1]), "from the most motion to none: {tops:?}");
        window.click_on(lines[0]);
        assert_eq!(window.appearance.backdrop_motion, BackdropMotion::Fluid);
        let mut other = under(Schemes::default());
        other.appearance.animated_backdrop = true;
        assert!(!painted(&other.step(vec![]), MOTION), "not under another scheme");
    }

    #[test]
    fn the_backdrop_switch_flips_resets_and_is_found_in_english_and_spanish() {
        let aurora = Schemes { scheme: Scheme::Aurora, ..Schemes::default() };
        let mut window = under(aurora);
        assert!(!window.appearance.animated_backdrop);
        let texts = window.click_on(BACKDROP);
        assert!(window.appearance.animated_backdrop, "a click switches it on");
        assert!(painted(&texts, RESET), "off its default");
        // The scheme's row has a reset too: the backdrop's is the one level with its switch.
        let row = at(&texts, BACKDROP).union(at(&texts, "Shows the color scheme's moving scene behind see-through panels."));
        let reset = texts.iter().find(|(text, rect)| text == RESET && row.y_range().contains(rect.center().y)).expect("its reset").1;
        window.step(click_at(reset.center()));
        assert!(!window.appearance.animated_backdrop, "and the reset puts it back off");
        assert_eq!(window.schemes, aurora, "the scheme stays");
        for search in ["animated", "backdrop", "translucent", "aurora", "fondo", "animado", "movimiento"] {
            let mut window = under(aurora);
            window.step(vec![Event::Text(search.into())]);
            assert!(painted(&window.step(vec![]), BACKDROP), "found by {search:?}");
        }
        let mut window = under(Schemes::default());
        window.step(vec![Event::Text("backdrop".into())]);
        assert!(!painted(&window.step(vec![]), BACKDROP), "not listed under another scheme");
    }

    const OVERSCROLL: &str = "Scroll Beyond Last Item";
    const REVERSE: &str = "Reverse Scroll Direction";
    const EXTENSIONS: &str = "Show File Extension";
    const SYSTEM_FILES: &str = "Show System Files";
    const CHAR_KEY: &str = "Character Key Action";
    const STARTUP: &str = "Load On Startup";
    const NEW_TAB: &str = "New Tab Show";
    const FONT: &str = "Font";
    const FONT_SIZE: &str = "Font Size";
    const INSPECTOR_FONT: &str = "Inspector Font";
    const INSPECTOR_FONT_SIZE: &str = "Inspector Font Size";
    const SPACING: &str = "Spacing";
    const ANIMATIONS: &str = "Animations";
    const ROUND_CORNERS: &str = "Round Corners";
    const TOOLTIPS: &str = "Show Tooltips";
    const INSPECTOR_LAYOUT: &str = "Inspector Layout";
    const APPEARANCE_ROWS: [&str; 9] = [FONT, FONT_SIZE, INSPECTOR_FONT, INSPECTOR_FONT_SIZE, SPACING, ANIMATIONS, ROUND_CORNERS, TOOLTIPS, INSPECTOR_LAYOUT];

    #[test]
    fn the_appearance_rows_come_after_the_color_schemes_and_before_the_behavior_with_their_values() {
        let mut window = Window::appearing(Appearance::default());
        let texts = window.step(vec![]);
        for text in [
            FONT,
            "The system-installed font name that is applied to the entire UI.",
            FONT_SIZE,
            "Determines the scale of the whole UI.",
            INSPECTOR_FONT,
            "The system-installed font used when previewing text contents in the inspector.",
            INSPECTOR_FONT_SIZE,
            "Specifies the font size used to display text contents in the inspector.",
            SPACING,
            "Defines the space between items in a list.",
            ANIMATIONS,
            "Applies animations to new popups, view scrolling, text cursor, etc.",
            ROUND_CORNERS,
            "Applies rounding to the corners of UI elements such as popups, buttons, and selections.",
            TOOLTIPS,
            "Show tooltips when hovering over files, folders and interface elements.",
            INSPECTOR_LAYOUT,
            "Default layout for opening the new inspector.",
        ] {
            at(&texts, text);
        }
        let tops: Vec<f32> = ["Color Scheme"].into_iter().chain(APPEARANCE_ROWS).chain([OVERSCROLL]).map(|t| at(&texts, t).top()).collect();
        assert!(tops.windows(2).all(|w| w[0] < w[1]), "in this order, between the schemes and the behavior: {tops:?}");
        at(&texts, "10");
        at(&texts, "13");
        assert_eq!(texts.iter().filter(|(t, _)| t == "4").count(), 1, "the slider shows the Spacing");
        assert_eq!(texts.iter().filter(|(t, _)| t == "Default ›").count(), 3, "both font rows start on egui's own font, and the shortcuts are the default ones");
        at(&texts, "Auto ›");
        assert!(!painted(&texts, RESET), "all at their defaults");
    }

    /// Clicks the `nth` symbol of a row's control, top to bottom: the second
    /// "+" is the Inspector Font Size's, the first the Font Size's.
    fn stepper(window: &mut Window, nth: usize, symbol: &str) -> Texts {
        let texts = window.step(vec![]);
        let mut controls: Vec<egui::Pos2> = texts.iter().filter(|(text, _)| text == symbol).map(|(_, rect)| rect.center()).collect();
        controls.sort_by(|a, b| a.y.total_cmp(&b.y));
        let pos = *controls.get(nth).unwrap_or_else(|| panic!("no {symbol:?} number {nth}: {texts:?}"));
        window.step(click_at(pos));
        window.step(vec![])
    }

    #[test]
    fn the_font_list_shows_default_the_curated_installed_families_up_to_ten_and_add_custom() {
        let curated = curated(true);
        let installed: Vec<&str> = curated.iter().copied().chain(["Zeta Sans"]).collect();
        let mut window = Window::appearing(Appearance::default()).fonts(&installed);
        let list = window.click_on(FONT);
        let shown = &curated[..CURATED_LIMIT];
        let tops: Vec<f32> = shown.iter().map(|name| at(&list, name).top()).collect();
        assert!(tops.windows(2).all(|w| w[0] < w[1]), "the curated families in their order: {tops:?}");
        assert!(at(&list, "Default").top() < tops[0], "Default first");
        assert!(at(&list, shown[CURATED_LIMIT - 1]).bottom() < at(&list, "Add custom font…").top(), "Add custom font… last");
        assert!(!painted(&list, curated[CURATED_LIMIT]), "past the tenth curated family, nothing shows");
        assert!(!painted(&list, "Zeta Sans"), "nor a family that is neither curated, added nor in use");
        assert!(!painted(&list, "Search fonts…"), "the short list has no search of its own");
    }

    #[test]
    fn the_curated_families_that_are_not_installed_are_left_out() {
        let curated = curated(true);
        let (first, missing, third) = (curated[0], curated[1], curated[2]);
        let mut window = Window::appearing(Appearance::default()).fonts(&[first, third]);
        let list = window.click_on(FONT);
        at(&list, first);
        at(&list, third);
        assert!(!painted(&list, missing), "{missing:?} is not installed");
        assert!(at(&list, first).top() < at(&list, third).top(), "in the curated order");
    }

    #[test]
    fn a_curated_family_is_matched_and_named_as_it_is_installed() {
        let curated = curated(true);
        let installed = curated[0].to_lowercase();
        let mut window = Window::appearing(Appearance::default()).fonts(&[installed.as_str()]);
        let list = window.click_on(FONT);
        at(&list, &installed);
        assert!(!painted(&list, curated[0]), "the installed name is the one listed");
        window.click_on(&installed);
        assert_eq!(window.appearance.fonts.ui.as_deref(), Some(installed.as_str()), "and the one kept");
    }

    #[test]
    fn the_family_in_use_is_listed_even_when_it_is_neither_curated_nor_added() {
        let curated = curated(true);
        let in_use = Appearance { fonts: Fonts { ui: Some("Zeta Sans".to_owned()), inspector: None }, ..Appearance::default() };
        let mut window = Window::appearing(in_use).fonts(&[curated[0], "Zeta Sans"]);
        let list = window.click_on(FONT);
        at(&list, "Zeta Sans");
        let (after, before_add) = (at(&list, curated[0]).top(), at(&list, "Add custom font…").top());
        assert!(after < at(&list, "Zeta Sans").top() && at(&list, "Zeta Sans").top() < before_add, "after the curated ones, before the last line");
        assert!((at(&list, CURRENT).center().y - at(&list, "Zeta Sans").center().y).abs() < 1.0, "marked as the one in use");
        // A hand-edited settings file: not installed either, and it still shows.
        let hand_edited = Appearance { fonts: Fonts { ui: Some("Unheard Of".to_owned()), inspector: None }, ..Appearance::default() };
        let mut window = Window::appearing(hand_edited).fonts(&[]);
        at(&window.click_on(FONT), "Unheard Of");
    }

    #[test]
    fn choosing_a_family_of_the_short_list_applies_it_at_once_and_the_reset_puts_default_back() {
        let curated = curated(true);
        let mut window = Window::appearing(Appearance::default()).fonts(&[curated[0], curated[1]]);
        let list = window.click_on(FONT);
        assert!((at(&list, CURRENT).center().y - at(&list, "Default").center().y).abs() < 1.0, "egui's own font is marked");
        assert!(!painted(&list, INSPECTOR_FONT), "the rows give way to the list");
        let list = window.click_on(curated[1]);
        assert_eq!(window.appearance.fonts.ui.as_deref(), Some(curated[1]));
        assert!((at(&list, CURRENT).center().y - at(&list, curated[1]).center().y).abs() < 1.0, "the mark follows the choice");
        assert!(window.appearance.custom_fonts.is_empty(), "choosing a curated family does not add it");
        let rows = window.back();
        at(&rows, &format!("{} ›", curated[1]));
        window.click_on(RESET);
        assert_eq!(window.appearance.fonts.ui, None, "the reset icon puts egui's own font back");
        at(&window.step(vec![]), "Default ›");
    }

    #[test]
    fn down_and_enter_pick_a_family_and_the_pick_starts_on_the_one_in_use() {
        let curated = curated(true);
        let chosen = Appearance { fonts: Fonts { ui: Some(curated[1].to_owned()), inspector: None }, ..Appearance::default() };
        let mut window = Window::appearing(chosen).fonts(&[curated[0], curated[1]]);
        let list = window.click_on(FONT);
        assert!((at(&list, CURRENT).center().y - at(&list, curated[1]).center().y).abs() < 1.0, "the family in use is marked");
        // The list opens on the family in use (Default, curated[0], curated[1]): Up goes to curated[0].
        window.step(key(Key::ArrowUp));
        window.step(key(Key::Enter));
        assert_eq!(window.appearance.fonts.ui.as_deref(), Some(curated[0]));
        at(&window.back(), &format!("{} ›", curated[0]));
    }

    #[test]
    fn the_arrows_bring_a_family_past_the_fold_into_view() {
        let names: Vec<String> = (0..80).map(|index| format!("Family {index:02}")).collect();
        let list: Vec<&str> = names.iter().map(String::as_str).collect();
        let added = Appearance { custom_fonts: names.clone(), ..Appearance::default() };
        let mut window = Window::appearing(added).fonts(&list);
        let painted_list = window.click_on(FONT);
        assert!(!painted(&painted_list, "Family 79"), "past the fold: the list scrolls");
        for _ in 0..80 {
            window.step(key(Key::ArrowDown));
        }
        // The scroll eases to the picked row over a frame or two.
        for _ in 0..5 {
            window.step(vec![]);
        }
        at(&window.step(vec![]), "Family 79");
    }

    #[test]
    fn the_inspector_font_list_offers_the_monospace_families_first() {
        let mono = curated(false);
        let ui_family = curated(true).iter().copied().find(|name| !mono.iter().copied().any(|mono| mono.eq_ignore_ascii_case(name))).expect("a UI family that is not monospace");
        let mut window = Window::appearing(Appearance::default()).fonts(&[mono[0], mono[1], ui_family]);
        let list = window.click_on(INSPECTOR_FONT);
        at(&list, "Default");
        assert!(at(&list, mono[0]).top() < at(&list, mono[1]).top(), "in the monospace order");
        assert!(!painted(&list, ui_family), "the interface's families are not offered here");
        window.click_on(mono[1]);
        assert_eq!(window.appearance.fonts.inspector.as_deref(), Some(mono[1]));
        assert_eq!(window.appearance.fonts.ui, None, "the UI's own family is left alone");
        assert!(window.appearance.custom_inspector_fonts.is_empty(), "choosing a curated family does not add it");
        at(&window.back(), &format!("{} ›", mono[1]));
    }

    #[test]
    fn adding_a_family_from_the_all_fonts_view_lists_applies_and_marks_it() {
        let curated = curated(true);
        let mut window = Window::appearing(Appearance::default()).fonts(&[curated[0], "Zeta Sans", "Omega Sans"]);
        window.click_on(FONT);
        let all = window.click_on("Add custom font…");
        at(&all, "Search fonts…");
        at(&all, "Zeta Sans");
        at(&all, "Omega Sans");
        assert!(!painted(&all, curated[0]), "only the families the short list does not name");
        assert!(!painted(&all, "Default"), "nothing to set here but the other families");
        assert!(!painted(&all, "Add custom font…"), "nor the short list's own last line");
        // Its own search narrows them, in any case.
        window.step(vec![Event::Text("OMEGA".into())]);
        let filtered = window.step(vec![]);
        assert!(painted(&filtered, "Omega Sans") && !painted(&filtered, "Zeta Sans"), "{filtered:?}");
        let list = window.click_on("Omega Sans");
        assert_eq!(window.appearance.fonts.ui.as_deref(), Some("Omega Sans"), "applied at once");
        assert_eq!(window.appearance.custom_fonts, ["Omega Sans"], "kept in the row's own list");
        assert!(painted(&list, "Add custom font…"), "back on the short list");
        assert!((at(&list, CURRENT).center().y - at(&list, "Omega Sans").center().y).abs() < 1.0, "marked as the one in use");
    }

    #[test]
    fn adding_an_inspector_family_keeps_its_own_list() {
        let mut window = Window::appearing(Appearance::default()).fonts(&["Zeta Mono"]);
        window.click_on(INSPECTOR_FONT);
        window.click_on("Add custom font…");
        window.click_on("Zeta Mono");
        assert_eq!(window.appearance.fonts.inspector.as_deref(), Some("Zeta Mono"));
        assert_eq!(window.appearance.custom_inspector_fonts, ["Zeta Mono"]);
        assert!(window.appearance.custom_fonts.is_empty(), "the Font row's list is left alone");
    }

    #[test]
    fn escape_and_the_back_button_leave_the_all_fonts_view_for_the_short_list() {
        let mut window = Window::appearing(Appearance::default()).fonts(&["Zeta Sans"]);
        window.click_on(FONT);
        window.click_on("Add custom font…");
        let short = window.back();
        at(&short, "Default");
        at(&short, "Add custom font…");
        at(&short, FONT);
        assert!(!painted(&short, "Search fonts…"), "the search belongs to the all-fonts view");
        assert!(window.options.is_open(), "the list stays open");
        // The back button does the same, and the list then leaves for the rows.
        window.click_on("Add custom font…");
        let short = window.click_on("‹");
        at(&short, "Default");
        let rows = window.back();
        at(&rows, SYSTEM);
        assert!(window.options.is_open(), "only the list closed");
    }

    #[test]
    fn the_removal_button_takes_an_added_family_off_the_list_and_back_to_default() {
        // The added family is stored in another case: the installed one is shown
        // and both the mark and the "×" match it in any case.
        let spin = Appearance { fonts: Fonts { ui: Some("Zeta Sans".to_owned()), inspector: None }, custom_fonts: vec!["ZETA SANS".to_owned()], ..Appearance::default() };
        let mut window = Window::appearing(spin).fonts(&["Zeta Sans"]);
        let list = window.click_on(FONT);
        at(&list, "×");
        window.click_on("×");
        assert!(window.appearance.custom_fonts.is_empty(), "off the row's list");
        assert_eq!(window.appearance.fonts.ui, None, "it was the family in use: the row goes back to Default");
        let list = window.step(vec![]);
        assert!(!painted(&list, "Zeta Sans"), "{list:?}");
        assert!((at(&list, CURRENT).center().y - at(&list, "Default").center().y).abs() < 1.0, "Default is the one in use");
        // Still installed and no longer listed: offered again by Add custom font…
        at(&window.click_on("Add custom font…"), "Zeta Sans");
    }

    #[test]
    fn the_removal_button_keeps_the_other_families_and_the_one_in_use() {
        let spin = Appearance { fonts: Fonts { ui: Some("Omega Sans".to_owned()), inspector: None }, custom_fonts: vec!["Zeta Sans".to_owned(), "Omega Sans".to_owned()], ..Appearance::default() };
        let mut window = Window::appearing(spin).fonts(&["Zeta Sans", "Omega Sans"]);
        let list = window.click_on(FONT);
        let (zeta, omega) = (at(&list, "Zeta Sans").center().y, at(&list, "×").center().y);
        assert!((zeta - omega).abs() < 20.0, "the first × belongs to Zeta Sans: {list:?}");
        window.click_on("×");
        assert_eq!(window.appearance.custom_fonts, ["Omega Sans"], "only Zeta Sans went");
        assert_eq!(window.appearance.fonts.ui.as_deref(), Some("Omega Sans"), "the family in use stays");
    }

    #[test]
    fn the_reset_of_a_font_row_keeps_the_added_families() {
        let spin = Appearance { fonts: Fonts { ui: Some("Zeta Sans".to_owned()), inspector: None }, custom_fonts: vec!["Zeta Sans".to_owned()], ..Appearance::default() };
        let mut window = Window::appearing(spin).fonts(&["Zeta Sans"]);
        window.click_on(FONT);
        let list = window.step(ctrl(Key::R));
        assert_eq!(window.appearance.fonts.ui, None, "the row is back to Default");
        assert_eq!(window.appearance.custom_fonts, ["Zeta Sans"], "the added families stay");
        let list = if painted(&list, CURRENT) { list } else { window.step(vec![]) };
        assert!((at(&list, CURRENT).center().y - at(&list, "Default").center().y).abs() < 1.0, "the mark moved to Default");
        at(&list, "Zeta Sans");
        // The row's reset icon keeps them too.
        window.click_on("Zeta Sans");
        assert_eq!(window.appearance.fonts.ui.as_deref(), Some("Zeta Sans"));
        window.back();
        window.click_on(RESET);
        assert_eq!(window.appearance.fonts.ui, None, "the reset icon puts Default back");
        assert_eq!(window.appearance.custom_fonts, ["Zeta Sans"], "and keeps the added families");
    }

    #[test]
    fn a_font_list_says_so_while_the_scan_runs_and_keeps_the_families_for_the_session() {
        let curated = curated(true);
        let mut window = Window::appearing(Appearance::default());
        let (sender, receiver) = std::sync::mpsc::channel();
        window.options.catalogue = Catalogue::Loading(receiver);
        let list = window.click_on(FONT);
        at(&list, "Loading fonts…");
        assert!(!painted(&list, curated[0]), "nothing is listed yet");
        assert!(painted(&list, "Default"), "egui's own font is always there");
        at(&list, "Add custom font…");
        sender.send(vec![curated[0].to_owned()]).unwrap();
        let list = window.step(vec![]);
        at(&list, curated[0]);
        assert!(!painted(&list, "Loading fonts…"), "the scan landed");
        // Closing the window keeps the families: no second scan.
        window.back();
        window.step(key(Key::Escape));
        assert!(!window.options.is_open());
        window.options.open();
        window.step(vec![]);
        window.step(vec![]);
        let list = window.click_on(FONT);
        at(&list, curated[0]);
        assert!(!painted(&list, "Loading fonts…"), "the families were cached for the session");
    }

    #[test]
    fn the_inspector_font_size_stepper_steps_within_its_own_range() {
        let mut window = Window::appearing(Appearance::default());
        let texts = window.step(vec![]);
        at(&texts, "13");
        stepper(&mut window, 1, "+");
        assert_eq!(window.appearance.inspector_font_size, DEFAULT_INSPECTOR_FONT_SIZE + 1);
        assert_eq!(window.appearance.font_size, DEFAULT_FONT_SIZE, "the UI's own size is left alone");
        let texts = window.step(vec![]);
        assert_eq!(texts.iter().filter(|(text, _)| text == "14").count(), 1, "the stepper shows the size it set");
        assert!(painted(&texts, RESET), "off its default, the row can be reset");
        for _ in 0..20 {
            stepper(&mut window, 1, "+");
        }
        assert_eq!(window.appearance.inspector_font_size, *INSPECTOR_FONT_SIZES.end(), "the top end holds");
        for _ in 0..30 {
            stepper(&mut window, 1, LESS);
        }
        assert_eq!(window.appearance.inspector_font_size, *INSPECTOR_FONT_SIZES.start(), "the bottom end holds");
        window.click_on(RESET);
        assert_eq!(window.appearance.inspector_font_size, DEFAULT_INSPECTOR_FONT_SIZE);
    }

    #[test]
    fn the_inspector_layout_row_offers_auto_horizontal_and_vertical() {
        let mut window = Window::appearing(Appearance::default());
        at(&window.step(vec![]), "Auto ›");
        let list = window.click_on(INSPECTOR_LAYOUT);
        let tops: Vec<f32> = ["Auto", "Horizontal", "Vertical"].iter().map(|name| at(&list, name).top()).collect();
        assert!(tops.windows(2).all(|w| w[0] < w[1]), "{tops:?}");
        assert!((at(&list, CURRENT).center().y - at(&list, "Auto").center().y).abs() < 1.0, "Auto is the default");
        window.click_on("Vertical");
        assert_eq!(window.appearance.inspector_layout, InspectorLayout::Vertical);
        at(&window.back(), "Vertical ›");
        window.click_on(RESET);
        assert_eq!(window.appearance.inspector_layout, InspectorLayout::Auto);
    }

    #[test]
    fn the_arrows_go_to_the_search_not_a_number_row_while_it_has_text() {
        let mut window = Window::appearing(Appearance::default());
        window.step(vec![Event::Text("font".into())]);
        // The second row the search leaves is Font Size, which holds a number.
        window.step(key(Key::ArrowDown));
        assert_eq!(window.options.picked, 1, "Font Size is picked");
        let caret = |window: &Window| {
            egui::text_edit::TextEditState::load(&window.ctx, field_id()).and_then(|state| state.cursor.char_range()).map(|range| range.primary.index.0)
        };
        assert_eq!(caret(&window), Some(4), "the caret is after what was typed");
        window.step(key(Key::ArrowLeft));
        assert_eq!(caret(&window), Some(3), "left moves the caret, not the number");
        assert_eq!(window.appearance.font_size, DEFAULT_FONT_SIZE, "the Font Size is left alone");
        window.step(key(Key::ArrowRight));
        assert_eq!(caret(&window), Some(4), "right moves it back");
        assert_eq!(window.appearance.font_size, DEFAULT_FONT_SIZE);
        assert_eq!(window.appearance.inspector_font_size, DEFAULT_INSPECTOR_FONT_SIZE);
    }

    #[test]
    fn the_font_size_stepper_steps_within_its_range_and_stops_at_the_ends() {
        let mut window = Window::appearing(Appearance::default());
        let texts = window.click_on("+");
        assert_eq!(window.appearance.font_size, 11);
        assert_eq!(window.ctx.zoom_factor(), 1.1, "the whole interface grew at once");
        assert_eq!(texts.iter().filter(|(t, _)| t == "11").count(), 1, "the stepper shows the size it set");
        assert!(painted(&texts, RESET), "off its default, the row can be reset");
        window.click_on(RESET);
        assert_eq!(window.appearance.font_size, 10, "the reset icon puts the default back");
        window.click_on(LESS);
        assert_eq!(window.appearance.font_size, 9, "one step down from the default");
        let texts = window.click_on("+");
        assert_eq!(window.appearance.font_size, 10);
        assert_eq!(window.ctx.zoom_factor(), 1.0);
        assert!(!painted(&texts, RESET), "back at its default");
        for _ in 0..10 {
            window.click_on("+");
        }
        assert_eq!(window.appearance.font_size, *FONT_SIZES.end());
        window.click_on("+");
        assert_eq!(window.appearance.font_size, *FONT_SIZES.end(), "the top end holds");
        for _ in 0..20 {
            window.click_on(LESS);
        }
        assert_eq!(window.appearance.font_size, *FONT_SIZES.start(), "the bottom end holds");
    }

    #[test]
    fn the_arrows_step_the_picked_number_row_and_leave_the_search_alone_otherwise() {
        let mut window = Window::appearing(Appearance::default());
        // Language is picked: the search field keeps the arrows.
        window.step(key(Key::ArrowRight));
        assert_eq!(window.appearance.font_size, 10, "no number row picked: the arrows are not ours");
        // Picking the Font Size row hands the arrows to its number.
        window.click_on(FONT_SIZE);
        window.step(key(Key::ArrowRight));
        assert_eq!(window.appearance.font_size, 11);
        window.step(key(Key::ArrowLeft));
        assert_eq!(window.appearance.font_size, 10);
        window.click_on(FONT_SIZE);
        for _ in 0..10 {
            window.step(key(Key::ArrowRight));
        }
        assert_eq!(window.appearance.font_size, *FONT_SIZES.end(), "the top end holds");
        // Spacing is a slider, stepped the same way.
        window.click_on(SPACING);
        let texts = window.step(key(Key::ArrowRight));
        assert_eq!(window.appearance.spacing, DEFAULT_SPACING + 1);
        assert_eq!(window.ctx.style_of(egui::Theme::Dark).spacing.item_spacing.y, f32::from(DEFAULT_SPACING + 1) * 0.75, "applied at once");
        assert_eq!(texts.iter().filter(|(t, _)| t == "5").count(), 1, "the slider shows the new spacing");
        // With another row picked, the search field keeps the arrows: its
        // caret moves, so a letter typed after one lands inside the word.
        let mut window = Window::appearing(Appearance::default());
        window.step(vec![Event::Text("colo".into())]);
        let texts = window.step(vec![]);
        assert!(painted(&texts, "Color Scheme"), "'colo' already finds it");
        window.step(key(Key::ArrowLeft));
        window.step(vec![Event::Text("r".into())]);
        let texts = window.step(vec![]);
        assert!(!painted(&texts, "Color Scheme"), "the arrow moved the caret: 'colo' with an r inside is not 'color'");
    }

    #[test]
    fn enter_on_a_number_row_does_nothing() {
        let mut window = Window::appearing(Appearance::default());
        window.click_on(FONT_SIZE);
        window.step(key(Key::Enter));
        let texts = window.step(vec![]);
        assert!(painted(&texts, FONT_SIZE) && painted(&texts, OVERSCROLL), "the rows stay: no list to open");
        assert_eq!(window.appearance.font_size, 10);
    }

    #[test]
    fn the_appearance_switches_flip_the_style_at_once_and_reset() {
        let mut window = Window::appearing(Appearance::default());
        let texts = window.click_on(ANIMATIONS);
        assert!(!window.appearance.animations);
        assert_eq!(window.ctx.style_of(egui::Theme::Dark).animation_time, 0.0, "applied at once");
        assert_eq!(texts.iter().filter(|(t, _)| t == RESET).count(), 1, "the changed row shows the reset");
        window.click_on(RESET);
        assert!(window.appearance.animations);
        assert_eq!(window.ctx.style_of(egui::Theme::Dark).animation_time, egui::Style::default().animation_time);
        window.click_on(ROUND_CORNERS);
        assert!(!window.appearance.round_corners);
        for theme in [egui::Theme::Dark, egui::Theme::Light] {
            assert!(!crate::ui::theme::rounded(&window.ctx.style_of(theme).visuals), "{theme:?}: diagonal corners");
        }
        window.click_on(TOOLTIPS);
        assert!(!window.appearance.tooltips);
        assert!(window.ctx.style_of(egui::Theme::Dark).interaction.tooltip_delay > 1000.0, "no tooltip shows");
    }

    #[test]
    fn a_scheme_change_keeps_the_corners_square_while_round_corners_is_off() {
        let mut window = Window::appearing(Appearance::default());
        window.click_on(ROUND_CORNERS);
        window.click_on("Color Scheme");
        window.click_on("Dracula");
        assert_eq!(window.schemes.scheme, Scheme::Dracula);
        for theme in [egui::Theme::Dark, egui::Theme::Light] {
            let style = window.ctx.style_of(theme);
            assert!(!crate::ui::theme::rounded(&style.visuals), "{theme:?}: the scheme's corners stay square");
            assert_eq!(style.visuals.menu_corner_radius, egui::CornerRadius::ZERO);
        }
        // Turning them back on gives the scheme's own corners back.
        window.back();
        window.click_on(ROUND_CORNERS);
        assert!(crate::ui::theme::rounded(&window.ctx.style_of(egui::Theme::Dark).visuals));
    }

    #[test]
    fn the_search_finds_the_appearance_rows_by_their_names_and_aliases() {
        let rows = |search: &str| {
            let texts = typed(Schemes::default(), search);
            APPEARANCE_ROWS.map(|row| painted(&texts, row))
        };
        let only = |index: usize| {
            let mut shown = [false; 9];
            shown[index] = true;
            shown
        };
        assert_eq!(rows("scale"), only(1), "Font Size: the scale of the whole UI");
        assert_eq!(rows("escala"), only(1));
        assert_eq!(rows("espacio"), only(4), "Spacing, in Spanish");
        assert_eq!(rows("motion"), only(5));
        assert_eq!(rows("animación"), only(5), "Spanish, any case");
        assert_eq!(rows("ESQUINA"), only(6));
        assert_eq!(rows("hover"), only(7));
        assert_eq!(rows("corner"), only(6));
        assert_eq!(rows("sugerencia"), only(7));
        assert_eq!(rows("typeface"), only(0), "Font");
        assert_eq!(rows("disposición"), only(8), "Inspector Layout, in Spanish");
        assert_eq!(rows("tamaño"), [false, true, false, true, false, false, false, false, false], "both sizes, in Spanish");
    }

    #[test]
    fn the_behavior_rows_follow_the_color_schemes_with_their_values() {
        let mut window = Window::opened(Behavior::default());
        let texts = window.step(vec![]);
        for text in [
            OVERSCROLL,
            "Allows scrolling past the last item for extra space.",
            REVERSE,
            "Reverses the scroll direction in scrollable views.",
            CHAR_KEY,
            "Determines the action when you press raw character keys without modifiers.",
            "Type In Filter ›",
            STARTUP,
            "Previous session or location to load on startup.",
            "Last Session ›",
            NEW_TAB,
            "Location to open in a new tab.",
            "Current ›",
        ] {
            at(&texts, text);
        }
        let tops: Vec<f32> = ["Color Scheme", OVERSCROLL, REVERSE, CHAR_KEY, STARTUP, NEW_TAB].iter().map(|t| at(&texts, t).top()).collect();
        assert!(tops.windows(2).all(|w| w[0] < w[1]), "in this order, after the schemes: {tops:?}");
        assert!(!painted(&texts, RESET), "all at their defaults");
    }

    const LANGUAGE: &str = "Language";

    #[test]
    fn the_language_row_comes_first_and_offers_the_system_english_and_spanish() {
        let mut window = Window::opened(Behavior::default());
        let rows = window.step(vec![]);
        for text in [LANGUAGE, "The language of the interface: the system's, or one chosen.", "System ›"] {
            at(&rows, text);
        }
        assert!(at(&rows, LANGUAGE).top() < at(&rows, SYSTEM).top(), "before the color schemes");
        let list = window.click_on(LANGUAGE);
        let tops: Vec<f32> = ["System", "English", "Español"].iter().map(|n| at(&list, n).top()).collect();
        assert!(tops.windows(2).all(|w| w[0] < w[1]), "{tops:?}");
        assert!((at(&list, CURRENT).center().y - at(&list, "System").center().y).abs() < 1.0, "the default is marked");
    }

    #[test]
    fn choosing_spanish_redraws_the_window_in_spanish_at_once_and_english_puts_it_back() {
        let mut window = Window::opened(Behavior::default());
        window.click_on(LANGUAGE);
        let list = window.click_on("Español");
        assert_eq!(window.behavior.language, Language::Spanish);
        assert_eq!(crate::i18n::current(), crate::i18n::Lang::Es);
        assert!(painted(&list, "Idioma") && painted(&list, "Sistema"), "the list itself, in Spanish: {list:?}");
        let rows = window.back();
        for text in [
            "Idioma",
            "Español ›",
            "Esquema de color",
            "Acción de las teclas de caracteres",
            "Arriba Abajo para moverse · Intro para usar · Ctrl+R para restablecer · Escape para cerrar",
        ] {
            at(&rows, text);
        }
        assert!(!painted(&rows, SYSTEM) && !painted(&rows, LANGUAGE), "no English left on the rows");
        assert_eq!(window.schemes, Schemes::default(), "the rest is left alone");
        assert_eq!(window.behavior, Behavior { language: Language::Spanish, ..Behavior::default() });
        window.click_on("Idioma");
        window.click_on("English");
        let rows = window.back();
        assert_eq!(crate::i18n::current(), crate::i18n::Lang::En);
        assert!(painted(&rows, LANGUAGE) && painted(&rows, "English ›") && painted(&rows, footer_text()));
    }

    #[test]
    fn the_search_finds_the_language_row_in_english_and_in_spanish() {
        for search in ["language", "idioma", "ESPAÑOL", "spanish"] {
            let mut window = Window::opened(Behavior::default());
            window.step(vec![Event::Text(search.into())]);
            let rows = window.step(vec![]);
            assert!(painted(&rows, LANGUAGE) && !painted(&rows, SYSTEM), "{search}");
        }
    }

    #[test]
    fn in_spanish_the_search_finds_rows_by_their_spanish_names() {
        crate::i18n::set(crate::i18n::Lang::Es);
        let mut window = Window::opened(Behavior::default());
        window.step(vec![Event::Text("pestaña".into())]);
        let rows = window.step(vec![]);
        crate::i18n::set(crate::i18n::Lang::En);
        assert!(painted(&rows, "Mostrar en pestaña nueva") && !painted(&rows, "Idioma"), "{rows:?}");
    }

    #[test]
    fn show_file_extension_is_on_by_default_and_flips_and_resets() {
        assert!(Behavior::default().show_extensions, "on by default");
        let mut window = Window::opened(Behavior::default());
        window.click_on(EXTENSIONS);
        assert!(!window.behavior.show_extensions, "the switch hides them");
        let rows = window.click_on(RESET);
        assert!(window.behavior.show_extensions && !painted(&rows, RESET), "and the reset shows them again");
    }

    #[test]
    fn show_system_files_is_off_by_default_and_flips_and_resets_on_windows() {
        assert!(!Behavior::default().show_system, "off by default");
        let rows = listed(&Prefs::default(), "", true);
        let extensions = rows.iter().position(|&o| o == Opt::Extensions).expect("Show File Extension");
        assert_eq!(rows.get(extensions + 1), Some(&Opt::SystemFiles), "right after Show File Extension");
        let mut window = Window::on(Behavior::default(), true);
        // Its own row alone, in view: the last row of the window is past the fold.
        window.step(vec![Event::Text("system files".into())]);
        let shown = window.step(vec![]);
        at(&shown, SYSTEM_FILES);
        at(&shown, "Toggle the visibility of system files.");
        window.click_on(SYSTEM_FILES);
        assert!(window.behavior.show_system, "the switch shows them");
        let rows = window.click_on(RESET);
        assert!(!window.behavior.show_system && !painted(&rows, RESET), "and the reset hides them again");
    }

    #[test]
    fn show_system_files_is_no_row_elsewhere() {
        let mut window = Window::opened(Behavior::default());
        let rows = window.step(vec![]);
        assert!(!painted(&rows, SYSTEM_FILES), "Windows only");
        assert!(!painted(&rows, "Toggle the visibility of system files."));
        window.step(vec![Event::Text("system".into())]);
        let rows = window.step(vec![]);
        assert!(!painted(&rows, SYSTEM_FILES), "nor found by its aliases");
        assert!(painted(&rows, "System Light / Dark Scheme"), "the other system row stays");
    }

    #[test]
    fn the_search_finds_show_system_files_by_its_name_and_aliases_on_windows() {
        for search in ["system", "protected", "os", "windows", "sistema", "protegido"] {
            let mut window = Window::on(Behavior::default(), true);
            window.step(vec![Event::Text(search.into())]);
            let rows = window.step(vec![]);
            assert!(painted(&rows, SYSTEM_FILES), "{search}");
        }
    }

    #[test]
    fn check_for_updates_on_startup_is_off_by_default_and_flips_and_resets_but_not_on_windows() {
        const ROW: &str = "Check for updates on startup";
        const ABOUT: &str = "Asks GitHub once when Lumen starts whether there is a newer version.";
        assert!(!Behavior::default().check_updates, "off by default");
        for search in ["update", "version", "actualizaciones"] {
            let mut window = Window::opened(Behavior::default());
            window.step(vec![Event::Text(search.into())]);
            let rows = window.step(vec![]);
            assert!(painted(&rows, ROW), "{search}");
            let mut windows = Window::on(Behavior::default(), true);
            windows.step(vec![Event::Text(search.into())]);
            let rows = windows.step(vec![]);
            assert!(!painted(&rows, ROW), "{search}: Linux only");
        }
        let mut window = Window::opened(Behavior::default());
        window.step(vec![Event::Text("for updates".into())]);
        let shown = window.step(vec![]);
        at(&shown, ROW);
        at(&shown, ABOUT);
        window.click_on(ROW);
        assert!(window.behavior.check_updates);
        let rows = window.click_on(RESET);
        assert!(!window.behavior.check_updates && !painted(&rows, RESET));
    }

    #[test]
    fn the_scroll_switches_flip_and_reset() {
        let mut window = Window::opened(Behavior::default());
        window.click_on(OVERSCROLL);
        assert!(window.behavior.overscroll && !window.behavior.reverse_scroll);
        let rows = window.click_on(REVERSE);
        assert!(window.behavior.overscroll && window.behavior.reverse_scroll);
        assert_eq!(rows.iter().filter(|(t, _)| t == RESET).count(), 2, "both changed rows can be reset");
        window.click_on(OVERSCROLL);
        assert!(!window.behavior.overscroll && window.behavior.reverse_scroll, "a second use flips it back");
        let rows = window.click_on(RESET);
        assert_eq!(window.behavior, Behavior::default());
        assert!(!painted(&rows, RESET));
        assert_eq!(window.schemes, Schemes::default(), "the schemes are left alone");
    }

    #[test]
    fn the_path_switches_start_on_flip_and_reset() {
        let mut window = Window::opened(Behavior::default());
        assert!(window.behavior.compact_paths && window.behavior.path_breadcrumbs, "both start on");
        window.click_on("Display Compact Paths");
        assert!(!window.behavior.compact_paths && window.behavior.path_breadcrumbs);
        let rows = window.click_on("Display Path Breadcrumbs");
        assert!(!window.behavior.compact_paths && !window.behavior.path_breadcrumbs);
        assert!(painted(&rows, "Trim paths from the first recognized folder."));
        assert!(painted(&rows, "Show previously visited subfolders in the address bar."));
        assert_eq!(rows.iter().filter(|(t, _)| t == RESET).count(), 2, "both changed rows can be reset");
        window.click_on(RESET);
        let rows = window.click_on(RESET);
        assert_eq!(window.behavior, Behavior::default());
        assert!(!painted(&rows, RESET));
        for search in ["path", "ruta", "breadcrumb", "migas"] {
            assert!(listed(&Prefs::default(), search, false).contains(&Opt::Breadcrumbs), "{search}");
        }
        for search in ["compact", "compacta"] {
            assert!(listed(&Prefs::default(), search, false).contains(&Opt::CompactPaths), "{search}");
        }
    }

    #[test]
    fn character_key_action_offers_three_values() {
        let mut window = Window::opened(Behavior::default());
        let list = window.click_on(CHAR_KEY);
        let names = ["Trigger Hotkey", "Type In Filter", "Select Typed Item"];
        let tops: Vec<f32> = names.iter().map(|n| at(&list, n).top()).collect();
        assert!(tops.windows(2).all(|w| w[0] < w[1]), "{tops:?}");
        assert!((at(&list, CURRENT).center().y - at(&list, "Type In Filter").center().y).abs() < 1.0, "the default is marked");
        window.click_on("Select Typed Item");
        assert_eq!(window.behavior.char_key, CharKey::SelectTypedItem);
        let rows = window.back();
        at(&rows, "Select Typed Item ›");
        window.click_on(RESET);
        assert_eq!(window.behavior.char_key, CharKey::TypeInFilter);
    }

    fn ctrl(key: Key) -> Vec<Event> {
        vec![
            Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::COMMAND },
            Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::COMMAND },
        ]
    }

    /// Up or Down until `row` is picked: the rows in order, from the first.
    fn pick(window: &mut Window, row: Opt) {
        let prefs = Prefs { schemes: window.schemes, appearance: window.appearance.clone(), behavior: window.behavior.clone() };
        let index = listed(&prefs, "", window.windows).iter().position(|&o| o == row).unwrap();
        for _ in 0..index {
            window.step(key(Key::ArrowDown));
        }
    }

    #[test]
    fn ctrl_r_resets_the_picked_row_only() {
        let changed = Behavior { overscroll: true, reverse_scroll: true, char_key: CharKey::SelectTypedItem, ..Behavior::default() };
        let mut window = Window::opened(changed);
        pick(&mut window, Opt::ReverseScroll);
        let rows = window.step(ctrl(Key::R));
        assert!(!window.behavior.reverse_scroll, "the picked row is back at its default");
        assert!(window.behavior.overscroll && window.behavior.char_key == CharKey::SelectTypedItem, "the others are kept");
        assert!(window.options.is_open(), "the window stays");
        assert_eq!(window.options.picked, listed(&Prefs::default(), "", false).iter().position(|&o| o == Opt::ReverseScroll).unwrap(), "the pick stays");
        assert_eq!(rows.iter().filter(|(t, _)| t == RESET).count(), 2, "{rows:?}");
        window.step(ctrl(Key::R));
        assert!(!window.behavior.reverse_scroll && window.behavior.overscroll, "on a row at its default it changes nothing");
        assert_eq!(window.schemes, Schemes::default());
    }

    #[test]
    fn ctrl_r_in_a_list_resets_its_option_and_moves_the_mark() {
        let mut window = Window::opened(Behavior { char_key: CharKey::SelectTypedItem, ..Behavior::default() });
        window.click_on(CHAR_KEY);
        let list = window.step(ctrl(Key::R));
        assert_eq!(window.behavior.char_key, CharKey::TypeInFilter);
        let list = if painted(&list, CURRENT) { list } else { window.step(vec![]) };
        assert!((at(&list, CURRENT).center().y - at(&list, "Type In Filter").center().y).abs() < 1.0, "the default is marked");
        assert!(painted(&list, "Select Typed Item"), "still in the list");
    }

    #[test]
    fn ctrl_r_with_text_in_the_search_types_nothing() {
        let mut window = Window::opened(Behavior { overscroll: true, ..Behavior::default() });
        window.step(vec![Event::Text("scroll".into())]);
        window.step(ctrl(Key::R));
        assert_eq!(window.options.search, "scroll");
        assert!(!window.behavior.overscroll, "Scroll Beyond Last Item is the first row shown");
    }

    #[test]
    fn new_tab_show_offers_root_home_and_current() {
        let mut window = Window::opened(Behavior::default());
        let list = window.click_on(NEW_TAB);
        let tops: Vec<f32> = ["Root", "Home", "Current"].iter().map(|n| at(&list, n).top()).collect();
        assert!(tops.windows(2).all(|w| w[0] < w[1]), "{tops:?}");
        window.click_on("Root");
        assert_eq!(window.behavior.new_tab, NewTab::Root);
        // Enter on Home (one down from Root) chooses it too.
        window.step(key(Key::ArrowDown));
        window.step(key(Key::Enter));
        assert_eq!(window.behavior.new_tab, NewTab::Home);
        at(&window.back(), "Home ›");
    }

    #[test]
    fn load_on_startup_offers_the_last_session_home_and_the_current_folder() {
        let mut window = Window::opened(Behavior::default());
        let list = window.click_on(STARTUP);
        for name in ["Last Session", "Home", "Folder: /srv/work"] {
            at(&list, name);
        }
        window.click_on("Folder: /srv/work");
        assert_eq!(window.behavior.startup, Startup::Folder("/srv/work".into()));
        at(&window.back(), "work ›");
        // From another folder, the chosen one stays offered (and marked) next to it.
        window.here = "/home/u/Music".into();
        let list = window.click_on(STARTUP);
        at(&list, "Folder: /home/u/Music");
        assert!((at(&list, CURRENT).center().y - at(&list, "Folder: /srv/work").center().y).abs() < 1.0, "the chosen folder is marked");
        window.click_on("Home");
        assert_eq!(window.behavior.startup, Startup::Home);
        window.back();
        window.click_on(RESET);
        assert_eq!(window.behavior.startup, Startup::LastSession);
    }

    #[test]
    fn the_search_finds_the_behavior_rows_by_their_aliases() {
        let shown = |search: &str| {
            let mut window = Window::opened(Behavior::default());
            window.step(vec![Event::Text(search.into())]);
            let texts = window.step(vec![]);
            [OVERSCROLL, REVERSE, CHAR_KEY, STARTUP, NEW_TAB, SYSTEM].map(|row| painted(&texts, row))
        };
        assert_eq!(shown("scroll"), [true, true, false, false, false, false]);
        assert_eq!(shown("wheel"), [false, true, false, false, false, false]);
        assert_eq!(shown("letter"), [false, false, true, false, false, false]);
        assert_eq!(shown("session"), [false, false, false, true, false, false]);
        assert_eq!(shown("tab"), [false, false, false, false, true, false]);
    }

    #[test]
    fn enter_uses_the_first_row_the_search_left() {
        let (ctx, mut options, mut schemes) = opened(Schemes::default());
        step(&ctx, &mut options, &mut schemes, vec![Event::Text("palette".into())]);
        let list = step(&ctx, &mut options, &mut schemes, key(Key::Enter));
        assert!(painted(&list, "Dracula"), "Color Scheme was the only row");
        assert!(!schemes.follow_system);
    }

    #[test]
    fn it_uses_up_the_keys_it_reads_and_reads_none_while_closed() {
        let (ctx, mut options, mut schemes) = opened(Schemes::default());
        let mut left = Vec::new();
        let events = [Key::Escape, Key::ArrowDown, Key::ArrowUp, Key::Enter].into_iter().flat_map(key).collect();
        run_on(&ctx, SCREEN, events, |ui| {
            options.show(ui.ctx(), &mut schemes, &mut Appearance::default(), &mut Behavior::default(), Path::new("/"), false);
            left = [Key::Escape, Key::ArrowDown, Key::ArrowUp, Key::Enter].map(|k| ui.ctx().input(|i| i.key_pressed(k))).to_vec();
        });
        assert_eq!(left, [false; 4], "left for no one else");
        assert!(!options.is_open());
        let events = [Key::Escape, Key::ArrowDown].into_iter().flat_map(key).collect();
        run_on(&ctx, SCREEN, events, |ui| {
            options.show(ui.ctx(), &mut schemes, &mut Appearance::default(), &mut Behavior::default(), Path::new("/"), false);
            left = [Key::Escape, Key::ArrowDown].map(|k| ui.ctx().input(|i| i.key_pressed(k))).to_vec();
        });
        assert_eq!(left, [true; 2], "closed, it takes nothing");
    }


    #[test]
    fn each_number_row_keeps_its_own_range_control_and_ends() {
        use crate::appearance::{DEFAULT_FONT_SIZE, INSPECTOR_FONT_SIZES};
        let prefs = Prefs::default();
        let (size, inspector, spacing) = (Opt::FontSize.number(&prefs).unwrap(), Opt::InspectorFontSize.number(&prefs).unwrap(), Opt::Spacing.number(&prefs).unwrap());
        assert_eq!((size.range, size.control), (FONT_SIZES, Control::Stepper));
        assert_eq!((inspector.range, inspector.control), (INSPECTOR_FONT_SIZES, Control::Stepper));
        assert_eq!((spacing.range, spacing.control), (SPACINGS, Control::Slider));
        for row in [Opt::Font, Opt::InspectorFont, Opt::Animations, Opt::Tooltips, Opt::InspectorLayout] {
            assert!(row.number(&prefs).is_none(), "{row:?} holds no number");
        }
        let mut prefs = Prefs::default();
        Opt::InspectorFontSize.set_number(&mut prefs, 200);
        assert_eq!((prefs.appearance.inspector_font_size, prefs.appearance.font_size), (*INSPECTOR_FONT_SIZES.end(), DEFAULT_FONT_SIZE), "only the row's own range holds it");
        Opt::FontSize.set_number(&mut prefs, 200);
        assert_eq!(prefs.appearance.font_size, *FONT_SIZES.end());
        Opt::Spacing.set_number(&mut prefs, 200);
        assert_eq!(prefs.appearance.spacing, *SPACINGS.end());
        let before = prefs.clone();
        Opt::Animations.set_number(&mut prefs, 5);
        Opt::Animations.step(&mut prefs, true);
        assert!(prefs == before);
    }

    #[test]
    fn the_arrows_step_a_number_row_only_while_the_search_is_empty() {
        use crate::appearance::DEFAULT_FONT_SIZE;
        let mut window = Window::appearing(Appearance::default());
        pick(&mut window, Opt::FontSize);
        window.step(key(Key::ArrowRight));
        assert_eq!(window.appearance.font_size, DEFAULT_FONT_SIZE + 1);
        window.step(key(Key::ArrowLeft));
        assert_eq!(window.appearance.font_size, DEFAULT_FONT_SIZE);
        let mut window = Window::appearing(Appearance::default());
        window.step(vec![Event::Text("font".into())]);
        pick(&mut window, Opt::FontSize);
        let caret = |w: &Window| egui::text_edit::TextEditState::load(&w.ctx, field_id()).and_then(|s| s.cursor.char_range()).map(|r| r.primary.index.0);
        let end = caret(&window);
        window.step(key(Key::ArrowLeft));
        assert_eq!(caret(&window), end.map(|i| i - 1), "the caret keeps left");
        assert_eq!(window.appearance.font_size, DEFAULT_FONT_SIZE, "the number is left alone");
    }

    const CREATE: &str = "Create a theme…";
    const OPEN_FOLDER: &str = "Open themes folder";
    const OCEAN: &str = "background = #101418\ntext = #c8ccd4\naccent = #3b82c4\n";

    /// A themes folder of the test's own, removed when the test ends.
    struct Themes(std::path::PathBuf);

    impl Themes {
        fn new(name: &str) -> Self {
            Self(crate::fs::ops::tests::fresh_fixture(&format!("options-themes-{name}")).join("themes"))
        }

        fn write(&self, file: &str, text: &str) {
            std::fs::create_dir_all(&self.0).unwrap();
            std::fs::write(self.0.join(file), text).unwrap();
        }

        fn open(&self) {
            user_themes::open(self.0.clone());
        }
    }

    impl Drop for Themes {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(self.0.parent().unwrap());
        }
    }

    fn mine(name: &str) -> Scheme {
        Scheme::named(name).unwrap()
    }

    /// Whether the "•" is on the line of `text`.
    fn marked(texts: &Texts, text: &str) -> bool {
        texts.iter().any(|(t, r)| t == CURRENT && (r.center().y - at(texts, text).center().y).abs() < 1.0)
    }

    fn shows_scheme(window: &Window, scheme: Scheme) {
        for theme in [egui::Theme::Dark, egui::Theme::Light] {
            assert_eq!(window.ctx.style_of(theme).visuals, scheme.visuals(theme), "{scheme:?} applied to {theme:?}");
        }
    }

    #[test]
    fn the_scheme_list_shows_the_users_themes_after_the_built_ins_and_a_click_applies_one_at_once() {
        let themes = Themes::new("click");
        themes.write("1.txt", &format!("name = Beta\n{OCEAN}"));
        themes.write("2.txt", &format!("name = Alpha\n{OCEAN}"));
        themes.open();
        let mut window = Window::opened(Behavior::default());
        let list = window.click_on("Color Scheme");
        let lines: Vec<&str> = Scheme::ALL.iter().map(|s| s.name()).chain(["Alpha", "Beta", CREATE, OPEN_FOLDER]).collect();
        let tops: Vec<f32> = lines.iter().map(|t| at(&list, t).top()).collect();
        assert!(tops.windows(2).all(|w| w[0] < w[1]), "built-ins, then the user's by name, then the actions: {tops:?}");
        assert!(marked(&list, "Lumen"));
        let list = window.click_on("Beta");
        assert_eq!(window.schemes, Schemes { scheme: mine("Beta"), ..Schemes::default() });
        shows_scheme(&window, mine("Beta"));
        assert_eq!(window.ctx.style_of(egui::Theme::Dark).visuals.panel_fill, egui::Color32::from_rgb(0x10, 0x14, 0x18));
        assert!(marked(&list, "Beta"), "the one in use is marked");
        assert_eq!(list.iter().filter(|(t, _)| t == CURRENT).count(), 1);
        assert!(window.options.is_open());
        assert_eq!(window.options.take_folder_request(), None);
        at(&window.back(), "Beta ›");
    }

    #[test]
    fn the_arrows_and_enter_choose_a_users_theme() {
        let themes = Themes::new("keys");
        themes.write("1.txt", &format!("name = Alpha\n{OCEAN}"));
        themes.write("2.txt", &format!("name = Beta\n{OCEAN}"));
        themes.open();
        let mut window = Window::opened(Behavior::default());
        window.click_on("Color Scheme");
        // Opens picked on Lumen; Beta is the last theme.
        let beta = Scheme::ALL.len() + 1;
        for _ in window.options.picked..beta {
            window.step(key(Key::ArrowDown));
        }
        window.step(key(Key::Enter));
        assert_eq!(window.schemes.scheme, mine("Beta"));
        shows_scheme(&window, mine("Beta"));
        assert!(marked(&window.step(vec![]), "Beta"));
        // Past the two action lines the pick wraps round to the first scheme.
        for _ in 0..3 {
            window.step(key(Key::ArrowDown));
        }
        window.step(key(Key::Enter));
        assert_eq!(window.schemes.scheme, Scheme::ALL[0]);
    }

    #[test]
    fn without_a_themes_folder_the_scheme_list_has_no_action_lines() {
        let mut window = Window::opened(Behavior::default());
        let list = window.click_on("Color Scheme");
        at(&list, "Aurora");
        assert!(!painted(&list, CREATE) && !painted(&list, OPEN_FOLDER), "{list:?}");
        assert_eq!(window.options.count(&Prefs::default(), Path::new("/")), Scheme::ALL.len());
    }

    fn background_line(visuals: &egui::Visuals) -> String {
        let c = visuals.panel_fill;
        format!("background = #{:02x}{:02x}{:02x}", c.r(), c.g(), c.b())
    }

    #[test]
    fn create_a_theme_starts_from_the_rows_scheme_chooses_it_there_and_closes_asking_for_the_folder() {
        let themes = Themes::new("create");
        themes.open();
        // Lumen follows the system theme, so each row starts from its own colors.
        let cases = [
            (false, "Color Scheme", egui::Theme::Dark, "My theme", "my-theme.txt"),
            (true, "Light Color Scheme", egui::Theme::Light, "My theme 2", "my-theme-2.txt"),
            (true, "Dark Color Scheme", egui::Theme::Dark, "My theme 3", "my-theme-3.txt"),
        ];
        for (follow_system, row, theme, name, file) in cases {
            let mut window = Window::opened(Behavior::default());
            window.schemes.follow_system = follow_system;
            window.step(vec![]);
            window.click_on(row);
            let after = window.click_on(CREATE);
            assert!(!window.options.is_open(), "{row}: closed");
            assert!(!painted(&after, footer_text()));
            let request = window.options.take_folder_request();
            assert_eq!(request, Some(FolderRequest { folder: themes.0.clone(), file: Some(themes.0.join(file)) }), "{row}");
            assert_eq!(window.options.take_folder_request(), None, "asked once");
            let mut expected = Schemes { follow_system, ..Schemes::default() };
            *match row {
                "Color Scheme" => &mut expected.scheme,
                "Light Color Scheme" => &mut expected.light,
                _ => &mut expected.dark,
            } = mine(name);
            assert_eq!(window.schemes, expected, "{row}: chosen in that row only");
            assert_eq!(window.ctx.style_of(theme).visuals, mine(name).visuals(theme), "{row}: applied");
            let text = std::fs::read_to_string(themes.0.join(file)).unwrap();
            let base = background_line(&Scheme::Lumen.visuals(theme));
            assert!(text.lines().any(|line| line == base), "{row}: {base:?} in {text}");
        }
    }

    #[test]
    fn enter_on_create_a_theme_does_the_same() {
        let themes = Themes::new("create-keys");
        themes.open();
        let mut window = Window::opened(Behavior::default());
        window.click_on("Color Scheme");
        for _ in window.options.picked..Scheme::ALL.len() {
            window.step(key(Key::ArrowDown));
        }
        let after = window.step(key(Key::Enter));
        assert!(!window.options.is_open());
        assert!(!painted(&after, CREATE) && !painted(&after, footer_text()), "nothing of the window on that frame: {after:?}");
        assert_eq!(window.schemes.scheme, mine("My theme"));
        assert!(themes.0.join("my-theme.txt").is_file());
        assert!(window.options.take_folder_request().is_some());
    }

    #[test]
    fn a_theme_action_that_fails_says_why_keeps_the_window_and_changes_nothing() {
        let themes = Themes::new("fail");
        std::fs::write(&themes.0, "not a folder").unwrap();
        themes.open();
        let said = |list: &Texts, start: &str| list.iter().any(|(t, _)| t.starts_with(start));
        let mut window = Window::opened(Behavior::default());
        window.click_on("Color Scheme");
        window.click_on(CREATE);
        let list = window.step(vec![]);
        assert!(said(&list, "Cannot create the theme: "), "{list:?}");
        assert!(window.options.is_open() && painted(&list, CREATE));
        assert_eq!(window.schemes, Schemes::default());
        assert_eq!(window.options.take_folder_request(), None);
        window.click_on(OPEN_FOLDER);
        let list = window.step(vec![]);
        assert!(said(&list, "Cannot open the themes folder: "), "{list:?}");
        assert!(!said(&list, "Cannot create the theme: "), "only the last failure");
        assert!(window.options.is_open());
        assert_eq!(window.options.take_folder_request(), None);
        assert_eq!(std::fs::read_to_string(&themes.0).unwrap(), "not a folder");
        window.back();
        assert!(!said(&window.click_on("Color Scheme"), "Cannot open"), "gone once the list is left");
    }

    #[test]
    fn open_themes_folder_makes_the_folder_and_asks_for_it_without_a_file() {
        let themes = Themes::new("open");
        themes.open();
        let mut window = Window::opened(Behavior::default());
        window.click_on("Color Scheme");
        window.click_on(OPEN_FOLDER);
        assert!(themes.0.is_dir());
        assert!(!window.options.is_open());
        assert_eq!(window.options.take_folder_request(), Some(FolderRequest { folder: themes.0.clone(), file: None }));
        assert_eq!(window.schemes, Schemes::default());
        assert_eq!(std::fs::read_dir(&themes.0).unwrap().count(), 0, "no file made");
    }

    #[test]
    fn the_scheme_lists_alone_show_the_notes_and_say_a_chosen_themes_file_is_not_there() {
        let themes = Themes::new("notes");
        themes.write("bad.txt", "text = #fff\n");
        themes.write("odd.txt", &format!("name = Odd\n{OCEAN}sparkle = 1\n"));
        themes.open();
        let notes = user_themes::notes();
        assert_eq!(notes.len(), 2);
        let missing = "Gone: no file in the themes folder can be used for it, so Lumen's colors show";
        let mut window = Window::opened(Behavior::default());
        // No fade: the words are read at full strength.
        window.ctx.all_styles_mut(|s| s.animation_time = 0.0);
        window.schemes = Schemes { scheme: mine("Gone"), light: mine("Odd"), ..Schemes::default() };
        let rows = window.step(vec![]);
        assert!(painted(&rows, "Gone ›"), "the row keeps the name");
        assert!(!painted(&rows, missing) && !notes.iter().any(|n| painted(&rows, n)), "not on the rows: {rows:?}");
        let list = window.click_on("Color Scheme");
        let after = at(&list, OPEN_FOLDER).bottom();
        for line in notes.iter().map(String::as_str).chain([missing]) {
            assert!(at(&list, line).top() >= after - 1.0, "{line:?} after the lines");
        }
        assert!(!marked(&list, CREATE) && !marked(&list, OPEN_FOLDER));
        let (_, shapes) = run_on(&window.ctx, SCREEN, vec![], |ui| window.options.show(ui.ctx(), &mut window.schemes, &mut window.appearance, &mut window.behavior, &window.here, false));
        let inks = fills_and_inks(&shapes).1;
        let warning = window.ctx.style_of(egui::Theme::Dark).visuals.warn_fg_color;
        for line in &notes {
            assert_eq!(inks.iter().find(|(t, _)| t == line).map(|(_, c)| *c), Some(warning), "{line:?}");
        }
        window.back();
        let other = window.click_on("Language");
        assert!(!painted(&other, missing) && !notes.iter().any(|n| painted(&other, n)) && !painted(&other, CREATE), "{other:?}");
        // With the system switch on, only the row whose theme is gone says so.
        window.back();
        window.schemes.follow_system = true;
        window.schemes.dark = mine("Gone");
        window.step(vec![]);
        assert!(!painted(&window.click_on("Light Color Scheme"), missing), "Odd is there");
        window.back();
        at(&window.click_on("Dark Color Scheme"), missing);
        // One whose file is there but broken is told in words that hold too.
        window.back();
        window.schemes.dark = mine("bad");
        window.step(vec![]);
        at(&window.click_on("Dark Color Scheme"), "bad: no file in the themes folder can be used for it, so Lumen's colors show");
    }

    #[test]
    fn a_long_scheme_list_scrolls_and_the_arrows_bring_the_picked_line_into_view() {
        let themes = Themes::new("long");
        for index in 0..30 {
            themes.write(&format!("{index:02}.txt"), &format!("name = Theme {index:02}\n{OCEAN}"));
        }
        themes.open();
        let mut window = Window::opened(Behavior::default());
        window.screen = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(800.0, 400.0));
        window.step(vec![]);
        let list = window.click_on("Color Scheme");
        assert!(!painted(&list, OPEN_FOLDER) && !painted(&list, "Theme 29"), "past the fold");
        at(&list, footer_text());
        let last = Scheme::ALL.len() + 30 + 1;
        for _ in window.options.picked..last {
            window.step(key(Key::ArrowDown));
        }
        for _ in 0..5 {
            window.step(vec![]);
        }
        let list = window.step(vec![]);
        at(&list, OPEN_FOLDER);
        assert!(!painted(&list, "Lumen"), "scrolled");
        at(&list, footer_text());
    }

    #[test]
    fn the_reset_icon_of_a_row_with_a_users_theme_puts_lumen_back() {
        let themes = Themes::new("reset");
        themes.write("ocean.txt", OCEAN);
        themes.open();
        let mut window = Window::opened(Behavior::default());
        window.click_on("Color Scheme");
        window.click_on("ocean");
        window.back();
        window.click_on(RESET);
        assert_eq!(window.schemes, Schemes::default());
        shows_scheme(&window, Scheme::Lumen);
    }
}
