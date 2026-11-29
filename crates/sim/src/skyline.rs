//! B194/D177: a skyline that peaks downtown and tapers out, and room between
//! the buildings (pocket parks, courtyards, a low edge before the countryside).
//!
//! the owner, 2026-11-18: "it feels sooooo dense and we still need it to feel like a
//! city. Stagger the height of the buildings". This module is the one place the
//! city's height plan lives:
//!
//! * [`Sim::skyline_rings`] — where a tile sits between the downtown core and
//!   the built city's edge (0 = core, 1 = mid, 2 = edge), and the radius used;
//! * [`Sim::block_greens`] — how many open blocks hold a green, and how many of
//!   those are courtyards (a green ringed by buildings), for the report and the
//!   tests.

use crate::{District, Era, LotKind, Sim, Stage, HOUSE_SECONDS};

/// The ring boundaries, as a share of the built city's radius.
pub const CORE_R: f32 = 0.33;
pub const MID_R: f32 = 0.66;
/// The tallest a block of flats is planned at the very core of a big city
/// (towers and offices downtown keep their own rules).
pub const PEAK_STOREYS: f32 = 26.0;
/// The peak of a young city (what the old plan built anywhere, 4-9 storeys).
const PEAK_FLOOR: f32 = 10.0;
/// People (residents and workers) per storey the peak gains above
/// [`PEAK_FLOOR`] (D62: height follows people). D186: counted on the whole
/// population, not the residents: with the low mid ring a city houses fewer
/// residents, and a peak that followed them fell with them (16 storeys at
/// day 150 instead of 26), which cost the core its towers too.
const PEAK_PER_STOREY: f32 = 700.0;
/// Per-lot variety: a lot stands at 0.7..1.3 of the plan's height there.
const VARIETY: f32 = 0.30;
/// One lot in this many in the outer core is a landmark block, near the peak.
const LANDMARK_SHARE: f32 = 0.035;
/// D186 (the owner's Q2): nothing in the mid ring or at the edge stands taller than
/// this (no 10-19 storey mid ring); the towers stay in the core.
pub const MID_CAP: u8 = 8;
/// D186: the plan's height where the core meets the mid ring, and where the
/// mid ring meets the edge, in storeys (before land value and variety).
const MID_TOP: f32 = 8.0;
const MID_FOOT: f32 = 7.0;
/// D186: one diagonal of blocks in this many is a green belt: a chain of
/// parks that runs up the picture between neighbourhoods, through the mid
/// ring, so the dense middle is broken into districts with green between.
pub const BELT_EVERY: i32 = 6;
/// D177: crews reshape an existing city at most once per this many hours
/// (some blocks lower at the edge, a few lots turned into pocket parks), so
/// Foxcreek is rebuilt over weeks, never in a day.
pub const RESHAPE_HOURS: u64 = 4;
/// D186: the one camera-side arm of an open-fronted U courtyard stands no
/// taller than this (a low block of flats), so the green yard behind shows.
const COURT_ARM: f32 = 4.0;
/// A city with at least this many blocks and none left to open is boxed in.
const BOXED_MIN_BLOCKS: usize = 12;
/// A pocket park is the block's front 4x4 corner (6x6 in the mid ring).
const POCKET_PARK_TILES: i32 = 16;

fn smoothstep(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The height range a kind is built at.
pub fn kind_range(kind: LotKind) -> (u8, u8) {
    match kind {
        LotKind::Townhouse | LotKind::Shop => (2, 5),
        LotKind::Apartment => (4, PEAK_STOREYS as u8),
        LotKind::Office => (3, 9),
        LotKind::House => (2, 2),
        k => {
            let b = k.base_storeys().max(1);
            (b, b)
        }
    }
}

/// D177/D186: is block `(i, j)` one of the city's pocket-park blocks? One in
/// four, on a lattice, so a green turns up every 3-5 blocks in any direction.
pub fn pocket_park_cell(i: i32, j: i32) -> bool {
    (i + 2 * j).rem_euclid(4) == 0
}

/// D186: is block `(i, j)` on a green-belt diagonal? Blocks with the same
/// `i - j` stand one above the other on screen, so a diagonal of park blocks
/// reads as a green band running up the picture between two neighbourhoods.
/// Counted from the founding block (0, 0), so the belts never move.
pub fn belt_cell(i: i32, j: i32) -> bool {
    (i - j).rem_euclid(BELT_EVERY) == BELT_EVERY / 2
}

/// What a block gives to green (D177/D186).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BlockGreen {
    /// Its plan's own greens only (a courtyard's yard, a suburb's garden).
    Plain,
    /// Its front corner is a pocket park: `size` x `size` tiles.
    Pocket(i32),
    /// The whole block is park: a link of a green belt.
    Belt,
}

impl Sim {
    /// The radius of the built city round the downtown centre, in tiles: the
    /// 90th percentile of the open blocks' distances (a stray block joined by a
    /// long connector does not stretch the rings), never under 18.
    ///
    /// Read many times a decision, so it is reckoned without sorting: for a
    /// filled disc the mean distance is two thirds of the radius.
    pub fn city_radius(&self) -> f32 {
        let c = self.downtown_centre();
        let half = crate::blocks::PITCH as f32 * 0.5;
        let (mut sum, mut n) = (0.0f32, 0u32);
        for &(i, j) in &self.blocks.open {
            let r = self.blocks.rect(i, j);
            let (x, y) = (r.sx as f32 + half, r.sy as f32 + half);
            sum += ((x - c.0 as f32).powi(2) + (y - c.1 as f32).powi(2)).sqrt();
            n += 1;
        }
        if n == 0 {
            return 18.0;
        }
        (1.5 * sum / n as f32 + half).max(18.0)
    }

