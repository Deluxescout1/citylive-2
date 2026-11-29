//! B150: the incident lifecycle and the traffic that gives way to a siren.

use crate::emergency::{Casualties, IncidentKind, IncidentState, ItemKind};
use crate::{LotKind, Pace, Sim};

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
    // B256: an ordinary town's test (see `theme_tests::pin`).
    crate::theme_tests::pin(&mut s);
    s.run_to(days * 86400.0);
    s
}

fn step(s: &mut Sim) {
    s.time += 0.1;
    s.traffic_step(0.1);
}

/// What one step can see go wrong between a siren and the traffic giving way:
/// a footprint overlap with a vehicle that is pulling over or holding, or a
/// crash that involves one.
#[derive(Default, Debug)]
struct Watch {
    overlaps: u32,
    yield_crashes: u32,
    giving: u64,
    examples: Vec<String>,
    /// The deepest overlap, tiles (the narrower of the two axes).
    depth: f32,
}

fn watch(s: &Sim, w: &mut Watch) {
    let vs = &s.traffic.vehicles;
    for (i, a) in vs.iter().enumerate() {
        if a.em.give > 0.0 {
            w.giving += 1;
        }
        if !a.siren_on() {
            continue;
        }
        let fa = a.footprint();
        for (j, b) in vs.iter().enumerate() {
            if i != j && b.em.give > 0.0 && fa.overlaps(&b.footprint()) {
                w.overlaps += 1;
                let fb = b.footprint();
                let d = (fa.x1.min(fb.x1) - fa.x0.max(fb.x0)).min(fa.y1.min(fb.y1) - fa.y0.max(fb.y0));
                w.depth = w.depth.max(d);
                if w.examples.is_empty() {
                    println!("FIRST OVERLAP: other em {:?} trav {:.2}/{:.2} person {:?} slot {} held {:.1} why {} | siren em {:?} held {:.1} why {}", b.em, b.travelled, crate::avoid::route_len(b), b.person, b.slot.is_some(), b.held, b.jn.why, a.em, a.held, a.jn.why);
                }
                if w.examples.len() < 12 {
                    let (pa, da, ta) = a.pose_ex(a.travelled);
                    let (pb, db, tb) = b.pose_ex(b.travelled);
                    w.examples.push(format!(
                        "siren ({:.2},{:.2}) {:?} turn {} centre {:.2} vel {:.2} | {:?} ({:.2},{:.2}) {:?} turn {} kerb {:.2} mode {} vel {:.2} off {:.3} junction {}",
                        pa.0, pa.1, da, ta, a.em.centre, a.vel, b.kind, pb.0, pb.1, db, tb, b.em.kerb, b.em.mode, b.vel, b.lane_off_now(), s.lane_count(b.tile()) > 2
                    ));
                }
            }
        }
    }
    w.yield_crashes += vs.iter().filter(|v| v.wreck && v.em.yielded).count() as u32;
}

/// Lots for the call-outs: lived-in buildings, the furthest from the base
/// first (a run across town, through the busy middle).
fn targets(s: &Sim, base: (i32, i32), n: usize) -> Vec<(i32, i32)> {
    let mut lots: Vec<(i32, (i32, i32))> = s
        .lots
        .iter()
        .filter(|l| l.finished() && !matches!(l.kind, LotKind::Park | LotKind::Cemetery))
        .map(|l| {
            let c = (l.x + l.w / 2, l.y + l.h / 2);
            ((c.0 - base.0).abs() + (c.1 - base.1).abs(), c)
        })
        // (as the game picks them: no call is sent where no street reaches)
        .filter(|&(_, c)| s.nearest_lane(c).is_some())
        .collect();
    lots.sort_by_key(|&(d, c)| (-d, c.0, c.1));
    lots.into_iter().step_by(5).take(n).map(|(_, c)| c).collect()
}

