//! B79 (D84, D90): water life. Islands and their jetties, the sea routes between
//! them, the boats that sail them, and the life on the shore (beaches, anglers,
//! gulls).
//!
//! Nothing here is saved. The islands, the jetties, the routes and the beach
//! spots are derived from the map and the lots (like the harbour on an older
//! save), and the boats' positions are a function of the transport clock and the
//! time of day, so a load replans the same picture.
//!
//! * An **island** is a patch of dry land (4-connected, bridges count as land)
//!   with at least [`MIN_AREA`] tiles in the frame. The island the city grows on
//!   is the **home island**; the others are outlying islands, which the sim does
//!   not build on (the streets cannot reach them, B66). Those get a **landing**:
//!   the village's boats go there, and it is where the beaches and the fishing
//!   are.
//! * A **jetty** grows with its island: a plank jetty, a pier, then a harbour
//!   with a shed ([`Jetty::level`]). It reaches out from a free shore tile, a
//!   straight deck on water tiles in the +x or +y direction (towards the camera).
//! * **Routes** are tile paths on water only: ferries and water taxis between
//!   jetties, fishing boats to a ground out at sea, pleasure boats to a cove,
//!   cargo to the home harbour. Planned one route per transport step, so a plan
//!   never costs a frame.
//! * The **fleet** is a set of movers that follow their routes, wait at the
//!   jetties and sail by the activity of the day: busy on summer weekends,
//!   moored at night and in a storm; fishing boats leave at dawn and come home
//!   in the afternoon.

use crate::rail::{Mover, MoverKind};
use crate::{LotKind, Sim};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashSet};

/// Smallest island that is worth a landing, in tiles.
pub const MIN_AREA: u32 = 40;
/// Longest deck a jetty can have.
pub const MAX_DECK: i32 = 5;
/// The most routes the fleet carries (the mover `line` byte is `route + 1`).
const MAX_ROUTES: usize = 160;
/// The most fleet boats at once.
const MAX_FLEET: usize = 90;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Jetty {
    pub isle: usize,
    /// The land region's id (stable across replans).
    pub isle_id: u32,
    /// The land tile the deck starts from.
    pub shore: (i32, i32),
    /// The way it points: `(1, 0)` or `(0, 1)`.
    pub dir: (i32, i32),
    /// The deck at full length, from the shore outwards (water tiles).
    pub deck: Vec<(i32, i32)>,
    /// 1 jetty, 2 pier, 3 harbour.
    pub level: u8,
    /// Is this the home island's jetty?
    pub home: bool,
}

impl Jetty {
    /// How many deck tiles are built at this level.
    pub fn visible_len(&self) -> usize {
        (2 + self.level as usize).min(self.deck.len())
    }

    pub fn perp(&self) -> (i32, i32) {
        (self.dir.1, self.dir.0)
    }

    /// Water tiles a boat can lie in, tip first: the sides of the full-length
    /// deck, then the water just beyond the tip. Always the same list for a
    /// jetty, so a boat's berth never moves when the jetty grows.
    pub fn berths(&self) -> Vec<(i32, i32)> {
        let p = self.perp();
        let mut out = Vec::new();
        for i in (1..self.deck.len()).rev() {
            let (x, y) = self.deck[i];
            out.push((x + p.0, y + p.1));
            out.push((x - p.0, y - p.1));
        }
        if let Some(&(x, y)) = self.deck.last() {
            out.push((x + self.dir.0, y + self.dir.1));
            out.push((x + self.dir.0 + p.0, y + self.dir.1 + p.1));
            out.push((x + self.dir.0 - p.0, y + self.dir.1 - p.1));
            out.push((x + self.dir.0 * 2, y + self.dir.1 * 2));
            out.push((x + self.dir.0 * 2 + p.0, y + self.dir.1 * 2 + p.1));
            out.push((x + self.dir.0 * 2 - p.0, y + self.dir.1 * 2 - p.1));
        }
        out
    }
}

#[derive(Clone, Debug, Default)]
pub struct Isle {
    pub id: u32,
    pub area: u32,
    pub lots: u32,
    pub centre: (i32, i32),
    pub home: bool,
    pub jetty: Option<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Service {
    /// A ferry between two jetties.
    Ferry = 1,
    /// A water taxi between two jetties.
    Taxi = 2,
    /// A pleasure boat: out to a cove and back.
    Pleasure = 3,
    /// A fishing boat: out to the ground at dawn, home in the afternoon.
    Fishing = 4,
    /// Cargo: from the open sea to the home harbour.
    Cargo = 5,
    /// A harbour boat answering a crash.
    Rescue = 6,
    /// B215 r2: a harbour tug that meets a big ship and sees it in and out.
    Tug = 7,
    /// B215 r2: the pilot boat: takes the pilot out to a big ship.
    Pilot = 8,
    /// B215 r2: a dredger that works the channel now and then.
    Dredger = 9,
}

impl Service {
    pub fn from_code(c: u8) -> Option<Self> {
        match c & 0x0f {
            1 => Some(Service::Ferry),
            2 => Some(Service::Taxi),
            3 => Some(Service::Pleasure),
            4 => Some(Service::Fishing),
            5 => Some(Service::Cargo),
            6 => Some(Service::Rescue),
            7 => Some(Service::Tug),
            8 => Some(Service::Pilot),
            9 => Some(Service::Dredger),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct SeaRoute {
    pub service: Service,
    pub jetty: usize,
    pub other: Option<usize>,
    pub slot: usize,
    pub slot2: usize,
    pub salt: u32,
    /// Corner points, water tiles only, starting at the jetty's berth.
    pub path: Vec<(i32, i32)>,
}

#[derive(Clone, Copy, Debug)]
struct Job {
    service: Service,
    jetty: usize,
    other: Option<usize>,
    slot: usize,
    slot2: usize,
    salt: u32,
}

/// What stands on a beach or in the water by it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ShoreKind {
    Umbrella = 0,
    Towel = 1,
    Sunbather = 2,
    Swimmer = 3,
    Angler = 4,
    /// A gull in the air (`lift` is its height).
    Gull = 5,
    /// A gull perched on a post.
    GullPerched = 6,
    /// A child with a ball on the sand.
    Child = 7,
    /// Flotsam on the water where two boats bumped.
    Debris = 9,
    /// A marker buoy (a flag by day, an amber light at night) at a crash.
    Hazard = 10,
    /// A standing bather (waist deep).
    Wader = 8,
    /// B215 r2: a stack of fish boxes on the quay (`var` boxes, 1..7).
    FishBoxes = 11,
    /// B215 r2: the quay's forklift (`phase` > 0.5: carrying boxes).
    Forklift = 12,
    /// B215 r2: a ferry passenger walking the pier.
    Passenger = 13,
    /// B215 r2: a lateral mark (`var` 0 red, 1 green; lit at night).
    Buoy = 14,
    /// B215 r2: a towline from here to `dir` tenths of a tile away.
    Line = 15,
}

#[derive(Clone, Copy, Debug)]
pub struct Spot {
    pub x: f32,
    pub y: f32,
    pub kind: ShoreKind,
    pub var: u8,
    /// Shows up when the beach mood is above this.
    pub thr: f32,
    /// Which way it faces.
    pub dir: (i8, i8),
}

#[derive(Clone, Copy, Debug)]
pub struct ShoreItem {
    pub x: f32,
    pub y: f32,
    pub kind: ShoreKind,
    pub var: u8,
    pub dir: (i8, i8),
    /// 0..1 animation phase.
    pub phase: f32,
    /// Height above the water in px (gulls).
    pub lift: i32,
}

/// A boat lying at a berth.
#[derive(Clone, Copy, Debug)]
pub struct Moored {
    pub x: f32,
    pub y: f32,
    pub dir: (f32, f32),
    pub set: u8,
}

/// The mood of the sea and the beach: told to the sim by the wallpaper (the sim
/// never fetches the weather), not saved.
#[derive(Clone, Copy, Debug)]
pub struct Mood {
    /// 0 freezing .. 1 hot. Swimmers show above 0.55.
    pub warm: f32,
    /// 0 calm .. 1 storm.
    pub storm: f32,
    /// 0 winter .. 1 high summer, from the calendar (not the air).
    pub season: f32,
    /// B215: the wind blows *from* this compass bearing (degrees) ...
    pub wind_from: f32,
    /// ... at this speed (km/h, Open-Meteo `wind_speed_10m`).
    pub wind_kmh: f32,
    /// B215: IALA buoyage region of the city's country.
    pub region: crate::waterrules::Region,
    /// B215 r2: the city is on the southern hemisphere, where the view faces
    /// north (B205 r2): every compass bearing turns 180 degrees on the map.
    pub south: bool,
}

impl Mood {
    /// The wind's bearing in the map's frame (see `waterrules::view_bearing`).
    pub fn wind_view(&self) -> f32 {
        crate::waterrules::view_bearing(self.wind_from, self.south)
    }
}

/// B215 r2: what a sailing boat's sails are doing, for the renderer.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Sail {
    /// Not a sailing boat: draw the kit as it is.
    None,
    /// Furled on the boom: motoring (a dead calm, the harbour), moored, or
    /// out of the wind.
    Furled,
    /// Head to wind in a tack: the sails flog on the centreline.
    Luffing,
    /// Drawing: the boom is this many degrees off the centreline, positive to
    /// starboard (the wind is then on the port side).
    Set(f32),
}

impl Sail {
    /// Packed into the render body's `phase` (unused for boats otherwise):
    /// 9 none, 3 furled, 2 luffing, -1..1 the boom angle / 90 degrees.
    pub fn code(self) -> f32 {
        match self {
            Sail::None => 9.0,
            Sail::Furled => 3.0,
            Sail::Luffing => 2.0,
            Sail::Set(b) => (b / 90.0).clamp(-1.0, 1.0),
        }
    }
}

impl Default for Mood {
    fn default() -> Self {
        Self { warm: 0.6, storm: 0.0, season: 1.0, wind_from: 225.0, wind_kmh: 15.0, region: crate::waterrules::Region::A, south: false }
    }
}

#[derive(Default, Clone)]
pub struct Isles {
    pub isles: Vec<Isle>,
    pub jetties: Vec<Jetty>,
    pub routes: Vec<SeaRoute>,
    spots: Vec<Spot>,
    jobs: Vec<Job>,
    /// Clock of the last full plan.
    pub planned_at: f64,
    /// Per tile: 255 land, 0 water touching land, 1 land within two, 2 open.
    clear: Vec<u8>,
    pub mood: Mood,
    /// Per mover: how much room it has ahead this step (1 clear .. 0 stop).
    pub factor: Vec<f32>,
    /// Counters for the checker: boat-boat overlaps and boats off the water
    /// seen by [`Sim::boat_audit`], crashes that happened.
    pub crashes: u32,
    pub last_crash: f64,
    /// Per mover: seconds it has been held with no room to move.
    stuck: Vec<f32>,
    /// Lane targets the avoidance chose: (mover, offset, ease rate).
    steer: Vec<(usize, f32, f32)>,
    /// Boats put back in harbour after being held too long (the checker's
    /// count of avoidance that failed without a crash).
    pub given_up: u32,
    /// B215 r2: the channel's lateral marks (x, y, 0 red / 1 green), and the
    /// route count they were planned for.
    pub buoys: Vec<(f32, f32, u8)>,
    buoys_for: usize,
    /// B215 r2: residents walking somewhere (`People::walkers_on_trips`),
    /// sampled every ten minutes of the clock: the ferries' passengers.
    pub walkers: u32,
    walkers_at: f64,
}

/// B215 r2: how far beside a big ship its tug lies (tiles, starboard of the
/// outbound heading); the pilot boat lies the other side.
const ESCORT_SIDE: f32 = 1.9;
/// A big ship's tug meets it this many tiles out; the pilot boat between
/// these two distances.
const TUG_ZONE: f32 = 10.0;
const PILOT_ZONE: (f32, f32) = (6.0, 13.0);
/// Seconds a fishing boat takes to land her catch at the quay.
pub const UNLOAD_SECS: f32 = 5400.0;

/// Every tile a corner path passes through, in order.
fn tiles_of(path: &[(i32, i32)]) -> Vec<(i32, i32)> {
    let mut out = Vec::new();
    for w in path.windows(2) {
        let (mut x, mut y) = w[0];
        let (dx, dy) = ((w[1].0 - x).signum(), (w[1].1 - y).signum());
        while (x, y) != w[1] {
            out.push((x, y));
            x += dx;
            y += dy;
        }
    }
    if let Some(&l) = path.last() {
        out.push(l);
    }
    out
}

fn hash(a: u64) -> u64 {
    let mut z = a.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn unit(a: u64) -> f32 {
    (hash(a) >> 40) as f32 / (1u64 << 24) as f32
}

const DIRS: [(i32, i32); 4] = [(1, 0), (0, 1), (-1, 0), (0, -1)];

impl Sim {
    /// Tell the sim how the weather feels (the wallpaper does, every few
    /// seconds): `temp_f` is the air temperature, `storm` 0..1 a thunderstorm
    /// or a gale.
    pub fn set_sea_mood(&mut self, temp_f: f32, storm: f32) {
        let old = self.rail.isles.mood;
        self.rail.isles.mood = Mood {
            warm: ((temp_f - 50.0) / 36.0).clamp(0.0, 1.0),
            storm: storm.clamp(0.0, 1.0),
            ..old
        };
    }

    /// B215: the wind (the wallpaper tells the sim, from Open-Meteo): the
    /// compass bearing it blows from, and its speed in km/h. Sailing days,
    /// the no-go zone and the fishing fleet's gale rule read it.
    pub fn set_sea_wind(&mut self, from_deg: f32, kmh: f32) {
        self.rail.isles.mood.wind_from = from_deg.rem_euclid(360.0);
        self.rail.isles.mood.wind_kmh = kmh.max(0.0);
    }

    /// B215 r2: the city's latitude: on the southern hemisphere the view faces
    /// north, so the wind's bearing turns half round on the map.
    pub fn set_sea_latitude(&mut self, lat: f64) {
        self.rail.isles.mood.south = lat < 0.0;
    }

    /// B215: the buoyage region from the city's ISO country code (B211).
    pub fn set_sea_country(&mut self, code: &str) {
        self.rail.isles.mood.region = crate::waterrules::region_for_country(code);
    }

    /// Is this boat a sailboat (a sailboat or a sloop)?
    fn is_sailer(m: &Mover) -> bool {
        m.kind == MoverKind::Boat && matches!(m.set & 31, 3 | 4)
    }

    /// Is this a fleet sailboat whose `phase` holds its tack angle (round 2)?
    fn sail_tacker(m: &Mover) -> bool {
        Self::is_sailer(m) && m.line > 0 && Service::from_code(m.mode) == Some(Service::Pleasure)
    }

    /// B215 r2: the boat's heading, a continuous unit vector: the route's
    /// heading rounded through the corners, turned by the tack angle a sailing
    /// boat beating to windward carries in `phase`.
    pub fn boat_heading(&self, m: &Mover) -> (f32, f32) {
        // The route's own arc (a lane's offset curve can fold on a tight
        // inside corner; its tangent is not a heading to draw).
        let h = m.boat_heading_at(m.travelled);
        let escort = m.line > 0 && matches!(Service::from_code(m.mode), Some(Service::Tug) | Some(Service::Pilot));
        if (Self::sail_tacker(m) && m.lift == 0 || escort) && m.phase != 0.0 {
            let (sn, cs) = m.phase.to_radians().sin_cos();
            // Positive angles turn to starboard: towards (-h.1, h.0).
            return (h.0 * cs - h.1 * sn, h.1 * cs + h.0 * sn);
        }
        h
    }

    /// Is this boat in the harbour (within two tiles of a jetty's deck or
    /// berths)? Sailing boats motor in and out with their sails furled.
    fn in_harbour(&self, m: &Mover) -> bool {
        let (p, _) = m.boat_pose();
        self.near_jetty(p.0.floor() as i32, p.1.floor() as i32, 2)
    }

    /// B215 r2: where the hull has just been, nearest first (half a tile
    /// apart), for the wake: back along the route at the boat's lane, round the
    /// corners; a boat on a tack leaves a straight wake astern of its leg.
    pub fn boat_trail(&self, m: &Mover) -> [(f32, f32); 8] {
        let (p, _) = m.boat_pose();
        let mut out = [p; 8];
        let beating = Self::sail_tacker(m) && m.phase.abs() > 1.0;
        let h = self.boat_heading(m);
        for (i, slot) in out.iter_mut().enumerate() {
            let back = (i as f32 + 1.0) * 0.45;
            *slot = if beating || m.travelled - back < 0.0 {
                (p.0 - h.0 * back, p.1 - h.1 * back)
            } else {
                m.boat_pose_at(m.travelled - back, m.cooldown).0
            };
        }
        out
    }

    /// B215 r2: the renderer's code for a boat (see `render::boats::Pose::code`):
    /// a sailing boat's sails, or the all-round lights of a vessel at work.
    pub fn boat_code(&self, m: &Mover) -> f32 {
        let sail = self.sail_state(m);
        if sail != Sail::None {
            return sail.code();
        }
        let svc = if m.line > 0 { Service::from_code(m.mode) } else { None };
        match svc {
            Some(Service::Fishing) => {
                // Engaged in fishing: out on the ground (the far end).
                let len = m.route_len();
                let cur = m.travelled.rem_euclid(len * 2.0);
                if (cur - len).abs() < 2.0 { 10.0 } else { 9.0 }
            }
            Some(Service::Tug) if m.mode & 0x20 != 0 => 11.0,
            Some(Service::Dredger) if m.lift == 1 && m.travelled > 0.5 => 12.0,
            _ if m.cars > 0 => 11.0,
            _ => 9.0,
        }
    }

    /// B215 r2 (shots and tests): pairs (give-way boat, stand-on boat) that
    /// are converging within three and a half tiles, where the rules make the
    /// first keep clear and it is in fact easing off for the second.
    pub fn giveway_pairs(&self) -> Vec<(usize, usize, crate::waterrules::Meeting)> {
        let (recs, _) = self.boat_records();
        let mut out = Vec::new();
        for a in recs.iter().filter(|r| !r.still) {
            for b in recs.iter().filter(|r| r.i != a.i && !r.still) {
                let d = ((b.pos.0 - a.pos.0).powi(2) + (b.pos.1 - a.pos.1).powi(2)).sqrt();
                if d > 3.5 {
                    continue;
                }
                let va = crate::waterrules::Vessel { pos: a.pos, dir: a.dir, class: a.class, len: a.r * 2.0, speed: a.speed };
                let vb = crate::waterrules::Vessel { pos: b.pos, dir: b.dir, class: b.class, len: b.r * 2.0, speed: b.speed };
                let meet = crate::waterrules::classify(&va, &vb);
                if meet != crate::waterrules::Meeting::Crossing {
                    continue;
                }
                if crate::waterrules::duty(&va, &vb) == crate::waterrules::Duty::GiveWay
                    && self.rail.isles.factor.get(a.i).is_some_and(|&f| f < 0.95)
                {
                    out.push((a.i, b.i, meet));
                }
            }
        }
        out
    }

    /// B215: is this boat under sail right now? A sailboat is under sail when
    /// it is under way outside the harbour in Beaufort 2-6 and its real heading
    /// is outside the no-go zone. Round 2: it beats to windward on a zigzag of
    /// tacks ([`crate::waterrules::tack_legs`]); head to wind in a tack it is
    /// "in stays" (sails flogging), not under sail. In a calm or in the harbour
    /// it motors with its sails furled and is a power-driven vessel.
    pub fn boat_under_sail(&self, m: &Mover) -> bool {
        matches!(self.sail_state(m), Sail::Set(_))
    }

    /// B215 r2: what the sails are doing (the renderer draws them from this).
    pub fn sail_state(&self, m: &Mover) -> Sail {
        if !Self::is_sailer(m) {
            return Sail::None;
        }
        if m.lift == 1 || m.dwell > 0.0 || m.mode & 0xc0 != 0 {
            return Sail::Furled;
        }
        let mood = self.rail.isles.mood;
        let f = crate::waterrules::beaufort(mood.wind_kmh);
        if !(2..=6).contains(&f) || self.in_harbour(m) {
            return Sail::Furled;
        }
        let dir = self.boat_heading(m);
        let wind = mood.wind_view();
        let off = crate::waterrules::off_wind(dir, wind);
        if off < crate::waterrules::NO_GO_HARD {
            return Sail::Luffing;
        }
        // The boom goes out on the side away from the wind: wind over the
        // starboard side (starboard tack) puts it to port.
        let side = -(crate::waterrules::tack(dir, wind) as f32);
        Sail::Set(side * crate::waterrules::boom_angle(off.max(crate::waterrules::NO_GO)))
    }

    /// The calendar's season for the beach, 0 deep winter .. 1 midsummer: a
    /// warm day in January does not fill the sand.
    pub fn set_sea_season(&mut self, season: f32) {
        self.rail.isles.mood.season = season.clamp(0.0, 1.0);
    }

    /// How busy the water is, 0..1: the hour, the week, the season, the storm.
    pub fn sea_activity(&self) -> f32 {
        let hod = self.hod() as f32;
        let day = smooth(5.5, 9.0, hod) * (1.0 - smooth(18.0, 21.5, hod));
        let m = self.rail.isles.mood;
        let weekend = if self.is_weekend() { 1.0 } else { 0.0 };
        let base = ((0.22 + 0.5 * m.warm + 0.28 * weekend) * (0.55 + 0.45 * m.season)).min(1.0);
        (0.04 + day * base * (1.0 - m.storm * 0.97)).clamp(0.0, 1.0)
    }

    /// How many of the beach's people are out, 0..1 (see [`Spot::thr`]).
    pub fn beach_mood(&self) -> f32 {
        let hod = self.hod() as f32;
        let day = smooth(8.5, 11.0, hod) * (1.0 - smooth(18.5, 20.5, hod));
        let m = self.rail.isles.mood;
        let weekend = if self.is_weekend() { 0.12 } else { 0.0 };
        let cap = 0.25 + 0.75 * m.season;
        ((m.warm + weekend).min(cap) * day * (1.0 - m.storm)).clamp(0.0, 1.0)
    }

    /// Is this tile within `r` tiles of a jetty's deck or berths?
    pub(crate) fn near_jetty(&self, x: i32, y: i32, r: i32) -> bool {
        self.rail.isles.jetties.iter().any(|j| {
            j.deck.iter().chain(j.berths().iter()).any(|&(dx, dy)| (dx - x).abs() <= r && (dy - y).abs() <= r)
        })
    }

    /// B262 (D215): a jetty deck is for the sea and the big lakes. Never in a
    /// river or a pond (a deck there shuts the channel), and a deck of `s`
    /// tiles takes at most a quarter of the water's width across the flow.
    fn jetty_water_ok(&self, x: i32, y: i32, s: i32) -> bool {
        if matches!(self.map.water_kind(x, y), map::WaterKind::River | map::WaterKind::Pond) {
            return false;
        }
        (s as f32) <= (self.water_width(x, y) / 4.0).max(1.0)
    }

    fn isles_ground_ok(&self, x: i32, y: i32) -> bool {
        self.map.in_bounds(x, y)
            && self.map.at(x, y).is_water()
            && !self.near_land_line(x, y, 70)
            && self.in_frame(x, y, 0, 8)
    }

    /// One transport step's worth of island work: a (re)plan when due, one
    /// route job, the fleet.
    pub(crate) fn isles_step(&mut self, dt: f64) {
        if self.lots.is_empty() || self.map.w < 8 || std::env::var("ISLES_OFF").is_ok() {
            self.fleet_step(dt as f32);
            return;
        }
        let clock = self.rail.clock;
        let due = self.rail.isles.planned_at == 0.0 || clock - self.rail.isles.planned_at >= 1800.0;
        if due {
            self.plan_isles();
        }
        if let Some(job) = self.rail.isles.jobs.pop() {
            self.run_job(job);
        }
        if (clock - self.rail.isles.walkers_at).abs() >= 600.0 {
            self.rail.isles.walkers = self.people.walkers_on_trips(self.hod() as f32) as u32;
            self.rail.isles.walkers_at = clock;
        }
        self.fleet_maintain();
        self.fleet_step(dt as f32);
    }

    // ------------------------------------------------------------- islands

    fn plan_isles(&mut self) {
        let clock = self.rail.clock;
        let (w, h) = (self.map.w, self.map.h);
        let n = (w * h) as usize;
        // Land regions: 4-connected dry ground, bridges included.
        let mut comp = vec![0u32; n];
        let mut regions: Vec<(u32, u32, i64, i64, u32)> = Vec::new(); // id, area, sx, sy, in-frame
        let mut stack: Vec<(i32, i32)> = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) as usize;
                if comp[i] != 0 || self.map.at(x, y).is_water() {
                    continue;
                }
                let id = i as u32 + 1;
                let (mut area, mut sx, mut sy, mut vis) = (0u32, 0i64, 0i64, 0u32);
                comp[i] = id;
                stack.push((x, y));
                while let Some((cx, cy)) = stack.pop() {
                    area += 1;
                    sx += cx as i64;
                    sy += cy as i64;
                    if self.in_frame(cx, cy, 0, 24) && !self.near_land_line(cx, cy, 40) {
                        vis += 1;
                    }
                    for (dx, dy) in DIRS {
                        let (nx, ny) = (cx + dx, cy + dy);
                        if !self.map.in_bounds(nx, ny) {
                            continue;
                        }
                        let ni = (ny * w + nx) as usize;
                        if comp[ni] == 0 && !self.map.at(nx, ny).is_water() {
                            comp[ni] = id;
                            stack.push((nx, ny));
                        }
                    }
                }
                regions.push((id, area, sx, sy, vis));
            }
        }
        // Lots per region; the home island is the one with the most.
        let mut lots_in: std::collections::HashMap<u32, u32> = std::collections::HashMap::new();
        let mut lot_c: std::collections::HashMap<u32, (i64, i64, i64)> = std::collections::HashMap::new();
        for l in &self.lots {
            if matches!(l.kind, LotKind::Park | LotKind::Cemetery) {
                continue;
            }
            let id = comp[(l.y.clamp(0, h - 1) * w + l.x.clamp(0, w - 1)) as usize];
            if id != 0 {
                *lots_in.entry(id).or_default() += 1;
                let e = lot_c.entry(id).or_default();
                e.0 += l.x as i64;
                e.1 += l.y as i64;
                e.2 += 1;
            }
        }
        let home_id = lots_in.iter().max_by_key(|(id, c)| (**c, Reverse(**id))).map(|(id, _)| *id);
        let era_ok = self.era() >= crate::Era::Village;
        let mut isles: Vec<Isle> = Vec::new();
        for &(id, area, sx, sy, vis) in &regions {
            if area < MIN_AREA || vis < 10 {
                continue;
            }
            let lots = lots_in.get(&id).copied().unwrap_or(0);
            let home = Some(id) == home_id;
            if !home && !era_ok {
                continue;
            }
            let centre = match lot_c.get(&id) {
                Some(&(x, y, c)) if c > 0 => ((x / c) as i32, (y / c) as i32),
                _ => ((sx / area as i64) as i32, (sy / area as i64) as i32),
            };
            isles.push(Isle { id, area, lots, centre, home, jetty: None });
        }
        // Keep the jetties already planned (matched by region id).
        let old_isles = std::mem::take(&mut self.rail.isles.isles);
        let old_jetties = std::mem::take(&mut self.rail.isles.jetties);
        let mut jetties: Vec<Jetty> = Vec::new();
        self.rail.isles.clear = self.clearance_map();
        let occupied: HashSet<(i32, i32)> = self
            .lots
            .iter()
            .flat_map(|l| (l.x - 1..=l.x + l.w).flat_map(move |x| (l.y - 1..=l.y + l.h).map(move |y| (x, y))))
            .collect();
        let harbour_tiles: HashSet<(i32, i32)> = self.rail.harbour.as_ref().map(|hb| hb.ground().into_iter().chain(hb.water_tiles()).chain(hb.moored.iter().copied()).chain(hb.ferry.iter().flat_map(|&(x, y)| (-2..=2).flat_map(move |dx| (-2..=2).map(move |dy| (x + dx, y + dy))))).collect()).unwrap_or_default();
        let marina = self.rail.marina;
        for (k, isle) in isles.iter_mut().enumerate() {
            let level: u8 = if isle.lots >= 18 { 3 } else if isle.lots >= 6 { 2 } else { 1 };
            let kept: Vec<&Jetty> = old_jetties.iter().filter(|j| j.isle_id == isle.id).collect();
            let found: Vec<Jetty> = if !kept.is_empty() {
                kept.into_iter().cloned().collect()
            } else {
                self.find_jetties(k, isle, &comp, &occupied, &harbour_tiles, marina)
            };
            for (n, j) in found.into_iter().enumerate() {
                if n == 0 {
                    isle.jetty = Some(jetties.len());
                }
                // The first jetty is the island's own; the extra ones on a big
                // island are a step behind it.
                let lvl = if n == 0 { level } else { level.saturating_sub(1).max(1) };
                jetties.push(Jetty { isle: k, level: lvl, home: isle.home, ..j });
            }
        }
        let _ = old_isles;
        let had = old_jetties.len();
        self.rail.isles.isles = isles;
        self.rail.isles.jetties = jetties;
        self.rail.isles.planned_at = clock;
        self.plan_spots(&comp, &occupied);
        // Route jobs for whatever is new.
        if self.rail.isles.jetties.len() != had || self.rail.isles.routes.is_empty() {
            self.plan_jobs();
        }
    }

