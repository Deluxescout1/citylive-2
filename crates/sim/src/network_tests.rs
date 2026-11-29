//! B188 stage 4: the network grows with demand, against real cities.

use crate::fleet;
use crate::network::{DOWN, UP};
use crate::rail::MoverKind;
use crate::{Pace, Sim};

/// The wallpaper's world: the desktop union (7040x1440) at a third, with its
/// sky band and horizon belt, as the shot tools build it (b103-shots).
fn city(seed: u64) -> Sim {
    let (w, h) = (2347, 480);
    let vp = map::world_for_viewport(w, h);
    let focus = map::screen_to_tile(&vp, w as f32 * 0.5, h as f32 * 0.5);
    let mut s = Sim::with_focus(seed, Pace::Month, vp.w, vp.h, focus);
    // B256: an ordinary town's test (see `theme_tests::pin`).
    crate::theme_tests::pin(&mut s);
    s.ending.world_days = 1e9;
    let sky = (0.30 * h as f32) as i32;
    s.set_viewport(vp.origin.0, vp.origin.1 + sky, w, h);
    s.set_horizon(sky, (160.0 * h as f32 / 1440.0) as i32);
    s
}

/// Grow a city to `days`, planning the railway daily as the wallpaper does.
fn grown(seed: u64, days: f64) -> Sim {
    let mut s = city(seed);
    let mut d = 2.0;
    while d < days {
        s.run_to(d * fleet::DAY);
        s.plan_rail();
        d += 1.0;
    }
    s.run_to(days * fleet::DAY);
    s.plan_rail();
    s
}

fn layout_line(s: &Sim) -> String {
    let l = &s.rail.layout;
    format!(
        "station {:?} line {} twin {} level {} loops {:?} singles {:?} two_way {} depot roads {} sidings {:?} wires {}",
        s.rail.station.and_then(|st| s.rail.line.iter().position(|&p| p == st)),
        s.rail.line.len(),
        s.rail.twin.len(),
        s.rail.track_level,
        l.loops,
        l.singles,
        l.two_way,
        s.rail.depot_roads.len(),
        s.rail.loading.iter().map(|l| (l.cargo, l.at)).collect::<Vec<_>>(),
        s.rail.electrified
    )
}

/// The line is laid one tile a step (arcs along it are its indices, which the
/// single-line rule and the crossings rely on).
#[test]
fn the_line_steps_one_tile_at_a_time() {
    for seed in [1u64, 7] {
        let s = grown(seed, 30.0);
        for w in s.rail.line.windows(2) {
            assert_eq!((w[1].0 - w[0].0).abs() + (w[1].1 - w[0].1).abs(), 1, "seed {seed}: a jump {w:?}");
        }
        let l = &s.rail.layout;
        // One tile a step, or a diagonal crossover into or out of a loop.
        for w in l.down.windows(2) {
            let (dx, dy) = ((w[1].0 - w[0].0).abs(), (w[1].1 - w[0].1).abs());
            assert!(dx + dy == 1 || (dx == 1 && dy == 1), "seed {seed}: a jump on the down route {w:?}");
        }
        assert_eq!(*l.down.last().unwrap(), s.rail.line[0], "the down route ends where the line starts");
        assert_eq!(l.down[0], *s.rail.line.last().unwrap());
    }
}

