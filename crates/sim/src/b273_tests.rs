//! B273 tests: what locked grown cities, each on its own.
use crate::{Pace, Sim};

/// B273: under the wallpaper's loop (`advance` moves the planning clock 20 s
/// at a time) a light gives both axes their green, and the crossings' turns
/// go round.
#[test]
fn lights_turn_green_under_the_wallpapers_loop() {
    let mut s = Sim::new(3, Pace::Month, 71, 71);
    s.run_to(86400.0);
    s.streetworks.lights.insert((30, 30));
    let dt = 1.0 / 30.0;
    let (mut green, mut turns, n) = ([0u32; 2], [0u32; 2], 240 * 30);
    for _ in 0..n {
        s.advance(dt);
        s.signal_step();
        let st = s.traffic.signals[&(30, 30)];
        if s.live_clock() >= st.start && s.live_clock() < st.until {
            green[st.axis as usize] += 1;
        }
        turns[s.walkers_turn((30, 30)) as usize] += 1;
    }
    for (k, g) in green.iter().enumerate() {
        assert!(*g as f32 > 0.3 * n as f32, "axis {k} green {g} of {n} frames");
    }
    assert!(turns[0] > n / 2 && turns[1] > n / 4, "crossing turns {turns:?} of {n}");
}

/// B273: the second track crosses streets, it never runs along one (a train
/// waited for the cars on its rails, the cars for its barriers, for good).
#[test]
fn the_second_track_never_runs_along_a_street() {
    let vp = map::world_for_viewport(1920, 1080);
    let focus = map::screen_to_tile(&vp, 960.0, 540.0);
    for seed in [1u64, 3] {
        let mut s = Sim::with_focus(seed, Pace::Month, vp.w, vp.h, focus);
        s.ending.world_days = 1e9;
        s.set_viewport(vp.origin.0, vp.origin.1, 1920, 1080);
        s.run_to(8.0 * 86400.0);
        s.plan_rail();
        s.run_to(21.0 * 86400.0);
        s.plan_rail();
        assert!(!s.rail.twin.is_empty(), "seed {seed}: no second track");
        let along: Vec<_> = s.rail.twin.iter().copied().filter(|&p| s.twin_along_street(p)).collect();
        assert!(along.is_empty(), "seed {seed}: second track along a street at {along:?}");
    }
}


/// B273: the box a train keeps clear in front of its engine lies along the
/// track, whichever way the track runs (a run along y read as a diagonal one,
/// and the box lay across it: the train waited for cars beside the line).
#[test]
fn a_trains_head_box_lies_along_its_track() {
    for (d, along_x) in [((1, 0), true), ((-1, 0), true), ((0, 1), false), ((0, -1), false)] {
        let m = crate::rail::Mover {
            kind: crate::rail::MoverKind::Train,
            route: (0..12).map(|k| (30 + d.0 * k, 30 + d.1 * k)).collect(),
            travelled: 4.0, speed: 2.0, shuttle: false, back: false, cars: 3, lift: 0, dwell: 0.0, cooldown: 0.0,
            set: 0, line: 0, mode: 0, phase: 0.0, turn: 0, stock: Default::default(),
        };
        let (b, dir) = m.head_box(m.travelled + 0.6);
        assert_eq!(dir, (d.0 as f32, d.1 as f32));
        assert_eq!(b.x1 - b.x0 > b.y1 - b.y0, along_x, "heading {d:?}: box {b:?}");
    }
}

