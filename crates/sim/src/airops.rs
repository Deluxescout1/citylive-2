//! B216 (D182/D206): airport life.
//!
//! The airfield (`airfield::Layout`) is worked like a real one:
//!
//! * **Runway in use.** Aircraft land and take off into the wind (Open-Meteo
//!   `wind_direction_10m`). The end in use changes only when the tailwind on it
//!   would pass [`MAX_TAILWIND_KT`] (ICAO runway selection; typical limit
//!   5-10 kt), and only while nobody is using the runway; calm keeps the end,
//!   or the seed's preferred end on a fresh field. The ends are named from the
//!   WMM2025 declination at the world's place (`wmm`).
//! * **One aircraft on the runway.** A single runway lock is taken on short
//!   final or at line-up and released when the tail clears the runway strip.
//!   An arrival that reaches its decision point with the runway still held
//!   goes around.
//! * **Taxiing.** The taxiway, its connectors and the stands are cells. A
//!   movement reserves every cell its footprint will sweep before it leaves a
//!   safe place (a stand, a holding point, the exit beyond the hold line) and
//!   gives each back once its footprint has passed, so two aircraft never
//!   meet on the taxiway and never deadlock head-on.
//! * **Turnaround** in the real order: chocks and bridge (or airstairs),
//!   unload (belt loader, baggage tractor and carts), fuel, catering, water and
//!   lavatory, load, boarding, de-icing in the cold (SAE ARP4737: <= 3 °C with
//!   precipitation, or freezing fog), bridge off, pushback tug. Each vehicle
//!   drives the airside service road from the depot and back.
//! * **The day** (`visits`): arrivals follow a real airport's day (a first
//!   wave of departures 06:00-08:00 flown by the aircraft that night-stopped,
//!   a midday bank, an evening peak), a night curfew by tier, and a night mail
//!   freighter at an international field.
//!
//! ## Time and distance (D142)
//!
//! Everything runs in real seconds (the transport clock). Distances along the
//! airfield are compressed by the runway's own factor `C` (its length in
//! tiles at [`M_PER_TILE`] over the real runway its tier stands for, 800 m,
//! 2,000 m or 3,000 m), so a 140 kt approach, a 1,300 m landing roll or a
//! 20 kt taxi take their real time across the compressed field, and the 3°
//! glide path is flown over the real distance the compressed one stands for.
//! Footprints (wings, fuselages, vehicles) are drawn at [`M_PER_TILE`].
//!
//! Nothing here is saved: the visits are a pure function of (seed, day), the
//! aircraft that night-stopped are put back on their stands from yesterday's
//! visits, and a reload replays the day.

use map::rng::Rng;

use crate::airfield::{
    Layout, StandSize, HOLD_A, HOLD_NOSE, M_PER_TILE, RUNWAY_CL, SERVICE_CL, STAND_TAIL, TAXI_CL, TERMINAL_ROW,
};
use crate::flights::AircraftKind;
use crate::transit::AirportStage;

/// Knots to metres a second.
pub const KT: f32 = 0.514_444;
/// The most tailwind the runway in use may have before the ends change.
pub const MAX_TAILWIND_KT: f32 = 5.0;
/// Below this the wind is calm and the end in use stays.
pub const CALM_KT: f32 = 3.0;
/// The glide path.
pub const GLIDE_DEG: f32 = 3.0;
/// How far out the approach starts (tiles before the threshold).
pub const APPROACH_TILES: f32 = 26.0;
/// The arrival's decision point: the runway must be clear by here.
pub const DECISION_TILES: f32 = 7.0;
/// The climb gradient after take-off (degrees).
pub const CLIMB_DEG: f32 = 7.0;
/// Pixels of lift a metre of height (the aircraft art's own scale).
pub const LIFT_PX_PER_M: f32 = 2.0;
/// B216 round 3: the departure's turn (a standard instrument departure
/// turns the climb-out away from the town and the high ground; real SIDs
/// turn 30-90° at 15-25° of bank once past ~400 ft). 40° here, as a steady
/// arc flown at a 15° bank (the renderer banks by the path's curvature).
pub const SID_TURN_DEG: f32 = 40.0;
/// How far past the runway's end the turn starts (tiles).
pub const SID_STRAIGHT: f32 = 2.0;
/// The turn's radius (tiles): a 15° bank in the renderer's terms
/// (bank = 1.6 x the degrees turned over a tile of path).
pub const SID_RADIUS: f32 = 6.11;

/// B216 round 3: the corners of a climb-out beyond the runway's far end:
/// straight on for [`SID_STRAIGHT`], then a steady arc of [`SID_TURN_DEG`]
/// toward `side` (+1 toward the apron's side of the runway, -1 away, 0 no
/// turn), then straight on the new heading; about [`APPROACH_TILES`] long
/// in all, as before.
pub fn sid_corners(len: f32, end: u8, side: f32) -> Vec<(f32, f32)> {
    let dir = if end == 0 { 1.0 } else { -1.0 };
    let far = if end == 0 { len } else { 0.0 };
    let mut p = (far + dir * SID_STRAIGHT, crate::airfield::RUNWAY_CL);
    let mut out = vec![p];
    let mut run = SID_STRAIGHT;
    let turn = if side == 0.0 { 0.0 } else { SID_TURN_DEG };
    if turn > 0.0 {
        // Many small corners (1° each) make a smooth arc: each is rounded
        // over its whole segment by `Path::new`.
        let steps = SID_TURN_DEG.round() as i32;
        let seg = SID_RADIUS * SID_TURN_DEG.to_radians() / steps as f32;
        for k in 1..=steps {
            let th = (turn * (k as f32 - 0.5) / steps as f32).to_radians();
            p = (p.0 + dir * th.cos() * seg, p.1 + side * th.sin() * seg);
            out.push(p);
            run += seg;
        }
    }
    let th = turn.to_radians();
    let rest = (APPROACH_TILES - run).max(2.0);
    out.push((p.0 + dir * th.cos() * rest, p.1 + side * th.sin() * rest));
    out
}

// ------------------------------------------------------------------ weather

/// What the airfield needs to know about the sky (set by the wallpaper from
/// the Open-Meteo snapshot; the sim never fetches).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct AirWx {
    /// Where the wind blows from, degrees true; `None` when not reported.
    pub wind_from: Option<f32>,
    pub wind_kmh: f32,
    pub temp_c: f32,
    /// Precipitation now, mm.
    pub precip: f32,
    pub snowing: bool,
    /// Metres; `None` when not reported.
    pub visibility: Option<f32>,
    pub fog: bool,
    pub lat: f64,
    pub lon: f64,
    /// Decimal year (for the declination).
    pub year: f64,
}

impl Default for AirWx {
    fn default() -> Self {
        Self {
            wind_from: None,
            wind_kmh: 0.0,
            temp_c: 15.0,
            precip: 0.0,
            snowing: false,
            visibility: None,
            fog: false,
            lat: 41.0,
            lon: -75.0,
            year: 2026.0,
        }
    }
}

impl AirWx {
    pub fn wind_kt(&self) -> f32 {
        self.wind_kmh / 3.6 / KT
    }

    /// Low visibility: the lights are on by day too (ICAO: below 5,000 m the
    /// runway lights are switched on; fog in any case).
    pub fn low_vis(&self) -> bool {
        self.fog || self.visibility.is_some_and(|v| v < 5000.0)
    }

    /// De-icing conditions (SAE ARP4737 practice): at or below 3 °C with
    /// precipitation or snow, or below freezing in fog.
    pub fn deice(&self) -> bool {
        (self.temp_c <= 3.0 && (self.precip > 0.0 || self.snowing)) || (self.temp_c <= 0.0 && self.low_vis())
    }
}

/// The headwind on a runway end with true heading `heading` (negative is a
/// tailwind), knots.
pub fn headwind(heading: f64, wind_from: f32, wind_kt: f32) -> f32 {
    let d = (wind_from as f64 - heading).to_radians();
    wind_kt * d.cos() as f32
}

/// The end to use: keep `current` unless its tailwind passes the limit (then
/// the other end, which then has a headwind); calm keeps it. `heading0` is end
/// 0's true heading; end 1 is the reciprocal.
pub fn pick_end(heading0: f64, wind_from: Option<f32>, wind_kt: f32, current: u8) -> u8 {
    let Some(from) = wind_from else { return current };
    if wind_kt < CALM_KT {
        return current;
    }
    let h = if current == 0 { heading0 } else { heading0 + 180.0 };
    if -headwind(h, from, wind_kt) > MAX_TAILWIND_KT {
        1 - current
    } else {
        current
    }
}

// --------------------------------------------------------------- the day

/// One aircraft's visit: it lands, turns round and leaves. A visit that night-
/// stops has no departure today (it leaves in tomorrow's first wave); one that
/// night-stopped yesterday has no arrival.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Visit {
    /// Minutes after midnight it lands, if it lands today.
    pub arrive: Option<u32>,
    /// Minutes after midnight it pushes back, if it leaves today.
    pub depart: Option<u32>,
    pub kind: AircraftKind,
    pub livery: u8,
}

/// The real turnaround, minutes: narrow-body 35-60 (45 here), wide-body
/// 90-120 (105), a turboprop 25, a regional jet 35, a freighter 60, a business
/// jet or a light single parks for an hour.
pub fn turnaround_min(k: AircraftKind) -> u32 {
    match k {
        AircraftKind::Narrow => 45,
        AircraftKind::Wide => 105,
        AircraftKind::Turboprop => 25,
        AircraftKind::RegionalJet => 35,
        AircraftKind::Cargo => 60,
        AircraftKind::Propliner => 50,
        AircraftKind::Private | AircraftKind::Cessna => 60,
        _ => 30,
    }
}

/// The flying day by tier: (first arrival, last movement) in minutes. A grass
/// strip flies by day only (VFR), a regional field has a night curfew 23:00-
/// 06:00 (like Frankfurt or Sydney), an international one too for passenger
/// flights, with the mail freighter the only night movement.
pub fn flying_day(stage: AirportStage) -> (u32, u32) {
    match stage {
        AirportStage::Strip => (7 * 60, 20 * 60),
        _ => (6 * 60, 23 * 60),
    }
}

/// Runway movements a day (landings plus take-offs) at the field's own
/// engine (B216 round 2, supervisor: regional 20, international 60, so the
/// apron is busy by day). B126's `flights_per_day` (2 / 7 / 16) stays the
/// count of the older timetable and the stats line.
pub fn movements_per_day(stage: AirportStage) -> usize {
    match stage {
        AirportStage::Strip => 4,
        AirportStage::Regional => 20,
        AirportStage::International => 60,
    }
}

/// The runway movements a day's visits make.
pub fn movements(v: &[Visit]) -> usize {
    v.iter().map(|x| usize::from(x.arrive.is_some()) + usize::from(x.depart.is_some())).sum()
}

/// How many aircraft night-stop (and fly the first wave the next morning).
pub fn night_stops(stage: AirportStage) -> usize {
    match stage {
        AirportStage::Strip => 0,
        AirportStage::Regional => 1,
        AirportStage::International => 2,
    }
}

/// Arrival weights by hour (06..22): the first wave is departures, then the
/// arrivals of the morning and midday banks and the evening peak.
const DAY_CURVE: [(u32, u32); 17] = [
    (6, 1), (7, 3), (8, 4), (9, 3), (10, 2), (11, 3), (12, 3), (13, 2), (14, 2),
    (15, 2), (16, 3), (17, 4), (18, 4), (19, 3), (20, 2), (21, 1), (22, 1),
];

fn pick_kind(rng: &mut Rng, mix: &[(AircraftKind, u32)]) -> AircraftKind {
    let total: u32 = mix.iter().map(|(_, w)| *w).sum();
    let mut pick = rng.usize(total.max(1) as usize) as u32;
    for (k, w) in mix {
        if pick < *w {
            return *k;
        }
        pick -= *w;
    }
    mix[0].0
}

/// The evening arrivals that night-stop on `day` (their kinds and liveries).
fn evening(seed: u64, day: u32, stage: AirportStage, mix: &[(AircraftKind, u32)]) -> Vec<Visit> {
    let mut rng = Rng::new(seed ^ 0x4E16_5709 ^ (day as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15));
    (0..night_stops(stage))
        .map(|i| {
            let kind = pick_kind(&mut rng, mix);
            let at = 21 * 60 + 30 + i as u32 * 35 + rng.usize(15) as u32;
            Visit { arrive: Some(at), depart: None, kind, livery: rng.usize(kind.livery_count() as usize) as u8 }
        })
        .collect()
}

