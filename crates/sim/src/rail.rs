//! Rail, trams, boats and planes (B31, M7 rest).
//!
//! All of it is **placeholders with real mechanics**: a rail line planned over
//! the terrain (graded, bridged, connected), a station and a yard, passenger and
//! freight trains on a timetable, trams on the main avenue from the city era,
//! boats on the nearest water, a marina on a coast and a container port once the
//! city era arrives — plus planes crossing the sky band.
//!
//! Everything is data the renderer draws; nothing here knows about pixels. As
//! with traffic, the sim is a pure function of `(seed, time)`: planning happens
//! once, at the era that unlocks it, and the movers are derived from the clock.

use map::{Kind, WaterKind};

use crate::{flights, transit, District, Era, Sim};

/// A moving thing on a fixed route (a train, a tram, a boat, a plane).
#[derive(Clone, Debug)]
pub struct Mover {
    pub kind: MoverKind,
    /// The tiles (or sky positions for a plane) it travels through.
    pub route: Vec<(i32, i32)>,
    /// Distance along the route, in tiles.
    pub travelled: f32,
    /// Tiles per second.
    pub speed: f32,
    /// Runs back along the route when it reaches the end (trams, boats, planes).
    pub shuttle: bool,
    /// Heading back? Only meaningful with `shuttle`.
    pub back: bool,
    /// How many trailing units follow (train cars, tram cars).
    pub cars: u8,
    /// Height above the ground, in pixels (planes).
    pub lift: i32,
    /// Seconds still standing at a stop (B31b: trams call at tram stops, trains
    /// at the station). While this is positive the mover does not advance.
    pub dwell: f32,
    /// Seconds before this mover may call at a stop again, so it does not get
    /// stuck on one.
    pub cooldown: f32,
    /// Which set this is (B58): 0 = diesel passenger, 1 = electric passenger,
    /// 2 = freight with mixed wagons. Trams, buses and boats leave it 0.
    pub set: u8,
    /// Which bus line (index into `rail.bus_lines`), so a bus calls at its own
    /// stops and not at another line's.
    pub line: u8,
    /// Aircraft: 0 = taxi out and take off, 1 = land and taxi in.
    pub mode: u8,
    /// B254: a boat's open-water turnaround flags ([`BOAT_START_WIDE`] etc.);
    /// 0 for everything else.
    pub turn: u8,
    /// A continuous phase for a mover that cycles in place (a crane's trolley,
    /// 0..1 out and back). Everything that travels along a route leaves it 0.
    pub phase: f32,
    /// B188: a train's fleet set on this run (its engine, cars, wear and
    /// livery, and where it will fail if it does). Default for everything else.
    pub stock: crate::fleet::Stock,
}

impl Mover {
    pub fn route_len(&self) -> f32 {
        self.route
            .windows(2)
            .map(|w| ((w[1].0 - w[0].0).abs() + (w[1].1 - w[0].1).abs()) as f32)
            .sum::<f32>()
            .max(0.1)
    }

    /// Position and heading at `travelled` (or the way back).
    pub fn pose(&self) -> ((f32, f32), (f32, f32)) {
        self.pose_at(self.travelled)
    }

    /// Position and heading at another distance along the route.
    pub fn pose_at(&self, travelled: f32) -> ((f32, f32), (f32, f32)) {
        self.pose_core(travelled, true)
    }

    /// `exact` gives a zero for a zero step (`f32::signum(0.0)` is 1, which
    /// turns a straight run along y into a diagonal heading).
    fn pose_core(&self, travelled: f32, exact: bool) -> ((f32, f32), (f32, f32)) {
        // (B307: an aircraft's drawn path is B126 r2's own smoothing,
        // `airmotion::attitude`, over the plain route: B254's aircraft arm is
        // superseded, as its handback expected.)
        if matches!(
            self.kind,
            MoverKind::Boat
                | MoverKind::Ferry
                | MoverKind::Ship
                | MoverKind::Bus
        ) && self.route.len() >= 2
        {
            return self.smooth_pose(travelled);
        }
        let sg = |v: f32| if exact && v == 0.0 { 0.0 } else { v.signum() };
        let len = self.route_len();
        // B98: a mover that does not shuttle stops at the end of its route (a
        // train's tail is still on the line while the head is past the last
        // tile); it used to wrap round to the start.
        let mut d = if self.shuttle {
            travelled.rem_euclid(len * 2.0)
        } else {
            travelled.clamp(0.0, len)
        };
        let reversed = self.shuttle && d > len;
        if reversed {
            d = len * 2.0 - d;
        }
        let mut acc = 0.0f32;
        for w in self.route.windows(2) {
            let (ax, ay) = (w[0].0 as f32, w[0].1 as f32);
            let (bx, by) = (w[1].0 as f32, w[1].1 as f32);
            let seg = (bx - ax).abs() + (by - ay).abs();
            if d <= acc + seg || seg <= f32::EPSILON {
                let t = ((d - acc) / seg.max(f32::EPSILON)).clamp(0.0, 1.0);
                let mut dir = (sg(bx - ax), sg(by - ay));
                if reversed {
                    dir = (-dir.0, -dir.1);
                }
                return ((ax + (bx - ax) * t + 0.5, ay + (by - ay) * t + 0.5), dir);
            }
            acc += seg;
        }
        let last = *self.route.last().unwrap_or(&(0, 0));
        (
            (last.0 as f32 + 0.5, last.1 as f32 + 0.5),
            (if reversed { -1.0 } else { 1.0 }, 0.0),
        )
    }

    /// B254: smooth turning pose for boats, aircraft, and buses. Corners along the route
    /// follow circular fillets of real turning radius, and shuttle boat ends
    /// swing round a smooth turnaround arc instead of flipping 180° in one frame.
    fn smooth_pose(&self, travelled: f32) -> ((f32, f32), (f32, f32)) {
        #[derive(Clone, Copy)]
        struct Seg {
            a: (f32, f32),
            b: (f32, f32),
            u: (f32, f32),
            len: f32,
            start_d: f32,
        }
        let mut segs: Vec<Seg> = Vec::with_capacity(self.route.len());
        let mut total_len = 0.0f32;
        for w in self.route.windows(2) {
            let dx = (w[1].0 - w[0].0) as f32;
            let dy = (w[1].1 - w[0].1) as f32;
            let manhattan = dx.abs() + dy.abs();
            if manhattan <= f32::EPSILON {
                continue;
            }
            let euclid = (dx * dx + dy * dy).sqrt();
            let u = (dx / euclid, dy / euclid);
            let a = (w[0].0 as f32 + 0.5, w[0].1 as f32 + 0.5);
            let b = (w[1].0 as f32 + 0.5, w[1].1 as f32 + 0.5);
            if let Some(prev) = segs.last_mut() {
                if (prev.u.0 - u.0).abs() < 1e-3 && (prev.u.1 - u.1).abs() < 1e-3 {
                    prev.b = b;
                    prev.len += manhattan;
                    total_len += manhattan;
                    continue;
                }
            }
            segs.push(Seg {
                a,
                b,
                u,
                len: manhattan,
                start_d: total_len,
            });
            total_len += manhattan;
        }
        if segs.is_empty() {
            let p = self.route.first().copied().unwrap_or((0, 0));
            return ((p.0 as f32 + 0.5, p.1 as f32 + 0.5), (1.0, 0.0));
        }

        let is_boat = matches!(self.kind, MoverKind::Boat | MoverKind::Ferry | MoverKind::Ship);
        let first_seg = segs[0];
        let last_seg = *segs.last().unwrap();

        // Turnaround parameters at each end of a shuttle boat's loop.
        let end_params = |seg_len: f32, wide: bool| -> (bool, f32, f32, f32) {
            if !self.shuttle || !is_boat {
                return (false, 0.0, 0.0, 0.0);
            }
            if wide && seg_len >= 1.5 {
                let scale = (seg_len / 1.8).min(1.0);
                let b_in = 0.45 * scale;
                let b_out = 1.39514 * scale;
                (true, scale, b_in, b_out)
            } else {
                let b = 0.85f32.min(0.45 * seg_len);
                (false, b, b, b)
            }
        };
        let start_wide_req = self.turn & BOAT_START_WIDE != 0;
        let end_wide_req = self.turn & BOAT_END_WIDE != 0;
        let (start_wide, start_scale, start_bin, start_bout) = if self.turn & BOAT_START_BERTH != 0 {
            // B307: made fast at its berth, it turns there (B215 r2) and
            // leaves straight out.
            (false, 0.0, -1.0, -1.0)
        } else {
            end_params(first_seg.len, start_wide_req)
        };
        let (end_wide, end_scale, end_bin, end_bout) = end_params(last_seg.len, end_wide_req);

        // Check whether `travelled` falls inside either shuttle turnaround zone.
        if self.shuttle && is_boat {
            let d_cyc = travelled.rem_euclid(2.0 * total_len);
            if d_cyc >= total_len - end_bin && d_cyc <= total_len + end_bout {
                let s = -1.0 + 2.0 * (d_cyc - (total_len - end_bin)) / (end_bin + end_bout).max(1e-4);
                let sign = if self.turn & BOAT_END_NEG != 0 { -1.0 } else { 1.0 };
                return if end_wide {
                    wide_uturn_pose(last_seg.b, last_seg.u, sign, s, end_scale)
                } else {
                    sym_uturn_pose(last_seg.b, last_seg.u, sign, s, end_scale, 0.0)
                };
            }
            let d_from_start = if d_cyc > total_len {
                d_cyc - 2.0 * total_len
            } else {
                d_cyc
            };
            if d_from_start >= -start_bin && d_from_start <= start_bout {
                let s = -1.0 + 2.0 * (d_from_start + start_bin) / (start_bin + start_bout).max(1e-4);
                let sign = if self.back { -1.0 } else { 1.0 };
                let u_in = (-first_seg.u.0, -first_seg.u.1);
                return if start_wide {
                    wide_uturn_pose(first_seg.a, u_in, sign, s, start_scale)
                } else {
                    sym_uturn_pose(first_seg.a, u_in, sign, s, start_scale, 0.0)
                };
            }
        }

        // Otherwise map onto forward distance `d` in [0, total_len].
        let (d, reversed) = if self.shuttle {
            let dc = travelled.rem_euclid(total_len * 2.0);
            if dc > total_len {
                (total_len * 2.0 - dc, true)
            } else {
                (dc, false)
            }
        } else {
            (travelled.clamp(0.0, total_len), false)
        };

        // Trim radii for internal corners, budgeted so adjacent corners never overlap
        // and never overlap the shuttle end turnarounds.
        let r_want = match self.kind {
            MoverKind::Aircraft => 0.95f32,
            MoverKind::Bus => 0.85f32,
            _ => 0.80f32,
        };
        let n = segs.len();
        let mut trim = vec![0.0f32; n + 1];
        for i in 1..n {
            let u0 = segs[i - 1].u;
            let u1 = segs[i].u;
            if (u0.0 - u1.0).abs() > 1e-3 || (u0.1 - u1.1).abs() > 1e-3 {
                trim[i] = r_want;
            }
        }
        for k in 0..n {
            let res_a = if k == 0 { start_bout } else { 0.0 };
            let res_b = if k + 1 == n { end_bout } else { 0.0 };
            let avail = (segs[k].len - res_a - res_b).max(0.0) * 0.96;
            let sum = trim[k] + trim[k + 1];
            if sum > avail && sum > 1e-5 {
                let f = avail / sum;
                trim[k] *= f;
                trim[k + 1] *= f;
            }
        }

        // Check internal corner fillets first.
        for i in 1..n {
            let r = trim[i];
            if r <= 1e-4 {
                continue;
            }
            let vc = segs[i].start_d;
            if d >= vc - r && d <= vc + r {
                let s = -1.0 + 2.0 * (d - (vc - r)) / (2.0 * r);
                let u0 = segs[i - 1].u;
                let u1 = segs[i].u;
                let dot = u0.0 * u1.0 + u0.1 * u1.1;
                let (pos, mut dir) = if dot < -0.5 {
                    sym_uturn_pose(segs[i].a, u0, 1.0, s, r, 0.0)
                } else {
                    // Quarter-circle (or general circular) fillet from P0 to P1.
                    let theta = (s + 1.0) * 0.5 * std::f32::consts::FRAC_PI_2;
                    let (st, ct) = (theta.sin(), theta.cos());
                    let p0 = (segs[i].a.0 - u0.0 * r, segs[i].a.1 - u0.1 * r);
                    let pos = (
                        p0.0 + u0.0 * (r * st) + u1.0 * (r * (1.0 - ct)),
                        p0.1 + u0.1 * (r * st) + u1.1 * (r * (1.0 - ct)),
                    );
                    let dx = u0.0 * ct + u1.0 * st;
                    let dy = u0.1 * ct + u1.1 * st;
                    let dn = (dx * dx + dy * dy).sqrt().max(1e-4);
                    (pos, (dx / dn, dy / dn))
                };
                if reversed {
                    dir = (-dir.0, -dir.1);
                }
                return (pos, dir);
            }
        }

        // Straight segment body.
        for seg in &segs {
            if d <= seg.start_d + seg.len || (seg.start_d + seg.len - total_len).abs() < 1e-4 {
                let t = ((d - seg.start_d) / seg.len.max(1e-4)).clamp(0.0, 1.0);
                let pos = (
                    seg.a.0 + (seg.b.0 - seg.a.0) * t,
                    seg.a.1 + (seg.b.1 - seg.a.1) * t,
                );
                let dir = if reversed {
                    (-seg.u.0, -seg.u.1)
                } else {
                    seg.u
                };
                return (pos, dir);
            }
        }
        let dir = if reversed {
            (-last_seg.u.0, -last_seg.u.1)
        } else {
            last_seg.u
        };
        (last_seg.b, dir)
    }

    /// B79 (D91): a boat's pose with its lane: `cooldown` carries the sideways
    /// offset in tiles (boats never use the cooldown for anything else), applied
    /// across the heading, smoothed round corners.
    pub fn boat_pose(&self) -> ((f32, f32), (f32, f32)) {
        if !matches!(self.kind, MoverKind::Boat | MoverKind::Ferry | MoverKind::Ship) {
            return self.pose();
        }
        self.boat_pose_at(self.travelled, self.cooldown)
    }

    /// The same for another distance along the route and another lane offset
    /// (what a boat would do if it moved: the collision check asks first).
    pub fn boat_pose_at(&self, travelled: f32, off: f32) -> ((f32, f32), (f32, f32)) {
        let ((x, y), dir) = self.pose_core(travelled, true);
        // B215 r2: a boat turns on an arc, not on the spot: within a tile of a
        // corner it follows a curve through the corner tile, and its lane lies
        // along the arc's own normal. On a tight arc the lane eases towards
        // the middle at the apex, so the hull's turning radius stays above a
        // third of a tile (a boat on the inside lane used to pivot). Trams and
        // buses (which also ask for the exact heading) keep their corners.
        if matches!(self.kind, MoverKind::Boat | MoverKind::Ferry | MoverKind::Ship) {
            if let Some(((cx, cy), h, r, t)) = self.round_corner_full(travelled) {
                if off == 0.0 {
                    return ((cx, cy), dir);
                }
                let cap = (r - 0.35).max(0.1);
                let ease = (1.0 - cap / off.abs()).max(0.0) * (std::f32::consts::PI * t).sin().powi(2);
                let o = off * (1.0 - ease);
                return ((cx - h.1 * o, cy + h.0 * o), dir);
            }
        }
        if off == 0.0 {
            return ((x, y), dir);
        }
        let perp = |d: (f32, f32)| {
            let n = (d.0 * d.0 + d.1 * d.1).sqrt().max(1e-3);
            (-d.1 / n, d.0 / n)
        };
        if matches!(self.kind, MoverKind::Boat | MoverKind::Ferry | MoverKind::Ship) {
            let (px, py) = perp(dir);
            return ((x + px * off, y + py * off), dir);
        }
        let (a, b) = (perp(self.pose_core(travelled - 0.6, true).1), perp(self.pose_core(travelled + 0.6, true).1));
        let (mut px, mut py) = (a.0 + b.0, a.1 + b.1);
        let n = (px * px + py * py).sqrt();
        if n < 0.3 {
            (px, py) = perp(dir);
        } else {
            px /= n;
            py /= n;
        }
        ((x + px * off, y + py * off), dir)
    }

    /// B202/D182: a tram keeps to its own track of the double-track avenue:
    /// this far to one side of its heading (so the two ways never share a
    /// rail), merging to the middle over the last tile of either end, where the
    /// crossover is. Everything else runs on its route's centre line.
    pub fn tram_off(&self, travelled: f32) -> f32 {
        if self.kind != MoverKind::Tram {
            return 0.0;
        }
        let len = self.route_len();
        let mut d = travelled.rem_euclid(len * 2.0);
        if d > len {
            d = len * 2.0 - d;
        }
        TRAM_TRACK * d.min(len - d).clamp(0.0, 1.0)
    }

    /// A tram's pose on its own track (see [`Mover::tram_off`]).
    #[inline]
    pub fn tram_pose_at(&self, travelled: f32) -> ((f32, f32), (f32, f32)) {
        self.boat_pose_at(travelled, self.tram_off(travelled))
    }

    /// The ground in front of a train's engine at `travelled` (it waits for a
    /// car standing there), and its heading. B273: by the exact heading: in
    /// `pose_at` a run along y reads as a diagonal one.
    pub(crate) fn head_box(&self, travelled: f32) -> (crate::collide::Aabb, (f32, f32)) {
        let ((x, y), dir) = self.pose_core(travelled, true);
        let b = if dir.0.abs() >= dir.1.abs() {
            crate::collide::Aabb::around(x, y, 0.5, 0.2)
        } else {
            crate::collide::Aabb::around(x, y, 0.2, 0.5)
        };
        (b, dir)
    }

    /// B215 r2: the heading along the boat's own lane (offset `off`): the way
    /// its hull actually moves, which on an inside or outside lane through a
    /// corner is not the centre line's tangent.
    pub fn boat_heading_off(&self, travelled: f32, off: f32) -> (f32, f32) {
        let base = self.boat_heading_at(travelled);
        if off == 0.0 {
            return base;
        }
        let len = self.route_len();
        let d = travelled.rem_euclid(len * 2.0);
        let e = 0.04;
        // Not across a turn-round at the ends.
        if d < e || (d - len).abs() < e || (len * 2.0 - d) < e {
            return base;
        }
        let a = self.boat_pose_at(travelled - e, off).0;
        let b = self.boat_pose_at(travelled + e, off).0;
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let n = (dx * dx + dy * dy).sqrt();
        if n < 1e-4 {
            return base;
        }
        (dx / n, dy / n)
    }

    /// B215 r2: the boat's heading as a continuous unit vector: the route's
    /// own heading, turning smoothly through each corner (the same arc the
    /// position follows), not the four-way flip of [`Mover::pose`].
    pub fn boat_heading_at(&self, travelled: f32) -> (f32, f32) {
        match self.round_corner(travelled) {
            Some((_, h)) => h,
            None => self.pose_core(travelled, true).1,
        }
    }

    /// Within a tile (or half the shorter leg) of a corner of the route:
    /// the point on the quadratic arc from the incoming edge to the outgoing
    /// edge through the corner (it stays inside the corner tile), and its unit
    /// tangent in the direction of travel. None on a straight stretch.
    fn round_corner(&self, travelled: f32) -> Option<((f32, f32), (f32, f32))> {
        self.round_corner_full(travelled).map(|(p, h, _, _)| (p, h))
    }

    /// [`Mover::round_corner`] with the arc's size `r` and where along it the
    /// boat is (`t` 0..1).
    fn round_corner_full(&self, travelled: f32) -> Option<((f32, f32), (f32, f32), f32, f32)> {
        if self.route.len() < 3 {
            return None;
        }
        let len = self.route_len();
        let mut d = if self.shuttle { travelled.rem_euclid(len * 2.0) } else { travelled.clamp(0.0, len) };
        let reversed = self.shuttle && d > len;
        if reversed {
            d = len * 2.0 - d;
        }
        let mut acc = 0.0f32;
        for k in 1..self.route.len() - 1 {
            let (a, c, b) = (self.route[k - 1], self.route[k], self.route[k + 1]);
            let seg_in = ((c.0 - a.0).abs() + (c.1 - a.1).abs()) as f32;
            let seg_out = ((b.0 - c.0).abs() + (b.1 - c.1).abs()) as f32;
            acc += seg_in;
            if seg_in <= 0.0 || seg_out <= 0.0 {
                continue;
            }
            // Up to a tile: the arc from a tile back along the way in to a
            // tile along the way out never leaves the three route tiles (it
            // misses the inside diagonal tile), so it never touches land the
            // route does not.
            let r = 1.0f32.min(seg_in * 0.5).min(seg_out * 0.5);
            let u = d - acc;
            if u < -r || u > r {
                continue;
            }
            let din = (((c.0 - a.0).signum()) as f32, ((c.1 - a.1).signum()) as f32);
            let dout = (((b.0 - c.0).signum()) as f32, ((b.1 - c.1).signum()) as f32);
            if din == dout {
                return None;
            }
            let t = (u + r) / (2.0 * r);
            let (cx, cy) = (c.0 as f32 + 0.5, c.1 as f32 + 0.5);
            let p0 = (cx - din.0 * r, cy - din.1 * r);
            let p2 = (cx + dout.0 * r, cy + dout.1 * r);
            let (w0, w1, w2) = ((1.0 - t) * (1.0 - t), 2.0 * t * (1.0 - t), t * t);
            let pos = (w0 * p0.0 + w1 * cx + w2 * p2.0, w0 * p0.1 + w1 * cy + w2 * p2.1);
            let mut h = ((1.0 - t) * din.0 + t * dout.0, (1.0 - t) * din.1 + t * dout.1);
            let n = (h.0 * h.0 + h.1 * h.1).sqrt().max(1e-4);
            h = (h.0 / n, h.1 / n);
            if reversed {
                h = (-h.0, -h.1);
            }
            return Some((pos, h, r, t));
        }
        None
    }

