//! Color themes the user writes: one text file each, in `themes/` beside the settings.

use std::cell::RefCell;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use eframe::egui::{Color32, Visuals};

use super::theme::{self, Palette, Scheme, contrast, over};
use crate::i18n::tr;
use crate::layouts::{clean_name, same_name};

/// A larger file is not read.
const LIMIT: u64 = 64 * 1024;

/// A note names no more lines than these: any text may be dropped in the folder.
const LINES_TOLD: usize = 5;

/// A user theme's place in the registry, for as long as Lumen runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThemeId(u16);

/// A name the settings or a file gave. Never removed, so its [`ThemeId`]
/// stays good; without a palette no file gives it now.
struct Entry {
    name: &'static str,
    file: Option<PathBuf>,
    palette: Option<Palette>,
}

#[derive(Default)]
struct Registry {
    folder: Option<PathBuf>,
    entries: Vec<Entry>,
    notes: Vec<Note>,
}

impl Registry {
    fn find(&self, name: &str) -> Option<usize> {
        self.entries.iter().position(|e| same_name(e.name, name))
    }

    /// The entry for `name`, a new one if it has none; `None` once full.
    fn intern(&mut self, name: &str) -> Option<ThemeId> {
        let at = match self.find(name) {
            Some(at) => at,
            None if self.entries.len() <= usize::from(u16::MAX) => {
                self.entries.push(Entry { name: name.to_owned().leak(), file: None, palette: None });
                self.entries.len() - 1
            }
            None => return None,
        };
        u16::try_from(at).ok().map(ThemeId)
    }

    /// Takes what the folder's files hold, in file name order.
    fn take_in(&mut self, files: Vec<(PathBuf, Parsed)>) {
        let mut given: Vec<Option<(PathBuf, Palette)>> = Vec::new();
        let mut notes: Vec<Vec<Note>> = Vec::new();
        let mut broken = Vec::new();
        // The good files take their names first: a broken one only keeps what is left.
        for (path, parsed) in files {
            let mut said = parsed.notes;
            match parsed.theme {
                Ok((name, palette)) => {
                    let id = if Scheme::from_name(&name).is_some() { None } else { self.intern(&name) };
                    given.resize_with(self.entries.len(), || None);
                    match id.map(|id| usize::from(id.0)) {
                        Some(at) if given[at].is_none() => {
                            // The file's spelling, when only the case differs.
                            if self.entries[at].name != name {
                                self.entries[at].name = name.leak();
                            }
                            given[at] = Some((path, palette));
                        }
                        _ => said = vec![Note::Taken { file: file_name(&path), name }],
                    }
                }
                Err(name) => broken.push((path, name)),
            }
            notes.push(said);
        }
        given.resize_with(self.entries.len(), || None);
        for (path, name) in broken {
            let free = |at: &usize| self.entries[*at].palette.is_some() && given[*at].is_none();
            let by_file = (0..self.entries.len()).find(|at| self.entries[*at].file.as_ref() == Some(&path) && free(at));
            let kept = by_file.or_else(|| self.find(&name).filter(free));
            if let Some((at, palette)) = kept.and_then(|at| Some((at, self.entries[at].palette?))) {
                given[at] = Some((path, palette));
            }
        }
        for (entry, given) in self.entries.iter_mut().zip(given) {
            (entry.file, entry.palette) = match given {
                Some((file, palette)) => (Some(file), Some(palette)),
                None => (None, None),
            };
        }
        self.notes = notes.into_iter().flatten().collect();
    }
}

thread_local! {
    // The interface's thread: nothing else asks for a scheme's colors.
    static REGISTRY: RefCell<Registry> = RefCell::default();
}

