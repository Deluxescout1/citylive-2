//! B94b: diagnostics and tests for the junction reservations.

use crate::traffic::Vehicle;
use crate::{Pace, Sim};

/// One 0.1 s tick of the world as the wallpaper steps it: the trains and
/// barriers as well as the traffic.
pub(crate) fn tick(s: &mut Sim) {
    s.time += 0.1;
    s.transport_step(0.1);
    s.traffic_step(0.1);
}

pub(crate) fn town(seed: u64, days: f64) -> Sim {
    // `BIG=1` builds the desktop-size world (7040x1440) instead.
    if std::env::var("BIG").is_ok() {
        let vp = map::world_for_viewport(7040, 1440);
        let focus = map::screen_to_tile(&vp, 3520.0, 720.0);
        let mut s = Sim::with_focus_in(seed, Pace::Month, vp.w, vp.h, focus, Some(map::Biome::Temperate));
        // B256: an ordinary town's test (see `theme_tests::pin`).
        crate::theme_tests::pin(&mut s);
        s.run_to(days * 86400.0);
        s.plan_rail();
        return s;
    }
    let vp = map::world_for_viewport(2347, 480);
    let mut s = Sim::with_focus_in(
        seed,
        Pace::Month,
        vp.w,
        vp.h,
        (vp.w as f32 * 0.5, vp.h as f32 * 0.5),
        Some(map::Biome::Temperate),
    );
    // B256: an ordinary town's test (see `theme_tests::pin`).
    crate::theme_tests::pin(&mut s);
    s.run_to(days * 86400.0);
    s
}

/// Print the first overlapping pair the checker finds, with each one's
/// booking, the step before and the step of.
#[test]
#[ignore]
fn first_overlap() {
    let seeds: Vec<u64> = std::env::var("SEEDS")
        .ok()
        .map(|v| v.split(',').filter_map(|x| x.parse().ok()).collect())
        .unwrap_or(vec![7, 11, 3]);
    let want: usize = std::env::var("SHOW").ok().and_then(|v| v.parse().ok()).unwrap_or(2);
    let mut shown = 0;
    for seed in seeds {
        let mut s = town(seed, 22.0);
        for hour in [8.0, 12.5, 17.5, 22.5] {
            s.run_to(22.0 * 86400.0 + hour * 3600.0);
            for step in 0..1200 {
                let before: Vec<Vehicle> = s.traffic.vehicles.clone();
                tick(&mut s);
                let vs = &s.traffic.vehicles;
                for i in 0..vs.len() {
                    for j in (i + 1)..vs.len() {
                        if vs[i].wreck && vs[j].wreck {
                            continue;
                        }
                        let (a, b) = (vs[i].footprint(), vs[j].footprint());
                        if !a.overlaps(&b) {
                            continue;
                        }
                        let depth = (a.x1.min(b.x1) - a.x0.max(b.x0)).min(a.y1.min(b.y1) - a.y0.max(b.y0));
                        if depth < 0.06 {
                            continue;
                        }
                        if shown >= want {
                            return;
                        }
                        shown += 1;
                        println!("=== seed {seed} hour {hour} step {step} depth {depth:.2}");
                        for (k, v) in [(i, &vs[i]), (j, &vs[j])] {
                            let key = |w: &Vehicle| (w.started.to_bits(), w.from, w.to);
                            let pv = before.iter().find(|w| key(w) == key(v));
                            println!(
                                "  #{k} {:?} vel {:.2} trav {:.2} pose {:?} box {:?} ignore {} wreck {} slot {} held {:.1}",
                                v.kind,
                                v.vel,
                                v.travelled,
                                v.pose(),
                                v.footprint(),
                                v.ignore,
                                v.wreck,
                                v.slot.is_some(),
                                v.held
                            );
                            if let Some(p) = &v.jn.pass {
                                println!(
                                    "     pass enter {:.2} exit {:.2} cells {} tiles {:?} granted {} deny {:?} blocker {} stamp {:.1}",
                                    p.enter,
                                    p.exit,
                                    p.cells.len(),
                                    p.tiles.iter().map(|t| t.0).collect::<Vec<_>>(),
                                    v.jn.granted,
                                    v.jn.deny,
                                    v.jn.blocker as i32,
                                    v.jn.stamp
                                );
                            } else {
                                println!("     no pass");
                            }
                            if let Some(pv) = pv {
                                println!(
                                    "     before: vel {:.2} trav {:.2} box {:?} granted {} deny {:?} pass {:?}",
                                    pv.vel,
                                    pv.travelled,
                                    pv.footprint(),
                                    pv.jn.granted,
                                    pv.jn.deny,
                                    pv.jn.pass.as_ref().map(|p| (p.enter, p.exit))
                                );
                            } else {
                                println!("     (new this step)");
                            }
                            let (px, py) = (v.pose().0 .0, v.pose().0 .1);
                            println!(
                                "     route near: {:?}",
                                v.route
                                    .iter()
                                    .filter(|t| (t.0 as f32 + 0.5 - px).abs() < 4.0 && (t.1 as f32 + 0.5 - py).abs() < 4.0)
                                    .collect::<Vec<_>>()
                            );
                        }
                    }
                }
            }
        }
    }
}

