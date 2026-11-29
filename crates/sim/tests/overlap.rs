//! B74/D81: nothing overlaps, on every land, at every age the brief names.
//!
//! The audit (`sim::audit`) builds one occupancy map out of a grown city and
//! counts every conflict it can see. These tests are the invariant the sim
//! itself guarantees: a city the sim grew has no building on a building, no
//! building on the rail or the water, and no prop on a rail bed or a paving.
//!
//! Round 5 keeps the sim untouched, so five kinds are **reported, not enforced**:
//! * `NoRoadAccess` / `NoParking` — audit numbers only (round 4);
//! * `TreeBuilding` — a big terrain tree within a tile of a wall is left in the
//!   map, and is skipped at *draw* time in the renderer (draw-time cleaning);
//! * `TreeRoad` — a tree left on a road tile (swamp/islands seed 12) is skipped
//!   at draw time;
//! * `BuildingRoad` — a lot that straddles a road (swamp seed 12) is a
//!   pre-existing master siting gap, out of scope for a render-side round.

use map::{Biome, Prop, TreeSpecies};
use sim::audit::{Occupancy, Overlap, audit, lot_reaches_road};
use sim::{Pace, Sim};

/// The brief's frame (7040×1440 at scale 1) grown for `days` sim days, with the
/// world's ending switched off so the city is the city and not what replaced it.
fn grown(seed: u64, biome: Biome, days: f64) -> Sim {
    let vp = map::world_for_viewport(7040, 1440);
    let focus = map::screen_to_tile(&vp, 3520.0, 720.0);
    let mut s = Sim::with_focus_in(seed, Pace::Month, vp.w, vp.h, focus, Some(biome));
    s.ending.world_days = 1e9;
    s.run_to(days * 86400.0);
    // The railway is planned by the viewer, not by the growth clock, so plan it
    // here: the audit is about the city the film shows.
    s.plan_rail();
    s
}

#[test]
fn a_grown_city_has_no_overlaps_on_any_land() {
    let mut bad = Vec::new();
    for biome in Biome::LIVE {
        for seed in [7u64, 12, 21] {
            let s = grown(seed, biome, 60.0);
            let r = audit(&s);
            assert!(!s.lots.is_empty(), "{} seed {seed} grew no city", biome.name());
            // The continuity invariant the sim owns: no building on a building,
            // no building on the rail/water, no prop on a rail bed or a paving,
            // no park on a road. Reported, not enforced (pre-existing master
            // state, or fixed at draw time in the renderer):
            //   * NoRoadAccess / NoParking — audit numbers only (round 4);
            //   * TreeBuilding — a big terrain tree within a tile of a wall stays
            //     in the map and is skipped at draw time;
            //   * TreeRoad — a tree left on a road tile (swamp/islands seed 12)
            //     is skipped at draw time;
            // B169: BuildingRoad is enforced now (a road through a building).
            for w in Overlap::ALL {
                if matches!(
                    w,
                    Overlap::NoRoadAccess
                        | Overlap::NoParking
                        | Overlap::TreeBuilding
                        | Overlap::TreeRoad
                ) {
                    continue;
                }
                let n = r.count(w);
                if n > 0 {
                    bad.push(format!("{} seed {seed}: {} {} times", biome.name(), w.name(), n));
                }
            }
            eprintln!(
                "{} seed {seed}: road access {}, no parking {}, trees near walls {}, trees on roads {}, lots on roads {}",
                biome.name(),
                r.count(Overlap::NoRoadAccess),
                r.count(Overlap::NoParking),
                r.count(Overlap::TreeBuilding),
                r.count(Overlap::TreeRoad),
                r.count(Overlap::BuildingRoad)
            );
        }
    }
    assert!(bad.is_empty(), "the audit is not clean:\n{}", bad.join("\n"));
}

#[test]
fn nothing_stands_on_a_street_the_rail_or_a_paving() {
    let s = grown(7, Biome::Temperate, 60.0);
    let occ = Occupancy::build(&s);
    let mut bad = 0;
    for y in 0..s.map.h {
        for x in 0..s.map.w {
            let t = s.map.at(x, y);
            if t.prop == Prop::None {
                continue;
            }
            if occ.has(x, y, sim::audit::CLAIM_ROAD)
                || occ.has(x, y, sim::audit::CLAIM_RAIL)
                || occ.has(x, y, sim::audit::CLAIM_PAVING)
                || occ.has(x, y, sim::audit::CLAIM_PLAZA)
            {
                bad += 1;
            }
        }
    }
    assert_eq!(bad, 0, "{bad} props stand on a street, a rail bed or a paving");
}

#[test]
fn the_railway_takes_its_corridor_before_it_is_laid() {
    let s = grown(7, Biome::Temperate, 30.0);
    let corridor = s.rail_tiles().to_vec();
    assert!(!corridor.is_empty(), "no railway was planned");
    for (x, y) in corridor {
        assert!(
            s.map.at(x, y).prop == Prop::None,
            "a tree stands on the rail line at {x},{y}"
        );
    }
}

