//! B126 round 2 (D208): the routes aircraft fly, planned clear of the city,
//! and the kinds round 1 left out: helicopters (news, medical, police), the
//! airship of the early air eras, the propliner before the jets, and the
//! military helicopter sent only to an emergency (D184).
//!
//! The airport's own movements belong to B216 (`airops`, lane/airport): the
//! routes here are the B58/B126 airfield's (one gate, one taxiway, one runway)
//! and only gain what the motion needs: a climb-out that turns away from the
//! town, a real club circuit (upwind, crosswind, downwind, base, final) and a
//! climb steep enough to clear what stands under it. Every route is checked
//! against the buildings, trees and hills under it when it is planned
//! ([`Sim::air_clearance`]), so an aircraft is never drawn through a roof.

use crate::airmotion::{self, mode, pack_marks};
use crate::flights::AircraftKind;
use crate::rail::{Mover, MoverKind};
use crate::transit::Airport;
use crate::Sim;

/// Pixels a storey stands at the product view (`render::worldscale::STOREY_PX`).
pub const STOREY_PX: f32 = 30.0;
/// A roof's pitch and parapet above the last storey, px.
const ROOF_PX: f32 = 22.0;
/// A mature tree, px.
pub(crate) const TREE_PX: f32 = 48.0;
/// How much air an aircraft keeps over whatever stands under it, px.
pub const CLEAR_PX: f32 = 16.0;

/// What the sky looks like to the planner: the tallest thing on each tile.
pub struct Obstacles {
    x0: i32,
    y0: i32,
    w: i32,
    h: i32,
    top: Vec<f32>,
}

impl Obstacles {
    /// Height of the tallest thing within a tile of `(x, y)` (an airframe is
    /// about a tile across), px above the airfield.
    pub fn at(&self, x: f32, y: f32) -> f32 {
        let (cx, cy) = (x.floor() as i32, y.floor() as i32);
        let mut best = 0.0f32;
        for dy in -1..=1 {
            for dx in -1..=1 {
                let (tx, ty) = (cx + dx - self.x0, cy + dy - self.y0);
                if tx >= 0 && ty >= 0 && tx < self.w && ty < self.h {
                    best = best.max(self.top[(ty * self.w + tx) as usize]);
                }
            }
        }
        best
    }
}

impl Sim {
    /// The tallest thing on every tile of the map: hills (above the
    /// airfield's own level), trees and buildings (B126 r2 physics).
    pub fn air_obstacles(&self) -> Obstacles {
        let (w, h) = (self.map.w, self.map.h);
        let base = self
            .rail
            .airport
            .as_ref()
            .and_then(|ap| ap.runway.first().copied())
            .map(|(x, y)| self.map.ground_px(x as f32 + 0.5, y as f32 + 0.5) as f32)
            .unwrap_or(0.0);
        let mut top = vec![0.0f32; (w * h) as usize];
        for y in 0..h {
            for x in 0..w {
                let t = self.map.at(x, y);
                let g = self.map.ground_px(x as f32 + 0.5, y as f32 + 0.5) as f32 - base;
                let tree = if t.prop.is_tree() { TREE_PX } else { 0.0 };
                top[(y * w + x) as usize] = (g + tree).max(0.0);
            }
        }
        for lot in &self.lots {
            let hpx = lot.storeys as f32 * STOREY_PX + ROOF_PX;
            for ty in lot.y..lot.y + lot.h {
                for tx in lot.x..lot.x + lot.w {
                    if tx >= 0 && ty >= 0 && tx < w && ty < h {
                        let g = self.map.ground_px(tx as f32 + 0.5, ty as f32 + 0.5) as f32 - base;
                        let i = (ty * w + tx) as usize;
                        top[i] = top[i].max(g + hpx);
                    }
                }
            }
        }
        Obstacles { x0: 0, y0: 0, w, h, top }
    }

    /// The worst shortfall of a mover's flight over what stands under it, px
    /// (negative: it clears everything by that much). Only the airborne part
    /// counts: on the runway, the taxiway or the water it is on the ground.
    pub fn air_clearance(&self, m: &Mover, obs: &Obstacles) -> f32 {
        self.air_clearance_at(m, obs).0
    }

