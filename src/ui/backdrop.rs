//! The animated backdrop (Options > Animated Backdrop) of the schemes that
//! have a [`Scene`] (`Scheme::scene`): a moving picture painted once behind the
//! panels, which turn see-through. Each picture is one mesh: the scene and,
//! last, the veil with the panels' tint in it. To add one, see
//! `docs/features/options/new-scheme.md`.
//!
//! It moves at the rate chosen in Backdrop Motion, and only in a focused, shown
//! window in use, with Animations on; otherwise the last picture stays and no
//! frame is asked for. On battery it moves at Calm at most, and while saving
//! power not at all.

use std::f32::consts::TAU;
use std::sync::Arc;
use std::time::Duration;

use eframe::egui::{self, Color32, Mesh, Pos2, Rect};

use super::scenes;
use crate::appearance::BackdropMotion;
use crate::power::{self, Power};

/// How long without a key or the pointer, in seconds, before the scene rests:
/// nobody is watching it.
const IDLE: f64 = 120.0;
/// How much of the panel colour lies over the scene, across the whole window:
/// enough for body text to reach 4.5:1 over the brightest the scene can be.
/// Highlighted rows are solid over it (see `theme::SKY_STRIPE`).
pub const PANEL_OPACITY: f32 = 0.45;

/// Upstream's hash, in [0, 1): JavaScript's `Math.imul` and `>>>`.
pub(super) fn hash(a: i32, b: i32, c: i32) -> f64 {
    let h = a.wrapping_mul(374_761_393) ^ b.wrapping_mul(668_265_263) ^ c.wrapping_mul(1_442_695_041);
    let h = (h ^ (h as u32 >> 13) as i32).wrapping_mul(1_274_126_177) as u32;
    f64::from(h ^ (h >> 16)) / 4_294_967_296.0
}

/// The sky, at the top, the middle and the bottom.
const SKY: [Color32; 3] = [Color32::from_rgb(0x0B, 0x1A, 0x2E), Color32::from_rgb(0x07, 0x0A, 0x14), Color32::from_rgb(0x05, 0x06, 0x0D)];

const STARS: i32 = 140;
const STAR_COLOR: Color32 = Color32::from_rgb(0xE8, 0xF0, 0xFF);
/// A star at its brightest.
const STAR_ALPHA: f32 = 0.55;
/// A star is a cone of light this many radii wide, holding what a disc of its radius would.
const STAR_SPREAD: f32 = 1.7;
const STAR_SIDES: u16 = 6;

const CURTAIN_COLORS: [Color32; 3] = [Color32::from_rgb(0x5C, 0xF2, 0xB8), Color32::from_rgb(0x7A, 0xA8, 0xFF), Color32::from_rgb(0xB4, 0x8C, 0xFF)];
/// Each curtain's share of the height, speed and phase.
const CURTAINS: [(f64, f64, f64); 3] = [(0.42, 0.11, 0.0), (0.36, 0.08, 2.1), (0.30, 0.14, 4.2)];
/// Upstream's strip alpha: 0.1, and up to 0.14 more where the curtain is bright.
const CURTAIN_BASE: f32 = 0.1;
const CURTAIN_RANGE: f32 = 0.14;

const GLOW_COLOR: Color32 = CURTAIN_COLORS[0];
const GLOW_ALPHA: f32 = 0.25;
const GLOW_SIDES: u16 = 48;

/// The veil over the middle: upstream's strength (0.5) times 0.85.
const VEIL_PEAK: f32 = 0.5 * 0.85;
/// Steps across each of the veil's shoulders.
const VEIL_STEPS: u16 = 8;

/// The veil's alpha at `u`, the share of the width: none at the sides, full
/// over the middle, with smooth shoulders.
fn veil_alpha(u: f32) -> f32 {
    let step = |from: f32, to: f32| {
        let x = ((u - from) / (to - from)).clamp(0.0, 1.0);
        x * x * (3.0 - 2.0 * x)
    };
    VEIL_PEAK * step(0.10, 0.36) * (1.0 - step(0.64, 0.90))
}

/// Bands between consecutive columns of `rows` vertices each, the first at `base`.
pub(super) fn join(mesh: &mut Mesh, base: u32, columns: u32, rows: u32) {
    for column in 1..columns {
        let right = base + column * rows;
        let left = right - rows;
        for row in 0..rows - 1 {
            mesh.add_triangle(left + row, right + row, right + row + 1);
            mesh.add_triangle(left + row, right + row + 1, left + row + 1);
        }
    }
}

