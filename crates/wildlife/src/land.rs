//! B251 stage 4 (D207): land wildlife by biome.
//!
//! The animals of [`crate::beasts`] living on the map: herds that graze and
//! move on, go down to the water at dawn and dusk, rest in the heat and the
//! dark, bring their young in spring, run from people, cars and fire, keep off
//! the busy streets; hunters that stalk and chase (the prey always gets away,
//! or both run off the screen: never a kill); night animals that come out
//! after dark and go to ground at dawn.
//!
//! **The art** is drawn every frame from the species' real measurements, at
//! the true scale (10.3 px/m, a person's ratio, D205 class factor 1.0): a body,
//! a neck and head, four jointed legs, a tail, horns or antlers, the coat's
//! colours and pattern. **The gaits** (walk, trot, gallop, bound, hop) are
//! leg cycles with the real footfall orders and duty factors (T112's rule:
//! a foot on the ground does not move): a stance foot is pinned to the spot
//! where it landed while the body passes over it, because the cycle's rate is
//! set from the body's speed over the ground and the foot's sweep. Graze,
//! drink, rest (lying), alert and flee are poses.
//!
//! **Physics**: an animal stands only on open land (no water, no building, no
//! street, no cliff); every step is checked against the map and the city
//! before it is taken, so nothing walks through a wall or into a river.
//!
//! Fixed pools (no allocation in `update` or `draw`), deterministic in the
//! seed and the input sequence, damage rectangles for the wallpaper.

use crate::beasts::{Beast, Head, Hours, Plan, Role, Spec, Tail};
use crate::species_data::Realm;
use map::rng::Rng;
use map::{Kind, TileMap};
use render::actors::actor_key;
use render::city::CityObj;
use render::framebuffer::{Framebuffer, Rect};
use render::iso::Camera;
use render::palette::{self, rgb, Color};
use std::f32::consts::PI;

/// Animals in the pool.
pub const LAND_POOL: usize = 40;
/// Groups (a herd, a pair, a lone animal).
pub const GROUPS: usize = 10;
/// Threat points (people, fire) the layer is told about per frame.
pub const THREATS: usize = 48;

/// A tile is about 3.5 m across (`worldscale::PX_PER_M_EDGE`).
const TILE_M: f32 = 3.5;

/// Round 5: the "in front of the feet" painter rule ([`Paint::in_front`]) is
/// on; the shot tool turns it off once to count the faults it removes.
pub static FRONT_RULE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
/// Round 6: monkeys in a crown drawn among the leaves (off: over them, for
/// the before/after frames).
pub static LEAF_RULE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

fn px_per_m() -> f32 {
    if render::worldscale::is_real() {
        render::worldscale::PX_PER_M
    } else {
        // The old art's people are about half the product view's.
        render::worldscale::PX_PER_M * 0.5
    }
}

// --- the art -------------------------------------------------------------------

/// What an animal is doing with its body this frame.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Pose {
    Stand,
    Graze,
    Drink,
    Alert,
    /// Lying down (a hopper or a monkey sits).
    Lie,
    /// A hunter's crouch.
    Stalk,
    /// Round 5: a monkey on a tree trunk, climbing (the point is on the
    /// trunk, raised by the climb).
    Climb,
}

/// The leg cycle.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Gait {
    Still,
    Walk,
    Trot,
    /// Gallop (rotary), a bound (rabbits, squirrels: the hind feet together)
    /// or a hop (kangaroos), by body plan.
    Run,
}

/// Everything the painter needs for one animal.
#[derive(Clone, Copy, Debug)]
pub struct Look {
    pub kind: Beast,
    /// Ground point on screen (between the feet).
    pub x: f32,
    pub y: f32,
    /// +1 facing screen right, -1 left.
    pub face: f32,
    pub gait: Gait,
    /// Leg cycle phase 0..1.
    pub phase: f32,
    /// The ground's slope along the walk on screen (dy per dx of travel):
    /// a stance foot ahead sits that much lower or higher.
    pub tilt: f32,
    pub pose: Pose,
    /// A young one (spring): smaller, rounder, no horns.
    pub young: bool,
    /// Males carry the antlers (and the lion's mane).
    pub male: bool,
    /// Seconds, for the ears, the tail and the trunk.
    pub t: f32,
    /// The world's light (multiplies every colour).
    pub tint: [f32; 3],
    /// Round 5: moonlight, 0..1 (the moon's height and phase; 0 by day or
    /// with the moon down).
    pub moon: f32,
    /// Round 6: up a tree (a monkey): no shadow on the ground under it.
    pub aloft: bool,
    /// Round 7: rain-soaked coat, 0..1 (darker, clumped hair, a wet sheen
    /// along the back).
    pub wet: f32,
    /// Round 7: snow settled on the back, 0..1 (a white line along the top
    /// of the body, patchy at first, two pixels deep when thick).
    pub snow: f32,
}

struct Paint<'a> {
    fb: &'a mut Framebuffer,
    depth: Option<&'a [u16]>,
    key: u16,
    ax: f32,
    ay: f32,
    face: f32,
    bb: Rect,
    /// The row just under the feet, and the depth key there under the
    /// animal's own ground point (what it stands on).
    foot_row: i32,
    foot_key: u16,
    /// Round 5: the light on this animal (per channel, the frame's ambient
    /// and whatever light the ground under it is catching).
    light: [f32; 3],
    /// Night, 0..1, and the strength of the rim of sky/moon light along the
    /// top of the back.
    night: f32,
    rim: f32,
    /// The topmost painted row per column (for the rim), x - ax + 128.
    tops: [i16; 256],
    t: f32,
    aloft: bool,
    /// Round 7: rain and snow on the coat (see [`Look`]).
    wet: f32,
    snow: f32,
}

impl Paint<'_> {
    /// Round 5: a lot's own pieces (park trees, kit sprites, walls) carry the
    /// lot's key, which can be lower than an animal's tile key when the piece
    /// spills past its columns. A building-keyed pixel whose object runs on
    /// down past the animal's feet in that column stands in front of it,
    /// unless it is the very thing the animal stands on (a rock shelf).
    #[inline]
    fn in_front(&self, d: &[u16], x: i32, k: u16) -> bool {
        if k == 0 || k % 2 == 1 || k == self.foot_key || self.foot_row >= self.fb.h as i32 || !FRONT_RULE.load(std::sync::atomic::Ordering::Relaxed) {
            return false;
        }
        d.get(self.foot_row as usize * self.fb.w + x as usize).is_some_and(|f| *f == k)
    }

    #[inline]
    fn put(&mut self, lx: f32, ly: f32, c: Color) {
        let x = (self.ax + self.face * lx).floor() as i32;
        let y = (self.ay + ly).floor() as i32;
        let clip = self.fb.clip();
        if x < clip.x0 || x >= clip.x1 || y < clip.y0 || y >= clip.y1 {
            return;
        }
        if let Some(d) = self.depth {
            let i = y as usize * self.fb.w + x as usize;
            if d.get(i).is_some_and(|k| *k > self.key || self.in_front(d, x, *k)) {
                return;
            }
        }
        let mut l = self.light;
        if self.wet > 0.01 {
            // Round 7: wet hair is darker (the water fills the gaps between
            // the hairs, so less light scatters back) and lies in clumps.
            let clump = 1.0 - 0.1 * self.wet * hash(x >> 1, y, 0x7b);
            let d = (1.0 - 0.3 * self.wet) * clump;
            l = [l[0] * d, l[1] * d, l[2] * d];
        }
        let k = |v: u8, t: f32| (v as f32 * t).clamp(0.0, 255.0) as u8;
        let c = rgb(k(palette::r(c), l[0]), k(palette::g(c), l[1]), k(palette::b(c), l[2]));
        self.fb.put(x, y, c);
        self.grow(x, y);
        let col = x - self.ax as i32 + 128;
        if (0..256).contains(&col) {
            let t = &mut self.tops[col as usize];
            if (*t as i32) > y {
                *t = y as i16;
            }
        }
    }

    /// An eye: dark by day; at night, in an animal whose eyes shine (a
    /// tapetum: cats, dogs, deer, rabbits...), a bright pin of reflected light
    /// that blinks now and then.
    fn eye(&mut self, lx: f32, ly: f32, dark: Color, shine: Option<Color>) {
        match shine {
            Some(c) if self.night > 0.45 && hash((self.t * 0.8) as i32, self.ax as i32, 0x91) > 0.12 => {
                let x = (self.ax + self.face * lx).floor() as i32;
                let y = (self.ay + ly).floor() as i32;
                let clip = self.fb.clip();
                if x < clip.x0 || x >= clip.x1 || y < clip.y0 || y >= clip.y1 {
                    return;
                }
                if let Some(d) = self.depth {
                    let i = y as usize * self.fb.w + x as usize;
                    if d.get(i).is_some_and(|k| *k > self.key || self.in_front(d, x, *k)) {
                        return;
                    }
                }
                // Not lit by the frame: it is the light coming back.
                self.fb.put(x, y, c);
                self.grow(x, y);
            }
            _ => self.put(lx, ly, dark),
        }
    }

    /// Round 7: rain and snow on the back, along the top edge of the
    /// silhouette (only where the back runs level, so not on antler tines,
    /// ears or a raised tail): a soaked coat catches the sky in a thin wet
    /// sheen; snow settles in a white line, patchy when light, two pixels
    /// deep when thick.
    fn weather_coat(&mut self) {
        if self.wet <= 0.01 && self.snow <= 0.01 {
            return;
        }
        let l = self.light;
        let lit = |c: Color| {
            let k = |v: u8, t: f32| (v as f32 * t).clamp(0.0, 255.0) as u8;
            rgb(k(palette::r(c), l[0]), k(palette::g(c), l[1]), k(palette::b(c), l[2]))
        };
        let sheen = lit(rgb(0xd8, 0xe0, 0xea));
        let (snow_top, snow_side) = (lit(rgb(0xf4, 0xf7, 0xfb)), lit(rgb(0xd6, 0xde, 0xec)));
        let none = i16::MAX;
        for col in 1..255usize {
            let y = self.tops[col];
            if y == none {
                continue;
            }
            let (a, b) = (self.tops[col - 1], self.tops[col + 1]);
            if a == none || b == none || (a - y).abs() > 1 || (b - y).abs() > 1 {
                continue;
            }
            let x = self.ax as i32 + col as i32 - 128;
            let y = y as i32;
            if x < 0 || x as usize >= self.fb.w || y < 0 || y as usize + 2 >= self.fb.h {
                continue;
            }
            if self.snow > 0.01 {
                // Patchy at first (a column holds snow by its hash), whole
                // when thick; deeper in the middle of a long level run.
                let hold = hash(x >> 1, 0, 0x7c);
                if hold < self.snow * 1.25 {
                    self.fb.put(x, y, snow_top);
                    let flat = (self.tops[col.saturating_sub(2)] - self.tops[col]).abs() <= 1 && (self.tops[(col + 2).min(255)] - self.tops[col]).abs() <= 1;
                    if self.snow > 0.45 && flat && hash(x, 1, 0x7d) < self.snow {
                        // Settled on top of the back: the line stands a pixel
                        // proud of the coat, and its underside is in shade.
                        let hid = self.depth.is_some_and(|d| d.get((y - 1) as usize * self.fb.w + x as usize).is_some_and(|k| *k > self.key || self.in_front(d, x, *k)));
                        if !hid {
                            self.fb.put(x, y - 1, snow_top);
                            self.grow(x, y - 1);
                        }
                        self.fb.put(x, y, snow_side);
                    }
                    continue;
                }
            }
            if self.wet > 0.01 && hash(x, y, 0x7e) > 0.35 {
                self.fb.put_blended(x, y, sheen, 0.32 * self.wet);
            }
        }
    }

    /// The rim: sky and moonlight along the top edge of the animal's
    /// silhouette (the top two pixels of each column), cool and soft.
    fn rim_light(&mut self) {
        if self.rim <= 0.01 {
            return;
        }
        let rim = rgb(0xc4, 0xd2, 0xf0);
        for col in 0..256 {
            let y = self.tops[col] as i32;
            if y == i16::MAX as i32 {
                continue;
            }
            let x = self.ax as i32 + col as i32 - 128;
            for (k, a) in [(0, 1.0f32), (1, 0.45)] {
                let yy = y + k;
                if yy < self.fb.h as i32 && x >= 0 && (x as usize) < self.fb.w {
                    // Only where the animal itself was painted.
                    if k == 1 && self.tops[col] as i32 > yy {
                        continue;
                    }
                    self.fb.put_blended(x, yy, rim, (self.rim * a).min(0.7));
                }
            }
        }
    }

    #[inline]
    fn grow(&mut self, x: i32, y: i32) {
        if self.bb.is_empty() {
            self.bb = Rect::new(x, y, x + 1, y + 1);
        } else {
            self.bb = self.bb.union(&Rect::new(x, y, x + 1, y + 1));
        }
    }

    /// A soft shadow on the ground (no tint: it darkens what is there).
    fn shadow(&mut self, cx: f32, cy: f32, rx: f32, ry: f32) {
        if self.aloft {
            return;
        }
        let clip = self.fb.clip();
        let (x0, x1) = ((self.ax + cx - rx).floor() as i32, (self.ax + cx + rx).ceil() as i32);
        let (y0, y1) = ((self.ay + cy - ry).floor() as i32, (self.ay + cy + ry).ceil() as i32);
        for y in y0.max(clip.y0)..y1.min(clip.y1) {
            for x in x0.max(clip.x0)..x1.min(clip.x1) {
                let dx = (x as f32 + 0.5 - self.ax - cx) / rx;
                let dy = (y as f32 + 0.5 - self.ay - cy) / ry;
                if dx * dx + dy * dy > 1.0 {
                    continue;
                }
                if let Some(d) = self.depth {
                    let i = y as usize * self.fb.w + x as usize;
                    if d.get(i).is_some_and(|k| *k > self.key || self.in_front(d, x, *k)) {
                        continue;
                    }
                }
                self.fb.put_blended(x, y, rgb(0x10, 0x12, 0x14), 0.22);
                self.grow(x, y);
            }
        }
    }

    /// A filled ellipse in local coordinates (x forward, y down), tilted by
    /// `pitch` (dy per dx), coloured per point by `col(u, v)` with u, v in
    /// -1..1 (v = -1 the top edge).
    fn blob(&mut self, cx: f32, cy: f32, a: f32, b: f32, pitch: f32, col: &dyn Fn(f32, f32) -> Option<Color>) {
        let a = a.max(0.6);
        let b = b.max(0.6);
        let xr = a.ceil() as i32 + 1;
        let yr = (b + a * pitch.abs()).ceil() as i32 + 1;
        for iy in -yr..=yr {
            for ix in -xr..=xr {
                let lx = cx + ix as f32;
                let ly = cy + iy as f32;
                let u = (lx + 0.5 - cx) / a;
                let v = (ly + 0.5 - cy - pitch * (lx - cx)) / b;
                if u * u + v * v > 1.0 {
                    continue;
                }
                if let Some(c) = col(u, v) {
                    self.put(lx, ly, c);
                }
            }
        }
    }

    /// A tapered limb from (x0, y0) width w0 to (x1, y1) width w1.
    fn limb(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, w0: f32, w1: f32, c: Color) {
        let (dx, dy) = (x1 - x0, y1 - y0);
        let n = (dx.abs().max(dy.abs()).ceil() as i32).max(1);
        for i in 0..=n {
            let t = i as f32 / n as f32;
            let (x, y) = (x0 + dx * t, y0 + dy * t);
            let w = w0 + (w1 - w0) * t;
            if w <= 1.2 {
                self.put(x, y, c);
            } else {
                let r = w * 0.5;
                let ri = r.ceil() as i32;
                for oy in -ri..=ri {
                    for ox in -ri..=ri {
                        if (ox * ox + oy * oy) as f32 <= r * r + 0.3 {
                            self.put(x + ox as f32, y + oy as f32, c);
                        }
                    }
                }
            }
        }
    }
}

fn shade(c: Color, k: f32) -> Color {
    palette::shade(c, k)
}

#[inline]
fn hash(a: i32, b: i32, s: u32) -> f32 {
    let mut h = (a as u32).wrapping_mul(0x9E37_79B9) ^ (b as u32).wrapping_mul(0x85EB_CA6B) ^ s.wrapping_mul(0xC2B2_AE35);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    (h & 0xFFFF) as f32 / 65535.0
}

/// Footfall order (phase offset per leg: near hind, near fore, far hind, far
/// fore), duty factor, and the foot's sweep per leg length.
fn gait_cycle(g: Gait, plan: Plan) -> ([f32; 4], f32, f32, f32) {
    match (g, plan) {
        // A lateral-sequence walk: hind, fore of the same side, then the other.
        // Giraffes and camels pace: both legs of a side together.
        (Gait::Walk | Gait::Still, Plan::Giraffe | Plan::Camel) => ([0.0, 0.04, 0.5, 0.54], 0.62, 0.62, 0.22),
        (Gait::Walk | Gait::Still, _) => ([0.0, 0.25, 0.5, 0.75], 0.64, 0.62, 0.22),
        // Bears and elephants amble (a fast walk), never trot.
        (Gait::Trot, Plan::Bear | Plan::Trunk) => ([0.0, 0.25, 0.5, 0.75], 0.5, 0.8, 0.26),
        // A trot: diagonal pairs together.
        (Gait::Trot, _) => ([0.0, 0.5, 0.5, 0.0], 0.42, 0.85, 0.3),
        (Gait::Run, Plan::Bear | Plan::Trunk) => ([0.0, 0.3, 0.55, 0.85], 0.45, 0.95, 0.3),
        // A bound: the hind feet land together, then the fore.
        (Gait::Run, Plan::Bounder | Plan::Ape) => ([0.0, 0.42, 0.04, 0.48], 0.3, 1.2, 0.45),
        // A hop: both hind feet as one (the fore paws are held up).
        (Gait::Run, Plan::Hopper) => ([0.0, 0.0, 0.0, 0.0], 0.32, 1.1, 0.5),
        // A rotary gallop: hind, hind, fore, fore, then a flight.
        (Gait::Run, _) => ([0.0, 0.55, 0.08, 0.64], 0.3, 1.25, 0.42),
    }
}

/// Where a foot is, relative to its rest point: (forward, up) in units of the
/// sweep. In stance it slides back at an even rate (pinned to the ground while
/// the body moves over it); in swing it lifts and swings forward.
fn foot_path(p: f32, duty: f32) -> (f32, f32) {
    if p < duty {
        (0.5 - p / duty, 0.0)
    } else {
        let u = (p - duty) / (1.0 - duty);
        let s = u * u * (3.0 - 2.0 * u);
        (-0.5 + s, (PI * u).sin())
    }
}

/// Two-bone leg: hip to foot with a knee bent toward `bend` (+1 forward,
/// -1 back). Returns the knee.
fn knee(hx: f32, hy: f32, fx: f32, fy: f32, l1: f32, l2: f32, bend: f32) -> (f32, f32) {
    let (dx, dy) = (fx - hx, fy - hy);
    let d = (dx * dx + dy * dy).sqrt().max(0.01);
    let dd = d.min(l1 + l2 - 0.01);
    // Law of cosines: the knee's distance along the hip-foot line and off it.
    let a = (l1 * l1 - l2 * l2 + dd * dd) / (2.0 * dd);
    let h = (l1 * l1 - a * a).max(0.0).sqrt();
    let (ux, uy) = (dx / d, dy / d);
    // Perpendicular, pointing forward (+x) for bend = +1.
    let (px, py) = (-uy, ux);
    let s = if px * bend >= 0.0 { 1.0 } else { -1.0 };
    (hx + ux * a + px * h * s, hy + uy * a + py * h * s)
}

/// Draw one animal. Returns the box it painted.
pub fn draw_beast(fb: &mut Framebuffer, depth: Option<&[u16]>, key: u16, lk: &Look) -> Rect {
    let s = lk.kind.spec();
    let (ax, ay) = (lk.x.round(), lk.y.round());
    let foot_row = ay as i32 + 2;
    let foot_key = match depth {
        Some(d) if foot_row >= 0 && (foot_row as usize) < fb.h && ax >= 0.0 && (ax as usize) < fb.w => d.get(foot_row as usize * fb.w + ax as usize).copied().unwrap_or(0),
        _ => 0,
    };
    // The frame's light, mostly as brightness: a coloured night multiply
    // alone turns a brown fox into a blue one.
    let lum = (lk.tint[0] * 0.3 + lk.tint[1] * 0.59 + lk.tint[2] * 0.11).clamp(0.0, 1.5);
    let mut light = [0.0f32; 3];
    for c in 0..3 {
        light[c] = lum * 0.65 + lk.tint[c] * 0.35;
    }
    let night = ((0.72 - lum) / 0.45).clamp(0.0, 1.0);
    if night > 0.0 {
        // Round 5: the light the ground round the feet is catching (street
        // lamps, lit windows, a fire, the moon): read from the frame itself,
        // so an animal under a lamp is lit like the grass it stands on.
        let reach = (s.len * px_per_m() * 0.5).clamp(4.0, 24.0);
        let (mut sr, mut sg, mut sb, mut n) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        for (dx, dy) in [(-1.0f32, 2.0f32), (-0.5, 3.0), (0.0, 2.0), (0.5, 3.0), (1.0, 2.0), (-0.75, -1.0), (0.75, -1.0), (0.0, 5.0)] {
            let (x, y) = ((ax + dx * reach) as i32, (ay + dy) as i32);
            if x >= 0 && y >= 0 && (x as usize) < fb.w && (y as usize) < fb.h {
                let c = fb.px()[y as usize * fb.w + x as usize];
                sr += palette::r(c) as f32;
                sg += palette::g(c) as f32;
                sb += palette::b(c) as f32;
                n += 1.0;
            }
        }
        if n > 0.0 {
            let (gr, gg, gb) = (sr / n, sg / n, sb / n);
            let glum = (gr * 0.3 + gg * 0.59 + gb * 0.11).max(1.0);
            // Bare ground reflects about a third of the light falling on it.
            let expect = 255.0 * 0.34 * lum.max(0.05);
            let boost = (glum / expect).clamp(1.0, 3.0);
            let lit = ((boost - 1.15) / 1.2).clamp(0.0, 1.0) * 0.5 * night;
            let gcol = [gr / glum, gg / glum, gb / glum];
            for c in 0..3 {
                let chroma = 1.0 + (gcol[c] - 1.0) * lit;
                light[c] *= (1.0 + (boost - 1.0) * night) * chroma;
            }
        }
        // A floor of cool moonlight.
        let moon_col = [0.8f32, 0.88, 1.0];
        for c in 0..3 {
            light[c] += night * lk.moon * 0.08 * moon_col[c];
        }
    }
    let rim = night * (0.12 + 0.28 * lk.moon) * rim_k(s.back);
    let mut p = Paint { fb, depth, key, ax, ay, face: lk.face, bb: Rect::EMPTY, foot_row, foot_key, light, night, rim, tops: [i16::MAX; 256], t: lk.t, aloft: lk.aloft, wet: lk.wet.clamp(0.0, 1.0), snow: lk.snow.clamp(0.0, 1.0) };
    let m = px_per_m() * if lk.young { 0.55 } else { 1.0 };
    match s.plan {
        _ if lk.pose == Pose::Climb => draw_climber(&mut p, s, lk, m),
        Plan::Hopper => draw_hopper(&mut p, s, lk, m),
        Plan::Trunk => draw_elephant(&mut p, s, lk, m),
        Plan::Giraffe => draw_giraffe(&mut p, s, lk, m),
        Plan::Cat => draw_cat(&mut p, s, lk, m),
        Plan::Bear => draw_bear(&mut p, s, lk, m),
        _ => draw_quad(&mut p, s, lk, m),
    }
    p.rim_light();
    p.weather_coat();
    p.bb
}

/// Round 6: the moon rim's strength by coat. A white or pale coat already
/// catches the moonlight over its whole back, so its rim is turned down (to
/// 65% on pure white), or a zebra or a mountain goat reads blue-white.
fn rim_k(back: Color) -> f32 {
    let l = (palette::r(back) as f32 * 0.3 + palette::g(back) as f32 * 0.59 + palette::b(back) as f32 * 0.11) / 255.0;
    1.0 - 0.35 * ((l - 0.55) / 0.4).clamp(0.0, 1.0)
}

/// The colour an animal's eyes shine at night, if they do (a tapetum
/// lucidum). Monkeys and pigs have none; the elephant's is faint.
fn eyeshine(s: &Spec) -> Option<Color> {
    match s.plan {
        Plan::Ape | Plan::Pig | Plan::Trunk => None,
        Plan::Dog | Plan::Cat => Some(rgb(0xd8, 0xff, 0x9c)),
        Plan::Hoof | Plan::Giraffe | Plan::Camel => Some(rgb(0xec, 0xf6, 0xd8)),
        _ => Some(rgb(0xff, 0xd6, 0x8c)),
    }
}

