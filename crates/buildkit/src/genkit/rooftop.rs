//! B195/D177: rooftop venues drawn into the building's own sprite.
//!
//! The roof garden, the bar under its string lights, the pool deck, the court
//! with its joggers' ring and the working roof are furniture: static, lit and
//! snowed on with the building, drawn by the same painter as the parapet they
//! stand behind. Where each piece goes is `map::rooftop::layout`, the same
//! answer the sim reads to seat its residents, so the bench a person sits on is
//! the bench drawn here. The deck the venue stands on is recorded on the sprite
//! ([`render::scene::Deck`]) so the renderer can put those people on it.
//!
//! At night the string lights, the bar's under-counter strip, the open stair
//! door and the pool's water are written emissive (alpha `0xFE`): the ambient
//! tint leaves them alone, and the deck under the strings takes a warm pool of
//! their light, which is what makes a party read at phone size.
//!
//! B195 r2: those lights are **not** baked into the sprite. They are on only
//! while the roof is in use (about one roof in ten at a busy moment, D177), so
//! the sprite is drawn with them off and the venue is drawn a second time with
//! them on; the pixels that differ go into [`Sprite::lights`], a sparse list the
//! renderer paints per frame over the roofs whose session the sim says is on
//! (`render::scene::Scene` draws it like the nightlife's spots).

use map::rooftop::{self, Item, Layout, Venue};
use render::palette::{rgb, with_alpha, Color};

use super::{Design, Family, RoofForm, RoofMat, Top};
use crate::color::{self, pal, FACE_L, FACE_R, FACE_TOP};
use crate::geom::{self, box_faces, box_top, fill_polygon, project};
use crate::types::{Light, Sprite};

/// Pixels the hut stands above the deck, at the scale in force (a door and a
/// lintel: a person is 18 px at the real scale).
pub fn hut_h() -> i32 {
    render::worldscale::vy(9)
}

/// Make a design able to carry its venue: a flat deck with room above it for
/// the stair hut (a pitched block becomes a flat-roofed one; a tower's crown
/// becomes a plant deck or, on the tallest, a helipad).
pub fn fit_design(d: &mut Design, venue: u16) {
    let Some((v, _)) = rooftop::unpack(venue) else {
        d.venue = 0;
        return;
    };
    d.venue = venue;
    match d.family {
        Family::Tower => {
            if matches!(d.body, super::Body::Wedge) {
                d.body = super::Body::Square;
            }
            let crown_h = render::worldscale::vy(11);
            let helipad = v == Venue::Working && d.storeys >= rooftop::HELIPAD_STOREYS && d.seed % 10 < 7;
            // B299a: the deck is its own crown, not the plant room.
            d.top = if helipad { Top::Helipad } else { Top::VenueDeck };
            let crown_h = if helipad { render::worldscale::vy(4) } else { crown_h };
            d.z_crown = d.z_top + crown_h;
        }
        Family::Apartment | Family::Office => {
            d.roof = RoofForm::Flat;
            d.roof_mat = RoofMat::Membrane;
            d.top = Top::VenueDeck;
            if matches!(d.plan, super::Plan::Courtyard | super::Plan::Stilts) {
                d.plan = super::Plan::Box;
            }
            // Room for the hut inside the family's sprite box: a storey fewer
            // drawn rather than a hut cut off at the top.
            let cap = if render::worldscale::is_real() {
                if d.family == Family::Apartment { 283 } else { 308 }
            } else if d.family == Family::Apartment {
                104
            } else {
                142
            };
            let need = hut_h() + render::worldscale::vy(2);
            while d.z_top + need > cap && d.z_top - d.floor > d.z_podium + d.floor {
                d.z_top -= d.floor;
            }
            d.z_crown = d.z_top + need;
        }
        _ => d.venue = 0,
    }
}

/// Tile-space point after the kit's plan fit (B100), for the deck record.
fn fit(x: f32, y: f32) -> (f32, f32) {
    let (a, b) = project(x, y, 0.0, 0.0, 0.0);
    // project: sx = (x - y) * hw, sy = (x + y) * hh (plus the fit): invert.
    let (hw, hh) = (geom::hw(), geom::hh());
    let s = a / hw;
    let t = b / hh;
    ((s + t) * 0.5, (t - s) * 0.5)
}

/// The deck height in pixels after the art's own height stretch.
fn zs(sprite: &Sprite, z: i32) -> f32 {
    let (_, y0) = project(0.0, 0.0, 0.0, 0.0, 0.0);
    let (_, y1) = project(0.0, 0.0, z as f32, 0.0, 0.0);
    let _ = sprite;
    y0 - y1
}

