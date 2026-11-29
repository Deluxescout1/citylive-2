//! B252 (D209): every person has a real day. A visit lasts a real time for the
//! place and ends; nobody sits in a park all day; nobody appears on a lawn or
//! vanishes from one except at its edge (the gate their walk came in by).

use crate::dayplan::{self, Place, Where};
use crate::people::{Figure, Pose};
use crate::trips::{dwell_range, CAFE_DWELL, PARK_DWELL, SHOP_DWELL};
use crate::{LotKind, Pace, Sim};

/// A grown town (the little-lives suite's town).
fn town() -> Sim {
    let mut s = Sim::new(6, Pace::Month, 121, 121);
    s.run_to(30.0 * 86400.0);
    s.set_calendar_date(2026, 6, 10);
    s
}

/// The clock on a day with weekday `dow` (0 = Sunday) at `hour`, with the plans
/// made for that day.
fn at(s: &mut Sim, dow: i32, hour: f64) {
    let mut day = (s.time / 86400.0).floor() as i64 + 1;
    s.time = day as f64 * 86400.0;
    while s.week_day() != dow {
        day += 1;
        s.time = day as f64 * 86400.0;
    }
    s.time = day as f64 * 86400.0 + hour * 3600.0;
    s.refresh_plans();
}

/// Every stay at a venue in today's plans: (resident, park?, purpose, hours).
fn stays(s: &Sim) -> Vec<(usize, bool, dayplan::Purpose, f32)> {
    let world = crate::people::World { map: &s.map, lots: &s.lots, fields: &s.fields, seed: s.seed, motor: s.motor_traffic() };
    let venues = s.people.venues_for(&world);
    let mut out = Vec::new();
    for (id, pl) in s.people.plans.iter().enumerate() {
        let p = &s.people.list[id];
        let Some(home) = p.home else { continue };
        let n = pl.n as usize;
        for i in 0..n.saturating_sub(1) {
            let (t, u) = (&pl.trips[i], &pl.trips[i + 1]);
            let Place::Venue(k) = t.to else { continue };
            if u.from != t.to || venues.is_empty() {
                continue;
            }
            let anchor = if t.from == Place::Work { p.job.unwrap_or(home) } else { home };
            let park = venues[s.people.venue_index(anchor, k, id, venues.len())].park;
            let arrive = dayplan::trip_start(pl, i) + t.dur.max(0.02);
            let leave = dayplan::trip_start(pl, i + 1);
            out.push((id, park, t.purpose, leave - arrive));
        }
    }
    out
}

#[test]
fn nobody_stays_at_a_park_all_day() {
    let mut s = town();
    let mut parks = 0;
    let mut longest_park = 0.0f32;
    let mut all = 0;
    let mut shops = 0;
    for dow in [6, 0, 2] {
        at(&mut s, dow, 6.0);
        for (id, park, purpose, h) in stays(&s) {
            all += 1;
            let (_, hi) = dwell_range(purpose, park);
            assert!(h <= hi + 0.01, "resident {id} stays {h:.2} h at a {} for {purpose:?} (max {hi})", if park { "park" } else { "door" });
            // (B252 stage C: on a Saturday the market's square is a shop.)
            let market = dow == 6 && purpose == dayplan::Purpose::Shop;
            if matches!(purpose, dayplan::Purpose::Shop | dayplan::Purpose::Coffee | dayplan::Purpose::Lunch) && !market {
                assert!(!park, "resident {id} went to a park for {purpose:?}");
                shops += 1;
            }
            if park {
                parks += 1;
                longest_park = longest_park.max(h);
                assert!(h <= PARK_DWELL.1 + 0.01, "resident {id}: {h:.2} h in a park");
            }
        }
    }
    println!("B252 stays: {all} visits, {parks} to parks, {shops} to shop or cafe doors, longest park stay {longest_park:.2} h");
    assert!(parks > 20, "only {parks} park visits over three days");
    assert!(shops > 20, "only {shops} shop visits over three days");
    let _ = (SHOP_DWELL, CAFE_DWELL);
}

#[test]
fn the_dwell_ranges_are_the_briefs() {
    use dayplan::Purpose as P;
    assert_eq!(dwell_range(P::Leisure, true), (1.0 / 3.0, 2.0));
    assert_eq!(dwell_range(P::Shop, false), (5.0 / 60.0, 0.5));
    assert_eq!(dwell_range(P::Evening, false), (0.5, 1.5));
}

/// Is `(x, y)` inside a park or plaza, at least `margin` tiles from its edge?
fn deep_in_park(s: &Sim, x: f32, y: f32, margin: f32) -> bool {
    s.lots.iter().any(|l| {
        matches!(l.kind, LotKind::Park | LotKind::Landmark(crate::landmarks::LandmarkKind::Plaza))
            && x >= l.x as f32 + margin
            && y >= l.y as f32 + margin
            && x <= (l.x + l.w) as f32 - margin
            && y <= (l.y + l.h) as f32 - margin
    })
}

fn body(f: &Figure) -> bool {
    f.pose != Pose::Object && f.lift == 0
}

/// Somebody who is drawn in a park now and was nowhere near a second ago, or
/// the other way round: the pops (appearing) and blinks (vanishing).
fn pops(s: &mut Sim, from_h: f64, to_h: f64, dt: f64) -> (usize, usize, usize, Vec<String>) {
    let day0 = (s.time / 86400.0).floor() * 86400.0;
    let mut prev: Option<Vec<Figure>> = None;
    let (mut seen, mut appear, mut vanish) = (0, 0, 0);
    let mut notes = Vec::new();
    let mut kinds: std::collections::BTreeMap<String, usize> = Default::default();
    let mut t = day0 + from_h * 3600.0;
    // B252 stage C: a skater, a runner or a child at play moves at about
    // 3 m/s, 0.86 tiles a second, more than the 0.8-tile step this test allowed
    // (written for walkers at 1.4 m/s). A pop is a jump of several tiles; a fast
    // mover may cover 1.5 tiles (5 m/s, a sprint) between two samples.
    let reach = |f: &Figure| -> f32 { if matches!(f.pose, Pose::Run | Pose::Skate | Pose::Kick | Pose::Dribble | Pose::Play) { 1.5 } else { 0.8 } };
    let near = |a: &Figure, v: &[Figure]| v.iter().any(|b| body(b) && (a.x - b.x).abs() < reach(a).max(reach(b)) && (a.y - b.y).abs() < reach(a).max(reach(b)));
    while t < day0 + to_h * 3600.0 {
        s.time = t;
        let v = s.people_view();
        if let Some(p) = &prev {
            for f in v.iter().filter(|f| body(f) && deep_in_park(s, f.x, f.y, 1.0)) {
                seen += 1;
                if !near(f, p) {
                    appear += 1;
                    *kinds.entry(format!("appear {:?} {:?} child={}", f.pose, f.prop, f.child)).or_insert(0usize) += 1;
                    if notes.len() < 40 {
                        notes.push(format!("appear {:.0}s ({:.1},{:.1}) {:?} {:?}", t - day0, f.x, f.y, f.pose, f.prop));
                    }
                }
            }
            for f in p.iter().filter(|f| body(f) && deep_in_park(s, f.x, f.y, 1.0)) {
                if !near(f, &v) {
                    vanish += 1;
                    *kinds.entry(format!("vanish {:?} {:?} child={}", f.pose, f.prop, f.child)).or_insert(0usize) += 1;
                    if notes.len() < 40 {
                        notes.push(format!("vanish {:.0}s ({:.1},{:.1}) {:?} {:?}", t - day0, f.x, f.y, f.pose, f.prop));
                    }
                }
            }
        }
        prev = Some(v);
        t += dt;
    }
    for (k, n) in &kinds {
        notes.push(format!("{n:6} {k}"));
    }
    (seen, appear, vanish, notes)
}

