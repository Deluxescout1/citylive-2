//! B182: rolling stock. Every unit of a train is drawn as its own true
//! isometric model at its own heading along the rails, by era: steam engine,
//! tender and wooden stock; diesel engine with coaches or mixed freight; electric
//! multiple units and electric freight engines under the wires.
//!
//! The geometry lives here too (`TrackPath`): the line is a list of tile centres
//! (smoothed as the track is drawn, `map::railcurve`), and a car stands on two
//! bogies on that curve, so it follows a bend car by car instead of snapping
//! between the four tile directions.
//!
//! The sprites are baked on first use per (model, livery, heading, night, doors)
//! and kept, so a frame pays a lookup and a blit per car.

use std::collections::HashMap;
use std::sync::Mutex;

use crate::framebuffer::{Framebuffer, Sprite};
use crate::palette::{self, pal, Color};

/// Distance between the centres of two coupled units, in tiles. Must match
/// `sim::rail::UNIT_BACK` (the transitview test checks it).
pub const PITCH: f32 = 1.5;
/// Headings a model is baked at (a full turn).
pub const HEADINGS: usize = 64;

/// What one unit of a train is.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[repr(u8)]
pub enum Model {
    #[default]
    Coach = 0,
    SteamLoco,
    Tender,
    WoodCoach,
    WoodVan,
    WoodOpen,
    DieselLoco,
    BoxVan,
    Tank,
    Flat,
    Hopper,
    EmuCab,
    EmuMid,
    ElecLoco,
}

pub const MODELS: [Model; 14] = [
    Model::Coach,
    Model::SteamLoco,
    Model::Tender,
    Model::WoodCoach,
    Model::WoodVan,
    Model::WoodOpen,
    Model::DieselLoco,
    Model::BoxVan,
    Model::Tank,
    Model::Flat,
    Model::Hopper,
    Model::EmuCab,
    Model::EmuMid,
    Model::ElecLoco,
];

impl Model {
    pub fn from_code(c: u8) -> Model {
        MODELS.get(c as usize).copied().unwrap_or(Model::Coach)
    }
    /// Body length in tiles (buffers excluded).
    pub fn len(self) -> f32 {
        match self {
            Model::SteamLoco => 1.70,
            Model::Tender => 0.95,
            Model::WoodCoach | Model::WoodVan | Model::WoodOpen => 1.20,
            _ => 1.36,
        }
    }
    /// How far the unit's centre sits behind its slot on the train (a steam
    /// engine and its tender are not two coach lengths: they close up so the
    /// gaps stay even).
    pub fn offset(self) -> f32 {
        match self {
            Model::SteamLoco => -0.24,
            Model::Tender => -0.205,
            _ => 0.0,
        }
    }
    /// Distance from the unit's centre to each bogie, in tiles: where the
    /// sprite's wheels stand (`chassis`' bogie fraction of the half length).
    pub fn bogie(self) -> f32 {
        let f = match self {
            Model::WoodCoach => 0.62,
            Model::WoodVan | Model::WoodOpen => 0.60,
            Model::Tender => 0.55,
            Model::SteamLoco | Model::DieselLoco | Model::ElecLoco | Model::EmuCab => 0.68,
            _ => 0.70,
        };
        self.len() * 0.5 * f
    }
    pub fn is_loco(self) -> bool {
        matches!(self, Model::SteamLoco | Model::DieselLoco | Model::ElecLoco | Model::EmuCab)
    }
    pub fn carries_people(self) -> bool {
        matches!(self, Model::Coach | Model::WoodCoach | Model::EmuCab | Model::EmuMid)
    }
    /// Damage box around the anchor: half width, up, down (px). Smoke from a
    /// steam engine reaches well above it.
    pub fn extent(self) -> (i32, i32, i32) {
        let k = scale_k();
        // The body, plus the headlamp's pool on the rails half a tile ahead.
        let hx = ((self.len() * 0.5 + 0.5) * map::iso_consts::half_w() as f32 + 8.0) as i32;
        let up = match self {
            Model::SteamLoco => (66.0 * k) as i32 + 20,
            // B188: a tired diesel's exhaust rises above the roof.
            Model::DieselLoco => (44.0 * k) as i32 + 14,
            _ => (34.0 * k) as i32 + 10,
        };
        (hx + 4, up, 24)
    }
}

/// Flags carried with each unit.
pub mod flag {
    /// The front of the unit is the front of the train: white lamps.
    pub const HEAD: u8 = 1;
    /// The back of the unit is the back of the train: red lamps.
    pub const TAIL: u8 = 2;
    /// The model is turned round (the rear cab of a multiple unit).
    pub const REVERSED: u8 = 4;
    /// The train is moving (smoke streams back; otherwise it rises).
    pub const MOVING: u8 = 8;
    /// The wires are up: pantographs raised.
    pub const WIRES: u8 = 16;
}

/// The look of one unit, carried in `rail::Body::car`.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct CarLook {
    pub model: Model,
    /// Bits 0-1 the colour, 2-3 the model variant (B188: the roster's classes
    /// within one drawing family), 4-5 the palette family (0 early, 1 mid, 2
    /// modern), 6-7 the wear (0 crisp .. 3 tired). See [`livery_code`].
    pub livery: u8,
    pub flags: u8,
}

/// B188: pack a unit's paint: colour 0..3, variant 0..3, palette 0..2, wear 0..3.
pub fn livery_code(colour: u8, variant: u8, palette: u8, wear: u8) -> u8 {
    (colour & 3) | (variant & 3) << 2 | (palette & 3) << 4 | (wear & 3) << 6
}

/// The era codes (`sim::Era as u8`).
const ERA_CITY: u8 = 3;
const ERA_METRO: u8 = 4;

/// The consist of a train: unit `i` (0 = the head) of `units`.
/// `set`: 0 passenger (diesel or steam), 1 electric passenger, 2 freight.
pub fn consist(set: u8, era: u8, livery: u8, electrified: bool, units: usize, i: usize) -> CarLook {
    let last = units.saturating_sub(1);
    let steam = era < ERA_CITY && !electrified;
    let mut flags = 0u8;
    if electrified {
        flags |= flag::WIRES;
    }
    let pick = |salt: usize| -> usize { (hash32(livery as u32 * 7919 + salt as u32 * 104_729 + i as u32 * 31) >> 7) as usize };
    let model = match set {
        1 => {
            if i == 0 {
                Model::EmuCab
            } else if i == last {
                flags |= flag::REVERSED;
                Model::EmuCab
            } else {
                Model::EmuMid
            }
        }
        2 => {
            if i == 0 {
                if steam {
                    Model::SteamLoco
                } else if electrified {
                    Model::ElecLoco
                } else {
                    Model::DieselLoco
                }
            } else if i == 1 && steam {
                Model::Tender
            } else if steam {
                [Model::WoodVan, Model::WoodOpen, Model::WoodVan, Model::Flat][pick(1) % 4]
            } else {
                // Runs of the same wagon, as real freight is marshalled.
                let run = (i - 1) / 2;
                let k = (hash32(livery as u32 * 31 + run as u32 * 977) >> 5) as usize;
                [Model::BoxVan, Model::Tank, Model::Flat, Model::Hopper][k % 4]
            }
        }
        _ => {
            if i == 0 {
                if steam { Model::SteamLoco } else { Model::DieselLoco }
            } else if i == 1 && steam {
                Model::Tender
            } else if steam {
                Model::WoodCoach
            } else {
                Model::Coach
            }
        }
    };
    if i == 0 {
        flags |= flag::HEAD;
    }
    if i == last {
        flags |= flag::TAIL;
    }
    // Freight wagons carry their own livery each (a mixed train); passenger
    // stock matches its engine. Era picks the palette family.
    let liv = if set == 2 && i > 0 && !(steam && i == 1) { (pick(2) % 4) as u8 } else { livery % 4 };
    let era_bits = if era >= ERA_METRO { 0x20 } else if era >= ERA_CITY { 0x10 } else { 0 };
    CarLook { model, livery: liv | era_bits, flags }
}

fn hash32(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^ (x >> 16)
}

// ---------------------------------------------------------------------------
// The track as a smooth path.

/// The line through its tiles, as the track is drawn: the smooth centre line
/// of `map::railcurve` (straights through the tile centres, bends as wide as
/// the planner laid them), indexed by sim distance and by true distance.
pub struct TrackPath {
    curve: map::railcurve::Curve,
    /// Direction out of each end, for running off the ends.
    start: ((f32, f32), (f32, f32)),
    end: ((f32, f32), (f32, f32)),
}

fn norm(v: (f32, f32)) -> (f32, f32) {
    let l = (v.0 * v.0 + v.1 * v.1).sqrt();
    if l < 1e-6 { (1.0, 0.0) } else { (v.0 / l, v.1 / l) }
}

impl TrackPath {
    /// `route`: the tiles in order (the sim's mover route). Sim distance 0 is
    /// the centre of the first tile and each step adds |dx|+|dy|, as
    /// `sim::rail::Mover::pose` counts it.
    pub fn new(route: &[(i32, i32)]) -> Self {
        let curve = map::railcurve::Curve::new(route);
        let n = curve.pts.len();
        let (p0, p1) = (curve.pts[0], curve.pts[(n - 1).min(1)]);
        let (q0, q1) = (curve.pts[n.saturating_sub(2)], curve.pts[n - 1]);
        let d0 = if n > 1 { norm((p0.0 - p1.0, p0.1 - p1.1)) } else { (-1.0, 0.0) };
        let d1 = if n > 1 { norm((q1.0 - q0.0, q1.1 - q0.1)) } else { (1.0, 0.0) };
        Self { start: (p0, d0), end: (q1, d1), curve }
    }

    /// Total true length.
    pub fn len(&self) -> f32 {
        self.curve.len()
    }

    /// The true distance at a sim distance (the head's `travelled`).
    pub fn true_of(&self, m: f32) -> f32 {
        let c = &self.curve;
        let top = (c.pts.len() - 1) as f32 * map::railcurve::H;
        if c.pts.len() < 2 || m <= 0.0 {
            return m;
        }
        if m >= top {
            return c.len() + (m - top);
        }
        let f = m / map::railcurve::H;
        let i = f.floor() as usize;
        let k = f - i as f32;
        c.cum[i] + (c.cum[i + 1] - c.cum[i]) * k
    }

    /// Position on the path at a true distance; past the ends it runs on
    /// straight (a train coming out of the map edge or a portal).
    pub fn at(&self, t: f32) -> (f32, f32) {
        let c = &self.curve;
        if c.pts.len() < 2 || t <= 0.0 {
            let (p, d) = self.start;
            return (p.0 + d.0 * -t, p.1 + d.1 * -t);
        }
        let total = c.len();
        if t >= total {
            let (p, d) = self.end;
            return (p.0 + d.0 * (t - total), p.1 + d.1 * (t - total));
        }
        let i = match c.cum.binary_search_by(|v| v.partial_cmp(&t).unwrap_or(std::cmp::Ordering::Less)) {
            Ok(i) => i.min(c.cum.len() - 2),
            Err(i) => i.saturating_sub(1).min(c.cum.len() - 2),
        };
        let span = (c.cum[i + 1] - c.cum[i]).max(1e-6);
        let k = ((t - c.cum[i]) / span).clamp(0.0, 1.0);
        let (a, b) = (c.pts[i], c.pts[i + 1]);
        (a.0 + (b.0 - a.0) * k, a.1 + (b.1 - a.1) * k)
    }

    /// A unit whose centre slot is at true distance `t`: it stands on two
    /// bogies `0.34 * len` either side, so its body is the chord between them.
    /// Returns its centre and its heading (unit vector, towards the front).
    pub fn unit_pose(&self, t: f32, len: f32) -> ((f32, f32), (f32, f32)) {
        self.unit_pose_b(t, (len * 0.35).max(0.2))
    }

    /// `unit_pose` with the bogies `b` tiles either side of the centre
    /// (`Model::bogie`): the body is the chord between them.
    pub fn unit_pose_b(&self, t: f32, b: f32) -> ((f32, f32), (f32, f32)) {
        let f = self.at(t + b);
        let r = self.at(t - b);
        let c = ((f.0 + r.0) * 0.5, (f.1 + r.1) * 0.5);
        let d = norm((f.0 - r.0, f.1 - r.1));
        (c, d)
    }
}

/// The height a unit is drawn at: its two bogies stand on the rail of their own
/// tiles (the bed is flat per tile, not the interpolated ground), the body takes
/// the mean. Shared by the draw and the damage box.
pub fn unit_z(map: &map::TileMap, x: f32, y: f32, dir: (f32, f32), model: Model) -> i32 {
    let bg = model.bogie();
    let rail = |px: f32, py: f32| {
        let (tx, ty) = ((px.floor() as i32).clamp(0, map.w - 1), (py.floor() as i32).clamp(0, map.h - 1));
        map.at(tx, ty).min_level() as i32 * crate::iso::height_unit()
    };
    (rail(x + dir.0 * bg, y + dir.1 * bg) + rail(x - dir.0 * bg, y - dir.1 * bg) + 1) / 2
}

// ---------------------------------------------------------------------------
// Art.

fn scale_k() -> f32 {
    map::iso_consts::art_k() / 1.5
}

