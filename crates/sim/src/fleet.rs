//! B188 (D173): a railway that grows with the city, in the manner of a
//! transport sim. Everything named here is invented for this game.
//!
//! * **The roster** ([`ROSTER`]): every engine, coach, multiple unit and wagon
//!   the city's operator can buy. Each model has an introduction day (and the
//!   era or the wires it needs), a peak (its teething troubles are over), a day
//!   it stops being built, a service life, and its numbers: speed, capacity,
//!   power and reliability. Later models are faster, bigger and more reliable.
//! * **The fleet** ([`Fleet`]): the trains the operator owns. Each has a build
//!   date and wears with age; a worn train is drawn faded and rusty, smokes, and
//!   breaks down more often. Once an hour the depot looks at the fleet and
//!   replaces the train most overdue with the newest suitable model, at most one
//!   every [`REPLACE_GAP_DAYS`], so the fleet modernises over years and is mixed
//!   while it changes.
//! * **The feed**: the first of each model to enter service, and the last of a
//!   model to be withdrawn, are told in the chronicle.
//!
//! The fleet is state (saved, v23). Everything the renderer needs about one run
//! of a train rides in its mover as a [`Stock`].

use crate::{Era, Sim};

/// Sim seconds in a day.
pub const DAY: f64 = 86_400.0;
/// The depot replaces at most one train in this many days (the operator's
/// budget), so a fleet changes over gradually and runs mixed in between.
pub const REPLACE_GAP_DAYS: f64 = 1.5;
/// A train is due for replacement at this share of its service life when a
/// newer model has superseded it (modernisation), and at its full life anyway.
pub const MODERNISE_AT: f64 = 0.55;
/// "No such unit" in a [`Stock`] slot.
pub const NONE: u8 = 255;
/// The tender behind a steam engine (not a roster model of its own: it comes
/// with the engine).
pub const TENDER: u8 = 254;

/// What a model is for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Role {
    /// An engine that hauls passenger coaches.
    PaxEngine,
    /// An engine that hauls freight.
    FreightEngine,
    /// An engine for either.
    MixedEngine,
    /// A passenger coach (hauled).
    Coach,
    /// A multiple unit: a self-propelled passenger set (cab at both ends).
    Unit,
    /// A wagon for one cargo.
    Wagon(Cargo),
}

/// What a freight wagon carries.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cargo {
    /// Boxed goods (vans).
    Goods,
    Mail,
    /// Coal and ore (open wagons and hoppers).
    Coal,
    Grain,
    /// Oil and chemicals (tanks).
    Oil,
    Timber,
    Containers,
    /// Meat, milk and fruit (insulated vans).
    Chilled,
}

impl Cargo {
    pub const ALL: [Cargo; 8] = [
        Cargo::Goods,
        Cargo::Mail,
        Cargo::Coal,
        Cargo::Grain,
        Cargo::Oil,
        Cargo::Timber,
        Cargo::Containers,
        Cargo::Chilled,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Cargo::Goods => "goods",
            Cargo::Mail => "mail",
            Cargo::Coal => "coal",
            Cargo::Grain => "grain",
            Cargo::Oil => "oil",
            Cargo::Timber => "timber",
            Cargo::Containers => "containers",
            Cargo::Chilled => "chilled food",
        }
    }
}

/// How an engine is powered.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Power {
    /// Coaches and wagons: hauled.
    None,
    Steam,
    Diesel,
    Electric,
}

/// Which drawing a model uses (the renderer's model families). `gen` in the
/// spec picks the variant inside the family.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Art {
    Steam,
    WoodCoach,
    WoodVan,
    WoodOpen,
    Diesel,
    Coach,
    BoxVan,
    Tank,
    Flat,
    Hopper,
    Emu,
    Electric,
}

/// One model on the roster.
#[derive(Clone, Copy, Debug)]
pub struct Spec {
    /// Its class name, short and in-world.
    pub name: &'static str,
    /// Who builds it (invented).
    pub maker: &'static str,
    /// What the feed calls the first one ("electric commuter set").
    pub what: &'static str,
    pub role: Role,
    pub power: Power,
    pub art: Art,
    /// The variant within the art family (0..3; 0 is the family's first
    /// drawing, `render::trains` documents the rest).
    pub variant: u8,
    /// The palette family it is painted in: 0 early, 1 mid-century, 2 modern.
    pub palette: u8,
    /// The first day (city age) it can be bought.
    pub intro: f64,
    /// The era the city must have reached.
    pub era: Era,
    /// Needs overhead wires.
    pub wires: bool,
    /// Days after its introduction when its reliability peaks.
    pub peak: f64,
    /// The day it stops being built (it keeps running until it is replaced).
    pub until: f64,
    /// Service life in days.
    pub life: f64,
    /// Top speed on this line, tiles per second (engines and units).
    pub speed: f32,
    /// Seats per car (coaches, units) or tonnes per wagon.
    pub capacity: u16,
    /// Kilowatts (engines and units).
    pub kw: u16,
    /// Reliability at its peak, 0..1 (the share of runs without a failure).
    pub reliability: f32,
}

