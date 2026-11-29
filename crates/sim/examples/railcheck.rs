//! B98: where do rail movers (trains, trams) appear and vanish?
//!
//! ```text
//! cargo run --release -p sim --example railcheck -- 1,3,7 30
//! ```
//! Steps the transport clock for a while on a 7040x1440 frame and reports every
//! spawn and every removal: inside the frame (more than a car length from its
//! edge) and not at a station, depot or portal, it is a pop.

use sim::rail::{Mover, MoverKind};
use sim::Pace;

fn sig(m: &Mover) -> (MoverKind, (i32, i32), usize, u8, u8) {
    (m.kind, m.route[0], m.route.len(), m.set, m.line)
}

/// Does any *drawn* unit of this mover stand inside the frame (more than a car
/// length from its edge), away from a station or tram stop?
fn drawn_inside(m: &Mover, portals: &[sim::rail::Portal], inside: &dyn Fn((f32, f32)) -> bool, px: &dyn Fn(f32, f32) -> (f32, f32), ok_tiles: &dyn Fn((i32, i32)) -> bool) -> bool {
    let hidden = m.hidden_units(portals);
    let mut check = |p: (f32, f32)| {
        let t = (p.0.floor() as i32, p.1.floor() as i32);
        inside(px(p.0, p.1)) && !ok_tiles(t)
    };
    if hidden & (1 << 8) == 0 && check(m.pose().0) {
        return true;
    }
    for i in 0..m.cars.min(8) as usize {
        if hidden & (1 << i) == 0 && check(m.car_pose((i as f32 + 1.0) * 0.62)) {
            return true;
        }
    }
    false
}

fn main() {
    let mut a = std::env::args().skip(1);
    let seeds: Vec<u64> = a.next().unwrap_or("1,3,7".into()).split(',').filter_map(|v| v.parse().ok()).collect();
    let days: f64 = a.next().and_then(|v| v.parse().ok()).unwrap_or(30.0);
    let (fw, fh) = (7040i32, 1440i32);
    let sky_h = (fh as f32 * 0.30).round() as i32;
    let mut pops_total = 0;
    for seed in seeds {
        let vp = map::world_for_viewport(fw, fh - sky_h);
        let cam = map::world_for_viewport(fw, fh);
        let (fx, fy) = map::screen_to_tile(&cam, fw as f32 * 0.5, fh as f32 * 0.5);
        let mut s = sim::Sim::with_focus_in(seed, Pace::Month, cam.w, cam.h, (fx, fy), None);
        let _ = vp;
        let cvp = map::world_for_viewport(fw, fh - sky_h);
        s.set_viewport(cvp.origin.0, cvp.origin.1 + sky_h, fw, fh);
        s.ending.world_days = 1e9;
        s.set_horizon(sky_h, 160);
        s.run_to(days * 86400.0);
        let (ox, oy, _, _) = s.viewport;
        let px = |x: f32, y: f32| ((ox as f32 + (x - y) * 32.0), (oy as f32 + (x + y) * 16.0));
        // A mover is "inside" when it is more than a car length (one tile,
        // 32 px) from the frame edge and below the sky band.
        let inside = |p: (f32, f32)| p.0 > 32.0 && p.0 < fw as f32 - 32.0 && p.1 > sky_h as f32 + 32.0 && p.1 < fh as f32 - 32.0;
        s.transport_step(0.2);
        let station = s.rail.station;
        let stops = s.rail.tram_stops.clone();
        let portals = s.rail.portals.clone();
        println!("  portals {:?} line ends {:?} {:?} len {} viewport {:?}", portals, s.rail.line.first(), s.rail.line.last(), s.rail.line.len(), s.viewport);
        let ok_tiles = |t: (i32, i32)| station == Some(t) || stops.contains(&t) || portals.iter().any(|p| (p.tile.0 - t.0).abs() <= 1 && (p.tile.1 - t.1).abs() <= 1);
        println!(
            "seed {seed}: era {:?} line {} tram {} stops {:?} station {:?} yard {:?}",
            s.era(),
            s.rail.line.len(),
            s.rail.tram_line.len(),
            stops,
            station,
            s.rail.yard
        );
        let mut seen_kinds = std::collections::BTreeMap::<String, [u32; 4]>::new();
        let mut prev: Vec<Mover> = s.transport().to_vec();
        let mut last_pos: Vec<(f32, f32)> = prev.iter().map(|m| { let p = m.pose().0; px(p.0, p.1) }).collect();
        let dt = 0.25f64;
        let steps = (6.0 * 3600.0 / dt) as usize / 4; // 1.5 h of transport clock
        for step in 0..steps {
            // Walk the clock through the day so day and night timetables both run.
            if step % 2000 == 0 {
                s.set_clock_hour(((step / 2000) as f64 * 3.7 + 6.0) % 24.0);
            }
            s.transport_step(dt);
            let now: Vec<Mover> = s.transport().to_vec();
            let pos: Vec<(f32, f32)> = now.iter().map(|m| { let p = m.pose().0; px(p.0, p.1) }).collect();
            // Order-preserving match.
            let (mut i, mut j) = (0, 0);
            let mut new_pos: Vec<(f32, f32)> = Vec::new();
            while i < prev.len() {
                let m = &prev[i];
                if j < now.len() && sig(m) == sig(&now[j]) && (now[j].travelled - m.travelled).abs() < 3.0 {
                    new_pos.push(pos[j]);
                    i += 1;
                    j += 1;
                } else {
                    // Removed: judged at the last position it was seen.
                    if matches!(m.kind, MoverKind::Train | MoverKind::Tram) {
                        let p = last_pos[i];
                        let (tx, ty) = m.pose().0;
                        let tile = (tx.floor() as i32, ty.floor() as i32);
                        let ok = !drawn_inside(m, &portals, &inside, &px, &ok_tiles);
                        let e = seen_kinds.entry(format!("{:?}", m.kind)).or_default();
                        e[2] += 1;
                        if !ok {
                            e[3] += 1;
                            pops_total += 1;
                            if e[3] <= 3 {
                                println!("  VANISH {:?} at px ({:.0},{:.0}) tile {:?} travelled {:.1}/{:.1}", m.kind, p.0, p.1, tile, m.travelled, m.route_len());
                            }
                        }
                    }
                    i += 1;
                }
            }
            while j < now.len() {
                let m = &now[j];
                if matches!(m.kind, MoverKind::Train | MoverKind::Tram) {
                    let p = pos[j];
                    let (tx, ty) = m.pose().0;
                    let tile = (tx.floor() as i32, ty.floor() as i32);
                    let ok = !drawn_inside(m, &portals, &inside, &px, &ok_tiles) || m.dwell > 0.0 && ok_tiles(tile);
                    let e = seen_kinds.entry(format!("{:?}", m.kind)).or_default();
                    e[0] += 1;
                    if !ok {
                        e[1] += 1;
                        pops_total += 1;
                        if e[1] <= 3 {
                            println!("  SPAWN  {:?} at px ({:.0},{:.0}) tile {:?} dwell {}", m.kind, p.0, p.1, tile, m.dwell);
                        }
                    }
                }
                new_pos.push(pos[j]);
                j += 1;
            }
            prev = now;
            last_pos = new_pos;
        }
        for (k, e) in &seen_kinds {
            println!("  {k}: spawns {} (pops {}), removals {} (pops {})", e[0], e[1], e[2], e[3]);
        }
    }
    println!("TOTAL pops: {pops_total}");
}
