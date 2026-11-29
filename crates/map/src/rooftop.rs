//! B195/D177: rooftop life — which flat roofs carry a venue, how the venue is
//! laid out, and where its people stand.
//!
//! This is shared ground between the sim (which decides *who* is up there and
//! *when*, from the residents' own day) and the building kit (which draws the
//! planters, the bar, the pool and the stair hut into the building's own
//! sprite). Both sides call the same pure functions, so the bench a resident
//! sits on is the bench the kit drew, and a venue is a property of the building
//! for as long as it stands (persistent per building: it hashes the lot's own
//! seed, never the clock).
//!
//! Positions on a roof are **deck fractions** `(u, v)` in `0..1`: `u` runs along
//! the deck's `+x` side and `v` along `+y`. The far corner `(0, 0)` is at the top
//! of the screen and the near corner `(1, 1)` at the bottom, so anything tall
//! (the stair hut, the bar back, the planters) is laid along the far edges and
//! the near edges are kept low (loungers, the pool, a rail) — the people on the
//! deck are never hidden behind the deck's own furniture.

/// What a roof is used for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Venue {
    /// Planters, benches and a potted tree: gardeners and lunch by day.
    Garden = 1,
    /// A bar counter, parasols, tables and string lights: drinks after work,
    /// the weekend's party.
    Bar = 2,
    /// A small pool and loungers (upmarket towers).
    Pool = 3,
    /// A painted court with a joggers' ring round it.
    Sports = 4,
    /// Plant: water tanks, AC, antennas, solar, the window cleaners' davit
    /// (and a helipad on the tallest towers). A technician now and then.
    Working = 5,
}

impl Venue {
    pub const ALL: [Venue; 5] = [Venue::Garden, Venue::Bar, Venue::Pool, Venue::Sports, Venue::Working];

    pub fn code(self) -> u8 {
        self as u8
    }

    pub fn from_code(c: u8) -> Option<Venue> {
        match c {
            1 => Some(Venue::Garden),
            2 => Some(Venue::Bar),
            3 => Some(Venue::Pool),
            4 => Some(Venue::Sports),
            5 => Some(Venue::Working),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Venue::Garden => "roof garden",
            Venue::Bar => "roof bar",
            Venue::Pool => "pool deck",
            Venue::Sports => "roof court",
            Venue::Working => "working roof",
        }
    }

    /// A roof people go up to for pleasure (everything but plant).
    pub fn social(self) -> bool {
        self != Venue::Working
    }
}

/// The kind of building, as both crates know it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    Apartment,
    Office,
    Tower,
}

/// How well-off a district is, from its style id (the sim's `District::style`:
/// 0 core, 1 European, 2 suburb, 3 downtown, 4 high end, 5 industrial).
pub fn wealth(style: u8) -> f32 {
    match style {
        4 => 1.0,
        3 => 0.75,
        1 => 0.55,
        0 => 0.45,
        2 => 0.35,
        5 => 0.1,
        _ => 0.4,
    }
}

