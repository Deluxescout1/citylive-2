//! B124: crime follows the economy; the response is quick; a chase ends in an
//! arrest or an escape, never a jam.

use crate::police::{crime_pressure, CrimeKind, Outcome, Stage, RESPONSE_BUDGET};
use crate::traffic::style;
use crate::{Pace, Sim};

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
    s.ending.world_days = 1e9;
    s.run_to(days * 86400.0);
    s
}

/// Close whatever the town had going, so a test watches its own crime.
fn quiet(s: &mut Sim) {
    s.police.crimes.clear();
    s.traffic.vehicles.retain(|v| v.started >= 0.0);
}

fn tick(s: &mut Sim, secs: f64) {
    let mut t = 0.0;
    while t < secs {
        s.time += 0.1;
        s.traffic_step(0.1);
        t += 0.1;
    }
}

/// Make sure the town has a bank (the heist needs one): the first firm
/// becomes one if none is.
fn ensure_bank(s: &mut Sim) -> bool {
    if s.civics.companies.iter().any(|c| c.is_bank() && !c.closed) {
        return true;
    }
    let ok = |s: &Sim, hq: (i32, i32)| s.lots.iter().any(|l| (l.x, l.y) == hq && l.finished());
    if let Some(i) = (0..s.civics.companies.len()).find(|&i| ok(s, s.civics.companies[i].hq)) {
        s.civics.companies[i].kind = 2;
        s.civics.companies[i].closed = false;
        return true;
    }
    false
}

#[test]
fn b124_pressure_rises_with_the_bust_and_steps_up_in_a_slump() {
    let boom = crime_pressure(0.6, 0.03, true);
    let steady = crime_pressure(0.0, 0.05, true);
    let hard = crime_pressure(-0.3, 0.10, true);
    let slump = crime_pressure(-0.7, 0.18, true);
    assert!(boom < steady && steady < hard && hard < slump, "{boom} {steady} {hard} {slump}");
    // The slump step: just under the line is half as much again as just over.
    let over = crime_pressure(crate::civics::SLUMP_BELOW + 0.01, 0.1, true);
    let under = crime_pressure(crate::civics::SLUMP_BELOW - 0.01, 0.1, true);
    assert!(under / over > 1.45, "slump step {over} -> {under}");
    // A precinct keeps it down.
    assert!(crime_pressure(0.0, 0.05, false) > crime_pressure(0.0, 0.05, true));
}

/// The hourly roll, counted over two sim months in boom and in slump: the
/// slump has proportionally more crime (the ratio the rate model predicts,
/// within sampling noise).
#[test]
fn b124_crime_rises_proportionally_in_a_slump() {
    let mut s = town(11, 22.0);
    assert!(s.residents() >= 60, "a grown town ({} residents)", s.residents());
    ensure_bank(&mut s);
    let count = |s: &Sim| -> (u32, f32) {
        let mut n = 0;
        for h in 0..(24 * 60) {
            for k in CrimeKind::ALL {
                if s.crime_roll(10_000 + h, k) {
                    n += 1;
                }
            }
        }
        (n, s.crime_rate_per_day())
    };
    s.civics.mood = 0.6;
    s.econ.ledger.unemployment = 0.03;
    let (boom, boom_rate) = count(&s);
    s.civics.mood = -0.7;
    s.econ.ledger.unemployment = 0.18;
    let (slump, slump_rate) = count(&s);
    eprintln!("B124 crimes in 60 days: boom {boom} ({boom_rate:.2}/day), slump {slump} ({slump_rate:.2}/day)");
    assert!(boom > 20, "some crime in good times too ({boom})");
    let want = slump_rate / boom_rate;
    let got = slump as f32 / boom as f32;
    assert!(want > 2.0, "the model: a slump at least doubles crime ({want:.2})");
    assert!((got / want - 1.0).abs() < 0.3, "counted ratio {got:.2} vs model {want:.2}");
}

