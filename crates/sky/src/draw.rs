//! Sky drawing (B12): vertical gradient + sun/moon discs (B45: the real
//! night sky — catalogue stars, Milky Way, planets, comet, eclipse shading)
//! into a [`render::Framebuffer`].
//!
//! Cheap on purpose: the gradient is one fill per row (no per-pixel mixing),
//! and the night field is a [`NightSky`] cache — the projections (a few
//! thousand alt/az conversions) are recomputed **at most once a minute** (B45
//! cost rule); every sky redraw after that only replays cached blits.

use crate::glow::CityGlow;
use crate::{Palette, SkyState};
use render::Horizon;
use render::{Framebuffer, palette};
use world::astro;
use world::moon;

/// The city's own glow (B45): how far the sky's faint end is drowned, from
/// the population the sim reports and the hour (a city dims its lights in
/// the small hours — the old `lpK = cityG*(0.30+0.70*lpLit)`).
pub fn light_pollution_for(s: &SkyState, population: Option<u32>) -> f32 {
    let Some(pop) = population else {
        return 0.08; // no city: a dark site, the full Milky Way.
    };
    // Growth anchors on the sim's era thresholds (settlement → metropolis).
    let growth = match pop {
        0..=10 => 0.06,
        _ => {
            const ANCH: [(f64, f32); 5] = [
                (40.0, 0.12),
                (140.0, 0.20),
                (1_200.0, 0.40),
                (4_000.0, 0.60),
                (20_000.0, 0.80),
            ];
            let p = pop as f64;
            if p >= ANCH[4].0 {
                0.85
            } else {
                let mut g = ANCH[0].1;
                for w in ANCH.windows(2) {
                    if p >= w[0].0 && p < w[1].0 {
                        let t = ((p.log10() - w[0].0.log10()) / (w[1].0.log10() - w[0].0.log10()))
                            as f32;
                        g = w[0].1 + (w[1].1 - w[0].1) * t;
                        break;
                    }
                }
                g
            }
        }
    };
    let hour = ((s.ms as f64 / 3_600_000.0 + s.lon / 15.0).rem_euclid(24.0)) as f32;
    let lit = if (1.0..5.0).contains(&hour) {
        0.55 // the deep-night lull
    } else {
        1.0
    };
    (growth * (0.30 + 0.70 * lit)).min(1.0)
}

// ---------------------------------------------------------------- NightSky cache

/// One cached star blit (screen space, post-projection).
#[derive(Clone)]
struct StarBlit {
    x: i16,
    y: i16,
    c: u32,
    a: f32,
    /// 0 = 1-px dot, 1 = 3-px diffraction cross, 2 = 5-px bright spikes.
    kind: u8,
}

/// One Milky Way dab.
#[derive(Clone)]
struct DabBlit {
    x: i16,
    y: i16,
    c: u32,
    a: f32,
    sz: u8,
}

/// A planet: a steady coloured dot (no twinkle — that is how you tell).
#[derive(Clone)]
struct PlanetBlit {
    x: i16,
    y: i16,
    c: u32,
    a: f32,
    glow: bool,
}

/// The comet: head position + the anti-sunward tail unit vector.
#[derive(Clone)]
struct CometBlit {
    x: f32,
    y: f32,
    tx: f32,
    ty: f32,
}

/// The real night sky for one geometry + instant: everything projected to
/// screen space once per minute (or per geometry change) and replayed as
/// cached blits. Owned by the caller (`present` keeps one in its state; the
/// tools build one per render).
#[derive(Default, Clone)]
pub struct NightSky {
    key: (i64, u64, u64, u32, u32, i32, u16, (u16, u16, u16)),
    stars: Vec<StarBlit>,
    dabs: Vec<DabBlit>,
    planets: Vec<PlanetBlit>,
    comet: Option<CometBlit>,
    /// Andromeda (M31): the farthest thing a naked eye can reach — an
    /// elongated smudge at its real position.
    andromeda: Option<(i16, i16, f32)>,
    /// A lunar eclipse in progress: the umbral bite (0..1) and whether the
    /// disc has gone blood-red (near totality). The Moon's position itself is
    /// two trig ops on the caller's `SkyState` — computed per redraw.
    moon: Option<(f32, bool)>, // shadow bite 0..1, blood
    /// A solar eclipse in progress over this observer: the dark disc's
    /// offset in sun radii, its size ratio, and the obscuration.
    sun_bite: Option<(f32, f32, f32, f32)>,
    /// The active shower's radiant in band units (drives meteor directions).
    radiant: Option<(f32, f32, f32)>, // x01, y01, strength
    /// The sky clock the cache was built for (meteor slot windows).
    ms_sky: i64,
    /// Whether the last rebuild projected the night field (vs eclipse-only).
    built_night: bool,
}

/// The band mapping (B45 item 5): the visible sky band covers the
/// south-facing half — azimuth wraps the full width with SOUTH at the centre
/// (east left, west right — the same orientation as the sun's
/// [`screen_pos_at`]), and the north behind the viewer folding to the two
/// edges.
#[inline]
pub fn band_x(az_deg: f64, w: usize) -> f32 {
    let az = az_deg.rem_euclid(360.0);
    (az / 360.0) as f32 * w as f32
}

#[inline]
pub fn band_y(alt_deg: f64, horizon_y: i32, band_h: usize) -> f32 {
    let u = ((alt_deg / 90.0).clamp(0.0, 1.0)) as f32;
    horizon_y as f32 - u * (horizon_y as f32 - 0.04 * band_h as f32)
}

/// B205 r2: the night field's row for an altitude, on the band that is really
/// visible. `band_y` puts alt 0 on the land line, but the product view's sea and
/// far ranges cover the band's lower rows, so everything below ~40° (most stars,
/// low planets, every crescent) was hidden. The field now rises from the ridge
/// line the sun and moon use (`screen_pos_at`), alt 90 just under the top, on a
/// √(alt/90) curve that gives the low sky more rows; the Moon uses the same
/// mapping ([`moon_y`]) so it sits among its stars.
#[inline]
pub fn field_y(alt_deg: f64, horizon_y: i32, band_h: usize) -> f32 {
    let ridge_y = horizon_y as f32 * 0.68;
    let top_y = 0.04 * band_h as f32;
    if alt_deg >= 0.0 {
        let a = (alt_deg / 90.0).clamp(0.0, 1.0).sqrt() as f32;
        ridge_y - a * (ridge_y - top_y)
    } else {
        let sink = (-alt_deg / 2.0).clamp(0.0, 1.0) as f32;
        ridge_y + sink * (horizon_y as f32 - ridge_y)
    }
}

/// How much of the band row `y` is true sky when the compositor is done with
/// it (B45b item 2): the land is painted `HORIZON_FADE` rows into the band and
/// then dissolved back towards the exact sky pixels (
/// `Scene::fade_horizon`), least at the land line. Multiplying the night
/// field by that same curve keeps stars, dabs and planets off the treeline —
/// they blend out behind the horizon layer instead of shining through it.
#[inline]
fn sky_weight(y: f32, horizon_y: i32) -> f32 {
    let fade = render::scene::horizon_fade() as f32;
    let u = ((horizon_y as f32 - y) / fade).clamp(0.0, 1.0);
    u * u * (3.0 - 2.0 * u)
}

/// A deterministic per-segment jitter 0..1 for the Milky Way bed (B45b
/// item 1): build-time only, so the replay stays a plain blit. Splitmix64's
/// avalanche steps.
#[inline]
fn jitter01(x: u64) -> f32 {
    let mut z = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    (z >> 11) as f32 / (1u64 << 53) as f32
}

impl NightSky {
    /// The sky clock (ms) this cache was built for — the meteor slot machine
    /// reads it to know which shower's window the night is in.
    pub fn ms_sky(&self) -> i64 {
        self.ms_sky
    }

    /// Rebuild the cache if the minute, the location, the geometry or the
    /// light pollution moved; otherwise this is a no-op. `night_visible`
    /// (the star fade) skips the catalogue/Milky-Way/planet projection when
    /// the sky is bright — a day redraw only needs the eclipse state.
    fn ensure(
        &mut self,
        s: &SkyState,
        fb_w: usize,
        fb_h: usize,
        horizon_y: i32,
        light_pollution: f32,
        night_visible: bool,
        glow: &CityGlow,
    ) {
        if fb_w == 0 || fb_h == 0 {
            return;
        }
        let key = (
            s.ms.div_euclid(60_000),
            s.lat.to_bits(),
            s.lon.to_bits(),
            fb_w as u32,
            fb_h as u32,
            horizon_y,
            (light_pollution * 64.0) as u16,
            glow.key(),
        );
        if key == self.key && self.built_night == night_visible {
            return;
        }
        self.key = key;
        self.ms_sky = s.ms;
        self.built_night = night_visible;
        self.rebuild(s, fb_w, fb_h, horizon_y, light_pollution, night_visible, glow);
    }

