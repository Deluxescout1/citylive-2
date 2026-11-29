//! Spectacle art (B62, D75): everything here is original pixel art drawn from
//! code, in the same 1x vocabulary as the rest of the world (people 9x15,
//! tiles 64x32). The scene decides *what* is on and *where*; this module only
//! knows how to paint one of each thing into a framebuffer, clipped.
//!
//! Nothing allocates per frame except the small light list a fireworks show
//! fills, and nothing paints at all unless the scene asks.

use crate::framebuffer::{Framebuffer, Rect};
use crate::iso::Camera;
use crate::palette::{self, Color, pal};
use crate::tex;

mod calendar;
mod fireworks;
mod moving;
mod places;
mod square;
pub use calendar::*;
pub use fireworks::*;
use fireworks::hsh;
pub use moving::*;
pub use places::*;
pub use square::*;

/// What is on, as 0..1 progress through each event. The scene keeps a copy so
/// it can tell when something starts or stops.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Events {
    pub festival: Option<f32>,
    pub parade: Option<f32>,
    pub fireworks: Option<f32>,
    pub night_market: Option<f32>,
    /// B212: the show's length in seconds (0 = the usual 20 minutes) and its
    /// shell rate (0 = a city display; a long hanabi or a town with private
    /// firework limits fires fewer).
    pub show_secs: f32,
    pub show_rate: f32,
    /// B212 stage 2: the calendar's events, 0..1 through each slot.
    pub christmas_market: Option<f32>,
    pub halloween: Option<f32>,
    /// How much of a thing Halloween is here (1 = door to door, 0.25 = light).
    pub halloween_scale: f32,
    pub marathon: Option<f32>,
    pub countdown: Option<f32>,
    /// Private rockets over the houses during the show (New Year), 0..1.
    pub private: f32,
}

impl Events {
    /// The part that changes the *static* layer (stalls, stage, poles).
    pub fn dress(&self) -> Dress {
        Dress {
            festival: self.festival.is_some(),
            night_market: self.night_market.is_some() && self.christmas_market.is_none(),
            xmas: self.christmas_market.is_some(),
            closure: self.parade.is_some() || self.marathon.is_some(),
            pumpkins: self.halloween.is_some() && self.halloween_scale >= 0.5,
        }
    }
}

/// The dressing baked into the static layer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Dress {
    pub festival: bool,
    pub night_market: bool,
    /// B212: the Christmas market's huts and tree replace the stalls.
    pub xmas: bool,
    /// B212: barriers along a closed route; pumpkins on the doorsteps. Not
    /// baked into the static layer, but their coming and going repaints it all.
    pub closure: bool,
    pub pumpkins: bool,
}

impl Dress {
    pub fn any(&self) -> bool {
        self.festival || self.night_market || self.xmas
    }
}

/// Multiply a colour by the scene's ambient tint, so a dynamic thing sits in
/// the same light as the baked world.
pub fn tinted(c: Color, tint: [f32; 3]) -> Color {
    palette::with_alpha(
        palette::rgb(
            clamp8(palette::r(c) as f32 * tint[0]),
            clamp8(palette::g(c) as f32 * tint[1]),
            clamp8(palette::b(c) as f32 * tint[2]),
        ),
        palette::alpha(c),
    )
}

fn clamp8(v: f32) -> u8 {
    v.clamp(0.0, 255.0) as u8
}

/// Add light to one pixel (saturating), the way a lamp adds to a dark street.
#[inline]
pub(crate) fn add_rgb(fb: &mut Framebuffer, x: i32, y: i32, rgb: [f32; 3]) {
    let c = fb.clip();
    if x < c.x0 || x >= c.x1 || y < c.y0 || y >= c.y1 {
        return;
    }
    let i = fb.index(x, y);
    let d = fb.at(i);
    let lit = palette::with_alpha(
        palette::rgb(
            clamp8(palette::r(d) as f32 + rgb[0]),
            clamp8(palette::g(d) as f32 + rgb[1]),
            clamp8(palette::b(d) as f32 + rgb[2]),
        ),
        palette::alpha(d),
    );
    fb.set_at(i, lit);
}

