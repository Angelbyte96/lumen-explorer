//! Settings kept between runs, in a plain text file (`~/.config/lumen/config`,
//! `%APPDATA%\lumen\config` on Windows):
//! one `key = value` per line, readable and editable by hand.
//! Unknown keys and broken lines are ignored, so a bad edit never stops Lumen.
//! Unknown keys are written back on save: they may be a newer Lumen's.

use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};

use crate::appearance::{Appearance, BackdropMotion, FONT_SIZES, INSPECTOR_FONT_SIZES, InspectorLayout, SPACINGS};
use crate::behavior::{Behavior, CharKey, NewTab, Startup};
use crate::i18n::Language;
use crate::app::{Sort, SortColumn};
use crate::folder_views::{FolderViews, Look, Rule, Scope};
use crate::places::{VISIT_LIMIT, Visit};
use crate::ui::theme::{Scheme, Schemes};
use crate::ui::file_list::{ALL_SHOWN, DEFAULT_ORDER, DEFAULT_WIDTHS, MIN_WIDTH, Order, Shown, Widths};
use crate::ui::view_size::ViewSize;

#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    pub sort: Sort,
    pub show_hidden: bool,
    pub sidebar: bool,
    pub preview: bool,
    /// Inner size of the window in points; `None` for the default size.
    pub window: Option<[f32; 2]>,
    /// Whether the window was maximized; `window` then stays its restored size.
    pub maximized: bool,
    pub bookmarks: Vec<PathBuf>,
    /// The view slider's position: Details, Tree, List or the icon size.
    pub view: ViewSize,
    /// The tabs' folders of the last window closed, in bar order, and the
    /// one on screen: what `--restore` opens.
    pub tabs: Vec<PathBuf>,
    pub active_tab: usize,
    /// The list's column widths, in the list's column order.
    pub columns: Widths,
    /// Which of the list's columns are shown.
    pub shown_columns: Shown,
    /// The list's columns from left to right.
    pub column_order: Order,
    /// Folders visited, for the quick jump. Written when Lumen closes.
    pub visited: Vec<Visit>,
    /// Saved view settings per folder; `view` and `sort` are the default.
    pub folder_views: FolderViews,
    /// The color schemes chosen in the Options window.
    pub schemes: Schemes,
    /// The Options window's behavior options.
    pub behavior: Behavior,
    /// The Options window's appearance options: scale, spacing, corners,
    /// animations and tooltips.
    pub appearance: Appearance,
    /// The file's lines whose key this version does not know, in their order:
    /// going back to an older Lumen keeps the newer one's settings.
    pub unknown: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            sort: Sort::default(),
            show_hidden: false,
            sidebar: true,
            preview: false,
            window: None,
            maximized: false,
            bookmarks: Vec::new(),
            view: ViewSize::default(),
            tabs: Vec::new(),
            active_tab: 0,
            columns: DEFAULT_WIDTHS,
            shown_columns: ALL_SHOWN,
            column_order: DEFAULT_ORDER,
            visited: Vec::new(),
            folder_views: FolderViews::default(),
            schemes: Schemes::default(),
            behavior: Behavior::default(),
            appearance: Appearance::default(),
            unknown: Vec::new(),
        }
    }
}

/// Smallest window size accepted from the file, the window's own minimum.
pub const MIN_WINDOW: [f32; 2] = [480.0, 320.0];

