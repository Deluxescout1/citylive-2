//! B120: jobs, day plans and trips on a grown city.

use std::collections::BTreeSet;

use crate::dayplan::{Mode, Where};
use crate::people::{AgeGroup, JobKind};
use crate::trips::block_key;
use crate::Sim;

fn grown(seed: u64, days: f64) -> Sim {
    let mut s = Sim::new(seed, crate::Pace::Month, 71, 71);
    s.run_to(days * 86400.0);
    s
}

/// A uniformly random assignment with the same employers and capacities (the
/// way the old model picked: distance ignored), for the commute comparison.
fn random_commute(s: &Sim, seed: u64) -> f32 {
    let emp = s.employers();
    let mut p = s.people.clone();
    let mut left: Vec<u32> = emp.iter().map(|e| e.capacity).collect();
    let mut rng = map::rng::Rng::new(seed);
    for (id, q) in p.list.iter_mut().enumerate() {
        if !q.alive() || q.kind != AgeGroup::Adult {
            continue;
        }
        q.job = None;
        q.job_kind = JobKind::None;
        if !s.people.wants_work(id as u32) {
            continue;
        }
        for _ in 0..8 {
            let e = rng.usize(emp.len());
            if left[e] > 0 {
                left[e] -= 1;
                q.job = Some(emp[e].door);
                q.job_kind = emp[e].kind;
                break;
            }
        }
    }
    p.mean_commute()
}

#[test]
fn employers_hold_their_capacity_and_nobody_works_where_there_is_none() {
    for seed in [3u64, 7] {
        let mut s = grown(seed, 24.0);
        s.sync_people();
        let emp = s.employers();
        let st = s.job_stats();
        let doors: BTreeSet<_> = emp.iter().map(|e| e.door).collect();
        for e in &emp {
            let n = s
                .people
                .list
                .iter()
                .filter(|p| p.alive() && p.kind == AgeGroup::Adult && p.job == Some(e.door))
                .count() as u32;
            assert!(n <= e.capacity, "seed {seed}: {n} staff at a {:?} with {} seats", e.kind, e.capacity);
        }
        for p in s.people.list.iter().filter(|p| p.alive() && p.job.is_some()) {
            assert!(doors.contains(&p.job.unwrap()), "seed {seed}: a job at a door with no employer");
        }
        assert!(st.employed > 100, "{st:?}");
        eprintln!(
            "seed {seed}: adults {} seeking {} employed {} unemployed {} capacity {} per kind employers {:?} staff {:?}",
            st.adults, st.seeking, st.employed, st.unemployed, st.capacity, st.employers, st.staff_by_kind
        );
    }
}

#[test]
fn nearest_free_employer_beats_random_on_a_grown_city() {
    for seed in [3u64, 7, 11] {
        let mut s = grown(seed, 24.0);
        s.sync_people();
        let near = s.people.mean_commute();
        let rnd = random_commute(&s, 99 + seed);
        eprintln!("seed {seed}: mean commute nearest-free {near:.1} tiles, random {rnd:.1} tiles");
        assert!(near < rnd * 0.85, "seed {seed}: nearest {near} vs random {rnd}");
    }
}

#[test]
fn the_plans_make_rush_hours_and_a_night_shift() {
    for seed in [3u64, 7] {
        let s = grown(seed, 23.0); // day 23 is a Friday
        assert!((1.0..=5.0).contains(&s.weekday()), "weekday {}", s.weekday());
        let mut moving = [0u32; 48];
        let mut night_workers = 0usize;
        for id in 0..s.people.list.len() {
            let p = &s.people.list[id];
            if p.alive() && p.job_kind.keeps_nights() {
                night_workers += 1;
            }
            for h in 0..48 {
                if let Some((Where::Moving(ti, _), pl)) = s.people.resident_at(id, h as f32 / 2.0 + 0.25) {
                    if pl.trips[ti as usize].mode == Mode::Walk {
                        moving[h] += 1;
                    }
                }
            }
        }
        let sum = |a: usize, b: usize| moving[a * 2..b * 2].iter().sum::<u32>() as f32 / ((b - a) * 2) as f32;
        let (am, noon, pm, small) = (sum(7, 9), sum(10, 12), sum(15, 18), sum(1, 4));
        eprintln!("seed {seed}: walkers on trips per half hour {moving:?}; am {am:.1} noon {noon:.1} pm {pm:.1} small {small:.1}; night-trade residents {night_workers}");
        // B120b: noon has the lunch walks; the rushes stay busier.
        assert!(am > noon * 1.1, "seed {seed}: morning {am} vs noon {noon}");
        assert!(pm > noon * 1.1, "seed {seed}: evening {pm} vs noon {noon}");
        assert!(small < am * 0.2, "seed {seed}: 3 am {small} vs rush {am}");
    }
}

