//! B243 (D196): a themed world's mood and motion.
//!
//! * **Grade:** the theme's colour multiply on the frame's ambient, mixed from
//!   the day grade to the night grade by the window glow (a warm, soft kingdom;
//!   a smoggy day and a magenta-teal night in the megacity).
//! * **Motion,** drawn per frame into the composite (like the wind farm's
//!   rotors), each through the static depth plane so a building in front hides
//!   it: the windmills' sails turning, soft lights drifting round the great tree
//!   and the stone ring at night, and flying cars on sky lanes over the
//!   megacity. Only their own rectangles are repainted ([`Live::tick`]).
//!
//! The set pieces themselves are kit sprites (`buildkit::setpiece`).

use map::{Theme, TileMap};

use crate::city::CityObj;
use crate::framebuffer::{Framebuffer, Rect};
use crate::iso::Camera;
use crate::palette::{self, Color};

/// What the scene needs to know of a themed world.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ThemeLook {
    pub theme: Theme,
    /// Windmills: footprint origin tile and ground level (the sails turn).
    pub mills: Vec<(i32, i32, u8)>,
    /// Places soft lights drift round at night: tile centre, ground level,
    /// height of the cloud of lights above the ground (px) and its radius (px).
    pub glows: Vec<(f32, f32, u8, f32, f32)>,
    /// Round 2 (D212): soft halos of light at night, which carry a themed
    /// night at phone size (the lit keep, the great tree, the market's
    /// lanterns, the gate torches, the megacity's plazas): tile centre, ground
    /// level, height above the ground (px), radius (px), colour, strength.
    pub halos: Vec<Halo>,
    /// Round 2: hologram figures, animated per frame over their pylons: the
    /// pylon's tile centre, ground level, seed.
    pub holos: Vec<(f32, f32, u8, u32)>,
    /// Round 2: neon billboards whose faces animate: the board's tile origin
    /// (`buildkit::setpiece::billboard_at`'s offset), ground level, seed.
    pub boards: Vec<(f32, f32, u8, u32)>,
    /// Stage 4 (brass city): clock towers whose hands and belfry gear turn:
    /// the shaft's tile centre, ground level, the shaft's top (px).
    pub clocks: Vec<(f32, f32, u8, f32)>,
    /// Stage 4: airships moored at mast heads: the head's tile centre,
    /// ground level, height (px), seed. They swing and bob.
    pub moored: Vec<(f32, f32, u8, f32, u32)>,
    /// Stage 4: smoke rising from a spot: tile centre, ground level, height
    /// (px), seed, kind (0 coal smoke from a chimney, 1 a fire's thin smoke).
    pub puffs: Vec<(f32, f32, u8, f32, u32, u8)>,
}

/// A soft light in the air at night (see [`ThemeLook::halos`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Halo {
    pub x: f32,
    pub y: f32,
    pub level: u8,
    pub z: f32,
    pub r: f32,
    pub c: Color,
    pub k: f32,
}

pub fn halo_rect(cam: &Camera, h: &Halo) -> Rect {
    let p = cam.project(h.x, h.y, crate::iso::level_px(h.level as f32) + h.z as i32);
    let (rx, ry) = (h.r as i32 + 1, (h.r * 0.62) as i32 + 1);
    Rect::new(p.0 as i32 - rx, p.1 as i32 - ry, p.0 as i32 + rx + 1, p.1 as i32 + ry + 1)
}

/// Add a halo's light to the frame (inside the frame's clip only): a soft
/// falloff, squashed to the iso ellipse, scaled by how dark it is. The light
/// adds to what is there, so a dark street takes a warm pool and a lit
/// window is left alone.
pub fn draw_halo(fb: &mut Framebuffer, cam: &Camera, h: &Halo, night: f32) {
    draw_halo_behind(fb, cam, h, night, None);
}

/// As [`draw_halo`], lighting only what stands at or behind `key` in the
/// static depth plane (a street lamp's pool of light never lands on the
/// face of a house in front of it).
pub fn draw_halo_behind(fb: &mut Framebuffer, cam: &Camera, h: &Halo, night: f32, depth: Option<(&[u16], u16)>) {
    if night < 0.35 {
        return;
    }
    let k = h.k * ((night - 0.35) / 0.4).clamp(0.0, 1.0);
    let p = cam.project(h.x, h.y, crate::iso::level_px(h.level as f32) + h.z as i32);
    let r = halo_rect(cam, h).intersect(&fb.clip());
    if r.x1 <= r.x0 || r.y1 <= r.y0 {
        return;
    }
    let (cr, cg, cb) = (palette::r(h.c) as f32, palette::g(h.c) as f32, palette::b(h.c) as f32);
    let inv_rx = 1.0 / h.r.max(1.0);
    let inv_ry = 1.0 / (h.r * 0.62).max(1.0);
    for y in r.y0..r.y1 {
        let dy = (y as f32 - p.1) * inv_ry;
        for x in r.x0..r.x1 {
            let dx = (x as f32 - p.0) * inv_rx;
            let d2 = dx * dx + dy * dy;
            if d2 >= 1.0 {
                continue;
            }
            // (1 - d^2)^3 is close to (1 - d)^2 near the rim and needs no root.
            let e = 1.0 - d2;
            let f = e * e * e * k * 0.7;
            let i = fb.index(x, y);
            if let Some((d, key)) = depth {
                if d.get(i).is_some_and(|&v| v > key) {
                    continue;
                }
            }
            let c = fb.at(i);
            let add = |v: u8, a: f32| (v as f32 + a * f).min(255.0) as u8;
            let n = palette::rgb(add(palette::r(c), cr), add(palette::g(c), cg), add(palette::b(c), cb));
            fb.set_at(i, (c & 0xFF00_0000) | (n & 0x00FF_FFFF));
        }
    }
}

/// The theme's ambient multiply for an ambient and a window glow (0 day, 1
/// night).
pub fn grade(theme: Theme, ambient: [f32; 3], glow: f32) -> [f32; 3] {
    if !theme.is_themed() {
        return ambient;
    }
    let k = theme.kit();
    let g = glow.clamp(0.0, 1.0);
    let mut out = ambient;
    for i in 0..3 {
        let m = k.grade_day[i] + (k.grade_night[i] - k.grade_day[i]) * g;
        out[i] = (ambient[i] * m).clamp(0.0, 1.6);
    }
    out
}

/// One sky lane over the megacity: a straight run along a tile axis.
#[derive(Clone, Debug, PartialEq)]
pub struct Lane {
    /// Start and end in tile space.
    pub a: (f32, f32),
    pub b: (f32, f32),
    /// Height above the ground in px.
    pub z: f32,
    /// Tiles per second (signed: the direction along a..b).
    pub speed: f32,
    pub cars: u8,
    pub seed: u32,
    /// Stage 4: airships, not flying cars.
    pub ship: bool,
}

/// A flyer's place at one moment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Flyer {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    /// +1 along +x, -1 along -x, +2 along +y, -2 along -y.
    pub dir: i8,
    pub body: Color,
    /// Stage 4: an airship (drawn by [`draw_airship`]).
    pub ship: bool,
}

/// The sky lanes over a town: three along x and two along y through its
/// middle, at three heights (the tallest blocks stand above the low lanes and
/// hide them, as they would).
pub fn lanes(map: &TileMap, city: &[CityObj], seed: u64) -> Vec<Lane> {
    let lots: Vec<&CityObj> = city.iter().filter(|o| o.kind != crate::city::ObjKind::SetPiece).collect();
    if lots.len() < 8 {
        return Vec::new();
    }
    let n = lots.len() as f32;
    let cx = lots.iter().map(|o| o.x as f32 + o.w as f32 * 0.5).sum::<f32>() / n;
    let cy = lots.iter().map(|o| o.y as f32 + o.h as f32 * 0.5).sum::<f32>() / n;
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for o in &lots {
        x0 = x0.min(o.x as f32);
        y0 = y0.min(o.y as f32);
        x1 = x1.max((o.x + o.w) as f32);
        y1 = y1.max((o.y + o.h) as f32);
    }
    let pad = 6.0;
    let (x0, y0) = ((x0 - pad).max(1.0), (y0 - pad).max(1.0));
    let (x1, y1) = ((x1 + pad).min(map.w as f32 - 2.0), (y1 + pad).min(map.h as f32 - 2.0));
    let heights = [110.0f32, 160.0, 220.0];
    let mut out = Vec::new();
    // Round 2: three lanes of two true-scale flyers (each repaint is ~6k px).
    for (i, off) in [-6.0f32, 6.0].iter().enumerate() {
        let y = (cy + off).clamp(y0, y1);
        out.push(Lane {
            a: (x0, y),
            b: (x1, y),
            z: heights[i % 3],
            speed: if i % 2 == 0 { 2.6 } else { -3.2 },
            cars: 2,
            seed: (seed as u32).wrapping_add(i as u32 * 7919),
            ship: false,
        });
    }
    for (i, off) in [0.0f32].iter().enumerate() {
        let x = (cx + off).clamp(x0, x1);
        out.push(Lane {
            a: (x, y0),
            b: (x, y1),
            z: heights[(i + 1) % 3] + 20.0,
            speed: if i % 2 == 0 { -2.8 } else { 3.0 },
            cars: 2,
            seed: (seed as u32).wrapping_add(100 + i as u32 * 7919),
            ship: false,
        });
    }
    out
}

