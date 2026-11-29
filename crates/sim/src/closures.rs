//! Road closures for events (B212 stage 2, D182).
//!
//! A parade route or a marathon course is closed to traffic while it runs: the
//! police clear it before the barriers go up and keep it clear until the
//! clean-up crews are done. In the sim that is a set of closed road tiles:
//! * no new trip is routed through them (`route_between` treats them as walls);
//! * a vehicle whose route runs into them is sent round (a new route from
//!   where it is, the closed tiles blocked), or out of town if there is no way
//!   round;
//! * a vehicle already on a closed tile when the closure starts is cleared off
//!   before the barriers go up (it is removed; a resident's car goes home).
//!
//! Checked every traffic step while a closure stands, so vehicles from every
//! source (deliveries, buses, call-outs) obey it, not just new trips.

use std::collections::BTreeSet;

use crate::traffic::VehicleKind;
use crate::Sim;

/// How far ahead (tiles of route) a driver looks for the barriers.
const LOOKAHEAD: f32 = 6.0;

fn tile_at(route: &[(i32, i32)], d: f32) -> Option<(i32, i32)> {
    let mut acc = 0.0f32;
    for w in route.windows(2) {
        let seg = ((w[1].0 - w[0].0).abs() + (w[1].1 - w[0].1).abs()) as f32;
        if d <= acc + seg + 1e-3 {
            let k = (d - acc).round().clamp(0.0, seg) as i32;
            let (dx, dy) = ((w[1].0 - w[0].0).signum(), (w[1].1 - w[0].1).signum());
            return Some((w[0].0 + dx * k, w[0].1 + dy * k));
        }
        acc += seg;
    }
    route.last().copied()
}

/// Every tile a route passes over, in order.
fn tiles_of(route: &[(i32, i32)]) -> Vec<(i32, i32)> {
    let mut out = Vec::new();
    for w in route.windows(2) {
        let (dx, dy) = ((w[1].0 - w[0].0).signum(), (w[1].1 - w[0].1).signum());
        let mut p = w[0];
        out.push(p);
        while p != w[1] {
            p = (p.0 + dx, p.1 + dy);
            out.push(p);
        }
    }
    if out.is_empty() {
        out.extend(route.first().copied());
    }
    out
}

fn route_len(route: &[(i32, i32)]) -> f32 {
    route.windows(2).map(|w| ((w[1].0 - w[0].0).abs() + (w[1].1 - w[0].1).abs()) as f32).sum()
}

impl Sim {
    /// Close these road tiles to traffic (empty: open everything). Returns how
    /// many vehicles were cleared off the closed tiles.
    pub fn set_road_closures(&mut self, tiles: &[(i32, i32)]) -> usize {
        let new: BTreeSet<(i32, i32)> = tiles.iter().copied().collect();
        if new == self.traffic.closed {
            return 0;
        }
        self.traffic.closed = new;
        self.enforce_closures()
    }

    /// The tiles closed to traffic now.
    pub fn road_closures(&self) -> &BTreeSet<(i32, i32)> {
        &self.traffic.closed
    }

    /// Vehicles standing on a closed tile (0 while a closure is kept).
    pub fn vehicles_in_closure(&self) -> usize {
        if self.traffic.closed.is_empty() {
            return 0;
        }
        self.traffic
            .vehicles
            .iter()
            .filter(|v| tile_at(&v.route, v.travelled).is_some_and(|t| self.traffic.closed.contains(&t)))
            .count()
    }

    /// Keep the closure: clear what is inside, send round what is heading in.
    /// Cheap when nothing is closed. Returns how many vehicles were cleared.
    pub(crate) fn enforce_closures(&mut self) -> usize {
        if self.traffic.closed.is_empty() {
            return 0;
        }
        let closed = std::mem::take(&mut self.traffic.closed);
        let mut cleared = 0usize;
        let mut keep = Vec::with_capacity(self.traffic.vehicles.len());
        let mut homes: Vec<u32> = Vec::new();
        for mut v in std::mem::take(&mut self.traffic.vehicles) {
            let here = tile_at(&v.route, v.travelled);
            if here.is_some_and(|t| closed.contains(&t)) {
                // Inside the course when the barriers go up: cleared off.
                cleared += 1;
                if let Some(pid) = v.person {
                    homes.push(pid);
                }
                continue;
            }
            // Heading in? Look along the rest of the route (all of it: a
            // route that crosses the course anywhere must go round).
            let rest_from = v.travelled.floor().max(0.0);
            let total = route_len(&v.route);
            let mut hits = false;
            let mut d = rest_from;
            while d <= total + 0.5 {
                if tile_at(&v.route, d).is_some_and(|t| closed.contains(&t)) {
                    hits = true;
                    break;
                }
                d += 1.0;
            }
            if !hits {
                keep.push(v);
                continue;
            }
            if self.go_round(&mut v, &closed) {
                keep.push(v);
            } else {
                // No way round from here: stop short of the barriers. The
                // driver turns off at the last open tile and the trip ends
                // there (counted as cleared: it never enters the course).
                let mut stop = rest_from;
                let mut d = rest_from;
                while d <= (rest_from + LOOKAHEAD * 40.0).min(total) {
                    if tile_at(&v.route, d + 1.0).is_some_and(|t| closed.contains(&t)) {
                        break;
                    }
                    stop = d;
                    d += 1.0;
                }
                if stop <= v.travelled + 0.05 || v.kind == VehicleKind::Emergency {
                    cleared += 1;
                    if let Some(pid) = v.person {
                        homes.push(pid);
                    }
                    continue;
                }
                let mut r = Vec::new();
                for t in tiles_of(&v.route) {
                    r.push(t);
                    if route_len(&r) >= stop {
                        break;
                    }
                }
                v.route = crate::traffic::simplify_route(&r);
                v.slot = None;
                v.jn.reset();
                keep.push(v);
            }
        }
        self.traffic.vehicles = keep;
        self.traffic.closed = closed;
        self.traffic.closure_cleared += cleared as u32;
        for pid in homes {
            self.commuter_home(pid);
        }
        cleared
    }