/// The step at which two vehicles both hold the same ground.
#[test]
#[ignore]
fn grant_conflict() {
    let seed: u64 = std::env::var("SEED").ok().and_then(|v| v.parse().ok()).unwrap_or(7);
    let mut s = town(seed, 22.0);
    let hour: f64 = std::env::var("HOUR").ok().and_then(|v| v.parse().ok()).unwrap_or(8.0);
    s.run_to(22.0 * 86400.0 + hour * 3600.0);
    let mut hist: Vec<Vec<Vehicle>> = Vec::new();
    for step in 0..1500 {
        tick(&mut s);
        hist.push(s.traffic.vehicles.clone());
        if hist.len() > 40 {
            hist.remove(0);
        }
        let vs = &s.traffic.vehicles;
        for i in 0..vs.len() {
            for j in (i + 1)..vs.len() {
                let (Some(pi), Some(pj)) = (&vs[i].jn.pass, &vs[j].jn.pass) else { continue };
                let (ci, cj) = (vs[i].travelled, vs[j].travelled);
                if ci < pi.enter || cj < pj.enter {
                    continue;
                }
                let live_i: Vec<_> = pi.cells.iter().filter(|c| c.2 >= ci - 0.01).collect();
                let shared: Vec<_> = pj.cells.iter().filter(|c| c.2 >= cj - 0.01 && live_i.iter().any(|d| d.0 == c.0)).collect();
                if !shared.is_empty() {
                    println!("step {step}: #{i} {:?} (c {ci:.2}, enter {:.2}) and #{j} {:?} (c {cj:.2}, enter {:.2}) both hold {} cells, e.g. {:?}", vs[i].kind, pi.enter, vs[j].kind, pj.enter, shared.len(), shared[0]);
                    let key = |w: &Vehicle| (w.started.to_bits(), w.from, w.to);
                    let (ki, kj) = (key(&vs[i]), key(&vs[j]));
                    for h in &hist {
                        let a = h.iter().find(|w| key(w) == ki);
                        let b = h.iter().find(|w| key(w) == kj);
                        let f = |w: Option<&Vehicle>| match w {
                            Some(w) => format!("c {:.2} vel {:.2} gr {} {:?} enter {:?} exit {:?} stamp {:.1} blk {}", w.travelled, w.vel, w.jn.granted, w.jn.deny, w.jn.pass.as_ref().map(|p| p.enter), w.jn.pass.as_ref().map(|p| p.exit), w.jn.stamp, w.jn.blocker as i32),
                            None => "-".into(),
                        };
                        println!("   A {} | B {}", f(a), f(b));
                    }
                    return;
                }
            }
        }
    }
    println!("none");
}

/// How close the street network comes to the edge of the map.
#[test]
#[ignore]
fn edge_survey() {
    for (w, h) in [(2347i32, 480i32), (7040, 1440)] {
        let vp = map::world_for_viewport(w, h);
        let mut s = Sim::with_focus_in(7, Pace::Month, vp.w, vp.h, (vp.w as f32 * 0.5, vp.h as f32 * 0.5), Some(map::Biome::Temperate));
        // B256: an ordinary town's test (see `theme_tests::pin`).
        crate::theme_tests::pin(&mut s);
        s.run_to(22.0 * 86400.0);
        let (mw, mh) = (s.map.w, s.map.h);
        let lanes = s.lane_tiles();
        let mut best = 99;
        let mut near = [0usize; 6];
        for &(x, y) in &lanes {
            let d = x.min(y).min(mw - 1 - x).min(mh - 1 - y);
            best = best.min(d);
            for k in 0..6 {
                if d <= k as i32 {
                    near[k] += 1;
                }
            }
        }
        println!("viewport {w}x{h}: map {mw}x{mh}, {} lane tiles, nearest to an edge {best}, within 0..5 tiles {:?}, highway {}", lanes.len(), near, s.cars.highway.len());
    }
}

