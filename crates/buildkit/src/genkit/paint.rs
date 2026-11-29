//! B73b/B73c: facades, bases and the shared window painting.
//!
//! Every wall a design draws goes through [`paint`], which picks the facade
//! system's painter and paints the whole face: wall, windows, frames, mullions,
//! balconies, screens — and the evening, using the same lit-window rules as the
//! rest of the catalogue (`parts::draw_window`'s hash and `lit_p * night^2`
//! share, and `parts::paint_glass_curtain_tinted` for glass), so the window
//! lights stay B72/D78's business and a generated tower looks like the city.
//!
//! B73c reuses [`pane`], [`punch_grid`] and [`mats`] for its own families; the
//! facade systems themselves are material-driven and not tower-specific.

use render::palette::{Color, rgb};

use super::{Base, Design, Facade, Material};
use crate::color::{self, pal, FACE_TOP};
use crate::geom::Quad;
use crate::parts;
use crate::types::{Light, Sprite};

/// A material's palette: wall, trim, glass, metal and the mortar/panel tones the
/// facade systems need.
#[derive(Clone, Copy, Debug)]
pub struct Mats {
    pub wall: Color,
    pub trim: Color,
    pub glass: Color,
    pub glass_hi: Color,
    pub metal: Color,
    pub mortar: Color,
    pub panel: Color,
}

/// The palette of a material.
pub fn mats(m: Material) -> Mats {
    match m {
        Material::Limestone => Mats {
            wall: pal::STONE_LIMESTONE,
            trim: pal::TRIM_CREAM,
            glass: pal::GLASS_DARK,
            glass_hi: pal::GLASS_REFLECTIVE,
            metal: pal::METAL_STEEL_DARK,
            mortar: pal::STONE_GRANITE,
            panel: pal::CONCRETE_LIGHT,
        },
        Material::Sandstone => Mats {
            wall: rgb(0xd8, 0xc2, 0xa0),
            trim: pal::TRIM_CREAM,
            glass: pal::GLASS_BRONZE,
            glass_hi: rgb(0xa8, 0x92, 0x74),
            metal: pal::ROOF_COPPER_NEW,
            mortar: rgb(0xb8, 0xa2, 0x84),
            panel: pal::STUCCO_SAND,
        },
        Material::RedBrick => Mats {
            wall: pal::BRICK_RED,
            trim: pal::STONE_LIMESTONE,
            glass: pal::GLASS_DARK,
            glass_hi: pal::GLASS_REFLECTIVE,
            metal: pal::METAL_STEEL_DARK,
            mortar: pal::BRICK_MORTAR,
            panel: pal::STONE_GRANITE,
        },
        Material::BuffBrick => Mats {
            wall: pal::BRICK_BUFF,
            trim: pal::TRIM_CREAM,
            glass: pal::GLASS_DARK,
            glass_hi: pal::GLASS_REFLECTIVE,
            metal: pal::METAL_STEEL_DARK,
            mortar: pal::BRICK_LIGHT_MORTAR,
            panel: pal::STUCCO_OCHRE,
        },
        Material::Brownstone => Mats {
            wall: pal::STONE_BROWNSTONE,
            trim: pal::STONE_LIMESTONE,
            glass: pal::GLASS_DARK,
            glass_hi: pal::GLASS_REFLECTIVE,
            metal: pal::METAL_STEEL_DARK,
            mortar: rgb(0x5a, 0x3a, 0x30),
            panel: pal::STONE_GRANITE,
        },
        Material::Concrete => Mats {
            wall: pal::CONCRETE_GREY,
            trim: pal::CONCRETE_LIGHT,
            glass: pal::GLASS_DARK,
            glass_hi: pal::GLASS_REFLECTIVE,
            metal: pal::METAL_STEEL_DARK,
            mortar: pal::CONCRETE_GREY,
            panel: pal::CONCRETE_LIGHT,
        },
        Material::WhitePanel => Mats {
            wall: pal::METAL_WHITE,
            trim: pal::TRIM_WHITE,
            glass: pal::GLASS_BLUE_SKY,
            glass_hi: pal::GLASS_REFLECTIVE,
            metal: pal::METAL_STEEL_DARK,
            mortar: pal::CONCRETE_LIGHT,
            panel: pal::CONCRETE_LIGHT,
        },
        Material::SilverSteel => Mats {
            // Cool and metallic: at 1x a warm grey stone and a steel tower look
            // the same, and a downtown is mostly glass and steel.
            wall: rgb(0xa8, 0xb2, 0xc0),
            trim: rgb(0xe0, 0xe6, 0xee),
            glass: pal::GLASS_REFLECTIVE,
            glass_hi: rgb(0xd8, 0xe6, 0xf4),
            metal: rgb(0x4a, 0x52, 0x5e),
            mortar: rgb(0x8a, 0x94, 0xa2),
            panel: rgb(0xc0, 0xc8, 0xd2),
        },
        Material::Champagne => Mats {
            wall: pal::METAL_CHAMPAGNE,
            trim: rgb(0xe8, 0xdc, 0xc6),
            glass: pal::GLASS_BRONZE,
            glass_hi: rgb(0xb0, 0x9c, 0x80),
            metal: rgb(0x8a, 0x7c, 0x64),
            mortar: rgb(0xa8, 0x9c, 0x88),
            panel: pal::CONCRETE_LIGHT,
        },
        Material::Bronze => Mats {
            wall: pal::ROOF_COPPER_NEW,
            trim: rgb(0xd0, 0x9a, 0x70),
            glass: pal::GLASS_BRONZE,
            glass_hi: rgb(0xa8, 0x8e, 0x74),
            metal: rgb(0x6a, 0x4c, 0x38),
            mortar: rgb(0x8a, 0x5a, 0x3c),
            panel: pal::CONCRETE_LIGHT,
        },
        Material::BlackGranite => Mats {
            wall: pal::STONE_DARK_SLATE,
            trim: rgb(0x7a, 0x80, 0x8a),
            glass: pal::GLASS_DARK,
            glass_hi: pal::GLASS_REFLECTIVE,
            metal: pal::METAL_STEEL_DARK,
            mortar: rgb(0x3e, 0x42, 0x4a),
            panel: rgb(0x6a, 0x70, 0x78),
        },
        Material::Copper => Mats {
            wall: pal::ROOF_COPPER_PATINA,
            trim: pal::ROOF_COPPER_NEW,
            glass: rgb(0x5c, 0x9e, 0x94),
            glass_hi: rgb(0xa0, 0xd0, 0xc4),
            metal: rgb(0x8a, 0x62, 0x44),
            mortar: rgb(0x7a, 0x7a, 0x58),
            panel: pal::CONCRETE_LIGHT,
        },
        Material::GlassBlue => Mats {
            wall: rgb(0x74, 0xa0, 0xc8),
            trim: pal::METAL_WHITE,
            glass: pal::GLASS_BLUE_SKY,
            glass_hi: pal::GLASS_REFLECTIVE,
            metal: pal::METAL_STEEL_DARK,
            mortar: rgb(0x8a, 0xa8, 0xc4),
            panel: pal::METAL_WHITE,
        },
        Material::GlassGreen => Mats {
            wall: rgb(0x6c, 0xa8, 0x9c),
            trim: pal::METAL_WHITE,
            glass: rgb(0x5c, 0x96, 0x8c),
            glass_hi: rgb(0x9c, 0xd0, 0xc4),
            metal: pal::METAL_STEEL_DARK,
            mortar: rgb(0x84, 0xb0, 0xa6),
            panel: pal::METAL_WHITE,
        },
        Material::GlassBronze => Mats {
            wall: rgb(0x86, 0x74, 0x64),
            trim: rgb(0xd8, 0xc8, 0xb0),
            glass: pal::GLASS_BRONZE,
            glass_hi: rgb(0x94, 0x80, 0x6a),
            metal: rgb(0x5a, 0x4c, 0x40),
            mortar: rgb(0x9a, 0x88, 0x76),
            panel: pal::CONCRETE_LIGHT,
        },
        // B299b: terracotta baguette panels. The art bible's render row runs
        // lime white to terracotta; this is the fired-clay end of it, warm and
        // matte, so it never reads as another blue curtain wall.
        Material::Terracotta => Mats {
            wall: pal::ROOF_TERRACOTTA,
            trim: pal::TRIM_CREAM,
            glass: pal::GLASS_BRONZE,
            glass_hi: rgb(0xb8, 0x8c, 0x74),
            metal: pal::METAL_STEEL_DARK,
            mortar: pal::STUCCO_TERRACOTTA,
            panel: pal::STUCCO_SAND,
        },
        Material::GlassGrey => Mats {
            wall: rgb(0x74, 0x80, 0x8c),
            trim: pal::METAL_WHITE,
            glass: pal::GLASS_DARK,
            glass_hi: rgb(0x8c, 0x9c, 0xac),
            metal: pal::METAL_STEEL_DARK,
            mortar: rgb(0x8a, 0x92, 0x9c),
            panel: pal::CONCRETE_LIGHT,
        },
    }
}