/// Coat colour at a body point (u forward -1..1, v down -1..1).
fn coat(s: &Spec, lk: &Look, u: f32, v: f32, x: f32, y: f32) -> Color {
    use crate::beasts::Coat::*;
    let back = s.back;
    let belly = s.belly;
    let mut c = if v > 0.45 { belly } else if v > 0.2 { palette::mix(back, belly, (v - 0.2) / 0.25) } else { back };
    let xi = x.floor() as i32;
    let yi = y.floor() as i32;
    match s.coat {
        Zebra => {
            // Bold stripes, upright on the body, bending back on the rump.
            let k = (x * 0.9 + if u < -0.4 { (u + 0.4) * 6.0 * v } else { 0.0 }).rem_euclid(3.0);
            if k < 1.3 && v < 0.85 {
                c = s.dark;
            }
        }
        Tiger => {
            let k = (x * 0.75 + (yi as f32) * 0.25).rem_euclid(4.0);
            if k < 1.0 && v < 0.6 && hash(xi / 3, 0, 0x71) > 0.2 {
                c = s.dark;
            }
        }
        Rosettes => {
            if v < 0.6 && hash(xi.div_euclid(2), yi.div_euclid(2), 0x72) > 0.72 {
                c = s.dark;
            }
        }
        Patches => {
            // Giraffe: pale lines between big liver patches.
            let gx = (x / 4.0).floor() as i32;
            let gy = (y / 3.5 + (gx as f32) * 0.37).floor() as i32;
            // (rem_euclid: body coordinates are negative above the feet.)
            let fx = (x / 4.0).rem_euclid(1.0);
            let fy = (y / 3.5 + (gx as f32) * 0.37).rem_euclid(1.0);
            if fx > 0.18 && fy > 0.2 && hash(gx, gy, 0x73) > 0.05 {
                c = palette::mix(s.dark, back, 0.15);
            }
        }
        Spots => {
            if v < 0.3 && v > -0.6 && hash(xi.div_euclid(2), yi.div_euclid(2), 0x74) > 0.8 {
                c = s.light;
            }
        }
        Band => {
            if v > 0.2 && v < 0.42 {
                c = s.dark;
            }
        }
        Rump => {
            if u < -0.7 && v > -0.6 {
                c = s.light;
            }
            if v < -0.85 && u > -0.7 {
                c = shade(back, 0.8);
            }
        }
        Mane | Badger | Mask | Plain => {}
    }
    if lk.young && matches!(s.plan, Plan::Hoof) && s.coat != Zebra && v < 0.3 && v > -0.7 && hash(xi, yi, 0x75) > 0.82 {
        // Fawns are spotted.
        c = s.light;
    }
    shade(c, vol(u, v, x, y))
}

/// Round 5: the light on a rounded body: brightest along the top of the back,
/// falling off down the flank to a dark underside, a little darker toward the
/// chest and the rump, with a grain of hair or skin (two percent).
#[inline]
fn vol(u: f32, v: f32, x: f32, y: f32) -> f32 {
    let top = 1.16 - 0.19 * (v + 1.0);
    let under = if v > 0.55 { 1.0 - (v - 0.55) * 0.35 } else { 1.0 };
    let ends = 1.0 - 0.07 * u.abs().powi(4);
    let grain = 1.0 + (hash(x.floor() as i32, y.floor() as i32, 0x7a) - 0.5) * 0.045;
    top * under * ends * grain
}

