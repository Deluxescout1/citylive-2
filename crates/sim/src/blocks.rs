//! The planned street grid (B26b items 1, 3 and 4).
//!
//! From the town era the city grows as **rectangular blocks** instead of
//! organic branches: street lines every [`PITCH`] tiles along both axes, whose
//! lines are aligned to the terrain by picking the phase that runs a street
//! through the founding (that line becomes the main street) and by skipping
//! cells whose ground is water, cliff or already built.
//!
//! Growth is driven by need, not by a timer: a street is only laid when the
//! cell it bounds is about to be filled, a cell is only opened when the cell
//! being filled is nearly full, and the lots inside a cell are staked one at a
//! time along its frontage. That keeps road tiles at ~20 % of the developed
//! area (the brief's budget is 30 %) instead of the brown carpet of B26.

use std::collections::BTreeSet;

use map::{Kind, Tile};

use crate::{District, Era, Lot, LotKind, Sim, Stage, HOUSE_SECONDS};

/// Tiles from one street line to the next (8 tiles of block + 1 of street).
pub const PITCH: i32 = 9;
/// Every Nth street line is a two-tile avenue.
const AVENUE_EVERY: i32 = 3;
/// The cell being filled must be this full before the next one opens.
const FILL_BEFORE_OPEN: f32 = 0.55;
/// D174/B190: blocks a young town may open before density gates its spread.
const SPREAD_FREE_BLOCKS: u32 = 24;
/// D174/B190: residents per open block a city must hold before it opens
/// another (the old map's city held ~76 per block at day 50 with no gate).
const SPREAD_DENSITY: u32 = 100;
/// D174/B190: the widest the planned city may grow, in tiles (162 - 2 x 16,
/// the old desktop map inside its 10 % ring).
pub const CITY_SPAN_MAX: i32 = 130;
/// D174/B190 round 2: the share of a wide frame's width the planned city may
/// fill; the rest, at both sides, stays countryside.
pub const CITY_SIDE_SHARE: f32 = 0.60;

/// What a planned lot is for; the kind follows the district and the era at the
/// moment it is staked, so a block reserved in the town era can go mid-rise
/// when the city arrives (D6, D39).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Role {
    /// Detached houses (suburbs, high-end).
    Low,
    /// Shops, townhouses, apartments: the core's street wall.
    Mid,
    /// Offices and towers: downtown.
    High,
    /// Works and warehouses.
    Work,
    /// A reserved green (a square, a courtyard, a park).
    Green,
}

#[derive(Clone, Copy, Debug)]
pub struct PlanLot {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub role: Role,
}

pub struct Blocks {
    /// Street lines sit at `x = ox + i * PITCH` and `y = oy + j * PITCH`.
    pub ox: i32,
    pub oy: i32,
    ready: bool,
    /// Cells whose streets are laid.
    pub open: BTreeSet<(i32, i32)>,
    /// Cells that cannot be built (water, cliff) or that failed to connect.
    pub skip: BTreeSet<(i32, i32)>,
    /// Cells the maturing city has taken back (B26c): they may overrun the old
    /// core's organic lanes, which `cell_why` otherwise protects (D36).
    pub reclaimed: BTreeSet<(i32, i32)>,
    /// The lots of the cell being filled, and how far the fill has got.
    pub plan: Vec<PlanLot>,
    pub at: usize,
    pub cell: Option<(i32, i32)>,
    /// Cells opened so far, for the report.
    pub opened: u32,
    /// Plan slots tried and staked, and why the rest were refused.
    pub tried: u32,
    pub stood: u32,
    pub refuse: [u32; 4],
    /// Why cells were skipped: out of bounds, steep, old core, water line,
    /// did not reach the network, countryside ring.
    pub skip_why: [u32; 6],
    /// B194: the last answer to "is the city boxed in?", keyed on the open and
    /// skipped cell counts (the only things that change it), so the height
    /// plan can ask per lot without a ring scan each time. `u64::MAX` = none.
    pub(crate) boxed_memo: std::sync::atomic::AtomicU64,
    /// B252 stage B (D209): the parks the grid plans, worked out once from the
    /// alignment and the map (never saved: a loaded city works them out again
    /// the same way, and reads which are built off its lots).
    reserves: std::sync::OnceLock<Vec<ParkReserve>>,
    /// Set while a planned park is being staked (its own ground is not barred).
    opening_park: bool,
}

/// B252 stage B (D209, D202): a park planned on the grid, a run of whole cells
/// (`ni` x `nj` from cell `(i0, j0)`). Its outer streets are laid; the street
/// lines inside it never are, so it is one lot: a neighbourhood park of one or
/// two blocks, or the central park of three blocks by two or three, framed by
/// avenues.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ParkReserve {
    pub i0: i32,
    pub j0: i32,
    pub ni: i32,
    pub nj: i32,
    pub central: bool,
}

impl ParkReserve {
    pub fn has(&self, c: (i32, i32)) -> bool {
        c.0 >= self.i0 && c.0 < self.i0 + self.ni && c.1 >= self.j0 && c.1 < self.j0 + self.nj
    }
    pub fn cells(&self) -> impl Iterator<Item = (i32, i32)> + '_ {
        (self.j0..self.j0 + self.nj).flat_map(move |j| (self.i0..self.i0 + self.ni).map(move |i| (i, j)))
    }
    /// B252 stage C (the supervisor's stage-B answer 1): the blocks just in
    /// front of the park on screen, one block deep, the corner included. The
    /// camera looks from larger x + y, so a tall building there stands over the
    /// park in the picture.
    pub fn in_front(&self, c: (i32, i32)) -> bool {
        let (i, j) = c;
        let (ei, ej) = (self.i0 + self.ni, self.j0 + self.nj);
        (i == ei && j >= self.j0 && j <= ej) || (j == ej && i >= self.i0 && i <= ei)
    }
    /// Within `n` blocks of the park (any direction, corners included).
    pub fn within(&self, c: (i32, i32), n: i32) -> bool {
        c.0 >= self.i0 - n && c.0 < self.i0 + self.ni + n && c.1 >= self.j0 - n && c.1 < self.j0 + self.nj + n
    }
}

/// B252 stage C: a building in a block just in front of a big park keeps to
/// this many storeys (a terrace's height), so the park is seen.
pub const FRONT_OF_PARK_STOREYS: u8 = 3;
/// B252 stage C (D202): a block this many blocks or fewer from a planned
/// neighbourhood or central park keeps one pocket green in three: its people
/// have the big park a minute or two away.
pub const POCKET_GREEN_REACH: i32 = 2;

/// B252 stage B: the central park waits for a city of this many blocks (a town
/// keeps the ground as a common until then).
pub const CENTRAL_PARK_DUE: usize = 30;
/// B252 stage B: maps smaller than this (the unit-test villages) plan no parks
/// on the grid.
pub const PARK_PLAN_MIN_SIDE: i32 = 90;

impl Default for Blocks {
    fn default() -> Self {
        Self {
            ox: 0,
            oy: 0,
            ready: false,
            open: BTreeSet::new(),
            skip: BTreeSet::new(),
            reclaimed: BTreeSet::new(),
            plan: Vec::new(),
            at: 0,
            cell: None,
            opened: 0,
            tried: 0,
            stood: 0,
            refuse: [0; 4],
            skip_why: [0; 6],
            boxed_memo: std::sync::atomic::AtomicU64::new(u64::MAX),
            reserves: std::sync::OnceLock::new(),
            opening_park: false,
        }
    }
}

/// Where a cell sits in tile space.
#[derive(Clone, Copy, Debug)]
pub struct CellRect {
    /// The street row (the cell's north edge) and column (its west edge).
    pub sx: i32,
    pub sy: i32,
    /// The interior, inclusive.
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

impl Blocks {
    /// Set the grid up so a street line runs through the founding: that line is
    /// the main street, and every third line from it is an avenue.
    pub fn align(&mut self, founding: (i32, i32)) {
        if self.ready {
            return;
        }
        self.ox = founding.0;
        self.oy = founding.1 - (PITCH / 2);
        self.ready = true;
    }

    /// Has the grid been aligned (save/load, v17)?
    pub(crate) fn is_ready(&self) -> bool {
        self.ready
    }

    /// Restore a saved alignment (v17).
    pub(crate) fn restore_alignment(&mut self, ox: i32, oy: i32) {
        self.ox = ox;
        self.oy = oy;
        self.ready = true;
    }

    pub fn rect(&self, i: i32, j: i32) -> CellRect {
        let sx = self.ox + i * PITCH;
        let sy = self.oy + j * PITCH;
        CellRect {
            sx,
            sy,
            x0: sx + 1,
            y0: sy + 1,
            x1: sx + PITCH - 1,
            y1: sy + PITCH - 1,
        }
    }

    /// Is the street line at cell index `i` an avenue?
    pub fn avenue(&self, i: i32) -> bool {
        i.rem_euclid(AVENUE_EVERY) == 0
    }

    /// The cell that contains a tile.
    pub fn cell_of(&self, x: i32, y: i32) -> (i32, i32) {
        (
            (x - self.ox).div_euclid(PITCH),
            (y - self.oy).div_euclid(PITCH),
        )
    }

    /// Is this tile a street line of the grid?
    pub fn is_street_line(&self, x: i32, y: i32) -> bool {
        (x - self.ox).rem_euclid(PITCH) == 0 || (y - self.oy).rem_euclid(PITCH) == 0
    }

    /// Is this tile inside a cell that is being, or has been, built?
    pub fn in_built_cell(&self, x: i32, y: i32) -> bool {
        self.open.contains(&self.cell_of(x, y))
    }
}

impl Sim {
    /// The grid, aligned to the founding on first use.
    fn grid(&mut self) -> &mut Blocks {
        if !self.blocks.ready {
            let f = self.founding;
            self.blocks.align(f);
        }
        &mut self.blocks
    }

    /// The cells the planner skipped, for the reclaim pass (B26c).
    pub fn blocks_skipped(&self) -> Vec<(i32, i32)> {
        self.blocks.skip.iter().copied().collect()
    }

    /// Take a skipped cell back: only if the *only* thing against it is the old
    /// core's lanes (B26c item 1). Returns false when nothing qualifies.
    pub(crate) fn unskip_cell(&mut self, c: (i32, i32)) -> bool {
        let why = self.cell_why(c.0, c.1);
        if why != 0 && why != 3 {
            return false;
        }
        // B171: and never a cell with a civic building the town cannot build again
        // (the rail line already spares them, B77): the street grid laid over the
        // old core swept away a school, and a full land (islands, lagoon) had no
        // plot left to put the school back on, so it never had one again.
        let r = self.blocks.rect(c.0, c.1);
        if self.lots.iter().any(|l| {
            matches!(l.kind, LotKind::Hall | LotKind::Church | LotKind::Cemetery | LotKind::Landmark(_))
                && l.x <= r.x1
                && l.x + l.w > r.x0
                && l.y <= r.y1
                && l.y + l.h > r.y0
        }) {
            return false;
        }
        self.blocks.reclaimed.insert(c);
        self.blocks.skip.remove(&c);
        if why == 3 {
            self.blocks.skip_why[3] = self.blocks.skip_why[3].saturating_sub(1);
        }
        self.events.push(crate::Event {
            time: self.time,
            text: format!("the old core is redeveloped at {},{}", c.0, c.1),
        });
        true
    }