impl Config {
    /// Reads settings from `text`; anything missing or invalid keeps its default.
    pub fn parse(text: &str) -> Self {
        let mut config = Self::default();
        let mut rules = Vec::new();
        // Some editors start a UTF-8 file with a byte order mark.
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else { continue };
            let value = value.trim();
            match key.trim() {
                "sort" => config.sort = parse_sort(value).unwrap_or(config.sort),
                "show_hidden" => config.show_hidden = parse_bool(value).unwrap_or(config.show_hidden),
                "sidebar" => config.sidebar = parse_bool(value).unwrap_or(config.sidebar),
                "preview" => config.preview = parse_bool(value).unwrap_or(config.preview),
                "window" => config.window = parse_window(value),
                "maximized" => config.maximized = parse_bool(value).unwrap_or(config.maximized),
                "view" => config.view = value.parse::<u16>().map(|p| ViewSize::new(p.min(100) as u8)).unwrap_or(config.view),
                "bookmark" if !value.is_empty() => config.bookmarks.push(PathBuf::from(value)),
                "tab" if !value.is_empty() => config.tabs.push(PathBuf::from(value)),
                "active_tab" => config.active_tab = value.parse().unwrap_or(config.active_tab),
                "columns" => config.columns = parse_widths(value).unwrap_or(config.columns),
                "hidden_columns" => config.shown_columns = parse_hidden(value),
                "column_order" => config.column_order = parse_order(value).unwrap_or(config.column_order),
                "visited" => config.visited.extend(parse_visit(value)),
                "folder_view" => rules.extend(parse_folder_view(value)),
                "color_scheme" => config.schemes.scheme = Scheme::named(value).unwrap_or(config.schemes.scheme),
                "system_scheme" => config.schemes.follow_system = parse_bool(value).unwrap_or(config.schemes.follow_system),
                "light_scheme" => config.schemes.light = Scheme::named(value).unwrap_or(config.schemes.light),
                "dark_scheme" => config.schemes.dark = Scheme::named(value).unwrap_or(config.schemes.dark),
                "overscroll" => config.behavior.overscroll = parse_bool(value).unwrap_or(config.behavior.overscroll),
                "reverse_scroll" => config.behavior.reverse_scroll = parse_bool(value).unwrap_or(config.behavior.reverse_scroll),
                "character_key_action" => config.behavior.char_key = CharKey::from_key(value).unwrap_or(config.behavior.char_key),
                "load_on_startup" => config.behavior.startup = Startup::parse(value).unwrap_or(config.behavior.startup),
                "new_tab_show" => config.behavior.new_tab = NewTab::from_key(value).unwrap_or(config.behavior.new_tab),
                "language" => config.behavior.language = Language::from_key(value).unwrap_or(config.behavior.language),
                "show_file_extension" => config.behavior.show_extensions = parse_bool(value).unwrap_or(config.behavior.show_extensions),
                "compact_paths" => config.behavior.compact_paths = parse_bool(value).unwrap_or(config.behavior.compact_paths),
                "path_breadcrumbs" => config.behavior.path_breadcrumbs = parse_bool(value).unwrap_or(config.behavior.path_breadcrumbs),
                "show_system_files" => config.behavior.show_system = parse_bool(value).unwrap_or(config.behavior.show_system),
                "check_updates" => config.behavior.check_updates = parse_bool(value).unwrap_or(config.behavior.check_updates),
                "font_size" => config.appearance.font_size = parse_range(value, FONT_SIZES).unwrap_or(config.appearance.font_size),
                "spacing" => config.appearance.spacing = parse_range(value, SPACINGS).unwrap_or(config.appearance.spacing),
                "round_corners" => config.appearance.round_corners = parse_bool(value).unwrap_or(config.appearance.round_corners),
                "animations" => config.appearance.animations = parse_bool(value).unwrap_or(config.appearance.animations),
                "backdrop_motion" => config.appearance.backdrop_motion = BackdropMotion::from_id(value).unwrap_or(config.appearance.backdrop_motion),
                "animated_backdrop" => config.appearance.animated_backdrop = parse_bool(value).unwrap_or(config.appearance.animated_backdrop),
                "show_tooltips" => config.appearance.tooltips = parse_bool(value).unwrap_or(config.appearance.tooltips),
                "font" => config.appearance.fonts.ui = parse_family(value),
                "inspector_font" => config.appearance.fonts.inspector = parse_family(value),
                "custom_font" if !value.is_empty() => push_family(&mut config.appearance.custom_fonts, value),
                "custom_inspector_font" if !value.is_empty() => push_family(&mut config.appearance.custom_inspector_fonts, value),
                "inspector_font_size" => config.appearance.inspector_font_size = parse_range(value, INSPECTOR_FONT_SIZES).unwrap_or(config.appearance.inspector_font_size),
                "inspector_layout" => config.appearance.inspector_layout = InspectorLayout::from_key(value).unwrap_or(config.appearance.inspector_layout),
                // Keys of older versions, no longer used: dropped on the next save.
                "layout" | "list_zoom" => {}
                // Known, but empty.
                "bookmark" | "tab" | "custom_font" | "custom_inspector_font" => {}
                key if key.is_empty() || key.starts_with('#') => {}
                key => config.unknown.push(format!("{key} = {value}")),
            }
        }
        config.folder_views = FolderViews::from_rules(rules);
        config
    }

    /// The file's text. Bookmarks that cannot be written on one line (not
    /// UTF-8, or holding a line break) are left out.
    pub fn to_text(&self) -> String {
        let direction = if self.sort.descending { "desc" } else { "asc" };
        let mut text = String::from("# Lumen settings, written by Lumen. Edit them while Lumen is closed.\n");
        text += &format!("sort = {} {direction}\n", column_name(self.sort.column));
        text += &format!("show_hidden = {}\n", self.show_hidden);
        text += &format!("sidebar = {}\n", self.sidebar);
        text += &format!("preview = {}\n", self.preview);
        if let Some([w, h]) = self.window {
            text += &format!("window = {}x{}\n", w.round(), h.round());
        }
        text += &format!("maximized = {}\n", self.maximized);
        text += &format!("view = {}\n", self.view.percent());
        let columns: Vec<String> = self.columns.iter().map(|w| w.round().to_string()).collect();
        text += &format!("columns = {}\n", columns.join(" "));
        let hidden: Vec<&str> = SORT_COLUMNS.into_iter().zip(self.shown_columns).filter(|(_, shown)| !shown).map(|(c, _)| column_name(c)).collect();
        if !hidden.is_empty() {
            text += &format!("hidden_columns = {}\n", hidden.join(" "));
        }
        if self.column_order != DEFAULT_ORDER {
            let order: Vec<&str> = self.column_order.iter().map(|&c| column_name(SORT_COLUMNS[c])).collect();
            text += &format!("column_order = {}\n", order.join(" "));
        }
        let (schemes, default) = (self.schemes, Schemes::default());
        if schemes.scheme != default.scheme {
            text += &format!("color_scheme = {}\n", schemes.scheme.name());
        }
        if schemes.follow_system != default.follow_system {
            text += &format!("system_scheme = {}\n", schemes.follow_system);
        }
        if schemes.light != default.light {
            text += &format!("light_scheme = {}\n", schemes.light.name());
        }
        if schemes.dark != default.dark {
            text += &format!("dark_scheme = {}\n", schemes.dark.name());
        }
        let (behavior, default) = (&self.behavior, Behavior::default());
        if behavior.overscroll != default.overscroll {
            text += &format!("overscroll = {}\n", behavior.overscroll);
        }
        if behavior.reverse_scroll != default.reverse_scroll {
            text += &format!("reverse_scroll = {}\n", behavior.reverse_scroll);
        }
        if behavior.char_key != default.char_key {
            text += &format!("character_key_action = {}\n", behavior.char_key.key());
        }
        match &behavior.startup {
            Startup::LastSession => {}
            Startup::Home => text += "load_on_startup = home\n",
            Startup::Folder(path) => {
                if let Some(path) = one_line(path) {
                    text += &format!("load_on_startup = folder {path}\n");
                }
            }
        }
        if behavior.new_tab != default.new_tab {
            text += &format!("new_tab_show = {}\n", behavior.new_tab.key());
        }
        if behavior.language != default.language {
            text += &format!("language = {}\n", behavior.language.key());
        }
        if behavior.show_extensions != default.show_extensions {
            text += &format!("show_file_extension = {}\n", behavior.show_extensions);
        }
        if behavior.show_system != default.show_system {
            text += &format!("show_system_files = {}\n", behavior.show_system);
        }
        if behavior.compact_paths != default.compact_paths {
            text += &format!("compact_paths = {}\n", behavior.compact_paths);
        }
        if behavior.path_breadcrumbs != default.path_breadcrumbs {
            text += &format!("path_breadcrumbs = {}\n", behavior.path_breadcrumbs);
        }
        if behavior.check_updates != default.check_updates {
            text += &format!("check_updates = {}\n", behavior.check_updates);
        }
        let (appearance, default) = (&self.appearance, Appearance::default());
        if appearance.font_size != default.font_size {
            text += &format!("font_size = {}\n", appearance.font_size);
        }
        if appearance.spacing != default.spacing {
            text += &format!("spacing = {}\n", appearance.spacing);
        }
        if appearance.round_corners != default.round_corners {
            text += &format!("round_corners = {}\n", appearance.round_corners);
        }
        if appearance.animations != default.animations {
            text += &format!("animations = {}\n", appearance.animations);
        }
        if appearance.tooltips != default.tooltips {
            text += &format!("show_tooltips = {}\n", appearance.tooltips);
        }
        if let Some(family) = one_line_name(&appearance.fonts.ui) {
            text += &format!("font = {family}\n");
        }
        if let Some(family) = one_line_name(&appearance.fonts.inspector) {
            text += &format!("inspector_font = {family}\n");
        }
        for family in &appearance.custom_fonts {
            if let Some(family) = one_line_value(family) {
                text += &format!("custom_font = {family}\n");
            }
        }
        for family in &appearance.custom_inspector_fonts {
            if let Some(family) = one_line_value(family) {
                text += &format!("custom_inspector_font = {family}\n");
            }
        }
        if appearance.inspector_font_size != default.inspector_font_size {
            text += &format!("inspector_font_size = {}\n", appearance.inspector_font_size);
        }
        if appearance.inspector_layout != default.inspector_layout {
            text += &format!("inspector_layout = {}\n", appearance.inspector_layout.key());
        }
        if appearance.animated_backdrop != default.animated_backdrop {
            text += &format!("animated_backdrop = {}\n", appearance.animated_backdrop);
        }
        if appearance.backdrop_motion != default.backdrop_motion {
            text += &format!("backdrop_motion = {}\n", appearance.backdrop_motion.id());
        }
        for path in self.bookmarks.iter().filter_map(|p| one_line(p)) {
            text += &format!("bookmark = {path}\n");
        }
        if !self.tabs.is_empty() {
            for path in self.tabs.iter().filter_map(|p| one_line(p)) {
                text += &format!("tab = {path}\n");
            }
            text += &format!("active_tab = {}\n", self.active_tab);
        }
        for visit in &self.visited {
            if let Some(path) = one_line(&visit.path) {
                text += &format!("visited = {} {} {path}\n", visit.score, visit.at);
            }
        }
        for rule in self.folder_views.rules() {
            if let Some(path) = one_line(&rule.folder) {
                let scope = match rule.scope {
                    Scope::Folder => "folder",
                    Scope::Tree => "tree",
                };
                let sort = rule.look.sort;
                let direction = if sort.descending { "desc" } else { "asc" };
                text += &format!("folder_view = {scope} {} {} {direction} {path}\n", rule.look.view.percent(), column_name(sort.column));
            }
        }
        for line in &self.unknown {
            text += &format!("{line}\n");
        }
        text
    }

    /// Reads `path`; a missing file gives the defaults. Bytes that are not
    /// UTF-8 only spoil their own line. Any other read error is returned, so
    /// the caller never overwrites a file it could not read.
    pub fn load(path: &Path) -> std::io::Result<Self> {
        match std::fs::read(path) {
            Ok(bytes) => Ok(Self::parse(&String::from_utf8_lossy(&bytes))),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(err) => Err(err),
        }
    }

    /// `disk` with the changes from `before` to `after` applied: what another
    /// Lumen window saved meanwhile is kept, only this window's edits win.
    pub fn merge(disk: &Self, before: &Self, after: &Self) -> Self {
        let mut merged = disk.clone();
        if before.sort != after.sort {
            merged.sort = after.sort;
        }
        if before.show_hidden != after.show_hidden {
            merged.show_hidden = after.show_hidden;
        }
        if before.sidebar != after.sidebar {
            merged.sidebar = after.sidebar;
        }
        if before.preview != after.preview {
            merged.preview = after.preview;
        }
        if before.window != after.window {
            merged.window = after.window;
        }
        if before.maximized != after.maximized {
            merged.maximized = after.maximized;
        }
        if before.view != after.view {
            merged.view = after.view;
        }
        if before.columns != after.columns {
            merged.columns = after.columns;
        }
        if before.shown_columns != after.shown_columns {
            merged.shown_columns = after.shown_columns;
        }
        if before.column_order != after.column_order {
            merged.column_order = after.column_order;
        }
        let (was, now, kept) = (before.schemes, after.schemes, &mut merged.schemes);
        if was.scheme != now.scheme {
            kept.scheme = now.scheme;
        }
        if was.follow_system != now.follow_system {
            kept.follow_system = now.follow_system;
        }
        if was.light != now.light {
            kept.light = now.light;
        }
        if was.dark != now.dark {
            kept.dark = now.dark;
        }
        let (was, now, kept) = (&before.behavior, &after.behavior, &mut merged.behavior);
        if was.overscroll != now.overscroll {
            kept.overscroll = now.overscroll;
        }
        if was.reverse_scroll != now.reverse_scroll {
            kept.reverse_scroll = now.reverse_scroll;
        }
        if was.char_key != now.char_key {
            kept.char_key = now.char_key;
        }
        if was.startup != now.startup {
            kept.startup = now.startup.clone();
        }
        if was.new_tab != now.new_tab {
            kept.new_tab = now.new_tab;
        }
        if was.show_extensions != now.show_extensions {
            kept.show_extensions = now.show_extensions;
        }
        if was.show_system != now.show_system {
            kept.show_system = now.show_system;
        }
        if was.compact_paths != now.compact_paths {
            kept.compact_paths = now.compact_paths;
        }
        if was.path_breadcrumbs != now.path_breadcrumbs {
            kept.path_breadcrumbs = now.path_breadcrumbs;
        }
        if was.check_updates != now.check_updates {
            kept.check_updates = now.check_updates;
        }
        if was.language != now.language {
            kept.language = now.language;
        }
        let (was, now, kept) = (&before.appearance, &after.appearance, &mut merged.appearance);
        if was.font_size != now.font_size {
            kept.font_size = now.font_size;
        }
        if was.spacing != now.spacing {
            kept.spacing = now.spacing;
        }
        if was.round_corners != now.round_corners {
            kept.round_corners = now.round_corners;
        }
        if was.animations != now.animations {
            kept.animations = now.animations;
        }
        if was.animated_backdrop != now.animated_backdrop {
            kept.animated_backdrop = now.animated_backdrop;
        }
        if was.backdrop_motion != now.backdrop_motion {
            kept.backdrop_motion = now.backdrop_motion;
        }
        if was.tooltips != now.tooltips {
            kept.tooltips = now.tooltips;
        }
        if was.fonts.ui != now.fonts.ui {
            kept.fonts.ui = now.fonts.ui.clone();
        }
        if was.fonts.inspector != now.fonts.inspector {
            kept.fonts.inspector = now.fonts.inspector.clone();
        }
        if was.inspector_font_size != now.inspector_font_size {
            kept.inspector_font_size = now.inspector_font_size;
        }
        if was.inspector_layout != now.inspector_layout {
            kept.inspector_layout = now.inspector_layout;
        }
        merge_list(&mut merged.appearance.custom_fonts, &before.appearance.custom_fonts, &after.appearance.custom_fonts);
        merge_list(&mut merged.appearance.custom_inspector_fonts, &before.appearance.custom_inspector_fonts, &after.appearance.custom_inspector_fonts);
        if (&before.tabs, before.active_tab) != (&after.tabs, after.active_tab) {
            (merged.tabs, merged.active_tab) = (after.tabs.clone(), after.active_tab);
        }
        if before.visited != after.visited {
            merged.visited = merge_visits(&disk.visited, &after.visited);
        }
        merged.folder_views = FolderViews::merge(&disk.folder_views, &before.folder_views, &after.folder_views);
        merged.bookmarks.retain(|p| !before.bookmarks.contains(p) || after.bookmarks.contains(p));
        for path in &after.bookmarks {
            if !before.bookmarks.contains(path) && !merged.bookmarks.contains(path) {
                merged.bookmarks.push(path.clone());
            }
        }
        merged
    }

    /// Writes `path` through a temporary file and a rename, so a crash midway
    /// leaves the old file whole.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        write_whole(path, &self.to_text())
    }
}

