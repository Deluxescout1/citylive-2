//! B251/D207 stage 1+2: living nature — rewilding (succession) and forests as
//! ecosystems.
//!
//! * **Rewilding.** Land the city stops using (a building gone, a plot cleared
//!   and left, a farm field given up) follows the real order of succession,
//!   compressed to the world's life: rubble and bare earth, then weeds and
//!   grass (days), then brambles, shrubs and pioneer saplings (about two
//!   weeks of sim time), then a young wood of pioneer trees (birch, willow,
//!   poplar, pine; acacia on the savanna; cactus and scrub in the desert; the
//!   tundra stays low), and in time a grown wood. The city can always build
//!   over it again: a lot, a lane or a field on a tile simply ends its patch.
//! * **Forests.** Trees seed the open ground at a forest's edge, age
//!   (sapling, young, mature, old), die standing, fall to a log, and the gap
//!   fills again with wildflowers, brambles and new saplings — partly pioneers,
//!   partly the wood's own species. Rates follow the land (a jungle fills in
//!   fast, a desert hardly at all).
//!
//! The model is sparse: only tiles nature has touched carry a [`Cell`]; the
//! generated woods are the baseline every tree that has not been touched yet
//! belongs to. What a cell shows is a **pure function** of its record and the
//! clock ([`look`]), so a save carries the records (v33) and a reload lands in
//! exactly the same place. Random events are hashed from the world seed, the
//! tile and the hour, never drawn from a stream, so two runs agree.
//!
//! Nature never writes the sim's tile overrides: it sets the map's prop (and,
//! for the first days of a rubble patch, its ground) directly and marks the
//! tile changed for the renderer. Anything else that writes the tile wins: a
//! cell whose tile no longer shows what the cell put there is dropped.

use std::collections::BTreeMap;

use map::{Biome, Kind, Prop, TreeSpecies};

use crate::Sim;

/// Seconds in a nature day.
const DAY: f64 = 86400.0;
/// How often the ecosystem runs, in nature seconds: hourly.
pub const NATURE_PERIOD: f64 = 3600.0;
/// Stage 3 (D207 answer 2): nature runs on the world's **real** life clock,
/// not the sim's pace: one real day is this many nature days, so rubble turns
/// to a young wood (nature day ~32-46) inside about three real days and a
/// grown wood inside the world's week, at any pace. Time away (the desktop
/// off) does not count, as it does not count for the world's life.
pub const NATURE_PER_REAL: f64 = 12.0;
/// The most hourly ticks one sim step runs (a long frame or a load).
const MAX_TICKS_PER_STEP: i64 = 24;

/// What started a cell's present life.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Life {
    /// Land the city left: succession from bare ground (`cause` says why).
    Rewild = 0,
    /// A seed from a neighbouring tree took on open ground.
    Seeded = 1,
    /// A tree died: snag, log, gap, regrowth.
    Dying = 2,
}

impl Life {
    fn from_u8(v: u8) -> Life {
        match v {
            1 => Life::Seeded,
            2 => Life::Dying,
            _ => Life::Rewild,
        }
    }
}

/// Why a rewild patch is bare.
pub const CAUSE_DEMOLISHED: u8 = 0;
/// A plot that was cleared or never built (a park, a staked pad): no rubble.
pub const CAUSE_CLEARED: u8 = 1;
/// A farm field given up.
pub const CAUSE_FARM: u8 = 2;
/// Burned ground (stage 3 wildfires): black ash, then fireweed and grass.
pub const CAUSE_BURNED: u8 = 3;
/// A building the wildfire burned out: charred rubble, then the usual order.
pub const CAUSE_BURNT_LOT: u8 = 4;

/// `Prop::Rubble` bits: 0-1 the heap, 2-3 the weeds on it, 4-5 its size (the
/// storeys that fell), 6 charred (a fire took the building).
pub const RUBBLE_CHARRED: u8 = 0x40;
/// `Prop::Snag` / `Prop::Log` charred flag (snag: variant bit 7; log: bit 1).
pub const SNAG_CHARRED: u8 = 0x80;
pub const LOG_CHARRED: u8 = 0x02;

/// The rubble size class for a building of `storeys`.
pub fn size_class(storeys: u8) -> u8 {
    match storeys {
        0..=2 => 0,
        3..=6 => 1,
        _ => 2,
    }
}

/// One tile nature is working on.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Cell {
    /// Sim time the present life began.
    pub since: f64,
    pub life: Life,
    pub cause: u8,
    /// The tree this life is about: the dead tree for [`Life::Dying`], the
    /// parent's (or pioneer) species for [`Life::Seeded`]; for a rewild patch
    /// the pioneer species it grows.
    pub species: TreeSpecies,
    /// The ground the tile had when the life began (restored after the bare
    /// first days of a rubble patch).
    pub base_kind: Kind,
    /// What the cell last put on the map, so a write by anyone else is seen.
    pub shown: Prop,
    pub shown_kind: Kind,
    /// How big the lost building was (rubble heaps): 0 one or two storeys,
    /// 1 three to six, 2 seven or more. Zero for anything else.
    pub size: u8,
}

/// Land the city must leave alone for a while: a burnt or damaged site, a plot
/// cleared in a bust (stage 3 answer 1), or a shot tool's derelict block.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Hold {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    /// Real seconds (the world's life clock) until the city may build again;
    /// infinite for a tool's hold.
    pub until: f64,
}

