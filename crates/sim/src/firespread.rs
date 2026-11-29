//! B123 stage 2 (T16, D118/D184): a fire nobody reaches in time spreads, and
//! what burns down is cleared and built again.
//!
//! * **The burning lots are a list** ([`Burn`], `Civics::burns`, saved v34).
//!   The first is the building the call was about; the rest caught from it.
//!   Every lot keeps its own clock: first smoke, flames, and either the water
//!   that saves it or the moment it falls in.
//! * **Burn times.** A timber house, barn or cabin falls in after
//!   [`WOOD_BURN`] (4 sim hours) of free burning, a brick or block building
//!   after [`BRICK_BURN`] (8 hours). Water on a lot knocks it down in
//!   [`KNOCK_DOWN`]; a lot the water reaches too late falls in anyway.
//! * **Spread.** A lot burning with no water on it sets its neighbours alight:
//!   any combustible building whose plot touches it or stands one yard away
//!   (a street is a firebreak). Downwind catches first and quickest, a
//!   crosswind neighbour later, an upwind one not at all; timber catches
//!   faster than brick. Once the crews are working the scene they protect the
//!   exposures: nothing new catches. So a fire reached in its first half hour
//!   stays one building; a call that came late (a fire in the small hours
//!   nobody saw, a village pumper stuck in traffic) takes the next house, and
//!   a block nobody reaches burns down.
//! * **The wind** is the world's own ([`Sim::wind_at`]): a prevailing
//!   direction per world, veering and freshening day by day. A pure function
//!   of the seed and the day, so a save and a replay agree.
//! * **After.** A saved building is repaired (the stage-1 aftermath). A lot
//!   that fell stands as a charred shell for [`SHELL_STANDS`], then the
//!   demolition crew's excavator clears it ([`CLEAR_SECS`]; cleared within two
//!   sim days of the fall). Then the plot is either **built again as something
//!   new** (a different kind of building, through the ordinary seven stages)
//!   or, when the town has no call for it, **left derelict** for a few days
//!   ([`Sim::fire_hold`]), and B251's succession greens it.
//!
//! Everything is a function of the records and the clock. Ignition times are
//! computed exactly, never "now", so a step of a second and a step of an hour
//! give the same fire.

use map::rng::hash2;

use crate::civics::{Fire, FireStage, FIRE_DONE, FIRE_OUT};
use crate::{LotKind, Sim, Stage};

const HOUR: f64 = 3600.0;
const DAY: f64 = 86_400.0;

/// Free-burn time to collapse: a timber building, a brick or block one.
pub const WOOD_BURN: f64 = 4.0 * HOUR;
pub const BRICK_BURN: f64 = 8.0 * HOUR;
/// From the water reaching a lot to the last flame on it.
pub const KNOCK_DOWN: f64 = 1.5 * HOUR;
/// The first call's smoke before flames show (stage 1's timing).
pub const SMOKE_SECS: f64 = 1500.0;
/// A neighbour that has caught smokes this long before its flames show.
pub const CATCH_SMOKE: f64 = 600.0;
/// A burnt-down shell stands (smouldering, the investigators in) this long.
pub const SHELL_STANDS: f64 = 0.5 * DAY;
/// The excavator's work on a burnt-down plot (cleared 1.75 days after the fall).
pub const CLEAR_SECS: f64 = 1.25 * DAY;
/// When the streets are not running (a catch-up), the crews' water reaches
/// the call's building this long after the call.
pub const NOTIONAL_RESPONSE: f64 = 12.0 * 60.0;
/// The most lots one fire takes.
pub const MAX_BURNS: usize = 14;
/// Between one burning lot and the next getting water (a town's two engines,
/// the village's one pumper).
const NEXT_LINE_TOWN: f64 = 20.0 * 60.0;
const NEXT_LINE_VILLAGE: f64 = 45.0 * 60.0;

/// A lot's fate.
pub const FATE_BURNING: u8 = 0;
/// Fell in: the shell stands, then the excavator clears it.
pub const FATE_FELL: u8 = 2;
/// Cleared and left: the city builds nothing there until `hold_until`.
pub const FATE_DERELICT: u8 = 3;