/// What the stopped vehicles are waiting for, a few minutes into the morning rush.
#[test]
#[ignore]
fn freeze_survey() {
    let seed: u64 = std::env::var("SEED").ok().and_then(|v| v.parse().ok()).unwrap_or(7);
    let secs: usize = std::env::var("SECS").ok().and_then(|v| v.parse().ok()).unwrap_or(300);
    let mut s = town(seed, 22.0);
    s.run_to(22.0 * 86400.0 + 8.0 * 3600.0);
    for _ in 0..secs * 10 {
        tick(&mut s);
    }
    let shut = s.shut_crossings();
    let plan = s.avoid_plan_with(&shut);
    let vs = &s.traffic.vehicles;
    let mut by: std::collections::BTreeMap<String, usize> = Default::default();
    let mut stopped = 0;
    for (i, v) in vs.iter().enumerate() {
        if v.vel < 0.05 {
            stopped += 1;
            let key = format!("{:?}/{:?}", plan[i].hit, v.jn.deny);
            *by.entry(key).or_default() += 1;
        }
    }
    println!("vehicles {} stopped {stopped}; reasons {:?}", vs.len(), by);
    // Who waits for whom: find the rings.
    let next: Vec<Option<usize>> = (0..vs.len())
        .map(|i| {
            let b = plan[i].by as usize;
            if vs[i].vel < 0.05 && b < vs.len() && matches!(plan[i].hit, crate::avoid::Hit::Vehicle | crate::avoid::Hit::Junction | crate::avoid::Hit::Wreck) {
                Some(b)
            } else {
                None
            }
        })
        .collect();
    let mut shown_cycles = 0;
    let mut in_cycle = vec![false; vs.len()];
    for start in 0..vs.len() {
        let mut path = vec![start];
        let mut cur = start;
        while let Some(nx) = next[cur] {
            if let Some(p) = path.iter().position(|&x| x == nx) {
                let cyc: Vec<usize> = path[p..].to_vec();
                if !cyc.iter().any(|&c| in_cycle[c]) {
                    for &c in &cyc {
                        in_cycle[c] = true;
                    }
                    shown_cycles += 1;
                    if shown_cycles <= 3 {
                        println!("RING of {}:", cyc.len());
                        for &c in &cyc {
                            let v = &vs[c];
                            let pz = v.pose();
                            println!("   #{c} {:?} at ({:.2},{:.2}) dir {:?} hit {:?} jn {:?} by {} held {:.0} c {:.2} pass {:?} next {:?}", v.kind, pz.0 .0, pz.0 .1, pz.1, plan[c].hit, v.jn.deny, plan[c].by, v.held, v.travelled,
                                v.jn.pass.as_ref().map(|p| (p.enter, p.exit, p.tiles.iter().map(|t| t.0).collect::<Vec<_>>(), p.cells.iter().map(|c| c.0).collect::<Vec<_>>())),
                                v.jn.next.as_ref().map(|p| (p.enter, p.exit, p.tiles.iter().map(|t| t.0).collect::<Vec<_>>())));
                        }
                    }
                }
                break;
            }
            path.push(nx);
            cur = nx;
            if path.len() > 200 {
                break;
            }
        }
    }
    println!("rings {shown_cycles}, vehicles in rings {}", in_cycle.iter().filter(|&&b| b).count());
    // The root of each chain.
    let mut roots: std::collections::BTreeMap<String, usize> = Default::default();
    let mut shown_roots = 0;
    for start in 0..vs.len() {
        if vs[start].vel >= 0.05 {
            continue;
        }
        let mut cur = start;
        let mut hops = 0;
        while let Some(nx) = next[cur] {
            cur = nx;
            hops += 1;
            if hops > 100 {
                break;
            }
        }
        let v = &vs[cur];
        let key = format!("{:?}/{:?} vel<.05 {}", plan[cur].hit, v.jn.deny, v.vel < 0.05);
        *roots.entry(key).or_default() += 1;
        if v.vel < 0.05 && shown_roots < 8 && start == cur {
            shown_roots += 1;
            let pz = v.pose();
            println!("ROOT #{cur} {:?} at ({:.2},{:.2}) dir {:?} hit {:?} jn {:?} blocker {} held {:.0} pass {:?}", v.kind, pz.0 .0, pz.0 .1, pz.1, plan[cur].hit, v.jn.deny, v.jn.blocker as i32, v.held, v.jn.pass.as_ref().map(|p| (p.enter, p.exit, p.tiles.iter().map(|t| t.0).collect::<Vec<_>>())));
        }
    }
    println!("roots {:?}", roots);
    if let (Ok(x), Ok(y)) = (std::env::var("AX").map(|v| v.parse::<f32>().unwrap_or(0.0)), std::env::var("AY").map(|v| v.parse::<f32>().unwrap_or(0.0))) {
        for (i, v) in vs.iter().enumerate() {
            let p = v.pose();
            if (p.0 .0 - x).abs() < 4.0 && (p.0 .1 - y).abs() < 4.0 {
                println!("NEAR #{i} {:?} at ({:.2},{:.2}) dir {:?} vel {:.2} held {:.0} hit {:?} by {} jn {:?} blk {} c {:.2} pass {:?} next {:?} route-nodes-near {:?}", v.kind, p.0 .0, p.0 .1, p.1, v.vel, v.held, plan[i].hit, plan[i].by as i32, v.jn.deny, v.jn.blocker as i32, v.travelled,
                    v.jn.pass.as_ref().map(|q| (q.enter, q.exit, q.tiles.iter().map(|t| t.0).collect::<Vec<_>>())),
                    v.jn.next.as_ref().map(|q| (q.enter, q.exit, q.tiles.iter().map(|t| t.0).collect::<Vec<_>>())),
                    v.route.iter().filter(|t| (t.0 as f32 - x).abs() < 6.0 && (t.1 as f32 - y).abs() < 6.0).collect::<Vec<_>>());
            }
        }
    }
    println!("crossings in use {:?}; shut {:?}; light phase {:.2}; lights {}", s.traffic.crossings, s.shut_crossings(), Sim::light_phase(s.time), s.streetworks.lights.len());
    for (i, v) in s.traffic.vehicles.iter().enumerate() {
        if v.jn.deny == crate::junction::Deny::Gate && v.vel < 0.05 && v.held > 40.0 {
            if let Some(p) = &v.jn.pass {
                let lt: Vec<_> = p.tiles.iter().filter(|t| s.streetworks.lights.contains(&t.0)).map(|t| t.0).collect();
                let sh: Vec<_> = (0..40).map(|k| v.tile_at(p.enter.max(0.0) + k as f32 * 0.25)).filter(|t| s.shut_crossings().contains(t)).collect();
                println!("  gate #{i} held {:.0}: lights on tiles {:?}, shut tiles on path {:?}", v.held, lt, sh);
            }
        }
    }
    let mut figs: Vec<crate::people::Figure> = Vec::new();
    s.people_view_into(&mut figs);
    for (i, v) in s.traffic.vehicles.iter().enumerate() {
        if plan[i].hit == crate::avoid::Hit::Person && v.vel < 0.05 {
            let p = v.pose().0;
            for f in figs.iter().filter(|f| (f.x - p.0).abs() < 2.5 && (f.y - p.1).abs() < 2.5) {
                println!("  car #{i} at ({:.2},{:.2}) dir {:?}: figure ({:.2},{:.2}) pose {:?} dir {} on_carriageway {}", p.0, p.1, v.pose().1, f.x, f.y, f.pose, f.dir, crate::sidewalks::on_carriageway(&s.map, f.x, f.y));
            }
        }
    }
    for (i, v) in vs.iter().enumerate().filter(|(_, v)| v.held > 20.0).take(14) {
        let p = v.pose();
        let b = plan[i].by as usize;
        println!(
            "#{i} {:?} at ({:.2},{:.2}) dir {:?} held {:.0} hit {:?} jn {:?} blocker {} by {} pass {:?} next {:?} c {:.2}",
            v.kind, p.0 .0, p.0 .1, p.1, v.held, plan[i].hit, v.jn.deny, v.jn.blocker as i32, if b < vs.len() { b as i32 } else { -1 },
            v.jn.pass.as_ref().map(|p| (p.enter, p.exit, p.tiles.iter().map(|t| t.0).collect::<Vec<_>>())),
            v.jn.next.as_ref().map(|p| (p.enter, p.exit)), v.travelled
        );
    }
}