    /// A trailing car's position: `back` tiles behind along the same route.
    pub fn car_pose(&self, back: f32) -> (f32, f32) {
        let mut m = self.clone();
        m.travelled = (self.travelled - back).max(0.0);
        m.pose().0
    }

    pub fn tile(&self) -> (i32, i32) {
        let (p, _) = self.pose();
        (p.0.floor() as i32, p.1.floor() as i32)
    }
}

/// B254: bit flags in `Mover::turn` for boat turnaround arcs in open water.
pub const BOAT_START_WIDE: u8 = 0x08;
pub const BOAT_END_WIDE: u8 = 0x10;
pub const BOAT_END_NEG: u8 = 0x20;
/// B307: the route's start is a berth where the boat lies alongside with
/// others beside it (a big ship and its tug and pilot boat, B215 r2): no
/// turnaround is swept there.
pub const BOAT_START_BERTH: u8 = 0x40;

/// B254: wide one-sided P-turn arc (`s` in -1..1) from `B - u_in * b_in`
/// swinging out onto `side * perp(u_in)` by up to `0.55 * scale` tiles and
/// returning onto `B - u_in * b_out` heading `-u_in`.
pub(crate) fn wide_uturn_pose(
    vertex: (f32, f32),
    u_in: (f32, f32),
    side: f32,
    s: f32,
    scale: f32,
) -> ((f32, f32), (f32, f32)) {
    use std::f32::consts::PI;
    let s = s.clamp(-1.0, 1.0);
    let c = 1.0f32 / 7.0;
    let alpha = PI / 3.0;
    let k1 = (PI + alpha) / (1.0 + c);
    let k2 = alpha / (1.0 - c);
    let b_in = 0.45 * scale;
    let (theta, u_off, n_off) = if s <= c {
        let th = (s + 1.0) * k1;
        (
            th,
            -b_in + scale * th.sin() / k1,
            scale * (1.0 - th.cos()) / k1,
        )
    } else {
        let th_c = PI + alpha;
        let th = th_c - (s - c) * k2;
        let u_c = -b_in + scale * th_c.sin() / k1;
        let n_c = scale * (1.0 - th_c.cos()) / k1;
        (
            th,
            u_c + scale * (th_c.sin() - th.sin()) / k2,
            n_c + scale * (th.cos() - th_c.cos()) / k2,
        )
    };
    let n_vec = (-u_in.1 * side, u_in.0 * side);
    let pos = (
        vertex.0 + u_in.0 * u_off + n_vec.0 * n_off,
        vertex.1 + u_in.1 * u_off + n_vec.1 * n_off,
    );
    let (ct, st) = (theta.cos(), theta.sin());
    let dir = (
        u_in.0 * ct + n_vec.0 * st,
        u_in.1 * ct + n_vec.1 * st,
    );
    (pos, dir)
}

/// B254: symmetric 180-degree turnaround (`s` in -1..1) centred on `vertex`
/// (`u_off(±1) = -b`, `u_off(0) = 0`). Uses a 3-arc constant-angular-velocity
/// curve solved for `lat(-1) = +lane_off`, `lat(+1) = -lane_off` (when
/// `lane_off == 0`, `lat(±1) = 0`, staying within `~0.21 * b` laterally).
pub(crate) fn sym_uturn_pose(
    vertex: (f32, f32),
    u_in: (f32, f32),
    side: f32,
    s: f32,
    b: f32,
    lane_off: f32,
) -> ((f32, f32), (f32, f32)) {
    use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI};
    let s = s.clamp(-1.0, 1.0);
    let alpha = FRAC_PI_4;
    const A: f32 = 0.3729232; // (1 - cos(pi/4)) / (pi/4)
    const B: f32 = 0.3001054; // cos(pi/4) / (3*pi/4)
    const S1: f32 = 0.9003163; // sin(pi/4) / (pi/4)
    const S2: f32 = 0.7245229; // (1 + sin(pi/4)) / (3*pi/4)
    // `n_vec = side * rn` where `rn = (-u_in.1, u_in.0)`, so `+lane_off * rn`
    // corresponds to `lane_off * side` along `n_vec`.
    let lat_ratio = (lane_off / b.max(1e-4)).clamp(0.0, 0.45);
    let c = ((A + lat_ratio * S1) / (A + B - lat_ratio * (S2 - S1))).clamp(0.554097, 0.92);
    let k1 = alpha / (1.0 - c);
    let k2 = (FRAC_PI_2 + alpha) / c;
    let step = b / ((1.0 - c) * S1 + c * S2);
    let n_start = lane_off * side;
    let u_c = -b + step * alpha.sin() / k1;
    let n_c = n_start + step * (alpha.cos() - 1.0) / k1;
    let (theta, u_off, n_off) = if s <= -c {
        let th = -k1 * (s + 1.0);
        (
            th,
            -b + step * (-th).sin() / k1,
            n_start + step * (th.cos() - 1.0) / k1,
        )
    } else if s <= c {
        let th = FRAC_PI_2 + k2 * s;
        let base_th = -alpha;
        (
            th,
            u_c + step * (th.sin() - base_th.sin()) / k2,
            n_c + step * (base_th.cos() - th.cos()) / k2,
        )
    } else {
        let th = PI + k1 * (1.0 - s);
        let n_end = -n_start;
        (
            th,
            -b - step * th.sin() / k1,
            n_end + step * (th.cos() + 1.0) / k1,
        )
    };
    let n_vec = (-u_in.1 * side, u_in.0 * side);
    let pos = (
        vertex.0 + u_in.0 * u_off + n_vec.0 * n_off,
        vertex.1 + u_in.1 * u_off + n_vec.1 * n_off,
    );
    let (ct, st) = (theta.cos(), theta.sin());
    let dir = (
        u_in.0 * ct + n_vec.0 * st,
        u_in.1 * ct + n_vec.1 * st,
    );
    (pos, dir)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MoverKind {
    /// A locomotive (the trailing units are `cars` wagons).
    Train,
    Tram,
    Boat,
    /// A container ship at the port quay (B31b).
    Ship,
    /// A plane crossing the sky band.
    Plane,
    /// A bus on its line (B58): calls at its stops and waits.
    Bus,
    /// A harbour ferry, shuttling between the piers.
    Ferry,
    /// An aircraft on the airport's runway and taxiway: taxi, take-off, landing.
    Aircraft,
    /// A container crane's trolley: `travelled` is its cycle, 0..1 out and back.
    Crane,
}

/// B202: a tram's folded place on its shuttle (0..len) and whether it runs
/// forward along the route.
fn tram_fold(travelled: f32, len: f32) -> (f32, bool) {
    let d = travelled.rem_euclid(len * 2.0);
    if d > len { (len * 2.0 - d, false) } else { (d, true) }
}

/// How much of the line at either end is the crossover (`Mover::tram_off`)
/// plus a tram's length: one tram at a time in there.
const TRAM_END: f32 = 2.4;
/// A tram's length and the gap it keeps to the one ahead on the same track.
const TRAM_GAP: f32 = 2.2;

/// B202/D182: block working on the tram avenue. A tram waits (a) before an end
/// of the line while another tram is in that end's crossover, and (b) behind a
/// tram ahead of it on its own track closer than a length and a gap. Trams
/// never run through each other.
fn tram_must_wait(me: usize, now: f32, next: f32, len: f32, trams: &[(usize, f32, bool, f32)]) -> bool {
    let (p0, fwd) = tram_fold(now, len);
    let (p1, _) = tram_fold(next, len);
    let zone = |p: f32| if p < TRAM_END { 1 } else if p > len - TRAM_END { 2 } else { 0 };
    let entering = zone(p1) != 0 && zone(p1) != zone(p0);
    trams.iter().any(|&(i, p, f, _)| {
        if i == me {
            return false;
        }
        if entering && zone(p) == zone(p1) {
            return true;
        }
        // Ahead on the same track: same way, and in front by less than the gap.
        let ahead = if fwd { p - p0 } else { p0 - p };
        // (Two level with each other, from an old save: the later one waits.)
        f == fwd && (ahead > 0.0 || (ahead.abs() < 1e-3 && i < me)) && ahead < TRAM_GAP
    })
}

/// B202: how far each track of the tram avenue lies from its centre line.
pub const TRAM_TRACK: f32 = 0.17;

/// A rectangle on the map (the port, the marina, the yard).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Zone {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Zone {
    pub fn centre(&self) -> (i32, i32) {
        (self.x + self.w / 2, self.y + self.h / 2)
    }
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
}

/// Everything about rail and water traffic.
#[derive(Default)]
pub struct Rail {
    /// The main line, in order from one end to the other.
    pub line: Vec<(i32, i32)>,
    /// The second track of a double-track railway (city era): a parallel line on
    /// the side away from the platform, so trains pass each other at the
    /// station (B58).
    pub twin: Vec<(i32, i32)>,
    /// The tram line (the main avenue), from the city era.
    pub tram_line: Vec<(i32, i32)>,
    /// Tram stops along it (B31b).
    pub tram_stops: Vec<(i32, i32)>,
    /// Which side of the street each tram stop's shelter stands on (0..3, as the
    /// platform's side flag; B58).
    pub tram_stop_sides: Vec<u8>,
    pub movers: Vec<Mover>,
    /// The track tile where trains stop (on the line).
    pub station: Option<(i32, i32)>,
    /// The platform beside it: (x, y, side) where side 0/1 = +x/-x and 2/3 =
    /// +y/-y from the station tile (B31b: the platform runs parallel to the
    /// track instead of sitting on it).
    pub station_platform: Option<(i32, i32, u8)>,
    /// The station the city built: a halt, a town station or a terminal, with
    /// its building, its platforms and the canopy over them (B58).
    pub station_build: Option<StationBuild>,
    /// Freight-yard sidings (B58): short tracks inside the yard.
    pub sidings: Vec<(i32, i32)>,
    /// Wagons standing in the yard: (tile, wagon kind 0..3).
    pub parked_wagons: Vec<((i32, i32), u8)>,
    /// Overhead catenary (B58): exposed for the era system (B49) to drive.
    pub electrified: bool,
    /// Bus lines, their stops and the depot (B58).
    pub bus_lines: Vec<transit::BusLine>,
    pub depot: Option<Zone>,
    /// The subway (B58), from the metropolis era.
    pub subway: Option<transit::Subway>,
    /// Sim time the metro era began: the anchor of the subway works, and the
    /// only transit time that has to survive a save.
    pub metro_at: Option<f64>,
    /// When each search last ran and found nothing: a planner that fails must
    /// not scan the whole map on every frame (a big world makes that a stall).
    pub bus_tried: f64,
    /// B185: the track crews widening a tight bend (the line is shut), and when
    /// the planner next looks for one. Not saved.
    pub bend_works: Option<crate::bends::BendWorks>,
    pub bends_next: f64,
    /// Tests only: lay the line as the router drew it (tight bends).
    pub skip_widen: bool,
    /// What the planner did to the bends when the line was laid (not saved).
    pub bend_log: Vec<String>,
    pub crossings_tried: f64,
    pub airport_tried: f64,
    pub subway_tried: f64,
    pub harbour_tried: f64,
    /// B61d: the container port's waterfront search. It scans the visible band
    /// for a free quay, and on a map with no site that fits the frame it found
    /// nothing — every frame, forever (the wallpaper calls `plan_rail` from the
    /// frame path), at 8 % of a core. Same retry rule as the rest (once the
    /// plan is in, ask again once an hour).
    pub port_tried: f64,
    /// The airfield (B58).
    pub airport: Option<transit::Airport>,
    /// The harbour (B58).
    pub harbour: Option<transit::Harbour>,
    pub yard: Option<Zone>,
    pub marina: Option<Zone>,
    pub port: Option<Zone>,
    /// Containers stacked in the port (for the renderer): (x, y, colour pick).
    pub containers: Vec<(i32, i32, u8)>,
    /// Planned already, so the planner runs once.
    pub planned: bool,
    /// Next arrival times (sim seconds).
    pub next_train: f64,
    pub next_boat: f64,
    pub next_plane: f64,
    pub next_ship: f64,
    pub next_bus: f64,
    pub next_ferry: f64,
    pub next_aircraft: f64,
    /// B126: the flying club's circuits, the floatplane, the duster and the
    /// banner plane each keep their own clock, as the buses and ferries do.
    pub next_circuit: f64,
    pub next_seaplane: f64,
    pub next_duster: f64,
    pub next_banner: f64,
    /// When the water lane and the beach were last looked for (B126).
    pub air_water_tried: f64,
    /// B126 r2: when the next helicopter of each service (news, medical,
    /// police) and the next airship may fly (transport clock; derived).
    pub next_heli: [f64; 3],
    pub next_airship: f64,
    /// B126: the water lane a floatplane uses and the beach a banner plane flies
    /// along. Derived from the map (re-planned after a load, never saved).
    pub water_strip: Vec<(i32, i32)>,
    pub beach: Vec<(i32, i32)>,
    /// B126: today's timetable and how far down it the field has got. Both are a
    /// pure function of (seed, day), rebuilt when the day turns over.
    pub flight_day: i64,
    pub flight_next: u8,
    pub flight_sched: Vec<flights::Flight>,
    /// B216: airport life (the runway in use, aircraft on the field and their
    /// ground vehicles). Derived, never saved.
    pub ops: crate::airops::AirOps,
    /// Tick counter: transport steps taken. The rail's own dice, so a spawn is
    /// not the same draw every step (B31b: trams never spawned because the RNG
    /// was keyed on the city's planning step).
    pub tick: u64,
    /// The transport clock: seconds of timetable run so far. Not the city clock
    /// (a warm-up runs many steps without moving sim time).
    pub clock: f64,
    /// Counters for the report.
    pub trains: u32,
    pub boats_seen: u32,
    /// B98/D94: where the main line meets a tunnel portal (an end of the track
    /// that stays inside the frame, at the horizon): trains come out of it and
    /// go into it, and the renderer draws the mouth. Derived, not saved.
    pub portals: Vec<Portal>,
    pub(crate) portals_ready: bool,
    /// B79: islands, jetties, sea routes and the shore (derived, not saved).
    pub isles: crate::isles::Isles,
    /// B188: the operator's trains (saved, v24).
    pub fleet: crate::fleet::Fleet,
    /// B188: trains held at a red signal this run (the report and the test).
    pub signal_holds: u32,
    /// B186: the people who ride the trains (derived, not saved).
    pub riders: crate::riders::Riders,
    /// B188 stage 3: what the railway carries (derived once a sim day).
    pub demand: crate::demand::Demand,
    /// B188 stage 3: the freight timetable's own clock (passenger trains keep
    /// `next_train`).
    pub next_freight: f64,
    /// B188 stage 4: the depot yard's roads (each from the line outward; their
    /// tiles are in `sidings` too). Saved, v26.
    pub depot_roads: Vec<Vec<(i32, i32)>>,
    /// B188 stage 4: the freight sidings (saved, v26).
    pub loading: Vec<crate::network::Loading>,
    /// B188 stage 4: how far the track has grown (0 single, 1 a passing loop,
    /// 2 loops in every long stretch, 3 doubled). Saved, v26.
    pub track_level: u8,
    /// B188 stage 4: the loops, the single stretches and the down route
    /// (derived).
    pub layout: crate::network::Layout,
    /// B188 stage 4: when the network planner last looked (derived).
    pub net_checked: f64,
    /// B188 stage 4: whose turn it is to run down the line (derived).
    pub dir_turn: u32,
}

/// A tunnel portal at an end of the main line (B98).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Portal {
    /// The last track tile.
    pub tile: (i32, i32),
    /// The unit step pointing out of the picture, along the track.
    pub out: (i32, i32),
    /// True for the start of the line (arc 0), false for the end.
    pub start: bool,
}

/// How far behind its head a train's n-th unit trails, in tiles (the
/// renderer's spacing, `transitview::bodies`). B182: a car's own length plus
/// its coupling (a coach is about 1.36 tiles, 49 px, beside 18 px people), so
/// the cars of a train stand end to end instead of overlapping like dominoes
/// (they were 0.62 apart and drawn 1.4 tiles long).
pub const UNIT_BACK: f32 = 1.5;
/// How much of a unit hangs ahead of its centre, in tiles.
pub const UNIT_HALF: f32 = 0.75;

/// B182: how many trailing units a passenger set has at a platform of
/// `platform_len` (the station kind's number; the platform itself is one tile
/// longer): as many 1.5-tile cars as fill it, at least two units, at least
/// three for an electric multiple unit, plus a steam engine's tender.
pub fn pax_cars(platform_len: u8, steam: bool, electric: bool) -> u8 {
    let tiles = platform_len as f32 + 1.0;
    let mut units = ((tiles / UNIT_BACK) + 0.2).round().max(2.0) as u8;
    if electric {
        units = units.max(3);
    }
    if steam {
        // An engine, its tender and at least two coaches (the engine stands
        // off the platform's end).
        return (units - 1).max(2) + 1;
    }
    units - 1
}

/// B182: how long a passenger train stands at the platform, in seconds (long
/// enough to see the doors open and the platform empty).
pub const TRAIN_DWELL: f32 = 30.0;

/// B188: the length of a signal block along the main line, in tiles. A signal
/// stands at every block boundary; a train may not pass one while any part of
/// another train is in the block beyond it.
pub const BLOCK: f32 = 12.0;
/// B188: how long a failed train stands before the crew has it going again.
pub const FAIL_DWELL: f32 = 75.0;
/// B188: the flow a freight train is given when the city has none yet (a
/// pick-up goods).
const MIN_TONS: f32 = 4.0;

/// B188: the block boundaries (signals) along a line of `len` tiles, as arcs.
/// None in the last few tiles (the train is leaving the picture there).
pub fn signal_arcs(len: f32) -> Vec<f32> {
    let mut out = Vec::new();
    let mut a = BLOCK;
    while a < len - 3.0 {
        out.push(a);
        a += BLOCK;
    }
    out
}

/// B188: the block an arc is in (0 = before the first signal).
pub fn block_of(bounds: &[f32], arc: f32) -> usize {
    bounds.partition_point(|&b| b <= arc)
}

/// B182: the era a train was built in rides in its `mode` (bits 0..2) and its
/// livery in bits 3..5, fixed when it is put on the line, so a steam train does
/// not turn into a diesel halfway down the line when the city's era turns.
pub fn train_look(era: u8, livery: u8) -> u8 {
    (era & 7) | ((livery & 7) << 3)
}
/// Where a portal's face stands: at the centre of the end tile, the wall and
/// the mountain behind it filling the outer half.
pub const PORTAL_FACE: f32 = 0.0;

impl Mover {
    /// B98: which units of a train are inside a tunnel portal right now: bit 8
    /// is the head, bits 0..7 the trailing units. A unit is swallowed by the
    /// portal's face as its nose reaches it, and comes out of the start portal
    /// the same way.
    pub fn hidden_units(&self, portals: &[Portal]) -> u16 {
        if self.kind != MoverKind::Train || portals.is_empty() {
            return 0;
        }
        // B188 stage 4: a down train runs from the line's far end back to its
        // start, so its route begins at the end portal; a set in the yard is
        // nowhere near one.
        if self.line == crate::network::YARD {
            return 0;
        }
        let (mut at_end, mut at_start) = (portals.iter().any(|p| !p.start), portals.iter().any(|p| p.start));
        if self.line == crate::network::DOWN {
            std::mem::swap(&mut at_end, &mut at_start);
        }
        let len = self.route_len();
        let gone = |arc: f32| {
            (at_end && arc > len + PORTAL_FACE - UNIT_HALF) || (at_start && arc < UNIT_HALF - PORTAL_FACE)
        };
        let mut mask = 0u16;
        if gone(self.travelled) {
            mask |= 1 << 8;
        }
        for i in 0..self.cars.min(8) as usize {
            if gone(self.travelled - (i as f32 + 1.0) * UNIT_BACK) {
                mask |= 1 << i;
            }
        }
        mask
    }

    /// Tiles from the head to the tail unit's far end: a train has fully left
    /// the line when its tail has passed the last tile by this much.
    pub fn tail_len(&self) -> f32 {
        self.cars as f32 * UNIT_BACK + UNIT_HALF
    }
}

