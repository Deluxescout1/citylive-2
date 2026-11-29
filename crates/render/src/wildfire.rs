//! B251/D207 stage 3: a wildfire, drawn.
//!
//! The sim decides what burns and who answers ([`Fx`] is its plain picture);
//! this layer draws it over the world every frame while a fire is on:
//!
//! * **Flames** on every burning tile: low licking tongues along the ground
//!   in grass, a thicker bank in scrub, and in a crown fire tall flames over
//!   the tree tops. Each tongue re-rolls about nine times a second (the B161
//!   flame), leans with the wind, and stands in the world's depth: a tree or
//!   a house nearer the viewer hides the flames behind it.
//! * **Glow**: a warm wash on the ground round the flames, strongest at night.
//! * **Smoke**: one column per patch of fire, rising and leaning downwind,
//!   thick and brown-grey over a big front, lit orange from below after dark.
//! * **Responders**: the water bombers (high-wing twin turboprops in the fire
//!   service's yellow and red, at the true scale, with their shadow on the
//!   ground and a falling white curtain on each drop), the engines (the civic
//!   layer's engine) and the crews in yellow with hoses, or volunteers with
//!   beaters in a village.
//!
//! Everything that moves is damage-limited: [`damage_rects`] gives the boxes
//! this frame can touch, and the scene repaints the union of last frame's and
//! this frame's.

use crate::civic::Pen;
use crate::framebuffer::{Framebuffer, Rect, Sprite};
use crate::iso::Camera;
use crate::palette::{self, rgb, Color};
use map::TileMap;

/// Fuel classes (the sim's `wildfire::F_*`).
pub const F_GRASS: u8 = 1;
pub const F_SCRUB: u8 = 2;
pub const F_BROADLEAF: u8 = 3;
pub const F_CONIFER: u8 = 4;
pub const F_DEAD: u8 = 5;

/// Responder kinds (the sim's `wildfire::U_*`).
pub const U_CREW: u8 = 0;
pub const U_ENGINE: u8 = 1;
pub const U_BOMBER: u8 = 2;
pub const U_VOLUNTEER: u8 = 3;

#[derive(Clone, Copy, Debug, Default)]
pub struct Tile {
    pub x: i32,
    pub y: i32,
    pub heat: f32,
    pub crown: bool,
    pub fuel: u8,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Unit {
    pub kind: u8,
    pub x: f32,
    pub y: f32,
    pub dir: (f32, f32),
    /// Metres over the ground.
    pub alt: f32,
    pub working: bool,
    pub target: (i32, i32),
    pub idx: u8,
}

/// What the sim says is burning this frame.
#[derive(Clone, Debug, Default)]
pub struct Fx {
    pub tiles: Vec<Tile>,
    pub units: Vec<Unit>,
    /// Houses alight: `(x, y, w, h, progress 0..1, storeys)`.
    pub lots: Vec<(i32, i32, i32, i32, f32, u8)>,
    /// Drops: from, to (map), seconds since.
    pub drops: Vec<((f32, f32), (f32, f32), f32)>,
    /// Wind blowing to, km/h, map space.
    pub wind: (f32, f32),
    pub seed: u64,
}

pub struct Ctx<'a> {
    pub fx: &'a Fx,
    pub cam: &'a Camera,
    pub map: &'a TileMap,
    pub depth: &'a [u16],
    pub tint: [f32; 3],
    /// 0 noon .. 1 night.
    pub glow: f32,
    /// Seconds, for the flicker.
    pub t: f32,
    pub w: i32,
    pub h: i32,
    /// The static layer's pixels (their alpha byte is the tag: a prop, a
    /// wall, or ground), for the fire's light (D211). Empty: no light.
    pub stat: &'a [Color],
    /// The sky's colour low in the band, where the smoke thins into it.
    pub sky: Color,
    /// Wet ground 0..1 (rain): the light glints on it.
    pub wet: f32,
    /// D211: the fire lights the world (off only for a before/after frame).
    pub light: bool,
}

#[inline]
fn h01(a: i32, b: i32, salt: u32) -> f32 {
    let mut h = (a as u32).wrapping_mul(0x9E37_79B9) ^ (b as u32).wrapping_mul(0x85EB_CA6B) ^ salt.wrapping_mul(0xC2B2_AE35);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    (h & 0xFFFF) as f32 / 65535.0
}

fn unpack(c: Color) -> (u8, u8, u8) {
    (palette::r(c), palette::g(c), palette::b(c))
}

fn tinted(c: Color, t: [f32; 3]) -> Color {
    let (r, g, b) = unpack(c);
    rgb(
        (r as f32 * t[0]).clamp(0.0, 255.0) as u8,
        (g as f32 * t[1]).clamp(0.0, 255.0) as u8,
        (b as f32 * t[2]).clamp(0.0, 255.0) as u8,
    )
}

/// A tile's ground centre on screen.
fn ground(c: &Ctx, x: f32, y: f32) -> (f32, f32) {
    let lvl = c.map.surface_level_at(x.clamp(0.0, c.map.w as f32 - 0.01), y.clamp(0.0, c.map.h as f32 - 0.01));
    c.cam.project(x, y, crate::iso::level_px(lvl))
}

/// The wind on screen: the lean of a flame and the drift of the smoke, px per
/// unit of rise, and the strength 0..1.
fn screen_wind(c: &Ctx) -> ((f32, f32), f32) {
    let (wx, wy) = c.fx.wind;
    let kmh = (wx * wx + wy * wy).sqrt();
    if kmh < 0.5 {
        return ((0.0, 0.0), 0.0);
    }
    let hw = map::iso_consts::half_w() as f32;
    let hh = map::iso_consts::half_h() as f32;
    let (ux, uy) = (wx / kmh, wy / kmh);
    let sx = (ux - uy) * hw;
    let sy = (ux + uy) * hh;
    let l = (sx * sx + sy * sy).sqrt().max(1e-3);
    ((sx / l, sy / l), (kmh / 30.0).clamp(0.0, 1.0))
}

/// The painter key a flame on tile `(x, y)` stands at: after the ground and
/// the props of its own diagonal, before anything on a nearer one.
#[inline]
fn flame_key(x: i32, y: i32) -> u16 {
    crate::actors::actor_key(x, y) + 1
}

/// How tall the fuel on a tile stands (px), so a crown fire burns over the
/// crowns and a grass fire licks the ground.
fn fuel_height(f: u8) -> f32 {
    let k = if crate::worldscale::is_real() { crate::worldscale::TREE_K } else { 1.0 };
    match f {
        F_BROADLEAF => 58.0 * k,
        F_CONIFER => 60.0 * k,
        F_DEAD => 36.0 * k,
        _ => 0.0,
    }
}

