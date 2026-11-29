//! B251 stage 1+2: rewilding and the woods' life.

use map::{Biome, Prop};

use crate::nature::{Life, CAUSE_DEMOLISHED};
use crate::{LotKind, Pace, Sim};

const DAY: f64 = 86400.0;

/// A larger map for the fires: room for wild land beyond a grown town.
fn country(seed: u64, biome: Biome, days: f64) -> Sim {
    let mut s = Sim::with_focus_in(seed, Pace::Month, 110, 110, (55.0, 55.0), Some(biome));
    s.postpone_ending();
    s.run_to(days * DAY);
    s
}

fn town(seed: u64, biome: Biome, days: f64) -> Sim {
    let mut s = Sim::with_focus_in(seed, Pace::Month, 71, 71, (35.0, 35.0), Some(biome));
    s.postpone_ending();
    s.run_to(days * DAY);
    s
}

/// Stage 3: nature runs on the world's real life clock. Move it (and the sim
/// with it, at the month pace one to one) to real time `rt`.
fn real_to(s: &mut Sim, rt: f64) {
    while s.smooth_ending_time() < rt - 1e-6 {
        let left = rt - s.smooth_ending_time();
        s.advance(left.min(3600.0));
    }
}

/// Run `d` nature days on from now.
fn nature_on(s: &mut Sim, d: f64) {
    let rt = s.smooth_ending_time() + d / crate::nature::NATURE_PER_REAL * DAY;
    real_to(s, rt);
}

/// The first finished house's plot.
fn a_house(s: &Sim) -> (i32, i32, i32, i32) {
    let l = s
        .lots
        .iter()
        .find(|l| l.kind == LotKind::House && l.finished())
        .expect("a finished house");
    (l.x, l.y, l.w, l.h)
}

fn plot_props(s: &Sim, r: (i32, i32, i32, i32)) -> Vec<Prop> {
    let mut v = Vec::new();
    for y in r.1..r.1 + r.3 {
        for x in r.0..r.0 + r.2 {
            if s.nature.cells.contains_key(&(x, y)) {
                v.push(s.map.at(x, y).prop);
            }
        }
    }
    v
}

fn count(v: &[Prop], f: impl Fn(&Prop) -> bool) -> usize {
    v.iter().filter(|p| f(p)).count()
}

#[test]
fn a_demolished_plot_follows_succession_in_the_real_order() {
    let mut s = town(5, Biome::Temperate, 12.0);
    let r = a_house(&s);
    assert!(s.demolish_lots_at(r.0, r.1, r.2, r.3) > 0);
    let cells = plot_props(&s, r);
    assert!(!cells.is_empty(), "the plot became nature's");
    assert!(s.nature.cells.values().any(|c| c.life == Life::Rewild && c.cause == CAUSE_DEMOLISHED));
    // Day 0: rubble and bare earth, nothing growing.
    assert!(count(&cells, |p| matches!(p, Prop::Rubble(_))) > 0, "rubble at day 0: {cells:?}");
    assert_eq!(count(&cells, |p| matches!(p, Prop::Sapling { .. } | Prop::Tree { .. } | Prop::Scrub(_))), 0);
    let r0 = s.smooth_ending_time();
    let at = |s: &mut Sim, d: f64| {
        real_to(s, r0 + d / crate::nature::NATURE_PER_REAL * DAY);
        plot_props(s, r)
    };
    // Day 7: weeds and grass, the rubble going green, no trees yet.
    let d3 = at(&mut s, 3.0);
    eprintln!("day 0 {cells:?}\nday 3 {d3:?}");
    let d7 = at(&mut s, 7.0);
    eprintln!("day 7 {d7:?}");
    assert!(
        count(&d7, |p| matches!(p, Prop::Meadow(_) | Prop::TallGrass(_) | Prop::Rubble(_) | Prop::Scrub(_))) == d7.len(),
        "{d7:?}"
    );
    assert_eq!(count(&d7, |p| matches!(p, Prop::Tree { .. })), 0, "{d7:?}");
    for p in &d7 {
        if let Prop::Rubble(v) = p {
            assert!(v >> 2 >= 1, "the weeds have reached the rubble by day 7");
        }
    }
    // Day 30: shrubs and saplings.
    let d30 = at(&mut s, 30.0);
    eprintln!("day 30 {d30:?}");
    if !d30.is_empty() {
        assert!(count(&d30, |p| matches!(p, Prop::Sapling { .. } | Prop::Scrub(_))) > 0, "{d30:?}");
        assert_eq!(count(&d30, |p| matches!(p, Prop::Rubble(_))), 0, "rubble gone under the scrub");
    }
    // Day 120: a wood (unless the city took the plot back, which it may).
    let d120 = at(&mut s, 120.0);
    if !d120.is_empty() {
        assert!(count(&d120, |p| matches!(p, Prop::Tree { .. })) > 0, "{d120:?}");
    }
}