    fn rebuild(&mut self, s: &SkyState, w: usize, h: usize, horizon_y: i32, lp: f32, night_visible: bool, glow: &CityGlow) {
        self.stars.clear();
        self.dabs.clear();
        self.planets.clear();
        self.comet = None;
        self.andromeda = None;
        self.moon = None;
        self.sun_bite = None;
        self.radiant = None;

        let lst = moon::lst_hours(s.ms, s.lon);
        let lat = s.lat;
        let lp = lp.clamp(0.0, 1.0);

        // Eclipses (the expensive Moon series — this is the once-a-minute
        // path, never per frame).
        let ecl = astro::Eclipses::at(s.ms, lat, s.lon);
        if ecl.lunar.visible && ecl.lunar.umb_mag > 0.0 {
            let bite = ecl.lunar.umb_mag.clamp(0.0, 1.0) as f32;
            let blood = ecl.lunar.umb_mag >= 0.9;
            self.moon = Some((bite, blood));
        }
        if ecl.solar.visible && ecl.solar.obsc > 0.003 {
            self.sun_bite = Some((ecl.solar.dx as f32, ecl.solar.dy as f32, ecl.solar.moon_ratio as f32, ecl.solar.obsc as f32));
        }

        // ---- the catalogue (and everything else that needs the band) ------
        // B45b: during the day the night field is not drawn at all (the
        // replay is gated on the star fade), so skip the whole projection and
        // keep only the eclipse state above.
        if !night_visible {
            return;
        }

        // B45b item 3: the asterism *lines* (the old dotted hints between
        // named stars) are gone — recognisable constellations come from the
        // real star positions alone. The named stars themselves carry the
        // shapes: every named star gets at least the bright 4-point cross so
        // the constellation's outline reads at a glance.

        for (si, st) in astro::CATALOG.iter().enumerate() {
            let (alt, az) = moon::alt_az(st.ra_hours(), st.dec_deg(), lst, lat);
            if alt < 2.0 {
                continue;
            }
            let mag = st.mag();
            // The city glow drowns the faint end of the catalogue first; the
            // low sky washes out before the zenith.
            let y = field_y(alt, horizon_y, h);
            // B117: over a Metropolis the wash varies across the sky: heaviest
            // above downtown's dome, lighter over the countryside edges.
            let sx = band_x(az, w);
            let lp_here = glow.relax_lp(lp, sx, y, w, horizon_y) as f64;
            // B205: stars by the naked-eye limiting magnitude for this patch of
            // sky (Bortle-like: ~4.5 rural, ~3 suburb, ~2 city centre, and the
            // twilight sky lowers it — `world::ephem::limiting_magnitude`).
            // A star fades in over the last 0.8 mag above the limit (the eye's
            // threshold is soft), and extinction near the horizon (`alt_vis`)
            // costs the low ones.
            let lim = world::ephem::limiting_magnitude(lp_here, s.sun_alt);
            let pollution = ((lim + 0.3 - mag) / 0.8).clamp(0.0, 1.0);
            let alt_vis = ((alt - 2.0) / 22.0).clamp(0.10, 1.0);
            let mut a = (((5.8 - mag) / 4.6).clamp(0.0, 1.0) * alt_vis * pollution) as f32;
            a *= glow.star_fade(sx, y, w, horizon_y);
            // B45b item 2: behind the land's dissolve the sky is not on the
            // screen any more — the blit fades out rather than showing over
            // the treeline.
            a *= sky_weight(y, horizon_y);
            if a < 0.04 {
                continue;
            }
            let (cr, cg, cb) = astro::star_colour(st.bv());
            // Hot white-blue core for the bright ones (the old code's
            // diffraction-cross look); named stars at least a 4-point cross
            // (B45b item 3) so the constellation outline reads.
            let named = astro::NAMED
                .iter()
                .any(|n| n.idx as usize == si);
            let (kind, c) = if mag < 0.8 {
                (2, palette::rgb(242, 246, 255))
            } else if mag < 1.6 || named {
                (1, palette::mix(palette::rgb(cr, cg, cb), 0xF2F6FF, 0.55))
            } else {
                (0, palette::rgb(cr, cg, cb))
            };
            self.stars.push(StarBlit {
                x: band_x(az, w) as i16,
                y: y as i16,
                c,
                a,
                kind,
            });
        }

        // ---- the Milky Way --------------------------------------------------
        // B45b item 1: **faint, grainy, irregular — never a solid shape.**
        // The previous draw built the bed as 7 overlapping spine strokes;
        // on a real 144-px band (`scale` clamps to 0.36) the offsets
        // collapse on top of each other, the strokes stack to alpha ~1 (the
        // reviewed pale slab), and steep spine climbs stair-step into solid
        // vertical bars (the reviewed end drips). So the bed is the dab
        // field alone — one blit per star-cloud grain, alpha jittered per
        // dab and hard-capped, so counting overlaps still reads as a
        // mottled river. The spine is projected only to decide which dabs
        // carry the course (the per-dab weight below).
        let (spine, dabs) = astro::milky_way();
        let _ = spine;
        let wash = 1.0 - lp; // the city glow washes the band out
        if wash > 0.04 {
            // Pass: the mottled dab field (star clouds warm-gold near the
            // core, blue-white elsewhere, the Great Rift carved at build).
            for (di, d) in dabs.iter().enumerate() {
                let (alt, az) = moon::alt_az(
                    d.ra_ms_h as f64 / 1000.0,
                    d.dec_cd as f64 / 100.0,
                    lst,
                    lat,
                );
                if alt < 2.0 {
                    continue;
                }
                let boost = if alt > 50.0 { 1.4 } else { 1.0 };
                let j = 0.60 + 0.40 * jitter01(0xD0B1_0000 + di as u64 + (d.sz as u64) * 1_000_003);
                let y = field_y(alt, horizon_y, h);
                let sx = band_x(az, w);
                // B117: the same local fade as the stars (dome-weighted wash).
                let wash_here = 1.0 - glow.relax_lp(lp, sx, y, w, horizon_y);
                let mut a = ((d.w_th as f32 / 1000.0) * wash_here * boost).min(1.0) * 1.35 * j;
                a *= glow.star_fade(sx, y, w, horizon_y);
                if a < 0.03 {
                    continue;
                }
                let c = match d.class {
                    2 => palette::rgb(255, 164, 186), // rose H-alpha nebulae
                    1 => palette::rgb(255, 226, 172), // warm-gold core clouds
                    _ => palette::rgb(206, 220, 255), // blue-white starlight
                };
                a *= sky_weight(y, horizon_y);
                if a < 0.03 {
                    continue;
                }
                self.dabs.push(DabBlit {
                    x: sx as i16,
                    y: y as i16,
                    c,
                    a: a.min(0.30),
                    sz: d.sz,
                });
            }
            // Andromeda (M31) at RA 0.712h, Dec +41.27 — a faint smudge.
            let (alt, az) = moon::alt_az(0.712, 41.27, lst, lat);
            if alt > 3.0 {
                let boost = if alt > 50.0 { 1.5 } else { 1.0 };
                let mut a = (0.46 * wash * boost) as f32;
                if a > 0.02 {
                    let y = field_y(alt, horizon_y, h);
                    a *= sky_weight(y, horizon_y);
                    if a > 0.02 {
                        self.andromeda =
                            Some((band_x(az, w) as i16, y as i16, a));
                    }
                }
            }
        }

        // ---- planets (steady points in their real places) -------------------
        for p in astro::PLANETS {
            let rd = astro::planet_ra_dec(p, s.ms);
            let (alt, az) = moon::alt_az(rd.ra, rd.dec, lst, lat);
            if alt < 2.0 {
                continue;
            }
            let alt_vis = ((alt - 2.0) / 22.0).clamp(0.25, 1.0);
            // Planets resist the city glow more than the faint stars.
            let mut a = (alt_vis * (1.0 - 0.55 * lp as f64)) as f32;
            let (pr, pg, pb) = p.colour();
            let bright = matches!(p, astro::Planet::Venus | astro::Planet::Jupiter);
            let y = field_y(alt, horizon_y, h);
            a *= sky_weight(y, horizon_y);
            if a < 0.04 {
                continue;
            }
            self.planets.push(PlanetBlit {
                x: band_x(az, w) as i16,
                y: y as i16,
                c: palette::rgb(pr, pg, pb),
                a: a * if bright { 1.0 } else { 0.85 },
                glow: bright,
            });
        }

        // ---- the great comet (its seasons only) -----------------------------
        if let Some(c) = astro::comet_now(s.ms) {
            let (alt, az) = moon::alt_az(c.ra, c.dec, lst, lat);
            if alt > 2.0 {
                let y = field_y(alt, horizon_y, h);
                // B45b item 2: a comet low behind the land is not on screen —
                // the head weight gates the whole object.
                if sky_weight(y, horizon_y) > 0.1 {
                    let hx = band_x(az, w);
                    // The tail points away from the Sun.
                    let sun = astro::sun_ra_dec(s.ms);
                    let (salt, saz) = moon::alt_az(sun.ra, sun.dec, lst, lat);
                    let (sx, sy) = (band_x(saz, w), field_y(salt, horizon_y, h));
                    let (mut tx, mut ty) = (hx - sx, y - sy);
                    let n = (tx * tx + ty * ty).sqrt().max(1.0);
                    tx /= n;
                    ty /= n;
                    self.comet = Some(CometBlit { x: hx, y, tx, ty });
                }
            }
        }

        // ---- the shower radiant (meteor directions) --------------------------
        if let Some(sh) = astro::current_shower(s.ms) {
            let (alt, az) = moon::alt_az(sh.ra, sh.dec, lst, lat);
            self.radiant = Some((band_x(az, w) / w as f32, field_y(alt, horizon_y, h) / h as f32, sh.s as f32));
        }
    }
}

// ---------------------------------------------------------------- the drawing

/// Draw the full sky (gradient + real night field + sun + moon) into `fb`,
/// over all of it (respecting the current clip). Deterministic in `seed`.
pub fn draw(s: &SkyState, pal: &Palette, fb: &mut Framebuffer, seed: u64) {
    draw_with_horizon(s, pal, fb, seed, (fb.h as f32 * 0.72) as i32, 0);
}

/// Draw into `fb` with the sky occupying everything above `horizon_y` (D43):
/// the gradient ends there, the sun and moon sink to it, and the backdrop
/// ridges stand on it so the sun slides behind them.
pub fn draw_with_horizon(
    s: &SkyState,
    pal: &Palette,
    fb: &mut Framebuffer,
    seed: u64,
    horizon_y: i32,
    wind: i32,
) {
    // The compat path (tools/one-shot renders): a throwaway cache, a modest
    // town's glow. `present` owns a persistent one.
    let mut night = NightSky::default();
    draw_with_treatment(s, pal, fb, seed, horizon_y, wind, Horizon::default(), &mut night, 0.25);
}

/// As [`draw_with_horizon`], with the world's horizon treatment (D64) and the
/// real night sky: `night` caches the star/planet/Milky-Way projections
/// (rebuilt at most once a minute), `light_pollution` 0..1 washes the band
/// and the faint stars out as the city grows.
pub fn draw_with_treatment(
    s: &SkyState,
    pal: &Palette,
    fb: &mut Framebuffer,
    seed: u64,
    horizon_y: i32,
    wind: i32,
    horizon: Horizon,
    night: &mut NightSky,
    light_pollution: f32,
) {
    draw_with_glow(s, pal, fb, seed, horizon_y, wind, horizon, night, light_pollution, &CityGlow::NONE);
}

