//! B214: the two flock behaviours that are bigger than the slot pool.
//!
//! * [`Swarm`]: a starling murmuration over the town at dusk, Oct–Feb in the
//!   Palearctic (Svensson; the RSPB's murmuration season). It gathers in the
//!   hour around sunset, swirls and folds, then pours down into the roost.
//! * [`Skein`]: a V of geese or cranes on passage (Mar/Oct–Nov), crossing the
//!   whole map high up at about 15 m/s (Canada goose cruising speed, Sibley).
//!
//! Both are fixed arrays built once; `update` and `draw` never allocate. Their
//! shapes are analytic in (time, phase) — no boids — so they stay smooth and
//! deterministic at any frame rate.

use map::rng::Rng;
use render::framebuffer::{Framebuffer, Rect, Sprite};
use render::iso::Camera;

/// Birds in the drawn murmuration. A real one holds thousands; at the product
/// scale (a starling is ~5 px across) 900 marks fill a cloud about 45 m × 18 m
/// at the anchor's distance.
pub const SWARM_N: usize = 900;
/// Birds in the longest skein.
pub const SKEIN_N: usize = 15;

/// Seconds of one passage pass at full length (for the debug start).
const SKEIN_SPEED: f32 = 4.3; // tiles/s: 15 m/s on a 3.5 m tile

pub struct Swarm {
    base: [(f32, f32, f32); SWARM_N],
    t: f32,
    /// Where in the dusk window we are, 0..1 (negative = off).
    phase: f32,
    /// Tile the cloud hangs over and the roost it pours into.
    pub anchor: (f32, f32),
    pub roost: (f32, f32),
    prev: Rect,
    frame_t: f32,
}

impl Swarm {
    pub fn new(seed: u64, anchor: (f32, f32), roost: (f32, f32)) -> Self {
        let mut rng = Rng::new(seed ^ 0x5741_524D);
        let base = std::array::from_fn(|_| {
            // Uniform in a disc with a crisp edge (a murmuration's boundary is
            // sharp; the dark bands come from the fold, not the radius).
            let r = rng.f32().sqrt();
            let a = rng.f32() * std::f32::consts::TAU;
            (r * a.cos(), r * a.sin(), rng.f32() * std::f32::consts::TAU)
        });
        Swarm { base, t: 0.0, phase: -1.0, anchor, roost, prev: Rect::EMPTY, frame_t: 0.0 }
    }

    /// `window` = where we are in the dusk window (0..1), or `None` when no
    /// murmuration is on.
    pub fn update(&mut self, dt: f32, window: Option<f32>) {
        match window {
            Some(p) => {
                self.phase = p.clamp(0.0, 1.0);
                self.t += dt;
                self.frame_t += dt;
            }
            None => self.phase = -1.0,
        }
    }

    pub fn active(&self) -> bool {
        self.phase >= 0.0
    }

    /// How many birds are in the air (gathering, full, pouring down).
    pub fn count(&self) -> usize {
        if !self.active() {
            return 0;
        }
        let p = self.phase;
        let k = if p < 0.25 { (p / 0.25).powf(1.5) } else if p > 0.92 { ((1.0 - p) / 0.08).max(0.0) } else { 1.0 };
        ((SWARM_N as f32) * k).round() as usize
    }

