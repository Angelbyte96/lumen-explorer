//! Lumen's own colors, in one place, so themes can replace them later.

use eframe::egui::{self, Color32, Visuals};

use super::backdrop::Scene;
use super::user_themes::{self, ThemeId};

/// The highlight: selected rows, the hovered menu line, a confirming button.
pub fn accent(visuals: &Visuals) -> Color32 {
    visuals.selection.bg_fill
}

/// Behind the row under the pointer: the accent, see-through.
pub fn row_hover(visuals: &Visuals) -> Color32 {
    on_panel(visuals, accent(visuals).gamma_multiply(ROW_HOVER_OPACITY))
}

/// Panels over a scheme's moving scene (`crate::ui::backdrop`) mark themselves
/// with this stripe: the plain panel's stripes and tabs, see-through.
pub const SKY_STRIPE: Color32 = Color32::from_rgba_premultiplied(10, 10, 10, 10);

/// [`SKY_STRIPE`], or its like on a light scheme, where white would not show.
pub const fn scene_stripe(dark: bool) -> Color32 {
    if dark { SKY_STRIPE } else { Color32::from_rgba_premultiplied(0, 0, 0, 10) }
}

/// The highlight `colour` as a panel shows it: see-through on a plain one,
/// solid, in the same colour, over a moving scene ([`scene_stripe`]), where the
/// sky's brightest parts would leave its text at 3:1.
fn on_panel(visuals: &Visuals, colour: Color32) -> Color32 {
    if visuals.faint_bg_color == scene_stripe(visuals.dark_mode) { over(colour, visuals.panel_fill) } else { colour }
}

/// How much of the accent a hovered row shows.
pub const ROW_HOVER_OPACITY: f32 = 0.35;

/// Behind a picked row or cell: the accent, see-through, but more than a
/// hovered one, so the two never look alike.
pub fn row_picked(visuals: &Visuals) -> Color32 {
    on_panel(visuals, accent(visuals).gamma_multiply(ROW_PICKED_OPACITY))
}

/// How much of the accent a picked row shows: not solid, so the words a
/// search marks in the accent's colour still read on it.
pub const ROW_PICKED_OPACITY: f32 = 0.5;

/// Text on a [`lit_fill`]: the active tab's name and ×, the folder on screen
/// in the side panel, the zoom box's digits, the view picked in the zoom panel
/// and the percent on a disk bar's track.
pub fn on_picked(visuals: &Visuals) -> Color32 {
    visuals.strong_text_color()
}

/// The fill that lights the active tab, the folder on screen in the side
/// panel, the zoom box's filled part and the view picked in the zoom panel: the
/// solid accent where [`on_picked`] reads on it at WCAG AA (Lumen in both
/// system themes, Space), else the accent as see-through as a picked row, on
/// which the solid one read at 2.41 in Dracula, 2.50 in Pollux, 2.60 in
/// Eridanus, 3.22 in Gentleman, 3.56 in Altair, 4.01 in Sirius and 4.42 in
/// Regulus.
pub fn lit_fill(visuals: &Visuals) -> Color32 {
    if contrast(on_picked(visuals), accent(visuals)) >= READABLE { accent(visuals) } else { row_picked(visuals) }
}

/// WCAG AA contrast for normal text: below it, text is hard to read.
pub const READABLE: f32 = 4.5;

/// The contrast a mark needs to be told apart from what it is on.
pub const STANDS_OUT: f32 = 3.0;

/// How much of the strong text colour marks a disk bar's used part when the
/// accent is too weak against the panel to be that part itself.
pub const BAR_MARK_OPACITY: f32 = 0.6;

/// How much of the text colour shows in a disk bar's track when the accent
/// is too weak against the panel to be the used part.
pub const BAR_TRACK_OPACITY: f32 = 0.15;

/// Whether the accent stands out from the panel at [`STANDS_OUT`]: then it
/// is a disk bar's used part, else a neutral mark is.
pub fn accent_stands_out(visuals: &Visuals) -> bool {
    contrast(accent(visuals), visuals.panel_fill) >= STANDS_OUT
}

/// The used part of a disk's usage bar: the accent where it stands out from
/// the panel at 3:1 (Lumen's light blue reads at 1.55 there, its dark blue at
/// 2.33 and Space's purple at 2.56), else a mark in the strong colour laid
/// over the panel.
pub fn bar_used(visuals: &Visuals) -> Color32 {
    if accent_stands_out(visuals) {
        accent(visuals)
    } else {
        over(visuals.strong_text_color().gamma_multiply(BAR_MARK_OPACITY), visuals.panel_fill)
    }
}

/// The empty part of a disk's usage bar, under its used part: the accent as
/// see-through as a hovered row where the accent is that used part, else the
/// text colour laid lightly over whatever the bar sits on. (egui's field
/// colour read at 1.06-1.22 on the panel: the bar showed only how much was
/// used, not out of what.)
pub fn bar_track(visuals: &Visuals) -> Color32 {
    if accent_stands_out(visuals) {
        row_hover(visuals)
    } else {
        visuals.text_color().gamma_multiply(BAR_TRACK_OPACITY)
    }
}

/// The Percent Full bar's track: [`bar_track`] as it shows on the panel,
/// solid, so the percent past a short used part reads the same on a picked
/// or hovered drive row as on a plain one.
pub fn solid_bar_track(visuals: &Visuals) -> Color32 {
    over(bar_track(visuals), visuals.panel_fill)
}