/// Heading bucket of a tile-space direction.
pub fn heading_index(d: (f32, f32)) -> usize {
    let a = d.1.atan2(d.0);
    let k = (a / std::f32::consts::TAU * HEADINGS as f32).round() as i64;
    k.rem_euclid(HEADINGS as i64) as usize
}

fn heading_of(i: usize) -> (f32, f32) {
    let a = i as f32 / HEADINGS as f32 * std::f32::consts::TAU;
    (a.cos(), a.sin())
}

/// The cache of baked unit sprites.
pub struct Stock {
    cache: Mutex<HashMap<u32, std::sync::Arc<Sprite>>>,
}

impl Default for Stock {
    fn default() -> Self {
        Self::new()
    }
}

impl Stock {
    pub fn new() -> Self {
        Self { cache: Mutex::new(HashMap::new()) }
    }

    pub fn bytes(&self) -> usize {
        self.cache.lock().map(|c| c.values().map(|s| s.bytes()).sum()).unwrap_or(0)
    }

    pub fn count(&self) -> usize {
        self.cache.lock().map(|c| c.len()).unwrap_or(0)
    }

    /// The sprite of a unit at a heading.
    /// `doors`: 0 shut, 1 open on the unit's left (as it travels), 2 on its right.
    pub fn sprite(&self, look: CarLook, heading: usize, night: bool, doors: u8) -> std::sync::Arc<Sprite> {
        let rev = look.flags & flag::REVERSED != 0;
        // The model is drawn turned round: its own left is the train's right.
        let doors = if !look.model.carries_people() { 0 } else if rev && doors != 0 { 3 - doors } else { doors.min(2) };
        let wires = look.flags & flag::WIRES != 0
            && matches!(look.model, Model::EmuMid | Model::ElecLoco | Model::EmuCab);
        let key = (look.model as u32)
            | (look.livery as u32) << 4
            | (heading as u32) << 12
            | (night as u32) << 20
            | (doors as u32) << 21
            | (wires as u32) << 23
            | (rev as u32) << 24;
        if let Ok(c) = self.cache.lock() {
            if let Some(s) = c.get(&key) {
                return s.clone();
            }
        }
        let mut h = heading_of(heading);
        if rev {
            h = (-h.0, -h.1);
        }
        let s = std::sync::Arc::new(bake(look.model, look.livery, h, night, doors, wires));
        if let Ok(mut c) = self.cache.lock() {
            if c.len() > 6000 {
                c.clear();
            }
            c.insert(key, s.clone());
        }
        s
    }
}

/// The colours of one livery.
#[derive(Clone, Copy)]
struct Livery {
    body: Color,
    stripe: Color,
    roof: Color,
    trim: Color,
}

fn livery(model: Model, code: u8) -> Livery {
    let era = (code >> 4) & 3; // 0 early, 1 mid, 2 modern
    let var = (code >> 2) & 3;
    let i = (code & 3) as usize;
    let rgb = palette::rgb;
    // B188: the specialist wagons wear their trade's colours.
    match (model, var) {
        (Model::BoxVan, 1) => {
            // A travelling post van: maroon or red, a yellow band.
            let body = [rgb(0x7a, 0x1e, 0x22), rgb(0xa8, 0x26, 0x22), rgb(0x6a, 0x22, 0x2a), rgb(0x8a, 0x2a, 0x1e)][i];
            return Livery { body, stripe: rgb(0xe8, 0xc0, 0x2a), roof: rgb(0x5a, 0x58, 0x56), trim: rgb(0x2e, 0x2e, 0x30) };
        }
        (Model::BoxVan, 2) => {
            // An insulated van: white or cream, the operator's band.
            let body = [rgb(0xe8, 0xe8, 0xe2), rgb(0xe6, 0xdc, 0xc4), rgb(0xdc, 0xe4, 0xe8), rgb(0xec, 0xe8, 0xdc)][i];
            let stripe = [rgb(0x2a, 0x5a, 0xa8), rgb(0x2a, 0x7a, 0x4a), rgb(0xc8, 0x3a, 0x2a), rgb(0x3a, 0x3a, 0x3e)][i];
            return Livery { body, stripe, roof: rgb(0xb8, 0xb8, 0xb4), trim: rgb(0x3a, 0x3a, 0x3c) };
        }
        (Model::Hopper, 1) => {
            // A covered grain hopper: pale grey or ochre.
            let body = [rgb(0xb8, 0xb2, 0xa4), rgb(0xc8, 0xa0, 0x5a), rgb(0x9a, 0xa4, 0xac), rgb(0xd0, 0xc8, 0xb0)][i];
            return Livery { body, stripe: rgb(0x3a, 0x3a, 0x3e), roof: palette::shade(body, 1.08), trim: rgb(0x2e, 0x2e, 0x30) };
        }
        (Model::Hopper, 2) => {
            // An ore tippler: rust-red with a red-brown load.
            let body = [rgb(0x6a, 0x3a, 0x2a), rgb(0x4a, 0x4e, 0x52), rgb(0x7a, 0x5a, 0x2a), rgb(0x3a, 0x3e, 0x46)][i];
            return Livery { body, stripe: rgb(0xe8, 0xe4, 0xd8), roof: rgb(0x8a, 0x3e, 0x22), trim: rgb(0x2e, 0x2e, 0x30) };
        }
        (Model::WoodVan, 1) => {
            let body = [rgb(0xa8, 0x8a, 0x5a), rgb(0x8a, 0x86, 0x7a), rgb(0x9a, 0x6a, 0x3a), rgb(0xb0, 0x9a, 0x6e)][i];
            return Livery { body, stripe: rgb(0xe8, 0xe0, 0xd0), roof: rgb(0x8a, 0x86, 0x80), trim: rgb(0x2a, 0x26, 0x22) };
        }
        (Model::DieselLoco, 3) => {
            // Heavy freight diesel: workaday dark colours, a yellow front.
            let body = [rgb(0x3a, 0x3e, 0x46), rgb(0x5a, 0x2a, 0x22), rgb(0x2a, 0x3a, 0x2e), rgb(0x2a, 0x34, 0x52)][i];
            return Livery { body, stripe: rgb(0xe8, 0xc0, 0x2a), roof: rgb(0x2e, 0x30, 0x34), trim: rgb(0xf0, 0xc8, 0x2a) };
        }
        (Model::EmuCab | Model::EmuMid, 1) => {
            // Swift: a dark window band on a pale body, a bold colour at the ends.
            let stripe = [rgb(0x1e, 0x8a, 0xc8), rgb(0xe8, 0x6a, 0x1a), rgb(0x6a, 0xb0, 0x2a), rgb(0xc8, 0x2a, 0x6a)][i];
            return Livery { body: rgb(0xd8, 0xdc, 0xe0), stripe, roof: rgb(0x7a, 0x7e, 0x86), trim: rgb(0xf0, 0xc8, 0x2a) };
        }
        (Model::EmuCab | Model::EmuMid, 2) => {
            // Skyline: two-tone, the upper deck in the colour.
            let body = [rgb(0x2a, 0x4a, 0x8a), rgb(0x8a, 0x1e, 0x2e), rgb(0x1e, 0x5a, 0x4a), rgb(0x4a, 0x3a, 0x7a)][i];
            return Livery { body, stripe: rgb(0xec, 0xee, 0xf0), roof: rgb(0x9a, 0x9e, 0xa4), trim: rgb(0xf0, 0xc8, 0x2a) };
        }
        (Model::ElecLoco, 1) => {
            let body = [rgb(0xe8, 0xea, 0xec), rgb(0x1e, 0x3e, 0x7a), rgb(0xc8, 0x2a, 0x22), rgb(0x2a, 0x2e, 0x36)][i];
            let stripe = [rgb(0xc8, 0x2a, 0x22), rgb(0xe8, 0xc0, 0x2a), rgb(0xf0, 0xf0, 0xec), rgb(0x2a, 0xa8, 0xc8)][i];
            return Livery { body, stripe, roof: rgb(0x5a, 0x5e, 0x66), trim: rgb(0xf0, 0xc8, 0x2a) };
        }
        _ => {}
    }
    match model {
        Model::SteamLoco | Model::Tender => {
            let body = [rgb(0x2e, 0x5a, 0x38), rgb(0x1e, 0x1e, 0x22), rgb(0x6a, 0x22, 0x24), rgb(0x24, 0x3e, 0x6a)][i];
            Livery { body, stripe: rgb(0xd8, 0xb0, 0x4a), roof: rgb(0x26, 0x26, 0x2a), trim: rgb(0xb8, 0x2a, 0x22) }
        }
        Model::WoodCoach => {
            let body = [rgb(0x7a, 0x3e, 0x24), rgb(0x8a, 0x5a, 0x30), rgb(0x5e, 0x2a, 0x22), rgb(0x3e, 0x4e, 0x36)][i];
            Livery { body, stripe: rgb(0xd8, 0xc4, 0x8a), roof: rgb(0x5a, 0x58, 0x56), trim: rgb(0xc8, 0xa4, 0x5a) }
        }
        Model::WoodVan | Model::WoodOpen => {
            let body = [rgb(0x7a, 0x4a, 0x2c), rgb(0x6a, 0x6a, 0x66), rgb(0x8a, 0x34, 0x26), rgb(0x9a, 0x7a, 0x52)][i];
            Livery { body, stripe: rgb(0xe8, 0xe0, 0xd0), roof: rgb(0x8a, 0x86, 0x80), trim: rgb(0x2a, 0x26, 0x22) }
        }
        Model::DieselLoco => {
            if era >= 2 {
                let body = [rgb(0x26, 0x4a, 0x8a), rgb(0xe0, 0xa0, 0x20), rgb(0x3a, 0x3e, 0x46), rgb(0xb8, 0x2e, 0x26)][i];
                Livery { body, stripe: rgb(0xf0, 0xf0, 0xec), roof: rgb(0x4a, 0x4e, 0x56), trim: rgb(0xf0, 0xc8, 0x2a) }
            } else {
                let body = [rgb(0x2e, 0x5e, 0x3c), rgb(0x2e, 0x4a, 0x7a), rgb(0x8a, 0x2a, 0x26), rgb(0x6a, 0x5a, 0x2a)][i];
                Livery { body, stripe: rgb(0xe8, 0xdc, 0xb8), roof: rgb(0x3e, 0x40, 0x44), trim: rgb(0xe8, 0xc0, 0x30) }
            }
        }
        Model::Coach => {
            if era >= 2 {
                let body = [rgb(0xe4, 0xe6, 0xe8), rgb(0x2a, 0x3e, 0x6a), rgb(0x9a, 0x2a, 0x2a), rgb(0x2e, 0x5a, 0x48)][i];
                let stripe = [rgb(0x2a, 0x5a, 0xb0), rgb(0xe8, 0xe4, 0xd8), rgb(0xe8, 0xe4, 0xd8), rgb(0xe8, 0xc8, 0x40)][i];
                Livery { body, stripe, roof: rgb(0x7a, 0x7e, 0x84), trim: rgb(0x40, 0x44, 0x4a) }
            } else {
                let body = [rgb(0x2e, 0x5e, 0x3c), rgb(0x2e, 0x4a, 0x7a), rgb(0x7a, 0x2e, 0x2a), rgb(0x6a, 0x3a, 0x22)][i];
                Livery { body, stripe: rgb(0xe0, 0xd4, 0xae), roof: rgb(0x6a, 0x6c, 0x70), trim: rgb(0x40, 0x44, 0x4a) }
            }
        }
        Model::EmuCab | Model::EmuMid => {
            let stripe = [rgb(0x2a, 0x6a, 0xc8), rgb(0xd8, 0x3a, 0x2a), rgb(0x2a, 0x9a, 0x5a), rgb(0x8a, 0x3a, 0xa8)][i];
            Livery { body: rgb(0xe6, 0xe8, 0xea), stripe, roof: rgb(0x9a, 0x9e, 0xa4), trim: rgb(0xf0, 0xc8, 0x2a) }
        }
        Model::ElecLoco => {
            let body = [rgb(0xb8, 0x2e, 0x26), rgb(0x2a, 0x5a, 0x9a), rgb(0x3a, 0x3e, 0x46), rgb(0x2e, 0x7a, 0x4a)][i];
            Livery { body, stripe: rgb(0xf0, 0xf0, 0xec), roof: rgb(0x5a, 0x5e, 0x66), trim: rgb(0xf0, 0xc8, 0x2a) }
        }
        Model::BoxVan => {
            let body = [rgb(0x8a, 0x3a, 0x2a), rgb(0x3a, 0x5a, 0x7a), rgb(0x6a, 0x6e, 0x72), rgb(0x9a, 0x6a, 0x2a)][i];
            Livery { body, stripe: rgb(0xe8, 0xe4, 0xd8), roof: rgb(0x8a, 0x8a, 0x86), trim: rgb(0x2e, 0x2e, 0x30) }
        }
        Model::Tank => {
            let body = [rgb(0x26, 0x26, 0x2a), rgb(0xc8, 0xcc, 0xd0), rgb(0xe8, 0xe4, 0xd8), rgb(0x3a, 0x6a, 0x4a)][i];
            Livery { body, stripe: rgb(0xd8, 0x6a, 0x2a), roof: body, trim: rgb(0x2e, 0x2e, 0x30) }
        }
        Model::Flat => {
            // The load's colour rides in `stripe`.
            let load = [rgb(0x9a, 0x6a, 0x3a), rgb(0x2a, 0x6a, 0xa8), rgb(0xb8, 0x3a, 0x2a), rgb(0x3a, 0x7a, 0x4a)][i];
            Livery { body: rgb(0x4a, 0x48, 0x46), stripe: load, roof: load, trim: rgb(0x2e, 0x2e, 0x30) }
        }
        Model::Hopper => {
            let body = [rgb(0x5a, 0x5e, 0x3a), rgb(0x7a, 0x4a, 0x32), rgb(0x8a, 0x8e, 0x92), rgb(0x3a, 0x4a, 0x5a)][i];
            Livery { body, stripe: rgb(0xe8, 0xe4, 0xd8), roof: rgb(0x26, 0x24, 0x22), trim: rgb(0x2e, 0x2e, 0x30) }
        }
    }
}