#[test]
fn nobody_appears_or_vanishes_inside_a_park() {
    let mut s = town();
    at(&mut s, 6, 13.0);
    let (seen, appear, vanish, notes) = pops(&mut s, 13.0, 16.0, 1.0);
    println!("B252 park frames: {seen} figure-frames deep in a park, {appear} appeared, {vanish} vanished");
    for n in &notes {
        println!("  {n}");
    }
    assert!(seen > 2000, "the parks are empty on a Saturday afternoon ({seen})");
    // Was 1089 + 1093 before B252 (the football kids snapped round a pond, the
    // scripted crowd, unroutable visits). The residue (5 in 1.9 million on seed
    // 6) is listed in H252.
    assert!((appear + vanish) * 100_000 <= seen, "{appear} appeared and {vanish} vanished inside a park in {seen} figure-frames");
}

/// The park over a Saturday afternoon: people arrive, stay, leave (B252
/// acceptance). Counts the distinct park visitors by plan and the most present
/// at once.
#[test]
fn a_park_fills_and_empties_over_an_afternoon() {
    let mut s = town();
    at(&mut s, 6, 12.0);
    let mut by_hour = Vec::new();
    for q in 0..16 {
        let h = 12.0 + q as f32 * 0.5;
        let n = (0..s.people.list.len())
            .filter(|&id| matches!(s.people.resident_at(id, h), Some((Where::At(Place::Venue(_), _), _))))
            .count();
        by_hour.push((h, n));
    }
    println!("B252 at a venue by half hour: {by_hour:?}");
    assert!(by_hour.iter().any(|&(_, n)| n > 0));
}

#[test]
#[ignore]
fn diag_which_layer() {
    let mut s = town();
    at(&mut s, 6, 13.0);
    let l = s.lots.iter().find(|l| l.covers(74, 33)).map(|l| (l.kind, l.x, l.y, l.w, l.h));
    println!("lot at 74,33: {l:?}");
    let t = s.time;
    let hour = (t / 3600.0).rem_euclid(24.0);
    let world = crate::people::World { map: &s.map, lots: &s.lots, fields: &s.fields, seed: s.seed, motor: s.motor_traffic() };
    let mut v = Vec::new();
    s.people.view_planned_into(&world, hour, t, s.weekday(), &mut v);
    let pick = |v: &[Figure], name: &str| {
        let n = v.iter().filter(|f| f.child && f.pose == Pose::Play && (71.0..77.0).contains(&f.x) && (30.0..36.0).contains(&f.y)).count();
        println!("{name}: {n}");
    };
    pick(&v, "planned");
    let mut w = Vec::new();
    s.little_lives_into(hour, t, &mut w);
    pick(&w, "little");
    let mut w = Vec::new();
    s.weekly_figures(hour, t, &mut w);
    pick(&w, "weekly");
    let mut w = Vec::new();
    s.rooftop_figures_into(hour, t, &mut w);
    pick(&w, "roof");
    let all = s.people_view();
    pick(&all, "all");
}

#[test]
#[ignore]
fn diag_frame_pair() {
    let mut s = town();
    at(&mut s, 6, 13.0);
    let day0 = (s.time / 86400.0).floor() * 86400.0;
    let h0: f64 = std::env::var("B252_H").ok().and_then(|v| v.parse().ok()).unwrap_or(14.48);
    let cx: f32 = std::env::var("B252_X").ok().and_then(|v| v.parse().ok()).unwrap_or(74.8);
    let cy: f32 = std::env::var("B252_Y").ok().and_then(|v| v.parse().ok()).unwrap_or(31.6);
    for k in -2..3 {
        s.time = day0 + h0 * 3600.0 + k as f64;
        for f in s.people_view().iter().filter(|f| (f.x - cx).abs() < 2.5 && (f.y - cy).abs() < 2.0 && body(f)) {
            println!("{k} ALL ({:.2},{:.2}) {:?} {:?} child={} tone={} dir={}", f.x, f.y, f.pose, f.prop, f.child, f.tone, f.dir);
        }
        let hour = (s.time / 3600.0).rem_euclid(24.0);
        let world = crate::people::World { map: &s.map, lots: &s.lots, fields: &s.fields, seed: s.seed, motor: s.motor_traffic() };
        let mut v = Vec::new();
        s.people.view_planned_into(&world, hour, s.time, s.weekday(), &mut v);
        let mut w = Vec::new();
        s.little_lives_into(hour, s.time, &mut w);
        for (name, l) in [("plan", &v), ("ll", &w)] {
            for f in l.iter().filter(|f| (f.x - cx).abs() < 2.5 && (f.y - cy).abs() < 2.0 && body(f)) {
                println!("{k} {name} ({:.2},{:.2}) {:?} {:?} child={} tone={}", f.x, f.y, f.pose, f.prop, f.child, f.tone);
            }
        }
    }
}