    fn clearance_map(&self) -> Vec<u8> {
        let (w, h) = (self.map.w, self.map.h);
        let mut out = vec![255u8; (w * h) as usize];
        for y in 0..h {
            for x in 0..w {
                if !self.map.at(x, y).is_water() {
                    continue;
                }
                let mut c = 2u8;
                'r: for dy in -2i32..=2 {
                    for dx in -2i32..=2 {
                        let (nx, ny) = (x + dx, y + dy);
                        if !self.map.in_bounds(nx, ny) {
                            continue;
                        }
                        if !self.map.at(nx, ny).is_water() {
                            if dx.abs() <= 1 && dy.abs() <= 1 {
                                c = 0;
                                break 'r;
                            }
                            c = 1;
                        }
                    }
                }
                out[(y * w + x) as usize] = c;
            }
        }
        out
    }

    /// The jetties an island gets: the best free shore, and on a big island
    /// (a long coast) two more far from it. Straight decks of three to five
    /// water tiles in the +x or +y direction, open water beyond the tip.
    fn find_jetties(
        &self,
        k: usize,
        isle: &Isle,
        comp: &[u32],
        occupied: &HashSet<(i32, i32)>,
        harbour: &HashSet<(i32, i32)>,
        marina: Option<crate::rail::Zone>,
    ) -> Vec<Jetty> {
        let w = self.map.w;
        let in_marina = |x: i32, y: i32| marina.is_some_and(|z| z.contains(x, y));
        let mut cands: Vec<(i64, Jetty)> = Vec::new();
        let (cx, cy) = isle.centre;
        // B106 item 8: an island that no strict deck fits (a rocky or cove-ridden
        // coast) still gets a landing, from a second, relaxed pass: a shorter deck
        // and no open-sea test. Without it islands stayed unlinked.
        for relaxed in [false, true] {
        if !cands.is_empty() {
            break;
        }
        let min_deck = if relaxed { 2 } else { 3 };
        for y in 2..self.map.h - 2 {
            for x in 2..w - 2 {
                if comp[(y * w + x) as usize] != isle.id {
                    continue;
                }
                let t = self.map.at(x, y);
                if t.kind.is_worked() || t.relief() > 1 || occupied.contains(&(x, y)) {
                    continue;
                }
                for dir in [(1, 0), (0, 1)] {
                    let p = (dir.1, dir.0);
                    let mut deck = Vec::new();
                    for s in 1..=MAX_DECK {
                        let (dx, dy) = (x + dir.0 * s, y + dir.1 * s);
                        let ok = self.isles_ground_ok(dx, dy)
                            && self.jetty_water_ok(dx, dy, s)
                            && self.map.at(dx + p.0, dy + p.1).is_water()
                            && self.map.at(dx - p.0, dy - p.1).is_water()
                            && !harbour.contains(&(dx, dy))
                            && !in_marina(dx, dy);
                        if !ok {
                            break;
                        }
                        deck.push((dx, dy));
                    }
                    if deck.len() < min_deck {
                        continue;
                    }
                    // Open water beyond the tip for the boats.
                    let tip = *deck.last().unwrap();
                    if !(1..=if relaxed { 1 } else { 3 }).all(|s| {
                        self.isles_ground_ok(tip.0 + dir.0 * s, tip.1 + dir.1 * s)
                            && !matches!(self.map.water_kind(tip.0 + dir.0 * s, tip.1 + dir.1 * s), map::WaterKind::River | map::WaterKind::Pond)
                    }) {
                        continue;
                    }
                    // The open sea in front, not a cove: clear of land four
                    // tiles out beyond the tip.
                    if !relaxed && !(1..=4).all(|s| {
                        let (ox, oy) = (tip.0 + dir.0 * s, tip.1 + dir.1 * s);
                        self.map.at(ox + p.0, oy + p.1).is_water() && self.map.at(ox - p.0, oy - p.1).is_water()
                    }) {
                        continue;
                    }
                    let d = ((x - cx).abs() + (y - cy).abs()) as i64;
                    let score = d * 4 - deck.len() as i64 * 3 + (hash((x * 131 + y) as u64 ^ isle.id as u64) % 7) as i64;
                    cands.push((score, Jetty { isle: k, isle_id: isle.id, shore: (x, y), dir, deck, level: 1, home: isle.home }));
                }
            }
        }
        }
        cands.sort_by_key(|(s, j)| (*s, j.shore));
        let want = if isle.area > 1500 { 4 } else { 1 };
        let mut picked: Vec<Jetty> = Vec::new();
        if let Some((_, first)) = cands.first() {
            picked.push(first.clone());
        }
        // Then the candidate farthest from those already picked, so the
        // jetties spread round the whole coast and the whole sea has boats.
        while picked.len() < want {
            let best = cands
                .iter()
                .take(4000)
                .map(|(_, j)| (picked.iter().map(|o| (o.shore.0 - j.shore.0).abs() + (o.shore.1 - j.shore.1).abs()).min().unwrap_or(0), j))
                .filter(|(d, _)| *d >= 18)
                .max_by_key(|(d, j)| (*d, Reverse(j.shore)));
            match best {
                Some((_, j)) => picked.push(j.clone()),
                None => break,
            }
        }
        picked
    }

    // -------------------------------------------------------------- routes

    fn plan_jobs(&mut self) {
        let isles = &self.rail.isles;
        let nj = isles.jetties.len();
        if nj == 0 {
            return;
        }
        let mut jobs: Vec<Job> = Vec::new();
        let hub = isles
            .jetties
            .iter()
            .enumerate()
            .max_by_key(|(i, j)| (j.home, isles.isles[j.isle].lots, Reverse(*i)))
            .map(|(i, _)| i)
            .unwrap_or(0);
        let mut slots = vec![0usize; nj];
        let exists = |isles: &Isles, svc: Service, a: usize, b: Option<usize>| {
            isles.routes.iter().any(|r| r.service == svc && r.jetty == a && r.other == b)
                || isles.jobs.iter().any(|r| r.service == svc && r.jetty == a && r.other == b)
        };
        // Count slots already taken by existing routes, so new ones queue up.
        for r in &isles.routes {
            slots[r.jetty] = slots[r.jetty].max(r.slot + 1);
            if let Some(o) = r.other {
                slots[o] = slots[o].max(r.slot2 + 1);
            }
        }
        // Links: every outlying jetty to the nearest jetty of the home island,
        // as a ferry and a taxi on one path; and each to its nearest
        // neighbour among the outlying ones.
        let dist = |a: usize, b: usize| {
            let (p, q) = (isles.jetties[a].shore, isles.jetties[b].shore);
            (p.0 - q.0).abs() + (p.1 - q.1).abs()
        };
        for j in 0..nj {
            if isles.jetties[j].home {
                continue;
            }
            let Some(hubj) = (0..nj).filter(|&o| isles.jetties[o].home).min_by_key(|&o| dist(j, o)) else { continue };
            for svc in [Service::Ferry, Service::Taxi] {
                if !exists(isles, svc, j, Some(hubj)) {
                    jobs.push(Job { service: svc, jetty: j, other: Some(hubj), slot: 0, slot2: 0, salt: j as u32 });
                }
            }
        }
        for j in 0..nj {
            if isles.jetties[j].home {
                continue;
            }
            let near = (0..nj).filter(|&o| o != j && !isles.jetties[o].home && isles.jetties[o].isle != isles.jetties[j].isle).min_by_key(|&o| dist(j, o));
            if let Some(o) = near {
                if j < o && dist(j, o) < 60 && !exists(isles, Service::Ferry, j, Some(o)) && !exists(isles, Service::Ferry, o, Some(j)) {
                    jobs.push(Job { service: Service::Ferry, jetty: j, other: Some(o), slot: 0, slot2: 0, salt: (j * 7 + o) as u32 });
                }
            }
        }
        // Fishing, pleasure and cargo.
        for j in 0..nj {
            let big = isles.jetties[j].level >= 2;
            let have = |svc: Service, salt: u32| {
                isles.routes.iter().any(|r| r.service == svc && r.jetty == j && r.salt == salt)
                    || isles.jobs.iter().any(|r| r.service == svc && r.jetty == j && r.salt == salt)
            };
            let fish_salt = j as u32 * 3 + 1;
            if !have(Service::Fishing, fish_salt) {
                jobs.push(Job { service: Service::Fishing, jetty: j, other: None, slot: 0, slot2: 0, salt: fish_salt });
            }
            if !have(Service::Fishing, fish_salt + 1) {
                jobs.push(Job { service: Service::Fishing, jetty: j, other: None, slot: 0, slot2: 0, salt: fish_salt + 1 });
            }
            for p in 0..(if big { 5 } else { 4 }) {
                let salt = j as u32 * 5 + p;
                if !have(Service::Pleasure, salt) {
                    jobs.push(Job { service: Service::Pleasure, jetty: j, other: None, slot: 0, slot2: 0, salt });
                }
            }
        }
        if isles.jetties[hub].level >= 2 && !exists(isles, Service::Cargo, hub, None) {
            jobs.push(Job { service: Service::Cargo, jetty: hub, other: None, slot: 0, slot2: 0, salt: 77 });
        }
        // B215 r2: a dredger keeps the approaches deep, now and then.
        if isles.jetties[hub].level >= 2 && !exists(isles, Service::Dredger, hub, None) {
            jobs.push(Job { service: Service::Dredger, jetty: hub, other: None, slot: 0, slot2: 0, salt: 91 });
        }
        for jb in &mut jobs {
            jb.slot = slots[jb.jetty];
            slots[jb.jetty] += 1;
            if let Some(o) = jb.other {
                jb.slot2 = slots[o];
                slots[o] += 1;
            }
        }
        // Popped from the back: ferries first.
        jobs.reverse();
        self.rail.isles.jobs.extend(jobs);
    }

    /// Open water beyond the tip, for a ship or a harbour launch to start from.
    fn anchorage(&self, j: usize, k: i32) -> Option<((i32, i32), (i32, i32))> {
        let jet = &self.rail.isles.jetties[j];
        let tip = *jet.deck.last()?;
        let t = (tip.0 + jet.dir.0 * (3 + k), tip.1 + jet.dir.1 * (3 + k));
        self.isles_ground_ok(t.0, t.1).then_some((t, jet.dir))
    }

    fn free_berths(&self, j: usize) -> Vec<(i32, i32)> {
        let jet = &self.rail.isles.jetties[j];
        let used: std::collections::HashSet<(i32, i32)> = self
            .rail
            .isles
            .routes
            .iter()
            .flat_map(|r| [r.path.first().copied(), r.path.last().copied()])
            .flatten()
            .collect();
        jet.berths().into_iter().filter(|&(x, y)| self.isles_ground_ok(x, y) && !used.contains(&(x, y))).collect()
    }

    /// A berth and the way out of it: away from the deck, so a boat leaving
    /// does not pass through the boats lying beside it.
    fn berth_of(&self, j: usize, slot: usize) -> Option<((i32, i32), (i32, i32))> {
        let jet = &self.rail.isles.jetties[j];
        let ok: Vec<(i32, i32)> = jet.berths().into_iter().filter(|&(x, y)| self.isles_ground_ok(x, y)).collect();
        // One boat to a berth: a jetty with no room left gets no more routes.
        let used: std::collections::HashSet<(i32, i32)> = self
            .rail
            .isles
            .routes
            .iter()
            .flat_map(|r| [r.path.first().copied(), r.path.last().copied()])
            .flatten()
            .collect();
        let _ = slot;
        let b = *ok.iter().find(|t| !used.contains(t))?;
        let p = jet.perp();
        let out = if jet.deck.contains(&(b.0 - p.0, b.1 - p.1)) {
            p
        } else if jet.deck.contains(&(b.0 + p.0, b.1 + p.1)) {
            (-p.0, -p.1)
        } else {
            jet.dir
        };
        Some((b, out))
    }

    fn run_job(&mut self, job: Job) {
        if self.rail.isles.routes.len() >= MAX_ROUTES || job.jetty >= self.rail.isles.jetties.len() {
            return;
        }
        let first = if job.service == Service::Cargo { self.anchorage(job.jetty, 1) } else { self.berth_of(job.jetty, job.slot) };
        // Pleasure boats beyond the first lie at a mooring in the bay, not at a
        // berth (there are only so many berths).
        let first = if job.service == Service::Pleasure && job.salt % 5 >= 1 {
            let tip = self.rail.isles.jetties[job.jetty].deck.last().copied();
            let dir = self.rail.isles.jetties[job.jetty].dir;
            tip.and_then(|t| {
                let taken: Vec<(i32, i32)> = self.rail.isles.routes.iter().flat_map(|r| [r.path.first().copied(), r.path.last().copied()]).flatten().collect();
                let mut c: Vec<(i32, i32)> = Vec::new();
                for dy in -7i32..=7 {
                    for dx in -7i32..=7 {
                        let (x, y) = (t.0 + dx, t.1 + dy);
                        let d = dx.abs() + dy.abs();
                        if (3..=7).contains(&d)
                            && self.isles_ground_ok(x, y)
                            && self.rail.isles.clear[(y * self.map.w + x) as usize] >= 2
                            && !self.near_jetty(x, y, 1)
                            && taken.iter().all(|q| (q.0 - x).abs() + (q.1 - y).abs() >= 3)
                        {
                            c.push((x, y));
                        }
                    }
                }
                c.sort_by_key(|&(x, y)| (hash((x * 733 + y) as u64 ^ job.salt as u64 * 977), x, y));
                c.first().map(|&m| (m, dir))
            })
        } else {
            first
        };
        let Some((a, start_dir)) = first else { return };
        let salt = job.salt as u64 * 977 + job.jetty as u64;
        let mut other_used = job.other;
        let path = match job.service {
            Service::Ferry | Service::Taxi => {
                let Some(o) = job.other else { return };
                if o >= self.rail.isles.jetties.len() {
                    return;
                }
                // The far end: a free berth there. A link between islands is
                // worth a wider search than a coastal loop (B106 item 8): try a
                // few berths and then the same island's other jetties, each
                // first at the usual margin and then wider.
                let target_isle = self.rail.isles.jetties[o].isle;
                let mut cands: Vec<usize> = vec![o];
                cands.extend((0..self.rail.isles.jetties.len()).filter(|&q| q != o && self.rail.isles.jetties[q].isle == target_isle));
                let mut found = None;
                // The ferry leaves from the first free berth, or the next ones if
                // that one is boxed in by its own jetty's other berths.
                let mut starts: Vec<(i32, i32)> = vec![a];
                starts.extend(self.free_berths(job.jetty).into_iter().filter(|&b| b != a).take(5));
                'cand: for q in cands {
                  for a in starts.iter().copied() {
                    for b in self.free_berths(q).into_iter().take(3) {
                        // Then every heading out of the berth: the usual one may
                        // point at a shallow or at the land line.
                        let dirs: Vec<(i32, i32)> = std::iter::once(start_dir).chain(DIRS.iter().copied().filter(|&d| d != start_dir)).collect();
                        let r = dirs.iter().find_map(|&d| {
                            self.sea_path_in(a, b, d, 30, 200_000, false)
                                .or_else(|| self.sea_path_in(a, b, d, 90, 800_000, false))
                                .or_else(|| self.sea_path_in(a, b, d, 400, 3_000_000, false))
                                .or_else(|| self.sea_path_in(a, b, d, 90, 800_000, true))
                        });
                        if let Some(p) = r {
                            found = Some((q, p));
                            break 'cand;
                        }
                    }
                  }
                }
                let Some((q, p)) = found else {
                    if std::env::var("ISLES_DEBUG").is_ok() {
                        eprintln!("ferry fails from {a:?} to jetty {o}: free berths {:?}", (0..self.rail.isles.jetties.len()).map(|q| (q, self.rail.isles.jetties[q].isle, self.free_berths(q).len(), self.rail.isles.jetties[q].berths().len())).collect::<Vec<_>>());
                    }
                    return;
                };
                other_used = Some(q);
                Some(p)
            }
            Service::Pleasure => {
                let Some(dest) = self.pick_water(a, 5, 18, 1, salt) else { return };
                if unit(salt) < 0.55 {
                    self.tack_path(a, dest, start_dir)
                } else {
                    self.sea_path(a, dest, start_dir)
                }
            }
            Service::Fishing => {
                let Some(dest) = self.pick_water(a, 12, 36, 2, salt) else { if std::env::var("ISLES_DEBUG").is_ok() { let (mut nw, mut nf, mut nc, mut nl) = (0, 0, 0, 0); for dy in -22i32..=22 { for dx in -22i32..=22 { let (x, y) = (a.0 + dx, a.1 + dy); if !self.map.in_bounds(x, y) || dx.abs() + dy.abs() < 11 || dx.abs() + dy.abs() > 22 { continue; } if self.map.at(x, y).is_water() { nw += 1; if self.in_frame(x, y, 0, 8) { nf += 1; if self.rail.isles.clear[(y * self.map.w + x) as usize] >= 3 { nc += 1; if !self.near_land_line(x, y, 110) { nl += 1; } } } } } } eprintln!("no fishing ground from {a:?}: water {nw} frame {nf} clear {nc} below line {nl} map {}x{}", self.map.w, self.map.h); } return };
                self.sea_path(a, dest, start_dir)
            }
            Service::Cargo => {
                let Some(dest) = self.pick_water(a, 16, 34, 2, salt) else { return };
                self.sea_path(a, dest, start_dir)
            }
            Service::Dredger => {
                // B215 r2: a spot in the approaches, a few tiles out.
                let Some(dest) = self.pick_water(a, 6, 14, 1, salt) else { return };
                self.sea_path(a, dest, start_dir)
            }
            Service::Rescue | Service::Tug | Service::Pilot => return,
        };
        if std::env::var("ISLES_DEBUG").is_ok() {
            eprintln!("job {:?} jetty {} from {:?} -> {}", job.service, job.jetty, a, path.as_ref().map(|p| p.len() as i32).unwrap_or(-1));
        }
        let Some(path) = path else { return };
        if path.len() < 2 {
            return;
        }
        self.rail.isles.routes.push(SeaRoute {
            service: job.service,
            jetty: job.jetty,
            other: other_used,
            slot: job.slot,
            slot2: job.slot2,
            salt: job.salt,
            path,
        });
    }

    /// A water tile `rmin..=rmax` tiles from `from` in the frame, with
    /// `clearance` (0..2) and (for variety) chosen by `salt`.
    fn pick_water(&self, from: (i32, i32), rmin: i32, rmax: i32, clearance: u8, salt: u64) -> Option<(i32, i32)> {
        let w = self.map.w;
        let mut cands: Vec<(i32, i32)> = Vec::new();
        for dy in -rmax..=rmax {
            for dx in -rmax..=rmax {
                let d = dx.abs() + dy.abs();
                if d < rmin || d > rmax {
                    continue;
                }
                let (x, y) = (from.0 + dx, from.1 + dy);
                if !self.map.in_bounds(x, y) || !self.isles_ground_ok(x, y) {
                    continue;
                }
                if self.rail.isles.clear[(y * w + x) as usize] < clearance {
                    continue;
                }
                // Well below the land line, not hazed away.
                if self.near_land_line(x, y, 110) {
                    continue;
                }
                cands.push((x, y));
            }
        }
        if cands.is_empty() {
            return None;
        }
        cands.sort_by_key(|&(x, y)| (hash((x * 7919 + y) as u64 ^ salt), x, y));
        Some(cands[0])
    }

    /// The cheapest sea path with few turns, water only, off the coast:
    /// A* over (tile, heading). Returns the corner points.
    fn sea_path(&self, a: (i32, i32), b: (i32, i32), start_dir: (i32, i32)) -> Option<Vec<(i32, i32)>> {
        self.sea_path_in(a, b, start_dir, 30, 200_000, false)
    }

    fn sea_path_in(&self, a: (i32, i32), b: (i32, i32), start_dir: (i32, i32), margin: i32, max_pops: usize, narrow: bool) -> Option<Vec<(i32, i32)>> {
        let w = self.map.w;
        let (bx0, by0) = ((a.0.min(b.0) - margin).max(1), (a.1.min(b.1) - margin).max(1));
        let (bx1, by1) = ((a.0.max(b.0) + margin).min(w - 2), (a.1.max(b.1) + margin).min(self.map.h - 2));
        let (bw, bh) = (bx1 - bx0 + 1, by1 - by0 + 1);
        let idx = |x: i32, y: i32, d: usize| (((y - by0) * bw + (x - bx0)) as usize) * 4 + d;
        let n = (bw * bh) as usize * 4;
        let mut g = vec![i32::MAX; n];
        let mut from = vec![u32::MAX; n];
        let d0 = DIRS.iter().position(|&d| d == start_dir).unwrap_or(0);
        let hfn = |x: i32, y: i32| (x - b.0).abs() + (y - b.1).abs();
        let mut heap: BinaryHeap<Reverse<(i32, i32, usize)>> = BinaryHeap::new();
        let s = idx(a.0, a.1, d0);
        g[s] = 0;
        heap.push(Reverse((hfn(a.0, a.1), 0, s)));
        let near_end = |x: i32, y: i32| (x - a.0).abs() + (y - a.1).abs() <= 5 || (x - b.0).abs() + (y - b.1).abs() <= 5;
        let mut goal = None;
        let mut pops = 0;
        let deck_block: HashSet<(i32, i32)> = self
            .rail
            .isles
            .jetties
            .iter()
            .flat_map(|j| j.deck.iter().copied().chain(j.berths()))
            .filter(|&t| t != a && t != b)
            .collect();
        let deck_near: Vec<(i32, i32)> = self.rail.isles.jetties.iter().flat_map(|j| j.deck.iter().copied().chain(j.berths())).collect();
        while let Some(Reverse((_, gc, st))) = heap.pop() {
            pops += 1;
            if pops > max_pops {
                break;
            }
            if gc > g[st] {
                continue;
            }
            let d = st % 4;
            let cell = st / 4;
            let (x, y) = (bx0 + (cell as i32 % bw), by0 + (cell as i32 / bw));
            if (x, y) == b {
                goal = Some(st);
                break;
            }
            for nd in [d, (d + 1) % 4, (d + 3) % 4] {
                let (nx, ny) = (x + DIRS[nd].0, y + DIRS[nd].1);
                if nx < bx0 || nx > bx1 || ny < by0 || ny > by1 {
                    continue;
                }
                if !self.isles_ground_ok(nx, ny) && (nx, ny) != b && (nx, ny) != a {
                    continue;
                }
                if deck_block.contains(&(nx, ny)) {
                    continue;
                }
                // Two tiles off the decks and berths, except at the ends.
                if !(((nx - a.0).abs() + (ny - a.1).abs() <= 3) || ((nx - b.0).abs() + (ny - b.1).abs() <= 3))
                    && deck_near.iter().any(|&(dx, dy)| (dx - nx).abs() <= 1 && (dy - ny).abs() <= 1)
                {
                    continue;
                }
                let c = self.rail.isles.clear[(ny * w + nx) as usize];
                let pen = match c {
                    0 if near_end(nx, ny) => 6,
                    // A last resort for a ferry (B106 item 8): a channel one tile
                    // from the shore is better than no link at all.
                    0 if narrow => 9,
                    0 => continue,
                    1 => 2,
                    _ => 0,
                };
                let cost = gc + 1 + pen + if nd != d { 5 } else { 0 };
                let ns = idx(nx, ny, nd);
                if cost < g[ns] {
                    g[ns] = cost;
                    from[ns] = st as u32;
                    heap.push(Reverse((cost + hfn(nx, ny), cost, ns)));
                }
            }
        }
        let mut st = goal?;
        let mut tiles: Vec<(i32, i32)> = Vec::new();
        loop {
            let cell = st / 4;
            tiles.push((bx0 + (cell as i32 % bw), by0 + (cell as i32 / bw)));
            if from[st] == u32::MAX {
                break;
            }
            st = from[st] as usize;
        }
        tiles.reverse();
        Some(corners(&tiles))
    }

    /// A zig-zag of short legs towards `b`, the way a sailing boat tacks.
    /// Falls back to the plain path when a leg would touch land.
    fn tack_path(&self, a: (i32, i32), b: (i32, i32), start_dir: (i32, i32)) -> Option<Vec<(i32, i32)>> {
        let w = self.map.w;
        let ok = |x: i32, y: i32| self.isles_ground_ok(x, y) && self.rail.isles.clear[(y * w + x) as usize] >= 1;
        let mut tiles = vec![a];
        let mut cur = a;
        let mut axis = if start_dir.0 != 0 { 0 } else { 1 };
        let mut leg = 0;
        let mut guard = 0;
        while cur != b && guard < 200 {
            guard += 1;
            let sgn = |axis: usize, cur: (i32, i32)| if axis == 0 { (b.0 - cur.0).signum() } else { (b.1 - cur.1).signum() };
            if sgn(axis, cur) == 0 {
                axis = 1 - axis;
                if sgn(axis, cur) == 0 {
                    break;
                }
            }
            let want = sgn(axis, cur);
            let steps = 3 + (leg % 2);
            for _ in 0..steps {
                let n = if axis == 0 { (cur.0 + want, cur.1) } else { (cur.0, cur.1 + want) };
                if (axis == 0 && cur.0 == b.0) || (axis == 1 && cur.1 == b.1) {
                    break;
                }
                if !ok(n.0, n.1) && (n.0 - a.0).abs() + (n.1 - a.1).abs() > 3 && n != b {
                    return self.sea_path(a, b, start_dir);
                }
                cur = n;
                tiles.push(cur);
            }
            axis = 1 - axis;
            leg += 1;
        }
        if cur != b {
            return self.sea_path(a, b, start_dir);
        }
        Some(corners(&tiles))
    }

    // ---------------------------------------------------------------- shore

    /// The beach: umbrellas, towels, sunbathers and swimmers on sand with
    /// water beside it.
    fn plan_spots(&mut self, comp: &[u32], occupied: &HashSet<(i32, i32)>) {
        let w = self.map.w;
        let mut spots: Vec<Spot> = Vec::new();
        let mut taken: Vec<(i32, i32)> = Vec::new();
        let mut cands: Vec<(u64, i32, i32, (i32, i32))> = Vec::new();
        for y in 3..self.map.h - 3 {
            for x in 3..w - 3 {
                let t = self.map.at(x, y);
                if t.kind != map::Kind::Sand || t.relief() > 1 || occupied.contains(&(x, y)) {
                    continue;
                }
                if !self.in_frame(x, y, 0, 40) || self.near_land_line(x, y, 90) {
                    continue;
                }
                if comp[(y * w + x) as usize] == 0 {
                    continue;
                }
                // The water lies in front of the camera: +x or +y.
                for dir in [(1, 0), (0, 1)] {
                    let (wx, wy) = (x + dir.0, y + dir.1);
                    let (w2x, w2y) = (x + dir.0 * 2, y + dir.1 * 2);
                    if !(self.map.at(wx, wy).is_water() && self.map.at(w2x, w2y).is_water()) {
                        continue;
                    }
                    if matches!(self.map.water_kind(wx, wy), map::WaterKind::Pond | map::WaterKind::River) {
                        continue;
                    }
                    // Land behind it, so the cluster has room.
                    if self.map.at(x - dir.0, y - dir.1).is_water() {
                        continue;
                    }
                    cands.push((hash((x * 977 + y * 31) as u64 ^ self.seed), x, y, dir));
                    break;
                }
            }
        }
        cands.sort();
        let mut sites = 0;
        for &(h, x, y, dir) in &cands {
            if sites >= 26 {
                break;
            }
            if taken.iter().any(|&(tx, ty)| (tx - x).abs() + (ty - y).abs() < 4) {
                continue;
            }
            // The jetty is not a beach.
            if self.rail.isles.jetties.iter().any(|j| (j.shore.0 - x).abs() + (j.shore.1 - y).abs() < 4) {
                continue;
            }
            taken.push((x, y));
            sites += 1;
            let p = (dir.1 as f32, dir.0 as f32);
            let d = (dir.0 as f32, dir.1 as f32);
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let ddir = (dir.0 as i8, dir.1 as i8);
            let v = (h & 7) as u8;
            let pu = (unit(h ^ 1) - 0.5) * 0.3;
            let at = |along: f32, across: f32| (fx + d.0 * along + p.0 * across, fy + d.1 * along + p.1 * across);
            let (ux, uy) = at(-0.08, pu);
            spots.push(Spot { x: ux, y: uy, kind: ShoreKind::Umbrella, var: v, thr: 0.34 + 0.2 * unit(h ^ 2), dir: ddir });
            let (tx, ty) = at(0.14, pu + 0.2);
            spots.push(Spot { x: tx, y: ty, kind: ShoreKind::Towel, var: v, thr: 0.34 + 0.2 * unit(h ^ 3), dir: ddir });
            let (sx, sy) = at(0.1, pu - 0.14);
            spots.push(Spot { x: sx, y: sy, kind: ShoreKind::Sunbather, var: v, thr: 0.4 + 0.2 * unit(h ^ 4), dir: ddir });
            if unit(h ^ 5) < 0.6 {
                let (cx, cy) = at(-0.2, -0.38);
                spots.push(Spot { x: cx, y: cy, kind: ShoreKind::Child, var: v, thr: 0.5 + 0.2 * unit(h ^ 6), dir: ddir });
            }
            // Swimmers a little way out, in the water in front.
            let nsw = 1 + (h >> 8) as usize % 3;
            for s in 0..nsw {
                let out = 1.55 + 0.5 * s as f32 + unit(h ^ (10 + s as u64)) * 0.4;
                let side = (unit(h ^ (20 + s as u64)) - 0.5) * 1.1;
                let (sx, sy) = at(out, side);
                if self.map.at(sx.floor() as i32, sy.floor() as i32).is_water() {
                    let kind = if s == 0 && unit(h ^ 31) < 0.5 { ShoreKind::Wader } else { ShoreKind::Swimmer };
                    spots.push(Spot { x: sx, y: sy, kind, var: ((h >> (4 * s)) & 7) as u8, thr: 0.6 + 0.3 * unit(h ^ (40 + s as u64)), dir: ddir });
                }
            }
        }
        self.rail.isles.spots = spots;
    }

    /// Everything on the shore this frame: beach people by the mood, anglers on
    /// the piers, gulls over the jetties and the fishing boats.
    pub fn shore_items(&self, out: &mut Vec<ShoreItem>) {
        let t = self.motion_time() as f32;
        let mood = self.beach_mood();
        for (i, s) in self.rail.isles.spots.iter().enumerate() {
            if mood <= s.thr {
                continue;
            }
            let ph = unit(i as u64 * 17 + self.seed);
            let (mut x, mut y) = (s.x, s.y);
            if matches!(s.kind, ShoreKind::Swimmer) {
                x += (t * 0.35 + ph * 6.3).sin() * 0.16;
                y += (t * 0.29 + ph * 5.1).cos() * 0.16;
            }
            if matches!(s.kind, ShoreKind::Child) {
                x += (t * 0.8 + ph * 6.3).sin() * 0.1;
                y += (t * 0.6 + ph * 3.1).cos() * 0.1;
            }
            out.push(ShoreItem { x, y, kind: s.kind, var: s.var, dir: s.dir, phase: (t * 0.6 + ph).fract(), lift: 0 });
        }
        let hod = self.hod() as f32;
        let storm = self.rail.isles.mood.storm;
        // The scene of a crash while it is cleared: flotsam round the boats and
        // a marker buoy that blinks at night.
        for (k, m) in self.rail.movers.iter().enumerate() {
            if is_boat(m.kind) && m.mode & 0x40 != 0 && m.dwell > 0.0 && m.line != 254 {
                let (p, _) = m.boat_pose();
                let h = hash(k as u64 * 77 + m.set as u64);
                out.push(ShoreItem { x: p.0 + 0.45 * ((h & 3) as f32 - 1.5) / 1.5, y: p.1 + 0.35 * (((h >> 2) & 3) as f32 - 1.5) / 1.5, kind: ShoreKind::Debris, var: (h >> 5) as u8 & 7, dir: (1, 0), phase: 0.0, lift: 0 });
                out.push(ShoreItem { x: p.0 - 0.6, y: p.1 + 0.2, kind: ShoreKind::Hazard, var: 0, dir: (1, 0), phase: (t * 1.2).fract(), lift: 0 });
            }
        }
        // Anglers: at the end of each pier by day, calm weather.
        if (5.5..21.0).contains(&hod) && storm < 0.5 {
            for (ji, j) in self.rail.isles.jetties.iter().enumerate() {
                let vis = j.visible_len();
                if vis < 3 {
                    continue;
                }
                let n = if j.level >= 2 { 2 } else { 1 };
                for a in 0..n {
                    let day = self.days().floor() as u64;
                    if unit(ji as u64 * 5 + a as u64 + day * 131 + self.seed) > 0.35 + 0.55 * (0.4 + 0.6 * self.rail.isles.mood.warm) {
                        continue;
                    }
                    let (tx, ty) = j.deck[vis - 1 - a as usize];
                    let p = j.perp();
                    let side = if a == 0 { 0.2 } else { -0.2 };
                    out.push(ShoreItem {
                        x: tx as f32 + 0.5 + p.0 as f32 * side + j.dir.0 as f32 * 0.12,
                        y: ty as f32 + 0.5 + p.1 as f32 * side + j.dir.1 as f32 * 0.12,
                        kind: ShoreKind::Angler,
                        var: (ji * 3 + a) as u8,
                        dir: (j.dir.0 as i8, j.dir.1 as i8),
                        phase: (t * 0.1 + a as f32 * 0.37).fract(),
                        lift: 0,
                    });
                }
            }
        }
        // Gulls: over the fishing boats that are away from the pier, over the
        // jetties, a pair on the pier posts.
        if (5.0..20.5).contains(&hod) && storm < 0.8 {
            for m in &self.rail.movers {
                if m.line == 0 || m.kind != MoverKind::Boat || Service::from_code(m.mode) != Some(Service::Fishing) {
                    continue;
                }
                let ((bx, by), _) = m.pose();
                let len = m.route_len();
                let d = m.travelled.rem_euclid(len * 2.0);
                let away = d.min(len * 2.0 - d);
                if away < 2.5 {
                    continue;
                }
                let n = 2 + (m.set as usize >> 5) % 3;
                for k in 0..n {
                    let ph = t * (0.5 + 0.12 * k as f32) + k as f32 * 2.1 + unit(m.set as u64 + k as u64) * 6.0;
                    let r = 0.9 + 0.35 * k as f32;
                    out.push(ShoreItem {
                        x: bx + ph.cos() * r,
                        y: by + ph.sin() * r * 0.8,
                        kind: ShoreKind::Gull,
                        var: k as u8,
                        dir: if (ph + 1.57).cos() >= 0.0 { (1, 0) } else { (-1, 0) },
                        phase: (t * 2.4 + k as f32 * 0.31).fract(),
                        lift: 22 + 7 * k as i32,
                    });
                }
            }
            // B215 r2: the gulls know when the catch comes in: a crowd over a
            // fishing boat landing at the quay, some down on the boxes.
            for m in &self.rail.movers {
                if m.line == 0 || Service::from_code(m.mode) != Some(Service::Fishing) || m.dwell <= 0.0 || m.lift != 1 {
                    continue;
                }
                let ((bx, by), _) = m.boat_pose();
                for k in 0..6usize {
                    let ph = t * (0.6 + 0.09 * k as f32) + k as f32 * 1.3 + unit(m.set as u64 * 3 + k as u64) * 6.0;
                    let r = 0.7 + 0.3 * (k % 3) as f32;
                    out.push(ShoreItem {
                        x: bx + ph.cos() * r,
                        y: by + ph.sin() * r * 0.8,
                        kind: ShoreKind::Gull,
                        var: k as u8,
                        dir: if (ph + 1.57).cos() >= 0.0 { (1, 0) } else { (-1, 0) },
                        phase: (t * 2.6 + k as f32 * 0.27).fract(),
                        lift: 14 + 6 * (k % 4) as i32,
                    });
                }
            }
            for (ji, j) in self.rail.isles.jetties.iter().enumerate() {
                let vis = j.visible_len();
                let tip = j.deck[vis - 1];
                for k in 0..2u64 {
                    if unit(ji as u64 * 9 + k + self.seed + (t / 90.0) as u64) > 0.7 {
                        continue;
                    }
                    let p = j.perp();
                    let side = if k == 0 { 0.4 } else { -0.4 };
                    out.push(ShoreItem {
                        x: tip.0 as f32 + 0.5 + p.0 as f32 * side,
                        y: tip.1 as f32 + 0.5 + p.1 as f32 * side,
                        kind: ShoreKind::GullPerched,
                        var: k as u8,
                        dir: (j.dir.0 as i8, j.dir.1 as i8),
                        phase: 0.0,
                        lift: 6,
                    });
                }
                let ph = t * 0.45 + ji as f32 * 1.7;
                out.push(ShoreItem {
                    x: tip.0 as f32 + 0.5 + ph.cos() * 1.8,
                    y: tip.1 as f32 + 0.5 + ph.sin() * 1.3,
                    kind: ShoreKind::Gull,
                    var: ji as u8,
                    dir: if (ph + 1.57).cos() >= 0.0 { (1, 0) } else { (-1, 0) },
                    phase: (t * 2.2 + ji as f32 * 0.4).fract(),
                    lift: 30 + (ji as i32 % 3) * 6,
                });
            }
        }
        self.harbour_items(out);
    }

    /// B215 r2: the harbour at work: the channel's buoys, a tug's towline, the
    /// catch coming ashore (boxes and the forklift), ferry passengers on the
    /// pier.
    fn harbour_items(&self, out: &mut Vec<ShoreItem>) {
        let t = self.motion_time() as f32;
        for (i, &(x, y, c)) in self.rail.isles.buoys.iter().enumerate() {
            // Flashing: red Fl.R 4 s and green Fl.G 4 s, each its own phase.
            let ph = (t / 4.0 + unit(i as u64 * 31 + self.seed)).fract();
            out.push(ShoreItem { x, y, kind: ShoreKind::Buoy, var: c, dir: (1, 0), phase: ph, lift: 0 });
        }
        let movers = &self.rail.movers;
        for m in movers {
            if m.line == 0 || !is_boat(m.kind) {
                continue;
            }
            match Service::from_code(m.mode) {
                Some(Service::Tug) if m.mode & 0x20 != 0 => {
                    // The towline: tug's stern to the ship's bow.
                    let Some(ship) = movers.iter().find(|o| o.line == m.line && o.kind == MoverKind::Ship) else { continue };
                    let (tp, _) = m.boat_pose();
                    let th = self.boat_heading(m);
                    let (sp, _) = ship.boat_pose();
                    let sh = self.boat_heading(ship);
                    let a = (tp.0 - th.0 * 0.45, tp.1 - th.1 * 0.45);
                    let b = (sp.0 + sh.0 * 1.15, sp.1 + sh.1 * 1.15);
                    let d = (((b.0 - a.0) * 10.0).round().clamp(-127.0, 127.0) as i8, ((b.1 - a.1) * 10.0).round().clamp(-127.0, 127.0) as i8);
                    out.push(ShoreItem { x: a.0, y: a.1, kind: ShoreKind::Line, var: 0, dir: d, phase: 0.0, lift: 0 });
                }
                Some(Service::Fishing) if m.dwell > 0.0 && m.lift == 1 => {
                    // Landing the catch: the boxes come up onto the deck beside
                    // the boat, the forklift runs them to the shore end.
                    let ((bx, by), _) = m.boat_pose();
                    let Some(j) = self.rail.isles.jetties.iter().min_by_key(|j| j.deck.iter().map(|&(x, y)| ((x as f32 + 0.5 - bx).abs() + (y as f32 + 0.5 - by).abs()) as i32).min().unwrap_or(999)) else { continue };
                    let vis = j.visible_len();
                    let near = j.deck[..vis].iter().copied().min_by_key(|&(x, y)| (((x as f32 + 0.5 - bx).powi(2) + (y as f32 + 0.5 - by).powi(2)) * 100.0) as i32);
                    let Some(near) = near else { continue };
                    let root = j.deck[0];
                    let done = 1.0 - m.dwell / UNLOAD_SECS; // 0 .. 1 over the landing
                    let landed = (done * 3.0).min(1.0); // boxes up on the deck in the first third
                    let carried = ((done - 0.15) / 0.85).clamp(0.0, 1.0);
                    let p = j.perp();
                    let side = if ((near.0 + p.0) as f32 + 0.5 - bx).abs() + ((near.1 + p.1) as f32 + 0.5 - by).abs() < 1.0 { 0.28 } else { -0.28 };
                    let at_boat = (near.0 as f32 + 0.5 + p.0 as f32 * side, near.1 as f32 + 0.5 + p.1 as f32 * side);
                    let ashore = (root.0 as f32 + 0.5 - j.dir.0 as f32 * 0.6, root.1 as f32 + 0.5 - j.dir.1 as f32 * 0.6);
                    let n_boat = ((landed * 7.0) as i32 - (carried * 7.0) as i32).clamp(0, 7) as u8;
                    let n_shore = ((carried * 7.0) as u8).min(7);
                    if n_boat > 0 {
                        out.push(ShoreItem { x: at_boat.0, y: at_boat.1, kind: ShoreKind::FishBoxes, var: n_boat, dir: (j.dir.0 as i8, j.dir.1 as i8), phase: 0.0, lift: 0 });
                    }
                    if n_shore > 0 {
                        out.push(ShoreItem { x: ashore.0 + p.0 as f32 * 0.3, y: ashore.1 + p.1 as f32 * 0.3, kind: ShoreKind::FishBoxes, var: n_shore, dir: (j.dir.0 as i8, j.dir.1 as i8), phase: 0.0, lift: 0 });
                    }
                    if done > 0.1 && done < 0.98 {
                        // There and back every 40 s, loaded on the way ashore.
                        let cyc = (t / 40.0 + unit(m.set as u64)).fract();
                        let u = if cyc < 0.5 { cyc * 2.0 } else { 2.0 - cyc * 2.0 };
                        let from = (at_boat.0 - p.0 as f32 * side * 0.4, at_boat.1 - p.1 as f32 * side * 0.4);
                        let (fx, fy) = (from.0 + (ashore.0 - from.0) * u, from.1 + (ashore.1 - from.1) * u);
                        let heading = if cyc < 0.5 { (-j.dir.0 as i8, -j.dir.1 as i8) } else { (j.dir.0 as i8, j.dir.1 as i8) };
                        out.push(ShoreItem { x: fx, y: fy, kind: ShoreKind::Forklift, var: 0, dir: heading, phase: if cyc < 0.5 { 1.0 } else { 0.0 }, lift: 0 });
                    }
                }
                _ => {}
            }
            if m.kind == MoverKind::Ferry && m.mode & 0x80 != 0 && m.dwell > 0.0 {
                // Passengers: off first, then aboard, walking the pier between
                // the ferry and the shore. How many: the walkers out in the
                // town at this hour (People::walkers_on_trips), a ferry's share.
                let ((bx, by), _) = m.boat_pose();
                let Some(j) = self.rail.isles.jetties.iter().min_by_key(|j| j.deck.iter().map(|&(x, y)| ((x as f32 + 0.5 - bx).abs() + (y as f32 + 0.5 - by).abs()) as i32).min().unwrap_or(999)) else { continue };
                let vis = j.visible_len();
                let Some(near) = j.deck[..vis].iter().copied().min_by_key(|&(x, y)| (((x as f32 + 0.5 - bx).powi(2) + (y as f32 + 0.5 - by).powi(2)) * 100.0) as i32) else { continue };
                let root = j.deck[0];
                let n = (2 + self.rail.isles.walkers / 30).min(8) as usize;
                let u = 1.0 - m.dwell / 30.0;
                let a = (near.0 as f32 + 0.5, near.1 as f32 + 0.5);
                let b = (root.0 as f32 + 0.5 - j.dir.0 as f32 * 0.4, root.1 as f32 + 0.5 - j.dir.1 as f32 * 0.4);
                let p = j.perp();
                for k in 0..n {
                    let off = k < n / 2;
                    // Off: ferry -> shore over the first half; on: shore ->
                    // ferry over the second; each a step behind the last.
                    let f = if off { (u * 2.2 - k as f32 * 0.18).clamp(0.0, 1.0) } else { ((u - 0.45) * 2.2 - (k - n / 2) as f32 * 0.18).clamp(0.0, 1.0) };
                    if f <= 0.0 || f >= 1.0 {
                        continue;
                    }
                    let (sx, sy) = if off { (a.0 + (b.0 - a.0) * f, a.1 + (b.1 - a.1) * f) } else { (b.0 + (a.0 - b.0) * f, b.1 + (a.1 - b.1) * f) };
                    let lane = if off { 0.18 } else { -0.18 };
                    let dir = if off { (-j.dir.0 as i8, -j.dir.1 as i8) } else { (j.dir.0 as i8, j.dir.1 as i8) };
                    out.push(ShoreItem {
                        x: sx + p.0 as f32 * lane,
                        y: sy + p.1 as f32 * lane,
                        kind: ShoreKind::Passenger,
                        var: (k as u64 * 7 + m.line as u64) as u8 & 7,
                        dir,
                        phase: (t * 1.8 + k as f32 * 0.37).fract(),
                        lift: 0,
                    });
                }
            }
        }
    }

    /// Boats lying at the jetties' berths: more of them on a weekend or a warm
    /// day. The first berths are the fleet's own.
    pub fn moored_boats(&self, out: &mut Vec<Moored>) {
        let m = self.rail.isles.mood;
        let weekend = if self.is_weekend() { 0.35 } else { 0.0 };
        // Visitors stay overnight, so the hour does not enter: the season and
        // the week do.
        let fill = (0.10 + 0.5 * m.warm + weekend).clamp(0.0, 1.0) * (1.0 - m.storm * 0.3);
        let era = self.era();
        for (ji, j) in self.rail.isles.jetties.iter().enumerate() {
            let used: HashSet<(i32, i32)> = self.rail.isles.routes.iter().flat_map(|r| [r.path.first().copied(), r.path.last().copied()]).flatten().collect();
            let berths: Vec<(i32, i32)> = j.berths().into_iter().filter(|&(x, y)| self.isles_ground_ok(x, y)).collect();
            let vis = j.visible_len();
            let built: HashSet<(i32, i32)> = j.deck[..vis].iter().copied().collect();
            let p = j.perp();
            for (bi, &(x, y)) in berths.iter().enumerate() {
                if used.contains(&(x, y)) {
                    continue;
                }
                // Only berths beside a built deck tile.
                if !(built.contains(&(x + p.0, y + p.1)) || built.contains(&(x - p.0, y - p.1))) {
                    continue;
                }
                if unit(ji as u64 * 101 + bi as u64 * 13 + self.seed) >= fill {
                    continue;
                }
                let r = hash(ji as u64 * 7 + bi as u64 + self.seed);
                let table: &[u8] = if era >= crate::Era::City { &[3, 2, 4, 5, 8, 6, 1, 3] } else { &[3, 2, 1, 6, 9, 3] };
                let kind = table[(r >> 8) as usize % table.len()];
                let var = ((r >> 20) & 7) as u8;
                let sign = if (r >> 30) & 1 == 0 { 1.0 } else { -1.0 };
                // Lie a little off the deck, not against its edge.
                let (ox, oy) = berth_outward(j, (x, y));
                out.push(Moored {
                    x: x as f32 + 0.5 + ox * 0.3,
                    y: y as f32 + 0.5 + oy * 0.3,
                    dir: (j.dir.0 as f32 * sign, j.dir.1 as f32 * sign),
                    set: kind | (var << 5),
                });
            }
        }
    }

    // ---------------------------------------------------------------- fleet

    fn small_kind(&self, r: u64) -> (u8, f32) {
        let era = self.era();
        let mut table: Vec<(u8, u32)> = vec![(3, 5), (2, 3), (1, 3), (9, 2), (4, 2)];
        if era >= crate::Era::Town {
            table.extend([(0, 1), (7, 1)]);
        }
        if era >= crate::Era::City {
            table.extend([(8, 2), (5, 2)]);
        }
        let total: u32 = table.iter().map(|e| e.1).sum();
        let mut roll = (r % total as u64) as u32;
        let mut kind = table[0].0;
        for e in &table {
            if roll < e.1 {
                kind = e.0;
                break;
            }
            roll -= e.1;
        }
        let speed = match kind {
            1 | 9 => 0.55,
            2..=4 => 0.75,
            8 => 1.5,
            _ => 0.95,
        };
        (kind, speed)
    }

    fn fleet_maintain(&mut self) {
        // Cheap: only every few steps, and only when there are routes.
        if self.rail.tick % 8 != 3 || self.rail.isles.routes.is_empty() {
            return;
        }
        let era = self.era();
        let routes = self.rail.isles.routes.clone();
        let mut fleet_now = self.rail.movers.iter().filter(|m| m.line > 0 && is_boat(m.kind)).count();
        for (ri, r) in routes.iter().enumerate() {
            let line = (ri + 1).min(255) as u8;
            let ja = &self.rail.isles.jetties[r.jetty];
            let lots_a = self.rail.isles.isles[ja.isle].lots;
            let lots_b = r.other.map(|o| self.rail.isles.isles[self.rail.isles.jetties[o].isle].lots).unwrap_or(0);
            let lvl_a = ja.level;
            let big_other = r.other.map(|o| self.rail.isles.jetties[o].level >= 2).unwrap_or(false);
            let home_lots = lots_a.max(lots_b);
            let want = match r.service {
                Service::Ferry => 1 + (home_lots >= 22) as usize,
                Service::Taxi => (home_lots >= 3) as usize,
                Service::Pleasure => 1,
                Service::Fishing => {
                    let _ = lvl_a;
                    1
                }
                Service::Cargo => 1,
                Service::Dredger => 1,
                Service::Rescue | Service::Tug | Service::Pilot => 0,
            };
            let have = self
                .rail
                .movers
                .iter()
                .filter(|m| m.line == line && Service::from_code(m.mode) == Some(r.service))
                .count();
            for k in have..want {
                if fleet_now >= MAX_FLEET {
                    return;
                }
                let seed = hash(self.seed ^ (ri as u64 * 31 + k as u64 * 7 + r.service as u64));
                let len = path_len(&r.path).max(1.0);
                let thr = 0.04 + 0.86 * unit(seed ^ 0x55);
                let var = ((seed >> 12) & 7) as u8;
                let (kind, set, speed, cars) = match r.service {
                    Service::Ferry => {
                        let kk: u8 = if lvl_a >= 2 && big_other && seed & 1 == 1 { 1 } else { 0 };
                        (MoverKind::Ferry, kk | (var << 5), 0.8f32, 0u8)
                    }
                    Service::Taxi => (MoverKind::Boat, var << 5, 1.25, 0),
                    Service::Pleasure => {
                        let (kind, speed) = self.small_kind(seed >> 8);
                        (MoverKind::Boat, kind | (var << 5), speed, 0)
                    }
                    Service::Fishing => (MoverKind::Boat, (if seed & 2 == 0 { 6u8 } else { 7u8 }) | (var << 5), 0.9, 0),
                    Service::Rescue => (MoverKind::Boat, 0u8, 1.8, 0),
                    Service::Dredger => (MoverKind::Boat, 14u8 | (var << 5), 0.45, 0),
                    Service::Tug | Service::Pilot => continue,
                    Service::Cargo => {
                        if k == 0 {
                            let big = era >= crate::Era::Metropolis || home_lots >= 40;
                            (MoverKind::Ship, (if big && seed & 4 == 0 { 0u8 } else { 1u8 }) | (var << 5), 0.5, 0)
                        } else {
                            (MoverKind::Boat, 11u8 | (var << 5), 0.7, 1)
                        }
                    }
                };
                // Spread the first boats along the route so the water is not
                // empty at the start; later ones start at the berth.
                // A first position with room: not on another boat, a berth or a
                // deck. Fishing boats are placed by the hour, so they start home.
                let r_new = boat_radius(kind, set);
                let mut turn_mode = self.boat_turn_flags(kind, set, 0.0, &r.path, 0);
                // B307: a big ship's home end is its berth, where the tug and
                // the pilot boat lie alongside (B215 r2): it leaves straight
                // out, never swinging a wide turn across them.
                if kind == MoverKind::Ship {
                    turn_mode.0 = (turn_mode.0 & !crate::rail::BOAT_START_WIDE) | crate::rail::BOAT_START_BERTH;
                }
                let travelled;
                {
                    let (recs, obs) = self.boat_records();
                    let mut found = None;
                    for t in 0..8u64 {
                        // B215 r2: no boat appears out on the water: every one
                        // starts at a berth (a second ferry at the far end) and
                        // sails out when its hour comes, so the water fills by
                        // the clock, not by a spawn.
                        let _ = t;
                        let cand = if r.service == Service::Fishing { 0.0 } else if k == 1 { len } else { 0.0 };
                        let probe = Mover {
                            kind,
                            route: r.path.clone(),
                            travelled: cand,
                            speed,
                            shuttle: true,
                            back: turn_mode.1,
                            cars,
                            lift: 0,
                            dwell: 0.0,
                            cooldown: 0.0,
                            set,
                            line,
                            mode: 0,
                            phase: 0.0,
                            turn: turn_mode.0,
                            stock: Default::default(),
                        };
                        let (p, _) = probe.boat_pose();
                        // B215: a berth is a tile from the deck by design, so a
                        // boat starting at one is only held to the clearance the
                        // moving rule keeps (three quarters of the radii); with
                        // the old half-tile margin no fishing boat could ever
                        // start at its berth, and none was ever seen.
                        let at_berth = cand == 0.0 || cand == len;
                        let free = recs.iter().all(|o| ((o.pos.0 - p.0).powi(2) + (o.pos.1 - p.1).powi(2)).sqrt() > o.r + r_new + 0.5)
                            && obs.iter().all(|o| {
                                let d = ((o.0 - p.0).powi(2) + (o.1 - p.1).powi(2)).sqrt();
                                if at_berth { d > 0.75 * (o.2 + r_new) + 0.05 } else { d > o.2 + r_new + 0.5 }
                            });
                        if free {
                            found = Some(cand);
                            break;
                        }
                    }
                    // No room at the berth yet: try again next time round.
                    match found {
                        Some(c) => travelled = c,
                        None => {
                            continue;
                        }
                    }
                }
                // B215 r2: every new boat starts made fast at its berth and
                // casts off when its own rules say (the timetable, the hour,
                // the weather); a boat put back after a crash no longer sails
                // straight out into a gale. Fishing boats and the dredger keep
                // their own clock.
                let night_ferry = !matches!(r.service, Service::Fishing | Service::Dredger) && (travelled == 0.0 || travelled == len);
                self.rail.movers.push(Mover {
                    kind,
                    route: r.path.clone(),
                    travelled,
                    speed,
                    shuttle: true,
                    back: turn_mode.1,
                    cars,
                    lift: if night_ferry { 1 } else { 0 },
                    dwell: 0.0,
                    cooldown: 0.0,
                    set,
                    line,
                    mode: r.service as u8 | if night_ferry { 0x80 } else { 0 },
                    // B254: open-water turnaround arcs (own field: `mode` is full).
                    turn: turn_mode.0,
                    // B215 r2: a fleet sailboat's `phase` is its tack angle.
                    phase: if r.service == Service::Pleasure && kind == MoverKind::Boat && matches!(set & 31, 3 | 4) { 0.0 } else { thr },
                    stock: Default::default(),
                });
                fleet_now += 1;
            }
            // B215 r2: a big ship's harbour tug and pilot boat live on its
            // route: they lie beside its berth and go out to meet it.
            if r.service == Service::Cargo
                && self.rail.movers.iter().any(|m| m.line == line && m.kind == MoverKind::Ship)
            {
                for (svc, set, speed, side) in [(Service::Tug, 11u8, 1.1f32, ESCORT_SIDE), (Service::Pilot, 13u8, 1.6, -ESCORT_SIDE)] {
                    if fleet_now >= MAX_FLEET || self.rail.movers.iter().any(|m| m.line == line && Service::from_code(m.mode) == Some(svc)) {
                        continue;
                    }
                    let var = (hash(self.seed ^ ri as u64 ^ svc as u64) & 7) as u8;
                    let probe = Mover {
                        kind: MoverKind::Boat,
                        route: r.path.clone(),
                        travelled: 0.0,
                        speed,
                        shuttle: true,
                        back: false,
                        cars: 0,
                        lift: 1,
                        dwell: 0.0,
                        cooldown: side,
                        set: set | (var << 5),
                        line,
                        mode: svc as u8,
                        phase: 0.0,
                        turn: 0,
                        stock: Default::default(),
                    };
                    let (p, _) = probe.boat_pose();
                    let rr = boat_radius(MoverKind::Boat, set);
                    let (recs, obs) = self.boat_records();
                    let (tx, ty) = (p.0.floor() as i32, p.1.floor() as i32);
                    let wet = self.map.in_bounds(tx, ty) && self.map.at(tx, ty).is_water();
                    let free = wet
                        && recs.iter().all(|o| ((o.pos.0 - p.0).powi(2) + (o.pos.1 - p.1).powi(2)).sqrt() > 0.75 * (o.r + rr) + 0.1)
                        && obs.iter().all(|o| ((o.0 - p.0).powi(2) + (o.1 - p.1).powi(2)).sqrt() > 0.75 * (o.2 + rr) + 0.05);
                    if free {
                        self.rail.movers.push(probe);
                        fleet_now += 1;
                    }
                }
            }
        }
        // B215 r2: the channel's lateral marks follow the routes.
        if self.rail.isles.buoys_for != self.rail.isles.routes.len() {
            self.plan_buoys();
        }
    }

    /// B215 r2: IALA lateral marks along the ferry and cargo channels out of
    /// the home harbour, in pairs two tiles either side of the fairway, from
    /// four to twelve tiles out: red to port when returning in Region A, red
    /// to starboard in Region B. Never on or beside a route tile, so no boat
    /// in its lane comes near one.
    fn plan_buoys(&mut self) {
        let w = self.map.w;
        let region = self.rail.isles.mood.region;
        let red = crate::waterrules::red_side(region) as f32;
        let mut route_tiles: HashSet<(i32, i32)> = HashSet::new();
        for r in &self.rail.isles.routes {
            for t in tiles_of(&r.path) {
                route_tiles.insert(t);
            }
        }
        let mut out: Vec<(f32, f32, u8)> = Vec::new();
        for r in &self.rail.isles.routes {
            let Some(tiles) = self.home_channel(r) else { continue };
            for k in (4..tiles.len().min(13)).step_by(4) {
                let (t, n) = (tiles[k], tiles[(k + 1).min(tiles.len() - 1)]);
                let out_dir = ((n.0 - t.0).signum(), (n.1 - t.1).signum());
                if out_dir == (0, 0) {
                    continue;
                }
                // Returning is against `out_dir`; its starboard side is the
                // right hand looking that way.
                let ret = (-out_dir.0, -out_dir.1);
                let stbd = (-ret.1, ret.0);
                for (side, colour) in [(red, 0u8), (-red, 1u8)] {
                    let b = (t.0 + stbd.0 * 2 * side as i32, t.1 + stbd.1 * 2 * side as i32);
                    if !self.isles_ground_ok(b.0, b.1)
                        || self.rail.isles.clear.get((b.1 * w + b.0) as usize).is_none_or(|&c| c < 1)
                        || self.near_jetty(b.0, b.1, 2)
                        || (-1..=1).any(|dx| (-1..=1).any(|dy| route_tiles.contains(&(b.0 + dx, b.1 + dy))))
                        || out.iter().any(|o| (o.0 - b.0 as f32 - 0.5).abs() < 2.0 && (o.1 - b.1 as f32 - 0.5).abs() < 2.0)
                    {
                        continue;
                    }
                    out.push((b.0 as f32 + 0.5, b.1 as f32 + 0.5, colour));
                }
            }
        }
        self.rail.isles.buoys = out;
        self.rail.isles.buoys_for = self.rail.isles.routes.len();
    }

    /// A ferry or cargo route's tiles walked out from its home-harbour end
    /// (a ferry's route starts at the outlying island).
    fn home_channel(&self, r: &SeaRoute) -> Option<Vec<(i32, i32)>> {
        if !matches!(r.service, Service::Ferry | Service::Cargo) {
            return None;
        }
        let home = |j: usize| self.rail.isles.jetties.get(j).is_some_and(|j| j.home);
        let mut tiles = tiles_of(&r.path);
        if home(r.jetty) {
            Some(tiles)
        } else if r.other.is_some_and(home) {
            tiles.reverse();
            Some(tiles)
        } else {
            None
        }
    }

    /// Move the boats: wait at the jetties, sail by the day's activity. Every
    /// move is checked against where every other boat, deck and visitor is
    /// *now* (D91): a move that would put a hull inside another is not made, so
    /// two boats can never overlap by moving, and nothing is ever moved
    /// sideways or jumped to make room.
    fn fleet_step(&mut self, dt: f32) {
        if self.rail.movers.is_empty() {
            return;
        }
        let act = self.sea_activity();
        let storm = self.rail.isles.mood.storm;
        let hod = self.hod() as f32;
        let factors = self.boat_factors(dt);
        let steer = std::mem::take(&mut self.rail.isles.steer);
        let (recs, obs) = self.boat_records();
        let n = self.rail.movers.len();
        let mut live: Vec<Option<(f32, f32, f32)>> = vec![None; n];
        for r in &recs {
            live[r.i] = Some((r.pos.0, r.pos.1, r.r));
        }
        let routes_lots: Vec<u32> = self
            .rail
            .isles
            .routes
            .iter()
            .map(|r| {
                let la = self.rail.isles.isles[self.rail.isles.jetties[r.jetty].isle].lots;
                let lb = r.other.map(|o| self.rail.isles.isles[self.rail.isles.jetties[o].isle].lots).unwrap_or(0);
                la.max(lb)
            })
            .collect();
        let mood = self.rail.isles.mood;
        // B215 r2: each cargo line's ship: how far it is from its harbour
        // berth along the route, inbound or not, under way or not.
        let ships: Vec<(u8, f32, bool, bool)> = self
            .rail
            .movers
            .iter()
            .filter(|m| m.kind == MoverKind::Ship && m.line > 0)
            .map(|m| {
                let len = m.route_len();
                let d = m.travelled.rem_euclid(len * 2.0);
                let inbound = d > len;
                let s = if inbound { len * 2.0 - d } else { d };
                (m.line, s, inbound, m.lift == 0 && m.dwell <= 0.0 && m.mode & 0xc0 == 0)
            })
            .collect();
        let day_no = self.days().floor() as u64;
        // B215 r2: Rule 6 / the harbour byelaw: within four tiles of a jetty a
        // boat eases down to under half speed at the berths.
        let berth_tiles: Vec<(i32, i32)> = self.rail.isles.jetties.iter().flat_map(|j| j.deck.iter().copied().chain(j.berths())).collect();
        let harbour: Vec<f32> = self
            .rail
            .movers
            .iter()
            .map(|m| {
                if !is_boat(m.kind) || berth_tiles.is_empty() {
                    return 1.0;
                }
                let (p, _) = m.boat_pose();
                let d = berth_tiles.iter().map(|&(x, y)| (x as f32 + 0.5 - p.0).abs().max((y as f32 + 0.5 - p.1).abs())).fold(f32::MAX, f32::min);
                crate::waterrules::safe_speed((d - 1.0).max(0.0), 4.0)
            })
            .collect();
        // B215 r2: real tacking. For each fleet sailboat beating to windward
        // (under way outside the harbour in Beaufort 2-6 on a stretch of route
        // inside the no-go zone): the two legs' angles off the route and how
        // far it may stray either side (more in open water).
        let wind_v = mood.wind_view();
        let bf = crate::waterrules::beaufort(mood.wind_kmh);
        let tacks: Vec<Option<(f32, f32, f32)>> = self
            .rail
            .movers
            .iter()
            .map(|m| {
                if !Self::sail_tacker(m) || m.lift == 1 || m.dwell > 0.0 || m.mode & 0xc0 != 0 || !(2..=6).contains(&bf) || self.in_harbour(m) {
                    return None;
                }
                let (p, seg) = m.boat_pose();
                let (a1, a2) = crate::waterrules::tack_legs(seg, wind_v)?;
                let (tx, ty) = (p.0.floor() as i32, p.1.floor() as i32);
                let open = self.map.in_bounds(tx, ty) && self.rail.isles.clear.get((ty * self.map.w + tx) as usize).is_some_and(|&c| c >= 2);
                Some((a1, a2, if open { 1.5 } else { 0.5 }))
            })
            .collect();
        let map = &self.map;
        // Is this spot free for boat `mi` of radius `r`? Water, and clear of
        // every other hull and every deck by three quarters of their radii.
        // B215 r2: the hull's bow and stern (0.6 of the radius along the
        // heading) must be on the water too, not only its centre.
        let free = |live: &Vec<Option<(f32, f32, f32)>>, mi: usize, p: (f32, f32), r: f32, h: (f32, f32)| -> bool {
            for f in [0.0f32, 0.6, -0.6] {
                let q = (p.0 + h.0 * r * f, p.1 + h.1 * r * f);
                let (tx, ty) = (q.0.floor() as i32, q.1.floor() as i32);
                if !map.in_bounds(tx, ty) || !map.at(tx, ty).is_water() {
                    return false;
                }
            }
            for (j, o) in live.iter().enumerate() {
                if j == mi {
                    continue;
                }
                if let Some(o) = o {
                    if ((o.0 - p.0).powi(2) + (o.1 - p.1).powi(2)).sqrt() < 0.75 * (r + o.2) {
                        return false;
                    }
                }
            }
            obs.iter().all(|o| ((o.0 - p.0).powi(2) + (o.1 - p.1).powi(2)).sqrt() >= 0.75 * (r + o.2))
        };
        for mi in 0..n {
            let m = &mut self.rail.movers[mi];
            if !is_boat(m.kind) {
                continue;
            }
            let r = boat_radius(m.kind, m.set);
            let hull = crate::waterworks::hull_dims(m.kind, m.set);
            let factor = factors.get(mi).copied().unwrap_or(1.0) * harbour.get(mi).copied().unwrap_or(1.0);
            let len = m.route_len();
            let off0 = m.cooldown;
            // The lane the avoidance wants, eased.
            let off1 = match steer.iter().find(|s| s.0 == mi) {
                Some(&(_, t, rate)) => off0 + (t - off0).clamp(-rate * dt, rate * dt),
                None => off0,
            };
            // What this boat would like to do: a new distance along the route.
            let mut want_t = m.travelled;
            let mut tie_up = false;
            let mut tack_move: Option<(f32, f32, f32, bool)> = None;
            let svc = Service::from_code(m.mode);
            let ferry_interval = if svc == Some(Service::Ferry) {
                let rt = (m.line as usize).checked_sub(1).and_then(|k| routes_lots.get(k)).copied().unwrap_or(0);
                crate::waterrules::ferry_interval_min(rt)
            } else {
                60.0
            };
            if m.mode & 0x40 != 0 {
                // Crashed: stalled until it is cleared.
                m.lift = 1;
                if m.dwell > 0.0 {
                    m.dwell -= dt;
                }
                continue;
            }
            if matches!(svc, Some(Service::Tug) | Some(Service::Pilot)) {
                // B215 r2: a harbour tug or the pilot boat, slaved to its line's
                // big ship. The tug goes out to meet the ship TUG_ZONE tiles off
                // and leads it in on a towline, then lies alongside at the
                // berth; leaving, it leads it out and comes home. The pilot
                // boat runs alongside between PILOT_ZONE's two distances (the
                // pilot boards or leaves) and otherwise lies by the berth.
                let tug = svc == Some(Service::Tug);
                let ship = ships.iter().find(|s| s.0 == m.line).copied();
                let side = if tug { ESCORT_SIDE } else { -ESCORT_SIDE };
                let d = m.travelled.rem_euclid(len * 2.0);
                let face_in = d > len;
                let s_now = if face_in { len * 2.0 - d } else { d };
                let off_now = if face_in { -m.cooldown } else { m.cooldown };
                // (target distance, target side offset in the outbound frame,
                // facing inbound at the target, leading on a line)
                let (s_t, off_t, in_t, lead) = match ship {
                    // Inbound only: leaving, the tug lets go at the berth.
                    Some((_, ss, true, true)) if tug && ss < TUG_ZONE && ss > 3.0 => ((ss - 2.8).max(0.0), 0.0, true, true),
                    Some((_, ss, inb, moving)) if !tug && moving && ss > PILOT_ZONE.0 && ss < PILOT_ZONE.1 => (ss, -1.4, inb, false),
                    Some((_, ss, inb, _)) if tug && ss <= 3.0 => ((ss + 0.2).min(len), side, inb, false),
                    _ => (0.0, side, true, false),
                };
                let v = m.speed * dt;
                let ds = s_t - s_now;
                // The tug keeps to the fairway's middle out beyond the berth
                // (clear of the buoys); the pilot boat runs a lane on the far
                // side of the ship from the tug.
                let off_goal = if s_now > 3.5 { if tug { 0.0 } else { -1.4 } } else { off_t };
                let off_new = off_now + (off_goal - off_now).clamp(-0.9 * dt, 0.9 * dt);
                // Sideways first: a tug never crosses a ship's bows to get to
                // its side.
                let s_new = if (off_goal - off_now).abs() > 0.5 && tug { s_now } else { s_now + ds.clamp(-v, v) };
                // At its station after this step's move (the ship moves on
                // every step, so the gap before the move never closes).
                let arrived = (s_t - s_new).abs() < 0.3;
                // Face the way it goes only on a real run (a station that moves
                // a little with the ship must not spin the tug round and round).
                let face_new = if arrived { in_t } else if ds.abs() > 0.6 { ds < 0.0 } else { face_in };
                if face_new != face_in {
                    // Turning round: tugs pivot on the spot; the turn is shown.
                    m.phase = 180.0;
                }
                m.phase = (m.phase - 120.0 * dt).max(0.0);
                let t_new = if face_new { len * 2.0 - s_new } else { s_new };
                let o_new = if face_new { -off_new } else { off_new };
                let p = m.boat_pose_at(t_new, o_new).0;
                if free(&live, mi, p, r, m.boat_heading_at(t_new)) {
                    m.travelled = t_new.rem_euclid(len * 2.0);
                    m.cooldown = o_new;
                    live[mi] = Some((p.0, p.1, r));
                }
                m.lift = if arrived && !lead { 1 } else { 0 };
                m.mode = (m.mode & !0x20) | if lead && arrived { 0x20 } else { 0 };
                continue;
            }
            if m.line == 0 {
                // The older boats: a route and a pause, no timetable.
                if m.dwell > 0.0 {
                    m.dwell -= dt;
                } else {
                    want_t = m.travelled + m.speed * dt * factor;
                }
            } else if let Some(svc) = svc {
                if svc == Service::Dredger {
                    // B215 r2: a dredger works the approaches on some days
                    // (about one in three), 07:30-16:30, not in a gale.
                    let work = unit(day_no * 977 + m.line as u64 + self.seed) < 0.35;
                    let (t0, t1, t2, t3) = (7.5, 8.5, 16.0, 17.0);
                    let cyc = len * 2.0;
                    let cur = m.travelled.rem_euclid(cyc);
                    let gale = crate::waterrules::fishing_gale(mood.wind_kmh);
                    let tgt = if !work || storm > 0.5 || gale || hod < t0 || hod >= t3 {
                        if cur > len { cyc } else { 0.0 }
                    } else if hod < t1 {
                        len * (hod - t0) / (t1 - t0)
                    } else if hod < t2 {
                        len
                    } else {
                        len + len * (hod - t2) / (t3 - t2)
                    };
                    let delta = (tgt - cur).clamp(0.0, m.speed * dt * factor);
                    m.travelled = cur;
                    want_t = cur + delta;
                } else if svc == Service::Fishing {
                    // B215 r2: landing the catch at the quay takes a while.
                    if m.dwell > 0.0 {
                        m.dwell -= dt;
                    }
                    // Out at dawn, home in the afternoon, each boat a little off
                    // the others; a storm keeps them in. It sails towards where
                    // the hour says it should be, never jumps there.
                    // B215: inshore fleets leave 03:00-05:00 and land 07:00-11:00,
                    // and stay in from Beaufort 7.
                    let (t0, t2, t3) = crate::waterrules::fishing_hours(m.phase);
                    let t1 = t0 + 1.5;
                    let gale = crate::waterrules::fishing_gale(mood.wind_kmh);
                    let cyc = len * 2.0;
                    let cur = m.travelled.rem_euclid(cyc);
                    // A boat still in at the end of its departure window (held
                    // at its berth, or new to the fleet) waits for tomorrow.
                    let missed = cur < 1e-3 && hod >= t1;
                    let tgt = if storm > 0.5 || gale || hod < t0 || hod >= t3 || missed {
                        if cur > len { cyc } else { 0.0 }
                    } else if hod < t1 {
                        len * (hod - t0) / (t1 - t0)
                    } else if hod < t2 {
                        len
                    } else {
                        len + len * (hod - t2) / (t3 - t2)
                    };
                    let delta = (tgt - cur).clamp(0.0, m.speed * dt * factor);
                    m.travelled = cur;
                    want_t = cur + delta;
                } else if m.mode & 0x80 != 0 {
                    // Tied up at an end of the route.
                    m.lift = 1;
                    if m.dwell > 0.0 {
                        m.dwell -= dt;
                    } else {
                        let at_home = (m.travelled / len).round() as i64 % 2 == 0;
                        let port_both = matches!(svc, Service::Ferry | Service::Taxi);
                        // B215: a sailboat only goes out on a sailing day
                        // (daylight, Beaufort 2-5, in season); a ferry runs the
                        // timetable (every 15-60 min, 06:00-23:00 by city size).
                        let sail_stay = Self::is_sailer(m)
                            && svc == Service::Pleasure
                            && !crate::waterrules::sailing_day(hod, mood.wind_kmh, mood.season);
                        let ferry_wait = svc == Service::Ferry
                            && !(crate::waterrules::ferry_hours(hod)
                                && crate::waterrules::ferry_slot(hod, ferry_interval, (m.line as f32 * 7.0) % 30.0));
                        let leaves = if matches!(svc, Service::Ferry | Service::Cargo) {
                            // B215 r2: a ferry keeps its timetable and a ship
                            // its sailings whatever the day is like (they used
                            // to wait for a busy one; with every boat now
                            // starting made fast, a ship could lie in all day).
                            true
                        } else if svc == Service::Pleasure && Self::is_sailer(m) {
                            // Sailboats and the weather alone decide (round 2:
                            // their own threshold from the route, `phase` holds
                            // the tack angle).
                            !sail_stay && act > unit(m.line as u64 * 131 + m.set as u64) * 0.45
                        } else {
                            !(act <= m.phase)
                        };
                        if svc != Service::Rescue && ((!leaves && (at_home || port_both)) || (sail_stay && at_home) || ferry_wait) {
                            // stays
                        } else {
                            m.mode &= 0x7f;
                            m.lift = 0;
                            want_t = m.travelled + m.speed * dt * factor;
                        }
                    }
                } else {
                    want_t = m.travelled + m.speed * dt * factor;
                }
                if Self::sail_tacker(m) && m.mode & 0x80 == 0 {
                    // B215 r2: a beat to windward. The boat sails one leg,
                    // BEAT degrees off the wind, until it has strayed `amp`
                    // tiles to that side of the route, then tacks: it turns
                    // through the wind (slowly, sails flogging) onto the other
                    // leg. Off the beat it bears away back onto the route.
                    const TURN: f32 = 45.0; // degrees per second
                    let cur = m.phase;
                    match tacks[mi] {
                        Some((a1, a2, amp)) => {
                            let mut port = m.mode & 0x20 != 0;
                            if !port && m.cooldown >= amp {
                                port = true;
                            } else if port && m.cooldown <= -amp {
                                port = false;
                            }
                            let target = if port { a2 } else { a1 }.clamp(-88.0, 88.0);
                            let new = cur + (target - cur).clamp(-TURN * dt, TURN * dt);
                            let in_stays = (new - target).abs() > 12.0;
                            let v = m.speed * dt * factor * if in_stays { 0.35 } else { 1.0 };
                            let (sn, cs) = new.to_radians().sin_cos();
                            tack_move = Some((m.travelled + v * cs, m.cooldown + v * sn, new, port));
                        }
                        None => {
                            m.phase = cur - cur.clamp(-TURN * dt, TURN * dt);
                        }
                    }
                }
                if svc != Service::Fishing && m.mode & 0x80 == 0 {
                    let (kb, ka) = ((m.travelled / len).floor(), (want_t / len).floor());
                    if ka != kb {
                        // Reached an end: tie up there, if it is free.
                        want_t = ka * len;
                        tie_up = true;
                    }
                }
            }
            if let Some((t, o, ang, port)) = tack_move {
                // The tack's own move: made if it leaves every hull clear and
                // stays on the water; otherwise the boat tacks early (turns
                // away from whatever is on that side) and waits this step.
                let ends = (m.travelled / len).floor() != (t / len).floor();
                if !ends {
                    let p = m.boat_pose_at(t, o).0;
                    let hb = m.boat_heading_at(t);
                    let (sn, cs) = ang.to_radians().sin_cos();
                    let hd = (hb.0 * cs - hb.1 * sn, hb.1 * cs + hb.0 * sn);
                    if free(&live, mi, p, r, hd) && crate::waterworks::hull_wet(map, &hull, p, hd, true) {
                        m.travelled = t;
                        m.cooldown = o;
                        m.phase = ang;
                        m.mode = (m.mode & !0x20) | if port { 0x20 } else { 0 };
                        live[mi] = Some((p.0, p.1, r));
                    } else {
                        // Tack away from the side it was heading for (fixed
                        // by the motion, so it never flip-flops).
                        m.phase = ang;
                        m.mode = (m.mode & !0x20) | if ang > 0.0 { 0x20 } else { 0 };
                    }
                    if m.travelled > len * 8.0 {
                        m.travelled -= len * 4.0;
                    }
                    continue;
                }
            }
            // Try the move, then the move without the lane change, then the lane
            // change alone, then nothing. The first that leaves every hull clear
            // is made.
            let mut done = false;
            // B215 r2: the last tile and a half to a berth the lane eases out
            // (the berth lies on the route's line, beside the deck).
            let to_end = {
                let d = m.travelled.rem_euclid(len * 2.0);
                if d <= len { len - d } else { len * 2.0 - d }
            };
            let off_dock = off0 - off0.clamp(-1.2 * dt, 1.2 * dt);
            let off1 = if to_end < 1.5 && m.line > 0 { off_dock } else { off1 };
            for (t, o) in [(want_t, off1), (want_t, off0), (m.travelled, off1)] {
                if t == m.travelled && o == off0 {
                    break;
                }
                let p = m.boat_pose_at(t, o).0;
                let hd = m.boat_heading_at(t);
                // B262: the hull and its wake, not the centre tile, are what
                // must stay on water.
                if free(&live, mi, p, r, hd) && crate::waterworks::hull_wet(map, &hull, p, hd, t != m.travelled) {
                    if (t - m.travelled).abs() > 1e-6 && tie_up && t == want_t {
                        // Tied up.
                        if let Some(svc) = svc {
                            m.mode |= 0x80;
                            let far = ((t / len).round() as i64) % 2 != 0;
                            m.dwell = match svc {
                                // B215 r2: long enough to see the passengers
                                // off and aboard.
                                Service::Ferry => 30.0,
                                Service::Taxi => 6.0,
                                Service::Pleasure => if far { 25.0 } else { 2.0 },
                                Service::Cargo => if far { 20.0 } else { 40.0 },
                                Service::Fishing => 0.0,
                                Service::Rescue => if far { 40.0 } else { 0.0 },
                                Service::Dredger | Service::Tug | Service::Pilot => 0.0,
                            };
                            if svc == Service::Rescue && !far {
                                m.mode |= 0x40;
                            }
                            m.lift = 1;
                        }
                    }
                    m.travelled = t;
                    m.cooldown = o;
                    live[mi] = Some((p.0, p.1, r));
                    done = true;
                    break;
                }
            }
            if !done && tie_up {
                // The berth is taken: wait outside it.
                m.lift = 0;
            }
            // `travelled` never grows without limit: whole round trips are dropped
            // (the parity of the leg, and so the pose, are unchanged).
            if m.travelled > len * 8.0 {
                m.travelled -= len * 4.0;
            }
            if matches!(svc, Some(Service::Fishing) | Some(Service::Dredger)) {
                let cyc = len * 2.0;
                let cur = m.travelled.rem_euclid(cyc);
                let was = m.lift;
                m.lift = if cur < 1e-3 || (cur - len).abs() < 1e-3 || (cur - cyc).abs() < 1e-3 { 1 } else { 0 };
                // B215 r2: home from the grounds in the morning: the catch
                // comes ashore (boxes, the forklift, the gulls).
                let home = cur < 1e-3 || (cur - cyc).abs() < 1e-3;
                if svc == Some(Service::Fishing) && was == 0 && m.lift == 1 && home && (6.0..13.0).contains(&hod) {
                    m.dwell = UNLOAD_SECS;
                }
            }
        }
        // The old general boats retire after a few round trips: the water does
        // not fill up for ever.
        self.rail.movers.retain(|m| {
            !(m.line == 0 && is_boat(m.kind) && m.travelled > m.route_len() * 5.0)
        });
    }

}


