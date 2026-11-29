//! Resident-owned commuting cars (B120/D118).
//!
//! A resident who owns a car (by the pay of their job), lives far enough from
//! work to want one, and has a car park near the workplace with a bay to spare,
//! drives: a [`Vehicle`](crate::traffic::Vehicle) with `person` set leaves the
//! kerb outside their home at the plan's departure hour, drives to a bay in
//! the car park, and stands there as a [`Parked`](crate::carculture::Parked)
//! car until the end of their shift, when `car_step` sends it home. At home the
//! car is the driveway car of the house, which is hidden while the owner is
//! away (`driveway_car`). Through-traffic and freight stay synthetic.
//!
//! Nothing here is saved: the day plan says who drives and when, and a load
//! puts every car where the clock says it is (at the bay, or at home).

use std::collections::{BTreeMap, BTreeSet};

use crate::carculture::{PlaceKind, Slot};
use crate::dayplan::{Mode, Place, Purpose};
use crate::people::{AgeGroup, JobSlot};
use crate::traffic::{Vehicle, VehicleKind};
use crate::{Lot, LotKind, Sim};

/// Tiles of home-to-work distance below which nobody bothers with the car.
pub const CAR_MIN_DIST: i32 = 14;
/// How far from the workplace a car park may be, in tiles.
pub const PARK_REACH: i32 = 18;
/// Share of a car park's bays the commuters may take (the rest are for
/// shoppers).
pub const PARK_SHARE: f32 = 0.7;
/// Chance of owning a car, by the pay band of the job.
pub const OWNS: [f32; 4] = [0.35, 0.55, 0.75, 0.90];

#[derive(Clone, Copy, Debug)]
struct Dep {
    hour: f32,
    leave: f32,
    id: u32,
    tries: u16,
}

/// Where a commuter parks (B120b): the workplace's own bays, or a car park.
#[derive(Clone, Copy, Debug)]
pub struct Dest {
    /// Index into `Sim::lots`.
    pub lot: u32,
    /// The workplace's own parking (else a car park lot).
    pub own: bool,
    /// Staff the workplace's bays are sized for.
    pub staff: u32,
}

#[derive(Clone, Debug, Default)]
pub struct Commute {
    /// Where each car commuter parks.
    pub dest: BTreeMap<u32, Dest>,
    /// The plan generation this was built for.
    plan_gen: u64,
    day: i64,
    queue: Vec<Dep>,
    /// Residents already handled today (set out, or placed at the bay).
    done: BTreeSet<u32>,
    /// Residents whose car is not in their driveway.
    pub away: BTreeSet<u32>,
    /// Home door → the residents of that house who commute by car.
    pub homes: BTreeMap<(i32, i32), Vec<u32>>,
    /// B281: when each resident's parked car came to its bay (motion clock; a
    /// car placed there by a load has always been there), and how many parked
    /// cars and departures that was looked up for.
    parked_at: BTreeMap<u32, f64>,
    seen: (usize, u32),
    /// Counters for the handback and the tests.
    pub driven: u32,
    pub no_bay: u32,
    pub no_route: u32,
    pub came_home: u32,
}

impl Commute {
    /// B155: the roster was compacted: every resident id here moves to its new
    /// place (`map[old]`), and a resident who is gone drops out.
    pub(crate) fn remap(&mut self, map: &[u32]) {
        let re = |i: u32| map.get(i as usize).copied().filter(|&n| n != u32::MAX);
        self.dest = std::mem::take(&mut self.dest).into_iter().filter_map(|(k, v)| re(k).map(|n| (n, v))).collect();
        self.parked_at = std::mem::take(&mut self.parked_at).into_iter().filter_map(|(k, v)| re(k).map(|n| (n, v))).collect();
        self.away = self.away.iter().filter_map(|&i| re(i)).collect();
        self.done = self.done.iter().filter_map(|&i| re(i)).collect();
        for v in self.homes.values_mut() {
            *v = v.iter().filter_map(|&i| re(i)).collect();
        }
        self.queue = std::mem::take(&mut self.queue)
            .into_iter()
            .filter_map(|mut d| re(d.id).map(|n| { d.id = n; d }))
            .collect();
    }