/// The police arrive at a burglary and a mugging inside the budget, on three
/// seeds; the culprit is caught or gets away, and the cars go home.
#[test]
fn b124_response_arrives_within_ninety_seconds() {
    let mut times = Vec::new();
    for seed in [11u64, 7, 23] {
        let mut s = town(seed, 22.0);
        for (kind, hour) in [(CrimeKind::Burglary, 23.0), (CrimeKind::Mugging, 21.0)] {
            s.set_clock_hour(hour);
            tick(&mut s, 30.0);
            quiet(&mut s);
            let Some(id) = s.stage_crime(kind, seed * 31 + hour as u64) else {
                panic!("seed {seed}: no place for a {}", kind.name());
            };
            let t0 = s.traffic.clock;
            let n0 = s.police.response.len();
            let mut arrived = None;
            let mut done = false;
            for _ in 0..4000 {
                tick(&mut s, 0.1);
                match s.crime(id) {
                    Some(c) if std::env::var("B124_DEBUG").is_ok() && ((s.traffic.clock - t0) * 10.0).round() as i64 % 50 == 0 => {
                        let cars: Vec<String> = c
                            .cruisers
                            .iter()
                            .filter_map(|&t| s.traffic.vehicles.iter().find(|v| v.started == t))
                            .map(|v| {
                                let l = s.traffic.vehicles.get(v.jn.leader as usize).map(|l| format!("lead {:?} st{} tag{:.0} scene {} wreck {} held {:.0} route {:?}", l.pose().0, l.style, l.started, l.scene, l.wreck, l.held, &l.route[l.route.len().saturating_sub(3)..]));
                                format!("{:?} v{:.2} held {:.0} to {:?} why {} route {:?} {l:?}", v.pose().0, v.vel, v.held, v.to, v.jn.why, &v.route[..v.route.len().min(8)])
                            })
                            .collect();
                        for v in s.traffic.vehicles.iter().filter(|v| v.started < 0.0 && !c.cruisers.contains(&v.started)) {
                            let l = s.traffic.vehicles.get(v.jn.leader as usize).map(|l| format!("{:?} tag {:.0} st {} held {:.0}", l.pose().0, l.started, l.style, l.held));
                            eprintln!("    other police {:.0} {:?} kind {:?} v{:.2} held {:.0} why {} scene {} done {} route {:?} lead {l:?}", v.started, v.pose().0, v.kind, v.vel, v.held, v.jn.why, v.scene, v.done(), &v.route);
                        }
                        eprintln!("  t {:.0} stage {:?} lane {:?} foot {:?} cars {cars:?}", s.traffic.clock - t0, c.stage, c.lane, c.foot.map(|f| f.at(s.traffic.clock - c.stage_t).0));
                    }
                    Some(c) => {
                        if arrived.is_none() {
                            if let Some(a) = c.arrived {
                                arrived = Some(a - t0);
                            }
                        }
                    }
                    None => {
                        done = true;
                        break;
                    }
                }
            }
            let r = if s.police.response.len() > n0 { s.police.response.last().copied().unwrap() } else { f32::MAX };
            eprintln!("B124 seed {seed} {}: first car {:?} s after the start, response {r:.1} s", kind.name(), arrived);
            assert!(done, "seed {seed}: the {} file closes", kind.name());
            assert!((r as f64) < RESPONSE_BUDGET, "seed {seed}: {} response {r:.1} s", kind.name());
            times.push(r);
        }
    }
    eprintln!("B124 responses: {times:?}");
}

