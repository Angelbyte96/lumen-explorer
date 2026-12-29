//! The shortcuts that can be rebound, and the `keymap` file beside the settings:
//! one `action = keys` line each, `none` to unbind, `#` comments.

use std::cell::RefCell;
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use eframe::egui::{Key, Modifiers};

use crate::i18n::tr;

/// A larger file is not read.
const LIMIT: u64 = 64 * 1024;

/// Any text may be dropped in the file: no more notes than these.
const NOTES_TOLD: usize = 20;

/// An action whose keys can be changed, in the order they are read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Shortcut {
    Minimize,
    ToggleMaximize,
    FocusPath,
    Options,
    SearchTabs,
    NewFolder,
    ToggleHidden,
    ToggleSubfolders,
    Reload,
    ToggleBookmark,
    ReopenTab,
    NewTab,
    CloseTab,
    ToggleSidePanel,
    AppMenu,
    PreviousTab,
    NextTab,
    Back,
    Forward,
    Up,
    CalculateSize,
    ZoomIn,
    FitColumns,
    Filter,
    ZoomOut,
    ZoomReset,
    SelectAll,
    Properties,
    DeleteForever,
    Menu,
    Trash,
    Rename,
    Copy,
    CopyPath,
    Cut,
    Paste,
}

/// Where an action works.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// Every screen, also while typing.
    Window,
    /// Also while typing in a text field.
    Always,
    /// Anywhere but in a text field.
    App,
    /// Only while the list has the keys.
    List,
}

const fn bare(key: Key) -> Chord {
    Chord { ctrl: false, alt: false, shift: false, key }
}

const fn ctrl(key: Key) -> Chord {
    Chord { ctrl: true, ..bare(key) }
}

const fn alt(key: Key) -> Chord {
    Chord { alt: true, ..bare(key) }
}

const fn shift(key: Key) -> Chord {
    Chord { shift: true, ..bare(key) }
}

const fn ctrl_shift(key: Key) -> Chord {
    Chord { shift: true, ..ctrl(key) }
}

/// Each action's word in the file, its English name, where it works and its keys.
const TABLE: [(Shortcut, &str, &str, Scope, &[Chord]); 36] = {
    use Scope::{Always, App, List, Window};
    use Shortcut as S;
    [
        (S::Minimize, "minimize", "Minimize Window", Window, &[alt(Key::M)]),
        (S::ToggleMaximize, "toggle_maximize", "Toggle Fullscreen", Window, &[bare(Key::F11)]),
        (S::FocusPath, "focus_path", "Go To", Always, &[ctrl(Key::L)]),
        (S::Options, "options", "Options", Always, &[ctrl(Key::Comma)]),
        (S::SearchTabs, "search_tabs", "Search Tabs", Always, &[ctrl_shift(Key::A)]),
        (S::NewFolder, "new_folder", "New Folder", App, &[ctrl_shift(Key::N)]),
        (S::ToggleHidden, "toggle_hidden", "Hidden Files", App, &[ctrl(Key::H)]),
        (S::ToggleSubfolders, "toggle_subfolders", "Toggle Subfolders", App, &[ctrl(Key::E)]),
        (S::Reload, "reload", "Refresh", App, &[bare(Key::F5)]),
        (S::ToggleBookmark, "toggle_bookmark", "Toggle Bookmark", App, &[ctrl(Key::D)]),
        (S::ReopenTab, "reopen_tab", "Reopen Closed Tab", App, &[ctrl_shift(Key::T)]),
        (S::NewTab, "new_tab", "New Tab", App, &[ctrl(Key::T)]),
        (S::CloseTab, "close_tab", "Close Tab", App, &[ctrl(Key::W)]),
        (S::ToggleSidePanel, "toggle_side_panel", "Toggle Side Panel", App, &[ctrl(Key::B)]),
        (S::AppMenu, "app_menu", "App Menu", App, &[bare(Key::F10)]),
        (S::PreviousTab, "previous_tab", "Previous Tab", App, &[ctrl_shift(Key::Tab)]),
        (S::NextTab, "next_tab", "Next Tab", App, &[ctrl(Key::Tab)]),
        (S::Back, "back", "Back", App, &[alt(Key::ArrowLeft)]),
        (S::Forward, "forward", "Forward", App, &[alt(Key::ArrowRight)]),
        (S::Up, "up", "Up to the Parent Folder", App, &[alt(Key::ArrowUp)]),
        (S::CalculateSize, "calculate_size", "Calculate Size", App, &[alt(Key::R)]),
        (S::ZoomIn, "zoom_in", "Zoom In", App, &[ctrl(Key::Plus), ctrl(Key::Equals)]),
        (S::FitColumns, "fit_columns", "Size All Columns To Fit", App, &[ctrl_shift(Key::F)]),
        (S::Filter, "filter", "Filter", App, &[ctrl(Key::F)]),
        (S::ZoomOut, "zoom_out", "Zoom Out", App, &[ctrl(Key::Minus)]),
        (S::ZoomReset, "zoom_reset", "Reset Zoom", App, &[ctrl(Key::Num0)]),
        (S::SelectAll, "select_all", "Select All", List, &[ctrl(Key::A)]),
        (S::Properties, "properties", "Properties", List, &[alt(Key::Enter)]),
        (S::DeleteForever, "delete_forever", "Delete Permanently", List, &[shift(Key::Delete)]),
        (S::Menu, "menu", "Selection Menu", List, &[shift(Key::F10)]),
        (S::Trash, "trash", "Move to Trash", List, &[bare(Key::Delete)]),
        (S::Rename, "rename", "Rename", List, &[bare(Key::F2)]),
        (S::Copy, "copy", "Copy", List, &[ctrl(Key::C)]),
        (S::CopyPath, "copy_path", "Copy Path", List, &[ctrl_shift(Key::C)]),
        (S::Cut, "cut", "Cut", List, &[ctrl(Key::X)]),
        (S::Paste, "paste", "Paste", List, &[ctrl(Key::V)]),
    ]
};

impl Shortcut {
    pub const ALL: [Shortcut; TABLE.len()] = {
        let mut all = [Shortcut::Minimize; TABLE.len()];
        let mut at = 0;
        while at < TABLE.len() {
            all[at] = TABLE[at].0;
            at += 1;
        }
        all
    };