/// A painter for one unit: car-local coordinates `u` (tiles, forward), `v`
/// (tiles, to the unit's left) and `z` (px up), projected into a scratch
/// framebuffer with the true iso projection.
struct Pen {
    fb: Framebuffer,
    o: (f32, f32),
    h: (f32, f32),
    n: (f32, f32),
    hw: f32,
    hh: f32,
    k: f32,
    night: bool,
    /// B188: 0 crisp .. 3 tired: the paint fades toward road dust.
    wear: u8,
}

const SCRATCH: usize = 150;

impl Pen {
    fn new(h: (f32, f32), night: bool) -> Self {
        Self {
            fb: Framebuffer::new(SCRATCH, SCRATCH),
            o: (SCRATCH as f32 * 0.5, SCRATCH as f32 * 0.70),
            h,
            n: (-h.1, h.0),
            hw: map::iso_consts::half_w() as f32,
            hh: map::iso_consts::half_h() as f32,
            k: scale_k(),
            night,
            wear: 0,
        }
    }
    fn pt(&self, u: f32, v: f32, z: f32) -> (f32, f32) {
        let x = u * self.h.0 + v * self.n.0;
        let y = u * self.h.1 + v * self.n.1;
        (self.o.0 + (x - y) * self.hw, self.o.1 + (x + y) * self.hh - z * self.k)
    }
    /// Night: everything but light dims to the moonlight (as `traffic::dim`).
    fn c(&self, c: Color) -> Color {
        // B188: an old train's paint is faded and dulled with dust.
        let c = if self.wear == 0 {
            c
        } else {
            let f = [0.0, 0.12, 0.24, 0.34][self.wear as usize & 3];
            palette::shade(palette::mix(c, palette::rgb(0x8e, 0x84, 0x74), f), 1.0 - f * 0.25)
        };
        if !self.night {
            return c;
        }
        let (r, g, b) = (palette::r(c) as f32, palette::g(c) as f32, palette::b(c) as f32);
        palette::rgb((r * 0.50) as u8, (g * 0.56) as u8, (b * 0.72) as u8)
    }
    /// Shade of a face by its outward normal in tile space (the city's sun
    /// side: the faces turned to screen-left are lit, screen-right in shade).
    fn shade_n(&self, nx: f32, ny: f32) -> f32 {
        0.81 + 0.13 * (ny - nx) / (nx.abs() + ny.abs()).max(1e-3)
    }
    fn visible(&self, nx: f32, ny: f32) -> bool {
        nx + ny > 1e-4
    }
    fn poly(&mut self, p: &[(f32, f32, f32)], c: Color) {
        let pts: Vec<(f32, f32)> = p.iter().map(|&(u, v, z)| self.pt(u, v, z)).collect();
        let c = self.c(c);
        self.fb.fill_poly(&pts, c);
    }
    fn poly_raw(&mut self, p: &[(f32, f32, f32)], c: Color) {
        let pts: Vec<(f32, f32)> = p.iter().map(|&(u, v, z)| self.pt(u, v, z)).collect();
        self.fb.fill_poly(&pts, c);
    }
    fn line(&mut self, a: (f32, f32, f32), b: (f32, f32, f32), c: Color) {
        let (pa, pb) = (self.pt(a.0, a.1, a.2), self.pt(b.0, b.1, b.2));
        let c = self.c(c);
        self.fb.line(pa, pb, c);
    }
    fn dot(&mut self, a: (f32, f32, f32), c: Color) {
        let p = self.pt(a.0, a.1, a.2);
        let c = self.c(c);
        self.fb.put(p.0 as i32, p.1 as i32, c);
    }
    /// Is the side `s` (+1 left, -1 right) of the unit turned to the camera?
    fn side_vis(&self, s: f32) -> bool {
        self.visible(self.n.0 * s, self.n.1 * s)
    }
    fn end_vis(&self, e: f32) -> bool {
        self.visible(self.h.0 * e, self.h.1 * e)
    }
    fn side_shade(&self, s: f32) -> f32 {
        self.shade_n(self.n.0 * s, self.n.1 * s)
    }
    fn end_shade(&self, e: f32) -> f32 {
        self.shade_n(self.h.0 * e, self.h.1 * e)
    }
    /// A quad on the side plane `v = s*w`, between `u0..u1` and `z0..z1`.
    fn side_rect(&mut self, s: f32, w: f32, u0: f32, u1: f32, z0: f32, z1: f32, c: Color) {
        let v = s * w;
        self.poly(&[(u0, v, z0), (u1, v, z0), (u1, v, z1), (u0, v, z1)], c);
    }
    fn side_rect_raw(&mut self, s: f32, w: f32, u0: f32, u1: f32, z0: f32, z1: f32, c: Color) {
        let v = s * w;
        self.poly_raw(&[(u0, v, z0), (u1, v, z0), (u1, v, z1), (u0, v, z1)], c);
    }
    /// A quad on the end plane `u = e*l`, across `v0..v1`, `z0..z1`.
    fn end_rect(&mut self, e: f32, l: f32, v0: f32, v1: f32, z0: f32, z1: f32, c: Color) {
        let u = e * l;
        self.poly(&[(u, v0, z0), (u, v1, z0), (u, v1, z1), (u, v0, z1)], c);
    }
    fn end_rect_raw(&mut self, e: f32, l: f32, v0: f32, v1: f32, z0: f32, z1: f32, c: Color) {
        let u = e * l;
        self.poly_raw(&[(u, v0, z0), (u, v1, z0), (u, v1, z1), (u, v0, z1)], c);
    }
    /// A solid box with its camera-facing faces shaded and a top.
    fn cuboid(&mut self, u0: f32, u1: f32, w: f32, z0: f32, z1: f32, side: Color, top: Color) {
        let um = (u0 + u1) * 0.5;
        let hl = (u1 - u0) * 0.5;
        for e in [-1.0f32, 1.0] {
            if self.end_vis(e) {
                let c = palette::shade(side, self.end_shade(e));
                let u = um + e * hl;
                self.poly(&[(u, -w, z0), (u, w, z0), (u, w, z1), (u, -w, z1)], c);
            }
        }
        for s in [-1.0f32, 1.0] {
            if self.side_vis(s) {
                let c = palette::shade(side, self.side_shade(s));
                self.side_rect(s, w, u0, u1, z0, z1, c);
            }
        }
        self.poly(&[(u0, -w, z1), (u1, -w, z1), (u1, w, z1), (u0, w, z1)], top);
    }
    /// A cylinder along `u` (a boiler, a tank): stacked bands, round in
    /// section, shaded by height.
    fn barrel(&mut self, u0: f32, u1: f32, r_t: f32, zc: f32, r_z: f32, c: Color) {
        let steps = 7;
        // Lower half first, then upper, each as a band that faces the camera.
        for i in 0..steps {
            let a0 = std::f32::consts::PI * (-0.5 + i as f32 / steps as f32);
            let a1 = std::f32::consts::PI * (-0.5 + (i + 1) as f32 / steps as f32);
            for s in [-1.0f32, 1.0] {
                if !self.side_vis(s) {
                    continue;
                }
                let (v0, z0) = (s * r_t * a0.cos(), zc + r_z * a0.sin());
                let (v1, z1) = (s * r_t * a1.cos(), zc + r_z * a1.sin());
                let lit = 0.70 + 0.30 * ((a0 + a1) * 0.5).sin().max(0.0) * 0.8 + if s * self.n.1 - s * self.n.0 > 0.0 { 0.10 } else { 0.0 };
                let col = palette::shade(c, lit.min(1.08));
                self.poly(&[(u0, v0, z0), (u1, v0, z0), (u1, v1, z1), (u0, v1, z1)], col);
            }
        }
        // The visible end: a disc.
        for e in [-1.0f32, 1.0] {
            if self.end_vis(e) {
                let u = if e > 0.0 { u1 } else { u0 };
                let mut pts = Vec::new();
                for i in 0..12 {
                    let a = i as f32 / 12.0 * std::f32::consts::TAU;
                    pts.push((u, r_t * a.cos(), zc + r_z * a.sin()));
                }
                let col = palette::shade(c, self.end_shade(e) * 0.95);
                self.poly(&pts, col);
            }
        }
    }
    /// A wheel on the near side: a dark disc with a lighter tyre and hub.
    fn wheel(&mut self, s: f32, w: f32, u: f32, r: f32, rim: Color) {
        let v = s * w;
        let r_u = r / (self.hw * 0.9);
        let mut pts = Vec::new();
        for i in 0..10 {
            let a = i as f32 / 10.0 * std::f32::consts::TAU;
            pts.push((u + r_u * a.cos(), v, r + r * a.sin()));
        }
        self.poly(&pts, palette::rgb(0x22, 0x20, 0x20));
        let mut inner = Vec::new();
        for i in 0..10 {
            let a = i as f32 / 10.0 * std::f32::consts::TAU;
            inner.push((u + r_u * 0.55 * a.cos(), v, r + r * 0.55 * a.sin()));
        }
        self.poly(&inner, rim);
        self.dot((u, v, r), palette::rgb(0x9a, 0x9a, 0x96));
    }

    /// Underframe, bogies with wheels, buffers and couplers, shared by most
    /// stock. `l` half length, `w` half width.
    fn chassis(&mut self, l: f32, w: f32, bogie: f32, small: bool) {
        let frame = palette::rgb(0x2a, 0x2a, 0x2c);
        let bog = palette::rgb(0x36, 0x34, 0x34);
        // Bogies (or axle boxes) under each end.
        let bw = w * 0.62;
        for c in [-bogie, bogie] {
            let bl = if small { 0.10 } else { 0.17 };
            self.cuboid(c - bl, c + bl, bw, 0.0, 4.0, bog, palette::shade(bog, 0.8));
            for s in [-1.0f32, 1.0] {
                if self.side_vis(s) {
                    let r = 2.2;
                    if small {
                        self.wheel(s, bw + 0.005, c, r, palette::rgb(0x6a, 0x66, 0x62));
                    } else {
                        self.wheel(s, bw + 0.005, c - 0.085, r, palette::rgb(0x6a, 0x66, 0x62));
                        self.wheel(s, bw + 0.005, c + 0.085, r, palette::rgb(0x6a, 0x66, 0x62));
                    }
                }
            }
        }
        // The frame along the length.
        self.cuboid(-l + 0.03, l - 0.03, w * 0.86, 3.5, 5.5, frame, frame);
        // Buffers and coupler at each end, reaching into the gap.
        for e in [-1.0f32, 1.0] {
            let u0 = e * (l - 0.01);
            let u1 = e * (l + 0.045);
            let (a, b) = if e > 0.0 { (u0, u1) } else { (u1, u0) };
            for s in [-1.0f32, 1.0] {
                self.cuboid(a, b, 0.035, 4.0, 5.6, palette::rgb(0x3a, 0x38, 0x36), palette::rgb(0x5a, 0x58, 0x54));
                let _ = s;
            }
            let pv = w * 0.55;
            for s in [-1.0f32, 1.0] {
                let v = s * pv;
                let c = palette::rgb(0x48, 0x46, 0x44);
                self.poly(&[(a, v - 0.03, 4.2), (b, v - 0.03, 4.2), (b, v + 0.03, 5.6), (a, v + 0.03, 5.6)], c);
                self.dot((u1, v, 5.0), palette::rgb(0x9a, 0x98, 0x92));
            }
        }
    }
}

/// Glass: dark by day, warm and lit at night (emissive).
fn glass(night: bool) -> Color {
    if night { pal::WINDOW_LIT } else { palette::rgb(0x2a, 0x36, 0x46) }
}

