//! Fireworks (B62, B212 round 2).
//!
//! A show is drawn at its real size over its site. Real display shells break at
//! 100-350 m and open 80-250 m wide (3" to 10" calibres); the scene gives the
//! site's screen point and how many screen pixels a metre of height is there
//! (`Show::ppm`, from the room above the site), so a big show over the river is
//! big on screen and a far one is small.
//!
//! What the eye checks, and how it is kept honest:
//! * Shells burn out in the air (2-4 s; willow trails fade before the ground):
//!   no spark is drawn within `FLOOR_M` of the ground, and every spark fades
//!   out over the `FADE_M` above that.
//! * What stands in front hides the show: the scene hands a per-column skyline
//!   of the buildings between the camera and the site (`ShowMask::occ`).
//! * The water shows a reflection, the land does not (`ShowMask::water`).
//! * Each shell leaves a smoke puff that drifts downwind, grows, thins and
//!   glows in the colour of the shells that open beside it.
//! * The last `FINALE_SECS` are a finale: a fast salvo of the biggest shells.

use super::Light;
use crate::framebuffer::{Framebuffer, Rect};
use crate::palette::{self, Color};
use crate::tex;

/// Where a show goes up and how big it is on screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Show {
    /// Screen x of the launch point and screen y of the ground there.
    pub cx: f32,
    pub ground_y: f32,
    /// Horizontal spread of the bursts, px.
    pub span: f32,
    /// True over water: the bursts are mirrored in it (where the mask says water).
    pub water: bool,
    /// Screen pixels per metre of height at the site.
    pub ppm: f32,
    /// Smoke drift on screen, px per second (downwind).
    pub wind: (f32, f32),
    /// Shell rate, 1 = a city display. A long hanabi or a town under private
    /// firework limits fires fewer.
    pub rate: f32,
}

impl Show {
    /// A show over a site at screen (`cx`, `ground_y`). The highest shell
    /// (`TOP_M` with its spread) just fits under the top of the frame.
    pub fn at(cx: f32, ground_y: f32, span: f32, water: bool) -> Self {
        let ppm = ((ground_y - 24.0) / TOP_M).max(0.2);
        Self { cx, ground_y, span, water, ppm, wind: (0.0, 0.0), rate: 1.0 }
    }

    fn floor_y(&self) -> f32 {
        self.ground_y - FLOOR_M * self.ppm
    }
}

/// What hides the show and what mirrors it, in screen pixels, built once per
/// site by the scene.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ShowMask {
    /// First column of `occ`.
    pub x0: i32,
    /// Per column: the top screen y of the buildings in front of the site
    /// (`i16::MAX` where nothing stands in front).
    pub occ: Vec<i16>,
    /// The reflection band: rows `wy0..wy0 + wh`, columns `x0..x0 + occ.len()`,
    /// true where the ground there is water.
    pub wy0: i32,
    pub wh: i32,
    pub water: Vec<bool>,
}

impl ShowMask {
    #[inline]
    fn hidden(&self, x: i32, y: i32) -> bool {
        let i = x - self.x0;
        i >= 0 && (i as usize) < self.occ.len() && y >= i32::from(self.occ[i as usize])
    }
    #[inline]
    fn wet(&self, x: i32, y: i32) -> bool {
        let (i, j) = (x - self.x0, y - self.wy0);
        if i < 0 || j < 0 || j >= self.wh || i as usize >= self.occ.len() {
            return false;
        }
        self.water[j as usize * self.occ.len() + i as usize]
    }
}

/// Seconds a show runs once begun (a city display; hanabi run longer).
pub const SHOW_SECS: f32 = 1200.0;
/// The highest shell's break plus its spread, metres: the frame is fitted to it.
const TOP_M: f32 = 470.0;
/// No spark below this height (m); sparks fade out over `FADE_M` above it.
const FLOOR_M: f32 = 45.0;
const FADE_M: f32 = 45.0;
/// Seconds between shells at rate 1 (a busy city display: ~75 a minute).
const PERIOD: f32 = 0.8;
/// The climb, seconds (the screen's; a real 6" shell takes ~3 s).
const RISE: f32 = 1.2;
/// The longest a shell burns once open (willow).
const LIFE: f32 = 4.0;
/// The finale: this many shells in the last `FINALE_SECS`.
const FINALE_N: i32 = 40;
const FINALE_SECS: f32 = 13.0;
/// Every `SMOKE_EVERY`th shell leaves a puff that lasts `SMOKE_SECS`.
const SMOKE_EVERY: i32 = 4;
const SMOKE_SECS: f32 = 26.0;

