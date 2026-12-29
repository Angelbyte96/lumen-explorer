//! The tabs: what each one keeps, its history, and opening, closing and switching them.

use super::*;

/// How a navigation was started, so its result updates the history correctly.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavKind {
    /// Enter, Backspace, path bar: a new step that clears the forward list.
    New,
    Back,
    Forward,
    /// The open folder changed on disk; not a step in the history.
    Refresh,
}

/// Browser-style back/forward lists. Only successful listings are recorded.
#[derive(Default)]
pub struct History {
    back: Vec<PathBuf>,
    forward: Vec<PathBuf>,
}

impl History {
    pub fn back_target(&self) -> Option<&PathBuf> {
        self.back.last()
    }

    pub fn forward_target(&self) -> Option<&PathBuf> {
        self.forward.last()
    }

    /// Updates the lists once a listing started by `kind` finishes. `to` is the
    /// folder now shown, or `None` if the listing failed.
    pub fn settle(&mut self, kind: NavKind, from: &Path, to: Option<&Path>) {
        let Some(to) = to else {
            // A folder that vanished would block Back/Forward forever: drop it.
            match kind {
                NavKind::New | NavKind::Refresh => {}
                NavKind::Back => drop(self.back.pop()),
                NavKind::Forward => drop(self.forward.pop()),
            }
            return;
        };
        if from == to {
            return;
        }
        let from = from.to_path_buf();
        match kind {
            NavKind::Refresh => {}
            NavKind::New => {
                self.back.push(from);
                self.forward.clear();
            }
            NavKind::Back => {
                self.back.pop();
                self.forward.push(from);
            }
            NavKind::Forward => {
                self.forward.pop();
                self.back.push(from);
            }
        }
    }
}

/// When going up from `current` to `target`, the child we left, so it can be
/// re-selected. `None` for any other move.
pub(super) fn came_from(current: &Path, target: &Path) -> Option<String> {
    (current.parent() == Some(target))
        .then(|| current.file_name())
        .flatten()
        .map(|n| n.to_string_lossy().into_owned())
}

/// What each tab keeps on its own: the folder on screen with its filter and
/// selection, the back/forward lists and the listing in flight.
pub struct Tab {
    pub(super) view: View,
    pub(super) lister: Lister,
    /// Reads the folders unfolded in the Tree view.
    pub(super) readers: Readers,
    /// Walks what a flattened view (Ctrl+E) lists; `None` once it landed.
    pub(super) flattener: Option<fs::flat::Flattener<FlatRows>>,
    /// The flattened view needs a walk (Ctrl+E, a reload): started next frame.
    pub(super) flat_due: bool,
    /// The folders the last walk (or re-read) listed, in the flattened view.
    pub(super) flat_folders: Vec<PathBuf>,
    /// Reads again the folders of a flattened view that changed; `None` once it landed.
    pub(super) refresher: Option<fs::flat::Refresher>,
    /// The flattened view's folders are not watched (too many, or the system
    /// refused): it does not follow changes by itself.
    pub(super) flat_refused: bool,
    /// Entry to select once the re-read lands (Lumen's own rename, new file...).
    pub(super) reread_select: Option<PathBuf>,
    /// How many operations of Lumen's own asked for a re-read of the flattened view.
    pub(super) own_ops: u64,
    /// `own_ops` when the re-read running began: one that began before the
    /// last operation may not show what it did, so it settles nothing.
    pub(super) reread_gen: u64,
    /// Id of the listing currently on screen (or the last one that failed).
    pub(super) shown_id: u64,
    /// Entry to select once the pending listing arrives, by name.
    pub(super) select_after_load: Option<String>,
    /// The same by full path, for entries that may be inside an unfolded folder.
    pub(super) select_path_after_load: Option<PathBuf>,
    /// How the pending listing was started.
    pub(super) pending_nav: NavKind,
    pub(super) history: History,
    /// The deepest folder visited on the way to the current one (Display
    /// Path Breadcrumbs), this session only; `None` until the first listing.
    pub(super) trail: Option<PathBuf>,
    /// The view slider's position in this tab.
    pub(super) view_size: ui::view_size::ViewSize,
    /// The folder whose saved view or default this tab shows, and that look
    /// as last applied or kept: a change of it goes to the folder's rule.
    pub(super) look_for: Option<(PathBuf, Look)>,
    /// Folder just created: rename it once a listing shows it selected.
    pub(super) rename_after_load: Option<PathBuf>,
    /// Error to show once the pending reload lands (a reload clears errors).
    pub(super) error_after_load: Option<String>,
    /// The drive selected in the This PC view.
    pub(super) drive: Option<PathBuf>,
    /// The entries picked in the Recycle Bin view.
    pub(super) recycle: Picks,
    /// When the tab was last on screen (Search Tabs says how long ago); not saved.
    pub(super) used: Instant,
}

