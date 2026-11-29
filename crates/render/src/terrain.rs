//! Terrain drawing: corner-height tiles as two shaded triangles, cliff faces,
//! water, and the vegetation standing on top.
//!
//! Shading is the whole point of B3/Q1: a 2:1 iso projection cannot show a
//! one-level slope geometrically (it cancels), so slopes are read from the
//! shade of each triangle's normal against a light from the upper left.
//!
//! B32/D54: every surface carries texture at 64-px tile detail — grass tufts,
//! soil grain and pebbles, rock strata, beach ripples, paving joints, asphalt
//! with tyre tracks — and the details (kerbs, markings, manholes, drains,
//! street lamps, crop rows, fences) are drawn at the new scale. The texture
//! lives in [`crate::tex`]: a fill with a per-pixel closure, addressed in tile
//! space so joints and rows line up with the grid.

use map::{Dir, Kind, Prop, Tile, TileMap, TreeKind, TreeSpecies};

use crate::biome::{Ground, GroundTex, Pair};
use crate::framebuffer::Framebuffer;
use crate::iso::{Camera, Pt, level_px};
use crate::palette::{self, Color, pal};
use crate::softground::soft_kind;
use crate::tex;

/// Art detail multiplier (2 at 64-px tiles): hand-tuned pixel sizes from the
/// 32-px art are multiplied by this.
#[inline]
fn dd() -> i32 {
    map::iso_consts::detail()
}

/// B83: the carriageway's own asphalt, a shade darker and cooler than the
/// palette's road grey so a kerb and a pavement read against it.
const CARRIAGEWAY: Color = palette::rgb(0x50, 0x55, 0x5c);
/// The pavement's paving stones (between the asphalt and the old `SIDEWALK`,
/// which is bright enough to read as a painted line along a whole street).
const PAVING: Color = palette::rgb(0xa3, 0xa1, 0x99);
/// The lit top of a kerb stone, and the shadow it throws on the asphalt.
const KERB_TOP: Color = palette::rgb(0xc6, 0xc4, 0xb8);
const KERB_SHADOW: Color = palette::rgb(0x39, 0x3d, 0x43);

/// Light direction in tile space (x, y in tiles, z in half-levels), pointing
/// *toward* the light: from the upper left of the screen.
const LIGHT: [f32; 3] = [-0.82, -0.27, 0.58];

/// The unit vector toward the light (B70: the smooth-ground shading uses the
/// same direction as the per-triangle path).
pub fn light_vector() -> [f32; 3] {
    normalize(LIGHT)
}

/// Corner positions in tile space.
const CORNER_POS: [(f32, f32); 4] = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)];

/// The two triangles of a tile top, as corner index triples.
#[inline]
pub fn triangles(diagonal: u8) -> [(usize, usize, usize); 2] {
    if diagonal == 0 {
        [(0, 1, 2), (0, 2, 3)]
    } else {
        [(0, 1, 3), (1, 2, 3)]
    }
}

fn normalize(v: [f32; 3]) -> [f32; 3] {
    let n = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-6);
    [v[0] / n, v[1] / n, v[2] / n]
}

/// Light value of one triangle: `n · L` in roughly `0.1 ..= 0.85`.
fn triangle_light(c: [u8; 4], tri: (usize, usize, usize)) -> f32 {
    // z in half-levels: one level is a tile step's worth of height.
    let z = |i: usize| c[i] as f32 * 0.5;
    let (i0, i1, i2) = tri;
    let p0 = [CORNER_POS[i0].0, CORNER_POS[i0].1, z(i0)];
    let p1 = [CORNER_POS[i1].0, CORNER_POS[i1].1, z(i1)];
    let p2 = [CORNER_POS[i2].0, CORNER_POS[i2].1, z(i2)];
    let u = [p1[0] - p0[0], p1[1] - p0[1], p1[2] - p0[2]];
    let v = [p2[0] - p0[0], p2[1] - p0[1], p2[2] - p0[2]];
    let mut n = [
        u[1] * v[2] - u[2] * v[1],
        u[2] * v[0] - u[0] * v[2],
        u[0] * v[1] - u[1] * v[0],
    ];
    if n[2] < 0.0 {
        n = [-n[0], -n[1], -n[2]];
    }
    let n = normalize(n);
    let l = normalize(LIGHT);
    n[0] * l[0] + n[1] * l[1] + n[2] * l[2]
}

/// Turn a light value into a ramp index, with a faint height tint and per-tile
/// jitter so large faces do not look like flat paint.
fn shade_index(light: f32, level: u8, jitter: f32) -> usize {
    let tint = (level as f32 / map::MAX_LEVEL as f32 - 0.5) * 0.10;
    palette::ramp_index(light + tint + jitter)
}

// ---------------------------------------------------------------------------
// surface textures (D54)
// ---------------------------------------------------------------------------

/// A small per-tile offset for repeating textures, from the screen pixel (which
/// is unique inside a tile only to within the tile — so it is taken from a
/// coarse 64-px cell, i.e. one tile at 1x).
#[inline]
fn phase_shift(px: i32, py: i32, salt: u32) -> f32 {
    (tex::hash2(px >> 6, py >> 6, salt) - 0.5) * 0.55
}

/// Fine per-pixel grain: two steps either side of the base, deterministic.
#[inline]
fn grain(c: Color, px: i32, py: i32, salt: u32) -> Color {
    let h = tex::hash2(px, py, salt);
    if h < 0.13 {
        palette::shade(c, 0.94)
    } else if h > 0.90 {
        palette::shade(c, 1.05)
    } else {
        c
    }
}

/// Grass: 4-px tall tufts plus fine grain, so a meadow has direction and depth
/// instead of flat paint (the H25 spike's grass blades, at 1×).
#[inline]
fn grass_px(base: Color, px: i32, py: i32) -> Color {
    let tuft = tex::hash2(px, py / 4, 0x51);
    let mut c = base;
    if tuft < 0.20 {
        c = palette::shade(c, 1.07); // a sunlit blade
    } else if tuft > 0.88 {
        c = palette::shade(c, 0.94); // the shade between tufts
    }
    let g = tex::hash2(px, py, 0x52);
    if g > 0.97 {
        c = palette::shade(c, 1.13);
    } else if g < 0.03 {
        c = palette::shade(c, 0.90);
    }
    c
}

/// Snow: a cold sparkle over blue shadow, drifts running with the wind (D66).
#[inline]
fn snow_px(base: Color, px: i32, py: i32) -> Color {
    let drift = tex::hash2(px / 3, py / 6, 0x71);
    let mut c = base;
    if drift > 0.72 {
        c = palette::shade(c, 1.02);
    } else if drift < 0.20 {
        c = palette::shade(c, 0.97);
    }
    let spark = tex::hash2(px, py, 0x72);
    if spark > 0.975 {
        c = palette::rgb(0xff, 0xff, 0xff);
    } else if spark < 0.05 {
        c = palette::shade(c, 0.94);
    }
    c
}

/// Jungle ground: broad wet blades, darker in the shade.
#[inline]
fn lush_px(base: Color, px: i32, py: i32) -> Color {
    let blade = tex::hash2(px, py / 3, 0x73);
    let mut c = base;
    if blade < 0.30 {
        c = palette::shade(c, 1.10);
    } else if blade > 0.80 {
        c = palette::shade(c, 0.90);
    }
    let g = tex::hash2(px, py, 0x74);
    if g > 0.96 {
        c = palette::shade(c, 1.14);
    }
    c
}

/// Bare soil: grain plus a scatter of pebbles and darker clods.
#[inline]
fn soil_px(base: Color, px: i32, py: i32) -> Color {
    let p = tex::hash2(px / 2, py / 2, 0x77);
    let mut c = grain(base, px, py, 0x73);
    if p > 0.94 {
        c = palette::shade(c, 1.16); // pebble
    } else if p < 0.06 {
        c = palette::shade(c, 0.86); // clod
    }
    c
}

/// Gravel: heavier, coarser speckle than soil.
#[inline]
fn gravel_px(base: Color, px: i32, py: i32) -> Color {
    let p = tex::hash2(px / 2, py, 0x79);
    let c = if p > 0.72 {
        palette::shade(base, 1.10)
    } else if p < 0.28 {
        palette::shade(base, 0.90)
    } else {
        base
    };
    grain(c, px, py, 0x7a)
}

/// One octave of bilinear value noise on a `(sx, sy)`-pixel lattice, 0..1. Cheap
/// enough for a per-pixel texture (the 2-octave `fbm` was a third of a rebuild).
#[inline]
fn vnoise(px: i32, py: i32, sx: f32, sy: f32, salt: u32) -> f32 {
    let (x, y) = (px as f32 / sx, py as f32 / sy);
    let (xi, yi) = (x.floor() as i32, y.floor() as i32);
    let (fx, fy) = (x - xi as f32, y - yi as f32);
    let h = |i: i32, j: i32| tex::hash2(i, j, salt);
    let top = h(xi, yi) * (1.0 - fx) + h(xi + 1, yi) * fx;
    let bot = h(xi, yi + 1) * (1.0 - fx) + h(xi + 1, yi + 1) * fx;
    top * (1.0 - fy) + bot * fy
}

/// Rock: strata bands (lines of constant screen row, so a cliff face and a flat
/// top share one bedding) with a wobble, a dark seam between bands, mottled
/// patches and sparse grit.
///
/// B70: the mottling is noise in screen space, not a hash on a 6x4 cell grid.
/// The cell grid read as a wall of bricks across a whole plateau; blotches of
/// two tones with ragged outlines read as weathered stone.
#[inline]
fn rock_px(base: Color, px: i32, py: i32, u: f32, v: f32, seam: Color) -> Color {
    let s = py as f32 / 6.0 + ((u - v) * 4.0).sin() * 0.30;
    let band = s.floor();
    let frac = s - band;
    let mut c = if (band as i32) & 1 == 0 {
        palette::shade(base, 1.03)
    } else {
        palette::shade(base, 0.96)
    };
    if frac < 0.10 {
        c = palette::mix(c, seam, 0.30); // the seam between strata
    }
    // Mottling: wide flat blotches (stretched along the bedding).
    let m = vnoise(px, py, 14.0, 6.0, 0x79);
    if m > 0.62 {
        c = palette::shade(c, 1.06);
    } else if m < 0.36 {
        c = palette::shade(c, 0.94);
    }
    // A few dark cracks (short horizontal runs) and a scatter of grit.
    let crack = tex::hash2(px / 11, py / 5, 0x7b);
    if crack > 0.95 && tex::hash2(px, py, 0x7d) > 0.35 {
        c = palette::mix(c, seam, 0.45);
    }
    let grit = tex::hash2(px, py, 0x7c);
    if grit > 0.93 {
        c = palette::shade(c, 1.10);
    } else if grit < 0.04 {
        c = palette::shade(c, 0.90);
    }
    c
}

/// Beach sand: ripple bands curving across the tile, plus grain.
///
/// B46c: the ripples are laid out in **screen** space, not tile space. A slope
/// that runs along the view diagonal projects each of its triangles to a
/// vertical sliver, and a tile-space texture in that sliver collapses into a
/// vertical smear of stretched colour — that is the "column of smeared colour"
/// that survived three rounds of the biome review. Sampling from the pixel puts
/// the ripples on the frame, where no projection can stretch them.
#[inline]
fn sand_px(base: Color, px: i32, py: i32, _u: f32, _v: f32) -> Color {
    // B89: soft windblown mottling, not the fine diagonal stripes that read as
    // scan lines: two scales of noise lift and dim broad patches a few percent,
    // with the odd pale grain.
    let broad = vnoise(px, py, 46.0, 24.0, 0x8A1);
    let fine = vnoise(px, py, 11.0, 6.0, 0x8A2);
    let m = broad * 0.7 + fine * 0.3;
    let c = if m > 0.58 {
        palette::shade(base, 1.04)
    } else if m < 0.40 {
        palette::shade(base, 0.955)
    } else {
        base
    };
    grain(c, px, py, 0x8b)
}

/// Sidewalk paving: slabs in both tile directions with joints and per-slab tint.
#[inline]
fn paving_px(base: Color, px: i32, py: i32, u: f32, v: f32) -> Color {
    let (nu, nv) = (6.0, 6.0);
    let ju = (u * nu).fract();
    let jv = (v * nv).fract();
    let su = (u * nu).floor() as i32;
    let sv = (v * nv).floor() as i32;
    let slab = tex::hash2(su, sv, 0x91);
    let c = palette::jitter(base, slab, 0.045);
    if ju < 0.09 || jv < 0.09 {
        palette::shade(c, 0.84) // the joint
    } else if ju > 0.93 || jv > 0.93 {
        palette::shade(c, 1.05) // the chamfer
    } else {
        grain(c, px, py, 0x93)
    }
}

/// Asphalt: grain plus the two tyre tracks a used carriageway always shows.
#[inline]
fn asphalt_px(base: Color, px: i32, py: i32, across: f32, tracks: bool) -> Color {
    let mut c = grain(base, px, py, 0x97);
    if tracks {
        // Two darker bands where wheels run; a faint centre sheen between them.
        let d = (across - 0.30).abs().min((across - 0.70).abs());
        if d < 0.075 {
            c = palette::shade(c, 0.93);
        } else if (across - 0.5).abs() < 0.05 {
            c = palette::shade(c, 1.04);
        }
    }
    // Tar patches and cracks: rare, and they read as a real road.
    let p = tex::hash2(px / 3, py / 3, 0x98);
    if p > 0.975 {
        c = palette::shade(c, 0.88);
    }
    c
}

/// B89: what a water tile's pixels are painted from. The sea is banded by
/// *depth* (the distance to the nearest land, one smooth field across tile
/// boundaries) instead of being one flat blue: thin turquoise over the sand,
/// two shallow steps, open water, and deep pockets far out, the steps dithered
/// into each other in a Bayer pattern so they read as hand-placed pixel bands.
#[derive(Clone, Copy)]
struct WaterBake {
    /// Distance to land, in tiles, at the tile's corners (0,0) (1,0) (1,1) (0,1).
    depth: [f32; 4],
    /// Thin shallows, shallows, mid shallows, open water, deep water.
    band: [Color; 5],
    /// How fast the water deepens off the shore (lakes shelve faster).
    scale: f32,
    /// The sea (and its lagoons) rolls with long swells; a pond hardly does.
    swell: f32,
    /// B92: the smooth coast field, where land is within reach of this tile.
    coast: Option<Coast>,
    /// A pond or lake: still water that carries lily pads.
    still: bool,
    /// B171: a river's current (tile-space unit vector, speed 0..1) at the
    /// 3x3 tiles round this one, read bilinearly so the streaks of the water
    /// bend with the channel and never jump at a tile edge. Speed 0 = none.
    flow: Option<[[(f32, f32, f32); 3]; 3]>,
    /// B171: the land's ice (cold biomes): rivers grow a rim of it at the banks.
    ice: Option<[Color; 2]>,
    /// B171: swamp water: murky green over a dark bed.
    murk: bool,
}

/// Distance in tiles from each corner of tile `(x, y)` to the nearest land
/// tile within four tiles (9 when there is none).
fn water_depth(map: &TileMap, x: i32, y: i32) -> [f32; 4] {
    const R: i32 = 4;
    const N: usize = 9;
    let mut land = [[false; N]; N];
    let mut any = false;
    for j in 0..N {
        for i in 0..N {
            let t = map.at(x - R + i as i32, y - R + j as i32);
            let l = !(t.is_water() || t.kind == Kind::Bridge);
            land[j][i] = l;
            any |= l;
        }
    }
    if !any {
        return [9.0; 4];
    }
    let mut out = [9.0f32; 4];
    for (k, (cx, cy)) in [(0i32, 0i32), (1, 0), (1, 1), (0, 1)].into_iter().enumerate() {
        let (qx, qy) = (R + cx, R + cy);
        let mut best = 81.0f32;
        for j in 0..N {
            let dy = ((j as i32 - qy).max(qy - (j as i32 + 1))).max(0) as f32;
            for i in 0..N {
                if !land[j][i] {
                    continue;
                }
                let dx = ((i as i32 - qx).max(qx - (i as i32 + 1))).max(0) as f32;
                let d2 = dx * dx + dy * dy;
                if d2 < best {
                    best = d2;
                }
            }
        }
        out[k] = best.sqrt();
    }
    out
}

/// B92: the smoothed coast. The tile map says land or water per tile, so every
/// shore drawn from it is a staircase of tile edges. A pixel instead asks this
/// field, which is the land mask blurred over a couple of tiles and read
/// bilinearly between tile centres; its 0.5 contour is a smooth curve through
/// the staircase (and stays on the tile edge where the coast is straight).
#[derive(Clone, Copy)]
pub(crate) struct Coast {
    /// The field at the centres of the 3x3 tiles around this one: `f[j][i]` is
    /// tile `(x - 1 + i, y - 1 + j)`.
    f: [[f32; 3]; 3],
    /// A water tile with built or steep land (or a bridge) near it: no beach is
    /// laid into it, the coast keeps its straight edge there.
    hard: bool,
    /// A bridge deck is within a tile: land beside it is left alone.
    bridge: bool,
}

/// How much of the field is the tile itself (the rest is the blur). More blur
/// rounds the coast further but eats one-tile islets.
const COAST_SELF: f32 = 0.66;

/// Land that the coast may reshape: open soft ground at (or one level above)
/// the water (B171, B175 #9: mud/rock/dirt banks and sloping edges take the soft shore pass).
fn soft_low(t: &Tile, wl: u8) -> bool {
    matches!(
        t.kind,
        Kind::Grass
            | Kind::Meadow
            | Kind::Upland
            | Kind::DryGrass
            | Kind::Sand
            | Kind::Dirt
            | Kind::Gravel
            | Kind::Scree
            | Kind::Rock
    ) && (t.max_level() <= wl.saturating_add(2) || (t.min_level() <= wl.saturating_add(1) && t.relief() <= 4))
}

/// The coast field around tile `(x, y)`; `None` when the nine tiles are all
/// land or all water. Also the level of the water seen.
fn coast_of(map: &TileMap, x: i32, y: i32) -> Option<(Coast, u8)> {
    const K: [f32; 7] = [1.0, 6.0, 15.0, 20.0, 15.0, 6.0, 1.0];
    // Cheap first: most tiles have no land/water mix in their 3x3.
    let first = map.at(x - 1, y - 1).is_water() || map.at(x - 1, y - 1).kind == Kind::Bridge;
    let mut mixed = false;
    'scan: for j in -1..=1 {
        for i in -1..=1 {
            let t = map.at(x + i, y + j);
            if (t.is_water() || t.kind == Kind::Bridge) != first {
                mixed = true;
                break 'scan;
            }
        }
    }
    if !mixed {
        return None;
    }
    let mut land = [[0.0f32; 9]; 9];
    let (mut any_land, mut any_water) = (false, false);
    let mut wl: Option<u8> = None;
    let mut bridge = false;
    for j in 0..9 {
        for i in 0..9 {
            let t = map.at(x - 4 + i as i32, y - 4 + j as i32);
            let l = !(t.is_water() || t.kind == Kind::Bridge);
            land[j][i] = if l { 1.0 } else { 0.0 };
            if (3..6).contains(&i) && (3..6).contains(&j) {
                if l {
                    any_land = true;
                } else {
                    any_water = true;
                }
                if t.kind == Kind::Bridge {
                    bridge = true;
                }
                if t.is_water() && wl.is_none() {
                    wl = Some(t.corner[0]);
                }
            }
        }
    }
    if !(any_land && any_water) {
        return None;
    }
    let wl = wl.unwrap_or(1);
    let hard = bridge;
    // A binomial blur over seven tiles ([1 6 15 20 15 6 1] / 64 each way).
    let mut f = [[0.0f32; 3]; 3];
    for b in 0..3 {
        for a in 0..3 {
            let mut g = 0.0;
            for dj in 0..7 {
                for di in 0..7 {
                    g += K[di] * K[dj] * land[b + dj][a + di];
                }
            }
            g /= 4096.0;
            f[b][a] = COAST_SELF * land[b + 3][a + 3] + (1.0 - COAST_SELF) * g;
        }
    }
    Some((Coast { f, hard, bridge }, wl))
}

/// Signed distance to the coast in tile units at tile position `(u, v)`
/// (positive on the land side), warped by a low-frequency noise so no two
/// stretches of coast are alike.
#[inline]
fn coast_s(c: &Coast, u: f32, v: f32, px: i32, py: i32) -> f32 {
    let w = (vnoise(px, py, 44.0, 26.0, 0xC0A5) - 0.5) * 0.30
        + (vnoise(px, py, 13.0, 8.0, 0xC0A6) - 0.5) * 0.10;
    coast_raw(c, u, v) + w
}

/// [`coast_s`] without the warp: the plain smooth curve (for the animation,
/// which only needs a line near the coast).
#[inline]
fn coast_raw(c: &Coast, u: f32, v: f32) -> f32 {
    let (i0, tu) = if u < 0.5 { (0usize, u + 0.5) } else { (1usize, u - 0.5) };
    let (j0, tv) = if v < 0.5 { (0usize, v + 0.5) } else { (1usize, v - 0.5) };
    let top = c.f[j0][i0] * (1.0 - tu) + c.f[j0][i0 + 1] * tu;
    let bot = c.f[j0 + 1][i0] * (1.0 - tu) + c.f[j0 + 1][i0 + 1] * tu;
    let f = top * (1.0 - tv) + bot * tv;
    (f - 0.5) * (1.0 / 0.75)
}

/// The colours and depth of one water tile; `base` is the tile's flat colour
/// (class colour, sky tint, night). `None` for ice, which has its own look.
fn water_bake(map: &TileMap, x: i32, y: i32, base: Color, wl: &WaterLook) -> Option<WaterBake> {
    let kind = map.water_kind(x, y);
    let pair = Pair::of(map);
    let g = pair.at(map, x, y);
    let still = matches!(kind, map::WaterKind::Lake | map::WaterKind::Pond);
    if still && g.ice.is_some() {
        return None;
    }
    let sea = matches!(kind, map::WaterKind::Sea | map::WaterKind::Lagoon);
    let n = wl.night_q as f32 / 16.0;
    // The land's shallows colour, taken through the same night as the sea.
    let shallow = palette::shade(palette::mix(g.shallow, wl.tint, 0.58 * n), 1.0 - 0.40 * n);
    let deep = if sea {
        // A touch of ultramarine so the far water is a *blue*, not a darker cyan.
        let blue = palette::shade(palette::rgb(0x1a, 0x52, 0xa6), 1.0 - 0.32 * n);
        palette::mix(palette::shade(base, 0.975), blue, 0.10)
    } else {
        palette::shade(palette::mix(base, pair.deep(map, x, y), 0.55), 0.84)
    };
    let (k0, k1, k2) = if sea { (0.90, 0.68, 0.30) } else { (0.62, 0.42, 0.18) };
    let mut band = [
        palette::shade(palette::mix(base, shallow, k0), 1.04),
        palette::mix(base, shallow, k1),
        palette::mix(base, shallow, k2),
        base,
        deep,
    ];
    // B171: a river's mid-channel runs darker and bluer than its shallows, so
    // the channel reads as deep with a lighter shelf at each bank.
    if kind == map::WaterKind::River {
        let n16 = 1.0 - 0.32 * n;
        band[3] = palette::shade(band[3], 0.94);
        band[4] = palette::shade(palette::mix(band[4], palette::rgb(0x16, 0x4c, 0x84), 0.40), 0.92 * n16);
    }
    // B171: swamp water is murky green-brown, not sky blue.
    if map.biome == map::Biome::Swamp {
        let murk = palette::rgb(0x4a, 0x5e, 0x3a);
        for (i, c) in band.iter_mut().enumerate() {
            *c = palette::mix(*c, murk, 0.38 + 0.08 * i as f32);
        }
    }
    // Overcast: the water goes grey and a little darker; a rough sea is darker too.
    let grey = (0.42 * wl.cloud).clamp(0.0, 0.5);
    let dark = 1.0 - 0.03 * wl.cloud - 0.10 * (wl.chop - 0.55).max(0.0);
    if grey > 0.01 || dark < 0.999 {
        for c in band.iter_mut() {
            let l = palette::luma(*c);
            *c = palette::shade(palette::mix(*c, palette::rgb(l, l, l), grey), dark);
        }
    }
    let (scale, swell) = match kind {
        map::WaterKind::Sea => (1.0, 1.0),
        map::WaterKind::Lagoon => (0.75, 0.7),
        map::WaterKind::River => (3.3, 0.45),
        map::WaterKind::Lake => (1.7, 0.55),
        map::WaterKind::Pond => (2.2, 0.35),
        _ => (2.0, 0.4),
    };
    Some(WaterBake {
        depth: water_depth(map, x, y),
        band,
        scale,
        swell,
        coast: coast_of(map, x, y).map(|c| c.0).filter(|c| !c.hard),
        still,
        flow: map.river_flow(x, y).map(|_| {
            let mut g = [[(0.0f32, 0.0f32, 0.0f32); 3]; 3];
            for j in 0..3 {
                for i in 0..3 {
                    g[j][i] = map.river_flow(x - 1 + i as i32, y - 1 + j as i32).unwrap_or((0.0, 0.0, 0.0));
                }
            }
            g
        }),
        ice: g.ice,
        murk: map.biome == map::Biome::Swamp,
    })
}

/// One water pixel (B89): depth band by dithered thresholds on the smooth
/// depth field, then a soft swell lighter and darker over it. `u, v` is the
/// position in the tile, `px, py` the screen pixel.
#[inline]
fn water_px(wb: &WaterBake, px: i32, py: i32, u: f32, v: f32) -> Color {
    let d = &wb.depth;
    let top = d[0] * (1.0 - u) + d[1] * u;
    let bot = d[3] * (1.0 - u) + d[2] * u;
    let mut d0 = top * (1.0 - v) + bot * v;
    // B92: near the coast the depth is measured from the smooth coast, not
    // from the land tiles' edges, so the bands follow the curve too.
    if let Some(c) = &wb.coast {
        let dn = (-coast_s(c, u, v, px, py)).max(0.0);
        let m = ((d0 - 0.9) / 0.6).clamp(0.0, 1.0);
        d0 = dn * (1.0 - m) + d0 * m;
    }
    // B171: a river's current at this pixel, bilinear between the tile centres
    // (so the streaks and the depth profile never jump at a tile edge).
    let river: Option<(f32, f32, f32)> = wb.flow.as_ref().map(|g| {
        let (tx, ty) = (u + 0.5, v + 0.5);
        let (i0, j0) = ((tx as usize).min(1), (ty as usize).min(1));
        let (ax, ay) = (tx - i0 as f32, ty - j0 as f32);
        let (mut cx, mut cy, mut sp, mut sw) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        for (di, dj, w) in [(0, 0, (1.0 - ax) * (1.0 - ay)), (1, 0, ax * (1.0 - ay)), (0, 1, (1.0 - ax) * ay), (1, 1, ax * ay)] {
            let f = g[j0 + dj][i0 + di];
            if f.2 > 0.0 {
                cx += f.0 * w;
                cy += f.1 * w;
                sp += f.2 * w;
                sw += w;
            }
        }
        let (cx, cy, sp) = if sw > 1e-3 { (cx / sw, cy / sw, sp / sw) } else { (g[1][1].0, g[1][1].1, g[1][1].2) };
        // Tile space to the 2:1 screen, as a unit vector.
        let (sx, sy) = ((cx - cy) * 2.0, cx + cy);
        let sl = sx.hypot(sy).max(1e-3);
        let (fx, fy) = (sx / sl, sy / sl);
        (fx, fy, sp)
    });
    let mut z = d0 * wb.scale;
    if let Some((_, _, sp)) = river {
        // A river's depth is its cross-channel profile (deepest mid-stream),
        // cut off by the smooth bank where one is near.
        z = ((sp - 0.2) / 0.8 * 3.6).min(3.5);
        if let Some(c) = &wb.coast {
            z = z.min(((-coast_s(c, u, v, px, py)).max(0.0)) * 3.6);
        }
        z += (vnoise(px, py, 26.0, 16.0, 0xD3AB) - 0.5) * 0.35;
    } else if d0 < 5.0 {
        // The coast wanders: no band follows the tile diamonds.
        z += (vnoise(px, py, 26.0, 16.0, 0xD3AB) - 0.5) * 0.6;
    }
    // Far from any land: broad patches of open and deep water, two octaves so
    // their outlines wander instead of tracing one smooth blob.
    let patch = vnoise(px, py, 300.0, 150.0, 0xD4C1) * 0.7 + vnoise(px, py, 110.0, 55.0, 0xD4C2) * 0.3;
    if river.is_none() {
        z = z.min(2.4 + 1.6 * patch);
    }
    let far = if river.is_some() { 0.0 } else { ((d0 - 1.5) / 2.5).clamp(0.0, 1.0) };
    let bay = bayer4(px, py) - 0.5;
    const T: [f32; 4] = [0.42, 1.3, 2.4, 3.7];
    let mut i = 0usize;
    for (n, t) in T.into_iter().enumerate() {
        // The far steps dither over a wider band, so a deep patch fades in.
        let w = if n >= 2 { 0.22 + 0.55 * far } else { 0.22 };
        if z > t + bay * w {
            i += 1;
        }
    }
    let mut c = wb.band[i];
    // B171: the river's bed shows through the shallows (pebbles and sand
    // flecks), and a cold river grows a rim of ice at its banks.
    if let Some((fx, fy, sp)) = river {
        // Mid-channel the water deepens in four dithered steps to the deep
        // blue, a soft gradient, not a band with a diamond outline.
        let tdeep = ((sp - 0.45) / 0.55).clamp(0.0, 1.0);
        let lvl = ((tdeep * 3.0 + (bay + 0.5) * 0.99) as i32).clamp(0, 3);
        if lvl > 0 {
            c = palette::mix(c, wb.band[4], lvl as f32 / 3.0 * 0.85);
        }
        if i <= 1 && tex::hash2(px.div_euclid(2), py.div_euclid(2), 0x5B) > 0.90 - 0.06 * (1 - i) as f32 {
            let stone = if tex::hash2(px.div_euclid(2), py.div_euclid(2), 0x5C) > 0.5 {
                palette::rgb(0x9c, 0x94, 0x80)
            } else {
                palette::rgb(0x6a, 0x66, 0x5a)
            };
            c = palette::mix(c, stone, 0.42);
        }
        if let Some(ice) = wb.ice {
            // A thin, clean rim of shore ice that follows the smooth bank:
            // solid for a hand's width, a pale lip, then a dithered fringe.
            let dn = match &wb.coast {
                Some(cst) => (-coast_s(cst, u, v, px, py)).max(0.0),
                None => d0,
            };
            if dn < 0.10 {
                c = ice[0];
            } else if dn < 0.135 {
                c = palette::shade(ice[0], 1.06);
            } else if dn < 0.20 && bay + 0.5 < (0.20 - dn) / 0.065 {
                c = palette::mix(c, ice[0], 0.6);
            }
        }
        // Long soft streaks lying along the current (never a dashed line).
        let a = (px as f32 * fx + py as f32 * fy) as i32;
        let cr = (py as f32 * fx - px as f32 * fy) as i32;
        let n1 = vnoise(a, cr, 56.0, 6.0, 0xF1) * 0.6 + vnoise(a, cr, 26.0, 4.0, 0xF2) * 0.4;
        let gain = 0.35 + 0.65 * sp;
        if n1 > 0.60 + 0.12 * bay {
            c = palette::shade(c, 1.0 + 0.075 * gain);
        } else if n1 < 0.34 + 0.12 * bay {
            c = palette::shade(c, 1.0 - 0.06 * gain);
        }
    }
    // B92: a pond or lake has a darker, muddier rim where the bank shelves, and
    // lily pads on its edge water (small green ellipses, the odd pink bloom).
    let mut c = c;
    let mut padded = false;
    if wb.swell < 0.6 {
        if d0 < 0.15 {
            c = palette::mix(palette::shade(c, 0.84), palette::rgb(0x3a, 0x5a, 0x40), 0.18);
        }
        if wb.still && d0 > 0.14 && d0 < 1.1 {
            let (cx, cy) = (px.div_euclid(12), py.div_euclid(7));
            if tex::hash2(cx, cy, 0x1A1) < 0.16 {
                let ox = cx * 12 + 3 + (tex::hash2(cx, cy, 0x1A2) * 6.0) as i32;
                let oy = cy * 7 + 2 + (tex::hash2(cx, cy, 0x1A3) * 3.0) as i32;
                let (dx, dy) = ((px - ox) as f32, (py - oy) as f32);
                if dx * dx / 20.0 + dy * dy / 5.0 < 1.0 {
                    let bloom = tex::hash2(cx, cy, 0x1A4) > 0.82 && dx.abs() < 1.5 && dy.abs() < 1.0;
                    c = if bloom {
                        palette::rgb(0xf0, 0xa8, 0xc4)
                    } else if dx > 0.0 && dy.abs() < 0.8 {
                        palette::shade(c, 0.9) // the notch in the pad
                    } else {
                        palette::mix(palette::rgb(0x44, 0x92, 0x3c), c, 0.12 + 0.18 * (bay + 0.5))
                    };
                    padded = true;
                }
            }
        }
    }
    let _ = padded;
    // A faint broad swell: lens-shaped lighter and darker areas, dithered.
    let a = px as f32 / 64.0 + py as f32 / 32.0;
    let b = py as f32 / 32.0 - px as f32 / 64.0;
    let w1 = vnoise(px, py, 170.0, 85.0, 0xD5);
    let w2 = vnoise(px, py, 120.0, 60.0, 0xD6);
    let sw = (std::f32::consts::TAU * (0.5 * a + 2.4 * w1)).sin()
        * (std::f32::consts::TAU * (0.16 * b + 1.6 * w2)).sin();
    let mut c = c;
    if wb.flow.is_some() {
        // The river's lighting is the flow streaks above, not a swell.
    } else if sw > 0.45 + 0.4 * bay {
        c = palette::shade(c, 1.0 + 0.03 * wb.swell);
    } else if sw < -0.55 + 0.4 * bay {
        c = palette::shade(c, 1.0 - 0.03 * wb.swell);
    }
    let mut gust = 0.0f32;
    // B92: the open sea rolls in long diagonal swell bands (darker troughs,
    // paler backs) and is combed by wind into horizontal cat's-paw streaks, so
    // a wide stretch of sea far from any land is never one flat blue. The
    // gusty patches (`gust`) are covered in wave marks, the calm ones bare.
    if wb.swell > 0.6 && far > 0.0 {
        let ra = (px as f32 * 0.45 + py as f32 * 0.9) as i32;
        let rb = (py as f32 * 0.45 - px as f32 * 0.9) as i32;
        let band = vnoise(ra, rb, 80.0, 300.0, 0xE1);
        let tb = (band - 0.5) * (0.5 + 0.5 * far);
        if tb > 0.10 + 0.20 * bay {
            c = palette::shade(c, 1.035);
        } else if tb < -0.10 + 0.20 * bay {
            c = palette::shade(c, 0.955);
        }
        gust = far * vnoise(px, py, 300.0, 120.0, 0xE5);
    }
    // Wave marks: short flat dashes laid in staggered rows (a brick pattern
    // whose bricks mostly stay empty, with their own length, height and
    // brightness), a lighter line over a darker one under it.
    let row = py.div_euclid(12);
    let off = (tex::hash2(row, 0, 0xD7) * 46.0) as i32;
    let cx = (px + off).div_euclid(46);
    // B171: a lake or pond has no rows of dashes: wind ripples are soft
    // lens-shaped patches of lighter and darker water, dithered.
    if wb.swell <= 0.6 && wb.flow.is_none() {
        let r = vnoise(px, py, 22.0, 7.0, 0xE7) * 0.65 + vnoise(px, py, 11.0, 4.0, 0xE8) * 0.35;
        if r > 0.70 + 0.12 * bay {
            c = palette::shade(c, 1.0 + 0.07 * wb.swell);
        } else if r < 0.27 + 0.12 * bay {
            c = palette::shade(c, 1.0 - 0.05 * wb.swell);
        }
    }
    if wb.swell > 0.6 && tex::hash2(cx, row, 0xD8) < 0.30 * wb.swell + 0.40 * (gust - 0.52).max(0.0) * 3.0 {
        let w = 6 + (tex::hash2(cx, row, 0xD9) * 10.0) as i32;
        let x0 = cx * 46 - off + (tex::hash2(cx, row, 0xDA) * (46 - w) as f32) as i32;
        let y0 = row * 12 + 1 + (tex::hash2(cx, row, 0xDB) * 8.0) as i32;
        let (lx, ly) = (px - x0, py - y0);
        if lx >= 0 && lx < w {
            let tone = tex::hash2(cx, row, 0xDC);
            if ly == 0 || (ly == 1 && lx >= 2 && lx < w - 2) {
                c = palette::shade(c, 1.07 + 0.06 * tone);
            } else if ly == 2 && lx >= 4 && lx < w - 1 {
                c = palette::shade(c, 0.93);
            }
        }
    }
    c
}

/// The pre-B89 water pixel: slow swell bands in tile space (ice-free water
/// without a bake; only ice-less callers outside the tile painter use it).
#[inline]
fn water_px_flat(base: Color, px: i32, py: i32, u: f32, v: f32) -> Color {
    let s = (u + v) * 5.0 + ((u - v) * 4.0).sin() * 0.5;
    let frac = s - s.floor();
    let c = if frac < 0.35 {
        palette::shade(base, 1.05)
    } else if frac > 0.85 {
        palette::shade(base, 0.96)
    } else {
        base
    };
    // A few static glints; the animation adds the moving ones.
    if tex::hash2(px, py, 0xa1) > 0.985 {
        palette::mix(c, pal::RAPIDS, 0.45)
    } else {
        c
    }
}

/// Base colour of a tile top triangle, before texture.
fn top_colour_raw(
    map: &TileMap,
    x: i32,
    y: i32,
    t: &Tile,
    tri: (usize, usize, usize),
    water: &WaterLook,
    g: &Pair,
) -> Color {
    // Two scales of noise: 3x3-tile patches plus per-tile grain, so a flat
    // meadow still has texture.
    let jitter = (map.patch_noise(x, y) - 0.5) * 0.16 + (map.tile_hash(x, y) - 0.5) * 0.05;
    match t.kind {
        Kind::Water => water_colour(map.water_kind(x, y), water, map, x, y, map.tile_hash(x, y)),
        // B83: dark asphalt, and only a little per-tile tone (a strong per-tile
        // jitter drew the tile grid).
        Kind::Road | Kind::Paved => palette::jitter(CARRIAGEWAY, map.tile_hash(x, y), 0.025),
        Kind::Sidewalk => palette::jitter(pal::SIDEWALK[0], map.tile_hash(x, y), 0.05),
        Kind::Dirt => palette::jitter(pal::DIRT[3], map.tile_hash(x, y), 0.08),
        Kind::Gravel => palette::jitter(pal::GRAVEL, map.tile_hash(x, y), 0.07),
        Kind::Field => palette::jitter(pal::DIRT[5], map.tile_hash(x, y), 0.05),
        Kind::Bridge => pal::BRIDGE_DECK,
        kind => {
            let light = triangle_light(t.corner, tri);
            let level = t.max_level();
            // D66: the land's own ramp, mixed with the neighbour's at the edge.
            g.ground(map, x, y, kind, shade_index(light, level, jitter))
        }
    }
}

/// Which per-pixel edge treatments a tile needs (B58b): computed once per tile,
/// so a meadow in the middle of a field pays nothing for the shoreline and scree
/// passes. The first cut ran both on every pixel of the frame and tripled the
/// static rebuild.
#[derive(Clone, Copy, Default)]
struct Edges {
    /// This tile meets water: a shore band (either side of the boundary).
    shore: bool,
    /// This tile meets a different natural ground (B70: any two, not only hard
    /// against soft).
    material: bool,
    /// The tile's colour jitter, worked out once for the edge bands (it was
    /// recomputed, with a 2-octave noise, for every pixel of an edge tile).
    jitter: f32,
    /// For the ground border: the other natural ground across each edge
    /// (-x, +x, -y, +y), if it differs from this tile's.
    other: [Option<Kind>; 4],
    /// B89: a water tile's depth bands (None for land and for ice). B92: a soft
    /// shore tile carries the bands of the water beside it, for the part of it
    /// the smooth coast turns back into water.
    wb: Option<WaterBake>,
    /// B92: the smooth coast field, for water tiles and soft low land tiles
    /// within a tile of the other.
    coast: Option<Coast>,
}

impl Edges {
    fn of(map: &TileMap, x: i32, y: i32, t: &Tile) -> Edges {
        let water = t.is_water();
        let mut e = Edges::default();
        if let Some((c, wl)) = coast_of(map, x, y) {
            if water || (soft_low(t, wl) && !c.bridge) {
                e.shore = true;
                e.coast = Some(c);
            }
        }
        for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            let n = map.at(x + dx, y + dy);
            if n.is_water() || n.kind == t.kind {
                continue;
            }
            // B70: any two different natural grounds dither at their border.
            if blends(t.kind) && blends(n.kind) {
                e.material = true;
                let slot = match (dx, dy) {
                    (-1, 0) => 0,
                    (1, 0) => 1,
                    (0, -1) => 2,
                    _ => 3,
                };
                e.other[slot] = Some(n.kind);
            }
        }
        if e.shore || e.material {
            e.jitter = (map.patch_noise(x, y) - 0.5) * 0.16 + (map.tile_hash(x, y) - 0.5) * 0.05;
        }
        e
    }
}

/// Distance, in tile units, from a tile pixel to the nearest edge whose
/// neighbour satisfies `wanted_water` — the raw material for an organic shore
/// (B58b item 2). `None` when no edge of this tile faces such a neighbour.
fn edge_dist(
    map: &TileMap,
    x: i32,
    y: i32,
    u: f32,
    v: f32,
    wanted_water: bool,
) -> Option<f32> {
    let mut best = f32::MAX;
    for (dx, dy, d) in [
        (-1, 0, u),
        (1, 0, 1.0 - u),
        (0, -1, v),
        (0, 1, 1.0 - v),
    ] {
        if map.at(x + dx, y + dy).is_water() == wanted_water {
            best = best.min(d);
        }
    }
    if best == f32::MAX {
        None
    } else {
        Some(best)
    }
}

/// A shared, global warp field for every tile boundary (shore sand, scree
/// aprons). It is a function of the screen pixel, so the two tiles either side
/// of a boundary sample the *same* value and their edges line up exactly
/// instead of each stepping along its own diamond.
#[inline]
fn warp_noise(px: i32, py: i32, salt: u32) -> f32 {
    // Value noise at two scales, bilinearly smoothed. `fbm` here cost a
    // third of the static rebuild: this runs per *pixel* along every shore.
    // Two octaves: a broad wander over several tiles (what stops a shore
    // following the tile grid) and a fine ripple along it.
    let sample = |sx: f32, sy: f32| {
        let (xi, yi) = (sx.floor() as i32, sy.floor() as i32);
        let (fx, fy) = (sx - xi as f32, sy - yi as f32);
        let s = |i: i32, j: i32| tex::hash2(i, j, salt);
        let top = s(xi, yi) * (1.0 - fx) + s(xi + 1, yi) * fx;
        let bot = s(xi, yi + 1) * (1.0 - fx) + s(xi + 1, yi + 1) * fx;
        top * (1.0 - fy) + bot * fy
    };
    let broad = sample(px as f32 / 34.0, py as f32 / 22.0);
    let fine = sample(px as f32 / 9.0, py as f32 / 6.0);
    (broad * 0.65 + fine * 0.35).clamp(0.0, 1.0)
}

/// The shore band of a water tile, or of the land tile beside it (B58b item 2).
///
/// A real shore is a continuous sand/pebble strip that wanders across the tile
/// boundary; drawn per tile it came out as two staircases with a hard edge
/// between them. Both sides now measure the distance to the *shared* boundary
/// and warp it with [`warp_noise`], so the band straddles the edge and both
/// tiles agree on where it is. `None` means "not shore: draw the tile itself".
#[allow(clippy::too_many_arguments)]
fn shore_px(
    map: &TileMap,
    x: i32,
    y: i32,
    t: &Tile,
    u: f32,
    v: f32,
    px: i32,
    py: i32,
    sand: Color,
    bank: Color,
    reed: Color,
    wb: Option<&WaterBake>,
    coast: &Coast,
) -> Option<Color> {
    let water = t.is_water();
    // B92: one signed distance to the smooth coast, shared by the water tile
    // and the land tile either side of it (positive on the land side). The
    // pixel's own tile no longer decides which side it is on: the coast cuts
    // across tiles, so a land tile can hold water and a water tile a beach.
    let mut s = coast_s(coast, u, v, px, py);
    if water && coast.hard {
        // Built or steep land (or a bridge) beside this water: the coast keeps
        // the tile's straight edge, no beach is laid into the water.
        // B171: a quay or bridge abutment is straight as in life, with no
        // foam line drawn along it: the plain water meets the wall.
        return None;
    }
    if s < 0.0 {
        let Some(wb) = wb else {
            return None;
        };
        let rw = -s;
        // Thin water over the sand, a 2-3 px foam line with a soft, broken
        // outer fringe (the lapping surf is drawn over it by the overlay).
        let foam_c = palette::mix(wb.band[0], palette::rgb(0xf6, 0xfc, 0xff), 0.46 + 0.42 * wb.swell);
        let wob = (vnoise(px, py, 15.0, 9.0, 0xF0A1) - 0.5) * 0.05;
        let inner = 0.035 + wob * 0.5;
        let edge = 0.115 + wob;
        let h = tex::hash2(px / 2, py / 2, 0xF0A2);
        if rw < inner {
            return Some(palette::mix(sand, wb.band[0], 0.62));
        }
        if rw < edge {
            let f = (rw - inner) / (edge - inner);
            return Some(if h < 0.97 - 0.30 * f { foam_c } else { wb.band[0] });
        }
        if rw < edge + 0.09 {
            let f = (rw - edge) / 0.09;
            if h < 0.50 * (1.0 - f) * (1.0 - f) {
                return Some(palette::mix(wb.band[0], foam_c, 0.65));
            }
        }
        return if water { None } else { Some(water_px(wb, px, py, u, v)) };
    }
    // The land side: wet sand right at the water, dry sand behind it.
    let r = s;
    let (wet, dry) = (0.060, 0.135);
    if r < wet {
        // A darker, wet strip where the two meet, so the edge still reads as an
        // edge without being a drawn line (B99d: it takes the water's colour for
        // most of its own and breaks up, so no step is a ruled edge).
        let h = tex::hash2(px / 2, py / 3, 0x5EEF);
        if h < 0.18 && !water {
            return None;
        }
        return Some(palette::mix(bank, sand, 0.34 + 0.10 * h));
    }
    if r < dry {
        let f = (r - wet) / (dry - wet);
        return Some(palette::mix(palette::mix(sand, bank, 0.30), sand, f));
    }
    // The outer edge: dithered, with tufts of reed/grass where the ground is
    // soft, so nothing ends in a ruled line.
    let outer = dry + 0.09;
    if r < outer {
        let f = (r - dry) / (outer - dry);
        let h = tex::hash2(px / 2, py / 3, 0x5EEE);
        // Reeds stand in the inner half of the fringe, on still water only.
        if h > 0.62 && f < 0.55 && !matches!(map.water_kind(x, y), map::WaterKind::Sea) {
            return Some(palette::mix(sand, reed, 0.50));
        }
        return if h < f * 0.85 && !water { None } else { Some(sand) };
    }
    if water {
        Some(sand)
    } else {
        None
    }
}

/// The natural ground kinds whose borders dither into each other (B70).
#[inline]
fn blends(k: Kind) -> bool {
    matches!(
        k,
        Kind::Grass
            | Kind::Meadow
            | Kind::Upland
            | Kind::DryGrass
            | Kind::Sand
            | Kind::Scree
            | Kind::Rock
            | Kind::Gravel
    )
}

/// B138d round 5: where two lands meet, the ground colour is chosen per pixel,
/// not per tile. The tongue field the trees use (`TileMap::tongue_at`) is
/// interpolated across the tile, wandered by noise and thresholded with a
/// dither a few pixels wide, so the snow ends where snow ends and the edge is
/// no staircase of tile diamonds. The same for every pair of lands.
struct Seam {
    t: [[f32; 3]; 3],
    land_y: i32,
}

impl Seam {
    fn of(map: &TileMap, g: &Pair, x: i32, y: i32, land_y: i32) -> Option<Seam> {
        g.near?;
        let mut t = [[0.0f32; 3]; 3];
        let (mut lo, mut hi) = (false, false);
        for dy in 0..3 {
            for dx in 0..3 {
                let v = map.tongue_at(x + dx as i32 - 1, y + dy as i32 - 1);
                t[dx][dy] = v;
                lo |= v < 0.0;
                hi |= v >= 0.0;
            }
        }
        // All one side: the tile is plain host or plain neighbour ground.
        if lo && hi {
            return Some(Seam { t, land_y });
        }
        // The back rows of the map dissolve into the far plain, which is the
        // host land's colour: a tongue there would be sampled into the haze as
        // a pale mist. Near the horizon every tile counts as host ground.
        if hi && land_y > 0 {
            return Some(Seam { t, land_y });
        }
        None
    }

    /// 0 = host colour, 1 = neighbour colour, for the pixel at tile position (u, v).
    fn side(&self, px: i32, py: i32, u: f32, v: f32) -> usize {
        // B138d r5: the neighbour's ground retreats over the last ~150 rows
        // before the horizon (the haze band), so the back rows match the plain.
        let back = (1.0 - (py - self.land_y) as f32 / 150.0).clamp(0.0, 1.0);
        let (fx, fy) = (u - 0.5, v - 0.5);
        let (sx, sy) = (if fx >= 0.0 { 2 } else { 0 }, if fy >= 0.0 { 2 } else { 0 });
        let (a, b) = (fx.abs(), fy.abs());
        let t = &self.t;
        let tv = (1.0 - a) * (1.0 - b) * t[1][1]
            + a * (1.0 - b) * t[sx][1]
            + (1.0 - a) * b * t[1][sy]
            + a * b * t[sx][sy];
        let lump = (vnoise(px, py, 110.0, 40.0, 0x7B33) - 0.5) * 1.4 + (vnoise(px, py, 30.0, 14.0, 0x7B34) - 0.5) * 0.5;
        let tv = tv - 1.2 * back + lump * back.sqrt();
        let grad = ((t[sx][1] - t[1][1]).abs() + (t[1][sy] - t[1][1]).abs()).clamp(0.08, 0.5);
        // The contour wanders by up to a third of a tile, then the edge itself
        // is dithered over about a tenth of a tile (a few pixels).
        let wander = (vnoise(px, py, 24.0, 14.0, 0x7B31) - 0.5) * 0.70;
        let cov = (0.5 + (tv + wander * grad) / (grad * 0.10)).clamp(0.0, 1.0);
        if tex::hash2(px, py, 0x7B32) < cov { 1 } else { 0 }
    }
}

/// A soft material edge (B58b item 6, widened by B70): two different grounds
/// (scree against sand, meadow against dry grass, a rock hillside against
/// anything) never meet in a stair-stepped tile boundary: both sides dither into
/// each other over a band a third of a tile each way, warped by the same field
/// the shores use, so a patch of one ground runs into the next in a ragged drift
/// instead of being cut out along the tile diamonds. `colour` gives the ramp
/// colour of another kind at this pixel's shade.
#[allow(clippy::too_many_arguments)]
fn material_edge_px(
    nb: &[Option<Kind>; 4],
    u: f32,
    v: f32,
    px: i32,
    py: i32,
    colour: &dyn Fn(Kind) -> Color,
) -> Option<Color> {
    // The nearest edge whose neighbour is another ground.
    let mut best = f32::MAX;
    let mut other = Kind::Grass;
    for (k, d) in nb.iter().zip([u, 1.0 - u, v, 1.0 - v]) {
        if let Some(k) = *k {
            if d < best {
                best = d;
                other = k;
            }
        }
    }
    if best > 0.55 {
        return None;
    }
    // One octave of value noise (a ground border runs for tiles; the 2-px dither
    // supplies the fine ragged edge), a quarter the cost of `warp_noise`.
    let w = (vnoise(px, py, 26.0, 16.0, 0x5C12) - 0.5) * 0.60;
    let r = best + w;
    // B138: the two grounds meet along a *line* that wanders, not through each
    // other. This used to paint the neighbour's material over most of a third of
    // a tile in a 2-px salt-and-pepper hash, which on a hillside of grass against
    // scree read as a grey-green smear lying on the ground (the ground "beside
    // the car parks" review saw). Now the warp field decides *which side* of the
    // border a pixel is on, the neighbour owns everything past it, and only the
    // boundary itself is broken up — one pixel of grain, as every other edge in
    // this renderer.
    if r > 0.52 {
        return None;
    }
    let cov = ((0.30 - r) / 0.06).clamp(0.0, 1.0);
    if cov <= 0.0 {
        return None;
    }
    let h = tex::hash2(px, py, 0x5C13);
    if h < cov {
        Some(colour(other))
    } else {
        None
    }
}

/// Smooth deterministic puddle factor 0..1 on wet streets and pavements (B189).
#[inline]
pub fn puddle_factor(px: i32, py: i32) -> f32 {
    let v = map::rng::value_noise(px as f32 / 26.0, py as f32 / 13.0, 0x70D0_41CE);
    ((v - 0.64) / 0.18).clamp(0.0, 1.0)
}

#[inline]
fn wet_puddle(c: Color, px: i32, py: i32, wx: &WeatherLook) -> Color {
    if wx.wet <= 0.25 || wx.snow_cover >= 0.25 || wx.glaze >= 0.25 {
        return c;
    }
    let w = ((wx.wet - 0.25) / 0.75).clamp(0.0, 1.0);
    let p = puddle_factor(px, py) * w;
    if p <= 0.01 {
        return c;
    }
    palette::mix(c, palette::rgb(0x46, 0x58, 0x6e), 0.42 * p)
}

/// Texture for one tile-top pixel: `base` is the shaded material colour, `u, v`
/// the position inside the tile (0..1), `px, py` the screen pixel.
#[allow(clippy::too_many_arguments)]
fn top_texture(
    map: &TileMap,
    x: i32,
    y: i32,
    t: &Tile,
    base: Color,
    px: i32,
    py: i32,
    u: f32,
    v: f32,
    field: Option<&crate::farmland::FieldTile>,
    look: &Ground,
    wx: &WeatherLook,
    season: &SeasonLook,
    light: f32,
    edges: Edges,
) -> Color {
    let tex = look.tex;
    let pair = Pair::of(map);
    // D66/B99d: the *land* blends at the edge, the season does not. A
    // neighbour's tongue inside a snow world is under the same snow — without
    // this a tundra with a sand neighbour carried a bare, desert-coloured patch
    // in the middle of the snow.
    let neighbour_snow =
        matches!(pair.host.tex, GroundTex::Snow) && !matches!(tex, GroundTex::Snow);
    let snow_c = palette::rgb(0xF2, 0xF7, 0xFB);

    // --- B58b item 2: one organic shoreline, shared by both tiles ---------
    if edges.shore && edges.coast.is_some() {
        let jitter = edges.jitter;
        let idx = shade_index(light, t.max_level(), jitter).min(6);
        let mut sand = pair.ground(map, x, y, Kind::Sand, idx.min(5));
        if let Some(ice) = look.ice {
            // A frozen land's beach is snow-covered gravel, not dune sand.
            sand = palette::mix(sand, ice[0], 0.60);
        } else if matches!(tex, GroundTex::Snow) || neighbour_snow {
            sand = palette::mix(sand, snow_c, 0.55);
        }
        if let Some(c) = shore_px(
            map,
            x,
            y,
            t,
            u,
            v,
            px,
            py,
            sand,
            pair.bank(map, x, y),
            look.bush[0],
            edges.wb.as_ref(),
            edges.coast.as_ref().unwrap(),
        ) {
            return grain(c, px, py, 0x5EE0);
        }
    }
    // --- B58b item 6: scree and gravel end in a dithered apron ------------
    if edges.material {
        let jitter = edges.jitter;
        let idx = shade_index(light, t.max_level(), jitter);
        let snow = matches!(tex, GroundTex::Snow);
        let colour = |k: Kind| {
            let mut c = pair.ground(map, x, y, k, idx.min(5));
            // A snow world's borders are snow on both sides of the edge (see
            // `neighbour_snow`): the apron never shows bare sand.
            if (snow || neighbour_snow)
                && matches!(
                    k,
                    Kind::Grass | Kind::Meadow | Kind::Upland | Kind::DryGrass | Kind::Sand
                )
            {
                c = palette::mix(snow_c, c, 0.30);
            }
            // B153a round 3: the blended edge must pass through seasonise,
            // weather_ground and weatherise just like the tile's own base,
            // otherwise a snowfield leaks a speckled green dither band along
            // every natural ground boundary.
            let kt = Tile { kind: k, ..*t };
            weatherise(
                weather_ground(seasonise(c, &kt, season, look.season), &kt, wx, x, y, map),
                &kt,
                wx,
                x,
                y,
            )
        };
        if let Some(c) = material_edge_px(&edges.other, u, v, px, py, &colour) {
            return grain(c, px, py, 0x5C14);
        }
    }

    // A wall: bedding planes, banded by how far the tile steps.
    if t.relief() >= 3 && !t.kind.is_rocky() {
        // Bands on the *screen row*, not on the tile coordinate: on a steep
        // quad v runs down the slope, which drew vertical stripes where the
        // review asked for horizontal bedding planes.
        let pitch = (9.0 - t.relief() as f32 * 0.8).clamp(3.0, 9.0);
        let s = py as f32 / pitch + (u * 4.0).sin() * 0.18;
        let band = s.floor();
        let frac = s - band;
        let seam = if t.kind == Kind::Sand { palette::shade(base, 0.82) } else { look.earth[1] };
        let mut c = palette::shade(base, 1.0 + ((band as i32) & 1) as f32 * 0.06);
        if frac < 0.18 {
            c = palette::mix(c, seam, 0.45);
        }
        return grain(c, px, py, 0x8c);
    }
    // A snow world's neighbour blend is snow-covered whatever its material is
    // (see `neighbour_snow`): only the ground's warmth and its species show
    // through. Paved and wet surfaces keep their own art.
    if neighbour_snow
        && !matches!(t.kind, Kind::Water | Kind::Road | Kind::Paved | Kind::Sidewalk)
    {
        return snow_px(palette::mix(snow_c, base, 0.12), px, py);
    }
    match t.kind {
        // D66: the land's ground texture, not the material's name — a desert
        // "dry grass" tile is sand with a little scrub on it, and a tundra
        // meadow is snow.
        // B46e: an alpine land's high ground is snow whatever its grass is.
        Kind::Upland if look.biome == map::Biome::Alpine => snow_px(base, px, py),
        Kind::Grass | Kind::Meadow | Kind::Upland | Kind::DryGrass if field.is_some() => {
            // B80: pasture, orchard and vineyard ground.
            let f = field.unwrap();
            let g = match tex {
                GroundTex::Snow => snow_px(base, px, py),
                GroundTex::Lush => lush_px(base, px, py),
                GroundTex::Sand => sand_px(base, px, py, u, v),
                _ => grass_px(base, px, py),
            };
            crate::farmland::field_px(f, g, px, py, x as f32 + u, y as f32 + v)
        }
        Kind::Grass | Kind::Meadow | Kind::Upland | Kind::DryGrass => match tex {
            GroundTex::Snow => snow_px(base, px, py),
            GroundTex::Lush => lush_px(base, px, py),
            GroundTex::Sand => sand_px(base, px, py, u, v),
            _ => grass_px(base, px, py),
        },
        Kind::Rock | Kind::Scree => {
            let c = rock_px(base, px, py, u, v, look.earth[1]);
            // D66/B46b: a snow land's bare rock keeps snow in its hollows, so a
            // crag reads as rock in snow and not as a grey plate.
            if let Some(ice) = look.ice {
                // Snow in the hollows, at *patch* scale: a per-2-px speckle read
                // as television static on a whole mountainside (B46c).
                // Two scales: a broad drift and a ragged edge, so the snow lies
                // in banks rather than in a dither.
                let broad = map::rng::fbm(px as f32 / 16.0, py as f32 / 10.0, 0x3F, 2);
                let edge = tex::hash2(px / 4, py / 4, 0x3E);
                if broad > 0.56 {
                    let t = ((broad - 0.56) / 0.44).min(1.0);
                    let jitter = (edge - 0.5) * 0.14;
                    palette::mix(c, ice[0], (0.10 + 0.36 * t + jitter).clamp(0.0, 0.8))
                } else {
                    c
                }
            } else {
                c
            }
        }
        Kind::Sand => sand_px(base, px, py, u, v),
        Kind::Dirt => soil_px(base, px, py),
        Kind::Gravel => gravel_px(base, px, py),
        Kind::Sidewalk => wet_puddle(paving_px(base, px, py, u, v), px, py, wx),
        Kind::Road | Kind::Paved => {
            // Tyre tracks only on a through lane, never across a junction.
            let along_x = map.at(x - 1, y).kind.is_lane() && map.at(x + 1, y).kind.is_lane();
            let along_y = map.at(x, y - 1).kind.is_lane() && map.at(x, y + 1).kind.is_lane();
            let across = if along_y && !along_x { u } else { v };
            wet_puddle(asphalt_px(base, px, py, across, along_x != along_y), px, py, wx)
        }
        Kind::Field => match field {
            Some(f) => crate::farmland::field_px(f, base, px, py, x as f32 + u, y as f32 + v),
            None => base,
        },
        Kind::Water if edges.wb.is_some() => water_px(edges.wb.as_ref().unwrap(), px, py, u, v),
        Kind::Water => {
            let mut c = water_px_flat(base, px, py, u, v);
            // B58b item 2: the shallows are a smooth band along the warped
            // shore — water lit from the bed — instead of a per-tile tone that
            // stepped at the tile grid.
            if edges.shore {
                let d = edge_dist(map, x, y, u, v, false).unwrap_or(1.0);
                let w = (warp_noise(px, py, 0x5EED) - 0.5) * 0.42;
                let r = d + w;
                if r < 0.60 {
                    let f = 1.0 - (r / 0.60).clamp(0.0, 1.0);
                    let k = if look.biome == map::Biome::Tropical { 0.34 } else { 0.20 };
                    let shallow = pair.at(map, x, y).shallow;
                    c = palette::mix(c, shallow, k * f * f);
                }
            }
            c
        }
        // Bridge deck: timber planks across it, grain along them.
        _ => {
            let plank = (u * 7.0).floor();
            let frac = (u * 7.0).fract();
            let c = palette::jitter(base, tex::hash2(plank as i32, 0, 0xb1), 0.10);
            if frac < 0.12 {
                palette::shade(c, 0.80)
            } else {
                grain(c, px, py, 0xb2)
            }
        }
    }
}

/// How water is lit and animated (B21 items 3-4).
#[derive(Clone, Copy, Debug)]
pub struct WaterLook {
    /// Sky colour at the horizon by day, moonlight/lamps at night: water picks
    /// it up instead of staying a fixed cyan sea (D44, review of H20).
    pub tint: Color,
    /// Animation phase in "old frames" (6 per second, wrapping every
    /// `WATER_PHASE`), advanced continuously (D71): a fractional phase means
    /// the ripples scroll smoothly at the display rate instead of stepping
    /// through six frames a second.
    pub phase: f32,
    /// Off = no animation at all (`--water-anim off`).
    pub anim: bool,
    /// How lit the scene is (0..1): ripples and foam fade out at night instead
    /// of glowing white.
    pub brightness: f32,
    /// B64: how far the water body is into its night look, 0..=16 (quantised so
    /// the baked tile colour only re-rasterises a few times per dusk).
    pub night_q: u8,
    /// B89: overcast, 0..1 (greys the sea and calms its glitter). Baked.
    pub cloud: f32,
    /// B89: how rough the sea is, 0 = glass .. 1 = storm (wind and thunder).
    pub chop: f32,
    /// B89: rain on the water, 0..1 (dimples).
    pub rain: f32,
    /// B89: screen column of the sun (or the moon at night) and how strongly it
    /// glitters on the water, 0..1 (quantised by the caller so a slow sun does
    /// not restart every tile's strokes).
    pub glint_x: f32,
    pub glint: f32,
    /// Colour of that glitter: warm white by day, orange at the horizon, pale
    /// blue for the moon.
    pub glint_c: Color,
    /// B205: glitter path width vs a 5 m/s breeze (Cox & Munk 1954,
    /// `light::glitter_width`): calm water a narrow sharp road, wind a broad
    /// scatter. Quantised by the caller.
    pub glint_w: f32,
    /// B89: how close the sun is to the horizon, 0..1 (1 at sunrise/sunset).
    /// The warm evening light multiplies a cyan sea down to slate grey, so at
    /// dusk the sea starts from a deeper, more violet blue.
    pub dusk: f32,
}

impl WaterLook {
    /// 0..=16 night steps for a light level: 0 by day, 16 in full night.
    pub fn night_steps(brightness: f32) -> u8 {
        (((0.75 - brightness) / 0.55).clamp(0.0, 1.0) * 16.0).round() as u8
    }
}

impl Default for WaterLook {
    fn default() -> Self {
        Self {
            tint: pal::WATER[1],
            phase: 0.0,
            anim: false,
            brightness: 1.0,
            night_q: 0,
            cloud: 0.0,
            chop: 0.35,
            rain: 0.0,
            glint_x: 0.0,
            glint: 0.0,
            glint_c: palette::rgb(0xff, 0xf6, 0xdc),
            glint_w: 1.0,
            dusk: 0.0,
        }
    }
}

/// The season as the *renderer* needs it (B28). `render` does not depend on
/// `world`, so the caller (present/spike) fills this from `world::SeasonLook`.
#[derive(Clone, Copy, Debug)]
pub struct SeasonLook {
    /// How far into the autumn colour change the leaves are (0..1). Spring has
    /// bare branches without any of this (B42).
    pub autumn: f32,
    /// 0 = fully in leaf, 1 = bare branches.
    pub bareness: f32,
    /// Blossom on the deciduous trees, 0..1 (spring).
    pub blossom: f32,
    /// Fresh new leaf, 0..1: spring's pale first green (B76).
    pub fresh: f32,
    /// Fallen leaves under the trees, 0..1.
    pub litter: f32,
    /// Grass gone dry and brown, 0..1.
    pub grass_dry: f32,
    /// A field's stage: ploughed → shoots → crop → stubble.
    pub field_stage: f32,
    /// The green a deciduous canopy has, and the colour it turns to.
    pub green: [[u8; 3]; 3],
    pub turn: [[u8; 3]; 3],
    /// B207: species timing. Magnolia/plum flower ahead of the cherry, apple
    /// behind it; oak and beech turn and drop later than maple and birch.
    pub blossom_early: f32,
    pub blossom_late: f32,
    pub autumn_late: f32,
    pub bareness_late: f32,
    /// B207: fallen blossom on paths and water, 0..1.
    pub petals: f32,
}

impl Default for SeasonLook {
    fn default() -> Self {
        Self {
            autumn: 0.0,
            bareness: 0.0,
            blossom: 0.0,
            fresh: 0.0,
            litter: 0.0,
            grass_dry: 0.0,
            field_stage: 0.5,
            green: [[0x5a, 0xb4, 0x46], [0x3f, 0x94, 0x3c], [0x27, 0x69, 0x30]],
            turn: [[0xd8, 0xb0, 0x3a], [0xc8, 0x6e, 0x2c], [0x9a, 0x3a, 0x2c]],
            blossom_early: 0.0,
            blossom_late: 0.0,
            autumn_late: 0.0,
            bareness_late: 0.0,
            petals: 0.0,
        }
    }
}

impl SeasonLook {
    /// The turn for one tree, from its own hash: a wood turns a tree at a time.
    pub fn turn_for(&self, seed: f32) -> f32 {
        (self.autumn + (seed - 0.5) * 0.30).clamp(0.0, 1.0)
    }

    /// How bare the branches are, jittered per tree so a wood does not drop its
    /// leaves on one day.
    pub fn bare_for(&self, seed: f32) -> f32 {
        (self.bareness + (seed - 0.5) * 0.20).clamp(0.0, 1.0)
    }

    /// B207: the autumn turn for one tree of a species. Oak and beech turn and
    /// drop about two weeks after the maples, birches and poplars.
    pub fn turn_for_sp(&self, sp: TreeSpecies, seed: f32) -> f32 {
        let a = if matches!(sp, TreeSpecies::Oak | TreeSpecies::Beech) { self.autumn_late } else { self.autumn };
        (a + (seed - 0.5) * 0.30).clamp(0.0, 1.0)
    }

    /// B207: bareness for one tree of a species (oaks leaf out late and drop late).
    pub fn bare_for_sp(&self, sp: TreeSpecies, seed: f32) -> f32 {
        let b = if matches!(sp, TreeSpecies::Oak | TreeSpecies::Beech) { self.bareness_late } else { self.bareness };
        (b + (seed - 0.5) * 0.20).clamp(0.0, 1.0)
    }

    /// B207: how much blossom a tree carries (D187: only the flowering
    /// species flower). The Cherry prop stands for the spring-flowering
    /// Prunus/Magnolia group and the Apple prop for the orchard pome fruit;
    /// `bloomer` splits each by the tree's hash. Magnolia, plum and almond open
    /// about a week ahead of the cherry, pear with it, apple ten days behind.
    pub fn blossom_for_sp(&self, sp: TreeSpecies, seed: f32) -> f32 {
        match bloomer(sp, seed) {
            Some(Bloomer::Cherry) => self.blossom * (0.90 + 0.10 * seed),
            Some(Bloomer::Pear) => self.blossom * 0.95,
            Some(Bloomer::Plum | Bloomer::Almond | Bloomer::Magnolia) => self.blossom_early,
            Some(Bloomer::Apple) => self.blossom_late * (0.90 + 0.10 * seed),
            None => 0.0,
        }
    }

    pub fn buckets(&self) -> (i32, i32, i32, i32, i32, i32, i32, i32, i32, i32, i32, i32) {
        let q = |v: f32| (v.clamp(0.0, 1.0) * 24.0).round() as i32;
        (
            q(self.bareness),
            q(self.blossom),
            q(self.grass_dry),
            q(self.field_stage),
            q(self.fresh),
            q(self.blossom_early),
            q(self.blossom_late),
            q(self.autumn_late),
            q(self.bareness_late),
            q(self.autumn),
            q(self.litter),
            q(self.petals),
        )
    }
}

/// B76 r2: which street tiles a plough or gritter has cleared, and how far.
///
/// A plough leaves a dark lane behind it and pushes the snow to the kerb; the
/// mask is a level per tile (0 = untouched, 1 = one pass, 2 = cleared down to
/// the asphalt), so the road visibly darkens as the service works along it.
#[derive(Clone, Debug, Default)]
pub struct Cleared(pub std::collections::HashMap<(i32, i32), u8>);

impl Cleared {
    /// 0..1 clearing at a tile.
    pub fn at(&self, x: i32, y: i32) -> f32 {
        (self.0.get(&(x, y)).copied().unwrap_or(0) as f32 / 2.0).min(1.0)
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// The weather as the *renderer* needs it (B27): one small struct that both the
/// sky and the ground read, so a rainy frame is consistent everywhere.
#[derive(Clone, Copy, Debug)]
pub struct WeatherLook {
    /// Cloud cover, 0..1: the sky's cloud count and the light's dimming.
    pub cloud: f32,
    /// The air's temperature, °C (B153a round 2: the people breathe in the
    /// bitter cold; the look carries the number the sim was told).
    pub temp_c: f32,
    /// Rain intensity 0..1 (streaks, splashes).
    pub rain: f32,
    /// Snow intensity 0..1 (flakes).
    pub snow: f32,
    /// Fog / mist 0..1 (washes the bottom of the frame).
    pub fog: f32,
    /// Thunder 0..1 (lightning flashes).
    pub storm: f32,
    /// Wind, km/h and degrees (rain slant, cloud drift).
    pub wind_kmh: f32,
    pub wind_dir: f32,
    /// Roads are wet 0..1: darker asphalt with a few sky reflections.
    pub wet: f32,
    /// Snow lying on the ground and the roofs, 0..1.
    pub snow_cover: f32,
    /// D140: the standing pack in cm, uncapped — what the edge band, the plough
    /// bank, a half-buried car and a wading person are scaled against
    /// (10.3 px/m vertical at the real scale, [`crate::worldscale::PX_PER_M`]).
    pub depth_cm: f32,
    /// A dust storm (D66/D68), 0..1: the ambient light goes warm and dim, which
    /// is what a wall of sand does to a frame. It costs nothing per frame —
    /// unlike a full-frame veil, which measured 23 ms at 7040x1440.
    pub dust: f32,
    /// B76: how long it has been dry, 0..1 (0 = raining recently, 1 = a long
    /// dry spell). Parks and grass go patchy yellow when this is high.
    pub drought: f32,
    /// B76: frost on the grass, 0..1 (a cold, clear dawn).
    pub frost: f32,
    /// B153a: a coat of glaze ice (freezing rain/drizzle), 0..1: roads, roofs,
    /// trees and wires go glassy pale blue.
    pub glaze: f32,
    /// B153a: slush (snow melting on the ground), 0..1.
    pub slush: f32,
    /// B153a: hailstones lying about, 0..1 (white drifts in the gutters).
    pub hail_cover: f32,
    /// B153a: rime on trees, fences and wires (WMO 48), 0..1.
    pub rime: f32,
    /// B153a: dew on the grass of a calm clear morning, 0..1.
    pub dew: f32,
    /// B153a: gusts, km/h (trees bend to the gust, not the mean wind).
    pub gust_kmh: f32,
    /// B170: how mild the air is, 0..1 (0 = cold enough to keep every window
    /// shut, 1 = warm). Only the windows read it.
    pub warm: f32,
}

/// What lies on a thing's top: the material the snow module paints.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lying {
    Snow,
    Ice,
    Slush,
    Rime,
}

impl WeatherLook {
    /// The hour's ambient tint with this weather folded in (B27/D66): overcast
    /// and fog dim the light, lying snow lifts it, and a sandstorm's dust veil
    /// warms and dims it. This is *where* the veil lives — a per-frame
    /// full-frame wash measured 23 ms at 7040x1440, a light change is free.
    pub fn tint(&self, tint: [f32; 3]) -> [f32; 3] {
        // B76: lying snow is a reflector. A snowy overcast noon was 34 % darker
        // than a clear one, which made a white world read as a grey fog bank.
        // B260: `tint` is the sky palette's ambient, which already takes up to
        // 22 % off for the cover from 35 % up (B27). This took another 34 % on
        // top of it (and the overcast wash a third time), so a cloudy morning was
        // lit at half the light under a grey veil. The cover's own share here is
        // now 18 %: enough that a grey day is darker than a sunny one (its softer
        // shadows alone made it brighter), with the palette's share, about two
        // thirds of the clear light at a full overcast.
        let dim = (1.0 - 0.18 * self.cloud.clamp(0.0, 1.0) - 0.14 * self.fog.clamp(0.0, 1.0)
            + 0.46 * self.snow_cover.clamp(0.0, 1.0))
            .clamp(0.45, 1.15);
        let d = self.dust.clamp(0.0, 1.0);
        // Sand scatters the blue out of the light: red survives, blue does not.
        let warm = [1.0 - 0.18 * d, 1.0 - 0.26 * d, 1.0 - 0.44 * d];
        // A storm takes another stop off the light and cools it (B57b item 2:
        // "the land dimmer and cooler"), and it takes the blue *up*: a wet sky
        // between you and the sun is a filter, not a shade.
        let s = self.storm.clamp(0.0, 1.0);
        let cool = [1.0 - 0.06 * s, 1.0 - 0.02 * s, 1.0 + 0.05 * s];
        let dim = dim * (1.0 - 0.09 * d) * (1.0 - 0.17 * s);
        [
            tint[0] * dim * warm[0] * cool[0],
            tint[1] * dim * warm[1] * cool[1],
            tint[2] * dim * warm[2] * cool[2],
        ]
    }
}

impl Default for WeatherLook {
    fn default() -> Self {
        Self {
            cloud: 0.30,
            temp_c: 12.0,
            rain: 0.0,
            snow: 0.0,
            fog: 0.0,
            storm: 0.0,
            wind_kmh: 8.0,
            wind_dir: 250.0,
            wet: 0.0,
            snow_cover: 0.0,
            depth_cm: 0.0,
            dust: 0.0,
            drought: 0.0,
            frost: 0.0,
            glaze: 0.0,
            slush: 0.0,
            hail_cover: 0.0,
            rime: 0.0,
            dew: 0.0,
            gust_kmh: 12.0,
            warm: 0.7,
        }
    }
}

impl WeatherLook {
    /// B153a: how much lies on roofs, trees, fences and wires: the most of
    /// snow, glaze, rime and hail. D140: a rime fog frosts the branches as
    /// thick as a snowfall does (0.85), not a skimming.
    pub fn roof_cover(&self) -> f32 {
        self.snow_cover
            .max(0.92 * self.glaze)
            .max(0.85 * self.rime)
            .max(0.35 * self.hail_cover)
            .clamp(0.0, 1.0)
    }

    /// B153a: what that cover is made of (decides its colour).
    pub fn lying(&self) -> Lying {
        if self.glaze > 0.05 && 0.92 * self.glaze >= self.snow_cover * 0.85 {
            Lying::Ice
        } else if self.slush > 0.35 && self.snow_cover > 0.02 && self.depth_cm < 5.0 {
            // B207: a deep pack in a thaw keeps a white surface on the lawns,
            // roofs and trees (the slush is on the hard ground, drawn by the
            // lanes and paths); only a thin cover turns to grey mush. A look
            // that does not know its depth (0) keeps the B153a tone.
            Lying::Slush
        } else if self.rime > 0.05 && 0.85 * self.rime > self.snow_cover {
            Lying::Rime
        } else {
            Lying::Snow
        }
    }

    /// Clear weather costs nothing: no overlay pass, no extra dirty work.
    pub fn is_clear(&self) -> bool {
        self.rain < 0.02 && self.snow < 0.02 && self.fog < 0.02 && self.storm < 0.02
    }

    /// A coarse bucket per visual knob, so the wallpaper only re-rasterises the
    /// ground when the look actually changes (not on every 1 % wobble).
    pub fn buckets(&self) -> (i32, i32, i32, i32, i32, i32, i32, i32, i32) {
        // B76: lying snow, a dry spell and frost are baked into the static
        // ground, so they are quantised coarsely — four steps of snow over its
        // six-hour build-up is one rebuild an hour and a half, which is the
        // brief's ceiling. Wet roads are *not* in the bucket: they never
        // re-rasterised before B76 either, and the tint carries the mood.
        // D140: the standing pack gets its own bucket, because the edge band
        // keeps growing after the cover saturated (8 cm).
        let q4 = |v: f32| (v.clamp(0.0, 1.0) * 4.0).round() as i32;
        let q = |v: f32| (v.clamp(0.0, 1.0) * 10.0).round() as i32;
        let qdepth = |cm: f32| (cm.clamp(0.0, 120.0) / 4.0).round() as i32;
        (
            q4(self.snow_cover),
            q(self.cloud),
            q4(self.drought),
            q4(self.frost),
            q4(self.glaze) | q4(self.rime) << 4,
            q4(self.slush) | q4(self.hail_cover) << 4,
            q4(self.dew),
            0,
            qdepth(self.depth_cm),
        )
    }

    /// D140: the standing pack on the screen, in vertical px (the person's own
    /// 10.3 px/m). 3 in reach an ankle, 12 in a shin, 24 in a knee.
    pub fn depth_px(&self) -> f32 {
        self.depth_cm.clamp(0.0, 200.0) / 100.0 * crate::worldscale::PX_PER_M
    }

    /// D140: the standing pack in inches (the weather-lab's labels and tests
    /// speak the owner's units).
    pub fn depth_in(&self) -> f32 {
        self.depth_cm / 2.54
    }

    /// B153a round 2: how bitter the air is (0..1: -5 °C → 0, -20 °C → 1) —
    /// breath plumes and the diamond dust ride on it. Anything milder is 0.
    pub fn cold(&self) -> f32 {
        ((5.0 - self.temp_c) / 15.0).clamp(0.0, 1.0)
    }
}

/// One water animation cycle, in "old frames" (B21 set six of them at 6 fps,
/// so one cycle was one second). D71 keeps that speed and splits it finely:
/// the phase is fractional, so a 30 fps frame advances it by 0.2 and the
/// ripples glide instead of stepping.
pub const WATER_PHASE: f32 = 120.0;

/// Phase advance per second (one cycle per second, as before).
pub const WATER_PHASE_HZ: f32 = 6.0;

/// The season on the ground: winter grass straws off, autumn leaves lie under
/// the trees (B28). Water, lanes and buildings are untouched.
#[inline]
fn seasonise(c: Color, t: &Tile, s: &SeasonLook, style: crate::biome::SeasonStyle) -> Color {
    let mut out = c;
    if s.grass_dry > 0.01
        && matches!(
            t.kind,
            map::Kind::Grass | map::Kind::Meadow | map::Kind::Upland | map::Kind::DryGrass
        )
    {
        // B76 r2: winter grass is *not* dead everywhere. Only the countryside
        // fields go straw (they are a crop — see `field_colour`); a temperate
        // lawn or park goes a muted, darker green, a boreal one browns harder,
        // and an arid or tropical lawn barely changes at all. Round 1 dried the
        // whole town to straw, which read as a desert.
        use crate::biome::SeasonStyle as St;
        let (straw, desat, target) = match style {
            St::Temperate => (0.30, 0.16, palette::rgb(0x7e, 0x8a, 0x52)),
            St::Arid => (0.12, 0.04, palette::rgb(0xa8, 0x9c, 0x6a)),
            St::Boreal => (0.55, 0.28, palette::rgb(0x92, 0x84, 0x58)),
            St::Tropical => (0.10, 0.05, palette::rgb(0x74, 0x92, 0x4a)),
        };
        let dry = s.grass_dry.clamp(0.0, 1.0);
        // A verge (the strip beside a road) dulls a little more than a lawn.
        let verge = matches!(t.kind, map::Kind::DryGrass);
        let k = if verge { 1.35 } else { 1.0 };
        out = palette::mix(out, target, (straw * k * dry).clamp(0.0, 0.9));
        let l = (0.30 * palette::r(out) as f32
            + 0.59 * palette::g(out) as f32
            + 0.11 * palette::b(out) as f32) as u8;
        out = palette::mix(out, palette::rgb(l, l, l), (desat * dry).clamp(0.0, 0.5));
    }
    out
}

/// B76 r2: fallen leaves gather in *windrows* along the kerb, not in speckle.
///
/// The wind and the traffic push them into the gutter, so a street tree's
/// leaves end up as a continuous drift a few pixels deep along the kerb of a
/// lane, deeper in a corner where two kerbs meet, thinning as the season runs
/// out. On a lawn they lie in drifts under the crowns instead of a uniform
/// scatter. All of it is baked into the static layer: no per-frame cost.
fn draw_litter(
    fb: &mut Framebuffer,
    map: &TileMap,
    x: i32,
    y: i32,
    p: &[(f32, f32); 4],
    season: &SeasonLook,
) {
    let t = map.at(x, y);
    let soft = matches!(
        t.kind,
        map::Kind::Sidewalk | map::Kind::Paved | map::Kind::Grass | map::Kind::Meadow | map::Kind::Dirt
    );
    if !soft {
        return;
    }
    let litter = season.litter.clamp(0.0, 1.0);
    if litter < 0.08 {
        return;
    }
    // Leaves lie where they fell: under a tree crown.
    // D151 / D152: clean pixel art, no artificial geometric diamond outlines tracing tile borders.
    if litter < 0.35 {
        return;
    }
    let near_tree = [(-1i32, -1i32), (0, -1), (1, -1), (-1, 0), (0, 0), (1, 0), (-1, 1), (0, 1), (1, 1)]
        .iter()
        .any(|(dx, dy)| map.at(x + dx, y + dy).prop.is_tree());
    if !near_tree {
        return;
    }
    let h = map.tile_hash(x, y);
    // A drift is a few clumps of leaves, not one leaf per pixel.
    let clumps = 3;
    let per = (((litter * 10.0) / clumps as f32).round() as i32).max(1);
    for k in 0..clumps {
        let a = (h * 53.0 + k as f32 * 2.399).fract();
        let b = (h * 91.0 + k as f32 * 1.618).fract();
        let u = (k as f32 + 0.2 + 0.6 * ((a * 7.0).fract())) / clumps as f32;
        let v = 0.12 + 0.76 * ((b * 7.0).fract());
        let cx = p[0].0 + (p[1].0 - p[0].0) * u + (p[3].0 - p[0].0) * v;
        let cy = p[0].1 + (p[1].1 - p[0].1) * u + (p[3].1 - p[0].1) * v;
        for i in 0..per {
            let ang = a * 21.0 + i as f32 * 2.1;
            let dx = (ang.cos() * 4.0).round() as i32;
            let dy = (ang.sin() * 2.0).round() as i32;
            let c = season.turn[((k + i) as usize) % 3];
            fb.put(cx as i32 + dx, cy as i32 + dy, palette::rgb(c[0], c[1], c[2]));
        }
    }
}

/// B207 r2: the flowering trees a Cherry or Apple prop stands for (D187).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Bloomer {
    /// Japanese / Yoshino cherry: clouds of soft pink.
    Cherry,
    /// Cherry plum and damson: white with a blush, early.
    Plum,
    /// Almond: pale pink, early.
    Almond,
    /// Saucer magnolia: big white goblets with a purple-pink base, on bare wood.
    Magnolia,
    /// Apple: white petals over pink buds, with the first leaves.
    Apple,
    /// Pear: pure white.
    Pear,
}

/// Which flowering tree this is, from the species and the tree's hash.
pub fn bloomer(sp: TreeSpecies, seed: f32) -> Option<Bloomer> {
    let k = (seed * 13.0).fract();
    match sp {
        TreeSpecies::Cherry => Some(if k < 0.50 {
            Bloomer::Cherry
        } else if k < 0.70 {
            Bloomer::Magnolia
        } else if k < 0.88 {
            Bloomer::Plum
        } else {
            Bloomer::Almond
        }),
        TreeSpecies::Apple => Some(if k < 0.62 { Bloomer::Apple } else { Bloomer::Pear }),
        _ => None,
    }
}

/// Flower tones (light, mid, shade, accent) for a bloomer.
fn bloom_tones(b: Bloomer) -> [Color; 4] {
    let c = |v: [u8; 3]| palette::rgb(v[0], v[1], v[2]);
    let t = match b {
        Bloomer::Cherry => [[0xff, 0xe6, 0xf0], [0xf8, 0xb6, 0xd0], [0xe4, 0x88, 0xae], [0xff, 0xf6, 0xfa]],
        Bloomer::Plum => [[0xff, 0xfa, 0xfa], [0xf6, 0xe0, 0xe8], [0xd6, 0xb2, 0xc2], [0xf2, 0x9c, 0xbc]],
        Bloomer::Almond => [[0xff, 0xf0, 0xf4], [0xfa, 0xcc, 0xdc], [0xe4, 0xa2, 0xba], [0xff, 0xfa, 0xfc]],
        Bloomer::Magnolia => [[0xff, 0xfb, 0xf6], [0xf6, 0xdc, 0xe8], [0xbe, 0x5a, 0x9c], [0xd8, 0x86, 0xc0]],
        Bloomer::Apple => [[0xff, 0xfb, 0xf8], [0xfa, 0xe0, 0xe6], [0xe8, 0x9a, 0xb6], [0xd8, 0x6c, 0x92]],
        Bloomer::Pear => [[0xff, 0xff, 0xf8], [0xf2, 0xf4, 0xe6], [0xc8, 0xd2, 0xba], [0xff, 0xff, 0xff]],
    };
    [c(t[0]), c(t[1]), c(t[2]), c(t[3])]
}

/// B207: fallen blossom. Petals lie under flowering trees and ride on any
/// water beside them: pale pink on the path, a loose raft on a pond. Baked into
/// the static layer like the leaf litter.
fn draw_petals(fb: &mut Framebuffer, map: &TileMap, x: i32, y: i32, p: &[(f32, f32); 4], season: &SeasonLook, derived: &[Option<Prop>]) {
    let t = map.at(x, y);
    let water = t.kind.is_water();
    let soft = water
        || matches!(
            t.kind,
            map::Kind::Sidewalk | map::Kind::Paved | map::Kind::Grass | map::Kind::Meadow | map::Kind::Dirt
        );
    if !soft {
        return;
    }
    // B207 r2: only under the flowering trees (cherry, apple and the trees they
    // stand for), stored or planted by the town (garden and street trees are
    // derived, not on the map: stage 1 missed them all).
    let reach = if water { 2 } else { 1 };
    let flowering = |tx: i32, ty: i32| {
        let stored = map.at(tx, ty).prop;
        let prop = if stored != Prop::None {
            stored
        } else if tx >= 0 && ty >= 0 && tx < map.w && ty < map.h {
            derived.get((ty * map.w + tx) as usize).copied().flatten().unwrap_or(Prop::None)
        } else {
            Prop::None
        };
        matches!(prop, Prop::Tree { species: TreeSpecies::Cherry | TreeSpecies::Apple, .. })
    };
    let near_tree = (-reach..=reach).any(|dy| (-reach..=reach).any(|dx| flowering(x + dx, y + dy)));
    if !near_tree {
        return;
    }
    let h = map.tile_hash(x, y);
    // Only some tiles, so the drift has gaps (a path is not carpeted evenly).
    if (h * 13.0).fract() > 0.35 + 0.65 * season.petals {
        return;
    }
    let n = ((3.0 + season.petals * if water { 6.0 } else { 12.0 }) * crate::worldscale::tree_k().max(1.0).powf(1.5)) as i32;
    for i in 0..n {
        let a = (h * 53.0 + i as f32 * 2.399).fract();
        let b = (h * 91.0 + i as f32 * 1.618).fract();
        let cx = p[0].0 + (p[1].0 - p[0].0) * a + (p[3].0 - p[0].0) * b;
        let cy = p[0].1 + (p[1].1 - p[0].1) * a + (p[3].1 - p[0].1) * b;
        let c = if i % 3 == 0 { palette::rgb(0xfa, 0xe6, 0xee) } else if i % 3 == 1 { palette::rgb(0xf4, 0xc0, 0xd2) } else { palette::rgb(0xe8, 0xa6, 0xc0) };
        fb.put(cx as i32, cy as i32, c);
        if water && i % 2 == 0 {
            fb.put(cx as i32 + 1, cy as i32, c);
        }
    }
}

/// B207 stage 2: where people walk, the snow on a pavement is trodden into a
/// grey compacted track down the middle, scuffed with footprints, with the
/// fresh white left at both edges. It follows the pavement's run (the axis its
/// neighbours continue along) and goes slushy in a thaw.
fn draw_trodden(fb: &mut Framebuffer, map: &TileMap, x: i32, y: i32, p: &[(f32, f32); 4], wx: &WeatherLook) {
    let walk = |dx: i32, dy: i32| matches!(map.at(x + dx, y + dy).kind, Kind::Sidewalk | Kind::Paved);
    let along_x = walk(1, 0) || walk(-1, 0);
    let along_y = walk(0, 1) || walk(0, -1);
    if !along_x && !along_y {
        return;
    }
    let packed = palette::mix(palette::rgb(0xa4, 0xa8, 0xac), palette::rgb(0x7a, 0x7c, 0x78), (0.2 + 0.6 * wx.slush).min(0.85));
    let print = palette::shade(packed, 0.80);
    let white = crate::snow::snow_colour();
    let h = map.tile_hash(x, y);
    let n = 40;
    let m = 13;
    for i in 0..n {
        for j in 0..m {
            let a = (i as f32 + 0.5) / n as f32;
            // The track wanders a little along the run; fresh snow is banked
            // up at both edges of the pavement.
            let mid = 0.5 + 0.05 * ((a * 6.0 + h * 9.0).sin());
            let b = (j as f32 + 0.5) / m as f32;
            let (u, v) = if along_x { (a, b) } else { (b, a) };
            let px = p[0].0 + (p[1].0 - p[0].0) * u + (p[3].0 - p[0].0) * v;
            let py = p[0].1 + (p[1].1 - p[0].1) * u + (p[3].1 - p[0].1) * v;
            let r = tex::hash2(px as i32, py as i32, 0x7A0D);
            let d = (b - mid).abs();
            let c = if d < 0.17 {
                if r < 0.12 { print } else { packed }
            } else if d < 0.24 {
                if r < 0.5 { packed } else { white }
            } else if wx.slush < 0.5 || r < 0.6 {
                white
            } else {
                continue;
            };
            fb.put(px as i32, py as i32, c);
        }
    }
}

/// B76: the weather's own marks on soft ground — a long dry spell bleaches the
/// grass in patches, and a cold clear dawn rimes it white.
#[inline]
fn weather_ground(c: Color, t: &Tile, wx: &WeatherLook, x: i32, y: i32, map: &TileMap) -> Color {
    let soft = matches!(
        t.kind,
        map::Kind::Grass | map::Kind::Meadow | map::Kind::Upland | map::Kind::DryGrass
    );
    if !soft {
        return c;
    }
    let mut out = c;
    if wx.drought > 0.05 {
        // Patchy, not a uniform tan: a dry lawn dies in patches round its edges.
        let n = map.patch_noise(x, y);
        let patch = ((n - 0.34) * 2.6).clamp(0.0, 1.0);
        out = palette::mix(out, palette::rgb(0xbe, 0xae, 0x62), 0.55 * wx.drought * patch);
    }
    if wx.frost > 0.05 {
        out = palette::mix(out, palette::rgb(0xe4, 0xee, 0xf4), 0.62 * wx.frost);
    }
    out
}

/// Rain darkens the asphalt, snow whitens what it can lie on. One function so
/// the rule is the same for every tile (B27 item 2). B153a: glaze, slush, hail,
/// rime and dew are their own materials, not whitened rain.
#[inline]
fn weatherise(c: Color, t: &Tile, wx: &WeatherLook, x: i32, y: i32) -> Color {
    let mut out = c;
    let soft = matches!(
        t.kind,
        map::Kind::Grass | map::Kind::Meadow | map::Kind::Upland | map::Kind::DryGrass
    );
    if wx.wet > 0.01 && t.kind.is_lane() {
        // Wet asphalt: darker, and a touch cooler.
        out = palette::mix(out, palette::rgb(0x38, 0x3c, 0x44), 0.55 * wx.wet);
    }
    if wx.dew > 0.02 && soft {
        let h = ((x.wrapping_mul(7) ^ y.wrapping_mul(13)) & 3) as f32 / 3.0;
        out = palette::mix(out, palette::rgb(0xd6, 0xec, 0xe4), (0.30 + 0.22 * h) * wx.dew);
        // B153a round 2: a few real glints — beads of water catch the sun
        // (a flat wash read as wet paint, not as dew).
        if wx.dew > 0.15 && ((x.wrapping_mul(31) ^ y.wrapping_mul(17)) & 31) < 3 {
            out = palette::shade(out, 1.75);
        }
    }
    if wx.rime > 0.02 && !t.kind.is_water() {
        let k = if soft { 0.60 } else if t.kind.is_lane() { 0.18 } else { 0.35 };
        out = palette::mix(out, palette::rgb(0xe6, 0xee, 0xf2), k * wx.rime);
    }
    if wx.hail_cover > 0.01 && !t.kind.is_water() && t.kind != map::Kind::Bridge {
        // White stones lie where water runs: pavements and verges thickest.
        let h = ((x.wrapping_mul(11) ^ y.wrapping_mul(5)) & 3) as f32 / 3.0;
        let k = if t.kind == map::Kind::Sidewalk {
            0.92
        } else if t.kind.is_lane() {
            0.24 + 0.26 * h
        } else {
            0.42 + 0.28 * h
        };
        out = palette::mix(out, palette::rgb(0xf4, 0xf9, 0xfd), (k * wx.hail_cover).min(0.92));
    }
    if wx.slush > 0.01 && !t.kind.is_water() {
        let k = if t.kind.is_lane() { 0.62 } else { 0.36 };
        out = palette::mix(out, palette::rgb(0x7c, 0x80, 0x7c), k * wx.slush);
    }
    if wx.snow_cover > 0.01 {
        if t.kind.is_water() || t.kind == map::Kind::Bridge {
            return out;
        }
        if t.kind.is_lane() {
            // B153a round 3: unploughed lanes take a grey slush/snow cover
            // (ploughed lanes already had `wx.snow_cover` reduced in `draw_tile`).
            let slush_grey = palette::mix(
                palette::rgb(0xd4, 0xd8, 0xdc),
                palette::rgb(0x9a, 0x9e, 0xa2),
                (0.35 + 0.50 * wx.slush).min(0.85),
            );
            let lay = (0.78 * wx.snow_cover).min(0.85);
            out = palette::mix(out, slush_grey, lay);
        } else {
            let lay = if t.kind.is_rocky() {
                0.55 * wx.snow_cover
            } else {
                0.88 * wx.snow_cover
            };
            // Slush is greyer than snow. B207 r3: on a deep pack the thaw
            // greys only the top of it (a lawn under 7 cm on the third mild
            // day is still white, wet and dull; the mush is on thin cover and
            // the hard ground). A look that does not know its depth (0) keeps
            // the B153a tone.
            let thin = if wx.depth_cm > 0.0 { ((8.0 - wx.depth_cm) / 6.0).clamp(0.3, 1.0) } else { 1.0 };
            let white = palette::mix(
                palette::rgb(0xf2, 0xf7, 0xfb),
                palette::rgb(0xb6, 0xba, 0xb6),
                0.55 * wx.slush * thin,
            );
            out = palette::mix(out, white, lay.min(0.94));
        }
    }
    if wx.glaze > 0.01 && !t.kind.is_water() {
        // Glaze: a clear glassy coat. It is lit paler and bluer than what is
        // under it (wet asphalt does not stay dark under ice), with bright sheen
        // tiles where the sky is reflected in it.
        // Sheen runs in diagonal bands along the street grid (a reflection of the
        // sky), not as a random speckle that would show the tile edges.
        let band = (x - y).rem_euclid(9);
        let h = match band {
            0 | 1 => 0,
            4 => 6,
            _ => 7,
        };
        let (tone, k) = if t.kind.is_lane() {
            (palette::rgb(0xb0, 0xd6, 0xee), 0.86)
        } else if soft {
            (palette::rgb(0xd2, 0xe9, 0xf6), 0.80)
        } else {
            (palette::rgb(0xc2, 0xdd, 0xee), 0.76)
        };
        out = palette::mix(out, tone, (k * wx.glaze).min(0.88));
        if h == 0 {
            // B153a round 2: the sheen is the reflection the eye reads — bright
            // bands doubled, the dark ones a step deeper, so black ice on a wet
            // road stops reading as a flat grey wash.
            out = palette::mix(out, palette::rgb(0xf8, 0xfd, 0xff), 0.34 * wx.glaze);
        } else if h == 6 {
            out = palette::mix(out, palette::rgb(0x80, 0xaa, 0xcc), 0.22 * wx.glaze);
        }
    }
    out
}

/// Water colour for one tile: the class base mixed towards the sky/moon.
#[inline]
fn water_colour(
    kind: map::WaterKind,
    look: &WaterLook,
    map: &TileMap,
    x: i32,
    y: i32,
    h: f32,
) -> Color {
    let pair = Pair::of(map);
    let g = pair.at(map, x, y);
    // B46b: a still lake in a land that freezes is ice, not open water.
    if let Some(ice) = g.ice {
        if matches!(kind, map::WaterKind::Lake | map::WaterKind::Pond) {
            let scuff = (h * 7.0).fract();
            return palette::mix(ice[0], ice[1], 0.10 + 0.18 * scuff);
        }
    }
    // B58b item 2: depth is one smooth field across the whole body of water. It
    // used to be picked per tile from a hash, which made a lake a checkerboard
    // of three blues at exactly the tile grid — the giveaway that the water was
    // tiles at all.
    let t = map.patch_noise(x, y).clamp(0.0, 1.0);
    let base = match kind {
        map::WaterKind::Sea => {
            let deep = pair.deep(map, x, y);
            // B46e: inside a lagoon's reef the sea is a pale turquoise shallow.
            match map.ocean.as_ref() {
                Some(o) if o.reef > 0.0 => {
                    let d = o.side as f32 * ((x - y) as f32 - o.shore_p);
                    let k = ((o.reef + 1.5 - d) / 3.0).clamp(0.0, 1.0);
                    palette::mix(deep, pair.host.shallow, 0.78 * k)
                }
                _ => deep,
            }
        }
        map::WaterKind::Lagoon => {
            // Shallow, and over land the flood took: the land's own shallows
            // with the still water, paler than the open sea beside it.
            let a = pair.host.shallow;
            let b = pair.water(map, x, y, 2);
            palette::mix(a, b, 0.35 + 0.30 * t)
        }
        _ => {
            let a = pair.water(map, x, y, 0);
            let b = pair.water(map, x, y, 2);
            palette::mix(a, b, t * 0.75)
        }
    };
    // The shallows are per *pixel* in `top_texture` (a smooth turquoise band
    // along the warped shore); the flat tile colour stays the open-water one.
    let _ = (x, y);
    let k0: f32 = match kind {
        map::WaterKind::Sea => 0.34,
        map::WaterKind::Lagoon => 0.30,
        map::WaterKind::Lake => 0.26,
        map::WaterKind::Pond => 0.24,
        _ => 0.20,
    };
    // B205 r2: halfway from the art's sky weight towards the physical one
    // (Schlick at the iso camera's 63.4° incidence, ~7 %), so the water keeps
    // more of its own colour and reads less like a wash of the sky.
    let k = 0.5 * (k0 + water_fresnel());
    let _ = (x, y);
    let base = if look.dusk > 0.0 && matches!(kind, map::WaterKind::Sea | map::WaterKind::Lagoon) {
        palette::mix(base, palette::rgb(0x3a, 0x5c, 0xf0), 0.72 * look.dusk * (1.0 - look.cloud))
    } else {
        base
    };
    let day = palette::mix(base, look.tint, k);
    // B64: at night the water is dark and carries the sky's colour, not the
    // saturated day blue (the ambient light alone left it glowing cyan).
    // B99d: but it stays *water*: at 0.58 of the day's brightness a night sea
    // was a near-black void with a few white specks. The sea keeps a fifth more
    // light and takes more of the sky's own colour, so it reads as water under
    // a night sky (the moon's path on it is the water overlay's business).
    let n = look.night_q as f32 / 16.0;
    if n <= 0.0 {
        return day;
    }
    let sky = palette::mix(day, look.tint, 0.66 * n);
    // B99c round 2: a shallow lagoon under a storm sky still carries light.
    if kind == map::WaterKind::Lagoon {
        let sky = palette::mix(day, look.tint, 0.42 * n);
        return palette::shade(sky, 1.0 - 0.40 * n);
    }
    // The night sea keeps a moonlit blue so it is never a black plate.
    palette::mix(palette::shade(sky, 1.0 - 0.28 * n), palette::rgb(0x34, 0x58, 0xa0), 0.42 * n)
}

/// What the water overlay paints with (B87): a framebuffer, or a recorder that
/// keeps the strokes instead, so a tick can tell which tiles' ripples moved.
pub trait WaterInk {
    fn line(&mut self, a: (f32, f32), b: (f32, f32), c: Color);
    /// A line of alpha-blended pixels (the glints fade over the water).
    fn line_cov(&mut self, a: (f32, f32), b: (f32, f32), c: Color, cov: f32);
    fn put_blended(&mut self, x: i32, y: i32, c: Color, cov: f32);
}

impl WaterInk for Framebuffer {
    #[inline]
    fn line(&mut self, a: (f32, f32), b: (f32, f32), c: Color) {
        Framebuffer::line(self, a, b, c);
    }
    #[inline]
    fn line_cov(&mut self, a: (f32, f32), b: (f32, f32), c: Color, cov: f32) {
        if cov >= 1.0 {
            Framebuffer::line(self, a, b, c);
        } else {
            Framebuffer::line_blended(self, a, b, c, cov);
        }
    }
    #[inline]
    fn put_blended(&mut self, x: i32, y: i32, c: Color, cov: f32) {
        Framebuffer::put_blended(self, x, y, c, cov);
    }
}

/// One stroke of a tile's ripples as the framebuffer would draw it: the
/// rounded end points of a line (a blended dot has both ends the same), its
/// colour and its coverage.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stroke {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
    pub c: Color,
    pub cov: f32,
    /// A blended dot (`put_blended`) rather than a line.
    pub dot: bool,
}

impl Stroke {
    /// The pixels the stroke can touch (a Bresenham line stays inside its end points).
    /// Paint it, exactly as `water_overlay` would have.
    #[inline]
    pub fn paint(&self, fb: &mut Framebuffer) {
        if self.dot {
            fb.put_blended(self.x0, self.y0, self.c, self.cov);
        } else if self.cov < 1.0 {
            fb.line_blended(
                (self.x0 as f32, self.y0 as f32),
                (self.x1 as f32, self.y1 as f32),
                self.c,
                self.cov,
            );
        } else {
            fb.line(
                (self.x0 as f32, self.y0 as f32),
                (self.x1 as f32, self.y1 as f32),
                self.c,
            );
        }
    }

    /// B171 r3: paint only the pixels where the static layer still shows the
    /// water tile itself (its painter key `key`). The strokes are drawn over the
    /// finished plane, so a tree crown, a wall or a bridge deck standing in
    /// front of the water (a later, higher key) would otherwise be streaked.
    /// Same pixels and blends as [`Self::paint`] everywhere else.
    pub fn paint_open(&self, fb: &mut Framebuffer, depth: &[u16], w: usize, key: u16) {
        let h = if w == 0 { 0 } else { depth.len() / w };
        let mut put = |fb: &mut Framebuffer, x: i32, y: i32| {
            if x < 0 || y < 0 || x as usize >= w || y as usize >= h || depth[y as usize * w + x as usize] != key {
                return;
            }
            if self.dot || self.cov < 1.0 {
                fb.put_blended(x, y, self.c, self.cov);
            } else {
                fb.put(x, y, self.c);
            }
        };
        if self.dot {
            put(fb, self.x0, self.y0);
            return;
        }
        let (x0, y0, x1, y1) = (self.x0, self.y0, self.x1, self.y1);
        let dx = (x1 - x0).abs();
        let dy = -(y1 - y0).abs();
        let sx = if x0 < x1 { 1 } else { -1 };
        let sy = if y0 < y1 { 1 } else { -1 };
        let mut err = dx + dy;
        let (mut x, mut y) = (x0, y0);
        loop {
            put(fb, x, y);
            if x == x1 && y == y1 {
                break;
            }
            let e2 = 2 * err;
            if e2 >= dy {
                err += dy;
                x += sx;
            }
            if e2 <= dx {
                err += dx;
                y += sy;
            }
        }
    }

    pub fn bounds(&self) -> crate::framebuffer::Rect {
        crate::framebuffer::Rect::new(
            self.x0.min(self.x1),
            self.y0.min(self.y1),
            self.x0.max(self.x1) + 1,
            self.y0.max(self.y1) + 1,
        )
    }
}

/// The most strokes one tile draws (B89: crests, glitter, surf, a dimple).
const MAX_STROKES: usize = 32;

/// A tile's strokes.
#[derive(Clone, Copy, Debug, Default)]
pub struct TilePrims {
    n: u8,
    s: [Option<Stroke>; MAX_STROKES],
}

/// B101: two tiles' strokes are the same when their used strokes are; the
/// derived comparison also walked every empty slot of the 14.
impl PartialEq for TilePrims {
    fn eq(&self, o: &Self) -> bool {
        self.n == o.n && self.s[..self.n as usize] == o.s[..o.n as usize]
    }
}

impl TilePrims {
    /// Forget the strokes (the slots are overwritten as new ones arrive).
    #[inline]
    pub fn clear(&mut self) {
        self.n = 0;
    }

    fn push(&mut self, st: Stroke) {
        if (self.n as usize) < MAX_STROKES {
            self.s[self.n as usize] = Some(st);
            self.n += 1;
        }
    }
    pub fn iter(&self) -> impl Iterator<Item = &Stroke> {
        self.s[..self.n as usize].iter().flatten()
    }
    pub fn contains(&self, p: &Stroke) -> bool {
        self.iter().any(|q| q == p)
    }
}

impl WaterInk for TilePrims {
    fn line(&mut self, a: (f32, f32), b: (f32, f32), c: Color) {
        self.push(Stroke {
            x0: a.0.round() as i32,
            y0: a.1.round() as i32,
            x1: b.0.round() as i32,
            y1: b.1.round() as i32,
            c,
            cov: 1.0,
            dot: false,
        });
    }
    fn line_cov(&mut self, a: (f32, f32), b: (f32, f32), c: Color, cov: f32) {
        self.push(Stroke {
            x0: a.0.round() as i32,
            y0: a.1.round() as i32,
            x1: b.0.round() as i32,
            y1: b.1.round() as i32,
            c,
            cov,
            dot: false,
        });
    }
    fn put_blended(&mut self, x: i32, y: i32, c: Color, cov: f32) {
        self.push(Stroke { x0: x, y0: y, x1: x, y1: y, c, cov, dot: true });
    }
}

/// A hashed 0..1 value for one tile, slot and salt.
#[inline]
fn th(x: i32, y: i32, slot: u32, salt: u32) -> f32 {
    tex::hash2(x.wrapping_mul(7).wrapping_add(slot as i32 * 1013), y.wrapping_mul(5).wrapping_add(slot as i32 * 17), salt)
}

/// Where a repeating life of `period` old frames stands at phase `f`, shifted
/// by `off` (0..1): the position in it (0..1) and the cycle number, wrapped
/// to the loop so a stroke re-rolled each cycle still closes the loop
/// (every period divides [`WATER_PHASE`]).
#[inline]
fn life(f: f32, period: f32, off: f32) -> (f32, i32) {
    let t = f / period + off;
    let n = t.floor();
    let cycles = ((WATER_PHASE / period).round() as i32).max(1);
    (t - n, (n as i32).rem_euclid(cycles))
}

/// A glint's brightness over `phi` of its life, in three steps (a stroke that
/// fades smoothly would change every tick and cost a repaint each time).
/// 0 outside the `on` part of the life.
#[inline]
fn glint_level(phi: f32, on: f32) -> f32 {
    if phi >= on {
        return 0.0;
    }
    let w = phi / on;
    let tri = 1.0 - (2.0 * w - 1.0).abs();
    (tri * 3.0).ceil() / 3.0
}

/// The strokes of open water (B89): long irregular crests that fade in and
/// out where they stand, the sun's (or moon's) glitter, a surf line lapping at
/// every coast, and rain dimples. Each stroke has its own period and its own
/// place per cycle, so nothing repeats on a grid.
#[allow(clippy::too_many_arguments)]
fn open_water<F: WaterInk>(
    fb: &mut F,
    map: &TileMap,
    look: &WaterLook,
    kind: map::WaterKind,
    x: i32,
    y: i32,
    p: &[Pt; 4],
    hi: Color,
    k: f32,
    f: f32,
    mid: (f32, f32),
    rapids: Color,
    coast: Option<Coast>,
) {
    let s = dd() as f32;
    // A point of the tile diamond at (u, v).
    let pt = |u: f32, v: f32| -> (f32, f32) {
        (
            p[0].0 * (1.0 - u) * (1.0 - v) + p[1].0 * u * (1.0 - v) + p[2].0 * u * v + p[3].0 * (1.0 - u) * v,
            p[0].1 * (1.0 - u) * (1.0 - v) + p[1].1 * u * (1.0 - v) + p[2].1 * u * v + p[3].1 * (1.0 - u) * v,
        )
    };
    let chop = look.chop.clamp(0.0, 1.0);
    // How lively this kind of water is.
    let c = match kind {
        map::WaterKind::Sea => 0.40 + 0.60 * chop,
        map::WaterKind::Lagoon => 0.30 + 0.30 * chop,
        map::WaterKind::Lake => 0.30 + 0.34 * chop,
        _ => 0.10 + 0.20 * chop,
    };
    let veil = 1.0 - 0.40 * look.cloud;
    let amp = (0.50 + 0.50 * k) * veil;
    // Glitter: how much of the sun's (or moon's) path this tile is in.
    let dxs = (mid.0 - look.glint_x).abs();
    let sigma = (150.0 + (mid.1 - 260.0).max(0.0) * 0.32) * look.glint_w.clamp(0.25, 2.0);
    let u0 = (1.0 - (dxs / (2.4 * sigma)).powi(2)).max(0.0);
    let path = glint_path(look, mid);
    // B92: at night the lit quay and the lamps along it lie in the harbour
    // water as short broken amber streaks.
    if k < 0.40 && matches!(kind, map::WaterKind::Sea | map::WaterKind::Lagoon) {
        for (side, (dx, dy)) in [(-1, 0), (1, 0), (0, -1), (0, 1)].into_iter().enumerate() {
            let n = map.at(x + dx, y + dy);
            if !matches!(n.kind, Kind::Road | Kind::Paved | Kind::Sidewalk | Kind::Bridge) {
                continue;
            }
            let sl = side as u32;
            for j in 0..2u32 {
                if th(x, y, sl * 2 + j, 0xF1) > 0.80 {
                    continue;
                }
                let period = [10.0, 12.0, 15.0][(th(x, y, sl * 2 + j, 0xF2) * 3.0) as usize % 3];
                let (phi, _) = life(f, period, th(x, y, sl * 2 + j, 0xF3));
                let q = glint_level(phi, 0.8);
                if q <= 0.0 {
                    continue;
                }
                let a = 0.2 + 0.6 * th(x, y, sl * 2 + j, 0xF4);
                let o = 0.10 + 0.18 * th(x, y, sl * 2 + j, 0xF5);
                let (u, v) = match side {
                    0 => (o, a),
                    1 => (1.0 - o, a),
                    2 => (a, o),
                    _ => (a, 1.0 - o),
                };
                let (cx, cy) = pt(u, v);
                let w = 2.0 + 3.0 * th(x, y, sl * 2 + j, 0xF6);
                let amber = palette::rgb(0xff, 0xc8, 0x70);
                for r in 0..3 {
                    let ry = cy + r as f32 * 2.0;
                    let ww = (w - r as f32 * 0.7).max(1.0);
                    fb.line_cov((cx - ww, ry), (cx + ww, ry), amber, (0.42 - 0.11 * r as f32) * q);
                }
            }
        }
    }
    // Deep night: only the moon's path glitters; the rest of the sea is still.
    if k < 0.2 && path < 0.05 {
        return;
    }
    // B136: the path itself. Under the sun or the moon the surface carries a
    // faint, broken sheet of light (three pale rows a tile, each wave-torn and
    // twinkling on its own clock) so the sparkles read as one road of light, not
    // confetti. Calm water keeps it nearly whole; a chop tears it up.
    if path > 0.12 {
        let half = (p[1].0 - p[3].0).abs() * 0.42;
        // B136b: two broad rows a tile, not three hairs: each is two pixel rows
        // (the lower one fainter), further apart and longer, so the path reads as
        // a road of light at phone size.
        for r in 0..2u32 {
            if th(x, y, r, 0xC8) < 0.22 + 0.50 * chop {
                continue;
            }
            let period = [9.0, 13.0][(th(x, y, r, 0xC9) * 2.0) as usize % 2];
            let (phi, _) = life(f, period, th(x, y, r, 0xCA));
            let q = glint_level(phi, 0.8);
            if q <= 0.0 {
                continue;
            }
            let cy = mid.1 + (r as f32 - 0.5) * 7.0 * s + (th(x, y, r, 0xCB) - 0.5) * 2.0 * s;
            let w = half * (0.55 + 0.45 * u0 * th(x, y, r, 0xCC));
            let cx = mid.0 + (th(x, y, r, 0xCD) - 0.5) * half * 0.6;
            let ink = (0.16 + 0.22 * path) * q * veil.max(0.5);
            fb.line_cov((cx - w, cy), (cx + w, cy), look.glint_c, ink * 1.15);
            fb.line_cov((cx - w * 0.92, cy + 1.0), (cx + w * 0.92, cy + 1.0), look.glint_c, ink * 0.60);
        }
    }
    // --- crests ---------------------------------------------------------
    const PERIODS: [f32; 6] = [12.0, 15.0, 20.0, 24.0, 30.0, 40.0];
    for slot in 0..3u32 {
        if th(x, y, slot, 0xA0) > c * (0.62 - 0.14 * slot as f32) + path * 0.9 {
            continue;
        }
        let period = PERIODS[(th(x, y, slot, 0xA1) * 6.0) as usize % 6];
        let (phi, n) = life(f, period, th(x, y, slot, 0xA2));
        let q = glint_level(phi, 0.60);
        if q <= 0.0 {
            continue;
        }
        let hh = |salt: u32| tex::hash2(x.wrapping_mul(13).wrapping_add(slot as i32 * 101), y.wrapping_mul(7).wrapping_add(n * 29), salt);
        let (ua, va) = (0.14 + 0.72 * hh(0xB1), 0.14 + 0.72 * hh(0xB2));
        // Mostly flat dashes like the baked wave marks, some along the tile axes.
        let dk = hh(0xB3);
        let (dx, dy) = if dk < 0.15 {
            (1.0, 0.5)
        } else if dk < 0.30 {
            (1.0, -0.5)
        } else {
            (1.0, 0.0)
        };
        let mut len = (1.8 + hh(0xB4) * (2.6 + 3.4 * c)) * s;
        let (mut col, mut cov) = (hi, (0.82 * q * amp * (1.0 + 0.6 * path)).min(1.0));
        // Whitecaps in a gale: long and white.
        if (hh(0xB5) < (chop - 0.68).max(0.0) * 2.6 + 0.012 + (chop - 0.30).max(0.0) * 0.25) && matches!(kind, map::WaterKind::Sea) {
            col = palette::mix(rapids, hi, 0.25);
            cov = 0.92 * q;
            len *= 1.5;
        } else if path > 0.05 {
            col = palette::mix(col, look.glint_c, (path * 1.4).min(0.8));
        }
        let (cx, cy) = pt(ua, va);
        let drift = phi * 1.5 * s;
        let (cx, cy) = (cx + dx * drift, cy + dy * drift * 0.5);
        fb.line_cov(
            (cx - dx * len * 0.5, cy - dy * len * 0.5),
            (cx + dx * len * 0.5, cy + dy * len * 0.5),
            col,
            cov,
        );
        // The trough under it: a shorter, darker line one pixel below.
        if cov < 0.9 {
            fb.line_cov(
                (cx - dx * len * 0.3, cy - dy * len * 0.3 + s),
                (cx + dx * len * 0.35, cy + dy * len * 0.35 + s),
                palette::rgb(0x0c, 0x3a, 0x6a),
                0.20 * q * veil,
            );
        }
    }
    // --- glitter: a shimmering streak under the sun, a few sparkles anywhere --
    // B92: not confetti. Inside the path the glints are long horizontal dashes
    // (longest on the path's axis, shorter at its edges), each with a faint
    // longer line under it, twinkling through three steps; outside it only the
    // odd short sparkle.
    let sparkle = path * 1.0 + 0.06 * k * veil * c;
    if sparkle > 0.01 {
        const GP: [f32; 5] = [4.0, 5.0, 6.0, 8.0, 10.0];
        let axis = u0 * u0;
        let slots = if path > 0.6 { 3u32 } else { 2 };
        for slot in 0..slots {
            if th(x, y, slot, 0xC0) > sparkle {
                continue;
            }
            let period = GP[(th(x, y, slot, 0xC1) * 5.0) as usize % 5];
            let (phi, n) = life(f, period, th(x, y, slot, 0xC2));
            let q = glint_level(phi, 0.55);
            if q <= 0.0 {
                continue;
            }
            let hh = |salt: u32| tex::hash2(x.wrapping_mul(17).wrapping_add(slot as i32 * 59), y.wrapping_mul(11).wrapping_add(n * 31), salt);
            let (cx, cy) = pt(0.10 + 0.80 * hh(0xC3), 0.10 + 0.80 * hh(0xC4));
            let col = if path > 0.05 { look.glint_c } else { hi };
            let long = (3.0 + 15.0 * path * (0.3 + 0.7 * axis) * (0.4 + 0.9 * hh(0xC5))).round();
            let w = (s * 1.5 + long - 1.0).max(2.0);
            let (x0, x1) = (cx - w * 0.5, cx + w * 0.5);
            let vis = veil.max(0.5);
            fb.line_cov((x0, cy), (x1, cy), col, (0.60 + 0.40 * q) * vis);
            if path > 0.3 && q > 0.6 {
                fb.line_cov((x0 + w * 0.25, cy - 1.0), (x1 - w * 0.25, cy - 1.0), col, 0.55 * q * vis);
            }
        }
    }
    // --- surf: a foam line crawling in along the smooth coast -------------
    if k > 0.2 && matches!(kind, map::WaterKind::Sea | map::WaterKind::Lagoon | map::WaterKind::Lake) {
        if let Some(coast) = coast {
            if !coast.hard {
                let sc = |u: f32, v: f32| coast_raw(&coast, u, v);
                // A lake laps gently: one slow line a tile, a bit softer.
                let (slots, lap) = if kind == map::WaterKind::Lake { (1u32, 0.65f32) } else { (2u32, 1.0f32) };
                for slot in 0..slots {
                    let period = [20.0, 24.0, 30.0][(th(x, y, slot, 0xD0) * 3.0) as usize % 3];
                    let (phi, cyc) = life(f, period, th(x, y, slot, 0xD1));
                    // In from the open water to the wash line, fading in then out.
                    let q = glint_level(phi, 0.85);
                    if q <= 0.0 {
                        continue;
                    }
                    let hh = |salt: u32| {
                        tex::hash2(
                            x.wrapping_mul(19).wrapping_add(slot as i32 * 71),
                            y.wrapping_mul(23).wrapping_add(cyc * 37),
                            salt,
                        )
                    };
                    let (mut u, mut v) = (0.1 + 0.8 * hh(0xD2), 0.1 + 0.8 * hh(0xD3));
                    // The wash line this far from the coast: a pass of Newton
                    // steps puts the point on the contour s = -o.
                    let o = 0.15 + 0.30 * (1.0 - (phi * 8.0).floor() / 8.0);
                    let e = 0.04;
                    for _ in 0..2 {
                        let s0 = sc(u, v);
                        let gu = (sc(u + e, v) - sc(u - e, v)) / (2.0 * e);
                        let gv = (sc(u, v + e) - sc(u, v - e)) / (2.0 * e);
                        let g2 = (gu * gu + gv * gv).max(0.05);
                        u -= (s0 + o) * gu / g2;
                        v -= (s0 + o) * gv / g2;
                    }
                    let (gu, gv) = {
                        let gu = sc(u + e, v) - sc(u - e, v);
                        let gv = sc(u, v + e) - sc(u, v - e);
                        let l = (gu * gu + gv * gv).sqrt().max(1e-4);
                        (gu / l, gv / l)
                    };
                    if !(0.02..0.98).contains(&u) || !(0.02..0.98).contains(&v) {
                        continue;
                    }
                    let half = 0.10 + 0.12 * hh(0xD4);
                    let (p0, p1) = (pt(u + gv * half, v - gu * half), pt(u - gv * half, v + gu * half));
                    let col = palette::mix(rapids, hi, 0.30);
                    fb.line_cov(p0, p1, col, 0.80 * lap * q * (0.55 + 0.45 * k));
                }
            }
        }
    }
    // --- rain dimples -----------------------------------------------------
    if look.rain > 0.04 {
        let (phi, n) = life(f, 6.0, th(x, y, 0, 0xE0));
        if th(x, y, 0, 0xE1) < look.rain * 0.9 && phi < 0.5 {
            let (cx, cy) = pt(0.15 + 0.7 * tex::hash2(x, y.wrapping_add(n * 3), 0xE2), 0.15 + 0.7 * tex::hash2(x.wrapping_add(n * 5), y, 0xE3));
            let r = if phi < 0.25 { 1.0 } else { 2.0 } * s * 0.5;
            fb.line_cov((cx - r, cy), (cx + r, cy), hi, 0.55 * veil);
        }
    }
}

/// B136: every standing field edge (hedge, rail fence, dry-stone wall) as
/// shadow-casting posts `(screen x, screen y, height px, solidity)`, one every
/// two pixels along it, in the order the shadow plane wants them.
pub fn field_edge_posts(map: &TileMap, cam: &Camera, out: &mut Vec<(f32, f32, f32, f32)>) {
    let pair = Pair::of(map);
    for y in 0..map.h as i32 {
        for x in 0..map.w as i32 {
            if map.at(x, y).kind != Kind::Field {
                continue;
            }
            let biome = pair.at(map, x, y).biome;
            let edges = crate::farmland::shadow_edges(map, x, y, biome);
            if edges.is_empty() {
                continue;
            }
            let t = map.at(x, y);
            let dz = map.soft_dz(x, y);
            let lv = [0, 1, 2, 3].map(|i| t.corner[i] as f32 + dz[i] as f32 / crate::iso::height_unit() as f32);
            let p = cam.corners(x, y, lv);
            for (a, b, h, solid) in edges {
                let (pa, pb) = (p[a], p[b]);
                let len = ((pb.0 - pa.0).powi(2) + (pb.1 - pa.1).powi(2)).sqrt();
                let n = (len / 2.0).ceil().max(1.0) as i32;
                for k in 0..=n {
                    let t = k as f32 / n as f32;
                    out.push((pa.0 + (pb.0 - pa.0) * t, pa.1 + (pb.1 - pa.1) * t, h, solid));
                }
            }
        }
    }
}

/// B136: how much of the sun's (or moon's) glitter path a point at screen
/// `mid` lies in, 0..=1 (`look.glint` already folds in the body's height, the
/// moon's phase and the cloud cover: zero when the moon is down or overcast).
pub fn glint_path(look: &WaterLook, mid: (f32, f32)) -> f32 {
    if look.glint <= 0.0 {
        return 0.0;
    }
    let dxs = (mid.0 - look.glint_x).abs();
    let sigma = (150.0 + (mid.1 - 260.0).max(0.0) * 0.32) * look.glint_w.clamp(0.25, 2.0);
    let u0 = (1.0 - (dxs / (2.4 * sigma)).powi(2)).max(0.0);
    look.glint * u0 * u0
}

/// The flowing surface on top of the static water, drawn per visible water tile
/// (B21 item 3): rivers carry a scrolling highlight along the downhill
/// direction, lakes shimmer, the sea has wave lines rolling in, the beach gets
/// a breaking foam line.
pub fn water_overlay<F: WaterInk>(
    fb: &mut F,
    cam: &Camera,
    map: &TileMap,
    look: &WaterLook,
    x: i32,
    y: i32,
) {
    water_overlay_c(fb, cam, map, look, x, y, None, None)
}

/// The smooth coast around tile `(x, y)` as the surf wants it (none where the
/// coast keeps a straight edge). The scene keeps these per water tile, so a
/// tick does not blur the land mask of every tile again.
pub(crate) fn coast_for(map: &TileMap, x: i32, y: i32) -> Option<Coast> {
    coast_of(map, x, y).map(|c| c.0).filter(|c| !c.hard)
}

/// [`water_overlay`] with the tile's coast already worked out (`Some(None)` =
/// no coast near this tile).
pub(crate) fn water_overlay_c<F: WaterInk>(
    fb: &mut F,
    cam: &Camera,
    map: &TileMap,
    look: &WaterLook,
    x: i32,
    y: i32,
    pre: Option<Option<Coast>>,
    ground: Option<&'static Ground>,
) {
    if !look.anim {
        return;
    }
    let kind = map.water_kind(x, y);
    if kind == map::WaterKind::None {
        return;
    }
    let t = map.at(x, y);
    let level = t.corner[0] as f32;
    let p = cam.corners(x, y, t.corner.map(|c| c as f32));
    let f = look.phase.rem_euclid(WATER_PHASE);
    // Highlights fade with the light: at night only a faint moon glint is left.
    let k = look.brightness.clamp(0.0, 1.0);
    // D66: the land's own highlight (a desert rapid is bleached white, a polar
    // one is pale ice blue).
    let pair = Pair::of(map);
    // B101: the land that owns the tile never changes between ticks, and
    // finding it walks a noise field; the scene keeps it per water tile.
    let owner = match ground {
        Some(g) => g,
        None => pair.at(map, x, y),
    };
    let rapids = owner.rapids;
    let hi = palette::mix(look.tint, rapids, 0.22 + 0.45 * k);
    // B64: at night the ripple crests are a faint glint, not cyan streaks.
    let dim = 0.30 + 0.70 * ((k - 0.2) / 0.6).clamp(0.0, 1.0);
    let hi = palette::shade(hi, dim);
    let h = map.tile_hash(x, y);
    // The middle of the tile, in screen space.
    let (mx, my) = ((p[0].0 + p[2].0) * 0.5, (p[0].1 + p[2].1) * 0.5);
    // B46b: a frozen lake cracks instead of rippling.
    if let Some(ice) = owner.ice {
        if matches!(kind, map::WaterKind::Lake | map::WaterKind::Pond) {
            let hsh = map.tile_hash(x, y);
            if hsh > 0.45 {
                let a = (hsh * 9.0).fract() * std::f32::consts::TAU;
                let len = 7.0 + 9.0 * (1.0 - hsh);
                let cx = mx + (hsh - 0.5) * 14.0 * dd() as f32;
                let cy = my + ((hsh * 3.0).fract() - 0.5) * 6.0 * dd() as f32;
                fb.line(
                    (cx, cy),
                    (cx + a.cos() * len, cy + a.sin() * len * 0.5),
                    ice[1],
                );
                // A pale scuff either side of the crack, so it reads as ice.
                fb.put_blended(
                    (cx + a.cos() * len * 0.5) as i32,
                    (cy + a.sin() * len * 0.25 - 1.0) as i32,
                    palette::shade(ice[0], 1.05),
                    0.5,
                );
            }
            return;
        }
    }
    match kind {
        map::WaterKind::River => {
            // B171: the current. The map knows each tile's downstream
            // direction and speed (fast mid-channel, slow at the banks); an
            // old map without it falls back to the downhill neighbour.
            let fl = map.river_flow(x, y).unwrap_or_else(|| {
                let mut best = (0.0f32, 0.0f32);
                let mut lowest = level;
                for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                    let n = map.at(x + dx, y + dy);
                    if n.is_water() && (n.corner[0] as f32) < lowest {
                        lowest = n.corner[0] as f32;
                        best = (dx as f32, dy as f32);
                    }
                }
                if best == (0.0, 0.0) {
                    best = (1.0, 0.0);
                }
                (best.0, best.1, 0.8)
            });
            let pt = |u: f32, v: f32| -> (f32, f32) {
                (
                    p[0].0 * (1.0 - u) * (1.0 - v) + p[1].0 * u * (1.0 - v) + p[2].0 * u * v + p[3].0 * (1.0 - u) * v,
                    p[0].1 * (1.0 - u) * (1.0 - v) + p[1].1 * u * (1.0 - v) + p[2].1 * u * v + p[3].1 * (1.0 - u) * v,
                )
            };
            let (fx, fy, speed) = fl;
            let (qx, qy) = (-fy, fx);
            let bright = palette::mix(hi, rapids, 0.6);
            let dark = palette::shade(pair.water(map, x, y, 1), 0.70 * dim);
            let veil = 1.0 - 0.40 * look.cloud;
            let fast = speed > 0.62;
            // Streaks of light slide downstream and *bend with the channel*:
            // a head carried along this tile's current, then a tail traced
            // back through the neighbouring tiles' currents. Fast water in
            // mid-channel gets brisk streaks, the slow banks lazy ones.
            let streaks = if fast { 3 } else { 2 };
            // Two tones: a pale core with a bluer halo a pixel below it.
            let core = palette::mix(bright, palette::rgb(0xff, 0xff, 0xff), 0.5);
            for i in 0..streaks as u32 {
                let period = if fast { [10.0, 13.0, 17.0][i as usize % 3] } else { [24.0, 32.0][i as usize % 2] };
                let (phi, _) = life(f, period, th(x, y, i, 0x62));
                let lane = (th(x, y, i, 0x63) - 0.5) * 0.7;
                let t = (phi - 0.5) * 1.5;
                let fade = (std::f32::consts::PI * phi).sin().max(0.0);
                let (mut u, mut v) = (0.5 + fx * t + qx * lane, 0.5 + fy * t + qy * lane);
                // Strokes stay inside their own tile: two tiles' translucent
                // strokes never overlap, so the draw order cannot matter.
                if !(0.03..0.97).contains(&u) || !(0.03..0.97).contains(&v) {
                    continue;
                }
                let seg = 0.16 + 0.05 * th(x, y, i, 0x64);
                let mut prev = pt(u, v);
                let mut here = river_at(map, x as f32 + u, y as f32 + v);
                for si in 0..3 {
                    let Some((dx, dy, sp)) = here else { break };
                    u -= dx * seg;
                    v -= dy * seg;
                    if !(0.03..0.97).contains(&u) || !(0.03..0.97).contains(&v) {
                        break;
                    }
                    let nxt = pt(u, v);
                    let nw = river_at(map, x as f32 + u, y as f32 + v);
                    if nw.is_none() {
                        break;
                    }
                    let taper = 1.0 - 0.25 * si as f32;
                    let cov = taper * fade * veil * (0.25 + 0.75 * k) * (0.75 + 0.25 * sp);
                    fb.line_cov((prev.0, prev.1 + 1.0), (nxt.0, nxt.1 + 1.0), hi, 0.60 * cov);
                    fb.line_cov(prev, nxt, if si == 0 { core } else { bright }, 0.95 * cov);
                    if si == 0 {
                        // The head is two pixels thick: a crest, not a hair.
                        fb.line_cov((prev.0 + 1.0, prev.1), (nxt.0 + 1.0, nxt.1), core, 0.5 * cov);
                    }
                    prev = nxt;
                    here = nw;
                }
            }
            // Eddies: a pier or bridge stands in the stream; behind it the
            // water curls into a slow swirl of foam, with a short wake trailing.
            for (dx, dy) in [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)] {
                if map.at(x + dx, y + dy).kind != Kind::Bridge {
                    continue;
                }
                // The downstream side of the bridge only.
                if (dx as f32 * fx + dy as f32 * fy) > -0.2 {
                    continue;
                }
                let (cu, cv) = (0.5 + dx as f32 * 0.16 + fx * 0.14, 0.5 + dy as f32 * 0.16 + fy * 0.14);
                let (phi, _) = life(f, 30.0, 0.0);
                for j in 0..7u32 {
                    let a = (phi + j as f32 / 7.0) * std::f32::consts::TAU;
                    // A swirl: the ring tightens toward its tail.
                    let r = 0.20 * (1.0 - 0.55 * j as f32 / 7.0);
                    let (eu, ev) = (cu + a.cos() * r, cv + a.sin() * r);
                    if !(0.03..0.97).contains(&eu) || !(0.03..0.97).contains(&ev) {
                        continue;
                    }
                    let q = pt(eu, ev);
                    let fade = 1.0 - 0.6 * j as f32 / 7.0;
                    fb.put_blended(q.0.round() as i32, q.1.round() as i32, rapids, 0.85 * fade * veil * (0.3 + 0.7 * k));
                    fb.put_blended(q.0.round() as i32 + 1, q.1.round() as i32, rapids, 0.45 * fade * veil * (0.3 + 0.7 * k));
                }
                // The wake: a pale V streaming away downstream.
                let w0 = (0.5 + dx as f32 * 0.30, 0.5 + dy as f32 * 0.30);
                let (qa, qb) = (-(dy as f32), dx as f32);
                for side in [-1.0f32, 1.0] {
                    let (u1, v1) = (w0.0 + fx * 0.30 + qa * 0.12 * side, w0.1 + fy * 0.30 + qb * 0.12 * side);
                    if (0.03..0.97).contains(&u1) && (0.03..0.97).contains(&v1) && (0.03..0.97).contains(&w0.0) && (0.03..0.97).contains(&w0.1) {
                        fb.line_cov(pt(w0.0, w0.1), pt(u1, v1), rapids, 0.55 * veil * (0.3 + 0.7 * k));
                    }
                }
            }
            // Where the river runs into a lake or the sea the water churns:
            // pale foam flecks drifting out over the meeting.
            for (dx, dy) in [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)] {
                let nk = map.water_kind(x + dx, y + dy);
                if !matches!(nk, map::WaterKind::Lake | map::WaterKind::Sea | map::WaterKind::Lagoon) {
                    continue;
                }
                for j in 0..4u32 {
                    let (phi, n) = life(f, 18.0, th(x, y, j, 0x91));
                    let fade = (std::f32::consts::PI * phi).sin().max(0.0);
                    let hh = |salt: u32| tex::hash2(x.wrapping_mul(7).wrapping_add(j as i32 * 29), y.wrapping_mul(5).wrapping_add(n * 13), salt);
                    let (qa, qb) = (-(dy as f32), dx as f32);
                    let along = 0.5 + 0.1 * phi;
                    let side = (hh(0x92) - 0.5) * 0.9;
                    let q = pt(0.5 + dx as f32 * 0.5 * along + qa * side * 0.5 + 0.0, 0.5 + dy as f32 * 0.5 * along + qb * side * 0.5);
                    fb.put_blended(q.0.round() as i32, q.1.round() as i32, rapids, 0.6 * fade * veil * (0.4 + 0.6 * k));
                }
            }
            // B136: a river under the moon (or the sun) catches a few broken
            // glints too, as a pond does. B136b: broad ones (two pixel rows),
            // not 1 px hairs.
            let path = glint_path(look, (mx, my));
            let s = dd() as f32;
            if path > 0.08 {
                for i in 0..2u32 {
                    if th(x, y, i, 0x71) > path * 0.9 {
                        continue;
                    }
                    let period = [7.0, 10.0][(th(x, y, i, 0x72) * 2.0) as usize % 2];
                    let (phi, n) = life(f, period, th(x, y, i, 0x73));
                    let q = glint_level(phi, 0.55);
                    if q <= 0.0 {
                        continue;
                    }
                    let hh = |salt: u32| tex::hash2(x.wrapping_mul(7).wrapping_add(i as i32 * 43), y.wrapping_mul(5).wrapping_add(n * 19), salt);
                    let (cx, cy) = pt(0.15 + 0.7 * hh(0x74), 0.15 + 0.7 * hh(0x75));
                    let w = 3.0 * s + 9.0 * path * (0.4 + 0.6 * hh(0x76));
                    let ink = (0.55 + 0.4 * q) * veil.max(0.5);
                    fb.line_cov((cx - w * 0.5, cy), (cx + w * 0.5, cy), look.glint_c, ink);
                    fb.line_cov((cx - w * 0.45, cy + 1.0), (cx + w * 0.45, cy + 1.0), look.glint_c, ink * 0.55);
                }
            }
            // A waterfall: white water down the face where the surface steps.
            if map.is_rapid(x, y) && (h * 5.0 + f) as i32 % 2 == 0 {
                fb.line(
                    (mx - 4.0 * dd() as f32, my - 2.0 * dd() as f32),
                    (mx + 4.0 * dd() as f32, my + 2.0 * dd() as f32),
                    rapids,
                );
            }
        }
        map::WaterKind::Sea
        | map::WaterKind::Lagoon
        | map::WaterKind::Lake
        | map::WaterKind::Pond => {
            let coast = match pre {
                Some(c) => c,
                None => coast_for(map, x, y),
            };
            open_water(fb, map, look, kind, x, y, &p, hi, k, f, (mx, my), rapids, coast)
        }
        _ => {}
    }
}


/// B171: the river's current at a point in tile space (bilinear between the
/// tile centres that carry one), or `None` off the river. `(dx, dy)` is the
/// downstream unit vector, the third value the speed 0..1.
fn river_at(map: &TileMap, fx: f32, fy: f32) -> Option<(f32, f32, f32)> {
    if map.water_kind(fx.floor() as i32, fy.floor() as i32) != map::WaterKind::River {
        return None;
    }
    let (gx, gy) = (fx - 0.5, fy - 0.5);
    let (x0, y0) = (gx.floor() as i32, gy.floor() as i32);
    let (tx, ty) = (gx - x0 as f32, gy - y0 as f32);
    let (mut sx, mut sy, mut sp, mut sw) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
    for (dx, dy, w) in [
        (0, 0, (1.0 - tx) * (1.0 - ty)),
        (1, 0, tx * (1.0 - ty)),
        (0, 1, (1.0 - tx) * ty),
        (1, 1, tx * ty),
    ] {
        if let Some((ax, ay, a)) = map.river_flow(x0 + dx, y0 + dy) {
            sx += ax * w;
            sy += ay * w;
            sp += a * w;
            sw += w;
        }
    }
    if sw <= 1e-3 {
        return None;
    }
    let len = sx.hypot(sy).max(1e-3);
    Some((sx / len, sy / len, sp / sw))
}

/// A 4×4 ordered Bayer threshold in `[0, 1)`. Two adjacent ramp steps resolved
/// through it read as a smooth gradient instead of a band.
#[inline]
fn bayer4(px: i32, py: i32) -> f32 {
    const B: [u8; 16] = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5];
    let i = (py.rem_euclid(4) * 4 + px.rem_euclid(4)) as usize;
    (B[i] as f32 + 0.5) / 16.0
}

/// The look that owns the tile at `(x, y)` (the neighbour where its tongue of
/// land is strongest). Used where the ground's *cliff* ramp is needed.
#[inline]
/// `B138_PROBE=x,y`: name every tile whose top diamond covers that screen pixel,
/// with its level and soft offsets. Diagnosis only; silent unless set.
fn probe_tile(x: i32, y: i32, t: &Tile, dz: [i8; 4], p: &[(f32, f32); 4]) {
    use std::sync::OnceLock;
    static PROBE: OnceLock<Option<(f32, f32)>> = OnceLock::new();
    let Some((px, py)) = *PROBE.get_or_init(|| {
        std::env::var("B138_PROBE").ok().and_then(|v| {
            let q: Vec<f32> = v.split(',').filter_map(|s| s.trim().parse().ok()).collect();
            (q.len() == 2).then(|| (q[0], q[1]))
        })
    }) else {
        return;
    };
    let (x0, x1) = (
        p.iter().map(|q| q.0).fold(f32::MAX, f32::min),
        p.iter().map(|q| q.0).fold(f32::MIN, f32::max),
    );
    let (y0, y1) = (
        p.iter().map(|q| q.1).fold(f32::MAX, f32::min),
        p.iter().map(|q| q.1).fold(f32::MIN, f32::max),
    );
    if px < x0 || px > x1 || py < y0 || py > y1 {
        return;
    }
    // Inside the diamond, not just its box: |dx|/half_w + |dy|/half_h <= 1 about
    // the centre.
    let (cx, cy) = ((x0 + x1) * 0.5, (y0 + y1) * 0.5);
    let hw = ((x1 - x0) * 0.5).max(0.5);
    let hh = ((y1 - y0) * 0.5).max(0.5);
    if (px - cx).abs() / hw + (py - cy).abs() / hh > 1.05 {
        return;
    }
    eprintln!(
        "TILE {x},{y} {:?} lv {:?} soft {dz:?} rows {y0:.0}..{y1:.0} cols {x0:.0}..{x1:.0}",
        t.kind, t.corner
    );
}

fn look_for_tile(map: &TileMap, x: i32, y: i32) -> &'static Ground {    let host = crate::biome::look(map.biome);
    match map.neighbour {
        Some(n) if map.biome_at(x, y) == n => crate::biome::look(n),
        _ => host,
    }
}

/// The two ramp steps a soft-ground triangle sits between, already through the
/// weather and the season, plus how far between them it is (`0` = the lower).
///
/// Water, lanes, paving and field soil are painted flat (their texture carries
/// the detail), so they come back as the same colour twice.
#[allow(clippy::too_many_arguments)]
fn top_shade(
    map: &TileMap,
    x: i32,
    y: i32,
    t: &Tile,
    tri: (usize, usize, usize),
    water: &WaterLook,
    g: &Pair,
    wx: &WeatherLook,
    season: &SeasonLook,
) -> (Color, Color, f32) {
    match t.kind {
        Kind::Water
        | Kind::Road
        | Kind::Paved
        | Kind::Sidewalk
        | Kind::Dirt
        | Kind::Gravel
        | Kind::Field
        | Kind::Bridge => {
            let c = top_colour_raw(map, x, y, t, tri, water, g);
            // Order matters (B76): the season and the weather's own marks on
            // the grass first, the snow last — a strawed winter lawn under snow
            // is white, not tan.
            let c = weatherise(
                weather_ground(seasonise(c, t, season, g.at(map, x, y).season), t, wx, x, y, map),
                t,
                wx,
                x,
                y,
            );
            (c, c, 0.0)
        }
        kind => {
            let light = triangle_light(t.corner, tri);
            let level = t.max_level();
            let jitter = (map.patch_noise(x, y) - 0.5) * 0.16 + (map.tile_hash(x, y) - 0.5) * 0.05;
            let tint = (level as f32 / map::MAX_LEVEL as f32 - 0.5) * 0.10;
            // The same index the flat path used, but kept fractional so the last
            // 40 % of a step is dithered rather than rounded away.
            let idx = 3.0 + (light + tint + jitter - 0.54) * 4.6;
            let i = idx.floor().clamp(0.0, 6.0) as usize;
            let frac = (idx - idx.floor()).clamp(0.0, 1.0);
            // A tile that steps several levels across itself has no horizontal
            // surface to speak of: its "top" is the wall of a cut, so it takes
            // the land's cliff ramp instead of the ground's (B46c). A stretched
            // sand texture is what read as a vertical smeared column.
            let (lo, hi) = if t.relief() >= 3 && !kind.is_rocky() && kind != Kind::Sand {
                let ramp = &look_for_tile(map, x, y).earth;
                (ramp[2], ramp[3])
            } else {
                (
                    g.ground(map, x, y, kind, i),
                    g.ground(map, x, y, kind, (i + 1).min(6)),
                )
            };
            (
                weatherise(
                    weather_ground(seasonise(lo, t, season, g.host.season), t, wx, x, y, map),
                    t,
                    wx,
                    x,
                    y,
                ),
                weatherise(
                    weather_ground(seasonise(hi, t, season, g.host.season), t, wx, x, y, map),
                    t,
                    wx,
                    x,
                    y,
                ),
                frac,
            )
        }
    }
}

/// The riser of a step *up* toward the viewer: the strip between a higher
/// neighbour's surface and ours. It is a cut in the ground, so a deep one is
/// drawn as a rock face with strata and a lit lip; a one-level bank keeps the
/// ground's own material. (It used to be one flat washed-ramp quad, which is
/// what put vertical smears down every hillside in the B46 review.)
#[allow(clippy::too_many_arguments)]
fn draw_riser(
    fb: &mut Framebuffer,
    a: Pt,
    b: Pt,
    c: Pt,
    d: Pt,
    step: i32,
    t: &Tile,
    works: u8,
    x: i32,
    y: i32,
    look: &Ground,
    g: &Pair,
    map: &TileMap,
    dir: Dir,
) {
    // B175 (#8): a retaining wall is coursed stone; an embankment is earth/stone in tundra/snow.
    if works >= 2 {
        let base = look.wall_stone[2];
        tex::quad_px(fb, a, b, c, d, |px, py, u, v| {
            let course = (v * 5.0).floor();
            let cf = (v * 5.0).fract();
            let stagger = if course as i32 % 2 == 0 { 0.0 } else { 0.25 };
            let joint = ((u + stagger) * 4.0).fract();
            let mut col = palette::jitter(base, tex::hash2(course as i32, (u * 4.0) as i32, 0xc1), 0.10);
            if cf < 0.14 || joint < 0.06 {
                col = palette::shade(col, 0.80);
            }
            grain(col, px, py, 0xc2)
        });
        fb.line(a, b, look.wall_stone[0]);
        return;
    }
    if works == 1 {
        let in_snow = look.biome == map::Biome::Tundra;
        if in_snow {
            let base = look.earth[2];
            tex::quad_px(fb, a, b, c, d, |px, py, _u, _v| grain(base, px, py, 0xc2));
        } else {
            let base = palette::shade(look.grass[2], 0.95);
            tex::quad_px(fb, a, b, c, d, |px, py, _u, _v| grass_px(base, px, py));
        }
        return;
    }

    let salt = ((x as u32) << 8) ^ (y as u32) ^ 0x2f;
    let (base, light) = if t.is_water() {
        (look.water_bank, look.rapids)
    } else if t.kind == Kind::Sand {
        let ramp = look.ramp(Kind::Sand);
        (ramp[2], ramp[4])
    } else if step >= 2 {
        let rock = t.kind.is_rocky();
        let ramp = if rock { &look.cliff_rock } else { &look.earth };
        (ramp[2], ramp[5])
    } else {
        let ramp = g.ground(map, x, y, t.kind, 1);
        (ramp, palette::shade(ramp, 1.22))
    };
    // The same two-faced rule the tile tops use: the +x face turns away from
    // the light, the +y face catches it. Without this every tile of a long cliff
    // shades itself and the wall reads as a patchwork.
    let face = if dir == Dir::PosX { 0.80 } else { 1.0 };
    let bands = 1.6 + step as f32 * 0.55;
    tex::quad_px(fb, a, b, c, d, |px, py, u, v| {
        let s = py as f32 / (bands * 2.2) + (u * 5.0).sin() * 0.16;
        let band = s.floor();
        let frac = s - band;
        let mut col = palette::shade(base, face * (1.0 + ((band as i32) & 1) as f32 * 0.07));
        if frac < 0.15 {
            col = palette::shade(col, 0.84);
        }
        // A dark line just under the rim, so the lip reads as an edge.
        if v < 0.06 {
            col = palette::shade(col, 0.72);
        } else if step >= 2 && v < 0.14 {
            col = palette::mix(col, light, 0.22);
        }
        grain(col, px, py, salt)
    });
    // The lit lip along the top of the cut and the shadow at its foot.
    fb.line(a, b, palette::shade(light, 0.98));
    if step >= 2 {
        fb.line(c, d, palette::shade(base, 0.62 * face));
    }
}

/// Draw one tile: faces, two shaded triangles, water/road detail, then props.
/// B173: per-tile driveway paving and dropped-kerb cuts built from `CityObj`s.
#[derive(Clone, Copy, Debug)]
pub struct DrivewayTile {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    pub surface: map::driveways::Surface,
    pub along_y: bool,
    /// The lot's level: the sprite lawn, the garage and the parked cars stand on
    /// this plane, while the drawing map may pull the ground under a lot on a
    /// hillside down to a lower, sloped one. The paving is drawn on the lot plane.
    pub level: u8,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct KerbCut {
    /// Per closed edge `0..4` (`0=-y, 1=+x, 2=+y, 3=-x`), optional `(lo, hi, surface)`.
    pub edges: [Option<(f32, f32, map::driveways::Surface)>; 4],
}

#[derive(Clone, Debug, Default)]
pub struct DrivewayLayer {
    pub w: i32,
    pub h: i32,
    pub tile_idx: Vec<u16>,
    pub tiles: Vec<DrivewayTile>,
    pub kerb_idx: Vec<u16>,
    pub kerbs: Vec<KerbCut>,
}

impl DrivewayLayer {
    pub fn build(map: &TileMap, city: &[crate::city::CityObj]) -> Self {
        let (w, h) = (map.w, map.h);
        let n = (w.max(0) * h.max(0)) as usize;
        let mut out = Self {
            w,
            h,
            tile_idx: vec![0; n],
            tiles: Vec::new(),
            kerb_idx: vec![0; n],
            kerbs: Vec::new(),
        };
        for o in city {
            if o.kind != crate::city::ObjKind::House
                || o.stage != crate::city::Stage::Finished
                || o.driveway == 0
            {
                continue;
            }
            let spec = map::driveways::DrivewaySpec::decode(o.driveway);
            if !spec.has_driveway() {
                continue;
            }
            let Some((mut x0, mut y0, mut x1, mut y1)) =
                map::driveways::drive_world_rect(o.x, o.y, o.w, o.h, o.front, spec)
            else {
                continue;
            };
            let along_y = (o.front % 2) == 1;
            // Extend across a 1-tile verge gap between lot edge and street lane if present.
            if let Some((mouth_in, face)) =
                map::driveways::mouth_tile_and_dir(o.x, o.y, o.w, o.h, o.front, spec)
            {
                let mx = mouth_in.0 + face.0;
                let my = mouth_in.1 + face.1;
                if map.in_bounds(mx, my)
                    && !map.at(mx, my).kind.is_lane()
                    && map.in_bounds(mx + face.0, my + face.1)
                    && map.at(mx + face.0, my + face.1).kind.is_lane()
                {
                    if face.0 > 0 {
                        x1 = (mx + 1) as f32;
                    } else if face.0 < 0 {
                        x0 = mx as f32;
                    } else if face.1 > 0 {
                        y1 = (my + 1) as f32;
                    } else if face.1 < 0 {
                        y0 = my as f32;
                    }
                }
            }

            let tx0 = (x0.floor() as i32).max(0);
            let ty0 = (y0.floor() as i32).max(0);
            let tx1 = ((x1 - 1e-4).floor() as i32).min(w - 1);
            let ty1 = ((y1 - 1e-4).floor() as i32).min(h - 1);
            let dtile = DrivewayTile { x0, y0, x1, y1, surface: spec.surface, along_y, level: o.level };
            for ty in ty0..=ty1 {
                for tx in tx0..=tx1 {
                    if map.at(tx, ty).kind.is_lane() {
                        continue;
                    }
                    let idx = (ty * w + tx) as usize;
                    if out.tile_idx[idx] == 0 && out.tiles.len() < u16::MAX as usize - 1 {
                        out.tiles.push(dtile);
                        out.tile_idx[idx] = out.tiles.len() as u16;
                    }
                }
            }

            // Stamp dropped-kerb cuts onto adjacent street tile(s).
            for sy in (o.y - 2).max(0)..=(o.y + o.h + 1).min(h - 1) {
                for sx in (o.x - 2).max(0)..=(o.x + o.w + 1).min(w - 1) {
                    if !map.at(sx, sy).kind.is_lane() {
                        continue;
                    }
                    let Some((edge, lo, hi, surf)) = map::driveways::dropped_kerb_for_street_tile(
                        o.x, o.y, o.w, o.h, o.front, spec, sx, sy,
                    ) else {
                        continue;
                    };
                    // If there is a 2-tile gap and no lane right next to the lot, check
                    // whether the tile between the lot and this street tile is a lane.
                    let (nx, ny) = match edge {
                        0 => (sx, sy - 1),
                        1 => (sx + 1, sy),
                        2 => (sx, sy + 1),
                        _ => (sx - 1, sy),
                    };
                    if map.in_bounds(nx, ny) && map.at(nx, ny).kind.is_lane() {
                        continue;
                    }
                    let idx = (sy * w + sx) as usize;
                    if out.kerb_idx[idx] == 0 {
                        if out.kerbs.len() >= u16::MAX as usize - 1 {
                            continue;
                        }
                        out.kerbs.push(KerbCut::default());
                        out.kerb_idx[idx] = out.kerbs.len() as u16;
                    }
                    let k = out.kerb_idx[idx] as usize - 1;
                    out.kerbs[k].edges[edge] = Some((lo, hi, surf));
                }
            }
        }
        out
    }

    #[inline]
    pub fn tile(&self, x: i32, y: i32) -> Option<&DrivewayTile> {
        if x < 0 || y < 0 || x >= self.w || y >= self.h {
            return None;
        }
        let i = self.tile_idx[(y * self.w + x) as usize];
        if i == 0 { None } else { self.tiles.get(i as usize - 1) }
    }

    #[inline]
    pub fn kerb(&self, x: i32, y: i32) -> Option<&KerbCut> {
        if x < 0 || y < 0 || x >= self.w || y >= self.h {
            return None;
        }
        let i = self.kerb_idx[(y * self.w + x) as usize];
        if i == 0 { None } else { self.kerbs.get(i as usize - 1) }
    }

    pub fn contains_point(&self, fx: f32, fy: f32) -> bool {
        let (tx, ty) = (fx.floor() as i32, fy.floor() as i32);
        let Some(t) = self.tile(tx, ty) else {
            return false;
        };
        fx >= t.x0 - 0.08 && fx <= t.x1 + 0.08 && fy >= t.y0 - 0.08 && fy <= t.y1 + 0.08
    }
}

#[allow(clippy::too_many_arguments)]
pub fn draw_tile(
    fb: &mut Framebuffer,
    cam: &Camera,
    map: &TileMap,
    x: i32,
    y: i32,
    land_y: i32,
    glow: f32,
    water: &WaterLook,
    wx: &WeatherLook,
    season: &SeasonLook,
    holiday: &crate::holiday::HolidayLook,
    cleared: &Cleared,
    g: &Pair,
    plots: &[u16],
    claims: &[u8],
    derived: &[Option<Prop>],
    driveways: &DrivewayLayer,
) {
    let t0 = map.at(x, y);
    // B80: a pasture, an orchard and a vineyard are grass with a fence and
    // things standing on it: the ordinary grass pipeline paints them.
    let mut t = t0;
    if t0.kind == Kind::Field && crate::farmland::grassy(map::crop_of(&t0)) {
        t.kind = Kind::Grass;
    }
    let t = t;
    // B76 r2: a cleared lane keeps much less of its snow (and its kerb keeps a
    // heap of what was pushed aside).
    let clear_here = cleared.at(x, y);
    let wx_orig = wx;
    let wx_local;
    let wx = if clear_here > 0.01 && t.kind.is_lane() {
        wx_local = WeatherLook {
            snow_cover: wx.snow_cover * (1.0 - 0.92 * clear_here),
            // the gritters' salt takes the glaze and the slush too
            glaze: wx.glaze * (1.0 - 0.85 * clear_here),
            slush: wx.slush * (1.0 - 0.6 * clear_here),
            ..*wx
        };
        &wx_local
    } else {
        wx
    };
    // D66: the land that owns this tile (the neighbour, where its tongue of land
    // is strongest) for faces, rock and plants; `g` handles the blended ground.
    let look = g.at(map, x, y);
    // B42b: a lane, pavement or bridge deck is something the city *built*: it
    // keeps its colour into the distance instead of dissolving into the haze.
    // Bare ground (grass, meadow, field, sand, rock) takes the distance haze.
    fb.solid = if t.kind.is_work_surface() {
        crate::framebuffer::TAG_BUILT
    } else {
        0
    };
    // B70: open ground corners may sit up to half a level off their integer
    // height (smooth slopes); `soft` is zero everywhere else.
    let dz = map.soft_dz(x, y);
    let lv = |c: &[u8; 4], d: [i8; 4]| -> [f32; 4] {
        [0, 1, 2, 3].map(|i| c[i] as f32 + d[i] as f32 / crate::iso::height_unit() as f32)
    };
    let p = cam.corners(x, y, lv(&t.corner, dz));
    probe_tile(x, y, &t, dz, &p);
    // --- the two visible faces (x = x+1 and y = y+1) ---------------------
    for dir in [Dir::PosX, Dir::PosY] {
        let (dx, dy) = dir.delta();
        let nb = map.at(x + dx, y + dy);
        let (mine, theirs) = match dir {
            Dir::PosX => ([1usize, 2usize], [0usize, 3usize]),
            _ => ([3usize, 2usize], [0usize, 1usize]),
        };
        // The neighbour's edge of this tile, at the neighbour's own level.
        let nl = lv(&nb.corner, map.soft_dz(x + dx, y + dy));
        let (a, b) = if dir == Dir::PosX {
            (
                cam.project((x + 1) as f32, y as f32, level_px(nl[theirs[0]])),
                cam.project((x + 1) as f32, (y + 1) as f32, level_px(nl[theirs[1]])),
            )
        } else {
            (
                cam.project(x as f32, (y + 1) as f32, level_px(nl[theirs[0]])),
                cam.project((x + 1) as f32, (y + 1) as f32, level_px(nl[theirs[1]])),
            )
        };
        if nb.corner[theirs[0]] >= t.corner[mine[0]] && nb.corner[theirs[1]] >= t.corner[mine[1]] {
            // The neighbour is higher. Its riser faces away from the camera, but
            // the strip between its surface and ours is on screen (a step *up*
            // toward the viewer): leaving it unpainted shows the sky through a
            // hillside in a 1-px diagonal band, so it is drawn as a shaded riser
            // in our own material — which is what such a step looks like.
            let taller = nb.corner[theirs[0]] > t.corner[mine[0]]
                || nb.corner[theirs[1]] > t.corner[mine[1]];
            let edge = if dir == Dir::PosX { 0 } else { 1 };
            let works = map::edge_works(t.aux, edge).max(map::edge_works(nb.aux, edge ^ 2));
            if taller {
                // How far up the neighbour stands above us: a one-level step is
                // a cut bank, a deeper one is a cliff face and takes strata.
                let step = (nb.corner[theirs[0]].max(nb.corner[theirs[1]]) as i32)
                    - (t.corner[mine[0]].min(t.corner[mine[1]]) as i32);
                draw_riser(
                    fb,
                    a,
                    b,
                    p[mine[0]],
                    p[mine[1]],
                    step,
                    &t,
                    works,
                    x,
                    y,
                    look,
                    g,
                    map,
                    dir,
                );
            }
            continue;
        }
        let drop = (t.corner[mine[0]].max(t.corner[mine[1]]) as i32)
            - (nb.corner[theirs[0]].min(nb.corner[theirs[1]]) as i32);
        let edge = if dir == Dir::PosX { 0 } else { 1 };
        let works = map::edge_works(t.aux, edge).max(map::edge_works(nb.aux, edge ^ 2));
        draw_face(fb, &p, mine, a, b, drop, &t, works, x, y, look, dir);
    }

    // --- the top: two triangles, each textured in tile space --------------
    let farm = (t0.kind == Kind::Field).then(|| {
        crate::farmland::FieldTile::of(map, x, y, look, season.field_stage, wx.snow_cover)
    });
    let field = farm.as_ref();
    let mut edges = Edges::of(map, x, y, &t);
    if t.is_water() {
        // B89: depth bands, from the tile's flat colour (weather and all).
        let (flat, _, _) = top_shade(map, x, y, &t, triangles(t.diagonal())[0], water, g, wx, season);
        edges.wb = water_bake(map, x, y, flat, water);
    } else if edges.shore {
        // B92: a soft shore tile paints the water the smooth coast turns it
        // back into with the bands of a water tile beside it.
        let mut found = None;
        'find: for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (-1, 1), (1, -1), (-1, -1)] {
            let n = map.at(x + dx, y + dy);
            if n.is_water() {
                found = Some((x + dx, y + dy, n));
                break 'find;
            }
        }
        match found {
            Some((nx, ny, nt)) => {
                let (flat, _, _) =
                    top_shade(map, nx, ny, &nt, triangles(nt.diagonal())[0], water, g, wx, season);
                match water_bake(map, nx, ny, flat, water) {
                    Some(mut wb) => {
                        wb.coast = edges.coast;
                        wb.depth = [0.0; 4];
                        edges.wb = Some(wb);
                    }
                    None => {
                        edges.shore = false;
                        edges.coast = None;
                    }
                }
            }
            None => {
                edges.shore = false;
                edges.coast = None;
            }
        }
    }
    // B70: open ground takes its light from the smoothed surface, per pixel,
    // so no tile edge shows in the shading; the colour is a dithered pair of
    // ramp steps (the palette stays the land's own small ramp).
    let soft_lit = if soft_kind(t.kind) { map.soft_lit(x, y) } else { None };
    if let Some(lit) = soft_lit {
        // The ramp steps are worked out on first use: a tile touches two or three.
        // B138d r5: side 0 = host ground, 1 = neighbour ground, 2 = the tile mix.
        let pair_h = Pair { host: g.host, near: None };
        let pair_n = Pair { host: g.near.unwrap_or(g.host), near: None };
        let mut ramp: [[Option<Color>; 7]; 3] = [[None; 7]; 3];
        let mut step = |i: usize, side: usize| -> Color {
            *ramp[side][i].get_or_insert_with(|| {
                let gp = match side {
                    0 => &pair_h,
                    1 => &pair_n,
                    _ => g,
                };
                weatherise(
                    weather_ground(
                        seasonise(gp.ground(map, x, y, t.kind, i), &t, season, look.season),
                        &t, wx, x, y, map,
                    ),
                    &t, wx, x, y,
                )
            })
        };
        // B187: bare rock and scree keep the land that owns the tile (`g`'s mix, which
        // is one land or the other outright). Picked per pixel by the seam, a rock
        // tile in the neighbour's tongue turned the host's slate grey wherever the
        // back-row retreat (or the wander) said "host": grey patches in the sand.
        let seam = if matches!(t.kind, Kind::Rock | Kind::Scree) { None } else { Seam::of(map, g, x, y, land_y) };
        // What the edge bands (shore, ground borders) take as "light": the smooth
        // value without the tint and patch noise they add back themselves.
        let own = if edges.shore || edges.material {
            let tint = (t.max_level() as f32 / map::MAX_LEVEL as f32 - 0.5) * 0.10;
            let jit = (map.patch_noise(x, y) - 0.5) * 0.16 + (map.tile_hash(x, y) - 0.5) * 0.05;
            tint + jit
        } else {
            0.0
        };
        // l(u, v) = l0 + du*u + dv*v + duv*u*v; a tile whose corners agree (most of
        // an open plain) is one constant, so only the dither runs per pixel.
        let (l0, du, dv) = (lit[0], lit[1] - lit[0], lit[3] - lit[0]);
        let duv = lit[2] - lit[1] - lit[3] + lit[0];
        let flat = du.abs() + dv.abs() + duv.abs() < 0.012;
        let l_flat = (lit[0] + lit[1] + lit[2] + lit[3]) * 0.25;
        let idx_flat = 3.0 + (l_flat - 0.54) * 4.6;
        let i_flat = idx_flat.floor().clamp(0.0, 6.0) as usize;
        let frac_flat = (idx_flat - idx_flat.floor()).clamp(0.0, 1.0);
        let (lo_flat, hi_flat) = if flat {
            (step(i_flat, 2), step((i_flat + 1).min(6), 2))
        } else {
            (Color::default(), Color::default())
        };
        for tri in triangles(t.diagonal()) {
            if flat {
                let light = l_flat - own;
                tex::diamond_tri_px(fb, &p, tri, |px, py, u, v| {
                    let base = match seam.as_ref().map(|s| s.side(px, py, u, v)) {
                        Some(sd) => {
                            if i_flat < 6 && bayer4(px, py) < frac_flat { step((i_flat + 1).min(6), sd) } else { step(i_flat, sd) }
                        }
                        None => if i_flat < 6 && bayer4(px, py) < frac_flat { hi_flat } else { lo_flat },
                    };
                    top_texture(map, x, y, &t, base, px, py, u, v, field, look, wx, season, light, edges)
                });
                continue;
            }
            tex::diamond_tri_px(fb, &p, tri, |px, py, u, v| {
                let l = l0 + du * u + dv * v + duv * u * v;
                let idx = 3.0 + (l - 0.54) * 4.6;
                let i = idx.floor().clamp(0.0, 6.0) as usize;
                let frac = (idx - idx.floor()).clamp(0.0, 1.0);
                let sd = seam.as_ref().map_or(2, |s| s.side(px, py, u, v));
                let base = if i < 6 && bayer4(px, py) < frac { step(i + 1, sd) } else { step(i, sd) };
                top_texture(map, x, y, &t, base, px, py, u, v, field, look, wx, season, l - own, edges)
            });
        }
    } else {
    for tri in triangles(t.diagonal()) {
        // D66/B46b: soft ground is shaded with a *dithered* pair of ramp steps
        // instead of one quantised colour, so a hillside has a smooth gradient
        // rather than seven flat bands (the "flat-coloured top" in review).
        let (lo, hi, frac) = top_shade(map, x, y, &t, tri, water, g, wx, season);
        // B58b: the shore and scree-apron bands take their own ramp step from
        // this triangle's light, so a beach on a shaded slope stays shaded.
        let light = triangle_light(t.corner, tri);
        if frac <= 0.0 || lo == hi {
            tex::diamond_tri_px(fb, &p, tri, |px, py, u, v| {
                top_texture(map, x, y, &t, lo, px, py, u, v, field, look, wx, season, light, edges)
            });
        } else {
            tex::diamond_tri_px(fb, &p, tri, |px, py, u, v| {
                let base = if bayer4(px, py) < frac { hi } else { lo };
                top_texture(map, x, y, &t, base, px, py, u, v, field, look, wx, season, light, edges)
            });
        }
    }

    }

    // --- rock facets: cracks and facets so a peak reads as sculpted stone --
    if t.kind.is_rocky() {
        draw_rock_facets(map, x, y, &p, fb, look);
    }

    // --- desire paths (D45) -----------------------------------------------
    if !t.kind.is_worked() && !t.is_water() {
        draw_wear(map, x, y, &p, fb, look);
    }

    // --- B173: family-home driveway strip & pad on the lot ground (after wear, so a desire path never paints over it) --
    if let Some(dt) = driveways.tile(x, y) {
        let prev_solid = fb.solid;
        fb.solid = crate::framebuffer::TAG_BUILT;
        let plane = cam.corners(x, y, [dt.level as f32; 4]);
        draw_driveway_tile(fb, map, x, y, &plane, dt, wx);
        fb.solid = prev_solid;
    }

    // --- details ----------------------------------------------------------
    match t.kind {
        Kind::Water => {
            if map.is_rapid(x, y) {
                draw_rapids(fb, map, x, y, &p, look);
            }
        }
        Kind::Road | Kind::Paved => {
            // B83: the street's own anatomy — kerb, pavement or verge, and one
            // paved area at a junction. No outline on the tile boundary: that
            // line drew the grid, not the street.
            draw_street_edges(fb, map, x, y, &p, g, wx_orig, season, plots, driveways.kerb(x, y));
            // B83: a street that ends in open ground turns in a circle rather
            // than stopping dead. One that ends at a lot's front ends in a drive
            // (the kerb opens there, see `draw_street_edges`).
            if crate::street::lane_degree(map, x, y) == 1 && !plot_within(plots, map, x, y, 3) {
                draw_turnaround(fb, cam, map, x, y, wx);
            }
            if wx.snow_cover <= 0.45 {
                draw_manhole(fb, cam, map, x, y);
                draw_drain(fb, cam, map, x, y);
            }
        }
        Kind::Dirt | Kind::Gravel => {
            // B83: an unpaved lane is two worn ruts with a grassy crown, not a
            // painted street.
            draw_track_ruts(fb, map, x, y, &p, look);
        }
        Kind::Sidewalk => draw_kerb_edge(fb, map, x, y, &p),
        _ => {}
    }
    if let Some(f) = &farm {
        crate::farmland::draw_edges(fb, map, x, y, &p, f, look, season.bareness, wx.roof_cover());
        crate::farmland::draw_stand(fb, map, x, y, &p, f, look);
    }

    // --- D140: the pack you can see ----------------------------------------
    // A snow edge standing at its own depth along every border between soft
    // ground and something built (a lawn meets the pavement at an ankle or a
    // knee), and the ploughed heap banked up along the kerb it was pushed to.
    draw_snow_edges(fb, map, x, y, &p, &t, &t0, wx, cleared);

    // --- B76: autumn litter along the kerb and on the pavement --------------
    if season.litter > 0.10 {
        draw_litter(fb, map, x, y, &p, season);
    }
    // --- B207: blossom petals on the path and drifting on the water ---------
    if season.petals > 0.10 {
        draw_petals(fb, map, x, y, &p, season, derived);
    }
    // --- B207 stage 2: a trodden track down the snowy pavement --------------
    if wx.snow_cover > 0.30 && t.kind == Kind::Sidewalk {
        draw_trodden(fb, map, x, y, &p, wx);
    }

    // --- street lamp at night (B16 item 2) --------------------------------
    if glow > 0.45 && matches!(t.kind, Kind::Paved) {
        draw_lamp(fb, map, x, y, &p, glow);
    }

    // --- prop -------------------------------------------------------------
    // A prop stands up out of the ground: never dissolved by the horizon haze,
    // and it may rise past the horizon (a back-row canopy).
    fb.solid = crate::framebuffer::TAG_PROP;
    draw_prop(fb, cam, map, x, y, land_y, season, wx.roof_cover(), look, claims, derived);
    // B36: a lit garland over the street trees on a decorated day.
    // Only street trees: a tree with a road or paved tile beside it (not every tree in the woods, B42).
    let street_tree = [(1, 0), (-1, 0), (0, 1), (0, -1)].iter().any(|&(dx, dy)| {
        map.get(x as i32 + dx, y as i32 + dy)
            .is_some_and(|n| matches!(n.kind, Kind::Road | Kind::Paved))
    });
    // the owner 2026-11-10: tree garlands read as scratches everywhere at 1x; off until redrawn.
    if false && holiday.is_decorated() && street_tree && matches!(t.prop, Prop::Tree { .. }) {
        let (cx, cy) = prop_anchor(cam, map, x, y);
        let h = map.tile_hash(x, y);
        let r = 6.0 + 4.0 * h;
        crate::holiday::garland_line(
            fb,
            (cx as f32 - r, cy as f32 - 14.0 - 8.0 * h),
            (cx as f32 + r, cy as f32 - 18.0 - 8.0 * h),
            holiday,
            (x as u32) << 8 ^ y as u32,
        );
    }
    // B105: the prop pass left the buffer tagging everything [`TAG_PROP`]. What
    // the tile item draws after this (the highway's lane markings, the kerb
    // lines, a lamp, the wires up a pole) is the *work surface* again, not a
    // canopy: without this the highway's paint stayed out of the horizon mask
    // and its dashes were drawn over the far ridges into the sky.
    fb.solid = if t.kind.is_work_surface() {
        crate::framebuffer::TAG_BUILT
    } else {
        0
    };
}

/// A vertical face between this tile's edge and the neighbour's, drawn in earth
/// or rock strata (never as darker grass).
#[allow(clippy::too_many_arguments)]
fn draw_face(
    fb: &mut Framebuffer,
    p: &[Pt; 4],
    mine: [usize; 2],
    a: Pt,
    b: Pt,
    drop: i32,
    t: &Tile,
    works: u8,
    x: i32,
    y: i32,
    look: &Ground,
    dir: Dir,
) {
    let top_a = p[mine[0]];
    let top_b = p[mine[1]];
    // A retaining wall is coursed stone; an embankment is graded grass.
    if works >= 2 {
        let base = look.wall_stone[2];
        tex::quad_px(fb, top_a, top_b, a, b, |px, py, u, v| {
            // Coursed stone: 5 courses with staggered joints.
            let course = (v * 5.0).floor();
            let cf = (v * 5.0).fract();
            let stagger = if course as i32 % 2 == 0 { 0.0 } else { 0.25 };
            let joint = ((u + stagger) * 4.0).fract();
            let mut c = palette::jitter(base, tex::hash2(course as i32, (u * 4.0) as i32, 0xc1), 0.10);
            if cf < 0.14 || joint < 0.06 {
                c = palette::shade(c, 0.80);
            }
            grain(c, px, py, 0xc2)
        });
        fb.line(top_a, top_b, look.wall_stone[0]);
        return;
    }
    if works == 1 {
        let in_snow = look.biome == map::Biome::Tundra;
        if in_snow {
            let base = look.earth[2];
            tex::quad_px(fb, top_a, top_b, a, b, |px, py, _u, _v| grain(base, px, py, 0xc2));
        } else {
            let base = palette::shade(look.grass[2], 0.95);
            tex::quad_px(fb, top_a, top_b, a, b, |px, py, _u, _v| grass_px(base, px, py));
        }
        return;
    }
    let (base, light) = if t.is_water() {
        (look.water_deep, look.rapids)
    } else if t.kind == Kind::Sand {
        // B89: a beach that drops to the water is a sand bank, not a brown
        // earth cliff (the brown staircase along every island coast).
        let ramp = look.ramp(Kind::Sand);
        (ramp[2], ramp[4])
    } else if drop >= 2 {
        let rock = t.kind == Kind::Rock || t.kind == Kind::Scree;
        let ramp = if rock { &look.cliff_rock } else { &look.earth };
        (ramp[2], ramp[5])
    } else {
        // A one-level step: shade the material's own side.
        let ramp = look.ramp(t.kind);
        (ramp[1], ramp[3])
    };
    // A whole face is lit or shadowed by the way it turns (above, B46b): one
    // multiplier for the whole wall, not one per tile.
    let face = if dir == Dir::PosX { 0.80 } else { 1.0 };
    let base = palette::shade(base, face);
    // Strata: horizontal bands down the face, with a wobble and grain, so a
    // cut reads as layered ground rather than a flat slab. The bands scale with
    // the height of the cut — a 9-level butte wall wants a dozen courses, not
    // four (B46c).
    let bands = 2.0 + drop as f32 * 1.15;
    // The foot of a tall face is a talus: rubble that has come off the wall.
    let talus = if drop >= 4 { look.scree[3] } else { base };
    let salt = ((x as u32) << 8) ^ (y as u32);
    tex::quad_px(fb, top_a, top_b, a, b, |px, py, u, v| {
        let s = py as f32 / (bands * 2.2) + (u * 7.0).sin() * 0.18;
        let band = s.floor();
        let frac = s - band;
        let mut c = palette::shade(base, 1.0 + ((band as i32) & 1) as f32 * 0.06);
        if frac < 0.16 {
            c = palette::shade(c, 0.84);
        }
        // The last rows are the scree apron at the foot of the wall.
        if drop >= 4 && v > 0.86 {
            let t = ((v - 0.86) / 0.14).clamp(0.0, 1.0);
            c = palette::mix(c, talus, 0.35 + 0.45 * t);
        }
        let c = grain(c, px, py, salt);
        if drop >= 2 && v < 0.06 {
            palette::mix(c, light, 0.35)
        } else {
            c
        }
    });
    if drop >= 3 {
        // Bright lip where the face meets the surface.
        fb.line(top_a, top_b, light);
    }
}

/// Rock facets: short cracks so a peak reads as sculpted stone, plus a facet
/// edge along the tile diagonal.
fn draw_rock_facets(
    map: &TileMap,
    x: i32,
    y: i32,
    p: &[Pt; 4],
    fb: &mut Framebuffer,
    look: &Ground,
) {
    let h = map.tile_hash(x, y);
    // A crack: 5-11 px, at a pseudo-random angle inside the diamond. The tile
    // diagonals are vertical on screen, so a random direction beats following
    // them.
    if h > 0.30 {
        let cx = p[0].0 + (p[1].0 - p[0].0) * (0.25 + 0.5 * h);
        let cy = p[0].1 + (p[3].1 - p[0].1) * (0.30 + 0.4 * h);
        let ang = (h * 12.0).fract() * std::f32::consts::TAU;
        let len = (4.0 + 7.0 * (1.0 - h)) * dd() as f32 * 0.5;
        // B58b item 3: cracks stay inside their own tile.
        let (ex, ey) = (cx + ang.cos() * len, cy + ang.sin() * len * 0.5);
        if in_tile_quad(p, cx, cy) && in_tile_quad(p, ex, ey) {
            fb.line((cx, cy), (ex, ey), palette::shade(look.rock[0], 0.62));
            // A lighter highlight on the sunlit side of the crack.
            fb.line(
                (cx, cy - 1.0),
                (cx + ang.cos() * len * 0.8, cy + ang.sin() * len * 0.4 - 1.0),
                palette::shade(look.rock[5], 1.02),
            );
        }
    }
    // A second, shorter facet line so the surface is broken up.
    if h > 0.62 {
        let cx = p[0].0 + (p[1].0 - p[0].0) * (0.55 + 0.3 * (h * 3.0).fract());
        let cy = p[0].1 + (p[3].1 - p[0].1) * (0.55 + 0.3 * (h * 7.0).fract());
        fb.line(
            (cx - 3.0 * dd() as f32, cy + 1.0),
            (cx + 2.0 * dd() as f32, cy - 1.0),
            palette::shade(palette::shade(look.rock[0], 0.62), 1.35),
        );
    }
}

/// Darker line inside a water tile where it meets land.
fn draw_water_edges(
    fb: &mut Framebuffer,
    map: &TileMap,
    x: i32,
    y: i32,
    p: &[Pt; 4],
    look: &Ground,
) {
    let sides: [(usize, usize, i32, i32, f32); 4] = [
        (0, 1, 0, -1, 1.0),
        (1, 2, 1, 0, -1.0),
        (2, 3, 0, 1, -1.0),
        (3, 0, -1, 0, 1.0),
    ];
    for (a, b, dx, dy, inset) in sides {
        if map.at(x + dx, y + dy).is_water() {
            continue;
        }
        fb.line(
            (p[a].0, p[a].1 + inset),
            (p[b].0, p[b].1 + inset),
            look.water_bank,
        );
        // A pale shallow-water band just inside the bank.
        fb.line(
            (p[a].0, p[a].1 + inset * 2.0 * dd() as f32),
            (p[b].0, p[b].1 + inset * 2.0 * dd() as f32),
            palette::mix(look.water_bank, look.rapids, 0.22),
        );
    }
}

/// White water where the river steps down a level: a foam line along the edge
/// that drops, plus a few flecks below it.
fn draw_rapids(
    fb: &mut Framebuffer,
    map: &TileMap,
    x: i32,
    y: i32,
    p: &[Pt; 4],
    look: &Ground,
) {
    let h = map.tile_hash(x, y);
    // The edge facing the lower water carries the foam.
    for dir in [Dir::PosX, Dir::PosY, Dir::NegX, Dir::NegY] {
        let (dx, dy) = dir.delta();
        let n = map.at(x + dx, y + dy);
        if !n.is_water() || n.corner[0] >= map.at(x, y).corner[0] {
            continue;
        }
        let (a, b) = match dir {
            Dir::PosX => (p[1], p[2]),
            Dir::PosY => (p[3], p[2]),
            Dir::NegX => (p[0], p[3]),
            _ => (p[0], p[1]),
        };
        fb.line(a, b, look.rapids);
        fb.line((a.0, a.1 - 1.0), (b.0, b.1 - 1.0), look.rapids);
        for i in 1..5 {
            let f = i as f32 / 5.0;
            let px = a.0 + (b.0 - a.0) * f;
            let py = a.1 + (b.1 - a.1) * f + 2.0 + h * 4.0;
            fb.put(px as i32, py as i32, look.rapids);
        }
    }
}

/// Wear from villagers walking (D45): trampled grass, then a thin footpath
/// along the direction of travel, then a cart track. Drawn on top of the tile
/// so it reads as the ground itself wearing through.
fn draw_wear(map: &TileMap, x: i32, y: i32, p: &[Pt; 4], fb: &mut Framebuffer, look: &Ground) {
    let stage = map::WearStage::of(map.wear(x, y));
    if stage == map::WearStage::None {
        return;
    }
    // The tile's centre on screen, and the travel direction: the axis whose
    // neighbours are more worn (a path runs along the tiles people use).
    let cx = (p[0].0 + p[1].0 + p[2].0 + p[3].0) * 0.25;
    let cy = (p[0].1 + p[1].1 + p[2].1 + p[3].1) * 0.25;
    let along_x = map.wear(x + 1, y) as i32 + map.wear(x - 1, y) as i32;
    let along_y = map.wear(x, y + 1) as i32 + map.wear(x, y - 1) as i32;
    let _ = (p[1], p[3]);
    match stage {
        map::WearStage::Trampled => {
            // Flattened, paler grass: a ragged patch in the middle.
            let c = look.trampled;
            let r = 3 * dd();
            for dy in -r..=r {
                for dx in -(r + dd())..=(r + dd()) {
                    if dx * dx + dy * dy * 2 <= (r * r) + dd() * dd() {
                        if tex::hash2(cx as i32 + dx, cy as i32 + dy, 0xd1) > 0.22 {
                            fb.put(cx as i32 + dx, cy as i32 + dy, c);
                        }
                    }
                }
            }
        }
        map::WearStage::Footpath | map::WearStage::CartTrack => {
            // A trodden line, not a painted plank (B32b): the path is a *stain*
            // in the grass — a dithered band that fades at its edges and breaks
            // up at its ends, in a mix of the ground's own colour. Drawn as
            // solid parallel bars it read as loose planks lying on the lawn.
            let (w, col, strength) = if stage == map::WearStage::CartTrack {
                (3 * dd(), look.cart_track, 0.72)
            } else {
                // B40: a trodden path has to read at 1× — one 2-px strand read
                // as a scratch across the meadow.
                (3 * dd(), look.footpath, 0.72)
            };
            let ground = palette::ramp(map.at(x, y).kind)[3];
            // Direction from the worn neighbours (a diagonal path in tile space
            // is a straight line on screen), falling back to the axis sums.
            let here = map.wear(x, y);
            let mut dx = 0.0f32;
            let mut dy = 0.0f32;
            for (ox, oy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                // u8 widened before the +20: a heavily worn neighbour (≥ 236)
                // overflowed in debug builds (and wrapped in release, which
                // wrongly excluded the very trodden paths from the direction).
                if map.wear(x + ox, y + oy) as u16 + 20 >= here as u16 {
                    dx += ox as f32;
                    dy += oy as f32;
                }
            }
            if dx.abs() + dy.abs() < 0.5 {
                if along_x >= along_y {
                    dx = 1.0;
                } else {
                    dy = 1.0;
                }
            }
            let l = (dx * dx + dy * dy).sqrt().max(1.0);
            let (ux, uy) = ((dx - dy) / l, (dx + dy) / l * 0.5);
            let perp = eye_perp(ux, uy);
            let half = 9.0 * dd() as f32;
            let salt = ((x as u32) << 8) ^ (y as u32) ^ 0xd4;
            for k in 0..w {
                // The band's *width* comes from the strand spacing (B40): at
                // 0.75 px six strands still drew a 3-px scratch.
                let o = (k as f32 - (w as f32 - 1.0) * 0.5) * 1.5;
                let edge = k == 0 || k == w - 1;
                let c = palette::mix(ground, col, if edge { strength * 0.45 } else { strength });
                // Walk the strand in half-pixel steps and dither it in, so the
                // band has a soft edge and a few gaps where grass survives.
                let steps = (half * 2.0) as i32;
                for i in 0..=steps {
                    let t = i as f32 / steps as f32;
                    let along = (t * 2.0 - 1.0) * half;
                    // Taper the ends: a path thins where it leaves the tile.
                    let taper = (1.0 - (along.abs() / half).powi(3) * 0.8).max(0.15);
                    let px = cx + ux * along + perp.0 * o;
                    let py = cy + uy * along + perp.1 * o;
                    let h = tex::hash2(px as i32, py as i32, salt);
                    if h < taper * if edge { 0.5 } else { 0.95 } && in_tile_quad(p, px, py) {
                        fb.put(px as i32, py as i32, c);
                    }
                }
            }
        }
        map::WearStage::None => {}
    }
}

/// Is a screen point inside a tile's own top face? (B58b item 3: ground detail
/// belongs to its tile — a worn strand or a crack that spills over the edge can
/// end up as a stray slanted streak in the sky at the horizon, which is exactly
/// what the audit saw. The static layer's clip is the land line; this one is the
/// tile.)
#[inline]
fn in_tile_quad(p: &[Pt; 4], x: f32, y: f32) -> bool {
    for i in 0..4 {
        let a = p[i];
        let b = p[(i + 1) % 4];
        // Corner order is clockwise on screen, so a point inside is to the same
        // side of every edge.
        if (b.0 - a.0) * (y - a.1) - (b.1 - a.1) * (x - a.0) > 1.0 {
            return false;
        }
    }
    true
}

/// A unit vector across a screen direction, for the width of a path line.
fn eye_perp(dx: f32, dy: f32) -> (f32, f32) {
    let l = (dx * dx + dy * dy).sqrt().max(1.0);
    (-dy / l, dx / l)
}

/// Which of the four tile edges has a lane across it (0 = the 0→1 edge, the
/// `-y` side of the diamond, and so on clockwise).
#[inline]
fn edge_has_lane(map: &TileMap, x: i32, y: i32, edge: usize) -> bool {
    let (dx, dy) = match edge {
        0 => (0, -1),
        1 => (1, 0),
        2 => (0, 1),
        _ => (-1, 0),
    };
    map.at(x + dx, y + dy).kind.is_lane()
}

/// Is this tile a junction (three or four streets meet here)?
pub fn junction_arms(map: &TileMap, x: i32, y: i32) -> u8 {
    (0..4)
        .filter(|&e| edge_has_lane(map, x, y, e))
        .count() as u8
}

/// B83: is the street at this tile built up? A plot within two tiles makes it a
/// town street (kerb and pavement); open ground makes it a lane with verges.
fn built_up(plots: &[u16], map: &TileMap, x: i32, y: i32) -> bool {
    let w = map.w as i32;
    let mut n = 0;
    // A 7x7 window: a 5x5 flips between pavement and verge tile by tile along a
    // street that runs past a gap between plots, which reads as a broken edge.
    for dy in -3..=3 {
        for dx in -3..=3 {
            let (px, py) = (x + dx, y + dy);
            if px < 0 || py < 0 || px >= map.w as i32 || py >= map.h as i32 {
                continue;
            }
            let i = (py * w + px) as usize;
            if plots.get(i).is_some_and(|&k| k != 0) {
                n += 1;
                if n >= 9 {
                    return true;
                }
            }
        }
    }
    false
}

/// Is there a plot tile within `r` of this one (a drive into a lot)?
fn plot_within(plots: &[u16], map: &TileMap, x: i32, y: i32, r: i32) -> bool {
    let w = map.w as i32;
    for dy in -r..=r {
        for dx in -r..=r {
            let (px, py) = (x + dx, y + dy);
            if px < 0 || py < 0 || px >= map.w as i32 || py >= map.h as i32 {
                continue;
            }
            if plots.get((py * w + px) as usize).is_some_and(|&k| k != 0) {
                return true;
            }
        }
    }
    false
}

/// Kerb and pavement on a paved street (B83, replacing B7's `draw_kerbed_sides`).
///
/// * **No outline on the tile boundary.** The old kerb lines sat *on* the tile
///   edge, half of them landing on the neighbour: that drew the grid as a field
///   of diamonds in white felt-tip, which is what the owner's phone shot showed
///   (`draw_paint`'s edge lines did the same inside the tile).
/// * **A kerb that reads as a kerb**: a lit stone edge and the shadow it throws
///   on the asphalt just inside it.
/// * **Pavement in town, verge in the suburbs**: paving stones (with joints)
///   where plots stand within two tiles, the street's own ground otherwise.
/// * **A junction is one paved area**: the kerb never crosses a street mouth,
///   and each corner between two mouths is a rounded pavement wedge, so a
///   crossroads is a crossroads and not four strips laid over each other.
///
/// Everything is decided per pixel from the tile-space coordinate `(u, v)` that
/// [`tex::diamond_tri_px`] hands out, so a band follows the diamond exactly and
/// never leaks onto the tile behind (a screen-space quad did: it tore into a
/// sawtooth along every street).
/// B173: driveway surface colour (concrete with expansion joints or biome-toned gravel).
#[inline]
fn driveway_px(
    surf: map::driveways::Surface,
    biome: map::Biome,
    along_pos: f32,
    across_frac: f32,
    px: i32,
    py: i32,
    wx: &WeatherLook,
) -> Color {
    use map::driveways::Surface;
    let base = match surf {
        Surface::Concrete => {
            let c = palette::rgb(0xd2, 0xce, 0xc2);
            let c = grain(c, px, py, 0xd4);
            let joint = (along_pos * 2.5).fract() < 0.06;
            let edge = !(0.06..=0.94).contains(&across_frac);
            if joint {
                palette::shade(c, 0.80)
            } else if edge {
                palette::shade(c, 0.82)
            } else {
                c
            }
        }
        Surface::Gravel => {
            let base = match biome {
                map::Biome::Desert | map::Biome::Savanna => palette::rgb(0xd2, 0xbe, 0x98),
                map::Biome::Tundra | map::Biome::Alpine => palette::rgb(0x98, 0x9c, 0xa2),
                _ => palette::rgb(0xac, 0xa4, 0x94),
            };
            let h = tex::hash2(px, py, 0xd9);
            let h2 = tex::hash2(px / 2, py / 2, 0xda);
            let mut c = palette::jitter(base, h2, 0.12);
            if h > 0.84 {
                c = palette::shade(c, 1.09);
            } else if h < 0.16 {
                c = palette::shade(c, 0.88);
            }
            if !(0.06..=0.94).contains(&across_frac) {
                c = palette::shade(c, 0.80);
            }
            c
        }
        Surface::None => return palette::TRANSPARENT,
    };
    let mut out = base;
    if wx.wet > 0.01 {
        out = palette::mix(out, palette::rgb(0x52, 0x56, 0x5c), 0.38 * wx.wet);
    }
    if wx.snow_cover > 0.01 {
        // Light snow dusting, with subtle dark tire ruts so the driveway still reads in winter.
        let rut = (across_frac - 0.30).abs() < 0.08 || (across_frac - 0.70).abs() < 0.08;
        let lay = if rut && wx.snow_cover > 0.2 { 0.30 * wx.snow_cover } else { 0.58 * wx.snow_cover };
        out = palette::mix(out, palette::rgb(0xf0, 0xf6, 0xfb), lay.min(0.90));
    }
    out
}

fn draw_driveway_tile(
    fb: &mut Framebuffer,
    map: &TileMap,
    x: i32,
    y: i32,
    p: &[Pt; 4],
    dt: &DrivewayTile,
    wx: &WeatherLook,
) {
    let t = map.at(x, y);
    let dw = (dt.x1 - dt.x0).max(0.05);
    let dh = (dt.y1 - dt.y0).max(0.05);
    for tri in triangles(t.diagonal()) {
        tex::diamond_tri_px(fb, p, tri, |px, py, u, v| {
            let wx_p = x as f32 + u;
            let wy_p = y as f32 + v;
            if wx_p < dt.x0 || wx_p > dt.x1 || wy_p < dt.y0 || wy_p > dt.y1 {
                return palette::TRANSPARENT;
            }
            let (along, across) = if dt.along_y {
                (wy_p, (wx_p - dt.x0) / dw)
            } else {
                (wx_p, (wy_p - dt.y0) / dh)
            };
            driveway_px(dt.surface, map.biome, along, across, px, py, wx)
        });
    }
}

fn draw_street_edges(
    fb: &mut Framebuffer,
    map: &TileMap,
    x: i32,
    y: i32,
    p: &[Pt; 4],
    g: &Pair,
    wx: &WeatherLook,
    season: &SeasonLook,
    plots: &[u16],
    kerb_cut: Option<&KerbCut>,
) {
    let t = map.at(x, y);
    let arms = junction_arms(map, x, y);
    let town = built_up(plots, map, x, y);
    // Is there a street across each edge? (0 = v=0, 1 = u=1, 2 = v=1, 3 = u=0)
    let mut closed = [true; 4];
    for (e, c) in closed.iter_mut().enumerate() {
        *c = !edge_has_lane(map, x, y, e);
    }
    // A street that ends at a lot's front lets the kerb open: a drive.
    if arms <= 1 && !town && plot_within(plots, map, x, y, 3) {
        for (e, c) in closed.iter_mut().enumerate() {
            if edge_has_lane(map, x, y, e) {
                continue;
            }
            let (dx, dy) = match e {
                0 => (0, -1),
                1 => (1, 0),
                2 => (0, 1),
                _ => (-1, 0),
            };
            if plot_within(plots, map, x + dx, y + dy, 2) {
                *c = false;
            }
        }
    }
    // A junction corner between two mouths gets a rounded pavement wedge; so does the inside corner of a bend (B98: the kerb a walker follows round it).
    let mut wedge = [false; 4];
    if arms >= 2 {
        for (c, w) in wedge.iter_mut().enumerate() {
            let e_in = (c + 3) % 4;
            *w = !closed[e_in] && !closed[c];
        }
    }
    // Sizes in tile units: one tile is 32 px across the screen vertically.
    const T: f32 = 1.0 / 32.0;
    // D150: the pavement is narrow so the carriageway (one tile, two lanes) is wide
    // enough for the product view's bigger cars to pass: 0.70 of the tile in
    // town, 0.78 with a verge (it was 0.42 and 0.58).
    let band = (if town { 3.6 } else { 2.6 }) * T;
    let kerb = 1.2 * T;
    let wedge_r = 5.5 * T;
    // The verge is the land the street runs through, a little worn at the kerb.
    let grass_t = Tile { kind: Kind::Grass, ..t };
    let verge_base = weatherise(
        seasonise(g.ground(map, x, y, Kind::Grass, 3), &grass_t, season, g.at(map, x, y).season),
        &grass_t,
        wx,
        x,
        y,
    );
    let verge_worn = weatherise(
        palette::mix(
            seasonise(g.ground(map, x, y, Kind::Grass, 3), &grass_t, season, g.at(map, x, y).season),
            pal::DIRT[3],
            0.45,
        ),
        &grass_t,
        wx,
        x,
        y,
    );
    let paving_base = weatherise(PAVING, &Tile { kind: Kind::Sidewalk, ..t }, wx, x, y);
    let kerb_top = weatherise(KERB_TOP, &Tile { kind: Kind::Sidewalk, ..t }, wx, x, y);
    let asphalt = CARRIAGEWAY;
    let salt = ((x as u32) << 8) ^ (y as u32);
    let diagonal = t.diagonal();
    for tri in triangles(diagonal) {
        tex::diamond_tri_px(fb, p, tri, |px, py, u, v| {
            // Distance to the nearest open edge, in tile units.
            let (du0, du1, du2, du3) = (v, 1.0 - u, 1.0 - v, u);
            let mut d = f32::MAX;
            let mut which = 0usize;
            for (e, dist) in [du0, du1, du2, du3].into_iter().enumerate() {
                if closed[e] && dist < d {
                    d = dist;
                    which = e;
                }
            }
            // The wedge of a junction corner, measured round from the corner.
            let mut wd = f32::MAX;
            for (c, on) in wedge.iter().enumerate() {
                if !*on {
                    continue;
                }
                let (cu, cv) = match c {
                    0 => (u, v),
                    1 => (1.0 - u, v),
                    2 => (1.0 - u, 1.0 - v),
                    _ => (u, 1.0 - v),
                };
                wd = wd.min((cu * cu + cv * cv).sqrt());
            }
            let paved_corner = wd < wedge_r;
            let inside = d < band || paved_corner;
            if !inside && !(d < band + kerb) {
                return palette::TRANSPARENT;
            }
            // The kerb: lit stone at the carriageway boundary, its shadow on the
            // asphalt inside it. B173: dropped kerb & driveway apron where a
            // family-home driveway meets the street edge.
            let edge_d = if paved_corner { wd - wedge_r } else { d - band };
            if !paved_corner {
                if let Some((lo, hi, surf)) = kerb_cut.and_then(|kc| kc.edges[which]) {
                    let along_t = match which {
                        0 | 2 => u,
                        _ => v,
                    };
                    if along_t >= lo && along_t <= hi {
                        let span = (hi - lo).max(0.05);
                        let wing = (along_t - lo) < 0.045 || (hi - along_t) < 0.045;
                        if wing && edge_d > -kerb && edge_d < kerb * 0.6 {
                            return palette::shade(KERB_TOP, 0.90);
                        }
                        if edge_d >= 0.0 && edge_d < kerb * 0.45 {
                            return palette::shade(asphalt, 0.86);
                        }
                        let c = driveway_px(surf, map.biome, d, (along_t - lo) / span, px, py, wx);
                        return c;
                    }
                }
            }
            if edge_d < 0.0 && edge_d > -kerb {
                return if town || paved_corner { kerb_top } else { palette::shade(paving_base, 0.86) };
            }
            if edge_d >= 0.0 && edge_d < kerb {
                return if town { KERB_SHADOW } else { palette::shade(asphalt, 0.80) };
            }
            if !inside {
                return palette::TRANSPARENT;
            }
            // Paving or verge. Joints run along the edge, so a pavement reads as
            // flags and a verge as grass. A junction corner is always paving:
            // it is the kerbed corner of the block, and a green sliver between
            // two roads read as a lawn poking into the carriageway.
            if town || paved_corner {
                let along = match which {
                    0 | 2 => u * 5.5,
                    1 | 3 => v * 5.5,
                    _ => u * 5.5,
                };
                let slab = along.floor() as i32;
                let c = palette::jitter(paving_base, tex::hash2(slab, (x + y) & 7, 0xc9), 0.05);
                let c = grain(c, px, py, 0xca);
                if along.fract() < 0.10 {
                    palette::shade(c, 0.87)
                } else {
                    c
                }
            } else {
                // A verge: grass, with a worn lip at the kerb.
                let near = edge_d < 0.0 && edge_d > -3.0 * T;
                let base = if near { verge_worn } else { verge_base };
                let c = grain(palette::jitter(base, tex::hash2(px / 2, py / 2, salt), 0.07), px, py, salt ^ 3);
                if tex::hash2(px, py, salt ^ 5) > 0.90 {
                    palette::shade(c, 1.06)
                } else {
                    c
                }
            }
        });
    }
}

/// B83: the turning circle at the end of a cul-de-sac.
fn draw_turnaround(fb: &mut Framebuffer, cam: &Camera, map: &TileMap, x: i32, y: i32, wx: &WeatherLook) {
    let t = map.at(x, y);
    let z = level_px(map.surface_level_at(x as f32 + 0.5, y as f32 + 0.5));
    let (cx, cy) = cam.project(x as f32 + 0.5, y as f32 + 0.5, z);
    let (rx, ry) = (19.0f32, 9.5f32);
    let road_c = weatherise(CARRIAGEWAY, &t, wx, x, y);
    let kerb_c = weatherise(PAVING, &Tile { kind: Kind::Sidewalk, ..t }, wx, x, y);
    // The apron: asphalt with the kerb ring round it.
    tex::ellipse(fb, cx, cy + 1.0, rx + 2.0, ry + 1.2, KERB_SHADOW);
    tex::ellipse(fb, cx, cy, rx + 1.2, ry + 0.8, palette::shade(kerb_c, 1.05));
    tex::ellipse_px(fb, cx, cy, rx, ry, |px, py, _t| {
        grain(road_c, px, py, 0x3c)
    });
}

/// D140: the pack you can see.
///
/// * A **standing edge**: soft ground that meets something built holds the
///   fallen snow at its own depth — a 7.6 cm lawn edge stands 1 px, 30 cm
///   stands 3 px against an 18 px person. Drawn on the two edges the camera
///   actually sees, on the soft side, the height of `depth_cm`.
/// * A **ploughed heap**: what the winter service pushed off a cleared lane
///   banks up along the kerb, taller as the depth grows, a dirty grey once it
///   has been there a while.
fn draw_snow_edges(
    fb: &mut Framebuffer,
    map: &TileMap,
    x: i32,
    y: i32,
    p: &[Pt; 4],
    t: &Tile,
    t0: &Tile,
    wx: &WeatherLook,
    cleared: &Cleared,
) {
    // The two edges whose neighbour is drawn *earlier* than this tile (the
    // camera-facing backs: up and left). Whatever the band paints there stays,
    // because the neighbour has already finished painting.
    const E: [(usize, usize, i32, i32); 2] = [(0, 1, 0, -1), (3, 0, -1, 0)];

    let soft = matches!(
        t.kind,
        Kind::Grass | Kind::Meadow | Kind::Upland | Kind::DryGrass
    );
    let nb_soft = |dx: i32, dy: i32| -> bool {
        let n = map.at(x + dx, y + dy);
        !n.is_water()
            && matches!(
                n.kind,
                Kind::Grass | Kind::Meadow | Kind::Upland | Kind::DryGrass
            )
    };

    // ---- the standing edge between soft ground and something built ----
    // Drawn by the tile that owns the line on screen (the later one), so the
    // column climbs over the soft ground behind it and reads as a bank: 3 in
    // is about a pixel against an 18 px person. Both orders: a road under a
    // lawn draws it, and so does a lawn under a road.
    if !t.is_water() && wx.depth_cm >= 2.0 {
        for (a, b, dx, dy) in E {
            let ns = nb_soft(dx, dy);
            if ns == soft {
                continue;
            }
            let dpx = (wx.depth_px().round() as i32).clamp(1, 9);
            let snow = crate::snow::snow_colour();
            for k in 0..dpx {
                // The brightest line is the top of the bank; the foot picks up
                // a little grit off the road.
                let col = if k == 0 {
                    snow
                } else {
                    palette::mix(palette::shade(snow, 0.94), palette::rgb(0x8e, 0x92, 0x90), 0.06 + 0.16 * k as f32 / dpx as f32)
                };
                fb.line(
                    (p[a].0, p[a].1 - k as f32),
                    (p[b].0, p[b].1 - k as f32),
                    col,
                );
            }
        }
    }

    // ---- the ploughed heap along the kerb ----
    // `plough_tiles` marks the tile the heap sits on (the lane's neighbour),
    // never past one pass: 0 < level < 2 here means "heap, not cleared road".
    // The bank is drawn next to the cleared lane, on the lane: either by the
    // lane itself (its heap marker is behind it) or by the marker (its lane is
    // behind it) — whichever is drawn later owns the line.
    let heap_here = !t0.kind.is_lane()
        && !t0.is_water()
        && cleared.0.get(&(x, y)).copied().unwrap_or(0) == 1;
    let as_lane = t0.kind.is_lane() && cleared.at(x, y) > 0.01;
    if (heap_here || as_lane) && wx.depth_cm >= 3.0 {
        for (a, b, dx, dy) in E {
            let n = map.at(x + dx, y + dy);
            let nb_lane = n.kind.is_lane() && cleared.at(x + dx, y + dy) > 0.01;
            let matches = if as_lane {
                heap_here_of(map, x + dx, y + dy, cleared)
            } else {
                nb_lane
            };
            if !matches {
                continue;
            }
            let dpx = ((wx.depth_px() * 1.5).round() as i32).clamp(1, 10);
            let snow = crate::snow::snow_colour();
            for k in 0..dpx {
                // The bank rises off the kerb line, dirtier than fresh snow
                // and dirtier still at the foot; a dirty grey once the melt
                // went through it (the bank outlasts the cleared roads).
                let foot = 0.18 * k as f32 / dpx as f32;
                let col = palette::mix(
                    snow,
                    palette::rgb(0x8e, 0x92, 0x90),
                    (0.20 + foot + 0.18 * wx.slush).min(0.55),
                );
                let off = if as_lane { k as f32 } else { -(k as f32) };
                fb.line((p[a].0, p[a].1 + off), (p[b].0, p[b].1 + off), col);
            }
            if as_lane {
                // The kerb's own lip stays visible under the bank.
                fb.line(p[a], p[b], palette::shade(pal::SIDEWALK[1], 0.86));
            }
        }
    }
}

/// Is that tile one of the plough's heap markers (a non-lane at level 1)?
fn heap_here_of(map: &TileMap, x: i32, y: i32, cleared: &Cleared) -> bool {
    let t = map.at(x, y);
    !t.kind.is_lane()
        && !t.is_water()
        && cleared.0.get(&(x, y)).copied().unwrap_or(0) == 1
}

/// The kerb on a standalone sidewalk tile: a lit outer edge and a shadow.
fn draw_kerb_edge(fb: &mut Framebuffer, map: &TileMap, x: i32, y: i32, p: &[Pt; 4]) {
    let edges: [(usize, usize, i32, i32); 4] = [
        (0, 1, 0, -1),
        (1, 2, 1, 0),
        (2, 3, 0, 1),
        (3, 0, -1, 0),
    ];
    for (a, b, dx, dy) in edges {
        if map.at(x + dx, y + dy).kind.is_lane() {
            fb.line(p[a], p[b], palette::shade(pal::SIDEWALK[1], 0.78));
        }
    }
}

/// B83: an unpaved lane is two worn wheel ruts with a grassy crown between
/// them, a soft ragged edge against the verge, and no paint at all.
fn draw_track_ruts(fb: &mut Framebuffer, map: &TileMap, x: i32, y: i32, p: &[Pt; 4], look: &Ground) {
    let along_x = map.at(x - 1, y).kind.is_lane() || map.at(x + 1, y).kind.is_lane();
    let along_y = map.at(x, y - 1).kind.is_lane() || map.at(x, y + 1).kind.is_lane();
    if !(along_x ^ along_y) {
        return;
    }
    let dirt = look.dirt[3];
    let rut = palette::shade(dirt, 0.72);
    let crown = palette::mix(look.grass[2], dirt, 0.30);
    let salt = ((x as u32) << 8) ^ (y as u32) ^ 0x5b;
    let t = map.at(x, y);
    for tri in triangles(t.diagonal()) {
        tex::diamond_tri_px(fb, p, tri, |px, py, u, v| {
            let (along, across) = if along_x { (u, v) } else { (v, u) };
            let a = (across - 0.5).abs();
            // A ragged outer edge: the lane fades into the verge instead of
            // ending on a line.
            let wobble = (tex::hash2(px / 3, py / 3, salt ^ 7) - 0.5) * 0.10;
            if a > 0.34 + wobble {
                return palette::TRANSPARENT;
            }
            // The crown between the ruts keeps its grass, patchily.
            if a < 0.055 {
                if tex::hash2(px / 2, py / 2, salt ^ 9) > 0.45 {
                    return crown;
                }
            }
            let in_rut = (across - 0.30).abs() < 0.055 || (across - 0.70).abs() < 0.055;
            let mut c = if in_rut {
                rut
            } else {
                // Between and outside the ruts the dirt is thin enough for the
                // odd tuft to come through.
                if tex::hash2(px, py, salt ^ 11) > 0.86 {
                    crown
                } else {
                    dirt
                }
            };
            if tex::hash2(px / 2, py, salt ^ 13) > 0.93 {
                c = palette::shade(c, 0.88);
            }
            let _ = along;
            grain(c, px, py, salt ^ 15)
        });
    }
}

/// A kerbside lamp: a post, an arm over the road and a warm pool of light. Only
/// some paved tiles carry one, and only at night.
fn draw_lamp(fb: &mut Framebuffer, map: &TileMap, x: i32, y: i32, p: &[Pt; 4], glow: f32) {
    let h = map.tile_hash(x, y);
    if h < 0.45 {
        return;
    }
    // Post at the pavement side.
    let along_x = map.at(x - 1, y).kind.is_lane() && map.at(x + 1, y).kind.is_lane();
    let (px, py) = if along_x {
        (p[2].0, p[2].1)
    } else {
        (p[3].0, p[3].1)
    };
    let (px, py) = (px as i32, py as i32);
    let post = 8 * dd();
    // A 2-px post with a lit edge.
    fb.fill_rect(px, py - post, dd(), post, pal::OUTLINE);
    fb.fill_rect(px + 1, py - post, 1, post, palette::shade(pal::OUTLINE, 2.2));
    // An arm reaching over the carriageway.
    let dir = if along_x { -1 } else { -1 };
    let arm = 3 * dd();
    fb.line(
        (px as f32 + 1.0, py as f32 - post as f32),
        (px as f32 + 1.0 + (arm * dir) as f32, py as f32 - post as f32),
        palette::shade(pal::OUTLINE, 2.2),
    );
    let hx = px + 1 + arm * dir;
    // Lamp head.
    fb.fill_rect(hx - dd() / 2, py - post - 1, 2 * dd(), dd(), pal::LAMP_GLOW);
    fb.put_blended(hx, py - post - 2, pal::LAMP_GLOW, 0.8);
    // Warm pool on the road, fading with distance from the head.
    let strength = ((glow - 0.45) / 0.55).clamp(0.0, 1.0);
    // B36b: a real pool of light on the road, not a smudge.
    let rad = 9 * dd();
    for dy in 0..(5 * dd()) {
        for dx in -rad..=rad {
            let d = ((dx * dx) as f32 + (dy * 3) as f32).sqrt();
            let a = (1.0 - d / (rad as f32 + 2.0)).clamp(0.0, 1.0) * 0.80 * strength;
            if a > 0.02 {
                fb.put_blended(hx + dx, py - 1 + dy, pal::LAMP_GLOW, a);
            }
        }
    }
}

/// Centre-line dashes on straight road tiles.
fn draw_road_marking(fb: &mut Framebuffer, cam: &Camera, map: &TileMap, x: i32, y: i32) {
    let along_x = map.at(x - 1, y).kind == Kind::Road && map.at(x + 1, y).kind == Kind::Road;
    let along_y = map.at(x, y - 1).kind == Kind::Road && map.at(x, y + 1).kind == Kind::Road;
    if !along_x && !along_y {
        return;
    }
    if (x + y) % 2 != 0 {
        return;
    }
    let z = level_px(map.surface_level_at(x as f32 + 0.5, y as f32 + 0.5));
    // Two 2-px dashes per tile, so the line is continuous at 64-px tiles.
    for (t0, t1) in [(0.18f32, 0.36f32), (0.62, 0.80)] {
        for k in 0..2 {
            let o = k as f32 * 0.032;
            if along_x && !along_y {
                let a = cam.project(x as f32 + t0, y as f32 + 0.5 + o, z);
                let b = cam.project(x as f32 + t1, y as f32 + 0.5 + o, z);
                fb.line(a, b, pal::ROAD_LINE);
            } else if along_y && !along_x {
                let a = cam.project(x as f32 + 0.5 + o, y as f32 + t0, z);
                let b = cam.project(x as f32 + 0.5 + o, y as f32 + t1, z);
                fb.line(a, b, pal::ROAD_LINE);
            }
        }
    }
}

/// A manhole cover on some straight asphalt tiles (D54): a dark disc with a
/// rim, sitting in the carriageway.
fn draw_manhole(fb: &mut Framebuffer, cam: &Camera, map: &TileMap, x: i32, y: i32) {
    if map.at(x, y).kind != Kind::Road {
        return;
    }
    let h = map.tile_hash(x, y);
    if h < 0.55 {
        return;
    }
    let along_x = map.at(x - 1, y).kind.is_lane() && map.at(x + 1, y).kind.is_lane();
    let along_y = map.at(x, y - 1).kind.is_lane() && map.at(x, y + 1).kind.is_lane();
    if along_x == along_y {
        return;
    }
    // Put it in the near half of the carriageway so a kerb does not cover it.
    let (fx, fy) = if along_x {
        (x as f32 + 0.35 + 0.3 * h, y as f32 + 0.72)
    } else {
        (x as f32 + 0.72, y as f32 + 0.35 + 0.3 * h)
    };
    let z = level_px(map.surface_level_at(fx, fy));
    let (sx, sy) = cam.project(fx, fy, z);
    // An iso circle is a 2:1 ellipse.
    tex::ellipse(fb, sx, sy, 3.0 * dd() as f32, 1.5 * dd() as f32, palette::shade(pal::ROAD[1], 0.62));
    tex::ellipse(fb, sx, sy - 0.5, 2.0 * dd() as f32, 1.0 * dd() as f32, palette::shade(pal::ROAD[1], 0.78));
    // Two slots and a highlight on the rim.
    fb.put(sx as i32, sy as i32, palette::shade(pal::ROAD[1], 0.55));
    fb.put(sx as i32 + 1, sy as i32, palette::shade(pal::ROAD[1], 0.55));
    fb.line((sx - 2.0, sy - 1.5), (sx + 2.0, sy - 1.5), palette::shade(pal::ROAD[1], 1.25));
}

/// A gutter drain beside the kerb on some road tiles (D54).
fn draw_drain(fb: &mut Framebuffer, cam: &Camera, map: &TileMap, x: i32, y: i32) {
    if map.at(x, y).kind != Kind::Road {
        return;
    }
    let h = map.tile_hash(x, y);
    if h > 0.30 {
        return;
    }
    let along_x = map.at(x - 1, y).kind.is_lane() && map.at(x + 1, y).kind.is_lane();
    let along_y = map.at(x, y - 1).kind.is_lane() && map.at(x, y + 1).kind.is_lane();
    if along_x == along_y {
        return;
    }
    let (fx, fy) = if along_x {
        (x as f32 + 0.5, y as f32 + 0.93)
    } else {
        (x as f32 + 0.93, y as f32 + 0.5)
    };
    let z = level_px(map.surface_level_at(fx, fy));
    let (sx, sy) = cam.project(fx, fy, z);
    // A grate: a dark rectangle with bars along the kerb.
    fb.fill_rect(sx as i32 - 3, sy as i32 - 1, 6, 3, palette::shade(pal::OUTLINE, 1.3));
    for k in 0..3 {
        fb.put(sx as i32 - 2 + k * 2, sy as i32 - 1, palette::shade(pal::OUTLINE, 0.8));
        fb.put(sx as i32 - 2 + k * 2, sy as i32, palette::shade(pal::OUTLINE, 0.8));
    }
    fb.put(sx as i32 - 3, sy as i32 + 1, palette::shade(pal::SIDEWALK[1], 1.05));
}

/// Screen anchor and surface height of a prop standing on a tile.
fn prop_anchor(cam: &Camera, map: &TileMap, x: i32, y: i32) -> (i32, i32) {
    let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
    let mut z = level_px(map.surface_level_at(fx, fy));
    // B70: the smoothed ground under the prop (centre of the tile: the mean).
    let dz = map.soft_dz(x, y);
    z += (dz.iter().map(|&d| d as i32).sum::<i32>() as f32 / 4.0).round() as i32;
    let (sx, sy) = cam.project(fx, fy, z);
    (sx as i32, sy as i32)
}

fn draw_prop(
    fb: &mut Framebuffer,
    cam: &Camera,
    map: &TileMap,
    x: i32,
    y: i32,
    land_y: i32,
    season: &SeasonLook,
    snow: f32,
    look: &Ground,
    claims: &[u8],
    derived: &[Option<Prop>],
) {
    let t = map.at(x, y);
    // B69: whatever tree the sway layer held for this tile is stale now.
    crate::sway::forget(x, y);
    let (cx, cy) = prop_anchor(cam, map, x, y);
    // A prop standing behind the horizon is out of the world: skip it whole, so
    // it can neither float in the sky band nor be cut by the land line (B42b).
    if cy < land_y - 6 {
        return;
    }
    // B197: on a small screen the ground under the land line is dissolved into the
    // air, so a bench, a stall or a lamp rooted there floats over the sky (trees
    // have the same rule, B192). The product view keeps the line above.
    if fb.h.saturating_sub(land_y.max(0) as usize) < 1000
        && cy < crate::scene::tree_floor(land_y.max(0) as usize, fb.h)
        && !matches!(map.at(x, y).prop, Prop::Tree { .. })
    {
        return;
    }
    // The prop this tile draws: the stored one, else the derived garden/street
    // tree the planting pass put here (B74: the sim's map is left alone, so a
    // garden tree never reaches a save).
    let stored = t.prop;
    let orchard = crate::farmland::orchard_prop(map, x, y, look.biome);
    let prop = if let (Prop::None, Some(o)) = (stored, orchard) {
        o
    } else if stored != Prop::None {
        stored
    } else {
        derived
            .get((y * map.w + x) as usize)
            .copied()
            .flatten()
            .unwrap_or(Prop::None)
    };
    // B251 stage 4: a burn scar's edge crosses the tile lines; the ground of
    // a tile beside one (or under a charred snag) takes its share of the black.
    if !matches!(prop, Prop::Burnt(_)) && matches!(t.kind, Kind::Grass | Kind::Meadow | Kind::Upland | Kind::DryGrass | Kind::Dirt | Kind::Sand | Kind::Scree) {
        if let Some(sc) = scar_ring(map, x, y) {
            paint_scar(fb, cx, cy, &sc, snow);
        }
    }
    if prop == Prop::None {
        return;
    }
    // B309: ground cover is scattered over the whole tile, its back blades up to
    // half a tile above the anchor. On the tile row the land line crosses, the
    // ground behind the line is masked into the far land (`mask_above_land`) but
    // the blades are kept, so a clump of grass or reeds stood on the haze (the
    // gate's 12 `floating` faults). Low cover on such a tile is not drawn; trees,
    // stumps and anything with a trunk keep the B42b rule above.
    if ground_cover(prop) && cy - map::iso_consts::half_h() < land_y {
        return;
    }
    // Draw-time cleaning (B74): a prop whose footprint or crown would touch a
    // road, a rail bed, a paving, a plaza or a wall is never drawn. A small
    // species may stand a pixel off a wall, so it is kept in the margin.
    if crate::planting::skip_prop(map, claims, x, y, prop) {
        return;
    }
    // In a closed wood the trunks are shaded out and run short: that is what
    // makes a wood read as a mass of foliage rather than a field of poles (B42b).
    let dense = matches!(prop, Prop::Tree { .. })
        && [(-1, -1), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)]
            .iter()
            .filter(|(dx, dy)| map.at(x + dx, y + dy).prop.is_tree())
            .count()
            >= 4;
    match prop {
        Prop::None => {}
        Prop::Tree {
            species,
            size,
            variant,
        } => {
            let jitter = map.tile_hash(x, y);
            // B69: a tree that sways is not painted into the static layer. It is
            // drawn once, at rest, into the sway layer's sprite store, and only
            // its depth silhouette lands here (see `sway`).
            if crate::sway::sways(species) && crate::sway::active() {
                capture_sway_tree(
                    fb, x, y, cx, cy, species, size, variant, jitter, season, snow, dense, look,
                );
                return;
            }
            draw_tree_dispatch(fb, cx, cy, species, size, variant, jitter, season, snow, dense, true, look);
        }
        Prop::Bush(v) => draw_bush(fb, cx, cy, v, map.tile_hash(x, y), snow, look),
        Prop::Boulder(v) => draw_boulder(fb, cx, cy, v, map.tile_hash(x, y), look),
        Prop::Meadow(v) => draw_meadow(fb, cx, cy, v, map.tile_hash(x, y), snow, look),
        Prop::TallGrass(v) => draw_tall_grass(fb, cx, cy, v, map.tile_hash(x, y), snow, look),
        Prop::Reeds(v) => draw_reeds(fb, cx, cy, v, map.tile_hash(x, y), look),
        Prop::Log(v) => draw_log(fb, cx, cy, v, map.tile_hash(x, y), look),
        Prop::Stone(v) => draw_stones(fb, cx, cy, v, map.tile_hash(x, y), look),
        Prop::Sapling { species, variant } => {
            draw_sapling(fb, cx, cy, species, variant, map.tile_hash(x, y), season, snow, look)
        }
        Prop::Snag { species, variant } => draw_snag(fb, cx, cy, species, variant, map.tile_hash(x, y), snow, look),
        Prop::Rubble(v) => draw_rubble(fb, cx, cy, v, map.tile_hash(x, y), snow, look),
        Prop::Scrub(v) => draw_scrub(fb, cx, cy, v, map.tile_hash(x, y), season, snow, look),
        // The scar's edge is a field over the map (see `Scar`), not the tiles.
        Prop::Burnt(v) => draw_burnt(fb, cx, cy, v, map.tile_hash(x, y), snow, look, scar_ring(map, x, y)),
    }
}

/// The species dispatch for one tree standing at `(cx, cy)`.
#[allow(clippy::too_many_arguments)]
fn draw_tree_dispatch(
    fb: &mut Framebuffer,
    cx: i32,
    cy: i32,
    species: TreeSpecies,
    size: u8,
    variant: u8,
    jitter: f32,
    season: &SeasonLook,
    snow: f32,
    dense: bool,
    shade: bool,
    look: &Ground,
) {
    if crate::worldscale::is_real() && is_exotic(species) {
        // B109: the desert, tropical and park trees are drawn at the old size
        // and grown in one step (nearest neighbour): their hand-tuned silhouettes
        // are not parameterised yet.
        scaled_via_scratch(fb, cx, cy, |s, x, y| {
            let _g = crate::worldscale::suspend();
            draw_tree_dispatch(s, x, y, species, size, variant, jitter, season, snow, dense, shade, look);
        });
        return;
    }
    if species == TreeSpecies::Cactus {
        draw_cactus(fb, cx, cy, size, variant, jitter, look);
    } else if species == TreeSpecies::Joshua {
        draw_joshua(fb, cx, cy, size, variant, jitter, look);
    } else if species == TreeSpecies::FanPalm {
        draw_fan_palm(fb, cx, cy, size, variant, jitter, look);
    } else if species == TreeSpecies::Flamboyant {
        draw_flowering(fb, cx, cy, size, variant, jitter, look);
    } else if species == TreeSpecies::Mangrove {
        draw_mangrove(fb, cx, cy, size, variant, jitter, look);
    } else if species == TreeSpecies::Acacia {
        draw_acacia(fb, cx, cy, size, variant, jitter, look);
    } else if species == TreeSpecies::Baobab {
        draw_baobab(fb, cx, cy, size, variant, jitter, look);
    } else if species == TreeSpecies::BaldCypress {
        draw_bald_cypress(fb, cx, cy, size, variant, jitter, look);
    } else if species == TreeSpecies::Olive {
        draw_olive(fb, cx, cy, size, variant, jitter, look);
    } else if species.is_park_accent() {
        draw_park_tree(fb, cx, cy, size, species, variant, jitter, season, snow, look);
    } else if species.kind() == TreeKind::Conifer {
        draw_conifer(fb, cx, cy, size, variant, jitter, season, species, snow, dense && shade, dense, look);
    } else {
        draw_broadleaf_season(fb, cx, cy, size, variant, jitter, season, species, snow, dense && shade, dense, look);
    }
}

/// B69: the soft shade a closed wood lays on the floor under a crown. It is
/// ground, so it stays in the static layer when the tree itself moves out.
fn sway_ground_shade(
    fb: &mut Framebuffer,
    cx: i32,
    cy: i32,
    species: TreeSpecies,
    size: u8,
    jitter: f32,
    season: &SeasonLook,
    snow: f32,
    dense: bool,
    look: &Ground,
) {
    if !dense
        || matches!(
            species,
            TreeSpecies::Cactus
                | TreeSpecies::Joshua
                | TreeSpecies::FanPalm
                | TreeSpecies::Flamboyant
                | TreeSpecies::Mangrove
                | TreeSpecies::Acacia
                | TreeSpecies::Baobab
                | TreeSpecies::BaldCypress
                | TreeSpecies::Olive
        )
        || species.is_park_accent()
    {
        return;
    }
    if species.kind() == TreeKind::Conifer {
        let w0 = match species {
            TreeSpecies::Pine => 22.0,
            TreeSpecies::Spruce => 18.0,
            TreeSpecies::Fir => 14.0,
            TreeSpecies::Cedar => 26.0,
            _ => 18.0,
        };
        let boost = if size > 0 { 1.28 } else { 1.0 };
        let w = w0 * boost * (0.9 + 0.2 * jitter);
        canopy_shade(fb, cx, cy, (w * 0.55) as i32, (w * 0.24) as i32, snow, look);
    } else if !broadleaf_bare(species, jitter, season, snow) && snow <= 0.12 {
        let crown = crown_for(species, size > 0, jitter);
        canopy_shade(fb, cx, cy, (crown.w * 0.62) as i32, (crown.w * 0.28) as i32, snow, look);
    }
}

/// B302: lying snow sheds a deciduous crown. Autumn leaves and a snowed ground
/// are not a pair that lasts: the leaves are down before the snow lies, and the
/// gate showed full yellow crowns over a white lawn. Once the cover is real a
/// broadleaf drops its leaves; the deeper the snow, the more of the wood is
/// bare, and a per-tree threshold leaves a few holdouts under a thin cover.
fn snow_sheds(snow: f32, jitter: f32) -> bool {
    snow > 0.25 + 0.45 * (jitter * 3.7).fract()
}

/// Does `draw_broadleaf_season` draw this tree as bare winter branches?
/// (Exactly its own test, so the ground shade and the tree agree; B302: lying
/// snow sheds the crown too.)
fn broadleaf_bare(sp: TreeSpecies, jitter: f32, season: &SeasonLook, snow: f32) -> bool {
    (season.bare_for_sp(sp, jitter) > 0.72 && season.blossom_for_sp(sp, jitter) < 0.2) || snow_sheds(snow, jitter)
}

/// B69: draw one swaying tree into the sway layer's sprite store, put its
/// ground shade and its depth silhouette into the static layer.
#[allow(clippy::too_many_arguments)]
fn capture_sway_tree(
    fb: &mut Framebuffer,
    x: i32,
    y: i32,
    cx: i32,
    cy: i32,
    species: TreeSpecies,
    size: u8,
    variant: u8,
    jitter: f32,
    season: &SeasonLook,
    snow: f32,
    dense: bool,
    look: &Ground,
) {
    sway_ground_shade(fb, cx, cy, species, size, jitter, season, snow, dense, look);
    crate::sway::with_sink(|layer| {
        let scratch = layer.scratch(cx, cy);
        draw_tree_dispatch(scratch, cx, cy, species, size, variant, jitter, season, snow, dense, false, look);
        layer.insert(fb, (x, y), (cx, cy), species);
    });
}

/// Shape and colour of one species' crown (D64). `variant` jitters these per
/// tree, so two oaks side by side are never identical.
#[derive(Clone, Copy)]
struct Crown {
    /// Canopy width and height at size 0 (px), and the trunk.
    w: f32,
    h: f32,
    trunk: i32,
    trunk_w: i32,
    /// 0 = a round crown, 1 = a willow's hanging curtain.
    droop: f32,
    /// Where the crown sits on the trunk (0 = on top, 1 = half-way down).
    low: f32,
    /// Autumn colour bias: (r, g, b) the season's turn is pulled towards.
    autumn: [u8; 3],
    /// How strongly `autumn` applies.
    autumn_bias: f32,
    /// How many clumps the crown is built from, and how far they spread
    /// (as a fraction of the crown radius): 1 = a single oval, 3 = a lobed oak.
    lobes: u8,
    spread: f32,
}

fn crown_for(sp: TreeSpecies, big: bool, jitter: f32) -> Crown {
    let (w, h, trunk, trunk_w) = match sp {
        TreeSpecies::Oak => (26.0, 24.0, 12, 3),
        TreeSpecies::Maple => (24.0, 22.0, 11, 3),
        TreeSpecies::Birch => (18.0, 28.0, 14, 2),
        TreeSpecies::Beech => (23.0, 25.0, 12, 3),
        TreeSpecies::Elm => (22.0, 30.0, 15, 3),
        TreeSpecies::Willow => (25.0, 20.0, 11, 3),
        TreeSpecies::Poplar => (16.0, 33.0, 15, 3),
        TreeSpecies::Apple => (16.0, 14.0, 8, 2),
        TreeSpecies::Cherry => (18.0, 16.0, 9, 2),
        _ => (22.0, 24.0, 12, 3),
    };
    let k = if big { 1.55 } else { 1.0 } * (0.90 + 0.20 * jitter);
    // B109: a street tree is 9-14 m at the real scale, a trunk is a person's
    // width (about 0.4 m) and the crown has more leaf clumps.
    let tk = crate::worldscale::tree_k();
    let real = tk != 1.0;
    let (w, h) = (w * tk, h * tk);
    let trunk = (trunk as f32 * tk).round() as i32;
    let trunk_w = if real { trunk_w * 2 + 1 } else { trunk_w };
    let autumn = match sp {
        TreeSpecies::Maple => [0xd2, 0x45, 0x2c],     // scarlet
        TreeSpecies::Oak => [0xb2, 0x7a, 0x2e],       // bronze
        TreeSpecies::Birch => [0xe8, 0xd0, 0x4a],     // yellow
        TreeSpecies::Beech => [0xc4, 0x84, 0x3a],     // copper
        TreeSpecies::Elm => [0xd8, 0xb0, 0x3c],
        TreeSpecies::Willow => [0xd8, 0xd0, 0x62],    // yellow-green
        TreeSpecies::Poplar => [0xe2, 0xbe, 0x46],
        TreeSpecies::Apple => [0xd8, 0x8a, 0x3a],
        TreeSpecies::Cherry => [0xd8, 0x5a, 0x3a],
        _ => [0xb8, 0x8a, 0x3a],
    };
    let autumn_bias = match sp {
        TreeSpecies::Maple | TreeSpecies::Cherry => 0.75,
        TreeSpecies::Oak | TreeSpecies::Beech => 0.45,
        TreeSpecies::Birch | TreeSpecies::Poplar | TreeSpecies::Willow | TreeSpecies::Elm => 0.6,
        TreeSpecies::Apple => 0.5,
        _ => 0.4,
    };
    let (lobes, spread) = match sp {
        TreeSpecies::Oak => (3, 0.55),
        TreeSpecies::Maple => (3, 0.50),
        TreeSpecies::Beech => (3, 0.42),
        TreeSpecies::Elm => (2, 0.45),
        TreeSpecies::Birch => (2, 0.30),
        TreeSpecies::Poplar => (1, 0.0),
        TreeSpecies::Willow => (3, 0.60),
        TreeSpecies::Apple => (3, 0.35),
        TreeSpecies::Cherry => (3, 0.38),
        _ => (2, 0.35),
    };
    Crown {
        w: w * k,
        h: h * k,
        trunk: (trunk as f32 * (if big { 1.5 } else { 1.0 })) as i32,
        trunk_w,
        droop: if sp == TreeSpecies::Willow { 1.0 } else { 0.0 },
        low: match sp {
            TreeSpecies::Willow => 0.45,
            TreeSpecies::Apple => 0.30,
            TreeSpecies::Cherry => 0.28,
            _ => 0.10,
        },
        autumn,
        autumn_bias,
        lobes: if real { lobes + 1 } else { lobes },
        spread,
    }
}

/// Canopy tones for one deciduous tree: the season's greens turned towards its
/// autumn colour by `turn`, and optionally washed with blossom.
fn canopy_tones(season: &SeasonLook, turn: f32, blossom: f32) -> [Color; 3] {
    let mut out = [[0u8; 3]; 3];
    // B76: spring's first leaf is a pale yellow-green, not summer's dark green.
    let fresh = season.fresh.clamp(0.0, 1.0);
    let new_leaf = [[0xa2, 0xd0, 0x58], [0x84, 0xbc, 0x4a], [0x60, 0x9c, 0x40]];
    for k in 0..3 {
        let g = season.green[k];
        let t = season.turn[k];
        let mut c = [
            (g[0] as f32 + (t[0] as f32 - g[0] as f32) * turn) as u8,
            (g[1] as f32 + (t[1] as f32 - g[1] as f32) * turn) as u8,
            (g[2] as f32 + (t[2] as f32 - g[2] as f32) * turn) as u8,
        ];
        if fresh > 0.01 {
            let w = fresh * if k == 0 { 0.70 } else { 0.55 };
            c = [
                (c[0] as f32 + (new_leaf[k][0] as f32 - c[0] as f32) * w) as u8,
                (c[1] as f32 + (new_leaf[k][1] as f32 - c[1] as f32) * w) as u8,
                (c[2] as f32 + (new_leaf[k][2] as f32 - c[2] as f32) * w) as u8,
            ];
        }
        if blossom > 0.05 {
            let pink = [[0xf6, 0xd2, 0xe0], [0xf2, 0xb8, 0xcc], [0xd8, 0x96, 0xb0]][k];
            c = [
                (c[0] as f32 + (pink[0] as f32 - c[0] as f32) * blossom) as u8,
                (c[1] as f32 + (pink[1] as f32 - c[1] as f32) * blossom) as u8,
                (c[2] as f32 + (pink[2] as f32 - c[2] as f32) * blossom) as u8,
            ];
        }
        out[k] = c;
    }
    [
        palette::rgb(out[0][0], out[0][1], out[0][2]),
        palette::rgb(out[1][0], out[1][1], out[1][2]),
        palette::rgb(out[2][0], out[2][1], out[2][2]),
    ]
}

/// A deciduous tree with the season on it (B28, D54, D64): the crown shape,
/// trunk and autumn colour come from the species, and `variant` + the tile hash
/// vary size, lean and hue so no two neighbours look stamped. Green in summer,
/// blossom in spring, turning per species in autumn, bare branches in winter.
#[allow(clippy::too_many_arguments)]
fn draw_broadleaf_season(
    fb: &mut Framebuffer,
    cx: i32,
    cy: i32,
    size: u8,
    variant: u8,
    jitter: f32,
    season: &SeasonLook,
    sp: TreeSpecies,
    snow: f32,
    shade_ground: bool,
    dense: bool,
    look: &Ground,
) {
    let turn = season.turn_for_sp(sp, jitter);
    // The blossom trees are the orchard ones; B76: a good share of the other
    // broadleaves flower too (plum, magnolia, hawthorn), so a spring street is
    // visibly in flower instead of one rare orchard row.
    let blossom = season.blossom_for_sp(sp, jitter);
    // B302: lying snow sheds the crown, so a snowed tree is never in flower.
    if let (Some(b), true) = (bloomer(sp, jitter), blossom >= 0.2 && !snow_sheds(snow, jitter)) {
        // B207 r2: a tree in flower is drawn as flowers on its own wood, not
        // as a leaf crown washed pink.
        let leaf = 1.0 - season.bare_for_sp(sp, jitter);
        draw_blossom_tree(fb, cx, cy, size, jitter, sp, b, blossom, leaf, season, snow, dense, look);
        return;
    }
    if (season.bare_for_sp(sp, jitter) > 0.72 && blossom < 0.2) || snow_sheds(snow, jitter) {
        draw_bare_tree(fb, cx, cy, size, variant, jitter, snow, look, sp, dense);
        // A few fallen leaves at the foot — not under the snow (B302).
        if season.litter > 0.05 && snow < 0.3 {
            let n = (season.litter * 9.0) as i32;
            for i in 0..n {
                let a = jitter * 21.0 + i as f32 * 1.9;
                let dx = ((a.cos() * 10.0) as i32).clamp(-10, 10);
                let dy = ((a.sin() * 5.0) as i32 + 1).clamp(-3, 5);
                let c = season.turn[(i as usize) % 3];
                fb.put(cx + dx, cy + dy, palette::rgb(c[0], c[1], c[2]));
            }
        }
        return;
    }
    let crown = crown_for(sp, size > 0, jitter);
    // Per-tree hue jitter: a canopy two steps off its neighbour's.
    let hue = (jitter * 5.0).fract() - 0.5;
    // Inside a closed wood the floor is shaded by the canopy above: without it
    // the crowns read as balloons floating over bright grass (B42b).
    if shade_ground && snow <= 0.12 {
        canopy_shade(fb, cx, cy, (crown.w * 0.62) as i32, (crown.w * 0.28) as i32, snow, look);
    }
    let (light, mid, dark) = {
        let tone = canopy_tones(season, turn, blossom);
        let (mut l, mut m, mut d) = (tone[0], tone[1], tone[2]);
        let a = (0.6 + 0.5 * hue.clamp(-0.5, 0.5)).clamp(0.75, 1.15);
        l = palette::shade(l, a);
        m = palette::shade(m, a * 0.99);
        d = palette::shade(d, a * 0.97);
        // The species' own autumn colour, so a maple goes scarlet and a birch
        // yellow even when the season's turn is shared.
        if turn > 0.18 {
            let t = (turn * crown.autumn_bias).min(1.0);
            let au = palette::rgb(crown.autumn[0], crown.autumn[1], crown.autumn[2]);
            l = palette::mix(l, palette::shade(au, 1.1), t * 0.75);
            m = palette::mix(m, au, t * 0.8);
            d = palette::mix(d, palette::shade(au, 0.82), t * 0.8);
        }
        (l, m, d)
    };
    let trunk_col = if sp == TreeSpecies::Birch {
        // Birch bark: pale with dark marks.
        palette::rgb(0xd8, 0xd4, 0xc8)
    } else {
        look.trunk
    };
    // Per-tree lean: the crown sits a pixel or two off the trunk's foot.
    let lean = ((jitter * 17.0).fract() - 0.5) * 3.0;
    let canopy_w = crown.w;
    let canopy_h = crown.h;
    // A tree inside a closed wood shows only a short trunk.
    let trunk_h = (((crown.trunk as f32) * if dense { 0.55 } else { 1.0 }) as i32).max(3);
    let trunk_w = crown.trunk_w;
    // Trunk with bark texture and a root flare.
    fb.fill_rect(cx - trunk_w / 2, cy - trunk_h, trunk_w, trunk_h + 1, trunk_col);
    fb.fill_rect(cx - trunk_w / 2 - 1, cy - 1, 1, 1, palette::shade(trunk_col, 0.85));
    if sp == TreeSpecies::Birch {
        for i in 0..(trunk_h / 3).max(1) {
            let yy = cy - 2 - i * 3;
            fb.put(cx - trunk_w / 2, yy, palette::shade(trunk_col, 0.62));
            fb.put(cx, yy - 1, palette::shade(trunk_col, 0.7));
        }
    } else {
        fb.fill_rect(cx + trunk_w / 2 - 1, cy - trunk_h, 1, trunk_h, palette::shade(trunk_col, 0.78));
    }
    // The canopy: an ellipse of leaf clumps, lit from the upper left.
    let ccx = cx as f32 + lean;
    let ccy = (cy - trunk_h) as f32 - canopy_h * (0.5 - crown.low);
    let rx = canopy_w * 0.5;
    let ry = canopy_h * 0.5;
    let salt = (jitter * 4096.0) as u32;
    // The crown is one to three overlapping clumps, so a species has its own
    // silhouette (a lobed oak, a slim poplar) instead of one egg for all.
    let clumps = crown.lobes.max(1) as usize;
    let mut clump = |ox: f32, oy: f32, sx: f32, sy: f32| {
        let cxx = ccx + ox;
        let cyy = ccy + oy;
        let rrx = rx * sx;
        let rry = ry * sy;
        tex::ellipse_px(fb, cxx, cyy, rrx, rry, |px, py, d| {
        // Leaf clumps: a low-frequency patch hash picks light or shadow, and a
        // fine hash dithers inside the patch, so the canopy has structure
        // without a lattice pattern.
        let patch = tex::hash2(px / 3, py / 3, salt);
        let fine_px = tex::hash2(px, py, salt ^ 0x51);
        // Light from the upper left: a soft radial term plus the diagonal, both
        // dithered by the clump hash so the canopy has no hard banding.
        let lit = ((px as f32 - cxx) / rrx + (py as f32 - cyy) / rry) * 0.6
            + (1.0 - d) * 0.5
            + (patch - 0.5) * 0.5;
        let mut c = if lit < -0.15 {
            light
        } else if lit > 0.55 {
            dark
        } else {
            mid
        };
        if patch > 0.66 {
            c = palette::shade(c, 1.07); // a clump catching the sun
        } else if patch < 0.30 {
            c = palette::shade(c, 0.90); // a shaded gap between clumps
        }
        if fine_px > 0.74 {
            c = palette::shade(c, 1.05);
        } else if fine_px < 0.24 {
            c = palette::shade(c, 0.96);
        }
        if d > 0.90 {
            c = palette::shade(c, 0.92); // the canopy's rim darkens
        }
        c
        });
    };
    for i in 0..clumps {
        let a = jitter * 9.0 + i as f32 * (std::f32::consts::TAU / clumps as f32);
        let (ox, oy, s) = if clumps == 1 {
            (0.0, 0.0, 1.0)
        } else {
            (
                a.cos() * rx * crown.spread,
                a.sin() * ry * crown.spread * 0.6,
                0.68 + 0.12 * ((a * 1.7).sin() * 0.5 + 0.5),
            )
        };
        clump(ox, oy, s, s);
    }
    // B76: snow lying on the crown. It sits on the top of the clumps and thins
    // towards the underside, so a snowed tree keeps its dark shape below.
    if snow > 0.08 {
        for i in 0..clumps {
            let a = jitter * 9.0 + i as f32 * (std::f32::consts::TAU / clumps as f32);
            let (ox, oy, s) = if clumps == 1 {
                (0.0, 0.0, 1.0)
            } else {
                (
                    a.cos() * rx * crown.spread,
                    a.sin() * ry * crown.spread * 0.6,
                    0.68 + 0.12 * ((a * 1.7).sin() * 0.5 + 0.5),
                )
            };
            snow_cap(fb, ccx + ox, ccy + oy, rx * s, ry * s, snow, salt ^ (i as u32));
        }
    }
    // A few leaf tips breaking the silhouette, so the canopy is not a smooth
    // blob at 1x.
    for i in 0..6 {
        let a = jitter * 31.0 + i as f32 * 1.37;
        let (dx, dy) = (a.cos(), a.sin() * 0.6);
        let px = ccx + dx * (rx + 1.5);
        let py = ccy + dy * (ry + 1.5);
        fb.put(px as i32, py as i32, if i % 2 == 0 { light } else { mid });
    }
    // A willow's curtain: strands hanging off the crown, thinning at the tips.
    if crown.droop > 0.0 {
        let n = (5.0 + jitter * 4.0) as i32;
        for i in 0..n {
            let f = i as f32 / n as f32 - 0.5;
            let x = ccx + f * canopy_w * 1.05;
            if (x - ccx).abs() > rx * 1.1 {
                continue;
            }
            let len = (6.0 + 9.0 * (1.0 - f.abs() * 1.6).max(0.0) + jitter * 4.0) as i32;
            let base = (ccy + ry * 0.55) as i32;
            for k in 0..len {
                let c = if k > len * 2 / 3 { dark } else { mid };
                fb.put(x as i32 + ((k as f32 * 0.25).sin() * 0.6) as i32, base + k, c);
            }
        }
    }
    // Autumn leaves under a tree that is still holding some.
    if season.litter > 0.05 && turn > 0.35 {
        let n = (season.litter * 6.0) as i32;
        for i in 0..n {
            let a = jitter * 17.0 + i as f32 * 2.3;
            let dx = ((a.cos() * 8.0) as i32).clamp(-8, 8);
            let dy = ((a.sin() * 3.0) as i32 + 3).clamp(0, 6);
            let c = season.turn[(i as usize) % 3];
            fb.put(cx + dx, cy + dy, palette::rgb(c[0], c[1], c[2]));
        }
    }
    // B76: petals on the ground under a tree in flower — petals, not leaves,
    // so the spring pavement reads pink.
    if blossom > 0.15 {
        let n = (blossom * 8.0) as i32;
        for i in 0..n {
            let a = jitter * 23.0 + i as f32 * 2.7;
            let dx = ((a.cos() * 9.0) as i32).clamp(-9, 9);
            let dy = ((a.sin() * 3.5) as i32 + 3).clamp(0, 6);
            let c = [[0xf6, 0xd2, 0xe0], [0xfa, 0xe4, 0xec], [0xf2, 0xb8, 0xcc]]
                [(i as usize) % 3];
            fb.put(cx + dx, cy + dy, palette::rgb(c[0], c[1], c[2]));
        }
    }
    let _ = variant;
}

/// B76: a load of snow on a deciduous crown. Patchy, lit on the top-left, so a
/// snowed tree reads as snowed and not as a white blob. B153a: the load is not
/// always snow — the material is the weather's own (glaze ice, slush, rime).
fn snow_cap(fb: &mut Framebuffer, cx: f32, cy: f32, rx: f32, ry: f32, snow: f32, salt: u32) {
    let cap = crate::snow::snow_colour();
    let shade = crate::snow::shade_colour();
    let x0 = (cx - rx) as i32;
    let x1 = (cx + rx) as i32;
    let y0 = (cy - ry) as i32;
    for py in y0..=cy as i32 {
        for px in x0..=x1 {
            let nx = (px as f32 - cx) / rx.max(1.0);
            let ny = (py as f32 - cy) / ry.max(1.0);
            if nx * nx + ny * ny > 1.0 {
                continue;
            }
            let upper = (-ny).clamp(0.0, 1.0);
            let coverage = snow * (0.22 + 0.78 * upper);
            let h = tex::hash2(px, py, salt ^ 0x7A15);
            if h > 0.22 + 0.74 * coverage {
                continue;
            }
            // The lower rim keeps a colder blue; the top catches the light.
            let c = if upper > 0.55 { cap } else { shade };
            fb.put_blended(px, py, c, (0.55 + 0.42 * coverage).min(0.96));
        }
    }
}

/// A soft patch of shade on the ground, for the floor of a closed wood.
fn canopy_shade(fb: &mut Framebuffer, cx: i32, cy: i32, rx: i32, ry: i32, snow: f32, look: &Ground) {
    if snow > 0.05 {
        // B153a round 3: under snow, only evergreens cast a faint, thin ring at
        // the drip line — never a bright green disc.
        let ring_col = palette::shade(crate::snow::shade_colour(), 0.76);
        let rx_f = rx.max(1) as f32;
        let ry_f = ry.max(1) as f32;
        for dy in -ry..=ry {
            for dx in -rx..=rx {
                let d2 = (dx as f32 / rx_f).powi(2) + (dy as f32 / ry_f).powi(2);
                if !(0.66..=1.0).contains(&d2) {
                    continue;
                }
                let band = 1.0 - ((d2 - 0.83).abs() / 0.17).min(1.0);
                fb.put_blended(cx + dx, cy - 2 + dy, ring_col, 0.18 * band);
            }
        }
        return;
    }
    let shade = palette::mix(look.grass[2], palette::rgb(0x14, 0x22, 0x12), 0.55);
    for dy in -ry..=ry {
        let t = dy as f32 / ry.max(1) as f32;
        let half = (rx as f32 * (1.0 - t * t).max(0.0).sqrt()) as i32;
        for dx in -half..=half {
            let edge = 1.0 - (dx.abs() as f32 / half.max(1) as f32).powi(2);
            fb.put_blended(cx + dx, cy - 2 + dy, shade, 0.22 + 0.20 * edge);
        }
    }
}

/// B207 r2: the species a park plants at slot `v` (1..=9): about four in ten
/// are flowering (cherry, magnolia, apple, pear), the rest the big park trees.
pub(crate) fn park_species(v: u8) -> TreeSpecies {
    const ROW: [TreeSpecies; 10] = [
        TreeSpecies::Oak,
        TreeSpecies::Cherry,
        TreeSpecies::Maple,
        TreeSpecies::Apple,
        TreeSpecies::Beech,
        TreeSpecies::Cherry,
        TreeSpecies::Birch,
        TreeSpecies::Elm,
        TreeSpecies::Cherry,
        TreeSpecies::Oak,
    ];
    ROW[v as usize % ROW.len()]
}

/// B207 r2: draw a park's tree as a real species (temperate-type lands only;
/// returns false where the park keeps its own land's tree).
pub(crate) fn park_species_tree(fb: &mut Framebuffer, cx: i32, cy: i32, v: u8, season: &SeasonLook, snow: f32, look: &Ground) -> bool {
    if !matches!(look.biome, map::Biome::Temperate | map::Biome::Alpine | map::Biome::Highlands) {
        return false;
    }
    let sp = park_species(v);
    let jitter = ((v as f32 * 0.6180339 + cx as f32 * 0.0137 + cy as f32 * 0.0071).fract()).abs();
    draw_broadleaf_season(fb, cx, cy, 0, v, jitter, season, sp, snow, false, false, look);
    true
}

/// B207 r2: a species' winter silhouette, in old-scale pixels at size 0.
#[derive(Clone, Copy)]
struct BareForm {
    /// Crown envelope width and height, and the clear trunk below it.
    w: f32,
    h: f32,
    trunk: f32,
    /// Main limbs off the trunk.
    limbs: usize,
    /// 0 = limbs reach out sideways (an oak), 1 = they rise with the trunk
    /// (a poplar).
    up: f32,
    /// How far the twigs hang (a birch's, a willow's curtain).
    droop: f32,
    /// How crooked the limbs are.
    crook: f32,
    /// How thick the twig haze is inside the crown.
    twig: f32,
    /// Fraction of the trunk the limbs leave from (a poplar keeps its
    /// branches all the way up).
    climb: f32,
}

fn bare_form(sp: TreeSpecies) -> BareForm {
    let f = |w, h, trunk, limbs, up, droop, crook, twig, climb| BareForm { w, h, trunk, limbs, up, droop, crook, twig, climb };
    match sp {
        TreeSpecies::Oak => f(31.0, 21.0, 9.0, 6, 0.30, 0.0, 0.75, 0.36, 0.30),
        TreeSpecies::Beech => f(25.0, 23.0, 10.0, 6, 0.55, 0.15, 0.30, 0.40, 0.30),
        TreeSpecies::Maple => f(24.0, 21.0, 10.0, 5, 0.55, 0.0, 0.40, 0.36, 0.25),
        TreeSpecies::Elm => f(27.0, 26.0, 12.0, 5, 0.85, 0.20, 0.30, 0.32, 0.20),
        TreeSpecies::Birch => f(15.0, 27.0, 13.0, 7, 0.75, 0.80, 0.20, 0.34, 0.55),
        TreeSpecies::Poplar => f(9.0, 33.0, 8.0, 9, 0.95, 0.0, 0.10, 0.42, 0.85),
        TreeSpecies::Willow => f(25.0, 19.0, 9.0, 5, 0.50, 1.0, 0.35, 0.30, 0.20),
        TreeSpecies::Cherry | TreeSpecies::Apple => f(21.0, 14.0, 6.0, 5, 0.45, 0.0, 0.55, 0.34, 0.20),
        TreeSpecies::JapaneseMaple => f(18.0, 11.0, 5.0, 5, 0.35, 0.0, 0.45, 0.32, 0.20),
        _ => f(24.0, 21.0, 10.0, 5, 0.55, 0.0, 0.40, 0.36, 0.25),
    }
}

/// The crown envelope a bare (or flowering) tree fills: centre and radii.
#[derive(Clone, Copy)]
struct Envelope {
    cx: f32,
    cy: f32,
    rx: f32,
    ry: f32,
}

/// B207 r2: the wood of a deciduous tree with no leaf on it — trunk, crooked
/// limbs aimed at the species' crown envelope, forks with hanging or rising
/// tips, and (with `twigs`) a soft haze of fine twigs filling the crown, so a
/// winter wood reads as a mass of grey-purple crowns, not a field of poles.
/// Returns the envelope, so blossom can be set on the same wood.
#[allow(clippy::too_many_arguments)]
fn bare_wood(
    fb: &mut Framebuffer,
    cx: i32,
    cy: i32,
    size: u8,
    jitter: f32,
    sp: TreeSpecies,
    trunk_col: Color,
    twigs: bool,
    snow: f32,
    dense: bool,
) -> Envelope {
    let form = bare_form(sp);
    let tk = crate::worldscale::tree_k();
    let h1 = |k: f32| ((jitter * k).fract() + (jitter * k * 7.13).fract()) * 0.5;
    // Every tree its own height and lean.
    let k = if size > 0 { 1.45 } else { 1.0 } * (0.80 + 0.40 * h1(7.0)) * tk;
    let (w, h) = (form.w * k * (0.88 + 0.24 * h1(3.1)), form.h * k);
    let trunk = form.trunk * k * if dense { 0.6 } else { 1.0 };
    let lean = (h1(17.0) - 0.5) * 0.30;
    let tw = if tk == 1.0 { 2 } else { 4 + (size > 0) as i32 };
    let (cxf, cyf) = (cx as f32, cy as f32);
    let fork = (cxf + lean * trunk, cyf - trunk);
    let env = Envelope { cx: fork.0 + lean * h * 0.45, cy: fork.1 - h * 0.48, rx: w * 0.5, ry: h * 0.5 };
    let salt = (jitter * 65536.0) as u32;
    let twig_a = if sp == TreeSpecies::Birch {
        palette::rgb(0x76, 0x4a, 0x4a)
    } else {
        palette::mix(trunk_col, palette::rgb(0x84, 0x70, 0x78), 0.55)
    };
    let twig_b = palette::shade(twig_a, 1.18);
    let twig_c = palette::shade(twig_a, 0.82);
    let cap = crate::snow::snow_colour();
    // 1. The twig haze: dithered, densest in the heart of the crown and thin at
    // the rim. A drooping tree's haze falls in strands.
    if twigs {
        let x0 = (env.cx - env.rx - 1.0) as i32;
        let x1 = (env.cx + env.rx + 1.0) as i32;
        let y0 = (env.cy - env.ry - 1.0) as i32;
        let y1 = (env.cy + env.ry * (1.0 + 0.35 * form.droop) + 1.0) as i32;
        for py in y0..=y1 {
            for px in x0..=x1 {
                let nx = (px as f32 - env.cx) / env.rx;
                let mut ny = (py as f32 - env.cy) / env.ry;
                if ny > 0.0 {
                    ny /= 1.0 + 0.35 * form.droop;
                }
                // A lumpy rim, so the outline is not a drawn ellipse.
                let lump = 0.86 + 0.22 * tex::hash2(px / 5, py / 5, salt ^ 0x3a);
                let d = (nx * nx + ny * ny).sqrt() / lump;
                if d > 1.0 {
                    continue;
                }
                let p = form.twig * (0.35 + 0.65 * (1.0 - d * d));
                let hy = if form.droop > 0.3 { py / 3 } else { py };
                let r = tex::hash2(px, hy, salt ^ 0x77);
                if r > p {
                    continue;
                }
                let c = if snow > 0.15 && ny < -0.15 && tex::hash2(px, py, salt ^ 0x5c) < snow * 0.55 {
                    cap
                } else if r < p * 0.30 {
                    twig_b
                } else if r > p * 0.80 {
                    twig_c
                } else {
                    twig_a
                };
                fb.put(px, py, c);
            }
        }
    }
    // 2. The trunk, carried on as a leader into the crown.
    let dark = palette::shade(trunk_col, 0.74);
    for i in 0..tw {
        let ox = i as f32 - (tw / 2) as f32;
        let c = if i == tw - 1 && tw > 1 { dark } else { trunk_col };
        fb.line((cxf + ox, cyf), (fork.0 + ox, fork.1), c);
    }
    fb.put(cx - tw / 2 - 1, cy, palette::shade(trunk_col, 0.85));
    fb.put(cx + tw - tw / 2, cy, palette::shade(trunk_col, 0.85));
    if sp == TreeSpecies::Birch {
        // Birch bark: dark lenticels across the white.
        let mut yy = cy - 2;
        while yy as f32 > fork.1 {
            let f = (cyf - yy as f32) / trunk.max(1.0);
            let x = cxf + lean * trunk * f;
            if tex::hash2(cx, yy, salt) < 0.6 {
                fb.put(x as i32 - tw / 2 + (tex::hash2(yy, cx, salt) * tw as f32) as i32, yy, palette::rgb(0x3a, 0x34, 0x30));
            }
            yy -= 2 + (tk as i32);
        }
    }
    let lead_top = (env.cx, env.cy - env.ry * (0.35 + 0.55 * form.up));
    let ltw = (tw / 2).max(1);
    for i in 0..ltw {
        fb.line((fork.0 + i as f32, fork.1), (lead_top.0 + i as f32, lead_top.1), if i == ltw - 1 && ltw > 1 { dark } else { trunk_col });
    }
    // 3. Limbs: from the fork (and up the leader for a poplar or birch) out to
    // points on the envelope, crooked, each ending in two or three forks.
    let n = form.limbs;
    let spread = 0.35 + (1.0 - form.up) * 1.25; // half-angle of the fan, radians from vertical
    for i in 0..n {
        let u = if n > 1 { i as f32 / (n - 1) as f32 * 2.0 - 1.0 } else { 0.0 };
        let hu = tex::hash2(i as i32, 7, salt);
        let along = form.climb * ((i as f32 + 0.5) / n as f32) * (0.7 + 0.6 * hu);
        let o = (fork.0 + (lead_top.0 - fork.0) * along, fork.1 + (lead_top.1 - fork.1) * along);
        let ang = u * spread + (hu - 0.5) * 0.35; // 0 = straight up
        // Where this direction meets the envelope (scaled into a unit circle).
        let (dx, dy) = (ang.sin(), -ang.cos());
        let reach = 0.80 + 0.18 * tex::hash2(i as i32, 11, salt);
        let mut t = 0.0f32;
        while t < 4.0 * (env.rx + env.ry) {
            let (ex, ey) = (o.0 + dx * t, o.1 + dy * t);
            let nx = (ex - env.cx) / env.rx;
            let ny = (ey - env.cy) / env.ry;
            if nx * nx + ny * ny > reach * reach && t > 2.0 {
                break;
            }
            t += 1.0;
        }
        let end = (o.0 + dx * t, o.1 + dy * t);
        let len = t;
        // A crook half-way: the limb bends off its line and comes back.
        let bend = (tex::hash2(i as i32, 3, salt) - 0.5) * form.crook * len * 0.35;
        let mid = ((o.0 + end.0) * 0.5 - dy * bend, (o.1 + end.1) * 0.5 + dx * bend);
        let thick = if tk > 1.0 { 2 } else { 1 };
        for th in 0..thick {
            fb.line((o.0 + th as f32, o.1), (mid.0 + th as f32 * 0.5, mid.1), trunk_col);
        }
        fb.line(mid, end, palette::shade(trunk_col, 0.92));
        if snow > 0.15 {
            let m = (snow * 6.0 * tk) as i32;
            for kq in 0..m {
                let f = (kq as f32 + 0.5) / m.max(1) as f32;
                let (x, y) = if f < 0.5 {
                    (o.0 + (mid.0 - o.0) * f * 2.0, o.1 + (mid.1 - o.1) * f * 2.0)
                } else {
                    (mid.0 + (end.0 - mid.0) * (f - 0.5) * 2.0, mid.1 + (end.1 - mid.1) * (f - 0.5) * 2.0)
                };
                fb.put_blended(x as i32, y as i32 - 1, cap, 0.62 + 0.36 * snow);
            }
        }
        // Forks off the crook and the tip.
        let twig_col = palette::shade(trunk_col, 0.88);
        for (j, base) in [mid, end].into_iter().enumerate() {
            let forks = 2 + (j == 1) as usize;
            for q in 0..forks {
                let s = q as f32 - (forks - 1) as f32 * 0.5;
                let a2 = ang + s * 0.55 + (tex::hash2(i as i32 * 3 + q as i32, j as i32, salt) - 0.5) * 0.3;
                let fl = len * (0.30 + 0.12 * tex::hash2(q as i32, i as i32, salt ^ 9)) * if j == 0 { 0.8 } else { 0.6 };
                let tip = (base.0 + a2.sin() * fl, base.1 - a2.cos() * fl);
                if form.droop > 0.3 {
                    // Up and over, then hanging: a birch's weeping tips.
                    let over = (base.0 + (tip.0 - base.0) * 0.6, base.1 + (tip.1 - base.1) * 0.6);
                    fb.line(base, over, twig_col);
                    let hang = (over.0 + (tip.0 - base.0) * 0.25, over.1 + fl * 0.55 * form.droop);
                    fb.line(over, hang, twig_a);
                } else {
                    fb.line(base, tip, twig_col);
                }
            }
        }
    }
    env
}

/// A bare deciduous tree (B28; B207 r2: each species its own winter shape —
/// an oak spreading and crooked, a birch white, slim and weeping, a poplar a
/// column — with a twig haze filling the crown).
#[allow(clippy::too_many_arguments)]
fn draw_bare_tree(
    fb: &mut Framebuffer,
    cx: i32,
    cy: i32,
    size: u8,
    variant: u8,
    jitter: f32,
    snow: f32,
    look: &Ground,
    sp: TreeSpecies,
    dense: bool,
) {
    let trunk_col = match sp {
        TreeSpecies::Birch => palette::rgb(0xe2, 0xde, 0xd4),
        TreeSpecies::Poplar => palette::mix(look.trunk, palette::rgb(0x9a, 0x9a, 0x88), 0.5),
        TreeSpecies::Beech => palette::mix(look.trunk, palette::rgb(0x8e, 0x8a, 0x84), 0.6),
        TreeSpecies::Cherry => palette::mix(look.trunk, palette::rgb(0x6a, 0x3e, 0x3a), 0.5),
        _ => palette::shade(look.trunk, 0.94 + 0.12 * ((variant as f32 * 0.37).fract())),
    };
    bare_wood(fb, cx, cy, size, jitter, sp, trunk_col, true, snow, dense);
}

/// B207 r2: a tree in flower — its bare wood (blossom comes before the leaf)
/// with the species' flowers set over it: cherry clouds of pink, plum and
/// pear white, almond pale pink, apple white over pink buds among the first
/// leaves, magnolia big white goblets with purple bases on open wood.
#[allow(clippy::too_many_arguments)]
fn draw_blossom_tree(
    fb: &mut Framebuffer,
    cx: i32,
    cy: i32,
    size: u8,
    jitter: f32,
    sp: TreeSpecies,
    b: Bloomer,
    blossom: f32,
    leaf: f32,
    season: &SeasonLook,
    snow: f32,
    dense: bool,
    look: &Ground,
) {
    let trunk_col = palette::mix(look.trunk, palette::rgb(0x5a, 0x3a, 0x36), 0.45);
    let env = bare_wood(fb, cx, cy, size, jitter, sp, trunk_col, false, snow, dense);
    let tones = bloom_tones(b);
    let leafc = canopy_tones(season, 0.0, 0.0);
    let salt = (jitter * 65536.0) as u32 ^ 0xB10;
    let tk = crate::worldscale::tree_k();
    let bl = blossom.clamp(0.0, 1.0);
    let x0 = (env.cx - env.rx * 1.08) as i32;
    let x1 = (env.cx + env.rx * 1.08) as i32;
    let y0 = (env.cy - env.ry * 1.08) as i32;
    let y1 = (env.cy + env.ry * 1.08) as i32;
    if b == Bloomer::Magnolia {
        // Goblets: a few big flowers on open wood, upright, pale above a
        // purple-pink base.
        let cell = if tk > 1.0 { 5 } else { 3 };
        let (gw, gh) = if tk > 1.0 { (3, 4) } else { (2, 3) };
        let mut gy = y0;
        while gy <= y1 {
            let mut gx = x0 + ((gy / cell) % 2) * cell / 2;
            while gx <= x1 {
                let nx = (gx as f32 - env.cx) / env.rx;
                let ny = (gy as f32 - env.cy) / env.ry;
                let d = nx * nx + ny * ny;
                let r = tex::hash2(gx, gy, salt);
                if d <= 1.0 && r < bl * (0.78 - 0.28 * d) {
                    let ox = gx + (tex::hash2(gy, gx, salt) * 2.0) as i32;
                    for yy in 0..gh {
                        for xx in 0..gw {
                            let c = if yy == gh - 1 {
                                tones[2]
                            } else if yy == gh - 2 && (xx == 0 || xx == gw - 1) {
                                tones[3]
                            } else if xx == 0 {
                                tones[0]
                            } else {
                                tones[1]
                            };
                            // A goblet's lip is narrower than its belly.
                            if yy == 0 && gw > 2 && xx == gw - 1 {
                                continue;
                            }
                            fb.put(ox + xx, gy + yy, c);
                        }
                    }
                }
                gx += cell;
            }
            gy += cell;
        }
    } else {
        // Clouds of flower: clumps (a coarse hash) dense with florets, gaps
        // between them where the wood shows, lit from the upper left.
        for py in y0..=y1 {
            for px in x0..=x1 {
                let nx = (px as f32 - env.cx) / env.rx;
                let ny = (py as f32 - env.cy) / env.ry;
                let lump = 0.84 + 0.26 * tex::hash2(px / 4, py / 4, salt ^ 0x41);
                let d = (nx * nx + ny * ny).sqrt() / lump;
                if d > 1.0 {
                    continue;
                }
                let clump = tex::hash2(px / 3, py / 3, salt ^ 0x13);
                let cov = (bl * if clump > 0.25 { 1.12 - 0.36 * d * d } else { 0.42 }).min(0.97);
                let r = tex::hash2(px, py, salt ^ 0x29);
                if r > cov {
                    continue;
                }
                // The first leaves among the flowers (apple, pear, late cherry).
                let leafy = match b {
                    Bloomer::Apple | Bloomer::Pear => 0.15 + 0.45 * leaf,
                    _ => 0.55 * leaf,
                };
                if tex::hash2(px, py, salt ^ 0x6e) < leafy {
                    fb.put(px, py, leafc[if ny < -0.2 { 0 } else { 1 }]);
                    continue;
                }
                let lit = nx * 0.55 + ny * 0.55 + (clump - 0.5) * 0.6;
                let mut c = if lit < -0.25 {
                    tones[0]
                } else if lit > 0.45 {
                    tones[2]
                } else {
                    tones[1]
                };
                if r < cov * 0.06 {
                    c = tones[3];
                }
                fb.put(px, py, c);
            }
        }
    }
    // Petals already falling at the foot, the tree's own colour.
    if blossom > 0.15 {
        let n = (blossom * 10.0 * tk) as i32;
        for i in 0..n {
            let a = jitter * 23.0 + i as f32 * 2.7;
            let dx = (a.cos() * env.rx * 0.9) as i32;
            let dy = ((a.sin() * 3.5 * tk) as i32 + 2).clamp(-2, 7 * tk as i32);
            fb.put(cx + dx, cy + dy, tones[(i as usize) % 2]);
        }
    }
}

/// Conifer: a trunk and a stack of tiers. Four species (D64): a pine holds its
/// tiers high on a bare trunk, a spruce is a full cone, a fir is narrow and
/// dense, a cedar is wide, dark and ragged. Needles keep their green all
/// winter; only a faint browning in deep cold.
#[allow(clippy::too_many_arguments)]
fn draw_conifer(
    fb: &mut Framebuffer,
    cx: i32,
    cy: i32,
    size: u8,
    variant: u8,
    jitter: f32,
    season: &SeasonLook,
    sp: TreeSpecies,
    snow: f32,
    shade_ground: bool,
    dense: bool,
    look: &Ground,
) {
    let big = size > 0;
    // Species shape: (width, height, trunk, tiers, tone shift).
    let (w0, h0, trunk, tiers, tone) = match sp {
        // A pine shows more trunk and fewer, flatter tiers; a fir is the
        // narrowest and densest; a cedar is wide and dark.
        TreeSpecies::Pine => (22.0, 34.0, 15, 3, 1),
        TreeSpecies::Spruce => (18.0, 36.0, 6, 5, 0),
        TreeSpecies::Fir => (14.0, 44.0, 5, 6, 2),
        TreeSpecies::Cedar => (26.0, 32.0, 9, 4, 3),
        _ => (18.0, 34.0, 6, 4, 0),
    };
    let boost = if big { 1.28 } else { 1.0 };
    // B109: a pine or a spruce is 12-20 m at the real scale.
    let tkk = crate::worldscale::tree_k();
    let (w0, h0, trunk) = (w0 * tkk, h0 * tkk, (trunk as f32 * tkk) as i32);
    let w = w0 * boost * (0.9 + 0.2 * jitter);
    let hgt = h0 * boost * (0.92 + 0.16 * jitter);
    if shade_ground {
        canopy_shade(fb, cx, cy, (w * 0.55) as i32, (w * 0.24) as i32, snow, look);
    }
    // Half the conifers of a snow land are snow-laden (B46b), chosen per tree;
    // B76: and every conifer holds a load while real snow is lying.
    let snow_ly = snow.clamp(0.0, 1.0);
    let snowed = (look.biome == map::Biome::Tundra && (jitter * 7.0).fract() > 0.35)
        || snow_ly > 0.12;
    let mut trunk = (trunk as f32 * if big { 1.3 } else { 1.0 }) as i32;
    if dense {
        trunk = (((trunk as f32) * 0.55) as i32).max(3);
    }
    // Conifers keep their needles in winter: only a faint browning.
    let brown = season.bareness * 0.18;
    let tones = [
        palette::mix(look.needles[0], palette::rgb(0x62, 0x74, 0x3c), brown),
        palette::mix(look.needles[1], palette::rgb(0x4a, 0x58, 0x2e), brown),
        palette::mix(look.needles[2], palette::rgb(0x2c, 0x38, 0x20), brown),
    ];
    // The cedar is the darkest of the four; the pine the greyest.
    let tint = |c: palette::Color| -> palette::Color {
        match tone {
            1 => palette::mix(c, palette::rgb(0x6c, 0x7a, 0x58), 0.30),
            2 => palette::shade(c, 0.90),
            3 => palette::shade(c, 0.80),
            _ => c,
        }
    };
    let tones = [tint(tones[0]), tint(tones[1]), tint(tones[2])];
    let tw = if tkk == 1.0 { 2 } else { 5 };
    fb.fill_rect(cx - tw / 2, cy - trunk, tw, trunk + 1, look.trunk);
    let top = cy - trunk - hgt as i32;
    let hh = hgt as i32;
    let lean = ((jitter * 11.0).fract() - 0.5) * 2.0;
    for dy in 0..hh {
        let ty = dy as f32 / (hh - 1).max(1) as f32;
        // Sawtooth: each tier widens, then the next starts narrow again. A pine
        // holds its branches in a couple of clumps at the top instead.
        let tier = (ty * tiers as f32).fract();
        let (half, tier) = (
            w * 0.5 * (0.28 + 0.72 * ty) * (0.42 + 0.58 * tier),
            tier,
        );
        let off = (lean * ty) as i32;
        let x0 = cx - half as i32 + off;
        let x1 = cx + half as i32 + off;
        let yy = top + dy;
        let tone_by_depth = if ((dy as f32) / (3.0 * dd() as f32)).fract() < 0.34 {
            tones[0]
        } else {
            tones[1]
        };
        fb.fill_rect(x0, yy, (x1 - x0 + 1).max(1), 1, tone_by_depth);
        // Shaded right side, plus needle speckle on the lit left side.
        let dark_from = cx + (half * 0.22) as i32 + off;
        if x1 > dark_from {
            fb.fill_rect(dark_from, yy, (x1 - dark_from).max(1), 1, tones[2]);
        }
        for x in x0..dark_from {
            if tex::hash2(x, yy, 0xe1) > 0.80 {
                fb.put(x, yy, tones[0]);
            }
        }
        // The tier's outer tip: a single needle point.
        if tier < 0.12 {
            fb.put(x1, yy, tones[0]);
        }
        // B46b: in a boreal land half the spruces carry their snow. The load
        // sits on the top of each tier, so the tree keeps its dark underside and
        // still reads as a spruce.
        if snowed && tier < 0.12 + 0.34 * snow_ly.max(if look.biome == map::Biome::Tundra { 0.5 } else { 0.0 }) {
            let cap = palette::rgb(0xe4, 0xee, 0xf8);
            let edge = palette::shade(cap, 0.86);
            for x in x0..=x1 {
                if tex::hash2(x, yy, 0x5C) > 0.35 {
                    fb.put(x, yy, cap);
                }
            }
            fb.put(x0, yy, edge);
            fb.put(x1, yy, edge);
        }
        let _ = variant;
    }
}


/// A Joshua tree (D66/B46b): a rough, leaning yucca trunk with two or three
/// spiky arm heads. It is the desert's silhouette tree — almost bare, so it
/// reads against the sand at 1x.
fn draw_joshua(
    fb: &mut Framebuffer,
    cx: i32,
    cy: i32,
    size: u8,
    variant: u8,
    jitter: f32,
    look: &Ground,
) {
    let big = size > 0;
    let h = (if big { 26 } else { 18 }) + (jitter * 8.0) as i32;
    // The trunk leans, and its rough fibre catches the light on one side only.
    let lean = ((variant as i32 % 3) - 1) * 2;
    let bark = palette::mix(look.trunk, palette::shade(look.leaf[1], 0.9), 0.25);
    let lit = palette::shade(bark, 1.25);
    let dark = palette::shade(bark, 0.72);
    for k in 0..h {
        let t = k as f32 / h as f32;
        let x = cx + (lean as f32 * t * t) as i32;
        fb.put(x, cy - k, lit);
        fb.put(x + 1, cy - k, bark);
        if k % 4 == 0 {
            fb.put(x - 1, cy - k, dark); // a bark shelf
        }
    }
    // Arm heads: a rosette of spiky fronds at the top and at one or two elbows.
    let heads = 2 + (variant % 2) as i32;
    let leaves = look.leaf[1];
    for a in 0..heads {
        let top = h - a * (h / 3) - 2;
        let x = cx + (lean as f32 * (top as f32 / h as f32).powi(2)) as i32 + if a == 0 { 0 } else { (a % 2) * 2 - 1 };
        let y = cy - top;
        // A ring of 8-10 spikes, each 3-5 px, drooping at the tips.
        let n = 8 + (variant % 3) as i32;
        for i in 0..n {
            let ang = std::f32::consts::PI * 0.15 + (i as f32 / n as f32) * std::f32::consts::PI * 0.7;
            let len = (3.0 + 2.5 * ((i as f32 * 2.3).sin() * 0.5 + 0.5)) as i32;
            let (dx, dy) = (ang.cos(), -ang.sin());
            for k in 1..=len {
                fb.put(
                    x + (dx * k as f32) as i32,
                    y + (dy * k as f32) as i32 + (k * k) / 8,
                    if k == len { palette::shade(leaves, 1.2) } else { leaves },
                );
            }
        }
    }
    // A little dead grass at the foot.
    for dx in -2..=2 {
        if tex::hash2(cx + dx, cy, 0xC7) > 0.5 {
            fb.put(cx + dx, cy, palette::shade(look.blade, 0.85));
        }
    }
}

/// A fan palm (B46b): short and stout with palmate fans, next to the coconut
/// palm's long feathered fronds in the same jungle.
fn draw_fan_palm(
    fb: &mut Framebuffer,
    cx: i32,
    cy: i32,
    size: u8,
    variant: u8,
    jitter: f32,
    look: &Ground,
) {
    let big = size > 0;
    let h = (if big { 20 } else { 13 }) + (jitter * 5.0) as i32;
    let trunk = palette::mix(look.trunk, palette::shade(look.leaf[2], 0.8), 0.3);
    for k in 0..h {
        let x = cx + ((variant as i32 % 3) - 1) * (k / 6);
        fb.put(x, cy - k, palette::shade(trunk, 1.15));
        fb.put(x + 1, cy - k, palette::shade(trunk, 0.85));
    }
    // Fans: broad wedges of ribs, drooping round the crown.
    let top = (cx, cy - h);
    let fans = 5 + (variant % 3) as i32;
    for f in 0..fans {
        let a = std::f32::consts::PI * (0.12 + 0.76 * f as f32 / fans as f32);
        let len = (7 + (jitter * 3.0) as i32) as f32;
        for i in 0..4 {
            let spread = (i as f32 - 1.5) * 0.14;
            let (dx, dy) = ((a + spread).cos(), -(a + spread).sin());
            for k in 1..=len as i32 {
                let t = k as f32 / len;
                fb.put(
                    top.0 + (dx * k as f32) as i32,
                    top.1 + (dy * k as f32) as i32 + (t * t * 3.0) as i32,
                    palette::shade(look.leaf[0], 0.95 + 0.1 * (i == 1) as u8 as f32),
                );
            }
        }
        // The fan's webbing: a darker line down its middle.
        for k in 1..=len as i32 {
            let (dx, dy) = (a.cos(), -a.sin());
            fb.put(
                top.0 + (dx * k as f32) as i32,
                top.1 + (dy * k as f32) as i32 + ((k as f32 / len).powi(2) * 3.0) as i32,
                look.leaf[2],
            );
        }
    }
}

/// A flowering tropical tree (B46b): a broad crown gone over almost entirely to
/// blossom — the flamboyant / jacaranda that shows a whole street a colour.
fn draw_flowering(
    fb: &mut Framebuffer,
    cx: i32,
    cy: i32,
    size: u8,
    variant: u8,
    jitter: f32,
    look: &Ground,
) {
    let big = size > 0;
    let trunk = (if big { 14 } else { 10 }) + (jitter * 3.0) as i32;
    let w = (if big { 22.0 } else { 16.0 }) * (0.9 + 0.2 * jitter);
    let h = w * 0.72;
    fb.fill_rect(cx - 1, cy - trunk, 3, trunk + 1, look.trunk);
    // The blossom colour follows the land's flower palette, so a jungle has a
    // red street and a savanna a yellow one.
    let hot = look.flowers[(variant as usize) % look.flowers.len()];
    let deep = palette::shade(hot, 0.74);
    let pale = palette::shade(hot, 1.18);
    let (ccx, ccy) = (cx as f32 + ((jitter * 5.0).fract() - 0.5) * 2.0, (cy - trunk) as f32 - h * 0.45);
    tex::ellipse_px(fb, ccx, ccy, w * 0.5, h * 0.5, |px, py, d| {
        let lit = (px as f32 - ccx) / (w * 0.5) + (py as f32 - ccy) / (h * 0.5);
        let patch = tex::hash2(px / 2, py / 2, 0xB7);
        let mut c = if lit < -0.35 {
            pale
        } else if d > 0.62 {
            deep
        } else {
            hot
        };
        if patch > 0.70 {
            c = palette::shade(c, 1.08);
        } else if patch < 0.24 {
            c = palette::shade(c, 0.92);
        }
        // A few leaves left in the crown, so it is a tree and not a balloon.
        if patch < 0.12 {
            c = palette::mix(c, look.leaf[1], 0.6);
        }
        c
    });
    // Fallen blossom on the ground.
    if big {
        for i in 0..5 {
            let a = jitter * 17.0 + i as f32 * 1.7;
            fb.put(cx + (a.cos() * 7.0) as i32, cy + (a.sin() * 3.0) as i32, hot);
        }
    }
}

/// A mangrove (B46b): a dark clump of leaves on stilt roots, standing at the
/// water's edge where the jungle meets the shallows.
fn draw_mangrove(
    fb: &mut Framebuffer,
    cx: i32,
    cy: i32,
    size: u8,
    variant: u8,
    jitter: f32,
    look: &Ground,
) {
    let big = size > 0;
    let h = (if big { 16 } else { 11 }) + (jitter * 4.0) as i32;
    let wood = palette::shade(look.trunk, 0.8);
    // The stilt roots: three legs out of the water.
    for k in -2..=2 {
        let foot = cx + k * 2;
        let top = (cx, cy - h / 2);
        fb.line(
            (top.0 as f32, top.1 as f32),
            (foot as f32, (cy + 1) as f32),
            palette::shade(wood, 0.9 + 0.1 * (k & 1) as f32),
        );
    }
    // The crown: a low, wide, dark-green mass with a lit top.
    let w = (if big { 18.0 } else { 13.0 }) * (0.9 + 0.2 * jitter);
    let hh = w * 0.55;
    let cc = (cx as f32, (cy - h) as f32 + 1.0);
    tex::ellipse_px(fb, cc.0, cc.1, w * 0.5, hh * 0.5, |px, py, d| {
        let lit = (px as f32 - cc.0) / (w * 0.5) - (py as f32 - cc.1) / (hh * 0.5);
        let patch = tex::hash2(px / 2, py, 0xB9);
        if lit < -0.5 {
            palette::shade(look.leaf[0], 1.02)
        } else if d > 0.6 || lit > 0.4 {
            look.leaf[2]
        } else {
            palette::shade(look.leaf[1], 0.96 + 0.08 * patch)
        }
    });
}


/// B46e: a flat-topped acacia. A thin, leaning trunk that forks high, and a
/// wide umbrella of two stacked, open layers: the silhouette of the plain.
fn draw_acacia(
    fb: &mut Framebuffer,
    cx: i32,
    cy: i32,
    size: u8,
    variant: u8,
    jitter: f32,
    look: &Ground,
) {
    let big = size > 0;
    let h = (if big { 24 } else { 17 }) + (jitter * 5.0) as i32;
    let lean = ((variant % 5) as i32 - 2) as f32 * 0.5;
    let wood = palette::shade(look.trunk, 0.85);
    let top = (cx as f32 + lean * 2.0, (cy - h) as f32);
    fb.line((cx as f32, cy as f32), (top.0, top.1 + 3.0), wood);
    fb.line((cx as f32 + 1.0, cy as f32), (top.0 + 1.0, top.1 + 3.0), palette::shade(wood, 0.8));
    // The fork: two limbs out under the canopy.
    let w = (if big { 38.0 } else { 28.0 }) * (0.9 + 0.2 * jitter);
    fb.line((top.0, top.1 + 3.0), (top.0 - w * 0.30, top.1 + 1.0), wood);
    fb.line((top.0, top.1 + 3.0), (top.0 + w * 0.30, top.1 + 1.0), wood);
    // Lower layer: wide and flat; upper layer: shorter, lit.
    for (k, (ww, hh, dy)) in [(1.0f32, 0.17f32, 1.0f32), (0.66, 0.15, -2.0)].iter().enumerate() {
        let (rx, ry) = (w * 0.5 * ww, (w * hh).max(2.0));
        let cc = (top.0 + (variant as f32 % 3.0 - 1.0) * 1.5 * k as f32, top.1 + dy);
        tex::ellipse_px(fb, cc.0, cc.1, rx, ry, |px, py, d| {
            // Gaps: an acacia's umbrella is open, the sky shows through it.
            let gap = tex::hash2(px / 2, py, 0xAC + k as u32);
            if d > 0.55 && gap > 0.80 {
                return 0;
            }
            let up = (cc.1 - py as f32) / ry;
            if up > 0.25 {
                palette::shade(look.leaf[0], 1.04)
            } else if up < -0.35 || d > 0.82 {
                look.leaf[2]
            } else {
                palette::shade(look.leaf[1], 0.94 + 0.1 * gap)
            }
        });
    }
}

/// B46e: a baobab. A fat, bottle-shaped grey trunk and a small, bare crown of
/// stubby limbs held up like roots: it reads at a glance from any other tree.
fn draw_baobab(
    fb: &mut Framebuffer,
    cx: i32,
    cy: i32,
    size: u8,
    variant: u8,
    jitter: f32,
    look: &Ground,
) {
    let big = size > 0;
    let h = (if big { 26 } else { 19 }) + (jitter * 4.0) as i32;
    let half0 = if big { 6 } else { 5 };
    let body = palette::shade(look.trunk, 1.05);
    for k in 0..h {
        let t = k as f32 / h as f32;
        // Swollen low, a little waisted, wide again under the crown.
        let half = ((half0 as f32) * (1.0 - 0.34 * t.powf(0.8)) + 0.8 * (t * 9.0).sin().abs() * (1.0 - t)) as i32;
        let y = cy - k;
        for dx in -half..=half {
            let c = if dx < -half / 3 {
                palette::shade(body, 1.18)
            } else if dx > half / 2 {
                palette::shade(body, 0.68)
            } else {
                palette::shade(body, 0.96 + 0.08 * tex::hash2(dx, y / 3, 0xBA))
            };
            fb.put(cx + dx, y, c);
        }
    }
    // The crown: a handful of short limbs ending in small leaf tufts.
    let top = (cx as f32, (cy - h) as f32);
    let limbs = 5 + (variant % 3) as i32;
    for i in 0..limbs {
        let a = std::f32::consts::PI * (0.10 + 0.80 * i as f32 / (limbs - 1) as f32);
        let len = 7.0 + 5.0 * tex::hash2(i, variant as i32, 0xBB) + if big { 3.0 } else { 0.0 };
        let end = (top.0 + a.cos() * len * 1.2, top.1 - a.sin() * len * 0.8);
        fb.line((top.0, top.1 + 1.0), end, palette::shade(body, 0.82));
        for (ox, oy) in [(0, 0), (-2, 1), (2, 1), (0, -2), (-1, 2), (1, 2)] {
            let c = if oy < 0 { look.leaf[0] } else if ox == 0 { look.leaf[1] } else { look.leaf[2] };
            fb.put(end.0 as i32 + ox, end.1 as i32 + oy, c);
        }
    }
}

/// B46e: a bald cypress: a flared, fluted trunk standing in the water, a ragged
/// feathery crown, grey moss hanging from its limbs and a ring of knees.
fn draw_bald_cypress(
    fb: &mut Framebuffer,
    cx: i32,
    cy: i32,
    size: u8,
    variant: u8,
    jitter: f32,
    look: &Ground,
) {
    let big = size > 0;
    let trunk_h = (if big { 14 } else { 10 }) + (jitter * 3.0) as i32;
    let wood = palette::shade(look.trunk, 0.9);
    // Knees round the foot.
    for (dx, hgt) in [(-6, 3), (-4, 2), (5, 3), (7, 2), (3, 1)] {
        if (dx + variant as i32) % 3 != 0 {
            fb.put(cx + dx, cy, palette::shade(wood, 0.75));
            for k in 1..=hgt {
                fb.put(cx + dx, cy - k, if k == hgt { palette::shade(wood, 1.15) } else { wood });
            }
        }
    }
    for k in 0..trunk_h {
        let half = if k < 4 { 3 - k / 2 } else { 1 };
        for dx in -half..=half {
            let c = if dx < 0 { palette::shade(wood, 1.15) } else if dx > 0 { palette::shade(wood, 0.72) } else { wood };
            fb.put(cx + dx, cy - k, c);
        }
    }
    // The crown: ragged tiers, wider than a spruce, soft at the edge.
    let hgt = (if big { 26.0 } else { 20.0 }) * (0.92 + 0.16 * jitter);
    let w = (if big { 24.0 } else { 18.0 }) * (0.9 + 0.2 * jitter);
    let top = cy - trunk_h + 3 - hgt as i32;
    for dy in 0..hgt as i32 {
        let ty = dy as f32 / hgt;
        let tier = (ty * 4.0).fract();
        let half = w * 0.5 * (0.22 + 0.78 * ty) * (0.55 + 0.45 * tier);
        let y = top + dy;
        let x0 = cx - half as i32;
        let x1 = cx + half as i32;
        for x in x0..=x1 {
            if tex::hash2(x, y, 0xBC) > 0.90 {
                continue;
            }
            let c = if x < cx - (half * 0.2) as i32 {
                look.leaf[0]
            } else if x > cx + (half * 0.25) as i32 {
                look.leaf[2]
            } else {
                look.leaf[1]
            };
            fb.put(x, y, c);
        }
        // Hanging moss under the tier's edge.
        if tier < 0.14 && dy > 5 {
            let moss = palette::mix(look.leaf[0], palette::rgb(0xc4, 0xcc, 0xb4), 0.55);
            for side in [-1, 1] {
                let mx = cx + side * (half as i32);
                let len = 3 + (tex::hash2(mx, y, 0xBD) * 5.0) as i32;
                for k in 0..len {
                    fb.put(mx, y + k, if k == len - 1 { palette::shade(moss, 0.8) } else { moss });
                }
            }
        }
    }
}

/// B46e: an olive: a short, knotted, forked trunk and a rounded, silvery-grey
/// crown of narrow leaves.
fn draw_olive(
    fb: &mut Framebuffer,
    cx: i32,
    cy: i32,
    size: u8,
    variant: u8,
    jitter: f32,
    look: &Ground,
) {
    let big = size > 0;
    let h = (if big { 12 } else { 9 }) + (jitter * 3.0) as i32;
    let wood = palette::shade(look.trunk, 0.9);
    let top = (cx as f32 + ((variant % 3) as f32 - 1.0), (cy - h) as f32);
    fb.line((cx as f32, cy as f32), (top.0 - 1.0, top.1), wood);
    fb.line((cx as f32 + 1.0, cy as f32), (top.0 + 2.0, top.1 + 1.0), palette::shade(wood, 0.78));
    let w = (if big { 24.0 } else { 18.0 }) * (0.9 + 0.2 * jitter);
    let hh = w * 0.62;
    let cc = (top.0, top.1 - hh * 0.28);
    tex::ellipse_px(fb, cc.0, cc.1, w * 0.5, hh * 0.5, |px, py, d| {
        let lit = (px as f32 - cc.0) / (w * 0.5) - (py as f32 - cc.1) / (hh * 0.5);
        let n = tex::hash2(px, py, 0xBE);
        if d > 0.78 && n > 0.72 {
            return 0;
        }
        if lit < -0.45 {
            palette::shade(look.leaf[0], 1.04)
        } else if lit > 0.35 || d > 0.82 {
            look.leaf[2]
        } else if n > 0.8 {
            look.leaf[0]
        } else {
            look.leaf[1]
        }
    });
}

/// A saguaro (D66): a ribbed green column with one or two arms, lit from the
/// upper left. It has no crown, so it reads as a tree in a desert the way a
/// palm reads as one on a beach — a silhouette, not a canopy.
fn draw_cactus(
    fb: &mut Framebuffer,
    cx: i32,
    cy: i32,
    size: u8,
    variant: u8,
    jitter: f32,
    look: &Ground,
) {
    let big = size > 0;
    let h = (if big { 30 } else { 20 }) + (jitter * 8.0) as i32;
    // A saguaro is chunky: a ribbed column three pixels wide at 1x, four at the
    // big size, so it reads at wallpaper distance instead of as a green stick.
    let w = if big { 5 } else { 4 } + (variant % 2) as i32;
    let body = palette::shade(look.leaf[1], 1.02);
    let lit = palette::shade(body, 1.24);
    let dark = palette::shade(body, 0.72);
    let rib = |c: Color, k: i32| palette::shade(c, 0.93 + 0.07 * ((k & 1) as f32));
    // The column, ribbed.
    for k in 0..h {
        let x0 = cx - w / 2;
        for dx in 0..w {
            let c = if dx == 0 {
                lit
            } else if dx == w - 1 {
                dark
            } else {
                rib(body, k + dx)
            };
            fb.put(x0 + dx, cy - k, c);
        }
    }
    // The crown: a rounded, slightly lighter top with its own rib.
    fb.fill_rect(cx - w / 2 + 1, cy - h - 1, (w - 1).max(1), 1, lit);
    fb.fill_rect(cx - w / 2, cy - h, w, 1, rib(body, h));
    fb.put(cx, cy - h - 2, palette::shade(lit, 1.05));
    // Arms: one or two elbows out and up, two pixels thick.
    let arms = (variant % 3) as i32;
    for a in 0..arms {
        let start = h / 2 + a * (h / 5);
        let side = if a % 2 == 0 { 1 } else { -1 };
        let reach = 3 + (h / 7);
        let up = 5 + h / 5;
        let bx = if side > 0 { cx + w / 2 - 1 } else { cx - w / 2 };
        // The elbow along the arm's underside, then the vertical with a lit
        // left edge and a dark right one.
        for k in 1..=reach {
            fb.put(bx + side * k, cy - start, dark);
            fb.put(bx + side * k, cy - start - 1, body);
        }
        let ax = bx + side * reach;
        for k in 1..=up {
            let c = if k == up { lit } else { rib(body, k) };
            fb.put(ax, cy - start - k, c);
            fb.put(ax - side, cy - start - k, dark);
            if k % 4 == 0 {
                fb.put(ax + side, cy - start - k, palette::shade(dark, 0.92));
            }
        }
        fb.put(ax, cy - start - up - 1, lit);
        fb.put(ax - side / 2, cy - start - up - 1, palette::shade(lit, 1.06));
    }
    // Spines: a sparse lighter speckle down the ribs.
    for k in (0..h).step_by(2) {
        if tex::hash2(cx, cy - k, 0xC5) > 0.80 {
            fb.put(cx + w / 2 - 1, cy - k, palette::shade(lit, 1.1));
        }
    }
    // A small shadow at the foot so it stands on the sand.
    for dx in -w..=w {
        fb.put_blended(cx + dx, cy, palette::rgb(0x3a, 0x2a, 0x1e), 0.28);
    }
}

/// The park accents (D64): a palm, a cypress and a Japanese maple, which only
/// the city plants. Palms and cypresses are evergreen; the Japanese maple is
/// deciduous (red in leaf, bare in winter) and any still-leafy crown takes snow.
fn draw_park_tree(
    fb: &mut Framebuffer,
    cx: i32,
    cy: i32,
    size: u8,
    sp: TreeSpecies,
    variant: u8,
    jitter: f32,
    season: &SeasonLook,
    snow: f32,
    look: &Ground,
) {
    let big = size > 0;
    match sp {
        TreeSpecies::Palm => {
            let h = (if big { 26 } else { 18 }) + (jitter * 6.0) as i32;
            let bend = ((variant % 3) as i32 - 1) * 2;
            for k in 0..h {
                let t = k as f32 / h as f32;
                let x = cx + (bend as f32 * t * t) as i32;
                fb.put(x, cy - k, palette::rgb(0x8a, 0x72, 0x4e));
                if k % 4 == 0 {
                    fb.put(x + 1, cy - k, palette::shade(palette::rgb(0x8a, 0x72, 0x4e), 0.82));
                }
            }
            let top_x = cx + bend;
            let top_y = cy - h;
            // Fronds: six arcs fanning out and drooping at the tips.
            let leaf = look.leaf[1];
            let leaf_lit = palette::shade(leaf, 1.18);
            for i in 0..6 {
                let a = std::f32::consts::PI + (i as f32 + 0.5) / 6.0 * std::f32::consts::PI;
                let len = (if big { 11.0 } else { 8.0 }) * (0.8 + 0.4 * jitter);
                let mut px = top_x as f32;
                let mut py = top_y as f32;
                for k in 0..len as i32 {
                    let t = k as f32 / len;
                    px += a.cos() * 1.2;
                    py += a.sin() * 1.2 + t * t * 1.4;
                    fb.put(px as i32, py as i32, if k % 3 == 0 { leaf_lit } else { leaf });
                    if snow > 0.08 && k < (len as i32) * 2 / 3 {
                        fb.put_blended(px as i32, py as i32 - 1, crate::snow::snow_colour(), (0.5 * snow).min(0.85));
                    }
                }
            }
            fb.put(top_x, top_y - 1, if snow > 0.15 { crate::snow::snow_colour() } else { leaf_lit });
        }
        TreeSpecies::Cypress => {
            let h = (if big { 44 } else { 30 }) + (jitter * 8.0) as i32;
            let wmax = if big { 9.0 } else { 6.0 };
            let col = palette::shade(look.needles[2], 0.92);
            let cap = crate::snow::snow_colour();
            let shade = crate::snow::shade_colour();
            for k in 0..h {
                let t = k as f32 / h as f32;
                // A tall teardrop: widest a third of the way up.
                let half = (wmax * (0.25 + 0.75 * (t * 1.6).min(1.0)) * (1.0 - (t * t).powi(3))) as i32;
                let yy = cy - k;
                for dx in -half..=half {
                    let edge = (dx.abs() as f32 / half.max(1) as f32).min(1.0);
                    let mut c = palette::shade(col, 1.0 - 0.35 * edge);
                    if snow > 0.08 && t > 0.22 && dx <= 1 {
                        let hsh = tex::hash2(cx + dx, yy, 0x5C7);
                        if hsh < 0.20 + 0.65 * snow * t {
                            c = palette::mix(c, if t > 0.6 { cap } else { shade }, (0.55 + 0.4 * snow).min(0.92));
                        }
                    }
                    fb.put(cx + dx, yy, c);
                }
                if half == 0 {
                    fb.put(cx, yy, if snow > 0.15 && t > 0.5 { cap } else { col });
                }
            }
        }
        _ => {
            // Japanese maple: deciduous — bare winter branches in winter, and
            // snow-laden when still in leaf during snow.
            if season.bare_for(jitter) > 0.72 {
                // Keep dark maple bark (never birch white at variant % 3 == 1).
                let maple_var = variant - (variant % 3);
                draw_bare_tree(fb, cx, cy, 0, maple_var, jitter, snow, look, TreeSpecies::JapaneseMaple, false);
                return;
            }
            let trunk = if big { 12 } else { 9 };
            fb.fill_rect(cx - 1, cy - trunk, 2, trunk + 1, palette::rgb(0x5a, 0x40, 0x38));
            let rx = if big { 13.0 } else { 10.0 };
            let ry = if big { 10.0 } else { 8.0 };
            let ccx = cx as f32 + ((jitter * 9.0).fract() - 0.5) * 2.0;
            let ccy = (cy - trunk) as f32 - ry * 0.55;
            let red = palette::rgb(0xa8, 0x38, 0x38);
            let dark = palette::rgb(0x76, 0x24, 0x28);
            let lit = palette::rgb(0xd0, 0x5a, 0x44);
            tex::ellipse_px(fb, ccx, ccy, rx, ry, |px, py, d| {
                let patch = tex::hash2(px / 2, py / 2, 0x9A1);
                let mut c = if (px as f32 - ccx) / rx + (py as f32 - ccy) / ry < -0.1 {
                    lit
                } else if d > 0.55 {
                    dark
                } else {
                    red
                };
                if patch > 0.72 {
                    c = palette::shade(c, 1.08);
                } else if patch < 0.26 {
                    c = palette::shade(c, 0.9);
                }
                c
            });
            if snow > 0.08 {
                snow_cap(fb, ccx, ccy, rx, ry, snow, (jitter * 4096.0) as u32);
            }
        }
    }
}

/// One park accent tree, for the city's parks (B26c draws its own trees; D64
/// adds the exotics). `pick` chooses the species so a park is not all palms.
pub fn draw_park_accent(fb: &mut Framebuffer, cx: i32, cy: i32, pick: u8, variant: u8) {
    let sp = match pick % 3 {
        0 => TreeSpecies::Palm,
        1 => TreeSpecies::Cypress,
        _ => TreeSpecies::JapaneseMaple,
    };
    let season = SeasonLook::default();
    let look = crate::biome::look(map::Biome::Temperate);
    draw_park_tree(fb, cx, cy, 1, sp, variant, (variant as f32 * 0.31).fract(), &season, 0.0, look);
}

fn draw_bush(
    fb: &mut Framebuffer,
    cx: i32,
    cy: i32,
    v: u8,
    jitter: f32,
    snow: f32,
    look: &Ground,
) {
    let w = (5 + (v % 2) as i32) * dd();
    let h = (3 + (jitter * 2.0) as i32) * dd();
    let dormant = palette::rgb(0x64, 0x5c, 0x4e);
    let mute = (0.85 * snow).min(0.90);
    let b0 = if snow > 0.05 { palette::mix(look.bush[0], dormant, mute) } else { look.bush[0] };
    let b1 = if snow > 0.05 { palette::mix(look.bush[1], dormant, mute) } else { look.bush[1] };
    // A clump of leaves: two tones with a hashed lattice.
    tex::ellipse_px(fb, cx as f32, (cy - h / 2) as f32, (w / 2) as f32, (h / 2) as f32, |px, py, _d| {
        if tex::hash2(px, py, 0xe5) > 0.62 { b0 } else { b1 }
    });
    fb.put(cx, cy - h, palette::shade(b0, 1.15));
    // B76 r2 / B153a round 3: a shrub under snow carries a cap across its
    // crown so it reads as a snow-draped mound, not a bright green disc.
    if snow > 0.05 {
        let cap = crate::snow::snow_colour();
        let shade = crate::snow::shade_colour();
        let rx = (w as f32 * 0.5).max(1.0);
        let ry = (h as f32 * 0.5).max(1.0);
        let ccy = cy as f32 - ry;
        for dy in 0..=h {
            let py = cy - h + dy;
            let ny = (py as f32 - ccy) / ry;
            if ny.abs() > 1.0 {
                continue;
            }
            let half = (rx * (1.0 - ny * ny).max(0.0).sqrt()) as i32;
            let t = dy as f32 / h.max(1) as f32;
            let cov = snow * (1.0 - 0.30 * t).clamp(0.0, 1.0);
            for dx in -half..=half {
                let hsh = tex::hash2(cx + dx, py, 0x5c0a);
                if hsh > 0.30 + 0.68 * cov {
                    continue;
                }
                let c = if t < 0.50 { cap } else { shade };
                fb.put_blended(cx + dx, py, c, (0.62 + 0.36 * cov).min(0.96));
            }
        }
    }
}

fn draw_boulder(fb: &mut Framebuffer, cx: i32, cy: i32, v: u8, jitter: f32, look: &Ground) {
    let w = (5 + (v % 3) as i32) * dd();
    let h = 3 * dd();
    // A faceted rock: lit top-left, shadowed right, a crack.
    tex::ellipse_px(fb, cx as f32, (cy - h / 2) as f32, (w / 2) as f32, (h / 2) as f32, |px, py, d| {
        let lit = (px - cx) as f32 / (w as f32 * 0.5) + (py - cy) as f32 / (h as f32 * 0.5);
        let mut c = if lit < -0.2 { look.boulder[0] } else { look.boulder[1] };
        if d > 0.88 {
            c = palette::shade(c, 0.9);
        }
        c
    });
    fb.line(
        (cx as f32 - w as f32 * 0.2, cy as f32 - h as f32 * 0.6),
        (cx as f32 + w as f32 * 0.1, cy as f32 - 1.0),
        palette::shade(look.boulder[1], 0.8),
    );
    let _ = jitter;
}

/// Tall grass: a clump of blades, a few catching the light (D64).
fn draw_tall_grass(fb: &mut Framebuffer, cx: i32, cy: i32, v: u8, jitter: f32, snow: f32, look: &Ground) {
    if snow > 0.55 {
        return;
    }
    // Three clumps spread over the tile: one prop per tile is one clump in the
    // model, but a meadow should not read as bare ground with tufts on a grid.
    let offsets = [(0, 0), (-11, -3), (10, 2)];
    for (ci, (ox, oy)) in offsets.iter().enumerate() {
        let n = 3 + (v as usize % 3) + ci;
        for i in 0..n {
            let a = jitter * 41.0 + i as f32 * 2.1 + ci as f32;
            let dx = ((a.cos() * 7.0) as i32).clamp(-7, 7);
            let len = 3 + ((a.sin() * 0.5 + 0.5) * 5.0) as i32 + (v % 2) as i32;
            let lean = if i % 2 == 0 { 1 } else { -1 };
            // Darker than the ground, so a clump reads as grass and not as
            // texture (B42).
            let mut base = palette::shade(look.grass[1], 0.82);
            if snow > 0.10 {
                base = palette::mix(base, crate::snow::shade_colour(), (snow * 1.1).min(0.75));
            }
            for k in 0..len {
                let c = if k + 1 == len {
                    if snow > 0.15 { crate::snow::snow_colour() } else { palette::shade(base, 1.55) }
                } else {
                    base
                };
                fb.put(cx + ox + dx + (k / 3) * lean, cy + oy - k, c);
            }
        }
        if jitter > 0.45 + 0.15 * ci as f32 && snow <= 0.15 {
            // A seed head on the taller clumps.
            let dx = ((jitter * 23.0 + ci as f32 * 3.7).cos() * 6.0) as i32;
            fb.put(cx + ox + dx, cy + oy - 6, palette::rgb(0xc8, 0xb4, 0x6a));
        }
    }
}

/// Reeds and cattails on the water's edge (D64): tall thin stalks with a brown
/// seed head on some of them, standing in the shallows' colour.
fn draw_reeds(fb: &mut Framebuffer, cx: i32, cy: i32, v: u8, jitter: f32, look: &Ground) {
    let n = 4 + (v % 3) as i32;
    // Reeds keep their own green, tinted by the land (a desert oasis reed is
    // olive, a jungle one is vivid).
    let stem = palette::mix(palette::rgb(0x6e, 0x84, 0x3e), look.blade, 0.35);
    for i in 0..n {
        let a = jitter * 29.0 + i as f32 * 2.4;
        let dx = ((a.cos() * 7.0) as i32).clamp(-7, 7);
        let h = 6 + ((a.sin() * 0.5 + 0.5) * 8.0) as i32;
        let lean = if i % 3 == 0 { 1 } else { 0 };
        for k in 0..h {
            fb.put(cx + dx + (k / 4) * lean, cy - k, if k > h - 3 { palette::shade(stem, 1.12) } else { stem });
        }
        if i % 2 == 0 {
            // The cattail.
            fb.fill_rect(cx + dx + (h / 4) * lean, cy - h - 2, 1, 2, palette::rgb(0x6a, 0x44, 0x2a));
        }
    }
}

/// A fallen log lying across the grass, with an end-grain ring (D64).
/// B251: a young tree, the stage between brambles and a wood. In the product
/// view it is the old art's small tree, which stands at about 4-5 m against
/// the real-scale 10-20 m wood trees; in the old view it is drawn at half size.
#[allow(clippy::too_many_arguments)]
fn draw_sapling(
    fb: &mut Framebuffer,
    cx: i32,
    cy: i32,
    species: TreeSpecies,
    variant: u8,
    jitter: f32,
    season: &SeasonLook,
    snow: f32,
    look: &Ground,
) {
    // A young tree stands in the undergrowth it grew up through: brambles
    // and weeds round its foot (the same scrub the open tiles carry).
    if !matches!(species.kind(), TreeKind::Succulent) {
        draw_scrub(fb, cx, cy, (variant & 3) | 2 << 2, jitter, season, snow, look);
    }
    if crate::worldscale::is_real() {
        let _g = crate::worldscale::suspend();
        draw_tree_dispatch(fb, cx, cy, species, 0, variant, jitter, season, snow, false, true, look);
    } else {
        scaled_k_via_scratch(fb, cx, cy, 0.5, |s, x, y| {
            draw_tree_dispatch(s, x, y, species, 0, variant, jitter, season, snow, false, true, look);
        });
    }
}

/// Draw `f` into a scratch and put it on `fb` scaled by `k` (nearest
/// neighbour; `k < 1` shrinks).
fn scaled_k_via_scratch(fb: &mut Framebuffer, cx: i32, cy: i32, k: f32, f: impl FnOnce(&mut Framebuffer, i32, i32)) {
    let (w, h) = (110usize, 120usize);
    let (scx, scy) = (55i32, 100i32);
    let mut s = Framebuffer::new(w, h);
    f(&mut s, scx, scy);
    let (ow, oh) = (((w as f32) * k) as i32, ((h as f32) * k) as i32);
    let (bx, by) = (cx - ((scx as f32) * k) as i32, cy - ((scy as f32) * k) as i32);
    for dy in 0..oh {
        let sy = ((dy as f32) / k) as usize;
        if sy >= h {
            continue;
        }
        for dx in 0..ow {
            let sx = ((dx as f32) / k) as usize;
            if sx >= w {
                continue;
            }
            let c = s.px()[sy * w + sx];
            if c != crate::palette::TRANSPARENT && (c >> 24) != 0 {
                fb.put(bx + dx, by + dy, c);
            }
        }
    }
}

/// B251: a dead tree still standing. A silver-grey trunk with a broken top and
/// a few bare limbs (a conifer's are short stubs all the way up; a
/// broadleaf's fork into two or three crooked arms). Lit from the left like
/// every trunk in the wood.
#[allow(clippy::too_many_arguments)]
fn draw_snag(
    fb: &mut Framebuffer,
    cx: i32,
    cy: i32,
    species: TreeSpecies,
    variant: u8,
    jitter: f32,
    snow: f32,
    look: &Ground,
) {
    let k = if crate::worldscale::is_real() { crate::worldscale::TREE_K } else { 1.0 };
    // B251 stage 3: a tree the wildfire killed stands black, the char split
    // in a lighter grey where the bark has cracked.
    let charred = variant & 0x80 != 0;
    let variant = variant & 0x7F;
    let grey = if charred {
        palette::rgb(0x2a, 0x24, 0x22)
    } else {
        palette::mix(look.trunk, palette::rgb(0x9c, 0x96, 0x8c), 0.62)
    };
    let lit = if charred { palette::rgb(0x58, 0x52, 0x4c) } else { palette::mix(grey, palette::rgb(0xd8, 0xd2, 0xc4), 0.35) };
    let dark = if charred { palette::rgb(0x14, 0x10, 0x10) } else { palette::shade(grey, 0.62) };
    // A dead tree keeps most of its height: its bare grey top stands above
    // the crowns round it, which is how a snag reads in a wood from above.
    let hgt = ((46.0 + jitter * 14.0 + (variant % 3) as f32 * 3.0) * k) as i32;
    let tw = ((2.0 + (variant % 2) as f32) * k * 0.75).round().max(2.0) as i32;
    let lean = (jitter - 0.5) * 0.12;
    let trunk_x = |yy: i32| cx + (lean * yy as f32) as i32;
    // The trunk, tapering, with a lit left edge and a shaded right one.
    for yy in 0..hgt {
        let taper = 1.0 - yy as f32 / hgt as f32 * 0.55;
        let w = ((tw as f32) * taper).round().max(1.0) as i32;
        let x0 = trunk_x(yy) - w / 2;
        for dx in 0..w {
            let c = if dx == 0 { lit } else if dx == w - 1 && w > 1 { dark } else { grey };
            fb.put(x0 + dx, cy - yy, c);
        }
    }
    // The broken top: a jagged splinter.
    let tx = trunk_x(hgt);
    fb.put(tx, cy - hgt, lit);
    fb.put(tx + 1, cy - hgt - 1, grey);
    fb.put(tx, cy - hgt - 2, dark);
    // Limbs.
    let conifer = species.kind() == TreeKind::Conifer;
    let n = if conifer { 6 } else { 3 + (variant % 2) as i32 };
    for i in 0..n {
        let f = if conifer { 0.30 + 0.62 * i as f32 / n as f32 } else { 0.52 + 0.38 * i as f32 / n as f32 };
        let y0 = cy - (hgt as f32 * f) as i32;
        let x0 = trunk_x(cy - y0);
        let side = if (i + variant as i32) % 2 == 0 { 1 } else { -1 };
        let len = if conifer {
            ((5.0 - 3.0 * f + jitter * 2.0) * k) as i32
        } else {
            ((7.0 + jitter * 4.0 - i as f32) * k) as i32
        };
        let rise = if conifer { 0.25 } else { 0.85 };
        for s in 1..=len.max(2) {
            let px = x0 + side * s;
            let py = y0 - (s as f32 * rise) as i32;
            fb.put(px, py, if side < 0 { lit } else { grey });
            // A twig fork near the end of a broadleaf limb.
            if !conifer && s == len * 2 / 3 {
                for t in 1..=(len / 3).max(1) {
                    fb.put(px + side * t / 2, py - t, dark);
                }
            }
        }
    }
    // Snow caught on the limbs.
    if snow > 0.3 {
        let white = palette::rgb(0xf2, 0xf4, 0xf8);
        fb.put(tx, cy - hgt - 1, white);
    }
    // A shadow-dark base and a ring of shed bark.
    fb.put(cx - tw, cy + 1, dark);
    fb.put(cx + tw, cy + 1, dark);
}

/// B251: a heap of broken masonry where a building stood: lumps of brick,
/// render and concrete, a snapped beam, with the weeds growing over it as
/// `v >> 2` rises (0 fresh .. 3 mostly green).
fn draw_rubble(fb: &mut Framebuffer, cx: i32, cy: i32, v: u8, jitter: f32, snow: f32, look: &Ground) {
    // Stage 3 review: the heaps are as big as what fell (bits 4-5: one or
    // two storeys, three to six, seven and up), and black where a fire took
    // the building (bit 6).
    let size = ((v >> 4) & 3).min(2) as f32;
    let charred = v & 0x40 != 0;
    let k = if crate::worldscale::is_real() { 1.5 } else { 1.0 };
    let tall = 1.0 + 0.7 * size;
    let hw = (map::iso_consts::half_w() as f32 * 0.78) as i32;
    let hh = (map::iso_consts::half_h() as f32 * 0.78) as i32;
    let green = (v >> 2) & 3;
    let soot = |c: Color| if charred { palette::mix(c, palette::rgb(0x1c, 0x18, 0x16), 0.72) } else { c };
    let brick = [soot(palette::rgb(0x9a, 0x5a, 0x44)), soot(palette::rgb(0x7c, 0x46, 0x36))];
    let render_c = [soot(palette::rgb(0xb8, 0xb0, 0xa2)), soot(palette::rgb(0x8e, 0x88, 0x7e))];
    let concrete = [soot(palette::rgb(0xa4, 0xa2, 0x9c)), soot(palette::rgb(0x76, 0x74, 0x70))];
    let dust = soot(palette::mix(look.earth[3], palette::rgb(0x9a, 0x92, 0x86), 0.5));
    let weed = [look.bush[0], look.bush[1], palette::mix(look.grass[3], look.bush[0], 0.5)];
    let h = |i: i32| -> f32 {
        let n = (i as u32).wrapping_mul(0x9E37_79B9) ^ ((jitter * 65535.0) as u32).wrapping_mul(0x85EB_CA6B) ^ v as u32;
        let n = n ^ (n >> 15);
        let n = n.wrapping_mul(0x2C1B_3C6D);
        ((n ^ (n >> 12)) & 0xFFFF) as f32 / 65535.0
    };
    // The spread of dust and grit under the heaps.
    for i in 0..(40.0 * k) as i32 {
        let (u, w) = (h(i * 3) * 2.0 - 1.0, h(i * 3 + 1) * 2.0 - 1.0);
        if u.abs() + w.abs() > 1.0 {
            continue;
        }
        let x = cx + (u * hw as f32) as i32;
        let y = cy + (w * hh as f32) as i32;
        let c = if h(i * 3 + 2) < 0.25 * green as f32 { weed[i as usize % 3] } else { dust };
        fb.put(x, y, c);
    }
    // The heaps: 3-5 mounds, each a dome of lumps lit from the upper left.
    let mounds = 3 + (v & 3) as i32 % 3 + size as i32;
    let mut order: Vec<i32> = (0..mounds).collect();
    // Back to front, so the near heaps overlap the far ones.
    order.sort_by(|a, b| h(101 + a * 7).partial_cmp(&h(101 + b * 7)).unwrap_or(std::cmp::Ordering::Equal));
    for m in order {
        let (u, w) = (h(100 + m * 7) * 1.2 - 0.6, h(101 + m * 7) * 1.2 - 0.6);
        let mx = cx + (u * hw as f32) as i32;
        let my = cy + (w * hh as f32) as i32;
        let r = ((4.0 + h(102 + m * 7) * 5.0) * k * (1.0 + 0.3 * size)) as i32;
        let ht = ((2.5 + h(103 + m * 7) * 3.5) * k * tall) as i32;
        let mat = match (h(104 + m * 7) * 3.0) as i32 {
            0 => brick,
            1 => render_c,
            _ => concrete,
        };
        for dy in -ht..=r / 2 {
            for dx in -r..=r {
                // A dome: its silhouette is a half-ellipse sitting on the ground.
                let fx = dx as f32 / r as f32;
                let top = -(ht as f32) * (1.0 - fx * fx).max(0.0).sqrt();
                let bottom = (r as f32 * 0.5) * (1.0 - fx * fx).max(0.0).sqrt();
                let fy = dy as f32;
                if fy < top || fy > bottom {
                    continue;
                }
                // Lumps: a coarse cell noise picks a chunk's tone.
                let cell = h(1000 + m * 131 + (dx + 64) / 2 * 7 + (dy + 64) / 2 * 977);
                let base = if cell < 0.5 { mat[0] } else if cell < 0.8 { mat[1] } else { concrete[0] };
                let mut c = if dx < 0 && fy < top + 2.0 {
                    palette::mix(base, palette::rgb(0xe0, 0xd8, 0xc8), 0.25)
                } else if dx > r / 3 {
                    palette::shade(base, 0.72)
                } else {
                    base
                };
                if cell > 0.93 {
                    c = palette::shade(c, 0.55); // a gap between lumps
                }
                // The weeds take the heap from the bottom up.
                let g = h(5000 + m * 31 + dx * 13 + dy * 101);
                let reach = green as f32 * 0.28 + if fy > top * 0.4 { 0.12 } else { 0.0 };
                if green > 0 && g < reach {
                    c = weed[(g * 30.0) as usize % 3];
                }
                if snow > 0.4 && fy < top + 1.5 {
                    c = palette::rgb(0xee, 0xf0, 0xf4);
                }
                fb.put(mx + dx, my + dy, c);
            }
        }
    }
    // A tall building leaves slabs of floor tilted out of the heap, with the
    // rods bent out of their broken edges.
    if size >= 1.0 {
        let slab = concrete[0];
        let edge = concrete[1];
        let rod = palette::rgb(0x6a, 0x3c, 0x2a);
        for s_i in 0..(size as i32) {
            let sx = cx + (h(950 + s_i) * 16.0 - 8.0) as i32;
            let sy = cy - (2.0 + h(951 + s_i) * 3.0) as i32;
            let len = ((10.0 + 6.0 * size) * k) as i32;
            let rise = (len as f32 * (0.3 + 0.4 * h(952 + s_i))) as i32;
            for t in 0..len {
                let yy = sy - t * rise / len.max(1);
                for d in 0..(2.0 * k) as i32 {
                    fb.put(sx + t, yy + d, if d == 0 { palette::mix(slab, palette::rgb(0xe0, 0xd8, 0xc8), 0.2) } else { edge });
                }
            }
            for r_i in 0..3 {
                let rx = sx + len - 1;
                let ry = sy - rise + r_i;
                for t in 1..(3.0 * k) as i32 {
                    fb.put(rx + t, ry - t / 2 - r_i, rod);
                }
            }
        }
    }
    // A snapped beam or a bent rod sticking out of one heap.
    if v & 1 == 0 {
        let wood = if charred { palette::rgb(0x22, 0x1c, 0x18) } else { palette::rgb(0x5e, 0x48, 0x36) };
        let bx = cx + (h(900) * 10.0 - 5.0) as i32;
        let by = cy - (2.0 * k) as i32;
        let len = (9.0 * k) as i32;
        for s in 0..len {
            fb.put(bx + s, by - s / 2, wood);
            fb.put(bx + s, by - s / 2 + 1, palette::shade(wood, 0.7));
        }
    }
}

/// B251: the overgrowth on land left alone, over most of the tile: clumps of
/// weeds with fireweed spikes and ragwort at first (`v >> 2` = 0), then
/// tangled brambles, then a thicket of young shrubs (elder, hawthorn) in
/// blossom in spring and turning in autumn.
#[allow(clippy::too_many_arguments)]
fn draw_scrub(fb: &mut Framebuffer, cx: i32, cy: i32, v: u8, jitter: f32, season: &SeasonLook, snow: f32, look: &Ground) {
    let k = if crate::worldscale::is_real() { 1.5 } else { 1.0 };
    let stage = ((v >> 2) & 3) as i32;
    let hw = (map::iso_consts::half_w() as f32 * 0.80) as i32;
    let hh = (map::iso_consts::half_h() as f32 * 0.80) as i32;
    let h = |i: i32| -> f32 {
        let n = (i as u32).wrapping_mul(0x9E37_79B9) ^ ((jitter * 65535.0) as u32).wrapping_mul(0x85EB_CA6B) ^ (v as u32) << 7;
        let n = n ^ (n >> 15);
        let n = n.wrapping_mul(0x2C1B_3C6D);
        ((n ^ (n >> 12)) & 0xFFFF) as f32 / 65535.0
    };
    // The season: dry and ochre in late summer, rust in autumn, brown stems
    // in winter, fresh in spring.
    let ochre = palette::rgb(0xa8, 0x8e, 0x4a);
    let rust = palette::rgb(0x9a, 0x5a, 0x2e);
    let stem = palette::rgb(0x6e, 0x58, 0x42);
    // Stage 3 review: autumn must read as a clear turn at phone size, the
    // brambles to rust and red, the weeds and grasses to ochre.
    let dry = (season.grass_dry * 0.5).clamp(0.0, 0.8);
    let bare = season.bareness.clamp(0.0, 1.0);
    let fall = season.autumn.clamp(0.0, 1.0);
    let tone = |c: Color| {
        let c = palette::mix(c, ochre, dry);
        palette::mix(c, stem, bare * 0.7)
    };
    // Each clump turns its own way: rust, ochre, or a deep bramble red.
    let fall_tone = |c: Color, g: usize| {
        if fall <= 0.02 {
            return c;
        }
        let to = match g % 3 {
            0 => rust,
            1 => palette::rgb(0xb4, 0x8a, 0x34),
            _ => palette::rgb(0x8a, 0x34, 0x26),
        };
        palette::mix(c, to, (fall * 1.1).min(0.9) * (1.0 - bare * 0.6))
    };
    let greens = [
        tone(look.bush[0]),
        tone(look.bush[1]),
        tone(palette::mix(look.leaf[1], look.bush[0], 0.5)),
        tone(palette::mix(look.grass[4], look.bush[1], 0.4)),
    ];
    let dark = palette::shade(greens[1], 0.62);
    let white = palette::rgb(0xf2, 0xf4, 0xf8);
    // Clumps: more, wider and taller as the stage rises.
    let n = ((14 + stage * 6) as f32 * k) as i32;
    let mut clumps: Vec<(i32, i32, i32, i32, usize)> = Vec::with_capacity(n as usize);
    for i in 0..n {
        let (u, w) = (h(i * 5) * 2.0 - 1.0, h(i * 5 + 1) * 2.0 - 1.0);
        if u.abs() + w.abs() > 1.0 {
            continue;
        }
        let x = cx + (u * hw as f32) as i32;
        let y = cy + (w * hh as f32) as i32;
        let r = ((3.0 + stage as f32 * 1.8 + h(i * 5 + 2) * 3.0) * k) as i32;
        let ht = ((2.0 + stage as f32 * 2.2 + h(i * 5 + 3) * 3.0) * k) as i32;
        clumps.push((x, y, r.max(2), ht.max(2), (h(i * 5 + 4) * 4.0) as usize));
    }
    // Back to front, so nearer clumps overlap the ones behind.
    clumps.sort_by_key(|c| c.1);
    for (i, &(x, y, r, ht, g)) in clumps.iter().enumerate() {
        let base = fall_tone(greens[g % 4], g + i);
        for dy in -ht..=r / 3 {
            for dx in -r..=r {
                let fx = dx as f32 / r as f32;
                let top = -(ht as f32) * (1.0 - fx * fx).max(0.0).sqrt();
                let bottom = (r as f32 / 3.0) * (1.0 - fx * fx).max(0.0).sqrt();
                let fy = dy as f32;
                if fy < top || fy > bottom {
                    continue;
                }
                // Leafy, broken edge: skip some pixels near the rim.
                let rim = fy - top < 1.5 || (fx.abs() > 0.8);
                let n = h(7000 + i as i32 * 97 + dx * 13 + dy * 131);
                if rim && n < 0.35 {
                    continue;
                }
                let mut c = if fy < top + (ht as f32) * 0.35 && dx < r / 3 {
                    palette::mix(base, palette::rgb(0xd8, 0xe4, 0x9a), 0.18)
                } else if dy > 0 || dx > r / 2 {
                    palette::shade(base, 0.74)
                } else {
                    base
                };
                if n > 0.9 {
                    c = dark;
                }
                if snow > 0.4 && fy < top + 1.5 {
                    c = white;
                }
                fb.put(x + dx, y + dy, c);
            }
        }
        // Brambles: an arching cane or two over the clump.
        if stage >= 2 && i % 3 == 0 {
            let cane = palette::mix(rust, dark, 0.5);
            let len = (r as f32 * 1.6) as i32;
            for s in 0..len {
                let t = s as f32 / len as f32;
                let px = x - r + s;
                let py = y - ht - (2.0 * (t * std::f32::consts::PI).sin() * k) as i32;
                fb.put(px, py, cane);
            }
        }
    }
    // Flowers: fireweed spikes and ragwort in the weeds; elder and hawthorn
    // blossom on a thicket in spring; berries in autumn.
    let pink = palette::rgb(0xd0, 0x5a, 0x9a);
    let pink2 = palette::rgb(0xe6, 0x8c, 0xbc);
    let yellow = palette::rgb(0xe8, 0xc8, 0x3a);
    // Fireweed and ragwort flower in summer; by autumn they have gone to seed.
    let summer = (1.0 - bare) * (1.0 - season.autumn * 0.8);
    if summer > 0.25 && season.autumn < 0.3 && snow < 0.3 {
        let spikes = ((6 - stage) as f32 * 1.5 * k) as i32;
        for i in 0..spikes.max(0) {
            let (u, w) = (h(9000 + i * 3) * 1.6 - 0.8, h(9001 + i * 3) * 1.6 - 0.8);
            if u.abs() + w.abs() > 0.9 {
                continue;
            }
            let x = cx + (u * hw as f32) as i32;
            let y = cy + (w * hh as f32) as i32;
            let tall = ((6.0 + stage as f32 * 2.0 + h(9002 + i * 3) * 4.0) * k) as i32;
            if h(9100 + i) < 0.6 {
                // Fireweed: a stem and a pink spike.
                for s in 0..tall {
                    let c = if s > tall * 3 / 5 { if s % 2 == 0 { pink } else { pink2 } } else { greens[1] };
                    fb.put(x, y - s, c);
                }
            } else {
                // Ragwort: a flat yellow head.
                for s in 0..tall * 2 / 3 {
                    fb.put(x, y - s, greens[0]);
                }
                for d in -1..=1 {
                    fb.put(x + d, y - tall * 2 / 3, yellow);
                }
            }
        }
    }
    if stage >= 3 {
        let blossom = season.blossom > 0.25 || season.fresh > 0.5;
        let berries = season.autumn > 0.3 && bare < 0.6;
        if blossom || berries {
            let c = if blossom { palette::rgb(0xf4, 0xf0, 0xe4) } else { palette::rgb(0x5a, 0x1e, 0x3a) };
            for i in 0..(14.0 * k) as i32 {
                let (u, w) = (h(9500 + i * 2) * 2.0 - 1.0, h(9501 + i * 2) * 2.0 - 1.0);
                if u.abs() + w.abs() > 0.8 {
                    continue;
                }
                fb.put(cx + (u * hw as f32) as i32, cy + (w * hh as f32) as i32 - (8.0 * k) as i32, c);
            }
        }
    }
}

/// B251 stage 3: ground a wildfire has burned. Black ash over most of the
/// tile with a ragged edge, grey ash drifts, charred stalks and stubs; the
/// fresh burn (`v >> 2` = 0) still has red embers in it, and by stage 2 the
/// first green shoots and fireweed come through the black.
#[allow(clippy::too_many_arguments)]
/// B251 stage 4: the ground of tile `(x, y)` is burnt black: burnt ground, a
/// charred snag or log, or a tree that took a ground fire with the scar round it.
fn scar_core(map: &TileMap, x: i32, y: i32) -> bool {
    map.in_bounds(x, y) && matches!(map.at(x, y).prop, Prop::Burnt(_) | Prop::Snag { variant: 0x80..=0xFF, .. } | Prop::Log(2..=3))
}

fn scar_at(map: &TileMap, x: i32, y: i32) -> bool {
    if scar_core(map, x, y) {
        return true;
    }
    map.in_bounds(x, y)
        && matches!(map.at(x, y).prop, Prop::Tree { .. })
        && [(1, 0), (-1, 0), (0, 1), (0, -1)].iter().filter(|&&(dx, dy)| scar_core(map, x + dx, y + dy)).count() >= 3
}

/// What a tile needs to draw its part of a burn scar: which of the nine tiles
/// round it are black, the wind the fire ran with (map space, unit or zero)
/// and how far the green has come back.
#[derive(Clone, Copy)]
pub(crate) struct Scar {
    x: i32,
    y: i32,
    nb: [[f32; 3]; 3],
    dir: (f32, f32),
    stage: i32,
}

fn scar_ring(map: &TileMap, x: i32, y: i32) -> Option<Scar> {
    let mut nb = [[0.0f32; 3]; 3];
    let mut any = false;
    let mut dir = (0.0, 0.0);
    let mut stage = 0;
    let mut got = false;
    for j in 0..3 {
        for i in 0..3 {
            let (tx, ty) = (x + i - 1, y + j - 1);
            if scar_at(map, tx, ty) {
                nb[j as usize][i as usize] = 1.0;
                any = true;
            }
            if let (false, Some(Prop::Burnt(v))) = (got, map.get(tx, ty).map(|t| t.prop)) {
                let oct = (v >> 4) & 0xF;
                stage = ((v >> 2) & 3) as i32;
                if oct != 0 {
                    let a = ((oct - 1) as f32 * 45.0).to_radians();
                    dir = (a.cos(), a.sin());
                    got = true;
                }
            }
        }
    }
    if let Some(Prop::Burnt(v)) = map.get(x, y).map(|t| t.prop) {
        stage = ((v >> 2) & 3) as i32;
    }
    any.then_some(Scar { x, y, nb, dir, stage })
}

#[inline]
fn lattice(i: i32, j: i32, salt: u32) -> f32 {
    let n = (i as u32).wrapping_mul(0x9E37_79B9) ^ (j as u32).wrapping_mul(0x85EB_CA6B) ^ salt.wrapping_mul(0xC2B2_AE35);
    let n = n ^ (n >> 15);
    let n = n.wrapping_mul(0x2C1B_3C6D);
    ((n ^ (n >> 12)) & 0xFFFF) as f32 / 65535.0
}

/// Smooth value noise in map space, 0..1.
fn scar_noise(u: f32, v: f32, salt: u32) -> f32 {
    let (i, j) = (u.floor(), v.floor());
    let (fu, fv) = (u - i, v - j);
    let (su, sv) = (fu * fu * (3.0 - 2.0 * fu), fv * fv * (3.0 - 2.0 * fv));
    let (i, j) = (i as i32, j as i32);
    let a = lattice(i, j, salt) + (lattice(i + 1, j, salt) - lattice(i, j, salt)) * su;
    let b = lattice(i, j + 1, salt) + (lattice(i + 1, j + 1, salt) - lattice(i, j + 1, salt)) * su;
    a + (b - a) * sv
}

impl Scar {
    /// The scar field at a point in the tile (`a`, `b` along the map's x and
    /// y, -0.5..0.5): above [`Scar::edge`] is black. It is the burnt tiles
    /// blended between their centres, pushed downwind, broken by noise
    /// stretched along the wind (so the edge reaches out in fingers where the
    /// front ran) and holed by unburnt islands. It is a function of the map
    /// point alone, so two tiles agree along the line they share.
    fn field(&self, a: f32, b: f32) -> f32 {
        let u = self.x as f32 + 0.5 + a;
        let v = self.y as f32 + 0.5 + b;
        let (gx, gy) = ((a - self.dir.0 * 0.32 + 1.0).clamp(0.0, 2.0), (b - self.dir.1 * 0.32 + 1.0).clamp(0.0, 2.0));
        let (i0, j0) = ((gx.floor() as usize).min(1), (gy.floor() as usize).min(1));
        let (fx, fy) = (gx - i0 as f32, gy - j0 as f32);
        let top = self.nb[j0][i0] + (self.nb[j0][i0 + 1] - self.nb[j0][i0]) * fx;
        let bot = self.nb[j0 + 1][i0] + (self.nb[j0 + 1][i0 + 1] - self.nb[j0 + 1][i0]) * fx;
        let base = top + (bot - top) * fy;
        let (d0, d1) = self.dir;
        let n = if d0 == 0.0 && d1 == 0.0 {
            0.65 * scar_noise(u * 2.0, v * 2.0, 0x5C1) + 0.35 * scar_noise(u * 4.6, v * 4.6, 0x5C2)
        } else {
            let along = u * d0 + v * d1;
            let across = -u * d1 + v * d0;
            0.65 * scar_noise(along * 1.1, across * 3.2, 0x5C1) + 0.35 * scar_noise(along * 2.4, across * 6.5, 0x5C2)
        };
        let island = scar_noise(u * 0.85 + 17.3, v * 0.85 - 5.1, 0x5C3);
        base + (n - 0.5) * 1.05 - if island < 0.1 { (0.1 - island) * 9.0 } else { 0.0 }
    }

    /// The black's threshold: the scar shrinks back as the green returns.
    fn edge(&self) -> f32 {
        0.5 + 0.07 * self.stage as f32
    }
}

#[inline]
fn pix_hash(px: i32, py: i32) -> f32 {
    lattice(px, py, 0x5C9)
}

/// Paint the scar's black over one tile's diamond where the field says so
/// (`full`: the burnt tile itself, with its ash flecks; otherwise a
/// neighbour's edge reaching over, or the ground under a charred snag).
fn paint_scar(fb: &mut Framebuffer, cx: i32, cy: i32, s: &Scar, snow: f32) {
    let hw = map::iso_consts::half_w() as f32;
    let hh = map::iso_consts::half_h() as f32;
    let black = [palette::rgb(0x1e, 0x1a, 0x18), palette::rgb(0x2a, 0x25, 0x22), palette::rgb(0x36, 0x30, 0x2c)];
    let ash = [palette::rgb(0x6e, 0x6a, 0x66), palette::rgb(0x8c, 0x88, 0x84)];
    let singe = [palette::rgb(0x5c, 0x46, 0x2c), palette::rgb(0x4a, 0x38, 0x26)];
    let white = palette::rgb(0xee, 0xf0, 0xf4);
    let edge = s.edge();
    // A little past the diamond, so two tiles' black meets without a seam
    // (the field is the same on both sides of the line, so they agree).
    let (hw, hh) = (hw + 4.0, hh + 2.0);
    let y0 = (cy as f32 - hh).ceil() as i32;
    let y1 = (cy as f32 + hh).floor() as i32;
    for py in y0..=y1 {
        let dy = py as f32 - cy as f32;
        let half = hw * (1.0 - dy.abs() / hh);
        let xa = (cx as f32 - half).ceil() as i32;
        let xb = (cx as f32 + half).floor() as i32;
        for px in xa..=xb {
            let dx = px as f32 - cx as f32;
            let a = ((dx / hw + dy / hh) * 0.5).clamp(-0.5, 0.5);
            let b = ((dy / hh - dx / hw) * 0.5).clamp(-0.5, 0.5);
            let f = s.field(a, b);
            if f <= edge - 0.07 {
                continue;
            }
            let n = pix_hash(px, py);
            // A singed rim: the grass browned but not burnt, then the black.
            let c = if f <= edge {
                if n < (f - edge + 0.07) / 0.07 * 0.8 { singe[(n * 7.0) as usize % 2] } else { continue }
            } else if snow > 0.4 && n > 0.35 {
                white
            } else if n > 0.93 {
                ash[(n * 100.0) as usize % 2]
            } else {
                black[((n * 37.0) as usize) % 3]
            };
            fb.put(px, py, c);
        }
    }
}

fn draw_burnt(fb: &mut Framebuffer, cx: i32, cy: i32, v: u8, jitter: f32, snow: f32, look: &Ground, scar: Option<Scar>) {
    let k = if crate::worldscale::is_real() { 1.5 } else { 1.0 };
    let stage = ((v >> 2) & 3) as i32;
    let hw = map::iso_consts::half_w() as f32;
    let hh = map::iso_consts::half_h() as f32;
    let h = |i: i32| -> f32 {
        let n = (i as u32).wrapping_mul(0x9E37_79B9) ^ ((jitter * 65535.0) as u32).wrapping_mul(0x85EB_CA6B) ^ (v as u32) << 9;
        let n = n ^ (n >> 15);
        let n = n.wrapping_mul(0x2C1B_3C6D);
        ((n ^ (n >> 12)) & 0xFFFF) as f32 / 65535.0
    };
    let black = [palette::rgb(0x1e, 0x1a, 0x18), palette::rgb(0x2a, 0x25, 0x22), palette::rgb(0x36, 0x30, 0x2c)];
    let ash = [palette::rgb(0x6e, 0x6a, 0x66), palette::rgb(0x8c, 0x88, 0x84)];
    // A lone burnt tile (an icon, a test) is its own scar.
    let scar = scar.unwrap_or(Scar { x: 0, y: 0, nb: [[0.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 0.0]], dir: (0.0, 0.0), stage });
    paint_scar(fb, cx, cy, &scar, snow);
    // Is a point (tile-local, -0.8..0.8 of the half diagonal) on the black?
    let on = |u: f32, w: f32| scar.field((u + w) * 0.5, (w - u) * 0.5) > scar.edge() + 0.05;
    // Ash drifts lying in pale streaks.
    for i in 0..(10.0 * k) as i32 {
        let (u, w) = (h(i * 3) * 1.6 - 0.8, h(i * 3 + 1) * 1.6 - 0.8);
        if u.abs() + w.abs() > 0.85 {
            continue;
        }
        if !on(u, w) {
            continue;
        }
        let x = cx + (u * hw) as i32;
        let y = cy + (w * hh) as i32;
        let len = (2.0 + h(i * 3 + 2) * 4.0 * k) as i32;
        for t in 0..len {
            fb.put(x + t, y + t / 3, ash[(t as usize + i as usize) % 2]);
        }
    }
    // Charred stalks and stubs: what is left of the grass, the scrub, a bush.
    for i in 0..(9.0 * k) as i32 {
        let (u, w) = (h(500 + i * 3) * 1.6 - 0.8, h(501 + i * 3) * 1.6 - 0.8);
        if u.abs() + w.abs() > 0.85 {
            continue;
        }
        if !on(u, w) {
            continue;
        }
        let x = cx + (u * hw) as i32;
        let y = cy + (w * hh) as i32;
        let tall = ((2.0 + h(502 + i * 3) * 5.0) * k) as i32;
        for t in 0..tall {
            fb.put(x, y - t, if t == tall - 1 { palette::rgb(0x0e, 0x0c, 0x0a) } else { black[0] });
        }
        if h(600 + i) < 0.4 {
            fb.put(x + 1, y - tall / 2, black[1]);
            fb.put(x + 2, y - tall / 2 - 1, black[1]);
        }
    }
    if snow > 0.4 {
        return;
    }
    if stage == 0 {
        // Embers glowing in the ash (the overlay's smoke rises from these).
        for i in 0..(8.0 * k) as i32 {
            let (u, w) = (h(800 + i * 2) * 1.4 - 0.7, h(801 + i * 2) * 1.4 - 0.7);
            if u.abs() + w.abs() > 0.75 || !on(u, w) {
                continue;
            }
            let x = cx + (u * hw) as i32;
            let y = cy + (w * hh) as i32;
            let c = if h(850 + i) < 0.4 { palette::rgb(0xf0, 0x7a, 0x2a) } else { palette::rgb(0xa8, 0x32, 0x1c) };
            fb.put(x, y, c);
            if h(860 + i) < 0.5 {
                fb.put(x + 1, y, palette::rgb(0x6a, 0x22, 0x14));
            }
        }
    }
    if stage >= 1 {
        // The first green: a few blades at stage 1, tufts and fireweed by 2.
        let n = if stage == 1 { 6.0 } else { 22.0 };
        let greens = [look.grass[4], look.bush[0], palette::mix(look.grass[3], palette::rgb(0x9a, 0xd0, 0x5a), 0.4)];
        for i in 0..(n * k) as i32 {
            let (u, w) = (h(1000 + i * 3) * 1.7 - 0.85, h(1001 + i * 3) * 1.7 - 0.85);
            if u.abs() + w.abs() > 0.9 {
                continue;
            }
            let x = cx + (u * hw) as i32;
            let y = cy + (w * hh) as i32;
            let tall = ((1.0 + h(1002 + i * 3) * (stage as f32 * 2.0)) * k) as i32;
            let g = greens[i as usize % 3];
            for t in 0..tall.max(1) {
                fb.put(x, y - t, g);
            }
            if stage >= 2 && h(1100 + i) < 0.25 {
                fb.put(x, y - tall, palette::rgb(0xd0, 0x5a, 0x9a));
                fb.put(x, y - tall - 1, palette::rgb(0xe6, 0x8c, 0xbc));
            }
        }
    }
}

fn draw_log(fb: &mut Framebuffer, cx: i32, cy: i32, v: u8, jitter: f32, look: &Ground) {
    // B246: a tree the shockwave laid flat (`100 + direction`) is drawn by the
    // ending's ground layer (`ending::nuke`), lit with the scene, not here.
    if v >= 100 {
        return;
    }
    // B251 stage 3: bit 1 = charred (a log the wildfire left), black with
    // grey ash on top instead of moss.
    let charred = v & 2 != 0;
    let v = v & 1;
    let len = 10 + (v % 2) as i32 * 4 + (jitter * 3.0) as i32;
    let wood = if charred { palette::rgb(0x2c, 0x26, 0x22) } else { palette::mix(look.trunk, palette::rgb(0x6a, 0x52, 0x3c), 0.5) };
    let bark = if charred { palette::rgb(0x16, 0x12, 0x10) } else { palette::shade(wood, 0.78) };
    let moss = if charred { palette::rgb(0x6c, 0x66, 0x60) } else { palette::mix(look.bush[1], palette::rgb(0x4e, 0x72, 0x36), 0.5) };
    let (dx, dy) = if v % 2 == 0 { (1, 0) } else { (1, 1) };
    for k in 0..len {
        let x = cx - len / 2 + k * dx;
        let y = cy - k * dy;
        fb.put(x, y, wood);
        fb.put(x, y + 1, bark);
        // Moss along the top of the trunk.
        if (k + v as i32) % 4 != 0 {
            fb.put(x, y - 1, moss);
        }
    }
    // The cut end: a pale ring.
    let ex = cx - len / 2;
    let ey = cy;
    fb.put(ex, ey, palette::rgb(0xb0, 0x96, 0x6e));
    fb.put(ex, ey + 1, palette::shade(wood, 0.9));
}

/// A scatter of small stones (D64).
fn draw_stones(fb: &mut Framebuffer, cx: i32, cy: i32, v: u8, jitter: f32, look: &Ground) {
    let n = 2 + (v % 3) as i32;
    for i in 0..n {
        let a = jitter * 33.0 + i as f32 * 2.9;
        let dx = ((a.cos() * 8.0) as i32).clamp(-8, 8);
        let dy = ((a.sin() * 4.0) as i32).clamp(-4, 4);
        let light = look.boulder[0];
        let shade = look.boulder[1];
        fb.put(cx + dx, cy + dy, light);
        fb.put(cx + dx + 1, cy + dy, shade);
        if i % 2 == 0 {
            fb.put(cx + dx, cy + dy + 1, shade);
        }
    }
}

fn draw_meadow(fb: &mut Framebuffer, cx: i32, cy: i32, v: u8, jitter: f32, snow: f32, look: &Ground) {
    if snow > 0.25 {
        return;
    }
    // Flower clumps scattered inside the tile's diamond, plus a few blades.
    let n = (5 + (v % 4) as i32) * dd();
    for i in 0..n {
        let a = jitter * 37.0 + i as f32 * 2.7;
        let r = 0.55 + 0.35 * ((a * 1.7).sin() * 0.5 + 0.5);
        let dx = ((a.cos() * 12.0 * r) as i32).clamp(-12, 12);
        let dy = ((a.sin() * 6.0 * r) as i32).clamp(-6, 6);
        let c = look.flowers[(i as usize + v as usize) % look.flowers.len()];
        fb.put(cx + dx, cy + dy, c);
        if i % 2 == 0 {
            fb.put(cx + dx, cy + dy - 1, palette::shade(c, 1.1));
            fb.put(cx + dx, cy + dy + 1, look.grass[1]);
        }
    }
}

/// Draw one tree of `species` standing at `(cx, cy)` (its ground point), for
/// the species sheets and the demos. Same art as the terrain uses.
pub fn draw_tree_sprite(
    fb: &mut Framebuffer,
    cx: i32,
    cy: i32,
    species: TreeSpecies,
    size: u8,
    variant: u8,
    jitter: f32,
    season: &SeasonLook,
) {
    let look = crate::biome::look(map::Biome::Temperate);
    draw_tree_sprite_in(fb, cx, cy, species, size, variant, jitter, season, look);
}

/// The same tree, in a chosen land's colours (D66: the species sheets and the
/// deliverable shots need a desert oak to be an olive, not a meadow green).
pub fn draw_tree_sprite_in(
    fb: &mut Framebuffer,
    cx: i32,
    cy: i32,
    species: TreeSpecies,
    size: u8,
    variant: u8,
    jitter: f32,
    season: &SeasonLook,
    look: &Ground,
) {
    if crate::worldscale::is_real() && is_exotic(species) {
        scaled_via_scratch(fb, cx, cy, |s, x, y| {
            let _g = crate::worldscale::suspend();
            draw_tree_sprite_in(s, x, y, species, size, variant, jitter, season, look);
        });
        return;
    }
    if species == TreeSpecies::Cactus {
        draw_cactus(fb, cx, cy, size, variant, jitter, look);
    } else if species == TreeSpecies::Joshua {
        draw_joshua(fb, cx, cy, size, variant, jitter, look);
    } else if species == TreeSpecies::FanPalm {
        draw_fan_palm(fb, cx, cy, size, variant, jitter, look);
    } else if species == TreeSpecies::Flamboyant {
        draw_flowering(fb, cx, cy, size, variant, jitter, look);
    } else if species == TreeSpecies::Mangrove {
        draw_mangrove(fb, cx, cy, size, variant, jitter, look);
    } else if species == TreeSpecies::Acacia {
        draw_acacia(fb, cx, cy, size, variant, jitter, look);
    } else if species == TreeSpecies::Baobab {
        draw_baobab(fb, cx, cy, size, variant, jitter, look);
    } else if species == TreeSpecies::BaldCypress {
        draw_bald_cypress(fb, cx, cy, size, variant, jitter, look);
    } else if species == TreeSpecies::Olive {
        draw_olive(fb, cx, cy, size, variant, jitter, look);
    } else if species.is_park_accent() {
        draw_park_tree(fb, cx, cy, size, species, variant, jitter, season, 0.0, look);
    } else if species.kind() == TreeKind::Conifer {
        draw_conifer(fb, cx, cy, size, variant, jitter, season, species, 0.0, false, false, look);
    } else {
        draw_broadleaf_season(fb, cx, cy, size, variant, jitter, season, species, 0.0, false, false, look);
    }
}

/// The species whose art has no real-scale parameters yet (see
/// `draw_tree_sprite_in`).
fn is_exotic(sp: TreeSpecies) -> bool {
    matches!(
        sp,
        TreeSpecies::Cactus
            | TreeSpecies::Joshua
            | TreeSpecies::FanPalm
            | TreeSpecies::Flamboyant
            | TreeSpecies::Mangrove
            | TreeSpecies::Acacia
            | TreeSpecies::Baobab
            | TreeSpecies::BaldCypress
            | TreeSpecies::Olive
    ) || sp.is_park_accent()
}

/// Draw old-size art into a scratch and put it on `fb` grown by the tree scale.
fn scaled_via_scratch(fb: &mut Framebuffer, cx: i32, cy: i32, f: impl FnOnce(&mut Framebuffer, i32, i32)) {
    let tk = crate::worldscale::TREE_K;
    let (w, h) = (110usize, 120usize);
    let (scx, scy) = (55i32, 100i32);
    let mut s = Framebuffer::new(w, h);
    f(&mut s, scx, scy);
    let (ow, oh) = (((w as f32) * tk) as i32, ((h as f32) * tk) as i32);
    let (bx, by) = (cx - ((scx as f32) * tk) as i32, cy - ((scy as f32) * tk) as i32);
    for dy in 0..oh {
        let sy = ((dy as f32) / tk) as usize;
        if sy >= h {
            continue;
        }
        for dx in 0..ow {
            let sx = ((dx as f32) / tk) as usize;
            if sx >= w {
                continue;
            }
            let c = s.px()[sy * w + sx];
            if c != crate::palette::TRANSPARENT && (c >> 24) != 0 {
                fb.put(bx + dx, by + dy, c);
            }
        }
    }
}

/// Draw one prop sprite of any kind at `(cx, cy)`, its ground point: the same
/// art the static layer paints, for the sheets and for the B74 pixel audit.
pub fn draw_prop_sprite(
    fb: &mut Framebuffer,
    cx: i32,
    cy: i32,
    prop: Prop,
    jitter: f32,
    season: &SeasonLook,
    look: &Ground,
) {
    match prop {
        Prop::None => {}
        Prop::Tree {
            species,
            size,
            variant,
        } => draw_tree_sprite_in(fb, cx, cy, species, size, variant, jitter, season, look),
        Prop::Bush(v) => draw_bush(fb, cx, cy, v, jitter, 0.0, look),
        Prop::Boulder(v) => draw_boulder(fb, cx, cy, v, jitter, look),
        Prop::Meadow(v) => draw_meadow(fb, cx, cy, v, jitter, 0.0, look),
        Prop::TallGrass(v) => draw_tall_grass(fb, cx, cy, v, jitter, 0.0, look),
        Prop::Reeds(v) => draw_reeds(fb, cx, cy, v, jitter, look),
        Prop::Log(v) => draw_log(fb, cx, cy, v, jitter, look),
        Prop::Stone(v) => draw_stones(fb, cx, cy, v, jitter, look),
        Prop::Sapling { species, variant } => draw_sapling(fb, cx, cy, species, variant, jitter, season, 0.0, look),
        Prop::Snag { species, variant } => draw_snag(fb, cx, cy, species, variant, jitter, 0.0, look),
        Prop::Rubble(v) => draw_rubble(fb, cx, cy, v, jitter, 0.0, look),
        Prop::Scrub(v) => draw_scrub(fb, cx, cy, v, jitter, season, 0.0, look),
        Prop::Burnt(v) => draw_burnt(fb, cx, cy, v, jitter, 0.0, look, None),
    }
}

/// How far the pixels a sprite actually painted reach either side of its anchor
/// column: `(left, right)` in pixels. B74 measures a crown by drawing it, so the
/// check cannot drift from the art.
pub fn prop_sprite_extent(fb: &Framebuffer, anchor_x: i32) -> (i32, i32) {
    let (mut l, mut r) = (0i32, 0i32);
    let px = fb.px();
    for y in 0..fb.h {
        for x in 0..fb.w {
            let c = px[y * fb.w + x];
            // Transparent is 0; anything with colour in it was painted.
            if c == 0 || c >> 24 == 0 {
                continue;
            }
            let d = x as i32 - anchor_x;
            l = l.max(-d);
            r = r.max(d);
        }
    }
    (l.max(0), r.max(0))
}

/// How far a prop can stick up above its tile, in pixels (item bounds need it).
pub fn prop_rise(t: &Tile) -> i32 {
    let r = prop_rise_old(t);
    // B109: trees stand 2.6x taller at the real scale; bushes and stones grow
    // a little (a bush is a metre or two).
    match t.prop {
        Prop::Tree { .. } => crate::worldscale::tk(r),
        Prop::Bush(_) | Prop::Boulder(_) | Prop::Reeds(_) | Prop::Rubble(_) => crate::worldscale::pick(r, r * 3 / 2),
        Prop::Snag { .. } => crate::worldscale::tk(r),
        Prop::Scrub(_) => crate::worldscale::pick(r, r * 3 / 2),
        _ => r,
    }
}

fn prop_rise_old(t: &Tile) -> i32 {
    match t.prop {
        Prop::Tree { size, species, .. } => match (species.kind(), size) {
            (TreeKind::Deciduous, 0) => 50,
            (TreeKind::Deciduous, _) => 68,
            // A park palm or cypress stands taller than a wood tree (D64).
            (TreeKind::Conifer, 0) => 52,
            (TreeKind::Conifer, _) => 68,
            // A saguaro or a Joshua tree: a column of arms, not a canopy (D66).
            (TreeKind::Succulent, 0) => 34,
            (TreeKind::Succulent, _) => 52,
        },
        Prop::Bush(_) => 12,
        // B251: a sapling is the old art's small tree (4-5 m in the product
        // view); a snag is a broken trunk; rubble a knee-high heap.
        Prop::Sapling { species, .. } => match species.kind() {
            TreeKind::Succulent => 34,
            _ => 52,
        },
        Prop::Snag { .. } => 66,
        // Rubble heaps rise with the storeys that fell (bits 4-5).
        Prop::Rubble(v) => 10 + 6 * ((v >> 4) & 3) as i32,
        Prop::Scrub(v) => 8 + 3 * ((v >> 2) & 3) as i32,
        Prop::Burnt(_) => 8,
        Prop::Boulder(_) => 12,
        Prop::Meadow(_) => 8,
        Prop::TallGrass(_) => 12,
        Prop::Reeds(_) => 18,
        Prop::Log(_) => 10,
        Prop::Stone(_) => 6,
        Prop::None => 0,
    }
}

#[cfg(test)]
mod litter_tests {
    use super::*;
    const TRANSPARENT: crate::palette::Color = 0;

    /// B76 r3: the lawn litter is a drift **inside** the tile, not a column.
    ///
    /// It used to take its x range from `p[2].x - p[0].x`, and a tile diamond's
    /// top and bottom corners share an x — so every mark in the tile landed on
    /// one vertical line and a whole autumn forest read as columns of dashes.
    #[test]
    fn lawn_litter_spreads_inside_its_tile() {
        let vp = map::world_for_viewport(400, 300);
        let mut m = map::TileMap::fill(vp.w, vp.h, map::Tile::flat(2), 5);
        // A tree beside the tile under test, so its lawn keeps a drift.
        let (tx, ty) = (vp.w / 2, vp.h / 2);
        let t = m.at(tx, ty);
        m.set(tx, ty, map::Tile { kind: map::Kind::Grass, ..t });
        let n = m.at(tx + 1, ty);
        m.set(
            tx + 1,
            ty,
            map::Tile {
                kind: map::Kind::Grass,
                prop: map::Prop::Tree { species: map::TreeSpecies::Oak, size: 1, variant: 3 },
                ..n
            },
        );
        let season = SeasonLook { litter: 1.0, ..SeasonLook::default() };
        // Put the tile in the middle of the frame.
        let cam = crate::iso::Camera::new(200 - (tx - ty) * 32, 150 - (tx + ty) * 16);
        let p = cam.corners(tx, ty, [0.0; 4]);
        let mut fb = Framebuffer::new(400, 300);
        fb.clear(TRANSPARENT);
        draw_litter(&mut fb, &m, tx, ty, &p, &season);

        // The buffer started empty and only this tile's litter was drawn, so
        // every mark is a leaf.
        let mut xs: Vec<i32> = Vec::new();
        let mut ys: Vec<i32> = Vec::new();
        for y in 0..300 {
            for x in 0..400 {
                if fb.px()[y * 400 + x] != TRANSPARENT {
                    xs.push(x as i32);
                    ys.push(y as i32);
                }
            }
        }
        let _ = &season;
        assert!(xs.len() >= 6, "the tile kept no litter at all ({} marks)", xs.len());
        let spread_x = xs.iter().max().unwrap() - xs.iter().min().unwrap();
        let spread_y = ys.iter().max().unwrap() - ys.iter().min().unwrap();
        assert!(
            spread_x >= 20,
            "one tile's litter spans {spread_x} px across (a column, not a drift)"
        );
        assert!(spread_y >= 6, "one tile's litter is flat: {spread_y} px tall");
    }

    /// A lawn with no crown near it keeps no leaves: litter falls where trees are.
    #[test]
    fn open_lawn_keeps_no_leaves() {
        let vp = map::world_for_viewport(400, 300);
        let mut m = map::TileMap::fill(vp.w, vp.h, map::Tile::flat(2), 5);
        let (tx, ty) = (vp.w / 2, vp.h / 2);
        let season = SeasonLook { litter: 1.0, ..SeasonLook::default() };
        let cam = crate::iso::Camera::new(200 - (tx - ty) * 32, 150 - (tx + ty) * 16);
        let p = cam.corners(tx, ty, [0.0; 4]);
        let mut fb = Framebuffer::new(400, 300);
        fb.clear(TRANSPARENT);
        draw_litter(&mut fb, &m, tx, ty, &p, &season);
        let marks = (0..400 * 300)
            .filter(|&i| fb.px()[i] != TRANSPARENT)
            .count();
        assert_eq!(marks, 0, "a lawn with no tree near it kept {marks} leaf marks");
        // The map is untouched: this is only about what gets drawn.
        let _ = m.at(tx, ty);
    }
}

#[cfg(test)]
mod street_tests {
    use super::*;

    fn flat_map(w: i32, h: i32) -> TileMap {
        let mut m = map::generate_with(5, w, h, Some(map::Biome::Temperate)).expect("map");
        for y in 0..m.h {
            for x in 0..m.w {
                m.with_tile_mut(x, y, |t| {
                    t.kind = Kind::Grass;
                    t.corner = [4; 4];
                    t.prop = map::Prop::None;
                });
            }
        }
        m
    }

    /// B105 item 1: the prop pass must not leave the tile's own paint tagged as
    /// a canopy.
    ///
    /// `draw_tile` tags what it draws with [`crate::framebuffer::TAG_BUILT`] on a
    /// lane (a work surface keeps its colour instead of taking the land's haze)
    /// and with [`crate::framebuffer::TAG_PROP`] on a tree. The prop pass runs
    /// last and used to leave the buffer tagging *everything after it* as a
    /// prop — and what is drawn after the tile is the street's own paint: the
    /// highway's dashes and edge lines, the kerb line, the lamp. Tagged as a
    /// canopy, the lane's paint was allowed to rise above the land line and was
    /// never hazed, so the highway's markings floated over the far ridges into
    /// the sky even once the road surface itself was masked.
    #[test]
    fn a_tiles_own_paint_is_not_tagged_as_a_canopy() {
        let mut m = flat_map(21, 21);
        // A lane with a tree standing on it: the worst order (the prop last).
        m.with_tile_mut(10, 10, |t| {
            t.kind = Kind::Road;
            t.prop = map::Prop::Tree { species: map::TreeSpecies::Oak, size: 1, variant: 1 };
        });
        let cam = Camera::new(320, -180);
        let mut fb = Framebuffer::new(320, 240);
        let pair = crate::biome::Pair::default();
        draw_tile(
            &mut fb,
            &cam,
            &m,
            10,
            10,
            100,
            0.0,
            &WaterLook::default(),
            &WeatherLook::default(),
            &SeasonLook::default(),
            &crate::holiday::HolidayLook::default(),
            &Cleared::default(),
            &pair,
            &[],
            &[],
            &[],
            &DrivewayLayer::default(),
        );
        assert_eq!(
            fb.solid,
            crate::framebuffer::TAG_BUILT,
            "the tree left the buffer tagging the lane's paint as a canopy"
        );
    }

    /// B83: a street is a town street (pavement) only where the town stands.
    #[test]
    fn pavement_follows_the_plots() {
        let m = flat_map(21, 21);
        let mut plots = vec![0u16; (m.w * m.h) as usize];
        assert!(!built_up(&plots, &m, 10, 10));
        // A row of plots two tiles away, as a street with houses on it has.
        for x in 8..=12 {
            plots[(9 * m.w as i32 + x) as usize] = 7;
            plots[(11 * m.w as i32 + x) as usize] = 7;
        }
        assert!(built_up(&plots, &m, 10, 10));
        assert!(!plot_within(&plots, &m, 10, 15, 2));
        assert!(plot_within(&plots, &m, 10, 11, 2));
    }

    /// B83: a lane end with no drive draws a turning circle, so the street does
    /// not stop dead in the grass.
    #[test]
    fn a_cul_de_sac_gets_a_turning_circle() {
        let m = flat_map(21, 21);
        let cam = Camera::new(320, -180);
        let mut fb = Framebuffer::new(640, 280);
        draw_turnaround(&mut fb, &cam, &m, 10, 10, &WeatherLook::default());
        let n = fb.px().iter().filter(|&&p| p != palette::TRANSPARENT).count();
        assert!(n > 200, "the turning circle drew {n} pixels");
    }

    /// B173: a house lot with a driveway registers driveway tiles, dropped-kerb
    /// street cuts, and paints non-transparent driveway pixels on the ground.
    #[test]
    fn dropped_kerb_and_driveway_paint_pixels() {
        let mut m = flat_map(21, 21);
        for x in 8..14 {
            m.with_tile_mut(x, 11, |t| t.kind = Kind::Road);
        }
        let spec = map::driveways::DrivewaySpec {
            surface: map::driveways::Surface::Concrete,
            shelter: map::driveways::Shelter::Garage,
            two_car: false,
            side_hi: true,
            newer: true,
        };
        let obj = crate::city::CityObj {
            x: 10,
            y: 9,
            w: 2,
            h: 2,
            level: 4,
            kind: crate::city::ObjKind::House,
            storeys: 2,
            style: 2,
            stage: crate::city::Stage::Finished,
            seed: 42,
            front: 1,
            t: 0.0,
            kit: 0,
            wear: Default::default(),
            driveway: spec.encode(),
            arch: 0,
        };
        let layer = DrivewayLayer::build(&m, &[obj]);
        assert!(!layer.tiles.is_empty(), "no driveway tiles generated");
        assert!(!layer.kerbs.is_empty(), "no dropped-kerb cuts generated");
        let rect = map::driveways::drive_world_rect(10, 9, 2, 2, 1, spec).unwrap();
        let mid_x = 0.5 * (rect.0 + rect.2);
        let mid_y = 0.5 * (rect.1 + rect.3);
        assert!(layer.contains_point(mid_x, mid_y), "driveway centre ({mid_x},{mid_y}) not covered");
        assert!(!layer.contains_point(10.2, 9.2), "house lawn corner wrongly marked as driveway");

        let (tx, ty) = (mid_x.floor() as i32, mid_y.floor() as i32);
        let cam = Camera::new(220, -280);
        let mut fb = Framebuffer::new(640, 480);
        let pair = crate::biome::Pair::default();
        draw_tile(
            &mut fb,
            &cam,
            &m,
            tx,
            ty,
            200,
            0.0,
            &WaterLook::default(),
            &WeatherLook::default(),
            &SeasonLook::default(),
            &crate::holiday::HolidayLook::default(),
            &Cleared::default(),
            &pair,
            &[],
            &[],
            &[],
            &layer,
        );
        let painted = fb.px().iter().filter(|&&c| c != palette::TRANSPARENT).count();
        assert!(painted > 100, "driveway tile {tx},{ty} drew only {painted} pixels");
    }
}

#[cfg(test)]
mod water_depth_tests {
    use super::*;

    fn bake(depth: f32) -> WaterBake {
        let base = palette::rgb(0x1f, 0x9d, 0xc2);
        let shallow = palette::rgb(0x7f, 0xd2, 0xe2);
        WaterBake {
            depth: [depth; 4],
            band: [
                palette::mix(base, shallow, 0.9),
                palette::mix(base, shallow, 0.68),
                palette::mix(base, shallow, 0.3),
                base,
                palette::shade(base, 0.86),
            ],
            scale: 1.0,
            swell: 1.0,
            coast: None,
            still: false,
            flow: None,
            ice: None,
            murk: false,
        }
    }

    #[test]
    fn shallow_water_near_sand_is_lighter_than_open_water() {
        let mean = |d: f32| {
            let wb = bake(d);
            let mut sum = 0u64;
            for py in 0..64 {
                for px in 0..128 {
                    sum += palette::luma(water_px(&wb, px, py, 0.5, 0.5)) as u64;
                }
            }
            sum as f32 / (64.0 * 128.0)
        };
        let (near, open) = (mean(0.8), mean(9.0));
        assert!(near > open + 8.0, "shallows {near} vs open {open}");
    }
}

#[cfg(test)]
mod coast_tests {
    use super::*;

    fn world(land: impl Fn(i32, i32) -> bool) -> map::TileMap {
        let mut m = map::TileMap::fill(60, 60, map::Tile::flat(1), 5);
        for y in 0..60 {
            for x in 0..60 {
                let t = m.at(x, y);
                let kind = if land(x, y) { Kind::Sand } else { Kind::Water };
                m.set(x, y, map::Tile { kind, ..t });
            }
        }
        m
    }

    /// The signed coast distance at a world position in tile units.
    fn s_at(m: &map::TileMap, fx: f32, fy: f32) -> f32 {
        let (x, y) = (fx.floor() as i32, fy.floor() as i32);
        match coast_of(m, x, y) {
            Some((c, _)) => coast_raw(&c, fx - x as f32, fy - y as f32),
            None => {
                if m.at(x, y).is_water() {
                    -1.0
                } else {
                    1.0
                }
            }
        }
    }

    /// A coast that runs along a tile diagonal is a staircase of tile edges in
    /// the map: every step is half a tile off the straight line. The smooth
    /// coast stays within 0.3 tile of that line, so no stretch of the
    /// drawn shore follows the 2:1 tile stair.
    #[test]
    fn a_diagonal_coast_is_a_line_not_a_staircase() {
        let m = world(|x, y| x >= y);
        let mut worst = 0.0f32;
        for k in 15..45 {
            let c = 2.0 * k as f32 + 0.5;
            // Walk across the coast on the line x + y = c.
            let (mut lo, mut hi) = (k as f32 - 1.6, k as f32 + 1.6);
            // Land is x >= y: the large x side.
            assert!(s_at(&m, hi, c - hi) > 0.0 && s_at(&m, lo, c - lo) < 0.0);
            for _ in 0..24 {
                let mid = 0.5 * (lo + hi);
                if s_at(&m, mid, c - mid) > 0.0 {
                    hi = mid;
                } else {
                    lo = mid;
                }
            }
            let cross = 0.5 * (lo + hi);
            worst = worst.max((cross - c * 0.5).abs());
        }
        assert!(worst < 0.3, "the coast strays {worst:.2} tile from the straight diagonal");
    }

    /// A one-tile islet keeps some land in the middle of its tile.
    #[test]
    fn a_one_tile_islet_keeps_its_beach() {
        let m = world(|x, y| x == 30 && y == 30);
        assert!(s_at(&m, 30.5, 30.5) > 0.1);
        assert!(s_at(&m, 28.5, 30.5) < 0.0);
    }

    /// Land and water far from the coast have no coast field at all.
    #[test]
    fn open_sea_has_no_coast() {
        let m = world(|x, _| x >= 45);
        assert!(coast_of(&m, 10, 30).is_none());
        assert!(coast_of(&m, 50, 30).is_none());
        assert!(coast_of(&m, 44, 30).is_some());
    }
}

#[cfg(test)]
mod border_tests {
    use super::*;

    /// B138: two grounds meet along a line that wanders, not through each other.
    ///
    /// The apron used to paint the neighbour's material over a third of a tile
    /// in a 2-px salt-and-pepper hash (up to 85 % of the pixels near the shared
    /// edge, 5 % at its outer rim, with the hash's own grain as the only
    /// structure). On a hillside of grass against scree that is a grey-green
    /// speckle lying on the ground — the "stripes or smears in the ground beside
    /// the car parks" review saw exactly that. A border is a contour: the
    /// neighbour owns one side of it outright, and only the boundary pixel is
    /// broken up.
    #[test]
    fn a_ground_border_is_a_line_not_a_speckle() {
        let tile = 64;
        let colour = |_k: Kind| palette::rgb(0xF0, 0xF0, 0xF0);
        // Rock past the u = 1 edge of a grass tile (`nb[1]` pairs with
        // `1.0 - u`).
        let nb: [Option<Kind>; 4] = [None, Some(Kind::Rock), None, None];
        let (mut near, mut mid, mut far) = (0usize, 0usize, 0usize);
        let (mut n_near, mut n_mid, mut n_far) = (0usize, 0usize, 0usize);
        for py in 0..tile {
            for px in 0..tile {
                let u = (px as f32 + 0.5) / tile as f32;
                let v = (py as f32 + 0.5) / tile as f32;
                let hit = material_edge_px(&nb, u, v, px, py, &colour).is_some();
                let d = 1.0 - u;
                let (slot, n) = if d < 0.20 {
                    (&mut near, &mut n_near)
                } else if d < 0.35 {
                    (&mut mid, &mut n_mid)
                } else {
                    (&mut far, &mut n_far)
                };
                *n += 1;
                if hit {
                    *slot += 1;
                }
            }
        }
        let (sh_near, sh_mid, sh_far) = (
            near as f32 / n_near as f32,
            mid as f32 / n_mid as f32,
            far as f32 / n_far as f32,
        );
        assert!(sh_near > 0.5, "the border must still blend into its neighbour: {sh_near:.2}");
        assert!(
            sh_far < 0.02,
            "the neighbouring ground reaches {:.1} % of the far third of the tile: that is a \
             speckle field, not a border",
            sh_far * 100.0
        );
        assert!(
            sh_mid < 0.55,
            "the border band is {:.0} % of the middle third — too wide to read as a contour",
            sh_mid * 100.0
        );
    }
}

/// B153a: the weather's materials on the ground and on the roofs.
#[cfg(test)]
mod b153a_tests {
    use super::*;

    fn road() -> Tile {
        map::Tile::new(1, Kind::Road)
    }
    fn grass() -> Tile {
        map::Tile::new(1, Kind::Grass)
    }
    fn lum(c: Color) -> f32 {
        0.3 * palette::r(c) as f32 + 0.59 * palette::g(c) as f32 + 0.11 * palette::b(c) as f32
    }

    #[test]
    fn glaze_is_pale_and_blue_where_wet_is_dark() {
        let base = palette::rgb(0x50, 0x54, 0x5c);
        let wet = WeatherLook { wet: 1.0, ..Default::default() };
        let ice = WeatherLook { wet: 1.0, glaze: 1.0, ..Default::default() };
        let w = weatherise(base, &road(), &wet, 3, 4);
        let i = weatherise(base, &road(), &ice, 3, 4);
        assert!(lum(i) > lum(w) + 40.0, "ice {} vs wet {}", lum(i), lum(w));
        assert!(palette::b(i) > palette::r(i), "ice is blue-white: {i:08x}");
        // and a glazed lawn is glassy too, not left green
        let g = weatherise(palette::rgb(0x3c, 0x8a, 0x3a), &grass(), &ice, 5, 5);
        assert!(palette::b(g) as i32 > palette::r(g) as i32 + 8 && lum(g) > 150.0, "{g:08x}");
    }

    #[test]
    fn hail_whitens_the_gutters_and_slush_greys_the_road() {
        let base = palette::rgb(0x60, 0x60, 0x60);
        let hail = WeatherLook { hail_cover: 1.0, ..Default::default() };
        let side = map::Tile::new(1, Kind::Sidewalk);
        let c = weatherise(base, &side, &hail, 2, 2);
        assert!(lum(c) > 215.0, "hail on a pavement: {c:08x}");
        let slush = WeatherLook { slush: 1.0, ..Default::default() };
        let s = weatherise(palette::rgb(0x40, 0x44, 0x4c), &road(), &slush, 2, 2);
        assert!((palette::r(s) as i32 - palette::b(s) as i32).abs() < 14, "slush is grey: {s:08x}");
        let snow = WeatherLook { snow_cover: 1.0, ..Default::default() };
        let n = weatherise(palette::rgb(0x40, 0x44, 0x4c), &grass(), &snow, 2, 2);
        assert!(lum(n) > lum(s), "snow is whiter than slush");
    }

    /// B207 r3: a lawn under a deep pack on a mild day stays whiter than the
    /// same lawn under a thin, slushy cover (the mush is on thin snow).
    #[test]
    fn a_deep_pack_thawing_keeps_a_whiter_lawn_than_a_thin_one() {
        let lum = |c: Color| palette::r(c) as u32 * 3 + palette::g(c) as u32 * 6 + palette::b(c) as u32;
        let grass_c = palette::rgb(0x50, 0x80, 0x40);
        let deep = WeatherLook { snow_cover: 0.95, depth_cm: 7.3, slush: 1.0, ..Default::default() };
        let thin = WeatherLook { snow_cover: 0.95, depth_cm: 1.5, slush: 1.0, ..Default::default() };
        let d = weatherise(grass_c, &grass(), &deep, 2, 2);
        let t = weatherise(grass_c, &grass(), &thin, 2, 2);
        assert!(lum(d) > lum(t) + 60, "deep thaw lawn {d:08x} should be whiter than thin slush {t:08x}");
        // A look that does not know its depth keeps the B153a tone.
        let unknown = WeatherLook { snow_cover: 0.95, depth_cm: 0.0, slush: 1.0, ..Default::default() };
        assert_eq!(weatherise(grass_c, &grass(), &unknown, 2, 2), t);
    }

    #[test]
    fn roofs_and_trees_carry_ice_rime_and_slush_not_only_snow() {
        let clear = WeatherLook::default();
        assert_eq!(clear.roof_cover(), 0.0);
        let glaze = WeatherLook { glaze: 0.8, ..Default::default() };
        assert!(glaze.roof_cover() > 0.6 && glaze.lying() == Lying::Ice);
        let rime = WeatherLook { rime: 1.0, ..Default::default() };
        assert!(rime.roof_cover() > 0.4 && rime.lying() == Lying::Rime);
        let snow = WeatherLook { snow_cover: 0.8, ..Default::default() };
        assert!(snow.lying() == Lying::Snow);
        let melting = WeatherLook { snow_cover: 0.5, slush: 0.8, ..Default::default() };
        assert!(melting.lying() == Lying::Slush);
        // B207: a deep pack thawing keeps its white surface.
        let deep = WeatherLook { snow_cover: 1.0, depth_cm: 7.0, slush: 1.0, ..Default::default() };
        assert!(deep.lying() == Lying::Snow);
        // The roof paint follows the tone: an iced roof is bluer than a snowy one.
        crate::snow::set_tone(Lying::Ice);
        let ice = crate::snow::snow_colour();
        crate::snow::set_tone(Lying::Snow);
        let white = crate::snow::snow_colour();
        crate::snow::set_tone(Lying::Snow);
        assert!(palette::b(ice) as i32 - palette::r(ice) as i32 > palette::b(white) as i32 - palette::r(white) as i32 + 8);
    }

    #[test]
    fn the_static_layer_rebuilds_when_ice_hail_or_slush_change() {
        let a = WeatherLook::default().buckets();
        for l in [
            WeatherLook { glaze: 0.6, ..Default::default() },
            WeatherLook { hail_cover: 0.6, ..Default::default() },
            WeatherLook { slush: 0.6, ..Default::default() },
            WeatherLook { rime: 0.6, ..Default::default() },
            WeatherLook { dew: 0.6, ..Default::default() },
        ] {
            assert_ne!(l.buckets(), a);
        }
    }

    /// D140: the drawn pack matches the inches. A lawn edge next to a road
    /// holds the snow at its own depth: the white band's height at the boundary
    /// is `depth_cm / 100 * 10.3` px (the person's own 10.3 px/m), within a
    /// pixel — a 3 in lawn edge is under a pixel, 12 in about 3, 24 in about 6.
    #[test]
    fn a_lawn_edge_stands_the_pack_at_its_own_depth() {
        for inches in [3.0f32, 6.0, 12.0, 24.0] {
            let cm = inches * 2.54;
            let mut m = map::generate_with(5, 17, 17, Some(map::Biome::Temperate)).expect("map");
            for y in 0..m.h {
                for x in 0..m.w {
                    m.with_tile_mut(x, y, |t| {
                        t.kind = Kind::Grass;
                        t.corner = [4; 4];
                        t.prop = map::Prop::None;
                    });
                }
            }
            m.with_tile_mut(12, 12, |t| { t.kind = Kind::Road; });
            let wx = WeatherLook {
                depth_cm: cm,
                snow_cover: (cm / 8.0).min(1.0),
                temp_c: -3.0,
                cloud: 0.9,
                ..Default::default()
            };
            let cam = Camera::new(320, -180);
            // The road tile's back edge p[3]→p[0] is the shared line with the
            // lawn above it (drawn earlier): the bank climbs over the lawn.
            let p = cam.corners(12, 12, [4.0; 4]);
            let mx = ((p[3].0 + p[0].0) * 0.5).round() as i32;
            let my = ((p[3].1 + p[0].1) * 0.5).round() as i32;
            crate::snow::set_tone(Lying::Snow);
            let mut fb = Framebuffer::new(320, 240);
            draw_tile(
                &mut fb, &cam, &m, 12, 12, 200, 0.0,
                &WaterLook::default(), &wx, &SeasonLook::default(),
                &crate::holiday::HolidayLook::default(), &Cleared::default(),
                &crate::biome::Pair::default(),
                &[], &[], &[], &DrivewayLayer::default(),
            );
            // Walk up from the edge line and count whitened rows.
            let col = mx as usize;
            assert!(col > 0 && col < fb.w);
            let mut rows = 0;
            for k in 0..14i32 {
                let (x, y) = (col as i32, my - k);
                if x < 0 || y < 0 || x >= fb.w as i32 || y >= fb.h as i32 {
                    break;
                }
                let c = fb.px()[y as usize * fb.w as usize + x as usize];
                if c == 0 {
                    break;
                }
                let lit = palette::b(c) as i32;
                // The lawn in snow_cover 1.0 is itself near-white; the bank's
                // own top row (k = 0) is exactly the snow tone. Count rows the
                // band brightened beyond the lawn's wash: the top two rows.
                let lawn = palette::b(
                    fb.px()[(my + 2) as usize * fb.w as usize + x as usize],
                ) as i32;
                if lit >= lawn + 24 {
                    rows += 1;
                } else {
                    break;
                }
            }
            let want = wx.depth_px().round() as i32;
            // The band's own palette, per k, exactly as draw_snow_edges mixes
            // it: k = 0 is the snow tone on the edge line, the rows above are
            // shaded and take a little grit. Count the px that match it,
            // within a rounding hair.
            let snow = crate::snow::snow_colour();
            let grit = palette::rgb(0x8e, 0x92, 0x90);
            let near = |a: Color, b: Color| -> bool {
                (palette::r(a) as i32 - palette::r(b) as i32).abs() <= 2
                    && (palette::g(a) as i32 - palette::g(b) as i32).abs() <= 2
                    && (palette::b(a) as i32 - palette::b(b) as i32).abs() <= 2
            };
            let mut rows = 0;
            for k in 0..12i32 {
                let band = if k == 0 {
                    snow
                } else {
                    palette::mix(palette::shade(snow, 0.94), grit, 0.06 + 0.16 * k as f32 / want.max(1) as f32)
                };
                let (x, y) = (mx as i32, my - k);
                if x < 0 || y < 0 || x >= fb.w as i32 || y >= fb.h as i32 {
                    break;
                }
                if near(fb.px()[y as usize * fb.w as usize + x as usize], band) {
                    rows += 1;
                }
            }
            if std::env::var("SNOW_EDGE_DEBUG").is_ok() {
                eprintln!(
                    "inches {inches}: mx={mx} my={my} want {want} rows {rows}; px around: {:?}",
                    (-3..=4).map(|k| {
                        let y = (my + k).clamp(0, fb.h as i32 - 1) as usize;
                        format!("{y}:{:06x}", fb.px()[y * fb.w as usize + mx as usize] & 0xFFFFFF)
                    })
                    .collect::<Vec<_>>()
                );
            }
            assert!(
                (rows - want).abs() <= 1,
                "{inches} in ({cm:.0} cm) drew {rows}px, wanted {want}±1"
            );
        }
    }

    /// D140: a ploughed road banks the push-off at the kerb: the cleared lane
    /// draws a dirty-white fringe as tall as the heap against its kerb marker.
    #[test]
    fn a_ploughed_lane_banks_the_snow_at_the_kerb() {
        let cm = 12.0 * 2.54;
        let mut m = map::generate_with(5, 17, 17, Some(map::Biome::Temperate)).expect("map");
        for y in 0..m.h {
            for x in 0..m.w {
                m.with_tile_mut(x, y, |t| {
                    t.kind = Kind::Grass;
                    t.corner = [4; 4];
                    t.prop = map::Prop::None;
                });
            }
        }
        m.with_tile_mut(12, 12, |t| { t.kind = Kind::Road; });
        let mut cleared = Cleared::default();
        cleared.0.insert((12, 12), 2); // the lane, ploughed down
        cleared.0.insert((12, 11), 1); // its heap marker (the verge above it)
        let wx = WeatherLook {
            depth_cm: cm,
            snow_cover: 0.45,
            temp_c: -3.0,
            cloud: 0.9,
            ..Default::default()
        };
        let cam = Camera::new(320, -180);
        // The road's back edge p[0]→p[1] faces its heap marker above: the bank
        // stands down from that line, on the road side.
        let p = cam.corners(12, 12, [4.0; 4]);
        let mx = ((p[0].0 + p[1].0) * 0.5).round() as i32;
        let my = ((p[0].1 + p[1].1) * 0.5).round() as i32;
        crate::snow::set_tone(Lying::Snow);
        let mut fb = Framebuffer::new(512, 240);
        draw_tile(
            &mut fb, &cam, &m, 12, 12, 200, 0.0,
            &WaterLook::default(), &wx, &SeasonLook::default(),
            &crate::holiday::HolidayLook::default(), &cleared,
            &crate::biome::Pair::default(),
            &[], &[], &[], &DrivewayLayer::default(),
        );
        let col = mx as usize;
        assert!(col > 2 && col + 2 < fb.w);
        // The bank's own palette per k (as_lane draws it downwards, so k rows
        // go below the kerb line), matched with the same rounding hair.
        let snow = crate::snow::snow_colour();
        let near = |a: Color, b: Color| -> bool {
            (palette::r(a) as i32 - palette::r(b) as i32).abs() <= 2
                && (palette::g(a) as i32 - palette::g(b) as i32).abs() <= 2
                && (palette::b(a) as i32 - palette::b(b) as i32).abs() <= 2
        };
        let want = ((wx.depth_px() * 1.5).round() as i32).clamp(1, 10);
        let mut rows = 0;
        for k in 1..12i32 {
            let band = palette::mix(
                snow,
                palette::rgb(0x8e, 0x92, 0x90),
                (0.20 + 0.18 * k as f32 / want as f32 + 0.18 * wx.slush).min(0.55),
            );
            let (x, y) = (col as i32, my + k);
            if x <= 0 || y < 0 || x >= fb.w as i32 - 1 || y >= fb.h as i32 {
                break;
            }
            if near(fb.px()[y as usize * fb.w as usize + x as usize], band) {
                rows += 1;
            }
        }
        assert!(
            (rows - want).abs() <= 1,
            "a ploughed lane drew a {rows}px heap, wanted {want}±1"
        );
    }

    /// The un-ploughed state: no heap, no fringe (the road keeps its thin lay).
    #[test]
    fn an_unploughed_lane_draws_no_heap() {
        let cm = 12.0 * 2.54;
        let mut m = map::generate_with(5, 17, 17, Some(map::Biome::Temperate)).expect("map");
        for y in 0..m.h {
            for x in 0..m.w {
                m.with_tile_mut(x, y, |t| {
                    t.kind = Kind::Grass;
                    t.corner = [4; 4];
                    t.prop = map::Prop::None;
                });
            }
        }
        m.with_tile_mut(4, 4, |t| { t.kind = Kind::Road; });
        let wx = WeatherLook {
            depth_cm: cm,
            snow_cover: 0.45,
            temp_c: -3.0,
            cloud: 0.9,
            ..Default::default()
        };
        let cam = Camera::new(320, -180);
        let p = cam.corners(12, 12, [4.0; 4]);
        let mx = ((p[0].0 + p[1].0) * 0.5).round() as i32;
        let my = ((p[0].1 + p[1].1) * 0.5).round() as i32;
        let mut fb = Framebuffer::new(512, 240);
        crate::snow::set_tone(Lying::Snow);
        draw_tile(
            &mut fb, &cam, &m, 12, 12, 200, 0.0,
            &WaterLook::default(), &wx, &SeasonLook::default(),
            &crate::holiday::HolidayLook::default(), &Cleared::default(),
            &crate::biome::Pair::default(),
            &[], &[], &[], &DrivewayLayer::default(),
        );
        let col = mx as usize;
        // No plough, no heap: the rows below the kerb line do not take the
        // bank's own palette (they stay the lane's thin ploughed snow).
        let snow = crate::snow::snow_colour();
        let band = |t: f32| palette::mix(snow, palette::rgb(0x8e, 0x92, 0x90), t);
        let near = |a: Color, b: Color| -> bool {
            (palette::r(a) as i32 - palette::r(b) as i32).abs() <= 2
                && (palette::g(a) as i32 - palette::g(b) as i32).abs() <= 2
                && (palette::b(a) as i32 - palette::b(b) as i32).abs() <= 2
        };
        let mut rows = 0;
        for k in 1..6i32 {
            let y = my + k;
            if y < 0 || y >= fb.h as i32 || col == 0 {
                continue;
            }
            let c = fb.px()[y as usize * fb.w as usize + col];
            if near(c, band((0.20 + 0.18 * k as f32 / 10.0).min(0.55))) {
                rows += 1;
            }
        }
        assert!(rows == 0, "no plough, no heap: {rows}px of bank");
    }

    /// B153a round 3 (1): a natural ground boundary (Grass next to Meadow)
    /// under heavy snow must stay continuous snow with no green dither band.
    #[test]
    fn snow_cover_covers_material_border_without_green_speckle() {
        let mut m = map::generate_with(5, 17, 17, Some(map::Biome::Temperate)).expect("map");
        for y in 0..m.h {
            for x in 0..m.w {
                m.with_tile_mut(x, y, |t| {
                    t.kind = if x < 8 { Kind::Grass } else { Kind::Meadow };
                    t.corner = [4; 4];
                    t.prop = map::Prop::None;
                });
            }
        }
        let wx = WeatherLook {
            snow_cover: 1.0,
            depth_cm: 20.0,
            temp_c: -4.0,
            cloud: 0.9,
            ..Default::default()
        };
        let cam = Camera::new(320, -180);
        let mut fb = Framebuffer::new(640, 280);
        crate::snow::set_tone(Lying::Snow);
        for x in 6..=9 {
            draw_tile(
                &mut fb, &cam, &m, x, 8, 200, 0.0,
                &WaterLook::default(), &wx, &SeasonLook::default(),
                &crate::holiday::HolidayLook::default(), &Cleared::default(),
                &crate::biome::Pair::default(),
                &[], &[], &[], &DrivewayLayer::default(),
            );
        }
        let green = fb.px().iter().filter(|&&c| {
            c != 0 && palette::g(c) as i32 > palette::r(c) as i32 + 16
        }).count();
        assert_eq!(green, 0, "snow border leaked {green} green dither pixels");
    }

    /// B153a round 3 (2): a leafless tree gives no shelter disc in snow, and
    /// an evergreen under snow casts only a faint, thin ring (no green disc).
    #[test]
    fn bare_tree_gives_no_shelter_and_evergreen_ring_is_faint_in_snow() {
        let look = crate::biome::look(map::Biome::Temperate);
        let white = palette::rgb(0xf2, 0xf7, 0xfb);
        let mut bare_fb = Framebuffer::new(120, 80);
        bare_fb.px_mut().fill(white);
        let winter = SeasonLook { bareness: 1.0, ..Default::default() };
        sway_ground_shade(&mut bare_fb, 60, 40, TreeSpecies::Oak, 1, 0.5, &winter, 1.0, true, look);
        assert!(
            bare_fb.px().iter().all(|&c| c == white),
            "bare tree painted shelter on snow"
        );

        let mut ever_fb = Framebuffer::new(120, 80);
        ever_fb.px_mut().fill(white);
        crate::snow::set_tone(Lying::Snow);
        sway_ground_shade(&mut ever_fb, 60, 40, TreeSpecies::Spruce, 1, 0.5, &winter, 1.0, true, look);
        // Center under the trunk stays white (thin ring, not a filled disc),
        // and no pixel turns bright green.
        assert_eq!(ever_fb.px()[38 * 120 + 60], white, "evergreen center should stay snow, not a filled disc");
        let green = ever_fb.px().iter().filter(|&&c| {
            palette::g(c) as i32 > palette::r(c) as i32 + 8
        }).count();
        assert_eq!(green, 0, "evergreen ring leaked {green} green pixels");
        let ring = ever_fb.px().iter().filter(|&&c| c != white).count();
        assert!(ring > 10, "evergreen should leave a faint ring, got {ring} px");
    }

    /// B153a round 3 (3): Japanese maple follows the winter season (bare
    /// branches instead of unchanged red) and takes snow when still in leaf.
    #[test]
    fn japanese_maple_follows_season_and_takes_snow_when_leafy() {
        let look = crate::biome::look(map::Biome::Temperate);
        crate::snow::set_tone(Lying::Snow);

        let mut win_fb = Framebuffer::new(100, 100);
        let winter = SeasonLook { bareness: 1.0, ..Default::default() };
        draw_park_tree(&mut win_fb, 50, 90, 1, TreeSpecies::JapaneseMaple, 2, 0.5, &winter, 0.9, look);
        let red_winter = win_fb.px().iter().filter(|&&c| {
            c != 0 && palette::r(c) as i32 > palette::g(c) as i32 + 40
        }).count();
        assert_eq!(red_winter, 0, "Japanese maple kept {red_winter} red leaf pixels in winter");

        let mut aut_fb = Framebuffer::new(100, 100);
        let autumn = SeasonLook { bareness: 0.2, ..Default::default() };
        draw_park_tree(&mut aut_fb, 50, 90, 1, TreeSpecies::JapaneseMaple, 2, 0.5, &autumn, 0.95, look);
        let snowy = aut_fb.px().iter().filter(|&&c| {
            c != 0 && palette::r(c) > 200 && palette::g(c) > 200 && palette::b(c) > 200
        }).count();
        assert!(snowy > 15, "still-leafy maple should carry snow ({snowy} white px)");
    }

    /// B153a round 3 (4): unploughed roads take a grey slush/snow cover in
    /// heavy snow, visibly brighter than ploughed asphalt.
    #[test]
    fn unploughed_lane_takes_grey_slush_and_ploughed_clears() {
        let wx = WeatherLook {
            snow_cover: 1.0,
            depth_cm: 20.0,
            temp_c: -3.0,
            cloud: 0.9,
            ..Default::default()
        };
        let unploughed = weatherise(CARRIAGEWAY, &road(), &wx, 4, 4);
        let ploughed_wx = WeatherLook { snow_cover: wx.snow_cover * 0.08, ..wx };
        let ploughed = weatherise(CARRIAGEWAY, &road(), &ploughed_wx, 4, 4);
        assert!(
            lum(unploughed) > lum(ploughed) + 55.0,
            "unploughed ({:.1}) should be visibly snow/slush-covered vs ploughed ({:.1})",
            lum(unploughed),
            lum(ploughed)
        );
    }

    /// B153a round 3 (2b): bushes under heavy snow are snow-draped, not bright
    /// green discs.
    #[test]
    fn bush_under_heavy_snow_is_snow_draped() {
        let look = crate::biome::look(map::Biome::Temperate);
        crate::snow::set_tone(Lying::Snow);
        let mut fb = Framebuffer::new(60, 60);
        draw_bush(&mut fb, 30, 40, 1, 0.5, 1.0, look);
        let total = fb.px().iter().filter(|&&c| c != 0).count();
        let bright_green = fb.px().iter().filter(|&&c| {
            c != 0 && palette::g(c) as i32 > palette::r(c) as i32 + 20
        }).count();
        assert!(total > 20);
        assert!(bright_green == 0, "snowy bush leaked {bright_green} bright green pixels");
    }
}

/// B205 r2: the share of the sky a flat water surface reflects towards the iso
/// camera (Schlick, n = 1.33, seen 26.57° above the horizon: ~7 %).
#[inline]
pub(crate) fn water_fresnel() -> f32 {
    let cos_i = (crate::light::CAMERA_ELEVATION_DEG as f32).to_radians().sin();
    crate::light::schlick(cos_i, crate::light::N_WATER)
}

/// B309: low props scattered over a whole tile (blades, flowers, stones,
/// weeds), as opposed to things that stand on one foot (a tree, a lamp).
fn ground_cover(p: Prop) -> bool {
    matches!(p, Prop::Meadow(_) | Prop::TallGrass(_) | Prop::Reeds(_) | Prop::Stone(_) | Prop::Scrub(_) | Prop::Bush(_))
}


#[cfg(test)]
mod b309_tests {
    use super::*;

    #[test]
    fn only_scattered_cover_is_ground_cover() {
        assert!(ground_cover(Prop::TallGrass(0)));
        assert!(ground_cover(Prop::Meadow(1)));
        assert!(!ground_cover(Prop::Boulder(0)));
        assert!(!ground_cover(Prop::Log(0)));
    }
}

/// B302 item 3: snow on a deciduous crown. The gate forced a lying cover on
/// 2026-10-15 and every temperate, highlands, tundra and alpine sheet showed
/// full autumn crowns over a white lawn. Snow lies after the leaves are down,
/// so once the cover is real a broadleaf sheds its crown.
#[cfg(test)]
mod b302_snow_tests {
    use super::*;

    fn autumn() -> SeasonLook {
        SeasonLook { autumn: 0.85, litter: 0.6, ..SeasonLook::default() }
    }

    /// Autumn crown pixels: yellow-orange leaves (r well over g over b). The
    /// bar sits above the bare bark (the temperate trunk #7b5537 shaded
    /// 0.94-1.06 per variant reaches r 130), so only leaves count.
    fn autumn_px(fb: &Framebuffer) -> usize {
        (0..fb.w * fb.h)
            .filter(|&i| {
                let c = fb.px()[i];
                if palette::alpha(c) == 0 {
                    return false;
                }
                let (r, g, b) =
                    (palette::r(c) as i32, palette::g(c) as i32, palette::b(c) as i32);
                r > 140 && r > g + 18 && g > b + 10
            })
            .count()
    }

    fn draw(snow: f32) -> Framebuffer {
        let mut fb = Framebuffer::new(96, 64);
        fb.clear(0);
        let look = crate::biome::look(map::Biome::Temperate);
        for (i, sp) in [TreeSpecies::Oak, TreeSpecies::Maple, TreeSpecies::Birch]
            .into_iter()
            .enumerate()
        {
            draw_tree_dispatch(
                &mut fb,
                16 + i as i32 * 32,
                56,
                sp,
                0,
                (i + 1) as u8,
                0.4,
                &autumn(),
                snow,
                false,
                false,
                look,
            );
        }
        fb
    }

    #[test]
    fn lying_snow_drops_the_autumn_crown() {
        let dry = autumn_px(&draw(0.0));
        let snowy = autumn_px(&draw(1.0));
        assert!(dry > 60, "the autumn trees must show their leaves first: {dry} px");
        assert!(
            snowy * 6 < dry,
            "a snowed wood still holds {snowy} autumn px against {dry} without snow"
        );
    }

    #[test]
    fn a_thin_cover_leaves_a_few_crowns_and_a_deep_one_clears_them() {
        // A per-tree threshold: at a trace of snow most crowns stay, at a deep
        // cover every tree is bare.
        let thin = (0..8).filter(|&i| snow_sheds(0.22, i as f32 / 8.0)).count();
        let deep = (0..8).filter(|&i| snow_sheds(0.9, i as f32 / 8.0)).count();
        assert!(!snow_sheds(0.1, 0.5), "no snow, no shed leaves");
        assert!(thin < 4, "a trace of snow shed {thin} of 8 crowns");
        assert_eq!(deep, 8, "a deep cover left {} of 8 crowns", 8 - deep);
    }
}
