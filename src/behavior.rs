//! The behavior options of the Options window: scrolling,
//! what a plain character key does, what opens on startup and in a new tab.

use std::path::PathBuf;

use crate::i18n::{Language, tr};

/// What a character key pressed without modifiers does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CharKey {
    /// Runs the key's hotkey; Lumen has no single-key hotkeys yet, so the key does nothing.
    TriggerHotkey,
    /// Types into the filter of the folder.
    #[default]
    TypeInFilter,
    /// Selects the first item whose name starts with what was typed.
    SelectTypedItem,
}

impl CharKey {
    pub const ALL: [CharKey; 3] = [CharKey::TriggerHotkey, CharKey::TypeInFilter, CharKey::SelectTypedItem];

    pub fn name(self) -> &'static str {
        match self {
            CharKey::TriggerHotkey => tr!("Trigger Hotkey"),
            CharKey::TypeInFilter => tr!("Type In Filter"),
            CharKey::SelectTypedItem => tr!("Select Typed Item"),
        }
    }

    /// The word the settings file keeps.
    pub fn key(self) -> &'static str {
        match self {
            CharKey::TriggerHotkey => "trigger_hotkey",
            CharKey::TypeInFilter => "type_in_filter",
            CharKey::SelectTypedItem => "select_typed_item",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.key() == key)
    }
}

/// What a window opens on startup, when no folder was given to it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Startup {
    /// The tabs of the last window closed.
    #[default]
    LastSession,
    /// The home folder.
    Home,
    /// A folder chosen in the Options window.
    Folder(PathBuf),
}

impl Startup {
    /// `last_session`, `home` or `folder <path>`.
    pub fn parse(value: &str) -> Option<Self> {
        match value.split_once(' ') {
            Some(("folder", path)) if !path.trim().is_empty() => Some(Startup::Folder(PathBuf::from(path.trim()))),
            None if value == "last_session" => Some(Startup::LastSession),
            None if value == "home" => Some(Startup::Home),
            _ => None,
        }
    }
}

/// The folder a new tab opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NewTab {
    /// `/` on Linux; the drives on Windows.
    Root,
    Home,
    /// The folder of the tab it was opened from.
    #[default]
    Current,
}

impl NewTab {
    pub const ALL: [NewTab; 3] = [NewTab::Root, NewTab::Home, NewTab::Current];

    pub fn name(self) -> &'static str {
        match self {
            NewTab::Root => tr!("Root"),
            NewTab::Home => tr!("Home"),
            NewTab::Current => tr!("Current"),
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            NewTab::Root => "root",
            NewTab::Home => "home",
            NewTab::Current => "current",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|n| n.key() == key)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Behavior {
    /// "Scroll Beyond Last Item".
    pub overscroll: bool,
    /// "Reverse Scroll Direction".
    pub reverse_scroll: bool,
    pub char_key: CharKey,
    pub startup: Startup,
    pub new_tab: NewTab,
    /// The interface's language.
    pub language: Language,
    /// "Show File Extension": off, a file's name is drawn without the last
    /// dot and what follows it.
    pub show_extensions: bool,
    /// "Show System Files": on Windows, the entries that hold both the hidden
    /// and the system attribute (Explorer's protected ones) are listed, with
    /// the hidden files; off, they are left out even with Ctrl+H.
    pub show_system: bool,
    /// "Display Compact Paths": inside the home folder the crumbs start at it,
    /// named after it; off, every path is shown from the root.
    pub compact_paths: bool,
    /// "Display Path Breadcrumbs": after going up, the crumb bar keeps the
    /// subfolders visited below the current folder, dimmed and clickable.
    pub path_breadcrumbs: bool,
    /// "Check for updates on startup" (Linux only): off, Lumen asks GitHub
    /// nothing unless Setup's button is pressed.
    pub check_updates: bool,
}

impl Default for Behavior {
    fn default() -> Self {
        Self {
            overscroll: false,
            reverse_scroll: false,
            char_key: CharKey::default(),
            startup: Startup::default(),
            new_tab: NewTab::default(),
            language: Language::default(),
            show_extensions: true,
            show_system: false,
            compact_paths: true,
            path_breadcrumbs: true,
            check_updates: false,
        }
    }
}