/// One lot in a fire.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Burn {
    /// The lot's anchor.
    pub x: i32,
    pub y: i32,
    /// First smoke (sim seconds).
    pub t0: f64,
    /// Free-burn time to collapse ([`WOOD_BURN`] or [`BRICK_BURN`]).
    pub dur: f64,
    /// When the crews' water reached it (`f64::INFINITY`: not yet).
    pub water: f64,
    /// Caught from another lot (not the call's own building).
    pub spread: bool,
    pub fate: u8,
    /// Derelict: the city builds nothing on the plot before this.
    pub hold_until: f64,
    /// The lot's footprint and kind when it burned (the plot is gone or
    /// rebuilt later; the story and the rebuild need them).
    pub w: i32,
    pub h: i32,
    pub kind: LotKind,
}

impl Burn {
    pub fn flames_at(&self) -> f64 {
        self.t0 + if self.spread { CATCH_SMOKE } else { SMOKE_SECS }
    }

    /// When it falls in if nobody saves it.
    pub fn fell_at(&self) -> f64 {
        self.t0 + self.dur
    }

    /// When the last flame on it is out, once the water is on it.
    pub fn out_at(&self) -> f64 {
        if !self.water.is_finite() {
            return f64::INFINITY;
        }
        if self.spread {
            self.water.max(self.flames_at()) + KNOCK_DOWN
        } else {
            // The call's own building: stage 1's three hours when the crews
            // come in time, longer when they are late.
            (self.t0 + FIRE_OUT).max(self.water + KNOCK_DOWN)
        }
    }

    /// Saved (put out before it fell in)?
    pub fn saved(&self) -> bool {
        self.out_at() < self.fell_at()
    }

    /// The end of its flames: out, or fallen in.
    pub fn end(&self) -> f64 {
        self.out_at().min(self.fell_at())
    }

    pub fn burning(&self, t: f64) -> bool {
        t >= self.flames_at() && t < self.end()
    }

    /// The excavator's work: (starts, done).
    pub fn clearing(&self) -> (f64, f64) {
        let s = self.fell_at() + SHELL_STANDS;
        (s, s + CLEAR_SECS)
    }

    /// The lot's stage at `t`: smoke, flames (0..1, continuous across the
    /// water arriving), or the repairs after a save. `None` for a lot that
    /// fell (the ruin and the clearing are its look then) or is done.
    pub fn stage(&self, t: f64) -> Option<FireStage> {
        let fa = self.flames_at();
        if t < self.t0 {
            return None;
        }
        if t < fa {
            return Some(FireStage::Smoke(((t - self.t0) / (fa - self.t0)) as f32));
        }
        let fell = self.fell_at();
        let end = self.end();
        if t < end {
            let free = |t: f64| ((t - fa) / (fell - fa).max(1.0)).clamp(0.0, 1.0);
            let u = if self.water.is_finite() && self.water < end {
                let w = self.water.max(fa);
                let uw = free(w);
                if t <= w {
                    free(t)
                } else {
                    uw + (1.0 - uw) * ((t - w) / (end - w).max(1.0)).clamp(0.0, 1.0)
                }
            } else {
                free(t)
            };
            return Some(FireStage::Burning(u as f32));
        }
        if self.saved() {
            let a = (t - end) / (FIRE_DONE - FIRE_OUT);
            if a < 1.0 {
                return Some(FireStage::Aftermath(a as f32));
            }
        }
        None
    }
}

/// Does this kind of building burn (and catch)? Not open ground, not the
/// landmarks (stone, a staffed station), not the steel-and-glass towers.
pub fn combustible(k: LotKind) -> bool {
    matches!(
        k,
        LotKind::House
            | LotKind::Farmhouse
            | LotKind::Barn
            | LotKind::LogCabin
            | LotKind::Townhouse
            | LotKind::Shop
            | LotKind::Store
            | LotKind::Apartment
            | LotKind::Industry
            | LotKind::Church
            | LotKind::Hall
            | LotKind::Motel
            | LotKind::DriveThrough
            | LotKind::CarWash
            | LotKind::Dealership
            | LotKind::GasStation
    )
}

/// Timber (4 h) or brick and block (8 h)?
pub fn timber(k: LotKind, storeys: u8) -> bool {
    match k {
        LotKind::LogCabin | LotKind::Barn | LotKind::Farmhouse => true,
        LotKind::House => storeys <= 2,
        _ => false,
    }
}

fn hash01(seed: u64, a: i32, b: i32, salt: u64) -> f64 {
    hash2(a, b, seed ^ salt) as f64
}

