//! B50: the ending's tests (determinism, the phases, a save in every phase,
//! the morph finishing with a valid new world, and a world that cannot end
//! twice).

use crate::ending::*;
use crate::{Pace, Sim};

fn city(seed: u64, days: f64) -> Sim {
    let mut s = Sim::new(seed, Pace::Month, 71, 71);
    s.run_to(days * 86400.0);
    s
}

fn city_real(seed: u64, days: f64) -> Sim {
    let mut s = Sim::new(seed, Pace::Month, 71, 71);
    let saved_days = s.ending.world_days;
    s.ending.world_days = 1e9;
    s.advance(days * 86400.0);
    s.ending.world_days = saved_days;
    s
}

fn reload(s: &Sim, tag: &str) -> Sim {
    let path = std::env::temp_dir().join(format!("citylive-b50-{tag}.sav"));
    s.save(&path).unwrap();
    Sim::load(&path).unwrap()
}

#[test]
fn the_plan_is_a_function_of_the_seed_and_a_world_lasts_about_a_week() {
    let mut kinds = std::collections::BTreeSet::new();
    for seed in 1..40u64 {
        let a = Sim::new(seed, Pace::Month, 41, 41);
        let b = Sim::new(seed, Pace::Month, 41, 41);
        assert_eq!(a.ending.kind, b.ending.kind);
        assert_eq!(a.ending.next_seed, b.ending.next_seed);
        assert_eq!(a.ending.next_biome, b.ending.next_biome);
        assert_eq!(a.ending.world_days.to_bits(), b.ending.world_days.to_bits());
        // Tests stretch the world a thousandfold (see `State::plan`).
        let days = a.ending.world_days / 1000.0;
        assert!((4.9..=9.1).contains(&days), "seed {seed}: {days} days");
        assert_ne!(a.ending.next_biome, a.biome, "the next land is a different land");
        kinds.insert(a.ending.kind.id());
    }
    assert!(kinds.len() >= 6, "endings are varied: {kinds:?}");
}

#[test]
fn the_phases_follow_each_other_and_scale_with_the_kind() {
    for kind in Ending::ALL {
        let mut s = Sim::new(3, Pace::Month, 41, 41);
        s.ending.kind = kind;
        s.ending.world_days = 30.0;
        let tm = kind.timing();
        let spec0 = 30.0 * 86400.0;
        assert_eq!(s.locate(spec0 - tm.warn - 10.0).0, Phase::Living);
        assert_eq!(s.locate(spec0 - tm.warn + 10.0).0, Phase::Warning);
        assert_eq!(s.locate(spec0 + 1.0).0, Phase::Spectacle);
        assert_eq!(s.locate(spec0 + tm.spec + 1.0).0, Phase::Aftermath);
        assert_eq!(s.locate(spec0 + tm.spec + tm.after + 1.0).0, Phase::Morph);
        assert_eq!(s.locate(spec0 + tm.spec + tm.after + tm.morph + 1.0).0, Phase::Done);
        // Warning is hours to days; the spectacle minutes to an hour or so.
        assert!(tm.warn >= 5.0 * 3600.0 && tm.warn <= 100.0 * 3600.0, "{kind:?}");
        // (B246: the nuke's is "a few real minutes", D201.)
        let shortest = if kind == Ending::Nuke { 5.0 * 60.0 } else { 10.0 * 60.0 };
        assert!(tm.spec >= shortest && tm.spec <= 2.0 * 3600.0, "{kind:?}");
    }
}

#[test]
fn a_live_run_walks_every_phase_and_tells_its_lines_once() {
    let mut s = city_real(4, 6.0);
    s.ending.kind = Ending::Meteor;
    s.ending.world_days = 6.0 + 3.0;
    let tm = Ending::Meteor.timing();
    let end = 9.0 * 86400.0 + tm.spec + tm.after + tm.morph + 3600.0;
    let mut seen = std::collections::BTreeSet::new();
    while s.ending.real_secs < end {
        s.advance(600.0);
        seen.insert(s.ending_phase().0.id());
    }
    assert_eq!(seen.len(), 6, "{seen:?}");
    let told = s
        .story
        .iter()
        .filter(|l| l.text.contains("fire streaks across the whole sky"))
        .count();
    assert_eq!(told, 1, "a line is told once");
    assert!(s.chronicle_final().is_some() || s.ending.told & (1 << 31) != 0);
    let r = s.rebirth().expect("the world is over");
    assert!(s.rebirth().is_none(), "a world cannot end twice");
    assert_ne!(r.biome, s.biome);
    assert!(r.ended.contains("ended"));
}

#[test]
fn every_ending_stages_at_every_phase_and_survives_a_save() {
    let base = city(5, 12.0);
    let path = std::env::temp_dir().join("citylive-b50-base.sav");
    base.save(&path).unwrap();
    for kind in Ending::ALL {
        for (phase, p) in [
            (Phase::Warning, 0.6),
            (Phase::Spectacle, 0.5),
            (Phase::Aftermath, 0.5),
            (Phase::Morph, 0.4),
        ] {
            let mut a = Sim::load(&path).unwrap();
            a.stage_ending(kind, phase, p);
            assert_eq!(a.ending_phase().0, phase, "{kind:?}");
            let tag = format!("{}-{}", kind.name(), phase.name());
            let mut b = reload(&a, &tag);
            assert_eq!(a.hash(), b.hash(), "{kind:?} {phase:?}: a save changes the world");
            assert_eq!(b.ending.kind, kind);
            assert_eq!(b.ending.cur, a.ending.cur, "{kind:?} {phase:?}: cursors");
            // Byte-exact round trip.
            let p1 = std::env::temp_dir().join(format!("citylive-b50-{tag}.sav"));
            let p2 = std::env::temp_dir().join(format!("citylive-b50-{tag}-2.sav"));
            b.save(&p2).unwrap();
            assert_eq!(std::fs::read(&p1).unwrap(), std::fs::read(&p2).unwrap(), "{kind:?} {phase:?}");
            // And the loaded world goes on identically to the live one.
            a.advance(1800.0);
            b.advance(1800.0);
            assert_eq!(a.hash(), b.hash(), "{kind:?} {phase:?}: after the save the world diverges");
            assert_eq!(a.ending.ruin, b.ending.ruin, "{kind:?} {phase:?}: ruins");
        }
    }
}

