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

/// Pollux: embers rising from a glowing amber horizon, swaying as they cool.
pub(super) fn pollux(mesh: &mut Mesh, rect: Rect, t: f64) {
    let size = rect.size();
    sky(mesh, rect, [0x120D0A, 0x1E1510, 0x4A2810]);
    // The fire below, breathing.
    for (i, (x, radius, colour, strength)) in [(0.12, 0.42, 0xE0852E, 0.5), (0.55, 0.5, 0xB8541A, 0.42), (0.94, 0.44, 0xF0A040, 0.5)].into_iter().enumerate() {
        let breath = (t * (0.35 + 0.1 * i as f64) + i as f64 * 2.0).sin() as f32;
        haze(mesh, at(rect, x, 1.04), vec2(radius, radius * 0.62 * (1.0 + 0.1 * breath)) * size.max_elem(), rgb(colour).gamma_multiply(strength * (1.0 + 0.12 * breath)));
    }
    for i in 0..110 {
        let near = hash(i, 41, 0) as f32;
        let life = (hash(i, 42, 0) + t * f64::from(0.03 + 0.045 * near)).fract() as f32;
        let sway = (t * (0.5 + 0.6 * hash(i, 43, 0)) + f64::from(i)).sin() as f32;
        let place = at(rect, hash(i, 44, 0) as f32 + 0.025 * sway * (0.3 + life), 1.05 - 1.05 * life);
        let flicker = 0.75 + 0.25 * (t * (3.0 + 3.0 * hash(i, 45, 0)) + f64::from(i)).sin() as f32;
        // Bright from the fire, gone before the top.
        let heat = (1.0 - life).powf(0.8) * flicker;
        let radius = size.y.max(1.0) * (0.0022 + 0.0035 * near);
        fan(mesh, place, radius * 4.0, 10, rgb(0xE0702A).gamma_multiply(0.35 * heat));
        fan(mesh, place, radius * 1.5, 8, rgb(0xFFC878).gamma_multiply(0.9 * heat));
    }
}

/// Eridanus: a river of turquoise light winding across a navy night, with
/// glints carried by its current.
pub(super) fn eridanus(mesh: &mut Mesh, rect: Rect, t: f64) {
    let size = rect.size();
    sky(mesh, rect, [0x080D17, 0x0D1A2B, 0x0A1522]);
    stars(mesh, rect, t, 60, 0.5, rgb(0xCFE6F5));
    // The river's middle at `u` of the width, and how wide it is there.
    let middle = |u: f64| (0.68 - 0.1 * u + 0.075 * (u * 5.2 + t * 0.09).sin() + 0.03 * (u * 11.0 - t * 0.13).sin()) as f32;
    let half = |u: f64| (0.13 + 0.035 * (u * 4.0 + t * 0.11).sin()) as f32;
    haze(mesh, at(rect, 0.08, middle(0.08)), vec2(0.36, 0.3) * size.max_elem(), rgb(0x1FA7A0).gamma_multiply(0.35));
    haze(mesh, at(rect, 0.93, middle(0.93)), vec2(0.36, 0.3) * size.max_elem(), rgb(0x2A7FC0).gamma_multiply(0.35));
    // Strands side by side, each with its own ripple.
    const COLUMNS: u32 = 96;
    for k in 0..9 {
        let lane = (k as f32 - 4.0) / 4.0;
        let colour = rgb([0x1FA7A0, 0x3BD0C4, 0x2F8FD0][k % 3]);
        let base = mesh.vertices.len() as u32;
        for i in 0..=COLUMNS {
            let u = f64::from(i) / f64::from(COLUMNS);
            let ripple = (u * (14.0 + 2.0 * k as f64) - t * (0.7 + 0.08 * k as f64) + k as f64 * 1.3).sin() as f32;
            let y = middle(u) + half(u) * (lane + 0.13 * ripple);
            let thick = half(u) * (0.2 + 0.07 * ripple);
            let light = 0.3 * (1.0 - 0.45 * lane.abs()) * (0.75 + 0.25 * (u * 6.0 - t * 0.5 + k as f64).sin() as f32);
            mesh.colored_vertex(at(rect, u as f32, y - thick), Color32::TRANSPARENT);
            mesh.colored_vertex(at(rect, u as f32, y), colour.gamma_multiply(light));
            mesh.colored_vertex(at(rect, u as f32, y + thick), Color32::TRANSPARENT);
        }
        join(mesh, base, COLUMNS + 1, 3);
    }
    for i in 0..60 {
        let along = (hash(i, 51, 0) + t * (0.02 + 0.03 * hash(i, 52, 0))).fract() * 1.1 - 0.05;
        let lane = hash(i, 53, 0) as f32 * 1.8 - 0.9;
        let glint = 0.55 + 0.45 * (t * (1.0 + hash(i, 54, 0)) + f64::from(i)).sin() as f32;
        let place = at(rect, along as f32, middle(along) + half(along) * lane);
        fan(mesh, place, size.y.max(1.0) * (0.003 + 0.004 * hash(i, 55, 0) as f32), 8, rgb(0xC8FFF6).gamma_multiply(0.75 * glint));
    }
}

