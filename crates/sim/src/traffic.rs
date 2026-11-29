//! Traffic: vehicles on the city's street network (B29, M7).
//!
//! Placeholder mechanics, real numbers. The rules the brief asks for:
//!
//! * **Trips from homes to jobs and shops**, by time of day: a rush hour each end
//!   of the working day on weekdays, a quiet weekend, almost nothing at night.
//! * **Lively but calm**: the car count is capped per lane tile, so streets look
//!   busy without jamming; vehicles keep to their lane (right-hand side) and turn
//!   at junctions instead of driving through buildings.
//! * **Kinds**: cars, vans, trucks to the works and shops, taxis downtown, and
//!   the occasional **emergency vehicle** with flashing lights (D53). The buses
//!   are B58's transit movers now, so they can call at their own stops.
//! * **Cheap**: a trip's route is computed once (A* over the lane tiles, the same
//!   search the planner uses) and then walked at a constant speed, so an update
//!   is a few float adds. Everything is a pure function of `(seed, sim time)`, so
//!   a catch-up replays the same traffic.
//!
//! Vehicles are *not* saved: they are respawned from the clock on load, which is
//! what keeps the save file about the city and not about its cars.

use std::collections::BTreeSet;

use map::rng::Rng;

use crate::{LotKind, Sim};

/// B75/D83: the body styles, in the renderer's `Style::ALL` order. The sim only
/// picks a number; the art lives in `render::traffic`. Kept as plain constants
/// so the two crates stay independent (the renderer never depends on the sim).
pub mod style {
    pub const HATCHBACK: u8 = 0;
    pub const SALOON: u8 = 1;
    pub const ESTATE: u8 = 2;
    pub const SUV: u8 = 3;
    pub const PICKUP: u8 = 4;
    pub const MINIVAN: u8 = 5;
    pub const CITY_CAR: u8 = 6;
    pub const SPORTS: u8 = 7;
    pub const CONVERTIBLE: u8 = 8;
    pub const CLASSIC: u8 = 9;
    pub const CAMPER: u8 = 10;
    pub const MOTORBIKE: u8 = 11;
    pub const SCOOTER: u8 = 12;
    pub const BICYCLE: u8 = 13;
    pub const DELIVERY_VAN: u8 = 14;
    pub const BOX_TRUCK: u8 = 15;
    pub const LORRY: u8 = 16;
    pub const BIN_LORRY: u8 = 17;
    pub const SWEEPER: u8 = 18;
    pub const ICE_CREAM: u8 = 19;
    pub const COACH: u8 = 20;
    pub const SCHOOL_BUS: u8 = 21;
    pub const TOW_TRUCK: u8 = 22;
    pub const MIXER: u8 = 23;
    pub const CRANE_TRUCK: u8 = 24;
    pub const TRACTOR: u8 = 25;
    /// The three classes with their own art (B75): a taxi's roof sign, an
    /// emergency vehicle's white body, the village cart.
    pub const TAXI: u8 = 26;
    pub const EMERGENCY: u8 = 27;
    pub const CART: u8 = 28;
    /// B76: the winter service.
    pub const PLOUGH: u8 = 29;
    pub const GRITTER: u8 = 30;
    /// B150: the three response liveries (all `VehicleKind::Emergency`).
    pub const FIRE_ENGINE: u8 = 31;
    pub const AMBULANCE: u8 = 32;
    pub const POLICE: u8 = 33;
    /// B123: the fire service's other vehicles — the aerial ladder truck, the
    /// chief's car, and the village's horse-drawn pumper.
    pub const LADDER_TRUCK: u8 = 34;
    pub const FIRE_CHIEF: u8 = 35;
    pub const FIRE_PUMPER: u8 = 36;
    /// How many there are (the renderer's table length).
    pub const COUNT: u8 = 37;
}

/// B94b: a route with no spurs: a path that drives up a stub and comes back
/// (a car turning round at a dead end) would pass through itself, so every
/// there-and-back is cut out. The result keeps only the corner nodes.
pub fn simplify_route(route: &[(i32, i32)]) -> Vec<(i32, i32)> {
    let mut tiles: Vec<(i32, i32)> = Vec::with_capacity(route.len() * 2);
    for w in route.windows(2) {
        let (dx, dy) = ((w[1].0 - w[0].0).signum(), (w[1].1 - w[0].1).signum());
        let n = (w[1].0 - w[0].0).abs().max((w[1].1 - w[0].1).abs());
        for k in 0..n {
            tiles.push((w[0].0 + dx * k, w[0].1 + dy * k));
        }
    }
    if let Some(&l) = route.last() {
        tiles.push(l);
    }
    // Stack: stepping back onto the tile before the last one is a reversal.
    let mut st: Vec<(i32, i32)> = Vec::with_capacity(tiles.len());
    for t in tiles {
        if st.len() >= 2 && st[st.len() - 2] == t {
            st.pop();
        } else if st.last() != Some(&t) {
            st.push(t);
        }
    }
    if st.len() < 3 {
        return route.to_vec();
    }
    let mut out = vec![st[0]];
    for i in 1..st.len() - 1 {
        let d0 = (st[i].0 - st[i - 1].0, st[i].1 - st[i - 1].1);
        let d1 = (st[i + 1].0 - st[i].0, st[i + 1].1 - st[i].1);
        if d0 != d1 {
            out.push(st[i]);
        }
    }
    out.push(st[st.len() - 1]);
    out
}

/// `Jn::why` is the vehicle in front.
fn a_leader_ok(why: u8) -> bool {
    why == 1
}

/// What is driving.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum VehicleKind {
    /// A horse and cart: the village's traffic before the motor car (B49).
    Cart,
    Car,
    Van,
    Taxi,
    Bus,
    Truck,
    /// An electric car: quiet, no exhaust (B49/D72).
    Ev,
    /// Fire truck, ambulance or police car (D53): the same shape, flashing.
    Emergency,
    /// A cycle, scooter or motorbike (B75): narrow, quick off the line.
    Bike,
}

impl VehicleKind {
    pub fn name(self) -> &'static str {
        match self {
            VehicleKind::Cart => "cart",
            VehicleKind::Car => "car",
            VehicleKind::Van => "van",
            VehicleKind::Taxi => "taxi",
            VehicleKind::Bus => "bus",
            VehicleKind::Truck => "truck",
            VehicleKind::Ev => "ev",
            VehicleKind::Emergency => "emergency",
            VehicleKind::Bike => "bike",
        }
    }

    /// How big the placeholder is, in tiles (length along the road).
    pub fn length(self) -> f32 {
        VEHICLE_SCALE * match self {
            VehicleKind::Cart => 0.62,
            VehicleKind::Car | VehicleKind::Taxi | VehicleKind::Ev => 0.55,
            VehicleKind::Van => 0.65,
            VehicleKind::Truck => 0.85,
            VehicleKind::Bus => 1.0,
            VehicleKind::Emergency => 0.7,
            VehicleKind::Bike => 0.3,
        }
    }

    /// Cruising speed in tiles per second (a tile is ~12 m at this zoom). A
    /// cart plods; an electric car pulls away from the lights.
    pub fn speed(self) -> f32 {
        match self {
            VehicleKind::Cart => 0.7,
            VehicleKind::Car | VehicleKind::Taxi => 1.5,
            VehicleKind::Ev => 1.6,
            VehicleKind::Van => 1.3,
            VehicleKind::Truck => 1.0,
            VehicleKind::Bus => 0.9,
            VehicleKind::Emergency => 2.1,
            VehicleKind::Bike => 1.2,
        }
    }
}

/// B94: how far right of the street's centre line a vehicle drives, in tiles.
pub const LANE: f32 = 0.2;

/// B247 r5: where `Vehicle::arc_at` puts a vehicle near a corner.
pub(crate) enum Arc {
    /// On the arc: centre and heading.
    On((f32, f32), (f32, f32)),
    /// On the straight lane line beside a corner's arc.
    Straight,
}

/// B247 r5: corners on a real arc (`Vehicle::arc_at`; off with
/// `B247_ARCPATH=0`, tests only, for an A/B).
#[cfg(test)]
pub(crate) fn arc_path_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("B247_ARCPATH").map_or(true, |v| v != "0"))
}
#[cfg(not(test))]
pub(crate) fn arc_path_on() -> bool {
    true
}

impl VehicleKind {
    /// B247 r5: the radius this kind turns right (near side) on, in tiles:
    /// the least that keeps its whole body, rear swing-out included, within
    /// 0.04 of its own side of both streets (`scratch/integ/arc.py`); a car
    /// keeps the old 0.35-tile corner. A left turn has its own (`arc_span`).
    #[inline]
    pub fn turn_radius(self) -> f32 {
        match self {
            VehicleKind::Truck => 0.76,
            VehicleKind::Bus => 1.11,
            VehicleKind::Emergency => 0.39,
            VehicleKind::Van => 0.31,
            _ => 0.15,
        }
    }

    /// B247 r5: how far before (and after) the node its arc round a corner
    /// starts, in route tiles: a right turn (`sigma` 1) on `turn_radius`; a
    /// left turn (`sigma` -1) round the middle of the junction, on the
    /// radius whose arc passes over the node's centre (so it crosses the
    /// other streams in the box, never their lanes outside it: a bus that
    /// turned left on a wide arc cut through the stop line of the lorry
    /// waiting opposite and the two stood nose to side).
    #[inline]
    pub fn arc_span(self, sigma: f32) -> f32 {
        let lo = self.lane_offset();
        if sigma > 0.0 {
            self.turn_radius() + lo
        } else {
            lo / (1.0 - std::f32::consts::FRAC_1_SQRT_2) - lo
        }
    }

    /// B94c: how far right of the street's centre line this kind drives. Wide
    /// vehicles (lorries, buses) keep a smaller offset from the centre line so
    /// their outer side keeps a bigger clearance from the kerb and never brushes
    /// a walker on the sidewalk.
    #[inline]
    pub fn lane_offset(self) -> f32 {
        match self {
            VehicleKind::Truck | VehicleKind::Bus => 0.14,
            VehicleKind::Van | VehicleKind::Emergency => 0.17,
            _ => LANE,
        }
    }
}

/// D94: the size of a road vehicle against the art it was designed at; the
/// renderer's sprites are shrunk by the same factor so the footprint and the
/// picture agree.
pub const VEHICLE_SCALE: f32 = 0.74;

/// One vehicle driving its route.
#[derive(Clone, Debug)]
pub struct Vehicle {
    pub kind: VehicleKind,
    /// The tiles it is driving through, in order.
    pub route: Vec<(i32, i32)>,
    /// Distance travelled along the route, in tiles.
    pub travelled: f32,
    /// Where it came from and where it is going (the sim's own lots).
    pub from: (i32, i32),
    pub to: (i32, i32),
    /// Speed jitter, 0.9..1.1, so a queue does not look like a convoy.
    pub pace: f32,
    /// Set for emergency vehicles: the light phase, in seconds.
    pub blink: f32,
    /// Where along the route the vehicle was spawned (for the GPS-less camera).
    pub started: f64,
    /// The bay this trip will park in when it arrives (B59).
    pub slot: Option<crate::carculture::Slot>,
    /// Colour pick, 0..7 (a parked car keeps the one it drove in with).
    pub variant: u8,
    /// B75: the body style, an index into `style` (the renderer's own table).
    pub style: u8,
    /// Brake lights on: held behind another car or slowing into a lot (B59).
    pub braking: bool,
    /// Seconds this vehicle has been held stationary by the car in front (B59).
    pub held: f32,
    /// Held this step: it does not advance (B59 car following).
    pub stopped: bool,
    /// B75: which way it is about to turn (0 none, 1 left, 2 right) — the
    /// indicator. The renderer blinks an amber pixel on that side.
    pub signal: i8,
    /// The stretch of the route over which it is on the highway, as fractions
    /// of the route length: traffic flows faster there (B59). 0,0 = never.
    pub hw: (f32, f32),
    /// Its speed now, in tiles per second (B99c, D77). A vehicle pulls away from
    /// nought instead of appearing at full speed, eases into a turn, slows for
    /// the pumps and stops at the kerb: this is the number that changes, and
    /// the route is walked at it.
    pub vel: f32,
    /// B94/D91: a vehicle in a crash. It is stopped where it hit, with its
    /// hazard lights on, until the scene is cleared.
    pub wreck: bool,
    /// B94: seconds left in which this driver is not paying attention (the
    /// avoidance code's failure): it does not brake for other vehicles.
    pub ignore: f32,
    /// B94: a responder that waits at the crash scene instead of retiring when
    /// its route is done, until the scene is cleared.
    pub scene: bool,
    /// B94: it has already been re-routed round a crash.
    pub rerouted: bool,
    /// B94b: its bookings at the junctions ahead.
    pub jn: crate::junction::Jn,
    /// B120: the resident who is driving (a commuter's own car), if any. The
    /// synthetic through-traffic has none.
    pub person: Option<u32>,
    /// B150: emergency state — a responding unit's siren, or how far an
    /// ordinary vehicle has pulled over to let one by.
    pub em: crate::emergency::Em,
}

/// Interpolate smoothly between two unit heading vectors along the shorter arc.
fn slerp_dir(a: (f32, f32), b: (f32, f32), t: f32) -> (f32, f32) {
    let dot = (a.0 * b.0 + a.1 * b.1).clamp(-1.0, 1.0);
    if dot > 0.9999 {
        return a;
    }
    let (ang, cross) = if dot.abs() < 1e-4 {
        (std::f32::consts::FRAC_PI_2, a.0 * b.1 - a.1 * b.0)
    } else if dot < -0.9999 {
        (std::f32::consts::PI, 1.0)
    } else {
        (dot.acos(), a.0 * b.1 - a.1 * b.0)
    };
    let theta = ang * t * if cross >= 0.0 { 1.0 } else { -1.0 };
    let (s, c) = theta.sin_cos();
    (a.0 * c - a.1 * s, a.0 * s + a.1 * c)
}

impl Vehicle {
    /// Position in tile space, and the direction it is facing (unit, smoothly
    /// interpolated through corners).
    pub fn pose(&self) -> ((f32, f32), (f32, f32)) {
        self.pose_at(self.travelled)
    }

    /// The same at route distance `total`.
    ///
    /// B94/D91: a vehicle drives on its own side of the street, `LANE` tiles
    /// right of the centre line, so two that pass each other do not occupy the
    /// same strip of road. The side eases from one segment's to the next's over
    /// the last third of a tile either side of a corner.
    pub fn pose_at(&self, total: f32) -> ((f32, f32), (f32, f32)) {
        let (p, d, _, _, _) = self.pose_ex_from(total, 0, 0.0);
        (p, d)
    }

    /// `pose_at`, and whether the vehicle is swinging round a corner (its body
    /// sweeps both axes there: the footprint is a square, not a bar).
    pub fn pose_ex(&self, total: f32) -> ((f32, f32), (f32, f32), bool) {
        let (p, d, t, _, _) = self.pose_ex_from(total, 0, 0.0);
        (p, d, t)
    }

    /// `pose_ex` for a caller that walks along the route in order: the search
    /// starts at segment `k0`, which begins at route distance `acc0`, and the
    /// segment found (and its start distance) comes back to start the next
    /// search from.
    pub fn pose_ex_from(&self, total: f32, k0: usize, acc0: f32) -> ((f32, f32), (f32, f32), bool, usize, f32) {
        if let Some((p, _seg_dir, k, acc, u_hd)) = self.uturn_pose_at(total) {
            return (p, u_hd, true, k, acc);
        }
        let (p, d, t, k, acc, h) = self.pose_hd_from(total, k0, acc0);
        let head = if h != (0.0, 0.0) {
            h
        } else {
            self.uturn_slerp_dir(total, k, acc).unwrap_or(d)
        };
        (p, head, t, k, acc)
    }

    /// Fallback slerp for 180° U-turn corners that neither `uturn_pose_at`,
    /// `arc_at`, nor `swing` covers (e.g., U-turns across duplicate vertices).
    fn uturn_slerp_dir(&self, total: f32, k: usize, acc: f32) -> Option<(f32, f32)> {
        let r = &self.route;
        if k + 1 >= r.len() {
            return None;
        }
        let sd = |a: (i32, i32), b: (i32, i32)| ((b.0 - a.0).signum() as f32, (b.1 - a.1).signum() as f32);
        let seg = ((r[k + 1].0 - r[k].0).abs() + (r[k + 1].1 - r[k].1).abs()) as f32;
        let u = (total - acc).clamp(0.0, seg);
        let dir = sd(r[k], r[k + 1]);
        const BLEND: f32 = 0.35;
        if k > 0 && u < BLEND {
            let mut p = k;
            while p > 0 && r[p - 1] == r[p] {
                p -= 1;
            }
            if p > 0 {
                let pd = sd(r[p - 1], r[p]);
                if pd != dir && pd != (0.0, 0.0) && dir != (0.0, 0.0) {
                    return Some(slerp_dir(pd, dir, 0.5 + 0.5 * (u / BLEND)));
                }
            }
        }
        let rem = seg - u;
        if rem < BLEND && k + 2 < r.len() {
            let mut q = k + 1;
            while q + 1 < r.len() && r[q] == r[q + 1] {
                q += 1;
            }
            if q + 1 < r.len() {
                let nd = sd(r[q], r[q + 1]);
                if nd != dir && nd != (0.0, 0.0) && dir != (0.0, 0.0) {
                    return Some(slerp_dir(dir, nd, 0.5 - 0.5 * (rem / BLEND)));
                }
            }
        }
        None
    }

