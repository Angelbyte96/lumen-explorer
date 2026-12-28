//! The Options window's appearance options: the scale of the whole interface
//! (Font Size), the space between the items of a list (Spacing), rounded
//! corners, animations and tooltips, the fonts, and the inspector's size and
//! side. They are applied to egui's style after the color scheme, whose
//! visuals they adjust; the fonts are loaded off the UI thread (see
//! [`crate::fonts`]).
//!
//! File Pilot's ranges are not known yet (they are in its code, not in its
//! strings): Lumen's are its own, chosen so the defaults look as Lumen did
//! before these options.

use std::ops::RangeInclusive;

use eframe::egui;

use crate::fonts::Fonts;
use crate::i18n::tr;

/// Font Size: the stepper's range. The default is Lumen's usual size; each
/// step scales the whole interface by a tenth of it.
pub const FONT_SIZES: RangeInclusive<u8> = 6..=16;
pub const DEFAULT_FONT_SIZE: u8 = 10;
/// Inspector Font Size: the stepper's range. The default is egui's own
/// `TextStyle::Monospace` size (13 points), which is what the preview showed
/// before the option existed.
pub const INSPECTOR_FONT_SIZES: RangeInclusive<u8> = 6..=24;
pub const DEFAULT_INSPECTOR_FONT_SIZE: u8 = 13;
/// Spacing: the slider's range, in points between the items of a list.
pub const SPACINGS: RangeInclusive<u8> = 0..=10;
pub const DEFAULT_SPACING: u8 = 4;

/// The gap between list items is three quarters of a point per step of
/// Spacing, so the default step gives egui's own gap (3 points).
const GAP_PER_STEP: f32 = 0.75;
/// With tooltips off they wait this long before showing: never, in practice.
/// Finite, because egui asks for a repaint once the wait is over.
const NO_TOOLTIPS: f32 = 1.0e7;

/// Lumen's own scroll animation, kept subtle (50-90 ms) so the keyboard
/// feels instant; list-wide changes skip it entirely (see [`crate::app::Scroll`]).
fn subtle_scroll() -> egui::style::ScrollAnimation {
    egui::style::ScrollAnimation::new(2000.0, egui::Rangef::new(0.05, 0.09))
}

/// Where the inspector (the preview panel) opens: to the right of the list,
/// below it, or the side the room favors (File Pilot's Inspector Layout).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InspectorLayout {
    /// Beside the list while the room is wider than tall, below it otherwise.
    #[default]
    Auto,
    /// The inspector to the right.
    Horizontal,
    /// The inspector below.
    Vertical,
}

impl InspectorLayout {
    pub const ALL: [Self; 3] = [Self::Auto, Self::Horizontal, Self::Vertical];

    /// Its line in the list of choices.
    pub fn name(self) -> &'static str {
        match self {
            Self::Auto => tr!("Auto"),
            Self::Horizontal => tr!("Horizontal"),
            Self::Vertical => tr!("Vertical"),
        }
    }

    /// The word the settings file keeps.
    pub fn key(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Horizontal => "horizontal",
            Self::Vertical => "vertical",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|layout| layout.key() == key)
    }

    /// The side this layout picks for `room`, the space the list and the
    /// inspector share: Auto's choice, or the one chosen.
    pub fn resolved(self, room: egui::Vec2) -> Self {
        match self {
            Self::Auto if room.x > room.y => Self::Horizontal,
            Self::Auto => Self::Vertical,
            side => side,
        }
    }
}

/// How much the animated backdrop moves: Gentle Shell's Scene motion, with its
/// names and rates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BackdropMotion {
    Fluid,
    #[default]
    Smooth,
    Calm,
    /// One still picture.
    Still,
}

impl BackdropMotion {
    pub const ALL: [Self; 4] = [Self::Fluid, Self::Smooth, Self::Calm, Self::Still];

    /// The most frames a second it draws; None for a still picture.
    pub fn fps(self) -> Option<f64> {
        match self {
            Self::Fluid => Some(60.0),
            Self::Smooth => Some(20.0),
            Self::Calm => Some(12.0),
            Self::Still => None,
        }
    }

