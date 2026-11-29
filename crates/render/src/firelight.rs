//! D211: a fire is a real light source.
//!
//! Every fire the civic layer draws hands back a [`FireGlow`] (where its
//! flames are on screen and how much of it is alight); the scene turns that
//! into a [`FireLight`] in tile space, just outside the burning face, and
//! [`apply`] lights the finished frame with it:
//!
//! - **warm, flickering** light (the flicker follows the flames' own nine
//!   jumps a second, and the light's centre moves with them);
//! - **falloff with distance** in the world, not on the screen: the ground
//!   is lit as a pool round the fire's foot, walls by how far they stand;
//! - **hidden behind what is in the way**: a march through the scene's height
//!   field (the one the sun's shadows use) puts the ground behind a
//!   neighbour, a tree or a fire engine in its shadow, and those shadows move
//!   as the flames do; walls facing away from the fire (the near side of a
//!   building in front of it) get almost nothing;
//! - **reflections** on water and on wet streets: a shimmering streak below
//!   the fire;
//! - a warm halo in the air, thicker in fog and rain.
//!
//! Strong at night and dusk, subtle by day. The underside of the fire's own
//! smoke is lit in `civic::fire`.

use crate::framebuffer::{Framebuffer, Rect};
use crate::iso::Camera;
use crate::palette;
use crate::shadow::HeightField;
use map::iso_consts::{half_h, half_w};
use map::TileMap;

/// What a fire's flames hand back while they are drawn: the heat-weighted
/// centre of the burning windows on screen and how much is alight.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FireGlow {
    pub sx: f32,
    pub sy: f32,
    /// Sum of the burning windows' heat (one window fully alight is ~1).
    pub heat: f32,
    /// Tallest flame (px), for the length of a reflection.
    pub flame_h: f32,
    /// Screen span of the burning windows.
    pub x0: f32,
    pub x1: f32,
}

impl FireGlow {
    /// Add one burning thing at `(x, y)` with weight `w`.
    pub fn add(&mut self, x: f32, y: f32, w: f32, flame: f32) {
        if w <= 0.0 {
            return;
        }
        let n = self.heat + w;
        self.sx = (self.sx * self.heat + x * w) / n;
        self.sy = (self.sy * self.heat + y * w) / n;
        if self.heat == 0.0 {
            self.x0 = x;
            self.x1 = x;
        }
        self.x0 = self.x0.min(x);
        self.x1 = self.x1.max(x);
        self.heat = n;
        self.flame_h = self.flame_h.max(flame);
    }
}

/// One fire's light in the world.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FireLight {
    /// Tile-space position, `lz` absolute px.
    pub lx: f32,
    pub ly: f32,
    pub lz: f32,
    /// Ground height (px) under the light.
    pub gz: f32,
    /// Screen point of the light and of the ground under it.
    pub sx: f32,
    pub sy: f32,
    pub gsy: f32,
    /// 0..1, flicker included.
    pub i: f32,
    /// Reach in tiles.
    pub r: f32,
    /// Half the flames' width (px) and their height, for reflections.
    pub half_w: f32,
    pub flame_h: f32,
    /// The burning building's own painter keys.
    pub own: (u16, u16),
    /// The fire's damage box: the light never paints outside it (else a
    /// partial repaint would leave it behind).
    pub keep: Rect,
}

/// The frame's conditions.
#[derive(Clone, Copy, Debug, Default)]
pub struct Env {
    /// 0 = noon, 1 = night.
    pub dark: f32,
    pub wet: f32,
    pub fog: f32,
    pub rain: f32,
}

/// The light's steps a second: the flames jump about nine times a second
/// (`civic::lick`), and the light holds still between jumps.
pub const STEPS_PER_S: f32 = 9.0;

/// The light step for a civic clock time.
pub fn light_step(t: f32) -> i64 {
    (t * STEPS_PER_S).floor() as i64
}

/// Furthest a fire lights, in tiles.
pub const REACH_TILES: f32 = 6.0;

static APPLY_NS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Nanoseconds spent in [`apply`] since the last call (a cost meter for tools).
pub fn take_apply_ns() -> u64 {
    APPLY_NS.swap(0, std::sync::atomic::Ordering::Relaxed)
}

/// Pixels of height per tile of distance.
#[inline]
fn zpt() -> f32 {
    half_w() as f32
}

