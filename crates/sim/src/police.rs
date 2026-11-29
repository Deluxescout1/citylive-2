//! B124/D118 (T17): police, crime and pursuit.
//!
//! Crime follows the town's fortunes. Every sim hour each kind of crime rolls
//! against a rate that rises with unemployment and with a bust (sharply once
//! the town is in a slump, `civics::SLUMP_BELOW`) and falls where a precinct
//! covers the town. A crime is a small live scene on the traffic clock:
//!
//! * **Burglary** (night, a shut business or a home): the burglar comes out of
//!   the door with a bag and slips away along the pavement; a patrol car
//!   answers the alarm. Caught on the pavement, or gone.
//! * **Mugging** (evening and night, a stretch of pavement with no lamp): the
//!   mugger runs, the victim waves for help, a patrol car answers.
//! * **Bank heist** (weekday business hours, a bank in the city): the robbers
//!   go in, the silent alarm goes off, three cruisers leave the precinct. If
//!   they are there before the getaway car leaves the robbers are taken at the
//!   bank door; otherwise the car runs, two cruisers chase it in file, and the
//!   third cuts across to block a junction ahead of it. The suspect stops at the
//!   roadblock (or is run down from behind), or loses them.
//!
//! An arrest is a scene of its own: the suspects stand with their hands up,
//! the officers cover them with their sidearms drawn, one walks up and cuffs,
//! and each suspect is walked to a cruiser's back door. The cruisers drive
//! back to the precinct's sally port with their lights off; a getaway car is
//! towed. The feed records the alarm, the chase and the arrest; the court
//! sentences the next day (chronicle).
//!
//! The precinct is the town's own police building: a constable's office in
//! the village (a house with a blue lamp and one patrol car), the precinct
//! house (`LandmarkKind::PoliceStation`) once the town has one, with squad
//! cars parked in its yard. A car out on a call is not in the yard.
//!
//! Nothing here runs per frame except `police_traffic_step` (a few index
//! scans while a crime is live, nothing at all when none is) and the figure
//! and parked-car queries the renderer reads.

use std::collections::BTreeSet;

use map::rng::hash2;

use crate::chronicle::Topic;
use crate::landmarks::LandmarkKind;
use crate::people::{self, Figure, Gait, Pose, Prop};
use crate::traffic::{style, Vehicle, VehicleKind};
use crate::{Era, LotKind, Sim};

const DAY: f64 = 86_400.0;
const HOUR: f64 = 3600.0;

/// A police officer's uniform (the renderer's coat 18: navy with a peaked cap).
pub const TONE_POLICE: u8 = 18;
/// B256: a cruiser's siren stops asking for the road this far from its goal, tiles.
const SIREN_OFF: f32 = 6.0;
/// What a burglar or a robber wears (the funeral dark).
pub const TONE_CROOK: u8 = people::TONE_DARK;

/// Seconds (traffic clock) a crime takes before the culprit comes out.
const COMMIT_BURGLARY: f64 = 22.0;
const COMMIT_MUGGING: f64 = 9.0;
const COMMIT_HEIST: f64 = 40.0;
/// When the alarm is raised, after the crime starts.
const ALARM_BURGLARY: f64 = 6.0;
const ALARM_MUGGING: f64 = 3.0;
const ALARM_HEIST: f64 = 2.0;
/// How long a culprit on foot can be caught after leaving the scene.
const FOOT_WINDOW: f64 = 50.0;
/// The robbers' walk from the bank door to the car.
const TO_CAR: f64 = 4.0;
/// Longest chase before the suspect is lost.
pub const PURSUIT_MAX: f64 = 120.0;
/// The arrest scene, start to the doors shutting.
pub const ARREST_SECS: f64 = 36.0;
/// The acceptance bound on a response (the first cruiser on scene).
pub const RESPONSE_BUDGET: f64 = 90.0;
/// Planned response: the dispatcher sends the nearest car that can be there in
/// this long (a patrol already out if the precinct is too far).
const RESPONSE_PLAN: f32 = 55.0;
/// A crime the traffic never played out (the wallpaper was catching up, or a
/// still) is closed after this much sim time.
const SIM_TIMEOUT: f64 = 3.0 * HOUR;
/// The most crimes live at once.
const MAX_LIVE: usize = 2;
/// Cruisers in the precinct's yard (the village constable has one).
pub const YARD_CARS: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CrimeKind {
    Burglary,
    Mugging,
    BankHeist,
}

impl CrimeKind {
    pub const ALL: [CrimeKind; 3] = [CrimeKind::Burglary, CrimeKind::Mugging, CrimeKind::BankHeist];

    pub fn index(self) -> usize {
        match self {
            CrimeKind::Burglary => 0,
            CrimeKind::Mugging => 1,
            CrimeKind::BankHeist => 2,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            CrimeKind::Burglary => "burglary",
            CrimeKind::Mugging => "mugging",
            CrimeKind::BankHeist => "bank robbery",
        }
    }

    pub fn from_name(s: &str) -> Option<CrimeKind> {
        match s {
            "burglary" => Some(CrimeKind::Burglary),
            "mugging" => Some(CrimeKind::Mugging),
            "heist" | "bank" | "robbery" => Some(CrimeKind::BankHeist),
            _ => None,
        }
    }

    /// The share of the day's crime this kind is, and the hours it happens in.
    fn share(self) -> f32 {
        match self {
            CrimeKind::Burglary => 0.52,
            CrimeKind::Mugging => 0.40,
            CrimeKind::BankHeist => 0.08,
        }
    }

    fn in_hours(self, hour: u32, weekday: f64) -> bool {
        match self {
            CrimeKind::Burglary => hour >= 22 || hour < 5,
            CrimeKind::Mugging => hour >= 19 || hour < 2,
            CrimeKind::BankHeist => (10..16).contains(&hour) && (1.0..=5.0).contains(&weekday),
        }
    }

    fn hours(self) -> f32 {
        match self {
            CrimeKind::Burglary => 7.0,
            CrimeKind::Mugging => 7.0,
            CrimeKind::BankHeist => 6.0,
        }
    }
}

/// Where a live crime is in its story.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// Inside the bank or the house; the mugger with the victim.
    Committing,
    /// On foot away from the scene (burglar, mugger), or walking to the car.
    Leaving,
    /// The getaway car is running and the cruisers are after it.
    Pursuit,
    /// Hands up, cuffs, the walk to the cruiser.
    Arrest,
    /// Booked or lost: the cruisers are going home; waiting for the tow.
    Closing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Open,
    Arrested,
    Escaped,
}

/// A culprit's walk or run along the pavement: from a point, along a unit
/// direction, at a speed, for at most `max` tiles.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Foot {
    pub from: (f32, f32),
    pub dir: (f32, f32),
    pub speed: f32,
    pub max: f32,
}

impl Foot {
    pub fn at(&self, secs: f64) -> ((f32, f32), f32) {
        let d = (secs.max(0.0) as f32 * self.speed).min(self.max);
        ((self.from.0 + self.dir.0 * d, self.from.1 + self.dir.1 * d), d)
    }
}

/// One officer in an arrest: where they got out, the cruiser's back door
/// they walk the suspect to, and which suspect they take (or none: covering).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Officer {
    pub door: (f32, f32),
    pub back: (f32, f32),
    pub takes: Option<usize>,
    pub car: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Crime {
    pub id: u32,
    pub kind: CrimeKind,
    /// The lot (bank, shop, home), or none for a mugging.
    pub lot: Option<(i32, i32)>,
    /// The pavement tile in front of the door (the mugging's spot).
    pub door: (i32, i32),
    /// The street tile the response drives to.
    pub lane: (i32, i32),
    /// Sim time of the crime, and the traffic clock at its start.
    pub sim_t0: f64,
    pub t0: f64,
    pub stage: Stage,
    pub stage_t: f64,
    pub outcome: Outcome,
    /// The residents who did it.
    pub suspects: Vec<u32>,
    pub alarm: bool,
    /// Traffic clock when the first cruiser stood on the scene.
    pub arrived: Option<f64>,
    /// Response vehicles by tag (`Vehicle::started`).
    pub cruisers: Vec<f64>,
    /// The roadblock: its cruiser and the junction it holds.
    pub roadblock: Option<(f64, (i32, i32))>,
    pub getaway: Option<f64>,
    pub tow: Option<f64>,
    pub foot: Option<Foot>,
    /// Arrest geometry, fixed when the arrest begins.
    pub held_at: Vec<(f32, f32)>,
    pub officers: Vec<Officer>,
    /// Seeded choices: bit 0 the roadblock is tried, bit 1 a chase from
    /// behind can force the stop, bit 2 the robbers are slow and are taken at
    /// the bank door.
    pub plan: u32,
    pub told: u8,
    pub victim_tone: u8,
    pub last_splice: f64,
    /// Seconds the lead cruiser has been right behind the getaway car.
    pub close_for: f32,
    /// The getaway car has been made to stop (roadblock or pulled over).
    pub stopping: bool,
    /// A name for the feed (the bank, the shop).
    pub place: String,
}

/// The police department's book.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Police {
    pub crimes: Vec<Crime>,
    pub next_id: u32,
    /// The last sim hour the crime roll ran for (`-1`: not yet).
    pub last_hour: i64,
    pub counts: [u32; 3],
    pub arrests: u32,
    pub escapes: u32,
    pub pursuits: u32,
    pub roadblocks: u32,
    pub sentenced: u32,
    /// Residents sent down by the court (sim count).
    pub jailed: u32,
    /// First-cruiser response times, traffic seconds (the last 64).
    pub response: Vec<f32>,
    /// Sentences due: (sim time, chronicle line).
    pub court: Vec<(f64, String)>,
    pub last_heist_day: i32,
    /// The village constable's house, once taken (kept while it stands).
    pub office: Option<(i32, i32)>,
    /// The helicopter in the air, and the roofs it flies over.
    pub copter: Option<Copter>,
    pub roofs: Option<std::sync::Arc<StreetView>>,
    /// The traffic clock at the last hourly roll: crimes are only rolled while
    /// the streets are live (a catch-up or a still has no traffic to play
    /// them on).
    pub roll_clock: f64,
    /// The deepest any getaway car was stopped short of its roadblock, and
    /// any vehicle overlap seen during a chase (tests).
    pub overlaps: u32,
}

impl Police {
    pub fn new() -> Self {
        Police { last_hour: -1, last_heist_day: -99, ..Default::default() }
    }
}

/// The town's police building.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Precinct {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub level: u8,
    pub front: u8,
    pub door: (i32, i32),
    pub lane: Option<(i32, i32)>,
    /// The village constable's office (a house with a blue lamp), not the
    /// precinct house.
    pub constable: bool,
}

/// One squad car standing in the yard (or at the constable's door).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct YardCar {
    pub x: f32,
    pub y: f32,
    pub dir: (f32, f32),
}

/// How many ways across town a getaway is weighed over.
const RUNS: usize = 24;

/// A route with every tile in it.
fn tile_by_tile(r: &[(i32, i32)]) -> Vec<(i32, i32)> {
    let Some(&first) = r.first() else { return Vec::new() };
    let mut tiles = vec![first];
    for w in r.windows(2) {
        let (dx, dy) = ((w[1].0 - w[0].0).signum(), (w[1].1 - w[0].1).signum());
        let mut p = w[0];
        while p != w[1] {
            p = (p.0 + dx, p.1 + dy);
            tiles.push(p);
        }
    }
    tiles
}

/// The police helicopter (B124 r2): called to a car chase by a town that has a
/// precinct house, it comes in over the edge of the map, keeps over the
/// getaway car (or the arrest), and flies out again. Tiles, pixels of height
/// and seconds of the traffic clock.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Copter {
    pub pos: (f32, f32),
    pub vel: (f32, f32),
    /// Pixels above the ground.
    pub lift: f32,
    pub climb: f32,
    /// Flying to the left of the screen.
    pub left: bool,
    /// What the searchlight points at, and how bright it is (0 off).
    pub light: (f32, f32),
    pub lamp: f32,
    /// The crime it was called to.
    pub crime: u32,
    /// Where it came in, and goes out.
    pub home: (f32, f32),
    pub leaving: bool,
}

/// Cruise height, how fast it flies (tiles/s) and how hard it pulls (tiles/s²).
const COPTER_LIFT: f32 = 170.0;
const COPTER_SPEED: f32 = 6.5;
const COPTER_PULL: f32 = 3.2;
/// The least it clears a roof by, pixels.
const COPTER_CLEAR: f32 = 30.0;

/// See [`Sim::street_view`].
#[derive(Debug, PartialEq)]
pub struct StreetView {
    w: i32,
    h: i32,
    wall: Vec<u16>,
    crown: Vec<bool>,
    tall: i32,
}