fn mix(seed: u64, salt: u64) -> u64 {
    let mut x = seed ^ salt.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    x ^= x >> 30;
    x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// A stable 0..1 roll from a lot's seed.
pub fn roll(seed: u32, salt: u64) -> f32 {
    ((mix(seed as u64, salt) >> 40) as f32) / (1u64 << 24) as f32
}

/// The least [`wealth`] a district has for a pool deck (downtown, the high end).
pub const POOL_WEALTH: f32 = 0.75;

/// The tallest towers carry a helipad on their working roof.
pub const HELIPAD_STOREYS: u8 = 30;

/// Is a building of this class and height a candidate for rooftop life at all?
/// A low block's roof is a pitched one or a terrace nobody climbs to; a
/// mid-rise block with a flat roof and a stair up to it is the classic case.
pub fn suitable(class: Class, storeys: u8) -> bool {
    match class {
        Class::Apartment => storeys >= 4,
        Class::Office => storeys >= 4,
        Class::Tower => storeys >= 6,
    }
}

/// The venue a building's roof carries, or `None` for an ordinary roof. A pure
/// function of what the lot is (class, height, district, seed, footprint), so it
/// is the same on every frame and after every reload, and the sim and the kit
/// agree on it without talking.
pub fn venue(class: Class, storeys: u8, style: u8, seed: u32, w: i32, h: i32) -> Option<Venue> {
    if !suitable(class, storeys) || w < 1 || h < 1 {
        return None;
    }
    // Not every flat roof in town has a party on it. B299a: a venue deck is
    // drawn as a flat plant crown in the kit, so a venue on most roofs made most
    // crowns the same; a quarter of the towers, three offices in ten and four
    // apartments in ten now carry one, and the rest wear a real crown (roof
    // garden, lantern, ring, spire, ziggurat — genkit's `tops`). That is what
    // keeps a district's tall skyline under the brief's one-third flat-deck
    // ceiling while the rooftop life D177 asks for is still there.
    let used = match class {
        Class::Tower => 0.18,
        Class::Office => 0.22,
        Class::Apartment => 0.28,
    };
    if roll(seed, 0x195_01) >= used {
        return None;
    }
    let rich = wealth(style);
    let roomy = w.min(h) >= 2;
    // B195 r2 (the owner via the supervisor): pools only in the wealthy districts
    // (downtown and the high end), never on an ordinary block.
    let pools = roomy && rich >= POOL_WEALTH;
    // Weights per class, leaning on the district's wealth: pools on upmarket
    // towers, gardens on the homes, courts and plant on the offices. B299a: the
    // pool was a quarter of every rich tower's decks ("every roof has a pool");
    // it is now the rarest social venue, about one deck in nine.
    let (garden, bar, pool, sports, working) = match class {
        Class::Apartment => (4.0, 1.4 + rich, if pools { 0.9 * rich } else { 0.0 }, 0.8, 2.0),
        Class::Office => (2.2, 1.4 + rich, 0.0, if roomy { 1.6 } else { 0.6 }, 2.6),
        Class::Tower => (1.4, 1.6 + 1.6 * rich, if pools { 1.1 * rich } else { 0.0 }, 1.0, 2.4 - rich),
    };
    let total = garden + bar + pool + sports + working;
    let mut r = roll(seed, 0x195_02) * total;
    for (v, wgt) in [
        (Venue::Garden, garden),
        (Venue::Bar, bar),
        (Venue::Pool, pool),
        (Venue::Sports, sports),
        (Venue::Working, working),
    ] {
        if r < wgt {
            return Some(v);
        }
        r -= wgt;
    }
    Some(Venue::Working)
}

/// The venue and its layout variant packed in one number (the kit gets it
/// through its building spec, the renderer through the sprite's deck): the
/// code in the low 3 bits, a 13-bit layout variant from the lot's seed above.
pub fn pack(v: Venue, seed: u32) -> u16 {
    v.code() as u16 | (variant(seed) << 3)
}

/// The layout variant of a lot (what [`layout`] is seeded with).
pub fn variant(seed: u32) -> u16 {
    (mix(seed as u64, 0x195_04) & 0x1FFF) as u16
}

/// The inverse of [`pack`]: the venue and the layout variant.
pub fn unpack(p: u16) -> Option<(Venue, u32)> {
    Venue::from_code((p & 7) as u8).map(|v| (v, (p >> 3) as u32))
}

/// A working roof on one of the tallest towers carries a helipad.
pub fn helipad(class: Class, storeys: u8, seed: u32) -> bool {
    class == Class::Tower && storeys >= HELIPAD_STOREYS && roll(seed, 0x195_03) < 0.7
}

// --- the layout ------------------------------------------------------------

/// A piece of rooftop furniture, in deck fractions (`u0..u1` x `v0..v1`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
    /// The stair head: the box the stairs come up in, door on its `+y` face.
    Hut,
    /// A raised planting bed.
    Planter,
    /// A timber bench.
    Bench,
    /// A potted tree.
    Tree,
    /// The bar counter (with its back shelf).
    Counter,
    /// A small round table under a parasol.
    Table,
    /// A sun lounger.
    Lounger,
    /// The pool's water.
    Pool,
    /// A painted court (the net across its middle).
    Court,
    /// The joggers' ring, painted round the deck's edge.
    Track,
    /// A pole the string lights hang from.
    Pole,
    /// A water tank, an AC unit, an antenna mast, a solar row.
    Tank,
    Ac,
    Antenna,
    Solar,
    /// The window cleaners' davit and their cradle parked on the roof edge.
    Davit,
    /// A painted helipad.
    Helipad,
    /// Decking boards (a timber floor under a bar or a pool).
    Decking,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Piece {
    pub item: Item,
    pub u0: f32,
    pub v0: f32,
    pub u1: f32,
    pub v1: f32,
}

/// What a person does at a spot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Sit,
    Stand,
    Chat,
    /// Kneeling at a planter with a watering can.
    Garden,
    /// Behind the bar.
    Serve,
    /// Gentle dancing (a party).
    Dance,
    /// On a lounger.
    Lounge,
    /// A game on the court.
    Play,
    /// Round the ring.
    Jog,
    /// A technician at the plant.
    Fix,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    pub u: f32,
    pub v: f32,
    pub act: Act,
    /// Facing: 0 = +x, 1 = +y, 2 = -x, 3 = -y.
    pub dir: u8,
}

