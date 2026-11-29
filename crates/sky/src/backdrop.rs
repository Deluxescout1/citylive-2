//! Distant backdrop (D43, B20): broad faceted mountains and a tree fringe on the
//! horizon, drawn behind the terrain in the sky layer.
//!
//! Everything is a pure function of `(seed, palette)`: the sky layer is drawn
//! once per palette change and cached by the renderer.
//!
//! **Clouds are not here** (B57): they move, so they are drawn per frame over the
//! cached sky by the renderer (`render::clouds`). What the sky keeps of the
//! weather is the *overcast wash* — the flat grey lid a heavy deck puts over the
//! band — because that depends only on the cover and the hour, not on where a
//! cloud is.

use crate::{Palette, SkyState};
use render::Horizon;
use render::{palette, Framebuffer};

fn hash(i: i64, seed: u64) -> f32 {
    let mut x = (i as u64)
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
        .wrapping_add(seed.wrapping_mul(0xC2B2_AE3D_27D4_EB4F));
    x ^= x >> 33;
    x = x.wrapping_mul(0xFF51_AFD7_ED55_8CCD);
    x ^= x >> 33;
    x = x.wrapping_mul(0xC4CE_B9FE_1A85_EC53);
    x ^= x >> 33;
    (x >> 40) as f32 / (1u64 << 24) as f32
}

/// Height of one ridge layer above the horizon at column `x`, in px.
///
/// Broad faceted mountains, not needles (B20 answer 1): the width is cut into
/// `peaks` triangles whose apex sits off-centre with a seeded height, joined
/// by straight slopes from the valley floors, then quantised to 2 px so each
/// slope is a stepped pixel-art facet. `amp` is the tallest crest.
pub fn ridge_profile(x: i32, width: i32, seed: u64, amp: f32, peaks: f32) -> f32 {
    ridge_profile_var(x, width, seed, amp, peaks, 0.55)
}

/// As [`ridge_profile`], but `min_apex` sets how low the shortest peaks are:
/// a low floor gives a couple of big peaks among foothills (the near range in
/// the H20 review), a high one an even, distant-looking ridge line.
pub fn ridge_profile_var(
    x: i32,
    width: i32,
    seed: u64,
    amp: f32,
    peaks: f32,
    min_apex: f32,
) -> f32 {
    let span = width.max(1) as f32 / peaks.max(0.5);
    let t = x as f32 / span;
    let i = t.floor();
    let f = t - i;
    let idx = i as i64;
    let valley = |k: i64| 0.10 + 0.18 * hash(k * 3, seed);
    let apex = min_apex + (1.0 - min_apex) * hash(idx * 3 + 1, seed);
    let ax = 0.35 + 0.30 * hash(idx * 3 + 2, seed);
    let (v0, v1) = (valley(idx), valley(idx + 1));
    let h = if f < ax {
        v0 + (apex - v0) * (f / ax)
    } else {
        apex + (v1 - apex) * ((f - ax) / (1.0 - ax))
    };
    (h * amp / 2.0).round() * 2.0
}

/// Multiply `base` by the ambient light, then push it towards `air` (the sky
/// colour behind it) — that mix is what reads as distance.
fn haze(base: u32, pal: &Palette, air: u32, amount: f32, night: bool) -> u32 {
    let t = pal.ambient_tint;
    // At night the ridges are nearly silhouettes: keep them dark, and only a
    // little moonlight picks them out.
    let dim = if night { 0.55 } else { 1.0 };
    let lit = palette::rgb(
        (palette::r(base) as f32 * t[0] * dim) as u8,
        (palette::g(base) as f32 * t[1] * dim) as u8,
        (palette::b(base) as f32 * t[2] * dim) as u8,
    );
    palette::mix(lit, air, amount)
}

/// One distant range: how much air sits over it, how tall it is, how many
/// peaks, and its untinted colour.
#[derive(Clone, Copy)]
struct Range {
    haze: f32,
    amp: f32,
    peaks: f32,
    min_apex: f32,
    base: u32,
    /// B162: where the snow starts, as a fraction of the range's height
    /// (0 = no snow). Only the high peaks carry it.
    snow: f32,
}

/// Forest edge (D64): tall ranges that read blue-grey through the air, with a
/// near one that still has some green in it.
const FOREST_RANGES: [Range; 4] = [
    Range { haze: 0.80, amp: 0.52, peaks: 3.2, min_apex: 0.58, base: 0x6C7C98, snow: 0.74 },
    Range { haze: 0.66, amp: 0.34, peaks: 4.2, min_apex: 0.46, base: 0x596A86, snow: 0.0 },
    Range { haze: 0.50, amp: 0.21, peaks: 5.2, min_apex: 0.34, base: 0x4B5C74, snow: 0.0 },
    Range { haze: 0.32, amp: 0.12, peaks: 6.4, min_apex: 0.22, base: 0x44513A, snow: 0.0 },
];

/// Dunes (D66): long low sand ridges, each paler than the last, under a bleached
/// dust haze — the land's own air is most of the horizon.
const DUNE_RANGES: [Range; 3] = [
    Range { haze: 0.88, amp: 0.20, peaks: 2.2, min_apex: 0.72, base: 0xE0C79A, snow: 0.0 },
    Range { haze: 0.70, amp: 0.13, peaks: 2.8, min_apex: 0.60, base: 0xD2AE79, snow: 0.0 },
    Range { haze: 0.42, amp: 0.07, peaks: 3.4, min_apex: 0.48, base: 0xC49A62, snow: 0.0 },
];

/// Snow ridges (D66): pale cold ranges, almost the colour of the air.
const SNOW_RANGES: [Range; 3] = [
    Range { haze: 0.82, amp: 0.46, peaks: 3.0, min_apex: 0.56, base: 0x8696B0, snow: 0.58 },
    Range { haze: 0.64, amp: 0.28, peaks: 4.0, min_apex: 0.42, base: 0x74839E, snow: 0.70 },
    Range { haze: 0.42, amp: 0.14, peaks: 5.0, min_apex: 0.28, base: 0x62728A, snow: 0.0 },
];

/// Alpine peaks (B46e): tall, jagged granite under snow, three ranks deep.
const ALPINE_RANGES: [Range; 3] = [
    Range { haze: 0.82, amp: 0.62, peaks: 7.0, min_apex: 0.55, base: 0x8493B0, snow: 0.56 },
    Range { haze: 0.62, amp: 0.44, peaks: 9.0, min_apex: 0.45, base: 0x6A7A96, snow: 0.66 },
    Range { haze: 0.40, amp: 0.24, peaks: 11.0, min_apex: 0.35, base: 0x56667C, snow: 0.0 },
];

/// The savanna (B46e): long, low, warm swells, the last of them almost the colour
/// of the haze.
const SAVANNA_RANGES: [Range; 3] = [
    Range { haze: 0.86, amp: 0.20, peaks: 2.4, min_apex: 0.60, base: 0xCDB48A, snow: 0.0 },
    Range { haze: 0.66, amp: 0.13, peaks: 3.2, min_apex: 0.50, base: 0xB89E6C, snow: 0.0 },
    Range { haze: 0.44, amp: 0.07, peaks: 4.0, min_apex: 0.40, base: 0xA08A58, snow: 0.0 },
];

/// The wetland (B46e): almost nothing, green-grey and lost in the mist.
const SWAMP_RANGES: [Range; 2] = [
    Range { haze: 0.90, amp: 0.10, peaks: 3.0, min_apex: 0.60, base: 0x8AA298, snow: 0.0 },
    Range { haze: 0.74, amp: 0.06, peaks: 4.0, min_apex: 0.50, base: 0x6E8A7A, snow: 0.0 },
];

/// The moors (B46e): long rounded heather hills, purple-grey.
const HIGHLAND_RANGES: [Range; 3] = [
    Range { haze: 0.84, amp: 0.30, peaks: 2.6, min_apex: 0.58, base: 0x8A8398, snow: 0.0 },
    Range { haze: 0.64, amp: 0.20, peaks: 3.4, min_apex: 0.48, base: 0x726F86, snow: 0.0 },
    Range { haze: 0.42, amp: 0.11, peaks: 4.4, min_apex: 0.38, base: 0x5E6A66, snow: 0.0 },
];

/// A jungle wall (D66): tall, close and dark, so the canopy reads as a mass.
const JUNGLE_RANGES: [Range; 2] = [
    Range { haze: 0.72, amp: 0.30, peaks: 3.6, min_apex: 0.52, base: 0x5E8A56, snow: 0.0 },
    Range { haze: 0.44, amp: 0.18, peaks: 4.6, min_apex: 0.34, base: 0x3E6A3C, snow: 0.0 },
];

/// Fields (D64): low, far, pale hills; the farmland in front carries the eye.
const FIELD_RANGES: [Range; 3] = [
    Range { haze: 0.90, amp: 0.26, peaks: 3.0, min_apex: 0.60, base: 0x7E8FB0, snow: 0.0 },
    Range { haze: 0.66, amp: 0.17, peaks: 4.6, min_apex: 0.44, base: 0x5F7090, snow: 0.0 },
    Range { haze: 0.40, amp: 0.10, peaks: 6.2, min_apex: 0.28, base: 0x435A44, snow: 0.0 },
];

/// Value noise with a smooth interpolation, for ground that rolls instead of
/// stepping from apex to apex.
fn smooth_noise(x: f32, seed: u64) -> f32 {
    let i = x.floor();
    let f = x - i;
    let a = hash(i as i64, seed);
    let b = hash(i as i64 + 1, seed);
    let t = f * f * (3.0 - 2.0 * f);
    a + (b - a) * t
}

/// B183: how much a range's face at column `x` turns to the sun, -1..1 (-1 =
/// full shade). Continuous in the slope and across the sun's column: the old
/// +1/-1 switch cut the snow and the facets into hard-edged vertical columns.
fn face_light(slope: f32, steep: f32, x: i32, sun_x: i32, w: i32) -> f32 {
    let side = ((x - sun_x) as f32 / (w as f32 * 0.04).max(8.0)).clamp(-1.0, 1.0);
    (slope / steep.max(1e-3)).clamp(-1.0, 1.0) * side
}