/// How big the station the city has built is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StationKind {
    /// A halt: a platform, a shelter and a name board (town era).
    Halt,
    /// A town station: a building with a booking hall, canopy, two platforms
    /// (city era, single or double track).
    Town,
    /// A terminal: a bigger building, a longer platform, a forecourt.
    Terminal,
}

impl StationKind {
    pub fn index(self) -> u8 {
        match self {
            StationKind::Halt => 0,
            StationKind::Town => 1,
            StationKind::Terminal => 2,
        }
    }

    pub fn from_index(i: u8) -> Self {
        match i {
            0 => StationKind::Halt,
            1 => StationKind::Town,
            _ => StationKind::Terminal,
        }
    }

    pub fn from_era(e: Era) -> Self {
        if e >= Era::Metropolis {
            StationKind::Terminal
        } else if e >= Era::City {
            StationKind::Town
        } else {
            StationKind::Halt
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            StationKind::Halt => "halt",
            StationKind::Town => "station",
            StationKind::Terminal => "terminal",
        }
    }

    /// How many tiles of platform a train calls at (its length in coaches).
    pub fn platform_len(self) -> u8 {
        match self {
            StationKind::Halt => 2,
            StationKind::Town => 4,
            StationKind::Terminal => 6,
        }
    }
}

/// The station building, its platforms and the canopy over them (B58).
#[derive(Clone, PartialEq, Debug)]
pub struct StationBuild {
    pub kind: StationKind,
    /// The booking hall: a walled building beside the platforms.
    pub building: Zone,
    /// Every platform tile and the side it faces the track from.
    pub platforms: Vec<(i32, i32, u8)>,
    /// Platform tiles under a canopy.
    pub canopy: Vec<(i32, i32)>,
    /// The forecourt (paving between the building and the street).
    pub forecourt: Vec<(i32, i32)>,
}


impl Sim {
    /// Plan the rail line, the station, the yard, the tram line, the marina and
    /// the port — once, at the era that unlocks them.
    pub fn plan_rail(&mut self) {
        let era = self.era();
        if era < Era::Town {
            return;
        }
        if self.rail.planned && !self.rail.portals_ready {
            // A loaded save (or a frame declared late): find the line's
            // portals again, they are not stored.
            self.refresh_portals();
        }
        if !self.rail.planned {
            self.rail.planned = true;
            // The anchor is where the station will end up; the line is planned
            // through it, then the platform goes *beside* the track (B31b).
            let anchor = self.pick_station();
            let line = self.plan_line(anchor);
            let line = self.trim_line_to_view(line, anchor);
            let line = self.extend_line_ends(line);
            // B185 (D172): every bend that has the room is laid wide.
            let (line, log) = self.widen_line(line, anchor);
            self.rail.line = line;
            self.rail.bend_log = log;
            self.refresh_portals();
            self.clear_rail_corridor();
            self.place_station();
            // B252 stage B: no planned park across the line.
            self.replan_park_reserves();
            // A yard by the industry and, on a coast, a marina in the high-end
            // quarter (D38/D55).
            self.rail.yard = self.zone_in(District::Industrial, 4);
            if self.map.ocean.is_some() {
                self.rail.marina = self.marina_zone(4);
            }
            self.rail.next_train = self.rail.clock + 30.0;
            self.rail.next_freight = self.rail.clock + 75.0;
            self.rail.next_boat = self.rail.clock + 90.0;
            self.rail.next_plane = self.rail.clock + 150.0;
            self.rail.next_ship = self.rail.clock + 40.0;
            // B58: the station the town builds first (a halt), and the sidings
            // in the yard.
            self.plan_station_build(StationKind::from_era(era));
            self.plan_sidings();
            // B169: the platforms, the forecourt and the sidings take their ground.
            self.heal_footprints();
            self.events.push(crate::Event {
                time: self.time,
                text: "the railway is surveyed".into(),
            });
        }
        // The city era adds the tram line and the container port (B31b: these
        // used to be planned only if the first plan happened in the city era).
        if era >= Era::City {
            if self.rail.tram_line.is_empty() {
                self.rail.tram_line = self.plan_tram();
                self.rail.tram_stops = self.plan_tram_stops();
                self.rail.tram_stop_sides = self.plan_tram_stop_sides();
            }
            // B58: double track and a station building once the city is big.
            if self.rail.twin.is_empty() {
                let twin = self.plan_twin();
                self.rail.twin = twin
                    .into_iter()
                    .filter(|&(x, y)| !self.near_land_line(x, y, 48))
                    .collect();
                if !self.rail.twin.is_empty() {
                    self.clear_rail_corridor();
                }
            }
            if self.rail.port.is_none()
                && (self.rail.port_tried == 0.0 || self.time - self.rail.port_tried > 3600.0)
            {
                self.rail.port_tried = self.time.max(1.0);
                self.rail.port = self.waterfront_zone(District::Industrial, 6, true);
                if let Some(p) = self.rail.port {
                    self.clear_port_plots(p);
                    self.stack_containers(p);
                }
            }
        }
        // The station grows with the eras (halt → town station → terminal).
        let want = StationKind::from_era(era);
        if self
            .rail
            .station_build
            .as_ref()
            .map(|s| s.kind)
            .is_some_and(|k| k != want)
        {
            self.plan_station_build(want);
            // B169: the bigger station's platforms and forecourt take their ground.
            self.heal_footprints();
            self.events.push(crate::Event {
                time: self.time,
                text: format!("the station is rebuilt as a {}", want.name()),
            });
        }
        // The town's crossings over the line, then the rest of the network.
        self.plan_crossings();
        self.plan_transit();
        // B188 stage 4: the yard, the sidings, loops and double track.
        self.refresh_layout();
        self.grow_network();
    }

    /// Is this tile's centre within `pad` px of the picture (or inside it)?
    pub(crate) fn near_frame(&self, x: i32, y: i32, pad: i32) -> bool {
        self.in_frame(x, y, self.map.at(x, y).min_level() as i32 * 6, -pad)
    }

    /// B98/D94: a train never appears in the middle of the map. An end of the
    /// line that would stay inside the picture is carried on, tile by tile,
    /// out of the frame (a rail across the open land, like any other). The
    /// ends that run into the land line at the horizon are left as they are:
    /// they become tunnel portals (`refresh_portals`).
    fn extend_line_ends(&self, mut line: Vec<(i32, i32)>) -> Vec<(i32, i32)> {
        if !self.frame_known() || line.len() < 8 {
            return line;
        }
        let blocked = self.lot_tiles_for_rail();
        for end in [false, true] {
            // Work on the line as if the end were the tail.
            if !end {
                line.reverse();
            }
            let last = *line.last().unwrap();
            // Not on the screen, or at the horizon: nothing to do.
            if !self.near_frame(last.0, last.1, 64) || self.near_land_line(last.0, last.1, 64) {
                if !end {
                    line.reverse();
                }
                continue;
            }
            // The direction the track is heading: over its last eight tiles.
            let back = line[line.len().saturating_sub(9)];
            let (dx, dy) = ((last.0 - back.0) as f32, (last.1 - back.1) as f32);
            let n = (dx * dx + dy * dy).sqrt().max(1.0);
            let (ux, uy) = (dx / n, dy / n);
            // Along that ray to the first tile outside the frame, or to the
            // last tile before the land line (that end becomes a portal).
            let mut target = last;
            for k in 1..240 {
                let tx = (last.0 as f32 + ux * k as f32).round() as i32;
                let ty = (last.1 as f32 + uy * k as f32).round() as i32;
                let (tx, ty) = (tx.clamp(3, self.map.w - 4), ty.clamp(3, self.map.h - 4));
                if self.near_land_line(tx, ty, 64) {
                    break;
                }
                target = (tx, ty);
                if !self.near_frame(tx, ty, 96) {
                    break;
                }
            }
            if target != last {
                let noise = self.rail_rng(0x7A11_0B98).next_u64();
                let mut ext_blocked = blocked.clone();
                for &p in line.iter().take(line.len().saturating_sub(1)) {
                    ext_blocked.insert(p);
                }
                let prev = line[line.len() - 2];
                let d_out = ((last.0 - prev.0).signum(), (last.1 - prev.1).signum());
                let path = crate::grid::route_rail_directed(&self.map, last, Some(d_out), target, None, noise, &ext_blocked)
                    .or_else(|| crate::grid::route_rail(&self.map, last, target, noise, &ext_blocked));
                if let Some(path) = path {
                    // Never run on into the horizon band: stop at the land line.
                    let mut ext: Vec<(i32, i32)> = Vec::new();
                    for &p in path.iter().skip(1) {
                        if self.near_land_line(p.0, p.1, 64) {
                            break;
                        }
                        ext.push(p);
                    }
                    line.extend(ext);
                }
            }
            if !end {
                line.reverse();
            }
        }
        line
    }

    /// B98: the ends of the main line that are still inside the frame. A train
    /// leaves the picture there through a tunnel portal, never by vanishing.
    pub(crate) fn refresh_portals(&mut self) {
        self.rail.portals_ready = true;
        self.rail.portals.clear();
        let line = &self.rail.line;
        if !self.frame_known() || line.len() < 2 {
            return;
        }
        let ends = [
            (true, line[0], line[1]),
            (false, line[line.len() - 1], line[line.len() - 2]),
        ];
        let mut out = Vec::new();
        for (start, tile, inner) in ends {
            if self.near_frame(tile.0, tile.1, 48) {
                out.push(Portal {
                    tile,
                    out: ((tile.0 - inner.0).signum(), (tile.1 - inner.1).signum()),
                    start,
                });
            }
        }
        self.rail.portals = out;
    }

    /// A station site: on a lane near the main street, close to downtown.
    fn pick_station(&self) -> Option<(i32, i32)> {
        let (fx, fy) = self.founding;
        let mut best: Option<((i32, i32), i32)> = None;
        for y in (fy - 12).max(2)..=(fy + 12).min(self.map.h - 3) {
            for x in (fx - 12).max(2)..=(fx + 12).min(self.map.w - 3) {
                let t = self.map.at(x, y);
                if t.is_water() || t.kind.is_lane() || t.kind.is_worked() || t.relief() > 1 {
                    continue;
                }
                if self.lots.iter().any(|l| l.covers(x, y)) {
                    continue;
                }
                // Next to a street, and in or near downtown.
                let near_road = [(1, 0), (-1, 0), (0, 1), (0, -1)]
                    .iter()
                    .any(|(dx, dy)| self.map.at(x + dx, y + dy).kind.is_lane());
                if !near_road {
                    continue;
                }
                // On the edge of the old town, not in its middle: a station in
                // the densest block is invisible from this camera (B31).
                let d = (x - fx).abs() + (y - fy).abs();
                if !(8..=16).contains(&d) {
                    continue;
                }
                if best.map(|(_, bd)| d < bd).unwrap_or(true) {
                    best = Some(((x, y), d));
                }
            }
        }
        best.map(|(p, _)| p)
    }

    /// The rail's dice: `rng` keyed on the transport tick, so a timetable draw
    /// changes from step to step (B31b).
    fn rail_rng(&self, tag: u64) -> map::rng::Rng {
        map::rng::Rng::new(
            self.seed
                ^ self.rail.tick.wrapping_mul(0x9E37_79B9_7F4A_7C15)
                ^ tag.wrapping_mul(0xA24B_AED4_963E_E407),
        )
    }

    /// B99/D73: the railway ends where the picture does. A line that ran on to
    /// the map edge went into the sky band, where the horizon cut its ballast
    /// flat over the haze. Keep the run of tiles around the station that stays
    /// below the land line (with a margin for the slab); the track then fades
    /// into the haze at its ends like the streets do.
    fn trim_line_to_view(&self, line: Vec<(i32, i32)>, keep: Option<(i32, i32)>) -> Vec<(i32, i32)> {
        const MARGIN: i32 = 48;
        if line.is_empty() || !line.iter().any(|&(x, y)| self.near_land_line(x, y, MARGIN)) {
            return line;
        }
        let at = keep.unwrap_or(line[line.len() / 2]);
        let Some(si) = (0..line.len()).min_by_key(|&i| (line[i].0 - at.0).abs() + (line[i].1 - at.1).abs()) else {
            return line;
        };
        let mut lo = si;
        while lo > 0 && !self.near_land_line(line[lo - 1].0, line[lo - 1].1, MARGIN) {
            lo -= 1;
        }
        let mut hi = si;
        while hi + 1 < line.len() && !self.near_land_line(line[hi + 1].0, line[hi + 1].1, MARGIN) {
            hi += 1;
        }
        // Drop a 1-2 tile corner stub right at the trimmed horizon end so the
        // line enters/leaves the portal straight.
        while lo > 0
            && lo + 2 <= hi
            && (line[lo + 1].0 - line[lo].0, line[lo + 1].1 - line[lo].1)
                != (line[lo + 2].0 - line[lo + 1].0, line[lo + 2].1 - line[lo + 1].1)
        {
            lo += 1;
        }
        while hi + 1 < line.len()
            && hi >= lo + 2
            && (line[hi].0 - line[hi - 1].0, line[hi].1 - line[hi - 1].1)
                != (line[hi - 1].0 - line[hi - 2].0, line[hi - 1].1 - line[hi - 2].1)
        {
            hi -= 1;
        }
        if hi - lo < 8 {
            return line;
        }
        line[lo..=hi].to_vec()
    }

    /// The line: **through** the city — in from one edge, past the station, out
    /// to the industrial ground — graded like a street (a rail is a civil work
    /// too, D34).
    fn plan_line(&mut self, anchor: Option<(i32, i32)>) -> Vec<(i32, i32)> {
        let Some(station) = anchor else {
            return Vec::new();
        };
        // The industrial ground gives the direction: freight goes there, and the
        // passenger line runs on past the station to the opposite edge.
        let target = self
            .district_seed(District::Industrial)
            .unwrap_or((station.0, (station.1 - 30).max(3)));
        let blocked = self.lot_tiles_for_rail();
        let noise = self.rail_rng(0x7A11_0001).next_u64();
        // Far target: beyond the industrial seed, pushed out to the map edge.
        let (dx, dy) = (target.0 - station.0, target.1 - station.1);
        let far = {
            let scale = 1.6;
            (
                (station.0 as f32 + dx as f32 * scale).clamp(3.0, (self.map.w - 4) as f32) as i32,
                (station.1 as f32 + dy as f32 * scale).clamp(3.0, (self.map.h - 4) as f32) as i32,
            )
        };
        // Behind the station: the opposite side of town.
        let back = (
            (station.0 - dx / 2).clamp(3, self.map.w - 4),
            (station.1 - dy / 2).clamp(3, self.map.h - 4),
        );
        // B243 stage 4: the route's own ends are never hard (a station or a
        // far target beside a set piece would leave no route at all).
        let mut blocked = blocked;
        for p in [station, far, back] {
            blocked.remove(&(p.0, p.1 + crate::grid::RAIL_HARD));
        }
        // Reserve a straight stretch through `station` so the two legs never
        // double back at the station and the platforms sit on straight track.
        let ax = if dx.abs() >= dy.abs() {
            (if dx >= 0 { 1 } else { -1 }, 0)
        } else {
            (0, if dy >= 0 { 1 } else { -1 })
        };
        let stretch_ok = (-4..=4).all(|k| {
            let (tx, ty) = (station.0 + ax.0 * k, station.1 + ax.1 * k);
            self.map.in_bounds(tx, ty)
                && tx >= 3
                && ty >= 3
                && tx <= self.map.w - 4
                && ty <= self.map.h - 4
                && !self.map.at(tx, ty).is_water()
                && self.map.at(tx, ty).kind != Kind::Rock
                && self.map.at(tx, ty).relief() < 2
                // B243 stage 4: nor through a themed world's set piece (nor
                // the tile beside it, where the second track would run).
                && !(-1..=1).any(|o| self.on_theme_site(tx + ax.1 * o, ty + ax.0 * o))
        });
        if stretch_ok {
            let st_in = (station.0 - ax.0 * 4, station.1 - ax.1 * 4);
            let st_out = (station.0 + ax.0 * 4, station.1 + ax.1 * 4);
            let mut blk_a = blocked.clone();
            for k in -3..=4 {
                blk_a.insert((station.0 + ax.0 * k, station.1 + ax.1 * k));
            }
            let a = crate::grid::route_rail_directed(&self.map, back, None, st_in, Some(ax), noise, &blk_a)
                .or_else(|| crate::grid::route_rail(&self.map, back, st_in, noise, &blk_a));
            if let Some(mut a) = a {
                let mut blk_b = blocked.clone();
                for &p in &a {
                    for (ox, oy) in [(0, 0), (1, 0), (-1, 0), (0, 1), (0, -1)] {
                        blk_b.insert((p.0 + ox, p.1 + oy));
                    }
                    // B243 stage 4: the second leg never crosses the first
                    // (with set pieces hard-blocked, a detour could find the
                    // first leg's soft cost the cheaper way through).
                    blk_b.insert((p.0, p.1 + crate::grid::RAIL_HARD));
                }
                for k in -4..=3 {
                    blk_b.insert((station.0 + ax.0 * k, station.1 + ax.1 * k));
                }
                blk_b.remove(&st_out);
                let b = crate::grid::route_rail_directed(&self.map, st_out, Some(ax), far, None, noise ^ 0x9E37, &blk_b)
                    .or_else(|| crate::grid::route_rail(&self.map, st_out, far, noise ^ 0x9E37, &blk_b));
                if let Some(b) = b {
                    if a.len() > 3 && b.len() > 3 {
                        for k in -3..=4 {
                            a.push((station.0 + ax.0 * k, station.1 + ax.1 * k));
                        }
                        a.extend(b.into_iter().skip(1));
                        return a;
                    }
                }
            }
        }
        let a = crate::grid::route_rail(&self.map, back, station, noise, &blocked);
        if let Some(mut a) = a {
            let mut blk_b = blocked.clone();
            for &p in a.iter().take(a.len().saturating_sub(1)) {
                for (ox, oy) in [(0, 0), (1, 0), (-1, 0), (0, 1), (0, -1)] {
                    blk_b.insert((p.0 + ox, p.1 + oy));
                }
                blk_b.insert((p.0, p.1 + crate::grid::RAIL_HARD));
            }
            blk_b.remove(&station);
            let b = crate::grid::route_rail(&self.map, station, far, noise ^ 0x9E37, &blk_b);
            if let Some(b) = b {
                if a.len() > 3 && b.len() > 3 {
                    a.extend(b.into_iter().skip(1));
                    return a;
                }
            }
        }
        // One leg is better than none.
        if let Some(path) = crate::grid::route_rail(&self.map, station, far, noise, &blocked) {
            if path.len() > 6 {
                return path;
            }
        }
        // Fall back to a plain line toward the map edge.
        let mut line = Vec::new();
        let (dx, dy) = ((target.0 - station.0).signum(), (target.1 - station.1).signum());
        let (mut x, mut y) = station;
        for _ in 0..40 {
            if x < 3 || y < 3 || x > self.map.w - 4 || y > self.map.h - 4 {
                break;
            }
            line.push((x, y));
            if x != target.0 {
                x += dx;
            } else if y != target.1 {
                y += dy;
            } else {
                break;
            }
        }
        line
    }

    /// A railway takes its corridor: plots the alignment crosses are demolished
    /// (a graded cutting through the block, D33/D34) and the line is drawn on
    /// open ground instead of under a roof.
    pub(crate) fn clear_rail_corridor(&mut self) {
        if self.rail.line.is_empty() {
            return;
        }
        let mut near: std::collections::BTreeSet<(i32, i32)> = self
            .rail
            .line
            .iter()
            .flat_map(|&(x, y)| [(x, y), (x + 1, y), (x - 1, y), (x, y + 1), (x, y - 1)])
            .collect();
        // The second track and the yard's sidings take their ground too (B58:
        // the first render had trees standing in the ballast).
        for &(x, y) in self.rail.twin.iter().chain(self.rail.sidings.iter()) {
            near.insert((x, y));
        }
        let before = self.lots.len();
        self.lots.retain(|l| {
            // B52b: the civic square and the hall are never cleared for the
            // line (the line already routes round every lot; this is the
            // one-tile margin).
            // B52b: the civic square and the hall are never cleared for the
            // line (the line already routes round every lot; this is the
            // one-tile margin).
            // B77: and neither is anything the town cannot build again — the
            // school, the church, the cathedral, the library, the station, the
            // cemetery. At the one-tile margin a grown city used to lose its
            // whole civic quarter to the railway: no school, no church, and a
            // school run with nothing to run to.
            if matches!(
                l.kind,
                crate::LotKind::Hall
                    | crate::LotKind::Church
                    | crate::LotKind::Cemetery
                    | crate::LotKind::Landmark(_)
            ) {
                return true;
            }
            // B243 round 2: nor a themed world's keep, market or plaza (a
            // wall tile may go: the line passes through a gap).
            if l.kind == crate::LotKind::ThemeSite && !l.is_wall() {
                return true;
            }
            !(l.y..l.y + l.h).any(|ty| (l.x..l.x + l.w).any(|tx| near.contains(&(tx, ty))))
        });
        // And the ground it takes: trees and bushes out of the corridor.
        let corridor: Vec<(i32, i32)> = near.iter().copied().collect();
        self.clear_props(&corridor);
        // And where the line itself runs over water, lay the deck (B199: the
        // beds used to be drawn nowhere on the water — the water tile's own
        // look swallowed the fixture pass, and a train crossed the river
        // riding nothing). Same bridge the streets build (roads.rs): planked
        // `Kind::Bridge`, an eased level stepping one toward the water per
        // tile, corners flat, so the ballast has ground to sit on.
        self.lay_rail_deck();
        let cleared = before - self.lots.len();
        self.heal_footprints();
        if cleared > 0 {
            self.events.push(crate::Event {
                time: self.time,
                text: format!("the railway takes its corridor: {cleared} plots cleared"),
            });
        }
    }

