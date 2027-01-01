//! Application state and the per-frame UI loop.

use std::ffi::OsStr;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eframe::egui;

use crate::clipboard::{Board, Clip, Content, Order, Whose};
use crate::config::{Config, Settings};
use crate::i18n::tr;
use crate::folder_views::{FolderViews, Look};
use crate::fs::count::{Count, Totals};
use crate::fs::index::Crawler;
use crate::fs::watch::{News, Watcher};
use crate::fs::{self, Entry, Lister, Listing, Readers};
use crate::fs::entry::Filters;
use crate::input::{self, Action, Confirm};
use crate::keymap::{self, Shortcut};
use crate::layouts::{self, Layout, LayoutTab};
use crate::ui::layout_box::LayoutEvent;
use crate::menu::Command;
#[cfg(not(windows))]
use crate::menu;
use crate::places::{self, Bookmarks, Disk, DiskReader, DriveInfo, DriveKind, Mount, Place, Recents, Usage, Visits};
use crate::fs::ops::Renamed;
use crate::fs::preview::Previewer;
use crate::fs::transfer::{self, Job, Mode, Outcome, Plan};
use crate::recycle_bin::{self, Recycled};
use crate::behavior::{NewTab, Startup};
use crate::ui::drives_view::{self, DriveRow, DriveSort, DrivesEvent};
use crate::ui::recycle_view::{self, Picks, RecycleEvent, RecycleSort};
use crate::ui::sidebar::{Sidebar, SidebarEvent};
use crate::ui::tabs::TabEvent;
use crate::ui::app_menu::AppMenuEvent;
use crate::ui::toolbar::{Nav, ToolbarEvent};
use crate::ui::context_menu::{ContextMenu, MenuEvent};
use crate::ui::tree::Tree;
use crate::ui::{self, file_list::{ListEvent, RenameEdit}, path_popup::{PathPopup, PopupEvent}, preview::PreviewPane, status_bar::{PickedSize, Status}};

mod flat;
mod rows;
mod tabs;
mod view;

pub use rows::{Sort, SortColumn, visible_rows};
pub use view::{Scroll, View};
use flat::*;
use tabs::*;
#[cfg(test)]
use rows::{LAID_OUT, SPLIT_FILTER, compare};

/// The folder every one of `paths` is in, when they all share one.
#[cfg(any(windows, test))]
fn shared_parent(paths: &[PathBuf]) -> Option<&Path> {
    let parent = paths.first()?.parent()?;
    paths.iter().all(|path| path.parent() == Some(parent)).then_some(parent)
}

/// How long a newly picked view takes to fade in, in seconds: short, so the
/// switch still feels instant.
const VIEW_FADE: f64 = 0.12;
/// How long the icons of the grid take to grow or shrink to a new size, in
/// seconds: the same short time as the fade of a new view.
pub(crate) const ZOOM_TIME: f64 = VIEW_FADE;

/// How long the icon grid has to ease its size and its cards this frame:
/// `ZOOM_TIME`, or none at all when the theme turns animations off (egui's
/// `animation_time` is 0). The one place both go by, so the icons growing and
/// the cards sliding always stop together.
pub(crate) fn zoom_time(ctx: &egui::Context) -> f64 {
    if ctx.global_style().animation_time > 0.0 { ZOOM_TIME } else { 0.0 }
}

/// How often the side panel reads the mounted disks again (free space moves).
const DISKS_INTERVAL: Duration = Duration::from_secs(5);
/// How often the drive letters are looked at, which is cheap: a drive plugged
/// in or ejected shows up within about this.
const MASK_INTERVAL: Duration = Duration::from_millis(500);
/// How often the app wakes up, even idle, to ask the `DiskClock`: only where
/// the drive letters can be looked up.
const DISKS_WATCH: Duration = if cfg!(windows) { MASK_INTERVAL } else { DISKS_INTERVAL };

/// Wait between the first change on disk and the reload. Later changes in that
/// window ride along, so a long copy reloads a few times a second, not per file.
pub const REFRESH_DELAY: Duration = Duration::from_millis(200);

/// How long without a typed character before type-to-select starts a new
/// prefix, in seconds.
const TYPE_SELECT_RESET: f64 = 1.0;

/// How long a notice stays in the status bar.
const NOTICE_TIME: Duration = Duration::from_secs(4);

/// A paste pressed with nothing to paste.
pub(crate) fn nothing_to_paste() -> String {
    match (keymap::key(Shortcut::Copy), keymap::key(Shortcut::Cut)) {
        (Some(copy), Some(cut)) => tr!("Nothing to paste: {0} or {1} first", copy, cut),
        (Some(key), None) | (None, Some(key)) => tr!("Nothing to paste: {0} first", key),
        (None, None) => tr!("Nothing to paste: copy or cut something first").to_owned(),
    }
}

/// A paste dropped because the clipboard changed while it waited.
pub(crate) fn paste_cancelled() -> String {
    match keymap::key(Shortcut::Paste) {
        Some(key) => tr!("Paste cancelled: press {0} again", key),
        None => tr!("Paste cancelled: paste again").to_owned(),
    }
}

/// The subfolders view stopped following the disk.
pub(crate) fn too_many_folders() -> String {
    match keymap::key(Shortcut::Reload) {
        Some(key) => tr!("Too many folders to watch: press {0} to refresh", key),
        None => tr!("Too many folders to watch: refresh to read them again").to_owned(),
    }
}

/// Clears `text` once it has been on screen for `NOTICE_TIME` (`shown`
/// remembers which text and since when); returns how long until then.
fn expire(text: &mut Option<String>, shown: &mut Option<(String, Instant)>, now: Instant) -> Option<Duration> {
    let Some(current) = text.as_ref() else {
        *shown = None;
        return None;
    };
    let since = match shown {
        Some((was, since)) if was == current => *since,
        _ => {
            *shown = Some((current.clone(), now));
            now
        }
    };
    let left = NOTICE_TIME.saturating_sub(now.saturating_duration_since(since));
    if left.is_zero() {
        *text = None;
        *shown = None;
        return None;
    }
    Some(left)
}

/// Schedules the reload that follows changes on disk, with what changed.
#[derive(Default)]
pub struct RefreshTimer {
    due: Option<Instant>,
    news: Option<News>,
}

impl RefreshTimer {
    /// `news` happened; reload at most `REFRESH_DELAY` after the first one.
    /// The news wait together: everything wins, and so do too many folders.
    pub fn note_news(&mut self, now: Instant, news: News) {
        self.due.get_or_insert(now + REFRESH_DELAY);
        let news = match (self.news.take(), news) {
            (Some(News::Folders { folders: mut kept, touched: mut kept_touched }), News::Folders { folders, touched }) => {
                kept.extend(folders);
                kept_touched.extend(touched);
                News::Folders { folders: kept, touched: kept_touched }
            }
            (None, news) => news,
            _ => News::All,
        };
        self.news = Some(match news {
            News::Folders { folders, touched } if folders.len() > fs::watch::NEWS_LIMIT || touched.len() > fs::watch::TOUCHED_LIMIT => News::All,
            news => news,
        });
    }

    /// `news` is Lumen's own doing, which shows without the delay.
    pub fn note_now(&mut self, now: Instant, news: News) {
        self.note_news(now, news);
        self.due = Some(self.due.map_or(now, |at| at.min(now)));
    }

    /// What changed, if it is time to reload; clears the schedule when it is.
    pub fn take_due(&mut self, now: Instant) -> Option<News> {
        if !self.due.is_some_and(|at| now >= at) {
            return None;
        }
        self.due = None;
        self.news.take()
    }

    /// How long until the scheduled reload, to wake the UI then.
    pub fn wait(&self, now: Instant) -> Option<Duration> {
        self.due.map(|at| at.saturating_duration_since(now))
    }
}

/// Decides when the side panel's disks are read again. Where the drive
/// letters can be looked up (Windows) they are checked every `MASK_INTERVAL`
/// and a change reads the disks at once; the free space is read every
/// `DISKS_INTERVAL` all the same.
#[derive(Default)]
struct DiskClock {
    mask: Option<u32>,
    checked: Option<Instant>,
}

impl DiskClock {
    /// Whether to read the disks now: `read` is when they last were, `mask`
    /// looks up the drive letters (called at most once per `MASK_INTERVAL`).
    fn due(&mut self, read: Option<Instant>, now: Instant, mask: impl FnOnce() -> Option<u32>) -> bool {
        let mut changed = false;
        if self.checked.is_none_or(|at| now.saturating_duration_since(at) >= MASK_INTERVAL) {
            self.checked = Some(now);
            if let Some(new) = mask() {
                // The first mask seen is only remembered.
                changed = self.mask.is_some_and(|old| places::drives_changed(old, new));
                self.mask = Some(new);
            }
        }
        changed || read.is_none_or(|at| now.saturating_duration_since(at) >= DISKS_INTERVAL)
    }
}

/// What a Windows menu was opened on, kept to build it again once the
/// shell's items arrive.
#[cfg(windows)]
enum MenuBasis {
    Entries { selection: Vec<Entry>, bookmarked: bool, can_paste: bool },
    Background { can_paste: bool, sort: Sort },
    /// A side panel item: its own path, bookmarked or not.
    Place { path: PathBuf, bookmarked: bool },
}

#[cfg(windows)]
impl MenuBasis {
    /// The menu with these shell items (none: Lumen's own).
    fn items(&self, shell: Vec<crate::menu::Item>) -> Vec<crate::menu::Item> {
        match self {
            Self::Entries { selection, bookmarked, can_paste } => {
                let selection: Vec<&Entry> = selection.iter().collect();
                crate::shell_menu::entry_menu(shell, &selection, *bookmarked, *can_paste)
            }
            Self::Background { can_paste, sort } => crate::shell_menu::background_menu(shell, *can_paste, *sort),
            Self::Place { path, bookmarked } => crate::shell_menu::place_menu(shell, path, *bookmarked),
        }
    }
}

/// A destructive operation waiting for the user's Enter or Escape.
enum Dialog {
    /// The selected entries; `select` is the row to land on once they are gone.
    Trash { paths: Vec<PathBuf>, select: Option<PathBuf>, subject: ui::confirm::Subject },
    /// Shift+Delete: the same, deleted for good.
    Delete { paths: Vec<PathBuf>, select: Option<PathBuf>, subject: ui::confirm::Subject },
    /// Renaming onto an existing name; the edit resumes if the user says no.
    Replace(RenameEdit),
    /// Pasting onto an existing name.
    Paste { source: PathBuf, target: PathBuf, mode: Mode },
    /// The Recycle Bin view's Delete: the picked entries, gone for good.
    Purge { items: Vec<Recycled>, subject: ui::confirm::Subject },
    /// Empty Trash: the `count` entries of the trash on screen, gone for good.
    EmptyTrash { count: usize, bin: TrashBin },
    /// The layouts box's trash icon.
    DeleteLayout { name: String },
}

/// The trash Empty Trash empties.
enum TrashBin {
    /// Linux: the trash place, a freedesktop `Trash/files`.
    Trash(PathBuf),
    /// Windows: the Recycle Bin view's entries, as listed when asked.
    Recycled(Vec<Recycled>),
}

impl Dialog {
    fn title(&self) -> &'static str {
        match self {
            Self::Trash { .. } => tr!("Move to Trash"),
            Self::Delete { .. } | Self::Purge { .. } => tr!("Delete Permanently"),
            Self::EmptyTrash { .. } => tr!("Empty Trash"),
            Self::Replace(_) | Self::Paste { .. } => tr!("Replace"),
            Self::DeleteLayout { .. } => tr!("Delete Layout"),
        }
    }

    /// What a trash or delete removes, shown under the message.
    fn subject(&self) -> Option<&ui::confirm::Subject> {
        match self {
            Self::Trash { subject, .. } | Self::Delete { subject, .. } | Self::Purge { subject, .. } => Some(subject),
            Self::Replace(_) | Self::Paste { .. } | Self::EmptyTrash { .. } | Self::DeleteLayout { .. } => None,
        }
    }

    /// It cannot be undone.
    fn danger(&self) -> bool {
        matches!(self, Self::Delete { .. } | Self::Purge { .. } | Self::EmptyTrash { .. } | Self::DeleteLayout { .. })
    }

    fn message(&self) -> String {
        match self {
            Self::Trash { paths, .. } => match paths.as_slice() {
                [one] => tr!("Move “{0}” to the trash?", file_name(one).unwrap_or_default()),
                many => tr!("Move {0} items to the trash?", many.len()),
            },
            Self::Delete { paths, .. } => match paths.as_slice() {
                [one] => tr!("Permanently delete “{0}”? This cannot be undone.", file_name(one).unwrap_or_default()),
                many => tr!("Permanently delete {0} items? This cannot be undone.", many.len()),
            },
            Self::Purge { items, .. } => match items.as_slice() {
                [one] => tr!("Permanently delete “{0}”? This cannot be undone.", one.name),
                many => tr!("Permanently delete {0} items? This cannot be undone.", many.len()),
            },
            Self::EmptyTrash { count: 1, .. } => tr!("Permanently delete the 1 item in the trash? This cannot be undone.").to_owned(),
            Self::EmptyTrash { count, .. } => tr!("Permanently delete all {0} items in the trash? This cannot be undone.", count),
            Self::Replace(edit) => tr!("“{0}” already exists. Replace it? The existing one goes to the trash.", edit.text),
            Self::Paste { target, .. } => {
                tr!("“{0}” already exists here. Replace it? The existing one goes to the trash.", file_name(target).unwrap_or_default())
            }
            Self::DeleteLayout { name } => tr!("Delete the layout “{0}”?", name),
        }
    }

    fn yes_label(&self) -> &'static str {
        match self {
            Self::Trash { .. } => tr!("Move to Trash"),
            Self::Delete { .. } | Self::Purge { .. } | Self::DeleteLayout { .. } => tr!("Delete"),
            Self::EmptyTrash { .. } => tr!("Empty Trash"),
            Self::Replace(_) | Self::Paste { .. } => tr!("Replace"),
        }
    }

    /// The line under the message saying what the keys do.
    fn hint(&self) -> &'static str {
        match self {
            Self::Paste { .. } => tr!("Enter to replace · Esc to skip"),
            Self::Delete { .. } | Self::Purge { .. } | Self::EmptyTrash { .. } | Self::DeleteLayout { .. } => tr!("Enter to delete · Esc to cancel"),
            Self::Trash { .. } | Self::Replace(_) => tr!("Enter to confirm · Esc to cancel"),
        }
    }

    /// The other answer (Escape): a paste goes on without this item.
    fn no_label(&self) -> &'static str {
        match self {
            Self::Paste { .. } => tr!("Skip"),
            Self::Trash { .. } | Self::Delete { .. } | Self::Purge { .. } | Self::EmptyTrash { .. } | Self::Replace(_) | Self::DeleteLayout { .. } => tr!("Cancel"),
        }
    }
}

/// Copy Path: one path per line.
fn paths_text(paths: &[&Path]) -> String {
    paths.iter().map(|path| path.display().to_string()).collect::<Vec<_>>().join("\n")
}

fn file_name(path: &Path) -> Option<String> {
    path.file_name().map(|n| n.to_string_lossy().into_owned())
}

/// A paste of the clipboard: its entries go one at a time, each as a [`Job`]
/// or a question about a taken name.
struct Batch {
    mode: Mode,
    /// The folder on screen when Ctrl+V was pressed; browsing elsewhere
    /// meanwhile does not move the rest.
    dest: PathBuf,
    /// Every entry of the paste, to tell its own from a clipboard set since.
    sources: Vec<PathBuf>,
    /// A taken name found while something else had the keyboard: asked once
    /// it is free, so a key meant for that never answers this.
    parked: Option<Dialog>,
    /// Entries not started yet, in order.
    queue: VecDeque<PathBuf>,
    total: usize,
    /// Where the last finished entry landed, to select it at the end.
    landed: Option<PathBuf>,
    /// Entries already in this folder (a cut pasted where it lives).
    in_place: Vec<PathBuf>,
}

impl Batch {
    /// Which entry is running, counted from 1, when there is more than one.
    fn item(&self) -> Option<(usize, usize)> {
        (self.total > 1).then(|| (self.total - self.queue.len(), self.total))
    }
}

/// Who decides the restart into a staged update.
#[cfg(any(windows, target_os = "linux"))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum RestartBy {
    /// Lumen, as soon as nothing runs.
    #[default]
    Itself,
    /// The user: a file operation failed, and restarting would close over its
    /// error. `told` once the notice said the update waits.
    User { told: bool },
    /// The user pressed "Restart to update": as soon as nothing runs.
    Asked,
}

/// A paste in progress and where it lands.
struct Running {
    job: Job,
    target: PathBuf,
}

pub struct LumenApp {
    /// The tab on screen.
    tab: Tab,
    /// Every tab in bar order; the slot of the tab on screen is empty.
    tabs: Vec<Option<Tab>>,
    /// Index of the tab on screen in `tabs`.
    active: usize,
    /// The tabs closed in this window, the last one at the end; not saved.
    closed_tabs: Vec<ClosedTab>,
    /// Print listing times (LUMEN_LOG=1); new tabs inherit it.
    log: bool,
    /// Where settings are saved; `None` keeps them in memory (tests).
    config_path: Option<PathBuf>,
    /// The settings last written, to save only when something changed.
    saved: Config,
    /// Inner window size in points, saved when Lumen closes.
    window: Option<[f32; 2]>,
    /// Whether the window is maximized, saved when Lumen closes. `window`
    /// keeps the restored size meanwhile.
    maximized: bool,
    /// The zoom of the last frame, to tell the frame where it changes.
    window_zoom: Option<f32>,
    path_popup: PathPopup,
    /// The session's second of the latest input, hidden window or not.
    input_time: f64,
    /// Files' own icons (an .exe's), loaded off the UI thread.
    file_icons: crate::ui::file_icons::FileIcons,
    /// Image files' pictures for the Icons views, read off the UI thread.
    thumbnails: crate::ui::thumbnails::Thumbnails,
    /// The right-click menu, while open.
    context_menu: Option<ContextMenu>,
    /// The right click that closed the menu, and the frames until it is sent again to what was under it.
    right_click_again: Option<(egui::Pos2, u8)>,
    /// The open menu is a row's (not the folder's): its commands act on the selection.
    context_on_entry: bool,
    /// The check for a newer release and its download.
    #[cfg(any(windows, target_os = "linux"))]
    updater: crate::setup::update::Updater,
    /// The installed binary to start once this window has closed.
    #[cfg(any(windows, target_os = "linux"))]
    restart: Option<PathBuf>,
    #[cfg(any(windows, target_os = "linux"))]
    restart_by: RestartBy,
    /// Where closing leaves the new version it started, for [`see_it_open`].
    #[cfg(any(windows, target_os = "linux"))]
    opened: Opened,
    /// When the last send ended well: the restart lets that be read.
    #[cfg(target_os = "linux")]
    sent_at: Option<Instant>,
    /// The devices "Send with Tailscale" offers, and the sends under way.
    #[cfg(target_os = "linux")]
    tailscale: crate::tailscale::Tailscale,
    /// What the entries' menu was opened on: a folder read again meanwhile may
    /// move the selection, and what is picked must not land on another file.
    menu_entries: Vec<Entry>,
    /// Lumen Setup, while it is on screen: it takes the whole window.
    setup: Option<ui::setup_view::SetupScreen>,
    /// What Setup reads and changes on this machine; `None` under test unless one is injected.
    system: Option<Box<dyn crate::setup::System>>,
    /// Lumen comes from its installer ([`crate::setup::BY_INSTALLER`]): Setup points to it.
    by_installer: bool,
    /// Whether the menu's Lumen Setup row opens the screen: [`Self::setup_opens`],
    /// read once the system is known, not every frame.
    setup_row: bool,
    /// The shell's menu behind the open one, loading or loaded, whose items it runs.
    #[cfg(windows)]
    shell_menu: Option<crate::shell_menu::native::Loader>,
    /// Where the menu shows once the shell's items are ready: it shows whole,
    /// never Lumen's items first and the shell's later.
    #[cfg(windows)]
    menu_pending: Option<egui::Pos2>,
    /// What the open menu was built from, to build it again with the shell's items.
    #[cfg(windows)]
    menu_basis: Option<MenuBasis>,
    /// A shell item running on the menu's thread: its error, once it ran.
    #[cfg(windows)]
    shell_run: Option<std::sync::mpsc::Receiver<Result<(), String>>>,
    /// Wakes the UI from the shell menu's thread.
    #[cfg(windows)]
    repaint: egui::Context,
    /// Lumen's window, for what the shell runs on its behalf.
    #[cfg(windows)]
    hwnd: Option<isize>,
    /// Files dropped from other apps on Wayland (winit has none there; X11 has
    /// its own below, Windows through Lumen's own drop target after it).
    #[cfg(target_os = "linux")]
    wayland_dnd: crate::wayland_dnd::Receiver,
    /// Files dropped from other apps on X11: Lumen's own XDND target, since
    /// winit's answers every position with one fixed action.
    #[cfg(target_os = "linux")]
    x11_dnd: crate::x11_dnd::Receiver,
    /// Files dropped from other apps on Windows: Lumen's own OLE drop target.
    #[cfg(windows)]
    windows_drop: crate::windows_drop::Receiver,
    /// Where New ▸ finds templates (~/Templates or its translation).
    templates: Option<PathBuf>,
    dialog: Option<Dialog>,
    rename: Option<RenameEdit>,
    /// What Paste pastes: Lumen's own Copy or Cut, or another app's files.
    clipboard: Option<Clip>,
    /// `clipboard` came from another app: not greyed, and not Lumen's to cancel or publish.
    clip_outside: bool,
    /// Grows each time `clipboard` is set, to tell a cut from an equal one set since.
    clip_serial: u64,
    /// `clip_serial` when the batch started.
    batch_clip: u64,
    /// `clip_outside` when the batch started.
    batch_outside: bool,
    /// The last entries a paste moved away, all of them.
    moved_away: Vec<PathBuf>,
    /// How many more times their cut is taken off if it comes back: a
    /// clipboard manager may put back whatever is emptied.
    clears_left: u8,
    /// The id of the last selection of another app the backend told of.
    clip_id: u64,
    /// Another app's list is still being read.
    clip_reading: bool,
    /// A paste asked for while it was: the selection it was pressed for, and
    /// the folder.
    waiting_paste: Option<(u64, PathBuf)>,
    /// Shares `clipboard` with the system's, through the backends below.
    board: Board,
    #[cfg(target_os = "linux")]
    wayland_clipboard: crate::wayland_clipboard::Backend,
    #[cfg(target_os = "linux")]
    x11_clipboard: crate::x11_clipboard::Backend,
    #[cfg(windows)]
    windows_clipboard: crate::windows_clipboard::Backend,
    /// Copy or move running in the background; one at a time.
    job: Option<Running>,
    /// The paste that job belongs to, with the entries still to go.
    batch: Option<Batch>,
    bookmarks: Bookmarks,
    recents: Recents,
    /// Folders visited, scored for the quick jump.
    visits: Visits,
    /// Home, Downloads... and the trash, found once at startup.
    places: Vec<Place>,
    /// Where trashed files live; nothing in it may be trashed again.
    trash: Option<PathBuf>,
    /// Mounted disks with their usage, and when they were read.
    disks: (Option<Instant>, Vec<(Mount, Option<Usage>)>),
    /// What each disk's last read found about its kind and file system.
    disk_infos: HashMap<PathBuf, DriveInfo>,
    /// The read of the disks under way on its own thread, if any.
    disk_reader: DiskReader,
    /// When they are read again.
    disk_clock: DiskClock,
    /// The This PC view's rows: `disks` with each drive's type and file system.
    drives: Vec<DriveRow>,
    /// How the This PC view's headers sorted the drives, if one was clicked.
    drive_sort: Option<DriveSort>,
    /// The This PC view's column widths (not saved).
    drive_columns: drives_view::Widths,
    /// Fits them while no border was dragged by hand.
    drive_fit: ui::file_list::AutoFit,
    /// The Recycle Bin view's entries of every drive, ordered as `recycle_sort` says.
    recycled: Vec<Recycled>,
    recycle_sort: Option<RecycleSort>,
    /// The Recycle Bin view's column widths (not saved).
    recycle_columns: recycle_view::Widths,
    recycle_fit: ui::file_list::AutoFit,
    /// The bins are to be read again as soon as they are shown.
    recycle_stale: bool,
    /// Whether the view was on screen last frame: showing it again reads the bins.
    recycle_shown: bool,
    recycle_reader: recycle_bin::Reader,
    /// A row to bring into view after a key moved the cursor.
    recycle_scroll: Option<usize>,
    sidebar_open: bool,
    /// The view and order of a folder with no saved rule.
    default_look: Look,
    /// Saved view settings per folder.
    folder_views: FolderViews,
    /// The cells' lines as last drawn, in views laid out in lines (Icons);
    /// the arrows move through them.
    grid: Option<ui::grid::GridShape>,
    /// When (egui time, seconds) a click on a grey folder opened its folder,
    /// so the second click of a double click there opens nothing.
    folder_opened_at: Option<f64>,
    /// The view last drawn and when (egui time, seconds) the list started
    /// showing it: a new view fades in for `VIEW_FADE`.
    shown_layout: (ui::view_size::Layout, f64),
    /// The icon growth drawn while it eases to the tab's view size.
    zoom: ui::view_size::Zoom,
    /// What the icon grid remembers to slide its cards when the row length changes.
    slide: ui::grid::Slide,
    /// The list's column widths.
    columns: ui::file_list::Widths,
    /// Which list columns are shown.
    shown_columns: ui::file_list::Shown,
    /// The list's columns from left to right.
    column_order: ui::file_list::Order,
    /// Folder size and counts being computed (Alt+R); one at a time.
    counting: Option<Count>,
    /// Informational line in the status bar ("1 item copied").
    notice: Option<String>,
    /// The notice on screen and when it first showed, to clear it later.
    notice_shown: Option<(String, Instant)>,
    /// The same for the red error line.
    error_shown: Option<(String, Instant)>,
    /// Watches the folder on screen; changes schedule a refresh.
    watcher: Watcher,
    refresh: RefreshTimer,
    /// Watches the folder of the user's color themes, once it is there.
    themes_watcher: Option<Watcher>,
    /// The folders outside it that linked theme files point into, each watched.
    theme_link_watchers: Vec<(PathBuf, Watcher)>,
    /// When the themes that changed on disk are read again.
    themes_due: Option<Instant>,
    /// Side panel toggled with Space.
    preview_open: bool,
    /// What type-to-select (Select Typed Item) has typed and when (egui time,
    /// seconds) the last character came: a pause of `TYPE_SELECT_RESET` ends it.
    typed: Option<(String, f64)>,
    /// Ctrl+F filter mode: letters go to the filter whatever Character Key
    /// Action says. `Some(false)` until the filter holds text, `Some(true)`
    /// after; Esc, or the filter left empty after that, ends it.
    filter_mode: Option<bool>,
    /// The Backspace or Esc being held started by undoing something softer
    /// (filter text, a count), so the hold must not run on into the next thing.
    hold_absorbed: bool,
    previewer: Previewer,
    /// What the panel shows: the selected entry, once its preview loads.
    preview: Option<PreviewPane>,
    /// The color schemes in use (Options window).
    schemes: ui::theme::Schemes,
    /// The appearance options (Options window): scale, spacing, corners,
    /// animations and tooltips.
    appearance: crate::appearance::Appearance,
    /// The scheme's animated backdrop: its clock and last picture.
    backdrop: ui::backdrop::Backdrop,
    /// The behavior options (Options window).
    behavior: crate::behavior::Behavior,
    /// The Options window (Ctrl+,).
    options: ui::options::Options,
    /// The Search Tabs box (Ctrl+Shift+A, the ▾).
    tab_search: ui::tab_search::TabSearch,
    /// The layouts box (☰ ▸ Load Layout, Save Layout).
    layout_box: ui::layout_box::LayoutBox,
    /// The layout last loaded or saved in this window.
    active_layout: Option<String>,
    /// A loaded layout's window size, unzoomed, waiting for the window to stop
    /// being maximized, and the egui time (seconds) to give up at.
    window_wait: Option<([f32; 2], f64)>,
    /// The window opened at the size it was saved with, not yet checked against
    /// the screen (see `fit_screen_at_start`).
    fit_screen: bool,
    /// The language the places and disks were last named in.
    named_in: crate::i18n::Lang,
}

