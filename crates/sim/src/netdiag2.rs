//! Junction diagnostics (B94d): where vehicles stand inside a passage and why.

/// First touch of each across pair: who was moving, who held a grant, who was
/// in its passage. Counts by category and prints a few full examples.
#[test]
#[ignore]
fn across_touch() {
    use crate::traffic::Vehicle;
    let seeds: Vec<u64> = std::env::var("SEEDS").ok().map(|v| v.split(',').filter_map(|x| x.parse().ok()).collect()).unwrap_or(vec![7, 11, 3]);
    let mut by: std::collections::BTreeMap<String, u32> = Default::default();
    let mut shown = 0;
    let want: usize = std::env::var("SHOW").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
    let key = |w: &Vehicle| (w.started.to_bits(), w.from, w.to);
    for seed in seeds {
        let mut s = crate::jn_tests::town(seed, 22.0);
        let mut seen: std::collections::BTreeSet<[u64; 6]> = Default::default();
        for hour in [8.0, 17.5] {
            s.run_to(22.0 * 86400.0 + hour * 3600.0);
            for _ in 0..300 {
                crate::jn_tests::tick(&mut s);
            }
            for step in 0..900 {
                let before: Vec<Vehicle> = s.traffic.vehicles.clone();
                crate::jn_tests::tick(&mut s);
                let vs = &s.traffic.vehicles;
                for i in 0..vs.len() {
                    for j in (i + 1)..vs.len() {
                        if vs[i].wreck && vs[j].wreck {
                            continue;
                        }
                        let (a, b) = (vs[i].footprint(), vs[j].footprint());
                        let depth = (a.x1.min(b.x1) - a.x0.max(b.x0)).min(a.y1.min(b.y1) - a.y0.max(b.y0));
                        if depth < 0.05 {
                            continue;
                        }
                        let (di, dj) = (vs[i].pose().1, vs[j].pose().1);
                        if (di.0 * dj.0 + di.1 * dj.1).abs() > 0.5 {
                            continue;
                        }
                        let (ki, kj) = (key(&vs[i]), key(&vs[j]));
                        let (ia, ib) = (ki.0 ^ ((ki.1 .0 as u64) << 20) ^ (ki.1 .1 as u64), kj.0 ^ ((kj.1 .0 as u64) << 20) ^ (kj.1 .1 as u64));
                        let kk = if ia < ib { [ia, 0, 0, ib, 0, 0] } else { [ib, 0, 0, ia, 0, 0] };
                        if !seen.insert(kk) {
                            continue;
                        }
                        let desc = |v: &Vehicle| {
                            let moving = if v.vel < 0.05 { "stopped" } else { "moving" };
                            let inside = v.jn.pass.as_ref().map_or("nopass", |p| if v.travelled >= p.enter && v.travelled <= p.exit { "inside" } else if v.travelled < p.enter { "before" } else { "after" });
                            let g = if v.jn.granted { "granted" } else { "denied" };
                            let sl = if v.slot.is_some() { "slot" } else { "" };
                            let ig = if v.ignore > 0.0 { "LAPSE" } else if v.jn.force_until > 0.0 && s.traffic.clock < v.jn.force_until { "FORCED" } else { "" };
                            format!("{moving}/{inside}/{g}/{sl}{ig}")
                        };
                        let (da, db) = (desc(&vs[i]), desc(&vs[j]));
                        let (da, db) = if da < db { (da, db) } else { (db, da) };
                        *by.entry(format!("{da}  x  {db}")).or_default() += 1;
                        if shown < want {
                            shown += 1;
                            println!("=== seed {seed} h {hour} step {step} depth {depth:.2}");
                            for (k, v) in [(i, &vs[i]), (j, &vs[j])] {
                                let pv = before.iter().find(|w| key(w) == key(v));
                                println!("  #{k} {:?} {} vel {:.2} trav {:.2} pos {:?} dir {:?} held {:.1} deny {:?} blk {} pass {:?} before: {:?}", v.kind, desc(v), v.vel, v.travelled, v.pose().0, v.pose().1, v.held, v.jn.deny, v.jn.blocker as i32, v.jn.pass.as_ref().map(|p| (p.enter, p.exit, p.tiles.iter().map(|t| t.0).collect::<Vec<_>>())), pv.map(|w| (w.vel, w.jn.granted, w.jn.deny, w.travelled)));
                            }
                        }
                    }
                }
            }
        }
    }
    let total: u32 = by.values().sum();
    println!("across first-touch pairs deeper than 2 px: {total}");
    let mut v: Vec<_> = by.into_iter().collect();
    v.sort_by_key(|x| std::cmp::Reverse(x.1));
    for (k, n) in v.iter().take(25) {
        println!("   {n:4}  {k}");
    }
}

