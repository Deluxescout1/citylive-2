//! B186 (D172): people ride the trains.
//!
//! The line has one station, so a rail trip is a trip between the town and the
//! rest of the world: some residents work (or spend the day) out of town and
//! take the morning train out and the evening train home; people from out of
//! town step off the train, walk to a shop or a workplace and, hours later,
//! walk back and board. Every one of them walks the pavement (the same
//! `commute_path` and `side_route_trip` the residents use), waits on the
//! platform near the door of a car, steps into a standing train (its doors are
//! open, T84) and, on the way back, steps out of one and walks off. Nothing
//! teleports: a rider is always a walker, a waiter, or inside a car.
//!
//! The state is **derived, not saved**: a load re-seeds each resident from the
//! hour (before their train: at home; after it: away until their evening
//! train; mid-walk: the trip restarts from their door), so a reloaded city
//! carries on sensibly.

use std::collections::BTreeSet;

use crate::people::{self, Figure, Gait, Pose, Prop, World};
use crate::rail::{pax_cars, MoverKind, UNIT_BACK};
use crate::{dayplan, Sim};

/// Walking pace in tiles per second (the residents' own).
pub const PACE: f32 = dayplan::WALK_TILES_PER_HOUR / 3600.0;
/// Residents who ride, at most (cost and crowd).
pub const MAX_RESIDENTS: usize = 90;
/// Visitors from out of town in the city at once, at most.
pub const MAX_VISITORS: usize = 40;
/// Furthest a rider lives from the platform (tiles, manhattan).
pub const MAX_WALK: i32 = 46;
/// Nearest (a neighbour of the station walks, not rides out).
pub const MIN_WALK: i32 = 3;
/// People who step off one train, at most.
pub const MAX_ALIGHT: usize = 9;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Phase {
    /// A resident at home (nothing drawn by the rider; the resident's own plan).
    Home,
    /// Walking the path toward the platform: tiles covered.
    WalkIn(f32),
    /// Standing on the platform at `spot`.
    Wait,
    /// Walking from the spot to the car door; `delay` is a stagger in seconds.
    Board { t: f32, delay: f32 },
    /// Out of town (resident) until their evening train.
    Away,
    /// Stepping out of a car and walking to the path's foot.
    Alight { t: f32 },
    /// Walking the path away from the platform: tiles covered.
    WalkOut(f32),
    /// A visitor indoors at their destination until `until` (hour of day).
    Stay,
    /// Done for good (a visitor who left).
    Gone,
}

#[derive(Clone, Debug)]
pub struct Rider {
    /// The resident (index into the roster), or `None` for a visitor.
    pub who: Option<usize>,
    pub tone: u8,
    pub phase: Phase,
    /// Door → platform tile.
    pub path: Vec<(i32, i32)>,
    pub side: Option<crate::sidewalks::SideRoute>,
    /// The platform tile the path ends at.
    pub plat: (i32, i32),
    /// Which car of the train (1-based trailing index) the rider uses.
    pub unit: u8,
    /// Where the rider stands, and where the door is, in tiles.
    pub spot: (f32, f32),
    pub door: (f32, f32),
    /// Hour the resident boards the morning train, and is ready to come back.
    pub leave_h: f32,
    pub ret_h: f32,
    /// Hour a visitor leaves.
    pub stay_until: f32,
    /// The day the rider last finished a round trip (residents).
    pub done_day: i64,
    /// Walk jitter (lane offset) 0..1.
    pub j: f32,
    /// Distance covered for the stride, never backwards.
    pub dist: f32,
    /// Home or destination door (the path's far end).
    pub origin: (i32, i32),
}

/// Counters for tests and the handback.
#[derive(Clone, Copy, Default, Debug)]
pub struct RiderStats {
    pub boarded: u32,
    pub alighted: u32,
    /// Arrived at the door they were walking to.
    pub arrived: u32,
    /// Boarded in the rush hours (07:00–09:30 and 16:30–18:30).
    pub rush_boarded: u32,
    pub rush_alighted: u32,
    pub visitors: u32,
    pub missed: u32,
}