/// A box or window a focused button opens must not read the key that pressed
/// the button too: Enter would use its first row or close it, Space would type " ".
fn use_up_activation(ctx: &egui::Context) {
    ctx.input_mut(|i| {
        i.consume_key(egui::Modifiers::NONE, egui::Key::Enter);
        if i.consume_key(egui::Modifiers::NONE, egui::Key::Space) {
            i.events.retain(|e| !matches!(e, egui::Event::Text(t) if t == " "));
        }
    });
}

/// Global look and feel: Lumen's appearance options at their defaults, and
/// scroll animations kept subtle (50-90 ms) so the keyboard feels instant;
/// list-wide changes skip them entirely (see [`Scroll`]).
fn apply_style(ctx: &egui::Context) {
    // Ctrl+Plus / Ctrl+Minus move the view slider (Action::ZoomIn), they do
    // not zoom the whole window as egui would.
    ctx.options_mut(|o| o.zoom_with_keyboard = false);
    crate::appearance::Appearance::default().apply(ctx);
}

/// The preview panel: the inspector to the right (Horizontal) or along the
/// bottom (Vertical), and Auto picks from the room the list and the inspector
/// share. Returns the rect the panel took.
fn show_preview_panel(ui: &mut egui::Ui, layout: crate::appearance::InspectorLayout, content: impl FnOnce(&mut egui::Ui)) -> egui::Rect {
    use crate::appearance::InspectorLayout;
    let room = ui.available_rect_before_wrap().size();
    let panel = match layout.resolved(room) {
        // The bottom panel has its own id: the two sizes must not overwrite each other.
        InspectorLayout::Vertical => egui::Panel::bottom("preview_bottom").resizable(true).default_size(room.y * 0.4).size_range(120.0..=(room.y * 0.75)),
        _ => egui::Panel::right("preview").resizable(true).default_size(room.x * 0.4).size_range(200.0..=(room.x * 0.75)),
    };
    let frame = crate::ui::backdrop::panel_frame(ui.ctx(), egui::Frame::side_top_panel(ui.style()));
    panel.frame(frame).show(ui, content).response.rect
}

