//! The folder on screen: its entries, the rows shown, the filter and the selection.

use super::*;

/// How the table should bring the selection into view on the next frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scroll {
    /// Short glide, for keyboard moves within the list.
    Smooth,
    /// Jump, for when the whole list changes (new folder, Ctrl+H); animating
    /// there makes rows appear to trickle in.
    Instant,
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
    pub(super) layout_generation: u64,
    /// Index into `rows`; outlined only while `unselected`.
    pub selected: Option<usize>,
    /// A click on the empty space unselected everything: the cursor stays on
    /// `selected`, outlined, but nothing is selected until a click or a key.
    pub(super) unselected: bool,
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
    pub(super) filter: String,
    /// Folder totals computed with Alt+R, by path. Kept while the folder
    /// stays on screen, dropped when another folder is shown.
    pub totals: HashMap<PathBuf, Totals>,
    /// Entries picked with Ctrl+A, Ctrl+click or Shift, by path so a refresh,
    /// a sort or the filter does not move them (and two unfolded folders can
    /// hold the same name). Only the rows shown count.
    /// Empty: the selection is the cursor row alone.
    pub(super) picks: HashSet<PathBuf>,
    /// While a Shift band is dragged: what was selected before it, kept
    /// under the rows it touches.
    pub(super) band_base: Option<HashSet<PathBuf>>,
    /// Entry a Shift range starts from.
    pub(super) anchor: Option<PathBuf>,
    /// The Tree view's unfolded folders.
    pub tree: Tree,
    /// What the unfolded folders hold, as the rows show it: `rows` index it
    /// after `entries`.
    pub(super) kids: Vec<Entry>,
    /// How deep each row is, as `rows`; empty (all 0) outside the Tree view.
    pub(super) depths: Vec<usize>,
    /// An entry inside an unfolded folder to select once that folder's read
    /// lands (a renamed child is not listed under its new name before).
    pub(super) want: Option<PathBuf>,
    /// Ctrl+E: the folders whose contents are listed all the way down, with
    /// the folder's own entries (the folder itself for all of it). Empty: not flattened.
    pub(super) flat: Vec<PathBuf>,
    /// What the walk of `flat` found, once it landed.
    pub(super) flat_found: Vec<Entry>,
    /// Flattened, `kids` holds `entries` and `flat_found` merged: a filter, a
    /// sort or Ctrl+H lays the rows out without merging them again.
    pub(super) merged: bool,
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
    pub(super) fn flat_order(&self) -> FlatOrder {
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
    pub(super) fn fits(&self, rows: &FlatRows) -> bool {
        rows.generation == self.layout_generation
    }

    /// Shows a finished walk whose `rows` fit the view ([`View::fits`]). The
    /// cursor stays on its entry, or on its row when that is not listed.
    pub(super) fn show_flat(&mut self, rows: FlatRows) {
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
    pub(super) fn row_of_name(&self, name: &str) -> Option<usize> {
        // Flattened, every row is at depth 0: one from a subfolder can share the name.
        (0..self.rows.len()).find(|&row| {
            let entry = self.entry(self.rows[row]);
            self.depth(row) == 0 && entry.name == name && (!self.is_flat() || entry.path.parent() == Some(self.current.as_path()))
        })
    }

    pub(super) fn row_of_path(&self, path: &Path) -> Option<usize> {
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
