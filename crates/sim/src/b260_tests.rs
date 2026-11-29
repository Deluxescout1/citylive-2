//! B260: the frame's lot grid (`people::LotGrid`) answers exactly what the scan
//! over every lot answers, and the wallpaper's people are the same with it.
//!
//! The grid exists for speed (B202's per-figure lookups scanned every lot, 25-30
//! ms of a 33 ms frame on the owner's desktop save); these tests pin that it changes
//! nothing but the time.

use crate::people::{self, LotGrid, World};
use crate::{Pace, Sim};

fn worlds() -> Vec<(&'static str, Sim)> {
    let mut v = Vec::new();
    if let Some(s) = crate::motion_tests::fixture() {
        v.push(("desktop-dusk fixture", s));
    }
    let mut s = Sim::new(5, Pace::Month, 41, 41);
    s.run_to(20.0 * 86400.0);
    v.push(("seed 5, 20 days", s));
    v
}

#[test]
fn the_lot_grid_answers_as_the_scan_does() {
    for (name, s) in worlds() {
        let w = World { map: &s.map, lots: &s.lots, fields: &s.fields, seed: s.seed, motor: s.motor_traffic() };
        assert!(!s.lots.is_empty(), "{name}: no lots to test");
        eprintln!("{name}: {} lots on {}x{}", s.lots.len(), s.map.w, s.map.h);
        let probe = |w: &World| {
            let mut v = Vec::new();
            for ty in -1..s.map.h + 1 {
                for tx in -1..s.map.w + 1 {
                    v.push(people::outside_door(w, (tx, ty)));
                    for (fx, fy) in [(0.05f32, 0.05f32), (0.5, 0.5), (0.93, 0.2), (0.11, 0.9)] {
                        let (x, y) = (tx as f32 + fx, ty as f32 + fy);
                        v.push((people::clear_ground(w, x, y) as i32, w.in_park_water(x, y) as i32));
                    }
                }
            }
            v
        };
        let scan = probe(&w);
        LotGrid::begin(&w);
        let grid = probe(&w);
        LotGrid::end();
        assert_eq!(scan.len(), grid.len());
        let diff = scan.iter().zip(&grid).filter(|(a, b)| a != b).count();
        assert_eq!(diff, 0, "{name}: the grid answered {diff} of {} questions differently", scan.len());
    }
}

#[test]
fn the_people_are_the_same_with_the_grid() {
    for (name, mut s) in worlds() {
        let t0 = s.time;
        for k in 0..6 {
            // Morning rush, midday, evening and a few odd minutes.
            s.run_to(t0 + 3600.0 * (2.0 + 3.7 * k as f64));
            let mut with = Vec::new();
            s.people_view_into(&mut with);
            let mut without = Vec::new();
            s.people_view_frame(&mut without);
            assert!(!with.is_empty() || k > 0, "{name}: nobody out to compare");
            eprintln!("{name} step {k}: {} figures", with.len());
            assert_eq!(with, without, "{name}, step {k}: the grid changed the people");
        }
    }
}

#[test]
fn the_grid_follows_the_lots_and_is_off_outside_a_frame() {
    let (_, mut s) = worlds().pop().unwrap();
    let w = World { map: &s.map, lots: &s.lots, fields: &s.fields, seed: s.seed, motor: s.motor_traffic() };
    LotGrid::begin(&w);
    LotGrid::end();
    // A lot moves after the grid was built: outside a frame nothing reads the
    // old grid, and the next frame rebuilds it.
    let i = s.lots.iter().position(|l| crate::physics::builds_on_plot(l.kind)).expect("a building");
    let (x, y) = (s.lots[i].x, s.lots[i].y);
    s.lots[i].x += 3;
    let w = World { map: &s.map, lots: &s.lots, fields: &s.fields, seed: s.seed, motor: s.motor_traffic() };
    let scan = people::outside_door(&w, (x + 3, y));
    assert_eq!(people::outside_door(&w, (x + 3, y)), scan);
    LotGrid::begin(&w);
    assert_eq!(people::outside_door(&w, (x + 3, y)), scan, "the grid was not rebuilt for the moved lot");
    LotGrid::end();
}

/// B261: the avoid plan's copy of the city's people (`people_view_raw_gridded`) equals the scan's.
#[test]
fn the_avoid_plans_people_are_the_same_with_the_grid() {
    for (name, mut s) in worlds() {
        let t0 = s.time;
        for k in 0..6 {
            s.run_to(t0 + 3600.0 * (2.0 + 3.7 * k as f64));
            let mut with = Vec::new();
            s.people_view_raw_gridded(&mut with);
            let mut without = Vec::new();
            s.people_view_raw_into(&mut without);
            assert_eq!(with, without, "{name}, step {k}: the grid changed the raw people");
        }
    }
}
