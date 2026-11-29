//! CityLive Iso weather overlay (M6, brief B14).
//!
//! Cheap effects, drawn *on top of a finished frame* and driven
//! entirely by a [`world::Weather`] snapshot (which the `world` crate refreshes
//! on its own cadence; P6 keeps accumulation coarse, so the effects here are
//! pure per-frame cosmetics):
//!
//! * **rain** — thin slanted 1-px streaks, one per pool slot, slant set by the
//!   wind (speed + direction), density from precipitation, short-lived splash
//!   dots at the bottom in heavy rain;
//! * **snow** — slow 1-2 px flakes with a per-flake lateral sway, density from
//!   precipitation;
//! * **fog / mist** — a translucent light wash whose strength grows towards the
//!   bottom of the frame (mist hugs the ground), driven by visibility and the
//!   fog flag;
//! * **cloud shadow** — *not here any more* (B61c/D74): the clouds' shadows are
//!   B57's, cast through the B60 light model from the cloud field the same
//!   weather drives (`render::clouds`, `Scene::cloud_tick`). This crate used to
//!   drift a few large ellipses of its own, which meant two shadow systems on
//!   one sky; the overcast dimming wash stayed, in the ambient;
//! * **lightning** — during thunder (WMO ≥ 95) an occasional brief
//!   whole-frame white flash with a sharp attack and an exponential decay.
//!
//! [`Fx`] owns all particles in fixed pools created once in [`Fx::new`]
//! (nothing allocates in `update`/`draw`), everything is deterministic in
//! `(seed, dt-sequence, weather-sequence)`, and [`Fx::is_active`] is `false`
//! for clear weather so the wallpaper can skip the pass entirely.
//!
//! This crate does **not** accumulate anything (snow depth, wet ground — that
//! is the sim's business, M6 proper); it only paints what a snapshot says is
//! happening right now.
//!
//! Overlay colours are defined here rather than in `render::palette` because
//! this brief is add-only (`crates/weather_fx` and `tools/weather-strip`);
//! when the effects are wired into the renderer the constants can join the
//! palette tables for season/night swaps (planner's call).

pub mod ease;
pub mod extras;
pub mod intensities;
pub mod look;

pub use intensities::Intensity;

use map::rng::Rng;
use render::framebuffer::Framebuffer;
use render::palette::{self, Color, rgb};

/// Maximum streaks in the rain pool (pool is fixed; intensity selects a
/// prefix of it). B85 round 2: raised so a downpour is a curtain — several
/// hundred streaks per screen-height band across the 7040-wide union — and
/// clearly visible at phone size once downsampled, still inside the 2 ms budget.
pub const RAIN_POOL: usize = 5000;

/// Maximum flakes in the snow pool. B153a: 600 was a 960x540 pool; across the
/// 7040x1440 union a heavy snowfall was a handful of faint dots, so it is sized
/// like the rain's.
pub const SNOW_POOL: usize = 5000;

/// Fixed ring of splash slots (heavy rain only). B85 round 2: a downpour lands
/// thousands of drops a second, so the ring is large enough that the ground
/// "boils" with crowns instead of overwriting them before they fade.
const SPLASH_SLOTS: usize = 512;

/// Fixed ring of water-ripple slots (rain on water and puddles).
const RIPPLE_SLOTS: usize = 384;

/// B189: rain this light already splashes and rings (a drizzle is not dry ground).
const RIPPLE_LIFE: f32 = 0.85;
const PUDDLE_LIFE: f32 = 0.45;
const SPLASH_LIFE: f32 = 0.12;
const RING_MIN: f32 = 0.08;

const SURF_WATER: u8 = 1;
const SURF_LANE: u8 = 2;
const SURF_GROUND: u8 = 3;
const SURF_ROOF: u8 = 4;
const SURF_WALL: u8 = 5;

const TAU: f32 = std::f32::consts::TAU;

// ---- overlay colours ------------------------------------------------------
//
// B61b: the washes and the cloud shadows moved into `render::weather` (the
// scene paints them, so a steady sky costs nothing per frame). Their colours
// and the fixed-point blend maths went with them, and are re-exported here so
// the strip tools and the tests keep using one source of truth.
pub use render::weather::{DIM, FLASH, FOG, MIST, SNOW_HAZE};

/// Splash dot (a bright water pop).
const SPLASH: Color = rgb(0xe8, 0xf7, 0xff);
/// Night streetlamp warmth caught by falling drops and splashes.
const LAMP_WARM: Color = rgb(0xff, 0xd4, 0x8a);
/// Snow flake (bright, near-white, faintly blue).
const SNOW: Color = rgb(0xf2, 0xf7, 0xff);
/// Sandstorm streaks and the dust veil (D66): bleached ochre, the colour the
/// old CityLive's dune sea gave its air.
const DUST: Color = rgb(0xd8, 0xb4, 0x80);
/// B153a: a hailstone: white with a trace of blue.
const HAILC: Color = rgb(0xf6, 0xfa, 0xff);
/// A hailstone's shaded belly (blue-white).
const SHADER: Color = rgb(0xb4, 0xd0, 0xec);

/// One pooled rain streak (B85: the pool also carries the sandstorm's grit).
///
/// `depth` is 0 (far, fine and faint) .. 1 (near, long and bright) and picks
/// the layer the drop falls in; `bright` is its own brightness 0..1. `len` is
/// the base particle length the grit uses too, and the rain's visible streak is
/// `len` stretched by `depth`.
#[derive(Clone, Copy, Debug)]
struct Drop {
    x: f32,
    y: f32,
    len: u8,
    speed: f32,
    depth: f32,
    bright: f32,
}

/// One pooled snow flake.
#[derive(Clone, Copy, Debug)]
struct Flake {
    x: f32,
    y: f32,
    /// 1 or 2 px.
    size: u8,
    /// Fall speed, px/s.
    speed: f32,
    /// Sway amplitude, px.
    sway_a: f32,
    /// Sway angular speed, rad/s.
    sway_w: f32,
    phase: f32,
    /// Constant personal drift, px/s (gust variation).
    drift: f32,
}

/// One short-lived splash dot: `t` is the remaining life, s. `y` is where it
/// lands (B85: in the scene's depth, not the screen bottom).
#[derive(Clone, Copy, Debug)]
struct Splash {
    x: f32,
    y: f32,
    t: f32,
}

/// One expanding ring ripple on water or a puddle (B85 r2 / B189): `t` is the
/// remaining life, s; the ring grows from nothing to its full radius as `t`
/// runs out.
#[derive(Clone, Copy, Debug)]
struct Ripple {
    x: f32,
    y: f32,
    t: f32,
    puddle: bool,
}

/// Lightning flash scheduling + envelope.
///
/// B207 (NOAA NSSL): an ordinary storm flashes 1-10 times a minute; a flash
/// lasts 0.2-0.5 s. About a quarter are cloud-to-ground, and a ground flash is
/// 3-4 return strokes 40-60 ms apart down the same channel, each a sharp
/// spike; the rest are in-cloud — broader, dimmer pulses that light the cloud
/// deck from inside. The envelope is the brightest of its pulses at `t`.
#[derive(Clone, Copy, Debug)]
struct Flash {
    /// Elapsed time since the flash started, s (only while `live`).
    t: f32,
    /// Peak white alpha.
    peak: f32,
    /// Total lifetime, s.
    dur: f32,
    /// Time until the next flash, s (only while idle).
    next_in: f32,
    live: bool,
    /// The pulses: start (s), relative amplitude, rise (s), decay (s).
    pulses: [(f32, f32, f32, f32); 4],
    n: usize,
}

impl Default for Flash {
    fn default() -> Self {
        Self { t: 0.0, peak: 0.0, dur: 0.0, next_in: 0.0, live: false, pulses: [(0.0, 0.0, 0.035, 0.075); 4], n: 0 }
    }
}

impl Flash {
    fn scheduled(&mut self, next_in: f32) {
        self.t = 0.0;
        self.peak = 0.0;
        self.dur = 0.0;
        self.next_in = next_in;
        self.live = false;
    }

    /// One pulse (the pre-B207 shape: a ~35 ms attack, then a 75 ms decay).
    fn begin(&mut self, peak: f32, dur: f32) {
        self.begin_pulses(peak, dur, &[(0.0, 1.0, 0.035, 0.075)]);
    }

    fn begin_pulses(&mut self, peak: f32, dur: f32, p: &[(f32, f32, f32, f32)]) {
        self.t = 0.0;
        self.peak = peak;
        self.dur = dur;
        self.live = true;
        self.next_in = 0.0;
        self.n = p.len().min(4);
        self.pulses[..self.n].copy_from_slice(&p[..self.n]);
    }

    /// Current white alpha (0 .. peak).
    fn alpha(&self) -> f32 {
        if !self.live {
            return 0.0;
        }
        let mut a = 0.0f32;
        for &(t0, amp, rise, decay) in &self.pulses[..self.n] {
            let dt = self.t - t0;
            if dt < 0.0 {
                continue;
            }
            let e = if dt < rise { dt / rise } else { (-((dt - rise) / decay)).exp() };
            a = a.max(amp * e);
        }
        self.peak * a
    }
}

/// B207: flashes per minute for a thunderstorm code (NSSL: 1-10 in an
/// ordinary storm; a hail-bearing cell is the busy end).
pub fn flash_rate_per_min(code: u16) -> f32 {
    match code {
        96 => 5.0,
        99 => 8.0,
        _ => 3.0,
    }
}

/// A fixed-pool, allocation-free weather overlay; see the crate docs.
pub struct Fx {
    w: usize,
    h: usize,
    rng: Rng,
    inten: Intensity,
    /// B67: the intensities follow the forecast through a spring, so a front
    /// builds and clears over minutes instead of switching on a frame.
    ease: ease::IntensityEase,
    drops: Vec<Drop>,
    flakes: Vec<Flake>,
    splashes: [Splash; SPLASH_SLOTS],
    splash_i: usize,
    ripples: [Ripple; RIPPLE_SLOTS],
    ripple_i: usize,
    /// B189: how bright the sky is, 0 (night) .. 1 (day): rain is a pale
    /// grey-blue that darkens with it instead of glowing white at night.
    light: f32,
    flash: Flash,
    /// Active prefix length of each pool (density from intensity).
    drops_n: usize,
    flakes_n: usize,
    /// Active dust streaks (the same pool as the rain, moved sideways).
    dust_n: usize,
    /// Latched in `update`; what `is_active`/`draw` report.
    active: bool,
    /// B85: where the ground (or a roof/tree) sits per column, in frame y — the
    /// drops splash here instead of at the screen bottom. `None` before the
    /// scene hands one over (the strip tools), in which case the frame bottom
    /// is the fallback.
    ground: Option<Vec<i32>>,
    /// B85 r2: the water surface per column (frame y, or -1 = no water) — a drop
    /// that lands on it makes a ring ripple instead of a ground crown.
    water: Option<Vec<i32>>,
    /// B189: 4x4-cell surface classification (`0=sky, 1=water, 2=lane, 3=ground,
    /// 4=roof, 5=wall`) so ripples land on all water and puddles and splashes
    /// never stick on vertical walls.
    surfaces: Option<(Vec<u8>, usize, usize)>,
    /// B189: 16x16-cell streetlamp cone intensity (0..255) for night rain.
    lamp_map: Vec<u8>,
    lamp_gw: usize,
    lamp_gh: usize,
    /// Precomputed 2:1 elliptical ring pixel offsets for radii `rx = 1..=9`.
    rings: [([(i8, i8); 48], u8); 9],
    /// B61b: the static contribution (washes + cloud shadows), kept up to date by
    /// `update` so reading it allocates nothing and the scene can paint it.
    ambient: render::Ambient,
    /// B153a: hail bounces, gale debris, heat shimmer, diamond dust, bolts.
    extra: extras::Extra,
    /// B153a: seconds of weather this overlay has lived (shower bursts).
    clock: f32,
    /// B153a: the shower cell passing over, 0..1 (1 = under its core).
    burst: f32,
    /// B153a: kind of the current strike: 0 sheet, 1 ground bolt, 2 flicker.
    strike_kind: u8,
    /// B207: where the tallest structure's roof is (frame fraction, top row),
    /// and whether the last ground stroke went to it.
    tall: Option<(f32, i32)>,
    struck_tall: bool,
    force_tall: bool,
    /// B207 r3: flashes begun so far (the wallpaper tells the feed about a
    /// new one that hit the tallest roof).
    strikes: u32,
}

