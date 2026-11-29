//! Calendar events art (B212 stage 2): the Christmas market (wooden huts with
//! snow on the roofs, a lit tree, warm strings of bulbs), Halloween's lit
//! pumpkins, the crowd barriers along a closed course, the marathon's water
//! table. Sizes follow the person's ratio in the product view (D142: a hut is
//! ~3 m wide, ~2.6 m to the ridge; a barrier panel 2.3 m long, 1.1 m high).

use super::{iso_box, lantern, Square};
use crate::framebuffer::Framebuffer;
use crate::iso::Camera;
use crate::palette::{self, Color};

/// Pixels per metre for spectacle props: the person's ratio in the product
/// view, the old 1x art's elsewhere.
fn ppm() -> f32 {
    if crate::worldscale::is_real() { crate::worldscale::PX_PER_M } else { 5.0 }
}

const WOOD: Color = palette::rgb(0x7a, 0x52, 0x30);
const WOOD_DARK: Color = palette::rgb(0x52, 0x36, 0x20);
const SNOW: Color = palette::rgb(0xf2, 0xf4, 0xf8);

/// A Christmas-market hut: a timber booth with a pitched roof (snow on it in
/// snow), an open counter with goods and a warm lit interior after dark.
pub fn xmas_hut(fb: &mut Framebuffer, cam: &Camera, x: f32, y: f32, level: u8, v: u8, snow: bool, lit: bool) {
    let base = level as i32 * crate::iso::height_unit();
    let k = ppm();
    let (w, wall, ridge) = ((1.5 * k) as i32, (2.1 * k) as i32, (0.8 * k) as i32);
    let (bx, by) = cam.project(x, y, base);
    let (bx, by) = (bx as i32, by as i32);
    // Walls: a box face toward the camera, planks marked.
    fb.fill_rect(bx - w, by - wall, 2 * w + 1, wall, WOOD);
    for px in (bx - w..=bx + w).step_by(3) {
        fb.fill_rect(px, by - wall, 1, wall, WOOD_DARK);
    }
    // The open counter: a lit opening and a shelf with goods.
    let (ow, oh) = (w - 3, wall / 2);
    let inside = if lit { palette::rgb(0xff, 0xc8, 0x70) } else { palette::rgb(0x3a, 0x2a, 0x1c) };
    fb.fill_rect(bx - ow, by - wall + 4, 2 * ow + 1, oh, inside);
    let goods = [
        palette::rgb(0xc8, 0x30, 0x28), // gingerbread hearts, red icing
        palette::rgb(0xe8, 0xb0, 0x40), // candles, straw stars
        palette::rgb(0x3a, 0x7a, 0x3a), // greenery
        palette::rgb(0xb0, 0x68, 0x30), // lebkuchen
        palette::rgb(0xd8, 0xd8, 0xe0), // glass baubles
    ];
    let shelf = by - wall + 4 + oh;
    fb.fill_rect(bx - ow - 1, shelf, 2 * ow + 3, 2, WOOD_DARK);
    for i in 0..(2 * ow) / 2 {
        let c = goods[(i as usize + v as usize) % goods.len()];
        fb.put(bx - ow + i * 2, shelf - 1, c);
        fb.put(bx - ow + i * 2 + 1, shelf - 1, palette::shade(c, 0.8));
    }
    // Pitched roof: two slopes meeting at a ridge, overhanging the walls.
    let top = by - wall;
    for dy in 0..ridge {
        let half = w + 2 - (dy * (w + 2)) / ridge.max(1);
        let c = if snow { palette::shade(SNOW, 0.92 + 0.08 * (dy % 2) as f32) } else if v % 2 == 0 { palette::rgb(0x8a, 0x2a, 0x22) } else { palette::rgb(0x2a, 0x5a, 0x34) };
        fb.fill_rect(bx - half, top - dy, 2 * half + 1, 1, c);
    }
    // The eave edge (and an icicle line in snow).
    fb.fill_rect(bx - w - 2, top, 2 * w + 5, 1, if snow { SNOW } else { WOOD_DARK });
    // A string of warm bulbs along the eave.
    if lit {
        for i in (0..2 * w + 3).step_by(3) {
            fb.put_blended(bx - w - 1 + i, top + 1, palette::rgb(0xff, 0xe8, 0xa8), 1.0);
            fb.put_blended(bx - w - 1 + i, top + 2, palette::rgb(0xff, 0xc8, 0x60), 0.35);
        }
    }
}