// ---- lights ---------------------------------------------------------------

/// A short-lived point light (a firework's flash). Part of the B60 model's
/// artificial lights: added on top of the lit frame, so it only shows where the
/// scene is dark enough for it to.
#[derive(Clone, Copy, Debug)]
pub struct Light {
    pub x: f32,
    pub y: f32,
    pub r: f32,
    pub rgb: [f32; 3],
    pub k: f32,
}

impl Light {
    pub fn bounds(&self) -> Rect {
        Rect::new(
            (self.x - self.r) as i32,
            (self.y - self.r * 0.75) as i32,
            (self.x + self.r) as i32 + 1,
            (self.y + self.r * 0.75) as i32 + 1,
        )
    }
}

/// Paint the lights into the frame, within its clip. `dark` is how dark the
/// world is (0 = noon: invisible, 1 = night), so a daytime show adds almost
/// nothing and a night show lights the streets and walls it overlooks.
pub fn apply_lights(fb: &mut Framebuffer, lights: &[Light], dark: f32) {
    if dark <= 0.02 {
        return;
    }
    let clip = fb.clip();
    for l in lights {
        let b = l.bounds().intersect(&clip);
        if b.is_empty() || l.k <= 0.004 {
            continue;
        }
        let r2 = l.r * l.r;
        for y in b.y0..b.y1 {
            let dy = (y as f32 - l.y) / 0.75;
            for x in b.x0..b.x1 {
                let dx = x as f32 - l.x;
                let d2 = dx * dx + dy * dy;
                if d2 >= r2 {
                    continue;
                }
                let f = 1.0 - d2 / r2;
                // Soft radial falloff; light adds less to what is already
                // bright (a pale lot must not turn into a lavender slab) and
                // only a little to water (a glint, not a glowing surface).
                let i = fb.index(x, y);
                let d = fb.at(i);
                let (dr, dg, db) = (palette::r(d) as f32, palette::g(d) as f32, palette::b(d) as f32);
                let luma = (0.3 * dr + 0.59 * dg + 0.11 * db) / 255.0;
                let mut a = f * f * f * l.k * dark * 48.0 * (1.0 - luma * 0.75);
                if db > dr + 25.0 && db > dg {
                    a *= 0.3;
                }
                add_rgb(fb, x, y, [l.rgb[0] * a, l.rgb[1] * a, l.rgb[2] * a]);
            }
        }
    }
}

// ---- hot-air balloon ------------------------------------------------------

const SCHEMES: [[Color; 3]; 6] = [
    [palette::rgb(0xd8, 0x3a, 0x3a), palette::rgb(0xf4, 0xe8, 0xd0), palette::rgb(0x2a, 0x4a, 0x9a)],
    [palette::rgb(0xf0, 0xb0, 0x20), palette::rgb(0xc8, 0x30, 0x30), palette::rgb(0xf4, 0xe8, 0xd0)],
    [palette::rgb(0x28, 0x9a, 0x9a), palette::rgb(0xf4, 0xe8, 0xd0), palette::rgb(0xe0, 0x70, 0x20)],
    [palette::rgb(0x8a, 0x3a, 0xb0), palette::rgb(0xf0, 0xc8, 0x40), palette::rgb(0xf4, 0xe8, 0xd0)],
    [palette::rgb(0x3a, 0x9a, 0x4a), palette::rgb(0xf4, 0xe8, 0xd0), palette::rgb(0xd0, 0x40, 0x60)],
    [palette::rgb(0x2a, 0x6a, 0xc8), palette::rgb(0xf0, 0xd0, 0x40), palette::rgb(0xd8, 0x3a, 0x3a)],
];