/// Calibres: break height and burst radius, metres (3", 4", 5", 6", 8", 10").
const CAL: [(f32, f32); 6] = [(110.0, 42.0), (150.0, 55.0), (185.0, 68.0), (220.0, 80.0), (275.0, 100.0), (330.0, 125.0)];

pub(crate) fn hsh(a: u32, b: u32) -> f32 {
    tex::hash1(a.wrapping_mul(0x9E37_79B1) ^ b.wrapping_mul(0x85EB_CA6B).rotate_left(7))
}

fn period(rate: f32) -> f32 {
    PERIOD / rate.clamp(0.2, 2.0)
}

fn main_count(dur: f32, per: f32) -> i32 {
    (((dur - FINALE_SECS).max(0.0)) / per) as i32
}

/// The shell numbers that can be in the air (or still smoking, with `smoke`)
/// at `t`: the regular ones around `t`, then the whole finale salvo (its shells
/// are closer than the regular period, so they cannot be found by dividing).
fn burst_indices(t: f32, dur: f32, per: f32, smoke: bool) -> impl Iterator<Item = i32> {
    let main = main_count(dur, per);
    let back = RISE + if smoke { SMOKE_SECS } else { LIFE };
    let first = ((t - back) / per).floor() as i32 - 2;
    let last = ((t / per).ceil() as i32 + 1).min(main - 1);
    let fin0 = dur - FINALE_SECS;
    let finale = if t >= fin0 - 1.0 && t <= dur + back + 1.0 { main..main + FINALE_N } else { 0..0 };
    (first.max(0)..=last).chain(finale)
}

/// Start time of shell `i`, or `None` past the end of the show.
fn burst_start(i: i32, dur: f32, per: f32, seed: u32) -> Option<f32> {
    let main = main_count(dur, per);
    if i < 0 {
        return None;
    }
    if i < main {
        Some(i as f32 * per + hsh(seed, i as u32) * per * 0.6)
    } else {
        let k = i - main;
        (k < FINALE_N).then(|| dur - FINALE_SECS + k as f32 * (FINALE_SECS - LIFE) / FINALE_N as f32 + hsh(seed, 77 + i as u32) * 0.15)
    }
}

/// Shell colours from real pyrotechnic chemistry (B212): strontium red, copper
/// blue, barium green, calcium orange, sodium gold, strontium+copper violet,
/// magnesium/aluminium white.
const PALETTES: [(Color, Color); 7] = [
    (palette::rgb(0xff, 0x5a, 0x4a), palette::rgb(0xff, 0xc8, 0x60)),
    (palette::rgb(0x58, 0xa8, 0xff), palette::rgb(0xe8, 0xf4, 0xff)),
    (palette::rgb(0x6a, 0xff, 0x8a), palette::rgb(0xff, 0xf0, 0x80)),
    (palette::rgb(0xff, 0x8a, 0x28), palette::rgb(0xff, 0xd0, 0x90)),
    (palette::rgb(0xff, 0xd0, 0x50), palette::rgb(0xff, 0x9a, 0x30)),
    (palette::rgb(0xb0, 0x80, 0xff), palette::rgb(0x70, 0xe0, 0xff)),
    (palette::rgb(0xff, 0xff, 0xff), palette::rgb(0xff, 0xe0, 0x90)),
];

/// One shell's fixed facts.
struct Shell {
    lx: f32,
    bx: f32,
    by: f32,
    r: f32,
    kind: u32,
    c1: Color,
    c2: Color,
    h: u32,
}

fn shell(s: &Show, i: i32, dur: f32, per: f32, seed: u32) -> Shell {
    let h = seed ^ (i as u32).wrapping_mul(0x2545_F491);
    let finale = i >= main_count(dur, per);
    // Most shells are the small and middle calibres; the finale fires the big ones.
    let u = hsh(h, 6);
    let cal = if finale { if u < 0.3 { 4 } else { 5 } } else { (u.sqrt() * 6.0) as usize }.min(CAL.len() - 1);
    let (hm, rm) = CAL[cal];
    let hm = hm * (0.92 + hsh(h, 3) * 0.16);
    let lx = s.cx + (hsh(h, 1) - 0.5) * s.span * 0.5;
    let bx = s.cx + (hsh(h, 2) - 0.5) * s.span;
    let (c1, c2) = PALETTES[(hsh(h, 4) * PALETTES.len() as f32) as usize % PALETTES.len()];
    let kind = (hsh(h, 5) * 5.0) as u32 % 5;
    Shell { lx, bx, by: s.ground_y - hm * s.ppm, r: rm * s.ppm, kind, c1, c2, h }
}

