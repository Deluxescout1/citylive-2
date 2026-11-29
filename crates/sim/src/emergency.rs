//! B150/T44: emergencies end to end, stage 1 — the incident lifecycle engine
//! and the traffic that gives way to a siren.
//!
//! Every call-out is an [`Incident`] that walks the same eight states, one at a
//! time, from the facts on the road:
//!
//! `Reported -> Dispatched -> InTransit -> OnSceneStaging -> ActiveResponse ->
//! Resolution -> Cleanup -> Closed`
//!
//! * **Reported**: the crash happened, the smoke was seen, the call came in.
//! * **Dispatched**: the units are sent (they are on the road, siren on).
//! * **InTransit**: a unit is moving towards the scene.
//! * **OnSceneStaging**: the first unit has arrived and parks.
//! * **ActiveResponse**: the whole response is there and working.
//! * **Resolution**: the thing is dealt with (the fire is out, the tow truck
//!   has hooked the wreck, the patient is loaded).
//! * **Cleanup**: the units drive home, lights off.
//! * **Closed**: every unit is back (off the road) — nothing is left behind.
//!
//! The kinds share the engine: a crash (`avoid.rs` opens it at the impact), a
//! building fire (`civics.rs`'s fire, when the engines are sent), and the
//! everyday medical and police call-outs. Stage 2 (B150 items 3-5: the staged
//! scene, casualties and the cleaned site) reads `Sim::incidents`.
//!
//! **Yielding.** A unit with its siren on drives down the middle of the road.
//! Ordinary traffic on its path ahead — the same way or oncoming — signals,
//! pulls over to the kerb and stops (never inside a junction), and waits until
//! it has gone by; traffic about to cross its path holds at the junction mouth.
//! Signals on its path turn green for it, and the junction bookings put it
//! first. `Emergencies::yield_off` turns all of that off (the tests measure the
//! difference against the old behaviour).
//!
//! Nothing here is saved: vehicles are not saved, and the incidents are the
//! vehicles' story. A fire that was burning when the town was saved keeps its
//! own (saved) clock in `civics.rs`.

use crate::traffic::{style, Vehicle, VehicleKind};
use crate::Sim;

/// What happened.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum IncidentKind {
    Fire,
    Crash,
    Medical,
    Police,
}

impl IncidentKind {
    pub fn name(self) -> &'static str {
        match self {
            IncidentKind::Fire => "fire",
            IncidentKind::Crash => "crash",
            IncidentKind::Medical => "medical",
            IncidentKind::Police => "police",
        }
    }
}

/// D184 (the owner's disaster answers): what caused an incident. This engine (T44)
/// is the shared base every kind runs through — the call, the units and their
/// right of way, the staged scene, the casualties carried discreetly, the
/// aftermath and the memorial. Each kind's own world effects (the burning,
/// the water, the shaking ground, the derailed train, the rubble and the
/// rebuild into something new) belong to the task named by [`Hazard::owner`],
/// which reports the incident here with [`Sim::report_incident`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Hazard {
    Fire,
    Tornado,
    Hurricane,
    RiverFlood,
    FlashFlood,
    Earthquake,
    Landslide,
    CarCrash,
    Derailment,
    PlaneInTrouble,
    ChemicalExplosion,
    GasExplosion,
    PowerPlantFailure,
    /// A rare special event (original designs only, D184), separate from the
    /// world endings.
    Fantastical,
}

impl Hazard {
    pub const ALL: [Hazard; 14] = [
        Hazard::Fire,
        Hazard::Tornado,
        Hazard::Hurricane,
        Hazard::RiverFlood,
        Hazard::FlashFlood,
        Hazard::Earthquake,
        Hazard::Landslide,
        Hazard::CarCrash,
        Hazard::Derailment,
        Hazard::PlaneInTrouble,
        Hazard::ChemicalExplosion,
        Hazard::GasExplosion,
        Hazard::PowerPlantFailure,
        Hazard::Fantastical,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Hazard::Fire => "fire",
            Hazard::Tornado => "tornado",
            Hazard::Hurricane => "hurricane",
            Hazard::RiverFlood => "river flood",
            Hazard::FlashFlood => "flash flood",
            Hazard::Earthquake => "earthquake",
            Hazard::Landslide => "landslide",
            Hazard::CarCrash => "car crash",
            Hazard::Derailment => "derailment",
            Hazard::PlaneInTrouble => "plane in trouble",
            Hazard::ChemicalExplosion => "chemical explosion",
            Hazard::GasExplosion => "gas explosion",
            Hazard::PowerPlantFailure => "power plant failure",
            Hazard::Fantastical => "strange event",
        }
    }

    /// The task that owns this kind's world effects (D184's build order: the
    /// T44 base first, then fires, then T38).
    pub fn owner(self) -> &'static str {
        match self {
            Hazard::CarCrash => "T44",
            Hazard::Fire => "T16",
            Hazard::Derailment => "T38+T90",
            Hazard::PlaneInTrouble => "T38+T121",
            _ => "T38",
        }
    }

    /// Who answers the call here: the ambulance where people are hurt, the
    /// police where the job is keeping people out (T16 sends its own engines
    /// for a fire; a crash comes through `avoid.rs` with its tow truck).
    pub fn response(self) -> IncidentKind {
        match self {
            Hazard::Fire => IncidentKind::Fire,
            Hazard::CarCrash => IncidentKind::Crash,
            Hazard::PowerPlantFailure | Hazard::Fantastical => IncidentKind::Police,
            _ => IncidentKind::Medical,
        }
    }

    /// D184 / old CityLive (`city.js` `DIS_ATMO`): the citywide sky wash in the
    /// disaster's signature colour while a *major* one runs — `glow` for the
    /// fire and energy kinds (an additive glow, stronger at night), else a dark
    /// tint (storm, water, dust). `None` for the kinds that must not touch the
    /// sky: a crash, and a power cut, which is a loss of *artificial* light and
    /// cannot darken the sky (the old engine's own ruling, kept).
    pub fn sky_wash(self) -> Option<SkyWash> {
        let w = |r: u8, g: u8, b: u8, glow: bool| Some(SkyWash { rgb: [r, g, b], glow });
        match self {
            Hazard::Fire => w(255, 96, 26, true),
            Hazard::Tornado => w(20, 20, 28, false),
            Hazard::Hurricane => w(26, 34, 48, false),
            Hazard::RiverFlood | Hazard::FlashFlood => w(10, 28, 50, false),
            Hazard::Earthquake | Hazard::Landslide => w(120, 104, 86, false),
            Hazard::ChemicalExplosion | Hazard::GasExplosion => w(255, 120, 40, true),
            Hazard::Fantastical => w(178, 86, 255, true),
            Hazard::CarCrash | Hazard::Derailment | Hazard::PlaneInTrouble | Hazard::PowerPlantFailure => None,
        }
    }
}

/// A disaster's sky colour (see [`Hazard::sky_wash`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct SkyWash {
    pub rgb: [u8; 3],
    /// Additive glow (fire, energy) rather than a dark tint.
    pub glow: bool,
}

/// D184: a small emergency most days; a major disaster once or twice in a
/// world's life (a world lives about a week, T100). The major ones do real
/// damage (the owner's job), leave a sky wash and always a memorial.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Severity {
    #[default]
    Small,
    Major,
}

/// D184's frequency for the owners' triggers: major disasters in one world.
/// B307: the extra room (tiles) a siren keeps round its body while it turns.
const TURN_MARGIN: f32 = 0.07;

pub const MAJOR_PER_WORLD: (u32, u32) = (1, 2);

/// Where an incident is in its life.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum IncidentState {
    Reported = 0,
    Dispatched = 1,
    InTransit = 2,
    OnSceneStaging = 3,
    ActiveResponse = 4,
    Resolution = 5,
    Cleanup = 6,
    Closed = 7,
}

impl IncidentState {
    pub const ALL: [IncidentState; 8] = [
        IncidentState::Reported,
        IncidentState::Dispatched,
        IncidentState::InTransit,
        IncidentState::OnSceneStaging,
        IncidentState::ActiveResponse,
        IncidentState::Resolution,
        IncidentState::Cleanup,
        IncidentState::Closed,
    ];

    pub fn from_index(i: usize) -> IncidentState {
        Self::ALL[i.min(7)]
    }

    pub fn name(self) -> &'static str {
        match self {
            IncidentState::Reported => "reported",
            IncidentState::Dispatched => "dispatched",
            IncidentState::InTransit => "in transit",
            IncidentState::OnSceneStaging => "on scene, staging",
            IncidentState::ActiveResponse => "active response",
            IncidentState::Resolution => "resolution",
            IncidentState::Cleanup => "cleanup",
            IncidentState::Closed => "closed",
        }
    }
}

/// One responding unit: which vehicle, when it was sent, when it arrived.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Unit {
    pub id: u32,
    /// The role: 0 police, 1 ambulance, 2 tow truck, 3 fire engine (the
    /// village's pumper), 4 aerial ladder truck, 5 the fire chief's car
    /// (B123, [`ROLE_ENGINE`] and on).
    pub role: u8,
    /// Traffic clock when it set off and when it reached the scene.
    pub sent: f64,
    pub arrived: Option<f64>,
    /// Route length to the scene, tiles (for the travel-time measures).
    pub dist: f32,
}

/// B123: the fire service's roles in [`Unit::role`].
pub const ROLE_ENGINE: u8 = 3;
pub const ROLE_LADDER: u8 = 4;
pub const ROLE_CHIEF: u8 = 5;

/// One emergency, from the call to the last unit home.
#[derive(Clone, Debug)]
pub struct Incident {
    pub id: u32,
    pub kind: IncidentKind,
    pub state: IncidentState,
    /// The tile the response goes to (a lane tile at the scene).
    pub site: (i32, i32),
    /// Traffic clock when it was reported, and when each state began.
    pub t0: f64,
    pub times: [f64; 8],
    /// Bit per state the incident has been in.
    pub seen: u8,
    pub units: Vec<Unit>,
    /// The crash it belongs to (`Crash::seed`), for crash incidents.
    pub link: u32,
    /// Seconds of active work on scene (call-outs).
    pub dwell: f64,
    /// Street name for the feed.
    pub street: String,
    /// Stage 2: who was hurt, decided when the call came in.
    pub casualties: Casualties,
    /// Stage 2: where the scene is and which way it faces, fixed when the
    /// first unit arrives (so the cordon does not move about afterwards).
    pub frame: Option<SceneFrame>,
    /// D184: what caused it, when an owner reported it (`None`: the town's
    /// everyday call-outs and crashes), and how bad it is.
    pub hazard: Option<Hazard>,
    pub severity: Severity,
}

impl Incident {
    pub fn since(&self) -> f64 {
        self.times[self.state as usize]
    }
}

/// B150: per-vehicle emergency state (in `Vehicle::em`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Em {
    /// Responding unit id (0: not a unit).
    pub unit: u32,
    /// Siren and lights on, going to a scene: traffic gives way.
    pub siren: bool,
    /// Beacons off (a unit driving home after the job). The renderer reads it.
    pub dark: bool,
    /// How far this vehicle has pulled over to the kerb, 0..1 (yielding).
    pub kerb: f32,
    /// How far a siren unit has moved to the middle of the road, 0..1; up to
    /// 2 when it swings over to the far side to pass something in its way
    /// (B247: 2 = the oncoming lane's line).
    pub centre: f32,
    /// Seconds left of giving way (refreshed while a siren is near).
    pub give: f32,
    /// 1: pull over and stop; 2: hold at the junction mouth; 3: wait in the
    /// drive or bay (not pulling out in front of it).
    pub mode: u8,
    /// Ever gave way during this trip (diagnostics, tests).
    pub yielded: bool,
    /// A unit that parked short of its scene tile (the first units and the
    /// wrecks fill the street): it counts as arrived and stands there.
    pub parked: bool,
    /// Traffic clock of a siren's last detour round a blocked junction.
    pub detour_at: f64,
    /// Seconds this give-way has lasted; past `PATIENCE` the driver gives up
    /// (the siren is stuck in a jam anyway) and drives on with the traffic
    /// for a while (`rest`).
    pub waited: f32,
    pub rest: f32,
}

/// Everything the engine keeps (in `Traffic::em`).
#[derive(Default, Debug)]
pub struct Emergencies {
    pub open: Vec<Incident>,
    /// The most recent closed incidents (tests, the stage-2 aftermath).
    pub closed: Vec<Incident>,
    pub next_id: u32,
    pub next_unit: u32,
    /// Tests: turn the yielding, signal pre-emption and priority off.
    pub yield_off: bool,
    /// Counters.
    pub opened: u32,
    pub closed_n: u32,
    /// A unit on the road whose incident is gone (must stay 0).
    pub orphans: u32,
    /// Units still on the road when an incident had to be force-closed.
    pub stragglers: u32,
    /// Give-way episodes started (a vehicle began to pull over or hold).
    pub yields: u32,
    /// Next medical/police call-out (traffic clock).
    pub next_callout: f64,
    /// The lights pre-empted for a siren this step.
    pub preempted: Vec<(i32, i32)>,
    /// Stage 2: the memorials left after the worst incidents (saved).
    pub memorials: Vec<Memorial>,
}

// -----------------------------------------------------------------------
// Stage 2: the staged scene, the casualties and the cleaned site
// -----------------------------------------------------------------------

/// What stands at a scene. The renderer draws each one (`render::emergency`)
/// from the world coordinates the sim puts here.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ItemKind {
    /// A traffic cone on the cordon.
    Cone,
    /// A reflective warning flare on the carriageway: it flickers.
    Flare,
    /// Yellow barrier tape, strung between two points.
    Tape,
    /// A police officer redirecting traffic with hand signals.
    Police,
    /// A paramedic working the trolley.
    Paramedic,
    /// An investigator with a notepad.
    Investigator,
    /// The trolley: with the patient under a sheet, or empty after the load.
    Gurney,
    /// A body covered with a draped privacy sheet.
    Covered,
    /// The sweeper clearing the glass (Cleanup).
    Sweeper,
    /// Shattered glass on the road, swept away in the cleanup.
    Glass,
    /// A memorial left after the worst (permanent).
    Memorial,
    /// B123: the kerbside hydrant the first engine takes its water from.
    Hydrant,
    /// B123: a hose laid on the ground from `at` to `to` (hydrant to pump,
    /// pump to the branch at the nozzle).
    Hose,
    /// B123: a firefighter in turnout gear and helmet. With the `Carry` pose
    /// they hold a branch (the nozzle); `phase` drives the stance.
    Firefighter,
    /// B123: the officer running the fireground (white helmet), by the
    /// chief's car or the first engine.
    FireOfficer,
    /// B123: a water jet from the branch at `at` (`lift.0` metres up) onto the
    /// building at `to` (`lift.1` metres up); `phase` 0..1 is its pulse.
    Jet,
    /// B123: steam and wet smoke where the water strikes (`to` at `lift.1`).
    Steam,
    /// B123: the aerial ladder from the turntable at `at` (`lift.0` up) to its
    /// tip at `to` (`lift.1` up), already out by `phase` 0..1 of its reach.
    Ladder,
    /// B123: the ladder truck's outriggers and pads, out by `phase` 0..1;
    /// `at` is the truck's centre and `dir` its heading.
    Outrigger,
    /// B123: a resident brought down the ladder (`to` the tip, `at` the
    /// foot, `phase` how far down they are).
    Evacuee,
}

impl ItemKind {
    pub fn name(self) -> &'static str {
        match self {
            ItemKind::Cone => "cone",
            ItemKind::Flare => "flare",
            ItemKind::Tape => "tape",
            ItemKind::Police => "police",
            ItemKind::Paramedic => "paramedic",
            ItemKind::Investigator => "investigator",
            ItemKind::Gurney => "gurney",
            ItemKind::Covered => "covered",
            ItemKind::Sweeper => "sweeper",
            ItemKind::Glass => "glass",
            ItemKind::Memorial => "memorial",
            ItemKind::Hydrant => "hydrant",
            ItemKind::Hose => "hose",
            ItemKind::Firefighter => "firefighter",
            ItemKind::FireOfficer => "fire officer",
            ItemKind::Jet => "water jet",
            ItemKind::Steam => "steam",
            ItemKind::Ladder => "aerial ladder",
            ItemKind::Outrigger => "outrigger",
            ItemKind::Evacuee => "evacuee",
        }
    }
}

/// One thing at a scene, in world coordinates (a lane tile's centre is
/// `(t.0 + 0.5, t.1 + 0.5)`; the ground height comes from the map).
#[derive(Clone, Copy, Debug)]
pub struct SceneItem {
    pub kind: ItemKind,
    /// Where its feet are.
    pub at: (f32, f32),
    /// The far end of a tape run (elsewhere the same as `at`).
    pub to: (f32, f32),
    /// Along the street: figures face it, tape runs near it.
    pub dir: (f32, f32),
    /// Animation phase, 0..1 (the officer's wave, the flare, the sweeper).
    pub phase: f32,
    /// What a figure is doing, in `people::Pose`'s codes (`u8::MAX` = let the
    /// renderer decide from the kind): a paramedic pushing the trolley walks,
    /// one waiting at the ambulance's doors stands.
    pub pose: u8,
    /// B123: how high above the ground `at` and `to` are, in metres (a jet
    /// leaves the branch at hand height and strikes a storey up the wall; the
    /// ladder rises from the turntable to the top floor). Zero for things on
    /// the ground.
    pub lift: (f32, f32),
}

