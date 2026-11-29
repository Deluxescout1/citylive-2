//! B117 (D116): visible light pollution over a Metropolis (4,000+ residents).
//!
//! Pure numbers plus one blend loop. [`CityGlow`] is what the host (present)
//! builds once a minute from the sim — population, lamp stage shares, where
//! downtown sits on the screen — and hands to the sky draw:
//!
//! * a soft glow dome low over the lit part of downtown ([`draw_dome`]),
//! * a local star / Milky Way fade ([`CityGlow::star_fade`]),
//! * the colour and strength the cloud undersides pick up
//!   ([`CityGlow::cloud_k`]).
//!
//! Everything is zero below 4,000 residents and by day, and rises smoothly
//! from there (no pop on the frame the city crosses the threshold).

use render::{Framebuffer, palette};

use crate::SkyState;

/// The Metropolis threshold (matches `sim::Era::from_population`).
pub const METROPOLIS_POP: u32 = 4_000;

/// Street-lamp stage shares (gas, sodium, LED), summing to 1.
pub type LampShares = [f32; 3];

/// What the sky needs to know about the city's light, per minute.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CityGlow {
    /// 0..1 overall: population ramp x night gate x small-hours dimming.
    pub strength: f32,
    /// 0..1 population ramp alone (0 below 4,000), no hour or night gate:
    /// scales how much the countryside's star fade relaxes.
    pub ramp: f32,
    /// The lamp colour (RGB) blended from the stage shares.
    pub colour: u32,
    /// Downtown's x on the sky band, as a fraction of its width.
    pub centre: f32,
    /// Gaussian sigma of the dome, fraction of the band width.
    pub spread: f32,
    /// 0..1: overcast, rain or snow (a city glows most under a lid).
    pub weather: f32,
}

impl CityGlow {
    /// No glow (below a Metropolis, by day, or no city at all).
    pub const NONE: CityGlow = CityGlow {
        strength: 0.0,
        ramp: 0.0,
        colour: 0,
        centre: 0.5,
        spread: 0.12,
        weather: 0.0,
    };

    /// Build the minute's glow. `pop` is the sim's population, `lamps` the
    /// share of street lamps at each stage, `centre`/`spread` where the lit
    /// downtown sits across the band.
    pub fn new(
        s: &SkyState,
        pop: u32,
        lamps: LampShares,
        centre: f32,
        spread: f32,
    ) -> CityGlow {
        let ramp = population_ramp(pop);
        let strength = ramp * night_gate(s.sun_alt) * small_hours(s);
        if strength <= 0.0 {
            return CityGlow { ramp, ..CityGlow::NONE };
        }
        let (colour, power) = lamp_colour(lamps);
        CityGlow {
            strength: (strength * power).clamp(0.0, 1.0),
            ramp,
            colour,
            centre: centre.clamp(0.0, 1.0),
            // The dome is narrower than the city's spread: light fades with
            // distance from downtown, well before the frame's edges.
            spread: (spread * 0.62).clamp(0.05, 0.20),
            weather: (s.cloud + 0.5 * s.rain).clamp(0.0, 1.0),
        }
    }

    pub fn is_off(&self) -> bool {
        self.strength <= 0.003
    }

    /// 0..1: how much downtown's light reaches column `x` of a band `w`
    /// wide (a soft bell around downtown, with a faint city-wide floor).
    pub fn column(&self, x: f32, w: usize) -> f32 {
        render::clouds::dome_weight(x / w.max(1) as f32, self.centre, self.spread)
    }

    /// 0..1: the dome's height profile — 1 at the horizon row, easing to 0 at
    /// `dome_h` rows above it.
    pub fn rise(y: f32, horizon_y: i32, dome_h: f32) -> f32 {
        // The mountains and the land's dissolve hide the lowest rows of the
        // band, so the dome's full strength starts higher, at the lowest row
        // that is still plainly sky, and eases off upward from there.
        let base = Self::dome_base(horizon_y);
        let u = ((base - y) / dome_h.max(1.0)).clamp(0.0, 1.0);
        (1.0 - u).powf(1.7)
    }