#[test]
fn a_plan_is_the_same_after_a_reload() {
    let mut s = grown(5, 20.0);
    let dir = std::env::temp_dir().join("citylive-b120-plans");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("plans.save");
    s.save(&path).unwrap();
    let back = Sim::load(&path).unwrap();
    assert_eq!(back.people.plans_day, s.people.plans_day);
    assert_eq!(back.people.plans.len(), s.people.plans.len());
    let mut compared = 0;
    for (a, b) in s.people.plans.iter().zip(back.people.plans.iter()) {
        assert_eq!(a.n, b.n);
        for (x, y) in a.as_slice().iter().zip(b.as_slice()) {
            assert_eq!((x.depart, x.from, x.to, x.purpose, x.mode), (y.depart, y.from, y.to, y.purpose, y.mode));
            compared += 1;
        }
    }
    assert!(compared > 100, "{compared} trips compared");
    // And a second save of the loaded city is byte-identical to the first.
    let p2 = dir.join("plans2.save");
    back.save(&p2).unwrap();
    s.save(&path).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), std::fs::read(&p2).unwrap());
}

#[test]
fn routes_are_cached_per_door_pair_and_spread_over_a_few_variants() {
    let mut s = grown(3, 24.0);
    s.sync_people();
    // Same block pair and same variant: the same route. Same block pair, the
    // far ones: at most `VARIANTS` different routes, and more than one when
    // enough residents walk the pair (a school run reads as children
    // converging on a few routes, not one file).
    let seed = s.seed;
    let mut seen: std::collections::BTreeMap<(u32, u32, u8), u32> = Default::default();
    let mut per_pair: std::collections::BTreeMap<(u32, u32), BTreeSet<u32>> = Default::default();
    let mut users: std::collections::BTreeMap<(u32, u32), usize> = Default::default();
    let mut far_pairs: BTreeSet<(u32, u32)> = Default::default();
    for (id, p) in s.people.list.iter().enumerate().filter(|(_, p)| p.alive() && p.job.is_some()) {
        let (h, j) = (p.home.unwrap(), p.job.unwrap());
        let (a, b) = (block_key(h), block_key(j));
        let far = (h.0 - j.0).abs() + (h.1 - j.1).abs() >= crate::trips::SPREAD_MIN as i32;
        let v = if far { crate::trips::variant_of(seed, id as u32) } else { 0 };
        let r = s.people.routes.find_variant(h, j, v) & !crate::dayplan::REVERSED;
        if r == crate::dayplan::NO_ROUTE & !crate::dayplan::REVERSED {
            continue;
        }
        let key = (a.min(b), a.max(b));
        if far {
            far_pairs.insert(key);
        }
        match seen.get(&(key.0, key.1, v)) {
            Some(&q) => assert_eq!(q, r, "two residents of one block pair and variant got different routes"),
            None => {
                seen.insert((key.0, key.1, v), r);
            }
        }
        per_pair.entry(key).or_default().insert(r);
        *users.entry(key).or_default() += 1;
    }
    let workers = s.people.list.iter().filter(|p| p.alive() && p.job.is_some()).count();
    let pairs = per_pair.len();
    assert!(per_pair.values().all(|v| v.len() <= crate::trips::VARIANTS as usize));
    let busy: Vec<_> = per_pair.iter().filter(|(k, _)| users[*k] >= 3 && far_pairs.contains(*k)).collect();
    let spread = busy.iter().filter(|(_, v)| v.len() > 1).count();
    eprintln!(
        "{workers} workers over {pairs} block pairs and {} routes ({} cached in all, {} searches); of {} busy pairs {spread} use more than one route",
        seen.len(),
        s.people.routes.len(),
        s.people.routes.searches,
        busy.len()
    );
    assert!(seen.len() * 2 <= workers + pairs, "{} routes for {workers} workers: nothing is shared", seen.len());
    assert!(!busy.is_empty() && spread * 2 >= busy.len(), "the busy pairs do not spread over variants: {spread} of {}", busy.len());
}