    /// B276 round 4: every line tile on water carries the bridge deck. The planner lays it once; a save planned before that
    /// code (or any line tile the water took back) kept bare water under the rails, so the line vanished over the river.
    /// Idempotent: a deck already there is left alone. Returns how many tiles it laid.
    pub fn lay_rail_deck(&mut self) -> usize {
        let mut laid = 0;
        let mut level: i32 = -1;
        for &(x, y) in self.rail.line.iter() {
            let natural = self.map.at(x, y).min_level() as i32;
            if level < 0 {
                level = natural;
            } else {
                level = (level + (natural - level).signum()).clamp(1, map::MAX_LEVEL as i32);
            }
            // Land an ending flooded is not bridged (B200 clears the line there).
            if self.map.at(x, y).is_water() && !self.map.morphed(x, y) {
                laid += 1;
                self.map.with_tile_mut(x, y, |t| {
                    t.kind = Kind::Bridge;
                    t.aux |= map::AUX_BRIDGE;
                    t.corner = [level as u8; 4];
                });
            }
        }
        laid
    }

    /// B169: nothing stands on a street or on the railway. Any lot with a tile on
    /// a lane, or (a walled one) on the line, the second track, the sidings, the
    /// platforms or the forecourt, is taken down: the street or the rail was
    /// there to stay, so the building gives way, whichever came first. Runs once
    /// an hour and when a save loads, so a city saved with a house on the line
    /// heals. Returns how many lots were cleared.
    pub fn heal_footprints(&mut self) -> usize {
        let bad: Vec<usize> = self
            .lots
            .iter()
            .enumerate()
            .filter(|(_, l)| {
                let walled = crate::audit::has_walls(l.kind);
                (l.y..l.y + l.h).any(|y| {
                    (l.x..l.x + l.w).any(|x| {
                        self.map.in_bounds(x, y)
                            && (self.map.at(x, y).kind.is_lane() || (walled && self.on_track_ground(x, y)))
                    })
                })
            })
            .map(|(i, _)| i)
            .collect();
        if bad.is_empty() {
            return 0;
        }
        if std::env::var("B169_TRACE").is_ok() {
            for &i in &bad {
                let l = &self.lots[i];
                let tiles: Vec<_> = (l.y..l.y + l.h)
                    .flat_map(|y| (l.x..l.x + l.w).map(move |x| (x, y)))
                    .filter(|&(x, y)| self.map.at(x, y).kind.is_lane() || self.on_track_ground(x, y))
                    .map(|(x, y)| (x, y, self.map.at(x, y).kind, self.on_track_ground(x, y)))
                    .collect();
                eprintln!("B169 heal t={:.0} lot {:?} {},{} {}x{} started {:.0} stage {:?} tiles {:?}", self.time, l.kind, l.x, l.y, l.w, l.h, l.started, l.stage, tiles);
            }
        }
        for &i in bad.iter().rev() {
            let l = self.lots.remove(i);
            self.retire_roof_fittings(l.x, l.y, l.w, l.h);
        }
        self.events.push(crate::Event {
            time: self.time,
            text: format!("{} buildings cleared from the street and the railway", bad.len()),
        });
        bad.len()
    }

    /// B169: the ground a train or a passenger uses, without the booking hall's
    /// own footprint: the line, the second track, the sidings, the platforms, the
    /// canopy and the forecourt. No other building may stand on it.
    pub fn on_track_ground(&self, x: i32, y: i32) -> bool {
        let p = (x, y);
        if self.rail.line.contains(&p) || self.rail.twin.contains(&p) || self.rail.sidings.contains(&p) {
            return true;
        }
        self.rail.station_build.as_ref().is_some_and(|sb| {
            sb.platforms.iter().any(|q| (q.0, q.1) == p) || sb.canopy.contains(&p) || sb.forecourt.contains(&p)
        })
    }

    /// Is this tile the railway's own ground? The corridor, the second track,
    /// the yard's sidings, the platforms, the canopy and the station hall. Streets
    /// and plots keep off it (B58d: a town paved the platform strip and the
    /// station had nowhere to stand).
    pub fn on_rail_ground(&self, x: i32, y: i32) -> bool {
        let p = (x, y);
        if self.rail.line.contains(&p)
            || self.rail.twin.contains(&p)
            || self.rail.sidings.contains(&p)
        {
            return true;
        }
        if let Some(sb) = &self.rail.station_build {
            if sb.platforms.iter().any(|q| (q.0, q.1) == p)
                || sb.canopy.contains(&p)
                || sb.forecourt.contains(&p)
            {
                return true;
            }
            let b = sb.building;
            if x >= b.x && x < b.x + b.w && y >= b.y && y < b.y + b.h {
                return true;
            }
        }
        false
    }

    /// The railway takes its ground: no tree, bush or boulder stands in the
    /// corridor or on the station's paving (B58: a tree through a platform was
    /// the first render's most obvious fault).
    pub(crate) fn clear_props(&mut self, tiles: &[(i32, i32)]) {
        for &(x, y) in tiles {
            if !self.map.in_bounds(x, y) {
                continue;
            }
            let t = self.map.at(x, y);
            if t.prop != map::Prop::None {
                let mut nt = t;
                nt.prop = map::Prop::None;
                self.write(x, y, nt);
            }
        }
    }

    /// Lots are walls for a rail route (a line does not run through a house),
    /// and so is an airfield: the runway painted over the ballast where the
    /// line crossed it (B199), so a standing airfield keeps the route off it.
    /// A standing bus depot's yard too (its forecourt painted over the beds).
    fn lot_tiles_for_rail(&self) -> std::collections::BTreeSet<(i32, i32)> {
        let mut out = self.lot_tiles();
        if let Some(ap) = &self.rail.airport {
            out.extend(ap.runway_tiles());
            out.extend(ap.taxiway.iter().copied());
            out.extend(ap.access.iter().copied());
            // The terminal, apron and hangar are paved over the same way.
            for z in [Some(&ap.terminal), Some(&ap.apron), ap.hangar.as_ref()].into_iter().flatten() {
                for ty in z.y..z.y + z.h {
                    for tx in z.x..z.x + z.w {
                        out.insert((tx, ty));
                    }
                }
            }
        }
        for z in [&self.rail.depot, &self.rail.yard, &self.rail.marina].into_iter().flatten() {
            for ty in z.y..z.y + z.h {
                for tx in z.x..z.x + z.w {
                    out.insert((tx, ty));
                }
            }
        }
        // B243 stage 4: a themed world's set piece (not a wall: the line
        // passes a wall through a gap) is hard-blocked and a tile round it
        // costs like a lot (the router's lot cost alone let seed 18's line
        // run through the clock tower, and the heal pass then cleared it
        // away). A hard margin walled the megacity's core in (seed 7).
        for l in self.lots.iter().filter(|l| l.kind == crate::LotKind::ThemeSite && !l.is_wall()) {
            for ty in l.y - 1..l.y + l.h + 1 {
                for tx in l.x - 1..l.x + l.w + 1 {
                    out.insert((tx, ty));
                    if l.covers(tx, ty) {
                        out.insert((tx, ty + crate::grid::RAIL_HARD));
                    }
                }
            }
        }
        out
    }

    /// Put the station on the line nearest downtown, with the platform on the
    /// free tile beside the track (B31b item 4: parallel to it, not under it).
    ///
    /// Two things matter: it should be downtown-adjacent, and it must be *seen*
    /// — a station behind a tower is a station nobody knows about, and the
    /// camera looks from +x/+y, so the tiles in front (larger x and y) are what
    /// hides it.
    /// Does the line run dead straight for `k` tiles either side of this one?
    pub(crate) fn straight_at(&self, line: &[(i32, i32)], x: i32, y: i32, k: usize) -> bool {
        let Some(i) = line.iter().position(|&p| p == (x, y)) else { return false };
        if i < k || i + k >= line.len() {
            return false;
        }
        line[i - k..=i + k].iter().all(|p| p.0 == x)
            || line[i - k..=i + k].iter().all(|p| p.1 == y)
    }

    fn place_station(&mut self) {
        if self.rail.line.len() < 6 {
            return;
        }
        let (fx, fy) = self.founding;
        let mut best: Option<(Option<(i32, i32, u8)>, (i32, i32), i32)> = None;
        for &(tx, ty) in self.rail.line.iter().skip(1) {
            let along_x = self
                .rail
                .line
                .iter()
                .any(|&p| p == (tx + 1, ty) || p == (tx - 1, ty));
            let sides: [(i32, i32); 2] = if along_x {
                [(0, 1), (0, -1)]
            } else {
                [(1, 0), (-1, 0)]
            };
            for (dx, dy) in sides {
                let (px, py) = (tx + dx, ty + dy);
                if !self.map.in_bounds(px, py) {
                    continue;
                }
                let t = self.map.at(px, py);
                if t.is_water() || t.kind.is_lane() || t.relief() > 1 {
                    continue;
                }
                if self.lots.iter().any(|l| l.covers(px, py)) {
                    continue;
                }
                // What stands between the camera and the platform (B31b: it has
                // to be visible). The camera looks from +x/+y, so a lot in that
                // quadrant hides us if it is tall enough: a storey is ~4 px and
                // a tile of depth is 8 px, so a building covers the tiles up to
                // `storeys / 2` steps behind it.
                let mut front = 0;
                for l in &self.lots {
                    let fx = (l.x - px).max(0);
                    let fy = (l.y - py).max(0);
                    let steps = fx + fy;
                    if steps == 0 {
                        continue; // covers us — excluded above
                    }
                    if (l.y + l.h <= py) || (l.x + l.w <= px) {
                        continue; // behind the platform
                    }
                    if steps <= 1 + l.storeys as i32 / 2 {
                        front += 1;
                    }
                }
                let d = (tx - fx).abs() + (ty - fy).abs();
                // Visibility first, then closeness: a hidden station is worthless.
                // B185: and a platform must sit on straight track.
                let score = front * 40
                    + d
                    + if self.straight_at(&self.rail.line, tx, ty, 4) {
                        0
                    } else if self.straight_at(&self.rail.line, tx, ty, 2) {
                        80
                    } else {
                        500
                    };
                let side = if px > tx {
                    0
                } else if px < tx {
                    1
                } else if py > ty {
                    2
                } else {
                    3
                };
                if best.map(|(_, _, b)| score < b).unwrap_or(true) {
                    best = Some((Some((px, py, side)), (tx, ty), score));
                }
            }
        }
        if let Some((platform, station, _)) = best {
            self.rail.station = Some(station);
            self.rail.station_platform = platform;
        }
    }

    /// Tram stops: every sixth tile of the avenue, away from the ends (B31b).
    fn plan_tram_stops(&self) -> Vec<(i32, i32)> {
        let line = &self.rail.tram_line;
        if line.len() < 8 {
            return Vec::new();
        }
        let mut out = Vec::new();
        let mut i = 2;
        while i < line.len() - 1 {
            out.push(line[i]);
            i += 6;
        }
        out
    }

    /// The pavement side of each tram stop (B58: the shelter goes on the kerb,
    /// not in the road).
    fn plan_tram_stop_sides(&self) -> Vec<u8> {
        let line = &self.rail.tram_line;
        self.rail
            .tram_stops
            .iter()
            .map(|&(x, y)| {
                let along_x = line.contains(&(x + 1, y)) || line.contains(&(x - 1, y));
                if along_x {
                    if self.map.at(x, y + 1).kind == Kind::Sidewalk {
                        2
                    } else if self.map.at(x, y - 1).kind == Kind::Sidewalk {
                        3
                    } else {
                        2
                    }
                } else if self.map.at(x + 1, y).kind == Kind::Sidewalk {
                    0
                } else if self.map.at(x - 1, y).kind == Kind::Sidewalk {
                    1
                } else {
                    0
                }
            })
            .collect()
    }

    /// The station a city of this era builds: its platforms (one tile either
    /// side of the track once there is a second one), the canopy over them and
    /// the booking hall beside them. The station takes its ground, like the
    /// corridor it stands on (B58/D73).
    fn plan_station_build(&mut self, kind: StationKind) {
        let Some(station) = self.rail.station else {
            return;
        };
        let Some((_, _, side)) = self.rail.station_platform else {
            return;
        };
        let Some(si) = self.rail.line.iter().position(|&p| p == station) else {
            return;
        };
        // The line's own direction at the station (its neighbours may be
        // streets, which the adjacent-tile test below cannot tell from track).
        let (dx, dy) = if si + 1 < self.rail.line.len() {
            let n = self.rail.line[si + 1];
            ((n.0 - station.0).signum(), (n.1 - station.1).signum())
        } else if si > 0 {
            let p = self.rail.line[si - 1];
            ((station.0 - p.0).signum(), (station.1 - p.1).signum())
        } else {
            (1, 0)
        };
        let along_x = dx.abs() >= dy.abs();
        let len = kind.platform_len() as i32;
        let half = len / 2;
        let vec_of = |s: u8| -> (i32, i32) {
            match s {
                0 => (1, 0),
                1 => (-1, 0),
                2 => (0, 1),
                _ => (0, -1),
            }
        };
        // The strip of platform tiles on one side, taken along the line's own
        // indices so a bend or an end does not cut the platform short.
        let strip = |sim: &Sim, s: u8| -> Vec<(i32, i32)> {
            let (sx, sy) = vec_of(s);
            let mut out = Vec::new();
            for k in -half..=half {
                let idx = si as i32 + k;
                if idx < 0 || idx >= sim.rail.line.len() as i32 {
                    continue;
                }
                let (tx, ty) = sim.rail.line[idx as usize];
                let (ux, uy) = (tx + sx, ty + sy);
                if !sim.map.in_bounds(ux, uy) {
                    continue;
                }
                let t = sim.map.at(ux, uy);
                if t.is_water() || t.kind.is_lane() {
                    continue;
                }
                out.push((ux, uy));
            }
            out
        };
        let opposite = match side {
            0 => 1,
            1 => 0,
            2 => 3,
            _ => 2,
        };
        let a = strip(self, side);
        let b = strip(self, opposite);
        // The side with room wins; a station with a platform in the road is not
        // a station (B58/D73).
        let (use_side, chosen) = if b.len() > a.len() { (opposite, b) } else { (side, a) };
        if chosen.is_empty() {
            return;
        }
        let (sx, sy) = vec_of(use_side);
        // Keep the sim's platform tile saying which side the platform is on.
        let (px, py) = (station.0 + sx, station.1 + sy);
        if self.map.in_bounds(px, py) {
            self.rail.station_platform = Some((px, py, use_side));
        }
        let mut platforms: Vec<(i32, i32, u8)> = Vec::new();
        let mut canopy: Vec<(i32, i32)> = Vec::new();
        let mut behind: Vec<(i32, i32)> = Vec::new();
        for &(ux, uy) in &chosen {
            platforms.push((ux, uy, use_side));
            if kind != StationKind::Halt {
                canopy.push((ux, uy));
            }
            behind.push((ux + sx, uy + sy));
            // The far platform, across the twin track, once the line doubles.
            if !self.rail.twin.is_empty() {
                let (vx, vy) = (ux - sx * 3, uy - sy * 3);
                if self.map.in_bounds(vx, vy) && !self.map.at(vx, vy).is_water() {
                    let face = match use_side {
                        0 => 1,
                        1 => 0,
                        2 => 3,
                        _ => 2,
                    };
                    if !platforms.iter().any(|p| (p.0, p.1) == (vx, vy)) {
                        platforms.push((vx, vy, face));
                        if kind != StationKind::Halt {
                            canopy.push((vx, vy));
                        }
                    }
                }
            }
        }
        // The booking hall: two tiles deep, beyond the platform row, at one
        // *end* of the platform strip. That is where a real station hall stands
        // — and where the platform's canopy cannot hide it (B58).
        let want_w = match kind {
            StationKind::Halt => 1,
            StationKind::Town => 3,
            StationKind::Terminal => 4,
        };
        let depth = 2i32;
        let (bw, bh) = if along_x { (want_w, depth) } else { (depth, want_w) };
        let along: Vec<i32> = if along_x {
            platforms.iter().map(|p| p.0).collect()
        } else {
            platforms.iter().map(|p| p.1).collect()
        };
        let (lo, hi) = (
            along.iter().min().copied().unwrap_or(station.0),
            along.iter().max().copied().unwrap_or(station.0),
        );
        let (ax, ay) = if along_x { (1, 0) } else { (0, 1) };
        let mut best: Option<(Zone, i32)> = None;
        for w in [want_w, 3, 2, 1] {
            let (bw, bh) = if along_x { (w, depth) } else { (depth, w) };
            for side_end in [-1i32, 1] {
              for back in 1..=6i32 {
                let anchor = if side_end < 0 { lo - back } else { hi + back };
                let (bx, by) = if along_x {
                    let x = if side_end < 0 { anchor - w + 1 } else { anchor };
                    (x, station.1 + sy * 2 - if sy < 0 { depth - 1 } else { 0 })
                } else {
                    let y = if side_end < 0 { anchor - w + 1 } else { anchor };
                    (station.0 + sx * 2 - if sx < 0 { depth - 1 } else { 0 }, y)
                };
                let _ = (ax, ay);
                if bx < 2 || by < 2 || bx + bw > self.map.w - 2 || by + bh > self.map.h - 2 {
                    continue;
                }
                let mut ok = true;
                'rect: for ty in by..by + bh {
                    for tx in bx..bx + bw {
                        let t = self.map.at(tx, ty);
                        if t.is_water() || t.kind.is_lane() || self.rail.line.contains(&(tx, ty))
                        {
                            ok = false;
                            break 'rect;
                        }
                        // Never on the platforms or the track between them.
                        if platforms.iter().any(|p| p.0 == tx && p.1 == ty) {
                            ok = false;
                            break 'rect;
                        }
                        // B243 round 2: never on a themed world's set piece.
                        if self.on_theme_site(tx, ty) {
                            ok = false;
                            break 'rect;
                        }
                    }
                }
                if !ok {
                    continue;
                }
                // Prefer the wider hall, then the end nearer the station.
                let dist = (bx - station.0).abs() + (by - station.1).abs();
                let score = (want_w - w).abs() * 6 + dist;
                if best.as_ref().map(|(_, b)| score < *b).unwrap_or(true) {
                    best = Some((
                        Zone {
                            x: bx,
                            y: by,
                            w: bw,
                            h: bh,
                        },
                        score,
                    ));
                }
              }
            }
        }
        let Some((building, _)) = best else {
            return;
        };