/// Bake one unit at a heading.
fn bake(model: Model, liv_code: u8, h: (f32, f32), night: bool, doors: u8, wires: bool) -> Sprite {
    // The side the doors stand open on: +1 left, -1 right, 0 none.
    let doors = match doors {
        1 => 1.0f32,
        2 => -1.0,
        _ => 0.0,
    };
    let mut p = Pen::new(h, night);
    let lv = livery(model, liv_code);
    let l = model.len() * 0.5;
    let var = (liv_code >> 2) & 3;
    let wear = liv_code >> 6;
    p.wear = wear;
    match model {
        Model::Coach | Model::EmuMid | Model::EmuCab => coach(&mut p, model, lv, l, doors, wires, var),
        Model::WoodCoach => wood_coach(&mut p, lv, l, doors, var),
        Model::SteamLoco => steam(&mut p, lv, l, var),
        Model::Tender => tender(&mut p, lv, l),
        Model::DieselLoco | Model::ElecLoco => engine(&mut p, model, lv, l, wires, var),
        Model::BoxVan | Model::WoodVan => van(&mut p, model, lv, l, var),
        Model::WoodOpen | Model::Hopper => open_wagon(&mut p, model, lv, l, var),
        Model::Tank => tank(&mut p, lv, l, var),
        Model::Flat => flat(&mut p, lv, l, if var == 1 { 2 } else { (liv_code >> 4) & 3 }),
    }
    weather(&mut p, model, lv, l, var, wear);
    finish(p)
}

/// Crop the scratch to its pixels and anchor the sprite on the unit's centre.
fn finish(p: Pen) -> Sprite {
    let w = p.fb.w;
    let px = p.fb.px();
    let (mut x0, mut y0, mut x1, mut y1) = (w, w, 0usize, 0usize);
    for y in 0..p.fb.h {
        for x in 0..w {
            if px[y * w + x] != 0 {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x);
                y1 = y1.max(y);
            }
        }
    }
    if x1 < x0 {
        return Sprite::new(1, 1);
    }
    let (sw, sh) = (x1 - x0 + 1, y1 - y0 + 1);
    let mut s = Sprite::new(sw, sh);
    for y in 0..sh {
        for x in 0..sw {
            let c = px[(y + y0) * w + x + x0];
            if c != 0 {
                s.set(x, y, c);
            }
        }
    }
    s.set_anchor(p.o.0 as i32 - x0 as i32, p.o.1 as i32 - y0 as i32);
    s
}

const BODY_W: f32 = 0.20;

/// Window bays along a side between `u0..u1`.
fn windows(p: &mut Pen, s: f32, w: f32, u0: f32, u1: f32, z0: f32, z1: f32, n: usize, frame: Color) {
    let span = (u1 - u0) / n as f32;
    let g = glass(p.night);
    for i in 0..n {
        let a = u0 + span * i as f32 + span * 0.16;
        let b = u0 + span * (i + 1) as f32 - span * 0.16;
        p.side_rect_raw(s, w + 0.002, a, b, z0, z1, g);
        // A pane frame line across the top (reads as a window, not a strip).
        p.side_rect(s, w + 0.003, a, b, z1 - 0.6, z1, frame);
    }
}

/// B188 variants. Coach: 0 the steel corridor coach, 1 the open saloon (long
/// panes). Multiple unit: 0 the first commuter set, 1 the sliding-door set with
/// a ribbon of glass, 2 the double-deck set.
fn coach(p: &mut Pen, model: Model, lv: Livery, l: f32, open_side: f32, wires: bool, var: u8) {
    let w = BODY_W;
    let emu = model != Model::Coach;
    if emu && var == 2 {
        double_deck(p, model, lv, l, open_side, wires);
        return;
    }
    let ribbon = emu && var == 1;
    let saloon = !emu && var == 1;
    p.chassis(l, w, l * 0.70, false);
    let (z0, z1) = (5.0, 17.0);
    // Body.
    p.cuboid(-l, l, w, z0, z1, lv.body, lv.roof);
    // Roof: a curved crown.
    p.cuboid(-l + 0.02, l - 0.02, w * 0.75, z1, z1 + 1.5, palette::shade(lv.roof, 0.92), palette::shade(lv.roof, 1.08));
    p.poly(&[(-l + 0.05, -w * 0.3, z1 + 1.6), (l - 0.05, -w * 0.3, z1 + 1.6), (l - 0.05, w * 0.3, z1 + 1.6), (-l + 0.05, w * 0.3, z1 + 1.6)], palette::shade(lv.roof, 1.18));
    // Roof vents.
    for k in [-0.4f32, 0.0, 0.4] {
        p.dot((k * l * 2.0 * 0.5, 0.0, z1 + 2.0), palette::shade(lv.roof, 0.6));
    }
    let cab_front = model == Model::EmuCab;
    for s in [-1.0f32, 1.0] {
        if !p.side_vis(s) {
            continue;
        }
        let sh = p.side_shade(s);
        let doors = open_side == s;
        // Livery stripe under the windows (and a thin one above on an EMU).
        p.side_rect(s, w + 0.001, -l, l, 7.0, 8.6, palette::shade(lv.stripe, sh));
        if emu {
            p.side_rect(s, w + 0.001, -l, l, 15.0, 15.8, palette::shade(lv.stripe, sh));
        }
        // Doors near each end (two pairs on an EMU); open: a dark gap.
        let door_us: &[f32] = if emu { &[-0.62, -0.18, 0.18, 0.62] } else { &[-0.84, 0.84] };
        let dw = if emu { 0.075 } else { 0.06 };
        let mut wins: Vec<(f32, f32)> = Vec::new();
        let mut last = -l + if cab_front { 0.0 } else { 0.06 };
        let first_win = if cab_front { -l + 0.06 } else { last };
        last = first_win;
        for &du in door_us {
            let c = du * l;
            if c - dw > last + 0.04 {
                wins.push((last, c - dw - 0.02));
            }
            last = c + dw + 0.02;
            let door = if doors {
                if p.night { palette::shade(pal::WINDOW_LIT, 0.85) } else { palette::rgb(0x1e, 0x1c, 0x1a) }
            } else {
                palette::shade(palette::mix(lv.body, lv.stripe, if emu { 0.6 } else { 0.0 }), sh * 0.82)
            };
            if doors && p.night {
                p.side_rect_raw(s, w + 0.002, c - dw, c + dw, z0 + 0.6, 15.2, door);
            } else {
                p.side_rect(s, w + 0.002, c - dw, c + dw, z0 + 0.6, 15.2, door);
            }
            // Door window.
            if !doors {
                p.side_rect_raw(s, w + 0.003, c - dw * 0.6, c + dw * 0.6, 11.0, 14.0, glass(p.night));
            }
        }
        let end_u = if cab_front { l - 0.24 } else { l - 0.06 };
        if end_u > last + 0.04 {
            wins.push((last, end_u));
        }
        for (a, b) in wins {
            if ribbon {
                // One dark band of glass, the panes only hinted by thin bars.
                p.side_rect_raw(s, w + 0.002, a, b, 9.8, 14.8, glass(p.night));
                let n = ((b - a) / 0.3).round().max(1.0) as usize;
                for k in 1..n {
                    let u = a + (b - a) * k as f32 / n as f32;
                    p.side_rect(s, w + 0.003, u - 0.004, u + 0.004, 9.8, 14.8, palette::shade(palette::rgb(0x1a, 0x1e, 0x24), sh));
                }
            } else {
                let pitch = if saloon { 0.27 } else { 0.15 };
                let n = ((b - a) / pitch).round().max(1.0) as usize;
                windows(p, s, w, a, b, 10.0, 14.5, n, palette::shade(lv.body, sh * 0.8));
            }
        }
        // An EMU cab: the side windscreen wraps round.
        if cab_front {
            p.side_rect_raw(s, w + 0.002, l - 0.20, l - 0.02, 10.0, 15.0, glass(false));
        }
    }
    // Ends: a gangway on a coach, a cab front on an EMU cab.
    for e in [-1.0f32, 1.0] {
        if !p.end_vis(e) {
            continue;
        }
        let sh = p.end_shade(e);
        if cab_front && e > 0.0 {
            // Windscreen across the front, the livery's band under it, lamps.
            p.end_rect_raw(e, l + 0.002, -w * 0.85, w * 0.85, 10.0, 15.5, palette::rgb(0x16, 0x1a, 0x22));
            p.end_rect(e, l + 0.002, -w, w, 6.0, 8.6, palette::shade(lv.stripe, sh));
            p.end_rect(e, l + 0.003, -w * 0.15, w * 0.15, 5.4, 9.5, palette::shade(lv.trim, sh));
        } else {
            p.end_rect(e, l + 0.002, -w * 0.3, w * 0.3, z0 + 1.0, 15.0, palette::shade(palette::rgb(0x2a, 0x28, 0x26), sh));
        }
    }
    if wires && model == Model::EmuMid {
        pantograph(p, 0.0, z1 + 1.5);
    }
}

/// B188: a double-deck multiple unit: a taller body with two rows of windows,
/// the doors on the lower deck between them.
fn double_deck(p: &mut Pen, model: Model, lv: Livery, l: f32, open_side: f32, wires: bool) {
    let w = BODY_W;
    p.chassis(l, w, l * 0.72, false);
    let (z0, z1) = (4.6, 21.5);
    p.cuboid(-l, l, w, z0, z1, lv.stripe, lv.roof);
    p.cuboid(-l + 0.03, l - 0.03, w * 0.8, z1, z1 + 1.0, palette::shade(lv.roof, 0.92), palette::shade(lv.roof, 1.1));
    let cab_front = model == Model::EmuCab;
    for s in [-1.0f32, 1.0] {
        if !p.side_vis(s) {
            continue;
        }
        let sh = p.side_shade(s);
        // The upper deck in the colour, the lower in white.
        p.side_rect(s, w + 0.001, -l, l, 13.0, z1, palette::shade(lv.body, sh));
        let g = glass(p.night);
        let start = if cab_front { -l + 0.06 } else { -l + 0.08 };
        let end = if cab_front { l - 0.26 } else { l - 0.08 };
        // Upper windows, a ribbon broken by pillars.
        p.side_rect_raw(s, w + 0.002, start, end, 15.0, 19.6, g);
        let n = ((end - start) / 0.22).round().max(1.0) as usize;
        for k in 1..n {
            let u = start + (end - start) * k as f32 / n as f32;
            p.side_rect(s, w + 0.003, u - 0.006, u + 0.006, 15.0, 19.6, palette::shade(lv.body, sh * 0.8));
        }
        // Lower windows between the doors.
        let doors = open_side == s;
        for &(a, b) in &[(start, -0.55 * l), (-0.30 * l, 0.30 * l), (0.55 * l, end)] {
            if b > a + 0.05 {
                windows(p, s, w, a, b, 7.6, 11.6, ((b - a) / 0.22).round().max(1.0) as usize, palette::shade(lv.stripe, sh * 0.8));
            }
        }
        for &c in &[-0.43f32, 0.43] {
            let c = c * l;
            let col = if doors {
                if p.night { palette::shade(pal::WINDOW_LIT, 0.85) } else { palette::rgb(0x1e, 0x1c, 0x1a) }
            } else {
                palette::shade(lv.body, sh * 0.85)
            };
            if doors && p.night {
                p.side_rect_raw(s, w + 0.002, c - 0.09, c + 0.09, z0 + 0.6, 12.4, col);
            } else {
                p.side_rect(s, w + 0.002, c - 0.09, c + 0.09, z0 + 0.6, 12.4, col);
                p.side_rect_raw(s, w + 0.003, c - 0.05, c + 0.05, 8.5, 11.5, glass(p.night));
            }
        }
        if cab_front {
            p.side_rect_raw(s, w + 0.002, l - 0.22, l - 0.03, 13.5, 19.0, glass(false));
        }
    }
    for e in [-1.0f32, 1.0] {
        if !p.end_vis(e) {
            continue;
        }
        let sh = p.end_shade(e);
        if cab_front && e > 0.0 {
            p.end_rect_raw(e, l + 0.002, -w * 0.85, w * 0.85, 13.5, 19.5, palette::rgb(0x16, 0x1a, 0x22));
            p.end_rect(e, l + 0.002, -w, w, 6.0, 9.0, palette::shade(lv.trim, sh));
        } else {
            p.end_rect(e, l + 0.002, -w * 0.3, w * 0.3, z0 + 1.0, 19.0, palette::shade(palette::rgb(0x2a, 0x28, 0x26), sh));
        }
    }
    if wires && model == Model::EmuMid {
        pantograph(p, 0.0, z1 + 1.0);
    }
}

/// A pantograph raised to the contact wire (24 px up, `transit::draw_catenary_tile`).
fn pantograph(p: &mut Pen, u: f32, z: f32) {
    let steel = palette::rgb(0x8a, 0x8e, 0x96);
    let top = 24.0;
    p.cuboid(u - 0.06, u + 0.06, 0.08, z, z + 0.8, palette::rgb(0x4a, 0x4e, 0x56), palette::rgb(0x5a, 0x5e, 0x66));
    p.line((u - 0.08, 0.0, z + 0.8), (u + 0.02, 0.0, (z + top) * 0.5 + 1.0), steel);
    p.line((u + 0.02, 0.0, (z + top) * 0.5 + 1.0), (u - 0.03, 0.0, top), steel);
    p.line((u - 0.03, -0.12, top), (u - 0.03, 0.12, top), palette::rgb(0x3a, 0x3e, 0x44));
}