#[inline]
fn depth_at(q: &Quad, v: i32) -> u16 {
    let rows = q.rows().max(1);
    (q.z_top as f32 + (q.z_base as f32 - q.z_top as f32) * (v as f32 / rows as f32)) as u16
}

/// A sign's own colour, from the lot seed: invented, never a brand (D75).
fn sign_color(seed: u64) -> Color {
    match seed % 6 {
        0 => rgb(0xc8, 0x3a, 0x3a),
        1 => rgb(0x2e, 0x6a, 0xb8),
        2 => rgb(0x2e, 0x8a, 0x5c),
        3 => rgb(0xb8, 0x7c, 0x24),
        4 => rgb(0x7a, 0x3c, 0xa8),
        _ => rgb(0x2e, 0x8a, 0x9a),
    }
}

/// One window in a wall, painted with the catalogue's own window-light rule:
/// the hash is `hash_seed(seed, u * 13 + v * 37)` and the lit share is
/// `lit_p * night^2`, exactly as `parts::draw_window` chooses it (B72/D78), so a
/// generated tower's lights come on with the rest of the city and never all at
/// once.
#[allow(clippy::too_many_arguments)]
pub fn pane(
    q: &Quad,
    sprite: &mut Sprite,
    light: &Light,
    u0: i32,
    v0: i32,
    w: i32,
    h: i32,
    frame: Color,
    m: Mats,
    lit_p: f32,
    seed: u64,
    side: f32,
) {
    if u0 < 1 || v0 < 1 || u0 + w + 1 > q.top_len() || v0 + h + 1 > q.rows() || w < 3 || h < 3 {
        return;
    }
    let night = light.night.clamp(0.0, 1.0);
    let lit = if night > 0.0 {
        let hash = color::hash_seed(seed, (u0 * 13 + v0 * 37) as u32);
        ((hash % 100) as f32) < lit_p * 100.0 * night * night
    } else {
        false
    };
    let glow = if lit {
        parts::emissive(color::win_glow(color::hash_seed(seed ^ 0x5A, (u0 * 7 + v0 * 3) as u32), night))
    } else {
        0
    };
    // The pane is glass whatever the wall is: on a bronze or a buff-brick wall a
    // pane painted in the material's own glass would vanish into it.
    let glass = if lit {
        0
    } else {
        color::mix(
            color::mix(m.glass, color::WIN_OFF_DAY, 0.55),
            color::WIN_OFF_NIGHT,
            night,
        )
    };
    let frame_c = color::surf(color::shade(frame, 0.88), light, side);
    let nq = q.sub_px(u0, v0, u0 + w, v0 + h, q.rows() as f32);
    let z = q.z_top;
    // B247: the glass inside the frame is a switchable pane, as
    // `parts::draw_window`'s is. The generated kit painted its windows without
    // recording them, so every brick or stone office, most towers and works and
    // half the flats had no pane the city could light, open or set on fire
    // (seed 7: 112 of 541 buildings had any).
    let mut pane_px: Vec<(i16, i16)> = Vec::new();
    let mut frame_px: Vec<(i16, i16)> = Vec::new();
    nq.paint(sprite, &mut |u, v, x, y| {
        let depth = (z - v0 - v).max(0) as u16;
        let border = u == 0 || u >= w - 1 || v == 0 || v >= h - 1;
        if border {
            frame_px.push((x as i16, y as i16));
            return Some((frame_c, depth));
        }
        pane_px.push((x as i16, y as i16));
        if lit {
            Some((glow, depth))
        } else {
            // A sliver of sky reflected in the pane, as the catalogue's own
            // windows have.
            let c = if (u + v) % 5 == 0 { m.glass_hi } else { glass };
            Some((color::surf(c, light, side), depth))
        }
    });
    // (Two shader steps to a pixel: keep each glass pixel once, and none the
    // frame also painted.)
    pane_px.sort_unstable();
    pane_px.dedup();
    frame_px.sort_unstable();
    pane_px.retain(|p| frame_px.binary_search(p).is_err());
    if !pane_px.is_empty() {
        let warm = (color::hash_seed(seed, u0 as u32) % 3) != 0;
        sprite.push_pane(pane_px, warm, false);
    }
}