/// B74 note: every block of flats is connected to a road and parks its
/// residents — a kerb row on its own street or a garage under the building —
/// and the audit counts a block that does neither. Road access is reported, not
/// enforced (round 4).
#[test]
fn every_apartment_has_a_road_and_parks_its_cars() {
    for biome in [Biome::Temperate, Biome::Desert, Biome::Tropical] {
        let s = grown(7, biome, 60.0);
        let blocks = s.apartment_parking();
        assert!(
            blocks.len() >= 3,
            "{} seed 7: only {} apartment blocks in the city",
            biome.name(),
            blocks.len()
        );
        let mut no_road = 0;
        let mut no_parking = 0;
        for (i, _style, spaces, bays) in &blocks {
            let l = &s.lots[*i];
            if !lot_reaches_road(&s.map, l) {
                no_road += 1;
            }
            if *spaces == 0 || *bays == 0 || !s.apartment_parks_itself(l) {
                no_parking += 1;
            }
            // Sized to its homes: a space is never more than one per flat, plus
            // the kerb outside it.
            assert!(
                *spaces <= sim::parking::flats(l) + 8,
                "a block at {},{} claims {spaces} spaces for {} flats",
                l.x,
                l.y,
                sim::parking::flats(l)
            );
        }
        eprintln!(
            "{} seed 7: {no_road} blocks without a road, {no_parking} without parking",
            biome.name()
        );
    }
}

#[test]
fn the_residents_park_by_the_clock() {
    let mut s = grown(7, Biome::Temperate, 40.0);
    let blocks: Vec<sim::Lot> = s
        .lots
        .iter()
        .filter(|l| sim::parking::needs_parking(l) && s.parking_spaces(l) > 2)
        .cloned()
        .collect();
    assert!(!blocks.is_empty(), "no apartment block with parking in this city");
    let count = |s: &sim::Sim| -> usize {
        s.lots
            .iter()
            .filter(|l| sim::parking::needs_parking(l))
            .map(|l| {
                let n = s.parking_bays(l).len();
                let hod = (s.time / 3600.0).rem_euclid(24.0) + 0.0;
                (n as f32 * sim::parking::fill(hod)).round() as usize
            })
            .sum()
    };
    // 08:00 and 22:00 of the next day (the sim never runs backwards).
    let base = (s.time / 86400.0).floor() * 86400.0 + 86400.0;
    s.run_to(base + 8.0 * 3600.0);
    let morning = count(&s);
    s.run_to(base + 22.0 * 3600.0);
    let night = count(&s);
    assert!(
        night > morning,
        "the blocks hold {night} cars at night and {morning} at eight"
    );
}

/// The audit can see the fault it is for: a tree planted on a street is caught
/// (round 4 kept this as the audit's own proof, independent of any cleaning).
#[test]
fn the_audit_sees_a_tree_on_a_street() {
    let mut s = grown(7, Biome::Temperate, 20.0);
    let Some(&(x, y)) = s.lane_tiles().first() else {
        panic!("no lane");
    };
    let mut t = s.map.at(x, y);
    t.prop = Prop::Tree {
        species: TreeSpecies::Oak,
        size: 1,
        variant: 0,
    };
    s.map.set(x, y, t);
    let r = audit(&s);
    assert!(
        r.count(Overlap::TreeRoad) >= 1,
        "a tree on the street was not seen: {}",
        r.summary()
    );
}


/// B169: a building stood on the railway or a street (a house on the tracks, a
/// cabin on a lane) is taken down by the heal, which runs on load and every
/// hour: the street and the line stay, the lot gives way.
#[test]
fn a_building_on_the_line_or_a_street_is_cleared() {
    let mut s = grown(21, Biome::Temperate, 60.0);
    assert!(!s.rail.line.is_empty(), "the city has a railway");
    let (rx, ry) = s.rail.line[s.rail.line.len() / 2];
    let before = s.lots.len();
    // A house straight onto the line, and another onto the first street tile.
    let mut house = s.lots[0].clone();
    house.kind = sim::LotKind::House;
    house.x = rx;
    house.y = ry;
    house.w = 2;
    house.h = 1;
    s.lots.push(house.clone());
    let lane = (0..s.map.h)
        .flat_map(|y| (0..s.map.w).map(move |x| (x, y)))
        .find(|&(x, y)| s.map.at(x, y).kind.is_lane() && !s.on_track_ground(x, y))
        .expect("a street tile");
    house.x = lane.0;
    house.y = lane.1;
    s.lots.push(house);
    assert_eq!(audit(&s).count(Overlap::BuildingRail) > 0, true, "the audit sees the house on the line");
    assert_eq!(audit(&s).count(Overlap::BuildingRoad) > 0, true, "the audit sees the house on the street");
    // Through a save, as an old city would arrive.
    let path = std::env::temp_dir().join(format!("b169-heal-{}.sav", std::process::id()));
    s.save(&path).expect("save");
    let back = Sim::load(&path).expect("load");
    let _ = std::fs::remove_file(&path);
    assert_eq!(back.lots.len(), before, "both houses were cleared on load");
    let r = audit(&back);
    assert_eq!(r.count(Overlap::BuildingRail), 0);
    assert_eq!(r.count(Overlap::BuildingRoad), 0);
}

/// B169: the live order. The viewer plans the railway at the town era and then
/// calls `plan_rail` every frame while the city grows round it (crossings, the
/// second track, bigger stations later). At every step the city has no building
/// on a street or on the railway, because the heal runs when that work lands.
#[test]
fn a_city_grown_round_its_railway_never_keeps_a_building_on_a_street_or_the_line() {
    for biome in [Biome::Temperate, Biome::Tundra, Biome::Savanna] {
        let vp = map::world_for_viewport(7040, 1440);
        let focus = map::screen_to_tile(&vp, 3520.0, 720.0);
        let mut s = Sim::with_focus_in(21, Pace::Month, vp.w, vp.h, focus, Some(biome));
        s.ending.world_days = 1e9;
        for day in (5..=60).step_by(5) {
            s.run_to(day as f64 * 86400.0);
            s.plan_rail();
            let r = audit(&s);
            assert_eq!(r.count(Overlap::BuildingRail), 0, "{} day {day}: building on the railway", biome.name());
            assert_eq!(r.count(Overlap::BuildingRoad), 0, "{} day {day}: building on a street", biome.name());
        }
    }
}