/// The first head held by a junction booking for a long time: everybody near it.
#[test]
#[ignore]
fn first_stuck() {
    let seed: u64 = std::env::var("SEED").ok().and_then(|v| v.parse().ok()).unwrap_or(7);
    let hour: f64 = std::env::var("HOUR").ok().and_then(|v| v.parse().ok()).unwrap_or(8.0);
    let at: f32 = std::env::var("HELD").ok().and_then(|v| v.parse().ok()).unwrap_or(150.0);
    let mut s = crate::jn_tests::town(seed, 22.0);
    s.run_to(22.0 * 86400.0 + hour * 3600.0);
    for step in 0..2400 {
        crate::jn_tests::tick(&mut s);
        let Some(c) = s.traffic.vehicles.iter().position(|v| v.held > at && v.jn.why == 4 && !v.wreck) else { continue };
        let cp = s.traffic.vehicles[c].pose().0;
        println!("step {step}: #{c} stuck; time {:.1}", s.time);
        for t in s.streetworks.lights.iter().filter(|t| (t.0 as f32 + 0.5 - cp.0).abs() < 6.0 && (t.1 as f32 + 0.5 - cp.1).abs() < 6.0) {
            let st = s.traffic.signals.get(t);
            println!("   light {:?}: signal {:?} since start {:?} until {:?} (time {:.1})", t, st.map(|x| x.axis), st.map(|x| s.time - x.start), st.map(|x| x.until - s.time), s.time);
        }
        {
            let v = &s.traffic.vehicles[c];
            if let Some(p) = &v.jn.pass {
                for &(t, d) in &p.tiles {
                    if s.streetworks.lights.contains(&t) {
                        println!("   head's passage light {:?} at d {:.2}: red {} (dir_in {:?})", t, d, s.light_sees_red(t, v, d), v.dir_at((d - 0.4).max(0.0)));
                    }
                }
            }
        }
        let plan = s.avoid_plan();
        let vs = &s.traffic.vehicles;
        for (i, v) in vs.iter().enumerate() {
            let p = v.pose().0;
            if (p.0 - cp.0).abs() > 3.5 || (p.1 - cp.1).abs() > 3.5 {
                continue;
            }
            println!("  (#{i}: booked {} granted {} lights near {:?} why {} yield_until {:.1} clock {:.1} stopped {} ignore {} force {:.1} leaving {} reroute_at {:.0})", v.jn.booked, v.jn.granted, (28..33).flat_map(|x| (30..38).map(move |y| (x, y))).filter(|t| s.streetworks.lights.contains(t)).collect::<Vec<_>>(), v.jn.why, v.jn.yield_until, s.traffic.clock, v.stopped, v.ignore, v.jn.force_until, v.jn.leaving, v.jn.reroute_at);
            println!(
                "  #{i} {:?} ({:.2},{:.2}) dir {:?} vel {:.2} held {:.0} c {:.2} {} deny {:?} blk {} hit {:?} by {} cap {:.2} pass {:?} slot {}",
                v.kind, p.0, p.1, v.pose().1, v.vel, v.held, v.travelled,
                if v.jn.granted { "GR" } else { "--" },
                v.jn.deny, v.jn.blocker as i32, plan[i].hit, plan[i].by as i32, plan[i].cap,
                v.jn.pass.as_ref().map(|q| (q.enter, q.exit, q.tiles.iter().map(|t| t.0).collect::<Vec<_>>())),
                v.slot.is_some()
            );
        }
        return;
    }
    println!("none");
}

