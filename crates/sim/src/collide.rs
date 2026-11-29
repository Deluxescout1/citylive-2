//! B94/D91: what a road vehicle occupies, and the checker that counts every
//! place two of them (or one and a building, a tree, a prop or a pedestrian)
//! share the same ground.
//!
//! Everything here is in tile space, axis aligned (a vehicle always faces along
//! x or y), so a footprint is a box and an overlap test is four comparisons.

use crate::people::Figure;
use crate::traffic::{Vehicle, VehicleKind};
use crate::{LotKind, Sim};

/// An axis-aligned box on the ground, in tile units.
#[derive(Clone, Copy, Debug)]
pub struct Aabb {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

impl Aabb {
    pub fn around(cx: f32, cy: f32, hx: f32, hy: f32) -> Aabb {
        Aabb { x0: cx - hx, y0: cy - hy, x1: cx + hx, y1: cy + hy }
    }

    #[inline]
    pub fn overlaps(&self, o: &Aabb) -> bool {
        // 0.05 of a tile (about two pixels) is a touch, not an overlap.
        const EPS: f32 = 0.05;
        self.x0 + EPS < o.x1 && o.x0 + EPS < self.x1 && self.y0 + EPS < o.y1 && o.y0 + EPS < self.y1
    }

    pub fn centre(&self) -> (f32, f32) {
        ((self.x0 + self.x1) * 0.5, (self.y0 + self.y1) * 0.5)
    }
}

/// B247 r4: what a vehicle's body covers at one place on its route: the bar
/// it is drawn and checked as, and, swinging round a corner, the body as it
/// really points there (centre, unit heading, half length, half width).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Body {
    pub bar: Aabb,
    pub turn: Option<((f32, f32), (f32, f32), f32, f32)>,
}

impl Body {
    /// The four corners of the turned body.
    fn corners(c: (f32, f32), h: (f32, f32), hl: f32, hw: f32) -> [(f32, f32); 4] {
        let l = (-h.1, h.0);
        let mut out = [(0.0, 0.0); 4];
        for (i, (sl, sw)) in [(1.0, 1.0), (1.0, -1.0), (-1.0, -1.0), (-1.0, 1.0)].into_iter().enumerate() {
            out[i] = (c.0 + sl * hl * h.0 + sw * hw * l.0, c.1 + sl * hl * h.1 + sw * hw * l.1);
        }
        out
    }

    /// A box round all of it.
    pub fn aabb(&self) -> Aabb {
        let mut b = self.bar;
        if let Some((c, h, hl, hw)) = self.turn {
            for q in Self::corners(c, h, hl, hw) {
                b.x0 = b.x0.min(q.0);
                b.y0 = b.y0.min(q.1);
                b.x1 = b.x1.max(q.0);
                b.y1 = b.y1.max(q.1);
            }
        }
        b
    }

    /// The least and greatest of `x·n` over all of it (`n` a grid axis or any
    /// unit vector).
    pub fn extent(&self, n: (f32, f32)) -> (f32, f32) {
        let b = self.bar;
        let mut lo = f32::MAX;
        let mut hi = f32::MIN;
        let mut take = |q: (f32, f32)| {
            let v = q.0 * n.0 + q.1 * n.1;
            lo = lo.min(v);
            hi = hi.max(v);
        };
        for q in [(b.x0, b.y0), (b.x1, b.y0), (b.x0, b.y1), (b.x1, b.y1)] {
            take(q);
        }
        if let Some((c, h, hl, hw)) = self.turn {
            for q in Self::corners(c, h, hl, hw) {
                take(q);
            }
        }
        (lo, hi)
    }

    /// Does any of it, grown by `m` on every side, touch the box `q`? (The
    /// turned body by separating axes: the box's two and the body's two.)
    pub fn touches(&self, q: &Aabb, m: f32) -> bool {
        let g = Aabb { x0: self.bar.x0 - m, y0: self.bar.y0 - m, x1: self.bar.x1 + m, y1: self.bar.y1 + m };
        if g.x0 < q.x1 && q.x0 < g.x1 && g.y0 < q.y1 && q.y0 < g.y1 {
            return true;
        }
        let Some((c, h, hl, hw)) = self.turn else { return false };
        let (hl, hw) = (hl + m, hw + m);
        let k = Self::corners(c, h, hl, hw);
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for p in k {
            x0 = x0.min(p.0);
            y0 = y0.min(p.1);
            x1 = x1.max(p.0);
            y1 = y1.max(p.1);
        }
        if !(x0 < q.x1 && q.x0 < x1 && y0 < q.y1 && q.y0 < y1) {
            return false;
        }
        let l = (-h.1, h.0);
        for (ax, half) in [(h, hl), (l, hw)] {
            let cc = c.0 * ax.0 + c.1 * ax.1;
            let mut lo = f32::MAX;
            let mut hi = f32::MIN;
            for p in [(q.x0, q.y0), (q.x1, q.y0), (q.x0, q.y1), (q.x1, q.y1)] {
                let v = p.0 * ax.0 + p.1 * ax.1;
                lo = lo.min(v);
                hi = hi.max(v);
            }
            if hi <= cc - half || lo >= cc + half {
                return false;
            }
        }
        true
    }
}