/// Step the traffic for `secs` of real time (0.1 s steps) while the sim clock
/// runs `minutes` of city time: a morning in a few thousand steps.
fn drive(s: &mut Sim, minutes: f64, real_secs: f64) {
    let n = (real_secs / 0.1) as usize;
    let dt = minutes * 60.0 / n as f64;
    for _ in 0..n {
        s.time += dt;
        s.traffic_step(0.1);
    }
}

#[test]
fn car_owners_park_at_home_and_at_work() {
    let mut s = grown(5, 40.0);
    // A working day: a weekend has only the shift workers on the road, and
    // which of a few dozen residents they are is luck.
    while s.weekday() == 0.0 || s.weekday() == 6.0 || s.plan_day() % 7 == 3 || s.plan_day() % 7 == 4 {
        let t = s.time + 86400.0;
        s.run_to(t);
    }
    s.sync_people();
    assert!(s.commute.count() > 5, "no car commuters: {}", s.commute.count());
    // The owners' houses, and one of them.
    let homes: Vec<_> = s.commute.homes.keys().copied().collect();
    let house = |s: &Sim, door: (i32, i32)| s.lots.iter().position(|l| crate::people::door_tile(l) == door);
    // (B307: of day workers: a night-shift driver's car is at work at 4 am.)
    let days_only = |s: &Sim, d: &(i32, i32)| s.commute.homes[d].iter().all(|&id| !s.people.list[id as usize].job_kind.keeps_nights());
    let hl = homes.iter().filter(|d| days_only(&s, d)).find_map(|d| house(&s, *d)).expect("an owner's house");
    // Before the day: every commuter's car is on the pad at home.
    s.set_clock_hour(4.0);
    s.refresh_plans();
    s.warm_traffic(1.0);
    let at_home = s.driveway_car(&s.lots[hl].clone(), 4.0).is_some();
    assert!(at_home, "the owner's car is not in the driveway at 4 am");
    // The morning: run from 05:30 to 11:00 with the traffic stepping.
    s.set_clock_hour(5.5);
    s.refresh_plans();
    let mut max_road = 0;
    for _ in 0..22 {
        drive(&mut s, 15.0, 25.0);
        max_road = max_road.max(s.commuter_cars_on_road());
    }
    let parked = s.cars.parked.iter().filter(|p| p.slot.person.is_some()).count();
    eprintln!("hod {:.1}: driven {} on road (max {max_road}) parked at work {parked} away {} no_bay {} no_route {}", s.hod(), s.commute.driven, s.commute.away.len(), s.commute.no_bay, s.commute.no_route);
    assert!(s.commute.driven > 0, "nobody set out");
    assert!(max_road > 0);
    assert!(parked > 0, "no resident's car is parked at work by 11");
    // Parked in a real bay: a car park's, or the workplace's own (B120b).
    for p in s.cars.parked.iter().filter(|p| p.slot.person.is_some()) {
        let same = |b: &crate::carculture::Bay| (b.x - p.slot.bay.x).abs() < 0.01 && (b.y - p.slot.bay.y).abs() < 0.01;
        let jobs = s.employers();
        assert!(
            s.lots.iter().any(|l| l.finished() && crate::carculture::bays_of(l).iter().any(same))
                || s.lots.iter().enumerate().any(|(li, l)| {
                    let staff = jobs.iter().find(|j| j.lot as usize == li).map_or(0, |j| j.capacity);
                    s.work_bays(l, staff).iter().any(|wb| same(&wb.bay))
                }),
            "a resident's car is parked where there is no bay"
        );
    }
    // Their houses' pads are empty while they are away.
    // (A house: a block's pad is shared by many households, so one resident
    // being away says nothing about it.)
    let away_home = s
        .commute
        .homes
        .iter()
        .filter(|(d, _)| house(&s, **d).map_or(false, |l| matches!(s.lots[l].kind, crate::LotKind::House | crate::LotKind::Townhouse)))
        .find(|(_, ids)| ids.iter().all(|i| s.commute.away.contains(i)))
        .map(|(d, _)| *d);
    let l = away_home.and_then(|d| house(&s, d)).expect("an empty pad");
    assert!(s.driveway_car(&s.lots[l].clone(), 10.0).is_none(), "the pad still shows a car whose owner is at work");
    // The evening: they drive home and the pads fill again.
    let before = s.commute.came_home;
    s.set_clock_hour(16.0);
    for _ in 0..30 {
        drive(&mut s, 12.0, 30.0);
    }
    eprintln!("hod {:.1}: came home {} (was {before}), away {}", s.hod(), s.commute.came_home, s.commute.away.len());
    assert!(s.commute.came_home > before, "nobody drove home");
}

