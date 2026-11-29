//! B153a: the rarer weather's own particles, in fixed pools like the rest of the
//! overlay (nothing allocates after `new`):
//!
//! * **hail bounces** — a hailstone that lands hops once or twice;
//! * **gale debris** — leaves, paper and twigs blown across the frame;
//! * **heat shimmer** — pale wavering wisps rising off the hot ground;
//! * **diamond dust** — the glints of ice crystals hanging in bitter cold;
//! * **lightning bolts** — a jagged cloud-to-ground stroke with branches.
//!
//! Each system draws only inside the rectangle it reports, because the
//! wallpaper repaints exactly those rectangles every frame.

use crate::{Intensity, Surface};
use map::rng::Rng;
use render::palette::{self, rgb, Color};
use render::Rect;

const BOUNCE_SLOTS: usize = 192;
pub const DEBRIS_POOL: usize = 900;
pub const SHIMMER_POOL: usize = 220;
pub const SPARK_POOL: usize = 900;
/// Steaming vents in hard frost.
pub const STEAM_POOL: usize = 90;
const BOLT_SEGS: usize = 72;

const HAIL: Color = rgb(0xf4, 0xf9, 0xff);
const SHIMMER: Color = rgb(0xff, 0xf1, 0xd6);
const STEAM: Color = rgb(0xe4, 0xf2, 0xfa);
const SPARK: Color = rgb(0xe6, 0xf6, 0xff);
const BOLT_CORE: Color = rgb(0xf8, 0xfb, 0xff);
const BOLT_GLOW: Color = rgb(0xa8, 0xc4, 0xff);
const LEAVES: [Color; 6] = [
    rgb(0x6f, 0x8f, 0x3a),
    rgb(0x9a, 0x6a, 0x2c),
    rgb(0xb8, 0x8a, 0x3c),
    rgb(0x5a, 0x74, 0x30),
    rgb(0xe9, 0xe4, 0xd2), // paper
    rgb(0x7a, 0x5a, 0x3a), // twig
];

#[derive(Clone, Copy, Default)]
struct Bounce {
    x: f32,
    y: f32,
    t: f32,
}

#[derive(Clone, Copy, Default)]
struct Debris {
    x: f32,
    y: f32,
    speed: f32,
    phase: f32,
    wob: f32,
    kind: u8,
}

#[derive(Clone, Copy, Default)]
struct Shimmer {
    x: f32,
    y: f32,
    len: u8,
    phase: f32,
    rise: f32,
}

/// B153a round 2: steaming street vents in bitter cold — thin plumes off
/// warm gratings, the same trick the neon quarter's own steam plays at night.
#[derive(Clone, Copy)]
struct Steam {
    x: f32,
    y: f32,
    len: u8,
    phase: f32,
    rise: f32,
}

#[derive(Clone, Copy, Default)]
struct Spark {
    x: f32,
    y: f32,
    phase: f32,
    rate: f32,
}

#[derive(Clone, Copy, Default)]
struct Seg {
    x0: i16,
    y0: i16,
    x1: i16,
    y1: i16,
    /// B207 r2: part of the main channel (drawn bold), not a fork.
    trunk: bool,
}

/// The extra pools and their clock.
pub struct Extra {
    rng: Rng,
    w: usize,
    h: usize,
    /// Where the current/last strike sits, frame fraction (sheet glow, and a
    /// scene-side cloud light for the bolt).
    glow_x: f32,
    bounces: [Bounce; BOUNCE_SLOTS],
    bounce_i: usize,
    debris: Vec<Debris>,
    debris_n: usize,
    shimmer: Vec<Shimmer>,
    shimmer_n: usize,
    steam: Vec<Steam>,
    steam_n: usize,
    sparks: Vec<Spark>,
    spark_n: usize,
    bolt: [Seg; BOLT_SEGS],
    bolt_n: usize,
    /// Seconds since the bolt struck (the bolt is drawn for ~0.2 s).
    bolt_age: f32,
    t: f32,
    aim: Option<f32>,
    /// B207: how long this bolt is on screen (its flash's duration) and the
    /// flash envelope now (0..1), so the stroke pulses with the return strokes.
    bolt_life: f32,
    bolt_env: f32,
    to_top: bool,
    top_y: i32,
}

/// How long the bolt stays on screen.
const BOLT_LIFE: f32 = 0.22;

const GLOW: Color = rgb(0xe8, 0xf0, 0xff);