/// B188 variants: 0 the clerestory saloon, 1 the four-wheeled compartment
/// coach (a plain arched roof, more doors).
fn wood_coach(p: &mut Pen, lv: Livery, l: f32, open_side: f32, var: u8) {
    let w = BODY_W * 0.92;
    p.chassis(l, w, l * 0.62, true);
    let (z0, z1) = (5.0, 15.0);
    p.cuboid(-l, l, w, z0, z1, lv.body, lv.roof);
    if var == 1 {
        // A plain arched roof.
        p.cuboid(-l + 0.01, l - 0.01, w * 0.95, z1, z1 + 1.0, palette::shade(lv.roof, 0.88), palette::shade(lv.roof, 1.0));
        p.poly(&[(-l + 0.03, -w * 0.45, z1 + 1.6), (l - 0.03, -w * 0.45, z1 + 1.6), (l - 0.03, w * 0.45, z1 + 1.6), (-l + 0.03, w * 0.45, z1 + 1.6)], palette::shade(lv.roof, 1.12));
        // Oil-lamp pots along the roof.
        for k in [-0.5f32, 0.0, 0.5] {
            p.dot((k * l, 0.0, z1 + 2.0), palette::rgb(0x2a, 0x2a, 0x2c));
        }
    } else {
        // Clerestory roof: a raised lantern down the middle.
        p.cuboid(-l + 0.02, l - 0.02, w * 1.05, z1, z1 + 1.0, palette::shade(lv.roof, 0.85), lv.roof);
        p.cuboid(-l + 0.10, l - 0.10, w * 0.45, z1 + 1.0, z1 + 3.0, palette::shade(lv.roof, 0.95), palette::shade(lv.roof, 1.12));
    }
    for s in [-1.0f32, 1.0] {
        if !p.side_vis(s) {
            continue;
        }
        let sh = p.side_shade(s);
        let doors = open_side == s;
        // Panelling: a lining band and the compartment doors.
        p.side_rect(s, w + 0.001, -l, l, 8.4, 9.0, palette::shade(lv.stripe, sh * 0.9));
        p.side_rect(s, w + 0.001, -l, l, z0, z0 + 0.8, palette::shade(lv.body, sh * 0.7));
        let n = if var == 1 { 6 } else { 5 };
        let span = 2.0 * l / n as f32;
        for i in 0..n {
            let a = -l + span * i as f32;
            // Door (panel) then a window pair.
            let dc = if doors && (i == 1 || i == 3) {
                if p.night { pal::WINDOW_LIT } else { palette::rgb(0x1e, 0x1a, 0x16) }
            } else {
                palette::shade(lv.body, sh * 0.78)
            };
            if doors && p.night && (i == 1 || i == 3) {
                p.side_rect_raw(s, w + 0.002, a + 0.02, a + 0.07, z0 + 0.8, 13.6, dc);
            } else {
                p.side_rect(s, w + 0.002, a + 0.02, a + 0.07, z0 + 0.8, 13.6, dc);
            }
            p.side_rect_raw(s, w + 0.002, a + 0.10, a + span - 0.03, 10.0, 13.4, glass(p.night));
        }
    }
    for e in [-1.0f32, 1.0] {
        if p.end_vis(e) {
            let sh = p.end_shade(e);
            p.end_rect(e, l + 0.002, -w * 0.25, w * 0.25, z0 + 1.0, 13.0, palette::shade(lv.body, sh * 0.7));
        }
    }
}

/// B188 steam variants: 0 the mixed-traffic engine (three coupled wheels and a
/// pony truck), 1 the small early engine (two coupled wheels, a tall copper-
/// capped chimney), 2 the express engine (two big driving wheels, smoke
/// deflectors, a fat boiler), 3 the heavy goods engine (four small coupled
/// wheels, a short chimney).
fn steam(p: &mut Pen, lv: Livery, l: f32, var: u8) {
    let w = BODY_W * 0.95;
    let frame = palette::rgb(0x22, 0x20, 0x20);
    // (driving wheel positions as a share of the length, radius), pony, trailing.
    let (drivers, r_drive, pony, trailing): (&[f32], f32, bool, bool) = match var {
        1 => (&[-0.30, 0.06], 3.0, false, false),
        2 => (&[-0.36, 0.04], 4.3, true, true),
        3 => (&[-0.50, -0.24, 0.02, 0.28], 2.8, false, false),
        _ => (&[-0.42, -0.12, 0.18], 3.4, true, false),
    };
    let (boiler_r, boiler_z, chim_top) = match var {
        1 => (0.54, 4.0, 25.5),
        2 => (0.70, 5.2, 21.5),
        3 => (0.66, 4.8, 21.0),
        _ => (0.62, 4.6, 23.0),
    };
    // Frames and the red buffer beam at the front.
    p.cuboid(-l + 0.04, l - 0.02, w * 0.70, 2.5, 6.0, frame, frame);
    for s in [-1.0f32, 1.0] {
        if p.side_vis(s) {
            for &u in drivers {
                p.wheel(s, w * 0.72, u * l * 1.25, r_drive, lv.trim);
            }
            if pony {
                p.wheel(s, w * 0.72, l * 0.74, 2.0, lv.trim);
            }
            if trailing {
                p.wheel(s, w * 0.72, -l * 0.78, 2.2, lv.trim);
            }
            // The coupling rod.
            let (a, b) = (drivers[0], drivers[drivers.len() - 1]);
            p.line((a * l * 1.25, s * w * 0.74, r_drive), (b * l * 1.25, s * w * 0.74, r_drive), palette::rgb(0xa8, 0xa8, 0xa4));
        }
    }
    // Running board along the top of the frames.
    p.cuboid(-l + 0.04, l - 0.02, w, 6.0, 7.0, palette::rgb(0x2a, 0x2a, 0x2c), palette::shade(lv.body, 0.9));
    // Boiler from the cab to the smokebox; smokebox darker.
    let zc = 7.0 + boiler_z;
    p.barrel(-l * 0.30, l * 0.72, w * boiler_r, zc, boiler_z, lv.body);
    p.barrel(l * 0.72, l * 0.94, w * (boiler_r + 0.04), zc, boiler_z + 0.3, palette::rgb(0x26, 0x26, 0x2a));
    if var == 2 {
        // Smoke deflectors: tall plates either side of the smokebox.
        for s in [-1.0f32, 1.0] {
            if p.side_vis(s) {
                let c = palette::shade(lv.body, p.side_shade(s) * 0.85);
                p.side_rect(s, w * 0.98, l * 0.66, l * 0.96, 7.0, zc + boiler_z + 1.0, c);
            }
        }
    }
    // Boiler bands (brass).
    for b in [-0.1f32, 0.25, 0.55] {
        for s in [-1.0f32, 1.0] {
            if p.side_vis(s) {
                p.line((b * l, s * w * 0.62, zc - 3.0), (b * l, s * w * 0.62, zc + 3.5), lv.stripe);
            }
        }
    }
    // Chimney, dome and safety valve. The early engine's chimney is tall with
    // a copper cap.
    p.cuboid(l * 0.80, l * 0.90, 0.045, zc + 3.5, chim_top, palette::rgb(0x1e, 0x1e, 0x22), palette::rgb(0x10, 0x10, 0x12));
    let cap = if var == 1 { palette::rgb(0xb8, 0x6a, 0x3a) } else { palette::rgb(0x2a, 0x2a, 0x2e) };
    p.cuboid(l * 0.78, l * 0.92, 0.06, chim_top - 1.0, chim_top, cap, palette::shade(cap, 0.7));
    p.cuboid(l * 0.30, l * 0.42, 0.05, zc + 3.5, zc + boiler_z + 2.5, lv.stripe, palette::shade(lv.stripe, 1.1));
    // Cab at the back.
    let (c0, c1) = (-l + 0.02, -l * 0.30);
    let cab_roof = palette::mix(lv.roof, lv.body, 0.45);
    p.cuboid(c0, c1, w, 6.0, 18.5, lv.body, cab_roof);
    p.cuboid(c0 - 0.02, c1 + 0.02, w * 1.03, 18.5, 19.3, palette::shade(cab_roof, 0.8), palette::shade(cab_roof, 1.25));
    // The spectacle plates: round windows either side of the boiler.
    for e in [-1.0f32, 1.0] {
        if p.end_vis(e) {
            let u = if e > 0.0 { c1 } else { c0 };
            for v in [-w * 0.6, w * 0.6] {
                p.poly_raw(&[(u + e * 0.002, v - 0.04, 15.0), (u + e * 0.002, v + 0.04, 15.0), (u + e * 0.002, v + 0.04, 17.0), (u + e * 0.002, v - 0.04, 17.0)], glass(p.night));
            }
        }
    }
    for s in [-1.0f32, 1.0] {
        if p.side_vis(s) {
            p.side_rect_raw(s, w + 0.002, c0 + 0.06, c1 - 0.07, 12.0, 16.5, glass(p.night));
            p.side_rect(s, w + 0.002, c0, c1, 9.0, 9.8, palette::shade(lv.stripe, p.side_shade(s)));
        }
    }
    // Front buffer beam (red), buffers and the lamp.
    p.cuboid(l - 0.02, l + 0.01, w * 0.95, 3.0, 6.0, lv.trim, lv.trim);
    for e in [1.0f32, -1.0] {
        let (a, b) = if e > 0.0 { (l, l + 0.05) } else { (-l - 0.05, -l) };
        for s in [-1.0f32, 1.0] {
            let v = s * w * 0.55;
            p.poly(&[(a, v - 0.03, 4.0), (b, v - 0.03, 4.0), (b, v + 0.03, 5.6), (a, v + 0.03, 5.6)], palette::rgb(0x48, 0x46, 0x44));
        }
    }
}

fn tender(p: &mut Pen, lv: Livery, l: f32) {
    let w = BODY_W * 0.92;
    p.chassis(l, w, l * 0.55, true);
    p.cuboid(-l, l, w, 5.0, 14.0, lv.body, lv.body);
    // Coal heaped in the top.
    let coal = palette::rgb(0x1a, 0x1a, 0x1c);
    p.poly(&[(-l + 0.05, -w + 0.03, 14.0), (l - 0.05, -w + 0.03, 14.0), (l - 0.05, w - 0.03, 14.0), (-l + 0.05, w - 0.03, 14.0)], coal);
    p.cuboid(-l * 0.2, l * 0.7, w * 0.6, 14.0, 15.5, coal, palette::rgb(0x2e, 0x2e, 0x32));
    for s in [-1.0f32, 1.0] {
        if p.side_vis(s) {
            let sh = p.side_shade(s);
            p.side_rect(s, w + 0.001, -l, l, 9.0, 9.8, palette::shade(lv.stripe, sh));
            p.side_rect(s, w + 0.001, -l, l, 13.2, 14.0, palette::shade(lv.body, sh * 0.75));
        }
    }
}

/// B188: a raked cab nose at end `e`: the body stops `d` short of the end,
/// and a sloped windscreen runs from the roof down to the nose at `zn`.
fn raked_nose(p: &mut Pen, lv: Livery, l: f32, w: f32, z0: f32, z1: f32, zn: f32, d: f32, e: f32) {
    let ub = e * (l - d);
    let ue = e * l;
    let (a, b) = if e > 0.0 { (ub, ue) } else { (ue, ub) };
    // The nose under the windscreen.
    p.cuboid(a, b, w, z0, zn, lv.body, lv.body);
    for s in [-1.0f32, 1.0] {
        if p.side_vis(s) {
            let c = palette::shade(lv.body, p.side_shade(s));
            p.poly(&[(ub, s * w, zn), (ue, s * w, zn), (ub, s * w, z1)], c);
            // The side window of the cab, following the rake.
            p.poly_raw(&[(ub + e * 0.01, s * (w + 0.002), zn + 1.0), (ub + e * (d * 0.62), s * (w + 0.002), zn + 1.0), (ub + e * 0.01, s * (w + 0.002), z1 - 1.0)], glass(false));
        }
    }
    // The windscreen: dark glass with the livery's band under it.
    let shade = if p.end_vis(e) { 1.0 } else { 0.7 };
    p.poly_raw(&[(ub, -w * 0.92, z1 - 0.3), (ub, w * 0.92, z1 - 0.3), (ue, w * 0.92, zn + 0.6), (ue, -w * 0.92, zn + 0.6)], palette::shade(palette::rgb(0x16, 0x1a, 0x22), shade));
    if p.end_vis(e) {
        let sh = p.end_shade(e);
        p.end_rect(e, l + 0.002, -w, w, z0 + 0.5, zn - 0.2, palette::shade(lv.stripe, sh));
        p.end_rect(e, l + 0.003, -w * 0.25, w * 0.25, z0 + 0.5, zn - 1.0, palette::shade(lv.trim, sh));
    }
}