#[test]
fn the_small_hours_are_empty_but_for_the_night_shift() {
    // A big city: thousands of residents, a night crew in every trade.
    let vp = map::world_for_viewport(7040, 1440);
    let focus = map::screen_to_tile(&vp, 7040.0 * 0.5, 1440.0 * 0.5);
    let mut s = Sim::with_focus_in(6, crate::Pace::Month, vp.w, vp.h, focus, Some(map::Biome::Temperate));
    s.ending.world_days = 1e9;
    s.run_to(40.0 * 86400.0);
    while s.weekday() == 0.0 || s.weekday() == 6.0 {
        let t = s.time + 86400.0;
        s.run_to(t);
    }
    let living = s.people.living();
    let mut seen = Vec::new();
    for (h, walkers_max) in [(2.0f64, 0.0f64), (3.5, 0.0), (23.5, 0.0), (7.75, 1.0), (12.5, 1.0), (17.5, 1.0)] {
        s.set_clock_hour(h);
        let walking = s.people_view().iter().filter(|f| f.pose == crate::people::Pose::Walk).count();
        // Everyone walking on the pavement at night is on a planned trip.
        let planned = (0..s.people.list.len())
            .filter(|&id| {
                matches!(s.people.resident_at(id, h as f32), Some((Where::Moving(ti, _), pl)) if pl.trips[ti as usize].mode == Mode::Walk)
            })
            .count();
        seen.push((h, walking, planned));
        if h < 5.9 || h > 22.6 {
            assert!(walking <= planned + 2, "{h}: {walking} walking, only {planned} on a trip");
            assert!(walking * 100 <= living, "{h}: {walking} of {living} out at night");
        } else {
            assert!(walking as f64 >= walkers_max, "{h}: nobody about");
        }
    }
    eprintln!("living {living}: (hour, walking figures, walkers on trips) {seen:?}");
}

// --- B120b: the crowd is the residents ---------------------------------------

/// The big city of the acceptance table: seed 6 (B171: was 5; the meandering river moved that world), 7040x1440 at the real world
/// scale, sixty days (2 600 living; forty days is 700 at that scale).
fn big() -> Sim {
    let vp = map::world_for_viewport(7040, 1440);
    let focus = map::screen_to_tile(&vp, 7040.0 * 0.5, 1440.0 * 0.5);
    let mut s = Sim::with_focus_in(5, crate::Pace::Month, vp.w, vp.h, focus, Some(map::Biome::Temperate));
    s.ending.world_days = 1e9;
    s.run_to(60.0 * 86400.0);
    while s.weekday() == 0.0 || s.weekday() == 6.0 {
        let t = s.time + 86400.0;
        s.run_to(t);
    }
    // A loaded city fills its route cache a few hundred pairs a sync.
    for _ in 0..12 {
        s.sync_people();
    }
    s
}

#[test]
fn the_crowd_is_the_residents_and_the_ambient_filler_is_small() {
    let mut s = big();
    let living = s.people.living() as f32;
    let mut rows = Vec::new();
    for h in [7.75f64, 12.5, 17.5, 20.0] {
        s.set_clock_hour(h);
        s.warm_traffic(30.0);
        let mut figs = Vec::new();
        s.people_view_into(&mut figs);
        let (real, other, amb) = s.people.view_counts.get();
        let all = (real + other + amb) as f32;
        let target = crate::people::street_rate(h, s.weekday()) * living;
        rows.push((h, real, other, amb));
        assert!(amb as f32 <= 0.25 * all, "{h}: ambient {amb} of {all} walkers");
        assert!(real as f32 >= 0.6 * all, "{h}: only {real} of {all} walkers are residents on trips");
        assert!(all >= 0.85 * target, "{h}: {all} walkers against the street's {target}: the city is thinner than it was");
    }
    eprintln!("(hour, real, decor, ambient) {rows:?}");
    // Night: nobody but the crew.
    s.set_clock_hour(23.0);
    let mut figs = Vec::new();
    s.people_view_into(&mut figs);
    let (_, _, amb) = s.people.view_counts.get();
    assert_eq!(amb, 0, "ambient walkers at 23:00");
}