/// What is wrong with a file, put in words when shown so it follows the language.
enum Note {
    Unreadable { file: String, why: Why },
    TooLarge { file: String },
    Required { file: String, keys: Vec<&'static str> },
    NotAColor { file: String, key: &'static str },
    UnknownKey { file: String, key: String },
    NoEquals { file: String, lines: Vec<usize> },
    Taken { file: String, name: String },
    Changed { name: String, key: &'static str, from: Color32, to: Color32 },
    Background { name: String },
}

enum Why {
    NotAFile,
    NotUtf8,
    Io(io::Error),
}

impl Note {
    fn text(&self) -> String {
        match self {
            Note::Unreadable { file, why } => {
                let why = match why {
                    Why::NotAFile => tr!("it is not a file").to_owned(),
                    Why::NotUtf8 => tr!("it is not UTF-8 text").to_owned(),
                    Why::Io(error) => error.to_string(),
                };
                tr!("{0}: cannot be read: {1}", file, why)
            }
            Note::TooLarge { file } => tr!("{0}: the file is too large, the limit is 64 KiB", file),
            Note::Required { file, keys } => tr!("{0}: the file cannot be used, these are missing or not colors: {1}", file, keys.join(", ")),
            Note::NotAColor { file, key } => tr!("{0}: {1} is not a color, a mixed one is used", file, key),
            Note::UnknownKey { file, key } => tr!("{0}: unknown key {1}", file, key),
            Note::NoEquals { file, lines } => {
                let more = if lines.len() > LINES_TOLD { "…" } else { "" };
                let told: Vec<String> = lines.iter().take(LINES_TOLD).map(usize::to_string).collect();
                tr!("{0}: lines without = are ignored: {1}", file, told.join(", ") + more)
            }
            Note::Taken { file, name } => tr!("{0}: the name {1} is already taken, so this theme is skipped", file, name),
            Note::Changed { name, key, from, to } => tr!("{0}: {1} was changed from {2} to {3} so it can be read", name, key, hex(*from), hex(*to)),
            Note::Background { name } => tr!("{0}: no text reads well on this background", name),
        }
    }
}

pub(super) fn name(id: ThemeId) -> &'static str {
    REGISTRY.with_borrow(|r| r.entries.get(usize::from(id.0)).map_or("", |e| e.name))
}

pub(super) fn palette(id: ThemeId) -> Option<Palette> {
    REGISTRY.with_borrow(|r| r.entries.get(usize::from(id.0)).and_then(|e| e.palette))
}

pub(super) fn named(name: &str) -> Option<ThemeId> {
    REGISTRY.with_borrow_mut(|r| r.intern(name))
}

/// Reads the themes in `folder` from now on.
pub fn open(folder: PathBuf) {
    REGISTRY.with_borrow_mut(|r| r.folder = Some(folder));
    reload();
}

/// Reads the folder's files again. A missing folder is an empty one.
pub fn reload() {
    let Some(folder) = REGISTRY.with_borrow(|r| r.folder.clone()) else { return };
    let paths = match theme_files(&folder) {
        Ok(paths) => paths,
        // The themes read before stay.
        Err(error) => {
            let note = Note::Unreadable { file: file_name(&folder), why: Why::Io(error) };
            REGISTRY.with_borrow_mut(|r| r.notes = vec![note]);
            return;
        }
    };
    let files = paths.into_iter().map(|path| {
        let parsed = read(&path);
        (path, parsed)
    });
    let files = files.collect();
    REGISTRY.with_borrow_mut(|r| r.take_in(files));
}

pub fn folder() -> Option<PathBuf> {
    REGISTRY.with_borrow(|r| r.folder.clone())
}

/// Makes the themes folder, if it is not there, and returns it.
pub fn make_folder() -> Result<PathBuf, String> {
    let folder = folder().ok_or_else(|| tr!("There is no folder for the themes").to_owned())?;
    fs::create_dir_all(&folder).map_err(|error| tr!("Cannot open the themes folder: {0}", error))?;
    Ok(folder)
}

/// The themes some file gives, by name.
pub fn listed() -> Vec<Scheme> {
    let mut listed: Vec<(String, Scheme)> = REGISTRY.with_borrow(|r| {
        let given = r.entries.iter().zip(0..=u16::MAX).filter(|(entry, _)| entry.palette.is_some());
        given.map(|(entry, id)| (entry.name.to_lowercase(), Scheme::User(ThemeId(id)))).collect()
    });
    listed.sort_by(|a, b| a.0.cmp(&b.0));
    listed.into_iter().map(|(_, scheme)| scheme).collect()
}

/// What is wrong with the folder's files.
pub fn notes() -> Vec<String> {
    REGISTRY.with_borrow(|r| r.notes.iter().map(Note::text).collect())
}

/// Whether `scheme` is a user theme no file gives.
pub fn is_missing(scheme: Scheme) -> bool {
    matches!(scheme, Scheme::User(id) if palette(id).is_none())
}

/// Writes a new theme file that starts from `base`'s background, text and
/// accent, never over an existing one, and reads the folder again.
pub fn create(base: &Visuals) -> Result<(Scheme, PathBuf), String> {
    let folder = REGISTRY.with_borrow(|r| r.folder.clone()).ok_or_else(|| tr!("There is no folder for the themes").to_owned())?;
    reload();
    let failed = |error: io::Error| tr!("Cannot create the theme: {0}", error);
    fs::create_dir_all(&folder).map_err(failed)?;
    let first = tr!("My theme");
    let numbered = (2..).map(|n| format!("{first} {n}"));
    // A name the settings keep is taken too: its theme may come back.
    let name = std::iter::once(first.to_owned()).chain(numbered).find(|name| REGISTRY.with_borrow(|r| r.find(name).is_none()));
    let name = name.expect("some number is free");
    let text = starter(&name, base);
    let mut n = 1;
    let path = loop {
        let path = folder.join(if n == 1 { "my-theme.txt".to_owned() } else { format!("my-theme-{n}.txt") });
        match write_new(&path, |file| file.write_all(text.as_bytes())) {
            Ok(()) => break path,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => n += 1,
            Err(error) => return Err(failed(error)),
        }
    };
    reload();
    let scheme = Scheme::named(&name).ok_or_else(|| failed(io::Error::other(name)))?;
    Ok((scheme, path))
}

/// Makes the file at `path`, never over one there, and fills it with `write`.
/// One that cannot be filled is not left behind.
fn write_new(path: &Path, write: impl FnOnce(&mut File) -> io::Result<()>) -> io::Result<()> {
    let mut file = File::options().write(true).create_new(true).open(path)?;
    let written = write(&mut file);
    // Windows removes the file only once it is closed.
    drop(file);
    if written.is_err() {
        let _ = fs::remove_file(path);
    }
    written
}

/// The text of a new theme file: colors that need no repair, and every
/// optional key commented out with the color in use.
fn starter(name: &str, base: &Visuals) -> String {
    let background = base.panel_fill;
    let (mut ink, mut accent) = (base.text_color(), theme::accent(base));
    let mut derived = derive(background, ink, accent, &Optional::default());
    // A repaired color changes the mixed ones it is checked against: again until it holds.
    for _ in 0..8 {
        if (derived.palette.text, derived.palette.accent) == (ink, accent) {
            break;
        }
        (ink, accent) = (derived.palette.text, derived.palette.accent);
        derived = derive(background, ink, accent, &Optional::default());
    }
    let p = derived.palette;
    let mut text = String::new();
    for comment in [
        tr!("A Lumen color theme. Save this file and Lumen shows it at once."),
        tr!("Colors are #rgb or #rrggbb, and words may follow them. Lines that start with # are ignored."),
    ] {
        text += &format!("# {comment}\n");
    }
    text += &format!("name = {name}\n\n# {}\n", tr!("The three required colors:"));
    for (key, color) in [("background", background), ("text", ink), ("accent", accent)] {
        text += &format!("{key} = {}\n", hex(color));
    }
    text += &format!("\n# {}\n", tr!("Optional: remove the # of a line to set its color. Without it, Lumen mixes one from the three above."));
    // The frame is see-through in the palette; unset, it is the accent.
    for (key, color, paints) in [
        ("surface", p.surface, tr!("popups and menus")),
        ("field", p.inner, tr!("inside text fields")),
        ("button", p.widget, tr!("buttons and other controls at rest")),
        ("frame", p.accent, tr!("around buttons and windows, see-through")),
        ("border", p.border, tr!("separators, and around hovered controls")),
        ("strong", p.strong, tr!("headings and hovered text")),
        ("on_accent", p.on_accent, tr!("text on the accent")),
        ("link", p.link, tr!("links and the letters a search marks")),
        ("warning", p.warning, tr!("warnings")),
        ("error", p.error, tr!("errors")),
    ] {
        text += &format!("# {key} = {}  {paints}\n", hex(color));
    }
    text
}

/// The folder's `*.txt` files, hidden ones apart, in name order.
fn theme_files(folder: &Path) -> io::Result<Vec<PathBuf>> {
    let entries = match fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut paths = Vec::new();
    for entry in entries {
        let path = entry?.path();
        let txt = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("txt"));
        // Editors keep lock and backup files that start with a dot beside the one open.
        if txt && !file_name(&path).starts_with('.') {
            paths.push(path);
        }
    }
    paths.sort_by(|a, b| a.file_name().cmp(&b.file_name()));
    Ok(paths)
}

/// The folders the linked theme files point into, the themes folder apart: a
/// file saved there changes nothing in it.
pub fn linked_folders() -> Vec<PathBuf> {
    let Some(folder) = folder() else { return Vec::new() };
    let here = fs::canonicalize(&folder).ok();
    let mut linked = Vec::new();
    for path in theme_files(&folder).unwrap_or_default() {
        let Ok(target) = fs::read_link(&path) else { continue };
        // A link whose file is gone for now still says where it will be back.
        let target = fs::canonicalize(&path).unwrap_or_else(|_| folder.join(target));
        let Some(outside) = target.parent().and_then(|parent| fs::canonicalize(parent).ok()) else { continue };
        if Some(&outside) != here.as_ref() && !linked.contains(&outside) {
            linked.push(outside);
        }
    }
    linked
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// What a file holds: its theme's name and colors, or else the name a broken
/// one is looked up by.
struct Parsed {
    theme: Result<(String, Palette), String>,
    notes: Vec<Note>,
}

/// The file's text. The kind is checked before opening: a fifo would block.
fn contents(path: &Path) -> Result<String, Note> {
    let file = || file_name(path);
    let unreadable = |why| Note::Unreadable { file: file(), why };
    let io = |error| unreadable(Why::Io(error));
    if !fs::metadata(path).map_err(io)?.is_file() {
        return Err(unreadable(Why::NotAFile));
    }
    let mut bytes = Vec::new();
    File::open(path).and_then(|f| f.take(LIMIT + 1).read_to_end(&mut bytes)).map_err(io)?;
    if bytes.len() as u64 > LIMIT {
        return Err(Note::TooLarge { file: file() });
    }
    String::from_utf8(bytes).map_err(|_| unreadable(Why::NotUtf8))
}

fn read(path: &Path) -> Parsed {
    let stem = path.file_stem().and_then(|s| clean_name(&s.to_string_lossy())).unwrap_or_else(|| file_name(path));
    match contents(path) {
        Ok(text) => parse(&file_name(path), stem, &text),
        Err(note) => Parsed { theme: Err(stem), notes: vec![note] },
    }
}

/// The optional colors a file sets.
#[derive(Default)]
struct Optional {
    surface: Option<Color32>,
    field: Option<Color32>,
    button: Option<Color32>,
    frame: Option<Color32>,
    border: Option<Color32>,
    strong: Option<Color32>,
    on_accent: Option<Color32>,
    link: Option<Color32>,
    warning: Option<Color32>,
    error: Option<Color32>,
}

const REQUIRED: [&str; 3] = ["background", "text", "accent"];

fn parse(file: &str, stem: String, text: &str) -> Parsed {
    let mut notes = Vec::new();
    let mut name = None;
    let mut required = [None; 3];
    let mut set = Optional::default();
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut no_equals = Vec::new();
    for (number, line) in (1..).zip(text.lines().map(str::trim)).filter(|(_, line)| !line.is_empty() && !line.starts_with('#')) {
        let Some((key, value)) = line.split_once('=') else {
            no_equals.push(number);
            continue;
        };
        let (written, value) = (key.trim(), value.trim());
        let key = written.to_lowercase();
        let key = if key == "bg" { "background" } else { key.as_str() };
        if key == "name" {
            name = clean_name(value);
            continue;
        }
        let color = value.split_whitespace().next().and_then(parse_color);
        if let Some(at) = REQUIRED.iter().position(|&k| k == key) {
            required[at] = color;
            continue;
        }
        let (key, slot) = match key {
            "surface" => ("surface", &mut set.surface),
            "field" => ("field", &mut set.field),
            "button" => ("button", &mut set.button),
            "frame" => ("frame", &mut set.frame),
            "border" => ("border", &mut set.border),
            "strong" => ("strong", &mut set.strong),
            "on_accent" => ("on_accent", &mut set.on_accent),
            "link" => ("link", &mut set.link),
            "warning" => ("warning", &mut set.warning),
            "error" => ("error", &mut set.error),
            _ => {
                notes.push(Note::UnknownKey { file: file.to_owned(), key: written.to_owned() });
                continue;
            }
        };
        // A repeated key: the last one wins, also when it is no color.
        *slot = color;
        notes.retain(|note| !matches!(note, Note::NotAColor { key: k, .. } if *k == key));
        if color.is_none() {
            notes.push(Note::NotAColor { file: file.to_owned(), key });
        }
    }
    if !no_equals.is_empty() {
        notes.push(Note::NoEquals { file: file.to_owned(), lines: no_equals });
    }
    let name = name.unwrap_or(stem);
    let [Some(background), Some(ink), Some(accent)] = required else {
        let keys = REQUIRED.into_iter().zip(required).filter(|(_, color)| color.is_none()).map(|(key, _)| key).collect();
        notes.insert(0, Note::Required { file: file.to_owned(), keys });
        return Parsed { theme: Err(name), notes };
    };
    let derived = derive(background, ink, accent, &set);
    notes.extend(derived.changed.into_iter().map(|(key, from, to)| Note::Changed { name: name.clone(), key, from, to }));
    if derived.unreadable {
        notes.push(Note::Background { name: name.clone() });
    }
    Parsed { theme: Ok((name, derived.palette)), notes }
}

/// `#rgb` or `#rrggbb`, the `#` optional.
fn parse_color(word: &str) -> Option<Color32> {
    let digits = word.strip_prefix('#').unwrap_or(word);
    if !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let value = u32::from_str_radix(digits, 16).ok()?;
    let channel = |shift: u32| (value >> shift) as u8;
    match digits.len() {
        3 => Some(Color32::from_rgb((channel(8) & 0xF) * 17, (channel(4) & 0xF) * 17, (channel(0) & 0xF) * 17)),
        6 => Some(Color32::from_rgb(channel(16), channel(8), channel(0))),
        _ => None,
    }
}

fn hex(color: Color32) -> String {
    format!("#{:02x}{:02x}{:02x}", color.r(), color.g(), color.b())
}

/// `a` moved toward `b` by `t`, each sRGB channel rounded.
fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let channel = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * t).round() as u8;
    Color32::from_rgb(channel(a.r(), b.r()), channel(a.g(), b.g()), channel(a.b(), b.b()))
}