#[test]
#[ignore]
fn diag_state_change() {
    let mut s = town();
    at(&mut s, 6, 13.0);
    let day0 = (s.time / 86400.0).floor() * 86400.0;
    let h0: f64 = std::env::var("B252_H").ok().and_then(|v| v.parse().ok()).unwrap_or(14.0);
    let (a, b) = ((h0 * 3600.0 + 1.0) / 3600.0, (h0 * 3600.0 + 2.0) / 3600.0);
    let _ = day0;
    for id in 0..s.people.list.len() {
        let (Some((wa, pa)), Some((wb, _))) = (s.people.resident_at(id, a as f32), s.people.resident_at(id, b as f32)) else { continue };
        let kind = |w: &Where| match w { Where::At(p, v) => format!("At {p:?} via {v:?}"), Where::Moving(i, f) => format!("Moving {i} {f:.3}") };
        let differ = std::mem::discriminant(&wa) != std::mem::discriminant(&wb)
            || matches!((&wa, &wb), (Where::Moving(i, _), Where::Moving(j, _)) if i != j);
        if differ {
            println!("id {id}: {} -> {}", kind(&wa), kind(&wb));
            for (i, t) in pa.as_slice().iter().enumerate() {
                println!("   trip {i}: dep {:.3} start {:.3} dur {:.3} {:?}->{:?} {:?} route {:x} turn {}", t.depart, dayplan::trip_start(pa, i), t.dur, t.from, t.to, t.purpose, t.route, t.turn);
            }
        }
    }
}

#[test]
#[ignore]
fn diag_lots_near() {
    let s = town();
    let x: f32 = std::env::var("B252_X").ok().and_then(|v| v.parse().ok()).unwrap_or(22.5);
    let y: f32 = std::env::var("B252_Y").ok().and_then(|v| v.parse().ok()).unwrap_or(90.8);
    for l in s.lots.iter().filter(|l| (l.x as f32 - 3.0..(l.x + l.w) as f32 + 3.0).contains(&x) && (l.y as f32 - 3.0..(l.y + l.h) as f32 + 3.0).contains(&y)) {
        println!("lot {:?} at {},{} {}x{} door {:?} finished {}", l.kind, l.x, l.y, l.w, l.h, crate::people::door_tile(l), l.finished());
    }
    let world = crate::people::World { map: &s.map, lots: &s.lots, fields: &s.fields, seed: s.seed, motor: s.motor_traffic() };
    for v in world.plan_venue_list().iter().filter(|v| (v.x - x).abs() < 4.0 && (v.y - y).abs() < 4.0) {
        println!("venue {:?}", v);
    }
}

/// B252 item 2: an office fills floor by floor in the morning: at the first
/// arrivals the lit panes are on the lower floors, and by mid-morning the upper
/// floors have caught up.
#[test]
fn offices_fill_floor_by_floor() {
    use crate::winlights::{plan, At, SLOTS};
    let mut s = town();
    at(&mut s, 2, 6.0);
    let towers: Vec<usize> = s
        .lots
        .iter()
        .enumerate()
        .filter(|(_, l)| l.finished() && matches!(l.kind, LotKind::Office | LotKind::Tower) && l.storeys >= 3)
        .map(|(i, _)| i)
        .collect();
    assert!(!towers.is_empty(), "no office of three storeys or more");
    // Mean floor (0 = ground .. 1 = top) of the lit panes, over all offices.
    let mean_floor = |s: &Sim, h: f64| -> (f32, u32) {
        let bits = plan(s, At::new(h, false));
        let (mut sum, mut n) = (0.0f32, 0u32);
        for &i in &towers {
            let floors = s.lots[i].storeys.max(1) as u32;
            let per = (SLOTS / floors).max(1);
            for j in 0..SLOTS {
                if bits[i] & (1 << j) != 0 {
                    sum += ((j / per).min(floors - 1)) as f32 / (floors - 1).max(1) as f32;
                    n += 1;
                }
            }
        }
        (if n > 0 { sum / n as f32 } else { 0.0 }, n)
    };
    let early = mean_floor(&s, 8.1);
    let late = mean_floor(&s, 10.5);
    println!("B252 offices: {} towers; lit panes at 08:06 {} (mean floor {:.2}), at 10:30 {} (mean floor {:.2})", towers.len(), early.1, early.0, late.1, late.0);
    assert!(late.1 > early.1, "the offices did not fill over the morning");
    assert!(early.0 < late.0, "the first panes lit are not the lower floors");
}

#[test]
#[ignore]
fn diag_village_evening() {
    let seed: u64 = std::env::var("B252_SEED").ok().and_then(|v| v.parse().ok()).unwrap_or(11);
    let mut s = Sim::new(seed, Pace::Month, 71, 71);
    s.run_to(3.0 * 86400.0);
    s.set_clock_hour(19.0);
    for l in s.lots.iter() { println!("lot {:?} finished {}", l.kind, l.finished()); }
    let world = crate::people::World { map: &s.map, lots: &s.lots, fields: &s.fields, seed: s.seed, motor: s.motor_traffic() };
    let venues = world.plan_venue_list();
    println!("living {} lots {} venues {} plans {} motor {}", s.people.living(), s.lots.len(), venues.len(), s.people.plans.len(), s.motor_traffic());
    let at_venue = (0..s.people.list.len()).filter(|&id| matches!(s.people.resident_at(id, 19.0), Some((Where::At(Place::Venue(_), _), _)))).count();
    let moving = (0..s.people.list.len()).filter(|&id| matches!(s.people.resident_at(id, 19.0), Some((Where::Moving(..), _)))).count();
    println!("at a venue at 19:00: {at_venue}, moving {moving}");
    let mut kinds: std::collections::BTreeMap<String, usize> = Default::default();
    for f in s.people_view() {
        *kinds.entry(format!("{:?} {:?}", f.pose, f.prop)).or_default() += 1;
    }
    println!("{kinds:?}");
}

/// B252: one body, one place: every trip in a plan starts where the trip
/// before it ended (home first).
#[test]
fn every_plan_is_one_unbroken_chain() {
    let mut s = town();
    let mut trips = 0;
    for dow in [6, 2] {
        at(&mut s, dow, 6.0);
        for (id, pl) in s.people.plans.iter().enumerate() {
            let mut here = Place::Home;
            let mut came: Option<(Place, dayplan::Purpose)> = None;
            for t in pl.as_slice() {
                assert_eq!(t.from, here, "resident {id}: a trip from {:?} while at {:?}", t.from, here);
                if let (Place::Venue(_), Some((origin, purpose))) = (here, came) {
                    assert_eq!((t.to, t.purpose), (origin, purpose), "resident {id}: left a venue for the wrong place");
                }
                came = if matches!(t.to, Place::Venue(_)) && t.from != t.to { Some((t.from, t.purpose)) } else { None };
                here = t.to;
                trips += 1;
            }
        }
    }
    assert!(trips > 1000, "{trips}");
}