impl LumenApp {
    pub fn new(ctx: &egui::Context, start: PathBuf, log: bool) -> Self {
        apply_style(ctx);
        let mut app = Self {
            tab: Tab::new(start.clone(), None, log),
            tabs: vec![None],
            closed_tabs: Vec::new(),
            active: 0,
            log,
            config_path: None,
            saved: Config::default(),
            window: None,
            maximized: false,
            window_zoom: None,
            path_popup: PathPopup::default(),
            input_time: 0.0,
            file_icons: Default::default(),
            thumbnails: Default::default(),
            context_menu: None,
            right_click_again: None,
            context_on_entry: false,
            #[cfg(any(windows, target_os = "linux"))]
            updater: crate::setup::update::Updater::new({
                let ctx = ctx.clone();
                move || ctx.request_repaint()
            }),
            #[cfg(any(windows, target_os = "linux"))]
            restart: None,
            #[cfg(any(windows, target_os = "linux"))]
            restart_by: RestartBy::default(),
            #[cfg(any(windows, target_os = "linux"))]
            opened: Opened::default(),
            #[cfg(target_os = "linux")]
            sent_at: None,
            #[cfg(target_os = "linux")]
            tailscale: crate::tailscale::Tailscale::new({
                let ctx = ctx.clone();
                move || ctx.request_repaint()
            }),
            menu_entries: Vec::new(),
            setup: None,
            system: None,
            by_installer: crate::setup::BY_INSTALLER,
            setup_row: false,
            #[cfg(windows)]
            shell_menu: None,
            #[cfg(windows)]
            menu_pending: None,
            #[cfg(windows)]
            menu_basis: None,
            #[cfg(windows)]
            shell_run: None,
            #[cfg(windows)]
            repaint: ctx.clone(),
            #[cfg(windows)]
            hwnd: None,
            #[cfg(target_os = "linux")]
            wayland_dnd: Default::default(),
            #[cfg(target_os = "linux")]
            x11_dnd: Default::default(),
            #[cfg(windows)]
            windows_drop: Default::default(),
            templates: None,
            dialog: None,
            rename: None,
            clipboard: None,
            clip_outside: false,
            clip_serial: 0,
            batch_clip: 0,
            batch_outside: false,
            moved_away: Vec::new(),
            clears_left: 0,
            clip_id: 0,
            clip_reading: false,
            waiting_paste: None,
            board: Board::default(),
            #[cfg(target_os = "linux")]
            wayland_clipboard: Default::default(),
            #[cfg(target_os = "linux")]
            x11_clipboard: Default::default(),
            #[cfg(windows)]
            windows_clipboard: Default::default(),
            batch: None,
            job: None,
            counting: None,
            bookmarks: Bookmarks::default(),
            recents: Recents::default(),
            visits: Visits::default(),
            places: Vec::new(),
            trash: None,
            disks: (None, Vec::new()),
            disk_infos: HashMap::new(),
            disk_reader: DiskReader::default(),
            disk_clock: DiskClock::default(),
            drives: Vec::new(),
            drive_sort: None,
            drive_columns: drives_view::DEFAULT_WIDTHS,
            drive_fit: ui::file_list::AutoFit::default(),
            recycled: Vec::new(),
            recycle_sort: Some(RecycleSort::NEWEST),
            recycle_columns: recycle_view::DEFAULT_WIDTHS,
            recycle_fit: ui::file_list::AutoFit::default(),
            recycle_stale: false,
            recycle_shown: false,
            recycle_reader: recycle_bin::Reader::default(),
            recycle_scroll: None,
            sidebar_open: true,
            default_look: Look::default(),
            folder_views: FolderViews::default(),
            grid: None,
            folder_opened_at: None,
            shown_layout: (ui::view_size::Layout::Details, f64::NEG_INFINITY),
            zoom: ui::view_size::Zoom::default(),
            slide: ui::grid::Slide::default(),
            columns: ui::file_list::DEFAULT_WIDTHS,
            shown_columns: ui::file_list::ALL_SHOWN,
            column_order: ui::file_list::DEFAULT_ORDER,
            notice: None,
            notice_shown: None,
            error_shown: None,
            watcher: Watcher::new({
                let ctx = ctx.clone();
                move || ctx.request_repaint()
            }),
            refresh: RefreshTimer::default(),
            themes_watcher: None,
            theme_link_watchers: Vec::new(),
            themes_due: None,
            preview_open: false,
            typed: None,
            filter_mode: None,
            hold_absorbed: false,
            previewer: Previewer::new(),
            preview: None,
            schemes: ui::theme::Schemes::default(),
            appearance: crate::appearance::Appearance::default(),
            backdrop: Default::default(),
            behavior: crate::behavior::Behavior::default(),
            options: ui::options::Options::default(),
            tab_search: ui::tab_search::TabSearch::default(),
            layout_box: Default::default(),
            active_layout: None,
            window_wait: None,
            fit_screen: false,
            named_in: crate::i18n::current(),
        };
        if let Some(home) = fs::home_dir() {
            let data_home = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()).map(PathBuf::from);
            let trash = places::trash_dir(&home, data_home.as_deref());
            let config_home = std::env::var_os("XDG_CONFIG_HOME")
                .filter(|v| !v.is_empty())
                .map_or_else(|| home.join(".config"), PathBuf::from);
            let user_dirs = std::fs::read_to_string(config_home.join("user-dirs.dirs")).ok();
            let trash_place = cfg!(unix).then_some(trash.as_path());
            app.places = places::with_recycle_bin(places::with_this_pc(places::places(&home, user_dirs.as_deref(), trash_place), cfg!(windows)), cfg!(windows));
            #[cfg(not(windows))]
            {
                let folders = app.places.iter().map(|p| (p.path.clone(), p.icon.to_owned())).collect();
                app.file_icons.set_setup(crate::ui::file_icons::native::Setup::from_env(folders));
            }
            app.templates = places::templates_dir(&home, user_dirs.as_deref());
            app.trash = cfg!(unix).then_some(trash);
        }
        app.navigate(ctx, start, None);
        app
    }

    /// Starts with saved settings, writing changes back to their file.
    pub fn with_config(ctx: &egui::Context, start: PathBuf, log: bool, settings: Settings) -> Self {
        let Settings { config, path, error } = settings;
        let mut app = Self::new(ctx, start, log);
        // Known by the first right click.
        #[cfg(target_os = "linux")]
        app.tailscale.ask();
        // Shown once the startup listing lands (it clears the error line).
        app.tab.error_after_load = error;
        // The startup listing has not landed yet: it is sorted with these.
        app.tab.view.sort = config.sort;
        app.tab.view.show_hidden = config.show_hidden;
        app.tab.view.show_system = config.behavior.show_system;
        app.sidebar_open = config.sidebar;
        app.preview_open = config.preview;
        app.tab.view_size = config.view;
        app.default_look = Look { view: config.view, sort: config.sort };
        app.folder_views = config.folder_views;
        app.columns = config.columns;
        app.shown_columns = config.shown_columns;
        app.column_order = config.column_order;
        app.bookmarks = Bookmarks::from_paths(config.bookmarks);
        app.visits = Visits::from_list(config.visited);
        app.window = config.window;
        app.maximized = config.maximized;
        app.schemes = config.schemes;
        // Before the schemes apply: a chosen theme of the user's needs its file read.
        if let Some(path) = &path {
            ui::user_themes::open(path.with_file_name("themes"));
            app.watch_themes(ctx);
            keymap::open(path.with_file_name("keymap"));
        }
        app.schemes.apply(ctx);
        // After the scheme: it sets the corners and the cursor blink again.
        app.appearance = config.appearance;
        app.appearance.apply(ctx);
        // The chosen fonts are read off the UI thread: the first frames show
        // egui's own. Not under test: a test must not crawl the machine.
        if !cfg!(test) {
            crate::fonts::install_in_background(ctx, app.appearance.fonts.clone());
        }
        app.behavior = config.behavior;
        // The places were named in English above: the first frame names them again.
        app.behavior.language.apply();
        // In the language just chosen.
        app.notice = keymap::notice();
        app.saved = app.settings(true);
        app.config_path = path;
        app
    }

    /// Opens what `start` says with the saved settings: one folder, or what
    /// Load On Startup says (the last session's tabs, home, or a chosen
    /// folder); `home` stands in for folders that are gone.
    pub fn start(ctx: &egui::Context, start: Start, home: &Path, log: bool, settings: Settings) -> Self {
        // A test must not read what is installed on the machine.
        Self::start_on(ctx, start, home, log, settings, |record_file| if cfg!(test) { None } else { real_system(record_file) })
    }

    /// [`Self::start`] on the machine `system` gives for the install record's file.
    fn start_on(ctx: &egui::Context, start: Start, home: &Path, log: bool, settings: Settings, system: impl FnOnce(Option<PathBuf>) -> Option<Box<dyn crate::setup::System>>) -> Self {
        #[cfg(any(windows, target_os = "linux"))]
        let (updated, failed) = match &start {
            Start::Updated => (true, None),
            Start::UpdateFailed(why) => (false, Some(why.clone())),
            _ => (false, None),
        };
        let (tabs, active) = match start {
            Start::Folder(path) => (vec![path], 0),
            Start::Updated | Start::UpdateFailed(_) => restore_tabs(&settings.config.tabs, settings.config.active_tab, home),
            Start::Restore => match &settings.config.behavior.startup {
                Startup::LastSession => restore_tabs(&settings.config.tabs, settings.config.active_tab, home),
                Startup::Home => (vec![home.to_path_buf()], 0),
                Startup::Folder(path) => restore_tabs(std::slice::from_ref(path), 0, home),
            },
        };
        // Read before anything saves: the file is not there on the very first start.
        let first_start = settings.path.as_deref().is_some_and(|path| !path.exists());
        let record_file = settings.path.as_deref().and_then(crate::setup::record_path);
        let mut app = Self::with_config(ctx, tabs[active].clone(), log, settings);
        // Only here, never in `new`, and not under test: a test must not
        // crawl the machine.
        if !cfg!(test) {
            app.path_popup = PathPopup::with_quick_jump(Box::new(start_index));
        }
        app.system = system(record_file);
        app.setup_row = app.setup_opens();
        let origin = app.system.as_deref().map(|system| system.origin());
        if origin.is_some_and(|origin| opens_setup_at_start(first_start, &origin, !cfg!(debug_assertions))) {
            app.open_setup();
        }
        // The others list when they are first shown (see `select_tab`).
        app.tabs = tabs
            .iter()
            .enumerate()
            .map(|(i, path)| (i != active).then(|| Tab::new(path.clone(), Some(&app.tab), log)))
            .collect();
        app.active = active;
        #[cfg(any(windows, target_os = "linux"))]
        {
            if updated {
                app.after_update();
            }
            if let Some(why) = failed {
                app.after_failed_update(&why);
            }
            #[cfg(windows)]
            if !updated {
                app.refresh_version();
            }
            app.check_at_start();
        }
        #[cfg(windows)]
        app.remove_old_exes();
        app
    }

    /// The tabs' folders in bar order and which one is on screen.
    fn session(&self) -> (Vec<PathBuf>, usize) {
        let folders = self.tabs.iter().map(|slot| slot.as_ref().unwrap_or(&self.tab).view.current.clone()).collect();
        (folders, self.active)
    }

    /// The settings as they are now. The window size and the session are
    /// the ones last saved unless `with_window`: they are written when Lumen closes.
    fn settings(&self, with_window: bool) -> Config {
        Config {
            sort: self.default_look.sort,
            show_hidden: self.tab.view.show_hidden,
            sidebar: self.sidebar_open,
            preview: self.preview_open,
            window: if with_window { self.window } else { self.saved.window },
            maximized: if with_window { self.maximized } else { self.saved.maximized },
            bookmarks: self.bookmarks.paths().to_vec(),
            view: self.default_look.view,
            columns: self.columns,
            shown_columns: self.shown_columns,
            column_order: self.column_order,
            tabs: if with_window { self.session().0 } else { self.saved.tabs.clone() },
            active_tab: if with_window { self.session().1 } else { self.saved.active_tab },
            visited: if with_window { self.visits.list().to_vec() } else { self.saved.visited.clone() },
            folder_views: self.folder_views.clone(),
            schemes: self.schemes,
            behavior: self.behavior.clone(),
            appearance: self.appearance.clone(),
            unknown: self.saved.unknown.clone(),
        }
    }

    /// Writes the settings when they differ from the file.
    /// Another Lumen window may have saved meanwhile: the file is read again
    /// and only what changed here is written over it. Returns why it failed.
    fn save_settings(&mut self, with_window: bool) -> Option<String> {
        self.keep_rule();
        let path = self.config_path.clone()?;
        let settings = self.settings(with_window);
        // Closing always writes: the last window closed leaves its session.
        if settings == self.saved && !with_window {
            return None;
        }
        let merged = Config::load(&path).and_then(|disk| {
            let mut merged = Config::merge(&disk, &self.saved, &settings);
            if with_window {
                (merged.tabs, merged.active_tab) = (settings.tabs.clone(), settings.active_tab);
            }
            merged.save(&path).map(|()| merged)
        });
        match merged {
            Ok(merged) => {
                // Bookmarks are shared: list the other window's too. The rest
                // of this window (its sort, its panels) stays as the user left it.
                self.bookmarks = Bookmarks::from_paths(merged.bookmarks.clone());
                self.saved = Config { bookmarks: merged.bookmarks, ..settings };
            }
            Err(err) => {
                let why = tr!("Cannot save settings: {0}", err);
                self.tab.view.error = Some(why.clone());
                // The next change tries again, not every frame.
                self.saved = settings;
                return Some(why);
            }
        }
        None
    }

    /// Fits This PC's columns to `width` while none was dragged by hand.
    fn fit_this_pc(&mut self, ctx: &egui::Context, width: f32) {
        if self.drives.is_empty() {
            return;
        }
        let (shown, drives) = (ui::file_list::ALL_SHOWN, &self.drives);
        let room = ui::file_list::room(ctx, width, &shown);
        let content = || std::array::from_fn(|column| drives_view::fit_width(ctx, drives, column));
        if let Some(widths) = self.drive_fit.fit(drives_view::signature(drives), room, &shown, &drives_view::ROLES, content) {
            self.drive_columns = widths;
        }
    }

    /// Fits the Recycle Bin's columns to `width` while none was dragged by hand.
    fn fit_recycle_bin(&mut self, ctx: &egui::Context, width: f32) {
        if self.recycled.is_empty() {
            return;
        }
        let (shown, rows, kept) = (recycle_view::SHOWN, &self.recycled, self.recycle_columns);
        let room = ui::file_list::room(ctx, width, &shown);
        // The list's six columns: the view's own four, the others unused.
        let content = || std::array::from_fn(|column| if column < recycle_view::COLUMNS.len() { recycle_view::fit_width(ctx, rows, column) } else { kept[column] });
        if let Some(widths) = self.recycle_fit.fit(recycle_view::signature(rows), room, &shown, &recycle_view::ROLES, content) {
            self.recycle_columns = widths;
        }
    }

    /// Disks for the side panel, read again when a drive comes or goes (on
    /// Windows) and every few seconds for the free space.
    fn refresh_disks(&mut self, ctx: &egui::Context) {
        self.refresh_disks_with(ctx, places::read_disks);
    }

    /// `refresh_disks` with `read` as the read. The read runs on a thread of
    /// its own, one at a time: a share that is down answers late, and until
    /// it does the rows of the last read stay.
    fn refresh_disks_with(&mut self, ctx: &egui::Context, read: impl FnOnce() -> Vec<Disk> + Send + 'static) {
        if let Some(disks) = self.disk_reader.poll() {
            self.apply_disks(disks);
        }
        // The clock is not asked while a read is out, so a drive change it would notice waits for it.
        if self.disk_reader.is_running() || !self.disk_clock.due(self.disks.0, Instant::now(), places::drive_mask) {
            return;
        }
        let ctx = ctx.clone();
        self.disk_reader.start(move || ctx.request_repaint(), read);
    }

    /// Takes in the disks a read found, in place of the ones shown.
    fn apply_disks(&mut self, disks: Vec<Disk>) {
        self.disk_infos = disks.iter().map(|disk| (disk.mount.path.clone(), disk.info.clone())).collect();
        self.disks = (Some(Instant::now()), disks.into_iter().map(|disk| (disk.mount, disk.usage)).collect());
        self.rebuild_drives();
    }

    /// The drives whose bins the Recycle Bin reads: a share's own bin is not
    /// worth waiting for, and a share that is down would hold the read.
    fn recycle_roots(&self) -> Vec<PathBuf> {
        let local = |path: &PathBuf| self.disk_infos.get(path).is_none_or(|info| info.kind != DriveKind::Network);
        self.disks.1.iter().map(|(mount, _)| mount.path.clone()).filter(local).collect()
    }

    /// Whether the tab shows This PC, whose location is no folder.
    fn on_this_pc(&self) -> bool {
        places::is_this_pc(&self.tab.view.current)
    }

    /// The This PC rows again, from the disks last read, sorted as the headers say.
    fn rebuild_drives(&mut self) {
        let infos = &self.disk_infos;
        self.drives = drives_view::rows(&self.disks.1, |path| infos.get(path).cloned().unwrap_or_default());
        drives_view::sort(&mut self.drives, self.drive_sort);
    }

    /// Whether the tab shows the Recycle Bin, whose location is no folder either.
    fn on_recycle_bin(&self) -> bool {
        places::is_recycle_bin(&self.tab.view.current)
    }

    /// The toolbar's Empty Trash button: `Some(enabled)` while the trash is on screen.
    fn empty_trash_button(&self) -> Option<bool> {
        if self.on_recycle_bin() {
            return Some(!self.recycled.is_empty());
        }
        self.on_trash().then_some(!self.tab.view.entries.is_empty())
    }

    /// Whether the tab shows the trash place itself (not a folder inside it).
    fn on_trash(&self) -> bool {
        self.trash.as_deref() == Some(self.tab.view.current.as_path())
    }

    /// Empty Trash: asks before the trash on screen is emptied, unless nothing is in it.
    fn ask_empty_trash(&mut self) {
        let bin = if self.on_recycle_bin() {
            TrashBin::Recycled(self.recycled.clone())
        } else if self.on_trash() {
            TrashBin::Trash(self.tab.view.current.clone())
        } else {
            return;
        };
        let count = match &bin {
            TrashBin::Recycled(items) => items.len(),
            TrashBin::Trash(files) => fs::ops::trash_count(files),
        };
        if count > 0 {
            self.dialog = Some(Dialog::EmptyTrash { count, bin });
        }
    }

    /// Whether the tab shows a marker (This PC, the Recycle Bin), where no folder action applies.
    fn on_marker(&self) -> bool {
        places::is_marker(&self.tab.view.current)
    }

    /// Each frame: reads the bins when the view is shown (again) or was told to
    /// refresh, on a thread of its own, and takes in what a read found.
    fn poll_recycle(&mut self, ctx: &egui::Context) {
        let shown = self.on_recycle_bin();
        // Shown again: anything may have been recycled or restored meanwhile.
        if shown && !self.recycle_shown {
            self.recycle_stale = true;
        }
        self.recycle_shown = shown;
        if let Some(mut rows) = self.recycle_reader.poll() {
            recycle_view::sort(&mut rows, self.recycle_sort);
            self.recycled = rows;
            self.tab.recycle.keep(&self.recycled);
        }
        if shown && self.recycle_stale && !self.recycle_reader.is_running() {
            // The drives as they are now, though the side panel may be closed.
            self.refresh_disks(ctx);
            // No drive is known before the first read lands, which wakes the window to come back here.
            if self.disks.0.is_none() {
                return;
            }
            self.recycle_stale = false;
            let roots = self.recycle_roots();
            let ctx = ctx.clone();
            self.recycle_reader.start(move || ctx.request_repaint(), move || recycle_bin::read_all(&roots, recycle_bin::current_sid().as_deref()));
        }
    }

    /// The Recycle Bin view's click, right click or header click.
    fn handle_recycle(&mut self, ctx: &egui::Context, event: RecycleEvent) {
        // Where the right click was; mid-window if the pointer is gone.
        let pointer = |ctx: &egui::Context| ctx.input(|i| i.pointer.interact_pos()).unwrap_or_else(|| ctx.content_rect().center());
        match event {
            RecycleEvent::Select(row) => self.tab.recycle.select(&self.recycled, row),
            RecycleEvent::Toggle(row) => self.tab.recycle.toggle(&self.recycled, row),
            RecycleEvent::Extend(row) => self.tab.recycle.extend(&self.recycled, row),
            RecycleEvent::Menu(row) => {
                // A row among the picks keeps them; any other becomes the pick.
                if self.recycled.get(row).is_some_and(|item| !self.tab.recycle.is_picked(item)) {
                    self.tab.recycle.select(&self.recycled, row);
                }
                self.open_recycle_menu(pointer(ctx));
            }
            RecycleEvent::Sort(column) => {
                self.recycle_sort = Some(RecycleSort::clicked(self.recycle_sort, column));
                recycle_view::sort(&mut self.recycled, self.recycle_sort);
            }
            RecycleEvent::HeaderMenu(column) => {
                // The same two fits as This PC: its columns are fixed too.
                self.context_menu = Some(ContextMenu::new(crate::menu::drives_column_menu(column), pointer(ctx)));
                self.context_on_entry = false;
            }
            RecycleEvent::Resized(widths) => {
                self.recycle_columns = widths;
                self.recycle_fit.by_hand();
            }
            RecycleEvent::Fit(column) => self.run_command(ctx, Command::FitColumn(column)),
        }
    }

    /// The menu for the picked entries, if any are picked.
    fn open_recycle_menu(&mut self, pos: egui::Pos2) {
        if self.tab.recycle.count() > 0 {
            self.context_menu = Some(ContextMenu::new(crate::menu::recycle_menu(), pos));
            self.context_on_entry = false;
        }
    }

    /// An arrow, Home or End in the Recycle Bin view: moves the cursor, and the view follows it.
    fn move_recycle(&mut self, to: impl FnOnce(&mut Picks, &[Recycled])) {
        to(&mut self.tab.recycle, &self.recycled);
        self.recycle_scroll = self.tab.recycle.cursor_row(&self.recycled);
    }

    /// The picked entries, copied out of the view.
    fn picked_recycled(&self) -> Vec<Recycled> {
        self.tab.recycle.of(&self.recycled).into_iter().cloned().collect()
    }

    /// The picked entries' total size, for the status bar; a folder with no size in its record is uncounted.
    fn picked_recycled_size(&self) -> PickedSize {
        let mut size = PickedSize::default();
        for item in self.tab.recycle.of(&self.recycled) {
            if item.is_dir && item.size == 0 {
                size.uncounted += 1;
            } else {
                size.bytes += item.size;
            }
        }
        size
    }

    /// Restore: the picked entries go back where they were.
    fn restore_picked(&mut self) {
        let items = self.picked_recycled();
        if items.is_empty() {
            return;
        }
        let done = recycle_bin::restore_all(&items.iter().collect::<Vec<_>>());
        self.tab.view.error = done.error;
        if done.count > 0 {
            self.notice = Some(recycle_bin::restored_notice(done.count));
            // Folders may have come back.
            self.path_popup.mark_stale();
        }
        self.forget_recycled(&items);
    }

    /// Delete in the Recycle Bin view: asks, then deletes the picked entries for good.
    fn ask_purge(&mut self) {
        let items = self.picked_recycled();
        if !items.is_empty() {
            self.dialog = Some(Dialog::Purge { subject: ui::confirm::Subject::recycled(&items), items });
        }
    }

    /// The answer was yes: `items` are deleted for good.
    fn purge_recycled(&mut self, items: &[Recycled]) {
        let done = recycle_bin::purge_all(&items.iter().collect::<Vec<_>>());
        self.tab.view.error = done.error;
        self.forget_recycled(items);
    }

    /// `items` were restored or deleted: those no longer in the bin leave the
    /// view at once, and the bins are read again to be sure.
    fn forget_recycled(&mut self, items: &[Recycled]) {
        self.recycled.retain(|row| !items.iter().any(|item| item.data == row.data) || std::fs::symlink_metadata(&row.data).is_ok());
        self.tab.recycle.keep(&self.recycled);
        self.recycle_stale = true;
    }

    /// The drive picked in the This PC view, if it is still listed.
    fn picked_drive(&self) -> Option<PathBuf> {
        self.tab.drive.clone().filter(|path| self.drives.iter().any(|drive| drive.path == *path))
    }

    /// An arrow, Home or End in the This PC view: `to` is given the picked
    /// row (if any) and the last one, and returns the row to pick.
    fn move_drive(&mut self, to: impl FnOnce(Option<usize>, usize) -> usize) {
        let Some(last) = self.drives.len().checked_sub(1) else { return };
        let at = self.picked_drive().and_then(|path| self.drives.iter().position(|drive| drive.path == path));
        self.tab.drive = Some(self.drives[to(at, last).min(last)].path.clone());
    }

    /// A click, drag or key the folder's list reported this frame.
    fn handle_list(&mut self, ctx: &egui::Context, event: Option<ListEvent>) {
        if !matches!(event, Some(ListEvent::Band { .. } | ListEvent::Cells { .. })) {
            self.tab.view.end_band();
        }
        match event {
            Some(ListEvent::Select(i)) => self.tab.view.select_row(i),
            Some(ListEvent::Toggle(i)) => self.tab.view.toggle_pick(i),
            Some(ListEvent::Menu(i)) => {
                if let Some(pos) = ctx.input(|i| i.pointer.interact_pos()) {
                    self.open_entry_menu(i, pos);
                }
            }
            Some(ListEvent::Unfold(i)) => {
                self.tab.view.toggle_open(i);
                self.read_kids(ctx);
            }
            Some(ListEvent::Extend(i)) => self.tab.view.extend_to(i),
            Some(ListEvent::Band { start, end, add }) => self.tab.view.select_band(start, end, add),
            Some(ListEvent::Cells { cells, cursor, add }) => self.tab.view.select_cells(&cells, cursor, add),
            // egui counts any click soon after another as a double click: the
            // second click of one on a grey folder lands on a row of the folder
            // it opened, which must not open.
            Some(ListEvent::Activate(_)) if self.ends_open_folder_click(ctx) => {}
            Some(ListEvent::Activate(i)) => {
                self.tab.view.select_row(i);
                self.activate_selected(ctx);
            }
            Some(ListEvent::OpenFolder(i)) => {
                self.folder_opened_at = Some(ctx.input(|i| i.time));
                self.open_folder_of(ctx, i);
            }
            Some(ListEvent::Sort(column)) => self.tab.view.sort_by(column),
            Some(ListEvent::Resized(widths)) => self.columns = widths,
            Some(ListEvent::Fit(column)) => self.run_command(ctx, Command::FitColumn(column)),
            Some(ListEvent::CloseColumn(column)) => self.run_command(ctx, Command::ToggleColumn(column)),
            Some(ListEvent::HeaderMenu(column)) => {
                if let Some(pos) = ctx.input(|i| i.pointer.interact_pos()) {
                    self.context_menu = Some(ContextMenu::new(crate::menu::column_menu(column, &self.shown_columns, &self.column_order), pos));
                    self.context_on_entry = false;
                }
            }
            Some(ListEvent::RenameEnded(submit)) => {
                if let Some(edit) = self.rename.take()
                    && submit
                {
                    self.finish_rename(ctx, edit, false);
                }
            }
            // Below the rows: a click ends a multiple selection, a right click
            // opens the folder's menu.
            Some(ListEvent::Empty { menu: false }) => self.tab.view.unselect(),
            Some(ListEvent::Empty { menu: true }) => {
                if let Some(pos) = ctx.input(|i| i.pointer.interact_pos()) {
                    self.open_background_menu(pos);
                }
            }
            None => {}
        }
    }

    /// The This PC view's click, double click or right click on a drive or a header.
    fn handle_drives(&mut self, ctx: &egui::Context, event: DrivesEvent) {
        let (DrivesEvent::Select(i) | DrivesEvent::Open(i) | DrivesEvent::Menu(i)) = event else {
            match event {
                DrivesEvent::Sort(column) => {
                    self.drive_sort = Some(DriveSort::clicked(self.drive_sort, column));
                    drives_view::sort(&mut self.drives, self.drive_sort);
                }
                DrivesEvent::HeaderMenu(column) => {
                    // Where the right click was; mid-window if the pointer is gone.
                    let pos = ctx.input(|i| i.pointer.interact_pos()).unwrap_or_else(|| ctx.content_rect().center());
                    self.context_menu = Some(ContextMenu::new(crate::menu::drives_column_menu(column), pos));
                    self.context_on_entry = false;
                }
                DrivesEvent::Resized(widths) => {
                    self.drive_columns = widths;
                    self.drive_fit.by_hand();
                }
                DrivesEvent::Fit(column) => self.run_command(ctx, Command::FitColumn(column)),
                DrivesEvent::Select(_) | DrivesEvent::Open(_) | DrivesEvent::Menu(_) => {}
            }
            return;
        };
        let Some(path) = self.drives.get(i).map(|drive| drive.path.clone()) else { return };
        self.tab.drive = Some(path.clone());
        match event {
            DrivesEvent::Open(_) => self.navigate(ctx, path, None),
            DrivesEvent::Menu(_) => self.handle_sidebar(ctx, SidebarEvent::Menu(path)),
            _ => {}
        }
    }

    /// The side panel, sliding in and out over a short animation when it is
    /// shown or hidden (Ctrl+B, the panel button).
    fn show_sidebar(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        if self.sidebar_open {
            self.refresh_disks(ctx);
            ctx.request_repaint_after(DISKS_WATCH);
        }
        // Only Ctrl+B and the panel button show or hide it: dragging its edge
        // only resizes it, so egui's drag-to-close and double-click flips land
        // on a copy, and no grab handle is left when it is hidden.
        let mut open = self.sidebar_open;
        egui::Panel::left("sidebar")
            .frame(ui::backdrop::panel_frame(ctx, egui::Frame::side_top_panel(ui.style())))
            .resizable(true)
            .drag_to_open(false)
            .default_size(200.0)
            .size_range(140.0..=360.0)
            .show_collapsible(ui, &mut open, |ui| {
                let sidebar = Sidebar {
                    current: &self.tab.view.current,
                    bookmarks: self.bookmarks.paths(),
                    places: &self.places,
                    disks: &self.disks.1,
                    recents: self.recents.paths(),
                    icons: &self.file_icons,
                };
                if let Some(event) = ui::sidebar::show(ui, &sidebar) {
                    self.handle_sidebar(ctx, event);
                }
            });
    }

    fn handle_sidebar(&mut self, ctx: &egui::Context, event: SidebarEvent) {
        match event {
            SidebarEvent::Open(path) => self.navigate(ctx, path, None),
            SidebarEvent::Menu(path) => {
                // Where the right click was; mid-window if the pointer is gone.
                let pos = ctx.input(|i| i.pointer.latest_pos()).unwrap_or_else(|| ctx.content_rect().center());
                self.open_place_menu(path, pos);
            }
        }
    }

    /// Right click on a side panel item: the menu for that path, not for the
    /// list's selection.
    fn open_place_menu(&mut self, path: PathBuf, pos: egui::Pos2) {
        if places::is_marker(&path) {
            return;
        }
        let bookmarked = self.bookmarks.contains(&path);
        #[cfg(not(windows))]
        {
            self.context_menu = Some(ContextMenu::new(menu::place_menu(&path, bookmarked), pos));
        }
        // The shell's items for it, as for a list row (see `open_entry_menu`).
        // A drive's top has no parent: the drive is bound to itself.
        #[cfg(windows)]
        {
            let folder = path.parent().map_or_else(|| path.clone(), Path::to_path_buf);
            let repaint = self.repaint.clone();
            self.shell_menu = Some(crate::shell_menu::native::Loader::entries(vec![path.clone()], folder, self.hwnd, move || {
                repaint.request_repaint()
            }));
            self.menu_basis = Some(MenuBasis::Place { path, bookmarked });
            self.context_menu = None;
            self.menu_pending = Some(pos);
        }
        self.context_on_entry = false;
    }

    fn navigate(&mut self, ctx: &egui::Context, path: PathBuf, select: Option<String>) {
        self.navigate_as(ctx, NavKind::New, path, select);
    }

    fn navigate_as(
        &mut self,
        ctx: &egui::Context,
        kind: NavKind,
        path: PathBuf,
        select: Option<String>,
    ) {
        // Its result would only be dropped: totals belong to the folder on screen.
        if path != self.tab.view.current {
            self.cancel_count();
        }
        self.tab.pending_nav = kind;
        self.tab.select_after_load = select;
        self.tab.select_path_after_load = None;
        let ctx = ctx.clone();
        // Wake the UI as soon as the worker finishes, without polling in a loop.
        self.tab.lister.request(path, move || ctx.request_repaint());
    }

    fn activate_selected(&mut self, ctx: &egui::Context) {
        let Some(entry) = self.tab.view.selected_entry() else { return };
        self.activate(ctx, entry.path.clone(), entry.is_dir);
    }

    /// Flattened, opens the folder row `row` is in, with that row selected.
    /// Whether a double click now is the grey folder's click followed by a
    /// second one, by egui's own double click delay.
    fn ends_open_folder_click(&mut self, ctx: &egui::Context) -> bool {
        let Some(at) = self.folder_opened_at.take() else { return false };
        let delay = ctx.options(|o| o.input_options.max_double_click_delay);
        ctx.input(|i| i.time) - at < delay
    }

    fn open_folder_of(&mut self, ctx: &egui::Context, row: usize) {
        let Some(&index) = self.tab.view.rows.get(row) else { return };
        let entry = self.tab.view.entry(index);
        if let Some(folder) = entry.path.parent() {
            let (folder, name) = (folder.to_path_buf(), entry.name.clone());
            self.navigate(ctx, folder, Some(name));
        }
    }

    fn activate(&mut self, ctx: &egui::Context, path: PathBuf, is_dir: bool) {
        if is_dir {
            self.navigate(ctx, path, None);
        } else {
            self.open_file(&path);
        }
    }

    /// Right click on row `row`: the menu for the selection, which becomes
    /// that row unless the row is already part of it.
    fn open_entry_menu(&mut self, row: usize, pos: egui::Pos2) {
        #[cfg(windows)]
        let can_paste = self.can_paste();
        let view = &mut self.tab.view;
        // A row only outlined is not selected: the click selects it.
        let in_selection = view.is_highlighted(row);
        if !in_selection {
            view.select_row(row);
        }
        let selection = view.selection();
        self.menu_entries = selection.iter().map(|&e| e.clone()).collect();
        let bookmarked = matches!(selection.as_slice(), [one] if one.is_dir && self.bookmarks.contains(&one.path));
        #[cfg(not(windows))]
        let items = {
            let apps = match selection.as_slice() {
                [one] => crate::apps::apps_for(&crate::apps::Dirs::from_env(), &one.name, one.is_dir),
                _ => Vec::new(),
            };
            menu::entry_menu(&selection, bookmarked, &apps)
        };
        // The devices known so far; `poll_tailscale` brings the open menu up to date.
        #[cfg(target_os = "linux")]
        let items = {
            if !selection.iter().any(|e| e.is_dir) {
                self.tailscale.ask();
            }
            [items, menu::send_items(&selection, self.tailscale.devices())].concat()
        };
        // The shell's items, as File Explorer shows them, come from a thread
        // of their own; the menu shows whole when they are ready (see
        // `poll_shell_menu`), and the window keeps drawing meanwhile.
        #[cfg(windows)]
        {
            let paths: Vec<PathBuf> = selection.iter().map(|e| e.path.clone()).collect();
            // The shell binds every item to one folder: entries spread over
            // several (unfolded children) get Lumen's own menu.
            let Some(folder) = shared_parent(&paths).map(Path::to_path_buf) else {
                let items = crate::shell_menu::entry_menu(Vec::new(), &selection, bookmarked, can_paste);
                self.context_menu = Some(ContextMenu::new(items, pos));
                self.context_on_entry = true;
                return;
            };
            let repaint = self.repaint.clone();
            self.shell_menu = Some(crate::shell_menu::native::Loader::entries(paths, folder, self.hwnd, move || {
                repaint.request_repaint()
            }));
            self.menu_basis = Some(MenuBasis::Entries {
                selection: selection.iter().map(|&e| e.clone()).collect(),
                bookmarked,
                can_paste,
            });
            self.context_menu = None;
            self.menu_pending = Some(pos);
        }
        #[cfg(not(windows))]
        {
            self.context_menu = Some(ContextMenu::new(items, pos));
        }
        self.context_on_entry = true;
    }

    /// Right click on the list's empty space: the menu for the folder itself.
    fn open_background_menu(&mut self, pos: egui::Pos2) {
        if self.on_marker() {
            return;
        }
        #[cfg(not(windows))]
        let items = {
            let templates = self.templates.as_deref().map(places::templates).unwrap_or_default();
            menu::background_menu(self.can_paste(), self.tab.view.sort, &templates)
        };
        #[cfg(windows)]
        {
            let repaint = self.repaint.clone();
            self.shell_menu = Some(crate::shell_menu::native::Loader::folder(self.tab.view.current.clone(), self.hwnd, move || {
                repaint.request_repaint()
            }));
            self.menu_basis = Some(MenuBasis::Background { can_paste: self.can_paste(), sort: self.tab.view.sort });
            self.context_menu = None;
            self.menu_pending = Some(pos);
        }
        #[cfg(not(windows))]
        {
            self.context_menu = Some(ContextMenu::new(items, pos));
        }
        self.context_on_entry = false;
    }

    /// While the menu waits for the shell: Escape or a left click cancels it
    /// (read first, so the list never sees that Escape and an answer arriving
    /// in the same frame does not show it); else it shows once ready.
    #[cfg(windows)]
    fn read_pending_menu(&mut self, ctx: &egui::Context) {
        if self.menu_pending.is_some() {
            let cancel = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape) || i.pointer.primary_pressed());
            if cancel {
                self.menu_pending = None;
                self.shell_menu = None;
                self.menu_basis = None;
                return;
            }
        }
        self.poll_shell_menu();
        if self.menu_pending.is_some() {
            ctx.set_cursor_icon(egui::CursorIcon::Progress);
        }
    }

    /// How the shell item running ended, once it did.
    #[cfg(windows)]
    fn poll_shell_run(&mut self) {
        if let Some(run) = &self.shell_run {
            match run.try_recv() {
                Ok(result) => {
                    self.shell_run = None;
                    if let Err(err) = result {
                        self.tab.view.error = Some(err);
                        self.hold_restart();
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.shell_run = None,
            }
        }
    }

    /// The shell's items arrived: the menu shows, whole. When the shell
    /// failed, it shows with Lumen's own items.
    #[cfg(windows)]
    fn poll_shell_menu(&mut self) {
        self.poll_shell_run();
        // Another menu opened meanwhile (a header's): this one is not shown over it.
        if self.menu_pending.is_some() && self.context_menu.is_some() {
            self.menu_pending = None;
            self.shell_menu = None;
            self.menu_basis = None;
        }
        let (Some(loader), Some(pos), Some(basis)) = (&self.shell_menu, self.menu_pending, &self.menu_basis) else {
            return;
        };
        let items = match loader.items() {
            None => return,
            Some(Ok(shell)) => basis.items(shell),
            Some(Err(_)) => {
                let items = basis.items(Vec::new());
                self.shell_menu = None;
                items
            }
        };
        self.menu_pending = None;
        self.context_menu = Some(ContextMenu::new(items, pos));
    }

    /// Tailscale listed its devices: the open menu offers them. A send ended:
    /// says so, or shows Tailscale's error.
    #[cfg(target_os = "linux")]
    fn poll_tailscale(&mut self) {
        if self.tailscale.poll_devices()
            && self.context_on_entry
            && let Some(menu) = &mut self.context_menu
        {
            let entries: Vec<&Entry> = self.menu_entries.iter().collect();
            menu.set_send_items(menu::send_items(&entries, self.tailscale.devices()));
        }
        while let Some((device, result)) = self.tailscale.poll_sent() {
            match result {
                Ok(()) => {
                    let sent = tr!("Sent to {0}", device.name);
                    // It covers the notice.
                    if let Some(screen) = &mut self.setup {
                        screen.tell(sent.clone());
                    }
                    self.notice = Some(sent);
                    self.sent_at = Some(Instant::now());
                }
                Err(err) => {
                    self.tab.view.error = Some(tr!("Cannot send to {0}: {1}", device.name, err));
                    self.hold_restart();
                }
            }
        }
    }

    /// Copy Path (Ctrl+Shift+C): the selected entries' paths as text; with
    /// nothing selected, nothing.
    fn copy_paths(&mut self, ctx: &egui::Context) {
        let selection = self.tab.view.selection();
        if selection.is_empty() {
            return;
        }
        let paths: Vec<&Path> = selection.iter().map(|e| e.path.as_path()).collect();
        ctx.copy_text(paths_text(&paths));
        self.notice = Some(if paths.len() == 1 { tr!("Path copied").into() } else { tr!("{0} paths copied", paths.len()) });
    }

    /// Runs what was picked in the open menu, on the entries it was opened on.
    /// A folder read again meanwhile may have moved the selection to another
    /// one: it goes back to those still there; with none left, nothing runs.
    fn run_menu_command(&mut self, ctx: &egui::Context, command: Command) {
        // These two carry their own paths; every other one reads the selection.
        let reads_selection = self.context_on_entry && !matches!(command, Command::SendTo(_) | Command::Shell(_));
        if reads_selection {
            let Some(first) = self.menu_entries.first() else { return };
            let gone = tr!("No longer exists: {0}", first.path.display());
            let paths: Vec<PathBuf> = self.menu_entries.iter().map(|e| e.path.clone()).collect();
            if !self.tab.view.select_paths(&paths) {
                self.tab.view.error = Some(gone);
                return;
            }
        }
        self.run_command(ctx, command);
    }

    fn run_command(&mut self, ctx: &egui::Context, command: Command) {
        let single = self.tab.view.single().map(|e| (e.path.clone(), e.is_dir));
        match command {
            Command::Open => {
                if let Some((path, is_dir)) = single {
                    self.activate(ctx, path, is_dir);
                }
            }
            Command::OpenWith(app) => {
                #[cfg(not(windows))]
                if let Some((path, _)) = single
                    && let Err(err) = crate::apps::open_with(&app, &path)
                {
                    self.tab.view.error = Some(err);
                }
                #[cfg(windows)]
                let _ = app;
            }
            Command::OpenInNewTab => {
                if let Some((path, true)) = single {
                    self.new_tab(ctx);
                    self.navigate(ctx, path, None);
                }
            }
            Command::Cut => self.set_clipboard(Mode::Move),
            Command::Copy => self.set_clipboard(Mode::Copy),
            Command::CopyPath => self.copy_paths(ctx),
            Command::Paste => self.paste(ctx),
            Command::PasteInto => {
                if let Some((folder, true)) = single {
                    self.paste_into(ctx, folder);
                }
            }
            Command::Rename => self.start_rename(),
            Command::Restore => self.restore_picked(),
            // In the Recycle Bin both mean the same: delete the picked entries for good.
            Command::Trash | Command::DeleteForever if self.on_recycle_bin() => self.ask_purge(),
            Command::Trash => self.ask_trash(),
            Command::DeleteForever => self.ask_delete_forever(),
            Command::ToggleBookmark => {
                if let Some((path, true)) = single {
                    self.toggle_bookmark(path);
                }
            }
            Command::Count => self.count_selected(ctx),
            Command::NewFolder => self.new_folder(ctx),
            Command::NewFile(template) => self.new_file(ctx, template.as_deref()),
            Command::OpenTerminal => {
                // The folder clicked, else the one on screen.
                let folder = match single {
                    Some((path, true)) if self.context_on_entry => path,
                    _ => self.tab.view.current.clone(),
                };
                if places::is_marker(&folder) {
                    return;
                }
                #[cfg(not(windows))]
                if let Err(err) = crate::apps::open_terminal(&folder) {
                    self.tab.view.error = Some(err);
                }
                #[cfg(windows)]
                let _ = folder;
            }
            Command::Properties => self.show_properties(),
            Command::SendTo(device) => {
                #[cfg(target_os = "linux")]
                {
                    // How the last send went is old news.
                    self.notice = None;
                    self.tab.view.error = None;
                    self.tailscale.send(self.menu_entries.iter().map(|e| e.path.clone()).collect(), device);
                }
                #[cfg(not(target_os = "linux"))]
                let _ = device;
            }
            Command::Shell(offset) => {
                #[cfg(windows)]
                if let Some(shell) = self.shell_menu.take() {
                    self.shell_run = Some(shell.invoke(offset, self.hwnd));
                }
                #[cfg(not(windows))]
                let _ = offset;
            }
            Command::Sort(column) => self.tab.view.sort_by(column),
            // This PC lists no folder: the drives are read again instead.
            Command::Refresh if self.on_this_pc() => self.disks.0 = None,
            // The Recycle Bin lists no folder either: its bins are read again.
            Command::Refresh if self.on_recycle_bin() => self.recycle_stale = true,
            Command::Refresh => {
                let keep = self.tab.view.selected_entry().map(|e| e.path.clone());
                self.reload(ctx, keep);
            }
            // This PC has columns of its own, fitted by the list's rule.
            Command::FitColumn(column) if self.on_this_pc() => {
                self.drive_columns[column] = drives_view::fit_width(ctx, &self.drives, column);
                self.drive_fit.by_hand();
            }
            Command::FitAllColumns if self.on_this_pc() => {
                let content = std::array::from_fn(|column| drives_view::fit_width(ctx, &self.drives, column));
                let shown = ui::file_list::ALL_SHOWN;
                self.drive_columns = match ui::file_list::visible_width(ctx, &shown) {
                    Some(room) => ui::file_list::fit_all(&content, &shown, &drives_view::ROLES, room),
                    None => content,
                };
                self.drive_fit.auto();
            }
            // So has the Recycle Bin: four columns, the list's first four for the rule.
            Command::FitColumn(column) if self.on_recycle_bin() => {
                self.recycle_columns[column] = recycle_view::fit_width(ctx, &self.recycled, column);
                self.recycle_fit.by_hand();
            }
            Command::FitAllColumns if self.on_recycle_bin() => {
                let content = std::array::from_fn(|column| match column < recycle_view::COLUMNS.len() {
                    true => recycle_view::fit_width(ctx, &self.recycled, column),
                    false => self.recycle_columns[column],
                });
                let shown = recycle_view::SHOWN;
                self.recycle_columns = match ui::file_list::visible_width(ctx, &shown) {
                    Some(room) => ui::file_list::fit_all(&content, &shown, &recycle_view::ROLES, room),
                    None => content,
                };
                self.recycle_fit.auto();
            }
            Command::FitColumn(column) => {
                self.columns[column] = ui::file_list::fit_width(ctx, &self.tab.view, column, &self.shown_columns);
            }
            Command::FitAllColumns => {
                let mut content = self.columns;
                for (column, width) in content.iter_mut().enumerate() {
                    *width = ui::file_list::fit_width(ctx, &self.tab.view, column, &self.shown_columns);
                }
                // Inside the list's width when it is known: no sideways scroll.
                self.columns = match ui::file_list::visible_width(ctx, &self.shown_columns) {
                    Some(room) => ui::file_list::fit_all(&content, &self.shown_columns, &ui::file_list::LIST_ROLES, room),
                    None => content,
                };
            }
            Command::RestoreColumns => {
                self.columns = ui::file_list::DEFAULT_WIDTHS;
                self.shown_columns = ui::file_list::ALL_SHOWN;
                self.column_order = ui::file_list::DEFAULT_ORDER;
            }
            // Name is always shown.
            Command::ShiftColumnLeft(column) => {
                self.column_order = ui::file_list::shift(&self.column_order, &self.shown_columns, column, true);
            }
            Command::ShiftColumnRight(column) => {
                self.column_order = ui::file_list::shift(&self.column_order, &self.shown_columns, column, false);
            }
            Command::ToggleColumn(column) => self.shown_columns[column] = column == 0 || !self.shown_columns[column],
            Command::OpenPlace(path) => self.navigate(ctx, path, None),
            Command::OpenPlaceInNewTab(path) => {
                self.new_tab(ctx);
                self.navigate(ctx, path, None);
            }
            Command::CopyPlacePath(path) => {
                ctx.copy_text(paths_text(&[path.as_path()]));
                self.notice = Some(tr!("Path copied").into());
            }
            Command::ToggleBookmarkOf(path) => self.toggle_bookmark(path),
        }
    }

    /// Opens a file with its default app (Enter in the list or the path box).
    fn open_file(&mut self, path: &Path) {
        if let Err(err) = fs::ops::open_with_default_app(path) {
            self.tab.view.error = Some(err);
        }
    }

    fn go_parent(&mut self, ctx: &egui::Context) {
        let current = self.tab.view.current.clone();
        if let Some(parent) = current.parent().filter(|_| !self.on_marker()) {
            let select = came_from(&current, parent);
            self.navigate(ctx, parent.to_path_buf(), select);
        }
    }

    fn go_history(&mut self, ctx: &egui::Context, kind: NavKind) {
        let target = match kind {
            NavKind::Back => self.tab.history.back_target(),
            NavKind::Forward => self.tab.history.forward_target(),
            NavKind::New | NavKind::Refresh => None,
        };
        if let Some(target) = target.cloned() {
            let select = came_from(&self.tab.view.current, &target);
            self.navigate_as(ctx, kind, target, select);
        }
    }

    /// Lists the current folder again after an operation changed it; `select`
    /// is the entry to land on, one of the folder's or inside an unfolded one.
    fn reload(&mut self, ctx: &egui::Context, select: Option<PathBuf>) {
        self.navigate(ctx, self.tab.view.current.clone(), None);
        self.tab.select_path_after_load = select;
    }

    /// Lists the open folder again after an operation of Lumen's own changed
    /// the folders `touched` are in (and the folder itself); `select` is the
    /// entry to land on. A flattened view only reads those folders again, and
    /// the one `select` is in, at once; the watcher's news join them later.
    fn reload_changed(&mut self, ctx: &egui::Context, select: Option<PathBuf>, left: &[PathBuf], made: &[PathBuf]) {
        if !self.tab.view.is_flat() || self.tab.flat_refused {
            return self.reload(ctx, select);
        }
        let folders = left.iter().chain(made).chain(&select).filter_map(|path| path.parent()).chain([self.tab.view.current.as_path()]);
        let news = News::Folders { folders: folders.map(Path::to_path_buf).collect(), touched: made.iter().cloned().collect() };
        self.tab.reread_select = select;
        self.tab.own_ops += 1;
        self.refresh.note_now(Instant::now(), news);
        ctx.request_repaint();
    }

    fn ask_trash(&mut self) {
        if let Some((paths, select, subject)) = self.removable_selection() {
            self.dialog = Some(Dialog::Trash { paths, select, subject });
        }
    }

    /// Shift+Delete: the same question, for deleting without the trash.
    fn ask_delete_forever(&mut self) {
        if let Some((paths, select, subject)) = self.removable_selection() {
            self.dialog = Some(Dialog::Delete { paths, select, subject });
        }
    }

    /// The selection to remove, the row to land on after it and what the
    /// question shows about it, unless it is empty or something in it is
    /// already in the trash.
    fn removable_selection(&mut self) -> Option<(Vec<PathBuf>, Option<PathBuf>, ui::confirm::Subject)> {
        let selection = self.tab.view.selection();
        let paths: Vec<PathBuf> = selection.iter().map(|e| e.path.clone()).collect();
        let subject = ui::confirm::Subject::of(&selection);
        if paths.is_empty() {
            return None;
        }
        // Trashing it again would lose the record that lets it be restored.
        if let Some(trash) = self.trash.as_deref()
            && paths.iter().any(|path| places::in_trash(path, trash))
        {
            self.tab.view.error = Some(tr!("This is already in the trash").into());
            return None;
        }
        Some((paths, self.tab.view.path_after_removal(), subject))
    }

    /// Trashes or deletes `paths` in order, stopping at the first failure; the
    /// list then lands on the entry that failed.
    fn remove_all(
        &mut self,
        ctx: &egui::Context,
        paths: Vec<PathBuf>,
        select: Option<PathBuf>,
        remove: fn(&Path) -> Result<(), String>,
    ) {
        let touched = paths.clone();
        for path in paths {
            if let Err(err) = remove(&path) {
                self.hold_restart();
                self.tab.error_after_load = Some(err);
                self.reload_changed(ctx, Some(path), &touched, &[]);
                return;
            }
            self.path_popup.mark_stale();
        }
        self.reload_changed(ctx, select, &touched, &[]);
    }

    fn start_rename(&mut self) {
        let Some(entry) = self.tab.view.single() else { return };
        self.rename = Some(RenameEdit::new(entry.path.clone(), &entry.name, entry.is_dir));
    }

    /// New ▸ Empty File or a template: created here, then renamed in place.
    fn new_file(&mut self, ctx: &egui::Context, template: Option<&Path>) {
        if self.on_marker() {
            return;
        }
        match fs::ops::create_file(&self.tab.view.current, template) {
            Ok(path) => {
                self.path_popup.mark_stale();
                self.tab.rename_after_load = Some(path.clone());
                self.reload_changed(ctx, Some(path.clone()), &[], &[path]);
            }
            Err(err) => {
                self.hold_restart();
                self.tab.view.error = Some(err);
            }
        }
    }

    fn new_folder(&mut self, ctx: &egui::Context) {
        if self.on_marker() {
            return;
        }
        match fs::ops::create_folder(&self.tab.view.current) {
            Ok(path) => {
                self.path_popup.mark_stale();
                self.tab.rename_after_load = Some(path.clone());
                self.reload_changed(ctx, Some(path.clone()), &[], &[path]);
            }
            Err(err) => {
                self.hold_restart();
                self.tab.view.error = Some(err);
            }
        }
    }

    /// Applies a finished in-place edit. Invalid names keep the field open.
    fn finish_rename(&mut self, ctx: &egui::Context, mut edit: RenameEdit, replace: bool) {
        match fs::ops::rename(&edit.path, &edit.text, replace) {
            Ok(Renamed::To(renamed)) => {
                self.path_popup.mark_stale();
                self.tab.view.error = None;
                self.reload_changed(ctx, Some(renamed.clone()), &[edit.path], &[renamed]);
            }
            Ok(Renamed::Unchanged) => {}
            Ok(Renamed::TargetExists) => self.dialog = Some(Dialog::Replace(edit)),
            Err(err) => {
                // A replace may have trashed the target before failing: reload.
                let keep = self.tab.view.selected_entry().map(|e| e.path.clone());
                self.hold_restart();
                self.tab.error_after_load = Some(err);
                edit.focus = true;
                let touched = [edit.path.clone()];
                self.rename = Some(edit);
                self.reload_changed(ctx, keep, &touched, &[]);
            }
        }
    }

    /// Takes what another app put on the system clipboard since the last call.
    fn take_news(&mut self) {
        let Some((id, news)) = self.board.news() else { return };
        // A paste pressed for one selection never takes another's files.
        if self.waiting_paste.as_ref().is_some_and(|(pressed, _)| *pressed != id) {
            self.waiting_paste = None;
            self.notice = Some(paste_cancelled());
        }
        self.clip_id = id;
        self.clip_reading = news == Content::Reading;
        self.clipboard = match news {
            // A cut already pasted: the system did not take it off (GNOME only does for the focused window).
            Content::Files(clip) if clip.mode == Mode::Move && clip.paths == self.moved_away && !clip.paths.iter().any(|path| fs::ops::exists(path)) => {
                if self.clears_left > 0 {
                    self.clears_left -= 1;
                    self.board.publish(Order::Clear(Whose::Other(id)));
                }
                None
            }
            Content::Files(clip) => Some(clip),
            Content::Reading | Content::Nothing => None,
        };
        self.clip_outside = true;
        self.clip_serial += 1;
    }

    /// Runs the paste asked for while another app's list was read, once it is.
    fn run_waiting_paste(&mut self, ctx: &egui::Context) {
        if !self.clip_reading && let Some((_, dest)) = self.waiting_paste.take() {
            self.paste_into(ctx, dest);
        }
    }

    /// Whether the menus offer Paste: something to paste, or a list on its way.
    fn can_paste(&self) -> bool {
        self.clipboard.is_some() || self.clip_reading
    }

    /// Forgets a cut of Lumen's once another app moved all of it: File Explorer
    /// leaves it on the clipboard, and new files of the same names were not cut.
    fn drop_gone_cut(&mut self) {
        // Lumen's own paste of it ends it itself.
        if self.batch.is_some() || self.cut_paths().is_empty() || self.cut_paths().iter().any(|path| fs::ops::exists(path)) {
            return;
        }
        self.clipboard = None;
        self.clip_serial += 1;
        self.board.publish(Order::Clear(Whose::Lumen));
    }

    /// Entries cut and waiting to be pasted: the list greys them.
    fn cut_paths(&self) -> &[PathBuf] {
        match &self.clipboard {
            Some(Clip { paths, mode: Mode::Move }) if !self.clip_outside => paths,
            _ => &[],
        }
    }

    fn set_clipboard(&mut self, mode: Mode) {
        let paths: Vec<PathBuf> = self.tab.view.selection().iter().map(|e| e.path.clone()).collect();
        if paths.is_empty() {
            return;
        }
        let count = paths.len();
        self.notice = Some(match (mode, count) {
            (Mode::Copy, 1) => tr!("1 item copied").into(),
            (Mode::Copy, _) => tr!("{0} items copied", count),
            (Mode::Move, 1) => tr!("1 item cut").into(),
            (Mode::Move, _) => tr!("{0} items cut", count),
        });
        let clip = Clip { paths, mode };
        self.board.publish(Order::Put(clip.clone()));
        self.clipboard = Some(clip);
        self.clip_outside = false;
        self.clip_serial += 1;
        self.clip_reading = false;
        self.waiting_paste = None;
    }

    /// Copies or moves `paths` into `dest` as a paste does (the same
    /// questions, progress and cancel), leaving the clipboard alone.
    fn drop_into(&mut self, ctx: &egui::Context, paths: Vec<PathBuf>, dest: PathBuf, mode: Mode) {
        if places::is_this_pc(&dest) {
            return;
        }
        // Moved in by hand it would have no record to be restored from.
        if places::is_recycle_bin(&dest) || places::in_recycle_bin(&dest) || self.trash.as_deref().is_some_and(|trash| places::in_trash(&dest, trash)) {
            self.tab.view.error = Some(tr!("Nothing can be dropped into the trash").into());
            return;
        }
        if self.refuse_when_busy() {
            return;
        }
        self.start_batch(ctx, paths, dest, mode);
    }

    /// Runs a drop a target took: as a paste into the folder it landed on,
    /// with the action the keys (held, or agreed with the app the files come
    /// from) and the disks settle, refused where any drop is.
    fn run_drop(&mut self, ctx: &egui::Context, drop: ui::dnd::Dropped) {
        if let Some(mode) = drop.drag.mode_for(&drop.target, drop.keys) {
            self.drop_into(ctx, drop.drag.paths, drop.target, mode);
        }
    }

    fn paste(&mut self, ctx: &egui::Context) {
        self.paste_into(ctx, self.tab.view.current.clone());
    }

    /// Pastes the clipboard into `dest`: the folder on screen, or a folder's
    /// own Paste in the Windows menu.
    fn paste_into(&mut self, ctx: &egui::Context, dest: PathBuf) {
        if places::is_marker(&dest) || self.refuse_when_busy() {
            return;
        }
        // A paste asked for now replaces the one waiting.
        self.waiting_paste = None;
        if self.clip_reading {
            self.waiting_paste = Some((self.clip_id, dest));
            return;
        }
        let Some(Clip { paths, mode }) = self.clipboard.clone() else {
            self.notice = Some(nothing_to_paste());
            return;
        };
        self.start_batch(ctx, paths, dest, mode);
    }

    /// The notice on screen: the last one, else what is being sent.
    fn notice_line(&self) -> Option<String> {
        #[cfg(target_os = "linux")]
        if self.notice.is_none() {
            let devices = self.tailscale.sending();
            return (!devices.is_empty()).then(|| tr!("Sending to {0}…", devices.join(", ")));
        }
        self.notice.clone()
    }

    /// Clears the notice and the error once on screen for `NOTICE_TIME`; returns
    /// how long until then, or `None` when there is none left.
    fn expire_notice(&mut self, now: Instant) -> Option<Duration> {
        let notice = expire(&mut self.notice, &mut self.notice_shown, now);
        // Setup covers the error that called the restart off: its time starts once it shows.
        #[cfg(any(windows, target_os = "linux"))]
        if self.setup.is_some() && matches!(self.restart_by, RestartBy::User { .. }) {
            self.error_shown = None;
            return notice;
        }
        let error = expire(&mut self.tab.view.error, &mut self.error_shown, now);
        notice.into_iter().chain(error).min()
    }

    /// A copy or move is already running, or Lumen is about to close into its
    /// new version: says so in the error line.
    fn refuse_when_busy(&mut self) -> bool {
        #[cfg(any(windows, target_os = "linux"))]
        if self.restart.is_some() {
            self.tab.view.error = Some(tr!("Lumen is restarting to finish the update").into());
            return true;
        }
        let busy = self.job.is_some() || self.batch.is_some();
        if busy {
            self.tab.view.error = Some(tr!("Another operation is still running").into());
        }
        busy
    }

    /// Copies or moves `paths` into `dest`, one entry at a time.
    fn start_batch(&mut self, ctx: &egui::Context, paths: Vec<PathBuf>, dest: PathBuf, mode: Mode) {
        self.notice = None;
        self.tab.view.error = None;
        let total = paths.len();
        self.batch_clip = self.clip_serial;
        self.batch_outside = self.clip_outside;
        self.batch = Some(Batch {
            mode,
            dest,
            sources: paths.clone(),
            parked: None,
            queue: paths.into(),
            total,
            landed: None,
            in_place: Vec::new(),
        });
        self.next_paste(ctx);
    }

    /// Starts the batch's next entry, asks about a taken name, or ends the
    /// batch when no entry is left.
    fn next_paste(&mut self, ctx: &egui::Context) {
        loop {
            let Some(batch) = self.batch.as_mut() else { return };
            let Some(source) = batch.queue.pop_front() else {
                self.end_paste(ctx);
                return;
            };
            let mode = batch.mode;
            match transfer::plan(&source, &batch.dest, mode) {
                Ok(Plan::Ready(target)) => return self.start_job(ctx, source, target, mode, false),
                Ok(Plan::Nothing) => batch.in_place.push(source),
                Ok(Plan::TargetExists(target)) => {
                    batch.parked = Some(Dialog::Paste { source, target, mode });
                    self.raise_parked_question();
                    return;
                }
                Err(err) => {
                    batch.queue.clear();
                    self.tab.error_after_load = Some(err);
                    self.hold_restart();
                }
            }
        }
    }

    /// The click that closed the menu reached only the menu's backdrop: once
    /// that is gone, it is sent again, so one right click opens the next menu.
    fn send_right_click_again(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        let Some((pos, frames)) = self.right_click_again.take() else { return };
        if frames > 0 {
            self.right_click_again = Some((pos, frames - 1));
            ctx.request_repaint();
            return;
        }
        let modifiers = ctx.input(|i| i.modifiers);
        let click = [true, false].map(|pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Secondary, pressed, modifiers });
        raw_input.events.splice(0..0, click);
    }

    /// Something other than the list reads the keys: a question, the path
    /// box, the Options window, the menu or a rename.
    fn keys_taken(&self) -> bool {
        self.dialog.is_some() || self.overlay_open() || self.rename.is_some()
    }

    /// The path box, the Options window, Search Tabs, the layouts box or the
    /// menu: each reads its own keys when drawn.
    fn overlay_open(&self) -> bool {
        self.path_popup.is_open() || self.options.is_open() || self.tab_search.is_open() || self.layout_box.is_open() || self.context_menu.is_some()
    }

    /// Asks the paste's parked question once nothing else has the keyboard.
    fn raise_parked_question(&mut self) {
        if !self.keys_taken()
            && let Some(question) = self.batch.as_mut().and_then(|b| b.parked.take())
        {
            self.dialog = Some(question);
        }
    }

    /// The batch is over (done, cancelled or failed): what was cut and has
    /// moved leaves the clipboard, and the folder is listed again.
    fn end_paste(&mut self, ctx: &egui::Context) {
        let Some(batch) = self.batch.take() else { return };
        // News not seen yet are newer than the cut too.
        self.take_news();
        if batch.mode == Mode::Move && !batch.sources.iter().any(|path| fs::ops::exists(path)) {
            self.moved_away = batch.sources.clone();
            self.clears_left = 2;
        }
        // Only while the clipboard is still this cut: a newer one, even of the same entries, stays whole.
        // Another app's may be told again meanwhile: GNOME does when the window gets the focus.
        if (self.clip_serial == self.batch_clip || (self.clip_outside && self.batch_outside))
            && let Some(clip) = self.clipboard.as_mut()
            && clip.mode == Mode::Move
            && clip.paths == batch.sources
        {
            clip.paths.retain(|path| fs::ops::exists(path));
            if clip.paths.is_empty() {
                self.clipboard = None;
                let whose = if self.clip_outside { Whose::Other(self.clip_id) } else { Whose::Lumen };
                self.board.publish(Order::Clear(whose));
            } else if clip.paths.len() < batch.total && !self.clip_outside {
                // Another app's selection is not Lumen's to take over.
                self.board.publish(Order::Rest(clip.clone()));
            }
        }
        if batch.in_place.len() == batch.total {
            self.notice = Some(match batch.in_place.as_slice() {
                [one] => tr!("“{0}” is already in this folder", file_name(one).unwrap_or_default()),
                _ => tr!("These items are already in this folder").into(),
            });
        }
        // A navigation started meanwhile shows fresh contents anyway; reloading
        // here would supersede it. A pending refresh may be replaced.
        if self.tab.lister.is_pending(self.tab.shown_id) && self.tab.pending_nav != NavKind::Refresh {
            if let Some(err) = self.tab.error_after_load.take() {
                self.tab.view.error = Some(err);
            }
            return;
        }
        // What moved left its folder, and what landed is in the folder pasted into.
        let landed: Vec<PathBuf> = batch.landed.iter().cloned().collect();
        let select = match batch.landed {
            Some(target) if target.parent() == Some(self.tab.view.current.as_path()) => Some(target),
            _ => self.tab.view.selected_entry().map(|e| e.path.clone()),
        };
        self.reload_changed(ctx, select, &batch.sources, &landed);
    }

    fn start_job(
        &mut self,
        ctx: &egui::Context,
        source: PathBuf,
        target: PathBuf,
        mode: Mode,
        replace: bool,
    ) {
        let ctx = ctx.clone();
        let job = Job::start(source, target.clone(), mode, replace, move || ctx.request_repaint());
        self.job = Some(Running { job, target });
    }

    fn finish_job(&mut self, ctx: &egui::Context, running: Running, result: Result<Outcome, String>) {
        let mode = running.job.mode;
        let stop = match result {
            Ok(Outcome::Done) => {
                self.path_popup.mark_stale();
                if let Some(batch) = self.batch.as_mut() {
                    batch.landed = Some(running.target);
                }
                false
            }
            Ok(Outcome::Cancelled) => {
                self.notice = Some(match mode {
                    Mode::Copy => tr!("Copy cancelled").into(),
                    Mode::Move => tr!("Move cancelled").into(),
                });
                true
            }
            Err(err) => {
                self.hold_restart();
                self.tab.error_after_load = Some(err);
                true
            }
        };
        if stop && let Some(batch) = self.batch.as_mut() {
            batch.queue.clear();
        }
        self.next_paste(ctx);
    }

    fn answer_dialog(&mut self, ctx: &egui::Context, answer: Confirm) {
        let Some(dialog) = self.dialog.take() else { return };
        if answer == Confirm::No {
            match dialog {
                Dialog::Replace(mut edit) => {
                    edit.focus = true;
                    self.rename = Some(edit);
                }
                Dialog::Paste { .. } => self.next_paste(ctx),
                Dialog::DeleteLayout { .. } => self.open_load_box(),
                Dialog::Trash { .. } | Dialog::Delete { .. } | Dialog::Purge { .. } | Dialog::EmptyTrash { .. } => {}
            }
            return;
        }
        match dialog {
            Dialog::Trash { paths, select, .. } => self.remove_all(ctx, paths, select, fs::ops::trash),
            Dialog::Delete { paths, select, .. } => self.remove_all(ctx, paths, select, fs::ops::delete_forever),
            Dialog::Replace(edit) => self.finish_rename(ctx, edit, true),
            Dialog::Paste { source, target, mode } => {
                self.start_job(ctx, source, target, mode, true);
            }
            Dialog::Purge { items, .. } => self.purge_recycled(&items),
            Dialog::EmptyTrash { bin: TrashBin::Recycled(items), .. } => self.purge_recycled(&items),
            Dialog::EmptyTrash { bin: TrashBin::Trash(files), .. } => {
                self.tab.error_after_load = fs::ops::empty_trash(&files).error;
                if self.tab.error_after_load.is_some() {
                    self.hold_restart();
                }
                self.path_popup.mark_stale();
                self.reload(ctx, None);
            }
            Dialog::DeleteLayout { name } => self.delete_layout(&name),
        }
    }

    /// Ctrl+D or the star: bookmarks the folder on screen, or removes it.
    /// Ctrl+D (the folder on screen) or the menu (the folder clicked).
    fn toggle_bookmark(&mut self, folder: PathBuf) {
        if places::is_marker(&folder) {
            return;
        }
        let name = file_name(&folder).unwrap_or_else(|| folder.display().to_string());
        self.notice = Some(if self.bookmarks.toggle(&folder) {
            tr!("Added “{0}” to bookmarks", name)
        } else {
            tr!("Removed “{0}” from bookmarks", name)
        });
    }

    fn handle_menu(&mut self, ctx: &egui::Context, event: AppMenuEvent) {
        match event {
            AppMenuEvent::ToggleSidebar => self.sidebar_open = !self.sidebar_open,
            AppMenuEvent::Setup => self.open_setup(),
            AppMenuEvent::LoadLayout => {
                use_up_activation(ctx);
                ui::app_menu::close(ctx);
                self.open_load_box();
            }
            AppMenuEvent::SaveLayout => {
                use_up_activation(ctx);
                ui::app_menu::close(ctx);
                if let Some((_, layouts)) = self.read_layouts() {
                    self.layout_box.open_save(layouts);
                }
            }
            AppMenuEvent::GoTo => {
                use_up_activation(ctx);
                self.path_popup.open();
            }
            AppMenuEvent::Options => {
                use_up_activation(ctx);
                // Ctrl+, may come with the menu open: the window is drawn over nothing.
                ui::app_menu::close(ctx);
                // The themes it lists are the folder's as it is now.
                if ui::user_themes::folder().is_some() {
                    self.watch_themes(ctx);
                    self.reload_themes(ctx);
                }
                self.options.open();
            }
        }
    }

    /// The layouts file; `None` once the error line says there is none.
    fn layouts_path(&mut self) -> Option<PathBuf> {
        let path = self.config_path.as_deref().map(layouts::path);
        if path.is_none() {
            self.tab.view.error = Some(tr!("Layouts cannot be kept: settings are not being saved").into());
        }
        path
    }

    /// The layouts file and what it holds; `None` once the error line says why not.
    fn read_layouts(&mut self) -> Option<(PathBuf, Vec<Layout>)> {
        let path = self.layouts_path()?;
        match layouts::load(&path) {
            Ok(layouts) => Some((path, layouts)),
            Err(err) => {
                self.tab.view.error = Some(tr!("Cannot read layouts: {0}", err));
                None
            }
        }
    }

    fn open_load_box(&mut self) {
        if let Some((_, layouts)) = self.read_layouts() {
            self.layout_box.open_load(layouts, self.active_layout.as_deref());
        }
    }

    fn handle_layout(&mut self, ctx: &egui::Context, event: LayoutEvent) {
        match event {
            LayoutEvent::Load(layout) => self.load_layout(ctx, layout),
            LayoutEvent::Save(name) => self.save_layout(name),
            LayoutEvent::Delete(name) => self.dialog = Some(Dialog::DeleteLayout { name }),
        }
    }

    /// Keeps the open tabs, each with its search, and the window's size under `name`.
    fn save_layout(&mut self, name: String) {
        let Some(path) = self.layouts_path() else { return };
        let tabs = self.tabs.iter().map(|slot| {
            let view = &slot.as_ref().unwrap_or(&self.tab).view;
            LayoutTab { folder: view.current.clone(), filter: view.filter.clone(), flat: view.flat.clone() }
        });
        let layout = Layout { name, window: self.window, maximized: self.maximized, active: self.active, tabs: tabs.collect() };
        match layouts::save(&path, layout) {
            Ok(saved) => {
                let done = if saved.updated { tr!("Layout “{0}” updated", saved.name) } else { tr!("Layout “{0}” saved", saved.name) };
                self.notice = Some(match saved.omitted {
                    0 => done,
                    1 => tr!("{0}; 1 tab could not be kept", done),
                    n => tr!("{0}; {1} tabs could not be kept", done, n),
                });
                self.active_layout = Some(saved.name);
            }
            Err(err) => self.tab.view.error = Some(tr!("Cannot save layouts: {0}", err)),
        }
    }

    /// Deletes a confirmed layout and shows what is left.
    fn delete_layout(&mut self, name: &str) {
        let Some(path) = self.layouts_path() else { return };
        match layouts::delete(&path, name) {
            Ok(()) => {
                self.active_layout.take_if(|active| layouts::same_name(active, name));
                self.notice = Some(tr!("Layout “{0}” deleted", name));
                self.open_load_box();
            }
            Err(err) => {
                // The list comes back too; the delete's own error goes last.
                self.open_load_box();
                self.tab.view.error = Some(tr!("Cannot save layouts: {0}", err));
            }
        }
    }

    /// Replaces the tabs with the layout's, each with its search, and sizes the
    /// window as it was. A copy or move running goes on.
    fn load_layout(&mut self, ctx: &egui::Context, layout: Layout) {
        let home = fs::home_dir().unwrap_or_else(|| PathBuf::from("/"));
        let (tabs, replaced) = layout_tabs(&layout.tabs, &home, cfg!(windows));
        if tabs.is_empty() {
            return;
        }
        self.leave_tab();
        self.filter_mode = None;
        self.typed = None;
        let mut tabs: Vec<Tab> = tabs
            .into_iter()
            .map(|kept| {
                let mut tab = Tab::new(kept.folder, Some(&self.tab), self.log);
                // The old tab's saved view belongs to another folder.
                tab.look_for = None;
                // Set before the listing lands: one of the same folder keeps both.
                tab.view.set_flat(kept.flat);
                tab.view.filter = kept.filter;
                tab
            })
            .collect();
        self.active = layout.active.min(tabs.len() - 1);
        self.tab = tabs.remove(self.active);
        self.tabs = tabs.into_iter().map(Some).collect();
        self.tabs.insert(self.active, None);
        self.watcher.watch(&self.tab.view.current, &[]);
        self.navigate(ctx, self.tab.view.current.clone(), None);
        self.restore_window(ctx, layout.window, layout.maximized);
        if replaced {
            self.notice = Some(tr!("Layout “{0}” loaded; folders that are gone were replaced", layout.name));
        }
        self.active_layout = Some(layout.name);
        ctx.request_repaint();
    }

    /// Maximizes the window, or gives it `size`. While it is maximized the size
    /// waits (see `end_frame`): winit ignores one then on Wayland.
    fn restore_window(&mut self, ctx: &egui::Context, size: Option<[f32; 2]>, maximized: bool) {
        self.window_wait = None;
        if maximized {
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
            return;
        }
        let (is_maximized, now) = ctx.input(|i| (i.viewport().maximized, i.time));
        if is_maximized.unwrap_or(self.maximized) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(false));
            self.window_wait = size.map(|size| (size, now + UNMAXIMIZE_WAIT));
        } else if let Some(size) = size {
            send_window_size(ctx, size);
        }
    }

    /// Sends the size waiting for the window to be restored, or gives it up.
    fn send_waiting_size(&mut self, ctx: &egui::Context) {
        let Some((size, until)) = self.window_wait else { return };
        let (maximized, now) = ctx.input(|i| (i.viewport().maximized, i.time));
        if now >= until {
            self.window_wait = None;
        } else if maximized == Some(false) {
            self.window_wait = None;
            send_window_size(ctx, size);
        } else {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    /// Makes a window saved on a larger screen fit this one, once the system
    /// tells which screen it opened on (Wayland, where eframe cannot do it before).
    pub fn fit_screen_at_start(&mut self) {
        self.fit_screen = true;
    }

    /// Checks the size the window opened with, once, on the first frame that
    /// knows the screen. A maximized window is checked when it is restored.
    fn fit_screen_once(&mut self, ctx: &egui::Context) {
        let Some(monitor) = ctx.input(|i| i.viewport().monitor_size).filter(|_| self.fit_screen && !self.maximized) else { return };
        let Some([w, h]) = self.window else { return };
        self.fit_screen = false;
        // The monitor comes in zoomed points; the saved size is unzoomed. A point
        // over is only rounding.
        let screen = monitor * ctx.zoom_factor();
        if w > screen.x + 1.0 || h > screen.y + 1.0 {
            send_window_size(ctx, [w, h]);
        }
    }

    /// Selects the entry `name` once the folder Lumen started in lists (`--select=`).
    pub fn select_at_start(&mut self, name: String) {
        self.tab.select_after_load = Some(name);
    }

    /// Shows the Setup screen, when this machine has a system to set up.
    pub fn open_setup(&mut self) {
        if let Some(system) = self.system.as_deref() {
            self.setup = Some(ui::setup_view::SetupScreen::open(system).by_installer(self.by_installer));
        }
    }

    /// Whether [`Self::open_setup`] would show the screen.
    fn setup_opens(&self) -> bool {
        self.system.is_some()
    }

    /// The Setup screen alone in the window, and what it asks for.
    fn show_setup(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        #[cfg(any(windows, target_os = "linux"))]
        let working = self.working();
        let Some(screen) = self.setup.as_mut() else { return };
        #[cfg(any(windows, target_os = "linux"))]
        {
            screen.check = ui::setup_view::UpdateCheck { status: self.updater.status().clone(), working, installs: self.updater.installs, held: matches!(self.restart_by, RestartBy::User { .. }) };
            if let Some(why) = self.updater.take_error() {
                screen.fail(why);
            }
        }
        // No tab row here: a bare strip stands in for the title bar, so the window still moves.
        egui::Panel::top("setup_caption").frame(ui::caption::frame(ui.style())).show_separator_line(false).show(ui, |ui| ui::caption::show(ui, |ui| ui.add_space(24.0)));
        let event = egui::CentralPanel::default_margins().show(ui, |ui| screen.show(ui)).inner;
        if let Some(event) = event {
            self.setup_event(ctx, event);
        }
    }

    /// What a button of the Setup screen asks for.
    fn setup_event(&mut self, ctx: &egui::Context, event: ui::setup_view::SetupEvent) {
        let Some(screen) = self.setup.as_mut() else { return };
        #[cfg(any(windows, target_os = "linux"))]
        {
            use ui::setup_view::SetupEvent;
            match event {
                SetupEvent::CheckForUpdates => self.updater.check(false),
                SetupEvent::Update => {
                    self.restart_by = RestartBy::Itself;
                    if let Some(dir) = screen.installed_dir() {
                        self.updater.download(&dir);
                    }
                }
                SetupEvent::OpenDownloadPage if !self.by_installer => self.updater.open_page(),
                SetupEvent::Restart => self.restart_by = RestartBy::Asked,
                // A download left in the folder would keep it from going.
                SetupEvent::Uninstall => self.updater.cancel(),
                _ => {}
            }
            // What the button says changed.
            ctx.request_repaint();
        }
        let outcome = match self.system.as_deref() {
            Some(system) => screen.handle(system, event),
            None => Some(ui::setup_view::Outcome::Back),
        };
        // After `handle`, which clears the last note.
        if self.by_installer
            && event == ui::setup_view::SetupEvent::OpenDownloadPage
            && let Err(why) = crate::open_here::open_web_page(crate::setup::RELEASES_URL)
        {
            screen.fail(why);
        }
        if let Some(outcome) = outcome {
            self.finish_setup(ctx, outcome);
        }
    }

    /// How long what a send just said still has to be read.
    #[cfg(target_os = "linux")]
    fn sent_to_read(&self) -> Option<Duration> {
        NOTICE_TIME.checked_sub(self.sent_at?.elapsed()).filter(|left| !left.is_zero())
    }

    /// A copy, a move or a send is running, or its end still to be read; one
    /// waits for an answer, or for another app's list to be pasted; a name is
    /// being typed or a question asked. Delete and Trash run within the frame that asks for them.
    #[cfg(any(windows, target_os = "linux"))]
    fn working(&self) -> bool {
        // The shell's menu items copy and delete on the menu's own thread.
        #[cfg(windows)]
        if self.shell_run.is_some() {
            return true;
        }
        #[cfg(target_os = "linux")]
        if !self.tailscale.sending().is_empty() || self.sent_to_read().is_some() {
            return true;
        }
        self.job.is_some() || self.batch.is_some() || self.waiting_paste.is_some() || self.rename.is_some() || self.dialog.is_some()
    }

    /// A box over the list is open, or the mouse is dragging: the restart would
    /// close over what the user is doing. Setup hides them all.
    #[cfg(any(windows, target_os = "linux"))]
    fn in_hand(&self, ctx: &egui::Context) -> bool {
        self.setup.is_none() && (self.options.is_open() || self.layout_box.is_open() || self.path_popup.is_open() || ctx.input(|i| i.pointer.any_down()))
    }

    /// A file operation failed: an update under way no longer restarts by
    /// itself, which would close the window over the error.
    fn hold_restart(&mut self) {
        #[cfg(any(windows, target_os = "linux"))]
        {
            use crate::setup::update::Status;
            let under_way = matches!(self.updater.status(), Status::Downloading { .. } | Status::Installing | Status::Ready);
            if under_way && !matches!(self.restart_by, RestartBy::User { .. }) {
                self.restart_by = RestartBy::User { told: false };
            }
        }
    }

    /// Once a new version is staged and nothing runs: puts it in place and
    /// closes, to start it on the way out ([`eframe::App::on_exit`]).
    #[cfg(any(windows, target_os = "linux"))]
    fn restart_when_free(&mut self, ctx: &egui::Context) {
        // Swapped already: asked again until the window goes.
        if self.restart.is_some() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        if *self.updater.status() != crate::setup::update::Status::Ready {
            return;
        }
        // An error still waiting for its listing would never be seen.
        if self.restart_by == RestartBy::Itself && std::iter::once(&self.tab).chain(self.tabs.iter().flatten()).any(|tab| tab.error_after_load.is_some()) {
            self.restart_by = RestartBy::User { told: false };
        }
        if let RestartBy::User { told } = self.restart_by {
            if !told {
                self.notice = Some(tr!("The update waits in Lumen Setup.").into());
                self.restart_by = RestartBy::User { told: true };
                ctx.request_repaint();
            }
            return;
        }
        if self.working() || self.in_hand(ctx) {
            // Nothing else may wake the window once that has been read.
            #[cfg(target_os = "linux")]
            if let Some(left) = self.sent_to_read() {
                ctx.request_repaint_after(left);
            }
            return;
        }
        match self.updater.swap() {
            Some(binary) => {
                self.restart = Some(binary);
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            // Setup says why; so does the error line while Setup is closed.
            None => {
                if self.setup.is_none()
                    && let Some(why) = self.updater.error()
                {
                    self.tab.view.error = Some(why.to_owned());
                }
                ctx.request_repaint();
            }
        }
    }

    /// Removes, off the UI thread, what swaps set aside beside the installed
    /// copy: the Lumen just updated holds one until it has seen this one open.
    #[cfg(windows)]
    fn remove_old_exes(&self) -> Option<std::thread::JoinHandle<()>> {
        let crate::setup::Origin::Installed { record, running_it: true } = self.system.as_deref()?.origin() else { return None };
        Some(std::thread::spawn(move || crate::setup::update::remove_old(&record.dir, SEEN_OPEN * 2)))
    }

    /// Lumen may have been opened by hand after an update that could not start
    /// it again: the version its install shows is still the old one.
    #[cfg(windows)]
    fn refresh_version(&mut self) {
        let Some(system) = self.system.as_deref() else { return };
        let crate::setup::Origin::Installed { record, running_it: true } = system.origin() else { return };
        if record.version != env!("CARGO_PKG_VERSION")
            && let Err(err) = system.after_update(&record.dir)
        {
            self.tab.error_after_load = Some(err);
        }
    }

    /// "Check for updates on startup".
    #[cfg(any(windows, target_os = "linux"))]
    fn check_at_start(&mut self) {
        if !self.behavior.check_updates {
            return;
        }
        // Only where Setup offers the update the notice would point to.
        if self.system.as_deref().is_some_and(|system| crate::setup::offers_updates(&system.origin(), self.by_installer, system.has_uninstaller())) {
            self.updater.check(true);
        }
    }

    /// Started again after an update: the new version refreshes its install
    /// ([`crate::setup::System::after_update`]).
    #[cfg(any(windows, target_os = "linux"))]
    fn after_update(&mut self) {
        let Some(system) = self.system.as_deref() else { return };
        let crate::setup::Origin::Installed { record, running_it: true } = system.origin() else { return };
        if let Err(err) = system.after_update(&record.dir) {
            self.tab.error_after_load = Some(err);
        }
        self.notice = Some(tr!("Lumen was updated to {0}", env!("CARGO_PKG_VERSION")));
    }

    /// Started again because the new version could not open, for `why`: the
    /// install is this version's again, whatever that one wrote, and it is told.
    #[cfg(any(windows, target_os = "linux"))]
    fn after_failed_update(&mut self, why: &str) {
        self.after_update();
        self.notice = None;
        self.tab.error_after_load = Some(tr!("The new version could not open ({0}): this is the previous one, back in its place", why));
    }

    /// Where closing leaves the new version it starts.
    #[cfg(any(windows, target_os = "linux"))]
    pub fn tell_opened(&mut self, opened: Opened) {
        self.opened = opened;
    }

    fn finish_setup(&mut self, ctx: &egui::Context, outcome: ui::setup_view::Outcome) {
        use ui::setup_view::Outcome;
        match outcome {
            Outcome::Back => self.setup = None,
            Outcome::OpenFolder(path) => {
                self.setup = None;
                self.navigate(ctx, path, None);
            }
            Outcome::Close => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
        }
        // The list (or the close) shows now, not at the next input.
        ctx.request_repaint();
    }

    /// Ends every frame: remembers whether the window is maximized and its
    /// size (the restored one while maximized), then saves the settings if they changed.
    fn end_frame(&mut self, ctx: &egui::Context) {
        // After everything this frame may have started.
        #[cfg(any(windows, target_os = "linux"))]
        self.restart_when_free(ctx);
        // The size is kept unzoomed: the window opens before the Font Size's
        // zoom applies, so a zoomed size would grow (or shrink) it on every start.
        let (inner, maximized, scale) = ctx.input(|i| {
            // Wayland tells no position and so no inner rect: the size egui draws on
            // is the window's too, but not while minimized (Windows).
            let drawn = (i.viewport().minimized != Some(true)).then(|| i.viewport_rect());
            (i.viewport().inner_rect.or(drawn), i.viewport().maximized, (i.pixels_per_point, i.viewport().native_pixels_per_point))
        });
        // The zoom is the screen scale over the native one. Without a usable
        // native scale (not reported, 0, not finite), egui's own zoom factor is
        // the same number: pixels_per_point is the native scale times it.
        let zoom = match scale {
            (ppp, Some(native)) if native.is_finite() && native > 0.0 && ppp.is_finite() => ppp / native,
            _ => ctx.zoom_factor(),
        };
        self.maximized = maximized.unwrap_or(self.maximized);
        // The frame where the zoom changes brings a rect still in the points
        // of the previous zoom: it is skipped, the next frame has the right one.
        // egui starts at zoom 1, so a zoomed first frame is one too: its rect is
        // not even the window's, but a made-up one.
        let zoom_changed = (self.window_zoom.unwrap_or(1.0) - zoom).abs() > 1e-4;
        self.window_zoom = Some(zoom);
        if let Some(rect) = inner.filter(|_| !self.maximized && !zoom_changed && zoom.is_finite() && zoom > 0.0) {
            self.window = Some([rect.width() * zoom, rect.height() * zoom]);
        }
        if !zoom_changed {
            self.fit_screen_once(ctx);
        }
        self.send_waiting_size(ctx);
        self.save_settings(false);
    }

    fn handle_toolbar(&mut self, ctx: &egui::Context, event: ToolbarEvent) {
        match event {
            ToolbarEvent::Back => self.go_history(ctx, NavKind::Back),
            ToolbarEvent::Forward => self.go_history(ctx, NavKind::Forward),
            // Unlike Backspace, the button means "up" whatever the filter holds.
            ToolbarEvent::Up => self.go_parent(ctx),
            ToolbarEvent::ToggleBookmark => self.toggle_bookmark(self.tab.view.current.clone()),
            ToolbarEvent::Go(path) => self.navigate(ctx, path, None),
            ToolbarEvent::EditPath => {
                use_up_activation(ctx);
                self.path_popup.open();
            }
            ToolbarEvent::SaveView(Some(scope)) => {
                let (folder, look) = (self.tab.view.current.clone(), self.shown_look());
                self.folder_views.set(&folder, scope, look);
                self.tab.look_for = Some((folder, look));
            }
            ToolbarEvent::SaveView(None) => self.folder_views.remove(&self.tab.view.current),
            ToolbarEvent::SetDefaultView => self.default_look = self.shown_look(),
            ToolbarEvent::EmptyTrash => self.ask_empty_trash(),
            ToolbarEvent::Folder(row) => self.run_folder_menu(ctx, row),
        }
    }

    /// A row of the folder menu: what its shortcut does.
    fn run_folder_menu(&mut self, ctx: &egui::Context, row: ui::toolbar::FolderMenuEvent) {
        use ui::toolbar::FolderMenuEvent;
        match row {
            FolderMenuEvent::ToggleSubfolders => self.handle_action(ctx, Action::ToggleFlat),
            // Space's own toggle, whatever the filter holds: the row names the panel.
            FolderMenuEvent::TogglePreview => self.preview_open = !self.preview_open,
            FolderMenuEvent::NewTab => self.handle_action(ctx, Action::NewTab),
            FolderMenuEvent::CloseTab => self.handle_action(ctx, Action::CloseTab),
            FolderMenuEvent::ToggleHidden => self.handle_action(ctx, Action::ToggleHidden),
            FolderMenuEvent::ToggleExtensions => self.behavior.show_extensions = !self.behavior.show_extensions,
            FolderMenuEvent::ToggleSystem => {
                self.behavior.show_system = !self.behavior.show_system;
                self.sync_show_system();
            }
            FolderMenuEvent::OpenConsole | FolderMenuEvent::OpenFileExplorer => {
                if !self.can_open_here() {
                    return;
                }
                let folder = self.tab.view.current.clone();
                let opened = if row == FolderMenuEvent::OpenConsole { crate::open_here::open_console(&folder) } else { crate::open_here::open_file_manager(&folder) };
                if let Err(err) = opened {
                    self.tab.view.error = Some(err);
                }
            }
        }
    }

    /// What the folder menu's rows show for the tab on screen.
    fn folder_state(&self) -> ui::toolbar::FolderState {
        ui::toolbar::FolderState {
            subfolders: (!self.on_marker()).then(|| self.tab.view.is_flat()),
            preview: self.preview_open,
            hidden: self.tab.view.show_hidden,
            extensions: self.behavior.show_extensions,
            system: self.behavior.show_system,
            can_close_tab: self.tabs.len() > 1,
            here: self.can_open_here(),
        }
    }

    /// Applies the Show System Files option to the rows of every tab: the
    /// protected entries are listed from now on, or left out again. The
    /// option is one for the window, so the tabs not on screen follow it too.
    fn sync_show_system(&mut self) {
        let show = self.behavior.show_system;
        if self.tab.view.show_system == show && self.tabs.iter().flatten().all(|tab| tab.view.show_system == show) {
            return;
        }
        let keep = self.tab.view.selected_entry().map(|e| e.path.clone());
        self.tab.view.set_show_system(show, keep.as_deref());
        for tab in self.tabs.iter_mut().flatten() {
            let keep = tab.view.selected_entry().map(|e| e.path.clone());
            tab.view.set_show_system(show, keep.as_deref());
        }
    }

    /// Whether Open Console and Open File Explorer apply: a real folder, not
    /// This PC, the Recycle Bin or the trash (nor a folder inside it).
    fn can_open_here(&self) -> bool {
        !self.on_marker() && !self.trash.as_deref().is_some_and(|trash| places::in_trash(&self.tab.view.current, trash))
    }

    /// The view and order on screen.
    fn shown_look(&self) -> Look {
        Look { view: self.tab.view_size, sort: self.tab.view.sort }
    }

    /// What the lock's menu shows for the folder on screen.
    fn saved_view(&self) -> ui::toolbar::SavedView {
        let current = &self.tab.view.current;
        let rule = self.folder_views.rule_for(current);
        ui::toolbar::SavedView {
            own: rule.filter(|rule| rule.folder == *current).map(|rule| rule.scope),
            covered_by: rule.filter(|rule| rule.folder != *current).map(|rule| rule.folder.clone()),
            is_default: self.shown_look() == self.default_look,
        }
    }

    fn handle_popup(&mut self, ctx: &egui::Context, event: PopupEvent) {
        match event {
            PopupEvent::Go { path, select, new_tab } => {
                if new_tab {
                    self.new_tab(ctx);
                }
                self.navigate(ctx, path, select);
            }
            PopupEvent::Open(path) => self.open_file(&path),
            PopupEvent::Back => self.go_history(ctx, NavKind::Back),
            PopupEvent::Forward => self.go_history(ctx, NavKind::Forward),
        }
    }

    /// Alt+Enter or the menu's Properties: the system's dialog (Nautilus's) for
    /// the selection. Off Windows only; there the shell's menu has its own.
    fn show_properties(&mut self) {
        #[cfg(not(windows))]
        {
            let paths: Vec<std::path::PathBuf> =
                self.tab.view.selection().iter().map(|e| e.path.clone()).filter(|p| !places::is_marker(p)).collect();
            if !paths.is_empty()
                && let Err(err) = crate::apps::show_properties(&paths)
            {
                self.tab.view.error = Some(err);
            }
        }
    }

    /// Alt+R: counts what the selected folder holds, in the background.
    fn count_selected(&mut self, ctx: &egui::Context) {
        let Some(entry) = self.tab.view.single().filter(|e| e.is_dir) else { return };
        let path = entry.path.clone();
        // Only the newest count matters; the old one would be dropped unread.
        self.cancel_count();
        self.notice = None;
        let ctx = ctx.clone();
        self.counting = Some(Count::start(path, move || ctx.request_repaint()));
    }

    /// Stops the running count. `false` when there was none.
    fn cancel_count(&mut self) -> bool {
        let Some(count) = self.counting.take() else { return false };
        count.cancel();
        true
    }

    fn poll_count(&mut self) {
        if let Some(result) = self.counting.as_mut().and_then(|c| c.poll())
            && let Some(count) = self.counting.take()
        {
            self.finish_count(count, result);
        }
    }

    /// Stores a finished count if its folder is still on screen.
    fn finish_count(&mut self, count: Count, result: Result<Option<Totals>, String>) {
        if !self.tab.view.lists(&count.path) {
            return;
        }
        let Some(name) = file_name(&count.path) else { return };
        match result {
            Ok(Some(totals)) => {
                if totals.unreadable > 0 {
                    let n = totals.unreadable;
                    self.notice = Some(if n == 1 {
                        tr!("“{0}”: 1 folder could not be read", name)
                    } else {
                        tr!("“{0}”: {1} folders could not be read", name, n)
                    });
                }
                self.tab.view.set_totals(count.path.clone(), totals);
            }
            Ok(None) => {}
            Err(err) => self.tab.view.error = Some(err),
        }
    }

    /// Stops the running copy or move and the entries queued after it.
    fn cancel_job(&mut self) {
        if let Some(running) = &self.job {
            running.job.cancel();
            if let Some(batch) = self.batch.as_mut() {
                batch.queue.clear();
            }
        }
    }

    /// Names again what was named once in another language: the side
    /// panel's places, the disks (read again) and the preview (loaded again).
    /// The rest is drawn each frame in the language of the moment.
    fn rename_for_language(&mut self) {
        let now = crate::i18n::current();
        if now == self.named_in {
            return;
        }
        self.named_in = now;
        for place in &mut self.places {
            if let Some(label) = places::marker_label(&place.path) {
                place.label = label.to_owned();
            } else if place.trash {
                place.label = tr!("Trash").to_owned();
            }
        }
        self.disks.0 = None;
        self.preview = None;
    }

    /// Keeps the open panel on the selected entry, loading it again when the
    /// selection moves or the entry changes on disk.
    fn sync_preview(&mut self, ctx: &egui::Context) {
        let entry = self.tab.view.selected_entry().filter(|_| self.preview_open);
        let current = match (entry, &self.preview) {
            (Some(entry), Some(pane)) => pane.shows(entry),
            (None, None) => true,
            _ => false,
        };
        if !current {
            self.preview = entry.map(|entry| {
                let ctx = ctx.clone();
                self.previewer.request(entry.path.clone(), move || ctx.request_repaint());
                PreviewPane::new(entry)
            });
        }
        // Only the newest request is ever delivered, and it belongs to this pane.
        if let Some(preview) = self.previewer.poll()
            && let Some(pane) = &mut self.preview
            && pane.path == preview.path
        {
            pane.content = Some(preview.content);
        }
    }

    /// A change of view or order since the tab's look was last applied or
    /// kept goes to the rule its folder opens with; without one it lasts
    /// only this visit.
    fn keep_rule(&mut self) {
        let look = self.shown_look();
        let Some((folder, kept)) = &mut self.tab.look_for else { return };
        // No folder to keep a rule for.
        if places::is_marker(folder) {
            return;
        }
        if look != *kept {
            *kept = look;
            self.folder_views.update(folder, look);
        }
    }

    /// The home the address bar's crumbs start at (none: they start at the
    /// root) and the trail it shows past the current folder (none: no
    /// crumbs past it), as the compact paths and path breadcrumbs options
    /// allow. The tab keeps its trail whatever the option says.
    fn crumb_start(&self) -> (Option<PathBuf>, Option<PathBuf>) {
        let home = fs::home_dir().filter(|_| self.behavior.compact_paths);
        let trail = self.tab.trail.clone().filter(|_| self.behavior.path_breadcrumbs);
        (home, trail)
    }

    /// Shows a finished listing and settles what depended on it.
    fn apply(&mut self, listing: Listing) {
        self.drop_gone_cut();
        self.keep_rule();
        // Another folder opens with its saved view and order, or the default;
        // set before the listing lands so it is sorted with them.
        if listing.result.is_ok() && self.tab.look_for.as_ref().is_none_or(|(folder, _)| *folder != listing.path) {
            let look = self.folder_views.rule_for(&listing.path).map_or(self.default_look, |rule| rule.look);
            self.tab.view_size = look.view;
            // Another folder's own size shows at once, not eased from this one's.
            self.snap_icon_animations();
            self.tab.view.sort = look.sort;
            self.tab.look_for = Some((listing.path.clone(), look));
        }
        // A tab never listed (restored or of a layout, first shown now) has no row
        // to keep: its listing lands as a navigation's, on the first one.
        let never_listed = self.tab.shown_id == 0;
        self.tab.shown_id = listing.id;
        let select = self.tab.select_after_load.take();
        let select_path = self.tab.select_path_after_load.take();
        let from = self.tab.view.current.clone();
        let to = listing.result.is_ok().then(|| listing.path.clone());
        if self.tab.pending_nav == NavKind::Refresh && !never_listed {
            self.tab.view.apply_refresh(listing);
        } else {
            self.tab.view.apply_listing_at(listing, select.as_deref(), select_path.as_deref());
        }
        self.tab.history.settle(self.tab.pending_nav, &from, to.as_deref());
        if let Some(to) = &to {
            self.tab.trail = Some(ui::toolbar::trail_after(self.tab.trail.as_deref(), to));
        }
        if to.is_some() {
            // This listing replaces what a re-read running would show.
            self.tab.refresher = None;
            if to.as_deref() != Some(from.as_path()) {
                self.tab.reread_select = None;
            }
            // Opening the Recycle Bin again, even from itself, reads the bins again.
            self.recycle_stale |= self.on_recycle_bin();
            if self.tab.view.is_flat() {
                // A reload: its folders stay watched until the walk tells them anew.
                self.watcher.watch_folder(&self.tab.view.current);
            } else {
                self.watcher.watch(&self.tab.view.current, &[]);
            }
            // A reload of a flattened folder walks it again; another folder is not flattened.
            self.tab.flat_due = self.tab.view.is_flat();
            if !self.tab.flat_due {
                self.tab.flattener = None;
                self.tab.flat_folders.clear();
            }
            if self.tab.pending_nav != NavKind::Refresh && !self.on_marker() {
                self.recents.visit(&self.tab.view.current);
                self.visits.visit(&self.tab.view.current, unix_now());
            }
        } else if self.tab.pending_nav == NavKind::Refresh {
            // The open folder is gone; watch it afresh if it comes back.
            self.watcher.forget();
        }
        self.settle_load();
    }

    /// Settles what waited for a listing or a re-read: an error to tell, the
    /// edit of an entry that is gone, a new entry to rename.
    fn settle_load(&mut self) {
        if let Some(err) = self.tab.error_after_load.take() {
            self.tab.view.error = Some(err);
        }
        // The edited entry may be gone (another folder, a reload).
        if let Some(edit) = &self.rename
            && !self.tab.view.lists(&edit.path)
        {
            self.rename = None;
        }
        // A faster navigation may have superseded the reload: check the entry.
        if let Some(created) = self.tab.rename_after_load.take()
            && self.tab.view.selected_entry().is_some_and(|e| e.path == created)
        {
            self.start_rename();
        }
    }

    /// Starts reading the unfolded folders whose read is due, in the background.
    fn read_kids(&mut self, ctx: &egui::Context) {
        for folder in self.tab.view.tree.take_wanted() {
            let ctx = ctx.clone();
            let id = self.tab.readers.request(folder.clone(), move || ctx.request_repaint());
            self.tab.view.tree.started(&folder, id);
        }
    }

    /// The view is flattened no more: an operation of Lumen's own made
    /// meanwhile waits to land on its entry (and to be renamed, or its error
    /// told). The listing of the folder alone does that, and reads whatever
    /// the news told as well.
    fn reload_pending_select(&mut self, ctx: &egui::Context) {
        if let Some(select) = self.tab.reread_select.take() {
            self.refresh = RefreshTimer::default();
            self.reload(ctx, Some(select));
        }
    }

    /// An entry to select that waited for the view to be listed (an operation
    /// of Lumen's own, and Ctrl+E before its re-read landed): selects it once
    /// it is a row, and settles what waited with it.
    fn land_pending_select(&mut self) {
        let Some(row) = self.tab.reread_select.as_deref().and_then(|path| self.tab.view.row_of_path(path)) else { return };
        self.tab.reread_select = None;
        self.tab.view.select_row(row);
        self.tab.view.scroll = Some(Scroll::Smooth);
        self.settle_load();
    }

    /// Shows the unfolded folders the readers finished.
    fn poll_kids(&mut self) {
        for listing in self.tab.readers.poll() {
            self.tab.view.apply_kids(listing);
        }
    }

    /// Lists the open folder again, keeping the selection and the sort order
    /// (a flattened view walks again once it lands). Never supersedes a
    /// navigation, nor restarts a flatten walk (a busy tree would never
    /// finish; F5 drops the walk first): returns whether it listed. A re-read running is dropped: the
    /// walk that follows reads everything.
    fn reload_if_idle(&mut self, ctx: &egui::Context) -> bool {
        if self.tab.lister.is_pending(self.tab.shown_id) || self.tab.flattener.is_some() {
            return false;
        }
        self.tab.refresher = None;
        self.navigate_as(ctx, NavKind::Refresh, self.tab.view.current.clone(), None);
        true
    }

    /// Brings the open folder up to date after `news`: a flattened view reads
    /// again only the folders that changed, in the background; anything else
    /// lists the folder again. `false` when it has to wait for a listing, a
    /// walk or a re-read in flight.
    fn refresh_for(&mut self, ctx: &egui::Context, news: &News) -> bool {
        match news {
            News::Folders { folders: changed, touched } if self.tab.view.is_flat() && !self.tab.flat_refused => {
                let tab = &self.tab;
                if tab.lister.is_pending(tab.shown_id) || tab.flattener.is_some() || tab.flat_due || tab.refresher.is_some() {
                    return false;
                }
                self.start_reread(ctx, changed, touched);
                true
            }
            _ => self.reload_if_idle(ctx),
        }
    }

    /// Brings the open folder up to date a moment after it changed on disk.
    fn refresh_if_changed(&mut self, ctx: &egui::Context) {
        let now = Instant::now();
        self.check_refused();
        if let Some(news) = self.watcher.take_news() {
            self.refresh.note_news(now, news);
        }
        if let Some(news) = self.refresh.take_due(now)
            && !self.refresh_for(ctx, &news)
        {
            // Try again once the listing, the walk or the re-read has landed.
            self.refresh.note_news(now, news);
        }
        if let Some(wait) = self.refresh.wait(now) {
            ctx.request_repaint_after(wait);
        }
    }

    /// Watches the themes folder, if it is there, and the folders its links
    /// point into. What is watched already stays so.
    fn watch_themes(&mut self, ctx: &egui::Context) {
        let started = |folder: &Path| {
            let ctx = ctx.clone();
            let mut watcher = Watcher::new(move || ctx.request_repaint());
            watcher.watch(folder, &[]);
            watcher
        };
        match ui::user_themes::folder().filter(|folder| folder.is_dir()) {
            // Again for one watched: it may have been gone when its watch began.
            Some(folder) => self.themes_watcher.get_or_insert_with(|| started(&folder)).watch(&folder, &[]),
            None => self.themes_watcher = None,
        }
        let linked = ui::user_themes::linked_folders();
        self.theme_link_watchers.retain(|(folder, _)| linked.contains(folder));
        for folder in linked {
            match self.theme_link_watchers.iter_mut().find(|(watched, _)| *watched == folder) {
                Some((_, watcher)) => watcher.watch(&folder, &[]),
                None => {
                    let watcher = started(&folder);
                    self.theme_link_watchers.push((folder, watcher));
                }
            }
        }
    }

    /// Reads the themes again and gives the window the colors they have now.
    fn reload_themes(&mut self, ctx: &egui::Context) {
        ui::user_themes::reload();
        // The scheme sets the corners and the cursor blink again: it goes first.
        self.schemes.apply(ctx);
        self.appearance.apply(ctx);
    }

    /// Shows a theme file's new colors a moment after it is saved.
    fn reload_themes_if_changed(&mut self, ctx: &egui::Context) {
        let now = Instant::now();
        let mut changed = false;
        // `false` when the folder itself may be gone or made anew: its watch went with it.
        let mut holds = |watcher: &Watcher| {
            let news = watcher.take_news();
            changed |= news.is_some();
            news != Some(News::All)
        };
        self.themes_watcher = self.themes_watcher.take().filter(&mut holds);
        self.theme_link_watchers.retain(|(_, watcher)| holds(watcher));
        if changed {
            self.themes_due.get_or_insert(now + REFRESH_DELAY);
        }
        let Some(due) = self.themes_due else { return };
        if now < due {
            ctx.request_repaint_after(due - now);
            return;
        }
        self.themes_due = None;
        // First, so what is saved while the files are read is news again.
        self.watch_themes(ctx);
        self.reload_themes(ctx);
    }

    /// Opens the folder Options asked for in a new tab, with its file (a new
    /// theme, the shortcuts) selected.
    fn open_requested_folder(&mut self, ctx: &egui::Context, request: ui::options::FolderRequest) {
        // It may have just been made.
        self.watch_themes(ctx);
        let select = request.file.as_deref().and_then(file_name);
        self.new_tab_selecting(ctx, request.folder, select);
    }

    /// Where an arrow key lands in a view laid out in lines: in Icons, Up and
    /// Down cross the rows and Left and Right walk the cards; in List, Up and
    /// Down walk the column and Left and Right cross the columns. `None` in Details.
    fn grid_target(&self, action: Action) -> Option<usize> {
        let shape = self.grid?;
        let last = self.tab.view.rows.len().checked_sub(1)?;
        let cur = self.tab.view.selected.unwrap_or(0).min(last);
        let rows_are_lines = self.tab.view_size.layout() == ui::view_size::Layout::Icons;
        let (down, side) = match action {
            Action::Extend(isize::MIN) => return Some(0),
            Action::Extend(isize::MAX) => return Some(last),
            Action::Move(n) | Action::Extend(n) => (n, 0),
            Action::Side(n) | Action::ExtendSide(n) => (0, n),
            _ => return None,
        };
        let (across, along) = if rows_are_lines { (down, side) } else { (side, down) };
        Some(if across != 0 { shape.across(cur, across) } else { shape.along(cur, along) })
    }

    /// How opaque the list is at time `now`: a view just picked (Details,
    /// Tree, List or Icons) fades in over `VIEW_FADE` on a quick
    /// switch; icons growing inside the grid are the same view and never fade.
    fn list_opacity(&mut self, now: f64) -> f32 {
        let layout = self.tab.view_size.layout();
        if layout != self.shown_layout.0 {
            self.shown_layout = (layout, now);
        }
        let done = ((now - self.shown_layout.1) / VIEW_FADE).clamp(0.0, 1.0) as f32;
        0.35 + 0.65 * done
    }

    /// Forgets what the icon grid drew: neither its size nor its cards ease
    /// from it, whatever shows next appears at once.
    fn snap_icon_animations(&mut self) {
        self.zoom.snap();
        self.slide.snap();
    }

    /// The icon growth to draw at time `now`: the tab's view size once the
    /// icons have eased to it (`None` below the grid). A change of size
    /// eases from what was drawn; entering the grid, or an animation time of
    /// 0, shows it at once. Asks for the next frame only while easing.
    fn drawn_growth(&mut self, ctx: &egui::Context, now: f64) -> Option<f32> {
        let Some(target) = self.tab.view_size.growth() else {
            self.snap_icon_animations();
            return None;
        };
        let (growth, easing) = self.zoom.drawn(target, now, zoom_time(ctx));
        if easing {
            ctx.request_repaint();
        }
        Some(growth)
    }

    /// Select Typed Item: `c` joins the prefix typed in quick succession and
    /// the cursor goes to the first name starting with it. One letter repeated
    /// walks on through the names starting with that letter, wrapping round.
    fn type_to_select(&mut self, ctx: &egui::Context, c: char) {
        let now = ctx.input(|i| i.time);
        let mut prefix = match self.typed.take() {
            Some((prefix, at)) if now - at < TYPE_SELECT_RESET => prefix,
            _ => String::new(),
        };
        let repeat = !prefix.is_empty() && prefix.chars().all(|p| p.to_lowercase().eq(c.to_lowercase()));
        prefix.push(c);
        if repeat {
            let from = self.tab.view.selected;
            self.tab.view.select_prefix(&c.to_string(), from);
        } else {
            self.tab.view.select_prefix(&prefix, None);
        }
        self.typed = Some((prefix, now));
    }

    /// Ends the filter mode once the filter it typed in is empty again
    /// (erased, or a folder change cleared it).
    fn settle_filter_mode(&mut self) {
        let typed = !self.tab.view.filter().is_empty();
        self.filter_mode = match self.filter_mode {
            Some(_) if typed => Some(true),
            Some(true) => None,
            mode => mode,
        };
    }

    /// Whether the filter bar shows the filter mode's cursor this frame;
    /// settles first, so a folder change that emptied the filter shows none.
    fn filter_mode_shown(&mut self) -> bool {
        self.settle_filter_mode();
        self.filter_mode.is_some()
    }

    fn handle_action(&mut self, ctx: &egui::Context, action: Action) {
        self.settle_filter_mode();
        match action {
            // The This PC view has drives, not entries: the keys move over those.
            Action::Move(delta) if self.on_this_pc() => self.move_drive(|at, last| match at {
                Some(at) => at.saturating_add_signed(delta).min(last),
                None if delta < 0 => last,
                None => 0,
            }),
            Action::First if self.on_this_pc() => self.move_drive(|_, _| 0),
            Action::Last if self.on_this_pc() => self.move_drive(|_, last| last),
            Action::Activate if self.on_this_pc() => {
                if let Some(path) = self.picked_drive() {
                    self.navigate(ctx, path, None);
                }
            }
            Action::Menu if self.on_this_pc() => {
                if let Some(path) = self.picked_drive() {
                    self.open_place_menu(path, ctx.content_rect().center() - egui::vec2(170.0, 120.0));
                }
            }
            // The Recycle Bin view has entries of its own: the keys move over those.
            Action::Move(delta) if self.on_recycle_bin() => self.move_recycle(|picks, rows| picks.step(rows, delta, false)),
            Action::Extend(delta) if self.on_recycle_bin() => self.move_recycle(|picks, rows| picks.step(rows, delta, true)),
            Action::First if self.on_recycle_bin() => self.move_recycle(|picks, rows| picks.edge(rows, false)),
            Action::Last if self.on_recycle_bin() => self.move_recycle(|picks, rows| picks.edge(rows, true)),
            Action::SelectAll if self.on_recycle_bin() => self.tab.recycle.select_all(&self.recycled),
            // Delete there is the only delete: the entries are in the trash already.
            Action::Trash | Action::DeleteForever if self.on_recycle_bin() => self.ask_purge(),
            Action::Menu if self.on_recycle_bin() => self.open_recycle_menu(ctx.content_rect().center() - egui::vec2(170.0, 120.0)),
            Action::Cancel if self.on_recycle_bin() && self.tab.recycle.count() > 0 => self.tab.recycle.clear(),
            Action::FocusPathBar => self.path_popup.open(),
            Action::ToggleSidebar => self.handle_menu(ctx, AppMenuEvent::ToggleSidebar),
            Action::AppMenu => ui::app_menu::toggle(ctx),
            Action::Options => self.handle_menu(ctx, AppMenuEvent::Options),
            Action::SearchTabs => self.tab_search.toggle(self.active),
            Action::Minimize => ui::caption::minimize(ctx),
            Action::ToggleMaximize => ui::caption::toggle_maximized(ctx),
            Action::ToggleHidden => self.tab.view.toggle_hidden(),
            Action::ToggleFlat => self.toggle_flat(ctx),
            // The drives or the bins are read again there, as the menu's Refresh does.
            Action::Reload if self.on_marker() => self.run_command(ctx, Command::Refresh),
            Action::Reload => {
                // F5 asks for what is on disk now: a walk running may have read
                // folders that changed since, so it is dropped and starts again.
                if !self.tab.lister.is_pending(self.tab.shown_id) {
                    self.tab.flattener = None;
                }
                self.reload_if_idle(ctx);
            }
            Action::ZoomIn => self.tab.view_size = self.tab.view_size.bigger(),
            Action::ZoomOut => self.tab.view_size = self.tab.view_size.smaller(),
            Action::ZoomReset => self.tab.view_size = ui::view_size::ViewSize::default(),
            Action::FitColumns => self.run_command(ctx, Command::FitAllColumns),
            Action::FilterMode => self.filter_mode = Some(!self.tab.view.filter().is_empty()),
            Action::Activate => self.activate_selected(ctx),
            Action::GoParent => {
                self.hold_absorbed = self.tab.view.pop_filter();
                if !self.hold_absorbed {
                    self.go_parent(ctx);
                }
            }
            // A hold that started on the filter only erases; going up takes a new press.
            Action::GoParentHeld => {
                if self.hold_absorbed {
                    self.tab.view.pop_filter();
                } else {
                    self.go_parent(ctx);
                }
            }
            Action::Side(delta) if self.tab.view_size.layout() == ui::view_size::Layout::Tree => {
                self.tab.view.tree_side(delta);
                self.read_kids(ctx);
            }
            Action::Move(_) | Action::Extend(_) | Action::Side(_) | Action::ExtendSide(_)
                if let Some(target) = self.grid_target(action) =>
            {
                if matches!(action, Action::Extend(_) | Action::ExtendSide(_)) {
                    self.tab.view.extend_to(target);
                    self.tab.view.scroll = Some(Scroll::Smooth);
                } else {
                    self.tab.view.move_to(target);
                }
            }
            Action::Move(_) | Action::First | Action::Last => self.tab.view.move_selection(action),
            Action::Extend(rows) => self.tab.view.extend_by(rows),
            Action::Side(_) | Action::ExtendSide(_) => {}
            Action::SelectAll => self.tab.view.select_all(),
            Action::Menu => {
                // Under the cursor row, or mid-window when it is scrolled out of view.
                let at = ui::file_list::cursor_row_rect(ctx)
                    .map_or_else(|| ctx.content_rect().center() - egui::vec2(170.0, 120.0), |r| r.left_bottom() + egui::vec2(24.0, 0.0));
                match self.tab.view.selected {
                    Some(row) if self.tab.view.picked_count() == 0 || self.tab.view.is_picked(row) => self.open_entry_menu(row, at),
                    Some(_) => {
                        let row = (0..self.tab.view.rows.len()).find(|&r| self.tab.view.is_picked(r)).unwrap_or(0);
                        self.open_entry_menu(row, at);
                    }
                    None => self.open_background_menu(at),
                }
            }
            // A leading Space is the preview key; after other text it is just a space.
            Action::TypeChar(' ') if self.tab.view.filter().is_empty() => {
                self.preview_open = !self.preview_open;
            }
            Action::TypeChar(c) if c == ' ' || self.filter_mode.is_some() || self.behavior.char_key == crate::behavior::CharKey::TypeInFilter => {
                self.tab.view.push_filter(c);
                self.settle_filter_mode();
            }
            Action::TypeChar(c) if self.behavior.char_key == crate::behavior::CharKey::SelectTypedItem => self.type_to_select(ctx, c),
            // Trigger Hotkey: no single-letter hotkeys exist yet.
            Action::TypeChar(_) => {}
            Action::Up => self.go_parent(ctx),
            Action::Back => self.go_history(ctx, NavKind::Back),
            Action::Forward => self.go_history(ctx, NavKind::Forward),
            Action::Trash => self.ask_trash(),
            Action::DeleteForever => self.ask_delete_forever(),
            Action::Rename => self.start_rename(),
            Action::NewFolder => self.new_folder(ctx),
            Action::Copy => self.set_clipboard(Mode::Copy),
            Action::Cut => self.set_clipboard(Mode::Move),
            Action::CopyPath => self.copy_paths(ctx),
            Action::Paste => self.paste(ctx),
            Action::Count => self.count_selected(ctx),
            Action::Properties => self.show_properties(),
            Action::ToggleBookmark => self.toggle_bookmark(self.tab.view.current.clone()),
            Action::NewTab => self.new_tab_shown(ctx),
            Action::CloseTab => self.close_tab(ctx, self.active),
            Action::ReopenTab => self.reopen_tab(ctx),
            Action::NextTab => self.select_tab(ctx, (self.active + 1) % self.tabs.len()),
            Action::PrevTab => {
                self.select_tab(ctx, (self.active + self.tabs.len() - 1) % self.tabs.len());
            }
            // Clearing a filter is the cheaper surprise than cancelling a copy.
            // A count is cheaper to lose than a copy, too.
            Action::Cancel => {
                // Picks the user cannot see are dropped too, but do not use up the press.
                let seen = self.tab.view.picked_count() > 0;
                // Leaving the filter mode is softer still: it uses up the press too.
                let left_mode = self.filter_mode.take().is_some();
                let waited = self.waiting_paste.take().is_some();
                self.hold_absorbed = self.tab.view.clear_filter() || left_mode || (self.tab.view.drop_picks() && seen) || waited;
                if !self.hold_absorbed && self.cancel_count() {
                    self.notice = Some(tr!("Calculation cancelled").into());
                    self.hold_absorbed = true;
                }
                if !self.hold_absorbed && self.cancel_flat(ctx) {
                    self.notice = Some(tr!("Listing cancelled").into());
                    self.hold_absorbed = true;
                }
                if !self.hold_absorbed {
                    // A selection not seen yet is not Lumen's cut.
                    self.take_news();
                    if self.job.is_some() {
                        self.cancel_job();
                    } else if !self.cut_paths().is_empty() {
                        // Last: a cut of Lumen's waiting to be pasted is forgotten, as in other explorers.
                        self.clipboard = None;
                        self.board.publish(Order::Clear(Whose::Lumen));
                        self.notice = Some(tr!("Cut cancelled").into());
                    } else {
                        // With nothing else to undo, the cursor keeps only its outline.
                        self.tab.view.unselect();
                    }
                }
            }
            Action::CancelHeld => {
                if !self.hold_absorbed {
                    self.cancel_job();
                }
            }
        }
    }
}

impl eframe::App for LumenApp {
    /// Runs before every `ui`, and alone while the window is minimized or
    /// covered, where egui's time stays at the last frame shown.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.path_popup.release_unused_index(ctx, self.input_time);
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        // Fonts built off the UI thread are set here, once a frame (see fonts::land).
        crate::fonts::land(ui.ctx());
        #[cfg(windows)]
        {
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            if let Ok(handle) = frame.window_handle()
                && let RawWindowHandle::Win32(win32) = handle.as_raw()
            {
                self.hwnd = Some(win32.hwnd.get());
            }
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        let _ = frame;
        let ctx = ui.ctx().clone();
        if self.behavior.reverse_scroll {
            // What every scroll area reads; the wheel events stay, so Ctrl+wheel zoom keeps its direction.
            ctx.input_mut(|i| i.smooth_scroll_delta = -i.smooth_scroll_delta);
        }
        // Each is off on a display that is not its own.
        #[cfg(target_os = "linux")]
        {
            self.wayland_clipboard.poll(frame, &ctx, &self.board);
            self.x11_clipboard.poll(frame, &ctx, &self.board);
        }
        #[cfg(windows)]
        self.windows_clipboard.poll(frame, &ctx, &self.board);
        // Before the keys, the menus and the list read the clipboard.
        self.take_news();
        // Back from the app that may have pasted it.
        if ctx.input(|i| i.events.contains(&egui::Event::WindowFocused(true))) {
            self.drop_gone_cut();
            // It may have been edited by hand meanwhile.
            if keymap::reload()
                && let Some(notice) = keymap::notice()
            {
                self.notice = Some(notice);
            }
        }
        // Files dragged over the window from another app, if any.
        #[cfg(target_os = "linux")]
        {
            // Both every frame: each starts on its own kind of display and is off on the other.
            let x11 = self.x11_dnd.poll(frame, &ctx);
            let wayland = self.wayland_dnd.poll(frame, &ctx);
            ui::dnd::set_outside(&ctx, x11.or(wayland));
        }
        #[cfg(windows)]
        ui::dnd::set_outside(&ctx, self.windows_drop.poll(&ctx, self.hwnd));
        // Before any drop target is drawn: none in the trash takes a drop.
        ui::dnd::set_trash(&ctx, self.trash.as_deref());

        if let Some(listing) = self.tab.lister.poll() {
            self.apply(listing);
        }
        self.poll_kids();
        self.read_kids(&ctx);
        self.poll_flat(&ctx);
        self.poll_reread();
        self.walk_flat(&ctx);
        if self.tab.flattener.is_some() {
            // The status island counts what the walk found so far.
            ctx.request_repaint_after(Duration::from_millis(100));
        }

        self.refresh_if_changed(&ctx);
        self.reload_themes_if_changed(&ctx);
        self.poll_recycle(&ctx);
        self.poll_count();
        #[cfg(target_os = "linux")]
        self.poll_tailscale();
        #[cfg(any(windows, target_os = "linux"))]
        if let Some(version) = self.updater.poll() {
            self.notice = Some(tr!("Lumen {0} is available. Update it from Lumen Setup.", version));
        }
        #[cfg(windows)]
        self.read_pending_menu(&ctx);

        if let Some(left) = self.expire_notice(Instant::now()) {
            ctx.request_repaint_after(left);
        }
        ui::skip_panel_borders(&ctx);
        if self.dialog.is_none() && !self.overlay_open() {
            ui::shift_tab_from_list(&ctx);
        }

        // A question takes the keyboard from a shortcut being recorded.
        if self.dialog.is_some() {
            self.options.stop_recording();
        }
        // The window's own keys (Alt+M, F11) work on every screen, a dialog or a text field included,
        // but while a shortcut is recorded they are keys like any other.
        if !self.options.recording() {
            for action in input::read_window_actions(&ctx) {
                self.handle_action(&ctx, action);
            }
        }

        // An open dialog takes the keyboard; the list must not react underneath.
        if self.setup.is_some() {
            // Setup reads its own keys when drawn; the list under it reads none.
        } else if self.dialog.is_some() {
            if let Some(answer) = input::read_confirm(&ctx) {
                self.answer_dialog(&ctx, answer);
            }
        } else if self.overlay_open() {
            // The path box, the Options window, Search Tabs, the layouts box and the menu read their own keys when drawn.
        } else if ui::toolbar::close_lock_menu_on_escape(&ctx) || ui::app_menu::close_on_escape(&ctx) || ui::folder_menu::close_on_escape(&ctx) {
            // That Escape closed the lock's menu, the app menu or the folder menu and did nothing else.
        } else {
            for action in input::read_actions(&ctx) {
                self.handle_action(&ctx, action);
            }
        }

        // After the keys: a question this raises is drawn before any key can answer it.
        if let Some(result) = self.job.as_mut().and_then(|r| r.job.poll())
            && let Some(running) = self.job.take()
        {
            self.finish_job(&ctx, running, result);
        }
        self.run_waiting_paste(&ctx);

        // The window has no system frame: its edges resize it, on every screen.
        ui::caption::resize_edges(&ctx);

        if self.setup.is_some() {
            // Its update waits for that item to end.
            #[cfg(windows)]
            self.poll_shell_run();
            self.backdrop.pause();
            self.show_setup(&ctx, ui);
            self.end_frame(&ctx);
            return;
        }

        // The scheme's moving scene, when switched on: before every panel, so behind them all.
        let scene = self.schemes.for_theme(ctx.theme()).scene().filter(|_| self.appearance.animated_backdrop);
        self.backdrop.show(ui, scene.map(|scene| (scene, self.appearance.backdrop_motion)), self.appearance.animations);

        egui::Panel::top("tabs").frame(ui::backdrop::panel_frame(&ctx, ui::caption::frame(ui.style()))).show(ui, |ui| {
            // The tab row is the window's title bar: its empty space moves the window.
            let (_, search_tabs) = ui::caption::show_with_search_tabs(ui, |ui| {
                ui.add_space(3.0);
                let labels = self.tab_labels();
                let (menu, tab) = ui.horizontal(|ui| (ui::app_menu::show(ui, self.setup_row), ui::tabs::show(ui, &labels, self.active))).inner;
                if let Some(event) = menu {
                    self.handle_menu(&ctx, event);
                }
                match tab {
                    Some(TabEvent::Select(i)) => self.select_tab(&ctx, i),
                    Some(TabEvent::Close(i)) => self.close_tab(&ctx, i),
                    Some(TabEvent::New) => self.new_tab(&ctx),
                    None => {}
                }
                ui::tabs::drop_targets(ui, &self.tab_folders());
            });
            if search_tabs {
                self.tab_search.toggle(self.active);
            }
        });

        egui::Panel::top("toolbar").frame(ui::backdrop::panel_frame(&ctx, egui::Frame::side_top_panel(ui.style()))).show(ui, |ui| {
            ui.add_space(4.0);
            let current = self.tab.view.current.clone();
            let (home, trail) = self.crumb_start();
            let nav = Nav {
                current: &current,
                home: home.as_deref(),
                trail: trail.as_deref(),
                can_back: self.tab.history.back_target().is_some(),
                can_forward: self.tab.history.forward_target().is_some(),
                bookmarked: self.bookmarks.contains(&current),
                saved_view: self.saved_view(),
                empty_trash: self.empty_trash_button(),
                folder: self.folder_state(),
            };
            if let Some(event) = ui::toolbar::show(ui, &nav) {
                self.handle_toolbar(&ctx, event);
            }
            ui.add_space(2.0);
        });

        self.show_sidebar(&ctx, ui);

        self.sync_preview(&ctx);
        if self.preview_open {
            let layout = self.appearance.inspector_layout;
            let text_size = self.appearance.inspector_font_size;
            show_preview_panel(ui, layout, |ui| match (&mut self.preview, self.tab.view.selected_entry()) {
                (Some(pane), Some(entry)) => {
                    ui::preview::show(ui, entry, self.tab.view.totals.get(&entry.path), pane, self.tab.view.filters(), self.tab.view.sort, text_size);
                }
                _ => {
                    ui.weak(tr!("Nothing selected"));
                }
            });
        }

        let list = egui::CentralPanel::default_margins().frame(ui::backdrop::panel_frame(&ctx, egui::Frame::central_panel(ui.style()))).show(ui, |ui| {
            // Room at the bottom for the floating islands, so they never hide a row.
            let room = ui::status_bar::island_room(&ctx);
            ui::status_bar::above_islands(ui, room, |ui| {
            if self.on_this_pc() {
                // The drives, read again as they change, instead of a folder's list.
                self.refresh_disks(&ctx);
                ctx.request_repaint_after(DISKS_WATCH);
                self.fit_this_pc(&ctx, ui.available_rect_before_wrap().width());
                self.snap_icon_animations();
                if let Some(event) = ui::drives_view::show(ui, &self.drives, self.tab.drive.as_deref(), self.drive_sort, &self.drive_columns) {
                    self.handle_drives(&ctx, event);
                }
                return;
            }
            if self.on_recycle_bin() {
                // The bins' entries, read when shown, instead of a folder's list.
                self.fit_recycle_bin(&ctx, ui.available_rect_before_wrap().width());
                self.snap_icon_animations();
                let look = recycle_view::Look {
                    picks: &self.tab.recycle,
                    sort: self.recycle_sort,
                    widths: &self.recycle_columns,
                    loading: self.recycle_stale || self.recycle_reader.is_running(),
                    scroll_to: self.recycle_scroll.take(),
                };
                if let Some(event) = recycle_view::show(ui, &self.recycled, &look) {
                    self.handle_recycle(&ctx, event);
                }
                return;
            }
            let scroll = self.tab.view.scroll.take();
            let cut = self.cut_paths().to_vec();
            let opacity = self.list_opacity(ctx.input(|i| i.time));
            if opacity < 1.0 {
                ui.multiply_opacity(opacity);
                ctx.request_repaint();
            }
            let tree = self.tab.view_size.layout() == ui::view_size::Layout::Tree;
            if !tree {
                // The unfolded folders belong to the Tree view alone.
                self.tab.view.fold_all();
            }
            ui::file_list::set_extensions_shown(&ctx, self.behavior.show_extensions);
            let sizes = ui::file_list::Sizes { widths: self.columns, shown: self.shown_columns, order: self.column_order, tree, overscroll: self.behavior.overscroll };
            let growth = self.drawn_growth(&ctx, ctx.input(|i| i.time));
            let lined = match (self.tab.view_size.layout(), growth) {
                (_, Some(growth)) => Some(ui::icon_grid::show(ui, &self.tab.view, &cut, growth, &mut self.slide, scroll, self.rename.as_mut(), ui::icon_grid::Art { file_icons: &self.file_icons, thumbs: &self.thumbnails }, self.behavior.overscroll)),
                (ui::view_size::Layout::List, _) => Some(ui::list_view::show(ui, &self.tab.view, &cut, scroll, self.rename.as_mut(), &self.file_icons, self.behavior.overscroll)),
                _ => None,
            };
            self.grid = lined.as_ref().map(|out| out.shape);
            let event = match lined {
                Some(out) => out.event,
                None => ui::file_list::show(ui, &self.tab.view, &cut, sizes, scroll, self.rename.as_mut(), &self.file_icons),
            };
            // After drawing: the icons the list just asked for go out this frame.
            self.file_icons.poll(&ctx);
            self.thumbnails.poll(&ctx);
            self.handle_list(&ctx, event);
            });
        });

        let filter_mode = self.filter_mode_shown();
        // Floating over the list's bottom, in the room left for them there.
        let picked = ui::status_bar::show(
            &ctx,
            list.response.rect,
            &Status {
                filter: self.tab.view.filter(),
                caret: !self.path_popup.is_open() && self.rename.is_none(),
                filter_mode,
                item_count: if self.on_this_pc() {
                    self.drives.len()
                } else if self.on_recycle_bin() {
                    self.recycled.len()
                } else {
                    self.tab.view.rows.len()
                },
                hidden_count: self.tab.view.hidden_count(),
                show_hidden: self.tab.view.show_hidden,
                loading: self.tab.lister.is_pending(self.tab.shown_id),
                last_elapsed: self.tab.view.last_elapsed,
                error: self.tab.view.error.as_deref(),
                job: self
                    .job
                    .as_ref()
                    .map(|r| {
                        let item = self.batch.as_ref().and_then(Batch::item);
                        ui::status_bar::progress_text(r.job.mode, &r.job.progress, item)
                    }),
                notice: self.notice_line().as_deref(),
                folder_count: self.tab.view.folder_count(),
                selected: self.tab.view.selected,
                picked: if self.on_recycle_bin() { self.tab.recycle.count() } else { self.tab.view.picked_count() },
                picked_size: if self.on_recycle_bin() { self.picked_recycled_size() } else { self.tab.view.picked_size() },
                counting: self.counting.as_ref().map(|c| {
                    let name = file_name(&c.path).unwrap_or_default();
                    ui::status_bar::counting_text(&name, &c.progress)
                }),
                walking: self.walking(),
                view: self.tab.view_size,
            },
        );
        if let Some(view) = picked {
            self.tab.view_size = view;
        }

        #[cfg(windows)]
        self.poll_shell_menu();
        if let Some(menu) = self.context_menu.as_mut()
            && let Some(event) = menu.show(&ctx)
        {
            self.context_menu = None;
            match event {
                MenuEvent::Run(command) => self.run_menu_command(&ctx, command),
                MenuEvent::Closed => {}
                MenuEvent::RightClickOutside(at) => {
                    self.right_click_again = Some((at, MENU_GONE_FRAMES));
                    ctx.request_repaint();
                }
            }
            // Handlers expect their menu alive until an item runs or it closes.
            #[cfg(windows)]
            {
                self.shell_menu = None;
                self.menu_basis = None;
            }
        }

        let home = fs::home_dir();
        let filters = self.tab.view.filters();
        let current = self.tab.view.current.clone();
        if let Some(event) = self.path_popup.show(&ctx, list.response.rect, &current, home.as_deref(), filters, || self.visits.scores(unix_now())) {
            self.handle_popup(&ctx, event);
        }
        // A scheme, an appearance option or a language chosen shows from now on; end_frame saves it with the other settings.
        let fonts = self.appearance.fonts.clone();
        self.options.show(&ctx, &mut self.schemes, &mut self.appearance, &mut self.behavior, &current, cfg!(windows));
        if let Some(request) = self.options.take_folder_request() {
            self.open_requested_folder(&ctx, request);
        }
        // A family chosen in Options is read off the UI thread too (not under test).
        if !cfg!(test) && self.appearance.fonts != fonts {
            crate::fonts::install_in_background(&ctx, self.appearance.fonts.clone());
        }
        self.sync_show_system();
        self.rename_for_language();
        if let Some(i) = self.tab_search.show(&ctx, &self.tab_entries(Instant::now())) {
            self.select_tab(&ctx, i);
        }
        if let Some(event) = self.layout_box.show(&ctx, self.active_layout.as_deref()) {
            self.handle_layout(&ctx, event);
        }

        // A click on another row or a scroll can take focus without ending the
        // edit above (one event per frame); an unfocused field is a cancel.
        if self.rename.as_ref().is_some_and(|e| !e.focus)
            && !ctx.memory(|m| m.has_focus(ui::file_list::rename_id()))
        {
            self.rename = None;
        }

        self.raise_parked_question();
        if let Some(dialog) = &self.dialog
            && let Some(answer) = ui::confirm::show(
                &ctx,
                &ui::confirm::Prompt {
                    title: dialog.title(),
                    message: &dialog.message(),
                    subject: dialog.subject(),
                    hint: dialog.hint(),
                    yes: dialog.yes_label(),
                    no: dialog.no_label(),
                    danger: dialog.danger(),
                },
            )
        {
            self.answer_dialog(&ctx, answer);
        }

        // A drop a target took: run as a paste into the folder it landed on.
        let dropped = ui::dnd::take_drop(&ctx);
        let took = dropped.is_some();
        if let Some(drop) = dropped {
            self.run_drop(&ctx, drop);
        }
        // A drag whose pointer went past the window's edge goes to the
        // compositor, to be dropped on another app.
        #[cfg(target_os = "linux")]
        {
            self.wayland_dnd.carry_out(&ctx);
            self.x11_dnd.carry_out(&ctx);
        }
        // On Windows, to the system (OLE), to be dropped on another app.
        #[cfg(windows)]
        crate::windows_drag::carry_out(&ctx, self.hwnd);
        // After every target: the label by the pointer while entries are dragged,
        // and what a drag from another app is told: take it, or refuse.
        let preferred = ui::dnd::finish(&ctx);
        let _ = (preferred, took);
        #[cfg(target_os = "linux")]
        {
            self.wayland_dnd.answer(preferred, took);
            self.x11_dnd.answer(preferred, took);
        }
        #[cfg(windows)]
        self.windows_drop.answer(preferred);

        self.end_frame(&ctx);
    }

    /// The release of a drag handed to the compositor, which egui never sees.
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        if let Some(time) = raw_input.time {
            self.input_time = time;
        }
        // Escape cancels a drag out before egui's widgets consume it to close a popup.
        #[cfg(target_os = "linux")]
        self.x11_dnd.escape(raw_input);
        // A drag the compositor holds ends without Lumen's pointer seeing the release.
        #[cfg(target_os = "linux")]
        if self.wayland_dnd.out_running() == Some(false) || self.x11_dnd.out_running() == Some(false) {
            ui::dnd::drag_out_ended(ctx);
        }
        // After the receiver read it, that Escape is the drag's alone: the list keeps its selection.
        ui::dnd::keep_escape_for_drag_out(ctx, raw_input);
        ui::dnd::end_hand_off(ctx, raw_input);
        self.send_right_click_again(ctx, raw_input);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        #[cfg(target_os = "linux")]
        {
            self.wayland_clipboard.stop();
            self.x11_clipboard.stop();
            self.wayland_dnd.stop();
            self.x11_dnd.stop();
        }
        #[cfg(windows)]
        {
            self.windows_clipboard.stop();
            self.windows_drop.stop();
        }
        let unsaved = self.save_settings(true);
        // Nowhere else to say it: the window is gone. An update restarts anyway.
        if cfg!(target_os = "linux")
            && let Some(why) = unsaved
        {
            eprintln!("[lumen] {why}");
        }
        #[cfg(any(windows, target_os = "linux"))]
        {
            self.updater.cancel();
            // Only now: the new window reads the session just saved.
            if let Some(binary) = self.restart.take() {
                let previous = self.updater.take_previous();
                match start_again(&binary, UPDATED) {
                    Ok(child) => *self.opened.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(NewVersion { child, binary, previous }),
                    Err(err) => go_back(&binary, previous, &err.to_string()),
                }
            }
        }
    }
}

/// How long a new version is watched: one that cannot open ends well before.
#[cfg(any(windows, target_os = "linux"))]
pub const SEEN_OPEN: Duration = Duration::from_secs(10);

/// The new version an update started, and the one it replaced.
#[cfg(any(windows, target_os = "linux"))]
pub struct NewVersion {
    child: std::process::Child,
    binary: PathBuf,
    previous: Option<crate::setup::update::Previous>,
}

/// Where a closing window leaves the new version for [`see_it_open`].
#[cfg(any(windows, target_os = "linux"))]
pub type Opened = std::sync::Arc<std::sync::Mutex<Option<NewVersion>>>;

/// After an update, with this window gone: a new version that ends badly in
/// its first seconds (no graphics, a crash) gives its place back to this one,
/// which opens again and says so. One closed by the user ends well. `time` is
/// [`SEEN_OPEN`] but in tests.
#[cfg(any(windows, target_os = "linux"))]
pub fn see_it_open(opened: &Opened, time: Duration) {
    let new = opened.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take();
    let Some(NewVersion { mut child, binary, previous }) = new else { return };
    let end = Instant::now() + time;
    while Instant::now() < end {
        match child.try_wait() {
            Ok(Some(status)) if !status.success() && !ended_from_outside(status) => return go_back(&binary, previous, &status.to_string()),
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            _ => return,
        }
    }
}

/// Whether someone ended the program, as a logout or `kill` does: no fault of
/// its own. Windows gives no way to tell.
#[cfg(any(windows, target_os = "linux"))]
fn ended_from_outside(status: std::process::ExitStatus) -> bool {
    #[cfg(target_os = "linux")]
    return std::os::unix::process::ExitStatusExt::signal(&status).is_some_and(|signal| [libc::SIGTERM, libc::SIGKILL, libc::SIGINT, libc::SIGHUP].contains(&signal));
    #[cfg(windows)]
    {
        let _ = status;
        false
    }
}

/// The new version at `binary` could not open, for `why`: starts the
/// `previous` one in its place, which tells it on the screen.
#[cfg(any(windows, target_os = "linux"))]
fn go_back(binary: &Path, previous: Option<crate::setup::update::Previous>, why: &str) {
    eprintln!("[lumen] cannot start {}: {why}", binary.display());
    let back = match previous {
        Some(previous) => previous.put_back().and_then(|()| start_again(binary, &format!("{UPDATE_FAILED}{why}")).map(drop).map_err(|err| err.to_string())),
        None => Err(why.to_owned()),
    };
    if let Err(err) = back {
        eprintln!("[lumen] the previous version is not back: {err}");
        #[cfg(windows)]
        tell_not_started(&err);
    }
}

/// Starts `binary` with `flag`, apart from this window and its terminal.
#[cfg(any(windows, target_os = "linux"))]
fn start_again(binary: &Path, flag: &str) -> std::io::Result<std::process::Child> {
    use std::process::{Command, Stdio};
    let mut command = Command::new(binary);
    command.arg(flag).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(target_os = "linux")]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    // No console of its own for a child that writes nowhere.
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut command, windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
    // An antivirus may hold a new exe for a while, and the window is already gone.
    #[cfg(windows)]
    return crate::setup::update::patiently(Duration::from_secs(10), || command.spawn());
    #[cfg(target_os = "linux")]
    {
        let mut tries = 0;
        loop {
            match command.spawn() {
                // Just written: a program starting meanwhile may still hold it open.
                Err(err) if err.kind() == std::io::ErrorKind::ExecutableFileBusy && tries < 50 => {
                    tries += 1;
                    std::thread::sleep(Duration::from_millis(10));
                }
                result => return result,
            }
        }
    }
}