impl Sim {
    /// B123: the world's wind at sim time `t`: `(ux, uy, km/h)`, the unit
    /// vector the wind blows **towards**, in tiles. A prevailing direction per
    /// world, veering up to ±50° and between 4 and 38 km/h day by day.
    pub fn wind_at(&self, t: f64) -> (f32, f32, f32) {
        let day = (t / DAY).floor() as i32;
        let prevail = hash01(self.seed, 17, 23, 0x77_1D) * std::f64::consts::TAU;
        let veer = (hash01(self.seed, day, 5, 0x77_1E) - 0.5) * 1.75;
        let a = prevail + veer;
        let kmh = 4.0 + 34.0 * hash01(self.seed, day, 9, 0x77_1F).powf(1.4);
        (a.cos() as f32, a.sin() as f32, kmh as f32)
    }

    /// The lots burning now (B123): their records.
    pub fn burns(&self) -> &[Burn] {
        &self.civics.burns
    }

    /// The fire record for lot `(x, y)`, if it is in a fire.
    pub fn burn_at(&self, x: i32, y: i32) -> Option<&Burn> {
        self.civics.burns.iter().find(|b| b.x == x && b.y == y)
    }

    /// A burning lot's stage, by its index in `lots`.
    pub fn lot_fire_stage(&self, i: usize) -> Option<FireStage> {
        let l = self.lots.get(i)?;
        self.burn_at(l.x, l.y)?.stage(self.time)
    }

    /// B123/B251: a plot left derelict after a fire: the city builds nothing on
    /// it until its hold runs out, and nature has it meanwhile.
    pub fn fire_hold(&self, x: i32, y: i32, w: i32, h: i32) -> bool {
        let now = self.time;
        self.civics.burns.iter().any(|b| {
            b.fate == FATE_DERELICT && now < b.hold_until && x < b.x + b.w && x + w > b.x && y < b.y + b.h && y + h > b.y
        })
    }

    /// Open a fire's record for its first lot (the call's own building).
    pub(crate) fn burn_open(&mut self, x: i32, y: i32, t0: f64) {
        let Some(l) = self.lots.iter().find(|l| l.x == x && l.y == y) else { return };
        let b = Burn {
            x,
            y,
            t0,
            dur: if timber(l.kind, l.storeys) { WOOD_BURN } else { BRICK_BURN },
            water: f64::INFINITY,
            spread: false,
            fate: FATE_BURNING,
            hold_until: 0.0,
            w: l.w,
            h: l.h,
            kind: l.kind,
        };
        self.civics.burns.retain(|o| !(o.x == x && o.y == y));
        self.civics.burns.insert(0, b);
    }