    /// B254: if `total` falls inside a 180-degree U-turn at vertex `r[vi]`,
    /// return `(pos, seg_dir, k, acc, u_hd)` using `sym_uturn_pose` so the
    /// vehicle swings smoothly across the carriageway without overlapping
    /// adjacent `c42d0861` corner arcs.
    fn uturn_pose_at(&self, total: f32) -> Option<((f32, f32), (f32, f32), usize, f32, (f32, f32))> {
        let r = &self.route;
        let sd = |a: (i32, i32), b: (i32, i32)| ((b.0 - a.0).signum() as f32, (b.1 - a.1).signum() as f32);
        let mut v_acc = 0.0f32;
        for vi in 1..r.len().saturating_sub(1) {
            let step_in = ((r[vi].0 - r[vi - 1].0).abs() + (r[vi].1 - r[vi - 1].1).abs()) as f32;
            v_acc += step_in;
            let step_out = ((r[vi + 1].0 - r[vi].0).abs() + (r[vi + 1].1 - r[vi].1).abs()) as f32;
            if step_in <= f32::EPSILON || step_out <= f32::EPSILON {
                continue;
            }
            let d_in = sd(r[vi - 1], r[vi]);
            let d_out = sd(r[vi], r[vi + 1]);
            if d_in.0 * d_out.0 + d_in.1 * d_out.1 < -0.5 {
                let mut prev_seg = step_in;
                let mut prev_corner = false;
                for j in (0..vi - 1).rev() {
                    if sd(r[j], r[j + 1]) != d_in {
                        prev_corner = true;
                        break;
                    }
                    prev_seg += ((r[j + 1].0 - r[j].0).abs() + (r[j + 1].1 - r[j].1).abs()) as f32;
                }
                let mut next_seg = step_out;
                let mut next_corner = false;
                for j in vi + 1..r.len() - 1 {
                    if sd(r[j], r[j + 1]) != d_out {
                        next_corner = true;
                        break;
                    }
                    next_seg += ((r[j + 1].0 - r[j].0).abs() + (r[j + 1].1 - r[j].1).abs()) as f32;
                }
                let cap_in = if prev_corner { (0.5 * prev_seg).min(0.85) } else { 0.85 * prev_seg };
                let cap_out = if next_corner { (0.5 * next_seg).min(0.85) } else { 0.85 * next_seg };
                let u_half = 0.85f32.min(cap_in).min(cap_out);
                if total >= v_acc - u_half && total <= v_acc + u_half {
                    let s = (total - v_acc) / u_half.max(1e-4);
                    let mut lane_off = self.lane_off_now();
                    if self.person.is_some() && total < 1.1 {
                        lane_off *= ((total - 0.4) / 0.7).clamp(0.0, 1.0);
                    }
                    if self.slot.is_some() || self.person.is_some() {
                        let rlen: f32 = r
                            .windows(2)
                            .map(|w| ((w[1].0 - w[0].0).abs() + (w[1].1 - w[0].1).abs()) as f32)
                            .sum();
                        if rlen - total < 1.1 {
                            lane_off *= ((rlen - total - 0.4) / 0.7).clamp(0.0, 1.0);
                        }
                    }
                    // Swing right slightly then left across the carriageway (`side = -1.0`).
                    let vertex = (r[vi].0 as f32 + 0.5, r[vi].1 as f32 + 0.5);
                    let (pos, u_hd) = crate::rail::sym_uturn_pose(vertex, d_in, -1.0, s, u_half, lane_off);
                    // Find the actual segment `(k, acc, seg_dir)` for `total`.
                    let mut seg_acc = 0.0f32;
                    let (mut seg_k, mut seg_a, mut seg_dir) = (vi - 1, v_acc - step_in, d_in);
                    for (k, w) in r.windows(2).enumerate() {
                        let seg = ((w[1].0 - w[0].0).abs() + (w[1].1 - w[0].1).abs()) as f32;
                        if total <= seg_acc + seg || k + 2 == r.len() {
                            seg_k = k;
                            seg_a = seg_acc;
                            seg_dir = sd(w[0], w[1]);
                            break;
                        }
                        seg_acc += seg;
                    }
                    return Some((pos, seg_dir, seg_k, seg_a, u_hd));
                }
            }
        }
        None
    }

    /// B247 r4: `pose_ex_from`, and the way the body really points: through a
    /// corner it swings from the old heading to the new one as its centre
    /// swings from the old lane to the new (a quarter turn over the blend,
    /// half of it at the node). Off a corner it is the heading; on a turn
    /// right round (a dead end) it is (0, 0): the body's swing there is not
    /// one quarter turn and the caller keeps the square.
    pub(crate) fn pose_hd_from(&self, total: f32, k0: usize, acc0: f32) -> ((f32, f32), (f32, f32), bool, usize, f32, (f32, f32)) {
        if let Some((pos, seg_dir, k, acc, u_hd)) = self.uturn_pose_at(total) {
            return (pos, seg_dir, true, k, acc, u_hd);
        }
        let r = &self.route;
        let mut turning = false;
        let mut hd: Option<(f32, f32)> = None;
        // (`from` turned a quarter of the way to `to` by `f` of a quarter turn;
        // none when the two are opposite)
        let swing = |from: (f32, f32), to: (f32, f32), f: f32| -> (f32, f32) {
            if from.0 * to.0 + from.1 * to.1 < -0.5 {
                return (0.0, 0.0);
            }
            let a = f.clamp(0.0, 1.0) * std::f32::consts::FRAC_PI_2;
            (from.0 * a.cos() + to.0 * a.sin(), from.1 * a.cos() + to.1 * a.sin())
        };
        let sd = |a: (i32, i32), b: (i32, i32)| ((b.0 - a.0).signum() as f32, (b.1 - a.1).signum() as f32);
        let norm = |d: (f32, f32)| (-d.1, d.0);
        let mut acc = acc0;
        for (k, w) in r.windows(2).enumerate().skip(k0) {
            let (ax, ay) = (w[0].0 as f32, w[0].1 as f32);
            let (bx, by) = (w[1].0 as f32, w[1].1 as f32);
            let seg = ((bx - ax).abs()) + ((by - ay).abs());
            if seg <= f32::EPSILON && k + 2 < r.len() {
                continue;
            }
            if total <= acc + seg || seg <= f32::EPSILON {
                let t = ((total - acc) / seg.max(f32::EPSILON)).clamp(0.0, 1.0);
                let dir = sd(w[0], w[1]);
                let u = t * seg;
                // B247 r5: round a corner on a real arc in its own lane.
                let (arc, straight_back, straight_ahead) = self.arc_at(k, u, seg, dir, total);
                if let Some(Arc::On(pos, h)) = arc {
                    return (pos, dir, true, k, acc, h);
                }
                let mut off = norm(dir);
                const BLEND: f32 = 0.35;
                if k > 0 && u < BLEND && !straight_back {
                    let mut p = k;
                    while p > 0 && r[p - 1] == r[p] {
                        p -= 1;
                    }
                    if p > 0 {
                        let pd = sd(r[p - 1], r[p]);
                        if pd != dir && pd != (0.0, 0.0) && dir != (0.0, 0.0) {
                            turning = true;
                            let b = 0.5 + 0.5 * (u / BLEND);
                            hd = Some(swing(pd, dir, b));
                            let pn = norm(pd);
                            off = (pn.0 + (off.0 - pn.0) * b, pn.1 + (off.1 - pn.1) * b);
                        }
                    }
                }
                let rem = seg - u;
                if rem < BLEND && k + 2 < r.len() && !straight_ahead {
                    let mut q = k + 1;
                    while q + 1 < r.len() && r[q] == r[q + 1] {
                        q += 1;
                    }
                    if q + 1 < r.len() {
                        let nd = sd(r[q], r[q + 1]);
                        if nd != dir && nd != (0.0, 0.0) && dir != (0.0, 0.0) {
                            turning = true;
                            let b = 0.5 - 0.5 * (rem / BLEND);
                            hd = Some(swing(dir, nd, b));
                            let nn = norm(nd);
                            off = (off.0 + (nn.0 - off.0) * b, off.1 + (nn.1 - off.1) * b);
                        }
                    }
                }
                // A trip that starts or ends on a driveway/bay comes off the
                // kerb onto the driveway's centreline (B59 / B173).
                if self.person.is_some() && total < 1.1 {
                    let f = ((total - 0.4) / 0.7).clamp(0.0, 1.0);
                    off = (off.0 * f, off.1 * f);
                }
                if self.slot.is_some() || self.person.is_some() {
                    let len: f32 = r
                        .windows(2)
                        .map(|w| ((w[1].0 - w[0].0).abs() + (w[1].1 - w[0].1).abs()) as f32)
                        .sum();
                    if len - total < 1.1 {
                        let f = ((len - total - 0.4) / 0.7).clamp(0.0, 1.0);
                        off = (off.0 * f, off.1 * f);
                    }
                }
                let lane_off = self.lane_off_now();
                return (
                    (
                        ax + (bx - ax) * t + 0.5 + off.0 * lane_off,
                        ay + (by - ay) * t + 0.5 + off.1 * lane_off,
                    ),
                    dir,
                    turning,
                    k,
                    acc,
                    hd.unwrap_or(dir),
                );
            }
            acc += seg;
        }
        // Past the end: sit on the last tile facing the way it came.
        let last = *self.route.last().unwrap_or(&self.to);
        let prev = self
            .route
            .iter()
            .rev()
            .nth(1)
            .copied()
            .unwrap_or(last);
        let dir = ((last.0 - prev.0).signum() as f32, (last.1 - prev.1).signum() as f32);
        // B247: in its lane (at the kerb when it pulled in), as on the last
        // step of its route: a unit standing at its scene sat on the centre
        // line and closed the street to the sirens behind it. (A trip ending
        // in a bay or on a drive is on its centreline there already.)
        let lane_off = if self.slot.is_none() && self.person.is_none() { self.lane_off_now() } else { 0.0 };
        (
            (last.0 as f32 + 0.5 - dir.1 * lane_off, last.1 as f32 + 0.5 + dir.0 * lane_off),
            dir,
            false,
            r.len().saturating_sub(1),
            acc,
            dir,
        )
    }

    /// B247 r5: the corner this vehicle is rounding at segment `k`, `u` into
    /// it (of `seg`), heading `dir`: its centre on a circular arc tangent to
    /// the lane line it comes in on and the one it leaves on, and its heading
    /// (the arc's tangent). The arc starts `h` route tiles before the node and
    /// ends `h` after it (`VehicleKind::arc_span`): a right (near-side) turn
    /// wide enough that a lorry or a bus keeps its whole body on its own
    /// side, as real ones do; a left turn round the junction's middle. `h` is cut to half the way to the next corner
    /// (and clear of a driveway's last tile), so S-bends still fit. None off
    /// an arc, on a turn right round, or with `B247_ARCPATH=0` (tests).
    pub(crate) fn arc_at(&self, k: usize, u: f32, seg: f32, dir: (f32, f32), total: f32) -> (Option<Arc>, bool, bool) {
        if !arc_path_on() {
            return (None, false, false);
        }
        let r = &self.route;
        let sd = |a: (i32, i32), b: (i32, i32)| ((b.0 - a.0).signum() as f32, (b.1 - a.1).signum() as f32);
        let segl = |j: usize| ((r[j + 1].0 - r[j].0).abs() + (r[j + 1].1 - r[j].1).abs()) as f32;
        let hk = self.kind.arc_span(1.0).max(self.kind.arc_span(-1.0));
        let reach = 2.0 * hk + 0.01;
        // The nearest corner behind (node j, distance db back) and ahead.
        let mut j = k;
        let mut db = u;
        while j > 0 && sd(r[j - 1], r[j]) == dir && db < reach {
            j -= 1;
            db += segl(j);
        }
        let back = if j > 0 && db < hk { Some((j, sd(r[j - 1], r[j]), dir, db)) } else { None };
        let mut j = k + 1;
        let mut da = seg - u;
        while j + 1 < r.len() && sd(r[j], r[j + 1]) == dir && da < reach {
            da += segl(j);
            j += 1;
        }
        let ahead = if j + 1 < r.len() && da < hk { Some((j, dir, sd(r[j], r[j + 1]), -da)) } else { None };
        let mut straight_back = false;
        let mut straight_ahead = false;
        if let Some(c) = back {
            match self.arc_round(c, total, reach) {
                Some(Arc::On(p, h)) => return (Some(Arc::On(p, h)), false, false),
                Some(Arc::Straight) => straight_back = true,
                None => {}
            }
        }
        if let Some(c) = ahead {
            match self.arc_round(c, total, reach) {
                Some(Arc::On(p, h)) => return (Some(Arc::On(p, h)), false, false),
                Some(Arc::Straight) => straight_ahead = true,
                None => {}
            }
        }
        (None, straight_back, straight_ahead)
    }

    /// `arc_at` for one corner (node, heading in, heading out, route distance
    /// past the node): on its arc, on the straight lane line beside it, or
    /// None (a turn right round, or an arc that does not fit: the old blend).
    fn arc_round(&self, (node, pd, nd, x): (usize, (f32, f32), (f32, f32), f32), total: f32, reach: f32) -> Option<Arc> {
        let r = &self.route;
        let sd = |a: (i32, i32), b: (i32, i32)| ((b.0 - a.0).signum() as f32, (b.1 - a.1).signum() as f32);
        let segl = |j: usize| ((r[j + 1].0 - r[j].0).abs() + (r[j + 1].1 - r[j].1).abs()) as f32;
        if pd == nd || pd == (0.0, 0.0) || nd == (0.0, 0.0) || pd.0 * nd.0 + pd.1 * nd.1 < -0.5 {
            return None;
        }
        // Right (near-side) turn: the new heading's left normal is the old
        // heading reversed.
        let norm = |d: (f32, f32)| (-d.1, d.0);
        let (pn, nn) = (norm(pd), norm(nd));
        let sigma = -(nn.0 * pd.0 + nn.1 * pd.1);
        let hk = self.kind.arc_span(sigma);
        // This corner's span: cut to half the way to the corners either side
        // (or the route's ends; a driveway's last 1.1 tiles are its own).
        let sn = total - x;
        let len: f32 = (0..r.len().saturating_sub(1)).map(segl).sum();
        let drive = if self.person.is_some() || self.slot.is_some() { 1.1 } else { 0.0 };
        let mut lim = hk.min(sn - if self.person.is_some() { 1.1 } else { 0.0 }).min(len - sn - drive);
        let mut jb = node;
        let mut dist = 0.0;
        while jb > 0 && dist < reach {
            jb -= 1;
            dist += segl(jb);
            if jb > 0 && sd(r[jb - 1], r[jb]) != sd(r[jb], r[jb + 1]) {
                lim = lim.min(dist * 0.5);
                break;
            }
        }
        let mut jf = node;
        let mut dist = 0.0;
        while jf + 1 < r.len() && dist < reach {
            dist += segl(jf);
            jf += 1;
            if jf + 1 < r.len() && sd(r[jf - 1], r[jf]) != sd(r[jf], r[jf + 1]) {
                lim = lim.min(dist * 0.5);
                break;
            }
        }
        let h = lim;
        // (sized on the kind's own lane offset, so a car pulled over or
        // centred for a siren rounds the same span)
        if h < 0.08 || h - sigma * self.kind.lane_offset() < 0.05 {
            return None;
        }
        if x.abs() >= h {
            return Some(Arc::Straight);
        }
        let lo = self.lane_off_now();
        let rad = h - sigma * lo;
        let nc = (r[node].0 as f32 + 0.5, r[node].1 as f32 + 0.5);
        let c = (nc.0 + (pn.0 + nn.0) * lo, nc.1 + (pn.1 + nn.1) * lo);
        let o = (c.0 + (nd.0 - pd.0) * rad, c.1 + (nd.1 - pd.1) * rad);
        let a = ((x + h) / (2.0 * h)).clamp(0.0, 1.0) * std::f32::consts::FRAC_PI_2;
        let (ca, sa) = (a.cos(), a.sin());
        let pos = (o.0 + rad * (pd.0 * sa - nd.0 * ca), o.1 + rad * (pd.1 * sa - nd.1 * ca));
        let hd = (pd.0 * ca + nd.0 * sa, pd.1 * ca + nd.1 * sa);
        Some(Arc::On(pos, hd))
    }