    /// How far out from the downtown centre a tile is, as a share of the built
    /// city's radius (0 at the centre, 1 at the edge, more beyond it).
    pub fn skyline_r(&self, x: i32, y: i32) -> f32 {
        let c = self.downtown_centre();
        let d = (((x - c.0) as f32).powi(2) + ((y - c.1) as f32).powi(2)).sqrt();
        d / self.city_radius()
    }

    /// The tallest the plan reaches at the core now: [`PEAK_FLOOR`] storeys
    /// for a young city, one more per [`PEAK_PER_STOREY`] people, up to
    /// [`PEAK_STOREYS`].
    ///
    /// A city boxed in (no block left to open: water, hills, the countryside
    /// at the frame's sides) plans its full peak, so the homes it cannot add
    /// at the edge go up in the core and mid ring instead (D174 up before out;
    /// the edge still steps down).
    pub fn skyline_peak(&self) -> f32 {
        let p = (PEAK_FLOOR + self.population() as f32 / PEAK_PER_STOREY).clamp(PEAK_FLOOR, PEAK_STOREYS);
        if self.boxed_in() {
            PEAK_STOREYS
        } else {
            p
        }
    }

    /// B194: has the city run out of blocks to open (and has it a dozen, so a
    /// hamlet is never called boxed)? An island town is boxed at 13 blocks.
    pub fn boxed_in(&self) -> bool {
        if !self.blocks.is_ready() || self.blocks.open.len() < BOXED_MIN_BLOCKS {
            return false;
        }
        use std::sync::atomic::Ordering::Relaxed;
        let key = ((self.blocks.open.len() as u64) << 32) | ((self.blocks.skip.len() as u64 & 0x7FFF_FFFF) << 1);
        let memo = self.blocks.boxed_memo.load(Relaxed);
        if memo != u64::MAX && memo & !1 == key {
            return memo & 1 == 1;
        }
        let boxed = self.next_cell().is_none();
        self.blocks.boxed_memo.store(key | boxed as u64, Relaxed);
        boxed
    }

    /// D177: the height the plan wants at this tile, in storeys, before the
    /// per-lot variety: tallest at the downtown core, mid-rise round it, 2-3
    /// storeys at the edge; dearer land stands taller, the high-end fringe,
    /// the suburbs and the works stay low whatever the ring.
    pub fn skyline_target(&self, x: i32, y: i32) -> f32 {
        self.skyline_target_with(x, y, self.skyline_peak(), self.city_radius())
    }

    fn skyline_target_with(&self, x: i32, y: i32, peak: f32, radius: f32) -> f32 {
        let c = self.downtown_centre();
        let r = (((x - c.0) as f32).powi(2) + ((y - c.1) as f32).powi(2)).sqrt() / radius;
        // D186 (room over population): the towers stay in the core, falling
        // from the peak to a mid-rise where the core ends; the mid ring is
        // mid-rise and capped (8 storeys at its inner side, 5-6 at its outer side), and
        // the edge steps down to 2-3 storeys and houses.
        let mut t = if r < CORE_R {
            MID_TOP + (peak.max(MID_TOP) - MID_TOP) * (1.0 - smoothstep(r / CORE_R))
        } else if r < MID_R {
            MID_TOP + (MID_FOOT - MID_TOP) * (r - CORE_R) / (MID_R - CORE_R)
        } else {
            MID_FOOT + (2.5 - MID_FOOT) * smoothstep((r - MID_R) / (1.0 - MID_R))
        };
        let lv = self.land_value(x, y);
        t *= 0.85 + 0.30 * ((lv - 12.0) / 30.0).clamp(0.0, 1.0);
        match self.district_at(x, y) {
            District::Downtown => t += 1.5,
            District::HighEnd | District::Industrial => t = t.min(3.0),
            District::Suburb => t = t.min(4.5),
            District::Core | District::European => {}
        }
        t.max(2.0)
    }

    /// D177/D186: what block `(i, j)` gives to green. A belt diagonal is all
    /// park through the mid ring (never downtown, the works or the edge, which
    /// keeps its houses); a pocket-park block gives its front corner, 6x6 in
    /// the mid ring (where the city was densest) and 4x4 elsewhere.
    pub fn block_green(&self, i: i32, j: i32) -> BlockGreen {
        if self.era() < Era::Town || !self.blocks.is_ready() {
            return BlockGreen::Plain;
        }
        let r = self.blocks.rect(i, j);
        let (cx, cy) = ((r.x0 + r.x1) / 2, (r.y0 + r.y1) / 2);
        if matches!(self.district_at(cx, cy), District::Industrial | District::Downtown) {
            return BlockGreen::Plain;
        }
        let ring = self.skyline_r(cx, cy);
        if belt_cell(i, j) && (CORE_R..MID_R + 0.08).contains(&ring) && self.era() >= Era::City {
            return BlockGreen::Belt;
        }
        if pocket_park_cell(i, j) {
            return BlockGreen::Pocket(if (CORE_R..MID_R).contains(&ring) { 6 } else { 4 });
        }
        BlockGreen::Plain
    }

    /// D186: which side an open-fronted U courtyard leaves open: its +y side
    /// (the camera's lower left) or its +x side (lower right), by the block.
    pub fn court_open_x(&self, i: i32, j: i32) -> bool {
        map::rng::hash2(i, j, self.map.seed ^ 0x0C07_A2D0) < 0.5
    }

