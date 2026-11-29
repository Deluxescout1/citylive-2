//! B262 (D215): the river stays open. Heavy property test:
//! `cargo test --release -p sim waterworks_tests -- --ignored --nocapture --test-threads=2`
//! (`B262_SEEDS=40` seeds per biome by default).

use crate::waterworks::*;
use crate::{Pace, Sim};
use map::{Biome, WaterKind};

fn found(seed: u64, biome: Biome) -> Sim {
    let vp = map::world_for_viewport(1920, 1080);
    let focus = map::screen_to_tile(&vp, 960.0, 540.0);
    let mut s = Sim::with_focus_in(seed, Pace::Month, vp.w, vp.h, focus, Some(biome));
    s.ending.world_days = 1e9;
    s.set_viewport(vp.origin.0, vp.origin.1, 1920, 1080);
    s.run_to(8.0 * 86400.0);
    s.plan_rail();
    s
}

/// Is any tile the harbour's water side in a river?
fn river_harbour(s: &Sim) -> bool {
    s.rail.harbour.as_ref().is_some_and(|h| h.water_tiles().iter().any(|&(x, y)| s.map.water_kind(x, y) == WaterKind::River))
}

#[test]
fn the_rule_in_numbers() {
    assert!(open_need(3.0) >= 1.5 && open_need(3.0) <= 3.0);
    assert!((open_need(4.0) - 2.0).abs() < 1e-3);
    assert!((open_need(10.0) - 5.0).abs() < 1e-3);
    // A barge (beam .95) needs a navigable river; a rowing boat does not.
    assert!(!river_boat_ok(12, 3.0));
    assert!(river_boat_ok(1, 3.0));
    assert!(river_boat_ok(12, 4.0));
    assert!(!river_boat_ok(6, 3.5));
}

#[test]
#[ignore]
fn the_river_stays_open_on_every_biome_seed_and_age() {
    let seeds: u64 = std::env::var("B262_SEEDS").ok().and_then(|v| v.parse().ok()).unwrap_or(40);
    let biomes = [Biome::Temperate, Biome::Desert, Biome::Tundra, Biome::Tropical];
    let (mut cities, mut with_river, mut river_harbours, mut any_harbour, mut works_checked) = (0, 0, 0, 0, 0);
    let mut faults: Vec<String> = Vec::new();
    let only = std::env::var("B262_BIOME").ok();
    for biome in biomes {
        if only.as_deref().is_some_and(|o| o != format!("{biome:?}")) {
            continue;
        }
        for seed in 1..=seeds {
            let mut s = found(seed, biome);
            cities += 1;
            if s.map.river.is_none() {
                continue;
            }
            with_river += 1;
            let mut had_river_harbour = false;
            let mut had_harbour = false;
            for age in [20.0f64, 45.0, 90.0] {
                s.run_to(age * 86400.0);
                s.plan_rail();
                for _ in 0..60 {
                    s.transport_step(0.25);
                }
                had_river_harbour |= river_harbour(&s);
                had_harbour |= s.rail.harbour.is_some();
                if s.rail.harbour.is_some() || !s.rail.isles.jetties.is_empty() || s.rail.marina.is_some() {
                    works_checked += 1;
                }
                for f in s.waterworks_faults() {
                    faults.push(format!("{biome:?} seed {seed} day {age}: {f}"));
                }
            }
            river_harbours += had_river_harbour as usize;
            any_harbour += had_harbour as usize;
        }
    }
    println!(
        "B262: {cities} cities, {with_river} with a river, {river_harbours} had a river harbour, {any_harbour} had any harbour, {works_checked} (city, age) checks with works in water, {} faults",
        faults.len()
    );
    for f in faults.iter().take(40) {
        println!("  FAULT {f}");
    }
    assert!(works_checked > 0, "nothing was ever built in water");
    assert!(faults.is_empty(), "{} faults, first: {}", faults.len(), faults[0]);
}

fn found_below_line(seed: u64, biome: Biome, days: f64) -> Sim {
    let (w, h) = (7040, 1440);
    let vp = map::world_for_viewport(w, h);
    let focus = map::screen_to_tile(&vp, w as f32 * 0.5, h as f32 * 0.5);
    let mut s = Sim::with_focus_in(seed, Pace::Month, vp.w, vp.h, focus, Some(biome));
    s.ending.world_days = 1e9;
    let sky = (0.30 * h as f32) as i32;
    s.set_viewport(vp.origin.0, vp.origin.1 + sky, w, h);
    s.set_horizon(sky, 160);
    s.run_to(8.0 * 86400.0);
    s.plan_rail();
    s.run_to(days * 86400.0);
    s.plan_rail();
    s
}

/// B262 round 2: every deck in the product (marina pontoon, harbour piers,
/// jetty decks) touches land by a face and lies below the land line, and a
/// pontoon is a walkway (one tile wide), not a raft. 10 seeds of sea, lake and
/// islands.
#[test]
#[ignore]
fn every_deck_touches_land_and_is_below_the_land_line() {
    let seeds: u64 = std::env::var("B262_DECK_SEEDS").ok().and_then(|v| v.parse().ok()).unwrap_or(10);
    let (mut decks, mut marinas) = (0, 0);
    for biome in [Biome::Temperate, Biome::Islands, Biome::Lagoon] {
        for seed in 1..=seeds {
            let s = found_below_line(seed, biome, 45.0);
            let land = |x: i32, y: i32| s.map.in_bounds(x, y) && !s.map.at(x, y).is_water();
            let touches = |t: &[(i32, i32)]| t.iter().any(|&(x, y)| [(1, 0), (-1, 0), (0, 1), (0, -1)].iter().any(|&(dx, dy)| land(x + dx, y + dy)));
            let mut check = |what: &str, tiles: Vec<(i32, i32)>| {
                decks += 1;
                assert!(touches(&tiles), "{biome:?} seed {seed}: {what} touches no land");
                assert!(s.clear_of_belt(&tiles, 0), "{biome:?} seed {seed}: {what} is over the land line");
            };
            if let Some(z) = s.rail.marina {
                marinas += 1;
                assert!(z.w.min(z.h) == 1, "{biome:?} seed {seed}: a marina {}x{} is a raft", z.w, z.h);
                check("the marina", (z.y..z.y + z.h).flat_map(|y| (z.x..z.x + z.w).map(move |x| (x, y))).collect());
            }
            if let Some(h) = &s.rail.harbour {
                for p in &h.piers {
                    check("a pier", p.clone());
                }
            }
            for j in &s.rail.isles.jetties {
                check("a jetty", j.deck.clone());
            }
        }
    }
    println!("B262 decks: {decks} decks checked, {marinas} marinas");
    assert!(decks > 0);
}