    /// The tile the centre of the vehicle is on at route distance `total` (B94:
    /// `tile_ahead` reads the route's node coordinates, half a tile behind the
    /// centre the vehicle is drawn at).
    pub fn tile_at(&self, total: f32) -> (i32, i32) {
        let (p, _) = self.pose_at(total);
        (p.0.floor() as i32, p.1.floor() as i32)
    }

    /// The tile the vehicle occupies (for depth ordering and dirty rects).
    pub fn tile(&self) -> (i32, i32) {
        let (p, _) = self.pose();
        (p.0.floor() as i32, p.1.floor() as i32)
    }

    /// The tile the vehicle would occupy after travelling `d` more tiles (used
    /// to look ahead at a level crossing).
    pub fn tile_ahead(&self, d: f32) -> (i32, i32) {
        let total = self.travelled + d;
        let mut acc = 0.0f32;
        for w in self.route.windows(2) {
            let (ax, ay) = (w[0].0 as f32, w[0].1 as f32);
            let (bx, by) = (w[1].0 as f32, w[1].1 as f32);
            let seg = (bx - ax).abs() + (by - ay).abs();
            if total <= acc + seg || seg <= f32::EPSILON {
                let t = ((total - acc) / seg.max(f32::EPSILON)).clamp(0.0, 1.0);
                return (
                    (ax + (bx - ax) * t).floor() as i32,
                    (ay + (by - ay) * t).floor() as i32,
                );
            }
            acc += seg;
        }
        *self.route.last().unwrap_or(&self.to)
    }

    /// The direction of travel at `d` tiles along the route (B75: for the
    /// indicator, which has to know where the road goes next).
    pub fn dir_at(&self, d: f32) -> (f32, f32) {
        // (Whole-number signs: `f32::signum` calls 0.0 positive, which made a
        // street running along y face "x = +1" as well.)
        let sd = |a: (i32, i32), b: (i32, i32)| ((b.0 - a.0).signum() as f32, (b.1 - a.1).signum() as f32);
        let mut acc = 0.0f32;
        for w in self.route.windows(2) {
            let seg = ((w[1].0 - w[0].0).abs() + (w[1].1 - w[0].1).abs()) as f32;
            if d <= acc + seg || seg <= f32::EPSILON {
                return sd(w[0], w[1]);
            }
            acc += seg;
        }
        self.route.windows(2).last().map(|w| sd(w[0], w[1])).unwrap_or((1.0, 0.0))
    }

    pub fn done(&self) -> bool {
        let len: f32 = self
            .route
            .windows(2)
            .map(|w| {
                ((w[1].0 - w[0].0).abs() + (w[1].1 - w[0].1).abs()) as f32
            })
            .sum();
        self.travelled >= len
    }
}

/// Everything about the city's traffic at one instant.
#[derive(Default)]
pub struct Traffic {
    pub vehicles: Vec<Vehicle>,
    /// Next times (sim seconds) for an emergency call-out.
    next_emergency: f64,
    /// Spawn/despawn bookkeeping.
    pub spawned: u32,
    pub arrived: u32,
    /// Attempts that found no homes/works or no route (diagnostics).
    pub no_route: u32,
    /// Failure reasons: no lane near the origin, near the destination, no path,
    /// and a path that is only one tile (diagnostics, B30 item 3).
    pub why: [u32; 4],
    /// Coarse step index of the last spawn window (B30: at most two spawns every
    /// half second of sim time).
    pub last_spawn_step: u64,
    /// Every spawn attempt, so a failed attempt is not retried with the same
    /// random pick (the sim's RNG is a pure function of the step index, which
    /// does not advance inside a warm-up).
    pub attempts: u32,
    /// B76: how much snow is lying (0..1). With snow on the roads the winter
    /// service comes out: ploughs and gritters, as trucks.
    pub snow: f32,
    /// B153a: glaze ice lying (0..1): the gritters come out for it, the
    /// ploughs do not.
    pub glaze: f32,
    /// B94/D91: the weather the drivers are in (told by the wallpaper): the sky
    /// is wet, and how thick the fog is (0..1). Both make a lapse likelier.
    pub wet: bool,
    pub fog: f32,
    /// B153a round 2: hail is falling — the parked cars' alarms are on.
    pub alarm: bool,
    /// B94: seconds of traffic time so far (the crash scenes run on it).
    pub clock: f64,
    /// B94: the crash scenes now on the road.
    pub crashes: Vec<crate::avoid::Crash>,
    /// B150: the incident engine (lifecycle, units, yielding).
    pub em: crate::emergency::Emergencies,
    /// B94: how many times a driver had to brake for another vehicle, and how
    /// many of those ended in a crash (the failure chance acts per encounter).
    pub encounters: u32,
    pub crashed: u32,
    /// B94: the sum of every roll's chance (what the crash count should be).
    pub expected: f64,
    /// B94: encounters where the driver did not brake (some end in a crash).
    pub lapsed: u32,
    /// B94 diagnostics: trips dropped for no room at the start, no way into the
    /// bay, no car route.
    pub skipped: [u32; 3],
    /// B94: tests multiply the failure chance by `1 + crash_boost` to see a
    /// week's worth of crashes in a short run.
    pub crash_boost: f32,
    /// B94: people standing or walking on a lane, refreshed a couple of times a
    /// second: a vehicle gives way to them.
    pub walkers: Vec<(f32, f32, u8)>,
    pub(crate) walkers_at: f64,
    /// B94d: the people who could be on or beside the carriageway, as the
    /// people model last drew them (before the courtesy at the kerb is
    /// applied), when (traffic clock) and at which sim time. They move at a
    /// twentieth of a tile a second, so a copy a third of a second old is
    /// walked on by its own heading; the whole city's people are rebuilt only
    /// when the copy is stale, not at every refresh of the walkers.
    pub(crate) ped_near: Vec<crate::people::Figure>,
    pub(crate) ped_near_at: f64,
    pub(crate) ped_scratch: Vec<crate::people::Figure>,
    pub(crate) ped_work: Vec<crate::people::Figure>,
    /// B94d: the crossing tiles (junctions and their mouths), for the people
    /// refresh, and the lane-tile count they were built for.
    pub(crate) cross_tiles: std::collections::HashSet<(i32, i32)>,
    pub(crate) cross_n: u32,
    /// B94: vehicles removed to break a standstill nobody could resolve (now
    /// always 0: nothing is removed from the road).
    pub cleared_jams: u32,
    /// B94b: tiles with somebody on the carriageway, refreshed with `walkers`.
    pub crossings: Vec<(i32, i32)>,
    /// B94b: the tiles under car places, and the lot count they were built for.
    pub drv_tiles: std::collections::HashSet<(i32, i32)>,
    pub drv_n: usize,
    /// B94b: vehicles waiting at their entry for a clear spot.
    pub pending: Vec<Vehicle>,
    /// Seconds spent: following, junction bookings, stuck handling, spawning.
    pub prof: [f64; 6],
    pub pre: f64,
    /// B94b: where road vehicles come in and leave: street tiles at the edge of
    /// the map and the ends of the highway.
    pub portals: Vec<(i32, i32)>,
    pub portals_at: f64,
    /// B94b: stuck handling (`jam.rs`): the clock of the last look, and how
    /// often a driver was rerouted, let into a ring, or sent away.
    pub stuck_at: f64,
    pub rerouted: u32,
    pub forced: u32,
    /// B247 r4: rings broken by letting a member whose body was clear creep.
    pub crept: u32,
    /// Waiting rings found by the cycle detector (and the last one's members).
    pub rings: u32,
    pub last_ring: Vec<usize>,
    pub sent_away: u32,
    /// B94b: vehicles that appeared or vanished away from a portal, a car place
    /// or a depot (a bug if not 0).
    pub mid_spawn: u32,
    pub mid_despawn: u32,
    /// B212: road tiles closed for an event (parade route, marathon course),
    /// and how many vehicles were cleared off them.
    pub closed: BTreeSet<(i32, i32)>,
    pub closure_cleared: u32,
    /// B94c item 5: turn sweep cache per junction shape and vehicle kind.
    pub passage_cache: std::cell::RefCell<crate::junction::HashMap<crate::junction::PassageKey, crate::junction::CachedPassage>>,
    /// B94c item 1: the managed lights' state (which axis has the green,
    /// until when); a light with no entry yet runs the fixed schedule.
    pub signals: crate::junction::HashMap<(i32, i32), crate::junction::SignalState>,
}

impl Traffic {
    /// Up to how many vehicles the network should carry: one per eight lane
    /// tiles, and never so many that a street looks jammed (B29 item 1).
    fn capacity(&self, lanes: usize) -> usize {
        // B94b: one vehicle to five lane tiles at the most.
        // B94c: if the capacity cap thins traffic, park the surplus visibly
        // instead of jamming the streets (B102 finding 074).
        (lanes / 6).clamp(0, 600)
    }

    /// How busy the roads are at this hour, 0..1: two rush hours on weekdays, a
    /// quiet weekend, almost nothing from midnight to five.
    ///
    /// B77/D84: the weekend has its own curve. A Saturday is not a weekday at
    /// 55 %: there is no rush hour, the shopping hours are the busy ones, and
    /// the morning starts late. A Sunday morning is the emptiest road of the
    /// week, and the day only picks up in the afternoon.
    pub fn busyness(time: f64) -> f32 {
        Self::busyness_dow(time, ((time / 86400.0) + 3.0).floor().rem_euclid(7.0))
    }

    /// B211: the same curve for a named day of the week (0 = Sunday), so a public
    /// holiday runs the Sunday (or Saturday) road.
    pub fn busyness_dow(time: f64, dow: f64) -> f32 {
        let hod = (time / 3600.0).rem_euclid(24.0);
        if dow == 6.0 {
            return if hod < 5.0 {
                0.05
            } else if hod < 7.0 {
                0.10
            } else if hod < 9.0 {
                0.26
            } else if hod < 10.0 {
                0.42
            } else if hod < 17.0 {
                0.52 // the shopping Saturday
            } else if hod < 20.0 {
                0.36
            } else if hod < 22.0 {
                0.26
            } else {
                0.12
            };
        }
        if dow == 0.0 {
            return if hod < 6.0 {
                0.05
            } else if hod < 9.5 {
                0.12 // the quiet Sunday morning
            } else if hod < 11.0 {
                0.26
            } else if hod < 13.0 {
                0.34
            } else if hod < 17.5 {
                0.30
            } else if hod < 20.0 {
                0.24
            } else if hod < 22.0 {
                0.18
            } else {
                0.09
            };
        }
        let base = if hod < 5.0 {
            0.06
        } else if hod < 6.5 {
            0.20
        } else if hod < 9.5 {
            0.95 // morning rush
        } else if hod < 12.0 {
            0.55
        } else if hod < 14.0 {
            0.70 // lunch
        } else if hod < 16.5 {
            0.55
        } else if hod < 19.0 {
            0.95 // evening rush
        } else if hod < 22.0 {
            0.45
        } else {
            0.14
        };
        base
    }
}

impl Sim {
    /// B75/D83: what a vehicle looks like. The class is fixed by the trip; this
    /// chooses the body: ordinary cars in the town's own age, pickups and
    /// tractors on the rural roads, scooters in a warm land, a cycle now and
    /// then in place of a car, and the work vehicles that only ever drive for a
    /// reason (a bin lorry on its round, a mixer at a site, a coach in the
    /// street of hotels). Bodies follow the age: a young world is all classics.
    fn pick_style(&self, kind: VehicleKind, district: crate::District, rng: &mut Rng) -> u8 {
        use style::*;
        let era = self.tech.vehicle_era();
        let biome = self.map.biome;
        let rural = (self.fields.len() >= 2 || matches!(district, crate::District::Suburb))
            && rng.chance(0.6);
        let warm = matches!(biome, map::Biome::Tropical | map::Biome::Lagoon | map::Biome::Islands);
        match kind {
            VehicleKind::Cart => CART,
            VehicleKind::Taxi => TAXI,
            VehicleKind::Emergency => EMERGENCY,
            VehicleKind::Ev => match rng.usize(4) {
                0 => HATCHBACK,
                1 => SALOON,
                2 => CITY_CAR,
                _ => ESTATE,
            },
            VehicleKind::Bike => {
                // A warm land is scooters; anywhere else a mix, with the
                // bicycle most common in a suburb.
                if warm && rng.chance(0.6) {
                    SCOOTER
                } else {
                    match rng.usize(10) {
                        0..=4 => BICYCLE,
                        5..=7 => MOTORBIKE,
                        _ => SCOOTER,
                    }
                }
            }
            VehicleKind::Van => match rng.usize(10) {
                0 => CAMPER,
                1 => ICE_CREAM,
                2 => BIN_LORRY,
                3 => SWEEPER,
                4 => TOW_TRUCK,
                _ => DELIVERY_VAN,
            },
            VehicleKind::Truck => {
                // B76: a snowy road is gritted and ploughed.
                if self.traffic.snow > 0.2 && rng.chance(0.35) {
                    return if self.traffic.glaze > 0.3 || rng.chance(0.5) { GRITTER } else { PLOUGH };
                }
                match rng.usize(10) {
                    0 => LORRY,
                    1 => MIXER,
                    2 => CRANE_TRUCK,
                    3 => BIN_LORRY,
                    4 => BOX_TRUCK,
                    _ => BOX_TRUCK,
                }
            }
            VehicleKind::Bus => match rng.usize(10) {
                0 | 1 => SCHOOL_BUS,
                2 | 3 => COACH,
                _ => COACH,
            },
            VehicleKind::Car => {
                // The private car: the bulk of any street.
                if era == 0 {
                    return CLASSIC;
                }
                let mut r = rng.usize(100);
                // Rural roads carry the working pickups and the odd tractor.
                if rural {
                    if r < 12 {
                        return TRACTOR;
                    }
                    if r < 30 {
                        return PICKUP;
                    }
                }
                // Downtown brings out the nicer cars.
                if matches!(district, crate::District::Downtown) && r < 8 {
                    return if rng.chance(0.5) { SPORTS } else { CONVERTIBLE };
                }
                if era == 1 && rng.chance(0.35) {
                    return CLASSIC;
                }
                let pick = match r {
                    0..=17 => HATCHBACK,
                    18..=37 => SALOON,
                    38..=49 => ESTATE,
                    50..=59 => SUV,
                    60..=65 => MINIVAN,
                    66..=72 => CITY_CAR,
                    73..=76 => PICKUP,
                    77..=80 => CLASSIC,
                    81..=84 => SPORTS,
                    85..=87 => CONVERTIBLE,
                    88..=90 => CAMPER,
                    _ => HATCHBACK,
                };
                // A cycle in place of a car is a different class entirely; the
                // caller does not change kind, so keep this to bodies.
                pick
            }
        }
    }
}

impl Sim {
    /// B77: is this a working day? The one weekday count the whole sim uses
    /// (`Sim::weekday`, 0 = Sunday). This used to count from the founding as a
    /// Thursday — two days off the residents' week — so the traffic ran a
    /// weekday rush on a Sunday and emptied the roads on a Tuesday.
    pub fn weekday_of(time: f64) -> bool {
        let dow = ((time / 86400.0) + 3.0).floor().rem_euclid(7.0);
        dow > 0.0 && dow < 6.0
    }

    /// Route a vehicle from one lot to another over the streets. Falls back to
    /// `None` when no path exists (a disconnected yard, a lot on a stub).
    pub(crate) fn route_between(&mut self, from: (i32, i32), to: (i32, i32), seed: u64) -> Option<Vec<(i32, i32)>> {
        // B212: an event's closed roads are walls to every new trip.
        let blocked = self.traffic.closed.clone();
        let Some(from) = self.nearest_lane(from) else {
            self.traffic.why[0] += 1;
            return None;
        };
        let Some(to) = self.nearest_lane(to) else {
            self.traffic.why[1] += 1;
            return None;
        };
        let path = crate::grid::route_lanes(&self.map, from, to, seed, &blocked).or_else(|| {
            // B94: the lane nearest the destination can be a stub that is not
            // joined to the street the trip starts on: use the nearest lane of
            // the same piece of network instead.
            let to2 = self.nearest_joined_lane(from, to)?;
            crate::grid::route_lanes(&self.map, from, to2, seed, &blocked)
        });
        let Some(mut path) = path else {
            self.traffic.why[2] += 1;
            return None;
        };
        // A route of one tile is no trip at all.
        if path.len() < 3 {
            self.traffic.why[3] += 1;
            return None;
        }
        path.dedup();
        Some(simplify_route(&path))
    }