/// Says that no Lumen opened again after an update, be it the new version or
/// the previous one that is installed now. The window is gone
/// and nobody sees a Windows app's stderr, so in a box of the system's.
#[cfg(windows)]
fn tell_not_started(err: &str) {
    use windows::Win32::UI::WindowsAndMessaging::{MB_ICONWARNING, MB_OK, MB_SETFOREGROUND, MessageBoxW};
    use windows::core::{HSTRING, w};
    if cfg!(test) {
        return;
    }
    let text = HSTRING::from(tr!("Lumen could not open again after the update: {0}. Open it from the Start menu.", err));
    // On its own thread: a quit message left in this one's queue would close it.
    let shown = std::thread::spawn(move || {
        // SAFETY: both texts are NUL-terminated and outlive the call; there is no owner window.
        unsafe { MessageBoxW(None, &text, w!("Lumen"), MB_OK | MB_ICONWARNING | MB_SETFOREGROUND) };
    });
    let _ = shown.join();
}

/// Frames drawn without the closed menu before what was under it takes a click:
/// egui aims a click at the widgets of the frame before it.
const MENU_GONE_FRAMES: u8 = 1;

/// How long, in seconds, a layout's size waits for a maximized window to be restored.
const UNMAXIMIZE_WAIT: f64 = 2.0;