/// Every incident walks all eight states in order, ends `Closed`, and leaves
/// nothing on the road: no unit without an incident, no unit still out.
#[test]
fn incidents_cycle_every_state_to_closed() {
    let mut s = town(7, 22.0);
    s.set_clock_hour(11.0);
    for _ in 0..300 {
        step(&mut s);
    }
    let base = s.unit_base(1);
    let ts = targets(&s, base, 4);
    assert!(ts.len() >= 3, "a grown town has buildings to call out to");
    s.spawn_callout(IncidentKind::Medical, ts[0]).expect("medical call");
    s.spawn_callout(IncidentKind::Police, ts[1]).expect("police call");
    // A crash in the street, and a fire (the engines and a police car).
    let f = s.founding;
    assert!(s.stage_traffic_crash(f), "a street to crash in");
    let door = crate::people::door_tile(s.lots.iter().find(|l| l.finished() && l.kind == LotKind::House).unwrap());
    assert!(s.spawn_fire_engines(door), "engines sent");
    let mut w = Watch::default();
    let mut kinds_seen = std::collections::BTreeSet::new();
    let mut max_open = 0;
    for k in 0..24000 {
        step(&mut s);
        watch(&s, &mut w);
        if std::env::var("B150_TRACE").is_ok() && k % 600 == 299 && k < 9000 {
            println!("-- k {k}");
            dump(&s);
            for e in s.traffic.vehicles.iter().filter(|v| v.em.unit != 0 && v.held > 30.0) {
                let p = e.pose().0;
                println!("  UNIT {} {:?} st {} pos ({:.2},{:.2}) dir {:?} why {} deny {:?} blk {} ldr {} held {:.0} trav {:.1}/{:.1} siren {} scene {} parked {} centre {:.2} kerb {:.2}", e.em.unit, e.kind, e.style, p.0, p.1, e.pose().1, e.jn.why, e.jn.deny, e.jn.blocker, e.jn.leader, e.held, e.travelled, crate::avoid::route_len(e), e.siren_on(), e.scene, e.em.parked, e.em.centre, e.em.kerb);
                for (j, w) in s.traffic.vehicles.iter().enumerate() {
                    let q = w.pose().0;
                    if (q.0 - p.0).abs() < 1.5 && (q.1 - p.1).abs() < 1.5 && w.em.unit != e.em.unit {
                        println!("     #{j} {:?} pos ({:.2},{:.2}) dir {:?} vel {:.2} why {} held {:.0} wreck {} scene {} unit {} kerb {:.2} give {:.1}", w.kind, q.0, q.1, w.pose().1, w.vel, w.jn.why, w.held, w.wreck, w.scene, w.em.unit, w.em.kerb, w.em.give);
                    }
                }
            }
        }
        for i in s.incidents() {
            kinds_seen.insert(i.kind.name());
        }
        max_open = max_open.max(s.incidents().len());
        if k > 600 && s.incidents().is_empty() {
            break;
        }
    }
    let em = &s.traffic.em;
    println!(
        "opened {} closed {} orphans {} stragglers {} yields {} max open {} kinds {:?} watch {:?}",
        em.opened, em.closed_n, em.orphans, em.stragglers, em.yields, max_open, kinds_seen, w
    );
    for i in &em.closed {
        let t: Vec<String> = i.times.iter().map(|t| format!("{:.0}", t - i.t0)).collect();
        println!("  #{} {} units {} times {:?}", i.id, i.kind.name(), i.units.len(), t);
    }
    assert!(em.opened >= 4, "four incidents opened");
    assert!(em.open.is_empty(), "incidents left open: {:?}", em.open.iter().map(|i| (i.kind, i.state)).collect::<Vec<_>>());
    assert_eq!(em.closed_n, em.opened, "every incident closed");
    for i in &em.closed {
        assert_eq!(i.state, IncidentState::Closed);
        assert_eq!(i.seen, 0xFF, "#{} {} skipped a state", i.id, i.kind.name());
        for k in 1..8 {
            assert!(i.times[k] >= i.times[k - 1], "#{} states out of order", i.id);
        }
        assert!(!i.units.is_empty(), "#{} {} had no units", i.id, i.kind.name());
        assert!(i.units.iter().all(|u| u.arrived.is_some()), "#{} {}: a unit never arrived", i.id, i.kind.name());
    }
    assert_eq!(em.orphans, 0, "units left with no incident");
    assert_eq!(em.stragglers, 0, "units that never got home");
    assert!(s.traffic.vehicles.iter().all(|v| v.em.unit == 0), "a unit is still on the road");
    assert!(s.traffic.pending.iter().all(|v| v.em.unit == 0), "a unit is still waiting to enter");
    assert!(s.traffic.vehicles.iter().all(|v| !v.scene), "a vehicle still stands on a scene");
    assert_eq!(w.overlaps, 0, "a siren drove into a vehicle giving way");
    assert_eq!(w.yield_crashes, 0, "a vehicle giving way was in a crash");
}

/// Runs a list of call-outs one after the other at rush hour and returns the
/// travel times (dispatch to arrival, seconds), what went wrong, and how many
/// give-way episodes there were.
fn runs(yield_off: bool, seed: u64, hour: f64, n: usize) -> (Vec<f64>, Watch, u32) {
    let mut s = town(seed, 22.0);
    s.traffic.em.yield_off = yield_off;
    s.set_clock_hour(hour);
    for _ in 0..1200 {
        step(&mut s);
    }
    let base = s.unit_base(1);
    let ts = targets(&s, base, n);
    let mut times = Vec::new();
    let mut w = Watch::default();
    for t in ts {
        let Some(id) = s.spawn_callout(IncidentKind::Medical, t) else { continue };
        let mut arrived = None;
        for k in 0..6000 {
            step(&mut s);
            watch(&s, &mut w);
            if std::env::var("B150_TRACE").is_ok() && k % 150 == 149 {
                dump(&s);
            }
            let inc = s.incidents().iter().find(|i| i.id == id);
            if let Some(u) = inc.and_then(|i| i.units.first()) {
                if let Some(a) = u.arrived {
                    arrived = Some(a - u.sent);
                    break;
                }
            }
        }
        if let Some(a) = arrived {
            times.push(a);
        } else {
            times.push(600.0);
        }
        // Let it finish and go home before the next one.
        for _ in 0..6000 {
            step(&mut s);
            watch(&s, &mut w);
            if !s.incidents().iter().any(|i| i.id == id) {
                break;
            }
        }
    }
    (times, w, s.traffic.em.yields)
}

