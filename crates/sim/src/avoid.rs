//! B94/D91: road vehicles keep clear of each other, of people on the road and of
//! wrecks; and when the avoidance fails, it is a real crash, with a response.
//!
//! One step looks like this (`Sim::traffic_step` calls both halves):
//!
//! 1. `avoid_plan`: for every vehicle, sweep its footprint along its route for
//!    the distance it needs to stop, and find the first thing it would hit that
//!    it has to give way to. The answer is a speed cap: slow enough to stop a
//!    safe gap short (`cap_for`), and no slower than the vehicle in front.
//! 2. The caller ramps each vehicle's speed towards its target, never above
//!    the cap, and rolls the dice for a lapse as a vehicle starts to brake.
//! 3. `collision_step`: a vehicle that had a lapse and now touches another is a
//!    crash. Both stop where they hit, a scene is opened, the response is sent
//!    on a timetable, the queue behind looks for another way round, and when
//!    the tow truck has done its work the road is cleared.

use crate::collide::Aabb;
use crate::people::Figure;
use crate::traffic::{Vehicle, VehicleKind};
use crate::Sim;

/// What is holding a vehicle back.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Hit {
    None,
    Vehicle,
    Wreck,
    Person,
    /// Waiting at a junction for its turn.
    Junction,
}

/// One vehicle's verdict for this step: the fastest it may go, and why.
#[derive(Clone, Copy, Debug)]
pub struct Avoid {
    pub cap: f32,
    pub hit: Hit,
    /// Which vehicle it is giving way to (`u16::MAX`: none or a person).
    pub by: u16,
}

/// A crash scene: where it happened, when, and which of the response has been
/// sent.
#[derive(Clone, Debug)]
pub struct Crash {
    pub pos: (f32, f32),
    pub tile: (i32, i32),
    /// Traffic clock at the moment of impact.
    pub t0: f64,
    /// The headings of the two vehicles, for the queue zone behind them.
    pub heads: [(f32, f32); 2],
    pub police: bool,
    pub ambulance: bool,
    pub tow: bool,
    /// When the tow truck reached the scene.
    pub tow_at: Option<f64>,
    /// Debris layout seed.
    pub seed: u32,
}

/// Comfortable braking, tiles per second squared (the speed ramp can do 1.15).
pub(crate) const BRAKE: f32 = 0.9;
/// The hardest a vehicle in front can stop (the speed ramp's own limit).
const LEAD_BRAKE: f32 = 1.15;
/// The gap kept at a standstill, in front of the bumper.
const STANDSTILL: f32 = 0.26;
/// Seconds of a moving vehicle's travel that count as the space it occupies.
const AHEAD: f32 = 1.1;
/// The time gap, seconds.
const HEADWAY: f32 = 0.38;
/// B273: how far on (tiles) a body has to be further off a tram it touches to
/// count as leaving it.
const LEAVING: f32 = 0.3;
/// Seconds a driver waits for a person in the road before creeping on.
const PATIENCE: f32 = 1.2;
/// Base chance that one braking encounter fails, per unit of sim pace (a day
/// pace passes thirty sim seconds a second, so it has thirty times the chance
/// per encounter: crashes are about the sim's weeks, not the wall clock's).
pub const CRASH_BASE: f32 = 4.5e-6;

fn mix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

fn unit(x: u64) -> f32 {
    (mix64(x) >> 40) as f32 / (1u64 << 24) as f32
}

pub(crate) fn route_len(v: &Vehicle) -> f32 {
    v.route
        .windows(2)
        .map(|w| ((w[1].0 - w[0].0).abs() + (w[1].1 - w[0].1).abs()) as f32)
        .sum()
}

/// The fastest a vehicle may go that still stops `gap` tiles short of whatever
/// is ahead, even if that stops dead as hard as it can (`LEAD_BRAKE`): the
/// two stopping distances must fit in the gap, `v^2/2b <= gap + vj^2/2b_lead`.
pub(crate) fn cap_for(gap: f32, vel: f32, lead: f32) -> f32 {
    let g = (gap - HEADWAY * vel).max(0.0);
    (2.0 * BRAKE * g + BRAKE / LEAD_BRAKE * lead * lead).sqrt()
}

impl Vehicle {
    /// A responder at rest on its scene.
    pub fn done_scene(&self) -> bool {
        self.scene && (self.done() || self.em.parked)
    }
}

impl Sim {
    /// Is this figure out where the cars are: their box reaches the
    /// carriageway (they are on it, or stepping out past the kerb), or they are
    /// out in a car place whose ground the cars drive in.
    fn on_the_road(&self, f: &Figure) -> bool {
        let (tx, ty) = (f.x.floor() as i32, f.y.floor() as i32);
        self.map.in_bounds(tx, ty)
            && (crate::sidewalks::box_reaches_road(&self.map, f.x, f.y) || self.traffic.drv_tiles.contains(&(tx, ty)))
    }

    /// Is this figure's own ground the road: their centre is on the carriageway
    /// (the kerb band and the corner wedge are pavement), or they are out in a
    /// car place whose ground the cars drive in. Somebody merely walking down
    /// the pavement by the kerb is not, however close to it: they are handled
    /// by the swept-walker test, which can tell a sideways step off it from a
    /// walk along it.
    fn in_the_lane(&self, f: &Figure) -> bool {
        let (tx, ty) = (f.x.floor() as i32, f.y.floor() as i32);
        if !self.map.in_bounds(tx, ty) {
            return false;
        }
        if self.traffic.drv_tiles.contains(&(tx, ty)) {
            return true;
        }
        crate::sidewalks::on_carriageway(&self.map, f.x, f.y)
    }

    /// Diagnostics for the shot tools: the traffic clock, when the near people
    /// were last rebuilt, how many are kept, how many walkers the cars see.
    pub fn walker_debug(&self) -> (f64, f64, usize, usize) {
        (self.traffic.clock, self.traffic.ped_near_at, self.traffic.ped_near.len(), self.traffic.walkers.len())
    }