/// As [`draw_with_treatment`], plus B117's city glow: the dome of light over a
/// Metropolis and the local star fade (cached with the night field; the dome
/// is a handful of cheap row blends when the sky is redrawn, not per frame).
pub fn draw_with_glow(
    s: &SkyState,
    pal: &Palette,
    fb: &mut Framebuffer,
    seed: u64,
    horizon_y: i32,
    wind: i32,
    horizon: Horizon,
    night: &mut NightSky,
    light_pollution: f32,
    city: &CityGlow,
) {
    gradient_to(s, pal, fb, horizon_y);
    // The haze sits behind the stars.
    crate::glow::draw_dome(city, fb, horizon_y);
    // B28's rule for the discs applies to the night field too: a solid deck
    // hides the stars, a thick overcast thins them.
    let cover = s.cloud.clamp(0.0, 1.0);
    let fade = pal.star_alpha * (1.0 - cover);
    // The night field is only projected when the sky is faint enough to
    // show it (B45b): a day rebuild keeps the eclipse state and skips the
    // few thousand alt/az conversions outright.
    night.ensure(s, fb.w, fb.h, horizon_y, light_pollution, fade > 0.02, city);
    // The last mutable use of `night` was `ensure`; from here it is read-only.
    let night = &*night;
    if fade > 0.02 {
        replay_night(night, fade, fb);
    }
    // B28 item 1: a solid deck hides the disc; a thick overcast leaves only a
    // diffuse brightening where the sun would be. B104: the halo of a setting
    // sun is big and red — it is most of what makes a sunset read at 1:1 — and
    // broken cloud lets shafts of light through it.
    let sun_xy = screen_pos_at(s.sun_alt, s.sun_az, fb.w, fb.h, horizon_y);
    if s.sun_alt > -3.5 {
        if cover < 0.92 {
            glow(sun_xy, pal, fb, cover);
        }
        // Crepuscular rays: the brightest thing a broken sky does. Only when
        // there is a gap to shine through — a clear sky has no edge to cast a
        // ray, and a deck has no gap. B205 rule: [`rays_allowed`].
        if rays_allowed(s) && pal.sun_wash > 0.20 {
            rays(sun_xy, pal, fb, horizon_y, s);
            // Anticrepuscular rays: the same parallel shafts seen converging
            // on the antisolar point below the opposite horizon — rarer and far
            // fainter (only a low sun and a mid cover make them).
            if anti_rays_allowed(s) {
                let anti = screen_pos_at(0.0, s.sun_az + 180.0, fb.w, fb.h, horizon_y);
                anti_rays((anti.0, horizon_y as f32 * 0.98), pal, fb, horizon_y, s);
            }
        }
        if cover < 0.72 && s.sun_alt > -1.8 {
            sun_disc_at(sun_xy, s, pal, fb);
            // A solar eclipse in progress: the Moon's dark disc slides across
            // the Sun (and the glow above was dimmed by the obscuration).
            if let Some((dx, dy, ratio, _obsc)) = night.sun_bite {
                let (cx, cy) = sun_xy;
                let r = 11.0;
                let mx = cx + dx * r;
                let my = cy + dy * r;
                let mr = (r * ratio).round() as i32;
                for ddy in -mr..=mr {
                    for ddx in -mr..=mr {
                        if ddx * ddx + ddy * ddy <= mr * mr {
                            fb.put(mx as i32 + ddx, my as i32 + ddy, 0x14161E);
                        }
                    }
                }
            }
        }
    }
    if s.moon_alt > -0.833 && cover < 0.72 {
        // The Moon at its real alt/az on the band mapping (B45) — two trig
        // ops on the caller's state, always fresh — with the cached eclipse
        // state (a partial takes a dark bite; near totality the disc goes
        // blood red). B45b: like the stars, the disc is clipped to true sky —
        // the land dissolve eats it as the Moon sinks (weight → 0 at the
        // horizon row).
        let (x, y) = (band_x(s.moon_az, fb.w), moon_y(s.moon_alt, fb.h, horizon_y));
        let (bite, blood) = night.moon.unwrap_or((0.0, false));
        let wgt = sky_weight(y, horizon_y);
        if wgt > 0.02 {
            moon_disc_xy((x, y), s, fb, bite, blood, wgt);
        }
    }
    // Ridges last: the sun and moon slide behind them (D43 item 4).
    crate::backdrop::draw(s, pal, fb, seed, horizon_y, wind, horizon);
}

/// Replay the cached night field. Only blits — no trig, no allocation.
fn replay_night(night: &NightSky, fade: f32, fb: &mut Framebuffer) {
    // The Milky Way: the dab field (grainy, irregular, capped faint).
    for d in night.dabs.iter() {
        let a = d.a * fade;
        if a < 0.03 {
            continue;
        }
        let sz = d.sz as i32;
        fb.fill_blended(d.x as i32, d.y as i32, sz, sz, d.c, a);
    }
    // Andromeda: an elongated smudge.
    if let Some((x, y, a)) = night.andromeda {
        let a = a * fade;
        if a > 0.02 {
            let inner = palette::with_alpha(palette::rgb(236, 240, 255), 255);
            let (x, y) = (x as i32, y as i32);
            fb.fill_blended(x - 2, y, 5, 2, palette::rgb(208, 212, 238), a * 0.55);
            fb.put_blended(x, y, inner, a);
        }
    }
    // Catalogue stars.
    for st in night.stars.iter() {
        let a = st.a * fade;
        if a < 0.04 {
            continue;
        }
        match st.kind {
            2 => {
                // The very brightest: longer spikes + hot core.
                let (x, y) = (st.x as i32, st.y as i32);
                fb.put_blended(x - 2, y, 0xBED6FF, 0.28 * a);
                fb.put_blended(x + 2, y, 0xBED6FF, 0.28 * a);
                fb.put_blended(x, y - 2, 0xBED6FF, 0.28 * a);
                fb.put_blended(x, y + 2, 0xBED6FF, 0.28 * a);
                fb.put_blended(x, y, st.c, 0.95 * a);
            }
            1 => {
                // Bright: a soft 4-point cross, not a square box.
                let (x, y) = (st.x as i32, st.y as i32);
                fb.put_blended(x - 1, y, 0xBED6FF, 0.22 * a);
                fb.put_blended(x + 1, y, 0xBED6FF, 0.22 * a);
                fb.put_blended(x, y - 1, 0xBED6FF, 0.22 * a);
                fb.put_blended(x, y + 1, 0xBED6FF, 0.22 * a);
                fb.put_blended(x, y, st.c, 0.9 * a);
            }
            _ => fb.put_blended(st.x as i32, st.y as i32, st.c, a),
        }
    }
    // Planets: steady coloured points, the bright pair with a soft cross.
    for p in night.planets.iter() {
        let a = p.a * fade;
        if a < 0.05 {
            continue;
        }
        let (x, y) = (p.x as i32, p.y as i32);
        if p.glow {
            fb.put_blended(x - 1, y, 0xBED6FF, 0.25 * a);
            fb.put_blended(x + 1, y, 0xBED6FF, 0.25 * a);
            fb.put_blended(x, y - 1, 0xBED6FF, 0.25 * a);
            fb.put_blended(x, y + 1, 0xBED6FF, 0.25 * a);
        }
        fb.put_blended(x, y, p.c, 0.95 * a);
    }
    // The great comet: a bright head and a long anti-sunward tail.
    if let Some(c) = &night.comet {
        for t in 0..28i32 {
            let a = 0.5 * (1.0 - t as f32 / 28.0) * fade;
            fb.put_blended(
                (c.x + c.tx * (t as f32 * 1.5)) as i32,
                (c.y + c.ty * (t as f32 * 1.5)) as i32,
                0xB4DCFF,
                a,
            );
        }
        fb.fill_blended(c.x as i32, c.y as i32, 2, 2, 0xEBF5FF, 0.95 * fade);
    }
}

// ---------------------------------------------------------------- meteors

/// The meteor layer: streaks alive at `wall_ms` (real wall clock, so they
/// animate even with a `--time` override), drawn into the *composite* frame
/// (rows 0..`band_h` — present's current_fb, not the sky fb, because the sky
/// band is only recomposited once a minute). Returns the swept rect.
pub fn meteor_layer(
    fb: &mut Framebuffer,
    sky: &Framebuffer,
    night: &NightSky,
    wall_ms: i64,
    band_h: i32,
    fade: f32,
) -> Option<render::Rect> {
    if fade < 0.3 || fb.w == 0 || band_h <= 0 {
        return None;
    }
    let streaks = astro::meteors_now(wall_ms, night.ms_sky);
    if streaks.is_empty() {
        return None;
    }
    let w = fb.w as f32;
    let h = band_h as f32;
    let mut bounds: Option<render::Rect> = None;
    for m in streaks {
        let (dx, dy) = if m.shower {
            // Away from the radiant, in band space.
            let (rx, ry) = match night.radiant {
                Some((rx, ry, _)) => (rx, ry),
                None => (0.5, 0.3),
            };
            let (vx, vy) = (m.x01 - rx, m.y01 - ry);
            let n = (vx * vx + vy * vy).sqrt().max(0.001);
            (vx / n, vy / n)
        } else {
            // A sporadic: flatter than the shower streaks.
            (m.angle.cos(), m.angle.sin() * 0.55)
        };
        // 11 points along the path, fading behind the head (the old 850 ms
        // streak, dot-for-dot).
        for tl in 0..11i32 {
            let tp = m.prog - tl as f32 * 0.028;
            if tp < 0.0 {
                break;
            }
            let x = (m.x01 + tp * m.travel * dx) * w;
            let y = (m.y01 + tp * m.travel * dy) * h;
            let a = 0.9 * (1.0 - tl as f32 / 11.0) * (1.0 - (m.prog - 0.5).abs() * 0.6)
                * m.bright
                * fade;
            if a < 0.02 {
                continue;
            }
            let sz = if tl < 2 { 2 } else { 1 };
            // B45c: only pixels that are still bare sky. Land, treeline,
            // props and buildings differ from the sky layer and are skipped.
            for xx in x as i32..x as i32 + sz {
                let yy = y as i32;
                if xx < 0 || yy < 0 || xx >= fb.w as i32 || yy >= band_h || yy >= sky.h as i32 {
                    continue;
                }
                if sky.w != fb.w {
                    continue;
                }
                let i = yy as usize * fb.w + xx as usize;
                if (fb.px()[i] ^ sky.px()[i]) & 0x00FF_FFFF != 0 {
                    continue;
                }
                fb.put_blended(xx, yy, 0xFFFCE1, a);
            }
            bounds = expand(bounds, x as i32, y as i32, sz);
        }
    }
    bounds
}

#[inline]
fn expand(r: Option<render::Rect>, x: i32, y: i32, pad: i32) -> Option<render::Rect> {
    let p = pad + 1;
    match r {
        None => Some(render::Rect::new(x - p, y - p, x + p, y + p)),
        Some(r) => Some(render::Rect::new(
            r.x0.min(x - p),
            r.y0.min(y - p),
            r.x1.max(x + p),
            r.y1.max(y + p),
        )),
    }
}

// ---------------------------------------------------------------- gradient