/// D173 stage 4: as the city and its peak hour grow, the railway gets a depot
/// yard, freight sidings, passing loops and more double track, and the line is
/// electrified when the Catenary advance lands. Prints the network per 20 days
/// (`--nocapture`).
#[test]
fn the_network_grows_with_demand() {
    let mut yards = 0;
    let mut sidings = 0;
    // B273 (ruling): a loop down a street is not legal, so a city with no other
    // place for one stays single. The first ten seeds that have a place.
    let (mut legal, mut tried) = (Vec::new(), Vec::new());
    for seed in 1u64..=60 {
        if legal.len() == 10 {
            break;
        }
        let mut s = city(seed);
        let mut place = 0usize;
        let mut rows = Vec::new();
        let mut twin_seen = Vec::new();
        let mut wired_day = None;
        let mut catenary_day = None;
        for d in 2..=200 {
            s.run_to(d as f64 * fleet::DAY);
            s.plan_rail();
            if catenary_day.is_none() && s.rail_electrified() {
                catenary_day = Some(d);
            }
            if wired_day.is_none() && s.rail.electrified {
                wired_day = Some(d);
            }
            if d % 20 == 0 || d == 2 {
                rows.push(format!("seed {seed} day {d:3} {:?} pop {} want {:?}: {}", s.era(), s.population(), s.fleet_want(), layout_line(&s)));
                twin_seen.push(s.rail.twin.len());
                place = place.max(s.legal_twin_run());
            }
        }
        for r in &rows {
            println!("{r}");
        }
        let told: Vec<String> = s
            .chronicle
            .entries
            .iter()
            .map(|e| e.text.clone())
            .filter(|t| t.contains("depot") || t.contains("siding") || t.contains("loop") || t.contains("doubled") || t.contains("electrified"))
            .collect();
        println!("seed {seed}: stories {told:?}");
        println!("seed {seed}: why single: {}", s.twin_refusals());
        println!("seed {seed}: catenary advance day {catenary_day:?}, line wired day {wired_day:?}");
        let has = place >= crate::network::LOOP_MIN && s.era() >= crate::Era::City;
        tried.push((seed, place, has));
        println!("seed {seed}: longest legal run {place}, legal loop {has}, {}", layout_line(&s));
        if !has {
            continue;
        }
        legal.push(seed);
        // Every city that reaches the city era runs both ways through its
        // station loop and is wired when the Catenary advance lands.
        assert!(s.rail.layout.two_way, "seed {seed}: trains never ran both ways: {}", layout_line(&s));
        if let Some(c) = catenary_day {
            assert!(wired_day.is_some_and(|w| w <= c), "seed {seed}: catenary day {c}, wired {wired_day:?}");
        }
        yards += !s.rail.depot_roads.is_empty() as usize;
        sidings += !s.rail.loading.is_empty() as usize;
        assert!(twin_seen.first() == Some(&0) && !s.rail.layout.loops.is_empty(), "seed {seed}: no loop grew: {twin_seen:?}");
    }
    // The picture decides what fits (seed 1's line runs along the bottom edge
    // through downtown): most cities get a depot yard and freight sidings.
    println!("seeds tried (longest legal run, legal loop) {tried:?}; with one {legal:?}");
    println!("yards {yards}/10, sidings {sidings}/10");
    assert_eq!(legal.len(), 10, "not ten cities with a legal loop: {tried:?}");
    assert!(yards >= 7, "only {yards} of 10 cities have a depot yard");
    assert!(sidings >= 7, "only {sidings} of 10 cities have a freight siding");
}

/// D173 stage 4: trains run both ways over passing loops and single line, and
/// the signalling holds: no two trains going the same way share a block, no
/// two trains ever overlap on a single stretch, and the line never locks up
/// (every train that enters leaves, both ways).
#[test]
fn two_way_running_is_safe_and_flows() {
    for (seed, days) in [(1u64, 120.0), (7, 120.0)] {
        let mut s = grown(seed, days);
        assert!(s.rail.layout.two_way, "seed {seed}: {}", layout_line(&s));
        let mut done = [0u32; 2];
        let mut seen: std::collections::BTreeMap<(u16, u8), (f32, u32)> = Default::default();
        let mut longest_stand = 0u32;
        let mut most = 0usize;
        let mut prev: Vec<(u16, u8)> = Vec::new();
        for step in 0..16_000u32 {
            // The rush: a train whenever the tunnel signal clears.
            if step % 20 == 0 {
                s.rail.next_train = s.rail.clock;
            }
            s.transport_step(0.5);
            if let Some(c) = s.rail_conflict() {
                panic!("seed {seed} step {step}: {c}\n{}", layout_line(&s));
            }
            let now: Vec<(u16, u8)> =
                s.transport().iter().filter(|m| m.kind == MoverKind::Train).map(|m| (m.stock.no, m.line)).collect();
            most = most.max(now.len());
            for k in &prev {
                if !now.contains(k) {
                    done[(k.1 == DOWN) as usize] += 1;
                    seen.remove(k);
                }
            }
            for m in s.transport().iter().filter(|m| m.kind == MoverKind::Train) {
                let e = seen.entry((m.stock.no, m.line)).or_insert((m.travelled, step));
                if (m.travelled - e.0).abs() > 0.01 || m.dwell > 0.0 {
                    *e = (m.travelled, step);
                }
                longest_stand = longest_stand.max(step - e.1);
            }
            prev = now;
        }
        println!("seed {seed}: up runs {} down runs {} most at once {most} longest hold {:.0} s holds {}", done[0], done[1], longest_stand as f32 * 0.5, s.rail.signal_holds);
        assert!(done[0] >= 20 && done[1] >= 20, "seed {seed}: runs up {} down {}", done[0], done[1]);
        // Nobody waits at a red signal for more than five minutes (a lock-up
        // would wait for ever).
        assert!(longest_stand < 600, "seed {seed}: a train stood {:.0} s at a signal", longest_stand as f32 * 0.5);
        // A short line with one loop holds two or three at once.
        assert!(most >= 2, "seed {seed}: never more than {most} trains at once");
        let _ = UP;
    }
}