/// B273: a platoon comes up to a level crossing with the road beyond it filling
/// from a crossing somebody stands on: nobody comes to rest on the rails.
#[test]
fn nobody_comes_to_rest_on_a_level_crossing() {
    let mut tried = 0;
    for seed in [2u64, 3] {
        let vp = map::world_for_viewport(1920, 1080);
        let mut s = Sim::with_focus_in(seed, Pace::Month, vp.w, vp.h, map::screen_to_tile(&vp, 960.0, 540.0), Some(map::Biome::Temperate));
        s.ending.world_days = 1e9;
        s.set_viewport(vp.origin.0, vp.origin.1, 1920, 1080);
        s.run_to(8.0 * 86400.0);
        s.plan_rail();
        s.run_to(20.0 * 86400.0);
        s.plan_rail();
        s.set_clock_hour(6.9);
        let rails = s.level_crossings();
        let lane = |s: &Sim, x: i32, y: i32| s.map.in_bounds(x, y) && s.map.at(x, y).kind.is_lane();
        for &(cx, cy) in &rails {
            for d in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                // a plain street over it, no junction for a few tiles
                let at = |k: i32| (cx + d.0 * k, cy + d.1 * k);
                if !(-9..=5).all(|k| lane(&s, at(k).0, at(k).1)) || (1..=2).any(|k| rails.contains(&at(k))) {
                    continue;
                }
                tried += 1;
                s.rail.movers.clear();
                s.rail.clock = 0.0;
                s.traffic.vehicles.clear();
                let route: Vec<(i32, i32)> = (-9..=5).map(at).collect();
                for (k, t) in [4.5f32, 3.4, 2.3, 1.2].iter().enumerate() {
                    s.traffic.vehicles.push(crate::jn_tests3::car(route.clone(), *t, 1.2, k as u64 + 1));
                }
                // Somebody on the carriageway two tiles past the rails.
                s.traffic.crossings = vec![at(2)];
                s.traffic.walkers_at = s.traffic.clock + 1.0e6;
                s.traffic.walkers.clear();
                for _ in 0..600 {
                    s.time += 1.0 / 30.0;
                    s.traffic_step(1.0 / 30.0);
                    for v in s.traffic.vehicles.iter().filter(|v| v.started >= 1.0 && v.started <= 4.0) {
                        let f = v.footprint();
                        let t = crate::collide::Aabb::around(cx as f32 + 0.5, cy as f32 + 0.5, 0.45, 0.45);
                        assert!(!(v.held > 3.0 && f.overlaps(&t)), "seed {seed}: {:?} stands on the crossing {:?} ({:?})", v.kind, (cx, cy), v.pose());
                    }
                }
                s.traffic.crossings.clear();
                for _ in 0..900 {
                    s.time += 1.0 / 30.0;
                    s.traffic_step(1.0 / 30.0);
                }
                let back = s.traffic.vehicles.iter().filter(|v| v.started >= 1.0 && v.started <= 4.0 && v.travelled < 9.0).count();
                assert!(back == 0, "seed {seed}: {back} did not go over {:?} once the road was clear", (cx, cy));
                break;
            }
        }
    }
    assert!(tried > 0, "no plain crossing in any of the cities");
    println!("{tried} crossings tried");
}

/// B273 r4: a unit that has moved out to the far side to get by a stopped one
/// (siren off) takes that offset neither into a junction nor through whoever
/// stands in the far lane (on the 11-17 save one turned out of a junction on
/// the wrong side and drove through four standing cars).
#[test]
fn a_unit_on_the_far_side_stops_short_of_the_junction_and_of_who_stands_there() {
    use crate::jn_tests3::{car, find_t, only_ours};
    let (half, side) = (6, 2);
    let (mut s, (tx, ty)) = (7u64..24)
        .find_map(|seed| {
            let t = crate::jn_tests::town(seed, 22.0);
            find_t(&t, half, side).map(|p| (t, p))
        })
        .expect("a T junction in a grown city");
    s.set_clock_hour(11.0);
    s.traffic.walkers_at = s.traffic.clock + 1.0e6;
    s.traffic.walkers.clear();
    s.traffic.crossings.clear();
    s.traffic.pending.clear();
    let east: Vec<(i32, i32)> = (-half..=half).map(|k| (tx + k, ty)).collect();
    let west: Vec<(i32, i32)> = (-half..=half).rev().map(|k| (tx + k, ty)).collect();
    let unit = |travelled: f32| {
        let mut v = car(east.clone(), travelled, 1.2, 31);
        v.kind = crate::traffic::VehicleKind::Emergency;
        v.em.centre = 2.0;
        v
    };
    // Two standing cars: one in the far lane; a queue of wrecks beside the
    // unit's way keeps it from going back to its own lane.
    let wreck = |route: &Vec<(i32, i32)>, travelled: f32, tag: u64| {
        let mut v = car(route.clone(), travelled, 0.0, tag);
        v.wreck = true;
        v
    };
    for (name, far, beside) in [("far-lane body", true, false), ("queue to the junction", false, true)] {
        s.traffic.vehicles.clear();
        s.traffic.vehicles.push(unit(0.6));
        if far {
            // (facing it, three tiles on, in its path on the far side)
            s.traffic.vehicles.push(wreck(&west, 2.0 * half as f32 - 3.6, 32));
        }
        if beside {
            for k in 0..9 {
                s.traffic.vehicles.push(wreck(&east, 1.2 + 0.5 * k as f32, 40 + k as u64));
            }
        }
        let tags: Vec<f64> = s.traffic.vehicles.iter().map(|v| v.started).collect();
        let (mut worst, mut in_box) = (0.0f32, 0u32);
        for _ in 0..200 {
            s.time += 0.1;
            s.traffic_step(0.1);
            only_ours(&mut s, &tags);
            let vs = &s.traffic.vehicles;
            let Some(u) = vs.iter().find(|v| v.started == 31.0) else { break };
            let f = u.footprint();
            for o in vs.iter().filter(|o| o.started != 31.0) {
                let g = o.footprint();
                worst = worst.max((f.x1.min(g.x1) - f.x0.max(g.x0)).min(f.y1.min(g.y1) - f.y0.max(g.y0)));
            }
            let c = u.tile_at(u.travelled + u.kind.length() * 0.5);
            in_box += (c == (tx, ty) && u.em.centre > 0.5) as u32;
        }
        println!("{name}: deepest {worst:.3}, steps in the junction off its lane {in_box}");
        assert!(worst < 0.03, "{name}: drove {worst:.2} into a standing body");
        assert_eq!(in_box, 0, "{name}: took the far side into the junction");
    }
}