#[inline]
fn glow_a(x: i32, y: i32, cx: f32, cy: f32, rx: f32, ry: f32) -> f32 {
    let nx = (x as f32 - cx) / rx;
    let ny = (y as f32 - cy) / ry;
    (1.0 - (nx * nx + ny * ny).sqrt().clamp(0.0, 1.0)).powi(2)
}

impl Extra {
    pub fn new(seed: u64, w: usize, h: usize) -> Self {
        let mut rng = Rng::new(seed ^ 0x153A_0001);
        let (wf, hf) = (w as f32, h as f32);
        let debris = (0..DEBRIS_POOL)
            .map(|_| Debris {
                x: rng.range_f32(-40.0, wf + 40.0),
                y: rng.range_f32(hf * 0.20, hf * 0.98),
                speed: rng.range_f32(0.7, 1.5),
                phase: rng.range_f32(0.0, std::f32::consts::TAU),
                wob: rng.range_f32(6.0, 22.0),
                kind: rng.range(0, LEAVES.len() as i32) as u8,
            })
            .collect();
        let shimmer = (0..SHIMMER_POOL)
            .map(|_| Shimmer {
                x: rng.range_f32(0.0, wf),
                y: rng.range_f32(hf * 0.50, hf * 0.97),
                len: rng.range(24, 70) as u8,
                phase: rng.range_f32(0.0, std::f32::consts::TAU),
                rise: rng.range_f32(3.0, 9.0),
            })
            .collect();
        let sparks = (0..SPARK_POOL)
            .map(|_| Spark {
                x: rng.range_f32(0.0, wf),
                y: rng.range_f32(0.0, hf),
                phase: rng.range_f32(0.0, std::f32::consts::TAU),
                rate: rng.range_f32(1.5, 4.5),
            })
            .collect();
        let steam = (0..STEAM_POOL)
            .map(|_| Steam {
                x: rng.range_f32(0.0, wf),
                y: rng.range_f32(hf * 0.55, hf * 0.97),
                len: rng.range(20, 46) as u8,
                phase: rng.range_f32(0.0, std::f32::consts::TAU),
                rise: rng.range_f32(5.0, 12.0),
            })
            .collect();
        Self {
            rng,
            w,
            h,
            glow_x: 0.5,
            bounces: [Bounce::default(); BOUNCE_SLOTS],
            bounce_i: 0,
            debris,
            debris_n: 0,
            shimmer,
            shimmer_n: 0,
            steam,
            steam_n: 0,
            sparks,
            spark_n: 0,
            bolt: [Seg::default(); BOLT_SEGS],
            bolt_n: 0,
            bolt_age: 9.0,
            t: 0.0,
            aim: None,
            bolt_life: BOLT_LIFE,
            bolt_env: 1.0,
            to_top: false,
            top_y: 0,
        }
    }

    pub fn any(&self) -> bool {
        self.debris_n > 0
            || self.shimmer_n > 0
            || self.spark_n > 0
            || self.bolt_age < self.bolt_life
            || self.bounces.iter().any(|b| b.t > 0.0)
    }

    /// Where the current/last strike sits, frame fraction (the cloud glow).
    pub fn strike_x(&self) -> f32 {
        self.glow_x
    }

    /// B153a round 2: a sheet or a flicker lights the clouds from inside: a
    /// soft radial glow high in the sky band, brightest at the strike, so at
    /// night the clouds stand lit instead of the whole frame washing milky.
    pub fn draw_glow<S: Surface>(&self, s: &mut S, land: usize, alpha: f32) {
        if alpha <= 0.01 {
            return;
        }
        let (w, h) = (self.w as i32, self.h as i32);
        let (cx, cy) = (self.glow_x * w as f32, h as f32 * 0.14);
        // B153a round 2: a lit cloud REGION, not a full-band lift — the patch
        // is about a quarter of the sky wide, so at night one can say where.
        let (rx, ry) = (w as f32 * 0.26, h as f32 * 0.30);
        let top = 0i32;
        let bottom = (land as i32).clamp(8, h);
        for y in top..bottom {
            for x in (0..w).step_by(2) {
                // every other column: cheap, it is a glow. B153a round 2: the
                // in-cloud read has to survive at night (a phone can see the
                // clouds light from inside), so the glow is drawn 1.5x the
                // flash's own lift — it only paints sky above the land line.
                let a = (alpha * 1.5) * glow_a(x, y, cx, cy, rx, ry);
                if a > 0.01 {
                    s.put_blended(x, y, GLOW, a.min(0.9));
                }
            }
        }
    }

