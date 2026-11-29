//! B121 baseline: the population, jobs and cost of a grown city day by day.
//! Builds on master too (uses nothing from the economy).
//!   cargo run --release -p sim --example b121_base -- grow:SEED:DAYS RUN
//!   cargo run --release -p sim --example b121_base -- city.sav RUN
use std::time::Instant;

fn main() {
    let arg = std::env::args().nth(1).expect("a save, or grow:SEED:DAYS");
    let run: f64 = std::env::args().nth(2).map(|s| s.parse().unwrap()).unwrap_or(60.0);
    let mut s = if let Some(rest) = arg.strip_prefix("wide:") {
        // A city grown the way the wallpaper grows it (the 7040x1440 desktop world).
        let mut it = rest.split(':');
        let seed: u64 = it.next().unwrap().parse().unwrap();
        let days: f64 = it.next().unwrap().parse().unwrap();
        let (w, h) = (7040i32, 1440i32);
        let vp = map::world_for_viewport(w, h);
        let focus = map::screen_to_tile(&vp, w as f32 * 0.5, h as f32 * 0.5);
        let mut s = sim::Sim::with_focus_in(seed, sim::Pace::Month, vp.w, vp.h, focus, Some(map::Biome::Temperate));
        s.ending.world_days = 1e9;
        let (ox, oy) = (vp.origin.0, vp.origin.1 + (0.30 * h as f32) as i32);
        s.set_viewport(ox, oy, w, h);
        s.set_horizon((0.30 * h as f32) as i32, 160);
        s.run_to(8.0 * 86400.0);
        s.plan_rail();
        s.run_to(days * 86400.0);
        s.plan_rail();
        s
    } else if let Some(rest) = arg.strip_prefix("grow:") {
        let mut it = rest.split(':');
        let seed: u64 = it.next().unwrap().parse().unwrap();
        let days: f64 = it.next().unwrap().parse().unwrap();
        let mut s = sim::Sim::new(seed, sim::Pace::Month, 71, 71);
        s.ending.world_days = 1e9;
        s.run_to(days * 86400.0);
        s
    } else {
        let mut s = sim::Sim::load(std::path::Path::new(&arg)).expect("load");
        s.ending.world_days = 1e9;
        s
    };
    if std::env::var("PROBE").is_ok() { for d in (10..=70).step_by(10) { let _ = d; } }
    println!("city: {} residents, {} living, {} lots, day {:.1}", s.residents(), s.people.living(), s.lots.len(), s.time / 86400.0);
    let t0 = s.time;
    let mut tot = 0f64;
    for d in 1..=(run as i32) {
        let t = Instant::now();
        s.run_to(t0 + d as f64 * 86400.0);
        tot += t.elapsed().as_secs_f64() * 1e6;
        let j = s.job_stats();
        if d % 5 == 0 {
            println!("{:3} mood {:+.2} res {} living {} unemployed {}/{} employed {}", d, s.civics.mood, s.residents(), s.people.living(), j.unemployed, j.seeking, j.employed);
        }
    }
    println!("mean wall per sim day {:.0} us", tot / run);
}