    /// How many tiles of countryside are kept at the frame edges: ~10 % of the
    /// frame width (D52, B24 item 2), never less than 5 tiles.
    ///
    /// D174/B190: and the planned city never spans more than [`CITY_SPAN_MAX`]
    /// tiles, the room the old 162x162 desktop map left inside its ring. The
    /// 90 % view shows a map ~11 % bigger each way (180x180 on the owner's desk);
    /// that extra land stays farms, woods and villages instead of more city.
    /// Smaller maps (and old saves) keep the 10 % ring unchanged.
    pub fn countryside_ring(&self) -> i32 {
        let side = self.map.w.min(self.map.h);
        let ring = ((side as f32) * 0.10).round().max(5.0) as i32;
        ring.max((side - CITY_SPAN_MAX) / 2)
    }

    /// D174/B190 round 2: is the frame a wide panorama (2.5:1 or wider, like
    /// the owner's 7040x1440 desk)? There the city keeps to the middle of the
    /// picture and goes up instead of out.
    pub fn wide_frame(&self) -> bool {
        let (_, _, w, h) = self.viewport;
        self.frame_known() && w * 2 >= h * 5
    }

    /// D174/B190 round 2: is this tile out at the sides of a wide frame, where
    /// the planned city leaves the land to farms, woods and villages? The city
    /// keeps to the middle [`CITY_SIDE_SHARE`] of the frame's width (measured
    /// on screen, so the green is where the viewer looks, not at map edges the
    /// camera never shows). Frames narrower than 2.5:1 and worlds with no
    /// frame are unchanged.
    pub fn beyond_city_sides(&self, x: i32, y: i32) -> bool {
        if !self.wide_frame() {
            return false;
        }
        let (ox, _, w, _) = self.viewport;
        let sx = ox + (x - y) * map::iso_consts::half_w();
        ((sx - w / 2).abs() as f32) > CITY_SIDE_SHARE * 0.5 * w as f32
    }

    /// Is this tile inside a block the planner has opened (B26b: dense buildings
    /// live in blocks, never alone in a field).
    pub fn in_open_cell(&self, x: i32, y: i32) -> bool {
        self.blocks.ready && self.blocks.in_built_cell(x, y)
    }

    /// Is this tile on a street line of the planned grid (the plan view uses
    /// it to draw the grid).
    pub fn blocks_on_grid(&self, x: i32, y: i32) -> bool {
        self.blocks.ready && self.blocks.is_street_line(x, y)
    }

    /// Is this road tile part of the planned grid (as opposed to the old core's
    /// organic lanes)? The report splits the two.
    pub fn on_grid(&self, x: i32, y: i32) -> bool {
        self.blocks.ready && self.blocks.is_street_line(x, y)
    }

    pub fn grid_state(&self, i: i32, j: i32) -> u8 {
        self.blocks.state(i, j)
    }

    /// Refusal counters: out-of-bounds, occupied, too steep, lot in the way.
    pub fn grid_refusals(&self) -> (u32, u32, [u32; 4]) {
        (self.blocks.tried, self.blocks.stood, self.blocks.refuse)
    }

    /// Why cells were skipped: no-connect, out of bounds, steep, old core,
    /// water on a street line.
    pub fn grid_skips(&self) -> [u32; 6] {
        self.blocks.skip_why
    }

    /// How the planned grid is doing (the report and the tests): origin, cells
    /// open, cells skipped, the size of the block being filled.
    pub fn grid_report(&self) -> ((i32, i32), u32, u32, u32, u32) {
        let b = &self.blocks;
        (
            (b.ox, b.oy),
            b.open.len() as u32,
            b.skip.len() as u32,
            b.plan.len() as u32,
            b.at as u32,
        )
    }

    pub fn grid_rect(&self, i: i32, j: i32) -> CellRect {
        self.blocks.rect(i, j)
    }

    // --- opening a cell ---------------------------------------------------

    /// Could this cell hold a block? (flat, dry ground with a buildable street
    /// line — a grid that climbs a cliff reads as a mistake, D34/D52 — and not
    /// already covered by the old core's organic lanes, which keep their own
    /// shape, D36.)
    /// 0 = fine, else the first reason it is not (index into `skip_why`).
    fn cell_why(&self, i: i32, j: i32) -> usize {
        let r = self.blocks.rect(i, j);
        // B42f: the belt under the land line is countryside as well: no grid,
        // no streets, no lots on the far edge of the frame.
        if self.behind_horizon(r.x0, r.y0) {
            return 5;
        }
        // D174/B190 round 2: on a wide frame the city keeps to the middle of
        // the picture, so farms and woods stay in view at both sides.
        if self.beyond_city_sides((r.x0 + r.x1) / 2, (r.y0 + r.y1) / 2) {
            return 5;
        }
        let ring = self.countryside_ring();
        if r.x0 < ring
            || r.y0 < ring
            || r.x1 >= self.map.w - ring
            || r.y1 >= self.map.h - ring
        {
            // Off the map, or in the ring of countryside D52 keeps at the frame
            // edges (farms, woods, the mountains) — B24 item 2.
            return if r.x0 < 2
                || r.y0 < 2
                || r.x1 >= self.map.w - 2
                || r.y1 >= self.map.h - 2
            {
                1
            } else {
                5
            };
        }
        let mut free = 0;
        let mut total = 0;
        let mut old = 0;
        for y in r.y0..=r.y1 {
            for x in r.x0..=r.x1 {
                let t = self.map.at(x, y);
                total += 1;
                if t.kind.is_lane() {
                    old += 1;
                }
                // A terrace of one or two steps is fine: the block grades its
                // own pads and the grid marks the retaining walls (D34).
                if t.kind.is_water() || t.relief() > 2 || t.kind.is_rocky() {
                    continue;
                }
                if self.lots.iter().any(|l| l.covers(x, y)) {
                    old += 1;
                    continue;
                }
                free += 1;
            }
        }
        if free * 100 < total * 40 {
            return 2;
        }
        // The old core keeps its organic lanes (D36) and is densified along
        // them instead of being cut up by a grid.
        if old * 100 > total * 22 && !self.blocks.reclaimed.contains(&(i, j)) {
            return 3;
        }
        // The two street lines have to be dry as well (a river gets a gap in the
        // grid, not a bridge everywhere).
        for k in 0..PITCH {
            if self.map.at(r.sx, r.sy + k).is_water() || self.map.at(r.sx + k, r.sy).is_water() {
                return 4;
            }
        }
        // B201: nor across a landform. A massif's footprint (bare rock, drawn
        // as one sprite; the route planners already refuse it) used to get the
        // grid's two street lines laid over it, which left a 4-lane road
        // climbing a grey plateau and ending in a cliff.
        // B244: the footprint itself, not any `Rock` tile. Refusing a cell for
        // one stray outcrop on a line closed eleven cells of the alpine seed-3
        // town (lines touching 1 to 6 rock tiles at levels 4 to 14, none of them
        // a massif): it stalled at 75 lots with no free plot for its school
        // (125 lots and a school on master), and moved the tundra and highland
        // fixtures too. Loose rock under a block is already left out of its
        // `free` count above.
        let on_massif = |x: i32, y: i32| {
            self.map.landforms.iter().any(|m| {
                let r = m.radius + 0.5;
                let (dx, dy) = (x as f32 + 0.5 - m.cx, y as f32 + 0.5 - m.cy);
                dx * dx + dy * dy <= r * r
            })
        };
        // Only the mountain lands for now: the rule moves the grid, and seven
        // layout-sensitive fixtures (H201) are seeded on the other lands.
        if matches!(self.map.biome, map::Biome::Alpine | map::Biome::Highlands | map::Biome::Tundra)
            && (0..PITCH).any(|k| on_massif(r.sx, r.sy + k) || on_massif(r.sx + k, r.sy))
        {
            return 4;
        }
        0
    }

    /// B99c: is this a land the planned grid cannot hold? Every cell opened or
    /// refused (marsh, lakes, islands) *and* only a handful of blocks standing:
    /// the town then keeps growing along the lanes it already has instead of
    /// stopping dead. A cramped-but-dry land still grows as blocks, so the
    /// ordinary city is untouched.
    pub(crate) fn cramped_land(&self) -> bool {
        if self.blocks.open.len() >= 40 {
            return false;
        }
        // ... and a land with a lot of water in it, which is what leaves no dry
        // rectangle for a block. A small but dry map is a different case: it
        // keeps to the blocks it has.
        let wet = self.map.water_class.iter().filter(|c| **c != 0).count();
        wet * 100 >= self.map.water_class.len().max(1) * 8
    }

    /// The next cell to open: the nearest ring of cells around the founding,
    /// among those that touch a cell already open (so the network always grows
    /// outward from the core, D32).
    pub(crate) fn next_cell(&self) -> Option<(i32, i32)> {
        let (fi, fj) = self.blocks.cell_of(self.founding.0, self.founding.1);
        // Nearest first, so the town grows evenly round the old core instead of
        // running off to one corner of the frame (D35, D52).
        let mut best: Option<((i32, i32), i32)> = None;
        for ring in 0..=10i32 {
            for dj in -ring..=ring {
                for di in -ring..=ring {
                    let c = (fi + di, fj + dj);
                    if self.blocks.open.contains(&c) || self.blocks.skip.contains(&c) {
                        continue;
                    }
                    // B252 stage B: the central park's ground waits for the city.
                    // (B256: not while the town has no block at all: seed 5's
                    // only way out of its old core lies through it.)
                    if !self.blocks.open.is_empty() && self.pending_reserve_of(c).map(|r| !self.reserve_due(&r)).unwrap_or(false) {
                        continue;
                    }
                    if !self.blocks.open.is_empty()
                        && ![(1, 0), (-1, 0), (0, 1), (0, -1)]
                            .iter()
                            .any(|(a, b)| self.blocks.open.contains(&(c.0 + a, c.1 + b)))
                    {
                        continue;
                    }
                    let d = di * di + dj * dj;
                    if best.map(|(bc, bd)| (d, c) < (bd, bc)).unwrap_or(true) {
                        best = Some((c, d));
                    }
                }
            }
        }
        if std::env::var("SIM_DEBUG").is_ok() && best.is_none() {
            eprintln!(
                "next_cell: none. open {} skip {} founding {} and its cell {:?}",
                self.blocks.open.len(),
                self.blocks.skip.len(),
                self.founding.0 * 1000 + self.founding.1,
                (fi, fj)
            );
        }
        if let Some((c, _)) = best {
            return Some(c);
        }
        // B256: no other ground for the streets to go to: the central park's
        // own opens as ordinary blocks. (On a narrow frame the town never
        // reaches the park's `CENTRAL_PARK_DUE` blocks, so the ground it kept
        // was kept for good.)
        for ring in 0..=10i32 {
            for dj in -ring..=ring {
                for di in -ring..=ring {
                    if di.abs() != ring && dj.abs() != ring {
                        continue;
                    }
                    let c = (fi + di, fj + dj);
                    if self.blocks.open.contains(&c) || self.blocks.skip.contains(&c) || self.pending_reserve_of(c).is_none() {
                        continue;
                    }
                    if self.blocks.open.is_empty()
                        || [(1, 0), (-1, 0), (0, 1), (0, -1)].iter().any(|(a, b)| self.blocks.open.contains(&(c.0 + a, c.1 + b)))
                    {
                        return Some(c);
                    }
                }
            }
        }
        // Nothing touches the network any more: try the nearest free cell
        // anyway. `open_cell` keeps it only if its streets reach the network,
        // so a grid broken by a river or the old core can still grow past it.
        for ring in 0..=10i32 {
            for dj in -ring..=ring {
                for di in -ring..=ring {
                    if di.abs() != ring && dj.abs() != ring {
                        continue;
                    }
                    let c = (fi + di, fj + dj);
                    if self.blocks.open.contains(&c) || self.blocks.skip.contains(&c) {
                        continue;
                    }
                    if self.pending_reserve_of(c).map(|r| !self.reserve_due(&r)).unwrap_or(false) {
                        continue;
                    }
                    let r = self.blocks.rect(c.0, c.1);
                    if r.x0 < 2
                        || r.y0 < 2
                        || r.x1 >= self.map.w - 2
                        || r.y1 >= self.map.h - 2
                    {
                        continue; // not on the map: not worth a skip
                    }
                    return Some(c);
                }
            }
        }
        None
    }