/// A string of lights from one deck point to another (sags between them).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Strand {
    pub a: (f32, f32),
    pub b: (f32, f32),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    pub venue: Venue,
    /// Where people come out of the stair hut (just in front of its door).
    pub door: (f32, f32),
    pub pieces: Vec<Piece>,
    /// The spots in the order a gathering fills them: the first few are the
    /// small everyday crowd, the rest the party.
    pub spots: Vec<Spot>,
    pub strands: Vec<Strand>,
}

fn piece(item: Item, u0: f32, v0: f32, u1: f32, v1: f32) -> Piece {
    Piece { item, u0, v0, u1, v1 }
}

fn spot(u: f32, v: f32, act: Act, dir: u8) -> Spot {
    Spot { u, v, act, dir }
}

/// The layout of a venue on a roof. `seed` is the lot's layout [`variant`]: the hut moves
/// between the two far corners, tables and planters shift, the count of
/// tables and loungers varies, so no two roofs of a kind are stamped.
pub fn layout(venue: Venue, seed: u32) -> Layout {
    let r = |salt: u64| roll(seed, 0x195_10 + salt);
    // The hut: in the far corner, or along one far edge.
    let hut_alt = r(1) < 0.5;
    let (hu0, hv0, hu1, hv1) = if hut_alt { (0.05, 0.05, 0.27, 0.25) } else { (0.30, 0.04, 0.50, 0.22) };
    let door = ((hu0 + hu1) * 0.5, hv1 + 0.06);
    let mut pieces = vec![piece(Item::Hut, hu0, hv0, hu1, hv1)];
    let mut spots = Vec::new();
    let mut strands = Vec::new();
    let j = |salt: u64, a: f32| (r(salt) - 0.5) * a;
    match venue {
        Venue::Garden => {
            // Beds along the far edge beside the hut and down the far-left edge.
            let (bu0, bu1) = if hut_alt { (0.33, 0.94) } else { (0.56, 0.95) };
            pieces.push(piece(Item::Planter, bu0, 0.05, bu1, 0.17));
            pieces.push(piece(Item::Planter, 0.05, 0.36, 0.16, 0.90));
            if !hut_alt {
                pieces.push(piece(Item::Planter, 0.05, 0.05, 0.25, 0.16));
            }
            let tu = 0.80 + j(2, 0.08);
            pieces.push(piece(Item::Tree, tu - 0.05, 0.30, tu + 0.05, 0.40));
            let bv = 0.58 + j(3, 0.08);
            pieces.push(piece(Item::Bench, 0.36, bv, 0.62, bv + 0.07));
            pieces.push(piece(Item::Bench, 0.70, 0.52 + j(4, 0.06), 0.78, 0.80));
            // The gardeners first (by day the beds are the reason to come up),
            // then the bench, then people standing about.
            spots.push(spot((bu0 + bu1) * 0.5, 0.24, Act::Garden, 3));
            spots.push(spot(0.24, 0.62, Act::Garden, 2));
            spots.push(spot(0.42, bv + 0.03, Act::Sit, 1));
            spots.push(spot(0.55, bv + 0.03, Act::Sit, 1));
            spots.push(spot(0.74, 0.62, Act::Sit, 0));
            spots.push(spot(0.48, 0.80, Act::Chat, 0));
            spots.push(spot(0.58, 0.84, Act::Chat, 2));
            spots.push(spot(0.88, 0.70, Act::Stand, 1));
            spots.push(spot(0.30, 0.40, Act::Chat, 0));
            spots.push(spot(0.40, 0.38, Act::Chat, 2));
        }
        Venue::Bar => {
            // Decking under it all, the counter along the far edge or the far
            // left edge, three or four tables, poles at the corners and lights
            // strung between them.
            pieces.push(piece(Item::Decking, 0.04, 0.04, 0.96, 0.96));
            let left = r(5) < 0.5;
            // B195 r2: the crowd stands in small groups facing each other —
            // at the bar, round the tables, a ring dancing under the strings,
            // a pair at the parapet — and the spacing rule (`spaced`) keeps
            // one person per spot with no two heads on top of each other.
            let (serve, bar): (Spot, [Spot; 2]) = if left || !hut_alt {
                pieces.push(piece(Item::Counter, 0.06, 0.34, 0.17, 0.78));
                (spot(0.10, 0.56, Act::Serve, 0), [spot(0.25, 0.44, Act::Stand, 2), spot(0.25, 0.68, Act::Chat, 2)])
            } else {
                pieces.push(piece(Item::Counter, 0.32, 0.06, 0.80, 0.17));
                (spot(0.56, 0.10, Act::Serve, 1), [spot(0.44, 0.25, Act::Stand, 3), spot(0.68, 0.25, Act::Chat, 3)])
            };
            spots.push(serve);
            spots.extend(bar);
            let tables: &[(f32, f32)] = if r(6) < 0.5 {
                &[(0.82, 0.30), (0.80, 0.70), (0.45, 0.86)]
            } else {
                &[(0.78, 0.34), (0.86, 0.64), (0.58, 0.86), (0.30, 0.88)]
            };
            let mut at_tables = Vec::new();
            for (k, &(tu, tv)) in tables.iter().enumerate() {
                let (tu, tv) = (tu + j(10 + k as u64, 0.04), tv + j(20 + k as u64, 0.04));
                pieces.push(piece(Item::Table, tu - 0.05, tv - 0.05, tu + 0.05, tv + 0.05));
                // Two to a table, facing each other across it.
                at_tables.push([spot(tu - 0.09, tv, Act::Sit, 0), spot(tu, tv - 0.10, Act::Sit, 1)]);
            }
            // The first two tables, then the ring under the strings (four
            // facing in), then a pair at the parapet, then the other tables.
            for pair in at_tables.iter().take(2) {
                spots.extend(pair);
            }
            let (cu, cv) = (0.52 + j(7, 0.04), 0.52 + j(8, 0.04));
            let rr = 0.11;
            spots.push(spot(cu - rr, cv, Act::Dance, 0));
            spots.push(spot(cu + rr, cv, Act::Dance, 2));
            spots.push(spot(cu, cv - rr, Act::Dance, 1));
            spots.push(spot(cu, cv + rr, Act::Dance, 3));
            // At the parapet, along the right-hand edge, turned to each other.
            spots.push(spot(0.93, 0.44, Act::Chat, 1));
            spots.push(spot(0.93, 0.56, Act::Chat, 3));
            for pair in at_tables.iter().skip(2) {
                spots.extend(pair);
            }
            // And a last pair by the near parapet.
            spots.push(spot(0.30, 0.93, Act::Chat, 0));
            spots.push(spot(0.42, 0.93, Act::Chat, 2));
            for (pu, pv) in [(0.04, 0.96), (0.96, 0.96), (0.96, 0.04), (0.04, 0.30)] {
                pieces.push(piece(Item::Pole, pu, pv, pu, pv));
            }
            strands.push(Strand { a: (0.04, 0.30), b: (0.96, 0.96) });
            strands.push(Strand { a: (0.96, 0.04), b: (0.04, 0.96) });
            strands.push(Strand { a: (0.04, 0.96), b: (0.96, 0.96) });
            strands.push(Strand { a: (0.96, 0.04), b: (0.96, 0.96) });
        }
        Venue::Pool => {
            pieces.push(piece(Item::Decking, 0.04, 0.04, 0.96, 0.96));
            // The pool runs along the near half; loungers on the far side of it
            // and along the right; a table with a parasol.
            let (pu0, pv0) = (0.30 + j(30, 0.06), 0.46 + j(31, 0.06));
            pieces.push(piece(Item::Pool, pu0, pv0, 0.92, 0.88));
            let n = 3 + (r(32) * 2.0) as usize;
            for k in 0..n {
                let lu = pu0 + 0.02 + k as f32 * ((0.90 - pu0) / n as f32);
                pieces.push(piece(Item::Lounger, lu, pv0 - 0.17, lu + 0.08, pv0 - 0.04));
                spots.push(spot(lu + 0.04, pv0 - 0.10, Act::Lounge, 1));
            }
            pieces.push(piece(Item::Table, 0.10, 0.62, 0.20, 0.72));
            spots.push(spot(0.12, 0.80, Act::Sit, 0));
            // Small groups round the water: a pair by the shallow end, a pair
            // along the far edge, one at the near corner.
            spots.push(spot(0.22, 0.56, Act::Chat, 3));
            spots.push(spot(0.22, 0.42, Act::Chat, 1));
            spots.push(spot(0.24, 0.86, Act::Stand, 0));
            spots.push(spot(0.62, 0.12, Act::Chat, 0));
            spots.push(spot(0.76, 0.12, Act::Chat, 2));
            spots.push(spot(0.94, 0.30, Act::Stand, 2));
            pieces.push(piece(Item::Pole, 0.04, 0.96, 0.04, 0.96));
            pieces.push(piece(Item::Pole, 0.96, 0.04, 0.96, 0.04));
            strands.push(Strand { a: (0.96, 0.04), b: (0.04, 0.96) });
        }
        Venue::Sports => {
            pieces.push(piece(Item::Track, 0.04, 0.04, 0.96, 0.96));
            pieces.push(piece(Item::Court, 0.30, 0.30, 0.86, 0.86));
            // Two a side; the ring's joggers are placed by the sim along the
            // track, so they only need a starting spot here.
            spots.push(spot(0.40, 0.45, Act::Play, 0));
            spots.push(spot(0.76, 0.70, Act::Play, 2));
            spots.push(spot(0.42, 0.74, Act::Play, 0));
            spots.push(spot(0.74, 0.42, Act::Play, 2));
            for k in 0..4 {
                spots.push(spot(0.12, 0.30 + 0.15 * k as f32, Act::Jog, 1));
            }
        }
        Venue::Working => {
            let a = r(40);
            pieces.push(piece(Item::Tank, 0.60, 0.06, 0.82, 0.26));
            if a < 0.5 {
                pieces.push(piece(Item::Ac, 0.12, 0.40, 0.30, 0.56));
                pieces.push(piece(Item::Ac, 0.12, 0.64, 0.30, 0.80));
            } else {
                pieces.push(piece(Item::Solar, 0.36, 0.36, 0.88, 0.60));
            }
            pieces.push(piece(Item::Antenna, 0.86, 0.36, 0.90, 0.40));
            pieces.push(piece(Item::Davit, 0.88, 0.80, 0.98, 0.94));
            spots.push(spot(0.32, 0.60, Act::Fix, 2));
            spots.push(spot(0.70, 0.32, Act::Fix, 3));
        }
    }
    Layout { venue, door, pieces, spots, strands }
}