    #[cfg(test)]
    pub(crate) fn parked_now(&mut self, id: u32, t: f64) {
        self.parked_at.insert(id, t);
    }

    pub fn count(&self) -> usize {
        self.homes.values().map(|v| v.len()).sum()
    }
}

fn is_commuter_park(k: LotKind) -> bool {
    matches!(PlaceKind::of_lot(k), Some(PlaceKind::CarPark | PlaceKind::CarParkDeck))
}

impl Sim {
    /// Who drives to work: an owner (by pay), far enough, with a bay at a car
    /// park near the workplace. Hourly, with the roster sync.
    pub(crate) fn set_car_mode(&mut self, jobs: &[JobSlot]) {
        let n = self.people.list.len();
        self.people.car_mode.clear();
        self.people.car_mode.resize(n, false);
        self.commute.homes.clear();
        self.commute.dest.clear();
        self.people.car_park.clear();
        self.people.car_park.resize(n, None);
        if self.tech.vehicle_era() < 1 {
            return;
        }
        // Car parks: (centre, bays open to commuters, lot index).
        let mut places: Vec<((i32, i32), u32, u32)> = self
            .lots
            .iter()
            .enumerate()
            .filter(|(_, l)| l.finished() && is_commuter_park(l.kind))
            .map(|(i, l)| {
                let bays = crate::carculture::bays_of(l).len() as f32;
                ((l.x + l.w / 2, l.y + l.h / 2), (bays * PARK_SHARE) as u32, i as u32)
            })
            .collect();
        // Workplaces with their own bays: (lot, bays open to commuters, staff).
        let mut own: BTreeMap<(i32, i32), (u32, u32, u32)> = BTreeMap::new();
        for j in jobs {
            if j.lot == u32::MAX {
                continue;
            }
            let Some(l) = self.lots.get(j.lot as usize) else { continue };
            let bays = self.work_bays(l, j.capacity).len() as f32;
            if bays > 0.0 {
                own.insert(j.door, (j.lot, (bays * PARK_SHARE.max(0.85)) as u32, j.capacity));
            }
        }
        if places.is_empty() && own.is_empty() {
            return;
        }
        let band: BTreeMap<(i32, i32), u8> = jobs.iter().map(|j| (j.door, j.wage_band)).collect();
        for id in 0..n {
            let p = &self.people.list[id];
            if !p.alive() || p.kind != AgeGroup::Adult {
                continue;
            }
            let (Some(h), Some(j)) = (p.home, p.job) else { continue };
            let Some(&b) = band.get(&j) else { continue };
            // B172: the city's own crews walk to their post.
            if matches!(p.job_kind, crate::people::JobKind::Construction | crate::people::JobKind::Sanitation) {
                continue;
            }
            if (h.0 - j.0).abs() + (h.1 - j.1).abs() < CAR_MIN_DIST {
                continue;
            }
            if crate::dayplan::roll(self.seed, id as u32, 0, 0xCA4) >= OWNS[b as usize % 4] {
                continue;
            }
            // The workplace's own bays first.
            if let Some(o) = own.get_mut(&j) {
                if o.1 > 0 {
                    o.1 -= 1;
                    self.people.car_mode[id] = true;
                    self.commute.homes.entry(h).or_default().push(id as u32);
                    self.commute.dest.insert(id as u32, Dest { lot: o.0, own: true, staff: o.2 });
                    continue;
                }
            }
            // Else the nearest car park with room.
            let mut best: Option<(i32, usize)> = None;
            for (k, (c, q, _)) in places.iter().enumerate() {
                if *q == 0 {
                    continue;
                }
                let d = (c.0 - j.0).abs() + (c.1 - j.1).abs();
                if d <= PARK_REACH && best.map_or(true, |(bd, _)| d < bd) {
                    best = Some((d, k));
                }
            }
            if let Some((_, k)) = best {
                places[k].1 -= 1;
                self.people.car_mode[id] = true;
                self.people.car_park[id] = Some(places[k].0);
                self.commute.homes.entry(h).or_default().push(id as u32);
                self.commute.dest.insert(id as u32, Dest { lot: places[k].2, own: false, staff: 0 });
            }
        }
    }