    /// The file's word for it.
    pub fn id(self) -> &'static str {
        TABLE[self as usize].1
    }

    /// Its name in English, whatever the language shown.
    pub fn english(self) -> &'static str {
        TABLE[self as usize].2
    }

    pub fn scope(self) -> Scope {
        TABLE[self as usize].3
    }

    pub fn defaults(self) -> &'static [Chord] {
        TABLE[self as usize].4
    }

    /// A held key must not run these again and again.
    pub fn first_press_only(self) -> bool {
        self.scope() == Scope::Window || matches!(self, Self::AppMenu | Self::Paste)
    }

    fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.id() == id)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Minimize => tr!("Minimize Window"),
            Self::ToggleMaximize => tr!("Toggle Fullscreen"),
            Self::FocusPath => tr!("Go To"),
            Self::Options => tr!("Options"),
            Self::SearchTabs => tr!("Search Tabs"),
            Self::NewFolder => tr!("New Folder"),
            Self::ToggleHidden => tr!("Hidden Files"),
            Self::ToggleSubfolders => tr!("Toggle Subfolders"),
            Self::Reload => tr!("Refresh"),
            Self::ToggleBookmark => tr!("Toggle Bookmark"),
            Self::ReopenTab => tr!("Reopen Closed Tab"),
            Self::NewTab => tr!("New Tab"),
            Self::CloseTab => tr!("Close Tab"),
            Self::ToggleSidePanel => tr!("Toggle Side Panel"),
            Self::AppMenu => tr!("App Menu"),
            Self::PreviousTab => tr!("Previous Tab"),
            Self::NextTab => tr!("Next Tab"),
            Self::Back => tr!("Back"),
            Self::Forward => tr!("Forward"),
            Self::Up => tr!("Up to the Parent Folder"),
            Self::CalculateSize => tr!("Calculate Size"),
            Self::ZoomIn => tr!("Zoom In"),
            Self::FitColumns => tr!("Size All Columns To Fit"),
            Self::Filter => tr!("Filter"),
            Self::ZoomOut => tr!("Zoom Out"),
            Self::ZoomReset => tr!("Reset Zoom"),
            Self::SelectAll => tr!("Select All"),
            Self::Properties => tr!("Properties"),
            Self::DeleteForever => tr!("Delete Permanently"),
            Self::Menu => tr!("Selection Menu"),
            Self::Trash => tr!("Move to Trash"),
            Self::Rename => tr!("Rename"),
            Self::Copy => tr!("Copy"),
            Self::CopyPath => tr!("Copy Path"),
            Self::Cut => tr!("Cut"),
            Self::Paste => tr!("Paste"),
        }
    }
}

/// A key with the modifiers held with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chord {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub key: Key,
}

/// Why a chord cannot be a shortcut.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    TypesText,
    Navigation,
    Escape,
    Modifier,
    CloseWindow,
    Clipboard,
}

impl Refusal {
    pub fn reason(self) -> &'static str {
        match self {
            Self::TypesText => tr!("a key that types text needs Ctrl or Alt"),
            Self::Navigation => tr!("it is one of the keys that move around"),
            Self::Escape => tr!("Escape always cancels"),
            Self::Modifier => tr!("a modifier key alone is no shortcut"),
            Self::CloseWindow => tr!("it closes the window"),
            Self::Clipboard => tr!("the system’s copy and paste keys are fixed"),
        }
    }
}

fn modifier(word: &str) -> Option<Modifiers> {
    [("ctrl", Modifiers::CTRL), ("control", Modifiers::CTRL), ("alt", Modifiers::ALT), ("shift", Modifiers::SHIFT)]
        .into_iter()
        .find(|(name, _)| word.eq_ignore_ascii_case(name))
        .map(|(_, modifier)| modifier)
}

fn key_named(name: &str) -> Option<Key> {
    Key::from_name(name).or_else(|| Key::ALL.iter().copied().find(|k| k.name().eq_ignore_ascii_case(name)))
}

/// Whether `word` still waits for its key after a `+`.
fn unfinished(word: &str) -> bool {
    word.ends_with('+') && word != "+" && !word.ends_with("++")
}

/// A line's value, one word per chord: spaces around `+` are fine and a comma
/// after a chord is taken off.
fn words(value: &str) -> Vec<String> {
    let mut words: Vec<String> = Vec::new();
    for token in value.split_whitespace() {
        match words.last_mut() {
            Some(last) if unfinished(last) || (token.starts_with('+') && last.rsplit('+').next().and_then(modifier).is_some()) => last.push_str(token),
            _ => words.push(token.to_owned()),
        }
    }
    for word in &mut words {
        // Not the comma that is the key itself, as in `Ctrl+,`.
        if word.strip_suffix(',').is_some_and(|rest| !rest.is_empty() && !unfinished(rest)) {
            word.pop();
        }
    }
    words
}

impl Chord {
    pub fn new(modifiers: Modifiers, key: Key) -> Self {
        Self { ctrl: modifiers.ctrl || modifiers.command, alt: modifiers.alt, shift: modifiers.shift, key }
    }

    /// `Ctrl+Shift+T`, modifiers in any order and case.
    pub fn parse(word: &str) -> Option<Self> {
        let (held, name) = match word.strip_suffix('+') {
            // The last `+` is the key itself: `Ctrl++`.
            Some("") => ("", "+"),
            Some(rest) => (rest.strip_suffix('+')?, "+"),
            None => word.rsplit_once('+').unwrap_or(("", word)),
        };
        let mut modifiers = Modifiers::NONE;
        for part in held.split('+').filter(|_| !held.is_empty()) {
            modifiers |= modifier(part)?;
        }
        Some(Self::new(modifiers, key_named(name)?))
    }

    pub fn refusal(self) -> Option<Refusal> {
        use Key::*;
        let plain = !self.ctrl && !self.alt;
        match self.key {
            Escape => Some(Refusal::Escape),
            ShiftLeft | ShiftRight | ControlLeft | ControlRight | AltLeft | AltRight | SuperLeft | SuperRight => Some(Refusal::Modifier),
            Copy | Cut | Paste => Some(Refusal::Clipboard),
            Insert if self.shift && plain => Some(Refusal::Clipboard),
            F4 if self.alt && !self.ctrl && !self.shift => Some(Refusal::CloseWindow),
            Enter | Space | Tab | Backspace | ArrowUp | ArrowDown | ArrowLeft | ArrowRight | Home | End | PageUp | PageDown if plain => Some(Refusal::Navigation),
            Colon | Comma | Backslash | Slash | Pipe | Questionmark | Exclamationmark | OpenBracket | CloseBracket | OpenCurlyBracket | CloseCurlyBracket | Backtick | Minus | Period | Plus
            | Equals | Semicolon | Quote | IntlBackslash
                if plain =>
            {
                Some(Refusal::TypesText)
            }
            // Letters and digits have one-character names.
            other if plain && other.name().len() == 1 => Some(Refusal::TypesText),
            _ => None,
        }
    }

    /// Chords a text field uses itself: no shortcut takes one while typing.
    pub fn used_by_text_fields(self) -> bool {
        use Key::*;
        match self.key {
            Delete | Insert | Backspace | ArrowUp | ArrowDown | ArrowLeft | ArrowRight | Home | End | PageUp | PageDown => true,
            A | C | X | V | Z | Y if self.ctrl && !self.alt && !self.shift => true,
            Z | V => self.ctrl && self.shift && !self.alt,
            _ => false,
        }
    }

    fn joined(self, name: &str) -> String {
        let held = [(self.ctrl, "Ctrl+"), (self.alt, "Alt+"), (self.shift, "Shift+")];
        held.into_iter().filter_map(|(on, part)| on.then_some(part)).chain([name]).collect()
    }

    /// The one form the file is written in.
    pub fn written(self) -> String {
        self.joined(if self.key == Key::Equals { "=" } else { self.key.name() })
    }

    /// As menus and tooltips write it.
    pub fn shown(self) -> String {
        use Key::*;
        self.joined(match self.key {
            // egui's symbols for these are not what Lumen writes.
            ArrowUp | ArrowDown | ArrowLeft | ArrowRight => self.key.name(),
            Minus => "-",
            other => other.symbol_or_name(),
        })
    }

    fn modifiers(self) -> usize {
        usize::from(self.ctrl) + usize::from(self.alt) + usize::from(self.shift)
    }

