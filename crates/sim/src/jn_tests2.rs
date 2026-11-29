//! B94b: more diagnostics.

use crate::jn_tests::{tick, town};
use crate::traffic::Vehicle;

/// The first checker overlap, with the last 3 seconds of both vehicles.
#[test]
#[ignore]
fn overlap_history() {
    let seed: u64 = std::env::var("SEED").ok().and_then(|v| v.parse().ok()).unwrap_or(7);
    let skip: usize = std::env::var("SKIP").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
    let mut found = 0;
    let mut s = town(seed, 22.0);
    for hour in [8.0, 12.5, 17.5, 22.5] {
        s.run_to(22.0 * 86400.0 + hour * 3600.0);
        let mut hist: Vec<Vec<Vehicle>> = Vec::new();
        for step in 0..1200 {
            tick(&mut s);
            hist.push(s.traffic.vehicles.clone());
            if hist.len() > 600 {
                hist.remove(0);
            }
            let vs = s.traffic.vehicles.clone();
            for i in 0..vs.len() {
                for j in (i + 1)..vs.len() {
                    if vs[i].wreck && vs[j].wreck {
                        continue;
                    }
                    let (a, b) = (vs[i].footprint(), vs[j].footprint());
                    let depth = (a.x1.min(b.x1) - a.x0.max(b.x0)).min(a.y1.min(b.y1) - a.y0.max(b.y0));
                    if !a.overlaps(&b) || depth < 0.06 {
                        continue;
                    }
                    if found < skip {
                        found += 1;
                        for _ in 0..40 {
                            tick(&mut s);
                        }
                        hist.clear();
                        continue;
                    }
                    println!("=== seed {seed} hour {hour} step {step} depth {depth:.2}: #{i} {:?} vs #{j} {:?}", vs[i].kind, vs[j].kind);
                    let key = |w: &Vehicle| (w.started.to_bits(), w.from, w.to);
                    let (ki, kj) = (key(&vs[i]), key(&vs[j]));
                    for (n, h) in hist.iter().enumerate() {
                        let prev = if n > 0 { Some(&hist[n - 1]) } else { None };
                        let sig = |hh: &Vec<Vehicle>, k: &(u64, (i32, i32), (i32, i32))| hh.iter().find(|w| key(w) == *k).map(|w| (w.jn.granted, w.jn.deny, w.jn.why, w.vel < 0.05, w.jn.pass.as_ref().map(|p| p.tiles.len())));
                        let changed = match prev {
                            Some(pp) => sig(pp, &ki) != sig(h, &ki) || sig(pp, &kj) != sig(h, &kj),
                            None => true,
                        };
                        if !changed && n + 3 < hist.len() {
                            continue;
                        }
                        let f = |w: Option<&Vehicle>| match w {
                            Some(w) => {
                                let p = w.pose();
                                format!(
                                    "({:5.2},{:5.2}) d({:+.0},{:+.0}) c {:5.2} v {:.2} gr {} {:?}/{} en {:?} ex {:?}",
                                    p.0 .0,
                                    p.0 .1,
                                    p.1 .0,
                                    p.1 .1,
                                    w.travelled,
                                    w.vel,
                                    w.jn.granted as u8,
                                    w.jn.deny,
                                    w.jn.why,
                                    w.jn.pass.as_ref().map(|p| (p.enter * 100.0).round() / 100.0),
                                    w.jn.pass.as_ref().map(|p| (p.exit * 100.0).round() / 100.0)
                                )
                            }
                            None => "-".into(),
                        };
                        let wa = h.iter().find(|w| key(w) == ki);
                        let wb = h.iter().find(|w| key(w) == kj);
                        let shared = match (wa.and_then(|w| w.jn.pass.as_ref().map(|p| (w, p))), wb.and_then(|w| w.jn.pass.as_ref().map(|p| (w, p)))) {
                            (Some((va, pa)), Some((vb, pb))) => pa
                                .cells
                                .iter()
                                .filter(|c| c.2 >= va.travelled - 0.01 && pb.cells.iter().any(|d| d.0 == c.0 && d.2 >= vb.travelled - 0.01))
                                .count(),
                            _ => 0,
                        };
                        println!("  A {} | B {}   [live shared cells {}]", f(wa), f(wb), shared);
                    }
                    return;
                }
            }
        }
    }
}