/// A hot-air balloon with its basket's bottom at `(cx, base_y)`. `scale` is 1
/// for the common envelope (about 44 x 54 px, a 20 m balloon at the world's
/// scale), `burn` 0..1 is the burner's flame, `sag` 0..1 deflates the envelope
/// as it settles in a field. Returns its bounding box.
#[allow(clippy::too_many_arguments)]
pub fn draw_balloon(
    fb: &mut Framebuffer,
    cx: f32,
    base_y: f32,
    scale: f32,
    scheme: u8,
    burn: f32,
    sag: f32,
    t: f32,
    tint: [f32; 3],
) -> Rect {
    let col = SCHEMES[scheme as usize % SCHEMES.len()].map(|c| tinted(c, tint));
    let w = 58.0 * scale;
    let hgt = 72.0 * scale * (1.0 - sag * 0.62);
    let basket_h = 8.0 * scale;
    let rope = 9.0 * scale;
    let mouth_y = base_y - basket_h - rope;
    let top_y = mouth_y - hgt;
    let hw = w * 0.5 * (1.0 + sag * 0.35);
    let gores = 10.0;
    for yy in (top_y as i32)..=(mouth_y as i32) {
        let tt = ((yy as f32 - top_y) / hgt).clamp(0.0, 1.0);
        // Round shoulders at the top, widest at 40 %, tapering to the mouth.
        let half = if tt <= 0.42 {
            hw * (1.0 - ((0.42 - tt) / 0.42).powi(2)).max(0.0).sqrt()
        } else {
            hw * (1.0 - 0.66 * ((tt - 0.42) / 0.58).powf(1.35))
        };
        if half < 0.5 {
            continue;
        }
        let x0 = (cx - half).round() as i32;
        let x1 = (cx + half).round() as i32;
        for x in x0..=x1 {
            let u = ((x as f32 + 0.5 - cx) / half).clamp(-1.0, 1.0); // -1..1 across
            let ang = u.asin() / (std::f32::consts::FRAC_PI_2); // -1..1 round the barrel
            let gore = (((ang + 1.0) * 0.5 * gores) as i32).rem_euclid(gores as i32);
            let band = (0.56..0.66).contains(&tt);
            let mut c = if band {
                col[2]
            } else if gore % 2 == 0 {
                col[0]
            } else {
                col[1]
            };
            // Light from the upper left: a bright flank, a shaded one.
            let lit = 1.14 - (u + 1.0) * 0.30 - tt * 0.08;
            c = palette::shade(c, lit);
            if x == x0 || x == x1 {
                c = palette::shade(c, 0.7);
            }
            fb.put(x, yy, c);
        }
    }
    // The mouth: a short skirt in the third colour.
    let mh = (3.5 * scale) as i32;
    let mw = (hw * 0.34).max(2.0);
    for yy in 0..mh {
        for x in (cx - mw) as i32..=(cx + mw) as i32 {
            let c = if (x + yy) % 2 == 0 { col[2] } else { palette::shade(col[2], 0.82) };
            fb.put(x, mouth_y as i32 + yy, c);
        }
    }
    // Ropes and the basket.
    let rope_top = mouth_y + mh as f32;
    let basket_top = base_y - basket_h;
    let bw = 5.5 * scale;
    let rope_c = tinted(palette::rgb(0x4a, 0x3a, 0x2a), tint);
    fb.line((cx - mw, rope_top), (cx - bw, basket_top), rope_c);
    fb.line((cx + mw, rope_top), (cx + bw, basket_top), rope_c);
    for yy in 0..(basket_h as i32).max(3) {
        for x in (cx - bw) as i32..=(cx + bw) as i32 {
            let weave = (x + yy * 2) % 3 == 0;
            let c = if weave { palette::rgb(0x8a, 0x62, 0x3a) } else { palette::rgb(0xa8, 0x7e, 0x4c) };
            fb.put(x, basket_top as i32 + yy, tinted(if yy == 0 { palette::rgb(0x5a, 0x40, 0x28) } else { c }, tint));
        }
    }
    // The burner: a flame that flickers while she is climbing.
    if burn > 0.05 {
        let fl = (t * 23.0).sin() * 0.5 + 0.5;
        let fh = (4.0 + 5.0 * burn) * scale * (0.8 + 0.3 * fl);
        for k in 0..(fh as i32) {
            let f = k as f32 / fh;
            let c = palette::mix(palette::rgb(0xff, 0xf0, 0x90), palette::rgb(0xff, 0x70, 0x20), f);
            fb.put_blended(cx as i32, (rope_top - k as f32) as i32 + 2, c, 1.0 - f * 0.5);
            if k < (fh as i32) - 2 {
                fb.put_blended(cx as i32 + 1, (rope_top - k as f32) as i32 + 2, c, 0.6 - f * 0.4);
            }
        }
    }
    Rect::new(
        (cx - hw) as i32 - 2,
        top_y as i32 - 2,
        (cx + hw) as i32 + 3,
        base_y as i32 + 3,
    )
}