/// (sparks, gravity m/s^2 at the screen's pace, trail length, burn seconds).
fn kind_params(kind: u32) -> (f32, f32, usize, f32) {
    match kind {
        0 => (1.0, 7.0, 6, 2.6),  // peony
        1 => (0.9, 6.0, 8, 2.9),  // chrysanthemum
        2 => (0.75, 9.0, 12, LIFE), // willow: gold, long falling trails
        3 => (0.6, 6.0, 5, 2.4),  // ring
        _ => (0.55, 8.0, 8, 2.8), // palm: eight fat arms
    }
}

fn smoke_puff(s: &Show, sh: &Shell, a: f32) -> (f32, f32, f32, f32) {
    // It drifts downwind, rises a little (warm), grows and thins.
    let x = sh.bx + s.wind.0 * a;
    let y = sh.by + s.wind.1 * a - 0.35 * s.ppm * a;
    let r = sh.r * (0.42 + 0.018 * a);
    let k = (1.0 - a / SMOKE_SECS).clamp(0.0, 1.0) * (a / 1.5).min(1.0);
    (x, y, r, k)
}

/// The screen box a show can paint into (for damage).
pub fn show_bounds(s: &Show) -> Rect {
    let r = CAL[CAL.len() - 1].1 * s.ppm * 1.15 + 8.0;
    let drift = (s.wind.0.abs() + s.wind.1.abs()) * SMOKE_SECS;
    Rect::new(
        (s.cx - s.span * 0.5 - r - drift) as i32,
        (s.ground_y - TOP_M * s.ppm - 8.0 - drift) as i32,
        (s.cx + s.span * 0.5 + r + drift) as i32 + 1,
        (s.ground_y + if s.water { TOP_M * s.ppm * 0.24 } else { 8.0 }) as i32,
    )
}

/// The screen boxes the show paints into at `t`: each climbing shell's head,
/// each open burst (down to where its sparks burn out), its reflection, the
/// flashes it lights and the smoke it left. Far smaller than [`show_bounds`].
pub fn show_rects(s: &Show, t: f32, dur: f32, seed: u32) -> Vec<Rect> {
    let mut out = Vec::new();
    let per = period(s.rate);
    let floor = s.floor_y();
    for i in burst_indices(t, dur, per, true) {
        let Some(t0) = burst_start(i, dur, per, seed) else { continue };
        let age = t - t0;
        if age < 0.0 || age > RISE + SMOKE_SECS {
            continue;
        }
        let sh = shell(s, i, dur, per, seed);
        if age < RISE {
            let (x0, y0, x1, y1) = rise_seg(s, &sh, age);
            out.push(Rect::new(x0.min(x1) as i32 - 8, y1.min(y0) as i32 - 6, x0.max(x1) as i32 + 9, y1.max(y0) as i32 + 6));
            continue;
        }
        let a = age - RISE;
        if i.rem_euclid(SMOKE_EVERY) == 0 {
            let (x, y, r, k) = smoke_puff(s, &sh, a);
            if k > 0.0 {
                out.push(Rect::new((x - r) as i32 - 1, (y - r * 0.7) as i32 - 1, (x + r) as i32 + 2, (y + r * 0.7) as i32 + 2));
            }
        }
        if a > LIFE {
            continue;
        }
        let r = sh.r * 1.1 + 8.0;
        let (_, g, _, _) = kind_params(sh.kind);
        let drop = g * s.ppm * a * a;
        let bottom = (sh.by + r * 0.84 + drop + 8.0).min(floor + 4.0);
        out.push(Rect::new((sh.bx - r) as i32, (sh.by - r * 0.84 - 8.0) as i32, (sh.bx + r) as i32 + 1, bottom as i32 + 1));
        if s.water {
            let top = s.ground_y + (s.ground_y - bottom) * REFLECT;
            let bot = s.ground_y + (s.ground_y - (sh.by - r * 0.84)) * REFLECT;
            out.push(Rect::new((sh.bx - r) as i32, top as i32 - 1, (sh.bx + r) as i32 + 1, bot as i32 + 3));
        }
        if a < FLASH_SECS {
            for l in flash_lights(s, &sh, a) {
                out.push(l.bounds());
            }
        }
    }
    out
}

const REFLECT: f32 = 0.22;
const FLASH_SECS: f32 = 1.4;