impl SceneItem {
    fn new(kind: ItemKind, at: (f32, f32), dir: (f32, f32), phase: f32) -> Self {
        SceneItem { kind, at, to: at, dir, phase, pose: u8::MAX, lift: (0.0, 0.0) }
    }

    /// Give a figure its own pose (see [`SceneItem::pose`]).
    fn posed(mut self, pose: crate::people::Pose) -> Self {
        self.pose = pose.to_u8();
        self
    }
}

/// The casualties of one incident, decided when it is reported: the injured
/// are carried out on a trolley, the deceased are covered before transport.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Casualties {
    pub injured: u8,
    pub deceased: u8,
}

/// A memorial left after a catastrophic incident: a plaque or a bench by the
/// street it happened on. Permanent — it is saved with the town.
#[derive(Clone, Debug)]
pub struct Memorial {
    pub at: (f32, f32),
    /// 0: a plaque on a post; 1: a park bench.
    pub kind: u8,
    pub street: String,
    /// The year it was put up.
    pub year: i32,
}

/// What stands at one incident right now: the cordon, the crews, the patient.
#[derive(Clone, Debug)]
pub struct SceneView {
    pub id: u32,
    pub kind: IncidentKind,
    pub state: IncidentState,
    /// The tile the response works on.
    pub site: (i32, i32),
    /// Street name, for the feed and the plaque.
    pub street: String,
    /// Everything to draw, nearest the scene first.
    pub items: Vec<SceneItem>,
    pub casualties: Casualties,
    /// The patient is loaded and on the way to hospital.
    pub loaded: bool,
    /// Nothing stands there any more.
    pub cleared: bool,
}

/// Kerb offset for a body: as far right as the carriageway allows (the
/// pavement band starts 5/32 of a tile in from the tile edge).
pub fn kerb_offset(kind: VehicleKind) -> f32 {
    let half = 0.5 - crate::sidewalks::BAND;
    (half - kind.width() * 0.5 - 0.006).max(kind.lane_offset())
}

impl Vehicle {
    /// B150: how far right of the centre line this vehicle drives right now:
    /// its lane, eased to the kerb while it gives way, or to the middle of the
    /// road while its siren is on.
    #[inline]
    pub fn lane_off_now(&self) -> f32 {
        let base = self.kind.lane_offset();
        let mut off = base;
        if self.em.kerb > 0.0 {
            off += (kerb_offset(self.kind) - base) * self.em.kerb;
        }
        if self.em.centre > 0.0 {
            off *= 1.0 - self.em.centre;
        }
        off
    }

    /// A unit going to a scene with its siren on.
    #[inline]
    pub fn siren_on(&self) -> bool {
        self.em.siren && self.kind == VehicleKind::Emergency
    }
}

/// How far ahead of a siren the traffic gives way, tiles.
const YIELD_AHEAD: f32 = 7.5;
/// How far ahead a junction on its path is held, tiles.
const HOLD_AHEAD: f32 = 9.0;
/// Seconds a vehicle keeps giving way after the siren no longer needs it.
const GIVE_HOLD: f32 = 1.6;
/// Seconds a driver gives way before deciding the siren is not coming
/// through, and how long it then ignores sirens.
const PATIENCE: f32 = 18.0;
const REST: f32 = 25.0;
/// Kerb/centre easing rates, per second.
const PULL_RATE: f32 = 0.9;
const BACK_RATE: f32 = 0.6;

impl Sim {
    /// The open incidents (stage 2 and the renderer read these).
    pub fn incidents(&self) -> &[Incident] {
        &self.traffic.em.open
    }

    /// The recently closed ones.
    pub fn closed_incidents(&self) -> &[Incident] {
        &self.traffic.em.closed
    }

    /// Open an incident at `site`; returns its id.
    pub(crate) fn open_incident(&mut self, kind: IncidentKind, site: (i32, i32), link: u32) -> u32 {
        let em = &mut self.traffic.em;
        em.next_id += 1;
        em.opened += 1;
        let id = em.next_id;
        let clock = self.traffic.clock;
        let mut times = [f64::NAN; 8];
        times[0] = clock;
        let street = self.street_at_tile(site);
        // Stage 2: who was hurt. A medical call always has a patient (that is
        // what it is); a crash or a fire usually has someone, and the worst of
        // them leave more than one.
        let casualties = {
            let mut rng = self.rng(0x0CA5 ^ (id as u64).wrapping_mul(0x9E37_79B9));
            let injured = match kind {
                IncidentKind::Medical => 1 + rng.range(0, 2) as u8,
                IncidentKind::Crash => 1 + rng.range(0, 1) as u8,
                IncidentKind::Fire => rng.range(0, 2) as u8,
                IncidentKind::Police => if rng.chance(0.5) { 1 } else { 0 },
            };
            let mut deceased = match kind {
                IncidentKind::Fire => rng.chance(0.20) as u8,
                IncidentKind::Crash => rng.chance(0.25) as u8,
                _ => rng.chance(0.06) as u8,
            };
            if deceased > 0 && matches!(kind, IncidentKind::Fire | IncidentKind::Crash) && rng.chance(0.3) {
                deceased += 1;
            }
            Casualties { injured, deceased }
        };
        self.traffic.em.open.push(Incident {
            id,
            kind,
            state: IncidentState::Reported,
            site,
            t0: clock,
            times,
            seen: 1,
            units: Vec::new(),
            link,
            dwell: 0.0,
            street,
            casualties,
            frame: None,
            hazard: None,
            severity: Severity::Small,
        });
        id
    }

    /// D184: the one door the disaster owners (T16 fires, T38 storms, floods,
    /// quakes, landslides, industrial accidents and the rare strange event)
    /// come in by. Opens an incident at the street nearest `target`, sends
    /// [`Hazard::response`]'s units with sirens (everything T44 does follows:
    /// right of way, the staged scene, the casualties, the aftermath), tags it
    /// with its cause and severity, and tells the feed. A major one has more
    /// hurt, washes the sky ([`Sim::sky_wash_now`]) and always leaves a
    /// memorial when it closes. A fire's engines are T16's (`civics.rs`); a
    /// crash's tow truck comes with the crash (`avoid.rs`): for those two the
    /// call here is the paramedics and the police.
    pub fn report_incident(&mut self, hazard: Hazard, target: (i32, i32), severity: Severity) -> Option<u32> {
        let kind = match hazard.response() {
            IncidentKind::Fire | IncidentKind::Crash => IncidentKind::Medical,
            k => k,
        };
        let id = self.spawn_callout(kind, target)?;
        let mut rng = self.rng(0xD184 ^ (id as u64).wrapping_mul(0x9E37_79B9));
        let mut street = String::new();
        if let Some(inc) = self.traffic.em.open.iter_mut().find(|i| i.id == id) {
            inc.hazard = Some(hazard);
            inc.severity = severity;
            if severity == Severity::Major {
                inc.casualties.injured = inc.casualties.injured.max(2 + rng.range(0, 2) as u8);
                inc.casualties.deceased = inc.casualties.deceased.max(rng.range(0, 3) as u8);
                inc.dwell = inc.dwell.max(150.0);
            }
            street = inc.street.clone();
        }
        let line = match severity {
            Severity::Major => format!("a {} strikes {}: crews race in from every station", hazard.name(), street),
            Severity::Small => format!("a {} on {}: the crews are on their way", hazard.name(), street),
        };
        self.emergency_line(line);
        Some(id)
    }

    /// D184: the sky wash of the worst disaster running now, and how strongly
    /// (0..1): in from the call, full while the crews work, fading out over
    /// the clear-up. `None` when no major disaster with a wash is open. T38
    /// draws it (citywide, every screen — the old engine's lesson).
    pub fn sky_wash_now(&self) -> Option<(SkyWash, f32)> {
        let mut best: Option<(SkyWash, f32)> = None;
        for inc in &self.traffic.em.open {
            if inc.severity != Severity::Major {
                continue;
            }
            let Some(w) = inc.hazard.and_then(|h| h.sky_wash()) else { continue };
            let since = (self.traffic.clock - inc.times[inc.state as usize]).max(0.0) as f32;
            let k = match inc.state {
                IncidentState::Reported | IncidentState::Dispatched => (0.3 + since / 20.0).min(1.0),
                IncidentState::Resolution => 0.8,
                IncidentState::Cleanup => (0.6 - since / 40.0).max(0.0),
                IncidentState::Closed => 0.0,
                _ => 1.0,
            };
            if k > 0.0 && best.map_or(true, |b| k > b.1) {
                best = Some((w, k));
            }
        }
        best
    }

    fn street_at_tile(&self, t: (i32, i32)) -> String {
        let w = crate::people::World { map: &self.map, lots: &self.lots, fields: &self.fields, seed: self.seed, motor: false };
        crate::life::street_name(&w, t, 0)
    }

    /// Make the vehicle just pushed at `vi` a unit of incident `id`.
    pub(crate) fn enlist(&mut self, id: u32, vi: usize, role: u8, siren: bool) {
        let clock = self.traffic.clock;
        self.traffic.em.next_unit += 1;
        let uid = self.traffic.em.next_unit;
        let Some(v) = self.traffic.vehicles.get_mut(vi) else { return };
        v.em.unit = uid;
        v.em.siren = siren;
        v.em.dark = false;
        let dist = crate::avoid::route_len(v);
        if let Some(inc) = self.traffic.em.open.iter_mut().find(|i| i.id == id) {
            inc.units.push(Unit { id: uid, role, sent: clock, arrived: None, dist });
        }
    }

    /// Enlist a vehicle that went into the entry queue or onto the road.
    /// `enter_road` may queue it; the queue keeps the `em` it carries, so the
    /// unit id is set on the vehicle itself before it is handed over.
    pub(crate) fn enter_as_unit(&mut self, id: u32, mut v: Vehicle, role: u8, siren: bool) {
        let clock = self.traffic.clock;
        self.traffic.em.next_unit += 1;
        let uid = self.traffic.em.next_unit;
        v.em.unit = uid;
        v.em.siren = siren;
        v.em.dark = false;
        let dist = crate::avoid::route_len(&v);
        if let Some(inc) = self.traffic.em.open.iter_mut().find(|i| i.id == id) {
            inc.units.push(Unit { id: uid, role, sent: clock, arrived: None, dist });
        }
        self.enter_road(v);
    }

    /// The incident a crash belongs to.
    pub(crate) fn crash_incident(&self, seed: u32) -> Option<u32> {
        self.traffic
            .em
            .open
            .iter()
            .find(|i| i.kind == IncidentKind::Crash && i.link == seed)
            .map(|i| i.id)
    }

    /// Where a unit of `role` sets out from: its own station when the town has
    /// one (fire station, hospital, police station), else the far end of the
    /// ring road.
    pub fn unit_base(&self, role: u8) -> (i32, i32) {
        use crate::landmarks::LandmarkKind as L;
        let want = match role {
            0 => Some(L::PoliceStation),
            1 => Some(L::Hospital),
            ROLE_ENGINE | ROLE_LADDER | ROLE_CHIEF => Some(L::FireStation),
            _ => None,
        };
        if let Some(k) = want {
            // B123: before the town builds its fire station, the village's
            // volunteer fire shed sends the pumper.
            // B123 stage 2: the newest station sends (a metropolis's central
            // station; the old one is converted and sends nothing).
            let found = self
                .lots
                .iter()
                .filter(|l| l.finished() && l.kind == crate::LotKind::Landmark(k))
                .max_by(|a, b| a.started.total_cmp(&b.started))
                .or_else(|| {
                    (k == L::FireStation)
                        .then(|| self.lots.iter().find(|l| l.finished() && l.kind == crate::LotKind::Landmark(L::FireShed)))
                        .flatten()
                });
            if let Some(l) = found {
                let d = crate::people::door_tile(l);
                if let Some(t) = self.nearest_lane(d) {
                    return t;
                }
            }
        }
        let (fx, fy) = self.founding;
        self.lane_tiles()
            .into_iter()
            .max_by_key(|&(x, y)| (x - fx).abs() + (y - fy).abs())
            .unwrap_or(self.founding)
    }

    /// One engine step (traffic clock), after the vehicles have moved.
    pub(crate) fn emergency_step(&mut self) {
        // A unit held within a few tiles of its scene by the units and wrecks
        // already there parks where it is.
        // B247: not with its body by a junction box: parked at a junction's
        // mouth it shut the junction to the queue behind it (the box's exit
        // cells were never free), the tow truck in that queue, until the
        // scene timed out. It waits there and drives on to its scene when the
        // way clears.
        let by_box: Vec<bool> = self
            .traffic
            .vehicles
            .iter()
            .map(|v| {
                if v.em.unit == 0 || !v.scene || v.em.parked {
                    return false;
                }
                let reach = v.kind.length() * 0.5 + 0.6;
                [-reach, 0.0, reach].iter().any(|&o| self.lane_count(v.tile_at((v.travelled + o).max(0.0))) > 2)
            })
            .collect();
        for (i, v) in self.traffic.vehicles.iter_mut().enumerate() {
            if v.em.unit != 0 && v.scene && !v.em.parked && !v.done() && v.held > 3.0 && matches!(v.jn.why, 1 | 2 | 4) && !by_box[i] {
                let left = crate::avoid::route_len(v) - v.travelled;
                if left < 3.2 {
                    v.em.parked = true;
                    v.em.siren = false;
                }
            }
        }
        self.siren_detours();
        if self.traffic.em.open.is_empty() {
            self.check_orphans();
            return;
        }
        let clock = self.traffic.clock;
        let mut k = 0;
        while k < self.traffic.em.open.len() {
            self.advance_incident(k, clock);
            if self.traffic.em.open[k].state == IncidentState::Closed {
                let inc = self.traffic.em.open.remove(k);
                self.close_line(&inc);
                self.leave_memorial(&inc);
                self.traffic.em.closed_n += 1;
                self.traffic.em.closed.push(inc);
                if self.traffic.em.closed.len() > 64 {
                    self.traffic.em.closed.remove(0);
                }
            } else {
                k += 1;
            }
        }
        // After the units' arrivals this step, so a unit that has just
        // parked is inside the cordon from its first frame there.
        self.widen_cordons();
        self.check_orphans();
    }

    /// A siren held at a junction the traffic cannot clear (a queue backed up
    /// through it) looks for another way round, as the crews would.
    fn siren_detours(&mut self) {
        let clock = self.traffic.clock;
        for k in 0..self.traffic.vehicles.len() {
            let v = &self.traffic.vehicles[k];
            if !v.siren_on() || v.held < 7.0 || clock - v.em.detour_at < 20.0 || v.done() {
                continue;
            }
            // The next node ahead, and the junction tiles in the next few.
            let mut acc = 0.0f32;
            let mut next = None;
            for (i, w) in v.route.windows(2).enumerate() {
                acc += ((w[1].0 - w[0].0).abs() + (w[1].1 - w[0].1).abs()) as f32;
                if acc > v.travelled + 0.05 {
                    next = Some(i + 1);
                    break;
                }
            }
            let Some(nk) = next else { continue };
            let mut blocked = std::collections::BTreeSet::new();
            let hl = v.kind.length() * 0.5;
            let mut s = 0.0f32;
            while s <= 3.0 {
                let t = v.tile_at(v.travelled + hl + s);
                if self.lane_count(t) > 2 {
                    blocked.insert(t);
                }
                s += 0.25;
            }
            let here = v.tile_at(v.travelled);
            blocked.remove(&here);
            let to = *v.route.last().unwrap_or(&v.to);
            let from = v.route[nk.min(v.route.len() - 1)];
            if blocked.is_empty() || blocked.contains(&from) || blocked.contains(&to) {
                self.traffic.vehicles[k].em.detour_at = clock;
                continue;
            }
            let prev = v.route[nk - 1];
            let seed = v.started.to_bits() ^ 0xDE70;
            let found = crate::grid::route_lanes(&self.map, from, to, seed, &blocked);
            let v = &mut self.traffic.vehicles[k];
            v.em.detour_at = clock;
            if let Some(mut tail) = found {
                tail.dedup();
                if tail.len() < 2 || tail[1] == prev {
                    continue;
                }
                let mut r: Vec<(i32, i32)> = v.route[..nk].to_vec();
                r.extend(tail);
                v.route = r;
                v.hw = (0.0, 0.0);
                v.jn = Default::default();
            }
        }
    }

    /// A unit on the road with no open incident is an orphan: counted (the
    /// tests hold it at 0) and sent home so it never stands on a scene for ever.
    fn check_orphans(&mut self) {
        let mut bad = 0;
        let open = &self.traffic.em.open;
        for v in self.traffic.vehicles.iter_mut() {
            if v.em.unit == 0 {
                continue;
            }
            let ok = open.iter().any(|i| i.units.iter().any(|u| u.id == v.em.unit));
            if !ok {
                bad += 1;
                v.em.unit = 0;
                v.em.siren = false;
                v.em.dark = true;
                v.scene = false;
            }
        }
        self.traffic.em.orphans += bad;
    }