    /// Is this lot on the front rows (the camera's side) of a courtyard block?
    /// In an open-fronted U (D186) that is the one front arm left standing;
    /// it stays low (2-3 storeys), so the green yard behind it is seen.
    fn courtyard_front(&self, x: i32, y: i32, w: i32, h: i32) -> bool {
        if !self.blocks.is_ready() || self.era() < Era::Town {
            return false;
        }
        let (i, j) = self.blocks.cell_of(x, y);
        let r = self.blocks.rect(i, j);
        if !(x + w - 1 >= r.x1 - 1 || y + h - 1 >= r.y1 - 1) {
            return false;
        }
        // The block's middle is open ground or a green: a courtyard block.
        let (mx, my) = (r.x0 + 3, r.y0 + 3);
        let mid_green = self.lots.iter().any(|l| l.kind == LotKind::Park && l.covers(mx, my));
        let mid_built = self.lots.iter().any(|l| l.kind != LotKind::Park && l.covers(mx, my));
        let courtyard_district = matches!(self.district_at(x, y), District::Core | District::European);
        mid_green || (courtyard_district && !mid_built)
    }

    /// D189: is this the camera-side corner lot of a downtown tower block
    /// (the block's one office in front of its plaza)? It stays a low podium
    /// and never becomes a tower, so the plaza between the towers is seen and
    /// the cluster has a gap at its foot.
    pub fn downtown_front(&self, x: i32, y: i32, w: i32, h: i32) -> bool {
        if !self.blocks.is_ready() || self.era() < Era::City || self.district_at(x, y) != District::Downtown {
            return false;
        }
        let (i, j) = self.blocks.cell_of(x, y);
        let r = self.blocks.rect(i, j);
        if !(x + w - 1 >= r.x1 && y + h - 1 >= r.y1 && x > r.x0 + 2 && y > r.y0 + 2) {
            return false;
        }
        // Only a block laid out round a plaza (the city plan); a town-era
        // block of offices keeps its towers.
        self.lots.iter().any(|l| l.kind == LotKind::Park && l.covers(r.x0 + 3, r.y0 + 3))
    }

    /// D189: the floors this tower is planned to reach. `cap` is the city's
    /// tower cap (D62: it follows the residents). The plan peaks at 1.3 x the
    /// cap in the very middle and falls to half of it at the core ring's edge,
    /// with a per-tower spread of -25..+10 %, so a downtown is a peak of a few
    /// tall towers stepping down through lower ones (sky between the tops), not
    /// a block of equal masts. Never over the land line or 40 floors (B26d).
    pub fn tower_plan_cap(&self, x: i32, y: i32, w: i32, h: i32, cap: u8) -> u8 {
        let r = self.skyline_r(x + w / 2, y + h / 2);
        let fall = 0.50 + 0.80 * (1.0 - smoothstep(r / CORE_R));
        let hsh = map::rng::hash2(x, y, self.map.seed ^ 0x70E2_5A11);
        let f = fall * (0.75 + 0.35 * hsh);
        let hard = self.headroom_storeys(x, y).min(40).max(2);
        let lo = 12u8.min(hard);
        let t = ((cap as f32 * f).round().clamp(0.0, 255.0) as u8).clamp(lo, hard);
        self.distinct_height(x, y, w, h, t, lo, hard)
    }

    /// The target for a whole lot: the plan's height at its middle, kept low
    /// on a courtyard block's front arm.
    pub fn lot_target(&self, x: i32, y: i32, w: i32, h: i32) -> f32 {
        let t = self.skyline_target(x + w / 2, y + h / 2);
        if self.downtown_front(x, y, w, h) {
            return t.min(COURT_ARM + 1.0);
        }
        if self.courtyard_front(x, y, w, h) {
            t.min(COURT_ARM)
        } else {
            t
        }
    }

    /// D177: the storeys a lot of this kind is planned at: the plan's height
    /// with ±30 % per-lot variety, an occasional landmark block in the mid ring,
    /// inside the kind's range, and never the same as a building touching it
    /// along the street.
    pub fn skyline_storeys(&self, kind: LotKind, x: i32, y: i32, w: i32, h: i32) -> u8 {
        let t = self.lot_target(x, y, w, h);
        let hsh = map::rng::hash2(x, y, self.map.seed ^ 0x5C71_17E5);
        let mut v = t * (1.0 - VARIETY + 2.0 * VARIETY * hsh);
        let r = self.skyline_r(x, y);
        if kind == LotKind::Apartment
            && (0.18..CORE_R).contains(&r)
            && map::rng::hash2(x, y, self.map.seed ^ 0x1A4D_3A2C) < LANDMARK_SHARE
        {
            v = v.max(self.skyline_peak() * 0.9);
        }
        let (lo, hi) = kind_range(kind);
        // D186: the mid ring and the edge are capped (no 10-19 storey mid ring).
        let hi = if r >= CORE_R { hi.min(MID_CAP).max(lo) } else { hi };
        let s = (v.round().clamp(lo as f32, hi as f32)) as u8;
        self.distinct_height(x, y, w, h, s, lo, hi)
    }

    /// Step `s` up or down one storey (inside `lo..=hi`) until no building that
    /// touches the lot along an edge has the same height (D40, D177).
    pub fn distinct_height(&self, x: i32, y: i32, w: i32, h: i32, s: u8, lo: u8, hi: u8) -> u8 {
        let near: Vec<u8> = self
            .lots
            .iter()
            .filter(|l| {
                !(l.x == x && l.y == y)
                    && l.storeys > 0
                    && l.kind != LotKind::Park
                    && {
                        let tx = (l.x + l.w == x || x + w == l.x) && l.y < y + h && y < l.y + l.h;
                        let ty = (l.y + l.h == y || y + h == l.y) && l.x < x + w && x < l.x + l.w;
                        tx || ty
                    }
            })
            .map(|l| l.storeys)
            .collect();
        if !near.contains(&s) {
            return s;
        }
        let up_first = map::rng::hash2(y, x, self.map.seed ^ 0x0D15_7AC7) < 0.5;
        for k in 1..=3u8 {
            let cands = if up_first {
                [s.saturating_add(k), s.saturating_sub(k)]
            } else {
                [s.saturating_sub(k), s.saturating_add(k)]
            };
            for c in cands {
                if c >= lo && c <= hi && !near.contains(&c) {
                    return c;
                }
            }
        }
        s
    }