#[test]
#[ignore]
fn diag_night_hand() {
    let mut s = Sim::new(3, Pace::Month, 71, 71);
    s.run_to(3.0 * 86400.0);
    for day in 3..=6 {
        for step in 0..(24 * 6) {
            let t = day as f64 * 86400.0 + step as f64 * 600.0;
            s.run_to(t);
            let hour = (s.time / 3600.0).rem_euclid(24.0);
            if !(hour >= 20.0 || hour < 5.5) {
                continue;
            }
            for f in s.people_view().iter().filter(|f| f.tone == 8 || f.tone == 9) {
                println!("day {day} {hour:.2}: ({:.1},{:.1}) {:?} {:?} lift {}", f.x, f.y, f.pose, f.prop, f.lift);
                if hour > 20.1 { continue; }
                for (id, p) in s.people.list.iter().enumerate() {
                    if matches!(p.job_kind, crate::people::JobKind::Construction | crate::people::JobKind::Sanitation) && p.alive() {
                        if let Some((w, pl)) = s.people.resident_at(id, hour as f32) {
                            if matches!(w, Where::At(Place::Work, _)) {
                                println!("  hand {id} at work; plan {:?}", pl.as_slice().iter().map(|t| (t.depart, t.from, t.to, t.purpose)).collect::<Vec<_>>());
                            }
                        }
                    }
                }
            }
        }
    }
}

/// B252: the cost of the people layer on a big city: people_view per frame at
/// Saturday 15:00 and weekday 08:00, and one sim day of ticks. Run with
/// --ignored --nocapture; compare with master.
#[test]
#[ignore]
fn b252_bench_people_view() {
    let mut s = crate::Sim::new(7, crate::Pace::Month, 160, 160);
    s.run_to(60.0 * 86400.0);
    println!("B252 bench: living {}", s.people.living());
    let mut v = Vec::new();
    for (label, dow, hour) in [("sat-15:00", 6, 15.0), ("wed-08:00", 3, 8.0), ("wed-19:00", 3, 19.0)] {
        let mut day = (s.time / 86400.0).floor() as i64 + 1;
        while ((day + 3).rem_euclid(7)) as i32 != dow { day += 1; }
        s.run_to(day as f64 * 86400.0 + hour * 3600.0);
        s.people_view_into(&mut v);
        let t0 = std::time::Instant::now();
        let n = 200;
        for k in 0..n {
            s.time += 1.0;
            let _ = k;
            s.people_view_into(&mut v);
        }
        let per = t0.elapsed().as_secs_f64() * 1000.0 / n as f64;
        println!("B252 bench {label}: people_view {per:.3} ms/frame, {} figures", v.len());
    }
    let t0 = std::time::Instant::now();
    let t = s.time;
    s.run_to(t + 86400.0);
    println!("B252 bench: one sim day of ticks {:.2} s", t0.elapsed().as_secs_f64());
}

/// B252: every park has its neighbourhood: on a Saturday nearly every park in
/// the city has visitors in the residents' plans (the leisure places are each
/// home's three nearest parks).
#[test]
fn nearly_every_park_has_visitors() {
    let mut s = town();
    at(&mut s, 6, 6.0);
    let world = crate::people::World { map: &s.map, lots: &s.lots, fields: &s.fields, seed: s.seed, motor: s.motor_traffic() };
    let venues = s.people.venues_for(&world);
    let mut visits = vec![0usize; venues.len()];
    for (id, pl) in s.people.plans.iter().enumerate() {
        let p = &s.people.list[id];
        let Some(home) = p.home else { continue };
        for t in pl.as_slice() {
            if let Place::Venue(k) = t.to {
                let anchor = if t.from == Place::Work { p.job.unwrap_or(home) } else { home };
                visits[s.people.venue_index(anchor, k, id, venues.len())] += 1;
            }
        }
    }
    let parks: Vec<usize> = (0..venues.len()).filter(|&i| venues[i].park).collect();
    let visited = parks.iter().filter(|&&i| visits[i] > 0).count();
    println!("B252 parks: {} of {} parks have visitors on a Saturday; per park {:?}", visited, parks.len(), parks.iter().map(|&i| visits[i]).collect::<Vec<_>>());
    assert!(visited * 10 >= parks.len() * 8, "{visited} of {} parks visited", parks.len());
}

/// B252 stage B: the parks a grown city has (sizes, kinds, area), for the
/// handback. `B252_CENSUS=seed,w,h,days`.
#[test]
#[ignore]
fn b252_park_census() {
    let spec = std::env::var("B252_CENSUS").unwrap_or_else(|_| "7,160,160,60".into());
    let v: Vec<i64> = spec.split(',').filter_map(|s| s.parse().ok()).collect();
    let mut s = crate::Sim::new(v[0] as u64, crate::Pace::Month, v[1] as i32, v[2] as i32);
    s.run_to(v[3] as f64 * 86400.0);
    let parks: Vec<_> = s.lots.iter().filter(|l| l.kind == LotKind::Park).collect();
    let area: i32 = parks.iter().map(|l| l.w * l.h).sum();
    println!(
        "B252 census {spec}: era {:?}, residents {}, open blocks {}, lots {}, parks {}, park tiles {}",
        s.era(),
        s.residents(),
        s.blocks.open.len(),
        s.lots.len(),
        parks.len(),
        area
    );
    let mut sizes: std::collections::BTreeMap<(i32, i32, u8), usize> = Default::default();
    for l in &parks {
        *sizes.entry((l.w.max(l.h), l.w.min(l.h), l.style)).or_default() += 1;
    }
    for ((a, b, st), n) in sizes {
        println!("  {a}x{b} kind {:?}: {n}", map::ParkKind::of_style(st));
    }
    for r in s.park_reserves() {
        let (x0, y0, x1, y1) = s.reserve_rect(r);
        let built = s.lots.iter().any(|l| l.kind == LotKind::Park && l.x == x0 && l.y == y0 && l.x + l.w - 1 == x1 && l.y + l.h - 1 == y1);
        let open = r.cells().filter(|c| s.blocks.open.contains(c)).count();
        println!("  reserve {r:?} tiles ({x0},{y0})-({x1},{y1}): {}", if built { "built" } else if open == 0 { "pending" } else { "dropped" });
    }
    let by_size = |z: map::parks::ParkSize| parks.iter().filter(|l| map::parks::park_size(l.w, l.h) == z).count();
    println!(
        "  pocket {}, neighbourhood {}, central {}",
        by_size(map::parks::ParkSize::Pocket),
        by_size(map::parks::ParkSize::Neighbourhood),
        by_size(map::parks::ParkSize::Central)
    );
}

/// B252 stage B: a grown city with neighbourhood parks and a central park
/// (seed 7, 160x160, day 60: seven neighbourhood parks and a 26x26 central).
fn big_park_city() -> Sim {
    let mut s = Sim::new(7, Pace::Month, 160, 160);
    s.run_to(60.0 * 86400.0);
    s.set_calendar_date(2026, 6, 10);
    s
}

