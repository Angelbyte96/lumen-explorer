//! The scenes of the schemes other than Aurora (see [`super::backdrop::Scene`]):
//! Lumen's own drawings, each from simple shapes placed by the second and the
//! window's size alone.
//!
//! What crosses the window starts and ends out of sight, so nothing jumps when
//! it comes round again.

use std::f32::consts::TAU;

use eframe::egui::{Color32, Mesh, Pos2, Rect, Vec2, pos2, vec2};

use super::backdrop::{fan, hash, join};

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

/// A place in `rect`, as shares of its width and height.
fn at(rect: Rect, x: f32, y: f32) -> Pos2 {
    pos2(rect.left() + x * rect.width(), rect.top() + y * rect.height())
}

/// The opaque ground every scene starts with: `colours` from top to bottom.
fn sky(mesh: &mut Mesh, rect: Rect, colours: [u32; 3]) {
    let base = mesh.vertices.len() as u32;
    for x in [0.0, 1.0] {
        for (row, colour) in colours.into_iter().enumerate() {
            mesh.colored_vertex(at(rect, x, row as f32 / 2.0), rgb(colour));
        }
    }
    join(mesh, base, 2, 3);
}

/// A soft cloud of light, `radii` wide and tall, fading out smoothly.
fn haze(mesh: &mut Mesh, centre: Pos2, radii: Vec2, colour: Color32) {
    const SIDES: u32 = 32;
    /// How strong it is on each ring, a quarter of the radius apart.
    const RINGS: [f32; 4] = [0.84, 0.5, 0.16, 0.0];
    let base = mesh.vertices.len() as u32;
    mesh.colored_vertex(centre, colour);
    for (ring, strength) in RINGS.into_iter().enumerate() {
        for side in 0..SIDES {
            let out = Vec2::angled(TAU * side as f32 / SIDES as f32) * radii * (ring + 1) as f32 / RINGS.len() as f32;
            mesh.colored_vertex(centre + out, colour.gamma_multiply(strength));
        }
    }
    let vertex = |ring: u32, side: u32| base + 1 + ring * SIDES + side % SIDES;
    for side in 0..SIDES {
        mesh.add_triangle(base, vertex(0, side), vertex(0, side + 1));
        for ring in 1..RINGS.len() as u32 {
            mesh.add_triangle(vertex(ring - 1, side), vertex(ring, side), vertex(ring, side + 1));
            mesh.add_triangle(vertex(ring - 1, side), vertex(ring, side + 1), vertex(ring - 1, side + 1));
        }
    }
}

/// A disc with an edge `soft` wide.
fn disc(mesh: &mut Mesh, centre: Pos2, radius: f32, soft: f32, colour: Color32) {
    const SIDES: u32 = 48;
    let base = mesh.vertices.len() as u32;
    mesh.colored_vertex(centre, colour);
    for side in 0..SIDES {
        let out = Vec2::angled(TAU * side as f32 / SIDES as f32);
        mesh.colored_vertex(centre + out * radius, colour);
        mesh.colored_vertex(centre + out * (radius + soft), Color32::TRANSPARENT);
        let (a, b) = (base + 1 + 2 * side, base + 1 + 2 * ((side + 1) % SIDES));
        mesh.add_triangle(base, a, b);
        mesh.add_triangle(a, a + 1, b + 1);
        mesh.add_triangle(a, b + 1, b);
    }
}

/// Stars that twinkle in place over the top `share` of the window.
fn stars(mesh: &mut Mesh, rect: Rect, t: f64, count: i32, share: f32, colour: Color32) {
    for i in 0..count {
        let twinkle = 0.5 + 0.5 * (t * (0.6 + hash(i, 13, 0)) + f64::from(i)).sin() as f32;
        let centre = at(rect, hash(i, 11, 0) as f32, hash(i, 12, 0) as f32 * share);
        fan(mesh, centre, 1.2 + 1.6 * hash(i, 14, 0) as f32, 6, colour.gamma_multiply(0.2 + 0.5 * twinkle));
    }
}

