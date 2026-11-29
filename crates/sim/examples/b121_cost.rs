//! B121 cost: the hourly people sync and the hourly ageing pass, and the whole
//! sim day, on a saved or a grown city. Builds on master too.
//!   cargo run --release -p sim --example b121_cost -- city.sav
//!   cargo run --release -p sim --example b121_cost -- wide:SEED:DAYS
use std::time::Instant;

fn main() {
    let arg = std::env::args().nth(1).expect("a save, or wide:SEED:DAYS");
    let mut s = if let Some(rest) = arg.strip_prefix("wide:") {
        let mut it = rest.split(':');
        let seed: u64 = it.next().unwrap().parse().unwrap();
        let days: f64 = it.next().unwrap().parse().unwrap();
        let (w, h) = (7040i32, 1440i32);
        let vp = map::world_for_viewport(w, h);
        let focus = map::screen_to_tile(&vp, w as f32 * 0.5, h as f32 * 0.5);
        let mut s = sim::Sim::with_focus_in(seed, sim::Pace::Month, vp.w, vp.h, focus, Some(map::Biome::Temperate));
        s.ending.world_days = 1e9;
        s.set_viewport(vp.origin.0, vp.origin.1 + (0.30 * h as f32) as i32, w, h);
        s.set_horizon((0.30 * h as f32) as i32, 160);
        s.run_to(8.0 * 86400.0);
        s.plan_rail();
        s.run_to(days * 86400.0);
        s
    } else {
        let mut s = sim::Sim::load(std::path::Path::new(&arg)).expect("load");
        s.ending.world_days = 1e9;
        s
    };
    println!("city: {} residents, {} living, {} lots, day {:.1}", s.residents(), s.people.living(), s.lots.len(), s.time / 86400.0);
    let n = 40;
    let t = Instant::now();
    for _ in 0..n {
        s.sync_people();
    }
    println!("hourly people sync {:.0} us", t.elapsed().as_secs_f64() * 1e6 / n as f64);
    let t = Instant::now();
    for _ in 0..n {
        s.ageing_step();
    }
    println!("hourly ageing pass {:.0} us", t.elapsed().as_secs_f64() * 1e6 / n as f64);
    // Whole days of the sim (every planning step), the number that matters.
    let t0 = s.time;
    let days = 20;
    let t = Instant::now();
    s.run_to(t0 + days as f64 * 86400.0);
    let per_day = t.elapsed().as_secs_f64() * 1e6 / days as f64;
    println!("sim day (all steps) {:.0} us, {:.1} us per planning step", per_day, per_day / (86400.0 / 20.0));
}
