//! B94b: vehicles that cannot get on. Nothing is ever taken off the road
//! mid-map: a vehicle that has stood too long first looks for another way
//! (a reroute round the junction it is stuck at), then, if it is in a ring that
//! nothing else will break, is let into the junction without its room-beyond
//! check for a few seconds (the ring turns), and as a last resort it is sent to
//! leave the town at the nearest portal.

use std::collections::BTreeSet;

use crate::junction::Deny;
use crate::Sim;

/// Seconds at a standstill before a driver looks for another way.
const REROUTE_AFTER: f32 = 25.0;
/// Seconds between one driver's looks for another way.
const REROUTE_EVERY: f64 = 45.0;
/// Seconds before the room check is waived for the head of a ring.
const FORCE_AFTER: f32 = 60.0;
/// Seconds before a driver gives up the trip and leaves.
const LEAVE_AFTER: f32 = 150.0;
/// B247 r4: seconds every member of a ring has stood before one whose real
/// body is clear of every other creeps past it (under the two minutes no
/// vehicle may stand: the ring has to turn before then).
const CREEP_AFTER: f32 = 60.0;
/// B247 r5: the wide creep is on in the product (any driver held a minute by
/// a booking, ring or not, edges through when its real body is clear).
/// `B247_CREEP_ANY=0` switches it off for an A/B (tests only).
#[cfg(test)]
fn creep_any() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("B247_CREEP_ANY").map_or(true, |v| v != "0"))
}
#[cfg(not(test))]
fn creep_any() -> bool {
    true
}
/// B247 r5: one part of the creep rule, off with `NAME=0` (tests only).
#[cfg(test)]
fn creep_sw(name: &str) -> bool {
    std::env::var(name).map_or(true, |v| v != "0")
}
#[cfg(not(test))]
fn creep_sw(_: &str) -> bool {
    true
}
/// B247 r4: seconds a creep lasts unless renewed (every second while the
/// driver is still in the passage it was let into).
const CREEP_FOR: f64 = 2.0;

