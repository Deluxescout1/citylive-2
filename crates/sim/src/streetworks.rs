//! Street furniture, installed by visible crews (B41/D63).
//!
//! When a lane becomes a paved street the town furnishes it, in order and one
//! tile at a time so the work is watchable (D33): a **line-painting truck** lays
//! the centre line along the street, then **signs** go up at the junctions, then
//! **street lights** are set at intervals, and in the town era **traffic lights**
//! appear at the big junctions. Everything is static once installed; only the
//! crews and the signal lamps animate.

use std::collections::BTreeSet;

use map::Kind;

use crate::roads::RoadClass;
use crate::Sim;

/// How long one tile of a job takes, in sim seconds (a street is minutes, not
/// one frame — D33).
pub const TILE_SECONDS: f64 = 18.0;
/// A street light every this many paved tiles.
pub const LAMP_EVERY: usize = 5;

/// What a crew is installing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobKind {
    /// Centre lines: a paint truck moving along the street.
    Paint,
    /// Street-name blades and stop signs at the junctions.
    Signs,
    /// Street-light poles along the street.
    Lamps,
    /// Traffic lights at the big junctions (town and later).
    Lights,
}

impl JobKind {
    pub fn name(self) -> &'static str {
        match self {
            JobKind::Paint => "painting the lines",
            JobKind::Signs => "putting up the signs",
            JobKind::Lamps => "setting the street lights",
            JobKind::Lights => "wiring the traffic lights",
        }
    }
}

/// A crew working along a street, one tile at a time.
#[derive(Clone, Debug)]
pub struct Job {
    pub kind: JobKind,
    pub path: Vec<(i32, i32)>,
    pub i: usize,
    pub next_at: f64,
}

/// Everything the town has installed on its streets (B41).
#[derive(Clone, Debug, Default)]
pub struct Streetworks {
    /// Tiles with a painted centre line.
    pub paint: BTreeSet<(i32, i32)>,
    /// Street-light poles.
    pub lamps: BTreeSet<(i32, i32)>,
    /// Signs: (x, y, 0 = street-name blade, 1 = stop sign).
    pub signs: Vec<(i32, i32, u8)>,
    /// Traffic lights at the big junctions.
    pub lights: BTreeSet<(i32, i32)>,
    /// The crews at work.
    pub jobs: Vec<Job>,
    /// Tiles already visited by a job of each kind, so nothing is redone.
    pub painted_done: BTreeSet<(i32, i32)>,
    pub lamps_done: BTreeSet<(i32, i32)>,
    pub signs_done: BTreeSet<(i32, i32)>,
    pub lights_done: BTreeSet<(i32, i32)>,
    /// Which sign each queued tile will carry (B55): decided when the job is planned.
    pub sign_plan: std::collections::BTreeMap<(i32, i32), u8>,
    /// B61: the town has furnished every street it has, so the crews go quiet.
    /// Holds the era the scan came up empty in (an era change can bring traffic
    /// lights), and is cleared whenever the street network or the town changes
    /// under it (`resume_streetworks`), so the whole network is no longer
    /// re-scanned and re-classed on every planning step for nothing.
    pub halted_in: Option<crate::Era>,
}

impl Streetworks {
    /// Where the crews are, for the renderer: (x, y, kind).
    pub fn crews(&self) -> Vec<(i32, i32, u8)> {
        self.jobs
            .iter()
            .filter_map(|j| {
                let p = j.path.get(j.i.min(j.path.len().saturating_sub(1)))?;
                let k = match j.kind {
                    JobKind::Paint => 0,
                    JobKind::Signs => 1,
                    JobKind::Lamps => 2,
                    JobKind::Lights => 3,
                };
                Some((p.0, p.1, k))
            })
            .collect()
    }

    /// Is anything still being installed?
    pub fn busy(&self) -> bool {
        !self.jobs.is_empty()
    }
}

impl Sim {
    /// B61: the street network changed (a lane laid, a street paved, a block
    /// opened, a plot cleared): let the crews look for work again.
    pub(crate) fn resume_streetworks(&mut self) {
        self.streetworks.halted_in = None;
        // B49: the tech crews look again too — a new street needs poles and a
        // new house has a bare roof.
        self.tech.halted_in = None;
        self.tech_wait_until = 0.0;
    }

    /// Is `(x, y)` an unmorphed paved lane tile?
    pub(crate) fn is_paved_lane(&self, x: i32, y: i32) -> bool {
        self.map.in_bounds(x, y)
            && !self.map.morphed(x, y)
            && self.map.at(x, y).kind.is_lane()
            && self.road_class(x, y).is_paved()
    }

    /// Is `(x, y)` an unmorphed lane tile?
    pub(crate) fn is_live_lane(&self, x: i32, y: i32) -> bool {
        self.map.in_bounds(x, y) && !self.map.morphed(x, y) && self.map.at(x, y).kind.is_lane()
    }