/// The colour of the Percent Full label where it sits on a disk bar's used part: the one of [`on_accent`],
/// [`on_picked`] and the panel that reads best on it. The theme's on-accent
/// colour pairs with its accent; on the neutral mark of Lumen and Space no
/// light text reaches AA (2.38-3.50) while the panel colour does (5.66-6.91).
pub fn on_bar_used(visuals: &Visuals) -> Color32 {
    let used = bar_used(visuals);
    [on_accent(visuals), on_picked(visuals), visuals.panel_fill]
        .into_iter()
        .max_by(|a, b| contrast(*a, used).total_cmp(&contrast(*b, used)))
        .unwrap_or_else(|| on_picked(visuals))
}

/// WCAG contrast ratio of two opaque colours.
pub fn contrast(a: Color32, b: Color32) -> f32 {
    let luminance = |c: Color32| {
        let channel = |v: u8| {
            let v = v as f32 / 255.0;
            if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * channel(c.r()) + 0.7152 * channel(c.g()) + 0.0722 * channel(c.b())
    };
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// A see-through colour laid on an opaque one.
pub fn over(colour: Color32, under: Color32) -> Color32 {
    let rest = 1.0 - colour.a() as f32 / 255.0;
    let mix = |a: u8, b: u8| (a as f32 + b as f32 * rest).round().min(255.0) as u8;
    Color32::from_rgb(mix(colour.r(), under.r()), mix(colour.g(), under.g()), mix(colour.b(), under.b()))
}

/// Selected text in a frameless field on a popup (the path box, the tab
/// search) is lit with [`popup_text_selection`]. Only for fields with their
/// own frame: egui draws a focused default frame in the same colours.
pub fn see_through_text_selection(ui: &mut egui::Ui) {
    let visuals = ui.visuals_mut();
    let (fill, text) = popup_text_selection(visuals);
    visuals.selection.bg_fill = fill;
    visuals.selection.stroke.color = text;
}

/// How much of the accent shows behind text selected in a field on a popup:
/// a little less than in the rename field, as a popup is lighter than a field
/// in some schemes (Pollux), so the text still reads at AAA contrast.
pub const POPUP_SELECTION_OPACITY: f32 = 0.38;

/// The selection colours of a field on a popup, `(fill, text)`: like the
/// rename field's, with [`POPUP_SELECTION_OPACITY`].
pub fn popup_text_selection(visuals: &Visuals) -> (Color32, Color32) {
    (accent(visuals).gamma_multiply(POPUP_SELECTION_OPACITY), visuals.strong_text_color())
}

/// How much of the accent shows behind the name selected in the rename
/// field: less than a picked row, so the name reads at AAA contrast.
pub const RENAME_SELECTION_OPACITY: f32 = 0.4;

/// The selection colours of the rename field, `(fill, text)`: the accent,
/// see-through, behind the theme's strong text. The solid accent with
/// on-accent text passed WCAG but read poorly on the saturated accents
/// (Gentleman's pink, Eridanus' teal).
pub fn rename_text_selection(visuals: &Visuals) -> (Color32, Color32) {
    (accent(visuals).gamma_multiply(RENAME_SELECTION_OPACITY), visuals.strong_text_color())
}

/// Text drawn on the accent or on [`danger`].
pub fn on_accent(visuals: &Visuals) -> Color32 {
    visuals.selection.stroke.color
}

/// What cannot be undone: a permanent delete.
pub fn danger(visuals: &Visuals) -> Color32 {
    if visuals.dark_mode { Color32::from_rgb(200, 62, 62) } else { Color32::from_rgb(196, 43, 43) }
}

/// The background of a card inside a dialog.
pub fn card(visuals: &Visuals) -> Color32 {
    visuals.faint_bg_color
}

/// A color scheme, chosen in the Options window: the star-named
/// schemes with Lumen among them, then Dracula, Gentleman, Space and Aurora.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scheme {
    Sirius,
    Pollux,
    Eridanus,
    Lumen,
    Regulus,
    Altair,
    Dracula,
    Gentleman,
    Space,
    Aurora,
    /// One the user wrote (see `super::user_themes`).
    User(ThemeId),
}

impl Scheme {
    /// Every built-in scheme, in the order the Options window lists them.
    pub const ALL: [Scheme; 10] = [
        Scheme::Sirius,
        Scheme::Pollux,
        Scheme::Eridanus,
        Scheme::Lumen,
        Scheme::Regulus,
        Scheme::Altair,
        Scheme::Dracula,
        Scheme::Gentleman,
        Scheme::Space,
        Scheme::Aurora,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Scheme::Sirius => "Sirius",
            Scheme::Pollux => "Pollux",
            Scheme::Eridanus => "Eridanus",
            Scheme::Lumen => "Lumen",
            Scheme::Regulus => "Regulus",
            Scheme::Altair => "Altair",
            Scheme::Dracula => "Dracula",
            Scheme::Gentleman => "Gentleman",
            Scheme::Space => "Space",
            Scheme::Aurora => "Aurora",
            Scheme::User(id) => user_themes::name(id),
        }
    }

    /// The picture that moves behind its panels with Animated Backdrop on, for
    /// the schemes that have one.
    pub fn scene(self) -> Option<Scene> {
        match self {
            Scheme::Aurora => Some(Scene::Aurora),
            Scheme::Gentleman => Some(Scene::Gentleman),
            Scheme::Dracula => Some(Scene::Dracula),
            Scheme::Space => Some(Scene::Space),
            Scheme::Pollux => Some(Scene::Pollux),
            Scheme::Eridanus => Some(Scene::Eridanus),
            Scheme::Regulus => Some(Scene::Regulus),
            Scheme::Sirius => Some(Scene::Sirius),
            Scheme::Altair => Some(Scene::Altair),
            Scheme::Lumen | Scheme::User(_) => None,
        }
    }

    /// The built-in scheme named `name`, any case.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.name().eq_ignore_ascii_case(name))
    }

    /// The built-in scheme named `name`, else the user's theme of that name,
    /// whether or not its file is there; `None` for an empty name.
    pub fn named(name: &str) -> Option<Self> {
        let name = crate::layouts::clean_name(name)?;
        Self::from_name(&name).or_else(|| user_themes::named(&name).map(Scheme::User))
    }

    /// What it looks like when the system uses `theme`: Lumen follows it,
    /// every other scheme is always light or always dark. A user theme whose
    /// file is gone looks like Lumen. Every scheme
    /// has the glass look; Lumen frames its controls in egui's link blue,
    /// brighter than its selection.
    pub fn visuals(self, theme: egui::Theme) -> Visuals {
        match self.palette() {
            None => {
                let mut v = theme.default_visuals();
                let frame = see_through(v.hyperlink_color);
                glass(&mut v, frame);
                v
            }
            Some(palette) => palette.visuals(),
        }
    }

    /// Its colors; Lumen has none of its own, it is egui's, and neither has a
    /// user theme without a file.
    ///
    /// Sirius, Pollux, Eridanus, Regulus and Altair are Lumen's own take on
    /// each star. Dracula is draculatheme.com's palette,
    /// Gentleman is gentle-shell's Gentleman-Sexy on a dark plum instead of
    /// its black, Space is Lumen's purple glass, Aurora is Gentle Shell's. The buttons sit close to the
    /// panel, framed in a see-through accent.
    fn palette(self) -> Option<Palette> {
        Some(match self {
            Scheme::Lumen => return None,
            Scheme::User(id) => return user_themes::palette(id),
            // A blue-white star: a cool, bright light scheme.
            Scheme::Sirius => Palette {
                dark: false,
                background: hex(0xF4F7FB),
                surface: hex(0xFFFFFF),
                inner: hex(0xFFFFFF),
                widget: hex(0xEBF0F7),
                frame: glass_frame(0x2F6FEB),
                border: hex(0xC5CFDD),
                text: hex(0x3A4250),
                strong: hex(0x10151C),
                accent: hex(0x2F6FEB),
                on_accent: hex(0xFFFFFF),
                link: hex(0x2F6FEB),
                warning: hex(0xB26A00),
                error: hex(0xC42B2B),
            },
            // An orange giant: warm browns and amber.
            Scheme::Pollux => Palette {
                dark: true,
                background: hex(0x1E1A16),
                surface: hex(0x26211C),
                inner: hex(0x15120F),
                widget: hex(0x27221D),
                frame: glass_frame(0xE0954A),
                border: hex(0x4A4036),
                text: hex(0xCFC4B6),
                strong: hex(0xF5ECE0),
                accent: hex(0xD9822B),
                on_accent: hex(0x1E1A16),
                link: hex(0xF0A85A),
                warning: hex(0xF2B86D),
                error: hex(0xE5604D),
            },
            // The river constellation: deep navy and teal.
            Scheme::Eridanus => Palette {
                dark: true,
                background: hex(0x0F1724),
                surface: hex(0x152033),
                inner: hex(0x0A101A),
                widget: hex(0x162133),
                frame: glass_frame(0x3BBDB5),
                border: hex(0x2E3F5C),
                text: hex(0xB4C2D6),
                strong: hex(0xEAF1FB),
                accent: hex(0x1FA7A0),
                on_accent: hex(0x0A101A),
                link: hex(0x4FD1C5),
                warning: hex(0xF2B86D),
                error: hex(0xF2647A),
            },
            // A blue-white star at night: slate and blue-violet.
            Scheme::Regulus => Palette {
                dark: true,
                background: hex(0x1A1B26),
                surface: hex(0x222433),
                inner: hex(0x12131B),
                widget: hex(0x232534),
                frame: glass_frame(0x7480EA),
                border: hex(0x3D4159),
                text: hex(0xBFC3DA),
                strong: hex(0xF0F1FA),
                accent: hex(0x5563DE),
                on_accent: hex(0xFFFFFF),
                link: hex(0x8C98FF),
                warning: hex(0xF2B86D),
                error: hex(0xF26D7D),
            },
            // A white star in a summer sky: warm paper and burnt orange.
            Scheme::Altair => Palette {
                dark: false,
                background: hex(0xFAF6EF),
                surface: hex(0xFFFDF8),
                inner: hex(0xFFFFFF),
                widget: hex(0xF3ECE1),
                frame: glass_frame(0xB8501A),
                border: hex(0xD8CCB8),
                text: hex(0x4A4036),
                strong: hex(0x1C1712),
                accent: hex(0xB8501A),
                on_accent: hex(0xFFFFFF),
                link: hex(0xB8501A),
                warning: hex(0x9A6700),
                error: hex(0xC42B2B),
            },
            Scheme::Dracula => Palette {
                dark: true,
                background: hex(0x282A36),
                surface: hex(0x21222C),
                inner: hex(0x191A21),
                widget: hex(0x2F3140),
                frame: glass_frame(0xBD93F9),
                border: hex(0x44475A),
                text: hex(0xF8F8F2),
                strong: hex(0xFFFFFF),
                accent: hex(0xBD93F9),
                on_accent: hex(0x282A36),
                link: hex(0x8BE9FD),
                warning: hex(0xFFB86C),
                error: hex(0xFF5555),
            },
            Scheme::Gentleman => Palette {
                dark: true,
                background: hex(0x221820),
                surface: hex(0x2A1E27),
                inner: hex(0x170F15),
                widget: hex(0x2C1F28),
                frame: glass_frame(0xE0306F),
                border: hex(0x563040),
                text: hex(0xD2CBD0),
                strong: hex(0xF6EFF3),
                accent: hex(0xF43888),
                on_accent: hex(0x060407),
                link: hex(0xFF4F9A),
                warning: hex(0xF2B86D),
                error: hex(0xFF718F),
            },
            // Purple glass: controls barely lighter than the panel, framed in
            // see-through lavender (no real blur behind them).
            Scheme::Space => Palette {
                dark: true,
                background: hex(0x221D25),
                surface: hex(0x29222D),
                inner: hex(0x1A161D),
                widget: hex(0x2A2330),
                frame: SPACE_BORDER,
                border: SPACE_BORDER,
                text: hex(0xC9B3DD),
                strong: hex(0xF3ECF9),
                accent: hex(0x7A4A96),
                on_accent: hex(0xF3ECF9),
                link: hex(0xB98BE0),
                warning: hex(0xF2B86D),
                error: hex(0xFF7A9A),
            },
            // Northern lights: mint green on night blue. Upstream mixes the
            // button, separator and link colors from the other three. The
            // accent is a shade under its mint (#5CF2B8, on the frames), which
            // is too light for white text over it see-through (6.41 where a
            // selected text needs 7); the buttons one under its raised color.
            Scheme::Aurora => Palette {
                dark: true,
                background: hex(0x070A14),
                surface: hex(0x0B101C),
                inner: hex(0x04060C),
                widget: hex(0x112427),
                frame: glass_frame(0x5CF2B8),
                border: hex(0x41444D),
                text: hex(0xEEF1F8),
                strong: hex(0xFFFFFF),
                accent: hex(0x52DAA6),
                on_accent: hex(0x070A14),
                link: hex(0x88F2CB),
                warning: hex(0xF2B86D),
                error: hex(0xFF718F),
            },
        })
    }
}