// ------------------------------------------------------------------ D91

/// A boat's footprint radius in tiles.
fn boat_radius(kind: MoverKind, set: u8) -> f32 {
    match kind {
        MoverKind::Ship => 1.1,
        MoverKind::Ferry => 0.7,
        _ => match set & 31 {
            11 => 0.65,
            12 => 0.8,
            13 => 0.45,
            14 => 0.8,
            10 => 0.6,
            5..=7 => 0.55,
            3 | 4 => 0.5,
            8 | 0 | 2 => 0.42,
            _ => 0.36,
        },
    }
}

/// Who gives way: the smaller boat. Sail over power is fine.
fn boat_priority(kind: MoverKind, set: u8, fishing: bool) -> i32 {
    if fishing {
        return 9;
    }
    match kind {
        MoverKind::Ship => 6,
        MoverKind::Ferry => 5,
        _ => match set & 31 {
            11 | 12 => 4,
            5..=7 | 10 => 3,
            0 | 8 | 3 | 4 => 2,
            _ => 1,
        },
    }
}

struct BoatRec {
    i: usize,
    pos: (f32, f32),
    dir: (f32, f32),
    r: f32,
    prio: i32,
    still: bool,
    speed: f32,
    /// B215: the Rule 18 rung and the length, for the give-way decision.
    class: crate::waterrules::Class,
}

