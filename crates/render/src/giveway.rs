//! B210/D182: bodies that see each other coming. A pure pass over one frame's
//! figures (the sim's people are a schedule — a pure function of the clock —
//! so this is too): two walkers meeting head on each step to their own side,
//! a walker passing a standing group swings round it, and at a crossing the
//! one who gets there later stops short and waits (idling) until the other has
//! passed, then catches up. A courier on a bike always gives way to people on
//! foot, and puts a foot down while it waits.
//!
//! Every offset is a smooth function of the two bodies' positions, so as they
//! move continuously the offsets do too: nobody pops or teleports. A body held
//! back has its gait distance held back by the same amount, so its legs stop
//! when it stops (no foot slide).

use crate::people::{
    Figure, POSE_CARRY, POSE_CHAT, POSE_OBJECT, POSE_RUN, POSE_STAND, POSE_WALK, POSE_WAVE, PROP_BIKE_A,
    PROP_BIKE_B, PROP_BIN, PROP_STROLLER, PROP_BARROW, ROOF_LIFT,
};

/// Shoulder to shoulder, in tiles (0.56 m): how far apart two passing bodies'
/// centres keep.
pub const PASS_GAP: f32 = 0.16;
/// How far short of a crossing a yielding body stops (tiles), and the most it
/// is ever held back.
pub const STOP_SHORT: f32 = 0.20;
pub const HOLD_MAX: f32 = 0.35;
/// Two bodies closer than this (centre to centre, tiles) overlap.
pub const BODY: f32 = 0.12;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Role {
    /// Not part of it (on a roof, in a doorway, an animal, furniture we ignore).
    None,
    /// Standing in the way (a group chatting, a bin at the kerb).
    Still,
    /// On foot and moving.
    Walker,
    /// A courier on a bike.
    Rider,
}

fn role(f: &Figure) -> Role {
    if f.lift != 0 || f.lift >= ROOF_LIFT || f.gait.door.is_some() {
        return Role::None;
    }
    match f.pose {
        POSE_WALK | POSE_RUN | POSE_CARRY => Role::Walker,
        POSE_OBJECT if matches!(f.prop, PROP_BIKE_A | PROP_BIKE_B) => Role::Rider,
        POSE_OBJECT if f.prop == PROP_BIN => Role::Still,
        POSE_STAND | POSE_CHAT | POSE_WAVE => Role::Still,
        _ => Role::None,
    }
}

fn heading(dir: u8) -> (f32, f32) {
    match dir % 4 {
        0 => (1.0, 0.0),
        1 => (0.0, 1.0),
        2 => (-1.0, 0.0),
        _ => (0.0, -1.0),
    }
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// 1 inside `[lo, hi]`, easing to 0 over `fade` outside it.
fn window(x: f32, lo: f32, hi: f32, fade_lo: f32, fade_hi: f32) -> f32 {
    smoothstep(lo - fade_lo, lo, x) * (1.0 - smoothstep(hi, hi + fade_hi, x))
}

/// A sign that turns over smoothly (and leans one way at zero).
fn soft_sign(x: f32) -> f32 {
    ((x + 0.015) / 0.03).tanh()
}

/// What the pass did this frame.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Report {
    /// Bodies stepped aside (by more than a pixel's worth).
    pub stepped: usize,
    /// Bodies slowed or held at a crossing.
    pub held: usize,
    /// Bodies standing and waiting (shown idling, or a foot down).
    pub waiting: usize,
}

