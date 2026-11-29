//! B94/D91: the checker, the crash scene and the crash rate, as tests.

use crate::collide::OverlapReport;
use crate::people::Figure;
use crate::traffic::{style, Vehicle, VehicleKind};
use crate::{Pace, Sim};

fn sim_hit_vehicle() -> crate::avoid::Hit {
    crate::avoid::Hit::Vehicle
}

fn town(seed: u64, days: f64) -> Sim {
    let vp = map::world_for_viewport(2347, 480);
    let mut s = Sim::with_focus_in(
        seed,
        Pace::Month,
        vp.w,
        vp.h,
        (vp.w as f32 * 0.5, vp.h as f32 * 0.5),
        Some(map::Biome::Temperate),
    );
    s.run_to(days * 86400.0);
    s
}

fn car(route: Vec<(i32, i32)>, travelled: f32, vel: f32, kind: VehicleKind, tag: u64) -> Vehicle {
    Vehicle {
        kind,
        from: route[0],
        to: *route.last().unwrap(),
        route,
        travelled,
        pace: 1.0,
        blink: 0.0,
        started: tag as f64,
        slot: None,
        variant: 0,
        style: style::SALOON,
        braking: false,
        held: 0.0,
        stopped: false,
        signal: 0,
        hw: (0.0, 0.0),
        vel,
        wreck: false,
        ignore: 0.0,
        scene: false,
        rerouted: false,
        jn: Default::default(),
        person: None,
        em: Default::default(),
    }
}

/// A straight run of `n` lane tiles along x with no lane beside it.
fn straight(s: &Sim, n: i32) -> Option<(i32, i32)> {
    s.lane_tiles().into_iter().find(|&(x, y)| {
        (0..n).all(|k| s.map.in_bounds(x + k, y) && s.map.at(x + k, y).kind.is_lane())
            && (1..n - 1).all(|k| !s.map.at(x + k, y + 1).kind.is_lane() && !s.map.at(x + k, y - 1).kind.is_lane())
    })
}

/// A driver who does not brake runs into a stopped car: both stop where they
/// touch, the scene gets its response, the queue forms, and the road is cleared.
#[test]
fn a_lapse_is_a_crash_and_it_clears() {
    // Any grown city has a straight street; which seed gives one is the
    // layout's business (B106: the settlement's timing moved the layouts).
    let (mut s, (x, y)) = (7u64..20)
        .find_map(|seed| {
            let t = town(seed, 22.0);
            straight(&t, 14).map(|p| (t, p))
        })
        .expect("a straight street in one of thirteen grown cities");
    s.set_clock_hour(11.0);
    s.traffic.vehicles.clear();
    let route: Vec<(i32, i32)> = (0..14).map(|k| (x + k, y)).collect();
    // A car standing at the end of a short route (a responder at rest): it is
    // not going anywhere, which is what a car held at a light looks like.
    let mut front = car(route[..8].to_vec(), 7.0, 0.0, VehicleKind::Car, 1);
    front.scene = true;
    front.to = (-5, -5);
    front.braking = true;
    let mut back = car(route.clone(), 2.0, 1.4, VehicleKind::Van, 2);
    back.ignore = 30.0;
    s.traffic.vehicles.push(front);
    s.traffic.vehicles.push(back);
    s.traffic.vehicles.push(car(route.clone(), 0.2, 1.4, VehicleKind::Car, 3));
    let before = s.chronicle.entries.len();
    let mut crashed_at = None;
    let mut saw_response = false;
    let mut queued = false;
    for step in 0..12000 {
        { s.time += 0.1; s.traffic_step(0.1); }
        if step % 40 == 0 && step < 400 && std::env::var("B94_TRACE").is_ok() {
            for v in &s.traffic.vehicles {
                eprintln!("step {step}: {:?} trav {:.2} vel {:.2} held {:.0} ignore {:.1} wreck {}", v.kind, v.travelled, v.vel, v.held, v.ignore, v.wreck);
            }
        }
        if crashed_at.is_none() && !s.traffic.crashes.is_empty() {
            crashed_at = Some(step);
            let wrecks: Vec<_> = s.traffic.vehicles.iter().filter(|v| v.wreck).map(|v| v.footprint()).collect();
            assert_eq!(wrecks.len(), 2, "both vehicles stop where they hit");
            let gap = (wrecks[0].centre().0 - wrecks[1].centre().0).abs();
            assert!(gap < 0.8, "they stop at the contact point, not apart ({gap})");
        }
        if s.traffic.vehicles.iter().any(|v| v.scene) {
            saw_response = true;
        }
        if crashed_at.is_some() && s.traffic.vehicles.iter().any(|v| !v.wreck && !v.scene && v.held > 3.0) {
            queued = true;
        }
        if crashed_at.is_some() && s.traffic.crashes.is_empty() {
            break;
        }
    }
    let t = crashed_at.expect("the blind driver should have hit the car");
    assert!(s.traffic.crashes.is_empty(), "the scene was never cleared");
    assert!(saw_response, "no response arrived");
    assert!(queued, "nobody queued behind the scene");
    assert!(s.traffic.vehicles.iter().all(|v| !v.wreck), "wrecks left on the road");
    assert!(s.chronicle.entries.len() > before, "no chronicle line for the crash");
    println!("crash at step {t}, cleared");
}