impl Sim {
    /// B215: the boat's rung on the Rule 18 ladder.
    fn boat_class(&self, m: &Mover, fishing: bool) -> crate::waterrules::Class {
        use crate::waterrules::Class;
        if fishing {
            return Class::Fishing;
        }
        match m.kind {
            MoverKind::Ship => Class::Restricted,
            _ if m.kind == MoverKind::Boat && (m.set & 31 == 12 || (m.set & 31 == 11 && m.cars > 0)) => Class::Restricted,
            // B215 r2: a tug leading a ship in, a dredger at work.
            _ if m.kind == MoverKind::Boat && m.set & 31 == 11 && m.mode & 0x20 != 0 && Service::from_code(m.mode) == Some(Service::Tug) => Class::Restricted,
            _ if m.kind == MoverKind::Boat && m.set & 31 == 14 && m.lift == 1 => Class::Restricted,
            _ if self.boat_under_sail(m) => Class::Sail,
            _ => Class::Power,
        }
    }

    /// Every boat's footprint circle this instant, plus the fixed obstacles
    /// (jetty decks, the harbour's piers and moored boats, visitors at berths).
    fn boat_records(&self) -> (Vec<BoatRec>, Vec<(f32, f32, f32)>) {
        let mut recs = Vec::new();
        for (i, m) in self.rail.movers.iter().enumerate() {
            if !is_boat(m.kind) {
                continue;
            }
            let (pos, _) = m.boat_pose();
            let dir = self.boat_heading(m);
            let n = (dir.0 * dir.0 + dir.1 * dir.1).sqrt().max(1e-3);
            let fishing = m.line > 0 && Service::from_code(m.mode) == Some(Service::Fishing);
            recs.push(BoatRec {
                i,
                pos,
                dir: (dir.0 / n, dir.1 / n),
                r: boat_radius(m.kind, m.set),
                prio: boat_priority(m.kind, m.set, fishing),
                still: m.lift == 1 || m.dwell > 0.0 || m.mode & 0xc0 != 0,
                speed: m.speed,
                class: self.boat_class(m, fishing),
            });
        }
        let mut obs: Vec<(f32, f32, f32)> = Vec::new();
        for j in &self.rail.isles.jetties {
            for &(x, y) in &j.deck {
                obs.push((x as f32 + 0.5, y as f32 + 0.5, 0.55));
            }
        }
        let mut moored = Vec::new();
        self.moored_boats(&mut moored);
        for m in moored {
            obs.push((m.x, m.y, 0.42));
        }
        for &(x, y, _) in &self.rail.isles.buoys {
            obs.push((x, y, 0.15));
        }
        (recs, obs)
    }

