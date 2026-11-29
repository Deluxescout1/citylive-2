//! B215 r2: what one boat costs to draw (µs per call), day and night, over
//! every kind and the eight headings, with sails trimmed for the sailing kinds.
use render::boats::{self, BoatKind, Pose};
use render::framebuffer::Framebuffer;
use std::time::Instant;

fn main() {
    let mut fb = Framebuffer::new(400, 300);
    for k in BoatKind::ALL {
        let _ = boats::kit(k);
    }
    let wake: Vec<(f32, f32)> = (1..=8).map(|i| (-(i as f32) * 14.0, 0.0)).collect();
    for night in [false, true] {
        let t = Instant::now();
        let mut n = 0u64;
        for it in 0..60 {
            for k in BoatKind::ALL {
                for d in 0..8 {
                    let a = d as f32 * std::f32::consts::FRAC_PI_4;
                    let p = Pose {
                        kind: k,
                        variant: (it % 8) as u8,
                        dir: (a.cos(), a.sin()),
                        sx: 200,
                        sy: 170,
                        night,
                        age: it as f32 * 0.1,
                        moving: true,
                        depth: None,
                        haze: None,
                        haze_to: 0,
                        code: if d % 2 == 0 { -0.4 } else { 0.5 },
                        wake: &wake,
                    };
                    boats::draw(&mut fb, &p);
                    n += 1;
                }
            }
        }
        let us = t.elapsed().as_secs_f64() * 1e6 / n as f64;
        println!("{}: {n} draws, {us:.1} us per boat; kit {:.2} MB", if night { "night" } else { "day" }, boats::bytes() as f64 / 1e6);
    }
}
