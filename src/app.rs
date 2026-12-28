//! Application state and the per-frame UI loop.

use std::cmp::Ordering;
use std::ffi::OsStr;
use std::collections::{HashMap, HashSet, VecDeque};
use std::ops::Range;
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

/// How the table should bring the selection into view on the next frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scroll {
    /// Short glide, for keyboard moves within the list.
    Smooth,
    /// Jump, for when the whole list changes (new folder, Ctrl+H); animating
    /// there makes rows appear to trickle in.
    Instant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SortColumn {
    #[default]
    Name,
    Type,
    Modified,
    Folders,
    Files,
    Size,
}

/// Column order of the list. Folders always stay above files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Sort {
    pub column: SortColumn,
    pub descending: bool,
}

impl Sort {
    /// A header click: the same column flips direction, another starts ascending.
    fn clicked(self, column: SortColumn) -> Self {
        Self {
            column,
            descending: column == self.column && !self.descending,
        }
    }
}

/// What is on screen. Pure data, no egui or threads, so it is unit-testable.
#[derive(Default)]
pub struct View {
    /// Folder whose entries are shown. Only changes when a listing succeeds.
    pub current: PathBuf,
    pub entries: Vec<Entry>,
    /// Indices into `entries` that pass the hidden-files and text filters, in display order.
    pub rows: Vec<usize>,
    /// A number that changes whenever `rows` are laid out again: another
    /// folder or listing, a refresh, a sort, the filter, the hidden files, a
    /// count-sort's totals. `layout_generation` hands it out, so telling one
    /// layout from another costs one comparison and never hashes the rows of a
    /// huge folder.
    layout_generation: u64,
    /// Index into `rows`; outlined only while `unselected`.
    pub selected: Option<usize>,
    /// A click on the empty space unselected everything: the cursor stays on
    /// `selected`, outlined, but nothing is selected until a click or a key.
    unselected: bool,
    pub show_hidden: bool,
    /// "Show System Files": the protected (hidden and system) entries are
    /// listed with the hidden ones. Kept like `show_hidden`, and set from the
    /// own option of the window.
    pub show_system: bool,
    /// Kept across folders, like the hidden-files toggle.
    pub sort: Sort,
    pub last_elapsed: Option<Duration>,
    pub error: Option<String>,
    /// Set when the selection changed via keyboard, so the table scrolls to it.
    pub scroll: Option<Scroll>,
    /// What was typed in the filter bar; rows must contain each of its words,
    /// in any order, ignoring case (like the Ctrl+L box). A name equal to it
    /// is listed first.
    filter: String,
    /// Folder totals computed with Alt+R, by path. Kept while the folder
    /// stays on screen, dropped when another folder is shown.
    pub totals: HashMap<PathBuf, Totals>,
    /// Entries picked with Ctrl+A, Ctrl+click or Shift, by path so a refresh,
    /// a sort or the filter does not move them (and two unfolded folders can
    /// hold the same name). Only the rows shown count.
    /// Empty: the selection is the cursor row alone.
    picks: HashSet<PathBuf>,
    /// While a Shift band is dragged: what was selected before it, kept
    /// under the rows it touches.
    band_base: Option<HashSet<PathBuf>>,
    /// Entry a Shift range starts from.
    anchor: Option<PathBuf>,
    /// The Tree view's unfolded folders.
    pub tree: Tree,
    /// What the unfolded folders hold, as the rows show it: `rows` index it
    /// after `entries`.
    kids: Vec<Entry>,
    /// How deep each row is, as `rows`; empty (all 0) outside the Tree view.
    depths: Vec<usize>,
    /// An entry inside an unfolded folder to select once that folder's read
    /// lands (a renamed child is not listed under its new name before).
    want: Option<PathBuf>,
    /// Ctrl+E: the folders whose contents are listed all the way down, with
    /// the folder's own entries (the folder itself for all of it). Empty: not flattened.
    flat: Vec<PathBuf>,
    /// What the walk of `flat` found, once it landed.
    flat_found: Vec<Entry>,
    /// Flattened, `kids` holds `entries` and `flat_found` merged: a filter, a
    /// sort or Ctrl+H lays the rows out without merging them again.
    merged: bool,
}

impl View {
    /// Applies a finished listing. On error the previous folder stays on screen.
    /// `select_name` re-selects an entry, e.g. the folder we just left with Backspace.
    /// A new folder starts unfiltered; reloading the same one keeps the filter
    /// unless it would hide `select_name` (a new folder, a renamed entry).
    #[cfg(test)]
    pub fn apply_listing(&mut self, listing: Listing, select_name: Option<&str>) {
        self.apply_listing_at(listing, select_name, None);
    }

    /// The same as `apply_listing`, that can also select an entry by its full path: one
    /// of the folder's own or one inside an unfolded folder. A path wins over
    /// a name; the filter is only cleared to show an entry of the folder itself.
    pub fn apply_listing_at(&mut self, listing: Listing, select_name: Option<&str>, select_path: Option<&Path>) {
        match listing.result {
            Ok(entries) => {
                let same_folder = listing.path == self.current;
                if !same_folder {
                    self.filter.clear();
                    self.totals.clear();
                    self.drop_picks();
                    self.unselected = false;
                    self.tree.clear();
                    self.flat.clear();
                    self.forget_found();
                }
                // Reloading with folders unfolded: the cursor stays where it was.
                let before = (same_folder && !self.tree.is_empty()).then(|| (self.selected_entry().map(|e| e.path.clone()), self.selected));
                // Spelled another way ("/a//x"), its own entries cannot be told by their paths.
                self.merged &= listing.path.as_os_str() == self.current.as_os_str();
                self.current = listing.path;
                self.entries = entries;
                if self.merged {
                    self.merge_own();
                }
                self.last_elapsed = Some(listing.elapsed);
                self.error = None;
                self.tree.prune(&self.entries);
                self.tree.refresh();
                self.rebuild_rows(None);
                let hidden_name = select_name.is_some_and(|name| self.row_of_name(name).is_none());
                let hidden_path = select_path
                    .is_some_and(|path| self.row_of_path(path).is_none() && path.parent() == Some(self.current.as_path()) && self.entries.iter().any(|e| e.path == path));
                if (hidden_name || hidden_path) && !self.filter.is_empty() {
                    self.filter.clear();
                    self.rebuild_rows(None);
                }
                self.want = select_path
                    .filter(|path| self.row_of_path(path).is_none() && path.ancestors().skip(1).any(|folder| self.tree.is_open(folder)))
                    .map(Path::to_path_buf);
                let wanted = select_path
                    .and_then(|path| self.row_of_path(path))
                    .or_else(|| select_name.and_then(|name| self.row_of_name(name)));
                let stay = before.and_then(|(path, row)| self.row_of_path(&path?).or_else(|| Some(row?.min(self.rows.len().checked_sub(1)?))));
                self.selected = wanted.or(stay).or((!self.rows.is_empty()).then_some(0));
                self.scroll = Some(Scroll::Instant);
            }
            Err(err) => self.error = Some(err.to_string()),
        }
    }

    /// Applies a listing of the folder already shown, after something changed
    /// it. Unlike a navigation it keeps the selection (the same row if the entry
    /// vanished), the filter, the error line and the scroll.
    pub fn apply_refresh(&mut self, listing: Listing) {
        let entries = match listing.result {
            Ok(entries) => entries,
            Err(err) => {
                self.error = Some(err.to_string());
                return;
            }
        };
        let keep = self.selected_entry().map(|e| e.path.clone());
        let row = self.selected;
        self.entries = entries;
        if self.merged {
            self.merge_own();
        }
        self.last_elapsed = Some(listing.elapsed);
        self.tree.prune(&self.entries);
        self.tree.refresh();
        self.rebuild_rows(None);
        let last = self.rows.len().checked_sub(1);
        self.selected = keep
            .and_then(|path| self.row_of_path(&path))
            .or_else(|| Some(row?.min(last?)));
    }

    pub fn toggle_hidden(&mut self) {
        let keep = self.selected_entry().map(|e| e.path.clone());
        self.show_hidden = !self.show_hidden;
        self.rebuild_rows(keep.as_deref());
        self.scroll = Some(Scroll::Instant);
    }

    pub fn sort_by(&mut self, column: SortColumn) {
        let keep = self.selected_entry().map(|e| e.path.clone());
        self.sort = self.sort.clicked(column);
        self.rebuild_rows(keep.as_deref());
        self.scroll = Some(Scroll::Instant);
    }

    /// Stores a finished count; a list sorted by a count column moves the row.
    pub fn set_totals(&mut self, path: PathBuf, totals: Totals) {
        self.totals.insert(path, totals);
        if matches!(self.sort.column, SortColumn::Folders | SortColumn::Files | SortColumn::Size) {
            let keep = self.selected_entry().map(|e| e.path.clone());
            self.rebuild_rows(keep.as_deref());
        }
    }

    pub fn filter(&self) -> &str {
        &self.filter
    }

    /// Adds a typed character to the filter and selects the first match.
    pub fn push_filter(&mut self, c: char) {
        self.filter.push(c);
        self.refilter(None);
    }

    /// Type-to-select: the cursor to the first row whose name starts with
    /// `prefix` (ignoring case), looking from the row after `after` and
    /// wrapping round, or from the top when `after` is `None`. The filter is
    /// left alone. `false`, and nothing moves, when no name matches.
    pub fn select_prefix(&mut self, prefix: &str, after: Option<usize>) -> bool {
        let prefix = prefix.to_lowercase();
        let count = self.rows.len();
        let start = after.map_or(0, |row| row + 1);
        let found = (0..count)
            .map(|step| (start + step) % count)
            .find(|&row| self.entry(self.rows[row]).name.to_lowercase().starts_with(&prefix));
        if let Some(row) = found {
            self.move_to(row);
        }
        found.is_some()
    }

    /// Erases the last filter character. `false` when there was none.
    pub fn pop_filter(&mut self) -> bool {
        if self.filter.pop().is_none() {
            return false;
        }
        self.refilter(None);
        true
    }

    /// Empties the filter, keeping the selected entry. `false` when it was empty.
    pub fn clear_filter(&mut self) -> bool {
        if self.filter.is_empty() {
            return false;
        }
        let keep = self.selected_entry().map(|e| e.path.clone());
        self.filter.clear();
        self.refilter(keep.as_deref());
        true
    }

    fn refilter(&mut self, keep: Option<&Path>) {
        self.rebuild_rows(keep);
        self.scroll = Some(Scroll::Instant);
    }

    pub fn move_selection(&mut self, action: Action) {
        self.unselected = false;
        self.drop_picks();
        let Some(last) = self.rows.len().checked_sub(1) else {
            self.selected = None;
            return;
        };
        let cur = self.selected.unwrap_or(0);
        self.selected = Some(match action {
            Action::Move(delta) => cur.saturating_add_signed(delta).min(last),
            Action::First => 0,
            Action::Last => last,
            _ => cur,
        });
        self.scroll = Some(Scroll::Smooth);
    }

    /// An arrow key in a view laid out in lines: the cursor to `row` alone.
    pub fn move_to(&mut self, row: usize) {
        self.unselected = false;
        self.drop_picks();
        self.selected = Some(row.min(self.rows.len().saturating_sub(1)));
        self.scroll = Some(Scroll::Smooth);
    }

    /// A plain click: this row alone.
    pub fn select_row(&mut self, row: usize) {
        self.unselected = false;
        self.drop_picks();
        self.selected = Some(row);
    }

    /// Selects the rows of `paths` still shown, unless they are the selection
    /// already. `false`, and nothing changes, when none is left.
    pub fn select_paths(&mut self, paths: &[PathBuf]) -> bool {
        if self.selection().iter().map(|e| &e.path).eq(paths) {
            return true;
        }
        let rows: Vec<usize> = paths.iter().filter_map(|path| self.row_of_path(path)).collect();
        let Some(&first) = rows.first() else { return false };
        self.select_row(first);
        if rows.len() > 1 {
            self.picks = rows.iter().map(|&row| self.entry(self.rows[row]).path.clone()).collect();
        }
        true
    }

    /// Ctrl+A: every row shown.
    /// Ctrl+A: every row of the folder the cursor is in. In the Tree view a
    /// cursor inside an unfolded folder picks what that folder holds, and one
    /// at the top picks the top rows, not the unfolded children.
    /// Flattened, every row shown.
    pub fn select_all(&mut self) {
        self.unselected = false;
        let folder = self.selected_entry().and_then(|e| e.path.parent()).unwrap_or(&self.current).to_path_buf();
        let flat = self.is_flat();
        self.picks = self
            .rows
            .iter()
            .map(|&i| &self.entry(i).path)
            .filter(|path| flat || path.parent() == Some(folder.as_path()))
            .cloned()
            .collect();
    }

    /// Ctrl+click: adds or removes `row`. The first one keeps the cursor row
    /// picked, as it was the selection until then.
    pub fn toggle_pick(&mut self, row: usize) {
        let Some(&idx) = self.rows.get(row) else { return };
        self.want = None;
        // An unselected cursor (only outlined) was not selected: it stays out.
        if self.picks.is_empty()
            && let Some(cursor) = self.selected_entry()
        {
            self.picks.insert(cursor.path.clone());
        }
        self.unselected = false;
        let path = self.entry(idx).path.clone();
        if !self.picks.remove(&path) {
            self.picks.insert(path.clone());
        }
        self.anchor = Some(path);
        self.selected = Some(row);
    }

    /// Shift+click: the rows from the anchor (the last plain or Ctrl click) to `row`.
    pub fn extend_to(&mut self, row: usize) {
        self.unselected = false;
        if row >= self.rows.len() {
            return;
        }
        self.want = None;
        let anchor = self
            .anchor
            .as_deref()
            .and_then(|path| self.row_of_path(path))
            .or(self.selected)
            .unwrap_or(row);
        self.anchor = Some(self.entry(self.rows[anchor]).path.clone());
        let (from, to) = (anchor.min(row), anchor.max(row));
        self.picks = self.rows[from..=to].iter().map(|&i| self.entry(i).path.clone()).collect();
        self.selected = Some(row);
    }

    /// Shift+arrows: moves the cursor `delta` rows, selecting the range.
    pub fn extend_by(&mut self, delta: isize) {
        let Some(last) = self.rows.len().checked_sub(1) else { return };
        let row = self.selected.unwrap_or(0).saturating_add_signed(delta).min(last);
        self.extend_to(row);
        self.scroll = Some(Scroll::Smooth);
    }

    /// A band dragged with the mouse from `start` to `end`, in row units (row
    /// `i` spans `[i, i + 1)`, so a scroll does not move the start): picks every
    /// row it touches and moves the cursor to the row at `end`. Over no row it
    /// drops the picks, like a click below the rows. With `add` (Shift held)
    /// the rows it touches join what was selected before it.
    pub fn select_band(&mut self, start: f32, end: f32, add: bool) {
        let base = self.band_base(add);
        self.unselected = false;
        let Some(last) = self.rows.len().checked_sub(1) else { return };
        let (low, high) = (start.min(end), start.max(end));
        if high < 0.0 || low >= self.rows.len() as f32 {
            self.keep_base(base);
            return;
        }
        self.want = None;
        // Saturating casts: anything above the rows is row 0.
        let row = |at: f32| (at.floor().max(0.0) as usize).min(last);
        let (from, to) = (row(low), row(high));
        let touched: Vec<PathBuf> = self.rows[from..=to].iter().map(|&i| self.entry(i).path.clone()).collect();
        self.picks = base;
        self.picks.extend(touched);
        self.anchor = Some(self.entry(self.rows[row(start)]).path.clone());
        self.selected = Some(row(end));
    }

    /// A band over the cards of a view laid out in lines: picks `cells` (rows
    /// shown) and moves the cursor to `cursor`. Over no card it drops the picks.
    /// With `add` the cards join what was selected before the band.
    pub fn select_cells(&mut self, cells: &[usize], cursor: Option<usize>, add: bool) {
        let base = self.band_base(add);
        self.unselected = false;
        let cells: Vec<usize> = cells.iter().copied().filter(|&row| row < self.rows.len()).collect();
        if cells.is_empty() {
            self.keep_base(base);
            return;
        }
        self.want = None;
        let touched: Vec<PathBuf> = cells.iter().map(|&row| self.entry(self.rows[row]).path.clone()).collect();
        self.picks = base;
        self.picks.extend(touched);
        let cursor = cursor.filter(|row| cells.contains(row)).unwrap_or(cells[cells.len() - 1]);
        self.anchor = Some(self.entry(self.rows[cells[0]]).path.clone());
        self.selected = Some(cursor);
    }

    /// The band was let go: the next Shift band starts from the selection then.
    pub fn end_band(&mut self) {
        self.band_base = None;
    }

    /// A band over nothing: what it started from, or no picks at all.
    fn keep_base(&mut self, base: HashSet<PathBuf>) {
        if base.is_empty() {
            self.drop_picks();
        } else {
            self.picks = base;
        }
    }

    /// With `add`, what the band started from (taken on its first frame):
    /// the picks, else the cursor row when it is drawn selected.
    fn band_base(&mut self, add: bool) -> HashSet<PathBuf> {
        if !add {
            self.band_base = None;
            return HashSet::new();
        }
        if self.band_base.is_none() {
            let mut base: HashSet<PathBuf> = self.picks.clone();
            if base.is_empty()
                && !self.unselected
                && let Some(&i) = self.selected.and_then(|row| self.rows.get(row))
            {
                base.insert(self.entry(i).path.clone());
            }
            self.band_base = Some(base);
        }
        self.band_base.clone().unwrap_or_default()
    }

    /// A click on the empty space or Escape: nothing is selected any more, the cursor
    /// stays where it was with a dashed outline.
    pub fn unselect(&mut self) {
        self.drop_picks();
        self.unselected = self.selected.is_some();
    }

    /// Whether `row` is drawn selected: picked, or the cursor when nothing is picked.
    pub fn is_highlighted(&self, row: usize) -> bool {
        if self.picked_count() > 0 { self.is_picked(row) } else { !self.unselected && self.selected == Some(row) }
    }

    /// Whether `row` is the unselected cursor, drawn with a dashed outline.
    pub fn is_outlined(&self, row: usize) -> bool {
        self.unselected && self.picked_count() == 0 && self.selected == Some(row)
    }

    /// Back to the cursor row alone. `false` when nothing was picked.
    pub fn drop_picks(&mut self) -> bool {
        self.anchor = None;
        self.want = None;
        !std::mem::take(&mut self.picks).is_empty()
    }

    pub fn is_picked(&self, row: usize) -> bool {
        self.rows.get(row).is_some_and(|&i| self.picks.contains(&self.entry(i).path))
    }

    /// The folders picked among the rows shown (not the cursor row alone).
    pub fn picked_folders(&self) -> Vec<PathBuf> {
        (0..self.rows.len())
            .filter(|&row| self.is_picked(row))
            .map(|row| self.entry(self.rows[row]))
            .filter(|e| e.is_dir)
            .map(|e| e.path.clone())
            .collect()
    }

    /// Picked rows shown.
    pub fn picked_count(&self) -> usize {
        (0..self.rows.len()).filter(|&row| self.is_picked(row)).count()
    }

    /// The picked rows' total size, for the status bar.
    pub fn picked_size(&self) -> PickedSize {
        let mut size = PickedSize::default();
        for row in (0..self.rows.len()).filter(|&row| self.is_picked(row)) {
            let entry = self.entry(self.rows[row]);
            let bytes = if entry.is_dir { self.totals.get(&entry.path).map(|t| t.bytes) } else { entry.size };
            match bytes {
                Some(bytes) => size.bytes += bytes,
                None if entry.is_dir => size.uncounted += 1,
                // An unreadable file: nothing to add.
                None => {}
            }
        }
        size
    }

    /// What an operation acts on, in display order: the picked rows shown, or
    /// the cursor row when none is.
    /// What the actions act on: the picked rows, or the cursor row. An entry
    /// inside a picked unfolded folder goes with that folder, so it is left
    /// out: acting on it again would fail once the folder is gone, or copy it twice.
    pub fn selection(&self) -> Vec<&Entry> {
        let picked: Vec<&Entry> = (0..self.rows.len())
            .filter(|&row| self.is_picked(row))
            .map(|row| self.entry(self.rows[row]))
            .collect();
        if picked.is_empty() {
            return self.selected_entry().into_iter().collect();
        }
        let folders: Vec<&Path> = picked.iter().filter(|e| e.is_dir).map(|e| e.path.as_path()).collect();
        picked.into_iter().filter(|e| !folders.iter().any(|f| e.path != *f && e.path.starts_with(f))).collect()
    }

    pub fn selected_entry(&self) -> Option<&Entry> {
        if self.unselected {
            return None;
        }
        self.selected
            .and_then(|i| self.rows.get(i))
            .map(|&idx| self.entry(idx))
    }

    /// Entry to select once the selection is gone: the first row left below
    /// it, or the nearest one above when none is. Rows inside a removed
    /// unfolded folder go with it.
    pub fn path_after_removal(&self) -> Option<PathBuf> {
        let removed = |row: usize| if self.picked_count() > 0 { self.is_picked(row) } else { Some(row) == self.selected };
        let removed_paths: Vec<&Path> = (0..self.rows.len()).filter(|&row| removed(row)).map(|row| self.entry(self.rows[row]).path.as_path()).collect();
        let gone = |row: usize| removed_paths.iter().any(|path| self.entry(self.rows[row]).path.starts_with(path));
        let last = (0..self.rows.len()).rfind(|&row| gone(row))?;
        let row = (last + 1..self.rows.len())
            .find(|&row| !gone(row))
            .or_else(|| (0..last).rfind(|&row| !gone(row)))?;
        Some(self.entry(self.rows[row]).path.clone())
    }

    /// The selected entry when exactly one is (rename, count).
    pub fn single(&self) -> Option<&Entry> {
        match self.selection().as_slice() {
            [one] => Some(one),
            _ => None,
        }
    }

    /// Which layout the rows on screen came from: a number that changes
    /// whenever they are laid out again -- another listing, a refresh, a sort,
    /// the filter, the hidden files, a count-sort's totals -- even when the
    /// cards and their order end up identical. The Icons view compares it and
    /// cancels a slide in progress on any change, deliberately conservative so
    /// that a slide never starts from other cards; one comparison, so it stays
    /// cheap for a folder of any size.
    pub fn layout_generation(&self) -> u64 {
        self.layout_generation
    }

    /// Folders among the rows shown.
    pub fn folder_count(&self) -> usize {
        self.rows.iter().filter(|&&i| self.entry(i).is_dir).count()
    }

    /// Hidden entries that could be shown: flattened, the ones inside too.
    /// A protected one is left out while Show System Files is off: Ctrl+H
    /// never shows it.
    pub fn hidden_count(&self) -> usize {
        let listed = if self.is_flat() { &self.kids } else { &self.entries };
        let would_show = Filters { hidden: true, system: self.show_system };
        listed.iter().filter(|e| e.hidden && would_show.allows(e.hidden, e.system)).count()
    }

    /// The hidden-files and Show System Files filters as they are now.
    pub fn filters(&self) -> Filters {
        Filters { hidden: self.show_hidden, system: self.show_system }
    }

    /// Shows the protected entries from now on (or leaves them out again),
    /// keeping the cursor on its entry.
    pub fn set_show_system(&mut self, show: bool, keep: Option<&Path>) {
        if self.show_system == show {
            return;
        }
        self.show_system = show;
        self.rebuild_rows(keep);
        self.scroll = Some(Scroll::Instant);
    }

    /// The entry a `rows` index stands for: one of the folder's own, or one
    /// of what an unfolded folder holds.
    pub fn entry(&self, index: usize) -> &Entry {
        match index.checked_sub(self.entries.len()) {
            None => &self.entries[index],
            Some(kid) => &self.kids[kid],
        }
    }

    /// Whether `path` is listed on screen, in the folder or an unfolded one.
    pub fn lists(&self, path: &Path) -> bool {
        self.entries.iter().chain(&self.kids).any(|e| e.path == path)
    }

    /// How many unfolded folders lie between `row` and the folder on screen.
    pub fn depth(&self, row: usize) -> usize {
        self.depths.get(row).copied().unwrap_or(0)
    }

    /// Whether `row` is a folder unfolded in the Tree view.
    pub fn is_open(&self, row: usize) -> bool {
        self.rows.get(row).is_some_and(|&i| self.entry(i).is_dir && self.tree.is_open(&self.entry(i).path))
    }

    /// Unfolds the folder in `row`, or folds it when it is unfolded. The
    /// cursor stays on its entry, or goes to the folder when it was inside it.
    pub fn toggle_open(&mut self, row: usize) {
        let Some(&index) = self.rows.get(row) else { return };
        let folder = self.entry(index);
        if !folder.is_dir {
            return;
        }
        let folder = folder.path.clone();
        let cursor = self.selected_entry().map(|e| e.path.clone());
        if self.tree.is_open(&folder) {
            self.tree.fold(&folder);
            self.want.take_if(|want| want.starts_with(&folder));
            self.picks.retain(|pick| !pick.starts_with(&folder) || *pick == folder);
            let keep = cursor.filter(|c| !c.starts_with(&folder) || *c == folder).unwrap_or(folder);
            self.rebuild_rows(Some(&keep));
        } else {
            self.tree.unfold(folder);
            self.rebuild_rows(cursor.as_deref());
        }
    }

    /// Right or Left in the Tree view (`delta` is 1 or -1) on the cursor row:
    /// Right unfolds a folded folder, else goes to the first child; Left folds
    /// an unfolded folder, else goes to the parent folder.
    pub fn tree_side(&mut self, delta: isize) {
        let Some(row) = self.selected.filter(|&row| row < self.rows.len()) else { return };
        let depth = self.depth(row);
        if delta > 0 && self.entry(self.rows[row]).is_dir {
            if !self.is_open(row) {
                self.toggle_open(row);
            } else if self.depth(row + 1) > depth {
                self.move_to(row + 1);
            }
        } else if delta < 0 {
            if self.is_open(row) {
                self.toggle_open(row);
            } else if let Some(parent) = (0..row).rfind(|&above| self.depth(above) < depth) {
                self.move_to(parent);
            }
        }
    }

    /// Stores what was read of an unfolded folder and shows it.
    pub fn apply_kids(&mut self, listing: Listing) {
        let listing_path = listing.path.clone();
        if !self.tree.set(&listing.path, listing.id, listing.result) {
            return;
        }
        self.tree.prune(&self.entries);
        let keep = self.selected_entry().map(|e| e.path.clone());
        let row = self.selected;
        self.rebuild_rows(None);
        let last = self.rows.len().checked_sub(1);
        self.selected = keep
            .and_then(|path| self.row_of_path(&path))
            .or_else(|| Some(row?.min(last?)));
        // The entry asked for, once its folder is read: listed now, or gone.
        if let Some(want) = self.want.take_if(|want| want.parent() == Some(listing_path.as_path()))
            && let Some(row) = self.row_of_path(&want)
        {
            self.selected = Some(row);
            self.scroll = Some(Scroll::Smooth);
        }
    }

    /// Whether the rows include what subfolders hold (Ctrl+E).
    pub fn is_flat(&self) -> bool {
        !self.flat.is_empty()
    }

    /// The folders listed all the way down; empty when not flattened.
    pub fn flat_roots(&self) -> &[PathBuf] {
        &self.flat
    }

    /// Flattens `roots`; what they hold shows once [`View::show_flat`] brings
    /// their walk. The Tree view's unfolded folders are folded.
    pub fn set_flat(&mut self, roots: Vec<PathBuf>) {
        let keep = self.selected_entry().map(|e| e.path.clone());
        self.tree.clear();
        self.want = None;
        self.flat = roots;
        self.forget_found();
        self.rebuild_rows(keep.as_deref());
    }

    /// Lists the folder alone again. The cursor goes to the folder's own
    /// entry that held it, and picks inside subfolders are dropped.
    pub fn clear_flat(&mut self) {
        if !self.is_flat() {
            return;
        }
        let current = self.current.clone();
        let keep = self
            .selected_entry()
            .and_then(|e| e.path.ancestors().find(|a| a.parent() == Some(current.as_path())).map(Path::to_path_buf));
        self.flat.clear();
        self.forget_found();
        self.picks.retain(|pick| pick.parent() == Some(current.as_path()));
        self.anchor.take_if(|anchor| anchor.parent() != Some(current.as_path()));
        self.rebuild_rows(keep.as_deref());
    }

    /// What laying out a flattened listing takes, as the view is now, so
    /// another thread can do it.
    fn flat_order(&self) -> FlatOrder {
        FlatOrder {
            generation: self.layout_generation,
            current: self.current.clone(),
            entries: self.entries.clone(),
            totals: self.totals.clone(),
            filters: self.filters(),
            filter: self.filter.clone(),
            sort: self.sort,
        }
    }

    /// Whether `rows` were laid out for the view as it is now: every change
    /// that moves a row (the sort, the filter, the hidden files) lays out anew.
    fn fits(&self, rows: &FlatRows) -> bool {
        rows.generation == self.layout_generation
    }

    /// Shows a finished walk whose `rows` fit the view ([`View::fits`]). The
    /// cursor stays on its entry, or on its row when that is not listed.
    fn show_flat(&mut self, rows: FlatRows) {
        let keep = self.selected_entry().map(|e| e.path.clone());
        let row = self.selected;
        free_aside(std::mem::replace(&mut self.flat_found, rows.walk.found));
        free_aside(std::mem::replace(&mut self.kids, rows.kids));
        self.merged = true;
        self.rows = rows.rows;
        self.depths.clear();
        self.layout_generation = self.layout_generation.wrapping_add(1);
        let last = self.rows.len().checked_sub(1);
        // With no row before the walk (a filter only subfolders match), the first.
        self.selected = keep
            .and_then(|path| self.row_of_path(&path))
            .or_else(|| Some(row?.min(last?)))
            .or((!self.rows.is_empty()).then_some(0));
    }

    /// Lays out and shows a finished walk at once; one of other roots is dropped.
    #[cfg(test)]
    pub fn apply_flat(&mut self, roots: &[PathBuf], found: Vec<Entry>) {
        if roots == self.flat.as_slice() {
            let rows = self.flat_order().lay_out(fs::flat::Walk { found, folders: Vec::new() });
            self.show_flat(rows);
        }
    }

    /// Shows what a re-read found: the folders read again hold what they
    /// held now, what a gone folder held leaves, what the folders that
    /// appeared hold comes in. `select` is an entry to land on (e.g. one
    /// just renamed); without it, or when it is not listed, the cursor stays on
    /// its entry, or on its row when that is gone.
    pub fn apply_reread(&mut self, reread: fs::flat::Reread, select: Option<&Path>) {
        let keep = self.selected_entry().map(|e| e.path.clone());
        let row = self.selected;
        let fs::flat::Reread { folders, gone, walked, .. } = reread;
        // The folder shown keeps its entries apart; the rest is what the walk found.
        let roots = self.flat.clone();
        let inside = |folder: &Path| roots.iter().any(|root| folder.starts_with(root));
        let listed: HashSet<PathBuf> = folders.iter().map(|(folder, _)| folder).filter(|folder| inside(folder)).cloned().collect();
        // A gone folder stays in the one holding it, until that one is read.
        self.flat_found.retain(|e| {
            let in_read = e.path.parent().is_some_and(|folder| listed.contains(folder));
            !in_read && !gone.iter().any(|folder| e.path != *folder && e.path.starts_with(folder))
        });
        let mut found = walked.found;
        for (folder, entries) in folders {
            match (folder == self.current, inside(&folder)) {
                (true, true) => {
                    found.extend(entries.iter().cloned());
                    self.entries = entries;
                }
                (true, false) => self.entries = entries,
                (false, _) => found.extend(entries),
            }
        }
        self.flat_found.extend(found);
        self.merged = false;
        self.rebuild_rows(None);
        let hidden = select.is_some_and(|path| {
            self.row_of_path(path).is_none() && path.parent() == Some(self.current.as_path()) && self.entries.iter().any(|e| e.path == path)
        });
        if hidden && !self.filter.is_empty() {
            self.filter.clear();
            self.rebuild_rows(None);
        }
        let last = self.rows.len().checked_sub(1);
        let landed = select.and_then(|path| self.row_of_path(path));
        self.selected = landed.or_else(|| keep.and_then(|path| self.row_of_path(&path))).or_else(|| Some(row?.min(last?)));
        if landed.is_some() {
            self.scroll = Some(Scroll::Smooth);
        }
    }

    /// Flattened, the folder an entry from a subfolder is in, relative to
    /// the one shown ("src > util"); `None` for the folder's own entries.
    pub fn relative_parent(&self, entry: &Entry) -> Option<String> {
        if !self.is_flat() {
            return None;
        }
        let rel = entry.path.parent()?.strip_prefix(&self.current).ok()?;
        let parts: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
        (!parts.is_empty()).then(|| parts.join(" > "))
    }

    /// Folds every folder (another view is shown).
    pub fn fold_all(&mut self) {
        if !self.tree.is_empty() {
            // The cursor goes to the folder row that held it, if it was inside one.
            let keep = self.selected_entry().map(|e| e.path.clone()).and_then(|path| {
                path.ancestors().find(|a| a.parent() == Some(self.current.as_path())).map(Path::to_path_buf)
            });
            self.tree.clear();
            self.want = None;
            // Picked children are hidden for good: they must not come back picked.
            let current = self.current.clone();
            self.picks.retain(|pick| pick.parent() == Some(current.as_path()));
            self.anchor.take_if(|anchor| anchor.parent() != Some(current.as_path()));
            self.rebuild_rows(keep.as_deref());
        }
    }

    fn rebuild_rows(&mut self, keep: Option<&Path>) {
        if self.is_flat() {
            // Flattened, `kids` holds every entry listed and `rows` index it.
            if !self.merged {
                let kids = flat_entries(&self.entries, &self.flat_found, &self.current);
                free_aside(std::mem::replace(&mut self.kids, kids));
                self.merged = true;
            }
            self.rows = flat_rows(self.entries.len(), &self.kids, &self.totals, self.filters(), &self.filter, self.sort);
            self.depths.clear();
        } else {
            let top = visible_rows(&self.entries, &self.totals, self.filters(), &self.filter, self.sort);
            let (rows, kids, depths) = tree_rows(&self.entries, top, &self.tree, &self.totals, self.filters(), self.sort);
            (self.rows, self.depths) = (rows, depths);
            free_aside(std::mem::replace(&mut self.kids, kids));
            self.merged = false;
        }
        // Laid out afresh: no slide crosses this rebuild, even one that ends
        // with the same cards in the same order.
        self.layout_generation = self.layout_generation.wrapping_add(1);
        self.selected = keep
            .and_then(|path| self.row_of_path(path))
            .or((!self.rows.is_empty()).then_some(0));
    }

    /// Drops what the walk found; `kids` is merged again when next needed.
    fn forget_found(&mut self) {
        free_aside(std::mem::take(&mut self.flat_found));
        self.merged = false;
    }

    /// Replaces the folder's own entries in the merged `kids` with `entries`,
    /// as listed now. What the walk found inside the subfolders did not change,
    /// nor what they inherit from it, so those stay as they are. When the
    /// folder's own are many and most of the listing, finding where each goes
    /// costs more than merging everything again, which is left to
    /// [`View::rebuild_rows`].
    fn merge_own(&mut self) {
        if self.entries.len() > MANY_OWN && self.entries.len() * 32 > self.kids.len() {
            self.merged = false;
            return;
        }
        let current = self.current.as_path();
        // A path longer than the folder, a separator and its name is from a
        // subfolder: told from the lengths, without reading millions of paths.
        let longest = current.as_os_str().len() + 1;
        let is_own = |e: &Entry| e.path.as_os_str().len() <= longest + e.name.len() && e.path.parent() == Some(current);
        let mut own = self.entries.clone();
        own.sort_by_cached_key(flat_key);
        // Where each goes: none of them ties with one from a subfolder.
        let places: Vec<usize> = own
            .iter()
            .map(|e| {
                let key = flat_key(e);
                self.kids.partition_point(|kid| flat_key(kid) < key)
            })
            .collect();
        let old = std::mem::take(&mut self.kids);
        self.kids.reserve(old.len() + own.len());
        let mut own = places.into_iter().zip(own).peekable();
        for (at, kid) in old.into_iter().enumerate() {
            while let Some((_, e)) = own.next_if(|&(place, _)| place <= at) {
                self.kids.push(e);
            }
            if !is_own(&kid) {
                self.kids.push(kid);
            }
        }
        self.kids.extend(own.map(|(_, e)| e));
    }

    /// The row of the folder's own entry called `name`.
    fn row_of_name(&self, name: &str) -> Option<usize> {
        // Flattened, every row is at depth 0: one from a subfolder can share the name.
        (0..self.rows.len()).find(|&row| {
            let entry = self.entry(self.rows[row]);
            self.depth(row) == 0 && entry.name == name && (!self.is_flat() || entry.path.parent() == Some(self.current.as_path()))
        })
    }

    fn row_of_path(&self, path: &Path) -> Option<usize> {
        self.rows.iter().position(|&i| self.entry(i).path == path)
    }
}

/// The rows of the Tree view: the `top` rows with, under each unfolded
/// folder, what it holds (sorted like the rest, hidden files left out unless
/// shown, not filtered). Returns the rows, the entries of the unfolded
/// folders that they index after `entries`, and each row's depth. With no
/// folder unfolded that is `top` alone.
fn tree_rows(
    entries: &[Entry],
    top: Vec<usize>,
    tree: &Tree,
    totals: &HashMap<PathBuf, Totals>,
    filters: Filters,
    sort: Sort,
) -> (Vec<usize>, Vec<Entry>, Vec<usize>) {
    if tree.is_empty() {
        return (top, Vec::new(), Vec::new());
    }
    let (mut rows, mut kids, mut depths) = (Vec::new(), Vec::new(), Vec::new());
    // Each folder's children follow it, depth first.
    let mut pending: Vec<(usize, usize)> = top.into_iter().rev().map(|i| (i, 0)).collect();
    while let Some((index, depth)) = pending.pop() {
        rows.push(index);
        depths.push(depth);
        let entry = if index < entries.len() { &entries[index] } else { &kids[index - entries.len()] };
        let Some(inside) = tree.read(&entry.path).filter(|_| entry.is_dir) else { continue };
        let order = visible_rows(inside, totals, filters, "", sort);
        let first = entries.len() + kids.len();
        kids.extend(order.iter().map(|&j| inside[j].clone()));
        pending.extend((0..order.len()).rev().map(|k| (first + k, depth + 1)));
    }
    (rows, kids, depths)
}

/// The folders to flatten after Ctrl+E, from those flattened now (`roots`)
/// and the folders picked: none picked, all of `current` or nothing; picked
/// ones all listed already, those taken out; else those added.
fn next_flat(roots: &[PathBuf], current: &Path, picked: &[PathBuf]) -> Vec<PathBuf> {
    let whole = roots.iter().any(|root| root == current);
    if picked.is_empty() || whole {
        return if roots.is_empty() && picked.is_empty() { vec![current.to_path_buf()] } else { Vec::new() };
    }
    let listed = |pick: &PathBuf| roots.iter().any(|root| pick.starts_with(root));
    if picked.iter().all(listed) {
        // Out with the roots holding a picked folder or held by one.
        return roots
            .iter()
            .filter(|root| !picked.iter().any(|pick| pick.starts_with(root) || root.starts_with(pick)))
            .cloned()
            .collect();
    }
    let mut next: Vec<PathBuf> = roots.to_vec();
    next.extend(picked.iter().filter(|pick| !listed(pick)).cloned());
    // A folder inside another one listed is listed with it.
    let all = next.clone();
    next.retain(|root| !all.iter().any(|other| other != root && root.starts_with(other)));
    next
}

/// What a [`View`] lays a flattened listing out with, taken from it so the
/// walk's thread can: ordering the walk of a huge folder takes seconds.
struct FlatOrder {
    /// The view's `layout_generation` it was taken at.
    generation: u64,
    current: PathBuf,
    entries: Vec<Entry>,
    totals: HashMap<PathBuf, Totals>,
    filters: Filters,
    filter: String,
    sort: Sort,
}

/// A finished walk and its rows, ready to show.
struct FlatRows {
    generation: u64,
    walk: fs::flat::Walk,
    /// Every entry listed, and the rows that index it: a [`View`]'s own.
    kids: Vec<Entry>,
    rows: Vec<usize>,
}

impl FlatOrder {
    fn lay_out(self, walk: fs::flat::Walk) -> FlatRows {
        let kids = flat_entries(&self.entries, &walk.found, &self.current);
        let rows = flat_rows(self.entries.len(), &kids, &self.totals, self.filters, &self.filter, self.sort);
        FlatRows { generation: self.generation, walk, kids, rows }
    }
}

/// The rows of a flattened view: `kids` ([`flat_entries`]) filtered and
/// sorted, indexed after the folder's `own` entries.
fn flat_rows(own: usize, kids: &[Entry], totals: &HashMap<PathBuf, Totals>, filters: Filters, filter: &str, sort: Sort) -> Vec<usize> {
    let mut rows = visible_rows(kids, totals, filters, filter, sort);
    rows.iter_mut().for_each(|row| *row += own);
    rows
}

/// Own entries up to which a listing of the folder is always put in place.
const MANY_OWN: usize = 10_000;

/// Entries from which freeing a list takes long enough to be noticed.
const FREE_ASIDE: usize = 100_000;

/// Drops `old`, on another thread when it is long: millions of entries take a
/// good part of a second.
fn free_aside(old: Vec<Entry>) {
    if old.len() >= FREE_ASIDE {
        std::thread::spawn(move || drop(old));
    }
}

/// `pass` over the indices below `len`, split over threads when there are many;
/// what each part returns, in order.
fn in_chunks<T: Send>(len: usize, pass: impl Fn(Range<usize>) -> Vec<T> + Sync) -> Vec<T> {
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    if len < SPLIT_FILTER || threads < 2 {
        return pass(0..len);
    }
    let chunk = len.div_ceil(threads);
    std::thread::scope(|scope| {
        let pass = &pass;
        let parts: Vec<_> = (0..len).step_by(chunk).map(|from| scope.spawn(move || pass(from..len.min(from + chunk)))).collect();
        parts.into_iter().flat_map(|part| part.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic))).collect()
    })
}

/// Entries from which a filter pass is split over threads.
const SPLIT_FILTER: usize = 100_000;

#[cfg(test)]
thread_local! {
    /// How many times this thread merged or ordered the entries of a listing,
    /// so a test can tell that the UI thread did not.
    static LAID_OUT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How many times this thread merged everything a flattened view lists.
    static MERGED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The entries of a flattened view: the folder's own (as listed, fresher
/// than the walk's) and what the walk found inside its subfolders, in the
/// lister's order (folders first, by name) so `visible_rows` can rely on it.
/// What a hidden folder holds is hidden with it, so Ctrl+H hides it too, and
/// what a protected (hidden and system) folder holds is protected with it,
/// so the search's Show System Files rule covers the whole subtree.
fn flat_entries(entries: &[Entry], found: &[Entry], current: &Path) -> Vec<Entry> {
    #[cfg(test)]
    {
        LAID_OUT.set(LAID_OUT.get() + 1);
        MERGED.set(MERGED.get() + 1);
    }
    // The hidden folders the walk found, and whether each is protected too:
    // looked up by path, so a walk of many thousand entries stays linear.
    let hidden_folders: HashMap<&OsStr, bool> = found.iter().filter(|e| e.is_dir && e.hidden).map(|e| (e.path.as_os_str(), e.system)).collect();
    let mut all: Vec<Entry> = entries.to_vec();
    // What each folder passes down, worked out once per folder. The entries of
    // one come together in `found`, so the last one is at hand.
    let mut known: HashMap<&OsStr, (bool, bool)> = HashMap::from([(current.as_os_str(), (false, false))]);
    let mut last: Option<(&Path, (bool, bool))> = None;
    all.extend(found.iter().filter(|e| e.path.parent() != Some(current)).map(|e| {
        let (hidden, system) = e.path.parent().map_or((false, false), |folder| match last {
            Some((at, told)) if at.as_os_str() == folder.as_os_str() => told,
            _ => {
                let told = inherited_attributes(folder, current, &hidden_folders, &mut known);
                last = Some((folder, told));
                told
            }
        });
        let mut e = e.clone();
        e.hidden |= hidden;
        e.system |= system;
        e
    }));
    all.sort_by_cached_key(flat_key);
    all
}

/// The order of a flattened view: the lister's, then by path.
fn flat_key(e: &Entry) -> (bool, String, String) {
    (!e.is_dir, e.name.to_lowercase(), e.path.to_string_lossy().to_lowercase())
}

/// Whether what `folder`, below `current`, holds is inside a hidden folder or a
/// protected one: what the folders between `current` and it pass down, as the
/// walk found them. A dot-named folder counts as hidden too, like the lister's
/// own rule, so the walk need not have listed it. Each folder's answer is kept
/// in `known`, so a deep tree is not climbed again from every folder in it.
fn inherited_attributes<'a>(
    folder: &'a Path,
    current: &Path,
    hidden_folders: &HashMap<&OsStr, bool>,
    known: &mut HashMap<&'a OsStr, (bool, bool)>,
) -> (bool, bool) {
    if !folder.starts_with(current) {
        return (false, false);
    }
    // Up to a folder already answered, then back down.
    let (mut hidden, mut system) = (false, false);
    let mut unknown = Vec::new();
    for at in folder.ancestors() {
        if let Some(&told) = known.get(at.as_os_str()) {
            (hidden, system) = told;
            break;
        }
        if at == current {
            break;
        }
        unknown.push(at);
    }
    for at in unknown.into_iter().rev() {
        hidden |= at.file_name().is_some_and(|name| crate::fs::entry::is_hidden_name(&name.to_string_lossy()));
        if let Some(&protected) = hidden_folders.get(at.as_os_str()) {
            hidden = true;
            // The system attribute alone is no reason to hide what it holds.
            system |= protected;
        }
        known.insert(at.as_os_str(), (hidden, system));
    }
    (hidden, system)
}

/// The folder every one of `paths` is in, when they all share one.
#[cfg(any(windows, test))]
fn shared_parent(paths: &[PathBuf]) -> Option<&Path> {
    let parent = paths.first()?.parent()?;
    paths.iter().all(|path| path.parent() == Some(parent)).then_some(parent)
}

/// Indices into `entries` that pass the hidden-files, the system-files and
/// the text filters, in display order. Shared by the list and the folder
/// preview.
pub fn visible_rows(
    entries: &[Entry],
    totals: &HashMap<PathBuf, Totals>,
    filters: Filters,
    filter: &str,
    sort: Sort,
) -> Vec<usize> {
    #[cfg(test)]
    LAID_OUT.set(LAID_OUT.get() + 1);
    // With no word typed every name passes and none is the one typed in full.
    let typed = !filter.trim().is_empty();
    // Each row passing, and whether its name is the one typed in full.
    let passed = in_chunks(entries.len(), |part| {
        part.filter_map(|i| {
            let e = &entries[i];
            if !filters.allows(e.hidden, e.system) || (typed && crate::ui::path_popup::word_ranges(&e.name, filter).is_none()) {
                return None;
            }
            Some((i, typed && crate::ui::path_popup::is_exact(&e.name, filter)))
        })
        .collect()
    });
    let exact: Vec<usize> = passed.iter().filter(|(_, exact)| *exact).map(|&(i, _)| i).collect();
    let mut rows: Vec<usize> = passed.into_iter().map(|(i, _)| i).collect();
    // Kinds are built once, not on every comparison, and only for the rows.
    let mut kinds: Vec<String> = Vec::new();
    if sort.column == SortColumn::Type {
        kinds.resize(entries.len(), String::new());
        rows.iter().for_each(|&i| kinds[i] = entries[i].kind());
    }
    rows.sort_by(|&a, &b| compare(entries, totals, &kinds, sort, a, b));
    // The name typed in full goes above the partial matches (a stable sort,
    // so those keep the column order).
    if !exact.is_empty() {
        rows.sort_by_key(|&i| exact.binary_search(&i).is_err());
    }
    rows
}

/// Orders two indices into `entries`. The lister already delivers entries
/// folders-first and by case-insensitive name, so the index itself is the name
/// order: it sorts the Name column and breaks ties without allocating.
fn compare(
    entries: &[Entry],
    totals: &HashMap<PathBuf, Totals>,
    kinds: &[String],
    sort: Sort,
    a: usize,
    b: usize,
) -> Ordering {
    let (ea, eb) = (&entries[a], &entries[b]);
    let counted = |e: &Entry, field: fn(&Totals) -> u64| totals.get(&e.path).map(field);
    // A counted folder's size is its contents; `None` (not counted, unreadable
    // metadata) sorts before any value.
    let size = |e: &Entry| e.size.or_else(|| counted(e, |t| t.bytes));
    let by_column = match sort.column {
        SortColumn::Name => a.cmp(&b),
        SortColumn::Type => kinds[a].cmp(&kinds[b]),
        SortColumn::Modified => ea.modified.cmp(&eb.modified),
        SortColumn::Folders => counted(ea, |t| t.folders).cmp(&counted(eb, |t| t.folders)),
        SortColumn::Files => counted(ea, |t| t.files).cmp(&counted(eb, |t| t.files)),
        SortColumn::Size => size(ea).cmp(&size(eb)),
    };
    let by_column = if sort.descending { by_column.reverse() } else { by_column };
    eb.is_dir
        .cmp(&ea.is_dir)
        .then(by_column)
        .then(a.cmp(&b))
}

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
fn came_from(current: &Path, target: &Path) -> Option<String> {
    (current.parent() == Some(target))
        .then(|| current.file_name())
        .flatten()
        .map(|n| n.to_string_lossy().into_owned())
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

/// A paste in progress and where it lands.
struct Running {
    job: Job,
    target: PathBuf,
}

/// What each tab keeps on its own: the folder on screen with its filter and
/// selection, the back/forward lists and the listing in flight.
pub struct Tab {
    view: View,
    lister: Lister,
    /// Reads the folders unfolded in the Tree view.
    readers: Readers,
    /// Walks what a flattened view (Ctrl+E) lists; `None` once it landed.
    flattener: Option<fs::flat::Flattener<FlatRows>>,
    /// The flattened view needs a walk (Ctrl+E, a reload): started next frame.
    flat_due: bool,
    /// The folders the last walk (or re-read) listed, in the flattened view.
    flat_folders: Vec<PathBuf>,
    /// Reads again the folders of a flattened view that changed; `None` once it landed.
    refresher: Option<fs::flat::Refresher>,
    /// The flattened view's folders are not watched (too many, or the system
    /// refused): it does not follow changes by itself.
    flat_refused: bool,
    /// Entry to select once the re-read lands (Lumen's own rename, new file...).
    reread_select: Option<PathBuf>,
    /// How many operations of Lumen's own asked for a re-read of the flattened view.
    own_ops: u64,
    /// `own_ops` when the re-read running began: one that began before the
    /// last operation may not show what it did, so it settles nothing.
    reread_gen: u64,
    /// Id of the listing currently on screen (or the last one that failed).
    shown_id: u64,
    /// Entry to select once the pending listing arrives, by name.
    select_after_load: Option<String>,
    /// The same by full path, for entries that may be inside an unfolded folder.
    select_path_after_load: Option<PathBuf>,
    /// How the pending listing was started.
    pending_nav: NavKind,
    history: History,
    /// The deepest folder visited on the way to the current one (Display
    /// Path Breadcrumbs), this session only; `None` until the first listing.
    trail: Option<PathBuf>,
    /// The view slider's position in this tab.
    view_size: ui::view_size::ViewSize,
    /// The folder whose saved view or default this tab shows, and that look
    /// as last applied or kept: a change of it goes to the folder's rule.
    look_for: Option<(PathBuf, Look)>,
    /// Folder just created: rename it once a listing shows it selected.
    rename_after_load: Option<PathBuf>,
    /// Error to show once the pending reload lands (a reload clears errors).
    error_after_load: Option<String>,
    /// The drive selected in the This PC view.
    drive: Option<PathBuf>,
    /// The entries picked in the Recycle Bin view.
    recycle: Picks,
    /// When the tab was last on screen (Search Tabs says how long ago); not saved.
    used: Instant,
}

impl Tab {
    /// A tab about to list `current`, shown, sorted and filtered for hidden files like `like`.
    fn new(current: PathBuf, like: Option<&Tab>, log: bool) -> Self {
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
const CLOSED_TABS: usize = 20;

/// What opens a closed tab again as it was. Not the [`Tab`] itself, which
/// would keep every entry of its folder in memory.
struct ClosedTab {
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
    /// Install is held back ([`crate::setup::INSTALL_HELD`]): Setup copies scripts.
    install_held: bool,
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
            #[cfg(target_os = "linux")]
            tailscale: crate::tailscale::Tailscale::new({
                let ctx = ctx.clone();
                move || ctx.request_repaint()
            }),
            menu_entries: Vec::new(),
            setup: None,
            system: None,
            install_held: crate::setup::INSTALL_HELD,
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
        app.saved = app.settings(true);
        app.config_path = path;
        app
    }

    /// Opens what `start` says with the saved settings: one folder, or what
    /// Load On Startup says (the last session's tabs, home, or a chosen
    /// folder); `home` stands in for folders that are gone.
    pub fn start(ctx: &egui::Context, start: Start, home: &Path, log: bool, settings: Settings) -> Self {
        let (tabs, active) = match start {
            Start::Folder(path) => (vec![path], 0),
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
        // crawl the machine or read what is installed on it.
        if !cfg!(test) {
            app.path_popup = PathPopup::with_quick_jump(Box::new(start_index));
            app.system = real_system(record_file);
            app.setup_row = app.setup_opens();
            let origin = app.system.as_deref().map(|system| system.origin());
            if origin.is_some_and(|origin| opens_setup_at_start(first_start, &origin, !cfg!(debug_assertions))) {
                app.open_setup();
            }
        }
        // The others list when they are first shown (see `select_tab`).
        app.tabs = tabs
            .iter()
            .enumerate()
            .map(|(i, path)| (i != active).then(|| Tab::new(path.clone(), Some(&app.tab), log)))
            .collect();
        app.active = active;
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
        }
    }

    /// Writes the settings when they differ from the file.
    /// Another Lumen window may have saved meanwhile: the file is read again
    /// and only what changed here is written over it.
    fn save_settings(&mut self, with_window: bool) {
        self.keep_rule();
        let Some(path) = self.config_path.clone() else { return };
        let settings = self.settings(with_window);
        // Closing always writes: the last window closed leaves its session.
        if settings == self.saved && !with_window {
            return;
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
                self.tab.view.error = Some(tr!("Cannot save settings: {0}", err));
                // The next change tries again, not every frame.
                self.saved = settings;
            }
        }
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

    /// The shell's items arrived: the menu shows, whole. When the shell
    /// failed, it shows with Lumen's own items.
    #[cfg(windows)]
    fn poll_shell_menu(&mut self) {
        if let Some(run) = &self.shell_run {
            match run.try_recv() {
                Ok(result) => {
                    self.shell_run = None;
                    if let Err(err) = result {
                        self.tab.view.error = Some(err);
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.shell_run = None,
            }
        }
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
                Ok(()) => self.notice = Some(tr!("Sent to {0}", device.name)),
                Err(err) => self.tab.view.error = Some(tr!("Cannot send to {0}: {1}", device.name, err)),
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
            Err(err) => self.tab.view.error = Some(err),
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
            Err(err) => self.tab.view.error = Some(err),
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
            self.notice = Some(tr!("Paste cancelled: press Ctrl+V again").into());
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
            self.notice = Some(tr!("Nothing to paste: Ctrl+C or Ctrl+X first").into());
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
        let error = expire(&mut self.tab.view.error, &mut self.error_shown, now);
        notice.into_iter().chain(error).min()
    }

    /// A copy or move is already running: says so in the error line.
    fn refuse_when_busy(&mut self) -> bool {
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
                self.path_popup.mark_stale();
                self.reload(ctx, None);
            }
            Dialog::DeleteLayout { name } => self.delete_layout(&name),
        }
    }

    /// Titles of every tab, in bar order.
    fn tab_labels(&self) -> Vec<String> {
        let label = |folder: &PathBuf| places::marker_label(folder).map_or_else(|| ui::tabs::tab_label(folder), str::to_owned);
        self.tab_folders().iter().map(label).collect()
    }

    /// The rows of the Search Tabs box: each tab with its shortened folder
    /// and how long before `now` it was last on screen.
    fn tab_entries(&self, now: Instant) -> Vec<ui::tab_search::Entry> {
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
    fn tab_folders(&self) -> Vec<PathBuf> {
        self.tabs.iter().map(|slot| slot.as_ref().unwrap_or(&self.tab).view.current.clone()).collect()
    }

    /// Ctrl+T or +: opens the folder New Tab Show says in a new tab after this one.
    fn new_tab_shown(&mut self, ctx: &egui::Context) {
        let folder = new_tab_folder(self.behavior.new_tab, &self.tab.view.current, fs::home_dir(), cfg!(windows));
        self.new_tab_at(ctx, folder);
    }

    /// Opens the current folder in a new tab after this one.
    fn new_tab(&mut self, ctx: &egui::Context) {
        self.new_tab_at(ctx, self.tab.view.current.clone());
    }

    /// Opens `folder` in a new tab after this one.
    fn new_tab_at(&mut self, ctx: &egui::Context, folder: PathBuf) {
        let tab = Tab::new(folder, Some(&self.tab), self.log);
        self.show_new_tab(ctx, tab, self.active + 1, None);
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
    fn close_tab(&mut self, ctx: &egui::Context, index: usize) {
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
    fn reopen_tab(&mut self, ctx: &egui::Context) {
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
    fn select_tab(&mut self, ctx: &egui::Context, index: usize) {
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
    fn leave_tab(&mut self) {
        self.tab.used = Instant::now();
        self.snap_icon_animations();
        self.cancel_count();
        self.rename = None;
        self.hold_absorbed = false;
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
            self.setup = Some(ui::setup_view::SetupScreen::open(system).held(self.install_held));
        }
    }

    /// Whether [`Self::open_setup`] would show the screen.
    fn setup_opens(&self) -> bool {
        self.system.is_some()
    }

    /// The Setup screen alone in the window, and what it asks for.
    fn show_setup(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        let Some(screen) = self.setup.as_mut() else { return };
        // No tab row here: a bare strip stands in for the title bar, so the window still moves.
        egui::Panel::top("setup_caption").frame(ui::caption::frame(ui.style())).show_separator_line(false).show(ui, |ui| ui::caption::show(ui, |ui| ui.add_space(24.0)));
        let event = egui::CentralPanel::default_margins().show(ui, |ui| screen.show(ui)).inner;
        let outcome = match (event, self.system.as_deref()) {
            (Some(event), Some(system)) => screen.handle(system, event),
            (Some(_), None) => Some(ui::setup_view::Outcome::Back),
            (None, _) => None,
        };
        if let Some(outcome) = outcome {
            self.finish_setup(ctx, outcome);
        }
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

    /// Starts the walk the flattened view is waiting for.
    fn walk_flat(&mut self, ctx: &egui::Context) {
        if !std::mem::take(&mut self.tab.flat_due) || !self.tab.view.is_flat() {
            return;
        }
        let ctx = ctx.clone();
        // The walk reads everything: a re-read running is of no use.
        self.tab.refresher = None;
        // Replacing an earlier walk drops it, which cancels it.
        let order = self.tab.view.flat_order();
        let roots = self.tab.view.flat_roots().to_vec();
        self.tab.flattener = Some(fs::flat::Flattener::start(roots, move |walk| order.lay_out(walk), move || ctx.request_repaint()));
    }

    /// "Listing subfolders… N items" while a flatten walk runs.
    fn walking(&self) -> Option<String> {
        self.tab.flattener.as_ref().map(|f| ui::status_bar::walking_text(f.found()))
    }

    /// Stops the running flatten walk; the folder is listed alone again.
    /// `false` when there was none.
    fn cancel_flat(&mut self, ctx: &egui::Context) -> bool {
        if self.tab.flattener.take().is_none() {
            return false;
        }
        self.tab.view.clear_flat();
        self.tab.flat_due = false;
        self.tab.flat_folders.clear();
        self.watcher.watch(&self.tab.view.current, &[]);
        self.reload_pending_select(ctx);
        true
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

    /// Starts reading again, in the background, the folders of a flattened
    /// view that `changed`. Only the ones the view lists count (what is in a
    /// new folder is walked with the folder holding it).
    fn start_reread(&mut self, ctx: &egui::Context, changed: &HashSet<PathBuf>, touched: &HashSet<PathBuf>) {
        let view = &self.tab.view;
        let listed: HashSet<&Path> = self.tab.flat_folders.iter().map(PathBuf::as_path).collect();
        let mut asked: HashMap<&Path, HashSet<PathBuf>> = changed
            .iter()
            .filter(|folder| **folder == view.current || listed.contains(folder.as_path()))
            .map(|folder| (folder.as_path(), HashSet::new()))
            .collect();
        // What each held: the folders of the view directly inside it.
        for folder in &self.tab.flat_folders {
            if let Some(held) = folder.parent().and_then(|up| asked.get_mut(up)) {
                held.insert(folder.clone());
            }
        }
        if asked.is_empty() {
            return;
        }
        let mut folders: Vec<(PathBuf, HashSet<PathBuf>)> = asked.into_iter().map(|(folder, held)| (folder.to_path_buf(), held)).collect();
        folders.sort_by(|a, b| a.0.cmp(&b.0));
        let (roots, current, ctx) = (view.flat_roots().to_vec(), view.current.clone(), ctx.clone());
        self.tab.reread_gen = self.tab.own_ops;
        self.tab.refresher = Some(fs::flat::Refresher::start(roots, current, folders, touched.clone(), move || ctx.request_repaint()));
    }

    /// Drops the re-read running. What it was reading is not shown yet, so
    /// its folders wait for the next one (a reload, if the view is no longer flattened).
    fn requeue_reread(&mut self) {
        if let Some(refresher) = self.tab.refresher.take() {
            let (folders, touched) = (refresher.folders().iter().cloned().collect(), refresher.touched().clone());
            self.refresh.note_news(Instant::now(), News::Folders { folders, touched });
        }
    }

    /// Shows what the re-read of a flattened view's folders found, once it is done.
    fn poll_reread(&mut self) {
        let Some((roots, current, reread)) = self.tab.refresher.as_ref().and_then(fs::flat::Refresher::poll) else { return };
        self.tab.refresher = None;
        // One that began before an operation of Lumen's own shows nothing of it.
        let own = self.tab.reread_gen >= self.tab.own_ops;
        if roots != self.tab.view.flat_roots() || current != self.tab.view.current {
            return;
        }
        // The open folder cannot be read: a reload tells why.
        if reread.gone.contains(&current) {
            self.refresh.note_news(Instant::now(), News::All);
            return;
        }
        let folders_changed = !reread.gone.is_empty() || !reread.walked.folders.is_empty();
        // A folder made anew under its name lost its watch (inotify drops it with the old one).
        if !reread.replaced.is_empty() {
            self.watcher.renew();
        }
        reread.update_folders(&mut self.tab.flat_folders);
        self.tab.view.apply_reread(reread, self.tab.reread_select.as_deref().filter(|_| own));
        // Kept until a re-read lists it (the folder it is in may be read later).
        if own && self.tab.reread_select.as_deref().is_some_and(|path| self.tab.view.lists(path)) {
            self.tab.reread_select = None;
        }
        if folders_changed {
            self.tab.flat_refused = false;
            self.watcher.watch(&current, &self.tab.flat_folders);
            self.check_refused();
        }
        if own {
            self.settle_load();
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

    /// Shows the flatten walk once it is done. Its rows come laid out: here,
    /// a huge folder would freeze the window for seconds.
    fn poll_flat(&mut self, ctx: &egui::Context) {
        // Asked before what was read is taken, so a walk that is done left none untaken.
        let done = self.tab.flattener.as_ref().and_then(fs::flat::Flattener::poll);
        // What the walk read so far is watched while it runs: a change there waits for it to land.
        if let Some(walking) = &self.tab.flattener
            && walking.roots() == self.tab.view.flat_roots()
        {
            let read = walking.take_read();
            if !read.is_empty() {
                self.watcher.watch_more(&self.tab.view.current, &read);
            }
        }
        if let Some((roots, rows)) = done {
            self.tab.flattener = None;
            if roots != self.tab.view.flat_roots() {
                return;
            }
            // The sort, the filter or the hidden files changed meanwhile: laid
            // out again there, and still a walk running until then.
            if !self.tab.view.fits(&rows) {
                let (order, ctx) = (self.tab.view.flat_order(), ctx.clone());
                let FlatRows { walk, kids, .. } = rows;
                let lay_out = move |walk| {
                    // Freeing so many entries takes a while too.
                    drop(kids);
                    order.lay_out(walk)
                };
                self.tab.flattener = Some(fs::flat::Flattener::again(roots, walk, lay_out, move || ctx.request_repaint()));
                return;
            }
            let mut rows = rows;
            self.tab.flat_folders = std::mem::take(&mut rows.walk.folders);
            self.tab.view.show_flat(rows);
            self.land_pending_select();
            self.tab.flat_refused = false;
            // A change inside a folder listed reads it again too. A walk reads
            // everything anew: folders made anew under a name are watched again.
            self.watcher.renew();
            self.watcher.watch(&self.tab.view.current, &self.tab.flat_folders);
            self.check_refused();
        }
    }

    /// Too many folders to watch, or the system refused one: the view stays
    /// as it is until F5, so a reload does not walk them all again and again.
    fn check_refused(&mut self) {
        if self.watcher.take_refused() {
            self.notice = Some(tr!("Too many folders to watch: press F5 to refresh").into());
            self.tab.flat_refused = true;
            self.refresh = RefreshTimer::default();
            self.watcher.take_changed();
        }
    }

    /// Ctrl+E: lists what the subfolders hold too, or the folder alone again.
    /// With folders picked, it lists or takes out what those hold alone.
    fn toggle_flat(&mut self, ctx: &egui::Context) {
        if self.on_marker() {
            return;
        }
        let view = &self.tab.view;
        let next = next_flat(view.flat_roots(), &view.current, &view.picked_folders());
        if next.is_empty() {
            self.tab.view.clear_flat();
            self.tab.flattener = None;
            self.tab.flat_due = false;
        } else {
            self.tab.view.set_flat(next);
            self.tab.flat_due = true;
        }
        self.requeue_reread();
        self.tab.flat_folders.clear();
        self.tab.flat_refused = false;
        // The folder alone, until the walk tells the folders it lists.
        self.watcher.watch(&self.tab.view.current, &[]);
        // Other folders listed: the walk and the re-read that follow land on the entry.
        if !self.tab.view.is_flat() {
            self.reload_pending_select(ctx);
        }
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
        self.poll_recycle(&ctx);
        self.poll_count();
        #[cfg(target_os = "linux")]
        self.poll_tailscale();
        #[cfg(windows)]
        self.read_pending_menu(&ctx);

        if let Some(left) = self.expire_notice(Instant::now()) {
            ctx.request_repaint_after(left);
        }
        ui::skip_panel_borders(&ctx);
        if self.dialog.is_none() && !self.overlay_open() {
            ui::shift_tab_from_list(&ctx);
        }

        // The window's own keys (Alt+M, F11) work on every screen, a dialog or a text field included.
        for action in input::read_window_actions(&ctx) {
            self.handle_action(&ctx, action);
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
        self.save_settings(true);
    }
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
fn layout_tabs(tabs: &[LayoutTab], home: &Path, windows: bool) -> (Vec<LayoutTab>, bool) {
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
fn new_tab_folder(show: NewTab, current: &Path, home: Option<PathBuf>, windows: bool) -> PathBuf {
    match show {
        NewTab::Current => current.to_path_buf(),
        NewTab::Home => home.unwrap_or_else(|| current.to_path_buf()),
        NewTab::Root if windows => places::this_pc(),
        NewTab::Root => PathBuf::from("/"),
    }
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
mod tests {
    use super::*;
    use crate::fs::lister::ListError;
    use crate::fs::preview::Content;
    use crate::clipboard::{Content as Clipped, Order, Whose};
    use crate::fs::watch::tests::eventually;
    use crate::ui::drives_view::DriveColumn;
    use std::path::Path;
    use std::time::Instant;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_drive_from_the_shell_opens_its_root() {
        // Windows runs `lumen.exe "C:\"`: the \" reads as a quote in the name.
        let open = |arg: &str, windows| start_from(&[arg.to_owned()], None, None, windows, false);
        assert_eq!(open("C:\"", true), open("C:\\", true));
        #[cfg(windows)]
        assert_eq!(open("C:\"", true), Start::Folder(PathBuf::from("C:\\")));
        // Elsewhere a " may be in a folder's name.
        assert_eq!(open("/mnt/12\"", false), Start::Folder(PathBuf::from("/mnt/12\"")));
    }

    #[test]
    fn the_session_is_restored_on_windows_and_with_restore_and_never_over_a_folder() {
        let cwd = Some(PathBuf::from("/srv/work"));
        let home = Some(PathBuf::from("/home/u"));
        let start = |list: &[&str], windows| start_from(&args(list), cwd.clone(), home.clone(), windows, true);
        assert_eq!(start(&[], true), Start::Restore, "Windows without a folder");
        assert_eq!(start(&["--restore"], false), Start::Restore, "the desktop entry on Linux");
        assert_eq!(start(&[], false), Start::Folder("/srv/work".into()), "a terminal on Linux");
        assert_eq!(start(&["--restore", "docs"], false), Start::Folder("/srv/work/docs".into()), "a folder opened with Lumen");
        assert_eq!(start(&["docs"], true), Start::Folder("/srv/work/docs".into()));
    }

    #[test]
    fn select_names_the_entry_to_select_and_is_never_the_folder() {
        let cwd = Some(PathBuf::from("/srv/work"));
        let home = Some(PathBuf::from("/home/u"));
        let start = |list: &[&str]| start_from(&args(list), cwd.clone(), home.clone(), false, false);
        assert_eq!(start(&["/tmp", "--select=a b.pdf"]), Start::Folder("/tmp".into()));
        assert_eq!(start(&["--select=a.pdf", "/tmp"]), Start::Folder("/tmp".into()), "in any order");
        assert_eq!(start(&["--select=a.pdf"]), Start::Restore, "alone it is no folder");
        assert_eq!(selected_at_start(&args(&["/tmp", "--select=a b.pdf"])).as_deref(), Some("a b.pdf"));
        assert_eq!(selected_at_start(&args(&["/tmp", "--select="])), None, "an empty name");
        assert_eq!(selected_at_start(&args(&["/tmp"])), None);
    }

    #[test]
    fn an_entry_to_select_at_start_is_selected_once_the_folder_lists() {
        let dir = crate::fs::ops::tests::fresh_fixture("app-select-at-start");
        std::fs::write(dir.join("a.txt"), "a").unwrap();
        std::fs::write(dir.join("report.pdf"), "r").unwrap();
        let ctx = egui::Context::default();
        let settings = Settings { config: Config::default(), path: None, error: None };
        let mut app = LumenApp::start(&ctx, Start::Folder(dir.clone()), &dir, false, settings);
        app.select_at_start("report.pdf".into());
        assert_eq!(app.tab.lister.last_requested(), Some(dir));
        land(&mut app);
        assert_eq!(app.tab.view.selected_entry().map(|e| e.name.as_str()), Some("report.pdf"));
    }

    #[test]
    fn without_a_terminal_linux_restores_the_session_unless_given_a_folder() {
        let cwd = Some(PathBuf::from("/srv/work"));
        let home = Some(PathBuf::from("/home/u"));
        let start = |list: &[&str]| start_from(&args(list), cwd.clone(), home.clone(), false, false);
        assert_eq!(start(&[]), Start::Restore, "a double click in a file manager");
        assert_eq!(start(&["--restore"]), Start::Restore);
        assert_eq!(start(&["docs"]), Start::Folder("/srv/work/docs".into()), "a folder argument still wins");
    }

    #[test]
    fn restored_tabs_fall_back_to_the_nearest_folder_left_then_home() {
        let dir = crate::fs::ops::tests::fresh_fixture("app-restore-tabs");
        std::fs::create_dir_all(dir.join("kept/inner")).unwrap();
        let home = dir.join("kept");
        let tabs = vec![dir.join("kept/inner"), dir.join("kept/gone/deeper"), PathBuf::from("relative/nowhere")];
        assert_eq!(restore_tabs(&tabs, 1, &home), (vec![dir.join("kept/inner"), dir.join("kept"), home.clone()], 1));
        assert_eq!(restore_tabs(&tabs, 9, &home).1, 2, "an active tab past the end is the last");
        assert_eq!(restore_tabs(&[], 0, &home), (vec![home.clone()], 0), "no session: home");
    }

    #[test]
    fn a_restored_session_opens_its_tabs_and_lists_the_active_one() {
        let dir = crate::fs::ops::tests::fresh_fixture("app-restore-start");
        std::fs::create_dir_all(dir.join("a")).unwrap();
        std::fs::create_dir_all(dir.join("b")).unwrap();
        let ctx = egui::Context::default();
        let config = Config { tabs: vec![dir.join("a"), dir.join("b")], active_tab: 1, ..Config::default() };
        let settings = Settings { config, path: None, error: None };
        let app = LumenApp::start(&ctx, Start::Restore, &dir, false, settings);
        assert_eq!(app.tab_labels(), ["a", "b"]);
        assert_eq!(app.active, 1);
        assert_eq!(app.tab.lister.last_requested(), Some(dir.join("b")));
        assert_eq!(app.session(), (vec![dir.join("a"), dir.join("b")], 1));
    }

    #[test]
    fn a_folder_start_ignores_the_saved_session() {
        let dir = crate::fs::ops::tests::fresh_fixture("app-restore-folder");
        let ctx = egui::Context::default();
        let config = Config { tabs: vec![dir.join("x"), dir.join("y")], active_tab: 1, ..Config::default() };
        let app = LumenApp::start(&ctx, Start::Folder(dir.clone()), &dir, false, Settings { config, path: None, error: None });
        assert_eq!(app.tabs.len(), 1);
        assert_eq!(app.tab.lister.last_requested(), Some(dir));
    }

    /// Starts from the saved session `a`, `b` (the second active) with `startup` chosen, `home` being `dir/home`.
    fn started_with(name: &str, startup: Startup, start: impl FnOnce(&Path) -> Start) -> (LumenApp, PathBuf) {
        let dir = crate::fs::ops::tests::fresh_fixture(name);
        for sub in ["a", "b", "home"] {
            std::fs::create_dir_all(dir.join(sub)).unwrap();
        }
        let ctx = egui::Context::default();
        let behavior = crate::behavior::Behavior { startup, ..Default::default() };
        let config = Config { tabs: vec![dir.join("a"), dir.join("b")], active_tab: 1, behavior, ..Config::default() };
        let settings = Settings { config, path: None, error: None };
        let app = LumenApp::start(&ctx, start(&dir), &dir.join("home"), false, settings);
        (app, dir)
    }

    #[test]
    fn load_on_startup_home_opens_one_tab_on_the_home_folder() {
        let (app, dir) = started_with("app-startup-home", Startup::Home, |_| Start::Restore);
        assert_eq!(app.session(), (vec![dir.join("home")], 0));
        assert_eq!(app.tab.lister.last_requested(), Some(dir.join("home")));
    }

    #[test]
    fn load_on_startup_folder_opens_one_tab_on_that_folder_or_its_nearest_parent() {
        let dir = crate::fs::ops::tests::fresh_fixture("app-startup-folder");
        for sub in ["a", "b", "home"] {
            std::fs::create_dir_all(dir.join(sub)).unwrap();
        }
        std::fs::write(dir.join("file"), "x").unwrap();
        let ctx = egui::Context::default();
        let started = |folder: PathBuf| {
            let behavior = crate::behavior::Behavior { startup: Startup::Folder(folder), ..Default::default() };
            let config = Config { tabs: vec![dir.join("a")], behavior, ..Config::default() };
            LumenApp::start(&ctx, Start::Restore, &dir.join("home"), false, Settings { config, path: None, error: None })
        };
        let app = started(dir.join("b"));
        assert_eq!(app.session(), (vec![dir.join("b")], 0));
        assert_eq!(app.tab.lister.last_requested(), Some(dir.join("b")));
        assert_eq!(started(dir.join("b/gone/deeper")).session().0, vec![dir.join("b")], "a folder that is gone: its nearest parent");
        assert_eq!(started(dir.join("file")).session().0, vec![dir.clone()], "a file is no folder: the one it is in");
        assert_eq!(started(PathBuf::from("relative/nowhere")).session().0, vec![dir.join("home")], "nothing there: home");
    }

    #[test]
    fn load_on_startup_last_session_is_the_default_and_a_folder_start_ignores_every_mode() {
        let (app, dir) = started_with("app-startup-last", Startup::LastSession, |_| Start::Restore);
        assert_eq!(app.session(), (vec![dir.join("a"), dir.join("b")], 1));
        for startup in [Startup::LastSession, Startup::Home, Startup::Folder(PathBuf::from("/"))] {
            let (app, dir) = started_with("app-startup-arg", startup, |dir| Start::Folder(dir.join("a")));
            assert_eq!(app.session(), (vec![dir.join("a")], 0));
        }
    }

    #[test]
    fn new_tab_show_home_and_root_open_there_and_current_is_today() {
        let (ctx, mut app, dir) = app_in("app-newtab-show");
        app.behavior.new_tab = NewTab::Home;
        app.handle_action(&ctx, Action::NewTab);
        assert_eq!(app.tab.lister.last_requested(), Some(fs::home_dir().unwrap_or_else(|| dir.clone())));
        app.behavior.new_tab = NewTab::Root;
        app.handle_action(&ctx, Action::NewTab);
        assert_eq!((app.tabs.len(), app.active), (3, 2));
        assert_eq!(app.tab.lister.last_requested(), Some(PathBuf::from(if cfg!(windows) { places::THIS_PC } else { "/" })));
        app.behavior.new_tab = NewTab::Current;
        app.handle_action(&ctx, Action::NewTab);
        assert_eq!(app.tab.lister.last_requested(), Some(app.tabs[2].as_ref().unwrap().view.current.clone()), "the folder it was opened from");
    }

    #[test]
    fn new_tab_show_leaves_the_commands_that_open_a_given_place_alone() {
        let (ctx, mut app, dir) = app_in("app-newtab-place");
        app.behavior.new_tab = NewTab::Root;
        app.run_command(&ctx, Command::OpenPlaceInNewTab(dir.join("sub")));
        assert_eq!(app.tab.lister.last_requested(), Some(dir.join("sub")));
        assert_eq!(app.tabs.len(), 2);
    }

    #[test]
    fn new_tab_folder_picks_home_the_root_or_the_drives() {
        let (current, home) = (Path::new("/srv/work"), Some(PathBuf::from("/home/u")));
        let show = |show, home: Option<PathBuf>, windows| new_tab_folder(show, current, home, windows);
        assert_eq!(show(NewTab::Current, home.clone(), false), current);
        assert_eq!(show(NewTab::Home, home.clone(), false), PathBuf::from("/home/u"));
        assert_eq!(show(NewTab::Home, None, false), current, "no home: the current folder");
        assert_eq!(show(NewTab::Root, home.clone(), false), PathBuf::from("/"));
        assert_eq!(show(NewTab::Root, home, true), places::this_pc(), "the drives on Windows");
    }

    #[test]
    fn closing_saves_this_windows_tabs_over_any_other_windows() {
        let (ctx, mut app, dir) = app_in("app-session-save");
        let path = dir.join("config");
        app.config_path = Some(path.clone());
        app.saved = app.settings(true);
        app.handle_action(&ctx, Action::NewTab);
        land(&mut app);
        app.navigate(&ctx, dir.join("sub"), None);
        land(&mut app);
        app.save_settings(false);
        assert!(!std::fs::read_to_string(&path).unwrap_or_default().contains("tab ="), "not while running");
        // Another window closed meanwhile and saved its own session.
        std::fs::write(&path, "tab = /elsewhere\nactive_tab = 0\n").unwrap();
        app.save_settings(true);
        let saved = Config::load(&path).unwrap();
        assert_eq!((saved.tabs, saved.active_tab), (vec![dir.clone(), dir.join("sub")], 1), "the last window closed wins");
        // Even with nothing changed since the start.
        std::fs::write(&path, "tab = /elsewhere\n").unwrap();
        app.save_settings(true);
        assert_eq!(Config::load(&path).unwrap().tabs, [dir.clone(), dir.join("sub")]);
    }

    #[test]
    fn without_an_argument_windows_starts_in_home_and_linux_where_it_was_launched() {
        let cwd = Some(PathBuf::from("/srv/work"));
        let home = Some(PathBuf::from("/home/u"));
        assert_eq!(start_dir_from(None, cwd.clone(), home.clone(), true), PathBuf::from("/srv/work"));
        assert_eq!(start_dir_from(None, cwd.clone(), home.clone(), false), PathBuf::from("/home/u"));
        // Each falls back on the other, then on the root.
        assert_eq!(start_dir_from(None, None, home.clone(), true), PathBuf::from("/home/u"));
        assert_eq!(start_dir_from(None, cwd.clone(), None, false), PathBuf::from("/srv/work"));
        assert_eq!(start_dir_from(None, None, None, false), PathBuf::from("/"));
    }

    #[test]
    fn a_folder_argument_is_resolved_against_the_working_directory() {
        let cwd = Some(PathBuf::from("/srv/work"));
        let home = Some(PathBuf::from("/home/u"));
        for use_cwd in [true, false] {
            let got = start_dir_from(Some("docs".into()), cwd.clone(), home.clone(), use_cwd);
            assert_eq!(got, Path::new("/srv/work").join("docs"));
        }
    }

    #[test]
    fn cut_and_paste_into_the_same_folder_says_why_nothing_happened() {
        let dir = crate::fs::ops::tests::fresh_fixture("app-paste-same");
        std::fs::write(dir.join("a.txt"), "A").unwrap();
        let ctx = egui::Context::default();
        let mut app = LumenApp::new(&ctx, dir.clone(), false);
        app.clipboard = Some(Clip { paths: vec![dir.join("a.txt")], mode: Mode::Move });
        app.paste(&ctx);
        assert_eq!(app.notice.as_deref(), Some("“a.txt” is already in this folder"));
        assert!(app.job.is_none());
        assert!(app.clipboard.is_some(), "still cut, ready to paste elsewhere");
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "A");
    }

    /// An app showing `dir` with `a.txt`, `b.txt` and a `sub` folder, listed synchronously.
    /// Waits for the startup listing `LumenApp::new` asked for and drops it:
    /// the fixtures apply the folder themselves, and left in flight it would
    /// land in a later frame as a new navigation, moving the cursor to the
    /// first row (a flaky selection in whichever test frame it hit).
    fn drop_startup_listing(app: &LumenApp) {
        for _ in 0..5_000 {
            if app.tab.lister.poll().is_some() {
                return;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        panic!("the startup listing never came");
    }

    fn app_in(name: &str) -> (egui::Context, LumenApp, PathBuf) {
        let dir = crate::fs::ops::tests::fresh_fixture(name);
        std::fs::write(dir.join("a.txt"), "A").unwrap();
        std::fs::write(dir.join("b.txt"), "B").unwrap();
        std::fs::create_dir(dir.join("sub")).unwrap();
        let ctx = egui::Context::default();
        let mut app = LumenApp::new(&ctx, dir.clone(), false);
        let entries = fs::lister::read_entries(&dir).unwrap();
        let listing = Listing { id: 0, path: dir.clone(), result: Ok(entries), elapsed: Duration::ZERO };
        app.tab.view.apply_listing(listing, None);
        // As if the startup listing had landed: nothing is in flight, and
        // the folder shows the default look.
        app.tab.shown_id = app.tab.lister.latest_id();
        drop_startup_listing(&app);
        app.tab.look_for = Some((dir.clone(), Look::default()));
        (ctx, app, dir)
    }

    #[test]
    fn the_folder_menu_rows_do_what_their_shortcuts_do_and_show_the_state() {
        use ui::toolbar::{FolderMenuEvent, FolderState};
        let (ctx, mut app, dir) = app_in("app-folder-menu");
        std::fs::write(dir.join(".hidden"), "H").unwrap();
        assert_eq!(app.folder_state(), FolderState { subfolders: Some(false), preview: false, hidden: false, extensions: true, system: false, can_close_tab: false, here: true });
        app.handle_toolbar(&ctx, ToolbarEvent::Folder(FolderMenuEvent::ToggleExtensions));
        assert!(!app.behavior.show_extensions && !app.folder_state().extensions, "File Extensions, as Show File Extension in Options");
        assert!(app.settings(true).to_text().contains("show_file_extension = false"), "and saved like it");
        app.handle_toolbar(&ctx, ToolbarEvent::Folder(FolderMenuEvent::ToggleExtensions));
        assert!(app.behavior.show_extensions, "the same row shows them again");
        app.handle_toolbar(&ctx, ToolbarEvent::Folder(FolderMenuEvent::ToggleSystem));
        assert!(app.behavior.show_system && app.folder_state().system, "System Files, as Show System Files in Options");
        assert!(app.tab.view.show_system, "the list lists them from now on");
        assert!(app.settings(true).to_text().contains("show_system_files = true"), "and saved like it");
        app.handle_toolbar(&ctx, ToolbarEvent::Folder(FolderMenuEvent::ToggleSystem));
        assert!(!app.behavior.show_system && !app.tab.view.show_system, "the same row hides them again");
        app.handle_toolbar(&ctx, ToolbarEvent::Folder(FolderMenuEvent::TogglePreview));
        assert!(app.preview_open, "Preview Panel, as Space");
        app.handle_toolbar(&ctx, ToolbarEvent::Folder(FolderMenuEvent::ToggleHidden));
        assert!(app.tab.view.show_hidden, "Hidden Files, as Ctrl+H");
        app.handle_toolbar(&ctx, ToolbarEvent::Folder(FolderMenuEvent::NewTab));
        assert_eq!(app.tabs.len(), 2, "New Tab, as Ctrl+T");
        assert_eq!(app.folder_state(), FolderState { subfolders: Some(false), preview: true, hidden: true, extensions: true, system: false, can_close_tab: true, here: true });
        app.handle_toolbar(&ctx, ToolbarEvent::Folder(FolderMenuEvent::CloseTab));
        assert_eq!(app.tabs.len(), 1, "Close Tab, as Ctrl+W");
        app.handle_toolbar(&ctx, ToolbarEvent::Folder(FolderMenuEvent::ToggleSubfolders));
        land_flat(&ctx, &mut app);
        assert!(app.tab.view.is_flat(), "Toggle Subfolders, as Ctrl+E");
        assert_eq!(app.folder_state().subfolders, Some(true));
        app.handle_toolbar(&ctx, ToolbarEvent::Folder(FolderMenuEvent::TogglePreview));
        assert!(!app.preview_open, "the same row turns it off");
    }

    #[test]
    fn on_this_pc_the_folder_menu_greys_toggle_subfolders_and_the_open_rows() {
        let (_, app, _) = app_on_this_pc("app-folder-menu-this-pc");
        assert_eq!(app.folder_state().subfolders, None);
        assert!(!app.folder_state().here, "no terminal or file manager opens on This PC");
    }

    #[test]
    fn in_the_trash_the_folder_menu_greys_the_open_rows() {
        let (_, mut app, dir) = app_in("app-folder-menu-trash");
        assert!(app.folder_state().here);
        app.trash = Some(dir.clone());
        assert!(!app.folder_state().here, "no terminal or file manager opens on the trash");
        app.trash = dir.parent().map(Path::to_path_buf);
        assert!(!app.folder_state().here, "nor in a folder inside it");
    }

    #[test]
    fn space_with_an_empty_filter_toggles_the_preview_and_types_nothing() {
        let (ctx, mut app, _) = app_in("app-space-preview");
        assert!(!app.preview_open);
        app.handle_action(&ctx, Action::TypeChar(' '));
        assert!(app.preview_open);
        assert_eq!(app.tab.view.filter(), "");
        app.handle_action(&ctx, Action::TypeChar(' '));
        assert!(!app.preview_open, "the same Space closes it");
    }

    #[test]
    fn space_after_text_is_part_of_the_filter() {
        let (ctx, mut app, _) = app_in("app-space-filter");
        app.handle_action(&ctx, Action::TypeChar('a'));
        app.handle_action(&ctx, Action::TypeChar(' '));
        assert_eq!(app.tab.view.filter(), "a ");
        assert!(!app.preview_open);
    }

    /// `app_in` plus `apple`, `apricot` and `Cherry`, in `char_key` mode: the
    /// rows are sub, a.txt, apple, apricot, b.txt, Cherry.
    fn typing_in(name: &str, char_key: crate::behavior::CharKey) -> (egui::Context, LumenApp) {
        let (ctx, mut app, dir) = app_in(name);
        for file in ["apple", "apricot", "Cherry"] {
            std::fs::write(dir.join(file), "x").unwrap();
        }
        let entries = fs::lister::read_entries(&dir).unwrap();
        app.tab.view.apply_listing(Listing { id: 0, path: dir, result: Ok(entries), elapsed: Duration::ZERO }, None);
        app.behavior.char_key = char_key;
        (ctx, app)
    }

    /// Types `c` at egui time `time`; the name of the selected entry after.
    fn typed_at(ctx: &egui::Context, app: &mut LumenApp, time: f64, c: char) -> Option<String> {
        frame_at(ctx, time);
        app.handle_action(ctx, Action::TypeChar(c));
        app.tab.view.selected_entry().map(|e| e.name.clone())
    }

    #[test]
    fn type_in_filter_still_filters_by_default() {
        let (ctx, mut app, _) = app_in("app-char-default");
        assert_eq!(app.behavior.char_key, crate::behavior::CharKey::TypeInFilter);
        app.handle_action(&ctx, Action::TypeChar('b'));
        assert_eq!(app.tab.view.filter(), "b");
        let rows: Vec<_> = app.tab.view.rows.iter().map(|&i| app.tab.view.entry(i).name.as_str()).collect();
        assert_eq!(rows, ["sub", "b.txt"], "only the names with a b stay");
    }

    #[test]
    fn trigger_hotkey_leaves_plain_characters_alone() {
        let (ctx, mut app) = typing_in("app-char-hotkey", crate::behavior::CharKey::TriggerHotkey);
        let rows = app.tab.view.rows.clone();
        let selected = app.tab.view.selected;
        assert_eq!(typed_at(&ctx, &mut app, 1.0, 'c').as_deref(), Some("sub"));
        assert_eq!(app.tab.view.filter(), "", "nothing reaches the filter");
        assert_eq!(app.tab.view.rows, rows);
        assert_eq!(app.tab.view.selected, selected, "and nothing is selected");
    }

    #[test]
    fn select_typed_item_selects_the_entry_starting_with_the_letter_ignoring_case() {
        let (ctx, mut app) = typing_in("app-char-select", crate::behavior::CharKey::SelectTypedItem);
        let rows = app.tab.view.rows.clone();
        assert_eq!(typed_at(&ctx, &mut app, 1.0, 'c').as_deref(), Some("Cherry"));
        assert_eq!(app.tab.view.filter(), "", "the filter is never touched");
        assert_eq!(app.tab.view.rows, rows);
        assert_eq!(app.tab.view.scroll, Some(Scroll::Smooth), "revealed like an arrow move");
    }

    #[test]
    fn select_typed_item_builds_a_prefix_from_quick_keys() {
        let (ctx, mut app) = typing_in("app-char-prefix", crate::behavior::CharKey::SelectTypedItem);
        assert_eq!(typed_at(&ctx, &mut app, 1.0, 'a').as_deref(), Some("a.txt"));
        assert_eq!(typed_at(&ctx, &mut app, 1.3, 'p').as_deref(), Some("apple"));
        assert_eq!(typed_at(&ctx, &mut app, 1.6, 'r').as_deref(), Some("apricot"));
    }

    #[test]
    fn select_typed_item_forgets_the_prefix_after_a_pause() {
        let (ctx, mut app) = typing_in("app-char-pause", crate::behavior::CharKey::SelectTypedItem);
        assert_eq!(typed_at(&ctx, &mut app, 1.0, 'b').as_deref(), Some("b.txt"));
        assert_eq!(typed_at(&ctx, &mut app, 3.0, 'a').as_deref(), Some("a.txt"), "a fresh prefix, not `ba`");
        assert_eq!(typed_at(&ctx, &mut app, 3.5, 'p').as_deref(), Some("apple"), "`ap`");
        assert_eq!(typed_at(&ctx, &mut app, 5.0, 'r').as_deref(), Some("apple"), "`r` alone matches nothing: unchanged");
    }

    #[test]
    fn select_typed_item_repeating_one_letter_cycles_through_its_entries() {
        let (ctx, mut app) = typing_in("app-char-cycle", crate::behavior::CharKey::SelectTypedItem);
        let names: Vec<_> = (0..4).map(|i| typed_at(&ctx, &mut app, 1.0 + 0.2 * f64::from(i), 'a').unwrap()).collect();
        assert_eq!(names, ["a.txt", "apple", "apricot", "a.txt"], "wraps to the first");
    }

    #[test]
    fn select_typed_item_with_no_match_keeps_the_selection() {
        let (ctx, mut app) = typing_in("app-char-nomatch", crate::behavior::CharKey::SelectTypedItem);
        typed_at(&ctx, &mut app, 1.0, 'b');
        app.tab.view.scroll = None;
        assert_eq!(typed_at(&ctx, &mut app, 4.0, 'z').as_deref(), Some("b.txt"));
        assert_eq!(app.tab.view.scroll, None, "and nothing scrolls");
        assert_eq!(app.tab.view.filter(), "");
    }

    /// Letters that reach the filter after Ctrl+F, whatever Character Key Action says.
    #[test]
    fn ctrl_f_sends_letters_to_the_filter_in_every_mode() {
        for mode in [crate::behavior::CharKey::SelectTypedItem, crate::behavior::CharKey::TriggerHotkey, crate::behavior::CharKey::TypeInFilter] {
            let (ctx, mut app) = typing_in("app-ctrl-f-modes", mode);
            app.handle_action(&ctx, Action::FilterMode);
            typed_at(&ctx, &mut app, 1.0, 'a');
            typed_at(&ctx, &mut app, 1.1, 'p');
            assert_eq!(app.tab.view.filter(), "ap", "{mode:?}");
            let rows: Vec<_> = app.tab.view.rows.iter().map(|&i| app.tab.view.entry(i).name.clone()).collect();
            assert_eq!(rows, ["apple", "apricot"], "{mode:?}: the filter narrows the rows");
            if mode == crate::behavior::CharKey::SelectTypedItem {
                assert_eq!(app.typed, None, "nothing typed to select");
            }
        }
    }

    #[test]
    fn escape_ends_the_filter_mode_and_the_letters_select_again() {
        let (ctx, mut app) = typing_in("app-ctrl-f-escape", crate::behavior::CharKey::SelectTypedItem);
        app.handle_action(&ctx, Action::FilterMode);
        typed_at(&ctx, &mut app, 1.0, 'a');
        app.handle_action(&ctx, Action::Cancel);
        assert_eq!(app.tab.view.filter(), "", "Esc clears the filter as before");
        assert_eq!(typed_at(&ctx, &mut app, 5.0, 'c').as_deref(), Some("Cherry"), "Select Typed Item is back");
        assert_eq!(app.tab.view.filter(), "");
    }

    #[test]
    fn escape_ends_the_filter_mode_before_anything_is_typed() {
        let (ctx, mut app) = typing_in("app-ctrl-f-escape-empty", crate::behavior::CharKey::SelectTypedItem);
        app.handle_action(&ctx, Action::FilterMode);
        app.handle_action(&ctx, Action::Cancel);
        assert_eq!(typed_at(&ctx, &mut app, 5.0, 'c').as_deref(), Some("Cherry"));
        assert_eq!(app.tab.view.filter(), "");
    }

    #[test]
    fn erasing_the_filter_ends_the_filter_mode_without_going_up() {
        let (ctx, mut app) = typing_in("app-ctrl-f-backspace", crate::behavior::CharKey::SelectTypedItem);
        let here = app.tab.view.current.clone();
        app.handle_action(&ctx, Action::FilterMode);
        typed_at(&ctx, &mut app, 1.0, 'a');
        app.handle_action(&ctx, Action::GoParent);
        assert_eq!(app.tab.view.filter(), "");
        assert_eq!(app.tab.view.current, here, "the press only erased");
        assert_eq!(typed_at(&ctx, &mut app, 5.0, 'c').as_deref(), Some("Cherry"), "Select Typed Item is back");
        assert_eq!(app.tab.view.filter(), "");
    }

    #[test]
    fn a_folder_change_that_clears_the_filter_hides_the_filter_mode_cursor_at_once() {
        let (ctx, mut app) = typing_in("app-ctrl-f-navigate", crate::behavior::CharKey::SelectTypedItem);
        app.handle_action(&ctx, Action::FilterMode);
        assert!(app.filter_mode_shown(), "armed: the cursor shows before anything is typed");
        typed_at(&ctx, &mut app, 1.0, 'a');
        app.tab.view.clear_filter(); // as entering another folder does
        assert!(!app.filter_mode_shown(), "the mode ended with the filter, no stale cursor");
        assert_eq!(typed_at(&ctx, &mut app, 5.0, 'c').as_deref(), Some("Cherry"));
    }

    #[test]
    fn space_still_toggles_the_preview_in_the_filter_mode() {
        let (ctx, mut app) = typing_in("app-ctrl-f-space", crate::behavior::CharKey::SelectTypedItem);
        app.handle_action(&ctx, Action::FilterMode);
        app.handle_action(&ctx, Action::TypeChar(' '));
        assert!(app.preview_open, "a leading Space is the preview key");
        typed_at(&ctx, &mut app, 1.0, 'a');
        assert_eq!(app.tab.view.filter(), "a", "the mode is still on");
    }

    #[test]
    fn space_is_the_same_in_select_typed_item() {
        let (ctx, mut app) = typing_in("app-char-select-space", crate::behavior::CharKey::SelectTypedItem);
        let selected = app.tab.view.selected;
        assert_eq!(typed_at(&ctx, &mut app, 1.0, ' ').as_deref(), Some("sub"));
        assert!(app.preview_open, "a leading Space is the preview key");
        assert_eq!(app.tab.view.selected, selected);
        assert_eq!(app.tab.view.filter(), "");
        app.tab.view.push_filter('a');
        app.handle_action(&ctx, Action::TypeChar(' '));
        assert_eq!(app.tab.view.filter(), "a ", "after text it is a filter space");
    }

    #[test]
    fn backspace_erases_the_filter_before_going_up() {
        let (ctx, mut app, dir) = app_in("app-backspace");
        app.handle_action(&ctx, Action::TypeChar('b'));
        app.handle_action(&ctx, Action::GoParent);
        assert_eq!(app.tab.view.filter(), "");
        assert_eq!(app.tab.select_after_load, None, "no navigation started");
        app.handle_action(&ctx, Action::GoParent);
        let name = dir.file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(app.tab.select_after_load, Some(name), "went up to the parent");
    }

    #[test]
    fn alt_up_goes_to_the_parent_even_with_filter_text() {
        let (ctx, mut app, dir) = app_in("app-alt-up");
        app.handle_action(&ctx, Action::TypeChar('a'));
        app.handle_action(&ctx, Action::Up);
        let name = dir.file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(app.tab.select_after_load, Some(name), "went up, selecting the folder it came from");
        assert_eq!(app.tab.view.filter(), "a", "the filter is not edited");
    }

    #[test]
    fn holding_backspace_stops_when_the_filter_is_empty() {
        let (ctx, mut app, dir) = app_in("app-backspace-held");
        app.handle_action(&ctx, Action::TypeChar('a'));
        app.handle_action(&ctx, Action::TypeChar('b'));
        app.handle_action(&ctx, Action::GoParent);
        for _ in 0..3 {
            app.handle_action(&ctx, Action::GoParentHeld);
        }
        assert_eq!(app.tab.view.filter(), "");
        assert_eq!(app.tab.select_after_load, None, "the held key did not climb a folder");
        app.handle_action(&ctx, Action::GoParent);
        let name = dir.file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(app.tab.select_after_load, Some(name), "a new press goes up");
    }

    #[test]
    fn holding_backspace_with_no_filter_still_climbs_folders() {
        let (ctx, mut app, dir) = app_in("app-backspace-held-climb");
        app.handle_action(&ctx, Action::GoParent);
        app.tab.select_after_load = None;
        app.handle_action(&ctx, Action::GoParentHeld);
        let name = dir.file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(app.tab.select_after_load, Some(name));
    }

    #[test]
    fn holding_escape_clears_the_filter_without_cancelling_the_copy() {
        let (ctx, mut app, dir) = app_in("app-escape-held");
        app.clipboard = Some(Clip { paths: vec![dir.join("a.txt")], mode: Mode::Copy });
        app.paste(&ctx);
        app.handle_action(&ctx, Action::TypeChar('b'));
        app.handle_action(&ctx, Action::Cancel);
        app.handle_action(&ctx, Action::CancelHeld);
        assert_eq!(app.tab.view.filter(), "");
        assert!(!app.job.as_ref().unwrap().job.cancel_requested(), "the copy goes on");
        app.handle_action(&ctx, Action::Cancel);
        assert!(app.job.as_ref().unwrap().job.cancel_requested(), "a new press cancels");
    }

    #[test]
    fn holding_escape_with_no_filter_still_cancels_the_copy() {
        let (ctx, mut app, dir) = app_in("app-escape-held-cancel");
        app.clipboard = Some(Clip { paths: vec![dir.join("a.txt")], mode: Mode::Copy });
        app.paste(&ctx);
        app.handle_action(&ctx, Action::CancelHeld);
        assert!(app.job.as_ref().unwrap().job.cancel_requested());
    }

    #[test]
    fn escape_clears_the_filter_first_and_then_cancels_a_copy() {
        let (ctx, mut app, dir) = app_in("app-escape");
        app.clipboard = Some(Clip { paths: vec![dir.join("a.txt")], mode: Mode::Copy });
        app.paste(&ctx);
        app.handle_action(&ctx, Action::TypeChar('b'));
        app.handle_action(&ctx, Action::Cancel);
        assert_eq!(app.tab.view.filter(), "");
        assert!(!app.job.as_ref().unwrap().job.cancel_requested(), "the copy goes on");
        app.handle_action(&ctx, Action::Cancel);
        assert!(app.job.as_ref().unwrap().job.cancel_requested());
    }

    /// Runs the paste in progress until it ends or stops at a question.
    fn wait_paste(ctx: &egui::Context, app: &mut LumenApp) {
        for _ in 0..500 {
            if let Some(result) = app.job.as_mut().and_then(|r| r.job.poll()) {
                let running = app.job.take().unwrap();
                app.finish_job(ctx, running, result);
            }
            if app.dialog.is_some() || (app.job.is_none() && app.batch.is_none()) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("paste did not finish");
    }

    /// A click on the first of `names`, then Ctrl+click on the rest.
    fn pick(app: &mut LumenApp, names: &[&str]) {
        let view = &mut app.tab.view;
        let row = |view: &View, name: &str| view.row_of_name(name).expect("listed");
        view.select_row(row(view, names[0]));
        for name in &names[1..] {
            view.toggle_pick(row(view, name));
        }
    }

    fn names_in(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn copying_several_entries_pastes_them_one_after_another() {
        let (ctx, mut app, dir) = app_in("app-batch-copy");
        pick(&mut app, &["a.txt", "b.txt"]);
        app.handle_action(&ctx, Action::Copy);
        assert_eq!(app.notice.as_deref(), Some("2 items copied"));
        app.handle_action(&ctx, Action::Paste);
        wait_paste(&ctx, &mut app);
        assert_eq!(names_in(&dir), ["a (copy).txt", "a.txt", "b (copy).txt", "b.txt", "sub"]);
        assert_eq!(std::fs::read_to_string(dir.join("b (copy).txt")).unwrap(), "B");
        assert!(app.clipboard.is_some(), "a copy can be pasted again");
        assert_eq!(app.tab.view.error, None);
    }

    #[test]
    fn cutting_several_entries_moves_them_all_and_empties_the_clipboard() {
        let (ctx, mut app, dir) = app_in("app-batch-move");
        pick(&mut app, &["a.txt", "b.txt"]);
        app.handle_action(&ctx, Action::Cut);
        assert_eq!(app.notice.as_deref(), Some("2 items cut"));
        app.navigate(&ctx, dir.join("sub"), None);
        land(&mut app);
        app.handle_action(&ctx, Action::Paste);
        wait_paste(&ctx, &mut app);
        assert_eq!(names_in(&dir), ["sub"]);
        assert_eq!(names_in(&dir.join("sub")), ["a.txt", "b.txt"]);
        assert!(app.clipboard.is_none(), "nothing left to move");
    }

    #[test]
    fn a_taken_name_asks_for_that_item_and_skip_goes_on_with_the_rest() {
        let (ctx, mut app, dir) = app_in("app-batch-skip");
        std::fs::write(dir.join("sub/a.txt"), "OLD").unwrap();
        pick(&mut app, &["a.txt", "b.txt"]);
        app.handle_action(&ctx, Action::Cut);
        app.navigate(&ctx, dir.join("sub"), None);
        land(&mut app);
        app.handle_action(&ctx, Action::Paste);
        wait_paste(&ctx, &mut app);
        let dialog = app.dialog.as_ref().expect("asks about a.txt");
        assert_eq!(dialog.message(), "“a.txt” already exists here. Replace it? The existing one goes to the trash.");
        assert_eq!((dialog.yes_label(), dialog.no_label()), ("Replace", "Skip"));
        app.answer_dialog(&ctx, Confirm::No);
        wait_paste(&ctx, &mut app);
        assert!(app.dialog.is_none());
        assert_eq!(names_in(&dir.join("sub")), ["a.txt", "b.txt"]);
        assert_eq!(std::fs::read_to_string(dir.join("sub/a.txt")).unwrap(), "OLD", "skipped");
        assert_eq!(names_in(&dir), ["a.txt", "sub"]);
        assert_eq!(crate::fs::ops::tests::trashed_names_from(&dir.join("sub")), Vec::<String>::new());
        let Some(Clip { paths, .. }) = &app.clipboard else { panic!("the skipped one stays cut") };
        assert_eq!(paths, &[dir.join("a.txt")]);
    }

    #[test]
    fn a_taken_name_replaced_sends_the_old_one_to_the_trash() {
        let (ctx, mut app, dir) = app_in("app-batch-replace");
        let sub = dir.join("sub");
        std::fs::write(sub.join("a.txt"), "OLD").unwrap();
        pick(&mut app, &["a.txt", "b.txt"]);
        app.handle_action(&ctx, Action::Copy);
        app.navigate(&ctx, sub.clone(), None);
        land(&mut app);
        app.handle_action(&ctx, Action::Paste);
        wait_paste(&ctx, &mut app);
        app.answer_dialog(&ctx, Confirm::Yes);
        wait_paste(&ctx, &mut app);
        assert_eq!(std::fs::read_to_string(sub.join("a.txt")).unwrap(), "A");
        assert_eq!(names_in(&sub), ["a.txt", "b.txt"]);
        assert_eq!(crate::fs::ops::tests::trashed_names_from(&sub), crate::fs::ops::tests::as_trashed(&["a.txt"]));
        crate::fs::ops::tests::purge_trashed_from(&sub);
    }

    #[test]
    fn escape_stops_the_whole_paste_not_just_the_current_item() {
        let (ctx, mut app, dir) = app_in("app-batch-cancel");
        pick(&mut app, &["a.txt", "b.txt"]);
        app.handle_action(&ctx, Action::Copy);
        app.handle_action(&ctx, Action::Paste);
        app.handle_action(&ctx, Action::Cancel);
        app.handle_action(&ctx, Action::Cancel);
        wait_paste(&ctx, &mut app);
        assert!(!dir.join("b (copy).txt").exists(), "the second item never starts");
        assert!(app.batch.is_none());
    }

    /// Finishes the entry being copied, without starting a frame.
    fn finish_current(ctx: &egui::Context, app: &mut LumenApp) {
        for _ in 0..500 {
            if let Some(result) = app.job.as_mut().and_then(|r| r.job.poll()) {
                let running = app.job.take().unwrap();
                app.finish_job(ctx, running, result);
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("item did not finish");
    }

    #[test]
    fn navigating_mid_paste_keeps_the_rest_in_the_paste_folder() {
        let (ctx, mut app, dir) = app_in("app-batch-drift-nav");
        std::fs::create_dir(dir.join("other")).unwrap();
        pick(&mut app, &["a.txt", "b.txt"]);
        app.handle_action(&ctx, Action::Copy);
        app.navigate(&ctx, dir.join("sub"), None);
        land(&mut app);
        app.handle_action(&ctx, Action::Paste);
        app.navigate(&ctx, dir.join("other"), None);
        land(&mut app);
        wait_paste(&ctx, &mut app);
        assert_eq!(names_in(&dir.join("other")), Vec::<String>::new());
        assert_eq!(names_in(&dir.join("sub")), ["a.txt", "b.txt"]);
    }

    #[test]
    fn switching_tabs_mid_paste_keeps_the_rest_in_the_paste_folder() {
        let (ctx, mut app, dir) = app_in("app-batch-drift-tab");
        std::fs::create_dir(dir.join("other")).unwrap();
        pick(&mut app, &["a.txt", "b.txt"]);
        app.handle_action(&ctx, Action::Cut);
        app.navigate(&ctx, dir.join("sub"), None);
        land(&mut app);
        app.handle_action(&ctx, Action::Paste);
        app.handle_action(&ctx, Action::NewTab);
        land(&mut app);
        app.navigate(&ctx, dir.join("other"), None);
        land(&mut app);
        wait_paste(&ctx, &mut app);
        assert_eq!(names_in(&dir.join("other")), Vec::<String>::new());
        assert_eq!(names_in(&dir.join("sub")), ["a.txt", "b.txt"]);
    }

    #[test]
    fn a_paste_question_waits_for_the_open_trash_question() {
        let (ctx, mut app, dir) = app_in("app-batch-dialog-swap");
        let sub = dir.join("sub");
        std::fs::write(sub.join("b.txt"), "OLD").unwrap();
        std::fs::write(sub.join("c.txt"), "C").unwrap();
        pick(&mut app, &["a.txt", "b.txt"]);
        app.handle_action(&ctx, Action::Copy);
        app.navigate(&ctx, sub.clone(), None);
        land(&mut app);
        app.handle_action(&ctx, Action::Paste);
        let row = app.tab.view.row_of_name("c.txt").unwrap();
        app.tab.view.select_row(row);
        app.handle_action(&ctx, Action::Trash);
        finish_current(&ctx, &mut app);
        assert_eq!(app.dialog.as_ref().unwrap().message(), "Move “c.txt” to the trash?");
        app.answer_dialog(&ctx, Confirm::Yes);
        let trashed = crate::fs::ops::tests::trashed_names_from(&sub);
        crate::fs::ops::tests::purge_trashed_from(&sub);
        assert_eq!(trashed, crate::fs::ops::tests::as_trashed(&["c.txt"]));
        assert_eq!(std::fs::read_to_string(sub.join("b.txt")).unwrap(), "OLD", "not replaced unasked");
        app.raise_parked_question();
        let dialog = app.dialog.as_ref().expect("asked once the other question is gone");
        assert_eq!(dialog.message(), "“b.txt” already exists here. Replace it? The existing one goes to the trash.");
        app.answer_dialog(&ctx, Confirm::No);
        wait_paste(&ctx, &mut app);
        assert!(app.batch.is_none());
    }

    #[test]
    fn a_paste_question_waits_while_the_path_box_menu_or_rename_has_the_keys() {
        let (ctx, mut app, dir) = app_in("app-batch-park");
        std::fs::write(dir.join("sub/a.txt"), "OLD").unwrap();
        app.clipboard = Some(Clip { paths: vec![dir.join("a.txt")], mode: Mode::Copy });
        app.navigate(&ctx, dir.join("sub"), None);
        land(&mut app);
        app.path_popup.open();
        app.paste(&ctx);
        assert!(app.dialog.is_none(), "typing a path must not answer it");
        app.raise_parked_question();
        assert!(app.dialog.is_none());
        app.path_popup = PathPopup::default();
        app.raise_parked_question();
        assert!(app.dialog.is_some());
    }

    #[test]
    fn a_folder_made_by_lumen_marks_the_index_stale_so_the_next_opening_renews_it() {
        let (ctx, mut app, dir) = app_in("app-index-stale");
        let starts = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = starts.clone();
        let restart: Box<dyn Fn(&egui::Context) -> Crawler> = Box::new(move |_| {
            counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Crawler::fixed(fs::index::Index::default(), false)
        });
        app.path_popup = PathPopup::with_crawler(Crawler::fixed(fs::index::Index::default(), true), restart);
        app.new_folder(&ctx);
        app.path_popup.open();
        let input = egui::RawInput { time: Some(5.0), screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))), ..egui::RawInput::default() };
        ctx.run_ui(input, |root| {
            egui::CentralPanel::default().show(root, |ui| app.path_popup.show(ui.ctx(), ui.max_rect(), &dir, None, Filters::default(), Vec::new));
        })
        .drop_without_applying_deltas();
        assert_eq!(starts.load(std::sync::atomic::Ordering::SeqCst), 1, "five seconds old, yet renewed");
    }

    #[test]
    fn a_hidden_window_frees_the_quick_jump_index_too() {
        let (ctx, mut app, _dir) = app_in("app-index-hidden");
        let crawls = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let seen = crawls.clone();
        app.path_popup = PathPopup::with_quick_jump(Box::new(move |_| {
            let crawler = Crawler::fixed(fs::index::Index::default(), true);
            seen.borrow_mut().push(std::sync::Arc::downgrade(crawler.index()));
            crawler
        }));
        let mut frame = eframe::Frame::_new_kittest();
        let escape = egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        app.path_popup.open();
        for (time, events) in [(1.0, vec![]), (2.0, vec![escape])] {
            let mut input = egui::RawInput { events, time: Some(time), screen_rect: Some(crate::ui::testing::SCREEN), ..Default::default() };
            eframe::App::raw_input_hook(&mut app, &ctx, &mut input);
            ctx.run_ui(input, |ui| {
                eframe::App::logic(&mut app, ui.ctx(), &mut frame);
                eframe::App::ui(&mut app, ui, &mut frame);
            })
            .drop_without_applying_deltas();
        }
        assert!(!app.path_popup.is_open());
        // Minimized or covered, eframe runs `logic` alone, with the egui time of the last frame shown.
        for (time, kept) in [(200.0, true), (303.0, false)] {
            let mut input = egui::RawInput { time: Some(time), ..Default::default() };
            eframe::App::raw_input_hook(&mut app, &ctx, &mut input);
            let _ = ctx.run_logic(&input, |ctx| eframe::App::logic(&mut app, ctx, &mut frame));
            assert_eq!(crawls.borrow()[0].strong_count() > 0, kept, "at second {time}");
        }
    }

    #[test]
    fn the_dialogs_say_what_enter_and_escape_do() {
        let subject = ui::confirm::Subject::of(&[]);
        let trash = Dialog::Trash { paths: vec![PathBuf::from("/x/a")], select: None, subject };
        assert_eq!(trash.hint(), "Enter to confirm · Esc to cancel", "as before");
        let paste = Dialog::Paste { source: "/x/a".into(), target: "/y/a".into(), mode: Mode::Copy };
        assert_eq!(paste.hint(), "Enter to replace · Esc to skip");
    }

    #[test]
    fn the_dialogs_and_notices_come_out_in_spanish() {
        use crate::i18n::{self, Lang};
        let (_ctx, mut app, dir) = app_in("app-spanish");
        let subject = ui::confirm::Subject::of(&[]);
        let trash = Dialog::Trash { paths: vec![PathBuf::from("/x/a"), PathBuf::from("/x/b")], select: None, subject };
        let paste = Dialog::Paste { source: "/x/a".into(), target: "/y/a".into(), mode: Mode::Copy };
        i18n::set(Lang::Es);
        app.toggle_bookmark(dir.join("sub"));
        let spanish = (trash.title(), trash.message(), trash.yes_label(), trash.no_label(), trash.hint(), paste.hint(), app.notice.clone());
        i18n::set(Lang::En);
        assert_eq!(
            spanish,
            (
                "Mover a la papelera",
                "¿Mover 2 elementos a la papelera?".to_owned(),
                "Mover a la papelera",
                "Cancelar",
                "Intro para confirmar · Esc para cancelar",
                "Intro para reemplazar · Esc para omitir",
                Some("Se añadió “sub” a marcadores".to_owned()),
            )
        );
        assert_eq!(trash.message(), "Move 2 items to the trash?", "English again");
    }

    /// Runs the frames that start and land the tab's flatten walk.
    fn land_flat(ctx: &egui::Context, app: &mut LumenApp) {
        app.walk_flat(ctx);
        let deadline = Instant::now() + Duration::from_secs(10);
        while app.tab.flattener.is_some() {
            assert!(Instant::now() < deadline, "the walk never landed");
            app.poll_flat(ctx);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_nested_rows_grey_folder_opens_that_folder_with_the_row_selected() {
        let (ctx, mut app, dir) = app_in("app-flat-open-folder");
        std::fs::create_dir(dir.join("sub/deeper")).unwrap();
        std::fs::write(dir.join("sub/deeper/d.txt"), "D").unwrap();
        app.handle_action(&ctx, Action::ToggleFlat);
        land_flat(&ctx, &mut app);
        let row = app.tab.view.rows.iter().position(|&i| app.tab.view.entry(i).name == "d.txt").unwrap();
        app.open_folder_of(&ctx, row);
        assert_eq!(app.tab.lister.last_requested(), Some(dir.join("sub/deeper")), "opens the folder it is in");
        land(&mut app);
        assert!(!app.tab.view.is_flat(), "the folder alone");
        assert_eq!(app.tab.view.selected_entry().map(|e| e.name.as_str()), Some("d.txt"), "the row it came from is selected");
        app.handle_action(&ctx, Action::Back);
        assert_eq!(app.tab.lister.last_requested(), Some(dir), "Back returns");
    }

    /// A frame at egui time `time`, so what the app reads from `ctx.input` moves on.
    fn frame_at(ctx: &egui::Context, time: f64) {
        ctx.run_ui(egui::RawInput { time: Some(time), ..egui::RawInput::default() }, |_| {}).drop_without_applying_deltas();
    }

    #[test]
    fn the_second_click_of_a_double_click_on_a_grey_folder_opens_nothing_there() {
        let (ctx, mut app, dir) = app_in("app-flat-open-folder-double");
        std::fs::create_dir_all(dir.join("sub/deeper/inner")).unwrap();
        std::fs::write(dir.join("sub/deeper/d.txt"), "D").unwrap();
        app.handle_action(&ctx, Action::ToggleFlat);
        land_flat(&ctx, &mut app);
        let row = app.tab.view.rows.iter().position(|&i| app.tab.view.entry(i).name == "d.txt").unwrap();
        frame_at(&ctx, 10.0);
        app.handle_list(&ctx, Some(ListEvent::OpenFolder(row)));
        land(&mut app);
        let inner = app.tab.view.rows.iter().position(|&i| app.tab.view.entry(i).name == "inner").unwrap();
        // The second click lands on another row of the folder just opened.
        frame_at(&ctx, 10.2);
        app.handle_list(&ctx, Some(ListEvent::Activate(inner)));
        assert_eq!(app.tab.lister.last_requested(), Some(dir.join("sub/deeper")), "nothing else opened");
        assert_eq!(app.tab.view.selected_entry().map(|e| e.name.as_str()), Some("d.txt"), "the cursor stays on the row it came from");
        // A double click of its own, later, opens the row as ever.
        frame_at(&ctx, 11.0);
        app.handle_list(&ctx, Some(ListEvent::Activate(inner)));
        assert_eq!(app.tab.lister.last_requested(), Some(dir.join("sub/deeper/inner")), "a later double click opens it");
    }

    #[test]
    fn the_lists_open_folder_event_opens_the_folder_the_row_is_in() {
        let (ctx, mut app, dir) = app_in("app-flat-open-folder-event");
        std::fs::create_dir(dir.join("sub/deeper")).unwrap();
        std::fs::write(dir.join("sub/deeper/d.txt"), "D").unwrap();
        app.handle_action(&ctx, Action::ToggleFlat);
        land_flat(&ctx, &mut app);
        let row = app.tab.view.rows.iter().position(|&i| app.tab.view.entry(i).name == "d.txt").unwrap();
        app.handle_list(&ctx, Some(ListEvent::OpenFolder(row)));
        assert_eq!(app.tab.lister.last_requested(), Some(dir.join("sub/deeper")), "opens the folder it is in");
        land(&mut app);
        assert!(!app.tab.view.is_flat(), "the folder alone");
        assert_eq!(app.tab.view.selected_entry().map(|e| e.name.as_str()), Some("d.txt"), "the row it came from is selected");
    }

    #[test]
    fn ctrl_e_lists_what_the_subfolders_hold_and_again_lists_the_folder_alone() {
        let (ctx, mut app, dir) = app_in("app-flat-toggle");
        std::fs::create_dir(dir.join("sub/deeper")).unwrap();
        std::fs::write(dir.join("sub/c.txt"), "C").unwrap();
        std::fs::write(dir.join("sub/deeper/d.txt"), "D").unwrap();
        app.handle_action(&ctx, Action::ToggleFlat);
        land_flat(&ctx, &mut app);
        let names: Vec<&str> = app.tab.view.rows.iter().map(|&i| app.tab.view.entry(i).name.as_str()).collect();
        assert_eq!(names, ["deeper", "sub", "a.txt", "b.txt", "c.txt", "d.txt"]);
        assert_eq!(app.tab.view.folder_count(), 2);
        let d = app.tab.view.entry(app.tab.view.rows[5]).clone();
        assert_eq!(app.tab.view.relative_parent(&d).as_deref(), Some("sub > deeper"));
        app.handle_action(&ctx, Action::ToggleFlat);
        let names: Vec<&str> = app.tab.view.rows.iter().map(|&i| app.tab.view.entry(i).name.as_str()).collect();
        assert_eq!(names, ["sub", "a.txt", "b.txt"]);
        assert!(app.tab.flattener.is_none(), "nothing left walking");
    }

    #[test]
    fn ctrl_e_watches_the_subfolders_listed_and_again_only_the_folder() {
        let (ctx, mut app, dir) = app_in("app-flat-watch");
        std::fs::create_dir(dir.join("sub/deeper")).unwrap();
        app.handle_action(&ctx, Action::ToggleFlat);
        land_flat(&ctx, &mut app);
        app.watcher.settle();
        std::fs::write(dir.join("sub/deeper/new.txt"), "").unwrap();
        assert!(eventually(|| app.watcher.take_changed()), "a change in a subfolder of the flattened view");
        app.handle_action(&ctx, Action::ToggleFlat);
        app.watcher.settle();
        // Not on Windows: there the subfolder's own date changes too, which the folder reports.
        #[cfg(not(windows))]
        {
            std::fs::write(dir.join("sub/deeper/other.txt"), "").unwrap();
            std::thread::sleep(Duration::from_millis(300));
            assert!(!app.watcher.take_changed(), "listed alone again, the subfolders are not watched");
        }
    }

    /// The names of the rows on screen.
    fn listed(app: &LumenApp) -> Vec<String> {
        app.tab.view.rows.iter().map(|&i| app.tab.view.entry(i).name.clone()).collect()
    }

    /// Runs the frames that land the re-read of the flattened view's folders.
    fn land_reread(app: &mut LumenApp) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while app.tab.refresher.is_some() {
            assert!(Instant::now() < deadline, "the re-read never landed");
            app.poll_reread();
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// News of changes in `folders` and nothing made, removed or renamed in them by name.
    fn in_folders(folders: impl Iterator<Item = PathBuf>) -> News {
        News::Folders { folders: folders.collect(), touched: HashSet::new() }
    }

    /// `folders` changed on disk, and the frame that follows once the delay is over.
    fn changed(ctx: &egui::Context, app: &mut LumenApp, folders: &[PathBuf]) {
        app.refresh.note_news(Instant::now() - REFRESH_DELAY, in_folders(folders.iter().cloned()));
        app.refresh_if_changed(ctx);
    }

    /// A flattened `app_in` folder with `sub/deeper/d.txt` too, and nothing pending.
    fn flat_app(name: &str) -> (egui::Context, LumenApp, PathBuf) {
        let (ctx, mut app, dir) = app_in(name);
        std::fs::create_dir(dir.join("sub/deeper")).unwrap();
        std::fs::write(dir.join("sub/deeper/d.txt"), "D").unwrap();
        app.handle_action(&ctx, Action::ToggleFlat);
        land_flat(&ctx, &mut app);
        app.watcher.settle();
        app.watcher.take_news();
        (ctx, app, dir)
    }

    /// Nothing walked the whole tree: no listing and no flatten walk is in flight or due.
    fn assert_no_full_walk(app: &LumenApp) {
        assert!(!app.tab.lister.is_pending(app.tab.shown_id), "no reload of the folder");
        assert!(app.tab.flattener.is_none() && !app.tab.flat_due, "no walk of the tree");
    }

    /// End to end, as on screen: the watcher's news schedule the re-read of
    /// the folder, and the new file deep down becomes a row, with no walk.
    #[test]
    fn a_file_created_deep_inside_a_flattened_folder_shows_up_by_itself() {
        let (ctx, mut app, dir) = flat_app("app-flat-watch-e2e");
        assert!(!listed(&app).contains(&"new.txt".to_string()));
        std::fs::write(dir.join("sub/deeper/new.txt"), "N").unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !listed(&app).contains(&"new.txt".to_string()) {
            assert!(Instant::now() < deadline, "the flattened view never showed the new file");
            app.refresh_if_changed(&ctx);
            app.poll_reread();
            assert_no_full_walk(&app);
            std::thread::sleep(Duration::from_millis(20));
        }
        let row = app.tab.view.rows.iter().map(|&i| app.tab.view.entry(i)).find(|e| e.name == "new.txt").unwrap().clone();
        assert_eq!(app.tab.view.relative_parent(&row).as_deref(), Some("sub > deeper"), "with its folder dimmed after it");
        assert!(app.tab.view.is_flat(), "still flattened after the reload");
    }

    #[test]
    fn a_file_created_in_a_flattened_folder_shows_up_in_the_background_without_a_walk() {
        let (ctx, mut app, dir) = flat_app("app-flat-reread-new");
        std::fs::write(dir.join("sub/deeper/new.txt"), "N").unwrap();
        changed(&ctx, &mut app, &[dir.join("sub/deeper")]);
        assert!(app.tab.refresher.is_some(), "read again on a thread of its own");
        assert_no_full_walk(&app);
        land_reread(&mut app);
        assert!(listed(&app).contains(&"new.txt".to_string()));
        assert_no_full_walk(&app);
    }

    #[test]
    fn a_file_removed_from_a_flattened_folder_leaves_the_listing_without_a_walk() {
        let (ctx, mut app, dir) = flat_app("app-flat-reread-removed");
        assert!(listed(&app).contains(&"d.txt".to_string()));
        std::fs::remove_file(dir.join("sub/deeper/d.txt")).unwrap();
        changed(&ctx, &mut app, &[dir.join("sub/deeper")]);
        land_reread(&mut app);
        assert!(!listed(&app).contains(&"d.txt".to_string()));
        assert!(listed(&app).contains(&"deeper".to_string()));
        assert_no_full_walk(&app);
    }

    #[test]
    fn a_folder_that_appeared_is_walked_and_what_it_holds_is_listed() {
        let (ctx, mut app, dir) = flat_app("app-flat-reread-fresh");
        std::fs::create_dir_all(dir.join("sub/fresh/more")).unwrap();
        std::fs::write(dir.join("sub/fresh/more/y.txt"), "y").unwrap();
        // Its own news come too, but it is not a folder of the view yet.
        changed(&ctx, &mut app, &[dir.join("sub"), dir.join("sub/fresh"), dir.join("sub/fresh/more")]);
        land_reread(&mut app);
        let names = listed(&app);
        assert!(names.contains(&"fresh".to_string()) && names.contains(&"more".to_string()) && names.contains(&"y.txt".to_string()), "{names:?}");
        assert_no_full_walk(&app);
        // And it is a folder of the view now: a change in it is read again.
        std::fs::write(dir.join("sub/fresh/more/z.txt"), "z").unwrap();
        changed(&ctx, &mut app, &[dir.join("sub/fresh/more")]);
        land_reread(&mut app);
        assert!(listed(&app).contains(&"z.txt".to_string()));
    }

    #[test]
    fn what_a_folder_that_disappeared_held_leaves_the_listing() {
        let (ctx, mut app, dir) = flat_app("app-flat-reread-gone");
        std::fs::remove_dir_all(dir.join("sub/deeper")).unwrap();
        changed(&ctx, &mut app, &[dir.join("sub")]);
        land_reread(&mut app);
        let names = listed(&app);
        assert!(!names.contains(&"deeper".to_string()) && !names.contains(&"d.txt".to_string()), "{names:?}");
        assert_no_full_walk(&app);
        // Made anew, it is a folder that appeared: walked again.
        std::fs::create_dir(dir.join("sub/deeper")).unwrap();
        changed(&ctx, &mut app, &[dir.join("sub")]);
        land_reread(&mut app);
        assert!(listed(&app).contains(&"deeper".to_string()), "made anew");
    }

    #[test]
    fn a_change_in_a_folder_the_view_does_not_list_reads_nothing() {
        let (ctx, mut app, dir) = flat_app("app-flat-reread-unknown");
        changed(&ctx, &mut app, &[dir.parent().unwrap().to_path_buf(), dir.join("nowhere")]);
        assert!(app.tab.refresher.is_none());
        assert_no_full_walk(&app);
    }

    #[test]
    fn a_reread_keeps_the_selection_the_filter_and_the_picks_of_the_view() {
        let (ctx, mut app, dir) = flat_app("app-flat-reread-keeps");
        for c in ".txt".chars() {
            app.tab.view.push_filter(c);
        }
        let row = app.tab.view.rows.iter().position(|&i| app.tab.view.entry(i).name == "b.txt").unwrap();
        app.tab.view.select_row(row);
        std::fs::write(dir.join("sub/deeper/0.txt"), "0").unwrap();
        changed(&ctx, &mut app, &[dir.join("sub/deeper")]);
        land_reread(&mut app);
        assert_eq!(app.tab.view.filter(), ".txt");
        assert_eq!(app.tab.view.selected_entry().map(|e| e.name.as_str()), Some("b.txt"));
        assert!(listed(&app).contains(&"0.txt".to_string()));
    }

    #[test]
    fn lumens_own_rename_in_a_flattened_view_lands_on_the_renamed_entry_without_a_walk() {
        let (ctx, mut app, dir) = flat_app("app-flat-reread-rename");
        let old = dir.join("sub/deeper/d.txt");
        let row = app.tab.view.rows.iter().position(|&i| app.tab.view.entry(i).path == old).unwrap();
        app.tab.view.select_row(row);
        app.finish_rename(&ctx, RenameEdit::new(old.clone(), "renamed.txt", false), false);
        assert_no_full_walk(&app);
        // No wait for the delay: Lumen did it.
        app.refresh_if_changed(&ctx);
        assert!(app.tab.refresher.is_some(), "read again at once");
        land_reread(&mut app);
        assert_eq!(app.tab.view.selected_entry().map(|e| e.path.clone()), Some(dir.join("sub/deeper/renamed.txt")));
        assert!(!app.tab.view.lists(&old));
        assert_no_full_walk(&app);
        // The news the watcher brings after are read again all the same, and land on it too.
        std::thread::sleep(Duration::from_millis(300));
        app.refresh_if_changed(&ctx);
        land_reread(&mut app);
        assert_eq!(app.tab.view.selected_entry().map(|e| e.name.as_str()), Some("renamed.txt"));
        assert_no_full_walk(&app);
    }

    #[test]
    fn the_entry_to_select_waits_for_the_reread_that_lists_it() {
        let (ctx, mut app, dir) = flat_app("app-flat-reread-select-waits");
        let later = dir.join("sub/deeper/later.txt");
        app.tab.reread_select = Some(later.clone());
        std::fs::write(dir.join("sub/deeper/other.txt"), "O").unwrap();
        changed(&ctx, &mut app, &[dir.join("sub")]);
        land_reread(&mut app);
        assert_eq!(app.tab.reread_select.as_ref(), Some(&later), "not listed yet: kept");
        std::fs::write(&later, "L").unwrap();
        changed(&ctx, &mut app, &[dir.join("sub/deeper")]);
        land_reread(&mut app);
        assert_eq!(app.tab.view.selected_entry().map(|e| e.path.clone()), Some(later));
        assert_eq!(app.tab.reread_select, None, "and done with");
    }

    #[test]
    fn a_new_file_made_by_lumen_in_a_flattened_view_is_selected_and_renamed_without_a_walk() {
        let (ctx, mut app, dir) = flat_app("app-flat-reread-new-file");
        app.new_file(&ctx, None);
        assert_no_full_walk(&app);
        app.refresh_if_changed(&ctx);
        land_reread(&mut app);
        let edit = app.rename.as_ref().expect("the new file is open for a name");
        assert_eq!(edit.path.parent(), Some(dir.as_path()));
        assert_eq!(app.tab.view.selected_entry().map(|e| e.path.clone()), Some(edit.path.clone()));
        assert!(app.tab.rename_after_load.is_none());
        assert_no_full_walk(&app);
    }

    #[test]
    fn a_new_folder_made_by_lumen_in_a_flattened_view_is_selected_and_renamed_without_a_walk() {
        let (ctx, mut app, dir) = flat_app("app-flat-reread-new-folder");
        app.new_folder(&ctx);
        assert_no_full_walk(&app);
        app.refresh_if_changed(&ctx);
        land_reread(&mut app);
        let edit = app.rename.as_ref().expect("the new folder is open for a name");
        assert_eq!(edit.path.parent(), Some(dir.as_path()));
        assert_eq!(app.tab.view.selected_entry().map(|e| e.path.clone()), Some(edit.path.clone()));
        assert_no_full_walk(&app);
    }

    #[test]
    fn entries_removed_by_lumen_from_a_flattened_view_leave_it_without_a_walk() {
        let (ctx, mut app, dir) = flat_app("app-flat-reread-remove");
        let gone = dir.join("sub/deeper/d.txt");
        app.remove_all(&ctx, vec![gone.clone(), dir.join("a.txt")], Some(dir.join("b.txt")), fs::ops::delete_forever);
        assert_no_full_walk(&app);
        app.refresh_if_changed(&ctx);
        land_reread(&mut app);
        assert!(!app.tab.view.lists(&gone) && !app.tab.view.lists(&dir.join("a.txt")));
        assert_eq!(app.tab.view.selected_entry().map(|e| e.name.as_str()), Some("b.txt"), "lands where it was told");
        assert_no_full_walk(&app);
    }

    #[test]
    fn a_failed_removal_in_a_flattened_view_tells_its_error_once_the_reread_lands() {
        let (ctx, mut app, dir) = flat_app("app-flat-reread-error");
        let missing = dir.join("sub/deeper/missing.txt");
        app.remove_all(&ctx, vec![missing], None, fs::ops::delete_forever);
        assert!(app.tab.view.error.is_none(), "told once the view is read again");
        app.refresh_if_changed(&ctx);
        land_reread(&mut app);
        assert!(app.tab.view.error.is_some());
        assert!(app.tab.error_after_load.is_none());
        assert_no_full_walk(&app);
    }

    #[test]
    fn a_flattened_view_whose_folders_are_not_watched_reloads_after_lumens_own_changes() {
        let (ctx, mut app, _dir) = flat_app("app-flat-reread-refused");
        app.tab.flat_refused = true;
        app.new_folder(&ctx);
        assert!(app.tab.lister.is_pending(app.tab.shown_id), "as before: the folder is listed again");
        assert!(app.tab.refresher.is_none());
        land(&mut app);
        assert!(app.tab.flat_due, "and walked again");
    }

    #[test]
    fn a_folder_not_flattened_reloads_after_lumens_own_changes_as_before() {
        let (ctx, mut app, _dir) = app_in("app-reread-not-flat");
        app.new_folder(&ctx);
        assert!(app.tab.lister.is_pending(app.tab.shown_id));
        assert!(app.tab.refresher.is_none());
        land(&mut app);
        assert!(app.rename.is_some(), "the new folder is open for a name");
        assert!(!app.tab.flat_due);
    }

    #[test]
    fn a_folder_not_flattened_reloads_after_a_change_on_disk_as_before() {
        let (ctx, mut app, dir) = app_in("app-reread-not-flat-news");
        changed(&ctx, &mut app, std::slice::from_ref(&dir));
        assert!(app.tab.lister.is_pending(app.tab.shown_id));
        assert!(app.tab.refresher.is_none());
    }

    #[test]
    fn news_of_everything_walk_the_whole_flattened_tree_again() {
        let (ctx, mut app, _dir) = flat_app("app-flat-reread-all");
        app.refresh.note_news(Instant::now() - REFRESH_DELAY, News::All);
        app.refresh_if_changed(&ctx);
        assert!(app.tab.lister.is_pending(app.tab.shown_id), "the folder is listed again");
        assert!(app.tab.refresher.is_none());
        land(&mut app);
        land_flat(&ctx, &mut app);
        assert!(listed(&app).contains(&"d.txt".to_string()), "walked again");
    }

    #[test]
    fn news_of_too_many_folders_walk_the_whole_flattened_tree_again() {
        let (ctx, mut app, dir) = flat_app("app-flat-reread-many");
        let folders: Vec<PathBuf> = (0..=fs::watch::NEWS_LIMIT).map(|i| dir.join(format!("sub/d{i}"))).collect();
        changed(&ctx, &mut app, &folders);
        assert!(app.tab.lister.is_pending(app.tab.shown_id));
        assert!(app.tab.refresher.is_none());
    }

    #[test]
    fn news_of_many_files_in_one_folder_re_read_only_that_folder() {
        let (ctx, mut app, dir) = flat_app("app-flat-reread-many-files");
        let files: Vec<PathBuf> = (0..=fs::watch::NEWS_LIMIT).map(|i| dir.join(format!("sub/f{i}.o"))).collect();
        changed_touching(&ctx, &mut app, &[dir.join("sub")], &files);
        assert!(!app.tab.lister.is_pending(app.tab.shown_id), "no walk of the whole tree");
        assert!(app.tab.refresher.is_some());
    }

    #[test]
    fn f5_walks_the_whole_flattened_tree_again() {
        let (ctx, mut app, dir) = flat_app("app-flat-reread-f5");
        std::fs::write(dir.join("sub/deeper/new.txt"), "N").unwrap();
        app.handle_action(&ctx, Action::Reload);
        assert!(app.tab.lister.is_pending(app.tab.shown_id));
        land(&mut app);
        land_flat(&ctx, &mut app);
        assert!(listed(&app).contains(&"new.txt".to_string()));
    }

    #[test]
    fn the_menus_refresh_walks_the_whole_flattened_tree_again() {
        let (ctx, mut app, _dir) = flat_app("app-flat-reread-refresh");
        app.run_command(&ctx, Command::Refresh);
        assert!(app.tab.lister.is_pending(app.tab.shown_id));
        land(&mut app);
        assert!(app.tab.flat_due);
    }

    #[test]
    fn f5_drops_a_reread_running() {
        let (ctx, mut app, dir) = flat_app("app-flat-reread-f5-running");
        changed(&ctx, &mut app, &[dir.join("sub")]);
        assert!(app.tab.refresher.is_some());
        app.handle_action(&ctx, Action::Reload);
        assert!(app.tab.refresher.is_none());
        assert!(app.tab.lister.is_pending(app.tab.shown_id), "the whole tree is walked");
    }

    #[test]
    fn ctrl_e_drops_a_reread_running() {
        let (ctx, mut app, dir) = flat_app("app-flat-reread-ctrl-e");
        changed(&ctx, &mut app, &[dir.join("sub")]);
        assert!(app.tab.refresher.is_some());
        app.handle_action(&ctx, Action::ToggleFlat);
        assert!(app.tab.refresher.is_none());
        assert!(!app.tab.view.is_flat());
    }

    #[test]
    fn opening_another_folder_drops_a_reread_running() {
        let (ctx, mut app, dir) = flat_app("app-flat-reread-navigate");
        changed(&ctx, &mut app, &[dir.join("sub")]);
        assert!(app.tab.refresher.is_some());
        app.navigate(&ctx, dir.join("sub"), None);
        land(&mut app);
        assert!(app.tab.refresher.is_none());
        assert!(!app.tab.view.is_flat());
    }

    #[test]
    fn a_change_waits_while_a_reread_runs() {
        let (ctx, mut app, dir) = flat_app("app-flat-reread-busy");
        changed(&ctx, &mut app, &[dir.join("sub")]);
        let first = app.tab.refresher.is_some();
        std::fs::write(dir.join("sub/deeper/later.txt"), "L").unwrap();
        changed(&ctx, &mut app, &[dir.join("sub/deeper")]);
        assert!(first && !app.tab.lister.is_pending(app.tab.shown_id), "no walk");
        // Whatever the first re-read read, the second one lands too.
        let deadline = Instant::now() + Duration::from_secs(10);
        while !listed(&app).contains(&"later.txt".to_string()) {
            assert!(Instant::now() < deadline, "the change that waited was never read");
            app.poll_reread();
            std::thread::sleep(REFRESH_DELAY / 4);
            app.refresh_if_changed(&ctx);
        }
        assert_no_full_walk(&app);
    }

    /// Lets the watcher deliver what it saw, then forgets it: the news of an
    /// earlier change were taken already, as when a re-read started.
    fn drain_news(app: &mut LumenApp) {
        std::thread::sleep(Duration::from_millis(300));
        app.watcher.take_news();
    }

    /// Runs the frames until `name` is a row, whatever it takes: a reload, a walk or a re-read.
    fn wait_listed(ctx: &egui::Context, app: &mut LumenApp, name: &str) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !listed(app).contains(&name.to_string()) {
            assert!(Instant::now() < deadline, "{name} never showed up: {:?}", listed(app));
            app.refresh_if_changed(ctx);
            if app.tab.lister.is_pending(app.tab.shown_id) {
                land(app);
            }
            app.walk_flat(ctx);
            app.poll_flat(ctx);
            app.poll_reread();
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Runs the frames that follow, whatever they take (a reload, a walk, a re-read), until `done`.
    fn run_until(ctx: &egui::Context, app: &mut LumenApp, what: &str, done: impl Fn(&LumenApp) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !done(app) {
            assert!(Instant::now() < deadline, "{what}: {:?}", listed(app));
            app.refresh_if_changed(ctx);
            if app.tab.lister.is_pending(app.tab.shown_id) {
                land(app);
            }
            app.walk_flat(ctx);
            app.poll_flat(ctx);
            app.poll_reread();
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// `folders` changed on disk, with `touched` made, removed or renamed in them.
    fn changed_touching(ctx: &egui::Context, app: &mut LumenApp, folders: &[PathBuf], touched: &[PathBuf]) {
        let news = News::Folders { folders: folders.iter().cloned().collect(), touched: touched.iter().cloned().collect() };
        app.refresh.note_news(Instant::now() - REFRESH_DELAY, news);
        app.refresh_if_changed(ctx);
    }

    /// An `app_in` folder with `sub/deeper/d.txt` and `sub/other/o.txt`, flattened and landed.
    fn flat_app_with_two_folders(name: &str) -> (egui::Context, LumenApp, PathBuf) {
        let (ctx, mut app, dir) = app_in(name);
        std::fs::create_dir_all(dir.join("sub/deeper")).unwrap();
        std::fs::create_dir_all(dir.join("sub/other")).unwrap();
        std::fs::write(dir.join("sub/deeper/d.txt"), "D").unwrap();
        std::fs::write(dir.join("sub/other/o.txt"), "O").unwrap();
        app.handle_action(&ctx, Action::ToggleFlat);
        land_flat(&ctx, &mut app);
        app.watcher.settle();
        app.watcher.take_news();
        (ctx, app, dir)
    }

    #[test]
    fn a_folder_replaced_by_another_of_the_same_name_shows_what_the_new_one_holds() {
        let (ctx, mut app, dir) = flat_app_with_two_folders("app-flat-replaced");
        let made_anew = app.watcher.generation();
        std::fs::rename(dir.join("sub/deeper"), dir.join("sub/deeper.old")).unwrap();
        std::fs::rename(dir.join("sub/other"), dir.join("sub/deeper")).unwrap();
        run_until(&ctx, &mut app, "the folder made anew never showed what it holds", |app| app.tab.view.lists(&dir.join("sub/deeper/o.txt")) && app.tab.refresher.is_none());
        assert!(!app.tab.view.lists(&dir.join("sub/deeper/d.txt")), "what the old one held left");
        assert!(app.tab.view.lists(&dir.join("sub/deeper.old/d.txt")), "and is where it moved to");
        assert!(!app.tab.view.lists(&dir.join("sub/other/o.txt")));
        assert_no_full_walk(&app);
        assert!(app.watcher.generation() > made_anew, "the folders are watched afresh");
    }

    #[test]
    fn a_folder_removed_and_made_anew_shows_what_the_new_one_holds() {
        let (ctx, mut app, dir) = flat_app_with_two_folders("app-flat-replaced-rm");
        std::fs::remove_dir_all(dir.join("sub/deeper")).unwrap();
        std::fs::create_dir(dir.join("sub/deeper")).unwrap();
        std::fs::write(dir.join("sub/deeper/n.txt"), "N").unwrap();
        run_until(&ctx, &mut app, "the folder made anew never showed what it holds", |app| app.tab.view.lists(&dir.join("sub/deeper/n.txt")) && app.tab.refresher.is_none());
        assert!(!app.tab.view.lists(&dir.join("sub/deeper/d.txt")));
        assert_no_full_walk(&app);
    }

    #[test]
    fn the_news_of_a_replaced_folder_are_enough_to_show_what_the_new_one_holds() {
        let (ctx, mut app, dir) = flat_app_with_two_folders("app-flat-replaced-fed");
        std::fs::remove_dir_all(dir.join("sub/deeper")).unwrap();
        std::fs::create_dir(dir.join("sub/deeper")).unwrap();
        std::fs::write(dir.join("sub/deeper/n.txt"), "N").unwrap();
        app.watcher.take_news();
        let (sub, deeper) = (dir.join("sub"), dir.join("sub/deeper"));
        changed_touching(&ctx, &mut app, &[sub], &[deeper]);
        assert!(app.tab.refresher.is_some());
        land_reread(&mut app);
        assert!(app.tab.view.lists(&dir.join("sub/deeper/n.txt")) && !app.tab.view.lists(&dir.join("sub/deeper/d.txt")));
        assert_no_full_walk(&app);
    }

    #[test]
    fn a_file_added_inside_a_walked_folder_reads_it_again_but_does_not_walk_it() {
        let (ctx, mut app, dir) = flat_app_with_two_folders("app-flat-not-rewalked");
        let before = app.watcher.generation();
        std::fs::write(dir.join("sub/deeper/new.txt"), "N").unwrap();
        app.watcher.take_news();
        let (deeper, new) = (dir.join("sub/deeper"), dir.join("sub/deeper/new.txt"));
        changed_touching(&ctx, &mut app, &[deeper], &[new]);
        assert!(app.tab.refresher.is_some());
        land_reread(&mut app);
        assert!(app.tab.view.lists(&dir.join("sub/deeper/new.txt")));
        assert_eq!(app.watcher.generation(), before, "no folder was walked again: the watches are not touched");
        assert_no_full_walk(&app);
    }

    #[test]
    fn a_rename_by_lumen_over_a_folder_replaces_what_it_held_in_the_view() {
        let (ctx, mut app, dir) = flat_app_with_two_folders("app-flat-replaced-own");
        // The old `deeper` is moved aside, then `other` is renamed to take its name.
        std::fs::rename(dir.join("sub/deeper"), dir.join("sub/deeper.old")).unwrap();
        app.finish_rename(&ctx, RenameEdit::new(dir.join("sub/other"), "deeper", true), false);
        app.refresh_if_changed(&ctx);
        land_reread(&mut app);
        assert!(app.tab.view.lists(&dir.join("sub/deeper/o.txt")));
        assert!(!app.tab.view.lists(&dir.join("sub/deeper/d.txt")));
        assert_eq!(app.tab.view.selected_entry().map(|e| e.path.clone()), Some(dir.join("sub/deeper")));
        assert_no_full_walk(&app);
    }

    #[test]
    fn ctrl_e_off_keeps_the_entry_renamed_meanwhile_selected() {
        let (ctx, mut app, dir) = flat_app("app-flat-toggle-rename");
        let a = app.tab.view.row_of_path(&dir.join("a.txt")).unwrap();
        app.tab.view.select_row(a);
        app.finish_rename(&ctx, RenameEdit::new(dir.join("a.txt"), "renamed.txt", false), false);
        app.handle_action(&ctx, Action::ToggleFlat);
        assert!(!app.tab.view.is_flat());
        run_until(&ctx, &mut app, "the view never settled", |app| {
            !app.tab.lister.is_pending(app.tab.shown_id) && app.tab.refresher.is_none() && app.tab.view.lists(&dir.join("renamed.txt"))
        });
        assert_eq!(app.tab.view.selected_entry().map(|e| e.name.as_str()), Some("renamed.txt"));
    }

    #[test]
    fn ctrl_e_off_keeps_the_folder_made_meanwhile_selected_and_open_for_its_name() {
        let (ctx, mut app, dir) = flat_app("app-flat-toggle-new-folder");
        app.new_folder(&ctx);
        app.handle_action(&ctx, Action::ToggleFlat);
        run_until(&ctx, &mut app, "the new folder never opened for its name", |app| app.rename.is_some());
        let edit = app.rename.as_ref().unwrap();
        assert_eq!(edit.path.parent(), Some(dir.as_path()));
        assert_eq!(app.tab.view.selected_entry().map(|e| e.path.clone()), Some(edit.path.clone()));
        assert!(!app.tab.view.is_flat());
    }

    #[test]
    fn ctrl_e_on_other_folders_keeps_the_folder_made_meanwhile_selected_and_open_for_its_name() {
        let (ctx, mut app, dir) = app_in("app-flat-toggle-roots");
        std::fs::create_dir(dir.join("other")).unwrap();
        app.tab.view.apply_refresh(listing_of(&dir));
        let a = app.tab.view.row_of_path(&dir.join("a.txt")).unwrap();
        app.tab.view.select_row(a);
        let sub = app.tab.view.row_of_path(&dir.join("sub")).unwrap();
        app.tab.view.toggle_pick(sub);
        app.handle_action(&ctx, Action::ToggleFlat);
        land_flat(&ctx, &mut app);
        app.watcher.settle();
        app.watcher.take_news();
        app.new_folder(&ctx);
        // Another folder picked: Ctrl+E lists what it holds too.
        let a = app.tab.view.row_of_path(&dir.join("a.txt")).unwrap();
        app.tab.view.select_row(a);
        let other = app.tab.view.row_of_path(&dir.join("other")).unwrap();
        app.tab.view.toggle_pick(other);
        app.handle_action(&ctx, Action::ToggleFlat);
        assert_eq!(app.tab.view.flat_roots(), [dir.join("sub"), dir.join("other")]);
        // The picks did their part (several entries picked cannot be renamed).
        app.tab.view.drop_picks();
        run_until(&ctx, &mut app, "the new folder never opened for its name", |app| app.rename.is_some());
        let edit = app.rename.as_ref().unwrap();
        assert_eq!(app.tab.view.selected_entry().map(|e| e.path.clone()), Some(edit.path.clone()));
        assert!(app.tab.view.is_flat(), "still flattened");
    }

    #[test]
    fn a_change_in_the_open_folder_is_not_lost_when_ctrl_e_turns_the_view_off_during_its_reread() {
        let (ctx, mut app, dir) = flat_app("app-flat-reread-lost-off");
        std::fs::write(dir.join("top-new.txt"), "T").unwrap();
        drain_news(&mut app);
        changed(&ctx, &mut app, std::slice::from_ref(&dir));
        assert!(app.tab.refresher.is_some(), "read again");
        app.handle_action(&ctx, Action::ToggleFlat);
        assert!(!app.tab.view.is_flat());
        assert!(app.tab.refresher.is_none());
        wait_listed(&ctx, &mut app, "top-new.txt");
    }

    #[test]
    fn a_change_in_the_open_folder_is_not_lost_when_ctrl_e_lists_more_folders_during_its_reread() {
        let (ctx, mut app, dir) = app_in("app-flat-reread-lost-picked");
        std::fs::create_dir(dir.join("other")).unwrap();
        app.tab.view.apply_refresh(listing_of(&dir));
        let a = app.tab.view.row_of_path(&dir.join("a.txt")).unwrap();
        app.tab.view.select_row(a);
        let sub = app.tab.view.row_of_path(&dir.join("sub")).unwrap();
        app.tab.view.toggle_pick(sub);
        app.handle_action(&ctx, Action::ToggleFlat);
        land_flat(&ctx, &mut app);
        app.watcher.settle();
        // Another folder picked: Ctrl+E adds what it holds.
        app.tab.view.drop_picks();
        let a = app.tab.view.row_of_path(&dir.join("a.txt")).unwrap();
        app.tab.view.select_row(a);
        let other = app.tab.view.row_of_path(&dir.join("other")).unwrap();
        app.tab.view.toggle_pick(other);
        std::fs::write(dir.join("top-new.txt"), "T").unwrap();
        drain_news(&mut app);
        changed(&ctx, &mut app, std::slice::from_ref(&dir));
        assert!(app.tab.refresher.is_some(), "read again");
        app.handle_action(&ctx, Action::ToggleFlat);
        assert_eq!(app.tab.view.flat_roots(), [dir.join("sub"), dir.join("other")]);
        wait_listed(&ctx, &mut app, "top-new.txt");
        assert!(app.tab.view.is_flat(), "still flattened");
    }

    #[test]
    fn a_new_folder_is_open_for_its_name_though_an_earlier_reread_lands_first() {
        let (ctx, mut app, dir) = flat_app("app-flat-reread-rename-late");
        std::fs::write(dir.join("sub/deeper/ext.txt"), "E").unwrap();
        drain_news(&mut app);
        changed(&ctx, &mut app, &[dir.join("sub/deeper")]);
        assert!(app.tab.refresher.is_some(), "another program's change is being read");
        app.new_folder(&ctx);
        app.refresh_if_changed(&ctx);
        // The first one lands: it is not the one that shows the new folder.
        land_reread(&mut app);
        assert!(listed(&app).contains(&"ext.txt".to_string()));
        let deadline = Instant::now() + Duration::from_secs(10);
        while app.rename.is_none() {
            assert!(Instant::now() < deadline, "the new folder never opened for its name");
            app.refresh_if_changed(&ctx);
            app.poll_reread();
            std::thread::sleep(Duration::from_millis(20));
        }
        let edit = app.rename.as_ref().unwrap();
        assert_eq!(edit.path.parent(), Some(dir.as_path()));
        assert_eq!(app.tab.view.selected_entry().map(|e| e.path.clone()), Some(edit.path.clone()));
        assert_no_full_walk(&app);
    }

    #[test]
    fn the_error_of_a_failed_removal_waits_for_the_reread_started_after_it() {
        let (ctx, mut app, dir) = flat_app("app-flat-reread-error-late");
        std::fs::write(dir.join("sub/deeper/ext.txt"), "E").unwrap();
        drain_news(&mut app);
        changed(&ctx, &mut app, &[dir.join("sub/deeper")]);
        app.remove_all(&ctx, vec![dir.join("sub/deeper/missing.txt")], None, fs::ops::delete_forever);
        app.refresh_if_changed(&ctx);
        land_reread(&mut app);
        assert!(app.tab.view.error.is_none(), "the first re-read began before the removal");
        let deadline = Instant::now() + Duration::from_secs(10);
        while app.tab.view.error.is_none() {
            assert!(Instant::now() < deadline, "the error was never told");
            app.refresh_if_changed(&ctx);
            app.poll_reread();
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn escape_during_the_walk_keeps_the_new_folder_made_meanwhile_selected_and_open_for_its_name() {
        let (ctx, mut app, dir) = app_in("app-flat-escape-new-folder");
        app.handle_action(&ctx, Action::ToggleFlat);
        app.walk_flat(&ctx);
        assert!(app.tab.flattener.is_some(), "walking");
        app.new_folder(&ctx);
        app.handle_action(&ctx, Action::Cancel);
        assert!(!app.tab.view.is_flat(), "the folder alone");
        app.refresh_if_changed(&ctx);
        if app.tab.lister.is_pending(app.tab.shown_id) {
            land(&mut app);
        }
        let edit = app.rename.as_ref().expect("the new folder is open for its name");
        assert_eq!(edit.path.parent(), Some(dir.as_path()));
        assert_eq!(app.tab.view.selected_entry().map(|e| e.path.clone()), Some(edit.path.clone()));
    }

    #[test]
    fn escape_stops_the_flatten_walk_and_lists_the_folder_alone() {
        let (ctx, mut app, _dir) = app_in("app-flat-escape");
        app.handle_action(&ctx, Action::ToggleFlat);
        app.walk_flat(&ctx);
        assert!(app.walking().is_some_and(|text| text.starts_with("Listing subfolders… ")), "the status island tells the walk");
        app.handle_action(&ctx, Action::Cancel);
        assert!(app.tab.flattener.is_none(), "the walk is stopped");
        assert!(!app.tab.view.is_flat(), "the folder alone");
        assert!(!app.tab.flat_due, "and no walk starts again");
        assert_eq!(app.notice.as_deref(), Some("Listing cancelled"));
        assert_eq!(app.walking(), None);
    }

    #[test]
    fn escape_with_no_walk_running_does_not_unflatten_the_view() {
        let (ctx, mut app, _dir) = app_in("app-flat-escape-idle");
        app.handle_action(&ctx, Action::ToggleFlat);
        land_flat(&ctx, &mut app);
        app.handle_action(&ctx, Action::Cancel);
        assert!(app.tab.view.is_flat());
        assert_eq!(app.notice, None);
    }

    #[test]
    fn a_change_while_the_flatten_walk_runs_waits_for_it_to_land() {
        let (ctx, mut app, _dir) = app_in("app-flat-busy");
        app.handle_action(&ctx, Action::ToggleFlat);
        app.walk_flat(&ctx);
        assert!(app.tab.flattener.is_some(), "walking");
        // A change already due.
        app.refresh.note_news(Instant::now() - REFRESH_DELAY, News::All);
        app.refresh_if_changed(&ctx);
        assert!(!app.tab.lister.is_pending(app.tab.shown_id), "no reload restarts the walk");
        land_flat(&ctx, &mut app);
        std::thread::sleep(REFRESH_DELAY);
        app.refresh_if_changed(&ctx);
        assert!(app.tab.lister.is_pending(app.tab.shown_id), "the change reloads once the walk landed");
    }

    /// S13: ordering a huge walk takes seconds, so the frame that lands it does none of it.
    #[test]
    fn a_flatten_walk_lands_without_ordering_it_on_the_ui_thread() {
        let (ctx, mut app, dir) = app_in("app-flat-off-ui");
        std::fs::write(dir.join("sub/c.txt"), "C").unwrap();
        app.handle_action(&ctx, Action::ToggleFlat);
        let before = LAID_OUT.get();
        land_flat(&ctx, &mut app);
        assert_eq!(listed(&app), ["sub", "a.txt", "b.txt", "c.txt"]);
        assert_eq!(LAID_OUT.get(), before, "ordered on the UI thread");
    }

    /// S13: the rows are made for the sort, the filter and the hidden files as they are when the walk lands.
    #[test]
    fn what_changes_while_a_flatten_walk_runs_is_honoured_when_it_lands() {
        let (ctx, mut app, dir) = app_in("app-flat-off-ui-changed");
        for name in ["c.txt", ".hidden.txt", "other.md"] {
            std::fs::write(dir.join("sub").join(name), "C").unwrap();
        }
        app.handle_action(&ctx, Action::ToggleFlat);
        let hold = fs::flat::held::hold(&dir);
        app.walk_flat(&ctx);
        assert!(eventually(|| fs::flat::held::is_waiting(&dir)), "the walk read everything");
        app.tab.view.toggle_hidden();
        app.tab.view.sort_by(SortColumn::Name);
        assert!(app.tab.view.sort.descending, "Name was the column: it flips");
        for c in "txt".chars() {
            app.tab.view.push_filter(c);
        }
        app.tab.view.select_prefix("a.txt", None);
        let before = LAID_OUT.get();
        drop(hold);
        land_flat(&ctx, &mut app);
        assert_eq!(listed(&app), ["c.txt", "b.txt", "a.txt", ".hidden.txt"]);
        assert_eq!(app.tab.view.selected_entry().map(|e| e.name.as_str()), Some("a.txt"), "the cursor stays on its entry");
        assert_eq!(LAID_OUT.get(), before, "ordered on the UI thread");
    }

    /// S12 and S13: a change told while the rows are laid out again shows once they land.
    #[test]
    fn a_change_while_a_flatten_walk_is_laid_out_again_shows_once_it_lands() {
        let (ctx, mut app, dir) = app_in("app-flat-again-change");
        app.handle_action(&ctx, Action::ToggleFlat);
        let hold = fs::flat::held::hold(&dir);
        app.walk_flat(&ctx);
        assert!(eventually(|| fs::flat::held::is_waiting(&dir)), "the walk read everything");
        app.poll_flat(&ctx);
        app.watcher.settle();
        app.tab.view.sort_by(SortColumn::Name);
        let sorted = app.tab.view.layout_generation();
        drop(hold);
        // Time for the walk's thread to lay out and send what no longer fits.
        std::thread::sleep(Duration::from_millis(300));
        app.poll_flat(&ctx);
        assert!(app.tab.flattener.is_some(), "laid out again, still a walk running");
        assert_eq!(app.tab.view.layout_generation(), sorted, "nothing landed");
        std::fs::write(dir.join("sub/new.txt"), "N").unwrap();
        assert!(
            eventually(|| {
                app.refresh_if_changed(&ctx);
                app.refresh.wait(Instant::now()).is_some()
            }),
            "the change was told"
        );
        assert!(app.tab.flattener.is_some(), "it waits");
        wait_listed(&ctx, &mut app, "new.txt");
    }

    /// S12: a folder the walk read is watched while the walk runs, so a
    /// change in it shows once the walk lands, with no F5.
    #[test]
    fn a_change_in_a_folder_already_walked_shows_once_the_walk_lands() {
        let (ctx, mut app, dir) = app_in("app-flat-watch-walking");
        app.handle_action(&ctx, Action::ToggleFlat);
        let hold = fs::flat::held::hold(&dir);
        app.walk_flat(&ctx);
        assert!(eventually(|| fs::flat::held::is_waiting(&dir)), "the walk read everything");
        // A frame while it runs, and the watch thread done with what it was told.
        app.poll_flat(&ctx);
        assert!(app.tab.flattener.is_some(), "still walking");
        app.watcher.settle();
        std::fs::write(dir.join("sub/new.txt"), "N").unwrap();
        assert!(
            eventually(|| {
                app.refresh_if_changed(&ctx);
                app.refresh.wait(Instant::now()).is_some()
            }),
            "the change in the walked folder was told while walking"
        );
        assert!(app.tab.flattener.is_some(), "the change does not restart the walk");
        drop(hold);
        land_flat(&ctx, &mut app);
        let deadline = Instant::now() + Duration::from_secs(10);
        while !listed(&app).contains(&"new.txt".to_string()) {
            assert!(Instant::now() < deadline, "the new file never showed");
            app.refresh_if_changed(&ctx);
            app.poll_reread();
            assert_no_full_walk(&app);
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn a_flattened_folder_with_more_folders_than_the_limit_is_listed_but_not_watched() {
        let (ctx, mut app, dir) = app_in("app-flat-too-many");
        for i in 0..fs::watch::WATCH_LIMIT {
            std::fs::create_dir(dir.join(format!("sub/d{i}"))).unwrap();
        }
        app.handle_action(&ctx, Action::ToggleFlat);
        land_flat(&ctx, &mut app);
        assert!(app.tab.view.lists(&dir.join("sub/d0")), "listed all the same");
        assert_eq!(app.notice.as_deref(), Some("Too many folders to watch: press F5 to refresh"));
        app.watcher.settle();
        std::fs::write(dir.join("top.txt"), "").unwrap();
        std::fs::write(dir.join("sub/d0/x.txt"), "").unwrap();
        std::thread::sleep(Duration::from_millis(300));
        app.refresh_if_changed(&ctx);
        std::thread::sleep(REFRESH_DELAY);
        app.refresh_if_changed(&ctx);
        assert!(!app.tab.lister.is_pending(app.tab.shown_id), "no reload walks them all again");
    }

    // Not on Windows: there the flattened tree is one watch all the way down, so no
    // folder named `full` is ever watched on its own for the stub to refuse.
    #[cfg(not(windows))]
    #[test]
    fn a_refusal_from_the_watch_thread_shows_the_notice_on_the_next_check() {
        let (ctx, mut app, dir) = app_in("app-flat-refused-later");
        std::fs::create_dir(dir.join("sub/full")).unwrap();
        app.watcher = Watcher::start::<fs::watch::tests::Full>(|| {});
        let hold = app.watcher.hold();
        app.handle_action(&ctx, Action::ToggleFlat);
        land_flat(&ctx, &mut app);
        assert_eq!(app.notice, None, "the watch thread has not refused yet");
        drop(hold);
        app.watcher.settle();
        app.refresh_if_changed(&ctx);
        assert_eq!(app.notice.as_deref(), Some("Too many folders to watch: press F5 to refresh"));
        assert!(app.tab.flat_refused);
    }

    #[test]
    fn a_walk_of_roots_no_longer_listed_lands_nowhere() {
        let (ctx, mut app, dir) = app_in("app-flat-stale-walk");
        std::fs::create_dir(dir.join("sub/deeper")).unwrap();
        app.handle_action(&ctx, Action::ToggleFlat);
        app.walk_flat(&ctx);
        let ordered = app.watcher.generation();
        // Other roots listed meanwhile, without a walk of their own.
        app.tab.view.set_flat(vec![dir.join("sub")]);
        land_flat(&ctx, &mut app);
        assert!(app.tab.flat_folders.is_empty(), "its folders are not taken");
        assert_eq!(app.watcher.generation(), ordered, "nor watched");
        assert!(!app.tab.view.lists(&dir.join("sub/deeper")), "nor listed");
    }

    #[test]
    fn a_reload_of_a_flattened_folder_keeps_its_subfolders_watched_until_the_walk() {
        let (ctx, mut app, dir) = app_in("app-flat-reload-watch");
        std::fs::create_dir(dir.join("sub/deeper")).unwrap();
        app.handle_action(&ctx, Action::ToggleFlat);
        land_flat(&ctx, &mut app);
        app.handle_action(&ctx, Action::Reload);
        land(&mut app);
        assert!(app.tab.flattener.is_none() && app.tab.flat_due, "listed, its walk not started yet");
        app.watcher.settle();
        std::fs::write(dir.join("sub/deeper/new.txt"), "").unwrap();
        // News left from before name other folders: only this write names `sub/deeper`.
        // Told apart by where they lead: the system may spell the path another way.
        let deeper = dir.join("sub/deeper").canonicalize().unwrap();
        let is_deeper = |folder: &PathBuf| folder.canonicalize().is_ok_and(|f| f == deeper);
        let told = || matches!(app.watcher.take_news(), Some(fs::watch::News::Folders { folders, .. }) if folders.iter().any(is_deeper));
        assert!(eventually(told), "a subfolder is still watched");
    }

    #[test]
    fn a_flattened_folder_at_the_limit_is_watched() {
        let (ctx, mut app, dir) = app_in("app-flat-at-limit");
        // `sub` and these: the limit, not one more.
        for i in 1..fs::watch::WATCH_LIMIT {
            std::fs::create_dir(dir.join(format!("sub/d{i}"))).unwrap();
        }
        app.handle_action(&ctx, Action::ToggleFlat);
        land_flat(&ctx, &mut app);
        assert_eq!(app.notice, None);
        app.watcher.settle();
        // Some 5,000 system watches: a machine with fewer to spare refuses them, as Lumen should.
        // Lumen's own limit refuses at once, in `watch`, so the notice above already caught an
        // off-by-one; only the system refusing later lands here.
        if app.watcher.take_refused() {
            eprintln!("skipped: the system has fewer than {} watches to spare", fs::watch::WATCH_LIMIT);
            return;
        }
        std::fs::write(dir.join("sub/d1/x.txt"), "").unwrap();
        assert!(eventually(|| app.watcher.take_changed()), "a change deep inside reloads the view");
    }

    #[test]
    fn a_flattened_folder_reloaded_after_a_change_walks_again() {
        let (ctx, mut app, dir) = app_in("app-flat-reload");
        app.handle_action(&ctx, Action::ToggleFlat);
        land_flat(&ctx, &mut app);
        std::fs::write(dir.join("sub/new.txt"), "N").unwrap();
        app.navigate_as(&ctx, NavKind::Refresh, dir.clone(), None);
        land(&mut app);
        land_flat(&ctx, &mut app);
        assert!(app.tab.view.lists(&dir.join("sub/new.txt")));
    }

    #[test]
    fn ctrl_e_on_picked_folders_lists_only_what_they_hold() {
        let (ctx, mut app, dir) = app_in("app-flat-partial");
        std::fs::create_dir(dir.join("other")).unwrap();
        std::fs::write(dir.join("sub/c.txt"), "C").unwrap();
        std::fs::write(dir.join("other/o.txt"), "O").unwrap();
        app.tab.view.apply_refresh(listing_of(&dir));
        // A click on a file, then a Ctrl+click on `sub` (the first one keeps the cursor row picked).
        let a = app.tab.view.row_of_path(&dir.join("a.txt")).unwrap();
        app.tab.view.select_row(a);
        let sub = app.tab.view.row_of_path(&dir.join("sub")).unwrap();
        app.tab.view.toggle_pick(sub);
        app.handle_action(&ctx, Action::ToggleFlat);
        land_flat(&ctx, &mut app);
        assert!(app.tab.view.lists(&dir.join("sub/c.txt")));
        assert!(!app.tab.view.lists(&dir.join("other/o.txt")), "a folder not picked stays folded");
        assert_eq!(app.tab.view.rows.len(), 5, "other, sub, a.txt, b.txt, c.txt");
        // The same folders again: the folder alone.
        app.handle_action(&ctx, Action::ToggleFlat);
        assert!(!app.tab.view.is_flat());
        assert_eq!(app.tab.view.rows.len(), 4);
    }

    #[test]
    fn picked_folders_are_flattened_the_cursor_alone_flattens_everything() {
        let x = PathBuf::from("/x");
        let (a, b) = (x.join("a"), x.join("b"));
        assert_eq!(next_flat(&[], &x, &[]), vec![x.clone()], "nothing picked: all of it");
        assert_eq!(next_flat(std::slice::from_ref(&x), &x, &[]), Vec::<PathBuf>::new(), "again: off");
        assert_eq!(next_flat(&[], &x, std::slice::from_ref(&a)), vec![a.clone()]);
        assert_eq!(next_flat(std::slice::from_ref(&a), &x, std::slice::from_ref(&b)), [a.clone(), b.clone()], "another folder is added");
        assert_eq!(next_flat(&[a.clone(), b.clone()], &x, std::slice::from_ref(&a)), vec![b.clone()], "one already listed is taken out");
        assert_eq!(next_flat(std::slice::from_ref(&a), &x, &[a.join("deep")]), Vec::<PathBuf>::new(), "inside a listed one: already listed, so out with it");
        assert_eq!(next_flat(std::slice::from_ref(&a), &x, &[]), Vec::<PathBuf>::new(), "nothing picked: off");
        assert_eq!(next_flat(std::slice::from_ref(&x), &x, std::slice::from_ref(&a)), Vec::<PathBuf>::new(), "all of it listed: off");
    }

    #[test]
    fn ctrl_e_does_nothing_on_this_pc() {
        let (ctx, mut app, _dir) = app_in("app-flat-marker");
        app.tab.view.apply_listing(ok_listing(&crate::places::this_pc().to_string_lossy(), Vec::new()), None);
        app.handle_action(&ctx, Action::ToggleFlat);
        assert!(!app.tab.view.is_flat());
    }

    #[test]
    fn hidden_and_filtered_picks_are_not_trashed() {
        let (ctx, mut app, dir) = app_in("app-batch-hidden-picks");
        std::fs::write(dir.join(".h"), "H").unwrap();
        app.tab.view.apply_refresh(listing_of(&dir));
        app.handle_action(&ctx, Action::ToggleHidden);
        app.handle_action(&ctx, Action::SelectAll);
        app.handle_action(&ctx, Action::ToggleHidden);
        app.handle_action(&ctx, Action::Trash);
        assert_eq!(app.dialog.as_ref().unwrap().message(), "Move 3 items to the trash?");
        app.answer_dialog(&ctx, Confirm::No);
        app.handle_action(&ctx, Action::TypeChar('a'));
        app.handle_action(&ctx, Action::Trash);
        assert_eq!(app.dialog.as_ref().unwrap().message(), "Move “a.txt” to the trash?");
        app.answer_dialog(&ctx, Confirm::No);
        assert_eq!(names_in(&dir), [".h", "a.txt", "b.txt", "sub"]);
    }

    #[test]
    fn escape_with_only_unseen_picks_goes_on_to_the_copy() {
        let (ctx, mut app, dir) = app_in("app-escape-unseen");
        std::fs::write(dir.join(".g"), "G").unwrap();
        std::fs::write(dir.join(".h"), "H").unwrap();
        app.tab.view.apply_refresh(listing_of(&dir));
        app.handle_action(&ctx, Action::ToggleHidden);
        pick(&mut app, &[".g", ".h"]);
        app.handle_action(&ctx, Action::ToggleHidden);
        assert_eq!(app.tab.view.picked_count(), 0, "the picks are hidden");
        app.clipboard = Some(Clip { paths: vec![dir.join("a.txt")], mode: Mode::Copy });
        app.paste(&ctx);
        app.handle_action(&ctx, Action::Cancel);
        assert!(app.job.as_ref().unwrap().job.cancel_requested(), "no picks shown: Esc reaches the copy");
    }

    #[test]
    fn copying_during_a_cut_paste_keeps_the_new_clipboard_whole() {
        let (ctx, mut app, dir) = app_in("app-batch-recopy");
        pick(&mut app, &["a.txt"]);
        app.handle_action(&ctx, Action::Cut);
        app.navigate(&ctx, dir.join("sub"), None);
        land(&mut app);
        app.handle_action(&ctx, Action::Paste);
        app.clipboard = Some(Clip { paths: vec![dir.join("a.txt"), dir.join("b.txt")], mode: Mode::Copy });
        wait_paste(&ctx, &mut app);
        let Some(Clip { paths, .. }) = &app.clipboard else { panic!("kept") };
        assert_eq!(paths, &[dir.join("a.txt"), dir.join("b.txt")], "not the paste's own clipboard");
    }

    #[test]
    fn pasting_while_a_paste_waits_for_an_answer_is_refused() {
        let (ctx, mut app, dir) = app_in("app-batch-busy");
        std::fs::write(dir.join("sub/a.txt"), "OLD").unwrap();
        app.clipboard = Some(Clip { paths: vec![dir.join("a.txt")], mode: Mode::Copy });
        app.navigate(&ctx, dir.join("sub"), None);
        land(&mut app);
        app.paste(&ctx);
        assert!(app.dialog.is_some());
        app.dialog = None; // as if a second Ctrl+V got past the modal
        app.paste(&ctx);
        assert_eq!(app.tab.view.error.as_deref(), Some("Another operation is still running"));
    }

    #[test]
    fn delete_with_several_picked_asks_once_and_trashes_them_all() {
        let (ctx, mut app, dir) = app_in("app-batch-trash");
        pick(&mut app, &["a.txt", "b.txt"]);
        app.handle_action(&ctx, Action::Trash);
        let dialog = app.dialog.as_ref().expect("asks first");
        assert_eq!(dialog.message(), "Move 2 items to the trash?");
        assert_eq!((dialog.yes_label(), dialog.no_label()), ("Move to Trash", "Cancel"));
        app.answer_dialog(&ctx, Confirm::Yes);
        assert_eq!(names_in(&dir), ["sub"]);
        assert_eq!(crate::fs::ops::tests::trashed_names_from(&dir), crate::fs::ops::tests::as_trashed(&["a.txt", "b.txt"]));
        crate::fs::ops::tests::purge_trashed_from(&dir);
    }

    #[test]
    fn the_trash_and_delete_questions_say_what_they_remove() {
        let (ctx, mut app, _dir) = app_in("app-dialog-subject");
        pick(&mut app, &["a.txt"]);
        app.handle_action(&ctx, Action::Trash);
        let dialog = app.dialog.as_ref().expect("asks first");
        assert_eq!((dialog.title(), dialog.danger()), ("Move to Trash", false));
        let subject = dialog.subject().expect("what it removes");
        assert_eq!((subject.name.as_str(), &subject.facts[0]), ("a.txt", &("Type", "TXT file".to_owned())));
        app.answer_dialog(&ctx, Confirm::No);
        pick(&mut app, &["a.txt", "sub"]);
        app.handle_action(&ctx, Action::DeleteForever);
        let dialog = app.dialog.as_ref().expect("asks first");
        assert_eq!((dialog.title(), dialog.danger()), ("Delete Permanently", true));
        assert_eq!(dialog.subject().unwrap().name, "2 items");
        app.answer_dialog(&ctx, Confirm::No);
    }

    #[test]
    fn shift_delete_asks_once_and_deletes_without_the_trash() {
        let (ctx, mut app, dir) = app_in("app-delete-forever");
        pick(&mut app, &["a.txt", "sub"]);
        app.handle_action(&ctx, Action::DeleteForever);
        let dialog = app.dialog.as_ref().expect("asks first");
        assert_eq!(dialog.message(), "Permanently delete 2 items? This cannot be undone.");
        assert_eq!((dialog.yes_label(), dialog.no_label(), dialog.hint()), ("Delete", "Cancel", "Enter to delete · Esc to cancel"));
        app.answer_dialog(&ctx, Confirm::No);
        assert_eq!(names_in(&dir), ["a.txt", "b.txt", "sub"], "Esc keeps everything");
        app.handle_action(&ctx, Action::DeleteForever);
        app.answer_dialog(&ctx, Confirm::Yes);
        assert_eq!(names_in(&dir), ["b.txt"]);
        assert_eq!(crate::fs::ops::tests::trashed_names_from(&dir), Vec::<String>::new());
        assert_eq!(app.tab.lister.last_requested(), Some(dir.clone()), "listed again");
    }

    #[test]
    fn shift_delete_of_one_entry_names_it() {
        let (ctx, mut app, _dir) = app_in("app-delete-forever-one");
        pick(&mut app, &["b.txt"]);
        app.handle_action(&ctx, Action::DeleteForever);
        assert_eq!(app.dialog.as_ref().unwrap().message(), "Permanently delete “b.txt”? This cannot be undone.");
    }

    #[test]
    fn nothing_inside_the_trash_is_deleted_forever_from_lumen() {
        let (ctx, mut app, dir) = app_in("app-delete-forever-trash");
        app.trash = Some(dir.clone());
        pick(&mut app, &["a.txt"]);
        app.handle_action(&ctx, Action::DeleteForever);
        assert!(app.dialog.is_none());
        assert_eq!(app.tab.view.error.as_deref(), Some("This is already in the trash"));
    }

    #[test]
    fn delete_of_one_entry_still_names_it_and_no_keeps_it() {
        let (ctx, mut app, dir) = app_in("app-trash-one");
        pick(&mut app, &["b.txt"]);
        app.handle_action(&ctx, Action::Trash);
        assert_eq!(app.dialog.as_ref().unwrap().message(), "Move “b.txt” to the trash?");
        app.answer_dialog(&ctx, Confirm::No);
        assert_eq!(names_in(&dir), ["a.txt", "b.txt", "sub"]);
    }

    #[test]
    fn rename_and_count_do_nothing_with_several_picked() {
        let (ctx, mut app, _dir) = app_in("app-batch-single");
        pick(&mut app, &["a.txt", "sub"]);
        app.handle_action(&ctx, Action::Rename);
        app.handle_action(&ctx, Action::Count);
        assert!(app.rename.is_none() && app.counting.is_none());
        pick(&mut app, &["sub"]);
        app.handle_action(&ctx, Action::Rename);
        assert_eq!(app.rename.as_ref().unwrap().text, "sub", "one picked row is the selection");
    }

    fn menu_labels(app: &LumenApp) -> Vec<String> {
        app.context_menu.as_ref().expect("menu open").items().iter().map(|item| item.label.clone()).collect()
    }

    /// The open menu's top-level item that runs `command`. Its label is the
    /// shell's on Windows ("Delete", "Eliminar"), so tests look for commands.
    fn menu_item<'a>(app: &'a LumenApp, command: &Command) -> Option<&'a crate::menu::Item> {
        let items = app.context_menu.as_ref().expect("menu open").items();
        items.iter().find(|item| item.kind == crate::menu::Kind::Run(command.clone()))
    }

    /// Polls until the menu shows (the shell answered), or 20 s pass. Off
    /// Windows the menu shows at once.
    fn wait_for_menu(app: &mut LumenApp) {
        #[cfg(windows)]
        {
            let deadline = std::time::Instant::now() + Duration::from_secs(20);
            while app.context_menu.is_none() && std::time::Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(20));
                app.poll_shell_menu();
            }
        }
        let _ = app;
    }

    #[cfg(windows)]
    #[test]
    fn the_windows_menus_show_whole_once_the_shell_answers() {
        let (_ctx, mut app, _dir) = app_in("app-menu-async");
        let shell_item = |app: &LumenApp| {
            let items = app.context_menu.as_ref().expect("menu open").items();
            items.iter().any(|item| matches!(item.kind, crate::menu::Kind::Run(Command::Shell(_))))
        };
        for background in [false, true] {
            let started = std::time::Instant::now();
            if background {
                app.open_background_menu(egui::pos2(10.0, 10.0));
            } else {
                app.open_entry_menu(1, egui::pos2(10.0, 10.0));
            }
            let took = started.elapsed();
            assert!(took < Duration::from_millis(100), "the window never waits for the shell: {took:?}");
            assert!(app.context_menu.is_none(), "nothing shows before the shell answered");
            wait_for_menu(&mut app);
            let own = if background { Command::Refresh } else { Command::Trash };
            assert!(menu_item(&app, &own).is_some(), "Lumen's own items: {:?}", menu_labels(&app));
            assert!(shell_item(&app), "the shell's items, in the same menu: {:?}", menu_labels(&app));
            assert!(!menu_labels(&app).iter().any(|label| label.starts_with("Loading")), "no loading line");
            app.context_menu = None;
            app.shell_menu = None;
        }
    }

    #[cfg(windows)]
    #[test]
    fn escape_or_a_left_click_before_the_menu_shows_cancels_it_and_goes_no_further() {
        use crate::ui::testing::frame;
        let (ctx, mut app, _dir) = app_in("app-menu-cancel");
        let press = |pressed| egui::Event::PointerButton {
            pos: egui::pos2(10.0, 10.0),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let escape = egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        for cancel in [escape, press(true)] {
            app.open_entry_menu(1, egui::pos2(10.0, 10.0));
            let passed_on = frame(&ctx, vec![cancel], |ui| {
                app.read_pending_menu(ui.ctx());
                ui.input(|i| i.key_pressed(egui::Key::Escape))
            });
            assert!(!passed_on, "the list never sees that Escape");
            assert!(app.menu_pending.is_none() && app.shell_menu.is_none(), "cancelled");
            std::thread::sleep(Duration::from_millis(300));
            frame(&ctx, vec![], |ui| app.read_pending_menu(ui.ctx()));
            assert!(app.context_menu.is_none(), "and it never shows");
        }
    }

    #[test]
    fn a_right_click_outside_the_selection_selects_that_row_first() {
        let (_ctx, mut app, _dir) = app_in("app-menu-row"); // sub, a.txt, b.txt
        pick(&mut app, &["a.txt", "b.txt"]);
        app.open_entry_menu(0, egui::pos2(10.0, 10.0));
        assert_eq!(selection_names(&app.tab.view), ["sub"]);
        wait_for_menu(&mut app);
        assert!(menu_labels(&app).contains(&"Open in New Tab".to_owned()), "the menu of a folder");
    }

    #[test]
    fn shift_f10_opens_the_menu_of_the_selection() {
        let (ctx, mut app, _dir) = app_in("app-menu-key");
        pick(&mut app, &["a.txt", "b.txt"]);
        app.handle_action(&ctx, Action::Menu);
        assert_eq!(selection_names(&app.tab.view), ["a.txt", "b.txt"], "the picks stay");
        wait_for_menu(&mut app);
        assert!(menu_item(&app, &Command::Trash).is_some(), "{:?}", menu_labels(&app));
    }

    #[test]
    fn a_right_click_on_a_picked_row_keeps_every_pick() {
        let (_ctx, mut app, _dir) = app_in("app-menu-picked");
        pick(&mut app, &["a.txt", "b.txt"]);
        app.open_entry_menu(1, egui::pos2(10.0, 10.0));
        assert_eq!(selection_names(&app.tab.view), ["a.txt", "b.txt"]);
    }

    /// Polls Tailscale's answers until `done`, up to 10 s.
    #[cfg(target_os = "linux")]
    fn wait_tailscale(app: &mut LumenApp, done: impl Fn(&LumenApp) -> bool) {
        for _ in 0..1000 {
            app.poll_tailscale();
            if done(app) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("Tailscale never answered");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_picked_files_are_sent_to_the_device_picked_in_the_menu() {
        let (ctx, mut app, dir) = app_in("app-tailscale"); // sub, a.txt, b.txt
        let (fake, program) = crate::tailscale::tests::fake("app-tailscale-fake");
        app.tailscale = crate::tailscale::Tailscale::with_program(program, || {});
        let offered = |app: &LumenApp| menu_labels(app).contains(&"Send with Tailscale".to_owned());
        let at = egui::pos2(10.0, 10.0);
        pick(&mut app, &["a.txt", "b.txt"]);
        app.open_entry_menu(1, at);
        assert!(app.context_menu.is_some() && !offered(&app), "the menu never waits for Tailscale");
        let own = menu_labels(&app);
        wait_tailscale(&mut app, offered);
        assert_eq!(menu_labels(&app)[..own.len()], own, "the other lines stay where they were");
        let phone = app.tailscale.devices()[0].clone();
        assert_eq!(phone.name, "S26 Ultra");

        app.run_command(&ctx, Command::SendTo(phone.clone()));
        wait_tailscale(&mut app, |app| app.notice.is_some());
        assert_eq!((app.notice.as_deref(), &app.tab.view.error), (Some("Sent to S26 Ultra"), &None));
        let sent = std::fs::read_to_string(fake.join("sent")).unwrap();
        let expected = format!("file\ncp\n--update-interval=0\n--\n{0}/a.txt\n{0}/b.txt\n100.64.0.2:\n", dir.display());
        assert_eq!(sent, expected);

        std::fs::write(fake.join("error"), "can't send: no route\n").unwrap();
        app.run_command(&ctx, Command::SendTo(phone));
        wait_tailscale(&mut app, |app| app.tab.view.error.is_some());
        assert_eq!((app.tab.view.error.as_deref(), &app.notice), (Some("Cannot send to S26 Ultra: can't send: no route"), &None));

        // The devices are known now: offered at once, but never with a folder.
        app.open_entry_menu(1, at);
        assert!(offered(&app));
        app.open_entry_menu(0, at);
        assert!(!offered(&app), "a folder");
        pick(&mut app, &["sub", "a.txt"]);
        app.open_entry_menu(1, at);
        wait_tailscale(&mut app, |app| !app.tailscale.is_asking());
        assert!(!offered(&app), "a folder among files");

        // An answer never reaches a menu that is not the files'.
        app.open_entry_menu(1, at);
        app.open_background_menu(at);
        wait_tailscale(&mut app, |app| !app.tailscale.is_asking());
        assert!(!offered(&app));

        // Tailscale goes off with the menu open.
        std::fs::remove_file(fake.join("status.json")).unwrap();
        pick(&mut app, &["a.txt"]);
        app.open_entry_menu(1, at);
        assert!(offered(&app), "as last known");
        wait_tailscale(&mut app, |app| !offered(app));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_send_says_so_until_it_ends() {
        let (ctx, mut app, _dir) = app_in("app-tailscale-sending");
        let (fake, program) = crate::tailscale::tests::fake("app-tailscale-sending-fake");
        app.tailscale = crate::tailscale::Tailscale::with_program(program, || {});
        std::fs::write(fake.join("hold"), "").unwrap();
        pick(&mut app, &["a.txt"]);
        app.open_entry_menu(1, egui::pos2(10.0, 10.0));
        wait_tailscale(&mut app, |app| !app.tailscale.is_asking());
        let phone = app.tailscale.devices()[0].clone();
        assert_eq!(app.notice_line(), None);
        app.run_command(&ctx, Command::SendTo(phone));
        assert_eq!(app.notice_line().as_deref(), Some("Sending to S26 Ultra…"));
        app.expire_notice(Instant::now() + NOTICE_TIME * 3);
        assert_eq!(app.notice_line().as_deref(), Some("Sending to S26 Ultra…"), "as long as it takes");
        app.notice = Some("Path copied".into());
        assert_eq!(app.notice_line().as_deref(), Some("Path copied"), "other news go first");
        app.notice = None;
        std::fs::remove_file(fake.join("hold")).unwrap();
        wait_tailscale(&mut app, |app| app.notice.is_some());
        assert_eq!(app.notice_line().as_deref(), Some("Sent to S26 Ultra"));
        app.notice = None;
        assert_eq!(app.notice_line(), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_file_gone_with_the_menu_open_is_not_replaced_by_its_neighbour() {
        let (ctx, mut app, dir) = app_in("app-tailscale-gone");
        let (fake, program) = crate::tailscale::tests::fake("app-tailscale-gone-fake");
        app.tailscale = crate::tailscale::Tailscale::with_program(program, || {});
        pick(&mut app, &["a.txt"]);
        app.open_entry_menu(1, egui::pos2(10.0, 10.0));
        wait_tailscale(&mut app, |app| !app.tailscale.is_asking());
        std::fs::remove_file(dir.join("a.txt")).unwrap();
        let entries = fs::lister::read_entries(&dir).unwrap();
        app.tab.view.apply_refresh(Listing { id: 1, path: dir.clone(), result: Ok(entries), elapsed: Duration::ZERO });
        assert_eq!(selection_names(&app.tab.view), ["b.txt"], "the cursor moved on");
        let phone = app.tailscale.devices()[0].clone();
        app.run_command(&ctx, Command::SendTo(phone));
        wait_tailscale(&mut app, |app| app.notice.is_some());
        let sent = std::fs::read_to_string(fake.join("sent")).unwrap();
        assert!(sent.contains("/a.txt\n") && !sent.contains("b.txt"), "what the menu was opened on: {sent}");
    }

    /// Opens the menu on `names`, then removes `gone` and reads the folder again.
    fn menu_then_gone(app: &mut LumenApp, dir: &Path, names: &[&str], gone: &str) {
        app.tab.view.error = None;
        pick(app, names);
        let row = (0..app.tab.view.rows.len()).find(|&row| app.tab.view.entry(app.tab.view.rows[row]).name == names[0]).unwrap();
        app.open_entry_menu(row, egui::pos2(10.0, 10.0));
        std::fs::remove_file(dir.join(gone)).unwrap();
        let entries = fs::lister::read_entries(dir).unwrap();
        app.tab.view.apply_refresh(Listing { id: 1, path: dir.to_path_buf(), result: Ok(entries), elapsed: Duration::ZERO });
    }

    #[test]
    fn a_menu_command_never_lands_on_the_neighbour_of_a_file_gone_meanwhile() {
        let (ctx, mut app, dir) = app_in("app-menu-gone"); // sub, a.txt, b.txt
        let gone = tr!("No longer exists: {0}", dir.join("a.txt").display());
        for command in [Command::DeleteForever, Command::Trash, Command::Rename, Command::Cut, Command::Copy, Command::CopyPath, Command::Open] {
            std::fs::write(dir.join("a.txt"), "A").unwrap();
            let entries = fs::lister::read_entries(&dir).unwrap();
            app.tab.view.apply_refresh(Listing { id: 1, path: dir.clone(), result: Ok(entries), elapsed: Duration::ZERO });
            menu_then_gone(&mut app, &dir, &["a.txt"], "a.txt");
            assert_eq!(selection_names(&app.tab.view), ["b.txt"], "the cursor moved on");
            app.run_menu_command(&ctx, command.clone());
            assert!(app.dialog.is_none() && app.rename.is_none() && app.clipboard.is_none() && app.notice.is_none(), "{command:?}");
            assert_eq!(app.tab.view.error.as_ref(), Some(&gone), "{command:?}");
        }
        assert!(dir.join("b.txt").exists());
    }

    #[test]
    fn a_menu_command_runs_on_the_picked_files_still_there() {
        let (ctx, mut app, dir) = app_in("app-menu-some-gone");
        std::fs::write(dir.join("c.txt"), "C").unwrap();
        let entries = fs::lister::read_entries(&dir).unwrap();
        app.tab.view.apply_refresh(Listing { id: 1, path: dir.clone(), result: Ok(entries), elapsed: Duration::ZERO });
        menu_then_gone(&mut app, &dir, &["b.txt", "c.txt"], "c.txt");
        app.run_menu_command(&ctx, Command::DeleteForever);
        let Some(Dialog::Delete { paths, .. }) = &app.dialog else { panic!("asks first") };
        assert_eq!(paths, &[dir.join("b.txt")]);
        app.dialog = None;
        // The cursor went elsewhere, the file did not: back to it.
        pick(&mut app, &["a.txt"]);
        app.open_entry_menu(1, egui::pos2(10.0, 10.0));
        pick(&mut app, &["b.txt"]);
        app.run_menu_command(&ctx, Command::Trash);
        let Some(Dialog::Trash { paths, .. }) = &app.dialog else { panic!("asks first") };
        assert_eq!((paths.as_slice(), &app.tab.view.error), ([dir.join("a.txt")].as_slice(), &None));
    }

    #[test]
    fn a_menu_on_an_outlined_row_never_acts_in_another_folder() {
        let (ctx, mut app, dir) = app_in("app-menu-outlined");
        std::fs::write(dir.join("sub/precious.txt"), "P").unwrap();
        app.tab.view.select_row(1);
        app.tab.view.unselect();
        app.navigate(&ctx, dir.join("sub"), None);
        app.open_entry_menu(1, egui::pos2(10.0, 10.0));
        assert_eq!(selection_names(&app.tab.view), ["a.txt"], "a right click selects a row only outlined");
        land(&mut app);
        app.run_menu_command(&ctx, Command::DeleteForever);
        assert!(app.dialog.is_none());
        // Nor with nothing to act on.
        app.menu_entries.clear();
        app.run_menu_command(&ctx, Command::DeleteForever);
        assert!(app.dialog.is_none());
    }

    #[test]
    fn yes_deletes_only_what_the_menu_was_opened_on() {
        let (ctx, mut app, dir) = app_in("app-menu-delete-yes");
        std::fs::write(dir.join("c.txt"), "C").unwrap();
        let entries = fs::lister::read_entries(&dir).unwrap();
        app.tab.view.apply_refresh(Listing { id: 1, path: dir.clone(), result: Ok(entries), elapsed: Duration::ZERO });
        menu_then_gone(&mut app, &dir, &["a.txt", "b.txt"], "a.txt");
        app.run_menu_command(&ctx, Command::DeleteForever);
        app.answer_dialog(&ctx, Confirm::Yes);
        assert!(dir.join("c.txt").exists() && dir.join("sub").exists() && !dir.join("b.txt").exists());
    }

    #[cfg(windows)]
    #[test]
    fn a_menu_waiting_for_the_shell_gives_way_to_one_shown_meanwhile() {
        let (_ctx, mut app, _dir) = app_in("app-menu-superseded");
        let at = egui::pos2(10.0, 10.0);
        app.open_entry_menu(1, at);
        app.context_menu = Some(ContextMenu::new(crate::menu::drives_column_menu(0), at));
        app.context_on_entry = false;
        app.poll_shell_menu();
        assert!(app.menu_pending.is_none() && app.shell_menu.is_none());
        assert!(menu_item(&app, &Command::FitColumn(0)).is_some(), "{:?}", menu_labels(&app));
    }

    #[test]
    fn the_folders_own_menu_does_not_mind_the_selection() {
        let (ctx, mut app, dir) = app_in("app-menu-folder-gone");
        menu_then_gone(&mut app, &dir, &["a.txt"], "a.txt");
        app.open_background_menu(egui::pos2(10.0, 10.0));
        app.run_menu_command(&ctx, Command::Sort(SortColumn::Size));
        assert_eq!((app.tab.view.sort.column, &app.tab.view.error), (SortColumn::Size, &None));
    }

    #[test]
    fn a_right_click_on_the_empty_space_keeps_the_selection() {
        let (_ctx, mut app, _dir) = app_in("app-menu-background");
        pick(&mut app, &["b.txt"]);
        app.open_background_menu(egui::pos2(10.0, 10.0));
        assert_eq!(selection_names(&app.tab.view), ["b.txt"]);
        wait_for_menu(&mut app);
        #[cfg(not(windows))]
        assert_eq!(menu_labels(&app), ["Paste", "New", "Open Terminal Here", "", "Sort by", "Refresh"]);
        // On Windows the shell's own items come first, whatever the PC has.
        let labels = menu_labels(&app);
        assert!(labels.contains(&"Sort by".to_owned()) && labels.contains(&"Refresh".to_owned()), "{labels:?}");
        let paste = menu_item(&app, &Command::Paste).expect("Paste is always offered");
        assert!(!paste.enabled, "nothing to paste yet");
    }

    #[test]
    fn menu_commands_act_on_the_selection() {
        let (ctx, mut app, dir) = app_in("app-menu-run");
        pick(&mut app, &["sub"]);
        app.run_command(&ctx, Command::ToggleBookmark);
        assert!(app.bookmarks.contains(&dir.join("sub")), "the folder clicked, not the one on screen");
        assert!(!app.bookmarks.contains(&dir));
        app.run_command(&ctx, Command::OpenInNewTab);
        assert_eq!((app.tabs.len(), app.active), (2, 1));
        assert_eq!(app.tab.lister.last_requested(), Some(dir.join("sub")));
        land(&mut app);
        assert_eq!(app.tab.view.current, dir.join("sub"));
    }

    #[test]
    fn a_new_file_from_the_menu_is_created_and_renamed() {
        let (ctx, mut app, dir) = app_in("app-menu-new-file");
        app.run_command(&ctx, Command::NewFile(None));
        assert!(dir.join("New File").is_file());
        land(&mut app);
        assert_eq!(app.rename.as_ref().map(|e| e.text.as_str()), Some("New File"), "named right away");
    }

    #[test]
    fn paste_into_pastes_in_the_selected_folder_not_the_one_on_screen() {
        let (ctx, mut app, dir) = app_in("app-paste-into");
        pick(&mut app, &["a.txt"]);
        app.handle_action(&ctx, Action::Copy);
        pick(&mut app, &["sub"]);
        app.run_command(&ctx, Command::PasteInto);
        wait_paste(&ctx, &mut app);
        assert_eq!(names_in(&dir.join("sub")), ["a.txt"]);
        assert_eq!(names_in(&dir), ["a.txt", "b.txt", "sub"], "no copy here");
    }

    #[test]
    fn a_drop_moves_into_the_folder_and_leaves_the_clipboard_alone() {
        let (ctx, mut app, dir) = app_in("app-drop-move");
        pick(&mut app, &["b.txt"]);
        app.handle_action(&ctx, Action::Copy);
        app.drop_into(&ctx, vec![dir.join("a.txt")], dir.join("sub"), Mode::Move);
        wait_paste(&ctx, &mut app);
        assert_eq!(names_in(&dir.join("sub")), ["a.txt"]);
        assert_eq!(names_in(&dir), ["b.txt", "sub"]);
        assert_eq!(app.clipboard.as_ref().map(|c| (c.paths.clone(), c.mode)), Some((vec![dir.join("b.txt")], Mode::Copy)));
        assert!(app.tab.view.error.is_none());
    }

    /// A drop on `target` of `paths` from another app, with the keys that
    /// stand for the action agreed with it.
    fn from_outside(paths: Vec<PathBuf>, target: PathBuf, mode: Mode) -> ui::dnd::Dropped {
        let keys = crate::drag::Keys { ctrl: mode == Mode::Copy, shift: mode == Mode::Move };
        ui::dnd::Dropped { drag: crate::drag::Drag { paths }, target, keys }
    }

    #[test]
    fn files_dropped_from_another_app_land_in_the_folder_on_screen() {
        let (ctx, mut app, dir) = app_in("app-drop-outside");
        let other = crate::fs::ops::tests::fresh_fixture("app-drop-outside-source");
        std::fs::write(other.join("n.txt"), "N").unwrap();
        std::fs::write(other.join("m.txt"), "M").unwrap();
        app.clipboard = Some(Clip { paths: vec![dir.join("b.txt")], mode: Mode::Copy });
        app.run_drop(&ctx, from_outside(vec![other.join("n.txt"), other.join("m.txt")], dir.clone(), Mode::Move));
        wait_paste(&ctx, &mut app);
        assert_eq!(names_in(&dir), ["a.txt", "b.txt", "m.txt", "n.txt", "sub"]);
        assert!(names_in(&other).is_empty(), "a move: gone from the source");
        assert!(app.clipboard.is_some(), "the clipboard is left alone");
        assert!(app.tab.view.error.is_none());
    }

    #[test]
    fn files_dropped_from_another_app_on_a_folder_land_in_that_folder_with_the_agreed_action() {
        let (ctx, mut app, dir) = app_in("app-drop-outside-named");
        let other = crate::fs::ops::tests::fresh_fixture("app-drop-outside-named-source");
        std::fs::write(other.join("n.txt"), "N").unwrap();
        std::fs::write(other.join("m.txt"), "M").unwrap();
        // The folder on screen is `dir`; the drop is on `sub`, a move.
        app.run_drop(&ctx, from_outside(vec![other.join("n.txt")], dir.join("sub"), Mode::Move));
        wait_paste(&ctx, &mut app);
        assert_eq!(names_in(&dir.join("sub")), ["n.txt"], "in the folder under the pointer");
        assert_eq!(names_in(&dir), ["a.txt", "b.txt", "sub"], "not in the folder on screen");
        assert_eq!(names_in(&other), ["m.txt"], "a move: gone from the source");
        // The agreed copy is a copy even where the disks would move.
        app.run_drop(&ctx, from_outside(vec![other.join("m.txt")], dir.join("sub"), Mode::Copy));
        wait_paste(&ctx, &mut app);
        assert_eq!(names_in(&dir.join("sub")), ["m.txt", "n.txt"]);
        assert_eq!(names_in(&other), ["m.txt"], "a copy: the source keeps its file");
    }

    #[test]
    fn a_copy_dropped_from_another_app_on_the_same_disk_leaves_the_source_alone() {
        let (ctx, mut app, dir) = app_in("app-drop-outside-copy");
        let other = crate::fs::ops::tests::fresh_fixture("app-drop-outside-copy-source");
        std::fs::write(other.join("n.txt"), "N").unwrap();
        app.run_drop(&ctx, from_outside(vec![other.join("n.txt")], dir.clone(), Mode::Copy));
        wait_paste(&ctx, &mut app);
        assert_eq!(names_in(&dir), ["a.txt", "b.txt", "n.txt", "sub"]);
        assert_eq!(names_in(&other), ["n.txt"], "the source keeps its file");
    }

    #[test]
    fn files_dropped_from_another_app_into_the_trash_view_are_refused() {
        let (ctx, mut app, dir) = app_in("app-drop-outside-trash");
        let other = crate::fs::ops::tests::fresh_fixture("app-drop-outside-trash-source");
        std::fs::write(other.join("n.txt"), "N").unwrap();
        app.trash = Some(dir.clone());
        app.run_drop(&ctx, from_outside(vec![other.join("n.txt")], dir.clone(), Mode::Move));
        assert_eq!(app.tab.view.error.as_deref(), Some("Nothing can be dropped into the trash"));
        assert_eq!(names_in(&other), ["n.txt"]);
    }

    #[test]
    fn a_folder_dropped_from_another_app_onto_itself_does_nothing() {
        let (ctx, mut app, dir) = app_in("app-drop-outside-self");
        app.run_drop(&ctx, from_outside(vec![dir.clone()], dir.clone(), Mode::Move));
        assert!(app.batch.is_none() && app.job.is_none(), "nothing started");
        assert_eq!(names_in(&dir), ["a.txt", "b.txt", "sub"]);
    }

    #[test]
    fn a_drop_with_a_taken_name_asks_like_a_paste() {
        let (ctx, mut app, dir) = app_in("app-drop-taken");
        std::fs::write(dir.join("sub").join("a.txt"), "old").unwrap();
        app.drop_into(&ctx, vec![dir.join("a.txt")], dir.join("sub"), Mode::Copy);
        wait_paste(&ctx, &mut app);
        assert!(matches!(&app.dialog, Some(Dialog::Paste { mode: Mode::Copy, .. })), "the replace question");
        assert_eq!(std::fs::read_to_string(dir.join("sub").join("a.txt")).unwrap(), "old", "nothing replaced yet");
    }

    #[test]
    fn a_drop_into_the_trash_is_refused() {
        let (ctx, mut app, dir) = app_in("app-drop-trash");
        let trash = dir.join("sub");
        app.trash = Some(trash.clone());
        std::fs::create_dir(trash.join("old")).unwrap();
        for dest in [trash.clone(), trash.join("old")] {
            app.drop_into(&ctx, vec![dir.join("a.txt")], dest, Mode::Move);
            assert!(app.batch.is_none() && app.job.is_none(), "nothing started");
            assert_eq!(app.tab.view.error.as_deref(), Some("Nothing can be dropped into the trash"));
            app.tab.view.error = None;
        }
        assert_eq!(names_in(&dir), ["a.txt", "b.txt", "sub"]);
        assert_eq!(names_in(&trash), ["old"]);
    }

    #[cfg(windows)]
    #[test]
    fn a_drop_into_a_recycle_bin_is_refused_on_windows() {
        let (ctx, mut app, dir) = app_in("app-drop-recycle-bin");
        assert!(app.trash.is_none(), "Windows has no trash place");
        for dest in [r"C:\$Recycle.Bin", r"d:\$RECYCLE.BIN\S-1-5-21"] {
            app.drop_into(&ctx, vec![dir.join("a.txt")], PathBuf::from(dest), Mode::Move);
            assert!(app.batch.is_none() && app.job.is_none(), "nothing started for {dest}");
            assert_eq!(app.tab.view.error.as_deref(), Some("Nothing can be dropped into the trash"));
            app.tab.view.error = None;
        }
        assert_eq!(names_in(&dir), ["a.txt", "b.txt", "sub"]);
    }

    #[test]
    fn a_drop_while_a_paste_runs_is_refused() {
        let (ctx, mut app, dir) = app_in("app-drop-busy");
        app.batch = Some(Batch {
            mode: Mode::Copy,
            dest: dir.join("sub"),
            sources: Vec::new(),
            parked: None,
            queue: VecDeque::new(),
            total: 0,
            landed: None,
            in_place: Vec::new(),
        });
        app.drop_into(&ctx, vec![dir.join("a.txt")], dir.join("sub"), Mode::Move);
        assert_eq!(app.tab.view.error.as_deref(), Some("Another operation is still running"));
        assert_eq!(names_in(&dir), ["a.txt", "b.txt", "sub"]);
    }

    #[test]
    fn sort_and_refresh_from_the_menu_keep_the_selected_entry() {
        let (ctx, mut app, dir) = app_in("app-menu-sort");
        pick(&mut app, &["b.txt"]);
        app.run_command(&ctx, Command::Sort(SortColumn::Name));
        assert!(app.tab.view.sort.descending, "Name again flips the order");
        assert_eq!(selection_names(&app.tab.view), ["b.txt"]);
        app.run_command(&ctx, Command::Refresh);
        assert_eq!(app.tab.lister.last_requested(), Some(dir.clone()));
        land(&mut app);
        assert_eq!(selection_names(&app.tab.view), ["b.txt"]);
    }

    #[test]
    fn f5_reads_the_open_folder_again_and_keeps_the_selection() {
        let (ctx, mut app, dir) = app_in("app-f5-reload");
        pick(&mut app, &["b.txt"]);
        let asked = app.tab.lister.latest_id();
        app.handle_action(&ctx, Action::Reload);
        assert_ne!(app.tab.lister.latest_id(), asked, "the folder is listed again");
        assert_eq!(app.tab.lister.last_requested(), Some(dir.clone()));
        assert_eq!(app.tab.pending_nav, NavKind::Refresh, "like a reload after a change on disk");
        let asked = app.tab.lister.latest_id();
        app.handle_action(&ctx, Action::Reload);
        assert_eq!(app.tab.lister.latest_id(), asked, "a listing in flight is not superseded");
        std::fs::write(dir.join("c.txt"), "C").unwrap();
        land(&mut app);
        assert_eq!(selection_names(&app.tab.view), ["b.txt"]);
        assert!(row_names(&app.tab.view).contains(&"c.txt"), "and it shows what changed");
    }

    #[test]
    fn f5_on_a_flattened_view_lists_and_walks_it_again() {
        let (ctx, mut app, dir) = app_in("app-f5-flat");
        app.handle_action(&ctx, Action::ToggleFlat);
        land_flat(&ctx, &mut app);
        std::fs::write(dir.join("sub/new.txt"), "N").unwrap();
        app.handle_action(&ctx, Action::Reload);
        assert_eq!(app.tab.pending_nav, NavKind::Refresh);
        land(&mut app);
        assert!(app.tab.view.is_flat(), "still flattened");
        assert!(app.tab.flat_due, "and walked again");
        land_flat(&ctx, &mut app);
        assert!(row_names(&app.tab.view).contains(&"new.txt"), "what the walk found shows up");
    }

    #[test]
    fn f5_during_a_flatten_walk_starts_it_again() {
        let (ctx, mut app, dir) = app_in("app-f5-walking");
        app.handle_action(&ctx, Action::ToggleFlat);
        app.walk_flat(&ctx);
        assert!(app.tab.flattener.is_some(), "walking");
        std::fs::write(dir.join("sub/new.txt"), "N").unwrap();
        app.handle_action(&ctx, Action::Reload);
        assert!(app.tab.flattener.is_none(), "the walk running is dropped");
        assert_eq!(app.tab.pending_nav, NavKind::Refresh);
        assert!(app.tab.lister.is_pending(app.tab.shown_id), "the folder is listed again");
        land(&mut app);
        assert!(app.tab.view.is_flat(), "still flattened");
        assert!(app.tab.flat_due, "and walked again");
        land_flat(&ctx, &mut app);
        assert!(row_names(&app.tab.view).contains(&"new.txt"), "what the new walk found shows up");
    }

    #[test]
    fn f5_after_a_flatten_walk_found_entries_starts_it_again_from_nothing() {
        let (ctx, mut app, dir) = app_in("app-f5-walk-found");
        std::fs::write(dir.join("sub/s.txt"), "S").unwrap();
        app.handle_action(&ctx, Action::ToggleFlat);
        let hold = fs::flat::held::hold(&dir);
        app.walk_flat(&ctx);
        let walking = app.tab.flattener.as_ref().unwrap();
        assert!(eventually(|| walking.found() > 0), "the walk found entries");
        assert!(walking.poll().is_none(), "and is still running");
        std::fs::write(dir.join("sub/new.txt"), "N").unwrap();
        app.handle_action(&ctx, Action::Reload);
        assert!(app.tab.flattener.is_none(), "what the walk found is dropped with it");
        drop(hold);
        land(&mut app);
        land_flat(&ctx, &mut app);
        let mut names = row_names(&app.tab.view);
        assert!(names.contains(&"new.txt") && names.contains(&"s.txt"), "the new walk found everything");
        let shown = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), shown, "nothing found twice");
    }

    #[test]
    fn f5_while_a_listing_is_in_flight_keeps_the_walk_running() {
        let (ctx, mut app, dir) = app_in("app-f5-walking-listing");
        app.handle_action(&ctx, Action::ToggleFlat);
        app.walk_flat(&ctx);
        app.navigate_as(&ctx, NavKind::Refresh, dir.clone(), None);
        let asked = app.tab.lister.latest_id();
        app.handle_action(&ctx, Action::Reload);
        assert!(app.tab.flattener.is_some(), "the walk is kept: nothing would start it again");
        assert_eq!(app.tab.lister.latest_id(), asked, "the listing in flight is not superseded");
    }

    #[test]
    fn f5_on_this_pc_reads_the_drives_again() {
        let (ctx, mut app, _) = app_on_this_pc("app-f5-this-pc");
        app.disks.0 = Some(Instant::now());
        let asked = app.tab.lister.latest_id();
        app.handle_action(&ctx, Action::Reload);
        assert_eq!(app.disks.0, None, "read again on the next frame");
        assert_eq!(app.tab.lister.latest_id(), asked, "no folder listed");
    }

    #[test]
    fn ctrl_shift_c_copies_the_selected_paths_and_leaves_lumens_clipboard_alone() {
        let (ctx, mut app, dir) = app_in("app-copy-path-key");
        let copied = |ctx: &egui::Context| {
            ctx.output(|o| {
                o.commands.iter().find_map(|c| match c {
                    egui::OutputCommand::CopyText(text) => Some(text.clone()),
                    _ => None,
                })
            })
        };
        // Nothing selected (Escape unselects): nothing copied, nothing said.
        app.handle_action(&ctx, Action::Cancel);
        assert!(app.tab.view.selection().is_empty());
        app.handle_action(&ctx, Action::CopyPath);
        assert_eq!((copied(&ctx), app.notice.as_deref()), (None, None));
        pick(&mut app, &["a.txt"]);
        app.handle_action(&ctx, Action::CopyPath);
        assert_eq!(copied(&ctx), Some(dir.join("a.txt").display().to_string()));
        assert_eq!(app.notice.as_deref(), Some("Path copied"));
        assert!(app.clipboard.is_none(), "no entry is put up for Paste");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn copy_path_writes_every_selected_path_one_per_line() {
        let a = Path::new("/x/a.txt");
        let b = Path::new("/x/b b.txt");
        assert_eq!(paths_text(&[a, b]), "/x/a.txt\n/x/b b.txt");
        assert_eq!(paths_text(&[a]), "/x/a.txt");
    }

    #[test]
    fn escape_cancels_a_pending_cut_but_keeps_a_copy() {
        let (ctx, mut app, dir) = app_in("app-escape-cut");
        pick(&mut app, &["a.txt"]);
        app.handle_action(&ctx, Action::Cut);
        assert_eq!(app.cut_paths(), [dir.join("a.txt")], "shown greyed");
        app.handle_action(&ctx, Action::TypeChar('b'));
        app.handle_action(&ctx, Action::Cancel);
        assert!(app.clipboard.is_some(), "the filter goes first");
        app.handle_action(&ctx, Action::Cancel);
        assert!(app.clipboard.is_none());
        assert_eq!(app.notice.as_deref(), Some("Cut cancelled"));
        assert!(app.cut_paths().is_empty());
        app.handle_action(&ctx, Action::Copy);
        app.handle_action(&ctx, Action::Cancel);
        assert!(app.clipboard.is_some(), "a copy is not undone by Esc");
        assert!(app.cut_paths().is_empty(), "copies are not greyed");
    }

    #[test]
    fn escape_stops_a_running_cut_paste_before_forgetting_the_cut() {
        let (ctx, mut app, dir) = app_in("app-escape-cut-running");
        pick(&mut app, &["a.txt"]);
        app.handle_action(&ctx, Action::Cut);
        app.navigate(&ctx, dir.join("sub"), None);
        land(&mut app);
        app.handle_action(&ctx, Action::Paste);
        app.handle_action(&ctx, Action::Cancel);
        assert!(app.job.as_ref().unwrap().job.cancel_requested());
        assert!(app.clipboard.is_some(), "one Esc, one thing undone");
    }

    /// Plays a backend on the app's board.
    fn backend(app: &LumenApp) -> Board {
        app.board.connect(|| {});
        app.board.clone()
    }

    /// Another app puts `content` up, told to the board as a new selection,
    /// unless it ends the `Reading` before it. Returns the selection's id.
    fn post(board: &Board, content: Clipped) -> u64 {
        thread_local!(static LAST: std::cell::Cell<(u64, bool)> = const { std::cell::Cell::new((0, false)) });
        let (mut id, reading) = LAST.get();
        if !reading || content == Clipped::Reading {
            id += 1;
        }
        LAST.set((id, content == Clipped::Reading));
        assert!(board.post(id, content));
        id
    }

    /// The same, and a frame sees it.
    fn another_app(app: &mut LumenApp, board: &Board, content: Clipped) -> u64 {
        let id = post(board, content);
        app.take_news();
        id
    }

    fn files(paths: &[PathBuf], mode: Mode) -> Clipped {
        Clipped::Files(Clip { paths: paths.to_vec(), mode })
    }

    /// A folder outside the one on screen, holding what another app copies.
    fn elsewhere(name: &str, names: &[&str]) -> (PathBuf, Vec<PathBuf>) {
        let dir = crate::fs::ops::tests::fresh_fixture(name);
        let paths = names.iter().map(|n| dir.join(n)).collect::<Vec<_>>();
        for path in &paths {
            std::fs::write(path, "X").unwrap();
        }
        (dir, paths)
    }

    fn go_to(ctx: &egui::Context, app: &mut LumenApp, dir: PathBuf) {
        app.navigate(ctx, dir, None);
        land(app);
    }

    fn run_frame(ctx: &egui::Context, app: &mut LumenApp, events: Vec<egui::Event>) {
        let mut frame = eframe::Frame::_new_kittest();
        ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| eframe::App::ui(app, ui, &mut frame))
            .drop_without_applying_deltas();
    }

    /// Ctrl+V pressed and let go, as egui-winit sends it with no text on the clipboard.
    fn ctrl_v() -> Vec<egui::Event> {
        [true, false]
            .map(|pressed| egui::Event::Key { key: egui::Key::V, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::COMMAND })
            .into()
    }

    const NOTHING_TO_PASTE: &str = "Nothing to paste: Ctrl+C or Ctrl+X first";

    #[test]
    fn what_lumen_copies_or_cuts_is_put_on_the_system_clipboard() {
        let (ctx, mut app, dir) = app_in("app-clip-put");
        let board = backend(&app);
        pick(&mut app, &["a.txt", "b.txt"]);
        let paths = vec![dir.join("a.txt"), dir.join("b.txt")];
        for (action, mode) in [(Action::Copy, Mode::Copy), (Action::Cut, Mode::Move)] {
            app.handle_action(&ctx, action);
            assert_eq!(board.take_order(), Some(Order::Put(Clip { paths: paths.clone(), mode })));
        }
        app.handle_action(&ctx, Action::Cancel);
        app.handle_action(&ctx, Action::Cancel);
        app.handle_action(&ctx, Action::Cancel);
        board.take_order();
        assert!(app.tab.view.selection().is_empty());
        app.handle_action(&ctx, Action::Copy);
        assert_eq!(board.take_order(), None, "nothing selected, nothing put up");
    }

    #[test]
    fn files_copied_in_another_app_replace_lumens_and_paste() {
        let (ctx, mut app, dir) = app_in("app-clip-outside");
        let (from, paths) = elsewhere("app-clip-outside-from", &["x.txt"]);
        let board = backend(&app);
        pick(&mut app, &["a.txt"]);
        app.handle_action(&ctx, Action::Cut);
        board.take_order();
        another_app(&mut app, &board, files(&paths, Mode::Copy));
        assert!(app.cut_paths().is_empty(), "Lumen's cut was replaced");
        go_to(&ctx, &mut app, dir.join("sub"));
        app.handle_action(&ctx, Action::Paste);
        wait_paste(&ctx, &mut app);
        assert_eq!(names_in(&dir.join("sub")), ["x.txt"]);
        assert_eq!(names_in(&from), ["x.txt"], "a copy");
        assert_eq!(board.take_order(), None);
    }

    #[test]
    fn text_copied_elsewhere_or_by_copy_path_leaves_nothing_to_paste() {
        let (ctx, mut app, _dir) = app_in("app-clip-text");
        let board = backend(&app);
        pick(&mut app, &["a.txt"]);
        app.handle_action(&ctx, Action::Copy);
        app.handle_action(&ctx, Action::CopyPath);
        board.take_order();
        // The backend finds the text Lumen copied, as any other app's.
        another_app(&mut app, &board, Clipped::Nothing);
        app.handle_action(&ctx, Action::Paste);
        assert_eq!(app.notice.as_deref(), Some(NOTHING_TO_PASTE));
        assert!(app.batch.is_none());
    }

    #[test]
    fn a_paste_while_the_list_is_read_goes_into_the_folder_it_was_pressed_in() {
        let (ctx, mut app, dir) = app_in("app-clip-reading");
        std::fs::create_dir(dir.join("other")).unwrap();
        let (_from, paths) = elsewhere("app-clip-reading-from", &["x.txt"]);
        let board = backend(&app);
        another_app(&mut app, &board, Clipped::Reading);
        go_to(&ctx, &mut app, dir.join("sub"));
        app.handle_action(&ctx, Action::Paste);
        app.run_waiting_paste(&ctx);
        assert!(app.batch.is_none() && app.notice.is_none(), "still being read");
        go_to(&ctx, &mut app, dir.join("other"));
        another_app(&mut app, &board, files(&paths, Mode::Copy));
        app.run_waiting_paste(&ctx);
        wait_paste(&ctx, &mut app);
        assert_eq!(names_in(&dir.join("sub")), ["x.txt"]);
        assert_eq!(names_in(&dir.join("other")), Vec::<String>::new());
        app.run_waiting_paste(&ctx);
        assert!(app.batch.is_none(), "once");
    }

    #[test]
    fn a_paste_waiting_for_a_list_that_holds_no_files_says_there_is_nothing() {
        let (ctx, mut app, _dir) = app_in("app-clip-reading-nothing");
        let board = backend(&app);
        another_app(&mut app, &board, Clipped::Reading);
        app.handle_action(&ctx, Action::Paste);
        assert!(app.notice.is_none() && app.can_paste(), "still being read");
        another_app(&mut app, &board, Clipped::Nothing);
        app.run_waiting_paste(&ctx);
        assert_eq!(app.notice.as_deref(), Some(NOTHING_TO_PASTE));
        assert!(app.batch.is_none() && !app.can_paste());
    }

    #[test]
    fn a_new_copy_or_cut_or_escape_drops_the_waiting_paste() {
        let (ctx, mut app, dir) = app_in("app-clip-drop-waiting");
        let (_from, paths) = elsewhere("app-clip-drop-waiting-from", &["x.txt"]);
        let board = backend(&app);
        go_to(&ctx, &mut app, dir.join("sub"));
        for action in [Action::Copy, Action::Cut] {
            another_app(&mut app, &board, Clipped::Reading);
            app.handle_action(&ctx, Action::Paste);
            go_to(&ctx, &mut app, dir.clone());
            pick(&mut app, &["a.txt"]);
            app.handle_action(&ctx, action);
            board.take_order();
            app.run_waiting_paste(&ctx);
            assert!(app.batch.is_none(), "{action:?}");
            assert_eq!(app.clipboard.as_ref().map(|c| c.paths.clone()), Some(vec![dir.join("a.txt")]));
            go_to(&ctx, &mut app, dir.join("sub"));
        }
        another_app(&mut app, &board, Clipped::Reading);
        app.handle_action(&ctx, Action::Paste);
        go_to(&ctx, &mut app, dir.clone());
        pick(&mut app, &["a.txt"]);
        app.handle_action(&ctx, Action::Cancel);
        assert!(app.tab.view.selected_entry().is_some(), "one Esc, one thing undone");
        another_app(&mut app, &board, files(&paths, Mode::Copy));
        app.run_waiting_paste(&ctx);
        assert!(app.batch.is_none(), "Esc");
        assert_eq!(names_in(&dir.join("sub")), Vec::<String>::new());
    }

    /// B2: cut elsewhere while the list asked for is still on its way.
    #[test]
    fn a_waiting_paste_never_takes_a_later_list() {
        let (ctx, mut app, dir) = app_in("app-clip-later-list");
        let (from, paths) = elsewhere("app-clip-later-list-from", &["x.txt"]);
        let board = backend(&app);
        go_to(&ctx, &mut app, dir.join("sub"));
        for reading_seen in [true, false] {
            another_app(&mut app, &board, Clipped::Reading);
            app.handle_action(&ctx, Action::Paste);
            if reading_seen {
                another_app(&mut app, &board, Clipped::Reading);
                another_app(&mut app, &board, files(&paths, Mode::Move));
            } else {
                // The frames missed the newer `Reading`: only its list is left to take.
                post(&board, Clipped::Reading);
                another_app(&mut app, &board, files(&paths, Mode::Move));
            }
            app.run_waiting_paste(&ctx);
            wait_paste(&ctx, &mut app);
            assert_eq!(names_in(&from), ["x.txt"], "not moved with no key press: {reading_seen}");
            assert_eq!(names_in(&dir.join("sub")), Vec::<String>::new());
            assert_eq!(app.notice.take().as_deref(), Some("Paste cancelled: press Ctrl+V again"));
            assert_eq!(app.cut_paths(), Vec::<PathBuf>::new());
        }
    }

    #[test]
    fn a_waiting_paste_is_refused_when_something_else_runs_by_then() {
        let (ctx, mut app, dir) = app_in("app-clip-waiting-busy");
        let (_from, paths) = elsewhere("app-clip-waiting-busy-from", &["x.txt"]);
        let board = backend(&app);
        another_app(&mut app, &board, Clipped::Reading);
        app.handle_action(&ctx, Action::Paste);
        app.drop_into(&ctx, vec![dir.join("a.txt")], dir.join("sub"), Mode::Copy);
        another_app(&mut app, &board, files(&paths, Mode::Copy));
        app.run_waiting_paste(&ctx);
        assert_eq!(app.tab.view.error.as_deref(), Some("Another operation is still running"));
        wait_paste(&ctx, &mut app);
        app.run_waiting_paste(&ctx);
        assert!(app.batch.is_none(), "not retried");
        assert!(!dir.join("x.txt").exists());
    }

    #[test]
    fn the_menus_offer_paste_while_the_list_is_read() {
        let (_ctx, mut app, _dir) = app_in("app-clip-menu");
        let board = backend(&app);
        another_app(&mut app, &board, Clipped::Reading);
        app.open_background_menu(egui::Pos2::ZERO);
        wait_for_menu(&mut app);
        assert!(menu_item(&app, &Command::Paste).expect("Paste").enabled);
        // The folder's own Paste is in the Windows menu only: the shell puts it
        // there by the real clipboard, and Lumen says whether it is enabled.
        #[cfg(windows)]
        {
            app.context_menu = None;
            let row = app.tab.view.row_of_name("sub").unwrap();
            app.open_entry_menu(row, egui::Pos2::ZERO);
            assert!(matches!(app.menu_basis, Some(MenuBasis::Entries { can_paste: true, .. })));
        }
    }

    #[test]
    fn the_frame_sees_the_news_before_the_keys_and_runs_a_waiting_paste_after_them() {
        let (ctx, mut app, dir) = app_in("app-clip-frame");
        let (_from, paths) = elsewhere("app-clip-frame-from", &["x.txt", "y.txt"]);
        let board = backend(&app);
        run_frame(&ctx, &mut app, vec![]);
        post(&board, files(&paths[..1], Mode::Copy));
        run_frame(&ctx, &mut app, ctrl_v());
        wait_paste(&ctx, &mut app);
        assert!(dir.join("x.txt").exists(), "pasted in the frame the files arrived in");
        post(&board, Clipped::Reading);
        run_frame(&ctx, &mut app, ctrl_v());
        assert!(app.batch.is_none());
        post(&board, files(&paths[1..], Mode::Copy));
        run_frame(&ctx, &mut app, vec![]);
        wait_paste(&ctx, &mut app);
        assert!(dir.join("y.txt").exists());
    }

    #[test]
    fn news_never_disturbs_a_running_batch() {
        let (ctx, mut app, dir) = app_in("app-clip-news-batch");
        let (_from, paths) = elsewhere("app-clip-news-batch-from", &["x.txt"]);
        let board = backend(&app);
        pick(&mut app, &["a.txt", "b.txt"]);
        app.handle_action(&ctx, Action::Cut);
        board.take_order();
        go_to(&ctx, &mut app, dir.join("sub"));
        app.handle_action(&ctx, Action::Paste);
        another_app(&mut app, &board, files(&paths, Mode::Move));
        wait_paste(&ctx, &mut app);
        assert_eq!(names_in(&dir.join("sub")), ["a.txt", "b.txt"]);
        assert_eq!(app.clipboard, Some(Clip { paths, mode: Mode::Move }), "the newer files stay whole");
        assert_eq!(board.take_order(), None, "and on the system clipboard");
    }

    #[test]
    fn a_cut_fully_moved_is_taken_off_the_system_clipboard() {
        for own in [true, false] {
            let (ctx, mut app, dir) = app_in("app-clip-moved");
            let board = backend(&app);
            let mut selection = 0;
            if own {
                pick(&mut app, &["a.txt"]);
                app.handle_action(&ctx, Action::Cut);
                board.take_order();
            } else {
                selection = another_app(&mut app, &board, files(&[dir.join("a.txt")], Mode::Move));
            }
            go_to(&ctx, &mut app, dir.join("sub"));
            app.handle_action(&ctx, Action::Paste);
            wait_paste(&ctx, &mut app);
            assert_eq!(names_in(&dir.join("sub")), ["a.txt"]);
            assert_eq!(app.clipboard, None, "own: {own}");
            let whose = if own { Whose::Lumen } else { Whose::Other(selection) };
            assert_eq!(board.take_order(), Some(Order::Clear(whose)), "own: {own}");
        }
    }

    #[test]
    fn what_stayed_of_a_cut_is_published_again_only_for_lumens_own() {
        for own in [true, false] {
            let (ctx, mut app, dir) = app_in("app-clip-stayed");
            std::fs::write(dir.join("sub/a.txt"), "OLD").unwrap();
            let board = backend(&app);
            if own {
                pick(&mut app, &["a.txt", "b.txt"]);
                app.handle_action(&ctx, Action::Cut);
                board.take_order();
            } else {
                another_app(&mut app, &board, files(&[dir.join("a.txt"), dir.join("b.txt")], Mode::Move));
            }
            go_to(&ctx, &mut app, dir.join("sub"));
            app.handle_action(&ctx, Action::Paste);
            app.answer_dialog(&ctx, Confirm::No);
            wait_paste(&ctx, &mut app);
            let rest = Clip { paths: vec![dir.join("a.txt")], mode: Mode::Move };
            assert_eq!(app.clipboard, Some(rest.clone()), "own: {own}");
            assert_eq!(board.take_order(), own.then_some(Order::Rest(rest)), "own: {own}");
            assert_eq!(app.cut_paths().is_empty(), !own, "still another app's: {own}");
        }
    }

    #[test]
    fn a_cut_that_did_not_move_is_not_published_again() {
        let (ctx, mut app, _dir) = app_in("app-clip-unmoved");
        let board = backend(&app);
        pick(&mut app, &["a.txt"]);
        app.handle_action(&ctx, Action::Cut);
        board.take_order();
        app.handle_action(&ctx, Action::Paste);
        wait_paste(&ctx, &mut app);
        assert!(app.clipboard.is_some());
        assert_eq!(board.take_order(), None);
    }

    /// File Explorer leaves a cut of Lumen's on the clipboard once it moved the files.
    #[test]
    fn a_cut_another_app_moved_is_forgotten_before_new_files_take_its_names() {
        for refocus in [true, false] {
            let (ctx, mut app, dir) = app_in("app-clip-moved-elsewhere");
            run_frame(&ctx, &mut app, vec![]);
            let board = backend(&app);
            pick(&mut app, &["a.txt", "b.txt"]);
            app.handle_action(&ctx, Action::Cut);
            board.take_order();
            let seen = |app: &mut LumenApp| {
                if refocus {
                    run_frame(&ctx, app, vec![egui::Event::WindowFocused(true)]);
                } else {
                    app.handle_action(&ctx, Action::Reload);
                    land(app);
                }
            };
            std::fs::remove_file(dir.join("a.txt")).unwrap();
            seen(&mut app);
            assert_eq!((app.cut_paths().len(), board.take_order()), (2, None), "one is still there to paste");
            std::fs::remove_file(dir.join("b.txt")).unwrap();
            seen(&mut app);
            assert_eq!(board.take_order(), Some(Order::Clear(Whose::Lumen)), "refocus: {refocus}");
            std::fs::write(dir.join("a.txt"), "another file").unwrap();
            assert!(app.cut_paths().is_empty() && !app.can_paste(), "refocus: {refocus}");
        }
    }

    /// GNOME tells the selection again each time the window gets the focus.
    #[test]
    fn a_cut_told_again_while_it_is_pasted_is_still_taken_off() {
        let (ctx, mut app, dir) = app_in("app-clip-told-again");
        std::fs::write(dir.join("sub/a.txt"), "OLD").unwrap();
        let board = backend(&app);
        let cut = files(&[dir.join("a.txt")], Mode::Move);
        another_app(&mut app, &board, cut.clone());
        go_to(&ctx, &mut app, dir.join("sub"));
        // The question about the taken name holds the paste.
        app.handle_action(&ctx, Action::Paste);
        another_app(&mut app, &board, Clipped::Reading);
        let again = another_app(&mut app, &board, cut);
        app.answer_dialog(&ctx, Confirm::Yes);
        wait_paste(&ctx, &mut app);
        assert_eq!(app.clipboard, None);
        assert_eq!(board.take_order(), Some(Order::Clear(Whose::Other(again))), "the selection up now");
        crate::fs::ops::tests::purge_trashed_from(&dir.join("sub"));
    }

    /// GNOME ignores a `Clear` while the window has no focus.
    #[test]
    fn a_pasted_cut_that_comes_back_is_taken_off_again() {
        let (ctx, mut app, dir) = app_in("app-clip-comes-back");
        let board = backend(&app);
        let cut = files(&[dir.join("a.txt")], Mode::Move);
        let first = another_app(&mut app, &board, cut.clone());
        go_to(&ctx, &mut app, dir.join("sub"));
        app.handle_action(&ctx, Action::Paste);
        wait_paste(&ctx, &mut app);
        assert_eq!(board.take_order(), Some(Order::Clear(Whose::Other(first))));
        let back = another_app(&mut app, &board, cut.clone());
        assert!(!app.can_paste(), "its files are gone");
        assert_eq!(board.take_order(), Some(Order::Clear(Whose::Other(back))));
        std::fs::write(dir.join("a.txt"), "NEW").unwrap();
        another_app(&mut app, &board, cut);
        assert!(app.can_paste(), "cut again, with files there again");
        assert_eq!(board.take_order(), None);
    }

    /// B4: a clipboard manager that puts back whatever is emptied.
    #[test]
    fn a_pasted_cut_that_keeps_coming_back_is_cleared_twice_and_then_left() {
        let (ctx, mut app, dir) = app_in("app-clip-restored-forever");
        let board = backend(&app);
        let cut = files(&[dir.join("a.txt")], Mode::Move);
        another_app(&mut app, &board, cut.clone());
        go_to(&ctx, &mut app, dir.join("sub"));
        app.handle_action(&ctx, Action::Paste);
        wait_paste(&ctx, &mut app);
        assert!(board.take_order().is_some());
        let mut cleared = 0;
        for _ in 0..10 {
            another_app(&mut app, &board, cut.clone());
            cleared += usize::from(board.take_order().is_some());
            assert!(!app.can_paste(), "nothing to paste all the same");
        }
        assert_eq!(cleared, 2);
    }

    #[test]
    fn an_equal_looking_newer_cut_is_left_whole() {
        for own in [true, false] {
            let (ctx, mut app, dir) = app_in("app-clip-newer");
            std::fs::write(dir.join("sub/a.txt"), "OLD").unwrap();
            let board = backend(&app);
            let cut = Clip { paths: vec![dir.join("a.txt")], mode: Mode::Move };
            pick(&mut app, &["a.txt"]);
            app.handle_action(&ctx, Action::Cut);
            board.take_order();
            go_to(&ctx, &mut app, dir.join("sub"));
            // The question about the taken name holds the paste while the clipboard changes.
            app.handle_action(&ctx, Action::Paste);
            if own {
                go_to(&ctx, &mut app, dir.clone());
                pick(&mut app, &["a.txt"]);
                app.handle_action(&ctx, Action::Cut);
                board.take_order();
            } else {
                another_app(&mut app, &board, Clipped::Files(cut.clone()));
            }
            app.answer_dialog(&ctx, Confirm::Yes);
            wait_paste(&ctx, &mut app);
            assert!(!dir.join("a.txt").exists());
            assert_eq!(app.clipboard, Some(cut), "own: {own}");
            assert_eq!(board.take_order(), None, "own: {own}");
            crate::fs::ops::tests::purge_trashed_from(&dir.join("sub"));
        }
    }

    #[test]
    fn a_selection_not_seen_yet_is_not_cleared_by_a_finished_cut_or_by_escape() {
        let (ctx, mut app, dir) = app_in("app-clip-unseen");
        let (_from, paths) = elsewhere("app-clip-unseen-from", &["x.txt"]);
        let board = backend(&app);
        pick(&mut app, &["a.txt"]);
        app.handle_action(&ctx, Action::Cut);
        board.take_order();
        go_to(&ctx, &mut app, dir.join("sub"));
        app.handle_action(&ctx, Action::Paste);
        post(&board, files(&paths, Mode::Move));
        wait_paste(&ctx, &mut app);
        assert_eq!(board.take_order(), None);
        assert_eq!(app.clipboard, Some(Clip { paths: paths.clone(), mode: Mode::Move }));
        land(&mut app);
        pick(&mut app, &["a.txt"]);
        app.handle_action(&ctx, Action::Cut);
        board.take_order();
        post(&board, files(&paths, Mode::Move));
        app.handle_action(&ctx, Action::Cancel);
        assert_eq!(board.take_order(), None);
        assert!(app.clipboard.is_some());
    }

    /// B1: a newer copy is only known to be on its way: no older cut is pasted
    /// or cancelled, from the menus either.
    #[test]
    fn a_newer_selection_still_read_takes_lumens_cut_away() {
        let (ctx, mut app, dir) = app_in("app-clip-newer-reading");
        let board = backend(&app);
        pick(&mut app, &["a.txt"]);
        app.handle_action(&ctx, Action::Cut);
        board.take_order();
        go_to(&ctx, &mut app, dir.join("sub"));
        post(&board, Clipped::Reading);
        app.take_news();
        app.run_command(&ctx, Command::Paste);
        app.run_waiting_paste(&ctx);
        assert!(app.batch.is_none(), "it waits for the newer list");
        app.handle_action(&ctx, Action::Cancel);
        assert_eq!(board.take_order(), None, "nothing is emptied");
        assert!(dir.join("a.txt").exists());
    }

    #[test]
    fn escape_takes_lumens_cut_off_the_system_clipboard_but_leaves_another_apps() {
        let (ctx, mut app, dir) = app_in("app-clip-escape");
        let board = backend(&app);
        pick(&mut app, &["a.txt"]);
        app.handle_action(&ctx, Action::Cut);
        board.take_order();
        app.handle_action(&ctx, Action::Cancel);
        assert_eq!((app.clipboard.is_none(), board.take_order()), (true, Some(Order::Clear(Whose::Lumen))));
        assert!(app.tab.view.selected_entry().is_some());
        another_app(&mut app, &board, files(&[dir.join("b.txt")], Mode::Move));
        assert!(app.cut_paths().is_empty(), "another app's cut is not greyed");
        app.handle_action(&ctx, Action::Cancel);
        assert!(app.tab.view.selected_entry().is_none(), "Esc goes on to unselect");
        assert!(app.clipboard.is_some());
        assert_eq!(board.take_order(), None);
    }

    /// The patched egui-winit reads the clipboard's text for a Ctrl+V only
    /// while `text_edit_focused`. That loses no paste: a field takes one from
    /// the frame after it gets the keyboard, and it is then focused.
    #[test]
    fn a_field_takes_a_paste_only_once_it_has_the_keyboard() {
        use egui::{Key, Modifiers};
        let press = |key, modifiers| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers };
        let openers = [
            ("path box", Key::L, Modifiers::COMMAND),
            ("rename", Key::F2, Modifiers::NONE),
            ("tab search", Key::A, Modifiers::COMMAND | Modifiers::SHIFT),
            ("options", Key::Comma, Modifiers::COMMAND),
            // On Windows it opens once the shell answers, not on the press.
            #[cfg(not(windows))]
            ("menu", Key::F10, Modifiers::SHIFT),
        ];
        fn has(shape: &egui::Shape, word: &str) -> bool {
            match shape {
                egui::Shape::Text(text) => text.galley.text().contains(word),
                egui::Shape::Vec(shapes) => shapes.iter().any(|shape| has(shape, word)),
                _ => false,
            }
        }
        // A frame on a window of a real size; whether it drew `word`.
        let shows = |ctx: &egui::Context, app: &mut LumenApp, events: Vec<egui::Event>, word: &str| {
            let mut frame = eframe::Frame::_new_kittest();
            let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0)));
            let input = egui::RawInput { screen_rect, events, ..Default::default() };
            let output = ctx.run_ui(input, |ui| eframe::App::ui(app, ui, &mut frame));
            let shown = output.shapes.iter().any(|clipped| has(&clipped.shape, word));
            output.drop_without_applying_deltas();
            shown
        };
        for (field, key, modifiers) in openers {
            for together in [true, false] {
                let (ctx, mut app, _dir) = app_in("app-clip-field-focus");
                shows(&ctx, &mut app, vec![], "");
                pick(&mut app, &["a.txt"]);
                shows(&ctx, &mut app, vec![], "");
                assert!(!ctx.text_edit_focused(), "{field}");
                let mut events = vec![egui::Event::ModifiersChanged(modifiers), press(key, modifiers)];
                if together {
                    events.push(egui::Event::Paste("zzz".into()));
                }
                shows(&ctx, &mut app, events, "");
                assert!(ctx.text_edit_focused(), "{field}: asked for, and so read for");
                if !together {
                    shows(&ctx, &mut app, vec![egui::Event::ModifiersChanged(Modifiers::NONE), egui::Event::Paste("zzz".into())], "");
                }
                // Two frames: a box just opened may spend one measuring itself.
                let shown = (0..2).any(|_| shows(&ctx, &mut app, vec![], "zzz"));
                assert_eq!(shown, !together, "{field}, in the same frame: {together}");
            }
        }
    }

    #[test]
    fn files_from_another_app_are_planned_like_lumens_own() {
        let (ctx, mut app, dir) = app_in("app-clip-plan");
        let board = backend(&app);
        let paste = |app: &mut LumenApp, source: PathBuf, mode, into: PathBuf| {
            another_app(app, &board, files(&[source], mode));
            go_to(&ctx, app, into);
            app.handle_action(&ctx, Action::Paste);
            wait_paste(&ctx, app);
            land(app);
            (app.tab.view.error.take(), app.notice.take(), board.take_order())
        };
        let (error, ..) = paste(&mut app, dir.clone(), Mode::Copy, dir.join("sub"));
        assert_eq!(error, Some(format!("Cannot paste “{}” into itself", file_name(&dir).unwrap())), "a parent of the destination");
        let (error, ..) = paste(&mut app, dir.join("sub"), Mode::Move, dir.join("sub"));
        assert_eq!(error.as_deref(), Some("Cannot paste “sub” into itself"), "the destination itself");
        let (_, notice, order) = paste(&mut app, dir.join("a.txt"), Mode::Move, dir.clone());
        assert_eq!(notice.as_deref(), Some("“a.txt” is already in this folder"));
        assert_eq!(order, None, "still cut over there");
        paste(&mut app, dir.join("a.txt"), Mode::Copy, dir.clone());
        assert!(dir.join("a (copy).txt").exists(), "already there");
        let (error, ..) = paste(&mut app, dir.join("gone"), Mode::Copy, dir.clone());
        assert_eq!(error, Some(format!("No longer exists: {}", dir.join("gone").display())));
    }

    #[test]
    fn escape_drops_the_multi_selection_after_the_filter_and_before_the_copy() {
        let (ctx, mut app, dir) = app_in("app-escape-picks");
        app.clipboard = Some(Clip { paths: vec![dir.join("a.txt")], mode: Mode::Copy });
        app.paste(&ctx);
        app.handle_action(&ctx, Action::SelectAll);
        app.handle_action(&ctx, Action::TypeChar('t'));
        app.handle_action(&ctx, Action::Cancel);
        assert_eq!(app.tab.view.filter(), "");
        assert_eq!(app.tab.view.picked_count(), 3, "the filter went first");
        app.handle_action(&ctx, Action::Cancel);
        assert_eq!(app.tab.view.picked_count(), 0);
        assert!(!app.job.as_ref().unwrap().job.cancel_requested(), "the copy goes on");
        app.handle_action(&ctx, Action::CancelHeld);
        assert!(!app.job.as_ref().unwrap().job.cancel_requested(), "a held Esc stops at the picks");
        app.handle_action(&ctx, Action::Cancel);
        assert!(app.job.as_ref().unwrap().job.cancel_requested());
    }

    fn listing_of(dir: &Path) -> Listing {
        let entries = fs::lister::read_entries(dir).unwrap();
        Listing { id: 0, path: dir.to_path_buf(), result: Ok(entries), elapsed: Duration::ZERO }
    }

    /// Lists what the active tab asked for, synchronously, as a later frame would.
    fn land(app: &mut LumenApp) {
        let path = app.tab.lister.last_requested().expect("a listing was requested");
        let mut listing = listing_of(&path);
        listing.id = app.tab.lister.latest_id();
        app.apply(listing);
    }

    #[test]
    fn a_new_tab_opens_the_same_folder_after_this_one_with_its_own_history() {
        let (ctx, mut app, dir) = app_in("app-tab-new");
        app.handle_action(&ctx, Action::Activate); // into sub
        land(&mut app);
        app.tab.view.sort_by(SortColumn::Size);
        app.tab.view.toggle_hidden();
        assert!(app.tab.history.back_target().is_some());
        app.handle_action(&ctx, Action::NewTab);
        assert_eq!((app.tabs.len(), app.active), (2, 1));
        assert_eq!(app.tab.lister.last_requested(), Some(dir.join("sub")));
        land(&mut app);
        assert_eq!(app.tab.view.current, dir.join("sub"));
        assert_eq!(app.tab.view.sort.column, SortColumn::Size, "sort carried over");
        assert!(app.tab.view.show_hidden, "Ctrl+H carried over");
        assert!(app.tab.history.back_target().is_none(), "a fresh history");
        assert_eq!(app.tab_labels(), ["sub", "sub"]);
    }

    /// Goes to `folder` through the toolbar and lands its listing.
    fn go_and_land(ctx: &egui::Context, app: &mut LumenApp, folder: &Path) {
        app.handle_toolbar(ctx, ToolbarEvent::Go(folder.to_path_buf()));
        land(app);
        assert_eq!(app.tab.view.current, folder);
    }

    /// Goes up one folder through the toolbar's button and lands its listing.
    fn up_and_land(ctx: &egui::Context, app: &mut LumenApp) {
        app.handle_toolbar(ctx, ToolbarEvent::Up);
        land(app);
    }

    #[test]
    fn the_toolbar_shows_the_trail_left_by_going_up_while_the_tab_stays_on_it() {
        let (ctx, mut app, dir) = app_in("app-trail-up");
        let deep = dir.join("sub").join("deep");
        std::fs::create_dir(&deep).unwrap();
        assert_eq!(app.crumb_start().1, None, "no trail before a listing lands");
        go_and_land(&ctx, &mut app, &dir.join("sub"));
        go_and_land(&ctx, &mut app, &deep);
        assert_eq!(app.crumb_start().1, Some(deep.clone()));
        up_and_land(&ctx, &mut app);
        assert_eq!(app.tab.view.current, dir.join("sub"));
        assert_eq!(app.crumb_start().1, Some(deep.clone()), "S2: going up keeps the deeper folder shown");
        up_and_land(&ctx, &mut app);
        assert_eq!(app.tab.view.current, dir);
        assert_eq!(app.crumb_start().1, Some(deep.clone()), "S4: any folder of the trail keeps it");
        go_and_land(&ctx, &mut app, &dir.join("sub"));
        assert_eq!(app.crumb_start().1, Some(deep), "S4: going back down along it keeps it too");
    }

    #[test]
    fn entering_another_folder_off_the_trail_replaces_it() {
        let (ctx, mut app, dir) = app_in("app-trail-replace");
        let deep = dir.join("sub").join("deep");
        std::fs::create_dir(&deep).unwrap();
        std::fs::create_dir(dir.join("sub").join("other")).unwrap();
        std::fs::create_dir(dir.join("elsewhere")).unwrap();
        go_and_land(&ctx, &mut app, &deep);
        up_and_land(&ctx, &mut app);
        assert_eq!(app.crumb_start().1, Some(deep));
        let other = dir.join("sub").join("other");
        go_and_land(&ctx, &mut app, &other);
        assert_eq!(app.crumb_start().1, Some(other), "S4: a sibling of the trail's folder starts a new trail");
        up_and_land(&ctx, &mut app);
        let elsewhere = dir.join("elsewhere");
        go_and_land(&ctx, &mut app, &elsewhere);
        assert_eq!(app.crumb_start().1, Some(elsewhere), "S4: so does a folder elsewhere");
    }

    #[test]
    fn a_new_tab_starts_with_its_own_trail_and_leaves_the_old_one_alone() {
        let (ctx, mut app, dir) = app_in("app-trail-tabs");
        let deep = dir.join("sub").join("deep");
        std::fs::create_dir(&deep).unwrap();
        go_and_land(&ctx, &mut app, &deep);
        up_and_land(&ctx, &mut app);
        assert_eq!(app.crumb_start().1, Some(deep.clone()));
        app.handle_action(&ctx, Action::NewTab);
        assert_eq!((app.tabs.len(), app.active), (2, 1));
        assert_eq!(app.tab.view.current, dir.join("sub"), "the new tab opens the same folder");
        assert_eq!(app.crumb_start().1, None, "S4: the new tab has no trail before its listing lands");
        land(&mut app);
        assert_eq!(app.crumb_start().1, Some(dir.join("sub")), "S4: its trail starts at the folder it opened, not the old tab's");
        app.handle_action(&ctx, Action::PrevTab);
        land(&mut app);
        assert_eq!(app.active, 0);
        assert_eq!(app.crumb_start().1, Some(deep), "S4: the first tab kept its own");
    }

    #[test]
    fn a_listing_that_fails_leaves_the_trail_as_it_was() {
        let (ctx, mut app, dir) = app_in("app-trail-failed");
        let deep = dir.join("sub").join("deep");
        std::fs::create_dir(&deep).unwrap();
        go_and_land(&ctx, &mut app, &deep);
        up_and_land(&ctx, &mut app);
        let gone = dir.join("gone");
        app.handle_toolbar(&ctx, ToolbarEvent::Go(gone.clone()));
        let id = app.tab.lister.latest_id();
        app.apply(Listing { id, path: gone.clone(), result: Err(ListError::NotFound(gone)), elapsed: Duration::ZERO });
        assert_eq!(app.crumb_start().1, Some(deep), "S4: a folder that could not be read starts no trail");
    }

    #[test]
    fn the_breadcrumbs_option_hides_the_trail_without_forgetting_it() {
        let (ctx, mut app, dir) = app_in("app-trail-option");
        let deep = dir.join("sub").join("deep");
        std::fs::create_dir(&deep).unwrap();
        go_and_land(&ctx, &mut app, &deep);
        up_and_land(&ctx, &mut app);
        app.behavior.path_breadcrumbs = false;
        assert_eq!(app.crumb_start().1, None, "S2: off, the bar shows no trail");
        assert_eq!(app.tab.trail, Some(deep.clone()), "but the tab keeps tracking it");
        up_and_land(&ctx, &mut app);
        go_and_land(&ctx, &mut app, &dir.join("sub"));
        assert_eq!(app.crumb_start().1, None);
        app.behavior.path_breadcrumbs = true;
        assert_eq!(app.crumb_start().1, Some(deep), "S2: on again, the trail walked meanwhile shows");
    }

    #[test]
    fn the_compact_paths_option_decides_whether_the_crumbs_start_at_home() {
        let (_, mut app, _) = app_in("app-compact-paths");
        app.behavior.compact_paths = true;
        assert_eq!(app.crumb_start().0, fs::home_dir(), "S1: on, the crumbs start at home");
        app.behavior.compact_paths = false;
        assert_eq!(app.crumb_start().0, None, "S1: off, they start at the root");
    }

    #[test]
    fn the_trail_is_not_saved() {
        let (ctx, mut app, dir) = app_in("app-session-unsaved");
        let deep = dir.join("sub").join("deep");
        std::fs::create_dir(&deep).unwrap();
        go_and_land(&ctx, &mut app, &deep);
        up_and_land(&ctx, &mut app);
        assert_eq!(app.tab.trail, Some(deep));
        let saved = app.settings(true).to_text();
        assert!(!saved.contains("trail"), "S5: no trail key in the settings file:\n{saved}");
        let tabs: Vec<_> = saved.lines().filter(|line| line.starts_with("tab = ")).collect();
        assert_eq!(tabs, [format!("tab = {}", dir.join("sub").display())], "S5: a tab is saved as the folder it shows, not where its trail ends");
    }

    #[test]
    fn each_tab_keeps_its_own_folder_filter_and_selection() {
        let (ctx, mut app, dir) = app_in("app-tab-own");
        app.handle_action(&ctx, Action::TypeChar('b'));
        app.handle_action(&ctx, Action::TypeChar('.'));
        assert_eq!(app.tab.view.selected_entry().unwrap().name, "b.txt");
        app.handle_action(&ctx, Action::NewTab);
        land(&mut app);
        assert_eq!(app.tab.view.filter(), "", "the new tab starts unfiltered");
        app.handle_toolbar(&ctx, ToolbarEvent::Go(dir.join("sub")));
        land(&mut app);
        app.handle_action(&ctx, Action::PrevTab);
        assert_eq!(app.active, 0);
        assert_eq!(app.tab.view.current, dir);
        assert_eq!(app.tab.view.filter(), "b.");
        assert_eq!(app.tab.view.selected_entry().unwrap().name, "b.txt");
        let name = dir.file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(app.tab_labels(), [name, "sub".to_owned()]);
        app.handle_action(&ctx, Action::NextTab);
        assert_eq!(app.tab.view.current, dir.join("sub"));
    }

    #[test]
    fn switching_tabs_wraps_around_and_reloads_the_tab_shown() {
        let (ctx, mut app, dir) = app_in("app-tab-cycle");
        app.handle_action(&ctx, Action::NewTab);
        land(&mut app);
        app.handle_action(&ctx, Action::NextTab);
        assert_eq!(app.active, 0, "past the last tab comes the first");
        assert_eq!(app.tab.pending_nav, NavKind::Refresh, "it may have changed meanwhile");
        assert_eq!(app.tab.lister.last_requested(), Some(dir));
        app.handle_action(&ctx, Action::PrevTab);
        assert_eq!(app.active, 1, "before the first comes the last");
    }

    #[test]
    fn switching_tabs_stops_the_count_and_the_rename() {
        let (ctx, mut app, _) = app_in("app-tab-switch-stops");
        app.handle_action(&ctx, Action::NewTab);
        land(&mut app);
        app.handle_action(&ctx, Action::Count);
        app.handle_action(&ctx, Action::Rename);
        assert!(app.counting.is_some() && app.rename.is_some());
        app.handle_action(&ctx, Action::NextTab);
        assert!(app.counting.is_none() && app.rename.is_none());
    }

    #[test]
    fn closing_a_tab_shows_its_right_neighbour_and_the_last_tab_stays() {
        let (ctx, mut app, dir) = app_in("app-tab-close");
        app.handle_action(&ctx, Action::CloseTab);
        assert_eq!(app.tabs.len(), 1, "the only tab cannot be closed");
        app.handle_action(&ctx, Action::NewTab);
        land(&mut app);
        app.handle_toolbar(&ctx, ToolbarEvent::Go(dir.join("sub")));
        land(&mut app);
        app.handle_action(&ctx, Action::NewTab); // third tab, in sub
        land(&mut app);
        app.select_tab(&ctx, 1);
        app.handle_action(&ctx, Action::CloseTab);
        assert_eq!((app.tabs.len(), app.active), (2, 1), "the right neighbour moved into its place");
        assert_eq!(app.tab.view.current, dir.join("sub"));
        app.close_tab(&ctx, 1);
        assert_eq!((app.tabs.len(), app.active), (1, 0), "no right neighbour: the left one");
        assert_eq!(app.tab.view.current, dir);
    }

    #[test]
    fn closing_a_tab_in_the_background_keeps_the_one_on_screen() {
        let (ctx, mut app, dir) = app_in("app-tab-close-other");
        app.handle_action(&ctx, Action::NewTab);
        land(&mut app);
        app.handle_toolbar(&ctx, ToolbarEvent::Go(dir.join("sub")));
        land(&mut app);
        app.close_tab(&ctx, 0);
        assert_eq!((app.tabs.len(), app.active), (1, 0));
        assert_eq!(app.tab.view.current, dir.join("sub"));
    }

    #[test]
    fn a_closed_tab_opens_again_as_it_was_and_where_it_was() {
        let (ctx, mut app, dir) = app_in("app-tab-reopen");
        let sub = dir.join("sub");
        std::fs::write(sub.join("in1.txt"), "1").unwrap();
        std::fs::write(sub.join("in2.txt"), "2").unwrap();
        app.handle_toolbar(&ctx, ToolbarEvent::Go(sub.clone()));
        land(&mut app);
        app.handle_action(&ctx, Action::TypeChar('i'));
        app.handle_action(&ctx, Action::TypeChar('n'));
        app.tab.view.sort = Sort { column: SortColumn::Size, descending: true };
        app.tab.view.show_hidden = true;
        app.tab.view.selected = app.tab.view.rows.iter().position(|&i| app.tab.view.entry(i).name == "in2.txt");
        app.new_tab_at(&ctx, dir.clone());
        land(&mut app);
        app.tab.view.show_hidden = false;
        app.close_tab(&ctx, 0);
        assert_eq!(app.tab_folders(), std::slice::from_ref(&dir));

        app.handle_action(&ctx, Action::ReopenTab);
        assert_eq!((app.tab_folders(), app.active), (vec![sub.clone(), dir.clone()], 0), "in its place and on screen");
        land(&mut app);
        assert_eq!(app.tab.view.filter(), "in");
        assert_eq!(app.tab.view.sort, Sort { column: SortColumn::Size, descending: true });
        assert!(app.tab.view.show_hidden);
        assert_eq!(app.tab.view.selected_entry().unwrap().name, "in2.txt");
        assert_eq!(app.tab.history.back_target(), Some(&dir), "Back goes on from where it was");
        assert_eq!(app.notice, None);

        app.handle_action(&ctx, Action::ReopenTab);
        assert_eq!(app.tabs.len(), 2, "each closed tab opens again once");
    }

    #[test]
    fn a_flattened_tab_opens_again_flattened() {
        let (ctx, mut app, dir) = app_in("app-tab-reopen-flat");
        std::fs::write(dir.join("sub/inner.txt"), "I").unwrap();
        app.new_tab_at(&ctx, dir.clone());
        land(&mut app);
        app.handle_action(&ctx, Action::ToggleFlat);
        land_flat(&ctx, &mut app);
        app.handle_action(&ctx, Action::CloseTab);
        app.handle_action(&ctx, Action::ReopenTab);
        assert_eq!(app.active, 1);
        land(&mut app);
        land_flat(&ctx, &mut app);
        assert!(app.tab.view.is_flat() && shown_names(&app).contains(&"inner.txt".to_owned()));
    }

    #[test]
    fn closed_tabs_open_again_last_first_and_only_the_last_twenty() {
        let (ctx, mut app, dir) = app_in("app-tab-reopen-many");
        app.handle_action(&ctx, Action::ReopenTab);
        assert_eq!(app.tabs.len(), 1, "nothing was closed");
        for i in 0..22 {
            let folder = dir.join(format!("f{i}"));
            std::fs::create_dir(&folder).unwrap();
            app.new_tab_at(&ctx, folder);
            app.handle_action(&ctx, Action::CloseTab);
        }
        for i in (2..22).rev() {
            app.handle_action(&ctx, Action::ReopenTab);
            assert_eq!(app.tab.view.current, dir.join(format!("f{i}")));
        }
        app.handle_action(&ctx, Action::ReopenTab);
        assert_eq!(app.tabs.len(), 21, "the first two were forgotten");
    }

    #[test]
    fn a_closed_tab_whose_folder_is_gone_opens_the_nearest_one_without_its_filter() {
        let (ctx, mut app, dir) = app_in("app-tab-reopen-gone");
        app.new_tab_at(&ctx, dir.join("sub"));
        land(&mut app);
        app.handle_action(&ctx, Action::TypeChar('x'));
        app.handle_action(&ctx, Action::CloseTab);
        std::fs::remove_dir_all(dir.join("sub")).unwrap();
        app.handle_action(&ctx, Action::ReopenTab);
        land(&mut app);
        assert_eq!((app.tab.view.current.clone(), app.tab.view.filter()), (dir, ""));
        assert_eq!(app.notice.as_deref(), Some("“sub” is gone: this is the nearest folder left"));
    }

    fn saved_config() -> Config {
        Config {
            sort: Sort { column: SortColumn::Size, descending: true },
            show_hidden: true,
            sidebar: false,
            preview: true,
            window: Some([1000.0, 700.0]),
            maximized: true,
            bookmarks: vec![PathBuf::from("/srv"), PathBuf::from("/srv")],
            view: ui::view_size::ViewSize::new(65),
            columns: [250.0, 90.0, 140.0, 55.0, 60.0, 95.0],
            ..Config::default()
        }
    }

    fn look_of(app: &LumenApp) -> (u8, Sort) {
        (app.tab.view_size.percent(), app.tab.view.sort)
    }

    #[test]
    fn a_folder_opens_with_its_saved_view_and_one_without_with_the_default() {
        use crate::folder_views::{Rule, Scope};
        use ui::view_size::ViewSize;
        let (ctx, _, dir) = app_in("app-folder-rule");
        std::fs::create_dir(dir.join("other")).unwrap();
        let size_desc = Sort { column: SortColumn::Size, descending: true };
        let rule = Rule { folder: dir.join("sub"), scope: Scope::Folder, look: Look { view: ViewSize::new(100), sort: size_desc } };
        let config = Config { view: ViewSize::new(20), folder_views: FolderViews::from_rules(vec![rule]), ..Config::default() };
        let mut app = LumenApp::with_config(&ctx, dir.clone(), false, Settings { config, path: None, error: None });
        app.apply(listing_of(&dir));
        assert_eq!(look_of(&app), (20, Sort::default()), "no rule: the default");
        app.handle_action(&ctx, Action::ZoomIn);
        app.tab.view.sort_by(SortColumn::Size);
        let changed = (30, Sort { column: SortColumn::Size, descending: false });
        assert_eq!(look_of(&app), changed);
        app.apply(listing_of(&dir));
        assert_eq!(look_of(&app), changed, "a reload of the same folder keeps the visit's change");
        app.apply(listing_of(&dir.join("sub")));
        assert_eq!(look_of(&app), (100, size_desc), "its saved view");
        let names: Vec<_> = app.tab.view.rows.iter().map(|&i| app.tab.view.entry(i).name.clone()).collect();
        assert!(names.is_empty(), "sub is empty here: {names:?}");
        app.apply(listing_of(&dir.join("other")));
        assert_eq!(look_of(&app), (20, Sort::default()), "the change in the first folder lasted only that visit");
        let failed = Listing { id: 0, path: dir.join("gone"), result: Err(ListError::NotFound(dir.join("gone"))), elapsed: Duration::ZERO };
        app.handle_action(&ctx, Action::ZoomIn);
        app.apply(failed);
        assert_eq!(look_of(&app), (30, Sort::default()), "a folder that could not be read changes nothing");
    }

    #[test]
    fn the_saved_color_schemes_show_from_the_start_and_are_saved_back() {
        use ui::theme::{Scheme, Schemes};
        let (ctx, _, dir) = app_in("app-color-schemes");
        let schemes = Schemes { scheme: Scheme::Dracula, follow_system: true, light: Scheme::Altair, dark: Scheme::Gentleman };
        let config = Config { schemes, ..Config::default() };
        let app = LumenApp::with_config(&ctx, dir.clone(), false, Settings { config, path: None, error: None });
        assert_eq!(ctx.style_of(egui::Theme::Light).visuals, Scheme::Altair.visuals(egui::Theme::Light));
        assert_eq!(ctx.style_of(egui::Theme::Dark).visuals, Scheme::Gentleman.visuals(egui::Theme::Dark));
        assert_eq!(app.settings(false).schemes, schemes);
        let plain = egui::Context::default();
        LumenApp::with_config(&plain, dir, false, Settings { config: Config::default(), path: None, error: None });
        assert_eq!(plain.style_of(egui::Theme::Dark).visuals, Scheme::Lumen.visuals(egui::Theme::Dark), "Lumen's own colors by default");
        assert_eq!(plain.style_of(egui::Theme::Light).visuals, Scheme::Lumen.visuals(egui::Theme::Light));
    }

    #[test]
    fn the_listing_that_lands_is_sorted_with_the_folders_saved_order() {
        use crate::folder_views::{Rule, Scope};
        let (ctx, _, dir) = app_in("app-folder-rule-sort");
        std::fs::write(dir.join("sub/a-small.txt"), "1").unwrap();
        std::fs::write(dir.join("sub/z-big.txt"), "1234567890").unwrap();
        let size_desc = Sort { column: SortColumn::Size, descending: true };
        let rule = Rule { folder: dir.join("sub"), scope: Scope::Folder, look: Look { view: Default::default(), sort: size_desc } };
        let config = Config { folder_views: FolderViews::from_rules(vec![rule]), ..Config::default() };
        let mut app = LumenApp::with_config(&ctx, dir.clone(), false, Settings { config, path: None, error: None });
        app.apply(listing_of(&dir.join("sub")));
        let names: Vec<_> = app.tab.view.rows.iter().map(|&i| app.tab.view.entry(i).name.clone()).collect();
        assert_eq!(names, ["z-big.txt", "a-small.txt"], "biggest first, as saved");
    }

    #[test]
    fn a_change_under_a_rule_updates_it_and_one_elsewhere_never_moves_the_default() {
        use crate::folder_views::{Rule, Scope};
        use ui::view_size::ViewSize;
        let (ctx, _, dir) = app_in("app-folder-rule-keep");
        std::fs::create_dir(dir.join("sub/deep")).unwrap();
        let path = dir.join("cfg/lumen/config");
        let rule = Rule { folder: dir.join("sub"), scope: Scope::Tree, look: Look { view: ViewSize::new(100), sort: Sort::default() } };
        Config { folder_views: FolderViews::from_rules(vec![rule]), ..Config::default() }.save(&path).unwrap();
        let mut app = LumenApp::with_config(&ctx, dir.clone(), false, crate::config::open(Some(path.clone())));
        app.apply(listing_of(&dir.join("sub/deep")));
        assert_eq!(look_of(&app).0, 100, "covered by the rule above");
        app.handle_action(&ctx, Action::ZoomOut);
        app.save_settings(false);
        let saved = Config::load(&path).unwrap();
        let rules: Vec<_> = saved.folder_views.rules().iter().map(|r| (r.folder.clone(), r.look.view.percent())).collect();
        assert_eq!(rules, [(dir.join("sub"), 95)], "the rule the folder opens with keeps the change");
        app.apply(listing_of(&dir));
        assert_eq!(look_of(&app).0, 0, "no rule: the default");
        app.handle_action(&ctx, Action::ZoomIn);
        app.save_settings(false);
        let saved = Config::load(&path).unwrap();
        assert_eq!(saved.view, ViewSize::new(0), "the default did not move");
        assert_eq!(saved.folder_views.rules().len(), 1, "a change makes no rule");
    }

    #[test]
    fn each_tab_shows_its_own_view_and_a_new_one_carries_the_visits() {
        use ui::view_size::ViewSize;
        let (ctx, mut app, _dir) = app_in("app-tab-view");
        app.tab.view_size = ViewSize::new(100);
        app.handle_action(&ctx, Action::NewTab);
        land(&mut app);
        assert_eq!(app.tab.view_size, ViewSize::new(100), "the same folder, the same visit");
        app.handle_action(&ctx, Action::ZoomReset);
        app.select_tab(&ctx, 0);
        assert_eq!(app.tab.view_size, ViewSize::new(100), "the first tab kept its own");
        app.select_tab(&ctx, 1);
        assert_eq!(app.tab.view_size, ViewSize::new(0));
    }

    #[test]
    fn the_lock_saves_the_view_shown_forgets_it_and_sets_the_default() {
        use crate::folder_views::Scope;
        use ui::toolbar::SavedView;
        use ui::view_size::ViewSize;
        let (ctx, _, dir) = app_in("app-lock");
        let path = dir.join("cfg/lumen/config");
        let mut app = LumenApp::with_config(&ctx, dir.clone(), false, crate::config::open(Some(path.clone())));
        app.apply(listing_of(&dir));
        assert_eq!(app.saved_view(), SavedView { is_default: true, ..SavedView::default() });
        app.tab.view_size = ViewSize::new(65);
        app.tab.view.sort_by(SortColumn::Size);
        let shown = (65, Sort { column: SortColumn::Size, descending: false });
        assert!(!app.saved_view().is_default);
        app.handle_toolbar(&ctx, ToolbarEvent::SaveView(Some(Scope::Tree)));
        assert_eq!(app.saved_view().own, Some(Scope::Tree));
        app.save_settings(false);
        let rules = |path: &Path| -> Vec<_> {
            Config::load(path).unwrap().folder_views.rules().iter().map(|r| (r.folder.clone(), r.scope, r.look.view.percent(), r.look.sort)).collect()
        };
        assert_eq!(rules(&path), [(dir.clone(), Scope::Tree, shown.0, shown.1)], "written at once");
        app.apply(listing_of(&dir.join("sub")));
        assert_eq!(look_of(&app), shown, "its subfolders open with it");
        assert_eq!(app.saved_view(), SavedView { own: None, covered_by: Some(dir.clone()), is_default: false });
        app.apply(listing_of(&dir));
        app.handle_toolbar(&ctx, ToolbarEvent::SaveView(None));
        assert_eq!(app.saved_view().own, None);
        app.save_settings(false);
        assert!(rules(&path).is_empty(), "the rule is forgotten");
        assert_eq!(look_of(&app), shown, "forgetting keeps what is on screen");
        app.handle_toolbar(&ctx, ToolbarEvent::SetDefaultView);
        assert!(app.saved_view().is_default);
        app.save_settings(false);
        let saved = Config::load(&path).unwrap();
        assert_eq!((saved.view.percent(), saved.sort), shown, "the new default is written");
        app.apply(listing_of(&dir.join("sub")));
        assert_eq!(look_of(&app), shown, "a folder with no rule opens with the new default");
    }

    #[test]
    fn saved_settings_are_applied_at_startup() {
        let dir = crate::fs::ops::tests::fresh_fixture("app-config-start");
        let ctx = egui::Context::default();
        let settings = Settings { config: saved_config(), path: None, error: None };
        let app = LumenApp::with_config(&ctx, dir, false, settings);
        assert_eq!(app.tab.view.sort, Sort { column: SortColumn::Size, descending: true });
        assert!(app.tab.view.show_hidden);
        assert!(!app.sidebar_open);
        assert!(app.preview_open);
        assert_eq!(app.bookmarks.paths(), [PathBuf::from("/srv")], "repeats dropped");
        assert_eq!(app.window, Some([1000.0, 700.0]));
        assert!(app.maximized, "the window starts as it was left");
        assert_eq!(app.tab.view_size, ui::view_size::ViewSize::new(65));
        assert_eq!(app.columns, [250.0, 90.0, 140.0, 55.0, 60.0, 95.0]);
    }

    #[test]
    fn the_header_menu_sizes_columns_to_fit_restores_them_and_saves_them() {
        let (ctx, _, dir) = app_in("app-fit-columns");
        std::fs::write(dir.join("a rather long name for a file in this folder.txt"), "x").unwrap();
        let path = dir.join("cfg/lumen/config");
        let mut app = LumenApp::with_config(&ctx, dir.clone(), false, crate::config::open(Some(path.clone())));
        let entries = fs::lister::read_entries(&dir).unwrap();
        let listing = Listing { id: 0, path: dir.clone(), result: Ok(entries), elapsed: Duration::ZERO };
        app.tab.view.apply_listing(listing, None);
        // Fonts are loaded by a first frame.
        ctx.run_ui(egui::RawInput::default(), |_| {}).drop_without_applying_deltas();
        let fit = |app: &LumenApp, column| ui::file_list::fit_width(&ctx, &app.tab.view, column, &app.shown_columns);
        app.columns = [100.0; 6];
        app.run_command(&ctx, Command::FitColumn(0));
        assert_eq!(app.columns[0], fit(&app, 0));
        assert!(app.columns[0] > 250.0, "the long name fits: {}", app.columns[0]);
        assert_eq!(app.columns[1..], [100.0; 5], "only that column");
        app.run_command(&ctx, Command::RestoreColumns);
        assert_eq!(app.columns, ui::file_list::DEFAULT_WIDTHS);
        app.handle_action(&ctx, Action::FitColumns);
        let all: Vec<f32> = (0..6).map(|c| fit(&app, c)).collect();
        assert_eq!(app.columns.to_vec(), all, "Ctrl+Shift+F fits every column");
        app.run_command(&ctx, Command::RestoreColumns);
        app.run_command(&ctx, Command::FitAllColumns);
        assert_eq!(app.columns.to_vec(), all, "the menu's Size All Columns To Fit too");
        app.save_settings(false);
        assert_eq!(Config::load(&path).unwrap().columns, app.columns);
    }

    #[test]
    fn fit_all_columns_with_a_long_name_stays_inside_the_lists_width() {
        let (ctx, _, dir) = app_in("app-fit-all-inside");
        let long = format!("{}.txt", "a very long name ".repeat(12));
        std::fs::write(dir.join(&long), "x").unwrap();
        let mut app = LumenApp::with_config(&ctx, dir.clone(), false, crate::config::open(Some(dir.join("cfg/lumen/config"))));
        let entries = fs::lister::read_entries(&dir).unwrap();
        app.tab.view.apply_listing(Listing { id: 0, path: dir.clone(), result: Ok(entries), elapsed: Duration::ZERO }, None);
        ctx.run_ui(egui::RawInput::default(), |_| {}).drop_without_applying_deltas();
        let fit = |app: &LumenApp, column| ui::file_list::fit_width(&ctx, &app.tab.view, column, &app.shown_columns);
        assert!(fit(&app, 0) > 1000.0, "the long name needs {}", fit(&app, 0));
        ui::file_list::remember_width(&ctx, 1000.0);
        let room = ui::file_list::visible_width(&ctx, &app.shown_columns).unwrap();
        app.run_command(&ctx, Command::FitAllColumns);
        let total: f32 = app.columns.iter().sum();
        assert!((total - room).abs() < 0.5, "the shown columns share the room: {total} in {room}");
        assert_eq!((app.columns[1], app.columns[2]), (fit(&app, 1), fit(&app, 2)), "Type and Date Modified whole");
        assert!(app.columns[0] < fit(&app, 0) && app.columns[0] >= ui::file_list::NAME_MIN);
        // A hidden column takes no room.
        app.run_command(&ctx, Command::RestoreColumns);
        app.run_command(&ctx, Command::ToggleColumn(3));
        let room = ui::file_list::visible_width(&ctx, &app.shown_columns).unwrap();
        app.run_command(&ctx, Command::FitAllColumns);
        let shown: f32 = app.columns.iter().enumerate().filter(|&(c, _)| c != 3).map(|(_, w)| w).sum();
        assert!((shown - room).abs() < 0.5, "{shown} in {room}");
        assert_eq!(app.columns[3], fit(&app, 3));
        // A single column still fits its own content, whatever the room.
        app.run_command(&ctx, Command::FitColumn(0));
        assert_eq!(app.columns[0], fit(&app, 0));
    }

    #[test]
    fn columns_are_hidden_shown_again_restored_and_saved_but_name_stays() {
        let (ctx, _, dir) = app_in("app-hide-columns");
        let path = dir.join("cfg/lumen/config");
        let mut app = LumenApp::with_config(&ctx, dir.clone(), false, crate::config::open(Some(path.clone())));
        app.run_command(&ctx, Command::ToggleColumn(2));
        assert_eq!(app.shown_columns, [true, true, false, true, true, true]);
        app.run_command(&ctx, Command::ToggleColumn(0));
        assert!(app.shown_columns[0], "Name is never hidden");
        app.save_settings(false);
        assert_eq!(Config::load(&path).unwrap().shown_columns, app.shown_columns);
        app.run_command(&ctx, Command::ToggleColumn(2));
        assert!(app.shown_columns[2], "shown again");
        app.shown_columns[4] = false;
        app.columns[1] = 300.0;
        app.run_command(&ctx, Command::RestoreColumns);
        assert_eq!((app.shown_columns, app.columns), (ui::file_list::ALL_SHOWN, ui::file_list::DEFAULT_WIDTHS));
        let reopened = LumenApp::with_config(&ctx, dir.clone(), false, crate::config::open(Some(path.clone())));
        assert_eq!(reopened.shown_columns, [true, true, false, true, true, true], "loaded at startup");
    }

    #[test]
    fn columns_shift_left_and_right_are_restored_and_saved() {
        let (ctx, _, dir) = app_in("app-shift-columns");
        let path = dir.join("cfg/lumen/config");
        let mut app = LumenApp::with_config(&ctx, dir.clone(), false, crate::config::open(Some(path.clone())));
        app.run_command(&ctx, Command::ShiftColumnLeft(2));
        assert_eq!(app.column_order, [0, 2, 1, 3, 4, 5]);
        app.run_command(&ctx, Command::ShiftColumnRight(0));
        assert_eq!(app.column_order, [2, 0, 1, 3, 4, 5]);
        app.save_settings(false);
        assert_eq!(Config::load(&path).unwrap().column_order, [2, 0, 1, 3, 4, 5]);
        let reopened = LumenApp::with_config(&ctx, dir.clone(), false, crate::config::open(Some(path.clone())));
        assert_eq!(reopened.column_order, [2, 0, 1, 3, 4, 5], "loaded at startup");
        app.run_command(&ctx, Command::RestoreColumns);
        assert_eq!(app.column_order, ui::file_list::DEFAULT_ORDER);
    }

    #[test]
    fn resized_columns_are_saved() {
        let (ctx, _, dir) = app_in("app-columns");
        let path = dir.join("cfg/lumen/config");
        let mut app = LumenApp::with_config(&ctx, dir.clone(), false, crate::config::open(Some(path.clone())));
        app.columns[0] = 410.0;
        app.save_settings(false);
        assert_eq!(Config::load(&path).unwrap().columns[0], 410.0);
    }

    #[test]
    fn ctrl_plus_and_minus_move_the_view_slider_and_leave_the_default_alone() {
        use ui::view_size::ViewSize;
        let (ctx, _, dir) = app_in("app-zoom");
        let path = dir.join("cfg/lumen/config");
        let mut app = LumenApp::with_config(&ctx, dir.clone(), false, crate::config::open(Some(path.clone())));
        app.handle_action(&ctx, Action::ZoomOut);
        assert_eq!(app.tab.view_size, ViewSize::new(0), "already Details");
        let mut walked = Vec::new();
        for _ in 0..5 {
            app.handle_action(&ctx, Action::ZoomIn);
            walked.push(app.tab.view_size.name());
        }
        assert_eq!(walked, ["Tree", "List", "M Icons", "M Icons", "M Icons"]);
        assert_eq!(app.tab.view_size, ViewSize::new(40));
        app.handle_action(&ctx, Action::ZoomOut);
        assert_eq!(app.tab.view_size, ViewSize::new(35));
        app.save_settings(false);
        assert!(!path.exists(), "a folder with no rule: the default did not move, nothing to write");
        app.handle_action(&ctx, Action::ZoomReset);
        assert_eq!(app.tab.view_size, ViewSize::new(0), "Ctrl+0 goes back to Details");
        assert_eq!(ctx.zoom_factor(), 1.0, "the rest of the window never zooms");
    }

    #[test]
    fn in_the_icons_view_up_and_down_cross_rows_and_left_right_walk_the_cards() {
        use ui::grid::GridShape;
        let (ctx, mut app, _dir) = app_in("app-grid-keys");
        app.tab.view_size = ui::view_size::ViewSize::new(30);
        // sub / a.txt b.txt: the folder alone on the first row.
        app.grid = Some(GridShape::new(2, 1, 3));
        let mut at = |action| {
            app.handle_action(&ctx, action);
            app.tab.view.selected_entry().map(|e| e.name.clone()).unwrap()
        };
        assert_eq!(at(Action::First), "sub");
        assert_eq!(at(Action::Move(1)), "a.txt", "down: same place on the next row");
        assert_eq!(at(Action::Side(1)), "b.txt");
        assert_eq!(at(Action::Move(-1)), "sub", "up onto a shorter row: its last card");
        assert_eq!(at(Action::Side(-1)), "sub", "already the first");
        assert_eq!(at(Action::Move(5)), "a.txt", "a page down stops on the last row");
        app.handle_action(&ctx, Action::ExtendSide(1));
        assert_eq!(app.tab.view.picked_count(), 2, "Shift+Right picks on the way");
        app.handle_action(&ctx, Action::Extend(isize::MIN));
        assert_eq!(app.tab.view.selected, Some(0), "Shift+Home: the first card");
        assert!(app.tab.view.is_picked(0) && app.tab.view.is_picked(1) && !app.tab.view.is_picked(2), "from the anchor a.txt back to sub");
    }

    #[test]
    fn in_the_list_view_up_and_down_walk_a_column_and_left_right_cross_columns() {
        use ui::grid::GridShape;
        let (ctx, mut app, _dir) = app_in("app-list-keys");
        app.tab.view_size = ui::view_size::ViewSize::new(20);
        // Columns of 2: sub / a.txt b.txt.
        app.grid = Some(GridShape::new(2, 1, 3));
        let mut at = |action| {
            app.handle_action(&ctx, action);
            app.tab.view.selected_entry().map(|e| e.name.clone()).unwrap()
        };
        assert_eq!(at(Action::First), "sub");
        assert_eq!(at(Action::Move(1)), "a.txt", "down: the next cell, here the next column's top");
        assert_eq!(at(Action::Move(1)), "b.txt");
        assert_eq!(at(Action::Side(-1)), "sub", "left: the column before, held to its last cell");
        assert_eq!(at(Action::Side(1)), "a.txt", "right: same place in the next column");
    }

    #[test]
    fn in_details_left_and_right_do_not_move_the_selection() {
        let (ctx, mut app, _dir) = app_in("app-details-side");
        app.handle_action(&ctx, Action::First);
        app.handle_action(&ctx, Action::Side(1));
        assert_eq!(app.tab.view.selected, Some(0));
        app.handle_action(&ctx, Action::Move(1));
        assert_eq!(app.tab.view.selected, Some(1), "Down still moves one row");
    }

    #[test]
    fn a_new_view_fades_in_briefly_and_growing_icons_do_not() {
        use ui::view_size::ViewSize;
        let (_ctx, mut app, _dir) = app_in("app-view-fade");
        assert_eq!(app.list_opacity(0.0), 1.0, "nothing changed: drawn whole");
        app.tab.view_size = ViewSize::new(20);
        let start = app.list_opacity(10.0);
        assert!(start < 1.0, "List just picked: still fading in ({start})");
        let mid = app.list_opacity(10.0 + VIEW_FADE / 2.0);
        assert!(mid > start && mid < 1.0, "half way: {mid}");
        assert_eq!(app.list_opacity(10.0 + VIEW_FADE), 1.0, "done after the fade");
        app.tab.view_size = ViewSize::new(30);
        assert!(app.list_opacity(20.0) < 1.0, "List to M Icons is another view");
        app.tab.view_size = ViewSize::new(80);
        assert_eq!(app.list_opacity(20.0 + VIEW_FADE), 1.0, "M to XL grows the icons, no new fade");
    }

    /// What one window frame of the Icons view drew, and asked for.
    struct ZoomFrame {
        /// How far down the first file's name sits: the icon's side and the air above it.
        top: f32,
        /// Cards drawn along the first row of files.
        per_row: usize,
        /// The first file's name, as drawn.
        first: egui::Rect,
        /// The next frame was asked for at once. Anything in the app may ask for
        /// one (on Windows the shell's icons, a thumbnail or a disk read), so a
        /// settled grid may still find this true.
        repaint: bool,
        /// The zoom itself asked for the next frame: it was still easing.
        easing: bool,
        /// The slide of the cards asked for the next frame: they were still moving.
        sliding: bool,
        /// Every file's name as drawn, in order.
        names: Vec<(String, egui::Rect)>,
    }

    /// A window frame at egui time `time` with `events`, in a folder of files named `file-NNN.txt`.
    fn zoom_frame_with(ctx: &egui::Context, app: &mut LumenApp, time: f64, events: Vec<egui::Event>) -> ZoomFrame {
        let mut frame = eframe::Frame::_new_kittest();
        let input = egui::RawInput { time: Some(time), events, screen_rect: Some(crate::ui::testing::SCREEN), ..Default::default() };
        let mut output = ctx.run_ui(input, |ui| eframe::App::ui(app, ui, &mut frame));
        output.textures_delta.clear();
        let repaint = output.viewport_output.get(&egui::ViewportId::ROOT).is_some_and(|v| v.repaint_delay.is_zero());
        let mut texts = Vec::new();
        for clipped in &output.shapes {
            if let egui::epaint::Shape::Text(t) = &clipped.shape {
                texts.push((t.galley.text().to_owned(), t.galley.rect.translate(t.pos.to_vec2())));
            }
        }
        let files: Vec<egui::Rect> = texts.iter().filter(|(t, _)| t.starts_with("file-")).map(|(_, r)| *r).collect();
        let first = texts.iter().find(|(t, _)| t == "file-000.txt").map(|(_, r)| *r).expect("the first file is drawn");
        let per_row = files.iter().filter(|r| (r.top() - first.top()).abs() < 0.5).count();
        let names = texts.into_iter().filter(|(t, _)| t.starts_with("file-")).collect();
        ZoomFrame { top: first.top(), per_row, first, repaint, easing: app.zoom.easing(), sliding: app.slide.sliding(), names }
    }

    fn zoom_frame(ctx: &egui::Context, app: &mut LumenApp, time: f64) -> ZoomFrame {
        zoom_frame_with(ctx, app, time, vec![])
    }

    /// An app in the Icons view at `percent`, settled long ago.
    fn zoomed_app(name: &str, percent: u8) -> (egui::Context, LumenApp) {
        let dir = crate::fs::ops::tests::fresh_fixture(name);
        for n in 0..100 {
            std::fs::write(dir.join(format!("file-{n:03}.txt")), "x").unwrap();
        }
        let ctx = egui::Context::default();
        let mut app = LumenApp::new(&ctx, dir.clone(), false);
        let listing = Listing { id: 0, path: dir.clone(), result: Ok(fs::lister::read_entries(&dir).unwrap()), elapsed: Duration::ZERO };
        app.tab.view.apply_listing(listing, None);
        app.tab.shown_id = app.tab.lister.latest_id();
        drop_startup_listing(&app);
        app.tab.look_for = Some((dir, Look::default()));
        app.tab.view_size = ui::view_size::ViewSize::new(percent);
        for time in [1.0, 2.0, 3.0] {
            zoom_frame(&ctx, &mut app, time);
        }
        (ctx, app)
    }

    /// What a grid that has long shown `percent` draws.
    fn settled_at(name: &str, percent: u8) -> ZoomFrame {
        let (ctx, mut app) = zoomed_app(name, percent);
        zoom_frame(&ctx, &mut app, 4.0)
    }

    /// Proves the frame-wide repaint need is not the zoom's: something else in
    /// the app asking for a frame (on Windows the shell's icons, a thumbnail, a
    /// disk read) makes the whole window draw again, while the zoom, settled,
    /// has nothing to ask for. The T1 assertions read that need of the zoom's,
    /// so they hold on every platform.
    #[test]
    fn a_frame_the_background_asks_for_is_not_the_zoom_asking_for_one() {
        let (ctx, mut app) = zoomed_app("app-zoom-background", 30);
        ctx.request_repaint();
        let asked = zoom_frame(&ctx, &mut app, 4.0);
        assert!(asked.repaint, "the background asked for a frame: the whole window draws again");
        assert!(!asked.easing, "the zoom asked for none: it draws the size it has");
    }

    #[test]
    fn changing_the_icon_size_eases_the_drawn_cards_to_the_new_size_and_asks_for_frames_only_meanwhile() {
        use ui::view_size::ViewSize;
        let (ctx, mut app) = zoomed_app("app-zoom-ease", 30);
        let m = zoom_frame(&ctx, &mut app, 4.0);
        assert!(!m.easing, "settled: the zoom asks for no frame");
        let xl = settled_at("app-zoom-ease-xl", 100).top;
        assert!(xl > m.top + 100.0, "XL cards are far taller: {xl} against {}", m.top);

        app.tab.view_size = ViewSize::new(100);
        let start = zoom_frame(&ctx, &mut app, 10.0);
        assert_eq!(start.top, m.top, "the change frame starts from the old size");
        assert!(start.easing, "animating: the zoom asks for the next frame");
        assert!(start.repaint, "and that frame is drawn at once");
        let mid = zoom_frame(&ctx, &mut app, 10.04);
        assert!(mid.top > m.top && mid.top < xl, "mid-animation, between old and new: {} in ({}, {xl})", mid.top, m.top);
        assert!(mid.easing);
        let later = zoom_frame(&ctx, &mut app, 10.08);
        assert!(later.top > mid.top && later.top <= xl, "still growing: {} after {}", later.top, mid.top);
        let done = zoom_frame(&ctx, &mut app, 10.5);
        assert_eq!(done.top, xl, "ends exactly at the target");
        assert!(!zoom_frame(&ctx, &mut app, 10.6).easing, "settled again: the zoom asks for no frame");
        assert_eq!(app.tab.view_size, ViewSize::new(100), "the stored size is the target throughout");

        app.tab.view_size = ViewSize::new(30);
        zoom_frame(&ctx, &mut app, 20.0);
        assert!(zoom_frame(&ctx, &mut app, 20.04).top < xl, "shrinking eases too");
        assert_eq!(zoom_frame(&ctx, &mut app, 20.5).top, m.top);
    }

    #[test]
    fn a_change_during_the_animation_goes_on_from_the_size_drawn_then() {
        use ui::view_size::ViewSize;
        let (ctx, mut app) = zoomed_app("app-zoom-retarget", 30);
        let m = zoom_frame(&ctx, &mut app, 4.0).top;
        app.tab.view_size = ViewSize::new(100);
        zoom_frame(&ctx, &mut app, 10.0);
        let mid = zoom_frame(&ctx, &mut app, 10.05).top;
        assert!(mid > m);
        // Turned back half way: no jump to either end.
        app.tab.view_size = ViewSize::new(30);
        assert_eq!(zoom_frame(&ctx, &mut app, 10.05).top, mid, "the frame of the change keeps the size drawn");
        let back = zoom_frame(&ctx, &mut app, 10.08).top;
        assert!(back < mid && back > m, "heads back from {mid}: {back}");
        assert_eq!(zoom_frame(&ctx, &mut app, 11.0).top, m);
    }

    #[test]
    fn entering_the_grid_from_the_list_or_with_no_animation_time_shows_the_new_size_at_once() {
        use ui::view_size::ViewSize;
        let xl = settled_at("app-zoom-ref", 100).top;
        let (ctx, mut app) = zoomed_app("app-zoom-from-list", 20);
        app.tab.view_size = ViewSize::new(100);
        let first = zoom_frame(&ctx, &mut app, 10.0);
        assert_eq!(first.top, xl, "List to XL Icons: only the view's fade, no growing");
        // Inside the grid, a later change of size is the one that eases.
        app.tab.view_size = ViewSize::new(30);
        zoom_frame(&ctx, &mut app, 11.0);
        let mid = zoom_frame(&ctx, &mut app, 11.04).top;
        assert!(mid < xl && mid > zoom_frame(&ctx, &mut app, 12.0).top, "XL to M inside the grid eases: {mid}");

        let (ctx, mut app) = zoomed_app("app-zoom-no-time", 30);
        ctx.all_styles_mut(|s| s.animation_time = 0.0);
        app.tab.view_size = ViewSize::new(100);
        let now = zoom_frame(&ctx, &mut app, 10.0);
        assert_eq!(now.top, xl, "animation time 0: no easing");
        assert!(!zoom_frame(&ctx, &mut app, 10.01).easing, "no time: the zoom asks for no frame");
    }

    #[test]
    fn selection_scrolling_and_the_arrows_work_and_match_the_drawing_mid_animation() {
        use ui::view_size::ViewSize;
        let (ctx, mut app) = zoomed_app("app-zoom-keys", 30);
        let m = zoom_frame(&ctx, &mut app, 4.0);
        app.tab.view_size = ViewSize::new(100);
        zoom_frame(&ctx, &mut app, 10.0);
        let mid = zoom_frame(&ctx, &mut app, 10.04);
        let xl = settled_at("app-zoom-keys-xl", 100);
        assert!(mid.top > m.top && mid.top < xl.top);
        let rows = app.grid.map(|g| g.per_line).unwrap();
        assert!(rows <= mid.per_row, "the arrows use the row length the cards are sliding to ({rows}), the rows drawn are on their way ({})", mid.per_row);
        assert!(m.per_row > xl.per_row, "fewer cards fit as they grow ({} to {})", m.per_row, xl.per_row);

        // A click on the first file, drawn mid-way: its card is where it is drawn.
        let at = mid.first.center();
        let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        zoom_frame_with(&ctx, &mut app, 10.04, vec![egui::Event::PointerMoved(at)]);
        zoom_frame_with(&ctx, &mut app, 10.04, vec![button(true)]);
        zoom_frame_with(&ctx, &mut app, 10.04, vec![button(false)]);
        let name = |app: &LumenApp| app.tab.view.selected_entry().map(|e| e.name.clone());
        assert_eq!(name(&app).as_deref(), Some("file-000.txt"), "clicked mid-animation");

        // Down moves a row of the drawn length, Right one card.
        app.handle_action(&ctx, Action::Move(1));
        let down = app.tab.view.selected.unwrap();
        assert_eq!(down, app.tab.view.rows.iter().position(|&i| app.tab.view.entry(i).name == "file-000.txt").unwrap() + rows);
        app.handle_action(&ctx, Action::Side(1));
        assert_eq!(app.tab.view.selected, Some(down + 1));
        app.tab.view.scroll = Some(Scroll::Instant);
        let after = zoom_frame(&ctx, &mut app, 10.06);
        assert!(after.top > mid.top, "still animating after the keys");
        assert!(app.tab.view.selected.is_some());
    }

    /// Frames of the zoom every 4 ms from `from` to the end of the easing and a bit more; the first one
    /// where the cards are drawn in rows of another length than the grid is heading for, if any.
    fn first_lagging_frame(ctx: &egui::Context, app: &mut LumenApp, from: f64) -> Option<(f64, ZoomFrame)> {
        for step in 0..40 {
            let time = from + f64::from(step) * 0.004;
            let frame = zoom_frame(ctx, app, time);
            if app.grid.is_some_and(|g| g.per_line != frame.per_row) {
                return Some((time, frame));
            }
        }
        None
    }

    #[test]
    fn when_a_size_change_changes_the_row_length_the_cards_slide_and_clicks_and_keys_follow_what_is_drawn() {
        use ui::view_size::ViewSize;
        let (ctx, mut app) = zoomed_app("app-slide", 30);
        let m = zoom_frame(&ctx, &mut app, 4.0);
        app.tab.view_size = ViewSize::new(100);
        zoom_frame(&ctx, &mut app, 10.0);
        let (time, start) = first_lagging_frame(&ctx, &mut app, 10.004).expect("the row length changed on some frame of the zoom, and the cards lagged behind it");
        let target = app.grid.unwrap().per_line;
        assert!(start.per_row > target && start.per_row < m.per_row + 1, "still in the old rows: {} (heading for {target})", start.per_row);
        assert!(start.sliding, "sliding: the slide asks for the next frame");
        assert!(start.repaint, "and that frame is drawn at once");

        // Mid-slide: a click on the last card drawn, where it is drawn, picks it.
        let mid = zoom_frame(&ctx, &mut app, time + ZOOM_TIME / 2.0);
        assert!(mid.sliding);
        // A click where a card is drawn picks that card (the one on top where cards overlap mid-slide):
        // some card that has moved from where it began is picked by a click on its name as drawn.
        let at = time + ZOOM_TIME / 2.0;
        let mut candidates: Vec<(String, egui::Rect)> = mid.names.iter().filter(|(_, r)| ctx.content_rect().contains(r.center())).cloned().collect();
        candidates.sort_by(|a, b| b.0.cmp(&a.0));
        let mut picked = None;
        for (name, rect) in candidates {
            let button = |pressed| egui::Event::PointerButton { pos: rect.center(), button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
            zoom_frame_with(&ctx, &mut app, at, vec![egui::Event::PointerMoved(rect.center())]);
            zoom_frame_with(&ctx, &mut app, at, vec![button(true)]);
            zoom_frame_with(&ctx, &mut app, at, vec![button(false)]);
            if app.tab.view.selected_entry().is_some_and(|e| e.name == name) {
                picked = Some((name, rect));
                break;
            }
        }
        let (name, rect) = picked.expect("a click on a card where it is drawn picks it");
        let began = start.names.iter().find(|(n, _)| *n == name).map(|(_, r)| *r).expect("it was drawn when the slide began");
        assert!((rect.min - began.min).length() > 1.0, "{name} had moved from {began:?} to {rect:?}");

        // The arrows count the rows the cards are heading for.
        let (index, rows) = (app.tab.view.selected.unwrap(), app.grid.unwrap().per_line);
        app.handle_action(&ctx, Action::Move(1));
        assert_eq!(app.tab.view.selected, Some(index + rows));
        app.handle_action(&ctx, Action::Side(1));
        assert_eq!(app.tab.view.selected, Some(index + rows + 1));

        assert_eq!(app.tab.view_size, ViewSize::new(100), "the stored size is the target throughout");
    }

    #[test]
    fn cards_do_not_slide_entering_the_grid_from_the_list_or_with_no_animation_time() {
        use ui::view_size::ViewSize;
        let (ctx, mut app) = zoomed_app("app-slide-list", 20);
        app.tab.view_size = ViewSize::new(100);
        zoom_frame(&ctx, &mut app, 10.0);
        assert!(first_lagging_frame(&ctx, &mut app, 10.004).is_none(), "List to XL Icons: no sliding");

        let (ctx, mut app) = zoomed_app("app-slide-no-time", 30);
        ctx.all_styles_mut(|s| s.animation_time = 0.0);
        app.tab.view_size = ViewSize::new(100);
        zoom_frame(&ctx, &mut app, 10.0);
        assert!(first_lagging_frame(&ctx, &mut app, 10.004).is_none(), "animation time 0: no sliding");
    }

    #[test]
    fn a_size_change_during_the_slide_goes_on_without_jumping_and_ends_in_the_rows_of_the_target() {
        use ui::view_size::ViewSize;
        let (ctx, mut app) = zoomed_app("app-slide-retarget", 30);
        let m = zoom_frame(&ctx, &mut app, 4.0);
        app.tab.view_size = ViewSize::new(100);
        zoom_frame(&ctx, &mut app, 10.0);
        let (time, _) = first_lagging_frame(&ctx, &mut app, 10.004).expect("a slide");
        zoom_frame(&ctx, &mut app, time + 0.02);
        app.tab.view_size = ViewSize::new(30);
        let turned = zoom_frame(&ctx, &mut app, time + 0.02);
        assert!(turned.sliding || turned.easing, "turned back: still moving");
        for later in 1..4 {
            zoom_frame(&ctx, &mut app, time + f64::from(later));
        }
        let end = zoom_frame(&ctx, &mut app, time + 4.0);
        assert_eq!((end.per_row, end.top), (m.per_row, m.top), "back to where it began");
        // Settled: neither the zoom nor the slide asks for a frame (background
        // work, such as Windows' shell icons, may still ask for one of its own).
        ctx.request_repaint();
        let settled = zoom_frame(&ctx, &mut app, time + 5.0);
        assert!(settled.repaint, "the background asked for a frame: the whole window draws again");
        assert!(!settled.sliding && !settled.easing, "nothing asked for once the cards have settled");
    }

    #[test]
    fn eguis_own_whole_window_zoom_is_off() {
        let (ctx, _app, _dir) = app_in("app-zoom-egui");
        assert!(!ctx.options(|o| o.zoom_with_keyboard), "Ctrl+Plus must zoom only the list");
    }

    #[test]
    fn a_changed_setting_is_written_at_once_but_a_resize_only_on_close() {
        let (ctx, _, dir) = app_in("app-config-save");
        let path = dir.join("cfg/lumen/config");
        let mut app = LumenApp::with_config(&ctx, dir.clone(), false, crate::config::open(Some(path.clone())));
        app.save_settings(false);
        assert!(!path.exists(), "nothing changed, nothing written");
        app.handle_action(&ctx, Action::ToggleBookmark);
        app.handle_action(&ctx, Action::ToggleHidden);
        app.tab.view.sort_by(SortColumn::Modified);
        app.handle_menu(&ctx, AppMenuEvent::ToggleSidebar);
        app.handle_action(&ctx, Action::TypeChar(' ')); // preview
        app.save_settings(false);
        let written = Config::load(&path).unwrap();
        assert_eq!(written.bookmarks, std::slice::from_ref(&dir));
        assert!(written.show_hidden && !written.sidebar && written.preview);
        assert_eq!(written.sort, Sort::default(), "a sort in a folder with no rule lasts the visit");
        app.window = Some([900.0, 600.0]);
        app.save_settings(false);
        assert_eq!(Config::load(&path).unwrap().window, None, "a resize alone is not written");
        app.save_settings(true);
        assert_eq!(Config::load(&path).unwrap().window, Some([900.0, 600.0]), "closing writes it");
    }

    /// `end_frame` in a frame where the window has `inner` size and is `maximized` (None: not reported).
    fn end_frame_in(ctx: &egui::Context, app: &mut LumenApp, inner: egui::Vec2, maximized: Option<bool>) {
        let mut input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, inner)), ..Default::default() };
        let info = input.viewports.entry(egui::ViewportId::ROOT).or_default();
        info.inner_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, inner));
        info.maximized = maximized;
        let mut output = ctx.run_ui(input, |ui| app.end_frame(ui.ctx()));
        output.textures_delta.clear();
    }

    #[test]
    fn a_maximized_window_is_remembered_with_the_size_it_restores_to() {
        let (ctx, mut app, _) = app_in("app-window-maximized");
        end_frame_in(&ctx, &mut app, egui::vec2(900.0, 600.0), Some(false));
        assert_eq!((app.window, app.maximized), (Some([900.0, 600.0]), false), "restored: its size, not maximized");
        end_frame_in(&ctx, &mut app, egui::vec2(1920.0, 1040.0), Some(true));
        assert_eq!((app.window, app.maximized), (Some([900.0, 600.0]), true), "maximized: the restored size is kept");
        end_frame_in(&ctx, &mut app, egui::vec2(1920.0, 1040.0), None);
        assert_eq!((app.window, app.maximized), (Some([900.0, 600.0]), true), "nothing reported: as it was");
        end_frame_in(&ctx, &mut app, egui::vec2(800.0, 500.0), Some(false));
        assert_eq!((app.window, app.maximized), (Some([800.0, 500.0]), false), "restored again: the new size");
    }

    #[test]
    fn closing_a_maximized_window_writes_maximized_and_the_restored_size() {
        let (ctx, mut app, dir) = app_in("app-window-maximized-saved");
        let path = dir.join("config");
        app.config_path = Some(path.clone());
        end_frame_in(&ctx, &mut app, egui::vec2(900.0, 600.0), Some(false));
        end_frame_in(&ctx, &mut app, egui::vec2(1920.0, 1040.0), Some(true));
        app.save_settings(true);
        let written = Config::load(&path).unwrap();
        assert_eq!((written.window, written.maximized), (Some([900.0, 600.0]), true));
        assert!(app.saved.window.is_some() && app.saved.maximized, "what was written is what is saved");
    }

    #[test]
    fn the_window_size_is_remembered_unzoomed_so_a_smaller_font_does_not_grow_it_on_every_start() {
        let (ctx, mut app, _) = app_in("app-window-zoomed");
        // Font Size 8 zooms the interface to 0.8: a window 960x640 points wide
        // before the zoom spans 1200x800 zoomed points. The window opens
        // before the zoom applies, so the unzoomed size is the one to keep.
        ctx.set_zoom_factor(0.8);
        let mut input = egui::RawInput::default();
        let info = input.viewports.entry(egui::ViewportId::ROOT).or_default();
        info.native_pixels_per_point = Some(1.25);
        info.inner_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0)));
        info.maximized = Some(false);
        for _ in 0..2 {
            let mut output = ctx.run_ui(input.clone(), |ui| app.end_frame(ui.ctx()));
            output.textures_delta.clear();
        }
        let [w, h] = app.window.unwrap();
        assert!((w - 960.0).abs() < 0.01 && (h - 640.0).abs() < 0.01, "{w}x{h}");
    }

    /// One `end_frame` with the zoom factor `zoom`, the window's `inner` size
    /// and the native scale `native` (None: the viewport does not report it).
    fn zoomed_end_frame(ctx: &egui::Context, app: &mut LumenApp, zoom: f32, native: Option<f32>, inner: egui::Vec2) {
        ctx.set_zoom_factor(zoom);
        let mut input = egui::RawInput::default();
        let info = input.viewports.entry(egui::ViewportId::ROOT).or_default();
        info.native_pixels_per_point = native;
        info.inner_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, inner));
        info.maximized = Some(false);
        let mut output = ctx.run_ui(input, |ui| app.end_frame(ui.ctx()));
        output.textures_delta.clear();
    }

    #[test]
    fn the_frame_where_the_zoom_changes_does_not_save_a_mis_scaled_size() {
        let (ctx, mut app, _) = app_in("app-window-zoom-change");
        zoomed_end_frame(&ctx, &mut app, 1.0, Some(1.25), egui::vec2(1200.0, 800.0));
        assert_eq!(app.window, Some([1200.0, 800.0]), "zoom 1: the size as it is");
        // The zoom becomes 0.8, but the rect still comes in the old zoom's points.
        zoomed_end_frame(&ctx, &mut app, 0.8, Some(1.25), egui::vec2(1200.0, 800.0));
        assert_eq!(app.window, Some([1200.0, 800.0]), "the changing frame keeps the size it had");
        // The next frame brings the rect in the new points: 1500x1000 zoomed = 1200x800.
        zoomed_end_frame(&ctx, &mut app, 0.8, Some(1.25), egui::vec2(1500.0, 1000.0));
        let [w, h] = app.window.unwrap();
        assert!((w - 1200.0).abs() < 0.01 && (h - 800.0).abs() < 0.01, "{w}x{h}");
    }

    #[test]
    fn without_a_native_scale_the_zoom_factor_still_unzooms_the_size() {
        let (ctx, mut app, _) = app_in("app-window-no-native");
        zoomed_end_frame(&ctx, &mut app, 0.8, None, egui::vec2(1200.0, 800.0));
        zoomed_end_frame(&ctx, &mut app, 0.8, None, egui::vec2(1200.0, 800.0));
        let [w, h] = app.window.unwrap();
        assert!((w - 960.0).abs() < 0.01 && (h - 640.0).abs() < 0.01, "{w}x{h}");
    }

    #[test]
    fn a_zoom_of_one_keeps_the_size_as_it_is_with_or_without_a_native_scale() {
        let (ctx, mut app, _) = app_in("app-window-zoom-one");
        zoomed_end_frame(&ctx, &mut app, 1.0, Some(2.0), egui::vec2(900.0, 600.0));
        assert_eq!(app.window, Some([900.0, 600.0]));
        zoomed_end_frame(&ctx, &mut app, 1.0, None, egui::vec2(800.0, 500.0));
        assert_eq!(app.window, Some([800.0, 500.0]));
    }

    #[test]
    fn a_zero_or_non_finite_native_scale_never_saves_infinity_or_nan() {
        let (ctx, mut app, _) = app_in("app-window-bad-native");
        zoomed_end_frame(&ctx, &mut app, 1.0, Some(1.0), egui::vec2(900.0, 600.0));
        for bad in [0.0, f32::NAN, f32::INFINITY, -1.0] {
            zoomed_end_frame(&ctx, &mut app, 1.0, Some(bad), egui::vec2(700.0, 500.0));
            let [w, h] = app.window.unwrap();
            assert!(w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0, "native {bad}: {w}x{h}");
        }
    }

    #[test]
    fn a_settings_path_through_a_file_is_reported() {
        let (ctx, _, dir) = app_in("app-config-blocked");
        std::fs::write(dir.join("blocker"), "not a folder").unwrap();
        let path = dir.join("blocker/lumen/config");
        let mut app = LumenApp::with_config(&ctx, dir.clone(), false, crate::config::open(Some(path)));
        app.handle_action(&ctx, Action::ToggleHidden);
        app.save_settings(false);
        // Linux refuses to read through a file (ENOTDIR). Windows reports it as
        // missing, so the problem shows up when the change is saved instead.
        let error = if cfg!(unix) {
            app.tab.error_after_load.clone().expect("told once the folder lists")
        } else {
            app.tab.view.error.clone().expect("told when saving")
        };
        let told = if cfg!(unix) { "Cannot read settings" } else { "Cannot save settings" };
        assert!(error.starts_with(told), "{error}");
        assert_eq!(std::fs::read_to_string(dir.join("blocker")).unwrap(), "not a folder");
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_save_says_so_once() {
        use std::os::unix::fs::PermissionsExt;
        let (ctx, _, dir) = app_in("app-config-fail");
        let locked = dir.join("locked");
        std::fs::create_dir(&locked).unwrap();
        let mut app = LumenApp::with_config(&ctx, dir, false, crate::config::open(Some(locked.join("config"))));
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o555)).unwrap();
        app.handle_action(&ctx, Action::ToggleHidden);
        app.save_settings(false);
        let first = app.tab.view.error.take();
        app.save_settings(false);
        let second = app.tab.view.error.take();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
        let error = first.expect("the failure is shown");
        assert!(error.starts_with("Cannot save settings: "), "{error}");
        assert_eq!(second, None, "not repeated every frame");
    }

    #[test]
    fn two_windows_keep_each_others_bookmarks() {
        let (ctx, _, dir) = app_in("app-config-two");
        let path = dir.join("cfg/lumen/config");
        let open = || crate::config::open(Some(path.clone()));
        let mut a = LumenApp::with_config(&ctx, dir.clone(), false, open());
        let mut b = LumenApp::with_config(&ctx, dir.clone(), false, open());
        a.handle_action(&ctx, Action::ToggleBookmark);
        a.save_settings(false);
        b.handle_action(&ctx, Action::ToggleHidden);
        b.save_settings(false);
        b.window = Some([900.0, 600.0]);
        b.save_settings(true); // B closes after a resize
        let written = Config::load(&path).unwrap();
        assert_eq!(written.bookmarks, std::slice::from_ref(&dir), "A's bookmark survives B");
        assert!(written.show_hidden, "B's own change is there too");
        assert_eq!(b.bookmarks.paths(), std::slice::from_ref(&dir), "B now lists A's bookmark");
        a.save_settings(false);
        assert!(Config::load(&path).unwrap().show_hidden, "A does not undo B's Ctrl+H");
    }

    #[cfg(unix)]
    #[test]
    fn an_unreadable_settings_file_is_left_alone_on_close() {
        use std::os::unix::fs::PermissionsExt;
        let (ctx, _, dir) = app_in("app-config-unreadable");
        let path = dir.join("config");
        std::fs::write(&path, "bookmark = /srv\nsidebar = false\n").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
        let mut app = LumenApp::with_config(&ctx, dir.clone(), false, crate::config::open(Some(path.clone())));
        app.handle_action(&ctx, Action::ToggleBookmark);
        app.window = Some([900.0, 600.0]);
        app.save_settings(true);
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "bookmark = /srv\nsidebar = false\n");
        let error = app.tab.error_after_load.clone().expect("told once the folder lists");
        assert!(error.starts_with("Cannot read settings"), "{error}");
    }

    /// A long, fixed pseudo-random run of tab operations keeps the bookkeeping sound.
    #[test]
    fn random_tab_operations_keep_the_slots_consistent() {
        let (ctx, mut app, dir) = app_in("app-tab-fuzz");
        let mut seed: u64 = 0x5eed;
        let mut next = |n: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as usize % n
        };
        for _ in 0..2000 {
            match next(9) {
                0 => app.handle_action(&ctx, Action::NewTab),
                8 => app.handle_action(&ctx, Action::ReopenTab),
                1 => app.handle_action(&ctx, Action::NextTab),
                2 => app.handle_action(&ctx, Action::PrevTab),
                3 => app.handle_action(&ctx, Action::CloseTab),
                4 => app.close_tab(&ctx, next(app.tabs.len() + 1)),
                5 => app.select_tab(&ctx, next(app.tabs.len() + 1)),
                6 => app.handle_toolbar(&ctx, ToolbarEvent::Go(dir.join("sub"))),
                _ => {}
            }
            if next(2) == 0 && app.tab.lister.last_requested().is_some() {
                land(&mut app);
            }
            assert!(app.active < app.tabs.len());
            for (i, slot) in app.tabs.iter().enumerate() {
                assert_eq!(slot.is_none(), i == app.active, "only the tab on screen has an empty slot");
            }
            assert_eq!(app.tab_labels().len(), app.tabs.len());
        }
    }

    #[test]
    fn visited_folders_are_scored_for_the_quick_jump_and_saved_on_closing() {
        let (ctx, _, dir) = app_in("app-visits");
        let saved = vec![places::Visit { path: dir.join("old"), score: 3.0, at: 5 }];
        let config = Config { visited: saved.clone(), ..Config::default() };
        let mut app = LumenApp::with_config(&ctx, dir.clone(), false, Settings { config, path: None, error: None });
        assert_eq!(app.visits.list(), saved, "loaded from the settings");
        app.apply(listing_of(&dir.join("sub")));
        app.tab.pending_nav = NavKind::Refresh;
        app.apply(listing_of(&dir.join("sub")));
        app.tab.pending_nav = NavKind::New;
        let failed = Listing { id: 0, path: dir.join("gone"), result: Err(ListError::NotFound(dir.join("gone"))), elapsed: Duration::ZERO };
        app.apply(failed);
        let paths: Vec<PathBuf> = app.visits.list().iter().map(|v| v.path.clone()).collect();
        assert_eq!(paths, [dir.join("sub"), dir.join("old")], "a refresh or a failure is no visit");
        assert_eq!(app.visits.list()[0].score, 1.0);
        assert_eq!(app.settings(false).visited, saved, "written when Lumen closes");
        assert_eq!(app.settings(true).visited, app.visits.list());
    }

    #[test]
    fn visited_folders_become_recents_but_refreshes_and_failures_do_not() {
        let (_ctx, mut app, dir) = app_in("app-recents");
        app.apply(listing_of(&dir.join("sub")));
        assert_eq!(app.recents.paths(), [dir.join("sub")]);
        app.tab.pending_nav = NavKind::Back;
        app.apply(listing_of(&dir));
        assert_eq!(app.recents.paths(), [dir.clone(), dir.join("sub")]);
        app.tab.pending_nav = NavKind::Refresh;
        app.apply(listing_of(&dir.join("sub")));
        assert_eq!(app.recents.paths()[0], dir, "a refresh is not a visit");
        app.tab.pending_nav = NavKind::New;
        let failed = Listing { id: 0, path: dir.join("gone"), result: Err(ListError::NotFound(dir.join("gone"))), elapsed: Duration::ZERO };
        app.apply(failed);
        assert_eq!(app.recents.paths().len(), 2);
    }

    #[test]
    fn nothing_inside_the_trash_can_be_trashed_again() {
        let (_ctx, mut app, dir) = app_in("app-trash-guard");
        app.trash = Some(dir.clone());
        app.ask_trash();
        assert!(app.dialog.is_none(), "no confirmation is offered");
        assert_eq!(app.tab.view.error.as_deref(), Some("This is already in the trash"));
        assert!(dir.join("sub").exists());
        app.trash = Some(dir.join("elsewhere"));
        app.tab.view.error = None;
        app.ask_trash();
        assert!(app.dialog.is_some(), "outside the trash Delete still asks");
    }

    #[test]
    fn the_panel_button_and_ctrl_b_show_and_hide_the_side_panel() {
        let (ctx, mut app, _) = app_in("app-sidebar-toggle");
        assert!(app.sidebar_open, "open by default");
        app.handle_menu(&ctx, AppMenuEvent::ToggleSidebar);
        assert!(!app.sidebar_open);
        app.handle_menu(&ctx, AppMenuEvent::ToggleSidebar);
        assert!(app.sidebar_open);
        app.handle_action(&ctx, Action::ToggleSidebar);
        assert!(!app.sidebar_open, "Ctrl+B");
    }

    #[test]
    fn the_side_panel_slides_in_and_out_over_a_short_animation() {
        let (ctx, mut app, _) = app_in("app-sidebar-slide");
        // The width the side panel takes from the window at `time`.
        let width_at = |app: &mut LumenApp, time: f64| {
            let mut width = 0.0;
            let input = egui::RawInput { time: Some(time), screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))), ..Default::default() };
            ctx.run_ui(input, |ui| {
                let left = ui.available_rect_before_wrap().left();
                app.show_sidebar(&ctx, ui);
                width = ui.available_rect_before_wrap().left() - left;
            })
            .drop_without_applying_deltas();
            width
        };
        let full = width_at(&mut app, 0.0);
        assert!(full >= 140.0, "open by default: {full}");

        app.handle_action(&ctx, Action::ToggleSidebar);
        let first = width_at(&mut app, 0.02);
        assert!(0.0 < first && first < full, "hiding, it slides out, not gone at once: {first} of {full}");
        let later = width_at(&mut app, 0.04);
        assert!(later < first, "still sliding out: {later} after {first}");
        assert_eq!(width_at(&mut app, 0.5), 0.0, "gone in under half a second");
        assert_eq!(width_at(&mut app, 0.6), 0.0, "and stays gone");

        app.handle_action(&ctx, Action::ToggleSidebar);
        let first = width_at(&mut app, 0.62);
        assert!(0.0 < first && first < full, "showing, it slides in, not whole at once: {first} of {full}");
        assert_eq!(width_at(&mut app, 1.1), full, "back at its width in under half a second");
        assert!(app.sidebar_open, "the animation leaves the setting alone");
    }

    #[test]
    fn go_to_run_with_enter_or_space_leaves_that_key_out_of_the_path_box() {
        for (key, text) in [(egui::Key::Enter, None), (egui::Key::Space, Some(" "))] {
            let (ctx, mut app, _) = app_in("app-go-to-keys");
            let mut events = vec![egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }];
            events.extend(text.map(|t| egui::Event::Text(t.into())));
            let mut left = Vec::new();
            ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
                app.handle_menu(ui.ctx(), AppMenuEvent::GoTo);
                left = ui.ctx().input(|i| i.events.clone());
            })
            .drop_without_applying_deltas();
            assert!(app.path_popup.is_open());
            assert!(left.is_empty(), "{key:?} ran Go To and reaches nothing else: {left:?}");
        }
    }

    #[test]
    fn f10_opens_the_app_menu_and_go_to_opens_the_path_box() {
        let (ctx, mut app, _) = app_in("app-app-menu");
        app.handle_action(&ctx, Action::AppMenu);
        assert!(ui::app_menu::is_open(&ctx));
        app.handle_action(&ctx, Action::AppMenu);
        assert!(!ui::app_menu::is_open(&ctx), "F10 again closes it");
        assert!(!app.path_popup.is_open());
        app.handle_menu(&ctx, AppMenuEvent::GoTo);
        assert!(app.path_popup.is_open());
    }

    #[test]
    fn ctrl_comma_and_the_menus_options_row_open_the_options_window() {
        let (ctx, mut app, _) = app_in("app-options-open");
        window_frame(&ctx, &mut app, vec![]);
        assert!(!app.options.is_open());
        window_frame(&ctx, &mut app, key_press(egui::Key::Comma, egui::Modifiers::COMMAND));
        assert!(app.options.is_open(), "Ctrl+,");
        window_frame(&ctx, &mut app, vec![]);
        let texts = window_frame(&ctx, &mut app, vec![]);
        assert!(texts.iter().any(|t| t == "System Light / Dark Scheme"), "the window is drawn: {texts:?}");
        let (ctx, mut app, _) = app_in("app-options-row");
        app.handle_menu(&ctx, AppMenuEvent::Options);
        assert!(app.options.is_open(), "the ☰ Options row");
        assert!(!app.path_popup.is_open());
    }

    #[test]
    fn options_run_with_enter_or_space_leaves_that_key_out_of_the_window() {
        for (key, text) in [(egui::Key::Enter, None), (egui::Key::Space, Some(" "))] {
            let (ctx, mut app, _) = app_in("app-options-keys");
            let mut events = vec![egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }];
            events.extend(text.map(|t| egui::Event::Text(t.into())));
            let mut left = Vec::new();
            ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
                app.handle_menu(ui.ctx(), AppMenuEvent::Options);
                left = ui.ctx().input(|i| i.events.clone());
            })
            .drop_without_applying_deltas();
            assert!(app.options.is_open());
            assert!(left.is_empty(), "{key:?} ran Options and reaches nothing else: {left:?}");
        }
    }

    #[test]
    fn ctrl_comma_closes_the_app_menu_it_was_pressed_over() {
        let (ctx, mut app, _) = app_in("app-options-over-menu");
        app.handle_action(&ctx, Action::AppMenu);
        assert!(ui::app_menu::is_open(&ctx));
        app.handle_action(&ctx, Action::Options);
        assert!(app.options.is_open());
        assert!(!ui::app_menu::is_open(&ctx), "the window is not drawn under an open menu");
    }

    #[test]
    fn while_the_options_window_is_open_the_list_reads_no_keys() {
        let (ctx, mut app, _) = app_in("app-options-keys-taken");
        window_frame(&ctx, &mut app, vec![]);
        assert!(!app.keys_taken());
        app.handle_action(&ctx, Action::Options);
        assert!(app.keys_taken());
        window_frame(&ctx, &mut app, vec![]);
        window_frame(&ctx, &mut app, vec![]);
        let hidden = app.tab.view.show_hidden;
        window_frame(&ctx, &mut app, key_press(egui::Key::H, egui::Modifiers::COMMAND));
        assert_eq!(app.tab.view.show_hidden, hidden, "Ctrl+H does nothing under the window");
        window_frame(&ctx, &mut app, vec![egui::Event::Text("a".into())]);
        assert_eq!(app.tab.view.filter(), "", "typing goes to the window's search, not the list's filter");
        window_frame(&ctx, &mut app, key_press(egui::Key::Escape, egui::Modifiers::NONE));
        assert!(!app.options.is_open());
        window_frame(&ctx, &mut app, key_press(egui::Key::H, egui::Modifiers::COMMAND));
        assert_ne!(app.tab.view.show_hidden, hidden, "closed, the list has its keys back");
    }

    #[test]
    fn a_scheme_chosen_in_the_options_window_applies_at_once_and_is_saved() {
        use ui::theme::Scheme;
        let (ctx, mut app, dir) = app_in("app-options-choose");
        let path = dir.join("config");
        app.config_path = Some(path.clone());
        app.saved = app.settings(true);
        app.handle_action(&ctx, Action::Options);
        window_frame(&ctx, &mut app, vec![]);
        window_frame(&ctx, &mut app, vec![]);
        let press = |ctx: &egui::Context, app: &mut LumenApp, key| window_frame(ctx, app, key_press(key, egui::Modifiers::NONE));
        // Past Language and the system switch.
        press(&ctx, &mut app, egui::Key::ArrowDown);
        press(&ctx, &mut app, egui::Key::ArrowDown);
        let list = press(&ctx, &mut app, egui::Key::Enter);
        assert!(list.iter().any(|t| t == "Dracula"), "the list of schemes: {list:?}");
        // Lumen is the fourth scheme, Dracula the seventh.
        for _ in 0..3 {
            press(&ctx, &mut app, egui::Key::ArrowDown);
        }
        press(&ctx, &mut app, egui::Key::Enter);
        assert_eq!(app.settings(false).schemes.scheme, Scheme::Dracula);
        for theme in [egui::Theme::Dark, egui::Theme::Light] {
            assert_eq!(ctx.style_of(theme).visuals, Scheme::Dracula.visuals(theme));
        }
        assert_eq!(Config::load(&path).unwrap().schemes.scheme, Scheme::Dracula, "saved at the end of the frame");
        assert!(app.options.is_open());
    }

    #[test]
    fn side_panel_items_open_and_bookmarks_can_be_removed() {
        let (ctx, mut app, dir) = app_in("app-sidebar");
        app.handle_sidebar(&ctx, SidebarEvent::Open(dir.join("sub")));
        assert_eq!(app.tab.lister.last_requested(), Some(dir.join("sub")));
        app.bookmarks.toggle(&dir.join("sub"));
        app.run_command(&ctx, Command::ToggleBookmarkOf(dir.join("sub")));
        assert!(app.bookmarks.paths().is_empty());
        assert_eq!(app.notice.as_deref(), Some("Removed “sub” from bookmarks"));
    }

    #[test]
    fn the_side_panel_menu_commands_act_on_their_path_and_leave_the_list_selection_alone() {
        let (ctx, mut app, dir) = app_in("app-place-commands");
        let sub = dir.join("sub");
        pick(&mut app, &["a.txt"]);
        app.run_command(&ctx, Command::ToggleBookmarkOf(sub.clone()));
        assert!(app.bookmarks.contains(&sub) && !app.bookmarks.contains(&dir.join("a.txt")));
        assert_eq!(app.notice.as_deref(), Some("Added “sub” to bookmarks"));
        app.run_command(&ctx, Command::ToggleBookmarkOf(sub.clone()));
        assert!(app.bookmarks.paths().is_empty());
        app.notice = None;
        app.run_command(&ctx, Command::CopyPlacePath(sub.clone()));
        let copied = ctx.output(|o| {
            o.commands.iter().find_map(|c| match c {
                egui::OutputCommand::CopyText(text) => Some(text.clone()),
                _ => None,
            })
        });
        assert_eq!(copied, Some(sub.display().to_string()));
        assert_eq!(app.notice.as_deref(), Some("Path copied"));
        assert!(app.clipboard.is_none(), "no entry is put up for Paste");
        app.run_command(&ctx, Command::OpenPlace(sub.clone()));
        assert_eq!(app.tab.lister.last_requested(), Some(sub.clone()));
        assert_eq!(selection_names(&app.tab.view), ["a.txt"], "the list kept its selection");
        app.run_command(&ctx, Command::OpenPlaceInNewTab(sub.clone()));
        assert_eq!((app.tabs.len(), app.active), (2, 1));
        assert_eq!(app.tab.lister.last_requested(), Some(sub));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_right_click_on_a_side_panel_item_opens_the_menu_for_that_path_not_the_selection() {
        let (ctx, mut app, dir) = app_in("app-place-menu");
        let sub = dir.join("sub");
        pick(&mut app, &["a.txt"]);
        app.context_on_entry = true;
        app.handle_sidebar(&ctx, SidebarEvent::Menu(sub.clone()));
        wait_for_menu(&mut app);
        assert!(menu_item(&app, &Command::OpenPlace(sub.clone())).is_some(), "{:?}", menu_labels(&app));
        assert!(menu_item(&app, &Command::OpenPlaceInNewTab(sub.clone())).is_some());
        assert!(menu_item(&app, &Command::CopyPlacePath(sub.clone())).is_some());
        let bookmark = menu_item(&app, &Command::ToggleBookmarkOf(sub.clone())).expect("the bookmark item");
        assert_eq!(bookmark.label, "Add to Bookmarks");
        for list in [Command::Open, Command::Cut, Command::Copy, Command::Trash, Command::Rename, Command::DeleteForever] {
            assert!(menu_item(&app, &list).is_none(), "{list:?} would act on the list selection");
        }
        assert!(!app.context_on_entry);
        assert_eq!(selection_names(&app.tab.view), ["a.txt"], "the selection is untouched");
        app.bookmarks.toggle(&sub);
        app.context_menu = None;
        #[cfg(windows)]
        {
            app.shell_menu = None;
        }
        app.handle_sidebar(&ctx, SidebarEvent::Menu(sub.clone()));
        wait_for_menu(&mut app);
        assert_eq!(menu_item(&app, &Command::ToggleBookmarkOf(sub)).expect("the bookmark item").label, "Remove from Bookmarks");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn a_right_click_on_a_drive_asks_the_shell_for_its_own_menu() {
        let (ctx, mut app, _dir) = app_in("app-place-drive");
        let drive = PathBuf::from(r"C:\");
        app.handle_sidebar(&ctx, SidebarEvent::Menu(drive.clone()));
        assert!(app.context_menu.is_none() && app.menu_pending.is_some(), "waits for the shell like the list's menus");
        wait_for_menu(&mut app);
        assert!(menu_item(&app, &Command::OpenPlace(drive)).is_some(), "{:?}", menu_labels(&app));
        let items = app.context_menu.as_ref().expect("menu open").items();
        assert!(items.iter().any(|item| matches!(item.kind, crate::menu::Kind::Run(Command::Shell(_)))), "the shell's items: {:?}", menu_labels(&app));
    }

    fn drive_row(path: PathBuf, name: &str) -> DriveRow {
        DriveRow { path, name: name.into(), kind: "Local Disk", fs: "NTFS".into(), free: "1.0 GB".into(), size: "2.0 GB".into(), used: Some(0.5), percent: "50%".into(), usage: None }
    }

    /// An app on This PC, listing two drives (folders `sub` and `drive2` of the fixture).
    fn app_on_this_pc(name: &str) -> (egui::Context, LumenApp, PathBuf) {
        let (ctx, mut app, dir) = app_in(name);
        std::fs::create_dir(dir.join("drive2")).unwrap();
        app.drives = vec![drive_row(dir.join("sub"), "Windows (C:)"), drive_row(dir.join("drive2"), "Unidad de USB (D:)")];
        app.handle_sidebar(&ctx, SidebarEvent::Open(places::this_pc()));
        land(&mut app);
        (ctx, app, dir)
    }

    #[test]
    fn this_pc_opens_in_the_tab_is_titled_so_and_back_and_forward_come_to_it() {
        let (ctx, mut app, dir) = app_in("app-this-pc-history");
        let pc = places::this_pc();
        assert!(!app.on_this_pc());
        app.handle_sidebar(&ctx, SidebarEvent::Open(pc.clone()));
        assert_eq!(app.tab.lister.last_requested(), Some(pc.clone()), "in the current tab");
        land(&mut app);
        assert_eq!((app.tabs.len(), app.tab.view.current.clone()), (1, pc.clone()));
        assert!(app.on_this_pc());
        assert_eq!(app.tab_labels(), ["This PC"]);
        assert_eq!(app.tab.history.back_target(), Some(&dir));
        assert!(app.tab.view.error.is_none() && app.tab.view.entries.is_empty());
        assert!(!app.recents.paths().contains(&pc) && app.visits.list().iter().all(|v| v.path != pc), "not a folder to come back to");
        app.handle_toolbar(&ctx, ToolbarEvent::Go(dir.join("sub")));
        land(&mut app);
        assert_eq!(app.tab.view.current, dir.join("sub"));
        assert!(!app.on_this_pc());
        app.handle_action(&ctx, Action::Back);
        assert_eq!(app.tab.lister.last_requested(), Some(pc.clone()));
        land(&mut app);
        assert!(app.on_this_pc(), "back shows This PC again");
        app.handle_action(&ctx, Action::Forward);
        land(&mut app);
        assert_eq!(app.tab.view.current, dir.join("sub"));
        app.handle_action(&ctx, Action::Back);
        land(&mut app);
        app.handle_action(&ctx, Action::Back);
        assert_eq!(app.tab.lister.last_requested(), Some(dir), "and back again, to where it was opened from");
    }

    #[test]
    fn this_pc_is_the_first_place_on_windows_only() {
        let (_, app, _) = app_in("app-this-pc-place");
        assert_eq!(app.places.first().is_some_and(|p| places::is_this_pc(&p.path)), cfg!(windows));
    }

    #[test]
    fn the_drive_rows_come_from_the_disks_the_side_panel_lists() {
        let (_, mut app, dir) = app_in("app-this-pc-rows");
        let usage = Usage { total: 2 * 1024 * 1024 * 1024, free: 1024 * 1024 * 1024 };
        app.disks = (Some(Instant::now()), vec![(Mount { label: "Windows (C:)".into(), path: dir.clone() }, Some(usage))]);
        app.rebuild_drives();
        let rows: Vec<(&str, &Path, &str, &str)> = app.drives.iter().map(|r| (r.name.as_str(), r.path.as_path(), r.free.as_str(), r.percent.as_str())).collect();
        assert_eq!(rows, [("Windows (C:)", dir.as_path(), "1.0 GB", "50%")]);
    }

    fn disk(label: &str, path: &str, kind: DriveKind, fs: &str, usage: Option<Usage>) -> Disk {
        Disk { mount: Mount { label: label.into(), path: PathBuf::from(path) }, usage, info: DriveInfo { kind, fs: fs.into() } }
    }

    const GB: u64 = 1024 * 1024 * 1024;

    /// The frames' calls to `refresh_disks_with` (never reading again) until the read in flight lands.
    fn land_disks(ctx: &egui::Context, app: &mut LumenApp) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            app.refresh_disks_with(ctx, || panic!("no new read was due"));
            if !app.disk_reader.is_running() {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("the disks were not read in time");
    }

    #[test]
    fn a_slow_disk_read_never_blocks_the_frame_and_the_old_rows_stay_until_the_new_ones_land() {
        let (ctx, mut app, _) = app_in("app-disks-slow");
        app.apply_disks(vec![disk("Windows (C:)", "C:\\", DriveKind::Local, "NTFS", Some(Usage { total: 2 * GB, free: GB }))]);
        app.disks.0 = None;
        let (release, blocked) = std::sync::mpsc::channel::<()>();
        let asked = Instant::now();
        app.refresh_disks_with(&ctx, move || {
            let _ = blocked.recv_timeout(Duration::from_secs(3));
            vec![
                disk("Windows (C:)", "C:\\", DriveKind::Local, "NTFS", Some(Usage { total: 2 * GB, free: GB })),
                disk("Ubuntu (\\\\wsl$) (Z:)", "Z:\\", DriveKind::Network, "9P", Some(Usage { total: 1000 * GB, free: 990 * GB })),
            ]
        });
        assert!(asked.elapsed() < Duration::from_secs(1), "the frame did not wait for the read");
        assert!(app.disk_reader.is_running());
        assert_eq!(drive_names(&app), ["Windows (C:)"], "the rows of the last read are still shown");
        assert_eq!(app.disks.1.len(), 1, "and the side panel's");
        app.refresh_disks_with(&ctx, || panic!("one read at a time"));
        assert_eq!(drive_names(&app), ["Windows (C:)"]);

        release.send(()).unwrap();
        land_disks(&ctx, &mut app);
        assert_eq!(drive_names(&app), ["Windows (C:)", "Ubuntu (\\\\wsl$) (Z:)"], "the late rows replace them");
        assert_eq!(app.disks.1.len(), 2, "in the side panel too");
        assert!(app.disks.0.is_some());
    }

    #[test]
    fn only_one_disk_read_is_in_flight_however_often_the_clock_asks() {
        let (ctx, mut app, _) = app_in("app-disks-one");
        let runs = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (release, blocked) = std::sync::mpsc::channel::<()>();
        let count = runs.clone();
        app.refresh_disks_with(&ctx, move || {
            count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let _ = blocked.recv_timeout(Duration::from_secs(3));
            vec![disk("Windows (C:)", "C:\\", DriveKind::Local, "NTFS", None)]
        });
        for _ in 0..3 {
            app.disks.0 = None;
            let count = runs.clone();
            app.refresh_disks_with(&ctx, move || {
                count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Vec::new()
            });
        }
        release.send(()).unwrap();
        land_disks(&ctx, &mut app);
        assert_eq!(runs.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(drive_names(&app), ["Windows (C:)"], "the one read is what lands");
    }

    #[test]
    fn network_drives_show_in_this_pc_with_their_type_file_system_and_space_or_without_numbers() {
        let (_, mut app, _) = app_in("app-disks-network");
        app.apply_disks(vec![
            disk("Windows (C:)", "C:\\", DriveKind::Local, "NTFS", Some(Usage { total: 2 * GB, free: GB })),
            disk("Ubuntu (\\\\wsl$) (Z:)", "Z:\\", DriveKind::Network, "9P", Some(Usage { total: 1000 * GB, free: 500 * GB })),
            disk("Network Drive (Y:)", "Y:\\", DriveKind::Network, "", None),
        ]);
        let rows: Vec<(&str, &str, &str, &str, Option<f32>)> =
            app.drives.iter().map(|r| (r.name.as_str(), r.kind, r.fs.as_str(), r.free.as_str(), r.used)).collect();
        assert_eq!(
            rows,
            [
                ("Windows (C:)", "Local Disk", "NTFS", "1.0 GB", Some(0.5)),
                ("Ubuntu (\\\\wsl$) (Z:)", "Network Drive", "9P", "500.0 GB", Some(0.5)),
                ("Network Drive (Y:)", "Network Drive", "", "", None),
            ]
        );
        assert_eq!((app.drives[2].size.as_str(), app.drives[2].percent.as_str()), ("", ""), "no numbers, no bar");
        let storage: Vec<&str> = app.disks.1.iter().map(|(mount, _)| mount.label.as_str()).collect();
        assert_eq!(storage, ["Windows (C:)", "Ubuntu (\\\\wsl$) (Z:)", "Network Drive (Y:)"], "and in the side panel's Storage");
    }

    #[test]
    fn the_recycle_bin_does_not_read_a_network_drive() {
        let (_, mut app, _) = app_in("app-disks-bin-roots");
        app.apply_disks(vec![
            disk("Windows (C:)", "C:\\", DriveKind::Local, "NTFS", None),
            disk("Ubuntu (\\\\wsl$) (Z:)", "Z:\\", DriveKind::Network, "9P", None),
            disk("USB Drive (F:)", "F:\\", DriveKind::Removable, "FAT32", None),
        ]);
        assert_eq!(app.recycle_roots(), [PathBuf::from("C:\\"), PathBuf::from("F:\\")]);
    }

    #[test]
    fn the_arrows_pick_a_drive_and_enter_opens_it() {
        let (ctx, mut app, dir) = app_on_this_pc("app-this-pc-keys");
        assert_eq!(app.tab.drive, None);
        app.handle_action(&ctx, Action::Move(1));
        assert_eq!(app.tab.drive, Some(dir.join("sub")), "the first one");
        app.handle_action(&ctx, Action::Move(1));
        assert_eq!(app.tab.drive, Some(dir.join("drive2")));
        app.handle_action(&ctx, Action::Move(1));
        assert_eq!(app.tab.drive, Some(dir.join("drive2")), "stops at the last");
        app.handle_action(&ctx, Action::Move(-1));
        assert_eq!(app.tab.drive, Some(dir.join("sub")));
        app.handle_action(&ctx, Action::Last);
        assert_eq!(app.tab.drive, Some(dir.join("drive2")));
        app.handle_action(&ctx, Action::First);
        assert_eq!(app.tab.drive, Some(dir.join("sub")));
        app.handle_action(&ctx, Action::Activate);
        assert_eq!(app.tab.lister.last_requested(), Some(dir.join("sub")), "Enter opens the drive");
        land(&mut app);
        assert!(!app.on_this_pc());
    }

    #[test]
    fn enter_with_no_drive_picked_opens_nothing() {
        let (ctx, mut app, _) = app_on_this_pc("app-this-pc-enter");
        let asked = app.tab.lister.latest_id();
        app.handle_action(&ctx, Action::Activate);
        assert_eq!(app.tab.lister.latest_id(), asked);
    }

    #[test]
    fn the_views_events_select_open_and_ask_for_the_drives_menu() {
        let (ctx, mut app, dir) = app_on_this_pc("app-this-pc-events");
        app.handle_drives(&ctx, DrivesEvent::Select(1));
        assert_eq!(app.tab.drive, Some(dir.join("drive2")));
        app.handle_drives(&ctx, DrivesEvent::Menu(0));
        assert_eq!(app.tab.drive, Some(dir.join("sub")), "a right click picks the row too");
        wait_for_menu(&mut app);
        assert!(menu_item(&app, &Command::OpenPlace(dir.join("sub"))).is_some(), "the side panel's menu for the drive: {:?}", menu_labels(&app));
        assert!(menu_item(&app, &Command::Cut).is_none() && menu_item(&app, &Command::Paste).is_none());
        app.context_menu = None;
        #[cfg(windows)]
        {
            app.shell_menu = None;
        }
        app.handle_drives(&ctx, DrivesEvent::Open(1));
        assert_eq!(app.tab.lister.last_requested(), Some(dir.join("drive2")));
    }

    #[test]
    fn a_menu_key_on_a_picked_drive_opens_its_menu() {
        let (ctx, mut app, dir) = app_on_this_pc("app-this-pc-menu-key");
        app.handle_action(&ctx, Action::Menu);
        assert!(app.context_menu.is_none() && !app.menu_asked(), "no drive picked: no menu");
        app.handle_action(&ctx, Action::Move(1));
        app.handle_action(&ctx, Action::Menu);
        wait_for_menu(&mut app);
        assert!(menu_item(&app, &Command::OpenPlace(dir.join("sub"))).is_some(), "{:?}", menu_labels(&app));
    }

    /// Whether a menu is open or on its way.
    impl LumenApp {
        fn menu_asked(&self) -> bool {
            #[cfg(windows)]
            return self.menu_pending.is_some();
            #[cfg(not(windows))]
            false
        }
    }

    #[test]
    fn no_folder_action_runs_on_this_pc_because_it_is_no_folder() {
        let (ctx, mut app, dir) = app_in("app-this-pc-guards");
        pick(&mut app, &["a.txt"]);
        app.handle_action(&ctx, Action::Copy);
        assert!(app.clipboard.is_some());
        app.handle_sidebar(&ctx, SidebarEvent::Open(places::this_pc()));
        land(&mut app);
        let pc = places::this_pc();
        let before = names_in(&dir);
        let output_before = ctx.output(|o| o.commands.len());
        let asked = app.tab.lister.latest_id();
        app.notice = None;

        app.handle_action(&ctx, Action::Paste);
        app.run_command(&ctx, Command::Paste);
        app.run_command(&ctx, Command::PasteInto);
        app.paste_into(&ctx, pc.clone());
        app.handle_action(&ctx, Action::NewFolder);
        app.run_command(&ctx, Command::NewFile(None));
        app.drop_into(&ctx, vec![dir.join("a.txt")], pc.clone(), Mode::Copy);
        app.drop_into(&ctx, vec![dir.join("a.txt")], pc.clone(), Mode::Move);
        assert!(app.batch.is_none() && app.job.is_none() && app.dialog.is_none(), "nothing started");
        assert!(app.tab.rename_after_load.is_none() && app.rename.is_none());
        assert!(app.tab.view.error.is_none() && app.notice.is_none(), "not even tried: {:?} {:?}", app.tab.view.error, app.notice);
        assert_eq!(names_in(&dir), before, "nothing created or moved");
        assert!(!Path::new("This PC").exists(), "and nothing next to the program");

        app.handle_action(&ctx, Action::Menu);
        assert!(app.context_menu.is_none() && !app.menu_asked(), "no menu for the empty space");
        app.run_command(&ctx, Command::OpenTerminal);
        app.handle_action(&ctx, Action::CopyPath);
        assert_eq!(ctx.output(|o| o.commands.len()), output_before, "no path copied");
        app.handle_action(&ctx, Action::ToggleBookmark);
        app.handle_toolbar(&ctx, ToolbarEvent::ToggleBookmark);
        assert!(app.bookmarks.paths().is_empty(), "This PC is not bookmarked");
        app.handle_sidebar(&ctx, SidebarEvent::Menu(pc.clone()));
        assert!(app.context_menu.is_none() && !app.menu_asked(), "nor given a place menu");

        app.handle_action(&ctx, Action::Up);
        app.handle_toolbar(&ctx, ToolbarEvent::Up);
        app.handle_action(&ctx, Action::GoParent);
        assert_eq!(app.tab.lister.latest_id(), asked, "there is nothing above it");
        assert_eq!(app.tab.view.current, pc);
    }

    #[test]
    fn refresh_on_this_pc_reads_the_drives_again_instead_of_a_folder() {
        let (ctx, mut app, _) = app_on_this_pc("app-this-pc-refresh");
        app.disks.0 = Some(Instant::now());
        let asked = app.tab.lister.latest_id();
        app.run_command(&ctx, Command::Refresh);
        assert_eq!(app.disks.0, None, "read again on the next frame");
        assert_eq!(app.tab.lister.latest_id(), asked, "no folder listed");
    }

    /// `app_on_this_pc` with the fonts loaded, which fitting a column measures with.
    fn app_on_this_pc_with_fonts(name: &str) -> (egui::Context, LumenApp, PathBuf) {
        let (ctx, app, dir) = app_on_this_pc(name);
        ctx.run_ui(egui::RawInput::default(), |_| {}).drop_without_applying_deltas();
        (ctx, app, dir)
    }

    fn drive_names(app: &LumenApp) -> Vec<&str> {
        app.drives.iter().map(|drive| drive.name.as_str()).collect()
    }

    #[test]
    fn a_header_click_in_this_pc_sorts_the_drives_and_the_same_one_again_reverses_them() {
        let (ctx, mut app, _) = app_on_this_pc("app-this-pc-sort");
        assert_eq!(app.drive_sort, None);
        assert_eq!(drive_names(&app), ["Windows (C:)", "Unidad de USB (D:)"], "letter order to begin with");
        app.handle_drives(&ctx, DrivesEvent::Sort(DriveColumn::Name));
        assert_eq!(drive_names(&app), ["Unidad de USB (D:)", "Windows (C:)"]);
        assert_eq!(app.drive_sort, Some(DriveSort { column: DriveColumn::Name, descending: false }));
        app.handle_drives(&ctx, DrivesEvent::Sort(DriveColumn::Name));
        assert_eq!(drive_names(&app), ["Windows (C:)", "Unidad de USB (D:)"], "reversed");
        assert_eq!(app.drive_sort.map(|s| s.descending), Some(true));
        assert!(app.tab.drive.is_none(), "sorting picks nothing");
        app.handle_drives(&ctx, DrivesEvent::Sort(DriveColumn::Type));
        assert_eq!(app.drive_sort, Some(DriveSort { column: DriveColumn::Type, descending: false }), "another column starts ascending");
        assert_eq!(app.tab.view.sort, Sort::default(), "the folders' sort is another thing");
        assert_eq!(app.tab.view.current, places::this_pc());
    }

    #[test]
    fn sorting_keeps_the_picked_drive_and_the_arrows_walk_the_new_order() {
        let (ctx, mut app, dir) = app_on_this_pc("app-this-pc-sort-keys");
        app.handle_action(&ctx, Action::Move(1));
        assert_eq!(app.tab.drive, Some(dir.join("sub")), "the first, Windows");
        app.handle_drives(&ctx, DrivesEvent::Sort(DriveColumn::Name));
        assert_eq!(app.tab.drive, Some(dir.join("sub")), "still Windows, now second");
        app.handle_action(&ctx, Action::Move(-1));
        assert_eq!(app.tab.drive, Some(dir.join("drive2")), "the arrow goes up the sorted list to the USB");
        app.handle_action(&ctx, Action::First);
        assert_eq!(app.tab.drive, Some(dir.join("drive2")));
    }

    #[test]
    fn the_drives_stay_sorted_when_they_are_read_again() {
        let (_, mut app, dir) = app_in("app-this-pc-sort-reread");
        let usage = Usage { total: 2 * 1024 * 1024 * 1024, free: 1024 * 1024 * 1024 };
        let mount = |label: &str, name: &str| (Mount { label: label.into(), path: dir.join(name) }, Some(usage));
        app.disks = (Some(Instant::now()), vec![mount("Windows (C:)", "c"), mount("Datos (E:)", "e")]);
        app.drive_sort = Some(DriveSort { column: DriveColumn::Name, descending: false });
        app.rebuild_drives();
        assert_eq!(drive_names(&app), ["Datos (E:)", "Windows (C:)"]);
        app.drive_sort = None;
        app.rebuild_drives();
        assert_eq!(drive_names(&app), ["Windows (C:)", "Datos (E:)"], "unsorted: as the disks come");
    }

    #[test]
    fn a_dragged_border_in_this_pc_resizes_the_drive_columns_only() {
        let (ctx, mut app, _) = app_on_this_pc("app-this-pc-resize");
        let widths = [300.0, 90.0, 100.0, 110.0, 110.0, 150.0];
        app.handle_drives(&ctx, DrivesEvent::Resized(widths));
        assert_eq!(app.drive_columns, widths);
        assert_eq!(app.columns, ui::file_list::DEFAULT_WIDTHS, "not the list's");
    }

    #[test]
    fn a_double_clicked_border_in_this_pc_fits_that_drive_column_only() {
        let (ctx, mut app, _) = app_on_this_pc_with_fonts("app-this-pc-border-fit");
        app.drive_columns = [100.0; 6];
        app.handle_drives(&ctx, DrivesEvent::Fit(0));
        assert_eq!(app.drive_columns[0], drives_view::fit_width(&ctx, &app.drives, 0));
        assert_eq!(app.drive_columns[1..], [100.0; 5], "only that column");
        assert_eq!(app.columns, ui::file_list::DEFAULT_WIDTHS, "the list's widths are not touched");
    }

    #[test]
    fn size_column_to_fit_in_this_pc_fits_that_drive_column_and_leaves_the_lists() {
        let (ctx, mut app, _) = app_on_this_pc_with_fonts("app-this-pc-fit-one");
        app.drive_columns = [100.0; 6];
        app.run_command(&ctx, Command::FitColumn(0));
        assert_eq!(app.drive_columns[0], drives_view::fit_width(&ctx, &app.drives, 0));
        assert_eq!(app.drive_columns[1..], [100.0; 5], "only that column");
        assert_eq!(app.columns, ui::file_list::DEFAULT_WIDTHS, "the list's widths are not touched");
    }

    #[test]
    fn ctrl_shift_f_in_this_pc_fits_every_drive_column_inside_the_visible_width() {
        let (ctx, mut app, _) = app_on_this_pc_with_fonts("app-this-pc-fit-all");
        ui::file_list::remember_width(&ctx, 1000.0);
        let room = ui::file_list::visible_width(&ctx, &ui::file_list::ALL_SHOWN).unwrap();
        app.drive_columns = [100.0; 6];
        app.handle_action(&ctx, Action::FitColumns);
        let fit = |column| drives_view::fit_width(&ctx, &app.drives, column);
        let total: f32 = app.drive_columns.iter().sum();
        assert!((total - room).abs() < 0.5, "the room is shared, no more: {total} in {room}");
        assert!((0..6).all(|c| app.drive_columns[c] >= fit(c)), "none is cut: {:?}", app.drive_columns);
        assert!(app.drive_columns[0] < room / 2.0, "and Name does not take it all: {:?}", app.drive_columns);
        assert_eq!(app.columns, ui::file_list::DEFAULT_WIDTHS, "the list's widths are not touched");
        // Too many columns for the room: the rule of the list squeezes them to fit.
        app.drives[0].name = "x".repeat(300);
        ui::file_list::remember_width(&ctx, 600.0);
        app.run_command(&ctx, Command::FitAllColumns);
        let room = ui::file_list::visible_width(&ctx, &ui::file_list::ALL_SHOWN).unwrap();
        let total: f32 = app.drive_columns.iter().sum();
        assert!((total - room).abs() < 0.5, "inside the width: {total} in {room}");
    }

    #[test]
    fn this_pc_fits_its_columns_when_first_shown_and_again_when_the_window_resizes() {
        let (ctx, mut app, _) = app_on_this_pc_with_fonts("app-this-pc-auto-fit");
        app.fit_this_pc(&ctx, 1080.0);
        let room = ui::file_list::room(&ctx, 1080.0, &ui::file_list::ALL_SHOWN);
        assert!((app.drive_columns.iter().sum::<f32>() - room).abs() < 0.5, "{:?} in {room}", app.drive_columns);
        assert!(app.drive_columns[0] < room / 2.0, "Name does not take the room: {:?}", app.drive_columns);
        assert_ne!(app.drive_columns, drives_view::DEFAULT_WIDTHS);
        app.fit_this_pc(&ctx, 900.0);
        let room = ui::file_list::room(&ctx, 900.0, &ui::file_list::ALL_SHOWN);
        assert!((app.drive_columns.iter().sum::<f32>() - room).abs() < 0.5, "resized: {:?} in {room}", app.drive_columns);
        assert_eq!(app.columns, ui::file_list::DEFAULT_WIDTHS, "the list's widths are not touched");
        assert_eq!(app.recycle_columns, recycle_view::DEFAULT_WIDTHS, "nor the Recycle Bin's");
    }

    #[test]
    fn this_pc_keeps_widths_set_by_hand_until_fit_all_columns_gives_it_back_its_own() {
        let (ctx, mut app, _) = app_on_this_pc_with_fonts("app-this-pc-auto-fit-by-hand");
        app.fit_this_pc(&ctx, 1080.0);
        let widths = [300.0, 90.0, 100.0, 110.0, 110.0, 150.0];
        app.handle_drives(&ctx, DrivesEvent::Resized(widths));
        app.fit_this_pc(&ctx, 700.0);
        assert_eq!(app.drive_columns, widths, "a dragged border is not overwritten when the window resizes");
        app.run_command(&ctx, Command::FitAllColumns);
        app.fit_this_pc(&ctx, 700.0);
        let room = ui::file_list::room(&ctx, 700.0, &ui::file_list::ALL_SHOWN);
        assert!((app.drive_columns.iter().sum::<f32>() - room).abs() < 0.5, "Fit All Columns: {:?}", app.drive_columns);
        // Fitting a single column is by hand too.
        app.run_command(&ctx, Command::FitColumn(1));
        let kept = app.drive_columns;
        app.fit_this_pc(&ctx, 500.0);
        assert_eq!(app.drive_columns, kept);
    }

    // ---- The Recycle Bin view ----

    /// The folder every bin of the fixture holds its SID's entries in: the real
    /// SID where there is one (Windows), else any (all are scanned).
    fn bin_sid() -> String {
        recycle_bin::current_sid().unwrap_or_else(|| "S-1-5-21-1-2-3-1001".into())
    }

    /// Fake drive `root` has `original` in its Recycle Bin, deleted at `unix`.
    fn recycled_on(root: &Path, id: &str, original: &Path, folder: bool, unix: u64) {
        let bin = root.join("$Recycle.Bin").join(bin_sid());
        recycle_bin::tests::recycle_at(&bin, id, &original.display().to_string(), 7, folder, unix);
    }

    /// Reads the bins the way the frames do, until the read is done.
    fn load_recycle(ctx: &egui::Context, app: &mut LumenApp) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            app.poll_recycle(ctx);
            if app.recycle_shown && !app.recycle_stale && !app.recycle_reader.is_running() {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("the bins were not read in time");
    }

    /// An app on the Recycle Bin, over two fake drives (`C` and `D` of the fixture)
    /// holding `Work` (a folder, newest), `pic.png` and `Docs/notes.txt` (oldest).
    fn app_on_recycle_bin(name: &str) -> (egui::Context, LumenApp, PathBuf) {
        let (ctx, mut app, dir) = app_in(name);
        let (c, d) = (dir.join("C"), dir.join("D"));
        recycled_on(&c, "AAA111", &dir.join("Docs").join("notes.txt"), false, 1_600_000_000);
        recycled_on(&c, "BBB222", &dir.join("Work"), true, 1_700_000_000);
        recycled_on(&d, "CCC333", &dir.join("pic.png"), false, 1_650_000_000);
        let mount = |label: &str, path: &Path| (Mount { label: label.into(), path: path.to_path_buf() }, None);
        app.disks = (Some(Instant::now()), vec![mount("Windows (C:)", &c), mount("Data (D:)", &d)]);
        app.handle_sidebar(&ctx, SidebarEvent::Open(places::recycle_bin()));
        land(&mut app);
        load_recycle(&ctx, &mut app);
        (ctx, app, dir)
    }

    #[test]
    fn the_recycle_bin_waits_for_the_first_disk_read_instead_of_reading_no_drives() {
        let (ctx, mut app, dir) = app_in("app-bin-waits-for-disks");
        let c = dir.join("C");
        recycled_on(&c, "GGG777", &dir.join("late.txt"), false, 1_800_000_000);
        let (release, blocked) = std::sync::mpsc::channel::<()>();
        let root = c.to_string_lossy().into_owned();
        app.disk_reader.start(
            || {},
            move || {
                let _ = blocked.recv_timeout(Duration::from_secs(10));
                vec![disk("Windows (C:)", &root, DriveKind::Local, "NTFS", None)]
            },
        );
        app.handle_sidebar(&ctx, SidebarEvent::Open(places::recycle_bin()));
        land(&mut app);
        app.poll_recycle(&ctx);
        assert!(app.recycle_stale && !app.recycle_reader.is_running(), "no drive is known yet");
        release.send(()).unwrap();
        load_recycle(&ctx, &mut app);
        assert_eq!(recycled_names(&app), ["late.txt"]);
    }

    fn recycled_names(app: &LumenApp) -> Vec<&str> {
        app.recycled.iter().map(|item| item.name.as_str()).collect()
    }

    #[test]
    fn the_recycle_bin_opens_in_the_tab_is_titled_so_and_back_and_forward_come_to_it() {
        let (ctx, mut app, dir) = app_in("app-bin-history");
        let bin = places::recycle_bin();
        assert!(!app.on_recycle_bin());
        app.handle_sidebar(&ctx, SidebarEvent::Open(bin.clone()));
        assert_eq!(app.tab.lister.last_requested(), Some(bin.clone()), "in the current tab");
        land(&mut app);
        assert_eq!((app.tabs.len(), app.tab.view.current.clone()), (1, bin.clone()));
        assert!(app.on_recycle_bin() && !app.on_this_pc());
        assert_eq!(app.tab_labels(), ["Recycle Bin"]);
        assert_eq!(app.tab.history.back_target(), Some(&dir));
        assert!(app.tab.view.error.is_none() && app.tab.view.entries.is_empty());
        assert!(!app.recents.paths().contains(&bin) && app.visits.list().iter().all(|v| v.path != bin), "not a folder to come back to");
        app.handle_toolbar(&ctx, ToolbarEvent::Go(dir.join("sub")));
        land(&mut app);
        assert!(!app.on_recycle_bin());
        app.handle_action(&ctx, Action::Back);
        assert_eq!(app.tab.lister.last_requested(), Some(bin.clone()));
        land(&mut app);
        assert!(app.on_recycle_bin(), "back shows the Recycle Bin again");
        app.handle_action(&ctx, Action::Forward);
        land(&mut app);
        assert_eq!(app.tab.view.current, dir.join("sub"));
    }

    #[test]
    fn the_recycle_bin_is_the_last_place_on_windows_only() {
        let (_, app, _) = app_in("app-bin-place");
        assert_eq!(app.places.last().is_some_and(|p| places::is_recycle_bin(&p.path)), cfg!(windows));
        assert!(app.places.iter().filter(|p| places::is_recycle_bin(&p.path)).count() <= 1);
    }

    #[test]
    fn no_folder_action_runs_in_the_recycle_bin_because_it_is_no_folder() {
        let (ctx, mut app, dir) = app_in("app-bin-guards");
        pick(&mut app, &["a.txt"]);
        app.handle_action(&ctx, Action::Copy);
        assert!(app.clipboard.is_some());
        app.handle_sidebar(&ctx, SidebarEvent::Open(places::recycle_bin()));
        land(&mut app);
        let bin = places::recycle_bin();
        let before = names_in(&dir);
        let output_before = ctx.output(|o| o.commands.len());
        let asked = app.tab.lister.latest_id();
        app.notice = None;

        app.handle_action(&ctx, Action::Paste);
        app.run_command(&ctx, Command::Paste);
        app.run_command(&ctx, Command::PasteInto);
        app.paste_into(&ctx, bin.clone());
        app.handle_action(&ctx, Action::NewFolder);
        app.run_command(&ctx, Command::NewFile(None));
        assert!(app.batch.is_none() && app.job.is_none() && app.dialog.is_none(), "nothing started");
        assert!(app.tab.rename_after_load.is_none() && app.rename.is_none());
        assert!(app.tab.view.error.is_none() && app.notice.is_none(), "not even tried: {:?} {:?}", app.tab.view.error, app.notice);
        assert_eq!(names_in(&dir), before, "nothing created");
        assert!(!Path::new("Recycle Bin").exists(), "and nothing next to the program");

        // A drop is refused with the trash's own message.
        for mode in [Mode::Copy, Mode::Move] {
            app.tab.view.error = None;
            app.drop_into(&ctx, vec![dir.join("a.txt")], bin.clone(), mode);
            assert_eq!(app.tab.view.error.as_deref(), Some("Nothing can be dropped into the trash"));
        }
        assert!(app.batch.is_none() && app.job.is_none() && app.dialog.is_none());
        assert_eq!(names_in(&dir), before, "nothing moved");
        app.tab.view.error = None;

        app.handle_action(&ctx, Action::Menu);
        assert!(app.context_menu.is_none() && !app.menu_asked(), "no menu for the empty space");
        app.run_command(&ctx, Command::OpenTerminal);
        app.handle_action(&ctx, Action::CopyPath);
        assert_eq!(ctx.output(|o| o.commands.len()), output_before, "no path copied");
        app.handle_action(&ctx, Action::ToggleBookmark);
        app.handle_toolbar(&ctx, ToolbarEvent::ToggleBookmark);
        assert!(app.bookmarks.paths().is_empty(), "the Recycle Bin is not bookmarked");
        app.handle_sidebar(&ctx, SidebarEvent::Menu(bin.clone()));
        assert!(app.context_menu.is_none() && !app.menu_asked(), "nor given a place menu");

        app.handle_action(&ctx, Action::Up);
        app.handle_toolbar(&ctx, ToolbarEvent::Up);
        app.handle_action(&ctx, Action::GoParent);
        assert_eq!(app.tab.lister.latest_id(), asked, "there is nothing above it");
        assert_eq!(app.tab.view.current, bin);
    }

    #[test]
    fn the_bins_of_every_drive_are_read_when_shown_newest_first_with_where_they_came_from() {
        let (_, app, dir) = app_on_recycle_bin("app-bin-read");
        assert_eq!(recycled_names(&app), ["Work", "pic.png", "notes.txt"], "the latest deleted first");
        let places: Vec<&str> = app.recycled.iter().map(|item| item.location.as_str()).collect();
        let (here, docs) = (dir.display().to_string(), dir.join("Docs").display().to_string());
        assert_eq!(places, [here.as_str(), here.as_str(), docs.as_str()]);
        assert_eq!(app.recycled.iter().map(|i| i.is_dir).collect::<Vec<_>>(), [true, false, false]);
    }

    #[test]
    fn the_bins_are_read_again_on_refresh_and_when_the_view_is_shown_again_but_not_every_frame() {
        let (ctx, mut app, dir) = app_on_recycle_bin("app-bin-reread");
        recycled_on(&dir.join("D"), "DDD444", &dir.join("late.txt"), false, 1_800_000_000);
        app.poll_recycle(&ctx);
        app.poll_recycle(&ctx);
        assert_eq!(app.recycled.len(), 3, "a frame on its own does not read");
        app.run_command(&ctx, Command::Refresh);
        load_recycle(&ctx, &mut app);
        assert_eq!(recycled_names(&app), ["late.txt", "Work", "pic.png", "notes.txt"], "Refresh reads them again");
        assert!(!app.tab.lister.is_pending(app.tab.shown_id), "and lists no folder");

        recycled_on(&dir.join("C"), "EEE555", &dir.join("later.txt"), false, 1_900_000_000);
        app.handle_toolbar(&ctx, ToolbarEvent::Go(dir.join("sub")));
        land(&mut app);
        app.poll_recycle(&ctx);
        app.handle_action(&ctx, Action::Back);
        land(&mut app);
        load_recycle(&ctx, &mut app);
        assert_eq!(app.recycled.first().map(|i| i.name.as_str()), Some("later.txt"), "shown again: read again");
    }

    #[test]
    fn clicking_the_recycle_bin_place_while_in_it_reads_the_bins_again() {
        let (ctx, mut app, dir) = app_on_recycle_bin("app-bin-reclick");
        recycled_on(&dir.join("C"), "FFF666", &dir.join("again.txt"), false, 1_800_000_000);
        app.handle_sidebar(&ctx, SidebarEvent::Open(places::recycle_bin()));
        land(&mut app);
        load_recycle(&ctx, &mut app);
        assert_eq!(app.recycled.first().map(|i| i.name.as_str()), Some("again.txt"));
    }

    #[test]
    fn a_bin_with_nothing_in_it_reads_as_empty_and_is_not_read_over_and_over() {
        let (ctx, mut app, dir) = app_in("app-bin-empty");
        app.disks = (Some(Instant::now()), vec![(Mount { label: "Windows (C:)".into(), path: dir.join("C") }, None)]);
        app.handle_sidebar(&ctx, SidebarEvent::Open(places::recycle_bin()));
        land(&mut app);
        load_recycle(&ctx, &mut app);
        assert!(app.recycled.is_empty());
        app.poll_recycle(&ctx);
        assert!(!app.recycle_reader.is_running() && !app.recycle_stale);
    }

    #[test]
    fn clicks_arrows_and_select_all_pick_entries_and_escape_drops_the_picks() {
        let (ctx, mut app, _) = app_on_recycle_bin("app-bin-picks");
        let picked = |app: &LumenApp| app.tab.recycle.of(&app.recycled).iter().map(|i| i.name.clone()).collect::<Vec<_>>();
        app.handle_recycle(&ctx, RecycleEvent::Select(1));
        assert_eq!(picked(&app), ["pic.png"]);
        app.handle_recycle(&ctx, RecycleEvent::Toggle(2));
        assert_eq!(picked(&app), ["pic.png", "notes.txt"]);
        app.handle_recycle(&ctx, RecycleEvent::Extend(0));
        assert_eq!(picked(&app), ["Work", "pic.png", "notes.txt"], "from where Ctrl+click left the anchor to the click");
        app.handle_recycle(&ctx, RecycleEvent::Select(0));
        app.handle_action(&ctx, Action::Move(1));
        assert_eq!((picked(&app), app.recycle_scroll), (["pic.png".to_owned()].to_vec(), Some(1)), "the arrow moves and brings the row into view");
        app.handle_action(&ctx, Action::Extend(1));
        assert_eq!(picked(&app), ["pic.png", "notes.txt"]);
        app.handle_action(&ctx, Action::First);
        assert_eq!(picked(&app), ["Work"]);
        app.handle_action(&ctx, Action::Last);
        assert_eq!(picked(&app), ["notes.txt"]);
        app.handle_action(&ctx, Action::SelectAll);
        assert_eq!(picked(&app).len(), 3);
        app.handle_action(&ctx, Action::Cancel);
        assert!(picked(&app).is_empty(), "Escape drops them");
    }

    #[test]
    fn enter_opens_nothing_in_the_recycle_bin() {
        let (ctx, mut app, _) = app_on_recycle_bin("app-bin-enter");
        app.handle_recycle(&ctx, RecycleEvent::Select(0));
        let asked = app.tab.lister.latest_id();
        app.handle_action(&ctx, Action::Activate);
        assert_eq!(app.tab.lister.latest_id(), asked);
        assert!(app.tab.view.error.is_none() && app.dialog.is_none() && app.rename.is_none());
    }

    #[test]
    fn restore_puts_the_picked_entries_back_and_says_how_many() {
        let (ctx, mut app, dir) = app_on_recycle_bin("app-bin-restore");
        app.handle_recycle(&ctx, RecycleEvent::Select(0));
        app.handle_recycle(&ctx, RecycleEvent::Toggle(2));
        app.run_command(&ctx, Command::Restore);
        assert!(dir.join("Work").join("inner.txt").exists(), "the folder with what it held");
        assert_eq!(std::fs::read_to_string(dir.join("Docs").join("notes.txt")).unwrap(), "content", "its folder made again");
        assert_eq!(app.notice.as_deref(), Some("2 items restored"));
        assert_eq!(app.tab.view.error, None);
        assert_eq!(recycled_names(&app), ["pic.png"], "gone from the view at once");
        assert_eq!(app.tab.recycle.count(), 0);
        load_recycle(&ctx, &mut app);
        assert_eq!(recycled_names(&app), ["pic.png"], "and from the bin");
        assert!(!dir.join("pic.png").exists(), "what was not picked stays");
        app.handle_recycle(&ctx, RecycleEvent::Select(0));
        app.run_command(&ctx, Command::Restore);
        assert_eq!(app.notice.as_deref(), Some("1 item restored"));
        assert!(dir.join("pic.png").exists() && app.recycled.is_empty());
        app.notice = None;
        app.run_command(&ctx, Command::Restore);
        assert_eq!(app.notice, None, "nothing picked: nothing said");
    }

    #[test]
    fn restoring_onto_a_taken_name_keeps_both_and_a_failure_shows_in_the_red_line() {
        let (ctx, mut app, dir) = app_on_recycle_bin("app-bin-restore-taken");
        std::fs::write(dir.join("pic.png"), "newer").unwrap();
        app.handle_recycle(&ctx, RecycleEvent::Select(1));
        app.run_command(&ctx, Command::Restore);
        assert_eq!(std::fs::read_to_string(dir.join("pic.png")).unwrap(), "newer", "never overwritten");
        assert_eq!(std::fs::read_to_string(dir.join("pic (restored).png")).unwrap(), "content");
        assert_eq!(app.notice.as_deref(), Some("1 item restored"));

        // Docs is a file now: notes.txt has no folder to go back to.
        std::fs::write(dir.join("Docs"), "a file").unwrap();
        app.notice = None;
        let row = app.recycled.iter().position(|i| i.name == "notes.txt").unwrap();
        app.handle_recycle(&ctx, RecycleEvent::Select(row));
        app.run_command(&ctx, Command::Restore);
        assert!(app.tab.view.error.as_deref().is_some_and(|e| e.starts_with("Cannot restore notes.txt: ")), "{:?}", app.tab.view.error);
        assert_eq!(app.notice, None, "nothing was restored");
        assert_eq!(recycled_names(&app).len(), 2, "it stays listed");
        assert_eq!(app.tab.recycle.count(), 1, "and picked");
    }

    #[test]
    fn delete_in_the_recycle_bin_asks_first_and_then_deletes_for_good() {
        let (ctx, mut app, dir) = app_on_recycle_bin("app-bin-purge");
        app.handle_action(&ctx, Action::Trash);
        assert!(app.dialog.is_none(), "nothing picked: nothing to ask");
        app.handle_recycle(&ctx, RecycleEvent::Select(0));
        app.handle_action(&ctx, Action::Trash);
        let dialog = app.dialog.as_ref().expect("Delete asks, as Shift+Delete does elsewhere");
        assert_eq!(dialog.title(), "Delete Permanently");
        assert_eq!(dialog.message(), "Permanently delete “Work”? This cannot be undone.");
        assert!(dialog.danger() && dialog.subject().is_some_and(|s| s.name == "Work"));
        assert_eq!((dialog.yes_label(), dialog.no_label(), dialog.hint()), ("Delete", "Cancel", "Enter to delete · Esc to cancel"));
        let bin_files = |app: &LumenApp| app.recycled.iter().map(|i| (i.data.exists(), i.info.exists())).collect::<Vec<_>>();
        app.answer_dialog(&ctx, Confirm::No);
        assert_eq!(bin_files(&app), [(true, true); 3], "No: nothing deleted");
        let work = app.recycled[0].clone();

        app.handle_action(&ctx, Action::DeleteForever);
        assert!(matches!(app.dialog, Some(Dialog::Purge { .. })), "Shift+Delete asks the same");
        app.answer_dialog(&ctx, Confirm::Yes);
        assert!(!work.data.exists() && !work.info.exists(), "the content and the record are gone");
        assert_eq!(recycled_names(&app), ["pic.png", "notes.txt"]);
        assert!(!dir.join("Work").exists(), "deleted, not restored");
        assert_eq!(app.tab.view.error, None);

        app.handle_action(&ctx, Action::SelectAll);
        app.run_command(&ctx, Command::DeleteForever);
        assert_eq!(app.dialog.as_ref().map(|d| d.message()), Some("Permanently delete 2 items? This cannot be undone.".to_owned()));
        app.answer_dialog(&ctx, Confirm::Yes);
        load_recycle(&ctx, &mut app);
        assert!(app.recycled.is_empty() && read_bins(&dir).is_empty(), "every bin is empty now");
    }

    #[test]
    fn empty_trash_in_the_recycle_bin_asks_then_deletes_every_entry_of_every_bin() {
        let (ctx, mut app, dir) = app_on_recycle_bin("app-bin-empty");
        assert_eq!(app.empty_trash_button(), Some(true), "the bin is on screen, with entries");
        app.handle_toolbar(&ctx, ToolbarEvent::EmptyTrash);
        let dialog = app.dialog.as_ref().expect("Empty Trash asks first");
        assert_eq!(dialog.title(), "Empty Trash");
        assert_eq!(dialog.message(), "Permanently delete all 3 items in the trash? This cannot be undone.");
        assert!(dialog.danger() && dialog.subject().is_none());
        assert_eq!((dialog.yes_label(), dialog.no_label(), dialog.hint()), ("Empty Trash", "Cancel", "Enter to delete · Esc to cancel"));
        app.answer_dialog(&ctx, Confirm::No);
        assert_eq!(read_bins(&dir).len(), 3, "No: nothing deleted");

        app.handle_toolbar(&ctx, ToolbarEvent::EmptyTrash);
        app.answer_dialog(&ctx, Confirm::Yes);
        assert_eq!(app.tab.view.error, None);
        load_recycle(&ctx, &mut app);
        assert!(app.recycled.is_empty() && read_bins(&dir).is_empty(), "every bin is empty now");
        assert!(!dir.join("Work").exists() && !dir.join("pic.png").exists(), "deleted, not restored");
        assert_eq!(app.empty_trash_button(), Some(false), "nothing left: disabled");
        app.handle_toolbar(&ctx, ToolbarEvent::EmptyTrash);
        assert!(app.dialog.is_none(), "nothing to ask about");
    }

    #[test]
    fn empty_trash_on_the_trash_place_asks_then_empties_it_and_its_records() {
        let (ctx, mut app, dir) = app_in("app-trash-empty");
        let files = crate::fs::ops::tests::fake_trash(&dir);
        app.trash = Some(files.clone());
        assert_eq!(app.empty_trash_button(), None, "a folder: no button");
        app.handle_toolbar(&ctx, ToolbarEvent::EmptyTrash);
        assert!(app.dialog.is_none(), "nothing asked off the trash");

        app.handle_sidebar(&ctx, SidebarEvent::Open(files.join("folder")));
        land(&mut app);
        assert_eq!(app.empty_trash_button(), None, "a folder inside the trash: no button");
        app.handle_sidebar(&ctx, SidebarEvent::Open(files.clone()));
        land(&mut app);
        assert_eq!(app.empty_trash_button(), Some(true));
        app.handle_toolbar(&ctx, ToolbarEvent::EmptyTrash);
        let dialog = app.dialog.as_ref().expect("Empty Trash asks first");
        assert_eq!(dialog.title(), "Empty Trash");
        assert_eq!(dialog.message(), "Permanently delete all 3 items in the trash? This cannot be undone.", "the hidden one counts");
        assert!(dialog.danger());
        app.answer_dialog(&ctx, Confirm::No);
        assert_eq!(crate::fs::ops::trash_count(&files), 3, "No: nothing deleted");

        app.handle_toolbar(&ctx, ToolbarEvent::EmptyTrash);
        app.answer_dialog(&ctx, Confirm::Yes);
        land(&mut app);
        assert_eq!(app.tab.view.error, None);
        assert_eq!(crate::fs::ops::trash_count(&files), 0);
        assert!(!dir.join("Trash/info/a.txt.trashinfo").exists() && !dir.join("Trash/directorysizes").exists(), "the records went too");
        assert!(app.tab.view.entries.is_empty() && app.tab.view.current == files, "the list shows the empty trash");
        assert_eq!(names_in(&dir), ["Trash", "a.txt", "b.txt", "outside.txt", "sub"], "nothing outside the trash");
        assert_eq!(app.empty_trash_button(), Some(false), "nothing left: disabled");
    }

    #[test]
    fn empty_trash_names_a_single_item() {
        let (ctx, mut app, dir) = app_in("app-trash-empty-one");
        let files = dir.join("Trash/files");
        std::fs::create_dir_all(&files).unwrap();
        std::fs::write(files.join("only.txt"), "x").unwrap();
        app.trash = Some(files.clone());
        app.handle_sidebar(&ctx, SidebarEvent::Open(files));
        land(&mut app);
        app.handle_toolbar(&ctx, ToolbarEvent::EmptyTrash);
        assert_eq!(app.dialog.as_ref().map(|d| d.message()), Some("Permanently delete the 1 item in the trash? This cannot be undone.".to_owned()));
    }

    /// What the fixture's two bins hold.
    fn read_bins(dir: &Path) -> Vec<Recycled> {
        recycle_bin::read_all(&[dir.join("C"), dir.join("D")], Some(&bin_sid()))
    }

    #[test]
    fn a_right_click_picks_its_row_unless_picked_and_offers_restore_and_delete_permanently() {
        let (ctx, mut app, _) = app_on_recycle_bin("app-bin-menu");
        app.handle_recycle(&ctx, RecycleEvent::Select(0));
        app.handle_recycle(&ctx, RecycleEvent::Menu(2));
        assert_eq!(menu_labels(&app), ["Restore", "Delete Permanently"]);
        assert_eq!(app.tab.recycle.of(&app.recycled).iter().map(|i| i.name.as_str()).collect::<Vec<_>>(), ["notes.txt"], "a row outside the picks becomes the pick");
        assert!(menu_item(&app, &Command::Restore).is_some() && menu_item(&app, &Command::DeleteForever).is_some());
        app.context_menu = None;
        app.handle_recycle(&ctx, RecycleEvent::Extend(0));
        app.handle_recycle(&ctx, RecycleEvent::Menu(1));
        assert_eq!(app.tab.recycle.count(), 3, "a row among the picks keeps them all");
        assert!(app.context_menu.is_some());
    }

    #[test]
    fn the_menu_key_opens_the_menu_for_the_picks_and_nothing_without_any() {
        let (ctx, mut app, _) = app_on_recycle_bin("app-bin-menu-key");
        app.handle_action(&ctx, Action::Menu);
        assert!(app.context_menu.is_none(), "nothing picked: no menu");
        app.handle_recycle(&ctx, RecycleEvent::Select(1));
        app.handle_action(&ctx, Action::Menu);
        assert_eq!(menu_labels(&app), ["Restore", "Delete Permanently"]);
    }

    #[test]
    fn a_header_click_sorts_the_entries_and_again_reverses_them_and_the_borders_resize() {
        let (ctx, mut app, _) = app_on_recycle_bin("app-bin-sort");
        app.handle_recycle(&ctx, RecycleEvent::Sort(recycle_view::RecycleColumn::Name));
        assert_eq!(recycled_names(&app), ["notes.txt", "pic.png", "Work"]);
        app.handle_recycle(&ctx, RecycleEvent::Sort(recycle_view::RecycleColumn::Name));
        assert_eq!(recycled_names(&app), ["Work", "pic.png", "notes.txt"]);
        app.handle_recycle(&ctx, RecycleEvent::Sort(recycle_view::RecycleColumn::Deleted));
        assert_eq!(recycled_names(&app), ["notes.txt", "pic.png", "Work"], "another column starts ascending");
        app.handle_recycle(&ctx, RecycleEvent::Select(0));
        app.handle_recycle(&ctx, RecycleEvent::Sort(recycle_view::RecycleColumn::Name));
        assert_eq!(app.tab.recycle.of(&app.recycled).iter().map(|i| i.name.as_str()).collect::<Vec<_>>(), ["notes.txt"], "the pick follows its entry");
        app.handle_recycle(&ctx, RecycleEvent::Resized([1.0, 2.0, 3.0, 4.0, 0.0, 0.0]));
        assert_eq!(app.recycle_columns, [1.0, 2.0, 3.0, 4.0, 0.0, 0.0]);
        assert_eq!((app.columns, app.drive_columns), (ui::file_list::DEFAULT_WIDTHS, drives_view::DEFAULT_WIDTHS), "the other views keep theirs");
        // A double clicked border fits its column to the entries, the others stay.
        ctx.run_ui(egui::RawInput::default(), |_| {}).drop_without_applying_deltas();
        app.handle_recycle(&ctx, RecycleEvent::Fit(1));
        assert_eq!(app.recycle_columns[1], recycle_view::fit_width(&ctx, &app.recycled, 1));
        assert_ne!(app.recycle_columns[1], 2.0, "fitted to the entries");
        assert_eq!([app.recycle_columns[0], app.recycle_columns[2], app.recycle_columns[3]], [1.0, 3.0, 4.0], "only that column");
        assert_eq!((app.columns, app.drive_columns), (ui::file_list::DEFAULT_WIDTHS, drives_view::DEFAULT_WIDTHS), "the other views keep theirs");
        // A fresh read keeps the order the headers gave.
        app.run_command(&ctx, Command::Refresh);
        load_recycle(&ctx, &mut app);
        assert_eq!(recycled_names(&app), ["notes.txt", "pic.png", "Work"]);
    }

    #[test]
    fn the_header_menu_and_the_fit_commands_in_the_recycle_bin_fit_its_columns_only() {
        let (ctx, mut app, _) = app_on_recycle_bin("app-bin-fit");
        ctx.run_ui(egui::RawInput::default(), |_| {}).drop_without_applying_deltas();
        app.handle_recycle(&ctx, RecycleEvent::HeaderMenu(1));
        assert_eq!(menu_labels(&app), ["Size Column To Fit", "Size All Columns To Fit"]);
        assert!(!app.context_on_entry);
        assert_eq!(app.tab.recycle.count(), 0, "no entry is picked by it");
        app.recycle_columns = [100.0; 6];
        app.columns = [100.0; 6];
        app.drive_columns = [100.0; 6];
        app.run_command(&ctx, Command::FitColumn(1));
        assert_eq!(app.recycle_columns[1], recycle_view::fit_width(&ctx, &app.recycled, 1));
        app.run_command(&ctx, Command::FitAllColumns);
        let fits: Vec<f32> = (0..recycle_view::COLUMNS.len()).map(|column| recycle_view::fit_width(&ctx, &app.recycled, column)).collect();
        assert_eq!(app.recycle_columns[..5], fits[..], "every column of the view, to its content");
        assert_eq!((app.columns, app.drive_columns), ([100.0; 6], [100.0; 6]), "the lists and the drives keep theirs");
    }

    #[test]
    fn the_recycle_bin_fits_its_columns_when_first_shown_and_when_the_window_resizes_unless_dragged() {
        let (ctx, mut app, _) = app_on_recycle_bin("app-bin-auto-fit");
        ctx.run_ui(egui::RawInput::default(), |_| {}).drop_without_applying_deltas();
        let shown = recycle_view::SHOWN;
        let fitted = |app: &LumenApp, width| {
            let room = ui::file_list::room(&ctx, width, &shown);
            let total: f32 = app.recycle_columns[..5].iter().sum();
            assert!((total - room).abs() < 0.5, "{:?} in {room}", app.recycle_columns);
        };
        app.fit_recycle_bin(&ctx, 1080.0);
        fitted(&app, 1080.0);
        assert_eq!(app.recycle_columns[5], 0.0, "the unused column stays out");
        app.fit_recycle_bin(&ctx, 760.0);
        fitted(&app, 760.0);
        assert_eq!((app.columns, app.drive_columns), (ui::file_list::DEFAULT_WIDTHS, drives_view::DEFAULT_WIDTHS), "the other views keep theirs");
        let widths = [200.0, 220.0, 100.0, 150.0, 90.0, 0.0];
        app.handle_recycle(&ctx, RecycleEvent::Resized(widths));
        app.fit_recycle_bin(&ctx, 1200.0);
        assert_eq!(app.recycle_columns, widths, "a dragged border is not overwritten");
        app.run_command(&ctx, Command::FitAllColumns);
        app.fit_recycle_bin(&ctx, 1200.0);
        fitted(&app, 1200.0);
    }

    #[test]
    fn the_header_menu_in_this_pc_offers_the_two_fits_and_they_work() {
        let (ctx, mut app, _) = app_on_this_pc_with_fonts("app-this-pc-header-menu");
        app.handle_drives(&ctx, DrivesEvent::HeaderMenu(2));
        assert_eq!(menu_labels(&app), ["Size Column To Fit", "Size All Columns To Fit"]);
        assert_eq!(app.tab.drive, None, "no drive is picked by it");
        assert!(!app.context_on_entry);
        let fit = menu_item(&app, &Command::FitColumn(2)).map(|i| i.label.clone());
        assert_eq!(fit.as_deref(), Some("Size Column To Fit"), "for the column clicked");
        app.drive_columns = [100.0; 6];
        app.run_command(&ctx, Command::FitColumn(2));
        assert_eq!(app.drive_columns[2], drives_view::fit_width(&ctx, &app.drives, 2));
    }

    #[test]
    fn on_a_folder_the_fits_still_fit_the_lists_columns_and_not_the_drives() {
        let (ctx, mut app, _) = app_in("app-fit-not-on-this-pc");
        ctx.run_ui(egui::RawInput::default(), |_| {}).drop_without_applying_deltas();
        app.drive_columns = [100.0; 6];
        app.columns = [100.0; 6];
        app.run_command(&ctx, Command::FitColumn(0));
        assert_eq!(app.columns[0], ui::file_list::fit_width(&ctx, &app.tab.view, 0, &app.shown_columns));
        assert_eq!(app.drive_columns, [100.0; 6]);
        app.handle_action(&ctx, Action::FitColumns);
        assert_eq!(app.drive_columns, [100.0; 6], "Ctrl+Shift+F neither");
    }

    #[test]
    fn a_notice_goes_away_after_a_few_seconds_and_a_new_one_starts_its_own_time() {
        let (ctx, mut app, _) = app_in("app-notice-expiry");
        let start = Instant::now();
        app.handle_action(&ctx, Action::ToggleBookmark);
        assert_eq!(app.expire_notice(start), Some(NOTICE_TIME), "a new notice asks to be looked at again once its time is up");
        assert_eq!(app.expire_notice(start + NOTICE_TIME / 2), Some(NOTICE_TIME / 2));
        assert_eq!(app.notice.as_deref(), Some("Added “app-notice-expiry” to bookmarks"), "still shown before its time");
        app.handle_action(&ctx, Action::ToggleBookmark);
        let later = start + NOTICE_TIME;
        assert_eq!(app.expire_notice(later), Some(NOTICE_TIME), "a different notice gets its full time");
        assert_eq!(app.notice.as_deref(), Some("Removed “app-notice-expiry” from bookmarks"));
        assert_eq!(app.expire_notice(later + NOTICE_TIME), None);
        assert_eq!(app.notice, None, "gone once its time is up");
        assert_eq!(app.expire_notice(later + NOTICE_TIME * 2), None, "nothing to clear");
    }

    #[test]
    fn an_error_goes_away_after_a_few_seconds_and_a_new_one_starts_its_own_time() {
        let (ctx, mut app, dir) = app_in("app-error-expiry");
        let start = Instant::now();
        app.trash = Some(dir.join("sub"));
        app.drop_into(&ctx, vec![dir.join("a.txt")], dir.join("sub"), Mode::Move);
        let told = Some("Nothing can be dropped into the trash");
        assert_eq!(app.expire_notice(start), Some(NOTICE_TIME), "an error asks to be looked at again once its time is up");
        assert_eq!(app.expire_notice(start + NOTICE_TIME / 2), Some(NOTICE_TIME / 2));
        assert_eq!(app.tab.view.error.as_deref(), told, "still shown before its time");
        app.tab.view.error = Some("Another operation is still running".into());
        let later = start + NOTICE_TIME;
        assert_eq!(app.expire_notice(later), Some(NOTICE_TIME), "a different error gets its full time");
        assert_eq!(app.expire_notice(later + NOTICE_TIME), None);
        assert_eq!(app.tab.view.error, None, "gone once its time is up");
        assert_eq!(names_in(&dir), ["a.txt", "b.txt", "sub"]);
    }

    #[test]
    fn ctrl_d_bookmarks_the_current_folder_and_again_removes_it() {
        let (ctx, mut app, dir) = app_in("app-bookmark");
        app.handle_action(&ctx, Action::ToggleBookmark);
        assert!(app.bookmarks.contains(&dir));
        assert_eq!(app.notice.as_deref(), Some("Added “app-bookmark” to bookmarks"));
        app.handle_toolbar(&ctx, ToolbarEvent::ToggleBookmark);
        assert!(!app.bookmarks.contains(&dir), "the star does the same");
        assert_eq!(app.notice.as_deref(), Some("Removed “app-bookmark” from bookmarks"));
    }

    #[test]
    fn the_up_button_goes_up_even_with_a_filter() {
        let (ctx, mut app, dir) = app_in("app-up-button");
        app.handle_action(&ctx, Action::TypeChar('a'));
        app.handle_toolbar(&ctx, ToolbarEvent::Up);
        let name = dir.file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(app.tab.select_after_load, Some(name), "went up, selecting where we came from");
        assert_eq!(app.tab.view.filter(), "a", "the filter is not touched");
    }

    #[test]
    fn a_crumb_or_typed_path_navigates() {
        let (ctx, mut app, dir) = app_in("app-crumb");
        app.handle_toolbar(&ctx, ToolbarEvent::Go(dir.join("sub")));
        assert_eq!(app.tab.lister.last_requested(), Some(dir.join("sub")));
        let (path, select) = ui::path_popup::typed_target("sub/..", &dir, None);
        app.handle_popup(&ctx, PopupEvent::Go { path, select, new_tab: false });
        assert_eq!(app.tab.lister.last_requested(), Some(dir.clone()));
    }

    #[test]
    fn ctrl_l_and_the_crumb_bar_open_the_path_box_and_ctrl_enter_uses_a_new_tab() {
        let (ctx, mut app, dir) = app_in("app-path-box");
        app.handle_action(&ctx, Action::FocusPathBar);
        assert!(app.path_popup.is_open());
        let mut app2 = app_in("app-path-box-2").1;
        app2.handle_toolbar(&ctx, ToolbarEvent::EditPath);
        assert!(app2.path_popup.is_open());
        app.handle_popup(&ctx, PopupEvent::Go { path: dir.join("sub"), select: None, new_tab: true });
        assert_eq!(app.tabs.len(), 2, "a new tab");
        assert_eq!(app.tab.lister.last_requested(), Some(dir.join("sub")), "showing the folder");
        app.handle_popup(&ctx, PopupEvent::Go { path: dir.clone(), select: Some("a.txt".into()), new_tab: false });
        assert_eq!(app.tab.select_after_load.as_deref(), Some("a.txt"), "a file opens its folder, selected");
    }

    #[test]
    fn space_on_the_focused_path_bar_opens_the_path_box_and_types_nothing() {
        let (ctx, mut app, _) = app_in("app-path-bar-space");
        let space = egui::Event::Key { key: egui::Key::Space, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        let mut left = Vec::new();
        ctx.run_ui(egui::RawInput { events: vec![space, egui::Event::Text(" ".into())], ..Default::default() }, |ui| {
            app.handle_toolbar(ui.ctx(), ToolbarEvent::EditPath);
            left = ui.ctx().input(|i| i.events.clone());
        })
        .drop_without_applying_deltas();
        assert!(app.path_popup.is_open());
        assert!(left.is_empty(), "Space pressed the bar and reaches nothing else: {left:?}");
    }

    #[test]
    fn enter_on_the_focused_path_bar_opens_the_path_box_and_leaves_it_open() {
        let (ctx, mut app, dir) = app_in("app-path-bar-enter");
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let enter = |pressed| egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
        for (n, events) in [vec![enter(true)], vec![enter(false)], vec![]].into_iter().enumerate() {
            let input = egui::RawInput { events, screen_rect: Some(screen), ..egui::RawInput::default() };
            ctx.run_ui(input, |root| {
                // The toolbar answers the Enter first, as the window draws it above the box.
                if n == 0 {
                    app.handle_toolbar(root.ctx(), ToolbarEvent::EditPath);
                }
                egui::CentralPanel::default().show(root, |ui| {
                    if let Some(event) = app.path_popup.show(ui.ctx(), ui.max_rect(), &dir, None, Filters::default(), Vec::new) {
                        app.handle_popup(ui.ctx(), event);
                    }
                });
            })
            .drop_without_applying_deltas();
            assert!(app.path_popup.is_open(), "still open after frame {n}");
        }
    }

    /// Lets the running count finish, as the next frames would.
    fn wait_count(app: &mut LumenApp) {
        for _ in 0..500 {
            app.poll_count();
            if app.counting.is_none() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("count did not finish");
    }

    #[test]
    fn alt_r_counts_the_selected_folder_in_the_background() {
        let (ctx, mut app, dir) = app_in("app-count");
        std::fs::write(dir.join("sub/c.txt"), "12345").unwrap();
        std::fs::create_dir(dir.join("sub/inner")).unwrap();
        assert_eq!(app.tab.view.selected_entry().unwrap().name, "sub");
        app.handle_action(&ctx, Action::Count);
        assert_eq!(app.counting.as_ref().map(|c| c.path.clone()), Some(dir.join("sub")));
        wait_count(&mut app);
        let expected = Totals { folders: 1, files: 1, bytes: 5, unreadable: 0 };
        assert_eq!(app.tab.view.totals.get(&dir.join("sub")), Some(&expected));
        assert_eq!(app.notice, None);
    }

    #[test]
    fn alt_r_on_a_file_does_nothing() {
        let (ctx, mut app, _) = app_in("app-count-file");
        app.handle_action(&ctx, Action::Move(1));
        assert_eq!(app.tab.view.selected_entry().unwrap().name, "a.txt");
        app.handle_action(&ctx, Action::Count);
        assert!(app.counting.is_none());
        assert!(app.tab.view.totals.is_empty());
    }

    #[test]
    fn escape_clears_the_filter_then_cancels_the_count_then_the_copy() {
        let (ctx, mut app, dir) = app_in("app-count-escape");
        app.clipboard = Some(Clip { paths: vec![dir.join("a.txt")], mode: Mode::Copy });
        app.paste(&ctx);
        app.handle_action(&ctx, Action::Count);
        app.handle_action(&ctx, Action::TypeChar('s'));
        app.handle_action(&ctx, Action::Cancel);
        assert_eq!(app.tab.view.filter(), "");
        assert!(app.counting.is_some(), "the count goes on");
        app.handle_action(&ctx, Action::Cancel);
        assert!(app.counting.is_none(), "the count stops");
        assert_eq!(app.notice.as_deref(), Some("Calculation cancelled"));
        assert!(!app.job.as_ref().unwrap().job.cancel_requested(), "the copy goes on");
        app.handle_action(&ctx, Action::CancelHeld);
        assert!(!app.job.as_ref().unwrap().job.cancel_requested(), "holding Esc stops at the count");
        app.handle_action(&ctx, Action::Cancel);
        assert!(app.job.as_ref().unwrap().job.cancel_requested(), "a new press cancels the copy");
    }

    #[test]
    fn leaving_the_folder_stops_the_count() {
        let (ctx, mut app, _) = app_in("app-count-leave");
        app.handle_action(&ctx, Action::Count);
        app.handle_action(&ctx, Action::GoParent);
        assert!(app.counting.is_none());
    }

    #[test]
    fn a_count_for_a_folder_no_longer_shown_is_dropped() {
        let (_ctx, mut app, dir) = app_in("app-count-stale");
        let count = Count::start(dir.join("elsewhere/sub"), || {});
        app.finish_count(count, Ok(Some(Totals { files: 3, ..Totals::default() })));
        assert!(app.tab.view.totals.is_empty());
    }

    #[test]
    fn a_count_reports_unreadable_folders_and_errors() {
        let (_ctx, mut app, dir) = app_in("app-count-errors");
        let partial = Totals { folders: 4, files: 1, bytes: 9, unreadable: 2 };
        app.finish_count(Count::start(dir.join("sub"), || {}), Ok(Some(partial)));
        assert_eq!(app.tab.view.totals.get(&dir.join("sub")), Some(&partial));
        assert_eq!(app.notice.as_deref(), Some("“sub”: 2 folders could not be read"));
        app.finish_count(Count::start(dir.join("sub"), || {}), Err("Cannot read sub: gone".into()));
        assert_eq!(app.tab.view.error.as_deref(), Some("Cannot read sub: gone"));
    }

    /// Lets the preview worker finish, as the next frames would.
    fn wait_preview<'a>(ctx: &egui::Context, app: &'a mut LumenApp) -> &'a Content {
        for _ in 0..500 {
            app.sync_preview(ctx);
            if app.preview.as_ref().is_some_and(|p| p.content.is_some()) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        app.preview.as_ref().and_then(|p| p.content.as_ref()).expect("preview loaded")
    }

    fn preview_text(content: &Content) -> &str {
        match content {
            Content::Text { text, .. } => text,
            _ => panic!("expected text"),
        }
    }

    #[test]
    fn the_preview_follows_the_selection_while_open() {
        let (ctx, mut app, dir) = app_in("app-preview-follow"); // sub, a.txt, b.txt
        app.sync_preview(&ctx);
        assert!(app.preview.is_none(), "closed: nothing is loaded");
        app.handle_action(&ctx, Action::TypeChar(' '));
        let Content::Folder(Ok(entries)) = wait_preview(&ctx, &mut app) else { panic!("folder") };
        assert!(entries.is_empty(), "sub is empty");
        app.handle_action(&ctx, Action::Move(1));
        assert_eq!(preview_text(wait_preview(&ctx, &mut app)), "A");
        assert_eq!(app.preview.as_ref().unwrap().path, dir.join("a.txt"));
        app.handle_action(&ctx, Action::TypeChar(' '));
        app.sync_preview(&ctx);
        assert!(app.preview.is_none(), "Space closed it");
    }

    #[test]
    fn a_file_changed_on_disk_is_previewed_again() {
        let (ctx, mut app, dir) = app_in("app-preview-changed");
        app.handle_action(&ctx, Action::Move(1)); // a.txt
        app.handle_action(&ctx, Action::TypeChar(' '));
        assert_eq!(preview_text(wait_preview(&ctx, &mut app)), "A");
        std::fs::write(dir.join("a.txt"), "AAA").unwrap();
        let entries = fs::lister::read_entries(&dir).unwrap();
        app.tab.view.apply_refresh(Listing { id: 1, path: dir, result: Ok(entries), elapsed: Duration::ZERO });
        assert_eq!(preview_text(wait_preview(&ctx, &mut app)), "AAA");
    }

    #[test]
    fn with_nothing_selected_the_open_preview_is_empty() {
        let (ctx, mut app, _) = app_in("app-preview-none");
        app.handle_action(&ctx, Action::TypeChar(' '));
        for c in "zzz".chars() {
            app.handle_action(&ctx, Action::TypeChar(c));
        }
        app.sync_preview(&ctx);
        assert!(app.preview_open);
        assert!(app.preview.is_none());
    }

    #[test]
    fn scroll_animation_is_subtle_in_both_themes() {
        let ctx = egui::Context::default();
        apply_style(&ctx);
        for theme in [egui::Theme::Dark, egui::Theme::Light] {
            let anim = ctx.style_of(theme).scroll_animation;
            assert!(anim.duration.min > 0.0, "keyboard scrolling should glide");
            assert!(anim.duration.max <= 0.1, "but never longer than 100 ms");
        }
    }

    #[test]
    fn loading_a_folder_scrolls_instantly() {
        let v = loaded_view();
        assert_eq!(v.scroll, Some(Scroll::Instant));
    }

    fn entry(name: &str, is_dir: bool) -> Entry {
        Entry {
            name: name.into(),
            path: PathBuf::from("/x").join(name),
            is_dir,
            size: (!is_dir).then_some(1),
            modified: None,
            hidden: name.starts_with('.'),
            system: false,
        }
    }

    fn ok_listing(path: &str, entries: Vec<Entry>) -> Listing {
        Listing {
            id: 1,
            path: PathBuf::from(path),
            result: Ok(entries),
            elapsed: Duration::from_millis(3),
        }
    }

    fn loaded_view() -> View {
        let mut v = View::default();
        let entries = vec![
            entry(".git", true),
            entry("src", true),
            entry(".env", false),
            entry("a.txt", false),
            entry("b.txt", false),
        ];
        v.apply_listing(ok_listing("/x", entries), None);
        v
    }

    /// An entry below `/x`, at `rel` ("src/util/a.txt").
    fn nested(rel: &str, is_dir: bool) -> Entry {
        let path = PathBuf::from("/x").join(rel);
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        Entry { hidden: name.starts_with('.'), system: false, size: (!is_dir).then_some(1), modified: None, name, path, is_dir }
    }

    /// An entry below `/x` at `rel` with the attributes given.
    fn flagged(rel: &str, is_dir: bool, hidden: bool, system: bool) -> Entry {
        Entry { hidden, system, ..nested(rel, is_dir) }
    }

    /// `loaded_view` flattened, with what its walk found below `/x`.
    fn flat_view() -> View {
        let mut v = loaded_view();
        v.set_flat(vec![PathBuf::from("/x")]);
        let found = vec![
            nested("src", true),
            nested("src/main.rs", false),
            nested("src/util", true),
            nested("src/util/a.txt", false),
            nested("src/.cache", false),
            nested("a.txt", false),
        ];
        v.apply_flat(&[PathBuf::from("/x")], found);
        v
    }

    fn row_paths(v: &View) -> Vec<String> {
        (0..v.rows.len())
            .map(|row| v.entry(v.rows[row]).path.strip_prefix("/x").unwrap().to_string_lossy().replace('\\', "/"))
            .collect()
    }

    type Seen = (PathBuf, String, bool, Option<u64>, Option<std::time::SystemTime>, bool, bool);

    fn seen(entries: &[Entry]) -> Vec<Seen> {
        entries.iter().map(|e| (e.path.clone(), e.name.clone(), e.is_dir, e.size, e.modified, e.hidden, e.system)).collect()
    }

    /// S14: what the view lists is what merging everything afresh would list.
    fn assert_merged_afresh(v: &View) {
        let fresh = flat_entries(&v.entries, &v.flat_found, &v.current);
        assert_eq!(seen(&v.kids), seen(&fresh));
        let rows = visible_rows(&fresh, &v.totals, v.filters(), v.filter(), v.sort);
        assert_eq!(v.rows, rows.into_iter().map(|i| v.entries.len() + i).collect::<Vec<_>>());
    }

    /// S14: neither a filter key, a sort, Ctrl+H nor a count merges again.
    #[test]
    fn a_filter_a_sort_and_ctrl_h_do_not_merge_a_flattened_view_again() {
        let mut v = flat_view();
        let before = MERGED.get();
        v.push_filter('a');
        assert_eq!(row_paths(&v), ["a.txt", "src/util/a.txt", "src/main.rs"]);
        v.pop_filter();
        v.push_filter('t');
        v.clear_filter();
        v.sort_by(SortColumn::Name);
        assert_eq!(row_paths(&v), ["src/util", "src", "src/main.rs", "b.txt", "src/util/a.txt", "a.txt"]);
        v.toggle_hidden();
        assert_eq!(row_paths(&v), ["src/util", "src", ".git", "src/main.rs", "b.txt", "src/util/a.txt", "a.txt", ".env", "src/.cache"]);
        v.set_show_system(true, None);
        v.sort_by(SortColumn::Size);
        v.set_totals(PathBuf::from("/x/src"), Totals { bytes: 5, files: 1, folders: 1, unreadable: 0 });
        assert_eq!(MERGED.get(), before, "merged again");
        assert_merged_afresh(&v);
    }

    /// The folder's own entries and what a walk found, with case variants and
    /// the same names in several folders.
    fn mixed_view() -> (View, Vec<Entry>) {
        let own = vec![nested("B", true), nested("b", true), flagged(".h", true, true, false), nested("src", true), nested("A.txt", false), nested("a.txt", false), nested("z.txt", false)];
        let found = vec![
            nested("B", true),
            nested("b", true),
            flagged(".h", true, true, false),
            nested("src", true),
            nested("a.txt", false),
            nested("B/a.txt", false),
            nested("B/src", true),
            nested("b/A.txt", false),
            nested("b/a.txt", false),
            nested(".h/a.txt", false),
            nested("src/z.txt", false),
            flagged("src/p", true, true, true),
            nested("src/p/c.txt", false),
        ];
        let mut v = View::default();
        v.apply_listing(ok_listing("/x", own.clone()), None);
        v.set_flat(vec![PathBuf::from("/x")]);
        v.apply_flat(&[PathBuf::from("/x")], found);
        assert_merged_afresh(&v);
        (v, own)
    }

    /// The folder listed again with entries added, removed, renamed and changed.
    fn changed_listings(own: &[Entry]) -> Vec<Vec<Entry>> {
        let mut added = own.to_vec();
        added.insert(0, nested("0", true));
        added.insert(4, nested("c", true));
        added.push(nested("Z.txt", false));
        added.push(nested("zz.txt", false));
        let removed: Vec<Entry> = own.iter().filter(|e| !["b", "a.txt", "z.txt"].contains(&e.name.as_str())).cloned().collect();
        let mut renamed = own.to_vec();
        renamed[3] = nested("lib", true);
        renamed[6] = nested("B.txt", false);
        renamed.sort_by_cached_key(|e| (!e.is_dir, e.name.to_lowercase()));
        let mut changed = own.to_vec();
        changed[2] = flagged(".h", true, true, true);
        changed[3].hidden = true;
        changed[4].size = Some(9);
        changed[5].modified = Some(std::time::UNIX_EPOCH);
        // Case variants the other way round.
        changed.swap(0, 1);
        changed.swap(4, 5);
        vec![added, removed, renamed, changed, Vec::new(), own.to_vec()]
    }

    /// S14: F5 and a reload of a flattened folder only merge its own entries in.
    #[test]
    fn a_listing_of_the_same_folder_replaces_its_own_entries_without_merging_the_rest() {
        let (mut v, own) = mixed_view();
        v.toggle_hidden();
        let apply: [fn(&mut View, Listing); 2] = [View::apply_refresh, |v, listing| v.apply_listing(listing, None)];
        for apply in apply {
            for entries in changed_listings(&own) {
                let before = MERGED.get();
                apply(&mut v, ok_listing("/x", entries.clone()));
                assert_eq!(MERGED.get(), before, "merged everything again");
                assert_eq!(seen(&v.entries), seen(&entries));
                assert_merged_afresh(&v);
            }
        }
    }

    #[test]
    fn a_reload_clearing_the_filter_or_keeping_the_cursor_works_on_the_new_entries() {
        let (mut v, mut own) = mixed_view();
        for c in "z.t".chars() {
            v.push_filter(c);
        }
        let z = v.row_of_path(Path::new("/x/src/z.txt")).unwrap();
        v.select_row(z);
        own.insert(0, nested("new", true));
        v.apply_refresh(ok_listing("/x", own.clone()));
        assert_eq!(v.selected_entry().unwrap().path, Path::new("/x/src/z.txt"));
        v.apply_listing(ok_listing("/x", own.clone()), Some("new"));
        assert_eq!(v.filter(), "");
        assert_eq!(v.selected_entry().unwrap().path, Path::new("/x/new"));
        assert_merged_afresh(&v);
    }

    /// S14: nothing listed before shows after the roots, the folder or what was found change.
    #[test]
    fn a_flattened_view_never_lists_what_was_merged_before_a_change() {
        let (mut v, own) = mixed_view();
        let x = vec![PathBuf::from("/x")];
        v.set_flat(vec![PathBuf::from("/x/src")]);
        assert_merged_afresh(&v);
        assert_eq!(v.rows.len(), 6, "the folder alone until the walk lands");
        v.push_filter('a');
        assert_eq!(row_names(&v), ["A.txt", "a.txt"]);
        v.clear_filter();
        v.apply_flat(&[PathBuf::from("/x/src")], vec![nested("src/new.rs", false)]);
        assert!(row_paths(&v).contains(&"src/new.rs".to_string()) && !row_paths(&v).contains(&"b/a.txt".to_string()));
        assert_merged_afresh(&v);
        v.apply_reread(reread_of(&[("src", vec![nested("src/other.rs", false)])], &[], vec![], &[]), None);
        assert!(row_paths(&v).contains(&"src/other.rs".to_string()) && !row_paths(&v).contains(&"src/new.rs".to_string()));
        assert_merged_afresh(&v);
        v.clear_flat();
        v.push_filter('a');
        v.clear_filter();
        assert_eq!(row_names(&v), ["B", "b", "src", "A.txt", "a.txt", "z.txt"]);
        // Flat again after the folder alone (and its Tree view) was shown.
        v.toggle_open(0);
        v.set_flat(x.clone());
        assert_merged_afresh(&v);
        v.apply_flat(&x, vec![nested("src/last.rs", false)]);
        assert_merged_afresh(&v);
        v.apply_listing(ok_listing("/y", own), None);
        assert!(!v.is_flat());
        v.set_flat(vec![PathBuf::from("/y")]);
        assert_merged_afresh(&v);
    }

    /// `name`s with folders first, as a lister orders them, enough to split.
    fn many_entries() -> Vec<Entry> {
        let mut entries: Vec<Entry> = (0..SPLIT_FILTER * 2 + 7)
            .map(|i| {
                let stem = ["report", "Ábaco", "needle", "x"][i % 4];
                let name = if i % 5_000 == 1 { "needle".to_string() } else { format!("{stem} {i}.txt") };
                let mut e = nested(&format!("{}/{name}", i % 100), i % 7 == 0);
                e.hidden = i % 11 == 0;
                e.system = i % 22 == 0;
                e.size = Some((i as u64 * 7919) % 1000);
                e
            })
            .collect();
        entries.sort_by_cached_key(|e| (!e.is_dir, e.name.to_lowercase()));
        entries
    }

    /// S14: a list long enough to be filtered on several threads gives the same rows.
    #[test]
    fn a_long_list_filters_and_sorts_like_a_short_one() {
        let entries = many_entries();
        let totals = HashMap::new();
        for filter in ["", "needle", "abaco 1", "nothing at all"] {
            for filters in [Filters::default(), Filters::HIDDEN, Filters::ALL] {
                for sort in [Sort::default(), Sort { column: SortColumn::Size, descending: true }, Sort { column: SortColumn::Type, descending: false }] {
                    let kinds: Vec<String> = entries.iter().map(Entry::kind).collect();
                    let mut expected: Vec<usize> = (0..entries.len())
                        .filter(|&i| filters.allows(entries[i].hidden, entries[i].system) && crate::ui::path_popup::word_ranges(&entries[i].name, filter).is_some())
                        .collect();
                    expected.sort_by(|&a, &b| compare(&entries, &totals, &kinds, sort, a, b));
                    expected.sort_by_key(|&i| !crate::ui::path_popup::is_exact(&entries[i].name, filter));
                    assert_eq!(visible_rows(&entries, &totals, filters, filter, sort), expected, "{filter:?} {filters:?} {sort:?}");
                }
            }
        }
    }

    #[test]
    fn what_nested_hidden_folders_hold_is_hidden_however_the_walk_interleaves_them() {
        let found = vec![
            nested("a", true),
            flagged("a/h", true, true, false),
            nested("a/h/one.txt", false),
            flagged("a/s", true, true, true),
            nested("a/s/two.txt", false),
            nested("a/h/deep", true),
            nested("a/plain.txt", false),
            nested("a/h/deep/three.txt", false),
            nested("a/s/in", true),
            nested("a/h/four.txt", false),
            nested("a/s/in/five.txt", false),
            nested("a/.dot/six.txt", false),
            nested("seven.txt", false),
        ];
        let all = flat_entries(&[nested("a", true)], &found, Path::new("/x"));
        let mut told: Vec<(String, bool, bool)> = all.iter().filter(|e| !e.is_dir).map(|e| (e.name.clone(), e.hidden, e.system)).collect();
        told.sort();
        let expected = [
            ("five.txt", true, true),
            ("four.txt", true, false),
            ("one.txt", true, false),
            ("plain.txt", false, false),
            ("six.txt", true, false),
            ("three.txt", true, false),
            ("two.txt", true, true),
        ];
        assert_eq!(told, expected.map(|(n, h, s)| (n.to_string(), h, s)));
    }

    #[test]
    fn a_flattened_view_lists_what_the_subfolders_hold_sorted_with_the_rest() {
        let v = flat_view();
        // Folders first, then by name; each entry once, hidden ones left out.
        assert_eq!(row_paths(&v), ["src", "src/util", "a.txt", "src/util/a.txt", "b.txt", "src/main.rs"]);
        assert!(v.is_flat());
    }

    #[test]
    fn a_flattened_view_counts_every_row_it_lists() {
        let v = flat_view();
        assert_eq!(v.rows.len(), 6);
        assert_eq!(v.folder_count(), 2);
        assert_eq!(v.hidden_count(), 3, ".git and .env above, .cache inside src");
    }

    #[test]
    fn what_a_hidden_folder_holds_is_hidden_with_it() {
        let mut v = loaded_view();
        v.set_flat(vec![PathBuf::from("/x")]);
        v.apply_flat(&[PathBuf::from("/x")], vec![nested(".git", true), nested(".git/objects", true), nested(".git/objects/pack", false), nested("src/main.rs", false)]);
        assert_eq!(row_paths(&v), ["src", "a.txt", "b.txt", "src/main.rs"], "nothing from .git while hidden files are");
        assert_eq!(v.hidden_count(), 4, ".git, .env, and the two inside .git");
        v.toggle_hidden();
        assert!(row_paths(&v).contains(&".git/objects/pack".to_owned()), "Ctrl+H shows them");
    }

    #[test]
    fn what_an_attribute_hidden_or_protected_folder_holds_follows_it_in_the_flat_view() {
        // The folder's own listing holds the folders, as the lister reads them.
        let mut v = View::default();
        let entries = vec![
            entry(".git", true),
            flagged("recovery", true, true, false),
            entry("src", true),
            flagged("system32", true, false, true),
            flagged("volume", true, true, true),
            entry(".env", false),
            entry("a.txt", false),
            entry("b.txt", false),
        ];
        v.apply_listing(ok_listing("/x", entries), None);
        v.set_flat(vec![PathBuf::from("/x")]);
        // And the walk found them again, with what they hold.
        let found = vec![
            flagged("recovery", true, true, false),
            flagged("recovery/notes.txt", false, false, false),
            flagged("src", true, false, false),
            flagged("src/main.rs", false, false, false),
            flagged("system32", true, false, true),
            flagged("system32/driver.sys", false, false, false),
            flagged("volume", true, true, true),
            flagged("volume/tracking.log", false, false, false),
            flagged("a.txt", false, false, false),
        ];
        v.apply_flat(&[PathBuf::from("/x")], found);
        assert_eq!(
            row_paths(&v),
            ["src", "system32", "a.txt", "b.txt", "system32/driver.sys", "src/main.rs"],
            "a system-only folder is no hidden one"
        );
        assert_eq!(v.hidden_count(), 4, ".git and .env above, recovery and what it holds: the protected ones wait");
        v.toggle_hidden();
        assert_eq!(
            row_paths(&v),
            [".git", "recovery", "src", "system32", ".env", "a.txt", "b.txt", "system32/driver.sys", "src/main.rs", "recovery/notes.txt"],
            "Ctrl+H shows the attribute-hidden folder and what it holds, never the protected one"
        );
        assert_eq!(v.hidden_count(), 4, "the protected ones still wait for Show System Files");
        v.set_show_system(true, None);
        assert!(
            row_paths(&v).contains(&"volume/tracking.log".to_owned()),
            "Show System Files lists a protected folder and everything under it: {:?}",
            row_paths(&v)
        );
        assert_eq!(v.hidden_count(), 6);
    }

    #[test]
    fn a_nested_row_names_its_folder_relative_to_the_one_shown() {
        let v = flat_view();
        let parent = |rel: &str| v.relative_parent(&nested(rel, false));
        assert_eq!(parent("a.txt"), None, "the folder's own entries name none");
        assert_eq!(parent("src/main.rs").as_deref(), Some("src"));
        assert_eq!(parent("src/util/a.txt").as_deref(), Some("src > util"));
        assert_eq!(loaded_view().relative_parent(&nested("src/main.rs", false)), None, "only while flattened");
    }

    /// S14: the same folder spelled another way does not list its own entries twice.
    #[test]
    fn a_flattened_folder_listed_under_another_spelling_shows_its_entries_once() {
        let at = |dir: &str| Entry { path: Path::new(dir).join("a.txt"), ..nested("a.txt", false) };
        let mut v = View::default();
        v.apply_listing(ok_listing("/w//x", vec![at("/w//x")]), None);
        v.set_flat(vec![PathBuf::from("/w//x")]);
        v.apply_flat(&[PathBuf::from("/w//x")], vec![at("/w//x")]);
        v.apply_listing(ok_listing("/w/x", vec![at("/w/x")]), None);
        assert_eq!(row_names(&v), ["a.txt"]);
        assert_merged_afresh(&v);
    }

    #[test]
    fn a_new_listing_of_a_folder_that_is_most_of_the_flattened_view_merges_it_whole() {
        let mut v = flat_view();
        let own: Vec<Entry> = (0..=MANY_OWN).map(|i| nested(&format!("f{i:05}.txt"), false)).collect();
        let listing = |entries: Vec<Entry>| Listing { id: 0, path: PathBuf::from("/x"), result: Ok(entries), elapsed: Duration::ZERO };
        v.apply_refresh(listing(own.clone()));
        let before = MERGED.get();
        v.apply_refresh(listing(own[1..].to_vec()));
        assert_eq!(MERGED.get(), before, "at the limit, put in place");
        v.apply_refresh(listing(own.clone()));
        assert_eq!(MERGED.get(), before + 1, "past it, merged whole");
        let fresh = flat_entries(&own, &v.flat_found, &v.current);
        assert_eq!(v.kids.iter().map(|e| &e.path).collect::<Vec<_>>(), fresh.iter().map(|e| &e.path).collect::<Vec<_>>());
    }

    #[test]
    fn a_walk_of_other_roots_is_ignored() {
        let mut v = loaded_view();
        v.set_flat(vec![PathBuf::from("/x")]);
        v.apply_flat(&[PathBuf::from("/elsewhere")], vec![nested("src/main.rs", false)]);
        assert_eq!(row_paths(&v), ["src", "a.txt", "b.txt"]);
    }

    #[test]
    fn turning_the_flattened_view_off_lists_the_folder_alone_again() {
        let mut v = flat_view();
        v.clear_flat();
        assert!(!v.is_flat());
        assert_eq!(row_paths(&v), ["src", "a.txt", "b.txt"]);
        assert_eq!(v.hidden_count(), 2);
    }

    #[test]
    fn another_folder_is_not_flattened_but_a_reload_stays_so() {
        let mut v = flat_view();
        v.apply_refresh(ok_listing("/x", vec![entry("src", true), entry("a.txt", false), entry("b.txt", false)]));
        assert!(v.is_flat());
        assert_eq!(v.rows.len(), 6);
        v.apply_listing(ok_listing("/y", vec![entry("c.txt", false)]), None);
        assert!(!v.is_flat());
        assert_eq!(v.rows.len(), 1);
    }

    #[test]
    fn select_all_in_a_flattened_view_picks_every_row() {
        let mut v = flat_view();
        v.select_all();
        assert_eq!(v.picked_count(), 6);
    }

    #[test]
    fn the_cursor_stays_on_its_entry_when_the_walk_lands() {
        let mut v = loaded_view();
        let b = v.row_of_path(Path::new("/x/b.txt")).unwrap();
        v.select_row(b);
        v.set_flat(vec![PathBuf::from("/x")]);
        v.apply_flat(&[PathBuf::from("/x")], vec![nested("src/main.rs", false), nested("src/a.txt", false)]);
        assert_eq!(v.selected_entry().unwrap().path, Path::new("/x/b.txt"));
    }

    fn row_names(v: &View) -> Vec<&str> {
        v.rows.iter().map(|&i| v.entry(i).name.as_str()).collect()
    }

    /// What a re-read of `folders` (each: its path below `/x` and what it holds now) found.
    fn reread_of(folders: &[(&str, Vec<Entry>)], gone: &[&str], found: Vec<Entry>, walked: &[&str]) -> fs::flat::Reread {
        let at = |rel: &str| if rel.is_empty() { PathBuf::from("/x") } else { PathBuf::from("/x").join(rel) };
        fs::flat::Reread {
            folders: folders.iter().map(|(rel, entries)| (at(rel), entries.clone())).collect(),
            gone: gone.iter().map(|rel| at(rel)).collect(),
            walked: fs::flat::Walk { found, folders: walked.iter().map(|rel| at(rel)).collect() },
            replaced: Vec::new(),
        }
    }

    #[test]
    fn a_reread_shows_a_new_file_and_drops_a_removed_one_in_a_subfolder() {
        let mut v = flat_view();
        v.apply_reread(reread_of(&[("src", vec![nested("src/util", true), nested("src/new.rs", false), nested("src/.cache", false)])], &[], vec![], &[]), None);
        // `main.rs` is gone from src; `util` and what it holds stay.
        assert_eq!(row_paths(&v), ["src", "src/util", "a.txt", "src/util/a.txt", "b.txt", "src/new.rs"]);
        assert!(v.is_flat());
    }

    #[test]
    fn a_reread_of_the_open_folder_replaces_its_own_entries() {
        let mut v = flat_view();
        v.apply_reread(reread_of(&[("", vec![nested("src", true), nested("c.txt", false), nested("a.txt", false)])], &[], vec![], &[]), None);
        // `b.txt` is gone, `c.txt` is new; what src holds is untouched.
        assert_eq!(row_paths(&v), ["src", "src/util", "a.txt", "src/util/a.txt", "c.txt", "src/main.rs"]);
    }

    #[test]
    fn what_a_gone_subfolder_held_leaves_the_listing() {
        let mut v = flat_view();
        v.apply_reread(reread_of(&[("src", vec![nested("src/main.rs", false), nested("src/.cache", false)])], &["src/util"], vec![], &[]), None);
        assert_eq!(row_paths(&v), ["src", "a.txt", "b.txt", "src/main.rs"]);
    }

    #[test]
    fn what_an_unreadable_folder_held_leaves_but_its_own_row_stays() {
        let mut v = flat_view();
        v.apply_reread(reread_of(&[], &["src/util"], vec![], &[]), None);
        assert_eq!(row_paths(&v), ["src", "src/util", "a.txt", "b.txt", "src/main.rs"], "util is still in src, its a.txt is not");
    }

    #[test]
    fn a_reread_brings_in_what_a_new_subfolder_holds() {
        let mut v = flat_view();
        let src = vec![nested("src/fresh", true), nested("src/main.rs", false), nested("src/util", true), nested("src/.cache", false)];
        v.apply_reread(reread_of(&[("src", src)], &[], vec![nested("src/fresh/z.txt", false)], &["src/fresh"]), None);
        assert_eq!(row_paths(&v), ["src/fresh", "src", "src/util", "a.txt", "src/util/a.txt", "b.txt", "src/main.rs", "src/fresh/z.txt"]);
    }

    #[test]
    fn a_reread_keeps_the_cursor_on_its_entry_when_rows_move() {
        let mut v = flat_view();
        let b = v.row_of_path(Path::new("/x/b.txt")).unwrap();
        v.select_row(b);
        v.apply_reread(reread_of(&[("", vec![nested("0.txt", false), nested("src", true), nested("b.txt", false)])], &[], vec![], &[]), None);
        assert_eq!(v.selected_entry().unwrap().path, Path::new("/x/b.txt"));
    }

    #[test]
    fn a_reread_leaves_the_cursor_on_its_row_when_its_entry_is_gone() {
        let mut v = flat_view();
        let main = v.row_of_path(Path::new("/x/src/main.rs")).unwrap();
        v.select_row(main);
        v.apply_reread(reread_of(&[("src", vec![nested("src/util", true)])], &[], vec![], &[]), None);
        assert_eq!(v.selected, Some(v.rows.len() - 1), "the last row, as the row it was on is past the end");
    }

    #[test]
    fn a_reread_lands_on_the_entry_to_select() {
        let mut v = flat_view();
        let src = vec![nested("src/util", true), nested("src/renamed.rs", false), nested("src/.cache", false)];
        v.apply_reread(reread_of(&[("src", src)], &[], vec![], &[]), Some(Path::new("/x/src/renamed.rs")));
        assert_eq!(v.selected_entry().unwrap().path, Path::new("/x/src/renamed.rs"));
    }

    #[test]
    fn a_reread_keeps_the_filter_and_the_picks() {
        let mut v = flat_view();
        v.select_all();
        for c in ".txt".chars() {
            v.push_filter(c);
        }
        let picked = v.picked_count();
        v.apply_reread(reread_of(&[("src", vec![nested("src/util", true), nested("src/new.txt", false)])], &[], vec![], &[]), None);
        assert_eq!(v.filter(), ".txt");
        assert_eq!(row_paths(&v), ["a.txt", "src/util/a.txt", "b.txt", "src/new.txt"]);
        assert_eq!(v.picked_count(), picked, "the same entries picked");
    }

    #[test]
    fn a_reread_clears_the_filter_to_show_the_entry_to_select_in_the_open_folder() {
        let mut v = flat_view();
        v.push_filter('a');
        v.apply_reread(reread_of(&[("", vec![nested("src", true), nested("zed.txt", false)])], &[], vec![], &[]), Some(Path::new("/x/zed.txt")));
        assert_eq!(v.filter(), "");
        assert_eq!(v.selected_entry().unwrap().path, Path::new("/x/zed.txt"));
    }

    #[test]
    fn folder_count_follows_the_rows_shown() {
        let mut v = loaded_view();
        assert_eq!(v.folder_count(), 1, "only src: .git is hidden");
        v.toggle_hidden();
        assert_eq!(v.folder_count(), 2);
        for c in "a.".chars() {
            v.push_filter(c);
        }
        assert_eq!(v.folder_count(), 0, "the filter left only a.txt");
    }

    fn selection_names(v: &View) -> Vec<&str> {
        v.selection().iter().map(|e| e.name.as_str()).collect()
    }

    #[test]
    fn without_picks_the_selection_is_the_cursor_row() {
        let mut v = loaded_view();
        v.select_row(1);
        assert_eq!(selection_names(&v), ["a.txt"]);
        assert_eq!(v.picked_count(), 0);
        assert!(!v.is_picked(1), "the cursor alone is not a pick");
    }

    #[test]
    fn select_all_picks_every_row_shown_and_only_those() {
        let mut v = loaded_view();
        v.select_all();
        assert_eq!(selection_names(&v), ["src", "a.txt", "b.txt"], "hidden entries stay out");
        assert_eq!(v.picked_count(), 3);
        v.drop_picks();
        for c in ".txt".chars() {
            v.push_filter(c);
        }
        v.select_all();
        assert_eq!(selection_names(&v), ["a.txt", "b.txt"], "only what the filter left");
    }

    #[test]
    fn ctrl_click_adds_and_removes_rows_starting_from_the_cursor() {
        let mut v = loaded_view();
        v.select_row(0);
        v.toggle_pick(2);
        assert_eq!(selection_names(&v), ["src", "b.txt"]);
        assert_eq!(v.selected, Some(2), "the cursor follows the click");
        v.toggle_pick(0);
        assert_eq!(selection_names(&v), ["b.txt"]);
        assert_eq!(v.picked_count(), 1);
    }

    #[test]
    fn shift_selects_the_range_from_the_anchor_both_ways() {
        let mut v = loaded_view();
        v.select_row(1);
        v.extend_by(1);
        assert_eq!(selection_names(&v), ["a.txt", "b.txt"]);
        assert_eq!(v.selected, Some(2));
        v.extend_by(isize::MIN);
        assert_eq!(selection_names(&v), ["src", "a.txt"], "the anchor stays on a.txt");
        assert_eq!(v.selected, Some(0));
        v.extend_to(2);
        assert_eq!(selection_names(&v), ["a.txt", "b.txt"]);
        v.extend_by(isize::MAX);
        assert_eq!(v.selected, Some(2), "clamped to the last row");
    }

    #[test]
    fn a_band_picks_every_row_it_touches_both_ways() {
        let mut v = loaded_view();
        v.select_row(0);
        // Row i spans [i, i + 1) in row units.
        v.select_band(1.5, 2.2, false);
        assert_eq!(selection_names(&v), ["a.txt", "b.txt"]);
        assert_eq!(v.selected, Some(2), "the cursor follows the pointer's end");
        v.select_band(2.9, 0.1, false);
        assert_eq!(selection_names(&v), ["src", "a.txt", "b.txt"], "dragged upwards");
        assert_eq!(v.selected, Some(0));
        v.select_band(1.2, 1.4, false);
        assert_eq!(selection_names(&v), ["a.txt"], "a short drag inside one row picks it");
        assert_eq!(v.picked_count(), 1);
        v.select_band(-3.0, 9.0, false);
        assert_eq!(selection_names(&v), ["src", "a.txt", "b.txt"], "clamped to the rows shown");
        assert_eq!(v.selected, Some(2));
        v.extend_to(1);
        assert_eq!(selection_names(&v), ["src", "a.txt"], "Shift+click ranges from where the band started");
    }

    fn five_files() -> View {
        let mut v = View::default();
        let names = ["a.txt", "b.txt", "c.txt", "d.txt", "e.txt"];
        v.apply_listing(ok_listing("/x", names.iter().map(|n| entry(n, false)).collect()), None);
        v
    }

    #[test]
    fn a_shift_band_adds_its_rows_to_the_selection() {
        let mut v = five_files();
        v.select_band(0.5, 1.5, false);
        v.end_band();
        assert_eq!(selection_names(&v), ["a.txt", "b.txt"]);
        v.select_band(3.5, 3.6, true);
        assert_eq!(selection_names(&v), ["a.txt", "b.txt", "d.txt"], "the first frame of the band");
        v.select_band(3.5, 4.5, true);
        assert_eq!(selection_names(&v), ["a.txt", "b.txt", "d.txt", "e.txt"], "growing it keeps the earlier rows");
        v.select_band(3.5, 3.6, true);
        assert_eq!(selection_names(&v), ["a.txt", "b.txt", "d.txt"], "shrinking it lets go of what it no longer touches");
        v.select_band(3.5, 7.0, true);
        v.select_band(6.0, 7.0, true);
        assert_eq!(selection_names(&v), ["a.txt", "b.txt"], "over no row it keeps what was there before it");
        v.end_band();
        v.select_band(2.5, 2.6, false);
        assert_eq!(selection_names(&v), ["c.txt"], "without Shift a band still replaces the selection");
    }

    #[test]
    fn a_shift_band_adds_to_the_cursor_row_when_nothing_is_picked() {
        let mut v = five_files();
        v.select_row(0);
        v.select_band(2.5, 2.6, true);
        assert_eq!(selection_names(&v), ["a.txt", "c.txt"]);
        v.end_band();
        v.unselect();
        v.select_band(4.5, 4.6, true);
        assert_eq!(selection_names(&v), ["e.txt"], "an unselected cursor is not added");
    }

    #[test]
    fn a_shift_band_over_cards_adds_them_to_the_selection() {
        let mut v = five_files();
        v.select_cells(&[0], Some(0), false);
        v.end_band();
        v.select_cells(&[3, 4], Some(4), true);
        assert_eq!(selection_names(&v), ["a.txt", "d.txt", "e.txt"]);
        assert_eq!(v.selected, Some(4));
        v.select_cells(&[], None, true);
        assert_eq!(selection_names(&v), ["a.txt"], "over no card it keeps what was there before it");
    }

    #[test]
    fn a_band_over_no_row_drops_the_picks_and_keeps_the_cursor() {
        let mut v = loaded_view();
        v.select_all();
        v.select_row(1);
        v.select_all();
        v.select_band(3.5, 5.0, false);
        assert_eq!(v.picked_count(), 0, "below the rows");
        assert_eq!(selection_names(&v), ["a.txt"], "like a click below the rows");
        v.select_all();
        v.select_band(-2.0, -0.5, false);
        assert_eq!(v.picked_count(), 0, "above the rows");
        let mut empty = View::default();
        empty.select_band(0.0, 2.0, false);
        assert_eq!(empty.selected, None);
    }

    #[test]
    fn a_plain_move_or_click_goes_back_to_one_row() {
        let mut v = loaded_view();
        v.select_all();
        v.move_selection(Action::Move(1));
        assert_eq!(selection_names(&v), ["a.txt"]);
        v.select_all();
        v.select_row(2);
        assert_eq!(selection_names(&v), ["b.txt"]);
        v.extend_by(-1);
        assert_eq!(selection_names(&v), ["a.txt", "b.txt"], "a new range anchors on the clicked row");
    }

    #[test]
    fn picks_survive_a_refresh_and_reset_in_another_folder() {
        let mut v = loaded_view();
        v.select_row(1);
        v.toggle_pick(2);
        let again = vec![entry("src", true), entry("a.txt", false), entry("b.txt", false), entry("c.txt", false)];
        v.apply_refresh(ok_listing("/x", again));
        assert_eq!(selection_names(&v), ["a.txt", "b.txt"]);
        v.apply_listing(ok_listing("/y", vec![entry("a.txt", false), entry("b.txt", false)]), None);
        assert_eq!(v.picked_count(), 0, "same names, another folder");
        assert_eq!(selection_names(&v), ["a.txt"]);
    }

    #[test]
    fn picked_size_adds_files_and_counted_folders_and_tells_the_uncounted_ones() {
        let mut v = View::default();
        let mut big = entry("big.iso", false);
        big.size = Some(3 << 20);
        let entries = vec![entry("src", true), entry("docs", true), big, entry("a.txt", false), entry("b.txt", false)];
        v.apply_listing(ok_listing("/x", entries), None);
        v.set_totals(p("/x/src"), Totals { folders: 1, files: 2, bytes: 1000, ..Totals::default() });
        let row = |v: &View, name: &str| (0..v.rows.len()).find(|&r| v.entries[v.rows[r]].name == name).unwrap();
        assert_eq!(v.picked_size(), PickedSize { bytes: 0, uncounted: 0 }, "nothing picked");
        for name in ["src", "docs", "big.iso", "a.txt"] {
            let r = row(&v, name);
            v.toggle_pick(r);
        }
        // toggle_pick keeps the cursor row picked too: drop whatever else got in.
        let extra: Vec<usize> = (0..v.rows.len())
            .filter(|&r| v.is_picked(r) && !["src", "docs", "big.iso", "a.txt"].contains(&v.entries[v.rows[r]].name.as_str()))
            .collect();
        for r in extra {
            v.toggle_pick(r);
        }
        assert_eq!(v.picked_count(), 4);
        assert_eq!(v.picked_size(), PickedSize { bytes: 1000 + (3 << 20) + 1, uncounted: 1 });
    }

    #[test]
    fn picks_survive_sort_and_hidden_toggle() {
        let mut v = loaded_view();
        v.select_row(1);
        v.toggle_pick(2);
        v.sort_by(SortColumn::Name);
        let mut got = selection_names(&v);
        got.sort();
        assert_eq!(got, ["a.txt", "b.txt"]);
        v.toggle_hidden();
        v.toggle_hidden();
        assert_eq!(v.picked_count(), 2);
    }

    #[test]
    fn drop_picks_reports_whether_there_were_any() {
        let mut v = loaded_view();
        assert!(!v.drop_picks());
        v.select_all();
        assert!(v.drop_picks());
        assert_eq!(selection_names(&v), ["src"], "back to the cursor row");
    }

    #[test]
    fn hidden_entries_are_filtered_by_default() {
        let v = loaded_view();
        assert_eq!(row_names(&v), ["src", "a.txt", "b.txt"]);
        assert_eq!(v.selected, Some(0));
        assert_eq!(v.hidden_count(), 2);
        assert_eq!(v.current, Path::new("/x"));
        assert_eq!(v.last_elapsed, Some(Duration::from_millis(3)));
    }

    #[test]
    fn toggle_hidden_shows_them_and_keeps_selection_on_same_entry() {
        let mut v = loaded_view();
        v.selected = Some(1); // a.txt
        v.toggle_hidden();
        assert_eq!(row_names(&v), [".git", "src", ".env", "a.txt", "b.txt"]);
        assert_eq!(v.selected_entry().unwrap().name, "a.txt");
        v.toggle_hidden();
        assert_eq!(row_names(&v), ["src", "a.txt", "b.txt"]);
        assert_eq!(v.selected_entry().unwrap().name, "a.txt");
    }

    #[test]
    fn toggle_hidden_requests_scroll_to_kept_selection() {
        let mut v = loaded_view();
        v.scroll = None;
        v.toggle_hidden();
        assert_eq!(
            v.scroll,
            Some(Scroll::Instant),
            "animating here makes rows trickle in"
        );
    }

    #[test]
    fn hiding_the_selected_entry_falls_back_to_first_row() {
        let mut v = loaded_view();
        v.toggle_hidden();
        v.selected = Some(0); // .git
        v.toggle_hidden();
        assert_eq!(v.selected_entry().unwrap().name, "src");
    }

    #[test]
    fn arrows_move_and_clamp_at_both_ends() {
        let mut v = loaded_view();
        v.move_selection(Action::Move(-1));
        assert_eq!(v.selected, Some(0));
        v.move_selection(Action::Move(1));
        assert_eq!(v.selected, Some(1));
        v.move_selection(Action::Move(20));
        assert_eq!(v.selected, Some(2));
        v.move_selection(Action::First);
        assert_eq!(v.selected, Some(0));
        v.move_selection(Action::Last);
        assert_eq!(v.selected, Some(2));
        assert_eq!(v.scroll, Some(Scroll::Smooth));
    }

    fn file(name: &str, size: Option<u64>, secs: Option<u64>) -> Entry {
        Entry {
            size,
            modified: secs.map(|s| std::time::UNIX_EPOCH + Duration::from_secs(s)),
            ..entry(name, false)
        }
    }

    /// Entries arrive sorted like the lister does: folders first, then by name.
    fn sortable_view() -> View {
        let mut v = View::default();
        let mut dir_b = entry("b_dir", true);
        dir_b.modified = Some(std::time::UNIX_EPOCH + Duration::from_secs(5));
        let entries = vec![
            entry("a_dir", true),
            dir_b,
            file("a.txt", Some(30), Some(1)),
            file("b.txt", Some(10), Some(3)),
            file("c.txt", None, None),
            file("d.txt", Some(10), Some(2)),
        ];
        v.apply_listing(ok_listing("/s", entries), None);
        v
    }

    #[test]
    fn visible_rows_sort_and_hide_like_the_list_for_any_entries() {
        let v = sortable_view();
        let size_desc = Sort { column: SortColumn::Size, descending: true };
        let rows = visible_rows(&v.entries, &HashMap::new(), Filters::default(), "", size_desc);
        let names: Vec<&str> = rows.iter().map(|&i| v.entries[i].name.as_str()).collect();
        assert_eq!(names, ["a_dir", "b_dir", "a.txt", "b.txt", "d.txt", "c.txt"]);
        let entries = vec![entry(".git", true), entry("src", true), entry("a.txt", false)];
        assert_eq!(visible_rows(&entries, &HashMap::new(), Filters::default(), "", Sort::default()), [1, 2]);
        assert_eq!(visible_rows(&entries, &HashMap::new(), Filters::HIDDEN, "", Sort::default()), [0, 1, 2]);
    }

    #[test]
    fn a_protected_entry_is_listed_only_with_the_system_files_shown() {
        let entries = vec![
            entry("notes.txt", false),
            entry(".env", false),
            Entry { hidden: true, ..entry("desktop.ini", false) },
            Entry { hidden: true, system: true, ..entry("pagefile.sys", false) },
            Entry { system: true, ..entry("ntuser.dat", false) },
        ];
        let names = |filters: Filters| -> Vec<String> {
            visible_rows(&entries, &HashMap::new(), filters, "", Sort::default()).into_iter().map(|i| entries[i].name.clone()).collect()
        };
        assert_eq!(names(Filters::default()), ["notes.txt", "ntuser.dat"], "the system attribute alone is shown as usual");
        assert_eq!(names(Filters::HIDDEN), ["notes.txt", ".env", "desktop.ini", "ntuser.dat"], "Ctrl+H shows the hidden ones alone");
        assert_eq!(names(Filters::ALL), ["notes.txt", ".env", "desktop.ini", "pagefile.sys", "ntuser.dat"], "and Show System Files the protected ones");
    }

    fn totals(bytes: u64, folders: u64, files: u64) -> Totals {
        Totals { folders, files, bytes, unreadable: 0 }
    }

    #[test]
    fn counted_folders_sort_by_their_totals() {
        let mut v = sortable_view();
        v.totals.insert(p("/x/a_dir"), totals(500, 1, 9));
        v.totals.insert(p("/x/b_dir"), totals(20, 3, 2));
        let by = |column| visible_rows(&v.entries, &v.totals, Filters::default(), "", Sort { column, descending: false });
        let names = |rows: Vec<usize>| -> Vec<String> { rows.iter().map(|&i| v.entries[i].name.clone()).collect() };
        assert_eq!(names(by(SortColumn::Size))[..2], ["b_dir", "a_dir"]);
        assert_eq!(names(by(SortColumn::Folders))[..2], ["a_dir", "b_dir"]);
        assert_eq!(names(by(SortColumn::Files))[..2], ["b_dir", "a_dir"]);
        // Files have no counts: they tie and keep name order.
        assert_eq!(names(by(SortColumn::Files))[2..], ["a.txt", "b.txt", "c.txt", "d.txt"]);
    }

    #[test]
    fn type_sorts_by_kind_then_name() {
        let mut v = View::default();
        let entries = vec![entry("z_dir", true), file("a.txt", None, None), file("b.md", None, None), file("z.md", None, None)];
        v.apply_listing(ok_listing("/t", entries), None);
        v.sort_by(SortColumn::Type);
        assert_eq!(row_names(&v), ["z_dir", "b.md", "z.md", "a.txt"]);
    }

    #[test]
    fn a_new_count_moves_its_row_when_sorted_by_a_count_column_and_keeps_the_selection() {
        let mut v = sortable_view();
        v.sort_by(SortColumn::Size);
        v.sort_by(SortColumn::Size); // descending
        v.selected = Some(0);
        assert_eq!(v.selected_entry().unwrap().name, "a_dir");
        v.set_totals(p("/x/b_dir"), totals(100, 0, 1));
        assert_eq!(row_names(&v)[..2], ["b_dir", "a_dir"]);
        assert_eq!(v.selected_entry().unwrap().name, "a_dir", "selection follows the entry");
        assert_eq!(v.totals.get(&p("/x/b_dir")), Some(&totals(100, 0, 1)));
    }

    #[test]
    fn totals_survive_a_refresh_but_not_another_folder() {
        let mut v = sortable_view();
        v.set_totals(p("/x/a_dir"), totals(1, 0, 1));
        let again = v.entries.clone();
        v.apply_refresh(ok_listing("/s", again.clone()));
        assert!(v.totals.contains_key(&p("/x/a_dir")));
        v.apply_listing(ok_listing("/s", again.clone()), None);
        assert!(v.totals.contains_key(&p("/x/a_dir")), "reloading the same folder keeps them");
        v.apply_listing(ok_listing("/other", again), None);
        assert!(v.totals.is_empty());
    }

    #[test]
    fn default_sort_is_name_ascending() {
        let v = sortable_view();
        assert_eq!(v.sort, Sort { column: SortColumn::Name, descending: false });
        assert_eq!(row_names(&v), ["a_dir", "b_dir", "a.txt", "b.txt", "c.txt", "d.txt"]);
    }

    #[test]
    fn clicking_name_again_reverses_but_folders_stay_on_top() {
        let mut v = sortable_view();
        v.sort_by(SortColumn::Name);
        assert_eq!(v.sort, Sort { column: SortColumn::Name, descending: true });
        assert_eq!(row_names(&v), ["b_dir", "a_dir", "d.txt", "c.txt", "b.txt", "a.txt"]);
        v.sort_by(SortColumn::Name);
        assert_eq!(row_names(&v), ["a_dir", "b_dir", "a.txt", "b.txt", "c.txt", "d.txt"]);
    }

    #[test]
    fn size_sorts_ascending_then_descending_ties_by_name() {
        let mut v = sortable_view();
        v.sort_by(SortColumn::Size);
        assert_eq!(v.sort, Sort { column: SortColumn::Size, descending: false });
        // Unknown size first; equal sizes (b, d) keep name order.
        assert_eq!(row_names(&v), ["a_dir", "b_dir", "c.txt", "b.txt", "d.txt", "a.txt"]);
        v.sort_by(SortColumn::Size);
        assert_eq!(row_names(&v), ["a_dir", "b_dir", "a.txt", "b.txt", "d.txt", "c.txt"]);
    }

    #[test]
    fn modified_sorts_folders_among_themselves() {
        let mut v = sortable_view();
        v.sort_by(SortColumn::Modified);
        assert_eq!(row_names(&v), ["a_dir", "b_dir", "c.txt", "a.txt", "d.txt", "b.txt"]);
        v.sort_by(SortColumn::Modified);
        assert_eq!(row_names(&v), ["b_dir", "a_dir", "b.txt", "d.txt", "a.txt", "c.txt"]);
    }

    #[test]
    fn switching_column_starts_ascending() {
        let mut v = sortable_view();
        v.sort_by(SortColumn::Size);
        v.sort_by(SortColumn::Size);
        v.sort_by(SortColumn::Modified);
        assert_eq!(v.sort, Sort { column: SortColumn::Modified, descending: false });
    }

    #[test]
    fn sorting_keeps_selection_on_same_entry_and_scrolls_to_it() {
        let mut v = sortable_view();
        v.selected = Some(2); // a.txt
        v.scroll = None;
        v.sort_by(SortColumn::Size);
        assert_eq!(v.selected_entry().unwrap().name, "a.txt");
        assert_eq!(v.selected, Some(5));
        assert_eq!(v.scroll, Some(Scroll::Instant));
    }

    #[test]
    fn sort_survives_new_listing_and_hidden_toggle() {
        let mut v = sortable_view();
        v.sort_by(SortColumn::Size);
        v.sort_by(SortColumn::Size);
        v.apply_listing(
            ok_listing("/t", vec![file("x", Some(1), None), file("y", Some(2), None)]),
            None,
        );
        assert_eq!(row_names(&v), ["y", "x"]);
        v.toggle_hidden();
        assert_eq!(row_names(&v), ["y", "x"]);
    }

    fn search_view() -> View {
        let entries = vec![
            entry(".docker", true),
            entry("Desktop", true),
            entry("Documents", true),
            entry("downloads", true),
            entry("notes.txt", false),
        ];
        let mut v = View::default();
        v.apply_listing(ok_listing("/home/u", entries), None);
        v
    }

    fn type_str(v: &mut View, text: &str) {
        for c in text.chars() {
            v.push_filter(c);
        }
    }

    #[test]
    fn typing_filters_by_case_insensitive_contains_and_selects_the_first_match() {
        let mut v = search_view();
        v.selected = Some(3); // notes.txt
        type_str(&mut v, "Do");
        assert_eq!(v.filter(), "Do");
        assert_eq!(row_names(&v), ["Documents", "downloads"], "hidden .docker stays out");
        assert_eq!(v.selected_entry().unwrap().name, "Documents");
        assert_eq!(v.scroll, Some(Scroll::Instant));
        type_str(&mut v, "w");
        assert_eq!(row_names(&v), ["downloads"]);
        // Contains, not only prefix: "top" is inside "Desktop".
        v.clear_filter();
        type_str(&mut v, "TOP");
        assert_eq!(row_names(&v), ["Desktop"]);
    }

    #[test]
    fn an_exact_name_comes_first_and_partial_matches_keep_the_sort() {
        let mut v = View { sort: Sort { column: SortColumn::Name, descending: true }, ..View::default() };
        let entries = vec![entry("f6", true), entry("f6-config", true), entry("verify-f6", true), entry("f6.png", false)];
        v.apply_listing(ok_listing("/p", entries), None);
        type_str(&mut v, "F6");
        assert_eq!(row_names(&v), ["f6", "verify-f6", "f6-config", "f6.png"]);
        assert_eq!(v.selected_entry().unwrap().name, "f6", "the exact match is selected");
        type_str(&mut v, " -");
        assert_eq!(row_names(&v), ["verify-f6", "f6-config"], "no exact match: just the sort");
        v.clear_filter();
        assert_eq!(row_names(&v), ["verify-f6", "f6-config", "f6", "f6.png"], "no filter: just the sort");
    }

    #[test]
    fn a_space_after_other_characters_starts_another_word() {
        let mut v = View::default();
        let entries = vec![entry("my doc.txt", false), entry("mydoc.txt", false), entry("yd.txt", false)];
        v.apply_listing(ok_listing("/s", entries), None);
        type_str(&mut v, "my d");
        assert_eq!(v.filter(), "my d", "the space is kept in what was typed");
        assert_eq!(row_names(&v), ["my doc.txt", "mydoc.txt"]);
    }

    #[test]
    fn the_filter_finds_every_word_in_any_order_and_keeps_the_sort() {
        let mut v = View::default();
        let entries = vec![
            entry("Slides de contenido", true),
            entry("contenido", true),
            entry("slides.pdf", false),
            entry("Contenido de slides.txt", false),
        ];
        v.apply_listing(ok_listing("/s", entries), None);
        type_str(&mut v, "slides contenido");
        assert_eq!(row_names(&v), ["Slides de contenido", "Contenido de slides.txt"]);
        assert_eq!(v.selected_entry().unwrap().name, "Slides de contenido");
        v.clear_filter();
        type_str(&mut v, "CONTENIDO  slides");
        assert_eq!(row_names(&v), ["Slides de contenido", "Contenido de slides.txt"], "any order, case, extra spaces");
        v.clear_filter();
        // "Slides de contenido" holds "de" twice (sli-de-s, de), not three times.
        type_str(&mut v, "de de de");
        assert_eq!(row_names(&v), Vec::<&str>::new(), "a repeated word needs its own letters");
    }

    #[test]
    fn no_match_empties_the_list_and_the_selection() {
        let mut v = search_view();
        type_str(&mut v, "zzz");
        assert_eq!(row_names(&v), Vec::<&str>::new());
        assert_eq!(v.selected, None);
        assert!(v.selected_entry().is_none());
        assert_eq!(v.entries.len(), 5, "entries are filtered, never dropped");
    }

    #[test]
    fn backspace_erases_one_character_and_reports_when_there_was_none() {
        let mut v = search_view();
        type_str(&mut v, "dow");
        assert!(v.pop_filter());
        assert_eq!(v.filter(), "do");
        assert_eq!(row_names(&v), ["Documents", "downloads"]);
        assert!(v.pop_filter());
        assert!(v.pop_filter());
        assert_eq!(v.filter(), "");
        assert_eq!(row_names(&v), ["Desktop", "Documents", "downloads", "notes.txt"]);
        assert!(!v.pop_filter(), "empty filter: Backspace goes up instead");
    }

    #[test]
    fn clearing_the_filter_keeps_the_selected_entry() {
        let mut v = search_view();
        type_str(&mut v, "load");
        assert!(v.clear_filter());
        assert_eq!(v.filter(), "");
        assert_eq!(row_names(&v), ["Desktop", "Documents", "downloads", "notes.txt"]);
        assert_eq!(v.selected_entry().unwrap().name, "downloads");
        assert_eq!(v.scroll, Some(Scroll::Instant));
        assert!(!v.clear_filter(), "nothing to clear");
    }

    #[test]
    fn hidden_rows_are_not_matched_until_shown_and_the_filter_survives_ctrl_h() {
        let mut v = search_view();
        type_str(&mut v, ".d");
        assert_eq!(row_names(&v), Vec::<&str>::new());
        v.toggle_hidden();
        assert_eq!(v.filter(), ".d");
        assert_eq!(row_names(&v), [".docker"]);
    }

    #[test]
    fn changing_folder_clears_the_filter() {
        let mut v = search_view();
        type_str(&mut v, "do");
        v.apply_listing(ok_listing("/y", vec![entry("notes", true), entry("a", false)]), None);
        assert_eq!(v.filter(), "");
        assert_eq!(row_names(&v), ["notes", "a"]);
    }

    #[test]
    fn reloading_the_same_folder_keeps_the_filter_unless_it_hides_the_entry_to_select() {
        let mut v = search_view();
        type_str(&mut v, "do");
        let mut entries: Vec<Entry> = v.entries.clone();
        entries.push(entry("docs", true));
        v.apply_listing(ok_listing("/home/u", entries.clone()), None);
        assert_eq!(v.filter(), "do");
        v.apply_listing(ok_listing("/home/u", entries.clone()), Some("docs"));
        assert_eq!(v.filter(), "do");
        assert_eq!(v.selected_entry().unwrap().name, "docs");
        // A new folder or a renamed entry that does not match must still show up.
        entries.push(entry("New Folder", true));
        v.apply_listing(ok_listing("/home/u", entries), Some("New Folder"));
        assert_eq!(v.filter(), "");
        assert_eq!(v.selected_entry().unwrap().name, "New Folder");
    }

    fn p(path: &str) -> PathBuf {
        PathBuf::from(path)
    }

    /// Simulates the app: a successful listing moving from `from` to `to`.
    fn go(h: &mut History, kind: NavKind, from: &str, to: &str) {
        h.settle(kind, Path::new(from), Some(Path::new(to)));
    }

    #[test]
    fn new_navigation_records_back_and_clears_forward() {
        let mut h = History::default();
        go(&mut h, NavKind::New, "/a", "/b");
        go(&mut h, NavKind::New, "/b", "/c");
        assert_eq!(h.back_target(), Some(&p("/b")));
        go(&mut h, NavKind::Back, "/c", "/b");
        assert_eq!(h.forward_target(), Some(&p("/c")));
        go(&mut h, NavKind::New, "/b", "/d");
        assert_eq!(h.forward_target(), None);
        assert_eq!(h.back_target(), Some(&p("/b")));
    }

    #[test]
    fn back_and_forward_walk_like_a_browser() {
        let mut h = History::default();
        go(&mut h, NavKind::New, "/a", "/b");
        go(&mut h, NavKind::New, "/b", "/c");
        go(&mut h, NavKind::Back, "/c", "/b");
        go(&mut h, NavKind::Back, "/b", "/a");
        assert_eq!(h.back_target(), None);
        assert_eq!(h.forward_target(), Some(&p("/b")));
        go(&mut h, NavKind::Forward, "/a", "/b");
        go(&mut h, NavKind::Forward, "/b", "/c");
        assert_eq!(h.forward_target(), None);
        assert_eq!(h.back_target(), Some(&p("/b")));
    }

    #[test]
    fn failed_or_same_folder_listings_are_not_recorded() {
        let mut h = History::default();
        h.settle(NavKind::New, Path::new("/a"), None);
        go(&mut h, NavKind::New, "/a", "/a"); // startup or reload
        assert_eq!(h.back_target(), None);
        assert_eq!(h.forward_target(), None);
    }

    #[test]
    fn a_vanished_folder_is_dropped_so_back_goes_further() {
        let mut h = History::default();
        go(&mut h, NavKind::New, "/a", "/gone");
        go(&mut h, NavKind::New, "/gone", "/c");
        h.settle(NavKind::Back, Path::new("/c"), None);
        assert_eq!(h.back_target(), Some(&p("/a")));
        assert_eq!(h.forward_target(), None);
    }

    #[test]
    fn came_from_names_the_child_only_when_going_up() {
        assert_eq!(came_from(Path::new("/usr/bin"), Path::new("/usr")).as_deref(), Some("bin"));
        assert_eq!(came_from(Path::new("/usr/bin"), Path::new("/home")), None);
        assert_eq!(came_from(Path::new("/usr"), Path::new("/usr/bin")), None);
    }

    #[test]
    fn after_removal_the_row_below_is_selected() {
        let mut v = loaded_view(); // src, a.txt, b.txt
        v.selected = Some(1);
        assert_eq!(v.path_after_removal().as_deref(), Some(Path::new("/x/b.txt")));
        v.selected = Some(0);
        assert_eq!(v.path_after_removal().as_deref(), Some(Path::new("/x/a.txt")));
    }

    #[test]
    fn after_removing_several_rows_the_first_row_left_below_them_is_selected() {
        let mut v = loaded_view(); // src, a.txt, b.txt
        v.select_row(0);
        v.toggle_pick(1);
        assert_eq!(v.path_after_removal().as_deref(), Some(Path::new("/x/b.txt")));
        v.select_row(1);
        v.extend_by(1);
        assert_eq!(v.path_after_removal().as_deref(), Some(Path::new("/x/src")), "none below: the nearest above");
        v.select_all();
        assert_eq!(v.path_after_removal(), None);
    }

    #[test]
    fn after_removing_the_last_row_the_row_above_is_selected() {
        let mut v = loaded_view();
        v.selected = Some(2);
        assert_eq!(v.path_after_removal().as_deref(), Some(Path::new("/x/a.txt")));
        let mut single = View::default();
        single.apply_listing(ok_listing("/one", vec![entry("only", false)]), None);
        assert_eq!(single.path_after_removal(), None);
    }

    #[test]
    fn empty_folder_has_no_selection() {
        let mut v = View::default();
        v.apply_listing(ok_listing("/empty", vec![]), None);
        v.move_selection(Action::Move(1));
        assert_eq!(v.selected, None);
        assert!(v.selected_entry().is_none());
    }

    #[test]
    fn going_up_reselects_the_folder_we_came_from() {
        let mut v = View::default();
        let entries = vec![entry("a", true), entry("b", true), entry("c", true)];
        v.apply_listing(ok_listing("/x", entries), Some("b"));
        assert_eq!(v.selected_entry().unwrap().name, "b");
    }

    #[test]
    fn a_refresh_keeps_the_selected_entry_when_rows_shift() {
        let mut v = loaded_view(); // src, a.txt, b.txt
        v.selected = Some(2); // b.txt
        v.scroll = None;
        v.apply_refresh(ok_listing(
            "/x",
            vec![entry("src", true), entry("0.txt", false), entry("a.txt", false), entry("b.txt", false)],
        ));
        assert_eq!(row_names(&v), ["src", "0.txt", "a.txt", "b.txt"]);
        assert_eq!(v.selected_entry().unwrap().name, "b.txt");
        assert_eq!(v.scroll, None, "a refresh does not move the view");
    }

    #[test]
    fn when_the_selected_entry_vanishes_the_selection_stays_on_its_row() {
        let mut v = loaded_view(); // src, a.txt, b.txt
        v.selected = Some(1); // a.txt
        v.apply_refresh(ok_listing("/x", vec![entry("src", true), entry("b.txt", false)]));
        assert_eq!(v.selected_entry().unwrap().name, "b.txt");
        v.apply_refresh(ok_listing("/x", vec![entry("src", true)]));
        assert_eq!(v.selected_entry().unwrap().name, "src", "clamped to the last row");
        v.apply_refresh(ok_listing("/x", vec![]));
        assert_eq!(v.selected, None);
    }

    #[test]
    fn a_refresh_keeps_sort_hidden_filter_text_filter_and_error() {
        let mut v = sortable_view();
        v.sort_by(SortColumn::Size);
        v.sort_by(SortColumn::Size); // descending
        v.push_filter('t');
        v.error = Some("Cannot copy x".into());
        v.apply_refresh(ok_listing(
            "/s",
            vec![
                entry("a_dir", true),
                file(".h", Some(99), None),
                file("b.txt", Some(10), Some(3)),
                file("e.txt", Some(50), None),
            ],
        ));
        assert_eq!(row_names(&v), ["e.txt", "b.txt"], "size descending, hidden and \"t\" filtered");
        assert_eq!(v.filter(), "t");
        assert_eq!(v.error.as_deref(), Some("Cannot copy x"));
        assert_eq!(v.last_elapsed, Some(Duration::from_millis(3)));
    }

    #[test]
    fn a_failed_refresh_keeps_the_list_and_shows_why() {
        let mut v = loaded_view();
        v.apply_refresh(Listing {
            id: 2,
            path: PathBuf::from("/x"),
            result: Err(ListError::NotFound(PathBuf::from("/x"))),
            elapsed: Duration::ZERO,
        });
        assert_eq!(row_names(&v), ["src", "a.txt", "b.txt"]);
        assert_eq!(v.error.as_deref(), Some("Path does not exist: /x"));
    }

    #[test]
    fn refresh_timer_fires_once_after_the_first_change() {
        let mut t = RefreshTimer::default();
        let t0 = Instant::now();
        assert_eq!(t.take_due(t0), None);
        assert_eq!(t.wait(t0), None);
        t.note_news(t0, News::All);
        t.note_news(t0 + Duration::from_millis(150), News::All); // does not postpone
        assert_eq!(t.wait(t0 + Duration::from_millis(50)), Some(REFRESH_DELAY - Duration::from_millis(50)));
        assert_eq!(t.take_due(t0 + Duration::from_millis(199)), None);
        assert_eq!(t.take_due(t0 + REFRESH_DELAY), Some(News::All));
        assert_eq!(t.take_due(t0 + REFRESH_DELAY * 2), None, "fires once");
        assert_eq!(t.wait(t0 + REFRESH_DELAY * 2), None);
    }

    fn folders_news(names: &[&str]) -> News {
        in_folders(names.iter().map(PathBuf::from))
    }

    #[test]
    fn refresh_timer_gathers_the_folders_that_changed() {
        let mut t = RefreshTimer::default();
        let t0 = Instant::now();
        t.note_news(t0, folders_news(&["/x/a"]));
        t.note_news(t0 + Duration::from_millis(50), folders_news(&["/x/b", "/x/a"]));
        assert_eq!(t.take_due(t0 + REFRESH_DELAY), Some(folders_news(&["/x/a", "/x/b"])));
        assert_eq!(t.take_due(t0 + REFRESH_DELAY), None, "and starts afresh");
    }

    #[test]
    fn refresh_timer_news_of_everything_win_over_folders() {
        let mut t = RefreshTimer::default();
        let t0 = Instant::now();
        t.note_news(t0, folders_news(&["/x/a"]));
        t.note_news(t0, News::All);
        t.note_news(t0, folders_news(&["/x/b"]));
        assert_eq!(t.take_due(t0 + REFRESH_DELAY), Some(News::All));
    }

    #[test]
    fn refresh_timer_news_of_too_many_folders_become_news_of_everything() {
        let many = |range: std::ops::Range<usize>| in_folders(range.map(|i| PathBuf::from(format!("/x/d{i}"))));
        let (mut t, t0) = (RefreshTimer::default(), Instant::now());
        t.note_news(t0, many(0..fs::watch::NEWS_LIMIT));
        assert_eq!(t.take_due(t0 + REFRESH_DELAY), Some(many(0..fs::watch::NEWS_LIMIT)), "the limit itself is still folders");
        t.note_news(t0, many(0..fs::watch::NEWS_LIMIT));
        t.note_news(t0, many(fs::watch::NEWS_LIMIT..fs::watch::NEWS_LIMIT + 1));
        assert_eq!(t.take_due(t0 + REFRESH_DELAY), Some(News::All), "gathered past it");
        t.note_news(t0, many(0..fs::watch::NEWS_LIMIT + 1));
        assert_eq!(t.take_due(t0 + REFRESH_DELAY), Some(News::All), "or noted past it");
    }

    #[test]
    fn refresh_timer_shows_lumens_own_news_without_the_delay() {
        let mut t = RefreshTimer::default();
        let t0 = Instant::now();
        t.note_news(t0, folders_news(&["/x/a"]));
        t.note_now(t0 + Duration::from_millis(10), folders_news(&["/x/b"]));
        assert_eq!(t.take_due(t0 + Duration::from_millis(10)), Some(folders_news(&["/x/a", "/x/b"])), "together, at once");
        t.note_now(t0, folders_news(&["/x/c"]));
        assert_eq!(t.wait(t0), Some(Duration::ZERO));
    }

    /// `due` with these drive letters (`None`: not looked up); counts the lookups.
    fn due_with(clock: &mut DiskClock, read: Option<Instant>, now: Instant, mask: Option<u32>, lookups: &std::cell::Cell<u32>) -> bool {
        clock.due(read, now, || {
            lookups.set(lookups.get() + 1);
            mask
        })
    }

    #[test]
    fn the_disks_are_read_at_once_the_first_time_and_then_every_five_seconds() {
        let (mut clock, t0, lookups) = (DiskClock::default(), Instant::now(), std::cell::Cell::new(0));
        let at = |secs: f64| t0 + Duration::from_secs_f64(secs);
        assert!(due_with(&mut clock, None, t0, Some(0b11), &lookups), "never read");
        assert!(!due_with(&mut clock, Some(t0), at(1.0), Some(0b11), &lookups));
        assert!(!due_with(&mut clock, Some(t0), at(4.9), Some(0b11), &lookups), "same drives, free space can wait");
        assert!(due_with(&mut clock, Some(t0), at(5.0), Some(0b11), &lookups), "free space moves");
    }

    #[test]
    fn a_drive_plugged_in_or_ejected_is_read_without_waiting_for_the_five_seconds() {
        let (mut clock, t0, lookups) = (DiskClock::default(), Instant::now(), std::cell::Cell::new(0));
        let at = |secs: f64| t0 + Duration::from_secs_f64(secs);
        assert!(due_with(&mut clock, None, t0, Some(0b0100), &lookups));
        assert!(!due_with(&mut clock, Some(t0), at(0.6), Some(0b0100), &lookups), "nothing changed");
        assert!(due_with(&mut clock, Some(t0), at(1.2), Some(0b1100), &lookups), "D: plugged in");
        assert!(!due_with(&mut clock, Some(at(1.2)), at(1.8), Some(0b1100), &lookups), "and noticed once");
        assert!(due_with(&mut clock, Some(at(1.2)), at(2.4), Some(0b0100), &lookups), "D: ejected");
    }

    #[test]
    fn the_first_look_at_the_drive_letters_is_no_change() {
        let (mut clock, t0, lookups) = (DiskClock::default(), Instant::now(), std::cell::Cell::new(0));
        // Read a moment ago by someone else (Refresh): the first mask seen is only remembered.
        assert!(!due_with(&mut clock, Some(t0), t0, Some(0b11), &lookups));
        assert!(due_with(&mut clock, Some(t0), t0 + Duration::from_millis(600), Some(0b111), &lookups));
    }

    #[test]
    fn the_drive_letters_are_looked_at_twice_a_second_not_every_frame() {
        let (mut clock, t0, lookups) = (DiskClock::default(), Instant::now(), std::cell::Cell::new(0));
        for ms in [0, 16, 100, 499] {
            due_with(&mut clock, Some(t0), t0 + Duration::from_millis(ms), Some(0b11), &lookups);
        }
        assert_eq!(lookups.get(), 1, "once in the first half second");
        due_with(&mut clock, Some(t0), t0 + Duration::from_millis(500), Some(0b11), &lookups);
        assert_eq!(lookups.get(), 2);
    }

    #[test]
    fn without_drive_letters_only_the_five_seconds_count() {
        let (mut clock, t0, lookups) = (DiskClock::default(), Instant::now(), std::cell::Cell::new(0));
        assert!(!due_with(&mut clock, Some(t0), t0 + Duration::from_secs(1), None, &lookups));
        assert!(!due_with(&mut clock, Some(t0), t0 + Duration::from_secs(4), None, &lookups));
        assert!(due_with(&mut clock, Some(t0), t0 + Duration::from_secs(5), None, &lookups));
    }

    #[test]
    fn a_refresh_is_not_a_history_step_even_when_it_fails() {
        let mut h = History::default();
        go(&mut h, NavKind::New, "/a", "/b");
        go(&mut h, NavKind::Refresh, "/b", "/b");
        h.settle(NavKind::Refresh, Path::new("/b"), None);
        assert_eq!(h.back_target(), Some(&p("/a")));
        assert_eq!(h.forward_target(), None);
    }

    #[test]
    fn failed_listing_keeps_previous_folder_and_shows_error() {
        let mut v = loaded_view();
        v.apply_listing(
            Listing {
                id: 2,
                path: PathBuf::from("/root"),
                result: Err(ListError::PermissionDenied(PathBuf::from("/root"))),
                elapsed: Duration::ZERO,
            },
            None,
        );
        assert_eq!(v.current, Path::new("/x"));
        assert_eq!(row_names(&v), ["src", "a.txt", "b.txt"]);
        assert_eq!(v.error.as_deref(), Some("Permission denied: /root"));
        // The next successful listing clears the error.
        v.apply_listing(ok_listing("/y", vec![entry("z", false)]), None);
        assert_eq!(v.error, None);
        assert_eq!(v.current, Path::new("/y"));
    }

    /// What the folder `parent` holds, as the reader of an unfolded folder delivers it.
    fn inside(parent: &str, items: &[(&str, bool)]) -> Listing {
        let mut entries: Vec<Entry> = items
            .iter()
            .map(|&(name, is_dir)| Entry { path: p(parent).join(name), ..entry(name, is_dir) })
            .collect();
        fs::lister::sort_entries(&mut entries);
        ok_listing(parent, entries)
    }

    /// `/x` (src, a.txt, b.txt shown) with `src` unfolded and read: deep/, main.rs, .hidden.
    fn unfolded_view() -> View {
        let mut v = loaded_view();
        v.toggle_open(0);
        v.apply_kids(inside("/x/src", &[("main.rs", false), ("deep", true), (".hidden", false)]));
        v
    }

    #[test]
    fn removing_an_unfolded_child_folder_lands_after_what_it_held() {
        let mut v = unfolded_view(); // src, deep, main.rs, a.txt, b.txt
        v.toggle_open(1);
        v.apply_kids(inside("/x/src/deep", &[("c1", false)]));
        v.select_row(1);
        assert_eq!(v.path_after_removal(), Some(p("/x/src/main.rs")), "not deep/c1, which goes with it");
    }

    #[test]
    fn a_band_over_cards_picks_those_cards_and_over_none_drops_the_picks() {
        let mut v = loaded_view(); // src, a.txt, b.txt
        v.select_cells(&[0, 2, 9], Some(2), false);
        assert_eq!(v.picked_count(), 2, "a cell past the rows is ignored");
        assert!(v.is_picked(0) && v.is_picked(2) && !v.is_picked(1));
        assert_eq!(v.selected, Some(2));
        v.select_cells(&[], None, false);
        assert_eq!(v.picked_count(), 0, "a band over no card drops the picks");
        assert_eq!(v.selected, Some(2), "the cursor stays");
    }

    #[test]
    fn ctrl_a_in_the_tree_picks_what_the_cursors_folder_holds() {
        let mut v = unfolded_view(); // src, deep, main.rs, a.txt, b.txt
        v.select_row(2); // src/main.rs
        v.select_all();
        let picked: Vec<usize> = (0..v.rows.len()).filter(|&r| v.is_picked(r)).collect();
        assert_eq!(picked, [1, 2], "src's deep and main.rs, nothing of the top level");
        v.select_row(3); // a.txt, top level
        v.select_all();
        let picked: Vec<usize> = (0..v.rows.len()).filter(|&r| v.is_picked(r)).collect();
        assert_eq!(picked, [0, 3, 4], "the top level, not the unfolded children");
        let mut flat = loaded_view();
        flat.select_all();
        assert_eq!(flat.picked_count(), flat.rows.len(), "without unfolded folders: every row, as before");
    }

    #[test]
    fn a_click_on_the_empty_space_unselects_but_keeps_the_cursor_and_an_arrow_selects_again() {
        let mut v = loaded_view(); // src, a.txt, b.txt
        v.select_row(1);
        v.toggle_pick(2);
        v.unselect();
        assert_eq!(v.picked_count(), 0);
        assert!(v.selection().is_empty() && v.selected_entry().is_none(), "nothing is selected");
        assert_eq!(v.selected, Some(2), "the cursor stays where it was, outlined");
        assert!(!v.is_highlighted(2) && v.is_outlined(2));
        v.move_selection(Action::Move(1));
        assert_eq!(v.selected_entry().map(|e| e.name.as_str()), Some("b.txt"), "Down from the last row keeps it, selected again");
        assert!(v.is_highlighted(2) && !v.is_outlined(2));
        v.unselect();
        v.select_row(0);
        assert!(v.is_highlighted(0), "a click selects as usual");
    }

    #[test]
    fn a_ctrl_click_after_unselecting_picks_only_the_clicked_row() {
        let mut v = loaded_view(); // src, a.txt, b.txt
        v.select_row(1);
        v.unselect();
        v.toggle_pick(2);
        let paths: Vec<&Path> = v.selection().iter().map(|e| e.path.as_path()).collect();
        assert_eq!(paths, [Path::new("/x/b.txt")], "not the outlined a.txt, which nobody picked");
        assert!(!v.is_highlighted(1));
    }

    #[test]
    fn with_nothing_selected_delete_rename_and_enter_do_nothing() {
        let (ctx, mut app, dir) = app_in("app-unselected");
        app.tab.view.select_row(1);
        app.tab.view.unselect();
        for action in [Action::Trash, Action::DeleteForever, Action::Rename, Action::Copy] {
            app.handle_action(&ctx, action);
        }
        assert!(app.dialog.is_none() && app.rename.is_none() && app.clipboard.is_none());
        app.handle_action(&ctx, Action::Activate);
        assert_eq!(app.tab.view.current, dir, "Enter enters nothing");
    }

    #[test]
    fn escape_with_nothing_else_to_undo_unselects_and_keeps_the_cursor() {
        let (ctx, mut app, dir) = app_in("app-escape-unselect");
        app.tab.view.select_row(1);
        let cursor = app.tab.view.selected;
        app.handle_action(&ctx, Action::Cancel);
        assert!(app.tab.view.selected_entry().is_none() && app.tab.view.selection().is_empty());
        assert!(app.tab.view.is_outlined(1), "the cursor keeps its place, outlined");
        app.handle_action(&ctx, Action::Trash);
        assert!(app.dialog.is_none(), "Delete acts on nothing");
        app.handle_action(&ctx, Action::Move(1));
        assert_eq!(app.tab.view.selected, cursor.map(|row| row + 1), "an arrow selects again from the cursor");
        assert!(app.tab.view.selected_entry().is_some());
        assert_eq!(app.tab.view.current, dir);
    }

    #[test]
    fn escape_drops_a_filter_picks_a_copy_and_a_cut_before_it_unselects() {
        let (ctx, mut app, dir) = app_in("app-escape-unselect-last");
        app.tab.view.select_row(1);
        app.handle_action(&ctx, Action::TypeChar('b'));
        app.handle_action(&ctx, Action::Cancel);
        assert_eq!(app.tab.view.filter(), "");
        assert!(app.tab.view.selected_entry().is_some(), "clearing the filter keeps the selection");
        app.tab.view.select_row(1);
        app.tab.view.toggle_pick(2);
        app.handle_action(&ctx, Action::Cancel);
        assert_eq!(app.tab.view.picked_count(), 0);
        assert!(app.tab.view.selected_entry().is_some(), "dropping the picks keeps the cursor selected");
        app.clipboard = Some(Clip { paths: vec![dir.join("a.txt")], mode: Mode::Move });
        app.handle_action(&ctx, Action::Cancel);
        assert!(app.clipboard.is_none());
        assert!(app.tab.view.selected_entry().is_some(), "forgetting the cut keeps the selection");
        app.handle_action(&ctx, Action::Cancel);
        assert!(app.tab.view.selected_entry().is_none(), "then Escape unselects");
    }

    fn depths(v: &View) -> Vec<usize> {
        (0..v.rows.len()).map(|row| v.depth(row)).collect()
    }

    #[test]
    fn unfolding_a_folder_shows_what_it_holds_under_it_one_step_deeper() {
        let mut v = loaded_view();
        v.toggle_open(0);
        assert!(v.is_open(0) && v.tree.is_open(Path::new("/x/src")));
        assert_eq!(row_names(&v), ["src", "a.txt", "b.txt"], "nothing under it while it is read");
        assert_eq!(v.tree.take_wanted(), [p("/x/src")], "and its read is due");
        v.apply_kids(inside("/x/src", &[("main.rs", false), ("deep", true), (".hidden", false)]));
        assert_eq!(row_names(&v), ["src", "deep", "main.rs", "a.txt", "b.txt"], "folders first, hidden left out");
        assert_eq!(depths(&v), [0, 1, 1, 0, 0]);
        assert!(!v.is_open(1), "deep is folded");
    }

    #[test]
    fn the_tree_lists_a_protected_child_only_with_the_system_files_shown() {
        let mut v = loaded_view();
        v.toggle_open(0);
        let mut entries = vec![
            flagged("src/deep", true, false, false),
            flagged("src/main.rs", false, false, false),
            flagged("src/pagefile.sys", false, true, true),
            flagged("src/ntuser.dat", false, false, true),
            flagged("src/.hidden", false, true, false),
        ];
        fs::lister::sort_entries(&mut entries);
        v.apply_kids(ok_listing("/x/src", entries));
        assert_eq!(row_names(&v), ["src", "deep", "main.rs", "ntuser.dat", "a.txt", "b.txt"], "a system-only one shown, the hidden and the protected left out");
        v.toggle_hidden();
        assert_eq!(row_names(&v), [".git", "src", "deep", ".hidden", "main.rs", "ntuser.dat", ".env", "a.txt", "b.txt"], "Ctrl+H shows the hidden ones alone");
        v.set_show_system(true, None);
        assert_eq!(
            row_names(&v),
            [".git", "src", "deep", ".hidden", "main.rs", "ntuser.dat", "pagefile.sys", ".env", "a.txt", "b.txt"],
            "Show System Files the protected one too"
        );
    }

    #[test]
    fn folding_a_folder_hides_its_children_and_a_cursor_inside_goes_to_the_folder() {
        let mut v = unfolded_view();
        v.select_row(2);
        assert_eq!(v.selected_entry().unwrap().name, "main.rs");
        v.toggle_open(0);
        assert_eq!(row_names(&v), ["src", "a.txt", "b.txt"]);
        assert_eq!(v.selected_entry().unwrap().name, "src");
        assert!(!v.is_open(0));
        v.select_row(2);
        v.toggle_open(0);
        assert_eq!(v.selected_entry().unwrap().name, "b.txt", "a cursor elsewhere stays on its entry");
    }

    #[test]
    fn unfolding_above_the_cursor_keeps_it_on_its_entry() {
        let mut v = loaded_view();
        v.select_row(2);
        v.toggle_open(0);
        v.apply_kids(inside("/x/src", &[("main.rs", false), ("lib.rs", false)]));
        assert_eq!(v.selected_entry().unwrap().name, "b.txt");
        assert_eq!(v.selected, Some(4));
    }

    #[test]
    fn children_follow_the_sort_and_the_hidden_rule_of_the_top_level() {
        let mut v = loaded_view();
        v.toggle_open(0);
        v.apply_kids(inside("/x/src", &[("lib.rs", false), ("main.rs", false), ("deep", true), (".hidden", false)]));
        assert_eq!(row_names(&v), ["src", "deep", "lib.rs", "main.rs", "a.txt", "b.txt"]);
        v.sort_by(SortColumn::Name);
        assert_eq!(row_names(&v), ["src", "deep", "main.rs", "lib.rs", "b.txt", "a.txt"], "descending inside too, folders first");
        v.toggle_hidden();
        assert_eq!(row_names(&v), ["src", "deep", "main.rs", "lib.rs", ".hidden", ".git", "b.txt", "a.txt", ".env"]);
        assert_eq!(depths(&v), [0, 1, 1, 1, 1, 0, 0, 0, 0]);
    }

    #[test]
    fn the_filter_filters_the_top_rows_and_a_folder_it_hides_hides_its_children() {
        let mut v = unfolded_view();
        for c in "src".chars() {
            v.push_filter(c);
        }
        assert_eq!(row_names(&v), ["src", "deep", "main.rs"], "the children are not filtered");
        v.clear_filter();
        for c in "a.t".chars() {
            v.push_filter(c);
        }
        assert_eq!(row_names(&v), ["a.txt"], "src is filtered out, and what it holds with it");
        v.clear_filter();
        assert_eq!(row_names(&v), ["src", "deep", "main.rs", "a.txt", "b.txt"], "and back when the filter goes");
    }

    #[test]
    fn an_unreadable_folder_shows_unfolded_with_no_children() {
        let mut v = loaded_view();
        v.toggle_open(0);
        let denied = Listing {
            id: 1,
            path: p("/x/src"),
            result: Err(ListError::PermissionDenied(p("/x/src"))),
            elapsed: Duration::ZERO,
        };
        v.apply_kids(denied);
        assert!(v.is_open(0));
        assert_eq!(row_names(&v), ["src", "a.txt", "b.txt"]);
        assert_eq!(v.error, None, "no error line for a folder only peeked into");
        v.tree_side(1);
        assert_eq!(v.selected, Some(0), "Right has no first child to go to");
    }

    #[test]
    fn a_result_for_a_folder_folded_meanwhile_is_not_shown() {
        let mut v = loaded_view();
        v.toggle_open(0);
        v.toggle_open(0);
        v.apply_kids(inside("/x/src", &[("main.rs", false)]));
        assert_eq!(row_names(&v), ["src", "a.txt", "b.txt"]);
    }

    #[test]
    fn right_unfolds_then_goes_to_the_first_child_and_left_folds_then_goes_to_the_parent() {
        let mut v = loaded_view();
        v.select_row(0);
        v.tree_side(1);
        assert!(v.is_open(0), "Right on a folded folder unfolds it");
        assert_eq!(v.selected, Some(0), "and stays on it");
        v.apply_kids(inside("/x/src", &[("main.rs", false), ("deep", true)]));
        v.tree_side(1);
        assert_eq!(v.selected_entry().unwrap().name, "deep", "on an unfolded one, Right goes to its first child");
        v.tree_side(1);
        assert!(v.is_open(1), "a folder inside unfolds the same way");
        v.tree_side(-1);
        assert!(!v.is_open(1), "Left on an unfolded folder folds it");
        assert_eq!(v.selected_entry().unwrap().name, "deep");
        v.tree_side(-1);
        assert_eq!(v.selected_entry().unwrap().name, "src", "Left on a child goes to its parent folder");
        v.tree_side(-1);
        assert!(!v.is_open(0));
        v.tree_side(-1);
        assert_eq!(v.selected, Some(0), "a folded folder at the top has nowhere to go");
        v.select_row(1);
        v.tree_side(1);
        v.tree_side(-1);
        assert_eq!(v.selected_entry().unwrap().name, "a.txt", "a file does nothing either way");
    }

    #[test]
    fn two_unfolded_folders_can_hold_the_same_name_and_each_is_picked_by_its_path() {
        let mut v = View::default();
        v.apply_listing(ok_listing("/x", vec![entry("docs", true), entry("src", true), entry("a.txt", false)]), None);
        for row in [1, 0] {
            v.toggle_open(row);
        }
        v.apply_kids(inside("/x/docs", &[("notes.txt", false)]));
        v.apply_kids(inside("/x/src", &[("notes.txt", false)]));
        assert_eq!(row_names(&v), ["docs", "notes.txt", "src", "notes.txt", "a.txt"]);
        v.select_row(1);
        v.toggle_pick(3);
        assert_eq!(v.picked_count(), 2);
        assert!(v.is_picked(1) && v.is_picked(3) && !v.is_picked(2) && !v.is_picked(0));
        let paths: Vec<&Path> = v.selection().iter().map(|e| e.path.as_path()).collect();
        assert_eq!(paths, [Path::new("/x/docs/notes.txt"), Path::new("/x/src/notes.txt")]);
        v.toggle_pick(1);
        assert!(!v.is_picked(1) && v.is_picked(3), "one is let go without the other");
        v.select_row(1);
        v.extend_to(3);
        assert_eq!(v.picked_count(), 3, "a range from the anchor crosses the folders");
        v.select_all();
        assert_eq!(v.picked_count(), 1, "Ctrl+A on src's notes.txt picks what src holds, not the rest");
        assert!(v.is_picked(3));
        v.select_band(1.2, 3.5, false);
        assert_eq!(v.picked_count(), 3, "a band picks the children it touches");
        assert!(v.is_picked(1) && v.is_picked(3) && !v.is_picked(4));
    }

    #[test]
    fn picks_inside_a_folded_folder_are_not_acted_on() {
        let mut v = unfolded_view();
        v.select_row(1);
        v.toggle_pick(2);
        assert_eq!(v.picked_count(), 2);
        v.toggle_open(0);
        assert_eq!(v.picked_count(), 0, "the picked children are hidden");
        assert_eq!(selection_names(&v), ["src"], "the cursor row is the selection again");
    }

    #[test]
    fn a_counted_child_folder_has_its_own_total_and_the_picked_size_adds_it() {
        let mut v = unfolded_view();
        v.set_totals(p("/x/src/deep"), totals(700, 0, 3));
        v.select_row(1);
        assert_eq!(v.picked_size(), PickedSize { bytes: 0, uncounted: 0 }, "nothing picked");
        v.toggle_pick(1);
        v.toggle_pick(2);
        assert_eq!(v.picked_size(), PickedSize { bytes: 700 + 1, uncounted: 0 });
        assert_eq!(v.totals.get(&p("/x/deep")), None, "not under the folder on screen's name");
    }

    #[test]
    fn unfolded_folders_are_forgotten_in_another_folder_and_kept_and_read_again_on_a_reload_or_refresh() {
        let mut v = unfolded_view();
        v.tree.take_wanted();
        v.apply_refresh(ok_listing("/x", vec![entry("src", true), entry("a.txt", false)]));
        assert_eq!(row_names(&v), ["src", "deep", "main.rs", "a.txt"], "still unfolded after a refresh");
        assert_eq!(v.tree.take_wanted(), [p("/x/src")], "and read again");
        v.apply_listing(ok_listing("/x", vec![entry("src", true), entry("a.txt", false)]), None);
        assert!(v.is_open(0), "a reload of the same folder keeps it too");
        assert_eq!(v.tree.take_wanted(), [p("/x/src")]);
        v.apply_listing(ok_listing("/x", vec![entry("a.txt", false)]), None);
        assert!(v.tree.is_empty(), "a folder that is gone is forgotten");
        let mut v = unfolded_view();
        v.apply_listing(ok_listing("/y", vec![entry("src", true)]), None);
        assert!(v.tree.is_empty() && row_names(&v) == ["src"], "another folder starts folded");
        assert!(!v.is_open(0));
    }

    #[test]
    fn a_reload_with_folders_unfolded_keeps_the_cursor_on_its_child() {
        let mut v = unfolded_view();
        v.select_row(2);
        v.apply_listing(ok_listing("/x", vec![entry("src", true), entry("a.txt", false), entry("b.txt", false)]), None);
        assert_eq!(v.selected_entry().unwrap().name, "main.rs");
    }

    #[test]
    fn folding_everything_goes_back_to_the_folders_own_rows() {
        let mut v = unfolded_view();
        v.select_row(2);
        v.fold_all();
        assert_eq!(row_names(&v), ["src", "a.txt", "b.txt"]);
        assert!(v.tree.is_empty());
        assert_eq!(v.depth(1), 0);
    }

    /// `sub` holds deeper/ and inner.txt; the view is Tree: rows sub, a.txt, b.txt.
    fn tree_app(name: &str) -> (egui::Context, LumenApp, PathBuf) {
        let (ctx, mut app, dir) = app_in(name);
        std::fs::create_dir(dir.join("sub/deeper")).unwrap();
        std::fs::write(dir.join("sub/inner.txt"), "i").unwrap();
        app.tab.view_size = ui::view_size::ViewSize::new(10);
        (ctx, app, dir)
    }

    /// Lets the unfolded folders' readers finish, as the next frames would,
    /// until `done` holds.
    fn wait_kids(app: &mut LumenApp, done: impl Fn(&View) -> bool) {
        for _ in 0..500 {
            app.poll_kids();
            if done(&app.tab.view) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("the unfolded folder was not read: {:?}", row_names(&app.tab.view));
    }

    /// The Tree view with `sub` unfolded and read: sub, deeper, inner.txt, a.txt, b.txt.
    fn unfolded_app(name: &str) -> (egui::Context, LumenApp, PathBuf) {
        let (ctx, mut app, dir) = tree_app(name);
        app.handle_action(&ctx, Action::Side(1));
        wait_kids(&mut app, |v| v.rows.len() == 5);
        (ctx, app, dir)
    }

    #[test]
    fn in_the_tree_view_right_unfolds_a_folder_without_waiting_for_its_read() {
        let (ctx, mut app, _dir) = tree_app("app-tree-unfold");
        app.handle_action(&ctx, Action::Side(1));
        assert!(app.tab.view.is_open(0), "unfolded at once");
        assert_eq!(app.tab.view.rows.len(), 3, "the folder is read on another thread: nothing yet");
        wait_kids(&mut app, |v| v.rows.len() == 5);
        assert_eq!(row_names(&app.tab.view), ["sub", "deeper", "inner.txt", "a.txt", "b.txt"]);
        assert_eq!(depths(&app.tab.view), [0, 1, 1, 0, 0]);
    }

    #[test]
    fn in_the_tree_view_the_arrows_walk_into_and_out_of_the_unfolded_folder() {
        let (ctx, mut app, _dir) = unfolded_app("app-tree-keys");
        let at = |app: &LumenApp| app.tab.view.selected_entry().map(|e| e.name.clone()).unwrap();
        app.handle_action(&ctx, Action::Side(1));
        assert_eq!(at(&app), "deeper", "Right on an unfolded folder: its first child");
        app.handle_action(&ctx, Action::Move(1));
        assert_eq!(at(&app), "inner.txt", "Down walks through the children");
        app.handle_action(&ctx, Action::Move(1));
        assert_eq!(at(&app), "a.txt", "and out of them");
        app.handle_action(&ctx, Action::Move(-1));
        app.handle_action(&ctx, Action::Side(-1));
        assert_eq!(at(&app), "sub", "Left on a child: its parent folder");
        app.handle_action(&ctx, Action::Side(-1));
        assert_eq!(row_names(&app.tab.view), ["sub", "a.txt", "b.txt"], "Left on an unfolded folder folds it");
        app.handle_action(&ctx, Action::ExtendSide(1));
        assert_eq!(app.tab.view.picked_count(), 0, "Shift+Right does nothing in Tree");
    }

    #[test]
    fn in_details_right_unfolds_nothing() {
        let (ctx, mut app, _dir) = app_in("app-details-no-tree");
        app.handle_action(&ctx, Action::Side(1));
        assert!(app.tab.view.tree.is_empty());
        assert_eq!(app.tab.view.rows.len(), 3);
    }

    #[test]
    fn the_actions_on_a_child_act_on_its_full_path() {
        let (ctx, mut app, dir) = unfolded_app("app-tree-actions");
        let child = dir.join("sub/inner.txt");
        app.tab.view.select_row(2);
        app.handle_action(&ctx, Action::Trash);
        let Some(Dialog::Trash { paths, .. }) = app.dialog.take() else { panic!("asks first") };
        assert_eq!(paths, std::slice::from_ref(&child));
        app.handle_action(&ctx, Action::DeleteForever);
        let Some(Dialog::Delete { paths, .. }) = app.dialog.take() else { panic!("asks first") };
        assert_eq!(paths, std::slice::from_ref(&child));
        app.handle_action(&ctx, Action::Rename);
        assert_eq!(app.rename.take().map(|r| r.path), Some(child.clone()));
        app.handle_action(&ctx, Action::Copy);
        assert_eq!(app.clipboard.as_ref().map(|c| (c.paths.clone(), c.mode)), Some((vec![child.clone()], Mode::Copy)));
        app.handle_action(&ctx, Action::Cut);
        assert_eq!(app.cut_paths(), std::slice::from_ref(&child));
        app.open_entry_menu(1, egui::pos2(10.0, 10.0));
        assert_eq!(selection_names(&app.tab.view), ["deeper"], "a right click on another child selects it");
        app.handle_action(&ctx, Action::TypeChar(' '));
        app.sync_preview(&ctx);
        assert_eq!(app.preview.as_ref().map(|p| p.path.clone()), Some(dir.join("sub/deeper")), "Space previews the child");
    }

    #[test]
    fn a_picked_folder_takes_its_picked_children_with_it_so_each_is_acted_on_once() {
        let (ctx, mut app, dir) = unfolded_app("app-tree-nested-picks");
        app.tab.view.select_row(0);
        app.tab.view.extend_to(4);
        assert_eq!(app.tab.view.picked_count(), 5, "a Shift range over every row");
        let tops = vec![dir.join("sub"), dir.join("a.txt"), dir.join("b.txt")];
        app.handle_action(&ctx, Action::Copy);
        assert_eq!(app.clipboard.as_ref().map(|c| c.paths.clone()), Some(tops.clone()), "sub's children go with sub, not twice");
        app.handle_action(&ctx, Action::DeleteForever);
        let Some(Dialog::Delete { paths, .. }) = &app.dialog else { panic!("asks first") };
        assert_eq!(paths, &tops);
        app.answer_dialog(&ctx, Confirm::Yes);
        land(&mut app);
        let left: Vec<_> = std::fs::read_dir(&dir).unwrap().filter_map(|e| e.ok()).map(|e| e.file_name()).filter(|n| n != "cfg").collect();
        assert!(left.is_empty(), "everything picked is gone, nothing left behind by an error: {left:?}");
        assert_eq!(app.tab.view.error, None);
    }

    #[test]
    fn alt_r_counts_an_unfolded_folder_under_its_own_path() {
        let (ctx, mut app, dir) = unfolded_app("app-tree-count");
        std::fs::write(dir.join("sub/deeper/c.txt"), "12345").unwrap();
        app.tab.view.select_row(1);
        app.handle_action(&ctx, Action::Count);
        assert_eq!(app.counting.as_ref().map(|c| c.path.clone()), Some(dir.join("sub/deeper")));
        wait_count(&mut app);
        let expected = Totals { folders: 0, files: 1, bytes: 5, unreadable: 0 };
        assert_eq!(app.tab.view.totals.get(&dir.join("sub/deeper")), Some(&expected));
    }

    #[test]
    fn a_refresh_keeps_the_folder_unfolded_and_reads_it_again_and_entering_another_forgets_it() {
        let (ctx, mut app, dir) = unfolded_app("app-tree-refresh");
        std::fs::write(dir.join("sub/new.txt"), "n").unwrap();
        app.navigate_as(&ctx, NavKind::Refresh, dir.clone(), None);
        land(&mut app);
        app.read_kids(&ctx);
        wait_kids(&mut app, |v| v.rows.len() == 6);
        assert_eq!(row_names(&app.tab.view), ["sub", "deeper", "inner.txt", "new.txt", "a.txt", "b.txt"]);
        app.tab.view.select_row(0);
        app.handle_action(&ctx, Action::Activate);
        land(&mut app);
        assert_eq!(app.tab.view.current, dir.join("sub"));
        assert!(app.tab.view.tree.is_empty(), "another folder starts folded");
    }

    #[test]
    fn each_tab_keeps_its_own_unfolded_folders() {
        let (ctx, mut app, _dir) = unfolded_app("app-tree-tabs");
        app.handle_action(&ctx, Action::NewTab);
        land(&mut app);
        assert!(app.tab.view.tree.is_empty(), "the new tab starts folded");
        app.handle_action(&ctx, Action::PrevTab);
        land(&mut app);
        app.read_kids(&ctx);
        wait_kids(&mut app, |v| v.rows.len() == 5);
        assert!(app.tab.view.is_open(0), "and the first one kept its own");
    }

    #[test]
    fn renaming_a_child_survives_a_refresh_of_the_folder() {
        let (ctx, mut app, dir) = unfolded_app("app-tree-rename-refresh");
        app.tab.view.select_row(2);
        app.handle_action(&ctx, Action::Rename);
        app.navigate_as(&ctx, NavKind::Refresh, dir, None);
        land(&mut app);
        assert!(app.rename.is_some(), "the child is still listed, so its edit goes on");
    }

    /// `dir` {sub, a.txt, b.txt, README.md} with sub {a.md, README.md}, as the Tree view,
    /// `sub` unfolded and read: rows sub, a.md, README.md, a.txt, b.txt, README.md.
    fn same_names_app(name: &str) -> (egui::Context, LumenApp, PathBuf) {
        let (ctx, mut app, dir) = app_in(name);
        std::fs::write(dir.join("README.md"), "top").unwrap();
        std::fs::write(dir.join("sub/a.md"), "a").unwrap();
        std::fs::write(dir.join("sub/README.md"), "child").unwrap();
        app.tab.view_size = ui::view_size::ViewSize::new(10);
        let mut listing = listing_of(&dir);
        listing.id = app.tab.lister.latest_id();
        app.apply(listing);
        app.handle_action(&ctx, Action::Side(1));
        wait_kids(&mut app, |v| v.rows.len() == 6);
        (ctx, app, dir)
    }

    fn selected_path(app: &LumenApp) -> PathBuf {
        app.tab.view.selected_entry().expect("a selection").path.clone()
    }

    #[test]
    fn removing_a_child_lands_on_the_next_child_not_a_same_named_top_entry() {
        let (ctx, mut app, dir) = same_names_app("app-tree-remove-same-name");
        app.tab.view.select_row(1);
        assert_eq!(selected_path(&app), dir.join("sub/a.md"));
        app.handle_action(&ctx, Action::DeleteForever);
        app.answer_dialog(&ctx, Confirm::Yes);
        land(&mut app);
        assert_eq!(selected_path(&app), dir.join("sub/README.md"));
        app.read_kids(&ctx);
        wait_kids(&mut app, |v| v.rows.len() == 5);
        assert_eq!(selected_path(&app), dir.join("sub/README.md"), "and it stays once the folder is read again");
    }

    #[test]
    fn reloading_with_a_child_selected_keeps_that_child_not_a_same_named_top_entry() {
        let (ctx, mut app, dir) = same_names_app("app-tree-refresh-same-name");
        app.tab.view.select_row(2);
        assert_eq!(selected_path(&app), dir.join("sub/README.md"));
        app.run_command(&ctx, Command::Refresh);
        land(&mut app);
        assert_eq!(selected_path(&app), dir.join("sub/README.md"));
    }

    #[test]
    fn removing_a_child_while_filtering_keeps_the_filter() {
        let (ctx, mut app, dir) = same_names_app("app-tree-remove-filtering");
        for c in "sub".chars() {
            app.handle_action(&ctx, Action::TypeChar(c));
        }
        assert_eq!(row_names(&app.tab.view), ["sub", "a.md", "README.md"]);
        app.tab.view.select_row(1);
        app.handle_action(&ctx, Action::DeleteForever);
        app.answer_dialog(&ctx, Confirm::Yes);
        land(&mut app);
        assert_eq!(app.tab.view.filter(), "sub", "a child is never a reason to clear the filter");
        assert_eq!(selected_path(&app), dir.join("sub/README.md"));
    }

    #[test]
    fn a_renamed_child_is_selected_under_its_new_name_even_when_the_row_numbers_shift() {
        let (ctx, mut app, dir) = same_names_app("app-tree-rename-child");
        // sub: a.md, README.md; the cursor on a.md, renamed to sort last.
        app.tab.view.select_row(1);
        app.handle_action(&ctx, Action::Rename);
        let mut edit = app.rename.take().expect("renaming");
        edit.text = "zzz.md".into();
        app.finish_rename(&ctx, edit, false);
        land(&mut app);
        app.read_kids(&ctx);
        wait_kids(&mut app, |v| v.lists(&dir.join("sub/zzz.md")));
        assert_eq!(selected_path(&app), dir.join("sub/zzz.md"));
    }

    #[test]
    fn leaving_the_tree_view_lets_go_of_picked_children_but_not_picked_folder_rows() {
        let mut v = unfolded_view();
        v.select_row(0);
        v.toggle_pick(1);
        v.toggle_pick(2);
        assert_eq!(v.picked_count(), 3);
        v.fold_all();
        assert_eq!(v.picked_count(), 1);
        assert_eq!(selection_names(&v), ["src"]);
        v.toggle_open(0);
        v.apply_kids(inside("/x/src", &[("main.rs", false), ("deep", true), (".hidden", false)]));
        assert_eq!(v.picked_count(), 1, "the children are not picked when it comes back");
    }

    #[test]
    fn an_older_read_arriving_after_a_newer_one_is_ignored() {
        let mut v = loaded_view();
        v.toggle_open(0);
        v.tree.started(&p("/x/src"), 1);
        v.tree.started(&p("/x/src"), 2);
        let mut newer = inside("/x/src", &[("new.rs", false)]);
        newer.id = 2;
        let mut older = inside("/x/src", &[("old.rs", false)]);
        older.id = 1;
        v.apply_kids(newer);
        v.apply_kids(older);
        assert_eq!(row_names(&v), ["src", "new.rs", "a.txt", "b.txt"]);
        let mut late = inside("/x/src", &[("old.rs", false)]);
        late.id = 1;
        v.tree.refresh();
        v.tree.started(&p("/x/src"), 3);
        v.apply_kids(late);
        assert_eq!(row_names(&v), ["src", "new.rs", "a.txt", "b.txt"], "nor does one older than a read now under way replace it");
    }

    #[test]
    fn only_entries_sharing_one_folder_go_to_the_shell_menu() {
        let same = [p("/x/a/one"), p("/x/a/two")];
        assert_eq!(shared_parent(&same), Some(Path::new("/x/a")));
        assert_eq!(shared_parent(&[p("/x/a/one")]), Some(Path::new("/x/a")), "a single child: its own folder");
        assert_eq!(shared_parent(&[p("/x/a/one"), p("/x/two")]), None, "a child and a top entry");
        assert_eq!(shared_parent(&[p("/x/a/n"), p("/x/b/n")]), None, "same name, different folders");
        assert_eq!(shared_parent(&[]), None);
    }

    /// A machine in memory for the Setup screen: it only says where Lumen is.
    struct FakeSystem(crate::setup::Origin);

    impl crate::setup::System for FakeSystem {
        fn origin(&self) -> crate::setup::Origin {
            self.0.clone()
        }
        fn read(&self) -> crate::setup::Switches {
            crate::setup::Switches::default()
        }
        fn apply(&self, _: crate::setup::Switches) -> Result<(), String> {
            Ok(())
        }
        fn install(&self, _: &Path, _: crate::setup::Switches) -> Result<(), String> {
            Ok(())
        }
        fn uninstall(&self) -> Result<(), String> {
            Ok(())
        }
    }

    fn installed_in(dir: &Path) -> crate::setup::Origin {
        crate::setup::Origin::Installed { record: crate::setup::Record { dir: dir.to_path_buf(), version: "0.6.0".into() }, running_it: false }
    }

    fn key_press(key: egui::Key, modifiers: egui::Modifiers) -> Vec<egui::Event> {
        vec![
            egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers },
            egui::Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers },
        ]
    }

    /// One frame of the whole window, as eframe runs it; the texts it painted.
    #[test]
    fn a_language_chosen_names_the_places_again_and_reads_the_disks_again() {
        let (ctx, mut app, _dir) = app_in("app-language-places");
        let trash = PathBuf::from("/home/u/.local/share/Trash");
        app.places = vec![
            Place { label: "This PC".into(), path: places::this_pc(), trash: false, icon: "computer" },
            Place { label: "Music".into(), path: "/home/u/Music".into(), trash: false, icon: "folder-music" },
            Place { label: "Trash".into(), path: trash, trash: true, icon: "user-trash" },
            Place { label: "Recycle Bin".into(), path: places::recycle_bin(), trash: false, icon: "user-trash" },
        ];
        window_frame(&ctx, &mut app, vec![]);
        app.disks.0 = Some(Instant::now());
        crate::i18n::set(crate::i18n::Lang::Es);
        window_frame(&ctx, &mut app, vec![]);
        let spanish: Vec<String> = app.places.iter().map(|p| p.label.clone()).collect();
        let reread = app.disks.0.is_none() || app.disk_reader.is_running();
        crate::i18n::set(crate::i18n::Lang::En);
        assert_eq!(spanish, ["Este equipo", "Music", "Papelera", "Papelera de reciclaje"], "a folder keeps its own name");
        assert!(reread, "the disks are read again, named in Spanish");
        window_frame(&ctx, &mut app, vec![]);
        let english: Vec<String> = app.places.iter().map(|p| p.label.clone()).collect();
        assert_eq!(english, ["This PC", "Music", "Trash", "Recycle Bin"], "and back in English");
    }

    #[test]
    fn the_show_file_extension_option_reaches_the_names_drawn() {
        let (ctx, mut app, _dir) = app_in("app-show-extensions");
        let shown = window_frame(&ctx, &mut app, vec![]);
        assert!(shown.iter().any(|t| t == "a.txt"), "{shown:?}");
        app.behavior.show_extensions = false;
        let hidden = window_frame(&ctx, &mut app, vec![]);
        assert!(hidden.iter().any(|t| t == "a") && !hidden.iter().any(|t| t == "a.txt"), "{hidden:?}");
        assert!(hidden.iter().any(|t| t == "sub"), "the folder too: {hidden:?}");
    }

    #[test]
    fn the_show_system_files_option_reaches_the_list() {
        let (ctx, mut app, _dir) = app_in("app-show-system");
        assert!(!app.tab.view.show_system, "off by default");
        app.behavior.show_system = true;
        window_frame(&ctx, &mut app, vec![]);
        assert!(app.tab.view.show_system, "the rows list the protected entries from the next frame");
    }

    fn window_frame(ctx: &egui::Context, app: &mut LumenApp, events: Vec<egui::Event>) -> Vec<String> {
        let mut frame = eframe::Frame::_new_kittest();
        let input = egui::RawInput { events, screen_rect: Some(crate::ui::testing::SCREEN), ..Default::default() };
        let mut output = ctx.run_ui(input, |ui| eframe::App::ui(app, ui, &mut frame));
        output.textures_delta.clear();
        let mut texts = Vec::new();
        fn collect(shape: &egui::epaint::Shape, texts: &mut Vec<String>) {
            match shape {
                egui::epaint::Shape::Text(t) => texts.push(t.galley.text().to_owned()),
                egui::epaint::Shape::Vec(shapes) => shapes.iter().for_each(|s| collect(s, texts)),
                _ => {}
            }
        }
        output.shapes.iter().for_each(|s| collect(&s.shape, &mut texts));
        texts
    }

    /// `app_in` with a hundred more files in the folder.
    fn long_app_in(name: &str) -> (egui::Context, LumenApp, PathBuf) {
        let dir = crate::fs::ops::tests::fresh_fixture(name);
        for n in 0..100 {
            std::fs::write(dir.join(format!("file-{n:03}.txt")), "x").unwrap();
        }
        let ctx = egui::Context::default();
        let mut app = LumenApp::new(&ctx, dir.clone(), false);
        let entries = fs::lister::read_entries(&dir).unwrap();
        let listing = Listing { id: 0, path: dir.clone(), result: Ok(entries), elapsed: Duration::ZERO };
        app.tab.view.apply_listing(listing, None);
        app.tab.shown_id = app.tab.lister.latest_id();
        drop_startup_listing(&app);
        app.tab.look_for = Some((dir.clone(), Look::default()));
        (ctx, app, dir)
    }

    /// A wheel turn of `y` points over the middle of the list, then the frames it takes to settle.
    fn wheel_over_list(ctx: &egui::Context, app: &mut LumenApp, y: f32) -> Vec<String> {
        let over = egui::pos2(400.0, 300.0);
        window_frame(ctx, app, vec![egui::Event::PointerMoved(over)]);
        let wheel = egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, y), modifiers: egui::Modifiers::NONE, phase: egui::TouchPhase::Move };
        window_frame(ctx, app, vec![wheel]);
        let mut texts = Vec::new();
        for _ in 0..30 {
            texts = window_frame(ctx, app, vec![]);
        }
        texts
    }

    #[test]
    fn the_wheel_scrolls_the_list_down_when_reverse_scroll_is_off() {
        let (ctx, mut app, _) = long_app_in("app-wheel-normal");
        window_frame(&ctx, &mut app, vec![]);
        let texts = wheel_over_list(&ctx, &mut app, -600.0);
        assert!(!texts.iter().any(|t| t == "file-000.txt"), "scrolled past the first rows: {texts:?}");
        let texts = wheel_over_list(&ctx, &mut app, 600.0);
        assert!(texts.iter().any(|t| t == "file-000.txt"), "and back up: {texts:?}");
    }

    #[test]
    fn reverse_scroll_makes_the_wheel_scroll_the_list_the_other_way() {
        let (ctx, mut app, _) = long_app_in("app-wheel-reverse");
        app.behavior.reverse_scroll = true;
        window_frame(&ctx, &mut app, vec![]);
        let texts = wheel_over_list(&ctx, &mut app, -600.0);
        assert!(texts.iter().any(|t| t == "file-000.txt"), "a turn that scrolled down now scrolls up, and the list is at the top: {texts:?}");
        let texts = wheel_over_list(&ctx, &mut app, 600.0);
        assert!(!texts.iter().any(|t| t == "file-000.txt"), "the other turn scrolls down: {texts:?}");
    }

    #[test]
    fn tab_walks_the_window_in_the_order_the_readme_gives() {
        let (ctx, mut app, _) = app_in("app-tab-order");
        window_frame(&ctx, &mut app, vec![]);
        let mut stops = Vec::new();
        for _ in 0..17 {
            window_frame(&ctx, &mut app, key_press(egui::Key::Tab, egui::Modifiers::NONE));
            window_frame(&ctx, &mut app, vec![]);
            let id = ctx.memory(|m| m.focused()).expect("Tab always lands somewhere");
            stops.push((id, ctx.read_response(id).expect("a drawn widget").rect));
        }
        let ids: Vec<egui::Id> = stops.iter().map(|&(id, _)| id).collect();
        assert_eq!(ids[..3], [ui::app_menu::button_id(), ui::app_menu::panel_button_id(), ui::tabs::tab_id(0)], "☰, the panel button, the tab");
        let (tab, plus) = (stops[2].1, stops[3].1);
        assert!(plus.left() > tab.right() && plus.top() < tab.bottom(), "then + after the tabs");
        // With no history ← and → are greyed, so no stops: ↑, the lock, ☆, the path bar, the folder menu's ⋮.
        let bar = &stops[4..9];
        assert!(bar.iter().all(|(_, r)| r.top() >= tab.bottom()), "the toolbar, under the tabs");
        assert!(bar.windows(2).all(|w| w[0].1.right() <= w[1].1.left()), "left to right: {bar:?}");
        assert_eq!(bar[1].0, ui::toolbar::lock_id(), "the lock between ↑ and ☆");
        assert!(bar[3].1.width() > 100.0, "then the path bar: {bar:?}");
        assert_eq!(bar[4].0, ui::folder_menu::button_id(), "the ⋮ last: {bar:?}");
        assert_eq!(ids[9..11], [ui::sidebar::focus_id(), ui::file_list::focus_id()], "then the side panel, then the list");
        // The view button's parts at the bottom, then round again.
        let again = ids[11..].iter().position(|&id| id == ui::app_menu::button_id()).expect("back to ☰") + 11;
        assert!(stops[11..again].iter().all(|(_, r)| r.top() > stops[10].1.center().y), "the bottom bar: {:?}", &stops[11..again]);
        assert_eq!(ids[again..again + 3], ids[..3], "the same ring again");
    }

    /// An app with the Setup screen open over the fixture folder.
    fn app_with_setup(name: &str) -> (egui::Context, LumenApp, PathBuf) {
        let (ctx, mut app, dir) = app_in(name);
        app.install_held = false;
        app.system = Some(Box::new(FakeSystem(installed_in(&dir))));
        app.handle_menu(&ctx, AppMenuEvent::Setup);
        (ctx, app, dir)
    }

    fn not_installed_in(dir: &Path) -> crate::setup::Origin {
        crate::setup::Origin::NotInstalled { default_dir: dir.to_path_buf() }
    }

    #[test]
    fn while_install_is_held_a_lumen_not_installed_opens_setup_to_copy_the_install_script() {
        let (ctx, mut app, dir) = app_in("app-setup-held");
        app.install_held = true;
        app.system = Some(Box::new(FakeSystem(not_installed_in(&dir))));
        assert!(app.setup_opens(), "the menu row is live");
        // The menu row, then `--setup` and the first start (both call open_setup).
        app.handle_menu(&ctx, AppMenuEvent::Setup);
        assert!(app.setup.is_some(), "the menu row opens Setup");
        app.setup = None;
        app.open_setup();
        assert!(app.setup.is_some(), "--setup and the first start open Setup");
        window_frame(&ctx, &mut app, vec![]);
        let texts = window_frame(&ctx, &mut app, vec![]);
        assert!(texts.iter().any(|t| t == "Copy install script"), "{texts:?}");
        assert!(!texts.iter().any(|t| t == "Install" || t == "Modify"), "{texts:?}");
    }

    #[test]
    fn while_install_is_held_an_installed_lumen_opens_setup_to_copy_a_script_or_uninstall() {
        let (ctx, mut app, dir) = app_in("app-setup-held-installed");
        app.install_held = true;
        app.system = Some(Box::new(FakeSystem(installed_in(&dir))));
        assert!(app.setup_opens());
        app.open_setup();
        window_frame(&ctx, &mut app, vec![]);
        let texts = window_frame(&ctx, &mut app, vec![]);
        assert!(ui::setup_view::drawn_actions(&ctx).contains(&"Uninstall"), "{texts:?}");
        assert!(texts.iter().any(|t| t == "Copy script"), "{texts:?}");
        assert!(!texts.iter().any(|t| t == "Modify"), "{texts:?}");
    }

    #[test]
    fn not_held_a_lumen_not_installed_opens_setup_as_before() {
        let (ctx, mut app, dir) = app_in("app-setup-not-held");
        app.install_held = false;
        app.system = Some(Box::new(FakeSystem(not_installed_in(&dir))));
        assert!(app.setup_opens());
        app.handle_menu(&ctx, AppMenuEvent::Setup);
        assert!(app.setup.is_some());
    }

    #[test]
    fn the_menus_setup_row_opens_the_screen_only_when_there_is_a_system() {
        let (ctx, mut app, dir) = app_in("app-setup-open");
        app.handle_menu(&ctx, AppMenuEvent::Setup);
        assert!(app.setup.is_none(), "no system, nothing to set up");
        app.system = Some(Box::new(FakeSystem(installed_in(&dir))));
        app.handle_menu(&ctx, AppMenuEvent::Setup);
        assert!(app.setup.is_some());
    }

    #[test]
    fn the_setup_screen_takes_the_whole_window() {
        let (ctx, mut app, _) = app_with_setup("app-setup-window");
        window_frame(&ctx, &mut app, vec![]);
        let texts = window_frame(&ctx, &mut app, vec![]);
        assert!(texts.iter().any(|t| t == "Modify"), "Modify is on the screen: {texts:?}");
        assert_eq!(ui::setup_view::drawn_actions(&ctx), ["Back", "Uninstall"], "the icon buttons are on the screen");
        for hidden in ["a.txt", "b.txt", "sub", "New tab", "Name"] {
            assert!(!texts.iter().any(|t| t.contains(hidden)), "{hidden} is not drawn under Setup: {texts:?}");
        }
    }

    #[test]
    fn keys_do_not_reach_the_list_under_setup_and_do_again_after_back() {
        let (ctx, mut app, dir) = app_with_setup("app-setup-keys");
        pick(&mut app, &["a.txt"]);
        window_frame(&ctx, &mut app, vec![]);
        let (selected, picked) = (app.tab.view.selected, app.tab.view.picked_count());
        for (key, modifiers) in [(egui::Key::F2, egui::Modifiers::NONE), (egui::Key::Delete, egui::Modifiers::NONE), (egui::Key::A, egui::Modifiers::COMMAND)] {
            window_frame(&ctx, &mut app, key_press(key, modifiers));
            assert!(app.rename.is_none() && app.dialog.is_none() && app.job.is_none(), "{key:?} did nothing to the list");
            assert_eq!((app.tab.view.selected, app.tab.view.picked_count()), (selected, picked), "{key:?} left the selection as it was");
            assert!(app.setup.is_some(), "{key:?} did not leave Setup");
        }
        assert!(dir.join("a.txt").exists());
        // The control: the same key does act once Setup is gone.
        app.setup = None;
        window_frame(&ctx, &mut app, key_press(egui::Key::A, egui::Modifiers::COMMAND));
        assert_ne!((app.tab.view.selected, app.tab.view.picked_count()), (selected, picked), "Ctrl+A selects on the list");
        pick(&mut app, &["a.txt"]);
        window_frame(&ctx, &mut app, key_press(egui::Key::F2, egui::Modifiers::NONE));
        assert!(app.rename.is_some(), "F2 renames on the list");
    }

    #[test]
    fn escape_goes_back_to_the_folder_list() {
        let (ctx, mut app, dir) = app_with_setup("app-setup-escape");
        assert!(app.setup.is_some());
        window_frame(&ctx, &mut app, vec![]);
        window_frame(&ctx, &mut app, key_press(egui::Key::Escape, egui::Modifiers::NONE));
        assert!(app.setup.is_none());
        let texts = window_frame(&ctx, &mut app, vec![]);
        assert!(texts.iter().any(|t| t == "a.txt"), "the list is back: {texts:?}");
        assert_eq!(app.tab.view.current, dir);
    }

    /// What a frame that handled `outcome` asked of the window.
    fn finish_setup(ctx: &egui::Context, app: &mut LumenApp, outcome: ui::setup_view::Outcome) -> Vec<egui::ViewportCommand> {
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| app.finish_setup(ui.ctx(), outcome.clone()));
        output.textures_delta.clear();
        output.viewport_output.get(&egui::ViewportId::ROOT).map(|v| v.commands.clone()).unwrap_or_default()
    }

    #[test]
    fn setups_outcomes_go_back_open_a_folder_or_close_the_window() {
        let (ctx, mut app, dir) = app_with_setup("app-setup-outcomes");
        let commands = finish_setup(&ctx, &mut app, ui::setup_view::Outcome::Back);
        assert!(app.setup.is_none() && !commands.contains(&egui::ViewportCommand::Close), "Back only closes the screen: {commands:?}");

        app.handle_menu(&ctx, AppMenuEvent::Setup);
        let commands = finish_setup(&ctx, &mut app, ui::setup_view::Outcome::OpenFolder(dir.join("sub")));
        assert!(app.setup.is_none() && !commands.contains(&egui::ViewportCommand::Close));
        assert_eq!(app.tab.lister.last_requested(), Some(dir.join("sub")), "the tab goes to the folder");

        app.handle_menu(&ctx, AppMenuEvent::Setup);
        let commands = finish_setup(&ctx, &mut app, ui::setup_view::Outcome::Close);
        assert!(commands.contains(&egui::ViewportCommand::Close), "{commands:?}");
    }

    /// One window frame with `events`, and what it asked of the window.
    fn window_commands(ctx: &egui::Context, app: &mut LumenApp, events: Vec<egui::Event>) -> Vec<egui::ViewportCommand> {
        window_commands_in(ctx, app, events, false)
    }

    /// `window_commands`, with the window maximized or not.
    fn window_commands_in(ctx: &egui::Context, app: &mut LumenApp, events: Vec<egui::Event>, maximized: bool) -> Vec<egui::ViewportCommand> {
        let mut frame = eframe::Frame::_new_kittest();
        let mut input = egui::RawInput { events, screen_rect: Some(crate::ui::testing::SCREEN), ..Default::default() };
        input.viewports.entry(egui::ViewportId::ROOT).or_default().maximized = Some(maximized);
        let mut output = ctx.run_ui(input, |ui| eframe::App::ui(app, ui, &mut frame));
        output.textures_delta.clear();
        output.viewport_output.get(&egui::ViewportId::ROOT).map(|v| v.commands.clone()).unwrap_or_default()
    }

    /// Presses at `at`, then drags a little, and gathers what the window was asked.
    fn drag_from(ctx: &egui::Context, app: &mut LumenApp, at: egui::Pos2) -> Vec<egui::ViewportCommand> {
        let press = egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE };
        window_commands(ctx, app, vec![egui::Event::PointerMoved(at)]);
        let mut commands = window_commands(ctx, app, vec![press]);
        commands.extend(window_commands(ctx, app, vec![egui::Event::PointerMoved(at + egui::vec2(20.0, 0.0))]));
        commands
    }

    #[test]
    fn the_empty_space_of_the_tab_row_moves_the_window_and_so_does_the_setup_strip() {
        for setup in [false, true] {
            let (ctx, mut app, _) = if setup { app_with_setup("app-caption-setup") } else { app_in("app-caption-tabs") };
            for _ in 0..3 {
                window_commands(&ctx, &mut app, vec![]);
            }
            // Far right of the top bar, past the tabs and before the window buttons: nothing is drawn there.
            let commands = drag_from(&ctx, &mut app, egui::pos2(crate::ui::testing::SCREEN.right() - 200.0, 12.0));
            assert!(commands.contains(&egui::ViewportCommand::StartDrag), "setup {setup}: {commands:?}");
        }
    }

    #[test]
    fn the_windows_edges_resize_it_on_every_screen() {
        for setup in [false, true] {
            let (ctx, mut app, _) = if setup { app_with_setup("app-edges-setup") } else { app_in("app-edges-tabs") };
            for _ in 0..3 {
                window_commands(&ctx, &mut app, vec![]);
            }
            let commands = drag_from(&ctx, &mut app, egui::pos2(1.0, 300.0));
            assert!(commands.contains(&egui::ViewportCommand::BeginResize(egui::viewport::ResizeDirection::West)), "setup {setup}: {commands:?}");
        }
    }

    #[test]
    fn search_tabs_lists_each_tab_with_its_path_and_how_long_ago_it_was_used() {
        let (ctx, mut app, dir) = app_in("app-search-tabs-entries");
        app.handle_action(&ctx, Action::NewTab);
        land(&mut app);
        let now = Instant::now();
        app.tabs[0].as_mut().expect("in the background").used = now - Duration::from_secs(10 * 60);
        let entries = app.tab_entries(now);
        let name = dir.file_name().unwrap().to_string_lossy().into_owned();
        let path = ui::tab_search::compact(&dir, fs::home_dir().as_deref());
        assert_eq!(entries.iter().map(|e| (e.label.clone(), e.path.clone())).collect::<Vec<_>>(), [(name.clone(), path.clone()), (name, path)]);
        assert_eq!(entries.iter().map(|e| ui::tab_search::ago(e.idle)).collect::<Vec<_>>(), ["10 min ago", "Now"], "the active tab is in use now");
        app.handle_action(&ctx, Action::PrevTab);
        let later = Instant::now() + Duration::from_secs(3 * 60);
        assert_eq!(app.tab_entries(later).iter().map(|e| ui::tab_search::ago(e.idle)).collect::<Vec<_>>(), ["Now", "3 min ago"], "the tab left was in use until the switch");
    }

    #[test]
    fn ctrl_shift_a_and_the_caption_button_open_search_tabs_and_enter_switches_tab() {
        let key = |key| {
            let event = |pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
            vec![event(true), event(false)]
        };
        for by_button in [false, true] {
            let (ctx, mut app, _) = app_in("app-search-tabs-open");
            app.handle_action(&ctx, Action::NewTab);
            land(&mut app);
            for _ in 0..3 {
                window_commands(&ctx, &mut app, vec![]);
            }
            if by_button {
                let at = ctx.read_response(ui::caption::Button::SearchTabs.id()).expect("the ▾ was drawn").rect.center();
                let press = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
                window_commands(&ctx, &mut app, vec![egui::Event::PointerMoved(at)]);
                window_commands(&ctx, &mut app, vec![press(true)]);
                window_commands(&ctx, &mut app, vec![press(false)]);
            } else {
                app.handle_action(&ctx, Action::SearchTabs);
            }
            assert!(app.tab_search.is_open() && app.overlay_open(), "by button {by_button}");
            window_commands(&ctx, &mut app, vec![]);
            window_commands(&ctx, &mut app, key(egui::Key::ArrowUp));
            assert_eq!(app.active, 1, "the arrows move the pick, not the list underneath");
            window_commands(&ctx, &mut app, key(egui::Key::Enter));
            assert_eq!(app.active, 0, "by button {by_button}");
            assert!(!app.tab_search.is_open());
        }
    }

    #[test]
    fn the_window_buttons_are_on_every_screen_and_ask_the_window_for_their_command() {
        use ui::caption::Button;
        for setup in [false, true] {
            for (button, maximized, wanted) in [
                (Button::Minimize, false, egui::ViewportCommand::Minimized(true)),
                (Button::Maximize, false, egui::ViewportCommand::Maximized(true)),
                (Button::Maximize, true, egui::ViewportCommand::Maximized(false)),
                (Button::Close, false, egui::ViewportCommand::Close),
            ] {
                let (ctx, mut app, _) = if setup { app_with_setup("app-window-buttons-setup") } else { app_in("app-window-buttons-tabs") };
                for _ in 0..3 {
                    window_commands_in(&ctx, &mut app, vec![], maximized);
                }
                let at = ctx.read_response(button.id()).unwrap_or_else(|| panic!("setup {setup}: {button:?} was not drawn")).rect.center();
                let press = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
                window_commands_in(&ctx, &mut app, vec![egui::Event::PointerMoved(at)], maximized);
                let mut commands = window_commands_in(&ctx, &mut app, vec![press(true)], maximized);
                commands.extend(window_commands_in(&ctx, &mut app, vec![press(false)], maximized));
                assert_eq!(commands, [wanted], "setup {setup}, {button:?}, maximized {maximized}");
            }
        }
    }

    #[test]
    fn alt_m_and_f11_minimize_and_toggle_maximized_on_every_screen_and_type_nothing() {
        let alt = egui::Modifiers::ALT;
        for setup in [false, true] {
            for maximized in [false, true] {
                let (ctx, mut app, _) = if setup { app_with_setup("app-window-keys-setup") } else { app_in("app-window-keys-tabs") };
                window_commands_in(&ctx, &mut app, vec![], maximized);
                let mut events = vec![egui::Event::ModifiersChanged(alt)];
                events.extend(key_press(egui::Key::M, alt));
                events.push(egui::Event::Text("m".into()));
                let commands = window_commands_in(&ctx, &mut app, events, maximized);
                assert_eq!(commands, [egui::ViewportCommand::Minimized(true)], "Alt+M, setup {setup}");
                assert_eq!(app.tab.view.filter(), "", "Alt+M types nothing into the filter");

                window_commands_in(&ctx, &mut app, vec![egui::Event::ModifiersChanged(egui::Modifiers::NONE)], maximized);
                let commands = window_commands_in(&ctx, &mut app, key_press(egui::Key::F11, egui::Modifiers::NONE), maximized);
                assert_eq!(commands, [egui::ViewportCommand::Maximized(!maximized)], "F11, setup {setup}, maximized {maximized}");
            }
        }
    }

    #[test]
    fn f11_works_while_the_path_box_holds_the_keyboard() {
        let (ctx, mut app, _) = app_in("app-window-keys-typing");
        window_commands(&ctx, &mut app, vec![]);
        app.handle_action(&ctx, Action::FocusPathBar);
        window_commands(&ctx, &mut app, vec![]);
        assert!(app.overlay_open());
        let commands = window_commands(&ctx, &mut app, key_press(egui::Key::F11, egui::Modifiers::NONE));
        assert_eq!(commands, [egui::ViewportCommand::Maximized(true)]);
    }

    #[test]
    fn setup_is_a_flag_never_a_folder() {
        let cwd = Some(PathBuf::from("/srv/work"));
        let home = Some(PathBuf::from("/home/u"));
        let start = |list: &[&str], windows, terminal| start_from(&args(list), cwd.clone(), home.clone(), windows, terminal);
        assert!(wants_setup(&args(&["--setup"])));
        assert!(wants_setup(&args(&["docs", "--setup"])));
        assert!(!wants_setup(&args(&[])) && !wants_setup(&args(&["--restore", "docs"])));
        assert_eq!(start(&["--setup"], true, true), Start::Restore, "Windows' Uninstall opens the last session under Setup");
        assert_eq!(start(&["--setup"], false, true), Start::Folder("/srv/work".into()), "a terminal on Linux: the working directory");
        assert_eq!(start(&["--setup"], false, false), Start::Restore, "no terminal on Linux");
        assert_eq!(start(&["--setup", "docs"], false, true), Start::Folder("/srv/work/docs".into()), "--setup plus a folder opens that folder");
        assert_eq!(start(&["docs", "--setup"], true, true), Start::Folder("/srv/work/docs".into()));
        assert_eq!(start(&["--restore", "--setup"], false, true), Start::Restore);
    }

    #[test]
    fn the_flag_opens_setup_at_start() {
        let (_, mut app, dir) = app_in("app-setup-flag");
        app.open_setup();
        assert!(app.setup.is_none(), "no system");
        app.system = Some(Box::new(FakeSystem(installed_in(&dir))));
        app.open_setup();
        assert!(app.setup.is_some());
    }

    #[test]
    fn setup_opens_by_itself_only_on_the_first_release_start_when_not_installed() {
        use crate::setup::{Origin, Record};
        let not_installed = Origin::NotInstalled { default_dir: "/home/u/.local/share/lumen".into() };
        let installed = Origin::Installed { record: Record { dir: "/home/u/.local/share/lumen".into(), version: "0.6.0".into() }, running_it: true };
        let package = Origin::Package { exe: "/usr/bin/lumen".into() };
        assert!(opens_setup_at_start(true, &not_installed, true), "the first start of a download");
        assert!(!opens_setup_at_start(false, &not_installed, true), "not the first start");
        assert!(!opens_setup_at_start(true, &not_installed, false), "a debug build");
        assert!(!opens_setup_at_start(false, &not_installed, false));
        for origin in [&installed, &package] {
            for (first, release) in [(true, true), (true, false), (false, true), (false, false)] {
                assert!(!opens_setup_at_start(first, origin, release), "{origin:?} first={first} release={release}");
            }
        }
    }

    #[test]
    fn the_inspector_layout_puts_the_preview_on_the_side_it_picks() {
        use crate::appearance::InspectorLayout;
        let ctx = egui::Context::default();
        let wide = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(900.0, 500.0));
        let tall = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(500.0, 900.0));
        let panel = |screen: egui::Rect, layout: InspectorLayout| {
            let mut rect = egui::Rect::NOTHING;
            crate::ui::testing::run_on(&ctx, screen, vec![], |ui| {
                rect = show_preview_panel(ui, layout, |ui| {
                    ui.label("preview");
                });
            });
            rect
        };
        let right = panel(wide, InspectorLayout::Auto);
        assert!(right.left() > wide.center().x, "Auto on a wide window: on the right: {right:?}");
        assert!(right.height() > right.width(), "a right panel is tall: {right:?}");
        let below = panel(tall, InspectorLayout::Auto);
        assert!(below.top() > tall.center().y, "Auto on a tall one: below: {below:?}");
        assert!(below.width() > below.height(), "a bottom panel is wide: {below:?}");
        assert!(panel(tall, InspectorLayout::Horizontal).left() > tall.center().x, "a chosen side is not overruled");
        assert!(panel(wide, InspectorLayout::Vertical).top() > wide.center().y);
    }


    #[test]
    fn each_inspector_layout_puts_the_preview_where_it_names() {
        use crate::appearance::InspectorLayout;
        let (wide, tall) = (egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1000.0, 400.0)), egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(400.0, 1000.0)));
        let panel = |screen: egui::Rect, layout: InspectorLayout| {
            // A fresh window per room; the second frame is laid out in it.
            let ctx = egui::Context::default();
            let mut rect = egui::Rect::NOTHING;
            for _ in 0..2 {
                crate::ui::testing::run_on(&ctx, screen, vec![], |ui| {
                    rect = show_preview_panel(ui, layout, |ui| {
                        ui.label("preview");
                    });
                });
            }
            rect
        };
        for (screen, name) in [(wide, "wide"), (tall, "tall")] {
            let right = panel(screen, InspectorLayout::Horizontal);
            // Against the right edge, as tall as the room (its minimum width may pass the middle of a narrow one).
            assert!(right.right() > screen.right() - 20.0 && right.left() > screen.left() + 20.0 && right.height() > screen.height() * 0.9, "{name}: {right:?}");
            let below = panel(screen, InspectorLayout::Vertical);
            assert!(below.bottom() > screen.bottom() - 20.0 && below.top() > screen.top() + 20.0 && below.width() > screen.width() * 0.9, "{name}: {below:?}");
        }
        let auto = panel(wide, InspectorLayout::Auto);
        assert!(auto.height() > wide.height() * 0.9 && auto.width() < wide.width() * 0.9, "Auto on a wider room: right, {auto:?}");
        let auto = panel(tall, InspectorLayout::Auto);
        assert!(auto.width() > tall.width() * 0.9 && auto.height() < tall.height() * 0.9, "Auto on a taller room: below, {auto:?}");
    }

    /// What one window frame at `time` painted and asked for.
    struct BackdropFrame {
        /// The fill of the first shape that is the backdrop's mesh, its place among the shapes.
        backdrop: Option<usize>,
        /// Rects filled with the opaque panel colour.
        opaque: Vec<egui::Rect>,
        /// Rects filled with the stripes' colour, opaque ones and see-through ones.
        stripes: Vec<egui::Color32>,
        repaint: Duration,
    }

    fn backdrop_frame(ctx: &egui::Context, app: &mut LumenApp, time: f64, focused: bool, minimized: bool) -> BackdropFrame {
        let mut frame = eframe::Frame::_new_kittest();
        let mut input = egui::RawInput { time: Some(time), focused, screen_rect: Some(crate::ui::testing::SCREEN), ..Default::default() };
        input.viewports.entry(egui::ViewportId::ROOT).or_default().minimized = Some(minimized);
        let mut output = ctx.run_ui(input, |ui| eframe::App::ui(app, ui, &mut frame));
        output.textures_delta.clear();
        let panel = ctx.global_style().visuals.panel_fill;
        let faint = [ctx.global_style().visuals.faint_bg_color, egui::Color32::from_white_alpha(10)];
        let mut out = BackdropFrame { backdrop: None, opaque: Vec::new(), stripes: Vec::new(), repaint: output.viewport_output[&egui::ViewportId::ROOT].repaint_delay };
        for (place, clipped) in output.shapes.iter().enumerate() {
            match &clipped.shape {
                egui::Shape::Mesh(mesh) if mesh.vertices.len() > 500 => out.backdrop = out.backdrop.or(Some(place)),
                egui::Shape::Rect(r) if r.fill == panel => out.opaque.push(r.rect),
                egui::Shape::Rect(r) if faint.contains(&r.fill) => out.stripes.push(r.fill),
                _ => {}
            }
        }
        out
    }

    /// `backdrop_frame` from `time` on, until nothing asks for the next one at
    /// once: the islands fade in over egui's time, the icons land from their
    /// own thread, and egui repeats such a repaint once.
    fn settled_frame(ctx: &egui::Context, app: &mut LumenApp, time: f64, focused: bool, minimized: bool) -> BackdropFrame {
        for n in 0..400 {
            let drawn = backdrop_frame(ctx, app, time + f64::from(n) * 0.001, focused, minimized);
            if !drawn.repaint.is_zero() {
                return drawn;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        panic!("the window never stops asking for the next frame: {:?}", ctx.repaint_causes());
    }

    /// An app under `scheme` with the backdrop switch at `on`, the side panel
    /// and the preview open and Scroll Beyond Last Item on, settled.
    fn backdrop_app(name: &str, scheme: ui::theme::Scheme, on: bool) -> (egui::Context, LumenApp) {
        let (ctx, mut app, _) = app_in(name);
        app.schemes.scheme = scheme;
        app.schemes.apply(&ctx);
        app.appearance.animated_backdrop = on;
        app.appearance.apply(&ctx);
        app.sidebar_open = true;
        app.preview_open = true;
        app.behavior.overscroll = true;
        for n in 0..8 {
            settled_frame(&ctx, &mut app, 1.0 + f64::from(n) * 0.5, true, false);
        }
        (ctx, app)
    }

    /// Longer than the backdrop's frame, shorter than anything else the window waits for.
    const SOON: Duration = Duration::from_millis(100);

    #[test]
    fn the_backdrop_turns_the_panels_see_through_and_only_while_switched_on_under_aurora() {
        use ui::theme::Scheme;
        for (name, scheme, on) in [("app-backdrop-off", Scheme::Aurora, false), ("app-backdrop-other", Scheme::Lumen, true)] {
            let (ctx, mut app) = backdrop_app(name, scheme, on);
            let drawn = settled_frame(&ctx, &mut app, 6.0, true, false);
            assert_eq!(drawn.backdrop, None, "{scheme:?} {on}: no backdrop");
            assert!(drawn.opaque.len() >= 5, "{scheme:?} {on}: every panel opaque: {:?}", drawn.opaque);
            assert!(drawn.stripes.iter().all(|&c| c == ctx.global_style().visuals.faint_bg_color), "{scheme:?} {on}");
            assert!(drawn.repaint > SOON, "{scheme:?} {on}: nothing to move: {:?}", drawn.repaint);
        }
        let (ctx, mut app) = backdrop_app("app-backdrop-on", Scheme::Aurora, true);
        let drawn = settled_frame(&ctx, &mut app, 6.0, true, false);
        assert_eq!(drawn.backdrop, Some(0), "painted first, behind everything");
        assert_eq!(drawn.opaque, [], "no panel nor blank row hides it");
        assert!(!drawn.stripes.is_empty() && drawn.stripes.iter().all(|&c| c == egui::Color32::from_white_alpha(10)), "stripes and tabs let it through: {:?}", drawn.stripes);
        assert_eq!(ctx.global_style().visuals, Scheme::Aurora.visuals(egui::Theme::Dark), "the context's own colours stay");
        app.appearance.animated_backdrop = false;
        let drawn = backdrop_frame(&ctx, &mut app, 6.1, true, false);
        assert!(drawn.backdrop.is_none() && drawn.opaque.len() >= 5, "switched off: as before");
    }

    #[test]
    fn the_backdrop_asks_for_frames_only_while_it_moves() {
        use ui::theme::Scheme;
        let tick = Duration::from_secs_f64(1.0 / crate::appearance::BackdropMotion::Smooth.fps().unwrap());
        let (ctx, mut app) = backdrop_app("app-backdrop-repaint", Scheme::Aurora, true);
        let drawn = settled_frame(&ctx, &mut app, 6.0, true, false);
        assert!(!drawn.repaint.is_zero() && drawn.repaint <= tick + Duration::from_millis(2), "the next tick: {:?}", drawn.repaint);
        for (focused, minimized) in [(false, false), (true, true)] {
            // egui repeats an immediate repaint once: the second pass tells.
            let drawn = settled_frame(&ctx, &mut app, 7.0, focused, minimized);
            assert!(drawn.backdrop.is_some(), "the last picture stays");
            assert!(drawn.repaint > SOON, "focused {focused}, minimized {minimized}: {:?}", drawn.repaint);
        }
        app.appearance.animations = false;
        app.appearance.apply(&ctx);
        settled_frame(&ctx, &mut app, 8.0, true, false);
        let drawn = settled_frame(&ctx, &mut app, 8.5, true, false);
        assert!(drawn.backdrop.is_some() && drawn.repaint > SOON, "Animations off: still, {:?}", drawn.repaint);
    }

    /// A frame the way eframe runs it, `raw_input_hook` included: the texts drawn, with where.
    fn hooked_frame(ctx: &egui::Context, app: &mut LumenApp, events: Vec<egui::Event>) -> Vec<(String, egui::Rect)> {
        let mut frame = eframe::Frame::_new_kittest();
        let mut input = egui::RawInput { events, screen_rect: Some(crate::ui::testing::SCREEN), ..Default::default() };
        eframe::App::raw_input_hook(app, ctx, &mut input);
        let mut output = ctx.run_ui(input, |ui| eframe::App::ui(app, ui, &mut frame));
        output.textures_delta.clear();
        let mut texts = Vec::new();
        fn collect(shape: &egui::epaint::Shape, texts: &mut Vec<(String, egui::Rect)>) {
            match shape {
                egui::epaint::Shape::Text(t) => texts.push((t.galley.text().to_owned(), t.galley.rect.translate(t.pos.to_vec2()))),
                egui::epaint::Shape::Vec(shapes) => shapes.iter().for_each(|s| collect(s, texts)),
                _ => {}
            }
        }
        output.shapes.iter().for_each(|s| collect(&s.shape, &mut texts));
        texts
    }

    fn primary(at: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE }
    }

    /// `a.txt` selected by a click on its name, and where its row's Date text (an area
    /// that is neither the icon nor the name) is drawn.
    fn selected_a_with_its_date_area(name: &str) -> (egui::Context, LumenApp, PathBuf, egui::Pos2) {
        let (ctx, mut app, dir) = app_in(name);
        for _ in 0..3 {
            hooked_frame(&ctx, &mut app, vec![]);
        }
        let texts = hooked_frame(&ctx, &mut app, vec![]);
        let name_at = texts.iter().find(|(t, _)| t == "a.txt").expect("a.txt is drawn").1;
        let date = texts.iter().find(|(t, r)| t.starts_with("20") && r.center().y == name_at.center().y).expect("the row's Date is drawn").1;
        hooked_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(name_at.center())]);
        hooked_frame(&ctx, &mut app, vec![primary(name_at.center(), true)]);
        hooked_frame(&ctx, &mut app, vec![primary(name_at.center(), false)]);
        assert_eq!(app.tab.view.selection().iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["a.txt"], "the click picked it");
        (ctx, app, dir, date.center())
    }

    /// A right click at `at` as the mouse sends it, and the frames after it until a menu shows or a few pass.
    fn right_click(ctx: &egui::Context, app: &mut LumenApp, at: egui::Pos2) {
        let secondary = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Secondary, pressed, modifiers: egui::Modifiers::NONE };
        hooked_frame(ctx, app, vec![egui::Event::PointerMoved(at)]);
        hooked_frame(ctx, app, vec![secondary(true)]);
        hooked_frame(ctx, app, vec![secondary(false)]);
        for _ in 0..5 {
            hooked_frame(ctx, app, vec![]);
        }
        // Windows: the shell answers from its own thread.
        #[cfg(windows)]
        if app.menu_pending.is_some() {
            wait_for_menu(app);
        }
        hooked_frame(ctx, app, vec![]);
    }

    /// Issue #36.
    #[test]
    fn a_right_click_outside_the_open_menu_opens_the_menu_of_what_is_under_it() {
        let (ctx, mut app, dir) = app_in("app-menu-over-menu");
        for _ in 0..3 {
            hooked_frame(&ctx, &mut app, vec![]);
        }
        let texts = hooked_frame(&ctx, &mut app, vec![]);
        let at = |name: &str| texts.iter().find(|(t, _)| t == name).expect("the row is drawn").1.center();
        // The menu opens down from the click: a.txt, above b.txt, stays uncovered.
        right_click(&ctx, &mut app, at("b.txt"));
        assert!(app.context_menu.is_some());
        assert_eq!(selection_names(&app.tab.view), ["b.txt"]);

        right_click(&ctx, &mut app, at("a.txt"));
        assert_eq!(selection_names(&app.tab.view), ["a.txt"], "the row under the second click");
        assert_eq!(app.menu_entries.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["a.txt"]);
        assert!(menu_item(&app, &Command::Trash).is_some(), "its menu shows: {:?}", menu_labels(&app));

        // Inside the open menu a right click still does nothing.
        right_click(&ctx, &mut app, at("a.txt") + egui::vec2(20.0, 60.0));
        assert!(app.context_menu.is_some());
        assert_eq!(selection_names(&app.tab.view), ["a.txt"]);

        // A left click outside only closes it, as before.
        hooked_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(at("sub"))]);
        hooked_frame(&ctx, &mut app, vec![primary(at("sub"), true)]);
        hooked_frame(&ctx, &mut app, vec![primary(at("sub"), false)]);
        for _ in 0..5 {
            hooked_frame(&ctx, &mut app, vec![]);
        }
        assert!(app.context_menu.is_none());
        assert_eq!(selection_names(&app.tab.view), ["a.txt"], "the closing click picks nothing");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Escape, press and release, as the keyboard sends it.
    fn escape_keys() -> Vec<egui::Event> {
        key_press(egui::Key::Escape, egui::Modifiers::NONE)
    }

    // Windows' system drag is modal: its frames never see the cancelling Escape.
    #[cfg(not(windows))]
    #[test]
    fn escape_that_cancels_a_drag_out_keeps_the_selection() {
        let (ctx, mut app, dir, _) = selected_a_with_its_date_area("app-escape-drag-out-keeps");
        // The drag left for another app (X11, Wayland): egui's payload is gone, the other app has it.
        ui::dnd::hand_off(&ctx);
        hooked_frame(&ctx, &mut app, vec![]);
        hooked_frame(&ctx, &mut app, escape_keys());
        hooked_frame(&ctx, &mut app, vec![]);
        assert_eq!(app.tab.view.selection().iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["a.txt"], "Escape cancelled the drag, not the selection");
        let _ = std::fs::remove_dir_all(&dir);
    }

    // Windows' system drag is modal: its frames never see the cancelling Escape.
    #[cfg(not(windows))]
    #[test]
    fn the_drag_after_an_escape_that_cancelled_a_drag_out_drags_from_the_date_area() {
        let (ctx, mut app, dir, date) = selected_a_with_its_date_area("app-escape-drag-out-next");
        ui::dnd::hand_off(&ctx);
        hooked_frame(&ctx, &mut app, vec![]);
        hooked_frame(&ctx, &mut app, escape_keys());
        hooked_frame(&ctx, &mut app, vec![]);
        hooked_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(date)]);
        hooked_frame(&ctx, &mut app, vec![primary(date, true)]);
        hooked_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(date + egui::vec2(30.0, 40.0))]);
        hooked_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(date + egui::vec2(60.0, 80.0))]);
        let drag = egui::DragAndDrop::payload::<crate::drag::Drag>(&ctx).expect("the entries are dragged, not a band");
        assert_eq!(drag.paths, [dir.join("a.txt")]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn escape_with_no_drag_out_still_unselects_through_the_hook() {
        let (ctx, mut app, dir, _) = selected_a_with_its_date_area("app-escape-no-drag-out");
        hooked_frame(&ctx, &mut app, escape_keys());
        assert!(app.tab.view.selection().is_empty(), "nothing is dragged: Escape unselects as before");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn escape_while_the_compositor_still_holds_the_drag_out_keeps_the_selection() {
        let (ctx, mut app, dir, _) = selected_a_with_its_date_area("app-escape-wayland-held");
        app.wayland_dnd = crate::wayland_dnd::Receiver::with_drag_out();
        ui::dnd::hand_off(&ctx);
        hooked_frame(&ctx, &mut app, vec![]);
        hooked_frame(&ctx, &mut app, escape_keys());
        assert_eq!(app.tab.view.selection().len(), 1, "the compositor's drag is cancelled by it, not the selection");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_drag_out_the_compositor_ended_without_a_button_event_leaves_escape_to_the_list() {
        let (ctx, mut app, dir, _) = selected_a_with_its_date_area("app-escape-wayland-ended");
        app.wayland_dnd = crate::wayland_dnd::Receiver::with_drag_out();
        ui::dnd::hand_off(&ctx);
        hooked_frame(&ctx, &mut app, vec![]);
        // Dropped, finished or cancelled by the compositor: Lumen's pointer saw no release.
        app.wayland_dnd.end_drag_out();
        hooked_frame(&ctx, &mut app, vec![]);
        hooked_frame(&ctx, &mut app, escape_keys());
        assert!(app.tab.view.selection().is_empty(), "no drag is running: Escape unselects as before");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn an_x11_drag_out_that_ended_without_a_button_event_leaves_escape_to_the_list() {
        let (ctx, mut app, dir, _) = selected_a_with_its_date_area("app-escape-x11-ended");
        app.x11_dnd = crate::x11_dnd::Receiver::with_drag_out();
        ui::dnd::hand_off(&ctx);
        hooked_frame(&ctx, &mut app, vec![]);
        // The X thread ended the drag out: Lumen's pointer saw no release.
        app.x11_dnd.end_drag_out();
        hooked_frame(&ctx, &mut app, vec![]);
        hooked_frame(&ctx, &mut app, escape_keys());
        assert!(app.tab.view.selection().is_empty(), "no drag is running: Escape unselects as before");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn escape_while_the_x11_thread_still_carries_the_drag_out_keeps_the_selection() {
        let (ctx, mut app, dir, _) = selected_a_with_its_date_area("app-escape-x11-running");
        app.x11_dnd = crate::x11_dnd::Receiver::with_drag_out();
        ui::dnd::hand_off(&ctx);
        hooked_frame(&ctx, &mut app, vec![]);
        hooked_frame(&ctx, &mut app, escape_keys());
        assert!(!app.tab.view.selection().is_empty(), "the Escape cancels the drag out alone");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `app_in` with its settings, and so its layouts, kept in the folder.
    fn layouts_app(name: &str) -> (egui::Context, LumenApp, PathBuf) {
        let (ctx, mut app, dir) = app_in(name);
        app.config_path = Some(dir.join("config"));
        app.saved = app.settings(true);
        (ctx, app, dir)
    }

    fn tap(key: egui::Key) -> Vec<egui::Event> {
        [true, false].map(|pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE }).into()
    }

    /// ☰ ▸ Save Layout or Load Layout, `typed` into the box, then Enter.
    fn through_box(ctx: &egui::Context, app: &mut LumenApp, row: AppMenuEvent, typed: &str) {
        app.handle_menu(ctx, row);
        window_frame(ctx, app, vec![]);
        window_frame(ctx, app, vec![]);
        if !typed.is_empty() {
            window_frame(ctx, app, vec![egui::Event::Text(typed.into())]);
        }
        window_frame(ctx, app, tap(egui::Key::Enter));
    }

    fn stored(dir: &Path) -> Vec<Layout> {
        layouts::load(&dir.join("layouts")).unwrap()
    }

    fn kept(folder: PathBuf, filter: &str, flat: &[PathBuf]) -> LayoutTab {
        LayoutTab { folder, filter: filter.into(), flat: flat.to_vec() }
    }

    /// Writes a layout `name` of these `tabs` in the folder, as another window would.
    fn put_layout(dir: &Path, name: &str, tabs: Vec<LayoutTab>, active: usize) -> Layout {
        let layout = Layout { name: name.into(), tabs, active, ..Layout::default() };
        layouts::save(&dir.join("layouts"), layout.clone()).unwrap();
        layout
    }

    fn shown_names(app: &LumenApp) -> Vec<String> {
        app.tab.view.rows.iter().map(|&i| app.tab.view.entry(i).name.clone()).collect()
    }

    fn type_filter(ctx: &egui::Context, app: &mut LumenApp, text: &str) {
        for c in text.chars() {
            app.handle_action(ctx, Action::TypeChar(c));
        }
    }

    #[test]
    fn loading_a_layout_replaces_the_tabs_with_each_search_still_active() {
        let (ctx, mut app, dir) = layouts_app("app-layout-load");
        std::fs::write(dir.join("sub/inner.txt"), "I").unwrap();
        std::fs::write(dir.join("sub/other.md"), "O").unwrap();
        go_to(&ctx, &mut app, dir.join("sub"));
        type_filter(&ctx, &mut app, "inner");
        app.new_tab_at(&ctx, dir.clone());
        land(&mut app);
        app.handle_action(&ctx, Action::ToggleFlat);
        land_flat(&ctx, &mut app);
        type_filter(&ctx, &mut app, "inner");
        through_box(&ctx, &mut app, AppMenuEvent::SaveLayout, "Work");
        assert_eq!(stored(&dir)[0].tabs, [kept(dir.join("sub"), "inner", &[]), kept(dir.clone(), "inner", std::slice::from_ref(&dir))]);
        assert_eq!(stored(&dir)[0].active, 1);
        app.close_tab(&ctx, 0);
        app.new_tab_at(&ctx, dir.join("sub"));
        land(&mut app);
        app.new_tab_at(&ctx, dir.clone());
        land(&mut app);
        app.notice = None;

        through_box(&ctx, &mut app, AppMenuEvent::LoadLayout, "");
        assert!(!app.layout_box.is_open());
        assert_eq!((app.tab_folders(), app.active), (vec![dir.join("sub"), dir.clone()], 1), "replaced");
        assert_eq!(app.tab.lister.last_requested(), Some(dir.clone()), "the one on screen lists at once");
        assert!(app.tabs[0].as_ref().is_some_and(|tab| tab.lister.last_requested().is_none()), "the other when first shown");
        assert_eq!(app.notice, None, "no folder was gone");
        land(&mut app);
        land_flat(&ctx, &mut app);
        assert!(app.tab.view.is_flat());
        assert_eq!((app.tab.view.filter(), shown_names(&app)), ("inner", vec!["inner.txt".to_owned()]));
        assert_eq!(app.tab.view.selected, Some(0));
        assert!(app.tab.history.back_target().is_none(), "a fresh history");

        app.select_tab(&ctx, 0);
        land(&mut app);
        assert!(!app.tab.view.is_flat());
        assert_eq!((app.tab.view.filter(), shown_names(&app)), ("inner", vec!["inner.txt".to_owned()]));
        assert_eq!(app.tab.view.selected, Some(0), "its first listing lands on the first row");
    }

    #[test]
    fn a_background_tab_of_a_layout_is_flattened_when_first_shown() {
        let (ctx, mut app, dir) = layouts_app("app-layout-flat-behind");
        std::fs::write(dir.join("sub/inner.txt"), "I").unwrap();
        put_layout(&dir, "Flat", vec![kept(dir.join("sub"), "", &[]), kept(dir.clone(), "txt", std::slice::from_ref(&dir))], 0);
        through_box(&ctx, &mut app, AppMenuEvent::LoadLayout, "");
        land(&mut app);
        app.select_tab(&ctx, 1);
        land(&mut app);
        land_flat(&ctx, &mut app);
        assert!(app.tab.view.is_flat());
        let mut names = shown_names(&app);
        names.sort();
        assert_eq!(names, ["a.txt", "b.txt", "inner.txt"]);
        assert_eq!(app.tab.view.selected, Some(0));
    }

    #[test]
    fn a_restored_tab_first_shown_lands_on_its_first_row() {
        let (mut app, dir) = started_with("app-restore-first-row", Startup::LastSession, |_| Start::Restore);
        std::fs::write(dir.join("a/file.txt"), "F").unwrap();
        app.select_tab(&egui::Context::default(), 0);
        land(&mut app);
        assert_eq!(app.tab.view.selected, Some(0));
    }

    #[test]
    fn the_tabs_of_a_loaded_layout_take_the_windows_settings_and_each_folders_view() {
        let (ctx, mut app, dir) = layouts_app("app-layout-settings");
        let by_size = Sort { column: SortColumn::Size, descending: true };
        app.folder_views.set(&dir.join("sub"), crate::folder_views::Scope::Folder, Look { view: Default::default(), sort: by_size });
        let rules = app.folder_views.clone();
        put_layout(&dir, "L", vec![kept(dir.join("sub"), "", &[]), kept(dir.clone(), "", &[])], 0);
        app.tab.view.sort_by(SortColumn::Modified);
        app.tab.view.show_hidden = true;
        app.tab.view.show_system = true;
        app.behavior.show_system = true;
        app.filter_mode = Some(false);
        through_box(&ctx, &mut app, AppMenuEvent::LoadLayout, "");
        assert_eq!(app.filter_mode, None, "the Ctrl+F mode ends");
        land(&mut app);
        assert!(app.tab.view.show_hidden && app.tab.view.show_system);
        assert_eq!(app.tab.view.sort, by_size, "the folder's rule");
        assert!(app.visits.list().iter().any(|visit| visit.path == dir.join("sub")), "visited as any navigation");
        app.select_tab(&ctx, 1);
        land(&mut app);
        assert!(app.tab.view.show_hidden);
        assert_eq!(app.tab.view.sort, Sort::default(), "the default, not the old tab's");
        assert_eq!(app.folder_views, rules, "nothing of the old tab is kept for another folder");
    }

    #[test]
    fn a_folder_that_is_gone_opens_its_parent_without_its_search_and_is_told() {
        let (ctx, mut app, dir) = layouts_app("app-layout-gone");
        let gone = dir.join("sub/gone");
        let tabs = vec![kept(gone.join("deeper"), "x", std::slice::from_ref(&gone)), kept(dir.join("sub"), "y", &[dir.join("sub"), gone.clone()])];
        put_layout(&dir, "L", tabs, 1);
        through_box(&ctx, &mut app, AppMenuEvent::LoadLayout, "");
        assert_eq!(app.tab_folders(), [dir.join("sub"), dir.join("sub")]);
        assert_eq!((app.tab.view.filter(), app.tab.view.flat_roots()), ("y", &[dir.join("sub")][..]), "a gone root alone is dropped");
        let replaced = app.tabs[0].as_ref().unwrap();
        assert_eq!((replaced.view.filter(), replaced.view.is_flat()), ("", false));
        assert_eq!(app.notice.as_deref(), Some("Layout “L” loaded; folders that are gone were replaced"));
    }

    #[test]
    fn this_pc_and_the_recycle_bin_stay_in_a_layout_on_windows() {
        let home = Path::new("/nowhere-home");
        let markers = [kept(places::this_pc(), "c", &[]), kept(places::recycle_bin(), "", &[])];
        assert_eq!(layout_tabs(&markers, home, true), (markers.to_vec(), false));
        assert_eq!(layout_tabs(&markers, home, false), (vec![kept(home.into(), "", &[]), kept(home.into(), "", &[])], true));
    }

    #[test]
    fn saving_a_name_creates_it_or_updates_the_one_it_names_and_says_which() {
        let (ctx, mut app, dir) = layouts_app("app-layout-save");
        app.window = Some([900.0, 600.0]);
        app.maximized = true;
        through_box(&ctx, &mut app, AppMenuEvent::SaveLayout, "Work");
        assert_eq!(app.notice.as_deref(), Some("Layout “Work” saved"));
        let first = stored(&dir).remove(0);
        assert_eq!((first.window, first.maximized), (Some([900.0, 600.0]), true));
        // Another window saved one meanwhile.
        put_layout(&dir, "Theirs", vec![kept(dir.clone(), "", &[])], 0);
        go_to(&ctx, &mut app, dir.join("sub"));
        through_box(&ctx, &mut app, AppMenuEvent::SaveLayout, "wORK");
        assert_eq!(app.notice.as_deref(), Some("Layout “Work” updated"));
        assert_eq!(app.active_layout.as_deref(), Some("Work"));
        let names: Vec<String> = stored(&dir).iter().map(|l| l.name.clone()).collect();
        assert_eq!(names, ["Work", "Theirs"], "its name and place kept, the other window's too");
        assert_eq!(stored(&dir)[0].tabs, [kept(dir.join("sub"), "", &[])]);
        // The update icon asks for the same.
        app.new_tab_at(&ctx, dir.clone());
        app.handle_layout(&ctx, LayoutEvent::Save("Work".into()));
        assert_eq!((stored(&dir)[0].tabs.len(), stored(&dir)[0].active), (2, 1), "a tab still listing too");
    }

    #[test]
    fn a_tab_never_shown_is_saved_with_its_search() {
        let (ctx, mut app, dir) = layouts_app("app-layout-resave");
        let tabs = vec![kept(dir.clone(), "a", &[]), kept(dir.join("sub"), "b", &[dir.join("sub")])];
        put_layout(&dir, "L", tabs.clone(), 0);
        through_box(&ctx, &mut app, AppMenuEvent::LoadLayout, "");
        through_box(&ctx, &mut app, AppMenuEvent::SaveLayout, "Copy");
        assert_eq!(stored(&dir)[1].tabs, tabs);
    }

    #[test]
    fn deleting_a_layout_asks_and_either_answer_brings_the_list_back() {
        let (ctx, mut app, dir) = layouts_app("app-layout-delete");
        through_box(&ctx, &mut app, AppMenuEvent::SaveLayout, "Other");
        through_box(&ctx, &mut app, AppMenuEvent::SaveLayout, "Work");
        for (answer, left) in [(egui::Key::Escape, 2), (egui::Key::Enter, 1)] {
            app.handle_layout(&ctx, LayoutEvent::Delete("Work".into()));
            let dialog = app.dialog.as_ref().expect("asked first");
            assert_eq!(dialog.message(), "Delete the layout “Work”?");
            assert!(dialog.danger() && dialog.yes_label() == "Delete");
            window_frame(&ctx, &mut app, vec![]);
            assert_eq!(stored(&dir).len(), 2, "not before the answer");
            window_frame(&ctx, &mut app, tap(answer));
            assert!(app.dialog.is_none() && app.layout_box.is_open(), "{answer:?}: the list again");
            assert_eq!(stored(&dir).len(), left, "{answer:?}");
            window_frame(&ctx, &mut app, tap(egui::Key::Escape));
        }
        assert_eq!(app.active_layout, None, "the active one is gone");
        assert_eq!(app.notice.as_deref(), Some("Layout “Work” deleted"));
        through_box(&ctx, &mut app, AppMenuEvent::SaveLayout, "Kept");
        app.handle_layout(&ctx, LayoutEvent::Delete("Other".into()));
        app.answer_dialog(&ctx, Confirm::Yes);
        assert_eq!(app.active_layout.as_deref(), Some("Kept"), "another one deleted");
    }

    #[test]
    fn the_box_keeps_the_keys_from_the_list() {
        let (ctx, mut app, _dir) = layouts_app("app-layout-keys");
        app.handle_menu(&ctx, AppMenuEvent::LoadLayout);
        window_frame(&ctx, &mut app, vec![]);
        assert!(app.overlay_open());
        window_frame(&ctx, &mut app, tap(egui::Key::Delete));
        assert!(app.dialog.is_none());
    }

    #[test]
    fn the_enter_that_chose_the_menu_row_does_not_act_in_the_box() {
        let (ctx, mut app, dir) = layouts_app("app-layout-menu-enter");
        put_layout(&dir, "L", vec![kept(dir.join("sub"), "", &[])], 0);
        app.handle_action(&ctx, Action::AppMenu);
        window_frame(&ctx, &mut app, vec![]);
        window_frame(&ctx, &mut app, tap(egui::Key::ArrowDown));
        window_frame(&ctx, &mut app, vec![]);
        window_frame(&ctx, &mut app, tap(egui::Key::Enter));
        window_frame(&ctx, &mut app, vec![]);
        assert!(app.layout_box.is_open(), "Load Layout opened and nothing was chosen in it");
        assert_eq!(app.tab_folders(), [dir]);
    }

    #[test]
    fn without_a_settings_folder_layouts_say_so_and_write_nothing() {
        let (ctx, mut app, dir) = app_in("app-layout-nowhere");
        for row in [AppMenuEvent::SaveLayout, AppMenuEvent::LoadLayout] {
            app.handle_menu(&ctx, row);
            assert!(!app.layout_box.is_open());
            assert_eq!(app.tab.view.error.take().as_deref(), Some("Layouts cannot be kept: settings are not being saved"));
        }
        app.handle_layout(&ctx, LayoutEvent::Save("W".into()));
        assert!(app.tab.view.error.is_some() && app.active_layout.is_none());
        assert!(!dir.join("layouts").exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_layouts_file_that_cannot_be_read_is_told_and_left_alone() {
        use std::os::unix::fs::PermissionsExt;
        let (ctx, mut app, dir) = layouts_app("app-layout-unreadable");
        let path = dir.join("layouts");
        put_layout(&dir, "Kept", vec![kept(dir.clone(), "", &[])], 0);
        let before = std::fs::read(&path).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
        let mut errors = Vec::new();
        for row in [AppMenuEvent::LoadLayout, AppMenuEvent::SaveLayout] {
            app.handle_menu(&ctx, row);
            errors.push((app.layout_box.is_open(), app.tab.view.error.take().unwrap_or_default()));
        }
        app.handle_layout(&ctx, LayoutEvent::Save("Kept".into()));
        let saving = app.tab.view.error.take().unwrap_or_default();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(errors.iter().all(|(open, error)| !open && error.starts_with("Cannot read layouts: ")), "{errors:?}");
        assert!(saving.starts_with("Cannot save layouts: "), "{saving}");
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }

    #[test]
    fn the_active_layout_is_forgotten_on_closing() {
        let (ctx, mut app, dir) = layouts_app("app-layout-restart");
        through_box(&ctx, &mut app, AppMenuEvent::SaveLayout, "Work");
        app.save_settings(true);
        let written = std::fs::read_to_string(dir.join("config")).unwrap();
        assert!(!written.contains("layout ="), "{written}");
        // A restored session has no searches: updating from it would erase the saved ones.
        let config = Config::load(&dir.join("config")).unwrap();
        let settings = Settings { config, path: Some(dir.join("config")), error: None };
        let mut restarted = LumenApp::start(&ctx, Start::Restore, &dir, false, settings);
        assert_eq!(restarted.active_layout, None);
        restarted.handle_menu(&ctx, AppMenuEvent::LoadLayout);
        window_frame(&ctx, &mut restarted, vec![]);
        let texts = window_frame(&ctx, &mut restarted, vec![]);
        assert!(texts.iter().any(|t| t == "Work") && !texts.iter().any(|t| t == "Active"), "{texts:?}");
    }

    /// Enter going down, or repeating while held; no release.
    fn enter_down(repeat: bool) -> Vec<egui::Event> {
        vec![egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat, modifiers: egui::Modifiers::NONE }]
    }

    #[test]
    fn an_enter_held_since_the_question_or_the_menu_loads_nothing() {
        let (ctx, mut app, dir) = layouts_app("app-layout-held-enter");
        put_layout(&dir, "A", vec![kept(dir.join("sub"), "", &[])], 0);
        put_layout(&dir, "B", vec![kept(dir.join("sub"), "", &[])], 0);
        app.handle_layout(&ctx, LayoutEvent::Delete("A".into()));
        window_frame(&ctx, &mut app, vec![]);
        window_frame(&ctx, &mut app, enter_down(false));
        assert_eq!(stored(&dir).len(), 1, "that Enter answered the question");
        for _ in 0..3 {
            window_frame(&ctx, &mut app, enter_down(true));
        }
        assert!(app.layout_box.is_open());
        assert_eq!(app.tab_folders(), std::slice::from_ref(&dir));
        window_frame(&ctx, &mut app, tap(egui::Key::Escape));

        let (ctx, mut app, dir) = layouts_app("app-layout-held-menu-enter");
        put_layout(&dir, "A", vec![kept(dir.join("sub"), "", &[])], 0);
        app.handle_action(&ctx, Action::AppMenu);
        window_frame(&ctx, &mut app, vec![]);
        window_frame(&ctx, &mut app, tap(egui::Key::ArrowDown));
        window_frame(&ctx, &mut app, vec![]);
        window_frame(&ctx, &mut app, enter_down(false));
        for _ in 0..3 {
            window_frame(&ctx, &mut app, enter_down(true));
        }
        assert!(app.layout_box.is_open(), "Load Layout opened and nothing was chosen in it");
        assert_eq!(app.tab_folders(), [dir]);
    }

    #[cfg(unix)]
    #[test]
    fn tabs_that_cannot_be_kept_are_told() {
        let (ctx, mut app, dir) = layouts_app("app-layout-omitted");
        let bad = dir.join("bad\nname");
        std::fs::create_dir(&bad).unwrap();
        app.new_tab_at(&ctx, bad.clone());
        land(&mut app);
        through_box(&ctx, &mut app, AppMenuEvent::SaveLayout, "W");
        assert_eq!(app.notice.as_deref(), Some("Layout “W” saved; 1 tab could not be kept"));
        app.new_tab_at(&ctx, bad);
        land(&mut app);
        app.handle_layout(&ctx, LayoutEvent::Save("W".into()));
        assert_eq!(app.notice.as_deref(), Some("Layout “W” updated; 2 tabs could not be kept"));
        assert_eq!(stored(&dir)[0].tabs, [kept(dir, "", &[])]);
    }

    #[cfg(unix)]
    #[test]
    fn a_delete_that_fails_brings_the_list_back_with_its_error() {
        use std::os::unix::fs::PermissionsExt;
        let (ctx, mut app, dir) = app_in("app-layout-delete-fails");
        let settings = dir.join("settings");
        std::fs::create_dir(&settings).unwrap();
        app.config_path = Some(settings.join("config"));
        put_layout(&settings, "Kept", vec![kept(dir.clone(), "", &[])], 0);
        let before = std::fs::read(settings.join("layouts")).unwrap();
        app.handle_layout(&ctx, LayoutEvent::Delete("Kept".into()));
        std::fs::set_permissions(&settings, std::fs::Permissions::from_mode(0o500)).unwrap();
        app.answer_dialog(&ctx, Confirm::Yes);
        std::fs::set_permissions(&settings, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(app.layout_box.is_open());
        let error = app.tab.view.error.clone().unwrap_or_default();
        assert!(error.starts_with("Cannot save layouts: "), "{error}");
        assert_eq!(std::fs::read(settings.join("layouts")).unwrap(), before);
    }

    #[test]
    fn a_move_running_goes_on_after_a_layout_is_loaded() {
        let (ctx, mut app, dir) = layouts_app("app-layout-job");
        put_layout(&dir, "L", vec![kept(dir.join("sub"), "", &[])], 0);
        app.clipboard = Some(Clip { paths: vec![dir.join("a.txt")], mode: Mode::Move });
        app.paste_into(&ctx, dir.join("sub"));
        assert!(app.job.is_some());
        through_box(&ctx, &mut app, AppMenuEvent::LoadLayout, "");
        wait_paste(&ctx, &mut app);
        land(&mut app);
        assert!(dir.join("sub/a.txt").exists() && !dir.join("a.txt").exists());
        assert_eq!(app.active_layout.as_deref(), Some("L"));
        assert_eq!(app.tab_folders(), [dir.join("sub")]);
        assert_eq!(shown_names(&app), ["a.txt"]);
    }

    /// One frame on a window that is `maximized` or not, on a screen of `monitor`
    /// size, at `time`; the size and maximize commands it sent.
    fn layout_commands(ctx: &egui::Context, app: &mut LumenApp, maximized: bool, monitor: Option<egui::Vec2>, time: f64, load: Option<&Layout>) -> Vec<egui::ViewportCommand> {
        let mut input = egui::RawInput { time: Some(time), ..Default::default() };
        let info = input.viewports.entry(egui::ViewportId::ROOT).or_default();
        info.maximized = Some(maximized);
        info.monitor_size = monitor;
        let mut output = ctx.run_ui(input, |ui| {
            if let Some(layout) = load {
                app.handle_layout(ui.ctx(), LayoutEvent::Load(layout.clone()));
            }
            app.end_frame(ui.ctx());
        });
        output.textures_delta.clear();
        let commands = output.viewport_output.remove(&egui::ViewportId::ROOT).map(|v| v.commands).unwrap_or_default();
        commands.into_iter().filter(|c| matches!(c, egui::ViewportCommand::InnerSize(_) | egui::ViewportCommand::Maximized(_))).collect()
    }

    fn sized(dir: &Path, window: Option<[f32; 2]>, maximized: bool) -> Layout {
        Layout { name: "L".into(), window, maximized, tabs: vec![kept(dir.to_path_buf(), "", &[])], ..Layout::default() }
    }

    fn inner(w: f32, h: f32) -> egui::ViewportCommand {
        egui::ViewportCommand::InnerSize(egui::vec2(w, h))
    }

    #[test]
    fn a_loaded_layout_sizes_the_window_unzoomed_and_within_the_screen() {
        let (ctx, mut app, dir) = app_in("app-layout-size");
        let mut sizes = |zoom: f32, monitor: Option<egui::Vec2>, window: [f32; 2]| {
            ctx.set_zoom_factor(zoom);
            layout_commands(&ctx, &mut app, false, monitor, 0.0, None);
            layout_commands(&ctx, &mut app, false, monitor, 1.0, Some(&sized(&dir, Some(window), false)))
        };
        assert_eq!(sizes(1.25, None, [1000.0, 700.0]), [inner(800.0, 560.0)]);
        assert_eq!(sizes(1.0, Some(egui::vec2(800.0, 600.0)), [2000.0, 1200.0]), [inner(720.0, 540.0)], "room for the system's bars");
        assert_eq!(sizes(2.0, Some(egui::vec2(960.0, 540.0)), [2000.0, 900.0]), [inner(864.0, 450.0)], "only the side that does not fit");
        assert_eq!(sizes(1.0, Some(egui::vec2(400.0, 300.0)), [900.0, 600.0]), [inner(480.0, 320.0)], "no smaller than the window's least");
    }

    #[test]
    fn a_maximized_layout_maximizes_and_one_with_no_size_leaves_it() {
        let (ctx, mut app, dir) = app_in("app-layout-maximized");
        let max = egui::ViewportCommand::Maximized;
        assert_eq!(layout_commands(&ctx, &mut app, false, None, 0.0, Some(&sized(&dir, Some([900.0, 600.0]), true))), [max(true)]);
        assert_eq!(layout_commands(&ctx, &mut app, false, None, 1.0, Some(&sized(&dir, None, false))), []);
        assert_eq!(layout_commands(&ctx, &mut app, true, None, 2.0, Some(&sized(&dir, None, false))), [max(false)]);
        assert_eq!(layout_commands(&ctx, &mut app, false, None, 2.1, None), []);
    }

    #[test]
    fn a_maximized_window_takes_the_size_once_it_is_restored_or_gives_up() {
        let (ctx, mut app, dir) = app_in("app-layout-unmaximize");
        let layout = sized(&dir, Some([900.0, 600.0]), false);
        let restore = [egui::ViewportCommand::Maximized(false)];
        assert_eq!(layout_commands(&ctx, &mut app, true, None, 10.0, Some(&layout)), restore, "a size is ignored while maximized");
        assert_eq!(layout_commands(&ctx, &mut app, true, None, 10.5, None), []);
        assert_eq!(layout_commands(&ctx, &mut app, false, None, 11.0, None), [inner(900.0, 600.0)]);
        assert_eq!(layout_commands(&ctx, &mut app, false, None, 11.1, None), [], "once");
        assert_eq!(layout_commands(&ctx, &mut app, true, None, 20.0, Some(&layout)), restore);
        assert_eq!(layout_commands(&ctx, &mut app, true, None, 22.1, None), []);
        assert_eq!(layout_commands(&ctx, &mut app, false, None, 30.0, None), [], "given up");
    }

    #[test]
    fn the_window_opened_larger_than_the_screen_is_fitted_once_the_screen_is_known() {
        let (ctx, mut app, _) = app_in("app-window-fit-screen");
        let frame = |app: &mut LumenApp, size: [f32; 2], maximized: bool, monitor: Option<[f32; 2]>| {
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size.into());
            let mut input = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
            let info = input.viewports.entry(egui::ViewportId::ROOT).or_default();
            (info.maximized, info.monitor_size) = (Some(maximized), monitor.map(Into::into));
            let mut output = ctx.run_ui(input, |ui| app.end_frame(ui.ctx()));
            output.textures_delta.clear();
            let commands = output.viewport_output.remove(&egui::ViewportId::ROOT).map(|v| v.commands).unwrap_or_default();
            commands.into_iter().filter(|c| matches!(c, egui::ViewportCommand::InnerSize(_))).collect::<Vec<_>>()
        };
        let small = Some([1000.0, 600.0]);
        assert_eq!(frame(&mut app, [1400.0, 500.0], false, small), [], "not asked for: X11 and Windows");
        app.fit_screen_at_start();
        assert_eq!(frame(&mut app, [1400.0, 500.0], false, None), [], "the screen is not known yet");
        assert_eq!(frame(&mut app, [1000.0, 600.0], true, small), [], "maximized: left until it is restored");
        assert_eq!(frame(&mut app, [1400.0, 500.0], false, small), [inner(900.0, 500.0)], "only the side that does not fit");
        assert_eq!(frame(&mut app, [1400.0, 500.0], false, small), [], "once: the user may enlarge it later");
        app.fit_screen_at_start();
        assert_eq!(frame(&mut app, [1000.0, 600.0], false, small), [], "it fits: left as it was");
        assert_eq!(frame(&mut app, [1400.0, 500.0], false, small), [], "and not looked at again");
        // Font Size 20 zooms to 2: a screen of 500x300 zoomed points is 1000x600.
        ctx.set_zoom_factor(2.0);
        frame(&mut app, [450.0, 250.0], false, None);
        app.fit_screen_at_start();
        assert_eq!(frame(&mut app, [450.0, 250.0], false, Some([500.0, 300.0])), [], "900x500 fits in 1000x600");
        app.fit_screen_at_start();
        assert_eq!(frame(&mut app, [700.0, 250.0], false, Some([500.0, 300.0])), [inner(450.0, 250.0)]);
    }

    #[test]
    fn the_made_up_size_of_a_first_zoomed_frame_is_not_remembered() {
        // Wayland: no inner_rect. A Font Size set before the first frame makes
        // egui draw it on a rect of its own, 10000 points wide, not the window's.
        let (ctx, mut app, _) = app_in("app-window-first-zoom");
        app.window = Some([900.0, 600.0]);
        ctx.set_zoom_factor(0.8);
        let mut frame = |maximized: bool| {
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 700.0));
            let mut input = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
            input.viewports.entry(egui::ViewportId::ROOT).or_default().maximized = Some(maximized);
            ctx.run_ui(input, |ui| app.end_frame(ui.ctx())).drop_without_applying_deltas();
            app.window
        };
        assert_eq!(frame(false), Some([900.0, 600.0]), "the first frame tells nothing");
        assert_eq!(frame(true), Some([900.0, 600.0]), "maximized right after: the size it restores to is kept");
        assert_eq!(frame(false), Some([800.0, 560.0]));
    }

    #[test]
    fn the_window_size_is_known_where_the_system_tells_no_position() {
        // Wayland: no inner_rect, only the size egui draws on.
        let (ctx, mut app, dir) = app_in("app-window-wayland");
        let mut frame = |size: egui::Vec2, minimized: bool| {
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
            let mut input = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
            let viewport = input.viewports.entry(egui::ViewportId::ROOT).or_default();
            (viewport.maximized, viewport.minimized) = (Some(false), Some(minimized));
            ctx.run_ui(input, |ui| app.end_frame(ui.ctx())).drop_without_applying_deltas();
            app.window
        };
        assert_eq!(frame(egui::vec2(700.0, 500.0), false), Some([700.0, 500.0]));
        assert_eq!(frame(egui::vec2(160.0, 28.0), true), Some([700.0, 500.0]), "a minimized window keeps its size");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
