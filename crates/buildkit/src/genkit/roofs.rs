//! B73c: isometric roofs for the low-rise families.
//!
//! One painter per roof form, all built from the same four-corner slope
//! primitive: a quad whose top edge is higher on screen than its bottom edge,
//! painted through [`Quad::paint`] so the courses run parallel to the eave.
//! The forms are the ones a real street has — gable, cross gable, hip, gambrel,
//! mansard, saltbox, shed, half-hip, pyramid, flat — and the *covering*
//! ([`RoofMat`]) decides the texture: shingle courses, fine slate, ribbed tile,
//! standing-seam metal, straw, or a bare membrane.
//!
//! Eaves overhang by the design's `eaves` (the land's weather: deep in the
//! alpine and tropical lands, thin in the desert), so every roof throws a gutter
//! line over its wall — which is what makes a house read as a house at 1×.

use render::palette::{rgb, Color};

use super::{Design, RoofForm, RoofMat};
use crate::color::{self, pal, FACE_L, FACE_R, FACE_TOP};
use crate::geom::{self, box_faces, box_top, project, Quad};
use crate::parts;
use crate::types::{Light, Sprite};

const TILE_TINTS: [Color; 8] = [
    rgb(0xb8, 0x54, 0x38), // Tuscan terracotta
    rgb(0xc8, 0x64, 0x42), // bright Spanish clay
    rgb(0xc2, 0x7e, 0x44), // warm ochre tile
    rgb(0x9e, 0x42, 0x30), // burnt sienna rust
    rgb(0x3a, 0x6c, 0x6a), // glazed sea-teal tile
    rgb(0xb4, 0x60, 0x54), // Roman rose-clay
    rgb(0x46, 0x44, 0x48), // dark charcoal pantile
    rgb(0x5a, 0x68, 0x46), // glazed olive ceramic
];

const SLATE_TINTS: [Color; 8] = [
    rgb(0x4c, 0x5a, 0x6c), // classic blue-slate
    rgb(0x3a, 0x40, 0x4a), // deep charcoal slate
    rgb(0x5e, 0x4c, 0x58), // heather plum slate
    rgb(0x48, 0x5c, 0x54), // coastal moss slate
    rgb(0x66, 0x6e, 0x76), // silver-grey slate
    rgb(0x42, 0x52, 0x68), // Welsh cobalt slate
    rgb(0x4e, 0x4a, 0x46), // warm basalt slate
    rgb(0x58, 0x66, 0x5e), // sage slate
];

const METAL_TINTS: [Color; 10] = [
    rgb(0x58, 0x9a, 0x84), // verdigris copper patina
    rgb(0x66, 0xaa, 0x92), // bright mint copper
    rgb(0xa8, 0x64, 0x42), // fresh bright copper
    rgb(0x6e, 0x54, 0x42), // weathered bronze
    rgb(0x96, 0x3c, 0x38), // heritage barn red
    rgb(0x36, 0x62, 0x46), // forest pine seam
    rgb(0x3a, 0x5e, 0x88), // coastal cobalt seam
    rgb(0x8c, 0x96, 0x9e), // zinc-silver standing seam
    rgb(0x44, 0x4c, 0x56), // warm charcoal seam
    rgb(0xba, 0xb4, 0xa6), // cream enamel metal
];

const SHINGLE_TINTS: [Color; 8] = [
    rgb(0x7c, 0x5c, 0x42), // weathered cedar
    rgb(0x62, 0x48, 0x38), // warm walnut
    rgb(0x78, 0x76, 0x70), // driftwood grey
    rgb(0x44, 0x46, 0x4c), // charcoal architectural
    rgb(0x48, 0x58, 0x46), // forest moss shingle
    rgb(0x8a, 0x4e, 0x3a), // russet cedar shake
    rgb(0x4c, 0x58, 0x66), // slate-blue shingle
    rgb(0x96, 0x82, 0x66), // desert sand shake
];

const MEMBRANE_TINTS: [Color; 6] = [
    rgb(0x4a, 0x4e, 0x54), // dark EPDM tar
    pal::ROOF_GRAVEL,      // classic river gravel
    rgb(0xb0, 0xb6, 0xbc), // cool white elastomeric
    rgb(0x68, 0x76, 0x82), // blue-grey TPO
    rgb(0xb0, 0x9c, 0x7e), // sandstone ballast
    rgb(0x62, 0x66, 0x6c), // slate ballast
];

const THATCH_TINTS: [Color; 4] = [
    rgb(0x9a, 0x7c, 0x48), // golden straw
    rgb(0x82, 0x6a, 0x40), // weathered reed
    rgb(0xa8, 0x8a, 0x54), // bright rye thatch
    rgb(0x6c, 0x58, 0x38), // dark fen reed
];

/// The roof's base colour: material-appropriate architectural palettes keyed by `d.roof_tint`.
pub fn roof_colour(d: &Design) -> Color {
    let i = d.roof_tint as usize;
    match d.roof_mat {
        RoofMat::Tile => TILE_TINTS[i % TILE_TINTS.len()],
        RoofMat::Slate => SLATE_TINTS[i % SLATE_TINTS.len()],
        RoofMat::Metal => METAL_TINTS[i % METAL_TINTS.len()],
        RoofMat::Shingle => SHINGLE_TINTS[i % SHINGLE_TINTS.len()],
        RoofMat::Membrane => MEMBRANE_TINTS[i % MEMBRANE_TINTS.len()],
        RoofMat::Thatch => THATCH_TINTS[i % THATCH_TINTS.len()],
    }
}

/// B76 r3: which snow tag a slope of this roof takes. A roof's pitch is the
/// design's own number (a percentage of the roof's short side), so a steep
/// alpine gable keeps less than a shallow desert hip — no guessing from pixels.
pub fn slope_tag(d: &Design, rise: i32, x0: f32, y0: f32, x1: f32, y1: f32) -> u8 {
    let short = (x1 - x0).min(y1 - y0).max(0.2);
    let half_px = 0.5 * short * crate::geom::hw();
    let _ = d;
    render::snow::slope_tag(rise as f32, half_px)
}

