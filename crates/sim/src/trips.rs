//! Per-trip pavement routes and the day plans that use them (B120/D118).
//!
//! A commute used to be one of 32 shared corridors, picked by id. Now every
//! trip has its own route on the street graph: the A* between its two ends,
//! **cached per (from-door, to-door)** so neighbours behind one door who work
//! behind another share one search. (B281: it was per [`BLOCK`] of six tiles,
//! and everybody but the first asker set out from, and arrived at, a
//! stranger's door. Doors are few: 453 in a city of 6000, 4200 routes.) All of this is
//! derived from the roster and the map on the hourly sync and is never saved.

use std::collections::{BTreeMap, BTreeSet};

use crate::dayplan::{self, DayPlan, Mode, Place, Trip, CAR_TILES_PER_HOUR, NO_ROUTE, REVERSED, WALK_TILES_PER_HOUR};
use crate::people::{commute_path, AgeGroup, JobKind, People, Person, Venue, World};
use crate::sidewalks::SideRoute;
use crate::LotKind;

/// Side of a route block, in tiles (1: a door of its own).
pub const BLOCK: i32 = 1;
/// Pavement variants of one block pair (B120b): residents of the same two
/// blocks spread over this many routes instead of walking in one file.
pub const VARIANTS: u8 = 3;
/// Shorter walks than this share a single route.
pub const SPREAD_MIN: f32 = 8.0;
/// Searches tried for a route that has a pavement version.
pub const SIDE_TRIES: u32 = 5;

/// Which of a pair's routes a resident takes.
pub fn variant_of(seed: u64, id: u32) -> u8 {
    (dayplan::roll(seed, id, 0, 0x5E) * VARIANTS as f32) as u8 % VARIANTS
}
/// New routes worked out per sync (a first sync of a big city is allowed more).
pub const NEW_PER_SYNC: usize = 600;
pub const FIRST_SYNC: usize = 6000;
/// Cached routes re-worked per sync, round-robin, so the cache follows the
/// streets and buildings as the city grows.
pub const REFRESH_PER_SYNC: usize = 12;

/// B281: the time (hours) a trip from a venue has for the walk from the spot
/// the visitor had to the way out.
pub const LEAVE_PARK: f32 = 0.01;

/// B281: a trip that sets off within this much of now (hours, 36 s) counts as
/// begun when the plans are settled: the drawn clock runs a planning step ahead.
const SETTLE: f32 = 0.01;

pub fn block_key(t: (i32, i32)) -> u32 {
    (((t.0.div_euclid(BLOCK) as u32) & 0xFFFF) << 16) | ((t.1.div_euclid(BLOCK) as u32) & 0xFFFF)
}

/// One cached route, from the lower block key's door to the higher's.
#[derive(Clone, Debug, Default)]
pub struct RouteEntry {
    pub from: (i32, i32),
    pub to: (i32, i32),
    pub path: Vec<(i32, i32)>,
    pub side: Option<SideRoute>,
    pub len: f32,
    /// Which of the pair's variant routes this is.
    pub var: u8,
    /// B202: the town has built over this route and no way round was found:
    /// nobody walks it (it reads as no route) until a refresh finds one.
    pub dead: bool,
}

#[derive(Clone, Debug, Default)]
pub struct RouteCache {
    pub entries: Vec<RouteEntry>,
    pub index: BTreeMap<(u32, u32, u8), u32>,
    /// Pairs that would not route (memoised until the lane count changes).
    failed: BTreeSet<(u32, u32, u8)>,
    /// B281: routes that were replaced while somebody walked them; the slot is
    /// used again once nobody's plan names it.
    retired: Vec<u32>,
    lanes: usize,
    cursor: usize,
    /// How many searches have run in all (diagnostics).
    pub searches: u64,
}

impl RouteCache {
    /// A slot for a new route: one nobody names any more, or a fresh one.
    fn slot(&mut self, in_use: &BTreeSet<u32>, e: RouteEntry) -> u32 {
        if let Some(k) = self.retired.iter().position(|i| !in_use.contains(i)) {
            let i = self.retired.swap_remove(k);
            self.entries[i as usize] = e;
            return i;
        }
        self.entries.push(e);
        self.entries.len() as u32 - 1
    }
}

impl RouteCache {
    /// The route between two door tiles: its index (with [`REVERSED`] when it
    /// is walked from its far end).
    pub fn find(&self, from: (i32, i32), to: (i32, i32)) -> u32 {
        self.find_variant(from, to, 0)
    }

    /// The route of `variant` between two door tiles, else the first one.
    pub fn find_variant(&self, from: (i32, i32), to: (i32, i32), variant: u8) -> u32 {
        let (a, b) = (block_key(from), block_key(to));
        let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
        for v in [variant, 0] {
            if let Some(&i) = self.index.get(&(lo, hi, v)) {
                return if a <= b { i } else { i | REVERSED };
            }
        }
        NO_ROUTE
    }

