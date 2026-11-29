//! B268 (H258 04): the quay's coping and wall are drawn on the quay.
//!
//! The wall's projection helper used the offset inside the tile as the tile
//! coordinate, so every quay painted its stone band a few tiles from the
//! map's origin, over whatever stood there (a back-row tower, the sky).
//!
//! Its own file (own process): it selects the product scale.

use map::TileMap;
use render::iso::Camera;
use render::rail::HarbourLook;
use render::Framebuffer;

fn harbour(dir: (i32, i32), quay: Vec<(i32, i32)>) -> HarbourLook {
    HarbourLook { quay, water_dir: dir, piers: vec![], moored: vec![], shed: (0, 0, 0, 0), cranes: vec![] }
}

/// Bounding box of every painted pixel.
fn painted(fb: &Framebuffer) -> Option<(i32, i32, i32, i32)> {
    let mut b: Option<(i32, i32, i32, i32)> = None;
    for y in 0..fb.h {
        for x in 0..fb.w {
            if fb.px()[y * fb.w + x] >> 24 != 0 {
                let (x, y) = (x as i32, y as i32);
                b = Some(b.map_or((x, y, x, y), |(a, c, d, e)| (a.min(x), c.min(y), d.max(x), e.max(y))));
            }
        }
    }
    b
}

fn check(dir: (i32, i32), quay: Vec<(i32, i32)>) {
    render::worldscale::init_product();
    let mut m: TileMap = map::generate_with(5, 60, 60, Some(map::Biome::Temperate)).expect("map");
    for &(x, y) in &quay {
        m.with_tile_mut(x, y, |t| {
            t.corner = [3; 4];
        });
    }
    let cam = Camera::new(1500, 400);
    // The box round the quay's tiles, 80 px of slack for the wall's drop and the revetment.
    let (mut x0, mut y0, mut x1, mut y1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    for &(x, y) in &quay {
        for p in cam.corners(x, y, m.at(x, y).corner.map(|c| c as f32)) {
            x0 = x0.min(p.0 as i32);
            y0 = y0.min(p.1 as i32);
            x1 = x1.max(p.0 as i32);
            y1 = y1.max(p.1 as i32);
        }
    }
    let h = harbour(dir, quay);
    let mut fb = Framebuffer::new(3200, 1400);
    render::transit::draw_harbour(&mut fb, &cam, &m, &h, 0.0);
    let (a, b, c, d) = painted(&fb).expect("the quay paints something");
    assert!(
        a >= x0 - 120 && c <= x1 + 120 && b >= y0 - 120 && d <= y1 + 120,
        "dir {dir:?}: harbour paint ({a},{b})..({c},{d}) strays outside the quay box ({x0},{y0})..({x1},{y1})"
    );
}

#[test]
fn a_quay_with_water_at_plus_x_paints_on_its_tiles() {
    check((1, 0), (8..13).map(|y| (14, y)).collect());
}

#[test]
fn a_quay_with_water_at_plus_y_paints_on_its_tiles() {
    check((0, 1), (8..13).map(|x| (x, 14)).collect());
}