/// One flame tongue (the B161 shape: red at the root, orange, a yellow tip;
/// re-rolled about nine times a second, swaying, leaning with the wind). No
/// two are alike: the width, a forked tip and a sudden flare come from the
/// seed and the moment.
#[allow(clippy::too_many_arguments)]
fn tongue(p: &mut Pen, x: i32, y: i32, size: f32, t: f32, seed: f32, lean: f32, max_h: i32) {
    let si = (seed * 100.0) as i32;
    let tq = (t * 9.0 + seed * 13.0).floor() as i32;
    let jump = h01(tq, si, 0x51);
    let swell = ((t * 5.0 + seed * 7.0).sin() * 0.5 + 0.5) * 0.3;
    // Now and then a tongue flares up to half again its height.
    let flare = if h01(tq, si, 0x53) > 0.86 { 1.5 } else { 1.0 };
    let flick = (0.62 + 0.55 * jump + swell) * flare;
    let h = ((13.0 * size * flick) as i32).min(max_h).max(2);
    let slim = 0.55 + 0.75 * h01(si, 7, 0x54);
    let w = 6.0 * size * slim * (0.85 + 0.3 * h01(tq, si, 0x52));
    let sway = (t * 6.0 + seed * 3.0).sin() * 1.4 + (jump - 0.5) * 3.0 + lean;
    let fork = h01(si, 9, 0x55) > 0.6;
    for k in 0..h {
        let f = k as f32 / h as f32;
        let half = (w * 0.5 * (std::f32::consts::PI * f.powf(0.75)).sin().max(0.0) * (1.0 - f * 0.4)).round() as i32;
        let off = (sway * f * f) as i32;
        // A forked tongue splits in its top third.
        let split = fork && f > 0.66 && half >= 2;
        for dx in -half..=half {
            if split && dx.abs() * 3 <= half {
                continue;
            }
            let core = dx.abs() * 3 <= half * 2;
            let c = if f < 0.22 {
                if core { rgb(0xff, 0xe8, 0x80) } else { rgb(0xe0, 0x3c, 0x1c) }
            } else if f < 0.55 {
                if core { rgb(0xff, 0xa0, 0x28) } else { rgb(0xe8, 0x50, 0x1c) }
            } else if f < 0.85 {
                if core { rgb(0xff, 0xe0, 0x50) } else { rgb(0xff, 0x9c, 0x28) }
            } else {
                rgb(0xe8, 0x58, 0x1c)
            };
            p.put(x + dx + off, y - k, c);
        }
    }
}

/// Sparks: embers thrown up off the flames, carried downwind, cooling from
/// yellow to a dull red as they rise and go out.
fn embers(dst: &mut Framebuffer, x: f32, y: f32, n: i32, rise: f32, c: &Ctx, wind: (f32, f32), wk: f32, seed: i32) {
    let clip = dst.clip();
    for j in 0..n {
        let sp = 0.45 + 0.5 * h01(seed, j, 0x91);
        let life = (c.t * sp + h01(seed, j, 0x92)).fract();
        let cyc = (c.t * sp + h01(seed, j, 0x92)).floor() as i32;
        let ox = (h01(seed + cyc, j, 0x93) - 0.5) * 18.0;
        let up = life * rise * (0.6 + 0.6 * h01(seed + cyc, j, 0x94));
        let drift = life * life * (10.0 + 50.0 * wk);
        let wob = (c.t * 7.0 + j as f32 * 2.1).sin() * 2.0 * life;
        let px = (x + ox + wind.0 * drift + wob) as i32;
        let py = (y - up + wind.1 * drift * 0.4) as i32;
        if px < clip.x0 || px >= clip.x1 || py < clip.y0 || py >= clip.y1 {
            continue;
        }
        let col = if life < 0.3 {
            rgb(0xff, 0xf0, 0x9a)
        } else if life < 0.65 {
            rgb(0xff, 0xa8, 0x30)
        } else {
            rgb(0xb8, 0x40, 0x1c)
        };
        dst.put_blended(px, py, col, 1.0 - life * 0.6);
    }
}

/// A lump of smoke: a ragged two-tone blob lit from the upper left, and from
/// below by `under` (the flames' orange at night) on its lower side.
#[allow(clippy::too_many_arguments)]
fn puff(dst: &mut Framebuffer, cx: f32, cy: f32, r: f32, col: Color, alpha: f32, seed: u32, under: Option<(Color, f32)>) {
    if alpha < 0.03 || r < 1.0 {
        return;
    }
    let clip = dst.clip();
    let (x0, x1) = ((cx - r).floor() as i32, (cx + r).ceil() as i32);
    let (y0, y1) = ((cy - r).floor() as i32, (cy + r).ceil() as i32);
    let lit = palette::shade(col, 1.18);
    let shade = palette::shade(col, 0.8);
    let a = alpha.clamp(0.0, 0.85);
    for y in y0.max(clip.y0)..=y1.min(clip.y1 - 1) {
        for x in x0.max(clip.x0)..=x1.min(clip.x1 - 1) {
            let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
            let wob = 1.0 + (h01(x >> 1, y >> 1, seed) - 0.5) * 0.35;
            let d = (dx * dx + dy * dy).sqrt() / (r * wob);
            if d >= 1.0 {
                continue;
            }
            let mut c = if dx + dy < -r * 0.35 { lit } else if dx + dy > r * 0.45 { shade } else { col };
            if let Some((u, k)) = under {
                // The underside catches the fire's light, strongest at the
                // bottom edge.
                let low = ((dy / r) * 1.4 - 0.1).clamp(0.0, 1.0);
                if low > 0.0 {
                    c = palette::mix(c, u, (low * k).min(0.9));
                }
            }
            dst.put_blended(x, y, c, a);
        }
    }
}

/// Patches of fire, for the smoke: the burning tiles binned into 6x6 squares,
/// each with its centre, its count and its hottest crown.
fn patches(fx: &Fx) -> Vec<(f32, f32, u32, bool)> {
    let mut bins: std::collections::BTreeMap<(i32, i32), (f32, f32, u32, bool)> = std::collections::BTreeMap::new();
    for t in &fx.tiles {
        let e = bins.entry((t.x.div_euclid(6), t.y.div_euclid(6))).or_insert((0.0, 0.0, 0, false));
        e.0 += t.x as f32 + 0.5;
        e.1 += t.y as f32 + 0.5;
        e.2 += 1;
        e.3 |= t.crown;
    }
    for &(x, y, w, h, p, _) in &fx.lots {
        if p < 0.95 {
            let e = bins.entry((x.div_euclid(6), y.div_euclid(6))).or_insert((0.0, 0.0, 0, false));
            e.0 += (x as f32 + w as f32 * 0.5) * 4.0;
            e.1 += (y as f32 + h as f32 * 0.5) * 4.0;
            e.2 += 4;
            e.3 = true;
        }
    }
    bins.into_values().map(|(sx, sy, n, c)| (sx / n as f32, sy / n as f32, n, c)).collect()
}