/// B247: the glass a facade shader paints, grouped into panes (a window bay on
/// a floor), so the city can light, open and burn them like
/// `parts::draw_window`'s. Pixels the same pass also painted as frame (two
/// shader steps land on one pixel) are not glass.
#[derive(Default)]
struct GlassSink {
    groups: std::collections::BTreeMap<(i32, i32), Vec<(i16, i16)>>,
    other: Vec<(i16, i16)>,
}

impl GlassSink {
    fn glass(&mut self, key: (i32, i32), x: i32, y: i32) {
        self.groups.entry(key).or_default().push((x as i16, y as i16));
    }
    fn other(&mut self, x: i32, y: i32) {
        self.other.push((x as i16, y as i16));
    }
    fn push(mut self, sprite: &mut Sprite, seed: u64, sealed: bool) {
        self.other.sort_unstable();
        self.other.dedup();
        for ((a, b), mut px) in std::mem::take(&mut self.groups) {
            px.sort_unstable();
            px.dedup();
            px.retain(|p| self.other.binary_search(p).is_err());
            if !px.is_empty() {
                let warm = (color::hash_seed(seed, (a * 31 + b * 57) as u32) % 3) != 0;
                sprite.push_pane(px, warm, sealed);
            }
        }
    }
}

/// Punch a grid of windows through a wall that has already been painted.
#[allow(clippy::too_many_arguments)]
pub fn punch_grid(
    q: &Quad,
    sprite: &mut Sprite,
    light: &Light,
    m: Mats,
    seed: u64,
    win: (i32, i32),
    bay: i32,
    floor_h: i32,
    frame: Color,
    lit_p: f32,
    side: f32,
    sill: bool,
) {
    let rows = q.rows();
    let len = q.top_len();
    let mut v = 3;
    while v + win.1 + 2 < rows {
        let mut u = 2;
        while u + win.0 + 1 < len {
            pane(q, sprite, light, u, v, win.0, win.1, frame, m, lit_p, seed, side);
            if sill {
                let sq = q.sub_px(u - 1, v + win.1, u + win.0, v + win.1 + 1, rows as f32);
                sq.fill(sprite, color::surf(color::shade(frame, 1.08), light, FACE_TOP));
            }
            u += bay;
        }
        v += floor_h;
    }
}

