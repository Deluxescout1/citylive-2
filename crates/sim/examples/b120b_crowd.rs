//! B120b: who the walkers are, per hour: residents on a plan trip, the decor,
//! the ambient filler. Also the cost of the hourly sync and the view.
//!   b120b_crowd <save | grow:SEED:DAYS[:save-to]> [hours...]
use std::time::Instant;

fn main() {
    let arg = std::env::args().nth(1).expect("a save, or grow:SEED:DAYS[:out.sav]");
    let mut s = if let Some(rest) = arg.strip_prefix("grow:") {
        let mut it = rest.split(':');
        let seed: u64 = it.next().unwrap().parse().unwrap();
        let days: f64 = it.next().unwrap().parse().unwrap();
        let vp = map::world_for_viewport(7040, 1440);
        let focus = map::screen_to_tile(&vp, 7040.0 * 0.5, 1440.0 * 0.5);
        let mut s = sim::Sim::with_focus_in(seed, sim::Pace::Month, vp.w, vp.h, focus, Some(map::Biome::Temperate));
        s.ending.world_days = 1e9;
        s.run_to(days * 86400.0);
        if let Some(out) = it.next() {
            s.save(std::path::Path::new(out)).expect("save");
        }
        s
    } else {
        sim::Sim::load(std::path::Path::new(&arg)).expect("load")
    };
    while s.weekday() == 0.0 || s.weekday() == 6.0 {
        let t = s.time + 86400.0;
        s.run_to(t);
    }
    println!(
        "city: {} living, {} lots, employers {}, cars-by-commute {}",
        s.people.living(),
        s.lots.len(),
        s.employers().len(),
        s.commute.count()
    );
    // A loaded city fills its route cache a few hundred pairs a sync.
    for _ in 0..12 {
        s.sync_people();
    }
    {
        let own = s.commute.dest.values().filter(|d| d.own).count();
        let cp = s.commute.dest.len() - own;
        let parked = s.cars.parked.iter().filter(|p| p.slot.person.is_some()).count();
        println!("  car commuters {} (own workplace bays {own}, car parks {cp}); resident cars parked now {parked}", s.commute.dest.len());
        let bays: usize = s.lots.iter().filter(|l| sim::parking::is_workplace(l)).map(|l| s.work_bays(l, 40).len()).sum();
        println!("  workplace lots {} offering {bays} bays at 40 staff each", s.lots.iter().filter(|l| sim::parking::is_workplace(l)).count());
    }
    let hours: Vec<f64> = std::env::args().skip(2).filter_map(|h| h.parse().ok()).collect();
    let hours = if hours.is_empty() { vec![7.75, 12.5, 17.5, 20.0, 23.0] } else { hours };
    for h in hours {
        s.set_clock_hour(h);
        s.warm_traffic(300.0);
        s.sync_people();
        let mut figs = Vec::new();
        s.people_view_into(&mut figs);
        let walk = figs.iter().filter(|f| f.pose == sim::people::Pose::Walk).count();
        let (real, other, amb) = s.people.view_counts.get();
        let planned = s.people.walkers_on_trips(h as f32);
        println!("   (residents on a walking trip by the plans: {planned}; plans day {} hod {:.2})", s.people.plans_for_day(), s.hod());
        {
            let parked = s.cars.parked.iter().filter(|p| p.slot.person.is_some()).count();
            let on_road = s.commuter_cars_on_road();
            let standing = s.vehicles().iter().filter(|v| v.held > 6.0 && !v.wreck && !v.scene).count();
            let wrecks = s.vehicles().iter().filter(|v| v.wreck).count();
            let resp = s.vehicles().iter().filter(|v| v.scene).count();
            println!("      cars: {} vehicles, {on_road} resident cars on the road, {parked} resident cars parked, standing {standing}, wrecks {wrecks}, responders {resp}", s.vehicles().len());
        }
        {
            let walk = |v: &Vec<sim::people::Figure>| v.iter().filter(|f| f.pose == sim::people::Pose::Walk).count();
            let t = s.motion_smooth();
            let (mut a, mut b, mut c) = (Vec::new(), Vec::new(), Vec::new());
            s.little_lives_into(h, t, &mut a);
            s.weekly_figures(h, t, &mut b);
            s.waiting_figures(h, &mut c);
            println!("      by source: little lives {}, weekly {}, waiting {}", walk(&a), walk(&b), walk(&c));
        }
        let t = Instant::now();
        for _ in 0..200 {
            s.people_view_into(&mut figs);
        }
        let view_us = t.elapsed().as_secs_f64() * 1e6 / 200.0;
        let living = s.people.living() as f64;
        println!(
            "{h:5.2}: walkers {walk:5} ({:4.1}% of living)  real {real:5} ({:4.1}%)  decor+other-lost {:5}  ambient {amb:5} ({:4.1}% of the people-layer walkers)  view {view_us:6.1} us",
            100.0 * walk as f64 / living,
            100.0 * real as f64 / living,
            walk as i64 - real as i64 - amb as i64,
            100.0 * amb as f64 / (real + amb).max(1) as f64
        );
    }
    let t = Instant::now();
    for _ in 0..20 {
        s.sync_people();
    }
    println!("hourly sync {:.0} us", t.elapsed().as_secs_f64() * 1e6 / 20.0);
}