fn tile_on(route: &[(i32, i32)], d: f32) -> Option<(i32, i32)> {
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

/// The route's nodes up to route distance `d` (a whole number), with a node
/// at `d` itself.
fn prefix(route: &[(i32, i32)], d: f32) -> Vec<(i32, i32)> {
    let mut out = vec![route[0]];
    let mut acc = 0.0f32;
    for w in route.windows(2) {
        let seg = ((w[1].0 - w[0].0).abs() + (w[1].1 - w[0].1).abs()) as f32;
        if d <= acc + seg + 1e-3 {
            if let Some(t) = tile_on(route, d) {
                if out.last() != Some(&t) {
                    out.push(t);
                }
            }
            return out;
        }
        out.push(w[1]);
        acc += seg;
    }
    out
}

impl Sim {
    /// Where road vehicles come in and leave.
    pub(crate) fn portals(&self) -> Vec<(i32, i32)> {
        self.traffic.portals.clone()
    }

    /// Is `t` one of the places a road vehicle may appear or vanish?
    pub(crate) fn is_portal(&self, t: (i32, i32)) -> bool {
        self.traffic.portals.iter().any(|p| (p.0 - t.0).abs() <= 1 && (p.1 - t.1).abs() <= 1)
            || self.cars.highway.first().map_or(false, |h| (h.0 - t.0).abs() <= 2 && (h.1 - t.1).abs() <= 2)
            || self.cars.highway.last().map_or(false, |h| (h.0 - t.0).abs() <= 2 && (h.1 - t.1).abs() <= 2)
    }

    /// The portals: the street tiles nearest the edge of the map, spread out,
    /// and the two ends of the highway. Recomputed now and then as the town
    /// grows.
    pub(crate) fn refresh_road_portals(&mut self) {
        let clock = self.traffic.clock;
        if !self.traffic.portals.is_empty() && clock - self.traffic.portals_at < 900.0 {
            return;
        }
        if clock - self.traffic.portals_at < 60.0 && self.traffic.portals_at > 0.0 {
            return;
        }
        self.traffic.portals_at = clock.max(1e-3);
        let lanes = self.lane_tiles();
        if lanes.len() < 30 {
            self.traffic.portals.clear();
            return;
        }
        let (w, h) = (self.map.w, self.map.h);
        // Only the biggest piece of the street network is the town: a stub or a
        // highway not joined to it is no way in.
        let set: std::collections::HashSet<(i32, i32)> = lanes.iter().copied().collect();
        let mut seen: std::collections::HashSet<(i32, i32)> = Default::default();
        let mut best: Vec<(i32, i32)> = Vec::new();
        for &t0 in &lanes {
            if seen.contains(&t0) {
                continue;
            }
            let mut piece = Vec::new();
            let mut q = vec![t0];
            seen.insert(t0);
            while let Some(c) = q.pop() {
                piece.push(c);
                for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                    let p = (c.0 + dx, c.1 + dy);
                    if set.contains(&p) && seen.insert(p) {
                        q.push(p);
                    }
                }
            }
            if piece.len() > best.len() {
                best = piece;
            }
        }
        let town: std::collections::HashSet<(i32, i32)> = best.iter().copied().collect();
        let lanes = best;
        let d = |t: &(i32, i32)| t.0.min(t.1).min(w - 1 - t.0).min(h - 1 - t.1);
        let dmin = lanes.iter().map(d).min().unwrap_or(0);
        let mut cand: Vec<(i32, (i32, i32))> = lanes
            .iter()
            .filter(|t| d(t) <= dmin + 3 && self.lane_count(**t) <= 2 && !self.is_highway(t.0, t.1))
            .map(|t| (d(t), *t))
            .collect();
        cand.sort();
        let mut out: Vec<(i32, i32)> = Vec::new();
        for (_, t) in cand {
            if out.iter().all(|p| (p.0 - t.0).abs() + (p.1 - t.1).abs() >= 7) {
                out.push(t);
            }
            if out.len() >= 10 {
                break;
            }
        }
        // The highway's two ends, if the highway is joined to the town.
        if let (Some(&a), Some(&b)) = (self.cars.highway.first(), self.cars.highway.last()) {
            if town.contains(&a) && town.contains(&b) {
                out.push(a);
                out.push(b);
            }
        }
        self.traffic.portals = out;
    }

    /// Once a second: look at the vehicles that have stood a long time.
    pub(crate) fn stuck_step(&mut self) {
        let now = self.traffic.clock;
        if now - self.traffic.stuck_at < 1.0 {
            return;
        }
        self.traffic.stuck_at = now;
        self.creep_on(now);
        self.break_rings(now);
        // B94c item 5: budget A* reroutes per frame (keep reroutes rare).
        let mut budget = 1usize;
        for i in 0..self.traffic.vehicles.len() {
            let v = &self.traffic.vehicles[i];
            if v.wreck || v.scene || v.held < REROUTE_AFTER {
                continue;
            }
            // Lights, barriers and people clear on their own; a vehicle held by
            // the one in front is waiting for that one's turn.
            if !(v.jn.why == 4 && matches!(v.jn.deny, Deny::Cells | Deny::Room)) {
                // B256: a driver in the box giving way to another (B193, and
                // B252's lone one) is not refused anything, so nothing below
                // saw it: a lorry stood in a box giving way for nine minutes at
                // the head of a ring nobody in it could open (a siren with
                // it). Held a minute, it may creep on the same terms.
                if v.jn.why == 4 && v.jn.deny == Deny::None && v.jn.yielding && creep_any() && v.held >= CREEP_AFTER && now >= v.jn.creep_until {
                    self.creep_start(i, now);
                }
                continue;
            }
            let held = v.held;
            if held >= LEAVE_AFTER && !v.jn.leaving {
                if self.send_away(i) {
                    continue;
                }
            }
            if now - self.traffic.vehicles[i].jn.reroute_at > REROUTE_EVERY && held < FORCE_AFTER {
                if budget > 0 {
                    self.traffic.vehicles[i].jn.reroute_at = now;
                    if self.reroute_round(i) {
                        self.traffic.rerouted += 1;
                        budget -= 1;
                        continue;
                    }
                }
            }
            if held >= FORCE_AFTER && now >= self.traffic.vehicles[i].jn.force_until + 20.0 {
                self.traffic.vehicles[i].jn.force_until = now + 8.0;
                self.traffic.forced += 1;
            }
            // B247 r4 (iv), wide (on since r5; `B247_CREEP_ANY=0` off): held a minute
            // by a booking with nothing physically in its way, ring or not.
            if creep_any() && held >= CREEP_AFTER && now >= self.traffic.vehicles[i].jn.creep_until {
                self.creep_start(i, now);
            }
        }
    }

    /// The cycle detector: who is waiting for whom (a vehicle held by a booking
    /// waits for the one holding it, a queued one for the one in front) and, in
    /// any ring, the one that has waited longest looks for another way, or is
    /// let into the box without its room check for a few seconds.
    fn break_rings(&mut self, now: f64) {
        let vs = &self.traffic.vehicles;
        let n = vs.len();
        let next: Vec<Option<usize>> = vs
            .iter()
            .map(|v| {
                if v.vel > 0.05 || v.wreck || v.scene {
                    return None;
                }
                let b = if v.jn.why == 4 && matches!(v.jn.deny, Deny::Cells | Deny::Room) {
                    v.jn.blocker
                } else if v.jn.why == 1 {
                    v.jn.leader
                } else {
                    u16::MAX
                };
                (b != u16::MAX && (b as usize) < n).then(|| b as usize)
            })
            .collect();
        let mut state = vec![0u8; n]; // 0 new, 1 on the path, 2 done
        let mut rings: Vec<usize> = Vec::new();
        let mut ring_sets: Vec<Vec<usize>> = Vec::new();
        for start in 0..n {
            if state[start] != 0 {
                continue;
            }
            let mut path: Vec<usize> = Vec::new();
            let mut cur = start;
            loop {
                if state[cur] == 1 {
                    // A ring: from the first time `cur` is on the path.
                    if let Some(p) = path.iter().position(|&x| x == cur) {
                        self.traffic.last_ring = path[p..].to_vec();
                        ring_sets.push(path[p..].to_vec());
                        // B252 stage D: the one let in is one kept out by
                        // somebody's ground (a vehicle only queued behind its
                        // leader cannot go first however long it has waited);
                        // the longest held of those.
                        let vs = &self.traffic.vehicles;
                        let longest = |a: &usize, b: &usize| vs[*a].held.partial_cmp(&vs[*b].held).unwrap_or(std::cmp::Ordering::Equal);
                        let kept_out = |k: usize| vs[k].jn.why == 4 && matches!(vs[k].jn.deny, Deny::Cells | Deny::Room);
                        let best = path[p..]
                            .iter()
                            .copied()
                            .filter(|&k| vs[k].held > 6.0 && kept_out(k))
                            .max_by(longest)
                            .or_else(|| path[p..].iter().copied().filter(|&k| vs[k].held > 6.0).max_by(longest));
                        if let Some(b) = best {
                            rings.push(b);
                        }
                    }
                    break;
                }
                if state[cur] == 2 {
                    break;
                }
                state[cur] = 1;
                path.push(cur);
                match next[cur] {
                    Some(nx) => cur = nx,
                    None => break,
                }
            }
            for &k in &path {
                state[k] = 2;
            }
        }
        // B247 r4: a ring that has stood a minute, which the room waiver and
        // the reroutes have not turned: the member whose real body (no
        // margin, the true turn) is clear of every other body all through
        // the passage it asks for creeps through at walking pace, as a
        // driver edges past. Its body is kept off by everybody, and it stops
        // short of anybody who comes into its way. Never two bodies on one
        // piece of ground.
        let mut crept_ring = vec![false; ring_sets.len()];
        for (r, set) in ring_sets.iter().enumerate() {
            let vs = &self.traffic.vehicles;
            if set.iter().any(|&k| vs[k].held < CREEP_AFTER) || set.iter().any(|&k| now < vs[k].jn.creep_until) {
                continue;
            }
            let mut cands: Vec<usize> = set
                .iter()
                .copied()
                .filter(|&k| vs[k].jn.why == 4 && matches!(vs[k].jn.deny, Deny::Cells | Deny::Room))
                .collect();
            cands.sort_by(|&a, &b| vs[b].held.partial_cmp(&vs[a].held).unwrap_or(std::cmp::Ordering::Equal));
            for k in cands {
                if self.creep_start(k, now) {
                    crept_ring[r] = true;
                    break;
                }
            }
        }
        let rings: Vec<usize> = rings
            .into_iter()
            .filter(|&b| !ring_sets.iter().zip(&crept_ring).any(|(s, &c)| c && s.contains(&b)))
            .collect();
        let mut ring_budget = 1usize;
        for b in rings {
            self.traffic.rings += 1;
            self.traffic.vehicles[b].jn.reroute_at = now;
            if ring_budget > 0 && self.reroute_round(b) {
                self.traffic.rerouted += 1;
                ring_budget -= 1;
            } else {
                self.traffic.vehicles[b].jn.force_until = now + 8.0;
                self.traffic.forced += 1;
            }
        }
    }

    /// B247 r5: let `k` creep through the passage it asks for, if its real
    /// body is clear of every other all the way until its rear is out of the
    /// box (a creeper that stopped in the box locked it), and nobody else is
    /// creeping through the same ground (two capped each other at nothing).
    fn creep_start(&mut self, k: usize, now: f64) -> bool {
        let vs = &self.traffic.vehicles;
        let v = &vs[k];
        let Some(p) = [v.jn.pass.as_ref(), v.jn.next.as_ref()].into_iter().flatten().find(|p| p.exit > v.travelled) else { return false };
        let exit = p.exit;
        let need = if creep_sw("B247_CREEP_REAR") {
            exit - v.travelled + v.kind.length() * 0.5 + 0.1
        } else {
            (exit - v.travelled).min(8.0)
        };
        if creep_sw("B247_CREEP_ONE")
            && vs.iter().enumerate().any(|(j, o)| {
                j != k
                    && now < o.jn.creep_until
                    && [o.jn.pass.as_ref(), o.jn.next.as_ref()].into_iter().flatten().any(|q| q.tiles.iter().any(|t| p.tiles.iter().any(|u| u.0 == t.0)))
            })
        {
            return false;
        }
        if self.creep_room(k, need) < need {
            return false;
        }
        let v = &mut self.traffic.vehicles[k];
        v.jn.creep_until = now + CREEP_FOR;
        v.jn.creep_to = exit;
        v.jn.creep_from = now;
        self.traffic.crept += 1;
        true
    }

    /// B247 r4: a creep goes on while the driver is still short of the end of
    /// the passage it was let into.
    fn creep_on(&mut self, now: f64) {
        for v in self.traffic.vehicles.iter_mut() {
            if now >= v.jn.creep_until || v.jn.creep_until < 0.0 {
                continue;
            }
            // (B247 r5: not one that has come to a stand: the ordinary rules
            // take it on from there)
            if v.travelled < v.jn.creep_to && !v.wreck && !(creep_sw("B247_CREEP_LAPSE") && now - v.jn.creep_from > 4.0 && v.vel < 0.05) {
                v.jn.creep_until = now + CREEP_FOR;
            }
        }
    }

    /// Another way round the junction this vehicle is stuck at: the road it
    /// would leave by is closed to its search, and it may not turn round.
    fn reroute_round(&mut self, i: usize) -> bool {
        let v = &self.traffic.vehicles[i];
        let c = v.travelled;
        let target = [v.jn.pass.as_ref(), v.jn.next.as_ref()].into_iter().flatten().find(|p| p.enter > c - 0.1).cloned();
        let Some(p) = target else { return false };
        let rlen = crate::avoid::route_len(v);
        let d_cut = (c.floor() + 1.0).max(c + 0.3);
        if d_cut >= rlen - 1.0 || d_cut >= p.enter - 0.2 && false {
            return false;
        }
        let Some(from) = tile_on(&v.route, d_cut) else { return false };
        let prev = tile_on(&v.route, d_cut - 1.0).unwrap_or(from);
        let mut blocked: BTreeSet<(i32, i32)> = BTreeSet::new();
        for k in [0.6f32, 1.6] {
            if let Some(t) = tile_on(&v.route, p.exit + k) {
                if t != from {
                    blocked.insert(t);
                }
            }
        }
        if prev != from {
            blocked.insert(prev);
        }
        // The lane part of the route (a bay hop at the end stays as it is).
        let mut end = v.route.len() - 1;
        while end > 0 && !self.map.at(v.route[end].0, v.route[end].1).kind.is_lane() {
            end -= 1;
        }
        let to = v.route[end];
        if blocked.contains(&to) || from == to {
            return false;
        }
        let seed = v.started.to_bits() ^ (now_bits(self.traffic.clock));
        let Some(mut tail) = crate::grid::route_lanes(&self.map, from, to, seed, &blocked) else {
            return false;
        };
        tail.dedup();
        if tail.len() < 2 {
            return false;
        }
        let v = &mut self.traffic.vehicles[i];
        let mut r = prefix(&v.route, d_cut);
        // `tail` starts at `from`, which `prefix` already ends on.
        r.extend_from_slice(&tail[1..]);
        let rest: Vec<(i32, i32)> = v.route[end + 1..].to_vec();
        r.extend(rest);
        v.route = crate::traffic::simplify_route(&r);
        v.hw = (0.0, 0.0);
        v.jn.reset();
        true
    }

    /// The trip is given up: drive out of town by the nearest portal.
    fn send_away(&mut self, i: usize) -> bool {
        let portals = self.portals();
        if portals.is_empty() {
            return false;
        }
        let v = &self.traffic.vehicles[i];
        let c = v.travelled;
        let rlen = crate::avoid::route_len(v);
        let d_cut = (c.floor() + 1.0).max(c + 0.3);
        if d_cut >= rlen - 0.5 {
            return false;
        }
        let Some(from) = tile_on(&v.route, d_cut) else { return false };
        let prev = tile_on(&v.route, d_cut - 1.0).unwrap_or(from);
        let mut blocked: BTreeSet<(i32, i32)> = BTreeSet::new();
        if prev != from {
            blocked.insert(prev);
        }
        // Nearest portal that can be reached.
        let mut order: Vec<(i32, (i32, i32))> = portals.iter().map(|&p| ((p.0 - from.0).abs() + (p.1 - from.1).abs(), p)).collect();
        order.sort();
        let seed = v.started.to_bits() ^ 0x1EAF;
        for (_, p) in order.into_iter().take(4) {
            if p == from {
                continue;
            }
            if let Some(mut tail) = crate::grid::route_lanes(&self.map, from, p, seed, &blocked) {
                tail.dedup();
                if tail.len() < 2 {
                    continue;
                }
                let v = &mut self.traffic.vehicles[i];
                let mut r = prefix(&v.route, d_cut);
                r.extend_from_slice(&tail[1..]);
                v.route = crate::traffic::simplify_route(&r);
                v.to = p;
                v.slot = None;
                v.hw = (0.0, 0.0);
                v.jn.reset();
                v.jn.leaving = true;
                self.traffic.sent_away += 1;
                return true;
            }
        }
        false
    }
}

fn now_bits(t: f64) -> u64 {
    t.to_bits().rotate_left(7)
}