#[test]
fn the_morph_finishes_with_a_valid_new_world() {
    let base = city(6, 12.0);
    let path = std::env::temp_dir().join("citylive-b50-morph.sav");
    base.save(&path).unwrap();
    let mut s = Sim::load(&path).unwrap();
    s.stage_ending(Ending::Decline, Phase::Morph, 0.1);
    let before = s.map.morph.iter().filter(|m| **m != 0).count();
    let tm = Ending::Decline.timing();
    s.advance(tm.morph);
    let after_ = s.map.morph.iter().filter(|m| **m != 0).count();
    assert!(after_ > before, "the front moved: {before} -> {after_}");
    assert_eq!(s.ending_phase().0, Phase::Done);
    assert_eq!(after_, (s.map.w * s.map.h) as usize, "the whole land turned");
    assert!(s.lots.is_empty(), "no building survives the morph");
    let r = s.rebirth().expect("done");
    assert!(s.rebirth().is_none());
    // The next world founds normally, in the new land.
    let mut n = Sim::with_focus_in(r.seed, Pace::Month, 71, 71, (35.0, 35.0), Some(r.biome));
    n.run_to(2.0 * 86400.0);
    assert_eq!(n.biome, r.biome);
    assert_ne!(n.biome, s.biome);
    assert!(n.people.living() > 0 || !n.lots.is_empty());
    assert!(n.ending.world_days > 0.0);
    assert_eq!(n.ending_phase().0, Phase::Living, "the new world has its own ending to come");
}

#[test]
fn catching_up_never_skips_the_spectacle_or_the_morphs_first_hour() {
    let mut s = city_real(11, 5.0);
    s.ending.kind = Ending::Meteor;
    s.ending.world_days = 8.0;
    // Away for a month of sim catch-up: the real-time ending clock never moves
    // during catch-up, so the world stays alive and never skips the spectacle.
    s.catch_up_to(s.time + 30.0 * 86400.0);
    assert_eq!(s.ending.real_secs, 5.0 * 86400.0);
    assert_eq!(s.ending_phase().0, Phase::Living);
    assert!(s.rebirth().is_none());
    // Found inside a spectacle: catch-up does not move until it runs live.
    s.stage_ending(Ending::Meteor, Phase::Spectacle, 0.2);
    let t = s.time;
    s.catch_up_to(t + 86400.0);
    assert_eq!(s.time, t, "a spectacle is live only");
    assert!(s.rebirth().is_none());
    // Found in the morph's first hour: catch-up holds until an hour has passed live.
    s.stage_ending(Ending::Meteor, Phase::Morph, 0.05);
    let t = s.time;
    s.catch_up_to(t + 86400.0);
    assert_eq!(s.time, t, "the morph's first hour is live");
    // An hour later catch-up is free again.
    s.advance(3700.0);
    let t0 = s.time;
    s.catch_up_to(t0 + 3.0 * 3600.0);
    assert!(s.time > t0 + 3600.0);
}

#[test]
fn an_old_save_gets_a_plan_from_its_founding_and_never_ends_at_load() {
    let mut a = Sim::new(21, Pace::Month, 71, 71);
    a.ending.world_days = 1e9;
    a.run_to(40.0 * 86400.0);
    let path = std::env::temp_dir().join("citylive-b50-v11.sav");
    a.save(&path).unwrap();
    let mut bytes = std::fs::read(&path).unwrap();
    // A v11 file: no ending trailer for the reader to find.
    bytes[4..8].copy_from_slice(&11u32.to_le_bytes());
    crate::save::drop_recipe_block(&mut bytes);
    std::fs::write(&path, &bytes).unwrap();
    let b = Sim::load(&path).unwrap();
    let tm = b.ending.kind.timing();
    assert_eq!(b.ending_phase().0, Phase::Living, "it does not end at load");
    assert!(b.ending.world_days * 86400.0 >= b.ending.real_secs + tm.warn + 7.0 * 86400.0 - 1e-6, "days of grace");
    // The plan is the seed's own, so a second load agrees.
    let c = Sim::load(&path).unwrap();
    assert_eq!(b.ending.kind, c.ending.kind);
    assert_eq!(b.ending.world_days.to_bits(), c.ending.world_days.to_bits());
    // A young v11 city keeps the seed's own length, counted from its founding.
    let mut y = Sim::new(22, Pace::Month, 71, 71);
    y.ending.world_days = 1e9;
    y.run_to(2.0 * 86400.0);
    y.save(&path).unwrap();
    let mut bytes = std::fs::read(&path).unwrap();
    bytes[4..8].copy_from_slice(&11u32.to_le_bytes());
    crate::save::drop_recipe_block(&mut bytes);
    std::fs::write(&path, &bytes).unwrap();
    let l = Sim::load(&path).unwrap();
    assert_eq!(l.ending_phase().0, Phase::Living);
    assert!(l.ending.world_days >= 4.9, "{}", l.ending.world_days);
}

#[test]
fn the_feed_stays_calm_at_the_new_life_pace() {
    // 0.4 days to a life year: births, weddings and funerals are far more
    // frequent than B48 tuned for. The per-day caps must hold, so the tray
    // (it shows the latest eight lines) changes a few times a day, not a few
    // times a minute.
    let s = city(31, 30.0);
    let mut per_day = std::collections::BTreeMap::<i64, usize>::new();
    for l in s.story.iter() {
        *per_day.entry((l.time / 86400.0) as i64).or_default() += 1;
    }
    let worst = per_day.values().copied().max().unwrap_or(0);
    let total: usize = per_day.values().sum();
    eprintln!("feed: {total} lines in 30 days, worst day {worst}");
    // B66: each *category* has its own cap (life 3 a day, one per kind) and they
    // add up on a day that has a fire, a birth and a piece of civic works; that
    // is a busy day, not a chatty one. The bound is the caps' own sum, not the
    // number the first seed happened to draw (it was 9).
    assert!(worst <= 12, "a day told {worst} lines");
    // At 1 sim s per real s a day is a real day: a handful of tray changes a day.
    assert!(total <= 30 * 9);
}

#[test]
fn people_leave_and_the_town_stops_growing() {
    let mut s = city(7, 14.0);
    let living = s.people.living();
    assert!(living > 20);
    s.stage_ending(Ending::Kaiju, Phase::Aftermath, 0.95);
    assert!(s.people.living() * 5 <= living, "{} of {living} left in the town", s.people.living());
    let lots = s.lots.len();
    s.run_to(s.time + 6.0 * 3600.0);
    assert!(s.lots.len() <= lots, "nothing is built after the end has begun");
}

#[test]
fn the_ruin_codes_change_with_the_phase_and_never_panic_on_an_empty_world() {
    let mut s = city(8, 14.0);
    s.stage_ending(Ending::Meteor, Phase::Spectacle, 0.9);
    let n = s.lots.len();
    assert_eq!(s.ending.ruin.len(), n);
    let hit = s.ending.ruin.iter().filter(|c| **c != R_OK).count();
    assert!(hit * 4 >= n, "a meteor wrecks much of the town: {hit} of {n}");
    let mut e = Sim::new(9, Pace::Month, 41, 41);
    for kind in Ending::ALL {
        e.stage_ending(kind, Phase::Spectacle, 0.5);
        e.stage_ending(kind, Phase::Morph, 0.9);
    }
}