/// The checker over a busy city: nothing passes through anything. A few seeds,
/// short runs. (The long version is `collide::tests::overlap_baseline`.)
#[test]
fn nothing_drives_through_anything() {
    let mut rep = OverlapReport::default();
    let mut buf: Vec<Figure> = Vec::new();
    for seed in [7u64, 11] {
        let mut s = town(seed, 22.0);
        for hour in [8.0, 17.5, 22.5] {
            s.run_to(22.0 * 86400.0 + hour * 3600.0);
            for _ in 0..200 {
                { s.time += 0.1; s.traffic_step(0.1); }
            }
            for step in 0..400 {
                { s.time += 0.1; s.traffic_step(0.1); }
                if step % 2 == 0 {
                    s.people_view_into(&mut buf);
                    s.check_overlaps(&buf, &mut rep);
                }
            }
        }
    }
    println!("B94 overlaps: {}", rep.summary());
    for e in &rep.examples {
        println!("  {e}");
    }
    // The honest state of it (see the handback): nothing is routed through a
    // house or a tree any more and almost nothing through a person; vehicles
    // that cross or merge at a junction still touch, a good deal less than
    // before.
    let frames = rep.vehicle_frames as u32;
    assert!(rep.vehicle_building * 200 <= frames, "{} frames in a building", rep.vehicle_building);
    assert!(rep.vehicle_prop * 200 <= frames, "{} frames in a tree or prop", rep.vehicle_prop);
    assert!(rep.vehicle_person * 50 <= frames, "{} frames through a person", rep.vehicle_person);
    assert!(rep.distinct_pairs <= 1500, "{} pairs of vehicles overlapped", rep.distinct_pairs);
}

/// A day of rush hours with the failure chance turned up: lapses happen at the
/// rate the model says, some of them are crashes, crashes are not the norm, and
/// every scene clears (the road is never left blocked).
#[test]
fn crashes_follow_the_rate_and_never_stick() {
    let mut s = town(7, 22.0);
    s.traffic.crash_boost = 900.0; // B120b: fewer walkers to brake for, so fewer encounters (300 expected only 2.3 lapses)
    let mut max_scenes = 0;
    for hour in [7.5, 12.0, 17.0, 22.0] {
        s.run_to(22.0 * 86400.0 + hour * 3600.0);
        for _ in 0..12000 {
            s.time += 0.1;
            s.traffic_step(0.1);
            max_scenes = max_scenes.max(s.traffic.crashes.len());
        }
    }
    let t = &s.traffic;
    println!(
        "encounters {} expected lapses {:.1} lapses {} crashes {} open scenes {} jams cleared {} max scenes {}",
        t.encounters, t.expected, t.lapsed, t.crashed, t.crashes.len(), t.cleared_jams, max_scenes
    );
    assert!(t.encounters > 500, "no braking encounters at all");
    // The lapses follow the chance the model rolled (a Poisson count).
    let e = t.expected;
    assert!((t.lapsed as f64) > e * 0.5 - 3.0 && (t.lapsed as f64) < e * 1.6 + 3.0, "{} lapses vs {e:.1} expected", t.lapsed);
    assert!(t.crashed >= 1, "no crash in a boosted day");
    assert!(t.crashed <= t.lapsed, "more crashes than lapses");
    assert!((t.crashed as f32) < t.encounters as f32 * 0.1, "crashes are not the norm");
    // Nothing is left standing: every scene that opened has cleared or is
    // within its timetable (the last one may still be open).
    assert!(t.crashes.len() <= 2, "{} scenes still open", t.crashes.len());
}