    /// Draw the cloud and return the swept dirty rect (empty when nothing
    /// was drawn and nothing is left to restore).
    /// `sky_y`: the screen rows the cloud's middle hangs at while it swirls (a
    /// murmuration is watched against the sky over the skyline) and the row of
    /// the roost it pours into (the trees on the land line), or `None` to hang
    /// it at a fixed height over the anchor tile and pour into the roost tile.
    pub fn draw(&mut self, fb: &mut Framebuffer, cam: &Camera, ground_px: i32, sky_y: Option<(i32, i32)>, spr: &[Sprite; 3]) -> Rect {
        let n = self.count();
        if n == 0 {
            let r = self.prev;
            self.prev = Rect::EMPTY;
            return r;
        }
        let t = self.t;
        let p = self.phase;
        // The drop into the roost over the last third of the window.
        let q = ((p - 0.7) / 0.3).clamp(0.0, 1.0);
        let r0 = 190.0 * (1.0 - 0.8 * q);
        let (ax, ay) = (
            self.anchor.0 + (self.roost.0 - self.anchor.0) * q,
            self.anchor.1 + (self.roost.1 - self.anchor.1) * q,
        );
        let (cx, gy) = cam.project(ax, ay, ground_px + 20);
        let (high, gy) = match sky_y {
            Some((y, roost)) => (y as f32, roost as f32),
            None => (gy - 230.0, gy),
        };
        // Swirl high, then pour down to the roost trees.
        let cy = high + (gy - high) * q * q;
        let cx = cx + 0.6 * r0 * (0.05 * t).sin();
        let cy = cy + 0.15 * r0 * (0.07 * t).sin();
        let th = 0.35 * (0.09 * t).sin();
        let (s, c) = th.sin_cos();
        let sx = r0 * (1.0 + 0.45 * (0.11 * t).sin());
        let sy = r0 * 0.4 * (1.0 + 0.45 * (0.17 * t + 1.3).sin());
        let mut bb = Rect::EMPTY;
        let fr = ((self.frame_t * 8.0) as usize) % 3;
        for (i, &(u, v, ph)) in self.base[..n].iter().enumerate() {
            // A wave that folds the cloud through itself.
            let x = u * sx + 0.35 * r0 * (1.7 * v + 0.23 * t).sin();
            let mut y = v * sy + 0.12 * r0 * (2.1 * u + 0.19 * t + 0.5).sin();
            // Pouring down: the cloud's underside streams into a funnel toward
            // the roost, the birds furthest down first.
            let mut x = x;
            if q > 0.0 {
                let k = ((ph / std::f32::consts::TAU) * 1.4 - 0.4 + q).clamp(0.0, 1.0) * q;
                y += k * (gy - cy).max(0.0) * 0.9;
                x *= 1.0 - 0.7 * k;
            }
            let (rx, ry) = (x * c - y * s, x * s + y * c);
            let px = (cx + rx + 2.0 * (ph + 3.0 * t).sin()) as i32;
            let py = (cy + ry + 1.5 * (ph * 1.3 + 2.7 * t).cos()) as i32;
            let sp = &spr[(fr + i) % 3];
            let (bx, by) = (px - sp.w as i32 / 2, py - sp.h as i32 / 2);
            fb.blit_sprite(sp, bx, by);
            let r = Rect::new(bx, by, bx + sp.w as i32, by + sp.h as i32);
            bb = if bb.is_empty() { r } else { bb.union(&r) };
        }
        let swept = if self.prev.is_empty() { bb } else { self.prev.union(&bb) };
        self.prev = bb;
        swept
    }
}

pub struct Skein {
    pub on: bool,
    s: f32,
    len: f32,
    start: (f32, f32),
    dir: (f32, f32),
    n: usize,
    alt: f32,
    next_in: f32,
    t: f32,
    rng: Rng,
    prev: Rect,
}

impl Skein {
    pub fn new(seed: u64) -> Self {
        let mut rng = Rng::new(seed ^ 0x534B_4549);
        let next_in = rng.range_f32(30.0, 240.0);
        Skein { on: false, s: 0.0, len: 0.0, start: (0.0, 0.0), dir: (1.0, 0.0), n: 9, alt: 260.0, next_in, t: 0.0, rng, prev: Rect::EMPTY }
    }

    /// `band`: (camera origin y, half tile height, top row, bottom row) — the
    /// skein flies across the screen on a row inside it (against the sky).
    fn launch(&mut self, w: f32, h: f32, autumn: bool, band: Option<(f32, f32, f32, f32)>) {
        self.alt = self.rng.range_f32(220.0, 320.0);
        self.n = 7 + self.rng.usize(SKEIN_N - 6);
        self.s = 0.0;
        self.on = true;
        if let Some((oy, hh, lo, hi)) = band {
            // Side-on across the screen (x−y changes, x+y fixed): autumn
            // right-to-left, spring left-to-right, with a slight climb or sink.
            let j = self.rng.range_f32(-0.06, 0.06);
            let (dx, dy) = if autumn { (-0.7071 + j, 0.7071 + j) } else { (0.7071 + j, -0.7071 + j) };
            let m = (dx * dx + dy * dy).sqrt();
            self.dir = (dx / m, dy / m);
            let row = self.rng.range_f32(lo, hi.max(lo + 1.0));
            let sum = (row + self.alt - oy) / hh;
            let mid = (sum * 0.5, sum * 0.5);
            self.len = (w + h) * 0.5 + 8.0;
            self.start = (mid.0 - self.dir.0 * self.len, mid.1 - self.dir.1 * self.len);
            return;
        }
        // The map has no compass yet: autumn passage flies right-to-left
        // across the screen and a little towards the viewer, spring the other
        // way (a V reads best side-on). A little cross-wind either way.
        let jx = self.rng.range_f32(-0.15, 0.15);
        let (dx, dy) = if autumn { (-0.25 + jx, 1.0) } else { (0.25 + jx, -1.0) };
        let m = (dx * dx + dy * dy).sqrt();
        self.dir = (dx / m, dy / m);
        let mid = (self.rng.range_f32(0.3, 0.7) * w, self.rng.range_f32(0.3, 0.7) * h);
        self.len = (w * w + h * h).sqrt() * 0.5 + 8.0;
        self.start = (mid.0 - self.dir.0 * self.len, mid.1 - self.dir.1 * self.len);
    }