#[test]
fn the_city_can_build_over_a_rewilding_plot() {
    let mut s = town(5, Biome::Temperate, 12.0);
    let r = a_house(&s);
    s.demolish_lots_at(r.0, r.1, r.2, r.3);
    let (&(x, y), c0) = s.nature.cells.iter().next().expect("a cell");
    let since0 = c0.since;
    // A street is laid across one tile: nature lets go of it at the next look.
    let mut t = s.map.at(x, y);
    t.kind = map::Kind::Dirt;
    t.prop = Prop::None;
    s.write(x, y, t);
    nature_on(&mut s, 2.0 / 24.0);
    // (The town may tidy a lone lane tile away again; either way the tile is
    // no longer nature's.)
    // The cell written over is gone (if the town later staked and gave up the
    // tile again, nature starts a new one there, which is younger).
    assert!(s.nature.cells.get(&(x, y)).is_none_or(|c| c.since > since0), "{:?}", s.nature.cells.get(&(x, y)));
    assert!(!matches!(s.map.at(x, y).prop, Prop::Rubble(_) | Prop::Sapling { .. }));
}

#[test]
fn nothing_wild_stands_on_a_lane_a_lot_or_water() {
    for (seed, biome) in [(3, Biome::Temperate), (8, Biome::Tropical), (4, Biome::Alpine)] {
        let mut s = town(seed, biome, 14.0);
        nature_on(&mut s, 40.0);
        for (&(x, y), _) in &s.nature.cells {
            let t = s.map.at(x, y);
            assert!(!t.kind.is_worked() && !t.is_water(), "{biome:?} cell on {:?} at {x},{y}", t.kind);
            assert!(!s.lots.iter().any(|l| l.covers(x, y)), "{biome:?} cell under a lot at {x},{y}");
        }
    }
}

#[test]
fn the_woods_seed_their_edges_and_old_trees_die_and_fall() {
    let mut s = town(3, Biome::Temperate, 12.0);
    nature_on(&mut s, 45.0);
    let st = s.nature.stats;
    assert!(st.seeded > 10, "seeds took at the woods' edges: {st:?}");
    assert!(st.died > 0, "trees died: {st:?}");
    let shown = |f: &dyn Fn(&Prop) -> bool| s.nature.cells.values().filter(|c| f(&c.shown)).count();
    assert!(shown(&|p| matches!(p, Prop::Sapling { .. })) > 0);
    assert!(shown(&|p| matches!(p, Prop::Snag { .. } | Prop::Log(_))) > 0, "{st:?}");
    // Hourly tick budget (debug or release, a 71x71 map): well under a ms.
    assert!(st.max_tick_us < 20_000, "{st:?}");
}

#[test]
fn the_tundra_stays_low() {
    let mut s = town(6, Biome::Tundra, 12.0);
    let Some(l) = s.lots.iter().find(|l| l.finished() && l.kind != LotKind::Park).cloned() else {
        return;
    };
    s.demolish_lots_at(l.x, l.y, l.w, l.h);
    nature_on(&mut s, 150.0);
    for c in s.nature.cells.values().filter(|c| c.life == Life::Rewild) {
        assert!(!matches!(c.shown, Prop::Sapling { .. } | Prop::Tree { .. }), "{:?}", c.shown);
    }
}