/// The first waiting ring the detector finds, and who is in it.
#[test]
#[ignore]
fn ring_watch() {
    let seed: u64 = std::env::var("SEED").ok().and_then(|v| v.parse().ok()).unwrap_or(7);
    let mut s = town(seed, 22.0);
    for (day, hour) in [(22u32, 8.0), (22, 12.5), (22, 17.5), (22, 22.5), (23, 8.0), (23, 12.5), (23, 17.5), (23, 22.5)] {
        s.run_to(day as f64 * 86400.0 + hour * 3600.0);
        for step in 0..1200 {
            tick(&mut s);
            if s.traffic.rings > 0 {
                println!("ring at hour {hour} step {step}: {} rings so far, members {:?}", s.traffic.rings, s.traffic.last_ring);
                let plan_n = s.traffic.vehicles.len();
                for &k in &s.traffic.last_ring {
                    if k < plan_n {
                        let v = &s.traffic.vehicles[k];
                        let p = v.pose();
                        println!(
                            "   #{k} {:?} at ({:.2},{:.2}) dir {:?} v {:.2} held {:.0} why {} deny {:?} blocker {} leader {} c {:.2} pass {:?} next {:?}",
                            v.kind, p.0 .0, p.0 .1, p.1, v.vel, v.held, v.jn.why, v.jn.deny, v.jn.blocker as i32, v.jn.leader as i32, v.travelled,
                            v.jn.pass.as_ref().map(|q| (q.enter, q.exit, q.tiles.iter().map(|t| t.0).collect::<Vec<_>>())),
                            v.jn.next.as_ref().map(|q| (q.enter, q.exit, q.tiles.iter().map(|t| t.0).collect::<Vec<_>>()))
                        );
                    }
                }
                return;
            }
        }
    }
    println!("no ring");
}

/// Does any vehicle ever get a route with a diagonal step?
#[test]
#[ignore]
fn diag_routes() {
    let seed: u64 = std::env::var("SEED").ok().and_then(|v| v.parse().ok()).unwrap_or(11);
    let mut s = town(seed, 22.0);
    s.run_to(22.0 * 86400.0 + 12.5 * 3600.0);
    let mut seen = std::collections::BTreeSet::new();
    for step in 0..3000 {
        tick(&mut s);
        for v in &s.traffic.vehicles {
            let bad = v.route.windows(2).any(|w| w[0].0 != w[1].0 && w[0].1 != w[1].1);
            if bad && seen.insert((v.started.to_bits(), v.from, v.to)) {
                println!("step {step}: diagonal route {:?} slot {} scene {} rerouted {} leaving {} len {}: {:?}", v.kind, v.slot.is_some(), v.scene, v.rerouted, v.jn.leaving, v.route.len(), v.route.windows(2).filter(|w| w[0].0 != w[1].0 && w[0].1 != w[1].1).collect::<Vec<_>>());
            }
        }
    }
    println!("done, {} diagonal routes", seen.len());
}