/// The lightest or darkest step of `color` that `score` accepts (1 or more),
/// the fewest steps from it. `Err` holds the best try when none does.
fn nudge(color: Color32, score: impl Fn(Color32) -> f32) -> Result<Color32, Color32> {
    let mut best = (score(color), color);
    if best.0 >= 1.0 {
        return Ok(color);
    }
    for step in 1..=100 {
        for pole in [Color32::WHITE, Color32::BLACK] {
            let tried = mix(color, pole, step as f32 / 100.0);
            let got = score(tried);
            if got >= 1.0 {
                return Ok(tried);
            }
            if got > best.0 {
                best = (got, tried);
            }
        }
    }
    Err(best.1)
}

/// How close `color` comes to reading at [`theme::READABLE`] on all of `under`.
fn reads_on(color: Color32, under: &[Color32]) -> f32 {
    under.iter().map(|&u| contrast(color, u) / theme::READABLE).fold(f32::MAX, f32::min)
}

/// How close the accent of `palette` comes to the limits theme.rs' tests hold
/// every built-in scheme to: 1 or more meets them all. `selected` is the
/// contrast of selected text.
fn accent_score(palette: &Palette, selected: f32) -> f32 {
    let v = palette.visuals();
    let (panel, popup, field) = (v.panel_fill, v.window_fill, v.extreme_bg_color);
    let (text, strong) = (v.text_color(), v.strong_text_color());
    let mut score = f32::MAX;
    let mut need = |got: f32, limit: f32| score = score.min(got / limit);
    for under in [panel, popup] {
        let row = over(theme::row_picked(&v), under);
        need(contrast(text, row), 3.5);
        need(contrast(strong, row), theme::READABLE);
    }
    for under in [panel, popup, field] {
        need(contrast(strong, under), theme::READABLE);
        need(contrast(strong, over(theme::lit_fill(&v), under)), theme::READABLE);
    }
    need(contrast(over(theme::lit_fill(&v), panel), panel), 1.5);
    for ((fill, ink), under) in [(theme::rename_text_selection(&v), v.text_edit_bg_color()), (theme::popup_text_selection(&v), popup)] {
        let behind = over(fill, under);
        need(contrast(ink, behind), selected);
        // Lit more than a hovered row, not just as much.
        let (lit, hovered) = (contrast(behind, under), contrast(over(theme::row_hover(&v), under), under));
        need(if lit > hovered { 1.0 } else { 0.99 * lit / hovered }, 1.0);
    }
    let track = theme::solid_bar_track(&v);
    let used = theme::bar_used(&v);
    need(contrast(track, panel), 1.2);
    need(contrast(used, track), 2.3);
    need(contrast(theme::on_bar_used(&v), used), theme::READABLE);
    need(contrast(strong, track), theme::READABLE);
    score
}