const INF: f64 = f64::INFINITY;

macro_rules! spec {
    ($name:expr, $maker:expr, $what:expr, $role:expr, $power:expr, $art:expr, $variant:expr, $pal:expr,
     intro $intro:expr, $era:expr, wires $wires:expr, peak $peak:expr, until $until:expr, life $life:expr,
     speed $speed:expr, cap $cap:expr, kw $kw:expr, rel $rel:expr) => {
        Spec {
            name: $name,
            maker: $maker,
            what: $what,
            role: $role,
            power: $power,
            art: $art,
            variant: $variant,
            palette: $pal,
            intro: $intro,
            era: $era,
            wires: $wires,
            peak: $peak,
            until: $until,
            life: $life,
            speed: $speed,
            capacity: $cap,
            kw: $kw,
            reliability: $rel,
        }
    };
}

use Art as A;
use Cargo as C;
use Power as P;
use Role as R;

/// The roster, oldest first. Index = the model's id in a [`Stock`].
pub const ROSTER: [Spec; 30] = [
    // ---- Steam ----
    spec!("Pioneer", "Hollin & Dray", "steam engine", R::MixedEngine, P::Steam, A::Steam, 1, 0,
        intro 0.0, Era::Settlement, wires false, peak 3.0, until 14.0, life 18.0,
        speed 2.7, cap 0, kw 300, rel 0.90),
    spec!("Wayfarer", "Corrie Ironworks", "mixed-traffic steam engine", R::MixedEngine, P::Steam, A::Steam, 0, 0,
        intro 9.0, Era::Village, wires false, peak 4.0, until 40.0, life 26.0,
        speed 3.2, cap 0, kw 650, rel 0.92),
    spec!("Comet", "Corrie Ironworks", "express steam engine", R::PaxEngine, P::Steam, A::Steam, 2, 0,
        intro 22.0, Era::Town, wires false, peak 4.0, until 55.0, life 28.0,
        speed 3.8, cap 0, kw 1100, rel 0.93),
    spec!("Drover", "Hollin & Dray", "heavy goods steam engine", R::FreightEngine, P::Steam, A::Steam, 3, 0,
        intro 15.0, Era::Village, wires false, peak 4.0, until 55.0, life 30.0,
        speed 2.7, cap 0, kw 900, rel 0.92),
    // ---- Diesel ----
    spec!("Ranger", "Ostler Motive", "diesel engine", R::MixedEngine, P::Diesel, A::Diesel, 1, 1,
        intro 18.0, Era::City, wires false, peak 5.0, until 60.0, life 34.0,
        speed 3.5, cap 0, kw 1200, rel 0.94),
    spec!("Meridian", "Ostler Motive", "twin-cab passenger diesel", R::PaxEngine, P::Diesel, A::Diesel, 0, 1,
        intro 32.0, Era::City, wires false, peak 5.0, until 110.0, life 40.0,
        speed 3.9, cap 0, kw 2000, rel 0.95),
    spec!("Bulwark", "Ostler Motive", "heavy freight diesel", R::FreightEngine, P::Diesel, A::Diesel, 3, 1,
        intro 38.0, Era::City, wires false, peak 5.0, until 120.0, life 44.0,
        speed 3.0, cap 0, kw 2400, rel 0.95),
    spec!("Kestrel", "Vantorr Rail", "modern diesel", R::MixedEngine, P::Diesel, A::Diesel, 2, 2,
        intro 95.0, Era::City, wires false, peak 6.0, until INF, life 48.0,
        speed 4.2, cap 0, kw 2800, rel 0.97),
    // ---- Electric ----
    spec!("Volta", "Lunebridge Electric", "electric engine", R::MixedEngine, P::Electric, A::Electric, 0, 1,
        intro 20.0, Era::City, wires true, peak 5.0, until 115.0, life 46.0,
        speed 4.1, cap 0, kw 3200, rel 0.96),
    spec!("Arclight", "Lunebridge Electric", "high-speed electric engine", R::MixedEngine, P::Electric, A::Electric, 1, 2,
        intro 105.0, Era::City, wires true, peak 6.0, until INF, life 52.0,
        speed 4.7, cap 0, kw 5600, rel 0.98),
    // ---- Multiple units ----
    spec!("Citylink", "Quill Transit", "electric commuter set", R::Unit, P::Electric, A::Emu, 0, 1,
        intro 20.0, Era::City, wires true, peak 5.0, until 90.0, life 38.0,
        speed 4.2, cap 80, kw 1400, rel 0.95),
    spec!("Swift", "Quill Transit", "sliding-door commuter set", R::Unit, P::Electric, A::Emu, 1, 2,
        intro 80.0, Era::City, wires true, peak 6.0, until 160.0, life 44.0,
        speed 4.6, cap 96, kw 2000, rel 0.97),
    spec!("Skyline", "Quill Transit", "double-deck commuter set", R::Unit, P::Electric, A::Emu, 2, 2,
        intro 140.0, Era::Metropolis, wires true, peak 6.0, until INF, life 50.0,
        speed 4.8, cap 150, kw 2600, rel 0.98),
    // ---- Coaches ----
    spec!("Four-wheeler", "Pellam Carriage", "compartment coach", R::Coach, P::None, A::WoodCoach, 1, 0,
        intro 0.0, Era::Settlement, wires false, peak 2.0, until 16.0, life 20.0,
        speed 0.0, cap 32, kw 0, rel 0.99),
    spec!("Clerestory", "Pellam Carriage", "clerestory saloon", R::Coach, P::None, A::WoodCoach, 0, 0,
        intro 10.0, Era::Village, wires false, peak 3.0, until 45.0, life 28.0,
        speed 0.0, cap 48, kw 0, rel 0.99),
    spec!("Corridor", "Pellam Carriage", "steel corridor coach", R::Coach, P::None, A::Coach, 0, 1,
        intro 18.0, Era::City, wires false, peak 3.0, until 80.0, life 40.0,
        speed 0.0, cap 64, kw 0, rel 0.99),
    spec!("Openliner", "Sorrel Coachworks", "open saloon coach", R::Coach, P::None, A::Coach, 1, 2,
        intro 70.0, Era::City, wires false, peak 3.0, until INF, life 46.0,
        speed 0.0, cap 76, kw 0, rel 0.99),
    // ---- Wagons ----
    spec!("Plank open", "Sorrel Wagon Works", "open wagon", R::Wagon(C::Coal), P::None, A::WoodOpen, 0, 0,
        intro 0.0, Era::Settlement, wires false, peak 1.0, until 30.0, life 26.0,
        speed 0.0, cap 10, kw 0, rel 0.99),
    spec!("Covered van", "Sorrel Wagon Works", "covered goods van", R::Wagon(C::Goods), P::None, A::WoodVan, 0, 0,
        intro 0.0, Era::Settlement, wires false, peak 1.0, until 30.0, life 26.0,
        speed 0.0, cap 10, kw 0, rel 0.99),
    spec!("Bolster", "Sorrel Wagon Works", "timber bolster wagon", R::Wagon(C::Timber), P::None, A::Flat, 0, 0,
        intro 0.0, Era::Settlement, wires false, peak 1.0, until INF, life 30.0,
        speed 0.0, cap 12, kw 0, rel 0.99),
    spec!("Postal van", "Pellam Carriage", "travelling post van", R::Wagon(C::Mail), P::None, A::BoxVan, 1, 0,
        intro 12.0, Era::Village, wires false, peak 2.0, until INF, life 34.0,
        speed 0.0, cap 8, kw 0, rel 0.99),
    spec!("Steel van", "Morrow & Pike", "steel box van", R::Wagon(C::Goods), P::None, A::BoxVan, 0, 1,
        intro 22.0, Era::Town, wires false, peak 2.0, until INF, life 40.0,
        speed 0.0, cap 24, kw 0, rel 0.99),
    spec!("Tank wagon", "Morrow & Pike", "tank wagon", R::Wagon(C::Oil), P::None, A::Tank, 0, 1,
        intro 14.0, Era::Village, wires false, peak 2.0, until 75.0, life 36.0,
        speed 0.0, cap 20, kw 0, rel 0.99),
    spec!("Bogie tanker", "Morrow & Pike", "bogie tanker", R::Wagon(C::Oil), P::None, A::Tank, 1, 2,
        intro 75.0, Era::City, wires false, peak 2.0, until INF, life 44.0,
        speed 0.0, cap 60, kw 0, rel 0.99),
    spec!("Coal hopper", "Morrow & Pike", "steel coal hopper", R::Wagon(C::Coal), P::None, A::Hopper, 0, 1,
        intro 26.0, Era::Town, wires false, peak 2.0, until INF, life 40.0,
        speed 0.0, cap 32, kw 0, rel 0.99),
    spec!("Grain hopper", "Morrow & Pike", "covered grain hopper", R::Wagon(C::Grain), P::None, A::Hopper, 1, 1,
        intro 30.0, Era::Town, wires false, peak 2.0, until INF, life 40.0,
        speed 0.0, cap 40, kw 0, rel 0.99),
    spec!("Sack van", "Sorrel Wagon Works", "grain van", R::Wagon(C::Grain), P::None, A::WoodVan, 1, 0,
        intro 0.0, Era::Settlement, wires false, peak 1.0, until 30.0, life 26.0,
        speed 0.0, cap 10, kw 0, rel 0.99),
    spec!("Icebox", "Pellam Carriage", "refrigerated van", R::Wagon(C::Chilled), P::None, A::BoxVan, 2, 1,
        intro 28.0, Era::Town, wires false, peak 2.0, until INF, life 36.0,
        speed 0.0, cap 18, kw 0, rel 0.98),
    spec!("Boxcarrier", "Vantorr Rail", "container flat", R::Wagon(C::Containers), P::None, A::Flat, 1, 2,
        intro 45.0, Era::City, wires false, peak 2.0, until INF, life 46.0,
        speed 0.0, cap 50, kw 0, rel 0.99),
    spec!("Ore tippler", "Morrow & Pike", "ore hopper", R::Wagon(C::Coal), P::None, A::Hopper, 2, 2,
        intro 110.0, Era::City, wires false, peak 2.0, until INF, life 46.0,
        speed 0.0, cap 70, kw 0, rel 0.99),
];