    /// D177: the kind a planned lot is built as, by the plan's height there:
    /// flats where the plan is mid-rise or taller, terraces and small shops
    /// where it is low, and houses out at the very edge.
    pub fn skyline_kind(&self, kind: LotKind, x: i32, y: i32, w: i32, h: i32) -> LotKind {
        let t = self.lot_target(x, y, w, h);
        match kind {
            LotKind::Apartment if t < 3.8 => {
                if map::rng::hash2(x, y, self.map.seed ^ 0x5409) > 0.85 {
                    LotKind::Shop
                } else {
                    LotKind::Townhouse
                }
            }
            LotKind::Townhouse if t < 2.6 && self.district_at(x, y) != District::Core => LotKind::House,
            k => k,
        }
    }

    /// The radius and a ring classifier (0 core, 1 mid, 2 edge) for reports.
    pub fn skyline_rings(&self) -> (f32, impl Fn(i32, i32) -> usize + '_) {
        let rc = self.city_radius();
        let c = self.downtown_centre();
        (rc, move |x: i32, y: i32| {
            let d = (((x - c.0) as f32).powi(2) + ((y - c.1) as f32).powi(2)).sqrt() / rc;
            if d < CORE_R {
                0
            } else if d < MID_R {
                1
            } else {
                2
            }
        })
    }

    /// Open blocks with a green lot in them, of those the courtyards (a green
    /// that does not touch the block's streets, with buildings round it), and
    /// the number of open blocks.
    pub fn block_greens(&self) -> (u32, u32, u32) {
        let (mut green, mut court) = (0u32, 0u32);
        for &(i, j) in &self.blocks.open {
            let r = self.blocks.rect(i, j);
            let inside = |l: &crate::Lot| l.x >= r.x0 && l.y >= r.y0 && l.x + l.w - 1 <= r.x1 && l.y + l.h - 1 <= r.y1;
            let lots: Vec<&crate::Lot> = self.lots.iter().filter(|l| inside(l)).collect();
            let parks: Vec<&&crate::Lot> = lots.iter().filter(|l| l.kind == LotKind::Park).collect();
            if parks.is_empty() {
                continue;
            }
            green += 1;
            let ringed = parks.iter().any(|p| {
                p.x > r.x0 && p.y > r.y0 && p.x + p.w - 1 < r.x1 && p.y + p.h - 1 < r.y1
            });
            let built = lots.iter().filter(|l| l.kind != LotKind::Park && l.storeys > 0).count();
            if ringed && built >= 6 {
                court += 1;
            }
        }
        (green, court, self.blocks.open.len() as u32)
    }
}

impl Sim {
    /// D177: one step of the gradual reshaping of a city that was built before
    /// the height plan (Foxcreek): crews take one building at a time.
    ///
    /// * a building well over the plan out at the edge or mid ring comes down
    ///   to a lower one (a block of flats to a terrace);
    /// * a pocket-park block with no green yet gets one, a lot at a time, from
    ///   a building that is due for rebuilding (never a landmark, a church, a
    ///   hall, a shop the district needs, or anything under works).
    ///
    /// Both go through the staked stage, so the works are seen (D33).
    /// Returns true when a lot was taken.
    pub(crate) fn reshape(&mut self) -> bool {
        // A real grid city only: a town of a few blocks has nothing built
        // before the plan worth reshaping, and its works would only crowd it.
        if self.era() < Era::City || self.days() < 20.0 || self.blocks.open.len() < BOXED_MIN_BLOCKS {
            return false;
        }
        let hour = (self.time / crate::DECISION_PERIOD) as u64;
        if hour % RESHAPE_HOURS != 0 {
            return false;
        }
        // Take the three jobs in turn so a city gets all of them, a park first.
        let done = match (hour / RESHAPE_HOURS) % 3 {
            0 => self.reshape_park() || self.reshape_court() || self.reshape_lower(),
            1 => self.reshape_court() || self.reshape_lower() || self.reshape_park(),
            _ => self.reshape_lower() || self.reshape_park() || self.reshape_court(),
        };
        if std::env::var("B194_TRACE").is_ok() {
            eprintln!("reshape day {:.1}: {done}", self.days());
        }
        done
    }

    fn reshape_candidate(&self, k: LotKind) -> bool {
        matches!(k, LotKind::House | LotKind::Townhouse | LotKind::Apartment | LotKind::Office | LotKind::Shop | LotKind::Store)
    }