    /// `season`: `Some(autumn)` when a passage can fly now (the month allows it
    /// and it is daylight), `None` otherwise.
    pub fn update(&mut self, dt: f32, w: f32, h: f32, season: Option<bool>, band: Option<(f32, f32, f32, f32)>) {
        self.t += dt;
        if self.on {
            self.s += SKEIN_SPEED * dt;
            if self.s > 2.0 * self.len {
                self.on = false;
                // Several passages an hour on a passage day (D183: boosted a little).
                self.next_in = self.rng.range_f32(240.0, 720.0);
            }
            return;
        }
        if let Some(autumn) = season {
            self.next_in -= dt;
            if self.next_in <= 0.0 {
                self.launch(w, h, autumn, band);
            }
        }
    }

    /// Put a passage overhead now, its leader at the middle of its path (shot
    /// tools and tests).
    pub fn start_overhead(&mut self, w: f32, h: f32, autumn: bool, band: Option<(f32, f32, f32, f32)>) {
        self.launch(w, h, autumn, band);
        self.s = self.len;
    }

    pub fn count(&self) -> usize {
        if self.on { self.n } else { 0 }
    }

    pub fn alt(&self) -> f32 {
        self.alt
    }

    /// Tile positions of each bird (leader first), for tests.
    pub fn bird_tile(&self, i: usize) -> (f32, f32) {
        let (lx, ly) = (self.start.0 + self.dir.0 * self.s, self.start.1 + self.dir.1 * self.s);
        if i == 0 {
            return (lx, ly);
        }
        let k = ((i + 1) / 2) as f32;
        let side = if i % 2 == 1 { 1.0 } else { -1.0 };
        // Each follower sits about one wingspan (0.45 tile) behind and 0.35 to
        // the side of the one in front: a V of about 75° (geese fly 60–120°,
        // Badgerow 1988).
        let (px, py) = (-self.dir.1, self.dir.0);
        let wob = 0.04 * (self.t * 0.9 + i as f32).sin();
        // One arm a bird or two longer than the other, as real skeins fly.
        let k = if side < 0.0 { k * 1.05 } else { k };
        (lx - self.dir.0 * 0.45 * k + px * (0.35 * k + wob) * side, ly - self.dir.1 * 0.45 * k + py * (0.35 * k + wob) * side)
    }

    pub fn draw(&mut self, fb: &mut Framebuffer, cam: &Camera, spr: &[Sprite; 3]) -> Rect {
        if !self.on {
            let r = self.prev;
            self.prev = Rect::EMPTY;
            return r;
        }
        let mut bb = Rect::EMPTY;
        for i in 0..self.n {
            let (x, y) = self.bird_tile(i);
            let (px, py) = cam.project(x, y, self.alt as i32);
            // Geese beat steadily, each a little out of step with the next.
            let fr = ((self.t * 3.0 + i as f32 * 0.37) as usize) % 3;
            let sp = &spr[fr];
            let (bx, by) = (px as i32 - sp.w as i32 / 2, py as i32 - sp.h as i32 / 2);
            fb.blit_sprite(sp, bx, by);
            let r = Rect::new(bx, by, bx + sp.w as i32, by + sp.h as i32);
            bb = if bb.is_empty() { r } else { bb.union(&r) };
        }
        let swept = if self.prev.is_empty() { bb } else { self.prev.union(&bb) };
        self.prev = bb;
        swept
    }
}