impl Spec {
    /// Can the operator buy it on `day`, in `era`, with or without wires?
    pub fn buyable(&self, day: f64, era: Era, wires: bool) -> bool {
        day >= self.intro && day < self.until && era >= self.era && (!self.wires || wires)
    }

    /// Reliability on `day`: teething troubles before the peak, steady after
    /// it, and spares grow scarce once it is out of production.
    pub fn reliability_on(&self, day: f64) -> f32 {
        let since = (day - self.intro).max(0.0);
        let r = self.reliability;
        if since < self.peak {
            return r - (1.0 - r) * (1.0 - (since / self.peak) as f32) * 1.5;
        }
        if day > self.until {
            let gone = ((day - self.until) / 60.0).min(1.0) as f32;
            return r - (1.0 - r) * gone * 2.0;
        }
        r
    }

    pub fn hauls_pax(&self) -> bool {
        matches!(self.role, Role::PaxEngine | Role::MixedEngine)
    }
    pub fn hauls_freight(&self) -> bool {
        matches!(self.role, Role::FreightEngine | Role::MixedEngine)
    }
}

pub fn spec(i: u8) -> Option<&'static Spec> {
    ROSTER.get(i as usize)
}

/// Wires beat diesel beats steam, whatever the dates: a city with diesels
/// does not buy a new steam engine.
fn power_rank(p: Power) -> u8 {
    match p {
        Power::None | Power::Steam => 0,
        Power::Diesel => 1,
        Power::Electric => 2,
    }
}