fn rise_seg(s: &Show, sh: &Shell, age: f32) -> (f32, f32, f32, f32) {
    let u = age / RISE;
    let ee = |u: f32| 1.0 - (1.0 - u.max(0.0)) * (1.0 - u.max(0.0));
    let (e1, e0) = (ee(u), ee(u - 0.25));
    let y1 = s.ground_y + (sh.by - s.ground_y) * e1;
    let y0 = s.ground_y + (sh.by - s.ground_y) * e0;
    (sh.lx + (sh.bx - sh.lx) * e0, y0, sh.lx + (sh.bx - sh.lx) * e1, y1)
}

/// The lights a burst casts: the sky round it, and the walls, streets and water
/// under it (in the shell's colour).
fn flash_lights(s: &Show, sh: &Shell, a: f32) -> [Light; 2] {
    let k = (-a * 1.9).exp() * 0.95 + if a < 0.12 { 0.5 } else { 0.0 };
    let tint = |c: Color| {
        [
            palette::r(c) as f32 / 255.0 * 0.8 + 0.25,
            palette::g(c) as f32 / 255.0 * 0.8 + 0.25,
            palette::b(c) as f32 / 255.0 * 0.8 + 0.25,
        ]
    };
    [
        Light { x: sh.bx, y: sh.by, r: (sh.r * 0.9).min(220.0), rgb: tint(sh.c1), k: k * 0.8 },
        Light { x: sh.bx, y: s.ground_y - 25.0 * s.ppm, r: (sh.r * 1.1).clamp(60.0, 260.0), rgb: tint(sh.c1), k: k * 1.1 },
    ]
}

/// Paint the show at `t` seconds in, pushing the lights it casts. `mask` hides
/// what stands in front and says where the water is. Returns true when
/// anything is in the air or smoking.
pub fn draw_show(
    fb: &mut Framebuffer,
    s: &Show,
    mask: Option<&ShowMask>,
    t: f32,
    dur: f32,
    seed: u32,
    lights: &mut Vec<Light>,
) -> bool {
    let empty = ShowMask::default();
    let mask = mask.unwrap_or(&empty);
    let per = period(s.rate);
    let mut any = false;
    // Smoke first: it hangs behind the fresh bursts. A puff glows in the colour
    // of the shells that open beside it.
    let fresh: Vec<Shell> = burst_indices(t, dur, per, false)
        .filter_map(|i| {
            let t0 = burst_start(i, dur, per, seed)?;
            let a = t - t0 - RISE;
            (0.0..FLASH_SECS).contains(&a).then(|| shell(s, i, dur, per, seed))
        })
        .collect();
    for i in burst_indices(t, dur, per, true) {
        if i.rem_euclid(SMOKE_EVERY) != 0 {
            continue;
        }
        let Some(t0) = burst_start(i, dur, per, seed) else { continue };
        let a = t - t0 - RISE;
        if !(0.0..SMOKE_SECS).contains(&a) {
            continue;
        }
        let sh = shell(s, i, dur, per, seed);
        let (x, y, r, k) = smoke_puff(s, &sh, a);
        let mut glow = [0.0f32; 3];
        let mut gk = 0.0f32;
        for f in &fresh {
            let d = ((f.bx - x).powi(2) + (f.by - y).powi(2)).sqrt();
            let near = (1.0 - d / (f.r * 2.2 + r)).clamp(0.0, 1.0);
            if near > 0.0 {
                gk += near;
                glow[0] += palette::r(f.c1) as f32 * near;
                glow[1] += palette::g(f.c1) as f32 * near;
                glow[2] += palette::b(f.c1) as f32 * near;
            }
        }
        let gk1 = gk.min(1.0);
        let base = [0x8a as f32, 0x86 as f32, 0x90 as f32];
        let col = if gk > 0.0 {
            [0, 1, 2].map(|c| base[c] + (glow[c] / gk - base[c]) * gk1 * 0.8)
        } else {
            base
        };
        any = true;
        smoke_disc(fb, mask, s.floor_y() as i32, x, y, r, k * (0.10 + 0.16 * gk1), palette::rgb(col[0] as u8, col[1] as u8, col[2] as u8), sh.h);
    }
    for i in burst_indices(t, dur, per, false) {
        let Some(t0) = burst_start(i, dur, per, seed) else { continue };
        let age = t - t0;
        if age < 0.0 || age > RISE + LIFE {
            continue;
        }
        any = true;
        let sh = shell(s, i, dur, per, seed);
        if age < RISE {
            // The shell climbs on a fading trail of gold sparks.
            let u = age / RISE;
            for k in 0..10 {
                let uu = (u - k as f32 * 0.022).max(0.0);
                let ee = 1.0 - (1.0 - uu) * (1.0 - uu);
                let x = sh.lx + (sh.bx - sh.lx) * ee + ((k as f32 * 7.0 + age * 40.0).sin()) * 0.8;
                let y = s.ground_y + (sh.by - s.ground_y) * ee;
                let a = (1.0 - k as f32 / 10.0) * 0.85;
                if !mask.hidden(x as i32, y as i32) {
                    fb.put_blended(x as i32, y as i32, palette::rgb(0xff, 0xd8, 0x90), a);
                }
                if k < 2 && !mask.hidden(x as i32 + 1, y as i32) {
                    fb.put_blended(x as i32 + 1, y as i32, palette::rgb(0xff, 0xf0, 0xc0), a * 0.6);
                }
            }
            continue;
        }
        let a = age - RISE;
        burst(fb, s, mask, &sh, a);
        if a < FLASH_SECS {
            lights.extend(flash_lights(s, &sh, a));
        }
    }
    any
}