/// B247 r4: the real turning body (on unless `B247_ARC=0`, for an A/B).
#[cfg(test)]
pub(crate) fn arc_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("B247_ARC").map_or(true, |v| v != "0"))
}
#[cfg(not(test))]
pub(crate) fn arc_on() -> bool {
    true
}

impl VehicleKind {
    /// Body width across the road, in tiles (the renderer's pixel widths over
    /// the pixel length of the same body, scaled by this kind's length).
    pub fn width(self) -> f32 {
        crate::traffic::VEHICLE_SCALE * match self {
            VehicleKind::Cart => 0.24,
            VehicleKind::Car | VehicleKind::Taxi | VehicleKind::Ev => 0.27,
            VehicleKind::Van => 0.30,
            VehicleKind::Truck => 0.34,
            VehicleKind::Bus => 0.34,
            VehicleKind::Emergency => 0.30,
            VehicleKind::Bike => 0.12,
        }
    }
}

impl Vehicle {
    /// The footprint at route distance `total`, with the front pushed out by
    /// `front` tiles (the gap a driver wants to keep).
    pub fn footprint_at(&self, total: f32, front: f32) -> (Aabb, (f32, f32)) {
        self.box_at(total, front, false)
    }

    /// The same, but swinging round a corner the body sweeps both axes: what
    /// the vehicle itself must keep clear when it plans its way through.
    pub fn swept_at(&self, total: f32, front: f32) -> (Aabb, (f32, f32)) {
        self.box_at(total, front, true)
    }

    fn box_at(&self, total: f32, front: f32, sweep: bool) -> (Aabb, (f32, f32)) {
        let (b, d, _, _) = self.box_from(total, front, sweep, 0, 0.0);
        (b, d)
    }

    /// `box_at` for a caller walking along the route (see `pose_ex_from`).
    pub(crate) fn box_from(&self, total: f32, front: f32, sweep: bool, k0: usize, acc0: f32) -> (Aabb, (f32, f32), usize, f32) {
        let (body, d, k, acc) = self.body_from(total, front, sweep, k0, acc0);
        (body.aabb(), d, k, acc)
    }

    /// B247 r4: the ground the body covers at route distance `total` (see
    /// [`Body`]); with `sweep`, swinging round a corner, the body's real
    /// corners there, not a square of its longer half.
    pub(crate) fn body_from(&self, total: f32, front: f32, sweep: bool, k0: usize, acc0: f32) -> (Body, (f32, f32), usize, f32) {
        let (p, d, turning, k, acc, h) = self.pose_hd_from(total, k0, acc0);
        let turning = turning && sweep;
        let hl = self.kind.length() * 0.5;
        let hw = self.kind.width() * 0.5;
        let along_x = d.0.abs() >= d.1.abs();
        let (cx, cy) = (p.0 + d.0 * front * 0.5, p.1 + d.1 * front * 0.5);
        let hl = hl + front * 0.5;
        let bar = if along_x { Aabb::around(cx, cy, hl, hw) } else { Aabb::around(cx, cy, hw, hl) };
        let body = if !turning {
            Body { bar, turn: None }
        } else if h == (0.0, 0.0) || !arc_on() {
            // Right round (a dead end), or the old rule (`B247_ARC=0`): the
            // body sweeps both axes, a square.
            let r = hl.max(hw);
            Body { bar: Aabb::around(cx, cy, r, r), turn: None }
        } else {
            // The body as it really points (its centre, heading and half
            // sizes), and the bar it is drawn and checked as: the sprite has
            // four facings, and it changes facing at the node.
            Body { bar, turn: Some(((cx, cy), h, hl, hw)) }
        };
        (body, d, k, acc)
    }

    /// Where it is now.
    pub fn footprint(&self) -> Aabb {
        self.footprint_at(self.travelled, 0.0).0
    }
}