/// How much shows through a glass frame.
const GLASS_FRAME_ALPHA: u8 = 0x99;
/// The opaque `color` as a glass frame.
pub(super) const fn see_through(color: Color32) -> Color32 {
    Color32::from_rgba_unmultiplied_const(color.r(), color.g(), color.b(), GLASS_FRAME_ALPHA)
}
/// A glass frame in `rgb`.
const fn glass_frame(rgb: u32) -> Color32 {
    see_through(hex(rgb))
}
/// Space's frames and separators: its lavender, see-through.
const SPACE_BORDER: Color32 = glass_frame(0x9060AA);
/// How round the controls are.
const GLASS_CORNERS: u8 = 6;
/// How round windows and menus are.
const GLASS_WINDOW_CORNERS: u8 = 10;

/// The glass look on top of a scheme's colors: controls at rest and
/// windows framed in `frame`, rounder corners (there is no real blur behind
/// them). Hovered, pressed and open controls keep their own frames, so the
/// see-through one marks a control at rest.
fn glass(v: &mut Visuals, frame: Color32) {
    v.window_stroke = egui::Stroke::new(1.0, frame);
    let w = &mut v.widgets;
    w.inactive.bg_stroke = egui::Stroke::new(1.0, frame);
    for state in [&mut w.noninteractive, &mut w.inactive, &mut w.hovered, &mut w.active, &mut w.open] {
        state.corner_radius = egui::CornerRadius::same(GLASS_CORNERS);
    }
    v.window_corner_radius = egui::CornerRadius::same(GLASS_WINDOW_CORNERS);
    v.menu_corner_radius = egui::CornerRadius::same(GLASS_WINDOW_CORNERS);
}