impl Tab {
    /// A tab about to list `current`, shown, sorted and filtered for hidden files like `like`.
    pub(super) fn new(current: PathBuf, like: Option<&Tab>, log: bool) -> Self {
        let mut view = View { current, ..View::default() };
        if let Some(like) = like {
            view.sort = like.view.sort;
            view.show_hidden = like.view.show_hidden;
            view.show_system = like.view.show_system;
        }
        Self {
            view,
            lister: Lister::new(log),
            readers: Readers::new(),
            flattener: None,
            flat_due: false,
            flat_folders: Vec::new(),
            refresher: None,
            flat_refused: false,
            reread_select: None,
            own_ops: 0,
            reread_gen: 0,
            shown_id: 0,
            select_after_load: None,
            select_path_after_load: None,
            pending_nav: NavKind::New,
            history: History::default(),
            trail: None,
            view_size: like.map_or_else(Default::default, |like| like.view_size),
            look_for: like.and_then(|like| like.look_for.clone()),
            rename_after_load: None,
            error_after_load: None,
            drive: None,
            recycle: Picks::default(),
            used: Instant::now(),
        }
    }
}

/// How many closed tabs Ctrl+Shift+T can open again.
pub(super) const CLOSED_TABS: usize = 20;

/// What opens a closed tab again as it was. Not the [`Tab`] itself, which
/// would keep every entry of its folder in memory.
pub(super) struct ClosedTab {
    /// Its place in the bar.
    index: usize,
    kept: LayoutTab,
    /// The name of the entry selected.
    selected: Option<String>,
    sort: Sort,
    show_hidden: bool,
    view_size: ui::view_size::ViewSize,
    look_for: Option<(PathBuf, Look)>,
    history: History,
    trail: Option<PathBuf>,
}

impl ClosedTab {
    fn new(index: usize, tab: Tab) -> Self {
        let view = tab.view;
        Self {
            index,
            selected: view.selected_entry().map(|entry| entry.name.clone()),
            sort: view.sort,
            show_hidden: view.show_hidden,
            view_size: tab.view_size,
            look_for: tab.look_for,
            history: tab.history,
            trail: tab.trail,
            kept: LayoutTab { folder: view.current, filter: view.filter, flat: view.flat },
        }
    }
}

/// The saved tabs as they can open now: a folder that is gone gives way to
/// its nearest parent still there, else `home`; no tabs at all is `home`.
pub fn restore_tabs(tabs: &[PathBuf], active: usize, home: &Path) -> (Vec<PathBuf>, usize) {
    if tabs.is_empty() {
        return (vec![home.to_path_buf()], 0);
    }
    let usable = |path: &PathBuf| {
        path.ancestors()
            .find(|p| p.is_absolute() && p.is_dir())
            .map_or_else(|| home.to_path_buf(), Path::to_path_buf)
    };
    (tabs.iter().map(usable).collect(), active.min(tabs.len() - 1))
}