/// The newest model passing `pick` that can be bought now. Newest first, then
/// faster/bigger as the tie-break (both are the same model's numbers).
pub fn best(day: f64, era: Era, wires: bool, pick: impl Fn(&Spec) -> bool) -> Option<u8> {
    newest(day, era, wires, |s| s.buyable(day, era, wires) && pick(s))
        // A city that has not grown into the next model's era yet keeps
        // ordering the last model it may have, after the works stopped
        // listing it (a slow-growing village still gets a train).
        .or_else(|| newest(day, era, wires, |s| day >= s.intro && era >= s.era && (!s.wires || wires) && pick(s)))
}

fn newest(_day: f64, _era: Era, _wires: bool, ok: impl Fn(&Spec) -> bool) -> Option<u8> {
    ROSTER
        .iter()
        .enumerate()
        .filter(|(_, s)| ok(s))
        .max_by(|a, b| {
            power_rank(a.1.power)
                .cmp(&power_rank(b.1.power))
                .then(a.1.intro.partial_cmp(&b.1.intro).unwrap_or(std::cmp::Ordering::Equal))
                .then(a.1.speed.partial_cmp(&b.1.speed).unwrap_or(std::cmp::Ordering::Equal))
                .then(a.1.capacity.cmp(&b.1.capacity))
        })
        .map(|(i, _)| i as u8)
}