pub(super) const fn hex(rgb: u32) -> Color32 {
    Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

/// A scheme's colors, by role.
#[derive(Debug, Clone, Copy)]
pub(super) struct Palette {
    pub(super) dark: bool,
    /// Panels and the window.
    pub(super) background: Color32,
    /// Popups and menus.
    pub(super) surface: Color32,
    /// Inside text fields.
    pub(super) inner: Color32,
    /// Buttons and other controls at rest, close to the background.
    pub(super) widget: Color32,
    /// Around buttons at rest and windows: the accent, see-through.
    pub(super) frame: Color32,
    /// Separators, and around hovered and open controls.
    pub(super) border: Color32,
    pub(super) text: Color32,
    /// Hovered and pressed text, headings.
    pub(super) strong: Color32,
    /// Selected rows; see [`accent`].
    pub(super) accent: Color32,
    /// Text on the accent.
    pub(super) on_accent: Color32,
    pub(super) link: Color32,
    pub(super) warning: Color32,
    pub(super) error: Color32,
}

impl Palette {
    /// egui's own visuals for a light or dark scheme, in these colors.
    pub(super) fn visuals(&self) -> Visuals {
        let mut v = if self.dark { Visuals::dark() } else { Visuals::light() };
        let stroke = |width, color| egui::Stroke::new(width, color);
        let hovered = self.widget.lerp_to_gamma(self.strong, 0.08);
        let pressed = self.widget.lerp_to_gamma(self.strong, 0.16);
        v.panel_fill = self.background;
        v.window_fill = self.surface;
        v.extreme_bg_color = self.inner;
        v.faint_bg_color = self.background.lerp_to_gamma(self.strong, 0.04);
        v.code_bg_color = self.widget;
        v.hyperlink_color = self.link;
        v.warn_fg_color = self.warning;
        v.error_fg_color = self.error;
        v.selection.bg_fill = self.accent;
        v.selection.stroke = stroke(1.0, self.on_accent);
        let w = &mut v.widgets;
        w.noninteractive.bg_fill = self.background;
        w.noninteractive.weak_bg_fill = self.background;
        w.noninteractive.bg_stroke = stroke(1.0, self.border);
        w.noninteractive.fg_stroke = stroke(1.0, self.text);
        w.inactive.bg_fill = self.widget;
        w.inactive.weak_bg_fill = self.widget;
        w.inactive.fg_stroke = stroke(1.0, self.text.lerp_to_gamma(self.strong, 0.5));
        w.hovered.bg_fill = hovered;
        w.hovered.weak_bg_fill = hovered;
        w.hovered.bg_stroke = stroke(1.0, self.border.lerp_to_gamma(self.strong, 0.3));
        w.hovered.fg_stroke = stroke(1.5, self.strong);
        w.active.bg_fill = pressed;
        w.active.weak_bg_fill = pressed;
        w.active.bg_stroke = stroke(1.0, self.accent);
        w.active.fg_stroke = stroke(2.0, self.strong);
        w.open.bg_fill = self.background;
        w.open.weak_bg_fill = hovered;
        w.open.bg_stroke = stroke(1.0, self.border);
        w.open.fg_stroke = stroke(1.0, self.text.lerp_to_gamma(self.strong, 0.5));
        glass(&mut v, self.frame);
        v
    }
}

/// Whether corners are drawn round: Round Corners squares the menus' ones
/// along with the rest (see `crate::appearance`).
pub fn rounded(visuals: &Visuals) -> bool {
    visuals.menu_corner_radius != egui::CornerRadius::ZERO
}

/// A corner of `radius` for what Lumen paints itself (rows, tabs, boxes),
/// square while Round Corners is off.
pub fn corners(visuals: &Visuals, radius: u8) -> egui::CornerRadius {
    if rounded(visuals) { egui::CornerRadius::same(radius) } else { egui::CornerRadius::ZERO }
}

/// The schemes in use: one for both, or one per system theme when
/// `follow_system` is on (the "System Light / Dark Scheme" option).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Schemes {
    pub scheme: Scheme,
    pub follow_system: bool,
    pub light: Scheme,
    pub dark: Scheme,
}