    /// As [`Self::air_clearance`], with where the worst point is: (shortfall,
    /// distance along, x, y, lift, the obstacle's height).
    pub fn air_clearance_at(&self, m: &Mover, obs: &Obstacles) -> (f32, f32, f32, f32, f32, f32) {
        let len = m.route_len();
        let mut worst = f32::MIN;
        let mut at = (0.0, 0.0, 0.0, 0.0, 0.0);
        let mut s = 0.0;
        while s <= len {
            let lift = airmotion::lift_at(m, s);
            if lift > 0.5 {
                let k = AircraftKind::from_code(m.set);
                let (x, y) = airmotion::smooth_at(m, s, airmotion::window_for(lift, k));
                let need = obs.at(x, y) + CLEAR_PX;
                // Near the ground (the flare, the rotation) the airfield
                // itself is graded flat: only things that stand count.
                let short = need - lift - if obs.at(x, y) <= 0.5 { CLEAR_PX } else { 0.0 };
                if short > worst {
                    worst = short;
                    at = (s, x, y, lift, obs.at(x, y));
                }
            }
            s += 0.5;
        }
        (worst, at.0, at.1, at.2, at.3, at.4)
    }

    /// For the shot tools: why the next runway flight would be held (the
    /// worst point of its planned route at the steepest gradient).
    pub fn debug_runway_clearance(&self, arrival: bool) -> Option<(f32, f32, f32, f32, f32, f32)> {
        let ap = self.rail.airport.clone()?;
        let (route, ext, n) = self.runway_route(&ap, arrival, 0);
        let mut m = Mover { route, set: AircraftKind::Narrow.code(), mode: if arrival { 1 } else { 0 }, ..blank() };
        m.phase = pack_marks(ext as f32, n as f32);
        m.line = 10;
        let obs = self.air_obstacles();
        Some(self.air_clearance_at(&m, &obs))
    }

    /// The air era (the vehicle ladder): 0 the pioneers (airships,
    /// propliners), 1 the first jets in bare metal, 2 the white-bodied jets,
    /// 3 today's.
    pub fn air_era(&self) -> u8 {
        self.tech.vehicle_era()
    }

    /// The climb-out past the threshold `first`, running `-dir` along the
    /// runway: ten tiles straight, then a turn away from the town (a
    /// staircase the smoothed path flies as a 45° arc and a diagonal).
    pub(crate) fn climb_out(&self, ap: &Airport, end: u8) -> Vec<(i32, i32)> {
        let (mut dx, mut dy) = ap.dir();
        // End 0 leaves past the first tile (running -dir), end 1 past the last.
        let start = if end == 0 {
            dx = -dx;
            dy = -dy;
            ap.runway[0]
        } else {
            *ap.runway.last().unwrap_or(&ap.runway[0])
        };
        let away = self.away_side(ap);
        let mut out = Vec::new();
        let (mut x, mut y) = start;
        let mut n = 0;
        while n < airmotion::EXT_TILES {
            if n < 10 || n % 2 == 0 {
                x += dx;
                y += dy;
            } else {
                x += away.0;
                y += away.1;
            }
            out.push((x, y));
            n += 1;
        }
        out
    }

    /// The side of the runway away from the town (where a turn-out or a
    /// circuit flies): a unit step across the runway.
    pub(crate) fn away_side(&self, ap: &Airport) -> (i32, i32) {
        let (dx, dy) = ap.dir();
        let perp = (dy.abs(), dx.abs());
        let (fx, fy) = self.founding;
        let mid = ap.runway[ap.runway.len() / 2];
        let to_town = (fx - mid.0) * perp.0 + (fy - mid.1) * perp.1;
        if to_town > 0 {
            (-perp.0, -perp.1)
        } else {
            perp
        }
    }

    /// Plan a departure or arrival on `route`: the marks, the gradient that
    /// clears what is under the climb-out, and the era. Returns `None` when no
    /// gradient a real aircraft could fly clears it (the flight is held).
    pub(crate) fn plan_runway_mover(&self, mut m: Mover, ext: usize, n: usize, obs: &Obstacles) -> Option<Mover> {
        m.phase = pack_marks(ext as f32, n as f32);
        for extra in 0..=10u8 {
            m.line = extra;
            if self.air_clearance(&m, obs) <= 0.0 {
                return Some(m);
            }
        }
        None
    }