    /// Lay the street lines of a cell: its row (north) and column (west).
    /// Returns the tiles it overwrote so a failed connection can be undone.
    fn lay_cell_streets(&mut self, i: i32, j: i32) -> (Vec<(i32, i32)>, Vec<((i32, i32), Tile)>) {
        self.lay_cell_lines(i, j, true, true)
    }

    /// The row (north edge) and/or the column (west edge) of a cell.
    fn lay_cell_lines(&mut self, i: i32, j: i32, row: bool, col: bool) -> (Vec<(i32, i32)>, Vec<((i32, i32), Tile)>) {
        let r = self.blocks.rect(i, j);
        let ave_row = self.blocks.avenue(j);
        let ave_col = self.blocks.avenue(i);
        let mut undo: Vec<((i32, i32), Tile)> = Vec::new();
        let mut laid: Vec<(i32, i32)> = Vec::new();
        // The row runs east from the cell's corner, the column south.
        // B309 r2: `lay_lane` refuses a whole segment that would cross a park,
        // the railway's ground, the airfield or the horizon. The column used to
        // start one tile below the corner on the row's word that it laid the
        // corner; when the row was refused nobody did, and the column stood
        // alone below a gap (highlands-11-long day 28.83: the connector joined
        // the row's side, the column was cut off at (113,55): the gate's last
        // `road-unjoined`). So the row goes first, and the column starts at the
        // corner unless the corner is street by then; and only tiles that
        // really became street count as laid.
        let mut lay = |this: &mut Self, seg: Vec<(i32, i32)>, kind: Kind| {
            let before: Vec<Tile> = seg.iter().map(|&(x, y)| this.map.at(x, y)).collect();
            this.lay_lane(&seg, kind);
            for (&(x, y), t) in seg.iter().zip(before) {
                if t.kind.is_lane() || !this.map.at(x, y).kind.is_lane() {
                    continue; // already street (the older surface kept), or not laid
                }
                if !t.is_water() {
                    undo.push(((x, y), t));
                }
                laid.push((x, y));
            }
        };
        if row {
            lay(self, (0..PITCH).map(|k| (r.sx + k, r.sy)).collect(), if ave_row { Kind::Road } else { Kind::Paved });
        }
        if col {
            let from = if row && self.map.at(r.sx, r.sy).kind.is_lane() { 1 } else { 0 };
            lay(self, (from..PITCH).map(|k| (r.sx, r.sy + k)).collect(), if ave_col { Kind::Road } else { Kind::Paved });
        }
        (laid, undo)
    }

    fn undo_tiles(&mut self, undo: Vec<((i32, i32), Tile)>) {
        for ((x, y), t) in undo {
            self.write(x, y, t);
        }
    }

    /// Do the tiles just laid join the town's network? That is the local form
    /// of D32's "the network is one piece", and it is what a block needs before
    /// it may keep its streets.
    ///
    /// B309: *the* network, the largest piece of lanes, not just any lane. A
    /// cell whose new streets touched a stretch that was itself cut off (an
    /// older orphan, a stub left by an undo) counted as joined, so in a 40-day
    /// city whole block fronts stood alone (the gate's `road-unjoined`: 8 to
    /// 146 tiles in nine of the ten lands).
    fn reaches_network(&self, laid: &[(i32, i32)]) -> bool {
        let main = crate::grid::main_network(&self.map);
        let w = self.map.w;
        laid.iter().any(|&(x, y)| self.map.in_bounds(x, y) && main[(y * w + x) as usize])
    }

    /// Lay a street from a cell's corner to the network along the cell's own
    /// grid lines: that is how a block cut off by the old core or a river still
    /// joins the city (D32), and it draws the avenues that link the districts
    /// to the old core (B26b item 3).
    fn connect_cell(
        &mut self,
        i: i32,
        j: i32,
        laid: &mut Vec<(i32, i32)>,
        undo: &mut Vec<((i32, i32), Tile)>,
    ) -> bool {
        let r = self.blocks.rect(i, j);
        let (fx, fy) = self.founding;
        let own: BTreeSet<(i32, i32)> = laid.iter().copied().collect();
        // Is this tile the network, outside the streets we just laid? B309: the
        // main network, so a connector never stops at a stretch that is itself
        // cut off.
        let main = crate::grid::main_network(&self.map);
        let mw = self.map.w;
        let hit = |map: &map::TileMap, p: (i32, i32)| {
            !own.contains(&p) && map.in_bounds(p.0, p.1) && main[(p.1 * mw + p.0) as usize]
        };
        let mut best: Option<Vec<(i32, i32)>> = None;
        for horiz in [true, false] {
            for dir in [-1, 1] {
                let mut seg: Vec<(i32, i32)> = Vec::new();
                let mut ok = false;
                for k in 1..=60 {
                    let p = if horiz {
                        (r.sx + dir * k, r.sy)
                    } else {
                        (r.sx, r.sy + dir * k)
                    };
                    if p.0 < 2 || p.1 < 2 || p.0 > self.map.w - 3 || p.1 > self.map.h - 3 {
                        break;
                    }
                    if self.map.at(p.0, p.1).is_water() {
                        break;
                    }
                    if hit(&self.map, p) {
                        ok = true;
                        break;
                    }
                    seg.push(p);
                }
                if ok && best.as_ref().map(|b| seg.len() < b.len()).unwrap_or(true) {
                    best = Some(seg);
                }
            }
        }
        // Nothing on the cell's own lines: run a street toward the founding.
        if best.is_none() {
            let mut seg: Vec<(i32, i32)> = Vec::new();
            let mut cur = (r.sx, r.sy);
            for _ in 0..90 {
                let dx = (fx - cur.0).signum();
                let dy = (fy - cur.1).signum();
                let next = if (fx - cur.0).abs() >= (fy - cur.1).abs() {
                    (cur.0 + dx, cur.1)
                } else {
                    (cur.0, cur.1 + dy)
                };
                if next.0 < 2
                    || next.1 < 2
                    || next.0 > self.map.w - 3
                    || next.1 > self.map.h - 3
                {
                    break;
                }
                if self.map.at(next.0, next.1).is_water() {
                    break;
                }
                if hit(&self.map, next) {
                    if !seg.is_empty() {
                        best = Some(seg);
                    }
                    break;
                }
                if !own.contains(&next) {
                    seg.push(next);
                }
                cur = next;
            }
        }
        let Some(mut seg) = best else { return false };
        seg.reverse(); // start at the cell's corner and run out to the network
        let kind = match self.era() {
            Era::Town | Era::City | Era::Metropolis => Kind::Paved,
            _ => Kind::Gravel,
        };
        for &(x, y) in &seg {
            let t = self.map.at(x, y);
            if !t.kind.is_lane() {
                undo.push(((x, y), t));
                laid.push((x, y));
            }
        }
        self.lay_lane(&seg, kind);
        true
    }

    /// B94d: the grid's avenue lines are the main roads; they must not be cut.
    /// A cell the planner refuses (the old core's organic lanes, D36) lays no
    /// street, so an avenue that runs through it was left with a gap of grass
    /// between two stretches of road (seed 7: (30,32) and (30,33)), and every
    /// north-south trip had to weave through the organic lanes beside it.
    /// Walk each avenue line of the map; a run of dry, free tiles with road on
    /// both ends is laid as avenue. Returns the number of tiles laid.
    pub(crate) fn join_avenues(&mut self) -> usize {
        let gaps = self.avenue_gaps();
        let mut n = 0;
        for gap in gaps {
            n += gap.len();
            self.lay_lane(&gap, Kind::Road);
        }
        n
    }

    /// The gaps `join_avenues` fills: runs of non-lane tiles on an avenue line
    /// with a lane tile on each end of the same line.
    pub(crate) fn avenue_gaps(&self) -> Vec<Vec<(i32, i32)>> {
        let (ox, oy) = (self.blocks.ox, self.blocks.oy);
        let mut out = Vec::new();
        let (w, h) = (self.map.w, self.map.h);
        for horiz in [false, true] {
            let (lines, len) = if horiz { (h, w) } else { (w, h) };
            let origin = if horiz { oy } else { ox };
            let first = (-origin).div_euclid(PITCH) - 1;
            let last = (lines - origin).div_euclid(PITCH) + 1;
            for i in first..=last {
                if !self.blocks.avenue(i) {
                    continue;
                }
                let line = origin + i * PITCH;
                if line < 0 || line >= lines {
                    continue;
                }
                let at = |k: i32| if horiz { (k, line) } else { (line, k) };
                let mut k = 0;
                while k < len {
                    let (x, y) = at(k);
                    if !self.map.at(x, y).kind.is_lane() {
                        k += 1;
                        continue;
                    }
                    // A lane tile: look for the next lane tile on this line.
                    let mut j = k + 1;
                    while j < len && !{
                        let (x, y) = at(j);
                        self.map.at(x, y).kind.is_lane()
                    } {
                        j += 1;
                    }
                    // Both ends must be stretches of the avenue (two tiles of
                    // road in line), not just two streets crossing the line.
                    let lane_at = |q: i32| {
                        q >= 0 && q < len && {
                            let (x, y) = at(q);
                            self.map.at(x, y).kind.is_lane()
                        }
                    };
                    if j < len && j - k > 1 && j - k - 1 <= PITCH && lane_at(k - 1) && lane_at(j + 1) {
                        let gap: Vec<(i32, i32)> = (k + 1..j).map(at).collect();
                        let free = gap.iter().all(|&(x, y)| {
                            let t = self.map.at(x, y);
                            !t.kind.is_water()
                                && !self.on_rail_ground(x, y)
                                && !self.on_airfield(x, y)
                                && !self.behind_horizon(x, y)
                        });
                        if free {
                            out.push(gap);
                        }
                    }
                    k = j;
                }
            }
        }
        out
    }

    /// Open the next cell: lay its streets, then plan its lots.
    /// D174/B190: up before out. A new block opens only once the blocks the
    /// city already has are lived in densely enough (residents per open block,
    /// [`SPREAD_DENSITY`] in a city, half that in a town), or when nothing in
    /// them can be rebuilt taller any more. Otherwise the opportunity goes to
    /// infill and redevelopment, and the countryside stays countryside.
    pub(crate) fn may_spread(&self) -> bool {
        let open = self.blocks.open.len() as u32;
        if open < SPREAD_FREE_BLOCKS {
            return true;
        }
        let per = match self.era() {
            Era::Settlement | Era::Village => return true,
            Era::Town => SPREAD_DENSITY / 2,
            Era::City | Era::Metropolis => SPREAD_DENSITY,
        };
        self.residents() >= open * per || !self.can_go_up()
    }