#[test]
fn nature_is_deterministic_and_survives_a_save() {
    let mut a = town(5, Biome::Temperate, 12.0);
    let r = a_house(&a);
    a.demolish_lots_at(r.0, r.1, r.2, r.3);
    nature_on(&mut a, 9.5);
    let dir = std::env::temp_dir().join("citylive-b251");
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("nature.sav");
    a.save(&p).unwrap();
    let mut b = Sim::load(&p).unwrap();
    assert_eq!(a.nature.cells, b.nature.cells);
    for (&(x, y), _) in &a.nature.cells {
        assert_eq!(a.map.at(x, y).prop, b.map.at(x, y).prop, "prop at {x},{y}");
        assert_eq!(a.map.at(x, y).kind, b.map.at(x, y).kind, "ground at {x},{y}");
    }
    // Both run on and the plot agrees (the town around it may trail a
    // never-stopped one, PLAN's GROW note, which moves the woods' edges).
    let r2 = a.smooth_ending_time() + 6.0 / crate::nature::NATURE_PER_REAL * DAY;
    real_to(&mut a, r2);
    real_to(&mut b, r2);
    let plot = |s: &Sim| -> Vec<_> {
        s.nature.cells.iter().filter(|(_, c)| c.life == Life::Rewild).map(|(k, c)| (*k, *c)).collect()
    };
    assert_eq!(plot(&a), plot(&b));
    // And save -> load -> save is byte-identical.
    let p2 = dir.join("nature2.sav");
    let p3 = dir.join("nature3.sav");
    a.save(&p2).unwrap();
    Sim::load(&p2).unwrap().save(&p3).unwrap();
    assert_eq!(std::fs::read(&p2).unwrap(), std::fs::read(&p3).unwrap());
    let _ = std::fs::remove_dir_all(&dir);
}