/// The best wagon for a cargo when a train was built; `None` if no wagon
/// carries it yet (containers before the city era).
pub fn wagon_for(cargo: Cargo, day: f64, era: Era) -> Option<u8> {
    best(day, era, false, |s| s.role == Role::Wagon(cargo))
}

/// One train the operator owns: a passenger set or a freight engine with its
/// wagons, bought together and replaced together.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Unit {
    /// Fleet number, painted on the cab (never reused).
    pub no: u16,
    /// Passenger (true) or freight.
    pub pax: bool,
    /// The engine or the multiple unit (roster index).
    pub engine: u8,
    /// The coach model for a loco-hauled passenger set, else [`NONE`].
    pub coach: u8,
    /// When it was built (sim seconds).
    pub built: f64,
    /// The era and the wires when it was built: its wagons are what the works
    /// built then.
    pub era_built: u8,
    /// Livery (0..3).
    pub livery: u8,
    /// Runs and failures so far (the report).
    pub runs: u32,
    pub failures: u32,
}

impl Unit {
    pub fn age_days(&self, now: f64) -> f64 {
        ((now - self.built) / DAY).max(0.0)
    }
    /// Share of its service life used, 0 new .. 1 due (and more past due).
    pub fn wear(&self, now: f64) -> f64 {
        let life = spec(self.engine).map(|s| s.life).unwrap_or(30.0);
        self.age_days(now) / life
    }
    /// The look of its wear: 0 crisp, 1 weathered, 2 worn (faded, streaked),
    /// 3 tired (rust, smoke).
    pub fn wear_level(&self, now: f64) -> u8 {
        let w = self.wear(now);
        if w < 0.30 {
            0
        } else if w < 0.62 {
            1
        } else if w < 0.92 {
            2
        } else {
            3
        }
    }
    /// The chance this run fails somewhere on the line.
    pub fn failure_chance(&self, now: f64) -> f32 {
        let day = now / DAY;
        let rel = spec(self.engine).map(|s| s.reliability_on(day)).unwrap_or(0.9);
        let w = self.wear(now) as f32;
        ((1.0 - rel) * (0.35 + 2.2 * w * w)).clamp(0.0, 0.5)
    }
}

/// The operator's fleet.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Fleet {
    pub units: Vec<Unit>,
    /// The next fleet number.
    pub next_no: u16,
    /// When the depot last replaced a train.
    pub last_replace: f64,
    /// Models already told as "the first in service" (bit per roster index).
    pub told: u64,
    /// Round-robin turn of the passenger and freight sets.
    pub turn_pax: u16,
    pub turn_freight: u16,
    /// When a breakdown was last told in the feed.
    pub last_failure_told: f64,
    /// When the depot last looked (hourly).
    pub checked: f64,
    /// Every model change, for the report and the test: (time, unit no,
    /// withdrawn model, new model).
    pub history: Vec<(f64, u16, u8, u8)>,
}

/// What one run of a train is made of, carried by its mover.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stock {
    /// The fleet number (0 = not a fleet train: a shot tool's hand-built one).
    pub no: u16,
    /// The engine or multiple unit (roster index).
    pub engine: u8,
    /// Every trailing unit: a roster index, [`TENDER`] or [`NONE`].
    pub cars: [u8; 8],
    /// 0..3, [`Unit::wear_level`].
    pub wear: u8,
    /// Livery (0..3).
    pub livery: u8,
    /// Where on the line it will fail (arc in tiles; 0 = it will not).
    pub fail_at: f32,
    /// It has failed and stands where it stopped; the crew are out.
    pub failed: bool,
    /// B188 stage 3: a freight train's cargo (`Cargo as u8`), [`NONE`] for a
    /// passenger train.
    pub cargo: u8,
}

impl Default for Stock {
    fn default() -> Self {
        Stock { no: 0, engine: NONE, cars: [NONE; 8], wear: 0, livery: 0, fail_at: 0.0, failed: false, cargo: NONE }
    }
}

impl Stock {
    pub fn is_fleet(&self) -> bool {
        self.engine != NONE
    }
    pub fn steam(&self) -> bool {
        spec(self.engine).is_some_and(|s| s.power == Power::Steam)
    }
    pub fn unit_set(&self) -> bool {
        spec(self.engine).is_some_and(|s| s.role == Role::Unit)
    }
}