    /// Its short form, on the row.
    pub fn name(self) -> &'static str {
        match self {
            Self::Fluid => tr!("Fluid"),
            Self::Smooth => tr!("Smooth"),
            Self::Calm => tr!("Calm"),
            Self::Still => tr!("Still"),
        }
    }

    /// Its line in the list of choices.
    pub fn line(self) -> &'static str {
        match self {
            Self::Fluid => tr!("Fluid: up to 60 fps, uses more CPU"),
            Self::Smooth => tr!("Smooth: up to 20 fps"),
            Self::Calm => tr!("Calm: up to 12 fps, easier on the battery"),
            Self::Still => tr!("Still: no motion, costs nothing"),
        }
    }

    /// The word the settings file keeps.
    pub fn id(self) -> &'static str {
        match self {
            Self::Fluid => "fluid",
            Self::Smooth => "smooth",
            Self::Calm => "calm",
            Self::Still => "still",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|motion| motion.id() == id)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Appearance {
    pub font_size: u8,
    pub spacing: u8,
    pub round_corners: bool,
    pub animations: bool,
    /// Aurora's moving sky behind see-through panels (see
    /// [`crate::ui::backdrop`]); it does nothing under another scheme.
    pub animated_backdrop: bool,
    /// How much it moves.
    pub backdrop_motion: BackdropMotion,
    pub tooltips: bool,
    /// The families chosen for the whole UI and for the inspector's preview;
    /// egui's bundled ones for `None`. [`Appearance::apply`] leaves them to
    /// [`crate::fonts`], which loads them off the UI thread.
    pub fonts: Fonts,
    /// The families the user added to the Font row's list, in the order they
    /// were added; kept as `custom_font` lines in the settings file.
    pub custom_fonts: Vec<String>,
    /// The same for the Inspector Font row (`custom_inspector_font`).
    pub custom_inspector_fonts: Vec<String>,
    /// The size of the inspector's text contents, in points.
    pub inspector_font_size: u8,
    /// Where the inspector opens.
    pub inspector_layout: InspectorLayout,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            font_size: DEFAULT_FONT_SIZE,
            spacing: DEFAULT_SPACING,
            round_corners: true,
            animations: true,
            animated_backdrop: false,
            backdrop_motion: BackdropMotion::Smooth,
            tooltips: true,
            fonts: Fonts::default(),
            custom_fonts: Vec::new(),
            custom_inspector_fonts: Vec::new(),
            inspector_font_size: DEFAULT_INSPECTOR_FONT_SIZE,
            inspector_layout: InspectorLayout::Auto,
        }
    }
}

impl Appearance {
    /// How much bigger than usual the interface is drawn.
    pub fn zoom(&self) -> f32 {
        f32::from(self.font_size) / f32::from(DEFAULT_FONT_SIZE)
    }