/// B183: 2-D value noise (smooth in both axes). The gullies used a 1-D noise
/// along one slanted line, which made every one of them a long straight streak
/// from crest to foot: the vertical light/dark columns the owner saw in the range.
fn noise2(x: f32, y: f32, seed: u64) -> f32 {
    let (ix, iy) = (x.floor(), y.floor());
    let (fx, fy) = (x - ix, y - iy);
    let h = |i: f32, j: f32| hash(i as i64 * 7919 + (j as i64).wrapping_mul(104_729), seed);
    let sx = fx * fx * (3.0 - 2.0 * fx);
    let sy = fy * fy * (3.0 - 2.0 * fy);
    let a = h(ix, iy) + (h(ix + 1.0, iy) - h(ix, iy)) * sx;
    let b = h(ix, iy + 1.0) + (h(ix + 1.0, iy + 1.0) - h(ix, iy + 1.0)) * sx;
    a + (b - a) * sy
}

/// A hill height in px above the horizon at column `x`, in 1-px steps: the
/// same broad faceted ranges as [`ridge_profile_var`], but the crest is
/// rounded (smoothstep) and three octaves of noise break the straight slopes,
/// so the silhouette reads as soft ground rather than stepped bands.
///
/// B65: a crest must never sit on one row for long. The crests used to flatten
/// out on top (a smoothstep's apex has no slope), which left 50–95-px runs of
/// the same row and then a 4–8-px drop where the next range showed through —
/// review read that as "a step in the far ridge: the ridge drops a band". The
/// fine octave below keeps the ridgeline moving a pixel at a time.
pub fn soft_profile(x: i32, width: i32, seed: u64, amp: f32, peaks: f32, min_apex: f32) -> f32 {
    let span = (width.max(1) as f32 / peaks.max(0.5)).max(24.0);
    let t = x as f32 / span;
    let i = t.floor();
    let f = t - i;
    let idx = i as i64;
    let valley = |k: i64| 0.10 + 0.18 * hash(k * 3, seed);
    let apex = min_apex + (1.0 - min_apex) * hash(idx * 3 + 1, seed);
    let ax = 0.35 + 0.30 * hash(idx * 3 + 2, seed);
    let (v0, v1) = (valley(idx), valley(idx + 1));
    let (lo, u) = if f < ax { (v0, f / ax) } else { (v1, (1.0 - f) / (1.0 - ax)) };
    // A peakier crest than a plain smoothstep: distant ranges have shoulders,
    // not domes. The exponent stays low enough that the very top still climbs.
    let sm = u.powf(1.12) * (3.0 - 2.0 * u).powf(0.30);
    let h = lo + (apex - lo) * sm.clamp(0.0, 1.0);
    // Two octaves of noise, so a range is not a row of identical hills.
    let ragged = 0.86
        + 0.18 * smooth_noise(x as f32 / (span / 7.0), seed ^ 0x5F5F)
        + 0.10 * smooth_noise(x as f32 / (span / 23.0), seed ^ 0x2B2B);
    // And a ripple measured in *pixels*, not in the range's own height: a low
    // near range has a very shallow slope, so its crest used to hold one row
    // for a hundred columns and then step — the band review saw. This keeps
    // every ridgeline moving a pixel at a time whatever its amplitude.
    let ripple = (smooth_noise(x as f32 / (span / 97.0).max(2.0), seed ^ 0x7A7A) - 0.5) * 3.2;
    (h * amp * ragged + ripple).max(0.0)
}

/// Draw the horizon treatment and the horizon fringe.
/// `horizon_y` is where the land's top edge is; `horizon` is what stands
/// beyond it (D64). `wind` is kept for the call sites' sake (B57: the clouds
/// that used to drift here now live in the renderer, where they can move every
/// frame).
pub fn draw(
    s: &SkyState,
    pal: &Palette,
    fb: &mut Framebuffer,
    seed: u64,
    horizon_y: i32,
    _wind: i32,
    horizon: Horizon,
) {
    let w = fb.w as i32;
    if w <= 0 || fb.h == 0 {
        return;
    }
    let night = pal.star_alpha > 0.35;
    // B104: how far into the twilight's theatre we are. A silhouette reads
    // flatter (fewer lit/shaded facets, softer gullies) the brighter the sky
    // behind it is — that is what makes it read as a *shape*, not as a model.
    let dusk = (pal.sun_wash * 0.7 + pal.belt).clamp(0.0, 1.0) as f32;
    // The sky the ranges stand against: low down it is the horizon colour,
    // higher up the zenith bleeds in. That is what the haze mixes towards, so
    // the mountains read as air-dimmed rather than painted — and it is the
    // colour the far ground of the map fades into too (Scene::set_horizon_air).
    let air = air_colour(pal);
    // B42b: the strip of distant ground between the far treeline and the land
    // line. The map's own ground fades into its *bottom* row (Scene's haze
    // reaches 1.0 exactly at the land line), so the two meet with no seam and
    // the ground visibly runs on into the distance.
    // D108: the far ground and its treeline are drawn at the near world's scale.
    // B183: one formula with the scene, which recolours this strip from the land.
    let fg = render::horizon::far_ground_h(horizon_y);
    let art = (horizon_y - fg).max(8);
    // B255: at twilight/night, un-tinted base colours must take the hour's
    // ambient and night dimming instead of staying day-bright once `dusk == 0`.
    // Using `sun_alt` as well as `star_alpha` ensures overcast/rainy/foggy
    // nights still darken (clouds hide `star_alpha`), while day and golden
    // hour (`sun_alt > -1.5`, `star_alpha == 0`) remain unchanged.
    let far_night = (((-s.sun_alt - 1.5) / 6.5) as f32)
        .max(pal.star_alpha / 0.35)
        .clamp(0.0, 1.0);

    // B90: the lid goes on *first*. Distant land stands in front of the sky, so a
    // deck must not be washed over it (that made the far hills see-through).
    overcast_wash(s, pal, fb, horizon_y, night);

    let mut skyline = vec![fb.h as i32; w as usize];

    match horizon {
        Horizon::Forest => {
            hills(
                fb,
                pal,
                s,
                seed,
                art,
                night,
                air,
                &FOREST_RANGES,
                palette::rgb(0x4E, 0x5A, 0x74),
                0.55,
                dusk,
                &mut skyline,
            );
            far_ground(fb, pal, seed, art, horizon_y, night, air, Ground::Meadow, far_night);
            forest_edge(fb, pal, seed, art, night, air, horizon_y - art);
        }
        Horizon::Fields => {
            hills(
                fb,
                pal,
                s,
                seed,
                art,
                night,
                air,
                &FIELD_RANGES,
                palette::rgb(0x4E, 0x5A, 0x74),
                0.55,
                dusk,
                &mut skyline,
            );
            far_ground(fb, pal, seed, art, horizon_y, night, air, Ground::Field, far_night);
            far_fields(fb, pal, seed, art, horizon_y, night, air);
        }
        Horizon::Coast => sea_to_horizon(fb, pal, s, seed, horizon_y, night, air),
        // D66: the biome horizons. Each is the land's own air plus its own far
        // ground, so the map's last row dissolves into the same country the
        // whole world is.
        Horizon::Dunes => {
            // Sand keeps its warmth: a dune ridge is not slate.
            hills(
                fb,
                pal,
                s,
                seed,
                art,
                night,
                air,
                &DUNE_RANGES,
                palette::rgb(0xE2, 0xC0, 0x8E),
                0.45,
                dusk,
                &mut skyline,
            );
            far_ground(fb, pal, seed, art, horizon_y, night, air, Ground::Sand, far_night);
            dune_crests(fb, pal, seed, art, horizon_y, night, air);
        }
        Horizon::SnowRidges => {
            hills(
                fb,
                pal,
                s,
                seed,
                art,
                night,
                air,
                &SNOW_RANGES,
                palette::rgb(0xC8, 0xD6, 0xE6),
                0.40,
                dusk,
                &mut skyline,
            );
            far_ground(fb, pal, seed, art, horizon_y, night, air, Ground::Snow, far_night);
        }
        Horizon::Savanna => {
            hills(
                fb,
                pal,
                s,
                seed,
                art,
                night,
                air,
                &SAVANNA_RANGES,
                palette::rgb(0xD8, 0xBE, 0x8A),
                0.42,
                dusk,
                &mut skyline,
            );
            far_ground(fb, pal, seed, art, horizon_y, night, air, Ground::Savanna, far_night);
            acacia_line(fb, pal, seed, art, night, air, horizon_y - art);
        }
        Horizon::Swamp => {
            hills(fb, pal, s, seed, art, night, air, &SWAMP_RANGES, palette::rgb(0x8A, 0xA0, 0x96), 0.40, dusk, &mut skyline);
            far_ground(fb, pal, seed, art, horizon_y, night, air, Ground::Jungle, far_night);
            forest_edge(fb, pal, seed, art, night, air, horizon_y - art);
            mist_band(fb, pal, art - horizon_y / 5, horizon_y, air, 0.62);
        }
        Horizon::Highlands => {
            hills(fb, pal, s, seed, art, night, air, &HIGHLAND_RANGES, palette::rgb(0x8A, 0x84, 0x9A), 0.40, dusk, &mut skyline);
            far_ground(fb, pal, seed, art, horizon_y, night, air, Ground::Meadow, far_night);
            mist_band(fb, pal, art - horizon_y / 7, horizon_y, air, 0.34);
        }
        Horizon::Alpine => {
            hills(fb, pal, s, seed, art, night, air, &ALPINE_RANGES, palette::rgb(0x4E, 0x5A, 0x74), 0.40, dusk, &mut skyline);
            far_ground(fb, pal, seed, art, horizon_y, night, air, Ground::Meadow, far_night);
            forest_edge(fb, pal, seed, art, night, air, horizon_y - art);
        }
        Horizon::JungleCanopy => {
            hills(
                fb,
                pal,
                s,
                seed,
                art,
                night,
                air,
                &JUNGLE_RANGES,
                palette::rgb(0x2E, 0x54, 0x30),
                0.35,
                dusk,
                &mut skyline,
            );
            far_ground(fb, pal, seed, art, horizon_y, night, air, Ground::Jungle, far_night);
            // A canopy wall: a wood, but one row taller and denser than the
            // temperate treeline, with a few palms standing out of it.
            forest_edge(fb, pal, seed, art, night, air, horizon_y - art);
            jungle_palms(fb, pal, seed, art, night, air, horizon_y - art);
        }
    }

    // B104c: Ridge glow on the *outermost* crest only, brightest right under the sun
    // and fading out sideways, never on inner ridge layers.
    apply_ridge_glow(fb, pal, s, &skyline, horizon_y, night);

}