/// A soft round puff, flattened a little (seen at a slant), behind what stands
/// in front.
#[allow(clippy::too_many_arguments)]
fn smoke_disc(fb: &mut Framebuffer, mask: &ShowMask, floor: i32, cx: f32, cy: f32, r: f32, k: f32, c: Color, h: u32) {
    if k <= 0.004 || r < 2.0 {
        return;
    }
    let clip = fb.clip();
    let ry = r * 0.7;
    let (x0, x1) = (((cx - r) as i32).max(clip.x0), ((cx + r) as i32 + 1).min(clip.x1));
    let (y0, y1) = (((cy - ry) as i32).max(clip.y0), ((cy + ry) as i32 + 1).min(clip.y1));
    for y in y0..y1 {
        let dy = (y as f32 - cy) / ry;
        for x in x0..x1 {
            let dx = (x as f32 - cx) / r;
            let d2 = dx * dx + dy * dy;
            if d2 >= 1.0 || y >= floor || mask.hidden(x, y) {
                continue;
            }
            // Billows: a coarse noise on the edge so a puff is not a disc.
            let n = tex::hash2(x >> 3, y >> 3, h) * 0.35;
            let f = (1.0 - d2 - n).max(0.0);
            if f <= 0.0 {
                continue;
            }
            fb.put_blended(x, y, c, (f * k).min(0.5));
        }
    }
}