/// A layout's tabs as they can open now, and whether a folder gave way: the
/// rule of a restored session, but This PC and the Recycle Bin stay on Windows.
/// A replaced folder loses its search, and flattened folders that are gone go.
pub(super) fn layout_tabs(tabs: &[LayoutTab], home: &Path, windows: bool) -> (Vec<LayoutTab>, bool) {
    let mut replaced = false;
    let open = |tab: &LayoutTab| {
        let mut tab = tab.clone();
        if !(windows && places::is_marker(&tab.folder)) {
            let folder = restore_tabs(std::slice::from_ref(&tab.folder), 0, home).0.swap_remove(0);
            if folder != tab.folder {
                replaced = true;
                return LayoutTab { folder, ..LayoutTab::default() };
            }
        }
        tab.flat.retain(|root| root.is_absolute() && root.is_dir());
        tab
    };
    (tabs.iter().map(open).collect(), replaced)
}

/// The folder Ctrl+T opens, by New Tab Show: `/` on Linux and the This PC
/// view of the drives on Windows for Root; no home folder is the current one.
pub(super) fn new_tab_folder(show: NewTab, current: &Path, home: Option<PathBuf>, windows: bool) -> PathBuf {
    match show {
        NewTab::Current => current.to_path_buf(),
        NewTab::Home => home.unwrap_or_else(|| current.to_path_buf()),
        NewTab::Root if windows => places::this_pc(),
        NewTab::Root => PathBuf::from("/"),
    }
}

impl LumenApp {
    /// Titles of every tab, in bar order.
    pub(super) fn tab_labels(&self) -> Vec<String> {
        let label = |folder: &PathBuf| places::marker_label(folder).map_or_else(|| ui::tabs::tab_label(folder), str::to_owned);
        self.tab_folders().iter().map(label).collect()
    }

    /// The rows of the Search Tabs box: each tab with its shortened folder
    /// and how long before `now` it was last on screen.
    pub(super) fn tab_entries(&self, now: Instant) -> Vec<ui::tab_search::Entry> {
        let home = fs::home_dir();
        let rows = self.tabs.iter().enumerate().zip(self.tab_labels()).map(|((i, slot), label)| {
            let tab = slot.as_ref().unwrap_or(&self.tab);
            let folder = &tab.view.current;
            let path = if places::is_marker(folder) { String::new() } else { ui::tab_search::compact(folder, home.as_deref()) };
            let idle = (i != self.active).then(|| now.saturating_duration_since(tab.used));
            ui::tab_search::Entry { label, path, idle }
        });
        rows.collect()
    }

    /// The folder each tab shows (the active tab's is in `self.tab`).
    pub(super) fn tab_folders(&self) -> Vec<PathBuf> {
        self.tabs.iter().map(|slot| slot.as_ref().unwrap_or(&self.tab).view.current.clone()).collect()
    }

    /// Ctrl+T or +: opens the folder New Tab Show says in a new tab after this one.
    pub(super) fn new_tab_shown(&mut self, ctx: &egui::Context) {
        let folder = new_tab_folder(self.behavior.new_tab, &self.tab.view.current, fs::home_dir(), cfg!(windows));
        self.new_tab_at(ctx, folder);
    }

    /// Opens the current folder in a new tab after this one.
    pub(super) fn new_tab(&mut self, ctx: &egui::Context) {
        self.new_tab_at(ctx, self.tab.view.current.clone());
    }

    /// Opens `folder` in a new tab after this one.
    pub(super) fn new_tab_at(&mut self, ctx: &egui::Context, folder: PathBuf) {
        self.new_tab_selecting(ctx, folder, None);
    }

    /// Opens `folder` in a new tab after this one, with the entry named `select` selected.
    pub(super) fn new_tab_selecting(&mut self, ctx: &egui::Context, folder: PathBuf, select: Option<String>) {
        let tab = Tab::new(folder, Some(&self.tab), self.log);
        self.show_new_tab(ctx, tab, self.active + 1, select);
    }