/// Replay the first stuck vehicle's last minutes, one line per second.
#[test]
#[ignore]
fn stuck_replay() {
    let seed: u64 = std::env::var("SEED").ok().and_then(|v| v.parse().ok()).unwrap_or(7);
    let hour: f64 = std::env::var("HOUR").ok().and_then(|v| v.parse().ok()).unwrap_or(8.0);
    let key = |w: &crate::traffic::Vehicle| (w.started.to_bits(), w.from, w.to);
    let mut found = None;
    for pass in 0..2 {
        let mut s = crate::jn_tests::town(seed, 22.0);
        s.run_to(22.0 * 86400.0 + hour * 3600.0);
        for step in 0..2400 {
            crate::jn_tests::tick(&mut s);
            if pass == 0 {
                if let Some(v) = s.traffic.vehicles.iter().find(|v| v.held > 150.0 && v.jn.why == 4 && !v.wreck) {
                    found = Some(key(v));
                    println!("stuck found at step {step}");
                    break;
                }
            } else if step % 10 == 0 {
                let Some(me) = s.traffic.vehicles.iter().position(|w| Some(key(w)) == found) else { continue };
                let v = &s.traffic.vehicles[me];
                let lt = v.jn.pass.as_ref().and_then(|p| p.tiles.iter().map(|t| t.0).find(|t| s.streetworks.lights.contains(t)));
                let sig = lt.and_then(|t| s.traffic.signals.get(&t).cloned());
                if step % 100 == 0 {
                    if let (Some(p), Some(t)) = (v.jn.pass.as_ref(), lt) {
                        let d = p.tiles.iter().find(|q| q.0 == t).map(|q| q.1).unwrap_or(0.0);
                        let din = v.dir_at((d - 0.4).max(0.0));
                        let dout = v.dir_at(d + 0.6);
                        println!("   red? {} din {:?} dout {:?} d {:.2} enter {:.2} tiles {:?} classes {:?} {:?}", s.light_sees_red(t, v, d), din, dout, d, p.enter,
                            p.tiles, s.road_class(t.0, t.1 + 1), s.road_class(t.0, t.1 - 1));
                    }
                }
                println!(
                    "step {step} t {:.1}: c {:.2} vel {:.2} held {:.0} {} {:?} blk {} why {} light {:?} axis {:?} sincegreen {:?}",
                    s.time, v.travelled, v.vel, v.held, if v.jn.granted { "GR" } else { "--" }, v.jn.deny, v.jn.blocker as i32, v.jn.why, lt,
                    sig.map(|x| x.axis), sig.map(|x| s.time - x.start)
                );
            }
        }
        if found.is_none() {
            println!("none");
            return;
        }
    }
}

/// The fleet at the desktop size through a rush hour: want, have, standing, why not more.
#[test]
#[ignore]
fn fleet_size() {
    unsafe { std::env::set_var("BIG", "1") };
    let mut s = crate::jn_tests::town(7, 22.0);
    for hour in [8.0, 12.5, 17.5] {
        s.run_to(22.0 * 86400.0 + hour * 3600.0);
        let lanes = s.lane_tiles().len();
        for k in 0..6 {
            for _ in 0..600 {
                crate::jn_tests::tick(&mut s);
            }
            let n = s.traffic.vehicles.len();
            let held = s.traffic.vehicles.iter().filter(|v| v.held > 6.0 && !v.wreck && !v.scene).count();
            let moving = s.traffic.vehicles.iter().filter(|v| v.vel > 0.1).count();
            println!(
                "hour {hour} +{}s: lanes {lanes} cap {} want {:.0} have {n} moving {moving} held>6s {held}; spawned {} arrived {} skipped {:?} no_route {} pending {}",
                (k + 1) * 60,
                lanes / 6,
                (lanes / 6) as f32 * Traffic::busyness(s.time),
                s.traffic.spawned, s.traffic.arrived, s.traffic.skipped, s.traffic.no_route, s.traffic.pending.len()
            );
        }
    }
}

/// The islands world of the shot tool (seed 5, day 120, 7040x1440), pinned at 17:00, 7 minutes of traffic.
pub(crate) fn shots_world() -> crate::Sim {
    let (w, h) = (7040usize, 1440usize);
    let vp = map::world_for_viewport(w as i32, h as i32);
    let focus = map::screen_to_tile(&vp, w as f32 * 0.5, h as f32 * 0.5);
    let mut s = crate::Sim::with_focus_in(5, crate::Pace::Month, vp.w, vp.h, focus, Some(map::Biome::Islands));
    let sky = (0.30 * h as f32) as i32;
    s.set_viewport(vp.origin.0, vp.origin.1 + sky, w as i32, h as i32);
    s.set_horizon(sky, (160.0 * h as f32 / 1440.0) as i32);
    s.ending.world_days = 1e9;
    s.run_to(8.0 * 86400.0);
    s.plan_rail();
    s.run_to(120.0 * 86400.0);
    s.plan_rail();
    s
}