/// B273 r4: one refused a junction and waiting at its line is not let in
/// because the meeting place has grown back over the street it stands in
/// (both crossing pairs traced on the 11-23 save: "phys true, let_in false"
/// made it committed to the ground it had just been refused).
#[test]
fn a_refused_vehicle_is_not_let_in_by_the_meeting_place_growing_round_it() {
    use crate::jn_tests3::{car, find_t, only_ours};
    let (half, side) = (4, 5);
    let (mut s, (tx, ty)) = (7u64..20)
        .find_map(|seed| {
            let t = crate::jn_tests::town(seed, 22.0);
            find_t(&t, half, side).map(|p| (t, p))
        })
        .expect("a T junction in a grown city");
    s.set_clock_hour(11.0);
    s.traffic.walkers_at = s.traffic.clock + 1.0e6;
    s.traffic.walkers.clear();
    s.traffic.crossings.clear();
    let mut out: Vec<(i32, i32)> = (1..=side).rev().map(|k| (tx, ty + k)).collect();
    out.extend((0..=half).map(|k| (tx - k, ty)));
    let west: Vec<(i32, i32)> = (-half..=half).rev().map(|k| (tx + k, ty)).collect();
    s.traffic.vehicles.clear();
    s.traffic.vehicles.push(car(out, side as f32 - 4.0, 0.8, 41));
    // (a wreck on the far half of the T holds it)
    let mut w = car(west, half as f32, 0.0, 42);
    w.wreck = true;
    s.traffic.vehicles.push(w);
    let mut tags = vec![41.0, 42.0];
    let mut line = 0.0;
    let (mut grew, mut let_in, mut went) = (false, false, 0.0f32);
    for k in 0..160 {
        if k == 100 {
            // Somebody sets off down the side street just behind its line.
            line = s.traffic.vehicles[0].travelled;
            assert!(!s.traffic.vehicles[0].jn.granted && s.traffic.vehicles[0].vel < 0.02, "it does not wait at the T");
            let down: Vec<(i32, i32)> = (2..=side).map(|k| (tx, ty + k)).collect();
            let mut d = car(down, 0.2, 0.0, 43);
            d.pace = 0.05;
            s.traffic.vehicles.push(d);
            tags.push(43.0);
        }
        s.time += 0.1;
        s.traffic_step(0.1);
        only_ours(&mut s, &tags);
        let v = &s.traffic.vehicles[0];
        if k >= 100 {
            grew |= v.jn.pass.as_ref().is_some_and(|p| p.tiles.iter().any(|t| t.0 == (tx, ty + 2)) && v.travelled > p.enter);
            let_in |= v.jn.granted;
            went = went.max(v.travelled - line);
        }
    }
    println!("grew {grew} let in {let_in} went {went:.2}");
    assert!(grew, "the meeting place did not grow back over it");
    assert!(!let_in && went < 0.06, "let in {let_in}, went {went:.2} past its line");
}

/// B273 r4: a driver holding back at a junction mouth for a siren stops at the
/// booking's line: it is not in the box, and is not committed to it.
#[test]
fn a_driver_holding_for_a_siren_stops_at_its_line() {
    use crate::jn_tests3::{car, find_t, only_ours};
    let (half, side) = (4, 5);
    let (mut s, (tx, ty)) = (7u64..20)
        .find_map(|seed| {
            let t = crate::jn_tests::town(seed, 22.0);
            find_t(&t, half, side).map(|p| (t, p))
        })
        .expect("a T junction in a grown city");
    s.set_clock_hour(11.0);
    s.traffic.walkers_at = s.traffic.clock + 1.0e6;
    s.traffic.walkers.clear();
    s.traffic.crossings.clear();
    let mut out: Vec<(i32, i32)> = (1..=side).rev().map(|k| (tx, ty + k)).collect();
    out.extend((0..=half).map(|k| (tx - k, ty)));
    for mode in [1u8, 2] {
        for start in [1.0f32, 1.6, 2.2] {
            s.traffic.vehicles.clear();
            s.traffic.vehicles.push(car(out.clone(), start, 0.8, 51));
            let mut inside = 0;
            for k in 0..60 {
                let v = &mut s.traffic.vehicles[0];
                v.em.give = 1.0;
                v.em.mode = mode;
                v.em.waited = 0.0;
                s.time += 0.1;
                s.traffic_step(0.1);
                only_ours(&mut s, &[51.0]);
                let v = &s.traffic.vehicles[0];
                inside += (k > 2 && v.jn.pass.as_ref().is_some_and(|p| p.tiles.iter().any(|t| t.0 == (tx, ty)) && v.travelled >= p.enter)) as u32;
            }
            let v = &s.traffic.vehicles[0];
            println!("mode {mode} from {start}: stands at {:.2}, deny {:?}, inside {inside}", v.travelled, v.jn.deny);
            assert_eq!(inside, 0, "mode {mode} from {start}: held for a siren inside the junction's ground");
        }
    }
}