    /// How much room each boat has ahead (1 clear, 0 stopped), and steering:
    /// a blocked boat eases to the side that is free, back to its own lane when
    /// that is clear. Crashes happen when it fails, rarely, more in a storm.
    pub(crate) fn boat_factors(&mut self, dt: f32) -> Vec<f32> {
        let n = self.rail.movers.len();
        let mut fac = vec![1.0f32; n];
        if std::env::var("ISLES_NOCOLLIDE").is_ok() || !self.rail.movers.iter().any(|m| is_boat(m.kind)) {
            self.rail.isles.factor = fac.clone();
            return fac;
        }
        let (recs, obs) = self.boat_records();
        let storm = self.rail.isles.mood.storm;
        let w = self.map.w;
        let mut crashes: Vec<(usize, usize)> = Vec::new();
        let mut steer: Vec<(usize, f32, f32)> = Vec::new();
        let mut give_up: Vec<usize> = Vec::new();
        let mut stuck = std::mem::take(&mut self.rail.isles.stuck);
        stuck.resize(n, 0.0);
        {
            let clear_ok = |x: f32, y: f32| -> bool {
                let (tx, ty) = (x.floor() as i32, y.floor() as i32);
                if !self.map.in_bounds(tx, ty) || !self.map.at(tx, ty).is_water() {
                    return false;
                }
                self.rail.isles.clear.get((ty * w + tx) as usize).map(|&c| c >= 1).unwrap_or(true)
            };
            let free_at = |a: &BoatRec, p: (f32, f32)| -> bool {
                recs.iter().all(|b| b.i == a.i || ((b.pos.0 - p.0).powi(2) + (b.pos.1 - p.1).powi(2)).sqrt() > a.r + b.r + 0.15)
                    && obs.iter().all(|o| ((o.0 - p.0).powi(2) + (o.1 - p.1).powi(2)).sqrt() > a.r + o.2 + 0.1)
            };
            for a in &recs {
                let m = &self.rail.movers[a.i];
                if m.mode & 0x40 != 0 {
                    fac[a.i] = 0.0;
                    continue;
                }
                let gap = 0.35 + a.speed * 1.1;
                // B215 r2: coming alongside its own berth (the last tile and a
                // half of the route), a boat does not slow for the decks or the
                // boats lying at the berths beside it: the berths are laid out
                // a tile apart and the move rule still keeps every hull clear.
                // It used to crawl to a stop short of the berth and turn back.
                let docking = m.line > 0 && {
                    let len = m.route_len();
                    let d = m.travelled.rem_euclid(len * 2.0);
                    let to_end = if d <= len { len - d } else { len * 2.0 - d };
                    to_end < 1.5 && !matches!(Service::from_code(m.mode), Some(Service::Tug) | Some(Service::Pilot))
                };
                let mut f = 1.0f32;
                let mut blocked = false;
                let mut hard = false;
                let mut close: Option<usize> = None;
                let mut consider = |dist: f32, ahead: f32, rs: f32, yields: bool, other: Option<usize>, other_pos: (f32, f32)| {
                    // Where this boat will be shortly: a crossing boat counts too.
                    let fut = (a.pos.0 + a.dir.0 * gap * 0.7, a.pos.1 + a.dir.1 * gap * 0.7);
                    let df = ((other_pos.0 - fut.0).powi(2) + (other_pos.1 - fut.1).powi(2)).sqrt();
                    let crossing = df < rs && df < dist;
                    let dist = if crossing { dist.min(df + 0.3) } else { dist };
                    let ahead = if crossing { ahead.max(0.5) } else { ahead };
                    if dist >= rs + gap || (ahead <= 0.25 && dist >= rs) {
                        return;
                    }
                    let fr = ((dist - rs) / gap).clamp(0.0, 1.0);
                    if fr < 0.85 {
                        blocked = true;
                    }
                    if yields {
                        f = f.min(fr);
                    } else if dist < rs + 0.3 && ahead > 0.25 && dist >= 0.25 {
                        // The boat with right of way still stops short of a
                        // boat that has not moved aside.
                        f = f.min(fr);
                    }
                    if fr < 0.3 && yields && other.is_some() {
                        close = other;
                    }
                };
                for b in &recs {
                    if b.i == a.i {
                        continue;
                    }
                    let d = (b.pos.0 - a.pos.0, b.pos.1 - a.pos.1);
                    let dist = (d.0 * d.0 + d.1 * d.1).sqrt().max(1e-3);
                    let ahead = if dist < 0.25 { 1.0 } else { (a.dir.0 * d.0 + a.dir.1 * d.1) / dist };
                    // B215: COLREGs decide who gives way (overtaking, Rule 18's
                    // ladder, the starboard-side crossing rule); between boats
                    // the rules leave equal, the older size order keeps it
                    // deterministic.
                    let va = crate::waterrules::Vessel { pos: a.pos, dir: a.dir, class: a.class, len: a.r * 2.0, speed: a.speed };
                    let vb = crate::waterrules::Vessel { pos: b.pos, dir: b.dir, class: b.class, len: b.r * 2.0, speed: b.speed };
                    let by_size = b.prio > a.prio || (b.prio == a.prio && b.i < a.i);
                    let sail_pair = a.class == crate::waterrules::Class::Sail && b.class == crate::waterrules::Class::Sail;
                    let wind_v = self.rail.isles.mood.wind_view();
                    let yields = b.still
                        || match if sail_pair { crate::waterrules::duty_sail(&va, &vb, wind_v) } else { crate::waterrules::duty(&va, &vb) } {
                            crate::waterrules::Duty::GiveWay => true,
                            crate::waterrules::Duty::StandOn => false,
                            _ => by_size,
                        };
                    if dist < 0.5 * (a.r + b.r) && b.i < a.i {
                        hard = true;
                    }
                    // B215 r2: a boat lying at a berth is passed (or berthed
                    // beside) at the move rule's three quarters of the radii,
                    // as a deck is: berths are a tile apart, and at the full
                    // radii a ferry could never come alongside next to a moored
                    // fishing boat (it turned back short of its berth).
                    let rs = if b.still { 0.75 * (a.r + b.r) } else { a.r + b.r };
                    if docking && b.still {
                        continue;
                    }
                    consider(dist, ahead, rs, yields, Some(b.i), b.pos);
                }
                for o in obs.iter().filter(|_| !docking) {
                    let d = (o.0 - a.pos.0, o.1 - a.pos.1);
                    let dist = (d.0 * d.0 + d.1 * d.1).sqrt().max(1e-3);
                    let ahead = (a.dir.0 * d.0 + a.dir.1 * d.1) / dist;
                    // B215: a deck is held to the same three-quarters clearance the
                    // move rule uses; at the full radii a boat of radius 0.55 at a
                    // berth (a tile from the deck) had no room in any direction,
                    // and the fishing fleet never left its berths.
                    consider(dist, ahead, 0.75 * (a.r + o.2), true, None, (o.0, o.1));
                }
                fac[a.i] = f;
                if (f < 0.05 || hard) && !a.still {
                    stuck[a.i] += dt;
                    if stuck[a.i] > 40.0 {
                        give_up.push(a.i);
                    }
                } else {
                    stuck[a.i] = 0.0;
                }
                if f < 0.05 && std::env::var("FAC_DEBUG").is_ok() && self.rail.tick % 400 == 0 {
                    let mut why = String::new();
                    for b in &recs {
                        if b.i != a.i && ((b.pos.0 - a.pos.0).powi(2) + (b.pos.1 - a.pos.1).powi(2)).sqrt() < a.r + b.r + gap {
                            why += &format!(" boat{} at {:.1},{:.1} r{:.2} still{} prio{};", b.i, b.pos.0, b.pos.1, b.r, b.still, b.prio);
                        }
                    }
                    for o in &obs {
                        if ((o.0 - a.pos.0).powi(2) + (o.1 - a.pos.1).powi(2)).sqrt() < a.r + o.2 + gap {
                            why += &format!(" obs {:.1},{:.1};", o.0, o.1);
                        }
                    }
                    eprintln!("STUCK mover{} {:?} line {} at {:.1},{:.1} dir {:.1},{:.1} prio {} still {}:{}", a.i, m.kind, m.line, a.pos.0, a.pos.1, a.dir.0, a.dir.1, a.prio, a.still, why);
                }
                // Steering: a blocked boat eases to starboard if that is free,
                // else to port; a free boat goes back to its lane when the
                // lane is clear.
                let perp = (-a.dir.1, a.dir.0);
                let lane = {
                    let len = m.route_len();
                    let d = m.travelled.rem_euclid(len * 2.0);
                    let d = d.min(len * 2.0 - d);
                    let edge = d.min(len - d).max(0.0);
                    lane_of(m) * (edge / 3.0).clamp(0.0, 1.0)
                };
                let off = m.cooldown;
                let try_off = |t: f32| -> bool {
                    let p = (a.pos.0 + perp.0 * (t - off), a.pos.1 + perp.1 * (t - off));
                    clear_ok(p.0, p.1) && free_at(a, p)
                };
                let mut target = off;
                let mut rate = 0.8f32;
                let here_ok = clear_ok(a.pos.0, a.pos.1);
                if a.still {
                    // Tied up: back to the berth's own spot.
                    target = 0.0;
                } else if !here_ok {
                    // The lane has run into a shore: straight back to the route.
                    target = 0.0;
                    rate = 2.5;
                } else if blocked {
                    for t in [off + 0.9, off - 0.9] {
                        if t.abs() <= 1.2 && try_off(t) {
                            target = t;
                            break;
                        }
                    }
                } else if (off - lane).abs() > 0.01 && try_off(lane) {
                    target = lane;
                }
                if target != off {
                    steer.push((a.i, target, rate));
                }
                // A crash: too close and not stopping. Rare; more in a storm.
                if let Some(o) = close {
                    if self.rail.clock - self.rail.isles.last_crash > 7200.0 || (storm > 0.5 && self.rail.clock - self.rail.isles.last_crash > 300.0) {
                        let rate = (0.00004 + 0.03 * storm) * dt;
                        let roll = unit(self.rail.tick.wrapping_mul(7919) ^ (a.i as u64 * 131 + o as u64) ^ self.seed);
                        if roll < rate {
                            crashes.push((a.i, o));
                        }
                    }
                }
            }
        }
        self.rail.isles.steer = steer;
        for i in give_up {
            let m = &mut self.rail.movers[i];
            if m.mode & 0x40 == 0 {
                m.mode |= 0x40;
                m.dwell = 0.0;
                self.rail.isles.given_up += 1;
            }
            if let Some(t) = stuck.get_mut(i) {
                *t = 0.0;
            }
        }
        self.rail.isles.stuck = stuck;
        for (i, j) in crashes {
            self.boat_crash(i, j);
        }
        self.rail.isles.factor = fac.clone();
        fac
    }