/// How many sets of each kind the operator ran in an era (D173 stage 1). Stage
/// 3 sizes the fleet by demand (`Sim::fleet_want`); this stays for tools and
/// tests that want the old table.
pub fn fleet_size(era: Era) -> (usize, usize) {
    match era {
        Era::Settlement | Era::Village => (1, 1),
        Era::Town => (2, 1),
        Era::City => (3, 2),
        Era::Metropolis => (4, 3),
    }
}

/// The context the depot decides in.
#[derive(Clone, Copy, Debug)]
pub struct Ctx {
    pub now: f64,
    pub era: Era,
    pub wires: bool,
    /// Sets wanted (passenger, freight): the demand-sized fleet (stage 3,
    /// `Sim::fleet_want`); [`fleet_size`] is the era table it replaced.
    pub want: (usize, usize),
}

impl Ctx {
    pub fn day(&self) -> f64 {
        self.now / DAY
    }
}

/// What the depot did this hour (for the feed).
#[derive(Clone, Debug, PartialEq)]
pub enum Note {
    /// The first of a model entered service.
    First(u8),
    /// The last of a model was withdrawn.
    Last(u8),
    /// A train was replaced: (fleet no, old model, new model, its age in days).
    Replaced(u16, u8, u8, f64),
}

impl Fleet {
    /// The set the operator buys now: (engine, coach) for passengers, (engine,
    /// NONE) for freight.
    pub fn purchase(ctx: Ctx, pax: bool) -> Option<(u8, u8)> {
        let day = ctx.day();
        if pax {
            if let Some(u) = best(day, ctx.era, ctx.wires, |s| s.role == Role::Unit) {
                return Some((u, NONE));
            }
            let e = best(day, ctx.era, ctx.wires, |s| s.hauls_pax())?;
            let c = best(day, ctx.era, ctx.wires, |s| s.role == Role::Coach)?;
            Some((e, c))
        } else {
            let e = best(day, ctx.era, ctx.wires, |s| s.hauls_freight())?;
            Some((e, NONE))
        }
    }

    fn buy(&mut self, ctx: Ctx, pax: bool, livery: u8, notes: &mut Vec<Note>) -> Option<Unit> {
        let (engine, coach) = Self::purchase(ctx, pax)?;
        let no = self.next_no.max(1);
        self.next_no = no + 1;
        for m in [engine, coach] {
            if m != NONE && self.told & (1u64 << m) == 0 {
                self.told |= 1u64 << m;
                notes.push(Note::First(m));
            }
        }
        Some(Unit {
            no,
            pax,
            engine,
            coach,
            built: ctx.now,
            era_built: ctx.era as u8,
            livery,
            runs: 0,
            failures: 0,
        })
    }

    /// Is this unit superseded: would the depot buy something else for it now?
    pub fn superseded(u: &Unit, ctx: Ctx) -> bool {
        match Self::purchase(ctx, u.pax) {
            Some((e, c)) => e != u.engine || (c != NONE && c != u.coach),
            None => false,
        }
    }

    /// How overdue a unit is: > 0 means due for replacement, larger first.
    fn due(u: &Unit, ctx: Ctx) -> f64 {
        let w = u.wear(ctx.now);
        if w >= 1.0 {
            return w;
        }
        if w >= MODERNISE_AT && Self::superseded(u, ctx) {
            // A whole traction change (steam to wires) is more urgent than a
            // newer coach of the same kind.
            let e_new = Self::purchase(ctx, u.pax).map(|(e, _)| e).unwrap_or(u.engine);
            let bump = if spec(e_new).map(|s| s.power) != spec(u.engine).map(|s| s.power) { 0.3 } else { 0.0 };
            return w + bump - MODERNISE_AT * 0.5;
        }
        0.0
    }