/// B273 r4: the one behind goes in nose to tail with its leader only while
/// the leader leaves the ground the same way: one that turns off and has to
/// stop in its turn (a person on the crossing beyond) is not clipped by the
/// follower going straight on.
#[test]
fn a_follower_keeps_off_a_leader_that_turns_off_and_stops_in_its_turn() {
    use crate::jn_tests3::{car, find_t, only_ours};
    use crate::traffic::VehicleKind;
    let (half, side) = (6, 2);
    let (mut s, (tx, ty)) = (7u64..24)
        .find_map(|seed| {
            let t = crate::jn_tests::town(seed, 22.0);
            find_t(&t, half, side).map(|p| (t, p))
        })
        .expect("a T junction in a grown city");
    s.set_clock_hour(11.0);
    s.traffic.walkers_at = s.traffic.clock + 1.0e6;
    s.traffic.walkers.clear();
    s.traffic.crossings.clear();
    let east: Vec<(i32, i32)> = (-half..=half).map(|k| (tx + k, ty)).collect();
    let mut right: Vec<(i32, i32)> = (-half..=0).map(|k| (tx + k, ty)).collect();
    right.extend((1..=side).map(|k| (tx, ty + k)));
    for kind in [VehicleKind::Car, VehicleKind::Truck, VehicleKind::Bus] {
        s.traffic.vehicles.clear();
        let mut lead = car(right.clone(), half as f32 - 2.8, 0.9, 61);
        lead.kind = kind;
        s.traffic.vehicles.push(lead);
        s.traffic.vehicles.push(car(east.clone(), half as f32 - 4.6, 1.0, 62));
        let (mut worst, mut follower) = (0.0f32, 0.0f32);
        for _ in 0..200 {
            // Somebody steps out just as the leader is half way round.
            if s.traffic.vehicles[0].started == 61.0 {
                let l = &mut s.traffic.vehicles[0];
                if l.travelled > half as f32 + 0.15 {
                    s.traffic.crossings = vec![(tx, ty + 1)];
                    l.vel = 0.0;
                }
            }
            s.traffic.walkers_at = s.traffic.clock + 1.0e6;
            s.time += 0.1;
            s.traffic_step(0.1);
            only_ours(&mut s, &[61.0, 62.0]);
            let vs = &s.traffic.vehicles;
            let (Some(a), Some(b)) = (vs.iter().find(|v| v.started == 61.0), vs.iter().find(|v| v.started == 62.0)) else { break };
            follower = b.travelled;
            let (f, g) = (a.footprint(), b.footprint());
            if f.overlaps(&g) {
                worst = worst.max((f.x1.min(g.x1) - f.x0.max(g.x0)).min(f.y1.min(g.y1) - f.y0.max(g.y0)));
            }
        }
        s.traffic.crossings.clear();
        println!("{kind:?}: deepest {worst:.3}, follower got to {follower:.2}");
        assert!(worst < 0.03, "{kind:?}: the follower drove {worst:.2} into it");
    }
}

/// B273 r4: one let into a junction stops short of somebody standing in its
/// way there, whichever way that one faces.
#[test]
fn nobody_drives_into_one_that_stands_across_its_way() {
    use crate::jn_tests3::{car, find_t, only_ours};
    let (half, side) = (6, 3);
    let (mut s, (tx, ty)) = (7u64..30)
        .find_map(|seed| {
            let t = crate::jn_tests::town(seed, 22.0);
            find_t(&t, half, side).map(|p| (t, p))
        })
        .expect("a T junction in a grown city");
    s.set_clock_hour(11.0);
    s.traffic.walkers_at = s.traffic.clock + 1.0e6;
    s.traffic.walkers.clear();
    s.traffic.crossings.clear();
    let east: Vec<(i32, i32)> = (-half..=half).map(|k| (tx + k, ty)).collect();
    let mut up: Vec<(i32, i32)> = (1..=side).rev().map(|k| (tx, ty + k)).collect();
    up.extend((0..=half).map(|k| (tx - k, ty)));
    s.traffic.vehicles.clear();
    s.traffic.vehicles.push(car(east, half as f32 - 1.15, 0.6, 71));
    // (its nose out over the near lane, held there)
    s.traffic.vehicles.push(car(up, side as f32 - 0.35, 0.0, 72));
    let mut worst = 0.0f32;
    for _ in 0..80 {
        let o = s.traffic.vehicles.iter_mut().find(|v| v.started == 72.0).unwrap();
        o.travelled = side as f32 - 0.35;
        o.vel = 0.0;
        o.held = o.held.max(1.0);
        // (let in both: the booking is not what keeps them apart here)
        let v = s.traffic.vehicles.iter_mut().find(|v| v.started == 71.0).unwrap();
        v.jn.granted = true;
        v.jn.booked = true;
        s.traffic.walkers_at = s.traffic.clock + 1.0e6;
        s.time += 0.1;
        s.traffic_step(0.1);
        only_ours(&mut s, &[71.0, 72.0]);
        let vs = &s.traffic.vehicles;
        let (Some(a), Some(b)) = (vs.iter().find(|v| v.started == 71.0), vs.iter().find(|v| v.started == 72.0)) else { break };
        let (f, g) = (a.footprint(), b.footprint());
        if f.overlaps(&g) {
            worst = worst.max((f.x1.min(g.x1) - f.x0.max(g.x0)).min(f.y1.min(g.y1) - f.y0.max(g.y0)));
        }
    }
    println!("deepest {worst:.3}");
    assert!(worst < 0.08, "drove {worst:.2} into it");
}