    pub(crate) fn open_cell(&mut self) -> bool {
        self.open_cell_with(false)
    }

    /// B88: a city that has houses but no street at all (a save whose streets
    /// were lost, or whose planner skipped every cell for want of a network to
    /// join) lays streets again. Every cell the planner had given up on is
    /// forgotten and the grid starts afresh at the founding: the first block
    /// opens with no network to join (it *is* the network), and the rest grow
    /// off it as usual. Returns true when a block opened.
    pub(crate) fn revive_streets(&mut self) -> bool {
        if !self.settlers.struck || self.lots.iter().all(|l| matches!(l.kind, LotKind::LogCabin)) {
            return false;
        }
        if self.map.tiles.iter().any(|t| t.kind.is_lane()) {
            return false;
        }
        // Everything the planner skipped was skipped for want of a network.
        self.blocks.skip.clear();
        self.blocks.skip_why = [0; 6];
        self.blocks.open.clear();
        self.blocks.cell = None;
        self.blocks.plan.clear();
        self.blocks.at = 0;
        for _ in 0..64 {
            if self.open_cell_with(true) {
                self.push_story("the town lays its first streets: the houses have been waiting for a road");
                return true;
            }
        }
        false
    }

    fn open_cell_with(&mut self, isolated_ok: bool) -> bool {
        let Some(c) = self.next_cell() else {
            return false;
        };
        if std::env::var("SIM_DEBUG").is_ok() {
            eprintln!("open_cell try {c:?} (open {})", self.blocks.open.len());
        }
        self.grid();
        let why = self.cell_why(c.0, c.1);
        if std::env::var("SIM_DEBUG").is_ok() && why != 0 {
            eprintln!("cell {c:?} rejected: why {why}");
        }
        if why != 0 {
            self.blocks.skip_why[why] += 1;
            self.blocks.skip.insert(c);
            return false;
        }
        // B252 stage B: a planned park opens whole, as one lot. If its ground
        // will not take it (an old lane, a lot, a pit), the plan is dropped and
        // the cell opens as an ordinary block.
        if !isolated_ok {
            if let Some(r) = self.pending_reserve_of(c).filter(|r| self.reserve_due(r)) {
                if self.open_park(r) {
                    return true;
                }
                if std::env::var("SIM_DEBUG").is_ok() {
                    eprintln!("park reserve {r:?} dropped: its ground will not take it");
                }
            }
        }
        let (mut laid, mut undo) = self.lay_cell_streets(c.0, c.1);
        if isolated_ok {
            // The very first block of a street-less town: nothing to join.
            // It must at least have laid a street (a refused lay is no block).
            if !laid.iter().any(|&(x, y)| self.map.at(x, y).kind.is_lane()) {
                self.undo_tiles(undo);
                self.blocks.skip_why[0] += 1;
                self.blocks.skip.insert(c);
                return false;
            }
        } else if !self.reaches_network(&laid) && !self.connect_cell(c.0, c.1, &mut laid, &mut undo) {
            self.undo_tiles(undo);
            self.blocks.skip_why[0] += 1;
            self.blocks.skip.insert(c);
            return false;
        }
        if !isolated_ok && !self.reaches_network(&laid) {
            if std::env::var("SIM_DEBUG").is_ok() {
                eprintln!(
                    "cell {c:?} still isolated after connector: laid {laid:?} parts {:?}",
                    crate::grid::components(&self.map)
                );
            }
            self.undo_tiles(undo);
            self.blocks.skip_why[0] += 1;
            self.blocks.skip.insert(c);
            return false;
        }
        self.blocks.open.insert(c);
        self.blocks.opened += 1;
        self.stats.cells = self.blocks.opened;
        self.plan_cell(c.0, c.1);
        self.blocks.cell = Some(c);
        self.blocks.at = 0;
        let r = self.blocks.rect(c.0, c.1);
        self.events.push(crate::Event {
            time: self.time,
            text: format!("block opened at {},{}", r.sx, r.sy),
        });
        true
    }

    /// The lots a cell is planned to hold, frontage first.
    fn plan_cell(&mut self, i: i32, j: i32) {
        let r = self.blocks.rect(i, j);
        let (w, h) = (r.x1 - r.x0 + 1, r.y1 - r.y0 + 1);
        let cx = r.x0 + w / 2;
        let cy = r.y0 + h / 2;
        let d = self.district_at(cx, cy);
        let era = self.era();
        let green = self.block_green(i, j);
        let mut plan: Vec<PlanLot> = Vec::new();
        let mut push = |x: i32, y: i32, lw: i32, lh: i32, role: Role| {
            plan.push(PlanLot {
                x,
                y,
                w: lw,
                h: lh,
                role,
            })
        };
        match d {
            District::Industrial => {
                // A yard with a few big sheds, kept off the middle of town.
                push(r.x0, r.y0, 3, 3, Role::Work);
                push(r.x1 - 2, r.y0, 3, 3, Role::Work);
                push(r.x0, r.y1 - 2, 3, 3, Role::Green);
                push(r.x1 - 2, r.y1 - 2, 3, 3, Role::Work);
            }
            District::Downtown if era >= Era::City => {
                // A cluster of towers around a small plaza, tallest at the core
                // (B26b item 4): three towers and an office block, so downtown is
                // a place with a skyline, not a field of identical masts.
                // Slender 2x2 towers at the corners of the block, a plaza in the
                // middle: at 1x a tower has to be taller than it is wide to read
                // as a tower (B26b item 4).
                // D189: two towers a block, not three: one side corner (by
                // the block) is a small green, so the cluster has sky and
                // ground between its towers instead of a wall of masts.
                let skip = if map::rng::hash2(i, j, self.map.seed ^ 0x2C0A_7E55) < 0.5 { (6, 0) } else { (0, 6) };
                for (dx, dy) in [(0, 0), (6, 0), (0, 6)] {
                    if (dx, dy) == skip {
                        push(r.x0 + dx, r.y0 + dy, 2, 2, Role::Green);
                    } else {
                        push(r.x0 + dx, r.y0 + dy, 2, 2, Role::High);
                    }
                }
                // D189: on the pocket-park lattice the plaza runs out to the
                // camera-side corner (no office in front of it), so the
                // tower cluster opens onto a square at its foot; elsewhere the
                // corner office is a low podium (`downtown_front`).
                if crate::skyline::pocket_park_cell(i, j) {
                    push(r.x0 + 2, r.y0 + 2, 6, 6, Role::Green);
                } else {
                    push(r.x1 - 1, r.y1 - 1, 2, 2, Role::Mid);
                    push(r.x0 + 2, r.y0 + 2, 4, 4, Role::Green);
                }
            }
            District::Downtown => {
                // Offices: a solid block of 2x2 lots.
                for gy in 0..4 {
                    for gx in 0..4 {
                        push(r.x0 + gx * 2, r.y0 + gy * 2, 2, 2, Role::High);
                    }
                }
            }
            District::Core | District::European if era >= Era::Town => {
                // The old core: a continuous street wall round a courtyard
                // (B26b item 4). 2x2 lots on a 4x4 lattice, the middle four
                // left as a shared garden.
                // D186: a block with no pocket park or belt is an open-fronted
                // U: the row on one camera side is left out, so the yard runs
                // to the street and its trees, benches and people show; the
                // other camera-side arm stays low (`lot_target`).
                let u = green == crate::skyline::BlockGreen::Plain;
                let open_x = self.court_open_x(i, j);
                for gy in 0..4 {
                    for gx in 0..4 {
                        let inner = (gx == 1 || gx == 2) && (gy == 1 || gy == 2);
                        let open = u && ((open_x && gx == 3 && gy > 0) || (!open_x && gy == 3 && gx > 0));
                        if inner || open {
                            continue;
                        }
                        push(r.x0 + gx * 2, r.y0 + gy * 2, 2, 2, Role::Mid);
                    }
                }
                match (u, open_x) {
                    (true, true) => push(r.x0 + 2, r.y0 + 2, 6, 4, Role::Green),
                    (true, false) => push(r.x0 + 2, r.y0 + 2, 4, 6, Role::Green),
                    _ => push(r.x0 + 2, r.y0 + 2, 4, 4, Role::Green),
                }
            }
            District::HighEnd => {
                // Four villas with room for gardens.
                for (dx, dy) in [(0, 0), (5, 0), (0, 5), (5, 5)] {
                    push(r.x0 + dx, r.y0 + dy, 3, 3, Role::Low);
                }
            }
            _ => {
                // Suburbs: no two blocks laid out the same way (D40). The
                // variant comes from the cell's position, so it is stable.
                let v = (self.map.tile_hash(r.sx, r.sy) * 4.0) as u8;
                match v {
                    // A ring of detached houses round a garden.
                    0 => {
                        for gy in 0..3 {
                            for gx in 0..3 {
                                // B252 stage B (D202): no 7 m "park" in the
                                // middle of a ring of houses; the block's park
                                // is the neighbourhood park on the grid.
                                let role = Role::Low;
                                let _ = (gx, gy);
                                push(r.x0 + gx * 3, r.y0 + gy * 3, 2, 2, role);
                            }
                        }
                    }
                    // Two rows of houses with a back lane of gardens between.
                    1 => {
                        for gx in 0..4 {
                            push(r.x0 + gx * 2, r.y0, 2, 2, Role::Low);
                            push(r.x0 + gx * 2, r.y1 - 1, 2, 2, Role::Low);
                        }
                        push(r.x0 + 2, r.y0 + 3, 4, 2, Role::Green);
                    }
                    // Bigger plots with room for trees: the edge of town.
                    2 => {
                        for gy in 0..2 {
                            for gx in 0..2 {
                                let g = self.map.tile_hash(r.x0 + gx * 4, r.y0 + gy * 4);
                                let role = if g > 0.72 { Role::Green } else { Role::Low };
                                push(r.x0 + gx * 4 + 1, r.y0 + gy * 4 + 1, 3, 3, role);
                            }
                        }
                    }
                    // Terraces along two opposite streets.
                    _ => {
                        for gx in 0..4 {
                            push(r.x0 + gx * 2, r.y0, 2, 2, Role::Low);
                            push(r.x0 + gx * 2, r.y1 - 1, 2, 2, Role::Low);
                        }
                        for gx in 0..2 {
                            push(r.x0 + 1 + gx * 4, r.y0 + 3, 2, 2, Role::Mid);
                        }
                    }
                }
            }
        }
        // D177/B194: one block in five (on a lattice, so a green turns up every
        // 4-6 blocks) gives its front corner to a pocket park, at the street
        // corner nearest the viewer: the corner is open from two streets and
        // the buildings behind it show their faces down to the ground. Works
        // yards and downtown (which has its plazas) keep their plans. A green
        // the corner cuts into (a courtyard's yard) keeps the rest of itself.
        // D186: bigger in the mid ring (6x6), and a belt block is all park.
        if green == crate::skyline::BlockGreen::Belt && !matches!(d, District::Industrial | District::Downtown) {
            plan = vec![PlanLot { x: r.x0, y: r.y0, w, h, role: Role::Green }];
        } else if let crate::skyline::BlockGreen::Pocket(sz) = green {
            let (fx, fy, fw, fh) = (r.x0 + w - sz, r.y0 + h - sz, sz, sz);
            let hit = |l: &PlanLot| !(l.x + l.w <= fx || l.y + l.h <= fy || l.x >= fx + fw || l.y >= fy + fh);
            let mut kept: Vec<PlanLot> = Vec::new();
            for l in plan.iter().copied() {
                if !hit(&l) {
                    kept.push(l);
                } else if l.role == Role::Green {
                    // The part above the corner, then the part to its left.
                    if l.y < fy {
                        kept.push(PlanLot { h: fy - l.y, ..l });
                    }
                    if l.x < fx && l.y + l.h > fy {
                        let y0 = l.y.max(fy);
                        kept.push(PlanLot { y: y0, w: fx - l.x, h: l.y + l.h - y0, ..l });
                    }
                }
            }
            plan = kept;
            // The green goes first, so the park is there before the houses.
            plan.insert(0, PlanLot { x: fx, y: fy, w: fw, h: fh, role: Role::Green });
        }
        // B252 stage C (D202, the supervisor's stage-B answer 4): fewer, bigger
        // parks. Near a planned neighbourhood or central park a block keeps
        // one pocket green in three; the others stay the block's open yard.
        // (B256: a D186 green-belt block is all park and stays so.)
        if green != crate::skyline::BlockGreen::Belt && self.park_reserves().iter().any(|pr| pr.within((i, j), POCKET_GREEN_REACH)) {
            plan.retain(|p| p.role != Role::Green || self.map.tile_hash(p.x + 7, p.y + 3) < 0.34);
        }
        self.blocks.plan = plan;
    }