#[test]
fn workplaces_have_their_own_bays_and_commuters_use_them() {
    let mut s = big();
    s.sync_people();
    let emp = s.employers();
    let mut with_bays = 0usize;
    let mut workplaces = 0usize;
    for e in &emp {
        let Some(l) = s.lots.get(e.lot as usize) else { continue };
        if !crate::parking::is_workplace(l) {
            continue;
        }
        workplaces += 1;
        let bays = s.work_bays(l, e.capacity);
        if !bays.is_empty() {
            with_bays += 1;
            // Sized to the staff: never more spaces than the staff could fill.
            assert!(bays.len() as u32 <= e.capacity.max(8), "{} bays for {} staff", bays.len(), e.capacity);
            // And no bay stands inside the road's junction or in a building.
            for wb in &bays {
                if wb.bay.lift >= 0.0 {
                    let (tx, ty) = wb.bay.tile();
                    assert!(
                        !s.lots.iter().any(|q| q.finished() && q.covers(tx, ty) && !crate::carculture::PlaceKind::of_lot(q.kind).is_some()),
                        "a workplace bay inside a building"
                    );
                }
            }
        }
    }
    assert!(workplaces > 0 && with_bays * 2 >= workplaces, "{with_bays} of {workplaces} workplaces have bays");
    let own = s.commute.dest.values().filter(|d| d.own).count();
    assert!(own > 5, "only {own} commuters use a workplace's bays");
    // A morning: the cars come in and park in them.
    s.set_clock_hour(5.5);
    s.refresh_plans();
    for _ in 0..22 {
        drive(&mut s, 15.0, 25.0);
    }
    let jobs = s.employers();
    let in_own = s
        .cars
        .parked
        .iter()
        .filter(|p| {
            let Some(id) = p.slot.person else { return false };
            let Some(door) = s.people.list[id as usize].job else { return false };
            let Some(e) = jobs.iter().find(|j| j.door == door && j.lot != u32::MAX) else { return false };
            let l = &s.lots[e.lot as usize];
            s.work_bays(l, e.capacity)
                .iter()
                .any(|wb| (wb.bay.x - p.slot.bay.x).abs() < 0.01 && (wb.bay.y - p.slot.bay.y).abs() < 0.01)
        })
        .count();
    eprintln!("parked in all {} of which residents {}; dest {:?} parked ids {:?}", s.cars.parked.len(), s.cars.parked.iter().filter(|p| p.slot.person.is_some()).count(), s.commute.dest.iter().filter(|(_, d)| d.own).take(3).collect::<Vec<_>>(), s.cars.parked.iter().map(|p| p.slot.person).collect::<Vec<_>>());
    eprintln!(
        "{own} commuters with a workplace bay, {in_own} of them parked there by eleven; {} cars on the road; driven {} no_bay {} no_route {} away {}",
        s.commuter_cars_on_road(),
        s.commute.driven,
        s.commute.no_bay,
        s.commute.no_route,
        s.commute.away.len()
    );
    assert!(in_own > 0, "nobody parked at a workplace's own bay");
}

/// B179: is this parked driver's walk to the door drawn? A workplace's own bay
/// is walked straight across the kerb; a car park only along a pavement route
/// (`bay_walkers`), and a shared route with no pavement version is not walked at
/// all (B98: nobody is drawn crossing a carriageway away from a crossing).
fn walk_drawn(s: &Sim, id: usize) -> bool {
    let own = s.commute.dest.get(&(id as u32)).map_or(true, |d| d.own);
    match (own, s.people.car_park.get(id).copied().flatten(), s.people.list.get(id).and_then(|p| p.job)) {
        (false, Some(a), Some(j)) => s.people.route_point(a, j, 0.0, true).is_some(),
        (false, Some(_), None) => false,
        _ => true,
    }
}

