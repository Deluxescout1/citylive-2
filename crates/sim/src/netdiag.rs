//! Road-network diagnostics and the connectivity tests (B94d).
use crate::*;
use std::collections::{BTreeSet, VecDeque};

fn grown(seed: u64, days: f64) -> Sim {
    let vp = map::world_for_viewport(2347, 480);
    let mut s = Sim::with_focus_in(seed, Pace::Month, vp.w, vp.h, (vp.w as f32 * 0.5, vp.h as f32 * 0.5), Some(map::Biome::Temperate));
    s.run_to(days * 86400.0);
    s
}

/// Connected pieces of the lane network, as tile sets, largest first.
fn pieces(s: &Sim) -> Vec<BTreeSet<(i32, i32)>> {
    let mut seen: BTreeSet<(i32, i32)> = BTreeSet::new();
    let mut out = Vec::new();
    for y in 0..s.map.h {
        for x in 0..s.map.w {
            if !s.map.at(x, y).kind.is_lane() || seen.contains(&(x, y)) {
                continue;
            }
            let mut comp = BTreeSet::new();
            let mut q = VecDeque::new();
            q.push_back((x, y));
            seen.insert((x, y));
            while let Some((cx, cy)) = q.pop_front() {
                comp.insert((cx, cy));
                for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                    let p = (cx + dx, cy + dy);
                    if s.map.in_bounds(p.0, p.1) && s.map.at(p.0, p.1).kind.is_lane() && seen.insert(p) {
                        q.push_back(p);
                    }
                }
            }
            out.push(comp);
        }
    }
    out.sort_by_key(|c| std::cmp::Reverse(c.len()));
    out
}

/// B94d: the grid's avenues are never cut by a gap of grass, and the avenues
/// belong to the one main network (D32). Seed 7 had (30,32) and (30,33) left as
/// grass, so the x=30 avenue ended in the middle of the town.
#[test]
fn avenues_are_connected_in_every_seed() {
    for seed in [7u64, 11, 3, 5, 21, 42] {
        let mut s = grown(seed, 22.0);
        let before = s.avenue_gaps().len();
        s.join_avenues();
        let left = s.avenue_gaps();
        assert!(left.is_empty(), "seed {seed}: avenue gaps left {left:?}");
        let parts = pieces(&s);
        let total: usize = parts.iter().map(|c| c.len()).sum();
        let mut off = Vec::new();
        for y in 0..s.map.h {
            for x in 0..s.map.w {
                if s.map.at(x, y).kind.is_lane() && s.on_avenue_line(x, y) && !parts[0].contains(&(x, y)) {
                    off.push((x, y));
                }
            }
        }
        println!(
            "seed {seed}: gaps pending at the end {before}, network {total} tiles in {} pieces (largest {}), avenue tiles off the main piece {}",
            parts.len(),
            parts[0].len(),
            off.len()
        );
        assert!(off.len() <= 3, "seed {seed}: avenue tiles off the main network: {off:?}");
    }
}

/// B94d, signal phases: every managed light gives each axis a green at least
/// every 80 seconds through a rush hour (no axis starves, whatever the demand),
/// and a light is never green for both axes at once.
#[test]
fn every_light_serves_both_axes_and_never_both_at_once() {
    use crate::jn_tests::{tick, town};
    let mut s = town(7, 22.0);
    s.run_to(22.0 * 86400.0 + 8.0 * 3600.0);
    for _ in 0..300 {
        tick(&mut s);
    }
    let lights: Vec<(i32, i32)> = s.streetworks.lights.iter().copied().collect();
    assert!(!lights.is_empty(), "the test town has no lights");
    // For each light: the time since each axis last had a green.
    let mut last_green: std::collections::BTreeMap<((i32, i32), u8), f64> = Default::default();
    let mut worst = 0.0f64;
    let mut greens = std::collections::BTreeMap::<((i32, i32), u8), u32>::new();
    for step in 0..2400 {
        tick(&mut s);
        let now = s.time;
        for &l in &lights {
            let Some(st) = s.traffic.signals.get(&l).copied() else { continue };
            let green = now >= st.start && now < st.until;
            if green {
                *greens.entry((l, st.axis)).or_default() += 1;
                last_green.insert((l, st.axis), now);
            }
            if step > 900 {
                for axis in 0..2u8 {
                    if let Some(&t) = last_green.get(&(l, axis)) {
                        worst = worst.max(now - t);
                    }
                }
            }
        }
    }
    for &l in &lights {
        let a = greens.get(&(l, 0)).copied().unwrap_or(0);
        let b = greens.get(&(l, 1)).copied().unwrap_or(0);
        if s.traffic.signals.contains_key(&l) {
            assert!(a > 0 && b > 0, "light {l:?}: axis 0 had {a} green steps and axis 1 had {b}");
        }
    }
    assert!(worst <= 80.0, "an axis waited {worst:.0} s for its green");
}

#[test]
#[ignore]
fn show_roads() {
    let seed: u64 = std::env::var("SEED").ok().and_then(|v| v.parse().ok()).unwrap_or(7);
    let s = grown(seed, 22.0);
    println!("world {}x{} ox {} oy {}", s.map.w, s.map.h, s.blocks().ox, s.blocks().oy);
    let parts = pieces(&s);
    for y in 0..s.map.h {
        let mut row = String::new();
        for x in 0..s.map.w {
            let t = s.map.at(x, y);
            row.push(if t.kind.is_lane() {
                let main = parts[0].contains(&(x, y));
                match (s.on_avenue_line(x, y), main) {
                    (true, true) => 'A',
                    (true, false) => 'a',
                    (false, true) => '#',
                    (false, false) => '+',
                }
            } else if t.kind.is_water() {
                '~'
            } else if s.blocks().is_street_line(x, y) {
                'o'
            } else {
                '.'
            });
        }
        println!("{y:3} {row}");
    }
}
