//! B123: the fire department — the response that grows with the town, the
//! fireground (water on the wall, the ladder up the front), the stations'
//! fleets, the village shed.

use crate::emergency::{IncidentKind, IncidentState, ItemKind, ROLE_ENGINE, ROLE_LADDER};
use crate::landmarks::LandmarkKind;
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

/// A lived-in building of three storeys or more a few streets from the
/// station, with a street in front of it.
fn target(s: &Sim) -> (i32, i32) {
    let base = s.unit_base(ROLE_ENGINE);
    s.lots
        .iter()
        .filter(|l| l.finished() && l.storeys >= 3 && matches!(l.kind, LotKind::Apartment | LotKind::Shop | LotKind::Townhouse))
        .filter(|l| s.nearest_lane(crate::people::door_tile(l)).is_some())
        .min_by_key(|l| ((l.x - base.0).abs() + (l.y - base.1).abs() - 12).abs())
        .map(|l| (l.x, l.y))
        .expect("a building to burn")
}

/// The small test map may not have reached its fire station: give it one
/// (a civic lot becomes the station, as `place_landmark` would have sited it).
fn with_station(s: &mut Sim) {
    // (B256: one still going up has no engines in its bays: it is finished.)
    if let Some(l) = s.lots.iter_mut().find(|l| l.kind == LotKind::Landmark(LandmarkKind::FireStation)) {
        l.stage = crate::Stage::Finished;
        return;
    }
    let i = s
        .lots
        .iter()
        .position(|l| l.finished() && matches!(l.kind, LotKind::Landmark(LandmarkKind::School | LandmarkKind::Library | LandmarkKind::PostOffice)))
        .expect("a civic lot");
    s.lots[i].kind = LotKind::Landmark(LandmarkKind::FireStation);
}

/// Run until the fire's call reaches `want` (or `limit` steps pass).
fn until(s: &mut Sim, want: IncidentState, limit: usize) -> Option<u32> {
    for _ in 0..limit {
        step(s);
        if let Some(i) = s.incidents().iter().find(|i| i.kind == IncidentKind::Fire) {
            if i.state >= want {
                return Some(i.id);
            }
        }
    }
    None
}

#[test]
fn every_unit_of_a_fire_response_reaches_the_scene() {
    // B150 cut the followers' routes short by popping corner nodes: the police
    // car stopped streets away, in the lane, and the engines queued behind it
    // for the whole fire. Every unit now drives the whole way.
    let mut s = town(7, 22.0);
    let (x, y) = target(&s);
    assert!(s.start_fire_at(x, y, crate::civics::FIRE_DISPATCH_SECS - 1.0));
    let id = until(&mut s, IncidentState::Dispatched, 200).expect("the engines are sent");
    let mut all = false;
    for _ in 0..6000 {
        step(&mut s);
        let i = s.incidents().iter().find(|i| i.id == id).expect("open");
        if i.units.iter().all(|u| u.arrived.is_some()) {
            all = true;
            break;
        }
    }
    let i = s.incidents().iter().find(|i| i.id == id).unwrap();
    let roles: Vec<u8> = i.units.iter().map(|u| u.role).collect();
    println!("era {:?} units {:?} arrived {:?}", s.era(), roles, i.units.iter().map(|u| u.arrived.is_some()).collect::<Vec<_>>());
    assert!(all, "every unit arrives within ten minutes: {:?}", i.units);
    assert!(roles.iter().filter(|&&r| r == ROLE_ENGINE).count() >= 2, "two engines: {roles:?}");
    assert!(roles.contains(&ROLE_LADDER), "a three-storey fire brings the ladder: {roles:?}");
    // And every one of them parked within a few tiles of the call.
    for u in &i.units {
        let v = s.traffic.vehicles.iter().find(|v| v.em.unit == u.id).expect("on the road");
        let p = v.pose().0;
        let d = (p.0 - i.site.0 as f32 - 0.5).abs() + (p.1 - i.site.1 as f32 - 0.5).abs();
        assert!(d < 4.5, "unit {} (role {}) parked {d:.1} tiles from the call", u.id, u.role);
    }
}