fn burst(fb: &mut Framebuffer, s: &Show, mask: &ShowMask, sh: &Shell, a: f32) {
    // How far out a spark has flown after `a` seconds: fast, then easing.
    let reach = |a: f32| 1.0 - (-3.1 * a).exp();
    let (nk, g, tail, life) = kind_params(sh.kind);
    if a > life {
        return;
    }
    let n = ((sh.r * 0.95 * nk) as usize).clamp(40, 240);
    let n = if sh.kind == 4 { n / 8 * 8 } else { n };
    let grav = g * s.ppm;
    let floor = s.floor_y();
    let fade_px = FADE_M * s.ppm;
    // Big shells up close get fat 3x3 heads; far ones 2x2.
    let fat = sh.r > 90.0;
    let fade = |a: f32| (1.0 - a / life).clamp(0.0, 1.0);
    let h = sh.h;
    let fl = floor as i32;
    let put = |fb: &mut Framebuffer, x: i32, y: i32, c: Color, k: f32| {
        if y < fl && !mask.hidden(x, y) {
            fb.put_blended(x, y, c, k);
        }
    };
    for i in 0..n {
        let ang = match sh.kind {
            3 => i as f32 / n as f32 * std::f32::consts::TAU,
            4 => (i % 8) as f32 / 8.0 * std::f32::consts::TAU + (i / 8) as f32 * 0.02 - 0.08,
            _ => i as f32 / n as f32 * std::f32::consts::TAU + hsh(h, 300 + i as u32) * 0.4,
        };
        let sp = match sh.kind {
            3 => 1.0,
            4 => 0.4 + (i / 8) as f32 / (n / 8).max(1) as f32 * 0.65,
            _ => 0.62 + hsh(h, 400 + i as u32) * 0.46,
        };
        let col = if sh.kind == 2 {
            palette::rgb(0xff, 0xcc, 0x58)
        } else if i % 3 == 0 {
            sh.c2
        } else {
            sh.c1
        };
        for k in 0..=tail {
            let aa = a - k as f32 * 0.045;
            if aa < 0.0 {
                break;
            }
            let rr = sh.r * sp * reach(aa);
            let x = sh.bx + ang.cos() * rr;
            // Seen at a slant: slightly flattened; gravity drags every spark down.
            let y = sh.by + ang.sin() * rr * 0.82 + grav * aa * aa;
            // Burnt out before the ground: nothing below the floor, a fade above it.
            if y >= floor {
                continue;
            }
            let alt = ((floor - y) / fade_px).clamp(0.0, 1.0);
            let (ix, iy) = (x as i32, y as i32);
            let f = fade(aa) * alt;
            let tailk = 1.0 - k as f32 / (tail as f32 + 1.0);
            let hot = palette::mix(col, palette::rgb(0xff, 0xff, 0xf0), (1.0 - aa * 2.5).clamp(0.0, 1.0));
            let c = palette::mix(hot, palette::rgb(0xd0, 0x40, 0x20), ((aa - life * 0.55) / (life * 0.45)).clamp(0.0, 1.0));
            let tw = if aa > life * 0.6 && tex::hash2(i as i32, (aa * 18.0) as i32, h) < 0.4 { 0.2 } else { 1.0 };
            let cov = (f * tailk * tw).clamp(0.0, 1.0);
            if cov <= 0.01 {
                continue;
            }
            put(fb, ix, iy, c, (cov * 1.15).min(1.0));
            put(fb, ix + 1, iy, c, (cov * 0.9).min(1.0));
            // A continuous trail: fill halfway back to the previous sample.
            if k >= 1 {
                let ab = aa + 0.0225;
                let rb = sh.r * sp * reach(ab);
                let xb = sh.bx + ang.cos() * rb;
                let yb = sh.by + ang.sin() * rb * 0.82 + grav * ab * ab;
                put(fb, ((x + xb) * 0.5) as i32, ((y + yb) * 0.5) as i32, c, (cov * 0.8).min(1.0));
            }
            if k < 2 {
                put(fb, ix, iy + 1, c, (cov * 0.9).min(1.0));
                put(fb, ix + 1, iy + 1, c, (cov * 0.7).min(1.0));
                if fat {
                    for (hx, hy) in [(2, 0), (2, 1), (0, 2), (1, 2), (2, 2)] {
                        put(fb, ix + hx, iy + hy, c, (cov * 0.75).min(1.0));
                    }
                }
                let e = if fat { 3 } else { 2 };
                for (hx, hy) in [(-1, 0), (e, 0), (0, -1), (1, -1), (0, e), (1, e)] {
                    put(fb, ix + hx, iy + hy, c, cov * 0.22);
                }
            }
            // Over water only: a squashed, fainter mirror below the shore line.
            if s.water && k <= 1 {
                let ry = (s.ground_y + (s.ground_y - y) * REFLECT) as i32;
                if mask.wet(ix, ry) {
                    fb.put_blended(ix, ry, c, cov * 0.3);
                    fb.put_blended(ix, ry + 1, c, cov * 0.16);
                }
            }
        }
    }
    // The pop: a bright disc that shrinks away.
    if a < 0.14 {
        let rr = (7.0 + sh.r * 0.03) * (1.0 - a / 0.14);
        let m = rr.ceil() as i32;
        for dy in -m..=m {
            for dx in -m..=m {
                let d = ((dx * dx + dy * dy) as f32).sqrt();
                let (x, y) = (sh.bx as i32 + dx, sh.by as i32 + dy);
                if d <= rr {
                    put(fb, x, y, palette::rgb(0xff, 0xf8, 0xe0), 1.0 - d / (rr + 1.0) * 0.4);
                }
            }
        }
    }
}

// ---- private rockets (New Year) ----------------------------------------------

/// Private rockets: each slot fires a small rocket every `PRIV_PERIOD` s from
/// a house, to 40-70 m, opening 6-14 m wide (consumer rockets). `density` 1 is
/// the custom in full; Germany's firework-free zones and the Dutch limits
/// mean fewer (world::customs::private_rockets).
const PRIV_SLOTS: f32 = 16.0;
const PRIV_PERIOD: f32 = 6.5;
const PRIV_RISE: f32 = 0.9;
const PRIV_LIFE: f32 = 1.9;

