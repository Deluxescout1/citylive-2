//! B73c: drawing every low-rise and mid-rise family from a [`Design`].
//!
//! The kit's geometry is the same as the towers' — iso boxes, the shared facade
//! painters, the shared window/lit rules — but a house brings parts a tower never
//! has: a pitched roof with eaves, a porch, dormers, a bay, a chimney, a garage, a
//! garden and a fence; a shop brings a front, an awning and flats above; a works
//! brings a sawtooth, silos and a mill chimney; a civic building brings its
//! program (a school's yard and hall, a fire station's bays and tower, a
//! hospital's wings, a library's portico, a town hall's clock, a church's spire).
//!
//! Everything draws inside `d.bw × d.bd` — the lot — so the B74 overlap audit
//! stays at zero: the front garden, the drive and the fence are inside the lot
//! as much as the walls are.

use render::palette::{rgb, Color};

use super::paint::{self, mats};
use super::pick::paints;
use super::{roofs, CivicKind, Design, Facade, Family, Finish, OpeningStyle, Ornament, Plan, RoofForm};
use crate::color::{self, pal, FACE_L, FACE_R, FACE_TOP};
use crate::geom::{self, box_faces, box_top, fill_polygon, project, Quad};
use crate::parts::{self, WinOpts};
use crate::types::{BuildingSpec, Light, Sprite};
use render::worldscale::{is_real, pick as scale_pick, vy};

/// The wall colour a design wears.
pub fn wall_colour(d: &Design) -> Color {
    let list = paints(d.finish);
    list[(d.paint as usize) % list.len()]
}

/// A volume of the building.
#[derive(Clone, Copy)]
struct Vol {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    z0: i32,
    z1: i32,
    /// Draw a roof on this volume (a courtyard wall has none).
    roof: bool,
    /// The main mass (the balcony rows and the roof kit belong to it).
    main: bool,
    /// The volume on the street side: it takes the front door and the porch.
    front: bool,
}

pub fn draw(spec: &BuildingSpec, d: &Design, light: &Light, sprite: &mut Sprite, ox: f32, oy: f32) {
    let wall = wall_colour(d);
    let trim = trim_colour(d, wall);
    let (bw, bd) = (d.bw, d.bd);

    let dspec = if d.family == Family::House {
        map::driveways::DrivewaySpec::decode(d.driveway)
    } else {
        map::driveways::DrivewaySpec::default()
    };
    let drive_layout = if d.family == Family::House && dspec.has_driveway() {
        map::driveways::layout(bw as i32, bd as i32, d.front, dspec)
    } else {
        None
    };

    // Where the mass sits on the lot: a house stands back for its front garden,
    // a shop comes to the pavement.
    let (x0, y0, x1, y1) = if let Some(lay) = drive_layout {
        let f = map::carplaces::Frame::new(0, 0, bw as i32, bd as i32, d.front);
        let (hx0, hy0, hx1, hy1) = map::driveways::rect_to_world(&f, lay.house_rect);
        let hw_box = (hx1 - hx0).max(0.45);
        let hd_box = (hy1 - hy0).max(0.45);
        let w = d.w.min(hw_box);
        let dep = d.d.min(hd_box);
        let sx = (hw_box - w).max(0.0);
        let sy = (hd_box - dep).max(0.0);
        let (ax0, ay0) = match d.front % 4 {
            // Street at +x: push back slightly from +x so front garden stays clear.
            0 => (hx0 + sx * 0.30, hy0 + sx.min(sy) * 0.0 + sy * (0.35 + 0.3 * color::hash01(d.seed as i32, 3))),
            // Street at +y: push back slightly from +y.
            1 => (hx0 + sx * (0.35 + 0.3 * color::hash01(d.seed as i32, 3)), hy0 + sy * 0.30),
            // Street at -x: push back slightly from -x.
            2 => (hx0 + sx * 0.70, hy0 + sy * (0.35 + 0.3 * color::hash01(d.seed as i32, 3))),
            // Street at -y: push back slightly from -y.
            _ => (hx0 + sx * (0.35 + 0.3 * color::hash01(d.seed as i32, 3)), hy0 + sy * 0.70),
        };
        (
            ax0.clamp(hx0, (hx1 - w).max(hx0)),
            ay0.clamp(hy0, (hy1 - dep).max(hy0)),
            (ax0 + w).min(hx1),
            (ay0 + dep).min(hy1),
        )
    } else {
        let front_frac = match d.family {
            Family::House => 0.30,
            Family::Townhouse => 0.10,
            Family::Shop => 0.04,
            Family::Apartment | Family::Office => 0.08,
            _ => 0.05,
        };
        let spare_x = (bw - d.w).max(0.0);
        let spare_y = (bd - d.d).max(0.0);
        let x0 = spare_x * (0.35 + 0.3 * color::hash01(d.seed as i32, 3));
        let y0 = spare_y * (1.0 - front_frac);
        (x0, y0, x0 + d.w, y0 + d.d)
    };

    site(spec, d, light, sprite, ox, oy, wall, drive_layout.as_ref(), (x0, y0, x1, y1));

    // The cast shadow the cache drops (transparent in the sprite: the engine
    // draws its own ground shadow for kit buildings).
    parts::building_shadow(sprite, x0, y0, x1, y1, d.z_crown, ox, oy);

    // A works' silos stand beside the shed, so they are drawn from the ground
    // up before the walls (the shed then hides their feet).
    if d.family == Family::Industrial {
        silos(d, light, sprite, ox, oy, x0, y0, y1);
    }

    let vols = volumes(d, x0, y0, x1, y1);

    // Painter's order: stacked lower tiers first, then far-to-near horizontally.
    let mut order: Vec<usize> = (0..vols.len()).collect();
    order.sort_by(|&a, &b| {
        let ka = (vols[a].z0 as f32) * 100.0 + vols[a].y0 + vols[a].x0 * 0.35;
        let kb = (vols[b].z0 as f32) * 100.0 + vols[b].y0 + vols[b].x0 * 0.35;
        ka.partial_cmp(&kb).unwrap_or(std::cmp::Ordering::Equal)
    });
    let roof_wall = if matches!(
        d.facade,
        super::Facade::Curtain
            | super::Facade::VerticalFins
            | super::Facade::Louvres
            | super::Facade::Diagrid
            | super::Facade::Exoskeleton
            | super::Facade::Sawtooth
    ) {
        let m = super::paint::mats(d.material);
        color::mix(m.panel, m.metal, 0.40)
    } else {
        wall
    };
    for i in order {
        let v = vols[i];
        walls(d, &v, light, sprite, ox, oy, wall, trim);
        if v.roof {
            // A roof is a proportion of its wall, not only of its plan: a
            // cottage with a 60 % pitch still shows a storey of wall.
            let wall_h = (v.z1 - v.z0).max(6);
            let cap = if d.family == Family::House || d.family == Family::Townhouse {
                (wall_h as f32 * 0.75) as i32
            } else {
                (wall_h as f32 * 0.95) as i32
            };
            let rise = ((d.z_crown - v.z1) as i32).min(cap).max(4);
            if matches!(d.plan, Plan::Stepped) && !v.main {
                // Lower setback terrace slab below the upper volume.
                parts::roof_flat(sprite, light, v.x0, v.y0, v.x1, v.y1, v.z1, scale_pick(2, 4), trim, ox, oy, d.age);
            } else if matches!(d.roof, RoofForm::Flat) {
                roofs::draw(d, light, sprite, ox, oy, v.x0, v.y0, v.x1, v.y1, v.z1, rise.min(scale_pick(4, 8)), roof_wall);
                if d.venue != 0 && v.main {
                    // B195: the main deck carries the building's rooftop venue.
                    super::rooftop::draw(d, light, sprite, ox, oy, v.x0, v.y0, v.x1, v.y1, v.z1);
                } else if !matches!(d.family, Family::House | Family::Townhouse) {
                    rooftop_kit(d, &v, light, sprite, ox, oy);
                }
            } else if matches!(d.roof, RoofForm::Shed) && d.family == Family::Industrial {
                sawtooth(d, &v, light, sprite, ox, oy, roof_wall);
            } else {
                // A wing's roof is shallower than the main one.
                let rise = if v.main { rise } else { (rise as f32 * 0.6) as i32 };
                roofs::draw(d, light, sprite, ox, oy, v.x0, v.y0, v.x1, v.y1, v.z1, rise, roof_wall);
            }
        }
    }

    features(spec, d, light, sprite, ox, oy, wall, trim, x0, y0, x1, y1);
    close_pinpricks(sprite);
}

/// A design's trim colour: white/cream on ~45 % of lots, rich painted trim
/// (heritage green, navy, slate, terracotta, burgundy, sage, warm oak) on the rest.
fn trim_colour(d: &Design, wall: Color) -> Color {
    match d.family {
        Family::House | Family::Townhouse | Family::Shop | Family::Civic => match d.trim % 12 {
            0..=2 => pal::TRIM_WHITE,
            3..=4 => pal::TRIM_CREAM,
            5 => rgb(0x28, 0x4e, 0x3c), // heritage bottle green
            6 => rgb(0x2c, 0x46, 0x64), // maritime navy
            7 => rgb(0x52, 0x62, 0x70), // slate blue-grey
            8 => rgb(0x6e, 0x7e, 0x6c), // sage green
            9 => rgb(0x7c, 0x32, 0x2c), // heritage burgundy
            10 => rgb(0x9a, 0x6c, 0x44), // warm honey oak
            _ => rgb(0x3a, 0x3c, 0x42), // crisp charcoal
        },
        _ => {
            let m = mats(d.material);
            if m.trim == 0 {
                color::shade(wall, 1.2)
            } else {
                m.trim
            }
        }
    }
}

// -----------------------------------------------------------------------------
// The lot: garden, drive, path, fence, apron, yard
// -----------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn site(
    spec: &BuildingSpec,
    d: &Design,
    light: &Light,
    sprite: &mut Sprite,
    ox: f32,
    oy: f32,
    wall: Color,
    drive_layout: Option<&map::driveways::DrivewayLayout>,
    house_box: (f32, f32, f32, f32),
) {
    let (bw, bd) = (d.bw, d.bd);
    let in_tundra = d.biome == crate::style::BiomeStyle::Tundra;
    // B175 (#8): tag the lot pad ground with FLAT snow so winter/tundra snow settles flush with the lot.
    sprite.on_surface(render::snow::FLAT);
    let ground = box_top(0.02, 0.02, bw - 0.02, bd - 0.02, 0, ox, oy);
    let lawn = if in_tundra {
        rgb(0xe2, 0xec, 0xf6)
    } else {
        match spec.biome {
            crate::style::BiomeStyle::Desert => rgb(0xd4, 0xbc, 0x90),
            crate::style::BiomeStyle::Savanna => rgb(0xa4, 0xa2, 0x5c),
            crate::style::BiomeStyle::Alpine => rgb(0x6e, 0x82, 0x60),
            crate::style::BiomeStyle::Swamp => rgb(0x56, 0x76, 0x48),
            _ => pal::GRASS_LUSH,
        }
    };
    let flower = if in_tundra { lawn } else { pal::FLOWER_RED };
    let soil = if in_tundra { lawn } else { pal::SOIL_GARDEN };
    let pave = pal::CONCRETE_DRIVE;
    let seed = d.seed;
    match d.family {
        Family::House | Family::Townhouse => {
            sprite.on_surface(render::snow::FLAT);
            let paint_garden = |q: Quad, sprite: &mut Sprite| {
                q.paint(sprite, &mut |u, v, x, y| {
                    let c = match d.garden {
                        1 => {
                            let border = v < 3 || u < 3;
                            if border && (u + v) % 3 == 0 {
                                if color::hash01(x / 2, y / 2) > 0.6 {
                                    flower
                                } else {
                                    pal::FOLIAGE_GREEN
                                }
                            } else {
                                lawn
                            }
                        }
                        2 => {
                            // Vegetable beds: narrow soil rows planted with leaf dots, lawn
                            // between them (half the garden used to be bare brown mud).
                            if (u / 6) % 3 == 0 {
                                if color::hash01(x, y) > 0.35 { pal::FOLIAGE_GREEN } else { soil }
                            } else {
                                lawn
                            }
                        }
                        3 => pal::STONE_GRANITE,
                        4 => {
                            if u > 6 && u < (bw * geom::hw()) as i32 - 10 && v > 4 && v < (bd * geom::hh()) as i32 - 6 {
                                rgb(0x3c, 0x8c, 0xc0)
                            } else {
                                block_paving()
                            }
                        }
                        5 => block_paving(),
                        _ => lawn,
                    };
                    Some((color::surf(color::shade(c, color::jcell(x, y, 4, 0.05)), light, FACE_TOP), 0))
                });
            };
            if let Some(lay) = drive_layout {
                let f = map::carplaces::Frame::new(0, 0, bw as i32, bd as i32, d.front);
                let (dx0, dy0, dx1, dy1) = map::driveways::rect_to_world(&f, lay.drive_rect);
                // Paint yard on the lot strips outside the driveway rectangle so the
                // terrain layer's driveway + parked cars remain unobstructed.
                let (lx0, ly0, lx1, ly1) = (0.02f32, 0.02f32, bw - 0.02, bd - 0.02);
                let cx0 = dx0.clamp(lx0, lx1);
                let cx1 = dx1.clamp(lx0, lx1);
                let cy0 = dy0.clamp(ly0, ly1);
                let cy1 = dy1.clamp(ly0, ly1);
                let strips = [
                    (lx0, ly0, cx0, ly1),
                    (cx1, ly0, lx1, ly1),
                    (cx0, ly0, cx1, cy0),
                    (cx0, cy1, cx1, ly1),
                ];
                for (ax0, ay0, ax1, ay1) in strips {
                    if ax1 - ax0 > 0.03 && ay1 - ay0 > 0.03 {
                        paint_garden(box_top(ax0, ay0, ax1, ay1, 0, ox, oy), sprite);
                    }
                }
                // Walkway from the house's street-facing wall toward the street,
                // keeping clear of the driveway.
                let (hx0, hy0, hx1, hy1) = house_box;
                let path_box = match d.front % 4 {
                    0 => {
                        let py = ((hy0 + hy1) * 0.5).clamp(ly0 + 0.12, ly1 - 0.12);
                        Some((hx1.min(lx1 - 0.02), py - 0.10, lx1, py + 0.10))
                    }
                    1 => {
                        let px = ((hx0 + hx1) * 0.5).clamp(lx0 + 0.12, lx1 - 0.12);
                        Some((px - 0.10, hy1.min(ly1 - 0.02), px + 0.10, ly1))
                    }
                    2 => {
                        let py = ((hy0 + hy1) * 0.5).clamp(ly0 + 0.12, ly1 - 0.12);
                        Some((lx0, py - 0.10, hx0.max(lx0 + 0.02), py + 0.10))
                    }
                    _ => {
                        let px = ((hx0 + hx1) * 0.5).clamp(lx0 + 0.12, lx1 - 0.12);
                        Some((px - 0.10, ly0, px + 0.10, hy0.max(ly0 + 0.02)))
                    }
                };
                if let Some((px0, py0, px1, py1)) = path_box {
                    if px1 - px0 > 0.04 && py1 - py0 > 0.04 {
                        let overlaps_drive = px1 > cx0 - 0.02 && px0 < cx1 + 0.02 && py1 > cy0 - 0.02 && py0 < cy1 + 0.02;
                        if !overlaps_drive {
                            let pq = box_top(px0, py0, px1, py1, 0, ox, oy);
                            pq.fill(sprite, color::surf(color::shade(pave, 1.04), light, FACE_TOP));
                        }
                    }
                }
                edge_with_opening(d, light, sprite, ox, oy, Some(lay.mouth_span));
            } else {
                paint_garden(ground, sprite);
                if d.family == Family::House {
                    // Pre-motor-era house: front path only (no driveway yet).
                    let px = bw * 0.5 + (color::hash01(seed as i32, 9) - 0.5) * 0.2;
                    let path = box_top(px.min(bw - 0.3), bd * 0.42, (px + 0.22).min(bw - 0.04), bd - 0.02, 0, ox, oy);
                    path.fill(sprite, color::surf(color::shade(pave, 1.04), light, FACE_TOP));
                }
                edge_with_opening(d, light, sprite, ox, oy, None);
            }
            sprite.on_surface(render::snow::NONE);
        }
        Family::Shop | Family::Apartment | Family::Office | Family::Civic => {
            // A paved forecourt to the pavement.
            ground.paint(sprite, &mut |_u, v, x, y| {
                let c = if v < 5 {
                    // The pavement in front.
                    color::shade(pal::CURB, color::jcell(x, y, 4, 0.03))
                } else if d.family == Family::Civic && d.garden == 0 {
                    // A civic lawn.
                    lawn
                } else {
                    block_paving()
                };
                Some((color::surf(c, light, FACE_TOP), 0))
            });
            if matches!(d.family, Family::Apartment | Family::Office | Family::Shop) {
                parking(d, light, sprite, ox, oy);
                edge(d, light, sprite, ox, oy);
            }
        }
        Family::Industrial => {
            ground.paint(sprite, &mut |_u, v, x, y| {
                let c = color::shade(pal::ASPHALT, color::jcell(x, y, 5, 0.06));
                Some((color::surf(c, light, FACE_TOP), 0))
            });
            // Loading bay markings.
            let mark = color::surf(rgb(0xe8, 0xd0, 0x58), light, FACE_TOP);
            for k in 0..3 {
                let bx = 0.15 + 0.25 * k as f32;
                let q = box_top(bx * bw, bd * 0.72, (bx * bw) + 0.03, bd - 0.04, 0, ox, oy);
                q.fill(sprite, mark);
            }
        }
        _ => {
            ground.fill(sprite, color::surf(pal::CONCRETE_DRIVE, light, FACE_TOP));
        }
    }
    sprite.on_surface(render::snow::NONE);
    let _ = wall;
}