const BODIES: [Color; 5] = [
    palette::rgb(0xc8, 0x3a, 0x4a),
    palette::rgb(0xd8, 0xd4, 0xcc),
    palette::rgb(0x2e, 0x30, 0x3a),
    palette::rgb(0xd8, 0xa8, 0x2a),
    palette::rgb(0x3a, 0x6a, 0x9a),
];

/// Stage 4: an airship's doped canvas: cream, buff, oxblood, sage.
const SHIP_CANVAS: [Color; 4] = [
    palette::rgb(0xc8, 0xb8, 0x98),
    palette::rgb(0xb0, 0x98, 0x70),
    palette::rgb(0x8a, 0x4a, 0x3a),
    palette::rgb(0x8a, 0x9a, 0x7a),
];

/// Stage 4: the brass city's airship routes: two long, high, slow lanes
/// across the town (one along each axis), one ship each, above every roof
/// and the clock tower. A ship crosses the town in about four minutes.
pub fn ship_lanes(map: &TileMap, city: &[CityObj], seed: u64) -> Vec<Lane> {
    let mut out = lanes(map, city, seed);
    out.truncate(3);
    for (i, l) in out.iter_mut().enumerate() {
        l.ship = true;
        l.cars = 1;
        l.z = [420.0, 520.0, 470.0][i % 3];
        l.speed = l.speed.signum() * 0.22;
    }
    // Two ships aloft (the third lane rests: one ship is at the mast).
    out.truncate(2);
    out
}

/// Every flyer and airship this moment: the lanes' and the moored ships
/// (which swing a little about the mast head and bob).
pub fn all_flyers(look: &ThemeLook, lanes: &[Lane], t: f32) -> Vec<Flyer> {
    let mut out = flyers(lanes, t);
    for &(x, y, _level, z, seed) in &look.moored {
        let sw = (t * 0.05 + seed as f32).sin() * 0.25;
        let bob = (t * 0.35 + seed as f32 * 0.7).sin() * 3.0;
        // The ship lies downwind of the head: its middle half its length
        // back along -x, its nose at the mast.
        out.push(Flyer { x: x - 2.6, y: y + sw, z: z - 18.0 + bob, dir: 1, body: palette::rgb(0xc8, 0xb8, 0x98), ship: true });
    }
    out
}

/// Where every flyer is at time `t` (seconds).
pub fn flyers(lanes: &[Lane], t: f32) -> Vec<Flyer> {
    let mut out = Vec::new();
    for l in lanes {
        let len = ((l.b.0 - l.a.0).abs() + (l.b.1 - l.a.1).abs()).max(1.0);
        let along_x = (l.b.0 - l.a.0).abs() > (l.b.1 - l.a.1).abs();
        for k in 0..l.cars {
            // Evenly spaced with a little jitter, wrapping round the lane.
            let jit = ((l.seed.wrapping_mul(2654435761).wrapping_add(k as u32 * 40503)) % 100) as f32 / 100.0;
            let s = ((k as f32 + jit * 0.5) / l.cars as f32 * len + t * l.speed).rem_euclid(len);
            let f = s / len;
            let (x, y) = (l.a.0 + (l.b.0 - l.a.0) * f, l.a.1 + (l.b.1 - l.a.1) * f);
            let dir = match (along_x, l.speed > 0.0) {
                (true, true) => 1,
                (true, false) => -1,
                (false, true) => 2,
                (false, false) => -2,
            };
            let body = if l.ship {
                SHIP_CANVAS[((l.seed as usize) + k as usize) % SHIP_CANVAS.len()]
            } else {
                BODIES[((l.seed as usize) + k as usize * 3) % BODIES.len()]
            };
            out.push(Flyer { x, y, z: l.z + (jit - 0.5) * 8.0, dir, body, ship: l.ship });
        }
    }
    out
}

fn ground(map: &TileMap, x: f32, y: f32) -> i32 {
    crate::iso::level_px(map.surface_level_at(x, y))
}

/// Round 2 (D212): a flyer at true scale: a 5 m car is ~50 px long on the
/// 64 px tile (stage 1 drew 13 px, which vanished at phone size).
const FLY_K: f32 = 3.4;

/// The screen box a flyer paints (its body, its lights and its trail).
pub fn flyer_rect(cam: &Camera, map: &TileMap, f: &Flyer) -> Rect {
    let p = cam.project(f.x, f.y, ground(map, f.x, f.y) + f.z as i32);
    if f.ship {
        let (rx, ry) = ((SHIP_L * 0.5 * 0.9) as i32 + 8, (SHIP_L * 0.5 * 0.45 + SHIP_R) as i32 + 26);
        return Rect::new(p.0 as i32 - rx, p.1 as i32 - ry, p.0 as i32 + rx + 1, p.1 as i32 + ry + 1);
    }
    // The body and lamps (~24 px either side), the trail behind and the beam
    // ahead (~26 px more along the travel axis), the underglow below.
    let (rx, ry) = ((7.0 * FLY_K) as i32 + 20, (3.0 * FLY_K) as i32 + 12);
    Rect::new(p.0 as i32 - rx, p.1 as i32 - ry, p.0 as i32 + rx + 1, p.1 as i32 + ry)
}

/// Put a pixel unless the static layer has something in front of `key` there.
fn put_behind(fb: &mut Framebuffer, depth: &[u16], key: u16, x: i32, y: i32, c: Color) {
    if x < 0 || y < 0 || x as usize >= fb.w || y as usize >= fb.h {
        return;
    }
    let i = y as usize * fb.w + x as usize;
    if depth.get(i).is_some_and(|&d| d > key) {
        return;
    }
    fb.put(x, y, c);
}

fn blend_behind(fb: &mut Framebuffer, depth: &[u16], key: u16, x: i32, y: i32, c: Color, a: f32) {
    if x < 0 || y < 0 || x as usize >= fb.w || y as usize >= fb.h {
        return;
    }
    let i = y as usize * fb.w + x as usize;
    if depth.get(i).is_some_and(|&d| d > key) {
        return;
    }
    fb.put_blended(x, y, c, a);
}

/// A flyer: a low wedge body with a glass canopy and side fins, white head
/// lamps and red tail lamps, a cyan underglow and, after dusk, a light trail
/// streaming behind it (what carries a sky lane at phone size). The body
/// takes the ambient; the lights do not.
pub fn draw_flyer(fb: &mut Framebuffer, cam: &Camera, map: &TileMap, f: &Flyer, depth: &[u16], tint: [f32; 3], night: f32) {
    if f.ship {
        draw_airship(fb, cam, map, f, depth, tint, night);
        return;
    }
    let p = cam.project(f.x, f.y, ground(map, f.x, f.y) + f.z as i32);
    let (px, py) = (p.0, p.1);
    let key = crate::actors::actor_key(f.x as i32, f.y as i32) + 1;
    let tintc = |c: Color| {
        palette::rgb(
            (palette::r(c) as f32 * tint[0]).min(255.0) as u8,
            (palette::g(c) as f32 * tint[1]).min(255.0) as u8,
            (palette::b(c) as f32 * tint[2]).min(255.0) as u8,
        )
    };
    // Screen direction of travel (2:1 iso): +x runs down-right, +y down-left.
    let (ax, ay): (f32, f32) = match f.dir {
        1 => (0.894, 0.447),
        -1 => (-0.894, -0.447),
        2 => (-0.894, 0.447),
        _ => (0.894, -0.447),
    };
    let k = FLY_K;
    let len = 7.0 * k;
    let at = |t: f32, z: f32| (px + ax * t, py + ay * t - z);
    // The trail, behind the body (drawn first).
    if night > 0.3 {
        for i in 0..18 {
            let t = -len - i as f32;
            let a = 0.6 * (1.0 - i as f32 / 18.0);
            for (dz, c) in [(1.0f32, palette::rgb(0xff, 0x30, 0x50)), (-1.0, palette::rgb(0x30, 0xd8, 0xff))] {
                let (x, y) = at(t, dz * 2.0);
                blend_behind(fb, depth, key, x.round() as i32, y.round() as i32, c, a);
            }
        }
    }
    let body = tintc(f.body);
    let dark = tintc(palette::shade(f.body, 0.62));
    let lit = tintc(palette::shade(f.body, 1.15));
    // The body: a wedge, thick at the back, thin at the nose.
    let steps = (2.0 * len) as i32;
    for i in 0..=steps {
        let t = -len + i as f32;
        let f01 = i as f32 / steps as f32;
        let hgt = (1.0 - f01 * 0.55) * 3.0 * k;
        let mut z = 0.0;
        while z <= hgt {
            let c = if z > hgt - 2.0 { lit } else if z < 2.5 { dark } else { body };
            let (x, y) = at(t, z);
            put_behind(fb, depth, key, x.round() as i32, y.round() as i32, c);
            z += 0.8;
        }
    }
    // The canopy, on the front half.
    let glass = tintc(palette::rgb(0x5a, 0x9a, 0xc8));
    for i in 0..(len * 0.7) as i32 {
        let t = -len * 0.1 + i as f32;
        for dz in 0..(k * 1.4) as i32 {
            let z = (1.0 - (t + len) / (2.0 * len) * 0.55) * 3.0 * k + dz as f32 - 1.0;
            let (x, y) = at(t, z);
            put_behind(fb, depth, key, x.round() as i32, y.round() as i32, if dz == 0 { palette::shade(glass, 1.2) } else { glass });
        }
    }
    // Lamps: a head lamp pair at the nose, tail lamps across the back.
    for dz in 0..3 {
        let (x, y) = at(len, 2.0 + dz as f32);
        put_behind(fb, depth, key, x.round() as i32, y.round() as i32, palette::rgb(0xff, 0xf6, 0xe0));
        let (x, y) = at(-len, 3.0 + dz as f32 * 2.0);
        put_behind(fb, depth, key, x.round() as i32, y.round() as i32, palette::rgb(0xff, 0x30, 0x40));
        put_behind(fb, depth, key, x.round() as i32 + 1, y.round() as i32, palette::rgb(0xff, 0x30, 0x40));
    }
    if night > 0.3 {
        let under = palette::rgb(0x30, 0xf0, 0xff);
        for i in 0..=(steps - 6) {
            let t = -len + 3.0 + i as f32;
            for dz in [-1.0f32, -2.0] {
                let (x, y) = at(t, dz);
                blend_behind(fb, depth, key, x.round() as i32, y.round() as i32, under, if dz < -1.5 { 0.45 } else { 0.95 });
            }
        }
        // A beam ahead of the nose.
        for i in 1..12 {
            let (x, y) = at(len + i as f32, 2.0);
            blend_behind(fb, depth, key, x.round() as i32, y.round() as i32, palette::rgb(0xff, 0xf0, 0xd0), 0.5 * (1.0 - i as f32 / 12.0));
        }
    }
}