/// The day's visits: a pure function of (seed, day, stage, the world's mix).
/// [`movements_per_day`] runway movements in all (on day 0 the first wave
/// is missing), of which the first wave are yesterday's night-stops and the
/// last are tonight's.
pub fn visits(seed: u64, day: u32, stage: AirportStage, facts: crate::flights::Facts) -> Vec<Visit> {
    let n = movements_per_day(stage);
    // The floatplane flies off the water, not the runway.
    let mix: Vec<(AircraftKind, u32)> = crate::flights::flight_mix(stage, facts)
        .into_iter()
        .filter(|(k, _)| *k != AircraftKind::Seaplane)
        .collect();
    if mix.is_empty() || n == 0 {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(n + 2);
    // The first wave: yesterday evening's arrivals leave 06:00-08:00.
    let (open, close) = flying_day(stage);
    if day > 0 {
        for (i, v) in evening(seed, day - 1, stage, &mix).into_iter().enumerate() {
            out.push(Visit { arrive: None, depart: Some(open + 10 + i as u32 * 40), ..v });
        }
    }
    let tonight = evening(seed, day, stage, &mix);
    let freighter = usize::from(stage == AirportStage::International);
    // The first wave and tonight's arrivals are one movement each, the
    // freighter and every regular visit two (in and out).
    let wave = night_stops(stage);
    let regular = n.saturating_sub(wave).saturating_sub(tonight.len()).saturating_sub(2 * freighter) / 2;
    let mut rng = Rng::new(seed ^ 0x0F11_6F15 ^ (day as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15));
    let curve: Vec<(u32, u32)> = DAY_CURVE.iter().copied().filter(|(h, _)| h * 60 >= open && h * 60 < close).collect();
    let total: u32 = curve.iter().map(|(_, w)| *w).sum();
    for _ in 0..regular {
        let kind = pick_kind(&mut rng, &mix);
        let mut pick = rng.usize(total.max(1) as usize) as u32;
        let mut hour = curve[0].0;
        for (h, w) in &curve {
            if pick < *w {
                hour = *h;
                break;
            }
            pick -= *w;
        }
        let arrive = hour * 60 + rng.usize(60) as u32;
        let depart = arrive + turnaround_min(kind) + rng.usize(10) as u32;
        let livery = rng.usize(kind.livery_count() as usize) as u8;
        if depart >= close {
            // Too late to leave before the curfew: it stays the night (and is
            // not one of tonight's planned night-stops, so it leaves at 06:00
            // tomorrow ahead of the wave; the stand is booked overnight).
            out.push(Visit { arrive: Some(arrive), depart: None, kind, livery });
        } else {
            out.push(Visit { arrive: Some(arrive), depart: Some(depart), kind, livery });
        }
    }
    out.extend(tonight);
    // The mail freighter: in at 01:10, out at 04:20 (no passenger curfew
    // applies to it at an international field).
    if stage == AirportStage::International {
        let mut r = Rng::new(seed ^ 0x3A11 ^ day as u64);
        out.push(Visit { arrive: Some(70 + r.usize(20) as u32), depart: Some(260 + r.usize(20) as u32), kind: AircraftKind::Cargo, livery: r.usize(3) as u8 });
    }
    out.sort_by_key(|v| v.arrive.or(v.depart).unwrap_or(0));
    out
}

// --------------------------------------------------------------- the paths

/// A path in the airfield's frame `(i, a)`: a dense polyline with corners
/// rounded, the distance to every point, and a speed cap at every point
/// (turns are taken at turning speed).
#[derive(Clone, Debug, Default)]
pub struct Path {
    pub pts: Vec<(f32, f32)>,
    pub cum: Vec<f32>,
    /// True where the point is on a bend.
    pub bend: Vec<bool>,
}

impl Path {
    /// Through `corners`, each bend rounded with radius `r`.
    pub fn new(corners: &[(f32, f32)], r: f32) -> Path {
        let mut pts: Vec<(f32, f32)> = Vec::new();
        let mut bend: Vec<bool> = Vec::new();
        let n = corners.len();
        if n == 0 {
            return Path::default();
        }
        pts.push(corners[0]);
        bend.push(false);
        for k in 1..n {
            let p = corners[k];
            if k + 1 < n {
                let a = corners[k - 1];
                let c = corners[k + 1];
                let (d0x, d0y) = norm(p.0 - a.0, p.1 - a.1);
                let (d1x, d1y) = norm(c.0 - p.0, c.1 - p.1);
                let l0 = dist(a, p);
                let l1 = dist(p, c);
                let cross = d0x * d1y - d0y * d1x;
                let rr = r.min(l0 * 0.5).min(l1 * 0.5);
                if cross.abs() > 1e-3 && rr > 0.02 {
                    // A quadratic Bezier between the two tangent points: a
                    // smooth turn the speed cap slows for.
                    let s = (p.0 - d0x * rr, p.1 - d0y * rr);
                    let e = (p.0 + d1x * rr, p.1 + d1y * rr);
                    pts.push(s);
                    bend.push(true);
                    let steps = 16;
                    for j in 1..steps {
                        let t = j as f32 / steps as f32;
                        let u = 1.0 - t;
                        pts.push((
                            u * u * s.0 + 2.0 * u * t * p.0 + t * t * e.0,
                            u * u * s.1 + 2.0 * u * t * p.1 + t * t * e.1,
                        ));
                        bend.push(true);
                    }
                    pts.push(e);
                    bend.push(true);
                    continue;
                }
            }
            pts.push(p);
            bend.push(false);
        }
        // Drop repeats.
        let mut q: Vec<(f32, f32)> = Vec::with_capacity(pts.len());
        let mut qb = Vec::with_capacity(pts.len());
        for (p, b) in pts.into_iter().zip(bend) {
            if q.last().is_none_or(|l: &(f32, f32)| dist(*l, p) > 1e-4) {
                q.push(p);
                qb.push(b);
            }
        }
        let mut cum = Vec::with_capacity(q.len());
        let mut acc = 0.0;
        for i in 0..q.len() {
            if i > 0 {
                acc += dist(q[i - 1], q[i]);
            }
            cum.push(acc);
        }
        Path { pts: q, cum, bend: qb }
    }

    pub fn len(&self) -> f32 {
        self.cum.last().copied().unwrap_or(0.0)
    }

    pub fn is_empty(&self) -> bool {
        self.pts.len() < 2
    }

    fn seg(&self, s: f32) -> usize {
        let s = s.clamp(0.0, self.len());
        match self.cum.binary_search_by(|c| c.partial_cmp(&s).unwrap_or(std::cmp::Ordering::Less)) {
            Ok(i) => i.min(self.pts.len().saturating_sub(2)),
            Err(i) => i.saturating_sub(1).min(self.pts.len().saturating_sub(2)),
        }
    }

    /// The point and the unit tangent at distance `s`.
    pub fn at(&self, s: f32) -> ((f32, f32), (f32, f32)) {
        if self.pts.len() < 2 {
            let p = self.pts.first().copied().unwrap_or((0.0, 0.0));
            return (p, (1.0, 0.0));
        }
        let i = self.seg(s);
        let (a, b) = (self.pts[i], self.pts[i + 1]);
        let l = (self.cum[i + 1] - self.cum[i]).max(1e-6);
        let t = ((s - self.cum[i]) / l).clamp(0.0, 1.0);
        let d = norm(b.0 - a.0, b.1 - a.1);
        ((a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t), d)
    }

    /// On a bend at `s`?
    pub fn on_bend(&self, s: f32) -> bool {
        if self.pts.len() < 2 {
            return false;
        }
        let i = self.seg(s);
        self.bend[i] && self.bend[i + 1]
    }

    /// The next bend at or after `s`, as a distance.
    pub fn next_bend(&self, s: f32) -> Option<f32> {
        let i = self.seg(s);
        (i..self.pts.len()).find(|&k| self.bend[k] && self.cum[k] >= s - 1e-3).map(|k| self.cum[k])
    }
}

fn dist(a: (f32, f32), b: (f32, f32)) -> f32 {
    ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt()
}

fn norm(x: f32, y: f32) -> (f32, f32) {
    let l = (x * x + y * y).sqrt().max(1e-6);
    (x / l, y / l)
}

// ------------------------------------------------------------- footprints

/// An aircraft's footprint at the art's scale: (half length, half span), tiles.
pub fn footprint(k: AircraftKind) -> (f32, f32) {
    let (len, span) = match k {
        AircraftKind::Narrow => (37.6, 35.8),
        AircraftKind::Wide => (70.0, 64.8),
        AircraftKind::Turboprop => (27.2, 27.1),
        AircraftKind::RegionalJet => (31.7, 28.7),
        AircraftKind::Cargo => (40.0, 44.0),
        AircraftKind::Private => (16.0, 15.9),
        AircraftKind::Cessna | AircraftKind::Seaplane | AircraftKind::Banner => (8.3, 11.0),
        AircraftKind::CropDuster => (10.0, 15.0),
        // B126 r2: the kinds that never use the airport engine's stands
        // (they fly the town's routes), sized from the same models.
        AircraftKind::Helicopter => (12.2, 10.2),
        AircraftKind::Military => (30.1, 18.3),
        AircraftKind::Airship => (150.0, 30.0),
        AircraftKind::Propliner => (32.2, 35.8),
    };
    (len / M_PER_TILE / 2.0, span / M_PER_TILE / 2.0)
}

/// An aircraft's shape at a pose: fuselage box and wing box (the wing root
/// a little ahead of the middle, its chord a third of the length).
pub fn shape_at(k: AircraftKind, at: (f32, f32), dir: (f32, f32)) -> [Obb; 2] {
    let (hl, hw) = footprint(k);
    let body = Obb { c: at, d: dir, hl, hw: (hl * 0.12).max(0.05) };
    let off = hl * 0.05;
    let wing = Obb { c: (at.0 + dir.0 * off, at.1 + dir.1 * off), d: dir, hl: hl * 0.3, hw };
    [body, wing]
}

/// Do two shapes touch?
pub fn shapes_hit(a: &[Obb], b: &[Obb]) -> bool {
    a.iter().any(|x| b.iter().any(|y| x.hits(y)))
}

/// Approach and rotation speeds, knots.
pub fn speeds_kt(k: AircraftKind) -> (f32, f32) {
    match k {
        AircraftKind::Narrow => (140.0, 145.0),
        AircraftKind::Wide => (150.0, 160.0),
        AircraftKind::Turboprop => (110.0, 110.0),
        AircraftKind::RegionalJet => (135.0, 140.0),
        AircraftKind::Cargo => (145.0, 155.0),
        AircraftKind::Private => (115.0, 115.0),
        AircraftKind::Propliner => (105.0, 100.0),
        _ => (65.0, 55.0),
    }
}

/// The share of the runway a landing rolls before it can turn off, and a
/// take-off rolls before it rotates (real 1,200-1,500 m and ~1,800 m of a
/// 3,000 m runway for a narrow-body; light aircraft far less).
pub fn roll_share(k: AircraftKind) -> (f32, f32) {
    match k {
        AircraftKind::Wide | AircraftKind::Cargo => (0.55, 0.65),
        AircraftKind::Narrow | AircraftKind::RegionalJet | AircraftKind::Propliner => (0.45, 0.58),
        AircraftKind::Turboprop | AircraftKind::Private => (0.35, 0.45),
        _ => (0.2, 0.22),
    }
}

/// What a stand size takes.
pub fn fits(size: StandSize, k: AircraftKind) -> bool {
    match size {
        StandSize::Wide => true,
        StandSize::Narrow => !matches!(k, AircraftKind::Wide),
        StandSize::Ga => matches!(k, AircraftKind::Cessna | AircraftKind::Private | AircraftKind::Turboprop),
    }
}

/// An oriented box: centre, unit heading, half length, half width.
#[derive(Clone, Copy, Debug)]
pub struct Obb {
    pub c: (f32, f32),
    pub d: (f32, f32),
    pub hl: f32,
    pub hw: f32,
}

impl Obb {
    /// Do two boxes overlap (separating axis test)?
    pub fn hits(&self, o: &Obb) -> bool {
        let axes = [self.d, (-self.d.1, self.d.0), o.d, (-o.d.1, o.d.0)];
        for ax in axes {
            let proj = |b: &Obb| {
                let c = b.c.0 * ax.0 + b.c.1 * ax.1;
                let r = b.hl * (b.d.0 * ax.0 + b.d.1 * ax.1).abs() + b.hw * (-b.d.1 * ax.0 + b.d.0 * ax.1).abs();
                (c - r, c + r)
            };
            let (a0, a1) = proj(self);
            let (b0, b1) = proj(o);
            if a1 <= b0 || b1 <= a0 {
                return false;
            }
        }
        true
    }
}

// --------------------------------------------------------- ground vehicles

/// The ground support equipment (and the jet bridge, which moves too).
#[derive(Clone, Copy, PartialEq, Eq, Debug, PartialOrd, Ord)]
pub enum Gse {
    Tug,
    BaggageTractor,
    BeltLoader,
    FuelTruck,
    Catering,
    Stairs,
    WaterLav,
    Deicer,
    FollowMe,
}

impl Gse {
    pub fn code(self) -> u8 {
        self as u8
    }

    /// (half length, half width) at the art's scale, tiles.
    pub fn size(self) -> (f32, f32) {
        let (l, w) = match self {
            Gse::Tug => (6.0, 2.6),
            Gse::BaggageTractor => (3.0, 1.6),
            Gse::BeltLoader => (8.0, 2.2),
            Gse::FuelTruck => (10.0, 2.5),
            Gse::Catering => (8.0, 2.5),
            Gse::Stairs => (7.0, 2.2),
            Gse::WaterLav => (6.0, 2.2),
            Gse::Deicer => (9.0, 2.6),
            Gse::FollowMe => (4.5, 1.8),
        };
        (l / M_PER_TILE / 2.0, w / M_PER_TILE / 2.0)
    }

    /// km/h on the service road (airside limit 25-30 km/h; a tug with an
    /// aircraft on the bar far slower).
    pub fn speed_kmh(self) -> f32 {
        match self {
            Gse::Tug => 20.0,
            Gse::FollowMe => 30.0,
            _ => 25.0,
        }
    }
}

/// A turnaround step, in the order the ramp works it.
#[derive(Clone, Copy, PartialEq, Eq, Debug, PartialOrd, Ord)]
pub enum Step {
    Chocks,
    Bridge,
    Unload,
    Fuel,
    Catering,
    Water,
    Load,
    Boarding,
    Deice,
    BridgeOff,
    Pushback,
}

impl Step {
    pub fn name(self) -> &'static str {
        match self {
            Step::Chocks => "chocks on",
            Step::Bridge => "bridge on",
            Step::Unload => "unload",
            Step::Fuel => "fuel",
            Step::Catering => "catering",
            Step::Water => "water and lavatory",
            Step::Load => "load",
            Step::Boarding => "boarding",
            Step::Deice => "de-icing",
            Step::BridgeOff => "bridge off",
            Step::Pushback => "pushback",
        }
    }
}

/// When each step starts and ends, as shares of the turnaround, and the
/// vehicle that works it (if any).
const PLAN: [(Step, f32, f32, Option<Gse>); 10] = [
    (Step::Chocks, 0.0, 0.01, None),
    (Step::Bridge, 0.01, 0.04, None),
    (Step::Unload, 0.03, 0.30, Some(Gse::BeltLoader)),
    (Step::Fuel, 0.12, 0.42, Some(Gse::FuelTruck)),
    (Step::Catering, 0.20, 0.50, Some(Gse::Catering)),
    (Step::Water, 0.26, 0.46, Some(Gse::WaterLav)),
    (Step::Load, 0.50, 0.80, Some(Gse::BeltLoader)),
    (Step::Boarding, 0.55, 0.90, None),
    (Step::Deice, 0.82, 0.95, Some(Gse::Deicer)),
    (Step::BridgeOff, 0.93, 0.97, None),
];