/// Paint one slope. `top` is the higher edge on screen (the ridge or the far
/// eave), `bot` the lower one, in projected screen coordinates.
#[allow(clippy::too_many_arguments)]
fn slope(
    sprite: &mut Sprite,
    light: &Light,
    top: ((f32, f32), (f32, f32)),
    bot: ((f32, f32), (f32, f32)),
    z_top: i32,
    z_bot: i32,
    d: &Design,
    base: Color,
    shade: f32,
    side: f32,
    tag: u8,
) {
    // Keep the quad upright whatever order the caller's corners came in: a far
    // slope's eave is higher on screen than its ridge.
    let (a, b, (ta, ba)) = if (top.0 .1 + top.1 .1) <= (bot.0 .1 + bot.1 .1) {
        (top, bot, (top.0, top.1))
    } else {
        (bot, top, (top.0, top.1))
    };
    let (zt, zb) = if (top.0 .1 + top.1 .1) <= (bot.0 .1 + bot.1 .1) {
        (z_top, z_bot)
    } else {
        (z_bot, z_top)
    };
    let _ = (ta, ba);
    let q = Quad::new(a.0, a.1, b.1, b.0, zb, zt);
    let rows = q.rows().max(1);
    let col = color::surf(color::shade(base, shade), light, side);
    let dark = color::surf(color::shade(base, shade * 0.84), light, side);
    let hi = color::surf(color::shade(base, shade * 1.10), light, side);
    let age = d.age;
    sprite.on_surface(tag);
    q.paint(sprite, &mut |u, v, x, y| {
        let depth = (zt as f32 - (zt as f32 - zb as f32) * (v as f32 / rows as f32)) as u16;
        let c = match d.roof_mat {
            RoofMat::Shingle => {
                let course = v / 3;
                let stagger = (course + (u / 5)) % 2 == 0;
                if v % 3 == 0 {
                    dark
                } else if !stagger && v % 3 == 2 {
                    color::shade(col, 0.94)
                } else {
                    color::shade(col, color::jcell(x, y, 3, 0.05))
                }
            }
            RoofMat::Slate => {
                if v % 2 == 0 {
                    color::shade(col, 0.88)
                } else if (u + (v / 2) * 3) % 7 == 0 {
                    color::shade(col, 0.80)
                } else {
                    color::shade(col, color::jcell(x, y, 4, 0.04))
                }
            }
            RoofMat::Tile => {
                if v % 3 == 0 {
                    dark
                } else if u % 4 == 0 {
                    color::shade(col, 0.90)
                } else {
                    hi
                }
            }
            RoofMat::Metal => {
                if u % 5 == 0 {
                    color::shade(base, shade * 0.78)
                } else if u % 5 == 1 {
                    hi
                } else {
                    color::shade(col, color::jcell(x / 5, y, 6, 0.03))
                }
            }
            RoofMat::Thatch => {
                let straw = color::hash01(x / 2, y / 2);
                color::shade(col, 0.88 + 0.22 * straw)
            }
            RoofMat::Membrane => color::shade(col, color::jcell(x, y, 3, 0.05)),
        };
        Some((color::weather(c, x, y, age), depth))
    });
    // A gutter/edge line along the eave, so the roof's edge reads at 1x. Under
    // snow it is the edge the load hangs over, so it is tagged as a ledge.
    let e = color::surf(color::shade(base, shade * 0.66), light, side);
    sprite.on_surface(render::snow::LEDGE);
    geom::draw_line(
        sprite,
        b.0 .0.round() as i32,
        b.0 .1.round() as i32,
        b.1 .0.round() as i32,
        b.1 .1.round() as i32,
        e,
        zb as u16,
    );
    sprite.on_surface(render::snow::NONE);
}

/// Draw a roof over a volume. `z_eave` is the wall top; the roof reaches `rise`
/// pixels above it and overhangs the walls by the design's eaves.
#[allow(clippy::too_many_arguments)]
pub fn draw(
    d: &Design,
    light: &Light,
    sprite: &mut Sprite,
    ox: f32,
    oy: f32,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    z_eave: i32,
    rise: i32,
    wall: Color,
) {
    let e = (d.eaves.max(2) as f32) / 100.0;
    let (ax0, ay0, ax1, ay1) = (x0 - e, y0 - e, x1 + e, y1 + e);
    let base = roof_colour(d);
    let zr = z_eave + rise;
    // The roof the renderer's shadow pass sees (B71/D74): one pitched form.
    let form = match d.roof {
        RoofForm::Hip | RoofForm::Pyramid => 2,
        RoofForm::Mansard => 3,
        RoofForm::Flat => 0,
        _ => 1,
    };
    if form != 0 {
        sprite.roof = Some(render::scene::RoofInfo {
            x0,
            y0,
            x1,
            y1,
            eave: z_eave as f32,
            ridge: zr as f32,
            form,
        });
    }
    let p = |x: f32, y: f32, z: i32| project(x, y, z as f32, ox, oy);
    // A thatched covering is its own geometry (a deep, ragged hip), whatever
    // form the land's table picked.
    if matches!(d.roof_mat, RoofMat::Thatch) && !matches!(d.roof, RoofForm::Flat) {
        thatch(d, light, sprite, ox, oy, ax0, ay0, ax1, ay1, z_eave, rise, base);
        return;
    }
    // Ridge along the longer side (a short frontage gets a gable end to the
    // street, a long one a long ridge).
    let along_x = (x1 - x0) >= (y1 - y0);

    match d.roof {
        RoofForm::Flat => flat(d, light, sprite, ox, oy, x0, y0, x1, y1, z_eave, rise, base, wall),
        RoofForm::Gable | RoofForm::Saltbox | RoofForm::HalfHip | RoofForm::GableCross => {
            let form = if matches!(d.roof, RoofForm::GableCross) {
                RoofForm::Gable
            } else {
                d.roof
            };
            gable(d, light, sprite, ox, oy, ax0, ay0, ax1, ay1, z_eave, rise, base, wall, form, along_x);
            if matches!(d.roof, RoofForm::GableCross) {
                let cx0 = x0 + (x1 - x0) * 0.18;
                let cx1 = x1 - (x1 - x0) * 0.18;
                gable(d, light, sprite, ox, oy, cx0, y1 - (y1 - y0) * 0.55, cx1, y1 + e, z_eave, (rise as f32 * 0.92) as i32, base, wall, RoofForm::Gable, !along_x);
            } else if d.variant_id % 3 == 0 {
                roof_skylight(d, light, sprite, ox, oy, x0, y0, x1, y1, z_eave, rise, along_x);
            }
        }
        RoofForm::Hip => {
            hip(d, light, sprite, ox, oy, ax0, ay0, ax1, ay1, z_eave, rise, base, along_x);
            if d.variant_id % 4 == 0 {
                roof_skylight(d, light, sprite, ox, oy, x0, y0, x1, y1, z_eave, rise, along_x);
            }
        }
        RoofForm::Pyramid => pyramid(d, light, sprite, ox, oy, ax0, ay0, ax1, ay1, z_eave, rise, base),
        RoofForm::Gambrel => gambrel(d, light, sprite, ox, oy, ax0, ay0, ax1, ay1, z_eave, rise, base, along_x),
        RoofForm::Mansard => mansard(d, light, sprite, ox, oy, x0, y0, x1, y1, z_eave, rise, base, wall),
        RoofForm::Shed => shed(d, light, sprite, ox, oy, ax0, ay0, ax1, ay1, z_eave, rise, base, wall, along_x),
        RoofForm::AFrame => aframe(d, light, sprite, ox, oy, ax0, ay0, ax1, ay1, z_eave, rise, base, wall, along_x),
        RoofForm::Monitor => monitor(d, light, sprite, ox, oy, x0, y0, x1, y1, z_eave, rise, base, wall, along_x),
        RoofForm::Dome => dome(d, light, sprite, ox, oy, x0, y0, x1, y1, z_eave, rise, base, wall),
        RoofForm::Butterfly => butterfly(d, light, sprite, ox, oy, ax0, ay0, ax1, ay1, z_eave, rise, base, wall, along_x),
    }
    let _ = p;
}