/// Gentleman: petals of its pink falling slowly through a plum evening, the
/// near ones larger and faster.
pub(super) fn gentleman(mesh: &mut Mesh, rect: Rect, t: f64) {
    let size = rect.size();
    sky(mesh, rect, [0x2A1322, 0x221820, 0x3B1529]);
    let sway = (t * 0.06).sin() as f32;
    haze(mesh, at(rect, 0.9 + 0.05 * sway, 0.12), vec2(0.5, 0.62) * size.max_elem(), rgb(0xF43888).gamma_multiply(0.3));
    haze(mesh, at(rect, 0.06 - 0.04 * sway, 0.92), vec2(0.42, 0.45) * size.max_elem(), rgb(0xB0306A).gamma_multiply(0.32));
    for i in 0..46 {
        let near = hash(i, 1, 0) as f32;
        let fall = (hash(i, 2, 0) + t * f64::from(0.018 + 0.03 * near)).fract() as f32;
        let swing = (t * (0.35 + 0.3 * hash(i, 3, 0)) + f64::from(i)).sin() as f32;
        let x = hash(i, 4, 0) as f32 * 1.1 - 0.05 + 0.03 * swing + 0.06 * (fall - 0.5);
        let length = size.y.max(1.0) * (0.011 + 0.017 * near);
        let turn = (hash(i, 5, 0) * 6.3 + t * (0.25 + 0.35 * hash(i, 6, 0))) as f32 + 0.5 * swing;
        // Turning over shows it narrower.
        let width = 0.25 + 0.4 * (t * (0.5 + 0.5 * hash(i, 7, 0)) + f64::from(i) * 1.7).cos().abs() as f32;
        let colour = rgb([0xF43888, 0xFF7DB4, 0xD12C74][i as usize % 3]).gamma_multiply(0.45 + 0.4 * near);
        petal(mesh, at(rect, x, fall * 1.12 - 0.06), length, width, turn, colour);
    }
}

/// A petal `length` long from its centre, `width` of that wide, turned by
/// `turn`: paler toward its notched tip.
fn petal(mesh: &mut Mesh, centre: Pos2, length: f32, width: f32, turn: f32, colour: Color32) {
    /// Half its outline from the base to the notch: along and across.
    const SIDE: [(f32, f32); 5] = [(-0.6, 0.5), (-0.1, 0.95), (0.4, 1.0), (0.8, 0.7), (1.0, 0.3)];
    let (along, across) = (Vec2::angled(turn) * length, Vec2::angled(turn + TAU / 4.0) * length * width);
    let base = mesh.vertices.len() as u32;
    let mut point = |(x, y): (f32, f32), strength: f32| mesh.colored_vertex(centre + along * x + across * y, colour.gamma_multiply(strength));
    point((0.0, 0.0), 1.0);
    point((-1.0, 0.0), 1.0);
    for (x, y) in SIDE {
        point((x, y), 0.75 - 0.25 * x);
    }
    point((0.82, 0.0), 0.6);
    for (x, y) in SIDE.into_iter().rev() {
        point((x, -y), 0.75 - 0.25 * x);
    }
    let around = 2 * SIDE.len() as u32 + 2;
    for n in 0..around {
        mesh.add_triangle(base, base + 1 + n, base + 1 + (n + 1) % around);
    }
}

/// Dracula: a violet night with a hazy moon, fog rolling below and now and
/// then a few bats.
pub(super) fn dracula(mesh: &mut Mesh, rect: Rect, t: f64) {
    let size = rect.size();
    sky(mesh, rect, [0x14141F, 0x252238, 0x3B2E5C]);
    stars(mesh, rect, t, 70, 0.6, rgb(0xF8F8F2));
    // Low on the right, where a list is most often empty.
    let moon = at(rect, 0.87, 0.5);
    let radius = size.y * 0.095;
    let breath = 1.0 + 0.05 * (t * 0.25).sin() as f32;
    haze(mesh, moon, Vec2::splat(radius * 6.5 * breath), rgb(0xBD93F9).gamma_multiply(0.45));
    disc(mesh, moon, radius, radius * 0.05 + 1.0, rgb(0xA297C6));
    for (x, y, r) in [(-0.35, -0.2, 0.24), (0.3, 0.3, 0.3), (0.1, -0.5, 0.13), (-0.3, 0.45, 0.16)] {
        fan(mesh, moon + vec2(x, y) * radius, radius * r * 1.4, 20, rgb(0x6C5C96).gamma_multiply(0.7));
    }
    // Flocks crossing behind the panels, each in its own time.
    for i in 0..9 {
        let flock = i / 3;
        let across = (hash(flock, 21, 0) + t * (0.022 + 0.008 * hash(flock, 22, 0))).fract() as f32;
        let behind = (i % 3) as f32;
        let x = (across * 1.5 - 0.25) - 0.035 * behind;
        let y = 0.4 + 0.24 * hash(flock, 23, 0) as f32 + 0.035 * behind * if i % 2 == 0 { 1.0 } else { -1.0 } + 0.03 * (t * 0.5 + f64::from(i)).sin() as f32;
        let span = size.y * (0.032 + 0.02 * hash(i, 24, 0) as f32);
        let flap = (t * (5.0 + hash(i, 25, 0)) + f64::from(i)).sin() as f32;
        // Leftward on every other flock.
        bat(mesh, at(rect, if flock % 2 == 0 { x } else { 1.0 - x }, y), span, flap);
    }
    // Fog: three banks, the nearest last.
    for (k, (level, strength, speed)) in [(0.7_f32, 0.3, 0.05), (0.8, 0.4, -0.07), (0.9, 0.5, 0.1)].into_iter().enumerate() {
        let base = mesh.vertices.len() as u32;
        let columns = 64;
        for i in 0..=columns {
            let u = i as f32 / columns as f32;
            let wave = |of: f64, pace: f64| (f64::from(u) * of + t * speed * pace + k as f64 * 2.0).sin() as f32;
            let top = level + 0.045 * wave(7.0, 6.0) + 0.02 * wave(17.0, -9.0);
            let colour = rgb([0x6A55A0, 0x7E62B8, 0x9A78D6][k]).gamma_multiply(strength * (0.8 + 0.2 * wave(4.0, 5.0)));
            mesh.colored_vertex(at(rect, u, top - 0.05), Color32::TRANSPARENT);
            mesh.colored_vertex(at(rect, u, top + 0.035), colour);
            mesh.colored_vertex(at(rect, u, 1.0_f32.max(top + 0.07)), colour.gamma_multiply(0.55));
        }
        join(mesh, base, columns + 1, 3);
    }
}