    /// Whether `pressed` is this chord, at most with an extra Shift or Alt.
    fn within(self, pressed: Chord) -> bool {
        self.key == pressed.key && self.ctrl == pressed.ctrl && (!self.alt || pressed.alt) && (!self.shift || pressed.shift)
    }
}

/// Every action's keys.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Keymap {
    /// In `Shortcut::ALL`'s order.
    chords: Vec<Vec<Chord>>,
}

impl Default for Keymap {
    fn default() -> Self {
        Self { chords: Shortcut::ALL.map(|s| s.defaults().to_vec()).into() }
    }
}

/// An action's line in the file: its number and its keys, `None` when none of
/// them is good.
type Line = Option<(usize, Option<Vec<Chord>>)>;

/// The action's word and the value of a line that gives an action keys.
fn entry(line: &str) -> Option<(&str, &str)> {
    let line = line.trim();
    if line.starts_with('#') {
        return None;
    }
    line.split_once('=').map(|(id, value)| (id.trim(), value.trim()))
}

/// The line that counts for each action, in `Shortcut::ALL`'s order.
fn parse(text: &str, notes: &mut Vec<Note>) -> Vec<Line> {
    let mut lines: Vec<Line> = vec![None; Shortcut::ALL.len()];
    for (at, line) in text.strip_prefix('\u{feff}').unwrap_or(text).lines().enumerate() {
        let number = at + 1;
        let mut note = |problem| notes.push(Note { line: Some(number), problem });
        let Some((id, value)) = entry(line) else {
            let line = line.trim();
            if !line.is_empty() && !line.starts_with('#') {
                note(Problem::NoEquals);
            }
            continue;
        };
        let Some(shortcut) = Shortcut::from_id(id) else {
            note(Problem::UnknownAction(id.to_owned()));
            continue;
        };
        if lines[shortcut as usize].is_some() {
            note(Problem::GivenAgain(shortcut));
        }
        let chords = if value.eq_ignore_ascii_case("none") {
            Some(Vec::new())
        } else {
            let words = words(value);
            if words.is_empty() {
                note(Problem::NoKeys(shortcut));
            }
            let mut good = Vec::new();
            for word in words {
                match Chord::parse(&word) {
                    None => note(Problem::NotAKey(word)),
                    Some(chord) => match chord.refusal() {
                        Some(refusal) => note(Problem::Refused(chord, refusal)),
                        None if good.contains(&chord) => {}
                        None => good.push(chord),
                    },
                }
            }
            (!good.is_empty()).then_some(good)
        };
        lines[shortcut as usize] = Some((number, chords));
    }
    lines
}

impl Keymap {
    pub fn chords(&self, shortcut: Shortcut) -> &[Chord] {
        &self.chords[shortcut as usize]
    }

    /// The action that has exactly `chord`.
    pub fn holder(&self, chord: &Chord) -> Option<Shortcut> {
        Shortcut::ALL.into_iter().find(|s| self.chords(*s).contains(chord))
    }

    /// The one action `chord` runs: the exact one, else the one an extra Shift
    /// or Alt leaves it closest to (Ctrl+Shift+= is Ctrl++ on a US keyboard).
    /// A default unbound stays dead instead of running its neighbour.
    pub fn lookup(&self, chord: &Chord) -> Option<Shortcut> {
        if let Some(exact) = self.holder(chord) {
            return Some(exact);
        }
        if !(chord.ctrl || chord.alt) || Shortcut::ALL.iter().any(|s| s.defaults().contains(chord)) {
            return None;
        }
        let mut best: Option<(usize, Shortcut)> = None;
        for shortcut in Shortcut::ALL.into_iter().filter(|s| s.scope() != Scope::Window) {
            for bound in self.chords(shortcut) {
                if (bound.ctrl || bound.alt) && bound.within(*chord) && best.is_none_or(|(most, _)| bound.modifiers() > most) {
                    best = Some((bound.modifiers(), shortcut));
                }
            }
        }
        best.map(|(_, shortcut)| shortcut)
    }

    /// The keys `text` gives, and what is wrong with it.
    pub fn read(text: &str) -> (Self, Vec<Note>) {
        let mut notes = Vec::new();
        let mut given: Vec<(usize, Shortcut, Vec<Chord>)> = parse(text, &mut notes)
            .into_iter()
            .zip(Shortcut::ALL)
            .filter_map(|(line, shortcut)| line.and_then(|(number, chords)| Some((number, shortcut, chords?))))
            .collect();
        given.sort_by_key(|(number, ..)| *number);
        // A chord two lines claim is the later line's.
        for later in 1..given.len() {
            let (before, rest) = given.split_at_mut(later);
            let (number, shortcut, chords) = &rest[0];
            for chord in chords {
                for (earlier, _, held) in before.iter_mut() {
                    if held.contains(chord) {
                        held.retain(|c| c != chord);
                        notes.push(Note { line: Some(*number), problem: Problem::Claimed { chord: *chord, earlier: *earlier, holder: *shortcut } });
                    }
                }
            }
        }
        let mut keymap = Self { chords: vec![Vec::new(); Shortcut::ALL.len()] };
        let mut own = [false; Shortcut::ALL.len()];
        for (_, shortcut, chords) in &given {
            own[*shortcut as usize] = true;
            keymap.chords[*shortcut as usize] = chords.clone();
        }
        for shortcut in Shortcut::ALL.into_iter().filter(|s| !own[*s as usize]) {
            for chord in shortcut.defaults() {
                match given.iter().find(|(.., chords)| chords.contains(chord)) {
                    Some((number, now, _)) => notes.push(Note { line: Some(*number), problem: Problem::Taken { chord: *chord, now: *now, was: shortcut } }),
                    None => keymap.chords[shortcut as usize].push(*chord),
                }
            }
        }
        notes.sort_by_key(|note| note.line);
        notes.truncate(NOTES_TOLD);
        (keymap, notes)
    }
}

/// Why the file as a whole cannot be read.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Why {
    NotAFile,
    NotUtf8,
    TooLarge,
    Io(String),
}

#[derive(Debug, Clone)]
enum Problem {
    Unreadable(Why),
    NoEquals,
    UnknownAction(String),
    NoKeys(Shortcut),
    NotAKey(String),
    Refused(Chord, Refusal),
    GivenAgain(Shortcut),
    Claimed { chord: Chord, earlier: usize, holder: Shortcut },
    Taken { chord: Chord, now: Shortcut, was: Shortcut },
}

/// Something wrong with the file, put in words when shown so it follows the language.
#[derive(Debug, Clone)]
pub struct Note {
    line: Option<usize>,
    problem: Problem,
}