fn dump(s: &Sim) {
    for e in s.traffic.vehicles.iter().filter(|v| v.siren_on() && v.held > 8.0) {
        let p = e.pose().0;
        println!("  SIREN unit {} pos ({:.2},{:.2}) dir {:?} why {} deny {:?} held {:.0} trav {:.1}/{:.1}", e.em.unit, p.0, p.1, e.pose().1, e.jn.why, e.jn.deny, e.held, e.travelled, crate::avoid::route_len(e));
        let show = |tag: &str, w: &crate::traffic::Vehicle| {
            let q = w.pose().0;
            println!("     {tag} {:?} give {:.1} mode {} kerb {:.2} vel {:.2} booked {} granted {} why {} deny {:?} held {:.0} pos ({:.2},{:.2}) dir {:?} wreck {} scene {}", w.kind, w.em.give, w.em.mode, w.em.kerb, w.vel, w.jn.booked, w.jn.granted, w.jn.why, w.jn.deny, w.held, q.0, q.1, w.pose().1, w.wreck, w.scene);
        };
        let mut b = e.jn.blocker as usize;
        for d in 0..6 {
            let Some(w) = s.traffic.vehicles.get(b) else { break };
            show(&format!("BLOCKER{d}"), w);
            b = if w.jn.why == 1 { w.jn.leader as usize } else if w.jn.why == 4 { w.jn.blocker as usize } else { break };
        }
        if let Some(w) = s.traffic.vehicles.get(e.jn.leader as usize) {
            show("LEADER", w);
        }
        for w in &s.traffic.vehicles {
            let q = w.pose().0;
            let r = if std::env::var("B150_FAR").is_ok() { 4.0 } else { 1.6 };
            if (q.0 - p.0).abs() < r && (q.1 - p.1).abs() < r && w.em.unit != e.em.unit {
                show("near", w);
            }
        }
    }
}

/// The acceptance number (B150): with the traffic giving way and the lights
/// pre-empted, a siren crosses town at rush hour at least 35 % faster than in
/// the same town without (the old behaviour), and nothing that gave way is
/// hit or driven into.
#[test]
fn yielding_cuts_siren_travel_time() {
    let mut tot_off = 0.0;
    let mut tot_on = 0.0;
    let mut all_on = Watch::default();
    let mut yields = 0;
    let hours: Vec<f64> = std::env::var("B150_HOURS")
        .ok()
        .map(|h| h.split(',').filter_map(|x| x.parse().ok()).collect())
        .unwrap_or_else(|| vec![8.0, 17.4]);
    let seeds: Vec<u64> = std::env::var("B150_SEEDS")
        .ok()
        .map(|h| h.split(',').filter_map(|x| x.parse().ok()).collect())
        .unwrap_or_else(|| vec![7, 11]);
    for (seed, hour) in seeds.into_iter().flat_map(|s| hours.iter().map(move |&h| (s, h))) {
        let (off, _, _) = if std::env::var("B150_TRACE").is_ok() { (vec![1.0], Watch::default(), 0) } else { runs(true, seed, hour, 6) };
        let (on, w, y) = runs(false, seed, hour, 6);
        let so: f64 = off.iter().sum();
        let sn: f64 = on.iter().sum();
        println!("seed {seed} hour {hour}: without yield {off:.0?} = {so:.0} s; with yield {on:.0?} = {sn:.0} s; yields {y}; overlaps {} (deepest {:.3} tile) yield crashes {}", w.overlaps, w.depth, w.yield_crashes);
        tot_off += so;
        tot_on += sn;
        all_on.overlaps += w.overlaps;
        all_on.yield_crashes += w.yield_crashes;
        all_on.giving += w.giving;
        all_on.depth = all_on.depth.max(w.depth);
        for e in &w.examples {
            println!("   overlap: {e}");
        }
        yields += y;
    }
    let cut = 1.0 - tot_on / tot_off;
    println!("B150 siren travel time: {tot_off:.0} s -> {tot_on:.0} s ({:.0} % faster), {yields} give-way episodes", cut * 100.0);
    assert!(yields > 10, "traffic gave way only {yields} times");
    assert!(cut >= 0.35, "travel time cut only {:.0} %", cut * 100.0);
    assert_eq!(all_on.overlaps, 0, "a siren drove into a vehicle giving way");
    assert_eq!(all_on.yield_crashes, 0, "a vehicle giving way was in a crash");
}

/// Every call-out gets there (B315): no unit may stand waiting until the
/// 600 s release. Seed 7, the town that did: two call-outs at each rush hour
/// stood for good, a siren at a junction held out by a truck committed to the
/// turn across its path, stopped at the line of the light the siren had
/// pre-empted (two of the six at 08:00 and at 17:24, 600 s each).
#[test]
fn no_call_out_waits_for_the_release() {
    let mut worst = 0.0f32;
    let mut all = Watch::default();
    for hour in [8.0, 17.4] {
        let (times, w, _) = runs(false, 7, hour, 6);
        println!("hour {hour}: {times:.0?}");
        for &t in &times {
            worst = worst.max(t as f32);
            assert!(t < 300.0, "a call-out stood {t:.0} s at hour {hour}: the 600 s release took it");
        }
        all.overlaps += w.overlaps;
        all.depth = all.depth.max(w.depth);
        all.yield_crashes += w.yield_crashes;
    }
    assert_eq!(all.overlaps, 0, "a siren drove into a vehicle giving way");
    assert_eq!(all.yield_crashes, 0, "a vehicle giving way was in a crash");
    println!("slowest call-out {worst:.0} s of 600 s");
}