/// A 4×4 ordered dither (Bayer). Pixel art wants its gradients stepped in
/// visible pixels, not in 200-px bands: every horizontal ramp below is dithered
/// with this, and the band edges it creates are the 1-px kind.
const BAYER4: [[u8; 4]; 4] = [
    [0, 8, 2, 10],
    [12, 4, 14, 6],
    [3, 11, 1, 9],
    [15, 7, 13, 5],
];

#[inline]
fn dither(x: i32, y: i32) -> i32 {
    BAYER4[(y & 3) as usize][(x & 3) as usize] as i32 - 8
}

/// The sky band as one 2-D gradient (B104/D96): a vertical zenith → mid →
/// horizon ramp, a warm wash that radiates from the sun's own column (the
/// golden hour through the last of the red), then the earth's shadow and the
/// Belt of Venus rising opposite the sun. Written into the framebuffer rows
/// directly, with the horizontal weight quantised to 128 levels and dithered
/// half a level, so the pass costs one table read and one write per pixel and
/// never bands.
fn gradient_to(s: &SkyState, pal: &Palette, fb: &mut Framebuffer, horizon_y: i32) {
    if fb.h == 0 {
        // B35: a scene with no sky band hands the sky a zero-height buffer.
        return;
    }
    // The gradient has to run over the *sky band* (D43/B20), not the whole
    // frame: with a 24 % band the old full-height ramp put nothing but the
    // zenith colour in it, which is why the band came out flat.
    let hor = horizon_y.clamp(1, fb.h as i32);
    let w = fb.w as i32;
    if w <= 0 {
        return;
    }
    // A warm horizon deepens the top of the sky towards blue/violet (B20
    // answer 4: deep blue/violet → orange/gold), the way a real sunset does;
    // a neutral or night sky is left alone.
    let warm = ((palette::r(pal.horizon) as i32 - palette::b(pal.horizon) as i32) as f32
        + (palette::r(pal.sun_sky) as i32 - palette::b(pal.sun_sky) as i32) as f32
        * pal.sun_wash)
        .max(0.0)
        / 200.0;
    let warm = warm.clamp(0.0, 1.0);
    let top = palette::mix(pal.zenith, 0x3D3A78, 0.70 * warm);
    // The middle of a sunset sky is dustier than either anchor, so pull it
    // towards its own grey (the mock-ups' mauve, not hot pink).
    let grey = {
        let l = (0.30 * palette::r(pal.mid) as f32
            + 0.59 * palette::g(pal.mid) as f32
            + 0.11 * palette::b(pal.mid) as f32) as u8;
        palette::rgb(l, l, l)
    };
    let mid = palette::mix(pal.mid, grey, 0.18 * warm);

    // The warm wash's column weight: full at the sun, a fifth of it at the far
    // edge, falling off with the square of the distance. Quantised to 128 steps
    // and dithered (below), which is fine enough that no step is a contour.
    const LEVELS: i32 = 128;
    let sf = crate::backdrop::sun_fraction(s);
    let wash = pal.sun_wash;
    let mut col_w: Vec<u8> = Vec::with_capacity(w as usize);
    if wash > 0.02 {
        for x in 0..w {
            let d = (x as f32 / w as f32 - sf).abs();
            let near = (1.0 - d / 0.62).max(0.0);
            let k = (0.16 + 0.84 * near * near) * wash;
            col_w.push((k * LEVELS as f32).round().clamp(0.0, LEVELS as f32) as u8);
        }
    } else {
        col_w.resize(w as usize, 0);
    }

    // Per row: the vertical base colour, then the 16 steps towards the sun's
    // own low colour. 16 mixes a row, no floats per pixel.
    let mut cols = [0u32; 128];
    let fw = fb.w;
    let fh = fb.h;
    // The rows are written straight into the framebuffer, so the clip is read
    // once here rather than per pixel (the sky is normally drawn unclipped).
    let clip = fb.clip();
    let cx0 = clip.x0.clamp(0, fw as i32) as usize;
    let cx1 = clip.x1.clamp(0, fw as i32) as usize;
    let ry0 = clip.y0.clamp(0, fh as i32) as i32;
    let ry1 = clip.y1.clamp(0, fh as i32) as i32;
    let fy1 = ry1;
    // The gradient meets its own horizon colour just above the far-ground
    // strip (the same `fg` the backdrop uses), not behind the treeline — the
    // band's last 10 % is ground, and a horizon colour hidden under it is a
    // gradient that stops early.
    let hor_vis = (hor - ((hor as f32 * 0.10) as i32).clamp(10, 44)).max(24) as f32;
    let px = fb.px_mut();
    for y in ry0..hor.min(ry1) {
        let u = (y as f32 / hor_vis).clamp(0.0, 1.0);
        let base = if u < 0.55 {
            let t = u / 0.55;
            palette::mix(top, mid, t * t * (3.0 - 2.0 * t))
        } else {
            let t = (u - 0.55) / 0.45;
            palette::mix(mid, pal.horizon, t * t * (3.0 - 2.0 * t))
        };
        // The sun's colour hugs the horizon: full at the land line and gone
        // towards the top of the band — the warm side of the sky, not a beam.
        let hug = u * u;
        if wash > 0.02 {
            for (i, c) in cols.iter_mut().enumerate() {
                *c = palette::mix(base, pal.sun_sky, hug * i as f32 / (LEVELS - 1) as f32);
            }
        } else {
            for c in cols.iter_mut() {
                *c = base;
            }
        }
        let row = y as usize * fw;
        let band = &mut px[row + cx0..row + cx1];
        if wash > 0.02 {
            for (i, slot) in band.iter_mut().enumerate() {
                let x = cx0 + i;
                // A 4×4 ordered dither of at most one step: it hides a 1/64
                // step in the ramp without turning it into stripes.
                // Half a level of ordered dither: it hides the step where two
                // levels meet and leaves the ramp's own direction alone.
                let j = if dither(x as i32, y) >= 0 { 1 } else { 0 };
                let l = (col_w[x] as i32 + j).clamp(0, LEVELS - 1);
                *slot = cols[l as usize];
            }
        } else {
            band.fill(base);
        }
    }
    // Below the land line the sky framebuffer holds the last row's colour; the
    // scene paints over it, but the band's own blit must not be a hole.
    for y in hor.max(ry0)..fy1 {
        let row = y as usize * fw;
        px[row + cx0..row + cx1].fill(pal.horizon);
    }
    // The earth's shadow and the Belt of Venus (B104): low in the band, over
    // the horizon *opposite* the sun, rising as the sun sinks.
    belt_of_venus(s, pal, fb, hor, w);
}

/// The earth's shadow and the Belt of Venus (D96): after the sun sets, the sky
/// opposite it shows a flat blue-grey wedge — the earth's own shadow on the
/// atmosphere — with a rose band over it. Both are *horizontal* bands that
/// stretch across the frame and fade away from the anti-solar point; the trees
/// and the ridges cover the bottom of the shadow, which is where it is in a
/// real photograph too.
fn belt_of_venus(s: &SkyState, pal: &Palette, fb: &mut Framebuffer, hor: i32, w: i32) {
    let belt = pal.belt;
    if belt <= 0.03 || hor < 24 || w < 24 {
        return;
    }
    let band = hor as f32;
    // How far the sun is below the horizon decides how high the shadow climbs:
    // it is the atmosphere's own slope, so it grows with the sun's depression.
    let dip = (-s.sun_alt).clamp(0.0, 12.0) as f32;
    let h_shadow = band * (0.115 + 0.020 * dip) * belt;
    let h_pink = band * (0.245 + 0.022 * dip) * belt;
    let anti = ((crate::backdrop::sun_fraction(s) + 0.5) % 1.0) * w as f32;
    let reach = 0.70 * w as f32;
    // The horizon's own colour under each band, so neither floats: the shadow
    // is the horizon gone blue-grey and dark, the belt the horizon gone rose.
    let shadow_c = palette::mix(
        palette::mix(pal.belt_shadow, pal.horizon, 0.22),
        pal.horizon,
        0.55 * (1.0 - belt),
    );
    let pink_c = palette::mix(
        palette::mix(pal.belt_pink, pal.horizon, 0.24),
        pal.horizon,
        0.55 * (1.0 - belt),
    );
    // How much of each band is left this far from the anti-solar point: it is
    // strongest opposite the sun and fades to nothing at the sun's own side.
    let mut fall = Vec::with_capacity(w as usize);
    for x in 0..w {
        let off = ((x as f32 - anti).abs() / reach).min(1.0);
        fall.push((1.0 - off * off).clamp(0.0, 1.0));
    }
    let fw = fb.w;
    let pc = fb.px_mut();
    let rows_shadow = h_shadow.max(3.0) as i32;
    let rows_pink = h_pink.max(4.0) as i32;
    // The shadow: a flat slab over the land line, its top edge fading out over
    // a tenth of its own height (dithered, so no ruled line).
    for k in 0..rows_shadow {
        let y = hor - 1 - k;
        if y < 0 {
            continue;
        }
        let q = k as f32 / rows_shadow as f32;
        let top = ((1.0 - q) / 0.22).clamp(0.0, 1.0).min(1.0);
        let a_row = (0.55 * top).min(1.0);
        if a_row < 0.01 {
            continue;
        }
        let row = y as usize * fw;
        for x in 0..w {
            let a = a_row * fall[x as usize] + dither(x, y) as f32 * 0.010;
            if a > 0.01 {
                pc[row + x as usize] = palette::blend(pc[row + x as usize], shadow_c, a.min(0.9));
            }
        }
    }
    // The Belt of Venus: rose over the shadow, brightest just above it, fading
    // up into the violet of the blue hour.
    for k in 0..rows_pink {
        let y = hor - 1 - rows_shadow - k;
        if y < 0 {
            continue;
        }
        let q = k as f32 / rows_pink as f32;
        // Up from the shadow it is strongest, then it thins out: a smooth
        // hump, so the band has no edge at either end.
        let a_row = (q / 0.18).clamp(0.0, 1.0) * (1.0 - q).powf(0.9) * 0.85;
        if a_row < 0.01 {
            continue;
        }
        let row = y as usize * fw;
        for x in 0..w {
            let a = a_row * fall[x as usize] + dither(x, y) as f32 * 0.008;
            if a > 0.01 {
                pc[row + x as usize] = palette::blend(pc[row + x as usize], pink_c, a.min(0.85));
            }
        }
    }
}

/// B205: the Moon's screen row. On the night field's old linear `band_y` the
/// land of the product view covered everything below ~40° of altitude, so a
/// crescent (always low, near the sun) was never on screen. It rises from the
/// ridge line ([`screen_pos_at`]'s alt 0) on the night field's [`field_y`].
pub fn moon_y(alt: f64, h: usize, horizon_y: i32) -> f32 {
    // B205 r2: the night field's own mapping, so the Moon sits among its stars.
    field_y(alt, horizon_y, h)
}