/// Regulus: a blue-violet sky full of stars, a pale band across it and now and
/// then a shooting star.
pub(super) fn regulus(mesh: &mut Mesh, rect: Rect, t: f64) {
    let size = rect.size();
    sky(mesh, rect, [0x0B0C18, 0x15162A, 0x2A2C58]);
    // The band, a chain of clouds from the lower left to the upper right.
    for i in 0..7 {
        let u = i as f32 / 6.0;
        let drift = (t * 0.05 + f64::from(i)).sin() as f32;
        let place = at(rect, u, 0.88 - 0.62 * u + 0.02 * drift);
        let colour = rgb([0x5563DE, 0x7A5FD8, 0x4A7BE0][i as usize % 3]);
        haze(mesh, place, vec2(0.22, 0.17 + 0.015 * drift) * size.max_elem(), colour.gamma_multiply(0.36));
    }
    stars(mesh, rect, t, 190, 1.0, rgb(0xE6E9FF));
    // Each lane has its own beat; every round it starts from another place.
    for lane in 0..4 {
        const VISIBLE: f64 = 0.16;
        let beat = t / (8.0 + 2.5 * f64::from(lane)) + hash(lane, 61, 0);
        let (round, part) = (beat.floor() as i32, beat.fract());
        let gone = (part / VISIBLE).min(1.0) as f32;
        let start = vec2(0.25 + 0.8 * hash(lane, 62, round) as f32, 0.26 + 0.36 * hash(lane, 63, round) as f32);
        let path = vec2(-0.3, 0.24);
        let light = (gone * TAU / 2.0).sin().max(0.0);
        let head = at(rect, start.x + path.x * gone, start.y + path.y * gone);
        let tail = head - path * size * 0.55 * light;
        let across = (head - tail).rot90().normalized() * (1.5 + size.y * 0.0026);
        let base = mesh.vertices.len() as u32;
        mesh.colored_vertex(tail, Color32::TRANSPARENT);
        mesh.colored_vertex(head + across, Color32::TRANSPARENT);
        mesh.colored_vertex(head, rgb(0xDDE2FF).gamma_multiply(0.9 * light));
        mesh.colored_vertex(head - across, Color32::TRANSPARENT);
        mesh.add_triangle(base, base + 1, base + 2);
        mesh.add_triangle(base, base + 2, base + 3);
        fan(mesh, head, 3.0 + size.y * 0.006, 10, rgb(0xFFFFFF).gamma_multiply(0.9 * light));
    }
}