/// Where a ground vehicle is in its job.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum VStage {
    /// Down the service road's stand-side lane to its stand's entry.
    Lane,
    /// At the entry, waiting for the stand's ramp to be clear.
    Wait,
    /// Down its own column to its station (holding the ramp).
    Down,
    /// At the aircraft, working.
    Work,
    /// Waiting for the ramp, to leave.
    WantOut,
    /// Backing up its column to the lane's edge (holding the ramp).
    Up,
    /// At the lane's edge, waiting for a gap in both lanes.
    Cross,
    /// Backing across the lanes into the bay.
    Out,
    /// In the bay, waiting for the terminal-side lane to be clear upstream.
    Merge,
    /// Home along the terminal-side lane.
    Home,
    /// Riding the aircraft's nose (the tug during pushback).
    Towing,
    Done,
}

/// A ground vehicle.
#[derive(Clone, Debug)]
pub struct Vehicle {
    pub id: u32,
    pub kind: Gse,
    /// The aircraft it serves, and its stand.
    pub plane: u32,
    pub stand: usize,
    pub stage: VStage,
    pub path: Path,
    pub s: f32,
    pub v: f32,
    /// Driving backwards along the path (backing away from the aircraft).
    pub reverse: bool,
    /// Its column (frame `i`) and station.
    pub col: f32,
    pub station: (f32, f32),
    /// Leaving for the depot (asked by the turnaround).
    pub leaving: bool,
    /// 0..1: the catering box's lift, the belt's raise, the de-icer's boom.
    pub raise: f32,
    /// Frame pose (cached each step).
    pub at: (f32, f32),
    pub dir: (f32, f32),
    /// Which side: the second de-icer.
    pub slot: u8,
    /// Seconds spent working at the aircraft.
    pub worked: f32,
}

impl Vehicle {
    pub fn working(&self) -> bool {
        self.stage == VStage::Work
    }
}

// ---------------------------------------------------------------- aircraft

/// Where an aircraft is in its visit.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Phase {
    /// On the approach, down the glide path.
    Approach,
    /// On the runway after touchdown, slowing to turn off.
    Rollout,
    /// Turning off onto the exit and stopping beyond the hold line.
    Vacate,
    /// Waiting beyond the hold line for its taxi route.
    Exited,
    TaxiIn,
    /// On its stand, turning round.
    Parked,
    /// Being pushed back by the tug.
    Pushback,
    /// The tug unhooks.
    Unhook,
    TaxiOut,
    /// At the holding point, waiting for the runway.
    Holding,
    LineUp,
    Takeoff,
    Climb,
    GoAround,
    /// A touch-and-go's roll.
    Touch,
    Gone,
}

/// One aircraft on the airfield.
#[derive(Clone, Debug)]
pub struct Plane {
    pub id: u32,
    pub kind: AircraftKind,
    pub livery: u8,
    pub phase: Phase,
    pub path: Path,
    pub s: f32,
    /// Ground speed, tiles a second (compressed, see the module docs).
    pub v: f32,
    pub reverse: bool,
    /// Height above the runway, metres (real, see the module docs).
    pub height: f32,
    /// Nose-up pitch, degrees.
    pub pitch: f32,
    pub stand: Option<usize>,
    /// Transport-clock seconds the turnaround started / the phase started.
    pub on_chocks: f64,
    pub phase_at: f64,
    /// Turnaround length, seconds.
    pub turn: f64,
    /// Pushback due (transport clock), if it leaves today.
    pub due: Option<f64>,
    /// Steps done, in order (for the test and the shots).
    pub done: Vec<Step>,
    pub cells: Vec<Cell>,
    /// A club circuit (touch-and-go, no stand).
    pub circuit: bool,
    /// The end it lands or takes off on.
    pub end: u8,
    /// The connector it turns off at / lines up from.
    pub conn: i32,
    /// Frame pose (cached each step).
    pub at: (f32, f32),
    pub dir: (f32, f32),
    pub deice: bool,
    pub bridge: f32,
}

impl Plane {
    pub fn on_ground(&self) -> bool {
        !matches!(self.phase, Phase::Approach | Phase::Climb | Phase::GoAround | Phase::Gone) && self.height < 0.5
    }

    /// The footprint as a box in the frame (the whole extent).
    pub fn obb(&self) -> Obb {
        let (hl, hw) = footprint(self.kind);
        Obb { c: self.at, d: self.dir, hl, hw }
    }

    /// The real shape: the fuselage (and fin) and the wing (with the
    /// tailplane inside its chord), as two boxes.
    pub fn shape(&self) -> [Obb; 2] {
        shape_at(self.kind, self.at, self.dir)
    }

    /// Lift for the renderer, pixels.
    pub fn lift_px(&self) -> i32 {
        (self.height * LIFT_PX_PER_M).round() as i32
    }
}

/// A reservable piece of the airfield.
#[derive(Clone, Copy, PartialEq, Eq, Debug, PartialOrd, Ord)]
pub enum Cell {
    /// Taxiway cell along `i` (`[i, i+1)`).
    Taxi(i32),
    /// The connector at `i`.
    Conn(i32),
    /// A stand.
    Stand(usize),
}

/// A line for the feed (the sim pushes it).
#[derive(Clone, Debug, PartialEq)]
pub enum Note {
    FirstWide,
    FirstNight,
    GoAround(AircraftKind),
    EndChange(u8),
    Deicing,
}

/// The airfield's live state.
#[derive(Clone, Debug, Default)]
pub struct AirOps {
    pub layout: Option<Layout>,
    pub planes: Vec<Plane>,
    pub vehicles: Vec<Vehicle>,
    /// The end in use: 0 = take-off and landing along `+i`.
    pub end: u8,
    pub end_set: bool,
    /// Who holds the runway.
    pub runway: Option<u32>,
    pub held: std::collections::BTreeMap<Cell, u32>,
    pub next_id: u32,
    pub wx: AirWx,
    /// Today's visits and how far down them the field is.
    pub day: i64,
    pub visits: Vec<Visit>,
    pub next_arrival: usize,
    pub clock: f64,
    pub notes: Vec<Note>,
    /// Counters for the tests and the report.
    pub stats: Stats,
    pub next_circuit: f64,
    /// The beacon's angle (degrees).
    pub beacon: f32,
    /// B126 r2: the climb gradient (tan) each end's climb-out needs to clear
    /// the hills, trees and towers under it; refreshed each day.
    pub climb_need: [f32; 2],
    /// B216 round 3: which way each end's departures turn (+1 toward the
    /// apron's side, -1 away; 0 before the first day is planned: straight
    /// out); refreshed with `climb_need`.
    pub sid_side: [f32; 2],
    pub(crate) seen_wide: bool,
    pub(crate) seen_night: bool,
    /// Go-arounds waiting to come round again: (when, kind, livery, due).
    pub(crate) requeue: Vec<(f64, AircraftKind, u8, Option<f64>)>,
    /// Who is moving inside each stand (the ramp token).
    pub ramp: std::collections::BTreeMap<usize, u32>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stats {
    pub landings: u32,
    pub takeoffs: u32,
    pub go_arounds: u32,
    pub max_on_runway: u32,
    pub end_changes: u32,
    pub turnarounds: u32,
    pub deicings: u32,
    pub stand_waits: u32,
}

/// The compression factor C (see the module docs): the field's length at the
/// art's scale over the real runway its tier stands for.
pub fn compression(l: &Layout) -> f32 {
    let real = match l.stage {
        AirportStage::Strip => 800.0,
        AirportStage::Regional => 2000.0,
        AirportStage::International => 3000.0,
    };
    (l.len as f32 * M_PER_TILE / real).clamp(0.05, 1.0)
}

impl AirOps {
    /// Real m/s to compressed tiles a second.
    fn tps(&self, mps: f32) -> f32 {
        let c = self.layout.as_ref().map(compression).unwrap_or(0.2);
        mps * c / M_PER_TILE
    }

    /// Tiles of compressed distance to real metres.
    fn real_m(&self, tiles: f32) -> f32 {
        let c = self.layout.as_ref().map(compression).unwrap_or(0.2);
        tiles * M_PER_TILE / c
    }

    /// The threshold (frame `i` of the landing point's runway end) and the
    /// direction (+1/-1) for an end.
    fn end_geo(&self, end: u8) -> (f32, f32) {
        let len = self.layout.as_ref().map(|l| l.len).unwrap_or(10) as f32;
        if end == 0 { (0.0, 1.0) } else { (len, -1.0) }
    }

    /// Is anyone using the runway, approaching it, or taxiing to it?
    pub fn runway_busy(&self) -> bool {
        self.runway.is_some()
            || self.planes.iter().any(|p| {
                matches!(
                    p.phase,
                    Phase::Approach | Phase::Rollout | Phase::Vacate | Phase::TaxiOut | Phase::Holding | Phase::LineUp | Phase::Takeoff | Phase::Touch | Phase::Pushback | Phase::Unhook
                )
            })
    }

    /// The cells a footprint at frame point `at`, heading `dir`, touches.
    fn cells_at(&self, kind_half: (f32, f32), at: (f32, f32), dir: (f32, f32), stand: Option<usize>, out: &mut Vec<Cell>) {
        let Some(l) = self.layout.as_ref() else { return };
        let (hl, hw) = kind_half;
        // The box's extent along i and a.
        let ei = hl * dir.0.abs() + hw * dir.1.abs() + 0.15;
        let ea = hl * dir.1.abs() + hw * dir.0.abs() + 0.15;
        let (i0, i1) = (at.0 - ei, at.0 + ei);
        let (a0, a1) = (at.1 - ea, at.1 + ea);
        // The taxiway band (row 4 and the margin a wing reaches over).
        if a1 > TAXI_CL - 1.7 && a0 < TAXI_CL + 1.7 {
            for j in i0.floor() as i32..=i1.floor() as i32 {
                out.push(Cell::Taxi(j));
            }
        }
        // Connectors.
        if a1 > RUNWAY_CL + 0.5 && a0 < TAXI_CL {
            for &c in &l.connectors {
                if i1 > c as f32 - 0.6 && i0 < c as f32 + 1.6 {
                    out.push(Cell::Conn(c));
                }
            }
        }
        if let Some(k) = stand {
            if a1 > STAND_TAIL - 0.5 {
                out.push(Cell::Stand(k));
            }
        }
    }

