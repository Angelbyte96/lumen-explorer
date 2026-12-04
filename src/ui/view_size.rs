//! The view slider: one position from 0 to 100 picks the
//! view. Details, Tree, List and M Icons are steps; from M Icons up to XL Icons
//! it is one icon grid whose icons grow smoothly with the position.

use crate::i18n::tr;

/// The views, smallest to largest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    Details,
    Tree,
    List,
    Icons,
}

/// The slider's named positions, bottom to top, with the view each one is.
pub const STOPS: [(u8, &str, Layout); 6] = [
    (0, "Details", Layout::Details),
    (10, "Tree", Layout::Tree),
    (20, "List", Layout::List),
    (30, "M Icons", Layout::Icons),
    (65, "L Icons", Layout::Icons),
    (100, "XL Icons", Layout::Icons),
];

/// A stop's name in the interface's language. `STOPS` and `ViewSize::name`
/// hold English, which the views are told apart by.
pub fn shown(name: &str) -> &str {
    match name {
        "Details" => tr!("Details"),
        "Tree" => tr!("Tree"),
        "List" => tr!("List"),
        "M Icons" => tr!("M Icons"),
        "L Icons" => tr!("L Icons"),
        "XL Icons" => tr!("XL Icons"),
        other => other,
    }
}

/// Where the icon grid starts: below it only the steps exist.
pub const ICONS: u8 = 30;
/// How far Ctrl+wheel, Ctrl+Plus and Ctrl+Minus move the slider inside the grid.
pub const STEP: u8 = 5;

/// The slider's position, 0 (Details) to 100 (XL Icons).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ViewSize(u8);

impl ViewSize {
    /// `percent` capped at 100; below the grid it lands on the nearest step,
    /// since nothing lies between two steps.
    pub fn new(percent: u8) -> Self {
        let percent = percent.min(100);
        if percent >= ICONS {
            return Self(percent);
        }
        let nearest = STOPS.iter().map(|s| s.0).filter(|s| *s <= ICONS).min_by_key(|s| s.abs_diff(percent));
        Self(nearest.unwrap_or(0))
    }

    pub fn percent(self) -> u8 {
        self.0
    }

    pub fn layout(self) -> Layout {
        self.stop().2
    }

    /// The name shown for this position: the highest stop it has reached.
    pub fn name(self) -> &'static str {
        self.stop().1
    }

    fn stop(self) -> (u8, &'static str, Layout) {
        *STOPS.iter().rev().find(|s| s.0 <= self.0).unwrap_or(&STOPS[0])
    }

    /// How far the icons have grown from M Icons (0.0) to XL Icons (1.0);
    /// `None` below the grid.
    pub fn growth(self) -> Option<f32> {
        (self.0 >= ICONS).then(|| f32::from(self.0 - ICONS) / f32::from(100 - ICONS))
    }

    /// One Ctrl+wheel notch or Ctrl+Plus: the next step below the grid,
    /// `STEP` inside it, never past XL Icons.
    pub fn bigger(self) -> Self {
        if self.0 < ICONS {
            let next = STOPS.iter().map(|s| s.0).find(|s| *s > self.0);
            return Self(next.unwrap_or(ICONS));
        }
        Self(self.0.saturating_add(STEP).min(100))
    }

    /// One Ctrl+wheel notch down or Ctrl+Minus: `STEP` inside the grid, but
    /// never below M Icons; from M Icons down, the step below.
    pub fn smaller(self) -> Self {
        if self.0 > ICONS {
            return Self(self.0.saturating_sub(STEP).max(ICONS));
        }
        let previous = STOPS.iter().rev().map(|s| s.0).find(|s| *s < self.0);
        Self(previous.unwrap_or(0))
    }
}

/// The icon growth as drawn while it eases from one size to the next: the
/// slider's position jumps, the grid's icons follow over a short time, easing
/// out. A new size mid-way eases on from the growth drawn at that moment.
/// Pure and driven by explicit times, so it tests without a clock.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Zoom {
    ease: Option<Ease>,
    /// Whether [`Zoom::drawn`] last found the growth still on its way, so that
    /// frame asked for the next one. How the tests read the zoom's own repaint
    /// need, apart from the rest of the app's.
    #[cfg(test)]
    easing: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Ease {
    from: f32,
    to: f32,
    since: f64,
}