// --- room on the deck ---------------------------------------------------------

/// The deck the renderer stands people on, as a share of the lot's footprint
/// (the kit insets the walls and the parapet: measured on the product view,
/// 0.83–0.86 of a 2x2 lot, see H195 round 2). The spacing below uses it so a
/// crowd is spread for the deck it will really stand on.
pub const DECK_OF_LOT: f32 = 0.84;

/// Two people on a roof are too close when their screen points (1:1, the
/// product view's 64 px tile and 18 px figure) are nearer than this across
/// **and** this up/down: their heads would overlap.
pub const HEAD_DX: f32 = 8.0;
pub const HEAD_DY: f32 = 9.0;

/// Where a deck fraction lands on the screen relative to the deck's far
/// corner, in 1:1 pixels at the product scale, for a deck `dw x dh` tiles.
#[inline]
pub fn screen_of(u: f32, v: f32, dw: f32, dh: f32) -> (f32, f32) {
    let (x, y) = (u * dw, v * dh);
    ((x - y) * 32.0, (x + y) * 16.0)
}

/// Would two deck points put two heads on top of each other?
#[inline]
pub fn crowded(a: (f32, f32), b: (f32, f32), dw: f32, dh: f32) -> bool {
    let (ax, ay) = screen_of(a.0, a.1, dw, dh);
    let (bx, by) = screen_of(b.0, b.1, dw, dh);
    (ax - bx).abs() < HEAD_DX && (ay - by).abs() < HEAD_DY
}