/// Paint one whole face in the design's facade system.
pub fn paint(f: Facade, q: &Quad, sprite: &mut Sprite, light: &Light, d: &Design, salt: u32, side: f32) {
    // B76 r3: a facade is a wall: whatever surface was tagged before (a roof
    // plane, a terrace) does not carry on into it.
    sprite.on_surface(render::snow::NONE);
    let mut m = mats(d.material);
    // B73c: a painted wall wears the design's own colour over the material's.
    if d.wall != 0 {
        m.wall = d.wall as Color;
    }
    let seed = d.seed ^ (salt as u64).wrapping_mul(0x9E37_79B9);
    let rows = q.rows();
    let len = q.top_len();
    let floor_h = d.floor.max(3);
    // B109: at the real scale every structural size (a bay, a mullion, a
    // window) grows with the storey; textures (brick courses, ashlar) do not.
    let real = render::worldscale::is_real();
    let sx = |n: i32| render::worldscale::hx(n);
    let sy = |n: i32| render::worldscale::vy(n);
    match f {
        Facade::Curtain => {
            parts::paint_glass_curtain_tinted(q, sprite, light, floor_h, sx(6), side, seed, m.glass, m.glass_hi)
        }
        Facade::PunchedStone => {
            parts::paint_stone_ashlar(q, sprite, light, m.wall, side, d.age);
            punch_grid(q, sprite, light, m, seed, (sx(4), sy(6)), sx(9), floor_h.max(5), m.trim, 0.55, side, true);
        }
        Facade::BrickTrim => {
            parts::paint_brick(q, sprite, light, m.wall, m.mortar, side, d.age);
            // A stone belt course every fourth floor.
            let mut v = 0;
            while v + 2 < rows {
                if (v / floor_h.max(1)) % 4 == 3 {
                    let bq = q.sub_px(0, v, len, v + 2, rows as f32);
                    bq.fill(sprite, color::surf(m.trim, light, side));
                }
                v += floor_h;
            }
            punch_grid(q, sprite, light, m, seed, (sx(3), sy(5)), sx(7), floor_h.max(4), m.trim, 0.55, side, true);
        }
        Facade::StripWindows => {
            let night = light.night.clamp(0.0, 1.0);
            let mut g = GlassSink::default();
            q.paint(sprite, &mut |u, v, x, y| {
                let depth = depth_at(q, v);
                let spandrel = (v % floor_h) < sy(2).min(7);
                let mull = (u % sx(6)) == 0;
                if spandrel {
                    g.other(x, y);
                    return Some((color::surf(m.panel, light, side), depth));
                }
                if mull {
                    g.other(x, y);
                    return Some((color::surf(m.metal, light, side), depth));
                }
                let fl = v / floor_h;
                let px = u / sx(6);
                g.glass((px, fl), x, y);
                let hash = color::hash_seed(seed, (px * 31 + fl * 57) as u32);
                if ((hash % 100) as f32) < 36.0 * night {
                    return Some((parts::emissive(color::win_glow(hash, night)), depth));
                }
                let diag = (x * 2 - y) / 9;
                let c = if diag.rem_euclid(6) == 0 {
                    color::mix(m.glass, m.glass_hi, 0.35)
                } else {
                    m.glass
                };
                Some((color::surf(color::mix(c, color::WIN_OFF_NIGHT, night * night * 0.85), light, side), depth))
            });
            g.push(sprite, seed, true);
        }
        Facade::VerticalFins => {
            parts::paint_glass_curtain_tinted(q, sprite, light, floor_h, sx(8), side, seed, m.glass, m.glass_hi);
            let fin = color::surf(m.metal, light, side);
            let hi = color::surf(color::shade(m.metal, 1.35), light, side);
            q.paint(sprite, &mut |u, v, _x, _y| {
                let depth = depth_at(q, v);
                let pitch = sx(7);
                if u % pitch == 0 {
                    Some((hi, depth))
                } else if u % pitch == 1 || (real && u % pitch == 2) {
                    Some((fin, depth))
                } else {
                    None
                }
            });
        }
        Facade::Louvres => {
            parts::paint_glass_curtain_tinted(q, sprite, light, floor_h, sx(7), side, seed, m.glass, m.glass_hi);
            let lo = color::surf(m.metal, light, side);
            let hi = color::surf(color::shade(m.metal, 1.3), light, side);
            q.paint(sprite, &mut |_u, v, _x, _y| {
                let depth = depth_at(q, v);
                match v % if real { 5 } else { 3 } {
                    0 => Some((hi, depth)),
                    1 | 2 if real => Some((lo, depth)),
                    1 if !real => Some((lo, depth)),
                    _ => None,
                }
            });
        }
        Facade::Balconies => {
            parts::paint_stucco(q, sprite, light, m.wall, side, d.age);
            punch_grid(q, sprite, light, m, seed, (sx(3), sy(4)), sx(7), floor_h.max(4), m.metal, 0.65, side, false);
            // A balcony slab and rail under every floor's windows.
            let rail = color::surf(m.metal, light, side);
            let slab = color::surf(color::shade(m.panel, 0.9), light, FACE_TOP);
            q.paint(sprite, &mut |u, v, _x, _y| {
                let depth = depth_at(q, v);
                let band = v % floor_h;
                if real {
                    // A slab edge (0.3 m) and a 1 m rail of balusters under a
                    // handrail, in front of the glazing.
                    if band >= floor_h - 3 {
                        return Some((slab, depth));
                    }
                    if band == floor_h - 13 {
                        return Some((rail, depth));
                    }
                    if band > floor_h - 13 && band < floor_h - 3 && u % 4 == 0 {
                        return Some((rail, depth));
                    }
                    return None;
                }
                if band == floor_h - 3 {
                    return Some((slab, depth));
                }
                if band == floor_h - 2 {
                    return Some((rail, depth));
                }
                if band == floor_h - 1 && u % 2 == 0 {
                    return Some((rail, depth));
                }
                None
            });
        }
        Facade::Diagrid => {
            parts::paint_glass_curtain_tinted(q, sprite, light, floor_h, sx(6), side, seed, m.glass, m.glass_hi);
            let steel = color::surf(color::shade(m.metal, 1.65), light, side);
            let bright = color::surf(color::shade(m.metal, 1.95), light, side);
            let pattern = (d.variant_id as usize) % 6;
            let (p0, p1, p2, p3, p4, thick) = if real { (44, 40, 28, 34, 48, 2) } else { (14, 13, 9, 11, 16, 1) };
            let belt_h = floor_h * 3;
            q.paint(sprite, &mut |u, v, _x, _y| {
                let depth = depth_at(q, v);
                let hit = match pattern {
                    // Wide open diamond diagrid
                    0 => ((u + v) % p0) <= thick || ((u as i32 - v).rem_euclid(p0)) <= thick,
                    // Tight diamond + strong vertical mullions
                    1 => {
                        if u % p1 <= thick {
                            return Some((bright, depth));
                        }
                        ((u + v) % p2) <= thick || ((u as i32 - v).rem_euclid(p2)) <= thick
                    }
                    // Unidirectional leaning diagonal fins
                    2 => {
                        if u % p3 <= thick {
                            return Some((bright, depth));
                        }
                        ((u as i32 + v * 2).rem_euclid(p4)) <= thick
                    }
                    // Mirrored opposite-leaning chevron lattice
                    3 => {
                        let band = (u / p1) % 2 == 0;
                        if u % p1 <= thick {
                            return Some((bright, depth));
                        }
                        if band {
                            ((u + v) % p2) <= thick
                        } else {
                            ((u as i32 - v).rem_euclid(p2)) <= thick
                        }
                    }
                    // Belt trusses every 3 floors + steeply pitched diagrid
                    4 => {
                        if (v % belt_h) <= thick {
                            return Some((bright, depth));
                        }
                        ((u * 2 + v) % p0) <= thick || ((u as i32 * 2 - v).rem_euclid(p0)) <= thick
                    }
                    // Honeycomb-like alternating diamond nodes
                    _ => {
                        let row_cell = v / (p2 / 2).max(4);
                        if row_cell % 2 == 0 && (u % p1) <= thick {
                            return Some((bright, depth));
                        }
                        ((u + v) % p0) <= thick || ((u as i32 - v).rem_euclid(p0)) <= thick
                    }
                };
                if hit {
                    Some((steel, depth))
                } else {
                    None
                }
            });
        }
        Facade::Exoskeleton => {
            parts::paint_glass_curtain_tinted(q, sprite, light, floor_h, sx(6), side, seed, m.glass, m.glass_hi);
            let steel = color::surf(color::shade(m.metal, 1.6), light, side);
            let bright = color::surf(color::shade(m.metal, 1.90), light, side);
            let len2 = (len * 2).max(1) as f32;
            let variant = d.variant_id % 4;
            let thick = if real { 3 } else { 1 };
            q.paint(sprite, &mut |u, v, _x, _y| {
                let depth = depth_at(q, v);
                let pitch = match variant {
                    0 => sx(18),
                    1 => sx(14),
                    2 => sx(22),
                    _ => sx(16),
                };
                if u % pitch <= thick {
                    return Some((bright, depth));
                }
                match variant {
                    // Classic 3-floor X-bracing across the shaft
                    0 => {
                        let u_rel = u as f32 / len2;
                        let v_rel = (v % (floor_h * 3)) as f32 / (floor_h * 3) as f32;
                        if (u_rel - v_rel).abs() < 0.035 || (u_rel - (1.0 - v_rel)).abs() < 0.035 {
                            return Some((steel, depth));
                        }
                    }
                    // Per-bay K-bracing with strong belt chords
                    1 => {
                        let bh = (floor_h * 2).max(4);
                        if v % bh <= thick {
                            return Some((bright, depth));
                        }
                        let bu = (u % pitch) as f32 / pitch.max(1) as f32;
                        let bv = (v % bh) as f32 / bh as f32;
                        if (bu - bv).abs() < 0.09 || (bu - (1.0 - bv)).abs() < 0.09 {
                            return Some((steel, depth));
                        }
                    }
                    // Horizontal mega-truss rings every 4 floors + centre spine
                    2 => {
                        let bh = (floor_h * 4).max(6);
                        let bv = v % bh;
                        if bv <= thick || (bv >= floor_h - 1 && bv <= floor_h + 1) {
                            return Some((bright, depth));
                        }
                        let u_rel = (u % pitch) as f32 / pitch.max(1) as f32;
                        let v_rel = bv as f32 / bh as f32;
                        if (u_rel - (v_rel * 2.0 - 1.0).abs()).abs() < 0.11 {
                            return Some((steel, depth));
                        }
                    }
                    // Stepped Y-bracing every 2 floors
                    _ => {
                        let bh = (floor_h * 2).max(4);
                        if v % (floor_h * 4).max(8) <= thick {
                            return Some((bright, depth));
                        }
                        let bu = (u % pitch) as f32 / pitch.max(1) as f32;
                        let bv = (v % bh) as f32 / bh as f32;
                        if bv > 0.45 && ((bu - 0.5).abs() < 0.07) {
                            return Some((steel, depth));
                        }
                        if bv <= 0.45 && ((bu - bv).abs() < 0.10 || (bu - (1.0 - bv)).abs() < 0.10) {
                            return Some((steel, depth));
                        }
                    }
                }
                None
            });
        }
        Facade::Brutalist => {
            parts::paint_stucco(q, sprite, light, m.wall, side, d.age);
            let dark = color::surf(rgb(0x2a, 0x30, 0x38), light, side);
            let pier = color::surf(color::shade(m.wall, 1.14), light, side);
            let night = light.night.clamp(0.0, 1.0);
            let mut g = GlassSink::default();
            q.paint(sprite, &mut |u, v, x, y| {
                let depth = depth_at(q, v);
                let band = v % floor_h;
                let pitch = sx(10);
                let pierpos = u % pitch;
                if pierpos <= if real { 3 } else { 1 } {
                    g.other(x, y);
                    return Some((pier, depth));
                }
                // A deep reveal: the top of the opening is in shadow, the sill
                // catches the sky.
                if band == 1 || (real && band == 2) {
                    g.other(x, y);
                    return Some((dark, depth));
                }
                let (w0, w1) = if real { (3, floor_h - 8) } else { (2, 4) };
                if band >= w0 && band <= w1 {
                    let fl = v / floor_h;
                    g.glass((u / pitch, fl), x, y);
                    let hash = color::hash_seed(seed, (u / pitch * 29 + fl * 71) as u32);
                    if ((hash % 100) as f32) < 30.0 * night {
                        return Some((parts::emissive(color::win_glow(hash, night)), depth));
                    }
                    return Some((color::surf(color::mix(m.glass, color::WIN_OFF_NIGHT, night), light, side), depth));
                }
                g.other(x, y);
                Some((pier, depth))
            });
            g.push(sprite, seed, false);
        }
        Facade::Sawtooth => {
            parts::paint_stucco(q, sprite, light, m.wall, side, d.age);
            let night = light.night.clamp(0.0, 1.0);
            let spandrel = color::surf(m.panel, light, side);
            let mullion = color::surf(m.metal, light, side);
            let glass = color::surf(color::mix(m.glass, color::WIN_OFF_NIGHT, night * 0.9), light, side);
            let mut g = GlassSink::default();
            q.paint(sprite, &mut |u, v, x, y| {
                let depth = depth_at(q, v);
                let tp = sx(8);
                let tooth = u % tp;
                let lit_face = tooth < tp / 2;
                let band = v % floor_h;
                if band >= floor_h - sy(2).min(6) || band == 0 {
                    g.other(x, y);
                    return Some((spandrel, depth));
                }
                if tooth == 0 {
                    g.other(x, y);
                    return Some((mullion, depth));
                }
                if !lit_face && band < floor_h - sy(3).min(8) {
                    let fl = v / floor_h;
                    g.glass((u / tp, fl), x, y);
                    let hash = color::hash_seed(seed, (u / tp * 23 + fl * 47) as u32);
                    if ((hash % 100) as f32) < 30.0 * night {
                        return Some((parts::emissive(color::win_glow(hash, night)), depth));
                    }
                    return Some((glass, depth));
                }
                let c = if lit_face {
                    color::shade(m.panel, 1.02)
                } else {
                    color::shade(m.panel, 0.84)
                };
                g.other(x, y);
                Some((color::surf(c, light, side), depth))
            });
            g.push(sprite, seed, true);
        }
        Facade::Terracotta => {
            parts::paint_stucco(q, sprite, light, m.wall, side, d.age);
            let joint = color::surf(color::shade(m.mortar, 0.86), light, side);
            q.paint(sprite, &mut |u, v, _x, _y| {
                let depth = depth_at(q, v);
                // Baguette joints every 4 pixels and a floor band.
                if u % 4 == 0 || v % floor_h == 0 {
                    return Some((joint, depth));
                }
                None
            });
            // Small square windows between the baguettes. Their size is
            // `sx(2) x sy(3)` — 2x3 at the old art scale, which `pane` refuses
            // outright (`w < 3`), so this facade used to punch *no* window at
            // all and read as a blank slab (B230's night test caught it). The
            // product size is unchanged; only the old scale gets a real window.
            let (ww, wh) = (sx(2).max(4), sy(3).max(5));
            punch_grid(q, sprite, light, m, seed, (ww, wh), sx(8), floor_h.max(5), m.trim, 0.5, side, false);
        }
        Facade::Perforated => {
            parts::paint_stucco(q, sprite, light, color::shade(m.wall, 0.9), side, d.age);
            // The screen is the material's own metal lightened towards the wall,
            // so a silver tower does not read as a black slab behind a mesh.
            let screen = color::surf(color::mix(m.metal, m.wall, 0.45), light, side);
            let hl = color::surf(color::mix(m.metal, m.wall, 0.25), light, side);
            let night = light.night.clamp(0.0, 1.0);
            let mut g = GlassSink::default();
            q.paint(sprite, &mut |u, v, x, y| {
                let depth = depth_at(q, v);
                // A grid of perforations; behind them, the floor's light.
                if u % 3 == 1 && v % 3 == 1 {
                    let fl = v / floor_h;
                    // (a screen's holes on one floor, a few bays wide, are one
                    // room's light)
                    g.glass((u / 12, fl), x, y);
                    let hash = color::hash_seed(seed, (u / 3 * 17 + fl * 43) as u32);
                    if ((hash % 100) as f32) < 30.0 * night {
                        return Some((parts::emissive(color::win_glow(hash, night)), depth));
                    }
                    return Some((hl, depth));
                }
                g.other(x, y);
                Some((screen, depth))
            });
            g.push(sprite, seed, true);
        }
        Facade::Checker => {
            let night = light.night.clamp(0.0, 1.0);
            let panel_a = color::surf(color::mix(m.panel, m.wall, 0.45), light, side);
            let panel_b = color::surf(color::mix(m.wall, m.mortar, 0.40), light, side);
            let frame = color::surf(color::mix(m.metal, m.trim, 0.35), light, side);
            let glass = color::surf(color::mix(m.glass, color::WIN_OFF_NIGHT, night * 0.92), light, side);
            let mut g = GlassSink::default();
            q.paint(sprite, &mut |u, v, x, y| {
                let depth = depth_at(q, v);
                let cw = sx(6);
                let bu = u % cw;
                let bv = v % floor_h;
                if bu == 0 || bv == 0 {
                    g.other(x, y);
                    return Some((frame, depth));
                }
                let cell = (u / cw) + (v / floor_h);
                // Glazed window inside each structural bay, alternating spandrel tones.
                let pad_u = if real { 2 } else { 1 };
                let win_top = sy(1).max(2);
                let win_bot = (floor_h - sy(3)).max(win_top + 2);
                if bu >= pad_u && bu < cw - 1 && bv >= win_top && bv < win_bot {
                    let fl = v / floor_h;
                    g.glass((u / cw, fl), x, y);
                    let hash = color::hash_seed(seed, (u / cw * 19 + fl * 53) as u32);
                    if ((hash % 100) as f32) < 34.0 * night {
                        return Some((parts::emissive(color::win_glow(hash, night)), depth));
                    }
                    Some((glass, depth))
                } else if cell % 2 == 0 {
                    g.other(x, y);
                    Some((panel_a, depth))
                } else {
                    g.other(x, y);
                    Some((panel_b, depth))
                }
            });
            g.push(sprite, seed, true);
        }
    }
}