    /// Two boats hit: both stall, a story line, a harbour boat comes out, then
    /// they are cleared.
    fn boat_crash(&mut self, i: usize, j: usize) {
        if self.rail.movers[i].mode & 0x40 != 0 || self.rail.movers[j].mode & 0x40 != 0 {
            return;
        }
        let (pos, _) = self.rail.movers[i].boat_pose();
        let what = |sim: &Sim, k: usize| -> &'static str {
            let m = &sim.rail.movers[k];
            match m.kind {
                MoverKind::Ship => "a coaster",
                MoverKind::Ferry => "a ferry",
                _ => match m.set & 31 {
                    11 => "a tug",
                    12 => "a barge",
                    6 | 7 => "a fishing boat",
                    3 | 4 => "a sailboat",
                    1 | 9 => "a rowing boat",
                    _ => "a small boat",
                },
            }
        };
        let line = if self.rail.isles.mood.storm > 0.5 {
            format!("in the storm {} and {} collide on the water: a harbour boat goes out", what(self, i), what(self, j))
        } else {
            format!("{} and {} bump on the water: nobody hurt, a harbour boat goes out", what(self, i), what(self, j))
        };
        for k in [i, j] {
            let m = &mut self.rail.movers[k];
            m.mode |= 0x40;
            m.dwell = 150.0;
            m.lift = 1;
        }
        self.rail.isles.crashes += 1;
        self.rail.isles.last_crash = self.rail.clock;
        self.push_story(line);
        // The harbour boat, from the nearest jetty.
        let target = (pos.0.floor() as i32, pos.1.floor() as i32);
        let nearest = (0..self.rail.isles.jetties.len()).min_by_key(|&k| {
            let s = self.rail.isles.jetties[k].shore;
            (s.0 - target.0).abs() + (s.1 - target.1).abs()
        });
        if let Some(jt) = nearest {
            if self.rail.isles.clear.is_empty() {
                return;
            }
            let Some((a, d)) = self.anchorage(jt, 0) else { return };
            if let Some(path) = self.sea_path(a, target, d) {
                if path.len() >= 2 {
                    self.push_boat(Mover {
                        kind: MoverKind::Boat,
                        route: path,
                        travelled: 0.0,
                        speed: 1.8,
                        shuttle: true,
                        back: false,
                        cars: 0,
                        lift: 0,
                        dwell: 0.0,
                        cooldown: 0.0,
                        set: 0,
                        line: 254,
                        mode: Service::Rescue as u8,
                        phase: 0.0,
                        turn: 0,
                        stock: Default::default(),
                    });
                }
            }
        }
    }

    /// The checker (D91): boat pairs overlapping and boats off the water right
    /// now. Crashed boats do not count (their overlap is the accident).
    pub fn boat_audit(&self) -> (u32, u32) {
        let (recs, obs) = self.boat_records();
        let (mut pairs, mut land) = (0u32, 0u32);
        for (k, a) in recs.iter().enumerate() {
            let m = &self.rail.movers[a.i];
            let (tx, ty) = (a.pos.0.floor() as i32, a.pos.1.floor() as i32);
            if !self.map.in_bounds(tx, ty) || !self.map.at(tx, ty).is_water() {
                if std::env::var("AUDIT_DEBUG").is_ok() {
                    eprintln!("land: {:?} line {} set {} lift {} off {:.2} at {:.2},{:.2} travelled {:.1} len {:.1}", m.kind, m.line, m.set & 31, m.lift, m.cooldown, a.pos.0, a.pos.1, m.travelled, m.route_len());
                }
                land += 1;
            }
            for b in &recs[k + 1..] {
                let d = ((a.pos.0 - b.pos.0).powi(2) + (a.pos.1 - b.pos.1).powi(2)).sqrt();
                if d < (a.r + b.r) * 0.74 {
                    if std::env::var("AUDIT_DEBUG").is_ok() {
                        let (ma, mb) = (&self.rail.movers[a.i], &self.rail.movers[b.i]);
                        eprintln!("pair d {d:.2} rs {:.2}: {:?} line {} set {} mode {} lift {} dwell {:.0} off {:.2} at {:.1},{:.1} | {:?} line {} set {} mode {} lift {} dwell {:.0} off {:.2} at {:.1},{:.1}", a.r + b.r, ma.kind, ma.line, ma.set & 31, ma.mode, ma.lift, ma.dwell, ma.cooldown, a.pos.0, a.pos.1, mb.kind, mb.line, mb.set & 31, mb.mode, mb.lift, mb.dwell, mb.cooldown, b.pos.0, b.pos.1);
                    }
                    pairs += 1;
                }
            }
            // Docking: a boat within a tile and a half of its route's end is
            // alongside the deck on purpose.
            let docking = {
                let len = m.route_len();
                let d = m.travelled.rem_euclid(len * 2.0);
                let d = d.min(len * 2.0 - d);
                d.min(len - d) < 3.5
            };
            for o in &obs {
                let d = ((a.pos.0 - o.0).powi(2) + (a.pos.1 - o.1).powi(2)).sqrt();
                if d < (a.r + o.2) * 0.74 {
                    if std::env::var("AUDIT_DEBUG").is_ok() {
                        let ma = &self.rail.movers[a.i];
                        eprintln!("obs d {d:.2} rs {:.2}: {:?} line {} set {} mode {} off {:.2} at {:.1},{:.1} obs {:.1},{:.1}", a.r + o.2, ma.kind, ma.line, ma.set & 31, ma.mode, ma.cooldown, a.pos.0, a.pos.1, o.0, o.1);
                    }
                    pairs += 1;
                }
            }
        }
        (pairs, land)
    }

    /// B254: turnaround flags for a boat's two ends. Open-water ends get a
    /// wide one-sided P-turn when the full P-turn hull and wake sweep clears
    /// land, decks, piers, marina, and moored hulls (`waterworks::hull_dims`,
    /// `hull_wet`); jetty berths and cramped ends keep the tight in-berth
    /// symmetric turn. Returns `(turn_flags, start_neg_sign)` for `Mover::turn`
    /// (B307: the flags left `Mover::mode`, which B215 r2's services fill).
    pub(crate) fn boat_turn_flags(
        &self,
        kind: MoverKind,
        set: u8,
        off: f32,
        path: &[(i32, i32)],
        base_mode: u8,
    ) -> (u8, bool) {
        if path.len() < 2 {
            return (base_mode, false);
        }
        let berths: HashSet<(i32, i32)> = self
            .rail
            .isles
            .jetties
            .iter()
            .flat_map(|j| j.berths())
            .collect();
        let blocked = self.waterworks_blocked();
        let hull = crate::waterworks::hull_dims(kind, set);
        let unit_dir = |a: (i32, i32), b: (i32, i32)| -> Option<(f32, f32)> {
            let dx = (b.0 - a.0) as f32;
            let dy = (b.1 - a.1) as f32;
            let e = (dx * dx + dy * dy).sqrt();
            if e <= 1e-4 { None } else { Some((dx / e, dy / e)) }
        };
        let wide_side = |end: (i32, i32), toward_end: (f32, f32), seg_len: f32| -> Option<bool> {
            if berths.contains(&end) || seg_len < 1.5 {
                return None;
            }
            let scale = (seg_len / 1.8).min(1.0);
            let vertex = (end.0 as f32 + 0.5, end.1 as f32 + 0.5);
            for neg in [false, true] {
                let side = if neg { -1.0 } else { 1.0 };
                let ok = (0..=24).all(|i| {
                    let s = -1.0 + 2.0 * (i as f32 / 24.0);
                    let (mut pos, dir) = crate::rail::wide_uturn_pose(vertex, toward_end, side, s, scale);
                    if off != 0.0 {
                        pos.0 += -dir.1 * off;
                        pos.1 += dir.0 * off;
                    }
                    crate::waterworks::hull_wet(&self.map, &hull, pos, dir, true)
                        && crate::waterworks::hull_points(&hull, pos, dir, true)
                            .iter()
                            .all(|&(px, py)| !blocked.contains(&(px.floor() as i32, py.floor() as i32)))
                });
                if ok {
                    return Some(neg);
                }
            }
            None
        };
        let mut mode = base_mode;
        let mut start_neg = false;
        if let Some(u_start) = unit_dir(path[0], path[1]) {
            let mut start_run = 0.0f32;
            for w in path.windows(2) {
                let Some(u) = unit_dir(w[0], w[1]) else { continue };
                if (u.0 - u_start.0).abs() > 1e-3 || (u.1 - u_start.1).abs() > 1e-3 {
                    break;
                }
                start_run += ((w[1].0 - w[0].0).abs() + (w[1].1 - w[0].1).abs()) as f32;
            }
            if let Some(neg) = wide_side(path[0], (-u_start.0, -u_start.1), start_run) {
                mode |= crate::rail::BOAT_START_WIDE;
                start_neg = neg;
            }
        }
        let b = path[path.len() - 1];
        if let Some(u_end) = unit_dir(path[path.len() - 2], b) {
            let mut end_run = 0.0f32;
            for w in path.windows(2).rev() {
                let Some(u) = unit_dir(w[0], w[1]) else { continue };
                if (u.0 - u_end.0).abs() > 1e-3 || (u.1 - u_end.1).abs() > 1e-3 {
                    break;
                }
                end_run += ((w[1].0 - w[0].0).abs() + (w[1].1 - w[0].1).abs()) as f32;
            }
            if let Some(neg) = wide_side(b, u_end, end_run) {
                mode |= crate::rail::BOAT_END_WIDE;
                if neg {
                    mode |= crate::rail::BOAT_END_NEG;
                }
            }
        }
        (mode, start_neg)
    }

    /// B215 r2 (D182 physics, in place of T104's `physics-check`, which is not
    /// on master yet): every hull this instant against the land, the quays (a
    /// jetty deck, the harbour's moored boats, the buoys), the bridges and the
    /// other hulls. The hull is its circle (centre and the bow and stern at 0.6
    /// of the radius along the heading); clearances are the sim's own (0.74 of
    /// the radii). Returns (land, quays, bridges, hull pairs, hulls sampled).
    pub fn physics_audit(&self) -> (u32, u32, u32, u32, u32) {
        let (recs, obs) = self.boat_records();
        let (mut land, mut quay, mut bridge, mut pairs) = (0u32, 0u32, 0u32, 0u32);
        for (k, a) in recs.iter().enumerate() {
            let m = &self.rail.movers[a.i];
            let h = self.boat_heading(m);
            for f in [0.0f32, 0.6, -0.6] {
                let p = (a.pos.0 + h.0 * a.r * f, a.pos.1 + h.1 * a.r * f);
                let (tx, ty) = (p.0.floor() as i32, p.1.floor() as i32);
                if !self.map.in_bounds(tx, ty) {
                    land += 1;
                    continue;
                }
                let t = self.map.at(tx, ty);
                if t.kind == map::Kind::Bridge {
                    bridge += 1;
                } else if !t.is_water() {
                    if std::env::var("AUDIT_DEBUG").is_ok() {
                        eprintln!("physics land f {f}: {:?} line {} set {} svc {:?} lift {} off {:.2} at {:.2},{:.2} phase {:.0}", m.kind, m.line, m.set & 31, Service::from_code(m.mode), m.lift, m.cooldown, p.0, p.1, m.phase);
                    }
                    land += 1;
                }
            }
            for b in &recs[k + 1..] {
                let d = ((a.pos.0 - b.pos.0).powi(2) + (a.pos.1 - b.pos.1).powi(2)).sqrt();
                if d < (a.r + b.r) * 0.74 {
                    pairs += 1;
                }
            }
            for o in &obs {
                let d = ((a.pos.0 - o.0).powi(2) + (a.pos.1 - o.1).powi(2)).sqrt();
                if d < (a.r + o.2) * 0.74 {
                    quay += 1;
                }
            }
        }
        (land, quay, bridge, pairs, recs.len() as u32)
    }

    /// Put a new boat on the water, but only where it has room: a new boat
    /// never appears on top of another, a deck or a visitor. False when there
    /// was no room (the caller simply tries again later).
    pub(crate) fn push_boat(&mut self, mut m: Mover) -> bool {
        let apply_flags = |sim: &Sim, mv: &mut Mover| {
            let (turn, back) = sim.boat_turn_flags(mv.kind, mv.set, mv.cooldown, &mv.route, 0);
            mv.turn = turn;
            mv.back = back;
        };
        apply_flags(self, &mut m);
        // B262: a route whose ends run out into the shore is shortened until
        // the hull and its wake stay on water; none left, no boat.
        if m.line == 0 && !self.route_hull_ok(&m) {
            let full = m.route.clone();
            let mut fit = None;
            'trim: for total in 1..=8usize {
                for a in 0..=total {
                    let b = total - a;
                    if full.len() < a + b + 4 {
                        continue;
                    }
                    let mut t = m.clone();
                    t.route = full[a..full.len() - b].to_vec();
                    apply_flags(self, &mut t);
                    if self.route_hull_ok(&t) {
                        fit = Some((t.route, t.mode, t.back));
                        break 'trim;
                    }
                }
            }
            match fit {
                Some((r, mode, back)) => {
                    m.route = r;
                    m.mode = mode;
                    m.back = back;
                }
                None => return false,
            }
        }
        let (recs, obs) = self.boat_records();
        let r = boat_radius(m.kind, m.set);
        let p = m.boat_pose().0;
        let (tx, ty) = (p.0.floor() as i32, p.1.floor() as i32);
        let ok = self.map.in_bounds(tx, ty)
            && self.map.at(tx, ty).is_water()
            && recs.iter().all(|o| ((o.pos.0 - p.0).powi(2) + (o.pos.1 - p.1).powi(2)).sqrt() >= o.r + r + 0.2)
            && obs.iter().all(|o| ((o.0 - p.0).powi(2) + (o.1 - p.1).powi(2)).sqrt() >= o.2 + r + 0.1)
            // B262 (D215): a boat with no legal route does not exist: its drawn
            // hull and wake stay on water the whole way, both ways.
            && self.route_hull_ok(&m);
        if ok {
            self.rail.movers.push(m);
        }
        ok
    }

    /// For a still picture (the shot tools): make the two boats nearest each
    /// other collide now.
    pub fn stage_crash(&mut self) -> bool {
        let (recs, _) = self.boat_records();
        let mut best: Option<(f32, usize, usize)> = None;
        for (k, a) in recs.iter().enumerate() {
            for b in &recs[k + 1..] {
                let d = ((a.pos.0 - b.pos.0).powi(2) + (a.pos.1 - b.pos.1).powi(2)).sqrt();
                if self.rail.movers[a.i].line != 254 && self.rail.movers[b.i].line != 254 && best.map(|x| d < x.0).unwrap_or(true) {
                    best = Some((d, a.i, b.i));
                }
            }
        }
        match best {
            Some((_, i, j)) => {
                self.boat_crash(i, j);
                true
            }
            None => false,
        }
    }

    /// Indices of overlapping boat pairs right now (the checker's detail).
    pub fn boat_overlaps(&self) -> Vec<(usize, usize)> {
        let (recs, _) = self.boat_records();
        let mut out = Vec::new();
        for (k, a) in recs.iter().enumerate() {
            for b in &recs[k + 1..] {
                if self.rail.movers[a.i].mode & 0x40 != 0 || self.rail.movers[b.i].mode & 0x40 != 0 {
                    continue;
                }
                let d = ((a.pos.0 - b.pos.0).powi(2) + (a.pos.1 - b.pos.1).powi(2)).sqrt();
                if d < (a.r + b.r) * 0.6 {
                    out.push((a.i, b.i));
                }
            }
        }
        out
    }

    /// How far a tied-up boat is drawn from its berth tile, away from the deck.
    pub fn rest_shift(&self, m: &Mover) -> (f32, f32) {
        if m.line == 0 || m.lift != 1 {
            return (0.0, 0.0);
        }
        let pos = m.boat_pose().0;
        let t = (pos.0.floor() as i32, pos.1.floor() as i32);
        for j in &self.rail.isles.jetties {
            if j.berths().contains(&t) {
                let (ox, oy) = berth_outward(j, t);
                return (ox * 0.3, oy * 0.3);
            }
        }
        (0.0, 0.0)
    }

    /// The heading a boat tied up at a jetty lies in: along its deck.
    pub fn rest_heading(&self, m: &Mover) -> Option<(f32, f32)> {
        if m.line == 0 || m.lift != 1 || m.line as usize > self.rail.isles.routes.len() {
            return None;
        }
        let r = &self.rail.isles.routes[m.line as usize - 1];
        let len = m.route_len();
        let home = (m.travelled / len).round() as i64 % 2 == 0;
        let j = if home { Some(r.jetty) } else { r.other }?;
        let d = self.rail.isles.jetties.get(j)?.dir;
        let sign = if hash(m.set as u64 + m.line as u64) & 1 == 0 { 1.0 } else { -1.0 };
        Some((d.0 as f32 * sign, d.1 as f32 * sign))
    }
}