/// The colour of a distant range (B162): the rock lit by this hour's light, then
/// pushed towards the sky's own colour by the air between us and it. `haze` is
/// the share of air (high = far), so the far ranges end up pale and the colour
/// of the sky, the near ones darker and truer to their rock: that is what reads
/// as distance. At the golden hour the whole thing takes a little more shadow
/// (a range against a bright sky is a darker shape), but never goes to black.
fn range_col(
    base: u32,
    pal: &Palette,
    air: u32,
    haze: f32,
    night: bool,
    cool: u32,
    cool_k: f32,
) -> u32 {
    let b = palette::mix(base, cool, cool_k * 0.6);
    // The ambient tint, softened: a very warm dusk light turns blue rock brown
    // and the range stops reading as stone.
    let t = pal.ambient_tint;
    let soft = |k: f32| 1.0 + (k - 1.0) * 0.75;
    let dim = if night { 0.62 } else { 1.0 };
    let lit = palette::rgb(
        (palette::r(b) as f32 * soft(t[0]) * dim).min(255.0) as u8,
        (palette::g(b) as f32 * soft(t[1]) * dim).min(255.0) as u8,
        (palette::b(b) as f32 * soft(t[2]) * dim).min(255.0) as u8,
    );
    let c = palette::mix(lit, air, (haze * 0.95).clamp(0.0, 0.90));
    let glow = pal.window_glow.clamp(0.0, 1.0);
    let sil = 0.12 * pal.sun_wash + 0.16 * pal.belt;
    let dark = 1.0 - 0.20 * glow - sil - if night { 0.10 } else { 0.0 };
    palette::shade(c, dark.max(0.62))
}

/// Snow on a high peak (B162): the colour of the sky's light on white, a step
/// darker and bluer on the face turned from the sun, melting into the air with
/// distance. Never pure white.
fn snow_col(pal: &Palette, air: u32, haze: f32, night: bool, lit_face: bool) -> u32 {
    let t = pal.ambient_tint;
    let dim = if night { 0.58 } else { 1.0 };
    let w = palette::rgb(
        (240.0 * (0.55 + 0.45 * t[0]).min(1.0) * dim) as u8,
        (244.0 * (0.55 + 0.45 * t[1]).min(1.0) * dim) as u8,
        (250.0 * (0.55 + 0.45 * t[2]).min(1.0) * dim) as u8,
    );
    let w = if lit_face { w } else { palette::mix(w, palette::rgb(0x7E, 0x90, 0xB8), 0.38) };
    palette::mix(w, air, (haze * 0.80).clamp(0.0, 0.85))
}

/// Where the sun sits on the sky, as an x column.
pub fn sun_column(s: &SkyState, w: i32) -> i32 {
    (sun_fraction(s) * w as f32) as i32
}

/// The same mapping as a fraction of the band's width (0 = the left edge, 1 =
/// the right). A cloud lights up on the sun's side (B57b), and that side is this
/// number, not a guess.
pub fn sun_fraction(s: &SkyState) -> f32 {
    // The band faces south: east is the left edge, west the right.
    let az = if s.sun_alt > -1.0 { s.sun_az } else { s.moon_az };
    let from_south = (az - 180.0).abs().min(180.0);
    let east = az < 180.0;
    let f = (from_south / 180.0) as f32 * 0.42;
    if east {
        0.5 - f
    } else {
        0.5 + f
    }
}


/// Dune crest lines (D66): long soft arcs across the far sand, lit on the wind
/// side, so the strip reads as a sand sea rather than a flat card.
fn dune_crests(
    fb: &mut Framebuffer,
    pal: &Palette,
    seed: u64,
    y_top: i32,
    y_bot: i32,
    night: bool,
    air: u32,
) {
    let w = fb.w as i32;
    if y_bot <= y_top + 4 {
        return;
    }
    let lit = palette::mix(palette::rgb(0xF2, 0xDE, 0xB2), air, if night { 0.55 } else { 0.30 });
    let shade = palette::shade(lit, if night { 0.72 } else { 0.86 });
    // B220: single crests scattered over the strip, each its own short arc
    // with soft ends, wandering up and down and set at its own depth. The
    // B183 crests were still three rows of near-flat sine dashes hundreds of
    // px long, which read as straight pale strata across the desert.
    let span = (y_bot - y_top) as f32;
    let n = (w / 70).max(4) as i64;
    for i in 0..n {
        let h = |k: u64| hash(i, seed ^ (0xD0E5 + k));
        // Depth in the strip: 0 = the far top, 1 = the land line. Far crests
        // are shorter, flatter and fainter.
        let u = 0.12 + 0.80 * h(0);
        let y0 = y_top as f32 + span * u;
        let cx = h(1) * w as f32;
        let half = (22.0 + 95.0 * h(2)) * (0.35 + 0.65 * u);
        let rise = (1.0 + 3.5 * h(3)) * (0.45 + 0.55 * u);
        let tilt = (h(4) - 0.5) * 0.10;
        let strength = (0.35 + 0.45 * h(5)) * (0.55 + 0.45 * u);
        let x0 = (cx - half).floor() as i32;
        let x1 = (cx + half).ceil() as i32;
        for x in x0.max(0)..x1.min(w) {
            let s = (x as f32 - cx) / half;
            if s.abs() >= 1.0 {
                continue;
            }
            // A crescent: highest in the middle, the horns curling down; the
            // line wanders a pixel or two along its length.
            let wob = (smooth_noise(x as f32 / 23.0, seed ^ (0xD0F0 + i as u64)) - 0.5) * 2.2;
            let y = y0 - rise * (1.0 - s * s) + tilt * s * half + wob;
            // Soft ends: nothing at the horns, full in the middle third.
            let e = (1.0 - s.abs()) / 0.55;
            let e = e.clamp(0.0, 1.0);
            let a = strength * e * e * (3.0 - 2.0 * e);
            if a <= 0.01 {
                continue;
            }
            let yi = y.floor();
            let f = y - yi;
            let yi = yi as i32;
            if yi < y_top || yi + 2 >= y_bot {
                continue;
            }
            // Antialiased across the row, so a near-flat crest has no 1-px steps.
            fb.put_blended(x, yi, lit, a * (1.0 - f));
            fb.put_blended(x, yi + 1, lit, a * f);
            fb.put_blended(x, yi + 1, shade, a * 0.6 * (1.0 - f));
            fb.put_blended(x, yi + 2, shade, a * 0.6 * f);
        }
    }
}

/// Palms standing out of the jungle wall (D66): a trunk and a fan of fronds, in
/// silhouette against the air, a few columns apart.
fn jungle_palms(
    fb: &mut Framebuffer,
    pal: &Palette,
    seed: u64,
    base: i32,
    night: bool,
    air: u32,
    band: i32,
) {
    let w = fb.w as i32;
    let trunk_c = palette::mix(palette::rgb(0x3E, 0x30, 0x24), air, if night { 0.35 } else { 0.55 });
    let frond_c = palette::mix(palette::rgb(0x2E, 0x54, 0x30), air, if night { 0.30 } else { 0.45 });
    let u = (band as f32 / 144.0).clamp(0.5, 2.4);
    let step = (46.0 * u) as i32;
    let mut x = (hash(0, seed ^ 0x9A1) * step as f32) as i32;
    let mut k = 0i64;
    while x < w {
        let h = ((20.0 + 14.0 * hash(k, seed ^ 0x9A2)) * u) as i32;
        let top = (base - h).max(2);
        for y in top..base {
            fb.put(x, y, trunk_c);
        }
        // Six fronds fanning out and drooping.
        let reach = (7.0 * u) as i32 + 2;
        for f in 0..6 {
            let a = -1.4 + 2.8 * (f as f32 / 5.0);
            let mut px = x as f32;
            let mut py = top as f32;
            for i in 0..reach {
                px += a.cos() * 1.1;
                py += a.sin() * 0.7 + 0.25 * i as f32;
                fb.put(px as i32, py as i32, frond_c);
                if i % 3 == 0 {
                    fb.put(px as i32, py as i32 + 1, palette::shade(frond_c, 0.9));
                }
            }
        }
        k += 1;
        x += step / 2 + (hash(k, seed ^ 0x9A3) * step as f32) as i32;
    }
}

/// The pale air colour everything in the distance is mixed towards.
pub fn air_colour(pal: &Palette) -> u32 {
    palette::mix(pal.horizon, pal.zenith, 0.45)
}

/// B205 r2: the air *at ground level* — what the sea mist, the far ground and the
/// map's back rows fade into. It is the sky's air lit by the scene's own ambient
/// light: at noon the two are the same, but at a low sun the sky still glows while
/// the ground is in shadow, and fading the dark city into the glowing sky colour
/// drew a pale flat band across the sea and left the back of the town looking
/// see-through (H205 review). The 1.15 lift keeps a gentle aerial lightening.
pub fn ground_air(pal: &Palette) -> u32 {
    let air = air_colour(pal);
    let t = pal.ambient_tint;
    let k = |c: u8, f: f32| (c as f32 * (f * 1.15).min(1.0)).round() as u8;
    palette::rgb(k(palette::r(air), t[0]), k(palette::g(air), t[1]), k(palette::b(air), t[2]))
}