    /// The flying club's circuit (B126 r2): take off, upwind, a turn onto the
    /// crosswind leg, downwind past the far end, base, final, land on the same
    /// runway the other way and taxi back to the gate. `None` where the circuit
    /// would fly over something taller than its height.
    pub(crate) fn circuit_route(&self, ap: &Airport, obs: &Obstacles, kind: AircraftKind, livery: u8) -> Option<Mover> {
        let (dx, dy) = ap.dir();
        let n = ap.runway.len() as i32;
        let away = self.away_side(ap);
        let first = ap.runway[0];
        let last = *ap.runway.last()?;
        let mut route = vec![ap.gate];
        route.extend(ap.taxiway.iter().copied());
        let mut rw = ap.runway.clone();
        rw.reverse();
        route.extend(rw.iter().copied());
        let at = |p: (i32, i32), along: i32, across: i32| (p.0 - dx * along + away.0 * across, p.1 - dy * along + away.1 * across);
        // Upwind 7 tiles past `first`, crosswind 7 out, downwind back past
        // the far end by 7, base 7 in, final 7 to the far threshold.
        let leg = 7;
        for i in 1..=leg {
            route.push(at(first, i, 0));
        }
        for j in 1..=leg {
            route.push(at(first, leg, j));
        }
        for i in (-(n - 1 + leg)..leg).rev() {
            route.push(at(first, i, leg));
        }
        for j in (0..leg).rev() {
            route.push(at(first, -(n - 1 + leg), j));
        }
        for i in (-(n - 1 + leg - 1))..=-(n - 1) {
            route.push(at(first, i, 0));
        }
        let _ = last;
        // The landing roll back towards `first`, then the taxiway home.
        let touch_s;
        {
            let m = Mover { route: route.clone(), ..blank() };
            touch_s = m.route_len() + 0.8;
        }
        route.extend(ap.runway.iter().rev().skip(1).copied());
        route.push(ap.taxiway[0]);
        route.push(ap.gate);
        route.dedup();
        let roll0 = dist_to(&route, 1 + ap.taxiway.len());
        let lo = roll0 + airmotion::takeoff_share(kind) * n as f32;
        let mut m = Mover {
            route,
            speed: 0.9,
            set: kind.code() | (livery << 4),
            mode: mode::CIRCUIT,
            phase: pack_marks(lo, touch_s),
            // The air era in the low bits, the runway length above.
            cars: self.air_era() | ((n.clamp(4, 63) as u8) << 2),
            ..blank()
        };
        // The circuit height: the usual 90 px, or higher where the pattern
        // crosses the town (a real circuit keeps 1,000 ft over what is under
        // it).
        for alt in [90.0f32, 120.0, 160.0, 200.0, 240.0, 300.0, 360.0] {
            m.line = (alt / 4.0) as u8;
            if self.air_clearance(&m, obs) <= 0.0 {
                return Some(m);
            }
        }
        None
    }

    /// B126 r2: field, water and beach work (a duster's dip over the crop, a
    /// floatplane's climb-out, a banner's drone along the beach) keeps its
    /// profile but never goes lower than the trees, roofs and hills it
    /// crosses: the floor (`line`, 4 px a step) is raised until the route
    /// clears them (`airmotion::lift_at`, mode WORK). `None` when no floor
    /// clears the route.
    pub(crate) fn plan_work(&self, mut m: Mover) -> Option<Mover> {
        let obs = self.air_obstacles();
        for step in 0..=63u8 {
            m.line = step * 4;
            if self.air_clearance(&m, &obs) <= 0.0 {
                return Some(m);
            }
        }
        // Not clear at any floor (a shore building right where a floatplane
        // lifts off): the work is not flown.
        None
    }

    /// Plan a rotorcraft's or airship's cruise height over what its route
    /// crosses (the `line` byte, 4 px a step), and for a sortie the height it
    /// comes down to: the pad, or a hover clear of the roofs round it. `None`
    /// when no height up to the top of the sky clears the route.
    fn plan_over_town(&self, mut m: Mover, obs: &Obstacles) -> Option<Mover> {
        let top = m.route.iter().map(|&(x, y)| obs.at(x as f32 + 0.5, y as f32 + 0.5)).fold(0.0f32, f32::max);
        let cruise = top + CLEAR_PX + 30.0;
        m.line = ((cruise / 4.0).ceil() as u32).min(255) as u8;
        if self.air_clearance(&m, obs) <= 0.0 {
            return Some(m);
        }
        if m.mode == mode::SORTIE {
            // Hover over the spot instead of landing on it.
            let (spot, _) = airmotion::marks(m.phase);
            let i = m.route.len() / 2;
            let (x, y) = m.route[i];
            let hover = obs.at(x as f32 + 0.5, y as f32 + 0.5) + CLEAR_PX + 24.0;
            for k in 0..12 {
                m.phase = pack_marks(spot, (hover + k as f32 * 20.0) / 4.0);
                if self.air_clearance(&m, obs) <= 0.0 {
                    return Some(m);
                }
            }
        }
        None
    }