/// The jam in the shot world after a few minutes of traffic: who waits for whom.
#[test]
#[ignore]
fn shots_freeze() {
    let mut s = shots_world();
    s.set_clock_hour(std::env::var("HOUR").ok().and_then(|v| v.parse().ok()).unwrap_or(17.0));
    for _ in 0..600 {
        s.transport_step(0.25);
    }
    let secs: usize = std::env::var("SECS").ok().and_then(|v| v.parse().ok()).unwrap_or(420);
    for _ in 0..secs * 10 {
        crate::jn_tests::tick(&mut s);
    }
    let plan = s.avoid_plan();
    let vs = &s.traffic.vehicles;
    println!("vehicles {} moving {} lanes {}", vs.len(), vs.iter().filter(|v| v.vel > 0.1).count(), s.lane_tiles().len());
    let mut fig = Vec::new();
    s.people_view_into(&mut fig);
    for (i, v) in vs.iter().enumerate() {
        if v.vel > 0.05 || plan[i].hit != crate::avoid::Hit::Person {
            continue;
        }
        let p = v.pose().0;
        println!("PERSON-HEAD #{i} {:?} ({:.2},{:.2}) dir {:?} held {:.0}", v.kind, p.0, p.1, v.pose().1, v.held);
        for f in fig.iter().filter(|f| (f.x - p.0).abs() < 1.8 && (f.y - p.1).abs() < 1.8) {
            println!("     FIG ({:.3},{:.3}) {:?} dir {} lane {} carriageway {} crossing {}", f.x, f.y, f.pose, f.dir,
                s.map.at(f.x.floor() as i32, f.y.floor() as i32).kind.is_lane(),
                crate::sidewalks::on_carriageway(&s.map, f.x, f.y),
                crate::sidewalks::is_crossing(&s.map, f.x.floor() as i32, f.y.floor() as i32));
        }
        println!("     walkers near {:?} crossings near {:?}",
            s.traffic.walkers.iter().filter(|c| (c.0 - p.0).abs() < 1.8 && (c.1 - p.1).abs() < 1.8).collect::<Vec<_>>(),
            s.traffic.crossings.iter().filter(|c| (c.0 as f32 - p.0).abs() < 2.5 && (c.1 as f32 - p.1).abs() < 2.5).collect::<Vec<_>>());
    }
}