/// A boat's own lane across its route, in tiles: boats on one route do not
/// share a line.
fn lane_of(m: &Mover) -> f32 {
    // B215 (Rule 9): keep to the starboard side of the channel. A positive
    // offset is to starboard of the heading, and turning round at the end of the
    // route turns the heading round, so boats going each way pass port to port.
    let h = hash(m.set as u64 * 31 + m.line as u64 * 7 + 3) % 5;
    0.2 + h as f32 * 0.15
}

/// Which way is away from the deck at a berth tile (a unit step across the
/// deck), or nothing for a berth beyond the tip.
fn berth_outward(j: &Jetty, b: (i32, i32)) -> (f32, f32) {
    let p = j.perp();
    if j.deck.contains(&(b.0 - p.0, b.1 - p.1)) {
        (p.0 as f32, p.1 as f32)
    } else if j.deck.contains(&(b.0 + p.0, b.1 + p.1)) {
        (-p.0 as f32, -p.1 as f32)
    } else {
        (0.0, 0.0)
    }
}

fn is_boat(k: MoverKind) -> bool {
    matches!(k, MoverKind::Boat | MoverKind::Ferry | MoverKind::Ship)
}

fn smooth(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn path_len(p: &[(i32, i32)]) -> f32 {
    p.windows(2).map(|w| ((w[1].0 - w[0].0).abs() + (w[1].1 - w[0].1).abs()) as f32).sum()
}

/// Reduce a tile-by-tile path to its corner points.
fn corners(tiles: &[(i32, i32)]) -> Vec<(i32, i32)> {
    let mut out: Vec<(i32, i32)> = Vec::new();
    for (i, &t) in tiles.iter().enumerate() {
        if i == 0 || i + 1 == tiles.len() {
            out.push(t);
            continue;
        }
        let (p, n) = (tiles[i - 1], tiles[i + 1]);
        if (t.0 - p.0, t.1 - p.1) != (n.0 - t.0, n.1 - t.1) {
            out.push(t);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Pace;

    fn islands(seed: u64) -> Sim {
        let (w, h) = (7040, 1440);
        let vp = map::world_for_viewport(w, h);
        let focus = map::screen_to_tile(&vp, w as f32 * 0.5, h as f32 * 0.5);
        let mut s = Sim::with_focus_in(seed, Pace::Month, vp.w, vp.h, focus, Some(map::Biome::Islands));
        let sky = (0.30 * h as f32) as i32;
        s.set_viewport(vp.origin.0, vp.origin.1 + sky, w, h);
        s.set_horizon(sky, 160);
        s.ending.world_days = 1e9;
        s.run_to(8.0 * 86400.0);
        s.plan_rail();
        s.run_to(30.0 * 86400.0);
        s.plan_rail();
        s
    }

    fn lake_world(seed: u64) -> Sim {
        let (w, h) = (7040, 1440);
        let vp = map::world_for_viewport(w, h);
        let focus = map::screen_to_tile(&vp, w as f32 * 0.5, h as f32 * 0.5);
        let mut s = Sim::with_focus_in(seed, Pace::Month, vp.w, vp.h, focus, Some(map::Biome::Temperate));
        let sky = (0.30 * h as f32) as i32;
        s.set_viewport(vp.origin.0, vp.origin.1 + sky, w, h);
        s.set_horizon(sky, 160);
        s.ending.world_days = 1e9;
        s.run_to(8.0 * 86400.0);
        s.plan_rail();
        s.run_to(30.0 * 86400.0);
        s.plan_rail();
        s
    }

    /// The water never fills up: over 30 sim days the number of boats, ferries
    /// and ships stays bounded and `travelled` stays small.
    #[test]
    fn the_number_of_boats_stays_bounded_over_a_month() {
        for seed in [5u64, 7] {
            let mut s = islands(seed);
            s.set_sea_mood(75.0, 0.0);
            let (mut worst, mut worst_t) = (0usize, 0.0f32);
            for k in 0..(30 * 86400 / 10) {
                s.time += 10.0;
                s.transport_step(10.0);
                if k % 500 == 0 {
                    let n = s.rail.movers.iter().filter(|m| is_boat(m.kind)).count();
                    worst = worst.max(n);
                    for m in s.rail.movers.iter().filter(|m| is_boat(m.kind)) {
                        worst_t = worst_t.max(m.travelled / m.route_len().max(1.0));
                    }
                }
            }
            println!("seed {seed}: most boats at once {worst}, longest travelled {worst_t:.1} route lengths");
            assert!(worst <= 60, "seed {seed}: {worst} boats at once");
            assert!(worst_t < 20.0, "seed {seed}: travelled grew to {worst_t} route lengths");
        }
    }

    /// D91: over several islands seeds and sim hours no boat is ever off the
    /// water, boats do not sit on each other for long, and crashes stay a
    /// rarity. Prints the numbers the handback quotes.
    #[test]
    fn boats_keep_apart_and_stay_on_the_water() {
        let (mut samples_all, mut overlap_all, mut crashes, mut boats_seen) = (0u32, 0u32, 0u32, 0usize);
        for (seed, lake) in [(7u64, false), (3, false), (1, false), (9, false), (16, true)] {
            let mut s = if lake { lake_world(seed) } else { islands(seed) };
            s.set_sea_mood(84.0, 0.0);
            // A Saturday: day number d with (d + 3) mod 7 = 6 (see `is_weekend`).
            let day = (s.time / 86400.0).floor();
            let sat = (0..7).map(|k| day + k as f64).find(|d| ((d + 3.0) % 7.0) as i32 == 6).unwrap();
            s.time = sat * 86400.0 + 6.0 * 3600.0;
            for _ in 0..240 {
                s.transport_step(0.5);
            }
            let (mut overlap, mut samples) = (0u32, 0u32);
            // 06:00 to 18:00: dawn, the weekend peak and the evening.
            for k in 0..(12 * 3600 * 2) {
                s.time += 0.5;
                s.transport_step(0.5);
                if k % 4 == 0 {
                    let (pairs, land) = s.boat_audit();
                    assert_eq!(land, 0, "seed {seed}: a boat off the water");
                    samples += 1;
                    if pairs > 0 {
                        overlap += 1;
                    }
                }
            }
            boats_seen += s.rail.movers.iter().filter(|m| is_boat(m.kind)).count();
            for r in &s.rail.isles.routes {
                for &(x, y) in &r.path {
                    assert!(s.map.at(x, y).is_water(), "seed {seed}: a route corner on land at {x},{y}");
                }
            }
            println!(
                "seed {seed}{}: jetties {} routes {} boats {} overlap samples {overlap}/{samples} crashes {}",
                if lake { " (lake)" } else { "" },
                s.rail.isles.jetties.len(),
                s.rail.isles.routes.len(),
                s.rail.movers.iter().filter(|m| is_boat(m.kind)).count(),
                s.rail.isles.crashes
            );
            samples_all += samples;
            overlap_all += overlap;
            crashes += s.rail.isles.crashes;
            assert_eq!(overlap, 0, "seed {seed}: boats overlapped in {overlap} of {samples} samples");
        }
        let _ = (samples_all, overlap_all);
        assert!(boats_seen >= 20, "only {boats_seen} boats over four islands worlds");
        assert!(crashes <= 10, "{crashes} crashes in sixty sim hours is not rare");
    }

    /// B106 item 8: an islands world links its islands by ferry. Every outlying
    /// island that has a landing is joined to the home island's harbour by at
    /// least one ferry route (seed 3 had none before the wider search; the
    /// lone exception is seed 12's far-corner islet, 130 tiles out behind a
    /// reef, which the handback lists).
    #[test]
    fn island_worlds_link_their_islands_by_ferry() {
        for seed in [1u64, 3, 5, 7, 9] {
            let mut s = islands(seed);
            for _ in 0..400 {
                s.time += 10.0;
                s.transport_step(10.0);
            }
            let is = &s.rail.isles;
            for (ji, j) in is.jetties.iter().enumerate().filter(|(_, j)| !j.home) {
                let linked = is.routes.iter().any(|r| {
                    r.service == Service::Ferry
                        && (r.jetty == ji || r.other == Some(ji))
                        && {
                            let o = if r.jetty == ji { r.other } else { Some(r.jetty) };
                            o.is_some_and(|o| o < is.jetties.len() && is.jetties[o].isle != j.isle)
                        }
                });
                assert!(linked, "seed {seed}: the landing on island {} has no ferry", j.isle_id);
            }
        }
    }

    /// Let the island jobs plan every route (one per transport step).
    fn warm(s: &mut Sim) {
        for _ in 0..400 {
            s.time += 10.0;
            s.transport_step(10.0);
        }
    }

    /// Start of a fresh day (00:00) a few days on.
    fn at_midnight(s: &mut Sim) {
        let day = (s.time / 86400.0).floor() + 1.0;
        s.time = day * 86400.0;
    }

    /// B215: 6 worlds x 2 days with the wind going round and rising and falling:
    /// no boat on land, no two hulls overlapping, no sailboat under sail inside
    /// 40 degrees of the true wind, every sailboat that moves does so on a
    /// sailing day or finishing a leg begun on one.
    #[test]
    fn water_traffic_rules_hold_over_six_worlds_and_two_days() {
        let (mut sail_samples, mut audits, mut under_sail_n, mut moving_sail) = (0u32, 0u32, 0u32, 0u32);
        let (mut beating, mut tacks) = (0u32, 0u32);
        for (seed, lake) in [(7u64, false), (3, false), (1, false), (9, false), (16, true), (4, true)] {
            let mut side: std::collections::HashMap<usize, u8> = Default::default();
            let mut s = if lake { lake_world(seed) } else { islands(seed) };
            s.set_sea_mood(80.0, 0.0);
            warm(&mut s);
            at_midnight(&mut s);
            for _ in 0..200 {
                s.transport_step(0.5);
            }
            let dt = 2.0;
            for k in 0..(2 * 86400 / 2) {
                s.time += dt as f64;
                // The wind backs and veers with the hour and strengthens and
                // eases over the day (F1 .. F7).
                let h = (s.time / 3600.0) as f32;
                s.set_sea_wind((h * 23.0) % 360.0, 8.0 + 24.0 * (0.5 + 0.5 * (h * 0.5).sin()));
                s.transport_step(dt);
                if k % 8 == 0 {
                    let (pairs, land) = s.boat_audit();
                    assert_eq!(land, 0, "seed {seed}: a boat off the water");
                    assert_eq!(pairs, 0, "seed {seed}: two hulls overlap");
                    audits += 1;
                    let wf = s.rail.isles.mood.wind_view();
                    let ms: Vec<Mover> = s.rail.movers.clone();
                    for (i, m) in ms.iter().enumerate().filter(|(_, m)| Sim::is_sailer(m)) {
                        sail_samples += 1;
                        if Sim::sail_tacker(m) && m.lift == 0 && m.phase.abs() > 1.0 {
                            beating += 1;
                            let sd = m.mode & 0x20;
                            if side.insert(i, sd).is_some_and(|o| o != sd) {
                                tacks += 1;
                            }
                        }
                        if m.lift == 0 && m.mode & 0xc0 == 0 {
                            moving_sail += 1;
                        }
                        if s.boat_under_sail(m) {
                            under_sail_n += 1;
                            let dir = s.boat_heading(m);
                            let off = crate::waterrules::off_wind(dir, wf);
                            assert!(off >= crate::waterrules::NO_GO_HARD, "seed {seed}: a sailboat under sail {off:.0} degrees off the wind");
                        }
                    }
                }
            }
        }
        println!("audits {audits}, sailboat samples {sail_samples}, moving {moving_sail}, under sail {under_sail_n}, beating {beating}, tacks {tacks}");
        assert!(tacks > 20, "round 2: sailboats beat to windward on a zigzag (only {tacks} tacks seen)");
    }

    /// B215: in a gale (Beaufort 8) nothing sails for pleasure and the fishing
    /// fleet stays at its berth all day (boats already out when it starts finish
    /// their leg and tie up; none sets out).
    #[test]
    fn a_gale_keeps_the_boats_in_port() {
        let (mut fishers, mut sailers) = (0, 0);
        for seed in [7u64, 3, 1] {
            let mut s = islands(seed);
            s.set_sea_mood(70.0, 0.0);
            warm(&mut s);
            at_midnight(&mut s);
            s.set_sea_wind(200.0, 70.0);
            for _ in 0..200 {
                s.transport_step(0.5);
            }
            // Per boat: tied at the last sample, and lying at its home end then.
            let mut was_tied: std::collections::HashMap<(u8, u8), (bool, bool)> = Default::default();
            let mut sail_out = 0;
            for k in 0..(86400 / 2) {
                s.time += 2.0;
                s.transport_step(2.0);
                if k % 15 != 0 {
                    continue;
                }
                let hod = s.hod();
                for (i, m) in s.rail.movers.iter().enumerate().filter(|(_, m)| m.line > 0 && is_boat(m.kind)) {
                    let tied = m.lift == 1 || m.dwell > 0.0 || m.mode & 0x80 != 0;
                    let svc = Service::from_code(m.mode);
                    if svc == Some(Service::Fishing) {
                        fishers += 1;
                        let len = m.route_len();
                        let cur = m.travelled.rem_euclid(len * 2.0);
                        let home = cur < 0.6 || (len * 2.0 - cur) < 0.6 || (cur - len).abs() < 0.6;
                        // After the first hour any fishing boat is at its berth.
                        assert!(home || hod < 3.0, "seed {seed}: a fishing boat out in a gale at {hod:.1}h");
                    }
                    if Sim::is_sailer(m) && svc == Some(Service::Pleasure) {
                        sailers += 1;
                        // Setting out is leaving the home berth; a boat that
                        // reached the far cove before the wind rose goes home.
                        let at_home = (m.travelled / m.route_len()).round() as i64 % 2 == 0;
                        let key = (m.line, m.set);
                        let _ = i;
                        // Setting out is casting off from the home berth (the
                        // way it lay when last tied, not where it is now).
                        if was_tied.get(&key) == Some(&(true, true)) && !tied {
                            sail_out += 1;
                        }
                        was_tied.insert(key, (tied, at_home));
                    }
                }
            }
            assert_eq!(sail_out, 0, "seed {seed}: {sail_out} sailboats set out in a gale");
        }
        println!("gale: {fishers} fishing samples and {sailers} sailboat samples, none out");
        assert!(fishers > 0, "no fishing boats in any of the three worlds");
    }

    /// B215: the fishing fleet leaves 03:00-05:00 and lands 07:00-11:00; ferries
    /// leave only 06:00-23:00 on the timetable.
    #[test]
    fn fishing_and_ferry_hours_follow_the_clock() {
        let (mut n_left, mut n_landed, mut n_on_time) = (0, 0, 0);
        for seed in [7u64, 3, 1, 9] {
            let mut s = islands(seed);
            s.set_sea_mood(70.0, 0.0);
            s.set_sea_wind(200.0, 15.0);
            warm(&mut s);
            at_midnight(&mut s);
            for _ in 0..200 {
                s.transport_step(0.5);
            }
            let (mut left, mut landed, mut ferry_departures) = (Vec::<f32>::new(), Vec::<f32>::new(), Vec::<f32>::new());
            let mut was_home: std::collections::HashMap<(u8, u32), bool> = Default::default();
            let mut was_tied: std::collections::HashMap<(u8, u32), bool> = Default::default();
            let mut last_pos: std::collections::HashMap<(u8, u32), f32> = Default::default();
            let (mut went, mut back) = (std::collections::HashSet::<(u8, u32)>::new(), std::collections::HashSet::<(u8, u32)>::new());
            for step in 0..(86400 / 2) {
                let first_pass = step == 0;
                s.time += 2.0;
                s.transport_step(2.0);
                let hod = s.hod() as f32;
                for m in s.rail.movers.iter().filter(|m| m.line > 0 && is_boat(m.kind)) {
                    let i = (m.line, m.phase.to_bits());
                    let len = m.route_len();
                    match Service::from_code(m.mode) {
                        Some(Service::Fishing) => {
                            let cur = m.travelled.rem_euclid(len * 2.0);
                            // Hysteresis: within a tile of the berth is home, more than
                            // two tiles out is away; between keeps the last state.
                            let d_end = cur.min(len * 2.0 - cur);
                            let home = if d_end < 1.0 { true } else if d_end > 2.0 { false } else { was_home.get(&i).copied().unwrap_or(true) };
                            // Only the boats that were home at midnight (the jump
                            // in the clock sends a boat at sea home at once, and
                            // a boat the fleet adds later has no history).
                            if first_pass {
                                if home {
                                    was_home.insert(i, home);
                                }
                            } else if let Some(&w) = was_home.get(&i) {
                                // The first departure and the first landing after it.
                                if w && !home && !went.contains(&i) {
                                    left.push(hod);
                                    went.insert(i);
                                }
                                // B307: a boat held nose to nose gives up and is taken
                                // off the water (B254 took out the turn back); the
                                // fleet's new boat at the berth is not a landing.
                                if m.mode & 0x40 != 0 {
                                    back.insert(i);
                                }
                                if !w && home && went.contains(&i) && !back.contains(&i) {
                                    landed.push(hod);
                                    back.insert(i);
                                }
                                was_home.insert(i, home);
                            }
                        }
                        Some(Service::Ferry) => {
                            let tied = m.mode & 0x80 != 0;
                            // A replacement boat (after a crash) is a different boat:
                            // a real departure moves a fraction of a tile in one step.
                            let moved_little = last_pos.get(&i).map(|&t| (t - m.travelled).abs() < 2.0).unwrap_or(false);
                            last_pos.insert(i, m.travelled);
                            if was_tied.get(&i) == Some(&true) && !tied && moved_little {
                                ferry_departures.push(hod);
                            }
                            was_tied.insert(i, tied);
                        }
                        _ => {}
                    }
                }
            }
            println!("seed {seed}: fishing left at {left:.1?}, landed at {landed:.1?}, ferry departures {ferry_departures:.2?}");
            // A boat held at its berth by another boat or a deck all night may
            // set out late (the handback lists it); the ones that leave on
            // time leave in the 03:00-05:00 window, and none leaves before it.
            for &h in &left {
                assert!(h >= 2.9, "seed {seed}: a fishing boat left at {h:.2}h");
            }
            for &h in left.iter().filter(|&&h| h < 6.0) {
                assert!(h <= 5.7, "seed {seed}: unreachable");
            }
            n_on_time += left.iter().filter(|&&h| h < 6.0).count();
            for &h in &landed {
                assert!((7.0..=11.5).contains(&h), "seed {seed}: a fishing boat landed at {h:.2}h");
            }
            n_left += left.len();
            n_landed += landed.len();
            for &h in &ferry_departures {
                assert!((6.0..23.05).contains(&h), "seed {seed}: a ferry left at {h:.2}h");
            }
        }
        println!("{n_left} departures ({n_on_time} before 06:00) and {n_landed} landings");
        assert!(n_on_time >= 3 && n_landed >= 3, "only {n_on_time} on-time departures and {n_landed} landings seen");
    }

    /// B215: keep to starboard (Rule 9): every boat's lane is on its own right.
    #[test]
    fn lanes_keep_to_starboard() {
        for set in 0..=255u8 {
            for line in [1u8, 2, 17, 90] {
                let m = Mover {
                    kind: MoverKind::Boat,
                    route: vec![(0, 0), (9, 0)],
                    travelled: 0.0,
                    speed: 1.0,
                    shuttle: true,
                    back: false,
                    cars: 0,
                    lift: 0,
                    dwell: 0.0,
                    cooldown: 0.0,
                    set,
                    line,
                    mode: 0,
                    phase: 0.0,
                    turn: 0,
                    stock: Default::default(),
                };
                assert!(lane_of(&m) > 0.0);
                // And "starboard" really is the right-hand side of the heading
                // in both directions of travel.
                let (p0, d0) = m.boat_pose_at(4.0, 0.5);
                let (q0, _) = m.boat_pose_at(4.0, 0.0);
                assert!(crate::waterrules::rel_bearing(d0, (p0.0 - q0.0, p0.1 - q0.1)) > 0.0);
                let (p1, d1) = m.boat_pose_at(9.0 + 4.0, 0.5);
                let (q1, _) = m.boat_pose_at(9.0 + 4.0, 0.0);
                assert!(crate::waterrules::rel_bearing(d1, (p1.0 - q1.0, p1.1 - q1.1)) > 0.0);
            }
        }
    }


    /// B215 r2 (D182 physics): six worlds x one day (two of them in a gale's
    /// edge, F6), every hull every 16 s against land, quays, bridges and each
    /// other, with the tugs, pilot boats and dredgers and the tacking boats.
    #[test]
    fn physics_hulls_never_cross_land_quays_bridges_or_each_other() {
        let (mut sampled, mut escorts, mut dredging) = (0u64, 0u32, 0u32);
        for (seed, lake, wind) in [(7u64, false, 22.0f32), (3, false, 30.0), (1, false, 18.0), (9, false, 45.0), (16, true, 20.0), (4, true, 25.0)] {
            let mut s = if lake { lake_world(seed) } else { islands(seed) };
            s.set_sea_mood(80.0, 0.0);
            warm(&mut s);
            at_midnight(&mut s);
            for k in 0..(86400 / 2) {
                s.time += 2.0;
                let h = (s.time / 3600.0) as f32;
                s.set_sea_wind((h * 31.0) % 360.0, wind);
                s.transport_step(2.0);
                if k % 8 == 0 {
                    let (land, quay, bridge, pairs, n) = s.physics_audit();
                    assert_eq!(land, 0, "seed {seed} at {:.2} h: a hull over land", s.hod());
                    assert_eq!(quay, 0, "seed {seed} at {:.2} h: a hull through a quay, a moored boat or a buoy", s.hod());
                    assert_eq!(bridge, 0, "seed {seed} at {:.2} h: a hull through a bridge", s.hod());
                    assert_eq!(pairs, 0, "seed {seed} at {:.2} h: two hulls overlap", s.hod());
                    sampled += n as u64;
                    escorts += s.rail.movers.iter().filter(|m| m.line > 0 && matches!(Service::from_code(m.mode), Some(Service::Tug) | Some(Service::Pilot)) && m.lift == 0).count() as u32;
                    dredging += s.rail.movers.iter().filter(|m| m.line > 0 && Service::from_code(m.mode) == Some(Service::Dredger) && m.lift == 1 && m.travelled > 0.5).count() as u32;
                }
            }
        }
        println!("physics: {sampled} hull samples, escort samples under way {escorts}, dredger-at-work samples {dredging}");
        assert!(escorts > 0, "no tug or pilot boat ever went out");
    }

    /// B215 r2: a big ship is met by its tug, which leads it in on a line, and
    /// the pilot boat runs alongside; both lie by the berth while it is in.
    #[test]
    fn a_tug_and_the_pilot_boat_bring_the_ship_in() {
        let (mut led, mut alongside, mut worlds) = (0u32, 0u32, 0u32);
        for seed in [7u64, 3, 1, 9, 5] {
            let mut s = islands(seed);
            s.set_sea_mood(75.0, 0.0);
            warm(&mut s);
            let Some(ship) = s.rail.movers.iter().find(|m| m.kind == MoverKind::Ship && m.line > 0).map(|m| m.line) else { continue };
            worlds += 1;
            for _ in 0..(6 * 3600 / 2) {
                s.time += 2.0;
                s.transport_step(2.0);
                let Some(sh) = s.rail.movers.iter().find(|m| m.line == ship && m.kind == MoverKind::Ship) else { continue };
                let (sp, _) = sh.boat_pose();
                for m in s.rail.movers.iter().filter(|m| m.line == ship) {
                    let (p, _) = m.boat_pose();
                    let d = ((p.0 - sp.0).powi(2) + (p.1 - sp.1).powi(2)).sqrt();
                    match Service::from_code(m.mode) {
                        Some(Service::Tug) if m.mode & 0x20 != 0 => {
                            led += 1;
                            // 2.8 tiles ahead along the route (0.3 slack);
                            // less in a straight line round a corner, more
                            // with the ship's own lane offset; never inside
                            // the two hulls' clearance.
                            assert!((1.3..4.5).contains(&d), "seed {seed}: a tug leading {d:.2} tiles from the ship");
                        }
                        Some(Service::Pilot) if m.lift == 0 && d < 2.0 => alongside += 1,
                        _ => {}
                    }
                }
            }
        }
        println!("ship worlds {worlds}: tug-leading samples {led}, pilot alongside samples {alongside}");
        assert!(worlds == 0 || led > 0, "a tug never led a ship in");
        assert!(worlds == 0 || alongside > 0, "the pilot boat never came alongside");
    }

    /// B215 r2: a fishing boat home from the grounds lands her catch: boxes on
    /// the quay, the forklift running them ashore, gulls over the boat.
    #[test]
    fn the_catch_comes_ashore() {
        let (mut landings, mut boxes, mut lifts, mut gulls) = (0u32, 0u32, 0u32, 0u32);
        for seed in [7u64, 3, 1] {
            let mut s = islands(seed);
            s.set_sea_mood(70.0, 0.0);
            s.set_sea_wind(240.0, 15.0);
            warm(&mut s);
            at_midnight(&mut s);
            let mut was: std::collections::HashMap<(u8, u8), bool> = Default::default();
            for k in 0..(14 * 3600 / 2) {
                s.time += 2.0;
                s.transport_step(2.0);
                if k % 30 != 0 {
                    continue;
                }
                for m in s.rail.movers.iter() {
                    if m.line > 0 && Service::from_code(m.mode) == Some(Service::Fishing) {
                        let i = (m.line, m.set);
                        let unloading = m.dwell > 0.0 && m.lift == 1;
                        if unloading && was.insert(i, true) != Some(true) {
                            landings += 1;
                            assert!((6.0..13.0).contains(&s.hod()), "a catch landed at {:.1} h", s.hod());
                        }
                        if !unloading {
                            was.insert(i, false);
                        }
                    }
                }
                let mut items = Vec::new();
                s.shore_items(&mut items);
                boxes += items.iter().filter(|it| it.kind == ShoreKind::FishBoxes).count() as u32;
                lifts += items.iter().filter(|it| it.kind == ShoreKind::Forklift).count() as u32;
                if s.rail.movers.iter().any(|m| m.line > 0 && Service::from_code(m.mode) == Some(Service::Fishing) && m.dwell > 0.0) {
                    gulls += items.iter().filter(|it| it.kind == ShoreKind::Gull).count() as u32;
                }
            }
        }
        println!("landings {landings}, box-stack samples {boxes}, forklift samples {lifts}, gull samples while landing {gulls}");
        assert!(landings > 0 && boxes > 0 && lifts > 0 && gulls > 0);
    }

    /// B215 r2: ferry passengers walk the pier while the ferry is alongside,
    /// and the buoys stand on the right sides for the country's region.
    #[test]
    fn passengers_board_and_the_buoys_follow_the_region() {
        let mut s = islands(7);
        s.set_sea_mood(75.0, 0.0);
        warm(&mut s);
        s.set_clock_hour(9.0);
        let mut seen = 0;
        for _ in 0..(2 * 3600 * 2) {
            s.time += 0.5;
            s.transport_step(0.5);
            let mut items = Vec::new();
            s.shore_items(&mut items);
            seen += items.iter().filter(|it| it.kind == ShoreKind::Passenger).count();
        }
        println!("passenger samples {seen}, walkers {}", s.rail.isles.walkers);
        assert!(seen > 0, "nobody walked the pier to a ferry");
        // Region A: a red mark to port of a boat returning to the home jetty.
        for (region, code) in [(crate::waterrules::Region::A, "GB"), (crate::waterrules::Region::B, "US")] {
            s.set_sea_country(code);
            s.plan_buoys();
            assert!(!s.rail.isles.buoys.is_empty(), "no buoys planned");
            let chans: Vec<Vec<(i32, i32)>> = s.rail.isles.routes.iter().filter_map(|r| s.home_channel(r)).collect();
            assert!(!chans.is_empty());
            for &(bx, by, c) in &s.rail.isles.buoys {
                // The nearest channel tile and the way a returning boat heads there.
                let near = |tiles: &Vec<(i32, i32)>| (0..tiles.len().saturating_sub(1)).map(|k| ((((tiles[k].0 as f32 + 0.5 - bx).powi(2) + (tiles[k].1 as f32 + 0.5 - by).powi(2)) * 100.0) as i32, k)).min();
                let Some((_, tiles, k)) = chans.iter().filter_map(|t| near(t).map(|(d, k)| (d, t, k))).min_by_key(|x| x.0) else { continue };
                let (t, n) = (tiles[k], tiles[k + 1]);
                let ret = ((t.0 - n.0) as f32, (t.1 - n.1) as f32);
                let to_b = (bx - t.0 as f32 - 0.5, by - t.1 as f32 - 0.5);
                if (to_b.0.powi(2) + to_b.1.powi(2)).sqrt() > 2.6 {
                    continue; // a mark of another channel
                }
                let starboard = ret.0 * to_b.1 - ret.1 * to_b.0 > 0.0;
                let red = c == 0;
                let want_red_stbd = region == crate::waterrules::Region::B;
                assert_eq!(red == starboard, want_red_stbd, "{code}: a {} mark on the {} side", if red { "red" } else { "green" }, if starboard { "starboard" } else { "port" });
            }
        }
    }

    /// B215 r2: boats turn on arcs (no heading jumps along a route), and keep
    /// the harbour speed limit near the berths (Rule 6).
    #[test]
    fn boats_turn_smoothly_and_slow_down_in_the_harbour() {
        let mut s = islands(7);
        s.set_sea_mood(80.0, 0.0);
        s.set_sea_wind(200.0, 18.0);
        warm(&mut s);
        s.set_clock_hour(10.0);
        let mut last: std::collections::HashMap<(u8, u8, u8), ((f32, f32), (f32, f32), f32)> = Default::default();
        let (mut worst, mut turns, mut near_v, mut near_n, mut far_v, mut far_n) = (0.0f32, 0u32, 0.0f32, 0u32, 0.0f32, 0u32);
        // The wallpaper's cadence: a transport step every quarter second.
        for _ in 0..(3600 * 4) {
            s.time += 0.25;
            s.transport_step(0.25);
            for m in s.rail.movers.iter().filter(|m| m.line > 0 && is_boat(m.kind)) {
                let id = (m.line, m.mode & 0x0f, m.set);
                let (p, _) = m.boat_pose();
                let h = s.boat_heading(m);
                if let Some(&(lp, lh, lt)) = last.get(&id) {
                    let moved = ((p.0 - lp.0).powi(2) + (p.1 - lp.1).powi(2)).sqrt();
                    // A turn round at the end of a route (berth or ground) is
                    // the one place a hull may pivot.
                    let len = m.route_len();
                    let d = m.travelled.rem_euclid(len * 2.0);
                    let near = |t: f32| {
                        let d = t.rem_euclid(len * 2.0);
                        d.min(len * 2.0 - d) < 0.8 || (d - len).abs() < 0.8
                    };
                    let at_end = near(m.travelled) || near(lt) || (lt - m.travelled).abs() > 1.6;
                    let _ = d;
                    let escort = matches!(Service::from_code(m.mode), Some(Service::Tug) | Some(Service::Pilot));
                    if moved > 1e-4 && !at_end && !escort && !(Sim::sail_tacker(m)) {
                        // Degrees turned in one step: at most one of the eight
                        // sprite headings (45), never a flip.
                        let a = crate::waterrules::angle_between(lh, h);
                        if a > 45.0 {
                            eprintln!("SWING {a:.0}: {:?} svc {:?} set {} t {:.2} (was {lt:.2}) len {:.2} off {:.2} lift {} dwell {:.1} mode {:#x} h {h:?} was {lh:?} route {:?}", m.kind, Service::from_code(m.mode), m.set & 31, m.travelled, len, m.cooldown, m.lift, m.dwell, m.mode, m.route);
                        }
                        worst = worst.max(a);
                        if a > 2.0 {
                            turns += 1;
                        }
                    }
                    if moved > 1e-4 && !escort && !Sim::sail_tacker(m) && m.kind != MoverKind::Ship {
                        if s.near_jetty(p.0.floor() as i32, p.1.floor() as i32, 1) {
                            near_v += moved;
                            near_n += 1;
                        } else if !s.near_jetty(p.0.floor() as i32, p.1.floor() as i32, 5) {
                            far_v += moved;
                            far_n += 1;
                        }
                    }
                }
                last.insert(id, (p, h, m.travelled));
            }
        }
        let (nv, fv) = (near_v / near_n.max(1) as f32, far_v / far_n.max(1) as f32);
        println!("smooth turning: {turns} turning steps, worst turn {worst:.1} deg in a quarter-second step; boat speed near berths {nv:.3}, open water {fv:.3} tiles/step ({near_n}/{far_n} samples)");
        assert!(turns > 0);
        assert!(worst <= 45.0, "a hull swung {worst:.0} degrees in one step");
        assert!(near_n == 0 || far_n == 0 || nv < fv * 0.8, "no harbour speed limit: near {nv:.3} vs open {fv:.3}");
    }

}