/// Quadrupeds (and the monkeys, the giraffe, the camel, the elephant).
fn draw_quad(p: &mut Paint, s: &Spec, lk: &Look, m: f32) {
    let plan = s.plan;
    let lying = lk.pose == Pose::Lie;
    let stalk = lk.pose == Pose::Stalk;
    let sh = s.sh * m;
    let len = s.len * m;
    let dep = (s.depth * m).max(1.6);
    let a = len * 0.5;
    let b = dep * 0.5;
    let leg = (sh - dep * 0.72).max(1.5) * if stalk { 0.8 } else { 1.0 };
    let (offs, duty, sweep_k, lift_k) = gait_cycle(lk.gait, plan);
    // Long-legged runners (giraffe, camel, elephant) swing a shorter arc
    // for their leg's length.
    let long = matches!(plan, Plan::Giraffe | Plan::Camel | Plan::Trunk);
    let sweep = leg * sweep_k * if long { 0.55 } else { 1.0 };
    let lift = leg * lift_k * if long { 0.5 } else { 1.0 };
    let ph = lk.phase;
    // The body's motion through the cycle.
    let (bob, pitch) = match (lk.gait, plan) {
        (Gait::Still, _) => (0.0, 0.0),
        (Gait::Walk, _) => ((ph * 4.0 * PI).cos() * 0.35, 0.0),
        (Gait::Trot, Plan::Bear | Plan::Trunk) => ((ph * 4.0 * PI).cos() * 0.5, 0.0),
        (Gait::Trot, _) => (-(ph * 4.0 * PI).cos().abs() * leg * 0.05, 0.0),
        (Gait::Run, Plan::Bounder | Plan::Ape) => (-(ph * 2.0 * PI).sin().max(0.0) * leg * 0.45, (ph * 2.0 * PI).cos() * 0.18),
        (Gait::Run, Plan::Bear | Plan::Trunk) => ((ph * 4.0 * PI).cos() * 0.8, 0.0),
        (Gait::Run, _) => (-((ph - 0.15) * 2.0 * PI).sin().max(0.0) * leg * 0.12, ((ph + 0.1) * 2.0 * PI).sin() * 0.08),
    };
    // Body centre (local, y up negative).
    let hump = matches!(plan, Plan::Giraffe);
    let by = if lying { -b * 0.95 } else { -(leg + b * 1.05) + bob };
    let bx = 0.0;
    // Hips and shoulders.
    let (hip_x, sho_x) = (bx - a * 0.72, bx + a * 0.66);
    let slope = if hump { -0.28 } else if plan == Plan::Ape { 0.12 } else if plan == Plan::Bear { -0.14 } else { 0.0 };
    let hip_y = by + b * 0.15 + pitch * (hip_x - bx) - slope * a;
    let sho_y = by + b * 0.05 + pitch * (sho_x - bx) + slope * a;
    let leg_back = shade(palette::mix(s.back, s.dark, 0.5), 0.78);
    let leg_near = if matches!(plan, Plan::Hoof | Plan::Giraffe | Plan::Camel) { palette::mix(s.back, s.dark, 0.35) } else { s.back };
    let thick = (dep * if matches!(plan, Plan::Trunk) { 0.36 } else if matches!(plan, Plan::Bear | Plan::Pig) { 0.28 } else { 0.18 }).max(1.0);
    // Ground shadow.
    p.shadow(bx, 0.5, a * 1.05 + 1.0, (dep * 0.22).max(1.2));
    let tilt = lk.tilt.clamp(-0.6, 0.6);
    // Legs: far pair first (darker, a pixel up and back), then the body,
    // then the near pair.
    let leg_px = |i: usize| -> (f32, f32, f32, f32, f32) {
        // (hip x, hip y, foot x, foot y, bend)
        let fore = i % 2 == 1;
        let far = i >= 2;
        let (hx, hy) = if fore { (sho_x, sho_y) } else { (hip_x, hip_y) };
        let (hx, hy) = if far { (hx + 1.0, hy - 1.0) } else { (hx, hy) };
        let rest_x = hx + if fore { 0.5 } else { -0.3 };
        if lying {
            // Folded under: the feet tucked beside the belly.
            let fx = hx + if fore { a * 0.25 } else { -a * 0.05 };
            return (hx, hy, fx, -0.5 - if far { 1.0 } else { 0.0 }, if fore { -1.0 } else { 1.0 });
        }
        let (f, up) = if lk.gait == Gait::Still {
            // Standing square, the feet a little apart.
            (if far { 0.12 } else { -0.12 } * if fore { 1.0 } else { -1.0 }, 0.0)
        } else {
            let pi = (ph + offs[i]).rem_euclid(1.0);
            foot_path(pi, duty)
        };
        let fx = rest_x + f * sweep;
        let fy = -up * lift - f * sweep * tilt - if far { 1.0 } else { 0.0 };
        (hx, hy, fx, fy, if fore { 1.0 } else { -1.0 })
    };
    let l1 = leg * 0.52;
    let l2 = leg * 0.6;
    let draw_leg = |p: &mut Paint, i: usize, col: Color| {
        let (hx, hy, fx, fy, bend) = leg_px(i);
        if lying {
            // Folded under the body: a short stub to the tucked foot.
            p.limb(hx, hy, fx, fy, thick * 1.3, thick, col);
            return;
        }
        // Each leg as long as its own joint is high (a giraffe's hind legs
        // are shorter than its fore).
        let own = (-hy).max(1.0) / (leg + b * 0.9).max(1.0);
        let (kx, ky) = knee(hx, hy, fx, fy, l1 * own, l2 * own, bend);
        p.limb(hx, hy, kx, ky, thick * 1.5, thick, col);
        p.limb(kx, ky, fx, fy, thick, (thick * 0.8).max(1.0), col);
        // Hoof or paw.
        let hoof = if matches!(plan, Plan::Hoof | Plan::Giraffe | Plan::Pig) { shade(s.dark, 0.6) } else { shade(col, 0.8) };
        p.put(fx, fy - 0.5, hoof);
        if thick >= 2.5 {
            p.put(fx + 1.0, fy - 0.5, hoof);
        }
    };
    if !(plan == Plan::Ape && lying) {
        draw_leg(p, 2, leg_back);
        draw_leg(p, 3, leg_back);
    }
    // Tail behind the body.
    draw_tail(p, s, lk, hip_x - a * 0.2, hip_y - b * 0.55, m, by);
    // The body.
    let deep_chest = matches!(plan, Plan::Hoof | Plan::Giraffe | Plan::Camel | Plan::Bear | Plan::Cat | Plan::Dog);
    let body = |u: f32, v: f32| -> Option<Color> {
        // A deeper chest and a tucked belly at the flank.
        if deep_chest && v > 0.55 && u < -0.1 && u > -0.75 && v > 0.55 + (u + 0.1).abs() * 0.6 {
            return None;
        }
        Some(coat(s, lk, u, v, bx + u * a, by + v * b))
    };
    let by_c = by - slope * 0.0;
    p.blob(bx, by_c, a, b, pitch - slope, &body);
    // Round 5: volume. The chest and shoulder mass, the haunch, and the
    // withers of the heavy grazers, each shaded as its own rounded mass so
    // the body is not one flat ellipse.
    if !lying && matches!(plan, Plan::Hoof | Plan::Camel | Plan::Bear | Plan::Pig | Plan::Dog) {
        let (cx, cy) = (sho_x - a * 0.1, sho_y - b * 0.02);
        p.blob(cx, cy, a * 0.34, b * 1.08, 0.0, &|u, v| Some(coat(s, lk, u * 0.4 + 0.5, v, cx + u * a * 0.34, cy + v * b)));
        let (qx, qy) = (hip_x + a * 0.12, hip_y - b * 0.12);
        p.blob(qx, qy, a * 0.32, b * 1.0, 0.0, &|u, v| Some(coat(s, lk, u * 0.4 - 0.5, v, qx + u * a * 0.32, qy + v * b)));
        if plan == Plan::Hoof && s.neck_up < 35.0 {
            let (wx, wy) = (sho_x - a * 0.12, by - b * 0.8);
            p.blob(wx, wy, a * 0.3, b * 0.45, 0.0, &|u, v| Some(coat(s, lk, u, v - 0.5, wx + u * a * 0.3, wy + v * b)));
        }
    }
    // Shoulder hump (bear), camel's hump, the bison-like musk ox mass.
    match plan {
        Plan::Bear => p.blob(sho_x - a * 0.15, by - b * 0.75, a * 0.38, b * 0.45, 0.0, &|u, v| Some(coat(s, lk, u, v - 1.0, sho_x, by - b))),
        Plan::Camel => p.blob(bx - a * 0.05, by - b * 0.95, a * 0.42, b * 0.75, 0.0, &|_, v| Some(if v < -0.5 { shade(s.back, 1.1) } else { s.back })),
        _ => {}
    }
    // Neck and head, and the near legs over the body. A head down at the
    // grass or the water hangs in front of the forelegs: drawn after them.
    let low = matches!(lk.pose, Pose::Graze | Pose::Drink) && plan != Plan::Giraffe;
    if !low {
        draw_head(p, s, lk, m, sho_x, sho_y, a, b, by, leg);
    }
    if !(plan == Plan::Ape && lying) {
        draw_leg(p, 0, leg_near);
        draw_leg(p, 1, leg_near);
    }
    if low {
        draw_head(p, s, lk, m, sho_x, sho_y, a, b, by, leg);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_tail(p: &mut Paint, s: &Spec, lk: &Look, rx: f32, ry: f32, m: f32, by: f32) {
    let tl = (s.tail_len * m * if lk.young { 0.8 } else { 1.0 }).max(0.0);
    if tl < 0.6 {
        return;
    }
    let sw = (lk.t * 2.3 + lk.x * 0.1).sin();
    let run = lk.gait == Gait::Run;
    match s.tail {
        Tail::Thin | Tail::Tuft => {
            let ang = if run { 0.5 } else { 1.35 + sw * 0.12 };
            let (ex, ey) = (rx - ang.cos() * tl, ry + ang.sin() * tl);
            p.limb(rx, ry, ex, ey, 1.0, 1.0, shade(s.back, 0.9));
            if s.tail == Tail::Tuft {
                p.put(ex, ey, s.dark);
                p.put(ex, ey + 1.0, s.dark);
            }
        }
        Tail::Brush => {
            // A fox's brush: thick, held low behind, out level at the run.
            let ang = if run { 0.15 } else { 0.75 + sw * 0.08 };
            let (ex, ey) = (rx - ang.cos() * tl, ry + ang.sin() * tl);
            let w = (tl * 0.3).max(1.5);
            p.limb(rx, ry, ex, ey, w * 0.7, w, s.back);
            if tl > 3.0 {
                p.put(ex, ey, s.light);
            }
        }
        Tail::Flag => {
            // Raised as a white flag when running.
            if run {
                p.limb(rx, ry, rx - tl * 0.3, ry - tl, 1.5, 1.5, s.light);
            } else {
                p.limb(rx, ry, rx - tl * 0.6, ry + tl * 0.6, 1.2, 1.2, s.back);
            }
        }
        Tail::Ringed => {
            let ang: f32 = if run { 0.2 } else { 0.6 };
            let n = tl.ceil() as i32;
            for i in 0..=n {
                let t = i as f32 / n.max(1) as f32;
                let (x, y) = (rx - ang.cos() * tl * t, ry + ang.sin() * tl * t);
                let c = if (i / 2) % 2 == 0 { s.back } else { s.dark };
                p.put(x, y, c);
                p.put(x, y + 1.0, c);
            }
        }
        Tail::Curl => {
            // Up and curling over: a squirrel's plume, a capuchin's question mark.
            let n = (tl * 1.4).ceil() as i32;
            for i in 0..=n {
                let t = i as f32 / n.max(1) as f32;
                let ang = PI * 0.6 + t * PI * 1.1;
                let r = tl * 0.45;
                let (x, y) = (rx - r * 0.3 + ang.cos() * r * 0.8 - t * tl * 0.2, ry - t * tl * 0.9 + ang.sin() * r * 0.3);
                p.put(x, y, s.back);
                if s.plan == crate::beasts::Plan::Bounder {
                    p.put(x - 1.0, y, s.back);
                }
            }
        }
        Tail::Prop => {
            // A kangaroo's tail reaches back to the ground.
            p.limb(rx, ry, rx - tl, -0.5, (tl * 0.18).max(1.5), 1.0, s.back);
        }
        Tail::Stub => {
            p.put(rx - 0.5, ry, shade(s.back, 0.9));
            if tl > 1.5 {
                p.put(rx - 1.5, ry + 0.5, shade(s.back, 0.9));
            }
        }
    }
    let _ = by;
}

#[allow(clippy::too_many_arguments)]
fn draw_head(p: &mut Paint, s: &Spec, lk: &Look, m: f32, sho_x: f32, sho_y: f32, a: f32, b: f32, by: f32, leg: f32) {
    let plan = s.plan;
    let neck = s.neck * m * if lk.young { 1.15 } else { 1.0 };
    let hl = (s.head * m * if lk.young { 1.25 } else { 1.0 }).max(1.5);
    let hh = (s.head_h * m * if lk.young { 1.2 } else { 1.0 }).max(1.2);
    // The neck's root: the top front of the shoulders.
    let (nx, ny) = (sho_x + a * 0.12, sho_y - b * 0.55);
    // Its carriage (degrees above level) by pose.
    let up = match lk.pose {
        Pose::Alert => s.neck_up + 12.0,
        Pose::Stalk => -5.0,
        Pose::Graze | Pose::Drink => {
            if plan == Plan::Giraffe {
                // A giraffe browses up in the trees, and splays to drink.
                if lk.pose == Pose::Drink { -35.0 } else { s.neck_up + 8.0 }
            } else {
                // Down far enough for the muzzle to reach the grass.
                // Forward and down, the face hanging from the end of it.
                let need = (-ny - hh * 0.4 - hl * 0.85) / neck.max(0.5);
                -(need.clamp(-1.0, 1.0).asin().to_degrees()).clamp(20.0, 55.0)
            }
        }
        Pose::Lie => s.neck_up * 0.8,
        Pose::Stand | Pose::Climb => s.neck_up,
    };
    let up = if lk.gait == Gait::Run { (up - 18.0).min(up) } else { up };
    let ang = up.to_radians();
    let (ex, ey) = (nx + ang.cos() * neck, ny - ang.sin() * neck);
    let nw0 = (b * if plan == Plan::Giraffe { 0.55 } else { 1.0 }).max(1.0);
    let nw1 = (hh * 0.8).max(1.0);
    if neck > 0.8 {
        // A neck as a run of discs, coat-coloured, the throat paler.
        let n = (neck.ceil() as i32 + 1).max(2);
        for i in 0..=n {
            let t = i as f32 / n as f32;
            let (x, y) = (nx + (ex - nx) * t, ny + (ey - ny) * t);
            let w = nw0 + (nw1 - nw0) * t;
            let col = |_: f32, v: f32| Some(if v > 0.4 { palette::mix(s.back, s.belly, 0.5) } else { coat(s, lk, 0.5, v * 0.6 - 0.2, x, y) });
            p.blob(x, y, w * 0.5, w * 0.5, 0.0, &col);
        }
        // A lion's mane, a zebra's brush mane.
        if (s.coat == crate::beasts::Coat::Mane && lk.male && !lk.young) || s.coat == crate::beasts::Coat::Zebra {
            let mane = if s.coat == crate::beasts::Coat::Zebra { s.dark } else { palette::mix(s.dark, s.back, 0.35) };
            if s.coat == crate::beasts::Coat::Mane {
                p.blob(ex - 0.5, ey + 0.5, hh * 0.95, hh * 1.1, 0.0, &|_, _| Some(mane));
            } else {
                for i in 0..=((neck * 0.9) as i32) {
                    let t = i as f32 / neck.max(1.0);
                    let (x, y) = (nx + (ex - nx) * t, ny + (ey - ny) * t);
                    p.put(x - 0.5, y - nw0 * 0.5 * (1.0 - t) - nw1 * 0.5 * t, mane);
                }
            }
        }
    }
    // The head: down along the face when grazing, level-ish when up.
    let hang = match lk.pose {
        Pose::Graze | Pose::Drink if plan != Plan::Giraffe || lk.pose == Pose::Drink => (-80f32).to_radians(),
        _ => (up - if matches!(plan, Plan::Hoof | Plan::Giraffe | Plan::Camel) { 75.0 } else { 45.0 }).to_radians(),
    };
    let hang = if matches!(plan, Plan::Pig | Plan::Bear | Plan::Low | Plan::Trunk) && lk.pose != Pose::Graze { (-20f32).to_radians() } else { hang };
    let (hx, hy) = (ex + hang.cos() * hl * 0.45, ey - hang.sin() * hl * 0.45);
    // Drawn as an ellipse along the face's line.
    let (ca, sa) = (hang.cos(), -hang.sin());
    let ha = hl * 0.5;
    let hb = hh * 0.5;
    let xr = ha.max(hb).ceil() as i32 + 1;
    for iy in -xr..=xr {
        for ix in -xr..=xr {
            let (lx, ly) = (hx + ix as f32, hy + iy as f32);
            let (dx, dy) = (lx + 0.5 - hx, ly + 0.5 - hy);
            let along = dx * ca + dy * sa;
            let across = -dx * sa + dy * ca;
            // Tapering to the muzzle.
            let taper = 1.0 - 0.45 * ((along / ha).max(0.0));
            let u = along / ha;
            let v = across / (hb * taper);
            if u * u + v * v > 1.0 {
                continue;
            }
            let mut c = if v > 0.35 { palette::mix(s.back, s.belly, 0.4) } else { s.back };
            if u > 0.7 {
                c = match plan {
                    Plan::Dog | Plan::Cat | Plan::Bounder => palette::mix(s.back, s.light, 0.5),
                    _ => shade(s.back, 0.75),
                };
            }
            if s.coat == crate::beasts::Coat::Badger {
                // White face, a black stripe through each eye.
                c = if v.abs() < 0.35 { s.light } else { s.belly };
            }
            if s.coat == crate::beasts::Coat::Mask && u > -0.3 && u < 0.4 && v < 0.2 {
                c = s.dark;
            }
            if s.coat == crate::beasts::Coat::Zebra && (lx as i32 + ly as i32) % 3 == 0 {
                c = s.dark;
            }
            p.put(lx, ly, c);
        }
    }
    // Eye.
    let (eyx, eyy) = (hx - ca * ha * 0.15 + sa * hb * 0.35, hy - sa * ha * 0.15 - ca * hb * 0.35);
    // Muzzle tip: a dark nose.
    let (mx, my) = (hx + ca * ha * 0.95, hy + sa * ha * 0.95);
    if matches!(plan, Plan::Dog | Plan::Bear | Plan::Pig | Plan::Cat | Plan::Low) {
        p.put(mx, my, rgb(0x14, 0x10, 0x0e));
    }
    // Ears behind the crown.
    let (cx, cy) = (hx - ca * ha * 0.55 - sa * hb * 0.6, hy - sa * ha * 0.55 + ca * hb * -0.6);
    let el = (s.ear * m * if lk.young { 1.3 } else { 1.0 }).max(0.8);
    let flick: f32 = if hash((lk.t * 0.7) as i32, lk.x as i32, 0x31) > 0.9 { 0.4 } else { 0.0 };
    match plan {
        Plan::Trunk => {
            // The big ear flap over the neck, fanning slowly.
            let fan = (lk.t * 0.8 + lk.x * 0.05).sin() * 0.15;
            p.blob(cx - el * 0.2, cy + el * 0.35, el * (0.55 + fan), el * 0.6, 0.0, &|u, _| Some(if u > 0.6 { shade(s.back, 0.85) } else { shade(s.back, 1.04) }));
        }
        Plan::Bounder if s.ear > 0.06 => {
            // Long ears laid back along the neck (up when alert).
            let ea: f32 = if lk.pose == Pose::Alert { 1.7 } else { 2.5 + flick };
            p.limb(cx, cy, cx + ea.cos() * el, cy - ea.sin() * el, 1.4, 1.0, s.back);
            p.put(cx + ea.cos() * el, cy - ea.sin() * el, s.dark);
        }
        Plan::Bear => {
            // Small round ears up on the crown.
            p.blob(cx, cy - 0.5, el.max(1.0), el.max(1.0), 0.0, &|u, _| Some(shade(s.back, if u > 0.0 { 0.95 } else { 0.8 })));
        }
        _ => {
            let ea: f32 = 1.9 + flick;
            let (tx, ty) = (cx + ea.cos() * el, cy - ea.sin() * el);
            p.limb(cx, cy, tx, ty, (el * 0.6).max(1.0), 1.0, shade(s.back, 0.92));
            if matches!(s.plan, Plan::Dog) && el >= 2.0 {
                p.put(tx, ty, s.dark);
            }
        }
    }
    // Horns, antlers, tusks, the trunk.
    let adult = !lk.young;
    let antler = rgb(0x8a, 0x74, 0x5a);
    let (kx, ky) = (cx + 0.5, cy - 0.5);
    let sz = m * 0.1;
    match s.horns {
        Head::Antlers if adult && lk.male => {
            let h = s.sh * m * 0.55;
            p.limb(kx, ky, kx - h * 0.25, ky - h, 1.0, 1.0, antler);
            p.limb(kx - h * 0.12, ky - h * 0.5, kx + h * 0.25, ky - h * 0.7, 1.0, 1.0, antler);
            p.limb(kx - h * 0.2, ky - h * 0.85, kx + h * 0.15, ky - h * 1.05, 1.0, 1.0, antler);
            p.limb(kx + 1.0, ky, kx + h * 0.1, ky - h * 0.9, 1.0, 1.0, shade(antler, 0.8));
        }
        Head::Spikes if adult && lk.male => {
            p.limb(kx, ky, kx, ky - sz * 2.2, 1.0, 1.0, antler);
        }
        Head::Palms if adult && lk.male => {
            let h = s.sh * m * 0.3;
            p.blob(kx - h * 0.2, ky - h * 0.55, h * 0.75, h * 0.32, -0.35, &|_, v| Some(if v < -0.6 { rgb(0xa8, 0x94, 0x78) } else { antler }));
        }
        Head::Caribou if adult => {
            let h = s.sh * m * if lk.male { 0.6 } else { 0.35 };
            p.limb(kx, ky, kx - h * 0.45, ky - h * 0.8, 1.0, 1.0, antler);
            p.limb(kx - h * 0.45, ky - h * 0.8, kx - h * 0.1, ky - h * 1.1, 1.0, 1.0, antler);
            p.limb(kx, ky - 1.0, kx + h * 0.35, ky - h * 0.3, 1.0, 1.0, antler);
        }
        Head::Lyre if adult && (lk.male || s.sci.starts_with("Gazella")) => {
            let h = s.head * m * 1.4;
            p.limb(kx, ky, kx - h * 0.35, ky - h * 0.6, 1.0, 1.0, s.dark);
            p.limb(kx - h * 0.35, ky - h * 0.6, kx - h * 0.15, ky - h, 1.0, 1.0, s.dark);
        }
        Head::Scimitar if adult => {
            let h = s.head * m * if lk.male { 2.2 } else { 0.9 };
            let n = h.ceil() as i32;
            for i in 0..=n {
                let t = i as f32 / n.max(1) as f32;
                let ang = 1.3 + t * 1.6;
                p.put(kx - 0.5 + ang.cos() * h * 0.5 * t * 1.4, ky - ang.sin() * h * 0.7 * t, rgb(0x6a, 0x5e, 0x50));
            }
        }
        Head::Hooks if adult => {
            let h = (s.head * m * 0.6).max(1.5);
            p.limb(kx, ky, kx, ky - h, 1.0, 1.0, rgb(0x20, 0x1c, 0x18));
            p.put(kx - 1.0, ky - h, rgb(0x20, 0x1c, 0x18));
        }
        Head::Cow if adult => {
            let h = (s.head * m * 0.5).max(1.5);
            p.limb(kx, ky, kx + h * 0.2, ky + h * 0.4, 1.4, 1.0, rgb(0x30, 0x2c, 0x28));
            p.limb(kx + h * 0.2, ky + h * 0.4, kx + h * 0.5, ky - h * 0.3, 1.0, 1.0, rgb(0x30, 0x2c, 0x28));
        }
        Head::Prong if adult => {
            let h = (s.head * m * 0.8).max(1.5);
            p.limb(kx, ky, kx, ky - h, 1.0, 1.0, s.dark);
            p.put(kx + 1.0, ky - h * 0.6, s.dark);
        }
        Head::Knobs => {
            p.put(kx, ky - 1.0, s.dark);
            p.put(kx - 1.0, ky - 1.0, s.dark);
        }
        Head::Tusks if adult => {
            if plan == Plan::Trunk {
                // Elephant tusks curve out and up from the lip.
                let (tx, ty) = (hx + ca * ha * 0.6, hy + sa * ha * 0.6 + hb * 0.4);
                let tl = m * 1.2;
                p.limb(tx, ty, tx + tl * 0.7, ty + tl * 0.35, 1.6, 1.0, rgb(0xf0, 0xe8, 0xd4));
                p.put(tx + tl * 0.8, ty + tl * 0.15, rgb(0xf0, 0xe8, 0xd4));
            } else {
                p.put(mx - ca, my - 1.0, rgb(0xf0, 0xea, 0xd8));
            }
        }
        _ => {}
    }
    if plan == Plan::Trunk {
        // The trunk hangs from the face to near the ground, swinging; down to
        // the water when drinking, curled up at the run.
        let base = (hx + ca * ha * 0.85, hy + sa * ha * 0.85);
        let tl = s.sh * m * 0.62;
        let sw = (lk.t * 1.3 + lk.x * 0.03).sin() * 0.18;
        let n = tl.ceil() as i32;
        let curl = if lk.gait == Gait::Run { 0.8 } else { 0.0 };
        for i in 0..=n {
            let t = i as f32 / n.max(1) as f32;
            let ang = -PI * 0.5 + sw * t + (0.25 + curl) * t * t;
            let x = base.0 + ang.cos() * tl * t + t * 1.5;
            let y = base.1 - ang.sin() * tl * t * 0.98;
            let w = 3.0 - 1.8 * t;
            p.limb(x, y, x, y + 1.0, w, w, if t > 0.85 { shade(s.back, 0.8) } else { s.back });
        }
    }
    // The eye last, so the ears and horns of a small head do not cover it.
    if hl >= 3.0 || p.night > 0.45 {
        p.eye(eyx, eyy, rgb(0x10, 0x0c, 0x0a), eyeshine(s));
    }
    let _ = (by, leg);
}

/// Round 5: the elephant, with the volume and the silhouette of the real
/// animal. A high domed shoulder, a dip behind it and a rounded rump; a big
/// domed head carried low; the African ear (taller than the head, a lobe at
/// the bottom) hinged behind the eye and fanning; a ringed trunk to the
/// ground; columnar legs with the knee creases and wrinkles, round feet with
/// toenails; a thin tail with a black tuft. Shaded as a rounded body.
fn draw_elephant(p: &mut Paint, s: &Spec, lk: &Look, m: f32) {
    let sh = s.sh * m;
    let len = s.len * m;
    let lying = lk.pose == Pose::Lie;
    let ph = lk.phase;
    let (offs, duty, sweep_k, lift_k) = gait_cycle(lk.gait, s.plan);
    // The belly clears the ground by about half the shoulder height.
    let belly = sh * 0.5;
    let dome = sh * 0.06;
    let b = (sh - belly - dome) * 0.5;
    let a = len * 0.44;
    let leg = belly + b * 0.35;
    let sweep = leg * sweep_k * 0.5;
    let lift = leg * lift_k * 0.35;
    let bob = match lk.gait {
        Gait::Still => 0.0,
        _ => (ph * 4.0 * PI).cos() * (sh * 0.012).max(0.4),
    };
    let by = if lying { -b * 1.05 } else { -(belly + b) + bob };
    let (hip_x, sho_x) = (-a * 0.62, a * 0.52);
    let hip_y = by;
    let sho_y = by;
    let skin = s.back;
    let far_col = shade(skin, 0.8);
    let thick = (0.62 * m).max(2.0);
    p.shadow(0.0, 0.5, a * 1.15 + 1.0, (b * 0.42).max(1.4));
    // Wrinkled grey skin: the body's light, folds and grain.
    let body_col = |u: f32, v: f32, x: f32, y: f32| -> Color {
        let mut k = vol(u, v, x, y);
        // Folds: behind the shoulder and before the thigh, faint verticals.
        let fold = |c: f32| ((u - c).abs() < 0.035) as i32 as f32;
        if v > -0.7 && v < 0.75 {
            k *= 1.0 - 0.1 * (fold(0.28) + fold(-0.42));
        }
        // Skin creases: a broken pattern of darker lines.
        let xi = x.floor() as i32;
        let yi = y.floor() as i32;
        if v > -0.5 && hash(xi.div_euclid(3), yi, 0x7c) > 0.86 {
            k *= 0.93;
        }
        shade(skin, k)
    };
    let leg_px = |i: usize| -> (f32, f32, f32, f32) {
        let fore = i % 2 == 1;
        let far = i >= 2;
        let hx = if fore { sho_x } else { hip_x } + if far { 1.5 } else { 0.0 };
        let hy = if fore { sho_y } else { hip_y } + b * 0.2 - if far { 1.0 } else { 0.0 };
        let rest_x = hx + if fore { 0.0 } else { 0.4 };
        let (f, up) = if lk.gait == Gait::Still {
            (if far { 0.1 } else { -0.1 } * if fore { 1.0 } else { -1.0 }, 0.0)
        } else {
            foot_path((ph + offs[i]).rem_euclid(1.0), duty)
        };
        let fx = rest_x + f * sweep;
        let fy = -up * lift - if far { 1.0 } else { 0.0 } - f * sweep * lk.tilt.clamp(-0.6, 0.6);
        (hx, hy, fx, fy)
    };
    let draw_leg = |p: &mut Paint, i: usize, col: Color| {
        let fore = i % 2 == 1;
        let (hx, hy, fx, fy) = leg_px(i);
        if lying {
            let kx = hx + if fore { a * 0.3 } else { -a * 0.25 };
            p.limb(hx, hy, kx, -1.0, thick * 1.2, thick, col);
            return;
        }
        // Nearly straight pillars: the knee (the wrist in front) a little
        // over a third of the way up, bending only as the foot swings.
        let total = (fy - hy).abs().max(1.0);
        let (kx, ky) = knee(hx, hy, fx, fy, total * 0.58, total * 0.44, if fore { -1.0 } else { 1.0 });
        let n = ((fy - hy).abs().ceil() as i32).max(1);
        for j in 0..=n {
            let t = j as f32 / n as f32;
            let (x, y, w) = if t < 0.56 {
                let tt = t / 0.56;
                (hx + (kx - hx) * tt, hy + (ky - hy) * tt, thick * (1.35 - 0.3 * tt))
            } else {
                let tt = (t - 0.56) / 0.44;
                (kx + (fx - kx) * tt, ky + (fy - 1.0 - ky) * tt, thick * (1.0 + 0.12 * tt))
            };
            // Wrinkle rings round the leg every three pixels, the knee's crease
            // darker, the leg's back edge in shade.
            let ring = (y.floor() as i32).rem_euclid(4) == 0 && t > 0.45;
            let crease = (t - 0.56).abs() < 0.04;
            let r = w * 0.5;
            let ri = r.ceil() as i32;
            for ox in -ri..=ri {
                if (ox as f32).abs() > r + 0.2 {
                    continue;
                }
                let side = ox as f32 / r.max(1.0);
                let mut k = 1.08 - 0.18 * (side + 1.0) * 0.5 - if side < -0.6 { 0.06 } else { 0.0 };
                if crease {
                    k *= 0.8;
                } else if ring && hash(ox, y as i32, 0x7d) > 0.45 {
                    k *= 0.94;
                }
                p.put(x + ox as f32, y, shade(col, k));
            }
        }
        // The round foot, a touch wider, and its toenails.
        let fw = (thick * 0.68).ceil() as i32;
        for ox in -fw..=fw {
            p.put(fx + ox as f32, fy - 0.5, shade(col, 0.82));
        }
        let nail = rgb(0xc8, 0xc0, 0xb0);
        for ox in [fw - 1, fw - 3] {
            if ox >= -fw {
                p.put(fx + ox as f32, fy - 0.5, nail);
            }
        }
    };
    draw_leg(p, 2, far_col);
    draw_leg(p, 3, far_col);
    // Tail: from the top of the rump down past the hocks, swinging.
    let sw = (lk.t * 1.9 + lk.x * 0.07).sin() * 0.12;
    let (rx, ry) = (hip_x - a * 0.36, by - b * 0.45);
    let tl = s.tail_len * m;
    let (ex, ey) = (rx - (0.12 + sw) * tl, ry + tl);
    p.limb(rx, ry, ex, ey, 1.4, 1.0, shade(skin, 0.86));
    p.put(ex, ey + 1.0, rgb(0x22, 0x20, 0x1e));
    p.put(ex - 1.0, ey + 1.0, rgb(0x22, 0x20, 0x1e));
    p.put(ex, ey + 2.0, rgb(0x22, 0x20, 0x1e));
    // The body: the barrel, the high shoulder and the rounded rump. The back
    // dips between them.
    p.blob(0.0, by, a, b, 0.0, &|u, v| Some(body_col(u, v, u * a, by + v * b)));
    let (shx, shy, sha, shb) = (sho_x - a * 0.1, by - b * 0.05, a * 0.52, b + dome * 0.9);
    p.blob(shx, shy, sha, shb, 0.0, &|u, v| Some(body_col(u * 0.5 + 0.4, v, shx + u * sha, shy + v * shb)));
    let (rpx, rpy, rpa, rpb) = (hip_x + a * 0.08, by - b * 0.02, a * 0.42, b * 1.02 + dome * 0.4);
    p.blob(rpx, rpy, rpa, rpb, 0.0, &|u, v| Some(body_col(u * 0.5 - 0.5, v, rpx + u * rpa, rpy + v * rpb)));
    // The head: domed, carried low in front of the shoulder, the face
    // sloping down into the trunk.
    let low = matches!(lk.pose, Pose::Graze | Pose::Drink);
    let run = lk.gait == Gait::Run;
    let hl = s.head * m;
    let hh = s.head_h * m;
    let (ha, hb) = (hl * 0.72, hh * 0.72);
    let (hx, hy) = (sho_x + a * 0.55, shy - shb + hb * 0.95 + if low { hh * 0.3 } else { 0.0 } - if lk.pose == Pose::Alert { hh * 0.15 } else { 0.0 });
    p.blob(hx, hy, ha, hb, 0.25, &|u, v| Some(body_col(u * 0.6, v, hx + u * ha, hy + v * hb)));
    // The forehead's dome over the eye.
    p.blob(hx + ha * 0.1, hy - hb * 0.45, ha * 0.7, hb * 0.55, 0.0, &|u, v| Some(body_col(u, v - 0.6, hx + u * ha, hy + v * hb)));
    // Trunk: from the face's foot, ringed, tapering, the tip curling; down to
    // the grass or the water when feeding, swinging as it walks, up at a run.
    let base = (hx + ha * 0.7, hy + hb * 0.5);
    let tlen = sh * if low { 0.72 } else { 0.6 };
    let swing = (lk.t * 1.2 + lk.x * 0.03).sin() * 0.14 + if lk.gait != Gait::Still { (ph * 2.0 * PI).sin() * 0.08 } else { 0.0 };
    let n = (tlen * 1.3).ceil() as i32;
    let mut prev = base;
    for i in 0..=n {
        let t = i as f32 / n as f32;
        let ang = if run {
            // Curled up and forward at the run.
            -PI * 0.5 + t * PI * 1.25
        } else if low {
            -PI * 0.5 + 0.25 + t * t * 0.9 * if lk.pose == Pose::Drink { 0.4 } else { 1.0 }
        } else {
            -PI * 0.5 + 0.12 + swing * t + t.powi(4) * 1.6
        };
        let step = tlen / n as f32;
        let (x, y) = (prev.0 + ang.cos() * step, prev.1 - ang.sin() * step);
        let y = y.min(-0.5);
        let w = (thick * 0.95) * (1.0 - 0.6 * t) + 1.0;
        let ring = i % 2 == 0 && t > 0.08 && t < 0.92;
        let r = w * 0.5;
        let ri = r.ceil() as i32;
        for ox in -ri..=ri {
            if (ox as f32).abs() > r + 0.2 {
                continue;
            }
            let side = ox as f32 / r.max(1.0);
            let k = (1.05 - 0.12 * (side + 1.0)) * if ring { 0.88 } else { 1.0 };
            p.put(x + ox as f32, y, shade(skin, k));
        }
        prev = (x, y);
    }
    // Tusks: ivory, out from the lip, curving forward and up.
    if !lk.young {
        let tusk = rgb(0xf0, 0xe8, 0xd4);
        let (tx, ty) = (hx + ha * 0.45, hy + hb * 0.62);
        let tl = m * if lk.male { 1.1 } else { 0.75 };
        p.limb(tx, ty, tx + tl * 0.3, ty + tl * 0.6, 2.0, 1.6, tusk);
        p.limb(tx + tl * 0.3, ty + tl * 0.6, tx + tl * 0.72, ty + tl * 0.45, 1.6, 1.0, shade(tusk, 0.94));
    }
    // Eye: small, under the brow, a wrinkle over it.
    let (eyx, eyy) = (hx + ha * 0.3, hy - hb * 0.02);
    p.put(eyx, eyy, rgb(0x1a, 0x14, 0x10));
    p.put(eyx - 1.0, eyy - 1.0, shade(skin, 0.8));
    p.put(eyx, eyy - 1.0, shade(skin, 0.8));
    // The ear: hinged at its front edge behind the eye, as tall as the head
    // and the neck, with a lobe at the bottom. It fans: swung out toward us it
    // shows its full width and the paler inside, laid back it is a narrow
    // flap. Its edge is darker, and it shades the shoulder under it.
    let fan = ((lk.t * 0.9 + lk.x * 0.05).sin() * 0.5 + 0.5).powf(1.5);
    let fan = if run { 0.9 } else if lk.pose == Pose::Alert { 1.0 } else { fan };
    let eh = s.ear * m * if lk.young { 1.1 } else { 1.0 };
    let ew = eh * (0.42 + 0.38 * fan);
    let (ex0, ey0) = (hx - ha * 0.3, hy - hb * 1.0);
    let rows = eh.ceil() as i32;
    for r in 0..=rows {
        let t = r as f32 / rows.max(1) as f32;
        // Width down the ear: broad at the top, swelling, then a lobe.
        let prof = (PI * (t * 0.92 + 0.08)).sin().powf(0.6) * if t > 0.68 { 1.0 - (t - 0.68) * 1.9 } else { 1.0 };
        let w = (ew * prof).max(1.0);
        let lean = t * eh * 0.08; // the bottom hangs back a little
        let wi = w.ceil() as i32;
        let y = ey0 + r as f32;
        // The shadow it throws on the shoulder (one pixel back and down).
        p.put(ex0 - lean - w - 1.0, y + 1.0, shade(skin, 0.62));
        for j in 0..=wi {
            let s_ = j as f32 / w.max(1.0);
            let x = ex0 - lean - j as f32;
            let mut k = 0.98 - 0.12 * s_;
            if fan > 0.55 && s_ < 0.75 && t > 0.1 && t < 0.85 {
                // The inside, turned toward us: paler, with its veins.
                k += 0.06;
                if hash(j / 2, r, 0x7e) > 0.9 {
                    k -= 0.1;
                }
            }
            if j == 0 {
                k *= 0.85; // the hinge fold
            }
            if j >= wi || r == rows || r == 0 {
                k *= 0.76; // the rim
            }
            p.put(x, y, shade(skin, k));
        }
    }
}

/// Round 5: the giraffe. A short body sloping steeply from the high withers
/// to the rump on long legs (the fore longer), the long neck (a thick base,
/// a short dark mane down its back) carried at about sixty degrees, a long
/// tapering head with two dark-tipped ossicones and sideways ears; liver
/// patches netted with cream lines on the body, the neck and the upper legs,
/// pale lower legs. It walks at a pace (both legs of a side together) and
/// gallops with the hind feet landing ahead of the fore, the neck swinging
/// forward and back with every stride.
fn draw_giraffe(p: &mut Paint, s: &Spec, lk: &Look, m: f32) {
    let sh = s.sh * m;
    let len = s.len * m;
    let dep = s.depth * m;
    let lying = lk.pose == Pose::Lie;
    let run = lk.gait == Gait::Run;
    let ph = lk.phase;
    let (offs, duty, sweep_k, lift_k) = gait_cycle(lk.gait, s.plan);
    let a = len * 0.5;
    let b = dep * 0.5;
    let drink = lk.pose == Pose::Drink;
    // The back slopes down from the withers to the rump (local y down).
    let slope = 0.42;
    // Drinking, the forelegs splay wide and the shoulders come down.
    let belly = sh * if drink { 0.42 } else { 0.56 };
    let rock = if run { ((ph + 0.1) * 2.0 * PI).sin() * 0.1 } else { 0.0 };
    let pitch = if drink { -0.12 } else { -slope + rock };
    let by = if lying { -b * 1.6 } else { -(belly + b * 0.9) + if lk.gait == Gait::Walk { (ph * 4.0 * PI).cos() * 0.4 } else { 0.0 } };
    let line = |x: f32| by + pitch * x;
    let (hip_x, sho_x) = (-a * 0.62, a * 0.58);
    let leg_f = -line(sho_x) - b * 0.3;
    let leg_h = -line(hip_x) - b * 0.3;
    let pale = palette::mix(s.light, s.back, 0.35);
    let patch = |x: f32, y: f32, v: f32| -> Color {
        let fake = Spec { ..*s };
        coat(&fake, lk, 0.0, v, x, y)
    };
    p.shadow(0.0, 0.5, a * 1.2 + 1.0, (b * 0.5).max(1.3));
    let sweep_of = |leg: f32| leg * sweep_k * if run { 0.75 } else { 0.5 };
    let leg_px = |i: usize| -> (f32, f32, f32, f32, f32) {
        let fore = i % 2 == 1;
        let far = i >= 2;
        let hx = if fore { sho_x } else { hip_x } + if far { 1.0 } else { 0.0 };
        let hy = line(hx) + b * 0.3 - if far { 1.0 } else { 0.0 };
        let leg = if fore { leg_f } else { leg_h };
        // At the gallop the hind feet reach past the fore (outside them).
        let reach = if run && !fore { a * 0.55 } else { 0.0 };
        let splay = if drink && fore { if far { -a * 0.35 } else { a * 0.75 } } else { 0.0 };
        let rest_x = hx + reach + splay + if fore { 0.0 } else { 0.5 };
        let (f, up) = if lk.gait == Gait::Still {
            (if far { 0.1 } else { -0.1 } * if fore { 1.0 } else { -1.0 }, 0.0)
        } else {
            foot_path((ph + offs[i]).rem_euclid(1.0), duty)
        };
        let fx = rest_x + f * sweep_of(leg);
        let fy = -up * leg * lift_k * 0.35 - if far { 1.0 } else { 0.0 };
        (hx, hy, fx, fy, leg)
    };
    let draw_leg = |p: &mut Paint, i: usize, dim: f32| {
        let fore = i % 2 == 1;
        let (hx, hy, fx, fy, leg) = leg_px(i);
        if lying {
            let kx = hx + if fore { a * 0.35 } else { -a * 0.1 };
            p.limb(hx, hy, kx, -1.0, 2.0, 1.4, shade(s.back, dim));
            p.limb(kx, -1.0, kx + if fore { -a * 0.3 } else { a * 0.3 }, -0.5, 1.2, 1.0, shade(pale, dim));
            return;
        }
        // Upper leg (patched, thick) to the knee (the wrist in front, the
        // hock behind, both knobbly), then the long pale cannon to the hoof.
        let (kx, ky) = knee(hx, hy, fx, fy, leg * 0.5, leg * 0.56, if fore { -1.0 } else { 1.0 });
        let n = ((ky - hy).abs().ceil() as i32).max(1);
        for j in 0..=n {
            let t = j as f32 / n as f32;
            let (x, y) = (hx + (kx - hx) * t, hy + (ky - hy) * t);
            let w = (0.36 * m * (1.0 - 0.45 * t)).max(1.0);
            for ox in 0..w.ceil() as i32 {
                let c = if t < 0.6 { patch(x + ox as f32, y, 0.0) } else { pale };
                p.put(x + ox as f32 - (w * 0.5).floor(), y, shade(c, dim * if ox == 0 { 1.0 } else { 0.9 }));
            }
        }
        p.put(kx + 1.0, ky, shade(pale, dim * 0.85));
        p.limb(kx, ky, fx, fy - 1.0, 1.0, 1.0, shade(pale, dim));
        p.put(fx, fy - 0.5, shade(s.dark, 0.5));
        p.put(fx + 1.0, fy - 0.5, shade(s.dark, 0.5));
    };
    draw_leg(p, 2, 0.78);
    draw_leg(p, 3, 0.78);
    // Tail to the hocks with a black switch.
    let sw = (lk.t * 2.1 + lk.x * 0.09).sin() * 0.15;
    let (rx, ry) = (hip_x - a * 0.3, line(hip_x - a * 0.3) - b * 0.3);
    let tl = s.tail_len * m;
    let (ex, ey) = if run { (rx - tl * 0.8, ry + tl * 0.3) } else if lying { (rx - tl * 0.9, -1.5) } else { (rx - tl * (0.15 + sw), ry + tl) };
    p.limb(rx, ry, ex, ey, 1.0, 1.0, shade(s.back, 0.85));
    p.limb(ex, ey, ex - 0.5, ey + 2.0, 1.6, 1.2, rgb(0x1e, 0x18, 0x14));
    // The body and the withers.
    p.blob(0.0, by, a, b, pitch, &|u, v| Some(shade(patch(u * a, by + v * b + pitch * u * a, v), vol(u, v, u * a, v * b))));
    let (wx, wy) = (sho_x - a * 0.15, line(sho_x - a * 0.15) - b * 0.35);
    p.blob(wx, wy, a * 0.4, b * 0.75, pitch, &|u, v| Some(shade(patch(wx + u * a * 0.4, wy + v * b * 0.75, v), vol(u * 0.5 + 0.5, v, wx + u, wy + v))));
    // The neck: its carriage swings with the gallop, and it is bent down to
    // a waterhole on splayed forelegs (drawn as a deep lowering).
    let base_up = match lk.pose {
        Pose::Drink => -52.0,
        Pose::Graze => s.neck_up + 6.0, // browsing up in the crowns
        Pose::Alert => s.neck_up + 10.0,
        Pose::Lie => s.neck_up - 5.0,
        _ => s.neck_up,
    };
    let up = if run { base_up - 22.0 + ((ph + 0.25) * 2.0 * PI).sin() * 11.0 } else if lk.gait == Gait::Walk { base_up + (ph * 4.0 * PI).sin() * 3.0 } else { base_up };
    let ang = up.to_radians();
    let neck = s.neck * m;
    let (nx, ny) = (sho_x + a * 0.05, line(sho_x) - b * 0.6);
    let (ex, ey) = (nx + ang.cos() * neck, ny - ang.sin() * neck);
    let w0 = 0.62 * m;
    let w1 = 0.26 * m;
    let n = (neck * 1.4).ceil() as i32;
    let (dx, dy) = ((ex - nx) / n as f32, (ey - ny) / n as f32);
    let (px_, py_) = (-dy, dx); // the neck's normal (toward its back edge for up-and-forward)
    let pl = (px_ * px_ + py_ * py_).sqrt().max(1e-3);
    let (px_, py_) = (px_ / pl, py_ / pl);
    for i in 0..=n {
        let t = i as f32 / n as f32;
        let (cx, cy) = (nx + dx * i as f32, ny + dy * i as f32);
        let w = w0 + (w1 - w0) * t.powf(0.7);
        let steps = (w * 2.0).ceil() as i32;
        for k in 0..=steps {
            let o = -w * 0.5 + w * k as f32 / steps as f32;
            let (x, y) = (cx + px_ * o, cy + py_ * o);
            // The back edge of the neck (toward the normal) is the top.
            let v = -o / (w * 0.5).max(0.5);
            let c = if v > 0.6 { palette::mix(s.light, s.back, 0.4) } else { patch(x, y, 0.0) };
            p.put(x, y, shade(c, 1.04 - 0.1 * (v + 1.0) * 0.5));
        }
        // The mane: a short dark brush down the back of the neck.
        if t > 0.05 && t < 0.92 {
            p.put(cx + px_ * (w * 0.5 + 0.6), cy + py_ * (w * 0.5 + 0.6), shade(s.dark, 0.8));
        }
    }
    // Head: long and tapering, hanging forward and down from the top of the
    // neck; ossicones and ears at the crown.
    let hang = (up - 105.0).to_radians();
    let hl = s.head * m;
    let hh = s.head_h * m;
    let (ca, sa) = (hang.cos(), -hang.sin());
    let (hx, hy) = (ex + ca * hl * 0.42, ey + sa * hl * 0.42);
    let ha = hl * 0.55;
    let hb = hh * 0.6;
    let r = ha.ceil() as i32 + 1;
    for iy in -r..=r {
        for ix in -r..=r {
            let (lx, ly) = (hx + ix as f32, hy + iy as f32);
            let (ddx, ddy) = (lx + 0.5 - hx, ly + 0.5 - hy);
            let along = ddx * ca + ddy * sa;
            let across = -ddx * sa + ddy * ca;
            let taper = 1.0 - 0.4 * (along / ha).max(0.0);
            let (u, v) = (along / ha, across / (hb * taper));
            if u * u + v * v > 1.0 {
                continue;
            }
            let c = if u > 0.62 { shade(s.back, 0.72) } else if v > 0.3 { s.belly } else { s.back };
            p.put(lx, ly, shade(c, 1.05 - 0.08 * (v + 1.0)));
        }
    }
    // Eye.
    p.eye(hx - ca * ha * 0.05 + sa * hb * 0.4, hy - sa * ha * 0.05 - ca * hb * 0.4, rgb(0x14, 0x10, 0x0c), eyeshine(s));
    // Ossicones: two short knobs, dark-tipped tufts, from the crown.
    let (cx, cy) = (hx - ca * ha * 0.55 + sa * hb * 0.8, hy - sa * ha * 0.55 - ca * hb * 0.8);
    let oss = (0.15 * m).max(1.5);
    for k in [0.0f32, 1.0] {
        let (x0, y0) = (cx - ca * k, cy - sa * k);
        p.limb(x0, y0, x0 + sa * oss, y0 - ca * oss, 1.0, 1.0, s.back);
        p.put(x0 + sa * (oss + 0.6), y0 - ca * (oss + 0.6), shade(s.dark, 0.5));
    }
    // An ear out sideways behind the ossicones.
    let el = (s.ear * m).max(1.2);
    let flick = if hash((lk.t * 0.6) as i32, lk.x as i32, 0x33) > 0.85 { 0.5 } else { 0.0 };
    p.limb(cx - ca * 1.5, cy - sa * 1.5, cx - ca * (1.5 + el) + sa * flick, cy - sa * (1.5 + el) - 0.5, 1.2, 1.0, shade(s.back, 0.9));
    // The near legs over the body.
    draw_leg(p, 0, 1.0);
    draw_leg(p, 1, 1.0);
}

/// Round 5: the big cats (lion, tiger, jaguar). A deep chest and a tucked
/// waist, heavy forearms and big paws, a level back; at the gallop the spine
/// gathers and stretches with each stride. **Stalking** the body sinks, the
/// shoulder blades stand up above the back, the head is held level and low in
/// front, the tail lies low with its tip twitching; standing still in the
/// stalk it is the **crouch**, belly to the grass. An adult male lion wears a
/// full mane: tawny by the face, darker to its ragged edge, down the chest and
/// over the shoulders.
fn draw_cat(p: &mut Paint, s: &Spec, lk: &Look, m: f32) {
    let sh = s.sh * m;
    let len = s.len * m;
    let dep = (s.depth * m).max(2.0);
    let ph = lk.phase;
    let run = lk.gait == Gait::Run;
    let lying = lk.pose == Pose::Lie;
    let crouch = match (lk.pose, lk.gait) {
        (Pose::Stalk, Gait::Still) => 1.0,
        (Pose::Stalk, _) => 0.65,
        _ => 0.0,
    };
    let (offs, duty, sweep_k, lift_k) = gait_cycle(lk.gait, s.plan);
    let flex = if run { (ph * 2.0 * PI).cos() } else { 0.0 };
    let a = len * 0.5 * (1.0 + 0.1 * flex);
    let b = dep * 0.5;
    let belly = sh * (0.46 - 0.36 * crouch);
    let bob = match lk.gait {
        Gait::Still => 0.0,
        Gait::Run => -((ph - 0.15) * 2.0 * PI).sin().max(0.0) * sh * 0.08,
        _ => (ph * 4.0 * PI).cos() * 0.3,
    };
    let by = if lying { -b * 0.95 } else { -(belly + b) + bob };
    let pitch = if run { ((ph + 0.1) * 2.0 * PI).sin() * 0.07 } else { 0.0 };
    let (hip_x, sho_x) = (-a * 0.66, a * 0.6);
    let hip_y = by + b * 0.1 + pitch * hip_x;
    let sho_y = by + b * 0.1 + pitch * sho_x;
    let maned = s.coat == crate::beasts::Coat::Mane && lk.male && !lk.young;
    p.shadow(0.0, 0.5, a * 1.1 + 1.0, (dep * 0.22).max(1.2));
    let leg_len = (sh - dep * 0.72).max(2.0);
    let sweep = leg_len * sweep_k * if crouch > 0.0 { 0.55 } else { 1.0 };
    let lift = leg_len * lift_k * if crouch > 0.0 { 0.4 } else { 1.0 };
    let thick = (dep * 0.26).max(1.2);
    let leg_px = |i: usize| -> (f32, f32, f32, f32) {
        let fore = i % 2 == 1;
        let far = i >= 2;
        let (hx, hy) = if fore { (sho_x, sho_y) } else { (hip_x, hip_y) };
        let (hx, hy) = if far { (hx + 1.0, hy - 1.0) } else { (hx, hy) };
        if lying {
            let fx = hx + if fore { a * 0.55 } else { a * 0.1 };
            return (hx, hy, fx, -0.5 - if far { 1.0 } else { 0.0 });
        }
        // Gathered under the body at the gallop, stretched out after.
        let gather = if run { -flex * a * 0.18 * if fore { 1.0 } else { -1.0 } } else { 0.0 };
        let (f, up) = if lk.gait == Gait::Still {
            (if far { 0.12 } else { -0.12 } * if fore { 1.0 } else { -1.0 }, 0.0)
        } else {
            foot_path((ph + offs[i]).rem_euclid(1.0), duty)
        };
        let rest = hx + gather + if fore { 0.6 + crouch * a * 0.15 } else { -0.4 + crouch * a * 0.25 };
        (hx, hy, rest + f * sweep, -up * lift - if far { 1.0 } else { 0.0 })
    };
    let draw_leg = |p: &mut Paint, i: usize, col: Color| {
        let fore = i % 2 == 1;
        let (hx, hy, fx, fy) = leg_px(i);
        if lying {
            p.limb(hx, hy, fx, fy, thick * 1.4, thick, col);
            p.put(fx + 1.0, fy, shade(col, 0.85));
            return;
        }
        let l1 = leg_len * if fore { 0.55 } else { 0.58 };
        let l2 = leg_len * 0.6;
        // The elbow bends back and rides up in the stalk; the hock forward.
        let (kx, ky) = knee(hx, hy, fx, fy, l1, l2, if fore { -1.0 } else { 1.0 });
        let (w0, w1) = if fore { (thick * 1.7, thick * 1.15) } else { (thick * 1.9, thick * 0.9) };
        p.limb(hx, hy, kx, ky, w0, w1, col);
        p.limb(kx, ky, fx, fy - 0.5, w1, thick * 0.9, col);
        // The big paw.
        p.put(fx, fy - 0.5, shade(col, 0.9));
        p.put(fx + 1.0, fy - 0.5, shade(col, 0.9));
    };
    let leg_far = shade(s.back, 0.76);
    draw_leg(p, 2, leg_far);
    draw_leg(p, 3, leg_far);
    // Tail: low and out behind in the stalk (the tip flicking), a curve with
    // the tuft held up at rest, streaming at the run.
    let tl = s.tail_len * m;
    let (rx, ry) = (hip_x - a * 0.22, hip_y - b * 0.5);
    let n = (tl * 1.3).ceil() as i32;
    let flick = (lk.t * 5.0 + lk.x).sin();
    let mut prev = (rx, ry);
    for i in 1..=n {
        let t = i as f32 / n as f32;
        let ang = if run {
            PI + 0.25 - t * 0.2
        } else if crouch > 0.0 {
            PI + 0.12 + if t > 0.8 { flick * 0.9 * (t - 0.8) * 5.0 } else { 0.0 }
        } else if lying {
            PI + 0.6 - t * 0.6
        } else {
            // Hanging, then curving up at the end.
            PI + 1.25 - t * t * 1.9 + (lk.t * 1.1 + lk.x * 0.1).sin() * 0.1
        };
        let step = tl / n as f32;
        let (x, y) = (prev.0 + ang.cos() * step, (prev.1 - ang.sin() * step).min(-0.5));
        p.limb(prev.0, prev.1, x, y, 1.0, 1.0, shade(s.back, 0.92));
        prev = (x, y);
    }
    if s.tail == Tail::Tuft {
        p.put(prev.0, prev.1, s.dark);
        p.put(prev.0 - 1.0, prev.1, s.dark);
        p.put(prev.0, prev.1 - 1.0, s.dark);
    } else {
        p.put(prev.0, prev.1, s.dark);
    }
    // The body: deep at the chest, tucked at the waist, a rounded haunch.
    let body = |u: f32, v: f32| -> Option<Color> {
        if v > 0.35 && u < 0.05 && u > -0.7 && v > 0.35 + (u + 0.05).abs() * 0.4 + (0.7 - (u + 0.33).abs()) * 0.35 {
            return None;
        }
        Some(coat(s, lk, u, v, u * a, by + v * b))
    };
    p.blob(0.0, by, a, b, pitch, &body);
    // Chest and shoulder mass, the haunch.
    let (cx, cy) = (sho_x - a * 0.08, sho_y + b * 0.08);
    p.blob(cx, cy, a * 0.36, b * 1.12, 0.0, &|u, v| Some(coat(s, lk, u * 0.4 + 0.5, v, cx + u * a * 0.36, cy + v * b)));
    let (qx, qy) = (hip_x + a * 0.1, hip_y - b * 0.05);
    p.blob(qx, qy, a * 0.34, b * 1.02, 0.0, &|u, v| Some(coat(s, lk, u * 0.4 - 0.5, v, qx + u * a * 0.34, qy + v * b)));
    // Shoulder blades up above the back in the stalk.
    if crouch > 0.0 {
        let blade = (b * 0.7 * crouch).max(1.0);
        p.blob(sho_x - a * 0.12, sho_y - b * 0.95 - blade * 0.4, a * 0.16, blade, 0.0, &|u, v| Some(coat(s, lk, u, v - 0.6, sho_x + u, sho_y + v)));
    }
    // Neck and head: up and alert standing; level and low in the stalk.
    let hl = (s.head * m).max(2.0);
    let hh = (s.head_h * m).max(1.8);
    let up: f32 = match lk.pose {
        Pose::Stalk => -6.0,
        Pose::Alert => s.neck_up + 15.0,
        Pose::Graze | Pose::Drink => -40.0,
        Pose::Lie => s.neck_up + 5.0,
        Pose::Stand | Pose::Climb => s.neck_up,
    };
    let up = if run { up - 18.0 } else { up };
    let ang = up.to_radians();
    let neck = s.neck * m;
    let (nx, ny) = (sho_x + a * 0.18, sho_y - b * 0.45);
    let (ex, ey) = (nx + ang.cos() * neck, ny - ang.sin() * neck);
    // The mane goes on first: behind the face, round the neck and the chest.
    if maned {
        let mane_in = palette::mix(s.back, s.dark, 0.35);
        let mane_out = palette::mix(s.dark, s.back, 0.15);
        let (mx, my) = ((nx + ex) * 0.5 - 0.5, (ny + ey) * 0.5);
        let (ra, rb) = (hh * 1.25 + neck * 0.4, hh * 1.45 + neck * 0.3);
        p.blob(mx, my, ra, rb, 0.0, &|u, v| {
            let r = (u * u + v * v).sqrt();
            // A ragged edge: locks of hair.
            let ang = v.atan2(u);
            let lock = hash((ang * 4.0).floor() as i32, 0, 0x81);
            if r > 0.82 + lock * 0.18 {
                return None;
            }
            let k = vol(u, v, mx + u * ra, my + v * rb) * if hash((u * ra).floor() as i32, (v * rb).floor() as i32, 0x82) > 0.8 { 0.88 } else { 1.0 };
            Some(shade(palette::mix(mane_in, mane_out, (r * 1.15).min(1.0)), k))
        });
        // Down the chest between the forelegs.
        p.blob(sho_x + a * 0.15, sho_y + b * 0.4, a * 0.16, b * 0.8, 0.0, &|_, v| Some(shade(mane_out, 1.0 - 0.1 * v)));
    } else {
        // A neck of the body's coat.
        p.limb(nx, ny, ex, ey, (b * 1.3).max(1.5), (hh * 0.8).max(1.2), shade(s.back, 1.02));
    }
    // The head: broad, with a short muzzle; held level.
    let hang = (up - 30.0).clamp(-75.0, 10.0).to_radians();
    let (ca, sa) = (hang.cos(), -hang.sin());
    let (hx, hy) = (ex + ca * hl * 0.4, ey + sa * hl * 0.4);
    let (ha, hb) = (hl * 0.5, hh * 0.55);
    let r = ha.max(hb).ceil() as i32 + 1;
    for iy in -r..=r {
        for ix in -r..=r {
            let (lx, ly) = (hx + ix as f32, hy + iy as f32);
            let (dx, dy) = (lx + 0.5 - hx, ly + 0.5 - hy);
            let along = dx * ca + dy * sa;
            let across = -dx * sa + dy * ca;
            let taper = 1.0 - 0.25 * (along / ha).max(0.0);
            let (u, v) = (along / ha, across / (hb * taper));
            if u * u + v * v > 1.0 {
                continue;
            }
            let c = if u > 0.6 { palette::mix(s.back, s.light, 0.55) } else if v > 0.35 { s.belly } else { coat(s, lk, u, v, lx, ly) };
            p.put(lx, ly, shade(c, 1.06 - 0.1 * (v + 1.0) * 0.5));
        }
    }
    // Nose, eye, the round ears (hidden in a full mane).
    p.put(hx + ca * ha * 0.95, hy + sa * ha * 0.95, rgb(0x3a, 0x26, 0x20));
    p.eye(hx + ca * ha * 0.1 + sa * hb * 0.45, hy + sa * ha * 0.1 - ca * hb * 0.45, rgb(0x14, 0x10, 0x0a), eyeshine(s));
    if !maned {
        let (ex_, ey_) = (hx - ca * ha * 0.45 + sa * hb * 0.9, hy - sa * ha * 0.45 - ca * hb * 0.9);
        p.put(ex_, ey_, shade(s.back, 0.85));
        p.put(ex_, ey_ - 1.0, shade(s.dark, 0.9));
    }
    draw_leg(p, 0, s.back);
    draw_leg(p, 1, s.back);
}

/// Round 6: the bears. A heavy barrel on thick legs; the brown bear's
/// muscle hump over the shoulders and its back falling to a lower rump, the
/// black bear's back level to a rump as high as its shoulders. A big broad
/// head carried low on a short neck: the brown bear's dished face (the brow
/// bulging over a concave nose line), the black bear's straight one and pale
/// tan muzzle; small round ears high on the crown, a small eye, a black nose.
/// Plantigrade: the hind foot sets its whole sole down, heel to toes, and
/// the fore paw is a broad pad with long claws (pale on a brown bear). A
/// shaggy coat: a ragged fringe of hair along the belly and the backs of the
/// legs, grizzled tips along the back (brown bear), rounded volume shading.
/// It walks with the rolling, pigeon-toed walk (the shoulders roll and the
/// head swings low), ambles, and gallops with the back gathering and
/// stretching. Foraging it noses the ground and rakes with a fore paw; alert
/// it rises onto its hind feet to look and smell; lying, it rests its chin on
/// its fore paws.
fn draw_bear(p: &mut Paint, s: &Spec, lk: &Look, m: f32) {
    let brown = s.sci == "Ursus arctos";
    let sh = s.sh * m;
    let len = s.len * m;
    let dep = (s.depth * m).max(2.5);
    let ph = lk.phase;
    let run = lk.gait == Gait::Run;
    let lying = lk.pose == Pose::Lie;
    let rear = lk.pose == Pose::Alert && lk.gait == Gait::Still;
    let (offs, duty, sweep_k, lift_k) = gait_cycle(lk.gait, s.plan);
    let flex = if run { (ph * 2.0 * PI).cos() } else { 0.0 };
    let a = len * 0.48 * (1.0 + 0.08 * flex);
    let b = dep * 0.5;
    let belly = (sh - dep * 0.95).max(1.5);
    let leg = belly + b * 0.4;
    let sweep = leg * sweep_k * 0.7;
    let lift = leg * lift_k * 0.45;
    // The rolling walk: the body sways up and down twice a cycle and the
    // shoulders roll (the hump rides up and down out of step with the hips).
    let bob = match lk.gait {
        Gait::Still => 0.0,
        Gait::Run => -((ph - 0.1) * 2.0 * PI).sin().max(0.0) * sh * 0.1,
        _ => (ph * 4.0 * PI).cos() * (sh * 0.03).max(0.35),
    };
    let roll = if lk.gait != Gait::Still && !run { (ph * 2.0 * PI).sin() * (sh * 0.03).max(0.4) } else { 0.0 };
    // The fur colours: the grizzled tips, the deep shade of a black coat.
    let tip = if brown { palette::mix(s.back, s.light, 0.75) } else { palette::mix(s.back, rgb(0x5a, 0x50, 0x48), 0.5) };
    let fur = |u: f32, v: f32, x: f32, y: f32| -> Color {
        let mut c = if v > 0.5 { palette::mix(s.back, s.belly, ((v - 0.5) * 2.0).min(1.0)) } else { s.back };
        let xi = x.floor() as i32;
        let yi = y.floor() as i32;
        // Long guard hairs: a streaky grain running down the body.
        let streak = hash(xi, yi.div_euclid(2), 0x8b);
        if brown && v < -0.25 && streak > 0.62 - (-0.25 - v) * 0.5 {
            c = palette::mix(c, tip, 0.7);
        } else if !brown && v < -0.2 {
            // A black coat's glossy sheen along the back, brown-tinged.
            c = palette::mix(c, tip, (((-0.2 - v) * 0.9).min(0.6)) * if streak > 0.35 { 1.0 } else { 0.55 });
        }
        let k = vol(u, v, x, y) * if streak < 0.12 { 0.9 } else { 1.0 };
        shade(c, k)
    };
    if rear {
        draw_bear_up(p, s, lk, m, brown, &fur);
        return;
    }
    let by = if lying { -b * 0.9 } else { -(belly + b) + bob };
    let pitch = if run { ((ph + 0.1) * 2.0 * PI).sin() * 0.06 } else { 0.0 };
    let (hip_x, sho_x) = (-a * 0.62, a * 0.5);
    // A brown bear's rump sits lower than its hump; a black bear's as high.
    let drop = if brown { b * 0.25 } else { -b * 0.05 };
    let hip_y = by + b * 0.15 + drop + pitch * hip_x;
    let sho_y = by + b * 0.1 + pitch * sho_x - roll * 0.5;
    p.shadow(0.0, 0.5, a * 1.12 + 1.0, (dep * 0.24).max(1.4));
    let thick = (dep * 0.34).max(1.6);
    let claw = if brown { rgb(0xc8, 0xb8, 0x98) } else { rgb(0x30, 0x2a, 0x24) };
    // The foraging rake: one fore paw reaching forward and pulling back.
    let forage = lk.pose == Pose::Graze && lk.gait == Gait::Still;
    let rake = if forage { ((lk.t * 1.6 + lk.x * 0.1).sin() * 0.5 + 0.5).powi(2) } else { 0.0 };
    let leg_px = |i: usize| -> (f32, f32, f32, f32) {
        let fore = i % 2 == 1;
        let far = i >= 2;
        let (hx, hy) = if fore { (sho_x, sho_y) } else { (hip_x, hip_y) };
        let (hx, hy) = if far { (hx + 1.2, hy - 1.0) } else { (hx, hy) };
        if lying {
            // The fore paws out in front under the chin; the hind legs
            // folded beside the body.
            let fx = if fore { hx + a * 0.55 } else { hx + a * 0.15 };
            return (hx, hy, fx, -0.5 - if far { 1.0 } else { 0.0 });
        }
        let gather = if run { -flex * a * 0.2 * if fore { 1.0 } else { -1.0 } } else { 0.0 };
        let (f, up) = if lk.gait == Gait::Still {
            if fore && !far && forage {
                (0.2 + rake * 0.9, (rake * PI).sin() * 0.25)
            } else {
                (if far { 0.12 } else { -0.12 } * if fore { 1.0 } else { -1.0 }, 0.0)
            }
        } else {
            foot_path((ph + offs[i]).rem_euclid(1.0), duty)
        };
        let rest = hx + gather + if fore { 0.4 } else { 0.6 };
        let fy = -up * lift - if far { 1.0 } else { 0.0 } - f * sweep * lk.tilt.clamp(-0.6, 0.6);
        (hx, hy, rest + f * sweep, fy)
    };
    let draw_leg = |p: &mut Paint, i: usize, col: Color| {
        let fore = i % 2 == 1;
        let (hx, hy, fx, fy) = leg_px(i);
        if lying {
            p.limb(hx, hy, fx, fy, thick * 1.3, thick * 0.9, col);
            if fore {
                p.put(fx + thick * 0.5, fy, claw);
            }
            return;
        }
        let total = (fy - hy).abs().max(1.0);
        if fore {
            // A column, the elbow tucked in, the wrist just above the paw.
            let (kx, ky) = knee(hx, hy, fx, fy - total * 0.12, total * 0.55, total * 0.4, -1.0);
            p.limb(hx, hy, kx, ky, thick * 1.6, thick * 1.1, col);
            p.limb(kx, ky, fx, fy - total * 0.12, thick * 1.1, thick, col);
            // The broad fore paw: the pad and the long claws.
            let pw = (thick * 1.1).max(2.0);
            p.limb(fx - pw * 0.35, fy - 0.5, fx + pw * 0.55, fy - 0.5, thick * 0.9, thick * 0.8, shade(col, 0.88));
            p.put(fx + pw * 0.55 + 1.0, fy - 0.5, claw);
            if thick >= 2.0 {
                p.put(fx + pw * 0.55, fy - 0.5, claw);
            }
        } else {
            // Plantigrade: the hock low, the whole sole on the ground from the
            // heel forward (lifting at the heel first in the swing).
            let sole = (s.len * m * 0.14).max(2.0);
            let heel_up = if lk.gait == Gait::Still { 0.0 } else { (fy.abs() * 0.6).min(sole * 0.6) };
            let (heel_x, heel_y) = (fx - sole * 0.35, fy - 0.5 - heel_up);
            let (kx, ky) = knee(hx, hy, heel_x, heel_y - 0.5, total * 0.55, total * 0.5, 1.0);
            // The thigh is heavy and shaggy: a fringe hangs off its back.
            p.limb(hx, hy, kx, ky, thick * 2.0, thick * 1.1, col);
            p.put(hx - thick * 0.9, hy + thick * 0.9, shade(col, 0.85));
            p.limb(kx, ky, heel_x, heel_y, thick * 1.1, thick * 0.9, col);
            p.limb(heel_x, heel_y, fx + sole * 0.65, fy - 0.5, thick * 0.8, thick * 0.7, shade(col, 0.88));
            p.put(fx + sole * 0.65 + 1.0, fy - 0.5, claw);
        }
    };
    let far_col = shade(s.back, 0.74);
    draw_leg(p, 2, far_col);
    draw_leg(p, 3, far_col);
    // The stub of a tail, half hidden in the fur of the rump.
    p.put(hip_x - a * 0.42, hip_y - b * 0.55, shade(s.back, 0.85));
    // The body: a barrel, deepest at the chest, with a ragged fringe of
    // long hair along the belly instead of a clean edge.
    let body = |u: f32, v: f32| -> Option<Color> {
        let x = u * a;
        if v > 0.78 {
            let fringe = hash((x * 0.9).floor() as i32, 0, 0x8c);
            if v > 0.78 + fringe * 0.24 {
                return None;
            }
        }
        Some(fur(u, v, x, by + v * b))
    };
    p.blob(0.0, by + drop * 0.5, a, b, pitch + drop / a.max(1.0), &body);
    // The haunch: a big rounded mass.
    let (qx, qy, qa, qb) = (hip_x + a * 0.12, hip_y - b * 0.08, a * 0.36, b * 1.02);
    p.blob(qx, qy, qa, qb, 0.0, &|u, v| Some(fur(u * 0.4 - 0.5, v, qx + u * qa, qy + v * qb)));
    // The forequarters, and the brown bear's hump of shoulder muscle over
    // them (its highest point), riding up and down as the shoulders roll.
    let (cx, cy, ca_, cb) = (sho_x - a * 0.04, sho_y + b * 0.02, a * 0.4, b * 1.1);
    p.blob(cx, cy, ca_, cb, 0.0, &|u, v| Some(fur(u * 0.4 + 0.5, v, cx + u * ca_, cy + v * cb)));
    if brown && !lying {
        let (hx, hy, ha, hb) = (sho_x - a * 0.2, sho_y - b * 0.95 + roll, a * 0.34, b * 0.55);
        p.blob(hx, hy, ha, hb, 0.0, &|u, v| Some(fur(u, v - 0.9, hx + u * ha, hy + v * hb)));
    }
    // Neck and head: short and thick, the head carried low (below the
    // hump), swinging as it walks; down at the ground when foraging or
    // drinking; resting on the paws when lying.
    // The skull plus its fur: a bear's head reads bigger than the bone.
    let hl = (s.head * m * 1.3).max(3.0);
    let hh = (s.head_h * m * 1.3).max(2.4);
    let swing = if lk.gait != Gait::Still && !run { (ph * 4.0 * PI).sin() * 0.6 } else { 0.0 };
    let (nx, ny) = (sho_x + a * 0.32, sho_y - b * 0.3);
    let (hx, hy) = if lying {
        (sho_x + a * 0.5 + hl * 0.35, -hh * 0.55)
    } else if matches!(lk.pose, Pose::Graze | Pose::Drink) {
        (nx + hl * 0.35, -hh * 0.6 - if forage { rake * 0.6 } else { 0.0 })
    } else if run {
        (nx + hl * 0.55, ny + b * 0.05)
    } else if lk.pose == Pose::Alert {
        (nx + hl * 0.4, ny - hh * 0.5)
    } else {
        // Carried low and forward, under the line of the hump.
        (nx + hl * 0.95, sho_y - b * 0.05 + swing)
    };
    // The neck: a thick ruff from the shoulder to the back of the skull.
    p.limb(nx - 1.0, ny, hx - hl * 0.3, hy, (b * 1.6).max(2.0), (hh * 0.95).max(1.8), shade(s.back, 1.0));
    // The shadow under the jaw and throat sets the head off the chest.
    p.limb(nx, ny + b * 0.7, hx - hl * 0.25, hy + hh * 0.5, 1.0, 1.0, shade(s.back, 0.72));
    let ang: f32 = if matches!(lk.pose, Pose::Graze | Pose::Drink) && !lying { -0.95 } else if lying { -0.1 } else { -0.25 };
    // The near legs, then the head in front of the shoulder.
    draw_leg(p, 0, s.back);
    draw_leg(p, 1, s.back);
    draw_bear_head(p, s, lk, hx, hy, hl, hh, ang, brown);
}

/// A bear's head along the face's line `ang` (radians, + up) from the crown
/// at (hx, hy): the broad skull, the brown bear's dish (brow bulge, concave
/// nose line) or the black bear's straight tan muzzle, the black nose, the
/// small eye and the round ears high on the crown.
#[allow(clippy::too_many_arguments)]
fn draw_bear_head(p: &mut Paint, s: &Spec, lk: &Look, hx: f32, hy: f32, hl: f32, hh: f32, ang: f32, brown: bool) {
    let (ca, sa) = (ang.cos(), -ang.sin());
    let muzzle = if brown { palette::mix(s.back, s.light, 0.55) } else { s.light };
    // A brown bear's face is often paler than its body; the cheek ruff
    // behind it darker, which sets the head off the neck.
    let face = if brown { palette::mix(s.back, s.light, 0.25) } else { palette::mix(s.back, rgb(0x4a, 0x40, 0x38), 0.35) };
    let (ha, hb) = (hl * 0.55, hh * 0.55);
    let r = ha.max(hb).ceil() as i32 + 2;
    for iy in -r..=r {
        for ix in -r..=r {
            let (lx, ly) = (hx + ix as f32, hy + iy as f32);
            let (dx, dy) = (lx + 0.5 - hx, ly + 0.5 - hy);
            let along = dx * ca + dy * sa;
            let across = -dx * sa + dy * ca;
            let u = along / ha;
            // The skull is broad behind; the muzzle narrows in front. The top
            // line: the brow, then (brown) a dish before the nose.
            let half = if u < 0.1 { 1.0 } else { 1.0 - 0.5 * ((u - 0.1) / 0.9).min(1.0) };
            let dish = if brown && u > 0.15 && u < 0.6 { 0.12 * (PI * (u - 0.15) / 0.45).sin() } else { 0.0 };
            let v = across / hb;
            if u * u * 0.85 > 1.0 || v < -half + dish || v > half * 0.9 || u > 1.0 || u < -1.0 {
                continue;
            }
            if u < -0.5 && (u + 0.5).powi(2) / 0.25 + v * v > 1.0 {
                continue; // the round back of the skull
            }
            let mut c = if u > 0.45 { muzzle } else if u < -0.55 { shade(s.back, 0.82) } else if v > 0.4 { palette::mix(face, s.belly, 0.5) } else { face };
            // The brow over the eye catches the light.
            let k = if u > -0.1 && u < 0.25 && v < -0.45 { 1.12 } else { 1.08 - 0.14 * (v + 1.0) * 0.5 };
            if u > 0.88 && v < 0.3 {
                c = rgb(0x14, 0x10, 0x0e); // the nose
            }
            p.put(lx, ly, shade(c, k));
        }
    }
    // The mouth line under the muzzle.
    p.put(hx + ca * ha * 0.65 + sa * hb * 0.4, hy + sa * ha * 0.65 - ca * hb * -0.4, shade(muzzle, 0.6));
    // The round ears, high and to the back of the crown.
    let (ex, ey) = (hx - ca * ha * 0.35 + sa * hb * 0.95, hy - sa * ha * 0.35 - ca * hb * 0.95);
    let el = (s.ear * m_of(lk)).max(1.1);
    p.blob(ex, ey - el * 0.6, el * 0.8, el * 0.8, 0.0, &|u, v| Some(if u * u + v * v > 0.45 { shade(s.back, 0.7) } else { shade(face, 1.05) }));
    // The small eye, set forward under the brow.
    p.eye(hx + ca * ha * 0.12 + sa * hb * 0.4, hy + sa * ha * 0.12 - ca * hb * 0.4, rgb(0x0c, 0x08, 0x06), eyeshine(s));
}

fn m_of(lk: &Look) -> f32 {
    px_per_m() * if lk.young { 0.55 } else { 1.0 }
}

/// A bear up on its hind feet, looking and smelling: the whole sole of each
/// hind foot on the ground, the body upright and a little forward, the fore
/// legs hanging in front of the chest, the head up with the nose raised.
fn draw_bear_up(p: &mut Paint, s: &Spec, lk: &Look, m: f32, brown: bool, fur: &dyn Fn(f32, f32, f32, f32) -> Color) {
    let len = s.len * m;
    let dep = (s.depth * m).max(2.5);
    let thick = (dep * 0.34).max(1.6);
    let sole = (s.len * m * 0.14).max(2.0);
    let claw = if brown { rgb(0xc8, 0xb8, 0x98) } else { rgb(0x30, 0x2a, 0x24) };
    // Standing, a bear is about its body's length tall.
    let tall = len * 0.92;
    let sway = (lk.t * 0.9 + lk.x * 0.1).sin() * 0.4;
    p.shadow(0.0, 0.5, sole * 1.3 + dep * 0.4, (dep * 0.22).max(1.2));
    let (hip_x, hip_y) = (-dep * 0.1, -tall * 0.3);
    let far = shade(s.back, 0.74);
    // Hind legs: short heavy thighs to the heels, the soles flat.
    for (dx, col) in [(1.2f32, far), (0.0, s.back)] {
        let (heel_x, heel_y) = (hip_x - sole * 0.2 + dx, -0.5 - if dx > 0.0 { 1.0 } else { 0.0 });
        p.limb(hip_x + dx, hip_y, heel_x + thick * 0.3, heel_y - thick * 0.6, thick * 2.0, thick * 1.2, col);
        p.limb(heel_x, heel_y, heel_x + sole, heel_y, thick * 0.8, thick * 0.7, shade(col, 0.88));
        p.put(heel_x + sole + 1.0, heel_y, claw);
    }
    // The body: an upright oval, belly out, the hump rounding the shoulders.
    let (bx, by, ba, bb) = (hip_x + dep * 0.12 + sway * 0.3, -tall * 0.52, dep * 0.78, tall * 0.34);
    p.blob(bx, by, ba, bb, -0.15, &|u, v| Some(fur(v * 0.6, -u * 0.7 + v * 0.3, bx + u * ba, by + v * bb)));
    // The belly and haunch: a bear standing is pear-shaped.
    let (px0, py0) = (bx - ba * 0.1, by + bb * 0.45);
    p.blob(px0, py0, ba * 1.12, bb * 0.55, 0.0, &|u, v| Some(fur(u * 0.5, v * 0.5 + 0.3, px0 + u, py0 + v)));
    if brown {
        let (hx, hy) = (bx - ba * 0.4, by - bb * 0.7);
        p.blob(hx, hy, ba * 0.55, bb * 0.3, 0.0, &|u, v| Some(fur(u, v - 0.9, hx + u, hy + v)));
    }
    // Fore legs hanging in front of the chest, the paws loose.
    let (shx, shy) = (bx + ba * 0.4, by - bb * 0.8);
    for (dx, col) in [(-1.0f32, far), (0.0, s.back)] {
        let (px_, py_) = (shx + dep * 0.45 + dx, shy + bb * 0.55 + sway * 0.3);
        p.limb(shx + dx, shy, px_, py_, thick * 1.5, thick * 1.0, col);
        p.put(px_ + 1.0, py_ + 1.0, claw);
    }
    // Head up, the nose raised to the wind.
    let hl = (s.head * m * 1.3).max(3.0);
    let hh = (s.head_h * m * 1.3).max(2.4);
    let (hx, hy) = (shx - ba * 0.15 + hl * 0.2, shy - hh * 0.95);
    p.limb(shx - 1.0, shy + 1.0, hx - hl * 0.2, hy + 0.5, (dep * 0.7).max(2.0), (hh * 0.9).max(1.8), s.back);
    draw_bear_head(p, s, lk, hx, hy, hl, hh, 0.35 + sway * 0.15, brown);
}

/// Round 5: a monkey on a tree trunk, its back to us a little: upright, the
/// hands reaching up the bark one over the other, the feet gripping below,
/// the tail hanging and curling. The point is where it clings on the trunk.
fn draw_climber(p: &mut Paint, s: &Spec, lk: &Look, m: f32) {
    let len = (s.len * m).max(3.0);
    let dep = (s.depth * m).max(1.6);
    let hh = (s.head_h * m).max(1.6);
    let ph = lk.phase;
    let pull = (ph * 2.0 * PI).sin();
    // The body hangs just in front of the trunk's near side.
    let (bx, by) = (-1.0, -len * 0.55);
    // Tail: down from the rump and curling.
    let tl = s.tail_len * m;
    let n = (tl * 1.2).ceil() as i32;
    for i in 0..=n {
        let t = i as f32 / n.max(1) as f32;
        let x = bx - 0.5 - (t * PI * 0.9).sin() * tl * 0.25 * if s.tail == Tail::Curl { 1.6 } else { 0.6 };
        let y = by + len * 0.45 + t * tl * 0.85;
        p.put(x, y, shade(s.back, 0.9));
    }
    // Legs gripping below (bent, alternating with the arms).
    let (hipx, hipy) = (bx, by + len * 0.4);
    p.limb(hipx, hipy, hipx - 1.2, hipy + 1.2 + pull * 0.6, 1.2, 1.0, shade(s.back, 0.82));
    p.limb(hipx, hipy, hipx + 1.2, hipy + 1.2 - pull * 0.6, 1.2, 1.0, s.back);
    // The body, upright.
    p.blob(bx, by, dep * 0.55, len * 0.5, 0.0, &|u, v| Some(coat(s, lk, v, u, bx + u, by + v)));
    // Arms reaching up the trunk, hand over hand.
    let (shx, shy) = (bx, by - len * 0.38);
    let reach = len * 0.55;
    p.limb(shx, shy, shx - 1.0, shy - reach * (0.7 + 0.3 * pull), 1.0, 1.0, shade(s.back, 0.82));
    p.limb(shx, shy, shx + 1.2, shy - reach * (0.7 - 0.3 * pull), 1.0, 1.0, s.back);
    // The head, turned to the trunk, the pale face just showing.
    let (hx, hy) = (bx + 0.3, shy - hh * 0.6);
    p.blob(hx, hy, hh * 0.5, hh * 0.5, 0.0, &|u, _| Some(if u > 0.4 { palette::mix(s.back, s.light, 0.6) } else { shade(s.back, 1.04) }));
    p.eye(hx + hh * 0.3, hy - 0.3, rgb(0x14, 0x10, 0x0c), eyeshine(s));
}

/// Kangaroos and wallabies: upright on long hind feet, a thick tail, short
/// arms; hopping is both hind feet together, the tail swinging for balance.
fn draw_hopper(p: &mut Paint, s: &Spec, lk: &Look, m: f32) {
    let h = s.sh * m;
    let ph = lk.phase;
    let hop = lk.gait == Gait::Run || lk.gait == Gait::Trot;
    let (rise, lean) = if hop {
        let up = (ph * 2.0 * PI).sin().max(0.0);
        (up * h * 0.35, 0.95)
    } else if lk.pose == Pose::Graze {
        (0.0, 0.85)
    } else {
        (0.0, 0.35)
    };
    p.shadow(0.0, 0.5, h * 0.4, (h * 0.07).max(1.2));
    // Foot and shank: the long hind foot flat, the shank up to the knee.
    let foot = h * 0.35;
    let stance = !hop || (ph * 2.0 * PI).sin() <= 0.0;
    let fy = -rise;
    let (heel_x, toe_x) = if stance { (-foot * 0.35, foot * 0.65) } else { (-foot * 0.55, foot * 0.35) };
    let knee_x = heel_x + h * 0.12;
    let knee_y = fy - h * if stance && hop { 0.22 } else { 0.32 };
    let hip_x = -h * 0.08;
    let hip_y = fy - h * 0.45;
    // Body: a tilted oval from the hips up to the shoulders.
    let (bx, by) = (hip_x + lean * h * 0.18, hip_y - h * 0.22 * (1.0 - lean * 0.35));
    let bodya = h * 0.27;
    let bodyb = h * 0.15;
    // Tail.
    let tl = s.tail_len * m;
    let tail_end_y = if hop { fy - h * 0.15 } else { -0.5 };
    p.limb(hip_x - h * 0.05, hip_y + h * 0.05, hip_x - tl, tail_end_y, (h * 0.07).max(1.5), 1.0, s.back);
    // Far leg.
    let far = shade(s.back, 0.8);
    p.limb(hip_x + 1.0, hip_y - 1.0, knee_x + 1.0, knee_y - 1.0, (h * 0.1).max(1.5), (h * 0.05).max(1.0), far);
    p.limb(knee_x + 1.0, knee_y - 1.0, heel_x + 1.0, fy - 1.0, 1.0, 1.0, far);
    // Body.
    let tilt = -0.9 * lean;
    p.blob(bx, by, bodya, bodyb, tilt, &|u, v| Some(coat(s, lk, u, v, bx + u * bodya, by + v * bodyb)));
    // Thigh.
    p.blob(hip_x + h * 0.02, hip_y + h * 0.02, h * 0.14, h * 0.11, 0.0, &|_, v| Some(if v > 0.5 { s.belly } else { s.back }));
    // Near leg: shank to heel, the foot along the ground.
    p.limb(hip_x, hip_y, knee_x, knee_y, (h * 0.1).max(1.5), (h * 0.05).max(1.0), s.back);
    p.limb(knee_x, knee_y, heel_x, fy, 1.2, 1.0, s.back);
    p.limb(heel_x, fy - 0.5, toe_x, fy - 0.5, 1.4, 1.0, shade(s.back, 0.85));
    // Head and neck on top.
    let (nx, ny) = (bx + bodya * 0.75 * lean.max(0.4), by - bodya * 0.7 + lean * h * 0.08);
    let hl = s.head * m;
    let hh = s.head_h * m;
    let (hx, hy) = if lk.pose == Pose::Graze { (nx + hl * 0.6, -hh * 0.6) } else { (nx + hl * 0.3, ny - hh * 0.4) };
    p.limb(nx - 1.0, ny + 1.0, hx - hl * 0.2, hy, (h * 0.07).max(1.4), (h * 0.06).max(1.2), s.back);
    p.blob(hx, hy, hl * 0.5, hh * 0.45, 0.25, &|u, v| Some(if u > 0.6 { shade(s.back, 0.8) } else if v > 0.3 { s.belly } else { s.back }));
    p.eye(hx + hl * 0.05, hy - hh * 0.15, rgb(0x10, 0x0c, 0x0a), eyeshine(s));
    let el = s.ear * m;
    p.limb(hx - hl * 0.3, hy - hh * 0.3, hx - hl * 0.45, hy - hh * 0.3 - el, 1.4, 1.0, s.back);
    // Short arms held in front (on the ground when grazing).
    let (ax, ay) = (nx + 1.0, ny + h * 0.12);
    if lk.pose == Pose::Graze {
        p.limb(ax, ay, ax + h * 0.12, -0.5, 1.0, 1.0, shade(s.back, 0.9));
    } else {
        p.limb(ax, ay, ax + h * 0.08, ay + h * 0.1, 1.0, 1.0, shade(s.back, 0.9));
    }
}

// --- the life --------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    Off,
    Graze,
    Travel,
    Drink,
    Rest,
    Flee,
    /// Going to ground / off the screen; off once out of sight.
    Leave,
    /// Hunters: walking their round.
    Prowl,
    Stalk,
    Chase,
}

#[derive(Clone, Copy, Debug)]
struct Group {
    kind: Beast,
    mode: Mode,
    first: u8,
    n: u8,
    /// Where the group is headed (tile space).
    gx: f32,
    gy: f32,
    /// Seconds left in the mode.
    t: f32,
    /// Threat to run from (tile space).
    fx: f32,
    fy: f32,
    /// The group a hunter is after (or that is after it).
    other: u8,
    /// The day it last drank (clock days), so a herd drinks once a twilight.
    drank: i32,
    /// Seconds since the group came out.
    age: f32,
}

impl Group {
    const fn blank() -> Self {
        Group { kind: Beast::RedDeer, mode: Mode::Off, first: 0, n: 0, gx: 0.0, gy: 0.0, t: 0.0, fx: 0.0, fy: 0.0, other: 255, drank: -1, age: 0.0 }
    }
}

#[derive(Clone, Copy, Debug)]
struct Mob {
    group: u8,
    on: bool,
    x: f32,
    y: f32,
    /// Where it is walking to (tile space).
    tx: f32,
    ty: f32,
    /// Speed it moves at now (m/s) and its gait.
    speed: f32,
    gait: Gait,
    pose: Pose,
    /// Seconds until it picks a new spot / pose.
    t: f32,
    phase: f32,
    face: f32,
    tilt: f32,
    young: bool,
    male: bool,
    /// Moved this step (screen velocity, px/s).
    svx: f32,
    svy: f32,
    z: i32,
    prev: Rect,
    /// A way round an obstacle: the heading's turn (radians) and how long
    /// it is kept.
    detour: f32,
    detour_t: f32,
    /// Round 5: monkeys and trees. 0 on the ground, 1 going to a tree (`tx`,
    /// `ty`), 2 climbing up, 3 sitting in the crown, 4 climbing down; how high
    /// up the trunk it is (px), and how long it stays up.
    perch: u8,
    climb: f32,
    hold: f32,
    /// How high this tree's crown starts (px).
    top: f32,
    /// Round 6: the tree as drawn: its height over the trunk's foot (px; 0
    /// not measured yet, -1 could not be), -1 for a palm, the trunk's x.
    crown: (f32, f32, f32),
}

impl Mob {
    const fn blank() -> Self {
        Mob {
            group: 255,
            on: false,
            x: 0.0,
            y: 0.0,
            tx: 0.0,
            ty: 0.0,
            speed: 0.0,
            gait: Gait::Still,
            pose: Pose::Stand,
            t: 0.0,
            phase: 0.0,
            face: 1.0,
            tilt: 0.0,
            young: false,
            male: false,
            svx: 0.0,
            svy: 0.0,
            z: 0,
            prev: Rect::EMPTY,
            detour: 0.0,
            detour_t: 0.0,
            perch: 0,
            climb: 0.0,
            hold: 0.0,
            top: 0.0,
            crown: (0.0, 0.0, 0.0),
        }
    }
}

/// The frame the layer draws into: where on the map is seen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub ox: f32,
    pub oy: f32,
    pub w: f32,
    pub h: f32,
    /// The land line (no ground animal above it).
    pub top: f32,
}