/// A block-paver surface: pavers, not a white slab (a bright yard read as a
/// hole in the street at 1×).
fn block_paving() -> Color {
    color::shade(pal::CONCRETE_DRIVE, 0.86)
}

/// The lot's edge: a low wall, a hedge or a picket fence along the front, with
/// short returns down both sides — a front garden's edge, not a wall around the
/// whole plot (which at 1× read as a floating band across the lot).
fn edge(d: &Design, light: &Light, sprite: &mut Sprite, ox: f32, oy: f32) {
    edge_with_opening(d, light, sprite, ox, oy, None);
}

fn edge_with_opening(
    d: &Design,
    light: &Light,
    sprite: &mut Sprite,
    ox: f32,
    oy: f32,
    drive_gap: Option<(f32, f32)>,
) {
    if d.fence == 0 {
        return;
    }
    let (bw, bd) = (d.bw, d.bd);
    // B109: a low wall is a metre, a hedge 1.7 m, a picket fence 1.1 m.
    let (h, c) = match d.fence {
        1 => (scale_pick(3, 10), pal::STONE_GRANITE),
        2 => (scale_pick(5, 17), pal::FOLIAGE_GREEN),
        _ => (scale_pick(4, 11), pal::TRIM_WHITE),
    };
    let mut runs: Vec<(f32, f32, f32, f32)> = Vec::new();
    if d.family == Family::House && d.driveway != 0 {
        let f = map::carplaces::Frame::new(0, 0, bw as i32, bd as i32, d.front);
        let (al, _) = f.size();
        let to_world = |t0: f32, t1: f32, d0: f32, d1: f32| {
            let (ax, ay) = f.at(t0, d0);
            let (bx, by) = f.at(t1, d1);
            (ax.min(bx), ay.min(by), ax.max(bx), ay.max(by))
        };
        if let Some((g0, g1)) = drive_gap {
            let a0 = 0.05f32;
            let a1 = (g0 - 0.03).max(a0);
            let b0 = (g1 + 0.03).min(al - 0.05);
            let b1 = al - 0.05;
            if a1 - a0 > 0.12 {
                runs.push(to_world(a0, a1, 0.05, 0.09));
            }
            if b1 - b0 > 0.12 {
                runs.push(to_world(b0, b1, 0.05, 0.09));
            }
        } else {
            runs.push(to_world(0.05, al - 0.05, 0.05, 0.09));
        }
        // Only draw front-corner returns when not blocked by the driveway.
        let lo_free = drive_gap.map_or(true, |(g0, _)| g0 > 0.25);
        let hi_free = drive_gap.map_or(true, |(_, g1)| g1 < al - 0.25);
        if lo_free {
            runs.push(to_world(0.05, 0.09, 0.09, 0.34));
        }
        if hi_free {
            runs.push(to_world(al - 0.09, al - 0.05, 0.09, 0.34));
        }
    } else {
        runs.push((0.05, bd - 0.10, bw - 0.05, bd - 0.06));
        runs.push((0.05, bd - 0.34, 0.09, bd - 0.10));
        runs.push((bw - 0.09, bd - 0.34, bw - 0.05, bd - 0.10));
    }
    // B136b: the same runs, handed to the shadow bake. A hedge or a low wall
    // stops the light; a picket fence only half of it.
    let solid = if d.fence == 3 { 0.45 } else { 1.0 };
    for &(x0, y0, x1, y1) in runs.iter() {
        sprite.fences.push(render::scene::FenceRun { x0, y0, x1, y1, h: h as f32, solid });
    }
    for (i, &(x0, y0, x1, y1)) in runs.iter().enumerate() {
        let (lf, rf) = box_faces(x0, y0, x1, y1, 0, h, ox, oy);
        for (q, side) in [(lf, FACE_L), (rf, FACE_R)] {
            if d.fence == 3 {
                let rail = color::surf(c, light, side);
                q.paint(sprite, &mut |u, v, _x, _y| {
                    let post = u % scale_pick(4, 7) == 0;
                    let r = v == 0 || v == h - 1;
                    (post || r).then_some((rail, (h - v) as u16))
                });
            } else {
                let shade = if side == FACE_L { 1.0 } else { 0.82 };
                q.fill(sprite, color::surf(color::shade(c, shade * (1.0 - 0.03 * i as f32)), light, side));
            }
        }
    }
}

/// An apartment's or an office's car park: bays with cars and the drive to the
/// street (the owner: apartments must provide parking and reach a road).
fn parking(d: &Design, light: &Light, sprite: &mut Sprite, ox: f32, oy: f32) {
    let (bw, bd) = (d.bw, d.bd);
    let pave = pal::ASPHALT;
    // The apron occupies the front third of the lot, with a drive out.
    let y0 = (bd * 0.62).min(bd - 0.2);
    let apron = box_top(0.05, y0, bw - 0.05, bd - 0.03, 0, ox, oy);
    apron.paint(sprite, &mut |_u, _v, x, y| {
        let c = color::shade(pave, color::jcell(x, y, 4, 0.05));
        Some((color::surf(c, light, FACE_TOP), 0))
    });
    // Bays: white lines, and a car in some of them.
    // B109: a real bay is 2.5 m wide and a real car 4.5 m long, which needs a
    // lot of about four tiles (part B); on a smaller lot the apron is plain
    // paving with no parked cars rather than toy cars in toy bays.
    let bay_w = scale_pick(0.30, 0.36);
    let cars_fit = !is_real() || (bd - y0) >= 0.85;
    let bays = ((bw - 0.1) / bay_w).floor().max(1.0) as i32;
    let line = color::surf(pal::TRIM_WHITE, light, FACE_TOP);
    for k in 0..=bays {
        if !cars_fit {
            break;
        }
        let lx = 0.05 + k as f32 * bay_w;
        if lx >= bw - 0.06 {
            break;
        }
        let q = box_top(lx, y0 + 0.04, lx + 0.02, bd - 0.06, 0, ox, oy);
        q.fill(sprite, line);
    }
    for k in 0..bays {
        if !cars_fit || color::hash_seed(d.seed, 0x200 + k as u32) % 3 == 0 {
            continue;
        }
        let cx = 0.05 + k as f32 * bay_w + scale_pick(0.05, 0.05);
        let cy = y0 + 0.10;
        let car = match color::hash_seed(d.seed, 0x300 + k as u32) % 5 {
            0 => rgb(0x8c, 0x2e, 0x2e),
            1 => rgb(0x2e, 0x4e, 0x7c),
            2 => rgb(0xc8, 0xc8, 0xc0),
            3 => rgb(0x3a, 0x3e, 0x44),
            _ => rgb(0x6a, 0x6e, 0x74),
        };
        let (cl, cw, ch) = scale_pick((0.22, 0.13, 3), (0.26, 0.64, 14));
        let (clf, crf) = box_faces(cx, cy, cx + cl, cy + cw, 0, ch, ox, oy);
        clf.fill(sprite, color::surf(car, light, FACE_L));
        crf.fill(sprite, color::surf(color::shade(car, 0.82), light, FACE_R));
        let inset = scale_pick(0.03, 0.04);
        let top = box_top(cx + inset, cy + inset, cx + cl - inset, cy + cw - inset * 0.7, ch, ox, oy);
        top.fill(sprite, color::surf(color::shade(car, 1.12), light, FACE_TOP));
    }
    // The drive: a paved strip from the bays to the street edge.
    let drive = box_top(bw * 0.55, bd * 0.55, (bw * 0.55 + 0.55).min(bw - 0.04), bd - 0.02, 0, ox, oy);
    drive.fill(sprite, color::surf(color::shade(pave, 1.08), light, FACE_TOP));
}

// -----------------------------------------------------------------------------
// Volumes and walls
// -----------------------------------------------------------------------------