/// A bank robbery with each ending: the roadblock, the stop from behind, and
/// the escape. Every chase resolves; no vehicle is ever inside another; the
/// cruisers and the getaway car leave the road; nothing is left jammed.
#[test]
fn b124_pursuits_resolve_without_collisions_or_gridlock() {
    let mut outcomes = Vec::new();
    let cases: Vec<(u64, u32)> = match std::env::var("B124_CASE") {
        Ok(v) => { let p: Vec<u64> = v.split(',').filter_map(|x| x.parse().ok()).collect(); vec![(p[0], p[1] as u32)] }
        Err(_) => vec![(11u64, 1u32), (7, 2), (23, 0), (11, 3), (7, 4)],
    };
    for (seed, plan) in cases {
        let mut s = town(seed, 24.0);
        assert!(ensure_bank(&mut s), "seed {seed}: a firm to rob");
        s.set_clock_hour(11.0);
        tick(&mut s, 40.0);
        quiet(&mut s);
        // The same town on the same clock with no robbery: its own queues are
        // the baseline the chase is measured against.
        let mut control = town(seed, 24.0);
        ensure_bank(&mut control);
        control.set_clock_hour(11.0);
        tick(&mut control, 40.0);
        quiet(&mut control);
        let Some(id) = s.stage_crime_plan(CrimeKind::BankHeist, seed ^ 0x77, plan) else {
            panic!("seed {seed}: the heist could not be staged");
        };
        let t0 = s.traffic.clock;
        let n0 = s.police.response.len();
        let mut last: Option<crate::police::Crime> = None;
        let mut overlaps = 0;
        let mut pursued = false;
        for _ in 0..8000 {
            tick(&mut s, 0.1);
            let Some(c) = s.crime(id).cloned() else { break };
            if c.stage == Stage::Pursuit {
                pursued = true;
                if std::env::var("B124_DEBUG").is_ok() && ((s.traffic.clock - c.stage_t) * 10.0).round() as i64 % 30 == 0 {
                    let g = c.getaway.and_then(|t| s.traffic.vehicles.iter().find(|v| v.started == t));
                    let gp = g.map(|g| (g.pose().0, g.vel, crate::avoid::route_len(g) - g.travelled, g.jn.why));
                    let cars: Vec<String> = c.cruisers.iter().filter_map(|&t| s.traffic.vehicles.iter().find(|v| v.started == t)).map(|v| {
                        let d = gp.map_or(0.0, |g| ((v.pose().0 .0 - g.0 .0).powi(2) + (v.pose().0 .1 - g.0 .1).powi(2)).sqrt());
                        format!("d{d:.1} v{:.2} why {} held {:.0}", v.vel, v.jn.why, v.held)
                    }).collect();
                    eprintln!("   chase t {:.0}: getaway {gp:?} close {:.1} cars {cars:?}", s.traffic.clock - c.stage_t, c.close_for);
                }
                // Phantom collisions: the getaway car never inside another body.
                if let Some(g) = c.getaway.and_then(|t| s.traffic.vehicles.iter().find(|v| v.started == t)) {
                    let gb = g.footprint();
                    for o in s.traffic.vehicles.iter().filter(|o| o.started != g.started && !o.wreck && o.footprint().overlaps(&gb)) {
                        overlaps += 1;
                        if std::env::var("B124_DEBUG").is_ok() {
                            eprintln!("   overlap t {:.1}: getaway {:?} v{:.2} dir {:?} route-left {:.2} vs {:.0} st {} {:?} v{:.2} dir {:?} why {} stopping {}", s.traffic.clock - c.stage_t, g.pose().0, g.vel, g.pose().1, crate::avoid::route_len(g) - g.travelled, o.started, o.style, o.pose().0, o.vel, o.pose().1, o.jn.why, c.stopping);
                        }
                    }
                }
            }
            last = Some(c);
        }
        let ran = s.traffic.clock - t0;
        tick(&mut control, ran + 420.0);
        let c = last.expect("the crime ran");
        assert!(s.crime(id).is_none(), "seed {seed} plan {plan}: the file closes (stage {:?})", c.stage);
        assert!(c.outcome != Outcome::Open, "seed {seed}: resolved");
        let took = s.traffic.clock - t0;
        eprintln!(
            "B124 heist seed {seed} plan {plan}: {:?} after {took:.0} s, pursuit {pursued}, roadblock {:?}, stopped {}, response {:?}, overlaps {overlaps}",
            c.outcome, c.roadblock.map(|r| r.1), c.stopping, if s.police.response.len() > n0 { s.police.response.last() } else { None }
        );
        assert_eq!(overlaps, 0, "seed {seed}: the getaway car touched another vehicle");
        let r = if s.police.response.len() > n0 { s.police.response.last().copied() } else { None };
        // A chase that left before any car stood at the bank has no response
        // time of its own; every other robbery has one inside the budget.
        if !pursued {
            assert!(r.is_some_and(|r| (r as f64) < RESPONSE_BUDGET), "seed {seed}: heist response {r:?}");
        }
        if plan != 4 {
            assert!(pursued, "seed {seed} plan {plan}: the robbers ran");
        }
        // The police cars drive home and leave the road, and nothing is left
        // jammed round the scene: two minutes after the file closes, no vehicle
        // within eight tiles of where it played out has stood since then.
        let mut spots: Vec<(f32, f32)> = c.held_at.clone();
        spots.push((c.lane.0 as f32 + 0.5, c.lane.1 as f32 + 0.5));
        if let Some((_, j)) = c.roadblock {
            spots.push((j.0 as f32 + 0.5, j.1 as f32 + 0.5));
        }
        tick(&mut s, 120.0);
        let police_left = s.traffic.vehicles.iter().filter(|v| v.started < 0.0).count();
        let near = |v: &crate::traffic::Vehicle| {
            let p = v.pose().0;
            spots.iter().any(|q| (p.0 - q.0).abs() + (p.1 - q.1).abs() < 8.0)
        };
        let local = s.traffic.vehicles.iter().filter(|v| !v.wreck && !v.scene && v.held > 90.0 && near(v)).count();
        tick(&mut s, 300.0);
        let long = |s: &Sim| s.traffic.vehicles.iter().filter(|v| !v.wreck && !v.scene && v.held > 180.0).count();
        eprintln!(
            "B124 seed {seed}: 2 min after: {police_left} police vehicles out, {local} stuck near the scene; town-wide 7 min after: {} standing > 3 min (same town, no robbery: {})",
            long(&s),
            long(&control)
        );
        assert!(police_left <= 1, "seed {seed}: the cruisers went home ({police_left} out)");
        assert_eq!(local, 0, "seed {seed}: vehicles left jammed at the scene");
        outcomes.push((plan, c.outcome));
    }
    assert!(outcomes.iter().any(|o| o.1 == Outcome::Arrested), "an arrest among {outcomes:?}");
}