/// B188 engine variants. Diesel: 0 the twin-cab engine, 1 the hood unit (one
/// tall cab at the back, a long low bonnet), 2 the modern engine (raked cabs),
/// 3 the heavy freight engine (more louvres and fans). Electric: 0 the boxy
/// engine, 1 the high-speed engine with raked noses.
fn engine(p: &mut Pen, model: Model, lv: Livery, l: f32, wires: bool, var: u8) {
    let w = BODY_W;
    p.chassis(l, w, l * 0.68, false);
    let elec = model == Model::ElecLoco;
    if !elec && var == 1 {
        hood_unit(p, lv, l);
        return;
    }
    if (elec && var == 1) || (!elec && var == 2) {
        let (z0, z1, zn, d) = (5.0, 17.0, 10.5, 0.24);
        for e in [-1.0f32, 1.0] {
            if !p.end_vis(e) {
                raked_nose(p, lv, l, w, z0, z1, zn, d, e);
            }
        }
        p.cuboid(-l + d, l - d, w, z0, z1, lv.body, lv.roof);
        for s in [-1.0f32, 1.0] {
            if p.side_vis(s) {
                let sh = p.side_shade(s);
                p.side_rect(s, w + 0.001, -l + d, l - d, 6.5, 9.0, palette::shade(lv.stripe, sh));
                for i in 0..6 {
                    let u = -l * 0.42 + l * 0.84 * i as f32 / 5.0;
                    p.side_rect(s, w + 0.002, u - 0.03, u + 0.03, 11.0, 15.0, palette::shade(lv.body, sh * 0.7));
                }
            }
        }
        for e in [-1.0f32, 1.0] {
            if p.end_vis(e) {
                raked_nose(p, lv, l, w, z0, z1, zn, d, e);
            }
        }
        if elec {
            for u in [0.42f32, -0.42] {
                if wires && u > 0.0 {
                    pantograph(p, l * u, z1);
                } else {
                    p.cuboid(l * u - 0.08, l * u + 0.08, 0.08, z1, z1 + 0.8, palette::rgb(0x4a, 0x4e, 0x56), palette::rgb(0x6a, 0x6e, 0x76));
                }
            }
        } else {
            for u in [-0.25f32, 0.25] {
                p.cuboid(u * l - 0.08, u * l + 0.08, 0.09, z1, z1 + 0.7, palette::rgb(0x2a, 0x2a, 0x2c), palette::rgb(0x40, 0x42, 0x46));
            }
        }
        return;
    }
    let heavy = !elec && var == 3;
    let (z0, z1) = (5.0, 17.5);
    p.cuboid(-l, l, w, z0, z1, lv.body, lv.roof);
    p.cuboid(-l + 0.10, l - 0.10, w * 0.8, z1, z1 + 1.2, palette::shade(lv.roof, 0.9), palette::shade(lv.roof, 1.1));
    let elec = model == Model::ElecLoco;
    for s in [-1.0f32, 1.0] {
        if !p.side_vis(s) {
            continue;
        }
        let sh = p.side_shade(s);
        p.side_rect(s, w + 0.001, -l, l, 7.0, 8.8, palette::shade(lv.stripe, sh));
        // Grilles / louvres between the cabs.
        let n = if elec || heavy { 9 } else { 5 };
        for i in 0..n {
            let u = -l * 0.55 + (l * 1.1) * i as f32 / (n - 1) as f32;
            p.side_rect(s, w + 0.002, u - 0.025, u + 0.025, 10.0, 15.5, palette::shade(lv.body, sh * 0.62));
        }
        // Cab side windows at both ends, cab doors.
        for e in [-1.0f32, 1.0] {
            let (a, b) = if e > 0.0 { (l - 0.18, l - 0.04) } else { (-l + 0.04, -l + 0.18) };
            p.side_rect_raw(s, w + 0.002, a, b, 11.5, 15.5, glass(false));
            let (da, db) = if e > 0.0 { (l - 0.27, l - 0.20) } else { (-l + 0.20, -l + 0.27) };
            p.side_rect(s, w + 0.002, da, db, z0 + 1.0, 15.5, palette::shade(lv.body, sh * 0.8));
        }
    }
    // Cab fronts at both ends: windscreens, a warning panel.
    for e in [-1.0f32, 1.0] {
        if !p.end_vis(e) {
            continue;
        }
        let sh = p.end_shade(e);
        p.end_rect_raw(e, l + 0.002, -w * 0.8, -0.02, 12.0, 16.0, palette::rgb(0x16, 0x1a, 0x22));
        p.end_rect_raw(e, l + 0.002, 0.02, w * 0.8, 12.0, 16.0, palette::rgb(0x16, 0x1a, 0x22));
        p.end_rect(e, l + 0.002, -w, w, 5.5, 10.5, palette::shade(lv.trim, sh));
    }
    // Roof fans on a diesel; pantographs on an electric.
    if elec {
        if wires {
            pantograph(p, l * 0.55, z1 + 1.2);
        } else {
            p.cuboid(l * 0.45, l * 0.65, 0.08, z1 + 1.2, z1 + 2.0, palette::rgb(0x4a, 0x4e, 0x56), palette::rgb(0x6a, 0x6e, 0x76));
        }
        p.cuboid(-l * 0.65, -l * 0.45, 0.08, z1 + 1.2, z1 + 2.0, palette::rgb(0x4a, 0x4e, 0x56), palette::rgb(0x6a, 0x6e, 0x76));
    } else {
        let fans: &[f32] = if heavy { &[-0.5, -0.25, 0.0, 0.25, 0.5] } else { &[-0.35, 0.0, 0.35] };
        for &u in fans {
            p.cuboid(u * l - 0.07, u * l + 0.07, 0.09, z1 + 1.2, z1 + 1.8, palette::rgb(0x2a, 0x2a, 0x2c), palette::rgb(0x1e, 0x1e, 0x20));
        }
    }
}

/// B188: a hood unit: a tall cab at the back and a long, narrower bonnet ahead
/// of it with louvres, a short nose at the front.
fn hood_unit(p: &mut Pen, lv: Livery, l: f32) {
    let w = BODY_W;
    let hw = w * 0.74;
    let (z0, zh, zc) = (5.0, 14.0, 18.0);
    let cab = (-l + 0.02, -l + 0.40);
    // Walkway along the frame.
    p.cuboid(-l, l, w, z0, z0 + 0.8, palette::rgb(0x2e, 0x2e, 0x30), palette::shade(lv.body, 0.7));
    let draw_hood = |p: &mut Pen| {
        p.cuboid(cab.1, l - 0.04, hw, z0 + 0.8, zh, lv.body, palette::shade(lv.roof, 1.05));
        for s in [-1.0f32, 1.0] {
            if p.side_vis(s) {
                let sh = p.side_shade(s);
                for i in 0..7 {
                    let u = cab.1 + 0.08 + (l - 0.16 - cab.1) * i as f32 / 6.0;
                    p.side_rect(s, hw + 0.002, u - 0.025, u + 0.025, 8.0, 12.5, palette::shade(lv.body, sh * 0.62));
                }
                p.side_rect(s, hw + 0.001, cab.1, l - 0.04, 6.4, 7.4, palette::shade(lv.stripe, sh));
            }
        }
        // Exhaust stack and a fan on the bonnet.
        p.cuboid(l * 0.30 - 0.03, l * 0.30 + 0.03, 0.03, zh, zh + 1.6, palette::rgb(0x1e, 0x1e, 0x20), palette::rgb(0x10, 0x10, 0x12));
        p.cuboid(l * 0.02 - 0.07, l * 0.02 + 0.07, 0.08, zh, zh + 0.6, palette::rgb(0x2a, 0x2a, 0x2c), palette::rgb(0x1e, 0x1e, 0x20));
        if p.end_vis(1.0) {
            let sh = p.end_shade(1.0);
            p.end_rect(1.0, l - 0.04 + 0.002, -hw, hw, z0 + 1.0, zh - 1.0, palette::shade(lv.trim, sh));
        }
    };
    let draw_cab = |p: &mut Pen| {
        p.cuboid(cab.0, cab.1, w, z0 + 0.8, zc, lv.body, lv.roof);
        p.cuboid(cab.0 - 0.01, cab.1 + 0.01, w * 1.03, zc, zc + 0.8, palette::shade(lv.roof, 0.85), palette::shade(lv.roof, 1.15));
        for s in [-1.0f32, 1.0] {
            if p.side_vis(s) {
                p.side_rect_raw(s, w + 0.002, cab.0 + 0.06, cab.1 - 0.06, 12.5, 16.5, glass(false));
                p.side_rect(s, w + 0.001, cab.0, cab.1, 8.0, 9.4, palette::shade(lv.stripe, p.side_shade(s)));
            }
        }
        for e in [-1.0f32, 1.0] {
            if p.end_vis(e) {
                let u = if e > 0.0 { cab.1 } else { cab.0 };
                let off = if e > 0.0 { u - 0.0 } else { u };
                p.poly_raw(&[(off + e * 0.002, -w * 0.8, 13.0), (off + e * 0.002, w * 0.8, 13.0), (off + e * 0.002, w * 0.8, 16.8), (off + e * 0.002, -w * 0.8, 16.8)], palette::rgb(0x16, 0x1a, 0x22));
            }
        }
    };
    // Painter's order: whichever is further from the camera first.
    if p.end_vis(1.0) {
        draw_cab(p);
        draw_hood(p);
    } else {
        draw_hood(p);
        draw_cab(p);
    }
}

/// B188 variants. Steel van: 0 the ribbed goods van, 1 the travelling post van
/// (smooth sides, a yellow band, a row of small windows), 2 the insulated van
/// (smooth white sides, a refrigeration unit at one end). Wooden van: 1 a plain
/// sliding-door grain van.
fn van(p: &mut Pen, model: Model, lv: Livery, l: f32, var: u8) {
    let wood = model == Model::WoodVan;
    let w = BODY_W * if wood { 0.9 } else { 1.0 };
    p.chassis(l, w, l * if wood { 0.6 } else { 0.7 }, wood);
    let (z0, z1) = (5.0, if wood { 14.0 } else { 16.0 });
    p.cuboid(-l, l, w, z0, z1, lv.body, lv.roof);
    // Curved roof.
    p.poly(&[(-l, -w * 0.5, z1 + 1.4), (l, -w * 0.5, z1 + 1.4), (l, w * 0.5, z1 + 1.4), (-l, w * 0.5, z1 + 1.4)], palette::shade(lv.roof, 1.1));
    for s in [-1.0f32, 1.0] {
        if !p.side_vis(s) {
            continue;
        }
        let sh = p.side_shade(s);
        p.side_rect(s, w + 0.001, -l, l, z1 - 0.8, z1 + 1.2, palette::shade(lv.roof, sh));
        if wood {
            // Planks and an X-braced door.
            for z in [7.0f32, 9.0, 11.0, 13.0] {
                p.line((-l, s * (w + 0.002), z), (l, s * (w + 0.002), z), palette::shade(lv.body, sh * 0.8));
            }
            let (a, b) = (-0.14f32, 0.14f32);
            p.side_rect(s, w + 0.002, a, b, z0 + 0.5, z1 - 0.5, palette::shade(lv.body, sh * 0.88));
            if var == 1 {
                // A sliding door on a rail, no bracing.
                p.line((a - 0.08, s * (w + 0.003), z1 - 0.4), (b + 0.08, s * (w + 0.003), z1 - 0.4), palette::rgb(0x2a, 0x26, 0x22));
                p.line((0.0, s * (w + 0.003), z0 + 1.0), (0.0, s * (w + 0.003), z1 - 1.0), palette::shade(lv.body, sh * 0.7));
            } else {
                p.line((a, s * (w + 0.003), z0 + 0.5), (b, s * (w + 0.003), z1 - 0.5), lv.stripe);
                p.line((a, s * (w + 0.003), z1 - 0.5), (b, s * (w + 0.003), z0 + 0.5), lv.stripe);
            }
        } else if var == 1 {
            // The post van: a yellow band, small windows high up, two doors.
            p.side_rect(s, w + 0.002, -l, l, 8.6, 10.0, palette::shade(lv.stripe, sh));
            for i in 0..5 {
                let u = -l * 0.75 + l * 1.5 * i as f32 / 4.0;
                p.side_rect_raw(s, w + 0.003, u - 0.05, u + 0.05, 12.2, 14.0, glass(p.night));
            }
            for c in [-0.36f32, 0.36] {
                p.side_rect(s, w + 0.003, c * l * 2.0 * 0.5 - 0.08, c * l * 2.0 * 0.5 + 0.08, z0 + 0.5, z1 - 0.5, palette::shade(lv.body, sh * 0.84));
            }
        } else if var == 2 {
            // The insulated van: grooves, plug doors, the band, the cold unit.
            for z in [8.0f32, 11.0, 14.0] {
                p.line((-l, s * (w + 0.002), z), (l, s * (w + 0.002), z), palette::shade(lv.body, sh * 0.9));
            }
            p.side_rect(s, w + 0.002, -l, l, 6.2, 7.4, palette::shade(lv.stripe, sh));
            p.side_rect(s, w + 0.003, -0.16, 0.16, z0 + 1.6, z1 - 1.0, palette::shade(lv.body, sh * 0.93));
            p.side_rect(s, w + 0.004, 0.10, 0.12, 9.5, 12.0, palette::rgb(0x6a, 0x6a, 0x6a));
            // The refrigeration unit's grille at one end.
            let grille = palette::shade(palette::rgb(0x4a, 0x4c, 0x50), sh);
            p.side_rect(s, w + 0.003, -l + 0.05, -l + 0.26, 7.8, 14.2, grille);
            for z in [9.0f32, 10.5, 12.0, 13.5] {
                p.line((-l + 0.06, s * (w + 0.004), z), (-l + 0.25, s * (w + 0.004), z), palette::shade(palette::rgb(0x26, 0x28, 0x2a), sh));
            }
        } else {
            // Ribs and a sliding door.
            let n = 9;
            for i in 0..=n {
                let u = -l + 2.0 * l * i as f32 / n as f32;
                p.line((u, s * (w + 0.002), z0 + 0.5), (u, s * (w + 0.002), z1 - 0.5), palette::shade(lv.body, sh * 1.18));
            }
            p.side_rect(s, w + 0.003, -0.22, 0.22, z0 + 0.5, z1 - 0.5, palette::shade(lv.body, sh * 0.82));
            p.side_rect(s, w + 0.004, -0.03, 0.03, 9.0, 10.5, lv.stripe);
        }
    }
}