    /// The building furthest over its own planned height (the plan's height
    /// with its per-lot variety, the one a lift grows it to), outside the core.
    /// Three storeys of slack, so a lift and a lowering never chase each other.
    fn reshape_lower(&mut self) -> bool {
        let mut best: Option<(usize, i32)> = None;
        for (i, l) in self.lots.iter().enumerate() {
            if !l.finished() || !matches!(l.kind, LotKind::Apartment | LotKind::Office) {
                continue;
            }
            if self.skyline_r(l.x + l.w / 2, l.y + l.h / 2) < CORE_R {
                continue;
            }
            let plan = self.skyline_storeys(self.skyline_kind(l.kind, l.x, l.y, l.w, l.h), l.x, l.y, l.w, l.h);
            let over = l.storeys as i32 - plan as i32;
            if over >= 3 && best.map(|(_, b)| over > b).unwrap_or(true) {
                best = Some((i, over));
            }
        }
        let Some((i, _)) = best else { return false };
        let (x, y, w, h, old, was) = {
            let l = &self.lots[i];
            (l.x, l.y, l.w, l.h, l.kind, l.storeys)
        };
        let kind = self.skyline_kind(LotKind::Apartment, x, y, w, h);
        // An office stays a workplace, only lower.
        let kind = if old == LotKind::Office { LotKind::Office } else { kind };
        let storeys = self.skyline_storeys(kind, x, y, w, h).min(was.saturating_sub(1)).max(2);
        if std::env::var("B194_TRACE").is_ok() {
            eprintln!("lower {x},{y} {old:?} {was} -> {kind:?} {storeys}");
        }
        self.restage(i, kind, storeys);
        self.push_life(&format!(
            "crews take down a {}-storey block on the way out of the centre; a lower {} goes up in its place",
            was,
            crate::next_name(kind)
        ));
        true
    }

    /// Give one pocket-park or belt block with too little green one more
    /// park lot (a belt block, D186, goes green a lot at a time until it is
    /// all park but for what crews may not take: landmarks, churches, halls).
    fn reshape_park(&mut self) -> bool {
        let mut cells: Vec<((i32, i32), BlockGreen)> = self
            .blocks
            .open
            .iter()
            .map(|&(i, j)| ((i, j), self.block_green(i, j)))
            .filter(|(_, g)| *g != BlockGreen::Plain)
            .collect();
        // The belt first: it is what opens the middle of the picture.
        cells.sort_by_key(|(c, g)| (*g != BlockGreen::Belt, *c));
        for ((i, j), g) in cells {
            let r = self.blocks.rect(i, j);
            let inside = |l: &crate::Lot| l.x >= r.x0 && l.y >= r.y0 && l.x + l.w - 1 <= r.x1 && l.y + l.h - 1 <= r.y1;
            // The block's front corner (where a new block puts its pocket
            // park; a courtyard's yard behind it does not count), or all of
            // a belt block.
            let (sz, want) = match g {
                BlockGreen::Pocket(sz) => (sz, sz * sz / 2),
                _ => (crate::blocks::PITCH - 1, i32::MAX),
            };
            let (fx, fy) = (r.x1 + 1 - sz, r.y1 + 1 - sz);
            let front = |l: &crate::Lot| l.x >= fx && l.y >= fy;
            let green: i32 =
                self.lots.iter().filter(|l| inside(l) && front(l) && l.kind == LotKind::Park).map(|l| l.w * l.h).sum();
            if green >= want.min(POCKET_PARK_TILES * 4) {
                continue;
            }
            // A finished building in that corner, touching a park already
            // there if there is one (the green grows as one piece); the lowest
            // land value first (the building due for rebuilding).
            let parks: Vec<(i32, i32, i32, i32)> = self
                .lots
                .iter()
                .filter(|l| inside(l) && front(l) && l.kind == LotKind::Park)
                .map(|l| (l.x, l.y, l.w, l.h))
                .collect();
            let mut best: Option<(usize, f32)> = None;
            for (k, l) in self.lots.iter().enumerate() {
                if !inside(l) || !front(l) || !l.finished() || !self.reshape_candidate(l.kind) {
                    continue;
                }
                if matches!(l.kind, LotKind::Shop | LotKind::Store) && !self.can_spare_shop(k) {
                    continue;
                }
                let touches = parks.iter().any(|&(px, py, pw, ph)| {
                    ((px + pw == l.x || l.x + l.w == px) && py < l.y + l.h && l.y < py + ph)
                        || ((py + ph == l.y || l.y + l.h == py) && px < l.x + l.w && l.x < px + pw)
                });
                if !parks.is_empty() && !touches {
                    continue;
                }
                let v = self.land_value(l.x, l.y);
                if best.map(|(_, b)| v < b).unwrap_or(true) {
                    best = Some((k, v));
                }
            }
            let Some((k, _)) = best else { continue };
            let (x, y, w, h) = {
                let l = &self.lots[k];
                (l.x, l.y, l.w, l.h)
            };
            let style = self.park_style_for(x, y, w, h);
            if std::env::var("B194_TRACE").is_ok() {
                eprintln!("park {x},{y} {w}x{h} {:?}", self.lots[k].kind);
            }
            self.restage(k, LotKind::Park, 0);
            self.lots[k].style = style;
            self.push_life("crews clear a worn-out block for a new pocket park");
            return true;
        }
        false
    }