/// B273 r4: one on a parallel street that heads the same way is not "in
/// front in the same stream" (save 11-17 n1: a bus went in over the booking of
/// a car two streets off, about to turn into its lane).
#[test]
fn one_on_a_parallel_street_is_not_in_front() {
    let a = crate::jn_tests3::car(vec![(60, 75), (80, 75)], 6.8, 0.8, 1);
    let ahead = crate::jn_tests3::car(vec![(60, 75), (80, 75)], 8.1, 0.8, 2);
    let parallel = crate::jn_tests3::car(vec![(60, 77), (68, 77), (68, 75), (80, 75)], 7.6, 0.8, 3);
    assert!(crate::junction::in_front_in_lane(&a, (1.0, 0.0), &ahead));
    assert!(!crate::junction::in_front_in_lane(&ahead, (1.0, 0.0), &a));
    assert!(!crate::junction::in_front_in_lane(&a, (1.0, 0.0), &parallel));
}

/// B273 r4: a car waiting at a red with its nose at the line stays there, with
/// a siren about or not (the meeting place reaching back
/// over the street it stands in let it creep, or drive, over the line).
#[test]
fn a_car_waiting_at_a_red_light_stays_behind_the_line() {
    use crate::jn_tests3::{car, only_ours};
    let mut s = crate::jn_tests::town(7, 22.0);
    s.set_clock_hour(11.0);
    s.traffic.walkers.clear();
    s.traffic.crossings.clear();
    let lane = |s: &Sim, x: i32, y: i32| s.map.in_bounds(x, y) && s.map.at(x, y).kind.is_lane();
    let lights: Vec<(i32, i32)> = s.streetworks.lights.iter().copied().collect();
    let (lx, ly) = lights
        .into_iter()
        .find(|&(x, y)| {
            (-3..=3).all(|k| lane(&s, x + k, y))
                && (-3..0).all(|k| s.lane_count((x + k, y)) <= 2 && !s.streetworks.lights.contains(&(x + k, y)))
                && lane(&s, x, y + 1)
        })
        .expect("a light with a street along x");
    let route: Vec<(i32, i32)> = (-3..=3).map(|k| (lx + k, ly)).collect();
    for siren in [false, true] {
        s.traffic.vehicles.clear();
        let mut v = car(route.clone(), 0.0, 0.0, 81);
        // (its nose 0.03 short of the light's tile)
        v.travelled = 2.5 - v.kind.length() * 0.5 - 0.03;
        s.traffic.vehicles.push(v);
        // Somebody crossing the light, so that it is a meeting place for both.
        let down: Vec<(i32, i32)> = vec![(lx, ly + 1), (lx, ly)];
        s.traffic.vehicles.push(car(down, 0.0, 0.0, 82));
        let mut worst = 0.0f32;
        for _ in 0..200 {
            s.traffic.walkers_at = s.traffic.clock + 1.0e6;
            let now = s.live_clock();
            s.traffic.signals.insert((lx, ly), crate::junction::SignalState { axis: 1, start: now - 8.0, until: now + 20.0 });
            if siren {
                // (what lets a body "clear" the box on red for a siren)
                let v = s.traffic.vehicles.iter_mut().find(|v| v.started == 81.0).unwrap();
                v.em.give = 1.0;
                v.em.waited = 0.0;
            }
            let w = s.traffic.vehicles.iter_mut().find(|v| v.started == 82.0).unwrap();
            w.travelled = 0.0;
            w.vel = 0.0;
            s.time += 0.1;
            s.traffic_step(0.1);
            only_ours(&mut s, &[81.0, 82.0]);
            let Some(v) = s.traffic.vehicles.iter().find(|v| v.started == 81.0) else { break };
            worst = worst.max(v.travelled + v.kind.length() * 0.5 - 2.5);
        }
        println!("siren {siren}: nose got {worst:.2} past the line");
        assert!(worst < 0.03, "siren {siren}: went {worst:.2} over the line on red");
    }
}