struct Derived {
    palette: Palette,
    /// The written colors changed for contrast: key, from, to.
    changed: Vec<(&'static str, Color32, Color32)>,
    /// Some limit could not be met on this background.
    unreadable: bool,
}

/// The colors being repaired.
#[derive(Default)]
struct Repair {
    changed: Vec<(&'static str, Color32, Color32)>,
    unreadable: bool,
}

impl Repair {
    /// The written color, else the mixed one, moved until `score` accepts it.
    fn settle(&mut self, key: &'static str, written: Option<Color32>, mixed: Color32, score: impl Fn(Color32) -> f32) -> Color32 {
        let color = nudge(written.unwrap_or(mixed), score).unwrap_or_else(|best| {
            self.unreadable = true;
            best
        });
        self.note(key, written, color);
        color
    }

    fn note(&mut self, key: &'static str, written: Option<Color32>, used: Color32) {
        if let Some(from) = written.filter(|&from| from != used) {
            self.changed.push((key, from, used));
        }
    }
}

/// The text's contrast on the background, tried in turn. A text that only just
/// reads can leave no accent that meets the limits (a picked row dims it, and a
/// faint disk bar's track is mixed from it): then it is moved further.
const TEXT_TARGETS: [f32; 5] = [theme::READABLE, 5.5, 7.0, 9.0, 12.0];

/// A whole palette from the three required colors and the ones `set`, repaired
/// for contrast. The background never changes.
fn derive(background: Color32, text: Color32, accent: Color32, set: &Optional) -> Derived {
    let first = derive_at(TEXT_TARGETS[0], background, text, accent, set);
    if !first.unreadable {
        return first;
    }
    let further = TEXT_TARGETS[1..].iter().map(|&target| derive_at(target, background, text, accent, set));
    further.into_iter().find(|d| !d.unreadable).unwrap_or(first)
}

/// [`derive`] with the text at `target` contrast, or as near as it gets.
fn derive_at(target: f32, background: Color32, text: Color32, accent: Color32, set: &Optional) -> Derived {
    let channel = |v: u8| f32::from(v) / 255.0;
    let dark = 0.2126 * channel(background.r()) + 0.7152 * channel(background.g()) + 0.0722 * channel(background.b()) <= 0.5;
    let pole = if dark { Color32::WHITE } else { Color32::BLACK };
    let mut repair = Repair::default();

    let written = text;
    let text = nudge(written, |c| contrast(c, background) / target).unwrap_or_else(|best| best);
    // Even where the target is out of reach, every background takes a readable text.
    repair.note("text", Some(written), text);
    let surface = repair.settle("surface", set.surface, mix(background, text, 0.05), |c| reads_on(text, &[c]));
    let field = if dark { mix(background, Color32::BLACK, 0.3) } else { mix(background, Color32::WHITE, 0.6) };
    let field = repair.settle("field", set.field, field, |c| reads_on(text, &[c]));
    let mixed_strong = mix(text, pole, 0.6);
    let strong = nudge(set.strong.unwrap_or(mixed_strong), |c| reads_on(c, &[background, surface, field])).unwrap_or_else(|best| {
        repair.unreadable = true;
        best
    });

    let on_accent_for = |accent: Color32| {
        let mixed = [mix(background, accent, 0.08), Color32::WHITE, Color32::BLACK].into_iter();
        let mixed = mixed.max_by(|a, b| contrast(*a, accent).total_cmp(&contrast(*b, accent))).unwrap_or(pole);
        nudge(set.on_accent.unwrap_or(mixed), |c| reads_on(c, &[accent])).unwrap_or_else(|best| best)
    };
    // What the accent's limits look at; the colors mixed from it come after.
    let with = |accent: Color32, strong: Color32| Palette {
        dark,
        background,
        surface,
        inner: field,
        widget: background,
        frame: accent,
        border: background,
        text,
        strong,
        accent,
        on_accent: on_accent_for(accent),
        link: accent,
        warning: accent,
        error: accent,
    };
    // The written or mixed strong first, and the pole before the accent moves.
    // A written strong gives way to the pole only when no accent goes with it.
    let strongs: &[&[Color32]] = if set.strong.is_some() { &[&[strong], &[strong, pole]] } else { &[&[strong, pole]] };
    let mut best = (accent, strong);
    let mut found = None;
    'search: for &strongs in strongs {
        for selected in [7.0, theme::READABLE] {
            let score = |a: Color32, s: Color32| accent_score(&with(a, s), selected);
            let pick = |a: Color32| strongs.iter().copied().find(|&s| score(a, s) >= 1.0);
            let tried = nudge(accent, |a| strongs.iter().map(|&s| score(a, s)).fold(f32::MIN, f32::max));
            match tried {
                Ok(a) => {
                    found = pick(a).map(|s| (a, s));
                    break 'search;
                }
                Err(a) => {
                    let s = strongs.iter().copied().max_by(|&x, &y| score(a, x).total_cmp(&score(a, y)));
                    best = (a, s.unwrap_or(strong));
                }
            }
        }
    }
    let (accent_used, strong) = found.unwrap_or_else(|| {
        repair.unreadable = true;
        best
    });
    repair.note("strong", set.strong, strong);
    repair.note("accent", Some(accent), accent_used);
    let accent = accent_used;