/// The balloon's shadow on the ground: a soft flat ellipse, offset by the sun
/// and shrinking as it rises (the shadow of something high is blurrier and
/// fainter). `strength` is the light's own direct strength, 0..1.
pub fn draw_balloon_shadow(fb: &mut Framebuffer, gx: f32, gy: f32, scale: f32, lift: f32, strength: f32) {
    if strength < 0.05 {
        return;
    }
    let rx = 22.0 * scale * (1.0 - lift * 0.15);
    let ry = rx * 0.45;
    let cov = (0.30 * strength * (1.0 - lift * 0.5)).clamp(0.0, 0.4);
    for y in (gy - ry) as i32..=(gy + ry) as i32 {
        for x in (gx - rx) as i32..=(gx + rx) as i32 {
            let dx = (x as f32 - gx) / rx;
            let dy = (y as f32 - gy) / ry;
            let d = dx * dx + dy * dy;
            if d < 1.0 {
                fb.put_blended(x, y, palette::rgb(0x10, 0x18, 0x10), cov * (1.0 - d * 0.5));
            }
        }
    }
}

// ---- rainbow ----------------------------------------------------------------

const BOW: [Color; 7] = [
    palette::rgb(0xe8, 0x40, 0x40),
    palette::rgb(0xf0, 0x90, 0x30),
    palette::rgb(0xf0, 0xe0, 0x40),
    palette::rgb(0x50, 0xc8, 0x50),
    palette::rgb(0x40, 0xc0, 0xe8),
    palette::rgb(0x40, 0x60, 0xe0),
    palette::rgb(0x90, 0x50, 0xd0),
];

/// A rainbow whose centre is `(cx, cy)` (below the horizon) and whose outer
/// edge has radius `r`, painted only above `floor_y`. `strength` 0..1. A
/// fainter, wider secondary bow with the colours reversed sits outside it when
/// the primary is strong.
pub fn draw_rainbow(fb: &mut Framebuffer, cx: f32, cy: f32, r: f32, strength: f32, floor_y: i32) {
    if strength <= 0.01 {
        return;
    }
    let band = 4.4f32;
    let mut one = |radius: f32, rev: bool, k: f32| {
        for (bi, base) in BOW.iter().enumerate() {
            let c = if rev { BOW[6 - bi] } else { *base };
            let rr = radius - bi as f32 * band;
            let x0 = (cx - rr) as i32;
            let x1 = (cx + rr) as i32;
            let mut prev_y: Option<i32> = None;
            for x in x0..=x1 {
                let dx = x as f32 + 0.5 - cx;
                let s = rr * rr - dx * dx;
                if s <= 0.0 {
                    continue;
                }
                let y = (cy - s.sqrt()) as i32;
                // The bow fades into the air at its feet and is brightest at the top.
                let across = (dx.abs() / rr).clamp(0.0, 1.0);
                let a = strength * k * (1.0 - across.powi(4) * 0.8) * 0.5;
                // Fill the run between this column's height and the last, so a
                // steep flank has no gaps.
                let (lo, hi) = match prev_y {
                    Some(p) => (y.min(p), y.max(p)),
                    None => (y, y),
                };
                for yy in lo..=hi {
                    if yy < floor_y {
                        fb.put_blended(x, yy, c, a);
                        fb.put_blended(x, yy + 1, c, a * 0.8);
                    }
                }
                prev_y = Some(y);
            }
        }
    };
    one(r, false, 1.0);
    if strength > 0.55 {
        one(r * 1.27, true, 0.38);
    }
}

// ---- lightning --------------------------------------------------------------