    /// Stake one lot of the open cell. Returns true when something was built.
    pub(crate) fn fill_cell(&mut self) -> bool {
        let Some(_c) = self.blocks.cell else {
            return false;
        };
        let mut tries = 0;
        while self.blocks.at < self.blocks.plan.len() && tries < 4 {
            let p = self.blocks.plan[self.blocks.at];
            self.blocks.at += 1;
            tries += 1;
            let d = self.district_at(p.x, p.y);
            let mut kind = match p.role {
                Role::Green => LotKind::Park,
                Role::Work => LotKind::Industry,
                Role::High => {
                // Towers cluster round the middle of downtown and nowhere else
                // (B26b item 4: no mid-rise boxes out in the fields).
                let c = self.downtown_centre();
                let dist = (p.x - c.0).abs() + (p.y - c.1).abs();
                // D186 (Q2): and only inside the core ring of the height plan;
                // B252: never a tower in front of a big park.
                if dist as f32 <= 0.26 * self.span()
                    && self.skyline_r(p.x + p.w / 2, p.y + p.h / 2) < crate::skyline::CORE_R
                    && !self.in_front_of_big_park(p.x, p.y)
                {
                    LotKind::Tower
                } else {
                    LotKind::Office
                }
            }
                Role::Mid => self.demanded_kind(d),
                Role::Low => {
                    if d == District::HighEnd {
                        LotKind::House
                    } else {
                        self.demanded_kind(d)
                    }
                }
            };
            // A high street is not one repeated building: mix shops into the
            // terrace (D40/D46), and offices among the towers.
            let h = self.map.tile_hash(p.x, p.y);
            if kind == LotKind::Townhouse && h > 0.62 {
                kind = LotKind::Shop;
            } else if kind == LotKind::Townhouse && self.main_street_office(d, h) {
                kind = LotKind::Office;
            } else if kind == LotKind::Tower && h < 0.22 {
                kind = LotKind::Office;
            } else if kind == LotKind::Apartment && h > 0.80 {
                kind = LotKind::Office;
            }
            // D177/B194: flats where the plan is mid-rise, terraces, small
            // shops and houses where it steps down toward the countryside.
            let kind = self.skyline_kind(kind, p.x, p.y, p.w, p.h);
            if self.place_planned(p, kind) {
                return true;
            }
        }
        false
    }

    /// Is the cell being filled full enough to open the next one?
    pub(crate) fn cell_filled(&self) -> bool {
        if self.blocks.cell.is_none() {
            return true;
        }
        if self.blocks.plan.is_empty() {
            return true;
        }
        let done = self.blocks.at as f32 / self.blocks.plan.len() as f32;
        done >= FILL_BEFORE_OPEN
    }

    /// Stake a planned lot, with the block's rules instead of the village's:
    /// lots may touch each other along the street (that is what makes a street
    /// wall) and an inner lot may stand back from the road (back-to-back
    /// terraces). Everything else still holds: level pads, no lot on a street,
    /// no lot on water or a cliff.
    pub(crate) fn place_planned(&mut self, p: PlanLot, kind: LotKind) -> bool {
        let dbg = std::env::var("SIM_DEBUG").is_ok();
        self.blocks.tried += 1;
        if p.x < 2 || p.y < 2 || p.x + p.w > self.map.w - 2 || p.y + p.h > self.map.h - 2 {
            self.blocks.refuse[0] += 1;
            if dbg {
                eprintln!("plan refused {:?}: out of bounds", p);
            }
            return false;
        }
        if kind != LotKind::Cemetery && self.near_cemetery(p.x, p.y, p.w, p.h) {
            self.blocks.refuse[0] += 1;
            if dbg {
                eprintln!("plan refused {:?}: near a cemetery", p);
            }
            return false;
        }
        // Nothing is built on the railway's own ground either (B58d).
        if (p.y..p.y + p.h).any(|y| (p.x..p.x + p.w).any(|x| self.on_rail_ground(x, y))) {
            self.blocks.refuse[0] += 1;
            if dbg {
                eprintln!("plan refused {:?}: on rail ground", p);
            }
            return false;
        }
        // B58c/D73: nothing is built on the airfield — a station hall on a
        // runway is what the review caught.
        if (p.y..p.y + p.h).any(|y| (p.x..p.x + p.w).any(|x| self.on_airfield(x, y))) {
            self.blocks.refuse[0] += 1;
            if dbg {
                eprintln!("plan refused {:?}: on the airfield", p);
            }
            return false;
        }
        // B42f: no building in the belt under the land line (the horizon would
        // cut it). `(p.x, p.y)` is the tile nearest the back of the frame.
        if self.behind_horizon(p.x, p.y) {
            self.blocks.refuse[0] += 1;
            if dbg {
                eprintln!("plan refused {:?}: under the horizon", p);
            }
            return false;
        }
        // B252 stage B: nothing is built on a planned park's ground but the park.
        let keep = if self.blocks.opening_park { Vec::new() } else { self.pending_park_rects() };
        if keep.iter().any(|k| p.x <= k.2 && p.x + p.w - 1 >= k.0 && p.y <= k.3 && p.y + p.h - 1 >= k.1) {
            self.blocks.refuse[3] += 1;
            if dbg {
                eprintln!("plan refused {:?}: a planned park's ground", p);
            }
            return false;
        }
        for y in p.y..p.y + p.h {
            for x in p.x..p.x + p.w {
                let t = self.map.at(x, y);
                if t.kind.is_water() || t.kind.is_lane() || t.kind == Kind::Sidewalk {
                    self.blocks.refuse[1] += 1;
                    if dbg {
                        eprintln!("plan refused {:?}: {:?} at {x},{y}", p, t.kind);
                    }
                    return false;
                }
                if t.relief() > 2 {
                    self.blocks.refuse[2] += 1;
                    if dbg {
                        eprintln!("plan refused {:?}: relief {} at {x},{y}", p, t.relief());
                    }
                    return false;
                }
                if self.lots.iter().any(|l| l.covers(x, y)) {
                    self.blocks.refuse[3] += 1;
                    if dbg {
                        eprintln!("plan refused {:?}: lot at {x},{y}", p);
                    }
                    return false;
                }
                // B49/B49b: ground a technology structure stands on is not
                // built over — a cell tower, a farm panel, a turbine, and the
                // clear margin a wind farm keeps around itself.
                if t.aux & map::AUX_TECH != 0 {
                    self.blocks.refuse[3] += 1;
                    if dbg {
                        eprintln!("plan refused {:?}: technology at {x},{y}", p);
                    }
                    return false;
                }
                if self
                    .tech
                    .turbines
                    .iter()
                    .any(|&(gx, gy)| (gx - x).abs() <= 2 && (gy - y).abs() <= 2)
                {
                    self.blocks.refuse[3] += 1;
                    if dbg {
                        eprintln!("plan refused {:?}: too close to a turbine", p);
                    }
                    return false;
                }
                // A detached building keeps its tile of garden even inside a
                // planned block (D41): only the attached kinds share walls.
                if !kind.urban()
                    && self.lots.iter().any(|l| {
                        x >= l.x - 1 && x < l.x + l.w + 1 && y >= l.y - 1 && y < l.y + l.h + 1
                    })
                {
                    self.blocks.refuse[3] += 1;
                    return false;
                }
            }
        }
        // The pad takes its level from the nearest street, so a lot never sits
        // above its road (B7 item 3).
        let mut level = None;
        let mut front = 0u8;
        for rad in 1..=3 {
            let mut found = None;
            for y in p.y - rad..p.y + p.h + rad {
                for x in p.x - rad..p.x + p.w + rad {
                    let on_edge = x < p.x || x >= p.x + p.w || y < p.y || y >= p.y + p.h;
                    if !on_edge || !self.map.at(x, y).kind.is_lane() {
                        continue;
                    }
                    let l = self.map.at(x, y).min_level();
                    if found.map(|f: u8| l < f).unwrap_or(true) {
                        found = Some(l);
                        front = if x >= p.x + p.w {
                            0
                        } else if y >= p.y + p.h {
                            1
                        } else if x < p.x {
                            2
                        } else {
                            3
                        };
                    }
                }
            }
            if let Some(l) = found {
                level = Some(l);
                break;
            }
        }
        // B66: a plot in a planned block stands on land the streets are on. A
        // pad two tiles off a lane across a canal has frontage and no way to
        // drive to it (islands seed 3: a home on a sand spit, never routed), so
        // the block fills elsewhere instead.
        // Civic ground is exempt (see `Sim::road_reach_ok`): a park or a school
        // has no cars, and on a cramped island the only free ground may be
        // across a strait.
        let civic = matches!(
            kind,
            LotKind::Park | LotKind::Cemetery | LotKind::Hall | LotKind::Landmark(_)
        );
        let founding = self.founding;
        self.reach.ensure(&self.map, founding);
        if !civic && !self.reach.on_network_land(p.x + p.w / 2, p.y + p.h / 2) {
            self.blocks.refuse[3] += 1;
            if dbg {
                eprintln!("plan refused {:?}: off the street network", p);
            }
            return false;
        }
        let level = level.unwrap_or_else(|| {
            let mut l = map::MAX_LEVEL;
            for y in p.y..p.y + p.h {
                for x in p.x..p.x + p.w {
                    l = l.min(self.map.at(x, y).min_level());
                }
            }
            l
        });
        // B138: no building in a pit (see `Sim::bank_over_pad`): the ground the
        // camera looks across stands over the walls of whatever is built here.
        if !matches!(kind, LotKind::Landmark(_)) && self.bank_over_pad(p.x, p.y, p.w, p.h, level) > 0 {
            self.blocks.refuse[3] += 1;
            if dbg {
                eprintln!("plan refused {:?}: in a pit at {p:?}", kind);
            }
            return false;
        }
        // B138: nothing in the lee of a rock landform, which the painter draws
        // over the plot whatever stands there.
        if !matches!(kind, LotKind::Landmark(_)) && self.behind_a_massif(p.x, p.y, p.w, p.h) {
            self.blocks.refuse[3] += 1;
            if dbg {
                eprintln!("plan refused {:?}: behind a massif", p);
            }
            return false;
        }
        // B202: no wall across a neighbour's door, and no door into a wall.
        if self.blocks_a_door(p.x, p.y, p.w, p.h, kind, front) {
            self.blocks.refuse[3] += 1;
            return false;
        }
        // B251: a derelict site a tool is watching go wild.
        if self.nature_held(p.x, p.y, p.w, p.h) {
            return false;
        }
        self.grade_lot(p.x, p.y, p.w, p.h, level);
        let mut rng = self.rng(0x9E00 + (p.x.rem_euclid(997) * 31 + p.y.rem_euclid(997)) as u64);
        let d = self.district_at(p.x, p.y);
        let mut storeys = self.storeys_for(kind, d, p.x, p.y, p.w, p.h);
        if kind == LotKind::Park {
            storeys = 0;
        } else {
            // B99: a block near the land line stays low enough not to be cut.
            storeys = storeys.min(self.headroom_storeys(p.x, p.y).max(2));
            // B252 stage C: and one just in front of a big park stays low.
            if self.in_front_of_big_park(p.x, p.y) {
                storeys = storeys.min(FRONT_OF_PARK_STOREYS);
            }
        }
        self.blocks.stood += 1;
        // B58b item 4: a park's `style` is *what kind of park it is*, chosen so
        // that no two touching parks are the same and only one in four gets a
        // pond. Buildings keep using it as the district style.
        let style = if kind == LotKind::Park {
            self.park_style_for(p.x, p.y, p.w, p.h)
        } else {
            d.style()
        };
        self.lots.push(Lot {
            x: p.x,
            y: p.y,
            w: p.w,
            h: p.h,
            level,
            kind,
            storeys,
            style,
            seed: rng.next_u32(),
            front,
            stage: Stage::Staked,
            stage_end: self.time + HOUSE_SECONDS / 6.0,
            started: self.time,
        });
        self.refront_covered_doors();
        true
    }