impl StreetView {
    /// How much of a car on tile `t` shows, 0 (hidden) to 1 (in plain view).
    pub fn at(&self, t: (i32, i32)) -> f32 {
        let (hw, hh) = (map::iso_consts::half_w(), map::iso_consts::half_h());
        let tall = self.tall;
        // Five columns across the car's body; each loses the share of the
        // car's 12 px height that something in front of it covers.
        let cols = [-hw / 3, -hw / 6, 0, hw / 6, hw / 3];
        let mut shown = [1.0f32; 5];
        // Nearer tiles, diagonal by diagonal, while anything could reach.
        for s in 1..=(tall / hh + 2) {
            // Only tiles whose own columns cross the car's.
            for d in -2i32..=2 {
                if (s + d) % 2 != 0 {
                    continue;
                }
                let (x, y) = (t.0 + (s + d) / 2, t.1 + (s - d) / 2);
                if x < 0 || y < 0 || x >= self.w || y >= self.h {
                    continue;
                }
                let i = (y * self.w + x) as usize;
                let cx = d * hw;
                // The tile's centre lies this far below the car's ground.
                let drop = s * hh;
                for (k, &c) in cols.iter().enumerate() {
                    let off = (c - cx).abs();
                    if self.wall[i] > 0 && off < hw {
                        // The wall's foot over this column: the near edge of
                        // the tile's diamond; its top is that less its height.
                        let foot = drop + hh - off * hh / hw;
                        let back = drop - hh + off * hh / hw;
                        let top = back.min(foot) - self.wall[i] as i32;
                        let cover = ((-top) as f32 / 12.0).clamp(0.0, 1.0);
                        shown[k] = shown[k].min(1.0 - cover);
                    }
                    if self.crown[i] && off < hw * 5 / 8 {
                        // A crown: from about 10 px up to 54 px up.
                        if drop - 54 <= 0 && drop - 8 >= -12 {
                            shown[k] = 0.0;
                        }
                    }
                }
            }
        }
        shown.iter().sum::<f32>() / 5.0
    }

    /// The roof at a point, in pixels above the ground.
    pub fn roof(&self, p: (f32, f32)) -> f32 {
        let (x, y) = (p.0.floor() as i32, p.1.floor() as i32);
        if x < 0 || y < 0 || x >= self.w || y >= self.h {
            return 0.0;
        }
        self.wall[(y * self.w + x) as usize] as f32
    }

    /// The mean view of a run of tiles.
    pub fn along(&self, tiles: &[(i32, i32)]) -> f32 {
        if tiles.is_empty() {
            return 0.0;
        }
        tiles.iter().map(|&t| self.at(t)).sum::<f32>() / tiles.len() as f32
    }
}