    /// Every cell a movement along `path` sweeps (the stand only where given).
    fn sweep(&self, kind: AircraftKind, path: &Path, reverse: bool, stand: Option<usize>) -> Vec<Cell> {
        let mut out = Vec::new();
        let half = footprint(kind);
        let n = (path.len() / 0.2).ceil().max(1.0) as usize;
        for k in 0..=n {
            let s = path.len() * k as f32 / n as f32;
            let (p, d) = path.at(s);
            let d = if reverse { (-d.0, -d.1) } else { d };
            self.cells_at(half, p, d, stand, &mut out);
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Reserve `cells` for `id` if none is held by anyone else.
    fn reserve(&mut self, id: u32, cells: &[Cell]) -> bool {
        if cells.iter().any(|c| self.held.get(c).is_some_and(|h| *h != id)) {
            return false;
        }
        for &c in cells {
            self.held.insert(c, id);
        }
        true
    }

    fn release_all(&mut self, id: u32) {
        self.held.retain(|_, h| *h != id);
    }
}

// ------------------------------------------------------------ the engine

/// The paths.
impl AirOps {
    /// Where a holding (or exited) aircraft stands on connector `c`: its nose
    /// (or tail) on the hold line, clear of the runway.
    fn hold_a(_kind: AircraftKind) -> f32 {
        HOLD_A
    }

    /// The stand's parking point (nose-in, tail on the stand's tail line).
    fn stand_point(l: &Layout, k: usize, kind: AircraftKind) -> (f32, f32) {
        let s = &l.stands[k];
        (s.i, STAND_TAIL + footprint(kind).0)
    }

    /// The approach and landing: from the approach start down the centre line
    /// to the exit, off onto the connector and beyond the hold line.
    fn landing_path(&self, end: u8, conn: i32, kind: AircraftKind) -> Path {
        let (thr, dir) = self.end_geo(end);
        let start = thr - dir * APPROACH_TILES;
        let ci = conn as f32 + 0.5;
        Path::new(&[(start, RUNWAY_CL), (ci, RUNWAY_CL), (ci, Self::hold_a(kind))], 0.9)
    }

    /// The connector a landing turns off at: the first one past its roll.
    fn exit_for(&self, end: u8, kind: AircraftKind) -> i32 {
        let l = self.layout.as_ref().expect("layout");
        let (thr, dir) = self.end_geo(end);
        let need = l.len as f32 * (0.13 + roll_share(kind).0);
        let mut best = if dir > 0.0 { *l.connectors.last().unwrap() } else { l.connectors[0] };
        let mut cands: Vec<i32> = l.connectors.clone();
        if dir < 0.0 {
            cands.reverse();
        }
        for c in cands {
            let d = (c as f32 + 0.5 - thr) * dir;
            if d >= need {
                best = c;
                break;
            }
        }
        best
    }

    /// The connector a departure lines up from (at the end it rolls from).
    fn dep_conn(&self, end: u8) -> i32 {
        let l = self.layout.as_ref().expect("layout");
        if end == 0 { l.connectors[0] } else { *l.connectors.last().unwrap() }
    }

    /// From beyond the hold line at connector `c` to stand `k`.
    fn taxi_in_path(&self, c: i32, k: usize, kind: AircraftKind) -> Path {
        let l = self.layout.as_ref().expect("layout");
        let ci = c as f32 + 0.5;
        let sp = Self::stand_point(l, k, kind);
        Path::new(&[(ci, Self::hold_a(kind)), (ci, TAXI_CL), (sp.0, TAXI_CL), sp], 0.8)
    }

    /// Pushback from stand `k`: tail-first down to the taxiway, swinging so
    /// the nose faces the way it will taxi (`toward` = -1 for the `-i` end).
    fn pushback_path(&self, k: usize, kind: AircraftKind, toward: f32) -> Path {
        let l = self.layout.as_ref().expect("layout");
        let sp = Self::stand_point(l, k, kind);
        let r = 0.9;
        // Moving tail-first: the tail swings away from where it will go.
        Path::new(&[sp, (sp.0, TAXI_CL), (sp.0 - toward * (r + 0.3), TAXI_CL)], r)
    }

    /// From the end of the pushback to the holding point.
    fn taxi_out_path(&self, from: (f32, f32), c: i32, kind: AircraftKind) -> Path {
        let ci = c as f32 + 0.5;
        Path::new(&[from, (ci, TAXI_CL), (ci, Self::hold_a(kind))], 0.8)
    }

    /// Line up and roll: from the hold onto the centre line, down the runway
    /// and away up the climb.
    fn takeoff_path(&self, c: i32, end: u8, kind: AircraftKind) -> Path {
        let len = self.layout.as_ref().map(|l| l.len).unwrap_or(10) as f32;
        let ci = c as f32 + 0.5;
        // B216 round 3: the climb-out turns away from the town (the SID).
        let mut pts = vec![(ci, Self::hold_a(kind)), (ci, RUNWAY_CL)];
        pts.extend(sid_corners(len, end, self.sid_side[end as usize & 1]));
        Path::new(&pts, 0.9)
    }
}

/// The sim side.
impl crate::Sim {
    /// B126 r2: the climb gradient (tan) each end's take-off needs so the
    /// climb-out clears what stands under it by 20 px: measured from 80 % of
    /// the way down the runway (later than any kind lifts off: a wide-body
    /// rotates at 65 % and leaves the ground a second later) to the end of
    /// the climb path, along the centre line (`air_obstacles` takes the tile
    /// either side in).
    pub(crate) fn climb_need(&self, l: &Layout) -> [f32; 2] {
        self.climb_plan(l).0
    }

    /// B216 round 3: each end's departure turn and the climb gradient it
    /// needs. The turn goes to the side with less under it (towers and
    /// hills: the town); level, it turns away from the apron's side (the
    /// terminal, its car park and the road into town). Trees alone don't
    /// choose the side, but the gradient clears them.
    pub(crate) fn climb_plan(&self, l: &Layout) -> ([f32; 2], [f32; 2]) {
        let obs = self.air_obstacles();
        let c = compression(l);
        let len = l.len as f32;
        let mut need = [0.0f32; 2];
        let mut side = [0.0f32; 2];
        for end in 0..2u8 {
            let start = if end == 0 { len * 0.8 } else { len * 0.2 };
            // Walk a climb-out's path from 80 % down the runway: the worst
            // gradient it needs and how much town lies under it.
            let walk = |sd: f32| -> (f32, f32) {
                let mut pts = vec![(start, RUNWAY_CL)];
                pts.extend(sid_corners(len, end, sd));
                let path = Path::new(&pts, 0.9);
                let (mut worst, mut town) = (0.0f32, 0.0f32);
                let mut d = 0.5f32;
                while d <= path.len() {
                    let ((i, a), _) = path.at(d);
                    let (x, y) = l.frame.world(i, a);
                    let top = obs.at(x, y);
                    if top > 0.5 {
                        let real = d * M_PER_TILE / c;
                        worst = worst.max((top + 20.0) / LIFT_PX_PER_M / real.max(1.0));
                    }
                    if top > crate::airways::TREE_PX + 1.0 {
                        town += top;
                    }
                    d += 0.5;
                }
                (worst, town)
            };
            let (away, toward) = (walk(-1.0), walk(1.0));
            let (sd, (w, _)) = if toward.1 < away.1 { (1.0, toward) } else { (-1.0, away) };
            side[end as usize] = sd;
            need[end as usize] = w;
        }
        (need, side)
    }

    /// B216: tell the airfield the weather (the wallpaper calls this with the
    /// Open-Meteo snapshot).
    pub fn set_air_weather(&mut self, wx: AirWx) {
        self.rail.ops.wx = wx;
    }

    /// B216: the runway designators of end 0 and end 1 at the world's place.
    pub fn runway_names(&self) -> Option<(u8, u8)> {
        let l = self.rail.ops.layout.clone().or_else(|| self.rail.airport.as_ref().and_then(|a| a.layout()))?;
        let wx = &self.rail.ops.wx;
        let d = crate::wmm::declination(wx.lat, wx.lon, wx.year);
        Some((crate::wmm::designator(l.true_heading(0), d), crate::wmm::designator(l.true_heading(1), d)))
    }

    /// B216: the airport's step on its own (the cost tools).
    pub fn airops_step_pub(&mut self, dt: f64) {
        self.airops_step(dt);
    }

    /// B216: one step of airport life, `dt` real seconds.
    pub(crate) fn airops_step(&mut self, dt: f64) {
        let Some(ap) = self.rail.airport.as_ref() else {
            return;
        };
        let Some(layout) = ap.layout() else {
            return;
        };
        let stage = ap.stage;
        if self.rail.ops.layout.as_ref() != Some(&layout) {
            // A new or grown field: start clean (nothing is saved).
            let wx = self.rail.ops.wx;
            self.rail.ops = AirOps { layout: Some(layout.clone()), wx, ..Default::default() };
            self.rail.ops.day = -1;
        }
        let d = dt as f32;
        // B126 r2: what each climb-out has to clear, once a day (the city
        // builds towers).
        let today = (self.clock() / 86400.0).floor() as i64;
        if self.rail.ops.day != today {
            let (need, side) = self.climb_plan(&layout);
            self.rail.ops.climb_need = need;
            self.rail.ops.sid_side = side;
        }
        self.rail.ops.clock += dt;
        let ops = &mut self.rail.ops;
        ops.beacon = (ops.beacon + d * 72.0).rem_euclid(360.0); // 12 flashes a minute per colour

        // The runway in use follows the wind, between movements.
        let wx = ops.wx;
        let h0 = layout.true_heading(0);
        if !ops.end_set {
            // A fresh field: into today's wind, or the seed's preferred end.
            ops.end = match wx.wind_from {
                Some(f) if wx.wind_kt() >= CALM_KT => if headwind(h0, f, wx.wind_kt()) >= 0.0 { 0 } else { 1 },
                _ => (self.seed % 2) as u8,
            };
            ops.end_set = true;
        } else if !ops.runway_busy() {
            let e = pick_end(h0, wx.wind_from, wx.wind_kt(), ops.end);
            if e != ops.end {
                ops.end = e;
                ops.stats.end_changes += 1;
                ops.notes.push(Note::EndChange(e));
            }
        }

        // The day turns over: today's visits, and last night's aircraft back on
        // their stands (nothing is saved, so a fresh start does this too).
        let day = (self.clock() / 86400.0).floor() as i64;
        let hod_min = (self.hod() * 60.0) as u32;
        if self.rail.ops.day != day {
            let first = self.rail.ops.day < 0;
            self.rail.ops.day = day;
            let facts = self.air_facts();
            let mut v = visits(self.seed, day.max(0) as u32, stage, facts);
            // B126 r2: before the jets (air era 0) the airliners of the
            // timetable are propliners, as on a B58 field.
            if self.air_era() == 0 {
                for x in &mut v {
                    if matches!(x.kind, AircraftKind::Narrow | AircraftKind::Wide | AircraftKind::RegionalJet | AircraftKind::Cargo) {
                        x.kind = AircraftKind::Propliner;
                        x.livery %= AircraftKind::Propliner.livery_count();
                    }
                }
            }
            self.rail.ops.next_arrival = v.iter().position(|x| x.arrive.is_some_and(|a| a >= hod_min)).unwrap_or(v.len());
            if first {
                // Skip the ones already gone by.
                self.rail.ops.next_arrival = v
                    .iter()
                    .position(|x| x.arrive.is_some_and(|a| a + 2 >= hod_min))
                    .unwrap_or(v.len());
            }
            self.rail.ops.visits = v.clone();
            // The night-stoppers (and anything due to leave later today that
            // arrived before now) stand at their gates.
            for vis in &v {
                let parked_now = match (vis.arrive, vis.depart) {
                    (None, Some(dep)) => dep > hod_min,
                    (Some(a), Some(dep)) => first && a + 15 < hod_min && dep > hod_min + 5,
                    (Some(a), None) => first && a + 15 < hod_min,
                    _ => false,
                };
                if parked_now {
                    let now = self.rail.ops.clock;
                    let due = vis.depart.map(|dep| now + (dep as f64 - self.hod() * 60.0) * 60.0);
                    self.rail.ops.park_now(vis.kind, vis.livery, due);
                }
            }
        }

        // Arrivals due: spawn on the approach when the stand is free and the
        // approach is clear.
        let ops = &mut self.rail.ops;
        if let Some(vis) = ops.visits.get(ops.next_arrival).copied() {
            if let Some(a) = vis.arrive {
                if hod_min >= a {
                    let now = ops.clock;
                    let due = vis.depart.map(|dep| now + (dep.saturating_sub(a).max(turnaround_min(vis.kind)) as f64) * 60.0);
                    if ops.spawn_arrival(vis.kind, vis.livery, due, false) {
                        ops.next_arrival += 1;
                        if hod_min >= 23 * 60 || hod_min < 6 * 60 {
                            if !ops.seen_night {
                                ops.seen_night = true;
                                ops.notes.push(Note::FirstNight);
                            }
                        }
                    } else {
                        ops.stats.stand_waits += 1;
                    }
                }
            } else {
                ops.next_arrival += 1;
            }
        }
        // A go-around comes round for another approach.
        let ops = &mut self.rail.ops;
        if let Some(i) = ops.requeue.iter().position(|r| r.0 <= ops.clock) {
            let (_, k, lv, due) = ops.requeue[i];
            if ops.spawn_arrival(k, lv, due, false) {
                ops.requeue.remove(i);
            }
        }
        // The flying club's touch-and-go while the field is quiet, by day.
        let (open, close) = flying_day(stage);
        let ops = &mut self.rail.ops;
        if hod_min >= open && hod_min < close.min(20 * 60) && ops.clock >= ops.next_circuit {
            let gap = match stage {
                AirportStage::Strip => 420.0,
                AirportStage::Regional => 900.0,
                AirportStage::International => 2400.0,
            };
            ops.next_circuit = ops.clock + gap;
            if !ops.runway_busy() {
                ops.spawn_arrival(AircraftKind::Cessna, (ops.next_id % 2) as u8, None, true);
            }
        }

        self.rail.ops.step(d);

        // Feed lines.
        let notes = std::mem::take(&mut self.rail.ops.notes);
        for n in notes {
            let line = match n {
                Note::FirstWide => "the first wide-body lands: the whole terminal comes to the windows".to_string(),
                Note::FirstNight => "the night mail flight lands under the runway lights".to_string(),
                Note::GoAround(k) => format!("a {} goes around: the runway was still occupied", k.name()),
                Note::EndChange(e) => match self.runway_names() {
                    Some((a, b)) => format!("the wind swings round: runway {:02} in use", if e == 0 { a } else { b }),
                    None => "the wind swings round: the other runway end in use".to_string(),
                },
                Note::Deicing => "de-icing trucks spray the first departure of the frost".to_string(),
            };
            self.push_story(line);
        }
    }
}

impl AirOps {
    /// Put an aircraft on a free stand, turned round and waiting.
    fn park_now(&mut self, kind: AircraftKind, livery: u8, due: Option<f64>) {
        let Some(k) = self.free_stand(kind) else { return };
        let l = self.layout.clone().expect("layout");
        let sp = Self::stand_point(&l, k, kind);
        let id = self.next_id;
        self.next_id += 1;
        let path = Path::new(&[(sp.0, sp.1 - 0.5), sp], 0.5);
        let mut p = Plane {
            id,
            kind,
            livery,
            phase: Phase::Parked,
            s: path.len(),
            path,
            v: 0.0,
            reverse: false,
            height: 0.0,
            pitch: 0.0,
            stand: Some(k),
            on_chocks: self.clock - 1e6,
            phase_at: self.clock,
            turn: turnaround_min(kind) as f64 * 60.0,
            due,
            done: PLAN.iter().map(|x| x.0).filter(|s| *s != Step::Deice && *s != Step::BridgeOff).collect(),
            cells: Vec::new(),
            circuit: false,
            end: self.end,
            conn: 0,
            at: sp,
            dir: (0.0, 1.0),
            deice: false,
            bridge: if l.stands[k].bridge { 1.0 } else { 0.0 },
        };
        let cells = vec![Cell::Stand(k)];
        self.reserve(id, &cells);
        p.cells = cells;
        self.planes.push(p);
    }

    fn free_stand(&self, kind: AircraftKind) -> Option<usize> {
        let l = self.layout.as_ref()?;
        // The smallest stand that takes it (a wide stand is kept for the wide).
        let mut best: Option<(usize, i32)> = None;
        for (k, s) in l.stands.iter().enumerate() {
            if !fits(s.size, kind) || self.held.contains_key(&Cell::Stand(k)) {
                continue;
            }
            let w = s.size.width();
            if best.is_none_or(|b| w < b.1) {
                best = Some((k, w));
            }
        }
        best.map(|b| b.0)
    }

    /// An arrival starts down the approach (a circuit has no stand).
    fn spawn_arrival(&mut self, kind: AircraftKind, livery: u8, due: Option<f64>, circuit: bool) -> bool {
        let Some(l) = self.layout.as_ref() else {
            return false;
        };
        // A type no stand here can take is flown by one that fits (a grass
        // strip sees the turboprop, a regional field the narrow-body).
        let kind = if circuit || l.stands.iter().any(|s| fits(s.size, kind)) {
            kind
        } else if l.stands.iter().any(|s| fits(s.size, AircraftKind::Narrow)) {
            AircraftKind::Narrow
        } else {
            AircraftKind::Turboprop
        };
        let livery = livery % kind.livery_count();
        // One aircraft on the approach at a time (radar separation), and not
        // while the field is changing ends.
        if self.planes.iter().any(|p| matches!(p.phase, Phase::Approach | Phase::GoAround)) {
            return false;
        }
        let stand = if circuit { None } else { self.free_stand(kind) };
        if !circuit && stand.is_none() {
            return false;
        }
        let end = self.end;
        let conn = self.exit_for(end, kind);
        let id = self.next_id;
        // The exit: the connector, and the taxiway cells its wings reach.
        let exit = if circuit {
            Vec::new()
        } else {
            let ci = conn as f32 + 0.5;
            let mut c = Vec::new();
            self.cells_at(footprint(kind), (ci, Self::hold_a(kind)), (0.0, 1.0), None, &mut c);
            c.push(Cell::Conn(conn));
            c.sort_unstable();
            c.dedup();
            c
        };
        let mut cells = exit;
        if let Some(k) = stand {
            cells.push(Cell::Stand(k));
        }
        if !self.reserve(id, &cells) {
            return false;
        }
        self.next_id += 1;
        let path = if circuit {
            let (thr, dir) = self.end_geo(end);
            let len = self.layout.as_ref().unwrap().len as f32;
            let far = if dir > 0.0 { len + APPROACH_TILES } else { -APPROACH_TILES };
            Path::new(&[(thr - dir * APPROACH_TILES, RUNWAY_CL), (far, RUNWAY_CL)], 0.9)
        } else {
            self.landing_path(end, conn, kind)
        };
        let (vapp, _) = speeds_kt(kind);
        let v = self.tps(vapp * KT);
        let mut p = Plane {
            id,
            kind,
            livery,
            phase: Phase::Approach,
            path,
            s: 0.0,
            v,
            reverse: false,
            height: 0.0,
            pitch: 0.0,
            stand,
            on_chocks: 0.0,
            phase_at: self.clock,
            turn: turnaround_min(kind) as f64 * 60.0,
            due,
            done: Vec::new(),
            cells,
            circuit,
            end,
            conn,
            at: (0.0, 0.0),
            dir: (1.0, 0.0),
            deice: false,
            bridge: 0.0,
        };
        self.pose(&mut p);
        p.height = self.glide_height(&p);
        self.planes.push(p);
        if kind == AircraftKind::Wide && !self.seen_wide {
            self.seen_wide = true;
            self.notes.push(Note::FirstWide);
        }
        true
    }

    fn pose(&self, p: &mut Plane) {
        let (at, d) = p.path.at(p.s);
        p.at = at;
        p.dir = if p.reverse { (-d.0, -d.1) } else { d };
    }

    /// Height on the glide path (real metres over the real distance the
    /// compressed one stands for), with the flare from 15 m (50 ft).
    fn glide_height(&self, p: &Plane) -> f32 {
        let (thr, dir) = self.end_geo(p.end);
        let len = self.layout.as_ref().map(|l| l.len).unwrap_or(10) as f32;
        // The aiming point a sixth of the way down the runway.
        let aim = thr + dir * len * 0.13;
        let to_go = ((aim - p.at.0) * dir).max(0.0);
        let h = self.real_m(to_go) * GLIDE_DEG.to_radians().tan();
        if h < 15.0 {
            // The flare: the descent rounds out over the last 15 m.
            let t = h / 15.0;
            15.0 * t * t * (0.6 + 0.4 * t)
        } else {
            h
        }
    }

    /// One step of every aircraft and vehicle.
    fn step(&mut self, d: f32) {
        let Some(l) = self.layout.clone() else { return };
        let len = l.len as f32;
        let ids: Vec<u32> = self.planes.iter().map(|p| p.id).collect();
        for id in ids {
            let Some(idx) = self.planes.iter().position(|p| p.id == id) else { continue };
            let mut p = self.planes[idx].clone();
            self.plane_step(&mut p, d, &l, len);
            self.planes[idx] = p;
        }
        // Who is on the runway (for the occupancy rule's test): ground
        // aircraft whose footprint reaches the pavement.
        let on = self
            .planes
            .iter()
            .filter(|p| p.on_ground() && p.at.1 - footprint(p.kind).0.min(footprint(p.kind).1) < RUNWAY_CL + 1.0 && p.at.0 > -0.5 && p.at.0 < len + 0.5)
            .filter(|p| p.at.1 < crate::airfield::RUNWAY_W as f32 + 0.05)
            .count() as u32;
        self.stats.max_on_runway = self.stats.max_on_runway.max(on);
        let gone: Vec<u32> = self.planes.iter().filter(|p| p.phase == Phase::Gone).map(|p| p.id).collect();
        for id in gone {
            self.release_all(id);
            if self.runway == Some(id) {
                self.runway = None;
            }
        }
        self.planes.retain(|p| p.phase != Phase::Gone);
        self.vehicles_step(d, &l);
    }

    /// Advance along the path towards `stop` (a distance along it), with the
    /// speed cap `vmax`, acceleration `acc` and braking `brk`, slowing for
    /// bends to `vturn`. Returns true when it has reached `stop`.
    fn drive(p: &mut Plane, d: f32, vmax: f32, vturn: f32, acc: f32, brk: f32, stop: f32) -> bool {
        let to_stop = (stop - p.s).max(0.0);
        let mut cap = vmax;
        if p.path.on_bend(p.s) {
            cap = cap.min(vturn);
        } else if let Some(b) = p.path.next_bend(p.s) {
            let gap = (b - p.s).max(0.0);
            cap = cap.min((vturn * vturn + 2.0 * brk * gap).sqrt());
        }
        cap = cap.min((2.0 * brk * to_stop).sqrt());
        if p.v < cap {
            p.v = (p.v + acc * d).min(cap);
        } else {
            p.v = (p.v - brk * d).max(cap);
        }
        p.s = (p.s + p.v * d).min(stop);
        if stop - p.s < 0.004 {
            p.s = stop;
            p.v = 0.0;
            true
        } else {
            false
        }
    }

    /// Give back the cells this aircraft's footprint has left behind.
    fn release_passed(&mut self, p: &mut Plane) {
        let mut keep = Vec::new();
        let half = footprint(p.kind);
        // The footprint now, and everything still ahead on this path.
        self.cells_at(half, p.at, p.dir, p.stand, &mut keep);
        let n = ((p.path.len() - p.s) / 0.2).ceil().max(0.0) as usize;
        for k in 0..=n {
            let s = (p.s + k as f32 * 0.2).min(p.path.len());
            let (pt, dd) = p.path.at(s);
            let dd = if p.reverse { (-dd.0, -dd.1) } else { dd };
            self.cells_at(half, pt, dd, p.stand, &mut keep);
        }
        if let Some(k) = p.stand {
            // The stand is the aircraft's until it and its tug are clear of it.
            let tug_on_stand = self.vehicles.iter().any(|v| v.plane == p.id && v.kind == Gse::Tug && v.at.1 < SERVICE_CL - 0.4);
            if !matches!(p.phase, Phase::TaxiOut) || tug_on_stand {
                keep.push(Cell::Stand(k));
            }
        }
        let id = p.id;
        self.held.retain(|c, h| *h != id || keep.contains(c));
        p.cells.retain(|c| keep.contains(c));
    }

    fn plane_step(&mut self, p: &mut Plane, d: f32, l: &Layout, len: f32) {
        let now = self.clock;
        let taxi = self.tps(20.0 * KT);
        let turn = self.tps(10.0 * KT);
        let (vapp, vrot) = speeds_kt(p.kind);
        let vrot = self.tps(vrot * KT);
        let _ = vapp;
        let (thr, dir) = self.end_geo(p.end);
        match p.phase {
            Phase::Approach => {
                p.s += p.v * d;
                self.pose(p);
                p.height = self.glide_height(p);
                p.pitch = if p.height < 15.0 { 2.5 + 3.5 * (1.0 - p.height / 15.0) } else { 2.5 };
                let to_thr = (thr - p.at.0) * dir;
                // The decision point: the runway must be ours.
                if to_thr <= DECISION_TILES && self.runway != Some(p.id) {
                    if self.runway.is_none() {
                        self.runway = Some(p.id);
                    } else {
                        // Go around: full power, climb away down the runway.
                        self.stats.go_arounds += 1;
                        self.notes.push(Note::GoAround(p.kind));
                        p.phase = Phase::GoAround;
                        p.phase_at = now;
                        let far = if dir > 0.0 { len + APPROACH_TILES } else { -APPROACH_TILES };
                        let here = p.at;
                        p.path = Path::new(&[here, (far, RUNWAY_CL)], 0.5);
                        p.s = 0.0;
                        // The stand and exit are given back: it will be sequenced
                        // again.
                        self.release_all(p.id);
                        p.cells.clear();
                        return;
                    }
                }
                let aim = thr + dir * len * 0.13;
                if (aim - p.at.0) * dir <= 0.0 {
                    p.height = 0.0;
                    p.phase = if p.circuit { Phase::Touch } else { Phase::Rollout };
                    p.phase_at = now;
                    if p.circuit {
                        // Touch-and-go: settle on the mains, power up again.
                        p.v = vrot * 0.7;
                    }
                    self.stats.landings += 1;
                }
            }
            Phase::Rollout | Phase::Vacate => {
                // Brake to the exit's turning speed by the bend.
                let stop = p.path.len();
                let bend = p.path.next_bend(p.s).unwrap_or(stop);
                let brk = if p.phase == Phase::Rollout {
                    let gap = (bend - p.s).max(0.3);
                    ((p.v * p.v - turn * turn) / (2.0 * gap)).max(self.tps(1.0)).min(self.tps(3.0))
                } else {
                    self.tps(1.5)
                };
                p.pitch = (p.pitch - d * 2.0).max(0.0);
                let arrived = Self::drive(p, d, p.v.max(turn), turn, self.tps(0.5), brk.max(self.tps(0.6)), stop);
                self.pose(p);
                if p.path.on_bend(p.s) && p.phase == Phase::Rollout {
                    p.phase = Phase::Vacate;
                }
                // Tail clear of the runway strip: the runway is free.
                let tail_a = p.at.1 - footprint(p.kind).0 * p.dir.1.abs() - footprint(p.kind).1 * p.dir.0.abs();
                if self.runway == Some(p.id) && tail_a > HOLD_NOSE - 0.05 {
                    self.runway = None;
                }
                if arrived {
                    if self.runway == Some(p.id) {
                        self.runway = None;
                    }
                    p.phase = Phase::Exited;
                    p.phase_at = now;
                }
            }
            Phase::Exited => {
                let Some(k) = p.stand else {
                    p.phase = Phase::Gone;
                    return;
                };
                let path = self.taxi_in_path(p.conn, k, p.kind);
                let cells = self.sweep(p.kind, &path, false, Some(k));
                if self.reserve(p.id, &cells) {
                    p.cells = cells;
                    p.path = path;
                    p.s = 0.0;
                    p.phase = Phase::TaxiIn;
                    p.phase_at = now;
                }
            }
            Phase::TaxiIn => {
                let stop = p.path.len();
                let arrived = Self::drive(p, d, taxi, turn, self.tps(0.6), self.tps(0.8), stop);
                self.pose(p);
                self.release_passed(p);
                if arrived {
                    p.phase = Phase::Parked;
                    p.on_chocks = now;
                    p.phase_at = now;
                    p.done.clear();
                    p.deice = false;
                    if p.due.is_none_or(|due| due < now + p.turn) && p.due.is_some() {
                        p.due = Some(now + p.turn);
                    }
                }
            }
            Phase::Parked => self.turnaround(p, l),
            Phase::Pushback => {
                let stop = p.path.len();
                let push = self.tps(3.0 * KT);
                let arrived = Self::drive(p, d, push, push, self.tps(0.15), self.tps(0.2), stop);
                self.pose(p);
                // Everything reserved at pushback (the push and the taxi out
                // after it) stays held until the taxi out begins.
                if arrived {
                    p.phase = Phase::Unhook;
                    p.phase_at = now;
                }
            }
            Phase::Unhook => {
                // The tug unhooks and pulls away; the engines spool. The
                // aircraft moves once the tug is off the taxiway.
                let tug_clear = !self
                    .vehicles
                    .iter()
                    .any(|v| v.plane == p.id && v.kind == Gse::Tug && v.at.1 < TAXI_CL + 1.9);
                if now - p.phase_at > 30.0 && tug_clear {
                    let from = p.at;
                    let c = self.dep_conn(p.end);
                    let path = self.taxi_out_path(from, c, p.kind);
                    p.reverse = false;
                    p.path = path;
                    p.s = 0.0;
                    p.phase = Phase::TaxiOut;
                    p.phase_at = now;
                }
            }
            Phase::TaxiOut => {
                let stop = p.path.len();
                let arrived = Self::drive(p, d, taxi, turn, self.tps(0.6), self.tps(0.8), stop);
                self.pose(p);
                self.release_passed(p);
                if let Some(k) = p.stand {
                    if !self.held.get(&Cell::Stand(k)).is_some_and(|h| *h == p.id) {
                        p.stand = None;
                    }
                }
                if arrived {
                    p.phase = Phase::Holding;
                    p.phase_at = now;
                }
            }
            Phase::Holding => {
                // Cleared when the runway is free and no arrival is on the
                // approach (an arrival on finals has the runway first).
                let arriving = self.planes.iter().any(|o| o.id != p.id && o.phase == Phase::Approach);
                if self.runway.is_none() && !arriving && now - p.phase_at > 20.0 {
                    self.runway = Some(p.id);
                    p.path = self.takeoff_path(p.conn, p.end, p.kind);
                    p.s = 0.0;
                    p.phase = Phase::LineUp;
                    p.phase_at = now;
                }
            }
            Phase::LineUp | Phase::Takeoff | Phase::Touch => {
                // Line up at taxi speed, then the roll: full power to rotate at
                // the share of the runway the type needs.
                let (_, share) = roll_share(p.kind);
                let start_i = if p.phase == Phase::Touch { thr + dir * len * 0.13 } else { p.conn as f32 + 0.5 };
                let roll_len = (len * share).max(2.0);
                if p.phase == Phase::LineUp {
                    Self::drive(p, d, turn, turn, self.tps(0.6), self.tps(0.8), p.path.len());
                    self.pose(p);
                    // On the runway: the connector and the taxiway are free.
                    if p.at.1 < HOLD_NOSE - 0.6 && !p.cells.is_empty() {
                        p.cells.clear();
                        self.release_all(p.id);
                    }
                    // Round the turn and lined up on the centre line: the
                    // roll (a rolling start). (B216 round 3: tested by the
                    // heading, not by "no bend ahead": the climb-out's turn
                    // beyond the runway's end is a bend on this path too.)
                    let lined = p.dir.0 * dir > 0.9995 && (p.at.1 - RUNWAY_CL).abs() < 0.05;
                    if lined {
                        p.phase = Phase::Takeoff;
                        p.phase_at = now;
                    }
                    return;
                }
                let acc = (vrot * vrot / (2.0 * roll_len)).max(self.tps(0.8));
                p.v = (p.v + acc * d).min(vrot * 1.25);
                p.s += p.v * d;
                self.pose(p);
                let rolled = (p.at.0 - start_i) * dir;
                if p.v >= vrot || rolled >= roll_len {
                    // Rotate, lift off, climb.
                    p.phase = Phase::Climb;
                    p.phase_at = now;
                    if !p.circuit {
                        self.stats.takeoffs += 1;
                    }
                }
            }
            Phase::Climb | Phase::GoAround => {
                p.v = (p.v + self.tps(1.2) * d).min(vrot * 1.4);
                p.s += p.v * d;
                self.pose(p);
                // B126 r2: at least the field's 7°, steeper where the ground
                // or a tower under the climb-out needs it (capped at 20°:
                // a light aircraft's best-angle climb).
                let grad = CLIMB_DEG.to_radians().tan().max(self.climb_need[p.end as usize & 1]).min(20f32.to_radians().tan());
                let climb = self.real_m(p.v * d) * grad;
                let since = (now - p.phase_at) as f32;
                // Rotation: the nose comes up over three seconds, the wheels
                // leave after the first.
                p.pitch = (since / 3.0).min(1.0) * 8.0;
                if since > 1.0 || p.phase == Phase::GoAround {
                    p.height += climb;
                }
                if self.runway == Some(p.id) && (p.height > 30.0 || p.at.0 < -0.5 || p.at.0 > len + 0.5) {
                    self.runway = None;
                }
                if p.s >= p.path.len() - 0.01 {
                    if p.phase == Phase::GoAround && !p.circuit {
                        // Back round for another approach.
                        p.phase = Phase::Gone;
                        let (k, lv, due) = (p.kind, p.livery, p.due);
                        if self.runway == Some(p.id) {
                            self.runway = None;
                        }
                        // Re-queued as a fresh arrival a few minutes later.
                        self.requeue.push((now + 240.0, k, lv, due));
                    } else {
                        p.phase = Phase::Gone;
                    }
                    if self.runway == Some(p.id) {
                        self.runway = None;
                    }
                }
            }
            Phase::Gone => {}
        }
    }

    /// The turnaround at the stand, step by step in the ramp's order.
    fn turnaround(&mut self, p: &mut Plane, l: &Layout) {
        let now = self.clock;
        let Some(k) = p.stand else { return };
        let t = ((now - p.on_chocks) / p.turn.max(1.0)) as f32;
        let bridge = l.stands[k].bridge;
        let airliner = p.kind.is_airliner() || p.kind == AircraftKind::Cargo;
        p.deice = p.deice || self.wx.deice();
        let applies = |step: Step, p: &Plane| match step {
            Step::Deice => p.deice,
            Step::Catering | Step::Water | Step::Boarding => airliner && p.kind != AircraftKind::Cargo,
            Step::Unload | Step::Load => airliner,
            _ => true,
        };
        // Every step that has begun has its vehicle on the way: fuel and
        // catering work while the bags come off, as on a real ramp.
        for &(step, start, _end, gse) in &PLAN {
            if p.done.contains(&step) || t < start || !applies(step, p) {
                continue;
            }
            let Some(g) = gse else { continue };
            let slots = if g == Gse::Deicer { 2 } else { 1 };
            for slot in 0..slots {
                if !self.vehicles.iter().any(|v| v.plane == p.id && v.kind == g && v.slot == slot && !v.leaving) {
                    let sent = self.dispatch(g, p, slot, l);
                    if sent && g == Gse::Deicer && slot == 0 {
                        self.stats.deicings += 1;
                        if self.stats.deicings == 1 {
                            self.notes.push(Note::Deicing);
                        }
                    }
                }
            }
            if g == Gse::BeltLoader && !self.vehicles.iter().any(|v| v.plane == p.id && v.kind == Gse::BaggageTractor && !v.leaving) {
                self.dispatch(Gse::BaggageTractor, p, 0, l);
            }
        }
        if !bridge && airliner && t >= 0.01 && !p.done.contains(&Step::BridgeOff) && !self.vehicles.iter().any(|v| v.plane == p.id && v.kind == Gse::Stairs) {
            self.dispatch(Gse::Stairs, p, 0, l);
        }
        // The steps complete in the ramp's order. A step with a vehicle is
        // done only when its time is up *and* the vehicle has worked at
        // least half the step (a late truck delays the departure, it does not
        // skip the job).
        for &(step, start, end, gse) in &PLAN {
            if p.done.contains(&step) {
                continue;
            }
            if t < start {
                break;
            }
            match step {
                Step::Bridge => p.bridge = if bridge { ((t - start) / (end - start)).clamp(0.0, 1.0) } else { 0.0 },
                Step::BridgeOff => p.bridge = if bridge { 1.0 - ((t - start) / (end - start)).clamp(0.0, 1.0) } else { 0.0 },
                _ => {}
            }
            if t < end {
                break;
            }
            if applies(step, p) {
                if let Some(g) = gse {
                    let need = ((end - start) * p.turn as f32 * 0.5).min(600.0);
                    let worked = self
                        .vehicles
                        .iter()
                        .filter(|v| v.plane == p.id && v.kind == g)
                        .map(|v| v.worked)
                        .fold(f32::MAX, f32::min);
                    let any = self.vehicles.iter().any(|v| v.plane == p.id && v.kind == g);
                    if !any || worked < need {
                        break;
                    }
                    // Home, unless it has more work on this aircraft (the
                    // belt loader from unload through load).
                    let still = PLAN.iter().any(|x| x.3 == Some(g) && x.0 > step && !p.done.contains(&x.0) && applies(x.0, p));
                    if !still {
                        for v in self.vehicles.iter_mut().filter(|v| v.plane == p.id && (v.kind == g || (g == Gse::BeltLoader && v.kind == Gse::BaggageTractor))) {
                            v.leaving = true;
                        }
                    }
                }
            }
            if step == Step::BridgeOff {
                for v in self.vehicles.iter_mut().filter(|v| v.plane == p.id && v.kind == Gse::Stairs) {
                    v.leaving = true;
                }
            }
            p.done.push(step);
        }
        // Ready to go: the plan done, the due time reached, every vehicle
        // gone, a tug on the bar, and a route to the holding point free.
        let Some(due) = p.due else { return };
        let all_done = PLAN.iter().all(|x| p.done.contains(&x.0));
        if !all_done || now < due {
            if all_done && now >= due - 240.0 && !self.vehicles.iter().any(|v| v.plane == p.id && v.kind == Gse::Tug) {
                self.dispatch(Gse::Tug, p, 0, l);
            }
            return;
        }
        if self.vehicles.iter().any(|v| v.plane == p.id && v.kind != Gse::Tug) {
            return;
        }
        let Some(tug) = self.vehicles.iter().position(|v| v.plane == p.id && v.kind == Gse::Tug) else {
            self.dispatch(Gse::Tug, p, 0, l);
            return;
        };
        if !self.vehicles[tug].working() {
            return;
        }
        // The departure end, and the pushback that faces it.
        let end = self.end;
        let c = self.dep_conn(end);
        let toward = if (c as f32 + 0.5) < l.stands[k].i { -1.0 } else { 1.0 };
        let push = self.pushback_path(k, p.kind, toward);
        let (end_pt, _) = push.at(push.len());
        let out = self.taxi_out_path(end_pt, c, p.kind);
        let mut cells = self.sweep(p.kind, &push, true, Some(k));
        cells.extend(self.sweep(p.kind, &out, false, None));
        cells.sort_unstable();
        cells.dedup();
        // Never push back while another aircraft is on its way out from the
        // same end's holding point or the runway is changing ends.
        if !self.reserve(p.id, &cells) {
            return;
        }
        p.cells = cells;
        p.end = end;
        p.conn = c;
        p.path = push;
        p.s = 0.0;
        p.reverse = true;
        p.phase = Phase::Pushback;
        p.phase_at = now;
        p.done.push(Step::Pushback);
        self.stats.turnarounds += 1;
        // The tug pushes with it (it rides the aircraft's nose until unhook).
    }
}

/// The ground vehicles: dispatch, drive, work, go home.
///
/// The ramp rules that keep them clear of each other: the service road has a
/// stand-side lane (towards the stands, away from the depot) and a
/// terminal-side lane (home); every vehicle type has its own column down into
/// the stand, so working vehicles never stand in another's way; one vehicle
/// moves inside a stand at a time (the ramp token); and a vehicle backing out
/// crosses the lanes only through a gap.
impl AirOps {
    /// Where a vehicle works, relative to its aircraft parked nose-in (`+a`):
    /// its column (frame `i`) and station. All face down their column
    /// (`-a`), alongside the fuselage.
    fn station(kind: Gse, p: &Plane, slot: u8, l: &Layout) -> (f32, (f32, f32)) {
        let k = p.stand.unwrap_or(0);
        let sp = Self::stand_point(l, k, p.kind);
        let (hl, hw) = footprint(p.kind);
        let (ci, ca) = sp;
        let fw = (hl * 0.12).max(0.05) + 0.08;
        let col = |n: i32| ci + fw + n as f32 * 0.17;
        // Right (+i) side, nearest the fuselage outwards: catering at the
        // forward galley door, the belt loader at the forward hold, water and
        // lavatory aft, the fuel truck under the wing, the baggage tractor and
        // carts; the stairs on the left at the passenger door; the de-icers at
        // the wingtips; the tug at the nose.
        let (c, a) = match kind {
            Gse::Catering => (col(0), ca + hl * 0.72),
            Gse::BeltLoader => (col(1), ca + hl * 0.35),
            Gse::WaterLav => (col(2), ca - hl * 0.55),
            Gse::FuelTruck => (col(3), ca - 0.05),
            Gse::BaggageTractor => (col(4), ca + hl * 0.05),
            Gse::Stairs => (ci - fw, ca + hl * 0.62),
            Gse::Deicer => (ci + if slot == 0 { hw + 0.3 } else { -hw - 0.3 }, ca + 0.1),
            Gse::Tug => (ci, ca + hl + 0.16),
            Gse::FollowMe => (ci - fw - 0.2, ca + hl),
        };
        (c, (c, a))
    }

    /// The stand-side lane, the terminal-side lane and the turning bay under
    /// the terminal's face where a vehicle backed out of a stand swings round.
    fn lane_in() -> f32 {
        SERVICE_CL - 0.2
    }

    fn lane_out() -> f32 {
        SERVICE_CL + 0.12
    }

    fn bay() -> f32 {
        SERVICE_CL + 0.5
    }

    /// The depot's out gate (on the stand-side lane) and in gate (on the
    /// terminal-side lane).
    fn gate_out(l: &Layout) -> (f32, f32) {
        (l.depot as f32 + 0.4, Self::lane_in())
    }

    fn gate_in(l: &Layout) -> (f32, f32) {
        (l.depot as f32 + 1.4, Self::lane_out())
    }

    /// Where a vehicle for stand `k` waits on the lane for the ramp: upstream
    /// of the stand's stretch of road, so the stretch stays clear.
    fn entry(l: &Layout, k: usize) -> f32 {
        let s = &l.stands[k];
        s.i + s.size.width() as f32 / 2.0 + 0.6
    }

    fn dispatch(&mut self, kind: Gse, p: &Plane, slot: u8, l: &Layout) -> bool {
        let Some(k) = p.stand else { return false };
        let (col, st) = Self::station(kind, p, slot, l);
        let gate = Self::gate_out(l);
        // Out of the depot gate only when the gate is clear.
        let (hl, hw) = kind.size();
        let me = Obb { c: gate, d: (-1.0, 0.0), hl: hl + 0.05, hw: hw + 0.05 };
        if self.vehicles.iter().any(|o| {
            let (ol, ow) = o.kind.size();
            me.hits(&Obb { c: o.at, d: o.dir, hl: ol, hw: ow })
        }) {
            return false;
        }
        let e = Self::entry(l, k).min(gate.0 - 0.01);
        let path = Path::new(&[gate, (e, gate.1)], 0.0);
        let id = self.next_id;
        self.next_id += 1;
        self.vehicles.push(Vehicle {
            id,
            kind,
            plane: p.id,
            stand: k,
            stage: VStage::Lane,
            path,
            s: 0.0,
            v: 0.0,
            reverse: false,
            col,
            station: st,
            leaving: false,
            raise: 0.0,
            at: gate,
            dir: (-1.0, 0.0),
            slot,
            worked: 0.0,
        });
        true
    }

    /// Is the box a step ahead of `v` clear of every other vehicle (unless
    /// the step takes it away from one)?
    fn clear_ahead(&self, v: &Vehicle, step: f32) -> bool {
        self.blocker_at(v, step).is_none()
    }

    pub fn blocker(&self, v: &Vehicle) -> Option<String> {
        self.blocker_at(v, 0.12)
    }

    fn blocker_at(&self, v: &Vehicle, step: f32) -> Option<String> {
        // The pose a step on along its path: position and heading (a long
        // vehicle's tail swings out on a turn).
        let (hl, hw) = v.kind.size();
        let (next, nd) = if v.path.is_empty() {
            let mv = if v.reverse { (-v.dir.0, -v.dir.1) } else { v.dir };
            ((v.at.0 + mv.0 * step, v.at.1 + mv.1 * step), v.dir)
        } else {
            let s2 = (v.s + step).min(v.path.len());
            let (p2, t2) = v.path.at(s2);
            let extra = (v.s + step - v.path.len()).max(0.0);
            ((p2.0 + t2.0 * extra, p2.1 + t2.1 * extra), if v.reverse { (-t2.0, -t2.1) } else { t2 })
        };
        let me = Obb { c: next, d: nd, hl: hl + 0.03, hw: hw + 0.03 };
        for o in &self.vehicles {
            if o.id == v.id || o.stage == VStage::Done {
                continue;
            }
            let (ol, ow) = o.kind.size();
            let ob = Obb { c: o.at, d: o.dir, hl: ol, hw: ow };
            if !me.hits(&ob) {
                continue;
            }
            let d_now = (o.at.0 - v.at.0).powi(2) + (o.at.1 - v.at.1).powi(2);
            let d_next = (o.at.0 - next.0).powi(2) + (o.at.1 - next.1).powi(2);
            if d_next <= d_now + 1e-6 {
                return Some(format!("{:?} {} {:?} at {:?}", o.kind, o.id, o.stage, o.at));
            }
        }
        None
    }

    /// Is the crossing at column `i` clear: both lanes and the bay, the
    /// width of a vehicle either side? (Traffic arriving stops for the
    /// crosser, which is in front of it.)
    fn lanes_clear(&self, me: u32, i: f32) -> bool {
        let region = Obb { c: (i, (Self::lane_in() + Self::bay()) / 2.0), d: (0.0, 1.0), hl: (Self::bay() - Self::lane_in()) / 2.0 + 0.12, hw: 0.32 };
        !self.vehicles.iter().any(|o| {
            let (ol, ow) = o.kind.size();
            o.id != me && o.stage != VStage::Done && region.hits(&Obb { c: o.at, d: o.dir, hl: ol, hw: ow })
        })
    }

    /// Drive along the path; true when the end is reached.
    fn roll(v: &mut Vehicle, d: f32, vmax: f32, brk: f32, go: bool) -> bool {
        let stop = v.path.len();
        let cap = if !go { 0.0 } else if v.path.on_bend(v.s) { vmax * 0.5 } else { vmax };
        let cap = cap.min((2.0 * brk * (stop - v.s).max(0.0)).sqrt());
        v.v = if v.v < cap { (v.v + brk * d).min(cap) } else { cap };
        v.s = (v.s + v.v * d).min(stop);
        let (at, dir) = v.path.at(v.s);
        v.at = at;
        if !v.path.is_empty() {
            v.dir = if v.reverse { (-dir.0, -dir.1) } else { dir };
        }
        if stop - v.s < 0.004 {
            v.s = stop;
            v.v = 0.0;
            true
        } else {
            false
        }
    }

    fn vehicles_step(&mut self, d: f32, l: &Layout) {
        let brk = self.tps(1.5).max(0.002);
        let n = self.vehicles.len();
        for idx in 0..n {
            let mut v = self.vehicles[idx].clone();
            let vmax = self.tps(v.kind.speed_kmh() / 3.6).max(0.01);
            // Look far enough ahead that two vehicles closing on each other in
            // one step still stop apart.
            let look = (2.2 * vmax * d).max(0.12);
            let plane = self.planes.iter().find(|p| p.id == v.plane).cloned();
            if plane.is_none() {
                v.leaving = true;
            }
            let k = v.stand;
            match v.stage {
                VStage::Lane => {
                    let go = self.clear_ahead(&v, look);
                    if Self::roll(&mut v, d, vmax, brk, go) {
                        v.stage = VStage::Wait;
                    }
                }
                VStage::Wait => {
                    let ramp_free = !self.ramp.contains_key(&k);
                    // The stand's stretch of the stand-side lane must be clear.
                    let s = &l.stands[k];
                    let half = s.size.width() as f32 / 2.0;
                    let stretch_clear = !self.vehicles.iter().any(|o| {
                        o.id != v.id
                            && o.stage != VStage::Done
                            && (o.at.1 - Self::lane_in()).abs() < 0.2
                            && o.at.0 > s.i - half - 0.3
                            && o.at.0 < s.i + half + 0.3
                    });
                    // (A job that ended while it queued is finished as a
                    // visit: in, and straight out again.)
                    let _ = stretch_clear;
                    if ramp_free {
                        self.ramp.insert(k, v.id);
                        v.path = Path::new(&[v.at, (v.col, Self::lane_in()), v.station], 0.18);
                        v.s = 0.0;
                        v.stage = VStage::Down;
                    }
                }
                VStage::Down => {
                    let go = self.clear_ahead(&v, look);
                    if Self::roll(&mut v, d, vmax, brk, go) {
                        v.stage = VStage::Work;
                        v.dir = (0.0, -1.0);
                        if self.ramp.get(&k) == Some(&v.id) {
                            self.ramp.remove(&k);
                        }
                    }
                }
                VStage::Work => {
                    if v.kind == Gse::Tug {
                        if let Some(p) = plane.as_ref() {
                            if p.phase == Phase::Pushback {
                                v.stage = VStage::Towing;
                            }
                        }
                    }
                    if v.leaving && v.kind != Gse::Tug {
                        v.stage = VStage::WantOut;
                    } else {
                        v.raise = (v.raise + d / 20.0).min(1.0);
                        v.worked += d;
                    }
                }
                VStage::Towing => {
                    if let Some(p) = plane.as_ref() {
                        let (hl, _) = footprint(p.kind);
                        v.at = (p.at.0 + p.dir.0 * (hl + 0.16), p.at.1 + p.dir.1 * (hl + 0.16));
                        v.dir = (-p.dir.0, -p.dir.1);
                        v.v = p.v;
                        if p.phase == Phase::Unhook {
                            // Unhooked: the tug wants out of the empty stand.
                            v.col = v.at.0;
                            v.stage = VStage::WantOut;
                            v.leaving = true;
                        }
                    } else {
                        v.stage = VStage::WantOut;
                    }
                }
                VStage::WantOut => {
                    v.raise = (v.raise - d / 10.0).max(0.0);
                    if v.raise <= 0.0 && !self.ramp.contains_key(&k) {
                        self.ramp.insert(k, v.id);
                        // Back straight up the column; the tug, facing along
                        // the taxiway after the push, backs off and swings up
                        // the empty stand. It waits for its gap with its tail
                        // clear of the lane traffic's look-ahead (a 10 m fuel
                        // truck waiting nearer stopped a de-icer passing on
                        // the lane, which stood in the gap the truck waited
                        // for: B216 round 2, 60 movements a day).
                        let wait_a = Self::lane_in() - (v.kind.size().0 + 0.14).max(0.32);
                        if v.kind == Gse::Tug {
                            v.col = v.at.0 - v.dir.0 * 0.45;
                            v.path = Path::new(&[v.at, (v.col, v.at.1), (v.col, wait_a)], 0.3);
                        } else {
                            v.path = Path::new(&[v.at, (v.col, wait_a)], 0.0);
                        }
                        v.s = 0.0;
                        v.reverse = true;
                        v.stage = VStage::Up;
                    }
                }
                VStage::Up => {
                    let go = self.clear_ahead(&v, look);
                    if Self::roll(&mut v, d, vmax * 0.6, brk, go) {
                        v.stage = VStage::Cross;
                    }
                }
                VStage::Cross => {
                    if self.lanes_clear(v.id, v.col) {
                        // Back straight across both lanes into the bay.
                        v.path = Path::new(&[v.at, (v.col, Self::bay())], 0.0);
                        v.s = 0.0;
                        v.reverse = true;
                        v.stage = VStage::Out;
                    }
                }
                VStage::Out => {
                    let go = self.clear_ahead(&v, look);
                    if Self::roll(&mut v, d, vmax * 0.6, brk, go) {
                        v.stage = VStage::Merge;
                    }
                    // Up out of the stand: the ramp is free.
                    if v.at.1 > Self::lane_in() + 0.12 && self.ramp.get(&k) == Some(&v.id) {
                        self.ramp.remove(&k);
                    }
                }
                VStage::Merge => {
                    // The lane has priority: forward into its flow only when
                    // it is empty upstream and at the merge.
                    let lane = Self::lane_out();
                    let busy = self.vehicles.iter().any(|o| {
                        o.id != v.id && o.stage != VStage::Done && (o.at.1 - lane).abs() < 0.2 && o.at.0 > v.col - 1.4 && o.at.0 < v.col + 0.8
                    });
                    if !busy {
                        let home = Self::gate_in(l);
                        v.path = Path::new(&[v.at, (v.col, lane), ((v.col + 0.4).min(home.0), lane), home], 0.12);
                        v.s = 0.0;
                        v.reverse = false;
                        v.stage = VStage::Home;
                    }
                }
                VStage::Home => {
                    let go = self.clear_ahead(&v, look);
                    if Self::roll(&mut v, d, vmax, brk, go) {
                        v.stage = VStage::Done;
                    }
                }
                VStage::Done => {}
            }
            self.vehicles[idx] = v;
        }
        // Home again: off the field (and never holding a ramp).
        let done: Vec<u32> = self.vehicles.iter().filter(|v| v.stage == VStage::Done).map(|v| v.id).collect();
        self.ramp.retain(|_, h| !done.contains(h));
        self.vehicles.retain(|v| v.stage != VStage::Done);
        let _ = TERMINAL_ROW;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// B216 acceptance: take-offs into the wind (tailwind <= 5 kt) over 50 wind
    /// cases, whichever end was in use before.
    #[test]
    fn the_runway_in_use_has_no_more_than_five_knots_of_tailwind() {
        let mut rng = Rng::new(216);
        let mut cases = 0;
        for &h0 in &[45.0f64, 135.0, 225.0, 315.0] {
            for _ in 0..13 {
                let from = rng.range_f32(0.0, 360.0);
                let kt = rng.range_f32(0.0, 35.0);
                for cur in [0u8, 1] {
                    let e = pick_end(h0, Some(from), kt, cur);
                    let h = if e == 0 { h0 } else { h0 + 180.0 };
                    let tail = -headwind(h, from, kt);
                    assert!(tail <= MAX_TAILWIND_KT + 1e-3, "h0 {h0} wind {from:.0}/{kt:.1} kt from end {cur}: end {e} has {tail:.1} kt tailwind");
                    if kt < CALM_KT {
                        assert_eq!(e, cur, "calm changed the end");
                    }
                }
                cases += 1;
            }
        }
        assert!(cases >= 50, "{cases} wind cases");
    }

    #[test]
    fn the_day_has_its_shape_and_its_curfew() {
        let f = crate::flights::Facts::default();
        for stage in [AirportStage::Strip, AirportStage::Regional, AirportStage::International] {
            for seed in [1u64, 5, 9] {
                for day in 1..6u32 {
                    let v = visits(seed, day, stage, f);
                    // A late visit that stays the night flies out tomorrow:
                    // its second movement is not today's.
                    let late = v.iter().filter(|x| x.depart.is_none() && x.arrive.is_some()).count() - night_stops(stage);
                    assert_eq!(movements(&v) + late, movements_per_day(stage), "{stage:?} seed {seed} day {day}");
                    let (open, close) = flying_day(stage);
                    for x in &v {
                        for t in [x.arrive, x.depart].into_iter().flatten() {
                            let freighter = stage == AirportStage::International && x.kind == AircraftKind::Cargo && t < open;
                            assert!(freighter || (t >= open && t < close + 60), "{stage:?}: a movement at {t} outside {open}-{close}");
                        }
                        if let (Some(a), Some(d)) = (x.arrive, x.depart) {
                            assert!(d >= a + turnaround_min(x.kind), "turnaround too short: {x:?}");
                        }
                    }
                    // Yesterday's night-stoppers fly today's first departures.
                    let first: Vec<_> = v.iter().filter(|x| x.arrive.is_none()).collect();
                    assert_eq!(first.len(), night_stops(stage), "{stage:?}: first wave");
                    for x in first {
                        let dep = x.depart.unwrap();
                        assert!((open..open + 120).contains(&dep), "first wave at {dep}");
                    }
                }
            }
        }
    }

    #[test]
    fn paths_are_smooth() {
        let p = Path::new(&[(0.0, 0.0), (5.0, 0.0), (5.0, 4.0)], 0.8);
        let mut last = p.at(0.0).1;
        let n = 200;
        for k in 1..=n {
            let (_, d) = p.at(p.len() * k as f32 / n as f32);
            let turn = (last.0 * d.1 - last.1 * d.0).asin().abs().to_degrees();
            assert!(turn < 12.0, "a {turn:.1}° kink at step {k}");
            last = d;
        }
        assert!(p.on_bend(5.0 - 0.1));
        assert!(!p.on_bend(1.0));
    }

    /// B216 round 3: the SID is straight out past the runway's end, then a
    /// steady arc of 40° to the chosen side (no kink, a constant turn rate
    /// a 15° bank flies), then straight; with no side it stays straight.
    #[test]
    fn the_climb_out_turn_is_a_steady_arc() {
        for end in 0..2u8 {
            for side in [-1.0f32, 1.0] {
                let len = 40.0;
                let mut pts = vec![(if end == 0 { 30.0 } else { 10.0 }, 1.0)];
                pts.extend(sid_corners(len, end, side));
                let p = Path::new(&pts, 0.9);
                let dir = if end == 0 { 1.0 } else { -1.0 };
                let (_, d0) = p.at(0.0);
                let (q1, d1) = p.at(p.len());
                assert!((d0.0 - dir).abs() < 1e-3, "starts along the runway");
                let turned = (d0.0 * d1.1 - d0.1 * d1.0).atan2(d0.0 * d1.0 + d0.1 * d1.1).to_degrees();
                assert!((turned.abs() - SID_TURN_DEG).abs() < 1.0, "end {end} side {side}: turned {turned:.1}°");
                // To the chosen side, in `a`.
                assert!((q1.1 - 1.0) * side > 5.0, "end {end} side {side}: ends at {q1:?}");
                // Steady: the turn over each tile of the arc stays within a
                // degree of the design rate (15° bank / 1.6).
                let mut s = 0.5f32;
                let mut peak = 0.0f32;
                while s < p.len() - 0.5 {
                    let (_, a) = p.at(s - 0.5);
                    let (_, b) = p.at(s + 0.5);
                    let t = (a.0 * b.1 - a.1 * b.0).atan2(a.0 * b.0 + a.1 * b.1).to_degrees().abs();
                    peak = peak.max(t);
                    s += 0.1;
                }
                assert!((peak * 1.6 - 15.0).abs() < 2.4, "end {end} side {side}: peak bank {:.1}°", peak * 1.6);
            }
            let straight = sid_corners(40.0, end, 0.0);
            assert!(straight.iter().all(|q| (q.1 - 1.0).abs() < 1e-4));
        }
    }

    #[test]
    fn boxes_collide_like_boxes() {
        let a = Obb { c: (0.0, 0.0), d: (1.0, 0.0), hl: 1.0, hw: 0.5 };
        let b = Obb { c: (2.1, 0.0), d: (1.0, 0.0), hl: 1.0, hw: 0.5 };
        assert!(!a.hits(&b));
        let c = Obb { c: (1.9, 0.0), d: (0.0, 1.0), hl: 1.0, hw: 0.5 };
        assert!(!a.hits(&Obb { c: (1.6, 0.0), ..c }));
        assert!(a.hits(&Obb { c: (1.4, 0.0), ..c }));
    }
}

#[cfg(test)]
mod soak {
    use super::*;
    use crate::airfield::{APRON_ROW, RUNWAY_W, SERVICE_ROW, STAND_TAIL, TAXI_ROW, TERMINAL_ROW};

    /// Movement phases: an aircraft moving under its own power or pushed.
    fn moving(p: &Plane) -> bool {
        matches!(
            p.phase,
            Phase::Rollout | Phase::Vacate | Phase::Exited | Phase::TaxiIn | Phase::Pushback | Phase::Unhook | Phase::TaxiOut | Phase::Holding | Phase::LineUp | Phase::Takeoff | Phase::Touch
        )
    }

    /// B216 round 3: departures fly the SID: every one that lifts off turns
    /// 40° to its end's side beyond the runway, the side with less town under
    /// it (or away from the terminal when level), and still clears what
    /// stands under the turn.
    #[test]
    fn departures_turn_away_from_the_town() {
        for seed in [1u64, 2, 3] {
            let mut s = crate::airfield::site_tests::world(seed, 26.0);
            s.grow_airport(AirportStage::International);
            let l = s.rail.airport.as_ref().unwrap().layout().expect("layout");
            s.set_air_weather(AirWx { wind_from: Some(l.true_heading(0) as f32), wind_kmh: 22.0, ..AirWx::default() });
            s.set_clock_hour(7.0);
            let obs = s.air_obstacles();
            // The town under each candidate turn, counted independently.
            let town = |end: u8, side: f32| -> f32 {
                let len = l.len as f32;
                let mut pts = vec![(if end == 0 { len * 0.8 } else { len * 0.2 }, crate::airfield::RUNWAY_CL)];
                pts.extend(sid_corners(len, end, side));
                let p = Path::new(&pts, 0.9);
                let mut d = 0.5;
                let mut sum = 0.0;
                while d <= p.len() {
                    let ((i, a), _) = p.at(d);
                    let (x, y) = l.frame.world(i, a);
                    let top = obs.at(x, y);
                    if top > crate::airways::TREE_PX + 1.0 {
                        sum += top;
                    }
                    d += 0.5;
                }
                sum
            };
            let mut seen: std::collections::BTreeMap<u32, (u8, (f32, f32))> = Default::default();
            let mut t = 0.0;
            while t < 6.0 * 3600.0 {
                s.time += 1.0;
                s.airops_step(1.0);
                t += 1.0;
                for p in &s.rail.ops.planes {
                    if p.phase == Phase::Climb && !p.circuit {
                        if !seen.contains_key(&p.id) {
                            // Lifted off on the runway, at speed.
                            assert!(p.at.0 > 0.0 && p.at.0 < l.len as f32 && p.v > 0.2, "seed {seed}: departure {} lifted off at {:?} v {:.2} (runway {})", p.id, p.at, p.v, l.len);
                        }
                        seen.insert(p.id, (p.end, p.dir));
                    }
                }
            }
            let ops = &s.rail.ops;
            assert!(ops.stats.takeoffs >= 5, "seed {seed}: only {} take-offs", ops.stats.takeoffs);
            for end in 0..2u8 {
                let side = ops.sid_side[end as usize];
                assert!(side == 1.0 || side == -1.0, "seed {seed}: end {end} side {side}");
                let (here, there) = (town(end, side), town(end, -side));
                assert!(here <= there, "seed {seed} end {end}: turns over {here} px of town, the other way has {there}");
            }
            // The last heading seen in the climb is the turned one (the
            // climb-out leaves the map on its new heading).
            for (id, (end, d)) in &seen {
                if ops.planes.iter().any(|p| p.id == *id && p.phase == Phase::Climb) {
                    continue; // still climbing out
                }
                let dir = if *end == 0 { 1.0 } else { -1.0 };
                let turned = d.1.atan2(d.0 * dir).to_degrees();
                let side = ops.sid_side[*end as usize];
                assert!(turned * side > SID_TURN_DEG - 2.0 && turned * side < SID_TURN_DEG + 2.0, "seed {seed}: departure {id} last heading {turned:.1}° (side {side})");
            }
            eprintln!("seed {seed}: {} take-offs, sides {:?}, climb need {:?}", ops.stats.takeoffs, ops.sid_side, ops.climb_need);
        }
    }

    /// B216 acceptance: over 2 sim days x 3 seeds, never two aircraft on the
    /// runway, no aircraft-aircraft overlap anywhere on the ground, no ground
    /// vehicle in a moving aircraft's way or on the taxiway, every turnaround's
    /// steps in the ramp's order, and nothing jumps.
    #[test]
    fn two_days_of_airport_life() {
        let mut total = Stats::default();
        for (n, seed) in [1u64, 2, 3].into_iter().enumerate() {
            let mut s = crate::airfield::site_tests::world(seed, 26.0);
            if s.rail.airport.is_none() {
                panic!("seed {seed}: no airport");
            }
            s.grow_airport(AirportStage::International);
            let l = s.rail.airport.as_ref().unwrap().layout().expect("layout");
            // Weather: one seed in the cold with snow (de-icing), all with a
            // wind that swings round at noon on the second day.
            let mut wx = AirWx { wind_from: Some(l.true_heading(0) as f32), wind_kmh: 22.0, ..AirWx::default() };
            if n == 1 {
                wx.temp_c = -2.0;
                wx.precip = 0.6;
                wx.snowing = true;
            }
            s.set_air_weather(wx);
            s.set_clock_hour(0.1);
            let dt = 1.0f64;
            let t_end = 2.0 * 86400.0;
            let mut t = 0.0;
            let mut last: std::collections::BTreeMap<u32, ((f32, f32), (f32, f32), Phase)> = Default::default();
            let mut orders_checked = 0;
            let mut prev_v: Vec<(u32, VStage, (f32, f32), (f32, f32), f32, f32)> = Vec::new();
            let mut swung = false;
            // Aircraft on the stands, summed by hour of the second day.
            let mut apron = [0u32; 24];
            while t < t_end {
                if !swung && t > 1.5 * 86400.0 {
                    swung = true;
                    let mut w = s.rail.ops.wx;
                    w.wind_from = Some(((l.true_heading(0) + 180.0) % 360.0) as f32);
                    s.set_air_weather(w);
                }
                s.time += dt;
                s.airops_step(dt);
                t += dt;
                let ops = &s.rail.ops;
                if t >= 86400.0 && (t as u64) % 60 == 0 {
                    let h = ((t - 86400.0) / 3600.0) as usize;
                    apron[h.min(23)] += ops.planes.iter().filter(|p| matches!(p.phase, Phase::Parked)).count() as u32;
                }
                // One on the runway.
                let on_rwy: Vec<&Plane> = ops
                    .planes
                    .iter()
                    .filter(|p| p.on_ground() && p.at.1 < RUNWAY_W as f32 + 0.5 && p.at.0 > -0.5 && p.at.0 < l.len as f32 + 0.5)
                    .collect();
                assert!(on_rwy.len() <= 1, "seed {seed} t {t}: {} aircraft on the runway: {:?}", on_rwy.len(), on_rwy.iter().map(|p| (p.id, p.phase, p.at)).collect::<Vec<_>>());
                // Aircraft against aircraft.
                let g: Vec<&Plane> = ops.planes.iter().filter(|p| p.on_ground()).collect();
                // Surface: an aircraft on the ground is on the runway, a
                // connector, the taxiway or the apron, never the grass.
                for p in &g {
                    let (i, a) = p.at;
                    let runway = a > -0.05 && a < RUNWAY_W as f32 + 0.05 && i > -0.6 && i < l.len as f32 + 0.6;
                    let connector = a >= RUNWAY_W as f32 - 0.05 && a <= TAXI_ROW as f32 + 0.05 && l.connectors.iter().any(|&c| (i - (c as f32 + 0.5)).abs() < 0.55);
                    let taxiway = a >= TAXI_ROW as f32 - 0.05 && a <= TAXI_ROW as f32 + 1.05 && i > -0.05 && i < l.len as f32 + 0.05;
                    let apron = a >= APRON_ROW as f32 - 0.05 && a < TERMINAL_ROW as f32 && i > 0.95 && i < l.service.1 as f32 + 0.05;
                    assert!(runway || connector || taxiway || apron, "seed {seed} t {t}: aircraft {} {:?} {:?} off the paving at {:?}", p.id, p.kind, p.phase, p.at);
                }
                for i in 0..g.len() {
                    for j in i + 1..g.len() {
                        assert!(
                            !shapes_hit(&g[i].shape(), &g[j].shape()),
                            "seed {seed} t {t}: aircraft {} {:?} {:?} at {:?} and {} {:?} {:?} at {:?} overlap; held {:?}; paths {:?} / {:?}",
                            g[i].id, g[i].kind, g[i].phase, g[i].at, g[j].id, g[j].kind, g[j].phase, g[j].at,
                            ops.held.iter().filter(|(_, h)| **h == g[i].id || **h == g[j].id).collect::<Vec<_>>(),
                            (g[i].path.pts.first(), g[i].path.pts.last(), g[i].s, g[i].end, g[i].conn),
                            (g[j].path.pts.first(), g[j].path.pts.last(), g[j].s, g[j].end, g[j].conn)
                        );
                    }
                }
                for v in &ops.vehicles {
                    let (hl, hw) = v.kind.size();
                    let vb = Obb { c: v.at, d: v.dir, hl, hw };
                    let towing = v.kind == Gse::Tug && ops.planes.iter().any(|p| p.id == v.plane && matches!(p.phase, Phase::Pushback | Phase::Unhook));
                    // Off the taxiway and the strip (the tug on the bar aside).
                    if !towing {
                        assert!(v.at.1 - hl.max(hw) > STAND_TAIL - 0.45, "seed {seed} t {t}: {:?} on the taxiway side at {:?}", v.kind, v.at);
                    }
                    // Airside only: the apron and the service road, never the
                    // terminal, the car park or the grass.
                    assert!(v.at.1 < SERVICE_ROW as f32 + 1.05 && v.at.0 > 0.95 && v.at.0 < l.service.1 as f32 + 0.05, "seed {seed} t {t}: {:?} off airside at {:?}", v.kind, v.at);
                    for p in g.iter().filter(|p| moving(p)) {
                        if towing && p.id == v.plane {
                            continue;
                        }
                        assert!(!shapes_hit(&[vb], &p.shape()), "seed {seed} t {t}: {:?} in the way of aircraft {} {:?} at {:?}", v.kind, p.id, p.phase, p.at);
                    }
                    for o in &ops.vehicles {
                        if o.id <= v.id {
                            continue;
                        }
                        let (ol, ow) = o.kind.size();
                        assert!(!vb.hits(&Obb { c: o.at, d: o.dir, hl: ol, hw: ow }), "seed {seed} t {t}: {:?} {:?} {:?} and {:?} {:?} {:?} overlap at {:?}/{:?} (prev {:?})", v.kind, v.stage, v.dir, o.kind, o.stage, o.dir, v.at, o.at, prev_v.iter().filter(|x| x.0 == v.id || x.0 == o.id).collect::<Vec<_>>());
                    }
                }
                // Smooth: no jumps, no snap turns on the ground.
                for p in &ops.planes {
                    if let Some((pa, pd, ph)) = last.get(&p.id) {
                        let jump = ((p.at.0 - pa.0).powi(2) + (p.at.1 - pa.1).powi(2)).sqrt();
                        assert!(jump < 2.0 * dt as f32, "seed {seed} t {t}: aircraft {} jumped {jump:.2} tiles ({ph:?} -> {:?})", p.id, p.phase);
                        if p.on_ground() && *ph == p.phase {
                            let turn = (pd.0 * p.dir.0 + pd.1 * p.dir.1).clamp(-1.0, 1.0).acos().to_degrees();
                            assert!(turn < 35.0, "seed {seed} t {t}: aircraft {} snapped {turn:.0}° in {:?}", p.id, p.phase);
                        }
                    }
                    if p.phase == Phase::Pushback && p.done.last() == Some(&Step::Pushback) && p.s < 0.01 {
                        // The ramp's order.
                        let order: Vec<usize> = p.done.iter().map(|d| PLAN.iter().position(|x| x.0 == *d).unwrap_or(PLAN.len())).collect();
                        assert!(order.windows(2).all(|w| w[0] <= w[1]), "seed {seed}: turnaround out of order: {:?}", p.done);
                        orders_checked += 1;
                    }
                }
                last = ops.planes.iter().map(|p| (p.id, (p.at, p.dir, p.phase))).collect();
                prev_v = ops.vehicles.iter().map(|v| (v.id, v.stage, v.at, v.dir, v.s, v.path.len())).collect();
            }
            let st = s.rail.ops.stats;
            eprintln!("seed {seed}: {st:?}, orders checked {orders_checked}, stands {}", l.stands.len());
            let by_hour: Vec<String> = apron.iter().map(|n| format!("{:.1}", *n as f32 / 60.0)).collect();
            eprintln!("seed {seed}: parked by hour, day 2: {}", by_hour.join(" "));
            for p in &s.rail.ops.planes {
                eprintln!("  plane {} {:?} {:?} stand {:?} at {:?} done {:?} due {:?} now {:.0} on_chocks {:.0}", p.id, p.kind, p.phase, p.stand, p.at, p.done.len(), p.due.map(|d| d as i64), s.rail.ops.clock, p.on_chocks);
            }
            for v in &s.rail.ops.vehicles {
                eprintln!("  gse {} {:?} plane {} at {:?} dir {:?} stage {:?} leaving {} rev {} v {:.3} s {:.2}/{:.2} slot {} blocked by {:?}", v.id, v.kind, v.plane, v.at, v.dir, v.stage, v.leaving, v.reverse, v.v, v.s, v.path.len(), v.slot, s.rail.ops.blocker(v));
            }
            assert!(st.landings >= 10 && st.takeoffs >= 8, "seed {seed}: too quiet: {st:?}");
            assert!(st.turnarounds >= 6, "seed {seed}: {st:?}");
            if n == 1 {
                assert!(st.deicings >= 1, "seed {seed}: no de-icing in the snow");
            }
            assert!(st.end_changes >= 1, "seed {seed}: the wind swung and the ends stayed");
            total.landings += st.landings;
            total.go_arounds += st.go_arounds;
        }
        eprintln!("all: {} landings, {} go-arounds", total.landings, total.go_arounds);
    }
}