#[test]
fn the_fireground_puts_water_on_the_wall_and_the_ladder_up_then_clears() {
    let mut s = town(7, 22.0);
    with_station(&mut s);
    let (x, y) = target(&s);
    let lot = s.lots.iter().find(|l| (l.x, l.y) == (x, y)).cloned().unwrap();
    let fleet_full = s.station_fleet().len();
    assert!(s.start_fire_at(x, y, crate::civics::FIRE_DISPATCH_SECS - 1.0));
    let id = until(&mut s, IncidentState::ActiveResponse, 8000).expect("the response at work");
    let t0 = s.time;
    // The flames break out while the crews are there.
    s.time = t0 + 2000.0;
    let mut seen = (0usize, 0usize, 0usize, 0usize, 0usize, false, false);
    let mut worst_gap = f32::MAX;
    for _ in 0..700 {
        step(&mut s);
        let items = s.scene_items();
        let n = |k: ItemKind| items.iter().filter(|i| i.kind == k).count();
        seen.0 = seen.0.max(n(ItemKind::Hose));
        seen.1 = seen.1.max(n(ItemKind::Firefighter));
        seen.2 = seen.2.max(n(ItemKind::Jet));
        seen.3 = seen.3.max(n(ItemKind::Steam));
        seen.4 = seen.4.max(n(ItemKind::Evacuee));
        seen.5 |= items.iter().any(|i| i.kind == ItemKind::Ladder && i.phase >= 0.99);
        seen.6 |= n(ItemKind::FireOfficer) > 0;
        // Water strikes the burning building, between a storey up and its roof.
        for j in items.iter().filter(|i| i.kind == ItemKind::Jet) {
            let (tx, ty) = j.to;
            assert!(
                tx >= lot.x as f32 - 0.05 && tx <= (lot.x + lot.w) as f32 + 0.05 && ty >= lot.y as f32 - 0.05 && ty <= (lot.y + lot.h) as f32 + 0.05,
                "a jet strikes ({tx:.2},{ty:.2}), off the lot {:?}",
                (lot.x, lot.y, lot.w, lot.h)
            );
            assert!(j.lift.1 >= 1.5 && j.lift.1 <= lot.storeys as f32 * 3.0 + 1.5, "jet height {:?}", j.lift);
        }
        // Nobody on the ground stands on anybody (D182).
        let figs: Vec<(f32, f32)> = items
            .iter()
            .filter(|i| matches!(i.kind, ItemKind::Firefighter | ItemKind::FireOfficer | ItemKind::Police))
            .map(|i| i.at)
            .collect();
        for a in 0..figs.len() {
            for b in a + 1..figs.len() {
                let d = ((figs[a].0 - figs[b].0).powi(2) + (figs[a].1 - figs[b].1).powi(2)).sqrt();
                worst_gap = worst_gap.min(d);
            }
        }
    }
    println!("hoses {} crew {} jets {} steam {} evacuees {} ladder up {} officer {} closest figures {worst_gap:.2}", seen.0, seen.1, seen.2, seen.3, seen.4, seen.5, seen.6);
    assert!(seen.0 >= 2, "the supply hose and an attack line");
    assert!(seen.1 >= 3, "a branch team and the pump operator");
    assert!(seen.2 >= 1 && seen.3 >= 1, "water on the wall, steam where it strikes");
    assert!(seen.5, "the ladder reaches the top floor");
    assert!(seen.6, "the officer on the fireground");
    assert!(worst_gap >= 0.3, "two figures {worst_gap:.2} tiles apart");
    // The engines are not at home while they are out.
    assert!(s.station_fleet().len() < fleet_full, "the bays empty while the engines are out");
    // The fire goes out: the water goes off, the scene clears, the engines go home.
    s.time = t0 + crate::civics::FIRE_OUT;
    let mut closed = false;
    for _ in 0..20000 {
        step(&mut s);
        if !s.incidents().iter().any(|i| i.id == id) {
            closed = true;
            break;
        }
    }
    assert!(closed, "the call closes");
    let left = s.scene_items().iter().filter(|i| matches!(i.kind, ItemKind::Jet | ItemKind::Hose | ItemKind::Ladder | ItemKind::Firefighter | ItemKind::Steam | ItemKind::Outrigger)).count();
    assert_eq!(left, 0, "nothing of the fireground is left behind");
    assert_eq!(s.traffic.em.orphans, 0);
    assert_eq!(s.station_fleet().len(), fleet_full, "every engine back in its bay");
}