    /// Puts `tab`, not in the bar yet, on screen as tab `index` and lists its
    /// folder, with the entry named `select` selected.
    fn show_new_tab(&mut self, ctx: &egui::Context, tab: Tab, index: usize, select: Option<String>) {
        self.leave_tab();
        let old = std::mem::replace(&mut self.tab, tab);
        self.tabs[self.active] = Some(old);
        self.active = index;
        self.tabs.insert(index, None);
        self.navigate(ctx, self.tab.view.current.clone(), select);
    }

    /// Ctrl+W or ×: closes tab `index`; the last tab stays open.
    pub(super) fn close_tab(&mut self, ctx: &egui::Context, index: usize) {
        if self.tabs.len() < 2 || index >= self.tabs.len() {
            return;
        }
        if index == self.active {
            // Show the right neighbour, or the left one when closing the last tab.
            let next = if index + 1 < self.tabs.len() { index + 1 } else { index - 1 };
            self.select_tab(ctx, next);
        }
        let closed = self.tabs.remove(index);
        if index < self.active {
            self.active -= 1;
        }
        if let Some(tab) = closed {
            if self.closed_tabs.len() == CLOSED_TABS {
                self.closed_tabs.remove(0);
            }
            self.closed_tabs.push(ClosedTab::new(index, tab));
        }
    }

    /// Ctrl+Shift+T: opens the tab closed last again, where it was in the bar.
    /// A folder that is gone gives way to the nearest one left, without its
    /// search or view, as in a layout.
    pub(super) fn reopen_tab(&mut self, ctx: &egui::Context) {
        let Some(closed) = self.closed_tabs.pop() else { return };
        let home = fs::home_dir().unwrap_or_else(|| PathBuf::from("/"));
        let (mut kept, replaced) = layout_tabs(std::slice::from_ref(&closed.kept), &home, cfg!(windows));
        let kept = kept.swap_remove(0);
        let mut tab = Tab::new(kept.folder, Some(&self.tab), self.log);
        // Set before the listing lands: one of the same folder keeps them all.
        tab.view.set_flat(kept.flat);
        tab.view.filter = kept.filter;
        tab.view.sort = closed.sort;
        tab.view.show_hidden = closed.show_hidden;
        tab.view_size = closed.view_size;
        tab.look_for = closed.look_for;
        tab.history = closed.history;
        tab.trail = closed.trail;
        self.show_new_tab(ctx, tab, closed.index.min(self.tabs.len()), closed.selected);
        if replaced {
            let name = file_name(&closed.kept.folder).unwrap_or_else(|| closed.kept.folder.display().to_string());
            self.notice = Some(tr!("“{0}” is gone: this is the nearest folder left", name));
        }
    }

    /// Puts tab `index` on screen and reloads it: its folder may have changed
    /// while it was not watched.
    pub(super) fn select_tab(&mut self, ctx: &egui::Context, index: usize) {
        if index == self.active || index >= self.tabs.len() {
            return;
        }
        let Some(tab) = self.tabs[index].take() else { return };
        self.leave_tab();
        let old = std::mem::replace(&mut self.tab, tab);
        self.tabs[self.active] = Some(old);
        self.active = index;
        self.tab.view.scroll = Some(Scroll::Instant);
        // A flattened tab's folders are watched once its reload walks them.
        self.watcher.watch(&self.tab.view.current, &[]);
        // A listing still in flight shows fresh contents anyway.
        if !self.tab.lister.is_pending(self.tab.shown_id) {
            self.navigate_as(ctx, NavKind::Refresh, self.tab.view.current.clone(), None);
        }
    }

    /// What belongs to the tab on screen and must not follow it into the background.
    pub(super) fn leave_tab(&mut self) {
        self.tab.used = Instant::now();
        self.snap_icon_animations();
        self.cancel_count();
        self.rename = None;
        self.hold_absorbed = false;
    }
}