/// B273 r4: nobody gives way to one that waits, by any of the several it waits
/// for, for the one giving way (save 11-23 n1: the head of a queue gave way to
/// one behind a car that faced a taxi that waited for that queue; locked).
#[test]
fn the_waiting_ring_is_found_by_every_edge() {
    use crate::jn_tests3::car;
    // 0 gives way to 1 (shared cell); 1 follows 2; 2 and 3 face each other;
    // 3 is also refused ground by 4, which follows 0.
    let mk = |r: Vec<(i32, i32)>, t: u64| car(r, 2.0, 0.0, t);
    let mut vs = vec![
        mk(vec![(10, 5), (2, 5)], 0),
        mk(vec![(5, 0), (5, 9)], 1),
        mk(vec![(20, 5), (28, 5)], 2),
        mk(vec![(30, 5), (22, 5)], 3),
        mk(vec![(12, 5), (4, 5)], 4),
    ];
    vs[3].jn.deny = crate::junction::Deny::Cells;
    vs[3].jn.blocker = 4;
    let u = u16::MAX;
    let claims = vec![(0u16, (20, 20), 1.0f32, 3.0f32, 4.0f32), (1u16, (20, 20), -0.5f32, 1.5f32, 2.5f32)];
    let free = crate::junction::commit_yields(&vs, &claims, &[u, 2, u, u, u], &[1.0; 5], &[true, false, true, true, true], &[false; 5]);
    assert!(free[0].is_some(), "0 gives way when nobody waits for it");
    let ring = crate::junction::commit_yields(&vs, &claims, &[u, 2, 3, 2, 0], &[1.0; 5], &[true, false, true, true, true], &[false; 5]);
    assert!(ring[0].is_none(), "0 still gives way round the ring");
}

/// B273 r4: a unit that leaves a scene drives off from where it stands. It was
/// put on a new route at its start: every unit of the scene jumped to the same
/// tile centre, into one another (11-17 save n1, t+6189 and t+3769: two units
/// and a tow truck at (82.5, 85.5)).
#[test]
fn units_leave_a_scene_from_where_they_stand() {
    use crate::jn_tests3::{car, find_t};
    let half = 6;
    let (mut s, (tx, ty)) = (7u64..24)
        .find_map(|seed| {
            let t = crate::jn_tests::town(seed, 22.0);
            find_t(&t, half, 2).map(|p| (t, p))
        })
        .expect("a T junction in a grown city");
    let mut tried = 0;
    for west in [false, true] {
        let mut road: Vec<(i32, i32)> = (-half..=half).map(|k| (tx + k, ty)).collect();
        if west {
            road.reverse();
        }
        s.traffic.vehicles.clear();
        s.traffic.crashes.clear();
        let site = *road.last().unwrap();
        for (k, at) in [2.0f32, 3.3, 4.6].into_iter().enumerate() {
            let mut v = car(road.clone(), at, 0.0, 50 + k as u64);
            v.kind = crate::traffic::VehicleKind::Emergency;
            v.style = [crate::traffic::style::POLICE, crate::traffic::style::AMBULANCE, crate::traffic::style::SALOON][k];
            v.scene = true;
            v.em.parked = true;
            s.traffic.vehicles.push(v);
        }
        s.traffic.crashes.push(crate::avoid::Crash {
            pos: (site.0 as f32 + 0.5, site.1 as f32 + 0.5),
            tile: site,
            t0: 0.0,
            heads: [(1.0, 0.0), (-1.0, 0.0)],
            police: true,
            ambulance: true,
            tow: true,
            tow_at: None,
            seed: 1,
        });
        let before: Vec<_> = s.traffic.vehicles.iter().map(|v| v.pose()).collect();
        s.clear_scene(0);
        for (v, (p, d)) in s.traffic.vehicles.iter().zip(&before) {
            if v.done() {
                continue;
            }
            let (q, e) = v.pose();
            println!("west {west}: {p:?} {d:?} -> {q:?} {e:?}, {} tiles to go", v.route.len());
            // (Where the street leads nowhere else it turns round on its tile.)
            let turned = d.0 * e.0 + d.1 * e.1 < 0.0;
            let far = (p.0 - q.0).abs().max((p.1 - q.1).abs());
            assert!(far < if turned { 1.0 } else { 0.02 }, "a unit jumped {p:?} -> {q:?}");
            assert!(!(turned && !west), "a unit turned round with a way on");
            assert!(!v.scene && *v.route.last().unwrap() == v.to);
            tried += 1;
        }
    }
    assert!(tried >= 6, "only {tried} units had a way home");
}