/// The square's Christmas tree: a tall fir (~9 m), lit with warm bulbs and a
/// star after dark, snow on the boughs in snow.
pub fn xmas_tree(fb: &mut Framebuffer, cam: &Camera, x: f32, y: f32, level: u8, snow: bool, lit: bool, seed: u32) {
    let base = level as i32 * crate::iso::height_unit();
    let k = ppm();
    let h = (9.0 * k) as i32;
    let r = (2.4 * k) as i32;
    let (bx, by) = cam.project(x, y, base);
    let (bx, by) = (bx as i32, by as i32);
    fb.fill_rect(bx - 2, by - (0.9 * k) as i32, 5, (0.9 * k) as i32, WOOD_DARK);
    let fir = palette::rgb(0x1e, 0x4a, 0x2c);
    // Tiers: each a triangle, the lower ones wider.
    let tiers = 4;
    for t in 0..tiers {
        let ty0 = by - (0.7 * k) as i32 - t * h / (tiers + 1);
        let th = h * 2 / (tiers + 1);
        let tr = r - t * r / (tiers + 1);
        for dy in 0..th {
            let half = tr * (th - dy) / th;
            let c = palette::shade(fir, 0.85 + 0.25 * ((dy + t) % 3 == 0) as i32 as f32);
            fb.fill_rect(bx - half, ty0 - dy, 2 * half + 1, 1, c);
            if snow && dy % 5 == 0 && half > 2 {
                fb.fill_rect(bx - half + 1, ty0 - dy, half, 1, SNOW);
            }
        }
    }
    if lit {
        let top = by - (0.7 * k) as i32 - h;
        let bulbs = [palette::rgb(0xff, 0xe8, 0xa0), palette::rgb(0xff, 0xc0, 0x50), palette::rgb(0xff, 0xf4, 0xd8)];
        let n = (h as f32 * 0.9) as i32;
        for i in 0..n {
            let f = i as f32 / n as f32;
            let yy = top + (f * h as f32) as i32 + 4;
            let half = (r as f32 * f) as i32;
            let hx = crate::tex::hash1(seed ^ (i as u32).wrapping_mul(0x9E37_79B1));
            let xx = bx + ((hx - 0.5) * 2.0 * half as f32) as i32;
            fb.put_blended(xx, yy, bulbs[i as usize % 3], 1.0);
            fb.put_blended(xx + 1, yy, bulbs[i as usize % 3], 0.4);
        }
        // The star.
        for (dx, dy) in [(0, 0), (-1, 0), (1, 0), (0, -1), (0, 1), (-2, 0), (2, 0), (0, -2)] {
            fb.put_blended(bx + dx, top - 2 + dy, palette::rgb(0xff, 0xf0, 0x90), 1.0);
        }
    }
}