/// The height (px) and spread of a patch's smoke column.
fn plume_dims(n: u32, crown: bool) -> (f32, f32) {
    let n = n as f32;
    let tall = 120.0 + 26.0 * n.sqrt() * if crown { 1.6 } else { 1.0 };
    (tall.min(520.0), (10.0 + 3.0 * n.sqrt()).min(46.0))
}

// --- the layer ---------------------------------------------------------------

/// Is a tile black from an earlier pass of the fire?
fn burnt_ground(map: &TileMap, x: i32, y: i32) -> bool {
    map.get(x, y).is_some_and(|t| matches!(t.prop, map::Prop::Burnt(_) | map::Prop::Snag { variant: 0x80..=0xFF, .. } | map::Prop::Log(2..=3)))
}

/// Draw the wildfire over the world.
pub fn draw(dst: &mut Framebuffer, c: &Ctx) {
    let fx = c.fx;
    let ((wdx, wdy), wk) = screen_wind(c);
    let lean = wdx * (1.5 + 4.0 * wk);
    let night = c.glow.clamp(0.0, 1.0);
    let k = if crate::worldscale::is_real() { 1.5 } else { 1.0 };
    let hw = map::iso_consts::half_w() as f32;
    let hh = map::iso_consts::half_h() as f32;
    let burning: std::collections::HashSet<(i32, i32)> = fx.tiles.iter().map(|t| (t.x, t.y)).collect();
    // 1. Flames, back to front. The **front** is the side of a burning tile
    //    that faces fuel not yet alight: a line of tall, uneven flames along
    //    it. Behind the front the tile smoulders: a few low tongues and
    //    glowing embers in the ash.
    let mut order: Vec<usize> = (0..fx.tiles.len()).collect();
    order.sort_by_key(|&i| fx.tiles[i].x + fx.tiles[i].y);
    for &i in &order {
        let t = fx.tiles[i];
        let (sx, sy) = ground(c, t.x as f32 + 0.5, t.y as f32 + 0.5);
        let key = flame_key(t.x, t.y);
        let mut p = Pen { fb: dst, depth: c.depth, key };
        let base = match t.fuel {
            F_GRASS => 0.85,
            F_SCRUB => 1.25,
            F_DEAD => 1.1,
            _ => 1.0,
        };
        let seed0 = t.x * 13 + t.y * 7;
        let open: [bool; 4] = [(1, 0), (0, 1), (-1, 0), (0, -1)].map(|(dx, dy)| {
            let (nx, ny) = (t.x + dx, t.y + dy);
            !(burning.contains(&(nx, ny)) || burnt_ground(c.map, nx, ny))
        });
        let front = open.iter().filter(|o| **o).count() as i32;
        if front >= 3 {
            // A spot fire or a tongue of flame running ahead: a clump, not a
            // ring round the tile.
            let n = (9.0 * k) as i32;
            for j in 0..n {
                let (u, w) = (h01(t.x * 7 + j, t.y, 0x68) * 2.0 - 1.0, h01(t.x, t.y * 5 + j, 0x69) * 2.0 - 1.0);
                if u.abs() + w.abs() > 0.85 {
                    continue;
                }
                let r = h01(seed0 + j * 3, 9, 0x63);
                let s = base * k * t.heat * (0.5 + 1.2 * r * r) * (1.0 - 0.35 * (u.abs() + w.abs()));
                tongue(&mut p, (sx + u * hw * 0.7) as i32, (sy + w * hh * 0.7) as i32, s, c.t, (seed0 * 5 + j * 11) as f32 * 0.37, lean, (52.0 * k) as i32);
            }
        }
        for (e, (dx, dy)) in [(1, 0), (0, 1), (-1, 0), (0, -1)].into_iter().enumerate() {
            let _ = (dx, dy);
            if !open[e] || front >= 3 {
                continue;
            }
            // Along this edge, a little inside it (tile-local a/b).
            let n = (7.0 * k) as i32;
            for j in 0..n {
                let s01 = (j as f32 + 0.5 + (h01(seed0 + j, e as i32, 0x66) - 0.5) * 0.8) / n as f32 - 0.5;
                // A ragged line: some flames run ahead, some lag in the tile,
                // and a few gaps where the fuel is thin.
                if h01(seed0 + j, e as i32, 0x6C) < 0.15 {
                    continue;
                }
                let inset = 0.12 + 0.42 * h01(seed0, j + e as i32 * 17, 0x67);
                let (a, b) = match e {
                    0 => (inset, s01),
                    1 => (s01, inset),
                    2 => (-inset, s01),
                    _ => (s01, -inset),
                };
                let (px, py) = (sx + (a - b) * hw, sy + (a + b) * hh);
                let r = h01(seed0 + j * 3, e as i32, 0x63);
                let s = base * k * t.heat * (0.5 + 1.25 * r * r);
                tongue(&mut p, px as i32, py as i32, s, c.t, (seed0 * 5 + j * 11 + e as i32 * 3) as f32 * 0.37, lean, (52.0 * k) as i32);
            }
        }
        // The burning body of the tile: a few more flames, low if it is
        // behind the front.
        let n = if front > 0 { 3 } else { 2 };
        for j in 0..n {
            let (u, w) = (h01(t.x * 7 + j, t.y, 0x61) * 2.0 - 1.0, h01(t.x, t.y * 5 + j, 0x62) * 2.0 - 1.0);
            if u.abs() + w.abs() > 1.0 {
                continue;
            }
            let (px, py) = (sx + u * hw * 0.7, sy + w * hh * 0.7);
            let s = base * k * t.heat * if front > 0 { 0.6 + 0.6 * h01(t.x + j, t.y - j, 0x64) } else { 0.35 + 0.3 * h01(t.x + j, t.y - j, 0x64) };
            tongue(&mut p, px as i32, py as i32, s, c.t, (seed0 + j * 19) as f32 * 0.29, lean, (40.0 * k) as i32);
        }
        // Embers glowing in the ash behind the front.
        if front == 0 {
            for j in 0..(6.0 * k) as i32 {
                let (u, w) = (h01(t.x * 3 + j, t.y, 0x6A) * 2.0 - 1.0, h01(t.x, t.y * 3 + j, 0x6B) * 2.0 - 1.0);
                if u.abs() + w.abs() > 0.9 {
                    continue;
                }
                let pulse = ((c.t * 2.0 + j as f32).sin() * 0.5 + 0.5) * t.heat;
                let col = if pulse > 0.6 { rgb(0xff, 0x8a, 0x2a) } else { rgb(0xb0, 0x34, 0x1a) };
                p.put((sx + u * hw * 0.8) as i32, (sy + w * hh * 0.8) as i32, col);
            }
        }
        // A crown fire: flames through the crown and standing high over it,
        // one to two times the trees' height.
        if t.crown {
            let top = fuel_height(t.fuel);
            for j in 0..6 {
                let off = (h01(t.x + j, t.y + j * 3, 0x64) - 0.5) * 30.0 * k;
                let base_y = sy - top * (0.3 + 0.12 * j as f32);
                let r = h01(t.x, t.y + j, 0x65);
                let s = (1.8 + 1.8 * r * r) * k * t.heat;
                tongue(&mut p, (sx + off) as i32, base_y as i32, s, c.t, (t.x * 3 + t.y * 11 + j * 5) as f32 * 0.41, lean * 1.6, (top * 1.6) as i32);
            }
        }
    }
    // 2. Houses alight at the edge of town: flames out of the roof line.
    for &(x, y, w, h, prog, storeys) in &fx.lots {
        let cxm = x as f32 + w as f32 * 0.5;
        let cym = y as f32 + h as f32 * 0.5;
        let (sx, sy) = ground(c, cxm, cym);
        let roof = storeys.max(1) as f32 * crate::worldscale::STOREY_PX as f32 * if prog > 0.5 { 0.5 } else { 1.0 };
        let heat = (prog / 0.15).min(1.0) * ((1.0 - prog) / 0.25).min(1.0);
        let key = flame_key(x + w - 1, y + h - 1) + 1;
        let mut p = Pen { fb: dst, depth: c.depth, key };
        let nfl = (w * h).clamp(3, 8);
        for j in 0..nfl {
            let off = (h01(x + j, y, 0x71) - 0.5) * (w + h) as f32 * 12.0;
            let r = h01(x, y + j, 0x72);
            let s = (1.3 + 2.0 * r * r) * heat;
            tongue(&mut p, (sx + off) as i32, (sy - roof) as i32, s * 1.5, c.t, (x * 5 + y + j * 3) as f32 * 0.5, lean, 70);
        }
        if heat > 0.2 {
            embers(dst, sx, sy - roof - 20.0, 10, 120.0 * k, c, (wdx, wdy), wk, x * 31 + y);
        }
    }
    // 3. Responders on the ground (in the fire's light, so before it).
    for u in &fx.units {
        match u.kind {
            U_BOMBER => {}
            U_ENGINE => {
                let (sx, sy) = ground(c, u.x, u.y);
                let key = crate::actors::actor_key(u.x.floor() as i32, u.y.floor() as i32) + 1;
                let mut p = Pen { fb: dst, depth: c.depth, key };
                let (tx, ty) = ground(c, u.target.0 as f32 + 0.5, u.target.1 as f32 + 0.5);
                if u.working {
                    // The hose runs off toward the crews; only its first
                    // stretch from the pump shows (the crews carry the rest).
                    let (dx, dy) = (tx - sx, ty - sy);
                    let l = (dx * dx + dy * dy).sqrt().max(1.0);
                    let reach = l.min(36.0);
                    crate::civic::engine(&mut p, sx as i32, sy as i32, c.t, ((sx + dx / l * reach) as i32, (sy + dy / l * reach) as i32));
                } else {
                    // On the road: the engine without the hose out.
                    crate::civic::engine(&mut p, sx as i32, sy as i32, c.t, (sx as i32 + 10, sy as i32 - 2));
                }
            }
            _ => firefighter(dst, c, u),
        }
    }
    // 4. D211: the fire's light on everything round it.
    if c.light {
        let lights = fire_lights(c);
        apply_fire_light(dst, c, &lights, night);
    }
    // 5. Sparks off the front, over the smoke's root.
    for (i, t) in fx.tiles.iter().enumerate() {
        if t.heat < 0.4 || (!t.crown && h01(t.x, t.y, 0x95) > 0.45) {
            continue;
        }
        let (sx, sy) = ground(c, t.x as f32 + 0.5, t.y as f32 + 0.5);
        let top = if t.crown { fuel_height(t.fuel) * 1.4 } else { 14.0 * k };
        embers(dst, sx, sy - top, if t.crown { 6 } else { 3 }, (if t.crown { 110.0 } else { 60.0 }) * k, c, (wdx, wdy), wk, i as i32 * 7 + t.x);
    }
    // 6. Smoke: one leaning column per patch, over everything. By day it is
    //    a brown-grey that paler as it rises; at night it is a dark grey, lit
    //    orange from below near the flames, fading into the night sky.
    let lum = (c.tint[0] * 0.3 + c.tint[1] * 0.59 + c.tint[2] * 0.11).clamp(0.2, 1.2);
    let grey = |col: Color| tinted(col, [lum, lum, lum]);
    let (smoke, smoke_hi) = if night > 0.3 {
        (palette::mix(grey(rgb(0x5a, 0x55, 0x50)), rgb(0x2c, 0x2a, 0x28), night), palette::mix(grey(rgb(0x9a, 0x92, 0x88)), rgb(0x3a, 0x38, 0x36), night))
    } else {
        (grey(rgb(0x5a, 0x52, 0x4c)), grey(rgb(0x9a, 0x92, 0x88)))
    };
    let fire_lit = rgb(0xd8, 0x6a, 0x2a);
    for (pi, &(px, py, n, crown)) in patches(fx).iter().enumerate() {
        let (sx, sy) = ground(c, px, py);
        let (tall, spread) = plume_dims(n, crown);
        let puffs = 18 + (n as i32).min(18);
        for kk in 0..puffs {
            let ph = ((c.t * 0.07) + kk as f32 / puffs as f32 + h01(pi as i32, kk, 0x81) * 0.05).fract();
            let rise = ph * tall;
            let drift = ph * ph * tall * (0.25 + 1.1 * wk);
            let wob = (c.t * 0.5 + kk as f32 * 1.7).sin() * (2.0 + ph * 6.0) + (h01(pi as i32, kk, 0x82) - 0.5) * spread * 0.8;
            let x = sx + wdx * drift + wob;
            let y = sy - rise + wdy * drift * 0.4;
            let r = 9.0 + ph * spread * 2.2;
            let mut col = palette::mix(smoke, smoke_hi, ph * 0.8);
            let mut under = None;
            if night > 0.3 {
                // High up it thins into the sky's own colour (only the top
                // of the column: low down it is the smoke's own grey).
                col = palette::mix(col, c.sky, ((ph - 0.45) * 0.9 * night).clamp(0.0, 0.4));
                // Near the flames the column's underside glows.
                let lit = ((0.42 - ph) / 0.42).clamp(0.0, 1.0) * night;
                if lit > 0.0 {
                    under = Some((fire_lit, lit * 0.85));
                    col = palette::mix(col, rgb(0x6a, 0x30, 0x18), lit * 0.35);
                }
            }
            let a = (1.0 - ph).powf(0.7) * (0.62 + 0.04 * (n as f32).sqrt()).min(0.82);
            puff(dst, x, y, r, col, a, (pi as u32) << 8 | kk as u32, under);
        }
    }
    // 7. Water in the air: each drop leaves the bomber along its line as it
    //    passes (0.9 s end to end), falls as a sheet of streaks from 35 m and
    //    bursts into mist on the ground, which drifts and thins away.
    for (di, &(a, b, age)) in fx.drops.iter().enumerate() {
        let n = 26;
        let h0 = 35.0 * crate::worldscale::PX_PER_M;
        let water = tinted(rgb(0xee, 0xf4, 0xfa), c.tint);
        let mist = tinted(rgb(0xf6, 0xf8, 0xfa), c.tint);
        for s_i in 0..n {
            let u = s_i as f32 / (n - 1) as f32;
            let au = age - u * 0.9;
            if au < 0.0 {
                continue;
            }
            let (mx, my) = (a.0 + (b.0 - a.0) * u, a.1 + (b.1 - a.1) * u);
            let (gx, gy) = ground(c, mx, my);
            let fall = (au / crate::wildfire::DROP_FALL).clamp(0.0, 1.0);
            if fall < 1.0 {
                // The sheet: from the release height (thinning as it empties)
                // down to its falling front.
                // The front falls (accelerating); the tail hangs back near the
                // release height, so the sheet lengthens as it falls.
                let front = gy - h0 * (1.0 - fall * fall);
                let top = (gy - h0 * (1.0 - 0.4 * fall * fall)).min(front - 6.0);
                // A broad veil of streaks: the water breaking up as it falls.
                for k in 0..14 {
                    let sx = gx + (h01(s_i, k, 0xA7 + di as u32) - 0.5) * 20.0;
                    let mut y = top;
                    while y < front {
                        let v = (y - top) / (front - top).max(1.0);
                        if h01(sx as i32, (y as i32) >> 1, 0xA8) > 0.22 {
                            dst.put_blended(sx as i32, y as i32, water, 0.35 + 0.4 * v);
                        }
                        y += 1.0;
                    }
                }
                // Spray hanging in the sheet, and the front billowing.
                puff(dst, gx, (top + front) * 0.5, 7.0 + 5.0 * fall, mist, 0.28, (s_i as usize * 13 + di) as u32, None);
                puff(dst, gx, front, 9.0 + 6.0 * fall, mist, 0.42, (s_i as usize * 31 + di) as u32, None);
            } else {
                // On the ground: mist bursting out and drifting, thinning by
                // six seconds.
                let after = au - crate::wildfire::DROP_FALL;
                let fade = (1.0 - after / 4.5).clamp(0.0, 1.0);
                if fade <= 0.0 {
                    continue;
                }
                let r = 7.0 + 10.0 * (after / 2.0).min(1.0);
                for k in 0..2 {
                    let ox = (h01(s_i, k, 0xA9) - 0.5) * 14.0;
                    puff(dst, gx + ox, gy - 4.0 - r * 0.4 - after * 3.0, r, mist, 0.5 * fade, (s_i as usize * 7 + k as usize + di * 3) as u32, None);
                }
            }
        }
    }
    // 8. The bombers, over it all.
    for u in fx.units.iter().filter(|u| u.kind == U_BOMBER) {
        bomber(dst, c, u);
    }
}