    /// D186: open one courtyard block a lot at a time into a U facing the
    /// camera: a finished building on the block's open side (the row a new
    /// block leaves out, `court_open_x`) between the yard and the street
    /// becomes park, so the yard runs to the street. Never a landmark, a
    /// church or a hall, nor a shop the district needs.
    fn reshape_court(&mut self) -> bool {
        let cells: Vec<(i32, i32)> = self
            .blocks
            .open
            .iter()
            .copied()
            .filter(|&(i, j)| self.block_green(i, j) == BlockGreen::Plain)
            .collect();
        for (i, j) in cells {
            let r = self.blocks.rect(i, j);
            let (mx, my) = (r.x0 + 3, r.y0 + 3);
            if !self.lots.iter().any(|l| l.kind == LotKind::Park && l.covers(mx, my)) {
                continue;
            }
            let open_x = self.court_open_x(i, j);
            let mut best: Option<(usize, f32)> = None;
            for (k, l) in self.lots.iter().enumerate() {
                let inside = l.x >= r.x0 && l.y >= r.y0 && l.x + l.w - 1 <= r.x1 && l.y + l.h - 1 <= r.y1;
                let on_open_side =
                    if open_x { l.x >= r.x0 + 6 && l.y >= r.y0 + 2 } else { l.y >= r.y0 + 6 && l.x >= r.x0 + 2 };
                if !inside || !on_open_side || !l.finished() || !self.reshape_candidate(l.kind) {
                    continue;
                }
                if matches!(l.kind, LotKind::Shop | LotKind::Store) && !self.can_spare_shop(k) {
                    continue;
                }
                let v = self.land_value(l.x, l.y);
                if best.map(|(_, b)| v < b).unwrap_or(true) {
                    best = Some((k, v));
                }
            }
            let Some((k, _)) = best else { continue };
            let (x, y, w, h) = {
                let l = &self.lots[k];
                (l.x, l.y, l.w, l.h)
            };
            let style = self.park_style_for(x, y, w, h);
            if std::env::var("B194_TRACE").is_ok() {
                eprintln!("court {x},{y} {w}x{h} {:?}", self.lots[k].kind);
            }
            self.restage(k, LotKind::Park, 0);
            self.lots[k].style = style;
            self.push_life("crews open a courtyard to the street: its garden runs down to the pavement");
            return true;
        }
        false
    }

    /// D186 (the owner's Q4): the lots that would make a new green of at least the
    /// size of the `gw` x `gh` green at `(gx, gy)`, within 12 tiles of it:
    /// a rectangle as big (one tile more each way at most) wholly covered by
    /// finished buildings crews may take. None when there is no such place.
    fn replacement_green(&self, gx: i32, gy: i32, gw: i32, gh: i32) -> Option<Vec<usize>> {
        let reach = 12;
        let near: Vec<usize> = self
            .lots
            .iter()
            .enumerate()
            .filter(|(k, l)| {
                l.finished()
                    && self.reshape_candidate(l.kind)
                    && (!matches!(l.kind, LotKind::Shop | LotKind::Store) || self.can_spare_shop(*k))
                    && l.x + l.w > gx - reach
                    && l.x < gx + gw + reach
                    && l.y + l.h > gy - reach
                    && l.y < gy + gh + reach
            })
            .map(|(k, _)| k)
            .collect();
        let mut best: Option<(i32, Vec<usize>)> = None;
        for (w, h) in [(gw, gh), (gw + 1, gh), (gw, gh + 1), (gw + 1, gh + 1)] {
            for y in gy - reach..=gy + gh + reach - h {
                for x in gx - reach..=gx + gw + reach - w {
                    let inside: Vec<usize> = near
                        .iter()
                        .copied()
                        .filter(|&k| {
                            let l = &self.lots[k];
                            l.x >= x && l.y >= y && l.x + l.w <= x + w && l.y + l.h <= y + h
                        })
                        .collect();
                    let area: i32 = inside.iter().map(|&k| self.lots[k].w * self.lots[k].h).sum();
                    if area != w * h {
                        continue;
                    }
                    let d = (x - gx).abs() + (y - gy).abs();
                    if best.as_ref().map(|(b, _)| d < *b).unwrap_or(true) {
                        best = Some((d, inside));
                    }
                }
            }
            if best.is_some() {
                break;
            }
        }
        best.map(|(_, v)| v)
    }

    /// Send a lot back to the staked stage as `kind` at `storeys`: a teardown
    /// and a rebuild, seen as works (D33).
    /// D177/B194: a civic landmark with no free plot anywhere takes a finished
    /// small green (a pocket park or a 3x3 square, never a big park), the one
    /// nearest the civic square, through the staked stage: the corner stays
    /// public ground with the civic building on it. D186: only when a green of
    /// the same size opens nearby in the same go (`replacement_green`).
    /// Returns true when it did.
    pub(crate) fn civic_on_pocket_park(&mut self, k: crate::landmarks::LandmarkKind) -> bool {
        let anchor = self
            .lots
            .iter()
            .find(|l| l.kind == LotKind::Landmark(crate::landmarks::LandmarkKind::Plaza))
            .or_else(|| self.lots.iter().find(|l| l.kind == LotKind::Hall))
            .map(|l| (l.x + l.w / 2, l.y + l.h / 2))
            .unwrap_or(self.founding);
        let mut greens: Vec<usize> = self
            .lots
            .iter()
            .enumerate()
            .filter(|(_, l)| {
                l.kind == LotKind::Park && l.finished() && (3..=4).contains(&l.w) && (3..=4).contains(&l.h)
            })
            .map(|(i, _)| i)
            .collect();
        greens.sort_by_key(|&i| (self.lots[i].x - anchor.0).abs() + (self.lots[i].y - anchor.1).abs());
        // D186 (the owner's Q4): only if a green of the same size opens nearby; the
        // nearest such green to the square, else the town waits.
        let Some((i, repl)) = greens.into_iter().take(6).find_map(|i| {
            let l = &self.lots[i];
            self.replacement_green(l.x, l.y, l.w, l.h).map(|v| (i, v))
        }) else {
            return false;
        };
        for &q in &repl {
            let (x, y, w, h) = {
                let l = &self.lots[q];
                (l.x, l.y, l.w, l.h)
            };
            let style = self.park_style_for(x, y, w, h);
            self.restage(q, LotKind::Park, 0);
            self.lots[q].style = style;
        }
        self.push_life("crews clear old buildings for a new green, to make up for the corner the town is building on");
        let kind = LotKind::Landmark(k);
        let storeys = kind.base_storeys().max(1);
        self.restage(i, kind, storeys);
        let (x, y) = (self.lots[i].x, self.lots[i].y);
        self.events.push(crate::Event { time: self.time, text: format!("the {} is staked out at {x},{y}", k.name()) });
        self.push_story(&format!("the town has no free plot left: the {} goes up on a corner green", k.name()));
        true
    }