/// The sails' hub of a windmill whose footprint starts at `(x, y)` (the
/// sprite's cap, `buildkit::setpiece::windmill`).
fn hub(cam: &Camera, map: &TileMap, x: i32, y: i32, level: u8) -> (f32, f32) {
    let _ = map;
    let z = crate::iso::level_px(level as f32) + (10.0 * 10.29 + 6.0) as i32;
    cam.project(x as f32 + 0.62, y as f32 + 0.78, z)
}

const SAIL_LEN: f32 = 44.0;

pub fn sail_rect(cam: &Camera, map: &TileMap, x: i32, y: i32, level: u8) -> Rect {
    let (hx, hy) = hub(cam, map, x, y, level);
    let r = SAIL_LEN as i32 + 8;
    Rect::new(hx as i32 - r, hy as i32 - r, hx as i32 + r + 1, hy as i32 + r + 1)
}

/// The sail angle at `t`, in steps (a sail turns about once in 9 s; 24 steps a
/// turn keeps the repaint to ~2.7 Hz per mill).
pub fn sail_step(t: f32, seed: i32) -> i32 {
    ((t / 9.0 * 24.0) as i32 + seed * 5).rem_euclid(24)
}

/// Four lattice sails round the hub, turning; drawn through the depth plane.
#[allow(clippy::too_many_arguments)]
pub fn draw_sails(fb: &mut Framebuffer, cam: &Camera, map: &TileMap, x: i32, y: i32, level: u8, step: i32, depth: &[u16], tint: [f32; 3]) {
    let (hx, hy) = hub(cam, map, x, y, level);
    // The sails stand in front of the mill's cap, a diagonal past its tile.
    let key = crate::actors::static_key(x + y + 2, true) + 1;
    let tintc = |c: Color| {
        palette::rgb(
            (palette::r(c) as f32 * tint[0]).min(255.0) as u8,
            (palette::g(c) as f32 * tint[1]).min(255.0) as u8,
            (palette::b(c) as f32 * tint[2]).min(255.0) as u8,
        )
    };
    let _ = &tintc;
    // The sails are lit like the static layer round them: by the ambient,
    // and darker still at night (the layer's night multiply).
    let night = (tint[0] + tint[1] + tint[2]) / 3.0;
    let k = if night < 0.6 { 0.45 } else { 1.0 };
    let g = |c: Color| palette::shade(palette::mix(c, palette::rgb(0x50, 0x5a, 0x78), if k < 1.0 { 0.5 } else { 0.0 }), k);
    let frame = g(palette::rgb(0x7a, 0x5a, 0x3a));
    let cloth = g(palette::rgb(0xe8, 0xe0, 0xcc));
    let a0 = step as f32 / 24.0 * std::f32::consts::FRAC_PI_2 * 4.0;
    for k in 0..4 {
        let a = a0 + k as f32 * std::f32::consts::FRAC_PI_2;
        // The sail plane faces front-left: x is foreshortened.
        let (ca, sa) = (a.cos() * 0.86, a.sin());
        let (nx, ny) = (-sa * 0.86, a.cos());
        for i in 6..SAIL_LEN as i32 {
            let t = i as f32;
            let (sx, sy) = (hx + ca * t, hy + sa * t);
            for w in 1..7 {
                let (cx, cy) = (sx + nx * w as f32 * 0.9, sy + ny * w as f32 * 0.9);
                let lattice = i % 6 == 0 || w == 6;
                put_behind(fb, depth, key, cx.round() as i32, cy.round() as i32, if lattice { frame } else { cloth });
            }
            put_behind(fb, depth, key, sx.round() as i32, sy.round() as i32, frame);
        }
    }
    put_behind(fb, depth, key, hx as i32, hy as i32, palette::rgb(0x2e, 0x2c, 0x2a));
}

pub fn glow_rect(cam: &Camera, map: &TileMap, g: &(f32, f32, u8, f32, f32)) -> Rect {
    let _ = map;
    let p = cam.project(g.0, g.1, crate::iso::level_px(g.2 as f32) + g.3 as i32);
    let r = g.4 as i32 + 3;
    Rect::new(p.0 as i32 - r, p.1 as i32 - r, p.0 as i32 + r + 1, p.1 as i32 + r + 1)
}

/// Soft lights drifting round a spot at night: a dozen motes, each on its own
/// slow loop, pulsing. Written over everything near them (they float in front
/// of the crown they belong to); 1 px each, 2 px when bright.
pub fn draw_glows(fb: &mut Framebuffer, cam: &Camera, g: &(f32, f32, u8, f32, f32), t: f32, night: f32) {
    if night < 0.4 {
        return;
    }
    let p = cam.project(g.0, g.1, crate::iso::level_px(g.2 as f32) + g.3 as i32);
    let seed = (g.0 * 131.0 + g.1 * 17.0) as u32;
    for k in 0..14u32 {
        let h = seed.wrapping_mul(2654435761).wrapping_add(k.wrapping_mul(40503));
        let ph = (h % 1000) as f32 / 1000.0 * std::f32::consts::TAU;
        let sp = 0.12 + (h >> 10) as f32 % 100.0 / 100.0 * 0.18;
        let rad = g.4 * (0.35 + ((h >> 4) % 60) as f32 / 100.0);
        let a = ph + t * sp;
        let x = p.0 + a.cos() * rad;
        let y = p.1 + (a * 1.3).sin() * rad * 0.55 + (t * 0.4 + ph).sin() * 3.0;
        let pulse = ((t * 1.7 + ph).sin() * 0.5 + 0.5) > 0.35;
        let c = if k % 4 == 0 { palette::rgb(0xff, 0xd8, 0x8a) } else { palette::rgb(0xa8, 0xf4, 0xe4) };
        fb.put(x as i32, y as i32, c);
        if pulse {
            fb.put(x as i32 + 1, y as i32, palette::shade(c, 0.8));
        }
    }
}

const PX_M: f32 = 10.29;
/// The hologram's emitter height (a 22 m pylon) and the figure's size.
const HOLO_Z: f32 = 22.0 * PX_M;
/// Sign animation steps per second (a step repaints the sign's rectangle).
pub const SIGN_STEPS: f32 = 8.0;

pub fn holo_rect(cam: &Camera, h: &(f32, f32, u8, u32)) -> Rect {
    let p = cam.project(h.0, h.1, crate::iso::level_px(h.2 as f32) + HOLO_Z as i32);
    Rect::new(p.0 as i32 - 40, p.1 as i32 - 70, p.0 as i32 + 41, p.1 as i32 + 2)
}

/// A hologram figure over its pylon, animated: a fish that swims round
/// (body flexing, tail beating) or a diamond that turns, in scan lines that
/// crawl upward and flicker now and then. Light, not paint: written over
/// the frame through the depth plane.
pub fn draw_holo(fb: &mut Framebuffer, cam: &Camera, depth: &[u16], h: &(f32, f32, u8, u32), t: f32, night: f32) {
    let p = cam.project(h.0, h.1, crate::iso::level_px(h.2 as f32) + HOLO_Z as i32);
    let key = crate::actors::static_key(h.0 as i32 + h.1 as i32 + 1, true) + 1;
    let step = (t * SIGN_STEPS).floor() / SIGN_STEPS;
    let pink = h.3 % 2 == 1;
    let c = if pink { palette::rgb(0xff, 0x5a, 0xc8) } else { palette::rgb(0x5f, 0xf0, 0xff) };
    let c = if night > 0.3 { c } else { palette::mix(c, palette::rgb(0xd0, 0xe8, 0xf0), 0.5) };
    // A flicker: one step in ~24 drops every other line.
    let flick = ((step * 7.3 + h.3 as f32).sin() * 43758.5).fract().abs() < 0.05;
    let scroll = (step * SIGN_STEPS) as i32;
    let (fx, fy) = (p.0, p.1 - 36.0);
    let fish = (h.3 >> 1) % 2 == 0;
    let ang = step * 0.8;
    for dy in -26i32..=26 {
        if (dy + scroll).rem_euclid(2) == 1 || (flick && dy.rem_euclid(4) == 0) {
            continue;
        }
        if fish {
            if dy.abs() > 14 {
                continue;
            }
            // The fish swims round: its length shrinks as it turns side-on.
            let face = ang.cos();
            let half = ((1.0 - (dy as f32 / 14.0).powi(2)).max(0.0).sqrt() * 22.0 * face.abs().max(0.25)) as i32;
            let flex = ((step * 4.0 + dy as f32 * 0.2).sin() * 2.0) as i32;
            for dx in -half..=half {
                let edge = dx.abs() == half || (dx + dy + scroll).rem_euclid(7) == 0;
                if edge {
                    put_behind(fb, depth, key, (fx as i32) + dx + flex, (fy as i32) + dy, c);
                }
            }
            if dy.abs() <= 10 {
                let beat = ((step * 6.0).sin() * 3.0) as i32;
                let dirx = if face >= 0.0 { 1 } else { -1 };
                let tx = fx as i32 + dirx * (half + (10 - dy.abs()) / 2) + flex;
                for k in 0..4 {
                    put_behind(fb, depth, key, tx + dirx * k, fy as i32 + dy + beat * k / 3, c);
                }
            }
        } else {
            // A diamond turning about its upright axis.
            let w = ang.cos().abs().max(0.12);
            let half = ((26 - dy.abs()) as f32 * w) as i32;
            for dx in -half..=half {
                let edge = dx.abs() == half || dx == 0 || (dy + scroll).rem_euclid(9) == 0;
                if edge {
                    put_behind(fb, depth, key, fx as i32 + dx, fy as i32 + dy, c);
                }
            }
        }
    }
}