// --- D211: the fire's light --------------------------------------------------

/// One of the fire's lights: an entry on the shared light list (B62's
/// [`crate::spectacle::Light`]) where the flames are, with what the light pass
/// needs to hide it behind things: the painter diagonal it stands on and the
/// ground point under it.
#[derive(Clone, Copy, Debug)]
pub struct FireLight {
    pub l: crate::spectacle::Light,
    pub diag: i32,
    pub gx: f32,
    pub gy: f32,
    /// Flame height over the ground, px (the shadows' source).
    pub up: f32,
}

/// The fire's lights this instant: one per patch of flames and one per house
/// alight. Each flickers (a slow breath and a re-roll nine times a second, the
/// flames' own beat) and its centre shifts a few pixels with the flames, so
/// the shadows it casts move.
pub fn fire_lights(c: &Ctx) -> Vec<FireLight> {
    let k = if crate::worldscale::is_real() { 1.5 } else { 1.0 };
    let mut out = Vec::new();
    let tq = (c.t * 9.0).floor() as i32;
    // Coarser than the smoke's patches: one light per 12x12 tiles of fire,
    // the biggest eight.
    let mut bins: std::collections::BTreeMap<(i32, i32), (f32, f32, u32, bool)> = std::collections::BTreeMap::new();
    for t in &c.fx.tiles {
        let e = bins.entry((t.x.div_euclid(12), t.y.div_euclid(12))).or_insert((0.0, 0.0, 0, false));
        e.0 += t.x as f32 + 0.5;
        e.1 += t.y as f32 + 0.5;
        e.2 += 1;
        e.3 |= t.crown;
    }
    let mut pts: Vec<(f32, f32, u32, bool)> = bins.into_values().map(|(sx, sy, n, cr)| (sx / n as f32, sy / n as f32, n, cr)).collect();
    pts.sort_by(|a, b| b.2.cmp(&a.2).then(a.0.total_cmp(&b.0)));
    pts.truncate(8);
    for (pi, &(px, py, n, crown)) in pts.iter().enumerate() {
        let (gx, gy) = ground(c, px, py);
        let pi = pi as i32;
        let breath = (c.t * 3.1 + pi as f32 * 1.7).sin() * 0.5 + 0.5;
        let kk = 0.62 + 0.2 * breath + 0.18 * h01(tq, pi, 0xD1);
        let up = if crown { 60.0 * k } else { 12.0 * k };
        let jx = (h01(tq, pi, 0xD2) - 0.5) * 6.0;
        let r = ((80.0 + 16.0 * (n as f32).sqrt()) * k * if crown { 1.25 } else { 1.0 }).min(300.0);
        out.push(FireLight {
            l: crate::spectacle::Light { x: gx + jx, y: gy - up * 0.4, r, rgb: [255.0, 128.0, 44.0], k: kk * (0.5 + 0.04 * (n as f32).sqrt()).min(1.0) },
            diag: px.floor() as i32 + py.floor() as i32,
            gx: gx + jx,
            gy,
            up,
        });
    }
    for &(x, y, w, h, prog, storeys) in &c.fx.lots {
        let heat = (prog / 0.15).min(1.0) * ((1.0 - prog) / 0.25).min(1.0);
        if heat <= 0.05 {
            continue;
        }
        let (gx, gy) = ground(c, x as f32 + w as f32 * 0.5, y as f32 + h as f32 * 0.5);
        let up = storeys.max(1) as f32 * crate::worldscale::STOREY_PX as f32;
        let kk = 0.7 + 0.3 * h01(tq, x * 7 + y, 0xD3);
        out.push(FireLight {
            l: crate::spectacle::Light { x: gx, y: gy - up * 0.6, r: 150.0 * k, rgb: [255.0, 120.0, 40.0], k: kk * heat },
            diag: x + w - 1 + y + h - 1,
            gx,
            gy,
            up,
        });
    }
    out
}