    fn advance_incident(&mut self, k: usize, clock: f64) {
        use IncidentState as S;
        // Facts about the units.
        let (n_units, moving, arrived_any, arrived_all, present) = {
            let inc = &self.traffic.em.open[k];
            let mut moving = false;
            let mut present = 0;
            for v in &self.traffic.vehicles {
                if v.em.unit == 0 || !inc.units.iter().any(|u| u.id == v.em.unit) {
                    continue;
                }
                present += 1;
                if v.travelled > 0.3 || v.vel > 0.1 {
                    moving = true;
                }
            }
            // Units waiting in the entry queue are still on their way.
            for v in &self.traffic.pending {
                if v.em.unit != 0 && inc.units.iter().any(|u| u.id == v.em.unit) {
                    present += 1;
                }
            }
            let arr_any = inc.units.iter().any(|u| u.arrived.is_some());
            let arr_all = !inc.units.is_empty() && inc.units.iter().all(|u| u.arrived.is_some());
            (inc.units.len(), moving, arr_any, arr_all, present)
        };
        // Note arrivals: a unit at the end of its scene route.
        {
            let em = &mut self.traffic.em;
            let inc = &mut em.open[k];
            for v in &self.traffic.vehicles {
                if v.em.unit == 0 || !v.done_scene() {
                    continue;
                }
                if let Some(u) = inc.units.iter_mut().find(|u| u.id == v.em.unit) {
                    if u.arrived.is_none() {
                        u.arrived = Some(clock);
                    }
                }
            }
        }
        // Lights stay flashing on scene, the siren goes off.
        for v in self.traffic.vehicles.iter_mut() {
            if v.em.unit != 0 && v.done_scene() {
                v.em.siren = false;
            }
        }
        let inc = &self.traffic.em.open[k];
        // The crash crew (police and ambulance; the tow truck comes later).
        let crew_in = inc.units.iter().filter(|u| u.role != 2).count() >= 1
            && inc.units.iter().filter(|u| u.role != 2).all(|u| u.arrived.is_some());
        let kind = inc.kind;
        let state = inc.state;
        let since = clock - inc.since();
        let age = clock - inc.t0;
        // What the source says: a crash's own timetable, the fire's clock.
        let crash = if kind == IncidentKind::Crash {
            self.traffic.crashes.iter().find(|c| c.seed == inc.link).cloned()
        } else {
            None
        };
        let fire_out = if kind == IncidentKind::Fire {
            // (B123 stage 2: a call not sent to the town's fire is out as
            // soon as the crews have worked it.)
            match if inc.link == 1 { self.fire_stage() } else { None } {
                Some((_, crate::civics::FireStage::Aftermath(_))) | None => true,
                _ => false,
            }
        } else {
            false
        };
        let dwell = inc.dwell;
        // The furthest state the facts allow.
        let target = match kind {
            IncidentKind::Crash => match &crash {
                None => S::Closed, // cleared: units home decides below
                Some(c) => {
                    if c.tow_at.is_some() {
                        S::Resolution
                    } else if crew_in {
                        S::ActiveResponse
                    } else if arrived_any {
                        S::OnSceneStaging
                    } else if moving {
                        S::InTransit
                    } else if c.police || c.ambulance || n_units > 0 {
                        S::Dispatched
                    } else {
                        S::Reported
                    }
                }
            },
            IncidentKind::Fire => {
                if fire_out && (state >= S::ActiveResponse || n_units == 0 || age > 900.0) {
                    if state >= S::Resolution && since > 25.0 {
                        S::Closed
                    } else {
                        S::Resolution
                    }
                } else if arrived_all || (arrived_any && state >= S::OnSceneStaging && since > 30.0) {
                    S::ActiveResponse
                } else if arrived_any {
                    S::OnSceneStaging
                } else if moving {
                    S::InTransit
                } else if n_units > 0 {
                    S::Dispatched
                } else {
                    S::Reported
                }
            }
            IncidentKind::Medical | IncidentKind::Police => {
                if state == S::ActiveResponse && since >= dwell {
                    S::Resolution
                } else if state >= S::Resolution {
                    if state == S::Resolution && since < 10.0 {
                        S::Resolution
                    } else {
                        S::Closed
                    }
                } else if arrived_all || (arrived_any && state >= S::OnSceneStaging && since > 25.0) {
                    S::ActiveResponse
                } else if arrived_any {
                    S::OnSceneStaging
                } else if moving {
                    S::InTransit
                } else if n_units > 0 {
                    S::Dispatched
                } else if age > 120.0 {
                    // Nobody could be sent (no route): the call is closed.
                    S::Closed
                } else {
                    S::Reported
                }
            }
        };
        // Cleanup and Closed are decided here, whatever the kind: Cleanup once
        // the job is done (the crews are released), Closed once every unit is
        // off the road.
        let mut target = target;
        if target == S::Closed {
            if state < S::Cleanup {
                target = S::Cleanup;
            } else if present > 0 || since < MIN_CLEANUP {
                // Stage 2: the aftermath is a state the town lives through —
                // the tape comes down, the sweeper goes over the glass — so it
                // is held for `MIN_CLEANUP` even when the crews are already
                // on their way home.
                target = S::Cleanup;
                // A unit that cannot get home within ten minutes is taken off
                // (it reached a portal it could not use, or stands boxed in).
                if present > 0 && since > 600.0 {
                    self.retire_units(k);
                    self.traffic.em.stragglers += present as u32;
                    target = S::Closed;
                }
            }
        }
        // A step at a time: every state is lived through, in order.
        if target > state {
            let next = S::from_index(state as usize + 1);
            let inc = &mut self.traffic.em.open[k];
            inc.state = next;
            inc.times[next as usize] = clock;
            inc.seen |= 1 << next as u8;
            let fire = inc.kind == IncidentKind::Fire;
            self.on_enter(k, next);
            // B123 stage 2: the crews' water reaches the call's building once
            // the hoses are laid (the fire's own clock, sim seconds).
            if fire && next == S::ActiveResponse && self.traffic.em.open[k].link == 1 {
                let w = self.time + HOSE_LAY as f64;
                if let Some(f) = self.civics.fire {
                    if let Some(b) = self.civics.burns.iter_mut().find(|b| (b.x, b.y) == (f.x, f.y) && b.fate == crate::firespread::FATE_BURNING) {
                        if !b.water.is_finite() {
                            b.water = w.max(b.t0);
                        }
                    }
                }
            }
        }
        // A crash whose scene has been cleared by `avoid.rs` has already sent
        // its crews home; a callout's or a fire's crews are sent home here.
        let _ = age;
    }