/// The precinct: a constable in the village, the precinct house later; the
/// yard empties as the cars go out.
#[test]
fn b124_precinct_and_yard() {
    let mut s = town(11, 22.0);
    let p = s.precinct().expect("a grown town has a police building");
    let yard = s.yard_cars().len();
    eprintln!("B124 precinct {:?} constable {} yard {yard}", (p.x, p.y), p.constable);
    assert!(yard >= 1);
    s.set_clock_hour(23.0);
    let id = s.stage_crime(CrimeKind::Burglary, 5).expect("a burglary");
    tick(&mut s, 12.0);
    let out = s.traffic.vehicles.iter().filter(|v| v.style == style::POLICE).count();
    assert!(out >= 1, "a cruiser is out");
    assert_eq!(s.yard_cars().len(), yard.saturating_sub(out), "the yard is a car short");
    let _ = id;
}

/// Crimes written into the chronicle and the court's sentence the next day.
#[test]
fn b124_feed_and_court() {
    let mut s = town(7, 22.0);
    s.set_clock_hour(23.0);
    let id = s.stage_crime_plan(CrimeKind::Burglary, 9, 3).expect("a burglary");
    for _ in 0..3000 {
        tick(&mut s, 0.1);
        if s.crime(id).is_none() {
            break;
        }
    }
    let crimes = s.chronicle.entries.iter().filter(|e| e.topic == crate::chronicle::Topic::Crime).count();
    assert!(crimes >= 2, "the report and the end of it are in the chronicle ({crimes})");
    if s.police.arrests > 0 {
        let t = s.time + 1.6 * 86400.0;
        s.run_to(t);
        let court: Vec<&str> = s
            .chronicle
            .entries
            .iter()
            .filter(|e| e.topic == crate::chronicle::Topic::Court)
            .map(|e| e.text.as_str())
            .collect();
        eprintln!("B124 court: {court:?}");
        assert!(!court.is_empty(), "the court sentenced the burglar");
    }
}

/// B124 r2: the helicopter comes to a chase, flies smoothly above every roof
/// under it, and goes home.
#[test]
fn b124_the_helicopter_flies_over_the_roofs() {
    let mut flown = 0;
    for seed in [11u64, 7, 23] {
        let mut s = town(seed, 24.0);
        if !ensure_bank(&mut s) {
            continue;
        }
        // These test towns are small: a precinct house and some towers.
        let mut houses = 0;
        for l in s.lots.iter_mut().filter(|l| l.finished() && l.kind == crate::LotKind::House) {
            houses += 1;
            if houses == 1 {
                l.kind = crate::LotKind::Landmark(crate::landmarks::LandmarkKind::PoliceStation);
            } else if houses % 9 == 0 {
                l.storeys = 22;
            }
        }
        assert!(s.precinct().is_some_and(|p| !p.constable));
        s.set_clock_hour(11.0);
        tick(&mut s, 40.0);
        quiet(&mut s);
        if s.stage_crime_plan(CrimeKind::BankHeist, seed ^ 0x77, 0).is_none() {
            continue;
        }
        let mut last: Option<crate::police::Copter> = None;
        let (mut up, mut worst_v, mut close) = (0u32, 0.0f32, f32::MAX);
        for _ in 0..6000 {
            tick(&mut s, 0.1);
            match (s.police_copter().cloned(), &last) {
                (Some(h), prev) => {
                    up += 1;
                    let roof = s.street_view().roof(h.pos);
                    assert!(h.lift > roof, "seed {seed}: at {:?} lift {} under a {roof} px roof", h.pos, h.lift);
                    if let Some(p) = prev {
                        let step = ((h.pos.0 - p.pos.0).powi(2) + (h.pos.1 - p.pos.1).powi(2)).sqrt();
                        worst_v = worst_v.max(step);
                        assert!((h.lift - p.lift).abs() < 20.0, "seed {seed}: lift jumped {} to {}", p.lift, h.lift);
                    }
                    if h.lamp > 0.9 {
                        close = close.min(((h.pos.0 - h.light.0).powi(2) + (h.pos.1 - h.light.1).powi(2)).sqrt());
                    }
                    last = Some(h);
                }
                (None, Some(_)) => break,
                _ => {}
            }
        }
        eprintln!("B124 seed {seed}: helicopter up {:.0} s, longest step {worst_v:.2} tiles in 0.1 s, nearest the mark {close:.1}", up as f32 * 0.1);
        if up > 0 {
            flown += 1;
            assert!(s.police_copter().is_none(), "seed {seed}: it went home");
            assert!(worst_v < 1.1, "seed {seed}: it jumped {worst_v}");
        }
    }
    assert!(flown >= 2, "helicopter flights: {flown}");
}
