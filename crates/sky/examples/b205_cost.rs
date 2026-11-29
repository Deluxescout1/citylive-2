//! B205: cost of one `sky::state` (precise ephemeris) vs the old city.js ports.
fn main() {
    let base = 1_795_000_000_000i64;
    let n = 20_000;
    let t = std::time::Instant::now();
    let mut acc = 0.0;
    for k in 0..n {
        let s = sky::state(base + k * 60_000, 51.5, -0.13);
        acc += s.sun_alt + s.moon_illum;
    }
    let new = t.elapsed().as_secs_f64() / n as f64 * 1e6;
    let t = std::time::Instant::now();
    for k in 0..n {
        let ms = base + k * 60_000;
        acc += world::sun::position(ms, 51.5, -0.13).0 * 3.0 + world::moon::position(ms, 51.5, -0.13).0 + world::moon::Phase::at(ms).illumination;
    }
    let old = t.elapsed().as_secs_f64() / n as f64 * 1e6;
    println!("sky::state {new:.1} us/call (old ports {old:.1} us) [{acc:.0}]");
}