/// B195 r2: the spots a crowd may use on a deck of `dw x dh` tiles, in fill
/// order: one person per spot, and a spot is dropped when its person's head
/// would overlap the head of someone on an earlier spot (or the stair door
/// people come and go through). A small deck holds fewer people; a big party
/// needs a big deck. Returns indices into `spots`.
pub fn spaced(spots: &[Spot], door: (f32, f32), dw: f32, dh: f32) -> Vec<usize> {
    let mut out: Vec<usize> = Vec::with_capacity(spots.len());
    for (i, s) in spots.iter().enumerate() {
        let p = (s.u, s.v);
        if crowded(p, door, dw, dh) && s.act != Act::Serve {
            continue;
        }
        if out.iter().any(|&j| crowded(p, (spots[j].u, spots[j].v), dw, dh)) {
            continue;
        }
        out.push(i);
    }
    out
}

/// The deck a lot's people stand on, in tiles (see [`DECK_OF_LOT`]).
#[inline]
pub fn deck_tiles(lw: i32, lh: i32) -> (f32, f32) {
    (lw.max(1) as f32 * DECK_OF_LOT, lh.max(1) as f32 * DECK_OF_LOT)
}

/// A point on the roof deck `(x0, y0)..(x1, y1)` (tiles) for a deck fraction.
#[inline]
pub fn on_deck(u: f32, v: f32, x0: f32, y0: f32, x1: f32, y1: f32) -> (f32, f32) {
    (x0 + (x1 - x0) * u.clamp(0.0, 1.0), y0 + (y1 - y0) * v.clamp(0.0, 1.0))
}