/// A soft disc: `colour` at the centre, fading out to nothing at `radius`.
pub(super) fn fan(mesh: &mut Mesh, centre: Pos2, radius: f32, sides: u16, colour: Color32) {
    let base = mesh.vertices.len() as u32;
    let sides = u32::from(sides);
    mesh.colored_vertex(centre, colour);
    for side in 0..sides {
        mesh.colored_vertex(centre + radius * egui::Vec2::angled(TAU * side as f32 / sides as f32), Color32::TRANSPARENT);
        mesh.add_triangle(base, base + 1 + side, base + 1 + (side + 1) % sides);
    }
}

/// What moves behind the panels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scene {
    Aurora,
    Gentleman,
    Dracula,
    Space,
    Pollux,
    Eridanus,
    Regulus,
    Sirius,
    Altair,
}

impl Scene {
    /// Paints the scene at second `t` over the whole `rect`, which has an area.
    fn paint(self, mesh: &mut Mesh, rect: Rect, t: f64) {
        match self {
            Scene::Aurora => aurora(mesh, rect, t),
            Scene::Gentleman => scenes::gentleman(mesh, rect, t),
            Scene::Dracula => scenes::dracula(mesh, rect, t),
            Scene::Space => scenes::space(mesh, rect, t),
            Scene::Pollux => scenes::pollux(mesh, rect, t),
            Scene::Eridanus => scenes::eridanus(mesh, rect, t),
            Scene::Regulus => scenes::regulus(mesh, rect, t),
            Scene::Sirius => scenes::sirius(mesh, rect, t),
            Scene::Altair => scenes::altair(mesh, rect, t),
        }
    }
}

/// `scene` at second `t` filling `rect`, under the panels' tint of `bg`.
/// Nothing for a rect with no area.
fn picture(scene: Scene, rect: Rect, t: f64, bg: Color32) -> Mesh {
    let mut mesh = Mesh::default();
    if rect.is_finite() && rect.width() > 0.0 && rect.height() > 0.0 {
        scene.paint(&mut mesh, rect, t);
        veil(&mut mesh, rect, bg);
    }
    mesh
}

/// Gentle Shell's Aurora (upstream's `crates/app/themes/scenes/aurora.js`): the
/// sky, the stars, three curtains and the horizon's glow.
fn aurora(mesh: &mut Mesh, rect: Rect, t: f64) {
    let (w, h) = (rect.width(), rect.height());
    let at = |x: f32, y: f32| rect.min + egui::vec2(x, y);

    for x in [0.0, w] {
        for (row, &colour) in SKY.iter().enumerate() {
            mesh.colored_vertex(at(x, h * row as f32 / 2.0), colour);
        }
    }
    join(mesh, 0, 2, 3);

    for i in 0..STARS {
        let centre = at(hash(i, 1, 0) as f32 * w, hash(i, 2, 0) as f32 * h * 0.7);
        let radius = 0.6 + hash(i, 4, 0) as f32 * 1.1;
        let twinkle = 0.5 + 0.5 * (t * (0.8 + hash(i, 3, 0) * 2.0) + f64::from(i)).sin();
        let alpha = STAR_ALPHA * (0.35 + 0.65 * twinkle as f32);
        fan(mesh, centre, radius * STAR_SPREAD, STAR_SIDES, STAR_COLOR.gamma_multiply(alpha));
    }

    // Upstream draws strips of 2 * step every step; one smooth strip has the
    // same look, each sample as opaque as two of them overlapping.
    let step = (w / 360.0).max(3.0);
    let samples = (w / step).ceil() as u32 + 1;
    for (k, (&(share, speed, phase), &colour)) in CURTAINS.iter().zip(&CURTAIN_COLORS).enumerate() {
        let base = mesh.vertices.len() as u32;
        for i in 0..samples {
            let x = (i as f32 * step).min(w);
            let u = f64::from(x / w);
            let wave = (u * 5.0 + t * speed * 6.0 + phase).sin() * 0.5 + (u * 9.0 - t * speed * 4.0 + phase * 2.0).sin() * 0.2;
            let top = h * (0.08 + 0.1 * k as f64 + 0.08 * wave) as f32;
            let len = h * (share * (0.75 + 0.25 * (u * 3.0 + t * 0.3 + phase).sin())) as f32;
            let bright = 0.5 + 0.5 * (u * 3.5 + t * speed * 7.0 + phase).sin();
            let a = CURTAIN_BASE + CURTAIN_RANGE * bright as f32;
            mesh.colored_vertex(at(x, top - len * 0.18), Color32::TRANSPARENT);
            mesh.colored_vertex(at(x, top), colour.gamma_multiply(1.0 - (1.0 - a) * (1.0 - a)));
            mesh.colored_vertex(at(x, top + len), Color32::TRANSPARENT);
        }
        join(mesh, base, samples, 3);
    }

    let centre = at(w * (0.5 + 0.4 * (t * 0.05).sin() as f32), h * 0.95);
    fan(mesh, centre, w.max(h) * 0.35, GLOW_SIDES, GLOW_COLOR.gamma_multiply(GLOW_ALPHA));
}