/// The desktop's own older saves still load (v25 and before carry no nature).
#[test]
fn old_saves_still_load() {
    let dir = std::path::Path::new("/mnt/storage/citylive-iso/saves");
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    // B307 r7: every save in the folder must load. Only a save written before
    // nature's cells (save v33, B251) must come back without any: the folder
    // also holds newer saves (the B309 gate writes a v35 one there), which
    // carry their own cells. The version is the u32 after the magic.
    let (mut n, mut old) = (0, 0);
    for e in rd.flatten() {
        let p = e.path();
        if p.extension().and_then(|x| x.to_str()) != Some("sav") {
            continue;
        }
        let bytes = std::fs::read(&p).unwrap();
        let version = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
        let s = Sim::load(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
        if version < 33 {
            assert!(s.nature.cells.is_empty(), "{} (v{version}): a pre-nature save grew nature cells", p.display());
            old += 1;
        }
        n += 1;
    }
    eprintln!("{n} saves loaded, {old} from before nature");
    assert!(n == 0 || old > 0, "no pre-nature save left to check");
}

// --- stage 3 review fixes ------------------------------------------------------

#[test]
fn nature_runs_on_the_real_clock_not_the_pace() {
    // A fast-forward (sim time only) leaves a plot as it was; real time moves it.
    let mut s = town(5, Biome::Temperate, 12.0);
    let r = a_house(&s);
    s.demolish_lots_at(r.0, r.1, r.2, r.3);
    let t = s.time + 30.0 * DAY;
    s.run_to(t);
    let d = plot_props(&s, r);
    assert!(d.iter().all(|p| !matches!(p, Prop::Scrub(_) | Prop::Sapling { .. })), "sim days alone grew it: {d:?}");
    // Three real days: rubble to brambles and the first saplings (36 nature days).
    nature_on(&mut s, 36.0);
    let d = plot_props(&s, r);
    if !d.is_empty() {
        assert!(d.iter().any(|p| matches!(p, Prop::Scrub(_) | Prop::Sapling { .. } | Prop::Tree { .. })), "{d:?}");
    }
}

#[test]
fn rubble_is_as_big_as_what_fell() {
    let mut s = town(3, Biome::Temperate, 40.0);
    let Some(l) = s.lots.iter().filter(|l| l.finished()).max_by_key(|l| l.storeys).cloned() else {
        return;
    };
    let want = crate::nature::size_class(l.storeys);
    s.demolish_lots_at(l.x, l.y, l.w, l.h);
    let sizes: Vec<u8> = s
        .nature
        .cells
        .values()
        .filter(|c| c.cause == CAUSE_DEMOLISHED)
        .map(|c| c.size)
        .collect();
    assert!(!sizes.is_empty());
    assert!(sizes.contains(&want), "a {}-storey {:?} left heaps of size {want}: {sizes:?}", l.storeys, l.kind);
    let heaps: Vec<u8> = s.nature.cells.values().filter_map(|c| if let Prop::Rubble(v) = c.shown { Some((v >> 4) & 3) } else { None }).collect();
    assert!(heaps.contains(&want), "{heaps:?}");
}

#[test]
fn a_plot_cleared_in_a_bust_stays_derelict_for_a_few_real_days() {
    let mut s = town(5, Biome::Temperate, 12.0);
    s.civics.mood = -0.9;
    let r = a_house(&s);
    s.demolish_lots_at(r.0, r.1, r.2, r.3);
    let rt = s.smooth_ending_time();
    let hold = s.nature.holds.iter().find(|h| h.until.is_finite()).copied().expect("a derelict hold");
    let days = (hold.until - rt) / DAY;
    assert!((2.0..=5.0).contains(&days), "{days}");
    assert!(s.nature_held(r.0, r.1, r.2, r.3));
    // Gone once its days are up.
    real_to(&mut s, hold.until + 60.0);
    assert!(!s.nature.holds.iter().any(|h| h.until == hold.until));
}

// --- stage 3: wildfires ----------------------------------------------------------

/// A fuel tile well away from the town, in the map's north half (so a fire
/// driven from the north has room to run).
fn wild_fuel(s: &Sim) -> (i32, i32) {
    let (cover, _) = s.nature_cover();
    let w = s.map.w;
    let mut best: Option<(f32, (i32, i32))> = None;
    for y in 10..s.map.h / 2 {
        for x in 10..w - 10 {
            let (f, amt) = crate::wildfire::fuel_of(&s.map.at(x, y), s.map.biome);
            if f == 0 || amt < 0.4 {
                continue;
            }
            let near = (-6..=6).any(|dy| (-6..=6).any(|dx| cover[((y + dy) * w + x + dx) as usize] != 0));
            if near {
                continue;
            }
            let mut fuel = 0.0;
            for dy in -4..=4 {
                for dx in -4..=4 {
                    fuel += crate::wildfire::fuel_of(&s.map.at(x + dx, y + dy), s.map.biome).1;
                }
            }
            if best.is_none_or(|b| fuel > b.0) {
                best = Some((fuel, (x, y)));
            }
        }
    }
    best.expect("fuel in the wild").1
}

fn hot_dry(s: &mut Sim, wind_from: f32) {
    s.set_fire_air(22.0, Some(wind_from), 8);
    s.set_sky(&crate::SkyNote { heat: 0.6, ..Default::default() });
    s.set_wet(false);
}

#[test]
fn a_wildfire_runs_downwind_the_town_answers_and_it_goes_out() {
    let mut s = country(11, Biome::Savanna, 24.0);
    // From the north: it should run south.
    hot_dry(&mut s, 0.0);
    let (ox, oy) = wild_fuel(&s);
    assert!(s.ignite_wildfire(ox, oy));
    let r0 = s.smooth_ending_time();
    let (mut kinds, mut peak) = ([0usize; 4], 0usize);
    let mut out_at = None;
    for k in 1..=720 {
        real_to(&mut s, r0 + k as f64 * 10.0);
        let f = s.wildfires();
        peak = peak.max(f.burning.len());
        for u in &f.units {
            kinds[(u.kind as usize).min(3)] += 1;
        }
        if f.burning.is_empty() && f.lot_burns.is_empty() {
            out_at = Some(k as f64 * 10.0);
            break;
        }
    }
    let st = s.wildfires().stats;
    eprintln!("peak {peak}, burned {}, drops {}, lots {}, units {kinds:?}, out {out_at:?}", st.tiles_burned, st.drops, st.lots_lost);
    assert!(st.tiles_burned >= 15, "it spread: {st:?}");
    assert!(out_at.is_some_and(|t| t < 7200.0), "out within two real hours");
    // A city answers with engines, crews and bombers.
    assert!(kinds[crate::wildfire::U_ENGINE as usize] > 0 && kinds[crate::wildfire::U_CREW as usize] > 0, "{kinds:?}");
    assert!(kinds[crate::wildfire::U_BOMBER as usize] > 0, "{kinds:?}");
    // Downwind: the burned land lies mostly south of where it started.
    let burnt: Vec<(i32, i32)> = s
        .nature
        .cells
        .iter()
        .filter(|(_, c)| c.cause == crate::nature::CAUSE_BURNED)
        .map(|(k, _)| *k)
        .collect();
    assert!(!burnt.is_empty());
    let my = burnt.iter().map(|k| k.1 as f32).sum::<f32>() / burnt.len() as f32;
    let mx = burnt.iter().map(|k| k.0 as f32).sum::<f32>() / burnt.len() as f32;
    assert!(my - oy as f32 > (mx - ox as f32).abs() * 0.5 && my > oy as f32, "centroid {mx:.1},{my:.1} from {ox},{oy}");
    // The fire is told in the feed.
    let feed: Vec<String> = s.story_latest(60).into_iter().map(|l| l.text).collect();
    assert!(feed.iter().any(|t| t.contains("wildfire is out")), "{feed:?}");
}

#[test]
fn burned_land_goes_black_then_regrows() {
    let mut s = country(11, Biome::Temperate, 14.0);
    hot_dry(&mut s, 270.0);
    let (ox, oy) = wild_fuel(&s);
    s.ignite_wildfire(ox, oy);
    let r0 = s.smooth_ending_time();
    real_to(&mut s, r0 + 1800.0);
    let black = s.nature.cells.values().filter(|c| matches!(c.shown, Prop::Burnt(_)) || matches!(c.shown, Prop::Snag { variant, .. } if variant & 0x80 != 0)).count();
    assert!(black > 0, "burnt ground and charred snags");
    // No more fires while we watch it grow back.
    s.set_wet(true);
    real_to(&mut s, r0 + 4.0 * DAY);
    let burnt: Vec<_> = s.nature.cells.values().filter(|c| c.cause == crate::nature::CAUSE_BURNED).collect();
    let still = burnt.iter().filter(|c| matches!(c.shown, Prop::Burnt(_))).count();
    let green = burnt.iter().filter(|c| matches!(c.shown, Prop::Scrub(_) | Prop::TallGrass(_) | Prop::Sapling { .. } | Prop::Tree { .. })).count();
    assert_eq!(still, 0, "no ash left after four real days");
    assert!(green > 0, "it greens: {}", burnt.len());
}

#[test]
fn rain_all_but_stops_a_fire() {
    let mut s = country(11, Biome::Savanna, 14.0);
    hot_dry(&mut s, 0.0);
    s.set_wet(true);
    let (ox, oy) = wild_fuel(&s);
    s.ignite_wildfire(ox, oy);
    let r0 = s.smooth_ending_time();
    real_to(&mut s, r0 + 1200.0);
    let st = s.wildfires().stats;
    assert!(st.tiles_burned < 12, "{st:?}");
    assert!(s.wildfires().burning.is_empty(), "out in the rain");
}

#[test]
fn a_village_sends_volunteers_not_bombers() {
    let mut s = town(11, Biome::Savanna, 3.0);
    assert!(s.era() <= crate::Era::Village, "{:?}", s.era());
    hot_dry(&mut s, 0.0);
    // A patch of fuel the volunteers can walk to (not across the river).
    let home = s.fire_home();
    let start = s.walk_tile_near(home).expect("a street to start from");
    let (cover, _) = s.nature_cover();
    let mut site = None;
    'find: for r in 6..30i32 {
        for dy in -r..=r {
            for dx in -r..=r {
                if dx.abs().max(dy.abs()) != r {
                    continue;
                }
                let (x, y) = (home.0 + dx, home.1 + dy);
                if !s.map.in_bounds(x, y) || cover[(y * s.map.w + x) as usize] != 0 {
                    continue;
                }
                let (f, amt) = crate::wildfire::fuel_of(&s.map.at(x, y), s.map.biome);
                if f == 0 || amt < 0.4 {
                    continue;
                }
                if let Some(st) = s.stand_tile((x, y), start, 0) {
                    if crate::grid::route_walk(&s.map, start, st, 1, &Default::default()).is_some() {
                        site = Some((x, y));
                        break 'find;
                    }
                }
            }
        }
    }
    let (ox, oy) = site.expect("reachable fuel");
    s.ignite_wildfire(ox, oy);
    let r0 = s.smooth_ending_time();
    let mut kinds = [0usize; 4];
    for k in 1..=60 {
        real_to(&mut s, r0 + k as f64 * 10.0);
        for u in &s.wildfires().units {
            kinds[(u.kind as usize).min(3)] += 1;
        }
    }
    eprintln!("village: {:?} fires {:?}", s.wildfires().stats, s.wildfires().fires);
    assert_eq!(kinds[crate::wildfire::U_BOMBER as usize], 0, "{kinds:?}");
    assert_eq!(kinds[crate::wildfire::U_ENGINE as usize], 0, "{kinds:?}");
    assert!(kinds[crate::wildfire::U_VOLUNTEER as usize] > 0, "{kinds:?}");
}