/// Screen pixels per tile for a distance measured on screen.
#[inline]
fn ppt() -> f32 {
    half_w() as f32 * 1.12
}

/// How far (px) round its light a fire can touch the frame, every way: the
/// damage box must hold it, so the light is repainted away when the fire goes.
pub fn reach_px() -> f32 {
    REACH_TILES * half_w() as f32 * 2.0
}

/// The box a light paints: the pool round its foot (wider than tall, it lies
/// on the ground), the walls above it, the reflection below.
pub fn bounds(l: &FireLight) -> Rect {
    let rx = l.r * half_w() as f32 * 2.0;
    let ry = l.r * half_h() as f32 * 2.0;
    let up = (l.gsy - l.sy).max(0.0) + l.r * ppt() * 0.8;
    let down = ry.max(l.flame_h * 1.6 + 50.0);
    Rect::new((l.sx - rx) as i32 - 2, (l.sy - up) as i32 - 2, (l.sx + rx) as i32 + 3, (l.gsy + down) as i32 + 3)
}

/// The flicker: the flames jump about nine times a second (`civic::lick`),
/// and the light with them, over a slower breathing.
pub fn flicker(t: f32, seed: f32) -> (f32, f32, f32, f32) {
    let tq = (t * 9.0 + seed * 13.0).floor() as i32;
    let jump = crate::tex::hash2(tq, (seed * 977.0) as i32, 0x51);
    let k = 0.84 + 0.07 * (t * 11.3 + seed).sin() + 0.04 * (t * 23.1 + 1.3 + seed).sin() + 0.12 * (jump - 0.5);
    // The light's centre moves with the flames: the shadows it throws move.
    let dx = 0.07 * (t * 7.1 + seed * 2.0).sin() + 0.05 * (jump - 0.5);
    let dy = 0.07 * (t * 5.3 + 2.0 + seed).sin();
    let dz = 5.0 * (t * 9.7 + seed * 3.0).sin() + 6.0 * (jump - 0.5);
    (k, dx, dy, dz)
}

/// A small thing that throws a shadow but is not in the height field (a fire
/// engine at the kerb): tile centre, radius (tiles), height (px above ground).
#[derive(Clone, Copy, Debug)]
pub struct Blocker {
    pub x: f32,
    pub y: f32,
    pub r: f32,
    pub h: f32,
}

/// Samples per tile of the shadow grid.
const GN: f32 = 4.0;

/// The fire's shadows on the ground round it: 1 lit, 0 in shadow, on a grid of
/// `GN` samples a tile over the light's reach.
struct Grid {
    x0: f32,
    y0: f32,
    w: usize,
    h: usize,
    v: Vec<f32>,
}

impl Grid {
    fn build(l: &FireLight, field: &HeightField, blockers: &[Blocker]) -> Self {
        let x0 = l.lx - l.r;
        let y0 = l.ly - l.r;
        let w = (l.r * 2.0 * GN) as usize + 2;
        let h = w;
        let mut v = vec![1.0f32; w * h];
        for j in 0..h {
            for i in 0..w {
                let gx = x0 + i as f32 / GN;
                let gy = y0 + j as f32 / GN;
                let (dx, dy) = (l.lx - gx, l.ly - gy);
                let dxy = (dx * dx + dy * dy).sqrt();
                if dxy > l.r || dxy < 0.3 {
                    continue;
                }
                let (g0, ..) = field.nearest(gx, gy);
                let z0 = g0 + 2.0;
                let steps = (dxy * 5.0).ceil().max(2.0) as i32;
                let mut block = 0.0f32;
                for s in 1..steps {
                    let u = s as f32 / steps as f32;
                    // The burning wall itself stands just behind the light.
                    if dxy * (1.0 - u) < 0.28 {
                        break;
                    }
                    let (px, py) = (gx + dx * u, gy + dy * u);
                    let line = z0 + (l.lz - z0) * u;
                    let (_, top, lo, half) = field.nearest(px, py);
                    if top > line + 1.0 && lo <= line {
                        block += if half { 0.5 } else { ((top - line) / 6.0).clamp(0.3, 1.0) };
                    }
                    for b in blockers {
                        let (ex, ey) = (px - b.x, py - b.y);
                        if ex * ex + ey * ey < b.r * b.r && line < g0 + b.h {
                            block += 0.6;
                        }
                    }
                    if block >= 1.0 {
                        break;
                    }
                }
                v[j * w + i] = 1.0 - block.min(1.0);
            }
        }
        Self { x0, y0, w, h, v }
    }

