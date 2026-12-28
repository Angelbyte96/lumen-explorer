//! The flattened view (Ctrl+E): what the subfolders hold listed with the folder's own.

use super::*;

/// The folders to flatten after Ctrl+E, from those flattened now (`roots`)
/// and the folders picked: none picked, all of `current` or nothing; picked
/// ones all listed already, those taken out; else those added.
pub(super) fn next_flat(roots: &[PathBuf], current: &Path, picked: &[PathBuf]) -> Vec<PathBuf> {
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
pub(super) struct FlatOrder {
    /// The view's `layout_generation` it was taken at.
    pub(super) generation: u64,
    pub(super) current: PathBuf,
    pub(super) entries: Vec<Entry>,
    pub(super) totals: HashMap<PathBuf, Totals>,
    pub(super) filters: Filters,
    pub(super) filter: String,
    pub(super) sort: Sort,
}

/// A finished walk and its rows, ready to show.
pub(super) struct FlatRows {
    pub(super) generation: u64,
    pub(super) walk: fs::flat::Walk,
    /// Every entry listed, and the rows that index it: a [`View`]'s own.
    pub(super) kids: Vec<Entry>,
    pub(super) rows: Vec<usize>,
}

impl FlatOrder {
    pub(super) fn lay_out(self, walk: fs::flat::Walk) -> FlatRows {
        let kids = flat_entries(&self.entries, &walk.found, &self.current);
        let rows = flat_rows(self.entries.len(), &kids, &self.totals, self.filters, &self.filter, self.sort);
        FlatRows { generation: self.generation, walk, kids, rows }
    }
}

/// The rows of a flattened view: `kids` ([`flat_entries`]) filtered and
/// sorted, indexed after the folder's `own` entries.
pub(super) fn flat_rows(own: usize, kids: &[Entry], totals: &HashMap<PathBuf, Totals>, filters: Filters, filter: &str, sort: Sort) -> Vec<usize> {
    let mut rows = visible_rows(kids, totals, filters, filter, sort);
    rows.iter_mut().for_each(|row| *row += own);
    rows
}

/// Own entries up to which a listing of the folder is always put in place.
pub(super) const MANY_OWN: usize = 10_000;

/// Entries from which freeing a list takes long enough to be noticed.
pub(super) const FREE_ASIDE: usize = 100_000;

/// Drops `old`, on another thread when it is long: millions of entries take a
/// good part of a second.
pub(super) fn free_aside(old: Vec<Entry>) {
    if old.len() >= FREE_ASIDE {
        std::thread::spawn(move || drop(old));
    }
}

#[cfg(test)]
thread_local! {
    /// How many times this thread merged everything a flattened view lists.
    pub(super) static MERGED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The entries of a flattened view: the folder's own (as listed, fresher
/// than the walk's) and what the walk found inside its subfolders, in the
/// lister's order (folders first, by name) so `visible_rows` can rely on it.
/// What a hidden folder holds is hidden with it, so Ctrl+H hides it too, and
/// what a protected (hidden and system) folder holds is protected with it,
/// so the search's Show System Files rule covers the whole subtree.
pub(super) fn flat_entries(entries: &[Entry], found: &[Entry], current: &Path) -> Vec<Entry> {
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
pub(super) fn flat_key(e: &Entry) -> (bool, String, String) {
    (!e.is_dir, e.name.to_lowercase(), e.path.to_string_lossy().to_lowercase())
}

/// Whether what `folder`, below `current`, holds is inside a hidden folder or a
/// protected one: what the folders between `current` and it pass down, as the
/// walk found them. A dot-named folder counts as hidden too, like the lister's
/// own rule, so the walk need not have listed it. Each folder's answer is kept
/// in `known`, so a deep tree is not climbed again from every folder in it.
pub(super) fn inherited_attributes<'a>(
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

impl LumenApp {
    /// Starts the walk the flattened view is waiting for.
    pub(super) fn walk_flat(&mut self, ctx: &egui::Context) {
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
    pub(super) fn walking(&self) -> Option<String> {
        self.tab.flattener.as_ref().map(|f| ui::status_bar::walking_text(f.found()))
    }

    /// Stops the running flatten walk; the folder is listed alone again.
    /// `false` when there was none.
    pub(super) fn cancel_flat(&mut self, ctx: &egui::Context) -> bool {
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

    /// Starts reading again, in the background, the folders of a flattened
    /// view that `changed`. Only the ones the view lists count (what is in a
    /// new folder is walked with the folder holding it).
    pub(super) fn start_reread(&mut self, ctx: &egui::Context, changed: &HashSet<PathBuf>, touched: &HashSet<PathBuf>) {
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
    pub(super) fn poll_reread(&mut self) {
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

    /// Shows the flatten walk once it is done. Its rows come laid out: here,
    /// a huge folder would freeze the window for seconds.
    pub(super) fn poll_flat(&mut self, ctx: &egui::Context) {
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
    pub(super) fn check_refused(&mut self) {
        if self.watcher.take_refused() {
            self.notice = Some(tr!("Too many folders to watch: press F5 to refresh").into());
            self.tab.flat_refused = true;
            self.refresh = RefreshTimer::default();
            self.watcher.take_changed();
        }
    }

    /// Ctrl+E: lists what the subfolders hold too, or the folder alone again.
    /// With folders picked, it lists or takes out what those hold alone.
    pub(super) fn toggle_flat(&mut self, ctx: &egui::Context) {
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
}