/// B252 stage C: is a figure off the lawn on the feature its action belongs to?
fn in_its_place(lay: &map::parks::ParkLayout, lx: f32, ly: f32, pose: Pose) -> bool {
    use map::parks::FeatureKind as K;
    let Some(f) = lay.features.iter().find(|f| f.rect.contains(lx, ly, 0.1)) else { return false };
    match f.kind {
        K::Pitch { .. } => matches!(pose, Pose::Run | Pose::Kick | Pose::Stand),
        K::Basketball | K::HalfCourt => matches!(pose, Pose::Dribble | Pose::Throw),
        K::Tennis => pose == Pose::Racket,
        K::Playground => matches!(pose, Pose::Swing | Pose::Slide | Pose::Play),
        K::Square => matches!(pose, Pose::Skate | Pose::Busk | Pose::Dance | Pose::Clap | Pose::Sell),
        K::Allotments => false,
    }
}

/// B252 stage B: in a neighbourhood or central park, nobody stands or walks
/// in the pond, and nobody *stands* on a marked pitch or court, inside the
/// playground fence or in a tree (the layout's `standable`); visitors are
/// spread over the park, not knotted in its middle.
#[test]
fn big_park_visitors_stand_on_the_lawn() {
    let mut s = big_park_city();
    at(&mut s, 6, 13.0);
    let big: Vec<_> = s
        .lots
        .iter()
        .filter(|l| l.kind == LotKind::Park && map::parks::park_size(l.w, l.h) != map::parks::ParkSize::Pocket)
        .map(|l| (l.x, l.y, l.w, l.h, map::parks::park_layout(l.w, l.h, map::ParkKind::of_style(l.style))))
        .collect();
    assert!(big.len() >= 4, "only {} big parks", big.len());
    let day0 = (s.time / 86400.0).floor() * 86400.0;
    let (mut seen, mut wet, mut off, mut walk_wet) = (0usize, 0usize, 0usize, 0usize);
    let mut per_park = vec![0usize; big.len()];
    let mut quads = vec![[0usize; 4]; big.len()];
    let mut notes = Vec::new();
    let mut t = day0 + 13.0 * 3600.0;
    while t < day0 + 17.0 * 3600.0 {
        s.time = t;
        for f in s.people_view().into_iter().filter(body) {
            let Some(pi) = big.iter().position(|b| {
                f.x >= b.0 as f32 + 0.3 && f.y >= b.1 as f32 + 0.3 && f.x <= (b.0 + b.2) as f32 - 0.3 && f.y <= (b.1 + b.3) as f32 - 0.3
            }) else {
                continue;
            };
            let (bx, by, bw, bh, lay) = &big[pi];
            let (lx, ly) = (f.x - *bx as f32, f.y - *by as f32);
            seen += 1;
            per_park[pi] += 1;
            quads[pi][(lx > *bw as f32 * 0.5) as usize + 2 * (ly > *bh as f32 * 0.5) as usize] += 1;
            let in_pond = lay.pond.map_or(false, |(cx, cy, r)| (lx - cx).powi(2) + (ly - cy).powi(2) < r * r);
            if in_pond {
                if f.pose == Pose::Walk {
                    walk_wet += 1;
                } else {
                    wet += 1;
                }
                if notes.len() < 20 {
                    notes.push(format!("in pond {:.0}s ({:.1},{:.1}) {:?} {:?}", t - day0, f.x, f.y, f.pose, f.prop));
                }
            } else if f.pose != Pose::Walk
                && f.pose != Pose::Play
                // B252 stage C: a player on the pitch or court, a child on the
                // playground's kit, a skater or busker on the square is where
                // their activity is.
                && !in_its_place(lay, lx, ly, f.pose)
                // The edge row is a neighbour's door step or the gate (a
                // shopkeeper at the shop next door stands there).
                && lx > 0.6
                && ly > 0.6
                && lx < *bw as f32 - 0.6
                && ly < *bh as f32 - 0.6
                && !map::parks::standable(lay, lx, ly)
            {
                off += 1;
                if notes.len() < 20 {
                    notes.push(format!("off lawn {:.0}s ({:.1},{:.1}) {:?} {:?}", t - day0, f.x, f.y, f.pose, f.prop));
                }
            }
        }
        t += 60.0;
    }
    println!("B252 big parks: {seen} figure-minutes, {wet} standing in a pond, {walk_wet} walking in a pond, {off} standing off the lawn");
    for (i, b) in big.iter().enumerate() {
        println!("  park ({},{}) {}x{}: {} figure-minutes, quarters {:?}", b.0, b.1, b.2, b.3, per_park[i], quads[i]);
    }
    for n in &notes {
        println!("  {n}");
    }
    assert!(seen > 500, "the big parks are empty on a Saturday afternoon ({seen})");
    assert_eq!(wet + walk_wet, 0, "people in the pond");
    assert!(off * 200 <= seen, "{off} of {seen} standing off the lawn");
    // Spread: every busy park has people in at least three of its quarters.
    for (i, q) in quads.iter().enumerate() {
        if per_park[i] >= 200 {
            assert!(q.iter().filter(|&&n| n * 20 >= per_park[i]).count() >= 3, "park {i} is a knot: {q:?}");
        }
    }
}

#[test]
#[ignore]
fn diag_big_park_venues() {
    let mut s = big_park_city();
    at(&mut s, 6, 13.0);
    let world = crate::people::World { map: &s.map, lots: &s.lots, fields: &s.fields, seed: s.seed, motor: s.motor_traffic() };
    let venues = s.people.venues_for(&world);
    println!("venues {} (parks {})", venues.len(), venues.iter().filter(|v| v.park).count());
    for (i, v) in venues.iter().enumerate().filter(|(_, v)| v.span > 2.9) {
        let refs = s.people.near3.values().filter(|t| t[..3].contains(&(i as u8))).count();
        let visits = stays(&s).iter().filter(|_| true).count();
        println!("  venue {i} at ({:.1},{:.1}) span {:.1}: in {refs} blocks' nearest three ({visits} stays all)", v.x, v.y, v.span);
    }
    println!("blocks with a near3: {}", s.people.near3.len());
    let homes: Vec<_> = s.people.list.iter().filter_map(|p| p.home).filter(|h| h.0 >= 100 && h.1 >= 70 && h.1 <= 110).collect();
    println!("homes near the central park: {}", homes.len());
}