/// Is the ground at screen `(x, y)` water? (The inverse projection at level 0,
/// good enough to tell a river from its bank under the light.)
fn water_at(c: &Ctx, x: i32, y: i32) -> bool {
    let hw = map::iso_consts::half_w() as f32;
    let hh = map::iso_consts::half_h() as f32;
    let (u, v) = ((x - c.cam.ox) as f32 / hw, (y - c.cam.oy) as f32 / hh);
    let (tx, ty) = (((u + v) * 0.5).floor() as i32, ((v - u) * 0.5).floor() as i32);
    c.map.get(tx, ty).is_some_and(|t| t.is_water())
}

/// The fire's light, added over the drawn world (D211): warm, flickering,
/// falling off with distance; strong at night and dusk, a faint warmth by
/// day. What faces the fire takes it: a wall or a tree behind the flames (its
/// visible face turned toward them) is lit, one in front shows its unlit back.
/// The ground is shadowed by whatever stands between it and the flames
/// (a ray from the ground toward the flame, marched in screen space against
/// the painter depth, at 2x2 pixels), so trees and houses throw long moving
/// shadows away from the fire. Water and wet ground take a rippling streak
/// under the flames instead of a wash.
pub fn apply_fire_light(dst: &mut Framebuffer, c: &Ctx, lights: &[FireLight], night: f32) {
    if c.stat.is_empty() {
        return;
    }
    let strength = 8.0 + 120.0 * night;
    let clip = dst.clip();
    let w = dst.w;
    let hh = map::iso_consts::half_h() as f32;
    let ground_diag = |y: f32| (y - c.cam.oy as f32) / hh;
    // Something *standing* (a wall, a trunk, a crown): a prop or built pixel
    // whose painter diagonal is nearer than the ground at its screen row, so
    // it rises above where it stands. Ground cover (grass, a lane, the burn
    // scar) is drawn with the same tags but lies at its row's own diagonal.
    let hw = map::iso_consts::half_w() as f32;
    let obj_tag = |i: usize| {
        let tag = (c.stat[i] >> 24) as u8;
        if tag != crate::framebuffer::TAG_PROP && tag != crate::framebuffer::TAG_BUILT {
            return false;
        }
        // The tile on the pixel's painter diagonal under its column, at its
        // own ground level: above that tile's top corner is standing.
        let d = crate::actors::key_diagonal(c.depth.get(i).copied().unwrap_or(0));
        let (col, row) = ((i % w) as f32, (i / w) as f32);
        let q = ((col - c.cam.ox as f32) / hw).round() as i32;
        let (tx, ty) = ((d + q).div_euclid(2), (d - q).div_euclid(2));
        let lvl = c.map.get(tx, ty).map_or(0, |t| t.max_level());
        let top = c.cam.oy as f32 + d as f32 * hh - crate::iso::level_px(lvl as f32) as f32;
        row + 2.0 < top
    };
    for fl in lights {
        let l = &fl.l;
        let b = l.bounds().intersect(&clip);
        if b.is_empty() || l.k <= 0.004 {
            continue;
        }
        let r2 = l.r * l.r;
        // The work is done per 2x2 block (the block's first pixel stands for
        // it: its tag, depth, shadow and water); each pixel then takes the
        // light by its own brightness.
        let (bx0, by0) = (b.x0 & !1, b.y0 & !1);
        let mut by = by0;
        let mut shade4 = vec![-1.0f32; ((b.x1 - bx0) >> 2) as usize + 2];
        while by < b.y1 {
            if by & 3 == 0 || by == by0 {
                shade4.iter_mut().for_each(|v| *v = -1.0);
            }
            let dy = (by as f32 + 0.5 - l.y) / 0.75;
            let mut bx = bx0;
            while bx < b.x1 {
                let dx = bx as f32 + 0.5 - l.x;
                let d2 = dx * dx + dy * dy;
                if d2 >= r2 {
                    bx += 2;
                    continue;
                }
                let f = 1.0 - d2 / r2;
                let mut a = f * f.sqrt() * l.k * strength;
                if a < 0.4 {
                    bx += 2;
                    continue;
                }
                // The block's first pixel, at even coordinates whatever the
                // clip: a partial repaint must light it as the full frame does.
                let (x, y) = (bx.max(0), by.max(0));
                let i = y as usize * w + x as usize;
                if i >= c.stat.len() {
                    bx += 2;
                    continue;
                }
                let obj = obj_tag(i);
                if obj {
                    // A wall or a tree: lit on the side the viewer sees only
                    // if it stands behind the flames.
                    let d = crate::actors::key_diagonal(c.depth.get(i).copied().unwrap_or(0));
                    if d > fl.diag + 1 {
                        a *= 0.12;
                    } else if d >= fl.diag - 1 {
                        a *= 0.6;
                    }
                } else {
                    // Shadows at night only (by day the light is a faint
                    // warmth), one test per 4x4 block, cached for the band.
                    if night > 0.3 {
                        let ci = ((bx >> 2) - (bx0 >> 2)) as usize;
                        if ci < shade4.len() {
                            if shade4[ci] < 0.0 {
                                let (qx, qy) = ((bx & !3).max(0), (by & !3).max(0));
                                shade4[ci] = ground_shadow(c, qx as f32, qy as f32, fl, &ground_diag, &obj_tag);
                            }
                            a *= shade4[ci];
                        }
                    }
                    let water = water_at(c, x, y);
                    if water || c.wet > 0.2 {
                        // A broken streak down from the flames: the
                        // reflection, rippled; the wash itself is faint.
                        let col = (x as f32 - fl.gx).abs();
                        let below = y as f32 - fl.gy;
                        let k_ref = if water { 1.0 } else { c.wet * 0.6 };
                        let width = 4.0 + 0.12 * below.max(0.0);
                        let rip = ((y as f32 * 0.9 + c.t * 5.0 + (x / 3) as f32 * 0.7).sin() * 0.5 + 0.5) > 0.45;
                        let streak = if below > -4.0 && col < width && rip { (1.0 - col / width) * 2.4 * k_ref } else { 0.0 };
                        a *= if water { 0.3 } else { 1.0 } + streak;
                    }
                }
                if a >= 0.4 {
                    for py in by.max(b.y0)..(by + 2).min(b.y1) {
                        for px in bx.max(b.x0)..(bx + 2).min(b.x1) {
                            let j = py as usize * w + px as usize;
                            // A pixel of a different kind from its block's
                            // first (a trunk's edge on the grass) keeps the
                            // block's light only if it is the same kind.
                            if j < c.stat.len() && obj_tag(j) != obj {
                                continue;
                            }
                            let d = dst.px()[j];
                            let (dr, dg, db) = (palette::r(d) as f32, palette::g(d) as f32, palette::b(d) as f32);
                            let luma = (0.3 * dr + 0.59 * dg + 0.11 * db) / 255.0;
                            let a = a * (1.0 - luma * 0.75) / 255.0;
                            let add = |v: f32, lc: f32| (v + lc * a).min(255.0) as u8;
                            dst.put(px, py, palette::with_alpha(rgb(add(dr, l.rgb[0]), add(dg, l.rgb[1]), add(db, l.rgb[2])), palette::alpha(d)));
                        }
                    }
                }
                bx += 2;
            }
            by += 2;
        }
    }
}