/// B273 r4: a passage with two lights in it (junctions two tiles apart) is
/// booked on the green of the first; the second's red is still seen in time.
#[test]
fn a_booking_answers_for_the_first_light_of_its_passage_only() {
    use crate::jn_tests3::{car, only_ours};
    let mut s = crate::jn_tests::town(7, 22.0);
    s.set_clock_hour(11.0);
    s.traffic.walkers.clear();
    s.traffic.crossings.clear();
    let lane = |s: &Sim, x: i32, y: i32| s.map.in_bounds(x, y) && s.map.at(x, y).kind.is_lane();
    let (w, h) = (s.map.w as i32, s.map.h as i32);
    let (lx, ly) = (0..w)
        .flat_map(|x| (0..h).map(move |y| (x, y)))
        .find(|&(x, y)| {
            (-3..=5).all(|k| lane(&s, x + k, y))
                && (-3..=5).all(|k| k == 0 || k == 2 || !s.streetworks.lights.contains(&(x + k, y)))
                && (-3..0).chain(3..=5).all(|k| s.lane_count((x + k, y)) <= 2)
        })
        .expect("a street along x");
    s.streetworks.lights.insert((lx, ly));
    s.streetworks.lights.insert((lx + 2, ly));
    let mut v = car((-3..=5).map(|k| (lx + k, ly)).collect(), 0.0, 0.9, 81);
    v.travelled = 1.5;
    v.kind = crate::traffic::VehicleKind::Truck;
    s.traffic.vehicles.clear();
    s.traffic.vehicles.push(v);
    // Somebody crossing each light, so that both are meeting places.
    let cross = [82.0f64, 84.0];
    for k in [0i32, 2] {
        s.traffic.vehicles.push(car((-4..=4).map(|j| (lx + k, ly - j)).collect(), 0.0, 0.0, 82 + k as u64));
    }
    let ours: Vec<f64> = std::iter::once(81.0).chain(cross.iter().copied()).collect();
    let (mut worst, mut both, mut over) = (f32::MIN, false, false);
    for _ in 0..120 {
        s.traffic.walkers_at = s.traffic.clock + 1.0e6;
        let now = s.live_clock();
        s.traffic.signals.insert((lx, ly), crate::junction::SignalState { axis: 0, start: now - 2.0, until: now + 20.0 });
        s.traffic.signals.insert((lx + 2, ly), crate::junction::SignalState { axis: 1, start: now + 1.0, until: now + 20.0 });
        for c in &cross {
            let w = s.traffic.vehicles.iter_mut().find(|v| v.started == *c).unwrap();
            w.travelled = 0.0;
            w.vel = 0.0;
        }
        s.time += 0.1;
        s.traffic_step(0.1);
        only_ours(&mut s, &ours);
        let Some(v) = s.traffic.vehicles.iter().find(|v| v.started == 81.0) else { break };
        both |= v.jn.booked && v.jn.pass.as_ref().is_some_and(|q| [(lx, ly), (lx + 2, ly)].iter().all(|l| q.tiles.iter().any(|p| p.0 == *l)));
        let nose = v.travelled + v.kind.length() * 0.5;
        over |= nose > 3.0;
        worst = worst.max(nose - 4.5);
        if std::env::var("SAY").is_ok() {
            println!("{} blk {} pass {:?}", crate::b273_events::say(v), v.jn.blocker as i16, v.jn.pass.as_ref().map(|q| (q.enter, q.exit, q.tiles.clone())));
        }
    }
    assert!(both, "no passage with both lights was booked");
    assert!(over, "it never went through the first light");
    println!("nose got {worst:.2} past the second line");
    assert!(worst < 0.03, "went {worst:.2} over the second line on red");
}

