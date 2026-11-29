//! B124 round 2 (D118): the police helicopter over a live chase, and its
//! searchlight at night.
//!
//! It rides in with the movers (`rail::Kind::Aircraft`, kind code [`CODE`]),
//! but is drawn on its own: the light reaches a few hundred pixels below the
//! machine, further than the movers' row index looks. The sprite is side-on
//! like every aircraft of the city, 48 px long (an 11 m machine beside a 41 px
//! bus), in the town's cruiser livery.

use crate::framebuffer::{Framebuffer, Rect};
use crate::iso::Camera;
use crate::palette::{self, Color};
use crate::rail::Body;

/// The aircraft kind code a mover's `set` carries for the helicopter.
pub const CODE: u8 = 14;

pub fn is_copter(b: &Body) -> bool {
    b.kind == crate::rail::Kind::Aircraft && b.set & 0x0f == CODE
}

/// Half the pool of light, in pixels across and down.
const POOL: (i32, i32) = (34, 17);

fn at(cam: &Camera, b: &Body) -> (i32, i32) {
    let p = cam.project(b.x, b.y, b.lift);
    (p.0 as i32, p.1 as i32)
}

/// The ground point under the light, on the screen. The glue puts it in
/// `trail[0]`; `trail[1].0` is the ground's height there.
fn aim(cam: &Camera, b: &Body) -> (i32, i32) {
    let t = b.trail[0];
    let p = cam.project(t.0, t.1, b.trail[1].0 as i32);
    (p.0 as i32, p.1 as i32)
}

fn lit(b: &Body) -> bool {
    b.night && b.phase > 0.02
}

/// Everything the helicopter paints.
pub fn rect(cam: &Camera, b: &Body) -> Rect {
    let (x, y) = at(cam, b);
    let mut r = Rect::new(x - 32, y - 22, x + 33, y + 16);
    if lit(b) {
        let (gx, gy) = aim(cam, b);
        r = r.union(&Rect::new(gx - POOL.0 - 1, gy - POOL.1 - 1, gx + POOL.0 + 2, gy + POOL.1 + 2));
    }
    r
}

/// The searchlight: a cone of lit air and the pool on the ground. The pool is
/// kept off whatever stands nearer the camera than the street it lies on.
pub fn light(fb: &mut Framebuffer, cam: &Camera, b: &Body, depth: &[u16]) {
    if !lit(b) {
        return;
    }
    let warm = palette::rgb(0xff, 0xf6, 0xd8);
    let k = b.phase.clamp(0.0, 1.0);
    let (x, y) = at(cam, b);
    let (gx, gy) = aim(cam, b);
    let (nx, ny) = (x + if b.dir.0 < 0.0 { -14 } else { 14 }, y + 8);
    let key = crate::actors::actor_key(b.trail[0].0.floor() as i32, b.trail[0].1.floor() as i32) + 4;
    let clip = fb.clip();
    let rows = (gy - ny).max(1);
    for yy in ny.max(clip.y0)..gy.min(clip.y1) {
        let u = (yy - ny) as f32 / rows as f32;
        let cx = nx as f32 + (gx - nx) as f32 * u;
        let half = 1.0 + (POOL.0 as f32 - 1.0) * u;
        let cov = k * (0.22 - 0.15 * u);
        for xx in ((cx - half) as i32).max(clip.x0)..((cx + half) as i32 + 1).min(clip.x1) {
            // Lower down, what stands nearer the camera covers the beam.
            if u > 0.35 && depth.get(yy as usize * fb.w + xx as usize).is_some_and(|z| *z > key) {
                continue;
            }
            let e = 1.0 - ((xx as f32 - cx) / (half + 0.5)).abs();
            fb.put_blended(xx, yy, warm, cov * e.clamp(0.0, 1.0));
        }
    }
    for dy in -POOL.1..=POOL.1 {
        for dx in -POOL.0..=POOL.0 {
            let d = ((dx as f32 / POOL.0 as f32).powi(2) + (dy as f32 / POOL.1 as f32).powi(2)).sqrt();
            let (px, py) = (gx + dx, gy + dy);
            if d >= 1.0 || px < clip.x0 || px >= clip.x1 || py < clip.y0 || py >= clip.y1 {
                continue;
            }
            if depth.get(py as usize * fb.w + px as usize).is_some_and(|z| *z > key) {
                continue;
            }
            // A bright core with a soft edge; the street shows through.
            let c = if d < 0.7 { 0.30 } else { 0.30 * (1.0 - (d - 0.7) / 0.3) };
            fb.put_blended(px, py, warm, k * c);
        }
    }
}