#[test]
#[ignore]
fn diag_edge_stander() {
    let mut s = big_park_city();
    at(&mut s, 6, 14.0);
    let t = s.time;
    let hour = (t / 3600.0).rem_euclid(24.0);
    let world = crate::people::World { map: &s.map, lots: &s.lots, fields: &s.fields, seed: s.seed, motor: s.motor_traffic() };
    let hit = |v: &[Figure]| v.iter().filter(|f| (f.x - 70.5).abs() < 0.3 && (f.y - 59.4).abs() < 0.3).map(|f| format!("{:?} {:?} ({:.2},{:.2})", f.pose, f.prop, f.x, f.y)).collect::<Vec<_>>();
    let mut v = Vec::new();
    s.people.view_planned_into(&world, hour, t, s.weekday(), &mut v);
    println!("planned: {:?}", hit(&v));
    let mut w = Vec::new();
    s.little_lives_into(hour, t, &mut w);
    println!("little: {:?}", hit(&w));
    let mut w = Vec::new();
    s.weekly_figures(hour, t, &mut w);
    println!("weekly: {:?}", hit(&w));
    let mut w = Vec::new();
    s.rooftop_figures_into(hour, t, &mut w);
    println!("roof: {:?}", hit(&w));
    println!("all: {:?}", hit(&s.people_view()));
    for l in s.lots.iter().filter(|l| l.covers(70, 59) || l.covers(70, 58)) {
        println!("lot {:?} ({},{}) {}x{}", l.kind, l.x, l.y, l.w, l.h);
    }
}

/// B252 stage B (D202, D205): a grown city plans and builds neighbourhood
/// parks and a central park at real sizes; none of them is planned across the
/// railway (seed 7's first plan put its central park over the line, where its
/// lot could never be staked); and a reloaded city plans the same parks.
#[test]
fn big_parks_are_planned_built_and_kept_off_the_railway() {
    let s = big_park_city();
    let parks: Vec<_> = s.lots.iter().filter(|l| l.kind == LotKind::Park).collect();
    let size = |z: map::parks::ParkSize| parks.iter().filter(|l| map::parks::park_size(l.w, l.h) == z).count();
    let (hood, central) = (size(map::parks::ParkSize::Neighbourhood), size(map::parks::ParkSize::Central));
    println!("B252 parks: {} lots, {hood} neighbourhood, {central} central, reserves {:?}", parks.len(), s.park_reserves());
    assert!(hood >= 4, "{hood} neighbourhood parks");
    assert!(central >= 1, "no central park");
    for r in s.park_reserves() {
        let (x0, y0, x1, y1) = s.reserve_rect(r);
        for y in y0..=y1 {
            for x in x0..=x1 {
                assert!(!s.on_rail_ground(x, y), "reserve {r:?} crosses the railway at ({x},{y})");
            }
        }
    }
    // A big park is one lot with no street through it.
    for l in parks.iter().filter(|l| map::parks::park_size(l.w, l.h) != map::parks::ParkSize::Pocket) {
        for y in l.y..l.y + l.h {
            for x in l.x..l.x + l.w {
                assert!(!s.map.at(x, y).kind.is_lane(), "a lane through the park at ({x},{y})");
            }
        }
    }
    // B252 stage C (the supervisor's stage-B answers 1 and 4): the blocks
    // just in front of a big park on screen stay low (a terrace's height), and
    // near a big park pocket greens are thinned (D202: fewer, bigger parks).
    let tall_in_front: Vec<_> = s
        .lots
        .iter()
        .filter(|l| l.kind != LotKind::Park && l.storeys > crate::blocks::FRONT_OF_PARK_STOREYS && s.in_front_of_big_park(l.x, l.y))
        .map(|l| (l.kind, l.x, l.y, l.storeys))
        .collect();
    println!("B252 tall in front of a big park: {tall_in_front:?}");
    assert!(tall_in_front.is_empty(), "tall buildings in front of a big park: {tall_in_front:?}");
    let pocket = |near: bool| {
        s.lots
            .iter()
            .filter(|l| l.kind == LotKind::Park && map::parks::park_size(l.w, l.h) == map::parks::ParkSize::Pocket)
            .filter(|l| {
                let c = s.blocks.cell_of(l.x, l.y);
                s.park_reserves().iter().any(|r| r.within(c, crate::blocks::POCKET_GREEN_REACH)) == near
            })
            .count()
    };
    println!("B252 pocket greens: {} near a big park, {} further out", pocket(true), pocket(false));
    let dir = std::path::PathBuf::from(std::env::var("CARGO_TARGET_DIR").unwrap_or_else(|_| std::env::temp_dir().to_string_lossy().into()))
        .join("b252-parks");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("parks.save");
    s.save(&path).unwrap();
    let back = Sim::load(&path).unwrap();
    let _ = std::fs::remove_file(&path);
    assert_eq!(back.park_reserves(), s.park_reserves(), "a reloaded city plans other parks");
}

#[test]
#[ignore]
fn diag_park_layers() {
    let mut s = big_park_city();
    at(&mut s, 6, 16.0);
    let t = s.time;
    let hour = (t / 3600.0).rem_euclid(24.0);
    let world = crate::people::World { map: &s.map, lots: &s.lots, fields: &s.fields, seed: s.seed, motor: s.motor_traffic() };
    for (x0, y0, n) in [(63.0f32, 59.0f32, 8.0f32), (99.0, 59.0, 8.0), (108.0, 77.0, 26.0)] {
        let inn = |v: &[Figure]| {
            let mut m: std::collections::BTreeMap<String, usize> = Default::default();
            for f in v.iter().filter(|f| body(f) && f.x >= x0 && f.y >= y0 && f.x < x0 + n && f.y < y0 + n) {
                *m.entry(format!("{:?}", f.pose)).or_default() += 1;
            }
            m
        };
        let mut v = Vec::new();
        s.people.view_planned_into(&world, hour, t, s.weekday(), &mut v);
        println!("park ({x0},{y0}) planned {:?}", inn(&v));
        let mut w = Vec::new();
        s.little_lives_into(hour, t, &mut w);
        println!("  little {:?}", inn(&w));
        let mut w = Vec::new();
        s.weekly_figures(hour, t, &mut w);
        println!("  weekly {:?}", inn(&w));
        println!("  all {:?}", inn(&s.people_view()));
        let at_venue = (0..s.people.list.len())
            .filter(|&id| matches!(s.people.resident_at(id, hour as f32), Some((Where::At(Place::Venue(_), _), _))))
            .count();
        println!("  residents at any venue: {at_venue} of {}", s.people.list.len());
    }
}