/// Is (x, y) inside the convex quad `p` (screen space)?
fn in_convex_quad(p: [(f32, f32); 4], x: f32, y: f32) -> bool {
    let mut sign = 0.0f32;
    for i in 0..4 {
        let (ax, ay) = p[i];
        let (bx, by) = p[(i + 1) % 4];
        let c = (bx - ax) * (y - ay) - (by - ay) * (x - ax);
        if c.abs() < 1e-4 {
            continue;
        }
        if sign == 0.0 {
            sign = c.signum();
        } else if c.signum() != sign {
            return false;
        }
    }
    true
}

/// Distance from (x, y) to the segment (a, b), screen space.
fn seg_dist(a: (f32, f32), b: (f32, f32), x: f32, y: f32) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = dx * dx + dy * dy;
    let t = if len2 <= 1e-6 { 0.0 } else { (((x - a.0) * dx + (y - a.1) * dy) / len2).clamp(0.0, 1.0) };
    let (px, py) = (a.0 + dx * t, a.1 + dy * t);
    ((x - px).powi(2) + (y - py).powi(2)).sqrt()
}

/// Draw a flush glazed skylight on the visible slope of a pitched roof.
///
/// B240: drawn as a roofer would fit it — a dark curb a pixel wide all round,
/// glazed panes inside, one mullion across the narrow way, and a lit pane the
/// colour of a room seen through the roof. The old painter keyed its frame and
/// mullion to the quad's own `u`/`v` grid, and on a sloped, foreshortened quad
/// that grid is a handful of columns: the frame ate most of the glass, so at
/// product scale a skylight was an unreadable blue (day) or gold (night) blob
/// lying on the shingles.
#[allow(clippy::too_many_arguments)]
fn roof_skylight(
    d: &Design,
    light: &Light,
    sprite: &mut Sprite,
    ox: f32,
    oy: f32,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    z: i32,
    rise: i32,
    along_x: bool,
) {
    let p = |x: f32, y: f32, zz: i32| project(x, y, zz as f32, ox, oy);
    // A skylight is one sash a roofer can actually lift: about a quarter of the
    // slope's length and a fifth of its depth. Bigger than that and it stops
    // being a skylight and becomes a glass panel lying on the shingles.
    let sx0 = x0 + (x1 - x0) * 0.36;
    let sx1 = x0 + (x1 - x0) * 0.58;
    let sy0 = y0 + (y1 - y0) * 0.58;
    let sy1 = y0 + (y1 - y0) * 0.76;
    let (z_hi, z_lo) = (z + rise * 2 / 3 + 1, z + rise / 4 + 1);
    let (tl, tr, bl, br) = if along_x {
        (p(sx0, sy0, z_hi), p(sx1, sy0, z_hi), p(sx0, sy1, z_lo), p(sx1, sy1, z_lo))
    } else {
        let rx0 = x0 + (x1 - x0) * 0.58;
        let rx1 = x0 + (x1 - x0) * 0.76;
        let ry0 = y0 + (y1 - y0) * 0.36;
        let ry1 = y0 + (y1 - y0) * 0.58;
        (p(rx0, ry0, z_hi), p(rx0, ry1, z_hi), p(rx1, ry0, z_lo), p(rx1, ry1, z_lo))
    };
    let poly = [tl, tr, br, bl];
    let night = light.night.clamp(0.0, 1.0);
    // B240: a skylight is a room light seen through the roof: it shows only
    // once it is properly dark (the night skin), and only in half the houses.
    let lit = light.is_night && (color::hash_seed(d.seed, 0x9F1) % 2 == 0);
    let curb = color::surf(rgb(0x28, 0x2a, 0x2e), light, FACE_R);
    let curb_lit = color::surf(rgb(0x4e, 0x50, 0x54), light, FACE_R);
    // The pane: dark glass that mirrors a little sky by day. At night it must
    // not become a gold block on the roof (the owner, B240) — a lit one is the room's
    // warm tone seen through two panes, so it stays dark and only warms a little.
    let (pane_lo, pane_hi) = if light.is_night {
        let base = if lit {
            color::mix(rgb(0x1a, 0x1e, 0x26), color::WIN_WARM, 0.26 + 0.14 * night)
        } else {
            rgb(0x16, 0x1a, 0x22)
        };
        (color::surf(base, light, FACE_TOP), color::surf(color::shade(base, 1.25), light, FACE_TOP))
    } else {
        (color::surf(rgb(0x3c, 0x52, 0x68), light, FACE_TOP), color::surf(rgb(0x78, 0x9e, 0xc0), light, FACE_TOP))
    };
    // The mullion crosses the short way (a roofer fits a bar, not a half).
    let m_a = ((tl.0 + tr.0) * 0.5, (tl.1 + tr.1) * 0.5);
    let m_b = ((bl.0 + br.0) * 0.5, (bl.1 + br.1) * 0.5);
    let (n_a, n_b) = if seg_dist(m_a, m_b, tl.0, tl.1) < seg_dist(m_a, m_b, bl.0, bl.1) {
        (((tl.0 + bl.0) * 0.5, (tl.1 + bl.1) * 0.5), ((tr.0 + br.0) * 0.5, (tr.1 + br.1) * 0.5))
    } else {
        (m_a, m_b)
    };
    let (mut bx0, mut bx1, mut by0, mut by1) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
    for c in poly {
        bx0 = bx0.min(c.0);
        bx1 = bx1.max(c.0);
        by0 = by0.min(c.1);
        by1 = by1.max(c.1);
    }
    let (ix0, ix1) = (bx0.floor().max(0.0) as i32, bx1.ceil() as i32);
    let (iy0, iy1) = (by0.floor().max(0.0) as i32, by1.ceil() as i32);
    let (w, h) = ((ix1 - ix0 + 1).max(1) as usize, (iy1 - iy0 + 1).max(1) as usize);
    let mut inside = vec![false; w * h];
    for j in 0..h {
        for i in 0..w {
            inside[j * w + i] = in_convex_quad(poly, (ix0 + i as i32) as f32 + 0.5, (iy0 + j as i32) as f32 + 0.5);
        }
    }
    let has = |i: isize, j: isize| -> bool {
        i >= 0 && j >= 0 && (i as usize) < w && (j as usize) < h && inside[j as usize * w + i as usize]
    };
    let span = (by1 - by0).max(1.0);
    sprite.on_surface(render::snow::NONE);
    for j in 0..h {
        for i in 0..w {
            if !inside[j * w + i] {
                continue;
            }
            let (x, y) = ((ix0 + i as i32) as f32 + 0.5, (iy0 + j as i32) as f32 + 0.5);
            // Depth follows the slope: the ridge-side edge of the pane is higher.
            let f = ((y - by0) / span).clamp(0.0, 1.0);
            let zz = (z_hi as f32 - (z_hi - z_lo) as f32 * f).round() as u16 + 1;
            let edge = !has(i as isize - 1, j as isize)
                || !has(i as isize + 1, j as isize)
                || !has(i as isize, j as isize - 1)
                || !has(i as isize, j as isize + 1);
            let on_mullion = seg_dist(n_a, n_b, x, y) < 0.75;
            let c = if edge {
                // The curb catches the light along its ridge-side face.
                if !has(i as isize, j as isize - 1) {
                    curb_lit
                } else {
                    curb
                }
            } else if on_mullion {
                curb
            } else {
                // The glass reads as a sheet: paler toward the ridge edge.
                let k = 1.0 - f;
                color::mix(pane_lo, pane_hi, k)
            };
            sprite.set_pixel(x as i32, y as i32, c, zz);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn aframe(
    d: &Design,
    light: &Light,
    sprite: &mut Sprite,
    ox: f32,
    oy: f32,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    z: i32,
    rise: i32,
    base: Color,
    wall: Color,
    along_x: bool,
) {
    let p = |x: f32, y: f32, zz: i32| project(x, y, zz as f32, ox, oy);
    // Steep A-frame sweeps down over most of the lower wall; peak reaches z + rise.
    let z_drop = (z - (d.floor * 2 / 3)).max(4);
    let zr = z + rise;
    let st = render::snow::SLOPE_STEEP;
    if along_x {
        let my = (y0 + y1) * 0.5;
        gable_tri(sprite, light, p(x1, y0, z_drop), p(x1, y1, z_drop), p(x1, my, zr), wall, FACE_R, zr);
        gable_tri(sprite, light, p(x0, y0, z_drop), p(x0, y1, z_drop), p(x0, my, zr), wall, FACE_L, zr);
        slope(sprite, light, (p(x0, my, zr), p(x1, my, zr)), (p(x0, y0, z_drop), p(x1, y0, z_drop)), zr, z_drop, d, base, 1.0, FACE_TOP, st);
        slope(sprite, light, (p(x0, my, zr), p(x1, my, zr)), (p(x0, y1, z_drop), p(x1, y1, z_drop)), zr, z_drop, d, base, 1.0, FACE_R, st);
        ridge_cap(sprite, light, p(x0, my, zr), p(x1, my, zr), base, zr);
    } else {
        let mx = (x0 + x1) * 0.5;
        gable_tri(sprite, light, p(x0, y1, z_drop), p(x1, y1, z_drop), p(mx, y1, zr), wall, FACE_L, zr);
        gable_tri(sprite, light, p(x0, y0, z_drop), p(x1, y0, z_drop), p(mx, y0, zr), wall, FACE_R, zr);
        slope(sprite, light, (p(mx, y0, zr), p(mx, y1, zr)), (p(x0, y0, z_drop), p(x0, y1, z_drop)), zr, z_drop, d, base, 0.94, FACE_L, st);
        slope(sprite, light, (p(mx, y0, zr), p(mx, y1, zr)), (p(x1, y0, z_drop), p(x1, y1, z_drop)), zr, z_drop, d, base, 1.0, FACE_R, st);
        ridge_cap(sprite, light, p(mx, y0, zr), p(mx, y1, zr), base, zr);
    }
}

#[allow(clippy::too_many_arguments)]
fn monitor(
    d: &Design,
    light: &Light,
    sprite: &mut Sprite,
    ox: f32,
    oy: f32,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    z: i32,
    rise: i32,
    base: Color,
    wall: Color,
    along_x: bool,
) {
    let parapet = if render::worldscale::is_real() { 3 } else { 2 };
    flat(d, light, sprite, ox, oy, x0, y0, x1, y1, z, parapet, base, wall);
    // Tint the deck surface inside the parapet with the roof covering colour so the
    // clerestory sits flush on a unified roof plane rather than floating over a bright box.
    let deck = box_top(x0, y0, x1, y1, z, ox, oy);
    let deck_c = color::surf(color::shade(base, 0.88), light, FACE_TOP);
    sprite.on_surface(render::snow::FLAT);
    deck.paint(sprite, &mut |_u, _v, x, y| {
        Some((color::weather(color::shade(deck_c, color::jcell(x, y, 3, 0.04)), x, y, d.age), z as u16))
    });
    // Central raised clerestory monitor seated directly on the roof plane at z0 = z.
    let (mx0, mx1, my0, my1) = if along_x {
        (x0 + (x1 - x0) * 0.14, x1 - (x1 - x0) * 0.14, y0 + (y1 - y0) * 0.28, y1 - (y1 - y0) * 0.28)
    } else {
        (x0 + (x1 - x0) * 0.28, x1 - (x1 - x0) * 0.28, y0 + (y1 - y0) * 0.14, y1 - (y1 - y0) * 0.14)
    };
    let z0 = z;
    let clr_h = (rise * 5 / 10).clamp(if render::worldscale::is_real() { 6 } else { 3 }, if render::worldscale::is_real() { 11 } else { 6 });
    let z1 = z0 + clr_h;
    let (lf, rf) = box_faces(mx0, my0, mx1, my1, z0, z1, ox, oy);
    let night = light.night.clamp(0.0, 1.0);
    let clerestory = if night > 0.25 {
        parts::emissive(color::shade(color::WIN_WARM, 0.50 + 0.45 * night))
    } else {
        rgb(0x4a, 0x74, 0x94)
    };
    let mull = render::worldscale::hx(6);
    for (q, side) in [(lf, FACE_L), (rf, FACE_R)] {
        let frame = color::surf(color::shade(base, 0.92), light, side);
        let glass = if night > 0.25 { clerestory } else { color::surf(clerestory, light, side) };
        let rows = q.rows().max(1);
        q.paint(sprite, &mut |u, v, _x, _y| {
            let depth = (z1 as f32 - (z1 - z0) as f32 * (v as f32 / rows as f32)) as u16;
            let band = v > 0 && v < rows - 1 && (u % mull > if render::worldscale::is_real() { 1 } else { 0 });
            Some((if band { glass } else { frame }, depth.max(z0 as u16)))
        });
    }
    let cap_rise = (rise - clr_h).max(3);
    gable(d, light, sprite, ox, oy, mx0 - 0.04, my0 - 0.04, mx1 + 0.04, my1 + 0.04, z1, cap_rise, base, wall, RoofForm::Gable, along_x);
}

#[allow(clippy::too_many_arguments)]
fn dome(
    d: &Design,
    light: &Light,
    sprite: &mut Sprite,
    ox: f32,
    oy: f32,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    z: i32,
    rise: i32,
    base: Color,
    wall: Color,
) {
    flat(d, light, sprite, ox, oy, x0, y0, x1, y1, z, 3, base, wall);
    let cx = (x0 + x1) * 0.5;
    let cy = (y0 + y1) * 0.5;
    let rx = (x1 - x0) * 0.34;
    let ry = (y1 - y0) * 0.34;
    // Octagonal stone/clad drum under the dome tiers.
    let drum_h = (rise / 3).max(4);
    let (lf, rf) = box_faces(cx - rx, cy - ry, cx + rx, cy + ry, z + 3, z + 3 + drum_h, ox, oy);
    lf.fill(sprite, color::surf(color::shade(wall, 0.96), light, FACE_L));
    rf.fill(sprite, color::surf(color::shade(wall, 0.86), light, FACE_R));
    // Stepped pyramid rings approximating a ribbed dome, finished with a lantern finial.
    let tiers = 3;
    let mut tz = z + 3 + drum_h;
    let step_h = ((rise - drum_h - 3) / tiers).max(3);
    for t in 0..tiers {
        let s = 1.05 - (t as f32) * 0.28;
        let dx = rx * s;
        let dy = ry * s;
        let top_c = color::shade(base, 0.94 + t as f32 * 0.06);
        pyramid(d, light, sprite, ox, oy, cx - dx, cy - dy, cx + dx, cy + dy, tz, step_h + 1, top_c);
        tz += step_h;
    }
    let finial = color::surf(rgb(0xd8, 0xb2, 0x5c), light, FACE_TOP);
    let (fx, fy) = project(cx, cy, (tz + 2) as f32, ox, oy);
    let (tx, ty) = project(cx, cy, (tz + 7) as f32, ox, oy);
    geom::draw_line(sprite, fx.round() as i32, fy.round() as i32, tx.round() as i32, ty.round() as i32, finial, (tz + 7) as u16);
}

#[allow(clippy::too_many_arguments)]
fn butterfly(
    d: &Design,
    light: &Light,
    sprite: &mut Sprite,
    ox: f32,
    oy: f32,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    z: i32,
    rise: i32,
    base: Color,
    wall: Color,
    along_x: bool,
) {
    let p = |x: f32, y: f32, zz: i32| project(x, y, zz as f32, ox, oy);
    let zr = z + rise;
    let zv = z + 2;
    let st = slope_tag(d, rise, x0, y0, x1, y1);
    if along_x {
        let my = (y0 + y1) * 0.5;
        // Side gable-V wall fill under each wing.
        for (plane, side) in [(x1, FACE_R), (x0, FACE_L)] {
            sprite.on_surface(render::snow::NONE);
            geom::fill_polygon(sprite, &[p(plane, y0, z), p(plane, my, z), p(plane, y0, zr)], color::surf(wall, light, side), zr as u16);
            geom::fill_polygon(sprite, &[p(plane, my, z), p(plane, y1, z), p(plane, y1, zr)], color::surf(wall, light, side), zr as u16);
        }
        slope(sprite, light, (p(x0, y0, zr), p(x1, y0, zr)), (p(x0, my, zv), p(x1, my, zv)), zr, zv, d, base, 1.0, FACE_TOP, st);
        slope(sprite, light, (p(x0, y1, zr), p(x1, y1, zr)), (p(x0, my, zv), p(x1, my, zv)), zr, zv, d, base, 0.94, FACE_R, st);
        ridge_cap(sprite, light, p(x0, y0, zr), p(x1, y0, zr), base, zr);
        ridge_cap(sprite, light, p(x0, y1, zr), p(x1, y1, zr), base, zr);
    } else {
        let mx = (x0 + x1) * 0.5;
        for (plane, side) in [(y1, FACE_L), (y0, FACE_R)] {
            sprite.on_surface(render::snow::NONE);
            geom::fill_polygon(sprite, &[p(x0, plane, z), p(mx, plane, z), p(x0, plane, zr)], color::surf(wall, light, side), zr as u16);
            geom::fill_polygon(sprite, &[p(mx, plane, z), p(x1, plane, z), p(x1, plane, zr)], color::surf(wall, light, side), zr as u16);
        }
        slope(sprite, light, (p(x0, y0, zr), p(x0, y1, zr)), (p(mx, y0, zv), p(mx, y1, zv)), zr, zv, d, base, 0.96, FACE_L, st);
        slope(sprite, light, (p(x1, y0, zr), p(x1, y1, zr)), (p(mx, y0, zv), p(mx, y1, zv)), zr, zv, d, base, 1.0, FACE_R, st);
        ridge_cap(sprite, light, p(x0, y0, zr), p(x0, y1, zr), base, zr);
        ridge_cap(sprite, light, p(x1, y0, zr), p(x1, y1, zr), base, zr);
    }
}

#[allow(clippy::too_many_arguments)]
fn flat(
    d: &Design,
    light: &Light,
    sprite: &mut Sprite,
    ox: f32,
    oy: f32,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    z: i32,
    parapet: i32,
    base: Color,
    wall: Color,
) {
    let coping = if matches!(d.roof_mat, RoofMat::Membrane) {
        color::shade(wall, 1.02)
    } else {
        color::shade(base, 1.10)
    };
    parts::roof_flat(sprite, light, x0, y0, x1, y1, z, parapet.max(2), coping, ox, oy, d.age);
}

#[allow(clippy::too_many_arguments)]
fn gable(
    d: &Design,
    light: &Light,
    sprite: &mut Sprite,
    ox: f32,
    oy: f32,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    z: i32,
    rise: i32,
    base: Color,
    wall: Color,
    form: RoofForm,
    along_x: bool,
) {
    let p = |x: f32, y: f32, zz: i32| project(x, y, zz as f32, ox, oy);
    let zr = z + rise;
    let st = slope_tag(d, rise, x0, y0, x1, y1);
    if along_x {
        // Ridge along x. The saltbox pushes it towards the back.
        let my = match form {
            RoofForm::Saltbox => y0 + (y1 - y0) * 0.34,
            _ => (y0 + y1) / 2.0,
        };
        // The half-hip: the ridge stops short and the ends fall away.
        let (r0, r1) = if matches!(form, RoofForm::HalfHip) {
            (x0 + (x1 - x0) * 0.16, x1 - (x1 - x0) * 0.16)
        } else {
            (x0, x1)
        };
        // Gable-end walls first (the near end is the visible one).
        gable_tri(sprite, light, p(x1, y0, z), p(x1, y1, z), p(x1, my, zr), wall, FACE_R, zr);
        gable_tri(sprite, light, p(x0, y0, z), p(x0, y1, z), p(x0, my, zr), wall, FACE_L, zr);
        // The far (back) slope, then the near one over it.
        slope(sprite, light, (p(r0, my, zr), p(r1, my, zr)), (p(x0, y0, z), p(x1, y0, z)), zr, z, d, base, 1.0, FACE_TOP, st);
        slope(sprite, light, (p(r0, my, zr), p(r1, my, zr)), (p(x0, y1, z), p(x1, y1, z)), zr, z, d, base, 1.0, FACE_R, st);
        ridge_cap(sprite, light, p(r0, my, zr), p(r1, my, zr), base, zr);
    } else {
        let mx = match form {
            RoofForm::Saltbox => x0 + (x1 - x0) * 0.34,
            _ => (x0 + x1) / 2.0,
        };
        let (r0, r1) = if matches!(form, RoofForm::HalfHip) {
            (y0 + (y1 - y0) * 0.16, y1 - (y1 - y0) * 0.16)
        } else {
            (y0, y1)
        };
        gable_tri(sprite, light, p(x0, y1, z), p(x1, y1, z), p(mx, y1, zr), wall, FACE_L, zr);
        gable_tri(sprite, light, p(x0, y0, z), p(x1, y0, z), p(mx, y0, zr), wall, FACE_R, zr);
        // The far slope is the x0 side (up-screen on the left).
        slope(sprite, light, (p(mx, r0, zr), p(mx, r1, zr)), (p(x0, y0, z), p(x0, y1, z)), zr, z, d, base, 0.94, FACE_L, st);
        slope(sprite, light, (p(mx, r0, zr), p(mx, r1, zr)), (p(x1, y0, z), p(x1, y1, z)), zr, z, d, base, 1.0, FACE_R, st);
        ridge_cap(sprite, light, p(mx, r0, zr), p(mx, r1, zr), base, zr);
    }
}

/// The triangle of wall a gable leaves above the eave, drawn in the wall's own
/// cladding colour with subtle horizontal lap/course lines and an attic louver.
/// It is a wall, so no snow lies on it (B76 r3).
fn gable_tri(sprite: &mut Sprite, light: &Light, a: (f32, f32), b: (f32, f32), apex: (f32, f32), wall: Color, side: f32, zr: i32) {
    sprite.on_surface(render::snow::NONE);
    let base_c = color::surf(color::shade(wall, 0.96), light, side);
    let course_c = color::surf(color::shade(wall, 0.88), light, side);
    geom::fill_polygon(sprite, &[a, b, apex], base_c, zr as u16);
    // Subtle course ribs & small gable vent/rose for scale at 2x.
    let mid_y_bot = (a.1 + b.1) * 0.5;
    let height = (mid_y_bot - apex.1).abs();
    if height >= 6.0 {
        for step in 1..4 {
            let t = step as f32 / 4.0;
            let p0 = (apex.0 + (a.0 - apex.0) * t, apex.1 + (a.1 - apex.1) * t);
            let p1 = (apex.0 + (b.0 - apex.0) * t, apex.1 + (b.1 - apex.1) * t);
            geom::draw_line(sprite, p0.0.round() as i32, p0.1.round() as i32, p1.0.round() as i32, p1.1.round() as i32, course_c, zr as u16);
        }
        let vx = ((a.0 + b.0) * 0.5 + apex.0) * 0.5;
        let vy = ((a.1 + b.1) * 0.5 + apex.1) * 0.5;
        let vent = color::surf(color::shade(wall, 0.58), light, side);
        let (lx, ly) = (vx.round() as i32, vy.round() as i32);
        for dx in -1..=1 {
            geom::draw_line(sprite, lx + dx, ly - 2, lx + dx, ly + 1, vent, zr as u16);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn hip(
    d: &Design,
    light: &Light,
    sprite: &mut Sprite,
    ox: f32,
    oy: f32,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    z: i32,
    rise: i32,
    base: Color,
    along_x: bool,
) {
    let p = |x: f32, y: f32, zz: i32| project(x, y, zz as f32, ox, oy);
    let zr = z + rise;
    let st = slope_tag(d, rise, x0, y0, x1, y1);
    let (mx, my) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
    if along_x {
        let inset = ((y1 - y0) * 0.5).min((x1 - x0) * 0.4);
        let (r0, r1) = (x0 + inset, x1 - inset);
        // Far slope, then the near slope, then the two end triangles.
        slope(sprite, light, (p(r0, my, zr), p(r1, my, zr)), (p(x0, y0, z), p(x1, y0, z)), zr, z, d, base, 0.98, FACE_TOP, st);
        slope(sprite, light, (p(r0, my, zr), p(r1, my, zr)), (p(x0, y1, z), p(x1, y1, z)), zr, z, d, base, 1.0, FACE_R, st);
        slope(sprite, light, (p(r0, my, zr), p(r0, my, zr)), (p(x0, y0, z), p(x0, y1, z)), zr, z, d, base, 0.90, FACE_L, st);
        slope(sprite, light, (p(r1, my, zr), p(r1, my, zr)), (p(x1, y0, z), p(x1, y1, z)), zr, z, d, base, 0.96, FACE_R, st);
        ridge_cap(sprite, light, p(r0, my, zr), p(r1, my, zr), base, zr);
    } else {
        let inset = ((x1 - x0) * 0.5).min((y1 - y0) * 0.4);
        let (r0, r1) = (y0 + inset, y1 - inset);
        slope(sprite, light, (p(mx, r0, zr), p(mx, r1, zr)), (p(x0, y0, z), p(x0, y1, z)), zr, z, d, base, 0.98, FACE_L, st);
        slope(sprite, light, (p(mx, r0, zr), p(mx, r1, zr)), (p(x1, y0, z), p(x1, y1, z)), zr, z, d, base, 1.0, FACE_R, st);
        slope(sprite, light, (p(mx, r0, zr), p(mx, r0, zr)), (p(x0, y0, z), p(x1, y0, z)), zr, z, d, base, 0.94, FACE_TOP, st);
        slope(sprite, light, (p(mx, r1, zr), p(mx, r1, zr)), (p(x0, y1, z), p(x1, y1, z)), zr, z, d, base, 0.96, FACE_R, st);
        ridge_cap(sprite, light, p(mx, r0, zr), p(mx, r1, zr), base, zr);
    }
}

#[allow(clippy::too_many_arguments)]
fn pyramid(
    d: &Design,
    light: &Light,
    sprite: &mut Sprite,
    ox: f32,
    oy: f32,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    z: i32,
    rise: i32,
    base: Color,
) {
    let p = |x: f32, y: f32, zz: i32| project(x, y, zz as f32, ox, oy);
    let zr = z + rise;
    let st = slope_tag(d, rise, x0, y0, x1, y1);
    let (mx, my) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
    let apex = p(mx, my, zr);
    // Far slopes first, then the two near ones.
    slope(sprite, light, (apex, apex), (p(x0, y0, z), p(x1, y0, z)), zr, z, d, base, 0.98, FACE_TOP, st);
    slope(sprite, light, (apex, apex), (p(x0, y0, z), p(x0, y1, z)), zr, z, d, base, 0.92, FACE_L, st);
    slope(sprite, light, (apex, apex), (p(x1, y0, z), p(x1, y1, z)), zr, z, d, base, 1.0, FACE_R, st);
    slope(sprite, light, (apex, apex), (p(x0, y1, z), p(x1, y1, z)), zr, z, d, base, 0.96, FACE_R, st);
}

#[allow(clippy::too_many_arguments)]
fn gambrel(
    d: &Design,
    light: &Light,
    sprite: &mut Sprite,
    ox: f32,
    oy: f32,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    z: i32,
    rise: i32,
    base: Color,
    along_x: bool,
) {
    let p = |x: f32, y: f32, zz: i32| project(x, y, zz as f32, ox, oy);
    // Two pitches a side: a steep lower slope to the break, a shallow upper.
    let zb = z + (rise as f32 * 0.62) as i32;
    let zr = z + rise;
    let st = slope_tag(d, rise, x0, y0, x1, y1);
    if along_x {
        let my = (y0 + y1) / 2.0;
        let b0 = y0 + (my - y0) * 0.45;
        let b1 = y1 - (y1 - my) * 0.45;
        slope(sprite, light, (p(x0, b0, zb), p(x1, b0, zb)), (p(x0, y0, z), p(x1, y0, z)), zb, z, d, base, 1.0, FACE_TOP, st);
        slope(sprite, light, (p(x0, my, zr), p(x1, my, zr)), (p(x0, b0, zb), p(x1, b0, zb)), zr, zb, d, base, 1.0, FACE_TOP, st);
        slope(sprite, light, (p(x0, my, zr), p(x1, my, zr)), (p(x0, b1, zb), p(x1, b1, zb)), zr, zb, d, base, 0.94, FACE_R, st);
        slope(sprite, light, (p(x0, b1, zb), p(x1, b1, zb)), (p(x0, y1, z), p(x1, y1, z)), zb, z, d, base, 1.0, FACE_R, st);
        // The big gable ends: a pair of wall triangles each.
        for (plane, side) in [(x1, FACE_R), (x0, FACE_L)] {
            let tri = [
                if side == FACE_L { p(plane, y0, z) } else { p(plane, y0, z) },
                if side == FACE_L { p(plane, y1, z) } else { p(plane, y1, z) },
                if side == FACE_L { p(plane, (y0 + y1) / 2.0, zr) } else { p(plane, (y0 + y1) / 2.0, zr) },
            ];
            let _ = plane;
            sprite.on_surface(render::snow::NONE);
            geom::fill_polygon(sprite, &tri, color::surf(color::shade(base, 0.98), light, side), zr as u16);
        }
        ridge_cap(sprite, light, p(x0, my, zr), p(x1, my, zr), base, zr);
    } else {
        let mx = (x0 + x1) / 2.0;
        let b0 = x0 + (mx - x0) * 0.45;
        let b1 = x1 - (x1 - mx) * 0.45;
        slope(sprite, light, (p(b0, y0, zb), p(b0, y1, zb)), (p(x0, y0, z), p(x0, y1, z)), zb, z, d, base, 1.0, FACE_L, st);
        slope(sprite, light, (p(mx, y0, zr), p(mx, y1, zr)), (p(b0, y0, zb), p(b0, y1, zb)), zr, zb, d, base, 1.0, FACE_L, st);
        slope(sprite, light, (p(mx, y0, zr), p(mx, y1, zr)), (p(b1, y0, zb), p(b1, y1, zb)), zr, zb, d, base, 0.94, FACE_R, st);
        slope(sprite, light, (p(b1, y0, zb), p(b1, y1, zb)), (p(x1, y0, z), p(x1, y1, z)), zb, z, d, base, 1.0, FACE_R, st);
        for side in [FACE_L, FACE_R] {
            let plane = if side == FACE_L { y0 } else { y1 };
            let tri = [p(x0, plane, z), p(x1, plane, z), p((x0 + x1) / 2.0, plane, zr)];
            geom::fill_polygon(sprite, &tri, color::surf(color::shade(base, 0.98), light, side), zr as u16);
        }
        ridge_cap(sprite, light, p(mx, y0, zr), p(mx, y1, zr), base, zr);
    }
}

#[allow(clippy::too_many_arguments)]
fn mansard(
    d: &Design,
    light: &Light,
    sprite: &mut Sprite,
    ox: f32,
    oy: f32,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    z: i32,
    rise: i32,
    base: Color,
    wall: Color,
) {
    // The catalogue's own mansard geometry: steep faces, an inset deck and a
    // cresting line, so a Paris block reads at 1x.
    parts::roof_mansard(sprite, light, x0, y0, x1, y1, z, rise, base, ox, oy, d.age);
    // A dormer in the near slope, so the roof is lived-in (brief §2).
    let _ = (wall, light);
}

#[allow(clippy::too_many_arguments)]
fn shed(
    d: &Design,
    light: &Light,
    sprite: &mut Sprite,
    ox: f32,
    oy: f32,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    z: i32,
    rise: i32,
    base: Color,
    wall: Color,
    along_x: bool,
) {
    let p = |x: f32, y: f32, zz: i32| project(x, y, zz as f32, ox, oy);
    let zr = z + rise;
    let st = slope_tag(d, rise, x0, y0, x1, y1);
    if along_x {
        // Draw far end wall before the roof slope, then the slope, then near end wall.
        sprite.on_surface(render::snow::NONE);
        let far_tri = [p(x0, y0, z), p(x0, y1, z), p(x0, y0, zr)];
        geom::fill_polygon(sprite, &far_tri, color::surf(color::shade(wall, 0.96), light, FACE_L), zr as u16);
        // High at the back (y0), falling to the street.
        slope(sprite, light, (p(x0, y0, zr), p(x1, y0, zr)), (p(x0, y1, z), p(x1, y1, z)), zr, z, d, base, 1.0, FACE_TOP, st);
        // Near right gable end wall.
        sprite.on_surface(render::snow::NONE);
        let near_tri = [p(x1, y0, z), p(x1, y1, z), p(x1, y0, zr)];
        geom::fill_polygon(sprite, &near_tri, color::surf(color::shade(wall, 0.96), light, FACE_R), zr as u16);
    } else {
        sprite.on_surface(render::snow::NONE);
        let far_tri = [p(x0, y0, z), p(x1, y0, z), p(x0, y0, zr)];
        geom::fill_polygon(sprite, &far_tri, color::surf(color::shade(wall, 0.96), light, FACE_R), zr as u16);
        slope(sprite, light, (p(x0, y0, zr), p(x0, y1, zr)), (p(x1, y0, z), p(x1, y1, z)), zr, z, d, base, 1.0, FACE_L, st);
        // Near left gable end wall (y1 is front-left, FACE_L).
        sprite.on_surface(render::snow::NONE);
        let near_tri = [p(x0, y1, z), p(x1, y1, z), p(x0, y1, zr)];
        geom::fill_polygon(sprite, &near_tri, color::surf(color::shade(wall, 0.96), light, FACE_L), zr as u16);
    }
}

#[allow(clippy::too_many_arguments)]
fn thatch(
    d: &Design,
    light: &Light,
    sprite: &mut Sprite,
    ox: f32,
    oy: f32,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    z: i32,
    rise: i32,
    base: Color,
) {
    parts::roof_thatch(sprite, light, x0, y0, x1, y1, z, rise, base, ox, oy, d.age);
}

fn ridge_cap(sprite: &mut Sprite, light: &Light, a: (f32, f32), b: (f32, f32), base: Color, z: i32) {
    // B76 r3: the crest keeps its own line under snow, so a gable still reads.
    sprite.on_surface(render::snow::RIDGE);
    geom::draw_line(
        sprite,
        a.0.round() as i32,
        a.1.round() as i32,
        b.0.round() as i32,
        b.1.round() as i32,
        color::surf(color::shade(base, 1.14), light, FACE_TOP),
        z as u16,
    );
    sprite.on_surface(render::snow::NONE);
}

/// A dormer in a roof slope: a small gabled box with a window, sitting on the
/// eave and leaning up the slope.
#[allow(clippy::too_many_arguments)]
pub fn dormer(
    d: &Design,
    light: &Light,
    sprite: &mut Sprite,
    ox: f32,
    oy: f32,
    cx: f32,
    y_face: f32,
    z_eave: i32,
    h: i32,
    wall: Color,
) {
    let w = render::worldscale::pick(0.22, 0.24);
    let depth = render::worldscale::pick(0.16, 0.16);
    let y0 = y_face - depth;
    let base = roof_colour(d);
    let cheek = color::mix(wall, base, 0.38);
    let (lf, rf) = box_faces(cx - w / 2.0, y0, cx + w / 2.0, y_face, z_eave, z_eave + h, ox, oy);
    lf.fill(sprite, color::surf(color::shade(cheek, 0.96), light, FACE_L));
    rf.fill(sprite, color::surf(color::shade(cheek, 0.80), light, FACE_R));
    let wo = parts::WinOpts {
        w: render::worldscale::pick(4, 6),
        h: render::worldscale::pick(4, 7),
        frame: pal::TRIM_CREAM,
        sill: true,
        lintel: false,
        shutters: false,
        shutter_c: pal::SHUTTER_BLACK,
        seed: d.seed ^ 0x77,
        lit_p: 0.75,
    };
    parts::draw_window(&lf, sprite, light, 1, 1, wo, z_eave + h);
    // Its little roof: a gable whose ridge runs out of the slope.
    let p = |x: f32, y: f32, zz: i32| project(x, y, zz as f32, ox, oy);
    let apex_z = z_eave + h + (h / 2).max(render::worldscale::pick(3, 5));
    let top = color::surf(color::shade(base, 1.02), light, FACE_TOP);
    let shaded = color::surf(color::shade(base, 0.86), light, FACE_R);
    // B76 r3: a dormer's own little roof holds snow like any other slope.
    sprite.on_surface(render::snow::SLOPE_MEDIUM);
    geom::fill_polygon(sprite, &[p(cx - w / 2.0, y0, z_eave + h), p(cx - w / 2.0, y_face, z_eave + h), p(cx, y_face, apex_z)], top, apex_z as u16);
    geom::fill_polygon(sprite, &[p(cx, y_face, apex_z), p(cx + w / 2.0, y_face, z_eave + h), p(cx + w / 2.0, y0, z_eave + h)], shaded, apex_z as u16);
    sprite.on_surface(render::snow::NONE);
}

/// A chimney stack: brick or stone, with a cap and (at night) a plume.
#[allow(clippy::too_many_arguments)]
pub fn chimney(
    d: &Design,
    light: &Light,
    sprite: &mut Sprite,
    ox: f32,
    oy: f32,
    x: f32,
    y: f32,
    z: i32,
    h: i32,
    tall: bool,
    brick: Color,
) {
    let (w, dd) = if tall { (0.30, 0.30) } else { (0.20, 0.20) };
    let (lf, rf) = box_faces(x, y, x + w, y + dd, z, z + h, ox, oy);
    // B76 r3: a stack pokes out of the load dark, with snow only on its cap.
    sprite.on_surface(render::snow::EQUIP_SIDE);
    lf.fill(sprite, color::surf(brick, light, FACE_L));
    rf.fill(sprite, color::surf(color::shade(brick, 0.80), light, FACE_R));
    let cap = box_top(x - 0.02, y - 0.02, x + w + 0.02, y + dd + 0.02, z + h, ox, oy);
    sprite.on_surface(render::snow::EQUIP_TOP);
    cap.fill(sprite, color::surf(color::shade(brick, 0.72), light, FACE_TOP));
    sprite.on_surface(render::snow::NONE);
    if light.is_night {
        let (px, py) = project(x + w / 2.0, y + dd / 2.0, (z + h) as f32, ox, oy);
        parts::smoke_plume(sprite, light, px as i32, py as i32 - 1, (z + h) as u16);
    }
    let _ = d;
}