#[test]
fn fire_is_rare_and_follows_the_land() {
    use crate::wildfire::land_rate;
    assert!(land_rate(Biome::Savanna) > land_rate(Biome::Temperate));
    assert!(land_rate(Biome::Temperate) > land_rate(Biome::Tropical));
    assert!(land_rate(Biome::Temperate) > land_rate(Biome::Tundra));
    for b in Biome::LIVE {
        let r = land_rate(b);
        assert!((0.0..=2.0).contains(&r), "{b:?}: {r} fires a week");
    }
    // A quiet world (no heat, no storms) with no fire staged: a whole real day
    // of a temperate town passes, at most rarely with one.
    let mut s = town(5, Biome::Temperate, 12.0);
    let r0 = s.smooth_ending_time();
    real_to(&mut s, r0 + DAY);
    assert!(s.wildfires().stats.fires <= 1, "{:?}", s.wildfires().stats);
}

#[test]
fn a_house_the_fire_takes_rewilds_from_charred_rubble_and_is_held() {
    let mut s = town(5, Biome::Temperate, 12.0);
    let r = a_house(&s);
    let storeys = s.lots.iter().find(|l| l.x == r.0 && l.y == r.1).unwrap().storeys;
    // A fire at its edge: start it burning beside the house, and the house
    // already burning its full time.
    let rt = s.smooth_ending_time();
    s.nature.fire.last_tick = (rt / crate::wildfire::FIRE_TICK).floor() * crate::wildfire::FIRE_TICK;
    s.nature.fire.lot_burns.push(crate::wildfire::LotBurn { x: r.0, y: r.1, w: r.2, h: r.3, since: rt - 1000.0, storeys, fire: 1 });
    real_to(&mut s, rt + 30.0);
    assert!(!s.lots.iter().any(|l| l.x == r.0 && l.y == r.1), "the house fell in");
    let cells: Vec<_> = s.nature.cells.iter().filter(|(k, _)| k.0 >= r.0 && k.1 >= r.1 && k.0 < r.0 + r.2 && k.1 < r.1 + r.3).collect();
    assert!(!cells.is_empty());
    assert!(cells.iter().all(|(_, c)| c.cause == crate::nature::CAUSE_BURNT_LOT));
    assert!(cells.iter().any(|(_, c)| matches!(c.shown, Prop::Rubble(v) if v & crate::nature::RUBBLE_CHARRED != 0)), "charred rubble");
    assert!(s.nature_held(r.0, r.1, r.2, r.3), "held derelict");
}