#[derive(Default)]
pub struct Riders {
    pub list: Vec<Rider>,
    pub stats: RiderStats,
    /// The hour (0..24) and day the riders keep, advanced by `dt` and
    /// re-synced to the city clock whenever that moves.
    pub hour: f64,
    day: i64,
    last_hod: f64,
    init: bool,
    /// A passenger train stands at the platform (handled).
    standing: bool,
    /// B188: the hour the last passenger train arrived (visitors scale with
    /// the gap, so a more frequent timetable spreads them, not multiplies them).
    last_arrive_h: Option<f32>,
    /// Resident ids that are out of the ordinary picture right now.
    pub hold: BTreeSet<usize>,
    cache: Vec<(((i32, i32), (i32, i32)), Option<(Vec<(i32, i32)>, Option<crate::sidewalks::SideRoute>)>)>,
    cache_day: i64,
    /// Day of the last roster sweep.
    sweep_day: i64,
    seq: u32,
    geom: Option<((u8, bool, usize, usize), Geom)>,
}

/// Door geometry of the station: which platform tile and where a car's door is.
#[derive(Clone)]
struct Geom {
    /// Unit vector along the track.
    along: (f32, f32),
    /// Platform tiles with the unit vector from the track toward them.
    plats: Vec<((i32, i32), (f32, f32))>,
    /// Centres of the car bodies of a standing train (trailing index 1..).
    cars: Vec<(f32, f32)>,
    /// Cars with doors that open.
    n_doors: usize,
}

fn dir_of(dx: f32, dy: f32) -> u8 {
    if dx.abs() >= dy.abs() {
        if dx >= 0.0 { 0 } else { 2 }
    } else if dy >= 0.0 {
        1
    } else {
        3
    }
}

/// The door of the car nearest a standing spot, on the spot's own platform.
fn door_for(g: &Geom, spot: (f32, f32)) -> Option<(f32, f32)> {
    let tile = (spot.0.floor() as i32, spot.1.floor() as i32);
    let n = g.plats.iter().find(|(pt, _)| *pt == tile)?.1;
    let along = |p: (f32, f32)| p.0 * g.along.0 + p.1 * g.along.1;
    let c = g.cars.iter().min_by(|a, b| (along(**a) - along(spot)).abs().total_cmp(&(along(**b) - along(spot)).abs()))?;
    Some((c.0 + n.0 * 0.62, c.1 + n.1 * 0.62))
}

fn h01(seed: u64, a: u64, salt: u64) -> f32 {
    let mut x = seed ^ a.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ salt.wrapping_mul(0xC2B2_AE3D_27D4_EB4F);
    x ^= x >> 31;
    x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x ^= x >> 29;
    ((x >> 40) as f32) / (1u64 << 24) as f32
}