    /// B123 stage 2: the fire's hour by hour: water onto the lots the crews
    /// reach, the next lots catching, lots falling in, the excavator, the
    /// rebuild or the derelict plot. Called every step from the incident step.
    pub fn fire_spread_step(&mut self) {
        if self.civics.burns.is_empty() {
            return;
        }
        let now = self.time;
        // The water. The call's building first, then each lot burning, in the
        // order it caught, one line at a time.
        // The call's building gets its water when the crews start work
        // (`emergency`'s ActiveResponse). When nothing moves on the streets
        // (the sim run ahead without its traffic: a catch-up, a world grown
        // for a tool) the call cannot open; the crews are taken to come on
        // time, [`NOTIONAL_RESPONSE`] after the call.
        if let Some(f) = self.civics.fire {
            let late = self.civics.fire_late;
            let open = self.traffic.em.open.iter().any(|i| i.kind == crate::emergency::IncidentKind::Fire);
            let due = f.t0 + crate::civics::FIRE_DISPATCH_SECS + late + NOTIONAL_RESPONSE;
            if late.is_finite() && !open && !f.dispatched && now >= due {
                if let Some(b) = self.civics.burns.iter_mut().find(|b| (b.x, b.y) == (f.x, f.y) && b.fate == FATE_BURNING && !b.water.is_finite()) {
                    b.water = due;
                }
                // The notional crews came: no engines turn out for it later.
                if let Some(fm) = self.civics.fire.as_mut() {
                    fm.dispatched = true;
                }
            }
        }
        let working = self.civics.fire.and_then(|f| self.burn_at(f.x, f.y).map(|b| b.water)).filter(|w| w.is_finite());
        if let Some(w0) = working {
            let gap = if self.has_landmark(crate::landmarks::LandmarkKind::FireStation) { NEXT_LINE_TOWN } else { NEXT_LINE_VILLAGE };
            let mut next = w0;
            let mut order: Vec<usize> = (0..self.civics.burns.len()).filter(|&i| self.civics.burns[i].fate == FATE_BURNING).collect();
            order.sort_by(|&a, &b| self.civics.burns[a].t0.total_cmp(&self.civics.burns[b].t0));
            for i in order {
                let b = &mut self.civics.burns[i];
                if b.water.is_finite() {
                    next = next.max(b.water) + gap;
                    continue;
                }
                if b.fell_at() <= next {
                    // Gone before a line could reach it.
                    continue;
                }
                b.water = next.max(b.t0);
                next = b.water + gap;
            }
        }
        // The next lots catching, exactly when they would have.
        let protect = self.civics.burns.first().map_or(f64::INFINITY, |b| if b.spread { f64::INFINITY } else { b.water });
        for _ in 0..MAX_BURNS {
            if self.civics.burns.len() >= MAX_BURNS {
                break;
            }
            match self.next_catch(now, protect) {
                Some((t, i)) => {
                    let l = &self.lots[i];
                    let b = Burn {
                        x: l.x,
                        y: l.y,
                        t0: t,
                        dur: if timber(l.kind, l.storeys) { WOOD_BURN } else { BRICK_BURN },
                        water: f64::INFINITY,
                        spread: true,
                        fate: FATE_BURNING,
                        hold_until: 0.0,
                        w: l.w,
                        h: l.h,
                        kind: l.kind,
                    };
                    self.civics.burns.push(b);
                    self.civics.spread_seen = self.civics.spread_seen.saturating_add(1);
                    let at = self.fire_street(l.x, l.y);
                    let what = crate::next_name(l.kind);
                    let n = self.civics.burns.iter().filter(|b| b.fate == FATE_BURNING && b.spread).count();
                    let line = match (n, (hash2(l.x, l.y, self.seed) * 3.0) as u32) {
                        (1, 0) => format!("the wind carries the fire to the {what} next door on {at}"),
                        (1, 1) => format!("sparks on the wind set the neighbouring {what} alight on {at}"),
                        (1, _) => format!("the blaze jumps to the {what} next door on {at}"),
                        (_, 0) => format!("the fire is spreading downwind along {at}: another {what} is alight"),
                        (_, 1) => format!("another building catches on {at}; the fire is running before the wind"),
                        _ => format!("the fire takes the {what} beside it on {at}"),
                    };
                    self.civic_line(line);
                }
                None => break,
            }
        }
        // Lots falling in.
        for i in 0..self.civics.burns.len() {
            let b = self.civics.burns[i];
            if b.fate == FATE_BURNING && !b.saved() && now >= b.fell_at() {
                self.civics.burns[i].fate = FATE_FELL;
                self.civics.fell_seen = self.civics.fell_seen.saturating_add(1);
                let at = self.fire_street(b.x, b.y);
                let what = crate::next_name(b.kind);
                let line = if b.spread {
                    format!("the burning {what} on {at} collapses; only its blackened walls stand")
                } else {
                    format!("the {what} on {at} has burned down; its roof has fallen in")
                };
                self.civic_line(line);
                self.mark_lot_changed(b.x, b.y, b.w, b.h);
            }
        }
        // The excavator: told once per fire, when the first shell is taken on.
        if let Some(b) = self.civics.burns.iter().find(|b| b.fate == FATE_FELL && now >= b.clearing().0 && b.t0 > self.civics.clear_told).copied() {
            self.civics.clear_told = self.civics.burns.iter().filter(|o| o.fate == FATE_FELL).map(|o| o.t0).fold(b.t0, f64::max);
            let at = self.fire_street(b.x, b.y);
            self.civic_line(format!("an excavator moves in to clear the burnt-out shell on {at}"));
            for (x, y, w, h) in self.civics.burns.iter().filter(|o| o.fate == FATE_FELL).map(|o| (o.x, o.y, o.w, o.h)).collect::<Vec<_>>() {
                self.mark_lot_changed(x, y, w, h);
            }
        }
        // Cleared plots: built again, or left.
        let due: Vec<(i32, i32)> = self.civics.burns.iter().filter(|b| b.fate == FATE_FELL && now >= b.clearing().1).map(|b| (b.x, b.y)).collect();
        if std::env::var("B123_TRACE").is_ok() && !due.is_empty() {
            eprintln!("clearing due at {now:.0}: {due:?}; records {:?}", self.civics.burns.iter().map(|b| (b.x, b.y, b.t0 as i64, b.fate, b.spread)).collect::<Vec<_>>());
        }
        for (x, y) in due {
            if let Some(i) = self.civics.burns.iter().position(|b| b.x == x && b.y == y) {
                self.fire_cleared(i);
            }
        }
        // Records that are done: a saved building repaired, a derelict hold over.
        self.civics.burns.retain(|b| match b.fate {
            FATE_BURNING => !(b.saved() && now >= b.out_at() + (FIRE_DONE - FIRE_OUT)),
            FATE_DERELICT => now < b.hold_until,
            _ => true,
        });
    }