/// The veil and the panels' tint over a scene, as one layer of the panel colour `bg`.
fn veil(mesh: &mut Mesh, rect: Rect, bg: Color32) {
    let (w, h) = (rect.width(), rect.height());
    let at = |x: f32, y: f32| rect.min + egui::vec2(x, y);
    let shoulder = |from: f32| (0..=VEIL_STEPS).map(move |n| from + 0.26 * f32::from(n) / f32::from(VEIL_STEPS));
    let columns = [0.0].into_iter().chain(shoulder(0.10)).chain(shoulder(0.64)).chain([1.0]);
    let base = mesh.vertices.len() as u32;
    let mut count = 0;
    for u in columns {
        let colour = bg.gamma_multiply(1.0 - (1.0 - PANEL_OPACITY) * (1.0 - veil_alpha(u)));
        mesh.colored_vertex(at(u * w, 0.0), colour);
        mesh.colored_vertex(at(u * w, h), colour);
        count += 1;
    }
    join(mesh, base, count, 2);
}

/// The longest a pass moves the scene, so a long wait does not make it jump.
const LONGEST_STEP: f64 = 0.25;

/// What a picture was built for: the scene's second, the scene, the window and the panel colour.
type Picture = (f64, Scene, Rect, Color32);

/// The backdrop's clock and its last picture.
#[derive(Default)]
pub struct Backdrop {
    /// Seconds the scene has moved.
    clock: f64,
    /// egui's time at the last pass that moved it; None while still.
    last: Option<f64>,
    cache: Option<(Picture, Arc<Mesh>)>,
    /// egui's time at the last input.
    touched: f64,
    power: power::Watch,
}

impl Backdrop {
    /// Paints `scene` behind `ui`, the window's root, moving as chosen; None
    /// while the backdrop is off. Call it each pass before the panels: it tells
    /// them (see [`panel_frame`]) whether they are see-through.
    pub fn show(&mut self, ui: &mut egui::Ui, scene: Option<(Scene, BackdropMotion)>, animations: bool) {
        let ctx = ui.ctx().clone();
        ctx.data_mut(|d| d.insert_temp(shown_id(), scene.is_some()));
        let (now, predicted, input) = ctx.input(|i| (i.time, i.predicted_dt, !i.raw.events.is_empty()));
        if input {
            self.touched = now;
        }
        let Some((scene, chosen)) = scene else {
            self.pause();
            return;
        };
        // egui takes its predicted frame time off a delay: given back, so the
        // pass does not come too early and have to ask again.
        let early = Duration::try_from_secs_f32(predicted).unwrap_or_default() + Duration::from_millis(1);
        let mut fps = None;
        if chosen != BackdropMotion::Still && now - self.touched < IDLE && running(&ctx, animations) {
            fps = eased(chosen, self.power.now(&ctx, now)).fps();
            if fps.is_none() {
                // Saving power: look again whether it still is.
                ctx.request_repaint_after(power::POLL + early);
            }
        }
        if let Some(fps) = fps {
            ctx.request_repaint_after(self.advance(now, fps) + early);
        } else {
            self.pause();
        }
        let visuals = ui.visuals();
        let mesh = self.mesh(scene, ui.max_rect(), visuals.panel_fill, fps);
        ui.painter().add(egui::Shape::Mesh(mesh));
        // Stripes and tabs as strong as on the plain panel, without hiding the sky.
        let stripe = crate::ui::theme::scene_stripe(ui.visuals().dark_mode);
        ui.visuals_mut().faint_bg_color = stripe;
    }

    /// Moves the clock to egui's time `now`; returns how long the current tick
    /// of `fps` still lasts.
    fn advance(&mut self, now: f64, fps: f64) -> Duration {
        if let Some(last) = self.last.replace(now) {
            self.clock += (now - last).clamp(0.0, LONGEST_STEP);
        }
        let next = ((self.clock * fps).floor() + 1.0) / fps;
        Duration::from_secs_f64((next - self.clock).max(0.0))
    }

    /// Stops the clock: the time until it runs again does not count.
    pub fn pause(&mut self) {
        self.last = None;
    }