/// What the particles can paint on (B61b): the whole-frame `Framebuffer` of a
/// layer-shell frame, or one head's slice of the shared buffer.
pub trait Surface {
    fn put(&mut self, x: i32, y: i32, c: Color);
    /// The part of the frame this surface can paint, in frame coordinates. The
    /// wallpaper paints one head at a time, so a drop that is on another head
    /// must be skipped rather than walked over and clipped pixel by pixel.
    fn world_bounds(&self) -> render::Rect;
    fn put_blended(&mut self, x: i32, y: i32, c: Color, cov: f32);
    /// Fast integer alpha blend (`a` in 0..=255).
    #[inline]
    fn put_alpha(&mut self, x: i32, y: i32, c: Color, a: u8) {
        if a > 0 {
            self.put_blended(x, y, c, a as f32 * (1.0 / 255.0));
        }
    }
}

impl Surface for Framebuffer {
    #[inline]
    fn world_bounds(&self) -> render::Rect {
        render::Rect::new(0, 0, self.w as i32, self.h as i32)
    }
    #[inline]
    fn put(&mut self, x: i32, y: i32, c: Color) {
        Framebuffer::put(self, x, y, c);
    }
    #[inline]
    fn put_blended(&mut self, x: i32, y: i32, c: Color, cov: f32) {
        Framebuffer::put_blended(self, x, y, c, cov);
    }
    #[inline]
    fn put_alpha(&mut self, x: i32, y: i32, c: Color, a: u8) {
        Framebuffer::put_alpha(self, x, y, c, a);
    }
}

/// A surface viewed through an offset: pixel `(0,0)` here is `(ox, oy)` there.
struct Shifted<'a, S: Surface> {
    s: &'a mut S,
    ox: i32,
    oy: i32,
}

impl<S: Surface> Surface for Shifted<'_, S> {
    #[inline]
    fn world_bounds(&self) -> render::Rect {
        let r = self.s.world_bounds();
        render::Rect::new(r.x0 + self.ox, r.y0 + self.oy, r.x1 + self.ox, r.y1 + self.oy)
    }
    #[inline]
    fn put(&mut self, x: i32, y: i32, c: Color) {
        self.s.put(x - self.ox, y - self.oy, c);
    }
    #[inline]
    fn put_blended(&mut self, x: i32, y: i32, c: Color, cov: f32) {
        self.s.put_blended(x - self.ox, y - self.oy, c, cov);
    }
    #[inline]
    fn put_alpha(&mut self, x: i32, y: i32, c: Color, a: u8) {
        self.s.put_alpha(x - self.ox, y - self.oy, c, a);
    }
}

/// Precompute 2:1 elliptical ring pixel offsets for radii `rx = 1..=9`.
fn build_ring_tables() -> [([(i8, i8); 48], u8); 9] {
    let mut out = [([(0i8, 0i8); 48], 0u8); 9];
    for i in 0..9usize {
        let rx = (i + 1) as f32;
        let ry = (rx * 0.45).round().max(1.0);
        let mut pts = [(0i8, 0i8); 48];
        let mut n = 0usize;
        let steps = 64;
        for k in 0..steps {
            let a = TAU * k as f32 / steps as f32;
            let dx = (a.cos() * rx).round() as i8;
            let dy = (a.sin() * ry).round() as i8;
            if !pts[..n].contains(&(dx, dy)) && n < 48 {
                pts[n] = (dx, dy);
                n += 1;
            }
        }
        out[i] = (pts, n as u8);
    }
    out
}

impl Fx {
    /// Create the pools for a `w×h` frame.  Deterministic in `seed`; all
    /// randomness afterwards comes from the same stream, so identical
    /// `(seed, dt, weather)` sequences produce identical frames.
    pub fn new(seed: u64, w: usize, h: usize) -> Self {
        let mut rng = Rng::new(seed ^ 0x7E47_391B);
        let wf = w as f32;
        let hf = h as f32;

        // Drops are seeded a margin outside the frame so the screen fills
        // gradually instead of starting fully rained-out. B85 round 2: three
        // depth layers — far (fine, faint, slow), mid, near (long, bright, fast,
        // 2 px wide) — weighted towards the layers you actually see, so a rain
        // or downpour reads as rain at phone size instead of a faint sprinkle.
        let mut drops = Vec::with_capacity(RAIN_POOL);
        for _ in 0..RAIN_POOL {
            let r = rng.range_f32(0.0, 1.0);
            let (depth, speed, len, bright) = if r < 0.40 {
                (0.15 + rng.range_f32(0.0, 1.0) * 0.25, 320.0 + rng.range_f32(0.0, 1.0) * 200.0, 5 + rng.range(0, 4) as u8, 0.45 + rng.range_f32(0.0, 1.0) * 0.20)
            } else if r < 0.80 {
                (0.50 + rng.range_f32(0.0, 1.0) * 0.25, 520.0 + rng.range_f32(0.0, 1.0) * 200.0, 6 + rng.range(0, 4) as u8, 0.65 + rng.range_f32(0.0, 1.0) * 0.20)
            } else {
                (0.80 + rng.range_f32(0.0, 1.0) * 0.20, 720.0 + rng.range_f32(0.0, 1.0) * 230.0, 7 + rng.range(0, 5) as u8, 0.82 + rng.range_f32(0.0, 1.0) * 0.18)
            };
            drops.push(Drop {
                x: rng.range_f32(-60.0, wf + 60.0),
                y: rng.range_f32(-hf, hf),
                len,
                speed,
                depth,
                bright,
            });
        }
        let mut flakes = Vec::with_capacity(SNOW_POOL);
        for _ in 0..SNOW_POOL {
            flakes.push(Flake {
                x: rng.range_f32(-20.0, wf + 20.0),
                y: rng.range_f32(-hf, hf),
                size: if rng.chance(0.08) { 3 } else if rng.chance(0.42) { 2 } else { 1 },
                speed: rng.range_f32(16.0, 44.0),
                sway_a: rng.range_f32(6.0, 18.0),
                sway_w: rng.range_f32(0.4, 1.2),
                phase: rng.range_f32(0.0, TAU),
                drift: rng.range_f32(-8.0, 8.0),
            });
        }
        let rings = build_ring_tables();
        let mut fx = Self {
            w,
            h,
            rng,
            inten: Intensity::default(),
            ease: ease::IntensityEase::default(),
            drops,
            flakes,
            splashes: [Splash { x: 0.0, y: 0.0, t: 0.0 }; SPLASH_SLOTS],
            splash_i: 0,
            ripples: [Ripple { x: 0.0, y: 0.0, t: 0.0, puddle: false }; RIPPLE_SLOTS],
            ripple_i: 0,
            light: 1.0,
            flash: Flash { next_in: 10.0, ..Flash::default() },
            tall: None,
            struck_tall: false,
            force_tall: false,
            strikes: 0,
            drops_n: 0,
            flakes_n: 0,
            dust_n: 0,
            active: false,
            ambient: render::Ambient::default(),
            ground: None,
            water: None,
            surfaces: None,
            lamp_map: Vec::new(),
            lamp_gw: 0,
            lamp_gh: 0,
            rings,
            extra: extras::Extra::new(seed, w, h),
            clock: 0.0,
            burst: 1.0,
            strike_kind: 1,
        };
        // Start idle, first strike 6-20 s in (the stream keeps determinism).
        fx.flash.scheduled(fx.rng.range_f32(2.0, 20.0));
        fx
    }