/// A bat of `span` from its body to a wing's tip, its wings raised by `flap`
/// (-1 to 1).
fn bat(mesh: &mut Mesh, body: Pos2, span: f32, flap: f32) {
    let colour = rgb(0x09080F);
    for side in [-1.0, 1.0] {
        let point = |x: f32, y: f32| body + vec2(side * x, y) * span;
        let lift = -0.38 * flap;
        // The wing's front edge, from the shoulder to the tip, and its scalloped back.
        let points = [point(0.0, -0.12), point(0.45, -0.2 + lift * 0.7), point(1.0, lift), point(0.72, 0.1 + lift * 0.6), point(0.5, 0.05 + lift * 0.4), point(0.28, 0.2 + lift * 0.1), point(0.0, 0.26)];
        let base = mesh.vertices.len() as u32;
        for p in points {
            mesh.colored_vertex(p, colour);
        }
        for (a, b, c) in [(1, 2, 3), (1, 3, 4), (1, 4, 5), (0, 1, 5), (0, 5, 6)] {
            mesh.add_triangle(base + a, base + b, base + c);
        }
        // An ear.
        let base = mesh.vertices.len() as u32;
        for p in [point(0.0, -0.1), point(0.09, -0.3), point(0.13, -0.08)] {
            mesh.colored_vertex(p, colour);
        }
        mesh.add_triangle(base, base + 1, base + 2);
    }
}

/// Space: a lavender nebula turning slowly, and stars coming closer from deep
/// inside it.
pub(super) fn space(mesh: &mut Mesh, rect: Rect, t: f64) {
    let size = rect.size();
    sky(mesh, rect, [0x07050C, 0x0E0914, 0x08060F]);
    let widest = size.max_elem();
    // Clouds: where, how large, how strong, and how they drift.
    let clouds = [
        (0.12, 0.25, 0.42, 0x9A4FE0, 0.62),
        (0.92, 0.3, 0.46, 0x4A62E8, 0.6),
        (0.8, 0.85, 0.44, 0xD048B4, 0.55),
        (0.1, 0.95, 0.36, 0x5A48D8, 0.55),
        (0.5, 0.5, 0.5, 0xC79AF0, 0.3),
    ];
    for (i, (x, y, radius, colour, strength)) in clouds.into_iter().enumerate() {
        let turn = t * 0.04 + i as f64 * 1.9;
        let centre = at(rect, x + 0.06 * turn.cos() as f32, y + 0.08 * turn.sin() as f32);
        let swell = 1.0 + 0.12 * (t * 0.07 + i as f64).sin() as f32;
        haze(mesh, centre, vec2(radius * swell, radius * 0.62 / swell) * widest, rgb(colour).gamma_multiply(strength));
    }
    for i in 0..220 {
        // From far (1) to past the window (0).
        let depth = 1.0 - (hash(i, 31, 0) + t * 0.012).fract() as f32;
        let away = vec2(hash(i, 32, 0) as f32 - 0.5, hash(i, 33, 0) as f32 - 0.5) * 0.5;
        // Straight ahead a star would grow over the middle and vanish there.
        let away = if away.length() < 0.06 { away + vec2(0.06, 0.06) } else { away };
        let place = away / depth.max(0.02);
        let bright = ((1.0 - depth) * 2.5).min(1.0);
        let colour = rgb([0xF3ECF9, 0xC9B3DD, 0xB8C4FF][i as usize % 3]).gamma_multiply(0.95 * bright);
        fan(mesh, at(rect, 0.5 + place.x, 0.5 + place.y), 1.5 + 3.5 * (1.0 - depth).powi(2), 8, colour);
    }
}