    /// Where the hospital is (the medical helicopter's pad is on its roof).
    fn hospital_pad(&self) -> Option<((i32, i32), f32)> {
        self.lots.iter().find_map(|l| {
            matches!(l.kind, crate::LotKind::Landmark(crate::landmarks::LandmarkKind::Hospital)).then(|| {
                // Just over the pad on the roof (the planner keeps its usual
                // margin over everything, the hospital included).
                ((l.x + l.w / 2, l.y + l.h / 2), l.storeys as f32 * STOREY_PX + ROOF_PX + CLEAR_PX + 1.0)
            })
        })
    }

    /// A straight-ish line in from the edge of the view to `spot`, and on out
    /// the far side: the route of a sortie. `len` tiles each way.
    fn through(&self, spot: (i32, i32), seed: u64, len: i32) -> Vec<(i32, i32)> {
        let mut r = self.rng(seed);
        let (ax, ay) = if r.chance(0.5) { (1, 0) } else { (0, 1) };
        let s = if r.chance(0.5) { 1 } else { -1 };
        let bend = r.usize(3) as i32 - 1;
        let mut out = Vec::new();
        for i in -len..=len {
            let off = if i > 0 { (i / 3) * bend } else { 0 };
            out.push((spot.0 + ax * i * s + ay * off, spot.1 + ay * i * s + ax * off));
        }
        out
    }

    /// A square loop of `r` tiles round `c` (an orbit).
    fn ring(c: (i32, i32), r: i32) -> Vec<(i32, i32)> {
        let mut out = Vec::new();
        for i in -r..r {
            out.push((c.0 + i, c.1 - r));
        }
        for j in -r..r {
            out.push((c.0 + r, c.1 + j));
        }
        for i in (-r + 1..=r).rev() {
            out.push((c.0 + i, c.1 + r));
        }
        for j in (-r + 1..=r).rev() {
            out.push((c.0 - r, c.1 + j));
        }
        out
    }

    /// B126 r2: a medical helicopter to the hospital's roof pad, a police
    /// helicopter orbiting the centre, a news helicopter over the busiest
    /// landmark; each only where the city has what it serves.
    pub(crate) fn spawn_helicopter(&mut self, which: u8) -> bool {
        let obs = self.air_obstacles();
        let kind = AircraftKind::Helicopter;
        let era = self.air_era();
        let m = match which {
            // Medical: in to the pad, a minute on the roof, and away.
            1 => {
                let Some((pad, roof)) = self.hospital_pad() else { return false };
                let route = self.through(pad, 0x4E11 ^ self.rail.tick, 18);
                let spot = dist_to(&route, 18);
                Mover {
                    route,
                    speed: kind.speed(),
                    set: kind.code() | (1 << 4),
                    mode: mode::SORTIE,
                    phase: pack_marks(spot, roof / 4.0),
                    cars: era,
                    ..blank()
                }
            }
            // Police: a slow orbit over the middle of town, twice round.
            2 => {
                let c = self.founding;
                let mut route = Self::ring(c, 6);
                let again = route.clone();
                route.extend(again);
                Mover { route, speed: kind.speed(), set: kind.code() | (2 << 4), mode: mode::ORBIT, cars: era, ..blank() }
            }
            // News: an orbit over a landmark (the stadium, the hall), or the
            // centre if there is none.
            _ => {
                let c = self
                    .lots
                    .iter()
                    .filter(|l| matches!(l.kind, crate::LotKind::Landmark(_)))
                    .map(|l| (l.x + l.w / 2, l.y + l.h / 2))
                    .last()
                    .unwrap_or(self.founding);
                let mut route = Self::ring(c, 4);
                let again = route.clone();
                route.extend(again);
                Mover { route, speed: kind.speed(), set: kind.code(), mode: mode::ORBIT, cars: era, ..blank() }
            }
        };
        let Some(m) = self.plan_over_town(m, &obs) else { return false };
        self.rail.movers.push(m);
        true
    }