    /// Advance by `dt` seconds under `weather`: re-derive the intensities,
    /// move the active particle prefixes, and tick the lightning.  No
    /// allocation.
    pub fn update(&mut self, dt: f32, weather: &world::Weather) {
        let dt_real = dt.clamp(0.0, 5.0);
        let dt = dt.clamp(0.0, 0.1); // a hiccup must not teleport particles
        // B67: what the forecast says is where the weather is *heading*.
        let inten = self.ease.step(&Intensity::from_weather(weather), dt_real);
        self.inten = inten;

        // B153a: showers come in cells with sun between: a slow wave, sharpened
        // so the gaps are real gaps, quantised so the dim wash only moves a few
        // times a minute (a moving wash recomposites the frame).
        self.clock += dt;
        self.burst = if inten.showers {
            let wave = 0.5 + 0.5 * (self.clock * TAU / 64.0 + 1.3).sin();
            let sharp = ((wave - 0.30) / 0.45).clamp(0.0, 1.0);
            (0.12 + 0.88 * sharp * sharp * (3.0 - 2.0 * sharp)).clamp(0.0, 1.0)
        } else {
            1.0
        };
        let burst = (self.burst * 6.0).round() / 6.0;

        // ---- rain: grow/shrink the active prefix, step every active drop ---
        let n = (inten.rain * burst * RAIN_POOL as f32) as usize;
        if n > self.drops_n {
            for i in self.drops_n..n {
                self.respawn_drop(i);
            }
        }
        self.drops_n = n;
        let wf = self.w as f32;
        let hf = self.h as f32;
        for i in 0..n {
            let stone = inten.hail > 0.01 && (i % 100) < (inten.hail * 60.0) as usize + 5;
            let d = &mut self.drops[i];
            d.y += d.speed * if stone { 1.2 } else { 1.0 } * dt;
            d.x += inten.wind_x * dt;
            // B85: the drop lands at the surface of its own depth layer. The
            // ground profile is the *far* surface (the topmost opaque pixel per
            // column); a far drop splashes there, a near drop splashes near the
            // bottom, so the rain hits roofs and hills at every depth instead of
            // one line at the frame bottom.
            let ground = self
                .ground
                .as_ref()
                .and_then(|g| {
                    let xi = d.x as i32;
                    (xi >= 0 && (xi as usize) < g.len()).then(|| g[xi as usize] as f32)
                })
                .unwrap_or(hf + 10.0);
            let landing = ground + d.depth * (hf - ground);
            if d.y > landing {
                let (dx, dy) = (d.x, d.y);
                let surf = Self::surface_at_opt(self.surfaces.as_ref(), dx, dy);
                if surf == Some(SURF_WALL) && dy < hf - 2.0 {
                    // Keep falling past vertical building walls until hitting ground/street/water.
                } else {
                    let land_x = dx;
                    let land_y = dy.clamp(0.0, hf - 1.0);
                    d.y -= hf + 20.0;
                    d.x = self.rng.range_f32(-60.0, wf + 60.0);
                    if stone && inten.hail >= 0.2 {
                        self.extra.bounce(land_x, land_y);
                    } else if inten.rain >= RING_MIN {
                        if let Some(ref surfs) = self.surfaces {
                            match Self::surface_at_opt(Some(surfs), dx, dy) {
                                Some(SURF_WATER) => {
                                    self.ripples[self.ripple_i] = Ripple {
                                        x: land_x,
                                        y: land_y,
                                        t: RIPPLE_LIFE,
                                        puddle: false,
                                    };
                                    self.ripple_i = (self.ripple_i + 1) % RIPPLE_SLOTS;
                                }
                                Some(SURF_LANE) => {
                                    if render::terrain::puddle_factor(land_x as i32, land_y as i32) > 0.15 {
                                        self.ripples[self.ripple_i] = Ripple {
                                            x: land_x,
                                            y: land_y,
                                            t: PUDDLE_LIFE,
                                            puddle: true,
                                        };
                                        self.ripple_i = (self.ripple_i + 1) % RIPPLE_SLOTS;
                                    } else {
                                        self.splashes[self.splash_i] = Splash {
                                            x: land_x,
                                            y: land_y,
                                            t: SPLASH_LIFE,
                                        };
                                        self.splash_i = (self.splash_i + 1) % SPLASH_SLOTS;
                                    }
                                }
                                Some(SURF_GROUND | SURF_ROOF) => {
                                    self.splashes[self.splash_i] = Splash {
                                        x: land_x,
                                        y: land_y,
                                        t: SPLASH_LIFE,
                                    };
                                    self.splash_i = (self.splash_i + 1) % SPLASH_SLOTS;
                                }
                                _ => {}
                            }
                        } else {
                            let xi = land_x as i32;
                            let on_water = self.water.as_ref().is_some_and(|w| {
                                xi >= 0
                                    && (xi as usize) < w.len()
                                    && w[xi as usize] >= 0
                                    && (land_y - w[xi as usize] as f32).abs() < 34.0
                            });
                            if on_water {
                                self.ripples[self.ripple_i] = Ripple {
                                    x: land_x,
                                    y: land_y,
                                    t: RIPPLE_LIFE,
                                    puddle: false,
                                };
                                self.ripple_i = (self.ripple_i + 1) % RIPPLE_SLOTS;
                            } else {
                                self.splashes[self.splash_i] = Splash {
                                    x: land_x,
                                    y: land_y,
                                    t: SPLASH_LIFE,
                                };
                                self.splash_i = (self.splash_i + 1) % SPLASH_SLOTS;
                            }
                        }
                    }
                }
            } else if d.x < -70.0 {
                d.x += wf + 140.0;
            } else if d.x > wf + 70.0 {
                d.x -= wf + 140.0;
            }
        }
        for s in &mut self.splashes {
            if s.t > 0.0 {
                s.t -= dt;
            }
        }
        for r in &mut self.ripples {
            if r.t > 0.0 {
                r.t -= dt;
            }
        }

        // ---- dust: the desert's downpour (D66) -----------------------------
        // Same pool as the rain (a desert never rains), but blown sideways:
        // a sandstorm is a horizontal wall of grit, not a vertical shower.
        let dust_n = if self.inten.dust > 0.01 {
            (self.inten.dust * 5000.0) as usize
        } else {
            0
        };
        if dust_n > self.dust_n {
            for i in self.dust_n..dust_n {
                self.respawn_drop(i);
            }
        }
        self.dust_n = dust_n;
        for i in 0..dust_n {
            let d = &mut self.drops[i];
            let sideways = if inten.wind_x.abs() > 1.0 {
                inten.wind_x.signum()
            } else {
                1.0
            };
            d.x += (d.speed * 0.55 + inten.wind_x.abs() * 0.5) * sideways * dt;
            // A slow sink, so the wall of grit fills the frame.
            d.y += (14.0 + d.speed * 0.04) * dt;
            if d.x < -80.0 {
                d.x += wf + 160.0;
            } else if d.x > wf + 80.0 {
                d.x -= wf + 160.0;
            }
            if d.y > hf + 4.0 {
                d.y -= hf + 8.0;
            }
        }

        // ---- snow ----------------------------------------------------------
        let m = (inten.snow * burst * SNOW_POOL as f32) as usize;
        if m > self.flakes_n {
            for i in self.flakes_n..m {
                self.respawn_flake(i);
            }
        }
        self.flakes_n = m;
        for i in 0..m {
            let f = &mut self.flakes[i];
            let fast = 1.0 + 1.6 * inten.grains + 0.8 * inten.blizzard;
            f.y += f.speed * fast * dt;
            f.phase = (f.phase + f.sway_w * TAU * dt) % TAU;
            // a blizzard drives the flakes along the wind, not just down
            let drive = 0.5 + 1.1 * inten.blizzard;
            f.x += (inten.wind_x * drive + f.drift) * dt;
            if f.y > hf + 4.0 {
                f.y -= hf + 8.0;
                f.x = self.rng.range_f32(-20.0, wf + 20.0);
            } else if f.x < -30.0 {
                f.x += wf + 60.0;
            } else if f.x > wf + 30.0 {
                f.x -= wf + 60.0;
            }
        }

        // ---- lightning ------------------------------------------------------
        // A live flash always runs to completion (a storm ending mid-bolt
        // shouldn't clip it); only the *scheduling* is weather-driven.
        if self.flash.live {
            self.flash.t += dt;
            if self.flash.t > self.flash.dur || (self.flash.t > 0.1 && self.flash.alpha() < 0.004) {
                let next = if inten.thunder { self.next_interval(weather.code) } else { 10.0 };
                self.flash.scheduled(next);
            }
        } else {
            self.flash.next_in -= dt;
            if inten.thunder && self.flash.next_in <= 0.0 {
                self.begin_strike();
            } else if !inten.thunder {
                // Not storming: hold the timer at a fixed re-arm delay
                // (state-only, no RNG — determinism preserved).
                self.flash.scheduled(10.0);
            }
        }

        self.extra.update(dt, &self.inten, self.inten.rain > 0.05 || self.inten.snow > 0.05);
        self.active = self.inten.any() || self.flash.alpha() > 0.004 || self.extra.any();
        // B61b: the ambient the caller paints, refreshed in place (no
        // allocation after the first frame, so `update` stays alloc-free).
        let active = self.active;
        let flash_now = self.flash_alpha();
        let a = &mut self.ambient;
        // B260: no flat grey wash for an overcast. The cover already takes the
        // light down (`WeatherLook::tint`, a third at a full overcast) and softens
        // the shadows; mixing a blue-grey over every finished row on top of that
        // counted the overcast twice and laid an even veil over the whole map,
        // the street at the viewer's feet included: the "dark and muted"
        // wallpaper of 2026-11-23. (B153a's shower gaps lifted this wash
        // between cells; with no wash there is nothing to lift.)
        a.dim = 0.0;
        a.fog = if active { self.inten.fog } else { 0.0 };
        a.mist = if active { self.inten.rain } else { 0.0 };
        a.haze = if active { self.inten.snow } else { 0.0 };
        a.flash = flash_now;
        // B207: the drawn stroke flickers with the return strokes.
        let env = if self.flash.peak > 0.0 { (flash_now / self.flash.peak).clamp(0.0, 1.0) } else { 0.0 };
        self.extra.set_bolt_env(env);
        // B153a round 2: the strike's kind and place travel with the flash, so
        // the scene can light the clouds (and stay off the overlay's stroke).
        a.flash_kind = self.strike_kind;
        a.flash_x = (self.extra.strike_x() * 1024.0) as u32;
        // B153a: in a whiteout the fog reaches the street at the viewer's feet.
        a.near = if active { self.inten.blizzard } else { 0.0 };
    }

    /// Force a lightning strike to start now (tests / the strip tool).
    pub fn trigger_lightning(&mut self) {
        self.begin_strike();
    }

    /// B153a: three kinds of strike. A cloud-to-ground bolt (a drawn stroke
    /// and a short sharp flash), sheet lightning (no stroke, a broad dim flash
    /// that lasts) and an in-cloud flicker (two quick pulses).
    fn begin_strike(&mut self) {
        // B207 (NSSL): about a quarter of flashes reach the ground.
        let r = self.rng.f32();
        self.strike_kind = if r < 0.25 { 1 } else if r < 0.70 { 0 } else { 2 };
        self.begin_strike_of(self.strike_kind);
    }

    /// B207: seconds to the next flash — a Poisson process at the storm's
    /// NSSL rate, so the gaps are irregular (a quick double, then a lull).
    fn next_interval(&mut self, code: u16) -> f32 {
        let rate = flash_rate_per_min(code) / 60.0;
        let u = self.rng.f32().clamp(1e-4, 0.9999);
        (-(1.0 - u).ln() / rate).clamp(1.0, 45.0)
    }

    /// B207: the tallest structure's x (frame fraction): now and then a ground
    /// stroke goes to it instead of the open ground.
    pub fn set_tall_target(&mut self, target: Option<(f32, i32)>) {
        self.tall = target;
    }

    /// B207: the current flash's pulse start times (s) and its duration (s),
    /// for the tests and the strip tools.
    pub fn strike_pulses(&self) -> (Vec<f32>, f32) {
        (self.flash.pulses[..self.flash.n].iter().map(|p| p.0).collect(), self.flash.dur)
    }

    /// B207: strike a ground flash at the tall target now (tools: the storm
    /// sequence frames).
    pub fn trigger_lightning_tall(&mut self) {
        self.force_tall = true;
        self.strike_kind = 1;
        self.begin_strike_of(1);
        self.force_tall = false;
    }

    /// B207: did the last ground stroke go to the tall target?
    pub fn struck_tall(&self) -> bool {
        self.struck_tall
    }

    /// B207 r3: how many flashes have begun (a new one bumps it).
    pub fn strikes(&self) -> u32 {
        self.strikes
    }

    /// Strike now with a chosen kind: 0 sheet, 1 cloud-to-ground bolt, 2 flicker
    /// (the weather lab and the tests).
    pub fn trigger_lightning_kind(&mut self, kind: u8) {
        self.strike_kind = kind.min(2);
        self.begin_strike_of(self.strike_kind);
    }

    /// Where the next bolt should strike, as a fraction of the frame width (the
    /// weather lab aims it into its crop); `None` lets it fall where it likes.
    pub fn aim_bolt(&mut self, x_frac: Option<f32>) {
        self.extra.aim(x_frac);
    }

    /// Kind of the current/last strike.
    pub fn strike_kind(&self) -> u8 {
        self.strike_kind
    }