impl View {
    fn screen(&self, x: f32, y: f32, z: f32) -> (f32, f32) {
        let hw = map::iso_consts::half_w() as f32;
        let hh = map::iso_consts::half_h() as f32;
        (self.ox + (x - y) * hw, self.oy + (x + y) * hh - z)
    }

    fn sees(&self, x: f32, y: f32, z: f32, margin: f32) -> bool {
        let (sx, sy) = self.screen(x, y, z);
        sx > margin && sx < self.w - margin && sy > self.top + margin * 0.5 && sy < self.h - margin * 0.5
    }
}

/// The land wildlife.
pub struct Land {
    mobs: [Mob; LAND_POOL],
    groups: [Group; GROUPS],
    roster: &'static [(Beast, u8)],
    /// Open land to spawn on, and the shore (land beside water) to drink at.
    open: Vec<(i16, i16)>,
    shore: Vec<(i16, i16)>,
    rng: Rng,
    view: Option<View>,
    threats: [(f32, f32, u8); THREATS],
    threat_n: usize,
    spawn_t: f32,
    /// Real seconds before any hunt (a floor under the game-hour rate).
    hunt_t: f32,
    /// Round 6: chases about once a game hour per wood. Each tile's wood
    /// (round 7: open land away from the woods is split into areas about a
    /// mid wood's size, each a "wood" of its own with its own clock; 0 only
    /// off the map), the game hour each wood last saw a hunt start (NaN: not
    /// yet seen), and the hunts started per wood.
    wood: Vec<u16>,
    wood_w: i32,
    /// Round 7: labels 1..woods_n are woods (with their 10-tile skirts), the
    /// rest open-land areas; and the open areas' side in tiles.
    woods_n: usize,
    area_side: i32,
    last_hunt: Vec<f64>,
    pub(crate) hunts: Vec<u32>,
    wood_day: i32,
    /// Clock: hour of day, the day count, sunrise and sunset, month (0..11 in
    /// the northern-hemisphere band: spring = 2..=4).
    tod: f32,
    day: i32,
    sun: (f32, f32),
    band_month: u32,
    biome: map::Biome,
    time: f32,
    tint: [f32; 3],
    moon: f32,
    /// Round 7: the weather on the coats: how soaked (0..1) and how much
    /// snow has settled on the backs (0..1), and what the sky is doing now.
    coat_wet: f32,
    coat_snow: f32,
    rain_now: f32,
    snow_now: f32,
    temp_c: f32,
    /// Painted boxes of the last draw, and the swept boxes (damage).
    pub(crate) boxes: [Rect; LAND_POOL],
    pub(crate) box_n: usize,
    pub(crate) dirt: [Rect; LAND_POOL * 2],
    pub(crate) dirt_n: usize,
    /// For the physics test: the worst place an animal ever stood.
    pub(crate) violations: u32,
    /// Round 6: monkeys in the crowns, pixels painted and hidden by leaves.
    pub leaf_stats: (u32, u32),
}

