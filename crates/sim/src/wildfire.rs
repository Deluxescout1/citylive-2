//! B251/D207 stage 3: wildfires.
//!
//! *Real fire behaviour, rare.* A fire starts from lightning in a storm, from
//! dry heat, or (most real fires) from a spark at the wild's edge: a track, a
//! camp, a rail line. It spreads tile by tile through what will burn: grass
//! fast, scrub and brambles hotter, a wood slowly along the ground or, when
//! it is dry and the wind is up, through the crowns, throwing embers ahead.
//! Wind drives it (a fire runs downwind and backs slowly against it), slope
//! drives it (uphill faster), dryness feeds it (the land's climate, the
//! season, a heat wave; rain all but stops it), and the fuel per land decides
//! how often it happens at all (savanna and dry scrub most, rainforest and
//! tundra hardly ever).
//!
//! The town answers by era: volunteers with beaters in a village, an engine
//! and its crew from the town hall once there is a town, and amphibious water
//! bombers scooping from the nearest water once there is a city. Crews hold
//! the line on the town side; a drop soaks a strip and puts the fire out
//! under it. Burned land goes black and regrows by the rewilding rules
//! ([`crate::nature`]): ash, fireweed and grass, then the pioneers. A fire
//! that reaches the town's edge can take a house; its plot is held derelict
//! for a few real days and rewilds from charred rubble.
//!
//! Fire runs on the world's **real** clock (`ending.real_secs`), in ten-second
//! ticks, at roughly real speeds for a 3.5 m tile: a grass fire runs a few
//! metres a second before the wind, a ground fire in a wood a few metres a
//! minute. Movers (engines, crews, bombers) move at real speed (D192), and
//! their position is a pure function of their leg and the real clock, so the
//! wallpaper interpolates them every frame. Every random choice hashes the
//! world seed, the tile and the tick, so two runs agree and a reload lands in
//! the same place.
//!
//! **Integration seam.** On master there is no shared dispatcher yet (B123's
//! fire department is on `lane/fire`, B150's `report_incident` on
//! `lane/integ`): the responders here are this module's own, and
//! [`Sim::wildfire_incident`] is the one place an integrator hooks them to the
//! city's fire service.

use std::collections::BTreeMap;

use map::{Biome, Kind, Prop, TreeKind};

use crate::nature::{self, hash01, mix, Cell, Life, CAUSE_BURNED, LOG_CHARRED, SNAG_CHARRED};
use crate::{Era, Sim};

/// Real seconds per fire tick.
pub const FIRE_TICK: f64 = 10.0;
/// Real seconds per ignition check.
const CHECK: f64 = 600.0;
/// A world's planned life, in checks (a week of ten-minute checks).
const CHECKS_PER_WORLD: f64 = 7.0 * 144.0;
/// The most fire ticks one sim step runs (a long frame); more is skipped.
const MAX_TICKS: u32 = 30;
/// After a fire is out, the land is quiet this long (real seconds).
const QUIET_AFTER: f64 = 1.5 * 86400.0;
/// The smoke is seen and the alarm raised this long after the start.
const SPOTTED_AFTER: f64 = 150.0;
/// A house at the fire's edge burns this long before it falls in.
const LOT_BURN: f64 = 420.0;
/// A drop keeps the ground wet this long (real seconds).
const WET_FOR: f64 = 1500.0;
/// How long a drop's curtain hangs in the air (for the renderer).
pub const DROP_SHOW: f64 = 6.0;

/// Fuel classes.
pub const F_NONE: u8 = 0;
pub const F_GRASS: u8 = 1;
pub const F_SCRUB: u8 = 2;
pub const F_BROADLEAF: u8 = 3;
pub const F_CONIFER: u8 = 4;
pub const F_DEAD: u8 = 5;
pub const F_SUCCULENT: u8 = 6;

/// What started a fire.
pub const CAUSE_LIGHTNING: u8 = 0;
pub const CAUSE_HEAT: u8 = 1;
pub const CAUSE_SPARK: u8 = 2;
pub const CAUSE_STAGED: u8 = 3;

/// Responder kinds.
pub const U_CREW: u8 = 0;
pub const U_ENGINE: u8 = 1;
pub const U_BOMBER: u8 = 2;
pub const U_VOLUNTEER: u8 = 3;

/// What a responder is doing.
pub const A_TRAVEL: u8 = 0;
pub const A_WORK: u8 = 1;
pub const A_DROP: u8 = 2;
pub const A_SCOOP: u8 = 3;
pub const A_AWAY: u8 = 4;
pub const A_HOME: u8 = 5;

/// One burning tile.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Burn {
    /// Real time it caught.
    pub since: f64,
    /// How long it flames (real seconds).
    pub dur: f32,
    pub crown: bool,
    pub fuel: u8,
    pub fire: u16,
}

/// One fire, start to finish.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fire {
    pub id: u16,
    pub start: f64,
    pub origin: (i32, i32),
    pub cause: u8,
    /// Tiles burned so far.
    pub burned: u32,
    /// Most tiles alight at once.
    pub peak: u32,
    /// Houses lost.
    pub lots_lost: u16,
    /// Real time the last flame died (0 while it burns).
    pub out_at: f64,
    /// Feed lines told (bits).
    pub told: u16,
    /// The alarm has been raised and the response sent.
    pub dispatched: bool,
    /// How much of the fire's edge the crews and drops hold, 0..1 (the
    /// "per cent contained" of a fire report): the spread falls with it, and
    /// at 1 the fire can only burn out where it already burns.
    pub contain: f32,
}

/// One responder: a leg it is on, from the real clock.
#[derive(Clone, Debug, PartialEq)]
pub struct Unit {
    pub kind: u8,
    pub act: u8,
    pub fire: u16,
    /// Index within its kind (a crew's member, which bomber).
    pub idx: u8,
    /// The leg: start time, duration (real s), and either a straight line or
    /// a path of tiles at `speed` tiles per second.
    pub t0: f64,
    pub dur: f32,
    pub from: (f32, f32),
    pub to: (f32, f32),
    pub path: Vec<(i32, i32)>,
    pub speed: f32,
    /// Where it came from (the engine's home lane, a bomber's water).
    pub home: (f32, f32),
    /// The tile it is working on (crew) or aiming at (bomber).
    pub target: (i32, i32),
}

impl Unit {
    /// Where the unit is at real time `t`: map position and the heading of
    /// its leg (map space, unit length or zero).
    pub fn pos(&self, t: f64) -> (f32, f32, (f32, f32)) {
        if self.path.len() >= 2 {
            let d = ((t - self.t0).max(0.0) as f32 * self.speed).max(0.0);
            let mut left = d;
            for w in self.path.windows(2) {
                let a = (w[0].0 as f32 + 0.5, w[0].1 as f32 + 0.5);
                let b = (w[1].0 as f32 + 0.5, w[1].1 as f32 + 0.5);
                let len = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt().max(1e-3);
                let dir = ((b.0 - a.0) / len, (b.1 - a.1) / len);
                if left <= len {
                    return (a.0 + dir.0 * left, a.1 + dir.1 * left, dir);
                }
                left -= len;
            }
            let n = self.path.len();
            let a = self.path[n - 2];
            let b = self.path[n - 1];
            let dir = norm((b.0 - a.0) as f32, (b.1 - a.1) as f32);
            return (b.0 as f32 + 0.5, b.1 as f32 + 0.5, dir);
        }
        let f = if self.dur > 0.0 { ((t - self.t0) as f32 / self.dur).clamp(0.0, 1.0) } else { 1.0 };
        let dir = norm(self.to.0 - self.from.0, self.to.1 - self.from.1);
        (self.from.0 + (self.to.0 - self.from.0) * f, self.from.1 + (self.to.1 - self.from.1) * f, dir)
    }

    /// Has the leg ended at `t`?
    pub fn arrived(&self, t: f64) -> bool {
        t >= self.t0 + self.leg_secs() as f64
    }

    fn leg_secs(&self) -> f32 {
        if self.path.len() >= 2 {
            path_len(&self.path) / self.speed.max(0.01)
        } else {
            self.dur
        }
    }
}

/// A bomber's run from its water over `target` and 60 tiles on: start,
/// end, duration and the seconds until it is over the head. About 240 km/h
/// on the run in, 19 tiles a second.
pub fn bomber_run(home: (f32, f32), target: (i32, i32)) -> ((f32, f32), (f32, f32), f32, f32) {
    let to = (target.0 as f32 + 0.5, target.1 as f32 + 0.5);
    let dir = norm(to.0 - home.0, to.1 - home.1);
    let d = ((to.0 - home.0).powi(2) + (to.1 - home.1).powi(2)).sqrt();
    let out = (to.0 + dir.0 * 60.0, to.1 + dir.1 * 60.0);
    (home, out, ((d + 60.0) / 19.0).max(3.0), d / 19.0)
}

/// The strip a drop lands on: ten tiles along the line of flight, centred
/// on the head.
fn drop_line(from: (f32, f32), to: (f32, f32), target: (i32, i32)) -> ((f32, f32), (f32, f32)) {
    let dir = norm(to.0 - from.0, to.1 - from.1);
    let hd = (target.0 as f32 + 0.5, target.1 as f32 + 0.5);
    ((hd.0 - dir.0 * 5.0, hd.1 - dir.1 * 5.0), (hd.0 + dir.0 * 5.0, hd.1 + dir.1 * 5.0))
}