    fn begin_strike_of(&mut self, _kind: u8) {
        self.strikes = self.strikes.wrapping_add(1);
        // B153a round 2: the whole-frame wash now carries the kind's share.
        // The bolt's stroke carries most of its read, a sheet lights the
        // clouds from inside (the overlay's glow) and keeps the frame out of
        // a night-washing white flood: the old peaks (0.31-0.65 on every
        // kind) washed the whole scene milky at 23:00.
        // B207: real timing. A ground flash: 3-4 return strokes 40-60 ms
        // apart, each a 5 ms spike decaying in ~30 ms, the first the
        // brightest; 0.2-0.5 s end to end. In-cloud: a sheet is two or three
        // broad pulses, a flicker two or three quick ones.
        let mut p = [(0.0f32, 1.0f32, 0.005f32, 0.030f32); 4];
        let (peak, n) = match self.strike_kind {
            1 => {
                let n = if self.rng.chance(0.5) { 3 } else { 4 };
                let mut t = 0.0;
                for (k, q) in p.iter_mut().enumerate().take(n) {
                    if k > 0 {
                        t += self.rng.range_f32(0.040, 0.060);
                    }
                    let amp = if k == 0 { 1.0 } else { self.rng.range_f32(0.55, 0.90) };
                    *q = (t, amp, 0.005, self.rng.range_f32(0.025, 0.040));
                }
                (self.rng.range_f32(0.32, 0.48), n)
            }
            0 => {
                let n = 2 + self.rng.chance(0.5) as usize;
                let mut t = 0.0;
                for (k, q) in p.iter_mut().enumerate().take(n) {
                    if k > 0 {
                        t += self.rng.range_f32(0.07, 0.14);
                    }
                    let amp = if k == 0 { 1.0 } else { self.rng.range_f32(0.5, 0.95) };
                    *q = (t, amp, 0.04, self.rng.range_f32(0.06, 0.10));
                }
                (self.rng.range_f32(0.18, 0.24), n)
            }
            _ => {
                let n = 2 + self.rng.chance(0.5) as usize;
                let mut t = 0.0;
                for (k, q) in p.iter_mut().enumerate().take(n) {
                    if k > 0 {
                        t += self.rng.range_f32(0.08, 0.15);
                    }
                    let amp = if k == 0 { 1.0 } else { self.rng.range_f32(0.6, 0.9) };
                    *q = (t, amp, 0.02, self.rng.range_f32(0.03, 0.05));
                }
                (self.rng.range_f32(0.20, 0.28), n)
            }
        };
        let last = p[n - 1];
        let dur = (last.0 + last.2 + 4.0 * last.3).clamp(0.2, 0.5);
        self.flash.begin_pulses(peak, dur, &p[..n]);
        let x_frac = self.rng.range_f32(0.08, 0.92);
        self.extra.place_strike(x_frac);
        self.struck_tall = false;
        if self.strike_kind == 1 {
            let g = self.ground.take();
            // About one ground stroke in three finds the tallest structure.
            let force = self.force_tall;
            let tall = self.tall.filter(|_| force || self.rng.chance(0.33));
            let keep = self.extra.aim_value();
            if let Some((tx, _)) = tall {
                self.extra.aim(Some(tx));
                self.struck_tall = true;
            }
            self.extra.strike_to(g.as_ref(), tall.map(|t| t.1), dur);
            self.extra.aim(keep);
            self.ground = g;
        }
    }

    /// Where the current/last strike sits, as a fraction of the frame width
    /// (the scene lights its clouds there).
    pub fn strike_x_frac(&self) -> f32 {
        self.extra.strike_x()
    }

    /// B153a: the shower cell over the frame now, 0..1 (1 under its core).
    pub fn burst(&self) -> f32 {
        self.burst
    }

    /// Intensity state from the last `update`.
    pub fn intensities(&self) -> &Intensity {
        &self.inten
    }

    /// Alpha of the current flash (0 when none — public for tests/benches).
    pub fn flash_alpha(&self) -> f32 {
        // B207: the pulses (return strokes, in-cloud pulses) are the envelope.
        self.flash.alpha()
    }

    /// True once at least one effect has something to draw.  The wallpaper
    /// uses it to skip the pass on clear frames (cheap sleep, D15).
    pub fn is_active(&self) -> bool {
        self.active
    }

    /// B85: hand over the per-column landing y (in frame coordinates) the drops
    /// splash against. `None` clears it (the frame bottom becomes the fallback).
    /// The scene builds this from its depth plane whenever its static layer
    /// changes; it is read, not copied, so it must stay valid while set.
    pub fn set_ground(&mut self, ground: Option<Vec<i32>>) {
        self.ground = ground;
    }

    /// B85 r2: hand over the per-column water surface y (-1 = no water). A drop
    /// that lands on it makes a ring ripple instead of a ground crown.
    pub fn set_water(&mut self, water: Option<Vec<i32>>) {
        self.water = water;
    }

    /// B189: the sky's brightness 0 (night) .. 1 (day), from the same tint the
    /// water takes. Rain, splashes and ripples are drawn in a colour that follows.
    pub fn set_light(&mut self, light: f32) {
        self.light = light.clamp(0.0, 1.0);
    }

    /// B189: hand over the 4x4-pixel surface classification (`Scene::rain_surfaces`).
    pub fn set_surfaces(&mut self, surfaces: Option<(Vec<u8>, usize, usize)>) {
        self.surfaces = surfaces.filter(|(v, cw, ch)| !v.is_empty() && *cw > 0 && *ch > 0 && v.len() == cw * ch);
    }

    /// B189: register streetlamp head positions `(hx, hy)` so night rain
    /// falling through a lamp's cone catches its warm light.
    pub fn set_lamps(&mut self, lamps: &[(i32, i32)]) {
        let gw = self.w.div_ceil(16);
        let gh = self.h.div_ceil(16);
        self.lamp_gw = gw;
        self.lamp_gh = gh;
        self.lamp_map.clear();
        self.lamp_map.resize(gw * gh, 0);
        for &(lx, ly) in lamps {
            let cx = lx >> 4;
            let cy = ly >> 4;
            for dy in 0i32..=4 {
                let gy = cy + dy;
                if gy < 0 || gy as usize >= gh {
                    continue;
                }
                let vy = (1.0 - (dy as f32 - 1.5).abs() / 3.0).clamp(0.0, 1.0);
                for dx in -2i32..=2 {
                    let gx = cx + dx;
                    if gx < 0 || gx as usize >= gw {
                        continue;
                    }
                    let vx = (1.0 - dx.abs() as f32 / 2.6).clamp(0.0, 1.0);
                    let w = (vx * vy * 255.0) as u8;
                    let idx = gy as usize * gw + gx as usize;
                    if w > self.lamp_map[idx] {
                        self.lamp_map[idx] = w;
                    }
                }
            }
        }
    }

    #[inline]
    fn surface_at_opt(surfaces: Option<&(Vec<u8>, usize, usize)>, x: f32, y: f32) -> Option<u8> {
        let (v, cw, ch) = surfaces?;
        let cx = (x as i32) >> 2;
        let cy = (y as i32) >> 2;
        if cx < 0 || cy < 0 || cx as usize >= *cw || cy as usize >= *ch {
            return None;
        }
        Some(v[cy as usize * *cw + cx as usize])
    }

    #[inline]
    fn lamp_at(&self, x: i32, y: i32) -> u8 {
        if self.lamp_map.is_empty() {
            return 0;
        }
        let gx = x >> 4;
        let gy = y >> 4;
        if gx < 0 || gy < 0 || gx as usize >= self.lamp_gw || gy as usize >= self.lamp_gh {
            return 0;
        }
        self.lamp_map[gy as usize * self.lamp_gw + gx as usize]
    }

    /// The rain's colour now: a cool grey-blue that follows the sky, never white.
    fn rain_colour(&self) -> Color {
        let l = self.light;
        let f = |night: f32, day: f32| (night + (day - night) * l) as u8;
        rgb(f(0x80 as f32, 0xc8 as f32), f(0x98 as f32, 0xda as f32), f(0xb8 as f32, 0xee as f32))
    }

    /// One drop's streak: its lean (px of x per px of fall) and visible length.
    /// B189: long, thin, near-vertical streaks (slant only with real wind),
    /// scaling in length with intensity and depth.
    #[inline]
    fn streak(&self, d: &Drop) -> (f32, f32) {
        let s = self.inten.wind_x / d.speed * 0.36;
        let slant = s.clamp(-0.22, 0.22);
        let rain = self.inten.rain;
        let len_scale = 0.72 + 0.50 * rain;
        let vis_len = ((13.0 + 14.0 * d.depth) * len_scale * (0.85 + 0.30 * d.bright)).clamp(11.0, 32.0);
        (slant, vis_len)
    }

    fn respawn_drop(&mut self, i: usize) {
        self.drops[i].x = self.rng.range_f32(-60.0, self.w as f32 + 60.0);
        self.drops[i].y = self
            .rng
            .range_f32(-(self.h as f32) * 0.5, self.h as f32);
    }

    fn respawn_flake(&mut self, i: usize) {
        self.flakes[i].x = self.rng.range_f32(-20.0, self.w as f32 + 20.0);
        self.flakes[i].y = self
            .rng
            .range_f32(-(self.h as f32) * 0.5, self.h as f32);
    }

    // ---- drawing ------------------------------------------------------------

    /// The weather's *static* contribution for this frame: the washes, as plain
    /// data the scene paints inside its own composite (B61b). Empty when nothing
    /// is active.
    pub fn ambient(&self) -> &render::Ambient {
        &self.ambient
    }

    /// Draw everything: the ambient, then the particles (the strip tool and the
    /// tests use this; the wallpaper paints the ambient in its scene and the
    /// particles separately, see `draw_particles`).
    pub fn draw(&self, fb: &mut Framebuffer) {
        if !self.active {
            return;
        }
        self.ambient.apply(fb, render::Rect::from_size(fb.w, fb.h));
        self.draw_overlay(fb, 0, 0);
    }

    /// Draw the moving particles only (rain, splashes, snow, dust grit) onto
    /// `s`, whose pixel (0,0) is `(ox, oy)` of the scene frame (B61b: the
    /// wallpaper paints one head's slice of the overlay straight into that
    /// head's shared buffer).
    pub fn draw_particles<S: Surface>(&self, s: &mut S, ox: i32, oy: i32) {
        if !self.active {
            return;
        }
        let mut shifted = Shifted { s, ox, oy };
        self.draw_rain(&mut shifted);
        self.draw_snow(&mut shifted);
        self.draw_dust(&mut shifted);
        self.extra.draw(&mut shifted, &self.inten);
    }

    /// Draw the moving half of the weather: the drifting cloud shadows, then the
    /// particles (B61b). This is what the wallpaper paints per frame — into the
    /// layer-shell frame, or into each head's shared buffer — while the washes
    /// are the scene's. Order matches the old whole-frame pass exactly.
    pub fn draw_overlay<S: Surface>(&self, s: &mut S, ox: i32, oy: i32) {
        if !self.active {
            return;
        }
        let mut shifted = Shifted { s, ox, oy };
        self.draw_rain(&mut shifted);
        self.draw_snow(&mut shifted);
        self.draw_dust(&mut shifted);
        self.extra.draw(&mut shifted, &self.inten);
        // B153a round 2: a sheet or a flicker lights the clouds from inside
        // (the bolt has its own stroke). The land line is the overlay's own
        // ground profile's nearest row, or a 30 % band without one.
        if self.flash_alpha() > 0.01 && self.strike_kind != 1 {
            let land = self
                .ground
                .as_ref()
                .and_then(|g| g.iter().copied().filter(|&y| y >= 0).min())
                .map(|v| v as usize)
                .unwrap_or(self.h * 3 / 10);
            self.extra.draw_glow(&mut shifted, land.min(self.h), self.flash_alpha().min(1.0) * 0.95);
        }
    }