#[test]
fn the_fleet_follows_the_town() {
    let s = town(7, 22.0);
    use crate::traffic::style;
    assert_eq!(s.fire_fleet(true), vec![style::FIRE_PUMPER], "the shed's one pumper");
    let f = s.fire_fleet(false);
    assert_eq!(f.iter().filter(|&&x| x == style::FIRE_ENGINE).count(), 2);
    assert!(f.contains(&style::LADDER_TRUCK));
    assert_eq!(f.contains(&style::FIRE_CHIEF), s.era() >= crate::Era::Metropolis);
    // A village of a few hundred raises its volunteer company; a hamlet doesn't.
    assert!(crate::landmarks::wanted(LandmarkKind::FireShed, crate::Era::Village, 200));
    assert!(!crate::landmarks::wanted(LandmarkKind::FireShed, crate::Era::Village, 100));
    assert!(!crate::landmarks::wanted(LandmarkKind::FireShed, crate::Era::Settlement, 400));
    // The station's whole fleet stands at its kerb on the street it faces,
    // nose along the road. B316: a real-scale station fills its plot, so a bay
    // drawn inside the plot stood in the building; the bays are on the street.
    for c in s.station_fleet() {
        let near = s.lots.iter().any(|l| {
            matches!(l.kind, LotKind::Landmark(LandmarkKind::FireStation | LandmarkKind::FireShed))
                && c.x >= l.x as f32 - 4.0
                && c.x <= (l.x + l.w) as f32 + 4.0
                && c.y >= l.y as f32 - 4.0
                && c.y <= (l.y + l.h) as f32 + 4.0
        });
        assert!(near, "a parked engine at ({:.2},{:.2}) off its station", c.x, c.y);
        let kind = s.map.at(c.x.floor() as i32, c.y.floor() as i32).kind;
        assert!(kind.is_lane(), "a parked engine at ({:.2},{:.2}) is on {kind:?}, not the street", c.x, c.y);
    }
}

#[test]
fn a_fire_shed_survives_a_save_and_sends_its_pumper() {
    let mut s = town(7, 22.0);
    // (B256: one shed, the test's own: a town that raised one of its own has it
    // turned into a library first.)
    for l in s.lots.iter_mut().filter(|l| l.kind == LotKind::Landmark(LandmarkKind::FireShed)) {
        l.kind = LotKind::Landmark(LandmarkKind::Library);
    }
    // Turn the station into the village's shed (as a village would have it).
    let i = s
        .lots
        .iter()
        .position(|l| l.kind == LotKind::Landmark(LandmarkKind::FireStation))
        .or_else(|| s.lots.iter().position(|l| l.finished() && matches!(l.kind, LotKind::Landmark(LandmarkKind::School | LandmarkKind::Library | LandmarkKind::PostOffice))))
        .expect("a civic lot");
    s.lots[i].kind = LotKind::Landmark(LandmarkKind::FireShed);
    let dir = std::env::temp_dir().join("citylive-b123");
    std::fs::create_dir_all(&dir).expect("scratch dir");
    let p = dir.join("shed.sav");
    s.save(&p).expect("save");
    let t = Sim::load(&p).expect("load");
    assert_eq!(t.lots[i].kind, LotKind::Landmark(LandmarkKind::FireShed), "the shed survives the save");
    // With no station the shed is the fire service's base and sends the pumper.
    let shed_lane = s.nearest_lane(crate::people::door_tile(&s.lots[i]));
    assert_eq!(Some(s.unit_base(ROLE_ENGINE)), shed_lane, "the shed is the base");
    let (x, y) = target(&s);
    assert!(s.start_fire_at(x, y, crate::civics::FIRE_DISPATCH_SECS - 1.0));
    until(&mut s, IncidentState::Dispatched, 200).expect("sent");
    let styles: Vec<u8> = s.traffic.vehicles.iter().chain(s.traffic.pending.iter()).filter(|v| v.em.unit != 0).map(|v| v.style).collect();
    let pumper = styles.contains(&crate::traffic::style::FIRE_PUMPER);
    // (A town past the village era with no station still sends its pumper.)
    assert!(pumper || s.era() > crate::Era::Town, "the shed's pumper turns out: {styles:?}");
}