/// B252 stage C (D209): on a June Saturday afternoon the big parks are used:
/// football on the pitch, children on the swings and the slide, picnics and
/// sunbathers on the lawn, people on the benches and at the pond, and the
/// gardeners mowing. Every one of them is a resident on a planned visit or at
/// work (the view draws nobody else in a park).
#[test]
fn big_parks_have_play_rest_and_work() {
    let mut s = big_park_city();
    at(&mut s, 6, 13.0);
    let big: Vec<_> = s
        .lots
        .iter()
        .filter(|l| l.kind == LotKind::Park && map::parks::park_size(l.w, l.h) != map::parks::ParkSize::Pocket)
        .map(|l| (l.x as f32, l.y as f32, (l.x + l.w) as f32, (l.y + l.h) as f32))
        .collect();
    let day0 = (s.time / 86400.0).floor() * 86400.0;
    let mut poses: std::collections::BTreeMap<String, usize> = Default::default();
    let mut t = day0 + 13.0 * 3600.0;
    while t < day0 + 18.0 * 3600.0 {
        s.time = t;
        for f in s.people_view() {
            if big.iter().any(|b| f.x >= b.0 && f.y >= b.1 && f.x < b.2 && f.y < b.3) {
                let k = if f.pose == Pose::Object { format!("{:?}", f.prop) } else { format!("{:?}", f.pose) };
                *poses.entry(k).or_default() += 1;
            }
        }
        t += 300.0;
    }
    println!("B252 stage C big-park poses 13:00-18:00: {poses:?}");
    for want in ["Kick", "Run", "Swing", "Slide", "Racket", "Picnic", "Lie", "Sit", "Feed", "Busk"] {
        assert!(poses.get(want).copied().unwrap_or(0) > 0, "nobody seen doing {want}: {poses:?}");
    }
    let play: usize = ["Kick", "Run", "Swing", "Slide", "Dribble", "Throw", "Racket", "Skate", "Play", "Dance"].iter().map(|k| poses.get(*k).copied().unwrap_or(0)).sum();
    let total: usize = poses.values().sum();
    // B307 (supervisor): 9 % for v0.4.0. The merged town's big parks are a
    // third busier and play is held by the pitches and courts; the lawn
    // kickabout activity (new brief, v0.5.0) raises this back to 10 %.
    assert!(play * 100 >= total * 9, "only {play} of {total} figure-samples at play");
}

/// B252 stage C: on a dry June weekday morning the park gardeners (residents
/// with a park job) mow the big parks' lawns and sweep their paths.
#[test]
fn the_park_gardeners_mow_and_sweep_on_a_weekday() {
    let mut s = big_park_city();
    at(&mut s, 3, 9.0);
    s.people.wet = false;
    let big: Vec<_> = s
        .lots
        .iter()
        .filter(|l| l.kind == LotKind::Park && map::parks::park_size(l.w, l.h) != map::parks::ParkSize::Pocket)
        .map(|l| (l.x as f32, l.y as f32, (l.x + l.w) as f32, (l.y + l.h) as f32))
        .collect();
    let day0 = (s.time / 86400.0).floor() * 86400.0;
    let (mut mow, mut sweep) = (0, 0);
    let mut t = day0 + 9.0 * 3600.0;
    while t < day0 + 12.0 * 3600.0 {
        s.time = t;
        for f in s.people_view() {
            if big.iter().any(|b| f.x >= b.0 && f.y >= b.1 && f.x < b.2 && f.y < b.3) {
                mow += (f.pose == Pose::Mow) as usize;
                sweep += (f.pose == Pose::Sweep) as usize;
            }
        }
        t += 300.0;
    }
    let doors: Vec<_> = s.lots.iter().filter(|l| l.kind == LotKind::Park && map::parks::park_size(l.w, l.h) != map::parks::ParkSize::Pocket).map(|l| crate::people::door_tile(l)).collect();
    let keepers: Vec<usize> = s.people.list.iter().enumerate().filter(|(_, p)| p.job_kind == crate::people::JobKind::Sanitation && p.job.map_or(false, |j| doors.contains(&j))).map(|(i, _)| i).collect();
    println!("B252 gardeners: {} big parks, {} gardeners", doors.len(), keepers.len());
    println!("B252 gardeners: {mow} mowing, {sweep} sweeping (figure-samples)");
    assert!(mow > 0 && sweep > 0, "mow {mow} sweep {sweep}");
}

// --- stage C: friend visits, owned crowds, shop counters ------------------------

/// Every friend's visit in today's plans: (visitor, host, arrive, leave).
fn visits(s: &Sim) -> Vec<(usize, u32, f32, f32)> {
    let mut out = Vec::new();
    for (id, pl) in s.people.plans.iter().enumerate() {
        let n = pl.n as usize;
        for i in 0..n.saturating_sub(1) {
            let (t, u) = (&pl.trips[i], &pl.trips[i + 1]);
            let Place::Friend(h) = t.to else { continue };
            assert_eq!(u.from, t.to, "resident {id}: the trip after a visit leaves the friend's");
            let arrive = dayplan::trip_start(pl, i) + t.dur.max(0.02);
            out.push((id, h, arrive, dayplan::trip_start(pl, i + 1)));
        }
    }
    out
}

#[test]
fn friends_visit_a_real_home_and_the_host_is_in() {
    let mut s = town();
    let mut total = 0;
    let mut checked = 0;
    for dow in [6, 0, 3] {
        at(&mut s, dow, 6.0);
        let v = visits(&s);
        assert!(!v.is_empty(), "nobody visits a friend on day {dow}");
        for &(id, h, a, b) in &v {
            total += 1;
            let (p, q) = (&s.people.list[id], &s.people.list[h as usize]);
            assert_ne!(p.home, q.home, "resident {id} visits their own house");
            assert!(q.home.is_some() && q.kind != crate::people::AgeGroup::Child, "host {h} is a grown-up with a home");
            // A real visit length (a friend: half an hour to ninety minutes).
            assert!(b - a <= CAFE_DWELL.1 + 0.01, "resident {id} stays {:.2} h at a friend's", b - a);
            // The host is in for the whole visit, and the visitor is indoors.
            let mut t = a + 0.02;
            while t < b - 0.02 {
                assert!(
                    matches!(s.people.resident_at(h as usize, t), Some((Where::At(Place::Home, _), _))),
                    "host {h} is out at {t:.2} while {id} visits ({a:.2}-{b:.2})"
                );
                assert!(matches!(s.people.resident_at(id, t), Some((Where::At(Place::Friend(x), _), _)) if x == h));
                t += 0.1;
            }
            checked += 1;
        }
        // The host's windows show company while a guest is in.
        if let Some(&(_, h, a, b)) = v.iter().find(|x| x.3 - x.2 > 0.2) {
            let hour = (a + b) as f64 * 0.5;
            let home = s.people.list[h as usize].home.unwrap();
            let c = s.window_company(hour);
            let li = s.lots.iter().position(|l| crate::people::door_tile(l) == home);
            if let Some(li) = li {
                assert!(c[li].1 > 0, "host {h}'s lot shows no guest at {hour:.2}");
            }
        }
    }
    println!("B252c friend visits: {total} over Sat/Sun/Wed, all hosts in, {checked} checked");
}