/// B188 hopper variants: 0 the coal hopper, 1 the covered grain hopper (a
/// closed roof with hatches), 2 the low ore tippler (a red-brown heap).
fn open_wagon(p: &mut Pen, model: Model, lv: Livery, l: f32, var: u8) {
    let wood = model == Model::WoodOpen;
    let w = BODY_W * if wood { 0.9 } else { 1.0 };
    p.chassis(l, w, l * if wood { 0.6 } else { 0.7 }, wood);
    let z0 = 5.0;
    if !wood && var == 1 {
        // A covered hopper: sloped ends, a closed roof with a row of hatches,
        // and the discharge chutes underneath.
        let z1 = 16.0;
        p.cuboid(-l + 0.04, l - 0.04, w, z0 + 1.5, z1, lv.body, lv.roof);
        p.cuboid(-l + 0.10, l - 0.10, w * 0.5, z1, z1 + 1.0, palette::shade(lv.roof, 0.9), palette::shade(lv.roof, 1.12));
        for k in 0..4 {
            let u = -l * 0.6 + l * 1.2 * k as f32 / 3.0;
            p.dot((u, 0.0, z1 + 1.2), palette::shade(lv.body, 0.6));
        }
        for s in [-1.0f32, 1.0] {
            if p.side_vis(s) {
                let sh = p.side_shade(s);
                for i in 0..=8 {
                    let u = -l + 0.04 + (2.0 * l - 0.08) * i as f32 / 8.0;
                    p.line((u, s * (w + 0.002), z0 + 1.6), (u, s * (w + 0.002), z1 - 0.3), palette::shade(lv.body, sh * 0.82));
                }
                for c in [-0.35f32, 0.0, 0.35] {
                    p.poly(&[(c * l - 0.10, s * w * 0.8, z0 + 1.5), (c * l + 0.10, s * w * 0.8, z0 + 1.5), (c * l, s * w * 0.8, z0 - 0.5)], palette::shade(lv.body, sh * 0.7));
                }
            }
        }
        return;
    }
    let z1 = if wood { 11.0 } else if var == 2 { 12.0 } else { 15.0 };
    // The walls (a box with its top open: the load shows inside).
    p.cuboid(-l, l, w, z0, z1, lv.body, lv.roof);
    let load = if wood { palette::rgb(0x2a, 0x28, 0x26) } else { lv.roof };
    p.poly(&[(-l + 0.04, -w + 0.03, z1 - 0.2), (l - 0.04, -w + 0.03, z1 - 0.2), (l - 0.04, w - 0.03, z1 - 0.2), (-l + 0.04, w - 0.03, z1 - 0.2)], load);
    // Heaped coal/ore.
    p.cuboid(-l * 0.7, l * 0.7, w * 0.6, z1 - 0.2, z1 + 1.2, palette::shade(load, 0.9), palette::shade(load, 1.3));
    for s in [-1.0f32, 1.0] {
        if !p.side_vis(s) {
            continue;
        }
        let sh = p.side_shade(s);
        if wood {
            for z in [7.0f32, 9.0] {
                p.line((-l, s * (w + 0.002), z), (l, s * (w + 0.002), z), palette::shade(lv.body, sh * 0.8));
            }
            for u in [-0.5f32, 0.0, 0.5] {
                p.line((u * l, s * (w + 0.002), z0), (u * l, s * (w + 0.002), z1), palette::shade(lv.body, sh * 0.7));
            }
        } else {
            // A hopper: ribs and the sloped chutes under it.
            for i in 0..=6 {
                let u = -l + 2.0 * l * i as f32 / 6.0;
                p.line((u, s * (w + 0.002), z0 + 0.5), (u, s * (w + 0.002), z1 - 0.3), palette::shade(lv.body, sh * 0.72));
            }
            p.side_rect(s, w + 0.002, -l, l, z1 - 1.0, z1, palette::shade(lv.body, sh * 1.15));
        }
    }
}

/// B188 variants: 0 the tank wagon, 1 the bogie tanker (a fatter barrel, two
/// domes, a ladder).
fn tank(p: &mut Pen, lv: Livery, l: f32, var: u8) {
    let w = BODY_W;
    p.chassis(l, w, l * 0.70, false);
    if var == 1 {
        p.cuboid(-l, l, w * 0.95, 5.5, 6.5, palette::rgb(0x2e, 0x2e, 0x30), palette::rgb(0x3e, 0x3e, 0x40));
        p.barrel(-l + 0.02, l - 0.02, w * 0.97, 12.4, 5.9, lv.body);
        for u in [-0.32f32, 0.32] {
            p.cuboid(u - 0.06, u + 0.06, 0.06, 17.6, 19.2, palette::shade(lv.body, 0.9), palette::shade(lv.body, 1.1));
        }
        for s in [-1.0f32, 1.0] {
            if p.side_vis(s) {
                let sh = p.side_shade(s);
                p.side_rect(s, w * 0.98, -l + 0.06, l - 0.06, 11.0, 12.2, palette::shade(lv.stripe, sh));
                p.line((0.0, s * w * 0.99, 6.5), (0.0, s * w * 0.99, 17.5), palette::rgb(0x8a, 0x8a, 0x86));
            }
        }
        return;
    }
    // Walkway and the barrel.
    p.cuboid(-l, l, w * 0.95, 5.5, 6.5, palette::rgb(0x2e, 0x2e, 0x30), palette::rgb(0x3e, 0x3e, 0x40));
    p.barrel(-l + 0.03, l - 0.03, w * 0.85, 11.5, 5.0, lv.body);
    // Dome and the hazard band.
    p.cuboid(-0.07, 0.07, 0.07, 15.8, 17.5, palette::shade(lv.body, 0.9), palette::shade(lv.body, 1.1));
    for s in [-1.0f32, 1.0] {
        if p.side_vis(s) {
            p.side_rect(s, w * 0.86, -0.25, 0.25, 9.8, 11.0, palette::shade(lv.stripe, p.side_shade(s)));
        }
    }
}

fn flat(p: &mut Pen, lv: Livery, l: f32, era: u8) {
    let w = BODY_W;
    p.chassis(l, w, l * 0.70, false);
    p.cuboid(-l, l, w, 5.0, 6.5, lv.body, palette::shade(lv.body, 1.2));
    if era >= 1 {
        // A container: ribbed box with doors at one end.
        let c = lv.stripe;
        p.cuboid(-l + 0.06, l - 0.06, w * 0.95, 6.5, 16.0, c, palette::shade(c, 1.12));
        for s in [-1.0f32, 1.0] {
            if p.side_vis(s) {
                let sh = p.side_shade(s);
                for i in 0..=10 {
                    let u = -l + 0.06 + (2.0 * l - 0.12) * i as f32 / 10.0;
                    p.line((u, s * (w * 0.95 + 0.002), 7.0), (u, s * (w * 0.95 + 0.002), 15.5), palette::shade(c, sh * 0.8));
                }
            }
        }
    } else {
        // Timber: a stack of logs between stakes.
        let log = palette::rgb(0x8a, 0x5e, 0x36);
        for (k, z) in [(0.0f32, 6.5f32), (0.0, 9.0), (0.0, 11.5)] {
            let _ = k;
            p.barrel(-l + 0.08, l - 0.08, w * 0.8, z + 1.3, 1.3, log);
        }
        for s in [-1.0f32, 1.0] {
            for u in [-0.6f32, 0.0, 0.6] {
                p.line((u * l, s * w, 6.5), (u * l, s * w, 13.0), palette::rgb(0x3a, 0x2e, 0x22));
            }
        }
        // The cut ends.
        for e in [-1.0f32, 1.0] {
            if p.end_vis(e) {
                for z in [7.8f32, 10.3, 12.8] {
                    p.dot((e * (l - 0.08), 0.0, z), palette::rgb(0xd8, 0xb8, 0x82));
                }
            }
        }
    }
}

/// B188: what the years do to a unit's sides: grime along the bottom, then
/// streaks down from the roof, then rust. Drawn on the side planes in the
/// unit's own coordinates, so it stays put as the unit turns.
fn weather(p: &mut Pen, model: Model, lv: Livery, l: f32, var: u8, wear: u8) {
    if wear == 0 {
        return;
    }
    let (w, z0, z1) = match model {
        Model::SteamLoco | Model::Tank | Model::Flat => return,
        Model::Tender => (BODY_W * 0.92, 5.0, 14.0),
        Model::WoodCoach => (BODY_W * 0.92, 5.0, 15.0),
        Model::WoodVan => (BODY_W * 0.9, 5.0, 14.0),
        Model::WoodOpen => (BODY_W * 0.9, 5.0, 11.0),
        Model::Hopper => (BODY_W, 5.0, if var == 2 { 12.0 } else { 15.0 }),
        Model::BoxVan => (BODY_W, 5.0, 16.0),
        Model::EmuCab | Model::EmuMid if var == 2 => (BODY_W, 4.6, 21.5),
        Model::DieselLoco if var == 1 => (BODY_W * 0.74, 5.8, 14.0),
        _ => (BODY_W, 5.0, 17.0),
    };
    let dirt = palette::rgb(0x3a, 0x30, 0x26);
    let rust = palette::rgb(0x8a, 0x4a, 0x22);
    // Positions along the side, the same on every heading of this unit.
    let spots = [-0.78f32, -0.52, -0.21, 0.08, 0.33, 0.61, 0.86];
    for s in [-1.0f32, 1.0] {
        if !p.side_vis(s) {
            continue;
        }
        let sh = p.side_shade(s);
        let v = w + 0.004;
        // Grime thrown up from the track along the bottom.
        let band = 1.0 + wear as f32 * 0.7;
        p.side_rect(s, v, -l + 0.02, l - 0.02, z0, z0 + band, palette::shade(palette::mix(lv.body, dirt, 0.30 + 0.12 * wear as f32), sh));
        if wear >= 2 {
            // Streaks down from the gutter.
            for (k, &u) in spots.iter().enumerate() {
                let len = 2.0 + ((k * 7 + 3) % 4) as f32;
                p.line((u * l, s * v, z1 - 0.6), (u * l, s * v, z1 - 0.6 - len), palette::shade(palette::mix(lv.body, dirt, 0.45), sh));
            }
        }
        if wear >= 3 {
            // Rust blooms low on the sides and at the corners.
            for (k, &u) in spots.iter().enumerate().filter(|(k, _)| k % 2 == 0) {
                let zb = z0 + band + 0.2 + (k % 3) as f32 * 1.1;
                p.side_rect(s, v + 0.001, u * l - 0.035, u * l + 0.035, zb, zb + 1.4, palette::shade(rust, sh));
            }
            p.side_rect(s, v + 0.001, -l + 0.02, -l + 0.07, z0 + 1.0, z1 - 2.0, palette::shade(palette::mix(lv.body, rust, 0.55), sh));
        }
    }
}

// ---------------------------------------------------------------------------
// Per frame: the sprite, its lamps and the smoke.