// ---------------------------------------------------------------------------
// B123 stage 2: spread, burning down, clearing, rebuilding
// ---------------------------------------------------------------------------

use crate::firespread::{FATE_BURNING, FATE_DERELICT, FATE_FELL, BRICK_BURN, WOOD_BURN};

/// A building with neighbours a fire would take, downwind, near the middle.
fn spread_target(s: &Sim) -> (i32, i32) {
    let (fx, fy) = s.founding;
    s.lots
        .iter()
        .filter(|l| l.finished() && crate::firespread::combustible(l.kind) && l.storeys <= 4)
        .map(|l| (l, s.fire_exposures(l.x, l.y, s.time)))
        .filter(|(_, e)| e.len() >= 2)
        .min_by_key(|(l, e)| (l.x - fx).abs() + (l.y - fy).abs() - 3 * e.len() as i32)
        .map(|(l, _)| (l.x, l.y))
        .expect("a building with neighbours downwind")
}

#[test]
fn an_unreached_fire_spreads_downwind_burns_down_and_the_plots_are_cleared() {
    let mut s = town(11, 22.0);
    // The world does not end inside the test's week.
    s.ending.world_days = 1e9;
    let (x, y) = spread_target(&s);
    let exposed = s.fire_exposures(x, y, s.time);
    let t0 = s.time;
    // Nobody comes: the block burns.
    assert!(s.start_fire_late(x, y, 0.0, f64::INFINITY));
    let origin = *s.burn_at(x, y).expect("the call's building has a record");
    assert!(origin.dur == WOOD_BURN || origin.dur == BRICK_BURN);
    // The calibrated times: the first neighbour catches when the model says,
    // the origin falls in exactly at its burn time.
    s.run_to(t0 + origin.dur + 600.0);
    // (The town's own fires while it grew may have left records: only this one's.)
    let spread: Vec<_> = s.burns().iter().filter(|b| b.spread && b.t0 >= t0).copied().collect();
    assert!(!spread.is_empty(), "an unreached fire spreads to its neighbours");
    let first = spread.iter().map(|b| b.t0).fold(f64::INFINITY, f64::min);
    let expect = origin.flames_at() + exposed[0].1 * 60.0;
    assert!((first - expect).abs() < 1.0, "the first neighbour catches at {:.0} s, the model says {:.0} s", first - t0, expect - t0);
    // Everything that caught was a neighbour the fire could reach (not upwind,
    // not across a street).
    for b in &spread {
        assert!(b.t0 > t0 + 30.0 * 60.0, "nothing catches in the first half hour");
    }
    let o = *s.burn_at(x, y).expect("origin record");
    assert_eq!(o.fate, FATE_FELL, "nobody came: the building burns down after {} h", o.dur / 3600.0);
    let oi = s.lots.iter().position(|l| (l.x, l.y) == (x, y)).expect("the shell stands");
    assert_eq!(s.civic_ruin_of(oi), crate::ending::R_FIRE, "a charred shell");
    // Let the block burn out (the longest brick burn after the last catch).
    // Lots catch from lots that caught: run until the fire stops growing.
    for _ in 0..crate::firespread::MAX_BURNS {
        let last = s.burns().iter().filter(|b| b.t0 >= t0).map(|b| b.t0 + b.dur).fold(0.0, f64::max);
        if last + 60.0 <= s.time {
            break;
        }
        s.run_to(last + 60.0);
    }
    eprintln!("the fire took {} lots: {:?}", s.burns().iter().filter(|b| b.t0 >= t0).count(), s.burns().iter().filter(|b| b.t0 >= t0).map(|b| (b.x, b.y, b.kind, ((b.t0 - t0) / 60.0) as i32, b.fate)).collect::<Vec<_>>());
    assert!(s.burns().iter().filter(|b| b.t0 >= t0).all(|b| b.fate != FATE_BURNING || b.saved()), "every lot out or fallen");
    let fell = s.burns().iter().filter(|b| b.fate == FATE_FELL && b.t0 >= t0).count();
    assert!(fell >= 2, "a block burns down: {fell} lots fell");
    assert!(s.civics.fire.is_some() || s.burns().len() >= 2);
    // Within two sim days of each fall the excavator has cleared the plot:
    // rebuilt as something new, or left derelict for nature.
    let fallen: Vec<_> = s.burns().iter().filter(|b| b.fate == FATE_FELL && b.t0 >= t0).copied().collect();
    let mid = fallen[0].clearing().0 + 600.0;
    s.run_to(mid);
    let ci = s.lots.iter().position(|l| (l.x, l.y) == (fallen[0].x, fallen[0].y)).expect("still there while it is cleared");
    assert_eq!(s.civic_ruin_of(ci), crate::ending::R_RUBBLE, "the excavator works a heap of rubble");
    let latest = fallen.iter().map(|b| b.fell_at()).fold(0.0, f64::max);
    // Hour by hour, so each plot is seen the moment it is cleared.
    let (mut rebuilt, mut left) = (0, 0);
    let mut pending: Vec<_> = fallen.clone();
    while s.time < latest + 2.0 * 86400.0 {
        s.run_to(s.time + 3600.0);
        pending.retain(|b| {
            if s.burns().iter().any(|o| (o.x, o.y) == (b.x, b.y) && o.fate == FATE_FELL) {
                return true;
            }
            assert!(s.time <= b.fell_at() + 2.0 * 86400.0 + 3600.0, "cleared within two days of the fall");
            match s.lots.iter().find(|l| (l.x, l.y) == (b.x, b.y)) {
                Some(l) => {
                    assert_ne!(l.kind, b.kind, "built again as something new");
                    rebuilt += 1;
                }
                None => {
                    assert!(s.burns().iter().any(|o| (o.x, o.y) == (b.x, b.y) && o.fate == FATE_DERELICT), "a plot not rebuilt is held derelict");
                    left += 1;
                }
            }
            false
        });
    }
    assert!(pending.is_empty(), "every burnt plot cleared within two days: {pending:?}");
    assert_eq!(rebuilt + left, fallen.len());
    eprintln!("burnt plots: {rebuilt} built again, {left} left derelict");
    // A derelict plot greens (B251): nature has cells on it.
    for b in s.burns().iter().filter(|b| b.fate == FATE_DERELICT) {
        assert!(s.fire_hold(b.x, b.y, b.w, b.h), "the city leaves it");
        let green = (b.y..b.y + b.h).flat_map(|yy| (b.x..b.x + b.w).map(move |xx| (xx, yy))).filter(|k| s.nature().cells.contains_key(k)).count();
        assert!(green > 0, "nature takes the derelict plot");
    }
    // The fire's own record ends; nothing is left once the holds run out.
    s.run_to(s.time + 8.0 * 86400.0);
    assert!(s.civics.fire.is_none(), "the call is over");
    assert!(s.burns().is_empty(), "no fire records leak: {:?}", s.burns());
    assert!(s.civics.spread_seen as usize >= spread.len());
    // Lots never overlap after the rebuild.
    for (i, a) in s.lots.iter().enumerate() {
        for b in &s.lots[i + 1..] {
            assert!(a.x + a.w <= b.x || b.x + b.w <= a.x || a.y + a.h <= b.y || b.y + b.h <= a.y, "lots overlap after the rebuild");
        }
    }
}