/// Warm strings of bulbs across the market's aisles (drawn per frame, lit
/// after dusk).
pub fn xmas_lights(fb: &mut Framebuffer, cam: &Camera, sq: &Square, lit: bool) {
    let base = sq.level as i32 * crate::iso::height_unit();
    let hgt = (3.2 * ppm()) as i32;
    let warm = [palette::rgb(0xff, 0xec, 0xb0), palette::rgb(0xff, 0xd0, 0x78), palette::rgb(0xff, 0xf6, 0xe0)];
    for (li, (x0, y0, x1, y1)) in sq.lantern_lines().into_iter().enumerate() {
        let a = cam.project(x0, y0, base + hgt);
        let b = cam.project(x1, y1, base + hgt);
        let n = (((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt() / 5.0).max(4.0) as i32;
        for i in 1..n {
            let f = i as f32 / n as f32;
            let x = a.0 + (b.0 - a.0) * f;
            let y = a.1 + (b.1 - a.1) * f + f * (1.0 - f) * 4.0 * 4.0;
            if lit {
                fb.put_blended(x as i32, y as i32, warm[(i as usize + li) % 3], 1.0);
                fb.put_blended(x as i32, y as i32 + 1, warm[(i as usize + li) % 3], 0.3);
            } else {
                fb.put(x as i32, y as i32, palette::rgb(0x40, 0x3c, 0x34));
            }
        }
    }
    let _ = lantern;
}

/// A jack-o'-lantern on a doorstep (~0.35 m): orange, a carved face glowing
/// after dark.
pub fn pumpkin(fb: &mut Framebuffer, x: i32, y: i32, lit: bool) {
    let k = ppm();
    let r = ((0.22 * k) as i32).max(2);
    let body = palette::rgb(0xe0, 0x6a, 0x10);
    for dy in -r..=r / 2 + 1 {
        for dx in -r - 1..=r + 1 {
            let e = (dx * dx) as f32 / ((r + 1) * (r + 1)) as f32 + (dy * dy) as f32 / (r * r) as f32;
            if e <= 1.0 {
                let c = if dx.rem_euclid(3) == 0 { palette::shade(body, 0.82) } else { body };
                fb.put(x + dx, y + dy - r / 2, c);
            }
        }
    }
    fb.put(x, y - r - r / 2 - 1, palette::rgb(0x3a, 0x5a, 0x20));
    let face = if lit { palette::rgb(0xff, 0xe0, 0x60) } else { palette::rgb(0x40, 0x20, 0x08) };
    fb.put(x - 1, y - r / 2 - 1, face);
    fb.put(x + 1, y - r / 2 - 1, face);
    for dx in -1..=1 {
        fb.put(x + dx, y - r / 2 + 1, face);
    }
    if lit {
        // The candle's glow on the step and the wall behind: a soft warm halo.
        let g = r + 5;
        for dy in -g..=g / 2 {
            for dx in -g..=g {
                let d2 = (dx * dx + dy * dy * 3) as f32 / (g * g) as f32;
                if d2 < 1.0 {
                    fb.put_blended(x + dx, y + dy, palette::rgb(0xff, 0x9a, 0x30), (1.0 - d2) * 0.22);
                }
            }
        }
    }
}

/// One crowd-control barrier panel (steel, ~2.3 m x 1.1 m) along a closed
/// road, at tile (x, y); `along_x` = the road runs along x.
pub fn barrier(fb: &mut Framebuffer, cam: &Camera, x: f32, y: f32, level: u8, along_x: bool) {
    let base = level as i32 * crate::iso::height_unit();
    let k = ppm();
    let hgt = (1.1 * k) as i32;
    let half = 0.16;
    let (a, b) = if along_x { ((x - half, y), (x + half, y)) } else { ((x, y - half), (x, y + half)) };
    let steel = palette::rgb(0xc8, 0xcc, 0xd2);
    let pa = cam.project(a.0, a.1, base);
    let pb = cam.project(b.0, b.1, base);
    let ta = cam.project(a.0, a.1, base + hgt);
    let tb = cam.project(b.0, b.1, base + hgt);
    fb.line(pa, ta, palette::shade(steel, 0.8));
    fb.line(pb, tb, palette::shade(steel, 0.8));
    fb.line(ta, tb, steel);
    let m = |p: (f32, f32), q: (f32, f32), f: f32| (p.0 + (q.0 - p.0) * f, p.1 + (q.1 - p.1) * f);
    fb.line(m(pa, ta, 0.25), m(pb, tb, 0.25), palette::shade(steel, 0.85));
    // Vertical bars.
    for i in 1..5 {
        let f = i as f32 / 5.0;
        fb.line(m(pa, pb, f), m(ta, tb, f), palette::shade(steel, 0.9));
    }
    // Feet.
    fb.put(pa.0 as i32 - 1, pa.1 as i32, palette::shade(steel, 0.6));
    fb.put(pb.0 as i32 + 1, pb.1 as i32, palette::shade(steel, 0.6));
}

/// The marathon's water station: a trestle table of paper cups by the kerb.
pub fn water_table(fb: &mut Framebuffer, cam: &Camera, x: f32, y: f32, level: u8) {
    let base = level as i32 * crate::iso::height_unit();
    let k = ppm();
    let h = (0.8 * k) as i32;
    iso_box(fb, cam, (x - 0.22, y - 0.07, x + 0.22, y + 0.07), base, h - 2, h, palette::rgb(0xe8, 0xe8, 0xe8));
    let (px, py) = cam.project(x, y, base + h);
    for i in -5..=5 {
        fb.put(px as i32 + i * 2, py as i32 - 1, palette::rgb(0x58, 0x9c, 0xe0));
        fb.put(px as i32 + i * 2, py as i32 - 2, palette::rgb(0xf4, 0xf4, 0xf4));
    }
}