fn private_rocket(sites: &[(f32, f32)], k: u32, cycle: i32, seed: u32) -> (Show, Shell) {
    let h = seed ^ k.wrapping_mul(0x51ED_270B) ^ (cycle as u32).wrapping_mul(0x2C1B_3C6D);
    let (gx, gy) = sites[(hsh(h, 1) * sites.len() as f32) as usize % sites.len()];
    let s = Show::at(gx, gy, 0.0, false);
    let hm = 40.0 + hsh(h, 2) * 30.0;
    let rm = 6.0 + hsh(h, 3) * 8.0;
    let (c1, c2) = PALETTES[(hsh(h, 4) * PALETTES.len() as f32) as usize % PALETTES.len()];
    let sh = Shell { lx: gx, bx: gx + (hsh(h, 5) - 0.5) * 12.0, by: gy - hm * s.ppm, r: rm * s.ppm, kind: if hsh(h, 6) < 0.5 { 0 } else { 3 }, c1, c2, h };
    (s, sh)
}

fn private_each(sites: &[(f32, f32)], t: f32, density: f32, seed: u32, mut f: impl FnMut(&Show, &Shell, f32)) {
    if sites.is_empty() || density <= 0.0 {
        return;
    }
    let n = (PRIV_SLOTS * density.clamp(0.0, 1.0)).round() as u32;
    for k in 0..n {
        let off = hsh(seed ^ 0x9917, k) * PRIV_PERIOD;
        let tt = t - off;
        if tt < 0.0 {
            continue;
        }
        let cycle = (tt / PRIV_PERIOD).floor() as i32;
        let age = tt - cycle as f32 * PRIV_PERIOD;
        if age > PRIV_RISE + PRIV_LIFE {
            continue;
        }
        let (s, sh) = private_rocket(sites, k, cycle, seed);
        f(&s, &sh, age);
    }
}

/// Paint the private rockets at `t` s into the show.
pub fn draw_private(fb: &mut Framebuffer, sites: &[(f32, f32)], t: f32, density: f32, seed: u32, lights: &mut Vec<Light>) {
    let empty = ShowMask::default();
    private_each(sites, t, density, seed, |s, sh, age| {
        if age < PRIV_RISE {
            let (x0, y0, x1, y1) = rise_seg_t(s, sh, age / PRIV_RISE);
            fb.put_blended(x1 as i32, y1 as i32, palette::rgb(0xff, 0xe0, 0xa0), 0.9);
            fb.put_blended(x0 as i32, y0 as i32, palette::rgb(0xff, 0xc0, 0x70), 0.4);
        } else {
            let a = (age - PRIV_RISE) * (2.6 / PRIV_LIFE);
            burst(fb, s, &empty, sh, a);
            if a < 0.6 {
                lights.push(Light { x: sh.bx, y: sh.by, r: (sh.r * 3.0).clamp(30.0, 90.0), rgb: [0.6, 0.55, 0.5], k: (1.0 - a / 0.6) * 0.5 });
            }
        }
    });
}

/// The boxes the private rockets paint at `t`.
pub fn private_rects(sites: &[(f32, f32)], t: f32, density: f32, seed: u32) -> Vec<Rect> {
    let mut out = Vec::new();
    private_each(sites, t, density, seed, |s, sh, age| {
        if age < PRIV_RISE {
            let (x0, y0, x1, y1) = rise_seg_t(s, sh, age / PRIV_RISE);
            out.push(Rect::new(x0.min(x1) as i32 - 3, y0.min(y1) as i32 - 3, x0.max(x1) as i32 + 4, y0.max(y1) as i32 + 4));
        } else {
            let r = sh.r * 1.2 + 6.0;
            out.push(Rect::new((sh.bx - r) as i32, (sh.by - r) as i32, (sh.bx + r) as i32 + 1, (sh.by + r + 20.0 * s.ppm) as i32 + 1));
            out.push(Light { x: sh.bx, y: sh.by, r: (sh.r * 3.0).clamp(30.0, 90.0), rgb: [0.0; 3], k: 1.0 }.bounds());
        }
    });
    out
}