    /// The picture for the clock's tick of `fps`, or the last one's while still
    /// (None); built again only for a new tick, size or colour.
    fn mesh(&mut self, scene: Scene, rect: Rect, bg: Color32, fps: Option<f64>) -> Arc<Mesh> {
        let second = match (fps, &self.cache) {
            (Some(fps), _) => (self.clock * fps).floor() / fps,
            (None, Some(((second, ..), _))) => *second,
            (None, None) => self.clock,
        };
        let wanted = (second, scene, rect, bg);
        match &self.cache {
            Some((built, mesh)) if *built == wanted => mesh.clone(),
            _ => {
                let mesh = Arc::new(picture(scene, rect, second, bg));
                self.cache = Some((wanted, mesh.clone()));
                mesh
            }
        }
    }
}

/// The motion the power state leaves of the chosen one, as in Gentle Shell.
fn eased(motion: BackdropMotion, power: Power) -> BackdropMotion {
    match (motion, power) {
        (_, Power::Saving) => BackdropMotion::Still,
        (BackdropMotion::Fluid | BackdropMotion::Smooth, Power::Battery) => BackdropMotion::Calm,
        (motion, _) => motion,
    }
}

/// Whether the window lets the scene move: Animations on, in a focused window that is neither
/// minimized nor hidden.
fn running(ctx: &egui::Context, animations: bool) -> bool {
    animations && ctx.input(|i| i.focused && i.viewport().minimized != Some(true) && i.viewport().occluded != Some(true))
}

fn shown_id() -> egui::Id {
    egui::Id::new("lumen_backdrop_shown")
}

/// Whether the backdrop was painted behind this pass's panels.
pub fn shown(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp(shown_id())).unwrap_or(false)
}