/// Draw the venue on the deck `(x0, y0)..(x1, y1)` at height `z` (the deck's
/// own surface, under the parapet) and record the deck on the sprite.
#[allow(clippy::too_many_arguments)]
pub fn draw(d: &Design, light: &Light, sprite: &mut Sprite, ox: f32, oy: f32, x0: f32, y0: f32, x1: f32, y1: f32, z: i32) {
    let Some((venue, variant)) = rooftop::unpack(d.venue) else {
        return;
    };
    if x1 - x0 < 0.3 || y1 - y0 < 0.3 {
        return;
    }
    let lay = rooftop::layout(venue, variant);
    let night = light.night.clamp(0.0, 1.0);
    let mut p = Painter { light, ox, oy, x0, y0, x1, y1, z, d, night, lit: false };
    // B195 r2: the lights on, into a copy, then off into the sprite; the
    // difference is the roof's switchable light (only in a night bake: by day
    // there is nothing to switch).
    sprite.lights.clear();
    if night > 0.3 && venue != Venue::Working {
        let mut on = sprite.clone();
        p.lit = true;
        p.furnish(&mut on, &lay);
        p.lit = false;
        p.furnish(sprite, &lay);
        for (i, (&a, &b)) in on.px.iter().zip(sprite.px.iter()).enumerate() {
            if a != b && (a >> 24) >= 0x80 {
                let (x, y) = (i % sprite.w, i / sprite.w);
                sprite.lights.push((x as i16, y as i16, a));
            }
        }
    } else {
        p.furnish(sprite, &lay);
    }
    let (fx0, fy0) = fit(x0, y0);
    let (fx1, fy1) = fit(x1, y1);
    let hs = zs(sprite, 100) / 100.0;
    sprite.deck = Some(render::scene::Deck { x0: fx0, y0: fy0, x1: fx1, y1: fy1, z: zs(sprite, z), venue: d.venue, hs });
}

impl Painter<'_> {
    /// Everything on the deck: floors, the furniture far to near, the strings.
    fn furnish(&self, sprite: &mut Sprite, lay: &Layout) {
        let p = self;
    // Floors first (decking, the court, the ring, the pool), then the things
    // standing on them far to near, then the strings over everything.
    for pc in lay.pieces.iter().filter(|p| matches!(p.item, Item::Decking | Item::Track | Item::Court | Item::Pool | Item::Helipad)) {
        p.piece(sprite, pc, lay);
    }
    let mut stand: Vec<&rooftop::Piece> = lay
        .pieces
        .iter()
        .filter(|p| !matches!(p.item, Item::Decking | Item::Track | Item::Court | Item::Pool | Item::Helipad))
        .collect();
    stand.sort_by(|a, b| (a.u0 + a.v0 + a.u1 + a.v1).partial_cmp(&(b.u0 + b.v0 + b.u1 + b.v1)).unwrap_or(std::cmp::Ordering::Equal));
    for pc in stand {
        p.piece(sprite, pc, lay);
    }
    p.strands(sprite, lay);
    sprite.on_surface(render::snow::NONE);
    }
}

struct Painter<'a> {
    light: &'a Light,
    ox: f32,
    oy: f32,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    z: i32,
    d: &'a Design,
    night: f32,
    /// The venue's own lights are on (the second, switchable pass).
    lit: bool,
}

/// Emissive (the night pass leaves it alone).
fn lamp(c: Color) -> Color {
    with_alpha(c, 0xFE)
}

const WARM_BULB: Color = rgb(0xff, 0xd0, 0x78);
const WARM_GLOW: Color = rgb(0xe8, 0x98, 0x48);
const TIMBER: Color = rgb(0x9a, 0x70, 0x4c);
const TIMBER_DARK: Color = rgb(0x6c, 0x4c, 0x34);
const SOIL: Color = rgb(0x5a, 0x40, 0x2c);
const POOL: Color = rgb(0x3c, 0xa8, 0xc8);
const POOL_DEEP: Color = rgb(0x2a, 0x84, 0xb0);
const POOL_LIT: Color = rgb(0x58, 0xd8, 0xe8);
const TILE: Color = rgb(0xe6, 0xe2, 0xd8);