    /// Remove any furniture, signals, tech or transit stops on `(x, y)` (and any
    /// adjacent traffic light whose junction lost an arm) when `(x, y)` stops
    /// being a paved lane or is morphed (B200).
    pub(crate) fn prune_tile_furniture(&mut self, x: i32, y: i32) {
        let p = (x, y);
        let paved = self.is_paved_lane(x, y);
        let lane = self.is_live_lane(x, y);
        if !paved {
            self.streetworks.paint.remove(&p);
            self.streetworks.painted_done.remove(&p);
            self.streetworks.lamps.remove(&p);
            self.streetworks.lamps_done.remove(&p);
            self.streetworks.signs.retain(|&(sx, sy, _)| (sx, sy) != p);
            self.streetworks.signs_done.remove(&p);
            self.streetworks.sign_plan.remove(&p);
            self.streetworks.lights.remove(&p);
            self.streetworks.lights_done.remove(&p);
            self.traffic.signals.remove(&p);
            self.tech.lamps.remove(&p);
            self.tech.cells.remove(&p);
            self.tech.poles.remove(&p);
            self.tech.chargers.remove(&p);
        }
        if !lane {
            self.tech.buried.remove(&p);
            for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                let np = (x + dx, y + dy);
                if self.streetworks.lights.contains(&np) && (!self.is_paved_lane(np.0, np.1) || self.lane_degree(np.0, np.1) < 3) {
                    self.streetworks.lights.remove(&np);
                    self.streetworks.lights_done.remove(&np);
                    self.traffic.signals.remove(&np);
                }
            }
            self.prune_transit_at(x, y);
        }
        if self.map.morphed(x, y) || self.map.at(x, y).is_water() || matches!(self.map.at(x, y).kind, Kind::Rock | Kind::Scree) {
            self.tech.towers.retain(|&q| q != p);
            self.tech.farm.remove(&p);
            self.tech.turbines.retain(|&q| q != p);
            self.prune_rail_at(x, y);
        }
    }

    fn prune_transit_at(&mut self, x: i32, y: i32) {
        let map = &self.map;
        let stop_ok = |sx: i32, sy: i32, side: u8| {
            let (dx, dy) = match side {
                0 => (1, 0),
                1 => (-1, 0),
                2 => (0, 1),
                _ => (0, -1),
            };
            let (px, py) = (sx + dx, sy + dy);
            map.in_bounds(sx, sy)
                && !map.morphed(sx, sy)
                && map.at(sx, sy).kind.is_lane()
                && map.in_bounds(px, py)
                && !map.morphed(px, py)
                && !map.at(px, py).is_water()
        };
        if !self.rail.bus_lines.is_empty() {
            let mut dropped_bus = false;
            for line in &mut self.rail.bus_lines {
                let mut kept_stops = Vec::with_capacity(line.stops.len());
                let mut kept_sides = Vec::with_capacity(line.sides.len());
                for (k, &(sx, sy)) in line.stops.iter().enumerate() {
                    let side = line.sides.get(k).copied().unwrap_or(0);
                    if stop_ok(sx, sy, side) {
                        kept_stops.push((sx, sy));
                        kept_sides.push(side);
                    } else {
                        dropped_bus = true;
                    }
                }
                line.stops = kept_stops;
                line.sides = kept_sides;
            }
            let before = self.rail.bus_lines.len();
            self.rail.bus_lines.retain(|l| {
                l.stops.len() >= 2
                    && l.route
                        .iter()
                        .all(|&(rx, ry)| map.in_bounds(rx, ry) && !map.morphed(rx, ry) && map.at(rx, ry).kind.is_lane())
            });
            if self.rail.bus_lines.len() != before || dropped_bus {
                let n = self.rail.bus_lines.len();
                self.rail.movers.retain(|m| {
                    m.kind != crate::rail::MoverKind::Bus
                        || ((m.line as usize) < n
                            && m.route.iter().all(|&(rx, ry)| map.in_bounds(rx, ry) && !map.morphed(rx, ry) && map.at(rx, ry).kind.is_lane()))
                });
                self.traffic.vehicles.retain(|v| {
                    v.kind != crate::traffic::VehicleKind::Bus || {
                        let (vx, vy) = v.tile();
                        map.in_bounds(vx, vy) && !map.morphed(vx, vy) && map.at(vx, vy).kind.is_lane()
                    }
                });
            }
        }
        if !self.rail.tram_stops.is_empty() || !self.rail.tram_line.is_empty() {
            let mut kept_stops = Vec::with_capacity(self.rail.tram_stops.len());
            let mut kept_sides = Vec::with_capacity(self.rail.tram_stop_sides.len());
            for (k, &(sx, sy)) in self.rail.tram_stops.iter().enumerate() {
                let side = self.rail.tram_stop_sides.get(k).copied().unwrap_or(0);
                if stop_ok(sx, sy, side) {
                    kept_stops.push((sx, sy));
                    kept_sides.push(side);
                }
            }
            self.rail.tram_stops = kept_stops;
            self.rail.tram_stop_sides = kept_sides;
            self.rail
                .tram_line
                .retain(|&(tx, ty)| map.in_bounds(tx, ty) && !map.morphed(tx, ty) && map.at(tx, ty).kind.is_lane());
            if self.rail.tram_line.len() < 2 {
                self.rail.tram_line.clear();
                self.rail.tram_stops.clear();
                self.rail.tram_stop_sides.clear();
                self.rail
                    .movers
                    .retain(|m| m.kind != crate::rail::MoverKind::Tram);
            }
        }
        let _ = (x, y);
    }

    fn prune_rail_at(&mut self, _x: i32, _y: i32) {
        let map = &self.map;
        // B244: water is not a reason to lift track. The rail router lays
        // bridges over rivers on purpose (`tile_cost_rail` passes river water,
        // B185 locks bridge tiles), and this check deleted every bridge tile
        // from the line hours after it was laid: the line fell apart into
        // pieces (seed 5: 34 tiles, a 28-tile jump), the standing train was
        // posed off its platform and no rider could board. The ending's flood
        // or desert is `morphed`, which still clears the line (B200).
        let rail_ok = |rx: i32, ry: i32| {
            map.in_bounds(rx, ry) && !map.morphed(rx, ry) && map.at(rx, ry).kind != Kind::Rock
        };
        self.rail.line.retain(|&(rx, ry)| rail_ok(rx, ry));
        self.rail.twin.retain(|&(rx, ry)| rail_ok(rx, ry));
        self.rail.sidings.retain(|&(rx, ry)| rail_ok(rx, ry));
        self.rail.portals.retain(|p| self.rail.line.contains(&p.tile));
        self.rail
            .parked_wagons
            .retain(|(pos, _)| self.rail.sidings.contains(pos));
        self.rail
            .containers
            .retain(|&(cx, cy, _)| map.in_bounds(cx, cy) && !map.morphed(cx, cy) && !map.at(cx, cy).is_water());
        if self.rail.line.len() < 2 {
            self.rail.line.clear();
            self.rail.twin.clear();
            self.rail.sidings.clear();
            self.rail.portals.clear();
            self.rail.parked_wagons.clear();
            self.rail.electrified = false;
            self.rail.station = None;
            self.rail.station_platform = None;
            self.rail.station_build = None;
        }
        if self.rail.station.is_some_and(|(sx, sy)| map.morphed(sx, sy)) {
            self.rail.station = None;
            self.rail.station_platform = None;
            self.rail.station_build = None;
        }
        if let Some(sb) = &self.rail.station_build {
            let b = sb.building;
            if sb.platforms.iter().any(|p| map.morphed(p.0, p.1))
                || (b.y..b.y + b.h).any(|ty| (b.x..b.x + b.w).any(|tx| map.morphed(tx, ty)))
            {
                self.rail.station_build = None;
            }
        }
        if let Some(z) = self.rail.depot {
            if (z.y..z.y + z.h).any(|ty| (z.x..z.x + z.w).any(|tx| map.morphed(tx, ty))) {
                self.rail.depot = None;
            }
        }
        if let Some(sub) = &self.rail.subway {
            if sub.line.iter().any(|&(sx, sy)| map.morphed(sx, sy)) {
                self.rail.subway = None;
            }
        }
        if let Some(ap) = &self.rail.airport {
            if ap.runway.iter().any(|&(ax, ay)| map.morphed(ax, ay)) {
                self.rail.airport = None;
            }
        }
        if let Some(hb) = &self.rail.harbour {
            if hb.quay.iter().any(|&(hx, hy)| map.morphed(hx, hy)) {
                self.rail.harbour = None;
            }
        }
        if let Some(z) = self.rail.yard {
            if (z.y..z.y + z.h).any(|ty| (z.x..z.x + z.w).any(|tx| map.morphed(tx, ty))) {
                self.rail.yard = None;
            }
        }
        if let Some(z) = self.rail.marina {
            if (z.y..z.y + z.h).any(|ty| (z.x..z.x + z.w).any(|tx| map.morphed(tx, ty))) {
                self.rail.marina = None;
            }
        }
        if let Some(z) = self.rail.port {
            if (z.y..z.y + z.h).any(|ty| (z.x..z.x + z.w).any(|tx| map.morphed(tx, ty))) {
                self.rail.port = None;
                self.rail.containers.clear();
            }
        }
    }

    /// B200: drop any street furniture, traffic signal, tech fitting, bus/tram
    /// stop or catenary/track fixture whose underlying lane or ground is gone.
    /// Runs on load and whenever the ending changes the map. Returns how many
    /// orphaned entries were dropped.
    pub fn heal_furniture(&mut self) -> usize {
        let mut dropped = 0usize;
        let bad_paint: Vec<_> = self
            .streetworks
            .paint
            .iter()
            .copied()
            .filter(|&(x, y)| !self.is_paved_lane(x, y))
            .collect();
        for p in bad_paint {
            self.streetworks.paint.remove(&p);
            dropped += 1;
        }
        let bad_paint_done: Vec<_> = self
            .streetworks
            .painted_done
            .iter()
            .copied()
            .filter(|&(x, y)| !self.is_paved_lane(x, y))
            .collect();
        for p in bad_paint_done {
            self.streetworks.painted_done.remove(&p);
        }
        let bad_lamps: Vec<_> = self
            .streetworks
            .lamps
            .iter()
            .copied()
            .filter(|&(x, y)| !self.is_paved_lane(x, y))
            .collect();
        for p in bad_lamps {
            self.streetworks.lamps.remove(&p);
            dropped += 1;
        }
        let bad_lamps_done: Vec<_> = self
            .streetworks
            .lamps_done
            .iter()
            .copied()
            .filter(|&(x, y)| !self.is_paved_lane(x, y))
            .collect();
        for p in bad_lamps_done {
            self.streetworks.lamps_done.remove(&p);
        }
        let bad_signs: Vec<_> = self
            .streetworks
            .signs
            .iter()
            .filter(|&&(x, y, _)| !self.is_paved_lane(x, y))
            .map(|&(x, y, _)| (x, y))
            .collect();
        if !bad_signs.is_empty() {
            let before = self.streetworks.signs.len();
            self.streetworks
                .signs
                .retain(|&(x, y, _)| !bad_signs.contains(&(x, y)));
            dropped += before - self.streetworks.signs.len();
        }
        let bad_signs_done: Vec<_> = self
            .streetworks
            .signs_done
            .iter()
            .copied()
            .filter(|&(x, y)| !self.is_paved_lane(x, y))
            .collect();
        for p in bad_signs_done {
            self.streetworks.signs_done.remove(&p);
        }
        let bad_sign_plan: Vec<_> = self
            .streetworks
            .sign_plan
            .keys()
            .copied()
            .filter(|&(x, y)| !self.is_paved_lane(x, y))
            .collect();
        for p in bad_sign_plan {
            self.streetworks.sign_plan.remove(&p);
        }
        let bad_lights: Vec<_> = self
            .streetworks
            .lights
            .iter()
            .copied()
            .filter(|&(x, y)| !self.is_paved_lane(x, y) || self.lane_degree(x, y) < 3)
            .collect();
        for p in bad_lights {
            self.streetworks.lights.remove(&p);
            dropped += 1;
        }
        let bad_lights_done: Vec<_> = self
            .streetworks
            .lights_done
            .iter()
            .copied()
            .filter(|&(x, y)| !self.is_paved_lane(x, y) || self.lane_degree(x, y) < 3)
            .collect();
        for p in bad_lights_done {
            self.streetworks.lights_done.remove(&p);
        }
        let sig_before = self.traffic.signals.len();
        self.traffic
            .signals
            .retain(|pos, _| self.streetworks.lights.contains(pos));
        dropped += sig_before - self.traffic.signals.len();

        let tl_before = self.tech.lamps.len();
        self.tech
            .lamps
            .retain(|pos, _| self.streetworks.lamps.contains(pos));
        dropped += tl_before - self.tech.lamps.len();

        let tc_before = self.tech.cells.len();
        self.tech
            .cells
            .retain(|pos| self.streetworks.lamps.contains(pos));
        dropped += tc_before - self.tech.cells.len();

        let bad_poles: Vec<_> = self
            .tech
            .poles
            .iter()
            .copied()
            .filter(|&(x, y)| !self.is_paved_lane(x, y))
            .collect();
        for p in bad_poles {
            self.tech.poles.remove(&p);
            dropped += 1;
        }
        let bad_chargers: Vec<_> = self
            .tech
            .chargers
            .iter()
            .copied()
            .filter(|&(x, y)| !self.is_paved_lane(x, y))
            .collect();
        for p in bad_chargers {
            self.tech.chargers.remove(&p);
            dropped += 1;
        }
        let map = &self.map;
        let tb_before = self.tech.buried.len();
        self.tech
            .buried
            .retain(|&(x, y)| map.in_bounds(x, y) && !map.morphed(x, y) && map.at(x, y).kind.is_lane());
        dropped += tb_before - self.tech.buried.len();

        let ground_ok = |gx: i32, gy: i32| {
            map.in_bounds(gx, gy)
                && !map.morphed(gx, gy)
                && !map.at(gx, gy).is_water()
                && !matches!(map.at(gx, gy).kind, Kind::Rock | Kind::Scree)
        };
        let tw_before = self.tech.towers.len();
        self.tech.towers.retain(|&(gx, gy)| ground_ok(gx, gy));
        dropped += tw_before - self.tech.towers.len();
        let tf_before = self.tech.farm.len();
        self.tech.farm.retain(|&(gx, gy)| ground_ok(gx, gy));
        dropped += tf_before - self.tech.farm.len();
        let tt_before = self.tech.turbines.len();
        self.tech.turbines.retain(|&(gx, gy)| ground_ok(gx, gy));
        dropped += tt_before - self.tech.turbines.len();
        let lots = &self.lots;
        let ts_before = self.tech.solar.len();
        self.tech
            .solar
            .retain(|&(lx, ly), _| lots.iter().any(|l| l.x == lx && l.y == ly));
        dropped += ts_before - self.tech.solar.len();

        // Advance active streetworks and tech jobs past invalid tiles and drop empty ones.
        if !self.streetworks.jobs.is_empty() {
            let mut jobs = std::mem::take(&mut self.streetworks.jobs);
            for j in &mut jobs {
                while j.i < j.path.len() && !self.is_paved_lane(j.path[j.i].0, j.path[j.i].1) {
                    j.i += 1;
                }
            }
            jobs.retain(|j| j.i < j.path.len());
            self.streetworks.jobs = jobs;
        }
        if !self.tech.jobs.is_empty() {
            use crate::tech::Work;
            let mut jobs = std::mem::take(&mut self.tech.jobs);
            for j in &mut jobs {
                while j.i < j.path.len() {
                    let p = j.path[j.i];
                    let ok = match j.work {
                        Work::Lamp(_) | Work::Cell => {
                            self.streetworks.lamps.contains(&p) && self.is_paved_lane(p.0, p.1)
                        }
                        Work::Pole | Work::Charger => self.is_paved_lane(p.0, p.1),
                        Work::Bury => self.is_live_lane(p.0, p.1),
                        Work::Solar => self.lots.iter().any(|l| (l.x, l.y) == p),
                        Work::Tower | Work::Farm | Work::Turbine => {
                            self.map.in_bounds(p.0, p.1)
                                && !self.map.morphed(p.0, p.1)
                                && !self.map.at(p.0, p.1).is_water()
                                && !matches!(self.map.at(p.0, p.1).kind, Kind::Rock | Kind::Scree)
                        }
                    };
                    if ok {
                        break;
                    }
                    j.i += 1;
                }
            }
            jobs.retain(|j| j.i < j.path.len());
            self.tech.jobs = jobs;
        }

        let bus_stops_before: usize = self.rail.bus_lines.iter().map(|l| l.stops.len()).sum();
        let tram_stops_before = self.rail.tram_stops.len();
        let rail_len_before = self.rail.line.len();
        self.prune_transit_at(0, 0);
        self.prune_rail_at(0, 0);
        if self.lots.is_empty() && self.lane_tiles().is_empty() && self.time > 86400.0 {
            // A world whose lots and streets are completely gone (e.g. a morphed
            // save whose morph cursor was reset by migration) keeps no transit
            // fixtures, catenary masts or tech structures on empty land.
            dropped += self.tech.towers.len() + self.tech.farm.len() + self.tech.turbines.len();
            self.tech.towers.clear();
            self.tech.farm.clear();
            self.tech.turbines.clear();
            if !self.rail.line.is_empty()
                || self.rail.electrified
                || self.rail.station_build.is_some()
                || self.rail.depot.is_some()
                || self.rail.airport.is_some()
                || self.rail.harbour.is_some()
                || self.rail.yard.is_some()
                || self.rail.marina.is_some()
                || self.rail.port.is_some()
                || self.rail.subway.is_some()
            {
                dropped += self.rail.line.len().max(1);
            }
            self.rail.line.clear();
            self.rail.twin.clear();
            self.rail.sidings.clear();
            self.rail.portals.clear();
            self.rail.parked_wagons.clear();
            self.rail.containers.clear();
            self.rail.electrified = false;
            self.rail.station = None;
            self.rail.station_platform = None;
            self.rail.station_build = None;
            self.rail.depot = None;
            self.rail.subway = None;
            self.rail.airport = None;
            self.rail.harbour = None;
            self.rail.yard = None;
            self.rail.marina = None;
            self.rail.port = None;
            self.rail.movers.clear();
        }
        let bus_stops_after: usize = self.rail.bus_lines.iter().map(|l| l.stops.len()).sum();
        dropped += bus_stops_before.saturating_sub(bus_stops_after);
        dropped += tram_stops_before.saturating_sub(self.rail.tram_stops.len());
        dropped += rail_len_before.saturating_sub(self.rail.line.len());

        dropped
    }

    /// Advance the street works. Called every planning step: cheap when idle.
    pub fn streetworks_step(&mut self) {
        if self.ending_underway() {
            self.streetworks.jobs.clear();
            return;
        }
        let now = self.time;
        // Finish whatever is due.
        let mut due: Vec<(usize, JobKind, (i32, i32))> = Vec::new();
        for (idx, job) in self.streetworks.jobs.iter_mut().enumerate() {
            while job.i < job.path.len() && now + 1e-9 >= job.next_at {
                due.push((idx, job.kind, job.path[job.i]));
                job.i += 1;
                job.next_at += TILE_SECONDS;
            }
        }
        for (_, kind, (x, y)) in due {
            self.install(kind, x, y);
        }
        self.streetworks
            .jobs
            .retain(|j| j.i < j.path.len());
        // Start the next job when the crews are free. B61: once every street is
        // furnished the scan found nothing every planning step, for the rest of
        // the run — so it is not repeated until something changes.
        // B202: a line laid across a street after its lamps were set takes the
        // pole at the crossing down.
        if !self.rail.line.is_empty() && !(self.streetworks.lamps.is_empty() && self.streetworks.signs.is_empty()) {
            let rail: std::collections::HashSet<(i32, i32)> = self.rail.line.iter().chain(&self.rail.twin).chain(&self.rail.sidings).copied().collect();
            let map = &self.map;
            let lamps: Vec<(i32, i32)> = self.streetworks.lamps.iter().copied().filter(|&(x, y)| {
                rail.contains(&(x, y)) || !post_clear_of_rail(&rail, crate::physics::lamp_foot(map, x, y), 0.035)
            }).collect();
            for t in lamps {
                self.streetworks.lamps.remove(&t);
            }
            self.streetworks.signs.retain(|&(x, y, _)| post_clear_of_rail(&rail, map::posts::sign_foot(map, x, y), 0.03));
        }
        if self.streetworks.jobs.is_empty() && self.era() >= crate::Era::Village {
            let era = self.era();
            if self.streetworks.halted_in != Some(era) {
                match self.next_streetwork(now) {
                    Some(job) => {
                        self.streetworks.halted_in = None;
                        self.streetworks.jobs.push(job);
                    }
                    // B121: while the treasury is in deficit the paint, signs and
                    // lamps wait (not the traffic lights, which are safety); do not
                    // call the streets finished.
                    None if self.defers_services() => {}
                    None => self.streetworks.halted_in = Some(era),
                }
            }
        }
    }

    /// Install one feature tile.
    fn install(&mut self, kind: JobKind, x: i32, y: i32) {
        if !self.is_paved_lane(x, y) {
            return;
        }
        if kind == JobKind::Lights && (self.lane_degree(x, y) < 3 || !self.light_junction(x, y)) {
            return;
        }
        // B48a/D65: the first street works of each kind are an event, told once.
        // The bits follow the `refresh_firsts` order: paint, signs, lamps, lights.
        let bit = 1u8 << match kind {
            JobKind::Paint => 0,
            JobKind::Signs => 1,
            JobKind::Lamps => 2,
            JobKind::Lights => 3,
        };
        if self.firsts.sw_done & bit == 0 {
            self.firsts.sw_done |= bit;
            self.push_story_t(crate::chronicle::Topic::Works, 0, match kind {
                JobKind::Paint => {
                    "the first centre lines are painted down the main street"
                }
                JobKind::Signs => "the street-name signs go up: no more lost deliveries",
                JobKind::Lamps => "the first street lights are set: the town keeps longer hours",
                JobKind::Lights => "the first traffic lights come on at the main junction",
            });
        }
        match kind {
            JobKind::Paint => {
                self.streetworks.paint.insert((x, y));
                self.streetworks.painted_done.insert((x, y));
            }
            JobKind::Lamps => {
                // B202: no pole on a level crossing (the trains run through
                // the kerb band of the street they cross).
                if !self.rail.line.contains(&(x, y)) {
                    self.streetworks.lamps.insert((x, y));
                }
                self.streetworks.lamps_done.insert((x, y));
            }
            JobKind::Signs => {
                let k = self.streetworks.sign_plan.remove(&(x, y)).unwrap_or(0);
                if !self.streetworks.signs.iter().any(|&(sx, sy, _)| (sx, sy) == (x, y)) {
                    self.streetworks.signs.push((x, y, k));
                }
                self.streetworks.signs_done.insert((x, y));
            }
            JobKind::Lights => {
                self.streetworks.lights.insert((x, y));
                self.streetworks.lights_done.insert((x, y));
            }
        }
        self.remark_around(x, y);
    }

    /// Pick the next job, in the order the brief asks for: paint, signs, lights,
    /// traffic signals.
    fn next_streetwork(&mut self, now: f64) -> Option<Job> {
        let paved: Vec<(i32, i32)> = self
            .lane_tiles()
            .into_iter()
            .filter(|&(x, y)| self.road_class(x, y).is_paved())
            .collect();
        if paved.is_empty() {
            return None;
        }
        // B121: in deficit only the traffic lights are still put up.
        let lean = self.defers_services();
        // 1. Paint the centre line of every paved street.
        if let Some(path) = self.street_run(&paved, &self.streetworks.painted_done).filter(|_| !lean) {
            return Some(Job {
                kind: JobKind::Paint,
                path,
                i: 0,
                next_at: now + TILE_SECONDS,
            });
        }
        // 2. Signs at the junctions (a blade) and on the minor approaches (stop).
        let plan = self.sign_placements(&paved);
        // The town changes: drop any sign its junction no longer warrants.
        self.streetworks
            .signs
            .retain(|&(x, y, k)| plan.get(&(x, y)) == Some(&k));
        self.streetworks.signs_done = self.streetworks.signs.iter().map(|&(x, y, _)| (x, y)).collect();
        let signs_done = self.streetworks.signs_done.clone();
        let mut sign_spots: Vec<(i32, i32)> = Vec::new();
        for (&(x, y), &k) in &plan {
            if !signs_done.contains(&(x, y)) {
                sign_spots.push((x, y));
                self.streetworks.sign_plan.insert((x, y), k);
            }
        }
        if !sign_spots.is_empty() && !lean {
            return Some(Job {
                kind: JobKind::Signs,
                path: sign_spots,
                i: 0,
                next_at: now + TILE_SECONDS,
            });
        }
        // 3. Street lights along the streets.
        if let Some(path) = self.lamp_run(&paved, &self.streetworks.lamps_done).filter(|_| !lean) {
            return Some(Job {
                kind: JobKind::Lamps,
                path,
                i: 0,
                next_at: now + TILE_SECONDS,
            });
        }
        // 4. Traffic lights at the big junctions, once the town is up.
        if self.era() >= crate::Era::Town {
            let done = self.streetworks.lights_done.clone();
            let mut spots: Vec<(i32, i32)> = Vec::new();
            let centres = self.junction_centres(&paved);
            for &(x, y) in &paved {
                if done.contains(&(x, y)) || self.lane_degree(x, y) < 3 {
                    continue;
                }
                if !self.light_junction(x, y) {
                    continue;
                }
                if !centres.contains(&(x, y)) {
                    continue;
                }
                spots.push((x, y));
            }
            if !spots.is_empty() {
                return Some(Job {
                    kind: JobKind::Lights,
                    path: spots,
                    i: 0,
                    next_at: now + TILE_SECONDS,
                });
            }
        }
        None
    }

    /// One representative tile per junction: every true crossroads, and for a
    /// T the single tile that owns it (B41b, B55).
    fn junction_centres(&self, paved: &[(i32, i32)]) -> Vec<(i32, i32)> {
        let mut spots: Vec<(i32, i32)> = Vec::new();
        for &(x, y) in paved {
            let deg = self.lane_degree(x, y);
            if deg < 3 {
                continue;
            }
            let crowded = (x - 1..=x + 1).any(|nx| {
                (y - 1..=y + 1).any(|ny| {
                    (nx, ny) != (x, y) && self.lane_degree(nx, ny) >= deg.max(3)
                })
            });
            if deg < 4 && crowded {
                continue;
            }
            if spots
                .iter()
                .any(|&(sx, sy)| (sx - x).abs() <= 1 && (sy - y).abs() <= 1)
            {
                continue;
            }
            spots.push((x, y));
        }
        spots
    }

    /// Would a traffic light stand at this junction (a big one: an avenue meets it)?
    fn light_junction(&self, x: i32, y: i32) -> bool {
        self.road_class(x, y) == RoadClass::Avenue || self.adjacent_class(x, y, RoadClass::Avenue)
    }

    /// B55: where signs belong. One street-name blade per junction of paved
    /// streets, and a stop sign on each minor approach into a busier street,
    /// except where a traffic light will stand. Tracks and lanes get none.
    pub fn sign_placements(
        &self,
        paved: &[(i32, i32)],
    ) -> std::collections::BTreeMap<(i32, i32), u8> {
        let rank = |c: RoadClass| match c {
            RoadClass::Local => 1,
            RoadClass::Collector => 2,
            RoadClass::Avenue => 3,
            _ => 0,
        };
        let mut out = std::collections::BTreeMap::new();
        for (x, y) in self.junction_centres(paved) {
            let arms: Vec<(i32, i32)> = [(1, 0), (-1, 0), (0, 1), (0, -1)]
                .iter()
                .map(|&(dx, dy)| (x + dx, y + dy))
                .filter(|&(ax, ay)| self.map.at(ax, ay).kind.is_lane())
                .collect();
            // Only where every street meeting here is a named, paved one.
            if arms.iter().any(|&(ax, ay)| !self.road_class(ax, ay).is_paved()) {
                continue;
            }
            out.insert((x, y), 0);
            if self.light_junction(x, y) {
                continue;
            }
            let top = arms
                .iter()
                .map(|&(ax, ay)| rank(self.road_class(ax, ay)))
                .max()
                .unwrap_or(0)
                .max(rank(self.road_class(x, y)));
            for &(ax, ay) in &arms {
                if rank(self.road_class(ax, ay)) < top {
                    out.insert((ax, ay), 1);
                }
            }
        }
        out
    }

    /// Thin a legacy sign list (older saves put a sign on every junction tile)
    /// down to what `sign_placements` would have built.
    pub fn thin_signs(&mut self) {
        let paved: Vec<(i32, i32)> = self
            .lane_tiles()
            .into_iter()
            .filter(|&(x, y)| self.road_class(x, y).is_paved())
            .collect();
        let plan = self.sign_placements(&paved);
        self.streetworks
            .signs
            .retain(|&(x, y, k)| plan.get(&(x, y)) == Some(&k));
        self.streetworks.signs.sort();
        self.streetworks.signs.dedup();
        self.streetworks.signs_done = self.streetworks.signs.iter().map(|&(x, y, _)| (x, y)).collect();
    }

    pub(crate) fn adjacent_class(&self, x: i32, y: i32, want: RoadClass) -> bool {
        for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1), (2, 0), (-2, 0), (0, 2), (0, -2)] {
            if self.road_class(x + dx, y + dy) == want {
                return true;
            }
        }
        false
    }

    /// A contiguous run of paved tiles that still needs a centre line, longest
    /// first (so the main street is painted before the cul-de-sacs).
    fn street_run(
        &self,
        paved: &[(i32, i32)],
        done: &BTreeSet<(i32, i32)>,
    ) -> Option<Vec<(i32, i32)>> {
        let need: BTreeSet<(i32, i32)> = paved
            .iter()
            .copied()
            .filter(|p| !done.contains(p))
            .collect();
        let mut best: Vec<(i32, i32)> = Vec::new();
        for &start in need.iter() {
            // Walk one way then the other along the tile's axis.
            let along_x = need.contains(&(start.0 - 1, start.1))
                || need.contains(&(start.0 + 1, start.1));
            let (dx, dy) = if along_x { (1, 0) } else { (0, 1) };
            let mut run = vec![start];
            for sgn in [1, -1] {
                let mut k = 1;
                while need.contains(&(start.0 + dx * k * sgn, start.1 + dy * k * sgn)) {
                    run.push((start.0 + dx * k * sgn, start.1 + dy * k * sgn));
                    k += 1;
                }
            }
            if run.len() > best.len() {
                best = run;
            }
        }
        if best.len() >= 3 {
            Some(best)
        } else {
            None
        }
    }

    /// Every fifth paved tile along a street, for a lamp post.
    fn lamp_run(
        &self,
        paved: &[(i32, i32)],
        done: &BTreeSet<(i32, i32)>,
    ) -> Option<Vec<(i32, i32)>> {
        let need: BTreeSet<(i32, i32)> = paved
            .iter()
            .copied()
            .filter(|p| !done.contains(p))
            .collect();
        let mut spots: Vec<(i32, i32)> = Vec::new();
        for &start in need.iter() {
            let along_x = need.contains(&(start.0 - 1, start.1))
                || need.contains(&(start.0 + 1, start.1));
            let (dx, dy) = if along_x { (1, 0) } else { (0, 1) };
            // Only count from the start of the run, so the spacing is regular.
            if need.contains(&(start.0 - dx, start.1 - dy)) {
                continue;
            }
            let mut k = 0;
            while need.contains(&(start.0 + dx * k, start.1 + dy * k)) {
                if k as usize % LAMP_EVERY == 2 {
                    spots.push((start.0 + dx * k, start.1 + dy * k));
                }
                k += 1;
            }
        }
        if spots.is_empty() {
            None
        } else {
            Some(spots)
        }
    }

    /// A snapshot for the renderer.
    pub fn streetworks(&self) -> &Streetworks {
        &self.streetworks
    }

    /// How much of the paved network is painted (the handback's progress line).
    pub fn paint_progress(&self) -> f32 {
        let paved: Vec<(i32, i32)> = self
            .lane_tiles()
            .into_iter()
            .filter(|&(x, y)| self.road_class(x, y).is_paved())
            .collect();
        if paved.is_empty() {
            return 1.0;
        }
        let painted = paved
            .iter()
            .filter(|p| self.streetworks.paint.contains(p))
            .count();
        painted as f32 / paved.len() as f32
    }
}