/// A vehicle that gives way pulls over towards the kerb (its offset grows,
/// within the carriageway) and stops; it is never stopped inside a junction.
#[test]
fn giving_way_pulls_to_the_kerb_and_never_stops_in_a_junction() {
    let mut s = town(7, 22.0);
    s.set_clock_hour(17.4);
    for _ in 0..1200 {
        step(&mut s);
    }
    let base = s.unit_base(1);
    let ts = targets(&s, base, 3);
    for t in ts {
        s.spawn_callout(IncidentKind::Medical, t);
    }
    let mut pulled = 0u32;
    let mut in_box = 0u32;
    for _ in 0..3000 {
        step(&mut s);
        for v in &s.traffic.vehicles {
            if v.em.give > 0.0 && v.em.mode == 1 && v.vel < 0.02 && v.em.kerb > 0.95 {
                pulled += 1;
                let off = v.lane_off_now();
                assert!(off > v.kind.lane_offset() - 1e-4, "pulled the wrong way");
                assert!(off + v.kind.width() * 0.5 <= 0.5 - crate::sidewalks::BAND + 1e-3, "pulled onto the pavement");
                if s.lane_count(v.tile()) > 2 {
                    in_box += 1;
                }
            }
        }
    }
    println!("vehicle-steps stopped at the kerb {pulled}, of them in a junction {in_box}");
    assert!(pulled > 50, "nobody pulled over");
    assert!(in_box * 50 <= pulled, "{in_box} stopped in a junction");
}

#[test]
#[ignore]
fn trace_sirens() {
    let mut s = town(7, 22.0);
    let hour: f64 = std::env::var("B150_HOUR").ok().and_then(|h| h.parse().ok()).unwrap_or(11.0);
    s.set_clock_hour(hour);
    for _ in 0..1200 {
        step(&mut s);
    }
    let base = s.unit_base(1);
    let ts = targets(&s, base, 6);
    let pick: usize = std::env::var("B150_PICK").ok().and_then(|h| h.parse().ok()).unwrap_or(0);
    if pick > 0 {
        s.spawn_callout(IncidentKind::Medical, ts[pick]).expect("medical call");
    } else if std::env::var("B150_CRASH").is_ok() {
        let f = s.founding;
        s.stage_traffic_crash(f);
    } else {
        s.spawn_callout(IncidentKind::Medical, ts[0]).expect("medical call");
    }
    for k in 0..8000 {
        step(&mut s);
        if k % 100 == 0 {
            for v in s.traffic.vehicles.iter().filter(|v| v.em.unit != 0) {
                println!(
                    "k {k} unit {} trav {:.1}/{:.1} vel {:.2} why {} held {:.0} siren {} centre {:.2} tile {:?} scene {} giving {}",
                    v.em.unit, v.travelled, crate::avoid::route_len(v), v.vel, v.jn.why, v.held, v.em.siren, v.em.centre, v.tile(), v.scene,
                    s.traffic.vehicles.iter().filter(|w| w.em.give > 0.0).count()
                );
            }
            for i in s.incidents() {
                println!("   inc {} {:?}", i.id, i.state);
            }
            for e in s.traffic.vehicles.iter().filter(|v| v.siren_on() && v.held > 5.0) {
                let p = e.pose().0;
                for w in s.traffic.vehicles.iter() {
                    let q = w.pose().0;
                    if (q.0 - p.0).abs() < 2.5 && (q.1 - p.1).abs() < 2.5 && w.em.unit != e.em.unit {
                        println!("     near {:?} {:?} unit {} give {:.1} mode {} vel {:.2} booked {} granted {} why {} held {:.0} kerb {:.2} wreck {} scene {} pos ({:.2},{:.2}) dir {:?}", w.kind, w.style, w.em.unit, w.em.give, w.em.mode, w.vel, w.jn.booked, w.jn.granted, w.jn.why, w.held, w.em.kerb, w.wreck, w.scene, q.0, q.1, w.pose().1);
                    }
                }
                let b = e.jn.blocker as usize;
                if let Some(w) = s.traffic.vehicles.get(b) {
                    let q = w.pose().0;
                    println!("     BLOCKER deny {:?} {:?} unit {} give {:.1} mode {} vel {:.2} booked {} granted {} why {} held {:.0} kerb {:.2} wreck {} scene {} pos ({:.2},{:.2}) dir {:?} pass {:?} trav {:.2}", e.jn.deny, w.kind, w.em.unit, w.em.give, w.em.mode, w.vel, w.jn.booked, w.jn.granted, w.jn.why, w.held, w.em.kerb, w.wreck, w.scene, q.0, q.1, w.pose().1, w.jn.pass.as_ref().map(|p| (p.enter, p.exit)), w.travelled);
                } else {
                    println!("     BLOCKER none deny {:?}", e.jn.deny);
                }
                println!("     siren pos ({:.2},{:.2}) dir {:?} next tiles {:?}", p.0, p.1, e.pose().1, (0..6).map(|k| e.tile_at(e.travelled + k as f32 * 0.5)).collect::<Vec<_>>());
            }
        }
    }
}