#[test]
fn the_work_seen_outdoors_is_done_by_residents_at_work() {
    let mut s = town();
    let mut couriers = 0;
    let mut stalls = 0;
    for (dow, hours) in [(3, [9.5, 10.6, 11.4, 14.2, 16.0]), (6, [8.0, 10.0, 11.5, 12.9, 13.5])] {
        for h in hours {
            at(&mut s, dow, h);
            for st in s.delivery_stops(h, s.time) {
                let id = st.who.expect("a delivery round with no courier") as usize;
                assert!(
                    matches!(s.people.resident_at(id, h as f32), Some((Where::At(Place::Work, _), _))),
                    "courier {id} is not at work at {h}"
                );
                assert!(s.people.resident_figure(
                    &crate::people::World { map: &s.map, lots: &s.lots, fields: &s.fields, seed: s.seed, motor: s.motor_traffic() },
                    id, h, s.time, dow as f64).is_none(), "courier {id} is also drawn as themselves");
                couriers += 1;
            }
            // Market stalls: each stall's keeper stands behind it; a stall is
            // never put up without one, and every keeper is a resident's coat.
            let figs = s.weekly_figure_list(h, s.time);
            let st = figs.iter().filter(|f| f.prop == crate::people::Prop::Stall).count();
            stalls += st;
        }
    }
    println!("B252c owned work: {couriers} courier rounds checked, {stalls} stall-frames");
    assert!(couriers > 0, "no delivery rounds at all");
}

/// B252 stage D: the bin crew walk behind their lorry only when residents of
/// the trade are at work (two at most a lorry), and the children at a drive's
/// hoop are that house's own children, at home by their plans.
#[test]
fn the_bin_crew_and_the_hoop_kids_are_residents() {
    let mut s = town();
    let mut crew = 0;
    for dow in 1..6 {
        for h in [7.0, 8.5, 10.0, 12.0] {
            at(&mut s, dow, h);
            let figs = s.weekly_figure_list(h, s.time);
            let mut lorries = Vec::new();
            s.weekly_vehicles_into(&mut lorries);
            let n_lorries = lorries.iter().filter(|v| v.style == crate::traffic::style::BIN_LORRY).count();
            let n = figs.iter().filter(|f| f.tone == 8 && f.pose == Pose::Walk && !f.child).count();
            assert!(n <= 2 * n_lorries, "{n} crew for {n_lorries} lorries at {dow} {h}");
            crew += n;
        }
    }
    let mut hoop_kids = 0;
    for (dow, h) in [(6, 11.0), (6, 16.0), (6, 17.5), (2, 16.5), (3, 17.5), (0, 15.0), (0, 17.0)] {
        at(&mut s, dow, h);
        let mut v = Vec::new();
        s.little_lives_into(h, s.time, &mut v);
        for hoop in v.iter().filter(|f| f.prop == crate::people::Prop::Hoop) {
            let near = v.iter().filter(|f| f.child && (f.x - hoop.x).abs() < 1.6 && (f.y - hoop.y).abs() < 1.6).count();
            let door = s.lots.iter().filter(|l| matches!(l.kind, LotKind::House | LotKind::Townhouse)).map(crate::people::door_tile).find(|d| (d.0 as f32 + 0.5 - hoop.x).abs() < 1.6 && (d.1 as f32 + 0.5 - hoop.y).abs() < 1.6);
            let home = door.map_or(0, |d| s.people.kids_at_home_of(d, h as f32, 2).len());
            assert!(near <= home, "{near} children at a hoop whose house has {home} in at {dow} {h}");
            hoop_kids += near;
        }
    }
    println!("B252d: {crew} bin-crew figure-samples, {hoop_kids} children at hoops");
    assert!(crew > 0, "no bin crew all week");
    assert!(hoop_kids > 0, "nobody at a hoop all week");
}

#[test]
fn shops_have_customers_inside_by_the_plans() {
    let mut s = town();
    at(&mut s, 6, 11.0);
    let c = s.window_company(11.0);
    let shops: usize = s
        .lots
        .iter()
        .zip(c.iter())
        .filter(|(l, x)| matches!(l.kind, LotKind::Shop | LotKind::Store) && x.0 > 0)
        .count();
    let inside: u32 = c.iter().map(|x| x.0 as u32).sum();
    println!("B252c Saturday 11:00: {inside} customers inside {shops} shops");
    assert!(shops > 0, "no shop has a customer on a Saturday morning");
}

#[test]
#[ignore]
fn diag_street_walkers_by_source() {
    let mut s = crate::Sim::new(7, Pace::Month, 71, 71);
    s.run_to(16.0 * 86400.0);
    for hour in [9.5, 12.25, 14.5, 20.0] {
        s.set_clock_hour(hour);
        let v = s.people_view();
        let walk = v.iter().filter(|f| f.pose == Pose::Walk).count();
        let stops = s.delivery_stops(hour, s.time);
        let pool: Vec<usize> = s.people.duty.iter().map(|v| v.len()).collect();
        println!("{hour}: {walk} walkers of {} figures, {} living; {} delivery stops; duty pools {pool:?}; wd {}", v.len(), s.people.living(), stops.len(), s.week_day());
    }
}

#[test]
#[ignore]
fn diag_park_pops() {
    let mut s = town();
    at(&mut s, 6, 13.0);
    let day0 = (s.time / 86400.0).floor() * 86400.0;
    let (cx, cy, t0, t1): (f32, f32, f64, f64) = std::env::var("B252_DIAG")
        .ok()
        .and_then(|v| {
            let q: Vec<f64> = v.split(',').filter_map(|x| x.parse().ok()).collect();
            (q.len() == 4).then(|| (q[0] as f32, q[1] as f32, q[2], q[3]))
        })
        .unwrap_or((82.0, 45.0, 49008.0, 49022.0));
    let mut t = t0;
    while t <= t1 {
        s.time = day0 + t;
        let v = s.people_view();
        let near: Vec<String> = v
            .iter()
            .filter(|f| body(f) && (f.x - cx).abs() < 4.0 && (f.y - cy).abs() < 4.0)
            .map(|f| format!("({:.1},{:.1}) {:?} {:?} tone {} dir {}", f.x, f.y, f.pose, f.prop, f.tone, f.dir))
            .collect();
        println!("{t}: {}", near.join(" | "));
        t += 1.0;
    }
}