fn rise_seg_t(s: &Show, sh: &Shell, u: f32) -> (f32, f32, f32, f32) {
    let ee = |u: f32| 1.0 - (1.0 - u.max(0.0)) * (1.0 - u.max(0.0));
    let (e1, e0) = (ee(u), ee(u - 0.2));
    (sh.lx + (sh.bx - sh.lx) * e0, s.ground_y + (sh.by - s.ground_y) * e0, sh.lx + (sh.bx - sh.lx) * e1, s.ground_y + (sh.by - s.ground_y) * e1)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every shell in the air (or smoking) at `t` is one the draw and damage
    /// loops visit, finale salvo included, for a city show and a long hanabi.
    #[test]
    fn every_airborne_burst_is_visited_in_the_finale() {
        for (dur, rate) in [(SHOW_SECS, 1.0), (3600.0, 0.55), (900.0, 1.0)] {
            let per = period(rate);
            for step in 0..((dur + 40.0) / 0.25) as i32 {
                let t = step as f32 * 0.25;
                let seen: Vec<i32> = burst_indices(t, dur, per, true).collect();
                let seen_air: Vec<i32> = burst_indices(t, dur, per, false).collect();
                for i in 0..(dur / per) as i32 + FINALE_N + 4 {
                    let Some(t0) = burst_start(i, dur, per, 7) else { continue };
                    let age = t - t0;
                    if (0.0..=RISE + LIFE).contains(&age) {
                        assert!(seen_air.contains(&i), "shell {i} (age {age}) airborne at t={t} never drawn");
                    }
                    if (0.0..=RISE + SMOKE_SECS).contains(&age) {
                        assert!(seen.contains(&i), "shell {i} smoke at t={t} never drawn");
                    }
                }
            }
        }
    }

    #[test]
    fn shells_open_at_real_heights_and_burn_out_above_the_ground() {
        let s = Show::at(1000.0, 1100.0, 600.0, true);
        let dur = SHOW_SECS;
        let per = period(1.0);
        for i in 0..400 {
            let sh = shell(&s, i, dur, per, 3);
            let hm = (s.ground_y - sh.by) / s.ppm;
            let rm = sh.r / s.ppm;
            assert!((100.0..=365.0).contains(&hm), "break height {hm} m");
            assert!((40.0..=126.0).contains(&rm), "radius {rm} m");
            assert!(sh.by - sh.r * 0.82 > 0.0, "fits the frame");
        }
        // Everything drawn is above the floor: paint a whole show into a frame
        // and look at the rows under the floor (no water mask: no reflection).
        let mut fb = Framebuffer::new(2000, 1300);
        let m = ShowMask::default();
        for i in 0..300 {
            let sh = shell(&s, i, dur, per, 3);
            for k in 0..40 {
                burst(&mut fb, &s, &m, &sh, k as f32 * 0.1);
            }
            let (x, y, r, k) = smoke_puff(&s, &sh, (i % 30) as f32);
            smoke_disc(&mut fb, &m, s.floor_y() as i32, x, y, r, k * 0.3, palette::rgb(0x90, 0x90, 0x90), 1);
        }
        let floor = s.floor_y() as i32;
        let below = (floor..1300).flat_map(|y| (0..2000).map(move |x| (x, y))).filter(|&(x, y)| fb.px()[fb.index(x, y)] != 0).count();
        assert_eq!(below, 0, "no spark or smoke below the floor row {floor}");
    }

    #[test]
    fn buildings_in_front_hide_the_show_and_land_has_no_reflection() {
        let s = Show { wind: (0.0, 0.0), ..Show::at(600.0, 900.0, 400.0, true) };
        // A wall in front covering columns 0..1200 from y = 500 down.
        let mask = ShowMask { x0: 0, occ: vec![500; 1200], wy0: 900, wh: 200, water: vec![false; 1200 * 200] };
        let mut fb = Framebuffer::new(1200, 1200);
        let mut lights = Vec::new();
        for k in 0..200 {
            draw_show(&mut fb, &s, Some(&mask), k as f32 * 0.9 + 20.0, SHOW_SECS, 5, &mut lights);
        }
        let lit = |y0: i32, y1: i32| (y0..y1).flat_map(|y| (0..1200).map(move |x| (x, y))).filter(|&(x, y)| fb.px()[fb.index(x, y)] != 0).count();
        assert!(lit(0, 500) > 1000, "the show above the wall is drawn");
        assert_eq!(lit(500, 1200), 0, "nothing through the wall, no reflection on land");
    }

    #[test]
    fn the_finale_is_a_fast_salvo_of_big_shells() {
        let dur = SHOW_SECS;
        let per = period(1.0);
        let s = Show::at(1000.0, 1100.0, 600.0, false);
        let main = main_count(dur, per);
        let in_air = |t: f32| burst_indices(t, dur, per, false).filter(|&i| burst_start(i, dur, per, 1).is_some_and(|t0| (0.0..RISE + 2.5).contains(&(t - t0)))).count();
        assert!(in_air(dur - 6.0) >= 2 * in_air(dur * 0.5), "finale {} vs mid {}", in_air(dur - 6.0), in_air(dur * 0.5));
        let mean_r = |r: std::ops::Range<i32>| r.clone().map(|i| shell(&s, i, dur, per, 1).r).sum::<f32>() / r.len() as f32;
        assert!(mean_r(main..main + FINALE_N) > mean_r(0..main.min(300)) * 1.2);
    }
}
