//! B120b: the morning and evening rush in the traffic, on a save or a grown
//! city, stepping the sim clock for real (not the pinned-clock warm-up): vehicles,
//! resident cars, how many stand, junction holds. Builds on the base too.
//!   b120b_traffic <save | grow:SEED:DAYS>
fn main() {
    let arg = std::env::args().nth(1).expect("a save, or grow:SEED:DAYS");
    let mut s = if let Some(rest) = arg.strip_prefix("grow:") {
        let mut it = rest.split(':');
        let seed: u64 = it.next().unwrap().parse().unwrap();
        let days: f64 = it.next().unwrap().parse().unwrap();
        let vp = map::world_for_viewport(7040, 1440);
        let focus = map::screen_to_tile(&vp, 7040.0 * 0.5, 1440.0 * 0.5);
        let mut s = sim::Sim::with_focus_in(seed, sim::Pace::Month, vp.w, vp.h, focus, Some(map::Biome::Temperate));
        s.ending.world_days = 1e9;
        s.run_to(days * 86400.0);
        s
    } else {
        sim::Sim::load(std::path::Path::new(&arg)).expect("load")
    };
    while s.weekday() == 0.0 || s.weekday() == 6.0 {
        let t = s.time + 86400.0;
        s.run_to(t);
    }
    s.sync_people();
    for _ in 0..6 {
        s.sync_people();
    }
    s.set_clock_hour(5.0);
    s.refresh_plans();
    let mut rep = sim::collide::OverlapReport::default();
    let (mut max_veh, mut max_res, mut sum_veh, mut n) = (0usize, 0usize, 0usize, 0usize);
    let mut max_wreck = 0usize;
    // 05:00 to 19:00 in 10-minute slices of 6000 steps.
    for slice in 0..84 {
        let hour = 5.0 + slice as f64 / 6.0;
        let rush = (7.0..9.0).contains(&hour) || (16.5..18.5).contains(&hour);
        // Real pace: 0.1 s of city time per step.
        for step in 0..6000 {
            s.time += 0.1;
            s.traffic_step(0.1);
            if step % 100 == 0 {
                rep.flow(&s, rush);
            }
        }
        if rush {
            max_veh = max_veh.max(s.vehicles().len());
            max_res = max_res.max(s.commuter_cars_on_road());
            sum_veh += s.vehicles().len();
            n += 1;
            max_wreck = max_wreck.max(s.vehicles().iter().filter(|v| v.wreck).count());
        }
    }
    println!(
        "rush: mean vehicles {:.0}, max {max_veh}, max resident cars on the road {max_res}, standing share {:.1} %, junction-held share {:.1} %, longest hold {:.0} s, stood over 3 min {}, wrecks max {max_wreck}, no_bay {}, driven {}",
        sum_veh as f64 / n.max(1) as f64,
        100.0 * rep.stopped_share(),
        100.0 * rep.rush_why[4] as f64 / rep.rush_vehicle_frames.max(1) as f64,
        rep.max_held,
        rep.stood_3min_any,
        s.commute.no_bay,
        s.commute.driven
    );
    for c in &s.traffic.crashes {
        println!("crash at {:?} age {:.0}s police {} ambulance {} tow {}", c.tile, s.traffic.clock - c.t0, c.police, c.ambulance, c.tow);
    }
    println!("responders now {}", s.vehicles().iter().filter(|v| v.scene).count());
    let parked = s.cars.parked.iter().filter(|p| p.slot.person.is_some()).count();
    println!("resident cars parked at 19:00 {parked}");
}