// -----------------------------------------------------------------------
// Stage 2: the staged scene, the casualties and the cleaned site
// -----------------------------------------------------------------------

/// What one scene has on it: (cones, tape runs, crews, trolley and covered,
/// flares).
fn staging(items: &[crate::emergency::SceneItem]) -> (usize, usize, usize, usize, usize) {
    (
        items.iter().filter(|i| i.kind == ItemKind::Cone).count(),
        items.iter().filter(|i| i.kind == ItemKind::Tape).count(),
        items
            .iter()
            .filter(|i| matches!(i.kind, ItemKind::Police | ItemKind::Paramedic | ItemKind::Investigator))
            .count(),
        items
            .iter()
            .filter(|i| matches!(i.kind, ItemKind::Gurney | ItemKind::Covered))
            .count(),
        items.iter().filter(|i| i.kind == ItemKind::Flare).count(),
    )
}

/// The cordon goes up while the first unit is setting the scene, stands for
/// the whole response with the crews and the trolley on it, and is taken down
/// in the aftermath — and once the call closes, nothing of it is left standing
/// on the street.
#[test]
fn the_scene_is_set_out_and_fully_taken_down() {
    let mut s = town(7, 22.0);
    s.set_clock_hour(11.0);
    for _ in 0..300 {
        step(&mut s);
    }
    let base = s.unit_base(1);
    let ts = targets(&s, base, 3);
    let id = s.spawn_callout(IncidentKind::Medical, ts[0]).expect("call sent");
    let (mut cones, mut tape, mut crews, mut trolley, mut flares) = (0usize, 0usize, 0usize, 0usize, 0usize);
    let mut states = std::collections::BTreeSet::new();
    let mut site = (0, 0);
    let mut closed = false;
    for k in 0..60_000 {
        step(&mut s);
        let Some(v) = s.scene_view(id) else {
            closed = true;
            break;
        };
        site = v.site;
        states.insert(v.state);
        let (a, b, c, d, e) = staging(&v.items);
        cones = cones.max(a);
        tape = tape.max(b);
        crews = crews.max(c);
        trolley = trolley.max(d);
        flares = flares.max(e);
        assert!(k < 59_999, "the call never closed");
    }
    assert!(closed, "the call did not close");
    for st in [
        IncidentState::OnSceneStaging,
        IncidentState::ActiveResponse,
        IncidentState::Resolution,
        IncidentState::Cleanup,
    ] {
        assert!(states.contains(&st), "never lived through {st:?}: {states:?}");
    }
    assert!(cones >= 5, "the cordon never went up ({cones} cones)");
    assert!(tape >= 2, "no barrier tape strung ({tape} runs)");
    assert!(flares >= 2, "no warning flares ({flares})");
    assert!(crews >= 2, "no responders on scene ({crews})");
    assert!(trolley >= 1, "no trolley for the patient ({trolley})");
    // After the close: no cone, no tape, no crew anywhere near the site.
    let left: Vec<_> = s
        .scene_items()
        .into_iter()
        .filter(|i| (i.at.0 - site.0 as f32).abs() < 4.0 && (i.at.1 - site.1 as f32).abs() < 4.0)
        .collect();
    assert!(left.is_empty(), "still standing after the close: {:?}", left.iter().map(|i| i.kind.name()).collect::<Vec<_>>());
    assert!(s.memorials().is_empty(), "a single casualty left a memorial");
}

/// The trolley is wheeled from where the patient lies to the ambulance's
/// side: the transport the handback has to show.
#[test]
fn the_trolley_is_wheeled_to_the_ambulance() {
    let mut s = town(11, 22.0);
    s.set_clock_hour(10.0);
    for _ in 0..300 {
        step(&mut s);
    }
    let base = s.unit_base(1);
    let ts = targets(&s, base, 3);
    let id = s.spawn_callout(IncidentKind::Medical, ts[0]).expect("call sent");
    let mut first: Option<(f32, f32)> = None;
    let mut last: Option<(f32, f32)> = None;
    let mut saw_sheet = false;
    for k in 0..60_000 {
        step(&mut s);
        if std::env::var("B150_TRACE").is_ok() && k % 600 == 299 && k < 6000 {
            let inc = s.incidents().iter().find(|i| i.id == id).map(|i| (i.state, i.units.iter().map(|u| u.arrived).collect::<Vec<_>>()));
            println!("-- k {k} {:?}", inc);
            for e in s.traffic.vehicles.iter().filter(|v| v.em.unit != 0) {
                let p = e.pose().0;
                println!("  UNIT {} pos ({:.2},{:.2}) dir {:?} vel {:.2} why {} deny {:?} blk {} ldr {} held {:.0} trav {:.1}/{:.1} siren {} parked {} centre {:.2}", e.em.unit, p.0, p.1, e.pose().1, e.vel, e.jn.why, e.jn.deny, e.jn.blocker, e.jn.leader, e.held, e.travelled, crate::avoid::route_len(e), e.siren_on(), e.em.parked, e.em.centre);
                for (j, w) in s.traffic.vehicles.iter().enumerate() {
                    let q = w.pose().0;
                    if (q.0 - p.0).abs() < 1.5 && (q.1 - p.1).abs() < 1.5 && w.em.unit != e.em.unit {
                        println!("     #{j} {:?} pos ({:.2},{:.2}) dir {:?} vel {:.2} why {} held {:.0} wreck {} kerb {:.2} give {:.1} mode {}", w.kind, q.0, q.1, w.pose().1, w.vel, w.jn.why, w.held, w.wreck, w.em.kerb, w.em.give, w.em.mode);
                    }
                }
            }
        }
        let Some(v) = s.scene_view(id) else { break };
        if let Some(g) = v.items.iter().find(|i| i.kind == ItemKind::Gurney) {
            if first.is_none() {
                first = Some(g.at);
            }
            last = Some(g.at);
        }
        saw_sheet |= v.items.iter().any(|i| i.kind == ItemKind::Covered);
    }
    let (a, b) = (first.expect("no trolley ever"), last.expect("no trolley at the end"));
    let moved = ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt();
    println!("trolley from ({:.2},{:.2}) to ({:.2},{:.2}) = {moved:.2} tiles; sheeted {saw_sheet}", a.0, a.1, b.0, b.1);
    assert!(moved > 0.5, "the trolley never moved ({moved:.2} tiles)");
    // This roll had somebody hurt but nobody dead, so no privacy sheet.
    assert!(!saw_sheet, "a sheet for an incident with nobody dead");
}