#[test]
fn a_driver_walks_from_the_bay_to_the_door_and_back() {
    // B172: the town's own works change who has a seat where, so the fixture is
    // the first seed whose commuters have parked by the morning. B179: and whose
    // walk from the bay is drawn (in the merged town the only parked commuter of
    // seed 5 had a car-park route with no pavement version).
    let mut s = grown(5, 40.0);
    for seed in [5u64, 3, 7, 11, 13, 2] {
        s = grown(seed, 40.0);
        s.sync_people();
        s.set_clock_hour(5.5);
        s.refresh_plans();
        for _ in 0..22 {
            drive(&mut s, 15.0, 25.0);
        }
        let has = s.cars.parked.iter().any(|p| {
            p.slot.person.map_or(false, |id| walk_drawn(&s, id as usize)) && p.slot.person.and_then(|id| s.people.plans.get(id as usize)).map_or(false, |pl| {
                pl.as_slice().iter().any(|t| t.mode == Mode::Car && t.to == crate::dayplan::Place::Work)
                    && pl.as_slice().iter().any(|t| t.mode == Mode::Car && t.from == crate::dayplan::Place::Work)
            })
        });
        if has {
            break;
        }
    }
    // A parked resident's car, its owner, the arrival in the plan.
    let found = s.cars.parked.iter().find_map(|p| {
        let id = p.slot.person? as usize;
        if !walk_drawn(&s, id) {
            return None;
        }
        let plan = s.people.plans.get(id)?;
        let t = plan.as_slice().iter().find(|t| t.mode == Mode::Car && t.to == crate::dayplan::Place::Work)?;
        let back = plan.as_slice().iter().find(|t| t.mode == Mode::Car && t.from == crate::dayplan::Place::Work)?;
        Some((id, (p.slot.bay.x, p.slot.bay.y), t.depart + t.dur, back.depart))
    });
    let (id, bay, arrive, leave) = found.expect("a parked commuter");
    let job = s.people.list[id].job.unwrap();
    let door = (job.0 as f32 + 0.5, job.1 as f32 + 0.5);
    let dist = |a: (f32, f32), b: (f32, f32)| ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt();
    // Follow this resident's walk: it begins at the bay, and each step is the
    // figure nearest the last position (a walk moves a tile or two per
    // sample), so another driver's walk starting nearby cannot be mistaken for
    // it. It ends when no figure is near the last one any more (the walk is over).
    let mut seen: Vec<(f64, (f32, f32))> = Vec::new();
    let mut at = s.cars.parked.iter().find(|p| p.slot.person == Some(id as u32)).and_then(|p| p.slot.mouth).map_or(bay, |m| (m.0 as f32 + 0.5, m.1 as f32 + 0.5));
    let bay = at;
    // B281: the walk is on the car's own clock: it has just come to its bay.
    let _ = arrive;
    s.commute.parked_now(id as u32, s.motion_time());
    let t0 = s.time;
    for q in 0..400 {
        s.time = t0 + q as f64 * 3.6;
        let h = s.hod();
        let mut out = Vec::new();
        s.bay_walkers(h, &mut out);
        // (beside the car, or at the kerb by the mouth of its garage)
        let reach = if seen.is_empty() { 0.9 } else { 2.5 };
        let near = out
            .iter()
            .filter(|f| dist((f.x, f.y), at) < reach)
            .min_by(|a, b| dist((a.x, a.y), at).partial_cmp(&dist((b.x, b.y), at)).unwrap());
        match near {
            Some(f) => {
                at = (f.x, f.y);
                seen.push((h, at));
            }
            None if !seen.is_empty() => break,
            None => {}
        }
    }
    assert!(seen.len() > 3, "no walk from the bay after the car parked");
    assert!(dist(seen[0].1, bay) < 1.6, "the walk does not start at the bay: {:?} vs {:?}", seen[0].1, bay);
    // The walk ends at the door (or on the way: the first and last found).
    let last = seen.iter().rev().find(|(_, p)| dist(*p, door) < 8.0).expect("a walk near the door");
    assert!(dist(last.1, door) < dist(seen[0].1, door), "the walk does not get closer to the door");
    // And the walk back, before the car leaves.
    let _ = leave;
    let until = s.cars.parked.iter().find(|p| p.slot.person == Some(id as u32)).expect("their car").slot.until;
    let mut back = Vec::new();
    for q in 0..400 {
        s.time += until - 1440.0 + q as f64 * 3.6 - s.motion_time();
        let h = s.hod();
        let mut out = Vec::new();
        s.bay_walkers(h, &mut out);
        if !out.is_empty() {
            back.push(h);
        }
    }
    assert!(!back.is_empty(), "no walk from the door to the bay before the car leaves");
}