    /// The people standing or walking on a lane, refreshed twice a second.
    fn refresh_walkers(&mut self) {
        if self.traffic.clock - self.traffic.walkers_at < 0.08 && self.traffic.walkers_at > 0.0 {
            return;
        }
        self.traffic.walkers_at = self.traffic.clock.max(1e-6);
        self.refresh_drv_tiles();
        if self.traffic.cross_n != self.stats.lane_tiles || self.traffic.cross_tiles.is_empty() {
            let set: std::collections::HashSet<(i32, i32)> = self
                .lane_tiles()
                .into_iter()
                .filter(|&(x, y)| crate::sidewalks::is_crossing(&self.map, x, y))
                .collect();
            self.traffic.cross_tiles = set;
            self.traffic.cross_n = self.stats.lane_tiles;
        }
        if self.traffic.vehicles.is_empty() {
            self.traffic.walkers.clear();
            self.traffic.crossings.clear();
            return;
        }
        // B94d: only the people near the carriageway are looked at each time.
        // The whole city's people are rebuilt when the copy of them is stale
        // (a walker moves a twentieth of a tile a second), the near ones are
        // walked on by their heading and given the courtesy at the kerb (which
        // depends on the cars of this very step) here.
        const STALE: f64 = 0.5;
        if self.traffic.ped_near_at <= 0.0 || self.traffic.clock - self.traffic.ped_near_at >= STALE {
            let mut all = std::mem::take(&mut self.traffic.ped_scratch);
            self.people_view_raw_gridded(&mut all);
            self.refresh_drv_tiles();
            let drv = &self.traffic.drv_tiles;
            let map = &self.map;
            let near = |x: f32, y: f32| {
                let (tx, ty) = (x.floor() as i32, y.floor() as i32);
                if !map.in_bounds(tx, ty) {
                    return false;
                }
                if drv.contains(&(tx, ty)) {
                    return true;
                }
                map.at(tx, ty).kind.is_lane()
                    || [(0, -1), (1, 0), (0, 1), (-1, 0)]
                        .iter()
                        .any(|&(dx, dy)| map.in_bounds(tx + dx, ty + dy) && map.at(tx + dx, ty + dy).kind.is_lane())
            };
            let mut keep = std::mem::take(&mut self.traffic.ped_near);
            keep.clear();
            keep.extend(all.iter().filter(|f| near(f.x, f.y)).cloned());
            self.traffic.ped_near = keep;
            self.traffic.ped_scratch = all;
            self.traffic.ped_near_at = self.traffic.clock;
        }
        let age = (self.traffic.clock - self.traffic.ped_near_at).max(0.0) as f32;
        let mut buf = std::mem::take(&mut self.traffic.ped_work);
        buf.clear();
        buf.extend(self.traffic.ped_near.iter().cloned());
        if age > 0.0 {
            // 0.065 tile/s: the mean of the walking speeds in `people.rs`.
            let step = 0.065 * age;
            for f in buf.iter_mut().filter(|f| f.pose == crate::people::Pose::Walk) {
                match f.dir {
                    0 => f.x += step,
                    1 => f.y += step,
                    2 => f.x -= step,
                    _ => f.y -= step,
                }
            }
        }
        if self.motor_traffic() {
            self.keep_to_pavement(&mut buf);
        }
        let walkers: Vec<(f32, f32, u8)> = buf
            .iter()
            .filter(|f| {
                f.pose == crate::people::Pose::Walk
                    // B94d: only where a person can really step out: a crossing
                    // (a junction or its mouth), a car place, or the carriageway
                    // itself. A walker at the kerb of a plain stretch of street is
                    // held at the kerb by `keep_to_pavement` whenever they step
                    // off it; a stream of them (a corridor that crosses mid-block)
                    // held the traffic for ever as "about to step out".
                    && (self.traffic.cross_tiles.contains(&(f.x.floor() as i32, f.y.floor() as i32))
                        || self.in_the_lane(f))
                    && self.on_the_road(f)
            })
            .map(|f| (f.x, f.y, f.dir))
            .collect();
        self.traffic.walkers = walkers;
        // B98: the tiles somebody is on the carriageway of right now. A person
        // standing on it (caught mid-crossing) blocks just as hard: a car must
        // not drive through a still person on the road. Only somebody whose
        // ground is the road goes on this list: a line of walkers down the
        // pavement is not a crossing, and holding a street for them holds it
        // for ever (the swept test above is what covers a step off the kerb).
        let mut cross: Vec<(i32, i32)> = buf
            .iter()
            .filter(|f| self.in_the_lane(f) && matches!(f.pose, crate::people::Pose::Walk | crate::people::Pose::Stand))
            .map(|f| (f.x.floor() as i32, f.y.floor() as i32))
            .collect();
        cross.sort_unstable();
        cross.dedup();
        self.traffic.crossings = cross;
        self.traffic.ped_work = buf;
    }

    /// Everything a vehicle has to give way to, this step: the speed cap each
    /// one must stay under so it stops short of whatever is in its path.
    pub(crate) fn avoid_plan(&mut self) -> Vec<Avoid> {
        let shut = self.shut_crossings();
        self.avoid_plan_with(&shut)
    }

    /// `avoid_plan`, with the shut level crossings already known.
    ///
    /// Two halves. Following: each vehicle looks along its own path for the
    /// vehicle in front, a wreck or a person, and keeps a gap. Junctions: ground
    /// where paths meet is booked before it is entered (`junction.rs`).
    pub(crate) fn avoid_plan_with(&mut self, shut: &[(i32, i32)]) -> Vec<Avoid> {
        let tw = std::time::Instant::now();
        self.refresh_walkers();
        self.traffic.prof[3] += tw.elapsed().as_secs_f64();
        let n = self.traffic.vehicles.len();
        let mut out = vec![Avoid { cap: f32::INFINITY, hit: Hit::None, by: u16::MAX }; n];
        if n == 0 {
            return out;
        }
        let t0 = std::time::Instant::now();
        let corner = self.follow_plan(&mut out);
        self.traffic.prof[0] += t0.elapsed().as_secs_f64();
        // (Only somebody straight ahead is a leader for the bookings: a vehicle
        // that is merely in the way round a corner is not given any room.)
        let leader: Vec<u16> =
            out.iter().zip(&corner).map(|(a, &c)| if a.hit == Hit::Vehicle && !c { a.by } else { u16::MAX }).collect();
        // Everybody who is held by the one in front, corner or not: a vehicle
        // that is following another keeps behind it and is not in its way.
        let follows: Vec<u16> = out.iter().map(|a| if a.hit == Hit::Vehicle { a.by } else { u16::MAX }).collect();
        let t1 = std::time::Instant::now();
        let jcaps = self.junction_plan(shut, &leader, &follows);
        self.traffic.prof[1] += t1.elapsed().as_secs_f64();
        for (i, jc) in jcaps.iter().enumerate() {
            if let Some(j) = jc {
                if j.cap < out[i].cap {
                    out[i] = Avoid { cap: j.cap, hit: Hit::Junction, by: j.by };
                }
            }
        }
        out
    }