/// A tile's paint kind, for the renderer: 0 = none, 1 = dashes, 2 = double line.
pub fn paint_style(s: &Sim, x: i32, y: i32) -> u8 {
    if !s.streetworks.paint.contains(&(x, y)) {
        return 0;
    }
    match s.road_class(x, y) {
        RoadClass::Avenue => 2,
        RoadClass::Collector => 1,
        _ => 0,
    }
}

/// Is this a paved tile with a kerb (a sidewalk or open ground) on one side?
pub fn has_kerb(map: &map::TileMap, x: i32, y: i32) -> bool {
    [(1, 0), (-1, 0), (0, 1), (0, -1)]
        .iter()
        .any(|(dx, dy)| {
            let t = map.at(x + dx, y + dy);
            !t.kind.is_lane() && !t.is_water() && matches!(t.kind, Kind::Grass | Kind::Meadow | Kind::Sidewalk | Kind::Paved | Kind::Road)
        })
}

/// B202/D182: does a street post standing at `foot` (radius `r`) keep clear of
/// a train running on the railway (`rail`: the line, its twin and sidings)? A
/// train's body fills its tile along the track and 0.3 of a tile either side of
/// the rails across it.
pub(crate) fn post_clear_of_rail(rail: &std::collections::HashSet<(i32, i32)>, foot: (f32, f32), r: f32) -> bool {
    let (tx, ty) = (foot.0.floor() as i32, foot.1.floor() as i32);
    for y in ty - 1..=ty + 1 {
        for x in tx - 1..=tx + 1 {
            if !rail.contains(&(x, y)) {
                continue;
            }
            let along_x = rail.contains(&(x - 1, y)) || rail.contains(&(x + 1, y));
            let along_y = rail.contains(&(x, y - 1)) || rail.contains(&(x, y + 1));
            let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
            let (dx, dy) = ((foot.0 - cx).abs(), (foot.1 - cy).abs());
            let hit_x = dx < 0.6 + r && dy < 0.3 + r;
            let hit_y = dx < 0.3 + r && dy < 0.6 + r;
            if (along_x && hit_x) || (along_y && hit_y) || (!along_x && !along_y && (hit_x || hit_y)) {
                return false;
            }
        }
    }
    true
}