/// What the checker found over a run.
#[derive(Default, Debug, Clone)]
pub struct OverlapReport {
    /// Frames looked at, and vehicle-frames (how much traffic was on show).
    pub frames: u32,
    pub vehicle_frames: u64,
    /// Frames with at least one overlap.
    pub bad_frames: u32,
    /// Overlapping pairs summed over frames, by kind.
    pub vehicle_vehicle: u32,
    pub vehicle_building: u32,
    pub vehicle_prop: u32,
    pub vehicle_person: u32,
    /// Vehicle-frames with the centre off every lane (grass, a plot, a verge) and
    /// not on a car place.
    pub vehicle_offroad: u32,
    /// A person who walked into a vehicle already standing (not counted in
    /// the total: the walker's route is the people's, the vehicle did nothing).
    pub person_into_vehicle: u32,
    /// A vehicle passing somebody who walks along the same street, or one whose
    /// patience at a crossing ran out (not counted in the total).
    pub person_passed: u32,
    /// Distinct vehicle pairs that ever overlapped.
    pub distinct_pairs: u32,
    /// How deep the deepest vehicle/vehicle overlap went, in tiles, and how
    /// many distinct pairs went deeper than 0.12 of a tile (about 5 px).
    pub deepest: f32,
    pub deep_pairs: u32,
    /// Vehicle/vehicle overlap frames by how the two were moving: the same way
    /// (one behind the other), opposite ways, or across each other.
    pub by_motion: [u32; 3],
    /// B94b flow: vehicle-frames in the rush-hour windows, how many of them
    /// were at a standstill (no wreck, no scene), the longest any vehicle has
    /// stood, and vehicles that stood over three minutes.
    pub rush_vehicle_frames: u64,
    pub rush_stopped: u64,
    pub max_held: f32,
    /// Vehicles of any kind that stood over three minutes (queued ones too).
    pub stood_3min_any: u32,
    stood_seen: std::collections::BTreeSet<[u64; 3]>,
    pub stuck_3min: u32,
    /// Standing vehicle-frames at rush hour by what held them (see `Jn::why`).
    pub rush_why: [u64; 7],
    /// And, of those held by a junction booking: none, cells, room, gate, leader.
    pub rush_deny: [u64; 5],
    stuck_seen: std::collections::BTreeSet<[u64; 3]>,
    pub stuck_notes: Vec<String>,
    deep_seen: std::collections::BTreeSet<[u64; 6]>,
    /// The first few, for the log.
    pub examples: Vec<String>,
    seen: std::collections::BTreeSet<[u64; 6]>,
}

impl OverlapReport {
    /// Count how the traffic is flowing at this instant.
    pub fn flow(&mut self, s: &Sim, rush: bool) {
        for v in &s.traffic.vehicles {
            if v.wreck || v.scene {
                continue;
            }
            if rush {
                self.rush_vehicle_frames += 1;
                if v.vel < 0.05 {
                    self.rush_stopped += 1;
                    self.rush_why[(v.jn.why as usize).min(6)] += 1;
                    if v.jn.why == 4 {
                        self.rush_deny[v.jn.deny as usize] += 1;
                    }
                }
            }
            self.max_held = self.max_held.max(v.held);
            if v.held > 180.0 && self.stood_seen.insert(ident(v)) {
                self.stood_3min_any += 1;
            }
            // A head of line held by a junction booking (not by a red light, a
            // barrier or the one in front) for three minutes is a deadlock.
            let head = v.jn.why == 4 && matches!(v.jn.deny, crate::junction::Deny::Cells | crate::junction::Deny::Room);
            if v.held > 180.0 && head && self.stuck_seen.insert(ident(v)) {
                self.stuck_3min += 1;
                let p = v.pose();
                self.stuck_notes.push(format!(
                    "stuck {:?} at ({:.1},{:.1}) dir {:?} why {} deny {:?} blocker {} held {:.0} slot {}",
                    v.kind, p.0 .0, p.0 .1, p.1, v.jn.why, v.jn.deny, v.jn.blocker as i32, v.held, v.slot.is_some()
                ));
            }
        }
    }

    pub fn stopped_share(&self) -> f32 {
        self.rush_stopped as f32 / self.rush_vehicle_frames.max(1) as f32
    }

    pub fn total(&self) -> u32 {
        self.vehicle_vehicle + self.vehicle_building + self.vehicle_prop + self.vehicle_person + self.vehicle_offroad
    }

    fn note(&mut self, s: String) {
        // A few of each kind (the first word after the kind tag).
        let same = self.examples.iter().filter(|e| e.split(' ').next() == s.split(' ').next()).count();
        if same < 4 {
            self.examples.push(s);
        }
    }