/// Apply the give-way pass in place.
pub fn give_way(figs: &mut [Figure]) -> Report {
    let n = figs.len();
    let roles: Vec<Role> = figs.iter().map(role).collect();
    // A one-tile grid of everything that takes part.
    let mut cells: std::collections::HashMap<(i32, i32), Vec<u32>> = std::collections::HashMap::new();
    for (i, f) in figs.iter().enumerate() {
        if roles[i] != Role::None {
            cells.entry((f.x.floor() as i32, f.y.floor() as i32)).or_default().push(i as u32);
        }
    }
    let mut side = vec![(0.0f32, 0.0f32); n];
    let mut hold = vec![0.0f32; n];
    let mut wait = vec![0.0f32; n];
    for (i, f) in figs.iter().enumerate() {
        let ri = roles[i];
        if !matches!(ri, Role::Walker | Role::Rider) {
            continue;
        }
        let d = heading(f.dir);
        let nrm = (-d.1, d.0);
        let (cx, cy) = (f.x.floor() as i32, f.y.floor() as i32);
        for gy in cy - 1..=cy + 1 {
            for gx in cx - 1..=cx + 1 {
                let Some(list) = cells.get(&(gx, gy)) else { continue };
                for &j in list {
                    let j = j as usize;
                    if j == i {
                        continue;
                    }
                    let g = &figs[j];
                    let rj = roles[j];
                    let r = (g.x - f.x, g.y - f.y);
                    let a = r.0 * d.0 + r.1 * d.1;
                    let e = r.0 * nrm.0 + r.1 * nrm.1;
                    if rj == Role::Still {
                        // Swing round someone standing in the way.
                        if e.abs() < PASS_GAP {
                            let w = window(a, -0.10, 0.25, 0.20, 0.45);
                            let push = (PASS_GAP - e.abs()) * w * -soft_sign(e);
                            side[i].0 += nrm.0 * push;
                            side[i].1 += nrm.1 * push;
                        }
                        continue;
                    }
                    let dj = heading(g.dir);
                    let dot = d.0 * dj.0 + d.1 * dj.1;
                    if dot < -0.5 {
                        // Head on: both keep to their own side.
                        if e.abs() < PASS_GAP {
                            let w = window(a, -0.05, 0.45, 0.25, 0.45);
                            let push = 0.5 * (PASS_GAP - e.abs()) * w;
                            side[i].0 += nrm.0 * push;
                            side[i].1 += nrm.1 * push;
                        }
                    } else if dot > 0.5 {
                        // The same way, side by side or catching up: ease apart.
                        if e.abs() < PASS_GAP {
                            let w = window(a, -0.18, 0.18, 0.18, 0.18);
                            let push = 0.5 * (PASS_GAP - e.abs()) * w * -soft_sign(e + if i < j { 1e-4 } else { -1e-4 });
                            side[i].0 += nrm.0 * push;
                            side[i].1 += nrm.1 * push;
                        }
                    } else {
                        // Across each other's way: where the two lines meet.
                        let c = if d.0.abs() > 0.5 { (g.x, f.y) } else { (f.x, g.y) };
                        let ai = (c.0 - f.x) * d.0 + (c.1 - f.y) * d.1;
                        let aj = (c.0 - g.x) * dj.0 + (c.1 - g.y) * dj.1;
                        // (No hard cut-offs: every factor below eases to zero
                        // inside one tile, the grid's reach, so a pair leaving
                        // the neighbourhood was already contributing nothing.)
                        // The later one yields; a rider always yields to a walker.
                        let y = if ri == Role::Rider && rj == Role::Walker {
                            1.0
                        } else if ri == Role::Walker && rj == Role::Rider {
                            0.0
                        } else {
                            smoothstep(-0.05, 0.10, ai - aj)
                        };
                        // The other is in (or about to be in) the crossing.
                        let b = window(aj, -0.12, 0.45, 0.60, 0.30);
                        // Held so as to stand `STOP_SHORT` before the crossing,
                        // never by more than `HOLD_MAX`; once the base has run
                        // that far past, the hold tapers off (the body creeps on)
                        // and is gone 0.7 tile beyond the crossing.
                        let ramp = (STOP_SHORT - ai).clamp(0.0, HOLD_MAX);
                        let taper = 1.0 - smoothstep(STOP_SHORT - HOLD_MAX, -0.7, ai);
                        let want = ramp * taper;
                        let h = y * b * want;
                        if h > hold[i] {
                            hold[i] = h;
                            // Standing still: held by the full amount and still
                            // short of the most it can be held.
                            let still = y * b > 0.9 && ai < STOP_SHORT && STOP_SHORT - ai < HOLD_MAX;
                            wait[i] = if still { 1.0 } else { 0.0 };
                        }
                    }
                }
            }
        }
    }
    let mut rep = Report::default();
    for (i, f) in figs.iter_mut().enumerate() {
        let (sx, sy) = side[i];
        // Never step aside by more than the gap itself.
        let m = (sx * sx + sy * sy).sqrt();
        let k = if m > PASS_GAP { PASS_GAP / m } else { 1.0 };
        if m > 0.03 {
            rep.stepped += 1;
        }
        let d = heading(f.dir);
        let h = hold[i];
        if h > 0.01 {
            rep.held += 1;
        }
        f.x += sx * k - d.0 * h;
        f.y += sy * k - d.1 * h;
        if h > 0.0 && f.gait.dist >= 0.0 {
            f.gait.dist = (f.gait.dist - h).max(0.0);
        }
        if wait[i] > 0.5 {
            rep.waiting += 1;
            match roles[i] {
                Role::Rider => f.prop = PROP_BIKE_B,
                // Pushing a pram or a barrow: hands stay on it, standing.
                Role::Walker if matches!(f.prop, PROP_STROLLER | PROP_BARROW) => {}
                Role::Walker => f.pose = POSE_STAND,
                _ => {}
            }
        }
    }
    rep
}