/// B65: the timelapse stops at the end of the aftermath, so the last frame of a
/// world is its ruins and never the next biome's land.
#[test]
fn the_world_is_still_its_own_until_the_morph_begins() {
    for kind in [Ending::Meteor, Ending::Decline, Ending::Sunset] {
        let mut s = city(9, 12.0);
        s.stage_ending(kind, Phase::Aftermath, 0.5);
        assert!(!s.aftermath_over(), "{kind:?}: the aftermath is not over");
        s.run_to(s.time + 1.0);
        assert!(!s.aftermath_over(), "{kind:?}");
        s.stage_ending(kind, Phase::Morph, 0.0);
        assert!(
            s.aftermath_over(),
            "{kind:?}: the morph has begun (phase {:?})",
            s.ending_phase()
        );
        s.stage_ending(kind, Phase::Aftermath, 1.0 - 1e-6);
        // A world that simply lives has nothing over it.
        let fresh = city(9, 1.0);
        assert!(!fresh.aftermath_over(), "{kind:?}: a living world");
    }
}

/// B99c round 2 (D77, B50): the wave's reach is a share of the *built* extent —
/// about a third of the town nearest the sea — not the distance from the shore
/// to the middle of the frame. Read off the lots, so it holds whatever shape the
/// town grew into and whichever way it faces the water.
#[test]
fn the_flood_takes_about_a_third_of_the_town() {
    let mut checked = 0;
    for (seed, biome) in [
        (11u64, map::Biome::Lagoon),
        (3, map::Biome::Lagoon),
        (5, map::Biome::Islands),
        (7, map::Biome::Islands),
        (19, map::Biome::Lagoon),
    ] {
        let vp = map::world_for_viewport(1920, 1080);
        let focus = map::screen_to_tile(&vp, 960.0, 540.0);
        let mut s = Sim::with_focus_in(seed, Pace::Month, vp.w, vp.h, focus, Some(biome));
        s.ending.world_days = 1e9;
        s.run_to(30.0 * 86400.0);
        if s.map.ocean.is_none() || s.lots.len() < 40 {
            continue; // no coast: no flood on this land
        }
        let before = s.lots.len();
        s.stage_ending(Ending::Flood, Phase::Spectacle, 0.99);
        let gone = before.saturating_sub(s.lots.len());
        checked += 1;
        let pct = gone as f32 * 100.0 / before as f32;
        assert!(
            (20.0..=50.0).contains(&pct),
            "seed {seed} {}: the flood took {gone} of {before} lots ({pct:.0} %), not about a third",
            biome.name()
        );
    }
    assert!(checked >= 2, "no coastal land to measure the reach on");
}

#[test]
fn a_suspend_inside_the_ending_does_not_skip_it() {
    // The same week away, once as live time (what the loop used to do after a
    // resume) and once as time away.
    let mk = || {
        let mut s = city_real(11, 5.0);
        s.ending.kind = Ending::Meteor;
        s.ending.world_days = 8.0;
        s
    };
    let mut live = mk();
    live.advance(7.0 * 86400.0);
    assert!(live.rebirth().is_some(), "the premise: stepping a week as live time runs the world out");
    let mut away = mk();
    away.advance_resumed(7.0 * 86400.0);
    assert_eq!(away.ending.real_secs, 5.0 * 86400.0, "a suspend does not advance the ending clock");
    assert!(away.rebirth().is_none(), "the world has not ended behind the screen");
    // Short intervals are still live time.
    let mut a = mk();
    let mut b = mk();
    a.advance_resumed(30.0);
    b.advance(30.0);
    assert_eq!(a.time.to_bits(), b.time.to_bits());
    assert_eq!(a.ending.real_secs.to_bits(), b.ending.real_secs.to_bits());
    // And once the spectacle is running, another suspend does not move it.
    away.stage_ending(Ending::Meteor, Phase::Spectacle, 0.2);
    let t = away.time;
    away.advance_resumed(86400.0);
    assert_eq!(away.time, t);
}

#[test]
fn ruin_codes_follow_the_building_not_its_place_in_the_list() {
    let mut s = city(8, 14.0);
    s.stage_ending(Ending::Meteor, Phase::Spectacle, 0.7);
    let n = s.lots.len();
    assert!(n > 10);
    let mut before: Vec<((i32, i32), u8)> = (0..n).map(|i| ((s.lots[i].x, s.lots[i].y), s.ruin_of(i))).collect();
    assert!(before.iter().any(|b| b.1 != R_OK), "something is ruined");
    // Another system re-sorts the lot list (any order will do).
    s.lots.sort_by_key(|l| std::cmp::Reverse((l.y, l.x)));
    let mut after: Vec<((i32, i32), u8)> = (0..n).map(|i| ((s.lots[i].x, s.lots[i].y), s.ruin_of(i))).collect();
    before.sort();
    after.sort();
    assert_eq!(before, after, "each building keeps its own ruin");
}

/// B106 item 9 (D100): the city's time of day is the real local clock, whatever
/// the pace; growth still runs at the pace.
#[test]
fn the_cities_time_of_day_follows_the_real_clock() {
    let mut s = city(13, 3.0);
    s.set_pace(Pace::Day);
    s.ending.world_days = 1e9;
    // The same sim instant, two real clock times: the small hours and noon.
    s.set_real_clock(3.0);
    let night = s.sea_activity();
    assert!((s.hod() - 3.0).abs() < 1e-6, "hod {}", s.hod());
    s.set_real_clock(12.0);
    let noon = s.sea_activity();
    assert!((s.hod() - 12.0).abs() < 1e-6);
    assert!(noon > night + 0.05, "the water is busier at noon ({noon}) than at 3 am ({night})");
    // Growth runs at the pace: a real minute is thirty sim minutes at day pace,
    // while the clock hour moves a real minute.
    let t0 = s.time;
    s.advance(60.0);
    s.set_real_clock(12.0 + 1.0 / 60.0);
    assert!((s.time - t0 - 1800.0).abs() < 25.0, "grew {} s", s.time - t0);
    assert!((s.hod() - (12.0 + 1.0 / 60.0)).abs() < 1e-6);
    // Off, the city's own clock is its **motion** clock (B241): at the day pace
    // that runs at real speed while the growth calendar below races, and at the
    // month pace it is `time`, as it always was.
    s.set_real_clock_off();
    assert!((s.hod() - (s.motion_time() / 3600.0).rem_euclid(24.0)).abs() < 1e-9);
    assert!(
        (s.time - s.motion_time()).abs() > 1500.0,
        "at the day pace the growth clock must be ahead of the clock the day follows: {} vs {}",
        s.time,
        s.motion_time()
    );
}

/// Water lying over ground that used to be land: inland of the shore and not
/// water in `before` (the rivers and lakes the world already had stay).
fn drowned_land(s: &Sim, before: &std::collections::HashSet<(i32, i32)>) -> Vec<(i32, i32)> {
    let Some(o) = s.map.ocean.clone() else { return Vec::new() };
    let mut v = Vec::new();
    for y in 1..s.map.h - 1 {
        for x in 1..s.map.w - 1 {
            if s.inland(&o, x as f32 + 0.5, y as f32 + 0.5) > 0.5 && s.map.at(x, y).is_water() && !before.contains(&(x, y)) {
                v.push((x, y));
            }
        }
    }
    v
}