/// Writes `text` to `path` through a temporary file and a rename, so a crash
/// midway leaves the old file whole.
pub(crate) fn write_whole(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    // Its own name per process: two Lumen windows may save at once.
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = path.with_file_name(format!("{name}.{}.tmp", std::process::id()));
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)
}

/// `kept` with the edits from `before` to `after`: what this window added
/// stays, what it took off goes, and what another window added meanwhile is
/// kept (as the bookmarks do).
fn merge_list(kept: &mut Vec<String>, before: &[String], after: &[String]) {
    kept.retain(|name| !before.contains(name) || after.contains(name));
    for name in after {
        if !before.contains(name) && !kept.contains(name) {
            kept.push(name.clone());
        }
    }
}

/// Both windows' visits, each folder's latest, most recent first; past the
/// limit the weakest go, as when visiting.
fn merge_visits(disk: &[Visit], here: &[Visit]) -> Vec<Visit> {
    let mut merged = disk.to_vec();
    for visit in here {
        match merged.iter_mut().find(|v| v.path == visit.path) {
            Some(kept) if kept.at < visit.at => *kept = visit.clone(),
            Some(_) => {}
            None => merged.push(visit.clone()),
        }
    }
    // Every score fades at the same rate, so which is stronger does not
    // depend on when they are compared: the latest visit will do.
    let now = merged.iter().map(|v| v.at).max().unwrap_or(0);
    merged.sort_by(|a, b| crate::places::faded(b, now).total_cmp(&crate::places::faded(a, now)));
    merged.truncate(VISIT_LIMIT);
    merged.sort_by_key(|v| std::cmp::Reverse(v.at));
    merged
}

/// `folder_view = <folder|tree> <view percent> <sort column> <asc|desc> <path>`.
fn parse_folder_view(value: &str) -> Option<Rule> {
    let mut rest = value;
    let mut word = || {
        let (word, after) = rest.trim_start().split_once(char::is_whitespace)?;
        rest = after;
        Some(word)
    };
    let scope = match word()? {
        "folder" => Scope::Folder,
        "tree" => Scope::Tree,
        _ => return None,
    };
    let view = ViewSize::new(word()?.parse::<u16>().ok()?.min(100) as u8);
    let sort = parse_sort(&format!("{} {}", word()?, word()?))?;
    let folder = rest.trim();
    (!folder.is_empty()).then(|| Rule { folder: PathBuf::from(folder), scope, look: Look { view, sort } })
}

/// `visited = <score> <when, Unix seconds> <path>`.
fn parse_visit(value: &str) -> Option<Visit> {
    let (score, rest) = value.split_once(char::is_whitespace)?;
    let (at, path) = rest.trim_start().split_once(char::is_whitespace)?;
    let score = score.parse::<f64>().ok().filter(|s| s.is_finite() && *s >= 0.0)?;
    let at = at.parse().ok()?;
    let path = path.trim();
    (!path.is_empty()).then(|| Visit { path: PathBuf::from(path), score, at })
}

/// A path as a value: the rest of its line, trimmed, so it must not hold a
/// break or start/end with spaces.
pub(crate) fn one_line(path: &Path) -> Option<&str> {
    path.to_str().filter(|p| !p.contains(['\n', '\r']) && p.trim() == *p)
}

