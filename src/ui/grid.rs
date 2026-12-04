//! Where each entry sits in a view laid out in lines of cells: the rows of
//! the Icons view, the columns of the List view. Folders fill the first
//! lines and the files start on a line of their own.

/// The lines' shape: `per_line` cells each, `folders` first, `total` cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GridShape {
    pub per_line: usize,
    pub folders: usize,
    pub total: usize,
}

impl GridShape {
    pub fn new(per_line: usize, folders: usize, total: usize) -> Self {
        Self { per_line: per_line.max(1), folders: folders.min(total), total }
    }

    /// Lines the folders take.
    fn folder_lines(&self) -> usize {
        self.folders.div_ceil(self.per_line)
    }

    pub fn lines(&self) -> usize {
        self.folder_lines() + (self.total - self.folders).div_ceil(self.per_line)
    }

    /// Cell `i`'s line and place along it.
    pub fn cell(&self, i: usize) -> (usize, usize) {
        if i < self.folders {
            (i / self.per_line, i % self.per_line)
        } else {
            let file = i - self.folders;
            (self.folder_lines() + file / self.per_line, file % self.per_line)
        }
    }

    /// The cells on `line`, as a range of entries.
    pub fn line(&self, line: usize) -> std::ops::Range<usize> {
        let (start, end) = if line < self.folder_lines() {
            (line * self.per_line, self.folders)
        } else {
            (self.folders + (line - self.folder_lines()) * self.per_line, self.total)
        };
        start.min(self.total)..(start + self.per_line).min(end)
    }

    /// From cell `i`, `lines` lines over (negative: back) at the same place,
    /// or the line's last cell when it is shorter; held to the first and last line.
    pub fn across(&self, i: usize, lines: isize) -> usize {
        if self.total == 0 {
            return 0;
        }
        let (line, place) = self.cell(i.min(self.total - 1));
        let target = line.saturating_add_signed(lines).min(self.lines() - 1);
        let cells = self.line(target);
        (cells.start + place).min(cells.end - 1)
    }

    /// From cell `i`, `cells` cells along the order, held to the ends.
    pub fn along(&self, i: usize, cells: isize) -> usize {
        i.saturating_add_signed(cells).min(self.total.saturating_sub(1))
    }
}

/// How the cards are drawn this frame: the layouts they are mixed from, each
/// a row length and how much it counts (the weights add up to 1). Settled,
/// that is the one layout of the grid; mid-slide a card sits between where
/// each layout puts it. A card's line and place are linear in the layout,
/// so mixing them mixes the places on screen whatever the card's size is.
#[derive(Debug, Clone, PartialEq)]
pub struct Blend {
    shape: GridShape,
    mix: Vec<(usize, f32)>,
}

impl Blend {
    pub fn settled(shape: GridShape) -> Self {
        Self { shape, mix: vec![(shape.per_line, 1.0)] }
    }

    fn layouts(&self) -> impl Iterator<Item = (GridShape, f32)> + '_ {
        self.mix.iter().map(|&(per_line, weight)| (GridShape::new(per_line, self.shape.folders, self.shape.total), weight))
    }

    /// Cell `i`'s line and place along it, as drawn (fractions mid-slide).
    pub fn cell(&self, i: usize) -> (f32, f32) {
        self.layouts().fold((0.0, 0.0), |(line, place), (shape, weight)| {
            let (l, p) = shape.cell(i);
            (line + weight * l as f32, place + weight * p as f32)
        })
    }

    /// The lines as drawn.
    pub fn lines(&self) -> f32 {
        self.layouts().map(|(shape, weight)| weight * shape.lines() as f32).sum()
    }

    /// The cards drawn on a line (as a fraction) that ends after `from` and
    /// starts before `to`, as a range of entries. Every layout puts a later
    /// card on the same line or a later one, so the mix does too: the cards
    /// are found by halving, not by looking at each one.
    pub fn visible(&self, from: f32, to: f32) -> std::ops::Range<usize> {
        let first = self.first_where(|i| self.cell(i).0 + 1.0 > from);
        let end = self.first_where(|i| self.cell(i).0 >= to);
        first..end.max(first)
    }

    /// The first entry for which `reached` holds, once it holds it holds on (`total` if never).
    fn first_where(&self, reached: impl Fn(usize) -> bool) -> usize {
        let (mut lo, mut hi) = (0, self.shape.total);
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if reached(mid) {
                hi = mid;
            } else {
                lo = mid + 1;
            }
        }
        lo
    }
}

