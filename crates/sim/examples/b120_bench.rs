//! B120 cost: the people view, the traffic step and the hourly people sync on a
//! saved city, at the four hours of the table. Same file builds on master.
//!   cargo run --release -p sim --example b120_bench -- city.sav
use std::time::Instant;

fn main() {
    let arg = std::env::args().nth(1).expect("a save, or grow:SEED:DAYS");
    let mut s = if let Some(rest) = arg.strip_prefix("grow:") {
        let mut it = rest.split(':');
        let seed: u64 = it.next().unwrap().parse().unwrap();
        let days: f64 = it.next().unwrap().parse().unwrap();
        let mut s = sim::Sim::new(seed, sim::Pace::Month, 71, 71);
        s.ending.world_days = 1e9;
        s.run_to(days * 86400.0);
        s
    } else {
        sim::Sim::load(std::path::Path::new(&arg)).expect("load")
    };
    // A weekday, so the offices are open.
    while s.weekday() == 0.0 || s.weekday() == 6.0 {
        let t = s.time + 86400.0;
        s.run_to(t);
    }
    println!(
        "city: {} residents, {} living, {} lots, {} vehicles at load",
        s.residents(),
        s.people.living(),
        s.lots.len(),
        s.vehicles().len()
    );
    for (name, hour) in [("rush 07:45", 7.75), ("noon 12:30", 12.5), ("dusk 17:30", 17.5), ("night 23:00", 23.0)] {
        s.set_clock_hour(hour);
        s.warm_traffic(300.0);
        let mut figs = Vec::new();
        let n = 600;
        let t = Instant::now();
        for _ in 0..n {
            s.people_view_into(&mut figs);
        }
        let view_us = t.elapsed().as_secs_f64() * 1e6 / n as f64;
        let nfig = figs.len();
        let walk = figs.iter().filter(|f| f.pose == sim::people::Pose::Walk).count();
        let stand = figs.iter().filter(|f| matches!(f.pose, sim::people::Pose::Stand | sim::people::Pose::Chat | sim::people::Pose::Sit | sim::people::Pose::Wave)).count();
        let prof0 = s.traffic.prof;
        let t = Instant::now();
        let m = 600;
        for _ in 0..m {
            s.traffic_step(0.1);
        }
        let step_us = t.elapsed().as_secs_f64() * 1e6 / m as f64;
        let prof: Vec<String> = (0..6).map(|i| format!("{:.0}", (s.traffic.prof[i] - prof0[i]) * 1e6 / m as f64)).collect();
        let held = s.vehicles().iter().filter(|v| v.held > 3.0).count();
        let wrecks = s.vehicles().iter().filter(|v| v.wreck).count();
        let responders = s.vehicles().iter().filter(|v| v.scene).count();
        let t = Instant::now();
        let k = 20;
        for _ in 0..k {
            s.sync_people();
        }
        let sync_us = t.elapsed().as_secs_f64() * 1e6 / k as f64;
        println!(
            "{name}: figures {nfig:4} (walking {walk}, standing {stand})  vehicles {:3}  people view {view_us:7.1} us  traffic step {step_us:7.1} us  hourly people sync {sync_us:9.1} us  [held {held}, wrecks {wrecks}, scene {responders}, prof us {}]",
            s.vehicles().len(), prof.join("/")
        );
    }
}