    /// The box the glow can touch (the sky band above the land line).
    pub fn glow_rect(&self, land: usize) -> Rect {
        let w = self.w as i32;
        let cx = self.glow_x * w as f32;
        let rx = w as f32 * 0.44;
        let bottom = (land as i32).clamp(8, self.h as i32);
        Rect::new((cx - rx) as i32, 0, (cx + rx) as i32 + 1, bottom)
    }

    /// A hailstone landed at `(x, y)`.
    pub fn bounce(&mut self, x: f32, y: f32) {
        self.bounces[self.bounce_i] = Bounce { x, y, t: 0.32 };
        self.bounce_i = (self.bounce_i + 1) % BOUNCE_SLOTS;
    }

    pub fn update(&mut self, dt: f32, i: &Intensity, snowing_or_raining: bool) {
        self.t += dt;
        let (wf, hf) = (self.w as f32, self.h as f32);
        for b in &mut self.bounces {
            if b.t > 0.0 {
                b.t -= dt;
            }
        }
        if self.bolt_age < 9.0 {
            self.bolt_age += dt;
        }

        // gale debris (B153a round 2: a gale's *still* must read - the lean of
        // the trees is motion, so what carries the frame is what is flying:
        // more of it, and from a lower threshold, up to half the pool).
        let g = ((i.gale - 0.30) / 0.70).clamp(0.0, 1.0);
        let n = ((g * DEBRIS_POOL as f32 * 1.8) as usize).min(DEBRIS_POOL);
        self.debris_n = n;
        let dir = if i.wind_x > 1.0 { 1.0 } else { -1.0 };
        let blow = i.wind_x.abs().max(160.0);
        for k in 0..n {
            let d = &mut self.debris[k];
            d.phase += dt * 3.0 * d.speed;
            d.x += dir * blow * 1.15 * d.speed * dt;
            d.y += (d.phase.sin() * d.wob) * dt + 6.0 * dt;
            if d.x < -40.0 {
                d.x += wf + 80.0;
            } else if d.x > wf + 40.0 {
                d.x -= wf + 80.0;
            }
            if d.y > hf + 4.0 {
                d.y = self.rng.range_f32(hf * 0.15, hf * 0.6);
            } else if d.y < hf * 0.10 {
                d.y = hf * 0.10;
            }
        }

        // heat shimmer
        let hn = if i.heat > 0.05 && !snowing_or_raining {
            ((i.heat * SHIMMER_POOL as f32) as usize).max(60).min(SHIMMER_POOL)
        } else {
            0
        };
        self.shimmer_n = hn;
        for k in 0..hn {
            let s = &mut self.shimmer[k];
            s.phase += dt * 2.6;
            s.y -= s.rise * dt * 1.3;
            if s.y < hf * 0.42 {
                s.y = hf * self.rng.range_f32(0.88, 0.99);
                s.x = self.rng.range_f32(0.0, wf);
            }
        }

        // diamond dust: bitter cold, nothing falling
        let sn = if i.cold > 0.05 && !snowing_or_raining {
            // B153a round 2: a hard frost fills the air - the glints must
            // sparkle across the frame, not one per few city blocks.
            ((i.cold * SPARK_POOL as f32) as usize).max(180).min(SPARK_POOL)
        } else {
            0
        };
        self.spark_n = sn;
        for k in 0..sn {
            let s = &mut self.sparks[k];
            s.phase += dt * s.rate;
            s.y += 4.0 * dt;
            if s.y > hf {
                s.y -= hf;
            }
        }

        // steaming vents: a hard frost breathes off the warm street
        let tn = if i.cold > 0.5 && !snowing_or_raining {
            ((self.steam.len() as f32 * (i.cold - 0.5) * 2.2) as usize).clamp(12, self.steam.len())
        } else {
            0
        };
        self.steam_n = tn;
        for k in 0..tn {
            let p = &mut self.steam[k];
            p.phase += dt * 1.35;
            p.y -= p.rise * dt * 0.5;
            if p.y < hf * 0.34 {
                p.y = self.rng.range_f32(hf * 0.60, hf * 0.97);
                p.x = self.rng.range_f32(0.0, wf);
            }
        }
    }

