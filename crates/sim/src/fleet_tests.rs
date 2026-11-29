//! B188: the living railway, against a real city.

use crate::fleet::{self, Power, ROSTER};
use crate::rail::{block_of, signal_arcs, MoverKind, UNIT_HALF};
use crate::{Pace, Sim};

fn city(seed: u64) -> Sim {
    let vp = map::world_for_viewport(1920, 1080);
    let focus = map::screen_to_tile(&vp, 960.0, 540.0);
    let mut s = Sim::with_focus(seed, Pace::Month, vp.w, vp.h, focus);
    // B256: an ordinary town's test (see `theme_tests::pin`).
    crate::theme_tests::pin(&mut s);
    s.set_viewport(vp.origin.0, vp.origin.1, 1920, 1080);
    s
}

fn census_line(s: &Sim) -> String {
    s.rail
        .fleet
        .census()
        .iter()
        .map(|&(m, n)| format!("{} x{n}", ROSTER[m as usize].name))
        .collect::<Vec<_>>()
        .join(", ")
}

/// D173 acceptance: over 200 days a city's fleet changes model, runs mixed
/// while it changes, and the first of each new model is told. Prints the
/// census per 10 days (`--nocapture`).
#[test]
fn a_200_day_fleet_modernises() {
    for seed in [1u64, 7] {
        let mut s = city(seed);
        let mut seen = std::collections::BTreeSet::new();
        let mut mixed = 0;
        let mut first_census: Option<Vec<(u8, usize)>> = None;
        let mut rows = Vec::new();
        for d in (10..=200).step_by(10) {
            s.run_to(d as f64 * fleet::DAY);
            s.plan_rail();
            let c = s.rail.fleet.census();
            if c.is_empty() {
                continue;
            }
            for &(m, _) in &c {
                seen.insert(m);
            }
            // Mixed: two engine models of the same kind (passenger or freight)
            // in service at once.
            for pax in [true, false] {
                let models: std::collections::BTreeSet<u8> =
                    s.rail.fleet.units.iter().filter(|u| u.pax == pax).map(|u| u.engine).collect();
                if models.len() >= 2 {
                    mixed += 1;
                }
            }
            if first_census.is_none() {
                first_census = Some(c.clone());
            }
            rows.push(format!("seed {seed} day {d:3} {:?} wires={}: {}", s.era(), s.rail.electrified, census_line(&s)));
        }
        for r in &rows {
            println!("{r}");
        }
        let first = first_census.expect("the railway never opened");
        assert!(
            first.iter().any(|&(m, _)| ROSTER[m as usize].power == Power::Steam),
            "seed {seed}: the first fleet has no steam: {first:?}"
        );
        let last = s.rail.fleet.census();
        assert!(
            !last.iter().any(|&(m, _)| ROSTER[m as usize].power == Power::Steam),
            "seed {seed}: steam still running at day 200: {}",
            census_line(&s)
        );
        assert!(seen.len() >= 5, "seed {seed}: only {} engine models over 200 days", seen.len());
        // The 10-day census can step over a whole changeover (one set every
        // 1.5 days: four sets change in about six), so the fleet's own history
        // counts too: a model withdrawn again after one of its sets was already
        // replaced by a different model ran beside that model until then.
        let h = &s.rail.fleet.history;
        let changeovers = (0..h.len()).filter(|&i| (0..i).any(|j| h[j].2 == h[i].2 && h[j].3 != h[j].2)).count();
        println!("seed {seed}: mixed in the census {mixed}, mixed moments in the history {changeovers}");
        assert!(mixed + changeovers >= 2, "seed {seed}: the fleet never ran mixed");
        assert!(s.rail.fleet.history.len() >= 6, "seed {seed}: {} replacements", s.rail.fleet.history.len());
        // Replacements are spread out (the depot's budget).
        for w in s.rail.fleet.history.windows(2) {
            assert!(w[1].0 - w[0].0 >= fleet::REPLACE_GAP_DAYS * fleet::DAY - 3700.0);
        }
        let firsts = s
            .chronicle
            .entries
            .iter()
            .filter(|e| e.topic == crate::chronicle::Topic::Tech && e.n >= 100)
            .count();
        assert!(firsts >= 3, "seed {seed}: {firsts} new-model lines in the chronicle");
        // Save/reload keeps the fleet exactly.
        let dir = std::env::temp_dir().join(format!("b188-fleet-{seed}-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let p = dir.join("s.city");
        s.save(&p).expect("save");
        let back = Sim::load(&p).expect("load");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(back.rail.fleet, s.rail.fleet, "seed {seed}: the fleet changed in a save/load");
    }
}

/// D173 acceptance: block signals. With trains sent as often as the line will
/// take them, no two trains are ever in the same block, and followers are held
/// at red signals.
#[test]
fn no_two_trains_share_a_block() {
    let mut s = city(1);
    s.run_to(45.0 * fleet::DAY);
    s.plan_rail();
    let len: f32 = s.rail.line.windows(2).map(|w| ((w[1].0 - w[0].0).abs() + (w[1].1 - w[0].1).abs()) as f32).sum();
    let bounds = signal_arcs(len);
    assert!(bounds.len() >= 2, "a line of {len} tiles has {} signals", bounds.len());
    let mut most = 0;
    for step in 0..12_000 {
        // Rush hour on the main line: a train whenever the first block clears.
        if step % 20 == 0 {
            s.rail.next_train = s.rail.clock;
        }
        s.transport_step(0.5);
        // B188 stage 4: per direction, and no two trains on a single stretch.
        if let Some(c) = s.rail_conflict() {
            let dbg: Vec<String> = s.transport().iter().filter(|m| m.kind == MoverKind::Train)
                .map(|m| format!("dir {} trav {:.2} spd {:.2} dwell {:.1} cars {} tail {:.2} rlen {:.1} fail {:.1} failed {}", m.line, m.travelled, m.speed, m.dwell, m.cars, m.tail_len(), m.route_len(), m.stock.fail_at, m.stock.failed)).collect();
            panic!("step {step}: {c} len {len} bounds {bounds:?}\n{}", dbg.join("\n"));
        }
        most = most.max(s.transport().iter().filter(|m| m.kind == MoverKind::Train).count());
    }
    // B307: B273's ruling (no second track along a street) left this city's
    // loop 19 tiles long (40 before) and the single line running to the end:
    // two trains at once is what the line now takes (seeds 2 and 3 the same).
    // The holds are what show the followers stopping at red.
    assert!(most >= 2, "never more than {most} trains on the line at once");
    assert!(s.rail.signal_holds > 0, "no train was ever held at a signal");
}

/// A worn fleet fails more: the same city's trains, run new and then near the
/// end of their lives.
#[test]
fn breakdowns_follow_wear() {
    let u = fleet::Unit { no: 1, pax: false, engine: 3, coach: fleet::NONE, built: 20.0 * fleet::DAY, era_built: 2, livery: 0, runs: 0, failures: 0 };
    let n = 4000;
    let mut rng = map::rng::Rng::new(9);
    let count = |now: f64, rng: &mut map::rng::Rng| (0..n).filter(|_| rng.chance(u.failure_chance(now))).count();
    let young = count(27.0 * fleet::DAY, &mut rng);
    let old = count(20.0 * fleet::DAY + ROSTER[3].life * 1.05 * fleet::DAY, &mut rng);
    assert!(old > young * 2, "young {young} old {old} of {n}");
}

/// What the passenger service looks like at an hour: (cars, gap, sets out)
/// with nobody waiting. A set fills its platform (B58, B188 stage 4), so the
/// cars follow the station; the hour shows in the gap and the sets out.
fn pax_at(s: &Sim, hod: f64) -> (u8, f64, usize) {
    use crate::demand::*;
    let p = pax_per_hour(s.rail.demand.pop, hod, 0);
    let gap = pax_headway(p);
    let platform = s.rail.station_build.as_ref().map_or(2, |b| b.kind.platform_len());
    (crate::rail::pax_cars(platform, false, false), gap, s.pax_sets_at(hod))
}

/// D173 stage 3 acceptance: trains are sized by demand. A young town runs
/// short passenger trains (a halt's platform) far apart; the grown city runs
/// longer ones (its station's platform), more often, and more of them at the
/// rush than at night; the fleet grows with the riders; freight
/// trains carry the city's own flows, every wagon matching the cargo.
#[test]
fn trains_follow_demand() {
    for seed in [1u64, 7] {
        let mut s = city(seed);
        let mut rows = Vec::new();
        let mut early = None;
        for d in [12, 20, 40, 80, 150, 200] {
            s.run_to(d as f64 * fleet::DAY);
            s.plan_rail();
            s.refresh_demand();
            let want = s.fleet_want();
            let (noon_cars, noon_gap, _) = pax_at(&s, 12.0);
            let (rush_cars, rush_gap, rush_sets) = pax_at(&s, 8.0);
            let (_, night_gap, night_sets) = pax_at(&s, 2.0);
            let flows: Vec<String> = s.rail.demand.flows.iter().map(|f| format!("{:?} {:.0}", f.cargo, f.tons)).collect();
            rows.push(format!(
                "seed {seed} day {d:3} {:?} pop {:5} want {want:?} | noon {noon_cars} cars /{noon_gap:.0}s rush {rush_sets} sets /{rush_gap:.0}s night {night_sets} sets /{night_gap:.0}s | freight /{:.0}s: {}",
                s.era(),
                s.rail.demand.pop,
                crate::demand::freight_headway(s.rail.demand.tons()),
                flows.join(", ")
            ));
            if early.is_none() {
                early = Some((noon_cars, noon_gap, want));
            }
            if d == 200 {
                let (e_cars, e_gap, e_want) = early.unwrap();
                assert!(rush_cars > e_cars, "seed {seed}: rush trains ({rush_cars}) no longer than the young town's ({e_cars})");
                assert!(rush_sets > night_sets, "seed {seed}: the rush runs no more sets ({rush_sets}) than the night ({night_sets})");
                assert!(rush_gap < e_gap, "seed {seed}: trains no more frequent ({rush_gap} vs {e_gap})");
                assert!(night_gap > rush_gap, "seed {seed}: night as frequent as the rush");
                assert!(want.0 > e_want.0, "seed {seed}: the passenger fleet did not grow ({want:?} vs {e_want:?})");
                assert!(s.rail.demand.flows.len() >= 3, "seed {seed}: only {} freight flows", s.rail.demand.flows.len());
            }
        }
        for r in &rows {
            println!("{r}");
        }
        // Freight trains carry the flows: run the line and look at every
        // freight train sent.
        let mut seen = std::collections::BTreeSet::new();
        let mut freights = 0;
        for _ in 0..4000 {
            s.transport_step(0.5);
            for m in s.transport().iter().filter(|m| m.kind == MoverKind::Train && m.set == 2 && m.travelled < 1.0) {
                let c = m.stock.cargo;
                assert!(s.rail.demand.flows.iter().any(|f| f.cargo as u8 == c), "seed {seed}: cargo {c} is not one of the city's flows");
                for &w in m.stock.cars.iter().take(m.cars as usize) {
                    if w == fleet::TENDER || w == fleet::NONE {
                        continue;
                    }
                    match ROSTER[w as usize].role {
                        fleet::Role::Wagon(k) => assert_eq!(k as u8, c, "seed {seed}: a {} in a {c} train", ROSTER[w as usize].name),
                        r => panic!("seed {seed}: a {r:?} in a freight train"),
                    }
                }
                if seen.insert((m.stock.no, (m.travelled * 100.0) as i32)) {
                    freights += 1;
                }
            }
        }
        assert!(freights >= 2, "seed {seed}: only {freights} freight trains in 2000 s");
        let told = s.chronicle.entries.iter().filter(|e| e.topic == crate::chronicle::Topic::Tech && (140..160).contains(&e.n)).count();
        assert!(told >= 1, "seed {seed}: no first-flow story");
    }
}