    /// The park kind for a new lot (B58b item 4): the size and the map's own
    /// hash suggest one, and a kind already used by a touching park is stepped
    /// past, so a row of greens varies instead of repeating one pond design.
    pub(crate) fn park_style_for(&self, x: i32, y: i32, w: i32, h: i32) -> u8 {
        let hash = self.map.tile_hash(x, y);
        let mut kind = map::park_kind_for(w, h, hash);
        for _ in 0..6 {
            let clash = self.lots.iter().any(|l| {
                l.kind == LotKind::Park
                    && map::ParkKind::of_style(l.style) == kind
                    && l.x - (x + w) < 2
                    && x - (l.x + l.w) < 2
                    && l.y - (y + h) < 2
                    && y - (l.y + l.h) < 2
            });
            if !clash {
                break;
            }
            let mut i = kind.index() + 1;
            if i as usize >= map::ParkKind::ALL.len() {
                i = 0;
            }
            kind = map::ParkKind::ALL[i as usize];
            if kind == map::ParkKind::Pond && w.min(h) < 5 {
                kind = map::ParkKind::Lawn;
            }
        }
        // B252 stage B (D205): a half court (15 x 14 m) is the smallest sports
        // ground there is; a 10 m green is a playground instead.
        if kind == map::ParkKind::Sports && w.min(h) < 4 {
            kind = map::ParkKind::Playground;
        }
        kind.index()
    }

    /// Heights read as a city (B26b item 4): the tallest downtown, mid-rise on
    /// the main street, low houses in the suburbs, works low by the water.
    pub(crate) fn storeys_for(&self, kind: LotKind, _d: District, x: i32, y: i32, w: i32, h: i32) -> u8 {
        let hash = self.map.tile_hash(x, y);
        let s = match kind {
            // D177/B194: terraces, flats and offices follow the skyline plan:
            // tallest at the downtown core, tapering to 2-3 storeys at the
            // edge, ±30 % per lot and never the height of a touching neighbour.
            LotKind::Townhouse | LotKind::Shop | LotKind::Apartment | LotKind::Office => {
                self.skyline_storeys(kind, x, y, w, h)
            }
            LotKind::Tower => {
                // Tallest in the middle of downtown, stepping down outward, and
                // no two neighbours the same height (D40). The radius is a
                // fraction of the world so the wide layout gets a real skyline
                // (B26c item 2).
                let c = self.downtown_centre();
                let dist = ((x - c.0).abs() + (y - c.1).abs()) as f32;
                let span = self.span().max(1.0);
                let lift = ((0.40 - dist / span) * 24.0).max(0.0);
                let s = (10.0 + hash * 8.0 + lift).clamp(10.0, 34.0) as u8;
                // D189: never over its own planned height (a stepped downtown).
                s.min(self.tower_plan_cap(x, y, w, h, crate::forever::tower_cap(self.residents())))
            }
            LotKind::Hall => 4,
            _ => kind.base_storeys().max(1),
        };
        s.max(1)
    }

    /// The middle of the downtown district (its seed point).
    pub fn downtown_centre(&self) -> (i32, i32) {
        for &(p, d) in self.districts.as_ref().map(|v| v.as_slice()).unwrap_or(&[]) {
            if d == District::Downtown {
                return p;
            }
        }
        self.founding
    }

    /// B247: a town's main street has a few small offices among its terraces
    /// and shops from the town era on (an estate agent, a solicitor, the
    /// bank's branch), not only once a downtown opens: an 82x82 town of 120
    /// homes had no office at all by day 45, so nobody worked at a desk and
    /// no office window was lit. One terrace in eight in the old core (the
    /// main street), by the lot's own hash, so it is stable. (The European
    /// quarter too put the big seed-5 city's 17:30 street just under its
    /// B120b bar: offices let out later than the works.)
    pub(crate) fn main_street_office(&self, d: District, h: f32) -> bool {
        self.era() >= Era::Town && d == District::Core && h < 0.125
    }