impl Default for Schemes {
    fn default() -> Self {
        Self { scheme: Scheme::Lumen, follow_system: false, light: Scheme::Lumen, dark: Scheme::Lumen }
    }
}

impl Schemes {
    /// The scheme shown while the system uses `theme`.
    pub fn for_theme(&self, theme: egui::Theme) -> Scheme {
        match (self.follow_system, theme) {
            (false, _) => self.scheme,
            (true, egui::Theme::Light) => self.light,
            (true, egui::Theme::Dark) => self.dark,
        }
    }

    /// Gives `ctx` the visuals of both system themes; egui shows the one the system uses.
    pub fn apply(&self, ctx: &egui::Context) {
        for theme in [egui::Theme::Dark, egui::Theme::Light] {
            ctx.set_visuals_of(theme, self.for_theme(theme).visuals(theme));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::Theme;

    #[test]
    fn the_schemes_are_the_star_named_ones_with_lumen_then_dracula_gentleman_space_and_aurora() {
        let names: Vec<&str> = Scheme::ALL.iter().map(|s| s.name()).collect();
        assert_eq!(names, ["Sirius", "Pollux", "Eridanus", "Lumen", "Regulus", "Altair", "Dracula", "Gentleman", "Space", "Aurora"]);
        for scheme in Scheme::ALL {
            assert_eq!(Scheme::from_name(scheme.name()), Some(scheme));
            assert_eq!(Scheme::from_name(&scheme.name().to_uppercase()), Some(scheme), "any case");
        }
        assert_eq!(Scheme::from_name("Voidstar"), None);
        assert_eq!(Scheme::from_name(""), None);
    }

    #[test]
    fn lumen_keeps_its_current_colors_and_follows_the_system() {
        for (theme, egui) in [(Theme::Dark, Visuals::dark()), (Theme::Light, Visuals::light())] {
            let v = Scheme::Lumen.visuals(theme);
            assert_eq!(v.dark_mode, egui.dark_mode, "{theme:?}");
            assert_eq!((v.panel_fill, v.window_fill, v.selection), (egui.panel_fill, egui.window_fill, egui.selection), "{theme:?}");
            assert_eq!(v.widgets.inactive.bg_fill, egui.widgets.inactive.bg_fill, "{theme:?}");
            assert_eq!(v.widgets.noninteractive.fg_stroke, egui.widgets.noninteractive.fg_stroke, "{theme:?}");
            assert_ne!(v, egui, "{theme:?}: with the glass look");
            let [r, g, b, _] = egui.hyperlink_color.to_srgba_unmultiplied();
            let frame = Color32::from_rgba_unmultiplied(r, g, b, GLASS_FRAME_ALPHA);
            assert_eq!((v.widgets.inactive.bg_stroke.color, v.window_stroke.color), (frame, frame), "{theme:?}: framed in see-through link blue");
        }
    }

    #[test]
    fn every_scheme_is_glass() {
        for scheme in Scheme::ALL {
            for theme in [Theme::Dark, Theme::Light] {
                let v = scheme.visuals(theme);
                let frame = v.widgets.inactive.bg_stroke.color;
                assert!(frame.a() > 0 && frame.a() < 255, "{scheme:?} {theme:?}: buttons framed see-through, {frame:?}");
                assert_eq!(v.window_stroke.color, frame, "{scheme:?} {theme:?}: windows in the same frame");
                for w in [v.widgets.noninteractive, v.widgets.inactive, v.widgets.hovered, v.widgets.active, v.widgets.open] {
                    assert_eq!(w.corner_radius, egui::CornerRadius::same(GLASS_CORNERS), "{scheme:?} {theme:?}: rounded controls");
                }
                let windows = egui::CornerRadius::same(GLASS_WINDOW_CORNERS);
                assert_eq!((v.window_corner_radius, v.menu_corner_radius), (windows, windows), "{scheme:?} {theme:?}");
            }
        }
    }

    /// Below this contrast a button reads as part of the panel, told apart
    /// by its glass frame rather than its fill.
    const CLOSE_TO_THE_PANEL: f32 = 1.3;

    #[test]
    fn the_fixed_schemes_buttons_sit_close_to_the_panel() {
        for scheme in Scheme::ALL.into_iter().filter(|&s| s != Scheme::Lumen) {
            let v = scheme.visuals(Theme::Dark);
            let step = contrast(v.widgets.inactive.bg_fill, v.panel_fill);
            assert!(step < CLOSE_TO_THE_PANEL, "{scheme:?}: a button {step:.2} away from the panel");
        }
    }

    #[test]
    fn dracula_uses_the_editors_palette() {
        let v = Scheme::Dracula.visuals(Theme::Light);
        assert!(v.dark_mode, "a dark scheme, also while the system is light");
        assert_eq!(v.panel_fill, hex(0x282A36), "background");
        assert_eq!(v.widgets.noninteractive.fg_stroke.color, hex(0xF8F8F2), "foreground");
        assert_eq!(v.selection.bg_fill, hex(0xBD93F9), "purple");
        assert_eq!(v.hyperlink_color, hex(0x8BE9FD), "cyan");
        assert_eq!(v.error_fg_color, hex(0xFF5555), "red");
        assert_eq!(v.warn_fg_color, hex(0xFFB86C), "orange");
        assert_eq!(v.widgets.noninteractive.bg_stroke.color, hex(0x44475A), "current line, on separators");
        assert_eq!(v.window_stroke.color, glass_frame(0xBD93F9), "framed in see-through purple");
    }

    #[test]
    fn gentleman_uses_gentle_shells_pink() {
        let v = Scheme::Gentleman.visuals(Theme::Light);
        assert!(v.dark_mode);
        assert_eq!(v.panel_fill, hex(0x221820), "a dark plum, not gentle-shell's black bg");
        assert!(contrast(v.panel_fill, Color32::BLACK) > 1.15, "lifted from black");
        assert_eq!(v.widgets.active.fg_stroke.color, hex(0xF6EFF3), "text");
        assert_eq!(v.widgets.noninteractive.bg_stroke.color, hex(0x563040), "border, on separators");
        assert_eq!(v.selection.bg_fill, hex(0xF43888), "accent, the theme's own pink");
        assert_eq!(v.selection.stroke.color, hex(0x060407), "bg, readable on the pink");
        assert_eq!(v.hyperlink_color, hex(0xFF4F9A), "activePink");
        assert_eq!(v.error_fg_color, hex(0xFF718F), "error");
        assert_eq!(v.warn_fg_color, hex(0xF2B86D), "warning");
    }

    #[test]
    fn space_is_purple_glass() {
        let v = Scheme::Space.visuals(Theme::Light);
        assert!(v.dark_mode);
        assert_eq!(v.panel_fill, hex(0x221D25), "panel");
        assert_eq!(v.widgets.inactive.bg_fill, hex(0x2A2330), "buttons close to the panel");
        let border = v.widgets.inactive.bg_stroke.color;
        assert_eq!(border, SPACE_BORDER, "buttons framed in see-through lavender");
        assert!(border.a() < 255);
        assert_eq!(v.window_stroke.color, border);
        assert_eq!(v.selection.bg_fill, hex(0x7A4A96), "purple selection");
        assert_eq!(v.widgets.noninteractive.fg_stroke.color, hex(0xC9B3DD), "lavender text");
    }

    #[test]
    fn aurora_is_gentle_shells_mint_on_night_blue() {
        let v = Scheme::Aurora.visuals(Theme::Light);
        assert!(v.dark_mode, "a dark scheme, also while the system is light");
        assert_eq!(v.panel_fill, hex(0x070A14), "bg");
        assert_eq!(v.widgets.noninteractive.fg_stroke.color, hex(0xEEF1F8), "text");
        assert_eq!(v.selection.bg_fill, hex(0x52DAA6), "accent, a shade darker so text reads over it");
        assert_eq!(v.hyperlink_color, hex(0x88F2CB), "active accent");
        assert_eq!(v.widgets.inactive.bg_fill, hex(0x112427), "raised, a shade closer to the panel");
        assert_eq!(v.widgets.noninteractive.bg_stroke.color, hex(0x41444D), "border, on separators");
        assert_eq!(v.window_stroke.color, glass_frame(0x5CF2B8), "framed in see-through mint");
        assert!(accent_stands_out(&v));
    }

    #[test]
    fn every_other_scheme_looks_the_same_whatever_the_system_uses() {
        let light = [Scheme::Sirius, Scheme::Altair];
        for scheme in Scheme::ALL.into_iter().filter(|&s| s != Scheme::Lumen) {
            assert_eq!(scheme.visuals(Theme::Dark), scheme.visuals(Theme::Light), "{scheme:?}");
            assert_eq!(scheme.visuals(Theme::Dark).dark_mode, !light.contains(&scheme), "{scheme:?}");
        }
    }

    #[test]
    fn every_scheme_keeps_text_readable() {
        for scheme in Scheme::ALL {
            for theme in [Theme::Dark, Theme::Light] {
                let v = scheme.visuals(theme);
                let text = contrast(v.widgets.noninteractive.fg_stroke.color, v.panel_fill);
                assert!(text >= 4.5, "{scheme:?} {theme:?}: text on the panel {text:.2}");
                let selected = contrast(v.selection.stroke.color, v.selection.bg_fill);
                assert!(selected >= 4.5, "{scheme:?} {theme:?}: text on a selected row {selected:.2}");
                let strong = contrast(v.strong_text_color(), v.window_fill);
                assert!(strong >= 4.5, "{scheme:?} {theme:?}: strong text in a popup {strong:.2}");
            }
        }
    }

    #[test]
    fn one_scheme_serves_both_system_themes_until_the_system_switch_is_on() {
        let one = Schemes { scheme: Scheme::Dracula, follow_system: false, light: Scheme::Sirius, dark: Scheme::Gentleman };
        assert_eq!((one.for_theme(Theme::Light), one.for_theme(Theme::Dark)), (Scheme::Dracula, Scheme::Dracula));
        let per_theme = Schemes { follow_system: true, ..one };
        assert_eq!((per_theme.for_theme(Theme::Light), per_theme.for_theme(Theme::Dark)), (Scheme::Sirius, Scheme::Gentleman));
        assert_eq!(Schemes::default(), Schemes { scheme: Scheme::Lumen, follow_system: false, light: Scheme::Lumen, dark: Scheme::Lumen });
    }

    #[test]
    fn applying_gives_the_context_each_system_themes_visuals() {
        let ctx = egui::Context::default();
        Schemes { scheme: Scheme::Lumen, follow_system: true, light: Scheme::Sirius, dark: Scheme::Gentleman }.apply(&ctx);
        assert_eq!(ctx.style_of(Theme::Light).visuals, Scheme::Sirius.visuals(Theme::Light));
        assert_eq!(ctx.style_of(Theme::Dark).visuals, Scheme::Gentleman.visuals(Theme::Dark));
        Schemes::default().apply(&ctx);
        assert_eq!(ctx.style_of(Theme::Light).visuals, Scheme::Lumen.visuals(Theme::Light), "back to Lumen's own");
        assert_eq!(ctx.style_of(Theme::Dark).visuals, Scheme::Lumen.visuals(Theme::Dark));
    }

    #[test]
    fn a_picked_row_is_lit_more_than_a_hovered_one_and_its_text_stays_readable_in_every_scheme() {
        const { assert!(ROW_HOVER_OPACITY < ROW_PICKED_OPACITY && ROW_PICKED_OPACITY < 1.0, "hover lighter than picked, picked not solid") };
        for scheme in Scheme::ALL {
            for theme in [Theme::Dark, Theme::Light] {
                let v = scheme.visuals(theme);
                assert_eq!(row_picked(&v), accent(&v).gamma_multiply(ROW_PICKED_OPACITY), "{}", scheme.name());
                let behind = over(row_picked(&v), v.panel_fill);
                // The name and the words a search marks in it, on a picked row.
                assert!(contrast(v.text_color(), behind) >= 3.5, "{} text: {}", scheme.name(), contrast(v.text_color(), behind));
                assert!(contrast(v.hyperlink_color, behind) >= 2.0, "{} marks: {}", scheme.name(), contrast(v.hyperlink_color, behind));
                // The Options window's picked row, all in the strong colour.
                let menu = over(row_picked(&v), v.window_fill);
                let ratio = contrast(v.strong_text_color(), menu);
                assert!(ratio >= 4.5, "{scheme:?} {theme:?}: an option picked in the menu {ratio:.2}");
            }
        }
    }

    /// The active tab, the folder on screen in the side panel, the zoom box
    /// and the view picked in the zoom panel are lit with [`lit_fill`] under
    /// [`on_picked`] text: the solid accent where that text reads on it
    /// (Lumen in both system themes, Space), else the see-through accent of
    /// a picked row, on which the solid one read at 2.41 in Dracula, 2.50 in
    /// Pollux, 2.60 in Eridanus, 3.22 in Gentleman, 3.56 in Altair, 4.01 in
    /// Sirius and 4.42 in Regulus. The tabs and the side panel sit on the
    /// panel, the zoom box on a field, the zoom panel on a popup.
    #[test]
    fn a_lit_tab_place_or_zoom_box_reads_at_aa_in_every_scheme() {
        for scheme in Scheme::ALL {
            for theme in [Theme::Dark, Theme::Light] {
                let v = scheme.visuals(theme);
                let solid = contrast(on_picked(&v), accent(&v)) >= READABLE;
                assert_eq!(lit_fill(&v), if solid { accent(&v) } else { row_picked(&v) }, "{scheme:?} {theme:?}");
                assert_eq!(solid, matches!(scheme, Scheme::Lumen | Scheme::Space), "{scheme:?} {theme:?}: the solid accent exactly for Lumen and Space");
                for (place, under) in [("panel", v.panel_fill), ("field", v.extreme_bg_color), ("popup", v.window_fill)] {
                    let lit = contrast(on_picked(&v), over(lit_fill(&v), under));
                    assert!(lit >= READABLE, "{scheme:?} {theme:?}: on the lit part over the {place} {lit:.2}");
                    let unlit = contrast(on_picked(&v), under);
                    assert!(unlit >= READABLE, "{scheme:?} {theme:?}: on the {place} {unlit:.2}");
                }
                let stands_out = contrast(over(lit_fill(&v), v.panel_fill), v.panel_fill);
                assert!(stands_out >= 1.5, "{scheme:?} {theme:?}: the lit part on the panel {stands_out:.2}");
            }
        }
    }

    /// The disk bars: the field colour left their empty part invisible on the
    /// panel (1.06-1.22), so the bar showed only how much was used, not out of
    /// what; and Lumen's and Space's accents read at 1.55-2.56 on the panel.
    /// The track is the see-through accent where the accent stands out from
    /// the panel, else the text colour laid lightly over it; the used part is
    /// the accent there, else a mark in the strong colour on the panel.
    /// The Percent Full bar's track carries the percent past a short used
    /// part, so it is solid: laid over a picked drive row (`row_picked`)
    /// the see-through track read at 4.04 in Dracula and 4.31 in Pollux.
    #[test]
    fn the_percent_on_a_drive_bars_track_reads_at_aa_on_any_row_in_every_scheme() {
        for scheme in Scheme::ALL {
            for theme in [Theme::Dark, Theme::Light] {
                let v = scheme.visuals(theme);
                let track = solid_bar_track(&v);
                assert_eq!(track.a(), 255, "{scheme:?} {theme:?}: solid, whatever the row under it");
                assert_eq!(track, over(bar_track(&v), v.panel_fill), "{scheme:?} {theme:?}: the track as it shows on the panel");
                let read = contrast(on_picked(&v), track);
                assert!(read >= READABLE, "{scheme:?} {theme:?}: the percent on the track {read:.2}");
            }
        }
    }

    #[test]
    fn a_disk_bar_shows_its_empty_part_on_the_panel_and_its_used_part_on_that_in_every_scheme() {
        for scheme in Scheme::ALL {
            for theme in [Theme::Dark, Theme::Light] {
                let v = scheme.visuals(theme);
                let accent_stands_out = contrast(accent(&v), v.panel_fill) >= STANDS_OUT;
                assert_eq!(super::accent_stands_out(&v), accent_stands_out, "{scheme:?} {theme:?}");
                assert_eq!(bar_track(&v), if accent_stands_out { row_hover(&v) } else { v.text_color().gamma_multiply(BAR_TRACK_OPACITY) }, "{scheme:?} {theme:?}");
                assert_eq!(bar_used(&v), if accent_stands_out { accent(&v) } else { over(v.strong_text_color().gamma_multiply(BAR_MARK_OPACITY), v.panel_fill) }, "{scheme:?} {theme:?}");
                let track = over(bar_track(&v), v.panel_fill);
                let empty = contrast(track, v.panel_fill);
                assert!(empty >= 1.2, "{scheme:?} {theme:?}: the empty part on the panel {empty:.2}");
                let field = contrast(v.extreme_bg_color, v.panel_fill);
                assert!(empty > field, "{scheme:?} {theme:?}: the empty part {empty:.2} must beat the field colour it was {field:.2}");
                let used = contrast(bar_used(&v), track);
                assert!(used >= 2.3, "{scheme:?} {theme:?}: the used part on the empty one {used:.2}");
                // The percent reads inside the used part and, when it sits there,
                // on the track over the panel.
                let inside = contrast(on_bar_used(&v), bar_used(&v));
                assert!(inside >= READABLE, "{scheme:?} {theme:?}: the percent in the used part {inside:.2}");
                let on_track = contrast(on_picked(&v), track);
                assert!(on_track >= READABLE, "{scheme:?} {theme:?}: the percent on the track {on_track:.2}");
            }
        }
    }

    /// The context menu lights its cursor row with `row_picked`, like the
    /// path popup, and marks the typed letters in the link colour. On egui's
    /// solid accent the marks vanished in Sirius and Altair (the link colour
    /// is the accent there: contrast 1.00).
    #[test]
    fn the_context_menu_cursor_row_keeps_its_text_and_marked_letters_readable_in_every_scheme() {
        for scheme in Scheme::ALL {
            for theme in [Theme::Dark, Theme::Light] {
                let v = scheme.visuals(theme);
                // The menu's own background, with its cursor row over it.
                let row = over(row_picked(&v), v.window_fill);
                let (text, marks) = (contrast(v.text_color(), row), contrast(v.hyperlink_color, row));
                assert!(text >= 3.5, "{scheme:?} {theme:?}: menu text on the cursor row {text:.2}");
                // As for the file list's and the popup's marked words (the
                // link colour on a picked row): apart from the highlight.
                assert!(marks >= 2.0, "{scheme:?} {theme:?}: marked letters on the cursor row {marks:.2}");
            }
        }
    }

    #[test]
    fn text_selected_in_a_field_is_very_readable_in_every_scheme() {
        const { assert!(POPUP_SELECTION_OPACITY < RENAME_SELECTION_OPACITY && RENAME_SELECTION_OPACITY < ROW_PICKED_OPACITY, "lighter than a picked row") };
        for scheme in Scheme::ALL {
            for theme in [Theme::Dark, Theme::Light] {
                let v = scheme.visuals(theme);
                let rename = rename_text_selection(&v);
                let popup = popup_text_selection(&v);
                assert_eq!(rename, (accent(&v).gamma_multiply(RENAME_SELECTION_OPACITY), v.strong_text_color()), "{scheme:?} {theme:?}");
                assert_eq!(popup, (accent(&v).gamma_multiply(POPUP_SELECTION_OPACITY), v.strong_text_color()), "{scheme:?} {theme:?}");
                // The rename field on its own background, and the path box and
                // the tab search, frameless fields on a popup.
                for (place, (fill, text), field) in [("rename field", rename, v.text_edit_bg_color()), ("popup", popup, v.window_fill)] {
                    let behind = over(fill, field);
                    // WCAG AAA for normal text.
                    let ratio = contrast(text, behind);
                    assert!(ratio >= 7.0, "{scheme:?} {theme:?} {place}: selected text {ratio:.2}");
                    // Still a selection: it stands out from the field at least
                    // as much as a hovered row does.
                    let lit = contrast(behind, field);
                    let hovered = contrast(over(row_hover(&v), field), field);
                    assert!(lit > hovered, "{scheme:?} {theme:?} {place}: selection {lit:.2}, a hovered row {hovered:.2}");
                }
            }
        }
    }

    #[test]
    fn applying_keeps_the_rest_of_the_style() {
        let ctx = egui::Context::default();
        ctx.all_styles_mut(|s| s.spacing.item_spacing = egui::vec2(7.0, 7.0));
        Schemes { scheme: Scheme::Dracula, ..Schemes::default() }.apply(&ctx);
        for theme in [Theme::Dark, Theme::Light] {
            assert_eq!(ctx.style_of(theme).spacing.item_spacing, egui::vec2(7.0, 7.0));
        }
    }
}