        // The hall takes its ground: plots under it are cleared (a station
        // forecourt replaces a block, as it does in any real town).
        let before = self.lots.len();
        self.lots.retain(|l| {
            !(l.y..l.y + l.h).any(|ty| {
                (l.x..l.x + l.w).any(|tx| {
                    tx >= building.x
                        && tx < building.x + building.w
                        && ty >= building.y
                        && ty < building.y + building.h
                })
            })
        });
        let cleared = before - self.lots.len();
        if cleared > 0 {
            self.events.push(crate::Event {
                time: self.time,
                text: format!("the station takes its forecourt: {cleared} plots cleared"),
            });
        }
        // The forecourt paving between the hall and the platform.
        let mut forecourt = Vec::new();
        if along_x {
            let fy = if sy > 0 {
                building.y - 1
            } else {
                building.y + building.h
            };
            for k in 0..building.w {
                if self.map.in_bounds(building.x + k, fy) {
                    forecourt.push((building.x + k, fy));
                }
            }
        } else {
            let fx = if sx > 0 {
                building.x - 1
            } else {
                building.x + building.w
            };
            for k in 0..building.h {
                if self.map.in_bounds(fx, building.y + k) {
                    forecourt.push((fx, building.y + k));
                }
            }
        }
        // The station's own ground: platforms, forecourt and hall keep no
        // trees on them (B58).
        let mut ground: Vec<(i32, i32)> = platforms.iter().map(|p| (p.0, p.1)).collect();
        ground.extend(forecourt.iter().copied());
        for ty in building.y..building.y + building.h {
            for tx in building.x..building.x + building.w {
                ground.push((tx, ty));
            }
        }
        self.clear_props(&ground);
        self.rail.station_build = Some(StationBuild {
            kind,
            building,
            platforms,
            canopy,
            forecourt,
        });
    }

    /// The second track: a parallel line on the side away from the platform,
    /// through the station stretch (where the two platforms face each other).
    /// Where the alignment turns a corner the parallel track would jump, so it
    /// stops there rather than kinking across the first track (B58).
    pub(crate) fn plan_twin_pub(&self) -> Vec<(i32, i32)> {
        self.plan_twin()
    }

    fn plan_twin(&self) -> Vec<(i32, i32)> {
        let Some((_, _, side)) = self.rail.station_platform else {
            return Vec::new();
        };
        let side_vec = match side {
            0 => (1i32, 0i32),
            1 => (-1, 0),
            2 => (0, 1),
            _ => (0, -1),
        };
        let line = &self.rail.line;
        let station = self.rail.station.unwrap_or(line[0]);
        let Some(si) = line.iter().position(|&p| p == station) else {
            return Vec::new();
        };
        // Only run the parallel second track along the straight stretch through
        // the station, so it never wraps around a wide bend or creates a kink.
        let (dx0, dy0) = if si + 1 < line.len() {
            ((line[si + 1].0 - line[si].0).signum(), (line[si + 1].1 - line[si].1).signum())
        } else if si > 0 {
            ((line[si].0 - line[si - 1].0).signum(), (line[si].1 - line[si - 1].1).signum())
        } else {
            (1, 0)
        };
        let (px, py) = if dx0.abs() >= dy0.abs() {
            (0, if side_vec.1 != 0 { -side_vec.1 } else { 1 })
        } else {
            (if side_vec.0 != 0 { -side_vec.0 } else { 1 }, 0)
        };
        let mut lo = si;
        while lo > 0 && si - lo < 14 {
            let p = line[lo - 1];
            let q = line[lo];
            if (q.0 - p.0, q.1 - p.1) != (dx0, dy0) {
                break;
            }
            lo -= 1;
        }
        let mut hi = si;
        while hi + 1 < line.len() && hi - si < 14 {
            let p = line[hi];
            let q = line[hi + 1];
            if (q.0 - p.0, q.1 - p.1) != (dx0, dy0) {
                break;
            }
            hi += 1;
        }
        // Keep 2 straight tiles before any turn so the twin ends cleanly.
        if lo > 0 {
            lo = (lo + 2).min(si);
        }
        if hi + 1 < line.len() {
            hi = hi.saturating_sub(2).max(si);
        }
        let mut out: Vec<(i32, i32)> = Vec::new();
        for i in lo..=hi {
            let (x, y) = line[i];
            let (tx, ty) = (x + px, y + py);
            // B243 stage 4: the second track ends short of a themed world's
            // set piece, as it does at the water.
            if !self.map.in_bounds(tx, ty) || self.map.at(tx, ty).is_water() || self.on_theme_site(tx, ty) {
                if i > si {
                    break;
                }
                out.clear();
                continue;
            }
            // (B273: nor along a street: over it, where the main line crosses
            // it too. It ran for twenty tiles down the carriageway of a fresh
            // city's main street; train and traffic waited for each other.)
            let street = |(x, y): (i32, i32)| self.map.at(x, y).kind.is_lane();
            if line.contains(&(tx, ty)) || (street((tx, ty)) && !street((x, y))) {
                if i > si {
                    break;
                }
                out.clear();
                continue;
            }
            out.push((tx, ty));
        }
        out.dedup();
        out
    }

    /// The freight yard's sidings: three short parallel tracks that branch off
    /// the line into the industrial ground, and a couple of wagons standing on
    /// them (B58).
    fn plan_sidings(&mut self) {
        if self.rail.line.len() < 12 {
            return;
        }
        let Some(seed) = self.district_seed(District::Industrial) else {
            return;
        };
        let line = self.rail.line.clone();
        let station = self.rail.station.unwrap_or(seed);
        // The line tile closest to the industry, at least eight tiles from the
        // station so the yard is not the platform, and on straight track so
        // switches never sit on a bend (B185).
        let mut best: Option<(usize, (i32, i32), (i32, i32), i32)> = None;
        let straight_dir = |x: i32, y: i32, dx: i32, dy: i32, perp: (i32, i32)| -> usize {
            (0..5i32)
                .take_while(|&s| {
                    let (cx, cy) = (x + dx * s, y + dy * s);
                    if !self.straight_at(&line, cx, cy, 1) {
                        return false;
                    }
                    let (tx, ty) = (cx + perp.0, cy + perp.1);
                    if !self.map.in_bounds(tx, ty)
                        || self.map.at(tx, ty).is_water()
                        || line.contains(&(tx, ty))
                    {
                        return false;
                    }
                    [(1, 0), (-1, 0), (0, 1), (0, -1)].into_iter().all(|(ox, oy)| {
                        let lp = (tx + ox, ty + oy);
                        !line.contains(&lp) || self.straight_at(&line, lp.0, lp.1, 1)
                    })
                })
                .count()
        };
        for pad in [4usize, 2] {
            if best.is_some() {
                break;
            }
            for (i, &(x, y)) in line.iter().enumerate() {
                let d = (x - seed.0).abs() + (y - seed.1).abs();
                let ds = (x - station.0).abs() + (y - station.1).abs();
                if ds < 8 || !self.straight_at(&line, x, y, pad) {
                    continue;
                }
                let (ax, ay) = (line[i + 1].0 - x, line[i + 1].1 - y);
                let perp = if ax != 0 {
                    if seed.1 >= y { (0, 1) } else { (0, -1) }
                } else if seed.0 >= x {
                    (1, 0)
                } else {
                    (-1, 0)
                };
                let fwd_len = straight_dir(x, y, ax, ay, perp);
                let bwd_len = straight_dir(x, y, -ax, -ay, perp);
                let dir = if fwd_len >= bwd_len { (ax, ay) } else { (-ax, -ay) };
                if fwd_len.max(bwd_len) < 3 {
                    continue;
                }
                if best.map(|(_, _, _, b)| d < b).unwrap_or(true) {
                    best = Some((i, dir, perp, d));
                }
            }
        }
        let Some((i, (dx, dy), perp, _)) = best else { return };
        let (x, y) = line[i];
        let mut sidings = Vec::new();
        let mut parked = Vec::new();
        for k in 1..=3i32 {
            let mut track = Vec::new();
            for s in 0..5i32 {
                let (tx, ty) = (x + dx * s + perp.0 * k, y + dy * s + perp.1 * k);
                if !self.map.in_bounds(tx, ty)
                    || self.map.at(tx, ty).is_water()
                    || line.contains(&(tx, ty))
                    || [(1, 0), (-1, 0), (0, 1), (0, -1)].into_iter().any(|(ox, oy)| {
                        let lp = (tx + ox, ty + oy);
                        line.contains(&lp) && !self.straight_at(&line, lp.0, lp.1, 1)
                    })
                {
                    break;
                }
                track.push((tx, ty));
            }
            if track.len() >= 3 {
                // A wagon or two standing on each siding.
                if let Some(&w) = track.get(2) {
                    parked.push((w, (k as u8) % 3));
                }
                sidings.extend(track);
            }
        }
        if sidings.is_empty() {
            return;
        }
        // The yard is the box around its sidings.
        let xs: Vec<i32> = sidings.iter().map(|p| p.0).collect();
        let ys: Vec<i32> = sidings.iter().map(|p| p.1).collect();
        let x0 = xs.iter().min().copied().unwrap_or(x);
        let x1 = xs.iter().max().copied().unwrap_or(x);
        let y0 = ys.iter().min().copied().unwrap_or(y);
        let y1 = ys.iter().max().copied().unwrap_or(y);
        // B273: they clear their own ground (only the second track's corridor
        // did, and a city without one kept a bush between the rails).
        self.clear_props(&sidings);
        self.rail.sidings = sidings;
        self.rail.parked_wagons = parked;
        self.rail.yard = Some(Zone {
            x: (x0 - 1).max(1),
            y: (y0 - 1).max(1),
            w: (x1 - x0 + 3).max(3),
            h: (y1 - y0 + 3).max(3),
        });
    }

    /// The tram line: along the main avenue through the founding, from the
    /// oldest street to the downtown edge.
    fn plan_tram(&mut self) -> Vec<(i32, i32)> {
        let (fx, fy) = self.founding;
        let mut line: Vec<(i32, i32)> = Vec::new();
        // The main street is the avenue through the founding (B26b): walk it
        // both ways while it is paved.
        for dir in [-1i32, 1] {
            let mut x = fx;
            for _ in 0..24 {
                let t = self.map.at(x, fy);
                if !t.kind.is_lane() {
                    break;
                }
                line.push((x, fy));
                x += dir;
            }
        }
        line.sort_by_key(|&(x, _)| x);
        line.dedup();
        // Only the stretch inside the picture (B58): the avenue through the
        // founding is what the camera shows, and a stop behind the frame is a
        // stop nobody sees.
        line.retain(|&(x, y)| self.in_view(x, y, 26));
        if line.len() < 8 {
            // No long avenue: run along the longest straight lane row in view.
            line.clear();
            for dy in -10..=10 {
                let y = fy + dy;
                let mut run: Vec<(i32, i32)> = Vec::new();
                for x in (fx - 20).max(2)..=(fx + 20).min(self.map.w - 3) {
                    if self.map.at(x, y).kind.is_lane() {
                        run.push((x, y));
                    } else if !run.is_empty() {
                        break;
                    }
                }
                run.retain(|&(x, y)| self.in_view(x, y, 26));
                if run.len() > line.len() {
                    line = run;
                }
            }
        }
        line
    }

    fn district_seed(&self, d: District) -> Option<(i32, i32)> {
        self.districts
            .as_ref()?
            .iter()
            .find(|(_, dd)| *dd == d)
            .map(|(p, _)| *p)
    }

    /// A free rectangle in a district, for the yard.
    pub(crate) fn zone_in(&self, d: District, size: i32) -> Option<Zone> {
        let (fx, fy) = self.founding;
        for r in 2..24i32 {
            for dy in -r..=r {
                for dx in -r..=r {
                    if dx.abs() != r && dy.abs() != r {
                        continue;
                    }
                    let (x, y) = (fx + dx * 1, fy + dy * 1);
                    if x < 3 || y < 3 || x + size > self.map.w - 3 || y + size > self.map.h - 3 {
                        continue;
                    }
                    if self.district_at(x, y) != d {
                        continue;
                    }
                    let mut ok = true;
                    for ty in y..y + size {
                        for tx in x..x + size {
                            let t = self.map.at(tx, ty);
                            if t.is_water() || t.kind.is_lane() || t.relief() > 1 {
                                ok = false;
                            }
                            // B199: nor on the railway's own ground: a depot
                            // zone over the corridor painted its forecourt over
                            // the beds, and the train ran through the yard
                            // beside its rails.
                            if self.near_land_line(tx, ty, 48) {
                                ok = false;
                            }
                            if self.rail.line.contains(&(tx, ty))
                                || self.rail.twin.contains(&(tx, ty))
                                || self.rail.sidings.contains(&(tx, ty))
                            {
                                ok = false;
                            }
                            if self.lots.iter().any(|l| l.covers(tx, ty)) {
                                ok = false;
                            }
                        }
                    }
                    if ok {
                        return Some(Zone {
                            x,
                            y,
                            w: size,
                            h: size,
                        });
                    }
                }
            }
        }
        None
    }

    /// A waterfront site: a free rectangle on land that meets water **in view**
    /// (B31b item 3). The marina and the port used to be sited inside a named
    /// district, which on a coastal map put them at the map corner where the
    /// sea is — outside the camera's diamond. Now the search runs over the
    /// visible band of the frame and scores by distance to the town, the kind of
    /// water and whether the water is on the camera side (so the ships and
    /// boats are drawn in front of the quay, not behind it).
    pub(crate) fn waterfront_zone(&self, d: District, size: i32, allow_river: bool) -> Option<Zone> {
        let (fx, fy) = self.founding;
        let mut best: Option<(Zone, i32)> = None;
        for y in 2..=(self.map.h - size - 2).max(3) {
            for x in 2..=(self.map.w - size - 2).max(3) {
                // Inside the picture, clear of the edge (B31b item 3): a quay
                // in the corner of the frame is not a waterfront anyone sees.
                if !self.in_frame(
                    x + size / 2,
                    y + size / 2,
                    self.map.at(x + size / 2, y + size / 2).min_level() as i32 * 6,
                    56,
                ) {
                    continue;
                }
                // The footprint has to be dry, flat and empty.
                let mut ok = true;
                'footprint: for ty in y..y + size {
                    for tx in x..x + size {
                        let t = self.map.at(tx, ty);
                        if t.is_water() || t.kind.is_lane() || t.relief() > 1 {
                            ok = false;
                            break 'footprint;
                        }
                        // B199: nor on the railway's ground (a quay on the line's
                        // causeway would paint over its beds).
                        if self.rail.line.contains(&(tx, ty))
                            || self.rail.twin.contains(&(tx, ty))
                            || self.rail.sidings.contains(&(tx, ty))
                        {
                            ok = false;
                            break 'footprint;
                        }
                        // A quay takes its land: the port clears the plots in its
                        // footprint (like the railway corridor). A marina is a
                        // pontoon and does not, so it must find open ground.
                        if !allow_river && self.lots.iter().any(|l| l.covers(tx, ty)) {
                            ok = false;
                            break 'footprint;
                        }
                    }
                }
                if !ok {
                    continue;
                }
                // Below the land line, or its cranes stand in the sky (B58d).
                let mut shape = Vec::new();
                for ty in y..y + size {
                    for tx in x..x + size {
                        shape.push((tx, ty));
                    }
                }
                if !self.clear_of_belt(&shape, 24) {
                    continue;
                }
                // Which water does it face? The sea is best for a marina; a
                // river is enough for the container port (the brief allows it).
                let mut water = 0;
                let mut in_front = 0;
                let mut touching = false;
                for dy in -2..=size + 1 {
                    for dx in -2..=size + 1 {
                        let (wx, wy) = (x + dx, y + dy);
                        if !self.map.in_bounds(wx, wy) || !self.map.at(wx, wy).is_water() {
                            continue;
                        }
                        let k = self.map.water_kind(wx, wy);
                        let value = match k {
                            map::WaterKind::Sea => 3,
                            map::WaterKind::River => {
                                if allow_river {
                                    2
                                } else {
                                    0
                                }
                            }
                            _ => 1,
                        };
                        water = water.max(value);
                        // The quay has to reach the waterline — a 4-neighbour
                        // of the footprint, not a diagonal — otherwise the
                        // cranes stand on a strip of grass (B31b).
                        let along = (0..size).contains(&dx) || (0..size).contains(&dy);
                        if along && (dx == -1 || dy == -1 || dx == size || dy == size) {
                            touching = true;
                        }
                        // The camera looks from +x/+y: water there is in front.
                        if dx >= size / 2 && dy >= size / 2 {
                            in_front = 1;
                        }
                    }
                }
                if water == 0 || !touching {
                    continue;
                }
                let dist = (x - fx).abs() + (y - fy).abs();
                let in_district = self.district_at(x + size / 2, y + size / 2) == d;
                // Near the camera (large x + y) is *in front of* the city: a
                // quay behind the skyline is a quay nobody sees.
                let near = (x + y) / 2;
                let score = dist * 2 - water * 8 - in_front * 6 - near
                    + if in_district { 0 } else { 20 };
                if best.map(|(_, b)| score < b).unwrap_or(true) {
                    best = Some((
                        Zone {
                            x,
                            y,
                            w: size,
                            h: size,
                        },
                        score,
                    ));
                }
            }
        }
        best.map(|(z, _)| z)
    }

    /// The quay takes its land: plots inside the port footprint (and the one
    /// tile road along its edge) are cleared (B31b).
    pub(crate) fn clear_port_plots(&mut self, z: Zone) {
        let before = self.lots.len();
        self.lots.retain(|l| {
            !(l.y..l.y + l.h).any(|ty| (l.x..l.x + l.w).any(|tx| z.contains(tx, ty)))
        });
        let cleared = before - self.lots.len();
        if cleared > 0 {
            self.events.push(crate::Event {
                time: self.time,
                text: format!("the port takes its quay: {cleared} plots cleared"),
            });
        }
    }

    /// A marina: a pontoon **on the water** beside the shore, in view (B31b).
    /// Putting it on land was the reason it kept falling outside the frame: the
    /// only open, plot-free strips on this coast are the beach and the sea.
    pub(crate) fn marina_zone(&self, size: i32) -> Option<Zone> {
        let (fx, fy) = self.founding;
        let port = self.rail.port;
        let mut best: Option<(Zone, i32)> = None;
        // B262 (art bible section 3): a marina is a pontoon walkway one tile
        // (about 3.5 m) wide and `size` long, running straight out from the
        // shore, not a 4x4 raft (about 14 m square). Both orientations.
        for (w, h) in [(1, size), (size, 1)] {
        for y in 6..=(self.map.h - h - 6).max(7) {
            for x in 6..=(self.map.w - w - 6).max(7) {
                if !self.in_frame(
                    x + w / 2,
                    y + h / 2,
                    self.map.at(x + w / 2, y + h / 2).min_level() as i32 * 6,
                    56,
                ) {
                    continue;
                }
                let mut all_water = true;
                let mut sea = 0;
                for ty in y..y + h {
                    for tx in x..x + w {
                        let t = self.map.at(tx, ty);
                        // B262: never in a river or a pond: a pontoon there
                        // shuts the channel.
                        if !t.is_water() || matches!(self.map.water_kind(tx, ty), map::WaterKind::River | map::WaterKind::Pond) {
                            all_water = false;
                            break;
                        }
                        if self.map.water_kind(tx, ty) == map::WaterKind::Sea {
                            sea += 1;
                        }
                    }
                    if !all_water {
                        break;
                    }
                }
                if !all_water {
                    continue;
                }
                // B66: the pontoon has to **touch** the shore — a deck you can
                // step onto, not a raft out in the water. The old rule ("land
                // within two tiles") let a 4x4 pontoon float two tiles off a
                // beach, which drew as a brown grid of deck tiles in the middle
                // of the sea on the islands and lagoon frames. A face-adjacent
                // land tile (not a diagonal) is what a gangway needs.
                let land_at = |tx: i32, ty: i32| {
                    self.map.in_bounds(tx, ty) && !self.map.at(tx, ty).is_water()
                };
                // The short end is what meets the shore (a gangway), and the
                // other end is open water.
                let (e0, e1) = if w == 1 {
                    ((x, y - 1), (x, y + h))
                } else {
                    ((x - 1, y), (x + w, y))
                };
                if land_at(e0.0, e0.1) == land_at(e1.0, e1.1) {
                    continue;
                }
                // The pontoon must be below the land line too (B58d).
                let mut shape = Vec::new();
                for ty in y..y + h {
                    for tx in x..x + w {
                        shape.push((tx, ty));
                    }
                }
                // Well below the land line, out of the haze (it faded to nothing
                // at 24 px; the belt's own fade is 160).
                if !self.clear_of_belt(&shape, 120) {
                    continue;
                }
                let dist = (x - fx).abs() + (y - fy).abs();
                let (sea_n, area) = (sea, w * h);
                // The marina belongs to the high-end quarter and away from the
                // container port: two waterfronts, not one.
                let mut score = dist * 2 - (sea_n * 20) / area;
                if self.district_at(x + w / 2, y + h / 2) != District::HighEnd {
                    score += 40;
                }
                if let Some(p) = port {
                    let (px, py) = p.centre();
                    if (px - x).abs() + (py - y).abs() < 12 {
                        score += 70;
                    }
                }
                if best.map(|(_, b)| score < b).unwrap_or(true) {
                    best = Some((
                        Zone {
                            x,
                            y,
                            w,
                            h,
                        },
                        score,
                    ));
                }
            }
        }
        }
        best.map(|(z, _)| z)
    }

    /// Stack containers in the port zone (the renderer draws them as boxes).
    pub(crate) fn stack_containers(&mut self, z: Zone) {
        let mut rng = self.rng(0xC047);
        for i in 0..(z.w * z.h / 3).max(1) {
            let x = z.x + (i % z.w);
            let y = z.y + (i / z.w) % z.h;
            self.rail.containers.push((x, y, rng.usize(5) as u8));
        }
    }

    /// Advance the trains, trams, boats and planes by `dt` seconds, and put new
    /// ones on the map on their timetable.
    pub fn transport_step(&mut self, dt: f64) {
        self.plan_rail();
        self.rail.tick = self.rail.tick.wrapping_add(1);
        self.rail.clock += dt;
        self.bend_works_step();
        let d = dt as f32;
        self.refresh_layout();
        // B182: where along the line a passenger train's head stands at the
        // station, for a train of `cars` trailing units.
        let stop_at = {
            let si = self.rail.station.and_then(|st| self.rail.line.iter().position(|&p| p == st));
            let half = self.rail.station_build.as_ref().map(|b| b.kind.platform_len() as f32 / 2.0).unwrap_or(1.0).floor();
            move |cars: u8| -> Option<f32> {
                let si = si? as f32;
                // The tail's far end at the platform's first edge.
                let units = cars as f32 + 1.0;
                Some((si - half - 0.5 + units * UNIT_BACK - UNIT_HALF).max(si + half).max(2.5))
            }
        };
        // B188 stage 4: a down train's stop at the far platform, and each
        // freight's siding stop, worked out before the movers are borrowed.
        let down_stops: Vec<Option<f32>> = (0..=9u8).map(|c| self.down_stop(c)).collect();
        // B247: per cargo, how many wagons, and where a train of that length
        // stops (its wagons along the siding, `loading_stop_for`).
        let load_stops: Vec<(u8, Vec<(u8, Option<f32>, Option<f32>)>)> = (0..16u8)
            .map(|c| {
                let by_cars = (0..=12u8)
                    .map(|cars| {
                        let tail = cars as f32 * UNIT_BACK;
                        let lay = &self.rail.layout;
                        (cars, self.loading_stop_for(lay, c, crate::network::UP, tail), self.loading_stop_for(lay, c, crate::network::DOWN, tail))
                    })
                    .collect();
                (c, by_cars)
            })
            .collect();
        // B188: the signal blocks of each direction's route, and which blocks
        // each train stands in (tail to nose) right now.
        let lay = std::mem::take(&mut self.rail.layout);
        let up_bounds = signal_arcs(self.rail.line.windows(2).map(|w| ((w[1].0 - w[0].0).abs() + (w[1].1 - w[0].1).abs()) as f32).sum());
        let down_bounds = signal_arcs(lay.down_len());
        let bounds_of = |dir: u8| if dir == crate::network::DOWN { &down_bounds } else { &up_bounds };
        let mut occ: Vec<(usize, u8, usize, usize)> = self
            .rail
            .movers
            .iter()
            .enumerate()
            .filter(|(_, m)| m.kind == MoverKind::Train)
            .map(|(i, m)| {
                let b = bounds_of(m.line);
                (i, m.line, block_of(b, m.travelled - m.tail_len()), block_of(b, m.travelled + UNIT_HALF))
            })
            .collect();
        // B188 stage 4: where each train is along the line, for the single
        // stretches.
        let span = |mi: usize, m: &Mover, at: f32| -> crate::network::Occ {
            if m.line == crate::network::DOWN {
                crate::network::Occ { mover: mi, dir: m.line, lo: lay.down_li_of(at + UNIT_HALF), hi: lay.down_li_of(at - m.tail_len()) }
            } else {
                crate::network::Occ { mover: mi, dir: m.line, lo: at - m.tail_len(), hi: at + UNIT_HALF }
            }
        };
        let mut spans: Vec<crate::network::Occ> = self
            .rail
            .movers
            .iter()
            .enumerate()
            .filter(|(_, m)| m.kind == MoverKind::Train)
            .map(|(i, m)| span(i, m, m.travelled))
            .collect();
        let mut holds = 0u32;
        let mut failed_now: Vec<(u16, u8, (i32, i32))> = Vec::new();
        // B79 (D91): how much room each boat has ahead, and its lane.
        // B202/D182: where every tram is on its avenue (folded position along
        // the line, which way it runs), for the block rule below.
        let trams: Vec<(usize, f32, bool, f32)> = self
            .rail
            .movers
            .iter()
            .enumerate()
            .filter(|(_, m)| m.kind == MoverKind::Tram)
            .map(|(i, m)| {
                let (p, fwd) = tram_fold(m.travelled, m.route_len());
                (i, p, fwd, m.route_len())
            })
            .collect();
        // ... and the road vehicles in its lanes, which a tram stops behind.
        // (A train waits for one standing on a level crossing, too.)
        let has_train = self.rail.movers.iter().any(|m| m.kind == MoverKind::Train);
        // (Each with its heading: a tram queues behind a car going its way;
        // one crossing or coming the other way gives way to the tram, so the
        // two never wait for each other.)
        let road: Vec<(crate::collide::Aabb, (f32, f32))> = if trams.is_empty() && !has_train {
            Vec::new()
        } else {
            self.traffic.vehicles.iter().filter(|v| !v.wreck).map(|v| (v.footprint(), v.pose().1)).collect()
        };
        for (mi, m) in self.rail.movers.iter_mut().enumerate() {
            let is_boat = matches!(m.kind, MoverKind::Boat | MoverKind::Ferry | MoverKind::Ship);
            // Every boat moves in `isles_step`, where the room around it is
            // known.
            if is_boat {
                continue;
            }
            if m.dwell > 0.0 {
                m.dwell -= d;
                if m.dwell <= 0.0 {
                    m.stock.failed = false;
                }
                continue;
            }
            let mut next = m.travelled + m.speed * d;
            if m.kind == MoverKind::Tram && tram_must_wait(mi, m.travelled, next, m.route_len(), &trams) {
                continue;
            }
            // B202: the head's body a step on, with a little room in front: a
            // car standing there is waited for.
            if m.kind == MoverKind::Tram && !road.is_empty() {
                let ((x, y), dir) = m.tram_pose_at(next + 0.15);
                let head = if dir.0.abs() >= dir.1.abs() {
                    crate::collide::Aabb::around(x, y, 0.3, 0.15)
                } else {
                    crate::collide::Aabb::around(x, y, 0.15, 0.3)
                };
                let (hx, hy) = (x, y);
                let ahead = |b: &crate::collide::Aabb| {
                    let c = b.centre();
                    (c.0 - hx) * dir.0 + (c.1 - hy) * dir.1 > -0.15
                };
                if road.iter().any(|(b, d)| b.overlaps(&head) && ahead(b) && d.0 * dir.0 + d.1 * dir.1 > 0.5) {
                    continue;
                }
            }
            // B202/D182: a train does not run into a car caught on a level
            // crossing: it holds before the crossing until the road is clear.
            if m.kind == MoverKind::Train && !road.is_empty() {
                let (head, dir) = m.head_box(next + 0.6);
                let (hx, hy) = head.centre();
                let ahead = |b: &crate::collide::Aabb| {
                    let c = b.centre();
                    (c.0 - hx) * dir.0 + (c.1 - hy) * dir.1 > -0.5
                };
                if road.iter().any(|(b, _)| b.overlaps(&head) && ahead(b)) {
                    continue;
                }
            }
            if m.kind == MoverKind::Train {
                // B188: block signals. The nose may not pass a signal into a
                // block another train going the same way is in; it stops short
                // of it.
                let bounds = bounds_of(m.line);
                let from = block_of(bounds, m.travelled + UNIT_HALF);
                let to = block_of(bounds, next + UNIT_HALF);
                for b in from + 1..=to {
                    let taken = occ.iter().any(|&(j, dir, t0, t1)| j != mi && dir == m.line && t0 <= b && b <= t1);
                    if taken {
                        next = (bounds[b - 1] - UNIT_HALF - 0.02).max(m.travelled);
                        holds += 1;
                        break;
                    }
                }
                // B188 stage 4: a single stretch is worked one train at a
                // time, and only towards a loop with room (see
                // `Layout::single_clear`). The nose stops half a tile short.
                if lay.two_way {
                    let h0 = span(mi, m, m.travelled);
                    let h1 = span(mi, m, next);
                    for &sec in &lay.singles {
                        let entering = if m.line == crate::network::DOWN {
                            let edge = sec.1 as f32 + 0.5;
                            h0.lo >= edge && h1.lo < edge
                        } else {
                            let edge = sec.0 as f32 - 0.5;
                            h0.hi <= edge && h1.hi > edge
                        };
                        if entering && !lay.single_clear(&spans, mi, m.line, sec) {
                            next = if m.line == crate::network::DOWN {
                                lay.down_arc_of(sec.1 as f32 + 0.52) - UNIT_HALF
                            } else {
                                sec.0 as f32 - 0.52 - UNIT_HALF
                            }
                            .min(next)
                            .max(m.travelled);
                            holds += 1;
                            break;
                        }
                    }
                }
                if let Some(o) = occ.iter_mut().find(|o| o.0 == mi) {
                    o.2 = block_of(bounds, next - m.tail_len());
                    o.3 = block_of(bounds, next + UNIT_HALF);
                }
                if let Some(o) = spans.iter_mut().find(|o| o.mover == mi) {
                    *o = span(mi, m, next);
                }
                // B188: a failure somewhere on the line: the train halts and
                // the crew walk out to it. After the signals, so a failing
                // train never rolls past a red one (the stop is at or behind
                // `next`, inside the blocks just claimed).
                if m.stock.fail_at > 0.0 && m.travelled < m.stock.fail_at && next >= m.stock.fail_at {
                    m.travelled = m.stock.fail_at;
                    // B307: it stands where it failed, not where the step
                    // would have taken it: the trains after it in this step
                    // see its tail still on a single stretch (a down train
                    // was let on to the single line behind a failed up one).
                    if let Some(o) = occ.iter_mut().find(|o| o.0 == mi) {
                        o.2 = block_of(bounds, m.travelled - m.tail_len());
                        o.3 = block_of(bounds, m.travelled + UNIT_HALF);
                    }
                    if let Some(o) = spans.iter_mut().find(|o| o.mover == mi) {
                        *o = span(mi, m, m.travelled);
                    }
                    m.stock.fail_at = 0.0;
                    m.stock.failed = true;
                    m.dwell = FAIL_DWELL;
                    failed_now.push((m.stock.no, m.stock.engine, m.tile()));
                    continue;
                }
            }
            // B182: a passenger train draws up with its carriages along the
            // platform (its tail at the platform's first end, the engine at the
            // far end) and stands there, exactly, instead of stopping wherever
            // its head happened to enter the station tile. A freight runs
            // through. B188 stage 4: a down train at the far platform.
            if m.kind == MoverKind::Train && m.set != 2 && m.cooldown <= 0.0 {
                let stop = if m.line == crate::network::DOWN {
                    down_stops.get(m.cars as usize).copied().flatten()
                } else {
                    stop_at(m.cars)
                };
                if let Some(stop) = stop {
                    if m.travelled < stop && next >= stop {
                        m.travelled = stop;
                        m.dwell = TRAIN_DWELL;
                        m.cooldown = 40.0;
                        continue;
                    }
                }
            }
            // B188 stage 4: a freight calls at its cargo's siding to load.
            if m.kind == MoverKind::Train && m.set == 2 && m.cooldown <= 0.0 {
                let stop = load_stops
                    .iter()
                    .find(|l| l.0 == m.stock.cargo)
                    .and_then(|l| l.1.iter().find(|c| c.0 == m.cars.min(12)))
                    .and_then(|l| if m.line == crate::network::DOWN { l.2 } else { l.1 });
                if let Some(stop) = stop {
                    if m.travelled < stop && next >= stop {
                        m.travelled = stop;
                        m.dwell = crate::network::LOAD_DWELL;
                        m.cooldown = 40.0;
                        continue;
                    }
                }
            }
            m.travelled = next;
            if m.cooldown > 0.0 {
                m.cooldown -= d;
            }
        }
        self.rail.layout = lay;
        self.rail.signal_holds = self.rail.signal_holds.saturating_add(holds);
        for (no, engine, _at) in failed_now {
            if let Some(u) = self.rail.fleet.units.iter_mut().find(|u| u.no == no) {
                u.failures += 1;
            }
            // Told now and then, not every time (D121: lively, not spam).
            if self.time - self.rail.fleet.last_failure_told >= 2.0 * crate::fleet::DAY {
                self.rail.fleet.last_failure_told = self.time;
                if let Some(sp) = crate::fleet::spec(engine) {
                    let h = (no as u64) ^ self.rail.tick;
                    let line = [
                        "the old {name} No. {no} failed on the line; the crew walked out with lamps and spanners",
                        "{name} No. {no} came to a stand between signals, and the guard walked back to protect the train",
                        "a tired {name}, No. {no}, broke down on the main line and held up the trains behind it",
                    ][(h % 3) as usize]
                        .replace("{name}", sp.name)
                        .replace("{no}", &no.to_string());
                    self.push_story(line);
                }
            }
        }
        // Trams call at tram stops, trains at the station and buses at their
        // own line's stops (B31b/B58): a pause, then a cooldown so the mover
        // cannot get stuck on the stop.
        let stops = self.rail.tram_stops.clone();
        let bus_stops: Vec<Vec<(i32, i32)>> = self
            .rail
            .bus_lines
            .iter()
            .map(|l| l.stops.clone())
            .collect();
        for m in &mut self.rail.movers {
            if m.dwell > 0.0 || m.cooldown > 0.0 {
                continue;
            }
            let at = match m.kind {
                MoverKind::Tram => stops.contains(&m.tile()),
                // B182: trains stop in the advance above, at the platform.
                MoverKind::Train => false,
                MoverKind::Bus => bus_stops
                    .get(m.line as usize)
                    .is_some_and(|s| s.contains(&m.tile())),
                _ => false,
            };
            if at {
                m.dwell = match m.kind {
                    MoverKind::Train => 8.0,
                    MoverKind::Bus => 6.0,
                    MoverKind::Tram => 5.0,
                    _ => 4.0,
                };
                m.cooldown = if m.kind == MoverKind::Bus { 25.0 } else { 40.0 };
            }
        }
        // B126: an aircraft that reaches the end of its route turns round. An
        // arrival stands at the gate and leaves again as the next departure; a
        // flying club circuit lands and taxies in, which is a touch-and-go.
        for m in &mut self.rail.movers {
            if m.kind != MoverKind::Aircraft || m.travelled < m.route_len() {
                continue;
            }
            match m.mode {
                1 => {
                    // Landed: taxi back out and take off the other way.
                    m.route.reverse();
                    m.travelled = 0.0;
                    m.mode = 0;
                    m.dwell = 40.0;
                    m.phase = crate::airmotion::reverse_marks(m);
                }
                // B126 r2: a circuit is one route (take-off, the pattern, the
                // landing and the taxi home): at the gate it is done.
                2 => {}
                _ => {}
            }
        }
        // Retire trains that reached the end of the line (a new one follows),
        // and buses and aircraft that finished their run.
        self.rail.movers.retain(|m| match m.kind {
            MoverKind::Boat | MoverKind::Ferry | MoverKind::Ship if m.mode & 0x40 != 0 && m.dwell <= 0.0 => false,
            // B98: a train is gone when its *tail* has left the line, not when
            // the head reaches the last tile (the rest of it used to vanish in
            // one frame).
            MoverKind::Train => m.travelled < m.route_len() + m.tail_len(),
            MoverKind::Bus | MoverKind::Aircraft => m.travelled < m.route_len(),
            _ => true,
        });
        // B188 stage 3: two timetables. Passenger trains run as often as the
        // riders want (the town's size, the hour, the platform crowd); freight
        // as often as the city's flows fill trains. Each keeps its own clock
        // and both wait at the tunnel signal.
        let due_pax = self.rail.clock >= self.rail.next_train;
        let due_freight = self.rail.clock >= self.rail.next_freight;
        // B185: no trains while the track crews widen a bend (the line is shut).
        if self.rail.line.len() > 8 && (due_pax || due_freight) && self.rail.bend_works.is_none() {
            self.refresh_demand();
            let freight = !due_pax;
            // A little jitter, so a timetable does not look metronomic.
            let jitter = self.rail_rng(0x7A11_0002).range_f32(0.85, 1.15) as f64;
            let gap = if freight {
                crate::demand::freight_headway(self.rail.demand.tons())
            } else {
                crate::demand::pax_headway(self.pax_demand())
            } * jitter;
            // B188: the line's first block must be clear (its signal at the
            // tunnel mouth is red while a train is in it): the next train waits
            // in the tunnel and tries again shortly. B188 stage 4: once the
            // station stands in a loop, the trains take turns at running down
            // the line from the far end, and the single stretch at the tunnel
            // must be free.
            let dir = if self.rail.layout.two_way && self.rail.dir_turn % 2 == 1 {
                crate::network::DOWN
            } else {
                crate::network::UP
            };
            let clear = self.portal_clear(dir);
            let next = if freight { &mut self.rail.next_freight } else { &mut self.rail.next_train };
            if !clear {
                *next = self.rail.clock + 6.0;
                self.rail.signal_holds += 1;
            } else {
                *next = self.rail.clock + gap;
                self.spawn_train(freight, dir);
                self.rail.dir_turn = self.rail.dir_turn.wrapping_add(1);
            }
        }
        // Trams: two or three on the avenue, shuttling.
        if self.rail.tram_line.len() > 8 && self.era() >= Era::City {
            let trams = self
                .rail
                .movers
                .iter()
                .filter(|m| m.kind == MoverKind::Tram)
                .count();
            // A night service, not a fleet (B58: the city idles after dark).
            let hod = self.hod();
            let want = if (6.0..23.0).contains(&hod) { 3 } else { 1 };
            if trams < want && self.rail_rng(0x7A11_0006).chance(0.02) {
                // B98: a tram starts from a stop, standing, the way a tram
                // leaves the depot onto the line: never out of thin air in the
                // middle of the avenue.
                let first_stop = self
                    .rail
                    .tram_stops
                    .first()
                    .and_then(|s| self.rail.tram_line.iter().position(|p| p == s));
                // B202: only onto a clear stretch: a tram that started where
                // another stood ran inside it for the rest of the day.
                let start = first_stop.map(|i| i as f32).unwrap_or(0.0);
                let clear = self.rail.movers.iter().filter(|m| m.kind == MoverKind::Tram).all(|m| {
                    let (p, _) = tram_fold(m.travelled, m.route_len());
                    (p - start).abs() > TRAM_GAP + 0.5
                });
                if clear {
                self.rail.movers.push(Mover {
                    kind: MoverKind::Tram,
                    route: self.rail.tram_line.clone(),
                    travelled: first_stop.map(|i| i as f32).unwrap_or(0.0),
                    speed: 1.9,
                    shuttle: true,
                    back: false,
                    cars: 1,
                    lift: 0,
                    dwell: if first_stop.is_some() { 6.0 } else { 0.0 },
                    cooldown: if first_stop.is_some() { 40.0 } else { 0.0 },
                    set: 0,
                    line: 0,
                    mode: 0,
                    phase: 0.0,
                    turn: 0,
                    stock: Default::default(),
                });
                }
            }
        }
        // Boats: on the water nearest the city.
        let legacy_boats = self.rail.movers.iter().filter(|m| m.line == 0 && m.kind == MoverKind::Boat).count();
        if self.rail.clock >= self.rail.next_boat && legacy_boats < 3 {
            self.rail.next_boat = self.rail.clock + self.rail_rng(0x7A11_0007).range_f32(150.0, 420.0) as f64;
            if let Some((route, water)) = self.water_route() {
                let width = if water == map::WaterKind::River {
                    route.iter().map(|&(x, y)| self.water_width(x, y)).fold(f32::MAX, f32::min)
                } else {
                    f32::MAX
                };
                let (set, speed, tow) = self.pick_boat(water, route.len(), width);
                let (turn, back) = self.boat_turn_flags(MoverKind::Boat, set, 0.0, &route, 0);
                self.push_boat(Mover {
                    kind: MoverKind::Boat,
                    route,
                    travelled: 0.0,
                    speed,
                    shuttle: true,
                    back,
                    cars: if tow { 1 } else { 0 },
                    lift: 0,
                    dwell: 0.0,
                    cooldown: 0.0,
                    set,
                    line: 0,
                    mode: 0,
                    phase: 0.0,
                    turn,
                    stock: Default::default(),
                });
                self.rail.boats_seen += 1;
            }
        }
        // A container ship at the port: in from the open water, alongside for a
        // while, out again (B31b).
        if self.rail.port.is_some() && self.rail.clock >= self.rail.next_ship && !self.rail.movers.iter().any(|m| m.line == 0 && m.kind == MoverKind::Ship) {
            self.rail.next_ship = self.rail.clock + self.rail_rng(0x7A11_000C).range_f32(240.0, 600.0) as f64;
            if let Some(route) = self.ship_route() {
                let set = self.pick_ship();
                let (turn, back) = self.boat_turn_flags(MoverKind::Ship, set, 0.0, &route, 0);
                self.push_boat(Mover {
                    kind: MoverKind::Ship,
                    route,
                    travelled: 0.0,
                    speed: 0.5,
                    shuttle: true,
                    back,
                    cars: 0,
                    lift: 0,
                    dwell: 0.0,
                    cooldown: 0.0,
                    set,
                    line: 0,
                    mode: 0,
                    phase: 0.0,
                    turn,
                    stock: Default::default(),
                });
            }
        }
        // Planes: across the sky band now and then. When the city has an
        // airfield they climb out of it (B58: the band's traffic connects to
        // the runway instead of crossing the frame from nowhere).
        if self.rail.clock >= self.rail.next_plane {
            self.rail.next_plane = self.rail.clock + self.rail_rng(0x7A11_0009).range_f32(300.0, 900.0) as f64;
            // Across the *visible* diamond, in front of the camera — a plane on
            // the far side of the map is a plane nobody sees (B31b).
            let (fx, fy) = self.founding;
            let jitter = self.rail_rng(0x7A11_000A).usize(9) as i32 - 4;
            let (mut sx, mut sy) = ((fx - 26).max(2), (fy - 3 + jitter).clamp(3, self.map.h - 4));
            if let Some(ap) = &self.rail.airport {
                if let Some(&(rx, ry)) = ap.runway.last() {
                    sx = rx;
                    sy = ry;
                }
            }
            let (ex, ey) = ((fx + 26).min(self.map.w - 3), (sy + 4).min(self.map.h - 4));
            let start = (sx, sy);
            let end = (ex, ey);
            let lift = 60 + self.rail_rng(0x7A11_000B).usize(60) as i32;
            self.rail.movers.push(Mover {
                kind: MoverKind::Plane,
                route: vec![start, end],
                travelled: 0.0,
                speed: 8.0,
                shuttle: false,
                back: false,
                cars: 0,
                lift,
                dwell: 0.0,
                cooldown: 0.0,
                set: 0,
                line: 0,
                mode: 0,
                phase: 0.0,
                turn: 0,
                stock: Default::default(),
            });
        }
        // B58: buses, ferries, aircraft and the cranes' trolleys.
        self.transit_step(dt);
        self.plan_cranes();
        self.isles_step(dt);
        self.riders_step(d);
        self.rail.movers.retain(|m| {
            m.kind != MoverKind::Plane || m.travelled < m.route_len()
        });
    }

    /// B188: put one of the fleet's sets on the line: the next passenger set
    /// or freight in turn, its cars from the roster as built, its wear, and a
    /// failure if the dice say so.
    pub(crate) fn spawn_train(&mut self, freight: bool, dir: u8) {
        if self.rail.fleet.units.is_empty() {
            self.rail.fleet.checked = 0.0;
            self.depot_step();
        }
        let route = if dir == crate::network::DOWN { self.rail.layout.down.clone() } else { self.rail.line.clone() };
        // B58: the train has to fit the platform: a halt takes two coaches, a
        // terminal six.
        let platform = self
            .rail
            .station_build
            .as_ref()
            .map(|s| s.kind.platform_len())
            .unwrap_or(3);
        // A passenger slot with no passenger set may run a freight set (the
        // line is never idle for want of stock); a freight slot needs freight.
        // B188 stage 4: the sets the hour does not need stay in the yard.
        // And a set already out on the line is not sent out again while
        // another can go.
        let busy: Vec<u16> = self
            .stabled()
            .into_iter()
            .map(|i| self.rail.fleet.units[i].no)
            .chain(self.rail.movers.iter().filter(|m| m.kind == MoverKind::Train).map(|m| m.stock.no))
            .collect();
        // A set is never on the line twice: with every set busy the slot is
        // missed (the timetable slips, as it would).
        let take = |fleet: &mut crate::fleet::Fleet, pax: bool| {
            let free = fleet.units.iter().any(|u| u.pax == pax && !busy.contains(&u.no));
            if free {
                fleet.next_skip(pax, &busy)
            } else {
                None
            }
        };
        let pick = if freight {
            take(&mut self.rail.fleet, false)
        } else {
            take(&mut self.rail.fleet, true).or_else(|| take(&mut self.rail.fleet, false))
        };
        let Some(ui) = pick else {
            return;
        };
        let now = self.time;
        let unit = {
            let u = &mut self.rail.fleet.units[ui];
            u.runs += 1;
            *u
        };
        let Some(sp) = crate::fleet::spec(unit.engine) else {
            return;
        };
        let steam = sp.power == crate::fleet::Power::Steam;
        let multiple = sp.role == crate::fleet::Role::Unit;
        let mut stock = crate::fleet::Stock {
            no: unit.no,
            engine: unit.engine,
            wear: unit.wear_level(now),
            livery: unit.livery,
            ..Default::default()
        };
        let (set, cars, speed) = if unit.pax {
            // B188 stage 4: a passenger set fills its platform (B58: a train
            // fits its platform, never longer, never a stub of it). Demand sets
            // how often sets run and how many are out (the rest stand in the
            // yard); a longer train comes with a longer platform, as the halt
            // becomes a station and then a terminal.
            let tender = if steam { 1 } else { 0 };
            let min = if multiple { 2 } else { 1 };
            // And no longer than the shortest passing loop holds (loops are at
            // least LOOP_MIN tiles, which holds the longest platform's set).
            let cars = pax_cars(platform, steam, multiple).min(self.rail.layout.max_units()).max(min + tender);
            for i in 0..cars.min(8) as usize {
                stock.cars[i] = if steam && i == 0 {
                    crate::fleet::TENDER
                } else if multiple {
                    unit.engine
                } else {
                    unit.coach
                };
            }
            (if multiple { 1u8 } else { 0 }, cars, sp.speed)
        } else {
            // B188 stage 3: a freight train carries one of the city's flows
            // (the farms' grain, the works' goods, the port's containers...):
            // a block of the wagons for that cargo, as many as the flow fills
            // (3 to 8, a steam engine's tender among the eight). Wagons the
            // works built when the train was bought, else today's.
            let era_b = Era::from_index(unit.era_built);
            let built_day = unit.built / crate::fleet::DAY;
            let roll = self.rail_rng(0x7A11_000D).f32();
            let flow = self.rail.demand.pick(roll).cloned();
            let cargo = flow.as_ref().map_or(crate::fleet::Cargo::Goods, |f| f.cargo);
            let wagon = crate::fleet::wagon_for(cargo, built_day, era_b)
                .or_else(|| crate::fleet::wagon_for(cargo, now / crate::fleet::DAY, self.era()))
                .or_else(|| crate::fleet::wagon_for(crate::fleet::Cargo::Goods, built_day, era_b))
                .unwrap_or(crate::fleet::NONE);
            let cap = crate::fleet::spec(wagon).map_or(10, |w| w.capacity);
            let tons = flow.as_ref().map_or(MIN_TONS, |f| f.tons);
            let gap = crate::demand::freight_headway(self.rail.demand.tons());
            let first = if steam { 1 } else { 0 };
            // 5 to 8 units (B58), as many as the flow fills, and no longer
            // than the shortest loop holds.
            let cars = (crate::demand::wagons_for(tons, gap, cap) + first).clamp(5, 8).min(self.rail.layout.max_units());
            for i in 0..cars as usize {
                stock.cars[i] = if i < first as usize { crate::fleet::TENDER } else { wagon };
            }
            stock.cargo = cargo as u8;
            if let Some(f) = &flow {
                let bit = crate::demand::told_bit(f.cargo);
                if self.rail.fleet.told & bit == 0 {
                    self.rail.fleet.told |= bit;
                    let line = crate::demand::first_flow_line(f);
                    self.push_story_t(crate::chronicle::Topic::Tech, 140 + f.cargo as i32, line);
                }
            }
            // A freight runs slower than the engine's top speed.
            (2u8, cars, (sp.speed * 0.82).max(2.4))
        };
        if self.rail_rng(0x7A11_000E).chance(unit.failure_chance(now)) {
            let len = route.windows(2).map(|w| ((w[1].0 - w[0].0).abs() + (w[1].1 - w[0].1).abs()) as f32).sum::<f32>();
            stock.fail_at = self.rail_rng(0x7A11_000F).range_f32(0.25, 0.7) * len;
        }
        // The renderer's palette family rides in `mode` as the era code (B182):
        // early stock reads as town era, mid-century as city, modern as metro.
        let era_code = match sp.palette {
            0 => Era::Town as u8,
            1 => Era::City as u8,
            _ => Era::Metropolis as u8,
        };
        let look = train_look(era_code, unit.livery);
        self.rail.movers.push(Mover {
            kind: MoverKind::Train,
            route,
            travelled: 0.0,
            speed,
            shuttle: false,
            back: false,
            cars,
            lift: 0,
            dwell: 0.0,
            cooldown: 0.0,
            set,
            line: dir,
            mode: look,
            phase: 0.0,
            turn: 0,
            stock,
        });
        self.rail.trains += 1;
    }

    /// The container ship's lane: **along the quay**, two tiles out, so the ship
    /// sits beside the cranes instead of wandering off to the edge of the map
    /// (B31b).
    fn ship_route(&self) -> Option<Vec<(i32, i32)>> {
        let port = self.rail.port?;
        // Every water tile two out from a quay edge tile.
        let mut edge: Vec<(i32, i32)> = Vec::new();
        for ty in port.y..port.y + port.h {
            for tx in port.x..port.x + port.w {
                for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                    let (wx, wy) = (tx + dx * 2, ty + dy * 2);
                    if self.map.in_bounds(wx, wy) && self.map.at(wx, wy).is_water() {
                        edge.push((wx, wy));
                    }
                }
            }
        }
        edge.sort_unstable();
        edge.dedup();
        if edge.len() < 4 {
            return None;
        }
        // Run along whichever axis the edge is longer in.
        let (x0, x1) = (edge[0].0, edge[edge.len() - 1].0);
        let span_x = x1 - x0;
        let span_y = edge.iter().map(|p| p.1).max()? - edge.iter().map(|p| p.1).min()?;
        let mut route = edge;
        if span_x >= span_y {
            route.sort_by_key(|p| (p.0, p.1));
        } else {
            route.sort_by_key(|p| (p.1, p.0));
        }
        // Keep only a connected chain: drop tiles that jump.
        let mut out: Vec<(i32, i32)> = Vec::new();
        for p in route {
            match out.last() {
                Some(&q) if (p.0 - q.0).abs() + (p.1 - q.1).abs() <= 2 => out.push(p),
                None => out.push(p),
                _ => {}
            }
        }
        if out.len() < 4 {
            return None;
        }
        Some(out)
    }

    /// A short route over water **in the frame** near the city: a lake reach, a
    /// river stretch or the sea shelf (B31b: the old walk needed a 4-tile run of
    /// one water kind starting 8–16 tiles out, which most maps do not have, so
    /// no boat ever appeared).
    fn water_route(&self) -> Option<(Vec<(i32, i32)>, map::WaterKind)> {
        // B262: the city's own water first; a town whose only water is a river
        // across the picture (the desert save) gets boats on that.
        self.water_route_within(34).or_else(|| self.water_route_within(110))
    }

    fn water_route_within(&self, limit: i32) -> Option<(Vec<(i32, i32)>, map::WaterKind)> {
        let (fx, fy) = self.founding;
        let mut best: Option<(Vec<(i32, i32)>, i32, map::WaterKind)> = None;
        for y in 2..self.map.h - 3 {
            for x in 2..self.map.w - 3 {
                if !self.map.at(x, y).is_water() {
                    continue;
                }
                // Open water in the picture, near enough to the town to read as
                // the city's water.
                let d = (x - fx).abs() + (y - fy).abs();
                if d > limit {
                    continue;
                }
                if !self.in_frame(x, y, self.map.at(x, y).min_level() as i32 * 6, 40) {
                    continue;
                }
                let kind = self.map.water_kind(x, y);
                // B262: a hull on a river keeps a tile of water all round it,
                // never half on the bank.
                let clear1 = |tx: i32, ty: i32| {
                    (-1..=1).all(|dy| (-1..=1).all(|dx| self.map.in_bounds(tx + dx, ty + dy) && self.map.at(tx + dx, ty + dy).is_water()))
                };
                // (Narrow reaches stay candidates: a rowing boat fits a stream, and
                // `push_boat` rejects a route whose hull and wake would leave
                // the water.)
                if kind == map::WaterKind::River && !clear1(x, y) && self.water_width(x, y) >= crate::waterworks::STREAM_MAX {
                    continue;
                }
                // The longest straight run through here, in both axes.
                let mut runs: Vec<Vec<(i32, i32)>> = Vec::new();
                // A river meanders: its reaches run on the diagonal as often as
                // along an axis (B262).
                let dirs: &[(i32, i32)] = if kind == map::WaterKind::River { &[(1, 0), (0, 1), (1, 1), (1, -1)] } else { &[(1, 0), (0, 1)] };
                for &(dx, dy) in dirs {
                    let mut run = vec![(x, y)];
                    for sgn in [1i32, -1] {
                        let mut cur = (x, y);
                        for _ in 0..20 {
                            let n = (cur.0 + dx * sgn, cur.1 + dy * sgn);
                            if !self.map.in_bounds(n.0, n.1) {
                                break;
                            }
                            if !self.map.at(n.0, n.1).is_water()
                                || self.map.water_kind(n.0, n.1) != kind
                                || (kind == map::WaterKind::River && !clear1(n.0, n.1) && self.water_width(n.0, n.1) >= crate::waterworks::STREAM_MAX)
                            {
                                break;
                            }
                            run.push(n);
                            cur = n;
                        }
                    }
                    run.sort_unstable();
                    run.dedup();
                    runs.push(run);
                }
                runs.sort_by_key(|r| std::cmp::Reverse(r.len()));
                let run = runs.remove(0);
                // B79: not through a jetty's berths.
                if run.len() < 4 || run.iter().any(|&(rx, ry)| self.near_jetty(rx, ry, 2)) {
                    continue;
                }
                // Longest wins, then nearest, then the open kind over a pond.
                let open = match kind {
                    map::WaterKind::Sea => 2,
                    map::WaterKind::River => 1,
                    _ => 0,
                };
                let score = run.len() as i32 * 4 + open * 6 - d;
                if best.as_ref().map(|(_, b, _)| score > *b).unwrap_or(true) {
                    best = Some((run, score, kind));
                }
            }
        }
        best.map(|(r, _, k)| (r, k))
    }

    /// B91: which boat sails this water. The low five bits of the returned
    /// `set` are the boat kit's small-craft index (`render::boats::SMALL`), the
    /// top three the variant (paint, trim, sail, wear). Returns (set, speed,
    /// tows a barge).
    ///
    /// Indices: 0 water taxi, 1 rowing boat, 2 dinghy, 3 sailboat, 4 sloop,
    /// 5 motor yacht, 6 fishing boat, 7 lobster boat, 8 speedboat, 9 kayak,
    /// 10 houseboat, 11 tug, 12 barge.
    fn pick_boat(&self, water: map::WaterKind, route_len: usize, width: f32) -> (u8, f32, bool) {
        let mut rng = self.rail_rng(0x7A11_0008);
        let era = self.era();
        let harbour = self.rail.harbour.is_some() || self.rail.marina.is_some();
        // (kind index, weight): a lake or pond is for rowing and dinghies, a
        // river for barges and tugs, the sea for fishing boats and yachts.
        let mut table: Vec<(u8, u32)> = match water {
            map::WaterKind::Pond | map::WaterKind::Lake => {
                vec![(1, 5), (2, 4), (9, 4), (3, 3), (6, 1), (0, 1), (10, 1)]
            }
            map::WaterKind::River => vec![(12, 4), (11, 3), (0, 2), (1, 3), (9, 2), (6, 2), (2, 1), (5, 1)],
            _ => vec![(3, 4), (6, 4), (4, 2), (7, 2), (2, 1), (0, 1), (5, 1), (8, 1)],
        };
        if harbour {
            for e in table.iter_mut() {
                if matches!(e.0, 6 | 7 | 4 | 5 | 0) {
                    e.1 += 2;
                }
            }
        }
        // Early settlements: oars, sails, nets and plain barges only.
        if era < Era::Town {
            table.retain(|e| matches!(e.0, 1 | 2 | 3 | 6 | 9 | 12 | 10));
        } else if era < Era::City {
            table.retain(|e| !matches!(e.0, 8 | 5));
        }
        // B262: a boat appears only where its beam and draught fit the river.
        if water == map::WaterKind::River {
            table.retain(|e| crate::waterworks::river_boat_ok(e.0, width));
        }
        if table.is_empty() {
            table.push((1, 1));
        }
        let total: u32 = table.iter().map(|e| e.1).sum();
        let mut roll = rng.usize(total as usize) as u32;
        let mut kind = table[0].0;
        for e in &table {
            if roll < e.1 {
                kind = e.0;
                break;
            }
            roll -= e.1;
        }
        let variant = rng.usize(8) as u8;
        let speed = match kind {
            1 | 9 => 0.55,
            2 | 3 | 4 => 0.8,
            10 => 0.4,
            11 | 12 => 0.7,
            8 => 1.7,
            6 | 7 => 0.9,
            _ => 1.1,
        };
        // A tug on a route long enough to tow a barge behind it.
        let tow = kind == 11 && route_len >= 9;
        (kind | (variant << 5), speed, tow)
    }

    /// B91: which ship comes to the port: a container ship at a big port in a
    /// big city, otherwise a coaster. Variant in the top three bits.
    pub(crate) fn ferry_set(&self) -> u8 {
        let mut rng = self.rail_rng(0x7A11_000E);
        // A passenger ferry or a car ferry (the kit decodes even/odd).
        let kind: u8 = if rng.chance(0.5) { 0 } else { 1 };
        kind | ((rng.usize(8) as u8) << 5)
    }

    fn pick_ship(&self) -> u8 {
        let mut rng = self.rail_rng(0x7A11_000D);
        let big = self.era() >= Era::Metropolis || self.rail.port.map(|p| p.w * p.h >= 40).unwrap_or(false);
        let kind: u8 = if big && rng.chance(0.65) { 0 } else { 1 };
        kind | ((rng.usize(8) as u8) << 5)
    }

    /// The movers to draw (trains, trams, boats, planes).
    pub fn transport(&self) -> &[Mover] {
        &self.rail.movers
    }

    /// Is this tile part of the rail line (the renderer bakes the track)?
    pub fn rail_tiles(&self) -> &[(i32, i32)] {
        &self.rail.line
    }

    /// Is the tile a river (a barge may only use the river, a boat the lake/sea)?
    pub fn river_tile(&self, x: i32, y: i32) -> bool {
        self.map.at(x, y).is_water() && self.map.water_kind(x, y) == WaterKind::River
    }

    /// A level crossing is where the rail line meets a street: the renderer draws
    /// the sleepers, the sim only reports the tiles.
    /// B202: the ground box of every tram unit now (the traffic keeps clear).
    pub fn tram_bodies(&self) -> Vec<crate::collide::Aabb> {
        let mut out = Vec::new();
        for m in self.rail.movers.iter().filter(|m| m.kind == MoverKind::Tram) {
            for u in 0..(m.cars as usize + 1).min(9) {
                let ((x, y), d) = m.tram_pose_at((m.travelled - u as f32 * 0.62).max(0.0));
                out.push(if d.0.abs() >= d.1.abs() {
                    crate::collide::Aabb::around(x, y, 0.3, 0.15)
                } else {
                    crate::collide::Aabb::around(x, y, 0.15, 0.3)
                });
            }
        }
        out
    }

    pub fn level_crossings(&self) -> Vec<(i32, i32)> {
        let street = |&(x, y): &(i32, i32)| {
            self.map.at(x, y).kind == Kind::Paved
                || self.map.at(x, y).kind == Kind::Road
                // B199: the airfield's drive is a street where it meets the line.
                || self.rail.airport.as_ref().is_some_and(|a| a.access.contains(&(x, y)))
        };
        self.rail
            .line
            .iter()
            .copied()
            .filter(street)
            // B188 stage 4: and where the second track crosses the same street.
            .chain(self.rail.layout.twin_at.iter().flatten().copied().filter(street))
            .collect()
    }

    /// The gantry cranes at the container port: one trolley per crane, cycling
    /// out over the ship and back while the city is big enough to work it
    /// (B58). Their mast is baked; the trolley and its container are movers, so
    /// they animate on a dirty rect like everything else.
    fn plan_cranes(&mut self) {
        if self.rail.port.is_none() || self.era() < Era::City {
            return;
        }
        if self
            .rail
            .movers
            .iter()
            .any(|m| m.kind == MoverKind::Crane)
        {
            return;
        }
        let Some(p) = self.rail.port else { return };
        let mut quay = 0;
        for ty in p.y..p.y + p.h {
            for tx in p.x..p.x + p.w {
                let water = [(1, 0), (-1, 0), (0, 1), (0, -1)]
                    .iter()
                    .find(|(dx, dy)| self.map.at(tx + dx, ty + dy).is_water())
                    .copied();
                let Some((wx, wy)) = water else { continue };
                quay += 1;
                if quay % 3 != 1 {
                    continue;
                }
                // The route is the quay tile and the water it reaches over, so
                // the pose's direction is the boom's.
                self.rail.movers.push(Mover {
                    kind: MoverKind::Crane,
                    route: vec![(tx, ty), (tx + wx, ty + wy)],
                    travelled: 0.0,
                    speed: 0.0,
                    shuttle: false,
                    back: false,
                    cars: 0,
                    lift: 0,
                    dwell: 0.0,
                    cooldown: 0.0,
                    set: 0,
                    line: 0,
                    mode: 0,
                    phase: (quay as f32 * 0.29).fract(),
                    turn: 0,
                    stock: Default::default(),
                });
            }
        }
    }

    /// The people the transport puts on the street: waiting on the platform,
    /// under the tram and bus shelters, and going in and out of the subway at
    /// rush hour (B58). Deterministic from the tile, the hour and the seed.
    pub fn waiting_figures(&self, hour: f64, out: &mut Vec<crate::people::Figure>) {
        use crate::people::{Figure, Gait, Pose, Prop};
        // Nobody waits for a train at three in the morning.
        if !(6.0..22.0).contains(&hour) {
            return;
        }
        let rush = (7.2..9.4).contains(&hour) || (16.4..18.6).contains(&hour);
        let per_tile = if rush { 2 } else { 1 };
        let mut add = |x: f32, y: f32, k: u32, dir: u8| {
            let r = |s: u32| tile_hash(x.floor() as i32, y.floor() as i32, k * 7 + s, self.seed);
            out.push(Figure {
                x: x + 0.15 + r(1) * 0.6,
                y: y + 0.15 + r(2) * 0.6,
                pose: if r(3) < 0.25 { Pose::Chat } else { Pose::Stand },
                tone: (r(4) * 7.9) as u8,
                child: r(5) < 0.12,
                prop: if r(6) < 0.10 { Prop::Dog } else { Prop::None },
                dir,
                open: false,
                lift: 0,
                gait: Gait::NONE,
            });
        };
        // Tram stops and bus stops: one or two under the shelter.
        for (i, &(x, y)) in self.rail.tram_stops.iter().enumerate() {
            // B202/D182: the platform is beside the rails, not on them. A
            // tram's body fills its tile 0.3 of a tile either side of the
            // centre line, so a passenger waiting at the stop tile's middle
            // stands inside the tram. They wait on the pavement across from
            // the track, at the kerb.
            let along_x = self.rail.tram_line.contains(&(x - 1, y)) || self.rail.tram_line.contains(&(x + 1, y));
            let side = self.rail.tram_stop_sides.get(i).copied().unwrap_or(if along_x { 2 } else { 0 });
            let (dx, dy) = match side {
                1 => (-1, 0),
                2 => (0, 1),
                3 => (0, -1),
                _ => (1, 0),
            };
            let plat = (self.map.in_bounds(x + dx, y + dy) && self.map.at(x + dx, y + dy).kind == map::Kind::Sidewalk)
                .then_some((dx, dy));
            for k in 0..per_tile.min(2) {
                let Some((dx, dy)) = plat else {
                    add(x as f32, y as f32, 31 + i as u32 * 3 + k, 0);
                    continue;
                };
                let dir = match side {
                    1 => 0,
                    3 => 1,
                    2 => 3,
                    _ => 2,
                };
                add(x as f32 + dx as f32, y as f32 + dy as f32, 31 + i as u32 * 3 + k, dir);
            }
        }
        let stops = self.bus_stops();
        for (i, &(x, y, _)) in stops.iter().enumerate() {
            for k in 0..per_tile.min(2) {
                add(x as f32, y as f32, 71 + i as u32 * 3 + k, 0);
            }
        }
        // The subway: only once the entrance is open (stage 4), and at rush
        // hour the crowd on the stairs is what makes the station read.
        if let Some(s) = &self.rail.subway {
            if let Some((stage, _)) = self.subway_works() {
                if stage >= 4 {
                    for (i, st) in s.stations.iter().enumerate() {
                        let (ex, ey, _) = st.entrance;
                        let n = if rush { 3 } else { 1 };
                        for k in 0..n {
                            add(ex as f32, ey as f32, 131 + i as u32 * 5 + k, 0);
                        }
                    }
                }
            }
        }
        // B186: the platform is the riders' (they walk in, wait, board).
        self.rider_figures(out);
        // B188: a broken-down train's crew.
        self.breakdown_crew(out);
    }

    /// B188 stage 5: the main line's signal heads for the renderer: where each
    /// stands (beside the track at its block boundary, on the camera's side),
    /// the way the line runs there, and its aspect: 0 red (a train is in the
    /// block beyond), 1 yellow (a train is in the block after that), 2 green.
    /// The first boundary inside each portal is the tunnel's own signal and is
    /// not drawn.
    pub fn signals_live(&self) -> Vec<((f32, f32), (f32, f32), u8)> {
        let line = &self.rail.line;
        if line.len() <= 8 {
            return Vec::new();
        }
        let lay = &self.rail.layout;
        let spans = self.trains_occ();
        let mut out = Vec::new();
        // B188 stage 4: one row of signals per direction. A block is taken by a
        // train going the same way anywhere in it, or by a train coming the
        // other way where the block runs on single line.
        let dirs: &[u8] = if lay.two_way { &[crate::network::UP, crate::network::DOWN] } else { &[crate::network::UP] };
        for &dir in dirs {
            let down = dir == crate::network::DOWN;
            let route = if down { lay.down.clone() } else { line.clone() };
            let len: f32 = route.windows(2).map(|w| ((w[1].0 - w[0].0).abs() + (w[1].1 - w[0].1).abs()) as f32).sum();
            let bounds = signal_arcs(len);
            let li = |arc: f32| if down { lay.down_li_of(arc) } else { arc };
            let taken = |b: usize| -> bool {
                // Block b runs from bounds[b-1] (or 0) to bounds[b] (or the end).
                if b > bounds.len() {
                    return false;
                }
                let a0 = if b == 0 { -50.0 } else { bounds[b - 1] };
                let a1 = bounds.get(b).copied().unwrap_or(len + 50.0);
                let (l0, l1) = (li(a0), li(a1));
                let (lo, hi) = (l0.min(l1), l0.max(l1));
                spans.iter().any(|o| {
                    let over = o.hi > lo && o.lo < hi;
                    if !over {
                        return false;
                    }
                    if o.dir == dir {
                        return true;
                    }
                    // Coming the other way: only where it shares the track.
                    lay.two_way
                        && lay.singles.iter().any(|&(s0, s1)| {
                            let (s0, s1) = (s0 as f32 - 0.5, s1 as f32 + 0.5);
                            o.hi.min(hi).min(s1) > o.lo.max(lo).max(s0)
                        })
                })
            };
            let probe = Mover {
                kind: MoverKind::Train,
                route,
                travelled: 0.0,
                speed: 0.0,
                shuttle: false,
                back: false,
                cars: 0,
                lift: 0,
                dwell: 0.0,
                cooldown: 0.0,
                set: 0,
                line: dir,
                mode: 0,
                phase: 0.0,
                turn: 0,
                stock: Default::default(),
            };
            for (i, &arc) in bounds.iter().enumerate() {
                // Signal i stands at the start of block i + 1, a little before
                // the boundary so the train stops with its nose beside it.
                let ((x, y), dir_v) = probe.boat_pose_at(arc - UNIT_HALF, 0.0);
                let n = (dir_v.0 * dir_v.0 + dir_v.1 * dir_v.1).sqrt().max(1e-3);
                let (dx, dy) = (dir_v.0 / n, dir_v.1 / n);
                // The perpendicular towards the camera (+x +y is nearer): the up
                // signals stand on the near side, the down ones on the far side
                // (beyond the second track where there is one).
                let (mut px, mut py) = (-dy, dx);
                if px + py < 0.0 {
                    px = -px;
                    py = -py;
                }
                let pos = if down {
                    let k = lay.down_li_of(arc - UNIT_HALF).round().max(0.0) as usize;
                    match (lay.twin_at.get(k).copied().flatten(), line.get(k)) {
                        (Some(t), Some(&l)) => {
                            // Away from the main line, beyond the second track.
                            let (ox, oy) = ((t.0 - l.0) as f32, (t.1 - l.1) as f32);
                            (x + ox * 0.62, y + oy * 0.62)
                        }
                        _ => (x - px * 0.62, y - py * 0.62),
                    }
                } else {
                    (x + px * 0.62, y + py * 0.62)
                };
                let aspect = if taken(i + 1) {
                    0
                } else if taken(i + 2) {
                    1
                } else {
                    2
                };
                out.push((pos, (dx, dy), aspect));
            }
        }
        out
    }

    /// B188 stage 5: the crew of a failed train: the driver climbs down from
    /// the cab and walks to the front to look the engine over, the guard walks
    /// up from the back of the train; both work beside the engine and climb
    /// back in before it goes on.
    fn breakdown_crew(&self, out: &mut Vec<crate::people::Figure>) {
        for m in self.rail.movers.iter().filter(|m| m.kind == MoverKind::Train && m.stock.failed && m.dwell > 0.0) {
            let t = FAIL_DWELL - m.dwell; // seconds since it stopped
            let left = m.dwell; // seconds until it goes on
            let head = m.travelled;
            let tail = m.travelled - m.tail_len();
            let side = |arc: f32| -> ((f32, f32), (f32, f32)) {
                let ((x, y), dir) = m.boat_pose_at(arc, 0.0);
                let n = (dir.0 * dir.0 + dir.1 * dir.1).sqrt().max(1e-3);
                let (dx, dy) = (dir.0 / n, dir.1 / n);
                let (mut px, mut py) = (-dy, dx);
                if px + py < 0.0 {
                    px = -px;
                    py = -py;
                }
                ((x + px * 0.7, y + py * 0.7), (dx, dy))
            };
            const WALK: f32 = 0.9; // tiles a second
            // Where each one is going and how far along they are.
            let crew = [
                // The driver: cab (just behind the nose) to the front buffer.
                (head - 0.4, head + 0.5, 3u8),
                // The guard: the back of the train to the engine's side.
                (tail + 0.3, head - 1.0, 5u8),
            ];
            for (k, &(from, to, tone)) in crew.iter().enumerate() {
                let start = 1.5 + k as f32 * 2.0; // stepping down
                let dist = (to - from).abs();
                let walk_t = dist / WALK;
                let back_at = walk_t + 1.0; // seconds before leaving to start back
                let (arc, pose, toward) = if t < start {
                    continue;
                } else if left < back_at {
                    // Walking back to their door.
                    let s = ((back_at - left) * WALK).min(dist);
                    (to + (from - to).signum() * s, if s >= dist { crate::people::Pose::Stand } else { crate::people::Pose::Walk }, from)
                } else if t < start + walk_t {
                    let s = (t - start) * WALK;
                    (from + (to - from).signum() * s, crate::people::Pose::Walk, to)
                } else {
                    (to, crate::people::Pose::Work, to + 0.5)
                };
                let ((x, y), (dx, dy)) = side(arc);
                let fwd = if toward >= arc { 1.0 } else { -1.0 };
                let (fx, fy) = (dx * fwd, dy * fwd);
                let dir = if fx.abs() >= fy.abs() {
                    if fx >= 0.0 { 0 } else { 2 }
                } else if fy >= 0.0 {
                    1
                } else {
                    3
                };
                out.push(crate::people::Figure {
                    x,
                    y,
                    pose,
                    tone,
                    child: false,
                    prop: crate::people::Prop::None,
                    dir,
                    open: false,
                    lift: 0,
                    gait: if pose == crate::people::Pose::Walk { crate::people::Gait::along(arc.abs()) } else { crate::people::Gait::NONE },
                });
            }
        }
    }
}