    // Less accent while the button stands out from the background as more than a button.
    let mut share = 14_u8;
    while share > 0 && contrast(mix(background, accent, f32::from(share) / 100.0), background) >= 1.3 {
        share -= 1;
    }
    let button = repair.settle("button", set.button, mix(background, accent, f32::from(share) / 100.0), |c| reads_on(text, &[c]));
    let on_accent = on_accent_for(accent);
    repair.note("on_accent", set.on_accent, on_accent);
    let mut palette = with(accent, strong);
    let v = palette.visuals();
    let rows = [panel_row(&v, background), panel_row(&v, surface)];
    let link = repair.settle("link", set.link, mix(accent, text, 0.3), |c| {
        rows.iter().map(|&row| contrast(c, row) / 2.0).fold(reads_on(c, &[background, surface]), f32::min)
    });
    let on_both = |c| reads_on(c, &[background, surface]);
    let warning = repair.settle("warning", set.warning, theme::hex(0xE5C07B), on_both);
    let error = repair.settle("error", set.error, theme::hex(0xE06C75), on_both);

    palette.widget = button;
    palette.frame = theme::see_through(set.frame.unwrap_or(accent));
    palette.border = set.border.unwrap_or_else(|| mix(background, text, 0.25));
    palette.on_accent = on_accent;
    palette.link = link;
    palette.warning = warning;
    palette.error = error;
    Derived { palette, changed: repair.changed, unreadable: repair.unreadable }
}

/// A picked row as it shows on `under`.
fn panel_row(v: &Visuals, under: Color32) -> Color32 {
    over(theme::row_picked(v), under)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    use eframe::egui::{self, Color32, Theme, Visuals};

    use super::*;
    use crate::config::Config;
    use crate::i18n::{Lang, set};
    use crate::ui::theme::{self, contrast, over};

    /// A themes folder of the test's own, removed when the test ends.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            Self(crate::fs::ops::tests::fresh_fixture(&format!("themes-{name}")).join("themes"))
        }

        fn write(&self, file: &str, bytes: impl AsRef<[u8]>) {
            fs::create_dir_all(&self.0).unwrap();
            fs::write(self.0.join(file), bytes).unwrap();
        }