/// Screen position from alt/az (deg), for a fixed south-facing camera at
/// mid-northern latitudes (the view the city uses, P3/D7): south = centre of
/// the horizon, east = left, west = right; the horizon sits at 72% of the
/// frame height and the zenith at 5%.
pub fn screen_pos_at(alt: f64, az: f64, w: usize, h: usize, horizon_y: i32) -> (f32, f32) {
    let hor_y = horizon_y as f32;
    let top_y = 0.04 * h as f32;
    let from_south = (az - 180.0).abs().min(180.0);
    let east = az < 180.0;
    let f = (from_south / 180.0) as f32 * 0.42;
    let x = if east { 0.5 - f } else { 0.5 + f };
    // B104c: The ridge crest sits around ~0.68 of the sky band.
    // The sun clears the ridge tops when above the horizon, sits right on the ridge crest
    // at the sunset crossing, and sinks behind them as it sets.
    let ridge_y = hor_y * 0.68;
    let y = if alt >= 0.0 {
        let a = (alt / 14.0).clamp(0.0, 1.0).sqrt() as f32;
        ridge_y - a * (ridge_y - top_y)
    } else {
        let sink = (-alt / 2.0).clamp(0.0, 1.0) as f32;
        ridge_y + sink * (hor_y - ridge_y)
    };
    (x * w as f32, y)
}

/// Soft glow around the sun plus a band of horizon light at its azimuth.
///
/// B104: the halo is the sunset's own size. It grows from a 72-px lamp at noon
/// to a 200-px dome as the sun reaches the horizon, and its colour comes from
/// the sky right at the sun (hot orange-red) rather than a fixed gold, so a
/// December sunset and a June one are different pictures. The falloff is
/// dithered rather than smooth-quadratic, so the halo reads as steps of pixel
/// art and not as a Photoshop radial blur.
fn glow(pos: (f32, f32), pal: &Palette, fb: &mut Framebuffer, cover: f32) {
    let (cx, cy) = (pos.0 as i32, pos.1 as i32);
    // B104b: the halo bloom reddens into a rich orange-red aureole at sunset,
    // with a brilliant gold/white core bloom around the sun disc.
    let sunset_red = palette::mix(0xFF3810, pal.sun_sky, 0.45);
    let warm = palette::mix(
        palette::mix(pal.sun_sky, 0xFFD288, 0.50),
        sunset_red,
        (pal.sun_glow * 0.75).min(0.85),
    );
    let core = palette::mix(0xFFFFEE, 0xFFE890, (pal.sun_glow * 0.40).min(0.65));
    // An *ellipse*: low over the horizon, sunlight spreads along it, so the
    // aureole is twice as wide as it is tall. Drawn as one pass of blended
    // pixels with a dithered falloff (rings of a smooth radial gradient read as
    // contours at this size).
    let rx = (75.0 + 155.0 * pal.sun_glow) as i32;
    let ry = ((rx as f32) * (0.60 - 0.10 * pal.sun_glow)).max(28.0) as i32;
    let peak = (0.45 + 0.35 * pal.sun_glow) * (1.0 - 0.55 * (cover - 0.55).max(0.0));
    for dy in -ry..=ry {
        let ny = dy as f32 / ry as f32;
        // More light below the sun than above it: the horizon is in the way.
        let below = if dy > 0 { 1.0 } else { 0.88 };
        for dx in -rx..=rx {
            let nx = dx as f32 / rx as f32;
            let d2 = nx * nx + ny * ny;
            if d2 > 1.0 {
                continue;
            }
            let d = d2.sqrt();
            // A gentler-than-quadratic falloff: a sunset's bloom reaches a
            // long way across the sky before it fades out.
            let mut a = peak * below * (1.0 - d).powf(1.48);
            a += dither(cx + dx, cy + dy) as f32 * peak * 0.010;
            if a > 0.004 {
                let a = a.min(0.88);
                let inner = (1.0 - d / 0.34).clamp(0.0, 1.0);
                let c = if inner > 0.0 { palette::mix(warm, core, inner.powf(1.15)) } else { warm };
                fb.put_blended(cx + dx, cy + dy, c, a);
            }
        }
    }
}

/// B205: when crepuscular rays exist. The sun must be low (< 15°: shafts are
/// long and visible only through a long air path), the cloud broken (Open-Meteo
/// `cloud_cover` 20–70 %: a clear sky has no edge to cast a shadow, a deck no
/// gap), and no fog (fog scatters the beam everywhere, so there is no shaft
/// edge). Shafts radiate from the real sun's azimuth (the sun's screen
/// position) and run away from it.
pub fn rays_allowed(s: &SkyState) -> bool {
    let cover = s.cloud.clamp(0.0, 1.0);
    s.sun_alt < 15.0 && s.sun_alt > -3.5 && (0.20..=0.70).contains(&cover) && s.fog < 0.15
}

/// B205: anticrepuscular rays are the rarer case — a sun within a few degrees
/// of the horizon and a mid cover with clear air between.
pub fn anti_rays_allowed(s: &SkyState) -> bool {
    let cover = s.cloud.clamp(0.0, 1.0);
    rays_allowed(s) && s.sun_alt < 6.0 && s.sun_alt > -2.0 && (0.30..=0.60).contains(&cover) && s.rain < 0.05
}

/// Anticrepuscular rays: a faint fan rising from the antisolar point (on the
/// horizon opposite the sun), a third of the crepuscular strength.
fn anti_rays(pos: (f32, f32), pal: &Palette, fb: &mut Framebuffer, horizon_y: i32, s: &SkyState) {
    let (cx, cy) = pos;
    let band = (horizon_y.max(8)) as f32;
    let k = 0.35 * pal.sun_wash * (1.0 - (s.sun_alt / 6.0).clamp(0.0, 1.0) * 0.5) as f32;
    if k < 0.08 {
        return;
    }
    let col = palette::mix(pal.mid, 0xFFE6D0, 0.35);
    const N: i32 = 9;
    let len = band * 0.75;
    for i in 0..N {
        let t = (i as f32 + 0.5) / N as f32;
        let ang = -std::f32::consts::PI * (0.12 + 0.76 * t);
        let (dx, dy) = (ang.cos(), ang.sin());
        let h = crate::palette::hash01(0x51A7 + i as u64 * 11);
        let strength = k * (0.30 + 0.70 * h);
        let mut step = 6.0f32;
        while step < len {
            let x = cx + dx * step;
            let y = cy + dy * step;
            if y < 0.0 || y >= band || x < 0.0 || x >= fb.w as f32 {
                break;
            }
            let u = step / len;
            // Converging on the antisolar point: narrow at the horizon, wide up.
            let half = (1.0 + 3.0 * u) as i32;
            let a = strength * 0.12 * (1.0 - u).powf(1.1) * (u * 6.0).min(1.0);
            let (xi, yi) = (x as i32, y as i32);
            for o in -half..=half {
                let edge = 1.0 - (o.abs() as f32 / (half as f32 + 1.0));
                let aa = a * edge;
                if aa > 0.006 {
                    fb.put_blended(xi + o, yi, col, aa.min(0.3));
                }
            }
            step += 4.0;
        }
    }
}

/// Crepuscular rays (B104): shafts of sunlight through the gaps in a broken
/// cloud deck, fanning up from the sun and widening as they go. Drawn into the
/// *sky*, before the per-frame cloud pass, so a cloud interrupts a ray exactly
/// the way a real one does: the ray only exists in the gap.
fn rays(pos: (f32, f32), pal: &Palette, fb: &mut Framebuffer, horizon_y: i32, s: &SkyState) {
    let (cx, cy) = pos;
    let band = (horizon_y.max(8)) as f32;
    // The shafts are brightest when the sun is low: that is when they are long.
    let k = pal.sun_wash * (1.0 - (s.sun_alt / 22.0).clamp(0.0, 1.0) * 0.7) as f32;
    if k < 0.15 {
        return;
    }
    let col = palette::mix(pal.sun_sky, 0xFFF0CC, 0.55);
    const N: i32 = 13;
    let len = band * 1.05;
    for i in 0..N {
        // A fan across the upper half of the compass: never below the sun.
        let t = (i as f32 + 0.5) / N as f32;
        let ang = -std::f32::consts::PI * (0.06 + 0.88 * t);
        let (dx, dy) = (ang.cos(), ang.sin());
        // Each shaft has its own strength and width: a fan is never even.
        let h = crate::palette::hash01(0x9A17 + i as u64 * 7);
        let strength = k * (0.35 + 0.65 * h);
        let mut step = 8.0f32;
        while step < len {
            let x = cx + dx * step;
            let y = cy + dy * step;
            if y < 0.0 || y >= band || x < 0.0 || x >= fb.w as f32 {
                break;
            }
            let u = step / len;
            // Wide and faint far out, narrow and bright close in.
            let half = (1.0 + 2.4 * u) as i32;
            let a = strength * 0.20 * (1.0 - u).powf(1.3);
            let xi = x as i32;
            let yi = y as i32;
            for o in -half..=half {
                let xx = xi + o;
                let edge = 1.0 - (o.abs() as f32 / (half as f32 + 1.0));
                let d = dither(xx, yi) as f32 * 0.01;
                let aa = a * edge + d * a;
                if aa > 0.006 {
                    fb.put_blended(xx, yi, col, aa.min(0.5));
                }
            }
            step += 4.0;
        }
    }
}

fn sun_disc_at(pos: (f32, f32), s: &SkyState, pal: &Palette, fb: &mut Framebuffer) {
    sun_disc_xy(pos, s, pal, fb);
}