/// Open land a land animal may stand on.
pub fn open_tile(map: &TileMap, obstacles: &[CityObj], x: i32, y: i32) -> bool {
    if !map.in_bounds(x, y) {
        return false;
    }
    let t = map.at(x, y);
    if t.is_water() || t.relief() > 1 {
        return false;
    }
    // No streets, pavements, bridges or paving: the busy town is avoided.
    if t.kind.is_lane() || matches!(t.kind, Kind::Sidewalk | Kind::Paved | Kind::Road | Kind::Bridge) {
        return false;
    }
    // A tile's clearance round every building: an animal right beside a wall
    // would be drawn against the building's far-corner painter key, and wild
    // animals keep off the doorsteps anyway.
    !obstacles.iter().any(|o| x >= o.x - 1 && x < o.x + o.w + 1 && y >= o.y - 1 && y < o.y + o.h + 1)
}

impl Land {
    pub fn new(seed: u64, map: &TileMap, realm: Realm) -> Self {
        let mut open = Vec::new();
        let mut shore = Vec::new();
        for y in 0..map.h {
            for x in 0..map.w {
                if !open_tile(map, &[], x, y) {
                    continue;
                }
                open.push((x as i16, y as i16));
                let wet = [(1, 0), (-1, 0), (0, 1), (0, -1)].iter().any(|(dx, dy)| map.get(x + dx, y + dy).is_some_and(|t| t.is_water()));
                if wet {
                    shore.push((x as i16, y as i16));
                }
            }
        }
        Land {
            mobs: [Mob::blank(); LAND_POOL],
            groups: [Group::blank(); GROUPS],
            roster: crate::beasts::roster(map.biome, realm),
            open,
            shore,
            rng: Rng::new(seed ^ 0x1A4D_B3A5),
            view: None,
            threats: [(0.0, 0.0, 0); THREATS],
            threat_n: 0,
            spawn_t: 0.0,
            hunt_t: 120.0,
            wood: Vec::new(),
            wood_w: map.w,
            woods_n: 0,
            area_side: 0,
            last_hunt: Vec::new(),
            hunts: Vec::new(),
            wood_day: i32::MIN,
            tod: 12.0,
            day: 0,
            sun: (6.0, 20.0),
            band_month: 5,
            biome: map.biome,
            time: 0.0,
            tint: [1.0; 3],
            moon: 0.0,
            coat_wet: 0.0,
            coat_snow: 0.0,
            rain_now: 0.0,
            snow_now: 0.0,
            temp_c: 12.0,
            boxes: [Rect::EMPTY; LAND_POOL],
            box_n: 0,
            dirt: [Rect::EMPTY; LAND_POOL * 2],
            dirt_n: 0,
            violations: 0,
            leaf_stats: (0, 0),
        }
    }

    /// The place changed (a region set): pick this land's animals for it.
    pub fn set_realm(&mut self, realm: Realm) {
        let r = crate::beasts::roster(self.biome, realm);
        if !std::ptr::eq(r, self.roster) {
            self.roster = r;
            for g in self.groups.iter_mut() {
                if g.mode != Mode::Off {
                    g.mode = Mode::Leave;
                }
            }
        }
    }

    pub fn set_season(&mut self, band_month: u32, sun: (f32, f32)) {
        self.band_month = band_month % 12;
        self.sun = sun;
    }

    pub fn set_view(&mut self, v: View) {
        self.view = Some(v);
    }

    /// Round 5: the moon's light on the animals: its height (degrees) and
    /// the lit fraction of its disc.
    pub fn set_moon(&mut self, alt_deg: f32, illum: f32) {
        self.moon = ((alt_deg / 25.0).clamp(0.0, 1.0) * illum.clamp(0.0, 1.0)).sqrt();
    }

    /// Round 7: the weather on the land animals: rain and snowfall (0..1,
    /// as the scene draws them) and the air temperature. The coats soak and
    /// dry, and snow settles and melts, over real time in [`Self::update`].
    pub fn set_weather(&mut self, rain: f32, snow: f32, temp_c: f32) {
        self.rain_now = rain.clamp(0.0, 1.0);
        self.snow_now = snow.clamp(0.0, 1.0);
        self.temp_c = temp_c;
    }

    /// Round 7: the coats as they are now (soaked, snow on the back), and
    /// set them outright (shot tools, tests).
    pub fn coat_weather(&self) -> (f32, f32) {
        (self.coat_wet, self.coat_snow)
    }