    /// The depot's hourly look: grow the fleet to the era's size, then replace
    /// the most overdue train if the budget allows. `rng` is a fresh draw for
    /// liveries.
    pub fn step(&mut self, ctx: Ctx, livery_pick: impl Fn(u16) -> u8) -> Vec<Note> {
        let mut notes = Vec::new();
        let (want_pax, want_freight) = ctx.want;
        for pax in [true, false] {
            let want = if pax { want_pax } else { want_freight };
            while self.units.iter().filter(|u| u.pax == pax).count() < want {
                let liv = livery_pick(self.next_no);
                match self.buy(ctx, pax, liv, &mut notes) {
                    Some(u) => self.units.push(u),
                    None => break,
                }
            }
        }
        if ctx.now - self.last_replace >= REPLACE_GAP_DAYS * DAY || self.last_replace == 0.0 {
            let pick = self
                .units
                .iter()
                .enumerate()
                .map(|(i, u)| (i, Self::due(u, ctx)))
                .filter(|&(_, d)| d > 0.0)
                .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
                .map(|(i, _)| i);
            if let Some(i) = pick {
                let old = self.units[i];
                // A new train keeps the operator's livery for its line.
                if let Some(new) = self.buy(ctx, old.pax, old.livery, &mut notes) {
                    self.units[i] = new;
                    self.last_replace = ctx.now;
                    self.history.push((ctx.now, new.no, old.engine, new.engine));
                    notes.push(Note::Replaced(old.no, old.engine, new.engine, old.age_days(ctx.now)));
                    for m in [old.engine, old.coach] {
                        if m != NONE && !self.units.iter().any(|u| u.engine == m || u.coach == m) {
                            notes.push(Note::Last(m));
                        }
                    }
                }
            }
        }
        notes
    }

    /// The next set to run: round-robin over the sets of that kind.
    pub fn next(&mut self, pax: bool) -> Option<usize> {
        let idx: Vec<usize> = self.units.iter().enumerate().filter(|(_, u)| u.pax == pax).map(|(i, _)| i).collect();
        if idx.is_empty() {
            return None;
        }
        let turn = if pax { &mut self.turn_pax } else { &mut self.turn_freight };
        let i = idx[*turn as usize % idx.len()];
        *turn = turn.wrapping_add(1);
        Some(i)
    }

    /// B188 stage 4: the next set to run, passing over the ones in `skip` (the
    /// sets stabled in the yard); all of them if every set is stabled.
    pub fn next_skip(&mut self, pax: bool, skip: &[u16]) -> Option<usize> {
        let n = self.units.iter().filter(|u| u.pax == pax).count();
        for _ in 0..n {
            let i = self.next(pax)?;
            if !skip.contains(&self.units[i].no) {
                return Some(i);
            }
        }
        self.next(pax)
    }

    /// Count of each roster model in service (engines and units).
    pub fn census(&self) -> Vec<(u8, usize)> {
        let mut out: Vec<(u8, usize)> = Vec::new();
        for u in &self.units {
            match out.iter_mut().find(|(m, _)| *m == u.engine) {
                Some(e) => e.1 += 1,
                None => out.push((u.engine, 1)),
            }
        }
        out.sort();
        out
    }
}

/// The cargo of a freight run, by what the city has (D173 stage 3 makes this
/// the real flows; for now the city's mix by era, keyed on the run).
pub fn freight_mix(era: Era, roll: u32) -> [Cargo; 3] {
    let early = [Cargo::Coal, Cargo::Goods, Cargo::Timber, Cargo::Grain, Cargo::Mail, Cargo::Oil];
    let later = [
        Cargo::Goods,
        Cargo::Containers,
        Cargo::Oil,
        Cargo::Coal,
        Cargo::Grain,
        Cargo::Chilled,
        Cargo::Mail,
    ];
    let set: &[Cargo] = if era >= Era::City { &later } else { &early };
    let a = set[roll as usize % set.len()];
    let b = set[(roll as usize / 7 + 1) % set.len()];
    let c = set[(roll as usize / 53 + 3) % set.len()];
    [a, b, c]
}

impl Sim {
    /// The depot's hourly look (called on the decision cadence). Grows the fleet
    /// with the era, replaces the most overdue train, and tells the feed.
    pub(crate) fn depot_step(&mut self) {
        if self.rail.line.len() <= 8 {
            return;
        }
        if self.time - self.rail.fleet.checked < 3600.0 && self.rail.fleet.checked > 0.0 {
            return;
        }
        self.rail.fleet.checked = self.time;
        self.refresh_demand();
        let ctx = Ctx { now: self.time, era: self.era(), wires: self.rail.electrified, want: self.fleet_want() };
        let seed = self.seed;
        let notes = self.rail.fleet.step(ctx, |no| {
            (map::rng::Rng::new(seed ^ 0xF1EE_7000 ^ no as u64 * 0x9E37_79B9).usize(4)) as u8
        });
        for n in notes {
            match n {
                Note::First(m) => {
                    let s = &ROSTER[m as usize];
                    // The very first trains of the line are the opening, not news.
                    if self.rail.fleet.history.is_empty() && self.rail.fleet.units.len() <= 2 && s.intro <= 0.0 {
                        continue;
                    }
                    let line = first_line(s, m as u64 ^ self.seed);
                    self.push_story_t(crate::chronicle::Topic::Tech, 100 + m as i32, line);
                }
                Note::Last(m) => {
                    let s = &ROSTER[m as usize];
                    if matches!(s.role, Role::Coach) {
                        continue;
                    }
                    let line = last_line(s, m as u64 ^ self.seed);
                    self.push_story(line);
                }
                Note::Replaced(..) => {}
            }
        }
    }
}

