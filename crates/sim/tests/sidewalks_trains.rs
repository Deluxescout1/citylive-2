//! B98/D94: people keep to the pavement once there are cars, and rail movers
//! never appear or vanish in the middle of the picture.

use sim::people::Pose;
use sim::rail::{Mover, MoverKind, Portal};
use sim::{sidewalks, Pace};

fn city(seed: u64, days: f64, fw: i32, fh: i32) -> sim::Sim {
    let sky_h = (fh as f32 * 0.30).round() as i32;
    let cam = map::world_for_viewport(fw, fh);
    let (fx, fy) = map::screen_to_tile(&cam, fw as f32 * 0.5, fh as f32 * 0.5);
    let mut s = sim::Sim::with_focus_in(seed, Pace::Month, cam.w, cam.h, (fx, fy), None);
    let cvp = map::world_for_viewport(fw, fh - sky_h);
    s.set_viewport(cvp.origin.0, cvp.origin.1 + sky_h, fw, fh);
    s.ending.world_days = 1e9;
    s.set_horizon(sky_h, 160);
    s.run_to(days * 86400.0);
    s
}

/// Once cars exist nobody walks on a car lane outside a crossing, and nobody
/// of any pose stands on the carriageway.
#[test]
fn in_the_motor_era_walkers_stay_off_the_carriageway() {
    for seed in [1u64, 3, 7, 11] {
        let mut s = sim::Sim::new(seed, Pace::Month, 71, 71);
        s.run_to(14.0 * 86400.0);
        assert!(s.motor_traffic(), "seed {seed}: no motor era by day 14");
        let (mut walkers, mut jay, mut stand) = (0, 0, 0);
        for hour in [7.4, 8.2, 10.5, 12.25, 14.0, 17.3, 18.5, 20.0] {
            s.set_clock_hour(hour);
            for f in s.people_view() {
                let on = sidewalks::on_carriageway(&s.map, f.x, f.y);
                if f.pose == Pose::Walk {
                    walkers += 1;
                    if sidewalks::jaywalking(&s.map, f.x, f.y) {
                        jay += 1;
                    }
                } else if on {
                    stand += 1;
                }
            }
        }
        assert!(walkers > 200, "seed {seed}: only {walkers} walker samples");
        assert_eq!(jay, 0, "seed {seed}: {jay} of {walkers} walker samples on a car lane outside a crossing");
        assert_eq!(stand, 0, "seed {seed}: {stand} people standing on the carriageway");
    }
}

/// Before the motor car the street is shared (carts and walkers): the rule
/// does not apply, so the checker is not vacuous.
#[test]
fn in_the_cart_era_people_may_walk_the_street() {
    let mut s = sim::Sim::new(3, Pace::Month, 71, 71);
    s.run_to(8.0 * 86400.0);
    assert!(!s.motor_traffic());
    let mut on_street = 0;
    for hour in [7.4, 8.2, 12.25, 17.3] {
        s.set_clock_hour(hour);
        on_street += s.people_view().iter().filter(|f| sidewalks::jaywalking(&s.map, f.x, f.y)).count();
    }
    assert!(on_street > 0, "nobody walks the street in the cart era");
}

fn sig(m: &Mover) -> (MoverKind, (i32, i32), usize, u8, u8) {
    (m.kind, m.route[0], m.route.len(), m.set, m.line)
}