    /// The street a lot stands on, for the feed.
    fn fire_street(&self, x: i32, y: i32) -> String {
        match self.lots.iter().find(|l| l.x == x && l.y == y) {
            Some(l) => {
                let w = crate::people::World { map: &self.map, lots: &self.lots, fields: &self.fields, seed: self.seed, motor: false };
                crate::life::street_name(&w, crate::people::door_tile(l), l.front)
            }
            None => "the street".into(),
        }
    }

    fn mark_lot_changed(&mut self, x: i32, y: i32, w: i32, h: i32) {
        for ty in y..y + h {
            for tx in x..x + w {
                self.changes.insert((tx, ty));
            }
        }
    }

    /// The earliest lot to catch, at or before `now`: `(time, lot index)`.
    fn next_catch(&self, now: f64, protect: f64) -> Option<(f64, usize)> {
        let mut best: Option<(f64, usize)> = None;
        for b in self.civics.burns.iter().filter(|b| b.fate == FATE_BURNING || b.fate == FATE_FELL) {
            let fa = b.flames_at();
            // A source spreads while it burns free: until the water reaches
            // it, it falls in, or the crews start protecting the exposures.
            let until = b.end().min(b.water).min(protect);
            if until <= fa {
                continue;
            }
            let Some(src) = self.lots.iter().find(|l| l.x == b.x && l.y == b.y) else { continue };
            let wind = self.wind_at(fa);
            let src_timber = timber(b.kind, src.storeys);
            for (i, n) in self.lots.iter().enumerate() {
                if self.burn_at(n.x, n.y).is_some() {
                    continue;
                }
                let Some(delay) = self.catch_delay(b, src_timber, n, wind) else { continue };
                let t = fa + delay;
                // (Not a building put up since: a plot rebuilt after the fire
                // does not catch from it after the fact.)
                if t > now || t >= until || t < n.started {
                    continue;
                }
                if best.map_or(true, |(bt, _)| t < bt) {
                    best = Some((t, i));
                }
            }
        }
        best
    }

    /// How long after a source's flames show that lot `n` catches from it,
    /// or `None` (not a neighbour, across a street, upwind, does not burn).
    fn catch_delay(&self, b: &Burn, src_timber: bool, n: &crate::Lot, wind: (f32, f32, f32)) -> Option<f64> {
        // (A block of more than five storeys has fire walls between flats:
        // it does not catch from a neighbour.)
        if !n.finished() || !combustible(n.kind) || n.storeys > 5 || (n.x == b.x && n.y == b.y) {
            return None;
        }
        // A neighbour: touching, or one yard away (never across a street).
        let gx = (n.x - (b.x + b.w)).max(b.x - (n.x + n.w)).max(0);
        let gy = (n.y - (b.y + b.h)).max(b.y - (n.y + n.h)).max(0);
        let gap = gx.max(gy);
        if gap > 1 || (gx > 0 && gy > 0) {
            return None;
        }
        if gap == 1 && self.street_between(b, n) {
            return None;
        }
        let (dx, dy) = (
            (n.x as f32 + n.w as f32 * 0.5) - (b.x as f32 + b.w as f32 * 0.5),
            (n.y as f32 + n.h as f32 * 0.5) - (b.y as f32 + b.h as f32 * 0.5),
        );
        let len = (dx * dx + dy * dy).sqrt().max(0.01);
        let align = (dx * wind.0 + dy * wind.1) / len;
        let push = (wind.2 / 30.0).min(1.3);
        let f = 1.0 + 1.6 * align.max(0.0) * push - 0.9 * (-align).max(0.0) * push;
        if f < 0.55 {
            return None;
        }
        let base = if src_timber { 50.0 * 60.0 } else { 80.0 * 60.0 };
        let catch = if timber(n.kind, n.storeys) { 0.8 } else { 1.15 };
        let jitter = 0.85 + 0.3 * hash01(self.seed, n.x * 31 + b.x, n.y * 17 + b.y, 0x5C);
        Some(base * (1.0 + 0.8 * gap as f64) / f as f64 * catch * jitter)
    }