/// What a grid remembers between frames to slide its cards when the row
/// length changes along with the size of the cards: the shape, the layout
/// generation and the card growth it last drew, and the slide in progress.
/// Pure and driven by explicit times, so it tests without a clock.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Slide {
    last: Option<(GridShape, u64, f32)>,
    flow: Option<Flow>,
}

/// A slide: the cards go from the layouts of `from` (each with its weight) to
/// the one of `to`, easing, from `since`.
#[derive(Debug, Clone, PartialEq)]
struct Flow {
    from: Vec<(usize, f32)>,
    to: usize,
    since: f64,
}

impl Flow {
    /// The layouts the cards are mixed from at `now`, and their weights.
    fn mixed(&self, now: f64, time: f64) -> Vec<(usize, f32)> {
        let done = crate::ui::view_size::eased(self.since, now, time);
        let mut mix: Vec<(usize, f32)> = Vec::with_capacity(self.from.len() + 1);
        for (per_line, weight) in self.from.iter().map(|&(p, w)| (p, w * (1.0 - done))).chain([(self.to, done)]) {
            match mix.iter_mut().find(|m| m.0 == per_line) {
                Some(same) => same.1 += weight,
                None if weight > 0.0 => mix.push((per_line, weight)),
                None => {}
            }
        }
        mix
    }
}

impl Slide {
    /// Forgets what was drawn: the next frame shows the cards where they are.
    /// For when the grid was not on screen, or another tab or folder is.
    pub fn snap(&mut self) {
        self.last = None;
        self.flow = None;
    }

    /// Whether the last [`Slide::blend`] left the cards on their way, so that
    /// frame asked for the next one. How the tests read the slide's own
    /// repaint need, apart from the rest of the app's.
    #[cfg(test)]
    pub fn sliding(&self) -> bool {
        self.flow.is_some()
    }