/// Sirius: a bright blue-white star low on the right of a pale morning, its
/// rays turning slowly, and sparkles around it.
pub(super) fn sirius(mesh: &mut Mesh, rect: Rect, t: f64) {
    let size = rect.size();
    sky(mesh, rect, [0xD3E3FA, 0xE9F1FC, 0xC9DCF8]);
    let star = at(rect, 0.88, 0.55);
    let reach = size.max_elem();
    haze(mesh, at(rect, 0.05, 0.95), vec2(0.42, 0.36) * reach, rgb(0x8FB6F5).gamma_multiply(0.5));
    haze(mesh, star, Vec2::splat(0.4 * reach), rgb(0x7FA9F4).gamma_multiply(0.6));
    for ray in 0..12 {
        let long = ray % 3 == 0;
        let pulse = 1.0 + 0.12 * (t * 0.5 + f64::from(ray) * 1.7).sin() as f32;
        let length = reach * if long { 0.42 } else { 0.24 } * pulse;
        let out = Vec2::angled(TAU * ray as f32 / 12.0 + (t * 0.025) as f32);
        let across = out.rot90() * reach * if long { 0.012 } else { 0.007 };
        let base = mesh.vertices.len() as u32;
        let colour = Color32::WHITE.gamma_multiply(0.75);
        mesh.colored_vertex(star, colour);
        mesh.colored_vertex(star + across + out * length * 0.1, colour.gamma_multiply(0.5));
        mesh.colored_vertex(star + out * length, Color32::TRANSPARENT);
        mesh.colored_vertex(star - across + out * length * 0.1, colour.gamma_multiply(0.5));
        mesh.add_triangle(base, base + 1, base + 2);
        mesh.add_triangle(base, base + 2, base + 3);
    }
    haze(mesh, star, Vec2::splat(0.075 * reach), Color32::WHITE);
    for i in 0..54 {
        let rise = (hash(i, 71, 0) + t * (0.006 + 0.01 * hash(i, 72, 0))).fract() as f32;
        let sway = (t * 0.3 + f64::from(i)).sin() as f32;
        let place = at(rect, hash(i, 73, 0) as f32 + 0.01 * sway, 1.06 - 1.12 * rise);
        let twinkle = (t * (0.7 + 0.9 * hash(i, 74, 0)) + f64::from(i) * 2.4).sin().max(0.0) as f32;
        let colour = rgb(if i % 3 == 0 { 0xFFFFFF } else { 0x2F6FEB }).gamma_multiply(0.75 * twinkle);
        sparkle(mesh, place, size.y.max(1.0) * (0.009 + 0.014 * hash(i, 75, 0) as f32) * (0.6 + 0.4 * twinkle), colour);
    }
}

/// A four-pointed sparkle reaching `radius` up, down and to the sides.
fn sparkle(mesh: &mut Mesh, centre: Pos2, radius: f32, colour: Color32) {
    let base = mesh.vertices.len() as u32;
    mesh.colored_vertex(centre, colour);
    for n in 0..8 {
        let out = Vec2::angled(TAU * n as f32 / 8.0) * radius;
        mesh.colored_vertex(centre + if n % 2 == 0 { out } else { out * 0.2 }, colour.gamma_multiply(if n % 2 == 0 { 0.1 } else { 0.8 }));
    }
    for n in 0..8 {
        mesh.add_triangle(base, base + 1 + n, base + 1 + (n + 1) % 8);
    }
}

/// Altair: a summer afternoon, its low sun behind drifting leaves of burnt
/// orange and cream carried by the wind.
pub(super) fn altair(mesh: &mut Mesh, rect: Rect, t: f64) {
    let size = rect.size();
    sky(mesh, rect, [0xFBEFD9, 0xFAEBD3, 0xF3CFA0]);
    let sun = at(rect, 0.9, 0.7);
    let breath = 1.0 + 0.04 * (t * 0.3).sin() as f32;
    haze(mesh, at(rect, 0.04, 1.0), vec2(0.4, 0.34) * size.max_elem(), rgb(0xEFA765).gamma_multiply(0.45));
    haze(mesh, sun, Vec2::splat(0.4 * size.max_elem() * breath), rgb(0xF2A050).gamma_multiply(0.55));
    disc(mesh, sun, size.y * 0.075, size.y * 0.02 + 1.0, rgb(0xFFE3B0));
    for i in 0..44 {
        let near = hash(i, 81, 0) as f32;
        let along = (hash(i, 82, 0) + t * f64::from(0.014 + 0.026 * near)).fract() as f32;
        let lift = (f64::from(along) * 7.0 + t * 0.25 + f64::from(i)).sin() as f32;
        let place = at(rect, along * 1.14 - 0.07, 0.05 + 0.9 * hash(i, 83, 0) as f32 + 0.045 * lift + 0.08 * along);
        let turn = (hash(i, 84, 0) * 6.3 + t * (0.2 + 0.4 * hash(i, 85, 0))) as f32 + 0.6 * lift;
        let width = 0.22 + 0.35 * (t * (0.5 + 0.4 * hash(i, 86, 0)) + f64::from(i) * 1.3).cos().abs() as f32;
        let colour = rgb([0xC8622A, 0xE39A4A, 0xB84A1C, 0xD9B36A][i as usize % 4]).gamma_multiply(0.4 + 0.35 * near);
        petal(mesh, place, size.y.max(1.0) * (0.01 + 0.015 * near), width, turn, colour);
    }
}