impl Sim {
    /// Where the platform side doors are for a train that stands with `cars`
    /// trailing units at the platform (a canonical one when none stands yet).
    fn station_geom(&self, cars: u8, head_door: bool) -> Option<Geom> {
        let sb = self.rail.station_build.as_ref()?;
        let st = self.rail.station?;
        let si = self.rail.line.iter().position(|&p| p == st)?;
        if si == 0 || si + 1 >= self.rail.line.len() {
            return None;
        }
        let (a, b) = (self.rail.line[si - 1], self.rail.line[si + 1]);
        let (dx, dy) = ((b.0 - a.0) as f32, (b.1 - a.1) as f32);
        let along = if dx.abs() > dy.abs() { (dx.signum(), 0.0) } else { (0.0, dy.signum()) };
        let line: BTreeSet<(i32, i32)> = self.rail.line.iter().copied().collect();
        let mut plats = Vec::new();
        for &(x, y, _) in &sb.platforms {
            // The track is the neighbour across the platform's width.
            for n in [(0i32, 1i32), (0, -1), (1, 0), (-1, 0)] {
                if n.0 as f32 * along.0 + n.1 as f32 * along.1 != 0.0 {
                    continue;
                }
                // A platform tile beside the track tile `(x + n.0 .. )`.
                if line.contains(&(x + n.0, y + n.1)) {
                    plats.push(((x, y), (-n.0 as f32, -n.1 as f32)));
                    break;
                }
            }
        }
        if plats.is_empty() {
            return None;
        }
        // The head stops where the timetable stops it.
        let half = (sb.kind.platform_len() as f32 / 2.0).floor();
        let units = cars as f32 + 1.0;
        let stop = (si as f32 - half - 0.5 + units * UNIT_BACK - crate::rail::UNIT_HALF).max(si as f32 + half).max(2.5);
        // A route-shaped mover to pose along the line.
        let probe = crate::rail::Mover {
            kind: MoverKind::Train,
            route: self.rail.line.clone(),
            travelled: stop,
            speed: 0.0,
            shuttle: false,
            back: false,
            cars,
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
        let mut centres = Vec::new();
        let first = if head_door { 0 } else { 1 };
        for k in first..=(cars as usize) {
            let (p, _) = probe.pose_at(stop - k as f32 * UNIT_BACK);
            centres.push(p);
        }
        let n_doors = centres.len();
        Some(Geom { along, plats, cars: centres, n_doors })
    }

    /// A pavement route (door → platform tile), cached for the day.
    fn rider_route(
        &mut self,
        from: (i32, i32),
        plat: (i32, i32),
    ) -> Option<(Vec<(i32, i32)>, Option<crate::sidewalks::SideRoute>)> {
        let mut r = std::mem::take(&mut self.rail.riders);
        if r.cache_day != self.plan_day() {
            r.cache.clear();
            r.cache_day = self.plan_day();
        }
        if let Some((_, hit)) = r.cache.iter().find(|(k, _)| *k == (from, plat)) {
            let out = hit.clone();
            self.rail.riders = r;
            return out;
        }
        let world = World { map: &self.map, lots: &self.lots, fields: &self.fields, seed: self.seed, motor: self.motor_traffic() };
        let mut blocked = BTreeSet::new();
        for l in world.lots.iter() {
            for ty in l.y..l.y + l.h {
                for tx in l.x..l.x + l.w {
                    blocked.insert((tx, ty));
                }
            }
        }
        // The track is a wall (crossings stay open); so is the station hall.
        let crossings: BTreeSet<(i32, i32)> = self.level_crossings().into_iter().collect();
        for &t in &self.rail.line {
            if !crossings.contains(&t) {
                blocked.insert(t);
            }
        }
        if let Some(sb) = &self.rail.station_build {
            let z = sb.building;
            for ty in z.y..z.y + z.h {
                for tx in z.x..z.x + z.w {
                    blocked.insert((tx, ty));
                }
            }
            for &(x, y, _) in &sb.platforms {
                blocked.remove(&(x, y));
            }
            for &t in &sb.forecourt {
                blocked.remove(&t);
            }
        }
        blocked.remove(&from);
        blocked.remove(&plat);
        let lanes = self.map.tiles.iter().filter(|t| t.kind.is_lane()).count();
        let lane_tiles: Vec<(i32, i32)> = if lanes >= 4 {
            (0..self.map.h)
                .flat_map(|y| (0..self.map.w).map(move |x| (x, y)))
                .filter(|&(x, y)| self.map.at(x, y).kind.is_lane())
                .collect()
        } else {
            Vec::new()
        };
        let mut out = None;
        for attempt in 0..4u64 {
            let Some(mut path) = people::commute_path(&world, &blocked, &lane_tiles, from, plat, self.seed ^ 0x51DE ^ attempt.wrapping_mul(0x9E37_79B9)) else {
                break;
            };
            people::trim_park_ends(&world, &mut path);
            if path.len() < 2 {
                break;
            }
            let side = crate::sidewalks::side_route_trip(world.map, &path).map(|r| r.densified());
            let dense = people::densify(&path);
            let clean = side.is_some();
            out = Some((dense, side));
            if clean {
                break;
            }
        }
        if r.cache.len() > 400 {
            r.cache.clear();
        }
        r.cache.push(((from, plat), out.clone()));
        self.rail.riders = r;
        out
    }

    /// Where a path stands at `s` tiles from its start (walking to the
    /// platform) — position and facing (as the walker walks the path forwards).
    fn rider_at(rd: &Rider, s: f32, forward: bool) -> (f32, f32, u8) {
        let tiles: &[(i32, i32)] = match &rd.side {
            Some(sr) => &sr.tiles,
            None => &rd.path,
        };
        let n = tiles.len().max(2) as f32 - 1.0;
        let f = (s / n).clamp(0.0, 1.0);
        let g = if forward { f } else { 1.0 - f };
        let (x, y) = match &rd.side {
            Some(sr) => sr.at(g, rd.j),
            None => people::along_tiles(&rd.path, g, rd.j),
        };
        // B194: on a pavement route, the way the body moves (offset swing included).
        let d = rd.side.as_ref().and_then(|sr| sr.heading(g, rd.j)).unwrap_or_else(|| people::dir_along_tiles(tiles, g));
        (x, y, if forward { d } else { (d + 2) % 4 })
    }

    fn path_len(rd: &Rider) -> f32 {
        match &rd.side {
            Some(sr) => sr.tiles.len().max(2) as f32 - 1.0,
            None => rd.path.len().max(2) as f32 - 1.0,
        }
    }

    fn is_rush(h: f32) -> bool {
        (7.0..9.5).contains(&h) || (16.5..18.6).contains(&h)
    }

    /// Pick a car and a standing spot for a rider on a platform tile.
    fn pick_spot(&self, g: &Geom, who: u64, rd: &mut Rider) -> bool {
        // The cars whose centre is beside a platform tile.
        let mut best: Vec<(usize, (i32, i32), (f32, f32))> = Vec::new();
        for (k, c) in g.cars.iter().enumerate() {
            for &(pt, n) in &g.plats {
                // The platform tile directly across from the car.
                let on = (c.0 + n.0 * 1.0).floor() as i32 == pt.0 && (c.1 + n.1 * 1.0).floor() as i32 == pt.1;
                if on {
                    best.push((k, pt, n));
                }
            }
        }
        if best.is_empty() {
            return false;
        }
        // Prefer cars near the rider's own platform tile.
        best.sort_by_key(|&(k, pt, _)| {
            let c = g.cars[k];
            let d = (pt.0 as f32 + 0.5 - c.0).abs() + (pt.1 as f32 + 0.5 - c.1).abs();
            (d * 10.0) as i32
        });
        let pick = {
            let same: Vec<_> = best.iter().filter(|b| b.1 == rd.plat).copied().collect();
            let pool = if same.is_empty() { best } else { same };
            let i = (h01(self.seed, who, 91 + self.rail.riders.seq as u64) * pool.len() as f32) as usize;
            pool[i.min(pool.len() - 1)]
        };
        let (k, _pt, n) = pick;
        let c = g.cars[k];
        let slide = (h01(self.seed, who ^ (self.rail.riders.seq as u64) << 8, 17) - 0.5) * 1.5;
        let depth = 0.82 + 0.3 * h01(self.seed, who, 19);
        rd.unit = k as u8;
        rd.door = (c.0 + n.0 * 0.62, c.1 + n.1 * 0.62);
        rd.spot = (c.0 + n.0 * depth + g.along.0 * slide, c.1 + n.1 * depth + g.along.1 * slide);
        true
    }

    /// The city's resident riders: those who live a walk from the platform.
    fn sweep_riders(&mut self, geom: &Geom) {
        let day = self.rail.riders.day;
        if self.rail.riders.sweep_day == day {
            return;
        }
        self.rail.riders.sweep_day = day;
        let st = match self.rail.station {
            Some(s) => s,
            None => return,
        };
        let car_mode = self.people.car_mode.clone();
        let era = self.era();
        let want = match era {
            crate::Era::Settlement | crate::Era::Village => 0.2,
            crate::Era::Town => 0.30,
            _ => 0.42,
        };
        let have: BTreeSet<usize> = self.rail.riders.list.iter().filter_map(|r| r.who).collect();
        let mut add = Vec::new();
        let mut count = have.len();
        for (id, p) in self.people.list.iter().enumerate() {
            if count >= MAX_RESIDENTS {
                break;
            }
            if have.contains(&id) || !p.alive() || p.age < 16 || p.age > 70 {
                continue;
            }
            let (Some(home), Some(_job)) = (p.home, p.job) else { continue };
            if p.job_kind.keeps_nights() {
                continue;
            }
            let d = (home.0 - st.0).abs() + (home.1 - st.1).abs();
            if !(MIN_WALK..=MAX_WALK).contains(&d) {
                continue;
            }
            // Car owners mostly drive; people near the platform walk to it.
            let car = car_mode.get(id).copied().unwrap_or(false);
            let near = 1.0 + (1.0 - d as f32 / MAX_WALK as f32) * 0.6;
            let prob = want * near * if car { 0.25 } else { 1.0 } * if p.job.is_some() { 0.34 } else { 0.1 };
            if h01(self.seed, id as u64, 0xA11) >= prob {
                continue;
            }
            add.push((id, home, people::tone_of(p)));
            count += 1;
        }
        for (id, home, tone) in add {
            let plat = geom.plats[(h01(self.seed, id as u64, 0xA12) * geom.plats.len() as f32) as usize % geom.plats.len()].0;
            self.rail.riders.list.push(Rider {
                who: Some(id),
                tone,
                phase: Phase::Home,
                path: Vec::new(),
                side: None,
                plat,
                unit: 0,
                spot: (0.0, 0.0),
                door: (0.0, 0.0),
                leave_h: 6.7 + 1.9 * h01(self.seed, id as u64, 0xA13),
                ret_h: 16.4 + 2.3 * h01(self.seed, id as u64, 0xA14),
                stay_until: 0.0,
                done_day: i64::MIN,
                j: h01(self.seed, id as u64, 0xA15),
                dist: 0.0,
                origin: home,
            });
        }
        // Those who are gone from town or dead drop out when they are home.
        let alive: Vec<bool> = self.people.list.iter().map(|p| p.alive() && p.home.is_some()).collect();
        self.rail.riders.list.retain(|r| match r.who {
            Some(id) => alive.get(id).copied().unwrap_or(false) || !matches!(r.phase, Phase::Home),
            None => true,
        });
    }

    /// B186: step the riders by `dt` seconds (called from `transport_step`).
    pub(crate) fn riders_step(&mut self, dt: f32) {
        if self.rail.line.len() < 12 || self.rail.station_build.is_none() || self.rail.station.is_none() {
            return;
        }
        // The hour the riders keep: the city's, re-synced when it moves.
        let hod = self.hod();
        {
            let today = self.plan_day();
            let r = &mut self.rail.riders;
            if !r.init || (hod - r.last_hod).abs() > 1e-6 {
                r.hour = hod;
                r.last_hod = hod;
                r.day = today;
            } else {
                r.hour += dt as f64 / 3600.0;
                if r.hour >= 24.0 {
                    r.hour -= 24.0;
                    r.day += 1;
                }
            }
        }
        let hour = self.rail.riders.hour as f32;
        let day = self.rail.riders.day;
        let weekday = (day + 3).rem_euclid(7);
        // The train that stands, if any.
        let stand = self
            .rail
            .movers
            .iter()
            // B188 stage 4: the riders use the near platform (a down train
            // calls at the far one).
            .find(|m| m.kind == MoverKind::Train && m.set != 2 && m.line == crate::network::UP && m.dwell > 0.0 && m.cooldown > 0.0)
            .map(|m| (m.cars, m.set, m.mode, m.dwell));
        let platform = self.rail.station_build.as_ref().map(|s| s.kind.platform_len()).unwrap_or(3) as u8;
        // The geometry: of the standing train, else of a canonical one.
        let (cars, head_door, dwell) = match stand {
            Some((c, set, _m, d)) => (c, set == 1, d),
            None => {
                let electric = self.rail.electrified;
                let steam = self.era() < crate::Era::City && !electric;
                (pax_cars(platform, steam, electric), electric, 0.0)
            }
        };
        let key = (cars, head_door, self.rail.line.len(), self.rail.station_build.as_ref().map_or(0, |s| s.platforms.len()));
        let geom = match &self.rail.riders.geom {
            Some((k, g)) if *k == key => g.clone(),
            _ => {
                let Some(g) = self.station_geom(cars, head_door) else { return };
                self.rail.riders.geom = Some((key, g.clone()));
                g
            }
        };
        // First call after a load: seed each resident from the hour.
        if !self.rail.riders.init {
            self.rail.riders.init = true;
            self.sweep_riders(&geom);
            for rd in self.rail.riders.list.iter_mut() {
                if rd.who.is_some() {
                    let away_day = weekday < 5;
                    rd.phase = if away_day && hour > rd.leave_h + 0.3 && hour < rd.ret_h { Phase::Away } else { Phase::Home };
                    if rd.phase == Phase::Away {
                        rd.done_day = day;
                        if let Some(id) = rd.who {
                            self.rail.riders.hold.insert(id);
                        }
                    }
                    if away_day && hour > rd.ret_h {
                        rd.done_day = day;
                    }
                }
            }
        } else {
            self.sweep_riders(&geom);
        }
        // A train arrives: the people on the platform board, the ones who are
        // due come off.
        let open = stand.is_some() && dwell > 5.0 && dwell < crate::rail::TRAIN_DWELL - 1.5;
        let arrived = stand.is_some() && !self.rail.riders.standing;
        if stand.is_none() {
            self.rail.riders.standing = false;
        }
        let mut list = std::mem::take(&mut self.rail.riders.list);
        let mut stats = self.rail.riders.stats;
        let seed = self.seed;
        if arrived {
            self.rail.riders.standing = true;
            self.rail.riders.seq = self.rail.riders.seq.wrapping_add(1);
            // Who steps off: residents whose evening train this is, then visitors.
            let mut off = 0usize;
            for rd in list.iter_mut() {
                if off >= MAX_ALIGHT {
                    break;
                }
                if rd.who.is_some() && rd.phase == Phase::Away && (hour >= rd.ret_h || rd.done_day != day) {
                    if self.pick_spot(&geom, rd.who.unwrap() as u64, rd) {
                        rd.phase = Phase::Alight { t: -(1.5 + off as f32 * 1.6) };
                        rd.dist = 0.0;
                        off += 1;
                        stats.alighted += 1;
                        if Self::is_rush(hour) {
                            stats.rush_alighted += 1;
                        }
                    }
                }
            }
            // Visitors from out of town.
            let live = list.iter().filter(|r| r.who.is_none() && r.phase != Phase::Gone).count();
            let k = if (6.5..9.5).contains(&hour) {
                2.0 + h01(seed, self.rail.riders.seq as u64, 0xB1) * 4.0
            } else if (9.5..19.0).contains(&hour) {
                h01(seed, self.rail.riders.seq as u64, 0xB2) * 2.4
            } else {
                0.0
            };
            // B188: the numbers above are per train at the old ~5-minute (one in two trains was freight)
            // passenger gap; a demand timetable (stage 3) may run trains every
            // minute, so a train brings the visitors of its own gap.
            let gap_s = match self.rail.riders.last_arrive_h {
                Some(h) if hour > h => (hour - h) * 3600.0,
                _ => 300.0,
            };
            self.rail.riders.last_arrive_h = Some(hour);
            let k = (k * (gap_s / 300.0).clamp(0.2, 1.5)).round() as usize;
            let mut spawned = 0;
            let mut tries = 0;
            let jobs: Vec<(i32, i32)> = self.people.list.iter().filter_map(|p| if p.alive() { p.job } else { None }).collect();
            let st = self.rail.station.unwrap();
            while spawned < k && off < MAX_ALIGHT && live + spawned < MAX_VISITORS && !jobs.is_empty() && tries < 12 {
                tries += 1;
                let s = self.rail.riders.seq as u64 * 31 + tries as u64;
                let dest = jobs[(h01(seed, s, 0xB3) * jobs.len() as f32) as usize % jobs.len()];
                let d = (dest.0 - st.0).abs() + (dest.1 - st.1).abs();
                if !(MIN_WALK..=MAX_WALK).contains(&d) {
                    continue;
                }
                let plat = geom.plats[(h01(seed, s, 0xB4) * geom.plats.len() as f32) as usize % geom.plats.len()].0;
                let Some((path, side)) = self.rider_route(dest, plat) else { continue };
                let mut rd = Rider {
                    who: None,
                    tone: (h01(seed, s, 0xB5) * 7.9) as u8,
                    phase: Phase::Gone,
                    path,
                    side,
                    plat,
                    unit: 0,
                    spot: (0.0, 0.0),
                    door: (0.0, 0.0),
                    leave_h: 0.0,
                    ret_h: 0.0,
                    stay_until: (hour + 2.5 + 5.0 * h01(seed, s, 0xB6)).min(21.5),
                    done_day: day,
                    j: h01(seed, s, 0xB7),
                    dist: 0.0,
                    origin: dest,
                };
                if !self.pick_spot(&geom, s, &mut rd) {
                    continue;
                }
                rd.phase = Phase::Alight { t: -(1.5 + off as f32 * 1.6) };
                list.push(rd);
                spawned += 1;
                off += 1;
                stats.alighted += 1;
                stats.visitors += 1;
                if Self::is_rush(hour) {
                    stats.rush_alighted += 1;
                }
            }
        }
        // Per-rider steps.
        let mut board_stagger = 0.0f32;
        for rd in list.iter_mut() {
            match rd.phase {
                Phase::Home => {
                    let Some(id) = rd.who else { continue };
                    if weekday >= 5 && h01(seed, id as u64 ^ (day as u64) << 20, 0xC1) >= 0.22 {
                        continue;
                    }
                    if rd.done_day == day {
                        continue;
                    }
                    // Leave in time to walk to the platform.
                    if hour + 0.65 < rd.leave_h || hour > rd.leave_h + 1.2 {
                        continue;
                    }
                    let alive = self.people.list.get(id).is_some_and(|p| p.alive());
                    if !alive {
                        continue;
                    }
                    if rd.path.is_empty() {
                        let (o, pl) = (rd.origin, rd.plat);
                        match self.rider_route(o, pl) {
                            Some((p, s)) => {
                                rd.path = p;
                                rd.side = s;
                            }
                            None => {
                                rd.done_day = day;
                                continue;
                            }
                        }
                    }
                    let lead = Self::path_len(rd) / PACE / 3600.0;
                    if hour + lead as f32 + 0.01 >= rd.leave_h {
                        rd.phase = Phase::WalkIn(0.0);
                        rd.dist = 0.0;
                        rd.done_day = day;
                        self.rail.riders.hold.insert(id);
                    }
                }
                Phase::WalkIn(s) => {
                    let n = Self::path_len(rd);
                    let s2 = s + PACE * dt;
                    if s2 >= n {
                        // At the platform: stand beside a door.
                        if self.pick_spot(&geom, rd.who.map_or(rd.origin.0 as u64, |w| w as u64), rd) {
                            rd.phase = Phase::Wait;
                        } else {
                            rd.phase = Phase::WalkIn(n);
                        }
                    } else {
                        rd.phase = Phase::WalkIn(s2);
                    }
                    rd.dist += PACE * dt;
                }
                Phase::Wait => {
                    if open {
                        // Doors open: step to the door, one after another.
                        if let Some(d) = door_for(&geom, rd.spot) {
                            rd.door = d;
                        }
                        board_stagger += 0.8;
                        rd.phase = Phase::Board { t: 0.0, delay: board_stagger };
                    }
                }
                Phase::Board { t, delay } => {
                    if stand.is_none() || dwell < 2.0 {
                        // The train left: back to standing at the spot.
                        rd.phase = Phase::Wait;
                        stats.missed += 1;
                        continue;
                    }
                    if delay > 0.0 {
                        rd.phase = Phase::Board { t, delay: delay - dt };
                        continue;
                    }
                    let len = ((rd.door.0 - rd.spot.0).powi(2) + (rd.door.1 - rd.spot.1).powi(2)).sqrt().max(0.2);
                    let t2 = t + PACE * dt / len;
                    rd.dist += PACE * dt;
                    if t2 >= 1.0 {
                        stats.boarded += 1;
                        if Self::is_rush(hour) {
                            stats.rush_boarded += 1;
                        }
                        match rd.who {
                            Some(id) => {
                                rd.phase = Phase::Away;
                                self.rail.riders.hold.insert(id);
                            }
                            None => rd.phase = Phase::Gone,
                        }
                    } else {
                        rd.phase = Phase::Board { t: t2, delay: 0.0 };
                    }
                }
                Phase::Alight { t } => {
                    // From the door to the foot of the path, over the platform.
                    let tc = (rd.plat.0 as f32 + 0.5, rd.plat.1 as f32 + 0.5);
                    let len = ((tc.0 - rd.door.0).powi(2) + (tc.1 - rd.door.1).powi(2)).sqrt().max(0.4);
                    if t < 0.0 {
                        // Still inside the car, waiting for the doors and the people in front.
                        rd.phase = Phase::Alight { t: (t + dt).min(0.0) };
                        continue;
                    }
                    let t2 = t + PACE * dt / len;
                    rd.dist += PACE * dt;
                    if t2 >= 1.0 {
                        rd.phase = Phase::WalkOut(0.0);
                    } else {
                        rd.phase = Phase::Alight { t: t2 };
                    }
                }
                Phase::WalkOut(s) => {
                    let n = Self::path_len(rd);
                    rd.dist += PACE * dt;
                    if s + PACE * dt >= n {
                        stats.arrived += 1;
                        match rd.who {
                            Some(id) => {
                                rd.phase = Phase::Home;
                                self.rail.riders.hold.remove(&id);
                            }
                            None => rd.phase = Phase::Stay,
                        }
                    } else {
                        rd.phase = Phase::WalkOut(s + PACE * dt);
                    }
                }
                Phase::Stay => {
                    if hour >= rd.stay_until || rd.done_day != day {
                        rd.phase = Phase::WalkIn(0.0);
                        rd.dist = 0.0;
                    }
                }
                Phase::Away | Phase::Gone => {}
            }
        }
        list.retain(|r| r.phase != Phase::Gone);
        // A resident who is out when the sim has no more room (retired).
        self.rail.riders.stats = stats;
        self.rail.riders.list = list;
        self.people.rail_hold = self.rail.riders.hold.clone();
    }

    /// The figures riders draw: walkers on the pavement, people standing on
    /// the platform, people stepping to or from a door.
    pub(crate) fn rider_figures(&self, out: &mut Vec<Figure>) {
        for rd in &self.rail.riders.list {
            let mut fig = |x: f32, y: f32, pose: Pose, dir: u8, dist: f32| {
                out.push(Figure {
                    x,
                    y,
                    pose,
                    tone: rd.tone,
                    child: false,
                    prop: Prop::None,
                    dir,
                    open: false,
                    lift: 0,
                    gait: if pose == Pose::Walk { Gait::along(dist) } else { Gait::NONE },
                });
            };
            match rd.phase {
                Phase::WalkIn(s) => {
                    if rd.path.len() < 2 {
                        continue;
                    }
                    let (x, y, d) = Self::rider_at(rd, s, true);
                    fig(x, y, Pose::Walk, d, rd.dist);
                }
                Phase::WalkOut(s) => {
                    if rd.path.len() < 2 {
                        continue;
                    }
                    let (x, y, d) = Self::rider_at(rd, s, false);
                    fig(x, y, Pose::Walk, d, rd.dist);
                }
                Phase::Wait => {
                    // Facing the track.
                    let (dx, dy) = (rd.door.0 - rd.spot.0, rd.door.1 - rd.spot.1);
                    fig(rd.spot.0, rd.spot.1, Pose::Stand, dir_of(dx, dy), 0.0);
                }
                Phase::Board { t, delay } => {
                    if delay > 0.0 {
                        let (dx, dy) = (rd.door.0 - rd.spot.0, rd.door.1 - rd.spot.1);
                        fig(rd.spot.0, rd.spot.1, Pose::Stand, dir_of(dx, dy), 0.0);
                    } else {
                        let x = rd.spot.0 + (rd.door.0 - rd.spot.0) * t;
                        let y = rd.spot.1 + (rd.door.1 - rd.spot.1) * t;
                        fig(x, y, Pose::Walk, dir_of(rd.door.0 - rd.spot.0, rd.door.1 - rd.spot.1), rd.dist);
                    }
                }
                Phase::Alight { t } => {
                    if t < 0.0 {
                        continue; // still inside the car
                    }
                    let tc = (rd.plat.0 as f32 + 0.5, rd.plat.1 as f32 + 0.5);
                    let x = rd.door.0 + (tc.0 - rd.door.0) * t;
                    let y = rd.door.1 + (tc.1 - rd.door.1) * t;
                    fig(x, y, Pose::Walk, dir_of(tc.0 - rd.door.0, tc.1 - rd.door.1), rd.dist);
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Pace;

    fn city(seed: u64, days: f64) -> Sim {
        let vp = map::world_for_viewport(1920, 1080);
        let focus = map::screen_to_tile(&vp, 960.0, 540.0);
        let mut s = Sim::with_focus(seed, Pace::Month, vp.w, vp.h, focus);
        s.set_viewport(vp.origin.0, vp.origin.1, 1920, 1080);
        s.run_to(8.0 * 86400.0);
        s.plan_rail();
        s.run_to(days * 86400.0);
        s.plan_rail();
        s
    }

    /// A weekday's trains, from `from` to `to` o'clock, in quarter-second steps.
    fn run_hours(s: &mut Sim, from: f64, to: f64) {
        s.set_clock_hour(from);
        let n = ((to - from) * 3600.0 / 0.25) as usize;
        for _ in 0..n {
            s.transport_step(0.25);
        }
    }

    /// A weekday on a seed with a passenger line: by day 40 the rush hours
    /// carry riders on and off the trains (measured: 74-85 boarded and 23-30
    /// alighted in the 05:30-10:00 window over seeds 1, 3, 7, 9; the floor is
    /// set at a third of the lowest), and every one of them reaches the door
    /// they were walking to; nobody is left stuck on the way at night.
    #[test]
    fn rush_hour_riders_board_alight_and_arrive() {
        let mut s = city(5, 40.0);
        assert!(s.rail.station.is_some(), "no station on seed 5");
        while s.weekday() as i64 != 2 {
            s.run_to(s.time + 86400.0);
        }
        run_hours(&mut s, 5.5, 10.0);
        let a = s.rail.riders.stats;
        assert!(a.rush_boarded >= 25, "only {} boarded at the morning rush: {a:?}", a.rush_boarded);
        assert!(a.rush_alighted >= 8, "only {} alighted at the morning rush: {a:?}", a.rush_alighted);
        run_hours(&mut s, 10.0, 23.5);
        let b = s.rail.riders.stats;
        assert!(b.rush_boarded > a.rush_boarded && b.rush_alighted > a.rush_alighted, "the evening rush is empty: {b:?}");
        // Everyone who stepped off a train has either arrived or is still walking.
        let walking = s
            .rail
            .riders
            .list
            .iter()
            .filter(|r| matches!(r.phase, Phase::Alight { .. } | Phase::WalkOut(_)))
            .count() as u32;
        assert_eq!(b.alighted, b.arrived + walking, "somebody who got off never arrived: {b:?}");
        // No resident is held out of the picture at home, and nobody is stuck waiting.
        for r in &s.rail.riders.list {
            if let Some(id) = r.who {
                assert_eq!(s.rail.riders.hold.contains(&id), r.phase != Phase::Home, "hold out of step with {:?}", r.phase);
            }
            assert!(!matches!(r.phase, Phase::Wait | Phase::WalkIn(_)) || r.who.is_none() || r.leave_h > 22.0, "a rider still on the way at 23:30: {:?}", r.phase);
        }
    }
}