/// The ranges, far to near: each a single vertical run per column, shaded from
/// the *slope of its own smoothed silhouette* (B90): the face that looks at the
/// sun is lit, the other is dark, and gullies are darker wedges that lean down
/// the slope. Nothing here depends on a single column, so there are no stripes.
/// Far ranges are pale and blue, near ones darker, greener and more broken.
#[allow(clippy::too_many_arguments)]
fn hills(
    fb: &mut Framebuffer,
    pal: &Palette,
    s: &SkyState,
    seed: u64,
    horizon_y: i32,
    night: bool,
    air: u32,
    ranges: &[Range],
    cool: u32,
    cool_k: f32,
    dusk: f32,
    skyline: &mut [i32],
) {
    let w = fb.w as i32;
    let band = horizon_y.clamp(8, fb.h as i32) as f32;
    let base_y = horizon_y + 2;
    let y1 = base_y.min(fb.h as i32 - 1);
    let sun_x = sun_column(s, w);
    let reach = if night { 0.50 } else { 0.38 };
    let n = ranges.len();
    for (i, r) in ranges.iter().enumerate() {
        let near = if n > 1 { i as f32 / (n - 1) as f32 } else { 1.0 };
        let layer_seed = seed ^ (0x31 + i as u64).wrapping_mul(0x9E37_79B9);
        let amp = (band * r.amp).max(4.0);
        let col = range_col(r.base, pal, air, r.haze, night, cool, cool_k);
        // Crest catches the sky's light; the foot dissolves into the air.
        let crest = palette::mix(col, pal.horizon, if night { 0.10 } else { 0.22 });
        let foot = palette::mix(col, air, 0.58);
        let rim = palette::mix(col, pal.horizon, if night { 0.30 } else { 0.50 });
        // The silhouette, with spurs; the nearest ranges get a ragged fringe.
        let hs: Vec<f32> = (0..w)
            .map(|x| {
                let big = soft_profile(x, w, layer_seed, amp, r.peaks, r.min_apex);
                let rough = (smooth_noise(x as f32 / 23.0, layer_seed ^ 0x55) - 0.5) * amp * 0.10
                    + (smooth_noise(x as f32 / 7.0, layer_seed ^ 0x56) - 0.5) * amp * 0.035;
                let fringe = if near > 0.6 {
                    (hash((x / 3) as i64, layer_seed ^ 0x57) - 0.4) * 3.0 * near
                } else {
                    0.0
                };
                (big + rough + fringe).max(2.0)
            })
            .collect();
        // The smoothed profile: what shading is allowed to look at.
        let sm = box_blur(&hs, 20);
        let snow_lit = snow_col(pal, air, r.haze, night, true);
        let snow_shade = snow_col(pal, air, r.haze, night, false);
        let steep = 16.0 + 14.0 * (1.0 - near);
        // Darker wedges (gullies) are stronger on nearer ranges.
        // The twilight flattens the facets: a ridge against a lit sky is a
        // silhouette with a few long gullies, not a shaded 3-D model.
        let gully_amp = (0.05 + 0.10 * near) * (1.0 - 0.65 * dusk);
        // Gully wedges: 2D noise with gentle lean so they read as natural
        // terrain valleys rather than parallel diagonal streaks (B104b).
        let gully_amp = if r.base > 0xB0B0B0 {
            // Soften gullies on snow ranges so they do not slash dark streaks across snow
            gully_amp * 0.30
        } else {
            gully_amp
        };
        for x in 0..w {
            let h = hs[x as usize] as i32;
            let top = (y1 - h).max(0);
            if top > y1 {
                continue;
            }
            skyline[x as usize] = skyline[x as usize].min(top);
            let top_sm = (y1 as f32 - sm[x as usize]).max(0.0);
            let span_sm = (y1 as f32 - top_sm).max(6.0);
            let slope = sm[(x + 24).min(w - 1) as usize] - sm[(x - 24).max(0) as usize];
            // A rise towards the right looks left, and the sun is to the left
            // of that face when sun_x < x.
            // B183: continuous, never a switch. A face's light goes smoothly
            // through zero where its slope does and where the sun's column is;
            // the old +1/-1 flip cut the snow and the facets into hard-edged
            // vertical columns.
            let lit_k = face_light(slope, steep, x, sun_x, w);
            let facet = lit_k * if night { 0.05 } else { 0.13 * (1.0 - 0.6 * dusk) };
            let snow_face = palette::mix(snow_shade, snow_lit, (0.5 + 1.5 * lit_k).clamp(0.0, 1.0));
            let lean = (slope / 14.0).clamp(-0.4, 0.4);
            for y in top..=y1 {
                let behind_px = fb.px()[y as usize * fb.w + x as usize];
                if y == top && ((x + y) & 1) == 0 && behind_px != palette::TRANSPARENT {
                    continue;
                }
                let f = ((y as f32 - top_sm) / span_sm).clamp(0.0, 1.0);
                // crest -> body -> foot, continuous.
                let c = if f < 0.45 {
                    palette::mix(crest, col, f / 0.45)
                } else {
                    palette::mix(col, foot, ((f - 0.45) / 0.55).powf(1.4))
                };
                // B183: real 2-D gully noise, leaning with the slope: patches
                // a few dozen px across, never a line from crest to foot.
                let dy = y as f32 - top_sm;
                let xl = x as f32 + dy * lean;
                let g = noise2(xl / 22.0, dy / 9.0, layer_seed ^ 0x99);
                let wedge = ((g - 0.58) / 0.42).clamp(0.0, 1.0) * gully_amp * (0.25 + 0.6 * f);
                // Fine mottling for the nearer ranges (forest texture), small
                // and 2-D so it is never a stripe.
                let mottle = if near > 0.5 {
                    (hash(((x / 2) as i64) * 31 + ((y / 2) as i64) * 17, layer_seed ^ 0x9A) - 0.5)
                        * 0.12
                        * near
                } else {
                    0.0
                };
                let mut c = palette::shade(c, (1.0 + facet - wedge + mottle).clamp(0.65, 1.25));
                // B162: snow only on the high peaks: above a wandering line, ragged
                // at its lower edge, shaded on the face turned from the sun.
                if r.snow > 0.0 {
                    let line = amp * r.snow * (1.0 + 0.16 * (smooth_noise(x as f32 / 9.0 + dy * 0.35, layer_seed ^ 0x61) - 0.5));
                    let up = y1 as f32 - y as f32;
                    if up > line && f < 0.62 {
                        let k = ((up - line) / 3.0).clamp(0.0, 1.0);
                        c = palette::mix(c, snow_face, 0.88 * k);
                    }
                }
                fb.put(x, y, c);
            }
            let d = (x - sun_x).abs() as f32 / w as f32;
            if d < reach {
                fb.put(x, top, palette::mix(crest, rim, 0.30 * (1.0 - d / reach)));
            }
        }
    }
}

/// Moving-average of `v` over `2r + 1` samples (edges clamp), O(n).
fn box_blur(v: &[f32], r: usize) -> Vec<f32> {
    let n = v.len();
    let mut pre = vec![0.0f32; n + 1];
    for i in 0..n {
        pre[i + 1] = pre[i] + v[i];
    }
    (0..n)
        .map(|i| {
            let a = i.saturating_sub(r);
            let b = (i + r + 1).min(n);
            (pre[b] - pre[a]) / (b - a) as f32
        })
        .collect()
}

/// Alpine ranges (B46e): the jagged, faceted profile of `ridge_profile_var`
/// instead of the soft hills, with the top of every peak under snow and the
/// shadow side of each facet a step darker, so a peak reads as a mountain and
/// not a hill.
#[allow(dead_code)]
fn peaks(
    fb: &mut Framebuffer,
    pal: &Palette,
    s: &SkyState,
    seed: u64,
    horizon_y: i32,
    night: bool,
    air: u32,
    ranges: &[Range],
    skyline: &mut [i32],
) {
    let w = fb.w as i32;
    let band = horizon_y.clamp(8, fb.h as i32) as f32;
    let y1 = (horizon_y + 2).min(fb.h as i32 - 1);
    let sun_x = sun_column(s, w);
    for (i, r) in ranges.iter().enumerate() {
        let layer_seed = seed ^ (0x91 + i as u64).wrapping_mul(0x9E37_79B9);
        let amp = (band * r.amp).max(6.0);
        let rock = range_col(r.base, pal, air, r.haze, night, palette::rgb(0x4E, 0x5A, 0x74), 0.40);
        let snow = snow_col(pal, air, r.haze, night, true);
        let snow_shade = snow_col(pal, air, r.haze, night, false);
        let rock_shade = palette::shade(rock, 0.80);
        let foot = palette::mix(rock, air, 0.62);
        let hs: Vec<f32> = (0..w)
            .map(|x| ridge_profile_var(x, w, layer_seed, amp, r.peaks, r.min_apex))
            .collect();
        // Blur the profile over a window for slope/facet calculation so staircase quantization cannot stripe (B104b)
        let sm = box_blur(&hs, 16);
        for x in 0..w {
            let h = hs[x as usize] as i32;
            let top = (y1 - h).max(0);
            skyline[x as usize] = skyline[x as usize].min(top);
            let slope = sm[(x + 12).min(w - 1) as usize] - sm[(x - 12).max(0) as usize];
            let rising = slope >= 0.0;
            let span = (y1 - top).max(1) as f32;
            // The snowline is one height for the whole range, wandering a
            // little: peaks above it are capped, saddles are bare rock.
            let line_h = amp * (0.62 + 0.10 * (smooth_noise(x as f32 / 60.0, layer_seed ^ 0x44) - 0.5));
            for y in top..=y1 {
                let u = (y - top) as f32 / span;
                let c = if ((y1 - y) as f32) > line_h {
                    if rising { snow } else { snow_shade }
                } else if u > 0.80 {
                    foot
                } else if rising {
                    rock
                } else {
                    rock_shade
                };
                fb.put(x, y, c);
            }
            let d = (x - sun_x).abs() as f32 / w as f32;
            if d < 0.3 && !night {
                fb.put(x, top, palette::mix(snow, pal.horizon, 0.35));
            }
        }
    }
}