    pub fn aim(&mut self, x_frac: Option<f32>) {
        self.aim = x_frac;
    }

    pub fn aim_value(&self) -> Option<f32> {
        self.aim
    }

    pub fn set_bolt_env(&mut self, e: f32) {
        self.bolt_env = e;
    }

    /// B207: strike a bolt that lasts `life` s; `top_y` ends it exactly on
    /// the roof of the tallest structure at the aimed column instead of
    /// somewhere down the ground below it.
    pub fn strike_to(&mut self, ground: Option<&Vec<i32>>, top_y: Option<i32>, life: f32) {
        self.to_top = top_y.is_some();
        self.top_y = top_y.unwrap_or(0);
        self.strike(ground);
        self.to_top = false;
        self.bolt_life = life.max(0.1);
    }

    /// The overlay's own half of the strike: where the stroke sits and (for
    /// the no-stroke kinds) a soft glow that lights the clouds from inside.
    /// For a bolt, `strike(ground)` keeps its own aimed x; this only names the
    /// glow for a sheet or a flicker, and is called at every strike.
    pub fn place_strike(&mut self, x_frac: f32) {
        self.glow_x = self.aim.unwrap_or_else(|| x_frac.clamp(0.02, 0.98)).clamp(0.02, 0.98);
    }

    /// Strike a bolt: a jagged stroke from the cloud base to the ground
    /// profile, with two short branches. `ground` is the per-column landing y.
    pub fn strike(&mut self, ground: Option<&Vec<i32>>) {
        let (wf, hf) = (self.w as f32, self.h as f32);
        let x0 = match self.aim {
            Some(f) if self.to_top => (f * wf).clamp(8.0, wf - 8.0),
            Some(f) => (f * wf + self.rng.range_f32(-120.0, 120.0)).clamp(8.0, wf - 8.0),
            None => self.rng.range_f32(wf * 0.06, wf * 0.94),
        };
        let gy = ground
            .and_then(|g| g.get(x0 as usize).copied())
            .map(|v| v as f32)
            .unwrap_or(hf * 0.5);
        let end_y = if self.to_top {
            (self.top_y as f32).clamp(hf * 0.05, hf - 2.0)
        } else {
            (gy + self.rng.range_f32(0.15, 0.85) * (hf - gy)).clamp(hf * 0.2, hf - 2.0)
        };
        let top = (hf * 0.02).max(0.0);
        let steps = 22usize;
        let zig = (hf / 540.0).clamp(1.0, 3.0);
        let mut x = x0;
        let mut n = 0usize;
        let mut prev = (x, top);
        for k in 1..=steps {
            let y = top + (end_y - top) * k as f32 / steps as f32;
            // B207 r2: kinks and forks scale with the frame (they were sized
            // for a ~540 px frame and read as a straight wire at 1440).
            x += self.rng.range_f32(-9.0, 9.0) * zig;
            if self.to_top {
                // Steered onto the roof over the last third, not one sideways
                // jump at the end.
                let u = (k as f32 / steps as f32 - 0.66).max(0.0) / 0.34;
                x += (x0 - x) * u;
            }
            if n < BOLT_SEGS - 8 {
                self.bolt[n] = Seg { x0: prev.0 as i16, y0: prev.1 as i16, x1: x as i16, y1: y as i16, trunk: true };
                n += 1;
            }
            // a branch now and then
            if k % 7 == 3 && n < BOLT_SEGS - 4 {
                let dirx = if self.rng.chance(0.5) { 1.0 } else { -1.0 };
                let (mut bx, mut by) = (x, y);
                for _ in 0..3 {
                    let nx = bx + dirx * self.rng.range_f32(4.0, 10.0) * zig;
                    let ny = by + self.rng.range_f32(3.0, 9.0) * zig;
                    self.bolt[n] = Seg { x0: bx as i16, y0: by as i16, x1: nx as i16, y1: ny as i16, trunk: false };
                    n += 1;
                    bx = nx;
                    by = ny;
                }
            }
            prev = (x, y);
        }
        self.bolt_n = n;
        self.bolt_age = 0.0;
        self.bolt_life = BOLT_LIFE;
        // The bolt's own x (the scene lights the cloud there too).
        self.glow_x = (x0 / wf).clamp(0.02, 0.98);
    }

    // ---- drawing -----------------------------------------------------------