fn sun_disc_xy(pos: (f32, f32), s: &SkyState, pal: &Palette, fb: &mut Framebuffer) {
    let (cx, cy) = pos;
    let cx = cx.round() as i32;
    let cy = cy.round() as i32;
    let r = 11i32;
    let alt = s.sun_alt;

    // B104d: Round (aspect 1.0) while sun is > 1° up; flatten only in the last
    // ~1° of altitude, and only to 0.80 — real refraction is subtle.
    let squash = if alt > 1.0 {
        1.0f32
    } else {
        let refrac = (1.0 - alt).clamp(0.0, 1.0) as f32;
        1.0 - 0.20 * refrac
    };

    // B104d: No outline ring — the disc is a filled core whose *whole* colour
    // warms to orange-red as it sinks.
    let sun_col = if alt > 12.0 {
        palette::rgb(255, 255, 250)
    } else if alt > 2.0 {
        let t = ((alt - 2.0) / 10.0) as f32;
        palette::rgb(255, (238.0 + 17.0 * t) as u8, (180.0 + 70.0 * t) as u8)
    } else if alt > 0.0 {
        let t = (alt / 2.0) as f32;
        palette::rgb(255, (205.0 + 33.0 * t) as u8, (120.0 + 60.0 * t) as u8)
    } else {
        let t = (-alt / 2.0).clamp(0.0, 1.0) as f32;
        palette::rgb(255, (205.0 - 75.0 * t) as u8, (120.0 - 75.0 * t) as u8)
    };

    // Smooth outer bloom fading out seamlessly (no ring at its edge) (B104d)
    let bloom_r = (r as f32 * 2.0).round() as i32;
    for dy in -bloom_r..=bloom_r {
        let ny = dy as f32 / (bloom_r as f32 * squash);
        for dx in -bloom_r..=bloom_r {
            let nx = dx as f32 / bloom_r as f32;
            let d2 = nx * nx + ny * ny;
            if d2 > 1.0 {
                continue;
            }
            let d_disc = (d2.sqrt() * bloom_r as f32) / r as f32;
            if d_disc > 1.0 {
                let u = ((d_disc - 1.0) / (2.0 - 1.0)).clamp(0.0, 1.0);
                let bloom_a = 0.35 * (1.0 - u).powf(1.8) * (1.0 - 0.40 * s.cloud);
                let bloom_col = palette::mix(sun_col, pal.sun_sky, u * 0.50);
                fb.put_blended(cx + dx, cy + dy, bloom_col, bloom_a);
            }
        }
    }

    // Disc fill with soft anti-aliased edge pixels (no outline ring) (B104d)
    let edge_r = (r as f32 * 1.06).ceil() as i32;
    for dy in -edge_r..=edge_r {
        let ny = dy as f32 / (r as f32 * squash);
        for dx in -edge_r..=edge_r {
            let nx = dx as f32 / r as f32;
            let d = (nx * nx + ny * ny).sqrt();
            if d <= 0.88 {
                fb.put(cx + dx, cy + dy, sun_col);
            } else if d <= 1.06 {
                let edge_a = ((1.06 - d) / 0.18).clamp(0.0, 1.0);
                fb.put_blended(cx + dx, cy + dy, sun_col, edge_a);
            }
        }
    }
}

/// Moon: a disc drawn with its phase. B205: the lit side is turned by the
/// real bright-limb angle (`s.moon_limb`, Meeus ch.48 χ − q) so it points at
/// the real sun, and the terminator is the ellipse `u = (1 − 2k)·√(1 − v²)` in
/// the limb frame, with `k` the real illuminated fraction (Meeus 48.1). The
/// dark side is only a faint earthshine (Leonardo's "ashen light"), strongest
/// on a thin crescent (k < ~0.3) and gone towards full — a gibbous Moon's dark
/// part is not visible against the sky.
/// B45: an eclipse takes a dark bite from the lit limb (`bite` = umbral
/// magnitude), and near totality (`blood`) the whole disc goes copper-red —
/// a partial is a bite out of a still-white Moon, which is what a partial
/// actually looks like. `wgt` (B45b item 2) is the compositors' sky weight:
/// the disc fades out behind the land dissolve instead of shining over it.
fn moon_disc_xy(pos: (f32, f32), s: &SkyState, fb: &mut Framebuffer, bite: f32, blood: bool, wgt: f32) {
    let (cx, cy) = pos;
    let cx = cx.round() as i32;
    let cy = cy.round() as i32;
    // Fully on screen → solid stamps, as reviewed; fading → blended.
    let solid = wgt >= 0.999;
    // B62: a blood moon is the spectacle, not a detail: a wider copper disc
    // (17 px across) in a glow, so it reads at 1x on a 1440p monitor.
    // B205 r2: r 8 (was 5) so a crescent's phase and limb read at phone size.
    let r = if blood { 10 } else { 8 };
    let lit_k = s.moon_illum.clamp(0.0, 1.0);
    let term_k = 1.0 - 2.0 * lit_k;
    // Unit vector of the bright limb on screen (y down): `moon_limb` is from
    // the zenith, counter-clockwise (towards screen-left).
    let (sl, cl) = (s.moon_limb.to_radians().sin(), s.moon_limb.to_radians().cos());
    let (lx, ly) = (-sl, -cl);
    // Earthshine on the dark side: Danjon's ashen light is ~10⁻⁴ of the lit
    // side, visible to the eye only on a thin crescent in a dark sky.
    let earthshine = (0.30 * (1.0 - lit_k / 0.30).clamp(0.0, 1.0)) as f32;
    // B205: the lit surface is nearly as bright per pixel at any phase (the
    // whole Moon is fainter at a crescent because less of it is lit, not
    // because the lit part dims: the opposition surge gives full ~+25 %), so a
    // crescent's sliver reads as bright as a full Moon's face.
    let bright: f32 = 0.85 + 0.15 * s.moon_illum as f32;
    let col = if blood {
        palette::rgb(184, 60, 40)
    } else {
        moon_col(bright)
    };
    let dark_col = if blood {
        palette::rgb(122, 40, 24)
    } else {
        palette::rgb(150, 158, 178)
    };
    let r2 = (r as f32) * (r as f32);
    // A soft halo at night (the old code's lighter-mode rim).
    let halo_col = if blood { 0xC83C28 } else { 0xDCE2F0 };
    let halo_a = (0.05 + 0.14 * s.moon_illum as f32) * bright;
    if blood {
        let reach = 26i32;
        for dy in -reach..=reach {
            for dx in -reach..=reach {
                let d = ((dx * dx + dy * dy) as f32).sqrt();
                if d > r as f32 - 0.5 && d < reach as f32 {
                    let f = 1.0 - (d - r as f32) / (reach as f32 - r as f32);
                    fb.put_blended(cx + dx, cy + dy, 0xC83C28, 0.62 * f.powf(1.6) * wgt);
                }
            }
        }
    }
    for dy in -(r + 2)..=(r + 2) {
        for dx in -(r + 2)..=(r + 2) {
            let d2 = (dx * dx + dy * dy) as f32;
            if d2 > r2 + 2.0 && d2 < (r as f32 + 2.5).powi(2) {
                fb.put_blended(cx + dx, cy + dy, halo_col, halo_a * wgt);
            }
        }
    }
    for dy in -r..=r {
        for dx in -r..=r {
            let d2 = (dx as f32) * (dx as f32) + (dy as f32) * (dy as f32);
            if d2 > r2 + if blood { 2.0 } else { 0.0 } {
                continue;
            }
            let (nx, ny) = (dx as f64 / r as f64, dy as f64 / r as f64);
            // Limb frame: u along the bright limb, v across it.
            let u = nx * lx + ny * ly;
            let v = -nx * ly + ny * lx;
            let term = term_k * (1.0 - v * v).max(0.0).sqrt();
            let lit = u > term;
            let mut c = if lit { col } else { dark_col };
            if blood {
                // Lit from one edge by the sunrise and sunset ringing the Earth
                // (the copper is brightest on the limb nearest the umbra's rim).
                let g = (0.5 - 0.35 * (nx + ny)).clamp(0.0, 1.0) as f32;
                c = palette::mix(palette::rgb(110, 34, 22), palette::rgb(206, 84, 54), g);
            }
            // The umbra eats the disc from one limb (screen-left of the
            // anti-solar edge, like the old draw).
            if !blood && bite > 0.0 {
                let sh_edge = -(r as f32) + 2.0 * r as f32 * bite;
                if (dx as f32) <= sh_edge {
                    c = palette::rgb(96, 44, 36);
                }
            }
            if !lit && !blood && bite <= 0.0 {
                // The dark side: earthshine only (B205), over the sky.
                if earthshine > 0.0 {
                    fb.put_blended(cx + dx, cy + dy, dark_col, earthshine * wgt);
                }
            } else if lit || !blood {
                if solid {
                    fb.put(cx + dx, cy + dy, c);
                } else {
                    fb.put_blended(cx + dx, cy + dy, c, wgt);
                }
            }
        }
    }
}