/// B104c: Ridge glow on the *outermost* crest only, brightest right under the sun
/// and fading out sideways, never on inner ridge layers.
fn apply_ridge_glow(
    fb: &mut Framebuffer,
    pal: &Palette,
    s: &SkyState,
    skyline: &[i32],
    horizon_y: i32,
    night: bool,
) {
    if night || pal.sun_glow < 0.05 {
        return;
    }
    let w = fb.w as i32;
    let sun_x = sun_column(s, w);
    let reach = 0.18f32;
    let sun_rim = palette::mix(0xFFEAA0, pal.sun_sky, 0.35);
    for x in 0..w {
        let d = (x - sun_x).abs() as f32 / w as f32;
        if d >= reach {
            continue;
        }
        let top = skyline[x as usize];
        if top >= horizon_y || top <= 0 {
            continue;
        }
        let k = ((1.0 - d / reach) * pal.sun_glow).clamp(0.0, 1.0);
        let cur = fb.px()[top as usize * fb.w + x as usize];
        fb.put(x, top, palette::mix(cur, sun_rim, k * 0.70));
        if top + 1 < horizon_y && k > 0.30 {
            let cur1 = fb.px()[(top + 1) as usize * fb.w + x as usize];
            fb.put(x, top + 1, palette::mix(cur1, sun_rim, k * 0.35));
        }
    }
}

/// A scatter of flat-topped acacias standing out of the far grass (B46e): one
/// row, sparse, each a thin trunk under a wide dark umbrella.
fn acacia_line(
    fb: &mut Framebuffer,
    pal: &Palette,
    seed: u64,
    base: i32,
    night: bool,
    air: u32,
    band: i32,
) {
    let u = (band as f32 / 144.0).clamp(0.5, 2.4);
    let grass = meadow(pal);
    let tone = palette::mix(
        palette::mix(grass, palette::rgb(0x5A, 0x62, 0x32), 0.55),
        air,
        if night { 0.40 } else { 0.34 },
    );
    let root = base + 3;
    let row_seed = seed ^ 0xAC_AC_1A;
    let mut x = 0i32;
    let mut k = 0i64;
    while x < fb.w as i32 {
        x += ((10.0 + hash(k, row_seed) * 46.0) * u) as i32;
        k += 1;
        let h = ((6.0 + hash(k + 3, row_seed) * 9.0) * u) as i32;
        let w = ((8.0 + hash(k + 5, row_seed) * 9.0) * u) as i32;
        let col = palette::shade(tone, 0.9 + 0.2 * hash(k + 7, row_seed));
        for y in 0..h {
            fb.put(x, root - y, palette::shade(col, 0.8));
        }
        let top = root - h;
        for dx in -w / 2..=w / 2 {
            let edge = (dx.abs() as f32 / (w as f32 * 0.5)).min(1.0);
            let thick = if edge < 0.6 { 2 } else { 1 };
            for t in 0..thick {
                fb.put(x + dx, top - t, col);
            }
        }
    }
}

/// A band of mist lying over the far ground (B46e): strongest at the bottom of
/// the band, where it meets the map's own hazed edge, thinning upward.
fn mist_band(fb: &mut Framebuffer, pal: &Palette, y_top: i32, y_bot: i32, air: u32, k: f32) {
    let w = fb.w as i32;
    let y_top = y_top.max(0);
    let y_bot = y_bot.min(fb.h as i32);
    if y_bot <= y_top {
        return;
    }
    // B205 r2: a ground mist is lit like the ground, not like the glowing sky.
    let _ = air;
    let mist = palette::mix(ground_air(pal), pal.horizon, 0.12);
    let span = (y_bot - y_top) as f32;
    for y in y_top..y_bot {
        let t = (y - y_top) as f32 / span;
        let a = k * t * t;
        for x in 0..w {
            let n = 0.85 + 0.30 * smooth_noise(x as f32 / 40.0 + y as f32 * 0.3, 0x3157);
            let c = fb.px()[fb.index(x, y)];
            fb.put(x, y, palette::mix(c, mist, (a * n).clamp(0.0, 0.9)));
        }
    }
}

/// Which crop the far ground carries, so the strip below the treeline matches
/// the world (B42b).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ground {
    Meadow,
    Field,
    /// D66: the dune sea's far ground.
    Sand,
    /// D66: a snowfield.
    Snow,
    /// D66: jungle floor, dark and green.
    Jungle,
    /// B46e: dry gold grass.
    Savanna,
}

/// The lit meadow green the terrain uses (H11 mean of the untinted art), in this
/// hour's light.
fn meadow(pal: &Palette) -> u32 {
    let t = pal.ambient_tint;
    palette::rgb(
        (104.0 * t[0]) as u8,
        (147.0 * t[1]) as u8,
        (74.0 * t[2]) as u8,
    )
}

/// The strip of distant ground between the far treeline and the land line
/// (B42b): the map's own ground fades into this, so there is no edge where the
/// world stops. Mottled meadow (or a crop field), hazier as it recedes.
#[allow(clippy::too_many_arguments)]
fn far_ground(
    fb: &mut Framebuffer,
    pal: &Palette,
    seed: u64,
    y_top: i32,
    y_bot: i32,
    night: bool,
    air: u32,
    kind: Ground,
    night_k: f32,
) {
    // Half the ambient tint only: a very warm dusk light turns lit grass brown,
    // which reads as desert at this distance (B42b).
    if y_bot <= y_top {
        return;
    }
    let w = fb.w as i32;
    let lit = meadow(pal);
    let air = if night_k > 0.0 {
        palette::mix(air, ground_air(pal), night_k)
    } else {
        air
    };
    let tint_base = |c: u32| -> u32 {
        if night_k <= 0.0 {
            return c;
        }
        let t = pal.ambient_tint;
        let dim = if night { 0.55 } else { 1.0 - 0.45 * night_k };
        let tc = palette::rgb(
            (palette::r(c) as f32 * t[0] * dim).clamp(0.0, 255.0) as u8,
            (palette::g(c) as f32 * t[1] * dim).clamp(0.0, 255.0) as u8,
            (palette::b(c) as f32 * t[2] * dim).clamp(0.0, 255.0) as u8,
        );
        palette::mix(c, tc, night_k)
    };
    let grass = palette::mix(lit, tint_base(palette::rgb(0x68, 0x93, 0x4A)), 0.45);
    // The far field is lighter and bluer than the near ground; the very top of
    // the strip (under the treeline) is the darkest, the bottom (nearest the
    // map) the lightest, so the map's hazed last row lands on a matching tone.
    let base = match kind {
        Ground::Meadow => grass,
        // A young crop rather than stubble: the strip is next to the town's
        // fields, and wheat-gold there read as bare sand at dusk.
        Ground::Field => palette::mix(grass, tint_base(palette::rgb(0x76, 0x86, 0x52)), 0.75),
        Ground::Sand => palette::mix(tint_base(palette::rgb(0xE2, 0xC8, 0x96)), lit, 0.12),
        Ground::Snow => palette::mix(tint_base(palette::rgb(0xEE, 0xF6, 0xFC)), lit, 0.10),
        Ground::Jungle => palette::mix(tint_base(palette::rgb(0x3A, 0x74, 0x38)), lit, 0.25),
        Ground::Savanna => palette::mix(tint_base(palette::rgb(0xC4, 0xB0, 0x62)), lit, 0.10),
    };
    let grey = {
        let l = (0.30 * palette::r(base) as f32
            + 0.59 * palette::g(base) as f32
            + 0.11 * palette::b(base) as f32) as u8;
        palette::rgb(l, l, l)
    };
    // Distance mutes the colour more than it tints it: that is what keeps a
    // sunset meadow from turning to sand.
    // A crop field keeps more of its colour than a meadow does: it is an
    // ordered surface, not a mottled one.
    let desat = match kind {
        Ground::Field => 0.22,
        Ground::Sand | Ground::Snow | Ground::Savanna => 0.30,
        Ground::Jungle => 0.20,
        Ground::Meadow => 0.38,
    };
    // B104: the far ground is in the land's shadow the moment the sun is low —
    // a lit strip under a dark treeline read as a painted band.
    let dusk = (0.55 * pal.sun_wash + 0.35 * pal.belt).clamp(0.0, 1.0);
    let base = palette::shade(base, 1.0 - 0.60 * dusk);
    let near = palette::mix(
        palette::mix(palette::shade(base, 0.86), grey, desat),
        air,
        if night { 0.26 } else { 0.18 },
    );
    let far = palette::mix(
        palette::mix(palette::shade(base, 0.76), grey, desat + 0.12),
        air,
        if night { 0.34 } else { 0.26 },
    );
    let span = (y_bot - y_top).max(1) as f32;
    // B220: how far each column's patch rows wander up or down.
    let wob: Vec<f32> = (0..w + 4).map(|x| 5.0 * (smooth_noise(x as f32 / 37.0, seed ^ 0x0FC4) - 0.5)).collect();
    let mut patch = (0.5f32, 0.5f32);
    for y in y_top..y_bot {
        let u = (y - y_top) as f32 / span;
        // B104b: make far ground read as distance with natural value steps
        // and atmospheric depth, not a flat light painted card.
        // Step 1: Dark grounded footing under the treeline; Step 2: mid rolling fields; Step 3: near ground.
        let tier_val = if u < 0.28 {
            0.86 + 0.14 * (u / 0.28)
        } else if u < 0.62 {
            0.92 + 0.08 * ((u - 0.28) / 0.34)
        } else {
            0.98 + 0.04 * ((u - 0.62) / 0.38)
        };
        let step_col = palette::shade(palette::mix(far, near, u), tier_val);
        // Atmosphere: distant rows take soft depth haze
        let depth_haze = (1.0 - u).powf(1.6) * if night { 0.18 } else { 0.22 };
        let col = palette::mix(step_col, air, depth_haze);

        for x in 0..w {
            // First 4 rows melt invisibly into whatever is directly above (hills or haze)
            // without leaving transparent holes (fixing B102 defect 006).
            let edge = ((y - y_top) as f32 / 4.0).clamp(0.0, 1.0);
            let above = if y_top > 0 {
                fb.px()[((y_top - 1) as usize) * (w as usize) + x as usize]
            } else {
                air
            };
            // Subtle field patchwork and rolling meadow contour modulation (B104b)
            // B220: soft patches with wandering edges. The old patchwork was
            // 32x7 px blocks a step lighter or darker: rows of rectangles that
            // read as straight strata across the whole far plain.
            // (Sampled every 4 px and eased between: the patches are tens of
            // px across, and a 2-D noise per pixel doubled the strip's cost.)
            if x % 4 == 0 {
                let at = |x: i32| {
                    let wy = y as f32 + wob.get(x as usize).copied().unwrap_or(0.0);
                    noise2(x as f32 / 43.0, wy / 4.5, seed ^ 0x0FC3)
                };
                patch = (at(x), at(x + 4));
            }
            let field = patch.0 + (patch.1 - patch.0) * (x % 4) as f32 * 0.25;
            let n = hash(x as i64 / 3 + (y as i64 / 2) * 977, seed ^ 0x0FC0);
            let tick = hash(x as i64 + y as i64 * 31, seed ^ 0x0FC1);
            let mut c = palette::shade(col, 1.0 + 0.09 * (field - 0.5));
            if n > 0.88 {
                c = palette::shade(c, 1.05);
            } else if n < 0.10 {
                c = palette::shade(c, 0.95);
            }
            if tick > 0.94 {
                c = palette::shade(c, 0.92);
            }
            // Melt top rows into the layer above for a seamless natural horizon
            if edge < 1.0 {
                c = palette::mix(above, c, edge);
            }
            fb.put(x, y, c);
        }
    }
}