/// How far an easing that began at `since` has come at `now`, 0.0 to 1.0, out
/// cubic: quick at first, settling into the end. `time` seconds long; 0 is
/// done at once.
pub fn eased(since: f64, now: f64, time: f64) -> f32 {
    let done = if time > 0.0 { ((now - since) / time).clamp(0.0, 1.0) } else { 1.0 };
    if done >= 1.0 {
        return 1.0;
    }
    1.0 - (1.0 - done as f32).powi(3)
}

impl Ease {
    /// The growth `now`, `time` seconds after `since`.
    fn at(&self, now: f64, time: f64) -> f32 {
        let eased = eased(self.since, now, time);
        if eased >= 1.0 {
            return self.to;
        }
        self.from + (self.to - self.from) * eased
    }
}

impl Zoom {
    /// Forgets what was drawn: the next growth shows at once. For when the
    /// grid was not on screen, or another folder or tab brings its own size.
    pub fn snap(&mut self) {
        self.ease = None;
        #[cfg(test)]
        {
            self.easing = false;
        }
    }

    /// Whether the growth last drawn was still on its way, so that frame asked
    /// for the next one: what a grid at its size does not do.
    #[cfg(test)]
    pub fn easing(self) -> bool {
        self.easing
    }

    /// The growth to draw at `now` while heading to `target`, and whether it
    /// is still on its way. `time` is how long an easing takes; 0 shows
    /// `target` at once. The first call after `snap` shows `target` at once.
    pub fn drawn(&mut self, target: f32, now: f64, time: f64) -> (f32, bool) {
        let ease = match self.ease {
            Some(ease) if time > 0.0 && ease.to == target => ease,
            Some(ease) if time > 0.0 => Ease { from: ease.at(now, time), to: target, since: now },
            _ => Ease { from: target, to: target, since: now },
        };
        self.ease = Some(ease);
        let growth = ease.at(now, time);
        let easing = growth != target;
        #[cfg(test)]
        {
            self.easing = easing;
        }
        (growth, easing)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_drawn_growth_eases_from_the_old_size_to_the_new_and_a_new_size_goes_on_from_where_it_is() {
        const TIME: f64 = 0.1;
        let mut zoom = Zoom::default();
        assert_eq!(zoom.drawn(0.0, 5.0, TIME), (0.0, false), "the first size shows at once");
        assert_eq!(zoom.drawn(0.0, 6.0, TIME), (0.0, false));
        assert_eq!(zoom.drawn(1.0, 10.0, TIME), (0.0, true), "a new size starts from the old one");
        let (a, _) = zoom.drawn(1.0, 10.02, TIME);
        let (b, still) = zoom.drawn(1.0, 10.05, TIME);
        assert!(0.0 < a && a < b && b < 1.0 && still, "easing up: {a} then {b}");
        assert!(a > 0.02 / TIME as f32, "out cubic: ahead of a straight line ({a})");
        assert_eq!(zoom.drawn(1.0, 10.1, TIME), (1.0, false), "exactly the new size when the time is up");
        assert_eq!(zoom.drawn(1.0, 99.0, TIME), (1.0, false));

        zoom.drawn(0.0, 20.0, TIME);
        let (mid, _) = zoom.drawn(0.0, 20.04, TIME);
        assert_eq!(zoom.drawn(0.5, 20.04, TIME).0, mid, "a change mid-way: no jump");
        let (next, _) = zoom.drawn(0.5, 20.06, TIME);
        assert!(next > mid && next < 0.5, "turns round, heading for 0.5 from {mid}: {next}");
        assert_eq!(zoom.drawn(0.5, 20.2, TIME), (0.5, false));
    }

    #[test]
    fn the_drawn_growth_shows_the_target_at_once_after_a_snap_or_with_no_time() {
        let mut zoom = Zoom::default();
        zoom.drawn(0.0, 1.0, 0.1);
        zoom.snap();
        assert_eq!(zoom.drawn(1.0, 2.0, 0.1), (1.0, false), "after a snap: no easing from before");
        assert_eq!(zoom.drawn(0.25, 3.0, 0.0), (0.25, false), "no time: at once");
        assert_eq!(zoom.drawn(0.75, 3.0, 0.1), (0.25, true), "and easing carries on from there once time is back");
    }

    #[test]
    fn the_drawn_growth_says_whether_that_frame_asks_for_the_next_one() {
        const TIME: f64 = 0.1;
        let mut zoom = Zoom::default();
        assert!(!zoom.easing(), "nothing drawn yet: nothing to wait for");
        zoom.drawn(0.0, 1.0, TIME);
        assert!(!zoom.easing(), "the first size shows at once");
        zoom.drawn(1.0, 10.0, TIME);
        assert!(zoom.easing(), "a new size eases: that frame asks for the next one");
        zoom.drawn(1.0, 10.5, TIME);
        assert!(!zoom.easing(), "settled: the zoom asks for nothing");
        zoom.snap();
        assert!(!zoom.easing(), "forgotten: nothing is on its way");
        zoom.drawn(1.0, 11.0, 0.0);
        assert!(!zoom.easing(), "no animation time: at once");
    }

    #[test]
    fn each_stop_names_its_view() {
        let named: Vec<(u8, &str, Layout)> = STOPS.iter().map(|s| (s.0, ViewSize::new(s.0).name(), ViewSize::new(s.0).layout())).collect();
        assert_eq!(named, STOPS.to_vec());
        assert_eq!(ViewSize::default(), ViewSize::new(0), "Details unless chosen");
    }

    #[test]
    fn between_two_icon_stops_the_lower_name_holds_and_the_icons_grow_smoothly() {
        assert_eq!(ViewSize::new(64).name(), "M Icons");
        assert_eq!(ViewSize::new(99).name(), "L Icons");
        assert_eq!(ViewSize::new(50).layout(), Layout::Icons);
        assert_eq!(ViewSize::new(30).growth(), Some(0.0));
        assert_eq!(ViewSize::new(65).growth(), Some(0.5));
        assert_eq!(ViewSize::new(100).growth(), Some(1.0));
        assert_eq!(ViewSize::new(20).growth(), None, "List has no icon growth");
    }

    #[test]
    fn below_the_grid_a_position_lands_on_the_nearest_step_and_above_100_is_capped() {
        let landed: Vec<u8> = [0, 4, 6, 14, 16, 24, 26, 29].map(|p| ViewSize::new(p).percent()).to_vec();
        assert_eq!(landed, [0, 0, 10, 10, 20, 20, 30, 30]);
        assert_eq!(ViewSize::new(31).percent(), 31, "the grid keeps every position");
        assert_eq!(ViewSize::new(255).percent(), 100);
    }

    #[test]
    fn bigger_walks_the_steps_then_grows_the_icons_up_to_xl() {
        let mut size = ViewSize::new(0);
        let mut walked = Vec::new();
        while size.percent() < 100 {
            size = size.bigger();
            walked.push(size.percent());
        }
        assert_eq!(walked, [10, 20, 30, 35, 40, 45, 50, 55, 60, 65, 70, 75, 80, 85, 90, 95, 100]);
        assert_eq!(size.bigger().percent(), 100, "stops at XL Icons");
        assert_eq!(ViewSize::new(98).bigger().percent(), 100);
    }

    #[test]
    fn smaller_shrinks_the_icons_down_to_m_then_walks_the_steps() {
        let mut size = ViewSize::new(100);
        let mut walked = Vec::new();
        while size.percent() > 0 {
            size = size.smaller();
            walked.push(size.percent());
        }
        assert_eq!(walked, [95, 90, 85, 80, 75, 70, 65, 60, 55, 50, 45, 40, 35, 30, 20, 10, 0]);
        assert_eq!(size.smaller().percent(), 0, "stops at Details");
        assert_eq!(ViewSize::new(32).smaller().percent(), 30, "M Icons before List");
    }
}