    /// The hour a car commuter leaves home and the hour they leave work, from
    /// their plan.
    fn car_cycle(plan: &crate::dayplan::DayPlan) -> Option<(f32, f32)> {
        let mut dep = None;
        let mut leave = None;
        for t in plan.as_slice() {
            if t.mode == Mode::Car && t.purpose == Purpose::Work {
                if t.from == Place::Home && t.to == Place::Work {
                    dep = Some(t.depart);
                } else if t.from == Place::Work && t.to == Place::Home {
                    leave = Some(t.depart);
                }
            }
        }
        Some((dep?, leave?))
    }

    /// Make the day's departures from the plans (when the plans were remade).
    fn rebuild_commute(&mut self) {
        let day = self.people.plans_day;
        if self.commute.day != day {
            self.commute.done.clear();
            self.commute.day = day;
        }
        self.commute.plan_gen = self.people.plan_gen;
        self.commute.queue.clear();
        let now = self.hod() as f32;
        let mut warm: Vec<(u32, f32)> = Vec::new();
        for id in 0..self.people.list.len() {
            if !self.people.car_mode.get(id).copied().unwrap_or(false)
                || self.commute.done.contains(&(id as u32))
                || self.commute.away.contains(&(id as u32))
            {
                continue;
            }
            // A night shift that began yesterday and is still at work.
            if let Some(y) = self.people.yplans.get(id) {
                if let Some((d, l)) = Self::car_cycle(y) {
                    if l >= 24.0 && now + 24.0 >= d + 0.6 && now + 24.0 < l {
                        warm.push((id as u32, l - 24.0));
                        self.commute.done.insert(id as u32);
                        continue;
                    }
                }
            }
            let Some((d, l)) = self.people.plans.get(id).and_then(Self::car_cycle) else { continue };
            if now < d {
                self.commute.queue.push(Dep { hour: d, leave: l, id: id as u32, tries: 0 });
            } else if now < d + 0.6 {
                self.commute.queue.push(Dep { hour: d, leave: l, id: id as u32, tries: 0 });
            } else if now < l {
                warm.push((id as u32, l));
                self.commute.done.insert(id as u32);
            } else {
                self.commute.done.insert(id as u32);
            }
        }
        self.commute.queue.sort_by(|a, b| a.hour.partial_cmp(&b.hour).unwrap().then(a.id.cmp(&b.id)));
        // Where the clock says they already are: in their bay at work.
        for (id, leave) in warm {
            self.place_commuter(id, leave, true);
        }
    }

    /// One traffic step of commuting: send out whoever is due.
    pub(crate) fn commute_step(&mut self) {
        // B281: who has just parked.
        let seen = (self.cars.parked.len(), self.cars.departures);
        if self.commute.seen != seen {
            self.commute.seen = seen;
            let now = self.motion_time();
            let here: BTreeSet<u32> = self.cars.parked.iter().filter_map(|p| p.slot.person).collect();
            let at = &mut self.commute.parked_at;
            at.retain(|id, _| here.contains(id));
            for id in here {
                at.entry(id).or_insert(now);
            }
        }
        if self.people.plans.len() != self.people.list.len() {
            return;
        }
        if self.commute.plan_gen != self.people.plan_gen || self.commute.day != self.people.plans_day {
            self.rebuild_commute();
        }
        if self.commute.queue.is_empty() {
            return;
        }
        let now = self.hod() as f32;
        let mut sent = 0;
        let mut i = 0;
        while i < self.commute.queue.len() && sent < 2 {
            let d = self.commute.queue[i];
            if d.hour > now {
                break;
            }
            // Missed it by an hour or more (a load, a jump of the clock): they
            // are already at work.
            if now - d.hour > 1.0 && d.hour <= now {
                self.commute.queue.remove(i);
                self.commute.done.insert(d.id);
                self.place_commuter(d.id, d.leave, true);
                continue;
            }
            if self.place_commuter(d.id, d.leave, false) {
                self.commute.queue.remove(i);
                self.commute.done.insert(d.id);
                sent += 1;
            } else if d.tries >= 120 {
                self.commute.queue.remove(i);
                self.commute.done.insert(d.id);
            } else {
                self.commute.queue[i].tries += 1;
                i += 1;
            }
        }
    }