    pub fn set_coat_weather(&mut self, wet: f32, snow: f32) {
        self.coat_wet = wet.clamp(0.0, 1.0);
        self.coat_snow = snow.clamp(0.0, 1.0);
    }

    /// Round 7: soak and dry, settle and melt. A coat is soaked in a couple
    /// of minutes of steady rain and takes about half an hour to dry; snow
    /// builds on a back over about five minutes of steady snowfall, stays
    /// while it is freezing (slowly shaken off), and melts in a few minutes
    /// above freezing. Real seconds: the weather the screen shows.
    /// Round 7: the coat weather alone, a step on (shot tools: a while in
    /// this weather without moving the animals).
    pub fn weather_only_step(&mut self, dt: f32) {
        self.weather_step(dt);
    }

    fn weather_step(&mut self, dt: f32) {
        let rain_soak = if self.rain_now > 0.05 { 0.45 + 0.55 * self.rain_now } else { 0.0 };
        if rain_soak > self.coat_wet {
            self.coat_wet = (self.coat_wet + dt / 120.0 * (0.5 + self.rain_now)).min(rain_soak);
        } else {
            let dry = if self.temp_c > 15.0 { 1200.0 } else { 1800.0 };
            self.coat_wet = (self.coat_wet - dt / dry).max(rain_soak);
        }
        let freezing = self.temp_c < 1.0;
        if self.snow_now > 0.05 && freezing {
            self.coat_snow = (self.coat_snow + dt / 300.0 * (0.4 + self.snow_now)).min(1.0);
        } else {
            let melt = if freezing { 1800.0 } else { 240.0 };
            self.coat_snow = (self.coat_snow - dt / melt).max(0.0);
            // Melting snow wets the coat.
            if !freezing && self.coat_snow > 0.0 {
                self.coat_wet = self.coat_wet.max(0.4 * self.coat_snow.min(1.0) + 0.2);
            }
        }
    }

    pub fn set_tint(&mut self, t: [f32; 3]) {
        self.tint = t;
    }

    /// People, vehicles and fire this frame (tile space; `kind` 0 a person or
    /// a car, 1 fire). Copies at most [`THREATS`].
    pub fn set_threats(&mut self, pts: &[(f32, f32, u8)]) {
        self.threat_n = pts.len().min(THREATS);
        self.threats[..self.threat_n].copy_from_slice(&pts[..self.threat_n]);
    }

    pub fn active(&self) -> bool {
        self.mobs.iter().any(|m| m.on)
    }