/// The board face's corners: the slab along `v = 0.55` from `u = -0.3` to
/// `1.3`, from 0.62 of 15 m to 15 m (`buildkit::setpiece::billboard_at`).
fn board_geom(cam: &Camera, b: &(f32, f32, u8, u32)) -> ((f32, f32), (f32, f32), f32, f32) {
    let h = 15.0 * PX_M;
    let z = crate::iso::level_px(b.2 as f32) as f32;
    let a = cam.project(b.0 - 0.3, b.1 + 0.55, 0);
    let e = cam.project(b.0 + 1.3, b.1 + 0.55, 0);
    ((a.0, a.1 - z), (e.0, e.1 - z), h * 0.62, h)
}

pub fn board_rect(cam: &Camera, b: &(f32, f32, u8, u32)) -> Rect {
    let (a, e, _, z1) = board_geom(cam, b);
    Rect::new(a.0 as i32 - 1, (a.1.min(e.1) - z1) as i32 - 2, e.0 as i32 + 2, a.1.max(e.1) as i32 + 2)
}

/// A neon billboard's face, animated: glyph rows (abstract 3x5 cells, never
/// letters) scroll up the board, a ring pulses on its left third, and the
/// colours swap every few seconds. Inside the frame the static sprite drew.
pub fn draw_board(fb: &mut Framebuffer, cam: &Camera, depth: &[u16], b: &(f32, f32, u8, u32), t: f32, night: f32) {
    let (a, e, z0, z1) = board_geom(cam, b);
    let key = crate::actors::static_key(b.0 as i32 + b.1 as i32 + 1, true) + 1;
    let step = (t * SIGN_STEPS).floor() as i64;
    let neon = [palette::rgb(0xff, 0x3a, 0xb4), palette::rgb(0x30, 0xf0, 0xff), palette::rgb(0x9c, 0xff, 0x3a), palette::rgb(0xff, 0xb0, 0x2e), palette::rgb(0xb0, 0x5c, 0xff)];
    let phase = (step / 40) as usize + b.3 as usize;
    let (ca, cb) = (neon[phase % 5], neon[(phase + 2) % 5]);
    let dim = |c: Color| if night > 0.3 { c } else { palette::shade(c, 0.8) };
    let width = (e.0 - a.0) as i32;
    let tall = (z1 - z0) as i32;
    let scroll = step as i32;
    let pulse = ((step % 16) as i32 - 8).abs();
    for col in 2..width - 2 {
        let gy = a.1 + (e.1 - a.1) * col as f32 / width.max(1) as f32;
        for zz in 2..tall - 2 {
            let x = a.0 as i32 + col;
            let y = (gy - z0 - zz as f32) as i32;
            let (rx, rz) = (col - width / 6, zz - tall / 2);
            let d = rx * rx + rz * rz * 2;
            let r = (tall / 3 - 2 + pulse / 3).max(2).pow(2);
            if d <= r && d >= r - tall {
                put_behind(fb, depth, key, x, y, dim(ca));
                continue;
            }
            if col > width / 3 + 2 && col < width - 4 && zz > 3 && zz < tall - 3 {
                let zs = zz + scroll;
                let cell = ((col - width / 3) / 4) as u64;
                let row = zs.div_euclid(7) as u64;
                let (gx, gz) = ((col - width / 3) % 4, zs.rem_euclid(7));
                if gx < 3 && gz < 5 {
                    let mut hsh = (b.3 as u64 ^ row.wrapping_mul(0x9E37_79B9)).wrapping_add(cell.wrapping_mul(0xBF58_476D));
                    hsh ^= hsh >> 29;
                    hsh = hsh.wrapping_mul(0x94D0_49BB_1331_11EB);
                    if (hsh >> (gz * 3 + gx)) & 1 == 1 {
                        put_behind(fb, depth, key, x, y, dim(cb));
                    }
                }
            }
        }
    }
}


// ---------------------------------------------------------------------------
// B243 stage 3: the walled city's giants and cannon smoke. The sim hands them
// over as figures (`people::is_theme_actor`); the scene takes them out of the
// people layer (they are far taller than a person) and draws them here,
// through the depth plane, repainting their own boxes.

/// A giant or a puff of smoke this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Actor {
    pub x: f32,
    pub y: f32,
    pub prop: u8,
    pub dir: u8,
    /// Height above the ground, in the people's units (2 px).
    pub lift: u8,
    /// For smoke: the puff's age (0..10).
    pub tone: u8,
}

impl Actor {
    pub fn of(f: &crate::people::Figure) -> Actor {
        Actor { x: f.x, y: f.y, prop: f.prop, dir: f.dir, lift: f.lift, tone: f.tone }
    }

    fn giant(&self) -> bool {
        self.prop != crate::people::PROP_CANNON_SMOKE
    }
}

const GIANT_W: usize = 128;
const GIANT_H: usize = 190;

/// The giant's sprites: walking frames A and B and the blow, facing right
/// and mirrored (six). A hill giant of our own: a hunched boulder of a body
/// under a cap of moss and turf with a bush growing on it, a small head sunk
/// forward with two amber eye slits, long arms ending in rock knuckles,
/// stumpy legs of bark-brown like tree stumps. 16 m tall at the product
/// view (~165 px).
pub fn giant_sprites() -> Vec<crate::framebuffer::Sprite> {
    let mut out = Vec::with_capacity(6);
    for frame in 0..3u8 {
        for mirror in [false, true] {
            out.push(giant_sprite(frame, mirror));
        }
    }
    out
}

/// The giant's eye colour: kept lit at night (the tint is not applied).
const EYE: Color = palette::rgb(0xff, 0xb8, 0x30);