    fn commuter_park(&self, door: (i32, i32), seed: u64) -> Option<(&Lot, crate::carculture::Bay)> {
        let mut near: Vec<(i32, &Lot)> = self
            .lots
            .iter()
            .filter(|l| l.finished() && is_commuter_park(l.kind))
            .map(|l| ((l.x + l.w / 2 - door.0).abs() + (l.y + l.h / 2 - door.1).abs(), l))
            .filter(|(d, _)| *d <= PARK_REACH)
            .collect();
        near.sort_by_key(|(d, l)| (*d, l.x, l.y));
        for (_, l) in near {
            if let Some(b) = self.free_bay(l, seed) {
                return Some((l, b));
            }
        }
        None
    }

    /// Put a commuter's car in its bay (`warm`: it is already there) or send it
    /// out from the kerb outside their house. `false` means "not now".
    fn place_commuter(&mut self, id: u32, leave: f32, warm: bool) -> bool {
        let Some(p) = self.people.list.get(id as usize) else { return true };
        let (Some(home), Some(job)) = (p.home, p.job) else { return true };
        let seed = self.seed ^ (id as u64).wrapping_mul(0x9E37_79B9) ^ (self.people.plans_day as u64).wrapping_mul(0x85EB_CA6B);
        // The assigned workplace bays or car park first, else the nearest car
        // park with a bay.
        let mut mouth: Option<(i32, i32)> = None;
        let mut picked: Option<(crate::carculture::Bay, (i32, i32))> = None;
        if let Some(d) = self.commute.dest.get(&id).copied() {
            if let Some(l) = self.lots.get(d.lot as usize).cloned() {
                if d.own {
                    let bays = self.work_bays(&l, d.staff);
                    if !bays.is_empty() {
                        let start = (seed % bays.len() as u64) as usize;
                        for k in 0..bays.len() {
                            let wb = bays[(start + k) % bays.len()];
                            if !self.bay_taken(&wb.bay) {
                                mouth = wb.mouth;
                                picked = Some((wb.bay, (l.x + l.w / 2, l.y + l.h / 2)));
                                break;
                            }
                        }
                    }
                } else if let Some(b) = self.free_bay(&l, seed) {
                    mouth = self.deck_mouth(&l);
                    picked = Some((b, (l.x + l.w / 2, l.y + l.h / 2)));
                }
            }
        }
        if picked.is_none() {
            if let Some((lot, bay)) = self.commuter_park(job, seed) {
                mouth = self.deck_mouth(lot);
                picked = Some((bay, (lot.x + lot.w / 2, lot.y + lot.h / 2)));
            }
        }
        let Some((bay, centre)) = picked else {
            self.commute.no_bay += 1;
            return true; // the car park is full: they walk from a street, unseen
        };
        let now = self.hod() as f32;
        let mut wait = leave - now;
        if wait < 0.0 {
            wait += 24.0;
        }
        let until = self.motion_time() + wait as f64 * 3600.0;
        let variant = (crate::dayplan::roll(self.seed, self.people.walk_key(id), 0, 0xCA5) * 8.0) as u8 % 8;
        let kind = if self.tech.vehicle_era() >= 3 && variant % 3 == 0 {
            VehicleKind::Ev
        } else {
            VehicleKind::Car
        };
        let style = crate::carculture::parked_style(variant);
        let slot = Slot { bay, until, home, work: Some(job), at: centre, person: Some(id), mouth };
        if warm {
            if self.cars.parked.len() < 2000 {
                self.cars.parked.push(crate::carculture::Parked { slot, kind, variant, style });
                self.commute.parked_at.insert(id, f64::NEG_INFINITY);
                self.commute.away.insert(id);
            }
            return true;
        }
        // Out of the driveway, along the street, into the bay.
        let home_drive = self.commuter_home_driveway(home, id);
        let start_from = home_drive.map_or(home, |(_, lane)| lane);
        let Some(mut r) = self.car_route(start_from, mouth.unwrap_or_else(|| bay.tile()), seed) else {
            self.commute.no_route += 1;
            return true;
        };
        if let Some((bay_tile, _)) = home_drive {
            if r[0] != bay_tile {
                if let Some(start_hop) = self.hop_path(bay_tile, r[0]) {
                    self.pave_driveway(&start_hop);
                    let rest = r.split_off(1);
                    r = start_hop;
                    r.extend(rest);
                }
            }
        }
        // A space inside a building is reached from the street tile by its mouth.
        let bt = mouth.unwrap_or_else(|| bay.tile());
        if r.last() != Some(&bt) {
            if let Some(&last) = r.last() {
                match self.hop_path(last, bt) {
                    Some(hop) => {
                        self.pave_driveway(&hop);
                        r.extend_from_slice(&hop[1..]);
                    }
                    None => {
                        self.commute.no_route += 1;
                        return true;
                    }
                }
            }
        }
        let route = crate::traffic::simplify_route(&r);
        let hw = self.highway_stretch(&route);
        let mut rng = self.rng(0xC033 + id as u64);
        let nv = Vehicle {
            kind,
            route,
            travelled: 0.0,
            from: home,
            to: bt,
            pace: rng.range_f32(0.92, 1.08),
            blink: 0.0,
            started: self.motion_time(),
            slot: Some(slot),
            variant,
            style,
            signal: 0,
            braking: false,
            held: 0.0,
            stopped: false,
            hw,
            vel: 0.0,
            wreck: false,
            ignore: 0.0,
            scene: false,
            rerouted: false,
            jn: Default::default(),
            person: Some(id),
            em: Default::default(),
        };
        if !self.spot_clear(&nv) {
            return false;
        }
        self.traffic.vehicles.push(nv);
        self.cars.trips += 1;
        self.commute.driven += 1;
        self.commute.away.insert(id);
        true
    }