/// How much of the flame a ground pixel sees (0.25 in shadow .. 1): march
/// from the pixel toward the flame, rising to the flame's height, and look for
/// a wall or a tree standing at that spot (its painter diagonal matches the
/// ground's there) and tall enough to cover the ray.
fn ground_shadow(c: &Ctx, x: f32, y: f32, fl: &FireLight, ground_diag: &dyn Fn(f32) -> f32, obj_tag: &dyn Fn(usize) -> bool) -> f32 {
    const STEPS: i32 = 10;
    let (w, h) = (c.w as f32, c.h as f32);
    // The samples start at a per-block offset (a 4x4 ordered pattern), so a
    // shadow's edge breaks up instead of running in steps; partial hits shade
    // partly (a soft edge).
    const BAYER: [f32; 16] = [0.0, 8.0, 2.0, 10.0, 12.0, 4.0, 14.0, 6.0, 3.0, 11.0, 1.0, 9.0, 15.0, 7.0, 13.0, 5.0];
    let off = BAYER[(((y as i32 >> 1) & 3) * 4 + ((x as i32 >> 1) & 3)) as usize] / 16.0;
    let mut hits = 0;
    for s in 1..STEPS {
        let f = (s as f32 + off - 0.5) / STEPS as f32;
        let gx = x + (fl.gx - x) * f;
        let gy = y + (fl.gy - y) * f;
        let sy = gy - fl.up * f;
        if gx < 0.0 || sy < 0.0 || gx >= w || sy >= h {
            break;
        }
        let i = sy as usize * c.w as usize + gx as usize;
        if i >= c.stat.len() || !obj_tag(i) {
            continue;
        }
        let d = crate::actors::key_diagonal(c.depth.get(i).copied().unwrap_or(0)) as f32;
        if (d - ground_diag(gy)).abs() <= 2.5 {
            hits += 1;
            if hits >= 3 {
                break;
            }
        }
    }
    1.0 - 0.25 * hits as f32
}