/// Pairs of bodies (at least one moving) closer than [`BODY`]: what the pass is
/// for. Bodies on roofs, in doorways and animals are left out.
pub fn overlaps(figs: &[Figure]) -> usize {
    let roles: Vec<Role> = figs.iter().map(role).collect();
    let mut cells: std::collections::HashMap<(i32, i32), Vec<u32>> = std::collections::HashMap::new();
    for (i, f) in figs.iter().enumerate() {
        if roles[i] != Role::None {
            cells.entry((f.x.floor() as i32, f.y.floor() as i32)).or_default().push(i as u32);
        }
    }
    let mut n = 0;
    for (i, f) in figs.iter().enumerate() {
        if !matches!(roles[i], Role::Walker | Role::Rider) {
            continue;
        }
        let (cx, cy) = (f.x.floor() as i32, f.y.floor() as i32);
        for gy in cy - 1..=cy + 1 {
            for gx in cx - 1..=cx + 1 {
                let Some(list) = cells.get(&(gx, gy)) else { continue };
                for &j in list {
                    let j = j as usize;
                    // Each moving pair once; a still body against every mover.
                    if j == i || (matches!(roles[j], Role::Walker | Role::Rider) && j < i) {
                        continue;
                    }
                    let g = &figs[j];
                    let (dx, dy) = (g.x - f.x, g.y - f.y);
                    if dx * dx + dy * dy < BODY * BODY {
                        n += 1;
                    }
                }
            }
        }
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::people::{Gait, POSE_STAND};

    fn walker(x: f32, y: f32, dir: u8, dist: f32) -> Figure {
        Figure {
            x,
            y,
            pose: POSE_WALK,
            tone: 1,
            child: false,
            prop: 0,
            dir,
            open: false,
            lift: 0,
            frame: 0,
            gait: Gait::along(dist),
        }
    }

    /// Two walkers on one line, head on: they pass a shoulder's width apart,
    /// and every step of the way is a small one (no pop).
    #[test]
    fn head_on_walkers_step_aside_smoothly() {
        let v = 0.2f32;
        let dt = 0.05;
        let mut prev: Option<[(f32, f32); 2]> = None;
        let mut closest = f32::MAX;
        let mut raw_overlap = 0;
        let mut overlap = 0;
        for k in 0..400 {
            let t = k as f32 * dt;
            let a = walker(10.0 + v * t, 10.5, 0, v * t);
            let b = walker(14.0 - v * t, 10.5, 2, v * t);
            let mut figs = [a, b];
            raw_overlap += overlaps(&figs);
            give_way(&mut figs);
            overlap += overlaps(&figs);
            let p = [(figs[0].x, figs[0].y), (figs[1].x, figs[1].y)];
            let dd = ((p[0].0 - p[1].0).powi(2) + (p[0].1 - p[1].1).powi(2)).sqrt();
            closest = closest.min(dd);
            if let Some(q) = prev {
                for s in 0..2 {
                    let step = ((p[s].0 - q[s].0).powi(2) + (p[s].1 - q[s].1).powi(2)).sqrt();
                    assert!(step < v * dt * 2.5, "a jump of {step} tiles at t={t}");
                }
            }
            prev = Some(p);
        }
        assert!(raw_overlap > 0, "the test walkers never met");
        assert_eq!(overlap, 0, "they still walked through each other");
        assert!(closest >= PASS_GAP * 0.9, "passed {closest} apart");
    }

    /// At a crossing the later walker stops short, waits (idling) while the
    /// other passes, then goes on; positions stay continuous, and its legs
    /// stop when it does (the gait distance is held back with it).
    #[test]
    fn the_later_walker_waits_at_a_crossing() {
        let v = 0.2f32;
        let dt = 0.05;
        let mut prev: Option<(f32, f32, f32)> = None;
        let mut waited = 0;
        let mut raw = 0;
        let mut after = 0;
        for k in 0..500 {
            let t = k as f32 * dt;
            // A goes along +x through (12, 10.5) and gets there first; B goes
            // along +y and would reach it 0.1 tile later.
            let a = walker(11.0 + v * t, 10.5, 0, v * t);
            let b = walker(12.0, 9.4 + v * t, 1, v * t);
            let mut figs = [a, b];
            raw += overlaps(&figs);
            let rep = give_way(&mut figs);
            after += overlaps(&figs);
            if figs[1].pose == POSE_STAND {
                waited += 1;
            }
            let _ = rep;
            let p = (figs[1].x, figs[1].y, figs[1].gait.dist);
            if let Some(q) = prev {
                let step = ((p.0 - q.0).powi(2) + (p.1 - q.1).powi(2)).sqrt();
                assert!(step < v * dt * 2.5, "a jump of {step} at t={t}");
                // The legs move exactly as far as the body (no foot slide).
                assert!(((p.2 - q.2) - (p.1 - q.1)).abs() < 1e-4, "gait {} vs body {}", p.2 - q.2, p.1 - q.1);
            }
            prev = Some(p);
        }
        assert!(raw > 0, "they never met");
        assert_eq!(after, 0, "they still collided at the crossing");
        assert!(waited >= 5, "B never stood and waited ({waited} frames)");
        // And the one nearer the crossing is never held.
        let a = walker(11.98, 10.5, 0, 1.0);
        let b = walker(12.0, 10.35, 1, 1.0);
        let mut figs = [a, b];
        give_way(&mut figs);
        assert_eq!((figs[0].x, figs[0].y), (11.98, 10.5));
        assert!(figs[1].y < 10.35, "the later one was not held back");
    }

    /// A walker swings round a group standing in the way, and back.
    #[test]
    fn a_walker_swings_round_a_standing_group() {
        let v = 0.2f32;
        let mut raw = 0;
        let mut after = 0;
        let mut prev: Option<(f32, f32)> = None;
        for k in 0..300 {
            let t = k as f32 * 0.05;
            let w = walker(10.0 + v * t, 10.5, 0, v * t);
            let mut s = walker(11.5, 10.52, 0, -1.0);
            s.pose = POSE_STAND;
            let mut figs = [w, s];
            raw += overlaps(&figs);
            give_way(&mut figs);
            after += overlaps(&figs);
            if let Some(q) = prev {
                let step = ((figs[0].x - q.0).powi(2) + (figs[0].y - q.1).powi(2)).sqrt();
                assert!(step < v * 0.05 * 2.5, "a jump of {step}");
            }
            prev = Some((figs[0].x, figs[0].y));
            assert_eq!(figs[1].x, 11.5, "the one standing was moved");
        }
        assert!(raw > 0);
        assert_eq!(after, 0);
    }
}