    fn restage(&mut self, i: usize, kind: LotKind, storeys: u8) {
        let (x, y, w, h) = {
            let l = &self.lots[i];
            (l.x, l.y, l.w, l.h)
        };
        let d = self.district_at(x, y);
        let now = self.time;
        let l = &mut self.lots[i];
        l.kind = kind;
        l.storeys = storeys;
        l.style = d.style();
        l.stage = Stage::Staked;
        l.stage_end = now + HOUSE_SECONDS / 6.0;
        l.started = now;
        for ty in y..y + h {
            for tx in x..x + w {
                self.changes.insert((tx, ty));
            }
        }
        self.events.push(crate::Event { time: now, text: format!("lot at {x},{y} rebuilt as {kind:?} ({storeys} storeys)") });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Pace, Sim};

    fn city(days: f64) -> Sim {
        let mut s = Sim::new(7, Pace::Month, 107, 107);
        s.ending.world_days = 1e9;
        s.run_to(days * 86400.0);
        s
    }

    /// One grown city for the read-only checks (a 40-day city takes minutes
    /// in a debug build).
    #[test]
    fn the_height_plan_in_a_grown_city() {
        let s = city(40.0);
        plan_peaks_downtown_and_tapers_to_the_edge(&s);
        buildings_stay_in_their_kinds_range_and_neighbours_differ(&s);
        pocket_park_blocks_keep_a_green_corner(&s);
        the_mid_ring_is_capped(&s);
        courtyards_are_open_fronted(&s);
        downtown_steps_and_opens(&s);
    }

    /// D189: a downtown block's camera-side corner is a low podium, never a
    /// tower, and the tower plan steps down from the centre to the core's edge.
    fn downtown_steps_and_opens(s: &Sim) {
        for l in s.lots.iter().filter(|l| l.storeys > 0 && s.downtown_front(l.x, l.y, l.w, l.h)) {
            assert!(l.kind != LotKind::Tower && l.storeys <= 7, "{:?} at {},{} on a downtown front corner has {} storeys", l.kind, l.x, l.y, l.storeys);
        }
        let c = s.downtown_centre();
        let rad = s.city_radius();
        let mean = |k: f32| {
            let mut sum = 0u32;
            for a in 0..16 {
                let ang = a as f32 * std::f32::consts::TAU / 16.0;
                let (x, y) = (c.0 + (ang.cos() * k * rad) as i32, c.1 + (ang.sin() * k * rad) as i32);
                sum += s.tower_plan_cap(x, y, 2, 2, 40) as u32;
            }
            sum as f32 / 16.0
        };
        let (mid, rim) = (mean(0.03), mean(CORE_R * 0.95));
        assert!(mid >= rim + 6.0, "towers planned at {mid:.1} in the middle and {rim:.1} at the core's edge");
    }

    /// D186 (Q2): no 10-19 storey mid ring: nothing the plan builds outside
    /// the core stands over the cap.
    fn the_mid_ring_is_capped(s: &Sim) {
        let mut n = 0;
        for l in s.lots.iter().filter(|l| l.finished()) {
            if !matches!(l.kind, LotKind::Townhouse | LotKind::Shop | LotKind::Apartment | LotKind::Office | LotKind::Tower) {
                continue;
            }
            if s.skyline_r(l.x + l.w / 2, l.y + l.h / 2) < CORE_R + 0.03 {
                continue;
            }
            n += 1;
            assert!(l.storeys <= MID_CAP, "{:?} at {},{} (r {:.2}) has {} storeys", l.kind, l.x, l.y, s.skyline_r(l.x, l.y), l.storeys);
        }
        assert!(n > 20, "only {n} buildings out of the core");
    }

    /// D186: a courtyard block with no pocket park is an open-fronted U: no
    /// building on its open side between the yard and the street.
    fn courtyards_are_open_fronted(s: &Sim) {
        let mut u = 0;
        for &(i, j) in &s.blocks.open {
            let r = s.blocks.rect(i, j);
            if s.block_green(i, j) != BlockGreen::Plain
                || !s.lots.iter().any(|l| l.kind == LotKind::Park && l.covers(r.x0 + 3, r.y0 + 3))
                || !matches!(s.district_at(r.x0 + 3, r.y0 + 3), District::Core | District::European)
            {
                continue;
            }
            u += 1;
            let open_x = s.court_open_x(i, j);
            for l in s.lots.iter().filter(|l| l.kind != LotKind::Park && l.x >= r.x0 && l.y >= r.y0 && l.x <= r.x1 && l.y <= r.y1) {
                let on_open = if open_x { l.x >= r.x0 + 6 && l.y >= r.y0 + 2 } else { l.y >= r.y0 + 6 && l.x >= r.x0 + 2 };
                assert!(!on_open, "{:?} at {},{} stands on the open side of the courtyard block {i},{j}", l.kind, l.x, l.y);
            }
        }
        assert!(u > 0, "no courtyard block");
    }