impl Note {
    pub fn text(&self) -> String {
        let problem = match &self.problem {
            Problem::Unreadable(why) => {
                let why = match why {
                    Why::NotAFile => tr!("it is not a file").to_owned(),
                    Why::NotUtf8 => tr!("it is not UTF-8 text").to_owned(),
                    Why::TooLarge => tr!("it is too large, the limit is 64 KiB").to_owned(),
                    Why::Io(error) => error.clone(),
                };
                tr!("the file cannot be read: {0}", why)
            }
            Problem::NoEquals => tr!("no “=”, a line is: action = keys").to_owned(),
            Problem::UnknownAction(word) => tr!("unknown action “{0}”", word),
            Problem::NoKeys(shortcut) => tr!("{0} has no keys, “none” removes them", shortcut.label()),
            Problem::NotAKey(word) => tr!("“{0}” is not a key", word),
            Problem::Refused(chord, refusal) => tr!("{0} cannot be used: {1}", chord.shown(), refusal.reason()),
            Problem::GivenAgain(shortcut) => tr!("{0} is given again, this line counts", shortcut.label()),
            Problem::Claimed { chord, earlier, holder } => tr!("{0} is also on line {1}, {2} gets it", chord.shown(), earlier, holder.label()),
            Problem::Taken { chord, now, was } => tr!("{0} now runs {1} instead of {2}", chord.shown(), now.label(), was.label()),
        };
        match self.line {
            Some(line) => tr!("line {0}: {1}", line, problem),
            None => problem,
        }
    }
}

/// `text` with these actions' lines written anew; `None` removes the line, back
/// to the default. Every other line stays as it was, byte for byte.
pub fn edit(text: &str, changes: &[(Shortcut, Option<Vec<Chord>>)]) -> String {
    changes.iter().fold(text.to_owned(), |text, (shortcut, chords)| edit_one(&text, *shortcut, chords.as_deref()))
}

fn edit_one(text: &str, shortcut: Shortcut, chords: Option<&[Chord]>) -> String {
    let body = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut out = text[..text.len() - body.len()].to_owned();
    let new = chords.map(|chords| {
        let written = chords.iter().map(|c| c.written()).collect::<Vec<_>>().join(" ");
        format!("{} = {}", shortcut.id(), if written.is_empty() { "none" } else { &written })
    });
    let its = |line: &str| entry(line).is_some_and(|(id, _)| id == shortcut.id());
    let lines: Vec<&str> = body.split_inclusive('\n').collect();
    let last = lines.iter().rposition(|line| its(line));
    for (at, line) in lines.iter().enumerate() {
        match &new {
            _ if !its(line) => out += line,
            Some(new) if Some(at) == last => {
                out += new;
                out += &line[line.trim_end_matches(['\r', '\n']).len()..];
            }
            _ => {}
        }
    }
    if let (None, Some(new)) = (last, new) {
        let end = if body.contains("\r\n") { "\r\n" } else { "\n" };
        if !body.is_empty() && !body.ends_with('\n') {
            out += end;
        }
        out += &new;
        out += end;
    }
    out
}

/// `text` with `shortcut` given `chords`, and the lines of whatever loses one
/// by it, so the file has no conflict.
pub fn assign(text: &str, shortcut: Shortcut, chords: &[Chord]) -> String {
    let held = Keymap::read(text).0;
    let lines = parse(text, &mut Vec::new());
    let change = |shortcut: Shortcut, chords: Vec<Chord>| (shortcut, (chords != shortcut.defaults()).then_some(chords));
    let mut changes = vec![change(shortcut, chords.to_vec())];
    for other in Shortcut::ALL.into_iter().filter(|s| *s != shortcut) {
        // A line may hold a chord a later one already took from it: moving
        // that later line would hand it back.
        let written = lines[other as usize].iter().filter_map(|(_, chords)| chords.as_ref()).flatten();
        if held.chords(other).iter().chain(written).any(|c| chords.contains(c)) {
            let left = held.chords(other).iter().copied().filter(|c| !chords.contains(c)).collect();
            changes.push(change(other, left));
        }
    }
    edit(text, &changes)
}

/// What a new file holds: every action commented out with its keys.
pub fn starter() -> String {
    let header = [
        tr!("Lumen's keyboard shortcuts, one line each: action = keys"),
        tr!("Write several keys with spaces between them, or “none” to leave an action without any."),
        tr!("To change a shortcut, take the # off its line."),
    ];
    let mut text: String = header.iter().map(|line| format!("# {line}\n")).collect();
    for shortcut in Shortcut::ALL {
        let written = shortcut.defaults().iter().map(|c| c.written()).collect::<Vec<_>>().join(" ");
        text += &format!("\n# {}\n# {} = {written}\n", shortcut.label(), shortcut.id());
    }
    text
}

/// What the file held when last read.
#[derive(Debug, PartialEq, Eq)]
enum Held {
    Missing,
    Text(String),
    Unreadable(Why),
}

fn read_file(path: &Path) -> Held {
    let failed = |error: io::Error| match error.kind() {
        io::ErrorKind::NotFound => Held::Missing,
        _ => Held::Unreadable(Why::Io(error.to_string())),
    };
    match fs::metadata(path) {
        Err(error) => return failed(error),
        // A pipe would never end.
        Ok(metadata) if !metadata.is_file() => return Held::Unreadable(Why::NotAFile),
        Ok(_) => {}
    }
    let mut bytes = Vec::new();
    if let Err(error) = File::open(path).and_then(|file| file.take(LIMIT + 1).read_to_end(&mut bytes)) {
        return failed(error);
    }
    if bytes.len() as u64 > LIMIT {
        return Held::Unreadable(Why::TooLarge);
    }
    String::from_utf8(bytes).map_or(Held::Unreadable(Why::NotUtf8), Held::Text)
}

#[derive(Default)]
struct InUse {
    keymap: Keymap,
    notes: Vec<Note>,
    path: Option<PathBuf>,
    held: Option<Held>,
}

thread_local! {
    // The interface's thread: nothing else reads keys. Another thread would see the defaults.
    static IN_USE: RefCell<InUse> = RefCell::default();
}

pub fn with<R>(read: impl FnOnce(&Keymap) -> R) -> R {
    IN_USE.with_borrow(|in_use| read(&in_use.keymap))
}

/// Tests choose the keys without a file.
#[cfg(test)]
pub fn set(keymap: Keymap) {
    IN_USE.with_borrow_mut(|in_use| in_use.keymap = keymap);
}

thread_local! {
    // Each chord shown once: menu rows keep theirs for as long as Lumen runs.
    static SHOWN: RefCell<HashSet<&'static str>> = RefCell::default();
}

/// The first chord of `shortcut` as shown; `None` with none.
pub fn key(shortcut: Shortcut) -> Option<&'static str> {
    let shown = with(|keymap| keymap.chords(shortcut).first().map(|c| c.shown()))?;
    Some(SHOWN.with_borrow_mut(|seen| {
        seen.get(shown.as_str()).copied().unwrap_or_else(|| {
            let kept: &'static str = shown.leak();
            seen.insert(kept);
            kept
        })
    }))
}

/// The first chord of `shortcut` as shown, "" with none.
pub fn hint(shortcut: Shortcut) -> String {
    key(shortcut).unwrap_or_default().to_owned()
}

/// `text` with the key in parentheses, when there is one: "New tab (Ctrl+T)".
pub fn with_key(text: &str, shortcut: Shortcut) -> String {
    match hint(shortcut) {
        key if key.is_empty() => text.to_owned(),
        key => format!("{text} ({key})"),
    }
}

/// What was wrong with the file as last read.
pub fn notes() -> Vec<String> {
    IN_USE.with_borrow(|in_use| in_use.notes.iter().map(Note::text).collect())
}

/// The one line the window shows for a file with notes.
pub fn notice() -> Option<String> {
    let notes = notes();
    let first = notes.first()?;
    Some(match notes.len() - 1 {
        0 => tr!("Keyboard shortcuts: {0}", first),
        more => tr!("Keyboard shortcuts: {0} (and {1} more)", first, more),
    })
}