/// A bolt from `(x, y0)` down to `y1`: a white core with a blue glow, jagged
/// by seed. `k` 0..1 is the flash's current strength. A spectacular storm
/// forks. Returns the box it painted.
pub fn draw_bolt(fb: &mut Framebuffer, x: f32, y0: f32, y1: f32, seed: u32, spectacular: bool, k: f32) -> Rect {
    let mut pts: Vec<(f32, f32)> = vec![(x, y0)];
    let mut cx = x;
    let mut y = y0;
    let mut i = 0u32;
    while y < y1 {
        y += 9.0 + hsh(seed, i) * 13.0;
        cx += (hsh(seed, 50 + i) - 0.5) * 24.0;
        pts.push((cx, y.min(y1)));
        i += 1;
    }
    let mut bb = Rect::new(i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    // The glow is a few soft translucent passes, the core a hard white line.
    for (dx, a) in [(-3.0f32, 0.10f32), (3.0, 0.10), (-2.0, 0.2), (2.0, 0.2), (-1.0, 0.45), (1.0, 0.45)] {
        for w in pts.windows(2) {
            let steps = ((w[1].1 - w[0].1).abs().max(1.0)) as i32;
            for s in 0..=steps {
                let f = s as f32 / steps as f32;
                let px = w[0].0 + (w[1].0 - w[0].0) * f + dx;
                let py = w[0].1 + (w[1].1 - w[0].1) * f;
                fb.put_blended(px as i32, py as i32, palette::rgb(0xa8, 0xb8, 0xff), a * k);
            }
        }
    }
    for w in pts.windows(2) {
        fb.line(w[0], w[1], palette::mix(palette::rgb(0xc8, 0xd4, 0xff), palette::rgb(0xff, 0xff, 0xff), k));
        for q in [w[0], w[1]] {
            bb = bb.union(&Rect::new(q.0 as i32 - 12, q.1 as i32 - 2, q.0 as i32 + 12, q.1 as i32 + 3));
        }
    }
    // Forks: a few short branches off the main stroke.
    let forks = if spectacular { 4 } else { 1 };
    for f in 0..forks {
        let at = 2 + (hsh(seed, 900 + f) * (pts.len().saturating_sub(4)) as f32) as usize;
        let Some(&(sx, sy)) = pts.get(at) else { continue };
        let dir = if hsh(seed, 910 + f) < 0.5 { -1.0 } else { 1.0 };
        let (mut bx, mut by) = (sx, sy);
        for s in 0..(3 + (hsh(seed, 920 + f) * 4.0) as i32) {
            let nx = bx + dir * (6.0 + hsh(seed, 930 + s as u32 + f * 7) * 9.0);
            let ny = by + 6.0 + hsh(seed, 940 + s as u32 + f * 7) * 9.0;
            if ny > y1 {
                break;
            }
            fb.line((bx, by), (nx, ny), palette::mix(palette::rgb(0xa8, 0xb8, 0xff), palette::rgb(0xf0, 0xf4, 0xff), k));
            bb = bb.union(&Rect::new(nx as i32 - 4, ny as i32 - 4, nx as i32 + 4, ny as i32 + 4));
            bx = nx;
            by = ny;
        }
    }
    bb
}

// ---- small creatures and props for the side monitors -------------------------

/// A running fox, about 16 x 9 px, facing `dir` (+1 right, -1 left); `frame`
/// alternates the legs. Feet at `(x, y)`.
pub fn draw_fox(fb: &mut Framebuffer, x: i32, y: i32, dir: i32, frame: u8, glow: f32, tint: [f32; 3]) {
    let fur = tinted(palette::rgb(0xd0, 0x6a, 0x24), tint);
    let dark = tinted(palette::rgb(0x8a, 0x40, 0x18), tint);
    let cream = tinted(palette::rgb(0xf0, 0xe0, 0xc8), tint);
    let mut p = |dx: i32, dy: i32, c: Color| fb.put(x + dx * dir, y + dy, c);
    // Body (long, low), chest, rump.
    for dx in -6..=3 {
        p(dx, -5, fur);
        p(dx, -4, fur);
    }
    for dx in -5..=2 {
        p(dx, -3, if dx > 0 { cream } else { fur });
    }
    p(-6, -4, dark);
    p(-5, -6, fur);
    p(-4, -6, fur);
    // Head, snout, ears.
    for dx in 4..=6 {
        p(dx, -6, fur);
        p(dx, -5, fur);
    }
    p(7, -5, dark);
    p(7, -6, fur);
    p(4, -7, dark);
    p(6, -7, dark);
    p(6, -6, tinted(palette::rgb(0x20, 0x18, 0x14), tint));
    // The brush: a long tail with a pale tip.
    for k in 0..5 {
        p(-7 - k, -5 + (k / 2), if k == 4 { cream } else { fur });
        p(-7 - k, -4 + (k / 2), fur);
    }
    // Legs, dark stockings, alternating.
    let (a, b) = if frame == 0 { (-4, 2) } else { (-2, 0) };
    for (lx, rise) in [(a, 0), (a + 1, 1), (b, 1), (b + 1, 0)] {
        p(lx, -2 + rise, dark);
        p(lx, -1 + rise, dark);
    }
    let _ = glow;
}

/// A kite: a diamond with a ribbon tail, centre `(x, y)`, tilted by `t`.
pub fn draw_kite(fb: &mut Framebuffer, x: f32, y: f32, t: f32, scheme: u8, tint: [f32; 3]) {
    let col = SCHEMES[scheme as usize % SCHEMES.len()].map(|c| tinted(c, tint));
    let sway = (t * 2.1).sin() * 2.0;
    let (cx, cy) = (x as i32, y as i32);
    for dy in -9..=9i32 {
        // A classic kite: broad shoulders above the cross, a long taper below.
        let half = if dy < 0 { 6 + dy * 6 / 10 } else { 6 - dy * 6 / 9 };
        let half = half.clamp(0, 6);
        for dx in -half..=half {
            let c = if dx == 0 || dy == 0 { col[1] } else if (dx < 0) == (dy < 0) { col[0] } else { col[2] };
            fb.put(cx + dx, cy + dy, c);
        }
    }
    // The tail wriggles away below.
    for k in 0..14 {
        let tx = cx as f32 + ((k as f32 * 0.7 + t * 4.0).sin()) * 2.0 + sway * (k as f32 / 14.0);
        let ty = cy as f32 + 10.0 + k as f32;
        let c = if k % 3 == 0 { col[0] } else { col[2] };
        fb.put(tx as i32, ty as i32, c);
    }
}

/// A few notes floating up from a street musician, `t` seconds.
pub fn draw_notes(fb: &mut Framebuffer, x: i32, y: i32, t: f32) {
    for n in 0..3 {
        let ph = (t * 0.45 + n as f32 * 0.33).fract();
        let nx = x as f32 + (ph * 9.0 + n as f32 * 3.0).sin() * 4.0 + n as f32 * 3.0;
        let ny = y as f32 - ph * 28.0;
        let a = (1.0 - ph).clamp(0.0, 1.0);
        let c = palette::rgb(0xf4, 0xe8, 0xc0);
        let (px, py) = (nx as i32, ny as i32);
        fb.put_blended(px, py, c, a);
        fb.put_blended(px, py - 1, c, a);
        fb.put_blended(px, py - 2, c, a);
        fb.put_blended(px - 1, py, c, a);
        fb.put_blended(px + 1, py - 2, c, a * 0.8);
    }
}

// ---- iso building blocks -----------------------------------------------------

/// A box on the ground from tile corners `(x0, y0)`-`(x1, y1)`, from height `z0`
/// to `z1` pixels above `base`. Faces shaded top / +y side / +x side.
#[allow(clippy::too_many_arguments)]
pub fn iso_box(
    fb: &mut Framebuffer,
    cam: &Camera,
    (x0, y0, x1, y1): (f32, f32, f32, f32),
    base: i32,
    z0: i32,
    z1: i32,
    top: Color,
) {
    let p = |x: f32, y: f32, z: i32| cam.project(x, y, base + z);
    // Left (+y) face and right (+x) face.
    let l = [p(x0, y1, z0), p(x1, y1, z0), p(x1, y1, z1), p(x0, y1, z1)];
    let r = [p(x1, y1, z0), p(x1, y0, z0), p(x1, y0, z1), p(x1, y1, z1)];
    let t = [p(x0, y0, z1), p(x1, y0, z1), p(x1, y1, z1), p(x0, y1, z1)];
    fb.fill_poly(&l, palette::shade(top, 0.74));
    fb.fill_poly(&r, palette::shade(top, 0.58));
    fb.fill_poly(&t, top);
}

/// A string of pennants hung between two points (tile x, y, height px), with
/// a sag, in alternating colours. At 1x each flag is a 4-5 px triangle, which
/// reads as a dotted line of colour.
pub fn bunting(
    fb: &mut Framebuffer,
    cam: &Camera,
    a: (f32, f32, i32),
    b: (f32, f32, i32),
    cols: &[Color],
    sag: f32,
) {
    let pa = cam.project(a.0, a.1, a.2);
    let pb = cam.project(b.0, b.1, b.2);
    let len = ((pb.0 - pa.0).powi(2) + (pb.1 - pa.1).powi(2)).sqrt();
    let n = (len / 5.0).max(2.0) as i32;
    let cord = palette::rgb(0x3a, 0x32, 0x2a);
    let mut last: Option<(f32, f32)> = None;
    for i in 0..=n {
        let f = i as f32 / n as f32;
        let x = pa.0 + (pb.0 - pa.0) * f;
        let y = pa.1 + (pb.1 - pa.1) * f + (f * (1.0 - f)) * 4.0 * sag;
        if let Some(l) = last {
            fb.line(l, (x, y), cord);
        }
        last = Some((x, y));
        if i % 1 == 0 && i < n {
            let c = cols[i as usize % cols.len()];
            let (px, py) = (x as i32, y as i32);
            fb.put(px, py + 1, c);
            fb.put(px + 1, py + 1, c);
            fb.put(px, py + 2, palette::shade(c, 0.85));
            fb.put(px + 1, py + 2, palette::shade(c, 0.85));
            fb.put(px, py + 3, palette::shade(c, 0.72));
        }
    }
}

/// A tent canopy (a 4-sided pyramid roof on poles), `(x, y)` its centre on
/// the ground, striped in two colours.
pub fn tent(fb: &mut Framebuffer, cam: &Camera, x: f32, y: f32, level: u8, a: Color, b: Color) {
    let base = level as i32 * crate::iso::height_unit();
    let p = |dx: f32, dy: f32, z: i32| cam.project(x + dx, y + dy, base + z);
    let (hx, hy) = (0.42, 0.42);
    let pole = palette::rgb(0xe8, 0xe8, 0xe8);
    // Back poles first, then the table, then the roof over the top.
    for (dx, dy) in [(-hx, -hy), (hx, -hy), (-hx, hy), (hx, hy)] {
        fb.line(p(dx, dy, 0), p(dx, dy, 13), pole);
    }
    iso_box(fb, cam, (x - 0.30, y - 0.1, x + 0.30, y + 0.28), base, 0, 5, palette::rgb(0xb8, 0x90, 0x60));
    let apex = p(0.0, 0.0, 19);
    let c = [p(-hx, -hy, 13), p(hx, -hy, 13), p(hx, hy, 13), p(-hx, hy, 13)];
    fb.fill_poly(&[apex, c[2], c[3]], palette::shade(a, 0.86));
    fb.fill_poly(&[apex, c[1], c[2]], palette::shade(b, 0.7));
    // Stripes on the visible faces.
    for k in 1..4 {
        let f = k as f32 / 4.0;
        let l0 = (c[3].0 + (c[2].0 - c[3].0) * f, c[3].1 + (c[2].1 - c[3].1) * f);
        fb.line(apex, l0, if k % 2 == 0 { palette::shade(b, 0.9) } else { palette::shade(a, 0.7) });
    }
    fb.line(c[3], c[2], palette::shade(a, 0.6));
    fb.line(c[2], c[1], palette::shade(b, 0.55));
}

/// A grill with embers and a thread of smoke.
pub fn grill(fb: &mut Framebuffer, cam: &Camera, x: f32, y: f32, level: u8, t: f32) {
    let base = level as i32 * crate::iso::height_unit();
    let (gx, gy) = cam.project(x, y, base);
    let (gx, gy) = (gx as i32, gy as i32);
    let steel = palette::rgb(0x2c, 0x2c, 0x34);
    fb.fill_rect(gx - 3, gy - 6, 7, 3, steel);
    fb.fill_rect(gx - 3, gy - 6, 7, 1, palette::rgb(0x56, 0x56, 0x60));
    fb.put(gx - 2, gy - 3, steel);
    fb.put(gx + 2, gy - 3, steel);
    fb.put(gx - 2, gy - 2, steel);
    fb.put(gx + 2, gy - 2, steel);
    fb.put(gx - 1, gy - 7, palette::rgb(0xff, 0x6a, 0x1a));
    fb.put(gx + 1, gy - 7, palette::rgb(0xff, 0x9a, 0x30));
    // Smoke wavers upward and thins.
    for k in 0..9 {
        let sx = gx as f32 + ((k as f32) * 0.8 + t * 1.6).sin() * (1.0 + k as f32 * 0.25);
        let sy = (gy - 9 - k) as f32;
        fb.put_blended(sx as i32, sy as i32, palette::rgb(0xb8, 0xb8, 0xc0), 0.55 - k as f32 * 0.055);
    }
}

/// A parked pickup truck (about 17 x 9 px), nose toward `dir` (+1 right).
pub fn pickup(fb: &mut Framebuffer, cam: &Camera, x: f32, y: f32, level: u8, dir: i32, body: Color) {
    let base = level as i32 * crate::iso::height_unit();
    let (px, py) = cam.project(x, y, base);
    let (px, py) = (px as i32, py as i32);
    let mut q = |dx: i32, dy: i32, c: Color| fb.put(px + dx * dir, py + dy, c);
    let dark = palette::shade(body, 0.7);
    // Bed behind, cab in front.
    for dx in -8..=1 {
        q(dx, -3, if dx % 3 == 0 { dark } else { body });
        q(dx, -4, body);
    }
    for dx in 2..=7 {
        q(dx, -3, body);
        q(dx, -4, body);
        q(dx, -5, if dx < 6 { palette::rgb(0x8a, 0xb4, 0xd0) } else { body });
        q(dx, -6, if dx < 6 { palette::rgb(0x8a, 0xb4, 0xd0) } else { body });
    }
    for dx in -8..=7 {
        q(dx, -2, dark);
    }
    q(8, -3, palette::rgb(0xf0, 0xe8, 0xa0));
    for wx in [-5, 4] {
        q(wx, -1, pal::CAR_WHEEL);
        q(wx + 1, -1, pal::CAR_WHEEL);
        q(wx, 0, pal::CAR_WHEEL);
        q(wx + 1, 0, pal::CAR_WHEEL);
    }
}

/// A round lantern with a halo: `(x, y)` its centre. A lit one is emissive
/// (exact colour), so it survives the night tint.
pub fn lantern(fb: &mut Framebuffer, x: i32, y: i32, c: Color, lit: bool) {
    if lit {
        for dy in -3..=3i32 {
            for dx in -3..=3i32 {
                let d = ((dx * dx + dy * dy) as f32).sqrt();
                if d > 1.5 && d < 3.6 {
                    fb.put_blended(x + dx, y + dy, c, 0.16 * (1.0 - (d - 1.5) / 2.1));
                }
            }
        }
        fb.put(x, y - 1, palette::mix(c, palette::rgb(0xff, 0xf0, 0xc0), 0.7));
        fb.put(x - 1, y, c);
        fb.put(x, y, palette::mix(c, palette::rgb(0xff, 0xf0, 0xc0), 0.45));
        fb.put(x + 1, y, c);
        fb.put(x, y + 1, palette::shade(c, 0.85));
    } else {
        fb.put(x, y - 1, palette::shade(c, 0.8));
        fb.put(x - 1, y, palette::shade(c, 0.9));
        fb.put(x, y, c);
        fb.put(x + 1, y, palette::shade(c, 0.7));
        fb.put(x, y + 1, palette::shade(c, 0.6));
    }
}