    /// A commuter's car is home again (it reached the kerb outside the door).
    pub(crate) fn commuter_home(&mut self, id: u32) {
        if self.commute.away.remove(&id) {
            self.commute.came_home += 1;
        }
    }

    /// B120b: a driver walks the last bit: from the bay to the door of work
    /// after the car has parked, and from the door to the bay before it leaves.
    /// Only for cars that are really standing in a bay; the figure is drawn on
    /// the pavement route from the car park, or straight across the kerb for a
    /// workplace's own bay.
    pub(crate) fn bay_walkers(&self, hour: f64, out: &mut Vec<crate::people::Figure>) {
        use crate::people::{tone_of, Figure, Gait, Pose, Prop};
        let _ = hour;
        let now = self.motion_smooth();
        for pk in &self.cars.parked {
            let Some(id) = pk.slot.person else { continue };
            let id = id as usize;
            let Some(p) = self.people.list.get(id) else { continue };
            let Some(job) = p.job else { continue };
            // B281: beside the car (or at the mouth of the garage it is in).
            let d = pk.slot.bay.dir;
            let bay = match pk.slot.mouth {
                // (the mouth is on the street: from its kerb)
                Some(m) => crate::sidewalks::to_kerb(&self.map, m.0 as f32 + 0.5, m.1 as f32 + 0.5),
                None => {
                    // On the side that is not the street's.
                    let side = |k: f32| (pk.slot.bay.x - d.1 * k, pk.slot.bay.y + d.0 * k);
                    let (a, b) = (side(0.24), side(-0.24));
                    if crate::sidewalks::on_carriageway(&self.map, a.0, a.1) && !crate::sidewalks::on_carriageway(&self.map, b.0, b.1) { b } else { a }
                }
            };
            let pw = crate::people::World { map: &self.map, lots: &self.lots, fields: &self.fields, seed: self.seed, motor: true };
            // B202: the door of the building, not a tile inside its walls.
            let jd = crate::people::outside_door(&pw, job);
            let door = (jd.0 as f32 + 0.5, jd.1 as f32 + 0.5);
            let own = self.commute.dest.get(&(id as u32)).map_or(true, |d| d.own);
            let park = self.people.car_park.get(id).copied().flatten();
            let crow = (bay.0 - door.0).abs() + (bay.1 - door.1).abs();
            let len = match (own, park) {
                (false, Some(a)) => self.people.route_len(a, job).unwrap_or(crow * 1.25) + 2.0,
                _ => crow,
            };
            let wd = (len / crate::dayplan::WALK_TILES_PER_HOUR).clamp(0.03, 0.3);
            // To the door once the car is in its bay (B281: the car's own clock,
            // not the plan's, which had them step out of nothing minutes later);
            // from it before they drive off (f runs from the bay, so the way
            // back is walked backwards).
            let since = (now - self.commute.parked_at.get(&(id as u32)).copied().unwrap_or(f64::NEG_INFINITY)) / 3600.0;
            let left = (pk.slot.until - now) / 3600.0;
            let wd = wd as f64;
            // ... through the door at its end of the walk.
            let step = if crate::people::steps_in(&pw, jd) { crate::people::DOOR_SECS as f64 / 3600.0 } else { 0.0 };
            let f = if (0.0..wd + step).contains(&since) {
                Some((since / wd) as f32)
            } else if left > 0.0 && left <= wd + step {
                Some((left / wd) as f32)
            } else {
                None
            };
            let Some(f) = f else { continue };
            let over = (f as f64 - 1.0) * wd;
            let f = f.min(1.0);
            let ds = crate::people::door_start(&pw, jd, door);
            let motor = true;
            let (x, y, dir) = match (own, park) {
                (false, Some(a)) => {
                    // From the bay to the car park's end of the pavement route
                    // (the first fifth of the walk), then along it.
                    let Some(start) = self.people.route_point(a, job, 0.0, motor) else { continue };
                    if f < 0.2 {
                        // Round the house when the straight line runs through
                        // it; failing that the straight line, and the people
                        // view's solid pass keeps the body out of the brick.
                        let (to, t) = ((start.0, start.1), f / 0.2);
                        let leg = crate::people::clear_leg(&pw, bay, to).unwrap_or([bay, ((bay.0 + to.0) * 0.5, (bay.1 + to.1) * 0.5), to]);
                        let (x, y, _) = crate::people::along_leg(&leg, t);
                        (x, y, start.2)
                    } else {
                        match self.people.route_point(a, job, (f - 0.2) / 0.8, motor) {
                            Some(r) => r,
                            None => continue,
                        }
                    }
                }
                _ => {
                    // Straight to the door, or round the corner of the
                    // building when the straight line runs through it. With no
                    // open way at all the straight line stands (and the solid
                    // pass keeps the body out of the brick): better a walker
                    // on the wrong side of a wall than a resident who never
                    // appears.
                    let leg = crate::people::clear_leg(&pw, bay, door).unwrap_or([bay, ((bay.0 + door.0) * 0.5, (bay.1 + door.1) * 0.5), door]);
                    crate::people::along_leg(&leg, f)
                }
            };
            let n = out.len();
            if over > 0.0 && step > 0.0 {
                let leaving = (0.0..wd + step).contains(&left) && !(0.0..wd + step).contains(&since);
                out.push(crate::people::door_step(&pw, jd, (over / step) as f32, leaving, p, false, Prop::None, 0.0, ds));
                crate::people::name_figures(out, n, self.people.walk_key(id as u32));
                continue;
            }
            // The last fifth leans to where the step begins.
            let (x, y) = if f > 0.8 && step > 0.0 {
                let k = (f - 0.8) / 0.2;
                let end = match (own, park) {
                    (false, Some(a)) => self.people.route_point(a, job, 1.0, motor).map_or(door, |r| (r.0, r.1)),
                    _ => door,
                };
                (x + (ds.0 - end.0) * k, y + (ds.1 - end.1) * k)
            } else {
                (x, y)
            };
            out.push(Figure {
                x,
                y,
                pose: Pose::Walk,
                tone: tone_of(p),
                child: false,
                prop: Prop::None,
                dir: if since < 0.0 || since >= wd + step { (dir + 2) % 4 } else { dir },
                open: false,
                lift: 0,
                gait: Gait::NONE,
            });
            crate::people::name_figures(out, n, self.people.walk_key(id as u32));
        }
    }

    /// How many cars are out on the road for residents right now.
    pub fn commuter_cars_on_road(&self) -> usize {
        self.traffic.vehicles.iter().filter(|v| v.person.is_some()).count()
    }
}