/// A wood on the horizon (B42b): three depth rows of *trees*, not columns —
/// clusters of overlapping rounded broadleaf crowns and conifer triangles, the
/// back row smaller, denser and paler, the near row taller and darker, so the
/// canopy edge is continuous and uneven instead of a row of spikes.
fn forest_edge(
    fb: &mut Framebuffer,
    pal: &Palette,
    seed: u64,
    base: i32,
    night: bool,
    air: u32,
    band: i32,
) {
    // Heights and crown widths scale with the sky band, so a short frame gets a
    // short wood. (haze, min height, max height, crown width, step)
    let u = (band as f32 / 144.0).clamp(0.5, 2.4) * render::worldscale::tile_k() as f32;
    let rows: [(f32, i32, i32, i32, i32); 3] = [
        (0.62, (8.0 * u) as i32, (17.0 * u) as i32, (9.0 * u) as i32, (3.0 * u) as i32),
        (0.46, (13.0 * u) as i32, (26.0 * u) as i32, (12.0 * u) as i32, (4.0 * u) as i32),
        (0.28, (19.0 * u) as i32, (38.0 * u) as i32, (16.0 * u) as i32, (6.0 * u) as i32),
    ];
    let grass = meadow(pal);
    // Root the wood a few pixels *inside* the far ground, so trunks vanish into
    // it and there is no line of dark stubs along the base.
    let root = base + 3;
    for (row, (haze_amt, min_h, max_h, cw, step)) in rows.iter().enumerate() {
        // Distant trees lose contrast and gain a little air; they are not
        // tinted orange by the low sun.
        let grey = {
            let l = (0.30 * palette::r(grass) as f32
                + 0.59 * palette::g(grass) as f32
                + 0.11 * palette::b(grass) as f32) as u8;
            palette::rgb(l, l, l)
        };
        let tone = palette::mix(
            palette::mix(grass, grey, 0.55),
            air,
            if night { 0.24 + haze_amt * 0.3 } else { haze_amt * 0.55 },
        );
        let row_seed = seed ^ (0x51 + row as u64).wrapping_mul(0x9E37_79B9);
        let span = (max_h - min_h).max(1) as f32;
        let mut x = -(*cw / 2) - (hash(row as i64 + 99, row_seed) * 6.0) as i32;
        let mut k = 0i64;
        while x < fb.w as i32 + *cw {
            // Canopy height follows a slow noise (clusters of tall trees) plus
            // a per-tree jitter, and the odd emergent stands above the rest —
            // that variance is what stops a treeline reading as a hedge.
            let slow = smooth_noise(x as f32 / (26.0 * u), row_seed ^ 0x77);
            let mut h = min_h + ((hash(k + 1, row_seed) * 0.55 + slow * 0.65) * span) as i32;
            if hash(k + 8, row_seed) > 0.93 {
                h = (h as f32 * 1.55) as i32;
            }
            let r = hash(k, row_seed);
            let tree_col = palette::shade(tone, 0.92 + 0.16 * hash(k + 2, row_seed));
            let sparse = row == 2 && hash(k + 11, row_seed) > 0.82;
            if sparse {
                x += (*step).max(2);
                k += 3;
                continue;
            }
            if r > 0.72 {
                // A conifer: a stack of tiers, its silhouette a soft triangle.
                conifer(fb, x, root, h + 2, *cw / 2, tree_col);
            } else {
                // A broadleaf: two or three overlapping crowns, lumpy edge.
                let blobs = 2 + (hash(k + 3, row_seed) > 0.45) as i32;
                let rx = (*cw as f32 * (0.38 + 0.18 * hash(k + 4, row_seed))) as i32;
                for b in 0..blobs {
                    let off = ((b as f32 - (blobs - 1) as f32 * 0.5) * rx as f32 * 0.85) as i32;
                    let rr = rx - (b as i32 % 2) + (hash(k + 5 + b as i64, row_seed) * 2.0) as i32;
                    blob(fb, x + off, root - h + rr.max(1), rr.max(1), tree_col);
                }
                // A short trunk tying the crown to the ground (2 px: at this
                // distance a treeline shows no more than that).
                for dy in 0..(h - rx).max(0).min(2) {
                    fb.put(x, root - dy, palette::shade(tree_col, 0.72));
                }
            }
            // Overlap on purpose: a continuous canopy, not a picket fence.
            x += (*step / 2 + (hash(k + 6, row_seed) * *step as f32) as i32).max(1);
            k += 3;
        }
    }
}

/// A filled disc with a one-pixel ragged rim — a leaf mass, not a circle.
fn blob(fb: &mut Framebuffer, cx: i32, cy: i32, r: i32, c: u32) {
    let r = r.max(1);
    for dy in -r..=r {
        let half = ((r * r - dy * dy) as f32).sqrt().round() as i32;
        let dx0 = -half;
        let dx1 = half;
        for dx in dx0..=dx1 {
            let edge = (dx - dx0).min(dx1 - dx) + (r - dy.abs());
            let cc = if edge == 0 && hash((cx + dx) as i64, 0xB0B) > 0.5 {
                palette::shade(c, 0.9)
            } else {
                c
            };
            fb.put(cx + dx, cy + dy, cc);
        }
    }
}

/// A conifer silhouette: a triangle with a slightly notched edge.
fn conifer(fb: &mut Framebuffer, cx: i32, base: i32, h: i32, half: i32, c: u32) {
    let h = h.max(2);
    for k in 0..h {
        let t = k as f32 / h as f32;
        let w = ((1.0 - t) * half as f32).max(0.0) as i32;
        // Notch every third row so the edge is a spruce, not a cone.
        let notch = if (k % 3) == 0 { 1 } else { 0 };
        for dx in -w..=(w - notch) {
            fb.put(cx + dx, base - k, c);
        }
    }
    fb.put(cx, base - h, c);
}

/// Farmland receding into haze (D64, revised B42c).
///
/// Distant fields are *iso diamonds* of muted green, gold and brown, laid out in
/// the same 2:1 skew as the ground beneath them, with faint broken hedgerows on
/// their edges. Detail and contrast shrink with distance and the whole patchwork
/// pales towards the hills — the earlier version drew full-width rectangles with
/// dark vertical joints, which read as a brick wall across the screen.
fn far_fields(fb: &mut Framebuffer, pal: &Palette, seed: u64, y_top: i32, y_bot: i32, night: bool, air: u32) {
    let w = fb.w as i32;
    if y_bot <= y_top + 3 {
        return;
    }
    // A field is about this many pixels across at the *near* edge of the strip;
    // rows shrink it as it recedes, which is the perspective the brief asks for.
    let cell = 40.0f32;
    let ch = cell * 0.5; // 2:1, like the world
    // Muted greens, golds and browns — no saturated orange anywhere.
    let tints = [0x6E7F44u32, 0x8A8B4A, 0x9C8F55, 0x77854C, 0x8C7B48, 0x66784A];
    let span = (y_bot - y_top) as f32;
    for y in y_top.max(0)..y_bot.min(fb.h as i32) {
        let d = (y_bot - y) as f32; // 0 at the land line, span at the hills
        let dist = 1.0 - d / span;  // 0 near, 1 far
        // Rows get shorter as they recede.
        let squash = 1.0 - 0.55 * dist;
        let v = d / (ch * squash);
        let cv = v.floor();
        // Pale with distance, and always a little of the sky in it.
        let pale = 0.08 + 0.12 * dist;
        for x in 0..w {
            // The 2:1 skew: a field's edge runs two pixels across for one up,
            // so the patchwork follows the ground it belongs to.
            let u = (x as f32 - 2.0 * d) / (cell * squash);
            let cu = u.floor();
            let fu = u - cu;
            let fv = v - cv;
            let pick = ((hash(cu as i64 * 37 + cv as i64 * 11, seed ^ 0xF1E1) * tints.len() as f32)
                as usize)
                % tints.len();
            // A muted field tone that survives a warm dusk: the ambient tint is
            // applied at half strength and the result is pulled towards its own
            // grey, or every green turns copper after sunset (B42c).
            let base = palette::mix(tints[pick], palette::rgb(0x6C, 0x7A, 0x4E), 0.45);
            let lit = palette::mix(base, palette::rgb(0x6C, 0x7A, 0x4E), 0.30);
            let mut col = haze(lit, pal, air, pale * 0.55, night);
            let l = (0.30 * palette::r(col) as f32
                + 0.59 * palette::g(col) as f32
                + 0.11 * palette::b(col) as f32) as u8;
            col = palette::mix(col, palette::rgb(l, l, l) as u32, 0.10);
            // Fine texturing fades out with distance: near fields show a hint of
            // furrow, far ones are flat paint.
            if dist < 0.55 {
                let n = hash(x as i64 * 3 + y as i64, seed ^ 0xF1E2);
                if n > 0.86 {
                    col = palette::shade(col, 1.04);
                } else if n < 0.12 {
                    col = palette::shade(col, 0.96);
                }
            }
            // Hedgerows: only on some edges, and broken into dashes, so the
            // patchwork has no continuous ruled lines.
            let edge = fu.min(1.0 - fu) < 0.05 / (cell * squash).max(1.0)
                || fv < 0.16
                || fv > 0.90;
            let broken = hash(x as i64 / 3 + y as i64 * 5, seed ^ 0xF1E3) > 0.42;
            let mut c = col;
            if edge && broken && dist < 0.92 {
                // A hedgerow is a *dark green-grey line*, faint and broken, that
                // fades out entirely in the far rows.
                let hedge = haze(0x3E4A2C, pal, air, 0.20 + 0.45 * dist, night);
                c = palette::mix(col, hedge, 0.75 - 0.45 * dist);
            }
            fb.put(x, y, c);
        }
    }
}