    /// The screen rectangles the overlay covers this frame, for the scene's
    /// damage list (B61b, layer-shell path): one rect per particle. The scene merges them onto its 64x32 damage grid and falls
    /// back to a full frame when they cover too much of it, exactly as before.
    pub fn overlay_rects(&self, out: &mut Vec<render::Rect>) {
        self.push_overlay_rects(out, None);
    }

    /// B86: the same coverage as [`overlay_rects`](Self::overlay_rects), but a
    /// slanted rain streak is cut into slices of `slice_rows` rows, each boxed
    /// tightly around its own pixels. A streak is one pixel wide, so its
    /// bounding box is mostly empty (a leaning 40-row streak boxes ~800 pixels
    /// for ~40 drawn); the shared-memory export copies and uploads rectangles,
    /// so the tight slices are what keeps a downpour cheap. The reader's table
    /// merges slices back together where a join is cheaper than two boxes.
    pub fn overlay_rects_fine(&self, out: &mut Vec<render::Rect>, slice_rows: i32) {
        self.push_overlay_rects(out, Some(slice_rows.max(1)));
    }

    fn push_overlay_rects(&self, out: &mut Vec<render::Rect>, slice: Option<i32>) {
        out.clear();

        for i in 0..self.drops_n {
            let d = &self.drops[i];
            if self.inten.hail > 0.01 && (i % 100) < (self.inten.hail * 60.0) as usize + 5 {
                let (x, y) = (d.x as i32, d.y as i32);
                out.push(render::Rect::new(x, y - 2, x + 3, y + 2));
                continue;
            }
            // The same bounding box `draw_rain` covers: the streak leans with
            // the wind and its length grows with depth. A drop is restored by
            // this exact rectangle next frame, so a moving streak never trails.
            let (slant, vis_len) = self.streak(d);
            let top_x = d.x - slant * vis_len;
            let top_y = d.y - vis_len;
            let x0 = top_x.min(d.x).floor() as i32;
            let x1 = top_x.max(d.x).ceil() as i32 + 1;
            let y0 = top_y as i32;
            let y1 = d.y as i32 + 1;
            match slice {
                Some(rows) => {
                    // `draw_rain` puts pixel k of the streak at row `y0 + k`,
                    // x = top_x + k * slant (truncated; the accumulation there
                    // adds a rounding error far below the 1 px margin kept here).
                    let n = vis_len as i32;
                    let mut k0 = 0;
                    while k0 < n {
                        let k1 = (k0 + rows).min(n);
                        let xa = top_x + slant * k0 as f32;
                        let xb = top_x + slant * (k1 - 1) as f32;
                        out.push(render::Rect::new(
                            (xa.min(xb) - 0.01).floor() as i32,
                            y0 + k0,
                            // `as i32` truncates toward zero, so left of the
                            // frame the drawn pixel can be one right of the floor.
                            ((xa.max(xb) + 0.01) as i32).max((xa.max(xb) + 0.01).floor() as i32) + 1,
                            y0 + k1,
                        ));
                        k0 = k1;
                    }
                }
                None => out.push(render::Rect::new(x0 - 1, y0, x1 + 1, y1)),
            }
        }
        if self.inten.rain >= RING_MIN {
            for s in &self.splashes {
                if s.t <= 0.0 {
                    continue;
                }
                let x = s.x as i32;
                let y = s.y as i32;
                out.push(render::Rect::new(x - 2, y - 3, x + 3, y + 2));
            }
            // A ripple's ring can reach rx = 9, ry = 4, so name its bounding box.
            for r in &self.ripples {
                if r.t <= 0.0 {
                    continue;
                }
                let x = r.x as i32;
                let y = r.y as i32;
                out.push(render::Rect::new(x - 10, y - 5, x + 11, y + 6));
            }
        }
        let tr = self.flake_trail();
        let left = self.inten.wind_x < 0.0;
        for i in 0..self.flakes_n {
            let f = &self.flakes[i];
            let x = (f.x + f.sway_a * self.sway_k() * f.phase.sin()) as i32;
            let y = f.y as i32;
            let n = if self.inten.grains >= 0.5 { 1 } else { f.size as i32 };
            // the blizzard's streak trails behind the flake, against the wind
            let (xa, xb) = if left { (x, x + n + tr) } else { (x - tr, x + n) };
            out.push(render::Rect::new(xa, y, xb, y + n));
        }
        self.extra.rects(out);
        // B153a round 2: the in-cloud glow of a sheet or a flicker.
        if self.flash.live && self.strike_kind != 1 && self.flash_alpha() > 0.01 {
            let land = self
                .ground
                .as_ref()
                .and_then(|g| g.iter().copied().filter(|&y| y >= 0).min())
                .map(|v| v as usize)
                .unwrap_or(self.h * 3 / 10);
            out.push(self.extra.glow_rect(land.min(self.h)));
        }
        let d = self.inten.dust;
        if d > 0.01 {
            let left = self.inten.wind_x < 0.0;
            let cov_len = |dr: &Drop| (4 + dr.len as i32) * if d > 0.6 { 2 } else { 1 };
            for i in 0..self.dust_n {
                let dr = &self.drops[i];
                let x = dr.x as i32;
                let y = dr.y as i32;
                let len = cov_len(dr);
                let (x0, x1) = if left { (x - len, x + 1) } else { (x, x + len + 1) };
                out.push(render::Rect::new(x0, y, x1, y + len / 6 + 2));
            }
        }
        // The scene clips to the frame; a particle outside it costs a merge
        // step and nothing else.
    }

    /// A sandstorm (D66): long horizontal streaks of grit. Only runs while the
    /// storm does, so a clear desert frame pays nothing.
    fn draw_dust<S: Surface>(&self, fb: &mut S) {
        let d = self.inten.dust;
        if d <= 0.01 {
            return;
        }
        // The cloud of dust itself is *not* a wash here: a full-frame blend
        // measured 23 ms at 7040x1440, so the veil lives in the scene's ambient
        // light (`WeatherLook::dust`, applied once per light change) and this
        // pass only draws the grit.
        // The grit: horizontal streaks, longer and looser as the wind rises.
        let left = self.inten.wind_x < 0.0;
        let cov = (0.30 + 0.45 * d).min(0.8);
        let world = fb.world_bounds();
        for i in 0..self.dust_n {
            let dr = &self.drops[i];
            let x = dr.x as i32;
            let y = dr.y as i32;
            if y < world.y0 - 2 || y > world.y1 + 2 {
                continue;
            }
            let len = (4 + dr.len as i32) * if d > 0.6 { 2 } else { 1 };
            for k in 0..len {
                let px = if left { x - k } else { x + k };
                fb.put_blended(px, y + k / 6, DUST, cov);
                if k % 3 == 0 {
                    fb.put_blended(px, y + 1 + k / 6, palette::shade(DUST, 0.86), cov * 0.7);
                }
            }
        }
    }

    fn draw_rain<S: Surface>(&self, fb: &mut S) {
        if self.drops_n == 0 {
            return;
        }
        let world = fb.world_bounds();
        let rain = self.inten.rain;
        let hail = self.inten.hail;
        let col = self.rain_colour();
        let night_k = (1.0 - self.light * 2.2).clamp(0.0, 1.0);
        let has_lamps = night_k > 0.02 && !self.lamp_map.is_empty();
        for i in 0..self.drops_n {
            let d = &self.drops[i];
            // B153a: a hailstone is a bright stone with a short tail, not a streak.
            if hail > 0.01 && (i % 100) < (hail * 60.0) as usize + 5 {
                let (x, y) = (d.x as i32, d.y as i32);
                if y < world.y0 - 3 || y > world.y1 + 3 {
                    continue;
                }
                // Round 2: 3 wide, 4 tall with a shaded lower edge — a round
                // 1 stone read as a rain drop at phone size; a stone that a
                // person can tell from rain is 3 px across and lit.
                fb.put_blended(x, y - 2, HAILC, 0.30);
                fb.put_blended(x + 2, y - 2, HAILC, 0.30);
                fb.put_blended(x + 1, y - 2, HAILC, 0.55);
                for (dx, dy, a) in [
                    (0, -1, 0.95),
                    (1, -1, 1.0),
                    (2, -1, 0.85),
                    (0, 0, 0.95),
                    (1, 0, 1.0),
                    (2, 0, 0.90),
                    (0, 1, 0.70),
                    (1, 1, 0.85),
                    (2, 1, 0.75),
                ] {
                    fb.put_blended(x + dx, y + dy, HAILC, a);
                }
                // The shaded belly: stones fall bright, not flat white.
                fb.put_blended(x + 2, y + 1, SHADER, 0.5);
                continue;
            }
            // B189: a long, thin, tapered streak (see `streak`): faint at the
            // tail, brightest at the drop, in the sky's cool grey-blue.
            let (slant, vis_len) = self.streak(d);
            let top_x = d.x - slant * vis_len;
            let top_y = d.y - vis_len;
            let x0 = top_x.min(d.x).floor() as i32;
            let x1 = top_x.max(d.x).ceil() as i32 + 1;
            let y0 = top_y as i32;
            let y1 = d.y as i32 + 1;
            if x1 < world.x0 || x0 > world.x1 || y1 < world.y0 || y0 > world.y1 {
                continue;
            }
            // Translucent and scene-lit; lighter rain is fainter as well as
            // sparser, a downpour a denser, firmer sheet.
            let mut cov = ((0.40 + 0.38 * d.depth) * (0.45 + 0.72 * rain) * d.bright)
                .clamp(0.14, 0.88);
            let mut drop_col = col;
            if has_lamps {
                let lw = self.lamp_at(d.x as i32, d.y as i32);
                if lw > 4 {
                    let l_str = (lw as f32 / 255.0) * night_k;
                    drop_col = palette::blend(col, LAMP_WARM, 0.78 * l_str);
                    cov = (cov + 0.24 * l_str).min(0.90);
                }
            }
            let n = vis_len as i32;
            let inv = 1.0 / n.max(1) as f32;
            for k in 0..n {
                let t = (k + 1) as f32 * inv;
                let a = (cov * (0.28 + 0.72 * t) * 255.0) as u8;
                let px = (top_x + slant * k as f32) as i32;
                fb.put_alpha(px, y0 + k, drop_col, a);
            }
        }
        if rain >= RING_MIN {
            // Splash and ripple colour: the rain's grey-blue, lifted slightly so
            // a landing reads against wet dark ground or water without looking white.
            let sp = palette::blend(col, SPLASH, 0.30);
            // B189: a splash is a tiny, short-lived tick where the drop landed.
            for (idx, s) in self.splashes.iter().enumerate() {
                if s.t <= 0.0 {
                    continue;
                }
                let x = s.x as i32;
                let y = s.y as i32;
                if x < world.x0 - 3 || x > world.x1 + 3 || y < world.y0 - 4 || y > world.y1 + 2 {
                    continue;
                }
                let life = (s.t / SPLASH_LIFE).clamp(0.0, 1.0);
                let mut sc = sp;
                let mut mul = 1.0f32;
                if has_lamps {
                    let lw = self.lamp_at(x, y);
                    if lw > 4 {
                        let l_str = (lw as f32 / 255.0) * night_k;
                        sc = palette::blend(sp, LAMP_WARM, 0.65 * l_str);
                        mul = 1.0 + 0.35 * l_str;
                    }
                }
                let a = (0.48 * life * mul).min(0.85);
                let a0 = (a * 255.0) as u8;
                let a1 = (a * 0.70 * 255.0) as u8;
                let dir = if idx & 1 == 0 { -1 } else { 1 };
                fb.put_alpha(x, y, sc, a0);
                fb.put_alpha(x + dir, y - 1, sc, a1);
                if life > 0.45 {
                    fb.put_alpha(x, y - 2, sc, a1);
                }
            }
            // Ring ripples on water (and puddles): precomputed 2:1 elliptical rings.
            for r in &self.ripples {
                if r.t <= 0.0 {
                    continue;
                }
                let rx_i = r.x as i32;
                let ry_i = r.y as i32;
                if rx_i < world.x0 - 11 || rx_i > world.x1 + 11 || ry_i < world.y0 - 6 || ry_i > world.y1 + 6 {
                    continue;
                }
                let mut rc = sp;
                let mut mul = 1.0f32;
                if has_lamps {
                    let lw = self.lamp_at(rx_i, ry_i);
                    if lw > 4 {
                        let l_str = (lw as f32 / 255.0) * night_k;
                        rc = palette::blend(sp, LAMP_WARM, 0.65 * l_str);
                        mul = 1.0 + 0.35 * l_str;
                    }
                }
                if r.puddle {
                    let life = (r.t / PUDDLE_LIFE).clamp(0.0, 1.0);
                    let p = 1.0 - life;
                    let ri = (p * 4.0).round() as usize;
                    let a = (0.52 * (1.0 - p) * mul).min(0.85);
                    let a_u8 = (a * 255.0) as u8;
                    let (pts, len) = &self.rings[ri.min(4)];
                    for &(dx, dy) in &pts[..*len as usize] {
                        fb.put_alpha(rx_i + dx as i32, ry_i + dy as i32, rc, a_u8);
                    }
                } else {
                    let life = (r.t / RIPPLE_LIFE).clamp(0.0, 1.0);
                    let p = 1.0 - life;
                    let ri = (p * 7.5).round() as usize;
                    let a = (0.58 * (1.0 - p) * (1.0 - p * 0.25) * mul).min(0.88);
                    let a_u8 = (a * 255.0) as u8;
                    let (pts, len) = &self.rings[ri.min(8)];
                    for &(dx, dy) in &pts[..*len as usize] {
                        fb.put_alpha(rx_i + dx as i32, ry_i + dy as i32, rc, a_u8);
                    }
                    if p > 0.28 {
                        let q = (p - 0.28) / 0.72;
                        let ri2 = (q * 4.5).round() as usize;
                        let a2 = (0.36 * (1.0 - q) * mul).min(0.75);
                        let a2_u8 = (a2 * 255.0) as u8;
                        let (pts2, len2) = &self.rings[ri2.min(5)];
                        for &(dx, dy) in &pts2[..*len2 as usize] {
                            fb.put_alpha(rx_i + dx as i32, ry_i + dy as i32, rc, a2_u8);
                        }
                    }
                }
            }
        }
    }