/// How much of the screen a layout's or the last session's window too large for it takes: the system
/// does not say how much of it its own bars cover.
const SCREEN_PART: f32 = 0.9;

/// Asks for a window of `size` (unzoomed, as it is saved), no larger than the
/// screen nor smaller than the window's minimum.
fn send_window_size(ctx: &egui::Context, size: [f32; 2]) {
    let zoom = ctx.zoom_factor();
    // The monitor comes in zoomed points.
    let monitor = ctx.input(|i| i.viewport().monitor_size);
    let fit = |want: f32, screen: Option<f32>, least: f32| screen.map_or(want, |screen| if want > screen * zoom { screen * zoom * SCREEN_PART } else { want }).max(least) / zoom;
    let [least_w, least_h] = crate::config::MIN_WINDOW;
    let size = egui::vec2(fit(size[0], monitor.map(|m| m.x), least_w), fit(size[1], monitor.map(|m| m.y), least_h));
    ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(size));
}

/// Starts a background crawl of every disk for the path box's quick jump.
/// The disks and shares are read on the crawl's thread: a hung mount must
/// not freeze the window.
fn start_index(ctx: &egui::Context) -> Crawler {
    let scope = || {
        let disks = places::disks().into_iter().map(|mount| mount.path).collect();
        fs::index::scope(cfg!(windows), fs::home_dir().as_deref(), disks, places::network_mounts())
    };
    let ctx = ctx.clone();
    Crawler::start(scope, move || ctx.request_repaint())
}