    pub fn draw<S: Surface>(&self, s: &mut S, i: &Intensity) {
        let world = s.world_bounds();
        for b in &self.bounces {
            if b.t <= 0.0 {
                continue;
            }
            let (x, y) = bounce_pos(b);
            if y < world.y0 - 8 || y > world.y1 + 8 {
                continue;
            }
            s.put_blended(x, y, HAIL, 0.95);
            s.put_blended(x + 1, y, HAIL, 0.85);
            s.put_blended(x, y + 1, HAIL, 0.75);
            s.put_blended(x + 1, y + 1, HAIL, 0.55);
        }
        for k in 0..self.debris_n {
            let d = &self.debris[k];
            let (x, y) = (d.x as i32, d.y as i32);
            if y < world.y0 - 2 || y > world.y1 + 2 {
                continue;
            }
            let c = LEAVES[d.kind as usize % LEAVES.len()];
            // a tumbling piece: 3x2 face-on, 4x1 edge-on, with a streak behind it
            let back = if i.wind_x > 1.0 { -1 } else { 1 };
            for k in 1..=4 {
                s.put_blended(x + back * (k + 1), y, c, 0.40 - 0.08 * k as f32);
            }
            if (d.phase.sin()) > 0.0 {
                for (dx, dy, sh) in [(0, 0, 1.0), (1, 0, 1.0), (2, 0, 0.85), (0, 1, 0.85), (1, 1, 1.0), (2, 1, 0.8)] {
                    s.put(x + dx, y + dy, if sh < 1.0 { palette::shade(c, sh) } else { c });
                }
            } else {
                for (dx, sh) in [(-1, 1.0), (0, 1.0), (1, 0.85), (2, 0.8)] {
                    s.put(x + dx, y, if sh < 1.0 { palette::shade(c, sh) } else { c });
                }
            }
        }
        // B153a round 2: the wavers carry - they were too faint to carry at
        // phone size (the verification sheet said so), so stronger, longer,
        // and clumped near the ground where hot asphalt actually stands.
        let a = (0.42 + 0.44 * i.heat).min(0.85);
        for k in 0..self.shimmer_n {
            let sh = &self.shimmer[k];
            let y0 = sh.y as i32;
            if y0 < world.y0 - 4 || y0 > world.y1 + 4 {
                continue;
            }
            for q in 0..sh.len as i32 {
                let wav = ((sh.phase + q as f32 * 0.45).sin() * 2.4) as i32;
                // bright in the middle, fading at both ends
                let e = 1.0 - ((q as f32 / sh.len as f32) * 2.0 - 1.0).abs();
                s.put_blended(sh.x as i32 + q, y0 + wav, SHIMMER, a * (0.42 + 0.58 * e));
                s.put_blended(sh.x as i32 + q, y0 + wav + 1, SHIMMER, 0.6 * a * (0.35 + 0.65 * e));
            }
        }
        // The steaming vents: a soft plume climbing off a warm grate — widest
        // pale column, thinning as it rises, drifting with its own curl.
        let sa = 0.62;
        for k in 0..self.steam_n {
            let p = &self.steam[k];
            let y0 = p.y as i32;
            if y0 < world.y0 || y0 > world.y1 {
                continue;
            }
            let len = p.len as i32;
            for q in 0..len {
                let e = 1.0 - q as f32 / len as f32;
                let wav = ((p.phase + q as f32 * 0.5).sin() * 2.6) as i32;
                s.put_blended(p.x as i32 + wav, y0 - q, STEAM, sa * e);
                if e > 0.4 {
                    s.put_blended(p.x as i32 + wav + 1, y0 - q, STEAM, sa * (e - 0.3));
                }
            }
        }
        for k in 0..self.spark_n {
            let sp = &self.sparks[k];
            let tw = sp.phase.sin();
            if tw < 0.45 {
                continue;
            }
            let c = ((tw - 0.45) / 0.55).clamp(0.0, 1.0);
            let (x, y) = (sp.x as i32, sp.y as i32);
            // B153a round 2: a glint that carries - the crystals flash with a
            // hard white cross, not a single dim pixel.
            s.put_blended(x, y, SPARK, 0.98 * c);
            if c > 0.55 {
                s.put_blended(x - 1, y, SPARK, 0.75 * c);
                s.put_blended(x + 1, y, SPARK, 0.75 * c);
                s.put_blended(x, y - 1, SPARK, 0.62 * c);
                s.put_blended(x, y + 1, SPARK, 0.62 * c);
            }
            if c > 0.85 {
                s.put_blended(x - 2, y, SPARK, 0.4);
                s.put_blended(x + 2, y, SPARK, 0.4);
            }
        }
        if self.bolt_age < self.bolt_life && self.bolt_n > 0 {
            // B207: the stroke pulses with the return strokes (the flash's own
            // envelope), never quite out between them (the channel glows).
            let a = (0.25 + 0.75 * self.bolt_env).min(1.0) * if self.bolt_age > self.bolt_life * 0.8 { 0.6 } else { 1.0 };
            // B207 r2: at 7040x1440 a 1 px core and 1 px glow vanished at
            // phone size. The first segments (the main channel, struck first)
            // get a 3 px white core with a blue halo out to 5 px; the forks a
            // 1 px core and a 2 px halo.
            for sg in &self.bolt[..self.bolt_n] {
                let (core, halo) = if sg.trunk { (1, 5) } else { (0, 2) };
                line(s, sg, |s, x, y| {
                    for d in (core + 1)..=halo {
                        let f = 0.42 * a * (1.0 - (d - core - 1) as f32 / (halo - core) as f32);
                        s.put_blended(x - d, y, BOLT_GLOW, f);
                        s.put_blended(x + d, y, BOLT_GLOW, f);
                    }
                    for d in -core..=core {
                        s.put_blended(x + d, y, BOLT_CORE, 0.97 * a);
                    }
                });
            }
        }
    }