fn mix(a: u64) -> u64 {
    let mut x = a.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

fn unit(a: u64) -> f32 {
    (mix(a) >> 40) as f32 / (1u64 << 24) as f32
}

fn tag_of(id: u32, k: u32) -> f64 {
    // Negative: no other vehicle is ever stamped before the founding.
    -(1000.0 + id as f64 * 16.0 + k as f64)
}

fn facing(d: (f32, f32)) -> u8 {
    if d.0.abs() >= d.1.abs() {
        if d.0 >= 0.0 { 0 } else { 2 }
    } else if d.1 >= 0.0 {
        1
    } else {
        3
    }
}

fn lerp(a: (f32, f32), b: (f32, f32), u: f32) -> (f32, f32) {
    let u = u.clamp(0.0, 1.0);
    (a.0 + (b.0 - a.0) * u, a.1 + (b.1 - a.1) * u)
}

fn dist(a: (f32, f32), b: (f32, f32)) -> f32 {
    ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt()
}

fn pick3(h: f32, a: String, b: String, c: String) -> String {
    if h < 1.0 / 3.0 {
        a
    } else if h < 2.0 / 3.0 {
        b
    } else {
        c
    }
}

/// The pressure the economy puts on crime: 1 in steady times, higher with
/// joblessness and a bust, and a step up in a slump. Pure, for the tests.
pub fn crime_pressure(mood: f32, unemployment: f32, covered: bool) -> f32 {
    let bust = (-mood).max(0.0);
    let boom = mood.max(0.0);
    let mut p = 1.0 + 2.2 * bust + 3.0 * (unemployment - 0.05).max(0.0) - 0.35 * boom;
    if mood < crate::civics::SLUMP_BELOW {
        p *= 1.5;
    }
    if covered {
        p *= 0.8;
    } else {
        p *= 1.15;
    }
    p.max(0.25)
}

/// Where along a route (index of a tile) distance `d` falls; routes are tile
/// by tile here.
fn route_len(r: &[(i32, i32)]) -> f32 {
    r.windows(2).map(|w| ((w[1].0 - w[0].0).abs() + (w[1].1 - w[0].1).abs()) as f32).sum()
}

fn next_node(v: &Vehicle) -> usize {
    let mut acc = 0.0f32;
    for (i, w) in v.route.windows(2).enumerate() {
        acc += ((w[1].0 - w[0].0).abs() + (w[1].1 - w[0].1).abs()) as f32;
        if acc > v.travelled + 0.05 {
            return i + 1;
        }
    }
    v.route.len().saturating_sub(1)
}

/// The kerb side of a vehicle: where its doors open onto the pavement.
fn kerb_side(v: &Vehicle) -> ((f32, f32), (f32, f32), (f32, f32)) {
    let (p, d) = v.pose();
    let n = (-d.1, d.0);
    (p, d, n)
}

impl Sim {
    pub fn police(&self) -> &Police {
        &self.police
    }

    // -----------------------------------------------------------------------
    // The precinct
    // -----------------------------------------------------------------------

    /// The town's police building, if it has one: the precinct house once it
    /// stands, the village constable's office before that.
    pub fn precinct(&self) -> Option<Precinct> {
        let mk = |l: &crate::Lot, constable: bool| {
            let door = people::door_tile(l);
            Precinct {
                x: l.x,
                y: l.y,
                w: l.w,
                h: l.h,
                level: l.level,
                front: l.front,
                door,
                lane: self.nearest_lane(door),
                constable,
            }
        };
        if let Some(l) = self
            .lots
            .iter()
            .find(|l| l.finished() && l.kind == LotKind::Landmark(LandmarkKind::PoliceStation))
        {
            return Some(mk(l, false));
        }
        if self.era() < Era::Village {
            return None;
        }
        if let Some(l) = self.police.office.and_then(|at| self.lots.iter().find(|l| (l.x, l.y) == at && l.finished())) {
            return Some(mk(l, true));
        }
        self.constable_house(false).map(|l| mk(l, true))
    }

    /// The constable's house: a house or a shop near the founding with a
    /// street at its door, by its own hash; with `view`, one whose kerb (the
    /// patrol car's place) the wallpaper can see comes first.
    fn constable_house(&self, view: bool) -> Option<&crate::Lot> {
        let g = view.then(|| self.street_view());
        let (fx, fy) = self.founding;
        let mut best: Option<(f32, &crate::Lot)> = None;
        for l in &self.lots {
            if !l.finished() || !matches!(l.kind, LotKind::House | LotKind::Shop | LotKind::Townhouse) {
                continue;
            }
            if (l.x - fx).abs() + (l.y - fy).abs() > 14 || l.w < 2 || l.h < 2 {
                continue;
            }
            let door = people::door_tile(l);
            if !self.map.in_bounds(door.0, door.1) || !self.lane_within(door, 1) {
                continue;
            }
            let mut s = hash2(l.x, l.y, self.seed ^ 0xB124_C0B);
            if let Some(g) = &g {
                // The car and the lamp in view: a front that faces the
                // viewer, with nothing tall before it.
                let c = Self::office_car((l.x, l.y, l.w, l.h), l.front);
                let car = (c.x.floor() as i32, c.y.floor() as i32);
                s += (l.front % 4 > 1) as u8 as f32 * 2.0;
                s += if self.on_screen(door.0, door.1) { 1.0 - g.at(door) } else { 1.0 };
                s += 1.0 - g.at(car);
                // On the level: the scene shows no car on a street its
                // landforms have cut into a ramp.
                let k = self.map.at(door.0, door.1).corner;
                s += (k.iter().any(|h| *h != k[0])) as u8 as f32 * 1.5;
            }
            if best.map_or(true, |(b, _)| s < b) {
                best = Some((s, l));
            }
        }
        best.map(|(_, l)| l)
    }

    /// Where the constable's car stands: at the kerb beside the door, along
    /// the street.
    fn office_car((x, y, w, h): (i32, i32, i32, i32), front: u8) -> YardCar {
        let (x, y, w, h) = (x as f32, y as f32, w as f32, h as f32);
        let (cx, cy) = (x + w * 0.5, y + h * 0.5);
        match front % 4 {
            0 => YardCar { x: x + w + 0.1, y: cy + 0.55, dir: (0.0, 1.0) },
            1 => YardCar { x: cx + 0.55, y: y + h + 0.1, dir: (1.0, 0.0) },
            2 => YardCar { x: x + 0.3, y: cy + 0.55, dir: (0.0, 1.0) },
            _ => YardCar { x: cx + 0.55, y: y + 0.3, dir: (1.0, 0.0) },
        }
    }

    /// The squad cars standing in the yard now: the precinct keeps three in
    /// its forecourt, the constable one at the kerb of the office; a car out
    /// on a call has left its place.
    pub fn yard_cars(&self) -> Vec<YardCar> {
        let Some(p) = self.precinct() else { return Vec::new() };
        let out_now = self
            .traffic
            .vehicles
            .iter()
            .filter(|v| v.style == style::POLICE)
            .count();
        let mut spots: Vec<YardCar> = Vec::new();
        if p.constable {
            let s = Self::office_car((p.x, p.y, p.w, p.h), p.front);
            spots.push(s);
        } else {
            // The forecourt along the house's +y side (the art's yard), nose
            // to the street; the sally port is on the +x side.
            let y = p.y as f32 + p.h as f32 - 0.5;
            for k in 0..YARD_CARS {
                spots.push(YardCar { x: p.x as f32 + 0.62 + k as f32 * 0.82, y, dir: (0.0, 1.0) });
            }
        }
        let keep = spots.len().saturating_sub(out_now);
        spots.truncate(keep);
        spots
    }

    /// The street tile the response leaves from.
    fn police_origin(&self) -> (i32, i32) {
        if let Some(l) = self.precinct().and_then(|p| p.lane) {
            return l;
        }
        let (fx, fy) = self.founding;
        self.lane_tiles()
            .into_iter()
            .min_by_key(|&(x, y)| (x - fx).abs() + (y - fy).abs())
            .unwrap_or(self.founding)
    }

    // -----------------------------------------------------------------------
    // How much crime
    // -----------------------------------------------------------------------

    /// Expected crimes of this kind per sim day, from the town's size and the
    /// economy's pressure.
    pub fn crime_lambda(&self, kind: CrimeKind) -> f32 {
        let res = self.residents() as f32;
        if res < 60.0 {
            return 0.0;
        }
        let size = (res / 450.0 * 2.0).clamp(0.3, 6.0);
        let covered = self.precinct().is_some_and(|p| !p.constable);
        let p = crime_pressure(self.civics.mood, self.econ.ledger.unemployment, covered);
        let mut l = size * p * kind.share();
        if kind == CrimeKind::BankHeist && !self.civics.companies.iter().any(|c| c.is_bank() && !c.closed) {
            l = 0.0;
        }
        l
    }

    /// All kinds together, per day (the stats line and the tests).
    pub fn crime_rate_per_day(&self) -> f32 {
        CrimeKind::ALL.iter().map(|&k| self.crime_lambda(k)).sum()
    }

    /// Does a crime of `kind` happen in sim hour `hour_idx`? Seeded and pure:
    /// the same world rolls the same crimes.
    pub fn crime_roll(&self, hour_idx: i64, kind: CrimeKind) -> bool {
        let hour = hour_idx.rem_euclid(24) as u32;
        let weekday = ((hour_idx.div_euclid(24) as f64) + 3.0).rem_euclid(7.0);
        if !kind.in_hours(hour, weekday) {
            return false;
        }
        let p = (self.crime_lambda(kind) / kind.hours()).min(0.9);
        unit(self.seed ^ (hour_idx as u64).wrapping_mul(0xB124_0001) ^ ((kind.index() as u64) << 56)) < p
    }

    /// The hourly roll and the court (from `civics_step`, sim time).
    pub(crate) fn police_crime_step(&mut self) {
        let now = self.time;
        // The village takes its constable's house once (and again if it goes).
        if self.police.office.map_or(true, |at| !self.lots.iter().any(|l| (l.x, l.y) == at && l.finished()))
            && self.precinct().is_some_and(|p| p.constable)
        {
            self.police.office = self.constable_house(true).map(|l| (l.x, l.y));
        }
        // The court sits on its own calendar.
        if !self.police.court.is_empty() {
            let mut due = Vec::new();
            self.police.court.retain(|(t, s)| {
                if *t <= now {
                    due.push(s.clone());
                    false
                } else {
                    true
                }
            });
            for s in due {
                self.police.sentenced += 1;
                self.chron(Topic::Court, 0, &s);
                self.file_bulletin(s, crate::story::Urgency::Notice, None);
            }
        }
        // A crime the traffic never played out is closed on the sim clock.
        let mut k = 0;
        while k < self.police.crimes.len() {
            if now - self.police.crimes[k].sim_t0 > SIM_TIMEOUT {
                self.close_quietly(k);
            } else {
                k += 1;
            }
        }
        let h = (now / HOUR).floor() as i64;
        if self.police.last_hour < 0 || h - self.police.last_hour > 3 {
            self.police.last_hour = h;
            return;
        }
        if self.ending_underway() || self.settlers.is_active() || self.residents() < 60 {
            self.police.last_hour = h;
            return;
        }
        let live = self.traffic.clock > self.police.roll_clock + 1.0;
        if !live {
            self.police.last_hour = h;
            return;
        }
        self.police.roll_clock = self.traffic.clock;
        while self.police.last_hour < h {
            self.police.last_hour += 1;
            let hi = self.police.last_hour;
            for kind in CrimeKind::ALL {
                if self.police.crimes.len() >= MAX_LIVE {
                    break;
                }
                if self.crime_roll(hi, kind) {
                    let day = hi.div_euclid(24) as i32;
                    if kind == CrimeKind::BankHeist && day - self.police.last_heist_day < 2 {
                        continue;
                    }
                    self.start_crime(kind, hi as u64);
                }
            }
        }
    }

    /// A culprit: a jobless adult if the town has one (seeded), else any adult.
    fn pick_culprit(&self, salt: u64, skip: &[u32]) -> Option<u32> {
        let list = &self.people.list;
        let ok = |i: usize| {
            let p = &list[i];
            p.alive() && p.kind == people::AgeGroup::Adult && p.home.is_some() && !skip.contains(&(i as u32))
        };
        let n = list.len();
        if n == 0 {
            return None;
        }
        let start = (mix(self.seed ^ salt) % n as u64) as usize;
        let mut any = None;
        for k in 0..n.min(4000) {
            let i = (start + k * 7919) % n;
            if !ok(i) {
                continue;
            }
            if list[i].job.is_none() {
                return Some(i as u32);
            }
            if any.is_none() {
                any = Some(i as u32);
            }
        }
        any
    }

    /// Is a tile on the wallpaper's screen (the crime is worth showing)?
    fn on_screen(&self, x: i32, y: i32) -> bool {
        let (ox, oy, vw, vh) = self.viewport;
        if vw <= 0 || vh <= 0 {
            return true;
        }
        let hw = map::iso_consts::half_w();
        let hh = map::iso_consts::half_h();
        let (sx, sy) = (ox + (x - y) * hw, oy + (x + y) * hh);
        sx > 200 && sx < vw - 200 && sy > vh / 3 && sy < vh - 160
    }

    /// The view of every street tile from the wallpaper's camera (B124 r2).
    ///
    /// Each tile holds how many pixels above its ground stand in front of what
    /// is behind it: a building its storeys, a tree its crown. A car on a tile
    /// shows where none of the columns over it is covered from nearer the
    /// camera, so a street behind a terrace or a row of crowns scores low.
    pub fn street_view(&self) -> StreetView {
        let (w, h) = (self.map.w.max(0), self.map.h.max(0));
        let mut wall = vec![0u16; (w * h) as usize];
        let mut crown = vec![false; (w * h) as usize];
        let storey = if map::iso_consts::real() { 30 } else { 12 };
        for l in self.lots.iter().filter(|l| l.finished()) {
            if matches!(
                l.kind,
                LotKind::Park | LotKind::Cemetery | LotKind::CarPark | LotKind::Landmark(LandmarkKind::Plaza)
            ) {
                // A park's own trees.
                if l.kind == LotKind::Park {
                    for y in l.y.max(0)..(l.y + l.h).min(h) {
                        for x in l.x.max(0)..(l.x + l.w).min(w) {
                            crown[(y * w + x) as usize] = (x + y) % 2 == 0;
                        }
                    }
                }
                continue;
            }
            // Walls and a roof over them.
            let px = (l.storeys.max(1) as i32 * storey + storey / 2) as u16;
            for y in l.y.max(0)..(l.y + l.h).min(h) {
                for x in l.x.max(0)..(l.x + l.w).min(w) {
                    let i = (y * w + x) as usize;
                    wall[i] = wall[i].max(px);
                }
            }
        }
        // The trees: the land's own, and the verge's street trees by the
        // renderer's rule (`planting::derive_trees`: one street beside the
        // tile, a step off any wall, every `STREET_PITCH`).
        let lane = |x: i32, y: i32| self.map.in_bounds(x, y) && self.map.at(x, y).kind.is_lane();
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) as usize;
                let t = self.map.at(x, y);
                if wall[i] > 0 || t.kind.is_lane() || t.kind == map::Kind::Sidewalk || t.is_water() {
                    continue;
                }
                if t.prop.is_tree() {
                    crown[i] = true;
                    continue;
                }
                let across = lane(x + 1, y) || lane(x - 1, y);
                let n = [(1, 0), (-1, 0), (0, 1), (0, -1)].iter().filter(|(dx, dy)| lane(x + dx, y + dy)).count();
                let along = if across { x } else { y };
                if n == 1 && along.rem_euclid(map::treeline::STREET_PITCH) == 0 {
                    let clear = (-1..=1).all(|dy| {
                        (-1..=1).all(|dx| !self.map.in_bounds(x + dx, y + dy) || wall[((y + dy) * w + x + dx) as usize] == 0)
                    });
                    crown[i] = clear;
                }
            }
        }
        let tall = wall.iter().copied().max().unwrap_or(0) as i32;
        StreetView { w, h, wall, crown, tall }
    }

    /// Is this street tile in view (nothing in front of it)? For stills.
    pub fn tile_seen(&self, t: (i32, i32)) -> bool {
        self.street_view().at(t) >= 0.6
    }

    /// Pick the place for a crime of `kind`.
    fn crime_place(&self, kind: CrimeKind, salt: u64) -> Option<(Option<(i32, i32)>, (i32, i32), String)> {
        let mut cands: Vec<(f32, Option<(i32, i32)>, (i32, i32), String)> = Vec::new();
        let g = self.street_view();
        // A scene worth having is one the wallpaper can show: on the screen,
        // not behind a tower or a row of crowns, with open streets round it
        // (the police come down them, and a getaway car leaves by them).
        let show = |door: (i32, i32)| -> f32 {
            let lane = self.nearest_lane(door).unwrap_or(door);
            if !self.on_screen(door.0, door.1) {
                return 0.0;
            }
            let reach = if kind == CrimeKind::BankHeist { 7 } else { 3 };
            let mut near = Vec::new();
            for dy in -reach..=reach {
                for dx in -reach..=reach {
                    let p = (lane.0 + dx, lane.1 + dy);
                    if self.map.in_bounds(p.0, p.1) && self.map.at(p.0, p.1).kind.is_lane() {
                        near.push(p);
                    }
                }
            }
            1.0 + 1.5 * g.at(lane) + 1.5 * g.along(&near)
        };
        match kind {
            CrimeKind::BankHeist => {
                // A bank's high-street branches: shop units in the old core and
                // downtown, under the bank's name (the head office is usually a
                // tower the wallpaper cannot see into the street of).
                let banks: Vec<String> = self.civics.companies.iter().filter(|c| c.is_bank() && !c.closed).map(|c| c.name()).collect();
                if !banks.is_empty() {
                    let (fx, fy) = self.founding;
                    for l in self.lots.iter().filter(|l| l.finished() && matches!(l.kind, LotKind::Shop | LotKind::Store)) {
                        if (l.x - fx).abs() + (l.y - fy).abs() > 40 || self.lot_vacant(l) {
                            continue;
                        }
                        let door = people::door_tile(l);
                        if !self.map.in_bounds(door.0, door.1) {
                            continue;
                        }
                        let h = hash2(l.x, l.y, self.seed ^ salt ^ 0xBA4C);
                        let s = 0.5 * h + show(door);
                        let bank = &banks[(h * banks.len() as f32) as usize % banks.len()];
                    cands.push((s, Some((l.x, l.y)), door, format!("{bank} branch")));
                    }
                }
                for c in self.civics.companies.iter().filter(|c| c.is_bank() && !c.closed) {
                    let Some(l) = self.lots.iter().find(|l| (l.x, l.y) == c.hq && l.finished()) else { continue };
                    let door = people::door_tile(l);
                    let s = hash2(l.x, l.y, self.seed ^ salt) + show(door);
                    cands.push((s, Some((l.x, l.y)), door, c.name()));
                }
            }
            CrimeKind::Burglary => {
                for l in &self.lots {
                    if !l.finished()
                        || !matches!(
                            l.kind,
                            LotKind::House | LotKind::Townhouse | LotKind::Shop | LotKind::Store | LotKind::Office
                        )
                    {
                        continue;
                    }
                    let door = people::door_tile(l);
                    if !self.map.in_bounds(door.0, door.1) {
                        continue;
                    }
                    let mut s = hash2(l.x, l.y, self.seed ^ salt);
                    // A slump empties shops: an empty one is the easier mark.
                    if self.lot_vacant(l) {
                        s += 0.4;
                    }
                    s += show(door);
                    let name = self.place_name(l.x, l.y);
                    cands.push((s, Some((l.x, l.y)), door, name));
                }
            }
            CrimeKind::Mugging => {
                let lamps = &self.streetworks.lamps;
                for l in &self.lots {
                    if !l.finished() {
                        continue;
                    }
                    let door = people::door_tile(l);
                    if !self.map.in_bounds(door.0, door.1) {
                        continue;
                    }
                    let k = self.map.at(door.0, door.1).kind;
                    if k.is_lane() || !k.is_walkable() {
                        continue;
                    }
                    // Poorly lit: no street lamp within two tiles.
                    let dark = !lamps.iter().any(|&(x, y)| (x - door.0).abs() <= 2 && (y - door.1).abs() <= 2);
                    let mut s = hash2(door.0, door.1, self.seed ^ salt);
                    if k == map::Kind::Sidewalk {
                        s += 0.3;
                    }
                    if dark {
                        s += 0.8;
                    }
                    s += show(door);
                    cands.push((s, None, door, String::new()));
                }
            }
        }
        // Best first; the first few whose kerb the police can drive to from
        // the station and a getaway car can leave (a stub of road cut off by
        // works is no place for a crime the wallpaper is to show).
        cands.sort_by(|a, b| b.0.total_cmp(&a.0));
        let origin = self.police_origin();
        let reach = self.lanes_joined(origin);
        cands
            .into_iter()
            .find(|c| {
                self.nearest_lane(c.2).is_some_and(|lane| {
                    // A mugging is beside a street a patrol car can stop on.
                    let near = (lane.0 - c.2.0).abs() + (lane.1 - c.2.1).abs() <= 2;
                    reach.contains(&lane) && (kind != CrimeKind::Mugging || near) && (kind != CrimeKind::BankHeist || !self.escape_goals(lane).is_empty())
                })
            })
            .map(|(_, lot, door, name)| (lot, door, name))
    }


    /// Open a crime now. `salt` seeds its choices. Returns its id.
    pub(crate) fn start_crime(&mut self, kind: CrimeKind, salt: u64) -> Option<u32> {
        let at = self.crime_place(kind, salt ^ 0x5A17)?;
        self.start_crime_at(kind, salt, at)
    }

    fn start_crime_at(
        &mut self,
        kind: CrimeKind,
        salt: u64,
        (lot, door, place): (Option<(i32, i32)>, (i32, i32), String),
    ) -> Option<u32> {
        let lane = self.nearest_lane(door)?;
        let n_sus = if kind == CrimeKind::BankHeist { 2 } else { 1 };
        let mut suspects = Vec::new();
        for k in 0..n_sus {
            if let Some(p) = self.pick_culprit(salt ^ (k as u64 + 1) * 0x1F3, &suspects) {
                suspects.push(p);
            }
        }
        if suspects.is_empty() {
            return None;
        }
        let id = self.police.next_id;
        self.police.next_id += 1;
        let mut plan = (mix(self.seed ^ salt ^ 0xB124) & 0xFFFF) as u32;
        // Most robberies run; one in six is taken at the door.
        if plan % 6 != 0 {
            plan &= !4;
        } else {
            plan |= 4;
        }
        let mut c = Crime {
            id,
            kind,
            lot,
            door,
            lane,
            sim_t0: self.time,
            t0: self.traffic.clock,
            stage: Stage::Committing,
            stage_t: self.traffic.clock,
            outcome: Outcome::Open,
            suspects,
            alarm: false,
            arrived: None,
            cruisers: Vec::new(),
            roadblock: None,
            getaway: None,
            tow: None,
            foot: None,
            held_at: Vec::new(),
            officers: Vec::new(),
            plan,
            told: 0,
            victim_tone: (plan % 8) as u8,
            last_splice: -99.0,
            close_for: 0.0,
            stopping: false,
            place,
        };
        if kind == CrimeKind::BankHeist {
            // The getaway car waits at the kerb with its engine running.
            let tag = tag_of(id, 9);
            if let Some(v) = self.parked_getaway(lane, tag, plan) {
                self.traffic.vehicles.push(v);
                c.getaway = Some(tag);
            }
            self.police.last_heist_day = (self.time / DAY).floor() as i32;
        }
        self.police.counts[kind.index()] += 1;
        self.police.crimes.push(c);
        Some(id)
    }

    /// The getaway car, standing on `lane` (or a street tile next to it).
    fn parked_getaway(&self, lane: (i32, i32), tag: f64, plan: u32) -> Option<Vehicle> {
        let mut cands = vec![lane];
        for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1), (2, 0), (-2, 0), (0, 2), (0, -2)] {
            cands.push((lane.0 + dx, lane.1 + dy));
        }
        let styles = [style::SALOON, style::SPORTS, style::ESTATE, style::SUV];
        for at in cands {
            if !self.map.in_bounds(at.0, at.1) || !self.map.at(at.0, at.1).kind.is_lane() {
                continue;
            }
            for (dx, dy) in [(1, 0), (0, 1), (-1, 0), (0, -1)] {
                let prev = (at.0 - dx, at.1 - dy);
                if !self.map.in_bounds(prev.0, prev.1) || !self.map.at(prev.0, prev.1).kind.is_lane() {
                    continue;
                }
                let mut v = self.police_vehicle(vec![prev, at], tag, VehicleKind::Car, styles[plan as usize % 4], 1.3);
                v.variant = [3, 4, 5, 2, 3, 5, 4][(plan % 7) as usize];
                v.travelled = 1.0;
                if self.spot_clear(&v) {
                    return Some(v);
                }
            }
        }
        None
    }

    fn police_vehicle(&self, route: Vec<(i32, i32)>, tag: f64, kind: VehicleKind, st: u8, pace: f32) -> Vehicle {
        Vehicle {
            kind,
            from: route[0],
            to: *route.last().unwrap_or(&route[0]),
            route,
            travelled: 0.0,
            pace,
            blink: (tag.abs() * 0.37).fract() as f32,
            started: tag,
            slot: None,
            // A town's force has one livery; a getaway car's paint is its plan's.
            variant: if st == style::POLICE { self.police_livery() } else { 0 },
            style: st,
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
            em: Default::default(),
        }
    }

    /// The livery of this town's cruisers (by seed).
    pub fn police_livery(&self) -> u8 {
        (mix(self.seed ^ 0xB124_11FE) % 3) as u8
    }

    fn vi_of(&self, tag: f64) -> Option<usize> {
        self.traffic.vehicles.iter().position(|v| v.started == tag)
    }

    /// Send a cruiser (lights and siren) to `goal`. It leaves from the
    /// precinct; if the precinct is too far for the response plan, the car is a
    /// patrol already out on the same route, nearer the call.
    fn dispatch_cruiser(&mut self, goal: (i32, i32), tag: f64, plan_secs: f32, seed: u64) -> bool {
        let origin = self.police_origin();
        let route = if origin == goal {
            None
        } else {
            crate::grid::route_lanes(&self.map, origin, goal, seed, &BTreeSet::new())
        };
        let mut route = match route {
            Some(mut r) => {
                r.dedup();
                r
            }
            None => {
                // Already at the door: come round from the next tile.
                let n = [(1, 0), (0, 1), (-1, 0), (0, -1)]
                    .into_iter()
                    .map(|(dx, dy)| (goal.0 + dx, goal.1 + dy))
                    .find(|t| self.map.in_bounds(t.0, t.1) && self.map.at(t.0, t.1).kind.is_lane());
                match n {
                    Some(n) => vec![n, goal],
                    None => return false,
                }
            }
        };
        if route.len() < 2 {
            return false;
        }
        // Average speed with corners and junctions: about 55 % of the cruise.
        let speed = VehicleKind::Emergency.speed() * 1.1 * 0.55;
        let max_tiles = (plan_secs * speed).max(4.0) as usize;
        let first = route.len().saturating_sub(max_tiles + 1);
        let last = route.len().saturating_sub(2);
        let mut s = first;
        while s <= last {
            let r: Vec<(i32, i32)> = route[s..].to_vec();
            let v = self.police_vehicle(r, tag, VehicleKind::Emergency, style::POLICE, 1.1);
            if self.spot_clear(&v) {
                self.traffic.vehicles.push(v);
                return true;
            }
            s += 2;
        }
        // Nowhere free to start: try again next step.
        route.clear();
        false
    }

    /// A patrol car on another street, sent to `goal` by a way that keeps off
    /// `avoid` (the hold-up the first car is stuck in).
    fn dispatch_backup(&mut self, goal: (i32, i32), tag: f64, avoid: &BTreeSet<(i32, i32)>, seed: u64) -> bool {
        let mut starts: Vec<((i32, i32), i32)> = self
            .lane_tiles()
            .into_iter()
            .filter(|t| !avoid.contains(t))
            .map(|t| (t, (t.0 - goal.0).abs() + (t.1 - goal.1).abs()))
            .filter(|&(_, d)| (6..=40).contains(&d))
            .collect();
        starts.sort_by_key(|&(t, d)| (d, t.1, t.0));
        for (t, _) in starts.into_iter().take(60) {
            let Some(mut r) = crate::grid::route_lanes(&self.map, t, goal, seed, avoid) else { continue };
            r.dedup();
            if r.len() < 3 || r.len() > 60 {
                continue;
            }
            let v = self.police_vehicle(r, tag, VehicleKind::Emergency, style::POLICE, 1.1);
            if self.spot_clear(&v) {
                self.traffic.vehicles.push(v);
                return true;
            }
        }
        false
    }

    /// Re-route a moving vehicle to `goal` from the next tile ahead, never
    /// turning round on the spot.
    fn splice_to(&mut self, vi: usize, goal: (i32, i32), seed: u64) -> bool {
        self.splice_avoiding(vi, goal, seed, &[])
    }

    fn splice_avoiding(&mut self, vi: usize, goal: (i32, i32), seed: u64, avoid: &[(i32, i32)]) -> bool {
        let v = &self.traffic.vehicles[vi];
        let nk = next_node(v);
        if nk == 0 || nk >= v.route.len() {
            return false;
        }
        let from = v.route[nk];
        if from == goal {
            // Already heading there: cut the rest.
            let v = &mut self.traffic.vehicles[vi];
            v.route.truncate(nk + 1);
            v.to = goal;
            return true;
        }
        let prev = v.route[nk - 1];
        let mut blocked = BTreeSet::new();
        blocked.insert(prev);
        for &t in avoid {
            if t != from && t != goal {
                blocked.insert(t);
            }
        }
        // Turning round is only done standing, with nobody near (the turn is
        // not a move the following distance can see coming).
        let here = v.pose().0;
        let me = v.started;
        let standing = v.vel < 0.05
            && self.traffic.vehicles.iter().all(|o| o.started == me || dist(o.pose().0, here) > 2.5);
        let tail = crate::grid::route_lanes(&self.map, from, goal, seed, &blocked).or_else(|| {
            // Standing still with no way on ahead: it turns round.
            if standing {
                blocked.remove(&prev);
                crate::grid::route_lanes(&self.map, from, goal, seed, &blocked)
            } else {
                None
            }
        });
        let Some(mut tail) = tail else { return false };
        tail.dedup();
        if tail.len() >= 2 && tail[1] == prev && !standing {
            return false;
        }
        let v = &mut self.traffic.vehicles[vi];
        let mut r: Vec<(i32, i32)> = v.route[..nk].to_vec();
        r.extend(tail);
        v.route = r;
        v.to = goal;
        v.jn.next = None;
        true
    }

    /// Stop a moving vehicle smoothly `ahead` tiles further on (it keeps its
    /// lane; the route is cut at that point).
    fn stop_ahead(&mut self, vi: usize, ahead: f32) {
        let v = &mut self.traffic.vehicles[vi];
        let want = v.travelled + ahead;
        let mut acc = 0.0f32;
        let mut out: Vec<(i32, i32)> = vec![v.route[0]];
        for w in v.route.windows(2) {
            let seg = ((w[1].0 - w[0].0).abs() + (w[1].1 - w[0].1).abs()) as f32;
            if acc + seg >= want {
                // Cut inside this segment at a whole tile.
                let need = (want - acc).ceil().max(1.0) as i32;
                let (dx, dy) = ((w[1].0 - w[0].0).signum(), (w[1].1 - w[0].1).signum());
                let n = need.min(seg as i32);
                out.push((w[0].0 + dx * n, w[0].1 + dy * n));
                break;
            }
            acc += seg;
            out.push(w[1]);
        }
        out.dedup();
        if out.len() >= 2 {
            v.to = *out.last().unwrap();
            v.route = out;
        }
    }

    /// Where the getaway car runs to: the farthest way out of town, else the
    /// far side of the street network.
    /// Where a getaway car makes for, best first: the exits out of town,
    /// farthest first, then the farthest streets.
    /// Only places on the streets joined to `from` (a town whose edge roads
    /// are cut off by works has no exit for a getaway car).
    fn escape_goals(&self, from: (i32, i32)) -> Vec<(i32, i32)> {
        let far = |t: &(i32, i32)| (t.0 - from.0).abs() + (t.1 - from.1).abs();
        let reach = self.lanes_joined(from);
        let mut portals: Vec<(i32, i32)> = self.portals().into_iter().filter(|p| far(p) >= 16 && reach.contains(p)).collect();
        portals.sort_by_key(|p| -far(p));
        portals.truncate(4);
        let mut lanes: Vec<(i32, i32)> = reach.into_iter().collect();
        lanes.sort_by_key(|p| -far(p));
        portals.extend(lanes.into_iter().step_by(5).take(3));
        portals
    }

    /// The lane tiles joined to `from` by the street network (one flood).
    fn lanes_joined(&self, from: (i32, i32)) -> BTreeSet<(i32, i32)> {
        let mut seen = BTreeSet::new();
        let lane = |p: (i32, i32)| self.map.in_bounds(p.0, p.1) && self.map.at(p.0, p.1).kind.is_lane();
        if !lane(from) {
            return seen;
        }
        let mut q = std::collections::VecDeque::new();
        seen.insert(from);
        q.push_back(from);
        while let Some((x, y)) = q.pop_front() {
            for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                let p = (x + dx, y + dy);
                if lane(p) && seen.insert(p) {
                    q.push_back(p);
                }
            }
        }
        seen
    }

    // -----------------------------------------------------------------------
    // The live scene (traffic clock)
    // -----------------------------------------------------------------------

    /// One traffic step of every live crime. Called from `traffic_step`.
    pub(crate) fn police_traffic_step(&mut self, dt: f32) {
        self.copter_step(dt);
        if self.police.crimes.is_empty() {
            return;
        }
        // B256: the traffic gives way to a cruiser on a call (B150's siren). For
        // the last stretch it drives in its own lane with the rest, so it draws
        // up behind what stands at its goal, not alongside in mid-road.
        for v in self.traffic.vehicles.iter_mut() {
            if v.started < 0.0 && v.kind == VehicleKind::Emergency {
                v.em.siren = v.scene && crate::avoid::route_len(v) - v.travelled > SIREN_OFF;
            }
        }
        // Drivers held behind a police scene look for another way round.
        let tiles: BTreeSet<(i32, i32)> = self
            .traffic
            .vehicles
            .iter()
            .filter(|v| v.started < 0.0 && v.vel < 0.05 && (v.scene || v.done()))
            .map(|v| v.tile())
            .collect();
        if !tiles.is_empty() {
            self.reroute_round_tiles(&tiles);
        }
        let mut k = 0;
        while k < self.police.crimes.len() {
            if self.crime_step(k, dt) {
                self.police.crimes.remove(k);
            } else {
                k += 1;
            }
        }
    }

    /// The helicopter in the air, if any (the renderer's query).
    pub fn police_copter(&self) -> Option<&Copter> {
        self.police.copter.as_ref()
    }

    /// Fly the helicopter: nothing at all unless a car chase is on or it is up.
    fn copter_step(&mut self, dt: f32) {
        let now = self.traffic.clock;
        if self.police.copter.is_none() {
            let Some(c) = self.police.crimes.iter().find(|c| c.stage == Stage::Pursuit && now - c.stage_t > 2.0) else { return };
            let Some(p) = c.getaway.and_then(|t| self.vi_of(t)).map(|i| self.traffic.vehicles[i].pose().0) else { return };
            let id = c.id;
            if !self.precinct().is_some_and(|p| !p.constable) {
                return;
            }
            // In over the nearest edge of the map.
            let (w, h) = (self.map.w as f32, self.map.h as f32);
            let home = [(-3.0, p.1), (w + 3.0, p.1), (p.0, -3.0), (p.0, h + 3.0)]
                .into_iter()
                .min_by(|a, b| dist(*a, p).total_cmp(&dist(*b, p)))
                .unwrap();
            self.police.roofs = Some(std::sync::Arc::new(self.street_view()));
            let d = dist(home, p).max(0.1);
            let vel = ((p.0 - home.0) / d * COPTER_SPEED, (p.1 - home.1) / d * COPTER_SPEED);
            self.police.copter = Some(Copter {
                pos: home,
                vel,
                lift: COPTER_LIFT,
                left: vel.0 - vel.1 < 0.0,
                light: p,
                crime: id,
                home,
                ..Default::default()
            });
        }
        let Some(mut h) = self.police.copter.clone() else { return };
        let Some(roofs) = self.police.roofs.clone() else { return };
        // What it keeps over: the car, or the suspects once they are out.
        let mark = self.police.crimes.iter().find(|c| c.id == h.crime).and_then(|c| match c.stage {
            Stage::Pursuit => {
                let v = &self.traffic.vehicles[c.getaway.and_then(|t| self.vi_of(t))?];
                Some((v.pose().0, (v.pose().1 .0 * v.vel, v.pose().1 .1 * v.vel)))
            }
            Stage::Arrest => c.held_at.first().map(|&p| (p, (0.0, 0.0))),
            _ => None,
        });
        if mark.is_none() {
            h.leaving = true;
        }
        // Where it wants to be: a slow circle round the mark, on the side
        // where the roofs are lowest; or home.
        let (goal, lead) = match mark {
            Some((p, v)) if !h.leaving => {
                let turn = (now * 0.16) as f32;
                let best = (0..12)
                    .map(|i| {
                        let a = turn + (i as f32 - 5.5) * 0.12;
                        let q = (p.0 + a.cos() * 2.6, p.1 + a.sin() * 2.6);
                        (roofs.roof(q) + (i as f32 - 5.5).abs(), q)
                    })
                    .min_by(|a, b| a.0.total_cmp(&b.0))
                    .unwrap()
                    .1;
                (best, v)
            }
            _ => (h.home, (0.0, 0.0)),
        };
        let off = (goal.0 - h.pos.0, goal.1 - h.pos.1);
        let d = (off.0 * off.0 + off.1 * off.1).sqrt();
        // Ease in: no faster than it can stop from here.
        let cruise = if h.leaving { COPTER_SPEED } else { (2.0 * COPTER_PULL * 0.6 * d).sqrt().min(COPTER_SPEED) };
        // The highest roof it will be over in the next two seconds: climb for
        // it, and hold back until there is the height.
        let mut high = roofs.roof(h.pos);
        for i in 1..=12 {
            let s = i as f32 / 6.0;
            high = high.max(roofs.roof((h.pos.0 + h.vel.0 * s, h.pos.1 + h.vel.1 * s)));
        }
        let want_lift = COPTER_LIFT.max(high + COPTER_CLEAR + 25.0);
        let hold = if h.lift < high + COPTER_CLEAR { 0.12 } else { 1.0 };
        let k = if d > 0.01 { cruise * hold / d } else { 0.0 };
        let want = (off.0 * k + lead.0 * hold, off.1 * k + lead.1 * hold);
        let mut dv = (want.0 - h.vel.0, want.1 - h.vel.1);
        let m = (dv.0 * dv.0 + dv.1 * dv.1).sqrt();
        let pull = COPTER_PULL * dt * if hold < 1.0 { 2.5 } else { 1.0 };
        if m > pull {
            dv = (dv.0 / m * pull, dv.1 / m * pull);
        }
        h.vel = (h.vel.0 + dv.0, h.vel.1 + dv.1);
        let want_climb = ((want_lift - h.lift) * 1.2).clamp(-60.0, 150.0);
        h.climb += (want_climb - h.climb).clamp(-160.0 * dt, 160.0 * dt);
        h.lift += h.climb * dt;
        let next = (h.pos.0 + h.vel.0 * dt, h.pos.1 + h.vel.1 * dt);
        if roofs.roof(next) + 8.0 > h.lift {
            // Never through a wall: stand off it and climb.
            h.vel = (0.0, 0.0);
            h.climb = h.climb.max(60.0);
        } else {
            h.pos = next;
        }
        // It faces the way it goes across the screen (and does not flutter).
        let across = h.vel.0 - h.vel.1;
        if across.abs() > 0.6 {
            h.left = across < 0.0;
        }
        // The light: on when it has the mark in reach, following it.
        if let Some((p, _)) = mark {
            let f = (dt * 5.0).min(1.0);
            h.light = (h.light.0 + (p.0 - h.light.0) * f, h.light.1 + (p.1 - h.light.1) * f);
        }
        let on = mark.is_some() && dist(h.pos, h.light) < 8.0 && !h.leaving;
        h.lamp = if on { (h.lamp + dt * 1.5).min(1.0) } else { (h.lamp - dt * 1.5).max(0.0) };
        if h.leaving && dist(h.pos, h.home) < 1.5 {
            self.police.copter = None;
            self.police.roofs = None;
        } else {
            self.police.copter = Some(h);
        }
    }

    /// Returns true when the crime is over and its vehicles have gone home.
    fn crime_step(&mut self, k: usize, dt: f32) -> bool {
        let now = self.traffic.clock;
        let c = self.police.crimes[k].clone();
        let age = now - c.t0;
        let in_stage = now - c.stage_t;
        // The alarm, and the response it sends.
        let alarm_at = match c.kind {
            CrimeKind::Burglary => ALARM_BURGLARY,
            CrimeKind::Mugging => ALARM_MUGGING,
            CrimeKind::BankHeist => ALARM_HEIST,
        };
        if !c.alarm && age >= alarm_at && c.outcome == Outcome::Open {
            self.police.crimes[k].alarm = true;
            self.crime_report(k);
        }
        // Cruisers wanted on this call, and the ones sent so far.
        let alarm = self.police.crimes[k].alarm;
        if alarm && c.outcome == Outcome::Open && matches!(c.stage, Stage::Committing | Stage::Leaving) {
            let want = if c.kind == CrimeKind::BankHeist { 3 } else { 1 };
            let sent = self.police.crimes[k].cruisers.len();
            if sent < want {
                let tag = tag_of(c.id, sent as u32);
                let goal = self.foot_goal(k).unwrap_or(c.lane);
                // Each later car leaves a moment after the one before.
                let due = c.t0 + alarm_at + sent as f64 * 1.5;
                if now >= due && self.dispatch_cruiser(goal, tag, RESPONSE_PLAN, c.id as u64 ^ sent as u64) {
                    self.police.crimes[k].cruisers.push(tag);
                }
            }
        }
        // Stuck in traffic with no way round: the dispatcher sends the next
        // nearest patrol from the other side of the hold-up.
        if alarm
            && c.outcome == Outcome::Open
            && self.police.crimes[k].arrived.is_none()
            && matches!(c.stage, Stage::Committing | Stage::Leaving)
            && self.police.crimes[k].cruisers.len() < 4
        {
            let stuck: Vec<(i32, i32)> = self.police.crimes[k]
                .cruisers
                .iter()
                .filter_map(|&t| self.vi_of(t))
                .filter(|&i| {
                    let v = &self.traffic.vehicles[i];
                    !v.done() && v.held > 8.0 && (v.held % 6.0) < dt
                })
                .flat_map(|i| {
                    let v = &self.traffic.vehicles[i];
                    [v.tile(), v.tile_ahead(1.0), v.tile_ahead(2.0), v.tile_ahead(3.0)]
                })
                .collect();
            if !stuck.is_empty() {
                let n = self.police.crimes[k].cruisers.len() as u32;
                let tag = tag_of(c.id, 4 + n);
                let goal = self.foot_goal(k).unwrap_or(c.lane);
                let avoid: BTreeSet<(i32, i32)> = stuck.into_iter().collect();
                if self.dispatch_backup(goal, tag, &avoid, c.id as u64 ^ n as u64) {
                    self.police.crimes[k].cruisers.push(tag);
                }
            }
        }
        // First on the scene.
        if self.police.crimes[k].arrived.is_none() {
            let scene = (c.lane.0 as f32 + 0.5, c.lane.1 as f32 + 0.5);
            let culprit = match (c.stage, c.foot) {
                (Stage::Leaving, Some(f)) => Some(f.at(now - c.stage_t).0),
                _ => None,
            };
            let here = self.police.crimes[k].cruisers.iter().any(|&t| {
                self.vi_of(t).is_some_and(|i| {
                    let v = &self.traffic.vehicles[i];
                    let p = v.pose().0;
                    (v.vel < 0.6 && dist(p, scene) < 2.2) || culprit.is_some_and(|q| dist(p, q) < 1.6)
                })
            });
            if here {
                let secs = (now - (c.t0 + alarm_at)) as f32;
                self.police.crimes[k].arrived = Some(now);
                self.police.response.push(secs);
                if self.police.response.len() > 64 {
                    self.police.response.remove(0);
                }
            }
        }
        let arrived = self.police.crimes[k].arrived.is_some();
        // A car on a call that is held up (a wreck, a queue, a car that will
        // not move) goes round by another street.
        if matches!(c.stage, Stage::Committing | Stage::Leaving | Stage::Pursuit) {
            for (n, &t) in c.cruisers.iter().enumerate() {
                let Some(i) = self.vi_of(t) else { continue };
                let v = &self.traffic.vehicles[i];
                if v.done() || v.held < 3.0 || (v.held % 4.0) >= dt {
                    continue;
                }
                let ahead = [v.tile_ahead(0.9), v.tile_ahead(1.9)];
                let goal = v.to;
                self.splice_avoiding(i, goal, c.id as u64 ^ (n as u64) << 8 ^ v.held as u64, &ahead);
            }
        }
        match c.stage {
            Stage::Committing => {
                if c.kind == CrimeKind::BankHeist && c.getaway.is_none() && (in_stage * 2.0).fract() < (dt as f64) * 2.0 {
                    let tag = tag_of(c.id, 9);
                    if let Some(v) = self.parked_getaway(c.lane, tag, c.plan) {
                        self.traffic.vehicles.push(v);
                        self.police.crimes[k].getaway = Some(tag);
                    }
                }
                let commit = match c.kind {
                    CrimeKind::Burglary => COMMIT_BURGLARY,
                    CrimeKind::Mugging => COMMIT_MUGGING,
                    // The slow crew is still inside when the police get there.
                    CrimeKind::BankHeist if c.plan & 4 == 4 => RESPONSE_BUDGET,
                    CrimeKind::BankHeist => COMMIT_HEIST,
                };
                // The robbers hear the sirens: out as the first car closes in
                // (unless this is the day they are slow, plan bit 4, and are
                // taken at the door).
                let heard = c.kind == CrimeKind::BankHeist
                    && c.plan & 4 == 0
                    && in_stage >= 12.0
                    && c.cruisers.iter().any(|&t| {
                        self.vi_of(t).is_some_and(|i| {
                            let v = &self.traffic.vehicles[i];
                            route_len(&v.route) - v.travelled < 14.0
                        })
                    });
                // A car already at the door: the burglar is caught coming out,
                // the mugger with the victim, slow robbers on the steps.
                let caught = arrived && (c.kind != CrimeKind::BankHeist || c.plan & 4 == 4);
                if in_stage >= commit || heard || caught {
                    let foot = self.foot_path(k);
                    let c = &mut self.police.crimes[k];
                    c.foot = foot;
                    c.stage = Stage::Leaving;
                    c.stage_t = now;
                    if caught && c.kind != CrimeKind::BankHeist {
                        self.begin_arrest(k, false);
                    }
                }
            }
            Stage::Leaving => {
                if c.kind == CrimeKind::BankHeist && c.getaway.is_some() {
                    if arrived && c.plan & 4 == 4 {
                        // Slow: taken at the bank door, on the way to the car.
                        self.begin_arrest(k, false);
                    } else if in_stage >= TO_CAR {
                        // Into the car and away, whoever is in the street.
                        self.begin_pursuit(k);
                    }
                } else {
                    // On foot: the patrol car follows the culprit up the street.
                    if now - c.last_splice > 2.0 {
                        self.police.crimes[k].last_splice = now;
                        if let Some(goal) = self.foot_goal(k) {
                            for &t in &c.cruisers {
                                if let Some(i) = self.vi_of(t) {
                                    let to = self.traffic.vehicles[i].to;
                                    // (B256: a car that has come to rest goes the last
                                    // tile too: it waited a tile short, out of reach.)
                                    let v = &self.traffic.vehicles[i];
                                    let short = v.done() || v.vel < 0.05;
                                    if to != goal && (short || (to.0 - goal.0).abs() + (to.1 - goal.1).abs() > 1) {
                                        self.splice_to(i, goal, c.id as u64);
                                    }
                                }
                            }
                        }
                    }
                    if arrived {
                        self.begin_arrest(k, false);
                    } else if in_stage >= FOOT_WINDOW {
                        self.end_escaped(k);
                    }
                }
            }
            Stage::Pursuit => self.pursuit_step(k, dt),
            Stage::Arrest => {
                if in_stage >= ARREST_SECS {
                    self.end_arrest(k);
                }
            }
            Stage::Closing => {
                return self.closing_step(k);
            }
        }
        false
    }

    /// The lane tile the patrol drives to for a culprit on foot.
    fn foot_goal(&self, k: usize) -> Option<(i32, i32)> {
        let c = &self.police.crimes[k];
        if c.kind == CrimeKind::BankHeist && c.getaway.is_some() {
            return None;
        }
        let f = c.foot?;
        let (p, _) = f.at(self.traffic.clock - c.stage_t);
        // B256: the street right beside them first (`foot_ok` keeps them beside
        // one): the nearest-lane scan takes a diagonal tile as readily, and the
        // car pulled up there, out of reach.
        let t = (p.0.floor() as i32, p.1.floor() as i32);
        [(1, 0), (-1, 0), (0, 1), (0, -1)]
            .into_iter()
            .map(|(dx, dy)| (t.0 + dx, t.1 + dy))
            .find(|n| self.map.in_bounds(n.0, n.1) && self.map.at(n.0, n.1).kind.is_lane())
            .or_else(|| self.nearest_lane(t))
    }

    /// The culprit's way along the pavement from the door.
    fn foot_path(&self, k: usize) -> Option<Foot> {
        let c = &self.police.crimes[k];
        let door = c.door;
        let from = match c.lot.and_then(|(x, y)| self.lots.iter().find(|l| l.x == x && l.y == y)) {
            Some(l) => {
                // The doorstep: the lot edge in front of the door.
                let (dx, dy) = match l.front % 4 {
                    0 => (-0.45, 0.0),
                    1 => (0.0, -0.45),
                    2 => (0.45, 0.0),
                    _ => (0.0, 0.45),
                };
                (door.0 as f32 + 0.5 + dx, door.1 as f32 + 0.5 + dy)
            }
            None => (door.0 as f32 + 0.5, door.1 as f32 + 0.5),
        };
        let car = c.getaway.and_then(|t| self.vi_of(t));
        if let (CrimeKind::BankHeist, Some(i)) = (c.kind, car) {
            // To the getaway car's kerb side.
            let to = {
                let (p, _, n) = kerb_side(&self.traffic.vehicles[i]);
                (p.0 + n.0 * 0.3, p.1 + n.1 * 0.3)
            };
            let d = dist(from, to).max(0.01);
            return Some(Foot { from, dir: ((to.0 - from.0) / d, (to.1 - from.1) / d), speed: d / TO_CAR as f32, max: d });
        }
        // Along the pavement: the axis that keeps to sidewalk tiles longest.
        let mut best = ((1.0f32, 0.0f32), 0.0f32);
        for d in [(1.0f32, 0.0f32), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)] {
            let mut n = 0;
            for s in 1..=10 {
                let t = (door.0 + d.0 as i32 * s, door.1 + d.1 as i32 * s);
                if !self.foot_ok(t) {
                    break;
                }
                n = s;
            }
            let tie = hash2(door.0 + d.0 as i32, door.1 + d.1 as i32, self.seed) * 0.5;
            if n as f32 + tie > best.1 {
                best = (d, n as f32 + tie);
            }
        }
        let max = best.1.floor() + 0.3;
        let d0 = dist(from, (door.0 as f32 + 0.5, door.1 as f32 + 0.5));
        let _ = d0;
        let (speed, max) = match c.kind {
            CrimeKind::Mugging => (1.4, max.min(9.0)),
            _ => (0.45, max.min(6.0)),
        };
        // Start on the pavement tile itself (the doorstep is a step away).
        Some(Foot { from: (door.0 as f32 + 0.5, door.1 as f32 + 0.5), dir: best.0, speed, max })
    }

    /// Ground a culprit can walk along: the pavement, or open ground that is
    /// neither a street nor anybody's plot, beside a street (a patrol car has
    /// to be able to pull up next to them: a mugger who cut across a field
    /// left the car waiting at the nearest kerb, out of reach).
    fn foot_ok(&self, t: (i32, i32)) -> bool {
        if !self.map.in_bounds(t.0, t.1) {
            return false;
        }
        let beside = [(1, 0), (-1, 0), (0, 1), (0, -1)]
            .iter()
            .any(|(dx, dy)| self.map.in_bounds(t.0 + dx, t.1 + dy) && self.map.at(t.0 + dx, t.1 + dy).kind.is_lane());
        if !beside {
            return false;
        }
        let k = self.map.at(t.0, t.1).kind;
        if k == map::Kind::Sidewalk {
            return true;
        }
        k.is_walkable()
            && !k.is_lane()
            && !self.lots.iter().any(|l| t.0 >= l.x && t.0 < l.x + l.w && t.1 >= l.y && t.1 < l.y + l.h)
    }

    fn begin_pursuit(&mut self, k: usize) {
        let now = self.traffic.clock;
        let c = self.police.crimes[k].clone();
        let Some(gi) = c.getaway.and_then(|t| self.vi_of(t)) else {
            self.end_escaped(k);
            return;
        };
        let at = *self.traffic.vehicles[gi].route.last().unwrap();
        let prev = self.traffic.vehicles[gi].route[0];
        let mut blocked = BTreeSet::new();
        blocked.insert(prev);
        // The way out: the farthest exit the streets actually reach from here
        // (a portal on a road cut off by works or a morph is no way out).
        let Some(goal) = self
            .escape_goals(at)
            .into_iter()
            .find(|&g| crate::grid::route_lanes(&self.map, at, g, c.id as u64 ^ 0xF1EE, &BTreeSet::new()).is_some())
        else {
            self.end_escaped(k);
            return;
        };
        // The run: first across town (a street 18-32 tiles off, on the
        // screen if it can be), then out by the farthest way.
        let g = self.street_view();
        // Streets the wallpaper can see first; of the best of them, the one
        // whose whole run shows most of the car (the first 45 tiles of it).
        let mut ways: Vec<(f32, (i32, i32))> = self
            .lane_tiles()
            .into_iter()
            .filter(|t| {
                let d = (t.0 - at.0).abs() + (t.1 - at.1).abs();
                (18..=32).contains(&d)
            })
            .map(|t| {
                let on = self.on_screen(t.0, t.1) as i32 as f32;
                (on * (1.0 + g.at(t)) + 0.3 * hash2(t.0, t.1, self.seed ^ c.id as u64), t)
            })
            .collect();
        ways.sort_by(|a, b| b.0.total_cmp(&a.0));
        let pick: Vec<(i32, i32)> = ways.iter().step_by((ways.len() / 2 / RUNS).max(1)).take(RUNS).map(|w| w.1).collect();
        let shows = |r: &[(i32, i32)]| -> f32 {
            let run: Vec<(i32, i32)> = tile_by_tile(r).into_iter().take(45).collect();
            let v: Vec<f32> = run.iter().map(|&t| if self.on_screen(t.0, t.1) { g.at(t) } else { 0.0 }).collect();
            // A junction on it where a roadblock can be seen, and the car
            // coming up to it.
            let block = (12..run.len())
                .filter(|&j| self.lane_count(run[j]) >= 3)
                .map(|j| 0.5 * v[j] + v[j - 4..j].iter().sum::<f32>() / 8.0)
                .fold(0.0f32, f32::max);
            v.iter().sum::<f32>() / v.len().max(1) as f32 + 0.6 * block
        };
        let way = pick
            .into_iter()
            .filter_map(|w| {
                let r = crate::grid::route_lanes(&self.map, at, w, c.id as u64 ^ 0xF1EF, &blocked)?;
                Some((shows(&r), w))
            })
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .map(|w| w.1);
        let direct = |s: &Sim| {
            crate::grid::route_lanes(&s.map, at, goal, c.id as u64 ^ 0xF1EE, &blocked)
                .or_else(|| crate::grid::route_lanes(&s.map, at, goal, c.id as u64 ^ 0xF1EE, &BTreeSet::new()))
        };
        let via = way.and_then(|w| {
            let mut a = crate::grid::route_lanes(&self.map, at, w, c.id as u64 ^ 0xF1EF, &blocked)?;
            a.dedup();
            let mut back = BTreeSet::new();
            if a.len() >= 2 {
                back.insert(a[a.len() - 2]);
            }
            let mut b = crate::grid::route_lanes(&self.map, w, goal, c.id as u64 ^ 0xF1F0, &back)?;
            b.dedup();
            a.extend_from_slice(&b[1..]);
            Some(crate::traffic::simplify_route(&a))
        });
        let Some(mut r) = via.or_else(|| direct(self)) else {
            self.end_escaped(k);
            return;
        };
        r.dedup();
        // Tile by tile again (the roadblock and the stop cut it at tiles).
        let r = tile_by_tile(&r);
        if r.len() < 4 {
            self.end_escaped(k);
            return;
        }
        // B256: the only way out is back past where it stands. It turns round on
        // the spot only where nothing stands in the way (it turned onto the
        // cruiser pulled up behind it): with the police there it is boxed in and
        // the arrest begins, with anybody else in the way it waits.
        if r[1] == prev {
            let mut turned = self.traffic.vehicles[gi].clone();
            turned.route = r.clone();
            turned.travelled = 0.0;
            let body = turned.footprint();
            let mut hit = false;
            let mut police = false;
            for (j, o) in self.traffic.vehicles.iter().enumerate() {
                if j != gi && !o.wreck && o.footprint().overlaps(&body) {
                    hit = true;
                    police |= self.police.crimes[k].cruisers.contains(&o.started);
                }
            }
            if hit {
                if police {
                    let c = &mut self.police.crimes[k];
                    c.stage = Stage::Pursuit;
                    c.stage_t = now;
                    c.foot = None;
                    c.stopping = true;
                }
                return;
            }
        }
        let v = &mut self.traffic.vehicles[gi];
        let mut route = vec![prev];
        if r[1] == prev {
            // It has to turn: pull out the other way (a short reverse is
            // never drawn: start the run from where it stands).
            route = r.clone();
            v.travelled = 0.0;
        } else {
            route.extend(r);
            v.travelled = 1.0;
        }
        v.route = route;
        v.to = goal;
        v.jn = Default::default();
        let c = &mut self.police.crimes[k];
        c.stage = Stage::Pursuit;
        c.stage_t = now;
        c.foot = None;
        c.last_splice = -99.0;
        self.police.pursuits += 1;
        self.pursuit_report(k);
    }

    fn pursuit_step(&mut self, k: usize, dt: f32) {
        let now = self.traffic.clock;
        let c = self.police.crimes[k].clone();
        let in_stage = now - c.stage_t;
        let Some(gi) = c.getaway.and_then(|t| self.vi_of(t)) else {
            self.end_escaped(k);
            return;
        };
        // The stop is under way: once it stands, the arrest begins.
        if c.stopping {
            if self.traffic.vehicles[gi].vel < 0.05 {
                self.begin_arrest(k, true);
            }
            return;
        }
        // Boxed in: it has stood for some seconds with a cruiser right by it
        // (one got in front of it, or it is stuck in a queue with the police
        // behind). It is over.
        if self.traffic.vehicles[gi].vel < 0.05
            && self.traffic.vehicles[gi].held > 4.0
            && in_stage > 4.0
            && c.cruisers.iter().filter_map(|&t| self.vi_of(t)).any(|i| dist(self.traffic.vehicles[i].pose().0, self.traffic.vehicles[gi].pose().0) < 1.8)
        {
            self.police.crimes[k].stopping = true;
            return;
        }
        // Keep the cruisers on its tail: the lead car drives to the suspect,
        // the next one follows the lead (the file of a chase).
        let gpos = self.traffic.vehicles[gi].pose().0;
        // Aim well up the suspect's own road: a car driving to where the
        // suspect *is* brakes for the end of its route and drops back; the
        // following distance keeps it behind anyway.
        let gtile = self.traffic.vehicles[gi].tile_ahead(6.0);
        let chasers: Vec<f64> = c
            .cruisers
            .iter()
            .copied()
            .filter(|t| c.roadblock.map_or(true, |(rt, _)| rt != *t))
            .collect();
        if now - c.last_splice > 1.5 {
            self.police.crimes[k].last_splice = now;
            let mut lead_tile = gtile;
            for (n, &t) in chasers.iter().enumerate() {
                let Some(i) = self.vi_of(t) else { continue };
                let goal = lead_tile;
                let to = self.traffic.vehicles[i].to;
                if (to.0 - goal.0).abs() + (to.1 - goal.1).abs() > 1 {
                    self.splice_to(i, goal, c.id as u64 ^ n as u64);
                }
                lead_tile = self.traffic.vehicles[i].tile_ahead(4.0);
            }
        }
        // The roadblock: a car cuts across to a junction ahead of the suspect.
        if c.plan & 1 == 1 && c.roadblock.is_none() && in_stage > 3.0 && in_stage < 40.0 {
            if let Some(rb) = self.place_roadblock(k, gi) {
                self.police.crimes[k].roadblock = Some(rb);
                self.police.roadblocks += 1;
            }
        }
        // Boxed in at the roadblock.
        if let Some((rt, j)) = c.roadblock {
            if let Some(ri) = self.vi_of(rt) {
                let rv = &self.traffic.vehicles[ri];
                let ready = rv.done() || dist(rv.pose().0, (j.0 as f32 + 0.5, j.1 as f32 + 0.5)) < 0.9;
                if let Some(dj) = self.dist_along(gi, j) {
                    let v = self.traffic.vehicles[gi].vel;
                    let need = v * v / (2.0 * 0.95) + 1.6;
                    if ready && dj <= need + 1.2 && dj > 1.2 {
                        let ahead = (dj - 1.4).max(0.3);
                        self.stop_ahead(gi, ahead);
                        self.police.crimes[k].stopping = true;
                        return;
                    }
                }
            }
        }
        // Run down from behind: the lead cruiser sits on its bumper.
        if let Some(li) = chasers.first().and_then(|&t| self.vi_of(t)) {
            let lp = self.traffic.vehicles[li].pose().0;
            let close = dist(lp, gpos) < 2.2;
            let cf = &mut self.police.crimes[k].close_for;
            *cf = if close { *cf + dt } else { (*cf - dt).max(0.0) };
            if c.plan & 2 == 2 && in_stage > 25.0 && self.police.crimes[k].close_for > 3.0 {
                self.stop_ahead(gi, 1.6);
                self.police.crimes[k].stopping = true;
                return;
            }
        }
        // Lost: out of town, or the chase has gone on too long.
        let g = &self.traffic.vehicles[gi];
        let left = route_len(&g.route) - g.travelled;
        if in_stage > PURSUIT_MAX || left < 1.5 {
            self.end_escaped(k);
        }
    }

    /// Distance along vehicle `vi`'s route to the start of tile `t`, if `t`
    /// is ahead on it.
    fn dist_along(&self, vi: usize, t: (i32, i32)) -> Option<f32> {
        let v = &self.traffic.vehicles[vi];
        let mut acc = 0.0f32;
        for w in v.route.windows(2) {
            let seg = ((w[1].0 - w[0].0).abs() + (w[1].1 - w[0].1).abs()) as f32;
            if w[1] == t && acc + seg > v.travelled {
                return Some(acc + seg - v.travelled);
            }
            acc += seg;
        }
        None
    }

    /// A junction ahead of the suspect that a cruiser can reach first, and the
    /// cruiser sent to stand in it.
    fn place_roadblock(&mut self, k: usize, gi: usize) -> Option<(f64, (i32, i32))> {
        let c = self.police.crimes[k].clone();
        let tag = tag_of(c.id, 3);
        let g = &self.traffic.vehicles[gi];
        let nk = next_node(g);
        let route: Vec<(i32, i32)> = g.route.clone();
        let gv = g.vel.max(1.2);
        let travelled = g.travelled;
        let on_route: BTreeSet<(i32, i32)> = route.iter().copied().collect();
        let mut acc = 0.0f32;
        let mut dists: Vec<f32> = Vec::with_capacity(route.len());
        dists.push(0.0);
        for w in route.windows(2) {
            acc += ((w[1].0 - w[0].0).abs() + (w[1].1 - w[0].1).abs()) as f32;
            dists.push(acc);
        }
        let g = self.street_view();
        // The junction the wallpaper shows best, with the four tiles the
        // suspect comes to it by; the nearer of two alike (a roadblock off
        // the picture still beats none).
        let score = |j: usize| {
            let on = self.on_screen(route[j].0, route[j].1) as i32 as f32;
            on * (g.at(route[j]) + g.along(&route[j.saturating_sub(4)..j]))
        };
        let mut order: Vec<(i32, usize)> = (nk..route.len().saturating_sub(2)).map(|j| ((score(j) * -8.0) as i32, j)).collect();
        order.sort();
        for (_, j) in order {
            let ahead = dists[j] - travelled;
            if ahead < 9.0 {
                continue;
            }
            if ahead > 50.0 {
                continue;
            }
            let t = route[j];
            if self.lane_count(t) < 3 {
                continue;
            }
            // A cross street into the junction, off the suspect's route.
            for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                let side = (t.0 + dx, t.1 + dy);
                if on_route.contains(&side) || !self.map.in_bounds(side.0, side.1) || !self.map.at(side.0, side.1).kind.is_lane() {
                    continue;
                }
                let origin = self.police_origin();
                // Into the cross street without passing through the junction
                // itself (it would come out of the side street backwards).
                let mut blocked: BTreeSet<(i32, i32)> = BTreeSet::new();
                blocked.insert(t);
                let Some(mut r) = crate::grid::route_lanes(&self.map, origin, side, c.id as u64 ^ 0x2B, &blocked) else {
                    continue;
                };
                r.dedup();
                r.push(t);
                if r.len() < 4 {
                    continue;
                }
                // It must stand there before the suspect: cut the run so it
                // is a patrol car already near (three tiles out at least).
                let eta_g = ahead / gv;
                let speed = VehicleKind::Emergency.speed() * 1.15 * 0.6;
                let max_tiles = (((eta_g - 3.0).max(0.0) * speed) as usize).max(3);
                let first = r.len().saturating_sub(max_tiles + 1);
                let last = r.len().saturating_sub(4);
                if first > last {
                    continue;
                }
                let mut s = first;
                while s <= last {
                    let v = self.police_vehicle(r[s..].to_vec(), tag, VehicleKind::Emergency, style::POLICE, 1.15);
                    if self.spot_clear(&v) {
                        self.traffic.vehicles.push(v);
                        self.police.crimes[k].cruisers.push(tag);
                        return Some((tag, t));
                    }
                    s += 2;
                }
            }
        }
        None
    }

    /// Hands up: the suspects stop where they are (out of the car, or on the
    /// pavement), the officers get out of their cruisers.
    fn begin_arrest(&mut self, k: usize, from_car: bool) {
        let now = self.traffic.clock;
        let c = self.police.crimes[k].clone();
        // Where the suspects stand.
        let mut held: Vec<(f32, f32)> = Vec::new();
        if from_car {
            if let Some(gi) = c.getaway.and_then(|t| self.vi_of(t)) {
                let (p, d, n) = kerb_side(&self.traffic.vehicles[gi]);
                held.push((p.0 + n.0 * 0.34 + d.0 * 0.1, p.1 + n.1 * 0.34 + d.1 * 0.1));
                if c.suspects.len() > 1 {
                    held.push((p.0 + n.0 * 0.34 - d.0 * 0.32, p.1 + n.1 * 0.34 - d.1 * 0.32));
                }
            }
        } else if let Some(f) = c.foot {
            let (p, _) = f.at(now - c.stage_t);
            held.push(p);
            if c.suspects.len() > 1 {
                held.push((p.0 + f.dir.1 * 0.3 - f.dir.0 * 0.25, p.1 - f.dir.0 * 0.3 - f.dir.1 * 0.25));
            }
        }
        if held.is_empty() {
            held.push((c.door.0 as f32 + 0.5, c.door.1 as f32 + 0.5));
        }
        // The officers: two from the first car on the scene, or one from each
        // of the first two.
        let mut cars: Vec<(f64, usize)> = c.cruisers.iter().filter_map(|&t| self.vi_of(t).map(|i| (t, i))).collect();
        let near = held[0];
        cars.sort_by(|a, b| {
            let da = dist(self.traffic.vehicles[a.1].pose().0, near);
            let db = dist(self.traffic.vehicles[b.1].pose().0, near);
            da.total_cmp(&db)
        });
        let mut officers: Vec<Officer> = Vec::new();
        for &(t, i) in cars.iter().take(2) {
            let (p, d, n) = kerb_side(&self.traffic.vehicles[i]);
            officers.push(Officer {
                door: (p.0 + n.0 * 0.32 + d.0 * 0.12, p.1 + n.1 * 0.32 + d.1 * 0.12),
                back: (p.0 + n.0 * 0.32 - d.0 * 0.2, p.1 + n.1 * 0.32 - d.1 * 0.2),
                takes: None,
                car: t,
            });
        }
        if officers.len() == 1 {
            // The partner, out of the driver's side and round the back.
            let i = cars[0].1;
            let (p, d, n) = kerb_side(&self.traffic.vehicles[i]);
            officers.push(Officer {
                door: (p.0 - n.0 * 0.05 - d.0 * 0.45, p.1 - n.1 * 0.05 - d.1 * 0.45),
                back: officers[0].back,
                takes: None,
                car: cars[0].0,
            });
        }
        for (n, s) in held.iter().enumerate().take(officers.len()) {
            let _ = s;
            officers[n].takes = Some(n);
        }
        // Everybody stops: the cruisers stand where they are.
        for &(_, i) in cars.iter() {
            let a = {
                let v = &self.traffic.vehicles[i];
                (v.vel * v.vel / 1.9 + 0.3).min(2.5)
            };
            if !self.traffic.vehicles[i].done() {
                self.stop_ahead(i, a);
            }
        }
        let c = &mut self.police.crimes[k];
        c.held_at = held;
        c.officers = officers;
        c.stage = Stage::Arrest;
        c.stage_t = now;
        c.outcome = Outcome::Arrested;
        self.police.arrests += 1;
        self.arrest_report(k);
    }

    /// The doors shut: the cruisers take the suspects to the precinct, the
    /// rest go home, the tow truck is called for a getaway car.
    fn end_arrest(&mut self, k: usize) {
        let now = self.traffic.clock;
        let c = self.police.crimes[k].clone();
        self.send_home(&c.cruisers.clone(), c.id as u64);
        if let Some(gi) = c.getaway.and_then(|t| self.vi_of(t)) {
            // The car is evidence: it waits for the tow.
            let _ = gi;
            let tag = tag_of(c.id, 10);
            let at = self.traffic.vehicles[gi].tile();
            if self.dispatch_tow(at, tag, c.id as u64) {
                self.police.crimes[k].tow = Some(tag);
            }
        }
        let c2 = &mut self.police.crimes[k];
        c2.stage = Stage::Closing;
        c2.stage_t = now;
        // The court: the next day, mid-morning.
        let names: Vec<String> = c
            .suspects
            .iter()
            .filter_map(|&i| self.people.list.get(i as usize).map(|p| p.name()))
            .collect();
        let years = match c.kind {
            CrimeKind::BankHeist => 6 + (c.plan % 7),
            CrimeKind::Burglary => 1 + (c.plan % 3),
            CrimeKind::Mugging => 1 + (c.plan % 2),
        };
        let what = match c.kind {
            CrimeKind::BankHeist => format!("the robbery of the {}", c.place),
            CrimeKind::Burglary => format!("the break-in at {}", c.place),
            CrimeKind::Mugging => "a street robbery".to_string(),
        };
        let who = match names.len() {
            0 => "the accused".to_string(),
            1 => names[0].clone(),
            _ => format!("{} and {}", names[0], names[1]),
        };
        let verb = if names.len() > 1 { "are" } else { "is" };
        let line = format!("court: {who} {verb} sentenced to {years} years for {what}");
        let day = (self.time / DAY).floor() + 1.0;
        let due = day * DAY + (9.5 + (c.plan % 5) as f64 * 0.5) * HOUR;
        self.police.court.push((due.max(self.time + HOUR), line));
        self.police.jailed += c.suspects.len() as u32;
    }

    fn end_escaped(&mut self, k: usize) {
        let now = self.traffic.clock;
        let c = self.police.crimes[k].clone();
        self.send_home(&c.cruisers, c.id as u64);
        if let Some(gi) = c.getaway.and_then(|t| self.vi_of(t)) {
            // It goes on out of town as any other car.
            let v = &mut self.traffic.vehicles[gi];
            v.scene = false;
            v.started = now.max(1.0);
        }
        let c2 = &mut self.police.crimes[k];
        c2.getaway = None;
        c2.stage = Stage::Closing;
        c2.stage_t = now;
        c2.outcome = Outcome::Escaped;
        self.police.escapes += 1;
        self.escape_report(k);
    }

    /// The cruisers drive back to the precinct, lights off (an ordinary car's
    /// pace: the call is over).
    fn send_home(&mut self, tags: &[f64], seed: u64) {
        let home = self.police_origin();
        for (n, &t) in tags.iter().enumerate() {
            let Some(i) = self.vi_of(t) else { continue };
            {
                let v = &mut self.traffic.vehicles[i];
                v.kind = VehicleKind::Car;
                v.pace = 1.0;
            }
            if self.traffic.vehicles[i].done() {
                let here = *self.traffic.vehicles[i].route.last().unwrap();
                let prev = self.traffic.vehicles[i].route.iter().rev().nth(1).copied().unwrap_or(here);
                let mut blocked = BTreeSet::new();
                blocked.insert(prev);
                let r = crate::grid::route_lanes(&self.map, here, home, seed ^ n as u64, &blocked)
                    .or_else(|| crate::grid::route_lanes(&self.map, here, home, seed ^ n as u64, &BTreeSet::new()));
                let v = &mut self.traffic.vehicles[i];
                match r {
                    Some(mut r) if r.len() >= 2 && here != home => {
                        r.dedup();
                        if r[1] == prev {
                            v.route = r;
                            v.travelled = 0.0;
                        } else {
                            let mut nr = v.route.clone();
                            nr.extend_from_slice(&r[1..]);
                            v.route = nr;
                        }
                        v.to = home;
                        v.jn = Default::default();
                    }
                    _ => {
                        v.to = home;
                    }
                }
            } else {
                self.splice_to(i, home, seed ^ n as u64);
            }
            self.traffic.vehicles[i].scene = false;
        }
    }

    /// The tow truck for a getaway car, from the far side of town.
    fn dispatch_tow(&mut self, at: (i32, i32), tag: f64, seed: u64) -> bool {
        let Some(target) = self.nearest_lane(at) else { return false };
        let origin = self.police_origin();
        let Some(mut r) = crate::grid::route_lanes(&self.map, origin, target, seed ^ 0x70, &BTreeSet::new()) else {
            return false;
        };
        r.dedup();
        // Stop a tile short of the car, in front of it.
        if r.len() > 2 {
            r.pop();
        }
        if r.len() < 2 {
            return false;
        }
        // A recovery truck already out nearby (twenty tiles at most).
        let max = 20usize;
        let first = r.len().saturating_sub(max + 1);
        let last = r.len().saturating_sub(2);
        let mut s = first;
        while s <= last {
            let mut v = self.police_vehicle(r[s..].to_vec(), tag, VehicleKind::Truck, style::TOW_TRUCK, 1.25);
            v.to = target;
            if self.spot_clear(&v) {
                self.traffic.vehicles.push(v);
                return true;
            }
            s += 2;
        }
        false
    }

    /// After the arrest or the escape: wait for the tow to take the car, then
    /// close the file. Returns true when done.
    fn closing_step(&mut self, k: usize) -> bool {
        let now = self.traffic.clock;
        let c = self.police.crimes[k].clone();
        if let Some(gt) = c.getaway {
            let tow_here = c.tow.and_then(|t| self.vi_of(t)).is_some_and(|i| self.traffic.vehicles[i].done());
            let waited = now - c.stage_t;
            if tow_here || waited > 90.0 || c.tow.is_none() {
                if tow_here || c.tow.is_none() || waited > 90.0 {
                    let hold = if c.tow.is_some() && !tow_here { 0.0 } else { 6.0 };
                    let since = self.police.crimes[k].last_splice;
                    if since < c.stage_t {
                        self.police.crimes[k].last_splice = now;
                        return false;
                    }
                    if now - since < hold {
                        return false;
                    }
                    // The tow takes it away.
                    self.traffic.vehicles.retain(|v| v.started != gt);
                    self.police.crimes[k].getaway = None;
                    if let Some(tt) = c.tow {
                        self.send_home(&[tt], c.id as u64 ^ 0x77);
                    }
                }
            } else {
                return false;
            }
        }
        // Once the yard has its cars back (or a few minutes have gone), the
        // file is closed: the vehicles still out are ordinary traffic now.
        true
    }

    /// Close a crime the traffic did not play (the sim clock moved on).
    fn close_quietly(&mut self, k: usize) {
        let c = self.police.crimes.remove(k);
        let tags: Vec<f64> = c.cruisers.iter().copied().chain(c.tow).collect();
        self.send_home(&tags, c.id as u64);
        if let Some(g) = c.getaway {
            self.traffic.vehicles.retain(|v| v.started != g);
        }
        if c.outcome == Outcome::Open {
            if c.plan % 3 != 0 {
                self.police.arrests += 1;
                self.police.jailed += c.suspects.len() as u32;
            } else {
                self.police.escapes += 1;
            }
        }
    }

    // -----------------------------------------------------------------------
    // The feed
    // -----------------------------------------------------------------------

    fn crime_report(&mut self, k: usize) {
        let c = self.police.crimes[k].clone();
        if c.told & 1 != 0 {
            return;
        }
        self.police.crimes[k].told |= 1;
        let street = self.street_at(c.door.0, c.door.1);
        let district = self.district_label_at(c.door.0, c.door.1);
        let h = hash2(c.door.0, c.door.1, self.seed ^ 0xB124_A1);
        let unit_no = 10 + (c.plan % 40);
        let text = match c.kind {
            CrimeKind::BankHeist => pick3(
                h,
                format!("silent alarm at the {} on {street}: three units responding", c.place),
                format!("robbery in progress at the {}, {street}; cruisers leave the precinct", c.place),
                format!("armed robbers inside the {} on {street}; police converge on {district}", c.place),
            ),
            CrimeKind::Burglary => pick3(
                h,
                format!("break-in reported at {} on {street}; car {unit_no} responding", c.place),
                format!("burglar alarm at {} on {street}: a patrol is on its way", c.place),
                format!("someone is breaking into {} on {street}, {district}", c.place),
            ),
            CrimeKind::Mugging => pick3(
                h,
                format!("a mugging on {street}, {district}: officers responding"),
                format!("street robbery on a dark stretch of {street}; car {unit_no} on its way"),
                format!("a passer-by robbed on {street}; police search {district}"),
            ),
        };
        self.file_bulletin(text.clone(), crate::story::Urgency::Urgent, Some(c.door));
        self.chron(Topic::Crime, c.kind.index() as i32, &text);
    }

    fn pursuit_report(&mut self, k: usize) {
        let c = self.police.crimes[k].clone();
        let district = self.district_label_at(c.door.0, c.door.1);
        let text = format!("pursuit under way: robbers flee the {} through {district}, cruisers in chase", c.place);
        self.file_bulletin(text.clone(), crate::story::Urgency::Urgent, Some(c.lane));
        self.chron(Topic::Crime, 10, &text);
    }

    fn arrest_report(&mut self, k: usize) {
        let c = self.police.crimes[k].clone();
        let at = c.held_at.first().map(|p| (p.0.floor() as i32, p.1.floor() as i32)).unwrap_or(c.door);
        let street = self.street_at(at.0, at.1);
        let name = c.suspects.first().and_then(|&i| self.people.list.get(i as usize)).map(|p| p.name());
        let who = name.unwrap_or_else(|| "a suspect".into());
        let text = match (c.kind, c.roadblock.is_some() && c.stopping) {
            (CrimeKind::BankHeist, true) => format!("roadblock on {street}: {who} and an accomplice arrested after the {} robbery", c.place),
            (CrimeKind::BankHeist, false) if c.stopping => format!("{who} pulled over and arrested on {street} after a chase from the {}", c.place),
            (CrimeKind::BankHeist, false) => format!("robbers taken at the door of the {}: {who} in custody", c.place),
            (CrimeKind::Burglary, _) => format!("burglar caught on {street}: {who} arrested with the loot"),
            (CrimeKind::Mugging, _) => format!("{who} arrested on {street} after a mugging"),
        };
        self.file_bulletin(text.clone(), crate::story::Urgency::Urgent, Some(at));
        self.chron(Topic::Crime, 20 + c.kind.index() as i32, &text);
    }

    fn escape_report(&mut self, k: usize) {
        let c = self.police.crimes[k].clone();
        let district = self.district_label_at(c.door.0, c.door.1);
        let text = match c.kind {
            CrimeKind::BankHeist => format!("the {} robbers lose the police after a chase through {district}", c.place),
            CrimeKind::Burglary => format!("the {} burglar got away; police are searching {district}", c.place),
            CrimeKind::Mugging => format!("the mugger vanished into the side streets of {district}"),
        };
        self.file_bulletin(text.clone(), crate::story::Urgency::Notice, Some(c.door));
        self.chron(Topic::Crime, 30 + c.kind.index() as i32, &text);
    }

    // -----------------------------------------------------------------------
    // What the renderer draws
    // -----------------------------------------------------------------------

    /// The people of the live crimes: culprits, victims, officers. Pure
    /// functions of the traffic clock and the vehicles' poses, so they move
    /// as smoothly as the cars do. Appended after the kerb courtesy (an
    /// officer stands in the road beside the cruiser on purpose).
    pub fn police_figures_into(&self, out: &mut Vec<Figure>) {
        let now = self.traffic.clock;
        for c in &self.police.crimes {
            let in_stage = (now - c.stage_t) as f32;
            let fig = |x: f32, y: f32, pose: Pose, tone: u8, dir: u8, prop: Prop, d: f32| Figure {
                x,
                y,
                pose,
                tone,
                child: false,
                prop,
                dir,
                open: false,
                lift: 0,
                gait: Gait::along(d),
            };
            let crook = |i: usize| -> u8 {
                if c.kind == CrimeKind::Mugging {
                    // A mugger is in street clothes.
                    c.suspects.get(i).and_then(|&p| self.people.list.get(p as usize)).map_or(1, |p| p.tone % 8)
                } else {
                    TONE_CROOK
                }
            };
            match c.stage {
                Stage::Committing => {
                    if c.kind == CrimeKind::Mugging {
                        // The mugger and the victim face to face.
                        let p = (c.door.0 as f32 + 0.5, c.door.1 as f32 + 0.5);
                        out.push(fig(p.0 - 0.18, p.1, Pose::Chat, crook(0), 0, Prop::None, -1.0));
                        out.push(fig(p.0 + 0.18, p.1, Pose::HandsUp, c.victim_tone, 2, Prop::None, -1.0));
                    }
                }
                Stage::Leaving => {
                    let Some(f) = c.foot else { continue };
                    let (p, d) = f.at(in_stage as f64);
                    let moving = d < f.max - 0.01;
                    match c.kind {
                        CrimeKind::BankHeist => {
                            for i in 0..c.suspects.len().min(2) {
                                let off = i as f32 * 0.28;
                                let q = (p.0 - f.dir.0 * off + f.dir.1 * 0.12 * i as f32, p.1 - f.dir.1 * off - f.dir.0 * 0.12 * i as f32);
                                let pose = if moving { Pose::Walk } else { Pose::Stand };
                                out.push(fig(q.0, q.1, pose, TONE_CROOK, facing(f.dir), Prop::Bag, d));
                            }
                        }
                        CrimeKind::Burglary => {
                            let pose = if moving { Pose::Walk } else { Pose::Stand };
                            out.push(fig(p.0, p.1, pose, TONE_CROOK, facing(f.dir), Prop::Bag, d));
                        }
                        CrimeKind::Mugging => {
                            let pose = if moving { Pose::Run } else { Pose::Walk };
                            out.push(fig(p.0, p.1, pose, crook(0), facing(f.dir), Prop::None, d));
                            let v = (c.door.0 as f32 + 0.5, c.door.1 as f32 + 0.5);
                            out.push(fig(v.0 + 0.18, v.1, Pose::Wave, c.victim_tone, facing(f.dir), Prop::None, -1.0));
                        }
                    }
                }
                Stage::Arrest => {
                    self.arrest_figures(c, in_stage, out);
                }
                Stage::Pursuit | Stage::Closing => {
                    // A mugger who got away keeps running a little while.
                    if c.outcome == Outcome::Escaped && c.kind != CrimeKind::BankHeist && in_stage < 6.0 {
                        if let Some(f) = c.foot {
                            let f2 = Foot { max: f.max + 6.0, speed: 1.4, ..f };
                            let (p, d) = f2.at(FOOT_WINDOW + in_stage as f64);
                            out.push(fig(p.0, p.1, Pose::Run, crook(0), facing(f.dir), Prop::None, d));
                        }
                    }
                }
            }
        }
    }

    fn arrest_figures(&self, c: &Crime, t: f32, out: &mut Vec<Figure>) {
        let mk = |p: (f32, f32), pose: Pose, tone: u8, dir: u8, prop: Prop, d: f32| Figure {
            x: p.0,
            y: p.1,
            pose,
            tone,
            child: false,
            prop,
            dir,
            open: false,
            lift: 0,
            gait: Gait::along(d),
        };
        let crook_tone = |i: usize| -> u8 {
            if c.kind == CrimeKind::Mugging {
                c.suspects.get(i).and_then(|&p| self.people.list.get(p as usize)).map_or(1, |p| p.tone % 8)
            } else {
                TONE_CROOK
            }
        };
        // Timeline (seconds into the arrest).
        const OUT: f32 = 2.5; // the officers are out, sidearms drawn
        const WALK_IN: f32 = 6.0;
        const CUFF: f32 = 14.0;
        const ESCORT: f32 = 22.0;
        const IN: f32 = 32.0;
        if t >= IN {
            return;
        }
        let n_sus = c.held_at.len();
        // Where each suspect is at time t.
        let mut sus_pos: Vec<((f32, f32), Pose, u8, f32)> = Vec::new();
        for (i, &h) in c.held_at.iter().enumerate() {
            let off = c.officers.iter().find(|o| o.takes == Some(i));
            let face_to = c.officers.first().map(|o| o.door).unwrap_or(h);
            let fd = (face_to.0 - h.0, face_to.1 - h.1);
            if t < ESCORT {
                let pose = if t < CUFF + 1.5 { Pose::HandsUp } else { Pose::Cuffed };
                sus_pos.push((h, pose, facing(fd), -1.0));
            } else {
                let to = off.map(|o| o.back).unwrap_or(h);
                let u = ((t - ESCORT) / (IN - ESCORT - 1.0)).min(1.0);
                let p = lerp(h, to, u);
                let d = dist(h, p);
                let pose = if u < 1.0 { Pose::Walk } else { Pose::Cuffed };
                sus_pos.push((p, pose, facing((to.0 - h.0, to.1 - h.1)), d));
            }
        }
        for (i, s) in sus_pos.iter().enumerate() {
            if t >= IN - 0.5 && i < n_sus {
                continue;
            }
            out.push(mk(s.0, s.1, crook_tone(i), s.2, Prop::None, s.3));
        }
        // The officers.
        for o in &c.officers {
            let target = o.takes.and_then(|i| c.held_at.get(i).copied()).unwrap_or(c.held_at[0]);
            let td = (target.0 - o.door.0, target.1 - o.door.1);
            let tl = (td.0 * td.0 + td.1 * td.1).sqrt().max(0.01);
            let beside = (target.0 - td.0 / tl * 0.24, target.1 - td.1 / tl * 0.24);
            let (p, pose, dir, d) = if t < OUT {
                // Stepping out of the car door.
                (o.door, Pose::Stand, facing(td), -1.0)
            } else if t < WALK_IN || o.takes.is_none() {
                if o.takes.is_none() && t >= ESCORT {
                    (o.door, Pose::Stand, facing(td), -1.0)
                } else {
                    (o.door, Pose::Aim, facing(td), -1.0)
                }
            } else if t < CUFF {
                // Walking up, sidearm still on them, then the cuffs.
                let u = ((t - WALK_IN) / (CUFF - WALK_IN - 2.0)).min(1.0);
                let p = lerp(o.door, beside, u);
                if u < 1.0 {
                    (p, Pose::Walk, facing(td), dist(o.door, p))
                } else {
                    (p, Pose::Aim, facing(td), -1.0)
                }
            } else if t < ESCORT {
                (beside, Pose::Cuff, facing(td), -1.0)
            } else {
                // Walking the suspect to the back door.
                let u = ((t - ESCORT) / (IN - ESCORT - 1.0)).min(1.0);
                let to = (o.back.0 - td.0 / tl * 0.24, o.back.1 - td.1 / tl * 0.24);
                let p = lerp(beside, to, u);
                let pose = if u < 1.0 { Pose::Walk } else { Pose::Stand };
                (p, pose, facing((to.0 - beside.0, to.1 - beside.1)), dist(beside, p) + tl)
            };
            out.push(mk(p, pose, TONE_POLICE, dir, Prop::None, d));
        }
    }

    // -----------------------------------------------------------------------
    // Stills and tests
    // -----------------------------------------------------------------------

    /// Stage a crime of `kind` now (a still, a test): returns its id. The
    /// traffic clock plays it from here.
    pub fn stage_crime(&mut self, kind: CrimeKind, salt: u64) -> Option<u32> {
        self.start_crime(kind, salt)
    }

    /// Stage a crime with its plan fixed: bit 0 the roadblock, bit 1 the stop
    /// from behind, bit 2 taken at the bank door (tests and stills choose the
    /// ending they show).
    pub fn stage_crime_plan(&mut self, kind: CrimeKind, salt: u64, plan: u32) -> Option<u32> {
        let id = self.start_crime(kind, salt)?;
        if let Some(c) = self.police.crimes.iter_mut().find(|c| c.id == id) {
            c.plan = (c.plan & !7) | (plan & 7);
        }
        Some(id)
    }

    /// Stage a crime at a chosen lot (stills: a bank's branch on a street the
    /// frame can see). A bank robbery takes the name of the town's first bank.
    pub fn stage_crime_at(&mut self, kind: CrimeKind, lot: (i32, i32), salt: u64, plan: u32) -> Option<u32> {
        let l = self.lots.iter().find(|l| (l.x, l.y) == lot && l.finished())?;
        let door = people::door_tile(l);
        let place = match kind {
            CrimeKind::BankHeist => {
                let bank = self.civics.companies.iter().find(|c| c.is_bank() && !c.closed)?;
                format!("{} branch", bank.name())
            }
            _ => self.place_name(lot.0, lot.1),
        };
        let id = self.start_crime_at(kind, salt, (Some(lot), door, place))?;
        if let Some(c) = self.police.crimes.iter_mut().find(|c| c.id == id) {
            c.plan = (c.plan & !7) | (plan & 7);
        }
        Some(id)
    }

    /// The live crime with this id.
    pub fn crime(&self, id: u32) -> Option<&Crime> {
        self.police.crimes.iter().find(|c| c.id == id)
    }
}