fn giant_sprite(frame: u8, mirror: bool) -> crate::framebuffer::Sprite {
    use crate::framebuffer::Sprite;
    let (w, h) = (GIANT_W as i32, GIANT_H as i32);
    let mut px: Vec<Color> = vec![0; GIANT_W * GIANT_H];
    const BAYER: [f32; 16] = [0.0, 8.0, 2.0, 10.0, 12.0, 4.0, 14.0, 6.0, 3.0, 11.0, 1.0, 9.0, 15.0, 7.0, 13.0, 5.0];
    let mut blob = |px: &mut Vec<Color>, cx: f32, cy: f32, rx: f32, ry: f32, base: Color, grain: u8| {
        for y in (cy - ry).floor() as i32..=(cy + ry).ceil() as i32 {
            for x in (cx - rx).floor() as i32..=(cx + rx).ceil() as i32 {
                if x < 0 || y < 0 || x >= w || y >= h {
                    continue;
                }
                let (dx, dy) = ((x as f32 - cx) / rx, (y as f32 - cy) / ry);
                let d = dx * dx + dy * dy;
                if d > 1.0 {
                    continue;
                }
                let light = (-dx * 0.5 - dy * 0.7) * (1.0 - d * 0.3) - d * 0.3;
                let th = (BAYER[((y.rem_euclid(4)) * 4 + x.rem_euclid(4)) as usize] / 16.0 - 0.5) * 0.45;
                let mut k = if light + th > 0.25 { 1.16 } else if light + th > -0.3 { 1.0 } else { 0.76 };
                // Grain: cracks in stone, furrows in bark, tufts in moss.
                let g = match grain {
                    1 => (x * 7 + y * 3).rem_euclid(23) == 0 || (x * 2 - y * 5).rem_euclid(31) == 0,
                    2 => x.rem_euclid(5) == 0 && (y / 3) % 3 != 0,
                    3 => (x * 5 + y * 11).rem_euclid(13) == 0,
                    _ => false,
                };
                if g {
                    k *= 0.72;
                }
                px[(y * w + x) as usize] = palette::shade(base, k) | 0xFF00_0000;
            }
        }
    };
    let stone = palette::rgb(0x8c, 0x86, 0x7a);
    let stone_d = palette::rgb(0x72, 0x6c, 0x62);
    let bark = palette::rgb(0x6e, 0x52, 0x3c);
    let moss = palette::rgb(0x5e, 0x80, 0x3a);
    let feet = h - 8;
    // Legs: which leads depends on the frame.
    let (back_leg, front_leg) = match frame {
        1 => (70.0f32, 48.0f32),
        _ => (48.0, 70.0),
    };
    // A capsule of blobs from a to b.
    let limb = |px: &mut Vec<Color>, blob: &mut dyn FnMut(&mut Vec<Color>, f32, f32, f32, f32, Color, u8), a: (f32, f32), b: (f32, f32), r0: f32, r1: f32, c: Color, g: u8| {
        let n = 10;
        for i in 0..=n {
            let t = i as f32 / n as f32;
            blob(px, a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t, r0 + (r1 - r0) * t, r0 + (r1 - r0) * t, c, g);
        }
    };
    // The back arm (behind the body), hanging.
    limb(&mut px, &mut blob, (42.0, 90.0), (30.0, 140.0), 10.0, 12.0, palette::shade(stone_d, 0.85), 1);
    blob(&mut px, 30.0, 146.0, 13.0, 11.0, palette::shade(stone_d, 0.85), 1);
    // Back leg, then the body, then the front leg.
    limb(&mut px, &mut blob, (back_leg, 130.0), (back_leg - 2.0, feet as f32 - 6.0), 12.0, 11.0, palette::shade(bark, 0.85), 2);
    blob(&mut px, back_leg, feet as f32 - 2.0, 15.0, 6.0, palette::shade(bark, 0.7), 0);
    blob(&mut px, 60.0, 100.0, 44.0, 42.0, stone, 1);
    // Lichen spots on the stone.
    for k in 0..14 {
        let (lx, ly) = (30 + (k * 37) % 60, 80 + (k * 23) % 44);
        for d in 0..3 {
            let i = ((ly + d / 2) * w + lx + d) as usize;
            if px[i] != 0 {
                px[i] = palette::rgb(0xb4, 0xb8, 0x7a) | 0xFF00_0000;
            }
        }
    }
    limb(&mut px, &mut blob, (front_leg, 132.0), (front_leg + 2.0, feet as f32 - 6.0), 13.0, 12.0, bark, 2);
    blob(&mut px, front_leg + 3.0, feet as f32 - 2.0, 16.0, 6.0, palette::shade(bark, 0.8), 0);
    // The cap of moss and turf over the back and shoulders, a bush on it.
    blob(&mut px, 52.0, 70.0, 42.0, 20.0, moss, 3);
    blob(&mut px, 34.0, 82.0, 18.0, 14.0, palette::shade(moss, 0.9), 3);
    blob(&mut px, 40.0, 50.0, 13.0, 11.0, palette::rgb(0x3e, 0x62, 0x2a), 3);
    blob(&mut px, 50.0, 46.0, 10.0, 9.0, palette::rgb(0x48, 0x6e, 0x30), 3);
    // Grass tufts on the crown.
    for k in 0..9 {
        let x = 22 + k * 7;
        for d in 0..4 {
            let y = 54 + (k % 3) * 2 - d;
            if y >= 0 {
                px[(y * w + x) as usize] = palette::rgb(0x7a, 0xa0, 0x48) | 0xFF00_0000;
            }
        }
    }
    // The head, forward of the shoulders on a short thick neck.
    blob(&mut px, 90.0, 74.0, 12.0, 10.0, stone_d, 1);
    blob(&mut px, 100.0, 66.0, 15.0, 13.0, stone_d, 1);
    // The brow, the eye slits (amber), the mouth.
    for x in 92..114 {
        px[(59 * w + x) as usize] = palette::rgb(0x4a, 0x46, 0x40) | 0xFF00_0000;
    }
    for (ex, ey) in [(100, 63), (108, 63)] {
        for dx in 0..4 {
            px[(ey * w + ex + dx) as usize] = EYE | 0xFF00_0000;
            px[((ey + 1) * w + ex + dx) as usize] = palette::shade(EYE, 0.8) | 0xFF00_0000;
        }
    }
    for x in 98..112 {
        px[(72 * w + x) as usize] = palette::rgb(0x30, 0x2c, 0x28) | 0xFF00_0000;
    }
    // The front arm: hanging to the knuckles, or raised for the blow.
    if frame == 2 {
        limb(&mut px, &mut blob, (78.0, 92.0), (88.0, 50.0), 13.0, 12.0, stone, 1);
        limb(&mut px, &mut blob, (88.0, 50.0), (108.0, 22.0), 12.0, 12.0, stone, 1);
        blob(&mut px, 111.0, 16.0, 15.0, 13.0, stone, 1);
        for k in 0..4 {
            blob(&mut px, 103.0 + k as f32 * 5.0, 6.0, 3.5, 3.0, palette::shade(stone, 1.1), 0);
        }
    } else {
        // From a shoulder at the body's front edge, bent at the elbow, a
        // fist of rock with knuckles by the knee.
        let swing = if frame == 0 { 5.0 } else { -5.0 };
        let elbow = (92.0 + swing * 0.5, 118.0);
        limb(&mut px, &mut blob, (80.0, 96.0), elbow, 13.0, 11.0, stone, 1);
        limb(&mut px, &mut blob, elbow, (98.0 + swing, 146.0), 11.0, 12.0, stone, 1);
        blob(&mut px, 99.0 + swing, 152.0, 15.0, 12.0, stone, 1);
        for k in 0..4 {
            blob(&mut px, 90.0 + swing + k as f32 * 6.0, 160.0, 4.0, 3.5, palette::shade(stone, 1.1), 0);
        }
    }
    // A dark outline round the whole shape.
    let mut edge = Vec::new();
    for y in 0..h {
        for x in 0..w {
            if px[(y * w + x) as usize] != 0 {
                continue;
            }
            let near = [(x, y - 1), (x - 1, y), (x + 1, y), (x, y + 1)];
            if near.iter().any(|&(nx, ny)| nx >= 0 && ny >= 0 && nx < w && ny < h && px[(ny * w + nx) as usize] != 0) {
                edge.push((y * w + x) as usize);
            }
        }
    }
    for i in edge {
        px[i] = palette::rgb(0x26, 0x22, 0x20) | 0xFF00_0000;
    }
    let mut s = Sprite::new(GIANT_W, GIANT_H);
    for y in 0..GIANT_H {
        for x in 0..GIANT_W {
            let c = px[y * GIANT_W + x];
            if c != 0 {
                let sx = if mirror { GIANT_W - 1 - x } else { x };
                s.set(sx, y, c);
            }
        }
    }
    s.ax = GIANT_W as i32 / 2;
    s.ay = feet;
    s
}

/// The screen point of an actor's feet (or the puff's base).
fn actor_at(cam: &Camera, map: &TileMap, a: &Actor) -> (f32, f32) {
    cam.project(a.x, a.y, ground(map, a.x, a.y) + a.lift as i32 * 2)
}

/// The box an actor paints.
pub fn actor_rect(cam: &Camera, map: &TileMap, a: &Actor) -> Rect {
    let (x, y) = actor_at(cam, map, a);
    let (x, y) = (x as i32, y as i32);
    if a.giant() {
        Rect::new(x - GIANT_W as i32 / 2 - 2, y - GIANT_H as i32, x + GIANT_W as i32 / 2 + 2, y + 14)
    } else {
        Rect::new(x - 34, y - 60, x + 34, y + 10)
    }
}