    /// B126 r2: an airship crossing the view slowly, in the early air eras.
    pub(crate) fn spawn_airship(&mut self) -> bool {
        let (fx, fy) = self.founding;
        let mut r = self.rng(0xA125 ^ self.rail.tick);
        let off = r.usize(9) as i32 - 4;
        let route: Vec<(i32, i32)> = (-34..=34).map(|i| (fx + i, fy + off + i / 6)).collect();
        let kind = AircraftKind::Airship;
        let m = Mover {
            route,
            speed: kind.speed(),
            set: kind.code() | ((r.usize(2) as u8) << 4),
            mode: mode::CROSSING,
            cars: self.air_era(),
            ..blank()
        };
        let obs = self.air_obstacles();
        let Some(m) = self.plan_over_town(m, &obs) else { return false };
        self.rail.movers.push(m);
        true
    }

    /// For the shot tools and tests: a club circuit at the field now, if one
    /// can be flown clear of the town.
    pub fn debug_circuit(&self, ap: &Airport, obs: &Obstacles) -> Option<Mover> {
        self.circuit_route(ap, obs, AircraftKind::Cessna, 0)
    }

    /// For the shot tools and tests: send every helicopter service up now.
    pub fn debug_helicopters(&mut self) -> usize {
        (0..3u8).filter(|&w| self.spawn_helicopter(w)).count()
    }

    /// B126 r2 (D184): the military is sent only to an emergency. The
    /// emergencies lane calls this with the site; a tandem-rotor transport
    /// flies in, hovers over it and leaves. Returns whether one was sent.
    pub fn send_military(&mut self, site: (i32, i32)) -> bool {
        let kind = AircraftKind::Military;
        let route = self.through(site, 0x3117 ^ self.rail.tick, 20);
        let spot = dist_to(&route, 20);
        let obs = self.air_obstacles();
        let hover = (obs.at(site.0 as f32, site.1 as f32) + 60.0) / 4.0;
        let m = Mover {
            route,
            speed: kind.speed(),
            set: kind.code() | ((self.rng(0x3118).usize(2) as u8) << 4),
            mode: mode::SORTIE,
            phase: pack_marks(spot, hover),
            cars: self.air_era(),
            ..blank()
        };
        let Some(m) = self.plan_over_town(m, &obs) else { return false };
        self.rail.movers.push(m);
        self.events.push(crate::Event { time: self.time, text: "a military helicopter flies in to the emergency".into() });
        true
    }
}

/// Distance along `route` to point `idx` (tiles, as `Mover::route_len`
/// counts them).
pub(crate) fn dist_to(route: &[(i32, i32)], idx: usize) -> f32 {
    route[..(idx + 1).min(route.len())]
        .windows(2)
        .map(|w| ((w[1].0 - w[0].0).abs() + (w[1].1 - w[0].1).abs()) as f32)
        .sum()
}

