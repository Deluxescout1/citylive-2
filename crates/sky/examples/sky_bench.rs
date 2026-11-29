//! B104: the cost of one sky bake at the owner's union (7040x432 band), for the
//! handback. The sky is re-baked about once a minute, not per frame.
//!
//! ```text
//! cargo run --release -p sky --example sky_bench
//! ```

use render::Framebuffer;
use std::time::Instant;

const W: usize = 7040;
const H: usize = 432;

fn main() {
    let mut fb = Framebuffer::new(W, H);
    fb.reset_clip();
    let mut night = sky::draw::NightSky::default();
    for (name, date, time, cloud) in [
        ("noon", "2026-06-21", "12:00", 0.10f32),
        ("golden", "2026-12-21", "16:05", 0.30),
        ("sunset", "2026-12-21", "16:33", 0.30),
        ("broken", "2026-12-21", "16:33", 0.55),
        ("overcast", "2026-12-21", "16:33", 0.97),
        ("blue", "2026-12-21", "16:52", 0.30),
        ("night", "2026-12-21", "22:00", 0.30),
    ] {
        let ms = sky::clock_ms(Some(time), Some(date), -75.0);
        let mut s = sky::state(ms, 41.0, -75.0);
        s.cloud = cloud;
        let pal = sky::palette(&s);
        let (mut best, mut total) = (f64::MAX, 0.0);
        let n = 15;
        for _ in 0..n {
            let t = Instant::now();
            sky::draw::draw_with_treatment(
                &s,
                &pal,
                &mut fb,
                11,
                H as i32,
                0,
                render::Horizon::Forest,
                &mut night,
                0.25,
            );
            let ms = t.elapsed().as_secs_f64() * 1000.0;
            best = best.min(ms);
            total += ms;
        }
        println!(
            "{name:9} 7040x{H}: best {best:6.2} ms, mean {:6.2} ms",
            total / n as f64
        );
    }
}