/// Draw one unit at its pose. `depth`/`key` as the other movers.
#[allow(clippy::too_many_arguments)]
pub fn draw_unit(
    fb: &mut Framebuffer,
    stock: &Stock,
    cam: &crate::iso::Camera,
    z: i32,
    x: f32,
    y: f32,
    dir: (f32, f32),
    look: CarLook,
    night: bool,
    doors: f32,
    age: f32,
    key: u16,
    depth: &[u16],
) {
    // The depth key of the unit's nearest corner: a 1.4-tile car hangs over
    // the tiles either side of its centre, and keyed by its centre tile the
    // ground of a nearer tile rejected its end (a steam cab drawn as a roof
    // over grass).
    let key = {
        let (l, w) = (look.model.len() * 0.5, BODY_W);
        let reach = dir.0.abs() * l + dir.1.abs() * w;
        let reach_y = dir.1.abs() * l + dir.0.abs() * w;
        let d = ((x + reach * 0.999).floor() + (y + reach_y * 0.999).floor()) as i32;
        key.max(crate::actors::actor_key(d, 0))
    };
    let hi = heading_index(dir);
    // `doors`: the openness, its sign the side (+ left, - right).
    let side = if doors > 0.5 { 1 } else if doors < -0.5 { 2 } else { 0 };
    let s = stock.sprite(look, hi, night, side);
    let (sx, sy) = cam.project(x, y, z);
    fb.blit_sprite_depth(&s, sx as i32 - s.ax, sy as i32 - s.ay, key, depth);
    let k = scale_k();
    let l = look.model.len() * 0.5;
    let h = dir;
    let n = (-h.1, h.0);
    let at = |u: f32, v: f32, zz: f32| -> (f32, f32) {
        let wx = x + u * h.0 + v * n.0;
        let wy = y + u * h.1 + v * n.1;
        cam.project(wx, wy, z + (zz * k) as i32)
    };
    let front_vis = h.0 + h.1 > 0.0;
    let back_vis = !front_vis;
    // Lamps: white at the front of the train, red at the back. Lit by day as
    // a point, with a soft halo after dark.
    let lamp = |fb: &mut Framebuffer, p: (f32, f32), c: Color, halo: bool| {
        let (px, py) = (p.0 as i32, p.1 as i32);
        fb.put(px, py, c);
        if halo {
            for (dx, dy, a) in [(-1, 0, 0.55), (1, 0, 0.55), (0, -1, 0.5), (0, 1, 0.45), (-2, 0, 0.22), (2, 0, 0.22)] {
                fb.put_blended(px + dx, py + dy, c, a);
            }
        }
    };
    let (zl, w) = match look.model {
        Model::SteamLoco => (7.5, 0.0),
        Model::Tender => (11.0, 0.10),
        Model::WoodCoach | Model::WoodVan | Model::WoodOpen => (10.0, 0.10),
        Model::EmuCab => (7.6, 0.13),
        _ => (8.0, 0.13),
    };
    let rev = look.flags & flag::REVERSED != 0;
    // The model's own front is the travel front unless it is turned round.
    let (head_e, tail_e) = if rev { (-1.0f32, 1.0f32) } else { (1.0, -1.0) };
    let _ = (head_e, tail_e);
    if look.flags & flag::HEAD != 0 && front_vis {
        let c = pal::HEADLIGHT;
        if w == 0.0 {
            lamp(fb, at(l + 0.02, 0.0, zl), c, night);
        } else {
            lamp(fb, at(l + 0.01, -w, zl), c, night);
            lamp(fb, at(l + 0.01, w, zl), c, night);
        }
        if night {
            // A pool of light on the rails ahead.
            let (px, py) = at(l + 0.45, 0.0, 0.0);
            for dy in -2..=2 {
                for dx in -6..=6 {
                    let d = (dx as f32 / 6.0).powi(2) + (dy as f32 / 2.5).powi(2);
                    if d < 1.0 {
                        fb.add_blended(px as i32 + dx, py as i32 + dy, palette::rgb(0x8a, 0x7a, 0x50), 0.35 * (1.0 - d));
                    }
                }
            }
        }
    }
    if look.flags & flag::TAIL != 0 && back_vis {
        let c = if night { pal::EMERGENCY_RED } else { pal::TAILLIGHT };
        lamp(fb, at(-l - 0.01, -0.12, 8.0), c, night);
        lamp(fb, at(-l - 0.01, 0.12, 8.0), c, night);
    }
    let wear = look.livery >> 6;
    let var = (look.livery >> 2) & 3;
    // B188: a tired diesel smokes: dark puffs from the roof while it works.
    if look.model == Model::DieselLoco && wear >= 2 && look.flags & flag::MOVING != 0 {
        let (u, z) = if var == 1 { (l * 0.30, 16.0) } else { (l * 0.1, 19.5) };
        let base = at(u, 0.0, z);
        let back = {
            let b = at(u - 1.0, 0.0, z);
            (b.0 - base.0, b.1 - base.1)
        };
        let n = if wear >= 3 { 5 } else { 3 };
        for i in 0..n {
            let t = (age * 1.3 + i as f32 / n as f32).fract();
            let cx = base.0 + back.0 * 0.6 * t;
            let cy = base.1 + back.1 * 0.6 * t - 12.0 * t.sqrt() * k;
            let r = (1.5 + 3.0 * t) * k.max(0.7);
            let grey = palette::mix(palette::rgb(0x2a, 0x2a, 0x2c), palette::rgb(0x8a, 0x88, 0x86), t);
            let grey = if night { palette::shade(grey, 0.45) } else { grey };
            let a = (if wear >= 3 { 0.7 } else { 0.45 }) * (1.0 - t);
            let ri = r.ceil() as i32;
            for dy in -ri..=ri {
                for dx in -ri..=ri {
                    let d = ((dx * dx + dy * dy) as f32).sqrt() / r;
                    if d <= 1.0 {
                        fb.put_blended(cx as i32 + dx, cy as i32 + dy, grey, a * (1.0 - d * d * 0.6));
                    }
                }
            }
        }
    }
    // Steam: the smoke from the chimney, streaming back while it runs, rising
    // while it stands. Each puff is born small and dark and grows pale.
    if look.model == Model::SteamLoco {
        let moving = look.flags & flag::MOVING != 0;
        let top = match var {
            1 => 26.0,
            2 | 3 => 22.0,
            _ => 23.5,
        };
        let base = at(l * 0.85, 0.0, top);
        let back = {
            let a = at(l * 0.85, 0.0, top);
            let b = at(l * 0.85 - 1.0, 0.0, top);
            (b.0 - a.0, b.1 - a.1)
        };
        let n_puffs = 7;
        let rate = if moving { 1.6 } else { 0.55 };
        for i in 0..n_puffs {
            let t = (age * rate + i as f32 / n_puffs as f32).fract();
            let drift = if moving { 0.7 * t } else { 0.12 * t };
            let rise = (if moving { 24.0 } else { 34.0 }) * t.sqrt() * k;
            let cx = base.0 + back.0 * drift;
            let cy = base.1 + back.1 * drift - rise;
            let r = (2.0 + 5.0 * t) * k.max(0.7);
            let grey = palette::mix(palette::rgb(0x4a, 0x48, 0x48), palette::rgb(0xe8, 0xe8, 0xe6), t.sqrt());
            let grey = if night { palette::shade(grey, 0.42) } else { grey };
            let a = 0.88 * (1.0 - t).powf(1.1);
            let ri = r.ceil() as i32;
            for dy in -ri..=ri {
                for dx in -ri..=ri {
                    let d = ((dx * dx + dy * dy) as f32).sqrt() / r;
                    if d <= 1.0 {
                        // Lit from the sun side: the top-left of a puff paler.
                        let lit = if dx + dy < 0 { 1.06 } else { 0.92 };
                        fb.put_blended(cx as i32 + dx, cy as i32 + dy, palette::shade(grey, lit), a * (1.0 - d * d * 0.6));
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_runs_through_tile_centres_on_straights() {
        let route: Vec<(i32, i32)> = (0..6).map(|x| (x, 3)).collect();
        let p = TrackPath::new(&route);
        assert!((p.len() - 5.0).abs() < 1e-4, "len {}", p.len());
        for k in 0..6 {
            let t = p.true_of(k as f32);
            let (x, y) = p.at(t);
            assert!((x - (k as f32 + 0.5)).abs() < 1e-4 && (y - 3.5).abs() < 1e-4, "{k}: {x},{y}");
        }
        let (_, d) = p.unit_pose(2.0, 1.36);
        assert!((d.0 - 1.0).abs() < 1e-4 && d.1.abs() < 1e-4, "heading {d:?}");
    }

    #[test]
    fn a_vertical_line_heads_along_y() {
        // The bug the owner saw: a line along y drew its cars across the track.
        let route: Vec<(i32, i32)> = (0..8).map(|y| (4, y)).collect();
        let p = TrackPath::new(&route);
        let (_, d) = p.unit_pose(p.true_of(4.0), 1.36);
        assert!(d.0.abs() < 1e-4 && (d.1 - 1.0).abs() < 1e-4, "heading {d:?}");
        assert_eq!(heading_index(d), HEADINGS / 4);
    }

    #[test]
    fn bends_are_smooth() {
        // Along x, then turn down y.
        let mut route: Vec<(i32, i32)> = (0..5).map(|x| (x, 0)).collect();
        route.extend((1..5).map(|y| (4, y)));
        let p = TrackPath::new(&route);
        // The bend cuts the corner: shorter than the 8 tile steps, longer than
        // the chord.
        assert!(p.len() < 8.0 && p.len() > 6.5, "len {}", p.len());
        // No jumps: consecutive samples are close.
        let mut prev = p.at(0.0);
        let mut t = 0.0;
        while t < p.len() {
            t += 0.02;
            let q = p.at(t);
            let step = ((q.0 - prev.0).powi(2) + (q.1 - prev.1).powi(2)).sqrt();
            assert!(step < 0.0215, "jump of {step} at {t}");
            prev = q;
        }
        // The heading turns continuously through the bend.
        let mut last = p.unit_pose(2.0, 1.36).1;
        let mut t = 2.0;
        while t < 6.5 {
            t += 0.05;
            let d = p.unit_pose(t, 1.36).1;
            let dot = d.0 * last.0 + d.1 * last.1;
            assert!(dot > 0.97, "heading snapped at {t}: {last:?} -> {d:?}");
            last = d;
        }
    }

    /// Coupler gaps through a bend (B185 r2): the end faces of coupled cars,
    /// each car standing on its two bogies, stay close and even.
    #[test]
    fn coupler_gaps_stay_even_through_a_bend() {
        let mut route: Vec<(i32, i32)> = (0..8).map(|x| (x, 0)).collect();
        route.extend((1..8).map(|y| (7, y)));
        let p = TrackPath::new(&route);
        let m = Model::EmuMid;
        let (len, bg) = (m.len(), m.bogie());
        let (mut lo, mut hi) = (f32::MAX, f32::MIN);
        let mut head = 3.0f32;
        while head < p.len() - 1.0 {
            for i in 0..4 {
                let (c0, d0) = p.unit_pose_b(head - i as f32 * PITCH, bg);
                let (c1, d1) = p.unit_pose_b(head - (i + 1) as f32 * PITCH, bg);
                // The front car's rear face and the next car's front face.
                let a = (c0.0 - d0.0 * len * 0.5, c0.1 - d0.1 * len * 0.5);
                let b = (c1.0 + d1.0 * len * 0.5, c1.1 + d1.1 * len * 0.5);
                let g = ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt();
                lo = lo.min(g);
                hi = hi.max(g);
            }
            head += 0.05;
        }
        eprintln!("coupler gap range {lo:.3}..{hi:.3}");
        assert!(lo > 0.06 && hi < 0.30, "gaps {lo:.3}..{hi:.3}");
    }

    #[test]
    fn sim_distance_maps_onto_true_distance_monotonically() {
        let mut route: Vec<(i32, i32)> = (0..5).map(|x| (x, 0)).collect();
        route.extend((1..5).map(|y| (4, y)));
        route.extend((5..9).map(|x| (x, 4)));
        let p = TrackPath::new(&route);
        let mut last = f32::MIN;
        let mut m = -2.0;
        while m < 16.0 {
            let t = p.true_of(m);
            assert!(t >= last, "true distance went back at {m}");
            last = t;
            m += 0.1;
        }
        // A tile centre maps onto that tile's centre.
        let (x, y) = p.at(p.true_of(4.0));
        assert!((x - 4.5).abs() < 0.5 && (y - 0.5).abs() < 0.5, "{x},{y}");
        let (x, y) = p.at(p.true_of(6.0));
        assert!((x - 4.5).abs() < 1e-3 && (y - 2.5).abs() < 1e-3, "{x},{y}");
    }

    #[test]
    fn every_model_bakes_in_every_direction() {
        let st = Stock::new();
        for m in MODELS {
            for hi in (0..HEADINGS).step_by(8) {
                for night in [false, true] {
                    let s = st.sprite(CarLook { model: m, livery: 0x11, flags: flag::WIRES }, hi, night, (hi % 3) as u8);
                    let n = s.px.iter().filter(|c| **c != 0).count();
                    assert!(n > 150, "{m:?} at {hi}: {n} px");
                }
            }
        }
    }

    #[test]
    fn consists_by_era() {
        // Early: steam + tender + wooden coaches.
        let c: Vec<Model> = (0..5).map(|i| consist(0, 2, 1, false, 5, i).model).collect();
        assert_eq!(c, vec![Model::SteamLoco, Model::Tender, Model::WoodCoach, Model::WoodCoach, Model::WoodCoach]);
        // Mid: diesel + coaches.
        let c: Vec<Model> = (0..4).map(|i| consist(0, 3, 1, false, 4, i).model).collect();
        assert_eq!(c, vec![Model::DieselLoco, Model::Coach, Model::Coach, Model::Coach]);
        // Modern: EMU with a cab at both ends.
        let c: Vec<CarLook> = (0..4).map(|i| consist(1, 4, 1, true, 4, i)).collect();
        assert_eq!(c[0].model, Model::EmuCab);
        assert_eq!(c[3].model, Model::EmuCab);
        assert!(c[3].flags & flag::REVERSED != 0 && c[3].flags & flag::TAIL != 0);
        assert!(c[1].model == Model::EmuMid);
        // Freight under the wires: an electric engine and mixed wagons.
        let c: Vec<Model> = (0..9).map(|i| consist(2, 4, 3, true, 9, i).model).collect();
        assert_eq!(c[0], Model::ElecLoco);
        let kinds: std::collections::HashSet<_> = c[1..].iter().collect();
        assert!(kinds.len() >= 2, "a freight of one wagon kind: {c:?}");
    }
}