    /// B153a: the length of a driven flake's trail, px (0 outside a blizzard).
    fn flake_trail(&self) -> i32 {
        (self.inten.blizzard * self.inten.wind_x.abs() * 0.03) as i32
    }

    /// B153a: snow grains hardly sway.
    fn sway_k(&self) -> f32 {
        1.0 - 0.85 * self.inten.grains
    }

    fn draw_snow<S: Surface>(&self, fb: &mut S) {
        if self.flakes_n == 0 {
            return;
        }
        let world = fb.world_bounds();
        let tr = self.flake_trail();
        let left = self.inten.wind_x < 0.0;
        let sk = self.sway_k();
        for i in 0..self.flakes_n {
            let f = &self.flakes[i];
            let x = (f.x + f.sway_a * sk * f.phase.sin()) as i32;
            let y = f.y as i32;
            if x < world.x0 - 2 || x > world.x1 + 2 || y < world.y0 - 2 || y > world.y1 + 2 {
                continue;
            }
            fb.put(x, y, SNOW);
            for k in 1..=tr {
                let px = if left { x + k } else { x - k };
                fb.put_blended(px, y, SNOW, 0.55 * (1.0 - k as f32 / (tr as f32 + 1.0)));
            }
            if f.size == 3 && self.inten.grains < 0.5 {
                // a big near flake: a soft 3x3
                for (dx, dy, a) in [(1, 0, 0.7), (0, 1, 0.7), (2, 1, 0.7), (1, 2, 0.7), (1, 1, 1.0), (0, 0, 0.35), (2, 0, 0.35), (0, 2, 0.35), (2, 2, 0.35)] {
                    fb.put_blended(x + dx, y + dy, SNOW, a);
                }
            } else if f.size == 2 && self.inten.grains < 0.5 {
                // 2×2 flake, slightly dimmer so it reads as further away.
                fb.put_blended(x + 1, y, SNOW, 0.8);
                fb.put_blended(x, y + 1, SNOW, 0.8);
                fb.put_blended(x + 1, y + 1, SNOW, 0.6);
            }
        }
    }

}

#[cfg(test)]
mod tests {
    use super::*;

    fn weather(mut f: impl FnMut(&mut world::Weather)) -> world::Weather {
        let mut w = world::Weather::default();
        f(&mut w);
        w
    }

    /// A flake's sway phase is an angle: it must not grow for ever (an f32 that
    /// only grows stops resolving a frame step and the flake stops swaying).
    #[test]
    fn a_flakes_sway_phase_stays_an_angle() {
        let snow = crate::look::preset("snow").unwrap();
        let mut fx = Fx::new(5, 640, 360);
        for _ in 0..30 {
            fx.update(0.033, &snow);
        }
        assert!(fx.flakes_n > 0);
        fx.flakes[0].phase = 1_000_000.0;
        fx.update(0.033, &snow);
        assert!(fx.flakes[0].phase < TAU, "phase {}", fx.flakes[0].phase);
    }

    /// B61b: the frame the wallpaper builds must be the frame the old
    /// whole-frame draw produced. `Fx::draw` (the strip tool's path) is the
    /// reference: ambient + particles. The wallpaper applies the same ambient
    /// inside its scene composite and then the same particles, so comparing the
    /// two on one base frame is the look test.
    #[test]
    fn the_scene_path_and_the_whole_frame_draw_agree() {
        let w = weather(|w| {
            w.code = 63; // rain
            w.precip = 2.0;
            w.cloud = 100.0;
            w.wind = 20.0;
            w.wind_dir = Some(270.0);
            w.visibility = Some(4000.0);
        });
        let mut fx = Fx::new(11, 200, 120);
        for _ in 0..40 {
            fx.update(1.0 / 30.0, &w);
        }
        fx.trigger_lightning();
        for _ in 0..2 {
            fx.update(1.0 / 30.0, &w);
        }
        assert!(fx.is_active());

        let mut base = Framebuffer::new(200, 120);
        for (i, p) in base.px_mut().iter_mut().enumerate() {
            *p = 0xFF00_0000 | ((i * 3) as u32 & 0xFF) << 16 | ((i * 11) as u32 & 0xFF);
        }
        let mut old = base.px().to_vec();
        let mut old_fb = Framebuffer::new(200, 120);
        old_fb.px_mut().copy_from_slice(&old);
        fx.draw(&mut old_fb);

        // The wallpaper's order: the scene paints the ambient inside its
        // composite (clipped to the damaged rects), then the particles.
        let mut new_fb = Framebuffer::new(200, 120);
        new_fb.px_mut().copy_from_slice(&old);
        fx.ambient().apply(&mut new_fb, render::Rect::from_size(200, 120));
        fx.draw_overlay(&mut new_fb, 0, 0);

        assert_eq!(old_fb.px(), new_fb.px(), "the split must not change the look");
        let _ = &mut old;
    }

    /// The ambient only changes when the weather does: a steady sky must not ask
    /// the scene for a new composite every frame (B61b's whole point).
    #[test]
    fn a_steady_sky_keeps_the_same_ambient_key() {
        let w = weather(|w| {
            w.code = 61;
            w.precip = 0.4;
            w.cloud = 90.0;
            w.wind = 12.0;
            w.wind_dir = Some(180.0);
        });
        let mut fx = Fx::new(5, 320, 200);
        for _ in 0..30 {
            fx.update(1.0 / 30.0, &w);
        }
        let k0 = fx.ambient().key();
        for _ in 0..5 {
            fx.update(1.0 / 30.0, &w);
        }
        let k1 = fx.ambient().key();
        assert_eq!(k0, k1, "the washes must not move while the weather holds");
    }

    #[test]
    fn clear_weather_is_inactive_and_draws_nothing() {
        let w = world::Weather::default(); // cloud 30, no precip, no visibility
        let mut fx = Fx::new(7, 960, 540);
        for _ in 0..10 {
            fx.update(1.0 / 30.0, &w);
        }
        assert!(!fx.is_active());
        let mut base = Framebuffer::new(960, 540);
        base.fill_rect(0, 0, 30, 27, rgb(9, 120, 20)); // mixed contents, incl. transparent
        let before: Vec<Color> = base.px().to_vec();
        fx.draw(&mut base);
        assert_eq!(before, base.px().to_vec(), "clear weather must not paint");
    }

    #[test]
    fn intensities_map_weather_sensibly() {
        let w = weather(|w| {
            w.code = 63;
            w.precip = 2.4;
            w.cloud = 100.0;
            w.wind = 30.0;
            w.wind_dir = Some(270.0);
        });
        let i = Intensity::from_weather(&w);
        assert!(i.rain >= 0.9 && i.rain <= 1.0, "rain: {i:?}");
        assert_eq!(i.snow, 0.0);
        assert!(i.dim > 0.99, "dim: {i:?}");
        assert!(i.shadow > 0.99, "shadow: {i:?}");
        assert!(!i.thunder);
        // Wind from the west (270°) → blows east → screen-left (H12 mapping).
        assert!((i.wind_x - (-120.0)).abs() < 1.0, "wind_x: {i:?}");

        let w = weather(|w| {
            w.code = 75;
            w.precip = 1.0;
            w.cloud = 80.0;
            w.visibility = Some(1500.0);
        });
        let i = Intensity::from_weather(&w);
        assert!((i.snow - 1.0).abs() < 0.001, "snow: {i:?}");
        // B76: a snowfall gets a quarter of the visibility mist — its own flakes
        // and its lifted light are the snow's veil, and a full fog wash hid it.
        assert!((i.fog - 0.165).abs() < 0.01, "fog (low visibility in snow): {i:?}");
        assert!(i.rain <= 0.01);

        let w = weather(|w| {
            w.code = 45;
            w.visibility = Some(15_000.0); // fog flag must win anyway
            w.cloud = 60.0;
        });
        let i = Intensity::from_weather(&w);
        assert!((i.fog - 1.0).abs() < 0.001, "fog flag wins: {i:?}");

        let w = weather(|w| {
            w.code = 96;
            w.precip = 0.4;
            w.cloud = 100.0;
        });
        let i = Intensity::from_weather(&w);
        assert!(i.thunder, "thunder: {i:?}");
        assert!((i.rain - 0.6).abs() < 0.001, "storm rain floor: {i:?}");

        // No direction → legacy west wind → leftward slant.
        let w = weather(|w| {
            w.code = 61;
            w.precip = 0.5;
            w.wind = 10.0;
        });
        assert!(Intensity::from_weather(&w).wind_x < 0.0);
    }