/// At the desktop size, 17:30 + 5 min: the heads of the standing queues and what holds each.
#[test]
#[ignore]
fn desktop_freeze() {
    unsafe { std::env::set_var("BIG", "1") };
    let mut s = crate::jn_tests::town(7, 22.0);
    let hour: f64 = std::env::var("HOUR").ok().and_then(|v| v.parse().ok()).unwrap_or(17.5);
    s.run_to(22.0 * 86400.0 + hour * 3600.0);
    let secs: usize = std::env::var("SECS").ok().and_then(|v| v.parse().ok()).unwrap_or(300);
    for _ in 0..secs * 10 {
        crate::jn_tests::tick(&mut s);
    }
    let plan = s.avoid_plan();
    let vs = &s.traffic.vehicles;
    println!("vehicles {} moving {}", vs.len(), vs.iter().filter(|v| v.vel > 0.1).count());
    for (i, v) in vs.iter().enumerate() {
        if v.vel > 0.05 || plan[i].hit == crate::avoid::Hit::Vehicle {
            continue;
        }
        let p = v.pose();
        println!(
            "HEAD #{i} {:?} ({:.2},{:.2}) dir {:?} held {:.0} hit {:?} deny {:?} blk {} why {} slot {} c {:.2} pass {:?}",
            v.kind, p.0 .0, p.0 .1, p.1, v.held, plan[i].hit, v.jn.deny, v.jn.blocker as i32, v.jn.why, v.slot.is_some(), v.travelled,
            v.jn.pass.as_ref().map(|q| (q.enter, q.exit, q.tiles.iter().map(|t| t.0).collect::<Vec<_>>()))
        );
        if plan[i].hit == crate::avoid::Hit::Person {
            let mut fig = Vec::new();
            s.people_view_into(&mut fig);
            for f in fig.iter().filter(|f| (f.x - p.0 .0).abs() < 1.8 && (f.y - p.0 .1).abs() < 1.8) {
                println!(
                    "     FIG ({:.2},{:.2}) {:?} dir {} lane {} carriageway {} crossing {}",
                    f.x, f.y, f.pose, f.dir,
                    s.map.at(f.x.floor() as i32, f.y.floor() as i32).kind.is_lane(),
                    crate::sidewalks::on_carriageway(&s.map, f.x, f.y),
                    crate::sidewalks::is_crossing(&s.map, f.x.floor() as i32, f.y.floor() as i32)
                );
            }
            println!("     crossings near {:?}", s.traffic.crossings.iter().filter(|c| (c.0 as f32 - p.0 .0).abs() < 2.5 && (c.1 as f32 - p.0 .1).abs() < 2.5).collect::<Vec<_>>());
            println!("     walkers near {:?}", s.traffic.walkers.iter().filter(|c| (c.0 - p.0 .0).abs() < 1.8 && (c.1 - p.0 .1).abs() < 1.8).collect::<Vec<_>>());
            // The same figures 30 s later, without touching the sim.
            let t0 = s.time;
            s.time += 30.0;
            let mut fig = Vec::new();
            s.people_view_into(&mut fig);
            let near: Vec<_> = fig.iter().filter(|f| (f.x - p.0 .0).abs() < 1.8 && (f.y - p.0 .1).abs() < 1.8).map(|f| (f.x, f.y, f.pose, f.dir)).collect();
            println!("     +30 s figures near: {:?}", near);
            s.time = t0;
        }
        let b = if plan[i].by != u16::MAX { plan[i].by as usize } else { v.jn.blocker as usize };
        if b < vs.len() {
            let w = &vs[b];
            let q = w.pose();
            println!(
                "     blocked by #{b} {:?} ({:.2},{:.2}) dir {:?} vel {:.2} held {:.0} hit {:?} deny {:?} {} c {:.2}",
                w.kind, q.0 .0, q.0 .1, q.1, w.vel, w.held, plan[b].hit, w.jn.deny, if w.jn.granted { "GR" } else { "--" }, w.travelled
            );
        }
    }
}

use crate::traffic::Traffic;

/// What the pedestrian refresh costs at the desktop size, and in which part.
#[test]
#[ignore]
fn walkers_cost() {
    unsafe { std::env::set_var("BIG", "1") };
    let mut s = crate::jn_tests::town(7, 22.0);
    for hour in [8.0, 12.5, 17.5, 22.5] {
        s.run_to(22.0 * 86400.0 + hour * 3600.0);
        for _ in 0..300 {
            crate::jn_tests::tick(&mut s);
        }
        let mut buf = Vec::new();
        let t = std::time::Instant::now();
        for _ in 0..200 {
            s.time += 0.1;
            s.people_view_into(&mut buf);
        }
        let dt = t.elapsed().as_secs_f64() / 200.0 * 1e6;
        let mut raw = Vec::new();
        let t = std::time::Instant::now();
        let tt = s.motion_smooth();
        let hr = (tt / 3600.0).rem_euclid(24.0);
        for _ in 0..200 {
            let world = crate::people::World { map: &s.map, lots: &s.lots, fields: &s.fields, seed: s.seed, motor: s.motor_traffic() };
            s.people.view_into(&world, hr, tt, s.weekday(), &mut raw);
        }
        let d2 = t.elapsed().as_secs_f64() / 200.0 * 1e6;
        println!("hour {hour}: figures {} view_into only {:.0} us, whole people_view_into {:.0} us (so weekly+waiting+pavement {:.0} us); vehicles {}", buf.len(), d2, dt, dt - d2, s.traffic.vehicles.len());
    }
}