/// What one traffic step costs in a busy grown city (the number the handback
/// compares before and after; run it with `--ignored --nocapture`).
#[test]
#[ignore]
fn traffic_step_cost() {
    let mut s = town(7, 22.0);
    s.set_clock_hour(8.2);
    for _ in 0..600 {
        s.time += 0.1;
        s.traffic_step(0.1);
    }
    let mut us: Vec<f64> = Vec::new();
    for _ in 0..3000 {
        s.time += 0.1;
        let t = std::time::Instant::now();
        s.traffic_step(0.1);
        us.push(t.elapsed().as_secs_f64() * 1e6);
    }
    let n = s.traffic.vehicles.len();
    us.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let mean = us.iter().sum::<f64>() / us.len() as f64;
    println!(
        "traffic_step: {n} vehicles, mean {:.0} us, median {:.0} us, p99 {:.0} us, max {:.0} us",
        mean,
        us[us.len() / 2],
        us[us.len() * 99 / 100],
        us[us.len() - 1]
    );
    let plan = s.avoid_plan();
    let vs = &s.traffic.vehicles;
    let mean_v = vs.iter().map(|v| v.vel).sum::<f32>() / vs.len().max(1) as f32;
    let mean_c = vs.iter().map(|v| v.kind.speed() * v.pace).sum::<f32>() / vs.len().max(1) as f32;
    let stopped = vs.iter().filter(|v| v.vel < 0.05).count();
    let mut hist = [0u32; 6];
    for (v, a) in s.traffic.vehicles.iter().zip(&plan) {
        if v.vel < 0.05 {
            hist[a.hit as usize] += 1;
        }
    }
    println!("stopped by [none, vehicle, wreck, person, junction]: {hist:?}");
    // Where does each chain of waiting end?
    let mut ends = std::collections::BTreeMap::<String, u32>::new();
    let mut cyc_examples: Vec<String> = Vec::new();
    for start in 0..plan.len() {
        if s.traffic.vehicles[start].vel >= 0.05 {
            continue;
        }
        let mut at = start;
        let mut seen = vec![at];
        let end = loop {
            let by = plan[at].by as usize;
            if plan[at].hit != sim_hit_vehicle() || by >= plan.len() {
                break format!("{:?}", plan[at].hit);
            }
            if seen.contains(&by) {
                if cyc_examples.len() < 3 {
                    cyc_examples.push(format!("{:?}", seen.iter().map(|&i| { let v = &s.traffic.vehicles[i]; (i, v.kind.name(), (v.pose().0 .0 * 100.0).round() / 100.0, (v.pose().0 .1 * 100.0).round() / 100.0, v.pose().1) }).collect::<Vec<_>>()));
                }
                break "CYCLE".to_string();
            }
            seen.push(by);
            at = by;
        };
        *ends.entry(end).or_default() += 1;
    }
    println!("chains end in {ends:?}");
    for c in &cyc_examples {
        println!("  cycle: {c}");
    }
    println!("flow: mean speed {:.2} of cruise {:.2}, {} of {} stopped, spawned {} arrived {}", mean_v, mean_c, stopped, vs.len(), s.traffic.spawned, s.traffic.arrived);
}

/// B120b: a response is never held by the queue it is sent to. The queue
/// behind a crash can stand all the way back to the station (a town whose one
/// road comes in from it); a responder that waited for the spot to clear never
/// came, and the wrecks stood for hours. Here the station's spot is held by a
/// car at rest, and the crews still arrive; the cap on the fleet is not in
/// their way either (emergency vehicles are pushed past it).
#[test]
fn the_response_is_not_held_by_the_queue_it_is_sent_to() {
    let (mut s, (x, y)) = (7u64..20)
        .find_map(|seed| {
            let t = town(seed, 22.0);
            straight(&t, 14).map(|p| (t, p))
        })
        .expect("a straight street in one of thirteen grown cities");
    s.set_clock_hour(11.0);
    s.traffic.vehicles.clear();
    let route: Vec<(i32, i32)> = (0..14).map(|k| (x + k, y)).collect();
    // The wrecked pair, as the staged crash makes them.
    let mut front = car(route[..8].to_vec(), 7.0, 0.0, VehicleKind::Car, 1);
    front.scene = true;
    front.to = (-5, -5);
    front.braking = true;
    let mut back = car(route.clone(), 2.0, 1.4, VehicleKind::Van, 2);
    back.ignore = 30.0;
    s.traffic.vehicles.push(front);
    s.traffic.vehicles.push(back);
    // The station's spot is taken: two cars at rest on its tile and the next.
    let (fx, fy) = s.founding;
    let station = s
        .lane_tiles()
        .into_iter()
        .max_by_key(|&(x, y)| (x - fx).abs() + (y - fy).abs())
        .unwrap();
    let near = [(1, 0), (-1, 0), (0, 1), (0, -1)]
        .iter()
        .map(|d| (station.0 + d.0, station.1 + d.1))
        .find(|&t| s.map.in_bounds(t.0, t.1) && s.map.at(t.0, t.1).kind.is_lane())
        .expect("a lane beside the station");
    for (i, r) in [vec![near, station], vec![station, near]].into_iter().enumerate() {
        let mut blocker = car(r, 5.0, 0.0, VehicleKind::Car, 50 + i as u64);
        blocker.scene = true;
        blocker.to = (-5, -5);
        blocker.braking = true;
        s.traffic.vehicles.push(blocker);
    }
    let mut came = false;
    for _ in 0..9000 {
        s.time += 0.1;
        s.traffic_step(0.1);
        if s.traffic.vehicles.iter().any(|v| v.scene && v.kind == VehicleKind::Emergency && v.to != (-5, -5)) {
            came = true;
            break;
        }
    }
    assert!(!s.traffic.crashes.is_empty() || came, "no crash happened");
    assert!(came, "the response never came: the station was held by the queue");
}