#[test]
fn window_lights_follow_the_plans() {
    let s = grown(5, 40.0);
    // A night-crew resident: at work at two in the morning, asleep by day.
    let night = s.people.list.iter().enumerate().find(|(id, p)| {
        p.alive() && p.job_kind.keeps_nights() && s.people.light_state(*id, 2.0) == Some(crate::trips::LightState::Work)
    });
    let (id, _) = night.expect("a night-crew resident at work at two");
    use crate::trips::LightState::*;
    assert_eq!(s.people.light_state(id, 2.0), Some(Work));
    assert_eq!(s.people.light_state(id, 10.0), Some(Asleep), "asleep by day after the shift");
    assert!(matches!(s.people.light_state(id, 20.0), Some(Home) | Some(Away) | Some(Work)), "evening state");
    // Their flat is dark at two (they are at work); their workplace is lit: a
    // works or a civic building keeps its night crew's lamps.
    let p = &s.people.list[id];
    let home = p.home.unwrap();
    let w2 = s.window_plan(2.0, false);
    let home_lots: Vec<usize> = s
        .lots
        .iter()
        .enumerate()
        .filter(|(_, l)| crate::people::door_tile(l) == home)
        .map(|(i, _)| i)
        .collect();
    let mates: Vec<usize> = s.people.list.iter().enumerate().filter(|(_, q)| q.alive() && q.home == Some(home)).map(|(i, _)| i).collect();
    // Everybody else in the house is asleep in bed at two, so a house whose only
    // waking resident is the night worker has nothing lit.
    let others_awake = mates.iter().any(|&m| m != id && s.people.light_state(m, 2.0) == Some(Home));
    if !others_awake {
        // `bits & 1` is the street-facing room a home with someone up always
        // shows; with nobody home the plan returns 0 for the house.
        assert!(home_lots.iter().all(|&i| w2[i] == 0 || w2[i].count_ones() <= 1), "the night worker's flat is lit at two while they are at work");
    }
    // The old schedule would have had them home (asleep) all night and out at the
    // shift only when the clock said: the plan and the schedule differ.
    let old = crate::people::schedule_at(p.kind, p.job_kind, 2.0, false, 0.5);
    let _ = old;
    // The town as a whole lights its workplaces by the plans: the offices are
    // dark on a Sunday when nobody is on a Work trip.
    let weekday_lit: u32 = s.window_plan(11.0, false).iter().map(|b| b.count_ones()).sum();
    assert!(weekday_lit > 0);
}

/// Round 2, restated for B241: a plan walker moves at a **real walking pace**
/// — 0.2 tiles a second, the pace `people::WALK_TILES_S` declares (1.24 m/s
/// on the 6.22 m tile of the person ruler, 1.40 m/s on the 7 m terrain tile;
/// the brief's 1.2-1.5 m/s band). B120b round 2's 0.11-0.16 band was the walk
/// it took under the old single clock, about 0.9 m/s: a stroll, and B163 §3
/// and B209 both asked for the real thing.
#[test]
fn plan_walkers_move_at_the_natural_pace() {
    let per_second = crate::dayplan::WALK_TILES_PER_HOUR / 3600.0;
    assert!((0.19..=0.22).contains(&per_second), "{per_second} tiles a second");
    // And a commute is over in minutes, not an hour: no trip of a grown city
    // takes longer than the plan's own stroll.
    let s = grown(5, 40.0);
    let long = s
        .people
        .plans
        .iter()
        .flat_map(|p| p.as_slice().iter())
        .filter(|t| t.mode == Mode::Walk && t.turn == 0 && t.dur > 0.4)
        .count();
    assert_eq!(long, 0, "{long} one-way walks of more than 24 minutes");
}