/// A font family as a value, written as it is: `None` (egui's own font) when
/// the line is empty.
fn parse_family(value: &str) -> Option<String> {
    let name = value.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

/// A family added to a font list, from its own line: trimmed, kept once (in any
/// case) and skipped when empty.
fn push_family(list: &mut Vec<String>, value: &str) {
    let name = value.trim();
    if !name.is_empty() && !list.iter().any(|kept| kept.eq_ignore_ascii_case(name)) {
        list.push(name.to_owned());
    }
}

/// A chosen family as a value on one line; `None` when there is none or it
/// holds a line break or the spaces a value would lose.
fn one_line_name(family: &Option<String>) -> Option<&str> {
    family.as_deref().and_then(one_line_value)
}

/// A family's name as a value on one line: a name with a line break in it, or
/// spaces a value would lose, cannot be read back.
fn one_line_value(name: &str) -> Option<&str> {
    (!name.is_empty() && !name.contains(['\n', '\r']) && name.trim() == name).then_some(name)
}

/// The settings to start with and where to save them.
pub struct Settings {
    pub config: Config,
    /// `None`: nothing is saved this session (no home, or the file is unreadable).
    pub path: Option<PathBuf>,
    /// Why the file could not be read, to show the user.
    pub error: Option<String>,
}

/// Loads the settings at `path`. If the file exists but cannot be read, Lumen
/// starts with defaults and saves nothing, so the file is left as it was.
pub fn open(path: Option<PathBuf>) -> Settings {
    let Some(path) = path else {
        return Settings { config: Config::default(), path: None, error: None };
    };
    match Config::load(&path) {
        Ok(config) => Settings { config, path: Some(path), error: None },
        Err(err) => Settings {
            config: Config::default(),
            path: None,
            error: Some(format!("Cannot read settings {}: {err}. Changes will not be saved", path.display())),
        },
    }
}

/// `$XDG_CONFIG_HOME/lumen/config`, by default `~/.config/lumen/config`.
pub fn default_path(home: Option<&Path>, config_home: Option<&Path>) -> Option<PathBuf> {
    let base = match config_home {
        Some(dir) => dir.to_path_buf(),
        None => home?.join(".config"),
    };
    Some(base.join("lumen/config"))
}

/// Where the settings file lives, and on Windows where older versions kept it.
#[derive(Debug, PartialEq)]
pub struct Location {
    pub path: PathBuf,
    /// Where Lumen 0.1 kept it (`%USERPROFILE%\.config\lumen\config`, or under
    /// %XDG_CONFIG_HOME%), moved to `path` once.
    pub old: Option<PathBuf>,
}

/// Windows: `%APPDATA%\lumen\config`, where Windows apps keep their settings.
/// Elsewhere, or without %APPDATA%: [`default_path`].
pub fn location(windows: bool, home: Option<&Path>, config_home: Option<&Path>, appdata: Option<&Path>) -> Option<Location> {
    match appdata.filter(|_| windows) {
        Some(appdata) => Some(Location { path: appdata.join("lumen/config"), old: default_path(home, config_home) }),
        None => default_path(home, config_home).map(|path| Location { path, old: None }),
    }
}

impl Location {
    /// The file to use: `path`, after moving the old file there if `path` does
    /// not exist yet. If the move fails the old file stays where it was and is
    /// the one used, so no bookmark or tab is lost.
    pub fn resolve(self) -> PathBuf {
        let Some(old) = self.old.filter(|old| !self.path.exists() && old.is_file()) else {
            return self.path;
        };
        let moved = self.path.parent().is_some_and(|dir| std::fs::create_dir_all(dir).is_ok())
            && std::fs::rename(&old, &self.path).is_ok();
        if !moved {
            // Another window starting at the same time may have moved it first.
            return if self.path.exists() { self.path } else { old };
        }
        // Only removed when empty: the old `lumen` folder, never `.config`.
        if let Some(dir) = old.parent() {
            let _ = std::fs::remove_dir(dir);
        }
        self.path
    }
}

fn parse_bool(value: &str) -> Option<bool> {
    match value {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

/// A whole number, clamped to `range`: one past either end is taken as that
/// end, so a hand-edited file still gives a usable value.
fn parse_range(value: &str, range: RangeInclusive<u8>) -> Option<u8> {
    let number: i64 = value.parse().ok()?;
    Some(number.clamp(i64::from(*range.start()), i64::from(*range.end())) as u8)
}

/// "size desc", "name asc".
/// Every column, in the list's order.
const SORT_COLUMNS: [SortColumn; 6] = [
    SortColumn::Name,
    SortColumn::Type,
    SortColumn::Modified,
    SortColumn::Folders,
    SortColumn::Files,
    SortColumn::Size,
];

fn parse_sort(value: &str) -> Option<Sort> {
    let mut words = value.split_whitespace();
    let name = words.next()?;
    let column = SORT_COLUMNS.into_iter().find(|&c| column_name(c) == name)?;
    let descending = match words.next()? {
        "asc" => false,
        "desc" => true,
        _ => return None,
    };
    words.next().is_none().then_some(Sort { column, descending })
}

/// The columns named (as in `sort`) are hidden; unknown names are skipped
/// and Name is always shown.
fn parse_hidden(value: &str) -> Shown {
    let mut shown = ALL_SHOWN;
    for word in value.split_whitespace() {
        if let Some(i) = SORT_COLUMNS.into_iter().position(|c| column_name(c) == word) {
            shown[i] = i == 0;
        }
    }
    shown
}

/// Every column's name once, left to right.
fn parse_order(value: &str) -> Option<Order> {
    let order: Vec<usize> = value
        .split_whitespace()
        .map(|word| SORT_COLUMNS.into_iter().position(|c| column_name(c) == word))
        .collect::<Option<_>>()?;
    let order: Order = order.try_into().ok()?;
    let mut sorted = order;
    sorted.sort_unstable();
    (sorted == DEFAULT_ORDER).then_some(order)
}

/// One width per column, separated by spaces; one too narrow gets the minimum.
fn parse_widths(value: &str) -> Option<Widths> {
    let widths: Vec<f32> = value.split_whitespace().map(|w| w.parse().ok()).collect::<Option<_>>()?;
    let widths: Widths = widths.try_into().ok()?;
    widths.iter().all(|w| w.is_finite()).then(|| widths.map(|w| w.max(MIN_WIDTH)))
}

/// "1200x800", at least the window's minimum size.
pub(crate) fn parse_window(value: &str) -> Option<[f32; 2]> {
    let (w, h) = value.split_once('x')?;
    let size = [w.trim().parse::<f32>().ok()?, h.trim().parse::<f32>().ok()?];
    let fits = size.iter().zip(MIN_WINDOW).all(|(&got, min)| got.is_finite() && got >= min && got <= 16384.0);
    fits.then_some(size)
}

fn column_name(column: SortColumn) -> &'static str {
    match column {
        SortColumn::Name => "name",
        SortColumn::Type => "type",
        SortColumn::Modified => "modified",
        SortColumn::Folders => "folders",
        SortColumn::Files => "files",
        SortColumn::Size => "size",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::appearance::DEFAULT_INSPECTOR_FONT_SIZE;
    use crate::fonts::Fonts;

    fn sample() -> Config {
        Config {
            sort: Sort { column: SortColumn::Size, descending: true },
            show_hidden: true,
            sidebar: false,
            preview: true,
            window: Some([1200.0, 800.0]),
            maximized: true,
            bookmarks: vec![PathBuf::from("/home/u/Descargas"), PathBuf::from("/srv/my files")],
            view: ViewSize::new(65),
            tabs: vec![PathBuf::from("/home/u"), PathBuf::from("/srv/my files")],
            active_tab: 1,
            columns: [250.0, 90.0, 140.0, 55.0, 60.0, 95.0],
            shown_columns: [true, false, true, true, false, true],
            column_order: [1, 0, 2, 3, 5, 4],
            visited: vec![
                Visit { path: PathBuf::from("/home/u/Descargas"), score: 2.5, at: 1_760_000_000 },
                Visit { path: PathBuf::from("/srv/my files"), score: 0.1, at: 1 },
            ],
            folder_views: FolderViews::default(),
            schemes: Schemes::default(),
            behavior: Behavior::default(),
            appearance: Appearance {
                font_size: 12,
                spacing: 7,
                round_corners: false,
                animations: false,
                animated_backdrop: true,
                backdrop_motion: BackdropMotion::Calm,
                tooltips: false,
                fonts: Fonts { ui: Some("DejaVu Sans".to_owned()), inspector: Some("Hack".to_owned()) },
                custom_fonts: vec!["Zeta Sans".to_owned()],
                custom_inspector_fonts: vec!["Zeta Mono".to_owned()],
                inspector_font_size: 15,
                inspector_layout: InspectorLayout::Vertical,
            },
            unknown: Vec::new(),
        }
    }

    #[test]
    fn the_appearance_options_are_kept_as_numbers_and_switches() {
        let appearance = Appearance { font_size: 12, spacing: 7, round_corners: false, animations: false, tooltips: false, ..Appearance::default() };
        let lines = "font_size = 12\nspacing = 7\nround_corners = false\nanimations = false\nshow_tooltips = false\n";
        assert_eq!(Config::parse(lines).appearance, appearance);
        let written = Config { appearance: appearance.clone(), ..Config::default() }.to_text();
        assert!(written.contains(lines), "{written}");
        assert_eq!(Config::parse(&written).appearance, appearance);
        let defaults = Config::default().to_text();
        for key in ["font_size", "spacing", "round_corners", "animations", "show_tooltips"] {
            assert!(!defaults.contains(key), "the defaults: no {key} line");
        }
        // A number past either end of its range is taken as that end.
        assert_eq!(Config::parse("font_size = 99\n").appearance.font_size, *FONT_SIZES.end());
        assert_eq!(Config::parse("font_size = 1\n").appearance.font_size, *FONT_SIZES.start());
        assert_eq!(Config::parse("spacing = -4\n").appearance.spacing, *SPACINGS.start());
        assert_eq!(Config::parse("spacing = 40\n").appearance.spacing, *SPACINGS.end());
        // What is not a number or a switch keeps the default.
        let broken = Config::parse("font_size = big\nspacing =\nround_corners = maybe\nanimations = 2\nshow_tooltips = yes\n");
        assert_eq!(broken.appearance, Appearance::default());
        let one = Appearance { animations: false, ..Appearance::default() };
        let written = Config { appearance: one, ..Config::default() }.to_text();
        assert!(written.contains("animations = false\n") && !written.contains("tooltips") && !written.contains("font_size"), "only what differs: {written}");
    }

    #[test]
    fn an_appearance_option_changed_here_does_not_undo_one_changed_in_another_window() {
        let before = Config::default();
        let here = Config { appearance: Appearance { font_size: 14, ..Appearance::default() }, ..before.clone() };
        let disk = Config { appearance: Appearance { spacing: 9, tooltips: false, ..Appearance::default() }, ..before.clone() };
        let merged = Config::merge(&disk, &before, &here).appearance;
        assert_eq!(merged, Appearance { font_size: 14, spacing: 9, tooltips: false, ..Appearance::default() });
        assert_eq!(Config::merge(&disk, &before, &before).appearance, disk.appearance, "nothing changed here: the other window's stays");
    }

    #[test]
    fn the_backdrops_motion_is_kept_as_a_word_and_merged() {
        assert!(!Config::default().to_text().contains("backdrop_motion"), "the default: no line");
        for (motion, word) in BackdropMotion::ALL.into_iter().zip(["fluid", "smooth", "calm", "still"]) {
            let config = Config { appearance: Appearance { backdrop_motion: motion, ..Appearance::default() }, ..Config::default() };
            assert_eq!(Config::parse(&config.to_text()).appearance.backdrop_motion, motion);
            assert_eq!(Config::parse(&format!("backdrop_motion = {word}\n")).appearance.backdrop_motion, motion);
        }
        assert_eq!(Config::parse("backdrop_motion = fast\n").appearance.backdrop_motion, BackdropMotion::Smooth, "a broken value keeps the default");
        let before = Appearance::default();
        let here = Appearance { backdrop_motion: BackdropMotion::Fluid, ..before.clone() };
        let disk = Appearance { spacing: 9, ..before.clone() };
        let config = |appearance: &Appearance| Config { appearance: appearance.clone(), ..Config::default() };
        // Changed here while another window changed the spacing, and the other way round.
        let both = Appearance { spacing: 9, backdrop_motion: BackdropMotion::Fluid, ..before.clone() };
        for (mine, theirs) in [(&here, &disk), (&disk, &here)] {
            let merged = Config::merge(&config(theirs), &config(&before), &config(mine));
            assert_eq!(merged.appearance, both);
        }
    }

    #[test]
    fn the_animated_backdrop_is_off_until_switched_on_and_kept_like_the_other_switches() {
        assert!(!Config::default().appearance.animated_backdrop);
        assert!(!Config::default().to_text().contains("animated_backdrop"), "the default: no line");
        let on = Config { appearance: Appearance { animated_backdrop: true, ..Appearance::default() }, ..Config::default() };
        assert!(on.to_text().contains("animated_backdrop = true\n"), "{}", on.to_text());
        assert_eq!(Config::parse(&on.to_text()), on);
        assert!(!Config::parse("animated_backdrop = yes\n").appearance.animated_backdrop, "a broken value keeps the default");
        assert!(Config::parse("animated_backdrop = true\nanimated_backdrop = 1\n").appearance.animated_backdrop, "and an earlier good one");
        let before = Config::default();
        let disk = Config { appearance: Appearance { spacing: 9, ..Appearance::default() }, ..before.clone() };
        let merged = Config::merge(&disk, &before, &on).appearance;
        assert_eq!(merged, Appearance { spacing: 9, animated_backdrop: true, ..Appearance::default() }, "switched on here");
        assert!(Config::merge(&on, &before, &before).appearance.animated_backdrop, "switched on in another window: kept");
    }

    #[test]
    fn the_behavior_options_are_kept_as_words() {
        let behavior = Behavior {
            overscroll: true,
            reverse_scroll: true,
            char_key: CharKey::SelectTypedItem,
            startup: Startup::Folder(PathBuf::from("/srv/my files")),
            new_tab: NewTab::Root,
            language: Language::Spanish,
            show_extensions: false,
            show_system: true,
            compact_paths: false,
            path_breadcrumbs: false,
            check_updates: true,
        };
        let lines = "overscroll = true\nreverse_scroll = true\ncharacter_key_action = select_typed_item\nload_on_startup = folder /srv/my files\nnew_tab_show = root\nlanguage = spanish\nshow_file_extension = false\nshow_system_files = true\ncompact_paths = false\npath_breadcrumbs = false\ncheck_updates = true\n";
        assert_eq!(Config::parse(lines).behavior, behavior);
        let written = Config { behavior: behavior.clone(), ..Config::default() }.to_text();
        assert!(written.contains(lines), "{written}");
        assert_eq!(Config::parse(&written).behavior, behavior);
        let defaults = Config::default().to_text();
        for key in ["overscroll", "reverse_scroll", "character_key_action", "load_on_startup", "new_tab_show", "language", "show_file_extension", "show_system_files", "compact_paths", "path_breadcrumbs", "check_updates"] {
            assert!(!defaults.contains(key), "the defaults: no {key} line");
        }
        let others = Behavior { char_key: CharKey::TriggerHotkey, startup: Startup::Home, new_tab: NewTab::Home, ..Behavior::default() };
        let written = Config { behavior: others.clone(), ..Config::default() }.to_text();
        assert!(written.contains("character_key_action = trigger_hotkey\nload_on_startup = home\nnew_tab_show = home\n"), "{written}");
        assert_eq!(Config::parse(&written).behavior, others);
        let broken = Config::parse("overscroll = maybe\nreverse_scroll =\ncharacter_key_action = Type In Filter\nload_on_startup = folder\nnew_tab_show = there\nshow_file_extension = no\nshow_system_files = maybe\ncompact_paths = off\npath_breadcrumbs = 0\ncheck_updates = yes\n");
        assert_eq!(broken.behavior, Behavior::default(), "unknown words keep the defaults");
        assert_eq!(Config::parse("load_on_startup = sometimes\n").behavior.startup, Startup::LastSession);
    }

    #[test]
    fn a_behavior_option_changed_here_does_not_undo_one_changed_in_another_window() {
        let before = Config::default();
        let here = Config { behavior: Behavior { reverse_scroll: true, new_tab: NewTab::Home, language: Language::English, ..Behavior::default() }, ..before.clone() };
        let disk = Config { behavior: Behavior { overscroll: true, startup: Startup::Home, char_key: CharKey::TriggerHotkey, show_extensions: false, ..Behavior::default() }, ..before.clone() };
        let merged = Config::merge(&disk, &before, &here).behavior;
        assert_eq!(merged, Behavior { overscroll: true, reverse_scroll: true, char_key: CharKey::TriggerHotkey, startup: Startup::Home, new_tab: NewTab::Home, language: Language::English, show_extensions: false, show_system: false, compact_paths: true, path_breadcrumbs: true, check_updates: false });
        let paths_here = Config { behavior: Behavior { compact_paths: false, path_breadcrumbs: false, ..Behavior::default() }, ..before.clone() };
        let merged = Config::merge(&disk, &before, &paths_here).behavior;
        assert!(!merged.compact_paths && !merged.path_breadcrumbs && merged.overscroll, "the path switches changed here: kept, with the other window's");
        let hidden_here = Config { behavior: Behavior { show_extensions: false, ..Behavior::default() }, ..before.clone() };
        assert!(!Config::merge(&before, &before, &hidden_here).behavior.show_extensions, "hidden here: kept");
        let system_here = Config { behavior: Behavior { show_system: true, ..Behavior::default() }, ..before.clone() };
        assert!(Config::merge(&before, &before, &system_here).behavior.show_system, "the system files shown here: kept");
        assert!(Config::merge(&disk, &before, &before).behavior.show_system == disk.behavior.show_system, "and left alone here");
        let checks_here = Config { behavior: Behavior { check_updates: true, ..Behavior::default() }, ..before.clone() };
        assert!(Config::merge(&disk, &before, &checks_here).behavior.check_updates, "the update check switched on here: kept");
        assert!(Config::merge(&checks_here, &before, &before).behavior.check_updates, "and the other window's too");
        assert_eq!(Config::merge(&disk, &before, &before).behavior, disk.behavior, "nothing changed here: the other window's stays");
    }

    #[test]
    fn the_color_schemes_are_kept_by_name() {
        let schemes = Schemes { scheme: Scheme::Dracula, follow_system: true, light: Scheme::Sirius, dark: Scheme::Gentleman };
        let text = "color_scheme = Dracula\nsystem_scheme = true\nlight_scheme = sirius\ndark_scheme = Gentleman\n";
        assert_eq!(Config::parse(text).schemes, schemes, "names in any case");
        let written = Config { schemes, ..Config::default() }.to_text();
        assert!(written.contains("color_scheme = Dracula\nsystem_scheme = true\nlight_scheme = Sirius\ndark_scheme = Gentleman\n"), "{written}");
        assert_eq!(Config::parse(&written).schemes, schemes);
        assert!(!Config::default().to_text().contains("scheme"), "the defaults: no lines");
        let one = Schemes { scheme: Scheme::Altair, ..Schemes::default() };
        let written = Config { schemes: one, ..Config::default() }.to_text();
        assert!(written.contains("color_scheme = Altair\n") && written.matches("scheme").count() == 1, "only what differs: {written}");
        let broken = Config::parse("color_scheme =\nsystem_scheme = maybe\nlight_scheme =\ndark_scheme =\n");
        assert_eq!(broken.schemes, Schemes::default(), "empty names and a broken switch keep the defaults");
        // A name no built-in has may be a user theme whose file is not there: kept.
        let unknown = Config::parse("color_scheme = Voidstar\ndark_scheme = 3\n");
        assert_eq!((unknown.schemes.scheme.name(), unknown.schemes.dark.name()), ("Voidstar", "3"));
        assert_eq!(unknown.schemes.scheme.visuals(eframe::egui::Theme::Dark), Scheme::Lumen.visuals(eframe::egui::Theme::Dark));
        let written = unknown.to_text();
        assert!(written.contains("color_scheme = Voidstar\n") && written.contains("dark_scheme = 3\n"), "{written}");
    }

    #[test]
    fn a_scheme_changed_here_does_not_undo_one_changed_in_another_window() {
        let before = Config::default();
        let here = Config { schemes: Schemes { scheme: Scheme::Dracula, ..Schemes::default() }, ..before.clone() };
        let disk = Config { schemes: Schemes { follow_system: true, dark: Scheme::Gentleman, ..Schemes::default() }, ..before.clone() };
        let merged = Config::merge(&disk, &before, &here).schemes;
        assert_eq!(merged, Schemes { scheme: Scheme::Dracula, follow_system: true, light: Scheme::Lumen, dark: Scheme::Gentleman });
        assert_eq!(Config::merge(&disk, &before, &before).schemes, disk.schemes, "nothing changed here: the other window's stays");
    }

    #[test]
    fn settings_survive_a_round_trip_as_readable_lines() {
        let text = sample().to_text();
        assert!(text.contains("sort = size desc\n"), "{text}");
        assert!(text.contains("show_hidden = true\n"), "{text}");
        assert!(text.contains("window = 1200x800\nmaximized = true\n"), "{text}");
        assert!(text.contains("view = 65\n"), "{text}");
        assert!(!text.contains("list_zoom"), "{text}");
        assert!(text.contains("columns = 250 90 140 55 60 95\n"), "{text}");
        assert!(text.contains("hidden_columns = type files\n"), "{text}");
        assert!(text.contains("column_order = type name modified folders size files\n"), "{text}");
        assert!(text.contains("bookmark = /srv/my files\n"), "{text}");
        assert!(text.contains("tab = /home/u\ntab = /srv/my files\nactive_tab = 1\n"), "{text}");
        assert!(text.contains("visited = 2.5 1760000000 /home/u/Descargas\nvisited = 0.1 1 /srv/my files\n"), "{text}");
        assert!(text.contains("font_size = 12\nspacing = 7\nround_corners = false\nanimations = false\nshow_tooltips = false\nfont = DejaVu Sans\ninspector_font = Hack\ncustom_font = Zeta Sans\ncustom_inspector_font = Zeta Mono\ninspector_font_size = 15\ninspector_layout = vertical\nanimated_backdrop = true\n"), "{text}");
        assert_eq!(Config::parse(&text), sample());
        assert_eq!(Config::parse(&Config::default().to_text()), Config::default());
    }

    #[test]
    fn a_broken_visited_line_is_skipped() {
        let text = "visited = x 1 /a\nvisited = 1 /a\nvisited = 1 2\nvisited = -1 2 /a\nvisited = NaN 2 /a\nvisited = 1.5 2 /a b\n";
        assert_eq!(Config::parse(text).visited, [Visit { path: PathBuf::from("/a b"), score: 1.5, at: 2 }]);
    }

    #[test]
    fn the_session_is_written_only_when_there_is_one() {
        let text = Config::default().to_text();
        assert!(!text.contains("tab ="), "{text}");
        assert_eq!(Config::parse("tab = /a\nactive_tab = x\ntab =\n").tabs, [PathBuf::from("/a")], "empty lines skipped");
        assert_eq!(Config::parse("tab = /a\nactive_tab = x\n").active_tab, 0, "a bad number keeps the first");
    }

    #[test]
    fn missing_broken_and_unknown_lines_keep_the_defaults() {
        assert_eq!(Config::parse(""), Config::default());
        let text = "\
# a comment
sort = colour up
show_hidden = maybe
sidebar
window = 10x10
window_maximized = true
preview = true
bookmark =
";
        let config = Config::parse(text);
        assert_eq!(config, Config { preview: true, unknown: vec!["window_maximized = true".into()], ..Config::default() });
        assert_eq!(Config::parse("window = 100x2000").window, None, "below the window minimum");
        assert_eq!(Config::parse("window = 800x600").window, Some([800.0, 600.0]));
        assert!(!Config::parse("window = 800x600\nsidebar = false\n").maximized, "a file from before the key: not maximized");
        assert!(!Config::parse("maximized = maybe").maximized, "an unknown value is ignored");
        assert!(Config::parse("maximized = true").maximized);
        assert!(Config::parse("maximized = true\nmaximized = x").maximized, "a bad later line keeps the earlier value");
        assert_eq!(Config::parse("  sort=name   asc ").sort, Sort::default(), "spaces are tolerated");
    }

    #[cfg(unix)]
    #[test]
    fn bookmarks_that_do_not_fit_on_a_line_are_left_out() {
        use std::os::unix::ffi::OsStrExt;
        let config = Config {
            bookmarks: vec![
                PathBuf::from(std::ffi::OsStr::from_bytes(b"/bad/\xff")),
                PathBuf::from("/two\nlines"),
                PathBuf::from("/ok"),
            ],
            ..Config::default()
        };
        assert_eq!(Config::parse(&config.to_text()).bookmarks, [PathBuf::from("/ok")]);
    }

    #[test]
    fn an_older_file_without_a_view_opens_details_and_its_row_zoom_is_ignored() {
        let c = Config::parse("sort = size desc\nsidebar = false\nlist_zoom = 3\nlayout = icons\nbookmark = /srv\n");
        assert_eq!((c.view, c.sidebar, c.bookmarks.len()), (ViewSize::default(), false, 1));
        assert!(!c.to_text().contains("list_zoom"), "the old key is dropped on the next save");
        assert!(!c.to_text().contains("layout"), "and so is the other one");
    }

    #[test]
    fn folder_views_are_written_one_per_line_and_read_back() {
        let size_desc = Sort { column: SortColumn::Size, descending: true };
        let config = Config {
            folder_views: FolderViews::from_rules(vec![
                Rule { folder: PathBuf::from("/home/me/My Photos"), scope: Scope::Tree, look: Look { view: ViewSize::new(100), sort: size_desc } },
                Rule { folder: PathBuf::from("/srv"), scope: Scope::Folder, look: Look { view: ViewSize::new(20), sort: Sort::default() } },
            ]),
            ..Config::default()
        };
        let text = config.to_text();
        assert!(text.contains("folder_view = tree 100 size desc /home/me/My Photos\n"), "{text}");
        assert!(text.contains("folder_view = folder 20 name asc /srv\n"), "{text}");
        assert_eq!(Config::parse(&text).folder_views, config.folder_views);
        assert!(!Config::default().to_text().contains("folder_view"), "no rules, no lines");
    }

    #[test]
    fn a_broken_folder_view_line_is_skipped_and_the_others_are_kept() {
        let text = "folder_view = tree 100 size desc /ok\n\
                    folder_view = forever 100 size desc /bad-scope\n\
                    folder_view = folder big name asc /bad-view\n\
                    folder_view = folder 20 colour asc /bad-column\n\
                    folder_view = folder 20 name up /bad-direction\n\
                    folder_view = folder 20 name asc\n\
                    folder_view = folder 250 name asc /capped\n";
        let views = Config::parse(text).folder_views;
        let folders: Vec<_> = views.rules().iter().map(|r| (r.folder.to_string_lossy().into_owned(), r.look.view.percent())).collect();
        assert_eq!(folders, [("/ok".to_string(), 100), ("/capped".to_string(), 100)]);
    }

    #[test]
    fn merging_settings_keeps_the_other_windows_folder_views() {
        let rule = |folder: &str, percent| Rule { folder: PathBuf::from(folder), scope: Scope::Folder, look: Look { view: ViewSize::new(percent), sort: Sort::default() } };
        let before = Config::default();
        let after = Config { folder_views: FolderViews::from_rules(vec![rule("/mine", 30)]), ..before.clone() };
        let disk = Config { folder_views: FolderViews::from_rules(vec![rule("/theirs", 65)]), ..before.clone() };
        let merged = Config::merge(&disk, &before, &after);
        assert_eq!(merged.folder_views.rules(), [rule("/theirs", 65), rule("/mine", 30)]);
        let untouched = Config::merge(&disk, &before, &before);
        assert_eq!(untouched.folder_views, disk.folder_views, "no edits here: the file's rules stay");
    }

    #[test]
    fn a_broken_view_keeps_details_and_one_past_100_is_capped() {
        assert_eq!(Config::parse("view = 40").view, ViewSize::new(40));
        assert_eq!(Config::parse("view = 12").view, ViewSize::new(10), "below the grid: the nearest step");
        assert_eq!(Config::parse("view = 250").view, ViewSize::new(100));
        assert_eq!(Config::parse("view = -1").view, ViewSize::default());
        assert_eq!(Config::parse("view = big").view, ViewSize::default());
        let before = Config::default();
        let after = Config { view: ViewSize::new(65), ..before.clone() };
        let disk = Config { sidebar: false, ..before.clone() };
        let merged = Config::merge(&disk, &before, &after);
        assert_eq!((merged.view, merged.sidebar), (ViewSize::new(65), false), "this window's view, the other's panel");
    }

    #[test]
    fn column_widths_that_are_missing_short_or_broken_keep_the_defaults() {
        assert_eq!(Config::parse("list_zoom = 1\n").columns, DEFAULT_WIDTHS, "an older file");
        for bad in ["columns = 250 90 140", "columns = 250 90 140 55 60 95 7", "columns = 250 x 140 55 60 95", "columns = 250 inf 140 55 60 95"] {
            assert_eq!(Config::parse(bad).columns, DEFAULT_WIDTHS, "{bad:?}");
        }
        assert_eq!(
            Config::parse("columns = 250 10 140 55 60 95\n").columns,
            [250.0, MIN_WIDTH, 140.0, 55.0, 60.0, 95.0],
            "a column too narrow gets the minimum"
        );
        assert!(Config::default().to_text().contains("columns = 320 110 130 60 60 80\n"));
    }

    #[test]
    fn hidden_columns_are_named_and_name_is_never_hidden() {
        assert!(!Config::default().to_text().contains("hidden_columns"), "all shown: no line");
        assert_eq!(Config::parse("list_zoom = 1\n").shown_columns, ALL_SHOWN, "an older file");
        let parsed = Config::parse("hidden_columns = name size bogus modified\n").shown_columns;
        assert_eq!(parsed, [true, true, false, true, true, false], "unknown names skipped, Name always shown");
        let before = Config::default();
        let after = Config { shown_columns: parsed, ..before.clone() };
        assert_eq!(Config::merge(&before, &before, &after).shown_columns, parsed);
        assert_eq!(Config::merge(&after, &before, &before).shown_columns, parsed, "another window's stays");
    }

    #[test]
    fn a_column_order_that_is_not_every_column_once_keeps_the_default() {
        assert!(!Config::default().to_text().contains("column_order"), "default order: no line");
        assert_eq!(Config::parse("list_zoom = 1\n").column_order, DEFAULT_ORDER, "an older file");
        for bad in [
            "column_order = type name modified folders files",
            "column_order = type name modified folders files size size",
            "column_order = type type modified folders files size",
            "column_order = type name bogus folders files size",
        ] {
            assert_eq!(Config::parse(bad).column_order, DEFAULT_ORDER, "{bad:?}");
        }
        let order = Config::parse("column_order = size files folders modified type name").column_order;
        assert_eq!(order, [5, 4, 3, 2, 1, 0]);
        let before = Config::default();
        let after = Config { column_order: order, ..before.clone() };
        assert_eq!(Config::merge(&before, &before, &after).column_order, order);
        assert_eq!(Config::merge(&after, &before, &before).column_order, order, "another window's stays");
    }

    #[test]
    fn save_then_load_and_a_missing_file_gives_defaults() {
        let dir = crate::fs::ops::tests::fresh_fixture("config-save");
        let path = dir.join("lumen/config");
        assert_eq!(Config::load(&path).unwrap(), Config::default());
        sample().save(&path).unwrap();
        assert_eq!(Config::load(&path).unwrap(), sample());
        let left: Vec<_> = std::fs::read_dir(dir.join("lumen")).unwrap().flatten().map(|e| e.file_name()).collect();
        assert_eq!(left, ["config"], "the temporary file is renamed away");
        Config::default().save(&path).unwrap();
        assert_eq!(Config::load(&path).unwrap(), Config::default(), "saving again replaces it");
    }

    #[test]
    fn a_line_that_is_not_utf8_spoils_only_itself() {
        let dir = crate::fs::ops::tests::fresh_fixture("config-latin1");
        let path = dir.join("config");
        std::fs::write(&path, b"sidebar = false\nbookmark = /srv\nbookmark = /home/u/M\xfasica\n").unwrap();
        let config = Config::load(&path).unwrap();
        assert!(!config.sidebar);
        assert_eq!(config.bookmarks[0], PathBuf::from("/srv"));
    }

    #[test]
    fn a_byte_order_mark_does_not_hide_the_first_line() {
        assert!(!Config::parse("\u{feff}sidebar = false\n").sidebar);
    }

    #[cfg(unix)]
    #[test]
    fn an_unreadable_file_is_an_error_and_opening_it_saves_nothing() {
        use std::os::unix::fs::PermissionsExt;
        let dir = crate::fs::ops::tests::fresh_fixture("config-unreadable");
        let path = dir.join("config");
        std::fs::write(&path, "bookmark = /srv\n").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
        let loaded = Config::load(&path);
        let settings = open(Some(path.clone()));
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(loaded.is_err());
        assert_eq!(settings.path, None, "nothing will be written over it");
        assert_eq!(settings.config, Config::default());
        let error = settings.error.expect("the user is told");
        assert!(error.starts_with("Cannot read settings"), "{error}");
        let missing = open(Some(dir.join("nope/config")));
        assert_eq!((missing.path, missing.error), (Some(dir.join("nope/config")), None), "a first run saves");
    }

    #[test]
    fn keys_this_version_does_not_know_are_kept_on_save() {
        let dir = crate::fs::ops::tests::fresh_fixture("config-unknown-keys");
        let path = dir.join("config");
        // A newer Lumen's file: a list key repeats, and a value may hold `=`.
        std::fs::write(&path, "sidebar = false\nfuture_list = b = 1\n  future_key=on  \nfuture_list = a\nbookmark = /srv\n").unwrap();
        let before = Config::load(&path).unwrap();
        let after = Config { preview: true, ..before.clone() };
        Config::merge(&before, &before, &after).save(&path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.ends_with("bookmark = /srv\nfuture_list = b = 1\nfuture_key = on\nfuture_list = a\n"), "in their order, after the known ones: {text}");
        assert!(text.contains("preview = true\n"), "{text}");
        Config::load(&path).unwrap().save(&path).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text, "saving again adds nothing");
    }

    #[test]
    fn merging_keeps_the_files_unknown_keys_not_the_ones_read_at_start() {
        let disk = Config::parse("future_key = new\n");
        let before = Config::parse("future_key = old\n");
        let text = Config::merge(&disk, &before, &before).to_text();
        assert!(text.contains("future_key = new\n") && !text.contains("future_key = old"), "{text}");
    }

    #[test]
    fn comments_broken_lines_and_empty_known_keys_are_not_kept() {
        let text = "# sidebar = false\nnot a setting\n= 3\nbookmark =\ntab =\ncustom_font =\ncustom_inspector_font =\nsort = colour up\n";
        assert_eq!(Config::parse(text).to_text(), Config::default().to_text());
    }

    #[test]
    fn merging_keeps_what_another_window_saved() {
        let disk = Config {
            bookmarks: vec![PathBuf::from("/a"), PathBuf::from("/b")],
            sort: Sort { column: SortColumn::Size, descending: false },
            ..Config::default()
        };
        // This window started with only /a, removed it, added /c and turned the sidebar off.
        let before = Config { bookmarks: vec![PathBuf::from("/a")], ..Config::default() };
        let after = Config { bookmarks: vec![PathBuf::from("/c")], sidebar: false, ..Config::default() };
        let merged = Config::merge(&disk, &before, &after);
        assert_eq!(merged.bookmarks, [PathBuf::from("/b"), PathBuf::from("/c")]);
        assert!(!merged.sidebar, "this window's change wins");
        assert_eq!(merged.sort.column, SortColumn::Size, "untouched here: the other window's sort stays");
        let resized = Config { window: Some([900.0, 600.0]), ..before.clone() };
        assert_eq!(Config::merge(&disk, &before, &resized).window, Some([900.0, 600.0]));
        let maximized = Config { maximized: true, ..before.clone() };
        assert!(Config::merge(&disk, &before, &maximized).maximized, "maximized here");
        let other_maximized = Config { maximized: true, ..disk.clone() };
        assert!(Config::merge(&other_maximized, &before, &after).maximized, "maximized in another window, untouched here");
        let restored_here = Config { maximized: false, ..other_maximized.clone() };
        assert!(!Config::merge(&other_maximized, &other_maximized, &restored_here).maximized, "restored here");
        let columns = Config { columns: [200.0, 90.0, 140.0, 55.0, 60.0, 95.0], ..before.clone() };
        assert_eq!(Config::merge(&disk, &before, &columns).columns, columns.columns, "resized here");
        let other = Config { columns: [500.0, 90.0, 140.0, 55.0, 60.0, 95.0], ..disk.clone() };
        assert_eq!(Config::merge(&other, &before, &after).columns, other.columns, "resized in another window");
    }

    #[test]
    fn merging_visits_keeps_each_folders_latest_visit_from_either_window() {
        let visit = |path: &str, at| Visit { path: PathBuf::from(path), score: at as f64, at };
        let disk = Config { visited: vec![visit("/a", 10), visit("/b", 10)], ..Config::default() };
        let after = Config { visited: vec![visit("/a", 20), visit("/c", 20)], ..Config::default() };
        let merged = Config::merge(&disk, &Config::default(), &after);
        assert_eq!(merged.visited, [visit("/a", 20), visit("/c", 20), visit("/b", 10)]);
        let older = Config { visited: vec![visit("/b", 5)], ..Config::default() };
        assert_eq!(Config::merge(&disk, &Config::default(), &older).visited, disk.visited, "the other window's later visit stays");
        assert_eq!(Config::merge(&disk, &after, &after).visited, disk.visited, "nothing visited here");
    }

    #[test]
    fn merging_visits_past_the_limit_drops_the_weakest_not_the_oldest() {
        use crate::places::{VISIT_HALF_LIFE, VISIT_LIMIT};
        let now = 10 * VISIT_HALF_LIFE;
        let weak = |i| Visit { path: PathBuf::from(format!("/weak{i}")), score: 1.0, at: now };
        let disk = Config { visited: (0..VISIT_LIMIT).map(weak).collect(), ..Config::default() };
        // Used a lot a half-life ago: still far stronger than one visit now.
        let strong = Visit { path: PathBuf::from("/strong"), score: 50.0, at: now - VISIT_HALF_LIFE };
        let after = Config { visited: vec![strong.clone()], ..Config::default() };
        let merged = Config::merge(&disk, &Config::default(), &after).visited;
        assert_eq!(merged.len(), VISIT_LIMIT);
        assert!(merged.contains(&strong), "the strongest folder stays");
        assert!(merged.iter().filter(|v| v.score == 1.0).count() == VISIT_LIMIT - 1, "one weak visit goes");
        assert!(merged.windows(2).all(|w| w[0].at >= w[1].at), "still most recent first");
    }

    #[test]
    fn the_file_lives_under_the_config_home() {
        let home = Path::new("/home/u");
        assert_eq!(default_path(Some(home), None), Some(PathBuf::from("/home/u/.config/lumen/config")));
        assert_eq!(default_path(Some(home), Some(Path::new("/cfg"))), Some(PathBuf::from("/cfg/lumen/config")));
        assert_eq!(default_path(None, None), None);
    }

    #[test]
    fn windows_keeps_the_file_in_appdata_and_linux_under_the_config_home() {
        let home = Path::new("/home/u");
        let appdata = Path::new("/appdata");
        let linux = location(false, Some(home), Some(Path::new("/cfg")), Some(appdata));
        assert_eq!(linux, Some(Location { path: PathBuf::from("/cfg/lumen/config"), old: None }));
        let windows = location(true, Some(home), Some(Path::new("/cfg")), Some(appdata));
        let old = Some(PathBuf::from("/cfg/lumen/config"));
        assert_eq!(windows, Some(Location { path: PathBuf::from("/appdata/lumen/config"), old }), "where 0.1 kept it");
        let old = Some(PathBuf::from("/home/u/.config/lumen/config"));
        let windows = location(true, Some(home), None, Some(appdata));
        assert_eq!(windows, Some(Location { path: PathBuf::from("/appdata/lumen/config"), old }));
        assert_eq!(location(true, Some(home), None, None), location(false, Some(home), None, None), "no %APPDATA%");
    }

    #[test]
    fn the_old_file_moves_to_the_new_place_once() {
        let dir = crate::fs::ops::tests::fresh_fixture("config-move");
        let old = dir.join("profile/.config/lumen/config");
        std::fs::create_dir_all(old.parent().unwrap()).unwrap();
        std::fs::write(&old, "bookmark = /x\n").unwrap();
        let new = dir.join("appdata/lumen/config");

        let at = Location { path: new.clone(), old: Some(old.clone()) }.resolve();
        assert_eq!(at, new);
        assert_eq!(std::fs::read_to_string(&new).unwrap(), "bookmark = /x\n", "bookmarks and tabs kept");
        assert!(!old.exists(), "moved, not copied");
        assert!(!dir.join("profile/.config/lumen").exists(), "its emptied folder goes too");
        assert!(dir.join("profile/.config").exists(), ".config may hold other apps' settings");
    }

    #[test]
    fn an_existing_new_file_wins_and_the_old_one_stays() {
        let dir = crate::fs::ops::tests::fresh_fixture("config-both");
        let (old, new) = (dir.join("old/config"), dir.join("new/config"));
        for (path, text) in [(&old, "sidebar = false\n"), (&new, "sidebar = true\n")] {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        assert_eq!(Location { path: new.clone(), old: Some(old.clone()) }.resolve(), new);
        assert_eq!(std::fs::read_to_string(&new).unwrap(), "sidebar = true\n");
        assert_eq!(std::fs::read_to_string(&old).unwrap(), "sidebar = false\n", "left alone");
    }

    #[test]
    fn without_an_old_file_nothing_is_created() {
        let dir = crate::fs::ops::tests::fresh_fixture("config-fresh");
        let new = dir.join("appdata/lumen/config");
        assert_eq!(Location { path: new.clone(), old: Some(dir.join("old/config")) }.resolve(), new);
        assert!(!dir.join("appdata").exists(), "written on the first save, as before");
    }

    #[test]
    fn a_window_that_loses_the_move_race_uses_the_new_file() {
        for i in 0..50 {
            let dir = crate::fs::ops::tests::fresh_fixture(&format!("config-race-{i}"));
            let (old, new) = (dir.join("old/lumen/config"), dir.join("appdata/lumen/config"));
            std::fs::create_dir_all(old.parent().unwrap()).unwrap();
            std::fs::write(&old, "bookmark = /r\n").unwrap();
            let start = std::sync::Arc::new(std::sync::Barrier::new(2));
            let windows: Vec<_> = (0..2)
                .map(|_| {
                    let (start, old, new) = (start.clone(), old.clone(), new.clone());
                    std::thread::spawn(move || {
                        start.wait();
                        Location { path: new, old: Some(old) }.resolve()
                    })
                })
                .collect();
            for window in windows {
                assert_eq!(window.join().unwrap(), new, "both windows read the moved file");
            }
            assert_eq!(std::fs::read_to_string(&new).unwrap(), "bookmark = /r\n");
        }
    }

    #[test]
    fn a_failed_move_keeps_reading_the_old_file() {
        let dir = crate::fs::ops::tests::fresh_fixture("config-move-fails");
        let old = dir.join("old/config");
        std::fs::create_dir_all(old.parent().unwrap()).unwrap();
        std::fs::write(&old, "sidebar = false\n").unwrap();
        std::fs::write(dir.join("appdata"), "a file where the folder should be").unwrap();
        let new = dir.join("appdata/lumen/config");

        assert_eq!(Location { path: new, old: Some(old.clone()) }.resolve(), old);
        assert_eq!(std::fs::read_to_string(&old).unwrap(), "sidebar = false\n", "untouched");
    }

    #[test]
    fn the_fonts_and_the_inspector_look_are_kept_as_lines() {
        let appearance = Appearance {
            fonts: Fonts { ui: Some("DejaVu Sans".to_owned()), inspector: Some("Hack".to_owned()) },
            inspector_font_size: 18,
            inspector_layout: InspectorLayout::Vertical,
            ..Appearance::default()
        };
        let lines = "font = DejaVu Sans\ninspector_font = Hack\ninspector_font_size = 18\ninspector_layout = vertical\n";
        assert_eq!(Config::parse(lines).appearance, appearance, "a family as it is, spaces and all");
        let written = Config { appearance: appearance.clone(), ..Config::default() }.to_text();
        assert!(written.contains(lines), "{written}");
        assert_eq!(Config::parse(&written).appearance, appearance);
        let defaults = Config::default().to_text();
        for key in ["font =", "inspector_font", "inspector_font_size", "inspector_layout"] {
            assert!(!defaults.contains(key), "the defaults: no {key} line");
        }
        // An empty family is egui's own font; a number is clamped like font_size.
        assert_eq!(Config::parse("font =\ninspector_font =  \n").appearance.fonts, Fonts::default());
        assert_eq!(Config::parse("inspector_font_size = 1\n").appearance.inspector_font_size, *INSPECTOR_FONT_SIZES.start());
        assert_eq!(Config::parse("inspector_font_size = 99\n").appearance.inspector_font_size, *INSPECTOR_FONT_SIZES.end());
        assert_eq!(Config::parse("inspector_font_size = huge\n").appearance.inspector_font_size, DEFAULT_INSPECTOR_FONT_SIZE);
        assert_eq!(Config::parse("inspector_layout = below\n").appearance.inspector_layout, InspectorLayout::Auto);
    }

    #[test]
    fn the_added_fonts_are_kept_a_line_each() {
        let appearance = Appearance {
            custom_fonts: vec!["Zeta Sans".to_owned(), "Omega Sans".to_owned()],
            custom_inspector_fonts: vec!["Zeta Mono".to_owned()],
            ..Appearance::default()
        };
        let lines = "custom_font = Zeta Sans\ncustom_font = Omega Sans\ncustom_inspector_font = Zeta Mono\n";
        assert_eq!(Config::parse(lines).appearance, appearance, "one line per family, in the order they were added");
        let written = Config { appearance: appearance.clone(), ..Config::default() }.to_text();
        assert!(written.contains(lines), "{written}");
        assert_eq!(Config::parse(&written).appearance, appearance);
        let defaults = Config::default().to_text();
        for key in ["custom_font", "custom_inspector_font"] {
            assert!(!defaults.contains(key), "nothing added: no {key} line");
        }
        // Empty lines add nothing, and a family is listed once.
        assert!(Config::parse("custom_font =\ncustom_font =  \ncustom_inspector_font =\n").appearance.custom_fonts.is_empty());
        assert_eq!(Config::parse("custom_font = Zeta\ncustom_font = zeta\n").appearance.custom_fonts, ["Zeta"], "one line per family");
        // A name that cannot be written on one line is left out.
        let broken = Appearance { custom_fonts: vec!["Two\nLines".to_owned(), "Fine".to_owned()], ..Appearance::default() };
        let written = Config { appearance: broken, ..Config::default() }.to_text();
        assert!(written.contains("custom_font = Fine\n") && !written.contains("custom_font = Two"), "{written}");
    }

    #[test]
    fn the_added_fonts_are_merged_like_bookmarks() {
        let added = |fonts: &[&str], inspector: &[&str]| Appearance {
            custom_fonts: fonts.iter().map(|name| (*name).to_owned()).collect(),
            custom_inspector_fonts: inspector.iter().map(|name| (*name).to_owned()).collect(),
            ..Appearance::default()
        };
        let disk = Config { appearance: added(&["A", "B"], &["X"]), ..Config::default() };
        let before = Config { appearance: added(&["A", "B"], &["X"]), ..Config::default() };
        let here = Config { appearance: added(&["A", "C"], &["Y"]), ..Config::default() };
        let merged = Config::merge(&disk, &before, &here).appearance;
        assert_eq!(merged.custom_fonts, ["A", "C"], "B removed here goes, C added here comes, A stays");
        assert_eq!(merged.custom_inspector_fonts, ["Y"]);
        // Another window's addition is kept when this one changed nothing.
        let other = Config { appearance: added(&["A", "D"], &["X", "Z"]), ..Config::default() };
        let merged = Config::merge(&other, &before, &before).appearance;
        assert_eq!(merged.custom_fonts, ["A", "D"]);
        assert_eq!(merged.custom_inspector_fonts, ["X", "Z"]);
    }

    #[test]
    fn a_font_changed_here_does_not_undo_one_changed_in_another_window() {
        let before = Config::default();
        let here = Config { appearance: Appearance { fonts: Fonts { ui: Some("Hack".to_owned()), inspector: None }, ..Appearance::default() }, ..before.clone() };
        let disk = Config {
            appearance: Appearance {
                fonts: Fonts { ui: None, inspector: Some("Hack".to_owned()) },
                inspector_font_size: 20,
                inspector_layout: InspectorLayout::Horizontal,
                ..Appearance::default()
            },
            ..before.clone()
        };
        let merged = Config::merge(&disk, &before, &here).appearance;
        assert_eq!(merged.fonts, Fonts { ui: Some("Hack".to_owned()), inspector: Some("Hack".to_owned()) });
        assert_eq!((merged.inspector_font_size, merged.inspector_layout), (20, InspectorLayout::Horizontal));
        assert_eq!(Config::merge(&disk, &before, &before).appearance, disk.appearance, "nothing changed here: the other window's stays");
    }


    #[test]
    fn a_hand_edited_font_line_round_trips_through_a_file() {
        use crate::appearance::{INSPECTOR_FONT_SIZES, InspectorLayout};
        let dir = std::env::temp_dir().join(format!("lumen-test-fonts-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config");
        std::fs::write(&path, "font = No Such Font\ninspector_font = Also Missing\ninspector_font_size = 99\ninspector_layout = vertical\n").unwrap();
        let loaded = Config::load(&path).unwrap();
        assert_eq!(loaded.appearance.fonts, Fonts { ui: Some("No Such Font".into()), inspector: Some("Also Missing".into()) });
        assert_eq!(loaded.appearance.inspector_font_size, *INSPECTOR_FONT_SIZES.end());
        assert_eq!(loaded.appearance.inspector_layout, InspectorLayout::Vertical);
        loaded.save(&path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        for line in ["font = No Such Font\n", "inspector_font = Also Missing\n", "inspector_font_size = 24\n", "inspector_layout = vertical\n"] {
            assert!(text.contains(line), "missing {line:?} in {text}");
        }
        assert_eq!(Config::load(&path).unwrap(), loaded);
        std::fs::write(&path, "inspector_layout = below\nfont =\n").unwrap();
        let loaded = Config::load(&path).unwrap();
        assert_eq!((loaded.appearance.inspector_layout, loaded.appearance.fonts.clone()), (InspectorLayout::Auto, Fonts::default()));
        loaded.save(&path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        for key in ["font =", "inspector_layout"] {
            assert!(!text.contains(key), "the default is not written: {key}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