/// A cheap deterministic hash in `0..1` from a tile, a salt and the seed.
fn tile_hash(x: i32, y: i32, k: u32, seed: u64) -> f32 {
    let mut h = (x as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ (y as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F)
        ^ (k as u64).wrapping_mul(0x1656_67B1_9E37_79F9)
        ^ seed;
    h ^= h >> 33;
    h = h.wrapping_mul(0xFF51_AFD7_ED55_8CCD);
    h ^= h >> 33;
    (h % 10_000) as f32 / 10_000.0
}

#[cfg(test)]
mod pose_flip_tests {
    use super::*;

    fn angle_deg(a: (f32, f32), b: (f32, f32)) -> f32 {
        let la = (a.0 * a.0 + a.1 * a.1).sqrt();
        let lb = (b.0 * b.0 + b.1 * b.1).sqrt();
        if la < 1e-4 || lb < 1e-4 {
            return 0.0;
        }
        ((a.0 * b.0 + a.1 * b.1) / (la * lb)).clamp(-1.0, 1.0).acos().to_degrees()
    }

    #[test]
    fn boat_turns_smoothly_at_route_ends_and_corners_at_30fps() {
        let dt = 1.0f32 / 30.0;
        for (mode, label) in [
            (0u8, "tight"),
            (BOAT_START_WIDE | BOAT_END_WIDE, "wide"),
            (BOAT_START_WIDE | BOAT_END_WIDE | BOAT_END_NEG, "wide-neg"),
        ] {
            let mut m = Mover {
                kind: MoverKind::Boat,
                route: vec![(10, 10), (16, 10), (16, 16)],
                travelled: 0.0,
                speed: 1.8,
                shuttle: true,
                back: false,
                cars: 0,
                lift: 0,
                dwell: 0.0,
                cooldown: 0.0,
                set: 0,
                line: 0,
                mode: 0,
                phase: 0.0,
                // B307: the turn flags live in `turn`.
                turn: mode,
                stock: Default::default(),
            };
            let cyc = m.route_len() * 2.0;
            let steps = ((cyc / (m.speed * dt)) as usize) + 10;
            let mut prev_dir = m.pose().1;
            let mut prev_bdir = m.boat_pose().1;
            let mut max_deg = 0.0f32;
            for _ in 0..steps {
                m.travelled += m.speed * dt;
                let dir = m.pose().1;
                let bdir = m.boat_pose().1;
                max_deg = max_deg.max(angle_deg(prev_dir, dir)).max(angle_deg(prev_bdir, bdir));
                prev_dir = dir;
                prev_bdir = bdir;
            }
            assert!(
                max_deg <= 20.0,
                "boat ({label}) turned {max_deg:.2} deg in one 30fps frame (> 20)"
            );
        }
    }

    #[test]
    fn aircraft_turns_smoothly_through_runway_and_gate_turns_at_30fps() {
        let dt = 1.0f32 / 30.0;
        let ap = crate::transit::Airport {
            stage: crate::transit::AirportStage::International,
            runway: (10..22).map(|x| (x, 20)).collect(),
            width: crate::transit::AIRPORT_WIDTH,
            taxiway: (10..22).map(|x| (x, 23)).collect(),
            terminal: Zone { x: 11, y: 26, w: 4, h: 2 },
            apron: Zone { x: 11, y: 24, w: 6, h: 2 },
            hangar: None,
            tower: None,
            gate: (12, 24),
            windsock: (11, 19),
            access: vec![(12, 28)],
            parked: vec![(12, 24)],
            paved_at: 0.0,
        };
        // (B307: the route now takes the sim's ground for the climb-out, B126 r2.)
        let sim = crate::Sim::new(3, crate::Pace::Month, 71, 71);
        for arrival in [false, true] {
            let (route, ext, n) = sim.runway_route(&ap, arrival, 0);
            let mut m = Mover {
                kind: MoverKind::Aircraft,
                route,
                travelled: 0.0,
                speed: 5.2,
                shuttle: false,
                back: false,
                cars: 0,
                lift: 0,
                dwell: 0.0,
                cooldown: 0.0,
                set: 0,
                line: 0,
                mode: if arrival { 1 } else { 0 },
                phase: 0.0,
                turn: 0,
                stock: Default::default(),
            };
            // B307: the heading that is drawn is B126 r2's attitude (its own
            // smoothed path), at the speed it flies there.
            m.phase = crate::airmotion::pack_marks(ext as f32, n as f32);
            let len = m.route_len();
            let mut prev_dir = crate::airmotion::attitude(&m).heading;
            let mut max_deg = 0.0f32;
            let mut steps = 0;
            while m.travelled < len && steps < 200_000 {
                m.travelled += crate::airmotion::speed(&m, m.travelled).max(0.2) * dt;
                let dir = crate::airmotion::attitude(&m).heading;
                max_deg = max_deg.max(angle_deg(prev_dir, dir));
                prev_dir = dir;
                steps += 1;
            }
            assert!(
                max_deg <= 20.0,
                "aircraft (arrival={arrival}) turned {max_deg:.2} deg in one 30fps frame (> 20)"
            );
        }
    }

    #[test]
    fn bus_mover_turns_smoothly_through_terminus_u_turn_at_30fps() {
        let dt = 1.0f32 / 30.0;
        let route: Vec<(i32, i32)> = (10..=22)
            .map(|x| (x, 10))
            .chain((10..22).rev().map(|x| (x, 10)))
            .collect();
        let mut m = Mover {
            kind: MoverKind::Bus,
            route,
            travelled: 0.0,
            speed: 1.1,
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
        };
        let len = m.route_len();
        let steps = ((len / (m.speed * dt)) as usize) + 2;
        let mut prev_dir = m.pose().1;
        let mut max_deg = 0.0f32;
        for _ in 0..steps {
            m.travelled += m.speed * dt;
            let dir = m.pose().1;
            max_deg = max_deg.max(angle_deg(prev_dir, dir));
            prev_dir = dir;
        }
        assert!(
            max_deg <= 20.0,
            "bus mover turned {max_deg:.2} deg in one 30fps frame (> 20)"
        );
    }

    #[test]
    fn bus_mover_turns_smoothly_at_30fps() {
        let dt = 1.0f32 / 30.0;
        let mut route: Vec<(i32, i32)> = (10..=18).map(|x| (x, 10)).collect();
        route.extend((11..=16).map(|y| (18, y)));
        route.extend((11..16).rev().map(|y| (18, y)));
        route.extend((10..=18).rev().map(|x| (x, 10)));
        let mut m = Mover {
            kind: MoverKind::Bus,
            route,
            travelled: 0.0,
            speed: 1.25,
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
        };
        let len = m.route_len();
        let steps = ((len / (m.speed * dt)) as usize) + 2;
        let mut prev_dir = m.pose().1;
        let mut max_deg = 0.0f32;
        for _ in 0..steps {
            m.travelled += m.speed * dt;
            let dir = m.pose().1;
            max_deg = max_deg.max(angle_deg(prev_dir, dir));
            prev_dir = dir;
        }
        assert!(max_deg <= 20.0, "bus mover turned {max_deg:.2} deg in one 30fps frame (> 20)");
    }

    #[test]
    fn boat_turn_flags_use_hull_rule_to_fall_back_on_land_and_deck() {
        let mut s = Sim::new(7, crate::Pace::Month, 32, 32);
        s.rail.isles.jetties.clear();
        s.rail.harbour = None;
        s.rail.marina = None;
        for y in 0..32 {
            for x in 0..32 {
                let t = if (4..28).contains(&x) && (4..28).contains(&y) {
                    map::Tile::new(0, map::Kind::Water)
                } else {
                    map::Tile::new(1, map::Kind::Grass)
                };
                s.map.set(x, y, t);
            }
        }
        let path = vec![(10, 16), (18, 16)];
        // Open water grants wide P-turns at both ends.
        let (mode_open, _) = s.boat_turn_flags(MoverKind::Boat, 0, 0.0, &path, 0);
        assert_ne!(mode_open & BOAT_START_WIDE, 0, "open start should allow wide turn");
        assert_ne!(mode_open & BOAT_END_WIDE, 0, "open end should allow wide turn");

        // Land just below `(18, 16)` blocks the +side P-turn sweep -> flips to -side.
        s.map.set(17, 17, map::Tile::new(1, map::Kind::Grass));
        let (mode_one_side, _) = s.boat_turn_flags(MoverKind::Boat, 0, 0.0, &path, 0);
        assert_ne!(mode_one_side & BOAT_END_WIDE, 0, "other side still clear");
        assert_ne!(mode_one_side & BOAT_END_NEG, 0, "should swing opposite the shore");

        // Land on both flanks at the far end forces fallback to tight turnaround.
        s.map.set(17, 15, map::Tile::new(1, map::Kind::Grass));
        let (mode_tight_end, _) = s.boat_turn_flags(MoverKind::Boat, 0, 0.0, &path, 0);
        assert_eq!(mode_tight_end & BOAT_END_WIDE, 0, "both flanks blocked -> tight turn");

        // Clear land, then block start end's flanks with a jetty deck/berth.
        s.map.set(17, 17, map::Tile::new(0, map::Kind::Water));
        s.map.set(17, 15, map::Tile::new(0, map::Kind::Water));
        s.rail.isles.jetties.push(crate::isles::Jetty {
            isle: 0,
            isle_id: 1,
            shore: (9, 16),
            dir: (1, 0),
            deck: vec![(10, 16), (11, 16), (12, 16)],
            level: 1,
            home: true,
        });
        let (mode_deck, _) = s.boat_turn_flags(MoverKind::Boat, 0, 0.0, &path, 0);
        assert_eq!(mode_deck & BOAT_START_WIDE, 0, "jetty deck/berth end stays tight");

        // A route pushed across shore trims back or rejects rather than sweeping hull onto land.
        s.rail.isles.jetties.clear();
        let bad = Mover {
            kind: MoverKind::Boat,
            route: vec![(2, 16), (3, 16), (4, 16), (5, 16)],
            travelled: 0.0,
            speed: 1.2,
            shuttle: true,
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
        };
        assert!(!s.push_boat(bad), "entirely shore-clipped short route must be rejected");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zone_in_never_places_depot_or_yard_near_land_line() {
        let vp = map::world_for_viewport(1920, 1080);
        let mut sim = Sim::new(7, crate::Pace::Month, vp.w, vp.h);
        sim.horizon_px = 324;
        // Move founding right onto the horizon margin and ensure every tile
        // outside `near_land_line` is water so any placement would have to land
        // inside `near_land_line`.
        let near = (0..sim.map.h)
            .flat_map(|ty| (0..sim.map.w).map(move |tx| (tx, ty)))
            .find(|&(tx, ty)| {
                sim.near_land_line(tx, ty, 40) && !sim.near_frame(tx, ty, 12)
            })
            .expect("a tile near land_line");
        sim.founding = near;
        for ty in 0..sim.map.h {
            for tx in 0..sim.map.w {
                let mut t = map::Tile::flat(2);
                t.kind = if sim.near_land_line(tx, ty, 48) { map::Kind::Grass } else { map::Kind::Water };
                sim.map.set(tx, ty, t);
            }
        }
        let d = sim.district_at(near.0, near.1);
        assert!(
            sim.zone_in(d, 4).is_none(),
            "{d:?}: zone_in placed a zone inside near_land_line around {near:?}"
        );
    }
}