    pub fn summary(&self) -> String {
        format!(
            "{} frames, {} vehicle-frames: bad frames {}, vehicle/vehicle {} ({} distinct pairs, {} deeper than 5 px, deepest {:.2} tile; same way/opposite/across {:?}), building {}, tree/prop {}, off-road {}, person {} (+{} walked into a standing vehicle, {} passed along the road)",
            self.frames,
            self.vehicle_frames,
            self.bad_frames,
            self.vehicle_vehicle,
            self.distinct_pairs,
            self.deep_pairs,
            self.deepest,
            self.by_motion,
            self.vehicle_building,
            self.vehicle_prop,
            self.vehicle_offroad,
            self.vehicle_person,
            self.person_into_vehicle,
            self.person_passed
        )
    }
}

fn ident(v: &Vehicle) -> [u64; 3] {
    [
        v.started.to_bits(),
        ((v.from.0 as u32 as u64) << 32) | v.from.1 as u32 as u64,
        ((v.to.0 as u32 as u64) << 32) | v.to.1 as u32 as u64,
    ]
}

/// Lots a vehicle may drive onto (they are made of bays, pumps and aisles).
/// `CarParkDeck` is a multi-storey concrete building, so ground traffic enters
/// via its kerb mouth rather than driving across the plot at ground level.
pub(crate) fn drivable_lot(kind: LotKind) -> bool {
    matches!(
        kind,
        LotKind::CarPark
            | LotKind::GasStation
            | LotKind::ChargingHub
            | LotKind::DriveThrough
            | LotKind::CarWash
            | LotKind::Dealership
            | LotKind::Motel
    )
}