/// B273 r4 (save 11-23, 07:22): a car at the end of its turn with the corner of
/// its box on a waiting tram's drives on, off it (held there by the tram it was
/// leaving, it held up the tram that tram waited for: the town stood for the
/// rest of the day). One whose way leads into a tram stays.
#[test]
fn a_car_drives_off_a_tram_it_is_already_leaving() {
    use crate::jn_tests3::{car, only_ours};
    let mut s = crate::jn_tests::town(7, 22.0);
    s.set_clock_hour(11.0);
    let lane = |s: &Sim, x: i32, y: i32| s.map.in_bounds(x, y) && s.map.at(x, y).kind.is_lane();
    let (w, h) = (s.map.w as i32, s.map.h as i32);
    let (x, y) = (0..w)
        .flat_map(|x| (0..h).map(move |y| (x, y)))
        .find(|&(x, y)| (-1..=4).all(|k| lane(&s, x + k, y)) && (1..=2).all(|k| lane(&s, x, y - k)) && !s.streetworks.lights.contains(&(x, y)))
        .expect("a street down onto a street along x");
    let turning = vec![(x, y - 2), (x, y - 1), (x, y), (x + 1, y), (x + 2, y), (x + 3, y), (x + 4, y)];
    let straight: Vec<(i32, i32)> = (-1..=4).map(|k| (x + k, y)).collect();
    // (its route, where it stands, how far along +x the tram's head is and the
    // tram's side of the middle, whether it goes on)
    for (route, at, head, lateral, goes) in [(turning, 2.0f32, 0.95f32, 1.0f32, true), (straight, 1.0, 1.0, -1.0, false)] {
        s.traffic.vehicles.clear();
        s.traffic.walkers.clear();
        s.traffic.crossings.clear();
        let mut v = car(route, at, 0.0, 81);
        // where the save's car stood: its box a hair over the tram's
        v.jn.booked = true;
        v.jn.granted = true;
        s.traffic.vehicles.push(v);
        // A tram coming along -x (its own side of the middle), or standing on
        // the other lane, the car's, the same way round as the car.
        let track: Vec<(i32, i32)> = if lateral > 0.0 { (-8..=8).rev().map(|k| (x + k, y)).collect() } else { (-8..=8).map(|k| (x + k, y)).collect() };
        let from = if lateral > 0.0 { 8.5 - head } else { 8.0 - 0.5 + head };
        let tram = crate::rail::Mover {
            kind: crate::rail::MoverKind::Tram,
            route: track,
            travelled: from,
            speed: 0.0,
            shuttle: true,
            back: false,
            cars: 0,
            lift: 0,
            dwell: 1.0e9,
            cooldown: 0.0,
            set: 0,
            line: 0,
            mode: 0,
            phase: 0.0,
            turn: 0,
            stock: Default::default(),
        };
        s.rail.movers.retain(|m| m.kind != crate::rail::MoverKind::Tram);
        s.rail.movers.push(tram);
        let b = s.tram_bodies();
        // Set it where its box (it lies down half way round the turn) is first on
        // the tram's.
        if goes {
            let v = &mut s.traffic.vehicles[0];
            while !v.footprint().overlaps(&b[0]) && v.travelled < 2.4 {
                v.travelled += 0.01;
            }
        } else {
            let v = &mut s.traffic.vehicles[0];
            while !v.footprint().overlaps(&b[0]) {
                v.travelled += 0.01;
            }
        }
        let t0 = s.traffic.vehicles[0].travelled;
        assert!(s.traffic.vehicles[0].footprint().overlaps(&b[0]), "goes {goes}: it does not stand on the tram's box: {:?} {:?}", s.traffic.vehicles[0].footprint(), b[0]);
        for _ in 0..40 {
            s.traffic.walkers_at = s.traffic.clock + 1.0e6;
            s.time += 0.1;
            s.traffic_step(0.1);
            only_ours(&mut s, &[81.0]);
        }
        let gone = s.traffic.vehicles.first().map_or(9.0, |v| v.travelled - t0);
        println!("goes {goes}: {gone:.2}");
        if goes {
            assert!(gone > 0.4, "it stood by the tram it was leaving ({gone:.2})");
        } else {
            assert!(gone < 0.05, "it drove on into the tram ({gone:.2})");
        }
    }
}

/// B273 r6: a queue does not hold ground against the one in front of it,
/// even when that one has pulled out to pass (it left the follow chain) or
/// the queue stands for a siren; somebody alongside, oncoming, or not wholly
/// behind still does.
#[test]
fn the_queue_behind_holds_nothing_against_the_one_in_front() {
    use crate::jn_tests3::car;
    let street = vec![(30, 10), (30, 30)];
    // The passer, out in the oncoming lane beside a unit parked at its scene.
    let mut passer = car(street.clone(), 12.5, 0.0, 1);
    passer.em.centre = 2.0;
    let queue = car(street.clone(), 11.3, 0.0, 2);
    assert!(crate::junction::wholly_behind(&passer, &queue), "the queue behind it");
    // Two in one lane, nose to tail and touching: the chain's case, kept.
    let next = car(street.clone(), 12.5 - passer.kind.length() * 0.9, 0.0, 3);
    assert!(!crate::junction::wholly_behind(&passer, &next), "not wholly behind");
    // Alongside: the unit it is passing.
    let unit = car(street.clone(), 12.6, 0.0, 4);
    assert!(!crate::junction::wholly_behind(&passer, &unit), "alongside");
    // Oncoming, and one on a parallel street.
    let oncoming = car(vec![(30, 30), (30, 10)], 9.0, 0.8, 5);
    assert!(!crate::junction::wholly_behind(&passer, &oncoming), "oncoming");
    let parallel = car(vec![(33, 10), (33, 30)], 10.0, 0.8, 6);
    assert!(!crate::junction::wholly_behind(&passer, &parallel), "a parallel street");
    // And in front is never behind.
    assert!(!crate::junction::wholly_behind(&queue, &passer));
}