/// The desktop-size world: how many vehicles run, and where they stand.
#[test]
#[ignore]
fn desktop_world() {
    let vp = map::world_for_viewport(7040, 1440);
    let focus = map::screen_to_tile(&vp, 3520.0, 720.0);
    let mut s = crate::Sim::with_focus_in(7, crate::Pace::Month, vp.w, vp.h, focus, Some(map::Biome::Temperate));
    // B256: an ordinary town's test (see `theme_tests::pin`).
    crate::theme_tests::pin(&mut s);
    s.run_to(30.36 * 86400.0);
    s.plan_rail();
    let lanes = s.lane_tiles().len();
    println!("lanes {lanes} want-cap {} portals {:?}", lanes / 5, s.traffic.portals);
    {
        let lt = s.lane_tiles();
        let (w, h) = (s.map.w, s.map.h);
        let d = |t: &(i32, i32)| t.0.min(t.1).min(w - 1 - t.0).min(h - 1 - t.1);
        let dmin = lt.iter().map(d).min().unwrap_or(0);
        let near: Vec<_> = lt.iter().filter(|t| d(t) <= dmin + 3).collect();
        println!("map {w}x{h}, dmin {dmin}, near-edge lane tiles {}, of which not a junction {}", near.len(), near.iter().filter(|t| s.lane_count(***t) <= 2).count());
        let homes = s.lots.iter().filter(|l| l.finished()).count();
        println!("finished lots {homes}, lots {}", s.lots.len());
        // can any two far lane tiles be routed?
        let a = lt[0];
        let mut ok = 0;
        for k in 0..20 {
            let b = lt[(k * lt.len()) / 20];
            if crate::grid::route_lanes(&s.map, a, b, 1, &Default::default()).is_some() {
                ok += 1;
            }
        }
        println!("routes from the first lane tile {:?} to 20 others: {ok} found", a);
        // The pieces of the street network.
        let set: std::collections::HashSet<(i32, i32)> = lt.iter().copied().collect();
        let mut seen: std::collections::HashSet<(i32, i32)> = Default::default();
        let mut sizes: Vec<usize> = Vec::new();
        for &t0 in &lt {
            if seen.contains(&t0) {
                continue;
            }
            let mut n = 0;
            let mut q = vec![t0];
            seen.insert(t0);
            while let Some(c) = q.pop() {
                n += 1;
                for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                    let p = (c.0 + dx, c.1 + dy);
                    if set.contains(&p) && seen.insert(p) {
                        q.push(p);
                    }
                }
            }
            sizes.push(n);
        }
        sizes.sort_by(|a, b| b.cmp(a));
        println!("street pieces (tiles): {:?}", &sizes[..sizes.len().min(12)]);
        println!("highway {} planned {}", s.cars.highway.len(), s.cars.planned_highway);
    }
    for t in 0..6 {
        for _ in 0..3000 {
            tick(&mut s);
        }
        let v = &s.traffic.vehicles;
        let standing = v.iter().filter(|x| x.held > 6.0).count();
        let moving = v.iter().filter(|x| x.vel > 0.1).count();
        println!(
            "after {} s: {} vehicles, {} moving, {} standing >6 s; spawned {} skipped {:?} no_route {} why {:?} rerouted {} forced {} rings {} sent {}",
            (t + 1) * 300,
            v.len(),
            moving,
            standing,
            s.traffic.spawned,
            s.traffic.skipped,
            s.traffic.no_route,
            s.traffic.why,
            s.traffic.rerouted,
            s.traffic.forced,
            s.traffic.rings,
            s.traffic.sent_away
        );
    }
    // What a step costs here.
    let mut us: Vec<f64> = Vec::new();
    for _ in 0..2000 {
        s.time += 0.1;
        s.transport_step(0.1);
        let t0 = std::time::Instant::now();
        s.traffic_step(0.1);
        us.push(t0.elapsed().as_secs_f64() * 1e6);
    }
    println!("profile (s over the whole run incl. warm-up): follow {:.2}, junction {:.2}, collision/stuck {:.2}, people refresh {:.2}, avoid_plan total {:.2}, traffic_step total {:.2}", s.traffic.prof[0], s.traffic.prof[1], s.traffic.prof[2], s.traffic.prof[3], s.traffic.prof[4], s.traffic.prof[5]);
    println!("follow_plan set-up {:.2} s", s.traffic.pre);
    us.sort_by(|a, b| a.partial_cmp(b).unwrap());
    println!(
        "desktop world traffic_step: {} vehicles, mean {:.0} us, median {:.0} us, p99 {:.0} us, max {:.0} us",
        s.traffic.vehicles.len(),
        us.iter().sum::<f64>() / us.len() as f64,
        us[us.len() / 2],
        us[us.len() * 99 / 100],
        us[us.len() - 1]
    );
}