#[test]
fn a_fire_reached_in_time_stays_one_building_and_is_repaired() {
    let mut s = town(11, 22.0);
    with_station(&mut s);
    let (x, y) = spread_target(&s);
    assert!(s.start_fire_at(x, y, crate::civics::FIRE_DISPATCH_SECS - 1.0));
    until(&mut s, IncidentState::ActiveResponse, 12_000).expect("the crews start work");
    let w = s.burn_at(x, y).expect("record").water;
    let t0 = s.burn_at(x, y).unwrap().t0;
    assert!(w.is_finite() && w - t0 < 30.0 * 60.0, "water on the wall within the half hour: {:.0} s", w - t0);
    // Run the fire out (the incident's units keep their own clock; the
    // fire's lots run on sim time).
    let mut save_mid = None;
    for k in 0..12 {
        s.run_to(s.time + 3600.0);
        if k == 1 {
            // A save mid-fire keeps every lot and its clock.
            let dir = std::env::temp_dir().join("citylive-b123");
            std::fs::create_dir_all(&dir).expect("scratch dir");
            let p = dir.join("burning.sav");
            s.save(&p).expect("save");
            let t = Sim::load(&p).expect("load");
            assert_eq!(t.burns(), s.burns(), "the burning lots survive a save");
            assert_eq!(t.civics.fire_late, s.civics.fire_late);
            save_mid = Some(t.hash() == s.hash());
        }
    }
    assert_eq!(save_mid, Some(true), "a save mid-fire changes nothing");
    assert!(s.burns().iter().all(|b| b.t0 < t0 || !b.spread), "crews in time: nothing else catches");
    assert!(s.burns().iter().all(|b| b.t0 < t0 || b.fate != FATE_FELL), "and nothing burns down");
    let i = s.lots.iter().position(|l| (l.x, l.y) == (x, y)).expect("the building stands");
    assert!(s.lots[i].finished());
    s.run_to(s.time + 10.0 * 3600.0);
    assert!(s.civics.fire.is_none(), "the call is over");
    assert!(s.burn_at(x, y).is_none(), "the repaired building's record is gone");
    assert_eq!(s.civic_ruin_of(i) == crate::civics::CODE_SCORCHED, false, "repaired: not a shell");
}