impl Painter<'_> {
    fn at(&self, u: f32, v: f32) -> (f32, f32) {
        rooftop::on_deck(u, v, self.x0, self.y0, self.x1, self.y1)
    }

    fn pt(&self, u: f32, v: f32, h: i32) -> (f32, f32) {
        let (x, y) = self.at(u, v);
        project(x, y, (self.z + h) as f32, self.ox, self.oy)
    }

    fn kz(&self, n: i32) -> i32 {
        render::worldscale::vy(n)
    }

    fn surf(&self, c: Color, face: f32) -> Color {
        color::surf(c, self.light, face)
    }

    /// A box on the deck between deck fractions, `h0..h1` pixels up.
    #[allow(clippy::too_many_arguments)]
    fn block(&self, sprite: &mut Sprite, u0: f32, v0: f32, u1: f32, v1: f32, h0: i32, h1: i32, c: Color, top: Option<Color>) {
        let (ax, ay) = self.at(u0, v0);
        let (bx, by) = self.at(u1, v1);
        sprite.on_surface(render::snow::EQUIP_SIDE);
        let (lf, rf) = box_faces(ax, ay, bx, by, self.z + h0, self.z + h1, self.ox, self.oy);
        lf.fill(sprite, self.surf(c, FACE_L));
        rf.fill(sprite, self.surf(c, FACE_R));
        sprite.on_surface(render::snow::EQUIP_TOP);
        let t = box_top(ax, ay, bx, by, self.z + h1, self.ox, self.oy);
        t.fill(sprite, self.surf(top.unwrap_or(color::shade(c, 1.08)), FACE_TOP));
    }

    /// A floor laid on the deck (decking, a court, the pool) with a texture.
    fn floor(&self, sprite: &mut Sprite, u0: f32, v0: f32, u1: f32, v1: f32, h: i32, tex: &mut dyn FnMut(i32, i32) -> Option<Color>) {
        let (ax, ay) = self.at(u0, v0);
        let (bx, by) = self.at(u1, v1);
        sprite.on_surface(render::snow::FLAT);
        let q = box_top(ax, ay, bx, by, self.z + h, self.ox, self.oy);
        let zz = (self.z + h) as u16;
        q.paint(sprite, &mut |u, v, _x, _y| tex(u, v).map(|c| (c, zz)));
    }

    fn line(&self, sprite: &mut Sprite, a: (f32, f32), b: (f32, f32), c: Color, depth: i32) {
        geom::draw_line(sprite, a.0.round() as i32, a.1.round() as i32, b.0.round() as i32, b.1.round() as i32, c, depth as u16);
    }

    fn piece(&self, sprite: &mut Sprite, pc: &rooftop::Piece, lay: &Layout) {
        let (u0, v0, u1, v1) = (pc.u0, pc.v0, pc.u1, pc.v1);
        let k = |n: i32| self.kz(n);
        let seed = self.d.seed;
        let night = self.night;
        match pc.item {
            Item::Hut => {
                let m = super::paint::mats(self.d.material);
                let wall = color::mix(m.panel, pal::CONCRETE_LIGHT, 0.55);
                let h = hut_h();
                self.block(sprite, u0, v0, u1, v1, 0, h, wall, Some(color::shade(wall, 0.9)));
                // The door on the +y face (the left-front one the camera sees),
                // lit from the stairwell after dark.
                let du = (u0 + u1) * 0.5;
                let half = ((u1 - u0) * 0.22).max(0.03);
                let (ax, ay) = self.at(du - half, v1);
                let (bx, by) = self.at(du + half, v1);
                let quad = [
                    project(ax, ay, (self.z + h - k(2)) as f32, self.ox, self.oy),
                    project(bx, by, (self.z + h - k(2)) as f32, self.ox, self.oy),
                    project(bx, by, self.z as f32, self.ox, self.oy),
                    project(ax, ay, self.z as f32, self.ox, self.oy),
                ];
                let door = if self.lit { lamp(rgb(0xf0, 0xb8, 0x68)) } else { self.surf(rgb(0x3a, 0x34, 0x30), FACE_L) };
                sprite.on_surface(render::snow::NONE);
                fill_polygon(sprite, &quad, door, (self.z + h) as u16);
                // A little lamp over it.
                let (lx, ly) = project(self.at(du, v1).0, self.at(du, v1).1, (self.z + h - k(1)) as f32, self.ox, self.oy);
                let lc = if self.lit { lamp(WARM_BULB) } else { self.surf(rgb(0xd8, 0xd4, 0xc8), FACE_L) };
                sprite.set_pixel(lx.round() as i32, ly.round() as i32, lc, (self.z + h) as u16);
            }
            Item::Planter => {
                let rim = if seed % 2 == 0 { TIMBER } else { pal::CONCRETE_GREY };
                self.block(sprite, u0, v0, u1, v1, 0, k(2), rim, Some(SOIL));
                // Planting on the soil: leafy clumps and flowers, varied per bed.
                let (ax, ay) = self.at(u0, v0);
                let (bx, by) = self.at(u1, v1);
                sprite.on_surface(render::snow::FOLIAGE);
                let q = box_top(ax + 0.02, ay + 0.02, bx - 0.02, by - 0.02, self.z + k(2), self.ox, self.oy);
                let leaf = self.surf(pal::FOLIAGE_GREEN, FACE_TOP);
                let leaf2 = self.surf(rgb(0x5c, 0x98, 0x40), FACE_TOP);
                let bloom = [pal::FLOWER_RED, pal::FLOWER_PINK, rgb(0xf0, 0xd0, 0x40), rgb(0xa0, 0x70, 0xd8)][(seed % 4) as usize];
                let zz = (self.z + k(3)) as u16;
                q.paint(sprite, &mut |_u, _v, x, y| {
                    let h = color::hash01(x, y);
                    Some((if h > 0.86 { self.surf(bloom, FACE_TOP) } else if h > 0.4 { leaf } else { leaf2 }, zz))
                });
                // A few plants standing up out of the bed.
                for i in 0..4 {
                    let f = 0.15 + 0.23 * i as f32;
                    let (pu, pv) = if (u1 - u0) > (v1 - v0) { (u0 + (u1 - u0) * f, (v0 + v1) * 0.5) } else { ((u0 + u1) * 0.5, v0 + (v1 - v0) * f) };
                    let (px, py) = self.pt(pu, pv, k(2));
                    for dy in 1..=k(2) {
                        for dx in -1..=1 {
                            if (dx + dy + i) % 3 != 0 {
                                sprite.set_pixel(px as i32 + dx, py as i32 - dy, if dy == k(2) && i % 2 == 0 { self.surf(bloom, FACE_L) } else { leaf }, (self.z + k(2) + dy) as u16);
                            }
                        }
                    }
                }
            }
            Item::Bench => {
                let (ax, ay) = self.at(u0, v0);
                let (bx, by) = self.at(u1, v1);
                let seat = k(2);
                for &(lx, ly) in &[(ax, ay), (bx, ay), (ax, by), (bx, by)] {
                    self.line(sprite, project(lx, ly, self.z as f32, self.ox, self.oy), project(lx, ly, (self.z + seat) as f32, self.ox, self.oy), self.surf(pal::WROUGHT_IRON, FACE_L), self.z + seat);
                }
                self.block(sprite, u0, v0, u1, v1, seat - 1, seat, TIMBER, Some(color::shade(TIMBER, 1.1)));
            }
            Item::Tree => {
                let cu = (u0 + u1) * 0.5;
                let cv = (v0 + v1) * 0.5;
                self.block(sprite, u0, v0, u1, v1, 0, k(2), rgb(0x8a, 0x5a, 0x40), Some(SOIL));
                let (tx, ty) = self.pt(cu, cv, k(2));
                let trunk = self.surf(rgb(0x5a, 0x40, 0x30), FACE_L);
                self.line(sprite, (tx, ty), (tx, ty - k(4) as f32), trunk, self.z + k(6));
                let r = k(3) as f32;
                let (cx, cy) = (tx, ty - k(6) as f32);
                sprite.on_surface(render::snow::FOLIAGE);
                for dy in -(r as i32)..=(r as i32) {
                    for dx in -(r as i32 + 1)..=(r as i32 + 1) {
                        let e = (dx as f32 / (r + 1.0)).powi(2) + (dy as f32 / r).powi(2);
                        if e <= 1.0 {
                            let shade = if dx + dy < 0 { 1.12 } else if color::hash01(dx + cx as i32, dy) > 0.6 { 0.82 } else { 0.96 };
                            sprite.set_pixel(cx as i32 + dx, cy as i32 + dy, self.surf(color::shade(pal::FOLIAGE_GREEN, shade), FACE_L), (self.z + k(10)) as u16);
                        }
                    }
                }
            }
            Item::Counter => {
                // The back shelf against the far edge, then the counter.
                let deep_u = (u1 - u0) < (v1 - v0);
                let front = color::shade(TIMBER_DARK, 0.9);
                self.block(sprite, u0, v0, u1, v1, 0, k(4), front, Some(rgb(0xd8, 0xd0, 0xc0)));
                // Bottles on the counter top: a row of coloured pixels.
                let n = 6;
                for i in 0..n {
                    let f = (i as f32 + 0.5) / n as f32;
                    let (bu, bv) = if deep_u { ((u0 + u1) * 0.5, v0 + (v1 - v0) * f) } else { (u0 + (u1 - u0) * f, (v0 + v1) * 0.5) };
                    let (bx, by) = self.pt(bu, bv, k(4));
                    let c = [rgb(0x3c, 0x8a, 0x4c), rgb(0xc8, 0x8a, 0x3c), rgb(0xe8, 0xe0, 0xd0), rgb(0x8a, 0x2c, 0x3a)][i % 4];
                    sprite.set_pixel(bx as i32, by as i32 - 1, self.surf(c, FACE_L), (self.z + k(5)) as u16);
                    sprite.set_pixel(bx as i32, by as i32 - 2, self.surf(c, FACE_L), (self.z + k(5)) as u16);
                }
                // The warm strip under the counter's lip after dark.
                if self.lit {
                    let (a, b) = if deep_u {
                        (self.pt(u1, v0 + 0.02, k(3)), self.pt(u1, v1 - 0.02, k(3)))
                    } else {
                        (self.pt(u0 + 0.02, v1, k(3)), self.pt(u1 - 0.02, v1, k(3)))
                    };
                    self.line(sprite, a, b, lamp(WARM_BULB), self.z + k(4));
                }
            }
            Item::Table => {
                let (cu, cv) = ((u0 + u1) * 0.5, (v0 + v1) * 0.5);
                let (tx, ty) = self.pt(cu, cv, 0);
                let leg = self.surf(pal::WROUGHT_IRON, FACE_L);
                self.line(sprite, (tx, ty), (tx, ty - k(3) as f32), leg, self.z + k(3));
                self.block(sprite, u0 + 0.02, v0 + 0.02, u1 - 0.02, v1 - 0.02, k(3) - 1, k(3), rgb(0xe8, 0xe4, 0xdc), None);
                // A parasol on most tables (bar and pool), its colour by the lot.
                if lay.venue != Venue::Garden {
                    let pole_top = k(9);
                    self.line(sprite, (tx, ty - k(3) as f32), (tx, ty - pole_top as f32), leg, self.z + pole_top);
                    let canopy = [rgb(0xe8, 0xe0, 0xc8), rgb(0xc8, 0x3c, 0x34), rgb(0x2c, 0x8c, 0x8a), rgb(0x24, 0x3c, 0x6c), rgb(0xe8, 0x9c, 0x2c)][((seed >> 5) % 5) as usize];
                    let r = 0.11;
                    let quad = [
                        self.pt(cu - r, cv - r, pole_top - k(2)),
                        self.pt(cu + r, cv - r, pole_top - k(2)),
                        self.pt(cu + r, cv + r, pole_top - k(2)),
                        self.pt(cu - r, cv + r, pole_top - k(2)),
                    ];
                    sprite.on_surface(render::snow::SLOPE_MEDIUM);
                    fill_polygon(sprite, &quad, self.surf(canopy, FACE_TOP), (self.z + pole_top) as u16);
                    // Its two near panels, a shade darker, and the peak.
                    let peak = self.pt(cu, cv, pole_top);
                    fill_polygon(sprite, &[quad[3], quad[2], peak], self.surf(color::shade(canopy, 0.86), FACE_L), (self.z + pole_top) as u16);
                    fill_polygon(sprite, &[quad[2], quad[1], peak], self.surf(color::shade(canopy, 0.74), FACE_R), (self.z + pole_top) as u16);
                }
            }
            Item::Lounger => {
                let c = if seed % 3 == 0 { rgb(0xf0, 0xee, 0xe8) } else { rgb(0x2c, 0x6c, 0x9c) };
                self.block(sprite, u0, v0, u1, v1, 0, k(1), c, Some(color::shade(c, 1.05)));
                // The raised back at the far end.
                self.block(sprite, u0, v0, u1, v0 + (v1 - v0) * 0.35, k(1), k(2), c, None);
            }
            Item::Pool => {
                // Coping, then the water an inch down, lit from below at night.
                self.floor(sprite, u0, v0, u1, v1, 0, &mut |_u, _v| Some(self.surf(TILE, FACE_TOP)));
                let (ax, ay) = self.at(u0 + 0.03, v0 + 0.04);
                let (bx, by) = self.at(u1 - 0.03, v1 - 0.04);
                sprite.on_surface(render::snow::NONE);
                let q = box_top(ax, ay, bx, by, self.z, self.ox, self.oy);
                let rows = q.rows().max(1);
                let lit = self.lit;
                q.paint(sprite, &mut |u, v, x, y| {
                    let t = v as f32 / rows as f32;
                    let ripple = ((x + 2 * y) % 9 == 0) && color::hash01(x / 3, y) > 0.5;
                    let c = if lit {
                        let c = color::mix(POOL_LIT, POOL_DEEP, t * 0.6);
                        lamp(if ripple { rgb(0xc0, 0xf4, 0xf8) } else { c })
                    } else {
                        let c = color::mix(POOL, POOL_DEEP, t * 0.7);
                        self.surf(if ripple { rgb(0xd8, 0xf2, 0xf8) } else { c }, FACE_TOP)
                    };
                    let _ = u;
                    Some((c, self.z as u16))
                });
            }
            Item::Decking => {
                let boards = TIMBER;
                self.floor(sprite, u0, v0, u1, v1, 0, &mut |u, v| {
                    let joint = u % 5 == 0;
                    let c = if joint { color::shade(boards, 0.82) } else { color::shade(boards, 0.96 + 0.08 * color::hash01(u / 5, v / 7)) };
                    Some(self.surf(c, FACE_TOP))
                });
            }
            Item::Court => {
                let base = [rgb(0x3c, 0x7c, 0x5c), rgb(0x3a, 0x64, 0x98), rgb(0xb4, 0x60, 0x44)][(seed % 3) as usize];
                let (ax, ay) = self.at(u0, v0);
                let (bx, by) = self.at(u1, v1);
                sprite.on_surface(render::snow::FLAT);
                let q = box_top(ax, ay, bx, by, self.z, self.ox, self.oy);
                let rows = q.rows().max(1);
                let len = q.top_len().max(1);
                let white = self.surf(rgb(0xf0, 0xf0, 0xe8), FACE_TOP);
                let fill = self.surf(base, FACE_TOP);
                q.paint(sprite, &mut |u, v, _x, _y| {
                    let edge = u <= 1 || v <= 0 || v >= rows - 1 || u >= len * 2 - 2;
                    let mid = (v - rows / 2).abs() == 0;
                    Some((if edge || mid { white } else { fill }, self.z as u16))
                });
                // The net across the middle: two posts and the tape.
                let a = self.pt(u0, (v0 + v1) * 0.5, 0);
                let b = self.pt(u1, (v0 + v1) * 0.5, 0);
                let post = self.surf(pal::WROUGHT_IRON, FACE_L);
                self.line(sprite, a, (a.0, a.1 - k(3) as f32), post, self.z + k(3));
                self.line(sprite, b, (b.0, b.1 - k(3) as f32), post, self.z + k(3));
                self.line(sprite, (a.0, a.1 - k(3) as f32), (b.0, b.1 - k(3) as f32), white, self.z + k(3));
                self.line(sprite, (a.0, a.1 - k(2) as f32), (b.0, b.1 - k(2) as f32), self.surf(rgb(0x50, 0x50, 0x50), FACE_L), self.z + k(2));
            }
            Item::Track => {
                let lane = self.surf(rgb(0xb0, 0x52, 0x40), FACE_TOP);
                let line = self.surf(rgb(0xf0, 0xe8, 0xe0), FACE_TOP);
                let inner = 0.17;
                // The ring is the deck minus its middle.
                self.floor(sprite, u0, v0, u1, v1, 0, &mut |_u, _v| None);
                let (ax, ay) = self.at(u0, v0);
                let (bx, by) = self.at(u1, v1);
                let q = box_top(ax, ay, bx, by, self.z, self.ox, self.oy);
                let rows = q.rows().max(1);
                let len = (q.top_len() * 2).max(1);
                q.paint(sprite, &mut |u, v, _x, _y| {
                    let fu = u as f32 / len as f32;
                    let fv = v as f32 / rows as f32;
                    let ring = fu < inner || fu > 1.0 - inner || fv < inner || fv > 1.0 - inner;
                    if !ring {
                        return None;
                    }
                    let mid = ((fu - inner * 0.5).abs() < 0.012) || ((fv - inner * 0.5).abs() < 0.02);
                    Some((if mid { line } else { lane }, self.z as u16))
                });
            }
            Item::Pole => {
                let a = self.pt(u0, v0, 0);
                self.line(sprite, a, (a.0, a.1 - k(9) as f32), self.surf(rgb(0x3a, 0x3a, 0x3e), FACE_L), self.z + k(9));
            }
            Item::Tank => {
                let (ax, ay) = self.at(u0, v0);
                let (bx, by) = self.at(u1, v1);
                let metal = self.surf(pal::WROUGHT_IRON, FACE_L);
                for &(lx, ly) in &[(ax, ay), (bx, ay), (ax, by), (bx, by)] {
                    self.line(sprite, project(lx, ly, self.z as f32, self.ox, self.oy), project(lx, ly, (self.z + k(4)) as f32, self.ox, self.oy), metal, self.z + k(4));
                }
                let c = if seed % 2 == 0 { pal::ROOF_CEDAR_SHAKE } else { rgb(0xc8, 0xcc, 0xd0) };
                self.block(sprite, u0, v0, u1, v1, k(4), k(9), c, None);
                sprite.on_surface(render::snow::SLOPE_GENTLE);
                let lid = [self.pt(u0, v1, k(9)), self.pt(u1, v1, k(9)), self.pt((u0 + u1) * 0.5, (v0 + v1) * 0.5, k(11))];
                fill_polygon(sprite, &lid, self.surf(color::shade(c, 1.1), FACE_TOP), (self.z + k(11)) as u16);
                let lid2 = [self.pt(u1, v0, k(9)), self.pt(u1, v1, k(9)), self.pt((u0 + u1) * 0.5, (v0 + v1) * 0.5, k(11))];
                fill_polygon(sprite, &lid2, self.surf(color::shade(c, 0.9), FACE_R), (self.z + k(11)) as u16);
            }
            Item::Ac => {
                self.block(sprite, u0, v0, u1, v1, 0, k(3), rgb(0xb8, 0xbc, 0xc0), Some(rgb(0x90, 0x94, 0x98)));
                // The fan grille on top.
                let (cx, cy) = self.pt((u0 + u1) * 0.5, (v0 + v1) * 0.5, k(3));
                let dark = self.surf(rgb(0x40, 0x44, 0x48), FACE_TOP);
                for dx in -2..=2i32 {
                    for dy in -1..=1i32 {
                        if dx.abs() + dy.abs() * 2 <= 3 {
                            sprite.set_pixel(cx as i32 + dx, cy as i32 + dy, dark, (self.z + k(3)) as u16);
                        }
                    }
                }
            }
            Item::Antenna => {
                let a = self.pt(u0, v0, 0);
                let top = k(16);
                let mast = self.surf(rgb(0x6a, 0x6e, 0x74), FACE_L);
                self.line(sprite, a, (a.0, a.1 - top as f32), mast, self.z + top);
                for i in 1..4 {
                    let y = a.1 - (top * i / 4) as f32;
                    self.line(sprite, (a.0 - 2.0, y), (a.0 + 2.0, y), mast, self.z + top);
                }
                // Its warning light: red at night.
                let c = if night > 0.3 { lamp(color::BEACON_RED) } else { self.surf(rgb(0xa0, 0x30, 0x2c), FACE_L) };
                sprite.set_pixel(a.0 as i32, (a.1 - top as f32) as i32 - 1, c, (self.z + top + 1) as u16);
            }
            Item::Solar => {
                let (ax, ay) = self.at(u0, v0);
                let (bx, by) = self.at(u1, v1);
                let rows = 3;
                for r in 0..rows {
                    let f0 = r as f32 / rows as f32 + 0.03;
                    let f1 = (r + 1) as f32 / rows as f32 - 0.03;
                    let (ry0, ry1) = (ay + (by - ay) * f0, ay + (by - ay) * f1);
                    let q = [
                        project(ax, ry0, (self.z + k(2)) as f32, self.ox, self.oy),
                        project(bx, ry0, (self.z + k(2)) as f32, self.ox, self.oy),
                        project(bx, ry1, (self.z + k(1)) as f32, self.ox, self.oy),
                        project(ax, ry1, (self.z + k(1)) as f32, self.ox, self.oy),
                    ];
                    sprite.on_surface(render::snow::SLOPE_GENTLE);
                    fill_polygon(sprite, &q, self.surf(rgb(0x2a, 0x3c, 0x64), FACE_TOP), (self.z + k(2)) as u16);
                    self.line(sprite, q[0], q[1], self.surf(rgb(0x8a, 0x96, 0xa8), FACE_TOP), self.z + k(2));
                }
            }
            Item::Davit => {
                // An arm over the parapet at the near-right corner and the
                // cleaners' cradle parked beside it.
                let base = self.pt(u0, v0, 0);
                let arm = self.surf(rgb(0xd8, 0xa0, 0x30), FACE_L);
                self.line(sprite, base, (base.0, base.1 - k(7) as f32), arm, self.z + k(7));
                let tip = self.pt(1.0, v0 + 0.02, k(7));
                self.line(sprite, (base.0, base.1 - k(7) as f32), tip, arm, self.z + k(7));
                self.line(sprite, tip, (tip.0, tip.1 + k(2) as f32), self.surf(rgb(0x30, 0x30, 0x30), FACE_L), self.z + k(7));
                self.block(sprite, u0 - 0.12, v0 + 0.02, u1 - 0.04, v1, 0, k(3), rgb(0xc0, 0xc4, 0xc8), Some(rgb(0x88, 0x8c, 0x90)));
            }
            Item::Helipad => {}
        }
    }

    /// The string lights: a sagging line pole to pole, bulbs along it. By day
    /// pale glass on a dark wire; after dusk warm bulbs and a pool of their
    /// light on the deck below.
    fn strands(&self, sprite: &mut Sprite, lay: &Layout) {
        if lay.strands.is_empty() {
            return;
        }
        let k = |n: i32| self.kz(n);
        let night = self.night;
        let lit = self.lit;
        let wire = self.surf(rgb(0x2a, 0x2a, 0x2c), FACE_L);
        let h = k(9);
        let sag = k(3) as f32;
        let step = render::worldscale::pick(3, 5);
        sprite.on_surface(render::snow::NONE);
        // The light on the deck first (under the people, under the wire).
        if lit {
            for s in &lay.strands {
                let n = 10;
                for i in 1..n {
                    let f = i as f32 / n as f32;
                    let u = s.a.0 + (s.b.0 - s.a.0) * f;
                    let v = s.a.1 + (s.b.1 - s.a.1) * f;
                    let (gx, gy) = self.pt(u, v, 0);
                    let r = render::worldscale::pick(5, 9);
                    for dy in -r / 2..=r / 2 {
                        for dx in -r..=r {
                            let e = (dx as f32 / r as f32).powi(2) + (dy as f32 / (r as f32 * 0.5)).powi(2);
                            if e > 1.0 {
                                continue;
                            }
                            let (x, y) = (gx as i32 + dx, gy as i32 + dy);
                            if x < 0 || y < 0 || x as usize >= sprite.w || y as usize >= sprite.h {
                                continue;
                            }
                            let i = y as usize * sprite.w + x as usize;
                            let c = sprite.px[i];
                            // Only the deck's own surface (not a wall below it).
                            if c == 0 || sprite.depth[i] as i32 > self.z + 2 || (sprite.depth[i] as i32) < self.z - 1 {
                                continue;
                            }
                            let t = (1.0 - e) * 0.55 * night;
                            let base = c | 0xFF00_0000;
                            sprite.px[i] = lamp(color::mix(base, WARM_GLOW, t));
                        }
                    }
                }
            }
        }
        for s in &lay.strands {
            let a = self.pt(s.a.0, s.a.1, h);
            let b = self.pt(s.b.0, s.b.1, h);
            let len = (b.0 - a.0).hypot(b.1 - a.1).max(1.0);
            let n = (len as i32).max(2);
            let mut prev = a;
            for i in 1..=n {
                let f = i as f32 / n as f32;
                let x = a.0 + (b.0 - a.0) * f;
                let y = a.1 + (b.1 - a.1) * f + sag * 4.0 * f * (1.0 - f);
                self.line(sprite, prev, (x, y), wire, self.z + h);
                prev = (x, y);
                if i % step == 0 && i < n {
                    let bulb = if lit {
                        lamp([WARM_BULB, rgb(0xff, 0xe4, 0xa0), rgb(0xff, 0xb8, 0x60)][(i / step) as usize % 3])
                    } else {
                        self.surf(rgb(0xe8, 0xe4, 0xd8), FACE_L)
                    };
                    sprite.set_pixel(x.round() as i32, y.round() as i32 + 1, bulb, (self.z + h) as u16);
                    if lit {
                        // A soft halo so a bulb reads at phone size.
                        for (dx, dy) in [(-1, 1), (1, 1), (0, 2), (0, 0)] {
                            let (px, py) = (x.round() as i32 + dx, y.round() as i32 + dy);
                            if px >= 0 && py >= 0 && (px as usize) < sprite.w && (py as usize) < sprite.h {
                                let j = py as usize * sprite.w + px as usize;
                                let c = sprite.px[j];
                                if c == 0 {
                                    continue;
                                }
                                let under = c | 0xFF00_0000;
                                sprite.set_pixel(px, py, lamp(color::mix(under, WARM_BULB, 0.5)), (self.z + h) as u16);
                            }
                        }
                        sprite.set_pixel(x.round() as i32, y.round() as i32 + 1, bulb, (self.z + h) as u16);
                    }
                }
            }
        }
    }
}