    pub fn get(&self, r: u32) -> Option<&RouteEntry> {
        if r == NO_ROUTE {
            return None;
        }
        self.entries.get((r & !REVERSED) as usize).filter(|e| !e.dead)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// B202: how many cached routes are built over and not walked.
    pub fn dead(&self) -> usize {
        self.entries.iter().filter(|e| e.dead).count()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Bytes held (for the memory report).
    pub fn bytes(&self) -> usize {
        self.entries
            .iter()
            .map(|e| {
                e.path.capacity() * 8
                    + e.side.as_ref().map_or(0, |s| s.tiles.capacity() * 8 + s.off.capacity() * 8)
                    + std::mem::size_of::<RouteEntry>()
            })
            .sum::<usize>()
            + self.index.len() * 24
    }
}

fn tile_of(v: &Venue) -> (i32, i32) {
    (v.x as i32, v.y as i32)
}

fn manhattan(a: (i32, i32), b: (i32, i32)) -> f32 {
    ((a.0 - b.0).abs() + (a.1 - b.1).abs()) as f32
}

/// B252 stage B: how many residents a park's tile of ground serves before it
/// counts as crowded (a 28 m neighbourhood park: 128).
const PARK_ROOM_PER_TILE: f32 = 2.0;
/// A park this many times over its room takes no more of a block's leisure.
/// About a quarter of a park's share is there at once at the Saturday peak,
/// so a 28 m park peaks at about 40 people (20 m² each).
const PARK_FULL: f32 = 1.25;
/// A leisure slot spent at a door instead of a full park.
const PARK_SLOT_DOOR: u8 = u8::MAX;
/// How much further (tiles) a park seems for each time over its room.
const PARK_CROWD_TILES: f32 = 40.0;

/// B252 stage B: how far a home is from a venue for choosing its nearest. A
/// neighbourhood or central park is measured to its edge (a 26-tile central
/// park's middle is 13 tiles in from the street it fronts); a pocket park,
/// plaza or door to its middle, as before.
fn venue_reach(h: (i32, i32), v: &Venue) -> f32 {
    let half = v.span / 0.84;
    if !v.park || half < 3.5 {
        return manhattan(h, tile_of(v));
    }
    let dx = ((h.0 as f32 + 0.5 - v.x).abs() - half).max(0.0);
    let dy = ((h.1 as f32 + 0.5 - v.y).abs() - half).max(0.0);
    // People walk further for a big park than for a small green: a central
    // park draws from a wider ring than the neighbourhood parks round it.
    (dx + dy - (half - 3.5) * 0.8).max(0.0)
}

impl People {
    /// Work out the routes the residents' trips need: every home block to its
    /// workplaces and schools, and to its three nearest venues. Bounded per
    /// call; what is left over is done by the next sync.
    pub(crate) fn plan_trip_routes(&mut self, w: &World, venues: &[Venue]) {
        // The venue table: the three nearest to each home or work block.
        self.near3.clear();
        let mut wanted: BTreeMap<(u32, u32, u8), ((i32, i32), (i32, i32))> = BTreeMap::new();
        let mut home_rep: BTreeMap<u32, (i32, i32)> = BTreeMap::new();
        let seed = w.seed;
        for (id, p) in self.list.iter().enumerate() {
            if !p.alive() {
                continue;
            }
            let Some(h) = p.home else { continue };
            home_rep.entry(block_key(h)).or_insert(h);
            if let Some(j) = p.job {
                home_rep.entry(block_key(j)).or_insert(j);
                let (a, b) = (block_key(h), block_key(j));
                if a != b || h != j {
                    // Far pairs spread over a few routes; near ones share one.
                    let v = if manhattan(h, j) >= SPREAD_MIN { variant_of(seed, self.walk_key(id as u32)) } else { 0 };
                    let (k, f, t) = if a <= b { ((a, b, v), h, j) } else { ((b, a, v), j, h) };
                    wanted.entry(k).or_insert((f, t));
                }
                // A driver walks from the bay to the door.
                if let Some(Some(park)) = self.car_park.get(id) {
                    let (a, b) = (block_key(*park), block_key(j));
                    if a != b {
                        let (k, f, t) = if a <= b { ((a, b, 0u8), *park, j) } else { ((b, a, 0u8), j, *park) };
                        wanted.entry(k).or_insert((f, t));
                    }
                }
            }
        }
        // B252 stage C: the friends' visits of the day's plans, door to door
        // (the hosts are settled with the plans, which never read this cache,
        // so a new pair is walkable from the next sync).
        for (&host, visitors) in self.guests.iter() {
            let Some(hh) = self.list.get(host as usize).and_then(|p| p.home) else { continue };
            for &g in visitors {
                let Some(gh) = self.list.get(g as usize).and_then(|p| p.home) else { continue };
                if gh == hh {
                    continue;
                }
                let (a, b) = (block_key(gh), block_key(hh));
                home_rep.entry(a).or_insert(gh);
                let (k, f, t) = if a <= b { ((a, b, 0u8), gh, hh) } else { ((b, a, 0u8), hh, gh) };
                wanted.entry(k).or_insert((f, t));
            }
        }
        // B252 stage B: a park has room for so many. The residents each park
        // would have by distance alone are counted first; a park over its room
        // is then that much further for everyone, so a downtown green of 28 m
        // does not take a hundred people while the next park is empty.
        let mut pop: BTreeMap<u32, f32> = BTreeMap::new();
        for p in self.list.iter().filter(|p| p.alive()) {
            if let Some(h) = p.home {
                *pop.entry(block_key(h)).or_default() += 1.0;
            }
        }
        let room = |i: usize| -> f32 {
            let side = venues[i].span / 0.42;
            side * side * PARK_ROOM_PER_TILE
        };
        let crowd_of = |load: &[f32], i: usize| -> f32 {
            if !venues[i].park {
                return 0.0;
            }
            PARK_CROWD_TILES * (load[i] / room(i) - 1.0).max(0.0)
        };
        // Each home block's three parks, filled greedily: the blocks nearest a
        // park first, each seeing the load the blocks before it put on the
        // parks, so a crowded green sends the later blocks to the next one
        // without the whole neighbourhood leaving it.
        let park_ix: Vec<usize> = venues.iter().enumerate().filter(|(_, v)| v.park).map(|(i, _)| i).collect();
        let mut load = vec![0.0f32; venues.len()];
        let mut by_near: Vec<(u32, u32)> = home_rep
            .iter()
            .filter(|(bk, _)| pop.contains_key(bk))
            .map(|(&bk, &h)| {
                let d = park_ix.iter().map(|&i| (venue_reach(h, &venues[i]) * 4.0) as u32).min().unwrap_or(0);
                (d, bk)
            })
            .collect();
        by_near.sort_unstable();
        let mut park3: BTreeMap<u32, [u8; 3]> = BTreeMap::new();
        for &(_, bk) in &by_near {
            if park_ix.is_empty() {
                break;
            }
            let h = home_rep[&bk];
            let n = pop[&bk];
            let mut near: Vec<(u32, usize)> =
                park_ix.iter().map(|&i| (((venue_reach(h, &venues[i]) + crowd_of(&load, i)) * 4.0) as u32, i)).collect();
            near.sort_unstable();
            // A slot whose best park is already full ([`PARK_FULL`]) is spent at
            // a cafe or a shop instead: a downtown with little green does not
            // pack it.
            let mut three = [PARK_SLOT_DOOR; 3];
            let mut used = 0usize;
            for j in 0..3 {
                let Some(&(_, i)) = near.get(used.min(near.len() - 1)) else { break };
                if load[i] >= PARK_FULL * room(i) {
                    continue;
                }
                load[i] += n / 3.0;
                three[j] = i as u8;
                used += 1;
            }
            park3.insert(bk, three);
        }
        let crowd = |i: usize| crowd_of(&load, i);
        if std::env::var("B252_PARK_DEBUG").is_ok() {
            for (i, v) in venues.iter().enumerate().filter(|(_, v)| v.park && v.span > 2.9) {
                let side = v.span / 0.42;
                let _ = side;
                eprintln!("B252 park load ({:.1},{:.1}): {:.0} residents, room {:.0}, crowd +{:.1} tiles", v.x, v.y, load[i], room(i), crowd(i));
            }
            let over = venues.iter().enumerate().filter(|(i, v)| v.park && crowd(*i) > 0.0).count();
            eprintln!("B252 parks over their room: {over} of {}", venues.iter().filter(|v| v.park).count());
        }
        for (&bk, &h) in &home_rep {
            if venues.is_empty() {
                break;
            }
            let mut order: Vec<(u32, usize)> = venues
                .iter()
                .enumerate()
                .map(|(i, v)| (((venue_reach(h, v) + crowd(i)) * 4.0) as u32, i))
                .collect();
            order.sort_unstable();
            let pick = |k: usize| order[k.min(order.len() - 1)].1 as u8;
            // B252: and the three nearest doors (shops, cafes, counters), for
            // the shopping and the coffee; any venue when the town has no door.
            let doors: Vec<u8> = order.iter().filter(|&&(_, i)| !venues[i].park).map(|&(_, i)| i as u8).collect();
            let dpick = |k: usize| if doors.is_empty() { pick(k) } else { doors[k.min(doors.len() - 1)] };
            // And the leisure places (k 0..3) are the three nearest parks and
            // plazas, so every park has its neighbourhood (any venue when the
            // town has no park yet).
            let parks: Vec<u8> = order.iter().filter(|&&(_, i)| venues[i].park).map(|&(_, i)| i as u8).collect();
            let ppick = |k: usize| match park3.get(&bk) {
                Some(t) if t[k] == PARK_SLOT_DOOR => dpick(k),
                Some(t) => t[k],
                None if parks.is_empty() => pick(k),
                None => parks[k.min(parks.len() - 1)],
            };
            let six = [ppick(0), ppick(1), ppick(2), dpick(0), dpick(1), dpick(2)];
            self.near3.insert(bk, six);
            for &vi in six.iter() {
                let v = tile_of(&venues[vi as usize]);
                let (a, b) = (bk, block_key(v));
                let (key, f, t) = if a <= b { ((a, b, 0u8), h, v) } else { ((b, a, 0u8), v, h) };
                wanted.entry(key).or_insert((f, t));
            }
        }
        let lanes = w.map.tiles.iter().filter(|t| t.kind.is_lane()).count();
        if lanes != self.routes.lanes {
            self.routes.failed.clear();
            self.routes.lanes = lanes;
        }
        let first = self.routes.entries.is_empty();
        if std::env::var("B252_ROUTE_DEBUG").is_ok() {
            let missing = wanted.iter().filter(|(k, (f, t))| !self.routes.index.contains_key(k) && !self.routes.failed.contains(k) && f != t).count();
            let sideless = self.routes.entries.iter().filter(|e| e.side.is_none()).count();
            eprintln!("B252 routes: {} wanted, {missing} not searched yet, {} failed, {} cached ({sideless} with no pavement side)", wanted.len(), self.routes.failed.len(), self.routes.entries.len());
            for v in venues.iter().filter(|v| v.park && v.span > 2.9) {
                let vt = tile_of(v);
                let (mut ok, mut no_side, mut failed) = (0, 0, 0);
                for (k, (f, t)) in &wanted {
                    if *f != vt && *t != vt {
                        continue;
                    }
                    if self.routes.failed.contains(k) {
                        failed += 1;
                    } else if let Some(&i) = self.routes.index.get(k) {
                        if self.routes.entries[i as usize].side.is_some() { ok += 1 } else { no_side += 1 }
                    }
                }
                eprintln!("B252 routes to the park at {vt:?}: {ok} on the pavement, {no_side} with no pavement side, {failed} failed");
            }
        }
        let mut budget = if first { FIRST_SYNC } else { NEW_PER_SYNC };
        let mut todo: Vec<((u32, u32, u8), (i32, i32), (i32, i32))> = Vec::new();
        for (k, (f, t)) in &wanted {
            if self.routes.index.contains_key(k) || self.routes.failed.contains(k) || f == t {
                continue;
            }
            todo.push((*k, *f, *t));
            if todo.len() >= budget {
                break;
            }
        }
        // Round-robin refresh of what is cached already.
        let mut refresh: Vec<usize> = Vec::new();
        if !self.routes.entries.is_empty() {
            for _ in 0..REFRESH_PER_SYNC.min(self.routes.entries.len()) {
                refresh.push(self.routes.cursor % self.routes.entries.len());
                self.routes.cursor += 1;
            }
        }
        // B202/D182: a route the town has since built over (a block grew
        // across the pavement it took, a door turned) is searched again now:
        // nobody walks a cached line through new walls.
        let mut built = vec![false; (w.map.w * w.map.h) as usize];
        for l in w.lots.iter().filter(|l| crate::physics::builds_on_plot(l.kind)) {
            for ty in l.y.max(0)..(l.y + l.h).min(w.map.h) {
                for tx in l.x.max(0)..(l.x + l.w).min(w.map.w) {
                    if !w.map.at(tx, ty).kind.is_lane() {
                        built[(ty * w.map.w + tx) as usize] = true;
                    }
                }
            }
        }
        // B281: the routes the plans name, so whoever is on one finishes it as
        // it is (a route replaced under a walker threw them to the new line).
        let in_use: BTreeSet<u32> = self
            .plans
            .iter()
            .chain(&self.yplans)
            .flat_map(|p| p.as_slice().iter())
            .filter(|t| t.route != NO_ROUTE)
            .map(|t| t.route & !REVERSED)
            .collect();
        refresh.retain(|i| !self.routes.retired.contains(&(*i as u32)));
        let under = |t: &(i32, i32)| w.map.in_bounds(t.0, t.1) && built[(t.1 * w.map.w + t.0) as usize];
        for (i, e) in self.routes.entries.iter().enumerate() {
            if !e.dead && e.path.iter().any(under) && !refresh.contains(&i) && !self.routes.retired.contains(&(i as u32)) {
                refresh.push(i);
            }
        }
        if todo.is_empty() && refresh.is_empty() {
            return;
        }
        // Buildings are walls for a pedestrian; the lane network is what a
        // route snaps onto (the same inputs `plan_corridors` uses).
        let mut blocked = BTreeSet::new();
        for l in w.lots.iter() {
            for ty in l.y..l.y + l.h {
                for tx in l.x..l.x + l.w {
                    blocked.insert((tx, ty));
                }
            }
        }
        let lane_tiles: Vec<(i32, i32)> = if lanes >= 4 {
            (0..w.map.h)
                .flat_map(|y| (0..w.map.w).map(move |x| (x, y)))
                .filter(|&(x, y)| w.map.at(x, y).kind.is_lane())
                .collect()
        } else {
            Vec::new()
        };
        let mut build = |from: (i32, i32), to: (i32, i32), seed: u64| -> Option<RouteEntry> {
            // A route a walker can take on the pavement: the search is tried
            // again with another seed when its first answer needs a crossing
            // where there is none (B98's rule), and the last answer is kept
            // when none of them is clean.
            let mut best: Option<RouteEntry> = None;
            for attempt in 0..SIDE_TRIES {
                let Some(mut path) = commute_path(w, &blocked, &lane_tiles, from, to, seed ^ (attempt as u64).wrapping_mul(0x9E37_79B9)) else {
                    break;
                };
                crate::people::trim_park_ends(w, &mut path);
                if path.len() < 2 {
                    break;
                }
                // B179: every step a tile long, once the pavement side is chosen.
                let side = crate::sidewalks::side_route_trip(w.map, &path).map(|r| r.densified());
                let path = crate::people::densify(&path);
                let len = (path.len() - 1) as f32;
                let clean = side.is_some();
                best = Some(RouteEntry { from, to, path, side, len, var: 0, dead: false });
                if clean {
                    break;
                }
            }
            best
        };
        for (k, f, t) in todo.drain(..) {
            self.routes.searches += 1;
            match build(f, t, w.seed ^ 0x7121 ^ ((k.0 as u64) << 32 | k.1 as u64) ^ ((k.2 as u64) << 56)) {
                Some(mut e) => {
                    e.var = k.2;
                    e.dead = e.path.iter().any(&under);
                    if e.dead {
                        revive_route(&mut e, w, &blocked, &under, w.seed ^ 0x7012);
                    }
                    let i = self.routes.slot(&in_use, e);
                    self.routes.index.insert(k, i);
                }
                None => {
                    self.routes.failed.insert(k);
                }
            }
            budget = budget.saturating_sub(1);
        }
        for i in refresh {
            let (f, t) = (self.routes.entries[i].from, self.routes.entries[i].to);
            self.routes.searches += 1;
            let k = (block_key(f).min(block_key(t)), block_key(f).max(block_key(t)));
            let var = self.routes.entries[i].var;
            if let Some(mut e) = build(f, t, w.seed ^ 0x7121 ^ ((k.0 as u64) << 32 | k.1 as u64) ^ ((var as u64) << 56)) {
                e.var = var;
                let old = &self.routes.entries[i];
                let same = !old.dead && old.path == e.path && old.side.as_ref().map(|s| &s.off) == e.side.as_ref().map(|s| &s.off);
                if same {
                    continue;
                }
                if in_use.contains(&(i as u32)) && !old.dead {
                    e.dead = e.path.iter().any(&under);
                    if e.dead {
                        revive_route(&mut e, w, &blocked, &under, w.seed ^ (i as u64).wrapping_mul(0x2545_F491));
                    }
                    let n = self.routes.slot(&in_use, e);
                    self.routes.index.insert((k.0, k.1, var), n);
                    self.routes.retired.push(i as u32);
                    continue;
                }
                self.routes.entries[i] = e;
            }
            // B202: a route that still runs under a building (no open way
            // round the new walls) is not walked: its trips stay indoors
            // until a refresh finds a way again. Before it is given up, an
            // open-ground walk round the walls is tried: the pavement is
            // built over, the resident is not.
            let e = &mut self.routes.entries[i];
            e.dead = e.path.iter().any(&under);
            if e.dead {
                revive_route(e, w, &blocked, &under, w.seed ^ (i as u64).wrapping_mul(0x2545_F491));
            }
        }
    }

    /// The venue (index into the venue list) that place `Venue(k)` is for a
    /// resident at `home`.
    pub(crate) fn venue_index(&self, home: (i32, i32), k: u8, id: usize, n_venues: usize) -> usize {
        if n_venues == 0 {
            return 0;
        }
        if k == dayplan::MARKET {
            if let Some(m) = self.market_vi {
                return (m as usize).min(n_venues - 1);
            }
        }
        match self.near3.get(&block_key(home)) {
            Some(t) => (t[k as usize % 6] as usize).min(n_venues - 1),
            None => (id * 7 + k as usize) % n_venues,
        }
    }

    /// Make today's and yesterday's plans for everybody and fill in each
    /// trip's route and duration. Cheap enough to run on every hourly sync
    /// (it re-reads the jobs) and when the day turns.
    ///
    /// B281: with `settled` (the hour) the plans of the same day already there
    /// are kept: whoever has set out today keeps their day (their trips begun
    /// keep the very routes they walk; the ones to come are looked up again),
    /// and whoever has not yet gets today's plan without the trips whose time
    /// has gone by. A plan made afresh under somebody in the street put them
    /// down in another one. `None` makes everybody's plan anew.
    pub(crate) fn make_plans(&mut self, w: &World, venues: &[Venue], day: i64, weekday: u32, school_open: bool, settled: Option<f32>) {
        let n = self.list.len();
        if self.car_mode.len() != n {
            self.car_mode.resize(n, false);
        }
        let has_venue = !venues.is_empty();
        let mut today = Vec::with_capacity(n);
        let mut yday = Vec::with_capacity(n);
        let yweek = (weekday + 6) % 7;
        let empty = DayPlan { trips: dayplan::plan_blank(), n: 0 };
        // The plans that are there: of today, or of the day before.
        let old = std::mem::take(&mut self.plans);
        let old_y = std::mem::take(&mut self.yplans);
        let old_ends = std::mem::take(&mut self.plan_ends);
        let settled = settled.filter(|_| !old.is_empty() && old.len() == old_ends.len() && old.len() == old_y.len() && old.len() <= n);
        let same_day = settled.is_some() && self.plans_day == day;
        let next_day = settled.is_some() && self.plans_day + 1 == day;
        let mut ends = Vec::with_capacity(n);
        // B281: how many trips of a kept plan are under way or done (0: a
        // fresh plan).
        let mut begun_of = vec![0usize; n];
        // Raw plans first: a friend's visit is settled against the host's own
        // plan (B252 stage C), so every plan must exist before any is finished.
        for id in 0..n {
            let p = &self.list[id];
            ends.push((p.home.unwrap_or((0, 0)), p.job));
            let alive = p.alive() && p.home.is_some() && p.age >= 3;
            if !alive {
                today.push(empty);
                continue;
            }
            let car = self.car_mode[id];
            // The school's holidays are a Sunday for the pupils.
            let wd = if p.kind == AgeGroup::Child && !school_open { 0 } else { weekday };
            let key = self.walk_key(id as u32);
            if same_day && id < old.len() {
                let hour = settled.unwrap_or(0.0);
                let t = old[id];
                let mut begun = (0..t.n as usize).take_while(|&i| dayplan::trip_start(&t, i) <= hour + SETTLE).count();
                // The way back of a visit under way goes with it.
                if begun > 0 && begun < t.n as usize && matches!(t.trips[begun - 1].to, Place::Venue(_) | Place::Friend(_)) {
                    begun += 1;
                }
                if begun > 0 {
                    // Out today already: the day stands (its visits keep
                    // their hosts). A home that changed is gone to from
                    // wherever they are now.
                    let mut e = old_ends[id];
                    if let Some(h) = p.home {
                        e.0 = h;
                    }
                    ends[id] = e;
                    begun_of[id] = begun;
                    today.push(t);
                    continue;
                }
            }
            let mut t = dayplan::plan(w.seed, key, day, p, wd, car, has_venue);
            if same_day {
                // Too late for the trips whose time has gone by.
                let hour = settled.unwrap_or(0.0);
                // (the rest of the day from the first one that starts at home)
                let n = t.n as usize;
                let late = t.trips[..n].iter().take_while(|q| q.depart <= hour + SETTLE).count();
                if late > 0 {
                    let first = (late..n).find(|&i| t.trips[i].from == Place::Home).unwrap_or(n);
                    t.trips.copy_within(first..n, 0);
                    t.n = (n - first) as u8;
                }
            }
            today.push(t);
        }
        self.settle_hosts(&mut today, w.seed, day);
        // B252 stage C: the Saturday market's square, as a venue index.
        let market = if weekday as i32 == crate::week::MARKET_DAY {
            crate::week::market_lot(w.lots).and_then(|l| {
                let (cx, cy) = (l.x as f32 + l.w as f32 * 0.5, l.y as f32 + l.h as f32 * 0.5);
                venues.iter().position(|v| v.park && (v.x - cx).abs() < 0.01 && (v.y - cy).abs() < 0.01)
            })
        } else {
            None
        };
        self.market_vi = market.map(|m| m as u32);
        for id in 0..n {
            let p = &self.list[id];
            let alive = p.alive() && p.home.is_some() && p.age >= 3;
            if !alive {
                yday.push(empty);
                continue;
            }
            let mut t = today[id];
            let begun = begun_of[id];
            if begun > 0 {
                // B281: a kept plan: only the trips to come are looked up again.
                self.finish_plan(&mut t, id, ends[id], venues, w.seed, w.motor, begun);
                today[id] = t;
                yday.push(old_y[id]);
                continue;
            }
            if let Some(m) = market {
                self.to_market(&mut t, id, m, venues, w.seed, day);
            }
            self.finish_plan(&mut t, id, ends[id], venues, w.seed, w.motor, 0);
            today[id] = t;
            // Yesterday only matters for a rota that runs past midnight.
            if p.job_kind.keeps_nights() && id < old.len() && (same_day || next_day) {
                yday.push(if same_day { old_y[id] } else { old[id] });
            } else if p.job_kind.keeps_nights() {
                let car = self.car_mode[id];
                let key = self.walk_key(id as u32);
                let mut y = dayplan::plan(w.seed, key, day - 1, p, yweek, car, has_venue);
                // (Yesterday's visits keep to their outing: the hosts' plans
                // for yesterday are not made.)
                no_hosts(&mut y);
                self.finish_plan(&mut y, id, ends[id], venues, w.seed, w.motor, 0);
                yday.push(y);
            } else {
                yday.push(empty);
            }
        }
        self.plans = today;
        self.plan_ends = ends;
        self.yplans = yday;
        // B195: who lives and works behind each door (for the roofs).
        self.roof_roster.clear();
        for (id, p) in self.list.iter().enumerate() {
            if !p.alive() {
                continue;
            }
            if let Some(h) = p.home {
                self.roof_roster.entry(h).or_default().push(id as u32);
            }
            if let Some(j) = p.job {
                if Some(j) != p.home {
                    self.roof_roster.entry(j).or_default().push(id as u32);
                }
            }
        }
        // B252 stage C: the trades' rosters, for the work done out of doors
        // (`on_duty`).
        self.duty.clear();
        self.duty.resize(JobKind::ALL.len() + 1, Vec::new());
        for (id, p) in self.list.iter().enumerate() {
            if p.alive() && p.job.is_some() && p.job_kind != JobKind::None {
                self.duty[p.job_kind.index()].push(id as u32);
            }
        }
        // B252 stage C: who is visiting whom today (rooftops, the windows).
        self.guests.clear();
        for (id, pl) in self.plans.iter().enumerate() {
            for t in pl.as_slice() {
                if let Place::Friend(h) = t.to {
                    let v = self.guests.entry(h).or_default();
                    if !v.contains(&(id as u32)) {
                        v.push(id as u32);
                    }
                }
            }
        }
        self.plans_day = day;
        self.plans_weekday = weekday;
        self.plan_gen += 1;
    }

    /// B252 stage C (D209): give every friend's visit in today's raw plans a
    /// host: a grown-up neighbour (the same block or the next ones), not of
    /// the visitor's own house, whose own plan has them in from a little
    /// before the visitor arrives until a little after they leave. A visit
    /// nobody can host goes to the outing it replaced (the trip's `vk`).
    /// Only the plans' departure hours are read (never the route cache), so a
    /// reload settles the same hosts (D118).
    fn settle_hosts(&self, plans: &mut [DayPlan], seed: u64, day: i64) {
        use std::collections::HashMap;
        let mut by_block: HashMap<u32, Vec<u32>> = HashMap::new();
        for (id, p) in self.list.iter().enumerate() {
            if p.alive() && p.kind != AgeGroup::Child && p.home.is_some() {
                by_block.entry(block_key(p.home.unwrap())).or_default().push(id as u32);
            }
        }
        // Who has a guest when: a host has one visit at a time.
        let mut hosting: HashMap<u32, Vec<(f32, f32)>> = HashMap::new();
        // B307: a plan kept from earlier today (B281) already has its hosts.
        for pl in plans.iter() {
            let n = pl.n as usize;
            for i in 0..n {
                if let Place::Friend(h) = pl.trips[i].to {
                    if h != dayplan::NO_HOST {
                        let back = (i + 1..n).find(|&k| pl.trips[k].from == Place::Friend(h));
                        let (a, b) = (pl.trips[i].depart, back.map_or(pl.trips[i].depart + 1.5, |k| pl.trips[k].depart));
                        hosting.entry(h).or_default().push((a, b + 1.0));
                    }
                }
            }
        }
        for id in 0..plans.len() {
            let n = plans[id].n as usize;
            let mut i = 0;
            while i < n {
                let t = plans[id].trips[i];
                if t.to != Place::Friend(dayplan::NO_HOST) {
                    i += 1;
                    continue;
                }
                // The way back is the next trip from the friend's.
                let back = (i + 1..n).find(|&k| plans[id].trips[k].from == Place::Friend(dayplan::NO_HOST));
                let (a, b) = (t.depart, back.map_or(t.depart + 1.5, |k| plans[id].trips[k].depart));
                let home = self.list[id].home.unwrap_or((0, 0));
                let host = self.pick_host(plans, &by_block, &hosting, id, home, a, b + 1.0, seed, day);
                let to = match host {
                    Some(h) => {
                        hosting.entry(h).or_default().push((a, b + 1.0));
                        Place::Friend(h)
                    }
                    None => Place::Venue(t.vk),
                };
                plans[id].trips[i].to = to;
                plans[id].trips[i].vk = 0;
                if let Some(k) = back {
                    plans[id].trips[k].from = to;
                    plans[id].trips[k].vk = 0;
                }
                i += 1;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn pick_host(
        &self,
        plans: &[DayPlan],
        by_block: &std::collections::HashMap<u32, Vec<u32>>,
        hosting: &std::collections::HashMap<u32, Vec<(f32, f32)>>,
        id: usize,
        home: (i32, i32),
        a: f32,
        b: f32,
        seed: u64,
        day: i64,
    ) -> Option<u32> {
        let (bx, by) = (home.0.div_euclid(BLOCK), home.1.div_euclid(BLOCK));
        let mut cand: Vec<u32> = Vec::new();
        for dy in -1..=1 {
            for dx in -1..=1 {
                let k = block_key(((bx + dx) * BLOCK, (by + dy) * BLOCK));
                if let Some(v) = by_block.get(&k) {
                    cand.extend(v.iter().copied().filter(|&h| h as usize != id && self.list[h as usize].home != Some(home)));
                }
            }
        }
        if cand.is_empty() {
            return None;
        }
        let r = dayplan::roll(seed, self.walk_key(id as u32), day, 0xF41E);
        let start = (r * cand.len() as f32) as usize;
        for j in 0..cand.len().min(16) {
            let h = cand[(start + j) % cand.len()];
            if hosting.get(&h).map_or(false, |v| v.iter().any(|&(x, y)| a < y && b > x)) {
                continue;
            }
            if home_through(&plans[h as usize], a - 0.3, b + 0.3) {
                return Some(h);
            }
        }
        None
    }

    /// B252 stage C (D209): on market day, a shopping trip from home between
    /// half seven and four goes to the market (`Place::Venue(MARKET)`)
    /// instead of a shop, for six in ten of the residents who live within a
    /// walk of the square (40 tiles, about 140 m by the block).
    fn to_market(&self, plan: &mut DayPlan, id: usize, market: usize, venues: &[Venue], seed: u64, day: i64) {
        let Some(home) = self.list[id].home else { return };
        let v = venues[market];
        if (v.x - home.0 as f32).abs() + (v.y - home.1 as f32).abs() > MARKET_WALK {
            return;
        }
        if dayplan::roll(seed, self.walk_key(id as u32), day, 0x3A2) >= 0.6 {
            return;
        }
        let k = dayplan::MARKET;
        let n = plan.n as usize;
        for i in 0..n {
            let t = plan.trips[i];
            if t.purpose != dayplan::Purpose::Shop || t.from != Place::Home || !(7.5..16.0).contains(&t.depart) {
                continue;
            }
            let Place::Venue(d) = t.to else { continue };
            plan.trips[i].to = Place::Venue(k);
            if let Some(j) = (i + 1..n).find(|&j| plan.trips[j].from == Place::Venue(d) && plan.trips[j].purpose == dayplan::Purpose::Shop) {
                plan.trips[j].from = Place::Venue(k);
            }
        }
    }

    /// Fill in the routes and durations of the plan's trips from `first` on,
    /// between its ends (the home door and the workplace). A fresh plan
    /// (`first` 0) is also made whole (B252: one place at a time, stays of a
    /// real length); a kept one (B281) keeps the trips already under way.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn finish_plan(&self, plan: &mut DayPlan, id: usize, ends: ((i32, i32), Option<(i32, i32)>), venues: &[Venue], seed: u64, _motor: bool, first: usize) {
        let n_venues = venues.len();
        let (home, job) = ends;
        let work = job.unwrap_or(home);
        let nt = plan.n as usize;
        let var = variant_of(seed, self.walk_key(id as u32));
        for t in plan.trips[first.min(nt)..nt].iter_mut() {
            // A venue is one of the three nearest the place the trip is
            // anchored at: the door of the workplace for a lunch or a
            // coffee, the home otherwise.
            let anchor = if matches!(t.from, Place::Work) || matches!(t.to, Place::Work) { work } else { home };
            let end = |pl: Place, me: &People| -> Option<(i32, i32)> {
                match pl {
                    Place::Home => Some(home),
                    Place::Work => job,
                    Place::Venue(k) => me.venue_tile(anchor, k, id, n_venues),
                    Place::Friend(h) => me.list.get(h as usize).and_then(|q| q.home),
                }
            };
            if t.turn > 0 {
                // A walk out and back: along the way to one of the venues.
                let a = if t.from == Place::Work { work } else { home };
                let Some(v) = self.venue_tile(a, t.vk, id, n_venues) else {
                    t.dur = 0.3;
                    continue;
                };
                t.route = self.routes.find(a, v);
                let len = self.routes.get(t.route).map_or(manhattan(a, v) * 1.25, |e| e.len);
                let out = len * t.turn as f32 / 255.0;
                // How long the walk lasts is the plan's (half an hour to an hour);
                // the view walks the route out and back as many times as that takes
                // at the natural pace.
                let _ = out;
                t.dur = 0.5 + 0.4 * (t.turn as f32 / 255.0);
                continue;
            }
            let (a, b) = (end(t.from, self), end(t.to, self));
            for (pl, e) in [(t.from, a), (t.to, b)] {
                if let (Place::Venue(_), Some(e)) = (pl, e) {
                    t.vt = (e.0 as i16, e.1 as i16);
                }
            }
            let (Some(a), Some(b)) = (a, b) else {
                t.dur = 0.1;
                continue;
            };
            let crow = manhattan(a, b);
            if t.mode == Mode::Car {
                t.route = NO_ROUTE;
                t.dur = (crow * 1.3 / CAR_TILES_PER_HOUR).max(0.05);
                continue;
            }
            let v = if matches!(t.purpose, dayplan::Purpose::Work | dayplan::Purpose::School) && crow >= SPREAD_MIN {
                var
            } else {
                0
            };
            t.route = self.routes.find_variant(a, b, v);
            let len = self.routes.get(t.route).map_or(crow * 1.25, |e| e.len);
            // B241: the floor stays where B120b put it (0.05..0.9 h). Lowering
            // it to match the faster pace shortened every short walk's *time*
            // as well as its speed, so fewer people were mid-walk at any
            // instant and the street dropped under its 5 % crowd floor
            // (`the_street_is_alive_all_day`): 26 walkers for 548 residents.
            // At 720 tiles/h the floor only binds under 36 tiles, where it
            // reads as a stroll rather than a run — and the walker-speed test
            // still measures 1.38 m/s with it in place.
            t.dur = (len / WALK_TILES_PER_HOUR).clamp(0.05, 0.9);
            // B281: out of a park from where they stood in it.
            if matches!(t.from, Place::Venue(_)) {
                t.dur += LEAVE_PARK;
            }
        }
        // B281: a walk out and back is over before the next trip sets off.
        // (B307: after B252's one-body pass and before the stays are held,
        // which reckon from where each walk ends: trimmed after, a stroll
        // ended early and the shop stay after it grew past its cap.)
        let trim_walks = |plan: &mut DayPlan| {
            let nt = plan.n as usize;
            for i in first..nt.saturating_sub(1) {
                let start = dayplan::trip_start(plan, i);
                let next = plan.trips[i + 1].depart;
                let t = &mut plan.trips[i];
                if t.turn > 0 {
                    t.dur = t.dur.min((next - start).max(0.1));
                }
            }
        };
        // B307: a kept plan (B281) is already whole; only a fresh one is
        // walked through and its stays held.
        if first == 0 {
            // B252 (D209): a visit lasts a real time for the place and then the
            // visitor goes. Once every trip's length is known, each stay at a venue
            // is held to its kind's range.
            let park_of = |k: u8, anchor: (i32, i32)| -> bool {
                n_venues > 0 && venues[self.venue_index(anchor, k, id, n_venues)].park
            };
            // B252 (D209): one body, one place at a time. The plan's outings are
            // drawn independently (an errand after work, an evening out) and could
            // overlap, so somebody left home for the evening while still at the
            // shop. Walk the plan in order and keep only the trips that start where
            // the person is; an outing that does not fit is dropped, and so is its
            // way back (which then starts somewhere they are not).
            {
                // At a venue, only the way back of the trip that brought them
                // (same errand, back where they came from) leaves it: a shop and a
                // coffee counter can be the same door, and the coffee's way back to
                // work must not take a shopper to the office for the night.
                let n = plan.n as usize;
                let mut at = Place::Home;
                let mut came: Option<(Place, dayplan::Purpose)> = None;
                let mut m = 0;
                for i in 0..n {
                    let t = plan.trips[i];
                    if t.from != at {
                        continue;
                    }
                    if at.is_out() {
                        if let Some((origin, purpose)) = came {
                            if t.to != origin || t.purpose != purpose {
                                continue;
                            }
                        }
                    }
                    came = if t.to.is_out() && t.from != t.to { Some((t.from, t.purpose)) } else { None };
                    at = t.to;
                    plan.trips[m] = t;
                    m += 1;
                }
                plan.n = m as u8;
            }
            // The plan must not depend on the route cache (a reloaded city rebuilds
            // it, and the same plan has to come back: D118). So the stays are held
            // against each leg's shortest possible walk (the block distance at the
            // walking pace), never the cached route: a real walk is at least that
            // long, so a stay can only come out shorter than planned, never longer.
            let est = |t: &dayplan::Trip| -> f32 {
                if t.turn > 0 {
                    return t.dur;
                }
                let at = |pl: Place| match pl {
                    Place::Home => Some(home),
                    Place::Work => job,
                    Place::Venue(k) => self.venue_tile(if t.from == Place::Work || t.to == Place::Work { work } else { home }, k, id, n_venues),
                    Place::Friend(h) => self.list.get(h as usize).and_then(|q| q.home),
                };
                match (at(t.from), at(t.to)) {
                    (Some(a), Some(b)) => {
                        if t.mode == Mode::Car {
                            (manhattan(a, b) / CAR_TILES_PER_HOUR).max(0.05)
                        } else {
                            // The same clamp the walk's own length gets.
                            (manhattan(a, b) / WALK_TILES_PER_HOUR).clamp(0.05, 0.9)
                        }
                    }
                    _ => 0.02,
                }
            };
            trim_walks(plan);
            cap_dwells(plan, seed, self.walk_key(id as u32), est, |t: &dayplan::Trip| {
                if let Place::Friend(_) = t.to {
                    return Some(CAFE_DWELL);
                }
                let Place::Venue(k) = t.to else { return None };
                let anchor = if t.from == Place::Work { work } else { home };
                Some(dwell_range(t.purpose, park_of(k, anchor)))
            });
        } else {
            trim_walks(plan);
        }
        // B281: the car waits for whoever is still on foot (it left by the
        // clock, and its driver was drawn at both ends).
        let nt = plan.n as usize;
        for i in first..nt.saturating_sub(1) {
            let start = dayplan::trip_start(plan, i);
            let t = &plan.trips[i];
            let over = start + t.dur;
            let n = &mut plan.trips[i + 1];
            if n.mode == Mode::Car && n.depart < over {
                n.depart = over;
            }
        }
    }

    /// The tile of a venue for a resident (the venue list the plan was made
    /// against is held in `venue_tiles`).
    fn venue_tile(&self, home: (i32, i32), k: u8, id: usize, n: usize) -> Option<(i32, i32)> {
        if n == 0 {
            return None;
        }
        let i = self.venue_index(home, k, id, n);
        self.venue_tiles.get(i).copied()
    }

    /// Where a resident is and what they are doing, from their plan. `None`
    /// when plans are not ready for this roster (the caller falls back to the
    /// plain schedule).
    pub(crate) fn resident_at(&self, id: usize, hour: f32) -> Option<(dayplan::Where, &DayPlan)> {
        let t = self.plans.get(id)?;
        if self.plans.len() != self.list.len() {
            return None;
        }
        let now = dayplan::where_at(t, hour);
        if matches!(now, dayplan::Where::At(Place::Home, None)) {
            if let Some(y) = self.yplans.get(id) {
                if y.n > 0 {
                    let wy = dayplan::where_at(y, hour + 24.0);
                    if !matches!(wy, dayplan::Where::At(Place::Home, _)) {
                        return Some((wy, y));
                    }
                }
            }
        }
        Some((now, t))
    }
}

impl People {
    /// How many residents are on a walking trip at `hour` by their plans, and
    /// the day the plans are for (measurement and tests).
    pub fn walkers_on_trips(&self, hour: f32) -> usize {
        (0..self.list.len())
            .filter(|&id| {
                matches!(self.resident_at(id, hour),
                    Some((dayplan::Where::Moving(ti, _), pl)) if pl.trips[ti as usize].mode == Mode::Walk)
            })
            .count()
    }

    pub fn plans_for_day(&self) -> i64 {
        self.plans_day
    }
}

impl People {
    /// The length of the cached pavement route between two door tiles.
    /// B202: (cached routes, of which built over and not walked).
    pub fn route_counts(&self) -> (usize, usize) {
        (self.routes.len(), self.routes.dead())
    }

    pub fn route_len(&self, a: (i32, i32), b: (i32, i32)) -> Option<f32> {
        self.routes.get(self.routes.find(a, b)).map(|e| e.len)
    }

    /// A point `f` (0..1) of the way along the cached pavement route from door
    /// tile `a` to door tile `b`, with the way the walker faces. `None` when the
    /// pair has no route (the caller falls back to a straight line).
    pub fn route_point(&self, a: (i32, i32), b: (i32, i32), f: f32, motor: bool) -> Option<(f32, f32, u8)> {
        let r = self.routes.find(a, b);
        let e = self.routes.get(r)?;
        let rev = r & REVERSED != 0;
        let g = if rev { 1.0 - f } else { f };
        let (x, y, d) = match (&e.side, motor) {
            (Some(sr), true) => {
                let (x, y) = sr.at(g, 0.5);
                (x, y, sr.dir_at(g, 0.5))
            }
            (None, true) => return None,
            _ => {
                let (x, y) = crate::people::along_tiles(&e.path, g, 0.5);
                (x, y, crate::people::dir_along_tiles(&e.path, g))
            }
        };
        Some((x, y, if rev { (d + 2) % 4 } else { d }))
    }
}

/// What a resident is doing at an hour, for the window lights (B120b).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LightState {
    /// In their house and up.
    Home,
    /// In their house, asleep by day after a night shift.
    Asleep,
    /// At their workplace.
    Work,
    /// On the street, in a park, at a counter.
    Away,
}

impl People {
    /// Where the plan puts a resident at `hour`, as the lights see it. `None`
    /// when the plans are not made for this roster.
    pub fn light_state(&self, id: usize, hour: f32) -> Option<LightState> {
        if self.plans.len() != self.list.len() {
            return None;
        }
        let (wh, pl) = self.resident_at(id, hour)?;
        Some(match wh {
            // Out for a stroll or the dog from the door: the light is left on
            // (a walk is half an hour, not an evening out).
            dayplan::Where::Moving(ti, _) if pl.trips[ti as usize].turn > 0 && pl.trips[ti as usize].from == Place::Home => {
                LightState::Home
            }
            dayplan::Where::At(Place::Home, _) => {
                if (8.0..15.5).contains(&hour) && self.worked_the_night(id) {
                    LightState::Asleep
                } else {
                    LightState::Home
                }
            }
            dayplan::Where::At(Place::Work, _) => LightState::Work,
            _ => LightState::Away,
        })
    }

    /// Did this resident work (or will they work) a night shift in this plan
    /// day: a work trip out at ten at night or later, or one that ran past
    /// midnight into this morning.
    fn worked_the_night(&self, id: usize) -> bool {
        if !self.list[id].job_kind.keeps_nights() {
            return false;
        }
        let late = |pl: &DayPlan, from: f32| {
            pl.as_slice().iter().any(|t| t.purpose == dayplan::Purpose::Work && t.depart >= from && t.from == Place::Home)
        };
        self.plans.get(id).map_or(false, |p| late(p, 22.5)) || self.yplans.get(id).map_or(false, |p| late(p, 22.5))
    }

    /// B252: when this resident reaches their workplace today (hours), from
    /// the plan's first trip to work.
    pub fn work_arrival(&self, id: usize) -> Option<f32> {
        let pl = self.plans.get(id)?;
        let i = pl.as_slice().iter().position(|t| t.to == Place::Work && t.purpose == dayplan::Purpose::Work)?;
        Some(dayplan::trip_start(pl, i) + pl.trips[i].dur.max(0.02))
    }

    /// B252: the tile of the place a resident is at by their plan (their home
    /// or work door, or the venue's door or middle), for the follow tool.
    pub fn place_tile(&self, w: &World, id: usize, hour: f32) -> Option<(i32, i32)> {
        let p = self.list.get(id)?;
        let home = p.home?;
        let (wh, plan) = self.resident_at(id, hour)?;
        match wh {
            dayplan::Where::At(Place::Home, _) => Some(home),
            dayplan::Where::At(Place::Work, _) => p.job,
            dayplan::Where::At(Place::Venue(k), via) => {
                let from_work = via.map_or(false, |v| plan.trips[v as usize].from == Place::Work);
                let anchor = if from_work { p.job.unwrap_or(home) } else { home };
                let n = self.venues_for(w).len();
                self.venue_tile(anchor, k, id, n)
            }
            dayplan::Where::At(Place::Friend(h), _) => self.list.get(h as usize).and_then(|q| q.home),
            dayplan::Where::Moving(..) => None,
        }
    }

    /// B252 stage C (D209): a resident whose plan has them at work right now,
    /// in one of the trades `kinds` and passing `ok`, picked by `key` (stable
    /// for a key), and not one of `taken`. This is who does the work seen out
    /// of doors (the courier, the window cleaner, the stallholder, the
    /// warden): at work they are drawn nowhere else, so nobody is in two
    /// places. Not someone eating at their door over lunch (the view draws
    /// them there).
    /// The job runs from `hour` for `span` hours: they are at work at both ends.
    #[allow(clippy::too_many_arguments)]
    pub fn on_duty(&self, kinds: &[JobKind], key: u32, hour: f32, span: f32, taken: &[u32], ok: impl Fn(u32, &Person) -> bool) -> Option<u32> {
        if !self.plans_ready() {
            return None;
        }
        let total: usize = kinds.iter().map(|k| self.duty.get(k.index()).map_or(0, |v| v.len())).sum();
        if total == 0 {
            return None;
        }
        let start = (key as usize).wrapping_mul(2_654_435_761) % total;
        for j in 0..total.min(48) {
            let mut i = (start + j * 7) % total;
            let mut id = None;
            for k in kinds {
                let v = self.duty.get(k.index()).map_or(&[][..], |v| v.as_slice());
                if i < v.len() {
                    id = Some(v[i]);
                    break;
                }
                i -= v.len();
            }
            let Some(id) = id else { continue };
            if taken.contains(&id) {
                continue;
            }
            let p = &self.list[id as usize];
            if !p.alive() || !ok(id, p) {
                continue;
            }
            if hour < 12.8 && hour + span > 12.0 && lunches_out(p.job_kind, p.kind) && id % 3 != 0 {
                continue;
            }
            let at_work = |h: f32| matches!(self.resident_at(id as usize, h), Some((dayplan::Where::At(Place::Work, _), _)));
            if at_work(hour) && at_work(hour + span) && at_work(hour + span * 0.5) {
                return Some(id);
            }
        }
        None
    }

    /// B252 stage D: up to `n` children of the household behind `door` at home
    /// and up right now by their plans, not ones the view already draws
    /// playing in the yard (`planned_figure`: `id % 5 < 3`). For the hoop on
    /// the drive.
    /// A child of the household behind `door` old enough for a hoop (6-15)
    /// and not one the view draws playing in the yard.
    pub fn has_kid_for_hoop(&self, door: (i32, i32)) -> bool {
        self.roof_roster.get(&door).map_or(false, |ids| {
            ids.iter().any(|&id| {
                let p = &self.list[id as usize];
                p.alive() && p.kind == AgeGroup::Child && (6..16).contains(&p.age) && p.home == Some(door) && id % 5 >= 3
            })
        })
    }

    pub fn kids_at_home_of(&self, door: (i32, i32), hour: f32, n: usize) -> Vec<u32> {
        let mut out = Vec::new();
        if !self.plans_ready() {
            return out;
        }
        let Some(ids) = self.roof_roster.get(&door) else { return out };
        for &id in ids {
            if out.len() >= n {
                break;
            }
            let p = &self.list[id as usize];
            if !p.alive() || p.kind != AgeGroup::Child || p.age < 6 || p.home != Some(door) || id % 5 < 3 {
                continue;
            }
            if matches!(self.resident_at(id as usize, hour), Some((dayplan::Where::At(Place::Home, _), _)))
                && self.light_state(id as usize, hour) == Some(LightState::Home)
            {
                out.push(id);
            }
        }
        out
    }

    /// B252 stage C (D209): a grown-up of the household behind `door` whose
    /// plan has them at home and up right now, picked by `key`, not one of
    /// `taken` and not one the view has out on the step this evening. The
    /// one seen in the front garden or washing the car.
    pub fn at_home_of(&self, door: (i32, i32), key: u32, hour: f32, taken: &[u32]) -> Option<u32> {
        if !self.plans_ready() || !(7.0..22.0).contains(&hour) {
            return None;
        }
        let ids = self.roof_roster.get(&door)?;
        let n = ids.len();
        let start = (key as usize) % n.max(1);
        for j in 0..n {
            let id = ids[(start + j) % n];
            let p = &self.list[id as usize];
            if !p.alive() || p.kind == AgeGroup::Child || p.home != Some(door) || taken.contains(&id) {
                continue;
            }
            // (The view's evening step-sitters, `planned_figure`.)
            if hour >= 17.5 && id % 4 == 0 {
                continue;
            }
            // In (not out on a walk from the door), and not asleep after a night.
            if matches!(self.resident_at(id as usize, hour), Some((dayplan::Where::At(Place::Home, _), _)))
                && self.light_state(id as usize, hour) == Some(LightState::Home)
            {
                return Some(id);
            }
        }
        None
    }

    /// B252 stage C (D209): who is inside each door right now, by the plans:
    /// customers in a shop, a cafe or the hall (residents at a door venue),
    /// and guests at a friend's home. Keyed by the door tile; for the
    /// windows (`Sim::window_company`).
    pub fn company(&self, w: &World, hour: f32) -> std::collections::HashMap<(i32, i32), (u8, u8)> {
        let mut out: std::collections::HashMap<(i32, i32), (u8, u8)> = std::collections::HashMap::new();
        if !self.plans_ready() {
            return out;
        }
        let venues = self.venues_for(w);
        for id in 0..self.list.len() {
            let Some((wh, plan)) = self.resident_at(id, hour) else { continue };
            let p = &self.list[id];
            let Some(home) = p.home else { continue };
            match wh {
                dayplan::Where::At(Place::Venue(k), via) => {
                    if venues.is_empty() {
                        continue;
                    }
                    let from_work = via.map_or(false, |v| plan.trips[v as usize].from == Place::Work);
                    let anchor = if from_work { p.job.unwrap_or(home) } else { home };
                    let vi = self.venue_index(anchor, k, id, venues.len());
                    let v = venues[vi];
                    if v.park {
                        continue;
                    }
                    let e = out.entry((v.x.floor() as i32, v.y.floor() as i32)).or_default();
                    e.0 = e.0.saturating_add(1);
                }
                dayplan::Where::At(Place::Friend(h), _) => {
                    if let Some(hh) = self.list.get(h as usize).and_then(|q| q.home) {
                        let e = out.entry(hh).or_default();
                        e.1 = e.1.saturating_add(1);
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// B252 stage C: the residents who call on `host` today.
    pub fn guests_of(&self, host: u32) -> &[u32] {
        self.guests.get(&host).map_or(&[], |v| v.as_slice())
    }

    pub fn plans_ready(&self) -> bool {
        !self.plans.is_empty() && self.plans.len() == self.list.len()
    }
}

/// B252 (D209): how long a visit lasts, in hours (shortest, longest), by what
/// the visitor went for and whether the place is a park or a door (a shop, a
/// cafe, the hall). A park: twenty minutes to two hours; a shop: five minutes
/// to half an hour; a cafe, a friend, an evening out: half an hour to ninety
/// minutes; a coffee or the lunch hour: what the working day allows.
pub fn dwell_range(purpose: dayplan::Purpose, park: bool) -> (f32, f32) {
    use dayplan::Purpose as P;
    match (purpose, park) {
        (P::Coffee, _) => (0.15, 0.35),
        (P::Lunch, _) => (0.3, 0.85),
        (_, true) => (PARK_DWELL.0, PARK_DWELL.1),
        (P::Shop | P::Errand, false) => (SHOP_DWELL.0, SHOP_DWELL.1),
        (_, false) => (CAFE_DWELL.0, CAFE_DWELL.1),
    }
}

/// B252: the visit ranges the brief names, in hours.
pub const PARK_DWELL: (f32, f32) = (1.0 / 3.0, 2.0);
pub const SHOP_DWELL: (f32, f32) = (5.0 / 60.0, 0.5);
pub const CAFE_DWELL: (f32, f32) = (0.5, 1.5);

/// B252: walk the plan in time order and hold every stay at a venue (the gap
/// between arriving and the trip that leaves it) to the range `range_of` gives
/// for the trip that arrived. A stay that is too long ends early at a seeded
/// length inside the range; one that is too short is stretched as far as the
/// next trip allows.
pub(crate) fn cap_dwells(
    plan: &mut DayPlan,
    seed: u64,
    id: u32,
    dur_of: impl Fn(&dayplan::Trip) -> f32,
    range_of: impl Fn(&dayplan::Trip) -> Option<(f32, f32)>,
) {
    let n = plan.n as usize;
    let mut free = f32::NEG_INFINITY;
    for i in 0..n {
        let start = plan.trips[i].depart.max(free);
        let arrive = start + dur_of(&plan.trips[i]).max(0.02);
        free = arrive;
        if i + 1 >= n {
            break;
        }
        let (here, next_from) = (plan.trips[i].to, plan.trips[i + 1].from);
        if !here.is_out() || here != next_from {
            continue;
        }
        let Some((lo, hi)) = range_of(&plan.trips[i]) else { continue };
        let leave = plan.trips[i + 1].depart.max(arrive);
        let stay = leave - arrive;
        let r = dayplan::roll(seed, id, (plan.trips[i].depart * 64.0) as i64, 0x252);
        // A cached route is shared per block pair, so a real walk can come out
        // a little shorter than the estimate: plan five minutes inside the top.
        let top = (hi - 0.085).max(lo);
        let want = if stay > top {
            lo + (top - lo) * (0.35 + 0.65 * r)
        } else if stay < lo {
            // As long as the trip after the one that leaves allows.
            let room = if i + 2 < n { plan.trips[i + 2].depart - dur_of(&plan.trips[i + 1]) - arrive - 0.05 } else { lo };
            lo.min(room).max(stay)
        } else {
            stay
        };
        plan.trips[i + 1].depart = arrive + want;
    }
}

/// B252 stage C: is the resident with this (raw) plan at home the whole time
/// from `a` to `b`? Read from the departure hours alone, generously: a trip
/// out keeps them away from when it leaves until the trip home has left and
/// up to an hour's walk after; a walk from the door, its hour.
pub(crate) fn home_through(plan: &DayPlan, a: f32, b: f32) -> bool {
    let tr = plan.as_slice();
    let mut away_from: Option<f32> = None;
    for t in tr {
        if t.from == Place::Home && t.to == Place::Home {
            if t.depart < b && t.depart + 0.9 > a {
                return false;
            }
            continue;
        }
        if t.from == Place::Home && away_from.is_none() {
            away_from = Some(t.depart);
        }
        if t.to == Place::Home {
            let back = t.depart + 1.0;
            if let Some(s) = away_from.take() {
                if s < b && back > a {
                    return false;
                }
            }
        }
    }
    // Out and not back by the end of the plan (a night shift).
    away_from.map_or(true, |s| s >= b)
}

/// B252 stage C: a plan whose hosts cannot be settled: each visit goes to the
/// outing it replaced.
pub(crate) fn no_hosts(plan: &mut DayPlan) {
    for t in plan.trips[..plan.n as usize].iter_mut() {
        if t.to == Place::Friend(dayplan::NO_HOST) {
            t.to = Place::Venue(t.vk);
            t.vk = 0;
        }
        if t.from == Place::Friend(dayplan::NO_HOST) {
            t.from = Place::Venue(t.vk);
            t.vk = 0;
        }
    }
}

/// B252 stage C: how far (tiles, by the block) a resident walks to the market.
pub const MARKET_WALK: f32 = 40.0;

/// Is this adult a day-shift worker that takes the lunch break outside?
pub fn lunches_out(job: JobKind, kind: AgeGroup) -> bool {
    kind == AgeGroup::Adult && !job.keeps_nights() && job != JobKind::Farm
}

/// B202: give a route the town has built over a last chance — an open-ground
/// walk round the walls (`grid::route_walk`), straight between its doors. It
/// replaces the pavement route only when it keeps out of every plot; the
/// caller clears `dead` when it does.
fn revive_route(
    e: &mut RouteEntry,
    w: &World,
    blocked: &std::collections::BTreeSet<(i32, i32)>,
    under: &dyn Fn(&(i32, i32)) -> bool,
    seed: u64,
) {
    // The doors themselves are the plots' own tiles: the walk starts and ends
    // at the doorstep outside them, as every other route does.
    let (f, t) = (crate::people::outside_door(w, e.from), crate::people::outside_door(w, e.to));
    let Some(p) = crate::grid::route_walk(w.map, f, t, seed, blocked) else {
        return;
    };
    let p = crate::people::densify(&p);
    if p.len() < 2 || p.iter().any(|q| under(q)) {
        return;
    }
    // The pavement side, as `build` takes it: with motor traffic a walker is
    // only drawn when its route has one.
    e.side = crate::sidewalks::side_route_trip(w.map, &p).map(|r| r.densified());
    e.path = p;
    e.len = (e.path.len() - 1) as f32;
    e.dead = false;
}