fn water_tiles(s: &Sim) -> std::collections::HashSet<(i32, i32)> {
    let mut h = std::collections::HashSet::new();
    for y in 0..s.map.h {
        for x in 0..s.map.w {
            if s.map.at(x, y).is_water() {
                h.insert((x, y));
            }
        }
    }
    h
}

/// B106 item 10 (D104): after the drowning the water front moves back out over
/// the aftermath; only the lowest hollow keeps a pond; then the morph.
#[test]
fn the_flood_recedes_and_only_the_lowest_hollow_keeps_a_pond() {
    let mut found = None;
    for seed in 1..40u64 {
        let s = city(seed, 10.0);
        if s.map.ocean.is_some() && s.lots.len() > 20 {
            found = Some(s);
            break;
        }
    }
    let mut s = found.expect("a coastal world among the first forty seeds");
    let before = water_tiles(&s);
    s.stage_ending(Ending::Flood, Phase::Spectacle, 0.99);
    let drowned = drowned_land(&s, &before).len();
    assert!(drowned > 200, "the flood drowned only {drowned} tiles");
    let mut last = drowned;
    let mut counts = vec![drowned];
    for p in [0.35, 0.55, 0.75, 0.95] {
        s.stage_ending(Ending::Flood, Phase::Aftermath, p);
        let n = drowned_land(&s, &before).len();
        counts.push(n);
        assert!(n <= last, "the water only goes back: {counts:?}");
        last = n;
    }
    eprintln!("drowned land tiles through the aftermath: {counts:?}");
    assert!(counts[2] < drowned * 9 / 10, "by mid-aftermath the front has visibly moved: {counts:?}");
    assert!(last < drowned / 8, "by the end of the aftermath the land is mostly bare: {counts:?}");
    assert!(last > 0, "the lowest hollow keeps a pond: {counts:?}");
    // What is left is the pond: small and in one place.
    let (px, py, pr) = (s.ending.aux[3], s.ending.aux[4], s.ending.aux[5]);
    assert!(pr > 0.0);
    for (x, y) in drowned_land(&s, &before) {
        let d = ((x as f32 + 0.5 - px).powi(2) + (y as f32 + 0.5 - py).powi(2)).sqrt();
        assert!(d <= pr * 1.3, "water left at {x},{y}, {d} tiles from the pond");
    }
    // The open sea is still the sea.
    let o = s.map.ocean.clone().unwrap();
    let mut sea = 0;
    for y in 1..s.map.h - 1 {
        for x in 1..s.map.w - 1 {
            if s.inland(&o, x as f32 + 0.5, y as f32 + 0.5) < -4.0 && s.map.at(x, y).is_water() {
                sea += 1;
            }
        }
    }
    assert!(sea > 100, "{sea} sea tiles");
    // A save in the middle of the recession resumes it the same way.
    s.stage_ending(Ending::Flood, Phase::Aftermath, 0.5);
    let mid = drowned_land(&s, &before).len();
    let mut back = reload(&s, "b106-flood");
    assert_eq!(drowned_land(&back, &before).len(), mid);
    back.advance(3.0 * 3600.0);
    assert!(drowned_land(&back, &before).len() <= mid);
}

/// B161: a fire runs first flames -> roof falls in -> burnt out, on the sim's
/// own clock, and the standing building turns into the charred shell at the fall.
#[test]
fn a_burning_lot_burns_forward_and_its_roof_falls_in_at_the_collapse() {
    let mut s = city(8, 14.0);
    let mut last: std::collections::HashMap<(i32, i32), f32> = Default::default();
    let (mut standing, mut shell, mut seen) = (0, 0, 0);
    for k in 0..12 {
        s.stage_ending(Ending::Meteor, Phase::Aftermath, k as f32 * 0.05);
        for i in 0..s.lots.len() {
            let Some(b) = s.burn_of(i) else { continue };
            seen += 1;
            let key = (s.lots[i].x, s.lots[i].y);
            if let Some(prev) = last.get(&key) {
                assert!(b + 1e-4 >= *prev, "a fire never burns backwards: {prev} -> {b}");
            }
            last.insert(key, b);
            if b < crate::ending_fx::FIRE_COLLAPSE {
                assert_eq!(s.ruin_of(i), R_OK, "the roof is still on before the collapse");
                standing += 1;
            } else {
                assert_eq!(s.ruin_of(i), R_FIRE, "the shell stands after it");
                shell += 1;
            }
        }
    }
    assert!(seen > 0 && standing > 0 && shell > 0, "seen {seen} standing {standing} shell {shell}");
}

/// B161: a living world never has a building on fire from the ending's code:
/// the cold snap (weather) lights hearths, not roofs.
#[test]
fn a_living_world_and_a_cold_snap_set_no_building_alight() {
    let mut s = city(9, 20.0);
    assert_eq!(s.ending_phase().0, Phase::Living);
    s.wx_kind = 0;
    for step in 0..40 {
        let t = s.time + 3600.0;
        s.run_to(t);
        for i in 0..s.lots.len() {
            assert!(s.burn_of(i).is_none(), "step {step}: lot {i} burning in a living world");
            assert_ne!(s.ruin_of(i), R_FIRE);
        }
    }
}

/// B161 round 2: a meteor sets a handful of lots near the heap alight, one after
/// another, not a whole quarter.
#[test]
fn a_meteor_ignites_a_handful_of_lots_not_a_quarter() {
    let mut s = city(8, 14.0);
    let mut ever = std::collections::HashSet::new();
    for k in 0..16 {
        s.stage_ending(Ending::Meteor, Phase::Aftermath, k as f32 * 0.06);
        for i in 0..s.lots.len() {
            if s.burn_of(i).is_some() {
                ever.insert((s.lots[i].x, s.lots[i].y));
            }
        }
    }
    assert!(ever.len() <= 12, "no more than a dozen ever burn: {}", ever.len());
    s.stage_ending(Ending::Meteor, Phase::Aftermath, 0.0);
    assert!(s.lots.len() > 30);
}