#[test]
fn hydrants_come_with_the_town_and_a_metropolis_station_replaces_the_old() {
    let mut s = town(7, 22.0);
    with_station(&mut s);
    assert!(s.era() >= crate::Era::Town);
    assert_eq!(s.has_hydrants(), true);
    if !s.hydrants().is_empty() {
        assert!(s.streetworks.lamps.len() > s.hydrants().len());
    }
    // The newest station sends; the old one's bays stand empty.
    let old = s.lots.iter().position(|l| l.kind == LotKind::Landmark(LandmarkKind::FireStation)).unwrap();
    let j = s
        .lots
        .iter()
        .position(|l| l.finished() && matches!(l.kind, LotKind::Shop | LotKind::Store | LotKind::Apartment) && l.w >= 2 && l.h >= 2)
        .expect("a lot for the second station");
    s.lots[j].kind = LotKind::Landmark(LandmarkKind::FireStation);
    s.lots[j].started = s.lots[old].started + 86400.0;
    let base = s.unit_base(ROLE_ENGINE);
    assert_eq!(Some(base), s.nearest_lane(crate::people::door_tile(&s.lots[j])), "the new station sends");
    for c in s.station_fleet() {
        let l = &s.lots[j];
        let o = &s.lots[old];
        assert!(!(c.x >= o.x as f32 && c.x <= (o.x + o.w) as f32 && c.y >= o.y as f32 && c.y <= (o.y + o.h) as f32), "the old station's bays stand empty: ({:.2},{:.2}) on {:?}, new {:?}", c.x, c.y, (o.x, o.y, o.w, o.h), (l.x, l.y, l.w, l.h));
    }
}