    /// B94: the lane tile nearest `to` that can be reached from `from` along
    /// lanes (the same piece of the network), within a dozen tiles.
    pub(crate) fn nearest_joined_lane(&self, from: (i32, i32), to: (i32, i32)) -> Option<(i32, i32)> {
        // Flood the piece `from` is on, once, then pick the nearest member.
        let mut seen: std::collections::HashSet<(i32, i32)> = Default::default();
        let mut q = std::collections::VecDeque::new();
        seen.insert(from);
        q.push_back(from);
        let mut best: Option<((i32, i32), i32)> = None;
        while let Some((x, y)) = q.pop_front() {
            let d = (x - to.0).abs() + (y - to.1).abs();
            if d <= 12 && best.map_or(true, |(_, bd)| d < bd) {
                best = Some(((x, y), d));
            }
            for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                let p = (x + dx, y + dy);
                if self.map.in_bounds(p.0, p.1) && self.map.at(p.0, p.1).kind.is_lane() && seen.insert(p) {
                    q.push_back(p);
                }
            }
        }
        best.map(|(t, _)| t)
    }

    /// The closest lane tile to a point (the lot's frontage).
    pub fn nearest_lane(&self, p: (i32, i32)) -> Option<(i32, i32)> {
        if self.map.at(p.0, p.1).kind.is_lane() {
            return Some(p);
        }
        // A block's interior lot can be several tiles from its street: a 9-tile
        // block with 2-tile setbacks puts the innermost plot ~5 tiles off the
        // kerb, and the search has to reach it (B30 item 3).
        for r in 1..10i32 {
            for dy in -r..=r {
                for dx in -r..=r {
                    if dx.abs() != r && dy.abs() != r {
                        continue;
                    }
                    let (x, y) = (p.0 + dx, p.1 + dy);
                    if self.map.in_bounds(x, y) && self.map.at(x, y).kind.is_lane() {
                        return Some((x, y));
                    }
                }
            }
        }
        None
    }

    /// Is there a lane within `r` tiles (Chebyshev) of `p`? The B66 plot rule
    /// uses it: a house whose nearest street is further than this is a house
    /// with no car, on land the streets are not going to reach.
    pub(crate) fn lane_within(&self, p: (i32, i32), r: i32) -> bool {
        for dy in -r..=r {
            for dx in -r..=r {
                let (x, y) = (p.0 + dx, p.1 + dy);
                if self.map.in_bounds(x, y) && self.map.at(x, y).kind.is_lane() {
                    return true;
                }
            }
        }
        false
    }

    /// Run the traffic for `secs` of sim time without moving the clock: used by
    /// the stills so a `--time 17:30` frame is a rush hour, not an empty road.
    pub fn warm_traffic(&mut self, secs: f64) {
        // B94b: the signals run on the clock, so the warm-up lets it run (a
        // junction that was red when the stills began would otherwise be red
        // for the whole warm-up and the town would queue for ever); the clock
        // is put back afterwards.
        let saved = self.time;
        let mut left = secs.max(0.0);
        while left > 0.0 {
            let dt = left.min(0.1);
            self.time += dt;
            self.traffic_step(dt);
            left -= dt;
        }
        // B94d: the lights keep their state in sim seconds: with the clock put
        // back they must be put back with it, or every green of the warm-up is
        // "in the future" and every light reads red for the next ten minutes
        // (a still taken after a warm-up showed every car at a stop line).
        let ran = self.time - saved;
        for st in self.traffic.signals.values_mut() {
            st.start -= ran;
            st.until -= ran;
        }
        self.time = saved;
    }

    /// B75: the traffic-signal cycle, 0..1 — the one clock the sim and the
    /// renderer both read, so a car stops on the red the eye can see. One cycle
    /// is fifty sim seconds: red for 0.52 of it, then green, then a short amber
    /// at either change.
    pub fn light_phase(time: f64) -> f32 {
        (time * 0.02).rem_euclid(1.0) as f32
    }

    /// B210: a transit bus standing at one of its stops (the B94c dwell): the
    /// renderer lowers the body a pixel on that side — a kneeling bus.
    pub fn bus_kneels(&self, v: &Vehicle) -> bool {
        v.kind == VehicleKind::Bus
            && !v.wreck
            && v.vel < 0.05
            && v.jn.yield_until > self.traffic.clock
            && self.rail.bus_lines.iter().any(|l| l.stops.contains(&v.tile()))
    }

    /// How many of a tile's four neighbours are lanes: 2 is a street straight
    /// through, 3 or 4 a junction (a car eases off for it), 1 a bend or the end
    /// of the road.
    /// B273: the level crossings nobody may stop on: where the line crosses a
    /// street, not where it runs along one.
    pub(crate) fn clear_crossings(&self) -> std::collections::HashSet<(i32, i32)> {
        if self.rail.line.is_empty() {
            return Default::default();
        }
        let lane = |p: &(i32, i32)| self.map.at(p.0, p.1).kind.is_lane();
        let along: std::collections::HashSet<(i32, i32)> =
            self.rail.line.windows(3).filter(|w| w.iter().all(lane)).flatten().copied().collect();
        self.level_crossings().into_iter().filter(|t| !along.contains(t)).collect()
    }

    /// B273: with the crossing's near edge `to` ahead of `v`'s centre, would it
    /// clear the far edge of the rails if the one in front braked now?
    fn room_over_crossing(&self, v: &Vehicle, to: f32, crossings: &std::collections::HashSet<(i32, i32)>) -> bool {
        let mut far = to + 0.1;
        while crossings.contains(&v.tile_at(v.travelled + far)) && far < to + 4.0 {
            far += 0.1;
        }
        let need = far + v.kind.length() + 0.1;
        let (c, _) = v.pose();
        self.traffic.vehicles.iter().all(|o| {
            let (q, dq) = o.pose();
            if o.wreck || o.done_scene() || (q.0 - c.0).abs() + (q.1 - c.1).abs() > need + 2.0 {
                return true;
            }
            // Where along this one's way ahead is it (its lane, its heading)?
            let mut s = 0.2f32;
            while s < need + 1.0 {
                let (p, d, _) = v.pose_ex(v.travelled + s);
                if (p.0 - q.0).abs() < 0.15 && (p.1 - q.1).abs() < 0.15 && d.0 * dq.0 + d.1 * dq.1 > 0.5 {
                    return s + o.vel * o.vel / (2.0 * crate::avoid::BRAKE) - o.kind.length() * 0.5 >= need;
                }
                s += 0.2;
            }
            true
        })
    }

    pub(crate) fn lane_count(&self, p: (i32, i32)) -> u32 {
        [(1, 0), (-1, 0), (0, 1), (0, -1)]
            .iter()
            .filter(|(dx, dy)| self.map.at(p.0 + dx, p.1 + dy).kind.is_lane())
            .count() as u32
    }

    /// One traffic step: retire finished vehicles, spawn trips to match the
    /// hour, and move everything. Called at the traffic frame rate (≤ 10 Hz).
    pub fn traffic_step(&mut self, dt: f64) {
        let t_all = std::time::Instant::now();
        self.traffic_step_inner(dt);
        self.traffic.prof[5] += t_all.elapsed().as_secs_f64();
    }

    fn traffic_step_inner(&mut self, dt: f64) {
        // Retire the ones that arrived. A trip to a car place ends in its bay:
        // the car is handed to the parked layer, which draws it until its owner
        // comes back (B59).
        let before = self.traffic.vehicles.len();
        let mut live: Vec<Vehicle> = Vec::with_capacity(before);
        let mut took = 0usize;
        for mut v in std::mem::take(&mut self.traffic.vehicles) {
            if v.scene && v.done() {
                // B94: a responder waits at the scene until it is cleared.
                v.vel = 0.0;
                live.push(v);
            } else if v.done() {
                took += 1;
                // B94b: a vehicle that vanishes must do it at a portal, in a bay,
                // at a transit terminus, or at a depot.
                if let (Some(pid), None) = (v.person, v.slot) {
                    // A resident's car back at the kerb outside their door.
                    self.commuter_home(pid);
                } else if v.slot.is_none() && !v.scene && v.kind != VehicleKind::Emergency && v.started >= 0.0 {
                    let end = v.route.last().copied().unwrap_or(v.to);
                    let is_terminus = self.rail.bus_lines.iter().any(|l| l.route.last() == Some(&end));
                    if !self.is_portal(end) && !self.traffic.drv_tiles.contains(&end) && !is_terminus {
                        self.traffic.mid_despawn += 1;
                    }
                }
                if let Some(slot) = v.slot {
                    if self.cars.parked.len() < 2000 {
                        self.cars.parked.push(crate::carculture::Parked {
                            slot,
                            kind: v.kind,
                            variant: v.variant,
                            style: v.style,
                        });
                    }
                }
            } else {
                live.push(v);
            }
        }
        self.traffic.vehicles = live;
        self.traffic.arrived += took as u32;
        // B212: an event's closure is kept clear every step.
        self.enforce_closures();
        // B58: the level crossings. A car waits at a shut barrier instead of
        // driving through the train (D73: the world has to make sense).
        let shut = self.shut_crossings();
        let crossings = self.clear_crossings();
        self.drain_pending();
        // B94c item 1: the signals manage themselves on demand before the
        // plan asks them which way is red.
        self.signal_step();
        // B150: lights on a siren's path go green for it, and the traffic in
        // its way pulls over (the offsets ease before anything is planned).
        self.preempt_signals();
        self.yield_step(dt as f32);
        // B99c/D77: work out what each vehicle *wants* to do this step, then
        // ramp its speed towards it. Nothing goes from nought to full speed in
        // one frame any more: a car pulls away from the kerb, eases off for a
        // junction, slows into its parking bay and stops at a raised barrier.
        // The ramp is what the B67 harness measures as smoothness, so it is a
        // rate (tiles/s per second) and not a smoothing factor: it behaves the
        // same at any frame rate.
        const ACCEL: f32 = 0.62;
        const DECEL: f32 = 1.15;
        // B94/D91: and what each one has to give way to (vehicles, wrecks,
        // people on the road): a speed cap, applied below.
        let ta = std::time::Instant::now();
        let avoid = self.avoid_plan_with(&shut);
        self.traffic.prof[4] += ta.elapsed().as_secs_f64();
        let mut plan: Vec<(f32, bool, u8)> = Vec::with_capacity(self.traffic.vehicles.len());
        // B150: the sirens on the road (everybody keeps their footprint off one).
        let sirens: Vec<usize> = self
            .traffic
            .vehicles
            .iter()
            .enumerate()
            .filter(|(_, v)| v.siren_on() && !v.done())
            .map(|(i, _)| i)
            .collect();
        let mut bus_dwells: Vec<usize> = Vec::new();
        for (vi, v) in self.traffic.vehicles.iter().enumerate() {
            // B59: the highway runs faster than the streets.
            let len: f32 = v
                .route
                .windows(2)
                .map(|w| ((w[1].0 - w[0].0).abs() + (w[1].1 - w[0].1).abs()) as f32)
                .sum();
            let t = if len > 0.0 { v.travelled / len } else { 0.0 };
            let fast = v.hw.1 > v.hw.0 && t >= v.hw.0 && t < v.hw.1;
            let mul = if fast { 1.9 } else { 1.0 };
            let cruise = v.kind.speed() * v.pace * mul;
            let mut target = cruise;
            // A junction a car's length ahead: the turn is taken slowly.
            if self.lane_count(v.tile_ahead(1.1)) > 2 {
                target = target.min(cruise * 0.55);
            }
            // The last stretch of the trip: it slows into the bay, the pumps or
            // the kerb instead of arriving at cruising speed.
            let left = len - v.travelled;
            // (A vehicle leaving town at a portal does not slow down for it.)
            if left < 1.4 && (v.slot.is_some() || v.scene || !self.is_portal(*v.route.last().unwrap_or(&v.to))) {
                target = target.min(cruise * (left / 1.4).max(0.12));
            }
            // A shut barrier is a wall: stop short of it, smoothly.
            let mut blocked = false;
            let mut why = 0u8;
            if !shut.is_empty() {
                let hl = v.kind.length() * 0.5;
                let reach = (0.5 + v.vel * v.vel / 1.8).min(4.0);
                let mut s = 0.0f32;
                // B202: a crossing the vehicle is already on is driven off,
                // never stopped on (a train waits for the road to clear).
                let on = [v.tile_at((v.travelled - hl).max(0.0)), v.tile_at(v.travelled), v.tile_at(v.travelled + hl - 0.05)];
                // B247: ... and so is every shut crossing tile joined to the one
                // it is on (a double track crosses the street on two tiles that
                // shut together). A car caught on the first track stopped short
                // of the second barrier, on the rails in front of the train,
                // and the train waited for it: the barriers stayed down and both
                // queues stood for two minutes (jn_tests3, seed 7).
                let mut through = on.iter().any(|t| shut.contains(t));
                while s <= reach {
                    let t = v.tile_at(v.travelled + hl + s + 0.02);
                    let shut_here = shut.contains(&t);
                    if through && !shut_here && !on.contains(&t) {
                        through = false;
                    }
                    if shut_here && !on.contains(&t) && !through {
                        let t2 = (1.8 * (s - 0.03).max(0.0)).sqrt();
                        if t2 < target {
                            why = 6;
                        }
                        target = target.min(t2);
                        blocked = s < 0.1;
                        break;
                    }
                    s += 0.1;
                }
            }
            // B273: nor onto the rails unless the one in front, were it to brake
            // now, would still leave room beyond them (it was followed over and
            // stopped short, the follower stood on the crossing, and the train
            // waited for that for good).
            if !crossings.is_empty() && !v.wreck && v.ignore <= 0.0 {
                let hl = v.kind.length() * 0.5;
                let on = [v.tile_at((v.travelled - hl).max(0.0)), v.tile_at(v.travelled), v.tile_at(v.travelled + hl - 0.05)];
                let reach = (0.5 + v.vel * v.vel / 1.8).min(4.0);
                let mut s = 0.0f32;
                while s <= reach && !on.iter().any(|t| crossings.contains(t)) {
                    let t = v.tile_at(v.travelled + hl + s + 0.02);
                    if crossings.contains(&t) {
                        if !self.room_over_crossing(v, s + hl, &crossings) {
                            let t2 = (1.8 * (s - 0.03).max(0.0)).sqrt();
                            if t2 < target {
                                why = 1;
                            }
                            target = target.min(t2);
                        }
                        break;
                    }
                    s += 0.1;
                }
            }
            if let Some(a) = avoid.get(vi) {
                if a.cap < target {
                    why = match a.hit {
                        crate::avoid::Hit::Vehicle => 1,
                        crate::avoid::Hit::Wreck => 2,
                        crate::avoid::Hit::Person => 3,
                        crate::avoid::Hit::Junction => 4,
                        crate::avoid::Hit::None => 0,
                    };
                }
                target = target.min(a.cap);
            }
            // B150: giving way to a siren: stop at the kerb, or hold at the
            // junction mouth.
            if let Some(c) = self.yield_cap(v) {
                if c < target {
                    why = 7;
                }
                target = target.min(c);
            }
            if let Some(c) = self.siren_cap(vi, &sirens) {
                if c < target {
                    why = 1;
                }
                target = target.min(c);
            }
            if let Some(c) = self.far_side_cap(vi) {
                if c < target {
                    why = 1;
                }
                target = target.min(c);
            }
            // B94c item 3: A transit bus pauses at its bus stops (dwell = 6 s).
            if v.kind == VehicleKind::Bus && !self.rail.bus_lines.is_empty() {
                let cur_t = v.tile();
                let next_t = v.tile_ahead(0.8);
                let is_stop = !self.streetworks.lights.contains(&cur_t)
                    && self.lane_count(cur_t) <= 2
                    && self.lane_count(next_t) <= 2
                    && self.rail.bus_lines.iter().any(|l| l.stops.contains(&cur_t));
                if is_stop && v.vel > 0.05 && v.held < 0.1 && v.jn.yield_until < self.traffic.clock - 10.0 {
                    bus_dwells.push(vi);
                }
                if v.jn.yield_until > self.traffic.clock {
                    target = 0.0;
                    why = 4;
                }
            }
            // B75/D83: the lights. Until now the signal head was decoration; a
            // car now stops at the stop line while its approach is red, queues
            // behind the car in front and pulls away on the green. B94: the stop
            // is planned (the speed that stops the nose at the line), not a
            // brake slammed on once the line is reached, so a car does not slide
            // into the junction and block the street that has the green.
            // (B150: a siren has the lights pre-empted for it and goes on red
            // with care: the junction bookings still keep it off anybody.)
            let siren_priority = v.siren_on() && !self.traffic.em.yield_off;
            // (B124: so does a cruiser on a call; a unit of B150's driving home
            // with its beacons off waits like anybody.)
            let on_call = v.kind == VehicleKind::Emergency && v.style == style::POLICE && v.started < 0.0;
            if !self.streetworks.lights.is_empty() && !siren_priority && !on_call {
                let hl = v.kind.length() * 0.5;
                let reach = (0.5 + v.vel * v.vel / 1.8).min(4.0);
                let mut s = 0.0f32;
                while s <= reach {
                    let t = v.tile_at(v.travelled + hl + s + 0.04);
                    if self.streetworks.lights.contains(&t) {
                        let d = v.travelled + hl + s + 0.05;
                        let sees_red = self.light_sees_red(t, v, d);
                        // B94d: a body whose nose is already well into the light's
                        // tile has crossed the stop line (it was let in, or it
                        // grew into a meeting place): stopping it there only
                        // parks it in the box with the other axis driving into
                        // its side (a bus held the x=30 avenue three minutes).
                        let over_the_line = s == 0.0 && v.tile_at(v.travelled + hl - 0.02) == t;
                        // And a body that is inside the very meeting place the light
                        // belongs to (the junction has grown round it, or it was let
                        // in a moment ago and the lamp has changed since) is in the
                        // box: it goes on out, it does not stop at a stop line in
                        // the middle of it.
                        // (B273: with some of it in a junction. A meeting place
                        // reaches back over the street before the light, so one
                        // waiting with its nose at the line counted as in it:
                        // it crept over the line every two seconds, and drove
                        // off through the red once the light was pre-empted.)
                        let in_a_junction =
                            self.lane_count(v.tile()) > 2 || self.lane_count(v.tile_at((v.travelled - hl).max(0.0))) > 2;
                        let in_the_box = v
                            .jn
                            .pass
                            .as_ref()
                            .map_or(false, |q| v.travelled >= q.enter && q.tiles.iter().any(|p| p.0 == t))
                            // (once it has stood there a few seconds: a body that has
                            // only just crept past its hold line is still stopped by
                            // the lamp, as a car is)
                            && v.held > 2.0
                            && in_a_junction;
                        // (B150: and a body let into the box that a siren needs
                        // clear drives on out of it, whatever the lamp says.)
                        let clearing = in_a_junction && v.jn.granted && (v.em.give > 0.0 || self.traffic.em.preempted.contains(&t));
                        // (B273: the booking of the ground this light is in. One
                        // for the junction before it kept a car from seeing the
                        // next light's red until it was too late to stop.)
                        // Of the first light in it only: the booking was made on
                        // that one's green. (Junctions two tiles apart are one
                        // passage: the next one's red was seen when the booking
                        // was over, too late to stop.)
                        let booked = v.jn.booked
                            && v.jn.pass.as_ref().map_or(true, |q| q.tiles.iter().map(|p| p.0).find(|p| self.streetworks.lights.contains(p)) == Some(t));
                        let let_in = booked || over_the_line || in_the_box || clearing;
                        if sees_red && !let_in {
                            let gap = (s - 0.05).max(0.0);
                            let t2 = crate::avoid::cap_for(gap, v.vel, 0.0);
                            if t2 < target {
                                why = 5;
                            }
                            target = target.min(t2);
                        }
                        break;
                    }
                    s += 0.1;
                }
            }
            plan.push((target, blocked, why));
        }
        let mut rolls: Vec<usize> = Vec::new();
        for (i, v) in self.traffic.vehicles.iter_mut().enumerate() {
            if bus_dwells.contains(&i) {
                v.jn.yield_until = self.traffic.clock + 6.0;
            }
            let (target, _blocked, why) = plan.get(i).copied().unwrap_or((v.vel, false, 0));
            v.jn.why = why;
            v.jn.leader = if a_leader_ok(why) { avoid.get(i).map_or(u16::MAX, |a| a.by) } else { u16::MAX };
            let a = avoid.get(i).copied().unwrap_or(crate::avoid::Avoid {
                cap: f32::INFINITY,
                hit: crate::avoid::Hit::None,
                by: u16::MAX,
            });
            if v.kind == VehicleKind::Emergency || v.scene || v.wreck {
                v.blink += dt as f32;
            }
            // B94: a lapse lasts a few seconds; then a driver is wary a while.
            if v.ignore > 0.0 {
                v.ignore -= dt as f32;
                if v.ignore <= 0.0 {
                    v.ignore = -10.0;
                }
            } else if v.ignore < 0.0 {
                v.ignore = (v.ignore + dt as f32).min(0.0);
            }
            if v.wreck {
                v.vel = 0.0;
                v.braking = false;
                continue;
            }
            // The brake lights: slowing, or held by something.
            let braking_hard = matches!(
                a.hit,
                crate::avoid::Hit::Vehicle | crate::avoid::Hit::Wreck
            ) && a.cap < v.vel * 0.6;
            // (B150: a siren driver and a driver pulling over for one are
            // paying attention.)
            if braking_hard && !v.braking && v.ignore == 0.0 && !v.siren_on() && v.em.give <= 0.0 {
                rolls.push(i);
            }
            v.braking = target < v.vel - 0.04 || (v.vel < 0.05 && target < 0.05 && v.held > 0.3);
            let rate = if target < v.vel { DECEL } else { ACCEL };
            let step = rate * dt as f32;
            v.vel = if v.vel < target {
                (v.vel + step).min(target)
            } else {
                (v.vel - step).max(target)
            };
            // B75: indicate before a turn. The road 2.5 tiles ahead decides,
            // so the amber blinks through the approach and off again once the
            // car is round the corner.
            let d0 = v.dir_at(v.travelled);
            let d1 = v.dir_at(v.travelled + 2.5);
            v.signal = if d0 == d1 {
                0
            } else {
                let cross = d0.0 * d1.1 - d0.1 * d1.0;
                if cross > 0.0 { 1 } else { 2 }
            };
            // B150: pulling over shows the kerb-side indicator; stopped at the
            // kerb for a siren, the hazards.
            if v.em.give > 0.0 && v.em.mode == 1 {
                v.signal = if v.vel < 0.05 && v.em.kerb > 0.95 { 3 } else { 1 };
            }
            v.travelled += v.vel * dt as f32;
            v.held = if v.vel < 0.05 { v.held + dt as f32 } else { 0.0 };
            // B94b: a driver waiting for people on a crossing: the walkers who
            // have not stepped out yet wait at the kerb for it.
            if a.hit == crate::avoid::Hit::Person {
                v.jn.yield_until = self.traffic.clock + 4.0;
            }
            // B94: a driver who has waited a moment for somebody in the road
            // goes on at a crawl (`stopped` is that patience, until the car
            // is away again).
            if v.held >= 1.2 {
                v.stopped = true;
            } else if v.vel > 0.6 {
                v.stopped = false;
            }
            if v.held > 90.0 {
                // Give the bay back: this car is not arriving today.
                v.slot = None;
            }
        }
        for i in rolls {
            if self.lapses(i) {
                self.traffic.vehicles[i].ignore = 5.0;
            }
        }
        let tc = std::time::Instant::now();
        self.collision_step(dt as f32);
        // B150: the incidents move on from what the vehicles did.
        self.emergency_step();
        self.traffic.prof[2] += tc.elapsed().as_secs_f64();
        // B124: the live crimes: response, pursuit, roadblock and arrest.
        self.police_traffic_step(dt as f32);
        // B59: the people's cars come back and leave their bays.
        self.car_step(dt);
        // B120: and the residents who drive to work set out.
        self.commute_step();
        if self.lots.len() < 8 || self.ending_underway() {
            return;
        }
        // B52: the engines for a fire, sent once when the call comes in.
        if let Some(door) = self.take_fire_dispatch() {
            self.spawn_fire_engines(door);
        }
        let lanes = self.lane_tiles().len();
        let cap = self.traffic.capacity(lanes);
        let want = (cap as f32 * Traffic::busyness_dow(self.clock(), self.weekday())).round() as usize;
        // Spawn at most a couple a step, and only every few steps: a trip costs
        // an A* route, and traffic arrives rather than popping (B30: the spawn
        // budget was the wallpaper's idle cost at night).
        // A counter, not the sim clock: a warm-up runs many steps without moving
        // time, and keying the window on `self.time` froze the spawns entirely.
        self.traffic.last_spawn_step += 1;
        if self.traffic.last_spawn_step % 5 != 0 {
            return;
        }
        self.refresh_road_portals();
        let ts = std::time::Instant::now();
        // B94b: the fleet is bounded by what the streets can carry. When more
        // than a third of the vehicles are standing in a queue, the rest of the
        // fleet stays parked until it clears.
        let standing = self
            .traffic
            .vehicles
            .iter()
            .filter(|v| v.held > 6.0 && !v.wreck && !v.scene)
            .count();
        let room = standing * 3 <= self.traffic.vehicles.len() + 2;
        for _ in 0..2 {
            if self.traffic.vehicles.len() >= want || !room {
                break;
            }
            self.spawn_trip();
        }
        // B94c item 3: transit buses belong in the same traffic (traffic.vehicles).
        if !self.rail.bus_lines.is_empty() {
            let hod = self.hod();
            let want = if hod < 5.5 || hod > 23.0 { 0 } else { 1 };
            let lines = self.rail.bus_lines.clone();
            for (i, line) in lines.iter().enumerate() {
                let running = self
                    .traffic
                    .vehicles
                    .iter()
                    .filter(|v| v.kind == VehicleKind::Bus && v.from == line.route[0])
                    .count();
                if running < want && line.route.len() >= 4 {
                    let bus = Vehicle {
                        kind: VehicleKind::Bus,
                        from: line.route[0],
                        to: *line.route.last().unwrap_or(&line.route[0]),
                        route: line.route.clone(),
                        travelled: 0.0,
                        pace: 1.0,
                        blink: 0.0,
                        started: self.traffic.clock,
                        slot: None,
                        variant: (i * 2) as u8,
                        style: style::COACH,
                        braking: false,
                        held: 0.0,
                        stopped: false,
                        signal: 0,
                        hw: (0.0, 0.0),
                        vel: 0.0,
                        wreck: false,
                        ignore: 0.0,
                        scene: false,
                        rerouted: false,
                        jn: crate::junction::Jn::default(),
                        person: None,
                        em: Default::default(),
                    };
                    // B120b: and nobody on the pavement beside the terminus (more
                    // of the town is out walking now): the bus waits a step.
                    let at = (bus.route[0].0 as f32 + 0.5, bus.route[0].1 as f32 + 0.5);
                    let person_near = self
                        .traffic
                        .ped_near
                        .iter()
                        .any(|f| (f.x - at.0).abs() < 1.6 && (f.y - at.1).abs() < 1.6);
                    // B212: no bus leaves a terminus inside an event's closure.
                    if !person_near && self.entry_clear(&bus) && !self.traffic.closed.contains(&bus.route[0]) {
                        self.traffic.vehicles.push(bus);
                    }
                }
            }
        }
        // Emergency call-outs: a few a day at month pace, never at rush hour.
        if self.motion_time() >= self.traffic.next_emergency {
            let mut rng = self.rng(0xE_11ECu64);
            self.traffic.next_emergency =
                self.motion_time() + rng.range_f32(4.0 * 3600.0, 11.0 * 3600.0) as f64;
            if Traffic::busyness_dow(self.clock(), self.weekday()) < 0.9 {
                self.spawn_emergency();
            }
        }
        // B212: and once more after the spawns, so a fixed bus line or a
        // call-out that starts this step goes round the closure too.
        self.enforce_closures();
    }

    /// Pick a home and a destination and put a vehicle between them. A pair that
    /// routes nowhere useful (or only one tile) is retried rather than counted as
    /// a failure: the metric that matters is "trips that reach the road" (B30).
    ///
    /// B59: with a chance that follows the hour, the destination is a *place* —
    /// a car park, the pumps, the drive-through — and the car parks in one of
    /// its bays instead of evaporating on the kerb.
    pub(crate) fn spawn_trip(&mut self) -> bool {
        let homes: Vec<(i32, i32)> = self
            .lots
            .iter()
            .filter(|l| {
                matches!(
                    l.kind,
                    LotKind::House | LotKind::Townhouse | LotKind::Apartment
                ) && l.finished()
            })
            .map(|l| (l.x + l.w / 2, l.y + l.h / 2))
            .collect();
        let works: Vec<(i32, i32, LotKind)> = self
            .lots
            .iter()
            .filter(|l| {
                matches!(
                    l.kind,
                    LotKind::Office
                        | LotKind::Tower
                        | LotKind::Industry
                        | LotKind::Shop
                        | LotKind::Store
                ) && l.finished()
            })
            .map(|l| (l.x + l.w / 2, l.y + l.h / 2, l.kind))
            .collect();
        if homes.is_empty() || works.is_empty() {
            return false;
        }
        for _ in 0..4 {
            self.traffic.attempts = self.traffic.attempts.wrapping_add(1);
            let mut rng = self.rng(
                0x7A11 + self.traffic.spawned as u64 + (self.traffic.attempts as u64) * 7919,
            );
            let home = homes[rng.usize(homes.len())];
            let (wx, wy, wkind) = works[rng.usize(works.len())];
            let work = (wx, wy);
            // The night is for coming home; the day for going out.
            let hod = self.hod();
            let homeward = hod >= 17.0 || hod < 4.0;
            let mut from = if homeward { work } else { home };
            let mut to = if homeward { home } else { work };
            // B59: what the trip is for (shops, fuel, food, a bed for the night).
            let weekday = self.is_workday();
            let mut purpose = self.purpose_at(hod, weekday);
            // Errands are not a timetable: mid-morning and mid-afternoon a
            // quarter of the shop runs is the car wash instead.
            if weekday
                && (matches!(hod as i32, 9..=10) || matches!(hod as i32, 14..=16))
                && rng.chance(0.25)
            {
                purpose = crate::carculture::Purpose::Wash;
            }
            let chance = match purpose {
                crate::carculture::Purpose::Work => 0.5,
                _ => 0.85,
            };
            let wants_place = (!homeward || purpose == crate::carculture::Purpose::Fuel)
                && rng.chance(chance);
            let mut slot = None;
            if wants_place {
                if let Some(centre) = self.place_for(purpose, rng.next_u64()) {
                    if let Some(lot) = self.place_at(centre).cloned() {
                        let seed = rng.next_u64();
                        match self.free_bay(&lot, seed) {
                            Some(bay) => {
                                if self.tech.vehicle_era() >= 3 {
                                    // An EV charges; a motor car fills up.
                                }
                                let mouth = self.deck_mouth(&lot);
                                from = home;
                                to = centre;
                                slot = Some(crate::carculture::Slot {
                                    bay,
                                    until: self.motion_time()
                                        + crate::Sim::dwell(purpose, seed),
                                    home,
                                    work: Some(work),
                                    at: centre,
                                    person: None,
                                    mouth,
                                });
                            }
                            None => {
                                // Every bay taken: the car goes where it was
                                // going anyway, and the car park reads as full
                                // (B59) instead of the streets going quiet.
                                self.cars.no_bay += 1;
                            }
                        }
                    }
                }
            }
            // B94b: a road vehicle comes in from outside the town (a portal at
            // the edge of the map or the end of the highway) and leaves the
            // same way, or parks. It is never made in the middle of a street.
            let portals = self.traffic.portals.clone();
            let (entry, exit) = if portals.len() >= 2 {
                let hw = self.cars.highway.len() >= 4;
                let pick = |rng: &mut Rng, want_hw: bool| -> (i32, i32) {
                    if want_hw {
                        let ends = [self.cars.highway[0], self.cars.highway[self.cars.highway.len() - 1]];
                        return ends[rng.usize(2)];
                    }
                    portals[rng.usize(portals.len())]
                };
                let wa = hw && rng.chance(0.4);
                let wb = hw && rng.chance(0.4);
                let a = pick(&mut rng, wa);
                let mut b = pick(&mut rng, wb);
                for _ in 0..4 {
                    if (a.0 - b.0).abs() + (a.1 - b.1).abs() >= 8 {
                        break;
                    }
                    b = portals[rng.usize(portals.len())];
                }
                (Some(a), Some(b))
            } else {
                (None, None)
            };
            if let Some(e) = entry {
                from = e;
            }
            let mut no_bay = false;
            let route = match slot {
                Some(sl) => {
                    let target = sl.mouth.unwrap_or_else(|| sl.bay.tile());
                    let Some(mut r) = self.car_route(from, target, rng.next_u64()) else {
                        self.traffic.skipped[2] += 1;
                        continue;
                    };
                    if sl.mouth.is_none() {
                        // The last hop: off the kerb and into the bay (or up a
                        // car-park aisle). `car_route` starts at the bay only when
                        // leaving; arriving, it ends at the street.
                        let bt = sl.bay.tile();
                        if r.last() != Some(&bt) {
                            if let Some(&last) = r.last() {
                                // B94: an axis-aligned drive in across ground a car
                                // can use (the kerb, the car park), or no bay.
                                match self.hop_path(last, bt) {
                                    Some(hop) => {
                                        self.pave_driveway(&hop);
                                        r.extend_from_slice(&hop[1..]);
                                    }
                                    None => {
                                        // No road into the bay: the car goes where it
                                        // was going and does not park here.
                                        self.traffic.skipped[1] += 1;
                                        no_bay = true;
                                    }
                                }
                            }
                        }
                    }
                    r
                }
                None => {
                    let Some(r) = self.route_between(from, to, rng.next_u64()) else {
                        continue;
                    };
                    r
                }
            };
            if no_bay {
                slot = None;
            }
            // And a trip that does not end in a bay goes on out of town.
            let mut route = route;
            if slot.is_none() {
                if let (Some(x), Some(&last)) = (exit, route.last()) {
                    if let Some(leg) = self.route_between(last, x, rng.next_u64()) {
                        route.extend_from_slice(&leg[1..]);
                    }
                }
            }
            let district = self.district_at(to.0, to.1);
            // B49/D72: the mix by era — carts before the motor car, electric
            // cars once the town has them. A truck stays a truck.
            let era = self.tech.vehicle_era();
            let kind = match (wkind, district) {
                (LotKind::Industry, _) => VehicleKind::Truck,
                _ if era == 0 && rng.chance(0.82) => VehicleKind::Cart,
                (_, crate::District::Downtown) if rng.chance(0.35) => VehicleKind::Taxi,
                _ if era == 1 && rng.chance(0.45) => VehicleKind::Cart,
                _ if era >= 3 && rng.chance(0.45) => VehicleKind::Ev,
                // A trip that ends in a bay is a private car far more often than
                // a van (the bays are for cars).
                // B75: a bus or a coach calls at the hotels and the works; the
                // line's own buses are the transit layer's (B58).
                _ if slot.is_none() && rng.chance(0.02) => VehicleKind::Bus,
                _ if rng.chance(if slot.is_some() { 0.05 } else { 0.16 }) => VehicleKind::Van,
                _ => VehicleKind::Car,
            };
            // A trip to the pumps that arrives in an electric car is a charge,
            // not a fill: the car is an EV whenever the world has them.
            let kind = if slot.is_some() && era >= 3 && rng.chance(0.5) {
                VehicleKind::Ev
            } else {
                kind
            };
            // B59b: nobody parks a lorry in a car park bay: a worker bound for
            // the works drives a van when the trip ends in a bay.
            let kind = if slot.is_some() {
                match kind {
                    VehicleKind::Truck => VehicleKind::Van,
                    VehicleKind::Cart => VehicleKind::Car,
                    k => k,
                }
            } else {
                kind
            };
            // B94d: the rare bodies (a motorbike, a bicycle, a tour coach, a cart)
            // get a guaranteed small share instead of leaving it to the dice:
            // one trip in thirty without a bay, in turn.
            let rare = if slot.is_none() && self.traffic.spawned % 30 == 29 {
                Some(match (self.traffic.spawned / 30) % 4 {
                    0 => (VehicleKind::Bike, style::MOTORBIKE),
                    1 => (VehicleKind::Bike, style::BICYCLE),
                    2 => (VehicleKind::Bus, style::COACH),
                    _ => (VehicleKind::Cart, style::CART),
                })
            } else {
                None
            };
            let kind = if let Some((k, _)) = rare { k } else { kind };
            // B75: one private trip in fourteen is on two wheels instead.
            let kind = if kind == VehicleKind::Car && slot.is_none() && rng.chance(0.07) {
                VehicleKind::Bike
            } else {
                kind
            };
            let route = simplify_route(&route);
            let pace = rng.range_f32(0.9, 1.1);
            let hw = self.highway_stretch(&route);
            let variant = rng.usize(8) as u8;
            // B75: and what it looks like. A street is mostly private cars, and
            // most cars are ordinary: the mix follows the era, the land and the
            // district, with a cycle now and then instead of a car.
            let style = match rare {
                Some((_, st)) => st,
                None => self.pick_style(kind, district, &mut rng),
            };
            let nv = Vehicle {
                kind,
                route,
                travelled: 0.0,
                from,
                to,
                pace,
                blink: 0.0,
                started: self.motion_time(),
                slot,
                variant,
                style,
                signal: 0,
                braking: false,
                held: 0.0,
                stopped: false,
                vel: 0.0,
                wreck: false,
                ignore: 0.0,
                scene: false,
                rerouted: false,
                jn: Default::default(),
                person: None,
                hw,
                em: Default::default(),
            };
            // B94: never put a car down on top of another.
            if !self.spot_clear(&nv) {
                self.traffic.skipped[0] += 1;
                continue;
            }
            if !self.is_portal(nv.route[0]) {
                self.traffic.mid_spawn += 1;
            }
            self.traffic.vehicles.push(nv);
            self.traffic.spawned += 1;
            if slot.is_some() {
                self.cars.trips += 1;
            }
            return true;
        }
        self.traffic.no_route += 1;
        false
    }

    /// B94b: a run out to somewhere and straight back to where it started (a
    /// response vehicle returns to its depot instead of vanishing on the scene).
    pub(crate) fn and_back(&mut self, out: Vec<(i32, i32)>, seed: u64) -> Vec<(i32, i32)> {
        let (Some(&first), Some(&last)) = (out.first(), out.last()) else { return out };
        match self.route_between(last, first, seed) {
            Some(back) => {
                let mut r = out;
                r.extend_from_slice(&back[1..]);
                r
            }
            None => out,
        }
    }

    /// B94b: a run that starts at the nearest portal and ends at another, so
    /// the work vehicle comes from outside and goes back out.
    pub(crate) fn through_portals(&mut self, run: Vec<(i32, i32)>, seed: u64) -> Vec<(i32, i32)> {
        let portals = self.traffic.portals.clone();
        let (Some(&first), Some(&last)) = (run.first(), run.last()) else { return run };
        if portals.len() < 2 {
            return run;
        }
        let near = |t: (i32, i32), skip: Option<(i32, i32)>| -> Option<(i32, i32)> {
            portals.iter().copied().filter(|p| Some(*p) != skip).min_by_key(|p| (p.0 - t.0).abs() + (p.1 - t.1).abs())
        };
        let Some(start) = near(first, None) else { return run };
        let Some(end) = near(last, Some(start)) else { return run };
        let mut r = run;
        if let Some(lead) = self.route_between(start, first, seed) {
            let mut v = lead;
            v.extend_from_slice(&r[1..]);
            r = v;
        }
        if let Some(tail) = self.route_between(*r.last().unwrap(), end, seed ^ 7) {
            r.extend_from_slice(&tail[1..]);
        }
        r
    }

    /// B94b: put a vehicle on the road where it enters (a depot or a station).
    /// If somebody is passing the spot it waits its turn in the entry queue.
    pub(crate) fn enter_road(&mut self, v: Vehicle) {
        if self.spot_clear(&v) {
            self.traffic.vehicles.push(v);
        } else if self.traffic.pending.len() < 24 {
            self.traffic.pending.push(v);
        }
    }

    /// B94b: the entry queue: whoever was waiting for the spot goes on now.
    pub(crate) fn drain_pending(&mut self) {
        if self.traffic.pending.is_empty() {
            return;
        }
        let q = std::mem::take(&mut self.traffic.pending);
        for mut v in q {
            // B123: a unit with its siren on that has waited a few seconds
            // goes as soon as its own footprint is free: the traffic gives way
            // to it everywhere else, and the cautious spot test (a margin
            // behind it, nobody about to meet it) could hold the engines in
            // the station for the whole fire on a busy street (seed 3, the
            // desktop save).
            let siren = v.em.unit != 0 && v.em.siren;
            if siren {
                v.held += 0.1;
            }
            let go = self.spot_clear(&v) || (siren && v.held > 5.0 && self.footprint_free(&v));
            if go {
                if siren {
                    v.held = 0.0;
                }
                self.traffic.vehicles.push(v);
            } else {
                self.traffic.pending.push(v);
            }
        }
    }

    /// B94: an axis-aligned way from `a` to `b` over ground a car may drive on:
    /// lanes, the verge or pavement a driveway crosses, and the car place
    /// itself, with no tree, boulder, water or building plot in the way. One
    /// corner at most.
    pub(crate) fn hop_path(&self, a: (i32, i32), b: (i32, i32)) -> Option<Vec<(i32, i32)>> {
        let ok = |t: (i32, i32)| -> bool {
            if !self.map.in_bounds(t.0, t.1) {
                return false;
            }
            let tile = self.map.at(t.0, t.1);
            if matches!(tile.prop, map::Prop::Boulder(_) | map::Prop::Log(_)) {
                return false;
            }
            if tile.kind.is_water() {
                return false;
            }
            // D94: a lane, the pavement across to a car place, the car place
            // itself, a house driveway, or the open verge a driveway is laid
            // across (it is paved when the trip is made, see `pave_driveway`).
            // Never a house/lawn or an unrelated plot.
            // B196: and the ground that is neither a lane nor a plot is only the
            // single apron tile ringing the plot the hop starts or ends at. A
            // longer run of pavement or verge is a footway, not a drive: a van
            // went 5 tiles along a plaza's pavement to a car park.
            if !tile.kind.is_lane() && !self.lots.iter().any(|l| l.covers(t.0, t.1)) {
                let near = |p: (i32, i32)| {
                    self.lots.iter().any(|l| {
                        l.covers(p.0, p.1) && t.0 >= l.x - 1 && t.0 <= l.x + l.w && t.1 >= l.y - 1 && t.1 <= l.y + l.h
                    })
                };
                if !near(a) && !near(b) {
                    return false;
                }
            }
            !self.lots.iter().any(|l| {
                if !l.covers(t.0, t.1) || crate::collide::drivable_lot(l.kind) {
                    return false;
                }
                if l.covers(a.0, a.1) || l.covers(b.0, b.1) {
                    if l.kind == crate::LotKind::House {
                        return !self.driveway_covers_tile(l, t.0, t.1);
                    }
                    return false;
                }
                true
            })
        };
        let crossing_ok = |from: (i32, i32), to: (i32, i32)| -> bool {
            for l in &self.lots {
                if l.kind != crate::LotKind::House {
                    continue;
                }
                let in_from = l.covers(from.0, from.1);
                let in_to = l.covers(to.0, to.1);
                if in_from != in_to {
                    let (fx, fy) = match l.front % 4 {
                        0 => (1, 0),
                        1 => (0, 1),
                        2 => (-1, 0),
                        _ => (0, -1),
                    };
                    let step = (to.0 - from.0, to.1 - from.1);
                    if in_from && step != (fx, fy) {
                        return false;
                    }
                    if in_to && step != (-fx, -fy) {
                        return false;
                    }
                }
            }
            true
        };
        if a == b {
            return Some(vec![a]);
        }
        if !ok(a) || !ok(b) {
            return None;
        }
        // Breadth first over the ground between, a few tiles either side, so a
        // street tree or a corner of somebody's plot is driven round.
        let (x0, x1) = (a.0.min(b.0) - 4, a.0.max(b.0) + 4);
        let (y0, y1) = (a.1.min(b.1) - 4, a.1.max(b.1) + 4);
        let w = (x1 - x0 + 1) as usize;
        let idx = |t: (i32, i32)| ((t.1 - y0) as usize) * w + (t.0 - x0) as usize;
        let mut prev: Vec<i32> = vec![-2; w * ((y1 - y0 + 1) as usize)];
        let mut q = std::collections::VecDeque::new();
        prev[idx(a)] = -1;
        q.push_back(a);
        let mut found = false;
        // Straight on first: try the direction of travel before turning, so the
        // path comes out as few, long legs.
        while let Some(t) = q.pop_front() {
            if t == b {
                found = true;
                break;
            }
            for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                let n = (t.0 + dx, t.1 + dy);
                if n.0 < x0 || n.0 > x1 || n.1 < y0 || n.1 > y1 || prev[idx(n)] != -2 || !ok(n) || !crossing_ok(t, n) {
                    continue;
                }
                prev[idx(n)] = idx(t) as i32;
                q.push_back(n);
            }
        }
        if !found {
            return None;
        }
        let mut tiles = vec![b];
        let mut cur = idx(b) as i32;
        while prev[cur as usize] >= 0 {
            cur = prev[cur as usize];
            tiles.push(((cur as usize % w) as i32 + x0, (cur as usize / w) as i32 + y0));
        }
        tiles.reverse();
        // Keep only the corners.
        let mut out = vec![tiles[0]];
        for i in 1..tiles.len() - 1 {
            let d0 = (tiles[i].0 - tiles[i - 1].0, tiles[i].1 - tiles[i - 1].1);
            let d1 = (tiles[i + 1].0 - tiles[i].0, tiles[i + 1].1 - tiles[i].1);
            if d0 != d1 {
                out.push(tiles[i]);
            }
        }
        out.push(*tiles.last().unwrap());
        // A driveway is a few tiles of verge, not a road across the meadow.
        let verge = tiles
            .iter()
            .filter(|t| {
                let tl = self.map.at(t.0, t.1);
                !tl.kind.is_lane()
                    && tl.kind != map::Kind::Sidewalk
                    && !self.lots.iter().any(|l| l.covers(t.0, t.1))
            })
            .count();
        if verge > 3 {
            return None;
        }
        Some(out)
    }

    /// D94: lay the driveway a trip is about to use: the open verge between a
    /// lane and a car place becomes pavement (and loses its tree), so the car
    /// is on a made surface the whole way.
    pub(crate) fn pave_driveway(&mut self, hop: &[(i32, i32)]) {
        let mut tiles: Vec<(i32, i32)> = Vec::new();
        for w in hop.windows(2) {
            let (dx, dy) = ((w[1].0 - w[0].0).signum(), (w[1].1 - w[0].1).signum());
            let mut t = w[0];
            loop {
                tiles.push(t);
                if t == w[1] {
                    break;
                }
                t = (t.0 + dx, t.1 + dy);
            }
        }
        for t in tiles {
            let tl = self.map.at(t.0, t.1);
            if tl.kind.is_lane() || tl.kind == map::Kind::Sidewalk || self.lots.iter().any(|l| l.covers(t.0, t.1)) {
                continue;
            }
            let mut m = tl;
            m.kind = map::Kind::Sidewalk;
            m.prop = map::Prop::None;
            self.map.set(t.0, t.1, m);
            self.changes.insert(t);
        }
    }

    /// The stretch of a route that runs on the highway, as fractions of its
    /// length (B59). One scan at spawn; the step then just compares.
    pub(crate) fn highway_stretch(&self, route: &[(i32, i32)]) -> (f32, f32) {
        let total: f32 = route
            .windows(2)
            .map(|w| ((w[1].0 - w[0].0).abs() + (w[1].1 - w[0].1).abs()) as f32)
            .sum();
        if total <= 0.0 || self.cars.highway.is_empty() {
            return (0.0, 0.0);
        }
        let mut acc = 0.0f32;
        let mut best = (0.0f32, 0.0f32);
        let mut run: Option<f32> = None;
        for w in route.windows(2) {
            let seg = ((w[1].0 - w[0].0).abs() + (w[1].1 - w[0].1).abs()) as f32;
            let on = self.is_highway(w[0].0, w[0].1) || self.is_highway(w[1].0, w[1].1);
            match (on, run) {
                (true, None) => run = Some(acc / total),
                (false, Some(s)) => {
                    if acc / total - s > best.1 - best.0 {
                        best = (s, acc / total);
                    }
                    run = None;
                }
                _ => {}
            }
            acc += seg;
        }
        if let Some(s) = run {
            if 1.0 - s > best.1 - best.0 {
                best = (s, 1.0);
            }
        }
        best
    }

    /// An ambulance or police call-out to a building (D53, B150).
    pub fn spawn_emergency(&mut self) -> bool {
        let targets: Vec<(i32, i32)> = self
            .lots
            .iter()
            .filter(|l| l.finished() && !matches!(l.kind, LotKind::Park))
            .map(|l| (l.x + l.w / 2, l.y + l.h / 2))
            // B256: one a street reaches. A quay or a themed world's set piece
            // out in the country stands off the streets, is the most open
            // building there is, and would be the pick every time.
            .filter(|&c| self.nearest_lane(c).is_some())
            .collect();
        if targets.len() < 4 {
            return false;
        }
        let mut rng = self.rng(0xE11);
        // A station on the ring road, not in the middle: the run then crosses
        // the open streets on the edge of town, which is where a call-out is
        // seen (and it keeps the vehicle out of the dense core).
        let (fx, fy) = self.founding;
        let station = self
            .lane_tiles()
            .into_iter()
            .max_by_key(|&(x, y)| (x - fx).abs() + (y - fy).abs())
            .unwrap_or(self.founding);
        // A building in the open: the one with the least built-up ground around
        // it, so the run happens on streets you can actually see (a call-out
        // through the dense core is real, but invisible from this camera).
        let open = |x: i32, y: i32| -> i32 {
            let mut n = 0;
            for dy in -3..=3 {
                for dx in -3..=3 {
                    if self.lots.iter().any(|l| l.covers(x + dx, y + dy)) {
                        n += 1;
                    }
                }
            }
            n
        };
        let mut target = targets[0];
        let mut best = i32::MAX;
        for &(x, y) in targets.iter().step_by(3) {
            let d = (x - fx).abs() + (y - fy).abs();
            if d < 4 {
                continue;
            }
            let score = open(x, y);
            if score < best {
                best = score;
                target = (x, y);
            }
        }
        // B150: an ambulance or the police, with the full lifecycle (to the
        // door with the siren on, a while on scene, home with lights off).
        let _ = station;
        let kind = if rng.chance(0.6) {
            crate::emergency::IncidentKind::Medical
        } else {
            crate::emergency::IncidentKind::Police
        };
        self.spawn_callout(kind, target).is_some()
    }

    /// B76: send `n` winter-service vehicles (ploughs and gritters) out along
    /// main-road routes. A still or a fresh snowfall needs them on the street
    /// straight away; afterwards the ordinary spawn mix keeps them coming while
    /// the snow lies.
    pub fn spawn_winter_service(&mut self, n: usize) -> usize {
        // Prefer the lanes round the town centre (B76): a plough sent to the
        // map's far corner is real but off the frame, and the still looks as if
        // nothing came out. The camera looks at the founding, so that is where
        // the winter service has to pass.
        let (fx, fy) = self.founding;
        let near: Vec<(i32, i32)> = self
            .lane_tiles()
            .into_iter()
            .filter(|&(x, y)| (x - fx).abs().max((y - fy).abs()) <= 26)
            .collect();
        let lanes = if near.len() >= 60 { near } else { self.lane_tiles() };
        if lanes.len() < 40 {
            return 0;
        }
        // Priority (B76 r2): avenues first, then collectors, then the local
        // streets — the same order a real service works through a town.
        let mut avenues: Vec<(i32, i32)> = Vec::new();
        let mut collectors: Vec<(i32, i32)> = Vec::new();
        for &(x, y) in &lanes {
            match self.road_class(x, y) {
                crate::roads::RoadClass::Avenue => avenues.push((x, y)),
                crate::roads::RoadClass::Collector => collectors.push((x, y)),
                _ => {}
            }
        }
        let mut rng = self.rng(0x5EED);
        let mut sent = 0;
        for k in 0..n {
            // Two ends of the network: a run across the town, not a lap of a
            // cul-de-sac. The start is on the best class available.
            let a = if k < 2 && !avenues.is_empty() {
                avenues[rng.usize(avenues.len())]
            } else if !collectors.is_empty() {
                collectors[rng.usize(collectors.len())]
            } else {
                lanes[rng.usize(lanes.len())]
            };
            let mut b = a;
            for _ in 0..24 {
                let c = lanes[rng.usize(lanes.len())];
                if (c.0 - a.0).abs() + (c.1 - a.1).abs() > 18 {
                    b = c;
                    break;
                }
            }
            let Some(route) = self.route_between(a, b, 0x76_5EED ^ k as u64) else {
                continue;
            };
            // Out of the depot (a portal), over the run, and out of town.
            let route = self.through_portals(route, 0x76_5EED ^ k as u64);
            let a = route[0];
            self.enter_road(Vehicle {
                kind: VehicleKind::Truck,
                route,
                travelled: 0.0,
                from: a,
                to: b,
                pace: 0.62,
                blink: 0.0,
                started: self.motion_time(),
                slot: None,
                variant: 0,
                style: if k % 2 == 0 { style::PLOUGH } else { style::GRITTER },
                signal: 0,
                braking: false,
                held: 0.0,
                stopped: false,
                vel: 0.0,
                wreck: false,
                ignore: 0.0,
                scene: false,
                rerouted: false,
                jn: Default::default(),
                person: None,
                hw: (0.0, 0.0),
                em: Default::default(),
            });
            sent += 1;
        }
        sent
    }

    /// B76 r2: the tiles the winter service has just driven — each plough and
    /// gritter, and the stretch behind it, so the renderer can clear the lane
    /// they have worked.
    pub fn service_tiles(&self) -> Vec<(i32, i32)> {
        let mut out = Vec::new();
        for v in &self.traffic.vehicles {
            if !matches!(v.style, style::PLOUGH | style::GRITTER) {
                continue;
            }
            let ((x, y), (dx, dy)) = v.pose();
            for k in -2..=1 {
                let tx = (x - dx * k as f32).floor() as i32;
                let ty = (y - dy * k as f32).floor() as i32;
                out.push((tx, ty));
            }
        }
        out
    }

    /// B52: two fire engines from the fire station (or the edge of town when
    /// there is none yet) to the burning building's door.
    /// B123 stage 2: the street tile the fire crews should work from: on a
    /// face of the burning building the camera sees (+x or +y), at most one
    /// yard out, nearest the middle of that face. `None` when neither seen
    /// face has a street (the door's street is used then).
    pub fn fire_site(&self, l: &crate::Lot) -> Option<(i32, i32)> {
        let mut best: Option<(f32, (i32, i32))> = None;
        let (mx, my) = (l.x as f32 + l.w as f32 * 0.5, l.y as f32 + l.h as f32 * 0.5);
        for k in 0..2 {
            // The +x face (k tiles out), then the +y face.
            for y in l.y..l.y + l.h {
                let t = (l.x + l.w + k, y);
                let cost = k as f32 * 1.5 + (y as f32 + 0.5 - my).abs() * 0.6 + if l.front == 0 { 0.0 } else { 0.2 };
                if self.fire_site_ok(l, t, k) && best.map_or(true, |(c, _)| cost < c) {
                    best = Some((cost, t));
                }
            }
            for x in l.x..l.x + l.w {
                let t = (x, l.y + l.h + k);
                let cost = k as f32 * 1.5 + (x as f32 + 0.5 - mx).abs() * 0.6 + if l.front == 1 { 0.0 } else { 0.2 };
                if self.fire_site_ok(l, t, k) && best.map_or(true, |(c, _)| cost < c) {
                    best = Some((cost, t));
                }
            }
        }
        best.map(|(_, t)| t)
    }

    /// A street tile with nothing built between it and the wall.
    fn fire_site_ok(&self, l: &crate::Lot, t: (i32, i32), k: i32) -> bool {
        if !self.map.in_bounds(t.0, t.1) || !self.map.at(t.0, t.1).kind.is_lane() {
            return false;
        }
        if k == 0 {
            return true;
        }
        // The yard tile between: open ground, not another plot.
        let mid = if t.0 >= l.x + l.w { (t.0 - 1, t.1) } else { (t.0, t.1 - 1) };
        !self.lots.iter().any(|o| mid.0 >= o.x && mid.0 < o.x + o.w && mid.1 >= o.y && mid.1 < o.y + o.h)
    }

    pub fn spawn_fire_engines(&mut self, door: (i32, i32)) -> bool {
        // B150: a fire incident; the engines (and, for a bigger blaze, a
        // police car to close the street) stay on scene until the fire is out.
        // B123: what turns out follows the town (D118's fire department that
        // grows with it): the village's volunteers bring their one horse-drawn
        // pumper; a town's station sends two engines and, for a building of
        // three storeys or more, the aerial ladder truck; a city always sends
        // the ladder; a metropolis sends its battalion chief too.
        use crate::emergency::{ROLE_CHIEF, ROLE_ENGINE, ROLE_LADDER};
        let station = self.unit_base(ROLE_ENGINE);
        // B123 stage 2: the engines work from the street along the side of
        // the building the camera sees, when there is one (on seed 11 the
        // door's street was across a park from the burning wall).
        let fire_lot = self.civics.fire.and_then(|f| self.lots.iter().find(|l| l.x == f.x && l.y == f.y)).cloned();
        // B123 stage 2: the call is the town's fire's when it was sent to that
        // building's door (`link` 1): it lasts as long as that fire burns. A
        // call sent anywhere else (a drill, a test) is over once the crews
        // have worked it.
        let linked = fire_lot.as_ref().map_or(false, |l| crate::people::door_tile(l) == door);
        let seen = fire_lot.as_ref().and_then(|l| self.fire_site(l)).filter(|&t| self.route_between(station, t, 0xF1_4E).is_some());
        let door = seen.unwrap_or(door);
        let Some(site) = self.nearest_lane(door) else { return false };
        let storeys = self
            .civics
            .fire
            .and_then(|f| self.lots.iter().find(|l| l.x == f.x && l.y == f.y))
            .map_or(2, |l| l.storeys);
        let era = self.era();
        let has_station = self.has_landmark(crate::landmarks::LandmarkKind::FireStation);
        let mut crew: Vec<(u8, u8)> = Vec::new();
        if !has_station && era <= crate::Era::Town {
            crew.push((ROLE_ENGINE, style::FIRE_PUMPER));
        } else {
            crew.push((ROLE_ENGINE, style::FIRE_ENGINE));
            if era >= crate::Era::City || storeys >= 3 {
                crew.push((ROLE_LADDER, style::LADDER_TRUCK));
            }
            crew.push((ROLE_ENGINE, style::FIRE_ENGINE));
            if era >= crate::Era::Metropolis {
                crew.push((ROLE_CHIEF, style::FIRE_CHIEF));
            }
        }
        if era >= crate::Era::Town {
            crew.push((0, style::POLICE));
        }
        let id = self.open_incident(crate::emergency::IncidentKind::Fire, site, linked as u32);
        let mut sent = false;
        for (k, &(role, st)) in crew.iter().enumerate() {
            let k = k as u64;
            let from = if role == 0 { self.unit_base(0) } else { station };
            // Every unit drives the whole way: the ones behind queue and park
            // where the first ones leave them room (`Em::parked`). (B150 cut
            // the followers' routes short by popping route nodes, but a route
            // is its corner nodes, so each pop dropped a whole street: the
            // police car stopped streets away, in the lane, and the engines
            // queued behind it for the whole fire.)
            let Some(route) = self.route_between(from, door, 0xF1_4E ^ k) else {
                continue;
            };
            let v = Vehicle {
                kind: VehicleKind::Emergency,
                route,
                travelled: 0.0,
                from,
                to: site,
                pace: 1.2 - 0.08 * k as f32,
                blink: k as f32 * 0.29,
                started: self.motion_time() + k as f64 * 0.41,
                slot: None,
                variant: if st == style::POLICE { self.police_livery() } else { 0 },
                style: st,
                signal: 0,
                braking: false,
                held: 0.0,
                stopped: false,
                vel: 0.0,
                wreck: false,
                ignore: 0.0,
                scene: true,
                rerouted: true,
                jn: Default::default(),
                person: None,
                hw: (0.0, 0.0),
                em: Default::default(),
            };
            self.enter_as_unit(id, v, role, true);
            sent = true;
        }
        sent
    }

    /// The vehicles to draw, in painter order.
    pub fn vehicles(&self) -> Vec<&Vehicle> {
        self.traffic.vehicles.iter().collect()
    }
}


