//! B223: a city founds and grows on every landform (T92 middle 60 %), with no
//! building on a cliff or in the water. Seven sim days on the product frame
//! (7040x1440). Heavy: `cargo test --release -p sim recipe_tests -- --ignored --test-threads=2`.

use crate::{Pace, Sim};
use map::{Landform, WorldRecipe};

fn grow(seed: u64, recipe: Option<WorldRecipe>, days: f64) -> Sim {
    let (fw, fh) = (7040, 1440);
    let vp = map::world_for_viewport(fw, fh);
    let focus = map::screen_to_tile(&vp, fw as f32 * 0.5, fh as f32 * 0.5);
    let mut s = match recipe {
        Some(r) => Sim::with_focus_recipe(seed, Pace::Month, vp.w, vp.h, focus, r),
        None => Sim::with_focus_in(seed, Pace::Month, vp.w, vp.h, focus, Some(map::Biome::Temperate)),
    };
    s.ending.world_days = 1e9;
    let sky = (0.30 * fh as f32) as i32;
    s.set_viewport(vp.origin.0, vp.origin.1 + sky, fw, fh);
    s.set_horizon(sky, 160);
    s.run_to(days * 86400.0);
    s
}

/// Lots standing on ground that steps more than one level (a cliff) or on water.
fn bad_ground(s: &Sim) -> (usize, usize) {
    let (mut cliff, mut wet) = (0, 0);
    for l in &s.lots {
        let (mut lo, mut hi) = (u8::MAX, 0u8);
        let mut water = false;
        for y in l.y..l.y + l.h {
            for x in l.x..l.x + l.w {
                let t = s.map.at(x, y);
                lo = lo.min(t.min_level());
                hi = hi.max(t.max_level());
                water |= t.is_water();
            }
        }
        if hi > lo + 1 {
            cliff += 1;
        }
        if water {
            wet += 1;
        }
    }
    (cliff, wet)
}

#[test]
#[ignore]
fn a_city_grows_on_every_landform() {
    let days = 7.0;
    let seed = 3u64;
    let base = grow(seed, None, days);
    let base_pop = base.population();
    println!(
        "legacy temperate seed {seed}: pop {base_pop} lots {} era {:?} audit {}",
        base.lots.len(),
        base.era(),
        crate::audit::audit(&base).summary()
    );
    // Round 2: a canyon in both arrangements (the city on the floor, on the rim).
    let mut cases: Vec<(Landform, Option<u8>)> = Vec::new();
    for lf in Landform::BUILT {
        if lf == Landform::Canyon {
            cases.push((lf, Some(1)));
            cases.push((lf, Some(0)));
        } else {
            cases.push((lf, None));
        }
    }
    for (lf, form) in cases {
        for land in [map::Biome::Temperate, map::Biome::Desert, map::Biome::Tundra] {
            let mut r = WorldRecipe::roll(seed, Some(land));
            r.landform = lf;
            if let Some(f) = form {
                r.form = (r.form & !1) | f;
            }
            if lf == Landform::Coast && r.water.coast == 0 {
                r.water.coast = 1;
            }
            if lf == Landform::Delta && r.water.coast == 0 {
                r.water.lake = true;
            }
            let t0 = std::time::Instant::now();
            let s = grow(seed, Some(r.clone()), days);
            let rep = crate::audit::audit(&s);
            let (cliff, wet) = bad_ground(&s);
            println!(
                "{:>12} {:>9}: pop {:>5} lots {:>4} era {:?} cliff-lots {cliff} wet-lots {wet} audit [{}] ({:.0} s) | {}",
                r.label().split(" / ").next().unwrap_or(""),
                land.name(),
                s.population(),
                s.lots.len(),
                s.era(),
                rep.summary(),
                t0.elapsed().as_secs_f64(),
                s.chronicle.entries.first().map(|e| e.text.as_str()).unwrap_or("")
            );
            assert!(s.population() > 0 && !s.lots.is_empty(), "{lf:?} {land:?}: no city");
            assert!(
                s.population() as f32 >= 0.5 * base_pop as f32,
                "{lf:?} {land:?}: pop {} vs legacy {base_pop}",
                s.population()
            );
            assert_eq!(wet, 0, "{lf:?} {land:?}: a lot in the water");
            assert_eq!(cliff, 0, "{lf:?} {land:?} form {form:?}: a lot on a cliff");
            assert_eq!(rep.count(crate::audit::Overlap::BuildingWater), 0, "{lf:?} {land:?}");
            assert!(s.chronicle.entries.first().is_some_and(|e| e.text.starts_with("Founded")));
        }
    }
}

/// A recipe world saves and loads back to the same land and recipe; a world
/// rolled after an ending has a recipe of its own.
#[test]
fn a_recipe_world_round_trips_through_a_save() {
    let vp = map::world_for_viewport(960, 540);
    let focus = map::screen_to_tile(&vp, 480.0, 270.0);
    let r = WorldRecipe::roll(11, Some(map::Biome::Desert));
    let mut s = Sim::with_focus_recipe(11, Pace::Month, vp.w, vp.h, focus, r.clone());
    s.run_to(86400.0);
    let dir = std::env::temp_dir().join(format!("b223-save-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("w.sav");
    s.save(&p).unwrap();
    let back = Sim::load(&p).unwrap();
    assert_eq!(back.map.recipe, r);
    assert_eq!(back.hash(), s.hash(), "the reloaded city is the city that was saved");
    assert_eq!(back.map.water_class, s.map.water_class, "on the same land");
    let _ = std::fs::remove_dir_all(&dir);
    let next = WorldRecipe::roll(12, Some(map::Biome::Desert));
    assert!(next.version > 0 && (next != r));
}

/// B223 (brief item 7): the world after an ending is its own world — the recipe
/// is rolled for the *new* seed, and with the generator off (what the product
/// runs today) the same entry point still gives the old generator's map.
#[test]
fn a_world_after_an_ending_gets_a_recipe_of_its_own() {
    let vp = map::world_for_viewport(960, 540);
    let biome = map::Biome::Desert;
    let mut seen = std::collections::HashSet::new();
    for seed in 1..=12u64 {
        let m = crate::next_world_map_in(seed, vp.w, vp.h, biome, true).expect("a world");
        assert!(!m.recipe.is_legacy(), "seed {seed}: the next world carries a recipe");
        assert_eq!(m.recipe, WorldRecipe::roll(seed, Some(biome)), "seed {seed}");
        seen.insert(m.recipe);
    }
    assert!(seen.len() >= 2, "the next world is not this world's world");
    let old = crate::next_world_map_in(3, vp.w, vp.h, biome, false).expect("a world");
    assert!(old.recipe.is_legacy());
    let same = map::generate_with(3, vp.w, vp.h, Some(biome)).expect("a world");
    assert_eq!(old.tiles, same.tiles, "with the switch off the next world is the old world");
}