#[inline]
fn moon_col(bright: f32) -> u32 {
    #[allow(non_upper_case_globals)]
    const MOON_BASE: u32 = 0xA0AEC9;
    let (r, g, b) = (
        palette::r(MOON_BASE) as f32,
        palette::g(MOON_BASE) as f32,
        palette::b(MOON_BASE) as f32,
    );
    palette::rgb(
        (r * bright).round() as u8,
        (g * bright).round() as u8,
        (b * bright).round() as u8,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state;

    const SITE_LAT: f64 = 41.0;
    const SITE_LON: f64 = -75.0;
    // 21 June 2026 00:00 local (EDT) / 21 December 2026 00:00 local (EST).
    const JUN21: i64 = 1_782_014_400_000;
    const DEC21: i64 = 1_797_829_200_000;

    fn night_state(ms: i64) -> (crate::SkyState, crate::Palette) {
        let s = state(ms, SITE_LAT, SITE_LON);
        let pal = crate::palette(&s);
        (s, pal)
    }

    #[test]
    fn draw_is_deterministic() {
        // Night sky, so the star field (the seed-dependent part) is present.
        let render = |seed: u64| {
            let (s, pal) = night_state(JUN21 + 1 * 3_600_000);
            let mut fb = Framebuffer::new(960, 540);
            draw(&s, &pal, &mut fb, seed);
            fb.px().to_vec()
        };
        assert_eq!(render(42), render(42), "same seed → same image");
        assert_ne!(render(42), render(43), "different seed → different clouds");
    }

    #[test]
    fn night_field_reuses_its_cache() {
        // `ms_sky` is stamped only on rebuild, so it proves whether a draw
        // replayed the cache or rebuilt (the B45 cost rule: at most once a
        // minute).
        let (s, pal) = night_state(JUN21 + 1 * 3_600_000);
        let mut fb = Framebuffer::new(960, 540);
        let hy = fb.h as i32 * 72 / 100;
        let mut night = NightSky::default();
        // B205: a dark site (lp 0.08 → limiting magnitude ~4.2) shows hundreds
        // of catalogue stars.
        draw_with_treatment(&s, &pal, &mut fb, 42, hy, 0, Horizon::default(), &mut night, 0.08);
        let n0 = night.stars.len();
        assert!(n0 > 250, "a dark site should show hundreds of stars, got {n0}");
        let mut s2 = s;
        s2.ms += 1_000; // one second later: same minute bucket → no rebuild
        draw_with_treatment(&s2, &pal, &mut fb, 42, hy, 0, Horizon::default(), &mut night, 0.08);
        assert_eq!(night.ms_sky, s.ms, "same minute → cached replay, no rebuild");
        let mut s3 = s;
        s3.ms += 61_000; // a minute later: rebuild
        draw_with_treatment(&s3, &pal, &mut fb, 42, hy, 0, Horizon::default(), &mut night, 0.08);
        assert_eq!(night.ms_sky, s3.ms, "new minute → rebuild");
        let drift = (night.stars.len() as i32 - n0 as i32).abs();
        assert!(drift <= 12, "a minute of rotation moved {drift} stars across the cutoffs");
    }

    #[test]
    fn the_moon_is_lit_on_the_side_of_the_real_sun() {
        // B205: the bright limb follows `moon_limb` (from the zenith, towards
        // screen-left), not a fixed waxing-right / waning-left crescent.
        let (mut s, _) = night_state(JUN21 + 1 * 3_600_000);
        s.moon_illum = 0.25;
        let lum = |fb: &Framebuffer, x: i32, y: i32| {
            let c = fb.px()[(y as usize) * fb.w + x as usize];
            palette::r(c) as u32 + palette::g(c) as u32 + palette::b(c) as u32
        };
        // B205 r2: the disc is r 8; sample 5 px either side (0.6 r, inside a 25 % sliver).
        for (limb, lit, dark) in [(90.0, (-5, 0), (5, 0)), (270.0, (5, 0), (-5, 0)), (0.0, (0, -5), (0, 5)), (180.0, (0, 5), (0, -5))] {
            s.moon_limb = limb;
            let mut fb = Framebuffer::new(40, 40);
            moon_disc_xy((20.0, 20.0), &s, &mut fb, 0.0, false, 1.0);
            let (l, d) = (lum(&fb, 20 + lit.0, 20 + lit.1), lum(&fb, 20 + dark.0, 20 + dark.1));
            assert!(l > d + 150, "limb {limb}: lit {l} vs dark {d}");
        }
        // Earthshine: a thin crescent's dark side shows, a gibbous one's does not.
        s.moon_limb = 90.0;
        let dark_at = |illum: f64| {
            let mut st = s;
            st.moon_illum = illum;
            let mut fb = Framebuffer::new(40, 40);
            moon_disc_xy((20.0, 20.0), &st, &mut fb, 0.0, false, 1.0);
            lum(&fb, 23, 20)
        };
        assert!(dark_at(0.08) > dark_at(0.45) + 40, "{} vs {}", dark_at(0.08), dark_at(0.45));
    }

    #[test]
    fn rays_follow_the_b205_rule() {
        let (mut s, _) = night_state(JUN21 + 1 * 3_600_000);
        s.sun_alt = 5.0;
        s.cloud = 0.45;
        s.fog = 0.0;
        assert!(rays_allowed(&s));
        assert!(anti_rays_allowed(&s));
        s.sun_alt = 16.0;
        assert!(!rays_allowed(&s), "no rays above 15°");
        s.sun_alt = 5.0;
        s.cloud = 0.10;
        assert!(!rays_allowed(&s), "a clear sky has no edges");
        s.cloud = 0.85;
        assert!(!rays_allowed(&s), "a deck has no gaps");
        s.cloud = 0.45;
        s.fog = 0.5;
        assert!(!rays_allowed(&s), "fog scatters the beam");
        s.fog = 0.0;
        s.sun_alt = 10.0;
        assert!(rays_allowed(&s) && !anti_rays_allowed(&s), "anticrepuscular rays are the rarer case");
    }

    #[test]
    fn stars_follow_the_limiting_magnitude() {
        // B205: rural ~4.5, suburb ~3, city centre ~2 (Bortle-like). Count the
        // blits a dark site, a suburb and a downtown keep on the same night.
        let (s, pal) = night_state(JUN21 + 1 * 3_600_000);
        let count = |lp: f32| {
            let mut fb = Framebuffer::new(960, 540);
            let hy = fb.h as i32 * 72 / 100;
            let mut night = NightSky::default();
            draw_with_treatment(&s, &pal, &mut fb, 42, hy, 0, Horizon::default(), &mut night, lp);
            night.stars.len()
        };
        let (rural, suburb, city) = (count(0.0), count(0.4), count(0.9));
        println!("stars: rural {rural}, suburb {suburb}, city {city}");
        // ~half the sky's mag ≤ 4.5 / 3.0 / 2.0 stars (≈ 900 / 170 / 48 all-sky).
        assert!(rural > 250, "rural {rural}");
        assert!((40..=160).contains(&suburb), "suburb {suburb}");
        assert!(city <= 45 && city >= 5, "city {city}");
    }

    #[test]
    fn light_pollution_grows_with_the_city_and_the_night() {
        let (s, _) = night_state(JUN21 + 23 * 3_600_000);
        let empty = light_pollution_for(&s, None);
        let village = light_pollution_for(&s, Some(80));
        let city = light_pollution_for(&s, Some(3_000));
        let metro = light_pollution_for(&s, Some(30_000));
        assert!(empty < village && village < city && city < metro, "{empty} {village} {city} {metro}");
        assert!(metro <= 0.9);
        // The deep-night lull dims the glow.
        let (s3am, _) = night_state(JUN21 + 3 * 3_600_000);
        assert!(light_pollution_for(&s3am, Some(3_000)) < city);
    }

    /// The Perseids frame's instant (2026-08-12 23:00 EDT at the fallback
    /// lon) — the Milky Way crosses high in the band then, so the bed
    /// invariants below have something to bite on.
    fn perseids_ms() -> i64 {
        crate::clock_ms(Some("23:00"), Some("2026-08-12"), -75.0)
    }

    #[test]
    fn orion_is_up_for_the_geminiids_crop() {
        // The 4x Orion deliverable is cut from the Geminids frame; if Orion
        // ever sets before the pinned 23:00 hour, `h45-shots orion_4x` would
        // crop an empty patch (H45 review item). Pin that it cannot.
        use world::moon;
        let ms = crate::clock_ms(Some("23:00"), Some("2026-12-13"), -75.0);
        let lst = moon::lst_hours(ms, -75.0);
        for name in ["Betelgeuse", "Rigel", "Bellatrix", "Saiph", "Alnitak", "Alnilam", "Mintaka"] {
            let Some(n) = astro::NAMED.iter().find(|n| n.name == name) else {
                continue;
            };
            let st = astro::CATALOG[n.idx as usize];
            let (alt, az) = moon::alt_az(st.ra_hours(), st.dec_deg(), lst, 41.0);
            assert!(alt > 2.0, "{name} below the horizon at the Geminids instant ({alt:.0} deg)");
            let x = (az.rem_euclid(360.0) / 360.0) * 2347.0;
            let u = ((alt / 90.0).clamp(0.0, 1.0)) as f32;
            let y = 144.0 - u * (144.0 - 0.04 * 144.0);
            println!("{name}: alt {alt:.1} az {az:.1} -> fb x {x:.0} y {y:.0}");
        }
    }

    #[test]
    fn night_field_blits_never_outshine_the_visible_sky() {
        // B45b item 2: every cached night blit is dimmer than (or equal to)
        // the sky-weight at its own row — nothing renders brighter than the
        // true-sky share of the row, i.e. the field is clipped to sky pixels
        // and fades out behind the land dissolve.
        let (s, pal) = night_state(perseids_ms());
        let mut fb = Framebuffer::new(960, 540);
        let hy = fb.h as i32 * 72 / 100;
        let mut night = NightSky::default();
        draw_with_treatment(&s, &pal, &mut fb, 42, hy, 0, Horizon::default(), &mut night, 0.12);
        assert!(night.stars.len() > 100, "a dark Perseids night needs stars");
        assert!(!night.dabs.is_empty(), "the Milky Way grain should be up");
        for st in night.stars.iter() {
            assert!(st.y < hy as i16 - 2, "a star on the land line row: y={}", st.y);
            assert!(
                st.a <= sky_weight(st.y as f32, hy as i32) + 1e-3,
                "star alpha {} exceeds the sky weight at row {}",
                st.a, st.y
            );
        }
        for d in night.dabs.iter() {
            assert!(d.a <= sky_weight(d.y as f32, hy as i32) + 1e-3);
            assert!(d.a <= 0.30 + 1e-4, "dab alpha above the faint cap: {}", d.a);
        }
        for p in night.planets.iter() {
            assert!(p.a <= sky_weight(p.y as f32, hy as i32) + 1e-3);
        }
    }

    #[test]
    fn a_bright_day_rebuild_skips_the_night_field() {
        // B45b: when the sky is bright the replay is gated on the star fade,
        // so the projection is skipped outright — the cache keeps only the
        // eclipse state. The next night rebuild fills the field again.
        let (s_night, _pal) = night_state(perseids_ms());
        let s = state(crate::clock_ms(Some("12:00"), Some("2026-08-12"), -75.0),
                      SITE_LAT, SITE_LON);
        let mut fb = Framebuffer::new(960, 540);
        let hy = fb.h as i32 * 72 / 100;
        let mut night = NightSky::default();
        night.ensure(&s, fb.w, fb.h, hy, 0.2, false, &CityGlow::NONE);
        assert!(
            night.stars.is_empty() && night.dabs.is_empty(),
            "a bright-sky rebuild must not project the night field"
        );
        night.ensure(&s_night, fb.w, fb.h, hy, 0.2, true, &CityGlow::NONE);
        assert!(night.stars.len() > 100, "the night field comes back");
    }

    /// B104: the earth's shadow and the Belt of Venus are *opposite the sun* —
    /// the low sky on the far side of the frame goes blue-grey under a rose
    /// band while the sun's own side keeps the last of the light.
    #[test]
    fn the_earth_shadow_is_opposite_the_sun() {
        // A December evening with the sun about 5 degrees down.
        let mut st = None;
        for minute in (15 * 60..20 * 60).step_by(2) {
            let s = state(DEC21 + minute as i64 * 60_000, SITE_LAT, SITE_LON);
            if (s.sun_alt + 5.0).abs() < 0.3 {
                st = Some(s);
                break;
            }
        }
        let s = st.expect("no blue-hour minute");
        let pal = crate::palette(&s);
        assert!(pal.belt > 0.6, "the belt should be up 5 degrees after sunset: {}", pal.belt);
        let (w, h) = (1600usize, 400usize);
        let mut fb = Framebuffer::new(w, h);
        fb.reset_clip();
        fb.clear(palette::TRANSPARENT);
        gradient_to(&s, &pal, &mut fb, h as i32);
        let sf = crate::backdrop::sun_fraction(&s);
        let sun_x = (sf * w as f32) as i32;
        let anti_x = (((sf + 0.5) % 1.0) * w as f32) as i32;
        let at = |y: usize, x: i32| {
            let i = y * w + x as usize;
            (
                palette::r(fb.px()[i]) as i32,
                palette::g(fb.px()[i]) as i32,
                palette::b(fb.px()[i]) as i32,
            )
        };
        // Average a few columns, to see past the dither.
        let avg = |y: usize, cx: i32| {
            let mut acc = (0, 0, 0);
            for d in -40..=40 {
                let p = at(y, (cx + d).clamp(0, w as i32 - 1));
                acc.0 += p.0;
                acc.1 += p.1;
                acc.2 += p.2;
            }
            (acc.0 / 81, acc.1 / 81, acc.2 / 81)
        };
        // The earth's shadow: the lowest rows, opposite the sun. It is the air
        // in the earth's own shadow, so it is the blue-grey end of the twilight
        // — bluer than the same row on the sun's side.
        let shadow_y = (h as i32 - (h as f32 * 0.06) as i32) as usize;
        let (sr, _sg, sb) = avg(shadow_y, anti_x);
        let (wr, _wg, wb) = avg(shadow_y, sun_x);
        assert!(
            (sb - sr) > (wb - wr) + 10,
            "the shadow must be the blue side: anti ({sr},{sb}) vs sun ({wr},{wb})"
        );
        // The Belt of Venus over it: the rose band, on the same side.
        let belt_y = (h as i32 - (h as f32 * 0.32) as i32) as usize;
        let (br, _bg, _bb) = avg(belt_y, anti_x);
        assert!(br > sr + 25, "the belt is the rose band over the shadow: {br} vs {sr}");
        // And the sun's own side is still the brighter sky.
        let lum = |c: (i32, i32, i32)| 0.2126 * c.0 as f32 + 0.7152 * c.1 as f32 + 0.0722 * c.2 as f32;
        assert!(
            lum(avg(shadow_y, sun_x)) > lum(avg(shadow_y, anti_x)) + 4.0,
            "the sun's own side keeps the last of the light"
        );
    }

    /// B104: the band is a gradient, not a stack of strips. No column may jump
    /// more than a few levels between one row and the next at any hour.
    #[test]
    fn the_band_has_no_hard_rows() {
        let (w, h) = (400usize, 400usize);
        for minute in [0u32, 300, 600, 660, 720, 780, 900, 1200] {
            let s = state(JUN21 + minute as i64 * 60_000, SITE_LAT, SITE_LON);
            let pal = crate::palette(&s);
            let mut fb = Framebuffer::new(w, h);
            fb.reset_clip();
            fb.clear(palette::TRANSPARENT);
            gradient_to(&s, &pal, &mut fb, h as i32);
            for x in [40usize, 200, 360] {
                for y in 1..(h as i32 - 44) as usize {
                    let a = fb.px()[(y - 1) * w + x];
                    let b = fb.px()[y * w + x];
                    for (p, q) in [
                        (palette::r(a), palette::r(b)),
                        (palette::g(a), palette::g(b)),
                        (palette::b(a), palette::b(b)),
                    ] {
                        let d = (p as i32 - q as i32).abs();
                        // The dither alone moves a column by a level or two;
                        // a band would be tens.
                        assert!(d <= 14, "a {d}-level step between rows {} and {y} at x {x} (minute {minute})", y - 1);
                    }
                }
            }
        }
    }

    #[test]
    fn band_mapping_is_south_centred_and_linear() {
        // South at the centre, east left, west right, north at the edges.
        assert!((band_x(180.0, 1000) - 500.0).abs() < 0.01);
        assert!((band_x(90.0, 1000) - 250.0).abs() < 0.01);
        assert!((band_x(270.0, 1000) - 750.0).abs() < 0.01);
        assert!(band_x(0.0, 1000) < 1.0);
        assert!(band_x(359.9, 1000) > 999.0);
        // The horizon row is alt 0, the top of the band alt 90.
        let y0 = band_y(0.0, 144, 144);
        let y90 = band_y(90.0, 144, 144);
        assert!((y0 - 144.0).abs() < 0.01);
        assert!(y90 < 144.0 * 0.06);
        assert!(band_y(45.0, 144, 144) < 144.0 * 0.55);
    }

    /// B205 r2: the night field lives on the visible band — alt 0 on the ridge
    /// line (as the sun and moon), alt 90 under the top, monotonic, and a 20°
    /// star well clear of the product view's sea horizon (0.58 of the band).
    #[test]
    fn the_night_field_is_on_the_visible_band() {
        let (hy, h) = (432, 432usize);
        assert!((field_y(0.0, hy, h) - 432.0 * 0.68).abs() < 0.5);
        assert!(field_y(90.0, hy, h) < 432.0 * 0.05);
        let mut prev = field_y(0.0, hy, h);
        for a in 1..=90 {
            let y = field_y(a as f64, hy, h);
            assert!(y < prev, "alt {a} not above alt {}", a - 1);
            prev = y;
        }
        assert!(field_y(20.0, hy, h) < 432.0 * 0.58 - 40.0);
        assert_eq!(moon_y(12.0, h, hy), field_y(12.0, hy, h), "the Moon sits among its stars");
    }

    #[test]
    fn meteor_layer_returns_a_bounded_rect() {
        let (s, pal) = night_state(JUN21 + 1 * 3_600_000);
        let mut fb = Framebuffer::new(960, 540);
        let mut night = NightSky::default();
        draw_with_treatment(&s, &pal, &mut fb, 42, 400, 0, Horizon::default(), &mut night, 0.3);
        let fade = 1.0;
        // Scan a minute of wall clock for a live streak.
        let base = 1_782_018_000_000i64;
        let mut found = false;
        for i in 0..1200 {
            if let Some(r) = meteor_layer(&mut fb.clone(), &fb, &night, base + i * 50, 400, fade) {
                found = true;
                assert!(r.width() <= 120 && r.height() <= 60, "meteor rect {r:?}");
                break;
            }
        }
        assert!(found, "no meteor found in a minute of sporadic slots");
    }

    #[test]
    fn meteors_never_touch_land_or_props() {
        // B45c: a night frame whose lower rows (and a column of "props") are
        // land: no meteor pixel may change them, only sky above the line.
        let (s, pal) = night_state(JUN21 + 1 * 3_600_000);
        let mut sky_fb = Framebuffer::new(960, 540);
        let mut night = NightSky::default();
        draw_with_treatment(&s, &pal, &mut sky_fb, 42, 400, 0, Horizon::default(), &mut night, 0.3);
        let land_y = 300usize;
        let mut frame = sky_fb.clone();
        for y in land_y..540 {
            for x in 0..960 {
                frame.px_mut()[y * 960 + x] = 0x203018;
            }
        }
        for y in 0..land_y {
            for x in 400..460 {
                frame.px_mut()[y * 960 + x] = 0x602010; // a tower standing in the sky
            }
        }
        let before = frame.px().to_vec();
        let base = 1_782_018_000_000i64;
        let mut drawn = 0;
        for i in 0..2400 {
            let mut f = frame.clone();
            if meteor_layer(&mut f, &sky_fb, &night, base + i * 50, 400, 1.0).is_some() {
                for (idx, (a, b)) in f.px().iter().zip(before.iter()).enumerate() {
                    if a != b {
                        drawn += 1;
                        let (x, y) = (idx % 960, idx / 960);
                        assert!(y < land_y, "meteor pixel on land at ({x},{y})");
                        assert!(!(400..460).contains(&x), "meteor pixel over a prop at ({x},{y})");
                    }
                }
            }
        }
        assert!(drawn > 0, "no meteor pixel drawn in the scan");
    }

    #[test]
    fn draw_is_fast_at_internal_scale() {
        // The per-redraw cost (replay only — the minute rebuild is measured in
        // the sky-strip bench): must stay well under the debug-build bound.
        let (s, pal) = night_state(JUN21 + 1 * 3_600_000);
        let mut fb = Framebuffer::new(960, 540);
        fb.reset_clip();
        let hy = fb.h as i32 * 72 / 100;
        let mut night = NightSky::default();
        draw_with_treatment(&s, &pal, &mut fb, 42, hy, 0, Horizon::default(), &mut night, 0.3);
        // B244: timed on this thread's own CPU clock, and against a yardstick.
        // On this shared box the wall clock counts the time a thread waits
        // for a core, and the CPU clock still counts a core that runs slower
        // when its neighbours are busy: at load 30 to 60 the same draw cost
        // 12 to 14 ms on master and 7.4 ms at load 11 to 19 (H220), so an
        // absolute bound tested the server, not the code. The yardstick is one
        // blended write to every pixel of the same buffer, run right after
        // each draw so both see the same machine; best of 60 of each.
        fn thread_cpu_ns() -> f64 {
            let mut ts = libc::timespec { tv_sec: 0, tv_nsec: 0 };
            // SAFETY: `ts` is a valid, writable timespec for the call.
            let r = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut ts) };
            assert_eq!(r, 0, "no thread CPU clock");
            ts.tv_sec as f64 * 1e9 + ts.tv_nsec as f64
        }
        let mut yard = Framebuffer::new(960, 540);
        yard.reset_clip();
        let mut best = f64::MAX;
        let mut total = 0.0f64;
        let mut yard_best = f64::MAX;
        for i in 0..60 {
            let start = thread_cpu_ns();
            draw_with_treatment(&s, &pal, &mut fb, 42, hy, 0, Horizon::default(), &mut night, 0.3);
            let per = thread_cpu_ns() - start;
            best = best.min(per);
            total += per;
            let start = thread_cpu_ns();
            for y in 0..540i32 {
                let c = palette::rgb((y / 3) as u8, (i * 3) as u8, 120);
                for x in 0..960i32 {
                    yard.put_blended(x, y, c, (x & 255) as f32 / 255.0);
                }
            }
            yard_best = yard_best.min(thread_cpu_ns() - start);
        }
        std::hint::black_box(&yard);
        let ratio = best / yard_best;
        println!(
            "draw 960×540 night replay (thread CPU): best {best:.0} ns, mean {:.0} ns; one blend per pixel {yard_best:.0} ns; ratio {ratio:.2}",
            total / 60.0
        );
        // Measured (B244, release): 3.54 to 3.63 at load 22, 3.15 to 4.53 with
        // twelve copies running at once (absolute 7.5 to 12.9 ms, which the old
        // 8 ms bound failed); debug 2.15. A draw that grows by about two thirds
        // trips it in either build.
        let bound = 6.0;
        assert!(ratio < bound, "draw took {ratio:.2} blended full-frame passes (bound {bound}): {best:.0} ns");
    }
}