    /// B123 tools and tests: the lots a fire in the building at `(x, y)`
    /// would set alight next if nobody came, lit at sim time `t`:
    /// `(lot index, minutes after the flames show)`, soonest first.
    pub fn fire_exposures(&self, x: i32, y: i32, t: f64) -> Vec<(usize, f64)> {
        let Some(l) = self.lots.iter().find(|l| l.x == x && l.y == y) else { return Vec::new() };
        let b = Burn {
            x,
            y,
            t0: t,
            dur: BRICK_BURN,
            water: f64::INFINITY,
            spread: false,
            fate: FATE_BURNING,
            hold_until: 0.0,
            w: l.w,
            h: l.h,
            kind: l.kind,
        };
        let wind = self.wind_at(t + SMOKE_SECS);
        let mut v: Vec<(usize, f64)> = self
            .lots
            .iter()
            .enumerate()
            .filter_map(|(i, n)| self.catch_delay(&b, timber(l.kind, l.storeys), n, wind).map(|d| (i, d / 60.0)))
            .collect();
        v.sort_by(|a, b| a.1.total_cmp(&b.1));
        v
    }

    /// Is there a street in the yard between two lots one tile apart?
    fn street_between(&self, b: &Burn, n: &crate::Lot) -> bool {
        // The strip of tiles between them, along their shared extent.
        let (x0, x1, y0, y1) = if n.x >= b.x + b.w {
            (b.x + b.w, b.x + b.w + 1, b.y.max(n.y), (b.y + b.h).min(n.y + n.h))
        } else if n.x + n.w <= b.x {
            (b.x - 1, b.x, b.y.max(n.y), (b.y + b.h).min(n.y + n.h))
        } else if n.y >= b.y + b.h {
            (b.x.max(n.x), (b.x + b.w).min(n.x + n.w), b.y + b.h, b.y + b.h + 1)
        } else {
            (b.x.max(n.x), (b.x + b.w).min(n.x + n.w), b.y - 1, b.y)
        };
        for y in y0..y1.max(y0 + 1) {
            for x in x0..x1.max(x0 + 1) {
                if self.map.in_bounds(x, y) && (self.map.at(x, y).kind.is_lane() || self.map.at(x, y).is_water()) {
                    return true;
                }
            }
        }
        false
    }

    /// The excavator has cleared burnt-down lot `i`: build something new on
    /// the plot, or leave it derelict for nature (B251) for a few days.
    fn fire_cleared(&mut self, i: usize) {
        let b = self.civics.burns[i];
        let Some(li) = self.lots.iter().position(|l| l.x == b.x && l.y == b.y) else {
            self.civics.burns.remove(i);
            return;
        };
        let at = self.fire_street(b.x, b.y);
        let r = hash01(self.seed, b.x, b.y, 0xC1EA ^ (b.t0 as u64));
        // A town doing well builds again at once; one in a slump leaves more
        // of its burnt plots to the weeds.
        let rebuild_odds = (0.62 + 0.3 * self.civics.mood as f64 - 0.5 * self.civics.vacancy as f64).clamp(0.2, 0.9);
        let next = self.rebuild_kind(li);
        if std::env::var("B123_TRACE").is_ok() {
            eprintln!("cleared {:?}: r {r:.2} odds {rebuild_odds:.2} next {next:?} lot {:?} {:?}", (b.x, b.y), self.lots[li].kind, self.lots[li].stage);
        }
        if r < rebuild_odds && next.is_some() {
            let next = next.unwrap();
            let d = self.district_at(b.x, b.y);
            let (x, y, w, h) = (b.x, b.y, b.w, b.h);
            let storeys = self.storeys_for(next, d, x, y, w, h).min(self.headroom_storeys(x, y).max(2)).max(1);
            let l = &mut self.lots[li];
            l.kind = next;
            l.storeys = if next == LotKind::Park { 0 } else { storeys };
            l.style = d.style();
            l.seed = l.seed.wrapping_mul(0x9E37_79B1).wrapping_add(0x5EED);
            l.stage = Stage::Staked;
            l.stage_end = self.time + crate::HOUSE_SECONDS / 6.0;
            l.started = self.time;
            self.mark_lot_changed(x, y, w, h);
            self.civics.rebuilt_seen = self.civics.rebuilt_seen.saturating_add(1);
            let line = if next == LotKind::Park {
                format!("the burnt plot on {at} is cleared and laid out as a small garden")
            } else {
                format!("the site of the fire on {at} is cleared; a new {} is going up in its place", crate::next_name(next))
            };
            self.civic_line(line);
            self.civics.burns.remove(i);
        } else {
            // Left: the plot goes back to the land for a few days at least.
            let (x, y, w, h) = (b.x, b.y, b.w, b.h);
            self.lots.remove(li);
            self.retire_roof_fittings(x, y, w, h);
            self.mark_lot_changed(x, y, w, h);
            let days = 3.0 + 4.0 * hash01(self.seed, x, y, 0xDE7E);
            let bm = &mut self.civics.burns[i];
            bm.fate = FATE_DERELICT;
            bm.hold_until = self.time + days * DAY;
            self.civics.derelict_seen = self.civics.derelict_seen.saturating_add(1);
            self.civic_line(format!("the burnt plot on {at} is cleared and fenced off; nobody is building there yet"));
        }
    }

