//! B262: audit every boat's drawn hull and wake against land every 0.1 s.
//! `b262_audit <save.sav | seed:N[:Biome]> [hours]`
use std::collections::BTreeMap;
fn main() {
    let a = std::env::args().nth(1).expect("save or seed:N");
    let hours: f64 = std::env::args().nth(2).and_then(|v| v.parse().ok()).unwrap_or(2.0);
    let mut s = if let Some(rest) = a.strip_prefix("seed:") {
        let mut it = rest.split(':');
        let seed: u64 = it.next().unwrap().parse().unwrap();
        let biome = match it.next() { Some("Desert") => map::Biome::Desert, Some("Tundra") => map::Biome::Tundra, Some("Tropical") => map::Biome::Tropical, _ => map::Biome::Temperate };
        let vp = map::world_for_viewport(1920, 1080);
        let focus = map::screen_to_tile(&vp, 960.0, 540.0);
        let mut s = sim::Sim::with_focus_in(seed, sim::Pace::Month, vp.w, vp.h, focus, Some(biome));
        s.ending.world_days = 1e9;
        s.set_viewport(vp.origin.0, vp.origin.1, 1920, 1080);
        s.run_to(60.0 * 86400.0);
        s.plan_rail();
        s
    } else {
        let mut s = sim::Sim::load(std::path::Path::new(&a)).expect("load");
        let (fw, fh) = (7040, 1440);
        let vp = map::world_for_viewport(fw, fh);
        let sky = (0.30 * fh as f32) as i32;
        s.set_viewport(vp.origin.0, vp.origin.1 + sky, fw, fh);
        s.set_horizon(sky, 160);
        s
    };
    let steps = (hours * 36000.0) as u64;
    let (mut samples, mut viol) = (0u64, 0u64);
    let mut boats: BTreeMap<(u8, u8, u8), u64> = BTreeMap::new();
    let mut first: Option<String> = None;
    let mut maxn = 0;
    for k in 0..steps {
        s.transport_step(0.1);
        let v = s.hull_violations();
        let n = s.rail.movers.iter().filter(|m| matches!(m.kind, sim::rail::MoverKind::Boat | sim::rail::MoverKind::Ferry | sim::rail::MoverKind::Ship)).count();
        maxn = maxn.max(n);
        samples += n as u64;
        viol += v.len() as u64;
        for (i, p) in v {
            let m = &s.rail.movers[i];
            *boats.entry((m.kind as u8, m.set & 31, m.line)).or_default() += 1;
            if first.is_none() {
                first = Some(format!("t {:.1}s mover {i} {:?} set {} line {} at {:?} point {:?}", k as f64 * 0.1, m.kind, m.set & 31, m.line, m.boat_pose().0, p));
            }
        }
    }
    println!("{a}: {hours} h, {samples} boat samples (max {maxn} boats), {viol} violations, {} distinct boats", boats.len());
    if let Some(f) = first { println!("first: {f}"); }
    for (b, n) in boats.iter().take(12) { println!("  kind {} set {} line {}: {n}", b.0, b.1, b.2); }
}