    /// The following half of `avoid_plan`.
    fn follow_plan(&mut self, out: &mut [Avoid]) -> Vec<bool> {
        let tpre = std::time::Instant::now();
        let vs = &self.traffic.vehicles;
        let n = vs.len();
        let boxes: Vec<Aabb> = vs.iter().map(|v| v.footprint()).collect();
        // What each one sweeps as it comes round a corner (a square): the one
        // behind has to keep clear of that, not of the bar it is about to be.
        let sboxes: Vec<Aabb> = vs.iter().map(|v| v.swept_at(v.travelled, 0.0).0).collect();
        let heads: Vec<(f32, f32)> = vs.iter().map(|v| v.pose().1).collect();
        let mut grid: crate::junction::HashMap<(i32, i32), Vec<u16>> = Default::default();
        for (i, b) in boxes.iter().enumerate() {
            let c = b.centre();
            grid.entry((c.0.floor() as i32, c.1.floor() as i32)).or_default().push(i as u16);
        }
        // Keep the junction clear: do not stop with any of the body across a
        // crossing, or the street that has the way is shut by a stationary car.
        // B247 r4: nor on a level crossing. A queue that ran back over the
        // rails held the train (it waits for the road to clear), so the
        // barriers stayed down; the queue the other way waited at them, and
        // the T beyond waited on that queue: the desktop save locked for an
        // hour. A driver goes over only with room for the whole body beyond.
        let rails: std::collections::HashSet<(i32, i32)> = self.level_crossings().into_iter().collect();
        let keep_clear = |v: &Vehicle, want: f32| -> f32 {
            let hl = v.kind.length() * 0.5;
            let junction = |d: f32| {
                let t = v.tile_at(v.travelled + d.max(0.0));
                self.lane_count(t) > 2 || rails.contains(&t)
            };
            if junction(0.0) || !(junction(want + hl) || junction(want) || junction(want - hl)) {
                return want;
            }
            let mut t = 0.0f32;
            while t < want && !junction(t + hl + 0.05) {
                t += 0.1;
            }
            (t - 0.05).max(0.0).min(want)
        };
        let pre_secs = tpre.elapsed().as_secs_f64();
        let walkers = &self.traffic.walkers;
        let crossings = &self.traffic.crossings;
        let clock = self.traffic.clock;
        let motor = self.motor_traffic();
        // B202/D182: the trams share the avenue's lanes: every unit is a body
        // the traffic keeps clear of, like a vehicle ahead.
        let tram_boxes: Vec<Aabb> = self.tram_bodies();
        let mut corner = vec![false; n];
        let mut cands: Vec<u16> = Vec::new();
        let mut near: Vec<(f32, f32, u8)> = Vec::new();
        for i in 0..n {
            let v = &vs[i];
            if v.wreck || v.done_scene() {
                out[i] = Avoid { cap: 0.0, hit: Hit::Wreck, by: u16::MAX };
                continue;
            }
            let remaining = route_len(v) - v.travelled;
            if remaining <= 0.0 {
                continue;
            }
            let vel = v.vel;
            let look = (1.5 + 0.7 * vel + vel * vel / (2.0 * BRAKE)).min(5.5).min(remaining + 0.1);
            // The corridor the vehicle will sweep, with a margin.
            let mut x0 = f32::MAX;
            let mut y0 = f32::MAX;
            let mut x1 = f32::MIN;
            let mut y1 = f32::MIN;
            for k in 0..4 {
                let s = look * k as f32 / 3.0;
                let (q, _) = v.swept_at(v.travelled + s, STANDSTILL);
                x0 = x0.min(q.x0);
                y0 = y0.min(q.y0);
                x1 = x1.max(q.x1);
                y1 = y1.max(q.y1);
            }
            x0 -= 0.6;
            y0 -= 0.6;
            x1 += 0.6;
            y1 += 0.6;
            cands.clear();
            if v.ignore <= 0.0 {
                for cy in (y0.floor() as i32)..=(y1.floor() as i32) {
                    for cx in (x0.floor() as i32)..=(x1.floor() as i32) {
                        if let Some(l) = grid.get(&(cx, cy)) {
                            for &j in l {
                                if j as usize != i {
                                    cands.push(j);
                                }
                            }
                        }
                    }
                }
            }
            near.clear();
            // B94b: a person on a crossing is given the road: the vehicle stops
            // before the crossing tile and waits for them to be off it. People
            // on an unpaved street are passed slowly and never through. A lapse
            // may miss the brake for traffic, never for a person.
            {
                // (only if somebody is on a crossing within sight of it)
                let near_crossing = !crossings.is_empty() && {
                    let p = v.pose().0;
                    crossings.iter().any(|c| (c.0 as f32 + 0.5 - p.0).abs() < 6.0 && (c.1 as f32 + 0.5 - p.1).abs() < 6.0)
                };
                if near_crossing {
                    let hl = v.kind.length() * 0.5;
                    let reach = (0.4 + vel * vel / (2.0 * BRAKE) + 0.8 * vel).min(5.0);
                    let mut s = 0.0f32;
                    let (mut ck, mut cacc) = (0usize, 0.0f32);
                    while s <= reach {
                        let (pp, _, _, ck2, cacc2) = v.pose_ex_from(v.travelled + hl + s + 0.05, ck, cacc);
                        ck = ck2;
                        cacc = cacc2;
                        let t = (pp.0.floor() as i32, pp.1.floor() as i32);
                        if crossings.contains(&t) {
                            // Already on it: the body is committed to the tile
                            // and the person is in it. Crawl out rather than
                            // stand: standing keeps the body's cells in the
                            // junction and the other axis drives into the tail.
                            if v.tile_at(v.travelled) == t {
                                if 0.08 < out[i].cap {
                                    out[i] = Avoid { cap: 0.08, hit: Hit::Person, by: u16::MAX };
                                }
                                break;
                            }
                            // Stop at the tile's edge (the pavement's kerb), and
                            // never with any of the body in a junction in front.
                            let gap = keep_clear(v, (s - 0.06).max(0.0));
                            out[i] = Avoid { cap: cap_for(gap, vel, 0.0), hit: Hit::Person, by: u16::MAX };
                            break;
                        }
                        s += 0.1;
                    }
                }
                for &(wx, wy, wd) in walkers {
                    if wx > x0 && wx < x1 && wy > y0 && wy < y1 {
                        near.push((wx, wy, wd));
                    }
                }
            }
            let trams_near = tram_boxes.iter().any(|b| b.x1 > x0 && b.x0 < x1 && b.y1 > y0 && b.y0 < y1);
            if cands.is_empty() && near.is_empty() && !trams_near {
                continue;
            }
            // B273: a tram its box is on and its way leads off (the box lies
            // down half way round a turn, onto a tram waiting beside it): it
            // drives off it. Held there it held up the tram that tram waited
            // for, and the three stood for good.
            let mut leaving = 0u64;
            if trams_near {
                let deep = |q: &Aabb, b: &Aabb| (q.x1.min(b.x1) - q.x0.max(b.x0)).min(q.y1.min(b.y1) - q.y0.max(b.y0));
                let on = |s: f32| v.footprint_at(v.travelled + s, 0.0).0;
                for (k, b) in tram_boxes.iter().enumerate().take(64) {
                    let now = deep(&boxes[i], b);
                    if now > 0.0 && deep(&on(LEAVING * 0.5), b) <= now && deep(&on(LEAVING), b) < now - 0.02 {
                        leaving |= 1 << k;
                    }
                }
            }
            let leaves = |k: usize| k < 64 && leaving & (1 << k) != 0;
            let mut s = 0.0f32;
            let (mut hk, mut hacc) = (0usize, 0.0f32);
            'scan: loop {
                let (q_full, di, hk2, hacc2) = v.box_from(v.travelled + s, STANDSTILL, true, hk, hacc);
                hk = hk2;
                hacc = hacc2;
                for &(wx, wy, wd) in &near {
                    // The route's direction, not the body's (mid-turn the body
                    // faces diagonally and the test misfires on a walker
                    // going the same way down the street).
                    let along = (wd % 2 == 0) == (v.dir_at(v.travelled).0.abs() > 0.5);
                    if along {
                        continue;
                    }
                    // The person's own step too: somebody walking into the
                    // lane is met before the bumper, not on it.
                    let (fdx, fdy) = match wd {
                        0 => (1.0, 0.0),
                        1 => (0.0, 1.0),
                        2 => (-1.0, 0.0),
                        _ => (0.0, -1.0),
                    };
                    let p_box = Aabb::around(wx + fdx * 0.22, wy + fdy * 0.22, 0.18, 0.18);
                    let (q_person, _) = v.swept_at(v.travelled + s, (0.55 * vel).max(STANDSTILL));
                    if q_person.overlaps(&p_box) {
                        let gap = keep_clear(v, (s - 0.05).max(0.0));
                        let cap = cap_for(gap, vel, 0.0);
                        if cap < out[i].cap {
                            out[i] = Avoid { cap, hit: Hit::Person, by: u16::MAX };
                        }
                        break 'scan;
                    }
                }
                if trams_near {
                    let pi = boxes[i].centre();
                    // B247 r5: round a corner it is the real body that has to
                    // clear the tram (a touch allowed, as `overlaps` allows
                    // it), not the box round it with the standing gap: a
                    // lorry waited for the tail of a tram that was itself
                    // queueing behind the lorry at the terminus.
                    let (tb, _, _, _) = v.body_from(v.travelled + s, 0.0, true, 0, 0.0);
                    let hit = tram_boxes.iter().enumerate().any(|(k, b)| {
                        let c = b.centre();
                        !(s <= LEAVING && leaves(k)) && q_full.overlaps(b) && (tb.turn.is_none() || tb.touches(b, -0.05)) && (c.0 - pi.0) * di.0 + (c.1 - pi.1) * di.1 > 0.0
                    });
                    if hit {
                        let gap = keep_clear(v, (s - 0.05).max(0.0));
                        let cap = if tram_boxes.iter().enumerate().any(|(k, b)| !leaves(k) && boxes[i].overlaps(b)) { 0.0 } else { cap_for(gap, vel, 0.0) };
                        if cap < out[i].cap {
                            out[i] = Avoid { cap, hit: Hit::Vehicle, by: u16::MAX };
                        }
                        break 'scan;
                    }
                }
                for &j in &cands {
                    let j = j as usize;
                    let dj = heads[j];
                    let dot = di.0 * dj.0 + di.1 * dj.1;
                    let wreck = vs[j].wreck || vs[j].done_scene();
                    // (Nothing near the path: nothing to work out.)
                    if !q_full.overlaps(&sboxes[j]) && !wreck {
                        continue;
                    }
                    // Somebody who is already facing the way this vehicle is
                    // about to go (it has just turned the corner ahead of it, or
                    // is about to) is in front of it, whatever way this one
                    // faces now.
                    let ahead_dir = v.dir_at(v.travelled + s + 0.6);
                    // (a driver let into a ring does not wait for somebody round the
                    // corner: the bookings decide)
                    let same_flow = dot > 0.5
                        || (clock >= v.jn.force_until
                            && dj.0 * ahead_dir.0 + dj.1 * ahead_dir.1 > 0.5
                            && boxes[i].overlaps(&boxes[j]) == false);
                    // (B247 r4: except a driver creeping past a ring: the
                    // bookings were waived for it, so its body is kept off
                    // by everybody, whichever way they meet)
                    let creeping = clock < vs[j].jn.creep_until;
                    // B273: nobody drives into somebody who stands
                    // half in the way (stopped in its turn, or waiting
                    // where a meeting place has grown round it): the real
                    // bodies, a touch allowed, as for the trams above. The
                    // same for one facing the same way that this one swings out
                    // in front of (out of a drive, over a standing bus's nose).
                    if !wreck && !v.siren_on() && vs[j].vel < 0.2 {
                        let (tb, _, _, _) = v.body_from(v.travelled + s, 0.0, true, 0, 0.0);
                        if tb.touches(&boxes[j], -0.05) && !v.body_from(v.travelled, 0.0, true, 0, 0.0).0.touches(&boxes[j], -0.05) {
                            let cap = cap_for((s - 0.1).max(0.0), vel, 0.0);
                            if cap < out[i].cap {
                                out[i] = Avoid { cap, hit: Hit::Vehicle, by: j as u16 };
                                corner[i] = heads[i].0 * dj.0 + heads[i].1 * dj.1 <= 0.5;
                            }
                            break 'scan;
                        }
                    }
                    if !same_flow && !wreck && !creeping {
                        // Crossing, merging and meeting traffic is the
                        // junction's business (booked ground), not a pair's.
                        continue;
                    }
                    let dot = if same_flow { 1.0 } else { dot };
                    // B247: a siren passes a body pulled in to the kerb for it
                    // as long as its own body clears it (the swept corner box
                    // with its stopping margin held a siren turning into a
                    // street behind the first car pulled over at its mouth).
                    if v.siren_on() && !wreck && vs[j].em.kerb > 0.6 && vs[j].vel < 0.05 {
                        if !v.footprint_at(v.travelled + s, 0.0).0.overlaps(&boxes[j]) {
                            continue;
                        }
                    }
                    let q = if dot > 0.5 { q_full } else { v.footprint_at(v.travelled + s, 0.0).0 };
                    if !q.overlaps(&sboxes[j]) {
                        continue;
                    }
                    // B247: nor a wreck or a unit at its scene that is behind
                    // it (a unit that parked where it was held touched the
                    // van in front of it, and the van waited for it for good).
                    if wreck {
                        let (pi, pj) = (boxes[i].centre(), boxes[j].centre());
                        if (pj.0 - pi.0) * heads[i].0 + (pj.1 - pi.1) * heads[i].1 < 0.0 {
                            continue;
                        }
                    }
                    if dot > 0.5 && !wreck {
                        // Behind, or level with, me: not mine to wait for.
                        let (pi, pj) = (boxes[i].centre(), boxes[j].centre());
                        let along = |d: (f32, f32)| (pj.0 - pi.0) * d.0 + (pj.1 - pi.1) * d.1;
                        if heads[i].0 * dj.0 + heads[i].1 * dj.1 > 0.5 {
                            if along(di) <= 0.0 {
                                continue;
                            }
                        } else {
                            // B185 r3: one that has just turned the corner in
                            // front stands at the pivot, level along the new
                            // way but ahead along this one's own heading (a
                            // staircase stream on seed 3 drove into the tail
                            // of the truck it followed). Behind only when it
                            // is behind on the new way, or level on it and
                            // not in front on the old.
                            let (a_new, a_old) = (along(ahead_dir), along(heads[i]));
                            if a_new < -0.1 || (a_new <= 0.0 && a_old <= 0.0) {
                                continue;
                            }
                        }
                    }
                    let lead = if dot > 0.5 && !wreck { vs[j].vel.max(0.0) } else { 0.0 };
                    let want = (s - 0.05).max(0.0);
                    let gap = keep_clear(v, want);
                    // Already touching the one in front: stop, and let it draw away.
                    let touching = dot > 0.5 && boxes[i].overlaps(&boxes[j]);
                    let cap = if touching { 0.0 } else { cap_for(gap, vel, if gap < want { 0.0 } else { lead }) };
                    if cap < out[i].cap {
                        out[i] = Avoid { cap, hit: if wreck { Hit::Wreck } else { Hit::Vehicle }, by: j as u16 };
                        corner[i] = dj.0 * heads[i].0 + dj.1 * heads[i].1 <= 0.5;
                    }
                    break 'scan;
                }
                if s >= look {
                    break;
                }
                s = (s + 0.1).min(look);
            }
        }
        let pre = pre_secs;
        self.traffic.prof[3] += 0.0;
        self.traffic.pre += pre;
        corner
    }

    /// B94: stage a crash for a still or a test: on the straight run of street
    /// nearest `near`, a stopped car, a blind driver coming up behind it and a
    /// few cars queueing behind them. Returns true if a street was found. The
    /// caller steps the traffic on; the impact comes a few seconds later.
    pub fn stage_traffic_crash(&mut self, near: (i32, i32)) -> bool {
        // The nearest straight stretch the crews can actually reach: a run
        // with no side streets can be a road cut off from the rest of the
        // town on a big map, and then nobody would ever come. Fourteen tiles
        // if there is one, else eleven (the staged cars need ten).
        let base = self.unit_base(0);
        let reach = |t: (i32, i32)| crate::grid::route_lanes(&self.map, base, t, 1, &Default::default()).is_some();
        // B248: along x or y. Master's tighter town grid (a cross street
        // every nine tiles) left some towns no clean run along x. And a staged
        // wreck blocks its street, so a run whose closure cuts streets off
        // from the unit base (the town's main street) holds every other crew
        // behind it: the run that cuts off fewest lane tiles wins, then x
        // before y, the longer run, the nearer.
        let lanes = self.lane_tiles();
        let lane = |x: i32, y: i32| self.map.in_bounds(x, y) && self.map.at(x, y).kind.is_lane();
        let lane_set: std::collections::HashSet<(i32, i32)> = lanes.iter().copied().collect();
        let start = lanes.iter().copied().min_by_key(|&(x, y)| ((x - base.0).abs() + (y - base.1).abs(), y, x));
        let reachable = |blocked: &std::collections::HashSet<(i32, i32)>| -> usize {
            let Some(start) = start.filter(|t| !blocked.contains(t)) else { return 0 };
            let mut seen = std::collections::HashSet::from([start]);
            let mut q = vec![start];
            while let Some((x, y)) = q.pop() {
                for t in [(x + 1, y), (x - 1, y), (x, y + 1), (x, y - 1)] {
                    if lane_set.contains(&t) && !blocked.contains(&t) && seen.insert(t) {
                        q.push(t);
                    }
                }
            }
            seen.len()
        };
        let open = reachable(&Default::default());
        let mut cands: Vec<(usize, usize, i32, (i32, i32), i32, (i32, i32))> = Vec::new();
        for (ai, (dx, dy)) in [(1, 0), (0, 1)].into_iter().enumerate() {
            for (ni, n) in [14, 11].into_iter().enumerate() {
                for &(x, y) in &lanes {
                    let ok = (0..n).all(|k| lane(x + k * dx, y + k * dy))
                        && (1..n - 1).all(|k| !lane(x + k * dx + dy, y + k * dy + dx) && !lane(x + k * dx - dy, y + k * dy - dx));
                    if ok {
                        let d = (x + dx * n / 2 - near.0).abs() + (y + dy * n / 2 - near.1).abs();
                        cands.push((0, ai * 2 + ni, d, (x, y), n, (dx, dy)));
                    }
                }
            }
        }
        if cands.is_empty() {
            return false;
        }
        cands.sort_by_key(|c| (c.1, c.2, c.3.1, c.3.0));
        // The cut is scored for the nearest few of each kind (a BFS each).
        let mut per_kind = [0usize; 4];
        cands.retain(|c| {
            per_kind[c.1] += 1;
            per_kind[c.1] <= 40
        });
        for c in cands.iter_mut() {
            let ((x, y), n, (dx, dy)) = (c.3, c.4, c.5);
            let blocked: std::collections::HashSet<(i32, i32)> = (1..n - 1).map(|k| (x + k * dx, y + k * dy)).collect();
            c.0 = open.saturating_sub(reachable(&blocked) + blocked.len());
        }
        cands.sort_by_key(|c| (c.0, c.1, c.2, c.3.1, c.3.0));
        let pick = cands.iter().find(|c| reach((c.3.0 + c.5.0 * c.4 / 2, c.3.1 + c.5.1 * c.4 / 2))).or(cands.first());
        let Some(&(_, _, _, (x, y), n, (dx, dy))) = pick else { return false };
        let route: Vec<(i32, i32)> = (0..n).map(|k| (x + k * dx, y + k * dy)).collect();
        let mk = |kind: VehicleKind, style: u8, travelled: f32, vel: f32, tag: f64| Vehicle {
            kind,
            from: route[0],
            to: route[route.len() - 1],
            route: route.clone(),
            travelled,
            pace: 1.0,
            blink: 0.0,
            started: tag,
            slot: None,
            variant: tag as u8,
            style,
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
        use crate::traffic::style;
        let mut front = mk(VehicleKind::Car, style::SALOON, 8.0, 0.0, 9001.0);
        front.route.truncate(9);
        front.scene = true;
        front.to = (-5, -5);
        front.braking = true;
        // (B256: the van is to hit this car: ordinary traffic already between
        // the two is taken off, or the van hits that, and the staged car
        // stands on its scene for good.)
        let (dirx, diry) = (dx as f32, dy as f32);
        self.traffic.vehicles.retain(|v| {
            let (t, d) = (v.tile(), v.pose().1);
            let between = (3..=8).any(|k| t == (x + k * dx, y + k * dy)) && d.0 * dirx + d.1 * diry > 0.5;
            !between || v.em.unit != 0 || v.scene || v.wreck || v.person.is_some() || v.started < 0.0
        });
        let mut back = mk(VehicleKind::Van, style::DELIVERY_VAN, 4.2, 1.2, 9002.0);
        back.ignore = 9.0;
        self.traffic.vehicles.push(front);
        self.traffic.vehicles.push(back);
        self.traffic.vehicles.push(mk(VehicleKind::Car, style::HATCHBACK, 2.6, 1.3, 9003.0));
        self.traffic.vehicles.push(mk(VehicleKind::Taxi, style::TAXI, 1.4, 1.3, 9004.0));
        self.traffic.vehicles.push(mk(VehicleKind::Car, style::SUV, 0.3, 1.4, 9005.0));
        true
    }

    /// Is there room to put `v` down where it starts? Nobody in front, beside
    /// or close behind it (somebody arriving at speed needs room to stop).
    /// B123: nothing stands on the vehicle's own footprint where it would
    /// enter (the siren units' fallback; see `drain_pending`).
    pub(crate) fn footprint_free(&self, v: &Vehicle) -> bool {
        let (b, _) = v.footprint_at(v.travelled, 0.35);
        !self.traffic.vehicles.iter().any(|o| o.footprint().overlaps(&b))
    }

    pub(crate) fn spot_clear(&self, v: &Vehicle) -> bool {
        let (b, d) = v.footprint_at(v.travelled, 0.35);
        let mut b = Aabb { x0: b.x0 - 0.12, y0: b.y0 - 0.12, x1: b.x1 + 0.12, y1: b.y1 + 0.12 };
        let back = 0.8;
        if d.0 > 0.5 {
            b.x0 -= back;
        } else if d.0 < -0.5 {
            b.x1 += back;
        } else if d.1 > 0.5 {
            b.y0 -= back;
        } else if d.1 < -0.5 {
            b.y1 += back;
        }
        if self.traffic.vehicles.iter().any(|o| o.footprint().overlaps(&b)) {
            return false;
        }
        // B94b: and nobody about who would meet it there.
        self.entry_clear(v)
    }

    /// The chance that one braking encounter fails, for this driver now.
    pub(crate) fn lapse_chance(&self, v: &Vehicle) -> f32 {
        let t = &self.traffic;
        let hour = self.hod();
        let night = if !(5.5..20.5).contains(&hour) { 1.0 } else { 0.0 };
        let weather = 1.0 + 2.0 * (t.wet as u8 as f32) + 3.0 * t.snow.min(1.0) + 2.5 * t.fog.min(1.0);
        // One driver in two hundred and fifty is reckless.
        let who = mix64(
            v.started.to_bits() ^ ((v.from.0 as u64) << 20) ^ ((v.from.1 as u64) << 40) ^ v.to.0 as u64,
        );
        let reckless = if who % 250 == 0 { 25.0 } else { 1.0 };
        CRASH_BASE
            * self.pace.scale() as f32
            * (1.0 + t.crash_boost)
            * weather
            * (1.0 + 1.2 * night)
            * reckless
    }

    /// Roll for a lapse as vehicle `i` starts braking for another vehicle.
    pub(crate) fn lapses(&mut self, i: usize) -> bool {
        self.traffic.encounters += 1;
        let v = &self.traffic.vehicles[i];
        let p = self.lapse_chance(v);
        let roll = unit(
            v.started.to_bits() ^ self.traffic.clock.to_bits().rotate_left(13) ^ ((i as u64) << 7) ^ 0xC8A5,
        );
        self.traffic.expected += p as f64;
        if roll < p {
            self.traffic.lapsed += 1;
        }
        roll < p
    }

    /// After the vehicles have moved: real impacts, the scenes' timetable, the
    /// jams they cause and the clean-up.
    pub(crate) fn collision_step(&mut self, dt: f32) {
        self.traffic.clock += dt as f64;
        self.detect_impacts();
        if !self.traffic.crashes.is_empty() {
            self.run_scenes();
            self.reroute_queued();
        }
        self.clear_standstills();
    }

    fn detect_impacts(&mut self) {
        let n = self.traffic.vehicles.len();
        let mut hits: Vec<(usize, usize)> = Vec::new();
        for i in 0..n {
            let v = &self.traffic.vehicles[i];
            if v.ignore <= 0.0 || v.wreck {
                continue;
            }
            let bi = v.footprint();
            for j in 0..n {
                if j != i && self.traffic.vehicles[j].footprint().overlaps(&bi) {
                    hits.push((i, j));
                    break;
                }
            }
        }
        for (i, j) in hits {
            if self.traffic.vehicles[i].wreck {
                continue;
            }
            // Back the striker off so the two just touch.
            let (bi, di) = self.traffic.vehicles[i].footprint_at(self.traffic.vehicles[i].travelled, 0.0);
            let bj = self.traffic.vehicles[j].footprint();
            let pen = if di.0.abs() > 0.5 {
                bi.x1.min(bj.x1) - bi.x0.max(bj.x0)
            } else {
                bi.y1.min(bj.y1) - bi.y0.max(bj.y0)
            };
            {
                let v = &mut self.traffic.vehicles[i];
                v.travelled = (v.travelled - pen.clamp(0.0, 0.3)).max(0.0);
            }
            let ci = self.traffic.vehicles[i].footprint().centre();
            let cj = self.traffic.vehicles[j].footprint().centre();
            let pos = ((ci.0 + cj.0) * 0.5, (ci.1 + cj.1) * 0.5);
            let heads = [self.traffic.vehicles[i].pose().1, self.traffic.vehicles[j].pose().1];
            for k in [i, j] {
                let v = &mut self.traffic.vehicles[k];
                v.wreck = true;
                v.vel = 0.0;
                v.braking = false;
                v.signal = 0;
                v.held = 0.0;
                v.ignore = 0.0;
            }
            self.traffic.crashed += 1;
            // A pile-up joins the scene already there.
            if self
                .traffic
                .crashes
                .iter()
                .any(|c| (c.pos.0 - pos.0).abs() < 3.0 && (c.pos.1 - pos.1).abs() < 3.0)
            {
                continue;
            }
            let tile = (pos.0.floor() as i32, pos.1.floor() as i32);
            let seed = (mix64(self.traffic.clock.to_bits() ^ self.seed) & 0xFFFF_FFFF) as u32;
            self.traffic.crashes.push(Crash {
                pos,
                tile,
                t0: self.traffic.clock,
                heads,
                police: false,
                ambulance: false,
                tow: false,
                tow_at: None,
                seed,
            });
            // B150: the crash is an incident with the full lifecycle.
            let site = self.nearest_lane(tile).unwrap_or(tile);
            self.open_incident(crate::emergency::IncidentKind::Crash, site, seed);
            // B147: the collision is a dispatch with its street and its crews.
            self.bulletin_crash(tile.0, tile.1);
        }
    }

    /// The timetable of a scene: the police, the ambulance, the tow truck, and
    /// the clearing of the road.
    fn run_scenes(&mut self) {
        let clock = self.traffic.clock;
        let mut idx = 0;
        while idx < self.traffic.crashes.len() {
            let age = clock - self.traffic.crashes[idx].t0;
            if !self.traffic.crashes[idx].police && age > 12.0 && self.send_responder(idx, 0) {
                self.traffic.crashes[idx].police = true;
            }
            if !self.traffic.crashes[idx].ambulance && age > 22.0 && self.send_responder(idx, 1) {
                self.traffic.crashes[idx].ambulance = true;
            }
            if !self.traffic.crashes[idx].tow && age > 70.0 && self.send_responder(idx, 2) {
                self.traffic.crashes[idx].tow = true;
            }
            // The tow truck has arrived: note when.
            let tile = self.traffic.crashes[idx].tile;
            if self.traffic.crashes[idx].tow_at.is_none() {
                let here = self.traffic.vehicles.iter().any(|v| {
                    v.style == crate::traffic::style::TOW_TRUCK && v.to == tile && v.done_scene()
                });
                if here {
                    self.traffic.crashes[idx].tow_at = Some(clock);
                }
            }
            let done = match self.traffic.crashes[idx].tow_at {
                Some(t) => clock - t > 25.0,
                None => age > 600.0,
            };
            if done {
                self.clear_scene(idx);
            } else {
                idx += 1;
            }
        }
    }

    /// The far end of the ring road, where the response comes from.
    fn station_tile(&self) -> (i32, i32) {
        let (fx, fy) = self.founding;
        self.lane_tiles()
            .into_iter()
            .max_by_key(|&(x, y)| (x - fx).abs() + (y - fy).abs())
            .unwrap_or(self.founding)
    }

    /// Send a response vehicle to a scene. `0` police, `1` ambulance, `2` tow.
    fn send_responder(&mut self, ci: usize, role: u8) -> bool {
        let c = self.traffic.crashes[ci].clone();
        // B150: from the unit's own base (the police station, the hospital)
        // like every call-out; the old "furthest lane tile" can sit on a
        // street cut off from the rest on a big map, and then no crew ever
        // came (the product-size shot of a crash had none).
        let station = self.unit_base(role);
        let Some(target) = self.nearest_lane(c.tile) else {
            return true;
        };
        // The zone behind the wrecks is where the queue forms: come from the
        // other side if there is one.
        let mut blocked = std::collections::BTreeSet::new();
        for h in c.heads {
            let (hx, hy) = if h.0.abs() >= h.1.abs() {
                (h.0.signum() as i32, 0)
            } else {
                (0, h.1.signum() as i32)
            };
            for k in 1..=9 {
                blocked.insert((c.tile.0 - hx * k, c.tile.1 - hy * k));
            }
        }
        blocked.remove(&target);
        blocked.remove(&station);
        let seed = (c.seed as u64) ^ role as u64;
        let path = crate::grid::route_lanes(&self.map, station, target, seed, &blocked)
            .or_else(|| crate::grid::route_lanes(&self.map, station, target, seed, &Default::default()))
            .or_else(|| {
                let alt = self.station_tile();
                crate::grid::route_lanes(&self.map, alt, target, seed, &Default::default())
            });
        let Some(mut route) = path else {
            return true; // no way there: the scene clears on its own timer
        };
        let trim = |route: &mut Vec<(i32, i32)>| {
            route.dedup();
            while route.len() > 2 {
                let l = route[route.len() - 1];
                let d = ((l.0 as f32 + 0.5 - c.pos.0).powi(2) + (l.1 as f32 + 0.5 - c.pos.1).powi(2)).sqrt();
                if d >= 1.6 {
                    break;
                }
                route.pop();
            }
        };
        trim(&mut route);
        if route.len() < 2 {
            return true;
        }
        let (kind, style, pace) = match role {
            2 => (VehicleKind::Truck, crate::traffic::style::TOW_TRUCK, 1.25),
            1 => (VehicleKind::Emergency, crate::traffic::style::AMBULANCE, 1.15),
            _ => (VehicleKind::Emergency, crate::traffic::style::POLICE, 1.15),
        };
        let mut v = Vehicle {
            kind,
            route,
            travelled: 0.0,
            from: station,
            to: c.tile,
            pace,
            blink: role as f32 * 0.37,
            started: self.motion_time(),
            slot: None,
            variant: if style == crate::traffic::style::POLICE { self.police_livery() } else { 0 },
            style,
            braking: false,
            held: 0.0,
            stopped: false,
            signal: 0,
            hw: (0.0, 0.0),
            vel: 0.0,
            wreck: false,
            ignore: 0.0,
            scene: true,
            rerouted: true,
            jn: Default::default(),
            person: None,
            em: Default::default(),
        };
        if !self.spot_clear(&v) {
            // B120b: the queue behind the wrecks can reach all the way back to
            // the station (a town with one road in), and a response that waits
            // for the queue to clear waits for itself. It comes in from the
            // nearest free stretch of street on the clear side instead: the
            // crews are on the road already (a patrol, the depot on the other
            // side of town), never held by the cap or the jam they are sent to.
            let mut alt: Vec<((i32, i32), i32)> = self
                .lane_tiles()
                .into_iter()
                .filter(|t| !blocked.contains(t))
                .map(|t| (t, ((t.0 - c.tile.0).abs() + (t.1 - c.tile.1).abs() - 14).abs()))
                .filter(|(t, _)| (t.0 - c.tile.0).abs() + (t.1 - c.tile.1).abs() >= 6)
                .collect();
            alt.sort_by_key(|&(t, d)| (d, t.1, t.0));
            let mut placed = false;
            for (t, _) in alt.into_iter().take(80) {
                let Some(mut r) = crate::grid::route_lanes(&self.map, t, target, seed, &blocked) else { continue };
                trim(&mut r);
                if r.len() < 2 {
                    continue;
                }
                let mut w = v.clone();
                w.route = r;
                w.from = t;
                if self.spot_clear(&w) {
                    v = w;
                    placed = true;
                    break;
                }
            }
            if !placed {
                return false;
            }
        }
        self.traffic.vehicles.push(v);
        // B150: a unit of the crash's incident (the tow truck has no siren).
        if let Some(id) = self.crash_incident(c.seed) {
            let vi = self.traffic.vehicles.len() - 1;
            self.enlist(id, vi, role, role != 2);
        }
        true
    }

    /// The tow truck takes the wrecks; the crews go home.
    pub(crate) fn clear_scene(&mut self, ci: usize) {
        let c = self.traffic.crashes.remove(ci);
        // Everybody who was held up starts afresh: the queue is released, it
        // is not a gridlock.
        for v in self.traffic.vehicles.iter_mut() {
            v.held = 0.0;
        }
        self.traffic.vehicles.retain(|v| {
            let p = v.footprint().centre();
            !(v.wreck && (p.0 - c.pos.0).abs() < 3.0 && (p.1 - c.pos.1).abs() < 3.0)
        });
        for k in 0..self.traffic.vehicles.len() {
            if !(self.traffic.vehicles[k].scene && self.traffic.vehicles[k].to == c.tile) {
                continue;
            }
            let seed = c.seed as u64 ^ k as u64;
            // Home to the base it came from (B150).
            let role = match self.traffic.vehicles[k].style {
                s if s == crate::traffic::style::POLICE => 0,
                s if s == crate::traffic::style::AMBULANCE => 1,
                _ => 2,
            };
            let station = self.unit_base(role);
            let home = self.way_home(&self.traffic.vehicles[k], station, seed);
            let v = &mut self.traffic.vehicles[k];
            v.scene = false;
            v.em.parked = false;
            // B150: home without the lights.
            v.em.siren = false;
            v.em.dark = true;
            match home {
                Some((r, at)) => {
                    v.route = r;
                    v.travelled = at;
                    v.jn = Default::default();
                    v.to = station;
                }
                _ => {
                    // Nowhere to go: it simply leaves.
                    v.travelled = route_len(v) + 1.0;
                }
            }
        }
    }

    /// Drivers who have sat behind a scene for a while look for another way.
    fn reroute_queued(&mut self) {
        let tiles: std::collections::BTreeSet<(i32, i32)> =
            self.traffic.crashes.iter().map(|c| c.tile).collect();
        self.reroute_round_tiles(&tiles);
    }

    /// B124: the same for any set of blocked tiles (a police scene: the
    /// stopped getaway car, the roadblock, an arrest at the kerb).
    pub(crate) fn reroute_round_tiles(&mut self, tiles: &std::collections::BTreeSet<(i32, i32)>) {
        for k in 0..self.traffic.vehicles.len() {
            let v = &self.traffic.vehicles[k];
            if v.held < 6.0 || v.rerouted || v.wreck || v.scene {
                continue;
            }
            // The next node ahead, and whether a scene is on the road in front.
            let mut acc = 0.0f32;
            let mut next = None;
            for (i, w) in v.route.windows(2).enumerate() {
                acc += ((w[1].0 - w[0].0).abs() + (w[1].1 - w[0].1).abs()) as f32;
                if acc > v.travelled + 0.05 {
                    next = Some(i + 1);
                    break;
                }
            }
            let Some(nk) = next else { continue };
            let ahead_has = v.route[nk..].iter().take(10).any(|t| tiles.contains(t));
            if !ahead_has || tiles.contains(&v.route[nk]) {
                self.traffic.vehicles[k].rerouted = true;
                continue;
            }
            // The lane part of the route (a bay hop at the end stays as it is).
            let mut end = v.route.len() - 1;
            while end > nk && !self.map.at(v.route[end].0, v.route[end].1).kind.is_lane() {
                end -= 1;
            }
            let (from, to) = (v.route[nk], v.route[end]);
            let prev = v.route[nk - 1];
            let seed = v.started.to_bits() ^ 0x5EED;
            let found = crate::grid::route_lanes(&self.map, from, to, seed, tiles);
            let v = &mut self.traffic.vehicles[k];
            v.rerouted = true;
            if let Some(mut tail) = found {
                tail.dedup();
                if tail.len() >= 2 && tail[1] == prev {
                    continue; // it would have to turn round
                }
                let mut r: Vec<(i32, i32)> = v.route[..nk].to_vec();
                r.extend(tail);
                r.extend_from_slice(&v.route[end + 1..]);
                v.route = r;
                v.hw = (0.0, 0.0);
            }
        }
    }

    /// Nothing is ever taken off the road: a vehicle that has stood too long
    /// first looks for another way, and then for somewhere to park or leave
    /// (`jam.rs`).
    fn clear_standstills(&mut self) {
        self.stuck_step();
    }
}