    /// A new route from the next whole tile to the trip's end (or out of town),
    /// with the closed tiles and the tile behind blocked.
    fn go_round(&self, v: &mut crate::traffic::Vehicle, closed: &BTreeSet<(i32, i32)>) -> bool {
        let c = v.travelled;
        let total = route_len(&v.route);
        let d_cut = (c.floor() + 1.0).max(c + 0.3).min(total);
        let Some(from) = tile_at(&v.route, d_cut) else { return false };
        if closed.contains(&from) {
            return false;
        }
        let prev = tile_at(&v.route, d_cut - 1.0).unwrap_or(from);
        let mut blocked = closed.clone();
        if prev != from {
            blocked.insert(prev);
        }
        let to = *v.route.last().unwrap_or(&v.to);
        let mut targets = vec![to];
        let mut portals = self.portals();
        portals.sort_by_key(|p| (p.0 - from.0).abs() + (p.1 - from.1).abs());
        targets.extend(portals.into_iter().take(4));
        let seed = v.started.to_bits() ^ 0xC105_ED;
        for (k, t) in targets.into_iter().enumerate() {
            if t == from || blocked.contains(&t) {
                continue;
            }
            let Some(mut tail) = crate::grid::route_lanes(&self.map, from, t, seed, &blocked) else { continue };
            tail.dedup();
            if tail.len() < 2 {
                continue;
            }
            let mut r = Vec::new();
            for p in tiles_of(&v.route) {
                r.push(p);
                if route_len(&r) >= d_cut - 1e-3 {
                    break;
                }
            }
            if r.last() != Some(&from) {
                r.push(from);
            }
            r.extend_from_slice(&tail[1..]);
            v.route = crate::traffic::simplify_route(&r);
            if k > 0 {
                v.to = t;
                v.slot = None;
                v.jn.leaving = true;
            }
            v.hw = (0.0, 0.0);
            v.jn.reset();
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use crate::jn_tests::{tick, town};

    /// The marathon closes a stretch of the main streets 07:00-14:00: traffic
    /// goes round it, nothing is inside it while it stands, and the town keeps
    /// moving. Then it reopens.
    #[test]
    fn a_marathon_closure_is_kept_clear_and_traffic_goes_round() {
        let mut s = town(7, 22.0);
        s.run_to(22.0 * 86400.0 + 9.0 * 3600.0);
        for _ in 0..300 {
            tick(&mut s);
        }
        // The course: the busiest road tiles the traffic is on now (a stretch of
        // the main streets), taken from the vehicles' own routes.
        let mut count: std::collections::BTreeMap<(i32, i32), u32> = Default::default();
        for v in &s.traffic.vehicles {
            for t in super::tiles_of(&v.route) {
                *count.entry(t).or_default() += 1;
            }
        }
        let mut busy: Vec<((i32, i32), u32)> = count.into_iter().collect();
        busy.sort_by_key(|x| std::cmp::Reverse(x.1));
        let course: Vec<(i32, i32)> = busy.iter().take(24).map(|x| x.0).collect();
        assert!(course.len() >= 12, "a town with traffic: {}", s.traffic.vehicles.len());
        let before = s.traffic.vehicles.len();
        let crossing_before = s.traffic.vehicles.iter().filter(|v| super::tiles_of(&v.route).iter().any(|t| course.contains(t))).count();
        assert!(crossing_before > 0, "some routes used the course");
        s.set_road_closures(&course);
        assert_eq!(s.vehicles_in_closure(), 0, "cleared before the barriers went up");
        let mut inside = 0usize;
        let mut max_inside_frames = 0usize;
        let arrived0 = s.traffic.arrived;
        for step in 0..3000 {
            tick(&mut s);
            let n = s.vehicles_in_closure();
            inside += n;
            if n > 0 {
                max_inside_frames += 1;
            }
            if step % 500 == 0 {
                // No live route crosses the course.
                for v in &s.traffic.vehicles {
                    let rest: Vec<(i32, i32)> = super::tiles_of(&v.route);
                    let d0 = v.travelled.floor() as usize;
                    assert!(!rest.iter().skip(d0 + 1).any(|t| course.contains(t)), "a route still runs through the course");
                }
            }
        }
        println!(
            "closure: {} tiles, {before} vehicles before, {crossing_before} routes crossed it, cleared {}, arrived {} in 300 s, now {}",
            course.len(),
            s.traffic.closure_cleared,
            s.traffic.arrived - arrived0,
            s.traffic.vehicles.len()
        );
        assert_eq!(inside, 0, "vehicle-frames inside the closed course ({max_inside_frames} frames)");
        assert!(s.traffic.arrived > arrived0, "the town keeps moving round the closure");
        // Reopened: the closure is gone and routes may use the streets again.
        s.set_road_closures(&[]);
        assert!(s.road_closures().is_empty());
    }
}