/// What Lumen opens at startup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Start {
    Folder(PathBuf),
    /// The tabs of the last window closed.
    Restore,
    /// The restart after an update: those tabs, whatever Load On Startup says.
    Updated,
    /// The same after an update that could not open, and why it could not.
    UpdateFailed(String),
}

/// From the command line (without the program name): a folder argument
/// opens it; otherwise `--restore` (the desktop entry), Windows, or Linux
/// without a terminal (a double click in a file manager) restores the last
/// session, and Linux in a terminal opens the working directory.
pub fn start(args: &[String]) -> Start {
    use std::io::IsTerminal;
    let terminal = std::io::stdin().is_terminal();
    start_from(args, std::env::current_dir().ok(), fs::home_dir(), cfg!(windows), terminal)
}

fn start_from(args: &[String], cwd: Option<PathBuf>, home: Option<PathBuf>, windows: bool, terminal: bool) -> Start {
    // Only the update button passes it.
    if args.iter().any(|a| a == UPDATED) {
        return Start::Updated;
    }
    // Only an update that had to be undone passes it.
    if let Some(why) = args.iter().find_map(|a| a.strip_prefix(UPDATE_FAILED)) {
        return Start::UpdateFailed(why.to_owned());
    }
    let mut folder = args.iter().find(|a| *a != RESTORE && *a != SETUP && !a.starts_with(SELECT)).cloned();
    // The shell runs `lumen.exe "C:\"` for a drive, and \" is read as a quote,
    // not the end of the argument. No Windows name holds one: it was the \.
    if let Some(cut) = folder.as_deref().filter(|_| windows).and_then(|folder| folder.strip_suffix('"')) {
        folder = Some(format!(r"{cut}\"));
    }
    if folder.is_none() && (windows || !terminal || args.iter().any(|a| a == RESTORE)) {
        return Start::Restore;
    }
    // Windows hands a GUI app whatever working directory its launcher had
    // (often C:\Windows\System32), not one the user chose.
    Start::Folder(start_dir_from(folder, cwd, home, !windows))
}

/// The flag Lumen starts itself again with after an update.
const UPDATED: &str = "--updated";

/// The flag, before the reason, it starts the previous version with when the
/// new one could not open.
const UPDATE_FAILED: &str = "--update-failed=";

/// The flag the desktop entry passes.
const RESTORE: &str = "--restore";

/// The flag Windows' Apps & features runs to uninstall: opens Lumen Setup.
const SETUP: &str = "--setup";

/// Whether the command line asks for the Setup screen.
pub fn wants_setup(args: &[String]) -> bool {
    args.iter().any(|a| a == SETUP)
}

/// The flag that names the entry to select in the folder Lumen opens with:
/// `--select=report.pdf`. Showing a file in its folder (FileManager1) passes it.
pub const SELECT: &str = "--select=";

/// The entry the command line asks to select, if any.
pub fn selected_at_start(args: &[String]) -> Option<String> {
    args.iter().find_map(|a| a.strip_prefix(SELECT)).filter(|name| !name.is_empty()).map(str::to_owned)
}

/// This machine's Setup: `record_file` is where Install remembers its folder.
fn real_system(record_file: Option<PathBuf>) -> Option<Box<dyn crate::setup::System>> {
    #[cfg(windows)]
    let system = crate::setup::windows::Windows::from_env(record_file)?;
    #[cfg(not(windows))]
    let system = crate::setup::linux::Linux::from_env(record_file)?;
    Some(Box::new(system))
}

/// Whether Lumen opens on the Setup screen by itself: the first start of a
/// release build that is not installed (a debug build is the developer's own).
fn opens_setup_at_start(first_start: bool, origin: &crate::setup::Origin, release: bool) -> bool {
    first_start && release && matches!(origin, crate::setup::Origin::NotInstalled { .. })
}

fn start_dir_from(arg: Option<String>, cwd: Option<PathBuf>, home: Option<PathBuf>, use_cwd: bool) -> PathBuf {
    let root = || PathBuf::from("/");
    match arg {
        Some(arg) => {
            let base = cwd.or_else(|| home.clone()).unwrap_or_else(root);
            fs::resolve_input_path(&arg, &base, home.as_deref())
        }
        None if use_cwd => cwd.or(home).unwrap_or_else(root),
        None => home.or(cwd).unwrap_or_else(root),
    }
}


/// Seconds since the Unix epoch; 0 if the clock is before it.
fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests;