    /// Rectangles everything above can touch this frame.
    pub fn rects(&self, out: &mut Vec<Rect>) {
        for b in &self.bounces {
            if b.t <= 0.0 {
                continue;
            }
            let (x, y) = bounce_pos(b);
            out.push(Rect::new(x, y, x + 2, y + 2));
        }
        for k in 0..self.debris_n {
            let d = &self.debris[k];
            let (x, y) = (d.x as i32, d.y as i32);
            // the piece (x-1..x+2) and its streak (up to 5 px behind, either way)
            out.push(Rect::new(x - 6, y, x + 7, y + 2));
        }
        for k in 0..self.shimmer_n {
            let sh = &self.shimmer[k];
            out.push(Rect::new(sh.x as i32, sh.y as i32 - 2, sh.x as i32 + sh.len as i32, sh.y as i32 + 4));
        }
        for k in 0..self.steam_n {
            let p = &self.steam[k];
            out.push(Rect::new(p.x as i32 - 4, p.y as i32 - p.len as i32, p.x as i32 + 4, p.y as i32 + 1));
        }
        for k in 0..self.spark_n {
            let sp = &self.sparks[k];
            if sp.phase.sin() < 0.45 {
                continue;
            }
            let (x, y) = (sp.x as i32, sp.y as i32);
            out.push(Rect::new(x - 2, y - 1, x + 3, y + 2));
        }
        if self.bolt_age < self.bolt_life && self.bolt_n > 0 {
            // one small box per segment: a single bounding box of a long stroke
            // is mostly empty and the shared-memory export copies what it names
            for sg in &self.bolt[..self.bolt_n] {
                let (xa, xb) = ((sg.x0 as i32).min(sg.x1 as i32), (sg.x0 as i32).max(sg.x1 as i32));
                let (ya, yb) = ((sg.y0 as i32).min(sg.y1 as i32), (sg.y0 as i32).max(sg.y1 as i32));
                out.push(Rect::new(xa - 6, ya, xb + 7, yb + 1));
            }
        }
    }
}

/// Where a bounce is drawn now: a parabola, up then back down.
fn bounce_pos(b: &Bounce) -> (i32, i32) {
    let u = (1.0 - b.t / 0.32).clamp(0.0, 1.0);
    let h = 4.0 * u * (1.0 - u) * 9.0;
    (b.x as i32, (b.y - h) as i32)
}

/// Plot a segment one pixel per row (or column for flat segments).
fn line<S: Surface>(s: &mut S, sg: &Seg, mut plot: impl FnMut(&mut S, i32, i32)) {
    let (x0, y0, x1, y1) = (sg.x0 as i32, sg.y0 as i32, sg.x1 as i32, sg.y1 as i32);
    let n = (x1 - x0).abs().max((y1 - y0).abs()).max(1);
    for k in 0..=n {
        let x = x0 + (x1 - x0) * k / n;
        let y = y0 + (y1 - y0) * k / n;
        plot(s, x, y);
    }
}