/// A panel's usual `frame`, see-through while the backdrop is behind it.
pub fn panel_frame(ctx: &egui::Context, frame: egui::Frame) -> egui::Frame {
    if shown(ctx) { frame.fill(Color32::TRANSPARENT) } else { frame }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::theme::{Scheme, contrast, lit_fill, over, row_hover, row_picked, scene_stripe};
    use egui::{pos2, vec2};

    const FPS: f64 = 20.0;

    fn bg() -> Color32 {
        Scheme::Aurora.visuals(egui::Theme::Dark).panel_fill
    }

    #[test]
    fn the_hash_is_upstreams_down_to_the_last_bit() {
        // Computed with node: Math.imul and >>>.
        let known: [((i32, i32, i32), u32); 7] = [
            ((0, 0, 0), 0),
            ((0, 1, 0), 3_299_714_085),
            ((1, 1, 0), 266_528_168),
            ((7, 2, 0), 1_129_833_686),
            ((139, 4, 0), 2_983_455_419),
            ((100_000, 3, 9), 1_317_194_195),
            ((-1, 2, 3), 2_897_568_687),
        ];
        for ((a, b, c), h) in known {
            assert_eq!(hash(a, b, c), f64::from(h) / 4_294_967_296.0, "hash({a},{b},{c})");
        }
    }

    #[test]
    fn the_scene_covers_the_window_at_any_size_with_few_finite_vertices() {
        let sizes = [(3840.0, 2160.0), (1920.0, 1080.0), (800.0, 600.0), (90.0, 700.0), (700.0, 3.0), (2.0, 2.0), (0.01, 0.01)];
        for (w, h) in sizes {
            let rect = Rect::from_min_size(pos2(10.0, 20.0), vec2(w, h));
            for t in [0.0, 1.5, 3600.0] {
                let mesh = picture(Scene::Aurora, rect, t, bg());
                assert!(mesh.is_valid() && !mesh.indices.is_empty(), "{w}x{h}");
                assert!(mesh.vertices.iter().all(|v| v.pos.x.is_finite() && v.pos.y.is_finite()), "{w}x{h}");
                assert!(mesh.calc_bounds().contains_rect(rect), "{w}x{h}: {:?}", mesh.calc_bounds());
                assert!(mesh.vertices.len() <= 10_000, "{w}x{h}: {} vertices", mesh.vertices.len());
            }
        }
        for empty in [Rect::NOTHING, Rect::ZERO, Rect::EVERYTHING, Rect::from_min_size(pos2(5.0, 5.0), vec2(0.0, 100.0)), Rect::from_min_size(pos2(5.0, 5.0), vec2(100.0, -1.0))] {
            assert!(picture(Scene::Aurora, empty, 1.0, bg()).is_empty(), "{empty:?}");
        }
    }

    #[test]
    fn the_sky_runs_top_to_bottom_and_the_tint_is_the_panel_colour_thicker_under_the_veil() {
        assert_eq!(SKY, [Color32::from_rgb(0x0B, 0x1A, 0x2E), Color32::from_rgb(0x07, 0x0A, 0x14), Color32::from_rgb(0x05, 0x06, 0x0D)]);
        assert_eq!(VEIL_PEAK, 0.5 * 0.85);
        for (u, share) in [(0.0, 0.0), (0.10, 0.0), (0.23, 0.5), (0.36, 1.0), (0.5, 1.0), (0.64, 1.0), (0.77, 0.5), (0.90, 0.0), (1.0, 0.0)] {
            assert!((veil_alpha(u) - share * VEIL_PEAK).abs() < 1e-4, "at {u}: {}", veil_alpha(u));
        }
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(1000.0, 600.0));
        let mesh = picture(Scene::Aurora, rect, 0.0, bg());
        for (y, colour) in [(0.0, SKY[0]), (300.0, SKY[1]), (600.0, SKY[2])] {
            assert!(mesh.vertices.iter().any(|v| v.pos == pos2(0.0, y) && v.color == colour), "the sky at {y}");
        }
        // The veil ends the mesh: the sides carry the panel's tint alone.
        let at = |x: f32| mesh.vertices.iter().rev().find(|v| (v.pos.x - x).abs() < 0.01 && v.pos.y == 0.0).map(|v| v.color);
        assert_eq!(at(0.0), Some(bg().gamma_multiply(PANEL_OPACITY)));
        assert_eq!(at(1000.0), Some(bg().gamma_multiply(PANEL_OPACITY)));
        assert_eq!(at(360.0), Some(bg().gamma_multiply(1.0 - (1.0 - PANEL_OPACITY) * (1.0 - VEIL_PEAK))));
    }

    #[test]
    fn the_stars_and_curtains_follow_upstreams_formulas() {
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(1080.0, 600.0));
        let t = 2.0_f64;
        let mesh = picture(Scene::Aurora, rect, t, bg());
        // The third star.
        let at = pos2((hash(2, 1, 0) * 1080.0) as f32, (hash(2, 2, 0) * 600.0 * 0.7) as f32);
        let alpha = 0.55 * (0.35 + 0.65 * (0.5 + 0.5 * (t * (0.8 + hash(2, 3, 0) * 2.0) + 2.0).sin()));
        let star = mesh.vertices.iter().find(|v| v.pos.distance(at) < 0.01).expect("the star is there");
        assert_eq!(star.color, STAR_COLOR.gamma_multiply(alpha as f32));
        // The second curtain at x = 540 (strips of 3 points), u = 0.5.
        let (share, speed, phase) = (0.36, 0.08, 2.1);
        let wave = (0.5 * 5.0 + t * speed * 6.0 + phase).sin() * 0.5 + (0.5 * 9.0 - t * speed * 4.0 + phase * 2.0).sin() * 0.2;
        let top = 600.0 * (0.08 + 0.1 + 0.08 * wave);
        let len = 600.0 * share * (0.75 + 0.25 * (0.5 * 3.0 + t * 0.3 + phase).sin());
        let bright = 0.5 + 0.5 * (0.5 * 3.5 + t * speed * 7.0 + phase).sin();
        let a = 0.1 + 0.14 * bright;
        let body = CURTAIN_COLORS[1].gamma_multiply((1.0 - (1.0 - a) * (1.0 - a)) as f32);
        for (y, colour) in [(top - len * 0.18, Color32::TRANSPARENT), (top, body), (top + len, Color32::TRANSPARENT)] {
            let p = pos2(540.0, y as f32);
            assert!(mesh.vertices.iter().any(|v| v.pos.distance(p) < 0.01 && v.color == colour), "the curtain at {p:?}");
        }
        // The glow sits on the horizon, drifting.
        let centre = pos2((1080.0 * (0.5 + 0.4 * (t * 0.05).sin())) as f32, 600.0 * 0.95);
        assert!(mesh.vertices.iter().any(|v| v.pos.distance(centre) < 0.01 && v.color == GLOW_COLOR.gamma_multiply(GLOW_ALPHA)));
    }

    #[test]
    fn a_tick_draws_the_scene_once() {
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0));
        let mut backdrop = Backdrop::default();
        backdrop.advance(10.0, FPS);
        let first = backdrop.mesh(Scene::Aurora, rect, bg(), Some(FPS));
        backdrop.advance(10.0 + 0.5 / FPS, FPS);
        assert!(Arc::ptr_eq(&first, &backdrop.mesh(Scene::Aurora, rect, bg(), Some(FPS))), "the same tick: the same mesh");
        backdrop.advance(10.0 + 1.5 / FPS, FPS);
        let next = backdrop.mesh(Scene::Aurora, rect, bg(), Some(FPS));
        assert!(!Arc::ptr_eq(&first, &next) && *first != *next, "a new tick moves it");
        let smaller = backdrop.mesh(Scene::Aurora, rect.shrink(10.0), bg(), Some(FPS));
        assert!(!Arc::ptr_eq(&next, &smaller), "a new size builds it again");
        assert!(!Arc::ptr_eq(&smaller, &backdrop.mesh(Scene::Aurora, rect.shrink(10.0), Color32::RED, Some(FPS))), "and a new colour");
    }

    #[test]
    fn the_clock_runs_only_between_running_passes_and_never_jumps() {
        let mut backdrop = Backdrop::default();
        let tick = 1.0 / FPS;
        let wait = backdrop.advance(100.0, FPS);
        assert_eq!(backdrop.clock, 0.0, "the first pass starts where it was");
        assert!((wait.as_secs_f64() - tick).abs() < 1e-6, "{wait:?}");
        let wait = backdrop.advance(100.0 + tick / 4.0, FPS);
        assert!((backdrop.clock - tick / 4.0).abs() < 1e-9);
        assert!((wait.as_secs_f64() - tick * 0.75).abs() < 1e-6, "what is left of the tick: {wait:?}");
        backdrop.pause();
        backdrop.advance(100.0 + 0.2, FPS);
        assert!((backdrop.clock - tick / 4.0).abs() < 1e-9, "no time passed while paused");
        backdrop.advance(500.0, FPS);
        assert!((backdrop.clock - tick / 4.0 - 0.25).abs() < 1e-9, "a long gap counts as a quarter second");
    }

    #[test]
    fn it_runs_only_in_a_focused_shown_window_with_animations_on() {
        let asked = |focused: bool, minimized: bool, occluded: bool, animations: bool| {
            let ctx = egui::Context::default();
            let mut input = egui::RawInput { focused, ..Default::default() };
            let info = input.viewports.entry(egui::ViewportId::ROOT).or_default();
            (info.minimized, info.occluded) = (Some(minimized), Some(occluded));
            let mut out = false;
            ctx.run_ui(input, |ui| out = running(ui.ctx(), animations)).drop_without_applying_deltas();
            out
        };
        assert!(asked(true, false, false, true));
        assert!(!asked(false, false, false, true), "unfocused");
        assert!(!asked(true, true, false, true), "minimized");
        assert!(!asked(true, false, true, true), "hidden");
        assert!(!asked(true, false, false, false), "Animations off");
    }

    /// The delay a focused window's pass at `time` with `events` asks for.
    fn pass(ctx: &egui::Context, backdrop: &mut Backdrop, motion: BackdropMotion, time: f64, events: Vec<egui::Event>) -> Duration {
        let input = egui::RawInput { time: Some(time), focused: true, events, ..Default::default() };
        let mut output = ctx.run_ui(input, |ui| backdrop.show(ui, Some((Scene::Aurora, motion)), true));
        output.textures_delta.clear();
        output.viewport_output[&egui::ViewportId::ROOT].repaint_delay
    }

    #[test]
    fn each_motion_draws_at_its_rate_and_still_never_asks_for_a_frame() {
        assert_eq!(BackdropMotion::ALL.map(BackdropMotion::fps), [Some(60.0), Some(20.0), Some(12.0), None]);
        for motion in BackdropMotion::ALL {
            let (ctx, mut backdrop) = (egui::Context::default(), Backdrop::default());
            for n in 0..5 {
                pass(&ctx, &mut backdrop, motion, 1.0 + f64::from(n) * 0.001, vec![]);
            }
            let clock = backdrop.clock;
            let delay = pass(&ctx, &mut backdrop, motion, 1.005, vec![]);
            match motion.fps() {
                Some(fps) => {
                    assert!(backdrop.clock > clock, "{motion:?} moves");
                    let left = 1.0 / fps - backdrop.clock;
                    assert!((delay.as_secs_f64() - left - 0.001).abs() < 0.002, "{motion:?}: {delay:?}, {left} left of its tick");
                }
                None => assert!(backdrop.clock == 0.0 && delay > Duration::from_secs(3600), "{motion:?}: {delay:?}"),
            }
        }
    }

    #[test]
    fn it_rests_after_two_minutes_without_input_and_moves_again_at_the_next() {
        let (ctx, mut backdrop) = (egui::Context::default(), Backdrop::default());
        let touch = || vec![egui::Event::PointerMoved(pos2(5.0, 5.0))];
        pass(&ctx, &mut backdrop, BackdropMotion::Smooth, 10.0, touch());
        pass(&ctx, &mut backdrop, BackdropMotion::Smooth, 129.8, vec![]);
        pass(&ctx, &mut backdrop, BackdropMotion::Smooth, 129.9, vec![]);
        let clock = backdrop.clock;
        assert!(clock > 0.0);
        for n in 0..5 {
            pass(&ctx, &mut backdrop, BackdropMotion::Smooth, 130.0 + f64::from(n) * 0.1, vec![]);
        }
        assert_eq!(backdrop.clock, clock, "resting");
        assert!(pass(&ctx, &mut backdrop, BackdropMotion::Smooth, 131.0, vec![]) > Duration::from_secs(3600), "and no frame asked for");
        pass(&ctx, &mut backdrop, BackdropMotion::Smooth, 140.0, touch());
        pass(&ctx, &mut backdrop, BackdropMotion::Smooth, 140.1, vec![]);
        assert!(backdrop.clock > clock, "touched: it moves");
    }

    #[test]
    fn a_battery_slows_it_to_calm_and_saving_power_holds_it_still() {
        use BackdropMotion::{Calm, Fluid, Smooth, Still};
        let all = BackdropMotion::ALL;
        assert_eq!(all.map(|m| eased(m, Power::Plugged)), all);
        assert_eq!([Fluid, Smooth, Calm, Still].map(|m| eased(m, Power::Battery)), [Calm, Calm, Calm, Still]);
        assert_eq!(all.map(|m| eased(m, Power::Saving)), [Still; 4]);
        let (ctx, mut backdrop) = (egui::Context::default(), Backdrop::default());
        backdrop.power.set(Power::Saving);
        for n in 0..5 {
            pass(&ctx, &mut backdrop, Fluid, 1.0 + f64::from(n) * 0.1, vec![]);
        }
        let delay = pass(&ctx, &mut backdrop, Fluid, 1.6, vec![]);
        assert!(backdrop.clock == 0.0 && delay > power::POLL && delay < power::POLL + Duration::from_secs(1), "looked at again once the reading is old: {delay:?}");
    }

    #[test]
    fn stopping_keeps_the_picture_on_view() {
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0));
        let mut backdrop = Backdrop { clock: 1.234, ..Default::default() };
        let moving = backdrop.mesh(Scene::Aurora, rect, bg(), Some(FPS));
        assert!(Arc::ptr_eq(&moving, &backdrop.mesh(Scene::Aurora, rect, bg(), None)));
    }

    /// The colour `mesh` shows at `p`: its triangles laid one over another.
    fn shown_at(mesh: &Mesh, p: Pos2) -> Color32 {
        let mut shown = [0.0_f32; 4];
        for corners in mesh.indices.as_chunks::<3>().0 {
            let [a, b, c] = [0, 1, 2].map(|n| mesh.vertices[corners[n] as usize]);
            let cross = |o: Pos2, u: Pos2, v: Pos2| (u.x - o.x) * (v.y - o.y) - (u.y - o.y) * (v.x - o.x);
            let area = cross(a.pos, b.pos, c.pos);
            let shares = [cross(p, b.pos, c.pos), cross(p, c.pos, a.pos), cross(p, a.pos, b.pos)].map(|s| s / area);
            if area == 0.0 || shares.iter().any(|&s| s < 0.0) {
                continue;
            }
            let colour: [f32; 4] = std::array::from_fn(|n| a.color[n] as f32 * shares[0] + b.color[n] as f32 * shares[1] + c.color[n] as f32 * shares[2]);
            shown = std::array::from_fn(|n| colour[n] + shown[n] * (1.0 - colour[3] / 255.0));
        }
        let [r, g, b, a] = shown.map(|v| v.round() as u8);
        Color32::from_rgba_premultiplied(r, g, b, a)
    }

    /// Every scheme with a scene, present and future: the picture covers the
    /// window whatever its size, stays cheap, moves, and leaves the scheme's
    /// text readable over it.
    #[test]
    fn every_schemes_scene_covers_the_window_moves_and_leaves_text_readable() {
        for scheme in Scheme::ALL {
            // Each its own, of its name; Lumen follows the system and has none.
            let own = scheme.scene().map(|scene| format!("{scene:?}"));
            assert_eq!(own.as_deref(), (scheme != Scheme::Lumen).then_some(scheme.name()));
        }
        for (scheme, scene) in Scheme::ALL.into_iter().filter_map(|s| Some((s, s.scene()?))) {
            let v = scheme.visuals(egui::Theme::Dark);
            for (w, h) in [(3840.0, 2160.0), (1920.0, 1080.0), (90.0, 700.0), (2.0, 2.0), (0.01, 0.01)] {
                let rect = Rect::from_min_size(pos2(10.0, 20.0), vec2(w, h));
                let mesh = picture(scene, rect, 1.5, v.panel_fill);
                assert!(mesh.is_valid() && mesh.vertices.iter().all(|v| v.pos.x.is_finite() && v.pos.y.is_finite()), "{scheme:?} {w}x{h}");
                assert!(mesh.vertices.len() <= 10_000, "{scheme:?} {w}x{h}: {} vertices", mesh.vertices.len());
            }
            let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(1280.0, 800.0));
            assert_ne!(picture(scene, rect, 1.0, v.panel_fill), picture(scene, rect, 1.5, v.panel_fill), "{scheme:?}: it moves");
            // What comes round again does it out of sight: nothing on view
            // jumps. Five minutes without a gap, a tenth of a second at a time,
            // and each tenth where something went far frame by frame.
            let at = |frame: u32| picture(scene, rect, f64::from(frame) / 60.0, v.panel_fill);
            let jump = |before: &Mesh, after: &Mesh, far: f32| {
                assert_eq!(before.vertices.len(), after.vertices.len(), "{scheme:?}");
                let seen = |v: &egui::epaint::Vertex| rect.contains(v.pos) && v.color.a() > 12;
                before.vertices.iter().zip(&after.vertices).find(|(a, b)| a.pos.distance(b.pos) >= far && (seen(a) || seen(b))).map(|(a, b)| (a.pos, b.pos))
            };
            let mut after = at(0);
            for tenth in 0..3000 {
                let before = std::mem::replace(&mut after, at(tenth * 6 + 6));
                if jump(&before, &after, 72.0).is_some() {
                    for frame in tenth * 6..tenth * 6 + 6 {
                        assert_eq!(jump(&at(frame), &at(frame + 1), 12.0), None, "{scheme:?}, frame {frame}");
                    }
                }
            }
            for t in [0.0, 7.0, 19.0, 45.0, 90.0, 200.0] {
                let mesh = picture(scene, rect, t, v.panel_fill);
                for (x, y) in (0..20).flat_map(|x| (0..14).map(move |y| (x, y))) {
                    let p = pos2(3.0 + x as f32 * 67.0, 3.0 + y as f32 * 61.0);
                    let behind = shown_at(&mesh, p);
                    assert!(behind.a() >= 254, "{scheme:?} at {p:?}, second {t}: a hole in the picture, {behind:?}");
                    let read = contrast(v.text_color(), behind);
                    assert!(read >= 4.5, "{scheme:?} at {p:?}, second {t}: text on {behind:?} {read:.2}");
                }
            }
        }
    }

    #[test]
    fn highlights_over_every_scene_are_solid_in_the_plain_panels_colour() {
        for scheme in Scheme::ALL.into_iter().filter(|s| s.scene().is_some()) {
            let v = scheme.visuals(egui::Theme::Dark);
            let over_scene = egui::Visuals { faint_bg_color: scene_stripe(v.dark_mode), ..v.clone() };
            for highlight in [row_picked, row_hover, lit_fill] {
                assert_eq!(highlight(&over_scene), over(highlight(&v), v.panel_fill), "{scheme:?}");
            }
            assert!(row_picked(&v).a() < 255, "{scheme:?}: see-through on a plain panel");
        }
    }

    /// The scene's brightest points: any of its layers over the top of the sky,
    /// under the panel's tint where no veil darkens it (the window's sides).
    #[test]
    fn text_reads_over_the_brightest_the_scene_can_be() {
        let v = Scheme::Aurora.visuals(egui::Theme::Dark);
        let peak = CURTAIN_BASE + CURTAIN_RANGE;
        let curtain = 1.0 - (1.0 - peak) * (1.0 - peak);
        let layers = [(STAR_COLOR, STAR_ALPHA), (CURTAIN_COLORS[0], curtain), (CURTAIN_COLORS[1], curtain), (CURTAIN_COLORS[2], curtain), (GLOW_COLOR, GLOW_ALPHA)];
        assert!((peak - 0.24).abs() < 1e-6 && STAR_ALPHA == 0.55 && GLOW_ALPHA == 0.25);
        let mut body = f32::MAX;
        for mask in 0..1 << layers.len() {
            let scene = layers.iter().enumerate().filter(|(i, _)| mask >> i & 1 == 1).fold(SKY[0], |under, (_, &(colour, alpha))| over(colour.gamma_multiply(alpha), under));
            let behind = over(v.panel_fill.gamma_multiply(PANEL_OPACITY), scene);
            body = body.min(contrast(v.text_color(), behind));
        }
        assert!(body >= 4.5, "body text {body:.2}");
        const { assert!(PANEL_OPACITY < 0.9, "still see-through") };
    }
}