    /// What goes up where a building burned down: something different
    /// (D184), that suits the plot, the era and the street.
    fn rebuild_kind(&self, li: usize) -> Option<LotKind> {
        let l = &self.lots[li];
        let era = self.era();
        let small = l.w * l.h <= 4;
        let mut opts: Vec<LotKind> = match l.kind {
            LotKind::House | LotKind::LogCabin | LotKind::Farmhouse => vec![LotKind::Townhouse, LotKind::Shop, LotKind::House],
            LotKind::Townhouse => vec![LotKind::Shop, LotKind::Apartment, LotKind::House],
            LotKind::Shop | LotKind::Store => vec![LotKind::Apartment, LotKind::Townhouse, LotKind::Shop, LotKind::Office],
            LotKind::Apartment => vec![LotKind::Office, LotKind::Shop, LotKind::Townhouse, LotKind::Apartment],
            LotKind::Barn => vec![LotKind::House, LotKind::Barn],
            LotKind::Industry => vec![LotKind::Store, LotKind::Apartment, LotKind::Industry],
            _ => vec![LotKind::Shop, LotKind::Townhouse],
        };
        // (No garden: a park's art plants grown trees on the day; a plot left
        // to the land greens in B251's real order instead.)
        // Something new: never the same kind again if anything else will do.
        opts.retain(|&k| k != l.kind);
        opts.retain(|&k| match k {
            LotKind::Office => era >= crate::Era::City && !small,
            LotKind::Apartment => era >= crate::Era::Town,
            LotKind::Townhouse | LotKind::Shop => era >= crate::Era::Village,
            _ => true,
        });
        if opts.is_empty() {
            return None;
        }
        let r = hash01(self.seed, l.x, l.y, 0xBE11);
        Some(opts[((r * opts.len() as f64) as usize).min(opts.len() - 1)])
    }

    /// The incident-level stage of the fire (the call's own clock): smoke,
    /// flames until every lot in it is out or fallen, then the aftermath.
    pub(crate) fn fire_incident_stage(&self, f: &Fire) -> FireStage {
        let now = self.time;
        let dt = now - f.t0;
        if dt < SMOKE_SECS {
            return FireStage::Smoke(dt as f32 / SMOKE_SECS as f32);
        }
        // Every lot of this fire (they all caught after the call).
        let mut end = f64::MIN;
        let mut any = false;
        for b in self.civics.burns.iter().filter(|b| b.t0 >= f.t0 - 1.0) {
            any = true;
            end = end.max(b.end());
        }
        if !any {
            end = f.t0 + FIRE_OUT;
        }
        if now < end {
            let span = if end.is_finite() { end - f.t0 - SMOKE_SECS } else { FIRE_OUT - SMOKE_SECS };
            let u = ((dt - SMOKE_SECS) / span.max(1.0)).clamp(0.0, 0.999);
            FireStage::Burning(u as f32)
        } else {
            FireStage::Aftermath((((now - end) / (FIRE_DONE - FIRE_OUT)) as f32).max(0.0))
        }
    }
}