fn norm(x: f32, y: f32) -> (f32, f32) {
    let l = (x * x + y * y).sqrt();
    if l < 1e-4 { (0.0, 0.0) } else { (x / l, y / l) }
}

fn path_len(p: &[(i32, i32)]) -> f32 {
    p.windows(2)
        .map(|w| (((w[1].0 - w[0].0).pow(2) + (w[1].1 - w[0].1).pow(2)) as f32).sqrt())
        .sum()
}

/// A drop of water, for the renderer's falling curtain.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Drop {
    pub from: (f32, f32),
    pub to: (f32, f32),
    pub t: f64,
}

/// A house the fire has reached: it burns, then falls in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LotBurn {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub since: f64,
    pub storeys: u8,
    pub fire: u16,
}

/// The weather the fire feels, told by the wallpaper (not saved; a world
/// with no weather feed has its land's prevailing wind and a summer month).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FireAir {
    pub set: bool,
    pub wind_kmh: f32,
    /// Where the wind blows **from**, degrees (0 north, 90 east).
    pub wind_from: f32,
    /// Month 1..12.
    pub month: u8,
    /// Heat 0..1 (30 °C → 0, 40 °C → 1).
    pub heat: f32,
    pub storm: bool,
}

impl Default for FireAir {
    fn default() -> Self {
        FireAir { set: false, wind_kmh: 14.0, wind_from: 250.0, month: 7, heat: 0.0, storm: false }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FireStats {
    pub fires: u32,
    pub tiles_burned: u32,
    pub lots_lost: u32,
    pub drops: u32,
    pub last_tick_us: u64,
    pub max_tick_us: u64,
}

/// Everything the wildfires keep.
#[derive(Clone, Debug, Default)]
pub struct Wildfires {
    pub burning: BTreeMap<(i32, i32), Burn>,
    /// Tiles soaked by a drop, until (real time).
    pub wet: BTreeMap<(i32, i32), f64>,
    pub fires: Vec<Fire>,
    pub units: Vec<Unit>,
    pub lot_burns: Vec<LotBurn>,
    /// Recent drops (render only; not saved).
    pub drops: Vec<Drop>,
    /// The last tick's real time (0 = not started).
    pub last_tick: f64,
    /// The last ignition check slot.
    pub last_check: i64,
    pub next_id: u16,
    /// When the last fire went out (real time).
    pub last_out: f64,
    pub air: FireAir,
    pub stats: FireStats,
}

impl Wildfires {
    pub fn active(&self) -> bool {
        !self.burning.is_empty() || !self.units.is_empty() || !self.lot_burns.is_empty()
    }

    pub fn mem_bytes(&self) -> usize {
        self.burning.len() * 64
            + self.wet.len() * 40
            + self.units.iter().map(|u| 120 + u.path.capacity() * 8).sum::<usize>()
            + self.fires.capacity() * std::mem::size_of::<Fire>()
    }
}

// --- the land's fire climate -------------------------------------------------

/// How fire-prone a land is: the base of its dryness (0..1).
fn land_dry(b: Biome) -> f32 {
    match b {
        Biome::Savanna => 0.95,
        Biome::Mediterranean => 0.85,
        Biome::Steppe => 0.8,
        Biome::Desert => 0.75,
        Biome::Volcanic => 0.55,
        Biome::Highlands => 0.5,
        Biome::Temperate => 0.45,
        Biome::Alpine => 0.4,
        Biome::Islands | Biome::Lagoon => 0.4,
        Biome::Tundra => 0.3,
        Biome::Swamp => 0.2,
        Biome::Tropical | Biome::Bamboo => 0.18,
    }
}

/// Fires a world of this land expects in its week, before the weather
/// (savanna and dry scrub most, rainforest and tundra hardly ever).
pub(crate) fn land_rate(b: Biome) -> f64 {
    match b {
        Biome::Savanna => 1.6,
        Biome::Mediterranean => 1.3,
        Biome::Steppe => 1.0,
        Biome::Volcanic => 0.5,
        Biome::Highlands => 0.45,
        Biome::Temperate => 0.35,
        Biome::Alpine => 0.3,
        Biome::Desert => 0.25,
        Biome::Islands | Biome::Lagoon => 0.2,
        Biome::Swamp => 0.08,
        Biome::Tundra => 0.06,
        Biome::Tropical | Biome::Bamboo => 0.06,
    }
}

/// The fuel on a tile: class and how much (0..1).
pub fn fuel_of(t: &map::Tile, b: Biome) -> (u8, f32) {
    if t.is_water() || t.kind.is_worked() || matches!(t.kind, Kind::Rock | Kind::Scree | Kind::Sand) {
        return (F_NONE, 0.0);
    }
    let grass_k = match t.kind {
        Kind::DryGrass => 1.0,
        Kind::Meadow => 0.8,
        Kind::Grass => 0.7,
        Kind::Upland => 0.6,
        _ => 0.0,
    };
    match t.prop {
        Prop::Tree { species, .. } => match species.kind() {
            TreeKind::Conifer => {
                if matches!(species, map::TreeSpecies::Palm | map::TreeSpecies::FanPalm | map::TreeSpecies::Cypress) {
                    (F_BROADLEAF, 0.6)
                } else {
                    (F_CONIFER, 1.0)
                }
            }
            TreeKind::Deciduous => (F_BROADLEAF, if matches!(b, Biome::Tropical | Biome::Bamboo | Biome::Swamp) { 0.45 } else { 0.75 }),
            TreeKind::Succulent => (F_SUCCULENT, 0.2),
        },
        Prop::Sapling { .. } => (F_SCRUB, 0.6),
        Prop::Snag { variant, .. } if variant & SNAG_CHARRED == 0 => (F_DEAD, 0.9),
        Prop::Log(v) if v >= 100 || v & LOG_CHARRED == 0 => (F_DEAD, 0.7),
        Prop::Scrub(v) => (F_SCRUB, 0.55 + 0.12 * ((v >> 2) & 3) as f32),
        Prop::Bush(_) => (F_SCRUB, 0.6),
        Prop::TallGrass(_) => (F_GRASS, 0.9),
        Prop::Meadow(_) => (F_GRASS, 0.75),
        Prop::Reeds(_) => (F_GRASS, 0.3),
        Prop::None if grass_k > 0.0 => {
            // Short grass carries a fire only where it dries: the savanna, the
            // steppe, the Mediterranean summer; a lawn-green temperate field
            // hardly does.
            let k = match b {
                Biome::Savanna | Biome::Steppe | Biome::Mediterranean | Biome::Desert => 1.0,
                Biome::Volcanic | Biome::Highlands => 0.6,
                _ => 0.4,
            };
            (F_GRASS, grass_k * 0.6 * k)
        }
        _ => (F_NONE, 0.0),
    }
}

/// How fast flame passes into a tile of this class (per ten-second tick, at
/// dryness 1 and no wind).
fn spread_base(f: u8) -> f32 {
    match f {
        F_GRASS => 0.42,
        F_SCRUB => 0.30,
        F_DEAD => 0.26,
        F_CONIFER => 0.18,
        F_BROADLEAF => 0.12,
        F_SUCCULENT => 0.04,
        _ => 0.0,
    }
}

/// How long a tile of this class flames (real seconds), before jitter.
fn burn_secs(f: u8, crown: bool) -> f32 {
    match f {
        F_GRASS => 45.0,
        F_SCRUB => 140.0,
        F_DEAD => 320.0,
        F_CONIFER => if crown { 200.0 } else { 360.0 },
        F_BROADLEAF => if crown { 220.0 } else { 420.0 },
        F_SUCCULENT => 120.0,
        _ => 30.0,
    }
}

fn level(t: &map::Tile) -> f32 {
    (t.corner[0] as f32 + t.corner[1] as f32 + t.corner[2] as f32 + t.corner[3] as f32) * 0.25
}

const N8: [(i32, i32); 8] = [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (-1, -1), (1, -1), (-1, 1)];

impl Sim {
    /// Stage 3: the weather the fires feel (the wallpaper calls this with the
    /// land's own translation of the weather, beside `set_sky`).
    pub fn set_fire_air(&mut self, wind_kmh: f32, wind_from_deg: Option<f32>, month: u8) {
        let a = &mut self.nature.fire.air;
        a.set = true;
        if wind_kmh.is_finite() {
            a.wind_kmh = wind_kmh.clamp(0.0, 120.0);
        }
        if let Some(d) = wind_from_deg.filter(|d| d.is_finite()) {
            a.wind_from = d.rem_euclid(360.0);
        }
        a.month = month.clamp(1, 12);
    }

    /// Called from `set_sky`: heat and storms for the fires.
    pub(crate) fn fire_sky(&mut self, heat: f32, storm: bool) {
        self.nature.fire.air.heat = heat.clamp(0.0, 1.0);
        self.nature.fire.air.storm = storm;
    }

    /// The wind, blowing **to**, in map space (x east, y south), km/h.
    pub fn fire_wind(&self) -> (f32, f32) {
        let a = &self.nature.fire.air;
        let (from, kmh) = if a.set {
            (a.wind_from, a.wind_kmh)
        } else {
            // The land's prevailing wind when the wallpaper has told nothing.
            (360.0 * hash01(self.seed, 0, 0, 0xF1) , 10.0 + 10.0 * hash01(self.seed, 0, 0, 0xF2))
        };
        let r = from.to_radians();
        // From the north (0) blows to the south (+y).
        (-r.sin() * kmh, r.cos() * kmh)
    }

    /// How dry the land is right now, 0..1: its climate, the season, a heat
    /// wave, and rain.
    pub fn fire_dryness(&self) -> f32 {
        let a = &self.nature.fire.air;
        let base = land_dry(self.map.biome);
        // Summer peaks in July (the sky is the user's own hemisphere).
        let m = a.month as f32;
        let summer = 0.5 + 0.5 * (((m - 7.0) / 6.0) * std::f32::consts::PI).cos();
        let season = match self.map.biome {
            // The tropics have their own wet and dry seasons; keep it level.
            Biome::Tropical | Biome::Bamboo | Biome::Savanna | Biome::Islands | Biome::Lagoon => 0.85,
            _ => 0.55 + 0.45 * summer,
        };
        let mut d = base * season * (1.0 + 0.6 * a.heat);
        if self.people.wet {
            d *= 0.15;
        }
        d.clamp(0.0, 1.0)
    }

    /// B251 stage 3: one sim step of the fires (from `nature_step`).
    pub(crate) fn wildfire_step(&mut self) {
        let rt = self.ending.real_secs;
        if self.nature.fire.last_tick <= 0.0 {
            self.nature.fire.last_tick = (rt / FIRE_TICK).floor() * FIRE_TICK;
            self.nature.fire.last_check = (rt / CHECK).floor() as i64;
            return;
        }
        let t0 = std::time::Instant::now();
        let mut n = 0;
        let mut ran = false;
        while self.nature.fire.last_tick + FIRE_TICK <= rt + 1e-9 && n < MAX_TICKS {
            let t = self.nature.fire.last_tick + FIRE_TICK;
            self.nature.fire.last_tick = t;
            let slot = (t / CHECK).floor() as i64;
            if slot > self.nature.fire.last_check {
                self.nature.fire.last_check = slot;
                if !self.ending_underway() {
                    self.fire_check(slot);
                }
            }
            if self.nature.fire.active() {
                self.fire_tick(t);
                ran = true;
            }
            n += 1;
        }
        if self.nature.fire.last_tick + FIRE_TICK <= rt {
            // A long gap: catch the clock up without replaying it.
            self.nature.fire.last_tick = (rt / FIRE_TICK).floor() * FIRE_TICK;
            self.nature.fire.last_check = (rt / CHECK).floor() as i64;
        }
        let drop_keep = rt - DROP_SHOW;
        self.nature.fire.drops.retain(|d| d.t >= drop_keep);
        if ran {
            let us = t0.elapsed().as_micros() as u64;
            let st = &mut self.nature.fire.stats;
            st.last_tick_us = us;
            st.max_tick_us = st.max_tick_us.max(us);
        }
    }

    /// After a load: the clock and the transient picture.
    pub(crate) fn wildfire_restore(&mut self) {
        self.nature.fire.drops.clear();
        if self.nature.fire.last_tick <= 0.0 {
            let rt = self.ending.real_secs;
            self.nature.fire.last_tick = (rt / FIRE_TICK).floor() * FIRE_TICK;
            self.nature.fire.last_check = (rt / CHECK).floor() as i64;
        }
    }

    /// Every ten real minutes: does a fire start somewhere?
    fn fire_check(&mut self, slot: i64) {
        let fs = &self.nature.fire;
        if !fs.burning.is_empty() || !fs.lot_burns.is_empty() {
            return;
        }
        let rt = self.ending.real_secs;
        if fs.last_out > 0.0 && rt - fs.last_out < QUIET_AFTER {
            return;
        }
        if self.settlers.is_active() || self.lots.len() < 4 {
            return;
        }
        let dry = self.fire_dryness();
        let air = fs.air;
        let biome = self.map.biome;
        let rate = land_rate(biome) * (1.0 + 2.5 * air.heat as f64) * (dry as f64 / land_dry(biome).max(0.05) as f64).clamp(0.1, 1.6);
        let p_spark = rate / CHECKS_PER_WORLD;
        // A thunderstorm: about one storm in four sets a dry land alight.
        let p_light = if air.storm { 0.02 * land_dry(biome) as f64 * if self.people.wet { 0.5 } else { 1.0 } } else { 0.0 };
        let u = hash01(self.seed, slot as i32, (slot >> 31) as i32, 0xF100) as f64;
        let cause = if u < p_light {
            CAUSE_LIGHTNING
        } else if u < p_light + p_spark {
            if air.heat > 0.4 { CAUSE_HEAT } else { CAUSE_SPARK }
        } else {
            return;
        };
        if let Some((x, y)) = self.wildfire_site(slot, cause) {
            self.start_fire(x, y, cause);
        }
    }

    /// Where a fire of this cause starts: lightning on high ground in a wood,
    /// a spark near a track at the wild's edge, heat in the driest fuel.
    fn wildfire_site(&self, slot: i64, cause: u8) -> Option<(i32, i32)> {
        let (cover, _) = self.nature_cover();
        let (w, h) = (self.map.w, self.map.h);
        let mut best: Option<(f32, (i32, i32))> = None;
        for i in 0..80u64 {
            let hh = mix(self.seed ^ (slot as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ i.wrapping_mul(0xC2B2_AE3D_27D4_EB4F) ^ 0xF17E);
            let x = (hh % w as u64) as i32;
            let y = ((hh >> 24) % h as u64) as i32;
            if x < 2 || y < 2 || x >= w - 2 || y >= h - 2 {
                continue;
            }
            let t = self.map.at(x, y);
            let (f, amt) = fuel_of(&t, self.map.biome);
            if f == F_NONE || amt < 0.3 || !self.nature_ground_ok(x, y, &cover) {
                continue;
            }
            // Not in the town: at least four tiles from a lot.
            let near_lot = (-4..=4).any(|dy| (-4..=4).any(|dx| {
                let (nx, ny) = (x + dx, y + dy);
                self.map.in_bounds(nx, ny) && cover[(ny * w + nx) as usize] & 5 != 0
            }));
            if near_lot {
                continue;
            }
            let score = match cause {
                CAUSE_LIGHTNING => level(&t) + if matches!(f, F_CONIFER | F_BROADLEAF | F_DEAD) { 3.0 } else { 0.0 },
                CAUSE_SPARK => {
                    let lane = (-3..=3).any(|dy| (-3..=3).any(|dx| self.map.in_bounds(x + dx, y + dy) && self.map.at(x + dx, y + dy).kind.is_lane()));
                    amt + if lane { 2.0 } else { 0.0 }
                }
                _ => amt + if f == F_GRASS || f == F_SCRUB { 1.0 } else { 0.0 },
            } + 0.3 * ((hh >> 50) & 0xFF) as f32 / 255.0;
            if best.is_none_or(|b| score > b.0) {
                best = Some((score, (x, y)));
            }
        }
        best.map(|b| b.1)
    }

    /// B251 stage 3 tool/test hook: start a wildfire at this tile now.
    pub fn ignite_wildfire(&mut self, x: i32, y: i32) -> bool {
        if self.nature.fire.last_tick <= 0.0 {
            let rt = self.ending.real_secs;
            self.nature.fire.last_tick = (rt / FIRE_TICK).floor() * FIRE_TICK;
            self.nature.fire.last_check = (rt / CHECK).floor() as i64;
        }
        if !self.map.in_bounds(x, y) || fuel_of(&self.map.at(x, y), self.map.biome).0 == F_NONE {
            return false;
        }
        self.start_fire(x, y, CAUSE_STAGED);
        true
    }

    fn start_fire(&mut self, x: i32, y: i32, cause: u8) {
        let rt = self.ending.real_secs;
        let fs = &mut self.nature.fire;
        fs.next_id = fs.next_id.wrapping_add(1).max(1);
        let id = fs.next_id;
        fs.fires.push(Fire { id, start: rt, origin: (x, y), cause, burned: 0, peak: 1, lots_lost: 0, out_at: 0.0, told: 0, dispatched: false, contain: 0.0 });
        fs.stats.fires += 1;
        let t = self.map.at(x, y);
        let (f, _) = fuel_of(&t, self.map.biome);
        self.ignite(x, y, f, false, id, rt);
        let line = match cause {
            CAUSE_LIGHTNING => "lightning strikes the dry woods outside town: a thin column of smoke rises over the trees",
            CAUSE_HEAT => "in the heat, the dry brush outside town has caught: smoke is rising from the scrub",
            CAUSE_SPARK => "a spark at the wild's edge has caught in the dry grass: smoke rises beyond the last houses",
            _ => "a grass fire has started outside town",
        };
        self.push_story_t(crate::chronicle::Topic::Fire, 0, line);
    }

    fn ignite(&mut self, x: i32, y: i32, f: u8, crown: bool, fire: u16, t: f64) {
        let j = hash01(self.seed, x, y, 0xF2 ^ (t as u64));
        let dur = burn_secs(f, crown) * (0.75 + 0.5 * j);
        self.nature.fire.burning.insert((x, y), Burn { since: t, dur, crown, fuel: f, fire });
        self.mark_changed(x, y);
    }

    /// One ten-second tick of every fire.
    fn fire_tick(&mut self, t: f64) {
        let biome = self.map.biome;
        let dry = self.fire_dryness();
        let wind = self.fire_wind();
        let wkmh = (wind.0 * wind.0 + wind.1 * wind.1).sqrt();
        let wdir = norm(wind.0, wind.1);
        let rain = self.people.wet;
        let tick = (t / FIRE_TICK).round() as u64;
        // Containment: every crew on the line, every engine pumping, the rain
        // and the land's own breaks (lanes, water, fields) close the edge a
        // little each tick; drops add theirs as they land.
        {
            let mut effort: BTreeMap<u16, f32> = BTreeMap::new();
            for u in &self.nature.fire.units {
                let e = match (u.kind, u.act) {
                    (U_CREW, A_WORK) => 0.0010,
                    (U_VOLUNTEER, A_WORK) => 0.0006,
                    (U_ENGINE, A_WORK) => 0.0005,
                    _ => 0.0,
                };
                *effort.entry(u.fire).or_insert(0.0) += e;
            }
            for f in self.nature.fire.fires.iter_mut().filter(|f| f.out_at == 0.0) {
                let base = if f.dispatched { 0.0004 } else { 0.0001 };
                let wet = if rain { 0.02 } else { 0.0 };
                f.contain = (f.contain + base + wet + effort.get(&f.id).copied().unwrap_or(0.0)).min(1.0);
            }
        }
        let contain: BTreeMap<u16, f32> = self.nature.fire.fires.iter().map(|f| (f.id, f.contain)).collect();
        // Where the crews and the drops hold the line.
        let mut guard: Vec<(f32, f32, f32)> = Vec::new();
        for u in &self.nature.fire.units {
            if matches!(u.kind, U_CREW | U_VOLUNTEER) && u.act == A_WORK {
                let (ux, uy, _) = u.pos(t);
                guard.push((ux, uy, if u.kind == U_CREW { 2.2 } else { 1.6 }));
            }
        }
        let wet_now = |k: &(i32, i32), wet: &BTreeMap<(i32, i32), f64>| wet.get(k).is_some_and(|&until| until > t);
        let guarded = |x: i32, y: i32| guard.iter().any(|&(gx, gy, r)| (x as f32 + 0.5 - gx).powi(2) + (y as f32 + 0.5 - gy).powi(2) < r * r);

        // 1. Spread from every flaming tile.
        let burning: Vec<((i32, i32), Burn)> = self.nature.fire.burning.iter().map(|(k, b)| (*k, *b)).collect();
        let (cover, _) = self.nature_cover();
        let mut catch: Vec<((i32, i32), u8, bool, u16)> = Vec::new();
        let mut lot_hits: Vec<((i32, i32), u16)> = Vec::new();
        for &((x, y), b) in &burning {
            let age = (t - b.since) as f32;
            let flaming = age < b.dur * 0.8;
            if !flaming {
                continue;
            }
            // A fire takes a little while to get going on a tile.
            let ramp = (age / 20.0).clamp(0.3, 1.0);
            let held = contain.get(&b.fire).copied().unwrap_or(0.0);
            let free = (1.0 - held).max(0.0).powf(1.5);
            if free <= 0.0 {
                continue;
            }
            let lb = level(&self.map.at(x, y));
            for (k, &(dx, dy)) in N8.iter().enumerate() {
                let (nx, ny) = (x + dx, y + dy);
                if !self.map.in_bounds(nx, ny) || self.nature.fire.burning.contains_key(&(nx, ny)) {
                    continue;
                }
                let nt = self.map.at(nx, ny);
                let ci = (ny * self.map.w + nx) as usize;
                if cover[ci] & 1 != 0 {
                    lot_hits.push(((nx, ny), b.fire));
                    continue;
                }
                if cover[ci] != 0 {
                    continue;
                }
                let (f, amt) = fuel_of(&nt, biome);
                if f == F_NONE || wet_now(&(nx, ny), &self.nature.fire.wet) {
                    continue;
                }
                let (ux, uy) = norm(dx as f32, dy as f32);
                let along = ux * wdir.0 + uy * wdir.1;
                let wind_k = (0.85 * (wkmh / 15.0) * along).exp().clamp(0.12, 6.0);
                let slope_k = (1.0 + 0.4 * (level(&nt) - lb)).clamp(0.5, 2.2);
                let diag = if k >= 4 { 0.7 } else { 1.0 };
                let crown_k = if b.crown && matches!(f, F_CONIFER | F_BROADLEAF) { 2.0 } else { 1.0 };
                let mut p = spread_base(f) * amt * dry.powf(1.2) * 1.5 * wind_k * slope_k * diag * crown_k * ramp * free;
                if rain {
                    p *= 0.1;
                }
                if guarded(nx, ny) {
                    p *= 0.06;
                }
                let u = hash01(self.seed, nx, ny, 0xF3 ^ tick.wrapping_mul(31) ^ (k as u64) << 40);
                if u < p {
                    // Crown fire: a dry, windy day in a wood, or a crown fire
                    // running on into the next crowns.
                    let tree = matches!(f, F_CONIFER | F_BROADLEAF);
                    let crown_p = if !tree {
                        0.0
                    } else if b.crown {
                        if f == F_CONIFER { 0.8 } else { 0.45 }
                    } else {
                        let hot = ((wkmh - 18.0) / 25.0).clamp(0.0, 1.0) * 0.6 + ((dry - 0.6) / 0.4).clamp(0.0, 1.0) * 0.4;
                        hot * if f == F_CONIFER { 0.7 } else { 0.35 }
                    };
                    let crown = hash01(self.seed, nx, ny, 0xF4 ^ tick) < crown_p;
                    catch.push(((nx, ny), f, crown, b.fire));
                }
            }
            // Spotting: a crown fire throws embers ahead of it on the wind.
            if b.crown && wkmh > 15.0 && hash01(self.seed, x, y, 0xF5 ^ tick) < 0.05 * (wkmh / 25.0).min(2.0) * free {
                let d = 2.0 + 3.0 * hash01(self.seed, x, y, 0xF6 ^ tick);
                let (sx, sy) = ((x as f32 + 0.5 + wdir.0 * d).floor() as i32, (y as f32 + 0.5 + wdir.1 * d).floor() as i32);
                if self.map.in_bounds(sx, sy) && !self.nature.fire.burning.contains_key(&(sx, sy)) {
                    let ci = (sy * self.map.w + sx) as usize;
                    let (f, amt) = fuel_of(&self.map.at(sx, sy), biome);
                    if cover[ci] == 0 && f != F_NONE && amt > 0.3 && !wet_now(&(sx, sy), &self.nature.fire.wet) && !guarded(sx, sy) {
                        catch.push(((sx, sy), f, false, b.fire));
                    }
                }
            }
        }
        for (k, f, crown, fire) in catch {
            if !self.nature.fire.burning.contains_key(&k) {
                self.ignite(k.0, k.1, f, crown, fire, t);
            }
        }

        // 2. The town's edge: a house beside the flames may catch.
        for ((x, y), fire) in lot_hits {
            let Some(li) = self.lots.iter().position(|l| x >= l.x && y >= l.y && x < l.x + l.w && y < l.y + l.h) else {
                continue;
            };
            let l = &self.lots[li];
            if self.nature.fire.lot_burns.iter().any(|b| b.x == l.x && b.y == l.y) {
                continue;
            }
            let crews_near = self.nature.fire.units.iter().any(|u| {
                let (ux, uy, _) = u.pos(t);
                matches!(u.kind, U_CREW | U_ENGINE | U_VOLUNTEER) && (ux - x as f32).abs() + (uy - y as f32).abs() < 6.0
            });
            let mut p = 0.015 * dry * if wkmh > 25.0 { 2.0 } else { 1.0 };
            if crews_near {
                p *= 0.08;
            }
            if rain {
                p *= 0.1;
            }
            if hash01(self.seed, l.x, l.y, 0xF7 ^ tick) < p {
                let (lx, ly, lw, lh, storeys) = (l.x, l.y, l.w, l.h, l.storeys);
                self.nature.fire.lot_burns.push(LotBurn { x: lx, y: ly, w: lw, h: lh, since: t, storeys, fire });
                if let Some(fr) = self.nature.fire.fires.iter_mut().find(|f| f.id == fire) {
                    if fr.told & 8 == 0 {
                        fr.told |= 8;
                        let street = self.street_at(lx, ly);
                        self.push_story_t(
                            crate::chronicle::Topic::Fire,
                            0,
                            format!("the wildfire has reached the edge of town: a house on {street} is alight and the street is evacuated"),
                        );
                    }
                }
            }
        }

        // 3. Burning tiles burn out (sooner under the hoses and in the rain).
        let mut out: Vec<(i32, i32)> = Vec::new();
        for &((x, y), b) in &burning {
            let age = (t - b.since) as f32;
            let mut end = b.dur;
            if rain {
                end *= 0.4;
            }
            let hosed = guarded(x, y) && hash01(self.seed, x, y, 0xF8 ^ tick) < 0.35;
            if age >= end || hosed || wet_now(&(x, y), &self.nature.fire.wet) {
                out.push((x, y));
            }
        }
        for k in out {
            if let Some(b) = self.nature.fire.burning.remove(&k) {
                self.burn_out(k.0, k.1, b, t);
            }
        }

        // 4. Houses that have burned long enough fall in.
        let fallen: Vec<LotBurn> = self.nature.fire.lot_burns.iter().filter(|b| t - b.since >= LOT_BURN).copied().collect();
        if !fallen.is_empty() {
            self.nature.fire.lot_burns.retain(|b| t - b.since < LOT_BURN);
            for b in fallen {
                self.nature.burnt_lots.push((b.x, b.y, b.w, b.h));
                if self.remove_lots_in(b.x, b.y, b.w, b.h) > 0 {
                    self.nature.fire.stats.lots_lost += 1;
                    if let Some(fr) = self.nature.fire.fires.iter_mut().find(|f| f.id == b.fire) {
                        fr.lots_lost += 1;
                    }
                }
            }
            // The footprint compare picks the plots up as burnt-out ground.
            let (cover2, cover_h) = self.nature_cover();
            if self.nature.cover.len() == cover2.len() {
                self.nature_bare(&cover2);
            }
            self.nature.cover = cover2;
            self.nature.cover_h = cover_h;
            self.nature.cover_sig = 0;
        }

        // 5. The fires' own story and the response.
        self.fire_progress(t);
        self.fire_units(t);
        let wet_keep = t;
        self.nature.fire.wet.retain(|_, until| *until > wet_keep);
    }

    /// A tile's flames have passed: what is left, and nature takes it on.
    fn burn_out(&mut self, x: i32, y: i32, b: Burn, t: f64) {
        let tile = self.map.at(x, y);
        let now = self.nature_now();
        let biome = self.map.biome;
        let j = hash01(self.seed, x, y, 0xF9);
        let base_kind = self.nature.cells.get(&(x, y)).map_or(tile.kind, |c| c.base_kind);
        let base_kind = if matches!(base_kind, Kind::DryGrass) && !matches!(biome, Biome::Savanna | Biome::Steppe | Biome::Desert) {
            Kind::Grass
        } else {
            base_kind
        };
        let tree = match tile.prop {
            Prop::Tree { species, .. } | Prop::Snag { species, .. } => Some(species),
            _ => None,
        };
        let survives = matches!(b.fuel, F_BROADLEAF | F_CONIFER) && !b.crown && j < 0.5;
        if let Some(fr) = self.nature.fire.fires.iter_mut().find(|f| f.id == b.fire) {
            fr.burned += 1;
        }
        self.nature.fire.stats.tiles_burned += 1;
        if survives {
            // A ground fire: the old tree takes the scorch and lives; the
            // undergrowth is gone.
            self.mark_changed(x, y);
            return;
        }
        // The wind the front ran with (an octant, 1..=8; 0 = none) shapes the
        // scar's edge: its fingers reach downwind.
        let (wx, wy) = self.fire_wind();
        let oct = if wx * wx + wy * wy > 1.0 {
            1 + ((wy.atan2(wx).to_degrees().rem_euclid(360.0) + 22.5) / 45.0) as u8 % 8
        } else {
            0
        };
        let (cell, prop, kind) = match tree {
            Some(species) if matches!(b.fuel, F_BROADLEAF | F_CONIFER | F_DEAD) => {
                let c = Cell { since: now, life: Life::Dying, cause: CAUSE_BURNED, species, base_kind, shown: tile.prop, shown_kind: tile.kind, size: oct };
                let (p, k) = nature::look(self.seed, biome, x, y, &c, now);
                (c, p, k)
            }
            _ => {
                let species = nature::pioneer(biome, self.nature_wet(x, y), hash01(self.seed, x, y, 0xB1));
                let c = Cell { since: now, life: Life::Rewild, cause: CAUSE_BURNED, species, base_kind, shown: tile.prop, shown_kind: tile.kind, size: oct };
                let (p, k) = nature::look(self.seed, biome, x, y, &c, now);
                (c, p, k)
            }
        };
        let mut nt = tile;
        nt.prop = prop;
        nt.kind = kind;
        self.map.set(x, y, nt);
        self.mark_changed(x, y);
        self.mark_ring(x, y);
        self.nature.cells.insert((x, y), Cell { shown: prop, shown_kind: kind, ..cell });
        let _ = t;
    }

    /// The feed's beats for each fire, and a fire's end.
    fn fire_progress(&mut self, t: f64) {
        let mut counts: BTreeMap<u16, u32> = BTreeMap::new();
        for b in self.nature.fire.burning.values() {
            *counts.entry(b.fire).or_insert(0) += 1;
        }
        // A house still burning keeps its fire going.
        for b in &self.nature.fire.lot_burns {
            *counts.entry(b.fire).or_insert(0) += 1;
        }
        let crown_any = self.nature.fire.burning.values().any(|b| b.crown);
        let era = self.era();
        let mut lines: Vec<String> = Vec::new();
        let mut dispatch: Vec<u16> = Vec::new();
        for f in self.nature.fire.fires.iter_mut() {
            if f.out_at > 0.0 {
                continue;
            }
            let n = counts.get(&f.id).copied().unwrap_or(0);
            f.peak = f.peak.max(n);
            let age = t - f.start;
            if !f.dispatched && (age >= SPOTTED_AFTER || n >= 8) {
                f.dispatched = true;
                dispatch.push(f.id);
                lines.push(match era {
                    Era::Settlement | Era::Village => "the smoke is seen from the village: volunteers run out with beaters and buckets".into(),
                    Era::Town => "the fire bell rings: the engine and its crew turn out for the fire beyond the last houses".into(),
                    _ => "a wildfire is burning outside the city: engines are on the way and water bombers are called in".into(),
                });
            }
            if f.contain >= 0.5 && f.told & 16 == 0 && n > 0 {
                f.told |= 16;
                lines.push("the crews have the wildfire half contained: the flanks are held and the drops are slowing the head".into());
            }
            if f.contain >= 1.0 && f.told & 32 == 0 && n > 0 {
                f.told |= 32;
                lines.push("the wildfire is contained: a black line ringed by crews, the last of it burning itself out inside".into());
            }
            if n >= 30 && f.told & 2 == 0 {
                f.told |= 2;
                lines.push("the wildfire runs before the wind: flames race through the dry grass and scrub".into());
            }
            if crown_any && f.told & 4 == 0 {
                f.told |= 4;
                lines.push("the fire has climbed into the crowns: whole trees go up and embers fly ahead of it".into());
            }
            if n == 0 && f.burned > 0 {
                f.out_at = t;
                let ha = f.burned as f32 * 12.25 / 10_000.0;
                let size = if ha >= 1.0 { format!("{ha:.1} hectares") } else { format!("{:.0} square metres", f.burned as f32 * 12.25) };
                lines.push(if f.lots_lost > 0 {
                    format!("the wildfire is out: {size} burned and {} house{} lost at the edge of town", f.lots_lost, if f.lots_lost == 1 { "" } else { "s" })
                } else {
                    format!("the wildfire is out: {size} of land burned black; the crews damp down the last embers")
                });
            } else if n == 0 && age > 120.0 {
                // It never took.
                f.out_at = t;
            }
        }
        for l in lines {
            self.push_story_t(crate::chronicle::Topic::Fire, 0, l);
        }
        for id in dispatch {
            self.wildfire_incident(id, t);
        }
        if let Some(last) = self.nature.fire.fires.iter().filter(|f| f.out_at > 0.0).map(|f| f.out_at).fold(None, |a: Option<f64>, b| Some(a.map_or(b, |a| a.max(b)))) {
            if self.nature.fire.burning.is_empty() {
                self.nature.fire.last_out = self.nature.fire.last_out.max(last);
            }
        }
        // Old fires are forgotten once their crews are home.
        let units = &self.nature.fire.units;
        self.nature.fire.fires.retain(|f| f.out_at == 0.0 || units.iter().any(|u| u.fire == f.id) || t - f.out_at < 600.0);
    }

    /// The alarm: send the response for fire `id` (the integration seam with
    /// the city's fire service; see the module docs).
    pub fn wildfire_incident(&mut self, id: u16, t: f64) {
        let era = self.era();
        let home = self.fire_home();
        let Some(front) = self.fire_front(id, home) else { return };
        match era {
            Era::Settlement | Era::Village => {
                for i in 0..5u8 {
                    let start = (home.0 + (i as i32 % 3) - 1, home.1 + (i as i32 / 3));
                    if let Some(u) = self.walker(U_VOLUNTEER, id, i, start, front, t + i as f64 * 4.0) {
                        self.nature.fire.units.push(u);
                    }
                }
            }
            _ => {
                let engines = if era >= Era::City { 2 } else { 1 };
                for e in 0..engines {
                    if let Some(u) = self.engine_to(id, e as u8, home, front, t + e as f64 * 25.0) {
                        self.nature.fire.units.push(u);
                    }
                }
                if era >= Era::City {
                    let water = self.scoop_point(front);
                    for b in 0..2u8 {
                        let entry = water;
                        self.nature.fire.units.push(Unit {
                            kind: U_BOMBER,
                            act: A_AWAY,
                            fire: id,
                            idx: b,
                            // The bombers fly in from their base: the first drop
                            // a few minutes after the call.
                            t0: t,
                            dur: 150.0 + 70.0 * b as f32,
                            from: entry,
                            to: entry,
                            path: Vec::new(),
                            speed: 0.0,
                            home: water,
                            target: front,
                        });
                    }
                }
            }
        }
    }

    /// Where the town's response sets out from: the town hall, else the
    /// church or the first lot, else the founding focus.
    pub(crate) fn fire_home(&self) -> (i32, i32) {
        let pick = self
            .lots
            .iter()
            .find(|l| l.kind == crate::LotKind::Hall)
            .or_else(|| self.lots.iter().find(|l| l.kind == crate::LotKind::Church))
            .or_else(|| self.lots.first());
        match pick {
            Some(l) => (l.x + l.w / 2, l.y + l.h / 2),
            None => (self.focus.0 as i32, self.focus.1 as i32),
        }
    }

    /// The burning tile of fire `id` nearest to `p` (the head facing the town).
    fn fire_front(&self, id: u16, p: (i32, i32)) -> Option<(i32, i32)> {
        self.nature
            .fire
            .burning
            .iter()
            .filter(|(_, b)| b.fire == id)
            .min_by_key(|(k, _)| (k.0 - p.0).pow(2) + (k.1 - p.1).pow(2))
            .map(|(k, _)| *k)
    }

    /// A walking firefighter from `start` to a safe tile beside `target`.
    fn walker(&self, kind: u8, fire: u16, idx: u8, start: (i32, i32), target: (i32, i32), t: f64) -> Option<Unit> {
        let start = self.walk_tile_near(start)?;
        let stand = self.stand_tile(target, start, idx)?;
        let path = crate::grid::route_walk(&self.map, start, stand, self.seed ^ idx as u64, &Default::default())?;
        if path.len() > 140 {
            return None;
        }
        let s = (start.0 as f32 + 0.5, start.1 as f32 + 0.5);
        Some(Unit {
            kind,
            act: A_TRAVEL,
            fire,
            idx,
            t0: t,
            dur: 0.0,
            from: s,
            to: (stand.0 as f32 + 0.5, stand.1 as f32 + 0.5),
            path,
            // A firefighter hurrying with kit: 1.6 m/s, 0.45 tiles a second.
            speed: if kind == U_CREW { 0.45 } else { 0.4 },
            home: s,
            target,
        })
    }

    /// A walkable tile at or near `p`.
    pub(crate) fn walk_tile_near(&self, p: (i32, i32)) -> Option<(i32, i32)> {
        let (cover, _) = self.nature_cover();
        for r in 0..6i32 {
            for dy in -r..=r {
                for dx in -r..=r {
                    if dx.abs().max(dy.abs()) != r {
                        continue;
                    }
                    let (x, y) = (p.0 + dx, p.1 + dy);
                    if !self.map.in_bounds(x, y) {
                        continue;
                    }
                    let t = self.map.at(x, y);
                    let ci = (y * self.map.w + x) as usize;
                    if !t.is_water() && cover[ci] & 1 == 0 && t.relief() < 3 && !t.prop.is_tree() {
                        return Some((x, y));
                    }
                }
            }
        }
        None
    }

    /// A tile to stand on beside `target`, on the side `from` comes from, not
    /// burning, not water, not under a building.
    pub(crate) fn stand_tile(&self, target: (i32, i32), from: (i32, i32), idx: u8) -> Option<(i32, i32)> {
        let (cover, _) = self.nature_cover();
        let mut best: Option<(i32, (i32, i32))> = None;
        for dy in -2..=2i32 {
            for dx in -2..=2i32 {
                if dx.abs().max(dy.abs()) == 0 {
                    continue;
                }
                let (x, y) = (target.0 + dx, target.1 + dy);
                if !self.map.in_bounds(x, y) || self.nature.fire.burning.contains_key(&(x, y)) {
                    continue;
                }
                let t = self.map.at(x, y);
                let ci = (y * self.map.w + x) as usize;
                if t.is_water() || cover[ci] & 1 != 0 || t.relief() >= 3 {
                    continue;
                }
                let d = (x - from.0).pow(2) + (y - from.1).pow(2) + ((dx * 7 + dy * 3 + idx as i32 * 5).rem_euclid(5));
                if best.is_none_or(|b| d < b.0) {
                    best = Some((d, (x, y)));
                }
            }
        }
        best.map(|b| b.1)
    }

    /// An engine from the home lane to the lane nearest the fire's front.
    fn engine_to(&self, fire: u16, idx: u8, home: (i32, i32), front: (i32, i32), t: f64) -> Option<Unit> {
        let a = self.lane_near(home, 12)?;
        let b = self.lane_near(front, 14)?;
        let path = crate::grid::route_lanes(&self.map, a, b, self.seed ^ 0xE6 ^ idx as u64, &Default::default())?;
        let s = (a.0 as f32 + 0.5, a.1 as f32 + 0.5);
        Some(Unit {
            kind: U_ENGINE,
            act: A_TRAVEL,
            fire,
            idx,
            t0: t,
            dur: 0.0,
            from: s,
            to: (b.0 as f32 + 0.5, b.1 as f32 + 0.5),
            // Under lights through town: about 40 km/h, three tiles a second.
            speed: 3.2,
            path,
            home: s,
            target: front,
        })
    }

    fn lane_near(&self, p: (i32, i32), max_r: i32) -> Option<(i32, i32)> {
        for r in 0..=max_r {
            let mut best: Option<(i32, (i32, i32))> = None;
            for dy in -r..=r {
                for dx in -r..=r {
                    if dx.abs().max(dy.abs()) != r {
                        continue;
                    }
                    let (x, y) = (p.0 + dx, p.1 + dy);
                    if self.map.in_bounds(x, y) && matches!(self.map.at(x, y).kind, Kind::Road | Kind::Paved | Kind::Gravel | Kind::Dirt) {
                        let d = dx * dx + dy * dy;
                        if best.is_none_or(|b| d < b.0) {
                            best = Some((d, (x, y)));
                        }
                    }
                }
            }
            if let Some(b) = best {
                return Some(b.1);
            }
        }
        None
    }

    /// Where a water bomber scoops: the water nearest the fire, else the edge
    /// of the map on the far side from the town (its base).
    fn scoop_point(&self, front: (i32, i32)) -> (f32, f32) {
        let mut best: Option<(i32, (i32, i32))> = None;
        let (w, h) = (self.map.w, self.map.h);
        let mut y = 0;
        while y < h {
            let mut x = 0;
            while x < w {
                let t = self.map.at(x, y);
                if t.is_water() {
                    // A scooper needs a straight run of open water.
                    let run = (0..6).all(|k| self.map.in_bounds(x + k, y) && self.map.at(x + k, y).is_water());
                    if run {
                        let d = (x - front.0).pow(2) + (y - front.1).pow(2);
                        if best.is_none_or(|b| d < b.0) {
                            best = Some((d, (x, y)));
                        }
                    }
                }
                x += 2;
            }
            y += 2;
        }
        match best {
            Some((_, (x, y))) => (x as f32 + 3.0, y as f32 + 0.5),
            None => {
                let (hx, hy) = self.fire_home();
                let dx = front.0 - hx;
                let dy = front.1 - hy;
                if dx.abs() >= dy.abs() {
                    (if dx >= 0 { w as f32 + 30.0 } else { -30.0 }, front.1 as f32)
                } else {
                    (front.0 as f32, if dy >= 0 { h as f32 + 30.0 } else { -30.0 })
                }
            }
        }
    }

    /// Every responder's next move.
    fn fire_units(&mut self, t: f64) {
        let mut units = std::mem::take(&mut self.nature.fire.units);
        // Fires with a crew still out on the line (an engine waits for them).
        let crew_fires: std::collections::BTreeSet<u16> =
            units.iter().filter(|c| c.kind == U_CREW && c.act != A_HOME).map(|c| c.fire).collect();
        let mut spawn: Vec<Unit> = Vec::new();
        let mut drops: Vec<((f32, f32), (f32, f32), f64)> = Vec::new();
        for u in units.iter_mut() {
            let fire_on = self.nature.fire.burning.values().any(|b| b.fire == u.fire);
            match u.kind {
                U_ENGINE => {
                    if u.act == A_TRAVEL && u.arrived(t) {
                        // On scene: the crew climbs down and runs out the hoses.
                        u.act = A_WORK;
                        let at = *u.path.last().unwrap_or(&(u.to.0 as i32, u.to.1 as i32));
                        let front = self.fire_front(u.fire, at).unwrap_or(u.target);
                        for i in 0..3u8 {
                            if let Some(c) = self.walker(U_CREW, u.fire, u.idx * 3 + i, at, front, t + 3.0 + i as f64 * 2.0) {
                                spawn.push(Unit { home: (at.0 as f32 + 0.5, at.1 as f32 + 0.5), ..c });
                            }
                        }
                    } else if u.act == A_WORK && !fire_on {
                        let crew_out = crew_fires.contains(&u.fire) || spawn.iter().any(|c| c.fire == u.fire && c.kind == U_CREW);
                        if !crew_out {
                            // Everyone aboard: back to the station.
                            let mut back = u.path.clone();
                            back.reverse();
                            u.path = back;
                            u.t0 = t;
                            u.act = A_HOME;
                        }
                    }
                }
                U_CREW | U_VOLUNTEER => {
                    let arrived = u.arrived(t);
                    if u.act == A_TRAVEL && arrived {
                        u.act = A_WORK;
                    }
                    if u.act == A_WORK {
                        let (ux, uy, _) = u.pos(t);
                        let here = (ux.floor() as i32, uy.floor() as i32);
                        let near = self.nature.fire.burning.iter().filter(|(_, b)| b.fire == u.fire).min_by_key(|(k, _)| (k.0 - here.0).pow(2) + (k.1 - here.1).pow(2)).map(|(k, _)| *k);
                        match near {
                            Some(k) if (k.0 - here.0).abs().max((k.1 - here.1).abs()) > 2 => {
                                // The fire has moved on: follow the edge, within
                                // reach of the hose from the engine.
                                let reach = ((k.0 as f32 - u.home.0).powi(2) + (k.1 as f32 - u.home.1).powi(2)).sqrt();
                                if reach < 16.0 || u.kind == U_VOLUNTEER {
                                    if let Some(nu) = self.walker(u.kind, u.fire, u.idx, here, k, t) {
                                        *u = Unit { home: u.home, ..nu };
                                    }
                                }
                            }
                            Some(k) => u.target = k,
                            None => {
                                // Out: walk back.
                                let home = (u.home.0.floor() as i32, u.home.1.floor() as i32);
                                if let Some(path) = crate::grid::route_walk(&self.map, here, home, self.seed ^ 0xC0 ^ u.idx as u64, &Default::default()) {
                                    u.path = path;
                                } else {
                                    u.path.clear();
                                }
                                u.t0 = t;
                                u.from = (ux, uy);
                                u.to = u.home;
                                u.dur = 1.0;
                                u.act = A_HOME;
                            }
                        }
                    }
                }
                U_BOMBER => {
                    // Every leg has exact times fixed ahead, so the wallpaper
                    // draws a run from the real clock however the sim batches
                    // its ticks (a 20 s planning step at the month pace).
                    let run_start = u.t0 + u.dur as f64;
                    if u.act == A_AWAY && fire_on && t < run_start - 25.0 {
                        // On the circuit the pilots are given the head (the
                        // side facing the town), until the run is set up.
                        let home = self.fire_home();
                        if let Some(head) = self.fire_front(u.fire, home) {
                            u.target = head;
                        }
                    }
                    if u.act == A_AWAY && t >= run_start {
                        if !fire_on {
                            u.act = A_HOME; // stood down
                            u.dur = 0.0;
                            u.t0 = t;
                            continue;
                        }
                        let (from, to, dur, head) = bomber_run(u.home, u.target);
                        u.from = from;
                        u.to = to;
                        u.t0 = run_start;
                        u.dur = dur;
                        u.speed = head;
                        u.act = A_DROP;
                    }
                    if u.act == A_DROP && u.speed > 0.0 && t >= u.t0 + u.speed as f64 {
                        let (a, b) = drop_line(u.from, u.to, u.target);
                        drops.push((a, b, u.t0 + u.speed as f64));
                        u.speed = 0.0;
                    }
                    if u.act == A_DROP && t >= u.t0 + u.dur as f64 {
                        // Round the circuit and skim the water to refill: the
                        // next run in a few minutes.
                        let start = u.t0 + u.dur as f64;
                        u.from = u.home;
                        u.to = u.home;
                        u.t0 = start;
                        u.dur = 140.0 + 40.0 * hash01(self.seed, u.idx as i32, (start / 60.0) as i32, 0xFB);
                        u.act = A_AWAY;
                    }
                }
                _ => {}
            }
        }
        // Units that are home leave the picture.
        units.retain(|u| !(u.act == A_HOME && u.arrived(t)));
        units.extend(spawn);
        self.nature.fire.units = units;
        for (a, b, at) in drops {
            self.drop_water(a, b, at);
        }
    }

    /// A drop soaks a strip ten tiles long and three wide: flames under it go
    /// out and nothing there catches for a while.
    fn drop_water(&mut self, a: (f32, f32), b: (f32, f32), t: f64) {
        // (`t` is the moment the water left the bomber, a little before this
        // tick; the soak counts from then.)
        self.nature.fire.drops.push(Drop { from: a, to: b, t });
        self.nature.fire.stats.drops += 1;
        // A drop on the head holds a stretch of the edge.
        let near: Vec<u16> = self
            .nature
            .fire
            .burning
            .iter()
            .filter(|(k, _)| {
                let (mx, my) = ((a.0 + b.0) * 0.5, (a.1 + b.1) * 0.5);
                (k.0 as f32 + 0.5 - mx).powi(2) + (k.1 as f32 + 0.5 - my).powi(2) < 64.0
            })
            .map(|(_, b)| b.fire)
            .collect();
        for f in self.nature.fire.fires.iter_mut() {
            if near.contains(&f.id) {
                f.contain = (f.contain + 0.025).min(1.0);
            }
        }
        let len = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt().max(1.0);
        let n = (len * 2.0) as i32;
        let dir = norm(b.0 - a.0, b.1 - a.1);
        let side = (-dir.1, dir.0);
        for s in 0..=n {
            let f = s as f32 / n as f32;
            for w in -3..=3 {
                let x = a.0 + (b.0 - a.0) * f + side.0 * w as f32 * 0.5;
                let y = a.1 + (b.1 - a.1) * f + side.1 * w as f32 * 0.5;
                let k = (x.floor() as i32, y.floor() as i32);
                if self.map.in_bounds(k.0, k.1) {
                    self.nature.fire.wet.insert(k, t + WET_FOR);
                }
            }
        }
    }

    /// For the renderer: what is burning and who is out, at real time `t`.
    pub fn wildfire_view(&self, t: f64) -> Option<WildfireView> {
        let fs = &self.nature.fire;
        if !fs.active() && fs.drops.is_empty() {
            return None;
        }
        let tiles = fs
            .burning
            .iter()
            .map(|(&(x, y), b)| {
                let age = (t - b.since) as f32;
                let heat = if age < 15.0 {
                    0.35 + 0.65 * age / 15.0
                } else if age < b.dur * 0.8 {
                    1.0
                } else {
                    (1.0 - (age - b.dur * 0.8) / (b.dur * 0.2).max(1.0)).clamp(0.08, 1.0)
                };
                FireTile { x, y, heat, crown: b.crown, fuel: b.fuel }
            })
            .collect();
        let mut drops: Vec<((f32, f32), (f32, f32), f32)> = fs.drops.iter().map(|d| (d.from, d.to, (t - d.t) as f32)).collect();
        let mut units: Vec<UnitView> = Vec::new();
        for u in &fs.units {
            if u.kind != U_BOMBER {
                let (x, y, dir) = u.pos(t);
                units.push(UnitView { kind: u.kind, x, y, dir, alt: 0.0, working: u.act == A_WORK, target: u.target, idx: u.idx });
                continue;
            }
            // A bomber is seen only on its run. The run is known ahead: a
            // circuit that has ended runs in now even before the sim's next
            // tick has set it up.
            let run = match u.act {
                A_DROP => Some((u.from, u.to, u.t0, u.dur, if u.speed > 0.0 { Some(u.speed) } else { None })),
                A_AWAY if t >= u.t0 + u.dur as f64 && fs.burning.values().any(|b| b.fire == u.fire) => {
                    let (from, to, dur, head) = bomber_run(u.home, u.target);
                    Some((from, to, u.t0 + u.dur as f64, dur, Some(head)))
                }
                _ => None,
            };
            let Some((from, to, start, dur, head)) = run else { continue };
            let el = (t - start) as f32;
            if el < 0.0 || el > dur {
                continue;
            }
            let f = el / dur.max(0.01);
            let (x, y) = (from.0 + (to.0 - from.0) * f, from.1 + (to.1 - from.1) * f);
            let dir = norm(to.0 - from.0, to.1 - from.1);
            let head_at = {
                let tg = (u.target.0 as f32 + 0.5, u.target.1 as f32 + 0.5);
                ((tg.0 - from.0).powi(2) + (tg.1 - from.1).powi(2)).sqrt() / 19.0
            };
            // Its height: down from 120 m to 35 m over the head, then
            // climbing away.
            let alt = if el < head_at { 120.0 - 85.0 * (el / head_at.max(0.1)).clamp(0.0, 1.0) } else { 35.0 + 40.0 * (el - head_at) };
            units.push(UnitView { kind: U_BOMBER, x, y, dir, alt, working: false, target: u.target, idx: u.idx });
            // The drop, from the moment it falls until the sim applies it.
            if let Some(h) = head {
                if el >= h {
                    let (a, b) = drop_line(from, to, u.target);
                    drops.push((a, b, el - h));
                }
            }
        }
        let lots = fs
            .lot_burns
            .iter()
            .map(|b| (b.x, b.y, b.w, b.h, ((t - b.since) / LOT_BURN).clamp(0.0, 1.0) as f32, b.storeys))
            .collect();
        Some(WildfireView { tiles, units, lots, drops, wind: self.fire_wind(), seed: self.seed })
    }

    /// How contained the newest burning fire is (0..1), for the tools.
    pub fn wildfire_contained(&self) -> Option<f32> {
        self.nature.fire.fires.iter().rev().find(|f| f.out_at == 0.0).map(|f| f.contain)
    }

    /// The wildfires, read only (tools and tests).
    pub fn wildfires(&self) -> &Wildfires {
        &self.nature.fire
    }
}

/// One burning tile, for the renderer.
#[derive(Clone, Copy, Debug)]
pub struct FireTile {
    pub x: i32,
    pub y: i32,
    /// 0..1: catching, flaming, dying down.
    pub heat: f32,
    pub crown: bool,
    pub fuel: u8,
}

/// One responder, for the renderer.
#[derive(Clone, Copy, Debug)]
pub struct UnitView {
    pub kind: u8,
    pub x: f32,
    pub y: f32,
    pub dir: (f32, f32),
    /// Height over the ground in metres (bombers).
    pub alt: f32,
    pub working: bool,
    pub target: (i32, i32),
    pub idx: u8,
}

/// What the renderer needs this frame.
#[derive(Clone, Debug)]
pub struct WildfireView {
    pub tiles: Vec<FireTile>,
    pub units: Vec<UnitView>,
    /// Houses alight: `(x, y, w, h, progress 0..1, storeys)`.
    pub lots: Vec<(i32, i32, i32, i32, f32, u8)>,
    /// Drops in the air: from, to, seconds since.
    pub drops: Vec<((f32, f32), (f32, f32), f32)>,
    /// Wind blowing to, km/h, map space.
    pub wind: (f32, f32),
    pub seed: u64,
}

// --- save (inside the v33 nature block) --------------------------------------

fn wf64(w: &mut impl std::io::Write, v: f64) -> std::io::Result<()> {
    w.write_all(&v.to_le_bytes())
}
fn wf32(w: &mut impl std::io::Write, v: f32) -> std::io::Result<()> {
    w.write_all(&v.to_le_bytes())
}
fn wi32(w: &mut impl std::io::Write, v: i32) -> std::io::Result<()> {
    w.write_all(&v.to_le_bytes())
}

pub(crate) fn write(w: &mut impl std::io::Write, f: &Wildfires) -> std::io::Result<()> {
    wf64(w, f.last_tick)?;
    w.write_all(&f.last_check.to_le_bytes())?;
    w.write_all(&f.next_id.to_le_bytes())?;
    wf64(w, f.last_out)?;
    for v in [f.stats.fires, f.stats.tiles_burned, f.stats.lots_lost, f.stats.drops] {
        w.write_all(&v.to_le_bytes())?;
    }
    w.write_all(&(f.burning.len() as u32).to_le_bytes())?;
    for (&(x, y), b) in &f.burning {
        wi32(w, x)?;
        wi32(w, y)?;
        wf64(w, b.since)?;
        wf32(w, b.dur)?;
        w.write_all(&[b.crown as u8, b.fuel])?;
        w.write_all(&b.fire.to_le_bytes())?;
    }
    w.write_all(&(f.wet.len() as u32).to_le_bytes())?;
    for (&(x, y), until) in &f.wet {
        wi32(w, x)?;
        wi32(w, y)?;
        wf64(w, *until)?;
    }
    w.write_all(&(f.fires.len() as u32).to_le_bytes())?;
    for fr in &f.fires {
        w.write_all(&fr.id.to_le_bytes())?;
        wf64(w, fr.start)?;
        wi32(w, fr.origin.0)?;
        wi32(w, fr.origin.1)?;
        w.write_all(&[fr.cause, fr.dispatched as u8])?;
        w.write_all(&fr.burned.to_le_bytes())?;
        w.write_all(&fr.peak.to_le_bytes())?;
        w.write_all(&fr.lots_lost.to_le_bytes())?;
        wf64(w, fr.out_at)?;
        w.write_all(&fr.told.to_le_bytes())?;
        wf32(w, fr.contain)?;
    }
    w.write_all(&(f.units.len() as u32).to_le_bytes())?;
    for u in &f.units {
        w.write_all(&[u.kind, u.act, u.idx])?;
        w.write_all(&u.fire.to_le_bytes())?;
        wf64(w, u.t0)?;
        for v in [u.dur, u.from.0, u.from.1, u.to.0, u.to.1, u.speed, u.home.0, u.home.1] {
            wf32(w, v)?;
        }
        wi32(w, u.target.0)?;
        wi32(w, u.target.1)?;
        w.write_all(&(u.path.len() as u32).to_le_bytes())?;
        for &(x, y) in &u.path {
            wi32(w, x)?;
            wi32(w, y)?;
        }
    }
    w.write_all(&(f.lot_burns.len() as u32).to_le_bytes())?;
    for b in &f.lot_burns {
        for v in [b.x, b.y, b.w, b.h] {
            wi32(w, v)?;
        }
        wf64(w, b.since)?;
        w.write_all(&[b.storeys])?;
        w.write_all(&b.fire.to_le_bytes())?;
    }
    Ok(())
}

pub(crate) fn read(r: &mut impl std::io::Read, f: &mut Wildfires, mw: i32, mh: i32) -> std::io::Result<()> {
    use std::io::{Error, ErrorKind};
    let bad = |m: &str| Error::new(ErrorKind::InvalidData, m.to_string());
    let mut b8 = [0u8; 8];
    let mut b2 = [0u8; 2];
    let rf64 = |r: &mut dyn std::io::Read| -> std::io::Result<f64> {
        let mut b = [0u8; 8];
        r.read_exact(&mut b)?;
        Ok(f64::from_le_bytes(b))
    };
    let rf32 = |r: &mut dyn std::io::Read| -> std::io::Result<f32> {
        let mut b = [0u8; 4];
        r.read_exact(&mut b)?;
        Ok(f32::from_le_bytes(b))
    };
    let ri32 = |r: &mut dyn std::io::Read| -> std::io::Result<i32> {
        let mut b = [0u8; 4];
        r.read_exact(&mut b)?;
        Ok(i32::from_le_bytes(b))
    };
    let ru32 = |r: &mut dyn std::io::Read| -> std::io::Result<u32> {
        let mut b = [0u8; 4];
        r.read_exact(&mut b)?;
        Ok(u32::from_le_bytes(b))
    };
    *f = Wildfires::default();
    f.last_tick = rf64(r)?;
    r.read_exact(&mut b8)?;
    f.last_check = i64::from_le_bytes(b8);
    r.read_exact(&mut b2)?;
    f.next_id = u16::from_le_bytes(b2);
    f.last_out = rf64(r)?;
    f.stats.fires = ru32(r)?;
    f.stats.tiles_burned = ru32(r)?;
    f.stats.lots_lost = ru32(r)?;
    f.stats.drops = ru32(r)?;
    let cap = (mw.max(1) as usize) * (mh.max(1) as usize);
    let n = ru32(r)? as usize;
    if n > cap {
        return Err(bad("too many burning tiles"));
    }
    for _ in 0..n {
        let x = ri32(r)?;
        let y = ri32(r)?;
        let since = rf64(r)?;
        let dur = rf32(r)?;
        let mut m = [0u8; 2];
        r.read_exact(&mut m)?;
        r.read_exact(&mut b2)?;
        if !since.is_finite() || !dur.is_finite() {
            return Err(bad("bad burn time"));
        }
        f.burning.insert((x, y), Burn { since, dur, crown: m[0] != 0, fuel: m[1], fire: u16::from_le_bytes(b2) });
    }
    let n = ru32(r)? as usize;
    if n > cap {
        return Err(bad("too many wet tiles"));
    }
    for _ in 0..n {
        let x = ri32(r)?;
        let y = ri32(r)?;
        let until = rf64(r)?;
        f.wet.insert((x, y), until);
    }
    let n = ru32(r)? as usize;
    if n > 1024 {
        return Err(bad("too many fires"));
    }
    for _ in 0..n {
        r.read_exact(&mut b2)?;
        let id = u16::from_le_bytes(b2);
        let start = rf64(r)?;
        let ox = ri32(r)?;
        let oy = ri32(r)?;
        let mut m = [0u8; 2];
        r.read_exact(&mut m)?;
        let burned = ru32(r)?;
        let peak = ru32(r)?;
        r.read_exact(&mut b2)?;
        let lots_lost = u16::from_le_bytes(b2);
        let out_at = rf64(r)?;
        r.read_exact(&mut b2)?;
        let told = u16::from_le_bytes(b2);
        let contain = rf32(r)?.clamp(0.0, 1.0);
        f.fires.push(Fire { id, start, origin: (ox, oy), cause: m[0], dispatched: m[1] != 0, burned, peak, lots_lost, out_at, told, contain });
    }
    let n = ru32(r)? as usize;
    if n > 256 {
        return Err(bad("too many fire units"));
    }
    for _ in 0..n {
        let mut m = [0u8; 3];
        r.read_exact(&mut m)?;
        r.read_exact(&mut b2)?;
        let fire = u16::from_le_bytes(b2);
        let t0 = rf64(r)?;
        let mut v = [0f32; 8];
        for x in v.iter_mut() {
            *x = rf32(r)?;
        }
        let tx = ri32(r)?;
        let ty = ri32(r)?;
        let pn = ru32(r)? as usize;
        if pn > cap {
            return Err(bad("fire unit path too long"));
        }
        let mut path = Vec::with_capacity(pn);
        for _ in 0..pn {
            let x = ri32(r)?;
            let y = ri32(r)?;
            path.push((x, y));
        }
        f.units.push(Unit {
            kind: m[0],
            act: m[1],
            idx: m[2],
            fire,
            t0,
            dur: v[0],
            from: (v[1], v[2]),
            to: (v[3], v[4]),
            speed: v[5],
            home: (v[6], v[7]),
            target: (tx, ty),
            path,
        });
    }
    let n = ru32(r)? as usize;
    if n > 4096 {
        return Err(bad("too many burning lots"));
    }
    for _ in 0..n {
        let x = ri32(r)?;
        let y = ri32(r)?;
        let w = ri32(r)?;
        let h = ri32(r)?;
        let since = rf64(r)?;
        let mut s = [0u8; 1];
        r.read_exact(&mut s)?;
        r.read_exact(&mut b2)?;
        f.lot_burns.push(LotBurn { x, y, w, h, since, storeys: s[0], fire: u16::from_le_bytes(b2) });
    }
    Ok(())
}