    /// Applies the options to both of egui's themes. The color scheme sets
    /// the visuals (and their corners) again: apply this after it.
    pub fn apply(&self, ctx: &egui::Context) {
        let usual = egui::Style::default();
        let (on, round, tooltips) = (self.animations, self.round_corners, self.tooltips);
        let gap = f32::from(self.spacing) * GAP_PER_STEP;
        ctx.set_zoom_factor(self.zoom());
        ctx.all_styles_mut(|style| {
            style.spacing.item_spacing.y = gap;
            style.animation_time = if on { usual.animation_time } else { 0.0 };
            style.scroll_animation = if on { subtle_scroll() } else { egui::style::ScrollAnimation::none() };
            style.visuals.text_cursor.blink = on;
            style.interaction.tooltip_delay = if tooltips { usual.interaction.tooltip_delay } else { NO_TOOLTIPS };
            if !round {
                style.visuals.window_corner_radius = egui::CornerRadius::ZERO;
                style.visuals.menu_corner_radius = egui::CornerRadius::ZERO;
                let v = &mut style.visuals;
                for w in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
                    w.corner_radius = egui::CornerRadius::ZERO;
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Event, Theme};

    /// One pass, so egui takes the zoom factor `apply` set (and asks for a
    /// repaint): it lands at the start of the next pass.
    fn settle(ctx: &egui::Context) {
        let mut output = ctx.run_ui(egui::RawInput { screen_rect: Some(crate::ui::testing::SCREEN), ..Default::default() }, |_| {});
        output.textures_delta.clear();
    }

    fn applied(appearance: Appearance) -> egui::Context {
        let ctx = egui::Context::default();
        appearance.apply(&ctx);
        settle(&ctx);
        ctx
    }

    fn styles(ctx: &egui::Context) -> [egui::Style; 2] {
        [Theme::Dark, Theme::Light].map(|theme| (*ctx.style_of(theme)).clone())
    }

    #[test]
    fn the_defaults_keep_egui_s_look_with_lumen_s_short_scroll_animation() {
        let ctx = applied(Appearance::default());
        assert_eq!(ctx.zoom_factor(), 1.0);
        let usual = egui::Style::default();
        for style in styles(&ctx) {
            assert_eq!(style.spacing.item_spacing, usual.spacing.item_spacing);
            assert_eq!(style.animation_time, usual.animation_time);
            assert_eq!(style.interaction.tooltip_delay, usual.interaction.tooltip_delay);
            assert!(style.visuals.text_cursor.blink);
            assert_eq!(style.scroll_animation, egui::style::ScrollAnimation::new(2000.0, egui::Rangef::new(0.05, 0.09)));
        }
    }

    #[test]
    fn font_size_scales_the_whole_interface_by_tenths() {
        assert_eq!(applied(Appearance { font_size: 12, ..Appearance::default() }).zoom_factor(), 1.2);
        assert_eq!(applied(Appearance { font_size: 6, ..Appearance::default() }).zoom_factor(), 0.6);
        let ctx = applied(Appearance { font_size: 16, ..Appearance::default() });
        assert_eq!(ctx.zoom_factor(), 1.6);
        Appearance::default().apply(&ctx);
        settle(&ctx);
        assert_eq!(ctx.zoom_factor(), 1.0, "back to the usual size");
    }

    #[test]
    fn spacing_sets_the_gap_between_list_items() {
        for (spacing, gap) in [(0, 0.0), (4, 3.0), (8, 6.0), (10, 7.5)] {
            let ctx = applied(Appearance { spacing, ..Appearance::default() });
            for style in styles(&ctx) {
                assert_eq!(style.spacing.item_spacing.y, gap, "spacing {spacing}");
                assert_eq!(style.spacing.item_spacing.x, egui::Style::default().spacing.item_spacing.x, "only between items");
            }
        }
    }

    #[test]
    fn without_animations_nothing_eases_scrolls_or_blinks() {
        let ctx = applied(Appearance { animations: false, ..Appearance::default() });
        for style in styles(&ctx) {
            assert_eq!(style.animation_time, 0.0);
            assert_eq!(style.scroll_animation, egui::style::ScrollAnimation::none());
            assert!(!style.visuals.text_cursor.blink);
        }
        Appearance::default().apply(&ctx);
        assert_eq!(styles(&ctx)[0].animation_time, egui::Style::default().animation_time, "on again");
    }

    #[test]
    fn without_round_corners_popups_buttons_and_selections_are_square_until_turned_on() {
        let ctx = egui::Context::default();
        let schemes = crate::ui::theme::Schemes::default();
        // The app gives the scheme its corners before the options apply.
        schemes.apply(&ctx);
        let rounded = styles(&ctx);
        Appearance { round_corners: false, ..Appearance::default() }.apply(&ctx);
        for style in styles(&ctx) {
            let v = &style.visuals;
            assert_eq!(v.window_corner_radius, egui::CornerRadius::ZERO);
            assert_eq!(v.menu_corner_radius, egui::CornerRadius::ZERO);
            for w in [v.widgets.noninteractive, v.widgets.inactive, v.widgets.hovered, v.widgets.active, v.widgets.open] {
                assert_eq!(w.corner_radius, egui::CornerRadius::ZERO);
            }
            assert!(!crate::ui::theme::rounded(v), "the inline corners read it too");
            assert_eq!(crate::ui::theme::corners(v, 6), egui::CornerRadius::ZERO);
        }
        // The scheme puts its corners back, as on a change in the Options window.
        schemes.apply(&ctx);
        Appearance::default().apply(&ctx);
        for (style, was) in styles(&ctx).iter().zip(&rounded) {
            assert_eq!(style.visuals.window_corner_radius, was.visuals.window_corner_radius);
            assert!(crate::ui::theme::rounded(&style.visuals));
            assert_eq!(crate::ui::theme::corners(&style.visuals, 6), egui::CornerRadius::same(6));
        }
    }

    /// The pointer rests on a button with a tooltip for two seconds; whether
    /// the tooltip shows.
    fn tooltip_shows(appearance: Appearance) -> bool {
        let ctx = egui::Context::default();
        appearance.apply(&ctx);
        let mut shown = false;
        let at = egui::pos2(40.0, 20.0);
        for (index, time) in [0.0, 0.1, 1.0, 2.0, 2.1].into_iter().enumerate() {
            let events = if index == 0 { vec![Event::PointerMoved(at)] } else { vec![] };
            let input = egui::RawInput { events, time: Some(time), screen_rect: Some(crate::ui::testing::SCREEN), ..Default::default() };
            let mut output = ctx.run_ui(input, |root| {
                egui::CentralPanel::default().show(root, |ui| {
                    ui.button("Button").on_hover_text("The tooltip");
                });
            });
            output.textures_delta.clear();
            shown |= format!("{:?}", output.shapes).contains("The tooltip");
        }
        shown
    }

    #[test]
    fn show_tooltips_off_hides_every_tooltip() {
        assert!(tooltip_shows(Appearance::default()), "the test shows one with them on");
        assert!(!tooltip_shows(Appearance { tooltips: false, ..Appearance::default() }));
    }

    #[test]
    fn the_inspector_font_size_starts_at_egui_s_monospace_size() {
        let monospace = egui::Style::default().text_styles[&egui::TextStyle::Monospace].size;
        assert_eq!(f32::from(DEFAULT_INSPECTOR_FONT_SIZE), monospace.round(), "the size the preview shows today");
        assert_eq!((*INSPECTOR_FONT_SIZES.start(), *INSPECTOR_FONT_SIZES.end()), (6, 24));
        assert!(INSPECTOR_FONT_SIZES.contains(&DEFAULT_INSPECTOR_FONT_SIZE));
    }

    #[test]
    fn the_default_appearance_uses_egui_s_fonts_and_picks_the_inspector_s_side() {
        let default = Appearance::default();
        assert_eq!(default.fonts, crate::fonts::Fonts::default(), "egui's own fonts");
        assert!(default.custom_fonts.is_empty() && default.custom_inspector_fonts.is_empty(), "no family added to either list");
        assert_eq!(default.inspector_layout, InspectorLayout::Auto);
        assert_eq!(default.inspector_font_size, DEFAULT_INSPECTOR_FONT_SIZE);
        let (wide, tall) = (egui::vec2(900.0, 400.0), egui::vec2(400.0, 900.0));
        assert_eq!(InspectorLayout::Auto.resolved(wide), InspectorLayout::Horizontal, "a wide list area puts the inspector on the right");
        assert_eq!(InspectorLayout::Auto.resolved(tall), InspectorLayout::Vertical, "a tall one puts it below");
        assert_eq!(InspectorLayout::Auto.resolved(egui::vec2(500.0, 500.0)), InspectorLayout::Vertical, "as wide as tall is not wider");
        assert_eq!(InspectorLayout::Horizontal.resolved(tall), InspectorLayout::Horizontal, "a chosen side holds");
        assert_eq!(InspectorLayout::Vertical.resolved(wide), InspectorLayout::Vertical);
    }

    #[test]
    fn each_inspector_layout_is_kept_as_a_word() {
        for layout in InspectorLayout::ALL {
            assert_eq!(InspectorLayout::from_key(layout.key()), Some(layout));
        }
        assert_eq!(InspectorLayout::from_key("below"), None);
        let names: Vec<&str> = InspectorLayout::ALL.iter().map(|layout| layout.name()).collect();
        assert_eq!(names, ["Auto", "Horizontal", "Vertical"]);
    }
}