    #[inline]
    fn at(&self, x: f32, y: f32) -> f32 {
        let fx = ((x - self.x0) * GN).clamp(0.0, self.w as f32 - 1.001);
        let fy = ((y - self.y0) * GN).clamp(0.0, self.h as f32 - 1.001);
        let (i, j) = (fx as usize, fy as usize);
        let (tx, ty) = (fx - i as f32, fy - j as f32);
        let a = self.v[j * self.w + i];
        let b = self.v[j * self.w + i + 1];
        let c = self.v[(j + 1) * self.w + i];
        let d = self.v[(j + 1) * self.w + i + 1];
        let ab = a + (b - a) * tx;
        let cd = c + (d - c) * tx;
        ab + (cd - ab) * ty
    }
}

thread_local! {
    static GRIDS: std::cell::RefCell<Vec<(u64, std::rc::Rc<Grid>)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The shadow grid for a light, kept for the frame: a frame repaints several
/// damage boxes, each calls [`apply`].
fn grid_for(l: &FireLight, field: &HeightField, blockers: &[Blocker]) -> std::rc::Rc<Grid> {
    let mut key: u64 = 0xcbf2_9ce4_8422_2325;
    for v in [l.lx, l.ly, l.lz, l.r, field.max_occl, field.w as f32, blockers.len() as f32] {
        key = (key ^ v.to_bits() as u64).wrapping_mul(0x1000_0000_01b3);
    }
    for b in blockers {
        key = (key ^ (b.x.to_bits() as u64) << 7 ^ b.y.to_bits() as u64).wrapping_mul(0x1000_0000_01b3);
    }
    if let Some(g) = GRIDS.with(|c| c.borrow().iter().find(|e| e.0 == key).map(|e| e.1.clone())) {
        return g;
    }
    let g = std::rc::Rc::new(Grid::build(l, field, blockers));
    GRIDS.with(|c| {
        let mut c = c.borrow_mut();
        if c.len() >= 24 {
            c.remove(0);
        }
        c.push((key, g.clone()));
    });
    g
}

/// The colour of firelight (warm: more red than a lamp's sodium).
const FIRE_RGB: [f32; 3] = [255.0, 138.0, 52.0];

/// Light the frame (inside its clip) with the fires. `depth` is the static
/// layer's painter keys: odd = the ground and what grows on it, even = what
/// the city built, 0 = the sky.
#[allow(clippy::too_many_arguments)]
pub fn apply(
    fb: &mut Framebuffer,
    depth: &[u16],
    cam: &Camera,
    field: &HeightField,
    map: &TileMap,
    lights: &[FireLight],
    blockers: &[Blocker],
    env: Env,
    t: f32,
) {
    let started = std::time::Instant::now();
    // Strong at night and dusk, subtle by day.
    let strength = 0.16 + 0.84 * env.dark.clamp(0.0, 1.0);
    let clip = fb.clip();
    let (hw, hh) = (half_w() as f32, half_h() as f32);
    let fw = fb.w;
    for l in lights {
        if l.i < 0.01 {
            continue;
        }
        let b = bounds(l).intersect(&clip).intersect(&l.keep);
        if b.is_empty() {
            continue;
        }
        let grid = grid_for(l, field, blockers);
        let r2 = l.r * l.r;
        let gain = l.i * strength;
        let halo_k = gain * (0.05 + 0.3 * env.fog + 0.14 * env.rain);
        let halo_r = 1.6 * ppt() * (1.0 + env.fog);
        let halo_box = Rect::new((l.sx - 2.0 * halo_r) as i32, (l.sy - 2.0 * halo_r) as i32, (l.sx + 2.0 * halo_r) as i32 + 1, (l.sy + 2.0 * halo_r) as i32 + 1);
        // Tiles are looked up only where a reflection could be.
        let ir = l.r.ceil() as i32;
        let water_near = (-ir..=ir).any(|dy| (-ir..=ir).any(|dx| map.get(l.lx as i32 + dx, l.ly as i32 + dy).is_some_and(|t| t.is_water())));
        let look_tiles = water_near || env.wet > 0.05;
        // The ground pool is lit from the whole burning face, most of it lower
        // than the flames' centre: the light's height counts half.
        let dz_g = (l.lz - l.gz) / zpt() * 0.5;
        let refl_len = l.flame_h * 1.4 + 40.0;
        // How much light reaches the surface a pixel shows, and how shiny it
        // is (before the reflection's streak).
        let sample = |x: f32, y: f32, k: u16| -> (f32, f32) {
            if k == 0 {
                return (0.0, 0.0);
            }
            let d = crate::actors::key_diagonal(k) as f32;
            let am = (x - cam.ox as f32) / hw;
            // The ground under the pixel, if it is ground.
            let raw = (y - cam.oy as f32 + l.gz) / hh;
            let bsum = raw.clamp(d - 0.5, d + 1.5);
            let (gx, gy) = ((am + bsum) * 0.5, (bsum - am) * 0.5);
            // Out of reach whether it is ground or a wall: nothing to work out.
            if k & 1 == 0 {
                let (dx, dy) = (l.lx - gx, l.ly - gy);
                let far_ground = dx * dx + dy * dy + dz_g * dz_g >= r2;
                let wb = d + 1.5;
                let (wx, wy) = ((am + wb) * 0.5, (wb - am) * 0.5);
                let wz = cam.oy as f32 + wb * hh - y;
                let (ex, ey, ez) = (l.lx - wx, l.ly - wy, (l.lz - wz) / zpt());
                if far_ground && ex * ex + ey * ey + ez * ez >= r2 {
                    return (0.0, 0.0);
                }
            }
            // Odd keys are the ground and what grows on it. A park, a plaza or
            // a car park is drawn with a building's key: follow the view ray
            // back from the ground point toward the camera; if something stands
            // in its way the pixel is a wall or a roof, else it is flat ground.
            let ground = k & 1 == 1 || {
                let span = (d + 2.0 - raw).clamp(0.0, 14.0);
                let (rx, ry) = ((am + raw) * 0.5, (raw - am) * 0.5);
                let mut flat = true;
                let mut s = 0.0f32;
                while s <= span {
                    let (g, top, lo, _) = field.nearest(rx + s * 0.5, ry + s * 0.5);
                    let z = l.gz + s * hh;
                    if top - g >= 4.0 && top > z - 1.0 && lo <= z {
                        flat = false;
                        break;
                    }
                    s += 0.5;
                }
                flat
            };
            if ground {
                let (dx, dy) = (l.lx - gx, l.ly - gy);
                let d2 = dx * dx + dy * dy + dz_g * dz_g;
                if d2 >= r2 {
                    return (0.0, 0.0);
                }
                let q = 1.0 - d2 / r2;
                let fall = q * q / (1.0 + d2 * 0.22);
                let lambert = 0.5 + 0.5 * (dz_g * dz_g / d2.max(0.01)).min(1.0);
                let mut a = fall * lambert * grid.at(gx, gy);
                let mut refl = 0.0;
                if look_tiles {
                    let tile = map.get(gx.floor() as i32, gy.floor() as i32);
                    if tile.is_some_and(|t| t.is_water()) {
                        // Water is dark and shiny: little diffuse light, the
                        // fire's image instead.
                        a *= 0.3;
                        refl = 0.9;
                    } else if env.wet > 0.05 {
                        let lane = tile.is_some_and(|t| t.kind.is_work_surface());
                        refl = env.wet * if lane { 0.6 } else { 0.22 };
                    }
                }
                return (a, refl);
            }
            // A wall or a roof: on the front of its building.
            let bsum = d + 1.5;
            let (wx, wy) = ((am + bsum) * 0.5, (bsum - am) * 0.5);
            let wz = cam.oy as f32 + bsum * hh - y;
            let (dx, dy) = (l.lx - wx, l.ly - wy);
            let dz = (l.lz - wz) / zpt();
            let d2 = dx * dx + dy * dy + dz * dz;
            if d2 >= r2 {
                return (0.0, 0.0);
            }
            let q = 1.0 - d2 / r2;
            let fall = q * q / (1.0 + d2 * 0.22);
            let own = k >= l.own.0 && k <= l.own.1;
            // Facing the fire (a building behind it or beside it: whichever
            // front face catches it) or turned away (one in front of it, seen
            // from its far side).
            let face = (dx.max(dy) / d2.sqrt().max(0.01)).max(0.0);
            let facing = if own { 0.45 + 0.55 * face } else { 0.08 + 0.92 * face };
            // What stands between the fire and the wall's foot shades its
            // lower part.
            let shade = if own {
                1.0
            } else {
                let foot = grid.at(wx + 0.3, wy + 0.3);
                let up = ((wz - l.gz) / (l.lz - l.gz + 24.0)).clamp(0.0, 1.0);
                foot + (1.0 - foot) * up
            };
            (fall * facing * shade, 0.0)
        };
        // B320: a composite worker holds a window onto some rows of the frame, not the whole
        // thing: address the pixels by whole-frame number and let `band_mut` hand back the slice
        // of that window plus the number of its first pixel.
        let (px_buf, base) = fb.band_mut();
        let mut shade_px = |x: i32, y: i32, (a, refl0): (f32, f32)| {
            let mut refl = 0.0f32;
            // The reflection: the fire's image in the water or the wet street
            // below it, broken by ripples.
            if refl0 > 0.0 && (y as f32) > l.gsy {
                let yf = y as f32;
                let along = (yf - l.gsy) / refl_len;
                let reach = l.half_w * 2.4 + 6.0 + 0.1 * (yf - l.gsy);
                if along < 1.0 && (x as f32 - l.sx).abs() < reach {
                    let ripple = (yf * 0.8 + t * 6.0).sin() * (1.2 + 0.05 * (yf - l.gsy)) + (yf * 2.3 - t * 4.0).sin() * 0.8;
                    let wid = l.half_w * (0.6 + 0.6 * along) + 2.0;
                    let dx = (x as f32 - l.sx - ripple) / wid;
                    if dx.abs() < 2.0 {
                        let broken = 0.6 + 0.4 * (yf * 1.7 - t * 9.0).sin();
                        refl = refl0 * (-dx * dx).exp() * (1.0 - along).powf(1.5) * broken;
                    }
                }
            }
            let halo = if halo_k > 0.004 && x >= halo_box.x0 && x < halo_box.x1 && y >= halo_box.y0 && y < halo_box.y1 {
                let (sdx, sdy) = (x as f32 - l.sx, y as f32 - l.sy);
                let q = (sdx * sdx + sdy * sdy) / (halo_r * halo_r);
                if q < 4.0 { halo_k * (-q).exp() } else { 0.0 }
            } else {
                0.0
            };
            if a < 0.002 && refl < 0.01 && halo < 0.002 {
                return;
            }
            let i = y as usize * fw + x as usize;
            let Some(&px) = px_buf.get(i.wrapping_sub(base)) else {
                return; // not a pixel this buffer holds (a window holds only its rows)
            };
            let (cr, cg, cb) = (palette::r(px) as f32, palette::g(px) as f32, palette::b(px) as f32);
            let lum = (0.3 * cr + 0.59 * cg + 0.11 * cb) / 255.0;
            // A surface gives back by what it is (a pale wall more than black
            // glass); already-bright pixels (the flames, a lamp) take little
            // more.
            let albedo = (0.3 + 1.5 * lum) * (1.0 - lum * lum * lum);
            let lit = a * gain * 1.6 * albedo + refl * gain * 0.9 + halo;
            if lit < 0.002 {
                return;
            }
            let m = 1.0 + a * gain * 2.2 * (1.0 - lum);
            let nr = (cr * m + FIRE_RGB[0] * lit).min(255.0);
            let ng = (cg * (1.0 + (m - 1.0) * 0.55) + FIRE_RGB[1] * lit).min(255.0);
            let nb = (cb + FIRE_RGB[2] * lit * 0.6).min(255.0);
            if let Some(p) = px_buf.get_mut(i.wrapping_sub(base)) {
                *p = palette::with_alpha(palette::rgb(nr as u8, ng as u8, nb as u8), palette::alpha(px));
            }
        };
        // In 2x2 blocks: where all four show the same thing (most of the
        // pool), the light is worked out once for the block.
        let key = |x: i32, y: i32| depth.get(y as usize * fw + x as usize).copied().unwrap_or(0);
        // Blocks sit on even screen pixels whatever the clip, so a partial
        // repaint gives the same pixels as a whole frame.
        let fh = (depth.len() / fw.max(1)) as i32;
        let inside = |x: i32, y: i32| x >= b.x0 && x < b.x1 && y >= b.y0 && y < b.y1;
        let mut y = b.y0 & !1;
        while y < b.y1 {
            let mut x = b.x0 & !1;
            while x < b.x1 {
                let k = key(x, y);
                let whole = x + 1 < fw as i32 && y + 1 < fh && key(x + 1, y) == k && key(x, y + 1) == k && key(x + 1, y + 1) == k;
                let s = if whole { Some(sample(x as f32 + 0.5, y as f32 + 0.5, k)) } else { None };
                for (px, py) in [(x, y), (x + 1, y), (x, y + 1), (x + 1, y + 1)] {
                    if inside(px, py) {
                        shade_px(px, py, s.unwrap_or_else(|| sample(px as f32, py as f32, key(px, py))));
                    }
                }
                x += 2;
            }
            y += 2;
        }
    }
    APPLY_NS.fetch_add(started.elapsed().as_nanos() as u64, std::sync::atomic::Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_glow_is_the_heat_weighted_centre() {
        let mut g = FireGlow::default();
        g.add(10.0, 20.0, 1.0, 12.0);
        g.add(30.0, 20.0, 3.0, 30.0);
        assert!((g.sx - 25.0).abs() < 1e-4);
        assert_eq!(g.heat, 4.0);
        assert_eq!((g.x0, g.x1, g.flame_h), (10.0, 30.0, 30.0));
    }

    /// A flat map with a wall from (8, 3) to (9, 15), 60 px tall; the frame a
    /// dark ground whose painter keys are each pixel's own tile diagonal.
    fn rig() -> (TileMap, HeightField, Camera, Framebuffer, Vec<u16>) {
        let map = TileMap::fill(24, 24, map::Tile::flat(0), 1);
        let mut field = HeightField::new(&map);
        field.stamp_rect(8.0, 3.0, 9.0, 15.0, 60.0);
        let cam = Camera::new(900, 60);
        let (w, h) = (1800usize, 900usize);
        let mut fb = Framebuffer::new(w, h);
        let mut depth = vec![0u16; w * h];
        for y in 0..h {
            let d = ((y as f32 - cam.oy as f32) / half_h() as f32).floor() as i32;
            for x in 0..w {
                fb.put(x as i32, y as i32, palette::rgb(40, 42, 52));
                depth[y * w + x] = if d >= 0 { crate::actors::static_key(d, false) } else { 0 };
            }
        }
        (map, field, cam, fb, depth)
    }

    fn light_at(cam: &Camera, x: f32, y: f32, z: f32, keep: Rect) -> FireLight {
        let s = cam.project(x, y, z as i32);
        let g = cam.project(x, y, 0);
        FireLight { lx: x, ly: y, lz: z, gz: 0.0, sx: s.0, sy: s.1, gsy: g.1, i: 1.0, r: 6.0, half_w: 10.0, flame_h: 30.0, own: (0, 0), keep }
    }

    fn red_at(fb: &Framebuffer, cam: &Camera, x: f32, y: f32) -> i32 {
        let p = cam.project(x, y, 0);
        palette::r(fb.px()[p.1 as usize * fb.w + p.0 as usize]) as i32
    }

    #[test]
    fn the_light_falls_off_and_a_wall_hides_the_ground_behind_it() {
        let (map, field, cam, mut fb, depth) = rig();
        let all = Rect::new(0, 0, fb.w as i32, fb.h as i32);
        let l = light_at(&cam, 6.0, 9.0, 40.0, all);
        let env = Env { dark: 1.0, ..Default::default() };
        apply(&mut fb, &depth, &cam, &field, &map, &[l], &[], env, 0.0);
        let near = red_at(&fb, &cam, 5.0, 9.0);
        let open = red_at(&fb, &cam, 2.0, 9.0);
        let behind = red_at(&fb, &cam, 10.0, 9.0);
        assert!(near > open && open > 40, "falloff: near {near}, 4 tiles {open}");
        // 4 tiles away behind the wall, against 4 tiles away in the open.
        assert!(behind < open, "shadow: behind the wall {behind}, open {open}");
        assert!(behind <= 42, "behind the wall stays dark: {behind}");
        // Out of reach: untouched.
        assert_eq!(red_at(&fb, &cam, 6.0, 20.0), 40);
    }

    #[test]
    fn a_partial_repaint_matches_the_whole_frame() {
        let (map, field, cam, fb0, depth) = rig();
        let all = Rect::new(0, 0, fb0.w as i32, fb0.h as i32);
        let l = light_at(&cam, 6.0, 9.0, 40.0, all);
        let env = Env { dark: 1.0, wet: 0.8, rain: 0.5, ..Default::default() };
        let mut whole = fb0.clone();
        apply(&mut whole, &depth, &cam, &field, &map, &[l], &[], env, 1.7);
        let mut parts = fb0.clone();
        let mut y = 0;
        while y < parts.h as i32 {
            let mut x = 0;
            while x < parts.w as i32 {
                parts.set_clip(Rect::new(x, y, x + 37, y + 23));
                apply(&mut parts, &depth, &cam, &field, &map, &[l], &[], env, 1.7);
                x += 37;
            }
            y += 23;
        }
        assert!(whole.px() == parts.px(), "a repaint in odd boxes must give the same pixels");
    }

    #[test]
    fn strong_at_night_subtle_by_day_and_never_outside_its_box() {
        let (map, field, cam, fb0, depth) = rig();
        let keep = Rect::new(0, 0, 900, 900);
        let l = light_at(&cam, 6.0, 9.0, 40.0, keep);
        let lift = |dark: f32| {
            let mut fb = fb0.clone();
            apply(&mut fb, &depth, &cam, &field, &map, &[l], &[], Env { dark, ..Default::default() }, 0.0);
            let n: i64 = fb.px().iter().zip(fb0.px()).map(|(a, b)| palette::r(*a) as i64 - palette::r(*b) as i64).sum();
            let outside = (0..fb.h).any(|y| (900..fb.w).any(|x| fb.px()[y * fb.w + x] != fb0.px()[y * fb.w + x]));
            (n, outside)
        };
        let (night, o1) = lift(1.0);
        let (day, o2) = lift(0.0);
        assert!(day > 0 && day * 3 < night, "day {day} vs night {night}");
        assert!(!o1 && !o2, "the light painted outside its damage box");
    }

    #[test]
    fn wet_streets_and_water_show_the_fire_below_it() {
        let (mut map, field, cam, fb0, depth) = rig();
        let all = Rect::new(0, 0, fb0.w as i32, fb0.h as i32);
        let l = light_at(&cam, 6.0, 9.0, 40.0, all);
        let below = |fb: &Framebuffer| {
            // A column straight under the light, against one to its side.
            let (x, y) = (l.sx as i32, l.gsy as i32 + 12);
            (palette::r(fb.px()[y as usize * fb.w + x as usize]) as i32, palette::r(fb.px()[y as usize * fb.w + (x + 60) as usize]) as i32)
        };
        let mut dry = fb0.clone();
        apply(&mut dry, &depth, &cam, &field, &map, &[l], &[], Env { dark: 1.0, ..Default::default() }, 0.0);
        let mut wet = fb0.clone();
        apply(&mut wet, &depth, &cam, &field, &map, &[l], &[], Env { dark: 1.0, wet: 1.0, ..Default::default() }, 0.0);
        assert!(below(&wet).0 > below(&dry).0 + 4, "wet {:?} dry {:?}", below(&wet), below(&dry));
        for y in 0..24 {
            for x in 0..24 {
                let mut t = map.at(x, y);
                t.kind = map::Kind::Water;
                map.set(x, y, t);
            }
        }
        let mut sea = fb0.clone();
        apply(&mut sea, &depth, &cam, &field, &map, &[l], &[], Env { dark: 1.0, ..Default::default() }, 0.0);
        let (c, side) = below(&sea);
        assert!(c > side + 8, "a streak under the fire on water: {c} vs {side} beside it");
    }

    #[test]
    fn the_flicker_moves_and_stays_in_range() {
        let mut seen = std::collections::BTreeSet::new();
        for i in 0..200 {
            let (k, dx, dy, dz) = flicker(i as f32 * 0.037, 1.3);
            assert!((0.6..1.05).contains(&k), "{k}");
            assert!(dx.abs() < 0.15 && dy.abs() < 0.1 && dz.abs() < 12.0);
            seen.insert((k * 100.0) as i32);
        }
        assert!(seen.len() > 10, "the light must flicker");
    }
}