/// Per-world nature state.
#[derive(Clone, Debug, Default)]
pub struct Nature {
    pub cells: BTreeMap<(i32, i32), Cell>,
    /// What the city covered at the last look (bit 0 a building lot, bit 1 a
    /// field, bit 2 an open or unbuilt lot), and its signature. Derived, not
    /// saved: a load rebuilds it from the city.
    pub(crate) cover: Vec<u8>,
    /// Storeys of the building that covered each tile (derived with `cover`),
    /// so a demolished plot's rubble is as big as what fell.
    pub(crate) cover_h: Vec<u8>,
    pub(crate) cover_sig: u64,
    /// The last nature hour the ecosystem ran (derived from the clock).
    pub(crate) last_hour: Option<i64>,
    /// Counters for the handback and the tests.
    pub stats: NatureStats,
    /// Land the city must leave alone for a while (saved).
    pub holds: Vec<Hold>,
    /// Lots the wildfire burned out this step: their plots rewild from
    /// charred rubble and are held derelict (derived, consumed at once).
    pub(crate) burnt_lots: Vec<(i32, i32, i32, i32)>,
    /// Stage 3: the wildfires.
    pub fire: crate::wildfire::Wildfires,
    /// One-shot story lines (0 = the first plot greening, 1 = the first
    /// young wood on a plot, 2 = the first tree falling).
    pub(crate) told: u8,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NatureStats {
    pub rewilded: u32,
    pub seeded: u32,
    pub died: u32,
    pub dropped: u32,
    pub last_tick_us: u64,
    pub max_tick_us: u64,
}

impl Nature {
    /// Bytes of the derived footprint (for `mem_report`).
    pub fn cover_len(&self) -> usize {
        self.cover.capacity() + self.cover_h.capacity()
    }
}

// --- per-biome rules ---------------------------------------------------------

/// How fast a land's woods spread and turn over (1 = temperate).
fn vigour(b: Biome) -> f32 {
    match b {
        Biome::Tropical | Biome::Bamboo => 1.6,
        Biome::Swamp => 1.25,
        Biome::Temperate | Biome::Islands | Biome::Lagoon => 1.0,
        Biome::Mediterranean | Biome::Volcanic => 0.7,
        Biome::Alpine | Biome::Highlands => 0.6,
        Biome::Savanna => 0.5,
        Biome::Tundra => 0.35,
        Biome::Steppe => 0.3,
        Biome::Desert => 0.15,
    }
}

/// The share of a rewilded patch that ends as trees (the rest stays scrub and
/// grass). The tundra stays low: shrubs, never a wood.
fn wood_share(b: Biome) -> f32 {
    match b {
        Biome::Tropical | Biome::Bamboo => 0.92,
        Biome::Temperate => 0.80,
        Biome::Swamp => 0.72,
        Biome::Islands | Biome::Lagoon => 0.60,
        Biome::Alpine | Biome::Highlands => 0.58,
        Biome::Mediterranean | Biome::Volcanic => 0.48,
        Biome::Savanna => 0.24,
        Biome::Steppe => 0.12,
        Biome::Desert => 0.12,
        Biome::Tundra => 0.0,
    }
}

/// Is this a green land, where a bare plot first shows as dry, disturbed earth?
fn green_land(b: Biome) -> bool {
    !matches!(b, Biome::Desert | Biome::Tundra | Biome::Savanna | Biome::Steppe)
}

/// The pioneer trees that take open ground first, per land (D207: birch,
/// willow, alder (poplar here), pine; acacia on the savanna; cactus in the
/// desert). `wet` = water within two tiles.
pub fn pioneer(b: Biome, wet: bool, r: f32) -> TreeSpecies {
    use TreeSpecies::*;
    match b {
        Biome::Temperate | Biome::Highlands | Biome::Steppe => {
            if wet {
                if r < 0.6 { Willow } else { Birch }
            } else if r < 0.55 {
                Birch
            } else if r < 0.8 {
                Poplar
            } else {
                Pine
            }
        }
        Biome::Alpine | Biome::Tundra => {
            if r < 0.5 { Birch } else if r < 0.8 { Pine } else { Spruce }
        }
        Biome::Swamp => {
            if wet && r < 0.5 { BaldCypress } else if r < 0.75 { Willow } else { Birch }
        }
        Biome::Tropical | Biome::Bamboo => {
            if wet && r < 0.4 { Mangrove } else if r < 0.6 { Palm } else { Flamboyant }
        }
        Biome::Islands | Biome::Lagoon => {
            if r < 0.6 { Palm } else { FanPalm }
        }
        Biome::Savanna => Acacia,
        Biome::Desert => {
            if wet { Palm } else if r < 0.75 { Cactus } else { Joshua }
        }
        Biome::Mediterranean => {
            if r < 0.5 { Pine } else if r < 0.8 { Olive } else { Cypress }
        }
        Biome::Volcanic => {
            if r < 0.7 { Pine } else { Birch }
        }
    }
}

// --- hashing -----------------------------------------------------------------

pub(crate) fn mix(mut h: u64) -> u64 {
    h ^= h >> 33;
    h = h.wrapping_mul(0xff51_afd7_ed55_8ccd);
    h ^= h >> 33;
    h = h.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
    h ^ (h >> 33)
}

/// A stable 0..1 value from the world seed, a tile and a tag.
pub(crate) fn hash01(seed: u64, x: i32, y: i32, tag: u64) -> f32 {
    let h = mix(seed ^ (x as u32 as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ (y as u32 as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F)
        ^ tag.wrapping_mul(0x1656_67B1_9E37_79F9));
    (h >> 40) as f32 / (1u64 << 24) as f32
}

/// Ground that stays open: wet hollows, thin soil, grazed glades. A smooth
/// field on a five-tile scale, so the clearings are areas, not single tiles;
/// about a third of the open ground never takes a seed, which keeps the woods
/// from closing every glade over a world's life.
pub fn stays_open(seed: u64, x: i32, y: i32) -> bool {
    const S: f32 = 5.0;
    let (fx, fy) = (x as f32 / S, y as f32 / S);
    let (ix, iy) = (fx.floor() as i32, fy.floor() as i32);
    let (tx, ty) = (fx - ix as f32, fy - iy as f32);
    let (sx, sy) = (tx * tx * (3.0 - 2.0 * tx), ty * ty * (3.0 - 2.0 * ty));
    let c = |i: i32, j: i32| hash01(seed, i, j, 0xC0);
    let a = c(ix, iy) + (c(ix + 1, iy) - c(ix, iy)) * sx;
    let b = c(ix, iy + 1) + (c(ix + 1, iy + 1) - c(ix, iy + 1)) * sx;
    a + (b - a) * sy < 0.36
}

// --- what a cell shows -------------------------------------------------------

/// What a cell shows at `now`: the prop and the ground. Pure: the same record
/// and clock always give the same picture.
pub fn look(seed: u64, biome: Biome, x: i32, y: i32, c: &Cell, now: f64) -> (Prop, Kind) {
    let a = ((now - c.since) / DAY).max(0.0) as f32;
    // Each tile keeps its own pace, so a patch never changes all at once.
    let j = hash01(seed, x, y, 0xA1);
    let r = hash01(seed, x, y, 0xA2);
    let pick = hash01(seed, x, y, 0xA3);
    let variant = (hash01(seed, x, y, 0xA4) * 8.0) as u8;
    let v4 = (hash01(seed, x, y, 0xA5) * 4.0) as u8;
    let grow = vigour(biome).clamp(0.5, 1.4);
    let a = a * grow;
    match c.life {
        Life::Rewild => rewild_look(biome, c, a, j, r, pick, variant, v4),
        Life::Seeded => {
            let p = if a < 14.0 + j * 6.0 {
                Prop::Sapling { species: c.species, variant }
            } else if a < 48.0 + j * 14.0 {
                Prop::Tree { species: c.species, size: 0, variant }
            } else {
                Prop::Tree { species: c.species, size: 1, variant }
            };
            (p, c.base_kind)
        }
        Life::Dying if c.cause == CAUSE_BURNED => {
            // A tree the fire killed: a charred snag that stands a long while
            // in the ash, falls to a black log, and the gap greens from
            // fireweed and grass to the pioneers (birch, aspen, pine).
            let regrow = if hash01(seed, x, y, 0xA6 ^ c.since.to_bits()) < 0.35 {
                c.species
            } else {
                pioneer(biome, false, pick)
            };
            let bare = if a < 5.0 + j * 2.0 { Kind::DryGrass } else { c.base_kind };
            let base = if matches!(c.base_kind, Kind::Grass | Kind::Meadow | Kind::Upland) { bare } else { c.base_kind };
            let p = if a < 22.0 + j * 10.0 {
                Prop::Snag { species: c.species, variant: (variant & 0x7F) | SNAG_CHARRED }
            } else if a < 36.0 + j * 8.0 {
                Prop::Log((v4 % 2) | LOG_CHARRED)
            } else if a < 46.0 + j * 6.0 {
                if pick < 0.6 { Prop::Scrub(v4 & 3) } else { Prop::Scrub((v4 & 3) | 1 << 2) }
            } else if a < 62.0 + j * 8.0 {
                Prop::Sapling { species: regrow, variant }
            } else if a < 100.0 + j * 16.0 {
                Prop::Tree { species: regrow, size: 0, variant }
            } else {
                Prop::Tree { species: regrow, size: 1, variant }
            };
            (p, base)
        }
        Life::Dying => {
            // The gap's new tree: half the time the wood's own species, half a
            // pioneer that likes the light.
            let regrow = if hash01(seed, x, y, 0xA6 ^ c.since.to_bits()) < 0.5 {
                c.species
            } else {
                pioneer(biome, false, pick)
            };
            // A snag stands long enough to be seen (stage 2 review: snags
            // and logs were hard to find).
            let p = if a < 14.0 + j * 6.0 {
                Prop::Snag { species: c.species, variant: variant & 0x7F }
            } else if a < 32.0 + j * 8.0 {
                Prop::Log(v4 % 2)
            } else if a < 40.0 + j * 6.0 {
                if pick < 0.5 { Prop::Meadow(v4) } else { Prop::Scrub((v4 & 3) | 2 << 2) }
            } else if a < 56.0 + j * 8.0 {
                Prop::Sapling { species: regrow, variant }
            } else if a < 94.0 + j * 16.0 {
                Prop::Tree { species: regrow, size: 0, variant }
            } else {
                Prop::Tree { species: regrow, size: 1, variant }
            };
            (p, c.base_kind)
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn rewild_look(biome: Biome, c: &Cell, a: f32, j: f32, r: f32, pick: f32, variant: u8, v4: u8) -> (Prop, Kind) {
    let a = if c.cause == CAUSE_BURNED {
        // Burned ground: black ash for a day or so, the first green shoots,
        // then fireweed (the plant of burnt land) and on into the usual order.
        let burnt_kind = if matches!(c.base_kind, Kind::Grass | Kind::Meadow | Kind::Upland) { Kind::DryGrass } else { c.base_kind };
        // Bits 4-7: the wind octant the fire ran with (1..=8, 0 = none).
        let burnt = |stage: u8| Prop::Burnt((v4 & 3) | stage << 2 | (c.size.min(8) << 4));
        if a < 1.5 + j {
            return (burnt(0), burnt_kind);
        }
        if a < 3.5 + j * 1.5 {
            return (burnt(1), burnt_kind);
        }
        if a < 6.0 + j * 2.0 {
            // Grass comes back first on the savanna and the steppe.
            let grassland = matches!(biome, Biome::Savanna | Biome::Steppe);
            let p = if grassland && pick < 0.6 { Prop::TallGrass(v4 % 3) } else if pick < 0.55 { burnt(2) } else { Prop::Scrub(v4 & 3) };
            return (p, c.base_kind);
        }
        // From here the plot follows the order of any bare ground, a few days on.
        a - 4.0
    } else {
        a
    };
    let demolished = c.cause == CAUSE_DEMOLISHED || c.cause == CAUSE_BURNT_LOT;
    let bare_kind = if green_land(biome) && matches!(c.base_kind, Kind::Grass | Kind::Meadow | Kind::Upland) {
        Kind::DryGrass
    } else {
        c.base_kind
    };
    let tree_tile = r < wood_share(biome);
    let low_land = matches!(biome, Biome::Tundra);
    let dry_land = matches!(biome, Biome::Desert);
    // Rubble stays on most of a demolished plot, and the weeds climb it. The
    // heaps are as big as what fell; a burnt-out building's are black.
    let charred = if c.cause == CAUSE_BURNT_LOT { RUBBLE_CHARRED } else { 0 };
    // A burned cell's `size` is the fire's wind octant, not a heap.
    let heap = if c.cause == CAUSE_BURNED { 0 } else { c.size.min(2) };
    let rubble = |green: u8| Prop::Rubble((v4 & 3) | (green.min(3) << 2) | (heap << 4) | charred);
    // Big heaps of a tall building hold on longer before the weeds hide them.
    let a = a / (1.0 + 0.25 * heap as f32);
    // Day 0-2: rubble and bare earth.
    if a < 2.0 + j * 1.5 {
        let p = if demolished && pick < 0.78 {
            rubble(0)
        } else if demolished && pick < 0.9 {
            Prop::Stone(v4)
        } else {
            Prop::None
        };
        return (p, bare_kind);
    }
    // Overgrowth: weeds (0) .. thicket (3) over most of the tile.
    let scrub = |stage: u8| Prop::Scrub((v4 & 3) | (stage.min(3) << 2));
    // Day 2-6: weeds on the disturbed ground (fireweed, dock, ragwort).
    if a < 6.0 + j * 2.0 {
        let p = if demolished && pick < 0.62 {
            rubble(1 + (a > 4.0) as u8)
        } else if dry_land {
            if pick < 0.8 { Prop::Stone(v4) } else { Prop::None }
        } else if pick < 0.9 {
            scrub(0)
        } else {
            Prop::TallGrass(v4 % 3)
        };
        let k = if a > 4.0 + j * 2.0 { c.base_kind } else { bare_kind };
        return (p, k);
    }
    // Day 6-12: tall weeds and grass; the rubble is mostly green.
    if a < 12.0 + j * 3.0 {
        let p = if demolished && pick < 0.38 {
            rubble(3)
        } else if dry_land {
            if pick < 0.5 { Prop::TallGrass(v4 % 3) } else { Prop::Stone(v4) }
        } else if pick < 0.75 {
            scrub(1)
        } else {
            scrub(0)
        };
        return (p, c.base_kind);
    }
    // Day 12-26: brambles, shrubs and the first pioneer saplings.
    if a < 26.0 + j * 8.0 || low_land {
        let p = if tree_tile && a > 15.0 + j * 18.0 {
            Prop::Sapling { species: c.species, variant }
        } else if low_land {
            // The tundra stays at this: dwarf willow and heath.
            if pick < 0.5 { Prop::Bush(v4 % 2) } else { scrub(1) }
        } else if dry_land {
            if pick < 0.4 { Prop::Bush(v4 % 2) } else { Prop::TallGrass(v4 % 3) }
        } else if pick < 0.6 {
            scrub(2)
        } else {
            scrub(1)
        };
        return (p, c.base_kind);
    }
    // Day 26+: a young wood of pioneers over a thicket, growing into a wood.
    let p = if tree_tile && a < 15.0 + j * 18.0 {
        // Not every tree is up yet: the thicket holds the rest.
        scrub(3)
    } else if tree_tile {
        if a < 32.0 + j * 14.0 {
            Prop::Sapling { species: c.species, variant }
        } else if a < 78.0 + j * 30.0 {
            Prop::Tree { species: c.species, size: 0, variant }
        } else {
            Prop::Tree { species: c.species, size: 1, variant }
        }
    } else if dry_land {
        if pick < 0.5 { Prop::Bush(v4 % 2) } else { Prop::TallGrass(v4 % 3) }
    } else if pick < 0.7 {
        scrub(3)
    } else {
        scrub(2)
    };
    (p, c.base_kind)
}

/// Is the cell's tree grown (so it can die, and so it seeds the ground)?
fn mature(c: &Cell, now: f64) -> bool {
    let a = (now - c.since) / DAY;
    match c.life {
        Life::Rewild => a > 90.0,
        Life::Seeded => a > 60.0,
        Life::Dying => a > 110.0,
    }
}

// --- the sim side ------------------------------------------------------------

impl Sim {
    /// The nature clock (seconds): the world's real life clock, sped up
    /// [`NATURE_PER_REAL`] times (stage 3 answer 2).
    pub fn nature_now(&self) -> f64 {
        self.ending.real_secs * NATURE_PER_REAL
    }

    /// B251: run nature for this step. The city's footprint is compared every
    /// step (cheap: a signature over the lots and fields), so land the city
    /// lets go of is caught the moment it happens; the ecosystem itself runs
    /// once per nature hour (five real minutes), and the wildfires on their
    /// own real-time tick.
    pub(crate) fn nature_step(&mut self) {
        let sig = self.nature_cover_sig();
        if sig != self.nature.cover_sig || self.nature.cover.len() != (self.map.w * self.map.h) as usize {
            let (cover, cover_h) = self.nature_cover();
            if self.nature.cover.len() == cover.len() && !self.ending_underway() {
                self.nature_bare(&cover);
            }
            self.nature.cover = cover;
            self.nature.cover_h = cover_h;
            self.nature.cover_sig = sig;
        }
        self.nature.burnt_lots.clear();
        let hour = (self.nature_now() / NATURE_PERIOD).floor() as i64;
        let mut last = self.nature.last_hour.unwrap_or(hour);
        let t0 = std::time::Instant::now();
        let mut ran = 0;
        while last < hour && ran < MAX_TICKS_PER_STEP {
            last += 1;
            ran += 1;
            if !self.ending_underway() {
                self.nature_tick(last);
            }
        }
        // A long gap (a load, a stalled frame) skips ahead rather than
        // replaying every hour in one step.
        self.nature.last_hour = Some(hour.max(last));
        if ran > 0 {
            let us = t0.elapsed().as_micros() as u64;
            self.nature.stats.last_tick_us = us;
            self.nature.stats.max_tick_us = self.nature.stats.max_tick_us.max(us);
        }
        // Holds run out on the world's real clock.
        let rt = self.ending.real_secs;
        self.nature.holds.retain(|h| h.until > rt);
        self.wildfire_step();
    }

    fn nature_cover_sig(&self) -> u64 {
        let mut h: u64 = 0x5eed_0f_11fe;
        for l in &self.lots {
            h = mix(h ^ ((l.x as u32 as u64) | (l.y as u32 as u64) << 32));
            h = mix(h ^ ((l.w as u64) | (l.h as u64) << 16 | (crate::lot_kind_code(l.kind) as u64) << 32 | (l.stage as u64) << 40));
        }
        h = mix(h ^ 0xF1E1D);
        for f in &self.fields {
            h = mix(h ^ ((f.x as u32 as u64) | (f.y as u32 as u64) << 32));
            h = mix(h ^ ((f.w as u64) | (f.h as u64) << 16));
        }
        h
    }

    /// What the city covers: bit 0 a building lot, bit 1 a field, bit 2 an
    /// open or unbuilt lot; and the storeys of the building on each tile.
    pub(crate) fn nature_cover(&self) -> (Vec<u8>, Vec<u8>) {
        let (w, h) = (self.map.w, self.map.h);
        let mut cover = vec![0u8; (w * h) as usize];
        let mut cover_h = vec![0u8; (w * h) as usize];
        let mut paint = |x0: i32, y0: i32, lw: i32, lh: i32, bit: u8, storeys: u8| {
            for y in y0.max(0)..(y0 + lh).min(h) {
                for x in x0.max(0)..(x0 + lw).min(w) {
                    let i = (y * w + x) as usize;
                    cover[i] |= bit;
                    cover_h[i] = cover_h[i].max(storeys);
                }
            }
        };
        for l in &self.lots {
            let open = matches!(
                l.kind,
                crate::LotKind::Park | crate::LotKind::Cemetery | crate::LotKind::CarPark
            ) || l.stage < crate::Stage::Framing;
            paint(l.x, l.y, l.w, l.h, if open { 4 } else { 1 }, if open { 0 } else { l.storeys.max(1) });
        }
        for f in &self.fields {
            paint(f.x, f.y, f.w, f.h, 2, 0);
        }
        (cover, cover_h)
    }

    /// Can nature hold this tile at all? Not a lane, pavement, water, field,
    /// bridge, rail ground or airfield, and not under a lot.
    pub(crate) fn nature_ground_ok(&self, x: i32, y: i32, cover: &[u8]) -> bool {
        if !self.map.in_bounds(x, y) {
            return false;
        }
        if cover.get((y * self.map.w + x) as usize).copied().unwrap_or(0) != 0 {
            return false;
        }
        let t = self.map.at(x, y);
        if t.is_water() || t.kind.is_worked() || matches!(t.kind, Kind::Rock) {
            return false;
        }
        !(self.on_rail_ground(x, y) || self.on_airfield(x, y))
    }

    /// The city let go of these tiles: start their succession.
    pub(crate) fn nature_bare(&mut self, cover: &[u8]) {
        let w = self.map.w;
        let biome = self.map.biome;
        let now = self.nature_now();
        let burnt = std::mem::take(&mut self.nature.burnt_lots);
        let in_burnt = |x: i32, y: i32| burnt.iter().any(|&(bx, by, bw, bh)| x >= bx && y >= by && x < bx + bw && y < by + bh);
        let mut fresh: Vec<(i32, i32)> = Vec::new();
        for i in 0..cover.len() {
            let before = self.nature.cover[i];
            if before == 0 || cover[i] != 0 {
                continue;
            }
            let (x, y) = (i as i32 % w, i as i32 / w);
            if !self.nature_ground_ok(x, y, cover) {
                continue;
            }
            let t = self.map.at(x, y);
            let cause = if before & 1 != 0 && in_burnt(x, y) {
                CAUSE_BURNT_LOT
            } else if before & 1 != 0 {
                CAUSE_DEMOLISHED
            } else if before & 2 != 0 {
                CAUSE_FARM
            } else {
                CAUSE_CLEARED
            };
            let size = if before & 1 != 0 {
                size_class(self.nature.cover_h.get(i).copied().unwrap_or(1))
            } else {
                0
            };
            let wet = self.nature_wet(x, y);
            let species = pioneer(biome, wet, hash01(self.seed, x, y, 0xB1));
            self.nature.cells.insert(
                (x, y),
                Cell { since: now, life: Life::Rewild, cause, species, base_kind: t.kind, shown: t.prop, shown_kind: t.kind, size },
            );
            fresh.push((x, y));
        }
        if fresh.is_empty() {
            return;
        }
        self.nature.stats.rewilded += fresh.len() as u32;
        // Stage 3 answer 1: a burnt-out site, and a plot cleared while the
        // economy is in a bust, stays derelict for a few real days (seeded),
        // so the wild is seen taking land back in the middle of town.
        let bust = self.civics.mood < crate::civics::SLUMP_BELOW;
        let rt = self.ending.real_secs;
        let mut regions: Vec<(i32, i32, i32, i32)> = burnt.clone();
        if bust {
            for &(x, y) in &fresh {
                if self.nature.cells.get(&(x, y)).is_some_and(|c| c.cause == CAUSE_DEMOLISHED) {
                    regions.push((x, y, 1, 1));
                }
            }
        }
        for (x, y, rw, rh) in merge_boxes(regions) {
            let days = 2.0 + 3.0 * hash01(self.seed, x, y, 0xD3 ^ rt.to_bits()) as f64;
            self.nature.holds.push(Hold { x, y, w: rw, h: rh, until: rt + days * DAY });
        }
        // Show the bare ground at once (the hourly tick keeps it moving).
        for k in fresh {
            self.nature_apply(k, cover);
        }
    }

    pub(crate) fn nature_wet(&self, x: i32, y: i32) -> bool {
        (-2..=2).any(|dy| (-2..=2).any(|dx| self.map.in_bounds(x + dx, y + dy) && self.map.at(x + dx, y + dy).is_water()))
    }

    /// Is the tile far enough from the town for the wild to act on its own
    /// (no lane, pavement or lot within two tiles)? Forest edges do not creep
    /// into gardens and verges; rewilding plots are the town's own business.
    pub(crate) fn nature_wild(&self, x: i32, y: i32, cover: &[u8]) -> bool {
        let w = self.map.w;
        for dy in -2..=2 {
            for dx in -2..=2 {
                let (nx, ny) = (x + dx, y + dy);
                if !self.map.in_bounds(nx, ny) {
                    continue;
                }
                if cover[(ny * w + nx) as usize] & 5 != 0 {
                    return false;
                }
                let k = self.map.at(nx, ny).kind;
                if k.is_lane() || k == Kind::Sidewalk {
                    return false;
                }
            }
        }
        true
    }

    /// Put one cell's present look on the map, or drop it if the tile is no
    /// longer nature's.
    /// Mark the eight tiles round `(x, y)` changed (they draw part of its look).
    pub(crate) fn mark_ring(&mut self, x: i32, y: i32) {
        for (dx, dy) in [(-1, -1), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)] {
            if self.map.in_bounds(x + dx, y + dy) {
                self.mark_changed(x + dx, y + dy);
            }
        }
    }

    pub(crate) fn nature_apply(&mut self, k: (i32, i32), cover: &[u8]) -> bool {
        let Some(c) = self.nature.cells.get(&k).copied() else {
            return false;
        };
        let (x, y) = k;
        let t = self.map.at(x, y);
        if !self.nature_ground_ok(x, y, cover) || t.prop != c.shown || t.kind != c.shown_kind {
            self.nature.cells.remove(&k);
            self.nature.stats.dropped += 1;
            return false;
        }
        // A tile on fire keeps its fuel's look until the fire has passed.
        if self.nature.fire.burning.contains_key(&k) {
            return true;
        }
        let (p, kind) = look(self.seed, self.map.biome, x, y, &c, self.nature_now());
        if p != t.prop || kind != t.kind {
            let mut nt = t;
            nt.prop = p;
            nt.kind = kind;
            self.map.set(x, y, nt);
            self.mark_changed(x, y);
            // A burn scar's edge is drawn across the tile line (its neighbours
            // paint their side of it), so they repaint when it moves.
            if matches!(p, Prop::Burnt(_)) != matches!(t.prop, Prop::Burnt(_)) {
                self.mark_ring(x, y);
            }
            if let Some(cm) = self.nature.cells.get_mut(&k) {
                cm.shown = p;
                cm.shown_kind = kind;
            }
        }
        true
    }

    /// One nature hour: seeds at the woods' edges, trees dying, and every
    /// cell brought up to date.
    fn nature_tick(&mut self, hour: i64) {
        let cover = std::mem::take(&mut self.nature.cover);
        if cover.len() != (self.map.w * self.map.h) as usize {
            self.nature.cover = cover;
            return;
        }
        let now = hour as f64 * NATURE_PERIOD;
        let biome = self.map.biome;
        let (w, h) = (self.map.w, self.map.h);
        let hour = hour as u64;
        let vig = vigour(biome);
        // Sample a slice of the map each hour. Per tree per nature day this
        // gives about 24 * SAMPLE spread tries and a death chance of
        // 24 * SAMPLE * P_DIE.
        const SAMPLE: f32 = 1.0 / 96.0;
        const P_SPREAD: f32 = 0.16;
        const P_DIE: f32 = 0.0035;
        let n = ((w * h) as f32 * SAMPLE) as u64;
        let mut births: Vec<((i32, i32), Cell)> = Vec::new();
        let mut deaths: Vec<((i32, i32), Cell)> = Vec::new();
        for i in 0..n {
            let hh = mix(self.seed ^ hour.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ i.wrapping_mul(0xD6E8_FEB8_6659_FD93));
            let x = (hh % w as u64) as i32;
            let y = ((hh >> 20) % h as u64) as i32;
            let t = self.map.at(x, y);
            let Prop::Tree { species, .. } = t.prop else {
                continue;
            };
            if self.nature.fire.burning.contains_key(&(x, y)) {
                continue;
            }
            let cell = self.nature.cells.get(&(x, y)).copied();
            if let Some(c) = cell {
                if !mature(&c, now) {
                    continue;
                }
            }
            if !self.nature_wild(x, y, &cover) {
                continue;
            }
            let u = ((hh >> 40) & 0xFFFF) as f32 / 65535.0;
            // Death: older trees go sooner; a generated tree is of unknown age.
            let age_k = match cell {
                Some(c) => (((now - c.since) / DAY) as f32 / 150.0).clamp(0.3, 2.0),
                None => 1.0,
            };
            // Stage 2 review: deaths in a closed wood hide under the crowns, so
            // the turnover leans to the edges and glades, where trees standing
            // in the open take the wind and the drought, and a snag is seen.
            let open = [(-1, -1), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)]
                .iter()
                .filter(|(dx, dy)| !self.map.at(x + dx, y + dy).prop.is_tree())
                .count();
            let edge_k = if open >= 3 { 2.6 } else if open == 0 { 0.3 } else { 1.0 };
            if u < P_DIE * vig.max(0.4) * age_k * edge_k {
                deaths.push((
                    (x, y),
                    Cell { since: now, life: Life::Dying, cause: 0, species, base_kind: t.kind, shown: t.prop, shown_kind: t.kind, size: 0 },
                ));
                continue;
            }
            // Spread: a seed lands one or two tiles away.
            let v = ((hh >> 8) & 0xFFF) as f32 / 4095.0;
            if v > P_SPREAD * vig {
                continue;
            }
            let dir = (hh >> 56) as i32;
            let (dx, dy) = [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (-1, -1), (1, -1), (-1, 1), (2, 0), (-2, 0), (0, 2), (0, -2)]
                [(dir % 12) as usize];
            let (tx, ty) = (x + dx, y + dy);
            if !self.nature_ground_ok(tx, ty, &cover) || !self.nature_wild(tx, ty, &cover) {
                continue;
            }
            let tt = self.map.at(tx, ty);
            if !matches!(tt.kind, Kind::Grass | Kind::Meadow | Kind::Upland | Kind::DryGrass | Kind::Sand)
                || !matches!(tt.prop, Prop::None | Prop::Meadow(_) | Prop::TallGrass(_) | Prop::Bush(_) | Prop::Scrub(_))
                || self.nature.cells.contains_key(&(tx, ty))
                || (tt.kind == Kind::Sand && !matches!(biome, Biome::Desert | Biome::Islands | Biome::Lagoon))
                || tt.relief() >= 3
                || stays_open(self.seed, tx, ty)
            {
                continue;
            }
            // A crowded seedbed fails: at least one free side keeps glades open.
            let around = [(1, 0), (-1, 0), (0, 1), (0, -1)]
                .iter()
                .filter(|(ax, ay)| self.map.at(tx + ax, ty + ay).prop.is_tree())
                .count();
            if around >= 4 {
                continue;
            }
            let wet = self.nature_wet(tx, ty);
            let r = hash01(self.seed, tx, ty, 0xB2 ^ hour);
            let sp = if r < 0.65 { species } else { pioneer(biome, wet, hash01(self.seed, tx, ty, 0xB3)) };
            births.push((
                (tx, ty),
                Cell { since: now, life: Life::Seeded, cause: 0, species: sp, base_kind: tt.kind, shown: tt.prop, shown_kind: tt.kind, size: 0 },
            ));
        }
        let fell = !deaths.is_empty();
        self.nature.stats.died += deaths.len() as u32;
        for (k, c) in deaths {
            self.nature.cells.insert(k, c);
        }
        for (k, c) in births {
            if self.nature.cells.contains_key(&k) {
                continue;
            }
            self.nature.cells.insert(k, c);
            self.nature.stats.seeded += 1;
        }
        // Bring every cell up to date.
        let keys: Vec<(i32, i32)> = self.nature.cells.keys().copied().collect();
        for k in keys {
            self.nature_apply(k, &cover);
        }
        self.nature.cover = cover;
        self.nature_story(fell);
    }

    fn nature_story(&mut self, fell: bool) {
        let now = self.nature_now();
        let mut greening = false;
        let mut wood = false;
        let mut shoots = false;
        for c in self.nature.cells.values() {
            let a = (now - c.since) / DAY;
            if c.life == Life::Rewild && c.cause == CAUSE_DEMOLISHED {
                greening |= a > 4.0;
                wood |= matches!(c.shown, Prop::Sapling { .. } | Prop::Tree { .. });
            }
            if c.life == Life::Rewild && c.cause == CAUSE_BURNED {
                shoots |= a > 6.0;
            }
        }
        if greening && self.nature.told & 1 == 0 {
            self.nature.told |= 1;
            self.push_story("weeds are coming up through the rubble of a demolished plot");
        }
        if wood && self.nature.told & 2 == 0 {
            self.nature.told |= 2;
            self.push_story("birch saplings stand where a building used to be: the wild is taking the plot back");
        }
        if fell && self.nature.told & 4 == 0 {
            self.nature.told |= 4;
            self.push_story("an old tree has died in the woods; its trunk stands grey among the green");
        }
        if shoots && self.nature.told & 8 == 0 {
            self.nature.told |= 8;
            self.push_story_t(
                crate::chronicle::Topic::Fire,
                0,
                "pink fireweed and new grass come up through the ash of the burnt woods",
            );
        }
    }

    /// After a load: put every saved cell's picture back on the map exactly as
    /// it was saved (the save's tile overrides do not carry props).
    pub(crate) fn nature_restore(&mut self) {
        let cells: Vec<((i32, i32), Cell)> = self.nature.cells.iter().map(|(k, c)| (*k, *c)).collect();
        for ((x, y), c) in cells {
            let ok = self.map.in_bounds(x, y) && {
                let t = self.map.at(x, y);
                !t.is_water() && !t.kind.is_worked()
            };
            if !ok {
                self.nature.cells.remove(&(x, y));
                continue;
            }
            let mut t = self.map.at(x, y);
            t.prop = c.shown;
            t.kind = c.shown_kind;
            self.map.set(x, y, t);
            self.mark_changed(x, y);
        }
        self.nature.cover.clear();
        self.nature.cover_h.clear();
        self.nature.cover_sig = 0;
        self.nature.last_hour = None;
        // (What the feed has told is saved with the cells.)
        self.wildfire_restore();
    }

    /// B251 tool hook: the city builds nothing on this rectangle until the
    /// tool says otherwise (a derelict block a shot tool watches go wild).
    pub fn hold_derelict(&mut self, x: i32, y: i32, w: i32, h: i32) {
        self.nature.holds.push(Hold { x, y, w, h, until: f64::INFINITY });
    }

    /// Stage 3 answer 1: a damaged site (T44 emergencies, T148, a wildfire)
    /// stays derelict for `real_days` of the world's real life before the city
    /// may build on it again; the wild takes it meanwhile.
    pub fn mark_derelict(&mut self, x: i32, y: i32, w: i32, h: i32, real_days: f64) {
        let until = self.ending.real_secs + real_days.max(0.0) * DAY;
        self.nature.holds.push(Hold { x, y, w, h, until });
    }

    pub(crate) fn nature_held(&self, x: i32, y: i32, w: i32, h: i32) -> bool {
        // B123: a plot left derelict after a fire is held the same way.
        let rt = self.ending.real_secs;
        self.fire_hold(x, y, w, h)
            || self
                .nature
                .holds
                .iter()
                .any(|hd| hd.until > rt && x < hd.x + hd.w && x + w > hd.x && y < hd.y + hd.h && y + h > hd.y)
    }

    /// B251: the cells, for the shot tools and the tray (read only).
    pub fn nature(&self) -> &Nature {
        &self.nature
    }

    /// B251 tool/test hook: clear these lots as a demolition would (the
    /// building goes, the plot is left). Any lot that disappears for any
    /// reason is picked up the same way by the footprint compare.
    pub fn demolish_lots_at(&mut self, x0: i32, y0: i32, w: i32, h: i32) -> usize {
        let n = self.remove_lots_in(x0, y0, w, h);
        if n > 0 {
            self.nature_step();
        }
        n
    }

    pub(crate) fn remove_lots_in(&mut self, x0: i32, y0: i32, w: i32, h: i32) -> usize {
        let before = self.lots.len();
        let mut gone = Vec::new();
        self.lots.retain(|l| {
            let hit = l.x < x0 + w && l.x + l.w > x0 && l.y < y0 + h && l.y + l.h > y0;
            if hit {
                gone.push((l.x, l.y, l.w, l.h));
            }
            !hit
        });
        for (lx, ly, lw, lh) in gone {
            self.retire_roof_fittings(lx, ly, lw, lh);
        }
        before - self.lots.len()
    }
}

/// Join overlapping or touching boxes, so a burnt street is one hold, not one
/// per tile.
fn merge_boxes(mut v: Vec<(i32, i32, i32, i32)>) -> Vec<(i32, i32, i32, i32)> {
    let mut changed = true;
    while changed {
        changed = false;
        'outer: for i in 0..v.len() {
            for j in i + 1..v.len() {
                let (a, b) = (v[i], v[j]);
                if a.0 <= b.0 + b.2 && b.0 <= a.0 + a.2 && a.1 <= b.1 + b.3 && b.1 <= a.1 + a.3 {
                    let x0 = a.0.min(b.0);
                    let y0 = a.1.min(b.1);
                    let x1 = (a.0 + a.2).max(b.0 + b.2);
                    let y1 = (a.1 + a.3).max(b.1 + b.3);
                    v[i] = (x0, y0, x1 - x0, y1 - y0);
                    v.swap_remove(j);
                    changed = true;
                    break 'outer;
                }
            }
        }
    }
    v
}

// --- save (v33) --------------------------------------------------------------

/// Is this cell still nature's (its tile shows what it last put there)? A
/// tile another system rewrote since the last hourly look (a tree the settlers
/// felled, a tile the flood took) is not, and must not come back on a load.
pub(crate) fn live_cell(map: &map::TileMap, x: i32, y: i32, c: &Cell) -> bool {
    if !map.in_bounds(x, y) {
        return false;
    }
    let t = map.at(x, y);
    t.prop == c.shown && t.kind == c.shown_kind && !t.is_water() && !t.kind.is_worked()
}

pub(crate) fn write(w: &mut impl std::io::Write, sim: &Sim) -> std::io::Result<()> {
    let n = &sim.nature;
    let live: Vec<(&(i32, i32), &Cell)> = n.cells.iter().filter(|(k, c)| live_cell(&sim.map, k.0, k.1, c)).collect();
    w.write_all(&(live.len() as u32).to_le_bytes())?;
    for (&(x, y), c) in live {
        w.write_all(&x.to_le_bytes())?;
        w.write_all(&y.to_le_bytes())?;
        w.write_all(&c.since.to_le_bytes())?;
        w.write_all(&[c.life as u8, c.cause, c.species.id(), crate::save::kind_code(c.base_kind)])?;
        w.write_all(&crate::save::prop_to_bytes(c.shown))?;
        w.write_all(&[crate::save::kind_code(c.shown_kind), c.size])?;
    }
    let s = &n.stats;
    for v in [s.rewilded, s.seeded, s.died, s.dropped] {
        w.write_all(&v.to_le_bytes())?;
    }
    w.write_all(&[n.told])?;
    w.write_all(&(n.holds.len() as u32).to_le_bytes())?;
    for hd in &n.holds {
        for v in [hd.x, hd.y, hd.w, hd.h] {
            w.write_all(&v.to_le_bytes())?;
        }
        w.write_all(&hd.until.to_le_bytes())?;
    }
    crate::wildfire::write(w, &n.fire)
}

pub(crate) fn read(r: &mut impl std::io::Read, n: &mut Nature, w: i32, h: i32) -> std::io::Result<()> {
    use std::io::{Error, ErrorKind};
    let mut b4 = [0u8; 4];
    r.read_exact(&mut b4)?;
    let count = u32::from_le_bytes(b4) as usize;
    if count > (w.max(1) as usize) * (h.max(1) as usize) {
        return Err(Error::new(ErrorKind::InvalidData, "too many nature cells"));
    }
    n.cells.clear();
    for _ in 0..count {
        r.read_exact(&mut b4)?;
        let x = i32::from_le_bytes(b4);
        r.read_exact(&mut b4)?;
        let y = i32::from_le_bytes(b4);
        let mut b8 = [0u8; 8];
        r.read_exact(&mut b8)?;
        let since = f64::from_le_bytes(b8);
        let mut m = [0u8; 4];
        r.read_exact(&mut m)?;
        let mut p = [0u8; 4];
        r.read_exact(&mut p)?;
        let mut k = [0u8; 2];
        r.read_exact(&mut k)?;
        if !since.is_finite() {
            return Err(Error::new(ErrorKind::InvalidData, "bad nature time"));
        }
        n.cells.insert(
            (x, y),
            Cell {
                since,
                life: Life::from_u8(m[0]),
                cause: m[1],
                species: TreeSpecies::from_id(m[2]),
                base_kind: crate::save::kind_decode(m[3])?,
                shown: crate::save::prop_from_bytes(p),
                shown_kind: crate::save::kind_decode(k[0])?,
                size: k[1].min(8),
            },
        );
    }
    let mut st = [0u32; 4];
    for v in st.iter_mut() {
        r.read_exact(&mut b4)?;
        *v = u32::from_le_bytes(b4);
    }
    n.stats.rewilded = st[0];
    n.stats.seeded = st[1];
    n.stats.died = st[2];
    n.stats.dropped = st[3];
    let mut b1 = [0u8; 1];
    r.read_exact(&mut b1)?;
    n.told = b1[0];
    r.read_exact(&mut b4)?;
    let nh = u32::from_le_bytes(b4) as usize;
    if nh > 4096 {
        return Err(Error::new(ErrorKind::InvalidData, "too many holds"));
    }
    n.holds.clear();
    for _ in 0..nh {
        let mut v = [0i32; 4];
        for x in v.iter_mut() {
            r.read_exact(&mut b4)?;
            *x = i32::from_le_bytes(b4);
        }
        let mut b8 = [0u8; 8];
        r.read_exact(&mut b8)?;
        let until = f64::from_le_bytes(b8);
        if until.is_nan() {
            return Err(Error::new(ErrorKind::InvalidData, "bad hold time"));
        }
        n.holds.push(Hold { x: v[0], y: v[1], w: v[2], h: v[3], until });
    }
    crate::wildfire::read(r, &mut n.fire, w, h)
}