/// A firefighter (yellow coat, red helmet, a hose with a jet when working) or
/// a volunteer (work clothes, a beater swung at the flames).
fn firefighter(dst: &mut Framebuffer, c: &Ctx, u: &Unit) {
    let (sx, sy) = ground(c, u.x, u.y);
    let key = crate::actors::actor_key(u.x.floor() as i32, u.y.floor() as i32) + 1;
    let mut p = Pen { fb: dst, depth: c.depth, key };
    let (x, y) = (sx as i32, sy as i32);
    let vol = u.kind == U_VOLUNTEER;
    let coat = if vol {
        [rgb(0x5a, 0x6a, 0x4a), rgb(0x8a, 0x5a, 0x3a), rgb(0x4a, 0x5a, 0x7a)][u.idx as usize % 3]
    } else {
        rgb(0xd8, 0xb0, 0x2a)
    };
    let band = rgb(0xe8, 0xe8, 0xd8);
    let trousers = if vol { rgb(0x3a, 0x3a, 0x44) } else { rgb(0x2a, 0x2a, 0x30) };
    let helmet = if vol { rgb(0x6a, 0x4a, 0x30) } else { rgb(0xc8, 0x2a, 0x24) };
    let skin = rgb(0xd8, 0xa8, 0x80);
    // The walk: legs scissor while travelling, stand braced while working.
    let step = if u.working { 0 } else { ((c.t * 6.0 + u.idx as f32) as i32) % 4 };
    let (l, r) = match step {
        1 => (-1, 1),
        3 => (1, -1),
        _ => (0, 0),
    };
    // Legs (5), body (7), head (3), helmet (2): 18 px at the real scale.
    for k in 0..5 {
        p.put(x - 1 + if k < 3 { l } else { 0 }, y - k, trousers);
        p.put(x + 1 + if k < 3 { r } else { 0 }, y - k, trousers);
    }
    p.rect(x - 2, y - 12, 5, 7, coat);
    if !vol {
        p.rect(x - 2, y - 8, 5, 1, band);
    }
    p.rect(x - 1, y - 15, 3, 3, skin);
    p.rect(x - 2, y - 17, 5, 2, helmet);
    if !u.working {
        return;
    }
    let (tx, ty) = ground(c, u.target.0 as f32 + 0.5, u.target.1 as f32 + 0.5);
    let dir = if tx >= sx { 1 } else { -1 };
    if vol {
        // A beater: a pole with a flap, swung down at the edge of the flames.
        let sw = ((c.t * 3.0 + u.idx as f32).sin() * 0.5 + 0.5) * 6.0;
        let wood = rgb(0x7a, 0x5a, 0x3a);
        for k in 0..8 {
            p.put(x + dir * (2 + k), y - 10 + (k as f32 * sw / 8.0) as i32, wood);
        }
        p.rect(x + dir * 10 - 1, y - 10 + sw as i32, 3, 3, rgb(0x2a, 0x2a, 0x2a));
        return;
    }
    // The hose jet: an arc of water from the nozzle to the flames.
    let (nx, ny) = (sx + dir as f32 * 3.0, sy - 10.0);
    let (ex, ey) = (tx, ty - 4.0);
    let dist = ((ex - nx).powi(2) + (ey - ny).powi(2)).sqrt();
    let n = (dist / 3.0).clamp(6.0, 40.0) as i32;
    let flow = (c.t * 9.0).fract();
    for k in 0..n {
        let f = (k as f32 + flow) / n as f32;
        let px = nx + (ex - nx) * f;
        let py = ny + (ey - ny) * f - f * (1.0 - f) * 4.0 * (8.0 + dist * 0.12);
        p.blend(px as i32, py as i32, rgb(0xc8, 0xe4, 0xff), 0.85);
        if k % 3 == 0 {
            p.blend(px as i32, py as i32 + 1, rgb(0xe8, 0xf4, 0xff), 0.6);
        }
    }
    // Spray where it lands.
    for k in 0..6 {
        let a = h01(k, (c.t * 8.0) as i32, 0xA1);
        p.blend((ex + (a - 0.5) * 10.0) as i32, (ey - a * 5.0) as i32, rgb(0xf0, 0xf8, 0xff), 0.7);
    }
}

thread_local! {
    static BOMBER: std::cell::RefCell<Option<std::rc::Rc<Sprite>>> = const { std::cell::RefCell::new(None) };
}

fn bomber_sprite() -> std::rc::Rc<Sprite> {
    BOMBER.with(|b| {
        if let Some(s) = b.borrow().as_ref() {
            return s.clone();
        }
        let s = std::rc::Rc::new(crate::aircraft_art::sprite_livery(crate::aircraft_art::Kind::Turboprop, crate::aircraft_art::fire_livery()));
        *b.borrow_mut() = Some(s.clone());
        s
    })
}

