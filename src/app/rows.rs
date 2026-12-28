//! The order of the list: which entries show as rows, sorted by a column.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::ops::Range;
use std::path::PathBuf;

use crate::fs::Entry;
use crate::fs::count::Totals;
use crate::fs::entry::Filters;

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
    pub(super) fn clicked(self, column: SortColumn) -> Self {
        Self {
            column,
            descending: column == self.column && !self.descending,
        }
    }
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
pub(super) fn compare(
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
pub(super) const SPLIT_FILTER: usize = 100_000;

#[cfg(test)]
thread_local! {
    /// How many times this thread merged or ordered the entries of a listing,
    /// so a test can tell that the UI thread did not.
    pub(super) static LAID_OUT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