/// Would a unit of this mover be drawn inside the picture, more than a car
/// length from its edge, away from a station, a tram stop or a portal?
fn drawn_pop(s: &sim::Sim, m: &Mover, portals: &[Portal]) -> bool {
    let (ox, oy, w, h) = s.viewport;
    let sky = (h as f32 * 0.30).round();
    let inside = |p: (f32, f32)| {
        let sx = ox as f32 + (p.0 - p.1) * 32.0;
        let sy = oy as f32 + (p.0 + p.1) * 16.0;
        sx > 32.0 && sx < w as f32 - 32.0 && sy > sky + 32.0 && sy < h as f32 - 32.0
    };
    let ok = |p: (f32, f32)| {
        let t = (p.0.floor() as i32, p.1.floor() as i32);
        let near = |q: (i32, i32)| (q.0 - t.0).abs() <= 1 && (q.1 - t.1).abs() <= 1;
        s.rail.station.is_some_and(near)
            || s.rail.tram_stops.iter().any(|&q| near(q))
            || portals.iter().any(|q| (q.tile.0 - t.0).abs() <= 1 && (q.tile.1 - t.1).abs() <= 1)
    };
    let hidden = m.hidden_units(portals);
    if hidden & (1 << 8) == 0 && inside(m.pose().0) && !ok(m.pose().0) {
        return true;
    }
    for i in 0..m.cars.min(8) as usize {
        let p = m.car_pose((i as f32 + 1.0) * 0.62);
        if hidden & (1 << i) == 0 && inside(p) && !ok(p) {
            return true;
        }
    }
    false
}

/// No train or tram appears or vanishes more than a car length inside the
/// frame, except at a station, a tram stop or a tunnel portal.
#[test]
fn rail_movers_never_pop_into_or_out_of_the_picture() {
    for seed in [3u64, 7] {
        let mut s = city(seed, 30.0, 7040, 1440);
        s.transport_step(0.2);
        let portals = s.rail.portals.clone();
        let (mut spawns, mut removals) = (0, 0);
        // Only the rails are paired here: an aeroplane landing or taxiing out
        // shifts the list and made a train look as if it had been removed
        // (B126 put a flying club's circuits in the same list).
        let rails = |v: &[Mover]| -> Vec<Mover> {
            v.iter().filter(|m| matches!(m.kind, MoverKind::Train | MoverKind::Tram)).cloned().collect()
        };
        let mut prev: Vec<Mover> = rails(s.transport());
        for step in 0..9000 {
            if step % 2000 == 0 {
                s.set_clock_hour(((step / 2000) as f64 * 3.7 + 6.0) % 24.0);
            }
            s.transport_step(0.25);
            let now: Vec<Mover> = rails(s.transport());
            let (mut i, mut j) = (0, 0);
            while i < prev.len() {
                let m = &prev[i];
                if j < now.len() && sig(m) == sig(&now[j]) && (now[j].travelled - m.travelled).abs() < 3.0 {
                    i += 1;
                    j += 1;
                } else {
                    if matches!(m.kind, MoverKind::Train | MoverKind::Tram) {
                        removals += 1;
                        assert!(!drawn_pop(&s, m, &portals), "seed {seed}: {:?} vanished in the picture at {:?}", m.kind, m.pose().0);
                    }
                    i += 1;
                }
            }
            while j < now.len() {
                let m = &now[j];
                if matches!(m.kind, MoverKind::Train | MoverKind::Tram) {
                    spawns += 1;
                    assert!(!drawn_pop(&s, m, &portals), "seed {seed}: {:?} appeared in the picture at {:?}", m.kind, m.pose().0);
                }
                j += 1;
            }
            prev = now;
        }
        assert!(spawns >= 3 && removals >= 1, "seed {seed}: the timetable ran {spawns} spawns, {removals} removals");
    }
}

/// Every end of the main line is either out of the picture or a portal.
#[test]
fn every_track_end_leaves_the_picture_or_is_a_portal() {
    for seed in [1u64, 3, 7, 11] {
        let mut s = city(seed, 30.0, 7040, 1440);
        s.transport_step(0.2);
        let line = s.rail.line.clone();
        assert!(line.len() > 8, "seed {seed}: no railway");
        let (ox, oy, w, h) = s.viewport;
        for (start, t) in [(true, line[0]), (false, line[line.len() - 1])] {
            let sx = ox + (t.0 - t.1) * 32;
            let sy = oy + (t.0 + t.1) * 16;
            let inside = sx > 48 && sx < w - 48 && sy > 48 && sy < h - 48;
            let portal = s.rail.portals.iter().any(|p| p.tile == t && p.start == start);
            assert!(!inside || portal, "seed {seed}: the line's {} ends in the picture at ({sx},{sy}) with no portal", if start { "start" } else { "end" });
        }
    }
}