/// Uses the keys of the file at `path` from now on; see [`reload`].
pub fn open(path: PathBuf) -> bool {
    IN_USE.with_borrow_mut(|in_use| *in_use = InUse { path: Some(path), ..InUse::default() });
    reload()
}

/// Reads the file again; whether what it holds changed. A file that cannot be
/// read leaves the keys as they are.
pub fn reload() -> bool {
    IN_USE.with_borrow_mut(|in_use| {
        let Some(path) = &in_use.path else { return false };
        let held = read_file(path);
        if in_use.held.as_ref() == Some(&held) {
            return false;
        }
        (in_use.keymap, in_use.notes) = match &held {
            Held::Missing => Default::default(),
            Held::Text(text) => Keymap::read(text),
            Held::Unreadable(why) => (in_use.keymap.clone(), vec![Note { line: None, problem: Problem::Unreadable(why.clone()) }]),
        };
        in_use.held = Some(held);
        true
    })
}

const NOWHERE: fn() -> String = || tr!("there is no settings folder to keep the file in").to_owned();

fn write(path: &Path, text: &str) -> Result<(), String> {
    crate::setup::write_atomic(path, text.as_bytes()).map_err(|error| tr!("Cannot write {0}: {1}", path.display(), error))
}

/// The file's path, made with every action commented out when there is none.
pub fn file() -> Result<PathBuf, String> {
    let path = IN_USE.with_borrow(|in_use| in_use.path.clone()).ok_or_else(NOWHERE)?;
    // A link to nowhere is the user's: left as it is.
    if path.symlink_metadata().is_err() {
        write(&path, &starter())?;
        reload();
    }
    Ok(path)
}