    fn plan_peaks_downtown_and_tapers_to_the_edge(s: &Sim) {
        let c = s.downtown_centre();
        let rad = s.city_radius();
        // The plan averaged round a ring at k x the city's radius (land value
        // and districts nudge single tiles; the rings must step down).
        let ring = |k: f32| {
            let (mut sum, mut n) = (0.0, 0);
            for a in 0..16 {
                let ang = a as f32 * std::f32::consts::TAU / 16.0;
                let x = c.0 + (ang.cos() * k * rad) as i32;
                let y = c.1 + (ang.sin() * k * rad) as i32;
                if s.map.in_bounds(x, y) && !s.map.at(x, y).is_water() {
                    sum += s.skyline_target(x, y);
                    n += 1;
                }
            }
            sum / n.max(1) as f32
        };
        let (core, mid, edge) = (ring(0.1), ring(0.5), ring(1.0));
        assert!(core > mid && mid > edge, "core {core:.1} mid {mid:.1} edge {edge:.1}");
        assert!(edge <= 4.5, "the edge is planned at {edge:.1} storeys");
    }

    fn buildings_stay_in_their_kinds_range_and_neighbours_differ(s: &Sim) {
        let (mut pairs, mut same) = (0, 0);
        let b: Vec<&crate::Lot> = s.lots.iter().filter(|l| l.finished() && l.storeys > 0 && l.kind != LotKind::Park).collect();
        for l in &b {
            if matches!(l.kind, LotKind::Townhouse | LotKind::Shop | LotKind::Apartment) {
                let (lo, hi) = kind_range(l.kind);
                assert!(l.storeys >= lo.min(2) && l.storeys <= hi, "{:?} at {},{} has {} storeys", l.kind, l.x, l.y, l.storeys);
            }
        }
        for (i, a) in b.iter().enumerate() {
            for o in b.iter().skip(i + 1) {
                let tx = (a.x + a.w == o.x || o.x + o.w == a.x) && a.y < o.y + o.h && o.y < a.y + a.h;
                let ty = (a.y + a.h == o.y || o.y + o.h == a.y) && a.x < o.x + o.w && o.x < a.x + a.w;
                if tx || ty {
                    pairs += 1;
                    same += (a.storeys == o.storeys) as u32;
                }
            }
        }
        assert!(pairs > 20, "only {pairs} touching pairs");
        assert!(same * 100 < pairs * 15, "{same} of {pairs} touching buildings share a height");
    }

    fn pocket_park_blocks_keep_a_green_corner(s: &Sim) {
        let (mut cells, mut green) = (0, 0);
        for &(i, j) in &s.blocks.open {
            let r = s.blocks.rect(i, j);
            let BlockGreen::Pocket(sz) = s.block_green(i, j) else { continue };
            let (fx, fy) = (r.x1 + 1 - sz, r.y1 + 1 - sz);
            cells += 1;
            if s.lots.iter().any(|l| l.kind == LotKind::Park && l.x >= fx && l.y >= fy && l.x <= r.x1 && l.y <= r.y1) {
                green += 1;
            }
        }
        assert!(cells > 0, "no pocket-park block opened");
        assert!(green * 2 >= cells, "only {green} of {cells} pocket-park blocks have their green corner");
    }

    #[test]
    fn crews_lower_an_over_tall_block_as_works_and_spare_landmarks() {
        let mut s = city(40.0);
        // Make a finished block of flats out of the core far too tall, and a
        // landmark beside it far over the plan too.
        let i = s
            .lots
            .iter()
            .position(|l| l.finished() && l.kind == LotKind::Apartment && s.skyline_r(l.x, l.y) > MID_R)
            .or_else(|| s.lots.iter().position(|l| l.finished() && l.kind == LotKind::Apartment && s.skyline_r(l.x, l.y) > CORE_R))
            .expect("a block of flats out of the core");
        s.lots[i].storeys = 24;
        let marks: Vec<usize> =
            s.lots.iter().enumerate().filter(|(_, l)| matches!(l.kind, LotKind::Landmark(_) | LotKind::Church | LotKind::Hall)).map(|(k, _)| k).collect();
        for &k in &marks {
            s.lots[k].storeys = 40;
        }
        assert!(s.reshape_lower(), "nothing was lowered");
        let l = &s.lots[i];
        assert_eq!(l.stage, Stage::Staked, "the lowering is not seen as works");
        assert!(l.storeys < 24, "still {} storeys", l.storeys);
        for &k in &marks {
            assert_eq!(s.lots[k].storeys, 40, "a landmark was rebuilt");
        }
    }

    /// D186 (Q4): a civic building only takes a small green when a green of
    /// the same size opens nearby; with nothing to clear, the town waits.
    #[test]
    fn a_civic_building_on_a_green_opens_another_green() {
        let mut s = city(40.0);
        let parks = |s: &Sim| s.lots.iter().filter(|l| l.kind == LotKind::Park).map(|l| l.w * l.h).sum::<i32>();
        let small = |s: &Sim| s.lots.iter().filter(|l| l.kind == LotKind::Park && l.finished() && (3..=4).contains(&l.w) && (3..=4).contains(&l.h)).count();
        assert!(small(&s) > 0, "no small green to build on");
        let before = parks(&s);
        let k = crate::landmarks::LandmarkKind::PostOffice;
        if s.civic_on_pocket_park(k) {
            let i = s.lots.iter().position(|l| l.kind == LotKind::Landmark(k)).expect("the post office");
            let taken = s.lots[i].w * s.lots[i].h;
            assert!(parks(&s) >= before, "green fell from {before} to {} tiles (the civic took {taken})", parks(&s));
        }
        // With every building a landmark-like lot crews may not take, no
        // replacement exists, so the green is not taken.
        let mut t = city(40.0);
        for l in t.lots.iter_mut() {
            if matches!(l.kind, LotKind::House | LotKind::Townhouse | LotKind::Apartment | LotKind::Office | LotKind::Shop | LotKind::Store) {
                l.kind = LotKind::Church;
            }
        }
        let before = small(&t);
        assert!(!t.civic_on_pocket_park(k), "a green was taken with no green to replace it");
        assert_eq!(small(&t), before);
    }
}