/// The machine. `b.age` turns the rotors, `b.set >> 4` is the livery.
pub fn draw(fb: &mut Framebuffer, cam: &Camera, b: &Body, glow: f32) {
    let (cx, cy) = at(cam, b);
    let left = b.dir.0 < 0.0;
    let (body, band) = match (b.set >> 4) % 3 {
        0 => (palette::rgb(0x24, 0x48, 0x9c), palette::rgb(0xf2, 0xf3, 0xf6)),
        1 => (palette::rgb(0xf2, 0xf3, 0xf6), palette::rgb(0x24, 0x48, 0x9c)),
        _ => (palette::rgb(0x30, 0x32, 0x3c), palette::rgb(0xf2, 0xf3, 0xf6)),
    };
    // It is drawn over the finished ground: take the night with it.
    let dim = 1.0 - 0.42 * glow.clamp(0.0, 1.0);
    let tone = |c: Color| palette::shade(c, dim);
    let glass = tone(palette::rgb(0x6a, 0x9c, 0xc4));
    let dark = tone(palette::rgb(0x1c, 0x1e, 0x26));
    let out = tone(palette::rgb(0x12, 0x14, 0x1c));
    // Nose to the right; mirrored when it flies left.
    let mut bar = |x0: i32, x1: i32, y: i32, c: Color| {
        for x in x0..=x1 {
            fb.put(cx + if left { -x } else { x }, cy + y, c);
        }
    };
    // The cabin: an egg, 24 px long, row by row.
    let rows: [(i32, i32); 13] =
        [(-5, 6), (-8, 10), (-9, 13), (-10, 15), (-10, 16), (-10, 17), (-10, 17), (-10, 17), (-9, 16), (-8, 15), (-7, 13), (-5, 11), (-2, 8)];
    for (i, &(a, z)) in rows.iter().enumerate() {
        let y = i as i32 - 6;
        bar(a - 1, z + 1, y, out);
        bar(a, z, y, tone(if y < 0 { body } else { palette::shade(body, 0.82) }));
    }
    // The bubble: the front half's glass, with a pillar.
    for (y, a, z) in [(-4, 7, 12), (-3, 6, 14), (-2, 5, 15), (-1, 5, 16), (0, 6, 16), (1, 7, 16), (2, 10, 15)] {
        bar(a, z, y, glass);
    }
    for y in -4..=1 {
        bar(9, 9, y, tone(palette::shade(body, 0.7)));
    }
    bar(11, 13, -3, tone(palette::rgb(0xc8, 0xe4, 0xf4)));
    // The livery's band along the side, and the door.
    bar(-10, 4, 1, tone(band));
    bar(-10, 4, 2, tone(band));
    bar(-2, 2, -3, glass);
    bar(-2, 2, -2, glass);
    // The boom, the fin and the tail rotor's post.
    for x in 0..17i32 {
        let t = 3 - x / 7;
        for y in 0..t.max(1) {
            bar(-27 + (16 - x), -27 + (16 - x), y - 4, tone(if y == 0 { body } else { palette::shade(body, 0.8) }));
        }
    }
    for y in 0..8i32 {
        bar(-29 + y / 3, -26, y - 11, tone(if y < 3 { band } else { body }));
    }
    bar(-29, -23, -2, tone(palette::shade(body, 0.75)));
    // The mast and the skids.
    bar(-1, 2, -8, dark);
    bar(-2, 3, -7, dark);
    bar(-5, -5, 7, dark);
    bar(7, 7, 7, dark);
    bar(-6, -6, 8, dark);
    bar(8, 8, 8, dark);
    bar(-11, 13, 10, dark);
    bar(-6, -6, 9, dark);
    bar(8, 8, 9, dark);
    // The lamp under the nose.
    bar(12, 15, 7, dark);
    if lit(b) {
        bar(13, 15, 8, palette::rgb(0xff, 0xfa, 0xe0));
    } else {
        bar(13, 14, 8, tone(palette::rgb(0xb0, 0xb4, 0xbc)));
    }
    // The main rotor: a blurred disc edge-on, the blades flicking through it.
    let a = b.age * 23.0;
    let reach = 10.0 + 20.0 * a.cos().abs();
    for dx in -30..=30i32 {
        fb.put_blended(cx + dx, cy - 10, palette::rgb(0xd8, 0xdc, 0xe4), 0.30);
        fb.put_blended(cx + dx, cy - 9, palette::rgb(0x20, 0x22, 0x2a), 0.30);
        if (dx.abs() as f32) < reach {
            fb.put_blended(cx + dx, cy - 9, palette::rgb(0x18, 0x1a, 0x22), 0.75);
        }
    }
    // The tail rotor.
    let tx = cx + if left { 28 } else { -28 };
    let vert = (b.age * 31.0) as i32 % 2 == 0;
    for d in -4..=4i32 {
        let (dx, dy) = if vert { (0, d) } else { (d / 2, d) };
        fb.put_blended(tx + dx, cy - 8 + dy, palette::rgb(0x18, 0x1a, 0x22), 0.6);
    }
    // Lights: red and blue under the belly, a white strobe on the fin.
    let flash = (b.age * 3.2) as i32 % 2 == 0;
    let (r, bl) = (palette::rgb(0xff, 0x30, 0x28), palette::rgb(0x40, 0x70, 0xff));
    let (c0, c1) = if flash { (r, bl) } else { (bl, r) };
    for (x, c) in [(-3, c0), (3, c1)] {
        fb.fill_rect(cx + x - 1, cy + 8, 2, 2, c);
        if glow > 0.2 {
            for dy in -3..=3i32 {
                for dx in -4..=4i32 {
                    let d = ((dx * dx + dy * dy) as f32).sqrt();
                    fb.put_blended(cx + x + dx, cy + 9 + dy, c, 0.30 * (1.0 - d / 5.0).max(0.0));
                }
            }
        }
    }
    if (b.age * 1.3).fract() < 0.18 {
        fb.fill_rect(tx - 1, cy - 12, 2, 2, palette::rgb(0xff, 0xff, 0xf4));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body(night: bool, left: bool) -> Body {
        Body {
            x: 20.0,
            y: 20.0,
            dir: (if left { -1.0 } else { 1.0 }, 0.0),
            kind: crate::rail::Kind::Aircraft,
            cars: 0,
            trail: [(22.0, 23.0), (0.0, 0.0), (0.0, 0.0), (0.0, 0.0), (0.0, 0.0), (0.0, 0.0), (0.0, 0.0), (0.0, 0.0)],
            lift: 180,
            night,
            age: 0.37,
            set: CODE,
            phase: 1.0,
            hidden: 0,
            car: Default::default(),
            air: Default::default(),
        }
    }

    /// The kind code is the police machine's own: none of the airport's kinds
    /// (10 is its news and medical helicopter).
    #[test]
    fn the_code_is_no_aircraft_kinds() {
        use crate::aircraft_model::Kind;
        assert!((1..16).contains(&CODE) && Kind::from_code(CODE) == Kind::Narrow, "CODE is a kind of the airport's");
        let mut b = body(false, false);
        b.set = 10;
        assert!(Kind::from_code(b.set).rotor());
        assert!(!is_copter(&b));
    }

    /// Nothing is painted outside the damage box, whichever way it flies, and
    /// the searchlight is a night thing.
    #[test]
    fn it_paints_inside_its_box_and_lights_only_at_night() {
        let cam = Camera::new(400, 100);
        let mut areas = Vec::new();
        for night in [false, true] {
            for left in [false, true] {
                for step in 0..8 {
                    let mut b = body(night, left);
                    b.age += step as f32 * 0.07;
                    let mut fb = Framebuffer::new(800, 900);
                    fb.clear(palette::rgb(0x40, 0x40, 0x40));
                    let base = fb.px().to_vec();
                    let depth = vec![0u16; 800 * 900];
                    light(&mut fb, &cam, &b, &depth);
                    draw(&mut fb, &cam, &b, if night { 1.0 } else { 0.0 });
                    let r = rect(&cam, &b);
                    let mut n = 0;
                    for y in 0..900i32 {
                        for x in 0..800i32 {
                            if fb.px()[(y * 800 + x) as usize] != base[(y * 800 + x) as usize] {
                                n += 1;
                                assert!(x >= r.x0 && x < r.x1 && y >= r.y0 && y < r.y1, "({x},{y}) outside {r:?}");
                            }
                        }
                    }
                    areas.push((night, n));
                }
            }
        }
        let max = |night: bool| areas.iter().filter(|a| a.0 == night).map(|a| a.1).max().unwrap();
        assert!(max(false) < 1600, "a machine, no light, by day ({} px)", max(false));
        assert!(max(true) > 3000, "the light by night ({} px)", max(true));
    }
}