    /// (species, tile x, tile y) of every animal out (tests, the shot tools).
    pub fn positions(&self) -> impl Iterator<Item = (Beast, f32, f32)> + '_ {
        self.mobs.iter().filter(|m| m.on).map(|m| (self.groups[m.group as usize].kind, m.x, m.y))
    }

    /// What each animal out is doing (shot tools): species, mode name, pose,
    /// gait, screen point.
    pub fn report(&self) -> impl Iterator<Item = (Beast, &'static str, Pose, Gait, f32, f32)> + '_ {
        self.mobs.iter().filter(|m| m.on).map(|m| {
            let g = &self.groups[m.group as usize];
            let (sx, sy) = self.view.map_or((0.0, 0.0), |v| v.screen(m.x, m.y, m.z as f32));
            (g.kind, mode_name(g.mode), m.pose, m.gait, sx, sy)
        })
    }

    /// Round 5: screen points of the monkeys up a tree (perch 2..4) and how
    /// high each is (shot tools, tests).
    pub fn climbers(&self) -> impl Iterator<Item = (f32, f32, f32, u8)> + '_ {
        self.mobs.iter().filter(|m| m.on && m.perch >= 2).map(|m| {
            let (sx, sy) = self.view.map_or((0.0, 0.0), |v| v.screen(m.x, m.y, m.z as f32 + m.climb));
            (sx, sy, m.climb, m.perch)
        })
    }

    /// Round 7: the tiles of the trees the monkeys are up (shot tools).
    pub fn climbed_trees(&self) -> impl Iterator<Item = (i32, i32)> + '_ {
        self.mobs.iter().filter(|m| m.on && m.perch >= 2).map(|m| (m.tx.floor() as i32, m.ty.floor() as i32))
    }

    /// Round 5: set a hunter group on a prey group now (shot tools, tests):
    /// it stalks, then rushes; the prey runs and gets away.
    pub fn start_hunt(&mut self, hunter: usize, prey: usize) {
        if hunter < GROUPS && prey < GROUPS && self.groups[hunter].mode != Mode::Off && self.groups[prey].mode != Mode::Off {
            let g = &mut self.groups[hunter];
            g.mode = Mode::Stalk;
            g.other = prey as u8;
            g.t = 40.0;
        }
    }

    /// Round 5: (mode name, tile centre) of a group (shot tools, tests).
    pub fn group_state(&self, gi: usize) -> Option<(&'static str, f32, f32)> {
        (gi < GROUPS && self.groups[gi].mode != Mode::Off).then(|| {
            let (x, y) = self.centre(gi);
            (mode_name(self.groups[gi].mode), x, y)
        })
    }

    /// Round 5: a group's members on screen (shot tools).
    pub fn group_screen(&self, gi: usize) -> impl Iterator<Item = (f32, f32)> + '_ {
        let g = self.groups[gi.min(GROUPS - 1)];
        (g.first as usize..(g.first + g.n) as usize).filter(move |&i| gi < GROUPS && self.mobs[i].on && self.mobs[i].group == gi as u8).map(move |i| {
            let m = &self.mobs[i];
            self.view.map_or((0.0, 0.0), |v| v.screen(m.x, m.y, m.z as f32))
        })
    }

    /// Bring a group of `kind` out at a tile (shot tools, tests). Returns the
    /// group index.
    pub fn spawn_at(&mut self, kind: Beast, x: i32, y: i32, map: &TileMap, obstacles: &[CityObj]) -> Option<usize> {
        self.spawn_group(kind, x as f32 + 0.5, y as f32 + 0.5, map, obstacles)
    }

    /// The land's animals and their weights.
    pub fn roster(&self) -> &'static [(Beast, u8)] {
        self.roster
    }

    /// An open spot in view, clear of streets and people (shot tools).
    pub fn pick_spot(&mut self, map: &TileMap, obstacles: &[CityObj]) -> Option<(f32, f32)> {
        self.pick_open(map, obstacles, None)
    }

    fn awake(&self, kind: Beast) -> bool {
        let h = self.tod;
        let (rise, set) = self.sun;
        let twilight = (h > rise - 1.5 && h < rise + 2.0) || (h > set - 2.0 && h < set + 1.5);
        let night = h < rise - 0.5 || h > set + 0.5;
        match kind.spec().hours {
            Hours::Day => !night,
            Hours::Twilight => twilight || (!night && self.rng_peek(kind) < 0.5) || (night && self.rng_peek(kind) < 0.3),
            Hours::Night => night || twilight,
            Hours::Any => true,
        }
    }

    /// A stable coin per species per day (so a twilight animal is out all
    /// afternoon or not at all, not flickering).
    fn rng_peek(&self, kind: Beast) -> f32 {
        hash(self.day, kind as i32, 0x99)
    }

    fn spawn_group(&mut self, kind: Beast, x: f32, y: f32, map: &TileMap, obstacles: &[CityObj]) -> Option<usize> {
        let gi = self.groups.iter().position(|g| g.mode == Mode::Off)?;
        let s = kind.spec();
        let want = if s.herd.0 == s.herd.1 { s.herd.0 } else { s.herd.0 + self.rng.usize((s.herd.1 - s.herd.0 + 1) as usize) as u8 };
        // Young in spring: grazers with a herd bring one or two.
        let spring = (2..=4).contains(&self.band_month);
        let young = if spring && s.role == Role::Grazer && s.herd.1 >= 2 { 1 + self.rng.usize(2) as u8 } else { 0 };
        let total = (want + young) as usize;
        // A run of free slots.
        let mut first = None;
        'find: for i in 0..LAND_POOL {
            if i + total > LAND_POOL {
                break;
            }
            for j in i..i + total {
                if self.mobs[j].group != 255 {
                    continue 'find;
                }
            }
            first = Some(i);
            break;
        }
        let first = first?;
        let mut placed = 0;
        for k in 0..total {
            // Round the centre, on open land.
            let mut spot = None;
            for _ in 0..12 {
                let r = (k as f32).sqrt() * 0.8 + self.rng.f32() * 0.6;
                let a = self.rng.f32() * PI * 2.0;
                let (px, py) = (x + a.cos() * r, y + a.sin() * r);
                if open_tile(map, obstacles, px.floor() as i32, py.floor() as i32) {
                    spot = Some((px, py));
                    break;
                }
            }
            let Some((px, py)) = spot else { continue };
            let m = &mut self.mobs[first + k];
            *m = Mob::blank();
            m.group = gi as u8;
            m.on = true;
            m.x = px;
            m.y = py;
            m.tx = px;
            m.ty = py;
            m.young = k >= want as usize;
            // Lionesses do the hunting: a hunting pride is mostly female.
            m.male = if s.coat == crate::beasts::Coat::Mane && s.role == Role::Hunter { self.rng.chance(0.2) } else { k == 0 || self.rng.chance(0.3) };
            m.face = if self.rng.chance(0.5) { 1.0 } else { -1.0 };
            m.phase = self.rng.f32();
            m.t = self.rng.range_f32(1.0, 6.0);
            m.pose = if self.rng.chance(0.6) { Pose::Graze } else { Pose::Stand };
            m.z = map.ground_px(px, py);
            placed += 1;
        }
        if placed == 0 {
            for k in 0..total {
                self.mobs[first + k].group = 255;
            }
            return None;
        }
        self.groups[gi] = Group {
            kind,
            mode: if s.role == Role::Hunter { Mode::Prowl } else { Mode::Graze },
            first: first as u8,
            n: total as u8,
            gx: x,
            gy: y,
            t: self.rng.range_f32(30.0, 90.0),
            fx: 0.0,
            fy: 0.0,
            other: 255,
            drank: -1,
            age: 0.0,
        };
        Some(gi)
    }

    /// A random open tile on screen, away from people and the streets.
    fn pick_open(&mut self, map: &TileMap, obstacles: &[CityObj], near: Option<(f32, f32, f32)>) -> Option<(f32, f32)> {
        if self.open.is_empty() {
            return None;
        }
        let view = self.view;
        for _ in 0..40 {
            let (x, y) = match near {
                Some((cx, cy, r)) => {
                    let a = self.rng.f32() * PI * 2.0;
                    let d = r * (0.4 + 0.6 * self.rng.f32());
                    (cx + a.cos() * d, cy + a.sin() * d)
                }
                None => {
                    let (x, y) = self.open[self.rng.usize(self.open.len())];
                    (x as f32 + 0.5, y as f32 + 0.5)
                }
            };
            let (ix, iy) = (x.floor() as i32, y.floor() as i32);
            if !open_tile(map, obstacles, ix, iy) {
                continue;
            }
            if let Some(v) = view {
                if !v.sees(x, y, map.ground_px(x, y) as f32, 60.0) {
                    continue;
                }
            }
            // Two tiles clear of any street or building.
            let clear = (-2..=2).all(|dy| (-2..=2).all(|dx| open_tile(map, obstacles, ix + dx, iy + dy) || map.get(ix + dx, iy + dy).is_some_and(|t| t.is_water())));
            if !clear {
                continue;
            }
            if self.threatened(x, y, 6.0).is_some() {
                continue;
            }
            // Out in the open or at a wood's edge, where grazing is (and where
            // an animal is seen): not under a closed canopy.
            // A crown in the product view covers the tiles a few diagonals
            // behind it: keep the ground to the front clear too.
            let trees = (-1..=3).flat_map(|dy| (-1..=3).map(move |dx| (dx, dy))).filter(|&(dx, dy)| map.get(ix + dx, iy + dy).is_some_and(|t| t.prop.is_tree())).count();
            if trees > 1 || map.at(ix, iy).prop.is_tree() {
                continue;
            }
            return Some((x, y));
        }
        None
    }

    fn threatened(&self, x: f32, y: f32, r: f32) -> Option<(f32, f32)> {
        let mut best: Option<(f32, f32, f32)> = None;
        for &(tx, ty, kind) in &self.threats[..self.threat_n] {
            let rr = if kind == 1 { r * 1.6 } else { r };
            let d2 = (tx - x).powi(2) + (ty - y).powi(2);
            if d2 < rr * rr && best.is_none_or(|b| d2 < b.2) {
                best = Some((tx, ty, d2));
            }
        }
        best.map(|b| (b.0, b.1))
    }

    /// Step the layer. No allocation.
    pub fn update(&mut self, dt: f32, map: &TileMap, obstacles: &[CityObj], tod: f32) {
        let dt = dt.clamp(0.0, 0.1);
        if tod + 6.0 < self.tod {
            self.day += 1;
        }
        self.tod = tod;
        self.time += dt;
        self.weather_step(dt);
        if self.roster.is_empty() || self.view.is_none() {
            return;
        }
        // --- bring groups out -------------------------------------------------
        self.spawn_t -= dt;
        let out = self.groups.iter().filter(|g| g.mode != Mode::Off).count();
        let want_groups = 6;
        if self.spawn_t <= 0.0 {
            self.spawn_t = self.rng.range_f32(4.0, 12.0);
            if out < want_groups {
                // A weighted pick of an animal that is awake now; hunters
                // only with prey out, and one at a time.
                let total: u32 = self.roster.iter().map(|r| r.1 as u32).sum();
                let mut pick = self.rng.usize(total as usize) as u32;
                let mut kind = self.roster[0].0;
                for &(k, w) in self.roster {
                    if pick < w as u32 {
                        kind = k;
                        break;
                    }
                    pick -= w as u32;
                }
                let hunter = kind.spec().role == Role::Hunter;
                let prey_out = self.groups.iter().any(|g| g.mode != Mode::Off && g.kind.spec().role == Role::Grazer);
                let hunters_out = self.groups.iter().any(|g| g.mode != Mode::Off && g.kind.spec().role == Role::Hunter);
                let same = self.groups.iter().filter(|g| g.mode != Mode::Off && g.kind == kind).count();
                if self.awake(kind) && (!hunter || (prey_out && !hunters_out)) && same < 2 {
                    if let Some((x, y)) = self.pick_open(map, obstacles, None) {
                        self.spawn_group(kind, x, y, map, obstacles);
                    }
                }
            }
        }
        // --- the woods (relabelled once a game day: woods grow and burn) ------
        if self.wood_day != self.day {
            self.wood_day = self.day;
            self.label_woods(map);
        }
        // --- each group's mind ------------------------------------------------
        self.hunt_t -= dt;
        for gi in 0..GROUPS {
            if self.groups[gi].mode == Mode::Off {
                continue;
            }
            self.group_step(gi, dt, map, obstacles);
        }
        // --- each body ----------------------------------------------------------
        for i in 0..LAND_POOL {
            if !self.mobs[i].on {
                continue;
            }
            self.mob_step(i, dt, map, obstacles);
        }
        // Groups whose animals are all gone are free again.
        for gi in 0..GROUPS {
            let g = self.groups[gi];
            if g.mode == Mode::Off {
                continue;
            }
            let any = (g.first as usize..(g.first + g.n) as usize).any(|i| self.mobs[i].on);
            if !any {
                self.free_group(gi);
            }
        }
    }

    fn free_group(&mut self, gi: usize) {
        let g = self.groups[gi];
        for i in g.first as usize..(g.first + g.n) as usize {
            if self.mobs[i].group == gi as u8 {
                self.mobs[i].on = false;
                self.mobs[i].group = 255;
            }
        }
        for o in self.groups.iter_mut() {
            if o.other == gi as u8 {
                o.other = 255;
            }
        }
        self.groups[gi].mode = Mode::Off;
    }

    fn centre(&self, gi: usize) -> (f32, f32) {
        let g = &self.groups[gi];
        let (mut sx, mut sy, mut n) = (0.0, 0.0, 0.0);
        for i in g.first as usize..(g.first + g.n) as usize {
            let m = &self.mobs[i];
            if m.on && !m.young {
                sx += m.x;
                sy += m.y;
                n += 1.0;
            }
        }
        if n == 0.0 {
            (g.gx, g.gy)
        } else {
            (sx / n, sy / n)
        }
    }

    fn group_step(&mut self, gi: usize, dt: f32, map: &TileMap, obstacles: &[CityObj]) {
        let kind = self.groups[gi].kind;
        let s = kind.spec();
        let (cx, cy) = self.centre(gi);
        self.groups[gi].t -= dt;
        self.groups[gi].age += dt;
        let mode = self.groups[gi].mode;
        // Out of its hours: leave (go to ground, or off the screen).
        if !matches!(mode, Mode::Leave | Mode::Flee | Mode::Chase) && !self.awake(kind) && self.groups[gi].age > 20.0 {
            self.leave(gi, cx, cy, map, obstacles);
            return;
        }
        // Danger: people, cars, fire near the group; streets right beside.
        if !matches!(mode, Mode::Flee | Mode::Chase) {
            let shy = s.shy / TILE_M * 3.5;
            if let Some((tx, ty)) = self.threatened(cx, cy, shy) {
                self.flee(gi, cx, cy, tx, ty, map, obstacles);
                return;
            }
        }
        let g = self.groups[gi];
        match g.mode {
            Mode::Graze | Mode::Rest => {
                if g.t <= 0.0 {
                    // Down to the water at dawn and dusk, once.
                    let (rise, set) = self.sun;
                    let twilight = (self.tod > rise - 0.5 && self.tod < rise + 1.5) || (self.tod > set - 1.5 && self.tod < set + 0.5);
                    if twilight && g.drank != self.day && s.role != Role::Treeside && !self.shore.is_empty() {
                        if let Some((sx, sy)) = self.nearest_shore(cx, cy, 30.0) {
                            let gg = &mut self.groups[gi];
                            gg.gx = sx;
                            gg.gy = sy;
                            gg.mode = Mode::Travel;
                            gg.drank = self.day;
                            gg.t = 120.0;
                            gg.other = 254; // travelling to drink
                            return;
                        }
                    }
                    // Rest in the midday heat (the hot lands) and lie up at
                    // night if it is a day animal still out.
                    let hot = matches!(self.biome, map::Biome::Savanna | map::Biome::Desert | map::Biome::Tropical) && self.tod > 12.0 && self.tod < 15.0;
                    let rest = (hot && self.rng.chance(0.5)) || (g.mode == Mode::Graze && self.rng.chance(0.15));
                    let gg = &mut self.groups[gi];
                    if rest && gg.mode != Mode::Rest {
                        gg.mode = Mode::Rest;
                        gg.t = 60.0 + 60.0 * hash(gi as i32, self.day, 0x51);
                        return;
                    }
                    // Move on to new grazing a little way off.
                    if let Some((nx, ny)) = self.pick_open(map, obstacles, Some((cx, cy, 9.0))) {
                        let gg = &mut self.groups[gi];
                        gg.gx = nx;
                        gg.gy = ny;
                        gg.mode = Mode::Travel;
                        gg.t = 90.0;
                        gg.other = 255;
                    } else {
                        self.groups[gi].t = 20.0;
                        self.groups[gi].mode = Mode::Graze;
                    }
                }
            }
            Mode::Travel => {
                let arrived = (cx - g.gx).powi(2) + (cy - g.gy).powi(2) < 1.2;
                if arrived || g.t <= 0.0 {
                    let gg = &mut self.groups[gi];
                    if g.other == 254 && arrived {
                        gg.mode = Mode::Drink;
                        gg.t = 50.0 + 40.0 * hash(gi as i32, self.day, 0x52);
                    } else {
                        gg.mode = Mode::Graze;
                        gg.t = 40.0 + 80.0 * hash(gi as i32, self.day + 1, 0x53);
                    }
                    gg.other = 255;
                }
            }
            Mode::Drink => {
                if g.t <= 0.0 {
                    let gg = &mut self.groups[gi];
                    gg.mode = Mode::Graze;
                    gg.t = 20.0;
                }
            }
            Mode::Flee => {
                if g.t <= 0.0 {
                    let gg = &mut self.groups[gi];
                    gg.mode = Mode::Graze;
                    gg.t = 15.0 + 20.0 * hash(gi as i32, self.day, 0x54);
                    if gg.kind.spec().role == Role::Hunter {
                        gg.mode = Mode::Prowl;
                    }
                }
            }
            Mode::Leave => {
                // Off once no member can be seen (the members step toward the
                // goal; `mob_step` turns them off out of sight).
                if g.t <= 0.0 {
                    self.free_group(gi);
                }
            }
            Mode::Prowl => self.prowl(gi, cx, cy, map, obstacles),
            Mode::Stalk => {
                let Some(prey) = self.target(gi) else {
                    self.groups[gi].mode = Mode::Prowl;
                    return;
                };
                let (px, py) = self.centre(prey);
                self.groups[gi].gx = px;
                self.groups[gi].gy = py;
                let d = ((px - cx).powi(2) + (py - cy).powi(2)).sqrt();
                // The prey notices at about its flight distance, or the cat
                // rushes from close: the chase is on.
                if d < 5.0 || g.t <= 0.0 {
                    let gg = &mut self.groups[gi];
                    gg.mode = Mode::Chase;
                    gg.t = 6.0 + 4.0 * hash(gi as i32, self.day, 0x55);
                    self.flee(prey, px, py, cx, cy, map, obstacles);
                    self.groups[prey].t = 12.0;
                }
            }
            Mode::Chase => {
                let prey = self.target(gi);
                if let Some(prey) = prey {
                    let (px, py) = self.centre(prey);
                    // Round 5: never onto the prey. The hunter runs at a point
                    // two tiles short of the herd, and while it is close the
                    // herd keeps running (a new flight whenever the last one
                    // has run out), so the gap opens and the hunter gives up.
                    let d = ((px - cx).powi(2) + (py - cy).powi(2)).sqrt().max(0.01);
                    let (ux, uy) = ((px - cx) / d, (py - cy) / d);
                    self.groups[gi].gx = px - ux * 2.2;
                    self.groups[gi].gy = py - uy * 2.2;
                    if d < 5.0 {
                        let pg = self.groups[prey];
                        let spent = (pg.gx - px).powi(2) + (pg.gy - py).powi(2) < 4.0;
                        if pg.mode != Mode::Flee || spent {
                            self.flee(prey, px, py, cx, cy, map, obstacles);
                            self.groups[prey].t = 8.0;
                        }
                    }
                }
                if g.t <= 0.0 || prey.is_none() {
                    // The prey got away. The hunter gives up and walks off.
                    self.hunt_t = 240.0 + 200.0 * hash(gi as i32, self.day, 0x56);
                    self.leave(gi, cx, cy, map, obstacles);
                }
            }
            Mode::Off => {}
        }
    }

    /// The game clock in hours (days and the hour of day).
    fn game_hours(&self) -> f64 {
        self.day as f64 * 24.0 + self.tod as f64
    }

    /// Round 6: label the woods: connected stands of trees (8 tiles or more)
    /// and the land within 10 tiles of each (the nearest wood wins). Wood 0
    /// was the open land away from all of them, one clock for the lot; round
    /// 7 splits that open land into square areas about the size of a mid
    /// wood (the median wood's ground, skirt and all), each with its own
    /// clock, so a savanna is many hunting grounds and not one plain.
    fn label_woods(&mut self, map: &TileMap) {
        let (w, h) = (map.w, map.h);
        let n = (w * h).max(0) as usize;
        let mut lab = vec![0u16; n];
        let mut next = 1u16;
        let mut stack: Vec<(i32, i32)> = Vec::new();
        let mut members: Vec<(i32, i32)> = Vec::new();
        let tree = |x: i32, y: i32| map.get(x, y).is_some_and(|t| t.prop.is_tree() && !t.is_water());
        for y in 0..h {
            for x in 0..w {
                if lab[(y * w + x) as usize] != 0 || !tree(x, y) {
                    continue;
                }
                members.clear();
                stack.push((x, y));
                lab[(y * w + x) as usize] = 255;
                while let Some((px, py)) = stack.pop() {
                    members.push((px, py));
                    for dy in -1..=1 {
                        for dx in -1..=1 {
                            let (qx, qy) = (px + dx, py + dy);
                            if qx >= 0 && qy >= 0 && qx < w && qy < h && lab[(qy * w + qx) as usize] == 0 && tree(qx, qy) {
                                lab[(qy * w + qx) as usize] = 255;
                                stack.push((qx, qy));
                            }
                        }
                    }
                }
                let id = if members.len() >= 8 && next < 60000 {
                    next += 1;
                    next - 1
                } else {
                    u16::MAX // a few trees: not a wood
                };
                for &(px, py) in &members {
                    lab[(py * w + px) as usize] = id;
                }
            }
        }
        for v in lab.iter_mut() {
            if *v == u16::MAX {
                *v = 0;
            }
        }
        // Spread each wood's label 10 tiles out over the land (breadth first).
        let mut q: std::collections::VecDeque<(i32, i32, u8)> = (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).filter(|&(x, y)| lab[(y * w + x) as usize] != 0).map(|(x, y)| (x, y, 0u8)).collect();
        while let Some((x, y, d)) = q.pop_front() {
            if d >= 10 {
                continue;
            }
            let l = lab[(y * w + x) as usize];
            for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                let (qx, qy) = (x + dx, y + dy);
                if qx >= 0 && qy >= 0 && qx < w && qy < h && lab[(qy * w + qx) as usize] == 0 {
                    lab[(qy * w + qx) as usize] = l;
                    q.push_back((qx, qy, d + 1));
                }
            }
        }
        // Round 7: the open land, in squares about a mid wood's size. A
        // square's id depends only on where it is, so a square cut in two by
        // a wood's skirt is still one area with one clock.
        let woods_n = next as usize - 1;
        let mut ground = vec![0u32; next as usize];
        for &v in &lab {
            if v != 0 {
                ground[v as usize] += 1;
            }
        }
        let mut sizes: Vec<u32> = ground[1..].to_vec();
        sizes.sort_unstable();
        let side = match sizes.get(sizes.len() / 2) {
            Some(&a) => ((a as f32).sqrt().round() as i32).clamp(14, 40),
            None => AREA_SIDE_DEFAULT,
        };
        let cols = (w + side - 1) / side;
        let mut cell_id: std::collections::HashMap<i32, u16> = std::collections::HashMap::new();
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) as usize;
                if lab[i] == 0 {
                    let cell = (y / side) * cols + x / side;
                    let id = *cell_id.entry(cell).or_insert_with(|| {
                        next = next.saturating_add(1);
                        next - 1
                    });
                    lab[i] = id;
                }
            }
        }
        let woods = next as usize;
        self.woods_n = woods_n;
        self.area_side = side;
        if self.last_hunt.len() != woods {
            // New woods (or the first look): every clock unseen again.
            self.last_hunt = vec![f64::NAN; woods];
            self.hunts = vec![0; woods];
        }
        self.wood = lab;
        self.wood_w = w;
    }

    /// Which wood or open area a point (tile space) is in; 0 off the map.
    pub fn wood_at(&self, x: f32, y: f32) -> usize {
        let (ix, iy) = (x.floor() as i32, y.floor() as i32);
        if ix < 0 || iy < 0 || ix >= self.wood_w {
            return 0;
        }
        self.wood.get((iy * self.wood_w + ix) as usize).map_or(0, |v| *v as usize)
    }

    /// Round 7: whether a label from [`Self::wood_at`] is an open-land area
    /// (not a wood), and the open areas' side in tiles.
    pub fn is_open_area(&self, label: usize) -> bool {
        label > self.woods_n
    }

    pub fn area_side(&self) -> i32 {
        self.area_side
    }

    /// Round 7: the number of woods and of open-land areas.
    pub fn woods_and_areas(&self) -> (usize, usize) {
        (self.woods_n, self.last_hunt.len().saturating_sub(self.woods_n + 1))
    }

    /// Whether a wood is due a hunt: about a game hour since its last (0.8
    /// to 1.25 h, varied per hunt); a wood first seen now gets its first
    /// within the hour.
    fn hunt_due(&mut self, wood: usize) -> bool {
        let now = self.game_hours();
        let Some(&last) = self.last_hunt.get(wood) else { return true };
        let n = self.hunts.get(wood).copied().unwrap_or(0);
        if last.is_nan() {
            // As if the last hunt had been a random part of an hour ago.
            self.last_hunt[wood] = now - hash(wood as i32, self.day, 0x5a) as f64;
            return false;
        }
        let gap = 0.8 + 0.45 * hash(wood as i32, n as i32, 0x5b) as f64;
        now - last >= gap
    }

    /// Round 6: hunts started so far, per wood or open area (round 7; 0 off
    /// the map).
    pub fn hunts_by_wood(&self) -> &[u32] {
        &self.hunts
    }

    fn target(&self, gi: usize) -> Option<usize> {
        let o = self.groups[gi].other;
        ((o as usize) < GROUPS && self.groups[o as usize].mode != Mode::Off).then_some(o as usize)
    }

    fn prowl(&mut self, gi: usize, cx: f32, cy: f32, map: &TileMap, obstacles: &[CityObj]) {
        let g = self.groups[gi];
        // A hunt now and then, at the hunter's hours, on grazers in sight:
        // about once a game hour in any one wood (round 6), never sooner than
        // the real-time floor.
        let wood = self.wood_at(cx, cy);
        if self.hunt_t <= 0.0 && self.hunt_due(wood) {
            let mut best: Option<(usize, f32)> = None;
            for (oi, o) in self.groups.iter().enumerate() {
                if oi == gi || o.mode == Mode::Off || o.kind.spec().role != Role::Grazer || matches!(o.mode, Mode::Flee | Mode::Leave) {
                    continue;
                }
                // Prey of its size: a fox does not hunt a moose.
                if o.kind.spec().sh > g.kind.spec().sh * 2.6 {
                    continue;
                }
                let (ox, oy) = self.centre(oi);
                let d = ((ox - cx).powi(2) + (oy - cy).powi(2)).sqrt();
                if d < 20.0 && best.is_none_or(|b| d < b.1) {
                    best = Some((oi, d));
                }
            }
            if let Some((oi, _)) = best {
                let now = self.game_hours();
                if let Some(l) = self.last_hunt.get_mut(wood) {
                    *l = now;
                }
                if let Some(h) = self.hunts.get_mut(wood) {
                    *h += 1;
                }
                let gg = &mut self.groups[gi];
                gg.mode = Mode::Stalk;
                gg.other = oi as u8;
                gg.t = 40.0;
                return;
            }
        }
        if g.t <= 0.0 || (cx - g.gx).powi(2) + (cy - g.gy).powi(2) < 1.0 {
            if let Some((nx, ny)) = self.pick_open(map, obstacles, Some((cx, cy, 8.0))) {
                let gg = &mut self.groups[gi];
                gg.gx = nx;
                gg.gy = ny;
                gg.t = 40.0;
            } else {
                self.groups[gi].t = 10.0;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn flee(&mut self, gi: usize, cx: f32, cy: f32, tx: f32, ty: f32, map: &TileMap, obstacles: &[CityObj]) {
        let (dx, dy) = (cx - tx, cy - ty);
        let l = (dx * dx + dy * dy).sqrt().max(0.01);
        let (ux, uy) = (dx / l, dy / l);
        // The clearest way out within 50 degrees of straight away.
        let mut goal = (cx + ux * 12.0, cy + uy * 12.0);
        let view = self.view;
        for k in [0.0f32, 0.5, -0.5, 0.9, -0.9, 1.4, -1.4] {
            let (c, s) = (k.cos(), k.sin());
            let (vx, vy) = (ux * c - uy * s, ux * s + uy * c);
            let ok = (1..=8).all(|step| open_tile(map, obstacles, (cx + vx * step as f32 * 1.5).floor() as i32, (cy + vy * step as f32 * 1.5).floor() as i32));
            // Away, but not over the horizon or off the frame: the run is
            // seen (a hunt's chase can still leave the screen).
            let seen = view.is_none_or(|v| v.sees(cx + vx * 12.0, cy + vy * 12.0, 0.0, 80.0));
            if ok && seen {
                goal = (cx + vx * 12.0, cy + vy * 12.0);
                break;
            }
        }
        let g = &mut self.groups[gi];
        g.mode = Mode::Flee;
        g.gx = goal.0;
        g.gy = goal.1;
        g.fx = tx;
        g.fy = ty;
        g.t = 7.0 + 3.0 * hash(gi as i32, self.day, 0x57);
    }

    fn leave(&mut self, gi: usize, cx: f32, cy: f32, map: &TileMap, obstacles: &[CityObj]) {
        // Toward the nearest screen edge, through open land.
        let goal = match self.view {
            Some(v) => {
                let (sx, _) = v.screen(cx, cy, 0.0);
                // Left or right off the frame along the map axis that points there.
                if sx < v.w * 0.5 { (cx - 30.0, cy + 30.0) } else { (cx + 30.0, cy - 30.0) }
            }
            None => (cx + 30.0, cy),
        };
        let _ = (map, obstacles);
        let g = &mut self.groups[gi];
        g.mode = Mode::Leave;
        g.gx = goal.0;
        g.gy = goal.1;
        g.t = 90.0;
    }

    fn nearest_shore(&self, x: f32, y: f32, r: f32) -> Option<(f32, f32)> {
        let mut best: Option<(f32, f32, f32)> = None;
        for &(sx, sy) in &self.shore {
            let (fx, fy) = (sx as f32 + 0.5, sy as f32 + 0.5);
            let d2 = (fx - x).powi(2) + (fy - y).powi(2);
            if d2 < r * r && best.is_none_or(|b| d2 < b.2) {
                if let Some(v) = self.view {
                    if !v.sees(fx, fy, 0.0, 60.0) {
                        continue;
                    }
                }
                best = Some((fx, fy, d2));
            }
        }
        best.map(|b| (b.0, b.1))
    }

    fn mob_step(&mut self, i: usize, dt: f32, map: &TileMap, obstacles: &[CityObj]) {
        let gi = self.mobs[i].group as usize;
        let g = self.groups[gi];
        let s = g.kind.spec();
        let mut m = self.mobs[i];
        m.t -= dt;
        // Round 5: a monkey up a tree climbs, sits in the crown and comes
        // down again; it stays up while the troop is frightened, and comes
        // down when the troop leaves.
        if s.plan == Plan::Ape && m.perch >= 2 {
            let top = m.top.max(4.0);
            let rate = 0.9 * px_per_m();
            match m.perch {
                2 => {
                    m.climb = (m.climb + rate * dt).min(top);
                    m.phase = (m.phase + dt * 1.6).rem_euclid(1.0);
                    m.pose = Pose::Climb;
                    if m.climb >= top {
                        m.perch = 3;
                        m.hold = self.rng.range_f32(12.0, 40.0);
                    }
                }
                3 => {
                    m.pose = Pose::Lie;
                    m.hold -= dt;
                    if (m.hold <= 0.0 && g.mode != Mode::Flee) || g.mode == Mode::Leave {
                        m.perch = 4;
                    }
                }
                _ => {
                    m.climb = (m.climb - rate * 1.3 * dt).max(0.0);
                    m.phase = (m.phase + dt * 2.0).rem_euclid(1.0);
                    m.pose = Pose::Climb;
                    if m.climb <= 0.0 {
                        m.perch = 0;
                        m.pose = Pose::Stand;
                        m.t = self.rng.range_f32(2.0, 6.0);
                    }
                }
            }
            m.gait = Gait::Still;
            m.speed = 0.0;
            m.svx = 0.0;
            m.svy = 0.0;
            m.z = map.ground_px(m.x, m.y);
            self.mobs[i] = m;
            return;
        }
        // A monkey picks a tree near it now and then (and at once when the
        // troop takes fright).
        if s.plan == Plan::Ape && m.perch == 0 && !m.young {
            let frightened = g.mode == Mode::Flee;
            if frightened || (g.mode == Mode::Graze && m.t <= 0.0 && self.rng.chance(0.35)) {
                if let Some((tx, ty)) = nearest_tree(map, m.x, m.y, 3) {
                    m.perch = 1;
                    // Just in front of the trunk.
                    m.tx = tx as f32 + 0.62;
                    m.ty = ty as f32 + 0.62;
                    m.t = 20.0;
                }
            }
        }
        if m.perch == 1 && (g.mode == Mode::Leave || m.t <= 0.0) {
            m.perch = 0;
        }
        // Where this one wants to be, and how fast.
        let k = (i - g.first as usize) as f32;
        // Herd spacing by body length: an elephant needs more room than a roe.
        let room = (s.len / TILE_M * 1.1).max(0.55);
        let slot = (k * 2.39996, (k + 1.0).sqrt() * room);
        let (ox, oy) = (slot.0.cos() * slot.1, slot.0.sin() * slot.1);
        let (mut want, mut speed, mut pose) = (None, 0.0f32, m.pose);
        match g.mode {
            Mode::Graze => {
                // Pick a spot near the herd now and then; graze or look up.
                if m.t <= 0.0 {
                    m.t = self.rng.range_f32(3.0, 9.0);
                    if self.rng.chance(0.45) {
                        let (cx, cy) = (g.gx + ox, g.gy + oy);
                        m.tx = cx + self.rng.range_f32(-1.2, 1.2);
                        m.ty = cy + self.rng.range_f32(-1.2, 1.2);
                    }
                    pose = if self.rng.chance(0.7) { Pose::Graze } else if self.rng.chance(0.5) { Pose::Alert } else { Pose::Stand };
                }
                if (m.tx - m.x).powi(2) + (m.ty - m.y).powi(2) > 0.04 {
                    want = Some((m.tx, m.ty));
                    speed = s.walk * 0.8;
                }
            }
            Mode::Prowl => {
                want = Some((g.gx + ox, g.gy + oy));
                speed = s.walk;
                pose = Pose::Stand;
            }
            Mode::Travel => {
                want = Some((g.gx + ox, g.gy + oy));
                speed = s.walk * if m.young { 1.1 } else { 1.0 };
                pose = Pose::Stand;
            }
            Mode::Drink => {
                // To the water's edge, head down.
                want = Some((g.gx + ox * 0.6, g.gy + oy * 0.6));
                speed = s.walk * 0.7;
                pose = Pose::Drink;
            }
            Mode::Rest => {
                pose = if m.t > 0.0 && m.pose == Pose::Lie { Pose::Lie } else if self.rng.chance(0.02) { Pose::Lie } else { m.pose };
                if m.t <= 0.0 {
                    m.t = self.rng.range_f32(10.0, 30.0);
                    pose = Pose::Lie;
                }
            }
            Mode::Flee => {
                want = Some((g.gx + ox * 1.5, g.gy + oy * 1.5));
                speed = s.run * if m.young { 0.8 } else { 1.0 } * (0.85 + 0.15 * hash(i as i32, 0, 0x61));
                pose = Pose::Stand;
            }
            Mode::Leave => {
                want = Some((g.gx + ox, g.gy + oy));
                speed = s.trot * 0.8;
                pose = Pose::Stand;
            }
            Mode::Stalk => {
                want = Some((g.gx, g.gy));
                speed = s.walk * 0.5;
                pose = Pose::Stalk;
            }
            Mode::Chase => {
                // Fast, but never onto the prey: it slows when close. A
                // pack runs spread out.
                want = Some((g.gx + ox * 0.6, g.gy + oy * 0.6));
                let close = self.target(gi).map(|p| {
                    let (px, py) = self.centre(p);
                    ((px - m.x).powi(2) + (py - m.y).powi(2)).sqrt()
                });
                speed = s.run * if close.is_some_and(|d| d < 2.5) { 0.6 } else { 0.95 };
                pose = Pose::Stand;
            }
            Mode::Off => {}
        }
        // Round 5: a hunter never closes on a single animal of the herd: it
        // pulls up a tile and a half short of the nearest one.
        if matches!(g.mode, Mode::Chase | Mode::Stalk) {
            if let Some(pi) = self.target(gi) {
                let pg = self.groups[pi];
                let near = (pg.first as usize..(pg.first + pg.n) as usize)
                    .filter(|&j| self.mobs[j].on && self.mobs[j].group == pi as u8)
                    .map(|j| (self.mobs[j].x - m.x).powi(2) + (self.mobs[j].y - m.y).powi(2))
                    .fold(f32::MAX, f32::min);
                if near < 1.5 * 1.5 {
                    want = None;
                    speed = 0.0;
                }
            }
        }
        // A young one keeps to its mother's side.
        if m.young {
            if let Some(mi) = (g.first as usize..i).find(|&j| self.mobs[j].on && !self.mobs[j].young) {
                let mo = self.mobs[mi];
                if (mo.x - m.x).powi(2) + (mo.y - m.y).powi(2) > 0.6 {
                    want = Some((mo.x - 0.4, mo.y + 0.3));
                    speed = speed.max(mo.speed * 1.1).max(s.walk);
                }
                if speed < 0.1 {
                    pose = if mo.pose == Pose::Lie { Pose::Lie } else { Pose::Stand };
                }
            }
        }
        if m.perch == 1 {
            want = Some((m.tx, m.ty));
            speed = if g.mode == Mode::Flee { s.run } else { s.walk };
            pose = Pose::Stand;
        }
        m.pose = pose;
        // Move.
        let mut moved = (0.0, 0.0);
        if let Some((wx, wy)) = want {
            let (dx, dy) = (wx - m.x, wy - m.y);
            let d = (dx * dx + dy * dy).sqrt();
            if d > 0.08 && speed > 0.0 {
                let (ux, uy) = (dx / d, dy / d);
                // Going round something: the heading turned for a while.
                m.detour_t -= dt;
                let (ux, uy) = if m.detour_t > 0.0 {
                    let (c, sn) = (m.detour.cos(), m.detour.sin());
                    (ux * c - uy * sn, ux * sn + uy * c)
                } else {
                    (ux, uy)
                };
                // m/s to tiles/s along this heading: a screen pixel is
                // 1/PX_PER_M m, and the heading's screen length per tile is L.
                let hw = map::iso_consts::half_w() as f32;
                let hh = map::iso_consts::half_h() as f32;
                let l = (((ux - uy) * hw).powi(2) + ((ux + uy) * hh).powi(2)).sqrt().max(1.0);
                let tps = speed * px_per_m() / l;
                let step = (tps * dt).min(d);
                // Sub-steps so a fast animal cannot skip a wall corner.
                let n = ((step / 0.25).ceil() as i32).max(1);
                let (sx, sy) = (ux * step / n as f32, uy * step / n as f32);
                let mut blocked = false;
                for _ in 0..n {
                    let (nx, ny) = (m.x + sx, m.y + sy);
                    if open_tile(map, obstacles, nx.floor() as i32, ny.floor() as i32) || (g.mode == Mode::Leave && !map.in_bounds(nx.floor() as i32, ny.floor() as i32)) {
                        m.x = nx;
                        m.y = ny;
                        moved.0 += sx;
                        moved.1 += sy;
                    } else {
                        // Try sliding along the obstacle.
                        if open_tile(map, obstacles, (m.x + sx).floor() as i32, m.y.floor() as i32) {
                            m.x += sx;
                            moved.0 += sx;
                        } else if open_tile(map, obstacles, m.x.floor() as i32, (m.y + sy).floor() as i32) {
                            m.y += sy;
                            moved.1 += sy;
                        } else {
                            blocked = true;
                            break;
                        }
                    }
                }
                if blocked {
                    // Look for a way round: turn 45, 90, 135 degrees either
                    // side and keep the first heading that is open for a
                    // tile and a half.
                    let mut found = false;
                    for k in [0.785f32, -0.785, 1.571, -1.571, 2.356, -2.356] {
                        let (c, sn) = (k.cos(), k.sin());
                        let (vx, vy) = (ux * c - uy * sn, ux * sn + uy * c);
                        if (1..=3).all(|j| open_tile(map, obstacles, (m.x + vx * 0.5 * j as f32).floor() as i32, (m.y + vy * 0.5 * j as f32).floor() as i32)) {
                            m.detour = if m.detour_t > 0.0 { m.detour + k } else { k };
                            m.detour_t = 1.5;
                            found = true;
                            break;
                        }
                    }
                    if !found {
                        // Give up on that spot.
                        m.tx = m.x;
                        m.ty = m.y;
                        if g.mode == Mode::Travel {
                            self.groups[gi].t = self.groups[gi].t.min(2.0);
                        }
                    }
                }
            }
        }
        // Speed and gait from the actual motion.
        let hw = map::iso_consts::half_w() as f32;
        let hh = map::iso_consts::half_h() as f32;
        let (svx, svy) = ((moved.0 - moved.1) * hw / dt.max(1e-4), (moved.0 + moved.1) * hh / dt.max(1e-4));
        let sp = (svx * svx + svy * svy).sqrt() / px_per_m();
        m.svx = svx;
        m.svy = svy;
        m.speed = sp;
        m.gait = if sp < 0.15 {
            Gait::Still
        } else if sp < (s.walk + s.trot) * 0.5 {
            Gait::Walk
        } else if sp < (s.trot + s.run) * 0.5 {
            Gait::Trot
        } else {
            Gait::Run
        };
        if m.gait != Gait::Still {
            if svx.abs() > 0.5 {
                m.face = svx.signum();
            }
            // The cycle's rate from the ground speed: the stance foot sweeps
            // `sweep` px in `duty` of the cycle while the body covers the same
            // ground, so it stays put.
            let (_, duty, sweep_k, _) = gait_cycle(m.gait, s.plan);
            let msc = px_per_m() * if m.young { 0.55 } else { 1.0 };
            let leg = if s.plan == Plan::Hopper { s.sh * msc * 0.6 } else { ((s.sh - s.depth * 0.72) * msc).max(1.5) };
            let long = matches!(s.plan, Plan::Giraffe | Plan::Camel | Plan::Trunk);
            let sweep = (leg * sweep_k * if long { 0.55 } else { 1.0 }).max(0.8);
            let along = svx.abs().max(0.3 * (svx * svx + svy * svy).sqrt());
            m.phase = (m.phase + dt * duty * along / sweep).rem_euclid(1.0);
            m.tilt = if svx.abs() > 0.5 { (svy / svx.abs()).clamp(-0.6, 0.6) } else { 0.0 };
            if m.pose == Pose::Lie || m.pose == Pose::Graze || m.pose == Pose::Drink {
                m.pose = Pose::Stand;
            }
        }
        m.z = map.ground_px(m.x, m.y);
        // Physics bookkeeping: never on a closed tile.
        if !open_tile(map, obstacles, m.x.floor() as i32, m.y.floor() as i32) && map.in_bounds(m.x.floor() as i32, m.y.floor() as i32) {
            self.violations += 1;
        }
        if m.perch == 1 && (m.x - m.tx).powi(2) + (m.y - m.ty).powi(2) < 0.03 {
            m.perch = 2;
            m.climb = 0.0;
            m.top = climb_top(map.at(m.tx.floor() as i32, m.ty.floor() as i32).prop);
            // Not measured yet; a palm (it sits at the fronds) marked by -1.
            let palm = matches!(map.at(m.tx.floor() as i32, m.ty.floor() as i32).prop, map::Prop::Tree { species: map::TreeSpecies::Palm | map::TreeSpecies::FanPalm, .. });
            m.crown = (0.0, if palm { -1.0 } else { 1.0 }, 0.0);
            m.face = if hash(i as i32, self.day, 0x92) > 0.5 { 1.0 } else { -1.0 };
        }
        // Gone: out of the map, or out of sight while leaving.
        if !map.in_bounds(m.x.floor() as i32, m.y.floor() as i32) {
            m.on = false;
        } else if g.mode == Mode::Leave {
            if let Some(v) = self.view {
                if !v.sees(m.x, m.y, m.z as f32, -20.0) {
                    m.on = false;
                }
            }
        }
        self.mobs[i] = m;
    }

    /// Draw every animal out (back to front), recording the boxes. No
    /// allocation.
    pub fn draw(&mut self, fb: &mut Framebuffer, cam: &Camera, depth: Option<&[u16]>, land_y: i32) {
        self.box_n = 0;
        self.dirt_n = 0;
        let mut idx = [0usize; LAND_POOL];
        let mut n = 0;
        for i in 0..LAND_POOL {
            let m = &self.mobs[i];
            if m.on {
                idx[n] = i;
                n += 1;
            } else if !m.prev.is_empty() {
                if self.dirt_n < self.dirt.len() {
                    self.dirt[self.dirt_n] = m.prev.expanded(1);
                    self.dirt_n += 1;
                }
                self.mobs[i].prev = Rect::EMPTY;
            }
        }
        // Painter order by diagonal.
        for k in 1..n {
            let v = idx[k];
            let dv = self.mobs[v].x + self.mobs[v].y;
            let mut j = k;
            while j > 0 && self.mobs[idx[j - 1]].x + self.mobs[idx[j - 1]].y > dv {
                idx[j] = idx[j - 1];
                j -= 1;
            }
            idx[j] = v;
        }
        for &i in &idx[..n] {
            let m = self.mobs[i];
            let g = self.groups[m.group as usize];
            let (sx, sy) = cam.project(m.x, m.y, m.z + m.climb.round() as i32);
            let mut cur = Rect::EMPTY;
            if (sy as i32) >= land_y {
                let lk = Look {
                    kind: g.kind,
                    x: sx,
                    y: sy,
                    face: m.face,
                    gait: m.gait,
                    phase: m.phase,
                    tilt: m.tilt,
                    pose: m.pose,
                    young: m.young,
                    male: m.male,
                    t: self.time + i as f32 * 1.7,
                    tint: self.tint,
                    moon: self.moon,
                    aloft: m.climb > 2.0,
                    wet: self.coat_wet,
                    // Each one carries its own share (a running one shakes
                    // some off; one up a tree is under the leaves).
                    snow: if m.climb > 2.0 {
                        0.0
                    } else {
                        self.coat_snow * (0.7 + 0.3 * hash(i as i32, 0, 0x7f)) * if m.gait == Gait::Run { 0.6 } else { 1.0 }
                    },
                };
                let key = actor_key(m.x.floor() as i32, m.y.floor() as i32);
                // Round 6: a monkey up in the crown sits among the leaves.
                let (_, gy) = cam.project(m.x, m.y, m.z);
                // Round 6: the first time a monkey is seen on its tree,
                // measure the tree as drawn (its height on the trunk's
                // column in the depth plane) and sit in its crown.
                if g.kind.spec().plan == Plan::Ape && m.perch >= 2 && m.crown.0 == 0.0 {
                    if let Some(d) = depth {
                        if let Some((h, tx)) = tree_on_screen(fb, d, key, sx, gy) {
                            let palm = m.crown.1 < 0.0;
                            self.mobs[i].crown.0 = h;
                            self.mobs[i].crown.2 = tx;
                            self.mobs[i].top = (h * if palm { 0.8 } else { 0.66 }).max(4.0);
                        } else {
                            self.mobs[i].crown.0 = -1.0;
                        }
                    }
                }
                let m = self.mobs[i];
                let in_crown = LEAF_RULE.load(std::sync::atomic::Ordering::Relaxed) && g.kind.spec().plan == Plan::Ape && m.crown.0 > 0.0 && (m.perch == 3 || (m.perch >= 2 && m.climb >= m.top.max(4.0) * 0.8));
                if in_crown {
                    let trunk_x = m.crown.2;
                    let (painted, hidden) = among_leaves(fb, depth, key, sx, sy, gy, trunk_x, &mut |fb| draw_beast(fb, depth, key, &lk), &mut cur);
                    self.leaf_stats.0 += painted;
                    self.leaf_stats.1 += hidden;
                } else {
                    cur = draw_beast(fb, depth, key, &lk);
                }
            }
            let swept = if m.prev.is_empty() { cur } else if cur.is_empty() { m.prev } else { m.prev.union(&cur) };
            if !swept.is_empty() && self.dirt_n < self.dirt.len() {
                self.dirt[self.dirt_n] = swept.expanded(1);
                self.dirt_n += 1;
            }
            if !cur.is_empty() && self.box_n < LAND_POOL {
                self.boxes[self.box_n] = cur;
                self.box_n += 1;
            }
            self.mobs[i].prev = cur;
        }
    }
}

/// Round 6: the most of a monkey the leaves in front of it may hide.
pub const LEAF_HIDE_MAX: f32 = 0.45;

/// Round 6: draw a monkey up in a tree crown partly among the leaves. The
/// crown's pixels under the monkey are kept; after the monkey is drawn, the
/// leaf clumps in front of it (a fixed screen pattern, so the leaves stay put
/// while the monkey moves behind them, denser low down where it sits in the
/// fork) are put back over it, but only where the tree's crown is (the
/// tree's own key in the depth plane, above its tile's ground, off the trunk)
/// and never more than
/// `LEAF_HIDE_MAX` of the monkey: its head (top rows) goes last. Returns the
/// monkey's painted and hidden pixel counts.
#[allow(clippy::too_many_arguments)]
fn among_leaves(fb: &mut Framebuffer, depth: Option<&[u16]>, key: u16, sx: f32, sy: f32, ground_y: f32, trunk_x: f32, draw: &mut dyn FnMut(&mut Framebuffer) -> Rect, cur: &mut Rect) -> (u32, u32) {
    const W: i32 = 40;
    const H: i32 = 48;
    let (x0, y0) = (sx as i32 - W / 2, sy as i32 - H + 10);
    let mut saved = [0 as Color; (W * H) as usize];
    let fw = fb.w as i32;
    let fh = fb.h as i32;
    for j in 0..H {
        for i in 0..W {
            let (x, y) = (x0 + i, y0 + j);
            if x >= 0 && y >= 0 && x < fw && y < fh {
                saved[(j * W + i) as usize] = fb.px()[y as usize * fb.w + x as usize];
            }
        }
    }
    *cur = draw(fb);
    let Some(d) = depth else { return (0, 0) };
    // The monkey's pixels, and which of them have crown behind them.
    let mut cand: [(f32, i32, i32); 256] = [(0.0, 0, 0); 256];
    let mut nc = 0usize;
    let mut painted = 0u32;
    let bb = *cur;
    let top = bb.y0 as f32;
    let tall = (bb.y1 - bb.y0).max(1) as f32;
    for y in bb.y0.max(y0)..bb.y1.min(y0 + H) {
        for x in bb.x0.max(x0)..bb.x1.min(x0 + W) {
            if x < 0 || y < 0 || x >= fw || y >= fh {
                continue;
            }
            let o = saved[((y - y0) * W + (x - x0)) as usize];
            let now = fb.px()[y as usize * fb.w + x as usize];
            if now == o {
                continue;
            }
            painted += 1;
            // The crown: drawn on the tree's own diagonal, above the ground.
            // The crown: the tree's own key (the ground behind it at that
            // height is further back, a lower key), above its tile's ground,
            // and not the trunk the monkey clings to.
            let k = d[y as usize * fb.w + x as usize];
            if k != key || (y as f32) > ground_y - 16.0 || (x as f32 - trunk_x).abs() < 2.0 {
                continue;
            }
            // Leaf clumps: 2x2 blocks in a fixed screen pattern, denser low.
            let low = (y as f32 - top) / tall;
            let clump = hash(x.div_euclid(2), y.div_euclid(2), 0x9b);
            if clump < 0.3 + 0.45 * low && nc < cand.len() {
                cand[nc] = (low, x, y);
                nc += 1;
            }
        }
    }
    // Hide from the bottom up, never more than the cap over all, and never
    // more than half of any one row (so the leaves dapple the body and do
    // not swallow it whole, leaving only a tail).
    let cap = (painted as f32 * LEAF_HIDE_MAX).floor() as usize;
    let mut row_n = [0u8; H as usize];
    for y in bb.y0.max(y0)..bb.y1.min(y0 + H) {
        for x in bb.x0.max(x0)..bb.x1.min(x0 + W) {
            if x >= 0 && y >= 0 && x < fw && y < fh && fb.px()[y as usize * fb.w + x as usize] != saved[((y - y0) * W + (x - x0)) as usize] {
                row_n[(y - y0) as usize] = row_n[(y - y0) as usize].saturating_add(1);
            }
        }
    }
    let mut row_hid = [0u8; H as usize];
    cand[..nc].sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut n = 0usize;
    for &(_, x, y) in &cand[..nc] {
        let r = (y - y0) as usize;
        if n >= cap || (row_hid[r] as u32 + 1) * 2 > row_n[r] as u32 {
            continue;
        }
        row_hid[r] += 1;
        fb.put(x, y, saved[((y - y0) * W + (x - x0)) as usize]);
        n += 1;
    }
    (painted, n as u32)
}

/// Round 6: a tree as drawn, from the depth plane: its height over its
/// foot (the highest pixel with the tree's key on the trunk's column, gaps of
/// a few rows allowed) and the trunk's x (the middle of the tree's pixels on
/// a row just above the ground diamond).
fn tree_on_screen(fb: &Framebuffer, d: &[u16], key: u16, sx: f32, gy: f32) -> Option<(f32, f32)> {
    let (w, h) = (fb.w as i32, fb.h as i32);
    let at = |x: i32, y: i32| x >= 0 && y >= 0 && x < w && y < h && d[y as usize * fb.w + x as usize] == key;
    let row = gy as i32 - 18;
    let xs: Vec<i32> = (sx as i32 - 10..=sx as i32 + 10).filter(|&x| at(x, row)).collect();
    if xs.is_empty() {
        return None;
    }
    let tx = (xs[0] + xs[xs.len() - 1]) as f32 * 0.5;
    let mut top = row;
    let mut gap = 0;
    let mut y = row;
    while y > row - 260 && gap <= 4 {
        y -= 1;
        if (-3..=3).any(|dx| at(tx as i32 + dx, y)) {
            top = y;
            gap = 0;
        } else {
            gap += 1;
        }
    }
    Some((gy - top as f32, tx))
}

/// How high up the trunk a monkey climbs before it sits in the crown (px): a
/// little under where the crown starts. `terrain::crown_for`'s trunks are
/// about 12 px and a palm's 18 or 26 (to the fronds), times the product
/// view's tree scale.
fn climb_top(prop: map::Prop) -> f32 {
    let base = match prop {
        map::Prop::Tree { species: map::TreeSpecies::Palm, size, .. } => if size > 0 { 27.0 } else { 19.0 },
        map::Prop::Tree { size, .. } => if size > 0 { 15.0 } else { 11.0 },
        _ => 10.0,
    };
    base * render::worldscale::tree_k() * 0.88
}

/// Round 7: an open area's side (tiles) on a map with no woods to size it
/// by: about the ground of a small wood and its skirt.
const AREA_SIDE_DEFAULT: i32 = 24;

/// Round 7: how a monkey ranks a tree to climb: a broadleaf first (a fork
/// and a leafy crown to sit in), a palm only when no broadleaf is in reach,
/// a conifer last; never a cactus or a Joshua tree.
fn climb_rank(prop: map::Prop) -> Option<u8> {
    use map::TreeSpecies::*;
    match prop {
        map::Prop::Tree { species, .. } => match species {
            Cactus | Joshua => None,
            Palm | FanPalm => Some(1),
            Pine | Spruce | Fir | Cedar | Cypress | BaldCypress => Some(2),
            _ => Some(0),
        },
        _ => None,
    }
}

/// The tree a monkey climbs: within `r` tiles, at a wood's front edge, the
/// best kind first (a broadleaf over a palm, round 7), then the nearest.
fn nearest_tree(map: &TileMap, x: f32, y: f32, r: i32) -> Option<(i32, i32)> {
    let (cx, cy) = (x.floor() as i32, y.floor() as i32);
    let mut best: Option<(i32, i32, (u8, i32))> = None;
    for dy in -r..=r {
        for dx in -r..=r {
            let (tx, ty) = (cx + dx, cy + dy);
            let Some(t) = map.get(tx, ty) else { continue };
            if t.is_water() {
                continue;
            }
            let Some(rank) = climb_rank(t.prop) else { continue };
            // A tree at a wood's front edge (no crown on the tiles in front
            // of it), so the climb is not behind another tree's leaves.
            let edge = [(1, 0), (0, 1), (1, 1), (2, 1), (1, 2), (2, 2)].iter().all(|&(fx, fy)| !map.get(tx + fx, ty + fy).is_some_and(|t| t.prop.is_tree()));
            if edge {
                let key = (rank, dx * dx + dy * dy);
                if best.is_none_or(|b| key < b.2) {
                    best = Some((tx, ty, key));
                }
            }
        }
    }
    best.map(|b| (b.0, b.1))
}

#[cfg(test)]
pub(crate) fn nearest_tree_for_test(map: &TileMap, x: f32, y: f32, r: i32) -> Option<(i32, i32)> {
    nearest_tree(map, x, y, r)
}

fn mode_name(m: Mode) -> &'static str {
    match m {
        Mode::Off => "off",
        Mode::Graze => "graze",
        Mode::Travel => "travel",
        Mode::Drink => "drink",
        Mode::Rest => "rest",
        Mode::Flee => "flee",
        Mode::Leave => "leave",
        Mode::Prowl => "prowl",
        Mode::Stalk => "stalk",
        Mode::Chase => "chase",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lot_piece_running_past_the_feet_hides_the_animal_but_a_rock_under_it_does_not() {
        render::worldscale::init_product();
        let (w, h) = (200usize, 120usize);
        let lk = Look { kind: Beast::Elephant, x: 100.0, y: 90.0, face: 1.0, gait: Gait::Still, phase: 0.0, tilt: 0.0, pose: Pose::Stand, young: false, male: true, t: 0.0, tint: [1.0; 3], moon: 0.0, aloft: false, wet: 0.0, snow: 0.0 };
        let bg = rgb(1, 2, 3);
        // Ground keyed 5 everywhere; a wall (key 4, below the animal's 9)
        // in columns 105..140 from the top down past the feet.
        let mut depth = vec![5u16; w * h];
        for y in 0..h {
            for x in 105..140 {
                depth[y * w + x] = 4;
            }
        }
        let mut fb = Framebuffer::new(w, h);
        fb.px_mut().fill(bg);
        draw_beast(&mut fb, Some(&depth), 9, &lk);
        let wall_painted = (0..h).flat_map(|y| (105..140).map(move |x| (x, y))).filter(|&(x, y)| fb.px()[y * w + x] != bg).count();
        let open_painted = (0..h).flat_map(|y| (60..105).map(move |x| (x, y))).filter(|&(x, y)| fb.px()[y * w + x] != bg).count();
        assert_eq!(wall_painted, 0, "drawn over a wall that stands in front of its feet");
        assert!(open_painted > 200, "the rest of the elephant is drawn ({open_painted} px)");
        // The same piece under the animal's own feet (a rock shelf it stands
        // on) does not hide it.
        let mut depth = vec![5u16; w * h];
        for y in 0..h {
            for x in 60..140 {
                depth[y * w + x] = 4;
            }
        }
        let mut fb = Framebuffer::new(w, h);
        fb.px_mut().fill(bg);
        draw_beast(&mut fb, Some(&depth), 9, &lk);
        let painted = fb.px().iter().filter(|c| **c != bg).count();
        assert!(painted > 400, "standing on the rock, it is drawn ({painted} px)");
    }

    /// Round 7: a rain-soaked coat is darker than a dry one, and snow
    /// settles as a white line along a level back (and not on the antlers).
    #[test]
    fn rain_darkens_a_coat_and_snow_settles_on_the_back() {
        render::worldscale::init_product();
        let deer = Beast::ALL.iter().copied().find(|b| b.spec().name == "red deer").expect("red deer");
        let paint = |wet: f32, snow: f32| {
            let mut fb = Framebuffer::new(160, 120);
            let lk = Look { kind: deer, x: 80.0, y: 100.0, face: 1.0, gait: Gait::Still, phase: 0.0, tilt: 0.0, pose: Pose::Stand, young: false, male: true, t: 0.0, tint: [1.0; 3], moon: 0.0, aloft: false, wet, snow };
            let bb = draw_beast(&mut fb, None, 1, &lk);
            (fb, bb)
        };
        let lum = |c: Color| palette::r(c) as f32 * 0.3 + palette::g(c) as f32 * 0.59 + palette::b(c) as f32 * 0.11;
        let body = |fb: &Framebuffer| -> (f32, usize) {
            let px: Vec<f32> = fb.px().iter().filter(|&&c| c != 0 && lum(c) > 2.0).map(|&c| lum(c)).collect();
            (px.iter().sum::<f32>() / px.len().max(1) as f32, px.len())
        };
        let (dry, _) = paint(0.0, 0.0);
        let (wet, _) = paint(1.0, 0.0);
        let (ld, nd) = body(&dry);
        let (lw, nw) = body(&wet);
        eprintln!("dry coat mean {ld:.1} ({nd} px), soaked {lw:.1} ({nw} px)");
        assert!(lw < ld * 0.85 && lw > ld * 0.6, "a soaked coat at {:.0}% of the dry one's brightness (want 60..85%)", lw / ld * 100.0);
        // Snow: near-white pixels on top of the back, none on a dry coat.
        let (snowy, bb) = paint(0.0, 1.0);
        let white = |fb: &Framebuffer| fb.px().iter().filter(|&&c| palette::r(c) > 225 && palette::g(c) > 225 && palette::b(c) > 225).count();
        let (n0, n1) = (white(&dry), white(&snowy));
        eprintln!("white px: dry {n0}, snowy {n1}; bb {bb:?}");
        assert_eq!(n0, 0);
        assert!(n1 >= 12, "only {n1} px of snow on a deer's back");
        // The snow lies on top: every white pixel is in the top part of the
        // body (above the belly), not down the legs.
        let mid = (bb.y0 + bb.y1) / 2;
        for y in mid..bb.y1 {
            for x in bb.x0..bb.x1 {
                let c = snowy.px()[y as usize * snowy.w + x as usize];
                assert!(!(palette::r(c) > 225 && palette::g(c) > 225 && palette::b(c) > 225), "snow at ({x}, {y}), below the middle of the body");
            }
        }
    }

    /// Round 7: what the rain and snow pass costs per animal (run with
    /// `--ignored --nocapture`; a measurement, not a check).
    #[test]
    #[ignore]
    fn bench_coat_weather() {
        render::worldscale::init_product();
        let deer = Beast::ALL.iter().copied().find(|b| b.spec().name == "red deer").expect("red deer");
        let mut fb = Framebuffer::new(400, 200);
        for (name, wet, snow) in [("dry", 0.0, 0.0), ("soaked", 1.0, 0.0), ("snowy", 0.0, 1.0)] {
            let t0 = std::time::Instant::now();
            let n = 20000;
            for k in 0..n {
                let lk = Look { kind: deer, x: 100.0 + (k % 200) as f32, y: 150.0, face: 1.0, gait: Gait::Walk, phase: (k % 12) as f32 / 12.0, tilt: 0.0, pose: Pose::Stand, young: false, male: true, t: 0.0, tint: [1.0; 3], moon: 0.0, aloft: false, wet, snow };
                std::hint::black_box(draw_beast(&mut fb, None, 1, &lk));
            }
            eprintln!("{name}: {:.2} us a red deer", t0.elapsed().as_secs_f64() * 1e6 / n as f64);
        }
    }

    /// Round 7: coats soak in a few minutes of steady rain and dry in about
    /// half an hour; snow settles over a few minutes of snowfall while it is
    /// freezing, and melts (wetting the coat) above freezing.
    #[test]
    fn coats_soak_and_dry_and_snow_settles_and_melts() {
        let m = TileMap::fill(16, 16, map::Tile::flat(4), 7);
        let mut l = Land::new(3, &m, Realm::Palearctic);
        l.set_weather(0.8, 0.0, 12.0);
        for _ in 0..(180 * 10) {
            l.update(0.1, &m, &[], 10.0);
        }
        let (w, _) = l.coat_weather();
        assert!(w > 0.85, "after 3 minutes of heavy rain the coat is {w:.2} wet");
        l.set_weather(0.0, 0.0, 12.0);
        for _ in 0..(600 * 10) {
            l.update(0.1, &m, &[], 10.0);
        }
        let (w10, _) = l.coat_weather();
        assert!(w10 > 0.3 && w10 < 0.8, "10 minutes after the rain the coat is {w10:.2} wet (drying, not dry)");
        for _ in 0..(1800 * 10) {
            l.update(0.1, &m, &[], 10.0);
        }
        assert!(l.coat_weather().0 < 0.01, "40 minutes after the rain the coat is still wet");
        l.set_weather(0.0, 0.7, -4.0);
        for _ in 0..(120 * 10) {
            l.update(0.1, &m, &[], 10.0);
        }
        let (_, s2) = l.coat_weather();
        for _ in 0..(300 * 10) {
            l.update(0.1, &m, &[], 10.0);
        }
        let (_, s7) = l.coat_weather();
        assert!(s2 > 0.2 && s2 < 0.7 && s7 > 0.95, "snow on the back after 2 and 7 minutes: {s2:.2}, {s7:.2}");
        l.set_weather(0.0, 0.0, -4.0);
        for _ in 0..(300 * 10) {
            l.update(0.1, &m, &[], 10.0);
        }
        assert!(l.coat_weather().1 > 0.75, "snow on a back in the frost should stay a while");
        l.set_weather(0.0, 0.0, 4.0);
        for _ in 0..(300 * 10) {
            l.update(0.1, &m, &[], 10.0);
        }
        let (w, sn) = l.coat_weather();
        assert!(sn < 0.01 && w > 0.2, "after a thaw: snow {sn:.2}, wet {w:.2}");
    }

    #[test]
    fn the_moon_rim_is_weaker_on_a_white_coat() {
        assert!((rim_k(rgb(0x6a, 0x4a, 0x30)) - 1.0).abs() < 1e-6, "a brown coat keeps the full rim");
        let white = rim_k(rgb(0xf2, 0xf0, 0xea));
        assert!(white < 0.72 && white >= 0.65, "a white coat's rim at {white:.2} of full (want a little weaker, 0.65..0.72)");
    }

    /// Round 6: leaves over a monkey in a crown hide some of it, never more
    /// than the cap, never more than half of any row, and never outside the
    /// tree (where the ground behind has a lower key) or on the trunk.
    #[test]
    fn leaves_hide_part_of_a_monkey_in_a_crown_but_never_half() {
        render::worldscale::init_product();
        let key = 41u16;
        let (w, h) = (120usize, 120usize);
        // The tree's own key over a crown box; the ground behind lower.
        let mut depth = vec![key - 4; w * h];
        for y in 10..70 {
            for x in 30..90 {
                depth[y * w + x] = key;
            }
        }
        for b in [Beast::Capuchin, Beast::Macaque] {
            for pose in [Pose::Lie, Pose::Climb] {
                let mut fb = Framebuffer::new(w, h);
                fb.px_mut().fill(rgb(40, 110, 40));
                let lk = Look { kind: b, x: 60.0, y: 50.0, face: 1.0, gait: Gait::Still, phase: 0.3, tilt: 0.0, pose, young: false, male: true, t: 0.0, tint: [1.0; 3], moon: 0.0, aloft: true, wet: 0.0, snow: 0.0 };
                let mut cur = Rect::EMPTY;
                let (painted, hidden) = among_leaves(&mut fb, Some(&depth), key, 60.0, 50.0, 100.0, 70.0, &mut |fb| draw_beast(fb, Some(&depth), key, &lk), &mut cur);
                assert!(painted > 6, "{}: drew {painted} px", b.spec().name);
                assert!(hidden > 0, "{} {pose:?}: the leaves hid nothing", b.spec().name);
                assert!(hidden as f32 <= painted as f32 * LEAF_HIDE_MAX, "{} {pose:?}: {hidden} of {painted} px hidden", b.spec().name);
                // Outside the crown nothing is hidden: the same monkey over
                // the ground behind (lower key) keeps every pixel.
                let mut fb2 = Framebuffer::new(w, h);
                fb2.px_mut().fill(rgb(40, 110, 40));
                let ground = vec![key - 4; w * h];
                let (_, hid2) = among_leaves(&mut fb2, Some(&ground), key, 60.0, 50.0, 100.0, 70.0, &mut |fb| draw_beast(fb, Some(&ground), key, &lk), &mut cur);
                assert_eq!(hid2, 0, "{}: leaves put back where there is no tree", b.spec().name);
            }
        }
    }

    /// Round 6: the bears have their own model: a brown bear's hump stands
    /// above its rump, and a bear standing up on its hind feet is taller
    /// than on all fours.
    #[test]
    fn a_bear_has_its_hump_and_rises_on_its_hind_feet() {
        render::worldscale::init_product();
        let draw = |pose: Pose, b: Beast| {
            let mut fb = Framebuffer::new(120, 100);
            fb.px_mut().fill(rgb(200, 210, 220));
            let lk = Look { kind: b, x: 60.0, y: 90.0, face: 1.0, gait: Gait::Still, phase: 0.0, tilt: 0.0, pose, young: false, male: true, t: 0.0, tint: [1.0; 3], moon: 0.0, aloft: false, wet: 0.0, snow: 0.0 };
            let bb = draw_beast(&mut fb, None, 1, &lk);
            (fb, bb)
        };
        for b in [Beast::BrownBear, Beast::BlackBear] {
            let (_, four) = draw(Pose::Stand, b);
            let (_, up) = draw(Pose::Alert, b);
            assert!(up.y1 - up.y0 > (four.y1 - four.y0) + 4, "{}: standing up ({} px) is not taller than on all fours ({} px)", b.spec().name, up.y1 - up.y0, four.y1 - four.y0);
        }
        // The hump: the brown bear's top over its shoulders (front third of
        // the body) is higher than over its rump (back third).
        let (fb, bb) = draw(Pose::Stand, Beast::BrownBear);
        let bg = rgb(200, 210, 220);
        let top_of = |x0: i32, x1: i32| -> i32 {
            (bb.y0..bb.y1).find(|&y| (x0..x1).any(|x| fb.px()[y as usize * fb.w + x as usize] != bg)).unwrap_or(bb.y1)
        };
        let wdt = bb.x1 - bb.x0;
        let rump = top_of(bb.x0, bb.x0 + wdt / 3);
        let hump = top_of(bb.x0 + wdt * 2 / 5, bb.x0 + wdt * 3 / 5);
        assert!(hump < rump, "brown bear: the hump (row {hump}) is not above the rump (row {rump})");
    }

    #[test]
    fn every_eye_shines_only_at_night_and_only_with_a_tapetum() {
        render::worldscale::init_product();
        for (b, shines) in [(Beast::RedFox, true), (Beast::RedDeer, true), (Beast::Capuchin, false), (Beast::Boar, false)] {
            for (tint, night) in [([1.0f32; 3], false), ([0.18, 0.2, 0.3], true)] {
                let mut fb = Framebuffer::new(80, 60);
                fb.px_mut().fill(rgb(20, 24, 30));
                let lk = Look { kind: b, x: 40.0, y: 50.0, face: 1.0, gait: Gait::Still, phase: 0.0, tilt: 0.0, pose: Pose::Alert, young: false, male: true, t: 0.0, tint, moon: 0.5, aloft: false, wet: 0.0, snow: 0.0 };
                draw_beast(&mut fb, None, 1, &lk);
                let bright = fb.px().iter().filter(|c| palette::g(**c) > 0xd0).count();
                if night && shines {
                    assert!(bright >= 1, "{}: no eyeshine at night", b.spec().name);
                } else if night {
                    assert_eq!(bright, 0, "{}: eyeshine without a tapetum", b.spec().name);
                }
            }
        }
    }

    #[test]
    fn a_stance_foot_stays_put_while_the_body_walks() {
        // The body moves `v` px/s; over a stance the foot's offset from the
        // body changes by -v*dt, so its ground position is fixed.
        for g in [Gait::Walk, Gait::Trot, Gait::Run] {
            let (_, duty, k, _) = gait_cycle(g, Plan::Hoof);
            let sweep = 10.0 * k;
            let v = 37.0;
            let rate = duty * v / sweep;
            let dt = 0.004;
            let mut ph = 0.01f32;
            let mut body = 0.0f32;
            let (f0, _) = foot_path(ph, duty);
            let ground0 = body + f0 * sweep;
            while ph + rate * dt < duty - 0.01 {
                ph += rate * dt;
                body += v * dt;
                let (f, up) = foot_path(ph, duty);
                assert_eq!(up, 0.0);
                let ground = body + f * sweep;
                assert!((ground - ground0).abs() < 0.05, "{g:?}: the foot slid {}", ground - ground0);
            }
        }
    }

    #[test]
    fn every_species_draws_in_every_pose_and_gait() {
        render::worldscale::init_product();
        let mut fb = Framebuffer::new(200, 120);
        for b in Beast::ALL {
            for (pose, gait) in [(Pose::Stand, Gait::Still), (Pose::Stand, Gait::Walk), (Pose::Stand, Gait::Trot), (Pose::Stand, Gait::Run), (Pose::Graze, Gait::Still), (Pose::Drink, Gait::Still), (Pose::Lie, Gait::Still), (Pose::Stalk, Gait::Walk)] {
                for ph in [0.0, 0.3, 0.7] {
                    let lk = Look { kind: b, x: 100.0, y: 100.0, face: 1.0, gait, phase: ph, tilt: 0.0, pose, young: false, male: true, t: 1.0, tint: [1.0; 3], moon: 0.0, aloft: false, wet: 0.0, snow: 0.0 };
                    let r = draw_beast(&mut fb, None, 1, &lk);
                    assert!(!r.is_empty(), "{b:?} {pose:?} {gait:?}");
                    // Real size: the box is about the animal's height.
                    let s = b.spec();
                    let tall = r.height() as f32 / render::worldscale::PX_PER_M;
                    assert!(tall < s.sh * 2.8 + 1.2, "{b:?} drew {tall} m tall");
                }
            }
        }
    }
}