/// A crash leaves glass on the road; the aftermath sweeps it and takes the
/// cordon down (stage 2, item 5).
#[test]
fn a_crash_is_swept_and_the_site_left_clear() {
    let mut s = town(7, 22.0);
    s.set_clock_hour(11.0);
    for _ in 0..300 {
        step(&mut s);
    }
    assert!(s.stage_traffic_crash(s.founding), "a street to crash in");
    // The staged impact happens a few steps in, and opens the call.
    let mut id = 0u32;
    for _ in 0..2_000 {
        step(&mut s);
        if let Some(i) = s.incidents().iter().find(|i| i.kind == IncidentKind::Crash) {
            id = i.id;
            break;
        }
    }
    assert!(id > 0, "the staged crash never opened a call");
    let (mut glass, mut sweeper, mut cones, mut tape) = (0usize, 0usize, 0usize, 0usize);
    let mut in_cleanup = false;
    let mut closed = false;
    for k in 0..60_000 {
        step(&mut s);
        let Some(v) = s.scene_view(id) else {
            closed = true;
            break;
        };
        if v.state == IncidentState::Cleanup {
            in_cleanup = true;
        }
        glass = glass.max(v.items.iter().filter(|i| i.kind == ItemKind::Glass).count());
        sweeper = sweeper.max(v.items.iter().filter(|i| i.kind == ItemKind::Sweeper).count());
        cones = cones.max(v.items.iter().filter(|i| i.kind == ItemKind::Cone).count());
        tape = tape.max(v.items.iter().filter(|i| i.kind == ItemKind::Tape).count());
        assert!(k < 59_999, "the crash never closed");
    }
    assert!(closed, "the crash did not close");
    assert!(cones >= 5 && tape >= 2, "the cordon never went up ({cones} cones, {tape} runs)");
    assert!(glass > 0, "no shattered glass on the road");
    assert!(in_cleanup, "never reached the aftermath");
    assert!(sweeper > 0, "the sweeper never came");
    assert!(s.memorials().is_empty(), "a one-body crash left a memorial");
}

/// More than one person dies at one place and the town keeps it: a memorial
/// on the pavement, in the picture and in the save (stage 2, item 4).
#[test]
fn a_multi_fatality_leaves_a_saved_memorial() {
    let mut s = town(11, 22.0);
    s.set_clock_hour(10.0);
    for _ in 0..300 {
        step(&mut s);
    }
    let base = s.unit_base(1);
    let ts = targets(&s, base, 3);
    let id = s.spawn_callout(IncidentKind::Medical, ts[0]).expect("call sent");
    for _ in 0..20_000 {
        step(&mut s);
        if s.incidents().iter().any(|i| i.id == id && i.state >= IncidentState::OnSceneStaging) {
            break;
        }
    }
    let mut set = false;
    for i in s.traffic.em.open.iter_mut() {
        if i.id == id {
            i.casualties = Casualties { injured: 1, deceased: 3 };
            set = true;
        }
    }
    assert!(set, "the call is no longer open");
    for _ in 0..60_000 {
        step(&mut s);
        if !s.incidents().iter().any(|i| i.id == id) {
            break;
        }
    }
    assert_eq!(s.memorials().len(), 1, "no memorial after three died");
    let m = s.memorials()[0].clone();
    assert!(!m.street.is_empty(), "the plaque has no street on it");
    assert!(m.year >= 2026 && m.year <= 2126, "implausible year {}", m.year);
    assert!(
        s.scene_items().iter().any(|i| i.kind == ItemKind::Memorial),
        "the memorial is not in the picture"
    );
    // It is part of the town, so it is part of the save.
    let dir = std::env::temp_dir().join("citylive-b150");
    std::fs::create_dir_all(&dir).expect("scratch dir");
    let p = dir.join("memorial.sav");
    s.save(&p).expect("save");
    let t = Sim::load(&p).expect("load");
    assert_eq!(t.memorials().len(), 1, "the memorial did not survive the save");
    let n = &t.memorials()[0];
    assert_eq!(n.street, m.street);
    assert_eq!(n.kind, m.kind);
    assert_eq!(n.year, m.year);
    assert!((n.at.0 - m.at.0).abs() < 1e-3 && (n.at.1 - m.at.1).abs() < 1e-3, "the memorial moved");
}