/// A water bomber at its height over the ground, with its shadow.
fn bomber(dst: &mut Framebuffer, c: &Ctx, u: &Unit) {
    let (gx, gy) = ground(c, u.x, u.y);
    let lift = u.alt * crate::worldscale::PX_PER_M;
    let s = bomber_sprite();
    // Its shadow on the ground under it (the sun is high enough at noon; a
    // soft dark ellipse reads at any hour).
    let sw = s.w as f32 * 0.4;
    let clip = dst.clip();
    for yy in (gy - 4.0) as i32..=(gy + 4.0) as i32 {
        for xx in (gx - sw) as i32..=(gx + sw) as i32 {
            if xx < clip.x0 || xx >= clip.x1 || yy < clip.y0 || yy >= clip.y1 {
                continue;
            }
            let dx = (xx as f32 - gx) / sw;
            let dy = (yy as f32 - gy) / 4.0;
            if dx * dx + dy * dy < 1.0 {
                dst.put_blended(xx, yy, rgb(0x10, 0x14, 0x18), 0.28);
            }
        }
    }
    // Facing: the sprite is drawn flying right; mirror it when the screen
    // heading points left.
    let hw = map::iso_consts::half_w() as f32;
    let screen_dx = (u.dir.0 - u.dir.1) * hw;
    let flip = screen_dx < 0.0;
    let (ax, ay) = (gx as i32, (gy - lift) as i32);
    if flip {
        dst.blit_sprite_flip(&s, ax - (s.w as i32 - 1 - s.ax), ay - s.ay);
    } else {
        dst.blit_sprite(&s, ax - s.ax, ay - s.ay);
    }
    let night = c.glow > 0.5;
    crate::aircraft_art::overlay(dst, crate::aircraft_art::Kind::Turboprop, ax - if flip { s.w as i32 - 1 - s.ax } else { s.ax }, ay - s.ay, night, 100, 0.0, flip);
}

/// The boxes this frame can touch.
pub fn damage_rects(c: &Ctx) -> Vec<Rect> {
    let fx = c.fx;
    let mut out = Vec::new();
    let k = if crate::worldscale::is_real() { 1.5 } else { 1.0 };
    let ((wdx, wdy), wk) = screen_wind(c);
    for t in &fx.tiles {
        let (sx, sy) = ground(c, t.x as f32 + 0.5, t.y as f32 + 0.5);
        let up = if t.crown { fuel_height(t.fuel) * 2.0 + 140.0 * k } else { 110.0 * k };
        let r = if t.crown { 60.0 + 40.0 * k } else { 40.0 + 30.0 * k };
        out.push(Rect::new((sx - r - 8.0) as i32, (sy - up) as i32, (sx + r + 8.0) as i32, (sy + r * 0.6) as i32));
    }
    for &(x, y, w, h, _, storeys) in &fx.lots {
        let (sx, sy) = ground(c, x as f32 + w as f32 * 0.5, y as f32 + h as f32 * 0.5);
        let roof = storeys.max(1) as f32 * crate::worldscale::STOREY_PX as f32;
        out.push(Rect::new((sx - 110.0) as i32, (sy - roof - 120.0 * k - 90.0) as i32, (sx + 110.0) as i32, (sy + 50.0) as i32));
    }
    // D211: the light's reach (it flickers, so all of it changes).
    if c.light {
        for fl in fire_lights(c) {
            // The centre jitters +-3 px with the flames and the light works in
            // 2x2 blocks aligned down: pad past both.
            let b = fl.l.bounds();
            out.push(Rect::new(b.x0 - 10, b.y0 - 6, b.x1 + 10, b.y1 + 6));
        }
    }
    for &(px, py, n, crown) in &patches(fx) {
        let (sx, sy) = ground(c, px, py);
        let (tall, spread) = plume_dims(n, crown);
        let drift = tall * (0.25 + 1.1 * wk);
        let xs = [sx, sx + wdx * drift];
        let ys = [sy, sy - tall + wdy * drift * 0.4];
        // A puff's radius (9 + 2.2 spread, ragged to 1.18x) plus its sway.
        let r = 22.0 + spread * 3.2;
        out.push(Rect::new(
            (xs[0].min(xs[1]) - r) as i32,
            (ys[0].min(ys[1]) - r) as i32,
            (xs[0].max(xs[1]) + r) as i32,
            (ys[0].max(ys[1]) + r) as i32,
        ));
    }
    for &(a, b, _) in &fx.drops {
        let (ax, ay) = ground(c, a.0, a.1);
        let (bx, by) = ground(c, b.0, b.1);
        let top = 35.0 * crate::worldscale::PX_PER_M + 30.0;
        out.push(Rect::new((ax.min(bx) - 30.0) as i32, (ay.min(by) - top) as i32, (ax.max(bx) + 30.0) as i32, (ay.max(by) + 30.0) as i32));
    }
    for u in &fx.units {
        let (gx, gy) = ground(c, u.x, u.y);
        match u.kind {
            U_BOMBER => {
                let s = bomber_sprite();
                let lift = u.alt * crate::worldscale::PX_PER_M;
                let ay = gy - lift;
                out.push(Rect::new((gx - s.w as f32 - 4.0) as i32, (ay - s.h as f32 - 4.0) as i32, (gx + s.w as f32 + 4.0) as i32, (ay + s.h as f32 + 4.0) as i32));
                out.push(Rect::new((gx - s.w as f32 * 0.5) as i32, (gy - 6.0) as i32, (gx + s.w as f32 * 0.5) as i32, (gy + 6.0) as i32));
            }
            U_ENGINE => {
                let (tx, ty) = ground(c, u.target.0 as f32 + 0.5, u.target.1 as f32 + 0.5);
                out.push(Rect::new((gx.min(tx) - 30.0) as i32, (gy.min(ty) - 40.0) as i32, (gx.max(tx) + 30.0) as i32, (gy.max(ty) + 20.0) as i32));
            }
            _ => {
                let (tx, ty) = ground(c, u.target.0 as f32 + 0.5, u.target.1 as f32 + 0.5);
                let reach = if u.working { 1.0 } else { 0.0 };
                let x0 = gx.min(tx * reach + gx * (1.0 - reach)) - 16.0;
                let x1 = gx.max(tx * reach + gx * (1.0 - reach)) + 16.0;
                let y0 = (gy - 24.0).min(gy - 24.0 - reach * 60.0);
                let y1 = gy.max(ty * reach) + 8.0;
                out.push(Rect::new(x0 as i32, y0 as i32, x1 as i32, y1 as i32));
            }
        }
    }
    let full = Rect::new(0, 0, c.w, c.h);
    let out: Vec<Rect> = out.into_iter().map(|r| r.intersect(&full)).filter(|r| !r.is_empty()).collect();
    crate::scene::merge_rects(out, 0)
}

/// How long a drop takes to reach the ground (s).
pub const DROP_FALL: f32 = 1.4;