    /// The old core keeps its organic lanes (D36); the town era fills the gaps
    /// between the cottages along them with terraces, so the main street gets a
    /// continuous 2-4 storey wall (B26b item 4).
    pub(crate) fn densify_core(&mut self) -> bool {
        if self.era() < Era::Town {
            return false;
        }
        let (fx, fy) = self.founding;
        let lanes: Vec<(i32, i32)> = self
            .lane_tiles()
            .into_iter()
            .filter(|&(x, y)| (x - fx).abs() + (y - fy).abs() <= 15)
            .collect();
        if lanes.is_empty() {
            return false;
        }
        let mut rng = self.rng(0x0DA1);
        for _ in 0..20 {
            let &(x, y) = &lanes[rng.usize(lanes.len())];
            let along_x =
                self.map.at(x - 1, y).kind.is_lane() || self.map.at(x + 1, y).kind.is_lane();
            let along = if along_x { (1, 0) } else { (0, 1) };
            let side = if rng.chance(0.5) {
                (-along.1, along.0)
            } else {
                (along.1, -along.0)
            };
            for i in 0..4 {
                for dir in [1, -1] {
                    let step = i * dir;
                    let (px, py) = (
                        x + along.0 * step + side.0 * 2,
                        y + along.1 * step + side.1 * 2,
                    );
                    let d = self.district_at(px, py);
                    let mut kind = self.demanded_kind(d);
                    if kind == LotKind::Townhouse && self.main_street_office(d, self.map.tile_hash(px, py)) {
                        kind = LotKind::Office;
                    }
                    let p = PlanLot {
                        x: px,
                        y: py,
                        w: 2,
                        h: 2,
                        role: Role::Mid,
                    };
                    if self.place_planned(p, kind) {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// Civic extras of the town era: the town hall and its square, a park in
    /// every district (D46), and works on the industrial ground.
    pub(crate) fn try_town_extras(&mut self, _days: f64) -> bool {
        if self.era() >= Era::Town && !self.has_kind(LotKind::Hall) && self.place_hall() {
            return true;
        }
        // B35: the city's landmarks, one at a time, as its era and population
        // reach them.
        // B52: what the voters approved goes up first.
        if self.try_civic_projects() {
            return true;
        }
        if self.try_landmark() {
            return true;
        }
        // B59: the places cars need — filling stations, car parks, the
        // drive-through, and the highway with its interchange.
        if self.try_car_places() {
            return true;
        }
        if self.plan_highway() {
            return true;
        }
        if self.era() >= Era::Town && !self.has_kind(LotKind::Industry) && self.place_industry() {
            return true;
        }
        // D46: a district without a green gets one.
        for d in [
            District::Core,
            District::European,
            District::Suburb,
            District::Downtown,
            District::HighEnd,
            District::Industrial,
        ] {
            let n = self
                .lots
                .iter()
                .filter(|l| l.kind == LotKind::Park && self.district_at(l.x, l.y) == d)
                .count();
            // B252 stage C (D202): a district with a planned neighbourhood or
            // central park in it has its green (its pocket greens were thinned
            // for it); asking for a 6x6 one there searched for a site on every
            // decision and found none (0.37 s of a sim day on seed 7).
            let planned = self.park_reserves().iter().any(|r| {
                let (x0, y0, x1, y1) = self.reserve_rect(r);
                self.district_at((x0 + x1) / 2, (y0 + y1) / 2) == d
            });
            if n == 0 && !planned {
                // A proper town park, not a courtyard: 6x6, so the renderer can
                // put a pond, paths and a ring of trees in it (B26c item 3).
                if let Some(p) = self.free_spot_in(d, 6) {
                    if self.place_planned(
                        PlanLot {
                            x: p.0,
                            y: p.1,
                            w: 6,
                            h: 6,
                            role: Role::Green,
                        },
                        LotKind::Park,
                    ) {
                        self.events.push(crate::Event {
                            time: self.time,
                            text: format!("a park reserved in the {} district", d.name()),
                        });
                        return true;
                    }
                }
            }
        }
        false
    }

    /// Is there a street within `r` tiles of a patch?
    fn road_near(&self, x: i32, y: i32, size: i32, r: i32) -> bool {
        for ty in y - r..y + size + r {
            for tx in x - r..x + size + r {
                if self.map.at(tx, ty).kind.is_lane() {
                    return true;
                }
            }
        }
        false
    }

    /// A free square patch of `size` in a district, searched outward from the
    /// founding (deterministic).
    pub(crate) fn free_spot_in(&self, d: District, size: i32) -> Option<(i32, i32)> {
        let (fx, fy) = self.founding;
        let keep = self.pending_park_rects();
        // B252 stage C: the lots' ground as a grid, built once: asking every
        // lot about every tile of every candidate cost 0.4-0.6 s a sim day on
        // seed 7 once a district's green or an owed park found no site (the
        // same answers, found faster).
        let (mw, mh) = (self.map.w.max(0) as usize, self.map.h.max(0) as usize);
        let mut built = vec![false; mw * mh];
        for l in &self.lots {
            for ty in l.y.max(0)..(l.y + l.h).min(self.map.h) {
                for tx in l.x.max(0)..(l.x + l.w).min(self.map.w) {
                    built[ty as usize * mw + tx as usize] = true;
                }
            }
        }
        let covered = |tx: i32, ty: i32| tx >= 0 && ty >= 0 && (tx as usize) < mw && (ty as usize) < mh && built[ty as usize * mw + tx as usize];
        for ring in 2..36i32 {
            for dy in -ring..=ring {
                for dx in -ring..=ring {
                    if dx.abs() != ring && dy.abs() != ring {
                        continue;
                    }
                    let (x, y) = (fx + dx, fy + dy);
                    if x < 3 || y < 3 || x + size > self.map.w - 3 || y + size > self.map.h - 3 {
                        continue;
                    }
                    if self.district_at(x + size / 2, y + size / 2) != d {
                        continue;
                    }
                    if keep.iter().any(|k| x - 1 <= k.2 && x + size >= k.0 && y - 1 <= k.3 && y + size >= k.1) {
                        continue;
                    }
                    let mut ok = true;
                    for ty in y - 1..y + size + 1 {
                        for tx in x - 1..x + size + 1 {
                            let t = self.map.at(tx, ty);
                            if t.is_water() || t.kind.is_lane() || t.relief() > 1 {
                                ok = false;
                            }
                            if covered(tx, ty) {
                                ok = false;
                            }
                        }
                    }
                    if ok {
                        return Some((x, y));
                    }
                }
            }
        }
        None
    }

    /// The town hall on a square just off the main street (D24, B26b item 4).
    fn place_hall(&mut self) -> bool {
        // On a square off the main street, so the civic heart is on the street
        // (B26b item 4).
        let Some(p) = self
            .free_spot_in(District::Core, 3)
            .filter(|&(x, y)| self.road_near(x, y, 3, 3))
        else {
            return false;
        };
        // The square: a green the hall fronts.
        let sq = (p.0 + 3, p.1);
        self.place_planned(
            PlanLot {
                x: p.0,
                y: p.1,
                w: 3,
                h: 3,
                role: Role::Mid,
            },
            LotKind::Hall,
        ) && self.place_planned(
            PlanLot {
                x: sq.0,
                y: sq.1,
                w: 4,
                h: 4,
                role: Role::Green,
            },
            LotKind::Park,
        )
    }

    /// Works on the industrial ground: the first one appears as soon as the town
    /// reaches it (D38).
    fn place_industry(&mut self) -> bool {
        // Works go where the streets already are (D38): industry on the edge of
        // the built town, not a shed alone in a field.
        let Some(p) = self
            .free_spot_in(District::Industrial, 4)
            .filter(|&(x, y)| self.road_near(x, y, 4, 3))
        else {
            return false;
        };
        self.place_planned(
            PlanLot {
                x: p.0,
                y: p.1,
                w: 4,
                h: 3,
                role: Role::Work,
            },
            LotKind::Industry,
        )
    }
}

impl Blocks {
    /// Which cells are open / skipped (the diagnostic probe).
    pub fn state(&self, i: i32, j: i32) -> u8 {
        if self.open.contains(&(i, j)) {
            1
        } else if self.skip.contains(&(i, j)) {
            2
        } else {
            0
        }
    }
}

/// B252 stage B (D209, D202, D205): parks planned on the grid at real sizes.
impl Sim {
    /// How many blocks the grid has opened.
    pub fn blocks_open(&self) -> usize {
        self.blocks.open.len()
    }

    /// B252 stage C: is this tile in a block just in front of a planned
    /// neighbourhood or central park (see [`ParkReserve::in_front`])?
    pub fn in_front_of_big_park(&self, x: i32, y: i32) -> bool {
        let rs = self.park_reserves();
        if rs.is_empty() {
            return false;
        }
        let c = self.blocks.cell_of(x, y);
        rs.iter().any(|r| r.in_front(c))
    }

    /// The grid's planned parks (none before the grid is aligned, and none on
    /// the small unit-test maps).
    pub fn park_reserves(&self) -> &[ParkReserve] {
        if !self.blocks.ready || self.map.w.min(self.map.h) < PARK_PLAN_MIN_SIDE {
            return &[];
        }
        self.blocks.reserves.get_or_init(|| self.plan_park_reserves())
    }

    /// Plan the parks again (the railway is laid once, at the town era, and
    /// may cross ground planned before it; a park already opened is an open
    /// block and is never planned over).
    pub(crate) fn replan_park_reserves(&mut self) {
        self.blocks.reserves = std::sync::OnceLock::new();
    }

    /// Can this cell ever hold a park: on the map, inside the countryside ring,
    /// in the frame, and dry (cell and its two street lines)? Only things that
    /// do not change as the city grows, so a loaded city plans the same parks.
    fn cell_static_ok(&self, i: i32, j: i32) -> bool {
        let r = self.blocks.rect(i, j);
        let ring = self.countryside_ring();
        if r.sx < ring || r.sy < ring || r.x1 >= self.map.w - ring || r.y1 >= self.map.h - ring {
            return false;
        }
        if self.behind_horizon(r.x0, r.y0) || self.beyond_city_sides((r.x0 + r.x1) / 2, (r.y0 + r.y1) / 2) {
            return false;
        }
        // In the picture: a park is a place to be seen (a planned park cut by
        // the bottom of the frame was the first render's central park).
        // (Ground level, not the terrain's: the plan must not move when a pad
        // is graded.)
        let seen = |x: i32, y: i32| !self.frame_known() || self.in_frame(x, y, 0, 0);
        if !(seen(r.x0, r.y0) && seen(r.x1 + 1, r.y1 + 1) && seen(r.x0, r.y1 + 1) && seen(r.x1 + 1, r.y0)) {
            return false;
        }
        for y in r.sy..=r.y1 {
            for x in r.sx..=r.x1 {
                if self.map.at(x, y).is_water() {
                    return false;
                }
            }
        }
        // Nor across the railway (seed 7: the line crossed the central park's
        // ground and its lot was refused for good). One pass over the line's
        // tiles, not a search of it per tile.
        let inside = |&(x, y): &(i32, i32)| x >= r.sx && x <= r.x1 && y >= r.sy && y <= r.y1;
        if self.rail.line.iter().chain(&self.rail.twin).chain(&self.rail.sidings).any(inside) {
            return false;
        }
        if let Some(sb) = &self.rail.station_build {
            let b = sb.building;
            if sb.platforms.iter().any(|q| inside(&(q.0, q.1))) || sb.forecourt.iter().any(inside) {
                return false;
            }
            if b.x <= r.x1 && b.x + b.w > r.sx && b.y <= r.y1 && b.y + b.h > r.sy {
                return false;
            }
        }
        true
    }

    /// Where the parks go. The central park (on a big map): three blocks by two
    /// (three on the biggest maps) between two avenues, so no avenue runs
    /// through it, as near the founding as the old core allows (it keeps a ring
    /// of one block round the founding cell). The neighbourhood parks: one
    /// block in every four by four, two blocks where no avenue splits them,
    /// never touching another park.
    fn plan_park_reserves(&self) -> Vec<ParkReserve> {
        let (fi, fj) = self.blocks.cell_of(self.founding.0, self.founding.1);
        if std::env::var("B252_PARK_DEBUG").is_ok() {
            let mut rows = Vec::new();
            for j in fj - 6..=fj + 6 {
                let mut row = String::new();
                for i in fi - 6..=fi + 6 {
                    let r = self.blocks.rect(i, j);
                    let seen = |x: i32, y: i32| !self.frame_known() || self.in_frame(x, y, 0, 0);
                    let ch = if (i, j) == (fi, fj) {
                        'F'
                    } else if !(seen(r.x0, r.y0) && seen(r.x1 + 1, r.y1 + 1) && seen(r.x0, r.y1 + 1) && seen(r.x1 + 1, r.y0)) {
                        ' '
                    } else if self.rail.line.iter().any(|&(x, y)| x >= r.sx && x <= r.x1 && y >= r.sy && y <= r.y1) {
                        'R'
                    } else if self.cell_static_ok(i, j) {
                        '.'
                    } else {
                        'x'
                    };
                    row.push(ch);
                }
                rows.push(row);
            }
            eprintln!("B252 park plan at day {:.1} (rail planned {}):\n{}", self.days(), self.rail.planned, rows.join("\n"));
        }
        let side = self.map.w.min(self.map.h);
        let mut out: Vec<ParkReserve> = Vec::new();
        let interior_ok = |i0: i32, n: i32| (1..n).all(|k| !self.blocks.avenue(i0 + k));
        if side >= 110 {
            // The biggest shape that fits in the picture, the nearest of that
            // shape: three blocks by three on the biggest maps, then three by
            // two, then two by two (a wide, short frame shows a narrow band of
            // the map).
            let mut shapes: Vec<(i32, i32)> = Vec::new();
            if side >= 150 {
                shapes.push((3, 3));
            }
            // B252 stage C (the supervisor's stage-B answer 3): two blocks by
            // one when no two by two fits.
            shapes.extend([(3, 2), (2, 3), (2, 2)]);
            // Not on a wet land (marsh, islands: water over 8 % of the map, the
            // static half of `cramped_land`): where a 2x2 does not fit the dry
            // ground is short, and a reserved 2x1 park held the swamp town to a
            // third of the best land's residents at day 30 (2200 against 6849,
            // was 2846 without it).
            let wet = self.map.water_class.iter().filter(|c| **c != 0).count() * 100 >= self.map.water_class.len().max(1) * 8;
            if !wet {
                shapes.extend([(2, 1), (1, 2)]);
            }
            // B252 stage C (answer 1): prefer ground with no downtown in front
            // of it (the towers are downtown; the blocks in front of a park are
            // kept low, which would cut the skyline).
            let downtown_front = |r: &ParkReserve| {
                let mut n = 0;
                for j in r.j0..=r.j0 + r.nj {
                    for i in r.i0..=r.i0 + r.ni {
                        if r.in_front((i, j)) {
                            let c = self.blocks.rect(i, j);
                            if self.district_at((c.x0 + c.x1) / 2, (c.y0 + c.y1) / 2) == District::Downtown {
                                n += 1;
                            }
                        }
                    }
                }
                n
            };
            let mut best: Option<(i32, i32, ParkReserve)> = None;
            for (ni, nj) in shapes {
                let area = ni * nj;
                if best.map(|(ba, _, _)| ba > area).unwrap_or(false) {
                    break;
                }
                for j0 in fj - 6..=fj + 6 {
                    for i0 in fi - 6..=fi + 6 {
                        let r = ParkReserve { i0, j0, ni, nj, central: true };
                        if !interior_ok(i0, ni) || !interior_ok(j0, nj) {
                            continue;
                        }
                        if r.cells().any(|(i, j)| (i - fi).abs() <= 1 && (j - fj).abs() <= 1) {
                            continue;
                        }
                        // Twice the distance from the founding cell to the
                        // park's middle, in cells, and a downtown block in
                        // front counts as twenty cells further.
                        let (ci, cj) = (2 * i0 + ni - 1 - 2 * fi, 2 * j0 + nj - 1 - 2 * fj);
                        let d = ci * ci + cj * cj + 1600 * downtown_front(&r);
                        if best.map(|(ba, bd, _)| ba > area || (ba == area && d >= bd)).unwrap_or(false) {
                            continue;
                        }
                        if r.cells().all(|(i, j)| self.cell_static_ok(i, j)) {
                            best = Some((area, d, r));
                        }
                    }
                }
            }
            if let Some((_, _, r)) = best {
                out.push(r);
            }
        }
        let clear_of = |r: &ParkReserve, out: &[ParkReserve]| {
            out.iter().all(|o| {
                r.i0 > o.i0 + o.ni || o.i0 > r.i0 + r.ni || r.j0 > o.j0 + o.nj || o.j0 > r.j0 + r.nj
            })
        };
        for j in fj - 14..=fj + 14 {
            for i in fi - 14..=fi + 14 {
                if (i - fi).rem_euclid(4) != 2 || (j - fj).rem_euclid(4) != 2 {
                    continue;
                }
                let c = self.blocks.rect(i, j);
                let h = self.map.tile_hash(c.sx, c.sy);
                let mut shapes: Vec<(i32, i32)> = Vec::new();
                if h < 0.35 && interior_ok(i, 2) {
                    shapes.push((2, 1));
                } else if h < 0.70 && interior_ok(j, 2) {
                    shapes.push((1, 2));
                }
                shapes.push((1, 1));
                for (ni, nj) in shapes {
                    let r = ParkReserve { i0: i, j0: j, ni, nj, central: false };
                    if clear_of(&r, &out) && r.cells().all(|(a, b)| self.cell_static_ok(a, b)) {
                        out.push(r);
                        break;
                    }
                }
            }
        }
        out
    }

    /// The tile rectangle (inclusive) a reserve's park takes: its cells and the
    /// street lines between them.
    pub fn reserve_rect(&self, r: &ParkReserve) -> (i32, i32, i32, i32) {
        let a = self.blocks.rect(r.i0, r.j0);
        let b = self.blocks.rect(r.i0 + r.ni - 1, r.j0 + r.nj - 1);
        (a.x0, a.y0, b.x1, b.y1)
    }

    fn reserve_pending(&self, r: &ParkReserve) -> bool {
        !r.cells().any(|c| self.blocks.open.contains(&c))
    }

    /// The planned park, not yet laid out, that holds this cell.
    pub(crate) fn pending_reserve_of(&self, c: (i32, i32)) -> Option<ParkReserve> {
        self.park_reserves().iter().copied().find(|r| r.has(c) && self.reserve_pending(r))
    }

    /// Is the park ready to be laid out? A neighbourhood park opens when the
    /// town reaches it; the central park once the city has
    /// [`CENTRAL_PARK_DUE`] blocks.
    pub(crate) fn reserve_due(&self, r: &ParkReserve) -> bool {
        !r.central || self.blocks.open.len() >= CENTRAL_PARK_DUE
    }

    /// The ground the planned parks keep (inclusive tile rectangles).
    pub(crate) fn pending_park_rects(&self) -> Vec<(i32, i32, i32, i32)> {
        self.park_reserves().iter().filter(|r| self.reserve_pending(r)).map(|r| self.reserve_rect(r)).collect()
    }

    /// Lay a planned park out: the streets round its north and west sides (the
    /// south and east come with the blocks beyond), one park lot over its cells
    /// and the lines between them, every cell open. False (and nothing changed)
    /// when its ground will not take it.
    fn open_park(&mut self, r: ParkReserve) -> bool {
        let dbg = std::env::var("B252_PARK_DEBUG").is_ok();
        if let Some(c) = r.cells().find(|&(i, j)| self.cell_why(i, j) != 0) {
            if dbg {
                eprintln!("B252 park {r:?}: cell {c:?} refused, why {}", self.cell_why(c.0, c.1));
            }
            return false;
        }
        let mut laid: Vec<(i32, i32)> = Vec::new();
        let mut undo: Vec<((i32, i32), Tile)> = Vec::new();
        for i in r.i0..r.i0 + r.ni {
            let (l, u) = self.lay_cell_lines(i, r.j0, true, false);
            laid.extend(l);
            undo.extend(u);
        }
        for j in r.j0..r.j0 + r.nj {
            let (l, u) = self.lay_cell_lines(r.i0, j, false, true);
            laid.extend(l);
            undo.extend(u);
        }
        if !self.reaches_network(&laid) && !self.connect_cell(r.i0, r.j0, &mut laid, &mut undo) {
            undo.reverse();
            self.undo_tiles(undo);
            return false;
        }
        if !self.reaches_network(&laid) {
            undo.reverse();
            self.undo_tiles(undo);
            return false;
        }
        // B252 stage C: and its south and east streets where the ground takes
        // them (dry, off the railway, nothing built there), so the people
        // beyond can walk in from that side. With the north and west only
        // (the rest "came with the blocks beyond"), seed 8's central park was
        // walled off from the homes to its south: 22 of 57 routes to it found
        // no street and those visits were spent out of sight.
        let free = |s: &Self, tiles: &[(i32, i32)]| {
            tiles.iter().all(|&(x, y)| {
                x >= 0 && y >= 0 && x < s.map.w && y < s.map.h
                    && !s.map.at(x, y).is_water()
                    && !s.on_rail_ground(x, y)
                    && !s.lots.iter().any(|l| l.covers(x, y))
            })
        };
        for i in r.i0..r.i0 + r.ni {
            let c = self.blocks.rect(i, r.j0 + r.nj);
            let row: Vec<(i32, i32)> = (0..PITCH).map(|k| (c.sx + k, c.sy)).collect();
            if free(self, &row) {
                let (l, u) = self.lay_cell_lines(i, r.j0 + r.nj, true, false);
                laid.extend(l);
                undo.extend(u);
            }
        }
        for j in r.j0..=r.j0 + r.nj {
            let c = self.blocks.rect(r.i0 + r.ni, j);
            let col: Vec<(i32, i32)> = (0..PITCH).map(|k| (c.sx, c.sy + k)).collect();
            if free(self, &col) {
                let (l, u) = self.lay_cell_lines(r.i0 + r.ni, j, false, true);
                laid.extend(l);
                undo.extend(u);
            }
        }
        let (x0, y0, x1, y1) = self.reserve_rect(&r);
        self.blocks.opening_park = true;
        let ok = self.place_planned(PlanLot { x: x0, y: y0, w: x1 - x0 + 1, h: y1 - y0 + 1, role: Role::Green }, LotKind::Park);
        self.blocks.opening_park = false;
        if dbg {
            eprintln!("B252 park {r:?} at day {:.1}: lot {}", self.days(), if ok { "staked" } else { "refused" });
        }
        if !ok {
            undo.reverse();
            self.undo_tiles(undo);
            return false;
        }
        for c in r.cells() {
            self.blocks.open.insert(c);
            self.blocks.opened += 1;
            let cr = self.blocks.rect(c.0, c.1);
            self.events.push(crate::Event { time: self.time, text: format!("block opened at {},{}", cr.sx, cr.sy) });
        }
        self.stats.cells = self.blocks.opened;
        self.blocks.plan = Vec::new();
        self.blocks.cell = Some((r.i0, r.j0));
        self.blocks.at = 0;
        let size = map::parks::park_size(x1 - x0 + 1, y1 - y0 + 1);
        let (wm, hm) = ((x1 - x0 + 1) as f32 * map::parks::TILE_M, (y1 - y0 + 1) as f32 * map::parks::TILE_M);
        self.events.push(crate::Event {
            time: self.time,
            text: format!("a {} is laid out, {:.0} by {:.0} metres", size.name(), wm, hm),
        });
        true
    }
}

#[cfg(test)]
mod b309_tests {
    use super::*;

    /// B309 r2: a cell whose row is refused (a park across it) still lays its
    /// column from the corner, so the column is never cut off from the row's
    /// corner by a one-tile gap; and a refused row counts nothing as laid.
    #[test]
    fn a_refused_row_leaves_the_column_on_the_corner() {
        let mut s = crate::Sim::new(11, crate::Pace::Month, 71, 71);
        // a cell well inside the map whose lines are open ground
        let (i, j) = (1, 1);
        let r = s.blocks.rect(i, j);
        for k in 0..PITCH {
            for (x, y) in [(r.sx + k, r.sy), (r.sx, r.sy + k)] {
                let mut t = s.map.at(x, y);
                t.kind = Kind::Grass;
                s.map.set(x, y, t);
            }
        }
        // a neighbourhood park over the middle of the row
        s.lots.push(Lot {
            x: r.sx + 3,
            y: r.sy - 3,
            w: 7,
            h: 7,
            level: s.map.at(r.sx + 3, r.sy).min_level(),
            kind: LotKind::Park,
            storeys: 0,
            style: 0,
            seed: 1,
            front: 1,
            stage: crate::Stage::Finished,
            stage_end: 0.0,
            started: 0.0,
        });
        let (laid, _) = s.lay_cell_lines(i, j, true, true);
        assert!(!s.map.at(r.sx + 4, r.sy).kind.is_lane(), "the row is refused across the park");
        assert!(s.map.at(r.sx, r.sy).kind.is_lane(), "the column starts on the corner");
        assert!(s.map.at(r.sx, r.sy + 1).kind.is_lane());
        assert!(laid.iter().all(|&(x, y)| s.map.at(x, y).kind.is_lane()), "only real street counts as laid");
        assert!(!laid.contains(&(r.sx + 4, r.sy)));
    }
}

#[cfg(test)]
mod b309_footbridge_tests {
    use super::*;

    /// B309 r3: a house whose door opens onto a stream gets a footbridge on
    /// its doorstep, once; a door on dry ground is left alone.
    #[test]
    fn a_door_onto_a_stream_gets_a_footbridge() {
        let mut s = crate::Sim::new(11, crate::Pace::Month, 71, 71);
        let house = |x: i32, y: i32| Lot {
            x,
            y,
            w: 2,
            h: 2,
            level: 2,
            kind: LotKind::House,
            storeys: 2,
            style: 0,
            seed: 1,
            front: 1,
            stage: Stage::Finished,
            stage_end: 0.0,
            started: 0.0,
        };
        let (wet, dry) = (house(30, 30), house(40, 30));
        let (wd, dd) = (crate::people::door_tile(&wet), crate::people::door_tile(&dry));
        let mut t = s.map.at(wd.0, wd.1);
        t.kind = Kind::Water;
        t.aux &= !map::AUX_BRIDGE;
        s.map.set(wd.0, wd.1, t);
        let mut t = s.map.at(dd.0, dd.1);
        t.kind = Kind::Grass;
        s.map.set(dd.0, dd.1, t);
        // the street beyond the wet doorstep
        let mut t = s.map.at(wd.0, wd.1 + 1);
        t.kind = Kind::Road;
        s.map.set(wd.0, wd.1 + 1, t);
        // and a third house whose door opens onto water with no street beyond
        let lone = house(50, 30);
        let ld = crate::people::door_tile(&lone);
        for (x, y) in [ld, (ld.0, ld.1 + 1), (ld.0 - 1, ld.1), (ld.0 + 1, ld.1)] {
            let mut t = s.map.at(x, y);
            t.kind = Kind::Water;
            s.map.set(x, y, t);
        }
        s.lots.push(wet);
        s.lots.push(dry);
        s.lots.push(lone);
        assert!(s.lay_door_footbridges() >= 1);
        assert!(s.map.at(ld.0, ld.1).is_water(), "no lone deck where no street goes on");
        assert_eq!(s.map.at(wd.0, wd.1).kind, Kind::Bridge);
        assert!(!s.map.at(wd.0, wd.1).is_water());
        assert_eq!(s.map.at(dd.0, dd.1).kind, Kind::Grass, "a dry doorstep is left alone");
        assert_eq!(s.lay_door_footbridges(), 0, "laid once");
    }
}