/// Follow one vehicle from its spawn to its end and say where it stood and why.
#[test]
#[ignore]
fn trace_one() {
    let seed: u64 = std::env::var("SEED").ok().and_then(|v| v.parse().ok()).unwrap_or(7);
    let skip: usize = std::env::var("SKIP").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
    let mut s = town(seed, 22.0);
    s.run_to(22.0 * 86400.0 + 8.0 * 3600.0);
    for _ in 0..3000 {
        tick(&mut s);
    }
    // The next vehicle to appear.
    let known: Vec<u64> = s.traffic.vehicles.iter().map(|v| v.started.to_bits()).collect();
    let mut who: Option<(u64, (i32, i32), (i32, i32))> = None;
    let mut seen = 0;
    let mut stood = [0.0f64; 7];
    let mut t0 = 0.0;
    let verbose = std::env::var("VERBOSE").is_ok();
    for _ in 0..20000 {
        tick(&mut s);
        if who.is_none() {
            if let Some(v) = s.traffic.vehicles.iter().find(|v| !known.contains(&v.started.to_bits()) && v.slot.is_none() && !v.scene) {
                if seen == skip {
                    who = Some((v.started.to_bits(), v.from, v.to));
                    t0 = s.time;
                    println!("tracing {:?} from {:?} to {:?}, route {:?}", v.kind, v.from, v.to, v.route);
                }
                seen += 1;
            }
        }
        if let Some((st, f, t)) = who {
            let Some(v) = s.traffic.vehicles.iter().find(|v| v.started.to_bits() == st && v.from == f && v.to == t) else {
                println!("done after {:.0} s; stood by cause [none, vehicle, wreck, person, junction, light, barrier] {:?}", s.time - t0, stood.map(|x| x.round()));
                return;
            };
            if v.vel < 0.05 {
                stood[(v.jn.why as usize).min(6)] += 0.1;
            }
            if verbose && (s.time * 10.0) as i64 % 20 == 0 {
                let p = v.pose();
                println!("t {:6.1} c {:6.2} at ({:5.1},{:5.1}) vel {:.2} held {:4.1} why {} deny {:?} blocker {}", s.time - 22.0 * 86400.0, v.travelled, p.0 .0, p.0 .1, v.vel, v.held, v.jn.why, v.jn.deny, v.jn.blocker as i32);
            }
        }
    }
}