    fn run_frames(seed: u64, w: &world::Weather) -> Vec<Color> {
        let mut fx = Fx::new(seed, 960, 540);
        let mut f = Framebuffer::new(960, 540);
        f.fill_rect(0, 0, 960, 540, rgb(30, 70, 40));
        for _ in 0..90 {
            fx.update(1.0 / 30.0, w);
            fx.draw(&mut f);
        }
        f.px().to_vec()
    }

    #[test]
    fn same_seed_same_sequence_same_frames() {
        let w = weather(|w| {
            w.code = 65;
            w.precip = 2.0;
            w.cloud = 100.0;
            w.wind = 25.0;
            w.wind_dir = Some(245.0);
        });
        let a = run_frames(99, &w);
        let b = run_frames(99, &w);
        assert_eq!(a, b, "same seed + same dt/weather → same image");
        let c = run_frames(100, &w);
        assert!(a != c, "different seed → different particle layout");
    }

    #[test]
    fn lightning_schedules_strikes_and_decays_deterministically() {
        let w = weather(|w| {
            w.code = 95;
            w.precip = 1.0;
            w.cloud = 100.0;
        });
        // 60 s in 1/30 s steps: ~3 flashes a minute (NSSL, code 95).
        fn strikes(seed: u64, w: &world::Weather) -> Vec<f32> {
            let mut fx = Fx::new(seed, 960, 540);
            let mut out = Vec::new();
            for _ in 0..1800 {
                fx.update(1.0 / 30.0, w);
                out.push(fx.flash_alpha());
            }
            out
        }
        let a = strikes(42, &w);
        let b = strikes(42, &w);
        assert_eq!(a, b, "identical strike timing for an identical run");
        let strikes = a
            .windows(2)
            .filter(|w| w[0] == 0.0 && w[1] > 0.0)
            .count();
        assert!(strikes >= 2, "60 s of storm should give ≥ 2 strikes, got {strikes}");
        let peak = a.iter().cloned().fold(0.0f32, f32::max);
        // B207: most flashes are in-cloud (0.18-0.28); a ground flash reaches
        // 0.32-0.48, and a 30 fps sample can miss a 5 ms spike's top.
        assert!(peak > 0.1 && peak <= 0.65, "peak alpha out of range: {peak}");
        assert_eq!(*a.last().unwrap(), 0.0, "last sample must be settled (flash done decaying)");
    }

    #[test]
    fn trigger_lightning_fires_immediately() {
        let mut fx = Fx::new(1, 960, 540);
        let w = world::Weather::default();
        fx.update(1.0 / 30.0, &w);
        assert!(!fx.is_active());
        fx.trigger_lightning();
        fx.update(1.0 / 30.0, &w);
        assert!(fx.flash_alpha() > 0.05, "flash should be rising on the first frame");
        for _ in 0..120 {
            fx.update(1.0 / 30.0, &w);
        }
        assert_eq!(fx.flash_alpha(), 0.0, "flash must have decayed");
    }

    #[test]
    fn particles_stay_bounded_after_many_steps() {
        let w = weather(|w| {
            w.code = 85;
            w.precip = 1.0;
            w.cloud = 95.0;
            w.wind = 30.0;
            w.wind_dir = Some(90.0); // strong rightward push
        });
        let mut fx = Fx::new(5, 960, 540);
        for _ in 0..1800 {
            fx.update(1.0 / 30.0, &w);
        }
        let n = fx.drops_n;
        assert!(
            fx.drops[..n]
                .iter()
                .all(|d| d.y < 580.0 && d.x > -80.0 && d.x < 1040.0),
            "rain escapes its margins"
        );
        let m = fx.flakes_n;
        assert!(
            fx.flakes[..m]
                .iter()
                .all(|f| f.y < 550.0 && f.x > -40.0 && f.x < 1000.0),
            "snow escapes its margins"
        );
    }

    #[test]
    fn fast_blend_matches_f32_blend_closely() {
        let (km, add) = render::weather::fast_blend_table(rgb(200, 180, 90), 0.3);
        let dst = rgb(34, 120, 210);
        let got = render::weather::mix_pixel(dst, km, add);
        let want = palette::blend(dst, rgb(200, 180, 90), 0.3);
        for (a, b) in [
            (palette::r(got) as i32, palette::r(want) as i32),
            (palette::g(got) as i32, palette::g(want) as i32),
            (palette::b(got) as i32, palette::b(want) as i32),
        ] {
            assert!(a.abs_diff(b) <= 2, "channel drift {a} vs {b}");
        }
    }

    #[test]
    fn rain_is_near_vertical_cool_grey_blue_and_scales_with_intensity() {
        let mild = weather(|w| {
            w.code = 61;
            w.precip = 0.3;
            w.cloud = 90.0;
            w.wind = 12.0;
            w.wind_dir = Some(270.0);
        });
        let moderate = weather(|w| {
            w.code = 63;
            w.precip = 1.0;
            w.cloud = 95.0;
            w.wind = 18.0;
            w.wind_dir = Some(270.0);
        });
        let gale = weather(|w| {
            w.code = 95;
            w.precip = 3.0;
            w.cloud = 100.0;
            w.wind = 55.0;
            w.gust = 95.0;
            w.wind_dir = Some(270.0);
        });
        let mut fx_light = Fx::new(7, 640, 360);
        let mut fx_mod = Fx::new(7, 640, 360);
        let mut fx_gale = Fx::new(7, 640, 360);
        for _ in 0..90 {
            fx_light.update(1.0 / 30.0, &mild);
            fx_mod.update(1.0 / 30.0, &moderate);
            fx_gale.update(1.0 / 30.0, &gale);
        }
        assert!(fx_light.drops_n < fx_mod.drops_n && fx_mod.drops_n < fx_gale.drops_n);

        // Slant stays near-vertical in mild/moderate rain and capped in gales.
        let sample_drop = &fx_light.drops[0];
        assert!(fx_light.streak(sample_drop).0.abs() < 0.08);
        assert!(fx_mod.streak(sample_drop).0.abs() < 0.12);
        assert!(fx_gale.streak(sample_drop).0.abs() <= 0.22);
        assert!(fx_gale.streak(sample_drop).1 >= fx_light.streak(sample_drop).1);

        // Rain colour is cool grey-blue (never pure white) and follows sky brightness.
        fx_mod.set_light(1.0);
        let day_c = fx_mod.rain_colour();
        fx_mod.set_light(0.0);
        let night_c = fx_mod.rain_colour();
        assert!(palette::b(day_c) > palette::r(day_c));
        assert!(palette::b(night_c) > palette::r(night_c));
        assert!(palette::r(day_c) < 230 && palette::g(day_c) < 235 && palette::b(day_c) < 245);
        assert!(palette::luma(night_c) < palette::luma(day_c));
    }

    #[test]
    fn surfaces_route_ripples_to_water_and_suppress_wall_splashes() {
        let (w, h) = (320usize, 200usize);
        let cw = w / 4;
        let ch = h / 4;
        // Top half wall (SURF_WALL), bottom half water (SURF_WATER).
        let mut cells = vec![SURF_WALL; cw * ch];
        for cy in (ch / 2)..ch {
            for cx in 0..cw {
                cells[cy * cw + cx] = SURF_WATER;
            }
        }
        let mut fx = Fx::new(13, w, h);
        fx.set_surfaces(Some((cells, cw, ch)));
        fx.set_ground(Some(vec![20; w]));
        fx.set_lamps(&[(160, 80)]);
        fx.set_light(0.0);

        let rain = weather(|x| {
            x.code = 63;
            x.precip = 1.2;
            x.cloud = 95.0;
            x.wind = 15.0;
        });
        for _ in 0..120 {
            fx.update(1.0 / 30.0, &rain);
        }
        // Water receives ripples; wall-only + water scene has no ground splashes.
        assert!(fx.ripples.iter().any(|r| r.t > 0.0 && !r.puddle));
        assert!(fx.splashes.iter().all(|s| s.t <= 0.0));

        // Verify overlay_rects_fine covers every painted pixel with ripples & lamps active.
        let mut fb = Framebuffer::new(w, h);
        fb.fill_rect(0, 0, w as i32, h as i32, rgb(20, 28, 40));
        let before = fb.px().to_vec();
        fx.draw_overlay(&mut fb, 0, 0);
        let mut rects = Vec::new();
        fx.overlay_rects_fine(&mut rects, 32);
        for y in 0..h {
            for x in 0..w {
                if fb.px()[y * w + x] != before[y * w + x] {
                    assert!(
                        rects.iter().any(|r| (x as i32) >= r.x0 && (x as i32) < r.x1 && (y as i32) >= r.y0 && (y as i32) < r.y1),
                        "pixel ({x},{y}) painted outside overlay_rects_fine"
                    );
                }
            }
        }
    }

    #[test]
    fn night_rain_catches_lamp_light() {
        let mut fx = Fx::new(19, 320, 200);
        fx.set_light(0.0);
        let dark = fx.rain_colour();
        fx.set_lamps(&[(160, 80)]);
        assert!(fx.lamp_at(160, 100) > 128);
        assert_eq!(fx.lamp_at(20, 100), 0);
        let lit = palette::blend(dark, LAMP_WARM, 0.78);
        assert!(palette::r(lit) > palette::r(dark) + 30);
    }

    /// Cost measurement (planner relaxed the original < 1 ms bound on
    /// 2026-11-09; the merged wash stays the cost centre).  Only meaningful
    /// in release; run with:
    /// `cargo test -p weather_fx --release -- --ignored --exact cost_bounds_960x540`
    #[ignore]
    #[test]
    fn cost_bounds_960x540() {
        let mut fx = Fx::new(0xC17E_15E7, 960, 540);
        let heavy = weather(|w| {
            w.code = 65;
            w.precip = 3.0;
            w.cloud = 100.0;
            w.wind = 30.0;
            w.wind_dir = Some(250.0);
        });
        let foggy = weather(|w| {
            w.code = 45;
            w.visibility = Some(1500.0);
            w.cloud = 55.0;
        });
        let mut fb = Framebuffer::new(960, 540);
        fb.fill_rect(0, 0, 960, 540, rgb(80, 120, 70));

        // Warm up.
        for _ in 0..30 {
            fx.update(1.0 / 30.0, &heavy);
            fx.draw(&mut fb);
        }
        let t = std::time::Instant::now();
        for _ in 0..300 {
            fx.update(1.0 / 30.0, &heavy);
            fx.draw(&mut fb);
        }
        let rain_ns = t.elapsed().as_nanos() as f64 / 300.0;
        assert!(rain_ns < 3_000_000.0, "heavy rain {rain_ns:.0} ns over relaxed budget (3 ms)");

        let mut fx2 = Fx::new(0xC17E_15E7, 960, 540);
        for _ in 0..30 {
            fx2.update(1.0 / 30.0, &foggy);
            fx2.draw(&mut fb);
        }
        let t = std::time::Instant::now();
        for _ in 0..300 {
            fx2.update(1.0 / 30.0, &foggy);
            fx2.draw(&mut fb);
        }
        let fog_ns = t.elapsed().as_nanos() as f64 / 300.0;
        assert!(fog_ns < 3_000_000.0, "fog {fog_ns:.0} ns over relaxed budget (3 ms)");

        println!("heavy rain update+draw: {rain_ns:.0} ns (relaxed budget < 3 ms)");
        println!("fog update+draw:       {fog_ns:.0} ns (relaxed budget < 3 ms)");
    }
}