/// D173 stage 4: the sets the hour does not need stand in the depot yard: most
/// of them at night, few or none at the morning rush; and every one drawn there
/// stands on a depot road.
#[test]
fn the_yard_fills_at_night() {
    // Seed 1 has no room for a yard in the picture (see the survey).
    let mut most_night = 0;
    for seed in [3u64, 7] {
        let mut s = grown(seed, 80.0);
        assert!(!s.rail.depot_roads.is_empty(), "seed {seed}: no yard");
        let at = |s: &mut Sim, h: f64| {
            let day = (s.time / fleet::DAY).floor() + 1.0;
            s.run_to(day * fleet::DAY + h * 3600.0);
            s.plan_rail();
            (s.stabled().len(), s.yard_trains())
        };
        let (night, yard) = at(&mut s, 2.5);
        println!(
            "seed {seed}: pop {} line {} run {:.0} s want {:?} pax sets at 02:30 {} at 08:00 {} flows {}",
            s.rail.demand.pop,
            s.rail.line.len(),
            s.line_run_secs(3.5),
            s.fleet_want(),
            s.pax_sets_at(2.5),
            s.pax_sets_at(8.0),
            s.rail.demand.flows.len()
        );
        let (rush, _) = at(&mut s, 8.0);
        println!("seed {seed}: fleet {:?} stabled at 02:30 {night}, at 08:00 {rush}", s.rail.fleet.units.iter().map(|u| u.pax).collect::<Vec<_>>());
        assert!(night > rush, "seed {seed}: night {night} rush {rush}");
        // Every surplus set stands in: the passenger sets the small hours do
        // not need (freight runs all night). How many that is depends on the
        // city's size, so at least one per seed and two somewhere (below).
        let pax_units = s.rail.fleet.units.iter().filter(|u| u.pax).count();
        assert!(night >= 1, "seed {seed}: nothing stabled at night");
        assert!(night >= pax_units.saturating_sub(s.pax_sets_at(2.5)), "seed {seed}: only {night} stabled, {pax_units} passenger sets");
        most_night = most_night.max(night);
        let roads: Vec<(i32, i32)> = s.rail.depot_roads.iter().flatten().copied().collect();
        let sidings: Vec<(i32, i32)> = s.rail.sidings.clone();
        for m in &yard {
            for k in 0..=m.cars as usize {
                let (x, y) = m.car_pose(k as f32 * crate::rail::UNIT_BACK);
                let t = (x.floor() as i32, y.floor() as i32);
                assert!(roads.contains(&t) || sidings.contains(&t), "seed {seed}: a parked unit off its road at {t:?}");
            }
        }
    }
    assert!(most_night >= 2, "no seed stood two sets in its yard at night");
}

/// D173 stage 4: a freight calls at its cargo's siding: it stands there to
/// load with its wagons along the siding.
#[test]
fn freight_calls_at_its_siding() {
    let mut s = grown(7, 60.0);
    assert!(!s.rail.loading.is_empty(), "no freight siding: {}", layout_line(&s));
    let mut calls = 0;
    for step in 0..12_000 {
        if step % 30 == 0 {
            s.rail.next_freight = s.rail.clock;
        }
        s.transport_step(0.5);
        for m in s.transport() {
            if m.kind != MoverKind::Train || m.set != 2 || m.dwell <= 0.0 || m.stock.failed {
                continue;
            }
            let l = s
                .rail
                .loading
                .iter()
                .find(|l| crate::network::place_of(l.cargo) == crate::network::place_of(m.stock.cargo))
                .expect("a freight stood with no siding for its cargo");
            // The last wagon stands beside the siding.
            let (x, y) = m.car_pose(m.cars as f32 * crate::rail::UNIT_BACK);
            let near = l.tiles.iter().any(|&(tx, ty)| (tx as f32 + 0.5 - x).abs() + (ty as f32 + 0.5 - y).abs() <= 2.5);
            assert!(near, "a freight loading away from its siding: tail at ({x:.1},{y:.1}), siding {:?}", l.tiles);
            calls += 1;
        }
        if calls > 40 {
            break;
        }
    }
    assert!(calls > 0, "no freight ever called at a siding");
}