        fn open(&self) {
            open(self.0.clone());
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(self.0.parent().unwrap());
        }
    }

    const DARK: &str = "background = #101418\ntext = #c8ccd4\naccent = #3b82c4\n";
    const LIGHT: &str = "background = #f0f0f0\ntext = #303840\naccent = #1f5fbf\n";

    fn rgb(hex: u32) -> Color32 {
        Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
    }

    fn names() -> Vec<&'static str> {
        listed().into_iter().map(Scheme::name).collect()
    }

    fn scheme(name: &str) -> Scheme {
        listed().into_iter().find(|s| s.name() == name).unwrap_or_else(|| panic!("no theme {name}: {:?}, {:?}", names(), notes()))
    }

    fn look(name: &str) -> Visuals {
        scheme(name).visuals(Theme::Dark)
    }

    /// The colors a file can set, where each shows, in the keys' order.
    fn colors(v: &Visuals) -> [Color32; 13] {
        [
            v.panel_fill,
            v.widgets.noninteractive.fg_stroke.color,
            v.selection.bg_fill,
            v.window_fill,
            v.extreme_bg_color,
            v.widgets.inactive.bg_fill,
            v.window_stroke.color,
            v.widgets.noninteractive.bg_stroke.color,
            v.widgets.active.fg_stroke.color,
            v.selection.stroke.color,
            v.hyperlink_color,
            v.warn_fg_color,
            v.error_fg_color,
        ]
    }

    fn glassy(hex: u32) -> Color32 {
        let c = rgb(hex);
        Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), 0x99)
    }

    #[test]
    fn the_three_required_colors_give_a_dark_theme_with_the_mixed_ones() {
        let folder = Folder::new("dark");
        folder.write("Night sea.txt", DARK);
        folder.open();
        assert_eq!(notes(), Vec::<String>::new());
        assert_eq!(names(), ["Night sea"], "named after its file");
        let v = look("Night sea");
        assert!(v.dark_mode);
        assert_eq!(scheme("Night sea").visuals(Theme::Light), v, "the same whatever the system uses");
        assert_eq!(scheme("Night sea").scene(), None);
        assert!(!is_missing(scheme("Night sea")));
        let expected = [
            rgb(0x101418), rgb(0xC8CCD4), rgb(0x3B82C4), rgb(0x191D21), rgb(0x0B0E11), rgb(0x162330), glassy(0x3B82C4),
            rgb(0x3E4247), rgb(0xE9EBEE), rgb(0x000000), rgb(0x6598C9), rgb(0xE5C07B), rgb(0xE06C75),
        ];
        assert_eq!(colors(&v), expected);
    }

    #[test]
    fn the_three_required_colors_give_a_light_theme_with_the_mixed_ones() {
        let folder = Folder::new("light");
        folder.write("day.txt", LIGHT);
        folder.open();
        assert_eq!(notes(), Vec::<String>::new(), "a mixed color that had to be repaired is not reported");
        let v = look("day");
        assert!(!v.dark_mode);
        let mut expected = [
            rgb(0xF0F0F0), rgb(0x303840), rgb(0x1F5FBF), rgb(0xE6E7E7), rgb(0xF9F9F9), rgb(0xD3DCE9), glassy(0x1F5FBF),
            rgb(0xC0C2C4), rgb(0x13161A), rgb(0xFFFFFF), rgb(0x245399), rgb(0), rgb(0),
        ];
        // The dark theme's warning and error do not read on a light background: repaired.
        for i in [11, 12] {
            expected[i] = colors(&v)[i];
            for under in [v.panel_fill, v.window_fill] {
                assert!(contrast(expected[i], under) >= 4.5);
            }
        }
        assert_eq!(colors(&v), expected);
        assert_ne!(v.warn_fg_color, rgb(0xE5C07B));
        assert_ne!(v.error_fg_color, rgb(0xE06C75));
    }

    #[test]
    fn each_optional_key_lands_on_its_place() {
        let optional = [
            ("surface", 0x1C2228, 3), ("field", 0x050608, 4), ("button", 0x202830, 5), ("frame", 0xFF8800, 6), ("border", 0x445566, 7),
            ("strong", 0xFFFFFF, 8), ("on_accent", 0x000000, 9), ("link", 0x88CCFF, 10), ("warning", 0xFFCC00, 11), ("error", 0xFF7788, 12),
        ];
        let folder = Folder::new("optional");
        folder.write("plain.txt", DARK);
        for (key, value, _) in optional {
            folder.write(&format!("{key}.txt"), format!("{DARK}{key} = #{value:06x}\n"));
        }
        folder.open();
        assert_eq!(notes(), Vec::<String>::new());
        let plain = colors(&look("plain"));
        for (key, value, at) in optional {
            let mut expected = plain;
            expected[at] = if key == "frame" { glassy(value) } else { rgb(value) };
            assert_eq!(colors(&look(key)), expected, "{key}");
        }
    }

    #[test]
    fn a_file_is_read_as_a_hand_writes_it() {
        let folder = Folder::new("handwritten");
        let text = "\u{feff}# A comment = not a key\r\n\r\n  NAME  =  Sea = blue  \r\n BG = 123 the night\r\nText=CCCCDD   # words\r\naccent = #000000\r\nAccent =\t38c  lighter\r\n";
        folder.write("x.TXT", text);
        folder.write("notes.md", "not a theme");
        folder.open();
        assert_eq!(notes(), Vec::<String>::new());
        assert_eq!(names(), ["Sea = blue"], "the whole value is the name, only *.txt are themes");
        let v = look("Sea = blue");
        assert_eq!(&colors(&v)[..3], [rgb(0x112233), rgb(0xCCCCDD), rgb(0x3388CC)], "the last accent wins");
        assert_eq!(Scheme::named("  SEA = BLUE "), Some(scheme("Sea = blue")), "any case");
    }

    #[test]
    fn a_missing_or_bad_required_color_gives_a_note_and_no_theme() {
        let folder = Folder::new("required");
        folder.write("a.txt", "text = #c8ccd4\naccent = #3b82c4\n");
        folder.write("b.txt", "background = #10141\ntext = red\naccent = #3b82c4ff\n");
        folder.write("c.txt", "");
        folder.open();
        assert_eq!(names(), Vec::<&str>::new());
        assert_eq!(notes(), [
            "a.txt: the file cannot be used, these are missing or not colors: background",
            "b.txt: the file cannot be used, these are missing or not colors: background, text, accent",
            "c.txt: the file cannot be used, these are missing or not colors: background, text, accent",
        ]);
    }

    #[test]
    fn a_bad_optional_color_and_an_unknown_key_give_a_note_and_the_rest_is_used() {
        let folder = Folder::new("unknown");
        folder.write("plain.txt", DARK);
        folder.write("odd.txt", format!("{DARK}surface = dark\nShadow = #000\n"));
        folder.open();
        assert_eq!(notes(), ["odd.txt: surface is not a color, a mixed one is used", "odd.txt: unknown key Shadow"]);
        assert_eq!(look("odd"), look("plain"));
    }

    #[test]
    fn lines_without_an_equals_sign_are_told_once_per_file() {
        let folder = Folder::new("no-equals");
        folder.write("one.txt", format!("\n   \n# no equals\n{DARK}surface #ff0000\n"));
        folder.write("prose.txt", "a\nb\nc\nd\ne\nf\n");
        folder.write("six.txt", format!("a\nb\n{DARK}c\n\nd\ne\n"));
        folder.open();
        assert_eq!(notes(), [
            "one.txt: lines without = are ignored: 7",
            "prose.txt: the file cannot be used, these are missing or not colors: background, text, accent",
            "prose.txt: lines without = are ignored: 1, 2, 3, 4, 5…",
            "six.txt: lines without = are ignored: 1, 2, 6, 8, 9",
        ]);
        assert_eq!(names(), ["one", "six"], "the rest is used");
    }

    #[test]
    fn a_theme_file_that_cannot_be_written_whole_is_not_left_behind() {
        let folder = Folder::new("half-written");
        folder.write("kept.txt", DARK);
        let path = folder.path().join("my-theme.txt");
        let failed = write_new(&path, |file| file.write_all(b"name = My").and(Err(io::Error::other("disk full"))));
        assert_eq!(failed.unwrap_err().to_string(), "disk full");
        assert!(!path.exists());
        // One that was there is never touched.
        let taken = write_new(&folder.path().join("kept.txt"), |_| panic!("not opened"));
        assert_eq!(taken.unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read_to_string(folder.path().join("kept.txt")).unwrap(), DARK);
        write_new(&path, |file| file.write_all(DARK.as_bytes())).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), DARK);
    }

    #[test]
    fn a_built_ins_name_and_one_already_taken_are_skipped() {
        let folder = Folder::new("taken");
        folder.write("a.txt", format!("name = dracula\n{DARK}"));
        folder.write("aurora.txt", DARK);
        folder.write("b.txt", format!("name = Mine\n{DARK}"));
        folder.write("c.txt", format!("name = MINE\n{LIGHT}"));
        folder.open();
        assert_eq!(names(), ["Mine"]);
        assert!(look("Mine").dark_mode, "the first file's");
        assert_eq!(notes(), [
            "a.txt: the name dracula is already taken, so this theme is skipped",
            "aurora.txt: the name aurora is already taken, so this theme is skipped",
            "c.txt: the name MINE is already taken, so this theme is skipped",
        ]);
        assert_eq!(Scheme::named("dracula"), Some(Scheme::Dracula));
    }

    #[test]
    fn the_themes_are_listed_by_name() {
        let folder = Folder::new("order");
        folder.write("1.txt", format!("name = zulu\n{DARK}"));
        folder.write("2.txt", format!("name = Alpha\n{DARK}"));
        folder.write("3.txt", format!("name = mike\n{DARK}"));
        folder.open();
        assert_eq!(names(), ["Alpha", "mike", "zulu"]);
        assert_eq!(super::folder().as_deref(), Some(folder.path()));
    }

    #[test]
    fn a_file_too_large_or_not_utf8_or_not_a_file_gives_a_note() {
        let folder = Folder::new("unreadable");
        let mut large = DARK.to_owned();
        large += &"#".repeat(64 * 1024 - large.len());
        folder.write("fits.txt", &large);
        folder.write("large.txt", large + "#");
        folder.write("latin.txt", [DARK.as_bytes(), b"name = Dise\xf1o\n"].concat());
        fs::create_dir_all(folder.path().join("sub.txt")).unwrap();
        folder.open();
        assert_eq!(names(), ["fits"]);
        assert_eq!(notes(), [
            "large.txt: the file is too large, the limit is 64 KiB",
            "latin.txt: cannot be read: it is not UTF-8 text",
            "sub.txt: cannot be read: it is not a file",
        ]);
    }

    #[cfg(unix)]
    #[test]
    fn a_fifo_is_noted_without_waiting_for_it_and_a_link_is_followed() {
        let folder = Folder::new("links");
        folder.write("kept", DARK);
        std::os::unix::fs::symlink(folder.path().join("kept"), folder.path().join("linked.txt")).unwrap();
        let pipe = std::ffi::CString::new(folder.path().join("pipe.txt").into_os_string().into_encoded_bytes()).unwrap();
        // SAFETY: a NUL-terminated path that lives through the call.
        assert_eq!(unsafe { libc::mkfifo(pipe.as_ptr(), 0o600) }, 0);
        folder.open();
        assert_eq!(names(), ["linked"]);
        assert_eq!(notes(), ["pipe.txt: cannot be read: it is not a file"]);
    }

    #[test]
    fn a_missing_folder_has_no_themes_and_no_notes() {
        let folder = Folder::new("none");
        folder.open();
        assert!(names().is_empty() && notes().is_empty(), "{:?}", notes());
        assert!(!folder.path().exists(), "reading does not make it");
        let (scheme, path) = create(&Visuals::dark()).unwrap();
        assert_eq!((path, listed()), (folder.path().join("my-theme.txt"), vec![scheme]), "creating one does");
    }

    #[test]
    fn a_broken_file_keeps_the_last_good_colors_and_recovers() {
        let folder = Folder::new("broken");
        folder.write("mine.txt", format!("name = Keeper\n{DARK}"));
        folder.open();
        let (kept, good) = (scheme("Keeper"), look("Keeper"));
        // Half-written, emptied and not text: all keep the colors.
        for bytes in [&b"name = Keeper\nbackground = #fff"[..], b"", b"\xff\xfe\x00"] {
            folder.write("mine.txt", bytes);
            reload();
            assert_eq!(listed(), [kept], "{bytes:?}");
            assert_eq!(kept.visuals(Theme::Dark), good, "{bytes:?}");
            assert!(!is_missing(kept));
            assert_eq!(notes().len(), 1, "{:?}", notes());
            assert!(notes()[0].starts_with("mine.txt: "), "{:?}", notes());
        }
        // Renamed and still broken: found by its name.
        fs::remove_file(folder.path().join("mine.txt")).unwrap();
        folder.write("other.txt", "name = keeper\nbackground = #fff\n");
        reload();
        assert_eq!((listed(), kept.visuals(Theme::Dark)), (vec![kept], good));
        folder.write("other.txt", format!("name = Keeper\n{LIGHT}"));
        reload();
        assert_eq!(notes(), Vec::<String>::new());
        assert!(!kept.visuals(Theme::Dark).dark_mode, "the new colors");
    }

    #[test]
    fn a_broken_file_does_not_take_the_name_from_a_good_one() {
        let folder = Folder::new("broken-name");
        folder.write("z.txt", format!("name = a\n{DARK}"));
        folder.open();
        folder.write("a.txt", "");
        reload();
        assert_eq!(names(), ["a"]);
        assert_eq!(notes(), ["a.txt: the file cannot be used, these are missing or not colors: background, text, accent"]);
    }

    #[test]
    fn a_deleted_file_looks_like_lumen_keeps_its_name_and_comes_back_with_the_file() {
        let folder = Folder::new("deleted");
        folder.write("gone.txt", format!("name = Gone Fishing\n{DARK}"));
        folder.open();
        let chosen = scheme("Gone Fishing");
        let good = chosen.visuals(Theme::Dark);
        fs::remove_file(folder.path().join("gone.txt")).unwrap();
        reload();
        assert!(listed().is_empty() && notes().is_empty());
        assert!(is_missing(chosen) && !is_missing(Scheme::Lumen));
        for theme in [Theme::Dark, Theme::Light] {
            assert_eq!(chosen.visuals(theme), Scheme::Lumen.visuals(theme), "{theme:?}");
        }
        assert_eq!(chosen.name(), "Gone Fishing");
        let config = Config::parse("color_scheme = gone fishing\nlight_scheme = Gone Fishing\ndark_scheme = Gone Fishing\n");
        assert_eq!((config.schemes.scheme, config.schemes.light, config.schemes.dark), (chosen, chosen, chosen));
        let written = config.to_text();
        assert!(written.contains("color_scheme = Gone Fishing\n") && written.contains("dark_scheme = Gone Fishing\n"), "{written}");
        assert_eq!(Config::parse(&written).schemes, config.schemes);
        folder.write("back.txt", format!("name = Gone Fishing\n{DARK}"));
        reload();
        assert_eq!((listed(), chosen.visuals(Theme::Dark)), (vec![chosen], good));
    }

    #[test]
    fn a_name_kept_by_the_settings_takes_the_files_spelling() {
        let folder = Folder::new("spelling");
        let chosen = Scheme::named("quiet one").unwrap();
        assert!(is_missing(chosen));
        folder.write("q.txt", format!("name = Quiet One\n{DARK}"));
        folder.open();
        assert_eq!((listed(), chosen.name()), (vec![chosen], "Quiet One"));
        assert_eq!(Scheme::named(""), None);
        assert_eq!(Scheme::named("  "), None);
    }

    #[test]
    fn written_colors_changed_for_contrast_are_reported_and_mixed_ones_are_not() {
        let hex = |c: Color32| format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b());
        let folder = Folder::new("changed");
        folder.write("faint.txt", format!("name = Faint\n{DARK}link = #101418\n"));
        folder.open();
        let v = look("Faint");
        assert_eq!(notes(), [format!("Faint: link was changed from #101418 to {} so it can be read", hex(v.hyperlink_color))]);
        let read = contrast(v.hyperlink_color, v.window_fill);
        assert!((4.5..4.8).contains(&read), "changed as little as it can be: {read:.2}");
        fs::remove_file(folder.path().join("faint.txt")).unwrap();
        // A text that only just reads leaves no accent for the limits: it is moved further.
        folder.write("dim.txt", "name = Dim\nbackground = #101418\ntext = #202428\naccent = #3b82c4\n");
        reload();
        let v = look("Dim");
        let (text, accent) = (v.text_color(), v.selection.bg_fill);
        assert_eq!(notes(), [
            format!("Dim: text was changed from #202428 to {} so it can be read", hex(text)),
            format!("Dim: accent was changed from #3b82c4 to {} so it can be read", hex(accent)),
        ]);
        assert_eq!(holds_the_limits(&v), Ok(()));
    }

    #[test]
    fn a_written_strong_no_accent_goes_with_gives_way_to_the_pole() {
        let folder = Folder::new("strong");
        folder.write("weak.txt", format!("name = Weak\n{DARK}strong = #848484\n"));
        folder.open();
        assert_eq!(notes(), ["Weak: strong was changed from #848484 to #ffffff so it can be read"]);
        let v = look("Weak");
        assert_eq!((v.strong_text_color(), v.selection.bg_fill), (Color32::WHITE, rgb(0x3B82C4)));
        assert_eq!(holds_the_limits(&v), Ok(()));
    }

    #[test]
    fn the_notes_follow_the_language() {
        let folder = Folder::new("spanish");
        folder.write("a.txt", "");
        folder.open();
        set(Lang::Es);
        let spanish = notes();
        set(Lang::En);
        assert_eq!(spanish, ["a.txt: el archivo no se puede usar, faltan o no son colores: background, text, accent"]);
    }

    /// The limits theme.rs' tests hold every built-in scheme to, and those of D8.
    fn holds_the_limits(v: &Visuals) -> Result<(), String> {
        let (panel, popup, field) = (v.panel_fill, v.window_fill, v.extreme_bg_color);
        let (text, strong, link) = (v.text_color(), v.strong_text_color(), v.hyperlink_color);
        let need = |what: &str, ratio: f32, limit: f32| if ratio >= limit { Ok(()) } else { Err(format!("{what} {ratio:.2} < {limit}")) };
        for (place, under) in [("panel", panel), ("popup", popup), ("field", field)] {
            need(&format!("text on {place}"), contrast(text, under), 4.5)?;
            need(&format!("strong on {place}"), contrast(strong, under), 4.5)?;
            need(&format!("lit text on {place}"), contrast(strong, over(theme::lit_fill(v), under)), 4.5)?;
        }
        need("text on button", contrast(text, v.widgets.inactive.bg_fill), 4.5)?;
        for (place, under) in [("panel", panel), ("popup", popup)] {
            let row = over(theme::row_picked(v), under);
            need(&format!("text on a picked row, {place}"), contrast(text, row), 3.5)?;
            need(&format!("strong on a picked row, {place}"), contrast(strong, row), 4.5)?;
            need(&format!("link on a picked row, {place}"), contrast(link, row), 2.0)?;
            need(&format!("link on {place}"), contrast(link, under), 4.5)?;
            need(&format!("warning on {place}"), contrast(v.warn_fg_color, under), 4.5)?;
            need(&format!("error on {place}"), contrast(v.error_fg_color, under), 4.5)?;
        }
        for ((fill, ink), under) in [(theme::rename_text_selection(v), v.text_edit_bg_color()), (theme::popup_text_selection(v), popup)] {
            let behind = over(fill, under);
            need("selected text", contrast(ink, behind), 4.5)?;
            if contrast(behind, under) <= contrast(over(theme::row_hover(v), under), under) {
                return Err("a selection lit no more than a hovered row".to_owned());
            }
        }
        need("the lit part", contrast(over(theme::lit_fill(v), panel), panel), 1.5)?;
        let track = theme::solid_bar_track(v);
        need("the bar's empty part", contrast(track, panel), 1.2)?;
        need("the bar's used part", contrast(theme::bar_used(v), track), 2.3)?;
        need("the percent in the used part", contrast(theme::on_bar_used(v), theme::bar_used(v)), 4.5)?;
        need("the percent on the track", contrast(strong, track), 4.5)?;
        need("text on the accent", contrast(theme::on_accent(v), theme::accent(v)), 4.5)
    }

    const ACCENTS: [u32; 12] = [0xFF0000, 0x00FF00, 0x0000FF, 0xFFFF00, 0xFF00FF, 0x00FFFF, 0xFF8800, 0x000000, 0xFFFFFF, 0x808080, 0x7A4A96, 0x52DAA6];

    /// One theme file for each background, text and accent, all read at once.
    fn sweep(folder: &Folder, backgrounds: &[u32], texts: impl Fn(u32) -> [u32; 3]) -> Vec<(String, Visuals)> {
        for &bg in backgrounds {
            for text in texts(bg) {
                for accent in ACCENTS {
                    let name = format!("{bg:06x} {text:06x} {accent:06x}");
                    folder.write(&format!("{name}.txt"), format!("bg = {bg:06x}\ntext = {text:06x}\naccent = {accent:06x}\n"));
                }
            }
        }
        folder.open();
        assert_eq!(listed().len(), backgrounds.len() * 3 * ACCENTS.len());
        listed().into_iter().map(|s| (s.name().to_owned(), s.visuals(Theme::Dark))).collect()
    }

    #[test]
    fn any_colors_on_a_dark_or_light_background_hold_every_limit() {
        let folder = Folder::new("sweep");
        let backgrounds = [
            0x000000, 0x101418, 0x1E1E2E, 0x282A36, 0x333333, 0x0A1F12, 0x2A0E1E, 0x001B33,
            0xFFFFFF, 0xF5F5F5, 0xFDF6E3, 0xE0E8FF, 0xFFF0F0, 0xDDDDDD, 0xC8D8C8,
        ];
        // A readable text, a saturated one and one that does not read at all.
        let looks = sweep(&folder, &backgrounds, |bg| if rgb(bg).g() < 128 { [0xD0D0D0, 0x40C0FF, bg] } else { [0x303030, 0x803000, bg] });
        for (name, v) in looks {
            assert_eq!(holds_the_limits(&v), Ok(()), "{name}");
        }
        assert!(notes().iter().all(|n| n.contains(" was changed from ")), "{:?}", notes().iter().find(|n| !n.contains(" was changed from ")));
    }

    #[test]
    fn a_mid_grey_background_never_panics_and_says_when_it_cannot_be_read_on() {
        let folder = Folder::new("grey");
        let looks = sweep(&folder, &[0x6E6E6E, 0x767676, 0x777777, 0x808080, 0x8C8C8C, 0x999999], |bg| [0x000000, 0xFFFFFF, bg]);
        let notes = notes();
        let mut failed = 0;
        for (name, v) in looks {
            let note = format!("{name}: no text reads well on this background");
            match holds_the_limits(&v) {
                Ok(()) => assert!(!notes.contains(&note), "{name}: a note with every limit held"),
                Err(limit) => {
                    failed += 1;
                    assert!(notes.contains(&note), "{name}: {limit}, and no note");
                }
            }
        }
        assert!(failed > 0, "some grey leaves a limit unmet");
    }

    #[test]
    fn a_theme_is_created_from_every_built_in_without_notes_or_overwriting() {
        let folder = Folder::new("create");
        folder.write("my-theme.txt", "# mine, not to be touched");
        folder.write("taken.txt", format!("name = my theme 2\n{DARK}"));
        folder.open();
        let mut made = Vec::new();
        for base in Scheme::ALL {
            for theme in [Theme::Dark, Theme::Light] {
                let v = base.visuals(theme);
                let (scheme, path) = create(&v).unwrap();
                made.push((scheme, path.clone()));
                let n = made.len() + 1;
                assert_eq!(path, folder.path().join(format!("my-theme-{n}.txt")), "{base:?} {theme:?}");
                let name = if n == 2 { "My theme".to_owned() } else { format!("My theme {n}") };
                assert_eq!(scheme.name(), name, "{base:?} {theme:?}: a name not in use");
                assert!(listed().contains(&scheme) && !is_missing(scheme));
                assert_eq!(notes().len(), 1, "{base:?} {theme:?}: only the broken file's {:?}", notes());
                let new = scheme.visuals(theme);
                assert_eq!((new.dark_mode, new.panel_fill), (v.dark_mode, v.panel_fill), "{base:?} {theme:?}");
                assert_eq!(holds_the_limits(&new), Ok(()), "{base:?} {theme:?}");
            }
        }
        assert_eq!(fs::read_to_string(folder.path().join("my-theme.txt")).unwrap(), "# mine, not to be touched");
        // Every optional line, its # taken off, sets the color already in use.
        for (scheme, path) in made {
            let text = fs::read_to_string(&path).unwrap();
            let before = scheme.visuals(Theme::Dark);
            let keys = ["surface", "field", "button", "frame", "border", "strong", "on_accent", "link", "warning", "error"];
            let mut all = text.clone();
            for key in keys {
                let line = format!("\n# {key} = #");
                assert!(all.contains(&line), "{key} in {text}");
                all = all.replace(&line, &format!("\n{key} = #"));
            }
            fs::write(&path, all).unwrap();
            reload();
            assert_eq!(notes().len(), 1, "{:?}", notes());
            assert_eq!(scheme.visuals(Theme::Dark), before, "{text}");
        }
    }

    #[test]
    fn a_theme_cannot_be_created_without_a_folder() {
        assert!(create(&egui::Visuals::dark()).is_err());
    }
}