/// D182 / the B150 review ("tape crossing figures, cones stacked on cones"):
/// at every step of a scene, no two figures stand on each other, no figure
/// stands on a tape run, no two cones touch, no cone or figure is on a wreck,
/// and every unit parked on the scene is inside the cordon's two ends.
fn assert_clean(s: &Sim, id: u32, worst: &mut (f32, f32, f32, f32)) {
    let Some(v) = s.scene_view(id) else { return };
    let figure = |k: ItemKind| matches!(k, ItemKind::Police | ItemKind::Paramedic | ItemKind::Investigator | ItemKind::Gurney | ItemKind::Sweeper);
    let d = |a: (f32, f32), b: (f32, f32)| ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt();
    let seg = |p: (f32, f32), a: (f32, f32), b: (f32, f32)| {
        let ab = (b.0 - a.0, b.1 - a.1);
        let l2 = (ab.0 * ab.0 + ab.1 * ab.1).max(1e-6);
        let t = (((p.0 - a.0) * ab.0 + (p.1 - a.1) * ab.1) / l2).clamp(0.0, 1.0);
        d(p, (a.0 + ab.0 * t, a.1 + ab.1 * t))
    };
    let figs: Vec<_> = v.items.iter().filter(|i| figure(i.kind)).collect();
    for (i, a) in figs.iter().enumerate() {
        for b in &figs[i + 1..] {
            let g = d(a.at, b.at);
            worst.0 = worst.0.min(g);
            if g < 0.3 {
                let inc = s.incidents().iter().find(|i| i.id == id).unwrap();
                let f = inc.frame.unwrap();
                let all: Vec<String> = figs.iter().map(|i| { let l = f.local(i.at); format!("{} ({:.2},{:.2}) pose {}", i.kind.name(), l.0, l.1, i.pose) }).collect();
                panic!("{} and {} stand {g:.2} tiles apart ({:?}) ends {:?} units {:?}: {all:?}", a.kind.name(), b.kind.name(), v.state, f.ends, inc.units);
            }
        }
        for t in v.items.iter().filter(|i| i.kind == ItemKind::Tape) {
            let g = seg(a.at, t.at, t.to);
            worst.1 = worst.1.min(g);
            assert!(g >= 0.25, "{} stands on the tape ({g:.2} tiles, {:?})", a.kind.name(), v.state);
        }
    }
    let cones: Vec<_> = v.items.iter().filter(|i| i.kind == ItemKind::Cone).collect();
    for (i, a) in cones.iter().enumerate() {
        for b in &cones[i + 1..] {
            let g = d(a.at, b.at);
            worst.2 = worst.2.min(g);
            assert!(g >= 0.2, "two cones {g:.2} tiles apart");
        }
    }
    for w in s.traffic.vehicles.iter().filter(|w| w.wreck) {
        let p = w.pose().0;
        for it in v.items.iter().filter(|i| i.kind == ItemKind::Cone || figure(i.kind)) {
            if d(p, it.at) < 3.0 {
                let g = d(p, it.at);
                worst.3 = worst.3.min(g);
                assert!(g >= 0.2, "a {} on the wreck ({g:.2} tiles)", it.kind.name());
            }
        }
    }
    let inc = s.incidents().iter().find(|i| i.id == id).unwrap();
    if let (Some(f), true) = (inc.frame, inc.state >= IncidentState::ActiveResponse && inc.state <= IncidentState::Resolution) {
        for u in inc.units.iter().filter(|u| u.arrived.is_some()) {
            if let Some(veh) = s.traffic.vehicles.iter().find(|x| x.em.unit == u.id && x.vel.abs() < 0.05) {
                let (a, o) = f.local(veh.pose().0);
                // No cone and no standing figure on a parked unit (the scene
                // is drawn over the traffic, so it would paint over the car).
                if o > -0.15 {
                    for it in v.items.iter() {
                        let standing = it.kind == ItemKind::Cone
                            || (matches!(it.kind, ItemKind::Police | ItemKind::Paramedic | ItemKind::Investigator)
                                && it.pose != crate::people::Pose::Walk.to_u8());
                        if standing {
                            let (ia, _) = f.local(it.at);
                            let g = (ia - a).abs();
                            worst.3 = worst.3.min(g);
                            assert!(g >= 0.4, "a {} stands on unit {} ({g:.2} tiles along)", it.kind.name(), u.id);
                        }
                    }
                }
                if o > -0.05 && a.abs() < 3.4 - 0.6 {
                    if !(a > f.ends.0 && a < f.ends.1) {
                        let all: Vec<String> = s.traffic.vehicles.iter().filter(|x| x.em.unit == u.id).map(|x| { let l = f.local(x.pose().0); format!("({:.2},{:.2}) vel {:.2} wreck {}", l.0, l.1, x.vel, x.wreck) }).collect();
                        panic!("a unit at {a:.2} stands outside the cordon {:?} ({:?}, unit {}): {all:?}", f.ends, inc.state, u.id);
                    }
                }
            }
        }
    }
}