#[test]
fn a_fire_survives_a_save() {
    let mut a = country(11, Biome::Savanna, 24.0);
    hot_dry(&mut a, 0.0);
    let (ox, oy) = wild_fuel(&a);
    a.ignite_wildfire(ox, oy);
    let r0 = a.smooth_ending_time();
    real_to(&mut a, r0 + 200.0);
    assert!(!a.wildfires().burning.is_empty());
    let dir = std::env::temp_dir().join("citylive-b251-fire");
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("fire.sav");
    a.save(&p).unwrap();
    let b = Sim::load(&p).unwrap();
    assert_eq!(a.wildfires().burning, b.wildfires().burning);
    assert_eq!(a.wildfires().units, b.wildfires().units);
    assert_eq!(a.wildfires().fires, b.wildfires().fires);
    assert_eq!(a.nature.holds, b.nature.holds);
    let live = |s: &Sim| -> Vec<((i32, i32), crate::nature::Cell)> {
        s.nature.cells.iter().filter(|(k, c)| crate::nature::live_cell(&s.map, k.0, k.1, c)).map(|(k, c)| (*k, *c)).collect()
    };
    let (la, lb) = (live(&a), live(&b));
    for (x, y) in la.iter().zip(lb.iter()) {
        assert_eq!(x, y, "cells");
    }
    assert_eq!(la.len(), lb.len(), "cells");
    assert_eq!(a.nature.stats, b.nature.stats, "stats");
    assert_eq!(a.nature.told, b.nature.told, "told");
    assert_eq!(a.wildfires().wet, b.wildfires().wet, "wet");
    assert_eq!(
        (a.wildfires().last_tick, a.wildfires().last_check, a.wildfires().next_id, a.wildfires().last_out, a.wildfires().stats.tiles_burned, a.wildfires().stats.drops),
        (b.wildfires().last_tick, b.wildfires().last_check, b.wildfires().next_id, b.wildfires().last_out, b.wildfires().stats.tiles_burned, b.wildfires().stats.drops),
        "clocks"
    );
    // save -> load -> save is byte-identical with a fire on.
    let p2 = dir.join("fire2.sav");
    b.save(&p2).unwrap();
    let (x1, x2) = (std::fs::read(&p).unwrap(), std::fs::read(&p2).unwrap());
    if x1 != x2 {
        let i = x1.iter().zip(&x2).position(|(a, b)| a != b);
        panic!("saves differ: lengths {} {}, first byte {:?}", x1.len(), x2.len(), i);
    }
    let _ = std::fs::remove_dir_all(&dir);
}