/// How many vehicles get through the busiest junction tile in a quarter of an hour.
#[test]
#[ignore]
fn hub_flow() {
    let seed: u64 = std::env::var("SEED").ok().and_then(|v| v.parse().ok()).unwrap_or(7);
    let mut s = town(seed, 22.0);
    s.run_to(22.0 * 86400.0 + 8.0 * 3600.0);
    for _ in 0..3000 {
        tick(&mut s);
    }
    let mut counts: std::collections::HashMap<(i32, i32), u32> = Default::default();
    let mut last: std::collections::HashMap<(u64, (i32, i32), (i32, i32)), (i32, i32)> = Default::default();
    let mut stood = 0u64;
    let mut total = 0u64;
    for _ in 0..9000 {
        tick(&mut s);
        for v in &s.traffic.vehicles {
            let k = (v.started.to_bits(), v.from, v.to);
            let t = v.tile();
            if last.insert(k, t) != Some(t) {
                *counts.entry(t).or_default() += 1;
            }
            total += 1;
            if v.vel < 0.05 {
                stood += 1;
            }
        }
    }
    let mut c: Vec<_> = counts.into_iter().collect();
    c.sort_by_key(|x| std::cmp::Reverse(x.1));
    println!("tile entries in 900 s (top 6): {:?}; vehicles {}; stood {:.0} %; spawned {}", &c[..6.min(c.len())], s.traffic.vehicles.len(), 100.0 * stood as f64 / total.max(1) as f64, s.traffic.spawned);
}

/// What is happening round the hub, twice a second.
#[test]
#[ignore]
fn hub_watch() {
    let seed: u64 = std::env::var("SEED").ok().and_then(|v| v.parse().ok()).unwrap_or(7);
    let (hx, hy): (f32, f32) = (std::env::var("HX").ok().and_then(|v| v.parse().ok()).unwrap_or(30.5), std::env::var("HY").ok().and_then(|v| v.parse().ok()).unwrap_or(17.5));
    let mut s = town(seed, 22.0);
    s.run_to(22.0 * 86400.0 + 8.0 * 3600.0);
    for _ in 0..4000 {
        tick(&mut s);
    }
    for step in 0..400 {
        tick(&mut s);
        if step % 5 != 0 {
            continue;
        }
        println!("--- t {:.1} phase {:.2}", s.time - 22.0 * 86400.0, Sim::light_phase(s.time));
        for (i, v) in s.traffic.vehicles.iter().enumerate() {
            let p = v.pose();
            if (p.0 .0 - hx).abs() < 3.2 && (p.0 .1 - hy).abs() < 3.2 {
                println!("  #{i} {:?} ({:.2},{:.2}) d({:+.0},{:+.0}) v {:.2} why {} deny {:?} blk {} gr {} c {:.2} enter {:?}", v.kind, p.0 .0, p.0 .1, p.1 .0, p.1 .1, v.vel, v.jn.why, v.jn.deny, v.jn.blocker as i32, v.jn.granted, v.travelled, v.jn.pass.as_ref().map(|q| q.enter));
            }
        }
    }
}
