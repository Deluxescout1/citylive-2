//! Sky + scene-light palettes (B12), a **sequence** through twilight (B104/D96).
//!
//! Every field is a smooth function of the sun's altitude and azimuth (and the
//! moon's altitude for moonlight), so consecutive minutes move smoothly. The
//! palette targets (D4): *bright clear day*, *warm sunset* (golden horizon,
//! pinkish zenith), *moody blue night* with stars and moonlight.
//!
//! B104: a sunset is not one fade. The look is sampled from a table of anchors
//! keyed by the sun's altitude — the golden hour (+10..0°), the sunset itself
//! (0..−4°, red-orange near the sun, pink to violet overhead), the blue hour
//! (−4..−8°, deep blue under a pink Belt of Venus) and the night below it — and
//! then varied by the day (seeded by the date) and by the weather (clear,
//! broken, overcast, and the cleaner air just after rain). Colours are
//! `0xAARRGGBB` via `render::palette::rgb`.

use crate::{SkyState, Color};
use render::palette;

#[inline]
const fn clamp01(v: f32) -> f32 {
    v.max(0.0).min(1.0)
}

/// Smoothstep-based ramp: 0 for `x <= lo`, 1 for `x >= hi`, smooth between.
#[inline]
pub fn ramp(x: f64, lo: f64, hi: f64) -> f64 {
    if hi <= lo {
        return 1.0;
    }
    let t = ((x - lo) / (hi - lo)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Splitmix64's finaliser, for a stable per-day 0..1 (B104: no two evenings
/// look the same, deterministically by date).
#[inline]
pub fn hash01(x: u64) -> f32 {
    let mut z = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    (z >> 11) as f32 / (1u64 << 53) as f32
}

/// One anchor of the sequence: the colours and the light at one sun altitude.
#[derive(Debug, Clone, Copy)]
struct Anchor {
    /// Sun altitude this anchor is taken at (degrees).
    alt: f64,
    zenith: (u8, u8, u8),
    /// The band's middle: the pink and the violet of a sunset live here.
    mid: (u8, u8, u8),
    /// The horizon away from the sun.
    horizon: (u8, u8, u8),
    /// The low sky at the sun's own azimuth (the hot end of the gradient).
    sun_sky: (u8, u8, u8),
    /// Multiply colour for the scene, per channel (0..=1).
    ambient_tint: (f32, f32, f32),
    light_dir_strength: f32,
    window_glow: f32,
    star_alpha: f32,
}

/// The sequence, high sun to full night (D96). Golden hour, sunset, blue hour
/// and the night fade are each their own couple of anchors, so the eye can see
/// the light *move* rather than dim.
const ANCHORS: [Anchor; 9] = [
    Anchor {
        alt: 30.0,
        zenith: (56, 132, 214),   // bright clear blue zenith
        mid: (112, 176, 232),
        horizon: (169, 214, 240), // pale warm-white haze at the horizon
        sun_sky: (196, 224, 244),
        ambient_tint: (1.00, 1.00, 0.99),
        light_dir_strength: 1.00,
        window_glow: 0.03,
        star_alpha: 0.00,
    },
    // Golden hour, high end: the light is warm, the sky still blue.
    Anchor {
        alt: 10.0,
        zenith: (62, 124, 208),
        mid: (128, 168, 222),
        horizon: (206, 204, 194),
        sun_sky: (255, 214, 146),
        ambient_tint: (1.00, 0.90, 0.88),
        light_dir_strength: 0.84,
        window_glow: 0.45,
        star_alpha: 0.00,
    },
    // Golden hour, low (+5.0°): a gold band on the horizon under the sun, blue above.
    Anchor {
        alt: 5.0,
        zenith: (76, 112, 196),
        mid: (172, 132, 195),
        horizon: (242, 176, 124),
        sun_sky: (255, 186, 96),
        ambient_tint: (1.00, 0.83, 0.75), // D187: brighter and warmer (was 0.96, 0.80, 0.78); red is at its ceiling
        light_dir_strength: 0.64,
        window_glow: 0.72,
        star_alpha: 0.00,
    },
    // Descent to dusk (+2.0°): ambient drops cooler and darker as city shadow deepens (B104b).
    Anchor {
        alt: 2.0,
        zenith: (96, 76, 172),
        mid: (226, 92, 160),
        horizon: (252, 142, 92),
        sun_sky: (255, 150, 48),
        ambient_tint: (0.96, 0.79, 0.77), // D187: ~+27 % so the picture lifts ~20 %, warmer (was 0.76, 0.62, 0.67)
        light_dir_strength: 0.52,
        window_glow: 0.86,
        star_alpha: 0.00,
    },
    // Sunset proper (0.0°): red-orange at sun, strong magenta mid, violet zenith.
    // Darker city at sunset (amends D4): roughly 45–60 % of noon at sunset (B104b).
    Anchor {
        alt: 0.0,
        zenith: (86, 56, 142),   // violet overhead of a sunset
        mid: (235, 76, 146),     // punchy, strong magenta (B104b)
        horizon: (250, 114, 82),
        sun_sky: (255, 128, 28), // hot fiery orange (B104b)
        ambient_tint: (0.86, 0.68, 0.73), // D187: ~+30 %, warmer (was 0.64, 0.51, 0.60, B104b)
        light_dir_strength: 0.55,
        window_glow: 0.94,       // windows and lamps brightly lit in shadow (B104b)
        star_alpha: 0.00,
    },
    // After the sun (-4.0°): pink climbs, zenith violet, deep shadow.
    Anchor {
        alt: -4.0,
        zenith: (58, 52, 128),
        mid: (170, 68, 148),
        horizon: (184, 92, 128),
        sun_sky: (245, 90, 56),
        ambient_tint: (0.61, 0.50, 0.69), // D187: blue hour ~+30 % (was 0.46, 0.38, 0.52)
        light_dir_strength: 0.42,
        window_glow: 0.96,
        star_alpha: 0.17,
    },
    // Blue hour (-8.0°): deep blue overhead, the Belt of Venus, cooler in blue hour.
    Anchor {
        alt: -8.0,
        zenith: (28, 38, 96),
        mid: (52, 58, 126),
        horizon: (94, 82, 134),
        sun_sky: (136, 78, 108),
        ambient_tint: (0.40, 0.37, 0.66), // D187: ~+30 % (was 0.30, 0.28, 0.50, B104b); night below unchanged
        light_dir_strength: 0.24,
        window_glow: 0.98,
        star_alpha: 0.50,
    },
    // The twilight is over (-13.0°): the last of the blue leaves the sky.
    Anchor {
        alt: -13.0,
        zenith: (20, 28, 64),
        mid: (30, 38, 82),
        horizon: (50, 60, 104),
        sun_sky: (54, 62, 104),
        ambient_tint: (0.22, 0.25, 0.56),
        light_dir_strength: 0.12,
        window_glow: 1.00,
        star_alpha: 0.75,
    },
    // Moody blue night (-18.0°): night stays as it is (D4/B104b).
    Anchor {
        alt: -18.0,
        zenith: (12, 18, 42),
        mid: (18, 26, 56),
        horizon: (39, 52, 90),
        sun_sky: (42, 54, 92),
        ambient_tint: (0.18, 0.24, 0.62),
        light_dir_strength: 0.00,
        window_glow: 1.00,
        star_alpha: 1.00,
    },
];

fn lerp3(a: (u8, u8, u8), b: (u8, u8, u8), t: f64) -> (u8, u8, u8) {
    let m = |x: u8, y: u8| (x as f64 + (y as f64 - x as f64) * t).round().clamp(0.0, 255.0) as u8;
    (m(a.0, b.0), m(a.1, b.1), m(a.2, b.2))
}

fn lerpf3(a: (f32, f32, f32), b: (f32, f32, f32), t: f64) -> (f32, f32, f32) {
    let t = t as f32;
    (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t, a.2 + (b.2 - a.2) * t)
}

/// Sample the sequence at a sun altitude, smoothly between anchors.
fn sample(alt: f64) -> Anchor {
    let first = ANCHORS[0];
    if alt >= first.alt {
        return first;
    }
    for w in ANCHORS.windows(2) {
        let (a, b) = (w[0], w[1]);
        if alt >= b.alt {
            // 1 at `a` (higher), 0 at `b`. Linear in altitude on purpose: a
            // smoothstep makes the middle of every segment 1.5x faster, and the
            // scene's light would then drop 12 % in ten November minutes at the
            // horizon. A linear ramp is also what a pixel-art gradient wants.
            let t = (a.alt - alt) / (a.alt - b.alt);
            return Anchor {
                alt,
                zenith: lerp3(a.zenith, b.zenith, t),
                mid: lerp3(a.mid, b.mid, t),
                horizon: lerp3(a.horizon, b.horizon, t),
                sun_sky: lerp3(a.sun_sky, b.sun_sky, t),
                ambient_tint: lerpf3(a.ambient_tint, b.ambient_tint, t),
                light_dir_strength: a.light_dir_strength
                    + (b.light_dir_strength - a.light_dir_strength) * t as f32,
                window_glow: a.window_glow + (b.window_glow - a.window_glow) * t as f32,
                star_alpha: a.star_alpha + (b.star_alpha - a.star_alpha) * t as f32,
            };
        }
    }
    *ANCHORS.last().unwrap()
}

/// The look one instant gives: a sequence's colours plus what the twilight is
/// doing (the sun's glow, the earth's shadow, the underlit cloud).
#[derive(Debug, Clone, Copy)]
pub struct Palette {
    /// Sky zenith colour (top of the frame).
    pub zenith: Color,
    /// Sky horizon colour, away from the sun (it meets the city line).
    pub horizon: Color,
    /// The band's middle colour: pink at sunset, violet after it.
    pub mid: Color,
    /// The low sky at the sun's own azimuth — where a sunset is red-orange.
    pub sun_sky: Color,
    /// Per-channel multiply to apply over the scene colours.
    pub ambient_tint: [f32; 3],
    /// 0..=1: strength of the main (sun or moon) directional light.
    pub light_dir_strength: f32,
    /// 0..=1: how much the night window lighting is on (D25).
    pub window_glow: f32,
    /// 0..=1: star field visibility.
    pub star_alpha: f32,
    /// 0..=1: how far the sky's warm wash reaches out from the sun's column
    /// (the golden hour through the last of the sunset).
    pub sun_wash: f32,
    /// 0..=1: the halo around the sun — bigger and stronger as it sinks.
    pub sun_glow: f32,
    /// 0..=1: the sun's own colour and squash — redder and flatter low down.
    pub sun_disc: f32,
    /// 0..=1: the earth's shadow and the Belt of Venus over it (blue hour).
    pub belt: f32,
    /// The pink band above the earth's shadow.
    pub belt_pink: Color,
    /// The blue-grey of the earth's shadow itself.
    pub belt_shadow: Color,
    /// 0..=1: clouds lit *from below* (orange/pink undersides, dark tops).
    pub underlit: f32,
    /// The lit underside's colour, low and wide.
    pub cloud_under: Color,
    /// The bright silver/gold edge facing the sun.
    pub cloud_edge: Color,
    /// The darker top seen from underneath.
    pub cloud_top: Color,
    /// How vivid the air is (1 = normal, >1 just after rain, <1 in overcast).
    pub vivid: f32,
    /// The sky's own colour on water (the sea reflects it).
    pub water: Color,
    /// Which screen side the sun is on: −1 left (east), +1 right (west).
    pub sun_side: f32,
    /// 0..=1: how warm the sunlight on a wall is right now (golden hour/sunset).
    /// B205: direct sun only (the disc must be up), peaking in the real golden
    /// hour (`world::ephem::golden_weight`, −4°…+6° on the *true* sun, not the
    /// day's colour shift) and scaled by how squarely the lit wall faces the
    /// real azimuth (Lambert cos of incidence).
    pub wall_warm: f32,
    /// B205: which visible wall the real sun lights: −1 the left wall (its
    /// normal points north-east in the camera's frame), +1 the right wall
    /// (north-west), 0 neither — a December sunset at az ~230° grazes both, so
    /// both visible walls keep only the cool sky (`wall_warm` is then their
    /// cool amount).
    pub wall_face: f32,
    /// B205: which visible glass face mirrors the sun into the camera (−1 left,
    /// +1 right, 0 none) and how strongly (0..1, after cloud). See
    /// [`glass_flare`].
    pub glass_face: f32,
    pub glass_flare: f32,
}

/// B205: sunset flare on glass. A vertical pane mirrors the sun into the
/// camera when its normal lies close to the half-vector between the sun and
/// the camera (the camera is north of every surface, 26.57° up: iso 2:1).
/// Within 30° of the mirror angle the face flares, fully inside 10° (the
/// sun's glare spreads several degrees off a real, slightly wavy curtain
/// wall). Glass reflects ≥ 4 % (Schlick, n = 1.5), and 4 % of the sun is still
/// far brighter than the sky, so any face in the mirror cone saturates; the
/// amount follows the beam through the air near the horizon (as the walls).
/// Returns (face, amount) before cloud.
pub fn glass_flare(sun_alt: f64, sun_az: f64) -> (f32, f32) {
    if sun_alt < -0.8 {
        return (0.0, 0.0);
    }
    // The half-vector H between the sun and the camera (north, 26.57° up).
    // A vertical pane can never be exactly at the mirror angle from a camera
    // above it (H's elevation is (alt + 26.57°)/2 ≥ 13°), so the brief's 30°
    // cone is applied in azimuth (H's horizontal direction vs the face normal)
    // and the elevation mismatch fades the flare as the sun climbs (real
    // curtain-wall panes bow by a few degrees and spread the glare).
    let (a, z) = (sun_alt.max(0.0).to_radians(), sun_az.to_radians());
    let ce = (render::light::CAMERA_ELEVATION_DEG as f64).to_radians();
    let hx = a.cos() * z.sin();
    let hy = a.cos() * z.cos() + ce.cos();
    let h_az = hx.atan2(hy).to_degrees().rem_euclid(360.0);
    let off = |n: f64| ((h_az - n + 540.0).rem_euclid(360.0) - 180.0).abs();
    let (ol, or) = (off(45.0), off(315.0));
    let (face, o) = if or <= ol { (1.0f32, or) } else { (-1.0f32, ol) };
    let elev_off = (sun_alt.max(0.0) + render::light::CAMERA_ELEVATION_DEG as f64) / 2.0;
    let k = (1.0 - ramp(o, 10.0, 30.0)) * (1.0 - ramp(elev_off, 13.0, 40.0)) * ramp(sun_alt, -0.8, 4.0);
    if k <= 0.005 {
        (0.0, 0.0)
    } else {
        (face, k as f32)
    }
}

/// B205: the warm wall light from the real sun. Returns (face, amount): face
/// −1/0/+1 as [`Palette::wall_face`]; amount 0..1.
///
/// The camera faces south with the tile grid on the diagonals, so the two
/// visible walls face azimuth 45° (left, NE) and 315° (right, NW). Direct light
/// on a wall goes as cos(incidence) = cos(alt)·cos(az − normal); only the
/// sun's disc above the horizon lights it (below 0° the gold is skylight, the
/// ambient's job). The colour peaks in the golden hour (−4…+6°) and keeps a
/// weaker warm tail up to ~16° (the sun is still yellower than at noon).
pub fn wall_light(sun_alt: f64, sun_az: f64) -> (f32, f32) {
    // Full inside the golden hour (+6° and below: `world::ephem::GOLDEN_HIGH`),
    // easing to the weaker tail by ~10° and to none by ~18°: slow enough that
    // a June sun (0.19°/min at 41°N) never steps the wall by > 0.07 a minute.
    let hi = world::ephem::GOLDEN_HIGH;
    let warmth = (1.0 - 0.55 * ramp(sun_alt, hi - 1.0, hi + 4.0) - 0.45 * ramp(sun_alt, hi + 3.0, hi + 12.0))
        // Direct beam through the air near the horizon: the air mass is ~38 at
        // 0° and ~12 at 4° (Kasten & Young 1989), so the beam on a wall fades
        // in over the first few degrees, not at the instant of sunrise.
        * ramp(sun_alt, -0.8, 4.0);
    if warmth <= 0.0 {
        return (0.0, 0.0);
    }
    let inc = |n: f64| (sun_alt.to_radians().cos() * (sun_az - n).to_radians().cos()).max(0.0);
    let (il, ir) = (inc(45.0), inc(315.0));
    let (face, best) = if ir >= il { (1.0f32, ir) } else { (-1.0f32, il) };
    // B205 r2 (art over strict physics): a winter sun low in the SW (or SE)
    // grazes both visible walls, but the town keeps a gentle warm wall on the
    // sun's side (D96's warm west wall). It fades in as the sun leaves due south
    // so the face never flips at noon, and it only ever *raises* the real light.
    let off_south = (sun_az.rem_euclid(360.0) - 180.0).abs();
    let side = if sun_az.rem_euclid(360.0) >= 180.0 { 1.0f32 } else { -1.0f32 };
    // The face is discrete, so the change of face passes through 0: within 20°
    // of south both walls go cool (fading out by 20°), past it the sun-side
    // wall warms (fading in by 35°).
    let floor = (STYLISED_WALL * warmth * ramp(off_south, 20.0, 35.0)) as f32;
    // 0.17 ≈ cos 80°: past that the wall is at grazing incidence and reads as
    // shade. The branches meet at 0 or at the floor, so the light never steps.
    if best >= 0.17 {
        let real = (warmth * ramp(best, 0.17, 0.6)) as f32;
        if face == side { (face, real.max(floor)) } else { (face, real) }
    } else if off_south >= 20.0 {
        (side, floor)
    } else {
        (0.0, (warmth * (1.0 - ramp(best, 0.0, 0.17)) * (1.0 - ramp(off_south, 5.0, 20.0))) as f32)
    }
}

/// B205 r2: how warm the stylised sun-side wall is when the real sun grazes both
/// visible walls (a fraction of the golden hour's full warmth).
const STYLISED_WALL: f64 = 0.45;

/// Pull a colour away from (or towards) its own grey: `k` > 1 saturates the
/// sky, `k` < 1 greys it out. Used for the day's own strength and for the
/// cleaner air after rain.
fn chroma(c: (u8, u8, u8), k: f32) -> (u8, u8, u8) {
    let l = 0.30 * c.0 as f32 + 0.59 * c.1 as f32 + 0.11 * c.2 as f32;
    let f = |v: u8| (l + (v as f32 - l) * k).clamp(0.0, 255.0) as u8;
    (f(c.0), f(c.1), f(c.2))
}

/// Compute the palette for a sky state. Cost: a table lookup, a dozen multiplies
/// and the weather's cover — measured in the sky-strip bench (H12/H104).
pub fn palette(s: &SkyState) -> Palette {
    // --- the day's own character (B104) ------------------------------------
    // Seeded by the local date, so a given evening always looks the same and
    // no two of them look alike. Sky colours only: the scene's ambient light
    // stays a function of the sun alone, so the light model is predictable.
    let lon_days = (s.lon / 15.0).round() as i64;
    let day = (s.ms / 1000 + lon_days * 3600).div_euclid(86_400);
    let mut seed = (day as u64) ^ (s.lat.to_bits().rotate_left(17));
    let h1 = hash01(seed);
    seed = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0x5DEE_CE66;
    let h2 = hash01(seed);
    seed = seed.wrapping_mul(0xC2B2_AE35) ^ 0x27D4_EB2F;
    let h3 = hash01(seed);
    // Some evenings hold the gold longer; some go violet early.
    let day_shift = (h1 as f64 - 0.5) * 3.0;
    // Some are vivid, some are washed and pale.
    let day_chroma = 0.86 + 0.28 * h2;
    // And some have a little more or less cloud than the forecast says.
    let day_cover = (h3 - 0.5) * 0.12;

    let alt = s.sun_alt + day_shift;
    let a = sample(alt);

    // --- the weather's own air (B104) --------------------------------------
    // Just after rain the air is clean: the gradient is cleaner and the colour
    // reaches further. In a heavy deck it is the opposite: the sky is the
    // deck's own grey.
    let rain = s.rain.clamp(0.0, 1.0);
    let dry = s.dry.clamp(0.0, 1.0);
    let clean = (1.0 - dry).clamp(0.0, 1.0) * (1.0 - rain).clamp(0.0, 1.0);
    let cover = (s.cloud + day_cover).clamp(0.0, 1.0);
    // B104b: vivid baseline raised to 1.30 (brief: 1.25–1.35) for punchy saturation
    let vivid = (1.30 + 0.30 * clean)
        * (1.0 - 0.20 * ramp(cover as f64, 0.55, 1.0) as f32)
        * day_chroma;

    let sk = |c: (u8, u8, u8)| {
        let (r, g, b) = chroma(c, vivid);
        palette::rgb(r, g, b)
    };
    // Morning is the same sequence in reverse, *but cooler and paler* (D96):
    // a dawn has haze in it that an evening has not, and the eye reads a
    // sunrise as softer than the sunset that mirrors it. The weight is the
    // hour's own (1 before dawn, 0 after dusk), so it moves slowly and never
    // flips at the sun's peak.
    let hour = (s.ms as f64 / 3_600_000.0 + s.lon / 15.0).rem_euclid(24.0);
    let dawn = (0.5 + 0.5 * (((hour - 6.0) / 24.0) * std::f64::consts::TAU).cos()) as f32;
    let haze = 0.20 * dawn;
    let pale = |c: (u8, u8, u8), to: (u8, u8, u8)| -> (u8, u8, u8) {
        let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * haze).round() as u8;
        (m(c.0, to.0), m(c.1, to.1), m(c.2, to.2))
    };

    let mut p = Palette {
        zenith: sk(pale(a.zenith, (104, 124, 172))),
        horizon: sk(pale(a.horizon, (196, 194, 200))),
        mid: sk(pale(a.mid, (150, 146, 176))),
        sun_sky: sk(pale(a.sun_sky, (232, 194, 168))),
        ambient_tint: [
            a.ambient_tint.0.clamp(0.0, 1.0),
            a.ambient_tint.1.clamp(0.0, 1.0),
            a.ambient_tint.2.clamp(0.0, 1.0),
        ],
        light_dir_strength: clamp01(a.light_dir_strength),
        window_glow: clamp01(a.window_glow),
        star_alpha: clamp01(a.star_alpha),
        // The warm wash: out from the sun's column, from the golden hour down
        // to the last of the red — and gone once the sky is properly blue.
        sun_wash: ((1.0 - ramp(alt, 2.0, 16.0)) * (1.0 - ramp(-alt, 5.0, 11.0))
            * (1.0 - 0.22 * dawn) as f64) as f32,
        // The halo grows as the light gets low (a gas giant's sunset is one
        // long gradient; ours needs the halo to read at pixel scale).
        sun_glow: (1.0 - ramp(alt, -2.0, 26.0)) as f32,
        sun_disc: (1.0 - ramp(alt, 2.0, 34.0)) as f32,
        // The earth's shadow and the Belt of Venus: from the last of the sun
        // (0°) to the end of the blue hour (−10°).
        belt: (ramp(-alt, 0.0, 4.5) * (1.0 - ramp(-alt, 7.0, 11.0))) as f32,
        belt_pink: palette::rgb(232, 146, 158),
        belt_shadow: palette::rgb(74, 92, 132),
        // Lit from below: the clouds keep a warm underside from the golden
        // hour until the sky is dark.
        underlit: (ramp(-alt, -4.0, 0.5) * (1.0 - ramp(-alt, 5.5, 9.5))
            * (1.0 - 0.20 * dawn) as f64) as f32,
        // B104b: fiery orange-red underside, near-white/gold lit edges, darker sunset tops
        cloud_under: palette::rgb(255, 110, 36),
        cloud_edge: palette::rgb(255, 246, 195),
        cloud_top: palette::rgb(48, 36, 68),
        vivid: vivid.clamp(0.65, 1.75),
        water: palette::rgb(0, 0, 0), // filled below
        sun_side: if s.sun_az.rem_euclid(360.0) >= 180.0 { 1.0 } else { -1.0 },
        wall_warm: wall_light(s.sun_alt, s.sun_az).1,
        wall_face: wall_light(s.sun_alt, s.sun_az).0,
        glass_face: glass_flare(s.sun_alt, s.sun_az).0,
        glass_flare: glass_flare(s.sun_alt, s.sun_az).1,
    };

    // The underlit colours shift with the sun: fiery orange first, then pink, then a
    // deep rose as the light leaves (B104b).
    if p.underlit > 0.01 {
        let after = (-alt / 6.0).clamp(0.0, 1.0) as f32; // 0 at the horizon, 1 at −6°
        p.cloud_under = palette::mix(palette::rgb(255, 110, 36), palette::rgb(245, 96, 136), after);
        p.cloud_edge = palette::mix(palette::rgb(255, 246, 195), palette::rgb(255, 215, 225), after);
        p.cloud_top = palette::mix(palette::rgb(48, 36, 68), palette::rgb(36, 32, 60), after);
    }

    // Moonlight: add a small directional strength when the moon is up, so a
    // full-moon night still has a light direction (it does not change the sky
    // colour, only the light the scene sees).
    let moon_up = ramp(s.moon_alt, -2.0, 20.0);
    let moon_light = 0.30 * moon_up as f32 * s.moon_illum as f32;
    p.light_dir_strength = (p.light_dir_strength + moon_light).min(1.0);

    // B27: cloud greys the sky. An overcast day is a flat grey lid, not a blue
    // sky with puffs in it, and the light loses its blue cast too.
    if cover > 0.02 {
        // A thin sky keeps its colour: the grey lid only starts once the cover
        // is real (a 30 % cover is still a blue sky with puffs in it).
        let k = 0.72 * ((cover - 0.15) / 0.85).clamp(0.0, 1.0);
        let grey_z = palette::rgb(0x8e, 0x95, 0x9e);
        let grey_h = palette::rgb(0xc2, 0xc6, 0xca);
        // A deck greys the *high* sky most; at sunset the low sky under it
        // keeps a thin line of light (the brief's overcast case).
        let low_keeps = 0.45 * p.sun_wash;
        p.zenith = palette::mix(p.zenith, grey_z, (k * (1.0 - 0.25 * p.sun_wash)) as f32);
        p.mid = palette::mix(p.mid, grey_z, (k * 0.85) as f32);
        p.horizon = palette::mix(p.horizon, grey_h, (k * (1.0 - low_keeps)) as f32);
        p.sun_sky = palette::mix(p.sun_sky, grey_h, (k * (0.55 - 0.35 * p.sun_wash)) as f32);
        let dim = 1.0 - 0.22 * ((cover - 0.35) / 0.65).clamp(0.0, 1.0);
        for c in p.ambient_tint.iter_mut() {
            *c = *c * dim;
        }
        // Stars only go when the sky is actually covered.
        let hide = 1.0 - 0.92 * ((cover - 0.35) / 0.65).clamp(0.0, 1.0);
        p.star_alpha *= hide as f32;
        // A deck also mutes the twilight's theatre.
        p.sun_glow *= (1.0 - 0.45 * ramp(cover as f64, 0.55, 0.95)) as f32;
        p.underlit *= (1.0 - 0.35 * ramp(cover as f64, 0.72, 1.0)) as f32;
        p.belt *= (1.0 - 0.55 * ramp(cover as f64, 0.5, 0.95)) as f32;
    }
    // B205: the flare needs the sun's disc; a deck hides it.
    p.glass_flare *= (1.0 - ramp(cover as f64, 0.45, 0.90)) as f32;
    if p.glass_flare < 0.01 {
        p.glass_flare = 0.0;
        p.glass_face = 0.0;
    }

    // Water reflects the sky low down: mostly the horizon's own colour, and
    // more of it the warmer the hour is (a sea on fire at sunset, a deep blue
    // one by day and at night).
    let warm_mix = (0.52 - 0.34 * p.sun_wash).clamp(0.0, 1.0);
    p.water = palette::mix(p.horizon, p.zenith, warm_mix);
    p
}

// --- Tests -----------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state;

    const SITE_LAT: f64 = 41.0;
    const SITE_LON: f64 = -75.0;
    // 21 June 2026 00:00 local (EDT) / 21 December 2026 00:00 local (EST).
    const JUN21: i64 = 1_782_014_400_000;
    const DEC21: i64 = 1_797_829_200_000;

    fn rgb(c: Color) -> (u8, u8, u8) {
        (palette::r(c), palette::g(c), palette::b(c))
    }

    #[test]
    fn palette_values_in_range() {
        // Sample a full day in June and a full day in December at 10-min
        // steps; every scalar field must stay in its documented range.
        for base in [JUN21, DEC21] {
            for minute in (0..(24 * 60)).step_by(10) {
                let p = palette(&state(base + minute * 60_000, SITE_LAT, SITE_LON));
                assert!(p.ambient_tint.iter().all(|&v| (0.0..=1.0).contains(&v)));
                for v in [
                    p.light_dir_strength,
                    p.window_glow,
                    p.star_alpha,
                    p.sun_wash,
                    p.sun_glow,
                    p.sun_disc,
                    p.belt,
                    p.underlit,
                    p.wall_warm,
                ] {
                    assert!((0.0..=1.0).contains(&v), "field out of range: {v} in {p:?}");
                }
                assert!(p.sun_side.abs() == 1.0);
                assert!([-1.0, 0.0, 1.0].contains(&p.wall_face));
                // Colours are opaque and have u8 channels by construction.
                for c in [p.zenith, p.horizon, p.mid, p.sun_sky, p.belt_pink, p.belt_shadow, p.water] {
                    assert_eq!(palette::alpha(c), 255);
                }
            }
        }
    }

    /// B104: the twilight is a sequence, not one fade. Walking the sun down
    /// through sunset must pass through (in this order) a gold horizon, a
    /// red-orange one, pink overhead, and then the deep blue of the blue hour.
    #[test]
    fn the_twilight_is_a_sequence() {
        let hi = sample(8.0);
        let gold = sample(3.0);
        let set = sample(0.0);
        let after = sample(-2.0);
        let blue = sample(-8.0);
        // Gold: the horizon is warm and so is the light; the zenith is still blue.
        assert!(gold.horizon.0 > gold.horizon.2 + 40, "gold horizon not gold: {gold:?}");
        assert!(gold.zenith.2 > gold.zenith.0, "the golden hour's zenith is still blue");
        assert!(gold.light_dir_strength > 0.5, "the golden hour still casts");
        // Sunset: red-orange at the sun, pink in the middle band, and the
        // violet overhead (D96's own words).
        assert!(set.sun_sky.0 > 240 && set.sun_sky.1 < 170, "sun-side sky not red-orange: {set:?}");
        assert!(set.mid.0 > set.mid.2 + 30, "the middle of a sunset is the pink band: {set:?}");
        assert!(set.zenith.2 > set.zenith.0 + 30, "the zenith goes violet at sunset: {set:?}");
        // Just after the sun it deepens, then the blue hour takes over.
        assert!(after.zenith.2 > after.zenith.0, "the zenith stays violet after the sun: {after:?}");
        assert!(after.zenith.2 < set.zenith.2 + 10, "and darkens into the blue hour");
        // Blue hour: deep blue everywhere, and darker than sunset.
        assert!(blue.zenith.2 > blue.zenith.0 + 40, "blue hour zenith not blue: {blue:?}");
        assert!(blue.zenith.2 < set.zenith.2 + 20);
        let lum = |c: (u8, u8, u8)| 0.2126 * c.0 as f32 + 0.7152 * c.1 as f32 + 0.0722 * c.2 as f32;
        assert!(lum(blue.horizon) < lum(set.horizon), "blue hour is darker than sunset");
        assert!(lum(hi.horizon) > lum(gold.horizon), "the golden hour is warmer than noon");
    }

    /// B104: the warm wash, the halo and the earth's shadow all switch on as
    /// the sun gets low, and off again at the far end of the night.
    #[test]
    fn golden_hour_and_blue_hour_weights() {
        let noon = palette(&state(JUN21 + 12 * 3_600_000, SITE_LAT, SITE_LON));
        assert!(noon.sun_wash < 0.05, "no warm wash at noon");
        assert!(noon.underlit < 0.05, "no underlit clouds at noon");
        assert!(noon.belt < 0.02, "no earth's shadow at noon");
        assert!(noon.wall_warm < 0.05, "no warm walls at noon");

        // Walk the December evening and collect the extremes.
        let mut max_wash = 0.0f32;
        let mut max_under = 0.0f32;
        let mut max_belt = 0.0f32;
        let mut max_wall = 0.0f32;
        let mut belt_minute = None;
        for minute in (13 * 60..20 * 60).step_by(2) {
            let s = state(DEC21 + minute as i64 * 60_000, SITE_LAT, SITE_LON);
            let p = palette(&s);
            max_wash = max_wash.max(p.sun_wash);
            max_under = max_under.max(p.underlit);
            max_belt = max_belt.max(p.belt);
            max_wall = max_wall.max(p.wall_warm);
            if belt_minute.is_none() && p.belt > 0.5 {
                belt_minute = Some((minute, s.sun_alt));
            }
        }
        assert!(max_wash > 0.9, "the sunset must have its warm wash: {max_wash}");
        assert!(max_under > 0.9, "the clouds must be lit from below at dusk: {max_under}");
        assert!(max_belt > 0.8, "the blue hour must show the earth's shadow: {max_belt}");
        // B205: a December sunset (az ~238°) grazes the visible walls, so the
        // warm *wall* belongs to the June evening (az ~300°, square on the
        // right-hand wall) — checked in `wall_light_follows_the_real_sun`.
        let _ = max_wall;
        // The Belt of Venus belongs to the blue hour: the sun is already down
        // when it is strongest (and never at sunset).
        let (minute, alt) = belt_minute.expect("no belt sample");
        assert!(alt < -1.0, "the belt only rises after the sun sets (alt {alt} at {minute})");
        // ... and it is the *low* sky: the sun's own warmth has gone by then.
    }

    /// B205: the warm wall light is direct sun in the real golden hour, on the
    /// wall that faces the real azimuth.
    #[test]
    fn wall_light_follows_the_real_sun() {
        // Golden hour, sun due west-north-west: the right (NW-facing) wall, full.
        let (f, w) = wall_light(4.5, 300.0);
        assert_eq!(f, 1.0);
        assert!(w > 0.9, "{w}");
        // Morning mirror: east-north-east → the left (NE) wall.
        let (f, w) = wall_light(4.5, 60.0);
        assert_eq!(f, -1.0);
        assert!(w > 0.9, "{w}");
        // A December sunset in the south-west grazes both visible walls; B205 r2
        // keeps a gentle stylised warm west wall (art over strict physics).
        let (f, w) = wall_light(4.0, 228.0);
        assert_eq!(f, 1.0, "SW sun: the stylised warm west wall");
        assert!(w > 0.3 && w < 0.5, "gentle, not the full golden wall: {w}");
        // Near due south both walls stay cool (the face never flips at noon).
        assert_eq!(wall_light(4.0, 185.0).0, 0.0);
        // Noon and after sunset: no direct wall light.
        assert_eq!(wall_light(45.0, 300.0).1, 0.0);
        assert_eq!(wall_light(-2.0, 300.0).1, 0.0);
        // Golden hour (−4..+6) is warmer than the afternoon tail at 12°.
        assert!(wall_light(4.5, 300.0).1 > wall_light(12.0, 300.0).1 + 0.3);
        // Smooth minute to minute (D96): walking the sun down 0.02° at a time
        // (≈ 5 s) and round the azimuth never steps the amount by > 0.02.
        let mut prev = wall_light(20.0, 300.0).1;
        let mut a = 20.0;
        while a > -2.0 {
            a -= 0.02;
            let w = wall_light(a, 300.0).1;
            assert!((w - prev).abs() < 0.02, "step at alt {a}");
            prev = w;
        }
        let mut prev = wall_light(3.0, 180.0).1;
        for i in 0..1800 {
            let az = 180.0 + i as f64 * 0.1;
            let w = wall_light(3.0, az).1;
            assert!((w - prev).abs() < 0.02, "step at az {az}");
            prev = w;
        }
    }

    /// B205: glass flares only on the face whose normal is within ~30° of the
    /// sun–camera mirror angle.
    #[test]
    fn glass_flare_needs_the_mirror_angle() {
        // June sunset in the north-west: the right (NW) glass mirrors it.
        let (f, k) = glass_flare(3.0, 300.0);
        assert_eq!(f, 1.0);
        assert!(k > 0.5, "{k}");
        // Morning mirror: north-east sun, the left face.
        let (f, k) = glass_flare(3.0, 60.0);
        assert_eq!(f, -1.0);
        assert!(k > 0.5, "{k}");
        // December sunset in the south-west: H is ~27° off the NW normal in
        // azimuth, the edge of the cone: at most a trace.
        assert!(glass_flare(2.0, 230.0).1 < 0.05);
        assert_eq!(glass_flare(2.0, 210.0).1, 0.0);
        // A high sun is far off any vertical mirror angle from this camera.
        assert!(glass_flare(50.0, 300.0).1 < 0.01);
        // Down: none.
        assert_eq!(glass_flare(-3.0, 300.0).1, 0.0);
    }

    /// B205 acceptance: golden hour starts and ends at the stated altitudes
    /// (−4° … +6°, photographers' definition) and blue hour is −6° … −4°.
    #[test]
    fn golden_hour_starts_and_ends_at_the_stated_altitudes() {
        use world::ephem::{blue_weight, golden_weight, light_band, LightBand};
        // Walk a real June evening in London minute by minute and record where
        // the band changes.
        let base = crate::days_from_civil(2026, 6, 21) * 86_400_000 + 17 * 3_600_000;
        let mut prev = None;
        let mut edges = Vec::new();
        for m in 0..(5 * 60 * 6) {
            let s = state(base + m * 10_000, 51.5074, -0.1278);
            let b = light_band(s.sun_alt);
            if prev.is_some() && prev != Some(b) {
                edges.push((b, s.sun_alt));
            }
            prev = Some(b);
        }
        let at = |want: LightBand| edges.iter().find(|e| e.0 == want).expect("edge").1;
        assert!((at(LightBand::Golden) - 6.0).abs() < 0.03, "golden starts at {}", at(LightBand::Golden));
        assert!((at(LightBand::Blue) - -4.0).abs() < 0.03, "golden ends at {}", at(LightBand::Blue));
        assert!((at(LightBand::Nautical) - -6.0).abs() < 0.03, "blue ends at {}", at(LightBand::Nautical));
        assert_eq!(golden_weight(5.9), 1.0);
        assert_eq!(golden_weight(-3.9), 1.0);
        assert_eq!(blue_weight(-5.0), 1.0);
    }

    /// B99d: the twilight's *scene* light is a light dusk tone, not a sepia
    /// multiply over everything (snow turned peach). The gold lives in the sky.
    #[test]
    fn dusk_light_does_not_sepia_the_scene() {
        // The sample nearest the dusk anchor (the sky is at its glow) on
        // 21 December at the test site.
        let mut best: Option<(f32, Palette)> = None;
        for minute in (15 * 60..18 * 60).step_by(2) {
            let st = state(DEC21 + minute * 60_000, SITE_LAT, SITE_LON);
            let p = palette(&st);
            let d = (p.window_glow - 0.80).abs();
            if best.map(|(b, _)| d < b).unwrap_or(true) {
                best = Some((d, p));
            }
        }
        let p = best.expect("no dusk sample").1;
        let [r, g, b] = p.ambient_tint;
        assert!(r > b, "the twilight should still be warm ({r}, {g}, {b})");
        // The old tint was (1.00, 0.74, 0.52): a strong orange that made snow
        // peach. A light, pinkish warm keeps the snow/hwall hue near neutral while
        // staying warm enough for the golden hour (see the D4 test).
        assert!(b / r > 0.70, "the twilight tint is a sepia ({r}, {g}, {b})");
        assert!(g / r > 0.74, "the twilight tint is too orange ({r}, {g}, {b})");
    }

    #[test]
    fn noon_is_bright_clear_day() {
        let p = palette(&state(JUN21 + 12 * 3_600_000, SITE_LAT, SITE_LON));
        // Day zenith is clearly blue (b > r) and horizon is a pale blue-white.
        let (zr, zg, zb) = rgb(p.zenith);
        assert!(zb > zr, "zenith not blue-ish: {p:?}");
        assert!(zg > zr, "zenith not bright: {p:?}");
        let (hr, hg, hb) = rgb(p.horizon);
        assert!(hb >= hr && hb >= hg, "horizon not pale-blue: {p:?}");
        // Day is strongly lit, no stars, no windows.
        assert!(p.light_dir_strength > 0.9);
        assert!(p.star_alpha < 0.05);
        assert!(p.window_glow < 0.15);
    }

    #[test]
    fn midnight_is_moody_blue_night() {
        let p = palette(&state(JUN21 + 1 * 3_600_000, SITE_LAT, SITE_LON));
        let (zr, zg, zb) = rgb(p.zenith);
        assert!(zb > zr && zb > zg, "night zenith should be moody blue: {p:?}");
        assert!(zb < 120, "night zenith too bright: {p:?}");
        // Stars out, windows on, low light.
        assert!(p.star_alpha > 0.9);
        assert!(p.window_glow > 0.8);
        assert!(p.light_dir_strength < 0.4);
    }

    #[test]
    fn sunset_is_warm_with_golden_horizon() {
        // Find the Dusk minute closest to sunset and check the horizon reads
        // warm (r > b) with a pinkish zenith (r > b).
        let mut best: Option<Palette> = None;
        for minute in (0..(24 * 60)).step_by(5) {
            let s = state(JUN21 + minute * 60_000, SITE_LAT, SITE_LON);
            if s.phase == crate::Phase::Dusk && s.sun_alt < 2.0 && s.sun_alt > -3.0 {
                best = Some(palette(&s));
                break;
            }
        }
        let p = best.expect("no warm dusk minute found");
        let (hr, _hg, hb) = rgb(p.horizon);
        assert!(hr > hb + 60, "sunset horizon not golden/orange: {p:?}");
        // B104: the pink lives in the *middle* of the band now, with violet
        // overhead — red-orange at the sun, pink, then violet (D96).
        let (mr, _mg, mb) = rgb(p.mid);
        assert!(mr > mb + 20, "the sunset's pink band is not pink: {p:?}");
        let (zr, _zg, zb) = rgb(p.zenith);
        assert!(zb > zr, "sunset zenith not violet: {p:?}");
    }

    /// B104: the earth's shadow is *opposite* the sun — so which side of the
    /// frame it belongs to follows the sun, morning and evening.
    #[test]
    fn the_sun_side_follows_the_sun() {
        // Evening: the sun is in the west, so its side of the band is the right
        // one and the shadow is on the left. Morning is the mirror.
        let mut evening = None;
        let mut morning = None;
        for minute in (0..(24 * 60)).step_by(2) {
            let s = state(DEC21 + minute * 60_000, SITE_LAT, SITE_LON);
            if (s.sun_alt + 1.0).abs() < 0.4 {
                if s.phase == crate::Phase::Dusk {
                    evening = Some(s);
                } else if s.phase == crate::Phase::Dawn {
                    morning = Some(s);
                }
            }
        }
        let e = evening.expect("no evening sample");
        let m = morning.expect("no morning sample");
        assert!(e.sun_az > 200.0 && e.sun_az < 260.0, "a December sunset is SW: {}", e.sun_az);
        assert!(m.sun_az > 100.0 && m.sun_az < 160.0, "a December sunrise is SE: {}", m.sun_az);
        assert_eq!(palette(&e).sun_side, 1.0, "evening sun on the right (west)");
        assert_eq!(palette(&m).sun_side, -1.0, "morning sun on the left (east)");
    }

    /// B104: weather variation. Clear is clean, overcast is muted, and the air
    /// just after rain is the most vivid of the three.
    #[test]
    fn weather_changes_the_sky() {
        let base = state(DEC21 + 16 * 3_600_000 + 40 * 60_000, SITE_LAT, SITE_LON);
        let at = |cloud: f32, rain: f32, dry: f32| {
            let mut s = base;
            s.cloud = cloud;
            s.rain = rain;
            s.dry = dry;
            palette(&s)
        };
        let clear = at(0.10, 0.0, 0.9);
        let wet = at(0.10, 0.0, 0.0); // just after rain, clearing
        let over = at(0.98, 0.0, 0.5);
        assert!(wet.vivid > clear.vivid, "after rain is more vivid: {} vs {}", wet.vivid, clear.vivid);
        assert!(over.vivid < clear.vivid, "overcast is muted: {} vs {}", over.vivid, clear.vivid);
        // Overcast: a thin line of light at the horizon, everything else grey.
        assert!(over.sun_glow < clear.sun_glow * 0.75, "an overcast mutes the sun's halo");
        let sat = |c: Color| {
            let (r, g, b) = rgb(c);
            let mx = r.max(g).max(b) as f32;
            let mn = r.min(g).min(b) as f32;
            if mx <= 0.0 { 0.0 } else { (mx - mn) / mx }
        };
        assert!(sat(over.horizon) < sat(clear.horizon), "an overcast horizon is grey");
        // And still raining: no warm theatre at all.
        let raining = at(0.95, 1.0, 0.5);
        assert!(raining.sun_wash <= clear.sun_wash + 0.01);
    }

    /// B104: a per-day variance, seeded by the date, so no two evenings look
    /// the same — and the same date always looks the same.
    #[test]
    fn every_day_is_a_little_different() {
        let mut hues = std::collections::BTreeSet::new();
        for d in 0..40 {
            let ms = DEC21 + d * 86_400_000 + 16 * 3_600_000 + 30 * 60_000;
            let s = state(ms, SITE_LAT, SITE_LON);
            let p = palette(&s);
            // The same date twice is identical.
            let again = palette(&s);
            assert_eq!(rgb(p.horizon), rgb(again.horizon), "the day's look is stable");
            assert_eq!(rgb(p.zenith), rgb(again.zenith));
            let (hr, _hg, hb) = rgb(p.horizon);
            let (zr, _zg, zb) = rgb(p.zenith);
            hues.insert((hr, hb, zr, zb));
        }
        assert!(hues.len() > 8, "the sequence must vary day to day ({} looks)", hues.len());
        let spread = hues.iter().map(|h| h.0).max().unwrap() - hues.iter().map(|h| h.0).min().unwrap();
        assert!(spread > 8, "the day's variation is too slight: {spread} red levels");
    }

    #[test]
    fn no_hard_jumps_between_consecutive_minutes() {
        // The brief's required smoothness check: the max per-channel colour
        // delta between palettes one minute apart stays below a small bound.
        // We sweep a June day (fast sunrise) and a December day (slow) at
        // 1-minute steps, 24 h each.
        const MAX_CHANNEL_DELTA: i32 = 12; // per-channel 0..255 per minute
        for base in [JUN21, DEC21] {
            let mut prev = palette(&state(base, SITE_LAT, SITE_LON));
            let mut worst = 0i32;
            for minute in 1..=(24 * 60) {
                let cur = palette(&state(base + minute as i64 * 60_000, SITE_LAT, SITE_LON));
                for (a, b) in [
                    (prev.zenith, cur.zenith),
                    (prev.horizon, cur.horizon),
                    (prev.mid, cur.mid),
                    (prev.sun_sky, cur.sun_sky),
                ] {
                    for (x, y) in [
                        (palette::r(a), palette::r(b)),
                        (palette::g(a), palette::g(b)),
                        (palette::b(a), palette::b(b)),
                    ] {
                        worst = worst.max((x as i32 - y as i32).abs());
                    }
                }
                // Also bound the scalar fields' per-minute rate.
                for (name, pa, pb) in [
                    ("light_dir", prev.light_dir_strength, cur.light_dir_strength),
                    ("window_glow", prev.window_glow, cur.window_glow),
                    ("star_alpha", prev.star_alpha, cur.star_alpha),
                    ("sun_wash", prev.sun_wash, cur.sun_wash),
                    ("underlit", prev.underlit, cur.underlit),
                    ("belt", prev.belt, cur.belt),
                    ("wall_warm", prev.wall_warm, cur.wall_warm),
                ] {
                    let d = (pb - pa).abs();
                    // A June dawn at 41°N moves the sun 0.19°/min, so a weight
                    // that turns over 4-5° of altitude moves ~0.06 a minute:
                    // that is the sky's own pace, not a step.
                    assert!(d < 0.07, "{name} jumped {d} at minute {minute}");
                }
                prev = cur;
            }
            assert!(
                worst <= MAX_CHANNEL_DELTA,
                "max colour delta {worst} per minute exceeds {MAX_CHANNEL_DELTA}"
            );
        }
    }
}