/// The sim's tile position for a deck fraction on a lot (the lot's own
/// footprint stands in for the deck: the renderer maps it back onto the deck
/// the kit drew with [`lot_to_deck`]).
#[inline]
pub fn deck_to_lot(u: f32, v: f32, lx: i32, ly: i32, lw: i32, lh: i32) -> (f32, f32) {
    (lx as f32 + lw as f32 * u.clamp(0.0, 0.999), ly as f32 + lh as f32 * v.clamp(0.0, 0.999))
}

/// The inverse of [`deck_to_lot`].
#[inline]
pub fn lot_to_deck(x: f32, y: f32, lx: i32, ly: i32, lw: i32, lh: i32) -> (f32, f32) {
    (((x - lx as f32) / lw.max(1) as f32).clamp(0.0, 1.0), ((y - ly as f32) / lh.max(1) as f32).clamp(0.0, 1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_venue_is_persistent_per_building() {
        for seed in 0..500u32 {
            let a = venue(Class::Tower, 20, 4, seed, 2, 2);
            let b = venue(Class::Tower, 20, 4, seed, 2, 2);
            assert_eq!(a, b);
            assert_eq!(layout(Venue::Bar, seed), layout(Venue::Bar, seed));
        }
    }

    #[test]
    fn low_blocks_have_no_rooftop_life() {
        for seed in 0..200u32 {
            assert_eq!(venue(Class::Apartment, 3, 0, seed, 2, 2), None);
            assert_eq!(venue(Class::Office, 2, 3, seed, 2, 2), None);
        }
    }

    #[test]
    fn pools_are_upmarket_and_need_room() {
        let count = |style: u8, w: i32| {
            (0..4000u32).filter(|&s| venue(Class::Tower, 20, style, s, w, w) == Some(Venue::Pool)).count()
        };
        assert!(count(4, 2) > 4 * count(5, 2).max(1), "high end {} industrial {}", count(4, 2), count(5, 2));
        assert_eq!(
            (0..2000u32).filter(|&s| venue(Class::Apartment, 8, 4, s, 1, 2) == Some(Venue::Pool)).count(),
            0
        );
    }

    #[test]
    fn every_kind_occurs_and_most_suitable_roofs_are_used() {
        let mut seen = [0usize; 6];
        let mut used = 0;
        let n = 6000u32;
        for s in 0..n {
            let class = [Class::Apartment, Class::Office, Class::Tower][(s % 3) as usize];
            if let Some(v) = venue(class, 12, (s % 6) as u8, s.wrapping_mul(2654435761), 2, 2) {
                seen[v.code() as usize] += 1;
                used += 1;
            }
        }
        for v in Venue::ALL {
            // B299a: the pool deck is the rarest social venue now, so it is
            // rarer in this sample than the garden, the bar or the court.
            let floor = if v == Venue::Pool { 20 } else { 100 };
            assert!(seen[v.code() as usize] > floor, "{v:?} {seen:?}");
        }
        // B299a: a venue is drawn as a flat plant crown, so towers keep the
        // fewest decks (0.18), offices a little more (0.22), homes most (0.28).
        let share = used as f32 / n as f32;
        assert!((0.20..0.30).contains(&share), "{share}");
    }

    #[test]
    fn layouts_stay_on_the_deck_and_keep_tall_things_at_the_back() {
        for v in Venue::ALL {
            for seed in 0..64u32 {
                let l = layout(v, seed);
                assert!(!l.spots.is_empty());
                for p in &l.pieces {
                    assert!(p.u0 >= 0.0 && p.v0 >= 0.0 && p.u1 <= 1.0 && p.v1 <= 1.0, "{v:?} {p:?}");
                    if matches!(p.item, Item::Hut | Item::Counter | Item::Planter | Item::Tank) {
                        // Along a far edge: the deck in front of it stays open.
                        assert!(p.u0 < 0.35 || p.v0 < 0.35, "{v:?} {p:?}");
                    }
                }
                for s in &l.spots {
                    assert!((0.0..=1.0).contains(&s.u) && (0.0..=1.0).contains(&s.v), "{v:?} {s:?}");
                }
                assert!((0.0..=1.0).contains(&l.door.0) && (0.0..=1.0).contains(&l.door.1));
            }
        }
    }

    #[test]
    fn a_bar_holds_a_cosy_party() {
        for seed in 0..32u32 {
            let l = layout(Venue::Bar, seed);
            assert!(l.spots.len() >= 15, "{}", l.spots.len());
            assert_eq!(l.spots[0].act, Act::Serve);
            assert!(!l.strands.is_empty());
        }
    }

    /// B299a: not every flat roof has a party, and not every deck has a pool.
    /// A venue on a tower is drawn as a flat plant crown by the kit, so the
    /// share of towers carrying one is what keeps the crowns of a district
    /// varied; the pool is now the rarest social deck.
    #[test]
    fn b299a_pools_and_venue_decks_do_not_crown_every_tower() {
        let n = 6000u32;
        let mut venues = 0usize;
        let mut pools = 0usize;
        for s in 0..n {
            match venue(Class::Tower, 20, 4, s.wrapping_mul(2654435761), 2, 2) {
                Some(Venue::Pool) => {
                    venues += 1;
                    pools += 1;
                }
                Some(_) => venues += 1,
                None => {}
            }
        }
        assert!(venues * 100 <= 34 * n as usize, "{venues} of {n} towers carry a venue");
        assert!(pools * 100 <= 8 * n as usize, "{pools} of {n} towers carry a pool");
        // The social decks are still all there: a garden, a bar, a court.
        for v in [Venue::Garden, Venue::Bar, Venue::Sports] {
            let k = (0..n)
                .filter(|&s| venue(Class::Tower, 20, 4, s.wrapping_mul(2654435761), 2, 2) == Some(v))
                .count();
            assert!(k > 50, "{v:?} appears {k} times in {n}");
        }
    }

    #[test]
    fn pools_only_in_wealthy_districts() {
        for style in 0..6u8 {
            let pools = (0..3000u32)
                .filter(|&s| {
                    [Class::Apartment, Class::Office, Class::Tower]
                        .iter()
                        .any(|&c| venue(c, 20, style, s, 2, 2) == Some(Venue::Pool))
                })
                .count();
            if wealth(style) < POOL_WEALTH {
                assert_eq!(pools, 0, "style {style}");
            } else {
                assert!(pools > 50, "style {style}: {pools}");
            }
        }
    }

    #[test]
    fn a_crowd_never_stands_head_on_head() {
        for v in Venue::ALL {
            for seed in 0..64u32 {
                let l = layout(v, seed);
                for (w, h) in [(1, 1), (1, 2), (2, 1), (2, 2), (3, 2)] {
                    let (dw, dh) = deck_tiles(w, h);
                    let ok = spaced(&l.spots, l.door, dw, dh);
                    for (a, &i) in ok.iter().enumerate() {
                        for &j in &ok[a + 1..] {
                            let (p, q) = (&l.spots[i], &l.spots[j]);
                            assert!(!crowded((p.u, p.v), (q.u, q.v), dw, dh), "{v:?} {seed} {w}x{h}: {p:?} {q:?}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_big_party_needs_a_big_deck() {
        for seed in 0..64u32 {
            let l = layout(Venue::Bar, seed);
            let n = |w: i32, h: i32| {
                let (dw, dh) = deck_tiles(w, h);
                spaced(&l.spots, l.door, dw, dh).len()
            };
            assert!(n(2, 2) >= 9, "seed {seed}: a 2x2 bar holds {}", n(2, 2));
            assert!(n(1, 1) < n(2, 2), "seed {seed}: {} vs {}", n(1, 1), n(2, 2));
            assert!(n(1, 1) <= 6, "seed {seed}: a 1x1 bar holds {}", n(1, 1));
        }
    }

    #[test]
    fn a_packed_venue_unpacks() {
        for seed in [0u32, 1, 77, 0xFFFF_FFFF] {
            for v in Venue::ALL {
                assert_eq!(unpack(pack(v, seed)), Some((v, variant(seed) as u32)));
            }
        }
        assert_eq!(unpack(0), None);
    }

    #[test]
    fn deck_and_lot_positions_round_trip() {
        let (x, y) = deck_to_lot(0.25, 0.75, 10, 20, 2, 3);
        let (u, v) = lot_to_deck(x, y, 10, 20, 2, 3);
        assert!((u - 0.25).abs() < 1e-5 && (v - 0.75).abs() < 1e-5);
        assert_eq!((x.floor() as i32, y.floor() as i32), (10, 22));
    }
}