/// Split the design's plan into its volumes. The volumes tile the lot: no two
/// overlap, so a wing is a real wing beside the main mass and never a box drawn
/// through it.
fn volumes(d: &Design, x0: f32, y0: f32, x1: f32, y1: f32) -> Vec<Vol> {
    let (w, dd) = (x1 - x0, y1 - y0);
    let z = d.z_top;
    let raise = if matches!(d.plan, Plan::Stilts) { vy(7) } else { 0 };
    let main = Vol { x0, y0, x1, y1, z0: raise, z1: z, roof: true, main: true, front: true };
    let mut out = vec![main];
    match d.plan {
        Plan::Box | Plan::Narrow | Plan::Arcade | Plan::Stilts => {}
        Plan::L => {
            // A bar at the back and a wing down one side: the court in the
            // front corner is the L's own yard.
            out[0] = Vol { y1: y0 + dd * 0.66, main: true, front: false, ..main };
            out.push(Vol {
                x0,
                y0: y0 + dd * 0.65,
                x1: x0 + w * 0.52,
                y1,
                z0: 0,
                z1: (z as f32 * 0.74) as i32,
                roof: true,
                main: false,
                front: true,
            });
        }
        Plan::T | Plan::Cross => {
            // A back bar and a projecting centre bay: the T.
            let low = !matches!(d.plan, Plan::Cross);
            out[0] = Vol { y1: y0 + dd * 0.62, main: true, front: false, ..main };
            out.push(Vol {
                x0: x0 + w * 0.28,
                y0: y0 + dd * 0.61,
                x1: x0 + w * 0.74,
                y1,
                z0: 0,
                z1: if low { (z as f32 * 0.8) as i32 } else { z },
                roof: true,
                main: low,
                front: true,
            });
        }
        Plan::Split => {
            // Two halves of different heights: the high one takes the door.
            out[0] = Vol { x1: x0 + w * 0.47, z1: (z as f32 * 0.64) as i32, main: false, front: false, ..main };
            out.push(Vol {
                x0: x0 + w * 0.47,
                y0,
                x1,
                y1,
                z0: 0,
                z1: z,
                roof: true,
                main: true,
                front: true,
            });
        }
        Plan::Wing => {
            // The main mass on one side, a low hall/drive bay on the other.
            out[0] = Vol { x0: x0 + w * 0.40, main: true, front: false, ..main };
            out.push(Vol {
                x0,
                y0: y0 + dd * 0.12,
                x1: x0 + w * 0.38,
                y1,
                z0: 0,
                z1: (z as f32 * 0.56) as i32,
                roof: true,
                main: false,
                front: true,
            });
        }
        Plan::Courtyard => {
            // A bar at the back and two arms: the court opens to the street.
            out[0] = Vol { y1: y0 + dd * 0.58, main: true, front: false, ..main };
            for (a, b) in [(0.0f32, 0.17f32), (0.83, 1.0)] {
                out.push(Vol {
                    x0: x0 + w * a,
                    y0: y0 + dd * 0.57,
                    x1: x0 + w * b,
                    y1,
                    z0: 0,
                    z1: (z as f32 * 0.72) as i32,
                    roof: true,
                    main: false,
                    front: false,
                });
            }
        }
        Plan::Row => {
            // Terrace of 3 slender row bays inside the lot with subtle height/depth step.
            out.clear();
            let h_scales = [0.90f32, 1.0, 0.94];
            let y_scales = [0.95f32, 1.0, 0.92];
            for k in 0..3 {
                let bx0 = x0 + w * (k as f32 / 3.0);
                let bx1 = x0 + w * ((k + 1) as f32 / 3.0);
                out.push(Vol {
                    x0: bx0,
                    y0,
                    x1: bx1,
                    y1: y0 + dd * y_scales[k],
                    z0: 0,
                    z1: ((z as f32) * h_scales[k]) as i32,
                    roof: true,
                    main: k == 1,
                    front: k == 1,
                });
            }
        }
        Plan::Stepped => {
            // Terraced setback block: full lower base + narrower stepped upper volume seated cleanly above.
            let base_z = (z as f32 * 0.56) as i32;
            out[0] = Vol { z1: base_z, roof: true, main: false, front: true, ..main };
            out.push(Vol {
                x0: x0 + w * 0.12,
                y0: y0 + dd * 0.08,
                x1: x1 - w * 0.12,
                y1: y1 - dd * 0.14,
                z0: (base_z - 2).max(0),
                z1: z,
                roof: true,
                main: true,
                front: false,
            });
        }
        Plan::Corner => {
            // Anchor corner mass + slightly lower side wing along the street.
            out[0] = Vol { x1: x0 + w * 0.56, main: true, front: true, ..main };
            out.push(Vol {
                x0: x0 + w * 0.54,
                y0: y0 + dd * 0.10,
                x1,
                y1: y1 - dd * 0.04,
                z0: 0,
                z1: (z as f32 * 0.78) as i32,
                roof: true,
                main: false,
                front: false,
            });
        }
        Plan::TwinGable => {
            // Linked twin side-by-side bays with clean depth stagger and no intersecting middle wedge.
            out[0] = Vol { x1: x0 + w * 0.48, main: true, front: true, ..main };
            out.push(Vol {
                x0: x0 + w * 0.48,
                y0: y0 + dd * 0.06,
                x1,
                y1,
                z0: 0,
                z1: (z as f32 * 0.88) as i32,
                roof: true,
                main: false,
                front: false,
            });
        }
    }
    // Program volumes (B73c §2: a civic type keeps its program, varied by variant_id).
    let mut programme_shift = false;
    match (d.family, d.civic) {
        // B123: the village fire shed is one plain shed, no drill tower.
        (Family::Civic, CivicKind::Church | CivicKind::FireStation)
            if !(d.civic == CivicKind::FireStation && (d.storeys <= 1 || matches!(d.era, crate::types::Era::Settlement | crate::types::Era::Village))) =>
        {
            programme_shift = true;
            let tw = (w * 0.30).clamp(0.42, 0.95);
            let left_tower = d.variant_id % 3 != 1;
            if left_tower {
                for v in out.iter_mut() {
                    if v.x0 <= x0 + 0.02 {
                        v.x0 = x0 + tw + 0.05;
                    }
                }
                out.push(Vol {
                    x0: x0 + 0.02,
                    y0: y0 + 0.02,
                    x1: x0 + tw,
                    y1: y0 + tw,
                    z0: 0,
                    z1: z + vy(if d.civic == CivicKind::Church { 18 } else { 20 }),
                    roof: true,
                    main: false,
                    front: false,
                });
            } else {
                for v in out.iter_mut() {
                    if v.x1 >= x1 - 0.02 {
                        v.x1 = x1 - tw - 0.05;
                    }
                }
                out.push(Vol {
                    x0: x1 - tw,
                    y0: y0 + 0.02,
                    x1: x1 - 0.02,
                    y1: y0 + tw,
                    z0: 0,
                    z1: z + vy(if d.civic == CivicKind::Church { 16 } else { 18 }),
                    roof: true,
                    main: false,
                    front: false,
                });
            }
        }
        (Family::Civic, CivicKind::School) => {
            programme_shift = true;
            let hw = (w * 0.34).clamp(0.5, 1.4);
            for v in out.iter_mut() {
                if v.x0 <= x0 + 0.02 {
                    v.x0 = x0 + hw + 0.04;
                }
            }
            out.push(Vol {
                x0,
                y0: y0 + dd * 0.16,
                x1: x0 + hw,
                y1,
                z0: 0,
                z1: (z as f32 * 0.66) as i32,
                roof: true,
                main: false,
                front: false,
            });
        }
        (Family::Civic, CivicKind::Hospital) => {
            let count = if d.storeys <= 2 { 1 } else { 2 };
            for k in 0..count {
                let wy = y0 + dd * (0.08 + 0.28 * k as f32);
                out.push(Vol {
                    x0: x0 - 0.02,
                    y0: wy,
                    x1: (x1 + w * 0.14).min(d.bw - 0.02),
                    y1: wy + dd * 0.18,
                    z0: 0,
                    z1: ((z as f32) * 0.62) as i32,
                    roof: true,
                    main: false,
                    front: false,
                });
            }
        }
        _ => {}
    }
    // A program volume (a school hall, a church tower) can push a planned wing
    // nearly out of the lot, leaving a sliver behind it. The hall already fills
    // that corner, and a wing narrower than a roof's own eave has no drawable
    // shape (B166: a school on a 4 x 3 lot left a 0.09-tile wing whose shadow
    // rect came out inside out). Drop the sliver; the main mass always stays.
    // Only the plans the program shifted are touched, so every other building
    // is drawn exactly as before.
    const MIN_VOL: f32 = 0.40;
    if programme_shift {
        out.retain(|v| v.main || (v.x1 - v.x0 >= MIN_VOL && v.y1 - v.y0 >= MIN_VOL));
    }
    // The street side is whichever volume reaches furthest forward.
    let front = out
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.y1.partial_cmp(&b.1.y1).unwrap_or(std::cmp::Ordering::Equal))
        .map(|(i, _)| i)
        .unwrap_or(0);
    for (i, v) in out.iter_mut().enumerate() {
        v.front = i == front;
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn walls(
    d: &Design,
    v: &Vol,
    light: &Light,
    sprite: &mut Sprite,
    ox: f32,
    oy: f32,
    wall: Color,
    trim: Color,
) {
    sprite.on_surface(render::snow::NONE);
    if v.z0 > 0 {
        // A raised floor: posts under the volume (the stilts' idiom).
        parts::stilts(sprite, light, v.x0, v.y0, v.x1, v.y1, v.z0, color::shade(wall, 0.7), ox, oy);
    }
    let (lf, rf) = box_faces(v.x0, v.y0, v.x1, v.y1, v.z0, v.z1, ox, oy);
    // B240 r2: the windows of this volume are on the building's storeys, not
    // the volume's own (a setback tower's upper block starts high up).
    let fl = d.floor.max(1);
    sprite.pane_storey = Some(((v.z0 / fl).clamp(0, 254) as u8, d.storeys.max(1)));
    let use_house_wall = matches!(d.family, Family::House)
        || (matches!(d.family, Family::Townhouse | Family::Shop) && matches!(d.facade, Facade::BrickTrim))
        || (d.finish == Finish::Timber && matches!(d.family, Family::House | Family::Townhouse | Family::Civic))
        || d.civic == CivicKind::Church;
    if use_house_wall {
        house_wall(d, &lf, sprite, light, FACE_L, wall, trim, v);
        house_wall(d, &rf, sprite, light, FACE_R, wall, trim, v);
    } else {
        let salt = (v.z0 as u32).wrapping_mul(7) ^ ((v.x0 * 10.0) as u32);
        paint::paint(d.facade, &lf, sprite, light, d, salt, FACE_L);
        paint::paint(d.facade, &rf, sprite, light, d, salt + 1, FACE_R);
        // Townhouses with masonry/Georgian facades keep a real residential front door.
        if d.family == Family::Townhouse && v.front && v.z0 == 0 {
            let rows = rf.rows();
            let floor = d.floor.max(6);
            let dh = if is_real() { render::worldscale::DOOR_PX.min(floor - 2) } else { (floor - 2).min(rows - 1) };
            let dw = if is_real() { 11 } else { 5 };
            let du = (rf.top_len() / 2 - dw / 2).max(2);
            if rows > dh + 2 {
                parts::draw_door(&rf, sprite, light, du, rows - 2 - dh, dw, dh, door_colour(d, trim), trim, 0);
            }
        }
    }
    // Ground-floor podium (shop front, colonnade, glass lobby, stone plinth).
    if d.z_podium > 0 && v.z0 == 0 {
        let pz1 = (v.z0 + d.z_podium).min(v.z1);
        let (blf, brf) = box_faces(v.x0, v.y0, v.x1, v.y1, v.z0, pz1, ox, oy);
        paint::paint_base(d.base, &blf, sprite, light, d, 11, FACE_L);
        paint::paint_base(d.base, &brf, sprite, light, d, 12, FACE_R);
    }
    sprite.pane_storey = None;
    parts::corner_seam(sprite, light, v.x1, v.y1, v.z0, v.z1, trim, ox, oy);
}

/// A cladding wall with punched windows, styled openings, shutters, flower boxes and doors.
#[allow(clippy::too_many_arguments)]
fn house_wall(
    d: &Design,
    q: &Quad,
    sprite: &mut Sprite,
    light: &Light,
    side: f32,
    wall: Color,
    trim: Color,
    v: &Vol,
) {
    clad(d, q, sprite, light, wall, side);
    let rows = q.rows();
    let floor = d.floor.max(6);
    let floors = ((v.z1 - v.z0) / floor).max(1);
    let len = q.top_len();
    let mut shutters = matches!(
        d.finish,
        Finish::Clapboard | Finish::Shingle | Finish::Log | Finish::Brick | Finish::Stucco | Finish::Adobe
    ) && !matches!(d.opening, OpeningStyle::Bay | OpeningStyle::Ribbon)
        && color::hash_seed(d.seed, 0x401) % 100 < 56;
    if let Some((on, _)) = d.shutters {
        // B230: the set decides (a louvred Mediterranean front, a bare adobe wall).
        shutters = on && !matches!(d.opening, OpeningStyle::Bay | OpeningStyle::Ribbon);
    }
    let shutter = if let Some((_, c)) = d.shutters { c } else { match color::hash_seed(d.seed, 0x402) % 10 {
        0 => pal::SHUTTER_GREEN,
        1 => pal::SHUTTER_BURGUNDY,
        2 => pal::SHUTTER_BLACK,
        3 => rgb(0x3a, 0x5c, 0x82), // French sky slate-blue
        4 => rgb(0x28, 0x48, 0x68), // maritime navy
        5 => rgb(0x5c, 0x76, 0x64), // herbal sage
        6 => rgb(0xa8, 0x52, 0x3a), // warm terracotta
        7 => rgb(0xc2, 0x92, 0x36), // mustard ochre
        8 => rgb(0x32, 0x6a, 0x6a), // coastal teal
        _ => rgb(0x4a, 0x4c, 0x52), // charcoal grey
    } };
    let (mut win_w, win_h, bay, sill_up) = if is_real() {
        let base_w = match d.opening {
            OpeningStyle::Bay => 13,
            OpeningStyle::FrenchBalcony => 11,
            _ => 10,
        };
        let w = if shutters { base_w.max(12) } else { base_w };
        let base_h = match d.opening {
            OpeningStyle::FrenchBalcony => (floor - 9).clamp(14, 19),
            _ => (floor - 12).clamp(12, 16),
        };
        (w, base_h, if len > 60 { 26 } else { 20 }, ((floor - base_h) * 2 / 5).clamp(4, 9))
    } else {
        (if shutters { 6 } else { 4 }, (floor - 5).clamp(4, 10), if len > 40 { 11 } else { 8 }, 0)
    };
    // B230: fit the window to the wall. A small lot's flank is only a handful
    // of pixels of top edge (the plan geometry does not scale with the art), so
    // a shuttered bay — 6 px wide at the old art, 12 at the product's — was
    // wider than the wall it sat on: `draw_window` refused it, the loop below
    // never ran, and the house drew a blank face with no opening at all. This
    // only ever fires on a wall that used to draw nothing: if the bay fitted
    // before, `win_w <= len - 6` and `u = 3` already cleared the test.
    let max_w = (len - 6).max(3);
    if win_w > max_w {
        win_w = max_w;
        shutters = false;
    }
    let mut u0 = 3;
    if u0 + win_w + 1 >= len - 1 {
        u0 = 1;
    }
    let door_u = {
        let spans = ((len - win_w - 4) / bay).max(1);
        let k = (color::hash_seed(d.seed, 0x403) as i32) % spans;
        2 + k * bay
    };
    let start_f = if d.z_podium > 0 && v.z0 == 0 { 1 } else { 0 };
    let flower_beds = matches!(d.family, Family::House | Family::Townhouse | Family::Shop)
        && color::hash_seed(d.seed, 0x408) % 100 < 48;
    let bloom = match color::hash_seed(d.seed, 0x409) % 4 {
        0 => pal::FLOWER_RED,
        1 => rgb(0xe4, 0x86, 0xa8), // geranium pink
        2 => rgb(0xec, 0xbe, 0x3c), // marigold gold
        _ => rgb(0xd4, 0x72, 0x3a), // nasturtium coral
    };
    for f in start_f..floors {
        // B240: tell the renderer which storey these windows are on.
        sprite.pane_floor = (f.clamp(0, 254) as u8, floors.clamp(1, 254) as u8);
        let v_top = rows - 2 - f * floor;
        let v_px = v_top - win_h - sill_up;
        if v_px < 2 {
            break;
        }
        let mut u = u0;
        let door_side = if d.family == Family::House && d.driveway != 0 {
            match d.front % 4 {
                0 => FACE_R,
                1 => FACE_L,
                _ => -1.0,
            }
        } else {
            FACE_R
        };
        while u + win_w + 1 < len - 1 {
            let is_door = d.z_podium == 0 && side == door_side && v.front && f == 0 && (u - door_u).abs() <= 1;
            if d.z_podium == 0 && side == door_side && v.front && f > 0 && (u - door_u).abs() <= 1 && f * floor < parts::DOOR_MIN_H {
                u += bay;
                continue;
            }
            if is_door {
                let dh = if is_real() { render::worldscale::DOOR_PX.min(floor - 2) } else { (floor - 2).min(rows - v_px - 1) };
                parts::draw_door(q, sprite, light, u, v_top - dh, if is_real() { 11 } else { win_w.max(5) }, dh, door_colour(d, trim), trim, 0);
                u += win_w + 2;
                continue;
            }
            let wo = WinOpts {
                w: win_w,
                h: win_h,
                frame: trim,
                sill: true,
                lintel: d.finish == Finish::Brick || d.finish == Finish::Stone || matches!(d.opening, OpeningStyle::Arched),
                shutters,
                shutter_c: shutter,
                seed: d.seed ^ (f as u64 * 97),
                lit_p: 0.72,
            };
            parts::draw_window(q, sprite, light, u, v_px, wo, v_top);
            // Opening ornaments: arched keystone, French balcony rail, or window flower box.
            if matches!(d.opening, OpeningStyle::Arched) && v_px >= 2 && is_real() {
                let arch_q = q.sub_px(u + 2, v_px - 2, u + win_w - 2, v_px, v_top as f32);
                arch_q.fill(sprite, color::surf(color::shade(trim, 0.94), light, side));
            } else if matches!(d.opening, OpeningStyle::FrenchBalcony) && f > 0 && is_real() {
                let rail_c = color::surf(pal::METAL_STEEL_DARK, light, side);
                let rq = q.sub_px(u - 1, v_px + win_h - 4, u + win_w + 1, v_px + win_h - 3, v_top as f32);
                rq.fill(sprite, rail_c);
                for bu in (u..=(u + win_w)).step_by(3) {
                    let bq = q.sub_px(bu, v_px + win_h - 4, bu + 1, v_px + win_h, v_top as f32);
                    bq.fill(sprite, rail_c);
                }
            } else if flower_beds && v_px + win_h + 2 < rows && is_real() {
                let box_q = q.sub_px(u, v_px + win_h, u + win_w, v_px + win_h + 2, v_top as f32);
                box_q.fill(sprite, color::surf(pal::CLAP_CREAM, light, side));
                let leaf_q = q.sub_px(u + 1, v_px + win_h - 1, u + win_w - 1, v_px + win_h, v_top as f32);
                leaf_q.paint(sprite, &mut |lu, _lv, _x, _y| {
                    let c = if lu % 3 == 1 { bloom } else { pal::FOLIAGE_GREEN };
                    Some((color::surf(c, light, side), v_top as u16))
                });
            }
            u += bay;
        }
    }
    let _ = wall;
}

/// The cladding itself.
fn clad(d: &Design, q: &Quad, sprite: &mut Sprite, light: &Light, wall: Color, side: f32) {
    match d.finish {
        Finish::Clapboard => parts::paint_clapboard(q, sprite, light, wall, side, d.age),
        Finish::Shingle => shingle_wall(q, sprite, light, wall, side, d.age),
        Finish::Brick => parts::paint_brick(q, sprite, light, wall, pal::BRICK_MORTAR, side, d.age),
        Finish::Stone => parts::paint_stone_ashlar(q, sprite, light, wall, side, d.age),
        Finish::Stucco | Finish::Adobe | Finish::Concrete => {
            parts::paint_stucco(q, sprite, light, wall, side, d.age)
        }
        Finish::Timber => half_timber(q, sprite, light, wall, side, d.age, d.floor),
        Finish::Log => parts::paint_log(q, sprite, light, wall, side, d.age),
        Finish::Corrugated => parts::paint_corrugated(q, sprite, light, wall, side, d.age),
        Finish::Panel => panel_wall(q, sprite, light, wall, side, d.age),
        Finish::Glass => parts::paint_glass_curtain(q, sprite, light, d.floor.max(4), 6, side, d.seed),
    }
}

/// Wall shingles: staggered courses, each a shade of the one above.
fn shingle_wall(q: &Quad, sprite: &mut Sprite, light: &Light, wall: Color, side: f32, age: f32) {
    let rows = q.rows().max(1);
    let len = q.top_len();
    q.paint(sprite, &mut |u, v, x, y| {
        let course = v / 3;
        let joint = u % 5 == 0 || (v % 3 == 0);
        let c = if joint {
            color::shade(wall, 0.86)
        } else {
            color::shade(wall, 0.96 + 0.08 * color::hash01(course, (u / 5) as i32))
        };
        let depth = (q.z_top as f32 + (q.z_base as f32 - q.z_top as f32) * (v as f32 / rows as f32)) as u16;
        Some((color::surf(color::weather(c, x, y, age), light, side), depth))
    });
    let _ = len;
}

/// Flat panels with joint lines: the modern low-rise's wall.
fn panel_wall(q: &Quad, sprite: &mut Sprite, light: &Light, wall: Color, side: f32, age: f32) {
    let rows = q.rows().max(1);
    q.paint(sprite, &mut |u, v, x, y| {
        let (pu, pv) = scale_pick((9, 8), (13, 15));
        let joint = u % pu == 0 || v % pv == 0;
        let c = if joint {
            color::shade(wall, 0.84)
        } else {
            color::shade(wall, 0.98 + 0.04 * color::hash01(u / pu, v / pv))
        };
        let depth = (q.z_top as f32 + (q.z_base as f32 - q.z_top as f32) * (v as f32 / rows as f32)) as u16;
        Some((color::surf(color::weather(c, x, y, age), light, side), depth))
    });
}

/// Plaster between dark timber posts — the fachwerk / chalet wall.
fn half_timber(q: &Quad, sprite: &mut Sprite, light: &Light, wall: Color, side: f32, age: f32, floor_h: i32) {
    let rows = q.rows().max(1);
    let len = q.top_len();
    let floor = floor_h.max(scale_pick(12, 24));
    let bay = scale_pick(10, 20);
    let thick = if is_real() { 1 } else { 0 };
    let spandrel = if is_real() { 5 } else { 2 };
    let beam = color::surf(rgb(0x4a, 0x36, 0x2a), light, side);
    q.paint(sprite, &mut |u, v, x, y| {
        let depth = (q.z_top as f32 + (q.z_base as f32 - q.z_top as f32) * (v as f32 / rows as f32)) as u16;
        let fv = (rows - 1 - v).rem_euclid(floor);
        let bu = u.rem_euclid(bay);
        let post = bu <= thick || u >= len - 1 - thick;
        let rail = fv <= thick || fv >= floor - 1 - thick || (fv >= spandrel && fv <= spandrel + thick);
        // Symmetric corner chevron strictly in the lower spandrel apron below sills.
        let brace = fv < spandrel && (bu == fv + thick || bu + fv + thick == bay);
        if post || rail || brace {
            return Some((beam, depth));
        }
        Some((color::surf(color::weather(color::shade(wall, color::jcell(x, y, 3, 0.03)), x, y, age), light, side), depth))
    });
}

/// The front door's colour: seeded across a rich residential door palette.
fn door_colour(d: &Design, trim: Color) -> Color {
    match color::hash_seed(d.seed, 0x404) % 10 {
        0 => pal::CLAP_BARN_RED,
        1 => rgb(0x28, 0x4a, 0x72), // maritime navy
        2 => rgb(0x2a, 0x62, 0x44), // bottle forest green
        3 => rgb(0xb8, 0x86, 0x2c), // saffron yellow / ochre
        4 => rgb(0x36, 0x38, 0x3e), // satin charcoal black
        5 => rgb(0x6e, 0x34, 0x56), // heritage plum
        6 => rgb(0x32, 0x7c, 0x84), // duck-egg peacock teal
        7 => rgb(0xc2, 0x58, 0x3c), // coral terracotta
        8 => rgb(0x7c, 0x4c, 0x2c), // oiled walnut/cedar
        _ => trim,
    }
}

// -----------------------------------------------------------------------------
// Roofs and rooftop kit
// -----------------------------------------------------------------------------

fn rooftop_kit(d: &Design, v: &Vol, light: &Light, sprite: &mut Sprite, ox: f32, oy: f32) {
    if !v.main {
        return;
    }
    let (w, dd) = (v.x1 - v.x0, v.y1 - v.y0);
    let z = v.z1 + 2;
    let k = scale_pick(1.0f32, 2.2);
    let kz = |n: i32| ((n as f32) * k).round() as i32;
    let metal = color::surf(pal::METAL_STEEL_DARK, light, FACE_L);
    match d.top {
        // A venue deck is drawn by `rooftop::draw` before this is reached.
        super::Top::VenueDeck => {}
        super::Top::WaterTank => {
            let (tx0, ty0) = (v.x0 + w * 0.52, v.y0 + dd * 0.22);
            let (tx1, ty1) = (tx0 + w * 0.28, ty0 + dd * 0.30);
            for &(lx, ly) in &[(tx0, ty0), (tx1, ty0), (tx0, ty1), (tx1, ty1)] {
                let (ax, ay) = project(lx, ly, z as f32, ox, oy);
                let (bx, by) = project(lx, ly, (z + kz(4)) as f32, ox, oy);
                geom::draw_line(sprite, ax as i32, ay as i32, bx as i32, by as i32, metal, (z + kz(4)) as u16);
            }
            sprite.on_surface(render::snow::EQUIP_SIDE);
            let (lf, rf) = box_faces(tx0, ty0, tx1, ty1, z + kz(4), z + kz(10), ox, oy);
            let tank_c = if d.variant_id % 2 == 0 { pal::ROOF_CEDAR_SHAKE } else { pal::METAL_WHITE };
            lf.fill(sprite, color::surf(tank_c, light, FACE_L));
            rf.fill(sprite, color::surf(color::shade(tank_c, 0.8), light, FACE_R));
            let lid = box_top(tx0, ty0, tx1, ty1, z + kz(11), ox, oy);
            sprite.on_surface(render::snow::EQUIP_TOP);
            lid.fill(sprite, color::surf(color::shade(tank_c, 1.08), light, FACE_TOP));
            sprite.on_surface(render::snow::NONE);
            // Companion vent stack on left side.
            let (vx0, vy0) = (v.x0 + w * 0.18, v.y0 + dd * 0.26);
            let (vl, vr) = box_faces(vx0, vy0, vx0 + w * 0.18, vy0 + dd * 0.18, z, z + kz(4), ox, oy);
            vl.fill(sprite, metal);
            vr.fill(sprite, color::surf(pal::METAL_STEEL_DARK, light, FACE_R));
        }
        super::Top::RoofGarden => {
            // Timber deck + framed planter boxes + clustered shrubs & blossoms (never a bare slab).
            let (gx0, gy0, gx1, gy1) = (v.x0 + w * 0.14, v.y0 + dd * 0.18, v.x1 - w * 0.14, v.y1 - dd * 0.22);
            let deck = box_top(gx0, gy0, gx1, gy1, z + 1, ox, oy);
            let timber = color::surf(rgb(0x88, 0x62, 0x42), light, FACE_TOP);
            let paver = color::surf(rgb(0xa4, 0x98, 0x86), light, FACE_TOP);
            let border = color::surf(rgb(0x62, 0x46, 0x30), light, FACE_R);
            deck.paint(sprite, &mut |u, pv, _x, _y| {
                let is_planked = (u + pv) % 4 != 0;
                let c = if d.variant_id % 2 == 0 {
                    if is_planked { timber } else { border }
                } else if (u / 5 + pv / 5) % 2 == 0 {
                    paver
                } else {
                    timber
                };
                Some((c, (z + 1) as u16))
            });
            // Two raised planting beds with mixed greens and bright blooms.
            let (pl0, pl1) = (gx0 + (gx1 - gx0) * 0.10, gx0 + (gx1 - gx0) * 0.44);
            let (pr0, pr1) = (gx0 + (gx1 - gx0) * 0.56, gx0 + (gx1 - gx0) * 0.90);
            for (k, (bx0, bx1)) in [(pl0, pl1), (pr0, pr1)].into_iter().enumerate() {
                let (bl, br) = box_faces(bx0, gy0 + (gy1 - gy0) * 0.16, bx1, gy1 - (gy1 - gy0) * 0.16, z + 1, z + kz(3), ox, oy);
                bl.fill(sprite, border);
                br.fill(sprite, border);
                let soil_top = box_top(bx0, gy0 + (gy1 - gy0) * 0.16, bx1, gy1 - (gy1 - gy0) * 0.16, z + kz(3), ox, oy);
                sprite.on_surface(render::snow::FOLIAGE);
                let green_a = color::surf(pal::FOLIAGE_GREEN, light, FACE_TOP);
                let green_b = color::surf(rgb(0x46, 0x82, 0x38), light, FACE_TOP);
                let bloom_c = color::surf(
                    if (d.variant_id as usize + k) % 2 == 0 { pal::FLOWER_RED } else { rgb(0xe6, 0xb8, 0x3c) },
                    light,
                    FACE_TOP,
                );
                soil_top.paint(sprite, &mut |pu, pv, _x, _y| {
                    let h = color::hash_seed(d.seed, (pu * 13 + pv * 29 + k as i32 * 7) as u32);
                    let c = if h % 11 == 0 { bloom_c } else if h % 3 == 0 { green_b } else { green_a };
                    Some((c, (z + kz(3)) as u16))
                });
                sprite.on_surface(render::snow::NONE);
            }
        }
        super::Top::AntennaCluster => {
            let (sx, sy) = (v.x0 + w * 0.28, v.y0 + dd * 0.30);
            let (sl, sr) = box_faces(sx, sy, sx + w * 0.32, sy + dd * 0.26, z, z + kz(5), ox, oy);
            sl.fill(sprite, color::surf(pal::CONCRETE_LIGHT, light, FACE_L));
            sr.fill(sprite, color::surf(pal::CONCRETE_GREY, light, FACE_R));
            for (kk, fx) in [0.24f32, 0.56, 0.78].iter().enumerate() {
                if kk < 2 || d.variant_id % 2 == 0 {
                    parts::spire_needle(sprite, light, v.x0 + w * fx, v.y0 + dd * (0.28 + 0.1 * kk as f32), z, kz(8 + 4 * kk as i32), ox, oy);
                }
            }
        }
        super::Top::CoolingTowers => {
            let (oxr, oyr) = project(v.x0, v.y0, 0.0, ox, oy);
            let cap_h = (d.z_crown - v.z1 - 1).clamp(2, kz(7));
            parts::draw_seed_rooftop_elements_capped(sprite, light, w, dd, v.z1, cap_h, d.seed ^ 0xA5, oxr, oyr);
        }
        super::Top::Helipad => {
            let pad = box_top(v.x0 + w * 0.12, v.y0 + dd * 0.15, v.x1 - w * 0.12, v.y1 - dd * 0.2, z + 1, ox, oy);
            pad.paint(sprite, &mut |u, v2, _x, _y| {
                let border = u <= 1 || v2 <= 1;
                let c = if border { pal::METAL_WHITE } else { pal::ASPHALT };
                Some((color::surf(c, light, FACE_TOP), (z + 1) as u16))
            });
        }
        super::Top::LightBox => {
            let (lf, rf) = box_faces(v.x0 + w * 0.2, v.y0 + dd * 0.2, v.x0 + w * 0.62, v.y0 + dd * 0.45, z, z + kz(7), ox, oy);
            lf.fill(sprite, color::surf(pal::METAL_STEEL_DARK, light, FACE_L));
            rf.fill(sprite, color::surf(color::shade(pal::METAL_STEEL_DARK, 0.84), light, FACE_R));
            if light.night > 0.1 {
                let glow = parts::emissive(color::shade(rgb(0xff, 0xf0, 0xdc), 0.55 + 0.45 * light.night));
                lf.paint(sprite, &mut |u, v2, _x, _y| (u > 1 && v2 > 1).then_some((glow, (z + kz(7)) as u16)));
            }
        }
        _ => {
            let (oxr, oyr) = project(v.x0, v.y0, 0.0, ox, oy);
            let cap_h = (d.z_crown - v.z1 - 1).clamp(2, kz(7));
            parts::draw_seed_rooftop_elements_capped(sprite, light, w, dd, v.z1, cap_h, d.seed, oxr, oyr);
        }
    }
    // A civic building may keep a small flag (D59: invented, no real flag).
    if d.family == Family::Civic {
        let fx = v.x0 + w * 0.82;
        let fy = v.y0 + dd * 0.2;
        let (px, py) = project(fx, fy, (v.z1 + 2) as f32, ox, oy);
        let pole = color::surf(pal::TRIM_WHITE, light, FACE_L);
        let pole_h = scale_pick(13, 40);
        geom::draw_line(sprite, px as i32, py as i32, px as i32, py as i32 - pole_h, pole, (v.z1 + pole_h + 2) as u16);
        let flag = color::surf(rgb(0x9c, 0x3a, 0x32), light, FACE_TOP);
        let (fw, fh) = scale_pick((4, 3), (13, 8));
        for k in 0..fw {
            for j in 0..fh {
                sprite.set_pixel(px as i32 + 1 + k, py as i32 - pole_h + j, flag, (v.z1 + pole_h + 2) as u16);
            }
        }
    }
}

/// A works' sawtooth: the shed roof repeated across the span, with a glazed
/// clerestory on the tall face — the shape every mill and shed has.
#[allow(clippy::too_many_arguments)]
fn sawtooth(d: &Design, v: &Vol, light: &Light, sprite: &mut Sprite, ox: f32, oy: f32, wall: Color) {
    let n = 3;
    let depth = (v.y1 - v.y0) / n as f32;
    let rise = (d.z_crown - v.z1).max(3);
    let metal = roofs::roof_colour(d);
    for k in 0..n {
        let y0 = v.y0 + depth * k as f32;
        let y1 = y0 + depth;
        let z = v.z1;
        let zr = z + rise;
        let p = |x: f32, y: f32, zz: i32| project(x, y, zz as f32, ox, oy);
        // The slope rises to the back of each tooth. B76 r3: a steep sawtooth
        // sheds almost all of its snow.
        sprite.on_surface(render::snow::SLOPE_STEEP);
        let sl = [p(v.x0, y1, zr), p(v.x1, y1, zr), p(v.x1, y0, z), p(v.x0, y0, z)];
        fill_polygon(sprite, &sl, color::surf(color::shade(metal, 1.0), light, FACE_TOP), zr as u16);
        sprite.on_surface(render::snow::NONE);
        // The clerestory: a glazed strip on the tall face.
        let band = [p(v.x0, y1, z + rise - scale_pick(2, 4)), p(v.x1, y1, z + rise - scale_pick(2, 4)), p(v.x1, y1, z + scale_pick(1, 3)), p(v.x0, y1, z + scale_pick(1, 3))];
        let glass = color::surf(color::mix(pal::GLASS_DARK, pal::GLASS_REFLECTIVE, if light.is_night { 0.2 } else { 0.6 }), light, FACE_L);
        fill_polygon(sprite, &band, glass, (z + rise) as u16);
        if k == 0 {
            // The gable end of the works, so the teeth do not float.
            let tri = [p(v.x1, v.y0, z), p(v.x1, v.y1, z), p(v.x1, y1, zr)];
            fill_polygon(sprite, &tri, color::surf(color::shade(wall, 0.9), light, FACE_R), zr as u16);
        }
    }
}

// -----------------------------------------------------------------------------
// Features
// -----------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn features(
    spec: &BuildingSpec,
    d: &Design,
    light: &Light,
    sprite: &mut Sprite,
    ox: f32,
    oy: f32,
    wall: Color,
    trim: Color,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
) {
    // The front volume: the porch, the bay and the chimney belong to it.
    let fronts = volumes(d, x0, y0, x1, y1);
    let fv = fronts.iter().find(|v| v.front).copied().unwrap_or(fronts[0]);
    let dspec = if d.family == Family::House {
        map::driveways::DrivewaySpec::decode(d.driveway)
    } else {
        map::driveways::DrivewaySpec::default()
    };
    let drive_layout = if d.family == Family::House && dspec.has_driveway() {
        map::driveways::layout(d.bw as i32, d.bd as i32, d.front, dspec)
    } else {
        None
    };

    // The porch / stoop / veranda, on the front face of the street volume.
    if d.porch > 0 && d.family == Family::House {
        if drive_layout.is_some() {
            match d.front % 4 {
                0 => porch_x(d, light, sprite, ox, oy, fv.y0, fv.x1, fv.y1, wall, trim),
                1 => porch(d, light, sprite, ox, oy, fv.x0, fv.y1, fv.x1, wall, trim),
                _ => {}
            }
        } else {
            porch(d, light, sprite, ox, oy, fv.x0, fv.y1, fv.x1, wall, trim);
        }
    }
    // B173: Garage or carport at the head of the house driveway (or legacy side garage).
    if let Some(lay) = drive_layout {
        if let Some(sr) = lay.shelter_rect {
            let f = map::carplaces::Frame::new(0, 0, d.bw as i32, d.bd as i32, d.front);
            let (gx0, gy0, gx1, gy1) = map::driveways::rect_to_world(&f, sr);
            let saved_roof = sprite.roof;
            match dspec.shelter {
                map::driveways::Shelter::Garage => {
                    garage_oriented(d, light, sprite, ox, oy, gx0, gy0, gx1, gy1, d.floor, wall, trim, d.front, dspec.two_car);
                }
                map::driveways::Shelter::Carport => {
                    carport_oriented(d, light, sprite, ox, oy, gx0, gy0, gx1, gy1, trim);
                }
                map::driveways::Shelter::Pad => {}
            }
            sprite.roof = saved_roof;
        }
    } else if d.family == Family::House && d.garage > 0 {
        let room = x0 - 0.05;
        let gw = (d.w * 0.44).clamp(0.34, 0.95).min(room);
        if gw >= 0.32 {
            let saved_roof = sprite.roof;
            let gx = (x0 - gw - 0.04).max(0.03);
            let gy = (fv.y1 - d.d * 0.55).max(y0);
            garage(d, light, sprite, ox, oy, gx, gy, gw, d.floor, wall, trim, d.garage == 1);
            sprite.roof = saved_roof;
        }
    }
    // A bay window on the front.
    if d.bay == 1 && (!dspec.has_driveway() || d.front % 4 == 1) {
        bay_window(d, light, sprite, ox, oy, fv.x0, fv.y1, fv.x1, wall, trim);
    }
    // Dormers in the near roof slope, bounded inside the roof pitch height.
    if d.dormers > 0 && !matches!(d.roof, RoofForm::Flat | RoofForm::Shed) {
        let max_roof_h = (d.z_crown as i32 - fv.z1).max(6);
        let h = if is_real() {
            ((max_roof_h - 4) / 2).clamp(6, 11)
        } else {
            ((max_roof_h - 2) / 2).clamp(3, 6)
        };
        let n = d.dormers as i32;
        for k in 0..n {
            let f = (k as f32 + 0.5) / n as f32;
            let cx = fv.x0 + (fv.x1 - fv.x0) * (0.28 + 0.44 * f);
            let z_eave = fv.z1;
            roofs::dormer(d, light, sprite, ox, oy, cx, fv.y1 - 0.08, z_eave, h, wall);
        }
    }
    // A works' chimney is a tall thin stack, not a house chimney.
    if d.family == Family::Industrial && d.chimney > 0 {
        let sx = fv.x1 - (fv.x1 - fv.x0) * 0.18;
        let sy = fv.y0 + (fv.y1 - fv.y0) * 0.16;
        let z = fv.z1;
        let h = vy(render::industry::stack_height(d.chimney));
        // B76 r3: a stack is a vertical face — no snow lies on it, only on its
        // cap, and it pokes out of the load instead of wearing a hat.
        sprite.on_surface(render::snow::EQUIP_SIDE);
        let (lf, rf) = box_faces(sx - 0.10, sy, sx + 0.10, sy + 0.20, z - vy(6), z + h, ox, oy);
        // B165: stacks are not all red brick: clinker, buff, concrete, steel.
        let stack_c = match color::hash_seed(d.seed, 0x5C) % 5 {
            0 | 1 => pal::BRICK_RED,
            2 => pal::BRICK_DARK_CLINKER,
            3 => pal::CONCRETE_LIGHT,
            _ => pal::METAL_STEEL_DARK,
        };
        let brick = color::surf(stack_c, light, FACE_L);
        lf.fill(sprite, brick);
        rf.fill(sprite, color::surf(color::shade(stack_c, 0.8), light, FACE_R));
        for k in [vy(8), vy(20)].into_iter().filter(|k| *k + vy(3) < h) {
            let (cl, cr) = box_faces(sx - 0.12, sy - 0.01, sx + 0.12, sy + 0.21, z + k, z + k + vy(2), ox, oy);
            cl.fill(sprite, color::surf(pal::BRICK_DARK_CLINKER, light, FACE_L));
            cr.fill(sprite, color::surf(color::shade(pal::BRICK_DARK_CLINKER, 0.8), light, FACE_R));
        }
        let cap = box_top(sx - 0.13, sy - 0.02, sx + 0.13, sy + 0.22, z + h + 1, ox, oy);
        sprite.on_surface(render::snow::EQUIP_TOP);
        cap.fill(sprite, color::surf(pal::BRICK_DARK_CLINKER, light, FACE_TOP));
        sprite.on_surface(render::snow::NONE);
    }
    // The chimney: on the roof's own ridge, so it pierces the slope.
    if d.chimney > 0 && d.family != Family::Industrial {
        let h = vy(if d.chimney == 2 { 13 } else { 7 });
        let cx = fv.x0 + (fv.x1 - fv.x0) * (0.55 + 0.2 * color::hash01(d.seed as i32, 0x71));
        let cy = fv.y0 + (fv.y1 - fv.y0) * 0.5;
        let z = fv.z1 + ((d.z_crown - fv.z1) as f32 * 0.5) as i32;
        let brick = if d.finish == Finish::Stone { pal::STONE_GRANITE } else { pal::BRICK_RED };
        roofs::chimney(d, light, sprite, ox, oy, cx, cy, z, h, d.chimney == 2, brick);
    }
    // Architectural ornaments: quoins, cornices, balconies, stepped gables, pergolas, porticoes.
    draw_ornaments(d, light, sprite, ox, oy, wall, trim, &fv);
    // A shop's awning over the front.
    if d.base == super::Base::ShopFront {
        awning(d, light, sprite, ox, oy, x0, y1, x1, trim);
    }
    match d.family {
        Family::Industrial => works(spec, d, light, sprite, ox, oy, x0, y0, x1, y1, wall),
        Family::Civic => civic(d, light, sprite, ox, oy, x0, y0, x1, y1, wall, trim),
        _ => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_ornaments(
    d: &Design,
    light: &Light,
    sprite: &mut Sprite,
    ox: f32,
    oy: f32,
    wall: Color,
    trim: Color,
    fv: &Vol,
) {
    let w = fv.x1 - fv.x0;
    match d.ornament {
        Ornament::Quoins => {
            // Alternating masonry corner blocks at the front corners.
            let qh = scale_pick(4, 7);
            let qw = 0.09f32.min(w * 0.14);
            let c_a = color::surf(color::shade(trim, 0.96), light, FACE_L);
            let c_b = color::surf(color::shade(trim, 0.84), light, FACE_R);
            let mut z = fv.z0 + 2;
            let mut step = 0;
            while z + qh < fv.z1 - 2 {
                let b_w = if step % 2 == 0 { qw } else { qw * 0.65 };
                let (ql, qr) = box_faces(fv.x1 - b_w, fv.y1 - 0.02, fv.x1, fv.y1, z, z + qh - 1, ox, oy);
                ql.fill(sprite, c_a);
                qr.fill(sprite, c_b);
                z += qh + 1;
                step += 1;
            }
        }
        Ornament::Cornice => {
            // Projecting dentil / frieze band just under the eaves.
            let ch = scale_pick(2, 5);
            let cz = (fv.z1 - ch).max(fv.z0 + 2);
            let ext = 0.02f32;
            let (cl, cr) = box_faces(
                (fv.x0 - ext).max(0.01),
                (fv.y0 - ext).max(0.01),
                (fv.x1 + ext).min(d.bw - 0.01),
                (fv.y1 + ext).min(d.bd - 0.01),
                cz,
                fv.z1,
                ox,
                oy,
            );
            cl.fill(sprite, color::surf(color::shade(trim, 0.98), light, FACE_L));
            cr.fill(sprite, color::surf(color::shade(trim, 0.85), light, FACE_R));
        }
        Ornament::Balconies => {
            // Contrasting cantilevered balconies on upper storeys of blocks/townhouses.
            let floor = d.floor.max(8);
            let floors = ((fv.z1 - fv.z0) / floor).max(1);
            let bw = (w * 0.34).clamp(0.24, 0.65);
            let bx0 = fv.x0 + (w - bw) * 0.5;
            let bx1 = bx0 + bw;
            let proj = 0.10f32.min((d.bd - fv.y1).max(0.0));
            if proj >= 0.04 {
                let deck_c = color::surf(trim, light, FACE_TOP);
                let rail_c = color::surf(pal::METAL_STEEL_DARK, light, FACE_R);
                let start = if d.z_podium > 0 { 1 } else { 1 };
                for f in start..floors {
                    let bz = fv.z0 + f * floor + 2;
                    if bz + 8 >= fv.z1 {
                        break;
                    }
                    let top = box_top(bx0, fv.y1, bx1, fv.y1 + proj, bz, ox, oy);
                    top.fill(sprite, deck_c);
                    let (rl, rr) = box_faces(bx0, fv.y1 + proj - 0.01, bx1, fv.y1 + proj, bz, bz + scale_pick(3, 6), ox, oy);
                    rl.fill(sprite, rail_c);
                    rr.fill(sprite, rail_c);
                }
            }
        }
        Ornament::StepGable if matches!(d.roof, RoofForm::Gable | RoofForm::GableCross) => {
            // Crow-stepped front parapet rises cleanly up the front gable triangle.
            let cx = (fv.x0 + fv.x1) * 0.5;
            let span = (fv.x1 - fv.x0) * 0.36;
            let max_h = (d.z_crown - fv.z1).max(4);
            for s in 0..3 {
                let frac = 1.0 - s as f32 * 0.30;
                let z0 = fv.z1 + (max_h * s / 3);
                let z1 = fv.z1 + (max_h * (s + 1) / 3).max(2);
                let (sl, sr) = box_faces(
                    cx - span * frac,
                    fv.y1 - 0.03,
                    cx + span * frac,
                    fv.y1,
                    z0,
                    z1,
                    ox,
                    oy,
                );
                sl.fill(sprite, color::surf(wall, light, FACE_L));
                sr.fill(sprite, color::surf(trim, light, FACE_R));
            }
        }
        Ornament::Pergola => {
            // Light timber pergola beam over front garden edge.
            let py = (fv.y1 + 0.14).min(d.bd - 0.03);
            if py > fv.y1 + 0.05 {
                let ph = scale_pick(8, 20).min(fv.z1);
                let timber = color::surf(rgb(0x88, 0x5c, 0x38), light, FACE_TOP);
                let px0 = fv.x0 + w * 0.15;
                let px1 = fv.x0 + w * 0.55;
                let (ax, ay) = project(px0, py, ph as f32, ox, oy);
                let (bx, by) = project(px1, py, ph as f32, ox, oy);
                geom::draw_line(sprite, ax as i32, ay as i32, bx as i32, by as i32, timber, ph as u16);
                for rx in [px0, px1] {
                    let (p0x, p0y) = project(rx, py, 0.0, ox, oy);
                    let (p1x, p1y) = project(rx, py, ph as f32, ox, oy);
                    geom::draw_line(sprite, p0x as i32, p0y as i32, p1x as i32, p1y as i32, timber, ph as u16);
                }
            }
        }
        Ornament::Portico if d.family != Family::Civic => {
            // Crisp columned doorway pediment frame on residential front wall.
            let cx = (fv.x0 + fv.x1) * 0.5;
            let ph = scale_pick(10, 26).min(fv.z1 - 2);
            let py = (fv.y1 + 0.06).min(d.bd - 0.02);
            let top = box_top(cx - 0.16, fv.y1, cx + 0.16, py, ph, ox, oy);
            top.fill(sprite, color::surf(trim, light, FACE_TOP));
        }
        Ornament::Turret if fv.z1 + 6 <= d.z_crown => {
            // Small copper/slate turret finial near the front-right corner.
            let tx = fv.x1 - 0.14;
            let ty = fv.y1 - 0.14;
            parts::spire_needle(sprite, light, tx, ty, fv.z1, scale_pick(6, 14).min(d.z_crown - fv.z1 + 4), ox, oy);
        }
        _ => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn porch(d: &Design, light: &Light, sprite: &mut Sprite, ox: f32, oy: f32, x0: f32, y1: f32, x1: f32, _wall: Color, trim: Color) {
    let wide = d.porch >= 3;
    let w = if wide { (x1 - x0) * 0.9 } else { (x1 - x0) * 0.40 };
    let px0 = x0 + ((x1 - x0) - w) * 0.5;
    let px1 = px0 + w;
    let depth = if wide { 0.30 } else { 0.22 };
    // B109: a stoop is a step or two (0.3 m up), a porch roof stands at 2.4 m.
    let (dz, ph) = if is_real() {
        (if d.porch == 1 { 3 } else { 5 }, if d.porch == 1 { 3 } else { 22 })
    } else {
        (1, if d.porch == 1 { 1 } else { 5 })
    };
    let py0 = y1 - 0.02;
    let py1 = y1 + depth;
    if d.porch >= 2 {
        let deck = box_top(px0, py0, px1, py1, dz, ox, oy);
        deck.fill(sprite, color::surf(color::shade(pal::CONCRETE_DRIVE, 0.96), light, FACE_TOP));
    }
    // Steps for a stoop, posts and a little roof for a porch or veranda.
    let post = color::surf(trim, light, FACE_L);
    for &lx in &[px0 + 0.04, px1 - 0.04] {
        let (ax, ay) = project(lx, py1 - 0.04, dz as f32, ox, oy);
        let (bx, by) = project(lx, py1 - 0.04, (dz + ph) as f32, ox, oy);
        geom::draw_line(sprite, ax as i32, ay as i32, bx as i32, by as i32, post, (dz + ph) as u16);
    }
    if d.porch >= 2 {
        let roof_c = color::surf(color::shade(roofs::roof_colour(d), 0.96), light, FACE_TOP);
        let (rl, _rr) = box_faces(px0 - 0.02, py0, px1 + 0.02, py1, dz + ph, dz + ph + vy(1) + 1, ox, oy);
        rl.fill(sprite, roof_c);
        let top = box_top(px0 - 0.02, py0, px1 + 0.02, py1, dz + ph + vy(1) + 1, ox, oy);
        top.fill(sprite, roof_c);
    }
    if d.porch >= 3 {
        // A veranda rail along the deck's edge.
        let rail = color::surf(trim, light, FACE_R);
        let rail_h = scale_pick(2, 10);
        let (rl, rr) = box_faces(px0, py1 - 0.03, px1, py1, dz, dz + ph.min(rail_h), ox, oy);
        for q in [rl, rr] {
            q.paint(sprite, &mut |u, v, _x, _y| {
                (u % scale_pick(2, 4) == 0 || v == 0).then_some((rail, (dz + ph.min(rail_h) - v) as u16))
            });
        }
    }
}

fn porch_x(d: &Design, light: &Light, sprite: &mut Sprite, ox: f32, oy: f32, y0: f32, x1: f32, y1: f32, _wall: Color, trim: Color) {
    let wide = d.porch >= 3;
    let w = if wide { (y1 - y0) * 0.85 } else { (y1 - y0) * 0.40 };
    let py0 = y0 + ((y1 - y0) - w) * 0.5;
    let py1 = py0 + w;
    let depth = if wide { 0.26 } else { 0.18 };
    let (dz, ph) = if is_real() {
        (if d.porch == 1 { 3 } else { 5 }, if d.porch == 1 { 3 } else { 22 })
    } else {
        (1, if d.porch == 1 { 1 } else { 5 })
    };
    let px0 = x1 - 0.02;
    let px1 = x1 + depth;
    if d.porch >= 2 {
        let deck = box_top(px0, py0, px1, py1, dz, ox, oy);
        deck.fill(sprite, color::surf(color::shade(pal::CONCRETE_DRIVE, 0.96), light, FACE_TOP));
    }
    let post = color::surf(trim, light, FACE_R);
    for &ly in &[py0 + 0.04, py1 - 0.04] {
        let (ax, ay) = project(px1 - 0.04, ly, dz as f32, ox, oy);
        let (bx, by) = project(px1 - 0.04, ly, (dz + ph) as f32, ox, oy);
        geom::draw_line(sprite, ax as i32, ay as i32, bx as i32, by as i32, post, (dz + ph) as u16);
    }
    if d.porch >= 2 {
        let roof_c = color::surf(color::shade(roofs::roof_colour(d), 0.96), light, FACE_TOP);
        let (_rl, rr) = box_faces(px0, py0 - 0.02, px1, py1 + 0.02, dz + ph, dz + ph + vy(1) + 1, ox, oy);
        rr.fill(sprite, roof_c);
        let top = box_top(px0, py0 - 0.02, px1, py1 + 0.02, dz + ph + vy(1) + 1, ox, oy);
        top.fill(sprite, roof_c);
    }
}

#[allow(clippy::too_many_arguments)]
fn garage_oriented(
    d: &Design,
    light: &Light,
    sprite: &mut Sprite,
    ox: f32,
    oy: f32,
    gx0: f32,
    gy0: f32,
    gx1: f32,
    gy1: f32,
    floor: i32,
    wall: Color,
    trim: Color,
    front: u8,
    two_car: bool,
) {
    let gh = if is_real() { 26 } else { (floor + 2).min(15) };
    let door_h = if is_real() { 20 } else { floor + 2 };
    let (lf, rf) = box_faces(gx0, gy0, gx1, gy1, 0, gh, ox, oy);
    clad(d, &lf, sprite, light, wall, FACE_L);
    clad(d, &rf, sprite, light, wall, FACE_R);
    // Draw sectional garage door on the street-facing visible wall (FACE_R for front=0, FACE_L for front=1).
    // Streets at -x / -y face away from the camera: the door would be hidden, so
    // the garage there is side-loaded and its door sits on the visible flank
    // (the +t side), still opening onto the drive's apron (B173 round 2).
    let door_face = match front % 4 {
        0 => Some((&rf, FACE_R)),
        1 => Some((&lf, FACE_L)),
        2 => Some((&lf, FACE_L)),
        _ => Some((&rf, FACE_R)),
    };
    if let Some((df, side)) = door_face {
        let door_c = color::surf(pal::TRIM_CREAM, light, side);
        let len = df.top_len();
        df.paint(sprite, &mut |u, v, _x, _y| {
            if v >= gh - door_h && u > 2 && u < len - 3 {
                let centre_post = two_car && (u - len / 2).abs() <= 1;
                if centre_post {
                    return Some((color::surf(trim, light, side), (gh - v) as u16));
                }
                let panel = v % scale_pick(3, 5) == 0;
                let top_lite = is_real() && v >= gh - door_h + 2 && v <= gh - door_h + 4
                    && ((u > 4 && u < len / 2 - 3) || (u > len / 2 + 3 && u < len - 5))
                    && (u % 4 != 0);
                let col = if top_lite {
                    if light.is_night {
                        0xFE_FF_D2_7E
                    } else {
                        color::surf(rgb(0x4a, 0x62, 0x7a), light, side)
                    }
                } else if panel {
                    color::shade(door_c, 0.85)
                } else {
                    door_c
                };
                Some((col, (gh - v) as u16))
            } else {
                None
            }
        });
        // Small warm coach sconce light beside the garage door at dusk/night.
        if light.night > 0.25 && is_real() {
            let (lx, ly) = if matches!(front % 4, 0 | 3) {
                (gx1 + 0.01, gy0 + 0.08)
            } else {
                (gx0 + 0.08, gy1 + 0.01)
            };
            let (sx, sy) = project(lx, ly, (gh - 8) as f32, ox, oy);
            sprite.set_pixel(sx as i32, sy as i32, 0xFE_FF_DC_8A, gh as u16);
            sprite.set_pixel(sx as i32, sy as i32 + 1, 0xFE_FF_C2_64, gh as u16);
        }
    }
    let rise = (gh as f32 * 0.35) as i32;
    roofs::draw(d, light, sprite, ox, oy, gx0, gy0, gx1, gy1, gh, rise, wall);
    parts::corner_seam(sprite, light, gx1, gy1, 0, gh, trim, ox, oy);
}

#[allow(clippy::too_many_arguments)]
fn carport_oriented(
    d: &Design,
    light: &Light,
    sprite: &mut Sprite,
    ox: f32,
    oy: f32,
    cx0: f32,
    cy0: f32,
    cx1: f32,
    cy1: f32,
    trim: Color,
) {
    let ch = if is_real() { 23 } else { 11 };
    let post_c_l = color::surf(color::shade(trim, 0.86), light, FACE_L);
    let post_c_r = color::surf(color::shade(trim, 0.72), light, FACE_R);
    for &(px, py) in &[
        (cx0 + 0.03, cy0 + 0.03),
        (cx1 - 0.03, cy0 + 0.03),
        (cx0 + 0.03, cy1 - 0.03),
        (cx1 - 0.03, cy1 - 0.03),
    ] {
        let (ax, ay) = project(px, py, 0.0, ox, oy);
        let (bx, by) = project(px, py, ch as f32, ox, oy);
        geom::draw_line(sprite, ax as i32, ay as i32, bx as i32, by as i32, post_c_l, ch as u16);
        geom::draw_line(sprite, ax as i32 + 1, ay as i32, bx as i32 + 1, by as i32, post_c_r, ch as u16);
    }
    let roof_h = scale_pick(2, 4);
    let (fl, fr) = box_faces(cx0, cy0, cx1, cy1, ch, ch + roof_h, ox, oy);
    fl.fill(sprite, color::surf(trim, light, FACE_L));
    fr.fill(sprite, color::surf(color::shade(trim, 0.82), light, FACE_R));
    sprite.on_surface(render::snow::FLAT);
    let top = box_top(cx0 - 0.02, cy0 - 0.02, cx1 + 0.02, cy1 + 0.02, ch + roof_h, ox, oy);
    let roof_c = color::surf(color::shade(roofs::roof_colour(d), 1.02), light, FACE_TOP);
    top.fill(sprite, roof_c);
    sprite.on_surface(render::snow::NONE);
}

fn garage(d: &Design, light: &Light, sprite: &mut Sprite, ox: f32, oy: f32, gx: f32, gy: f32, gw: f32, floor: i32, wall: Color, trim: Color, attached: bool) {
    let gh = if is_real() { 27 } else { (floor + 2).min(15) };
    let door_h = if is_real() { 21 } else { floor + 2 };
    let gd = (gw * 0.9).min(0.9);
    let (lf, rf) = box_faces(gx, gy, gx + gw, gy + gd, 0, gh, ox, oy);
    clad(d, &lf, sprite, light, wall, FACE_L);
    clad(d, &rf, sprite, light, wall, FACE_R);
    // The door: a wide roller door or two leaves, facing the drive.
    let door = color::surf(if attached { pal::TRIM_WHITE } else { pal::METAL_STEEL_DARK }, light, FACE_R);
    let len = rf.top_len();
    rf.paint(sprite, &mut |u, v, _x, _y| {
        if v >= gh - door_h && u > 2 && u < len - 3 {
            let panel = v % scale_pick(3, 6) == 0;
            Some((if panel { color::shade(door, 0.86) } else { door }, (gh - v) as u16))
        } else {
            None
        }
    });
    // Its roof: a shallow gable in the house's own covering.
    let rise = (gh as f32 * 0.35) as i32;
    roofs::draw(d, light, sprite, ox, oy, gx, gy, gx + gw, gy + gd, gh, rise, wall);
    parts::corner_seam(sprite, light, gx + gw, gy + gd, 0, gh, trim, ox, oy);
}

#[allow(clippy::too_many_arguments)]
fn bay_window(d: &Design, light: &Light, sprite: &mut Sprite, ox: f32, oy: f32, x0: f32, y1: f32, x1: f32, wall: Color, trim: Color) {
    let w = ((x1 - x0) * 0.28).clamp(0.3, 0.7);
    let bx = x0 + (x1 - x0) * 0.5 - w / 2.0;
    let z0 = d.floor - 3;
    let z1 = d.z_top - 2;
    let (lf, rf) = box_faces(bx, y1 - 0.04, bx + w, y1 + 0.14, z0, z1, ox, oy);
    clad(d, &lf, sprite, light, wall, FACE_L);
    clad(d, &rf, sprite, light, wall, FACE_R);
    let wo = WinOpts {
        w: (lf.top_len() - 3).clamp(3, scale_pick(8, 12)),
        h: (z1 - z0 - 4).clamp(3, scale_pick(8, 16)),
        frame: trim,
        sill: false,
        lintel: false,
        shutters: false,
        shutter_c: pal::SHUTTER_BLACK,
        seed: d.seed ^ 0x55,
        lit_p: 0.7,
    };
    parts::draw_window(&lf, sprite, light, 2, 2, wo, z1);
    let top = box_top(bx - 0.02, y1 - 0.04, bx + w + 0.02, y1 + 0.14, z1, ox, oy);
    top.fill(sprite, color::surf(color::shade(trim, 0.98), light, FACE_TOP));
    let _ = rf;
}

#[allow(clippy::too_many_arguments)]
fn awning(d: &Design, light: &Light, sprite: &mut Sprite, ox: f32, oy: f32, x0: f32, y1: f32, x1: f32, trim: Color) {
    // Rich striped canvas awning over ~85% of shop fronts, keeping lot bounds crisp.
    if color::hash_seed(d.seed, 0x500) % 100 >= 85 {
        return;
    }
    let e = 0.18f32.min((d.bd - y1 - 0.02).max(0.0));
    if e < 0.05 {
        return;
    }
    let (a, b) = match (color::hash_seed(d.seed, 0x501) as usize + d.variant_id as usize) % 10 {
        0 => (rgb(0xba, 0x36, 0x32), rgb(0xf2, 0xea, 0xd8)), // bistro red & cream
        1 => (rgb(0x28, 0x54, 0x86), rgb(0xee, 0xee, 0xf2)), // maritime blue & white
        2 => (rgb(0x28, 0x6c, 0x4a), rgb(0xf0, 0xeb, 0xd8)), // emerald & cream
        3 => (rgb(0xd4, 0x8e, 0x26), rgb(0x3a, 0x3c, 0x42)), // marigold & charcoal
        4 => (rgb(0x2c, 0x82, 0x8a), rgb(0xf2, 0xef, 0xe6)), // coastal turquoise & white
        5 => (rgb(0x88, 0x2a, 0x3c), rgb(0xeb, 0xd8, 0xc8)), // burgundy & sand
        6 => (rgb(0xc6, 0x5c, 0x38), rgb(0xf4, 0xe4, 0xc8)), // terracotta & cream
        7 => (rgb(0x32, 0x60, 0x44), rgb(0xdc, 0xb2, 0x4a)), // heritage green & gold
        8 => (rgb(0xd2, 0x62, 0x56), rgb(0xf2, 0xec, 0xe2)), // coral & ivory
        _ => (rgb(0x3e, 0x48, 0x76), rgb(0xc8, 0x5c, 0x48)), // indigo & rust
    };
    let span = (x1 - x0) * 0.72;
    let ax0 = x0 + ((x1 - x0) - span) * 0.5;
    let ax1 = ax0 + span;
    let z_top = d.z_podium.max(scale_pick(8, 22)) + 1;
    let p = |x: f32, y: f32, z: i32| project(x, y, z as f32, ox, oy);
    let drop = scale_pick(4, 9);
    let pts = [p(ax0, y1, z_top), p(ax1, y1, z_top), p(ax1, y1 + e, z_top - drop), p(ax0, y1 + e, z_top - drop)];
    let quad = Quad::new(pts[0], pts[1], pts[2], pts[3], z_top - drop, z_top);
    let stripe_w = scale_pick(3, 6);
    quad.paint(sprite, &mut |u, _v, _x, _y| {
        let c = if (u / stripe_w) % 2 == 0 { a } else { b };
        Some((color::surf(c, light, FACE_TOP), z_top as u16))
    });
    // Scalloped/striped valance drop.
    let (vl, vr) = box_faces(ax0, y1 + e - 0.02, ax1, y1 + e, z_top - drop - scale_pick(1, 3), z_top - drop, ox, oy);
    let v = color::surf(color::shade(a, 0.9), light, FACE_L);
    vl.fill(sprite, v);
    vr.fill(sprite, color::surf(color::shade(a, 0.78), light, FACE_R));
    let _ = trim;
}

#[allow(clippy::too_many_arguments)]
fn works(
    spec: &BuildingSpec,
    d: &Design,
    light: &Light,
    sprite: &mut Sprite,
    ox: f32,
    oy: f32,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    wall: Color,
) {
    // Roller doors on the loading side in varied industrial safety/enamel hues.
    let doors = if d.w > 1.6 { 2 + (d.variant_id % 2) as usize } else { 1 };
    let door_tint = match d.variant_id % 4 {
        0 => rgb(0x5a, 0x5e, 0x64),
        1 => rgb(0x3a, 0x5a, 0x6e),
        2 => rgb(0x7c, 0x48, 0x32),
        _ => rgb(0x4c, 0x5e, 0x4c),
    };
    let max_span = 0.72 / doors as f32;
    for k in 0..doors {
        let fx = 0.14 + (max_span + 0.06) * k as f32;
        if fx + 0.18 > 0.96 {
            break;
        }
        let (lf, _rf) = box_faces(x0 + (x1 - x0) * fx, y1 - 0.02, x0 + (x1 - x0) * (fx + 0.18), y1 + 0.04, 0, d.floor + 2, ox, oy);
        lf.paint(sprite, &mut |_u, v, _x, _y| {
            let rib = v % 2 == 0;
            let c = if rib { door_tint } else { color::shade(door_tint, 1.18) };
            Some((color::surf(c, light, FACE_L), (d.floor + 2 - v) as u16))
        });
    }
    let _ = (spec, wall, y0);
}

/// The works' silos: two cylinders on a plinth, with a domed cap and a seam band.
#[allow(clippy::too_many_arguments)]
fn silos(d: &Design, light: &Light, sprite: &mut Sprite, ox: f32, oy: f32, x0: f32, y0: f32, y1: f32) {
    if color::hash_seed(d.seed, 0x601) % 100 >= 55 {
        return;
    }
    let r = scale_pick(0.17f32, 0.24);
    let h = if is_real() { (d.z_top + 30).clamp(80, 150) } else { (d.z_top + 12).clamp(20, 40) };
    let mut cx = 0.08f32;
    for k in 0..2 {
        let cy = y0 + (y1 - y0) * (0.30 + 0.34 * k as f32);
        let (cxs, cys) = project(x0.max(0.0) + cx, cy, h as f32, ox, oy);
        let a = r * geom::hw() * std::f32::consts::SQRT_2;
        let b = r * geom::hh() * std::f32::consts::SQRT_2;
        for dx in -(a.ceil() as i32)..=(a.ceil() as i32) {
            let t = dx as f32 / a.max(1.0);
            let dy = b * (1.0 - (t * t).min(1.0)).sqrt();
            let shade = 0.76 + 0.30 * (-t * 0.5 + 0.5);
            for kk in 0..h {
                let seam = kk % scale_pick(9, 14) == 0;
                let c = if seam {
                    color::shade(pal::METAL_WHITE, shade * 0.82)
                } else {
                    color::shade(pal::METAL_WHITE, shade)
                };
                sprite.set_pixel(
                    cxs as i32 + dx,
                    (cys + dy) as i32 + kk,
                    color::surf(c, light, 1.0),
                    (h - kk) as u16,
                );
            }
            // The dome cap: a shallow arc over the cylinder's top.
            if dx.abs() < (a.ceil() as i32) - 1 {
                let cap = color::shade(pal::METAL_WHITE, 1.06);
                sprite.set_pixel(cxs as i32 + dx, (cys + dy) as i32 - 1, color::surf(cap, light, FACE_TOP), (h + 1) as u16);
            }
        }
        cx += 0.44;
    }
}

#[allow(clippy::too_many_arguments)]
fn civic(
    d: &Design,
    light: &Light,
    sprite: &mut Sprite,
    ox: f32,
    oy: f32,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    _wall: Color,
    _trim: Color,
) {
    // B268 (H258 02a/02b): any courtyard civic building (e.g. school) opens an
    // unroofed U-court toward the street; pave it with ashlar limestone flags at
    // ground depth so lot sand/grass never reads as a hole between arms.
    if d.plan == Plan::Courtyard {
        let (w, dd) = (x1 - x0, y1 - y0);
        let cy0 = y0 + dd * 0.585;
        if w > 0.5 && y1 - cy0 > 0.25 {
            let court = box_top(x0 + w * 0.185, cy0, x1 - w * 0.185, y1 - 0.02, 1, ox, oy);
            court.paint(sprite, &mut |u, v, _x, _y| {
                let f = if color::hash01(u / 5 + d.seed as i32, v / 4) > 0.62 {
                    1.04
                } else {
                    0.88
                };
                Some((color::surf(color::shade(pal::STONE_LIMESTONE, f), light, FACE_TOP), 1))
            });
        }
    }
    match d.civic {
        CivicKind::School => {
            // The hard court in front of the block: tarmac with painted lines,
            // inside a low fence.
            let y_top = y1 + 0.02;
            let y_bot = (d.bd - 0.03).min(y_top + (d.bd - y1) * 0.9);
            if y_bot - y_top > 0.3 {
                let yard = box_top(x0 + 0.04, y_top, x1 - 0.04, y_bot, 1, ox, oy);
                yard.fill(sprite, color::surf(rgb(0x6c, 0x70, 0x76), light, FACE_TOP));
                let line = color::surf(pal::TRIM_WHITE, light, FACE_TOP);
                for k in 0..3 {
                    let lx = x0 + (x1 - x0) * (0.22 + 0.28 * k as f32);
                    let q = box_top(lx, y_top + 0.04, lx + 0.02, y_bot - 0.04, 1, ox, oy);
                    q.fill(sprite, line);
                }
            }
        }
        CivicKind::FireStation => fire_station(d, light, sprite, ox, oy, x0, y0, x1, y1),
        CivicKind::Library | CivicKind::TownHall => {
            // A portico of columns, steps, a pediment, and (a town hall) a clock.
            let fronts = volumes(d, x0, y0, x1, y1);
            let fv = fronts.iter().find(|v| v.front).copied().unwrap_or(fronts[0]);
            let len = fv.x1 - fv.x0;
            let cx = fv.x0 + len * 0.5;
            let pw = (len * 0.5).min(1.4);
            let (px0, px1) = (cx - pw / 2.0, cx + pw / 2.0);
            let ph = fv.z1;
            // Steps.
            for k in 0..3 {
                let sy = fv.y1 + 0.05 + 0.06 * k as f32;
                let q = box_top(px0 - 0.1 + 0.03 * k as f32, sy, px1 + 0.1 - 0.03 * k as f32, sy + 0.06, 1 + k, ox, oy);
                q.fill(sprite, color::surf(color::shade(pal::STONE_LIMESTONE, 0.96), light, FACE_TOP));
            }
            // Columns and an entablature.
            let n = ((px1 - px0) / 0.24).floor().max(2.0) as i32;
            for k in 0..=n {
                let cxp = px0 + (px1 - px0) * (k as f32 / n as f32);
                let (a0, b0) = project(cxp, fv.y1 + 0.16, 3.0, ox, oy);
                let (a1, b1) = project(cxp, fv.y1 + 0.16, (ph - 2) as f32, ox, oy);
                geom::draw_line(sprite, a0 as i32, b0 as i32, a1 as i32, b1 as i32, color::surf(pal::STONE_LIMESTONE, light, FACE_L), ph as u16);
                let (c0, d0) = project(cxp + 0.02, fv.y1 + 0.18, 3.0, ox, oy);
                geom::draw_line(sprite, c0 as i32, d0 as i32, a1 as i32, b1 as i32, color::surf(color::shade(pal::STONE_LIMESTONE, 0.86), light, FACE_R), ph as u16);
            }
            let (el, er) = box_faces(px0 - 0.06, fv.y1 + 0.04, px1 + 0.06, fv.y1 + 0.2, ph - 2, ph + 1, ox, oy);
            let stone = color::surf(pal::STONE_LIMESTONE, light, FACE_L);
            el.fill(sprite, stone);
            er.fill(sprite, color::surf(color::shade(pal::STONE_LIMESTONE, 0.86), light, FACE_R));
            // The pediment B175 r2 dropped from the town hall ("read as a
            // see-through grey slab" over the eaves corner) — H258 02c caught
            // the library still wearing it, so both leave it out now: the
            // portico alone closes the front, and the facade stays solid to the
            // eye from the camera.
            if d.civic == CivicKind::TownHall {
                // B175 r2: an opaque clock face in a stone plaque set into the front wall, fully on
                // it, just under the eaves. (No pediment: it overlapped the roof and read as a
                // see-through grey slab.)
                let cr = scale_pick(2, 5);
                let pl = cr + scale_pick(1, 2);
                let zc = (ph - pl - scale_pick(2, 4)).max(cr + 2);
                let (ccx, ccy) = project(cx, fv.y1 + 0.02, zc as f32, ox, oy);
                let (ccx, ccy) = (ccx.round() as i32, ccy.round() as i32);
                let dep = (ph + 5) as u16;
                let plaque = color::surf(color::shade(pal::STONE_LIMESTONE, 0.92), light, FACE_L);
                for dy in -pl..=pl {
                    for dx in -pl..=pl {
                        sprite.set_pixel(ccx + dx, ccy + dy, plaque, dep);
                    }
                }
                for dy in -cr..=cr {
                    for dx in -cr..=cr {
                        if dx * dx + dy * dy <= cr * cr {
                            // A dark rim and a hand at noon on the big clock.
                            let rim = is_real() && dx * dx + dy * dy >= (cr - 1) * (cr - 1);
                            let hand = is_real() && dx == 0 && dy < 0;
                            let c = if rim || hand { rgb(0x3a, 0x34, 0x30) } else { rgb(0xf4, 0xf0, 0xdc) };
                            sprite.set_pixel(ccx + dx, ccy + dy, color::surf(c, light, FACE_L), dep + 1);
                        }
                    }
                }
            }
        }
        CivicKind::Hospital => {
            // The canopy over the ambulance bay.
            let cq = box_top(x0 + (x1 - x0) * 0.3, y1, x0 + (x1 - x0) * 0.7, y1 + 0.34, d.z_podium.max(scale_pick(9, 27)), ox, oy);
            cq.fill(sprite, color::surf(pal::METAL_WHITE, light, FACE_TOP));
        }
        CivicKind::Church => {
            // The spire on the tower volume (the tower itself is a volume).
            let tw = (d.w * 0.30).clamp(0.42, 0.95);
            let tx = x0 + 0.02;
            let ty = y0 + 0.02;
            let tz = d.z_top + vy(20);
            let p = |x: f32, y: f32, z: i32| project(x, y, z as f32, ox, oy);
            let apex = tz + vy(20);
            let t = [p(tx, ty, tz), p(tx + tw, ty, tz), p(tx + tw, ty + tw, tz), p(tx, ty + tw, tz)];
            fill_polygon(sprite, &[t[0], t[1], p(tx + tw / 2.0, ty + tw / 2.0, apex)], color::surf(color::shade(roofs::roof_colour(d), 1.0), light, FACE_TOP), apex as u16);
            fill_polygon(sprite, &[t[1], t[2], p(tx + tw / 2.0, ty + tw / 2.0, apex)], color::surf(color::shade(roofs::roof_colour(d), 0.84), light, FACE_R), apex as u16);
            fill_polygon(sprite, &[t[3], t[2], p(tx + tw / 2.0, ty + tw / 2.0, apex)], color::surf(color::shade(roofs::roof_colour(d), 0.72), light, FACE_L), apex as u16);
            // A cross.
            let (kx, ky) = project(tx + tw / 2.0, ty + tw / 2.0, (apex + 1) as f32, ox, oy);
            let cross = color::surf(pal::TRIM_WHITE, light, FACE_TOP);
            let ch = scale_pick(1, 4);
            for j in 0..=(2 + ch) {
                sprite.set_pixel(kx as i32, ky as i32 - 1 - j, cross, (apex + 4) as u16);
            }
            for dx in [-ch, -ch + 1, ch - 1, ch] {
                if dx != 0 {
                    sprite.set_pixel(kx as i32 + dx, ky as i32 - 1 - ch, cross, (apex + 3) as u16);
                }
            }
        }
        CivicKind::None => {}
    }
}

/// Close single-pixel pinholes inside a drawn silhouette (H32's rule, and the
/// catalogue's own "no dropout" test).
pub(crate) fn close_pinpricks(sprite: &mut Sprite) {
    if sprite.w < 3 || sprite.h < 3 {
        return;
    }
    let (w, h) = (sprite.w, sprite.h);
    let drawn = |c: u32| c != 0 && !((c >> 24) < 0x80 && (c & 0xFF_FFFF) == 0x10_141c);
    for _ in 0..2 {
        let mut fix: Vec<(usize, u32, u16)> = Vec::new();
        for x in 0..w {
            for y in 1..h - 1 {
                let i = y * w + x;
                if sprite.px[i] != 0 {
                    continue;
                }
                let up = sprite.px[i - w];
                let down = sprite.px[i + w];
                if drawn(up) && drawn(down) {
                    let c = crate::color::mix(up | 0xFF00_0000, down | 0xFF00_0000, 0.5);
                    let depth = sprite.depth[i - w].max(sprite.depth[i + w]);
                    fix.push((i, c, depth));
                }
            }
        }
        if fix.is_empty() {
            break;
        }
        for (i, c, depth) in fix {
            sprite.px[i] = c;
            sprite.depth[i] = depth;
        }
    }
}

/// The building's own name for the report (the family, so a report can group).
pub fn family_name(d: &Design) -> &'static str {
    match d.family {
        Family::Tower => "tower",
        Family::House => "house",
        Family::Townhouse => "townhouse",
        Family::Shop => "shop",
        Family::Apartment => "apartment",
        Family::Office => "office",
        Family::Industrial => "industrial",
        Family::Civic => match d.civic {
            CivicKind::School => "school",
            CivicKind::FireStation => "fire station",
            CivicKind::Library => "library",
            CivicKind::TownHall => "town hall",
            CivicKind::Hospital => "hospital",
            CivicKind::Church => "church",
            CivicKind::None => "civic",
        },
    }
}

/// Unused today, kept so the module reads the same as the tower's: the body a
/// family's block is cut from.
pub fn _body(f: Family) -> super::Body {
    match f {
        Family::Office | Family::Apartment | Family::Shop => super::Body::Slab,
        _ => super::Body::Square,
    }
}

/// `Facade` is only used for the block path; name it so the import is not a
/// mystery in a house-only build.
const _: Option<Facade> = None;


/// B123: the fire station's programme, by the era it was built in — the
/// apparatus bays on the street front, wide and tall enough for the engines,
/// with the sign band over them, and the bell:
/// * the **village company's shed** (one storey): one pair of timber doors
///   with a Z brace, a white frame, and a bell hung in a little frame on the
///   ridge;
/// * the **town's station**: two red bays with roll-up doors and a row of
///   glass, a cream sign band with the red stripe, and the bell in the top
///   of the drill tower;
/// * the **metropolis's central station**: three bays with glazed doors in
///   dark frames under a red band.
#[allow(clippy::too_many_arguments)]
fn fire_station(d: &Design, light: &Light, sprite: &mut Sprite, ox: f32, oy: f32, x0: f32, y0: f32, x1: f32, y1: f32) {
    use crate::types::Era;
    let shed = d.storeys <= 1 || matches!(d.era, Era::Settlement | Era::Village);
    let metro = !shed && matches!(d.era, Era::Metropolis);
    let n = if shed { 1 } else if metro { 3 } else { 2 };
    let fronts = volumes(d, x0, y0, x1, y1);
    let fv = fronts.iter().find(|v| v.front).copied().unwrap_or(fronts[0]);
    // The bays open onto the street: the +x face when the street is at +x
    // (`front` 0), else the +y face. (A street at -x or -y is behind the
    // building, where the camera does not look: the +y face then stays plain
    // brick, which is what a side wall is.)
    let side_x = d.front % 4 == 0;
    if d.front % 4 >= 2 {
        return;
    }
    let (fx0, fx1) = if side_x { (fv.y0 + 0.08, fv.y1 - 0.08) } else { (fv.x0 + 0.08, fv.x1 - 0.08) };
    // A thin box standing proud of the street face, `a0..a1` along it.
    let face = |a0: f32, a1: f32, z0: i32, z1: i32| -> (Quad, f32) {
        if side_x {
            (box_faces(fv.x1 - 0.01, a0, fv.x1 + 0.02, a1, z0, z1, ox, oy).1, FACE_R)
        } else {
            (box_faces(a0, fv.y1 - 0.01, a1, fv.y1 + 0.02, z0, z1, ox, oy).0, FACE_L)
        }
    };
    let gap = 0.08;
    let bw = ((fx1 - fx0) - gap * (n as f32 - 1.0)) / n as f32;
    // A bay is 4.3 m high (an engine and its beacons go through it).
    let bh = (d.floor as f32 * 1.35).round() as i32;
    let red = rgb(0xc4, 0x26, 0x22);
    let red_d = rgb(0x8e, 0x1a, 0x18);
    let cream = rgb(0xf0, 0xe8, 0xd2);
    for k in 0..n {
        let bx = fx0 + k as f32 * (bw + gap);
        let (lf, shade) = face(bx, bx + bw, 0, bh);
        let wpx = lf.top_len().max(4);
        lf.paint(sprite, &mut |u, v, _x, _y| {
            let frame = u <= 1 || u >= wpx - 2 || v <= 1;
            let c = if shed {
                // Timber doors: vertical boards, a Z brace, a white frame.
                if frame {
                    cream
                } else {
                    let mid = u == wpx / 2;
                    let fu = u as f32 / wpx as f32;
                    let fv_ = v as f32 / bh as f32;
                    let brace = (fv_ - 0.15 - (fu % 0.5) * 1.4).abs() < 0.06 || v == bh / 4 || v == bh * 3 / 4;
                    if mid {
                        rgb(0x3a, 0x26, 0x18)
                    } else if brace {
                        rgb(0x9a, 0x6a, 0x3c)
                    } else if u % 3 == 0 {
                        rgb(0x6a, 0x44, 0x26)
                    } else {
                        rgb(0x82, 0x56, 0x30)
                    }
                }
            } else if metro {
                if frame {
                    rgb(0x3a, 0x3e, 0x46)
                } else if u % 6 == 0 || v % 7 == 0 {
                    rgb(0x8a, 0x92, 0x9c)
                } else if light.is_night {
                    rgb(0xf4, 0xd6, 0x90)
                } else {
                    rgb(0x9c, 0xb8, 0xcc)
                }
            } else if frame {
                cream
            } else {
                // A red roll-up door: slats, and a row of glass a third down.
                let glass = v > bh / 4 && v < bh / 4 + 3 && u % 4 != 0;
                if glass {
                    if light.is_night {
                        color::WIN_WARM
                    } else {
                        rgb(0x44, 0x5a, 0x70)
                    }
                } else if v % 3 == 0 {
                    red_d
                } else {
                    red
                }
            };
            Some((color::surf(c, light, shade), (bh - v) as u16))
        });
    }
    // The sign band over the bays.
    if !shed {
        let (lf, shade) = face(fx0 - 0.04, fx1 + 0.04, bh + 2, bh + 8);
        let wpx = lf.top_len().max(4);
        lf.paint(sprite, &mut |u, v, _x, _y| {
            let c = if metro {
                if v == 0 || v == 5 { rgb(0xf4, 0xf4, 0xf0) } else { red }
            } else if v >= 2 && v <= 3 {
                red
            } else if (u - wpx / 2).abs() <= 2 && v >= 1 && v <= 4 {
                // The company's badge in the middle.
                rgb(0xd8, 0xa8, 0x30)
            } else {
                cream
            };
            Some((color::surf(c, light, shade), (bh + 8 - v) as u16))
        });
    }
    // The bell: in a frame on the shed's ridge, or under the drill tower's
    // roof in the town (a modern station has a siren mast, not a bell).
    let brass = color::surf(rgb(0xe0, 0xb4, 0x40), light, FACE_L);
    let post = color::surf(rgb(0x5a, 0x3a, 0x22), light, FACE_L);
    if shed {
        let (cx, cy) = project((fv.x0 + fv.x1) * 0.5, (fv.y0 + fv.y1) * 0.5, (fv.z1 + vy(14)) as f32, ox, oy);
        let (cx, cy) = (cx as i32, cy as i32);
        for dy in 0..8 {
            sprite.set_pixel(cx - 4, cy + dy, post, (fv.z1 + 14) as u16);
            sprite.set_pixel(cx + 4, cy + dy, post, (fv.z1 + 14) as u16);
        }
        for dx in -4..=4 {
            sprite.set_pixel(cx + dx, cy - 1, post, (fv.z1 + 15) as u16);
        }
        for (dy, w) in [(1, 1), (2, 2), (3, 2), (4, 3)] {
            for dx in -w..=w {
                sprite.set_pixel(cx + dx, cy + dy, brass, (fv.z1 + 14) as u16);
            }
        }
    } else if !metro {
        if let Some(t) = fronts.iter().filter(|v| !v.main).max_by_key(|v| v.z1) {
            let (cx, cy) = if side_x {
                project(t.x1, (t.y0 + t.y1) * 0.5, (t.z1 - vy(6)) as f32, ox, oy)
            } else {
                project((t.x0 + t.x1) * 0.5, t.y1, (t.z1 - vy(6)) as f32, ox, oy)
            };
            let (cx, cy) = (cx as i32, cy as i32);
            let hole = color::surf(rgb(0x22, 0x1c, 0x18), light, FACE_L);
            for dy in -6..=2 {
                for dx in -4..=4 {
                    if dy > -6 + (dx as i32).abs() / 2 {
                        sprite.set_pixel(cx + dx, cy + dy, hole, t.z1 as u16);
                    }
                }
            }
            for (dy, w) in [(-3, 1), (-2, 2), (-1, 2), (0, 3)] {
                for dx in -w..=w {
                    sprite.set_pixel(cx + dx, cy + dy, brass, (t.z1 + 1) as u16);
                }
            }
        }
    }
}