    /// What happens on entering a state.
    fn on_enter(&mut self, k: usize, s: IncidentState) {
        let inc = self.traffic.em.open[k].clone();
        match s {
            IncidentState::Dispatched => {
                let line = match inc.kind {
                    IncidentKind::Medical => Some(format!("an ambulance races to {}, siren wailing; traffic pulls over to let it through", inc.street)),
                    IncidentKind::Police => Some(format!("police cars speed to a call on {}, lights flashing", inc.street)),
                    IncidentKind::Fire => Some(fire_dispatch_line(&inc, self.traffic.em.opened)),
                    IncidentKind::Crash => None, // avoid.rs tells the crash
                };
                if let Some(l) = line {
                    self.emergency_line(l);
                }
            }
            IncidentState::OnSceneStaging => {
                // Stage 2: fix where the scene is before anything is set out.
                let f = self.scene_frame_of(&inc);
                if let Some(x) = self.traffic.em.open.iter_mut().find(|i| i.id == inc.id) {
                    x.frame = Some(f);
                }
            }
            IncidentState::Cleanup => {
                if inc.kind != IncidentKind::Crash {
                    self.release_units(k);
                }
                // Whatever the kind: the crews drive home without lights.
                let ids: Vec<u32> = inc.units.iter().map(|u| u.id).collect();
                for v in self.traffic.vehicles.iter_mut() {
                    if ids.contains(&v.em.unit) {
                        v.em.siren = false;
                        if !v.scene {
                            v.em.dark = true;
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn close_line(&mut self, inc: &Incident) {
        let line = match inc.kind {
            IncidentKind::Medical => format!("the ambulance is back at the hospital after a call on {}", inc.street),
            IncidentKind::Police => format!("police wrap up on {} and head back to the station", inc.street),
            IncidentKind::Fire => return, // civics tells the fire's end
            IncidentKind::Crash => format!("the crash on {} is cleared and traffic flows again", inc.street),
        };
        self.emergency_line(line);
    }

    /// A feed line about an emergency: the feed keeps a few a day (B48a) and
    /// the chronicle keeps them all.
    fn emergency_line(&mut self, text: String) {
        let day = (self.time / 86_400.0).floor() as i64;
        let today = self.story.iter().filter(|l| (l.time / 86_400.0).floor() as i64 == day).count();
        if today >= 7 {
            self.chron(crate::chronicle::Topic::Note, 150, &text);
        } else {
            self.push_story_t(crate::chronicle::Topic::Note, 150, text);
        }
    }

    /// B273: a unit's way home from where it stands: on along its route to the
    /// next tile, and home from there without turning round on the spot. With
    /// the distance travelled along the new route, so it stays where it is.
    /// (The crews were put at the start of a new route, all on one tile, or at
    /// the scene they had parked short of.) Only at a dead end it turns round.
    pub(crate) fn way_home(&self, v: &Vehicle, base: (i32, i32), seed: u64) -> Option<(Vec<(i32, i32)>, f32)> {
        let mut way: Vec<(i32, i32)> = v.route.first().copied().into_iter().collect();
        for w in v.route.windows(2) {
            let (mut p, q) = (w[0], w[1]);
            while p != q {
                p = (p.0 + (q.0 - p.0).signum(), p.1 + if p.0 == q.0 { (q.1 - p.1).signum() } else { 0 });
                way.push(p);
            }
        }
        let at = v.travelled.clamp(0.0, way.len().saturating_sub(1) as f32);
        let k = (at.ceil() as usize).max(1);
        if k < way.len() {
            let blocked = [way[k - 1]].into_iter().collect();
            if let Some(r) = crate::grid::route_lanes(&self.map, way[k], base, seed, &blocked) {
                if r.len() >= 2 {
                    way.truncate(k);
                    way.extend(r);
                    way.dedup();
                    return Some((way, at));
                }
            }
        }
        let here = v.tile_at(at);
        let mut r = crate::grid::route_lanes(&self.map, here, base, seed, &Default::default())?;
        r.dedup();
        (r.len() >= 2).then_some((r, 0.0))
    }

    /// Send a callout's or a fire's crews home: scene off, route to base.
    fn release_units(&mut self, k: usize) {
        let inc = self.traffic.em.open[k].clone();
        for vi in 0..self.traffic.vehicles.len() {
            let u = self.traffic.vehicles[vi].em.unit;
            let Some(unit) = inc.units.iter().find(|x| x.id == u).copied() else { continue };
            let base = self.unit_base(unit.role);
            let seed = inc.id as u64 ^ (u as u64) << 8;
            let home = self.way_home(&self.traffic.vehicles[vi], base, seed);
            let v = &mut self.traffic.vehicles[vi];
            v.scene = false;
            v.em.siren = false;
            v.em.dark = true;
            v.em.parked = false;
            match home {
                Some((r, at)) => {
                    v.route = r;
                    v.travelled = at;
                    v.to = base;
                    v.hw = (0.0, 0.0);
                    v.jn = Default::default();
                }
                _ => {
                    v.travelled = crate::avoid::route_len(v) + 1.0;
                }
            }
        }
    }

    /// Take an incident's remaining units off the road.
    fn retire_units(&mut self, k: usize) {
        let ids: Vec<u32> = self.traffic.em.open[k].units.iter().map(|u| u.id).collect();
        self.traffic.vehicles.retain(|v| v.em.unit == 0 || !ids.contains(&v.em.unit));
        self.traffic.pending.retain(|v| v.em.unit == 0 || !ids.contains(&v.em.unit));
    }

    // -----------------------------------------------------------------------
    // Everyday call-outs
    // -----------------------------------------------------------------------

    /// B150: an everyday call-out (an ambulance to a home, police to a shop),
    /// with the full lifecycle: from the unit's base, siren on, to the door; a
    /// while on scene; home with the lights off.
    pub fn spawn_callout(&mut self, kind: IncidentKind, target: (i32, i32)) -> Option<u32> {
        let role = match kind {
            IncidentKind::Medical => 1u8,
            _ => 0u8,
        };
        let site = self.nearest_lane(target)?;
        let base = self.unit_base(role);
        let mut rng = self.rng(0xCA11 ^ self.traffic.em.next_id as u64);
        let id = self.open_incident(kind, site, 0);
        let n = if kind == IncidentKind::Police && rng.chance(0.5) { 2 } else { 1 };
        let dwell = rng.range_f32(45.0, 110.0) as f64;
        if let Some(inc) = self.traffic.em.open.iter_mut().find(|i| i.id == id) {
            inc.dwell = dwell;
        }
        for k in 0..n {
            let seed = rng.next_u64() ^ k as u64;
            let Some(mut route) = self.route_between(base, site, seed) else { continue };
            // Stop short of the very end: park at the kerb outside, a little
            // apart from the other unit.
            if k > 0 && route.len() > 3 {
                route.pop();
            }
            if route.len() < 2 {
                continue;
            }
            let v = Vehicle {
                kind: VehicleKind::Emergency,
                route,
                travelled: 0.0,
                from: base,
                to: site,
                pace: 1.15,
                blink: k as f32 * 0.31,
                started: self.motion_time() + k as f64 * 0.37,
                slot: None,
                variant: if role == 1 { 0 } else { self.police_livery() },
                style: if role == 1 { style::AMBULANCE } else { style::POLICE },
                braking: false,
                held: 0.0,
                stopped: false,
                signal: 0,
                hw: (0.0, 0.0),
                vel: 0.0,
                wreck: false,
                ignore: 0.0,
                scene: true,
                rerouted: true,
                jn: Default::default(),
                person: None,
                em: Em::default(),
            };
            self.enter_as_unit(id, v, role, true);
        }
        Some(id)
    }

    /// A staging tool for the handback's shots (like `stage_traffic_crash`):
    /// a unit of `kind` driving `route` (lane tiles, in order) with its siren
    /// on to a scene at the route's end, and ordinary traffic on the same
    /// street — cars ahead of it going its way at `ahead` (tiles along the
    /// route) and oncoming ones at `oncoming` (tiles from the far end). The
    /// incident runs its whole life from there. Not used by the running game.
    pub fn stage_siren_run(&mut self, kind: IncidentKind, route: Vec<(i32, i32)>, ahead: &[f32], oncoming: &[f32]) -> Option<u32> {
        if route.len() < 4 {
            return None;
        }
        let site = *route.last().unwrap();
        let id = self.open_incident(kind, site, 0);
        if let Some(inc) = self.traffic.em.open.iter_mut().find(|i| i.id == id) {
            inc.dwell = 60.0;
        }
        let (role, st) = match kind {
            IncidentKind::Medical => (1u8, style::AMBULANCE),
            IncidentKind::Fire => (3u8, style::FIRE_ENGINE),
            _ => (0u8, style::POLICE),
        };
        let livery = self.police_livery();
        let mk = |kind: VehicleKind, style: u8, route: Vec<(i32, i32)>, travelled: f32, vel: f32, tag: f64| Vehicle {
            kind,
            from: route[0],
            to: *route.last().unwrap(),
            route,
            travelled,
            pace: 1.0,
            blink: 0.0,
            started: tag,
            slot: None,
            variant: if style == self::style::POLICE { livery } else { tag as u8 },
            style,
            braking: false,
            held: 0.0,
            stopped: false,
            signal: 0,
            hw: (0.0, 0.0),
            vel,
            wreck: false,
            ignore: 0.0,
            scene: false,
            rerouted: true,
            jn: Default::default(),
            person: None,
            em: Em::default(),
        };
        let styles = [style::SALOON, style::DELIVERY_VAN, style::HATCHBACK, style::SUV, style::BOX_TRUCK, style::ESTATE];
        let kinds = [VehicleKind::Car, VehicleKind::Van, VehicleKind::Car, VehicleKind::Car, VehicleKind::Truck, VehicleKind::Car];
        for (k, &d) in ahead.iter().enumerate() {
            self.traffic.vehicles.push(mk(kinds[k % 6], styles[k % 6], route.clone(), d, 1.1, 7100.0 + k as f64));
        }
        let back: Vec<(i32, i32)> = route.iter().rev().copied().collect();
        for (k, &d) in oncoming.iter().enumerate() {
            self.traffic.vehicles.push(mk(kinds[(k + 3) % 6], styles[(k + 3) % 6], back.clone(), d, 1.1, 7200.0 + k as f64));
        }
        let mut u = mk(VehicleKind::Emergency, st, route, 0.0, 1.6, 7300.0);
        u.scene = true;
        u.pace = 1.15;
        self.traffic.vehicles.push(u);
        let vi = self.traffic.vehicles.len() - 1;
        self.enlist(id, vi, role, true);
        Some(id)
    }

    // -----------------------------------------------------------------------
    // Yielding
    // -----------------------------------------------------------------------

    /// B150: who gives way to a siren this step, and the easing of every
    /// vehicle's kerb/centre offsets. Called before the avoidance plan, so the
    /// footprints it sees are where the vehicles now are.
    pub(crate) fn yield_step(&mut self, dt: f32) {
        let on = !self.traffic.em.yield_off;
        // The paths ahead of every siren: tile -> (direction, distance ahead).
        // (`open`: on the siren's own stretch of street, before the next
        // junction. Traffic beyond it drives on — out of the way — and pulls
        // over once the siren has turned into its street.)
        let mut path: crate::junction::HashMap<(i32, i32), ((i32, i32), f32, bool)> = Default::default();
        let mut any = false;
        if on {
            for v in &self.traffic.vehicles {
                if !v.siren_on() || v.done() {
                    continue;
                }
                any = true;
                let len = crate::avoid::route_len(v);
                let look = HOLD_AHEAD.min(len - v.travelled);
                let (mut k0, mut acc0) = (0usize, 0.0f32);
                let mut s = -0.3f32;
                let own = v.tile();
                let mut in_box = false;
                let mut open = true;
                while s <= look {
                    let (p, d, _, k, acc) = v.pose_ex_from(v.travelled + s.max(0.0), k0, acc0);
                    k0 = k;
                    acc0 = acc;
                    let t = (p.0.floor() as i32, p.1.floor() as i32);
                    let dir = if d.0.abs() >= d.1.abs() {
                        (d.0.signum() as i32, 0)
                    } else {
                        (0, d.1.signum() as i32)
                    };
                    let jn = t != own && self.lane_count(t) > 2;
                    if jn {
                        in_box = true;
                    } else if in_box {
                        // (Tried: only the siren's own block gives way, the
                        // traffic beyond the next junction driving on. It
                        // froze more queues than it freed; kept as a flag
                        // on the map for stage 2.)
                        open = false;
                    }
                    let e = path.entry(t).or_insert((dir, s.max(0.0), open));
                    if s.max(0.0) < e.1 {
                        *e = (dir, s.max(0.0), open);
                    }
                    s += 0.35;
                }
            }
        }
        let n = self.traffic.vehicles.len();
        let mut verdict: Vec<u8> = vec![0; n];
        if any {
            // B256: a getaway car does not pull over for the police behind it (it
            // stopped at the kerb and swung back out onto the cruiser passing it).
            let fleeing: Vec<f64> = self.police.crimes.iter().filter_map(|c| c.getaway).collect();
            for i in 0..n {
                let v = &self.traffic.vehicles[i];
                if fleeing.contains(&v.started) {
                    continue;
                }
                if v.siren_on() || v.wreck || v.done_scene() || v.done() {
                    continue;
                }
                let (p, d) = v.pose();
                let t = (p.0.floor() as i32, p.1.floor() as i32);
                let dir = if d.0.abs() >= d.1.abs() {
                    (d.0.signum() as i32, 0)
                } else {
                    (0, d.1.signum() as i32)
                };
                let in_junction = self.lane_count(t) > 2;
                if let Some(&(ed, dist, open)) = path.get(&t) {
                    let _ = open;
                    // A car about to pull out of a drive or a bay onto the
                    // siren's street waits there.
                    if dist <= YIELD_AHEAD + 2.0 && (v.person.is_some() || v.slot.is_some()) && v.travelled < 1.1 {
                        verdict[i] = 3;
                        continue;
                    }
                    if dist <= YIELD_AHEAD && !in_junction && (dir == ed || dir == (-ed.0, -ed.1)) {
                        verdict[i] = 1;
                        continue;
                    }
                    // In the box across the siren's way: drive on out of it.
                    continue;
                }
                // About to cross the siren's path at a junction: hold (not a
                // body already let into the meeting place: it drives out).
                let hl = v.kind.length() * 0.5;
                if let Some(p) = &v.jn.pass {
                    if v.jn.granted && v.travelled + hl >= p.enter - 0.3 {
                        continue;
                    }
                }
                let mut s = 0.1f32;
                while s <= 2.6 {
                    let t2 = v.tile_at(v.travelled + hl + s);
                    if t2 != t && self.lane_count(t2) > 2 {
                        if let Some(&(ed, dist, _)) = path.get(&t2) {
                            let d2 = v.dir_at(v.travelled + hl + s);
                            let d2 = (d2.0.round() as i32, d2.1.round() as i32);
                            if dist <= HOLD_AHEAD && d2 != ed {
                                verdict[i] = 2;
                            }
                        }
                        break;
                    }
                    s += 0.2;
                }
            }
        }
        // B247: where across the road each siren goes (`em.centre`): down the
        // middle (1) where that is clear, else its own lane (0), else the far
        // side (2), whichever leaves it its own width past every body over the
        // next few tiles. A siren held in the middle by an oncoming truck that
        // could not pull over (it was in a junction) and the truck held by the
        // siren stood head on until the 600 s release; one stopped behind a
        // wreck in its lane waited for the tow truck. When nothing is clear it
        // keeps where it is and the siren cap stops it short. (Below 0 is its
        // own kerb, `lane_off_now`.)
        let lateral: Vec<Option<f32>> = if any && on {
            self.traffic
                .vehicles
                .iter()
                .enumerate()
                .map(|(i, v)| {
                    if !v.siren_on() || v.done() {
                        return None;
                    }
                    // (its own kerb too: a truck that could not pull over and
                    // a siren in its own lane still touch on a one-tile street)
                    let base = v.kind.lane_offset();
                    let kerb = if base > 0.0 { 1.0 - kerb_offset(v.kind) / base } else { 0.0 };
                    // ... and when nothing ahead is clear and it has stopped,
                    // the place where it stands clear of the others (and of
                    // what is just ahead), in to its kerb first, so whoever
                    // it is facing in a junction can get by.
                    self.siren_lateral(i, &[1.0, 0.0, kerb, 1.5, 2.0], 2.6)
                        .or_else(|| if v.vel < 0.05 { self.siren_lateral(i, &[kerb, 0.0, 1.0], 0.4) } else { None })
                        // (B256: nor into the way of somebody who could not stop
                        // short of it: one standing slid in front of a van.)
                        .filter(|&c| v.vel >= 0.3 || self.slide_clear(i, c))
                })
                .collect()
        } else {
            vec![None; n]
        };
        // B247: and anybody else held up behind a wreck or a unit standing at
        // its scene goes round it on the far side when that side is clear
        // (2), and back into its lane (0) once its own lane is clear again.
        // A crash in one lane and a police car parked at its scene in the
        // other closed the street: the queues on both sides, the tow truck
        // among them, stood until the scene timed out.
        let passing: Vec<Option<f32>> = (0..n)
            .map(|i| {
                let v = &self.traffic.vehicles[i];
                if v.siren_on() || v.wreck || v.done() || v.done_scene() || v.slot.is_some() && v.travelled < 1.1 {
                    return None;
                }
                if v.em.centre > 0.0 {
                    // (still round while its own lane ahead is blocked: the
                    // lateral test leaves out a body it touches, so a car
                    // that had come to rest against the unit in front of it
                    // was called back into its lane at once, for good)
                    if let Some(c) = self.pass_lateral(i) {
                        // (B256: out only clear of who is coming, a siren
                        // passing it above all.)
                        return Some(if self.slide_clear(i, c) { c } else { v.em.centre });
                    }
                    // (B256: and back only when nobody is on the ground it
                    // crosses: a taxi swung back into a siren coming the
                    // other way.)
                    return self
                        .siren_lateral(i, &[0.0], 1.4)
                        .filter(|&c| self.sweep_clear(i, c))
                        .or_else(|| self.siren_lateral(i, &[2.0], 1.4))
                        .or(Some(v.em.centre));
                }
                if v.jn.why == 2 && v.vel < 0.05 && v.held > 2.0 && self.lane_count(v.tile()) <= 2 {
                    return self.pass_lateral(i).filter(|&c| self.slide_clear(i, c));
                }
                None
            })
            .collect();
        let mut started = 0u32;
        let in_box: Vec<bool> = if any {
            self.traffic.vehicles.iter().map(|v| self.lane_count(v.tile()) > 2).collect()
        } else {
            vec![false; n]
        };
        for (i, v) in self.traffic.vehicles.iter_mut().enumerate() {
            if v.done_scene() && !v.wreck {
                // On scene: off the middle of the road, in to the kerb.
                v.em.centre = (v.em.centre - BACK_RATE * dt).max(0.0);
                if v.em.centre <= 0.0 {
                    v.em.kerb = (v.em.kerb + PULL_RATE * dt).min(1.0);
                }
                v.em.give = 0.0;
                continue;
            }
            if v.siren_on() && on {
                let want = lateral[i].unwrap_or(v.em.centre);
                v.em.centre = if v.em.centre < want {
                    (v.em.centre + PULL_RATE * dt).min(want)
                } else {
                    (v.em.centre - PULL_RATE * dt).max(want)
                };
                v.em.kerb = (v.em.kerb - BACK_RATE * dt).max(0.0);
                v.em.give = 0.0;
                v.em.mode = 0;
                continue;
            }
            match passing[i] {
                Some(want) if want > v.em.centre => v.em.centre = (v.em.centre + PULL_RATE * dt).min(want),
                Some(want) => v.em.centre = (v.em.centre - PULL_RATE * dt).max(want),
                None if v.em.centre > 1.0 => {}
                None => v.em.centre = (v.em.centre - BACK_RATE * dt).max(0.0),
            }
            if v.em.rest > 0.0 {
                v.em.rest -= dt;
                verdict[i] = 0;
            }
            // In a junction nobody gives way (it drives out of the box), so the
            // pull to the kerb is let go at once there.
            if verdict[i] == 0 && v.em.give > 0.0 && in_box[i] {
                v.em.give = 0.0;
                v.em.mode = 0;
            }
            if v.em.give > 0.0 {
                v.em.waited += dt;
                if v.em.waited > PATIENCE {
                    v.em.rest = REST;
                    v.em.give = 0.0;
                    v.em.mode = 0;
                    verdict[i] = 0;
                }
            } else {
                v.em.waited = 0.0;
            }
            if verdict[i] != 0 {
                if v.em.give <= 0.0 {
                    started += 1;
                }
                // A hold that turns into a pull-over (the siren turned into
                // this street) takes the stronger one.
                v.em.mode = if v.em.give > 0.0 { v.em.mode.min(verdict[i]).max(1) } else { verdict[i] };
                if verdict[i] == 1 || verdict[i] == 3 {
                    v.em.mode = verdict[i];
                }
                v.em.give = GIVE_HOLD;
                v.em.yielded = true;
            } else if v.em.give > 0.0 {
                v.em.give -= dt;
                if v.em.give <= 0.0 {
                    v.em.give = 0.0;
                    v.em.mode = 0;
                }
            }
            if v.em.give > 0.0 && v.em.mode == 1 {
                v.em.kerb = (v.em.kerb + PULL_RATE * dt).min(1.0);
            } else if v.em.rest <= 0.0 {
                // (a driver who has given up on a stuck siren stays in at the
                // kerb: pulling back out could put it alongside the siren)
                v.em.kerb = (v.em.kerb - BACK_RATE * dt).max(0.0);
            }
        }
        self.traffic.em.yields += started;
    }

    /// B247: the first of `cands` (`em.centre`: the middle 1, its own lane 0,
    /// its own kerb below 0, the far side 2) where vehicle `i`'s body, run on `reach` tiles, keeps
    /// clear of every other body near it (one it already touches aside), and,
    /// on the far side, its route runs straight on that far (no junction or
    /// corner to swing through). `None` when none is.
    fn siren_lateral(&self, i: usize, cands: &[f32], reach: f32) -> Option<f32> {
        let v = &self.traffic.vehicles[i];
        let (p, d) = v.pose();
        let now = v.footprint();
        let bodies: Vec<crate::collide::Aabb> = self
            .traffic
            .vehicles
            .iter()
            .enumerate()
            .filter(|(j, w)| {
                let q = w.pose().0;
                // Near (behind it too: a move across the road can swing it
                // into a car pulled over just behind).
                let _ = d;
                *j != i && (q.0 - p.0).abs() < 4.0 && (q.1 - p.1).abs() < 4.0
            })
            .map(|(_, w)| w.footprint())
            .filter(|b| !b.overlaps(&now))
            .collect();
        let left = crate::avoid::route_len(v) - v.travelled;
        let reach = left.min(reach);
        let straight = {
            let d0 = v.dir_at(v.travelled);
            let mut ok = true;
            let mut s = 0.0f32;
            while s <= reach + 0.6 {
                let d = v.dir_at(v.travelled + s);
                if (d.0 - d0.0).abs() + (d.1 - d0.1).abs() > 0.1 || self.lane_count(v.tile_at(v.travelled + s)) > 2 {
                    ok = false;
                    break;
                }
                s += 0.2;
            }
            ok
        };
        let mut probe = v.clone();
        for &c in cands {
            if c > 1.0 && !straight && !v.siren_on() {
                continue;
            }
            probe.em.centre = c;
            let mut s = 0.0f32;
            let mut clear = true;
            while s <= reach {
                let mut q = probe.footprint_at(v.travelled + s, 0.0).0;
                // (B307: with the room `siren_cap` keeps in a turn, so the
                // siren swings wide of a body at the kerb rather than being
                // held short of it for good)
                if v.siren_on() && probe.pose_ex(v.travelled + s).2 {
                    q.x0 -= TURN_MARGIN;
                    q.y0 -= TURN_MARGIN;
                    q.x1 += TURN_MARGIN;
                    q.y1 += TURN_MARGIN;
                }
                if bodies.iter().any(|b| q.overlaps(b)) {
                    clear = false;
                    break;
                }
                s += 0.2;
            }
            if clear {
                return Some(c);
            }
        }
        None
    }

    /// B256: may vehicle `i`, standing, slide across the road to `to`
    /// (`em.centre`) with no moving body too near to stop short of it?
    fn slide_clear(&self, i: usize, to: f32) -> bool {
        let v = &self.traffic.vehicles[i];
        let p = v.pose().0;
        let now = v.footprint();
        let coming: Vec<crate::collide::Aabb> = self
            .traffic
            .vehicles
            .iter()
            .enumerate()
            .filter(|(j, w)| {
                let q = w.pose().0;
                *j != i && w.vel > 0.05 && (q.0 - p.0).abs() < 4.0 && (q.1 - p.1).abs() < 4.0
            })
            .filter(|(_, w)| !w.footprint().overlaps(&now))
            .map(|(_, w)| {
                let (d, r) = (w.pose().1, w.vel * w.vel / (2.0 * 0.9) + 0.1);
                let mut b = w.footprint();
                b.x0 += (d.0 * r).min(0.0);
                b.x1 += (d.0 * r).max(0.0);
                b.y0 += (d.1 * r).min(0.0);
                b.y1 += (d.1 * r).max(0.0);
                b
            })
            .collect();
        let mut probe = v.clone();
        (1..=8).all(|k| {
            probe.em.centre = v.em.centre + (to - v.em.centre) * k as f32 / 8.0;
            let q = probe.footprint();
            !coming.iter().any(|b| q.overlaps(b))
        })
    }

    /// B256: can vehicle `i` move across the road to `to` (`em.centre`) without
    /// its body, here or over its next half tile, meeting another on the way?
    fn sweep_clear(&self, i: usize, to: f32) -> bool {
        let v = &self.traffic.vehicles[i];
        let p = v.pose().0;
        let now = v.footprint();
        let bodies: Vec<crate::collide::Aabb> = self
            .traffic
            .vehicles
            .iter()
            .enumerate()
            .filter(|(j, w)| {
                let q = w.pose().0;
                *j != i && (q.0 - p.0).abs() < 2.5 && (q.1 - p.1).abs() < 2.5
            })
            .map(|(_, w)| w.footprint())
            .filter(|b| !b.overlaps(&now))
            .collect();
        if !self.slide_clear(i, to) {
            return false;
        }
        let mut probe = v.clone();
        for k in 1..=8 {
            probe.em.centre = v.em.centre + (to - v.em.centre) * k as f32 / 8.0;
            for s in [0.0f32, 0.25, 0.5] {
                let q = probe.footprint_at(v.travelled + s, 0.0).0;
                if bodies.iter().any(|b| q.overlaps(b)) {
                    return false;
                }
            }
        }
        true
    }

    /// B247: may vehicle `i`, stopped behind something standing in its lane,
    /// go round it on the far side? Its own lane is blocked from just ahead
    /// and clear again (for its own length) a little further on; the far side
    /// must be clear, on a straight stretch, all the way to there. `Some(2)`
    /// when it is.
    fn pass_lateral(&self, i: usize) -> Option<f32> {
        // B247: how far on it looks for its lane to clear (a unit parked a
        // few tiles short of a crash and the wreck itself: 5.6 tiles).
        const PASS_REACH: f32 = 7.0;
        let v = &self.traffic.vehicles[i];
        let (p, d) = v.pose();
        let now = v.footprint();
        let bodies: Vec<(crate::collide::Aabb, bool, bool)> = self
            .traffic
            .vehicles
            .iter()
            .enumerate()
            .filter(|(j, w)| {
                let q = w.pose().0;
                *j != i && (q.0 - p.0).abs() < 6.0 && (q.1 - p.1).abs() < 6.0 && (q.0 - p.0) * d.0 + (q.1 - p.1) * d.1 > -0.2
            })
            .map(|(_, w)| {
                let q = w.pose().0;
                (w.footprint(), (w.wreck || w.done_scene() || w.em.unit != 0 && w.scene) && w.vel < 0.05, (q.0 - p.0) * d.0 + (q.1 - p.1) * d.1 > 0.05)
            })
            .collect();
        let bodies_all: Vec<crate::collide::Aabb> = bodies.iter().map(|b| b.0).collect();
        // (its own lane: only what is ahead of it; two units returning from
        // one scene stood on the very same spot and each took the other for
        // the queue in front)
        let ahead: Vec<(crate::collide::Aabb, bool)> = bodies.iter().filter(|b| b.2).map(|b| (b.0, b.1)).collect();
        let ahead_all: Vec<crate::collide::Aabb> = ahead.iter().map(|b| b.0).collect();
        // B247: a body this one already touches still closes its own lane
        // (a unit that pulled in to the kerb at its scene came to rest on the
        // queue's first car, which then never saw its lane as blocked); only
        // the far-side test leaves out what it touches now.
        let far_bodies: Vec<crate::collide::Aabb> = bodies_all.iter().copied().filter(|b| !b.overlaps(&now)).collect();
        let len = v.kind.length();
        let left = crate::avoid::route_len(v) - v.travelled;
        let (mut own, mut far) = (v.clone(), v.clone());
        own.em.centre = 0.0;
        far.em.centre = 2.0;
        let hit = |w: &crate::traffic::Vehicle, s: f32, set: &[crate::collide::Aabb]| {
            let q = w.footprint_at(v.travelled + s, 0.0).0;
            set.iter().any(|b| q.overlaps(b))
        };
        let d0 = v.dir_at(v.travelled);
        let mut s = 0.0f32;
        let (mut seen, mut clear_run) = (false, 0.0f32);
        while s <= left.min(PASS_REACH) {
            let dd = v.dir_at(v.travelled + s);
            if (dd.0 - d0.0).abs() + (dd.1 - d0.1).abs() > 0.1 || self.lane_count(v.tile_at(v.travelled + s)) > 2 {
                return None; // a corner or a junction before it is past
            }
            if hit(&far, s, &far_bodies) {
                return None;
            }
            if hit(&own, s, &ahead_all) {
                // Only round a wreck or a unit stopped at (or for) its scene: the
                // first body in its lane must be one (behind an ordinary
                // queue it waits its turn; swinging out past every queue
                // halved the town's trips, every_vehicle_style test).
                if !seen {
                    let q = own.footprint_at(v.travelled + s, 0.0).0;
                    if !ahead.iter().any(|b| b.1 && q.overlaps(&b.0)) {
                        return None;
                    }
                }
                seen = true;
                clear_run = 0.0;
            } else if seen {
                clear_run += 0.2;
                if clear_run >= len + 0.3 {
                    return Some(2.0);
                }
            }
            s += 0.2;
        }
        None
    }

    /// The speed cap for a vehicle giving way: stop at the kerb where it is (or
    /// at the junction mouth for a hold), never inside a junction — one that
    /// is too close to stop short of is driven through first.
    pub(crate) fn yield_cap(&self, v: &Vehicle) -> Option<f32> {
        if v.em.give <= 0.0 || v.em.mode == 0 {
            return None;
        }
        if v.em.mode == 3 {
            return (v.travelled < 1.1).then_some(0.0);
        }
        let hl = v.kind.length() * 0.5;
        let here = v.tile_at(v.travelled);
        if self.lane_count(here) > 2 {
            return None; // out of the box first
        }
        // Nor in a meeting place it has been let into.
        if let Some(p) = &v.jn.pass {
            if v.jn.granted && v.travelled + hl >= p.enter - 0.05 && v.travelled - hl <= p.exit {
                return None;
            }
        }
        // Not just out of a junction either: whoever follows it out of the
        // box needs the room behind it (it stops a car's length on).
        if v.em.mode == 1 {
            let mut s = 0.0f32;
            while s <= hl + 1.3 {
                let t = v.tile_at((v.travelled - s).max(0.0));
                if t != here && self.lane_count(t) > 2 {
                    return Some(v.vel.max(0.6).min(v.kind.speed()));
                }
                if v.travelled - s <= 0.0 {
                    break;
                }
                s += 0.2;
            }
        }
        let stop = v.vel * v.vel / (2.0 * 1.15) + 0.05;
        // The nearest junction ahead of the nose.
        let mut gap = f32::INFINITY;
        let mut s = 0.0f32;
        while s <= 3.0 {
            let t = v.tile_at(v.travelled + hl + s);
            if t != here && self.lane_count(t) > 2 {
                gap = s;
                break;
            }
            s += 0.1;
        }
        if gap < stop {
            return None; // too close to stop short: go on through
        }
        match v.em.mode {
            // Pull over and stop: the ramp brings it to rest within `stop`,
            // short of the junction.
            1 => Some(0.0),
            _ => gap.is_finite().then(|| crate::avoid::cap_for((gap - 0.06).max(0.0), v.vel, 0.0)),
        }
    }

    /// B150: a siren passes the traffic down the middle of the road, so the
    /// following plan (which waits only for what is in front, in the same
    /// flow) is not enough: it must not slide alongside a body that has not
    /// got in to the kerb yet. The fastest it may go that keeps its own
    /// footprint off every other body over its stopping distance.
    pub(crate) fn siren_cap(&self, i: usize, sirens: &[usize]) -> Option<f32> {
        if sirens.is_empty() || self.traffic.em.yield_off {
            return None;
        }
        let v = &self.traffic.vehicles[i];
        if v.wreck || v.done_scene() {
            return None;
        }
        let p = v.pose().0;
        // A siren keeps off everybody; everybody keeps off a siren (they meet
        // it in its lane down the middle, which the ordinary rules do not see:
        // oncoming and turning traffic is not "in front").
        // (B256: a body coming the other way, or across, needs its own stopping distance out
        // of the same gap: each of a siren and an oncoming truck kept off the
        // other as if it stood still, and braking they met in the middle.)
        let own_dir = v.pose().1;
        let swept = |w: &crate::traffic::Vehicle| {
            let now = w.footprint();
            let d = w.pose().1;
            if w.vel < 0.05 || d.0 * own_dir.0 + d.1 * own_dir.1 > 0.5 {
                return (now, now);
            }
            let r = w.vel * w.vel / (2.0 * 0.9);
            let mut b = now;
            b.x0 += (d.0 * r).min(0.0);
            b.x1 += (d.0 * r).max(0.0);
            b.y0 += (d.1 * r).min(0.0);
            b.y1 += (d.1 * r).max(0.0);
            (now, b)
        };
        let near: Vec<(crate::collide::Aabb, crate::collide::Aabb)> = if v.siren_on() {
            self.traffic
                .vehicles
                .iter()
                .enumerate()
                .filter(|(j, w)| {
                    let q = w.pose().0;
                    *j != i && (q.0 - p.0).abs() < 4.0 && (q.1 - p.1).abs() < 4.0
                })
                .map(|(_, w)| swept(w))
                .collect()
        } else {
            sirens
                .iter()
                .filter(|&&j| j != i)
                .map(|&j| &self.traffic.vehicles[j])
                .filter(|w| {
                    let (q, d) = w.pose();
                    // B247: not a siren it is in front of (along the siren's
                    // own way): that one waits for it, so it clears out first
                    // (a truck turning out of a junction ahead of a siren and
                    // the siren stood waiting for each other).
                    // (Only one not meeting it head on.)
                    let dv = v.pose().1;
                    let in_front = (p.0 - q.0) * d.0 + (p.1 - q.1) * d.1 > 0.1 && dv.0 * d.0 + dv.1 * d.1 > -0.5;
                    (q.0 - p.0).abs() < 4.0 && (q.1 - p.1).abs() < 4.0 && !in_front
                })
                .map(swept)
                .collect()
        };
        if near.is_empty() {
            return None;
        }
        let now = v.footprint();
        let reach = (v.vel * v.vel / (2.0 * 0.9) + 0.6).min(4.0);
        // How far two boxes overlap (their shallower axis), 0 apart.
        let depth = |a: &crate::collide::Aabb, b: &crate::collide::Aabb| {
            ((a.x1.min(b.x1) - a.x0.max(b.x0)).min(a.y1.min(b.y1) - a.y0.max(b.y0))).max(0.0)
        };
        // (what it touches where it stands, in the same box it looks ahead with)
        let now_seen = now;
        let mut s = 0.1f32;
        while s <= reach {
            // (B307: in a turn a siren keeps a little more room: its box flips
            // from along one street to along the other there, and it went
            // 0.05-0.06 tile into a truck at the kerb of the street it turned
            // into; the swept square, tried first, held it at every corner)
            let mut q = v.footprint_at(v.travelled + s, 0.0).0;
            if v.siren_on() && v.pose_ex(v.travelled + s).2 {
                q.x0 -= TURN_MARGIN;
                q.y0 -= TURN_MARGIN;
                q.x1 += TURN_MARGIN;
                q.y1 += TURN_MARGIN;
            }
            // (one it already touches does not hold it while it drives clear
            // of it; B307: but it may not drive on deeper into it: a siren
            // turning down the middle went on into a truck at the kerb of the
            // street it turned into)
            if near.iter().any(|(w, b)| q.overlaps(b) && (!now_seen.overlaps(w) || depth(&q, w) > depth(&now_seen, w) + 1e-4)) {
                return Some(crate::avoid::cap_for((s - 0.1).max(0.0), v.vel, 0.0));
            }
            s += 0.1;
        }
        None
    }

    /// B273 r4: one out on the far side to get by (no siren on) is back in its
    /// own lane before a junction, and keeps its body off everybody's over its
    /// stopping distance (the following plan does not see a car that faces it).
    /// Without this it carried the far side into the junction, up the next
    /// street and through the cars standing there.
    pub(crate) fn far_side_cap(&self, i: usize) -> Option<f32> {
        let v = &self.traffic.vehicles[i];
        if v.em.centre <= 0.3 || v.siren_on() || v.wreck || v.done_scene() || v.done() {
            return None;
        }
        let hl = v.kind.length() * 0.5;
        let reach = (v.vel * v.vel / (2.0 * 0.9) + 0.6).min(4.0);
        let in_box = self.lane_count(v.tile()) > 2;
        let mut cap: Option<f32> = None;
        let mut s = 0.0f32;
        while s <= reach && !in_box {
            if self.lane_count(v.tile_at(v.travelled + hl + s)) > 2 {
                cap = Some(crate::avoid::cap_for((s - 0.1).max(0.0), v.vel, 0.0));
                break;
            }
            s += 0.1;
        }
        let p = v.pose().0;
        let near: Vec<crate::collide::Aabb> = self
            .traffic
            .vehicles
            .iter()
            .enumerate()
            .filter(|(j, w)| {
                let q = w.pose().0;
                *j != i && (q.0 - p.0).abs() < 4.0 && (q.1 - p.1).abs() < 4.0
            })
            .map(|(_, w)| w.footprint())
            .collect();
        let now = v.footprint();
        let mut s = 0.1f32;
        while s <= reach {
            let q = v.footprint_at(v.travelled + s, 0.0).0;
            if near.iter().any(|b| q.overlaps(b) && !now.overlaps(b)) {
                let c = crate::avoid::cap_for((s - 0.1).max(0.0), v.vel, 0.0);
                return Some(cap.map_or(c, |k| k.min(c)));
            }
            s += 0.1;
        }
        cap
    }

    /// B150: lights on a siren's path turn green for its approach.
    pub(crate) fn preempt_signals(&mut self) {
        self.traffic.em.preempted.clear();
        if self.traffic.em.yield_off || self.streetworks.lights.is_empty() {
            return;
        }
        let now = self.live_clock();
        let mut want: Vec<((i32, i32), u8)> = Vec::new();
        for v in &self.traffic.vehicles {
            if !v.siren_on() || v.done() {
                continue;
            }
            let hl = v.kind.length() * 0.5;
            let mut s = 0.0f32;
            while s <= 10.0 {
                let t = v.tile_at(v.travelled + hl + s);
                if self.streetworks.lights.contains(&t) {
                    let d = v.dir_at((v.travelled + hl + s - 0.4).max(0.0));
                    let axis = if d.0.abs() > 0.5 { 0 } else { 1 };
                    want.push((t, axis));
                    break;
                }
                s += 0.25;
            }
        }
        for (t, axis) in want {
            self.traffic.em.preempted.push(t);
            let cur = self.traffic.signals.get(&t).cloned();
            let st = match cur {
                Some(mut st) if st.axis == axis => {
                    st.until = st.until.max(now + 8.0);
                    st
                }
                _ => crate::junction::SignalState { axis, start: now + 1.0, until: now + 12.0 },
            };
            self.traffic.signals.insert(t, st);
        }
    }
}

// -----------------------------------------------------------------------
// Stage 2: what stands at the scene (B150 items 3-5)
// -----------------------------------------------------------------------

/// Where a scene sits: the street's axis at the call's tile, and which side of
/// the centre line the response works on. Fixed when the first unit arrives,
/// so the cordon does not creep about while the incident runs.
#[derive(Clone, Copy, Debug)]
pub struct SceneFrame {
    pub site: (i32, i32),
    /// Unit vector along the street (the way the crews came in).
    pub along: (f32, f32),
    /// +1 / -1: which side of the centre line the crews work on.
    pub side: f32,
    /// How far along the street the scene's middle sits from the site tile's
    /// centre (a crash: the middle of the wrecks).
    pub a0: f32,
    /// The cordon's two ends, (along) from the middle: at least
    /// [`CORDON_HALF`] each way, widened to take in every unit parked on the
    /// scene so no unit stands across the tape (widened only while the
    /// response works, never narrowed, so it does not creep).
    pub ends: (f32, f32),
    /// Where the ambulance stopped (along) and which way from it the patient
    /// lies (+1 / -1), fixed when it parks, so the trolley's walk does not
    /// jump about as the cordon widens or the ambulance settles.
    pub amb: Option<(f32, f32)>,
    /// How far the plain street runs each way from the scene's middle
    /// (along): apart from a unit standing beyond (`road`), the cordon never
    /// reaches past it into a junction, off the
    /// end of the road or onto the grass where the street turns.
    pub reach: (f32, f32),
    /// How far the road itself runs each way, junctions and all: the cordon
    /// goes past `reach` to here only for a unit standing there.
    pub road: (f32, f32),
}

impl SceneFrame {
    /// The world point `a` tiles along the street from the site's centre and
    /// `o` tiles across it on the crews' side (positive `o` towards them).
    pub fn at(&self, a: f32, o: f32) -> (f32, f32) {
        let c = (self.site.0 as f32 + 0.5, self.site.1 as f32 + 0.5);
        let v = (-self.along.1, self.along.0);
        let o = o * self.side;
        let a = a + self.a0;
        (
            c.0 + self.along.0 * a + v.0 * o,
            c.1 + self.along.1 * a + v.1 * o,
        )
    }

    /// (along, across) in tiles of a world point — for a vehicle that parked
    /// away from the tile the call gave.
    pub fn local(&self, p: (f32, f32)) -> (f32, f32) {
        let c = (self.site.0 as f32 + 0.5, self.site.1 as f32 + 0.5);
        let v = (-self.along.1, self.along.0);
        let d = (p.0 - c.0, p.1 - c.1);
        (
            d.0 * self.along.0 + d.1 * self.along.1 - self.a0,
            (d.0 * v.0 + d.1 * v.1) * self.side,
        )
    }

    /// A frame on a tile with nothing yet known about the crews.
    pub fn plain(site: (i32, i32), along: (f32, f32), side: f32) -> Self {
        SceneFrame { site, along, side, a0: 0.0, ends: (-CORDON_HALF, CORDON_HALF), amb: None, reach: (-CORDON_MAX, CORDON_MAX), road: (-CORDON_MAX, CORDON_MAX) }
    }
}

/// The cordon's least half-length along the street, tiles. Long enough that
/// the crews, the trolley and the units all fit inside it in a row along the
/// pavement instead of on top of each other (D182: nothing overlapping).
pub const CORDON_HALF: f32 = 2.2;
/// The furthest a cordon's end reaches to take in a unit parked short.
const CORDON_MAX: f32 = 3.4;
/// Across the street (tiles from the centre line, towards the crews' kerb):
/// the closed lane's inner edge, where the road-side cones stand (a passing
/// car's inner edge is at 0.10), and the pavement
/// where the crews work and the end tape is tied off.
const O_ROAD: f32 = 0.04;
const O_WALK: f32 = 0.45;
/// The row the crews stand and walk in: the kerb side of the pavement, clear
/// of the units (their kerb side is at about 0.33) and of the tape (only at
/// the two ends).
const O_CREW: f32 = 0.42;
/// The least gap between two figures, tiles (a figure is about 0.2 across).
const FIGURE_GAP: f32 = 0.42;

/// The cones, as (along as a fraction of the way from the near end to the far
/// end, across): five down the closed lane's inner edge, and one on the
/// pavement at each end where the tape is tied off. The tape is strung only across the two ends (`TAPE`), where nobody
/// stands — never down the long sides, where it would cut across the crews
/// and the units in the picture.
const CONES: [(f32, f32); 7] = [
    (0.0, O_ROAD),
    (0.25, O_ROAD),
    (0.5, O_ROAD),
    (0.75, O_ROAD),
    (1.0, O_ROAD),
    (0.0, O_WALK),
    (1.0, O_WALK),
];

/// The tape (indices into [`CONES`]): across each end, lane to pavement.
const TAPE: [(usize, usize); 2] = [(0, 5), (4, 6)];

/// The warning flares, out ahead of each end on the closed lane (tiles beyond
/// the end).
const FLARE_OUT: f32 = 0.9;

/// Shattered glass on the road at a crash, in (along, across).
const GLASS: [(f32, f32); 7] = [
    (-0.75, 0.14),
    (-0.45, 0.31),
    (-0.15, 0.10),
    (0.2, 0.30),
    (0.5, 0.12),
    (0.78, 0.30),
    (1.0, 0.16),
];

/// How long the aftermath lasts at the very least: the tape coming down, the
/// sweeper going over the glass and the traffic starting again are part of the
/// story, not a state to step past in one frame.
const MIN_CLEANUP: f64 = 26.0;

impl Sim {
    /// What stands at every open scene right now, plus the town's memorials:
    /// the one list the renderer draws (`transitview::emergency`).
    pub fn scene_items(&self) -> Vec<SceneItem> {
        let mut out = Vec::new();
        self.scene_items_into(&mut out);
        out
    }

    /// The same, into a caller-owned vector (the wallpaper calls it a frame).
    pub fn scene_items_into(&self, out: &mut Vec<SceneItem>) {
        for inc in &self.traffic.em.open {
            self.one_scene(inc, out);
        }
        for m in &self.traffic.em.memorials {
            out.push(SceneItem::new(ItemKind::Memorial, m.at, (1.0, 0.0), m.kind as f32));
        }
    }

    /// The memorials the town has kept (saved with it).
    pub fn memorials(&self) -> &[Memorial] {
        &self.traffic.em.memorials
    }

    /// After the worst — more than one person died at one place — the town
    /// keeps it: a small plaque or a bench on the pavement by the scene
    /// (stage 2, item 4). Permanent, so it is saved with the town.
    fn leave_memorial(&mut self, inc: &Incident) {
        // The worst: more than one dead at one place, or any major disaster
        // (D184: memorials after the worst).
        let worst = inc.casualties.deceased >= 2 || inc.severity == Severity::Major;
        if !worst || self.traffic.em.memorials.len() >= 48 {
            return;
        }
        let f = inc
            .frame
            .unwrap_or_else(|| SceneFrame::plain(inc.site, (1.0, 0.0), 1.0));
        let at = f.at(0.9, O_WALK);
        let taken = self
            .traffic
            .em
            .memorials
            .iter()
            .any(|m| (m.at.0 - at.0).abs() < 1.5 && (m.at.1 - at.1).abs() < 1.5);
        if taken {
            return;
        }
        // A fire keeps a bench to sit at; anything else a plaque on a post.
        let kind = if inc.kind == IncidentKind::Fire { 1 } else { 0 };
        let year = 2026 + (self.time / (365.25 * 86_400.0)) as i32;
        self.traffic.em.memorials.push(Memorial { at, kind, street: inc.street.clone(), year });
    }

    /// What stands at incident `id` right now (tests, the shot tools).
    pub fn scene_view(&self, id: u32) -> Option<SceneView> {
        let inc = self.traffic.em.open.iter().find(|i| i.id == id)?;
        let mut items = Vec::new();
        self.one_scene(inc, &mut items);
        Some(SceneView {
            id: inc.id,
            kind: inc.kind,
            state: inc.state,
            site: inc.site,
            street: inc.street.clone(),
            casualties: inc.casualties,
            loaded: inc.state >= IncidentState::Resolution && inc.casualties.injured + inc.casualties.deceased > 0,
            cleared: items.is_empty(),
            items,
        })
    }

    /// Where the crews stand: the street's axis at the site and the side they
    /// parked on, read off the first unit that has arrived.
    fn scene_frame_of(&self, inc: &Incident) -> SceneFrame {
        let site = inc.site;
        let mut here: Vec<&Vehicle> = Vec::new();
        for u in &inc.units {
            if u.arrived.is_none() {
                continue;
            }
            if let Some(v) = self.traffic.vehicles.iter().find(|w| w.em.unit == u.id) {
                here.push(v);
            }
        }
        // The scene lies along the site's own street. Which way along it, and
        // which street where two meet, comes from the first unit there; but a
        // unit stopped part-way round a corner faces the side street, and a
        // cordon laid on its heading would cross the road it is meant to close.
        let l = |x: i32, y: i32| self.map.in_bounds(x, y) && self.map.at(x, y).kind.is_lane();
        let ew = l(site.0 - 1, site.1) && l(site.0 + 1, site.1);
        let ns = l(site.0, site.1 - 1) && l(site.0, site.1 + 1);
        let sgn = |d: f32| if d < 0.0 { -1.0f32 } else { 1.0 };
        let along = match (here.first().map(|v| v.pose().1), ew, ns) {
            (Some(d), true, false) => (sgn(d.0), 0.0),
            (Some(d), false, true) => (0.0, sgn(d.1)),
            (Some(d), _, _) if d.0.abs() >= d.1.abs() => (sgn(d.0), 0.0),
            (Some(d), _, _) => (0.0, sgn(d.1)),
            (None, false, true) => (0.0, 1.0),
            (None, _, _) => (1.0, 0.0),
        };
        let f = SceneFrame::plain(site, along, 1.0);
        // A crash: the scene is the wrecks — the cordon goes round them, on
        // their side of the street, centred on them, so the crashed cars are
        // inside it and clear of every cone, figure and tape run.
        if inc.kind == IncidentKind::Crash {
            let c = (site.0 as f32 + 0.5, site.1 as f32 + 0.5);
            let wrecks: Vec<(f32, f32)> = self
                .traffic
                .vehicles
                .iter()
                .filter(|v| v.wreck)
                .map(|v| v.pose().0)
                .filter(|p| (p.0 - c.0).abs() < 2.5 && (p.1 - c.1).abs() < 2.5)
                .map(|p| f.local(p))
                .collect();
            if !wrecks.is_empty() {
                let n = wrecks.len() as f32;
                let a0 = (wrecks.iter().map(|w| w.0).sum::<f32>() / n).clamp(-1.0, 1.0);
                let o = wrecks.iter().map(|w| w.1).sum::<f32>();
                let side = if o.abs() > 0.02 { o.signum() } else { 1.0 };
                return self.fit_to_street(SceneFrame { site, along, side, a0, ends: (-CORDON_HALF, CORDON_HALF), amb: None, reach: (-CORDON_MAX, CORDON_MAX), road: (-CORDON_MAX, CORDON_MAX) });
            }
        }
        let mut side = 0.0f32;
        for v in &here {
            side += f.local(v.pose().0).1;
        }
        let side = if side.abs() > 0.05 { side.signum() } else { 1.0 };
        self.fit_to_street(SceneFrame::plain(site, along, side))
    }

    /// Measure how far the plain street runs each way from the site along
    /// the frame's axis (lane tiles with no side street off them), and keep
    /// the cordon inside it.
    fn fit_to_street(&self, mut f: SceneFrame) -> SceneFrame {
        let d = (f.along.0.round() as i32, f.along.1.round() as i32);
        let lane = |x: i32, y: i32| self.map.in_bounds(x, y) && self.map.at(x, y).kind.is_lane();
        let plain = |t: (i32, i32)| {
            // A junction has lanes off it to the side.
            lane(t.0, t.1) && !(lane(t.0 + d.1, t.1 + d.0) || lane(t.0 - d.1, t.1 - d.0))
        };
        let run = |sgn: i32, ok: &dyn Fn((i32, i32)) -> bool| -> f32 {
            let mut k = 0;
            while k < 4 {
                let t = (f.site.0 + d.0 * sgn * (k + 1), f.site.1 + d.1 * sgn * (k + 1));
                if !ok(t) {
                    break;
                }
                k += 1;
            }
            // To the far edge of the last tile, less a little.
            k as f32 + 0.4
        };
        // The plain street if it is long enough; on a short block the cordon
        // may close a junction's arm too (crews do), but never runs off the
        // road: at least 1.4 tiles each way where the road goes on.
        let each = |sgn: i32| {
            let p = run(sgn, &plain);
            let l = run(sgn, &|t: (i32, i32)| lane(t.0, t.1));
            p.max(l.min(1.4))
        };
        let (neg, pos) = (each(-1), each(1));
        // In the frame's own (along) terms, measured from the scene's middle.
        f.reach = ((-neg - f.a0).max(-CORDON_MAX), (pos - f.a0).min(CORDON_MAX));
        let all = |sgn: i32| run(sgn, &|t: (i32, i32)| lane(t.0, t.1));
        f.road = ((-all(-1) - f.a0).max(-CORDON_MAX).min(f.reach.0), (all(1) - f.a0).min(CORDON_MAX).max(f.reach.1));
        f.ends = (f.ends.0.max(f.reach.0), f.ends.1.min(f.reach.1));
        f
    }

    /// While the response works, widen each open scene's cordon to take in
    /// every unit that has parked on it (a unit stood across the end tape
    /// reads as the tangle the owner does not want, D182).
    fn widen_cordons(&mut self) {
        let mut wide: Vec<(usize, (f32, f32), Option<(f32, f32)>)> = Vec::new();
        for (k, inc) in self.traffic.em.open.iter().enumerate() {
            let Some(f) = inc.frame else { continue };
            if inc.state < IncidentState::OnSceneStaging || inc.state > IncidentState::Resolution {
                continue;
            }
            let mut ends = f.ends;
            for u in inc.units.iter().filter(|u| u.arrived.is_some()) {
                if let Some(v) = self.traffic.vehicles.iter().find(|v| v.em.unit == u.id) {
                    let (a, o) = f.local(v.pose().0);
                    // Only a unit on the crews' side of the street, near.
                    if o > -0.05 && a.abs() < CORDON_MAX {
                        ends.0 = ends.0.min((a - 0.6).max(f.road.0));
                        ends.1 = ends.1.max((a + 0.6).min(f.road.1));
                    }
                }
            }
            // The ambulance's place, once it has stopped (the trolley's walk
            // is laid out from it, on whichever side has more room).
            let mut amb = f.amb;
            if amb.is_none() {
                let stopped = inc
                    .units
                    .iter()
                    .filter(|u| u.role == 1 && u.arrived.is_some())
                    .find_map(|u| self.traffic.vehicles.iter().find(|v| v.em.unit == u.id && v.vel.abs() < 0.02));
                if let Some(v) = stopped {
                    let (lo, hi) = (ends.0 + 0.35, ends.1 - 0.35);
                    let a = f.local(v.pose().0).0.clamp(lo, hi);
                    let dirn = if hi - a >= a - lo { 1.0 } else { -1.0 };
                    amb = Some((a, dirn));
                }
            }
            if ends != f.ends || amb != f.amb {
                wide.push((k, ends, amb));
            }
        }
        for (k, ends, amb) in wide {
            if let Some(f) = self.traffic.em.open[k].frame.as_mut() {
                f.ends = ends;
                f.amb = amb;
            }
        }
    }

    /// B150 (the owner's B150 note: parked units "angled to shield it"): the
    /// heading to *draw* a vehicle with. A unit standing on its scene while
    /// the response works is turned about 30° nose-in towards the kerb, its
    /// tail out towards the traffic, the way crews fend a scene off; the
    /// sim's footprint is untouched (the angle is the picture only), and
    /// every other vehicle draws with its own heading.
    pub fn draw_heading(&self, v: &Vehicle) -> (f32, f32) {
        let (p, d) = v.pose();
        if v.em.unit == 0 || v.vel.abs() > 0.05 || v.wreck {
            return d;
        }
        let Some(inc) = self.traffic.em.open.iter().find(|i| i.units.iter().any(|u| u.id == v.em.unit && u.arrived.is_some())) else {
            return d;
        };
        if inc.state < IncidentState::OnSceneStaging || inc.state > IncidentState::Resolution {
            return d;
        }
        let Some(f) = inc.frame else { return d };
        let (a, o) = f.local(p);
        if o < 0.05 || a < f.ends.0 - 0.2 || a > f.ends.1 + 0.2 {
            return d;
        }
        // Towards the crews' kerb, in world terms.
        let kerb = (-f.along.1 * f.side, f.along.0 * f.side);
        let t = 0.577; // tan 30°
        let n = (d.0 + kerb.0 * t, d.1 + kerb.1 * t);
        let l = (n.0 * n.0 + n.1 * n.1).sqrt().max(1e-6);
        (n.0 / l, n.1 / l)
    }

    /// One incident's cordon, crews, patient and (in the aftermath) the
    /// sweeper, in world coordinates.
    fn one_scene(&self, inc: &Incident, out: &mut Vec<SceneItem>) {
        use IncidentState as S;
        let state = inc.state;
        if state < S::OnSceneStaging || state == S::Closed {
            return;
        }
        let Some(f) = inc.frame else { return };
        let since = (self.traffic.clock - inc.times[state as usize]).max(0.0) as f32;
        let clock = self.traffic.clock as f32;
        let at = |a: f32, o: f32| f.at(a, o);
        let along = f.along;

        let (e0, e1) = f.ends;
        let span = e1 - e0;
        // What stands on the crews' side already: the parked units and (a
        // crash) the wrecks, by how far along the street they are. The scene
        // layer is drawn over the traffic, so nothing of it may stand where
        // one of them is — a cone slides along the lane clear of them, and a
        // figure is placed clear of them.
        let mut bodies: Vec<f32> = Vec::new();
        for u in inc.units.iter().filter(|u| u.arrived.is_some()) {
            if let Some(v) = self.traffic.vehicles.iter().find(|v| v.em.unit == u.id) {
                let (a, o) = f.local(v.pose().0);
                if o > -0.15 && a > e0 - 0.5 && a < e1 + 0.5 {
                    bodies.push(a);
                }
            }
        }
        if inc.kind == IncidentKind::Crash {
            for v in self.traffic.vehicles.iter().filter(|v| v.wreck) {
                let (a, o) = f.local(v.pose().0);
                if o > -0.15 && a > e0 - 0.5 && a < e1 + 0.5 && o < 0.6 {
                    bodies.push(a);
                }
            }
        }
        const BODY_HALF: f32 = 0.45;
        let clear_of_bodies = |a: f32| bodies.iter().all(|&b| (a - b).abs() >= BODY_HALF);
        // The cones' places: the two ends stay put (the cordon is widened so
        // no unit reaches them); the three between slide clear of the bodies
        // and of each other.
        let mut cone_a: [f32; 7] = [0.0; 7];
        for i in 0..CONES.len() {
            let want = e0 + span * CONES[i].0;
            if i == 0 || i == 4 || i >= 5 {
                cone_a[i] = want;
                continue;
            }
            let mut got = f32::NAN;
            'search: for step in 0..30 {
                let d = step as f32 * 0.1;
                for a in [want + d, want - d] {
                    let apart = (0..i).all(|j| (cone_a[j] - a).abs() >= 0.4) && (a - e1).abs() >= 0.4;
                    if a > e0 && a < e1 && clear_of_bodies(a) && apart {
                        got = a;
                        break 'search;
                    }
                }
            }
            cone_a[i] = got;
        }
        let cone = |i: usize| -> (f32, f32) { (cone_a[i], CONES[i].1) };

        // The cordon goes up a cone at a time while the first unit sets the
        // scene, stands for the whole response, and comes down the same way.
        let n = CONES.len();
        let (up, tape_up) = match state {
            S::OnSceneStaging => {
                let k = ((since / 1.2) as usize).min(n);
                (k, k >= n)
            }
            S::Cleanup => {
                if since < 1.5 {
                    (n, true)
                } else {
                    let gone = (((since - 1.5) / 1.5) as usize).min(n);
                    (n - gone, false)
                }
            }
            _ => (n, true),
        };
        for i in 0..up {
            let (a, o) = cone(i);
            if a.is_nan() {
                continue; // no room left in the lane for this one
            }
            out.push(SceneItem::new(ItemKind::Cone, at(a, o), along, 0.0));
        }
        if tape_up {
            // Down the closed lane: between neighbouring lane cones, broken
            // wherever a unit or a wreck stands between them (the scene is
            // drawn over the traffic, so tape there would cross the car).
            let mut lane: Vec<f32> = (0..5).map(|i| cone_a[i]).filter(|a| !a.is_nan()).collect();
            lane.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            for w in lane.windows(2) {
                let (x0, x1) = (w[0], w[1]);
                if bodies.iter().any(|&b| b > x0 - BODY_HALF && b < x1 + BODY_HALF) {
                    continue;
                }
                out.push(SceneItem {
                    kind: ItemKind::Tape,
                    at: at(x0, O_ROAD),
                    to: at(x1, O_ROAD),
                    dir: along,
                    phase: 0.0,
                    pose: u8::MAX,
                    lift: (0.0, 0.0),
                });
            }
            for &(i, j) in &TAPE {
                if i < up && j < up {
                    let (a0, o0) = cone(i);
                    let (a1, o1) = cone(j);
                    out.push(SceneItem {
                        kind: ItemKind::Tape,
                        at: at(a0, o0),
                        to: at(a1, o1),
                        dir: along,
                        phase: 0.0,
                        pose: u8::MAX,
                        lift: (0.0, 0.0),
                    });
                }
            }
        }
        let flares_up = match state {
            S::OnSceneStaging => up >= 2,
            S::Cleanup => since < 1.5,
            _ => true,
        };
        if flares_up {
            for (k, a) in [e0 - FLARE_OUT, e1 + FLARE_OUT].into_iter().enumerate() {
                out.push(SceneItem::new(
                    ItemKind::Flare,
                    at(a, 0.12),
                    along,
                    (clock * 7.0 + k as f32 * 0.37).rem_euclid(1.0),
                ));
            }
        }

        // The glass a crash leaves, swept away as the sweeper goes by.
        if inc.kind == IncidentKind::Crash {
            let sweep = e0 + span * ((since - 1.5) / 10.0).clamp(0.0, 1.0);
            for &(a, o) in &GLASS {
                if state == S::Cleanup && (since > 1.5 && a < sweep) {
                    continue;
                }
                out.push(SceneItem::new(ItemKind::Glass, at(a, o), along, 0.0));
            }
        }

        // The crews: out while the response works, gone with the units. They
        // work in one row along the pavement inside the cordon, each with its
        // own place, spaced so no two figures (or a figure and the trolley)
        // stand on each other, and none of them near the end tape.
        let crew = state <= S::Resolution;
        let roles: Vec<u8> = inc.units.iter().map(|u| u.role).collect();
        let has = |r: u8| roles.contains(&r);
        let lo = e0 + 0.35;
        let hi = e1 - 0.35;
        // Where the ambulance stands, for the trolley to be wheeled to. The
        // trolley comes out of it: while an ambulance of this call is still on
        // its way, the patient waits (no trolley yet).
        let amb_due = inc.units.iter().any(|u| u.role == 1) && f.amb.is_none();
        let amb_a = inc
            .units
            .iter()
            .find(|u| u.role == 1 && u.arrived.is_some())
            .or_else(|| inc.units.iter().find(|u| u.arrived.is_some()))
            .and_then(|u| self.traffic.vehicles.iter().find(|v| v.em.unit == u.id))
            .map(|v| f.local(v.pose().0).0)
            .unwrap_or(0.0)
            .clamp(lo, hi);
        // The patient lies on whichever side of the ambulance had more room
        // inside the cordon when it parked (fixed then).
        let (amb_a, dirn) = match f.amb {
            Some((a, d)) => (a.clamp(lo, hi), d),
            None => (amb_a, if hi - amb_a >= amb_a - lo { 1.0f32 } else { -1.0 }),
        };
        let room = if dirn > 0.0 { hi - amb_a } else { amb_a - lo };

        // Police just outside the two ends, on the pavement, waving the
        // traffic on past the cordon.
        if crew && (has(0) || matches!(inc.kind, IncidentKind::Police | IncidentKind::Crash)) {
            let n = roles.iter().filter(|&&r| r == 0).count().clamp(1, 2);
            for k in 0..n {
                let (a, face) = if k == 0 { (e0 - 0.45, -1.0f32) } else { (e1 + 0.45, 1.0) };
                out.push(
                    SceneItem::new(
                        ItemKind::Police,
                        at(a, O_CREW),
                        (along.0 * face, along.1 * face),
                        (clock * 1.7 + k as f32 * 0.41).rem_euclid(1.0),
                    )
                    .posed(crate::people::Pose::Wave),
                );
            }
        }

        // Places taken in the crew row (along, half-width), so the standing
        // figures can be put where nothing else is.
        let mut taken: Vec<(f32, f32)> = bodies.iter().map(|&b| (b, BODY_HALF - FIGURE_GAP * 0.5)).collect();
        let hurt = inc.casualties.injured as u32 + inc.casualties.deceased as u32;
        if crew && hurt > 0 && !amb_due {
            // The patients on the trolley, wheeled one after another from
            // where they lie to the ambulance's doors (a second when more than
            // one was hurt, once the first is loaded); the deceased go last,
            // under the privacy sheet.
            let trolleys = hurt.min(2);
            const CARRY: f32 = 12.0;
            const TURN: f32 = 14.0;
            let (k, carry) = match state {
                S::OnSceneStaging => (0u32, 0.0),
                S::ActiveResponse => {
                    let t = (since - 6.0).max(0.0);
                    let k = ((t / TURN) as u32).min(trolleys - 1);
                    (k, ((t - TURN * k as f32) / CARRY).clamp(0.0, 1.0))
                }
                _ => (trolleys - 1, 1.0),
            };
            let need = 0.55 + 1.0 + 0.34;
            let run = (1.0 - (need - room).max(0.0)).clamp(0.0, 1.0);
            let a_end = amb_a + dirn * 0.55;
            let a_start = a_end + dirn * run;
            let a = a_start + (a_end - a_start) * carry;
            // It travels towards the ambulance (-dirn); the paramedic pushes
            // from behind, a step further from it.
            let face = (along.0 * -dirn, along.1 * -dirn);
            let p = at(a, O_CREW);
            out.push(SceneItem::new(ItemKind::Gurney, p, face, (clock * 1.1 + k as f32 * 0.5).rem_euclid(1.0)));
            if inc.casualties.deceased > 0 && k == trolleys - 1 {
                out.push(SceneItem::new(ItemKind::Covered, p, face, 0.0));
            }
            let pusher = a + dirn * 0.34;
            out.push(
                SceneItem::new(ItemKind::Paramedic, at(pusher, O_CREW), face, (clock * 1.9 + k as f32 * 0.3).rem_euclid(1.0))
                    .posed(crate::people::Pose::Walk),
            );
            // The whole run of the trolley and its pusher is taken.
            let ends = [a_start, a_end, a_start + dirn * 0.34, a_end + dirn * 0.34];
            let x0 = ends.iter().cloned().fold(f32::MAX, f32::min);
            let x1 = ends.iter().cloned().fold(f32::MIN, f32::max);
            taken.push(((x0 + x1) * 0.5, (x1 - x0).abs() * 0.5 + 0.12));
            // One waiting at the ambulance's doors, on the far end from the
            // trolley's run.
            // (B256: with no room left in the row, a short cordon, just beyond
            // its end on the same pavement: a crew of two was one.)
            let spot = place(&mut taken, amb_a - dirn * 0.7, lo, hi).or_else(|| {
                // Clear of the tape at the ends and of the police beside them.
                let mut beyond = taken.clone();
                beyond.extend([(e0, 0.14), (e1, 0.14), (e0 - 0.45, FIGURE_GAP * 0.5), (e1 + 0.45, FIGURE_GAP * 0.5)]);
                let street = |a: f32| {
                    let t = at(a, 0.0);
                    let t = (t.0.floor() as i32, t.1.floor() as i32);
                    self.map.in_bounds(t.0, t.1) && self.map.at(t.0, t.1).kind.is_lane() && self.lane_count(t) <= 2
                };
                let a = place(&mut beyond, e0 - 0.9, e0 - 1.6, e0 - 0.4)
                    .filter(|&a| street(a))
                    .or_else(|| place(&mut beyond, e1 + 0.9, e1 + 0.4, e1 + 1.6).filter(|&a| street(a)))?;
                taken.push((a, FIGURE_GAP * 0.5));
                Some(a)
            });
            if let Some(a) = spot {
                out.push(
                    SceneItem::new(ItemKind::Paramedic, at(a, O_CREW), (along.0 * dirn, along.1 * dirn), (clock * 1.2).rem_euclid(1.0))
                        .posed(crate::people::Pose::Stand),
                );
            }
        } else if crew && has(1) && !amb_due {
            // A call with nobody hurt: the crew still works at the door.
            if let Some(a) = place(&mut taken, amb_a - dirn * 0.7, lo, hi) {
                out.push(
                    SceneItem::new(ItemKind::Paramedic, at(a, O_CREW), along, (clock * 1.2).rem_euclid(1.0))
                        .posed(crate::people::Pose::Stand),
                );
            }
        }
        // An investigator taking it down (a crash or a call the police work):
        // by the wrecks' middle on a crash, else beyond the trolley's run.
        if crew && matches!(inc.kind, IncidentKind::Crash | IncidentKind::Police) {
            let want = if inc.kind == IncidentKind::Crash { 0.0 } else { amb_a + dirn * 2.0 };
            if let Some(a) = place(&mut taken, want, lo, hi) {
                out.push(
                    SceneItem::new(ItemKind::Investigator, at(a, O_CREW), (-along.0, -along.1), (clock * 0.9).rem_euclid(1.0))
                        .posed(crate::people::Pose::Stand),
                );
            }
        }

        // B123: a fire's own scene — the hydrant, the hoses, the crews on the
        // branches, the water on the walls, the ladder up the front.
        if inc.kind == IncidentKind::Fire {
            self.fire_scene(inc, &f, clock, &mut taken, lo, hi, out);
        }

        // The aftermath: a sweeper goes down the closed lane, glass and all.
        if state == S::Cleanup && since >= 1.5 {
            let t = ((since - 1.5) / 10.0).clamp(0.0, 1.0);
            out.push(
                SceneItem::new(ItemKind::Sweeper, at(e0 + span * t, 0.20), along, (clock * 2.2).rem_euclid(1.0))
                    .posed(crate::people::Pose::Work),
            );
        }
    }
}

/// The nearest free place to `want` along the crew row between `lo` and `hi`
/// (a standing figure), clear of every place already `taken` by
/// [`FIGURE_GAP`]; it is then taken too. `None` when the row is full: the
/// figure is left out rather than stood on somebody (D182).
fn place(taken: &mut Vec<(f32, f32)>, want: f32, lo: f32, hi: f32) -> Option<f32> {
    let free = |a: f32, taken: &Vec<(f32, f32)>| taken.iter().all(|&(c, h)| (a - c).abs() >= h + FIGURE_GAP * 0.5);
    for step in 0..40 {
        let d = step as f32 * 0.1;
        for a in [want + d, want - d] {
            if a >= lo && a <= hi && free(a, taken) {
                taken.push((a, FIGURE_GAP * 0.5));
                return Some(a);
            }
        }
    }
    None
}

// -----------------------------------------------------------------------
// B123: the fireground
// -----------------------------------------------------------------------

/// Metres to the height of a firefighter's hands on the branch, the top of a
/// pumper's body (where the hose leaves it) and the ladder truck's turntable.
const BRANCH_M: f32 = 1.2;
const PUMP_M: f32 = 1.0;
const TURNTABLE_M: f32 = 3.0;
/// One storey, metres (the renderer draws storeys at the person's ratio).
pub const STOREY_M: f32 = 3.0;
/// Seconds of `ActiveResponse` the crews take to lay the hoses before the
/// water comes on, and for the ladder to go up after the outriggers are down.
pub(crate) const HOSE_LAY: f32 = 5.0;
const RIG_DOWN: f32 = 4.0;
const LADDER_UP: f32 = 14.0;
/// Seconds each resident takes to come down the ladder.
const EVAC_EACH: f32 = 11.0;

/// The burning building in a scene frame's terms.
#[derive(Clone, Copy, Debug)]
pub struct Fireground {
    /// The wall the water goes on: `o` (across, crews' side positive) and its
    /// span along the street.
    pub o_face: f32,
    pub a_span: (f32, f32),
    /// +1: the building stands on the crews' side; -1: across the road.
    pub toward: f32,
    /// The building's height, metres, and how many storeys.
    pub height: f32,
    pub storeys: u8,
    /// Residential (someone may be brought down the ladder).
    pub homes: bool,
}

impl Sim {
    /// B123: the hydrants on the town's streets. One stands at the kerb on
    /// about one lamp tile in three (the street crews put both in,
    /// `streetworks`; `map::posts::hydrant`). Derived from the lamps, so
    /// nothing new is saved and the renderer and the fire crews agree on where
    /// they are. World points, at the kerb.
    pub fn hydrants(&self) -> Vec<(f32, f32)> {
        // B123 stage 2: none before the town era's water mains.
        if !self.has_hydrants() {
            return Vec::new();
        }
        self.streetworks
            .lamps
            .iter()
            .filter(|&&(x, y)| map::posts::hydrant(x, y))
            .map(|&(x, y)| map::posts::hydrant_foot(&self.map, x, y))
            .collect()
    }

    /// B123 stage 2: are there hydrants yet? They come with the water mains,
    /// in the town era (the village's pumper drafts from a well or a pond).
    pub fn has_hydrants(&self) -> bool {
        self.era() >= crate::Era::Town
    }

    /// The burning building of a fire incident, seen from its scene frame.
    pub fn fireground(&self, f: &SceneFrame) -> Option<Fireground> {
        let fire = self.civics.fire?;
        let l = self.lots.iter().find(|l| l.x == fire.x && l.y == fire.y)?;
        let (x0, y0, x1, y1) = (l.x as f32, l.y as f32, (l.x + l.w) as f32, (l.y + l.h) as f32);
        let pts = [f.local((x0, y0)), f.local((x1, y0)), f.local((x0, y1)), f.local((x1, y1))];
        let a_min = pts.iter().map(|p| p.0).fold(f32::MAX, f32::min);
        let a_max = pts.iter().map(|p| p.0).fold(f32::MIN, f32::max);
        let o_min = pts.iter().map(|p| p.1).fold(f32::MAX, f32::min);
        let o_max = pts.iter().map(|p| p.1).fold(f32::MIN, f32::max);
        let toward = if o_min > -0.05 {
            1.0
        } else if o_max < 0.05 {
            -1.0
        } else if o_min + o_max >= 0.0 {
            1.0
        } else {
            -1.0
        };
        // The wall stands a little in from the lot's edge (the pavement and a
        // strip of yard), and the water strikes it, not the lot line.
        // (The kit draws a building inset in its lot: a yard, the pavement.)
        let o_face = if toward > 0.0 { o_min + 0.28 } else { o_max - 0.28 };
        let (mut a0, mut a1) = (a_min + 0.42, a_max - 0.42);
        if a0 > a1 {
            let m = (a_min + a_max) * 0.5;
            a0 = m;
            a1 = m;
        }
        Some(Fireground {
            o_face,
            a_span: (a0, a1),
            toward,
            height: l.storeys.max(1) as f32 * STOREY_M,
            storeys: l.storeys.max(1),
            homes: matches!(l.kind, crate::LotKind::House | crate::LotKind::Townhouse | crate::LotKind::Apartment),
        })
    }

    /// B123: what a fire adds to its scene. Everything follows the incident's
    /// state, the seconds in it and where the real units stopped:
    /// * **OnSceneStaging**: the crews step down beside their engines.
    /// * **ActiveResponse**: the supply hose goes from the nearest hydrant to
    ///   the first engine and an attack line from each engine to its branch
    ///   (laid over `HOSE_LAY` s), then the water comes on: a jet from each
    ///   branch onto the wall at the burning floors, sweeping, with steam
    ///   where it strikes. The ladder truck puts its outriggers down, raises
    ///   the ladder to the top floor, brings down the people trapped up there
    ///   (a home of three storeys or more) and then works a jet from the tip.
    ///   The officer stands by the chief's car (or the first engine).
    /// * **Resolution**: the fire is out; the water goes off, the building
    ///   steams, the ladder comes down and the outriggers come up.
    fn fire_scene(&self, inc: &Incident, f: &SceneFrame, clock: f32, taken: &mut Vec<(f32, f32)>, lo: f32, hi: f32, out: &mut Vec<SceneItem>) {
        use IncidentState as S;
        let state = inc.state;
        if state < S::OnSceneStaging || state > S::Resolution {
            return;
        }
        let Some(g) = self.fireground(f) else { return };
        let at = |a: f32, o: f32| f.at(a, o);
        let along = f.along;
        let since = |s: S| (self.traffic.clock - inc.times[s as usize]).max(0.0) as f32;
        let active = if state >= S::ActiveResponse { since(S::ActiveResponse) } else { -1.0 };
        let resolved = if state == S::Resolution { since(S::Resolution) } else { -1.0 };
        let blaze = matches!(self.fire_stage(), Some((_, crate::civics::FireStage::Burning(_))));
        // Facing the building, across the street.
        let to_bld = {
            let v = (-along.1 * f.side * g.toward, along.0 * f.side * g.toward);
            (v.0, v.1)
        };
        // The units standing on the scene, in the frame's terms.
        struct OnScene {
            role: u8,
            a: f32,
            o: f32,
            pos: (f32, f32),
            heading: (f32, f32),
            arrived: f32,
        }
        let mut units: Vec<OnScene> = Vec::new();
        for u in &inc.units {
            let Some(t) = u.arrived else { continue };
            let Some(v) = self.traffic.vehicles.iter().find(|v| v.em.unit == u.id) else { continue };
            let pos = v.pose().0;
            let (a, o) = f.local(pos);
            units.push(OnScene { role: u.role, a, o, pos, heading: self.draw_heading(v), arrived: (self.traffic.clock - t) as f32 });
        }
        let engines: Vec<&OnScene> = units.iter().filter(|u| u.role == ROLE_ENGINE).collect();
        // Where the water goes: the burning floors (a fire climbs three at
        // most), the jets sweeping a little along the wall.
        let burn_top = (g.storeys.min(4) as f32 - 0.5).max(0.6) * STOREY_M;
        let mid = (g.a_span.0 + g.a_span.1) * 0.5;
        let wall_pt = |a: f32| at(a.clamp(g.a_span.0, g.a_span.1), g.o_face);
        let water_on = active >= HOSE_LAY && (state == S::ActiveResponse || resolved < 6.0);
        let lay = ((active / HOSE_LAY).clamp(0.0, 1.0)).max(if state == S::Resolution { 1.0 } else { 0.0 });

        // The supply line: hydrant to the first engine's pump.
        if let Some(e) = engines.first() {
            let pump = at(e.a, (e.o - 0.16).max(0.2) + 0.16);
            let hyd = self
                .hydrants()
                .into_iter()
                .filter(|h| {
                    let d = (h.0 - e.pos.0).abs() + (h.1 - e.pos.1).abs();
                    d < 3.5
                })
                .min_by(|p, q| {
                    let dp = (p.0 - e.pos.0).abs() + (p.1 - e.pos.1).abs();
                    let dq = (q.0 - e.pos.0).abs() + (q.1 - e.pos.1).abs();
                    dp.total_cmp(&dq)
                });
            if let (Some(h), true) = (hyd, active >= 0.0) {
                let end = (h.0 + (pump.0 - h.0) * lay, h.1 + (pump.1 - h.1) * lay);
                let mut it = SceneItem::new(ItemKind::Hose, h, along, 1.0);
                it.to = end;
                out.push(it);
            }
        }

        // Each engine: its crew. The branch team stands on the crew row, a
        // little along from the engine towards the middle of the wall, and
        // the attack line runs from the pump to the branch.
        for (n, e) in engines.iter().enumerate().take(2) {
            let toward_mid = if mid >= e.a { 1.0 } else { -1.0 };
            // The branch team works opposite the burning wall, whichever end
            // of the street its engine stopped at (the hose follows them).
            let want = (mid + (n as f32 - 0.5) * 0.9).clamp(g.a_span.0 - 0.3, g.a_span.1 + 0.3);
            if state == S::OnSceneStaging || active < 0.0 {
                // Stepping down: two of the crew beside the cab.
                if let Some(a) = place(taken, e.a + 0.5, lo, hi) {
                    out.push(SceneItem::new(ItemKind::Firefighter, at(a, O_CREW), along, (clock * 1.3 + n as f32 * 0.4).rem_euclid(1.0)).posed(crate::people::Pose::Stand));
                }
                continue;
            }
            let Some(a_n) = place(taken, want, lo, hi) else { continue };
            let nozzle = at(a_n, O_CREW);
            let pump = at(e.a, (e.o - 0.16).max(0.2) + 0.16);
            let line_end = (pump.0 + (nozzle.0 - pump.0) * lay, pump.1 + (nozzle.1 - pump.1) * lay);
            let mut hose = SceneItem::new(ItemKind::Hose, pump, along, 0.0);
            hose.to = line_end;
            out.push(hose);
            // The branch holder, braced, and the backup a step behind.
            let pose = if lay >= 1.0 { crate::people::Pose::Carry } else { crate::people::Pose::Walk };
            out.push(SceneItem::new(ItemKind::Firefighter, nozzle, to_bld, (clock * 1.1 + n as f32 * 0.3).rem_euclid(1.0)).posed(pose));
            if let Some(a_b) = place(taken, a_n - toward_mid * 0.42, lo, hi) {
                out.push(SceneItem::new(ItemKind::Firefighter, at(a_b, O_CREW), to_bld, (clock * 0.9 + n as f32 * 0.5).rem_euclid(1.0)).posed(crate::people::Pose::Carry));
            }
            // The pump operator at the panel.
            if let Some(a_p) = place(taken, e.a - toward_mid * 0.3, lo, hi) {
                out.push(SceneItem::new(ItemKind::Firefighter, at(a_p, O_CREW), (-to_bld.0, -to_bld.1), (clock * 0.7).rem_euclid(1.0)).posed(crate::people::Pose::Work));
            }
            // A branch reaches about six metres across (1.8 tiles here): a
            // team that could not get nearer holds its water.
            let reach_ok = (a_n.clamp(g.a_span.0, g.a_span.1) - a_n).abs() + (g.o_face - O_CREW).abs() <= 1.8;
            if water_on && reach_ok {
                // The jet sweeps slowly along the wall over the burning floors.
                let sweep = ((clock * 0.37 + n as f32 * 1.9).sin() * 0.35) as f32;
                let ta = a_n + if a_n < mid { 0.5 } else { -0.5 } + sweep;
                let h = (burn_top * (0.55 + 0.25 * (clock * 0.23 + n as f32).sin())).clamp(1.5, g.height - 0.5);
                let tgt = wall_pt(ta);
                let mut jet = SceneItem::new(ItemKind::Jet, (nozzle.0 + to_bld.0 * 0.08, nozzle.1 + to_bld.1 * 0.08), to_bld, (clock * 3.1 + n as f32 * 0.37).rem_euclid(1.0));
                jet.to = tgt;
                jet.lift = (BRANCH_M, h);
                out.push(jet);
                let mut st = SceneItem::new(ItemKind::Steam, tgt, along, (clock * 0.8 + n as f32 * 0.5).rem_euclid(1.0));
                st.to = tgt;
                st.lift = (h, h);
                out.push(st);
            }
        }

        // The ladder truck.
        if let Some(t) = units.iter().find(|u| u.role == ROLE_LADDER) {
            let set = if active >= 0.0 { (t.arrived - 1.0).max(0.0).min(active + 1.0) } else { 0.0 };
            let down = if state == S::Resolution { (resolved - 6.0).max(0.0) } else { 0.0 };
            let rig = ((set / RIG_DOWN).clamp(0.0, 1.0) - ((down - LADDER_UP) / RIG_DOWN).clamp(0.0, 1.0)).max(0.0);
            let mut o = SceneItem::new(ItemKind::Outrigger, t.pos, t.heading, rig);
            o.to = t.pos;
            out.push(o);
            let up = (((set - RIG_DOWN) / LADDER_UP).clamp(0.0, 1.0) - (down / LADDER_UP).clamp(0.0, 1.0)).max(0.0);
            // The turntable at the back of the truck; the tip at the top
            // floor's sill, a little along the wall from the truck.
            let back = (t.pos.0 - t.heading.0 * 0.22, t.pos.1 - t.heading.1 * 0.22);
            let (ta, _) = f.local(back);
            // Angled along the wall, so it reads as a ladder, not a pole.
            let tip_a = (ta + if mid >= ta { 1.1 } else { -1.1 }).clamp(g.a_span.0, g.a_span.1);
            let tip = wall_pt(tip_a);
            // Off the wall a hand's breadth, at the top floor.
            let tip = (tip.0 - to_bld.0 * 0.1, tip.1 - to_bld.1 * 0.1);
            let tip_h = (g.height - STOREY_M * 0.6).max(TURNTABLE_M + 2.0);
            if rig > 0.0 {
                let mut l = SceneItem::new(ItemKind::Ladder, back, to_bld, up);
                l.to = tip;
                l.lift = (TURNTABLE_M, tip_h);
                out.push(l);
            }
            // The people trapped on the top floors, one at a time down the
            // ladder once it is up.
            let full = (set - RIG_DOWN - LADDER_UP).max(0.0);
            let trapped = if g.homes && g.storeys >= 3 { 2 } else { 0 };
            if up >= 1.0 && state == S::ActiveResponse {
                for k in 0..trapped {
                    let t0 = k as f32 * EVAC_EACH;
                    let p = (full - t0) / EVAC_EACH;
                    if (0.0..1.0).contains(&p) {
                        let mut ev = SceneItem::new(ItemKind::Evacuee, back, to_bld, p);
                        ev.to = tip;
                        ev.lift = (TURNTABLE_M, tip_h);
                        out.push(ev);
                    }
                }
                // Then the tip works a jet down into the top floors.
                if full > trapped as f32 * EVAC_EACH && blaze && water_on {
                    let h = (tip_h - STOREY_M * 0.7).max(2.0);
                    let tgt = wall_pt(tip_a + (clock * 0.29).sin() * 0.3);
                    let mut jet = SceneItem::new(ItemKind::Jet, tip, to_bld, (clock * 2.7).rem_euclid(1.0));
                    jet.to = tgt;
                    jet.lift = (tip_h + 1.0, h);
                    out.push(jet);
                    let mut st = SceneItem::new(ItemKind::Steam, tgt, along, (clock * 0.7 + 0.3).rem_euclid(1.0));
                    st.to = tgt;
                    st.lift = (h, h);
                    out.push(st);
                }
            }
        }

        // The fire out: the building steams from the floors that burned.
        if state == S::Resolution {
            for k in 0..3 {
                let a = g.a_span.0 + (g.a_span.1 - g.a_span.0) * (0.2 + 0.3 * k as f32);
                let h = (burn_top * (0.4 + 0.25 * k as f32)).min(g.height);
                let p = wall_pt(a);
                let mut st = SceneItem::new(ItemKind::Steam, p, along, (clock * 0.5 + k as f32 * 0.33).rem_euclid(1.0));
                st.to = p;
                st.lift = (h, h + 1.5);
                out.push(st);
            }
        }

        // The officer: by the chief's car, else beside the first engine.
        if active >= 0.0 {
            let by = units.iter().find(|u| u.role == ROLE_CHIEF).or_else(|| engines.first().copied());
            if let Some(u) = by {
                // In the row if there is room; else just beyond the officer
                // waving the traffic past at the nearer end (the police stand
                // 0.45 outside the ends; the row stops 0.35 inside them).
                let a = place(taken, u.a + 0.55, lo, hi).unwrap_or_else(|| {
                    let (e0, e1) = (lo - 0.35, hi + 0.35);
                    if (u.a - e0).abs() < (u.a - e1).abs() { e0 - 1.0 } else { e1 + 1.0 }
                });
                out.push(SceneItem::new(ItemKind::FireOfficer, at(a, O_CREW), to_bld, (clock * 0.6).rem_euclid(1.0)).posed(crate::people::Pose::Stand));
            }
        }
    }
}

impl Sim {
    /// B123: what each fire station owns, by livery: the village shed its
    /// horse-drawn pumper; a station two engines and the aerial ladder truck,
    /// and the battalion chief's car once the city is a metropolis (the same
    /// units [`Sim::spawn_fire_engines`] sends).
    pub fn fire_fleet(&self, shed: bool) -> Vec<u8> {
        use crate::traffic::style;
        if shed {
            return vec![style::FIRE_PUMPER];
        }
        let mut v = vec![style::FIRE_ENGINE, style::LADDER_TRUCK, style::FIRE_ENGINE];
        if self.era() >= crate::Era::Metropolis {
            v.push(style::FIRE_CHIEF);
        }
        v
    }

    /// B123: the fire service's vehicles standing at home: each station's
    /// fleet less the ones out on a call (on the road, or queued to enter it),
    /// parked nose out in a row along the front of its lot, in front of the
    /// bays. Only the station that sends the engines (`unit_base`) has units
    /// out; a village shed kept after the town's station opened keeps its old
    /// pumper.
    pub fn station_fleet(&self) -> Vec<crate::carculture::CarView> {
        use crate::landmarks::LandmarkKind as L;
        let mut out = Vec::new();
        let base = self.unit_base(ROLE_ENGINE);
        let has_station = self.has_landmark(L::FireStation);
        for l in self.lots.iter().filter(|l| l.finished()) {
            let shed = match l.kind {
                crate::LotKind::Landmark(L::FireStation) => false,
                crate::LotKind::Landmark(L::FireShed) => true,
                _ => continue,
            };
            let mut fleet = self.fire_fleet(shed);
            // B123 stage 2: a town station a metropolis has replaced with its
            // central station is converted: no engines in its bays.
            if !shed && self.nearest_lane(crate::people::door_tile(l)) != Some(base) {
                continue;
            }
            // The units of this station that are out.
            let sends = !shed || !has_station;
            if sends && self.nearest_lane(crate::people::door_tile(l)) == Some(base) {
                for v in self.traffic.vehicles.iter().chain(self.traffic.pending.iter()) {
                    if v.em.unit == 0 {
                        continue;
                    }
                    if let Some(i) = fleet.iter().position(|&s| s == v.style) {
                        fleet.remove(i);
                    }
                }
            }
            // B316: the bays stand at the kerb of the street the station
            // faces, nose along the road. The old row ran the door's whole
            // edge inside the plot, so its last bay stood in the building (the
            // chief's car at town station 61,84).
            let full = self.fire_fleet(shed).len();
            let Some(kerb) = self.fire_station_kerb(l, full) else { continue };
            for (k, &st) in fleet.iter().enumerate() {
                // Each vehicle keeps its own bay: the gap is where the one
                // out on a call stood.
                let slot = self.fire_fleet(shed).iter().enumerate().filter(|(_, s)| **s == st).map(|(i, _)| i).nth(fleet[..k].iter().filter(|&&s| s == st).count()).unwrap_or(k);
                let (x, y) = kerb.bay(slot);
                out.push(crate::carculture::CarView {
                    x,
                    y,
                    dir: kerb.along,
                    kind: crate::traffic::VehicleKind::Emergency,
                    variant: 0,
                    style: st,
                    lift: 0.0,
                    braking: false,
                });
            }
        }
        out
    }

    /// B316: where a station's `full` bays stand: a row along the kerb of the
    /// street the station faces, nose along the road. A real-scale station
    /// fills its plot, so a row inside the plot stood through the building
    /// (the chief's car at town station lot 61,84, drawn on the wall). `None`
    /// when no lane is within a few tiles of the plot: a station cut off from
    /// the streets keeps no apparatus in the picture rather than an engine in
    /// a wall.
    fn fire_station_kerb(&self, l: &crate::Lot, full: usize) -> Option<KerbRow> {
        let (x0, y0) = (l.x, l.y);
        let (x1, y1) = (l.x + l.w - 1, l.y + l.h - 1);
        let door = crate::people::door_tile(l);
        // The lane nearest the plot: a tie goes to the one the door faces.
        let mut best: Option<((i32, i32), i32, i32)> = None;
        for y in (y0 - 5)..=(y1 + 5) {
            for x in (x0 - 5)..=(x1 + 5) {
                if !self.map.in_bounds(x, y) || !self.map.at(x, y).kind.is_lane() {
                    continue;
                }
                let d = (x0 - x).max(x - x1).max(0) + (y0 - y).max(y - y1).max(0);
                let dd = (x - door.0).abs() + (y - door.1).abs();
                if best.map_or(true, |(_, bd, bdd)| (d, dd) < (bd, bdd)) {
                    best = Some(((x, y), d, dd));
                }
            }
        }
        let ((sx, sy), _, _) = best?;
        let (cx, cy) = (l.x as f32 + l.w as f32 * 0.5, l.y as f32 + l.h as f32 * 0.5);
        // Which way the street lies from the plot, on the tile grid.
        let (ux, uy) = (sx as f32 + 0.5 - cx, sy as f32 + 0.5 - cy);
        let out = if ux.abs() >= uy.abs() { (ux.signum(), 0.0) } else { (0.0, uy.signum()) };
        // The row runs along the street, across that direction.
        let (ax, ay) = (-(out.1 as i32), out.0 as i32);
        let along = (ax as f32, ay as f32);
        let lane_at = |x: i32, y: i32| self.map.in_bounds(x, y) && self.map.at(x, y).kind.is_lane();
        let mut lo = 0i32;
        while lane_at(sx - ax * (lo + 1), sy - ay * (lo + 1)) {
            lo += 1;
        }
        let mut hi = 0i32;
        while lane_at(sx + ax * (hi + 1), sy + ay * (hi + 1)) {
            hi += 1;
        }
        // A bay is a car and a gap (the ladder truck is the longest, 1.4
        // tiles with its nose out); a row that fills its street packs
        // tighter.
        let run = (lo + hi + 1) as f32;
        let n = full.max(1) as f32;
        let pitch = (run / n).min(1.4);
        // Centre the row on the stretch of street in front of the plot, then
        // pull it in so no bay hangs off the end of the run.
        let tc = (cx - (sx as f32 + 0.5)) * along.0 + (cy - (sy as f32 + 0.5)) * along.1;
        let half = (n - 1.0) * 0.5 * pitch;
        let (tlo, thi) = (-(lo as f32) + half, hi as f32 - half);
        let t = tc.clamp(tlo.min(thi), tlo.max(thi));
        // The kerb side of the lane, not its crown.
        Some(KerbRow {
            x: sx as f32 + 0.5 - out.0 * 0.25,
            y: sy as f32 + 0.5 - out.1 * 0.25,
            along,
            pitch,
            first: t - half,
        })
    }
}

/// B316: a fire station's bays at home: a row along the kerb of the street it
/// faces, nose along the road. A real-scale station fills its plot (no apron),
/// so its apparatus stands on the street.
#[derive(Clone, Copy)]
struct KerbRow {
    /// The kerb tile's centre on the line the bays run along.
    x: f32,
    y: f32,
    /// Along the row: bay `slot` steps this way, and the noses point this way
    /// (kerbside, parallel to the road).
    along: (f32, f32),
    /// Tiles between neighbouring bays.
    pitch: f32,
    /// Bay 0's offset from `x`, `y` along `along`, in tiles.
    first: f32,
}

impl KerbRow {
    fn bay(&self, slot: usize) -> (f32, f32) {
        let off = self.first + slot as f32 * self.pitch;
        (self.x + self.along.0 * off, self.y + self.along.1 * off)
    }
}

/// B123: the feed's line for a fire's turn-out, from who actually went: the
/// village's bell and pumper, a town's engines, the ladder truck for a tall
/// building, the battalion chief in a metropolis. Varied by the call number.
fn fire_dispatch_line(inc: &Incident, n: u32) -> String {
    let st = &inc.street;
    let roles: Vec<u8> = inc.units.iter().map(|u| u.role).collect();
    let engines = roles.iter().filter(|&&r| r == ROLE_ENGINE).count();
    let ladder = roles.contains(&ROLE_LADDER);
    let chief = roles.contains(&ROLE_CHIEF);
    if engines <= 1 && !ladder {
        return match n % 3 {
            0 => format!("the fire bell rings out: the volunteers haul their pumper to {st}"),
            1 => format!("smoke over {st}: the volunteer company runs out its pumper"),
            _ => format!("the village's volunteers race their pumper to a fire on {st}"),
        };
    }
    let mut who = String::from("fire engines");
    if ladder {
        who.push_str(" and the ladder truck");
    }
    if chief {
        who.push_str(", the battalion chief behind them,");
    }
    match n % 3 {
        0 => format!("{who} race to {st}; cars pull to the kerb as the sirens pass"),
        1 => format!("sirens across town: {who} head for a fire on {st}"),
        _ => format!("{who} turn out for {st}; traffic gives way"),
    }
}