    /// How tall the dome stands over a band `horizon_y` rows high.
    pub fn dome_height(horizon_y: i32) -> f32 {
        0.50 * horizon_y as f32
    }

    /// The row where the dome is at full strength (above the hidden rows).
    pub fn dome_base(horizon_y: i32) -> f32 {
        0.72 * horizon_y as f32
    }

    /// The local star fade at a sky point: the factor (0..1) to multiply a
    /// star's / dab's alpha by, in addition to the sky-wide
    /// `light_pollution_for` wash. Zero glow leaves it at 1.
    pub fn star_fade(&self, x: f32, y: f32, w: usize, horizon_y: i32) -> f32 {
        if self.ramp <= 0.0 && self.strength <= 0.0 {
            return 1.0;
        }
        let dome = Self::rise(y, horizon_y, Self::dome_height(horizon_y));
        let local = self.column(x, w) * (0.35 + 0.65 * dome);
        1.0 - 0.88 * self.strength.max(0.4 * self.ramp) * local.clamp(0.0, 1.0)
    }

    /// The sky-wide wash `lp` relaxed over the countryside edges: unchanged
    /// at 4,000 (ramp 0), up to ~40 % weaker far from downtown at full ramp.
    pub fn relax_lp(&self, lp: f32, x: f32, y: f32, w: usize, horizon_y: i32) -> f32 {
        if self.ramp <= 0.0 {
            return lp;
        }
        let dome = Self::rise(y, horizon_y, Self::dome_height(horizon_y));
        let local = self.column(x, w) * (0.45 + 0.55 * dome);
        lp * (1.0 - 0.40 * self.ramp * (1.0 - local.clamp(0.0, 1.0)))
    }

    /// The share (0..1) of the lamp colour the cloud undersides take on:
    /// small on a clear night (a few clouds, lit faintly), most when the
    /// weather closes the sky.
    pub fn cloud_k(&self) -> f32 {
        if self.is_off() {
            return 0.0;
        }
        let w = self.weather.clamp(0.0, 1.0);
        (self.strength * (0.20 + 0.45 * w.powf(0.8))).clamp(0.0, 1.0)
    }

    /// The colour the cloud undersides take: the lamp colour greyed under a
    /// lid to the downtown hue (a real overcast city sky is dim and
    /// desaturated). A cloud's *amount* of it already follows the dome per
    /// cloud ([`render::clouds::Ink::at`]); the colour is the warmest, over
    /// downtown, so the lit clouds near there stay the warm ones.
    pub fn cloud_colour(&self) -> u32 {
        palette::mix(self.colour, lid_colour(self.colour, 1.0), 0.6 * self.weather.clamp(0.0, 1.0))
    }

    /// Cache key: quantised so the night field only rebuilds on a change you
    /// could see.
    pub fn key(&self) -> (u16, u16, u16) {
        (
            (self.strength * 64.0) as u16,
            (self.ramp * 64.0) as u16,
            (self.centre * 256.0) as u16 ^ ((self.spread * 256.0) as u16) << 8,
        )
    }
}

/// 0 below 4,000 residents; ~0.5 by 6,000, 0.8 by 8,000 (a smooth ease-out,
/// no step at the threshold); then a slow log tail to 1.0 at 64,000.
pub fn population_ramp(pop: u32) -> f32 {
    if pop < METROPOLIS_POP {
        return 0.0;
    }
    let t = ((pop - METROPOLIS_POP) as f32 / 4_000.0).clamp(0.0, 1.0);
    // Ease-out: 0.625 of the way at t = 0.5, i.e. 0.5 strength at 6,000.
    let s = 1.0 - (1.0 - t).powf(1.415);
    let tail = ((pop as f32 / 8_000.0).max(1.0).log2() / 3.0).clamp(0.0, 1.0);
    0.80 * s + 0.20 * tail
}