#[cfg(test)]
mod flash_envelope {
    use super::*;

    /// Triggered strikes must actually render: after the attack (45 ms in)
    /// the whole frame is washed and the alpha is well into the peak range.
    #[test]
    fn triggered_flash_reaches_peak_and_washes_the_frame() {
        let mut w = world::Weather::default();
        w.code = 95;
        w.precip = 2.5;
        w.cloud = 100.0;
        w.wind = 25.0;
        w.wind_dir = Some(230.0);
        let mut fx = Fx::new(0xC17E_15E7, 960, 540);
        for _ in 0..60 {
            fx.update(1.0 / 30.0, &w);
        }
        // B153a round 2: the bolt is the bright kind (a sheet stays dim on
        // purpose so it lights the clouds, not the scene); force one.
        fx.trigger_lightning_kind(1);
        // B207: a ground flash is a 5 ms spike per return stroke; catch the
        // first one at its peak.
        fx.update(0.005, &w);
        let a = fx.flash_alpha();
        assert!(a > 0.2, "flash should be at a return stroke's peak: {a}");

        let mut fb = Framebuffer::new(960, 540);
        fb.fill_rect(0, 0, 960, 540, rgb(74, 146, 104));
        fx.draw(&mut fb);
        let c = fb.px()[270 * 960 + 480];
        let (r, g, b) = (render::palette::r(c), render::palette::g(c), render::palette::b(c));
        assert!(
            r > 110 && b > 150,
            "flash wash expected over the green fill, got ({r}, {g}, {b})"
        );
    }

    /// The envelope itself: zero at t=0, rising through the ~35 ms attack,
    /// monotonically decaying afterwards, always in [0, peak].
    #[test]
    fn envelope_shape() {
        let mut f = Flash { peak: 0.5, dur: 0.6, ..Flash::default() };
        f.begin(0.5, 0.6);
        assert_eq!(f.alpha(), 0.0, "alpha at t=0");
        let mut prev: f32 = 0.0;
        let mut peaked: f32 = 0.0;
        let mut decaying = true;
        for i in 1..=40 {
            f.t = i as f32 * 0.01; // 10 ms steps, 400 ms
            let a = f.alpha();
            assert!(a >= 0.0, "alpha negative at t={}: {a}", f.t);
            assert!(a <= 0.5);
            if f.t > 0.04 {
                decaying &= a <= prev + 1e-6;
            }
            peaked = peaked.max(a);
            prev = a;
        }
        assert!(peaked > 0.45, "attack should reach ~full peak: {peaked}");
        assert!(decaying, "decay must be monotonic after the attack");
        assert!(f.t > 0.04 && f.alpha() < 0.2, "should be decaying by 400 ms");
    }

    fn storm(code: u16) -> world::Weather {
        let mut w = world::Weather::default();
        w.code = code;
        w.precip = 2.0;
        w.cloud = 100.0;
        w
    }

    /// B207 (NSSL): an ordinary storm flashes 1-10 times a minute; a busier
    /// hail cell more often than a plain thunderstorm.
    #[test]
    fn flash_rate_is_in_the_nssl_range() {
        let rate = |code: u16| {
            let w = storm(code);
            let mut fx = Fx::new(7, 320, 180);
            let (mut n, mut was) = (0, false);
            let minutes = 20.0;
            for _ in 0..(minutes * 60.0 * 20.0) as usize {
                fx.update(0.05, &w);
                if fx.flash.live && !was {
                    n += 1;
                }
                was = fx.flash.live;
            }
            n as f32 / minutes
        };
        let (r95, r99) = (rate(95), rate(99));
        assert!((1.0..=10.0).contains(&r95), "code 95: {r95}/min");
        assert!((1.0..=10.0).contains(&r99), "code 99: {r99}/min");
        assert!(r99 > r95, "a hail cell flashes more: {r99} vs {r95}");
    }

    /// B207 (NSSL): a ground flash is 3-4 return strokes 40-60 ms apart and
    /// lasts 0.2-0.5 s; every flash of any kind lasts 0.2-0.5 s.
    #[test]
    fn ground_flashes_have_three_or_four_return_strokes() {
        for seed in 0..40u64 {
            let mut fx = Fx::new(seed, 320, 180);
            fx.trigger_lightning_kind(1);
            let (p, dur) = fx.strike_pulses();
            assert!((3..=4).contains(&p.len()), "seed {seed}: {} strokes", p.len());
            for w in p.windows(2) {
                let gap = w[1] - w[0];
                assert!((0.040..=0.060).contains(&gap), "seed {seed}: gap {gap}");
            }
            assert!((0.2..=0.5).contains(&dur), "seed {seed}: {dur} s");
            for k in [0u8, 2] {
                fx.trigger_lightning_kind(k);
                let (_, d) = fx.strike_pulses();
                assert!((0.2..=0.5).contains(&d), "kind {k}: {d} s");
            }
        }
    }

    /// B207 (NSSL): about a quarter of flashes reach the ground.
    #[test]
    fn about_a_quarter_of_flashes_reach_the_ground() {
        let mut fx = Fx::new(11, 320, 180);
        let (mut cg, n) = (0, 2000);
        for _ in 0..n {
            fx.begin_strike();
            cg += (fx.strike_kind() == 1) as usize;
        }
        let share = cg as f32 / n as f32;
        assert!((0.20..=0.30).contains(&share), "ground share {share}");
    }

    /// B207: now and then a ground stroke goes to the tallest structure, and
    /// then it ends on its column.
    #[test]
    fn some_ground_strokes_find_the_tallest_structure() {
        let mut fx = Fx::new(3, 1000, 400);
        fx.set_tall_target(Some((0.7, 120)));
        let mut tall = 0;
        for _ in 0..300 {
            fx.trigger_lightning_kind(1);
            if fx.struck_tall() {
                tall += 1;
                assert!((fx.strike_x_frac() - 0.7).abs() < 0.01, "a tall strike lands on the tower: {}", fx.strike_x_frac());
            }
        }
        assert!((60..=140).contains(&tall), "{tall} of 300 went to the tower");
    }
}

#[cfg(test)]
mod cost {
    use super::*;
    #[ignore]
    #[test]
    fn component_costs() {
        let mut fb = Framebuffer::new(960, 540);
        for row in 0..27 {
            fb.fill_rect(0, row as i32 * 20, 960, 20, rgb(60 + row as u8, 100, 70));
        }
        // rain only: heavy precip, low cloud (no dim/shadow), no visibility
        let rain_only = { let mut w = world::Weather::default(); w.code = 63; w.precip = 3.0; w.cloud = 30.0; w.wind = 30.0; w.wind_dir = Some(250.0); w };
        let mut fx = Fx::new(1, 960, 540);
        for _ in 0..30 { fx.update(1.0/30.0, &rain_only); fx.draw(&mut fb); }
        let t = std::time::Instant::now();
        for _ in 0..300 { fx.update(1.0/30.0, &rain_only); fx.draw(&mut fb); }
        let rain_ns = t.elapsed().as_nanos() as f64 / 300.0;

        // wash only: overcast dim (cloud 100) no precip, plus fog band
        let wash = { let mut w = world::Weather::default(); w.code = 0; w.cloud = 100.0; w.visibility = Some(1500.0); w };
        let mut fx2 = Fx::new(1, 960, 540);
        for _ in 0..30 { fx2.update(1.0/30.0, &wash); fx2.draw(&mut fb); }
        let t = std::time::Instant::now();
        for _ in 0..300 { fx2.update(1.0/30.0, &wash); fx2.draw(&mut fb); }
        let wash_ns = t.elapsed().as_nanos() as f64 / 300.0;

        // dim only
        let dim_only = { let mut w = world::Weather::default(); w.code = 0; w.cloud = 100.0; w };
        let mut fx3 = Fx::new(1, 960, 540);
        for _ in 0..30 { fx3.update(1.0/30.0, &dim_only); fx3.draw(&mut fb); }
        let t = std::time::Instant::now();
        for _ in 0..300 { fx3.update(1.0/30.0, &dim_only); fx3.draw(&mut fb); }
        let dim_ns = t.elapsed().as_nanos() as f64 / 300.0;

        println!("rain-only (drops+splash): {rain_ns:.0} ns");
        println!("wash  (dim full + fog band): {wash_ns:.0} ns");
        println!("dim only (full frame): {dim_ns:.0} ns");
    }

    /// D66: what a sandstorm costs at the owner's desktop union (7040x1440), the same
    /// frame the wallpaper composites. Run with
    /// `cargo test -p weather_fx --release sandstorm_cost -- --ignored --nocapture`.
    #[test]
    #[ignore = "timing measurement, run with --ignored"]
    fn sandstorm_cost() {
        let (w, h) = (7040usize, 1440usize);
        let mut fb = Framebuffer::new(w, h);
        let wx = crate::look::preset("sandstorm").unwrap();
        let mut fx = Fx::new(5, w, h);
        for _ in 0..120 {
            fx.update(1.0 / 30.0, &wx);
            fx.draw(&mut fb);
        }
        assert!(fx.is_active());
        let t = std::time::Instant::now();
        for _ in 0..120 {
            fx.update(1.0 / 30.0, &wx);
            fx.draw(&mut fb);
        }
        let ms = t.elapsed().as_secs_f64() * 1000.0 / 120.0;
        println!("sandstorm overlay at {w}x{h}: {ms:.2} ms/frame");

        // Where the cost goes: the same frame with the same cloud and fog but no
        // dust at all. If the two are the same, the dust pass is free and the
        // bill is the engine's existing full-frame fog wash.
        let mut fog = wx;
        fog.code = 45;
        fog.precip = 0.0;
        let mut fx2 = Fx::new(5, w, h);
        for _ in 0..120 {
            fx2.update(1.0 / 30.0, &fog);
            fx2.draw(&mut fb);
        }
        let t = std::time::Instant::now();
        for _ in 0..120 {
            fx2.update(1.0 / 30.0, &fog);
            fx2.draw(&mut fb);
        }
        let fog_ms = t.elapsed().as_secs_f64() * 1000.0 / 120.0;
        println!("the same fog/cloud without dust: {fog_ms:.2} ms/frame");
        // The dust pass must not be what costs: it is ~20 k streak pixels.
        assert!(ms - fog_ms < 2.0, "the dust pass costs {:.2} ms", ms - fog_ms);
        assert!(ms < 16.0, "a sandstorm frame costs {ms:.2} ms");
    }
}