#[cfg(test)]
mod lighting_tests {
    use super::*;
    use crate::{Phase, state};

    /// Mean RGB of the untinted village art (measured on H11's day-8 frame).
    const ART: [f64; 3] = [104.0, 147.0, 74.0];

    fn lum(c: [f64; 3]) -> f64 {
        0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
    }

    fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
        let y = if m <= 2 { y - 1 } else { y };
        let era = if y >= 0 { y } else { y - 399 } / 400;
        let yoe = y - era * 400;
        let mp = ((m + 9) % 12) as i64;
        let doy = (153 * mp + 2) / 5 + d as i64 - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146097 + doe - 719468
    }

    /// D4/B16/B104b: the light must read as a bright day, a warm golden hour,
    /// a darker cool shadowed city at sunset (45–60 % of noon, amending D4),
    /// and a moody blue night, sampled every 10 minutes across a whole day.
    #[test]
    fn lighting_meets_d4_over_a_whole_day() {
        let (lat, lon) = (41.0, -74.0);
        let base = days_from_civil(2026, 11, 9) * 86_400_000;
        let mut samples: Vec<(f64, [f64; 3], f64, Phase, f64)> = Vec::new();
        for i in 0..144 {
            let ms = base + (i as i64 * 10) * 60_000;
            let st = state(ms, lat, lon);
            let pal = palette(&st);
            let t = pal.ambient_tint;
            let mean = [
                ART[0] * t[0] as f64,
                ART[1] * t[1] as f64,
                ART[2] * t[2] as f64,
            ];
            let ratio = mean[0] / mean[1].max(1.0);
            samples.push((lum(mean), mean, ratio, st.phase, st.sun_alt));
        }
        let noon = samples.iter().map(|s| s.0).fold(0.0, f64::max);
        let noon_ratio = samples
            .iter()
            .max_by(|a, b| a.0.partial_cmp(&b.0).unwrap())
            .unwrap()
            .2;

        // Bright day: the untinted art, ±5 %.
        assert!((noon / lum(ART) - 1.0).abs() < 0.05, "noon luminance {noon:.0} vs art {:.0}", lum(ART));

        // Golden hour: a warm shift with 75-92 % of noon light.
        let golden = samples
            .iter()
            .filter(|s| s.0 >= 0.72 * noon && s.0 <= 0.92 * noon && s.4 > 2.0)
            .max_by(|a, b| a.2.partial_cmp(&b.2).unwrap());
        let g = golden.expect("no golden-hour sample");
        assert!(
            g.2 >= 1.20 * noon_ratio,
            "golden R/G {:.2} vs noon {:.2}",
            g.2,
            noon_ratio
        );
        assert!(
            matches!(g.3, Phase::Day | Phase::Dusk),
            "golden sample should be a low sun, got {:?}",
            g.3
        );

        // B104b / D102: Darker city at sunset (amends D4) — roughly 45–60 % of noon at sunset.
        let sunset_samples: Vec<_> = samples
            .iter()
            .filter(|s| s.3 == Phase::Dusk && s.4 <= 0.5 && s.4 >= -1.8)
            .collect();
        assert!(!sunset_samples.is_empty(), "no sunset sample found");
        for s in &sunset_samples {
            let frac = s.0 / noon;
            // D187 lifts golden and blue hour ~20 % over B104b's 45–60 %.
            assert!(
                frac >= 0.54 && frac <= 0.72,
                "sunset luminance {:.1}% of noon (must be 54–72 % per B104b + D187)",
                frac * 100.0
            );
        }

        // B104b: Blue hour goes lower than sunset (roughly 28–42 % of noon) and cooler.
        let blue_samples: Vec<_> = samples
            .iter()
            .filter(|s| s.3 == Phase::Dusk && s.4 <= -4.0 && s.4 >= -9.0)
            .collect();
        assert!(!blue_samples.is_empty(), "no blue hour sample found");
        for s in &blue_samples {
            let frac = s.0 / noon;
            // D187: ~20 % over B104b's 28–42 %.
            assert!(
                frac >= 0.33 && frac <= 0.51,
                "blue hour luminance {:.1}% of noon (must be lower than sunset, 33–51 % per D187)",
                frac * 100.0
            );
            // Ambient tint is cool: blue component of tint is higher than red component
            assert!(
                s.1[2] / ART[2] >= s.1[0] / ART[0],
                "blue hour ambient tint is not cool (blue/red ratio): {:?}",
                s.1
            );
        }

        // Moody blue night: 20-35 % of noon, blue dominant.
        for s in samples.iter().filter(|s| s.3 == Phase::Night) {
            let frac = s.0 / noon;
            assert!(frac >= 0.20 && frac <= 0.35, "night luminance {:.0}% of noon", frac * 100.0);
            assert!(s.1[2] >= s.1[0] && s.1[2] >= s.1[1], "night is not blue-dominant: {:?}", s.1);
        }

        // Smooth: no sample jumps more than 11 % of noon from its neighbour (new D4 curve).
        for (i, w) in samples.windows(2).enumerate() {
            let d = (w[1].0 - w[0].0).abs() / noon;
            if std::env::var("B104_DBG").is_ok() && d > 0.06 {
                let st = state(base + (i as i64 + 1) * 10 * 60_000, lat, lon);
                println!("jump {:.0}% at minute {} alt {:.1} phase {:?}", d * 100.0, (i + 1) * 10, st.sun_alt, st.phase);
            }
            assert!(d < 0.11, "luminance jumps {:.0}% in 10 minutes", d * 100.0);
        }
    }
}