/// B198 (D178): a world ends at 7 days +-30 % of real elapsed time regardless of
/// pace (`month`, `week`, `day`) or speed multiplier, fast-forward/catch-up at
/// month pace never ends it early, and loading a past-due save gives >= 7 days.
#[test]
fn b198_world_life_is_seven_real_days_regardless_of_pace_or_catchup() {
    for pace in [Pace::Month, Pace::Week, Pace::Day] {
        let mut s = Sim::new(7, pace, 41, 41);
        s.use_real_lifespan();
        let mut elapsed_real = 0.0f64;
        let step_real = 3600.0; // 1 simulated real hour per step
        let mut reborn = None;
        for _ in 0..(12 * 24) {
            s.advance(step_real);
            elapsed_real += step_real;
            if let Some(rb) = s.rebirth() {
                reborn = Some(rb);
                break;
            }
        }
        assert!(reborn.is_some(), "pace {pace:?} never ended within 12 real days");
        let real_days = elapsed_real / 86400.0;
        assert!(
            (4.9..=9.1).contains(&real_days),
            "pace {pace:?}: ended at {real_days:.2} real days (expected 7 +-30 %)"
        );
    }

    // Speed multiplier (sim_dt != real_dt) does not shorten real world life either.
    let mut fast_sim = Sim::new(7, Pace::Day, 41, 41);
    for _ in 0..48 {
        fast_sim.advance_live_resumed(60.0, 60.0 * 8.0);
    }
    assert!((fast_sim.ending.real_secs - 48.0 * 60.0).abs() < 1e-6);
    assert_eq!(fast_sim.ending_phase().0, Phase::Living);

    // A world at pace Month fast-forwarded through run_to or catch_up_to does not end early.
    let mut ff = Sim::new(7, Pace::Month, 41, 41);
    ff.run_to(30.0 * 86400.0);
    assert_eq!(ff.ending.real_secs, 0.0);
    assert_eq!(ff.ending_phase().0, Phase::Living);
    assert!(ff.rebirth().is_none());
    ff.catch_up_to(60.0 * 86400.0);
    assert_eq!(ff.ending.real_secs, 0.0);
    assert_eq!(ff.ending_phase().0, Phase::Living);
    assert!(ff.rebirth().is_none());
}