    /// How to draw the cards at `now` for this frame's `shape` and card
    /// `growth`, and whether they are still sliding. A slide starts when the
    /// row length changes while the cards change size (a zoom), not for a
    /// window resize alone; a new row length mid-slide goes on from where the
    /// cards are drawn. `time` is how long a slide takes; 0 shows the cards
    /// where they belong at once. `layout_generation` is which layout the view
    /// built these cards from (its `View::layout_generation`): it changes on
    /// every rebuild of the rows -- a refresh, a sort, the filter, the hidden
    /// files, a count-sort's totals -- and any change cancels a slide in
    /// progress, even when the cards and their order end up identical. Plainly
    /// conservative, so that a slide never starts from other cards.
    pub fn blend(&mut self, shape: GridShape, layout_generation: u64, growth: f32, now: f64, time: f64) -> (Blend, bool) {
        let last = self.last.replace((shape, layout_generation, growth));
        // A card of `before` is the card at that index of `shape` only when both
        // came from one layout with the same counts: another rebuild, a sort or a
        // filter cancels the slide instead of moving unrelated cards.
        let same_layout = last.is_some_and(|(before, before_layout, _)| before_layout == layout_generation && before.folders == shape.folders && before.total == shape.total);
        if time <= 0.0 || !same_layout || self.flow.as_ref().is_some_and(|flow| crate::ui::view_size::eased(flow.since, now, time) >= 1.0) {
            self.flow = None;
        }
        if let (Some((before, _, grown)), true, true) = (last, same_layout, time > 0.0)
            && before.per_line != shape.per_line
            && (grown != growth || self.flow.is_some())
        {
            let from = match self.flow.take() {
                Some(flow) => flow.mixed(now, time),
                None => vec![(before.per_line, 1.0)],
            };
            self.flow = Some(Flow { from, to: shape.per_line, since: now });
        }
        match &self.flow {
            Some(flow) => (Blend { shape, mix: flow.mixed(now, time) }, true),
            None => (Blend::settled(shape), false),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_fill_their_own_lines_and_files_start_a_new_one() {
        // 5 folders and 4 files, 3 per line: F F F / F F / f f f / f
        let g = GridShape::new(3, 5, 9);
        assert_eq!(g.lines(), 4);
        let cells: Vec<(usize, usize)> = (0..9).map(|i| g.cell(i)).collect();
        assert_eq!(cells, [(0, 0), (0, 1), (0, 2), (1, 0), (1, 1), (2, 0), (2, 1), (2, 2), (3, 0)]);
        assert_eq!([g.line(0), g.line(1), g.line(2), g.line(3)], [0..3, 3..5, 5..8, 8..9]);
        assert_eq!(GridShape::new(3, 0, 4).lines(), 2, "no folders: no folder line");
        assert_eq!(GridShape::new(0, 1, 2).per_line, 1, "never zero cells per line");
    }

    #[test]
    fn across_keeps_the_place_or_takes_a_shorter_lines_last_cell_and_stops_at_the_ends() {
        let g = GridShape::new(3, 5, 9);
        assert_eq!(g.across(2, 1), 4, "under the third folder: the short line's last");
        assert_eq!(g.across(4, 1), 6, "folder line to the files' line, same place");
        assert_eq!(g.across(7, 1), 8, "the last line holds one file");
        assert_eq!(g.across(8, 1), 8, "already on the last line");
        assert_eq!(g.across(6, -2), 1);
        assert_eq!(g.across(1, -1), 1, "already on the first line");
        assert_eq!(g.across(0, 99), 8, "a page past the end: the last line");
        assert_eq!(GridShape::new(3, 0, 0).across(0, 1), 0, "empty folder");
    }

    #[test]
    fn along_walks_the_order_held_to_the_ends() {
        let g = GridShape::new(3, 5, 9);
        assert_eq!(g.along(4, 1), 5, "the last folder to the first file");
        assert_eq!(g.along(0, -1), 0);
        assert_eq!(g.along(8, 1), 8);
    }

    /// The layout a test draws: one listing in one order, unless it says otherwise.
    const LAYOUT: u64 = 1;

    /// Where cell `i` is drawn at `now`, in lines and places, for a 10 file grid.
    fn drawn(slide: &mut Slide, per_line: usize, growth: f32, now: f64, i: usize) -> ((f32, f32), bool) {
        let (blend, sliding) = slide.blend(GridShape::new(per_line, 0, 10), LAYOUT, growth, now, 0.1);
        (blend.cell(i), sliding)
    }

    #[test]
    fn cards_slide_from_their_old_place_to_the_new_when_the_row_length_changes_with_the_size() {
        let mut slide = Slide::default();
        assert_eq!(drawn(&mut slide, 5, 0.0, 1.0, 7), ((1.0, 2.0), false), "the first frame shows the cards where they are");
        assert_eq!(drawn(&mut slide, 5, 0.0, 2.0, 7), ((1.0, 2.0), false));
        // Bigger cards, 3 a row: cell 7 goes from line 1, place 2 to line 2, place 1.
        assert_eq!(drawn(&mut slide, 3, 0.5, 10.0, 7), ((1.0, 2.0), true), "the frame of the change draws the old place");
        let ((a_line, a_place), _) = drawn(&mut slide, 3, 0.5, 10.02, 7);
        let ((b_line, b_place), still) = drawn(&mut slide, 3, 0.5, 10.05, 7);
        assert!(still && 1.0 < a_line && a_line < b_line && b_line < 2.0, "down, ahead of a straight line: {a_line} then {b_line}");
        assert!(1.0 < b_place && b_place < a_place && a_place < 2.0, "and back along the row: {a_place} then {b_place}");
        assert!(a_line > 1.0 + 0.02 / 0.1, "out cubic: ahead of a straight line ({a_line})");
        assert_eq!(drawn(&mut slide, 3, 0.5, 10.1, 7), ((2.0, 1.0), false), "exactly the new place when the time is up");
        assert_eq!(drawn(&mut slide, 3, 0.5, 11.0, 7), ((2.0, 1.0), false));
        assert_eq!(drawn(&mut slide, 3, 0.5, 10.05, 0).0, (0.0, 0.0), "a card that keeps its place stays");
    }

    #[test]
    fn a_new_row_length_mid_slide_goes_on_from_where_each_card_is_drawn() {
        let mut slide = Slide::default();
        drawn(&mut slide, 5, 0.0, 1.0, 7);
        drawn(&mut slide, 3, 0.5, 10.0, 7);
        let (mid, _) = drawn(&mut slide, 3, 0.5, 10.04, 7);
        // Turned back to 5 a row half way: no jump to either end.
        assert_eq!(drawn(&mut slide, 5, 0.0, 10.04, 7), (mid, true), "the frame of the change keeps the drawn place");
        let (back, _) = drawn(&mut slide, 5, 0.0, 10.07, 7);
        assert!(back.0 < mid.0 && back.0 > 1.0, "heads back to its old line: {back:?} from {mid:?}");
        assert_eq!(drawn(&mut slide, 5, 0.0, 11.0, 7), ((1.0, 2.0), false));
        // And a third length: still from where it is.
        drawn(&mut slide, 4, 0.2, 20.0, 7);
        let (mid, _) = drawn(&mut slide, 4, 0.2, 20.03, 7);
        assert_eq!(drawn(&mut slide, 2, 0.8, 20.03, 7), (mid, true));
    }

    #[test]
    fn cards_do_not_slide_without_a_size_change_with_no_time_after_a_snap_or_for_other_entries() {
        let mut slide = Slide::default();
        drawn(&mut slide, 5, 0.0, 1.0, 7);
        assert_eq!(drawn(&mut slide, 3, 0.0, 2.0, 7), ((2.0, 1.0), false), "a narrower window, same size: at once");
        assert!(!slide.blend(GridShape::new(3, 0, 10), LAYOUT, 0.0, 2.0, 0.1).1);
        assert_eq!(slide.blend(GridShape::new(5, 0, 10), LAYOUT, 0.5, 3.0, 0.0).0.cell(7), (1.0, 2.0), "no time: at once");
        slide.snap();
        assert_eq!(drawn(&mut slide, 3, 0.9, 4.0, 7), ((2.0, 1.0), false), "after a snap: not from before");
        // Other entries (another folder, a filter) are not the same cards.
        let (blend, sliding) = slide.blend(GridShape::new(2, 0, 7), LAYOUT, 0.4, 5.0, 0.1);
        assert_eq!((blend.cell(6), sliding), ((3.0, 0.0), false));
        let (blend, sliding) = slide.blend(GridShape::new(4, 1, 7), LAYOUT, 0.9, 6.0, 0.1);
        assert_eq!((blend.cell(6), sliding), ((2.0, 1.0), false));
    }

    #[test]
    fn other_rows_at_the_same_count_during_a_slide_are_drawn_where_they_belong_at_once() {
        // A sort or a filter keeping the counts: another layout of 10 cards, 5 then 3 a line.
        const SORTED: u64 = LAYOUT + 1;
        let mut slide = Slide::default();
        slide.blend(GridShape::new(5, 0, 10), LAYOUT, 0.0, 1.0, 0.1);
        let (blend, sliding) = slide.blend(GridShape::new(3, 0, 10), LAYOUT, 0.5, 10.0, 0.1);
        assert_eq!((blend.cell(7), sliding), ((1.0, 2.0), true), "the same cards slide from where they were");
        let (blend, sliding) = slide.blend(GridShape::new(3, 0, 10), SORTED, 0.5, 10.05, 0.1);
        assert!(!sliding, "other cards are not slid from the ones before");
        assert_eq!(blend.cell(7), (2.0, 1.0), "they are drawn where they belong at once");
        let settled = (Blend::settled(GridShape::new(3, 0, 10)), false);
        assert_eq!(slide.blend(GridShape::new(3, 0, 10), SORTED, 0.5, 10.06, 0.1), settled, "and no slide picks up again");
    }

    #[test]
    fn the_lines_drawn_ease_with_the_cards() {
        let mut slide = Slide::default();
        slide.blend(GridShape::new(5, 0, 10), LAYOUT, 0.0, 1.0, 0.1);
        let (start, _) = slide.blend(GridShape::new(2, 0, 10), LAYOUT, 0.5, 10.0, 0.1);
        assert_eq!(start.lines(), 2.0, "the old two lines at first");
        let (mid, _) = slide.blend(GridShape::new(2, 0, 10), LAYOUT, 0.5, 10.05, 0.1);
        assert!(mid.lines() > 2.0 && mid.lines() < 5.0);
        assert_eq!(slide.blend(GridShape::new(2, 0, 10), LAYOUT, 0.5, 10.1, 0.1).0.lines(), 5.0);
    }

    #[test]
    fn the_cards_drawn_inside_a_stretch_of_lines_are_found_even_when_they_cross_it_mid_slide() {
        let mut slide = Slide::default();
        slide.blend(GridShape::new(9, 3, 3000), LAYOUT, 0.0, 1.0, 0.1);
        slide.blend(GridShape::new(2, 3, 3000), LAYOUT, 0.5, 10.0, 0.1);
        // Cards far down the folder travel hundreds of lines: some cross the window half way.
        let (blend, sliding) = slide.blend(GridShape::new(2, 3, 3000), LAYOUT, 0.5, 10.05, 0.1);
        assert!(sliding);
        for (from, to) in [(0.0, 6.5), (100.0, 106.5), (400.25, 405.0), (1000.0, 1003.0), (1350.0, 1400.0)] {
            let found = blend.visible(from, to);
            let all: Vec<usize> = (0..3000).filter(|&i| blend.cell(i).0 + 1.0 > from && blend.cell(i).0 < to).collect();
            assert_eq!(found.collect::<Vec<_>>(), all, "lines {from} to {to}");
            assert!(!all.is_empty());
        }
        let settled = Blend::settled(GridShape::new(4, 0, 100));
        assert_eq!(settled.visible(2.0, 3.0), 8..12, "only line 2 ends after 2.0 and starts before 3.0");
    }
}
