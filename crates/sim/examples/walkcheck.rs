//! B98: how many walkers stand on a car lane outside a crossing?
//!
//! ```text
//! cargo run --release -p sim --example walkcheck -- 1,3,7 8,20,30
//! ```
//! Prints, per seed and day, the vehicle era, the figures sampled, how many
//! are on a carriageway, how many of those are outside a crossing (the target
//! is 0 once there are cars), and the people-view cost.

use sim::{people::Pose, sidewalks, Pace};

fn main() {
    let mut a = std::env::args().skip(1);
    let seeds: Vec<u64> = a.next().unwrap_or("1,3,7,11".into()).split(',').filter_map(|v| v.parse().ok()).collect();
    let days: Vec<f64> = a.next().unwrap_or("6,12,20,30".into()).split(',').filter_map(|v| v.parse().ok()).collect();
    let before = a.next().as_deref() == Some("before");
    println!("{}", if before { "BEFORE: old walking (people.view with motor off)" } else { "AFTER" });
    println!("seed day era motor | samples walk | on-lane walk (crossing) | JAYWALK | stand-in-lane | us/frame");
    for seed in seeds {
        let mut s = sim::Sim::new(seed, Pace::Month, 71, 71);
        for &d in &days {
            s.run_to(d * 86400.0);
            let (mut n, mut walk, mut onlane, mut cross, mut jay, mut stand) = (0, 0, 0, 0, 0, 0);
            let mut cost = 0.0;
            let mut frames = 0;
            for hour in [7.4, 8.2, 10.5, 12.25, 14.0, 17.3, 18.5, 20.0] {
                s.set_clock_hour(hour);
                let t0 = std::time::Instant::now();
                let v = if before {
                    let w = sim::people::World { map: &s.map, lots: &s.lots, fields: &s.fields, seed: s.seed, motor: false };
                    let t = s.motion_smooth();
                    s.people.view(&w, hour, t, s.weekday())
                } else {
                    s.people_view()
                };
                cost += t0.elapsed().as_secs_f64() * 1e6;
                frames += 1;
                for f in &v {
                    n += 1;
                    let on = sidewalks::on_carriageway(&s.map, f.x, f.y);
                    if f.pose == Pose::Walk {
                        walk += 1;
                    }
                    if on {
                        onlane += 1;
                        let cr = sidewalks::is_crossing(&s.map, f.x.floor() as i32, f.y.floor() as i32);
                        if f.pose == Pose::Walk {
                            if cr {
                                cross += 1;
                            } else {
                                jay += 1;
                            }
                        } else if !cr {
                            stand += 1;
                        } else {
                            stand += 1;
                        }
                    }
                }
            }
            println!("      pavement routes (commute,stroll) / planned: {:?}", s.people.pavement_routes());
            println!(
                "{seed:>3} {d:>3} {:>3} {:>5} | {n:>7} {walk:>5} | {onlane:>5} ({cross}) | {jay:>5} | {stand:>4} | {:.0}",
                s.tech.vehicle_era(),
                s.motor_traffic(),
                cost / frames as f64
            );
        }
    }
}