#[test]
fn the_scene_is_staged_with_nothing_on_top_of_anything() {
    // A medical call with two hurt and one dead (two trolleys, a sheet), then
    // a crash with its wrecks, investigator and police.
    let mut s = town(7, 22.0);
    s.set_clock_hour(11.0);
    for _ in 0..300 {
        step(&mut s);
    }
    let base = s.unit_base(1);
    let ts = targets(&s, base, 3);
    let id = s.spawn_callout(IncidentKind::Medical, ts[0]).expect("call sent");
    for i in s.traffic.em.open.iter_mut().filter(|i| i.id == id) {
        i.casualties = Casualties { injured: 2, deceased: 1 };
    }
    let mut worst = (f32::MAX, f32::MAX, f32::MAX, f32::MAX);
    for _ in 0..60_000 {
        step(&mut s);
        if !s.incidents().iter().any(|i| i.id == id) {
            break;
        }
        assert_clean(&s, id, &mut worst);
    }
    assert!(s.stage_traffic_crash(s.founding), "a street to crash in");
    let mut cid = 0u32;
    for _ in 0..2_000 {
        step(&mut s);
        if let Some(i) = s.incidents().iter().find(|i| i.kind == IncidentKind::Crash) {
            cid = i.id;
            break;
        }
    }
    assert!(cid > 0, "the staged crash never opened a call");
    for _ in 0..60_000 {
        step(&mut s);
        if !s.incidents().iter().any(|i| i.id == cid) {
            break;
        }
        assert_clean(&s, cid, &mut worst);
    }
    println!(
        "closest: figure-figure {:.2}, figure-tape {:.2}, cone-cone {:.2}, wreck/unit-item {:.2} tiles",
        worst.0, worst.1, worst.2, worst.3
    );
}

/// D184: every disaster kind has an owner and a response, the sky washes
/// follow the old engine's table (and a power cut never touches the sky).
#[test]
fn every_hazard_has_an_owner_a_response_and_the_right_sky() {
    use crate::emergency::Hazard;
    for h in Hazard::ALL {
        assert!(!h.owner().is_empty() && !h.name().is_empty());
        let _ = h.response();
    }
    assert!(Hazard::PowerPlantFailure.sky_wash().is_none(), "a power cut darkened the sky");
    assert!(Hazard::CarCrash.sky_wash().is_none());
    assert!(Hazard::Fire.sky_wash().unwrap().glow, "a fire's wash is a glow");
    assert!(!Hazard::RiverFlood.sky_wash().unwrap().glow, "a flood's wash is a dark tint");
    assert_eq!(Hazard::Fire.owner(), "T16");
    assert_eq!(Hazard::Earthquake.owner(), "T38");
}

/// D184: a major disaster reported by its owner runs the whole T44 life —
/// units sent, scene staged, everyone carried, closed — washes the sky while
/// it runs and leaves a memorial even when nobody died.
#[test]
fn a_major_disaster_runs_the_whole_response_and_is_remembered() {
    use crate::emergency::{Hazard, Severity};
    let mut s = town(7, 22.0);
    s.set_clock_hour(11.0);
    for _ in 0..300 {
        step(&mut s);
    }
    let base = s.unit_base(1);
    let ts = targets(&s, base, 3);
    let id = s.report_incident(Hazard::Earthquake, ts[0], Severity::Major).expect("reported");
    {
        let inc = s.incidents().iter().find(|i| i.id == id).unwrap();
        assert_eq!(inc.hazard, Some(Hazard::Earthquake));
        assert_eq!(inc.severity, Severity::Major);
        assert!(inc.casualties.injured >= 2, "a major disaster with {} hurt", inc.casualties.injured);
        assert!(!inc.units.is_empty(), "no unit sent");
    }
    let mut washed = 0.0f32;
    let mut staged = false;
    for _ in 0..60_000 {
        step(&mut s);
        if let Some((w, k)) = s.sky_wash_now() {
            assert!(!w.glow);
            washed = washed.max(k);
        }
        if let Some(v) = s.scene_view(id) {
            staged |= v.items.iter().any(|i| i.kind == ItemKind::Cone);
        }
        if !s.incidents().iter().any(|i| i.id == id) {
            break;
        }
    }
    assert!(!s.incidents().iter().any(|i| i.id == id), "the disaster never closed");
    let closed = s.closed_incidents().iter().find(|i| i.id == id).expect("in the closed list");
    assert_eq!(closed.seen, 0xFF, "skipped a state");
    assert!(staged, "no scene staged");
    assert!(washed > 0.9, "the sky wash never came up ({washed:.2})");
    assert!(s.sky_wash_now().is_none(), "the sky wash outlived the disaster");
    assert_eq!(s.memorials().len(), 1, "a major disaster left no memorial");
}
