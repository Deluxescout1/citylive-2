//! B161: fires move, burn through their stages, and the election poster stands on
//! the ground.

use render::civic::{self, FireLook, FirePane, Pen};
use render::framebuffer::{Framebuffer, Rect};
use render::iso::Camera;
use render::palette::rgb;
use render::scene::KitPixels;

fn fire_frame(stage: u8, u: f32, t: f32, panes: &[FirePane]) -> Vec<u32> {
    let mut fb = Framebuffer::new(300, 300);
    let cam = Camera::new(150, 60);
    let f = FireLook { x: 4, y: 4, w: 2, h: 2, level: 0, wall: 60, storeys: 4, stage, u };
    let mut pen = Pen { fb: &mut fb, depth: &[], key: 0 };
    civic::fire(&mut pen, &cam, &f, t, (0.0, 0.0), 0.0, panes);
    fb.px().to_vec()
}

fn panes() -> Vec<FirePane> {
    let mut v = Vec::new();
    for r in 0..4 {
        for c in 0..3 {
            let rect = Rect::new(110 + c * 14, 120 + r * 30, 118 + c * 14, 136 + r * 30);
            let px = (rect.y0..rect.y1).flat_map(|y| (rect.x0..rect.x1).map(move |x| (x, y))).collect();
            v.push(FirePane { rect, px });
        }
    }
    v
}

#[test]
fn fire_frames_differ_over_time() {
    let p = panes();
    let a = fire_frame(1, 0.4, 0.0, &p);
    let b = fire_frame(1, 0.4, 0.13, &p);
    let n = a.iter().zip(&b).filter(|(x, y)| x != y).count();
    assert!(n > 40, "the flames must move between frames: {n} px differ");
}

#[test]
fn a_fire_goes_from_nothing_to_blaze_to_embers() {
    let p = panes();
    // Bright flame pixels (red-orange-yellow), not the dark burnt openings.
    let count = |s: u8, u: f32| fire_frame(s, u, 1.0, &p).iter().filter(|c| ((**c >> 16) & 0xFF) > 0xd0 && ((**c >> 8) & 0xFF) > 0x40).count();
    let first = count(1, 0.02);
    let blaze = count(1, 0.45);
    let out = count(2, 0.9);
    assert!(blaze > first + 20, "blaze {blaze} vs first flames {first}");
    assert!(blaze > out + 20, "blaze {blaze} vs burnt out {out}");
}

#[test]
fn the_poster_stands_on_the_ground_and_is_person_sized() {
    let mut fb = Framebuffer::new(40, 40);
    let mut pen = Pen { fb: &mut fb, depth: &[], key: 0 };
    civic::poster(&mut pen, 20, 30, rgb(0xd0, 0x40, 0x30));
    let rows: Vec<i32> = (0..40).filter(|&y| (0..40).any(|x| fb.px()[(y * 40 + x) as usize] != 0)).collect();
    let (top, bottom) = (*rows.first().unwrap(), *rows.last().unwrap());
    assert!(bottom >= 29 && bottom <= 30, "its legs reach the ground at y=30, got {bottom}");
    assert!(30 - top <= 16, "no taller than a person: {} px", 30 - top);
    // The legs are solid pixels directly above the ground row.
    assert!((0..40).any(|x| fb.px()[(28 * 40 + x) as usize] != 0));
}

#[test]
fn a_sprite_with_many_colours_is_not_made_invisible() {
    // 1000 distinct opaque colours: the packed palette must thin the colours,
    // not drop the picture.
    let px: Vec<u32> = (0..1000u32).map(|i| 0xFF00_0000 | (i * 7919 % 256) << 16 | (i * 31 % 256) << 8 | (i * 13 % 256)).collect();
    let k = KitPixels::from_colors(&px);
    assert_eq!(k.len(), 1000);
    assert!(k.iter().filter(|c| c >> 24 != 0).count() == 1000, "every pixel stays drawn");
}

#[test]
fn no_flame_is_drawn_off_the_building() {
    // Flames stand in the panes (and a little over the top row): nothing is
    // painted far above the roofline or far to the sides.
    let p = panes();
    for u in [0.3, 0.5, 0.7] {
        let f = fire_frame(1, u, 0.4, &p);
        for (i, c) in f.iter().enumerate() {
            let (x, y) = ((i % 300) as i32, (i / 300) as i32);
            let bright = ((c >> 16) & 0xFF) > 0xd0 && ((c >> 8) & 0xFF) > 0x40;
            if bright {
                // B123 stage 2: a burning roof's tongues stand up to 1.3
                // storeys over the top windows (30 px storeys here: 39 px,
                // and a torn-off lick a few px above); B161 allowed 26.
                assert!(y >= 120 - 45 && x >= 100 && x <= 160, "u {u}: flame pixel off the building at {x},{y}");
            }
        }
    }
}