fn pick<'a>(opts: &[&'a str], h: u64) -> &'a str {
    opts[(h as usize).wrapping_mul(2654435761) % opts.len()]
}

/// "The first electric commuter set entered service: the Quill Transit Citylink."
pub fn first_line(s: &Spec, h: u64) -> String {
    let lead = pick(
        &[
            "the first {what} entered service: the {maker} {name}",
            "a new {what} came out of the depot, the {maker} {name}, still smelling of paint",
            "the railway took delivery of its first {name}, a {what} from {maker}",
            "crowds lined the platform for the first {name}, the line's new {what}",
        ],
        h,
    );
    lead.replace("{what}", s.what).replace("{maker}", s.maker).replace("{name}", s.name)
}

/// "The last Pioneer made its final run."
pub fn last_line(s: &Spec, h: u64) -> String {
    pick(
        &[
            "the last {name} made its final run and went to the scrap line",
            "the railway retired its last {name}; a few old drivers came to see it off",
            "the last {name} {what} was withdrawn, and the depot moved on",
        ],
        h,
    )
    .replace("{what}", s.what)
    .replace("{name}", s.name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_roster_is_dated_and_improves() {
        assert!(ROSTER.len() >= 20);
        let names: std::collections::BTreeSet<_> = ROSTER.iter().map(|s| s.name).collect();
        assert_eq!(names.len(), ROSTER.len(), "two models share a name");
        // Every cargo has a wagon from day 0 or its era; specialist kinds exist.
        for c in [Cargo::Mail, Cargo::Oil, Cargo::Coal, Cargo::Timber, Cargo::Chilled, Cargo::Containers, Cargo::Grain] {
            assert!(ROSTER.iter().any(|s| s.role == Role::Wagon(c)), "no wagon for {c:?}");
        }
        for s in &ROSTER {
            assert!(s.until > s.intro && s.life > 0.0 && s.peak > 0.0, "{}", s.name);
            assert!(s.reliability_on(s.intro) < s.reliability_on(s.intro + s.peak), "{}: no teething", s.name);
        }
        // Later engines of the same power are faster and stronger.
        for p in [Power::Steam, Power::Diesel, Power::Electric] {
            let mut e: Vec<&Spec> = ROSTER.iter().filter(|s| s.power == p && s.hauls_pax()).collect();
            e.sort_by(|a, b| a.intro.partial_cmp(&b.intro).unwrap());
            for w in e.windows(2) {
                assert!(w[1].speed > w[0].speed && w[1].kw > w[0].kw, "{} -> {}", w[0].name, w[1].name);
            }
        }
        // Every slot always has something to buy in every era.
        for day in [0.0, 5.0, 20.0, 60.0, 120.0, 200.0, 400.0] {
            for era in [Era::Settlement, Era::Town, Era::City, Era::Metropolis] {
                for wires in [false, true] {
                    let ctx = Ctx { now: day * DAY, era, wires, want: fleet_size(era) };
                    assert!(Fleet::purchase(ctx, true).is_some(), "no passenger set on day {day} {era:?} {wires}");
                    assert!(Fleet::purchase(ctx, false).is_some(), "no freight engine on day {day} {era:?} {wires}");
                    assert!(wagon_for(Cargo::Goods, day, era).is_some());
                }
            }
        }
    }

    /// A worn train fails more often than a new one of the same model.
    #[test]
    fn worn_trains_fail_more() {
        let u = Unit { no: 1, pax: true, engine: 1, coach: 14, built: 10.0 * DAY, era_built: 1, livery: 0, runs: 0, failures: 0 };
        let new = u.failure_chance(14.0 * DAY);
        let old = u.failure_chance(10.0 * DAY + ROSTER[1].life * DAY);
        assert!(old > new * 2.5, "new {new} old {old}");
        assert_eq!(u.wear_level(11.0 * DAY), 0);
        assert_eq!(u.wear_level(10.0 * DAY + ROSTER[1].life * DAY), 3);
    }
}