/// Writes the file with `change` made to what it holds now; the keys in use
/// follow at once. On an error neither changes.
pub fn save(change: impl FnOnce(&str) -> String) -> Result<(), String> {
    let path = IN_USE.with_borrow(|in_use| in_use.path.clone()).ok_or_else(NOWHERE)?;
    let text = match read_file(&path) {
        Held::Missing => starter(),
        Held::Text(text) => text,
        Held::Unreadable(why) => return Err(Note { line: None, problem: Problem::Unreadable(why) }.text()),
    };
    write(&path, &change(&text))?;
    reload();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{Lang, set as set_lang};

    fn chord(word: &str) -> Chord {
        Chord::parse(word).unwrap_or_else(|| panic!("{word:?} is not a chord"))
    }

    fn chords(words: &str) -> Vec<Chord> {
        words.split_whitespace().map(chord).collect()
    }

    fn read(text: &str) -> (Keymap, Vec<String>) {
        let (keymap, notes) = Keymap::read(text);
        (keymap, notes.iter().map(Note::text).collect())
    }

    fn written(keymap: &Keymap, shortcut: Shortcut) -> String {
        keymap.chords(shortcut).iter().map(|c| c.written()).collect::<Vec<_>>().join(" ")
    }

    /// The defaults but for `changes`.
    fn with_changes(changes: &[(Shortcut, &str)]) -> Keymap {
        let mut keymap = Keymap::default();
        for (shortcut, words) in changes {
            keymap.chords[*shortcut as usize] = chords(words);
        }
        keymap
    }

    #[test]
    fn every_action_has_its_word_scope_and_default_keys_in_reading_order() {
        use Scope::{Always, App, List, Window};
        let table: Vec<_> = Shortcut::ALL.iter().map(|s| (s.id(), s.scope(), written(&Keymap::default(), *s))).collect();
        let expected = [
            ("minimize", Window, "Alt+M"),
            ("toggle_maximize", Window, "F11"),
            ("focus_path", Always, "Ctrl+L"),
            ("options", Always, "Ctrl+Comma"),
            ("search_tabs", Always, "Ctrl+Shift+A"),
            ("new_folder", App, "Ctrl+Shift+N"),
            ("toggle_hidden", App, "Ctrl+H"),
            ("toggle_subfolders", App, "Ctrl+E"),
            ("reload", App, "F5"),
            ("toggle_bookmark", App, "Ctrl+D"),
            ("reopen_tab", App, "Ctrl+Shift+T"),
            ("new_tab", App, "Ctrl+T"),
            ("close_tab", App, "Ctrl+W"),
            ("toggle_side_panel", App, "Ctrl+B"),
            ("app_menu", App, "F10"),
            ("previous_tab", App, "Ctrl+Shift+Tab"),
            ("next_tab", App, "Ctrl+Tab"),
            ("back", App, "Alt+Left"),
            ("forward", App, "Alt+Right"),
            ("up", App, "Alt+Up"),
            ("calculate_size", App, "Alt+R"),
            ("zoom_in", App, "Ctrl+Plus Ctrl+="),
            ("fit_columns", App, "Ctrl+Shift+F"),
            ("filter", App, "Ctrl+F"),
            ("zoom_out", App, "Ctrl+Minus"),
            ("zoom_reset", App, "Ctrl+0"),
            ("select_all", List, "Ctrl+A"),
            ("properties", List, "Alt+Enter"),
            ("delete_forever", List, "Shift+Delete"),
            ("menu", List, "Shift+F10"),
            ("trash", List, "Delete"),
            ("rename", List, "F2"),
            ("copy", List, "Ctrl+C"),
            ("copy_path", List, "Ctrl+Shift+C"),
            ("cut", List, "Ctrl+X"),
            ("paste", List, "Ctrl+V"),
        ];
        assert_eq!(table, expected.map(|(id, scope, keys)| (id, scope, keys.to_owned())));
        assert!(Shortcut::ALL.iter().enumerate().all(|(at, s)| *s as usize == at), "the table is in the enum's order");
        let held: Vec<_> = Shortcut::ALL.iter().filter(|s| s.first_press_only()).map(|s| s.id()).collect();
        assert_eq!(held, ["minimize", "toggle_maximize", "app_menu", "paste"]);
    }

    #[test]
    fn every_action_has_a_label_that_follows_the_language() {
        assert_eq!((Shortcut::NewTab.label(), Shortcut::ZoomIn.label()), ("New Tab", "Zoom In"));
        set_lang(Lang::Es);
        assert_eq!((Shortcut::NewTab.label(), Shortcut::ZoomIn.label()), ("Nueva pestaña", "Acercar"));
        set_lang(Lang::En);
    }

    #[test]
    fn every_english_name_is_the_label_shown_in_english() {
        assert_eq!(Shortcut::ALL.map(Shortcut::english), Shortcut::ALL.map(Shortcut::label));
    }

    #[test]
    fn a_chord_reads_modifiers_in_any_order_and_case_and_keys_by_name() {
        let ctrl_shift_t = Chord { ctrl: true, alt: false, shift: true, key: Key::T };
        for word in ["Ctrl+Shift+T", "shift+ctrl+t", "CONTROL+SHIFT+T", "Shift+Control+t"] {
            assert_eq!(Chord::parse(word), Some(ctrl_shift_t), "{word}");
        }
        for (word, key) in [("alt+pageup", Key::PageUp), ("Alt+left", Key::ArrowLeft), ("Alt+f11", Key::F11), ("Alt+Esc", Key::Escape), ("Alt++", Key::Plus), ("Alt+,", Key::Comma), ("Alt+=", Key::Equals), ("Alt+0", Key::Num0), ("Alt+-", Key::Minus)] {
            assert_eq!(Chord::parse(word), Some(Chord { ctrl: false, alt: true, shift: false, key }), "{word}");
        }
        assert_eq!(Chord::parse("Ctrl++"), Some(Chord { ctrl: true, alt: false, shift: false, key: Key::Plus }));
        for word in ["", "Ctrl", "Ctrl+", "Ctrl+Shift", "Meta+T", "Ctrl+Banana", "++T"] {
            assert_eq!(Chord::parse(word), None, "{word:?}");
        }
    }

    #[test]
    fn a_chord_takes_command_or_ctrl_as_ctrl() {
        for modifiers in [Modifiers::CTRL, Modifiers::COMMAND] {
            assert_eq!(Chord::new(modifiers, Key::T), chord("Ctrl+T"), "{modifiers:?}");
        }
        assert_eq!(Chord::new(Modifiers::ALT | Modifiers::SHIFT, Key::T), chord("Alt+Shift+T"));
    }

    #[test]
    fn a_chord_is_written_in_one_form_that_reads_back() {
        assert_eq!(chord("shift+alt+control+t").written(), "Ctrl+Alt+Shift+T");
        for &key in Key::ALL {
            for bits in 0..8 {
                let chord = Chord { ctrl: bits & 1 != 0, alt: bits & 2 != 0, shift: bits & 4 != 0, key };
                assert_eq!(Chord::parse(&chord.written()), Some(chord), "{}", chord.written());
            }
        }
    }

    #[test]
    fn a_chord_is_shown_as_lumen_writes_it() {
        let shown: Vec<_> = chords("Ctrl+Comma Ctrl+Plus Alt+Left Shift+Delete Ctrl+0 Ctrl+Minus Ctrl+= Ctrl+Shift+Tab F5 Alt+Enter").into_iter().map(Chord::shown).collect();
        assert_eq!(shown, ["Ctrl+,", "Ctrl++", "Alt+Left", "Shift+Delete", "Ctrl+0", "Ctrl+-", "Ctrl+=", "Ctrl+Shift+Tab", "F5", "Alt+Enter"]);
    }

    #[test]
    fn a_chord_that_would_break_typing_or_moving_around_is_refused_with_its_reason() {
        use Refusal::*;
        for (words, refusal) in [
            ("T Shift+T 0 Shift+Comma Plus IntlBackslash", TypesText),
            ("Enter Shift+Enter Space Tab Shift+Tab Backspace Left Right Up Down Home Shift+End PageUp PageDown", Navigation),
            ("Escape Ctrl+Escape Alt+Shift+Escape", Escape),
            ("ShiftLeft Ctrl+ControlRight Alt+AltLeft SuperLeft", Modifier),
            ("Alt+F4", CloseWindow),
            ("Shift+Insert Paste Ctrl+Copy Cut", Clipboard),
        ] {
            for chord in chords(words) {
                assert_eq!(chord.refusal(), Some(refusal), "{}", chord.written());
            }
        }
        for chord in chords("Ctrl+T Alt+Shift+T Ctrl+Enter Alt+Left Ctrl+Space F1 Shift+F4 Ctrl+F4 Delete Shift+Delete Insert Ctrl+Insert") {
            assert_eq!(chord.refusal(), None, "{}", chord.written());
        }
    }

    #[test]
    fn text_fields_keep_their_editing_chords() {
        for chord in chords("Ctrl+A Ctrl+C Ctrl+X Ctrl+V Ctrl+Z Ctrl+Y Ctrl+Shift+Z Ctrl+Shift+V Delete Insert Shift+Delete Ctrl+Insert Ctrl+Left Alt+Right Alt+Up Ctrl+Down Ctrl+Home Alt+End Ctrl+PageUp Alt+PageDown Ctrl+Backspace") {
            assert!(chord.used_by_text_fields(), "{}", chord.written());
        }
        for chord in chords("Ctrl+L Ctrl+Comma Ctrl+Shift+A Ctrl+Shift+C Ctrl+Alt+V Alt+Z F5 Ctrl+Tab Alt+Enter") {
            assert!(!chord.used_by_text_fields(), "{}", chord.written());
        }
    }

    #[test]
    fn a_line_holds_chords_apart_by_spaces_with_commas_and_spaced_pluses() {
        for (value, expected) in [
            ("Ctrl+T Ctrl+Shift+U", "Ctrl+T Ctrl+Shift+U"),
            ("Ctrl+J, Ctrl+K,", "Ctrl+J Ctrl+K"),
            ("Ctrl + J  Ctrl+ Shift +K", "Ctrl+J Ctrl+Shift+K"),
            ("Ctrl +J", "Ctrl+J"),
            ("Alt+, Alt++", "Alt+Comma Alt+Plus"),
            ("Alt+,, Alt++,", "Alt+Comma Alt+Plus"),
            ("Alt + + Alt + =", "Alt+Plus Alt+="),
            ("Ctrl+J ctrl+j", "Ctrl+J"),
            ("none", ""),
            ("None", ""),
        ] {
            let (keymap, notes) = read(&format!("\t new_tab   =  {value}  \r\n"));
            assert_eq!(written(&keymap, Shortcut::NewTab), expected, "{value:?}");
            assert_eq!(notes, Vec::<String>::new(), "{value:?}");
        }
    }

    #[test]
    fn comments_blank_lines_and_a_bom_are_skipped_and_a_hash_later_is_no_comment() {
        let (keymap, notes) = read("\u{feff}new_tab = Ctrl+J\n\n  # close_tab = Ctrl+K\n#\n");
        assert_eq!((keymap, notes), (with_changes(&[(Shortcut::NewTab, "Ctrl+J")]), vec![]));
        let (keymap, notes) = read("new_tab = Ctrl+J # mine");
        assert_eq!(keymap, with_changes(&[(Shortcut::NewTab, "Ctrl+J")]));
        assert_eq!(notes, ["line 1: “#” is not a key", "line 1: “mine” is not a key"]);
    }

    #[test]
    fn an_unknown_action_is_told_and_the_rest_kept() {
        let (keymap, notes) = read("new_tab = Ctrl+J\nfly = Ctrl+K\nclose_tab = Ctrl+Q");
        assert_eq!(keymap, with_changes(&[(Shortcut::NewTab, "Ctrl+J"), (Shortcut::CloseTab, "Ctrl+Q")]));
        assert_eq!(notes, ["line 2: unknown action “fly”"]);
    }

    #[test]
    fn a_line_with_no_equals_sign_is_told_and_the_rest_kept() {
        let (keymap, notes) = read("new_tab Ctrl+K\nclose_tab = Ctrl+Q");
        assert_eq!(keymap, with_changes(&[(Shortcut::CloseTab, "Ctrl+Q")]));
        assert_eq!(notes, ["line 1: no “=”, a line is: action = keys"]);
    }

    #[test]
    fn a_bad_or_refused_chord_is_told_and_the_lines_good_ones_count() {
        let (keymap, notes) = read("new_tab = Ctrl+Banana J Ctrl+J\nclose_tab = Escape Meta+Q\nreload =");
        assert_eq!(keymap, with_changes(&[(Shortcut::NewTab, "Ctrl+J")]), "with none good the defaults stay");
        assert_eq!(
            notes,
            [
                "line 1: “Ctrl+Banana” is not a key",
                "line 1: J cannot be used: a key that types text needs Ctrl or Alt",
                "line 2: Escape cannot be used: Escape always cancels",
                "line 2: “Meta+Q” is not a key",
                "line 3: Refresh has no keys, “none” removes them",
            ]
        );
    }

    #[test]
    fn every_refusal_has_its_words() {
        let (_, notes) = read("new_tab = Enter\nnew_folder = ShiftLeft\nreload = Alt+F4\nrename = Shift+Insert");
        assert_eq!(
            notes,
            [
                "line 1: Enter cannot be used: it is one of the keys that move around",
                "line 2: ShiftLeft cannot be used: a modifier key alone is no shortcut",
                "line 3: Alt+F4 cannot be used: it closes the window",
                "line 4: Shift+Insert cannot be used: the system’s copy and paste keys are fixed",
            ]
        );
    }

    #[test]
    fn an_action_given_twice_takes_the_last_line() {
        let (keymap, notes) = read("new_tab = Ctrl+J\nnew_tab = Ctrl+K");
        assert_eq!(keymap, with_changes(&[(Shortcut::NewTab, "Ctrl+K")]));
        assert_eq!(notes, ["line 2: New Tab is given again, this line counts"]);
    }

    #[test]
    fn a_chord_two_lines_claim_goes_to_the_later_one() {
        let (keymap, notes) = read("new_tab = Ctrl+J Ctrl+K\nclose_tab = Ctrl+J");
        assert_eq!(keymap, with_changes(&[(Shortcut::NewTab, "Ctrl+K"), (Shortcut::CloseTab, "Ctrl+J")]));
        assert_eq!(notes, ["line 2: Ctrl+J is also on line 1, Close Tab gets it"]);
    }

    #[test]
    fn a_default_another_line_takes_is_told_unless_its_action_has_a_line() {
        let (keymap, notes) = read("close_tab = Ctrl+T");
        assert_eq!(keymap, with_changes(&[(Shortcut::CloseTab, "Ctrl+T"), (Shortcut::NewTab, "")]));
        assert_eq!(notes, ["line 1: Ctrl+T now runs Close Tab instead of New Tab"]);
        let (keymap, notes) = read("close_tab = Ctrl+T\nnew_tab = Ctrl+J");
        assert_eq!(keymap, with_changes(&[(Shortcut::CloseTab, "Ctrl+T"), (Shortcut::NewTab, "Ctrl+J")]));
        assert_eq!(notes, Vec::<String>::new());
        let (keymap, _) = read("close_tab = Ctrl+=");
        assert_eq!(written(&keymap, Shortcut::ZoomIn), "Ctrl+Plus", "it keeps the other one");
    }

    #[test]
    fn notes_are_told_in_line_order_and_twenty_at_most() {
        let (_, notes) = read(&"x = 1\n".repeat(30));
        assert_eq!(notes.len(), 20);
        assert_eq!(notes[19], "line 20: unknown action “x”");
        let (_, notes) = read("close_tab = Ctrl+T\nfly = Ctrl+K");
        assert_eq!(notes, ["line 1: Ctrl+T now runs Close Tab instead of New Tab", "line 2: unknown action “fly”"]);
    }

    #[test]
    fn notes_follow_the_language() {
        let (_, notes) = Keymap::read("fly = Ctrl+K");
        set_lang(Lang::Es);
        assert_eq!(notes.iter().map(Note::text).collect::<Vec<_>>(), ["línea 1: acción desconocida “fly”"]);
        set_lang(Lang::En);
    }

    #[test]
    fn a_chord_runs_one_action_whatever_the_scopes() {
        let (keymap, _) = read("copy = Ctrl+L");
        assert_eq!(keymap.lookup(&chord("Ctrl+L")), Some(Shortcut::Copy));
        assert_eq!(keymap.chords(Shortcut::FocusPath), []);
    }

    #[test]
    fn an_exact_chord_wins_and_an_extra_shift_or_alt_falls_back() {
        let keymap = Keymap::default();
        for (word, shortcut) in [
            ("Ctrl+T", Some(Shortcut::NewTab)),
            ("Ctrl+Shift+T", Some(Shortcut::ReopenTab)),
            ("Ctrl+Shift+=", Some(Shortcut::ZoomIn)),
            ("Ctrl+Shift+H", Some(Shortcut::ToggleHidden)),
            ("Ctrl+Alt+H", Some(Shortcut::ToggleHidden)),
            ("Ctrl+Alt+Shift+A", Some(Shortcut::SearchTabs)),
            ("Alt+Shift+Left", Some(Shortcut::Back)),
            ("H", None),
            ("Alt+H", None),
            ("Ctrl+J", None),
        ] {
            assert_eq!(keymap.lookup(&chord(word)), shortcut, "{word}");
        }
    }

    #[test]
    fn an_unbound_default_does_not_fall_back_to_a_chord_with_fewer_modifiers() {
        let (keymap, _) = read("reopen_tab = none");
        assert_eq!(keymap.lookup(&chord("Ctrl+Shift+T")), None, "not a new tab");
    }

    #[test]
    fn window_keys_and_chords_without_ctrl_or_alt_match_exactly_only() {
        let (keymap, _) = read("minimize = Ctrl+J");
        for word in ["Ctrl+Shift+J", "Shift+F5", "Ctrl+F5", "Alt+F10", "Alt+Delete", "Ctrl+Shift+F11", "Alt+Shift+F10"] {
            assert_eq!(keymap.lookup(&chord(word)), None, "{word}");
        }
        assert_eq!(keymap.lookup(&chord("Ctrl+J")), Some(Shortcut::Minimize));
    }

    #[test]
    fn the_fallback_takes_the_chord_with_the_most_modifiers() {
        let (keymap, _) = read("new_tab = Ctrl+J\nclose_tab = Ctrl+Shift+J");
        assert_eq!(keymap.lookup(&chord("Ctrl+Alt+Shift+J")), Some(Shortcut::CloseTab));
        assert_eq!(keymap.lookup(&chord("Ctrl+Alt+J")), Some(Shortcut::NewTab));
    }

    #[test]
    fn the_keymap_in_use_gives_the_first_chord_of_an_action_as_its_hint() {
        assert_eq!(hint(Shortcut::ZoomIn), "Ctrl++");
        super::set(read("zoom_in = none\nnew_tab = Ctrl+J Ctrl+K").0);
        assert_eq!((hint(Shortcut::ZoomIn), hint(Shortcut::NewTab)), (String::new(), "Ctrl+J".to_owned()));
        assert_eq!(super::with(|k| k.lookup(&chord("Ctrl+K"))), Some(Shortcut::NewTab));
    }

    #[test]
    fn an_edit_replaces_the_actions_last_line_and_removes_its_others() {
        let text = "# mine\nnew_tab = Ctrl+J\n\n  close_tab=Ctrl+Q\nfly = Ctrl+K\n  new_tab = Ctrl+U\n# new_tab = Ctrl+O\nnew_tab Ctrl+I\n";
        let edited = edit(text, &[(Shortcut::NewTab, Some(chords("ctrl+n alt+n")))]);
        assert_eq!(edited, "# mine\n\n  close_tab=Ctrl+Q\nfly = Ctrl+K\nnew_tab = Ctrl+N Alt+N\n# new_tab = Ctrl+O\nnew_tab Ctrl+I\n");
    }

    #[test]
    fn an_edit_appends_a_missing_line_writes_none_and_removes_one_for_the_default() {
        assert_eq!(edit("# mine", &[(Shortcut::NewTab, Some(vec![]))]), "# mine\nnew_tab = none\n");
        assert_eq!(edit("", &[(Shortcut::ZoomIn, Some(chords("Ctrl+= Ctrl++")))]), "zoom_in = Ctrl+= Ctrl+Plus\n");
        assert_eq!(edit("a\nnew_tab = Ctrl+J\nb\nnew_tab = Ctrl+K\n", &[(Shortcut::NewTab, None)]), "a\nb\n");
        assert_eq!(edit("a\n", &[(Shortcut::NewTab, None)]), "a\n");
    }

    #[test]
    fn an_edit_keeps_crlf_line_ends_a_bom_and_a_missing_last_newline() {
        let text = "\u{feff}new_tab = Ctrl+J\r\n# é  \r\n\r\nnot a line\r\nclose_tab = Ctrl+Q";
        assert_eq!(
            edit(text, &[(Shortcut::NewTab, Some(chords("Ctrl+N"))), (Shortcut::CloseTab, Some(chords("Ctrl+U")))]),
            "\u{feff}new_tab = Ctrl+N\r\n# é  \r\n\r\nnot a line\r\nclose_tab = Ctrl+U"
        );
        assert_eq!(edit(text, &[(Shortcut::Rename, Some(chords("F3")))]), format!("{text}\r\nrename = F3\r\n"));
    }

    #[test]
    fn a_new_file_starts_with_every_action_commented_out() {
        let text = starter();
        assert_eq!(read(&text), (Keymap::default(), vec![]));
        assert!(text.lines().all(|line| line.is_empty() || line.starts_with('#')), "{text}");
        assert!(text.contains("\n# New Tab\n# new_tab = Ctrl+T\n"), "{text}");
        assert!(text.contains("\n# Zoom In\n# zoom_in = Ctrl+Plus Ctrl+=\n"), "{text}");
        let uncommented: String = text.lines().filter_map(|line| line.strip_prefix("# ")).filter(|line| Shortcut::from_id(line.split(" = ").next().unwrap()).is_some()).map(|line| format!("{line}\n")).collect();
        assert_eq!(uncommented.lines().count(), Shortcut::ALL.len());
        assert_eq!(read(&uncommented), (Keymap::default(), vec![]));
    }

    #[test]
    fn assigning_a_chord_writes_the_lines_of_those_that_lose_it_and_leaves_no_note() {
        let text = assign("# mine\n", Shortcut::CloseTab, &chords("Ctrl+T"));
        assert_eq!(text, "# mine\nclose_tab = Ctrl+T\nnew_tab = none\n");
        assert_eq!(read(&text).1, Vec::<String>::new());
        let text = assign("", Shortcut::NewTab, &chords("Ctrl+="));
        assert_eq!(text, "new_tab = Ctrl+=\nzoom_in = Ctrl+Plus\n", "what it has left");
        assert_eq!(read(&text).1, Vec::<String>::new());
    }

    #[test]
    fn assigning_a_chord_a_line_holds_leaves_no_note_wherever_that_line_is() {
        let text = assign("close_tab = Ctrl+Q\nnew_tab = Ctrl+J Ctrl+K\nrename = Ctrl+K\n", Shortcut::CloseTab, &chords("Ctrl+K"));
        assert_eq!(text, "close_tab = Ctrl+K\nnew_tab = Ctrl+J\nrename = none\n");
        assert_eq!(read(&text).1, Vec::<String>::new());
    }

    #[test]
    fn a_line_left_with_the_default_keys_is_removed_and_reset_removes_the_actions_line() {
        let text = assign("new_tab = Ctrl+T Ctrl+J\n", Shortcut::CloseTab, &chords("Ctrl+J"));
        assert_eq!(text, "close_tab = Ctrl+J\n");
        assert_eq!(assign(&text, Shortcut::CloseTab, Shortcut::CloseTab.defaults()), "");
        let text = assign("new_tab = Ctrl+W\n", Shortcut::CloseTab, Shortcut::CloseTab.defaults());
        assert_eq!(text, "new_tab = none\n", "a reset takes its default back");
        assert_eq!(read(&text).1, Vec::<String>::new());
    }

    /// A folder of the test's own with the keymap's path in it.
    fn file(name: &str) -> PathBuf {
        crate::fs::ops::tests::fresh_fixture(name).join("keymap")
    }

    #[test]
    fn a_missing_file_gives_the_defaults_without_a_note_and_is_read_once_written() {
        let path = file("keymap-missing");
        super::set(read("new_tab = Ctrl+J").0);
        open(path.clone());
        assert_eq!((super::with(Keymap::clone), notes(), notice()), (Keymap::default(), vec![], None));
        assert!(!reload(), "still missing");
        std::fs::write(&path, "new_tab = Ctrl+J").unwrap();
        assert!(reload());
        assert_eq!(hint(Shortcut::NewTab), "Ctrl+J");
        assert!(!reload(), "the same text");
        std::fs::remove_file(&path).unwrap();
        assert!(reload());
        assert_eq!(super::with(Keymap::clone), Keymap::default(), "gone: the defaults again");
    }

    #[test]
    fn a_file_that_cannot_be_read_keeps_the_keys_in_use_with_one_note() {
        let path = file("keymap-broken");
        std::fs::write(&path, "new_tab = Ctrl+J").unwrap();
        open(path.clone());
        for (bytes, why) in [
            (b"new_tab = \xff".to_vec(), "it is not UTF-8 text"),
            (vec![b'#'; 64 * 1024 + 1], "it is too large, the limit is 64 KiB"),
        ] {
            std::fs::write(&path, bytes).unwrap();
            assert!(reload(), "{why}");
            assert_eq!(notes(), [format!("the file cannot be read: {why}")]);
            assert_eq!(hint(Shortcut::NewTab), "Ctrl+J", "{why}");
            assert!(!reload(), "told once: {why}");
        }
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        assert!(reload());
        assert_eq!(notes(), ["the file cannot be read: it is not a file"]);
        open(path.clone());
        assert_eq!(super::with(Keymap::clone), Keymap::default(), "at start there are only the defaults to keep");
    }

    #[test]
    fn a_file_of_the_largest_size_is_read() {
        let path = file("keymap-largest");
        let line = "new_tab = Ctrl+J\n";
        std::fs::write(&path, format!("{line}{}", "#".repeat(64 * 1024 - line.len()))).unwrap();
        open(path);
        assert_eq!((hint(Shortcut::NewTab), notes()), ("Ctrl+J".to_owned(), vec![]));
    }

    #[test]
    fn the_notice_is_one_line_with_the_first_note_and_how_many_more() {
        let path = file("keymap-notice");
        std::fs::write(&path, "fly = Ctrl+K").unwrap();
        open(path.clone());
        assert_eq!(notice().as_deref(), Some("Keyboard shortcuts: line 1: unknown action “fly”"));
        std::fs::write(&path, "fly = Ctrl+K\nrun\njump = 1").unwrap();
        reload();
        assert_eq!(notice().as_deref(), Some("Keyboard shortcuts: line 1: unknown action “fly” (and 2 more)"));
    }
}