/// Paint a base band (from the pavement to the podium's top) in the design's
/// base kind. Called once per face, with the face's own side shading.
pub fn paint_base(
    base: Base,
    q: &Quad,
    sprite: &mut Sprite,
    light: &Light,
    d: &Design,
    salt: u32,
    side: f32,
) {
    let m = mats(d.material);
    let seed = d.seed ^ (salt as u64).wrapping_mul(0x517C_C1B7);
    let rows = q.rows();
    let len = q.top_len();
    let floor_h = d.floor.max(3);
    let night = light.night.clamp(0.0, 1.0);
    // B109: a base band is a real height (a fascia, a colonnade's entablature);
    // its details do not follow the storey's window pitch.
    let real = render::worldscale::is_real();
    let sx = |n: i32| render::worldscale::hx(n);
    let sy = |n: i32| render::worldscale::vy(n);
    let fascia_h = if real { 9 } else { floor_h };
    match base {
        Base::None => paint(d.facade, q, sprite, light, d, salt, side),
        Base::Colonnade => {
            parts::paint_stone_ashlar(q, sprite, light, m.wall, side, d.age);
            let col = color::surf(color::mix(m.trim, m.wall, 0.28), light, side);
            let shade = color::surf(color::shade(m.wall, 0.78), light, side);
            let recess_c = if night > 0.15 {
                color::mix(color::shade(m.wall, 0.56), color::WIN_WARM, (night * 0.45).min(0.40))
            } else {
                color::shade(m.wall, 0.54)
            };
            let recess = color::surf(recess_c, light, side);
            let plinth_h = sy(1).max(2);
            let lintel_h = sy(2).max(2);
            q.paint(sprite, &mut |u, v, _x, _y| {
                let depth = depth_at(q, v);
                // An entablature over the columns and solid stone plinth under them.
                if v < lintel_h || v >= rows - plinth_h {
                    return Some((col, depth));
                }
                let pitch = sx(7);
                let phase = u % pitch;
                if v == lintel_h && phase >= 3 {
                    return Some((shade, depth));
                }
                match phase {
                    0 => Some((shade, depth)),
                    1 | 2 => Some((col, depth)),
                    k if real && k <= 4 => Some((col, depth)),
                    _ => Some((recess, depth)),
                }
            });
        }
        Base::ShopFront => {
            // Colourful street-level shopfront: timber/enamel fascia + pilaster
            // surround, bright stall riser below, and clear sign slot intact for B148.
            let shop_hues = [
                rgb(0x28, 0x4c, 0x6e), // maritime navy
                rgb(0x2b, 0x64, 0x4a), // bottle green
                rgb(0x88, 0x2c, 0x34), // heritage burgundy
                rgb(0xb8, 0x4e, 0x32), // terracotta coral
                rgb(0x3a, 0x72, 0x86), // peacock teal
                rgb(0xc4, 0x88, 0x30), // warm marigold
                rgb(0x52, 0x3c, 0x64), // plum aubergine
                rgb(0xd4, 0xc8, 0xb0), // crisp cream
            ];
            let shop_c = shop_hues[((d.seed as usize).wrapping_add(d.trim as usize)) % shop_hues.len()];
            parts::paint_stucco(q, sprite, light, shop_c, side, d.age);
            let frame = color::surf(color::mix(m.trim, shop_c, 0.35), light, side);
            let riser = color::surf(color::shade(shop_c, 0.85), light, side);
            let fascia_c = color::surf(sign_color(d.seed), light, side);
            let bay = sx(8);
            let riser_h = sy(2).max(3);
            q.paint(sprite, &mut |u, v, _x, _y| {
                let depth = depth_at(q, v);
                if v < 2 {
                    return Some((frame, depth));
                }
                if v < fascia_h {
                    // Clean framed fascia sign slot (signs themselves are B148).
                    if v < fascia_h - 1 {
                        return Some((fascia_c, depth));
                    }
                    return Some((frame, depth));
                }
                if v >= rows - riser_h {
                    return Some((riser, depth));
                }
                if u % bay <= if real { 1 } else { 0 } {
                    return Some((frame, depth));
                }
                if night > 0.15 {
                    let c = color::win_glow(color::hash_seed(seed ^ 0x33, (u / bay.max(1) * 11 + v / floor_h.max(1) * 29) as u32), night);
                    return Some((parts::emissive(c), depth));
                }
                Some((color::surf(color::mix(m.glass, rgb(0x58, 0x7a, 0x8c), 0.35), light, side), depth))
            });
        }
        Base::GlassLobby => {
            parts::paint_glass_curtain_tinted(q, sprite, light, floor_h, sx(5), side, seed, m.glass, m.glass_hi);
            // The lobby itself: tall panes that glow warm once it is dark.
            // B240: it used to paint the whole two storeys one flat cream
            // emissive, which by night is a glowing blank wall. Now the bays
            // light one by one (a lobby's ceiling lights leave dark bays), each
            // with its own tone, and the mullions, the head and the transom stay
            // glass so the wall keeps its structure after dark.
            if night > 0.15 {
                let head = (rows - floor_h * 2).max(0);
                q.paint(sprite, &mut |u, v, _x, _y| {
                    let depth = depth_at(q, v);
                    if v < head || u % sx(5) == 0 || v < head + sy(1) {
                        return None;
                    }
                    let bay = (u / sx(5)) as u32;
                    let storey = ((v - head) / floor_h.max(1)) as u32;
                    let h = color::hash_seed(seed ^ 0x5B, bay * 7 + storey * 31);
                    if h % 100 >= 72 {
                        // A dark bay: the glass, not a light.
                        return Some((color::surf(color::shade(m.glass, 0.55), light, side), depth));
                    }
                    let c = color::shade(color::win_glow(h, night), 0.86);
                    Some((parts::emissive(c), depth))
                });
            }
        }
        Base::StonePlinth => {
            parts::paint_stone_ashlar(q, sprite, light, color::shade(m.wall, 0.94), side, d.age);
            let base_c = color::surf(color::shade(m.wall, 0.82), light, side);
            let sq = q.sub_px(0, rows - 2, len, rows, rows as f32);
            sq.fill(sprite, base_c);
        }
        Base::Parking => {
            parts::paint_stucco(q, sprite, light, color::shade(m.wall, 0.92), side, d.age);
            let slab = color::surf(color::mix(m.panel, m.wall, 0.55), light, side);
            let dark = color::surf(rgb(0x33, 0x38, 0x40), light, side);
            q.paint(sprite, &mut |u, v, _x, _y| {
                let depth = depth_at(q, v);
                let band = v % floor_h;
                if band < sy(2) {
                    return Some((slab, depth));
                }
                // An open deck: dark inside, a car or two parked.
                let cp = sx(11);
                let (c0, c1) = if real { (sy(3) - 1, sy(6) + 2) } else { (3, 6) };
                let car = (u / cp) % 3 == 1 && band >= c0 && band <= c1;
                if car {
                    let hue = color::hash_seed(seed, (u as u32 / cp as u32) + (v as u32 / floor_h as u32) * 7) % 5;
                    let c = match hue {
                        0 => rgb(0x8c, 0x2e, 0x2e),
                        1 => rgb(0x2e, 0x4e, 0x7c),
                        2 => rgb(0xc8, 0xc8, 0xc0),
                        3 => rgb(0x3a, 0x3e, 0x44),
                        _ => rgb(0x6a, 0x6e, 0x74),
                    };
                    return Some((color::surf(c, light, side), depth));
                }
                if band >= floor_h - sy(1).min(3) {
                    return Some((slab, depth));
                }
                Some((dark, depth))
            });
        }
        Base::MallScreen => {
            parts::paint_glass_curtain_tinted(q, sprite, light, floor_h, sx(6), side, seed, m.glass, m.glass_hi);
            // The D80 bright square: a big screen on the middle of the face.
            let u0 = (len / 2 - len / 5).max(2);
            let u1 = (len / 2 + len / 5).min(len - 2);
            let v0 = 4.min(rows / 3);
            let v1 = (rows - 4).max(v0 + 4);
            q.paint(sprite, &mut |u, v, _x, _y| {
                let depth = depth_at(q, v);
                if u < u0 || u > u1 || v < v0 || v > v1 {
                    return None;
                }
                let border = u == u0 || u == u1 || v == v0 || v == v1;
                if border {
                    return Some((color::surf(pal::METAL_STEEL_DARK, light, side), depth));
                }
                // An invented ad: blocks of colour, brighter at night.
                let cell = ((u - u0) / 4) + ((v - v0) / 4) * 3;
                let h = color::hash_seed(seed, cell as u32 * 7 + 3);
                let c = match h % 6 {
                    0 => rgb(0xd8, 0x4c, 0x6a),
                    1 => rgb(0x3c, 0x88, 0xd0),
                    2 => rgb(0xe0, 0xb0, 0x3c),
                    3 => rgb(0x4c, 0xc8, 0x98),
                    4 => rgb(0xc8, 0xc8, 0xd8),
                    _ => rgb(0x7a, 0x3c, 0xb0),
                };
                if night > 0.1 {
                    return Some((parts::emissive(color::shade(c, 0.55 + 0.45 * night)), depth));
                }
                Some((color::surf(color::shade(c, 0.5), light, side), depth))
            });
        }
        Base::RaisedPlaza => {
            // Two steps of stone with planting, then the shaft's own wall.
            parts::paint_stone_ashlar(q, sprite, light, m.wall, side, d.age);
            let step = color::surf(color::shade(m.trim, 1.02), light, side);
            let plant = color::surf(pal::FOLIAGE_GREEN, light, side);
            q.paint(sprite, &mut |u, v, _x, _y| {
                let depth = depth_at(q, v);
                if v >= rows - sy(2) {
                    return Some((step, depth));
                }
                if v >= rows - sy(4) && (u / 5) % 3 == 1 {
                    return Some((plant, depth));
                }
                None
            });
        }
    }
}