/// An aircraft mover with nothing set.
pub(crate) fn blank() -> Mover {
    Mover {
        kind: MoverKind::Aircraft,
        route: Vec::new(),
        travelled: 0.0,
        speed: 1.0,
        shuttle: false,
        back: false,
        cars: 0,
        lift: 0,
        dwell: 0.0,
        cooldown: 0.0,
        set: 0,
        line: 0,
        mode: 0,
        phase: 0.0,
        turn: 0,
        stock: Default::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flights::{Flight, AircraftKind as K};
    use crate::Pace;

    fn world(seed: u64, days: f64) -> Sim {
        let vp = map::world_for_viewport(7040, 1440);
        let focus = map::screen_to_tile(&vp, 3520.0, 720.0);
        let mut s = Sim::with_focus(seed, Pace::Month, vp.w, vp.h, focus);
        s.set_viewport(vp.origin.0, vp.origin.1, 7040, 1440);
        s.ending.world_days = 1e9;
        s.run_to(8.0 * 86400.0);
        s.plan_rail();
        s.run_to(days * 86400.0);
        s.plan_rail();
        s
    }

    /// B126 r2 physics: over a busy half hour (departures, arrivals, a club
    /// circuit, every helicopter service, an emergency sortie), no aircraft is
    /// ever drawn lower than what stands under it (buildings at their storeys,
    /// trees, hills) and none is ever under the ground.
    #[test]
    fn aircraft_never_fly_through_buildings_or_terrain() {
        let mut checked = 0;
        for seed in [1u64, 7] {
            let mut s = world(seed, 22.0);
            let Some(ap) = s.rail.airport.clone() else {
                eprintln!("seed {seed}: no airport");
                continue;
            };
            s.set_clock_hour(9.0);
            let day = (s.time / 86400.0).floor() as i64;
            let at = (s.hod() * 60.0) as u32;
            s.rail.flight_day = day;
            s.rail.flight_next = 0;
            s.rail.flight_sched = [(K::Narrow, false), (K::Turboprop, true), (K::RegionalJet, false), (K::Narrow, true)]
                .iter()
                .map(|&(kind, arrival)| Flight { at, kind, livery: 0, arrival })
                .collect();
            let obs = s.air_obstacles();
            if let Some(m) = s.debug_circuit(&ap, &obs) {
                s.rail.movers.push(m);
            }
            s.debug_helicopters();
            let site = s.founding;
            s.send_military(site);
            let (mut samples, mut through, mut below) = (0, 0, 0);
            let mut worst = f32::MIN;
            for step in 0..(1800.0 / 0.25) as usize {
                s.transport_step(0.25);
                if step % 4 != 0 {
                    continue;
                }
                for m in s.rail.movers.iter().filter(|m| m.kind == MoverKind::Aircraft) {
                    let a = airmotion::attitude(m);
                    samples += 1;
                    if a.lift < -0.01 {
                        below += 1;
                    }
                    let top = obs.at(a.x, a.y);
                    if a.lift > 0.5 && top > 0.5 {
                        worst = worst.max(top - a.lift);
                        if top > a.lift {
                            through += 1;
                        }
                    }
                }
                // B216's own aircraft (the airport engine works a laid-out
                // field): their height over the same obstacles.
                if let Some(f) = s.rail.ops.layout.as_ref().map(|l| l.frame) {
                    for p in &s.rail.ops.planes {
                        if p.phase == crate::airops::Phase::Gone {
                            continue;
                        }
                        let (x, y) = f.world(p.at.0, p.at.1);
                        let lift = p.lift_px() as f32;
                        samples += 1;
                        let top = obs.at(x, y);
                        if lift > 0.5 && top > 0.5 {
                            worst = worst.max(top - lift);
                            if top > lift {
                                through += 1;
                                eprintln!("airops {:?} {:?} at ({x:.1},{y:.1}) lift {lift:.0} under {top:.0}", p.kind, p.phase);
                            }
                        }
                    }
                }
            }
            eprintln!("seed {seed}: {samples} samples, {through} through, {below} below ground, worst {worst:.0} px");
            assert_eq!(below, 0, "seed {seed}: an aircraft under the ground");
            assert_eq!(through, 0, "seed {seed}: an aircraft through a building, tree or hill (worst {worst:.0} px)");
            checked += samples;
        }
        assert!(checked > 100, "only {checked} samples");
    }

    /// D184: the military flies only to an emergency (never on the timetable),
    /// and airships only in the early air eras.
    #[test]
    fn military_only_for_emergencies_and_airships_only_early() {
        use crate::flights::{flight_mix, schedule, Facts};
        use crate::transit::AirportStage;
        for stage in [AirportStage::Strip, AirportStage::Regional, AirportStage::International] {
            let f = Facts { water: true, farms: true, shore: true };
            assert!(!flight_mix(stage, f).iter().any(|(k, _)| matches!(k, K::Military | K::Airship | K::Helicopter)));
            for day in 0..30 {
                assert!(!schedule(5, day, stage, f).iter().any(|fl| fl.kind == K::Military));
            }
        }
        let mut s = world(3, 14.0);
        s.set_clock_hour(11.0);
        let era = s.air_era();
        let before = s.rail.movers.iter().filter(|m| m.set & 15 == K::Military.code()).count();
        for _ in 0..(1200.0 / 0.25) as usize {
            s.transport_step(0.25);
        }
        let mil = s.rail.movers.iter().filter(|m| m.kind == MoverKind::Aircraft && m.set & 15 == K::Military.code()).count();
        assert_eq!(before + mil, 0, "a military aircraft flew with no emergency");
        let site = s.founding;
        assert!(s.send_military(site), "the emergency got no military helicopter");
        assert!(s.rail.movers.iter().any(|m| m.set & 15 == K::Military.code()));
        // Airships: early eras only.
        s.rail.movers.retain(|m| m.kind != MoverKind::Aircraft);
        s.rail.next_airship = 0.0;
        for _ in 0..40 {
            s.transport_step(0.25);
        }
        let ships = s.rail.movers.iter().filter(|m| m.kind == MoverKind::Aircraft && m.set & 15 == K::Airship.code()).count();
        if era <= 1 {
            eprintln!("air era {era}: {ships} airship(s)");
        } else {
            assert_eq!(ships, 0, "an airship in air era {era}");
        }
    }
}