/// Draw one actor: the giant's sprite in the frame's light (its eyes keep
/// their own), or a puff of cannon smoke with a muzzle flash when it is new.
pub fn draw_actor(fb: &mut Framebuffer, cam: &Camera, map: &TileMap, a: &Actor, depth: &[u16], tint: [f32; 3], sprites: &[crate::framebuffer::Sprite]) {
    let (x, y) = actor_at(cam, map, a);
    let key = crate::actors::actor_key(a.x.floor() as i32, a.y.floor() as i32) + 2;
    if a.giant() {
        let frame = match a.prop {
            crate::people::PROP_GIANT_B => 1,
            crate::people::PROP_GIANT_STRIKE => 2,
            _ => 0,
        };
        // Facing: +x and -y face right on screen, +y and -x left.
        let mirror = matches!(a.dir % 4, 1 | 2) as usize;
        let Some(s) = sprites.get(frame * 2 + mirror) else { return };
        let (ox, oy) = (x as i32 - s.ax, y as i32 - s.ay);
        let eye = EYE & 0x00FF_FFFF;
        let eye_d = palette::shade(EYE, 0.8) & 0x00FF_FFFF;
        for sy in 0..s.h {
            for sx in 0..s.w {
                let c = s.px[sy * s.w + sx];
                if c >> 24 == 0 {
                    continue;
                }
                let rgb = c & 0x00FF_FFFF;
                let out = if rgb == eye || rgb == eye_d {
                    rgb
                } else {
                    palette::rgb(
                        (palette::r(c) as f32 * tint[0]).min(255.0) as u8,
                        (palette::g(c) as f32 * tint[1]).min(255.0) as u8,
                        (palette::b(c) as f32 * tint[2]).min(255.0) as u8,
                    )
                };
                put_behind(fb, depth, key, ox + sx as i32, oy + sy as i32, out);
            }
        }
        // Dust round the feet while it walks or strikes.
        let dust = palette::rgb(0xb8, 0xa8, 0x8a);
        for k in 0..10 {
            let dx = (k * 13 % 50) as i32 - 25;
            let dy = (k * 7 % 8) as i32 - 2;
            blend_behind(fb, depth, key, x as i32 + dx, y as i32 + dy, dust, 0.35);
        }
    } else {
        // Smoke: grey-white puffs swelling and thinning with age; a flash
        // at the muzzle in the first moments.
        let age = a.tone.min(10) as f32 / 10.0;
        let r = 14.0 + age * 26.0;
        let alpha = (0.85 - age * 0.6).max(0.15);
        let c = palette::rgb(0xe8, 0xe6, 0xe0);
        for (k, (ox, oy)) in [(0.0f32, 0.0f32), (-0.6, -0.4), (0.5, -0.6), (0.1, -1.1)].iter().enumerate() {
            let (cx, cy) = (x + ox * r, y - 10.0 + oy * r - age * 16.0);
            let rr = r * (0.8 - k as f32 * 0.1);
            let n = rr.ceil() as i32;
            for dy in -n..=n {
                for dx in -n..=n {
                    let d = ((dx * dx + dy * dy) as f32).sqrt() / rr;
                    if d > 1.0 {
                        continue;
                    }
                    let shade = palette::shade(c, (1.0 - (dy as f32 / rr) * 0.15).clamp(0.7, 1.08) * tint[1].clamp(0.35, 1.0));
                    blend_behind(fb, depth, key, (cx + dx as f32) as i32, (cy + dy as f32) as i32, shade, alpha * (1.0 - d * 0.6));
                }
            }
        }
        if a.tone == 0 {
            for dy in -3i32..=3 {
                for dx in -3i32..=3 {
                    if dx * dx + dy * dy <= 9 {
                        put_behind(fb, depth, key, x as i32 + dx, y as i32 - 8 + dy, palette::rgb(0xff, 0xd0, 0x60));
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// B243 stage 4: airships, clock hands and smoke (the brass city), fire smoke
// (the resettled ruins).

/// An airship's envelope length and radius in px: a 30 m ship at the
/// product view's 10.3 px a metre is ~300 px; drawn at 230 x 30 so it reads
/// at phone size (~35 px) without hiding a quarter of the town.
const SHIP_L: f32 = 230.0;
const SHIP_R: f32 = 30.0;

/// An airship: a cigar envelope of doped canvas with panel seams and two
/// brass bands, four tail fins, a timber gondola slung under it with lit
/// windows at night, a propeller turning at the back and red and green
/// running lights. Our own design: no crest, name or marking.
pub fn draw_airship(fb: &mut Framebuffer, cam: &Camera, map: &TileMap, f: &Flyer, depth: &[u16], tint: [f32; 3], night: f32) {
    let p = cam.project(f.x, f.y, ground(map, f.x, f.y) + f.z as i32);
    let key = crate::actors::actor_key(f.x as i32, f.y as i32) + 1;
    let tintc = |c: Color| {
        palette::rgb(
            (palette::r(c) as f32 * tint[0]).min(255.0) as u8,
            (palette::g(c) as f32 * tint[1]).min(255.0) as u8,
            (palette::b(c) as f32 * tint[2]).min(255.0) as u8,
        )
    };
    let (ax, ay): (f32, f32) = match f.dir {
        1 => (0.894, 0.447),
        -1 => (-0.894, -0.447),
        2 => (-0.894, 0.447),
        _ => (0.894, -0.447),
    };
    let half = SHIP_L * 0.5;
    let canvas = tintc(f.body);
    let band = tintc(palette::rgb(0xc0, 0x90, 0x40));
    // Profile: a blunt nose, the widest point a third back, a long taper.
    let rad = |t: f32| -> f32 {
        let s = (t + half) / SHIP_L; // 0 tail .. 1 nose
        let r = if s > 0.7 { (1.0 - ((s - 0.7) / 0.3).powi(2)).max(0.0).sqrt() } else { (s / 0.7).powf(0.55) };
        SHIP_R * r
    };
    let step = 1.0 / ax.abs().max(0.5);
    // Only the columns and rows inside this repaint rectangle (a frame
    // repaints many small rectangles; the ship is ~20k pixels).
    let clip = fb.clip();
    let col_out = |x: f32| (x.round() as i32) < clip.x0 || (x.round() as i32) >= clip.x1;
    let mut t = -half;
    while t <= half {
        let r = rad(t);
        let (cx, cy) = (p.0 + ax * t, p.1 + ay * t);
        if col_out(cx) {
            t += step * 0.9;
            continue;
        }
        let seam = ((t + half) as i32).rem_euclid(19) == 0;
        let banded = ((t / SHIP_L * 4.0).round() * SHIP_L / 4.0 - t).abs() < 1.5 && t.abs() < half * 0.6;
        let ri = r as i32;
        let lo = (-ri).max(clip.y0 - cy.round() as i32 - 1);
        let hi = ri.min(clip.y1 - cy.round() as i32 + 1);
        for dy in lo..=hi {
            // Light from above: the top third bright, the belly dark.
            let v = dy as f32 / r.max(1.0);
            let k = 1.18 - (v + 1.0) * 0.28;
            let c = if banded {
                palette::shade(band, k)
            } else if seam {
                palette::shade(canvas, k * 0.86)
            } else {
                palette::shade(canvas, k)
            };
            put_behind(fb, depth, key, cx.round() as i32, (cy + dy as f32).round() as i32, c);
        }
        t += step * 0.9;
    }
    // Fins: a top and a bottom fin over the last eighth.
    for i in 0..(SHIP_L * 0.14) as i32 {
        let t = -half + 4.0 + i as f32;
        let (cx, cy) = (p.0 + ax * t, p.1 + ay * t);
        if col_out(cx) {
            continue;
        }
        let fh = (SHIP_R * 0.9) * (1.0 - i as f32 / (SHIP_L * 0.14));
        let r = rad(t);
        for d in 0..fh as i32 {
            let c = tintc(palette::rgb(0x8a, 0x3a, 0x2e));
            put_behind(fb, depth, key, cx.round() as i32, (cy - r - d as f32).round() as i32, palette::shade(c, 1.1));
            put_behind(fb, depth, key, cx.round() as i32, (cy + r + d as f32).round() as i32, palette::shade(c, 0.8));
        }
    }
    // The gondola: a timber cabin under the middle, on struts.
    let (g0, g1) = (-SHIP_L * 0.14, SHIP_L * 0.14);
    let gy = SHIP_R + 10.0;
    let wood = tintc(palette::rgb(0x6a, 0x4a, 0x30));
    let mut t = g0;
    while t <= g1 {
        let (cx, cy) = (p.0 + ax * t, p.1 + ay * t);
        if col_out(cx) {
            t += step * 0.9;
            continue;
        }
        let win = ((t - g0) as i32).rem_euclid(9) < 4 && ((t - g0) as i32) > 3 && t < g1 - 4.0;
        for dy in 0..12 {
            let c = if dy == 0 {
                tintc(palette::rgb(0xc0, 0x90, 0x40))
            } else if win && (3..8).contains(&dy) {
                if night > 0.3 { palette::rgb(0xff, 0xd0, 0x80) } else { tintc(palette::rgb(0x3a, 0x40, 0x48)) }
            } else if dy > 9 {
                palette::shade(wood, 0.7)
            } else {
                wood
            };
            put_behind(fb, depth, key, cx.round() as i32, (cy + gy + dy as f32).round() as i32, c);
        }
        if ((t - g0) as i32) % 24 == 0 {
            for d in 0..10 {
                put_behind(fb, depth, key, cx.round() as i32, (cy + SHIP_R - 2.0 + d as f32).round() as i32, tintc(palette::rgb(0x40, 0x38, 0x30)));
            }
        }
        t += step * 0.9;
    }
    // The propeller behind the gondola: a blur disc with a blade, turning.
    let (px, py) = (p.0 + ax * (g0 - 6.0), p.1 + ay * (g0 - 6.0) + gy + 6.0);
    let ang = f.x * 40.0 + f.y * 40.0;
    for i in -8i32..=8 {
        let (bx, by) = (ang.cos() * i as f32 * 0.5, ang.sin() * i as f32);
        put_behind(fb, depth, key, (px + bx).round() as i32, (py + by).round() as i32, tintc(palette::rgb(0x3a, 0x34, 0x2c)));
    }
    // Running lights at the nose (white), port red and starboard green.
    let nose = (p.0 + ax * half, p.1 + ay * half);
    let lamp = |fb: &mut Framebuffer, x: f32, y: f32, c: Color| {
        for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            put_behind(fb, depth, key, x.round() as i32 + dx, y.round() as i32 + dy, c);
        }
    };
    lamp(fb, nose.0, nose.1, palette::rgb(0xff, 0xf4, 0xe0));
    lamp(fb, p.0 + ax * 10.0, p.1 + ay * 10.0 + SHIP_R * 0.6, palette::rgb(0xff, 0x40, 0x30));
    lamp(fb, p.0 - ax * 10.0, p.1 - ay * 10.0 + SHIP_R * 0.6, palette::rgb(0x40, 0xff, 0x70));
    if night > 0.3 {
        for (x, y, c) in [(nose.0, nose.1, palette::rgb(0xff, 0xf0, 0xd0)), (p.0 + ax * (g0 + 10.0), p.1 + ay * (g0 + 10.0) + gy + 6.0, palette::rgb(0xff, 0xc8, 0x70))] {
            for dy in -6i32..=6 {
                for dx in -9i32..=9 {
                    let d = (dx * dx) as f32 / 81.0 + (dy * dy) as f32 / 36.0;
                    if d < 1.0 {
                        blend_behind(fb, depth, key, x as i32 + dx, y as i32 + dy, c, 0.35 * (1.0 - d));
                    }
                }
            }
        }
    }
}

/// The dial centres of a clock tower (left face, right face) and the
/// belfry's gear, on screen.
fn clock_points(cam: &Camera, c: &(f32, f32, u8, f32)) -> [(f32, f32); 3] {
    let base = crate::iso::level_px(c.2 as f32);
    let dz = base + c.3 as i32 - 30;
    let l = cam.project(c.0, c.1 + 0.5, dz);
    let r = cam.project(c.0 + 0.5, c.1, dz);
    let g = cam.project(c.0, c.1 + 0.5, base + c.3 as i32 + 20);
    [l, r, g]
}

pub fn clock_rect(cam: &Camera, c: &(f32, f32, u8, f32)) -> Rect {
    let [l, r, g] = clock_points(cam, c);
    let x0 = l.0.min(r.0).min(g.0) as i32 - 16;
    let x1 = l.0.max(r.0).max(g.0) as i32 + 17;
    let y0 = l.1.min(r.1).min(g.1) as i32 - 16;
    let y1 = l.1.max(r.1).max(g.1) as i32 + 17;
    Rect::new(x0, y0, x1, y1)
}

/// The clock's hands at `hour` (0..24) on both dials, and the belfry's gear
/// turning (a toothed brass wheel seen through the open posts).
pub fn draw_clock(fb: &mut Framebuffer, cam: &Camera, depth: &[u16], c: &(f32, f32, u8, f32), hour: f32, t: f32) {
    let [l, r, g] = clock_points(cam, c);
    let key = crate::actors::static_key(c.0 as i32 + c.1 as i32 + 2, true) + 1;
    let iron = palette::rgb(0x22, 0x22, 0x26);
    let h12 = hour.rem_euclid(12.0);
    let (ha, ma) = (h12 / 12.0 * std::f32::consts::TAU, hour.fract() * std::f32::consts::TAU);
    for (i, &(cx, cy)) in [l, r].iter().enumerate() {
        let (ax, ay) = if i == 0 { (0.894f32, 0.447f32) } else { (-0.894, 0.447) };
        for (a, len) in [(ha, 6.5f32), (ma, 10.5)] {
            let n = (len * 1.4) as i32;
            for k in 0..=n {
                let d = k as f32 / n as f32 * len;
                let (u, v) = (a.sin() * d, a.cos() * d);
                let (x, y) = (cx + u * ax, cy + u * ay - v);
                put_behind(fb, depth, key, x.round() as i32, y.round() as i32, iron);
            }
        }
        put_behind(fb, depth, key, cx.round() as i32, cy.round() as i32, palette::rgb(0xd0, 0xa0, 0x48));
    }
    // The gear: 10 teeth, turning a tooth every two seconds.
    let rot = (t * SIGN_STEPS).floor() / SIGN_STEPS * 0.3;
    let brass = palette::rgb(0xc8, 0x98, 0x40);
    for k in 0..90 {
        let a = k as f32 / 90.0 * std::f32::consts::TAU;
        let tooth = ((a + rot) / std::f32::consts::TAU * 10.0).fract() < 0.45;
        let rr = if tooth { 9.0 } else { 7.0 };
        for d in [rr, rr - 1.0, 3.0] {
            let (u, v) = (a.cos() * d, a.sin() * d);
            put_behind(fb, depth, key, (g.0 + u * 0.894).round() as i32, (g.1 + u * 0.447 - v).round() as i32, if d < 4.0 { palette::shade(brass, 0.7) } else { brass });
        }
    }
}

pub fn puff_rect(cam: &Camera, pf: &(f32, f32, u8, f32, u32, u8)) -> Rect {
    let p = cam.project(pf.0, pf.1, crate::iso::level_px(pf.2 as f32) + pf.3 as i32);
    let (w, h) = if pf.5 == 0 { (60, 120) } else { (26, 60) };
    Rect::new(p.0 as i32 - w / 3, p.1 as i32 - h, p.0 as i32 + w, p.1 as i32 + 4)
}

/// Smoke rising from a chimney head or a fire barrel: soft round puffs born
/// every second or so, growing, drifting downwind (to the right) and
/// thinning as they rise. Coal smoke is grey-brown and thick; a fire's
/// smoke is pale and thin. Blended over the frame through the depth plane.
pub fn draw_puffs(fb: &mut Framebuffer, cam: &Camera, depth: &[u16], pf: &(f32, f32, u8, f32, u32, u8), t: f32, tint: [f32; 3]) {
    let p = cam.project(pf.0, pf.1, crate::iso::level_px(pf.2 as f32) + pf.3 as i32);
    let key = crate::actors::static_key(pf.0 as i32 + pf.1 as i32 + 2, true) + 1;
    let coal = pf.5 == 0;
    let (life, n, rise, drift, r0, r1, a0) = if coal { (9.0f32, 8, 110.0f32, 40.0f32, 4.0f32, 16.0f32, 0.55f32) } else { (6.0, 5, 55.0, 14.0, 2.0, 7.0, 0.3) };
    let base = if coal { palette::rgb(0x6a, 0x64, 0x5e) } else { palette::rgb(0xb8, 0xb4, 0xac) };
    let c = palette::rgb(
        (palette::r(base) as f32 * tint[0].clamp(0.25, 1.2)).min(255.0) as u8,
        (palette::g(base) as f32 * tint[1].clamp(0.25, 1.2)).min(255.0) as u8,
        (palette::b(base) as f32 * tint[2].clamp(0.25, 1.2)).min(255.0) as u8,
    );
    let clip = fb.clip();
    for k in 0..n {
        let age = (t + k as f32 * life / n as f32 + (pf.4 % 97) as f32 * 0.1).rem_euclid(life) / life;
        let (x, y) = (p.0 + age.powf(0.8) * drift + (age * 9.0 + k as f32).sin() * 2.0, p.1 - age * rise);
        let r = r0 + (r1 - r0) * age;
        let a = a0 * (1.0 - age);
        let ri = r.ceil() as i32;
        for dy in -ri..=ri {
            for dx in -ri..=ri {
                let d = ((dx * dx + dy * dy) as f32).sqrt() / r;
                if d >= 1.0 {
                    continue;
                }
                let (px, py) = (x as i32 + dx, (y + dy as f32 * 0.8) as i32);
                if px < clip.x0 || px >= clip.x1 || py < clip.y0 || py >= clip.y1 {
                    continue;
                }
                let shade = if dy < 0 { 1.08 } else { 0.92 };
                blend_behind(fb, depth, key, px, py, palette::shade(c, shade), a * (1.0 - d * d));
            }
        }
    }
}

/// A scene's live theme state: the look, the sky lanes and what was painted
/// last frame (so the next frame repaints only those rectangles).
#[derive(Clone, Debug, Default)]
pub struct Live {
    pub look: ThemeLook,
    pub lanes: Vec<Lane>,
    pub last: Vec<Rect>,
    pub sail_steps: Vec<i32>,
    /// Round 2: the signs' last animation step (a step repaints them).
    pub sign_step: i64,
    /// Round 2: where each flyer was painted last frame.
    pub last_fly: Vec<Rect>,
    /// Stage 3: the giants and the cannon smoke this frame, the boxes they
    /// were painted in, and the giant's sprites (built on its first visit).
    pub actors: Vec<Actor>,
    pub last_actors: Vec<Rect>,
    pub giant: Vec<crate::framebuffer::Sprite>,
}

impl Live {
    pub fn new(look: ThemeLook, map: &TileMap, city: &[CityObj], seed: u64) -> Live {
        let lanes = if look.theme.kit().vehicles == map::theme::VehicleSet::Flyers {
            lanes(map, city, seed)
        } else if look.theme.kit().airships && std::env::var("B243_NO_SHIPS").is_err() {
            ship_lanes(map, city, seed)
        } else {
            Vec::new()
        };
        Live {
            sail_steps: vec![-1; look.mills.len()],
            look,
            lanes,
            last: Vec::new(),
            sign_step: -1,
            last_fly: Vec::new(),
            actors: Vec::new(),
            last_actors: Vec::new(),
            giant: Vec::new(),
        }
    }

    /// The rectangles to repaint this frame: where the movers were and where
    /// they are now. Mills only when their sails have stepped; glows only at
    /// night.
    pub fn tick(&mut self, cam: &Camera, map: &TileMap, t: f32, night: f32) -> Vec<Rect> {
        let mut now: Vec<Rect> = Vec::new();
        let mut out: Vec<Rect> = Vec::new();
        // A flyer moves a few pixels a frame: its old and new boxes overlap,
        // so one box round both is repainted, not two.
        let fly: Vec<Rect> = all_flyers(&self.look, &self.lanes, t).iter().map(|f| flyer_rect(cam, map, f)).collect();
        for (i, r) in fly.iter().enumerate() {
            match self.last_fly.get(i) {
                Some(o) if o.intersects(r) => out.push(Rect::new(o.x0.min(r.x0), o.y0.min(r.y0), o.x1.max(r.x1), o.y1.max(r.y1))),
                Some(o) => {
                    out.push(*o);
                    out.push(*r);
                }
                None => out.push(*r),
            }
        }
        self.last_fly = fly;
        for (i, &(x, y, level)) in self.look.mills.iter().enumerate() {
            let s = sail_step(t, x + y);
            if self.sail_steps.get(i).copied() != Some(s) {
                if let Some(v) = self.sail_steps.get_mut(i) {
                    *v = s;
                }
                out.push(sail_rect(cam, map, x, y, level));
            }
        }
        // The night motes and the signs step 8 times a second: between steps
        // nothing of theirs changes, so nothing is repainted.
        let step = (t * SIGN_STEPS).floor() as i64;
        let stepped = step != self.sign_step;
        if night >= 0.4 && stepped {
            for g in &self.look.glows {
                out.push(glow_rect(cam, map, g));
            }
        }
        if stepped {
            self.sign_step = step;
            for h in &self.look.holos {
                out.push(holo_rect(cam, h));
            }
            for b in &self.look.boards {
                out.push(board_rect(cam, b));
            }
            // Stage 4: the clock's gear and hands, the smoke.
            for c in &self.look.clocks {
                out.push(clock_rect(cam, c));
            }
            for pf in &self.look.puffs {
                out.push(puff_rect(cam, pf));
            }
        }
        out.extend(self.last.iter().copied());
        out.extend(now.iter().copied());
        self.last = now;
        out
    }

    /// Stage 3: this frame's giants and smoke (from the people list). Returns
    /// the boxes to repaint: where they were and where they are now, only
    /// when something changed.
    pub fn set_actors(&mut self, cam: &Camera, map: &TileMap, actors: Vec<Actor>) -> Vec<Rect> {
        if actors == self.actors {
            return Vec::new();
        }
        if self.giant.is_empty() && actors.iter().any(|a| a.giant()) {
            self.giant = giant_sprites();
        }
        let now: Vec<Rect> = actors.iter().map(|a| actor_rect(cam, map, a)).collect();
        let mut out = std::mem::replace(&mut self.last_actors, now.clone());
        out.extend(now);
        self.actors = actors;
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Stage 3: the giant is drawn at true scale (16 m, ~165 px at the
    /// product view's 10.3 px a metre), in three frames each way; the
    /// realm's small props have sprites; the giant and the smoke leave the
    /// people layer for the theme pass.
    #[test]
    fn stage_three_actors_and_props() {
        let g = giant_sprites();
        assert_eq!(g.len(), 6);
        for s in &g {
            let rows: Vec<usize> = (0..s.h).filter(|y| (0..s.w).any(|x| s.px[y * s.w + x] >> 24 != 0)).collect();
            let tall = (*rows.last().unwrap() - rows[0]) as f32;
            assert!((150.0..200.0).contains(&tall), "the giant is {tall} px tall");
        }
        assert_ne!(g[0].px, g[2].px, "the walk frames are the same picture");
        assert_ne!(g[0].px, g[1].px, "the mirror is the same picture");
        use crate::people::*;
        for p in [PROP_CHICKEN, PROP_CHICKEN_PECK, PROP_CRITTER_A, PROP_CRITTER_B, PROP_SPARKLE, PROP_ROD, PROP_SWORD, PROP_STAFF, PROP_PIKE] {
            let s = crate::little_art::prop(p, 0, 0, false).unwrap_or_else(|| panic!("no sprite for prop {p}"));
            assert!(s.px.iter().filter(|c| **c >> 24 != 0).count() > 6, "prop {p} is nearly empty");
        }
        let f = |prop: u8| Figure {
            x: 1.0,
            y: 1.0,
            pose: POSE_OBJECT,
            tone: 0,
            child: false,
            prop,
            dir: 0,
            open: true,
            lift: 0,
            frame: 0,
            gait: Gait::NONE,
        };
        assert!(is_theme_actor(&f(PROP_GIANT_A)) && is_theme_actor(&f(PROP_CANNON_SMOKE)));
        assert!(!is_theme_actor(&f(PROP_CHICKEN)) && !is_theme_actor(&f(PROP_FOX)));
    }

    #[test]
    fn grade_is_identity_for_the_realistic_world() {
        let a = [0.8, 0.7, 0.9];
        assert_eq!(grade(Theme::None, a, 0.5), a);
        let n = grade(Theme::NeonMegacity, [1.0, 1.0, 1.0], 1.0);
        assert!(n[1] < n[0] && n[1] < n[2], "the megacity night is magenta-teal: {n:?}");
        let d = grade(Theme::FantasyKingdom, [1.0, 1.0, 1.0], 0.0);
        assert!(d[0] > d[2], "the kingdom day is warm: {d:?}");
    }

    #[test]
    fn flyers_move_and_wrap_on_their_lanes() {
        let lane = Lane { a: (10.0, 20.0), b: (40.0, 20.0), z: 120.0, speed: 3.0, cars: 4, seed: 9, ship: false };
        let a = flyers(std::slice::from_ref(&lane), 0.0);
        let b = flyers(std::slice::from_ref(&lane), 1.0);
        assert_eq!(a.len(), 4);
        for (p, q) in a.iter().zip(&b) {
            assert!((p.y - 20.0).abs() < 1e-3 && (10.0..=40.0).contains(&p.x));
            let d = (q.x - p.x).rem_euclid(30.0);
            assert!((d - 3.0).abs() < 1e-3, "moved {d}");
        }
        // Smooth (D168): a 30 fps step is a tenth of a tile.
        let c = flyers(std::slice::from_ref(&lane), 1.0 / 30.0);
        assert!((c[0].x - a[0].x).abs() < 0.11);
    }

    /// Stage 4: the brass city's airships: two lanes, one ship each, high
    /// and slow, in canvas tones; a moored ship rides at each mast head and
    /// swings and bobs; a ship drawn into a small clip paints only inside it.
    #[test]
    fn airships_fly_slow_and_high_and_moor_at_the_mast() {
        let map = map::TileMap::fill(60, 60, map::Tile::flat(2), 5);
        // A town of twelve lots in the middle (the lanes cross its extent).
        let city: Vec<CityObj> = (0..12)
            .map(|i| CityObj {
                arch: 0,
                x: 22 + (i % 4) * 4,
                y: 22 + (i / 4) * 4,
                w: 2,
                h: 2,
                level: 2,
                kind: crate::city::ObjKind::House,
                storeys: 2,
                style: 0,
                stage: crate::city::Stage::Finished,
                seed: i as u32,
                front: 1,
                t: 0.0,
                kit: 0,
                wear: Default::default(),
                driveway: 0,
            })
            .collect();
        let lanes = ship_lanes(&map, &city, 7);
        assert_eq!(lanes.len(), 2);
        for l in &lanes {
            assert!(l.ship && l.cars == 1 && l.z >= 400.0 && l.speed.abs() < 0.3, "{l:?}");
        }
        let fl = flyers(&lanes, 10.0);
        assert!(fl.iter().all(|f| f.ship && SHIP_CANVAS.contains(&f.body)));
        let look = ThemeLook { moored: vec![(20.0, 20.0, 0, 300.0, 3)], ..Default::default() };
        let a = all_flyers(&look, &lanes, 0.0);
        let b = all_flyers(&look, &lanes, 4.0);
        assert_eq!(a.len(), 3);
        let (m0, m1) = (a[2], b[2]);
        assert!(m0.ship && (m0.x - 17.4).abs() < 1e-3, "the moored ship lies off the head: {m0:?}");
        assert!((m0.z - m1.z).abs() > 0.1 && (m0.z - 282.0).abs() <= 3.0, "it bobs: {} {}", m0.z, m1.z);
        // Drawn into a 40x40 clip, nothing lands outside it.
        let zz = ground(&map, m0.x, m0.y) + m0.z as i32;
        let p0 = Camera::new(0, 0).project(m0.x, m0.y, zz);
        let cam = Camera::new(320 - p0.0 as i32, 240 - p0.1 as i32);
        let mut fb = Framebuffer::new(640, 480);
        let depth = vec![0u16; 640 * 480];
        let p = cam.project(m0.x, m0.y, zz);
        let clip = Rect::new(p.0 as i32 - 20, p.1 as i32 - 20, p.0 as i32 + 20, p.1 as i32 + 20);
        fb.set_clip(clip);
        draw_airship(&mut fb, &cam, &map, &m0, &depth, [1.0; 3], 0.0);
        fb.set_clip(Rect::new(0, 0, 640, 480));
        let mut inside = 0;
        for y in 0..480i32 {
            for x in 0..640i32 {
                if fb.px()[y as usize * 640 + x as usize] != crate::palette::TRANSPARENT {
                    assert!(x >= clip.x0 && x < clip.x1 && y >= clip.y0 && y < clip.y1, "painted outside the clip at {x},{y}");
                    inside += 1;
                }
            }
        }
        assert!(inside > 200, "only {inside} px inside the clip");
    }
}

#[cfg(test)]
mod scene_tests {
    use crate::{Scene, SceneConfig, SceneMode};
    use map::Theme;

    fn scene() -> Scene {
        Scene::new(SceneConfig {
            width: 320,
            height: 200,
            seed: 3,
            mode: SceneMode::Empty,
            cars: 0,
            peds: 0,
            buildings: 0,
            rain: false,
        })
    }

    /// The grade is applied once, and `light_state` hands back the caller's
    /// own ambient, so a read-modify-write never grades twice.
    #[test]
    fn grade_round_trips_without_grading_twice() {
        let mut s = scene();
        s.set_theme(super::ThemeLook { theme: Theme::NeonMegacity, ..Default::default() });
        let mut ls = s.light_state();
        ls.ambient = [0.5, 0.5, 0.5];
        ls.glow = 1.0;
        s.set_light_state(ls);
        let back = s.light_state();
        assert_eq!(back.ambient, [0.5, 0.5, 0.5]);
        s.set_light_state(back);
        assert_eq!(s.light_state().ambient, [0.5, 0.5, 0.5]);
        // Going back to realistic un-grades.
        s.set_theme(super::ThemeLook::default());
        assert_eq!(s.theme(), Theme::None);
        assert_eq!(s.light_state().ambient, [0.5, 0.5, 0.5]);
    }

    #[test]
    fn a_realistic_scene_ignores_an_empty_look() {
        let mut s = scene();
        let before = s.light_state();
        s.set_theme(super::ThemeLook::default());
        let after = s.light_state();
        assert_eq!(before.ambient, after.ambient);
        assert_eq!(s.theme(), Theme::None);
        s.theme_tick();
    }
}