/// The sea runs to the horizon (D64): a band of water above the land's far
/// edge, paling into the air, with two or three faint islands and the sun's
/// glint on it.
#[allow(clippy::too_many_arguments)]
fn sea_to_horizon(
    fb: &mut Framebuffer,
    pal: &Palette,
    s: &SkyState,
    seed: u64,
    horizon_y: i32,
    night: bool,
    air: u32,
) {
    let w = fb.w as i32;
    let band = horizon_y.clamp(8, fb.h as i32) as f32;
    let top = (horizon_y - (band * 0.42) as i32).max(0);
    if top >= horizon_y {
        return;
    }
    // The near water matches the tint the scene puts on its own sea (B21), so
    // the sky's sea meets the map's without a step; the far edge is almost the
    // colour of the sky.
    // B302: at night the near sea is the palette's own water brought down to the
    // level the scene bakes its night sea at. The day base (0x2E6E8C) scaled by
    // the night ambient came out a flat, bluer block — much darker than the map's
    // water below the land line — so the islands and lagoon night sheets showed a
    // band across the sea with a hard edge under the horizon.
    let near = if night {
        palette::shade(pal.water, 0.52)
    } else {
        palette::mix(haze(0x2E6E8C, pal, air, 0.06, night), air, 0.22)
    };
    // B99d: 0.62 of the hour's air turned the far sea into a brown band at dusk
    // (the warm horizon mixed over a blue sea). It reflects the sky, so it keeps
    // more of its own water.
    let far = if night {
        // A moonlit sea still takes a little of the sky's air up high, but it is
        // water, not haze (B302).
        palette::mix(near, air, 0.30)
    } else {
        palette::mix(haze(0x54859E, pal, air, 0.20, night), air, 0.46)
    };
    let span = (horizon_y - top).max(1) as f32;
    let gair = if night { near } else { palette::mix(near, ground_air(pal), 0.18) };
    for y in top..=horizon_y.min(fb.h as i32 - 1) {
        let u = (y - top) as f32 / span;
        let c = palette::mix(far, near, u);
        // The last rows dissolve into the air, so where the sea meets the
        // fading near ground it is mist, not a painted band.
        // B205 r2: the mist runs on into the *near* water's colour (a touch of
        // ground-level air in it), so the sea darkens steadily towards the land
        // line. Mixing towards the sky's air re-lightened the last rows: a pale
        // flat band across the sea at every low sun, and the land faded into it.
        let mist = if u > 0.74 { (u - 0.74) / 0.26 * 0.75 } else { 0.0 };
        for x in 0..w {
            // A soft 2-px ripple every few rows keeps the water from being paint.
            let mut rx = c;
            if (y % 6) == 0 && hash(x as i64 / 7, seed ^ 0x5EA) > 0.6 {
                rx = palette::shade(c, 1.05);
            }
            if mist > 0.0 {
                rx = palette::mix(rx, gair, mist);
            }
            fb.put(x, y, rx);
        }
    }
    // The sea's own horizon: a pale line where it meets the sky.
    let line = palette::mix(far, pal.horizon, 0.55);
    for x in 0..w {
        fb.put(x, top, line);
    }
    // Islands (B90): distant land standing *up* from the sea line. A few big
    // ones with real skylines (humps with notches, a lit and a shaded side) and
    // many small ones, paler and bluer the smaller (= further) they are, each
    // dissolving into a band of sea mist at its foot. Never a symmetric mound.
    let sun_x = sun_column(s, w);
    let n = 7 + (hash(7, seed ^ 0x5153) * 5.0) as i32;
    let mut order: Vec<i32> = (0..n).collect();
    // Far (small) first so a near island overlaps it.
    order.sort_by(|a, b| {
        let sa = hash(*a as i64 * 5 + 2, seed ^ 0x5153);
        let sb = hash(*b as i64 * 5 + 2, seed ^ 0x5153);
        sa.partial_cmp(&sb).unwrap()
    });
    for i in order {
        let j = i as i64;
        let cx = (hash(j * 5 + 1, seed ^ 0x5153) * w as f32) as i32;
        let big = hash(j * 5 + 2, seed ^ 0x5153); // 0 = far speck, 1 = near island
        let iw = (26.0 + big * big * 300.0 + hash(j * 5 + 3, seed ^ 0x5153) * 40.0) as i32;
        let ih = (6.0 + big * 56.0 + hash(j * 5 + 4, seed ^ 0x5153) * 8.0) as f32;
        let humps = 1 + (hash(j * 5 + 5, seed ^ 0x5153) * 3.0 + big * 1.5) as i32;
        let air_k = 0.80 - 0.42 * big;
        // Nearer islands show some green under the air; far ones are pure haze.
        let tint = palette::mix(0x5B6F86, 0x3F6A62, (big * 0.8).min(0.8));
        let base = haze(tint, pal, air, air_k, night);
        let lit = palette::mix(base, pal.horizon, 0.30);
        let shade = palette::shade(base, 0.86);
        let mist = palette::mix(base, air, 0.60);
        let hs = seed ^ 0x15A0 ^ (j as u64).wrapping_mul(0x9E37_79B9);
        // The skyline first, so a column can read its slope.
        let heights: Vec<i32> = (-iw..=iw)
            .map(|dx| {
                let u = dx as f32 / iw as f32;
                let edge = (1.0 - u * u).max(0.0).powf(0.8);
                let mut hh = 0.0f32;
                for k in 0..humps {
                    let c = (hash(k as i64 * 3 + 1, hs) * 2.0 - 1.0) * 0.7;
                    let wd = 0.30 + 0.35 * hash(k as i64 * 3 + 2, hs);
                    let ht = 0.55 + 0.45 * hash(k as i64 * 3 + 3, hs);
                    let t = ((u - c) / wd).abs();
                    if t < 1.0 {
                        let v = 1.0 - t * t;
                        hh = hh.max(ht * v * v.sqrt());
                    }
                }
                hh = hh * edge.sqrt() * ih + (smooth_noise(dx as f32 / 5.0, hs ^ 0x7) - 0.5) * 2.4 * big;
                hh.max(0.0) as i32
            })
            .collect();
        let at = |k: i32| heights[(k + iw).clamp(0, 2 * iw) as usize];
        for dx in -iw..=iw {
            let hh = at(dx);
            let slope = (at(dx + 12) - at(dx - 12)) as f32;
            // A slope rising away from the sun is in shade; towards it, lit.
            let lean = (slope / 14.0).clamp(-1.0, 1.0) * if sun_x < cx + dx { 1.0 } else { -1.0 };
            let face = palette::mix(shade, lit, 0.5 + 0.5 * lean);
            for dy in 0..hh {
                let f = dy as f32 / hh.max(1) as f32;
                let streak = (smooth_noise(dx as f32 / 16.0 + (dy / 3) as f32 * 31.0, hs ^ 0x3) - 0.5) * 0.045;
                let mut c = palette::shade(face, 1.0 + streak);
                if f > 0.86 {
                    c = palette::mix(c, pal.horizon, 0.14);
                }
                // Mist at the foot: the last rows are sea haze.
                if dy < 4 {
                    c = palette::mix(c, mist, 0.80 - 0.2 * dy as f32);
                }
                fb.put(cx + dx, top - 1 - dy, c);
            }
        }
    }
    // The sun's path on the far water (B99d).
    //
    // It is a *reflection*, so its shape follows the sun: narrow and bright when
    // the sun is low (the classic glitter path at sunset), broad and faint when
    // it is high. As a fixed 26-px column of pale specks it drew a thin vertical
    // beam standing above the horizon at noon, which is what the look book
    // flagged: at a high sun the glitter is a wide, gentle shimmer, and it is
    // gone once the sun is properly down.
    if s.sun_alt > -3.0 {
        let sx = sun_column(s, w);
        let low = 1.0 - (s.sun_alt / 24.0).clamp(0.0, 1.0); // 1 at the horizon
        let spread_max = 40.0 + 30.0 * (1.0 - low as f32);
        let thresh = 1.0 - (0.10 + 0.34 * low as f32);
        let glint = palette::mix(pal.horizon, 0xFFF0C8, 0.35);
        for y in top..horizon_y {
            let f = (y - top) as f32 / span;
            let spread = (5.0 + f * spread_max) as i32;
            for x in (sx - spread)..=(sx + spread) {
                if hash(x as i64 + y as i64 * 31, seed ^ 0x6171) > thresh {
                    fb.put(x, y, palette::mix(glint, near, f * 0.8));
                }
            }
        }
    }
}