/// The history of the first few across touches: 40 steps of each vehicle.
#[test]
#[ignore]
fn across_history() {
    use crate::traffic::Vehicle;
    let seed: u64 = std::env::var("SEED").ok().and_then(|v| v.parse().ok()).unwrap_or(7);
    let hour: f64 = std::env::var("HOUR").ok().and_then(|v| v.parse().ok()).unwrap_or(17.5);
    let want: usize = std::env::var("SHOW").ok().and_then(|v| v.parse().ok()).unwrap_or(1);
    let skip: usize = std::env::var("SKIP").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
    let key = |w: &Vehicle| (w.started.to_bits(), w.from, w.to);
    let mut s = crate::jn_tests::town(seed, 22.0);
    s.run_to(22.0 * 86400.0 + hour * 3600.0);
    for _ in 0..300 {
        crate::jn_tests::tick(&mut s);
    }
    let mut hist: Vec<Vec<Vehicle>> = Vec::new();
    let (mut shown, mut seen_n) = (0, 0);
    let mut seen = std::collections::BTreeSet::new();
    for step in 0..2000 {
        crate::jn_tests::tick(&mut s);
        hist.push(s.traffic.vehicles.clone());
        if hist.len() > 30 {
            hist.remove(0);
        }
        let vs = &s.traffic.vehicles;
        for i in 0..vs.len() {
            for j in (i + 1)..vs.len() {
                if vs[i].wreck || vs[j].wreck {
                    continue;
                }
                if !vs[i].footprint().overlaps(&vs[j].footprint()) {
                    continue;
                }
                let (di, dj) = (vs[i].pose().1, vs[j].pose().1);
                if (di.0 * dj.0 + di.1 * dj.1).abs() > 0.5 {
                    continue;
                }
                let (ki, kj) = (key(&vs[i]), key(&vs[j]));
                if !seen.insert((ki, kj)) {
                    continue;
                }
                seen_n += 1;
                if seen_n <= skip {
                    continue;
                }
                println!("=== step {step}: #{i} {:?} and #{j} {:?}", vs[i].kind, vs[j].kind);
                for h in &hist {
                    let a = h.iter().find(|w| key(w) == ki);
                    let b = h.iter().find(|w| key(w) == kj);
                    let f = |w: Option<&Vehicle>| match w {
                        Some(w) => format!(
                            "c {:.2} v {:.2} {} {:?} blk {} en {:.2} ex {:.2} f{} st {:.1} cl {}",
                            w.travelled,
                            w.vel,
                            if w.jn.granted { "GR" } else { "--" },
                            w.jn.deny,
                            w.jn.blocker as i32,
                            w.jn.pass.as_ref().map_or(-9.0, |p| p.enter),
                            w.jn.pass.as_ref().map_or(-9.0, |p| p.exit),
                            (w.jn.force_until > s.traffic.clock) as u8,
                            w.jn.stamp,
                            w.jn.pass.as_ref().map_or(0, |p| p.cells.len()),
                        ),
                        None => "-".into(),
                    };
                    println!("   A {} | B {}", f(a), f(b));
                }
                shown += 1;
                if shown >= want {
                    return;
                }
            }
        }
    }
}

/// Where do vehicles stand while inside a junction passage, and why?
#[test]
#[ignore]
fn box_stoppers() {
    let seeds: Vec<u64> = std::env::var("SEEDS").ok().map(|v| v.split(',').filter_map(|x| x.parse().ok()).collect()).unwrap_or(vec![7, 11, 3]);
    let mut by: std::collections::BTreeMap<String, u32> = Default::default();
    let (mut frames, mut inside_frames) = (0u64, 0u64);
    for seed in seeds {
        let mut s = crate::jn_tests::town(seed, 22.0);
        for hour in [8.0, 17.5] {
            s.run_to(22.0 * 86400.0 + hour * 3600.0);
            for step in 0..1200 {
                crate::jn_tests::tick(&mut s);
                if step < 300 || step % 2 == 1 {
                    continue;
                }
                for v in &s.traffic.vehicles {
                    if v.wreck || v.scene {
                        continue;
                    }
                    frames += 1;
                    let Some(p) = &v.jn.pass else { continue };
                    let c = v.travelled;
                    if c < p.enter || c > p.exit + 0.1 {
                        continue;
                    }
                    inside_frames += 1;
                    if v.vel >= 0.05 {
                        continue;
                    }
                    let key = format!("why {} deny {:?} slot {} ends {}", v.jn.why, v.jn.deny, v.slot.is_some(), p.ends);
                    *by.entry(key).or_default() += 1;
                }
            }
        }
    }
    println!("vehicle-frames {frames}, inside a passage {inside_frames}; standing inside, by reason:");
    for (k, n) in by {
        println!("   {n:6}  {k}");
    }
}