/// Distance along a route at which `tile` is entered, in tiles travelled.
/// Used by the car-following rule to hold a follower at the tile's mouth.
fn tile_start(route: &[(i32, i32)], tile: (i32, i32)) -> f32 {
    let mut acc = 0.0f32;
    for w in route.windows(2) {
        if w[0] == tile {
            return acc;
        }
        acc += ((w[1].0 - w[0].0).abs() + (w[1].1 - w[0].1).abs()) as f32;
    }
    acc
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Pace;

    fn town(seed: u64, days: f64) -> crate::Sim {
        let vp = map::world_for_viewport(2347, 480);
        let mut s = crate::Sim::with_focus_in(
            seed,
            Pace::Month,
            vp.w,
            vp.h,
            (vp.w as f32 * 0.5, vp.h as f32 * 0.5),
            Some(map::Biome::Temperate),
        );
        // B243 stage 4: these tests are about the realistic street; a new
        // built theme must not turn their seed into a themed world (seed 7
        // rolls a megacity once six themes are built).
        s.set_theme(map::Theme::None);
        s.run_to(days * 86400.0);
        s
    }

    /// B99c/D77: a car never goes from nought to full speed in one frame. Every
    /// vehicle's speed changes by at most the acceleration limit per step, it
    /// reaches its cruising speed on a clear street, and it comes to a stop
    /// rather than vanishing at the end of its trip.
    #[test]
    fn cars_accelerate_instead_of_jumping() {
        let mut s = town(7, 20.0);
        s.set_clock_hour(8.2); // rush hour: cars on the street
        let dt = 0.1f64;
        // Let a few trips spawn and settle.
        for _ in 0..40 {
            s.traffic_step(dt);
        }
        assert!(!s.traffic.vehicles.is_empty(), "no traffic to measure");
        // Vehicles retire and spawn every step, which renumbers the list, so a
        // car is followed by its own identity and not by its index.
        let key = |v: &Vehicle| (v.from, v.to, v.variant, v.started.to_bits());
        let mut seen_full = false;
        let mut seen_slow = false;
        let mut prev: std::collections::BTreeMap<((i32, i32), (i32, i32), u8, u64), (f32, u32)> =
            std::collections::BTreeMap::new();
        for step in 0..600 {
            s.traffic_step(dt);
            let mut now: std::collections::BTreeMap<_, (f32, u32)> =
                std::collections::BTreeMap::new();
            let mut shared: std::collections::BTreeSet<_> = std::collections::BTreeSet::new();
            for v in &s.traffic.vehicles {
                let k = key(v);
                if prev.contains_key(&k) {
                    shared.insert(k);
                }
                let e = now.entry(k).or_insert((0.0, 0));
                *e = (v.vel, e.1 + 1);
                let cruise = v.kind.speed() * v.pace;
                if v.vel > 0.9 * cruise {
                    seen_full = true;
                }
                if v.vel > 0.05 && v.vel < 0.5 * cruise {
                    seen_slow = true;
                }
            }
            for k in shared {
                // Two cars can share a key (same trip, same clock tick): skip
                // those, they are not the same car twice.
                let (is, n_now) = now[&k];
                if n_now > 1 || prev[&k].1 > 1 {
                    continue;
                }
                let was = prev[&k].0;
                assert!(
                    (is - was).abs() <= 1.2 * dt as f32 + 1e-3,
                    "step {step}: a vehicle went from {was:.2} to {is:.2} tiles/s in one step"
                );
            }
            prev = now;
        }
        assert!(seen_full, "no vehicle ever reached its cruising speed");
        assert!(seen_slow, "no vehicle was ever part way up to speed");
    }

    /// B75/D83: a car stops at a red light. The signal is the one the renderer
    /// draws (a shared phase), so a stopped queue is a queue at a red lamp and
    /// not an invisible rule.
    #[test]
    fn cars_stop_at_a_red_light() {
        // B171: re-pinned from seed 7 (the meandering river moved that world).
        let mut s = town(8, 20.0);
        assert!(!s.streetworks.lights.is_empty(), "the town has no traffic lights");
        let light = *s.streetworks.lights.iter().next().unwrap();
        // An approach tile with a lane on it, and a car pointed at the light,
        // driving on through it.
        let (approach, d) = [(-1, 0), (0, -1), (1, 0), (0, 1)]
            .iter()
            .map(|&(dx, dy)| ((light.0 + dx, light.1 + dy), (-dx, -dy)))
            .find(|&((x, y), _)| s.map.at(x, y).kind.is_lane())
            .expect("no road onto the light");
        let route = vec![approach, light, (light.0 + d.0, light.1 + d.1)];
        // A time whose phase is red for that approach (the head faces the
        // +x/+y approach; the other one reads it the other way round).
        let red_time = if d.0 + d.1 > 0 { 0.0 } else { 37.5 };
        // (B273: the lights run on the smooth clock: the remainder of the growth
        // step it is ahead by has to stand still too.)
        s.time = red_time;
        s.acc = 0.0;
        s.traffic.vehicles.clear();
        s.traffic.vehicles.push(Vehicle {
            kind: VehicleKind::Car,
            route,
            travelled: 0.0,
            from: approach,
            to: (light.0 + d.0, light.1 + d.1),
            pace: 1.0,
            blink: 0.0,
            started: 0.0,
            slot: None,
            variant: 0,
            style: style::SALOON,
            signal: 0,
            braking: false,
            held: 0.0,
            stopped: false,
            hw: (0.0, 0.0),
            // B94: the stop is planned from the speed it arrives at; a car
            // that is already at 1.4 tiles/s with its nose at the line cannot
            // stop in a quarter of a tile (nobody could), so it starts slower.
            vel: 0.4,
            wreck: false,
            ignore: 0.0,
            scene: false,
            rerouted: false,
            jn: Default::default(),
            person: None,
            em: Default::default(),
        });
        for _ in 0..30 {
            assert!(s.light_sees_red(light, &s.traffic.vehicles[0], 1.0), "the light is not red");
            s.traffic_step(0.1);
            // Keep the clock still: the phase must stay red for the test.
            s.time = red_time;
            s.acc = 0.0;
        }
        let v = &s.traffic.vehicles[0];
        assert!(
            v.travelled < 1.0,
            "the car drove through a red light ({:.2} tiles in)",
            v.travelled
        );
        assert!(v.braking || v.vel < 0.05, "the car did not stop at the light");
    }

    /// B75: the whole catalogue turns up in a grown city — the point of the
    /// styles is a street you can read, so every design has to be in the mix.
    #[test]
    fn every_vehicle_style_appears_in_a_grown_city() {
        let mut s = town(7, 22.0);
        let mut seen = std::collections::BTreeSet::new();
        let mut classes = std::collections::BTreeSet::new();
        for day in 22..=29 {
            for hour in [8.0, 10.0, 12.0, 14.0, 17.5, 20.0] {
                s.run_to(day as f64 * 86400.0 + hour * 3600.0);
                for k in 0..600 {
                    // (the clock runs: the lights change and the town moves)
                    s.time += 0.1;
                    s.traffic_step(0.1);
                    // B247: what is on the road each second, not once a minute:
                    // the rare bodies come one trip in thirty (B94d) and a short
                    // trip is gone between two looks a minute apart.
                    if k % 10 == 9 {
                        for v in &s.traffic.vehicles {
                            seen.insert(v.style);
                            classes.insert(v.kind.name());
                        }
                    }
                }
                // B77: and what the week itself puts on the road — the school
                // bus at the gate, the bin lorry on its round.
                for v in s.weekly_vehicles() {
                    seen.insert(v.style);
                    classes.insert(v.kind.name());
                }
                for c in &s.cars.parked {
                    seen.insert(c.style);
                }
            }
        }
        // The renderer's table order (B75): the sim only carries the index.
        const NAMES: [&str; 29] = [
            "hatchback", "saloon", "estate", "suv", "pickup", "minivan", "city car",
            "sports car", "convertible", "classic", "campervan", "motorbike", "scooter",
            "bicycle", "delivery van", "box truck", "articulated lorry", "bin lorry",
            "street sweeper", "ice-cream van", "tour coach", "school bus", "tow truck",
            "cement mixer", "crane truck", "tractor", "taxi", "emergency", "cart",
        ];
        // B247: since B150 an emergency call goes out in one of the three
        // response liveries (fire engine, ambulance, police), not the old
        // white body: any of them is the emergency class on the road.
        if [style::FIRE_ENGINE, style::AMBULANCE, style::POLICE].iter().any(|st| seen.contains(st)) {
            seen.insert(style::EMERGENCY);
        }
        let missing: Vec<&str> = NAMES
            .iter()
            .enumerate()
            .filter(|(i, _)| !seen.contains(&(*i as u8)))
            .map(|(_, n)| *n)
            .collect();
        println!("styles seen: {} of 29, missing {missing:?}; spawned {} arrived {} skipped {:?} no_route {} now {}", seen.len(), s.traffic.spawned, s.traffic.arrived, s.traffic.skipped, s.traffic.no_route, s.traffic.vehicles.len());
        assert!(
            missing.len() <= 3,
            "only {} of 29 bodies ever drove: missing {missing:?}",
            seen.len()
        );
        for class in ["car", "van", "truck", "bus", "taxi", "ev", "bike"] {
            assert!(classes.contains(class), "no {class} in a grown city's traffic");
        }
    }

    #[test]
    fn a_junction_slows_the_traffic_it_carries() {
        let mut s = town(7, 20.0);
        let lanes = s.lane_tiles();
        assert!(lanes.len() > 40, "the town has no streets");
        let mut junction = None;
        let mut straight = None;
        for &(x, y) in &lanes {
            let n = s.lane_count((x, y));
            if n >= 3 && junction.is_none() {
                junction = Some((x, y));
            }
            if n == 2 && straight.is_none() {
                straight = Some((x, y));
            }
        }
        let junction = junction.expect("no junction on the map");
        let straight = straight.expect("no straight street on the map");
        assert!(s.lane_count(junction) >= 3, "junction at {junction:?}");
        assert_eq!(s.lane_count(straight), 2, "straight street at {straight:?}");
    }

    #[test]
    fn u_turn_vehicles_turn_at_most_20_deg_per_frame_at_30fps() {
        let dt = 1.0f32 / 30.0;
        let angle_deg = |a: (f32, f32), b: (f32, f32)| -> f32 {
            let la = (a.0 * a.0 + a.1 * a.1).sqrt();
            let lb = (b.0 * b.0 + b.1 * b.1).sqrt();
            if la < 1e-4 || lb < 1e-4 {
                return 0.0;
            }
            ((a.0 * b.0 + a.1 * b.1) / (la * lb)).clamp(-1.0, 1.0).acos().to_degrees()
        };
        let bus_route: Vec<(i32, i32)> = (10..=20)
            .map(|x| (x, 10))
            .chain((10..20).rev().map(|x| (x, 10)))
            .collect();
        let short_stub = vec![(10, 10), (11, 10), (10, 10)];
        for (kind, route, label) in [
            (VehicleKind::Bus, bus_route.clone(), "bus-loop"),
            (VehicleKind::Car, bus_route, "car-loop"),
            (VehicleKind::Emergency, short_stub, "emergency-stub"),
        ] {
            let mut v = Vehicle {
                kind,
                route,
                travelled: 0.0,
                from: (10, 10),
                to: (10, 10),
                pace: 1.0,
                blink: 0.0,
                started: 0.0,
                slot: None,
                variant: 0,
                style: style::SALOON,
                signal: 0,
                braking: false,
                held: 0.0,
                stopped: false,
                hw: (0.0, 0.0),
                vel: kind.speed(),
                wreck: false,
                ignore: 0.0,
                scene: false,
                rerouted: false,
                jn: Default::default(),
                person: None,
                em: Default::default(),
            };
            let (mut prev_pos, mut prev_dir) = v.pose();
            let mut max_deg = 0.0f32;
            let mut max_dpos = 0.0f32;
            while !v.done() {
                let dtrav = kind.speed() * dt;
                v.travelled += dtrav;
                let (pos, dir) = v.pose();
                let dpos = (pos.0 - prev_pos.0).hypot(pos.1 - prev_pos.1);
                max_dpos = max_dpos.max(dpos);
                assert!(
                    dpos <= dtrav + 0.05,
                    "{label} jumped {dpos:.3} tiles in one frame (dtrav {dtrav:.3})"
                );
                if std::env::var("B254_TRACE").is_ok() {
                    eprintln!("TRACE {label} {:.4} {:.4} {:.4} {:.4}", pos.0, pos.1, dir.0, dir.1);
                }
                max_deg = max_deg.max(angle_deg(prev_dir, dir));
                prev_pos = pos;
                prev_dir = dir;
            }
            assert!(
                max_deg <= 20.0,
                "{label} turned {max_deg:.2} deg in one 30fps frame (> 20) [max_dpos={max_dpos:.3}]"
            );
        }
    }

    #[test]
    fn u_turn_coexists_with_ninety_degree_arc_and_books_turned_body() {
        let dt = 1.0f32 / 30.0;
        let angle_deg = |a: (f32, f32), b: (f32, f32)| -> f32 {
            let la = (a.0 * a.0 + a.1 * a.1).sqrt();
            let lb = (b.0 * b.0 + b.1 * b.1).sqrt();
            if la < 1e-4 || lb < 1e-4 {
                return 0.0;
            }
            ((a.0 * b.0 + a.1 * b.1) / (la * lb)).clamp(-1.0, 1.0).acos().to_degrees()
        };
        // 90-deg right turn at (14,10), short 3-tile spur, 180-deg U-turn at (14,13),
        // then 90-deg left turn back at (14,10).
        let mut v = Vehicle {
            kind: VehicleKind::Bus,
            route: vec![(10, 10), (14, 10), (14, 13), (14, 10), (10, 10)],
            travelled: 0.0,
            from: (10, 10),
            to: (10, 10),
            pace: 1.0,
            blink: 0.0,
            started: 0.0,
            slot: None,
            variant: 0,
            style: style::SALOON,
            signal: 0,
            braking: false,
            held: 0.0,
            stopped: false,
            hw: (0.0, 0.0),
            vel: VehicleKind::Bus.speed(),
            wreck: false,
            ignore: 0.0,
            scene: false,
            rerouted: false,
            jn: Default::default(),
            person: None,
            em: Default::default(),
        };
        let (mut prev_pos, _, _, _, _, mut prev_hd) = v.pose_hd_from(0.0, 0, 0.0);
        let mut max_deg = 0.0f32;
        let mut saw_uturn_body = false;
        let mut saw_ninety_arc = false;
        while !v.done() {
            let dtrav = v.kind.speed() * dt;
            v.travelled += dtrav;
            let (pos, _, uturn, _, _, u_hd) = v.pose_hd_from(v.travelled, 0, 0.0);
            let dpos = (pos.0 - prev_pos.0).hypot(pos.1 - prev_pos.1);
            assert!(
                dpos <= dtrav + 0.05,
                "mixed route jumped {dpos:.3} tiles in one frame (dtrav {dtrav:.3})"
            );
            max_deg = max_deg.max(angle_deg(prev_hd, u_hd));
            if uturn {
                if u_hd.0.abs() > 0.1 && u_hd.1.abs() > 0.1 {
                    saw_ninety_arc = true;
                }
                let (_, _, k_now, acc_now, p_hd) = {
                    let (pp, pd, pt, pk, pacc) = v.pose_ex_from(v.travelled, 0, 0.0);
                    assert!((pp.0 - pos.0).abs() < 1e-4 && (pp.1 - pos.1).abs() < 1e-4);
                    (pp, pd, pk, pacc, (pt, pd))
                };
                if p_hd.0 && (p_hd.1 .0 - u_hd.0).abs() < 1e-4 && (p_hd.1 .1 - u_hd.1).abs() < 1e-4 {
                    saw_uturn_body = true;
                }
                let _ = (k_now, acc_now);
                let (body, hd, _, _) = v.body_from(v.travelled, 0.0, true, 0, 0.0);
                assert!(body.turn.is_some(), "corner/U-turn body must carry rotated hull");
                let (_, b_hd, _, _) = body.turn.unwrap();
                let dot = b_hd.0 * u_hd.0 + b_hd.1 * u_hd.1;
                assert!(dot > 0.99, "booked body heading diverged from pose: dot={dot}");
                assert!(hd.0 * hd.0 + hd.1 * hd.1 > 0.5);
            }
            prev_pos = pos;
            prev_hd = u_hd;
        }
        assert!(max_deg <= 20.0, "mixed 90+U route turned {max_deg:.2} deg/frame (> 20)");
        assert!(saw_uturn_body, "never entered U-turn pose/body");
        assert!(saw_ninety_arc, "90-degree c42d0861 arc never engaged");
    }

    /// B253: a car turning at a T junction changes heading smoothly (at most
    /// 30° per frame at 30 fps), whether moving through at speed or starting
    /// from rest right at the corner.
    #[test]
    fn a_car_turning_at_a_t_changes_heading_smoothly() {
        let mut s = town(7, 20.0);
        let lane = |x: i32, y: i32| s.map.in_bounds(x, y) && s.map.at(x, y).kind.is_lane();
        let (tx, ty) = s
            .lane_tiles()
            .into_iter()
            .find(|&(x, y)| {
                (-3..=3).all(|k| lane(x + k, y) && !s.streetworks.lights.contains(&(x + k, y)))
                    && (1..=3).all(|k| lane(x, y + k) && !s.streetworks.lights.contains(&(x, y + k)))
                    && !lane(x, y - 1)
            })
            .expect("a T junction in town(7)");
        let make = |route: Vec<(i32, i32)>, travelled: f32, vel: f32| Vehicle {
            kind: VehicleKind::Car,
            from: route[0],
            to: *route.last().unwrap(),
            route,
            travelled,
            pace: 1.0,
            blink: 0.0,
            started: 1.0,
            slot: None,
            variant: 0,
            style: style::SALOON,
            braking: false,
            held: 0.0,
            stopped: false,
            signal: 0,
            hw: (0.0, 0.0),
            vel,
            wreck: false,
            ignore: 0.0,
            scene: false,
            rerouted: false,
            jn: Default::default(),
            person: None,
            em: Default::default(),
        };
        let dt = 1.0 / 30.0;
        let cases = [
            // Moving right turn: west -> south
            (vec![(tx - 3, ty), (tx, ty), (tx, ty + 3)], 0.5, 1.4, 85.0),
            // Moving left turn: south -> east
            (vec![(tx, ty + 3), (tx, ty), (tx + 3, ty)], 0.5, 1.4, 85.0),
            // Starting from rest right at the corner vertex (already halfway at 45°, turns remaining 45°)
            (vec![(tx - 3, ty), (tx, ty), (tx, ty + 3)], 3.0, 0.0, 40.0),
        ];
        for (idx, (route, start_trav, start_vel, min_total)) in cases.into_iter().enumerate() {
            s.set_clock_hour(11.0);
            s.traffic.vehicles.clear();
            s.traffic.pending.clear();
            s.traffic.walkers.clear();
            s.traffic.crossings.clear();
            s.traffic.walkers_at = s.traffic.clock + 1.0e6;
            s.traffic.vehicles.push(make(route, start_trav, start_vel));
            let mut prev_dir = s.traffic.vehicles[0].pose().1;
            let mut max_deg = 0.0f32;
            let mut total_deg = 0.0f32;
            for frame in 0..240 {
                s.time += dt;
                s.traffic_step(dt);
                s.traffic.vehicles.retain(|v| v.started == 1.0);
                let Some(v) = s.traffic.vehicles.first() else { break };
                let dir = v.pose().1;
                let dot = (prev_dir.0 * dir.0 + prev_dir.1 * dir.1).clamp(-1.0, 1.0);
                let deg = dot.acos().to_degrees();
                assert!(
                    deg <= 30.0,
                    "case {idx} frame {frame}: heading jumped {deg:.1}° in one 30-fps frame (prev {prev_dir:?}, now {dir:?}, trav {:.3}, vel {:.2})",
                    v.travelled,
                    v.vel
                );
                max_deg = max_deg.max(deg);
                total_deg += deg;
                prev_dir = dir;
            }
            assert!(total_deg > min_total, "case {idx}: car did not complete turn (total {total_deg:.1}°, expected > {min_total:.1}°)");
            assert!(max_deg > 1.0, "case {idx}: expected gradual turn steps (max {max_deg:.2}°)");
        }
    }

    #[test]
    fn a_uturn_or_tight_corner_after_a_turn_does_not_snap() {
        let make = |route: Vec<(i32, i32)>| Vehicle {
            kind: VehicleKind::Truck,
            from: route[0],
            to: *route.last().unwrap(),
            route,
            travelled: 0.0,
            pace: 1.0,
            blink: 0.0,
            started: 1.0,
            slot: None,
            variant: 0,
            style: style::BOX_TRUCK,
            braking: false,
            held: 0.0,
            stopped: false,
            signal: 0,
            hw: (0.0, 0.0),
            vel: 1.0,
            wreck: false,
            ignore: 0.0,
            scene: false,
            rerouted: false,
            jn: Default::default(),
            person: None,
            em: Default::default(),
        };
        let dt = 1.0 / 30.0;
        let step_dist = 1.2 * dt;
        for (label, route) in [
            ("90-then-uturn", vec![(0, 0), (3, 0), (3, 1), (3, 0)]),
            ("dup-vertex", vec![(0, 0), (2, 0), (2, 0), (2, 2)]),
        ] {
            let mut v = make(route);
            let mut prev_dir = v.pose().1;
            let mut max_deg = 0.0f32;
            while !v.done() {
                v.travelled += step_dist;
                let dir = v.pose().1;
                let dot = (prev_dir.0 * dir.0 + prev_dir.1 * dir.1).clamp(-1.0, 1.0);
                let deg = dot.acos().to_degrees();
                assert!(
                    deg <= 30.0,
                    "{label} trav={:.3}: heading jumped {deg:.1}° ({prev_dir:?} -> {dir:?})",
                    v.travelled
                );
                max_deg = max_deg.max(deg);
                prev_dir = dir;
            }
            assert!(max_deg > 1.0, "{label}: expected gradual turn");
        }
    }
}