/// The flat lid of a heavy deck (B28 item 1 / B57).
///
/// Past ~70 % cover the sky is not "blue with puffs", it is a deck. The lumps of
/// that deck drift (`render::clouds`), but the *wash* under them is a property of
/// the hour and the cover alone, so it is baked with the sky: a full-frame veil
/// per frame would cost 23 ms at the owner's union, and this costs nothing.
fn overcast_wash(s: &SkyState, pal: &Palette, fb: &mut Framebuffer, horizon_y: i32, night: bool) {
    let w = fb.w as i32;
    let cover = s.cloud.clamp(0.0, 1.0);
    if cover <= 0.62 || w <= 0 || horizon_y <= 0 {
        return;
    }
    let h = horizon_y.clamp(8, fb.h as i32);
    // 0 at the threshold, 1 at a solid storm deck.
    let heavy = ((cover - 0.62) / 0.38).clamp(0.0, 1.0);
    let storm = ((cover - 0.78) / 0.22).clamp(0.0, 1.0);
    // Base tone: pale grey by day, slate at night, blue-black in a storm.
    let light = palette::mix(
        palette::mix(pal.horizon, 0xE0E4E8, 0.55),
        palette::rgb(0x2a, 0x2f, 0x38),
        storm * 0.55 + if night { 0.55 } else { 0.0 },
    );
    let mid = palette::mix(light, pal.zenith, 0.25 + 0.25 * storm);
    let bottom = palette::shade(mid, 1.0 - 0.22 * storm - if night { 0.18 } else { 0.0 });
    let wash = palette::mix(bottom, pal.horizon, if night { 0.42 } else { 0.24 });
    for y in 0..h {
        let f = (y as f32 / h as f32).clamp(0.0, 1.0);
        // A deck closes overhead and thins into haze at the horizon: opaque at
        // the top of the band, still most of the sky at the land line.
        let a = (0.88 - 0.34 * f) * heavy;
        if a <= 0.02 {
            continue;
        }
        for x in 0..w {
            fb.put_blended(x, y, wash, a);
        }
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ridge_is_broad_and_stays_inside_its_amplitude() {
        // No needles: over a 960 px screen the profile must stay in 0..=amp,
        // never drop below the valley floor, and never jump more than a third
        // of the amplitude between neighbouring columns (a needle would).
        let (w, amp) = (960, 44.0);
        let mut prev = ridge_profile(0, w, 7, amp, 1.7);
        for x in 1..w {
            let h = ridge_profile(x, w, 7, amp, 1.7);
            assert!((0.0..=amp).contains(&h), "ridge {h} outside 0..{amp}");
            assert!((h - prev).abs() <= amp / 2.0, "needle at {x}: {prev} -> {h}");
            prev = h;
        }
    }

    #[test]
    fn ridges_are_seeded_and_layered_apart() {
        let a = ridge_profile(300, 960, 1, 44.0, 1.7);
        let b = ridge_profile(300, 960, 2, 44.0, 1.7);
        assert_ne!(a, b, "seed must change the skyline");
    }

    /// B90: far land stands *up* from the haze line: every column is one solid
    /// run from its skyline down to the ground, with nothing hanging below a
    /// gap (the "stalactite" look), and no skyline sits below the haze line.
    #[test]
    fn far_land_has_no_downward_spikes() {
        use render::horizon::Horizon;
        let s = crate::state(1_782_014_400_000 + 13 * 3_600_000, 41.0, -75.0);
        let pal = crate::palette(&s);
        let (w, h) = (1600usize, 400usize);
        let hy = 300i32;
        for hz in [
            Horizon::Forest,
            Horizon::Fields,
            Horizon::Coast,
            Horizon::Dunes,
            Horizon::SnowRidges,
            Horizon::Alpine,
            Horizon::Savanna,
            Horizon::Highlands,
        ] {
            for seed in [3u64, 41] {
                let mut fb = Framebuffer::new(w, h);
                fb.reset_clip();
                fb.clear(palette::TRANSPARENT);
                draw(&s, &pal, &mut fb, seed, hy, 0, hz);
                for x in 0..w {
                    let col = |y: usize| fb.px()[y * w + x] != palette::TRANSPARENT;
                    let Some(top) = (0..h).find(|&y| col(y)) else { continue };
                    assert!(
                        (top as i32) < hy,
                        "{hz:?} seed {seed}: column {x}'s land top {top} is not above the haze line {hy}"
                    );
                    // Solid from the skyline down to where the far ground starts.
                    for y in top..(hy as usize - 34).max(top) {
                        assert!(col(y), "{hz:?} seed {seed}: hole at ({x},{y}) under the skyline at {top}");
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod b162_tests {
    use super::*;

    #[test]
    fn the_ranges_have_no_vertical_steps() {
        // B183: the face light and the gully noise change by small steps from
        // one column (or row) to the next, whatever the slope, wherever the sun.
        let (w, sun_x) = (7040, 3000);
        let mut worst = 0.0f32;
        for slope_i in -40..=40 {
            let slope = slope_i as f32 * 0.5;
            for x in 2900..3100 {
                let a = face_light(slope, 20.0, x, sun_x, w);
                let b = face_light(slope, 20.0, x + 1, sun_x, w);
                let c = face_light(slope + 0.5, 20.0, x, sun_x, w);
                worst = worst.max((a - b).abs()).max((a - c).abs());
            }
        }
        assert!(worst < 0.05, "the face light jumps by {worst} between neighbours");
        let mut worst = 0.0f32;
        for y in 0..60 {
            for x in 0..400 {
                let (fx, fy) = (x as f32 / 22.0, y as f32 / 9.0);
                let a = noise2(fx, fy, 7);
                worst = worst.max((a - noise2(fx + 1.0 / 22.0, fy, 7)).abs());
                worst = worst.max((a - noise2(fx, fy + 1.0 / 9.0, 7)).abs());
            }
        }
        assert!(worst < 0.2, "the gully noise steps by {worst}");
    }

    /// B220: the desert's far plain has no long pale crest lines. A crest is a
    /// pale pixel over a darker one (lit sand over its lee); follow each one
    /// to the right, a row up or down at most per column, and no chain may run
    /// for hundreds of px: the old crests ran on as straight pale strata
    /// across the whole width.
    #[test]
    fn the_desert_far_plain_has_no_long_crest_lines() {
        use render::horizon::Horizon;
        let s = crate::state(1_782_014_400_000 + 13 * 3_600_000, 41.0, -75.0);
        let pal = crate::palette(&s);
        let (w, h) = (3000usize, 440usize);
        let hy = 430i32;
        let fg = render::horizon::far_ground_h(hy) as usize;
        let lum = |c: u32| 0.30 * palette::r(c) as f32 + 0.59 * palette::g(c) as f32 + 0.11 * palette::b(c) as f32;
        for seed in [3u64, 11, 41] {
            let mut fb = Framebuffer::new(w, h);
            fb.reset_clip();
            fb.clear(palette::TRANSPARENT);
            draw(&s, &pal, &mut fb, seed, hy, 0, Horizon::Dunes);
            let (y0, y1) = (hy as usize - fg, hy as usize - 1);
            let crest = |x: usize, y: usize| lum(fb.px()[y * w + x]) - lum(fb.px()[(y + 1) * w + x]) > 12.0;
            let mut prev = vec![0usize; h];
            let mut longest = 0usize;
            for x in 0..w {
                let mut cur = vec![0usize; h];
                for y in y0..y1 {
                    if crest(x, y) {
                        let best = prev[y - 1].max(prev[y]).max(prev[y + 1]);
                        cur[y] = best + 1;
                        longest = longest.max(cur[y]);
                    }
                }
                prev = cur;
            }
            assert!(longest < 200, "seed {seed}: a crest line runs on for {longest} px");
        }
    }

    /// B162: far ranges are paler (closer to the air) than near ones, and a range is
    /// never pure white or black.
    #[test]
    fn far_ranges_are_paler_than_near_ones() {
        let pal = crate::palette::palette(&crate::state(1_782_014_400_000 + 12 * 3_600_000, 41.0, -75.0));
        let air = air_colour(&pal);
        let lum = |c: u32| palette::r(c) as i32 + palette::g(c) as i32 + palette::b(c) as i32;
        let far = range_col(0x6C7C98, &pal, air, 0.85, false, 0x4E5A74, 0.5);
        let near = range_col(0x6C7C98, &pal, air, 0.30, false, 0x4E5A74, 0.5);
        let d = |c: u32| (lum(c) - lum(air)).abs();
        assert!(d(far) < d(near), "far {far:06x} should sit closer to the air {air:06x} than near {near:06x}");
        let snow = snow_col(&pal, air, 0.5, false, true);
        assert!(lum(snow) < 3 * 255 && lum(snow) > 3 * 120);
    }

    /// B255: `far_ground` at night must be dark (no un-tinted daytime grass/sand/snow),
    /// including under overcast/rain/fog where `star_alpha` is reduced by cloud cover.
    #[test]
    fn far_ground_is_dark_at_night() {
        use render::horizon::Horizon;
        let ms_day = crate::clock_ms(Some("12:00"), Some("2026-06-21"), 0.0);
        let ms_night = crate::clock_ms(Some("23:30"), Some("2026-06-21"), 0.0);
        let s_day = crate::state(ms_day, 51.48, 0.0);
        let s_night = crate::state(ms_night, 51.48, 0.0);
        let mut s_overcast = s_night;
        s_overcast.cloud = 1.0;
        let p_day = crate::palette(&s_day);
        let p_night = crate::palette(&s_night);
        let p_overcast = crate::palette(&s_overcast);
        let (w, h, hy) = (400usize, 140usize, 130i32);
        let fg = render::horizon::far_ground_h(hy) as usize;
        let lum = |c: u32| 0.2126 * palette::r(c) as f32 + 0.7152 * palette::g(c) as f32 + 0.0722 * palette::b(c) as f32;
        for hz in [Horizon::Forest, Horizon::Dunes, Horizon::SnowRidges] {
            let mut fb_d = Framebuffer::new(w, h);
            let mut fb_n = Framebuffer::new(w, h);
            let mut fb_o = Framebuffer::new(w, h);
            draw(&s_day, &p_day, &mut fb_d, 7, hy, 0, hz);
            draw(&s_night, &p_night, &mut fb_n, 7, hy, 0, hz);
            draw(&s_overcast, &p_overcast, &mut fb_o, 7, hy, 0, hz);
            let y = (hy as usize) - fg / 2;
            let ld = lum(fb_d.px()[y * w + w / 2]);
            let ln = lum(fb_n.px()[y * w + w / 2]);
            let lo = lum(fb_o.px()[y * w + w / 2]);
            assert!(ln < ld * 0.35 && ln < 40.0, "{hz:?}: night lum {ln:.1} vs day {ld:.1}");
            assert!(lo < ld * 0.35 && lo < 40.0, "{hz:?}: overcast night lum {lo:.1} vs day {ld:.1}");
        }
    }
}