/// 0 by day, 1 in full night; fades across dusk and dawn.
pub fn night_gate(sun_alt: f64) -> f32 {
    let t = (((-sun_alt - 1.0) / 11.0) as f32).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Dimmer in the small hours, like `light_pollution_for`.
fn small_hours(s: &SkyState) -> f32 {
    let hour = ((s.ms as f64 / 3_600_000.0 + s.lon / 15.0).rem_euclid(24.0)) as f32;
    let lit = if (1.0..5.0).contains(&hour) { 0.55 } else { 1.0 };
    0.30 + 0.70 * lit
}

/// The glow's colour and power from the street-lamp stage shares.
pub fn lamp_colour(shares: LampShares) -> (u32, f32) {
    // gas: faint warm; sodium: orange; LED: whiter, bluer.
    const STAGES: [(u8, u8, u8, f32); 3] = [
        (236, 168, 98, 0.60),
        (255, 138, 44, 1.00),
        (196, 216, 255, 0.95),
    ];
    let sum: f32 = shares.iter().sum::<f32>().max(1e-4);
    let (mut r, mut g, mut b, mut p) = (0.0, 0.0, 0.0, 0.0);
    for (i, st) in STAGES.iter().enumerate() {
        let w = shares[i].max(0.0) / sum;
        r += st.0 as f32 * w;
        g += st.1 as f32 * w;
        b += st.2 as f32 * w;
        p += st.3 * w;
    }
    (palette::rgb(r as u8, g as u8, b as u8), p)
}

/// The strongest alpha the clear dome reaches at downtown's horizon, and what
/// a lid adds at the frame's edges and over downtown (fractions of the old
/// overcast intensity, B117b: a third at the edges, two thirds downtown).
fn dome_peak(glow: &CityGlow) -> f32 {
    0.66 * glow.strength.sqrt() * (1.0 - 0.35 * glow.weather)
}

/// Overcast lid alpha at a column weight `dw` (0.05..1): a dim wash that is
/// 1/3 of the old sodium overcast at the edges and 2/3 over downtown.
fn lid_alpha(glow: &CityGlow, dw: f32) -> f32 {
    let w = glow.weather.clamp(0.0, 1.0);
    let lid = ((w - 0.35) / 0.55).clamp(0.0, 1.0);
    0.74 * glow.strength.sqrt() * lid * (0.30 + 0.37 * dw)
}

/// The lid's colour at a column weight `dw` (0..1, [`CityGlow::column`]): the
/// lamp colour turned almost entirely to grey. A real overcast city sky is a
/// dim, grey brownish-orange — warmest just above downtown, close to neutral
/// grey at the edges — so only 0.22 of the lamp colour survives over
/// downtown and 0.02 at the edges (keep 0.03 at a real edge column's
/// weight). B117c: B117b kept a flat 0.34 everywhere and the whole sky read
/// as one orange wash. The 0.78 darkening is unchanged.
fn lid_colour(colour: u32, dw: f32) -> u32 {
    let (r, g, b) = (palette::r(colour) as f32, palette::g(colour) as f32, palette::b(colour) as f32);
    let l = 0.30 * r + 0.59 * g + 0.11 * b;
    let keep = 0.02 + 0.20 * dw.clamp(0.0, 1.0);
    let m = |c: f32| (c * keep + l * (1.0 - keep)) * 0.78;
    palette::rgb(m(r) as u8, m(g) as u8, m(b) as u8)
}

/// Paint the glow into the band: a dome of the lamp colour standing over
/// downtown (brightest just above the ridge line, fading up over ~40 % of the
/// band and sideways with the city's spread), plus, under overcast, rain or
/// snow, a dim desaturated lid over the whole sky that is brighter over
/// downtown. Cheap and cached with the sky: it runs when the sky is redrawn.
pub fn draw_dome(glow: &CityGlow, fb: &mut Framebuffer, horizon_y: i32) {
    if glow.is_off() || horizon_y <= 2 {
        return;
    }
    let w = fb.w;
    let dome_h = CityGlow::dome_height(horizon_y);
    let base = CityGlow::dome_base(horizon_y);
    let rows_end = horizon_y.min(fb.h as i32);
    // Per-column weights, 16-bit.
    let cols: Vec<u32> = (0..w)
        .map(|x| (65536.0 * (glow.column(x as f32 + 0.5, w) - 0.05) / 0.95) as u32)
        .collect();
    let peak = dome_peak(glow);
    let rgb = |c: u32| (palette::r(c) as i32, palette::g(c) as i32, palette::b(c) as i32);
    let dome_col = {
        // Under a lid the dome itself greys a little (towards the lid's
        // downtown colour: the dome stands over downtown).
        let g = glow.weather.clamp(0.0, 1.0);
        palette::mix(glow.colour, lid_colour(glow.colour, 1.0), 0.55 * g)
    };
    let lid_on = lid_alpha(glow, 1.0) > 0.004;
    // Per column: the lid's alpha, and its colour — the keep follows the
    // column weight, so grey near the frame edges and warmest over downtown.
    let lid_cols: Vec<(f32, (i32, i32, i32))> = if lid_on {
        cols.iter()
            .map(|&cw| {
                let w = 0.05 + 0.95 * cw as f32 / 65536.0;
                (256.0 * lid_alpha(glow, w), rgb(lid_colour(glow.colour, w)))
            })
            .collect()
    } else {
        Vec::new()
    };
    let blend = |p: &mut u32, c: (i32, i32, i32), a: i32| {
        let (pr, pg, pb) = (palette::r(*p) as i32, palette::g(*p) as i32, palette::b(*p) as i32);
        *p = palette::rgb(
            (pr + (((c.0 - pr) * a) >> 8)) as u8,
            (pg + (((c.1 - pg) * a) >> 8)) as u8,
            (pb + (((c.2 - pb) * a) >> 8)) as u8,
        );
    };
    let dc = rgb(dome_col);
    for y in 0..rows_end {
        let v = CityGlow::rise(y as f32, horizon_y, dome_h);
        // The lid is brightest at the horizon and thins upward, never to zero.
        let lv = if y as f32 >= base { 1.0 } else { 1.0 - 0.55 * ((base - y as f32) / base.max(1.0)).clamp(0.0, 1.0) };
        let dome_a = peak * v;
        if dome_a < 0.004 && !lid_on {
            continue;
        }
        let row = y as usize * w;
        let px = fb.px_mut();
        for (x, &cw) in cols.iter().enumerate() {
            if lid_on {
                let (la, lc) = lid_cols[x];
                let a = (la * lv) as i32;
                if a > 0 {
                    blend(&mut px[row + x], lc, a);
                }
            }
            if dome_a >= 0.004 {
                let a = (dome_a * (cw >> 8) as f32) as i32;
                if a > 0 {
                    blend(&mut px[row + x], dc, a.min(256));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn night(cloud: f32, rain: f32) -> SkyState {
        // 22:00 local on a December date, lon 0.
        let ms = crate::clock_ms(Some("22:00"), Some("2026-12-21"), 0.0);
        let mut s = crate::state(ms, 41.0, 0.0);
        s.cloud = cloud;
        s.rain = rain;
        s
    }

    fn noon() -> SkyState {
        let ms = crate::clock_ms(Some("12:00"), Some("2026-12-21"), 0.0);
        crate::state(ms, 41.0, 0.0)
    }

    const LED: LampShares = [0.0, 0.0, 1.0];
    const SODIUM: LampShares = [0.0, 1.0, 0.0];

    #[test]
    fn no_glow_below_a_metropolis() {
        let s = night(0.1, 0.0);
        for pop in [0, 80, 1_200, 3_000, 3_999] {
            let g = CityGlow::new(&s, pop, LED, 0.5, 0.15);
            assert_eq!(g.strength, 0.0, "pop {pop}");
            assert!(g.is_off());
        }
    }

    #[test]
    fn rises_continuously_above_the_threshold() {
        let s = night(0.1, 0.0);
        let at = |p| CityGlow::new(&s, p, LED, 0.5, 0.15).strength;
        assert!(at(4_001) < 0.01, "no pop at the threshold: {}", at(4_001));
        let mut prev = 0.0;
        for pop in (4_000..70_000).step_by(100) {
            let v = at(pop);
            assert!(v + 1e-6 >= prev, "monotone at {pop}");
            assert!(v - prev < 0.04, "no jump at {pop}: {prev} -> {v}");
            prev = v;
        }
        assert!(at(8_000) > 0.5 * at(70_000));
        assert!(at(70_000) > at(8_000));
    }

    #[test]
    fn zero_at_noon_and_dimmer_in_the_small_hours() {
        let g = CityGlow::new(&noon(), 30_000, LED, 0.5, 0.15);
        assert_eq!(g.strength, 0.0);
        let ms = crate::clock_ms(Some("03:00"), Some("2026-12-21"), 0.0);
        let s3 = crate::state(ms, 41.0, 0.0);
        let late = CityGlow::new(&s3, 30_000, LED, 0.5, 0.15).strength;
        let eve = CityGlow::new(&night(0.1, 0.0), 30_000, LED, 0.5, 0.15).strength;
        assert!(late > 0.0 && late < eve);
    }

    #[test]
    fn colour_follows_the_lamp_stage() {
        let sod = lamp_colour(SODIUM).0;
        let led = lamp_colour(LED).0;
        let gas = lamp_colour([1.0, 0.0, 0.0]).0;
        assert!(palette::r(sod) > palette::b(sod) + 100, "sodium is orange");
        assert!(palette::b(led) >= palette::r(led), "LED is whiter/bluer");
        assert_ne!(sod, led);
        assert_ne!(gas, sod);
        // Mid-upgrade sits between the two.
        let mid = lamp_colour([0.0, 0.5, 0.5]).0;
        assert!(palette::b(mid) > palette::b(sod) && palette::b(mid) < palette::b(led));
        // ...and through the glow struct.
        let s = night(0.1, 0.0);
        let a = CityGlow::new(&s, 20_000, SODIUM, 0.5, 0.15);
        let b = CityGlow::new(&s, 20_000, LED, 0.5, 0.15);
        assert_ne!(a.colour, b.colour);
    }

    #[test]
    fn cloud_undersides_glow_most_when_overcast() {
        let clear = CityGlow::new(&night(0.05, 0.0), 20_000, LED, 0.5, 0.15).cloud_k();
        let overcast = CityGlow::new(&night(0.97, 0.0), 20_000, LED, 0.5, 0.15).cloud_k();
        let rain = CityGlow::new(&night(1.0, 0.8), 20_000, LED, 0.5, 0.15).cloud_k();
        assert!(overcast > clear * 2.0, "{overcast} vs {clear}");
        assert!(rain >= overcast);
        assert_eq!(CityGlow::new(&night(0.97, 0.0), 3_000, LED, 0.5, 0.15).cloud_k(), 0.0);
    }

    #[test]
    fn stars_fade_most_over_downtown() {
        let g = CityGlow::new(&night(0.0, 0.0), 20_000, LED, 0.5, 0.12);
        let (w, hy) = (7040usize, 432);
        let over = g.star_fade(0.5 * w as f32, hy as f32 - 20.0, w, hy);
        let edge = g.star_fade(0.02 * w as f32, hy as f32 - 20.0, w, hy);
        let high = g.star_fade(0.5 * w as f32, 10.0, w, hy);
        assert!(over < edge, "{over} vs {edge}");
        assert!(over < high);
        assert!(edge > 0.7, "the countryside keeps its stars: {edge}");
        // The sky-wide wash relaxes at the edges, not over downtown.
        let lp = 0.85;
        assert!(g.relax_lp(lp, 0.02 * w as f32, 200.0, w, hy) < lp);
        assert!(g.relax_lp(lp, 0.5 * w as f32, hy as f32 - 5.0, w, hy)
            > g.relax_lp(lp, 0.02 * w as f32, 200.0, w, hy));
        // No city, no change.
        assert_eq!(CityGlow::NONE.star_fade(100.0, 100.0, w, hy), 1.0);
        assert_eq!(CityGlow::NONE.relax_lp(0.3, 100.0, 100.0, w, hy), 0.3);
    }

    #[test]
    fn the_dome_brightens_the_sky_above_downtown_only() {
        let g = CityGlow::new(&night(0.1, 0.0), 20_000, LED, 0.5, 0.12);
        let (w, h) = (1000usize, 200usize);
        let mut fb = Framebuffer::new(w, h);
        for p in fb.px_mut().iter_mut() {
            *p = palette::rgb(8, 10, 24);
        }
        draw_dome(&g, &mut fb, h as i32);
        let at = |x: usize, y: usize| fb.px()[y * w + x];
        let lum = |c: u32| palette::r(c) as u32 + palette::g(c) as u32 + palette::b(c) as u32;
        assert!(lum(at(500, h - 3)) > lum(at(500, 20)) + 60);
        assert!(lum(at(500, h - 3)) > lum(at(20, h - 3)) + 60);
        assert_eq!(at(500, 5), palette::rgb(8, 10, 24));
        let mut fb2 = Framebuffer::new(w, h);
        draw_dome(&CityGlow::NONE, &mut fb2, h as i32);
        assert!(fb2.px().iter().all(|&p| p == fb2.px()[0]));
    }

    fn lum(c: u32) -> u32 {
        palette::r(c) as u32 + palette::g(c) as u32 + palette::b(c) as u32
    }

    fn painted(g: &CityGlow) -> (Framebuffer, usize, usize) {
        let (w, h) = (2000usize, 400usize);
        let mut fb = Framebuffer::new(w, h);
        for p in fb.px_mut().iter_mut() {
            *p = palette::rgb(8, 10, 24);
        }
        draw_dome(g, &mut fb, h as i32);
        (fb, w, h)
    }

    #[test]
    fn dome_is_clearly_brighter_over_downtown_than_at_the_frame_edges() {
        // Downtown at 0.45 of the width, the spread a real city has (0.19).
        let g = CityGlow::new(&night(0.05, 0.0), 23_000, SODIUM, 0.45, 0.19);
        let (fb, w, h) = painted(&g);
        let y = (0.76 * h as f32) as usize; // just above the ridges
        let at = |fx: f32| lum(fb.px()[y * w + (fx * w as f32) as usize]) as i32 - lum(palette::rgb(8, 10, 24)) as i32;
        let (mid, left, right) = (at(0.45), at(0.02), at(0.98));
        assert!(mid > 60, "visible dome over downtown: +{mid}");
        assert!(mid > 4 * left.max(1) && mid > 4 * right.max(1), "mid +{mid} vs edges +{left}/+{right}");
        // Fades upward over about 40 % of the band.
        let high = lum(fb.px()[(0.30 * h as f32) as usize * w + (0.45 * w as f32) as usize]) as i32 - 42;
        assert!(high < mid / 5, "mid +{mid} vs high +{high}");
    }

    #[test]
    fn overcast_lid_is_brighter_over_downtown_and_dim_and_desaturated() {
        let clear = CityGlow::new(&night(0.05, 0.0), 23_000, SODIUM, 0.45, 0.19);
        let lid = CityGlow::new(&night(0.97, 0.0), 23_000, SODIUM, 0.45, 0.19);
        let (fb, w, h) = painted(&lid);
        let (cb, _, _) = painted(&clear);
        let y = (0.5 * h as f32) as usize; // well up the sky, away from the dome
        let px = |f: &Framebuffer, fx: f32| f.px()[y * w + (fx * w as f32) as usize];
        let (m, l, r) = (lum(px(&fb, 0.45)), lum(px(&fb, 0.02)), lum(px(&fb, 0.98)));
        assert!(m > l + 8 && m > r + 8, "lid brighter over downtown: {m} vs {l}/{r}");
        assert!(l > lum(palette::rgb(8, 10, 24)), "the lid reaches the edges, dimly");
        // Overcast adds light across the sky that a clear night lacks.
        assert!(lum(px(&fb, 0.45)) > lum(px(&cb, 0.45)) + 20);
        // Never a saturated sunset: well under the clear sodium dome's chroma at the horizon.
        let c = px(&fb, 0.45);
        let chroma = palette::r(c) as i32 - palette::b(c) as i32;
        assert!(chroma < 70, "dim brownish lid, not orange: {chroma}");
    }

    #[test]
    fn overcast_lid_edge_is_greyer_than_b117b() {
        // B117c: at a frame-edge column's weight the lid is close to neutral
        // grey; B117b's flat keep (0.34) made the whole sky one warm shade.
        // The lid is still warmest over downtown — the keep follows the
        // column weight — but greyer there too than B117b's.
        let sod = lamp_colour(SODIUM).0;
        let sat = |c: u32| {
            let (r, g, b) = (palette::r(c), palette::g(c), palette::b(c));
            let (mx, mn) = (r.max(g).max(b), r.min(g).min(b));
            (mx - mn) as f32 / (mx + mn).max(1) as f32
        };
        let old = {
            // B117b's lid: a flat keep of 0.34, no per-column warmth.
            let (r, g, b) = (palette::r(sod) as f32, palette::g(sod) as f32, palette::b(sod) as f32);
            let l = 0.30 * r + 0.59 * g + 0.11 * b;
            let m = |c: f32| (c * 0.34 + l * 0.66) * 0.78;
            palette::rgb(m(r) as u8, m(g) as u8, m(b) as u8)
        };
        let edge = lid_colour(sod, 0.05);
        let mid = lid_colour(sod, 1.0);
        assert!(
            sat(edge) < sat(old) - 0.05,
            "edge {edge} sat {:.3} must sit well below B117b's {old} sat {:.3}",
            sat(edge),
            sat(old)
        );
        assert!(sat(mid) > sat(edge) + 0.02, "warmest over downtown: {mid} vs {edge}");
        assert!(sat(mid) < sat(old), "the lid greys everywhere: {mid} vs {old}");
    }

    #[test]
    fn cloud_underside_weight_follows_x() {
        use render::clouds::dome_weight;
        let g = CityGlow::new(&night(0.97, 0.0), 23_000, SODIUM, 0.45, 0.19);
        let (c, s) = (g.centre, g.spread);
        let mid = dome_weight(c, c, s);
        assert!(mid > 0.99);
        assert!(dome_weight(0.02, c, s) < 0.3 * mid);
        assert!(dome_weight(0.98, c, s) < 0.3 * mid);
        assert!(dome_weight(c + s, c, s) < dome_weight(c, c, s));
        // The ink a cloud gets agrees.
        let ink = render::clouds::Ink::default().with_city_glow(g.cloud_colour(), g.cloud_k(), c, s);
        let red = |x: f32| palette::r(ink.at(x).base) as i32 - palette::b(ink.at(x).base) as i32;
        assert!(red(c) > red(0.02) + 15, "{} vs {}", red(c), red(0.02));
    }

    #[test]
    fn ramp_hits_the_brief_values() {
        assert_eq!(population_ramp(4_000), 0.0);
        let r6 = population_ramp(6_000);
        let r8 = population_ramp(8_000);
        assert!((r6 - 0.5).abs() < 0.03, "6,000 -> {r6}");
        assert!((r8 - 0.8).abs() < 0.02, "8,000 -> {r8}");
        assert!(population_ramp(30_000) > r8 && population_ramp(64_000) <= 1.0001);
    }
}