#[test]
fn b198_old_saves_keep_founding_age_and_past_due_gets_seven_days() {
    let dir = std::env::temp_dir().join(format!("citylive-b198-migrate-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    // 1. A young v22 save (0.5 real days old) keeps its founding age.
    let p_young = dir.join("young_v22.sav");
    let mut young = Sim::new(17, Pace::Month, 41, 41);
    young.ending.world_days = 38.0;
    young.run_to(0.5 * 86400.0);
    young.save(&p_young).unwrap();
    let mut bytes = std::fs::read(&p_young).unwrap();
    bytes[4..8].copy_from_slice(&22u32.to_le_bytes());
    // Trim the v23 real_secs f64 + v24 archived u8 trailers so the reader parses it as an authentic v22 file.
    bytes.truncate(bytes.len() - 9);
    crate::save::drop_recipe_block(&mut bytes);
    std::fs::write(&p_young, &bytes).unwrap();
    let loaded_young = Sim::load(&p_young).unwrap();
    assert!((loaded_young.ending.real_secs - 0.5 * 86400.0).abs() < 60.0);
    assert!(!loaded_young.migrated_past_due());
    assert_eq!(loaded_young.ending_phase().0, Phase::Living);
    let expected_days = State::plan_real_days(17) - 0.5;
    assert!(
        (loaded_young.real_days_left() - expected_days).abs() < 0.05,
        "left {} vs expected {}",
        loaded_young.real_days_left(),
        expected_days
    );

    // 2. A past-due v22 save (like Foxcreek at 38 sim days / finished) gets >= 7 days.
    let p_past = dir.join("past_v22.sav");
    let mut past = Sim::new(19, Pace::Month, 41, 41);
    past.run_to(38.0 * 86400.0);
    past.stage_ending(Ending::Kaiju, Phase::Done, 0.5);
    let _ = past.rebirth();
    past.save(&p_past).unwrap();
    let mut bytes = std::fs::read(&p_past).unwrap();
    bytes[4..8].copy_from_slice(&22u32.to_le_bytes());
    bytes.truncate(bytes.len() - 9);
    crate::save::drop_recipe_block(&mut bytes);
    std::fs::write(&p_past, &bytes).unwrap();
    let mut loaded_past = Sim::load(&p_past).unwrap();
    assert!(loaded_past.migrated_past_due());
    assert_eq!(loaded_past.ending_phase().0, Phase::Living);
    assert!(loaded_past.real_days_left() >= 7.0, "left {}", loaded_past.real_days_left());
    loaded_past.advance(6.5 * 86400.0);
    assert_eq!(loaded_past.ending_phase().0, Phase::Living);
    assert!(loaded_past.rebirth().is_none());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn b200_morph_and_rebirth_leave_zero_lamps_or_signals_on_non_lane_tiles() {
    let mut s = Sim::with_focus_in(7, Pace::Month, 91, 91, (45.0, 45.0), Some(map::Biome::Temperate));
    s.ending.kind = Ending::Decline;
    s.ending.next_biome = map::Biome::Desert;
    s.ending.world_days = 18.0;
    s.run_to(10.0 * 86400.0);
    s.plan_rail();
    s.run_to(15.0 * 86400.0);
    s.plan_rail();
    assert!(!s.streetworks.lamps.is_empty(), "town has street lamps");

    // Step across the ending through morph and rebirth.
    let mut steps = 0;
    while s.ending_phase().0 != Phase::Done {
        s.advance(1800.0);
        steps += 1;
        assert!(steps < 1000, "ending did not finish");
    }
    assert!(s.rebirth().is_some());

    assert!(s.streetworks.lamps.is_empty(), "lamps left after morph: {:?}", s.streetworks.lamps);
    assert!(s.streetworks.paint.is_empty(), "paint left after morph");
    assert!(s.streetworks.signs.is_empty(), "signs left after morph");
    assert!(s.streetworks.lights.is_empty(), "traffic lights left after morph");
    assert!(s.traffic.signals.is_empty(), "signal heads left after morph");
    assert!(s.tech.lamps.is_empty() && s.tech.poles.is_empty() && s.tech.cells.is_empty());
    assert!(s.bus_stops().is_empty(), "bus stops left after morph");
    assert!(s.rail.tram_stops.is_empty() && s.rail.tram_line.is_empty());
    assert!(s.rail.line.is_empty() && !s.rail.electrified, "rail/catenary left after morph");
}

#[test]
fn b200_removing_a_lane_removes_its_lamps_lights_signals_and_bus_stops() {
    let mut s = Sim::with_focus_in(7, Pace::Month, 91, 91, (45.0, 45.0), Some(map::Biome::Temperate));
    s.ending.world_days = 1e9;
    s.run_to(10.0 * 86400.0);
    s.plan_rail();
    s.run_to(20.0 * 86400.0);
    s.plan_rail();

    let lamp = *s.streetworks.lamps.iter().next().expect("town has a lamp");
    let mut t = s.map.at(lamp.0, lamp.1);
    t.kind = map::Kind::Grass;
    s.write(lamp.0, lamp.1, t);
    assert!(!s.streetworks.lamps.contains(&lamp), "lamp survived lane removal");
    assert!(!s.streetworks.lamps_done.contains(&lamp));
    assert!(!s.streetworks.paint.contains(&lamp));
    assert!(!s.tech.lamps.contains_key(&lamp));
    assert!(!s.tech.poles.contains(&lamp));

    // A queued crew job must not install a lamp on a removed lane.
    let target = *s.streetworks.lamps.iter().next().expect("another lamp");
    s.streetworks.lamps.remove(&target);
    s.streetworks.jobs.push(crate::streetworks::Job {
        kind: crate::streetworks::JobKind::Lamps,
        path: vec![target],
        i: 0,
        next_at: s.time,
    });
    let mut t2 = s.map.at(target.0, target.1);
    t2.kind = map::Kind::Sand;
    s.write(target.0, target.1, t2);
    s.streetworks_step();
    assert!(!s.streetworks.lamps.contains(&target), "queued lamp installed on sand");

    // Removing a junction light's tile or arm drops both the light and its signal head.
    if let Some(&(lx, ly)) = s.streetworks.lights.iter().next() {
        let mut tl = s.map.at(lx, ly);
        tl.kind = map::Kind::Grass;
        s.write(lx, ly, tl);
        assert!(!s.streetworks.lights.contains(&(lx, ly)));
        assert!(!s.traffic.signals.contains_key(&(lx, ly)));
    }
    if let Some((bx, by, _)) = s.bus_stops().first().copied() {
        let mut tb = s.map.at(bx, by);
        tb.kind = map::Kind::Grass;
        s.write(bx, by, tb);
        assert!(
            !s.bus_stops().iter().any(|&(x, y, _)| (x, y) == (bx, by)),
            "bus stop survived lane removal"
        );
    }
}

#[test]
fn b200_morphed_save_and_foxcreek_load_with_zero_orphans() {
    let dir = std::env::temp_dir().join(format!("citylive-b200-heal-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    // 1. Synthetic morphed save with orphaned lamps, lights, signals, bus stops and catenary.
    let mut s = Sim::with_focus_in(7, Pace::Month, 91, 91, (45.0, 45.0), Some(map::Biome::Temperate));
    s.ending.world_days = 1e9;
    s.run_to(10.0 * 86400.0);
    s.plan_rail();
    s.run_to(18.0 * 86400.0);
    s.plan_rail();
    // Inject orphans on a non-lane desert tile.
    let sand = (2, 2);
    let mut st = s.map.at(sand.0, sand.1);
    st.kind = map::Kind::Sand;
    s.map.set(sand.0, sand.1, st);
    s.overrides.insert(sand, st);
    s.streetworks.lamps.insert(sand);
    s.streetworks.paint.insert(sand);
    s.streetworks.signs.push((sand.0, sand.1, 0));
    s.streetworks.lights.insert(sand);
    s.traffic.signals.insert(
        sand,
        crate::junction::SignalState { axis: 0, start: 0.0, until: 10.0 },
    );
    s.tech.lamps.insert(sand, 1);
    s.tech.poles.insert(sand);
    s.rail.bus_lines.push(crate::transit::BusLine {
        route: vec![sand, (3, 2), (4, 2)],
        stops: vec![sand, (4, 2)],
        sides: vec![0, 0],
    });
    s.rail.tram_stops.push(sand);
    s.rail.tram_stop_sides.push(0);
    let sav = dir.join("orphan.sav");
    s.save(&sav).unwrap();

    let healed = Sim::load(&sav).unwrap();
    assert!(!healed.streetworks.lamps.contains(&sand));
    assert!(!healed.streetworks.paint.contains(&sand));
    assert!(!healed.streetworks.signs.iter().any(|&(x, y, _)| (x, y) == sand));
    assert!(!healed.streetworks.lights.contains(&sand));
    assert!(!healed.traffic.signals.contains_key(&sand));
    assert!(!healed.tech.lamps.contains_key(&sand));
    assert!(!healed.tech.poles.contains(&sand));
    assert!(!healed.bus_stops().iter().any(|&(x, y, _)| (x, y) == sand));
    assert!(!healed.rail.tram_stops.contains(&sand));

    // 2. Real morphed Foxcreek save: 0 orphans on load.
    let foxcreek = std::path::Path::new("/mnt/storage/citylive-iso/saves/foxcreek-2026-11-18.sav");
    if foxcreek.exists() {
        let fx = Sim::load(foxcreek).unwrap();
        assert!(
            fx.streetworks.lamps.iter().all(|&(x, y)| fx.map.at(x, y).kind.is_lane()),
            "foxcreek still has lamps on non-lane tiles: {:?}",
            fx.streetworks.lamps
        );
        assert!(fx.streetworks.paint.iter().all(|&(x, y)| fx.map.at(x, y).kind.is_lane()));
        assert!(fx.streetworks.signs.iter().all(|&(x, y, _)| fx.map.at(x, y).kind.is_lane()));
        assert!(fx.streetworks.lights.iter().all(|&(x, y)| fx.map.at(x, y).kind.is_lane()));
        assert!(fx.traffic.signals.keys().all(|k| fx.streetworks.lights.contains(k)));
        assert!(fx.bus_stops().iter().all(|&(x, y, _)| fx.map.at(x, y).kind.is_lane()));
        assert!(fx.rail.tram_stops.iter().all(|&(x, y)| fx.map.at(x, y).kind.is_lane()));
        assert!(!fx.rail.electrified && fx.rail.line.is_empty());
        assert_eq!(fx.streetworks.lamps.len(), 0);
        assert_eq!(fx.streetworks.lights.len(), 0);
        assert_eq!(fx.traffic.signals.len(), 0);
        assert_eq!(fx.bus_stops().len(), 0);
    }

    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------------------
// B246 (D201): the nuclear ending
// ---------------------------------------------------------------------------

/// The nuke stages at every phase and survives a save at each, as every
/// ending must (the same checks as `every_ending_stages_at_every_phase...`,
/// with more moments inside the six-minute spectacle).
#[test]
fn b246_the_nuke_stages_every_phase_and_survives_a_save_at_each() {
    let base = city(5, 12.0);
    let path = std::env::temp_dir().join("citylive-b246-base.sav");
    base.save(&path).unwrap();
    for (phase, p) in [
        (Phase::Warning, 0.1),
        (Phase::Warning, 0.8),
        (Phase::Spectacle, 0.002),
        (Phase::Spectacle, 0.08),
        (Phase::Spectacle, 0.6),
        (Phase::Aftermath, 0.1),
        (Phase::Aftermath, 0.7),
        (Phase::Morph, 0.4),
    ] {
        let mut a = Sim::load(&path).unwrap();
        a.stage_ending(Ending::Nuke, phase, p);
        assert_eq!(a.ending_phase().0, phase);
        let tag = format!("nuke-{}-{p}", phase.name());
        let mut b = reload(&a, &tag);
        assert_eq!(a.hash(), b.hash(), "{phase:?} {p}: a save changes the world");
        assert_eq!(b.ending.kind, Ending::Nuke);
        assert_eq!(b.ending.cur, a.ending.cur, "{phase:?} {p}: cursors");
        assert_eq!(b.ending.props, a.ending.props, "{phase:?} {p}: the felled trees");
        let p1 = std::env::temp_dir().join(format!("citylive-b50-{tag}.sav"));
        let p2 = std::env::temp_dir().join(format!("citylive-b50-{tag}-2.sav"));
        b.save(&p2).unwrap();
        assert_eq!(std::fs::read(&p1).unwrap(), std::fs::read(&p2).unwrap(), "{phase:?} {p}: byte-exact");
        a.advance(120.0);
        b.advance(120.0);
        assert_eq!(a.hash(), b.hash(), "{phase:?} {p}: after the save the world diverges");
        assert_eq!(a.ending.ruin, b.ending.ruin, "{phase:?} {p}: ruins");
    }
}

/// D201: the same odds as the common endings, about one world in thirteen.
#[test]
fn b246_the_nuke_is_picked_about_one_world_in_thirteen() {
    // The weights only read the land's height, coast and biome: a few maps
    // stand for them all, and every seed rolls its own pick.
    let maps: Vec<map::TileMap> = [map::Biome::Temperate, map::Biome::Desert, map::Biome::Tundra, map::Biome::Tropical]
        .iter()
        .enumerate()
        .map(|(i, b)| map::generate_with(100 + i as u64, 41, 41, Some(*b)).unwrap())
        .collect();
    let mut n = 0usize;
    let mut counts = std::collections::BTreeMap::<&str, usize>::new();
    for seed in 0..1000u64 {
        let k = Ending::pick(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ seed, &maps[(seed % 4) as usize]);
        *counts.entry(k.name()).or_default() += 1;
        if k == Ending::Nuke {
            n += 1;
        }
    }
    eprintln!("B246 picks over 1000 seeds: nuke {n}; all {counts:?}");
    // 1 in 13 is 77; a binomial over 1000 has sd ~8.4, and the land rules out
    // some kinds on some maps (which raises everyone else's share a little).
    assert!((50..=125).contains(&n), "nuke picked {n} times in 1000");
    assert_eq!(Ending::ALL.len(), 13);
    assert_eq!(Ending::from_name("nuke"), Some(Ending::Nuke));
    assert_eq!(Ending::from_id(Ending::Nuke.id()), Ending::Nuke);
    assert_eq!(Ending::Sunset.id(), 11, "the old ids do not move (saves store them)");
}

/// The blast damages by distance, as the shockwave reaches each lot: heaps
/// near ground zero, stripped frames and windows out further, and beyond the
/// reach of the damage nothing until the people have gone. Nobody stays in
/// the streets after the flash and nothing drives.
#[test]
fn b246_the_shockwave_damages_by_distance_and_empties_the_streets() {
    let mut s = city(8, 14.0);
    s.stage_ending(Ending::Nuke, Phase::Warning, 0.9);
    let left_warning = s.people.living();
    s.stage_ending(Ending::Nuke, Phase::Spectacle, 0.0005);
    // The flash: the ring has not left ground zero yet; no lot is touched.
    let hit0 = s.ending.ruin.iter().filter(|c| **c != R_OK).count();
    assert_eq!(hit0, 0, "the flash comes before the wind");
    s.stage_ending(Ending::Nuke, Phase::Spectacle, 0.5);
    assert_eq!(s.people.living(), 0, "after the flash nobody is in town (warning left {left_warning})");
    assert!(s.vehicles().is_empty(), "nothing drives after the flash");
    let site = s.ending.site;
    let rad = s.ending.aux[1].max(6.0);
    let mut by_code = std::collections::BTreeMap::<u8, Vec<f32>>::new();
    for (i, l) in s.lots.iter().enumerate() {
        let c = (l.x as f32 + l.w as f32 * 0.5, l.y as f32 + l.h as f32 * 0.5);
        let d = ((c.0 - site.0).powi(2) + (c.1 - site.1).powi(2)).sqrt() / rad;
        by_code.entry(s.ruin_of(i)).or_default().push(d);
    }
    let mean = |v: &Vec<f32>| v.iter().sum::<f32>() / v.len().max(1) as f32;
    let rubble = by_code.get(&R_RUBBLE).map(mean).unwrap_or(0.0);
    let strip = by_code.get(&R_BLAST_STRIP).map(mean).unwrap_or(0.0);
    let glass = by_code.get(&R_BLAST_GLASS).map(mean).unwrap_or(0.0);
    eprintln!("B246 stages: rubble {rubble:.2} strip {strip:.2} glass {glass:.2} (mean distance / city radius); {:?}",
        by_code.iter().map(|(k, v)| (*k, v.len())).collect::<Vec<_>>());
    assert!(by_code.get(&R_RUBBLE).map_or(0, |v| v.len()) > 0, "something collapsed");
    assert!(by_code.get(&R_BLAST_GLASS).map_or(0, |v| v.len()) > 0, "windows blown in further out");
    assert!(rubble < glass, "heaps are nearer ground zero than blown windows");
    if strip > 0.0 {
        assert!(rubble < strip && strip < glass, "the stages go out by distance");
    }
    // The trees in the reach lie flat, all pointing away from ground zero.
    let felled: Vec<_> = s.ending.props.iter().filter(|(_, p)| matches!(p, map::Prop::Log(v) if *v >= 100)).map(|(k, p)| (*k, *p)).collect();
    for ((x, y), p) in &felled {
        let map::Prop::Log(v) = *p else { unreachable!() };
        let want = crate::ending_fx::nuke_dir16(*x as f32 + 0.5 - site.0, *y as f32 + 0.5 - site.1) as i32;
        let got = (v - crate::ending_fx::NUKE_LOG) as i32;
        let diff = (got - want).rem_euclid(16).min((want - got).rem_euclid(16));
        assert!(diff <= 1, "a tree at {x},{y} lies {got}, away from the blast is {want}");
    }
    // Nothing stands in the reach of the trees' fall.
    let mut standing = Vec::new();
    for y in 0..s.map.h {
        for x in 0..s.map.w {
            let d = ((x as f32 + 0.5 - site.0).powi(2) + (y as f32 + 0.5 - site.1).powi(2)).sqrt() / rad;
            if d < 0.85 && s.map.at(x, y).prop.is_tree() && s.ending.real_secs > 0.0 {
                standing.push((x, y, d));
            }
        }
    }
    assert!(standing.is_empty(), "trees still standing in the blast: {:?}", &standing[..standing.len().min(8)]);
    let lamps = s.streetworks.lamps.iter().filter(|&&(x, y)| ((x as f32 + 0.5 - site.0).powi(2) + (y as f32 + 0.5 - site.1).powi(2)).sqrt() / rad < 0.8).count();
    assert_eq!(lamps, 0, "street lamps still standing in the blast");
    // Fires burn on into the aftermath.
    s.stage_ending(Ending::Nuke, Phase::Aftermath, 0.05);
    let burning = (0..s.lots.len()).filter(|&i| s.burn_of(i).is_some()).count();
    eprintln!("B246: {} felled trees, {burning} lots burning early in the aftermath", felled.len());
    assert!(burning >= 1, "fires in the aftermath");
}

/// The warning tells its lines in order (siren test, shelter signs, the
/// convoy, the evening news), none naming a real place, and the road out
/// exists for the traffic and the convoy.
#[test]
fn b246_the_warning_talks_and_the_road_out_is_found() {
    let mut s = city(8, 14.0);
    // The test city has no real frame: let the whole map count as on screen
    // (a zero-width viewport switches the on-screen test off).
    s.viewport = (0, 0, 0, 0);
    s.stage_ending(Ending::Nuke, Phase::Warning, 0.99);
    let lines: Vec<&str> = s.story.iter().map(|l| l.text.as_str()).collect();
    assert!(lines.iter().any(|l| l.contains("sirens")), "{lines:?}");
    assert!(lines.iter().any(|l| l.contains("shelter")), "{lines:?}");
    assert!(lines.iter().any(|l| l.contains("convoy")), "{lines:?}");
    assert!(!lines.iter().any(|l| l.contains("light brighter")), "the flash is not told before it comes");
    let a = (s.ending.aux[3], s.ending.aux[4]);
    let b = (s.ending.aux[5], s.ending.aux[6]);
    let len = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
    assert!(len >= 8.0, "a road out of town: {a:?} -> {b:?}");
    assert!(s.map.at(a.0 as i32, a.1 as i32).kind.is_lane() && s.map.at(b.0 as i32, b.1 as i32).kind.is_lane());
    assert!(s.ending_hint().is_some());
}

// ---------------------------------------------------------------------------
// B291: the flood ending on a map without a sea
// ---------------------------------------------------------------------------

#[test]
fn b291_seeds_without_sea_never_pick_flood_and_sea_keeps_odds() {
    let mut no_sea_maps = Vec::new();
    let mut sea_maps = Vec::new();
    let mut seed = 1u64;
    while no_sea_maps.len() < 200 || sea_maps.len() < 60 {
        let m = map::generate_with(seed, 41, 41, None).unwrap();
        if m.ocean.is_none() {
            if no_sea_maps.len() < 200 {
                no_sea_maps.push((seed, m));
            }
        } else if sea_maps.len() < 60 {
            sea_maps.push((seed, m));
        }
        seed += 1;
    }

    // 200 seeds without a sea never end in Flood.
    for (sd, m) in &no_sea_maps {
        assert!(m.ocean.is_none());
        let k = Ending::pick(*sd, m);
        assert_ne!(k, Ending::Flood, "seed {sd} ({:?}) without a sea picked Flood", m.biome);
    }
    // Also verify founding through Sim::with_focus_in for 10 no-sea worlds.
    for (sd, m) in no_sea_maps.iter().take(10) {
        let s = Sim::with_focus_in(*sd, Pace::Month, 41, 41, (20.5, 20.5), Some(m.biome));
        if s.map.ocean.is_none() {
            assert_ne!(s.ending.kind, Ending::Flood, "Sim seed {sd} without sea picked Flood");
        }
    }

    // With a sea the odds stay as today (~1.3 / ~11.25 ≈ 11.5 % across 2000 rolls).
    let mut flood_n = 0usize;
    let total_rolls = 2000usize;
    for i in 0..total_rolls {
        let m = &sea_maps[i % sea_maps.len()].1;
        let roll_seed = (i as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (i as u64);
        if Ending::pick(roll_seed, m) == Ending::Flood {
            flood_n += 1;
        }
    }
    let pct = flood_n as f32 * 100.0 / total_rolls as f32;
    eprintln!("B291 sea maps: Flood picked {flood_n}/{total_rolls} ({pct:.1}%)");
    assert!(
        (160..=320).contains(&flood_n),
        "coastal Flood count {flood_n}/{total_rolls} ({pct:.1}%) out of expected ~11.5%"
    );
}

#[test]
fn b291_staged_old_save_with_flood_and_no_sea_loads_other_ending_deterministically() {
    let dir = std::env::temp_dir().join(format!("citylive-b291-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    // Find a seed whose map has no sea.
    let mut no_sea = None;
    let mut with_sea = None;
    for sd in 1..100u64 {
        let s = Sim::new(sd, Pace::Month, 71, 71);
        if s.map.ocean.is_none() && no_sea.is_none() {
            no_sea = Some(s);
        } else if s.map.ocean.is_some() && with_sea.is_none() {
            with_sea = Some(s);
        }
        if no_sea.is_some() && with_sea.is_some() {
            break;
        }
    }
    let mut s = no_sea.expect("found a no-sea seed");
    s.run_to(2.0 * 86400.0);

    // A save made before keeps its own non-Flood plan.
    let kept_path = dir.join("kept-other.sav");
    s.ending.kind = Ending::Sunset;
    s.save(&kept_path).unwrap();
    let kept_loaded = Sim::load(&kept_path).unwrap();
    assert_eq!(kept_loaded.ending.kind, Ending::Sunset);

    // Stage an old save with Flood and no sea.
    let flood_path = dir.join("old-flood-no-sea.sav");
    s.ending.kind = Ending::Flood;
    s.save(&flood_path).unwrap();

    let a = Sim::load(&flood_path).unwrap();
    let b = Sim::load(&flood_path).unwrap();
    assert_ne!(a.ending.kind, Ending::Flood, "no-sea Flood must be replaced on load");
    assert_eq!(a.ending.kind, b.ending.kind, "replacement ending must be deterministic across loads");
    assert_eq!(a.hash(), b.hash(), "twice-loaded Sim hash must match");
    assert_eq!(
        a.ending.kind,
        Ending::pick(a.seed, &a.map),
        "replacement ending matches the founding odds for the seed"
    );

    // Saving the loaded city and loading again keeps the exact same ending and Sim hash.
    let resaved_path = dir.join("resaved.sav");
    a.save(&resaved_path).unwrap();
    let c = Sim::load(&resaved_path).unwrap();
    assert_eq!(a.ending.kind, c.ending.kind);
    assert_eq!(a.hash(), c.hash(), "Sim hash equal after save and load");

    // A coastal save with Flood keeps Flood.
    let mut sea_s = with_sea.expect("found a sea seed");
    sea_s.ending.kind = Ending::Flood;
    let sea_path = dir.join("sea-flood.sav");
    sea_s.save(&sea_path).unwrap();
    let sea_loaded = Sim::load(&sea_path).unwrap();
    assert_eq!(sea_loaded.ending.kind, Ending::Flood);
    assert_eq!(sea_s.hash(), sea_loaded.hash());

    let _ = std::fs::remove_dir_all(&dir);
}