impl Sim {
    /// B94: add this instant to `rep`. Wrecks may touch each other (that is the
    /// crash); nothing else may touch anything.
    pub fn check_overlaps(&self, people: &[Figure], rep: &mut OverlapReport) {
        let vs = &self.traffic.vehicles;
        rep.frames += 1;
        rep.vehicle_frames += vs.len() as u64;
        let boxes: Vec<Aabb> = vs.iter().map(|v| v.footprint()).collect();
        let before = rep.total();
        // Vehicle against vehicle, through a one-tile hash.
        let mut cells: std::collections::HashMap<(i32, i32), Vec<usize>> = Default::default();
        for (i, b) in boxes.iter().enumerate() {
            let c = b.centre();
            cells.entry((c.0.floor() as i32, c.1.floor() as i32)).or_default().push(i);
        }
        for (&(cx, cy), list) in &cells {
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let Some(other) = cells.get(&(cx + dx, cy + dy)) else { continue };
                    for &i in list {
                        for &j in other {
                            if j <= i {
                                continue;
                            }
                            if vs[i].wreck && vs[j].wreck {
                                continue;
                            }
                            if boxes[i].overlaps(&boxes[j]) {
                                rep.vehicle_vehicle += 1;
                                let (bi, bj) = (&boxes[i], &boxes[j]);
                                let depth = (bi.x1.min(bj.x1) - bi.x0.max(bj.x0)).min(bi.y1.min(bj.y1) - bi.y0.max(bj.y0));
                                rep.deepest = rep.deepest.max(depth);
                                let (di, dj) = (vs[i].pose().1, vs[j].pose().1);
                                let dot = di.0 * dj.0 + di.1 * dj.1;
                                rep.by_motion[if dot > 0.5 { 0 } else if dot < -0.5 { 1 } else { 2 }] += 1;
                                let (a, b) = (ident(&vs[i]), ident(&vs[j]));
                                let key = if a < b {
                                    [a[0], a[1], a[2], b[0], b[1], b[2]]
                                } else {
                                    [b[0], b[1], b[2], a[0], a[1], a[2]]
                                };
                                if depth > 0.12 && rep.deep_seen.insert(key) {
                                    rep.deep_pairs += 1;
                                }
                                if rep.seen.insert(key) {
                                    rep.distinct_pairs += 1;
                                    rep.note(format!(
                                        "[vv] {:?} vs {:?} at ({:.2},{:.2}) vel {:.2}/{:.2} dirs {:?}/{:?} left {:.2}/{:.2} held {:.0}/{:.0} slot {}/{} age {:.1}/{:.1} trav {:.2}/{:.2} boxes {:?} {:?} jn pass {}/{} granted {}/{} booked {}/{} why {}/{} deny {:?}/{:?} ignore {:.1}/{:.1} scene {}/{}",
                                        vs[i].kind, vs[j].kind, boxes[i].x0, boxes[i].y0, vs[i].vel, vs[j].vel,
                                        vs[i].pose().1, vs[j].pose().1,
                                        crate::avoid::route_len(&vs[i]) - vs[i].travelled, crate::avoid::route_len(&vs[j]) - vs[j].travelled,
                                        vs[i].held, vs[j].held, vs[i].slot.is_some(), vs[j].slot.is_some(), self.motion_time() - vs[i].started, self.motion_time() - vs[j].started, vs[i].travelled, vs[j].travelled, boxes[i], boxes[j],
                                        vs[i].jn.pass.is_some(), vs[j].jn.pass.is_some(), vs[i].jn.granted, vs[j].jn.granted, vs[i].jn.booked, vs[j].jn.booked,
                                        vs[i].jn.why, vs[j].jn.why, vs[i].jn.deny, vs[j].jn.deny, vs[i].ignore, vs[j].ignore, vs[i].scene, vs[j].scene
                                    ));
                                }
                            }
                        }
                    }
                }
            }
        }
        // Against the ground: buildings, trees and props.
        for (v, b) in vs.iter().zip(&boxes) {
            self.ground_faults(v, b, rep);
        }
        // Against people.
        for f in people {
            // Somebody on foot (a bin, a stall or somebody sitting is not stepping
            // out in front of anything).
            if f.pose != crate::people::Pose::Walk {
                continue;
            }
            let p = Aabb::around(f.x, f.y, 0.07, 0.07);
            for (v, b) in vs.iter().zip(&boxes) {
                if b.overlaps(&p) {
                    if v.vel < 0.05 {
                        rep.person_into_vehicle += 1;
                        rep.note(format!(
                            "[pin] {:?} standing at {:?} box {:?} held {:.0} had a walker walk into it at ({:.2},{:.2}) dir {} lane {} crossing {}",
                            v.kind, v.pose().0, b, v.held, f.x, f.y, f.dir,
                            self.map.at(f.x.floor() as i32, f.y.floor() as i32).kind.is_lane(),
                            crate::sidewalks::is_crossing(&self.map, f.x.floor() as i32, f.y.floor() as i32)
                        ));
                        continue;
                    }
                    // Somebody walking along an unpaved street, or a driver whose
                    // patience ran out, creeps through: counted apart.
                    let along = (f.dir % 2 == 0) == (v.pose().1 .0.abs() >= v.pose().1 .1.abs());
                    if along || v.stopped {
                        rep.person_passed += 1;
                        continue;
                    }
                    rep.vehicle_person += 1;
                    rep.note(format!(
                        "[ppl] {:?} at {:?} box {:?} vel {:.2} dir {:?} trav {:.2} through a person at ({:.2},{:.2}) dir {}",
                        v.kind, v.pose().0, b, v.vel, v.pose().1, v.travelled, f.x, f.y, f.dir
                    ));
                }
            }
        }
        if rep.total() > before {
            rep.bad_frames += 1;
        }
    }

    /// Is this body in a building, a tree or off the road? Added to `rep`.
    pub(crate) fn ground_faults(&self, v: &Vehicle, b: &Aabb, rep: &mut OverlapReport) {
            // A body may graze the edge of the next tile on a turn (a lorry's
            // corner): only an intrusion of more than SKIN counts.
            const SKIN: f32 = 0.08;
            let (x0, x1) = ((b.x0 + SKIN).floor() as i32, (b.x1 - SKIN).floor() as i32);
            let (y0, y1) = ((b.y0 + SKIN).floor() as i32, (b.y1 - SKIN).floor() as i32);
            let mut bld = false;
            let mut prop = false;
            let mut why = String::new();
            for ty in y0..=y1 {
                for tx in x0..=x1 {
                    if !self.map.in_bounds(tx, ty) {
                        continue;
                    }
                    let t = self.map.at(tx, ty);
                    if matches!(
                        t.prop,
                        map::Prop::Tree { .. } | map::Prop::Bush(_) | map::Prop::Boulder(_) | map::Prop::Log(_)
                    ) {
                        prop = true;
                        why = format!("{:?} on {:?} tile {tx},{ty} (lane {})", t.prop, t.kind, t.kind.is_lane());
                    }
                    if !t.kind.is_lane()
                        && self.lots.iter().any(|l| {
                            l.covers(tx, ty)
                                && !drivable_lot(l.kind)
                                && !(l.kind == crate::LotKind::House && self.driveway_covers_tile(l, tx, ty))
                        })
                    {
                        bld = true;
                        if let Some(l) = self.lots.iter().find(|l| l.covers(tx, ty)) {
                            why = format!("{:?} tile {:?} slot {} at {tx},{ty} route {}", l.kind, t.kind, v.slot.is_some(), v.route.len());
                        }
                    }
                }
            }
            let (cx, cy) = b.centre();
            let (ctx, cty) = (cx.floor() as i32, cy.floor() as i32);
            if self.map.in_bounds(ctx, cty)
                && !self.map.at(ctx, cty).kind.is_lane()
                && self.map.at(ctx, cty).kind != map::Kind::Sidewalk
                && !self.lots.iter().any(|l| {
                    l.covers(ctx, cty)
                        && (drivable_lot(l.kind)
                            || (l.kind == crate::LotKind::House && self.driveway_covers_point(l, cx, cy)))
                })
            {
                rep.vehicle_offroad += 1;
                rep.note(format!("[off] {:?} off the road at ({cx:.1},{cy:.1}) on {:?}", v.kind, self.map.at(ctx, cty).kind));
            }
            if bld {
                rep.vehicle_building += 1;
                rep.note(format!("[bld] {:?} in a building at ({:.1},{:.1}) {why}", v.kind, b.x0, b.y0));
            }
            if prop {
                rep.vehicle_prop += 1;
                rep.note(format!("[prop] {:?} in a tree/prop at ({:.1},{:.1}) {why}", v.kind, b.x0, b.y0));
            }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Pace;

    fn town(seed: u64, days: f64) -> Sim {
        let vp = map::world_for_viewport(2347, 480);
        let mut s = Sim::with_focus_in(
            seed,
            Pace::Month,
            vp.w,
            vp.h,
            (vp.w as f32 * 0.5, vp.h as f32 * 0.5),
            Some(map::Biome::Temperate),
        );
        s.run_to(days * 86400.0);
        s
    }

    /// Run a busy city through rush hours and the evening and count overlaps.
    pub(crate) fn measure(seed: u64, days: u32, rep: &mut OverlapReport) -> (u32, u32, u32) {
        let mut s = town(seed, 22.0);
        let mut buf: Vec<Figure> = Vec::new();
        for day in 22..22 + days {
            for hour in [8.0, 12.5, 17.5, 22.5] {
                s.run_to(day as f64 * 86400.0 + hour * 3600.0);
                // Settle, then watch.
                for _ in 0..300 {
                    crate::jn_tests::tick(&mut s);
                }
                for step in 0..900 {
                    crate::jn_tests::tick(&mut s);
                    if step % 2 == 0 {
                        s.people_view_into(&mut buf);
                        s.check_overlaps(&buf, rep);
                        rep.flow(&s, hour == 8.0 || hour == 17.5);
                    }
                }
            }
        }
        println!(
            "  seed {seed}: rerouted {}, rings found {}, ring-forced {}, sent away {}, mid-map spawns {}, despawns {}, portals {}",
            s.traffic.rerouted, s.traffic.rings, s.traffic.forced, s.traffic.sent_away, s.traffic.mid_spawn, s.traffic.mid_despawn, s.traffic.portals.len()
        );
        (s.traffic.encounters, s.traffic.crashed, s.traffic.cleared_jams)
    }

    #[test]
    #[ignore]
    fn route_shapes() {
        let mut s = town(7, 22.0);
        s.set_clock_hour(8.0);
        for _ in 0..600 {
            crate::jn_tests::tick(&mut s);
        }
        let (mut diag, mut nonlane, mut jump, mut n, mut slot_n) = (0, 0, 0, 0, 0);
        for v in &s.traffic.vehicles {
            n += 1;
            if v.slot.is_some() { slot_n += 1; }
            let mut d = false; let mut nl = false; let mut j = false;
            for w in v.route.windows(2) {
                let (dx, dy) = ((w[1].0 - w[0].0).abs(), (w[1].1 - w[0].1).abs());
                if dx > 0 && dy > 0 { d = true; }
                if dx + dy > 1 { j = true; }
            }
            for t in &v.route { if !s.map.at(t.0, t.1).kind.is_lane() { nl = true; } }
            if nl && n < 12 {
                let bad: Vec<_> = v.route.iter().enumerate().filter(|(_, t)| !s.map.at(t.0, t.1).kind.is_lane()).map(|(i, t)| (i, *t, s.map.at(t.0, t.1).kind)).take(4).collect();
                println!("route len {} slot {} first {:?} last {:?} bad {:?}", v.route.len(), v.slot.is_some(), v.route[0], v.route.last(), bad);
            }
            diag += d as i32; nonlane += nl as i32; jump += j as i32;
        }
        println!("vehicles {n} with slot {slot_n}: diagonal {diag}, non-lane nodes {nonlane}, multi-tile hops {jump}");
    }

    /// Find the step at which pairs first touch, and say what each was doing the
    /// step before.
    #[test]
    #[ignore]
    fn first_touch() {
        let mut s = town(7, 22.0);
        let mut shown = 0;
        for hour in [8.0, 17.5] {
            s.run_to(22.0 * 86400.0 + hour * 3600.0);
            for step in 0..1500 {
                let before: Vec<Vehicle> = s.traffic.vehicles.clone();
                crate::jn_tests::tick(&mut s);
                let _ = step;
                let after = &s.traffic.vehicles;
                // Match by identity.
                for a in after.iter() {
                    for b in after.iter() {
                        if std::ptr::eq(a, b) || a.started.to_bits() > b.started.to_bits() { continue; }
                        if a.wreck && b.wreck { continue; }
                        let (da, db) = (a.pose().1, b.pose().1);
                        if da.0 * db.0 + da.1 * db.1 <= 0.5 { continue; }
                        let (ba, bb) = (a.footprint(), b.footprint());
                        let (dx, dy) = (ba.x1.min(bb.x1) - ba.x0.max(bb.x0), ba.y1.min(bb.y1) - ba.y0.max(bb.y0));
                        if dx.min(dy) <= 0.03 { continue; }
                        let key = |v: &Vehicle| (v.started.to_bits(), v.from, v.to);
                        let pa = before.iter().find(|v| key(v) == key(a));
                        let pb = before.iter().find(|v| key(v) == key(b));
                        let (Some(pa), Some(pb)) = (pa, pb) else { continue };
                        let (qa, qb) = (pa.footprint(), pb.footprint());
                        let (ex, ey) = (qa.x1.min(qb.x1) - qa.x0.max(qb.x0), qa.y1.min(qb.y1) - qa.y0.max(qb.y0));
                        if ex.min(ey) > 0.03 { continue; } // already overlapping before
                        if shown < 8 {
                            shown += 1;
                            println!("TOUCH depth {:.2}: A {:?} vel {:.2}->{:.2} dir {:?} box {:?} | B {:?} vel {:.2}->{:.2} dir {:?} box {:?}\n   A before box {:?} B before {:?} light? {}",
                                dx.min(dy), a.kind, pa.vel, a.vel, a.pose().1, ba, b.kind, pb.vel, b.vel, b.pose().1, bb, qa, qb,
                                s.streetworks.lights.contains(&a.tile()) || s.streetworks.lights.contains(&b.tile()));
                        }
                    }
                }
            }
        }
    }

    /// Dump the neighbourhood of the first vehicle that has stood a long time.
    #[test]
    #[ignore]
    fn first_jam() {
        let mut s = town(7, 22.0);
        for hour in [8.0, 17.5] {
            s.run_to(22.0 * 86400.0 + hour * 3600.0);
            for _ in 0..3000 {
                crate::jn_tests::tick(&mut s);
                if let Some(c) = s.traffic.vehicles.iter().position(|v| v.held > 45.0 && !v.wreck && !v.scene) {
                    let plan = s.avoid_plan();
                    let cp = s.traffic.vehicles[c].pose().0;
                    // Follow who is waiting for whom.
                    let mut at = c;
                    let mut seen = vec![at];
                    println!("CHAIN from #{c}:");
                    loop {
                        let v = &s.traffic.vehicles[at];
                        let p = v.pose();
                        println!("  #{at} {:?} at ({:.2},{:.2}) dir {:?} vel {:.2} held {:.0} hit {:?} by {} cap {:.2} jn {}", v.kind, p.0 .0, p.0 .1, p.1, v.vel, v.held, plan[at].hit, plan[at].by as i32, plan[at].cap, s.lane_count(v.tile_at(v.travelled)) > 2);
                        let by = plan[at].by as usize;
                        if plan[at].hit != crate::avoid::Hit::Vehicle || by >= s.traffic.vehicles.len() {
                            break;
                        }
                        if seen.contains(&by) {
                            println!("  -> cycle back to #{by}");
                            break;
                        }
                        seen.push(by);
                        at = by;
                    }
                    for (i, v) in s.traffic.vehicles.iter().enumerate() {
                        let p = v.pose().0;
                        if (p.0 - cp.0).abs() < 2.5 && (p.1 - cp.1).abs() < 2.5 {
                            println!("#{i} {:?} at ({:.2},{:.2}) dir {:?} vel {:.2} held {:.0} cap {:.2} hit {:?} deny {:?} blocker {} box {:?} turning {}", v.kind, p.0, p.1, v.pose().1, v.vel, v.held, plan[i].cap, plan[i].hit, v.jn.deny, v.jn.blocker, v.footprint(), v.pose_ex(v.travelled).2);
                        }
                    }
                    let mut fig: Vec<Figure> = Vec::new();
                    s.people_view_into(&mut fig);
                    for f in fig.iter().filter(|f| (f.x - cp.0).abs() < 3.0 && (f.y - cp.1).abs() < 3.0) {
                        println!("FIG ({:.2},{:.2}) {:?} dir {} lane {}", f.x, f.y, f.pose, f.dir, s.map.at(f.x.floor() as i32, f.y.floor() as i32).kind.is_lane());
                    }
                    s.time += 5.0;
                    s.people_view_into(&mut fig);
                    for f in fig.iter().filter(|f| (f.x - cp.0).abs() < 3.0 && (f.y - cp.1).abs() < 3.0) {
                        println!("FIG+5s ({:.2},{:.2}) {:?}", f.x, f.y, f.pose);
                    }
                    return;
                }
            }
        }
        println!("no jam");
    }

    /// A same-way pair that overlaps a lot: what is each doing?
    #[test]
    #[ignore]
    fn same_way_overlap() {
        let mut s = town(7, 22.0);
        s.run_to(22.0 * 86400.0 + 8.0 * 3600.0);
        for step in 0..4000 {
            s.time += 0.1;
            s.traffic_step(0.1);
            if step < 600 { continue; }
            let n = s.traffic.vehicles.len();
            for i in 0..n {
                for j in 0..n {
                    if i == j { continue; }
                    let (a, b) = (&s.traffic.vehicles[i], &s.traffic.vehicles[j]);
                    let (da, db) = (a.pose().1, b.pose().1);
                    if da.0 * db.0 + da.1 * db.1 <= 0.5 { continue; }
                    let (ba, bb) = (a.footprint(), b.footprint());
                    let (dx, dy) = (ba.x1.min(bb.x1) - ba.x0.max(bb.x0), ba.y1.min(bb.y1) - ba.y0.max(bb.y0));
                    if dx.min(dy) < 0.15 { continue; }
                    let (a, b) = (a.clone(), b.clone());
                    let plan = s.avoid_plan();
                    let (ba, bb) = (a.footprint(), b.footprint());
                    let ahead = (bb.centre().0 - ba.centre().0) * da.0 + (bb.centre().1 - ba.centre().1) * da.1;
                    println!("step {step}: #{i} {:?} vs #{j} {:?} depth {:.2}; B is {:.2} ahead of A (dir {:?})", a.kind, b.kind, dx.min(dy), ahead, da);
                    for (k, v) in [(i, &a), (j, &b)] {
                        println!("   #{k} vel {:.2} travelled {:.2} held {:.0} ignore {} wreck {} scene {} slot {} cap {:.2} hit {:?} by {} route {} tail {:?}", v.vel, v.travelled, v.held, v.ignore, v.wreck, v.scene, v.slot.is_some(), plan[k].cap, plan[k].hit, plan[k].by as i32, v.route.len(), &v.route[v.route.len().saturating_sub(3)..]);
                    }
                    return;
                }
            }
        }
        println!("none");
    }

    #[test]
    #[ignore]
    fn overlap_baseline() {
        let mut rep = OverlapReport::default();
        let seeds: Vec<u64> = std::env::var("SEEDS").ok().map(|v| v.split(',').filter_map(|x| x.parse().ok()).collect()).unwrap_or(vec![7, 11, 3]);
        for seed in seeds {
            let (enc, crashed, jams) = measure(seed, 2, &mut rep);
            println!("seed {seed}: encounters {enc}, crashes {crashed}, jams cleared {jams}");
        }
        println!("B94 overlap report: {}", rep.summary());
        println!("rush standing by cause [none, vehicle in front, wreck, person, junction, light, barrier]: {:?}", rep.rush_why);
        println!("junction holds [none, cells, room, gate, leader]: {:?}", rep.rush_deny);
        println!("flow: rush stopped {:.1} % of {} vehicle-frames, longest stand {:.0} s, junction head held > 3 min {}, any vehicle standing > 3 min {}", rep.stopped_share() * 100.0, rep.rush_vehicle_frames, rep.max_held, rep.stuck_3min, rep.stood_3min_any);
        for e in rep.stuck_notes.iter().take(40) {
            println!("  {e}");
        }
        for e in &rep.examples {
            println!("  {e}");
        }
    }
}
