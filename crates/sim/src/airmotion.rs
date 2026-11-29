//! B126 round 2 (D208): how an aircraft moves, for the renderer.
//!
//! the owner: "they need to have their own models and animation correction as well".
//! The sim already says *where* an aircraft is (its route and how far along it
//! it is). This module says *how* it flies there, as one [`Attitude`] per
//! aircraft per frame:
//!
//! * **A smooth path.** Routes are tile lists with square corners. The drawn
//!   position is the route filtered along its own length (a triangular window,
//!   half a tile on the ground, a few tiles in the air), so a taxiing aeroplane
//!   follows a fillet and a turning one flies an arc. The heading is that
//!   curve's tangent, the bank its curvature at the speed flown.
//! * **A real speed profile** ([`speed`]): taxi at taxi speed (slower again in
//!   a turn), accelerate down the runway, fly at the kind's air speed,
//!   decelerate on the landing roll.
//! * **A real height profile** ([`lift_px`]): ground roll, rotation, a climb at
//!   the kind's gradient (steepened where the ground ahead needs it); a level
//!   approach, the glide path and a flare to a soft touchdown.
//! * **The configuration**: pitch (rotation, climb, approach attitude, flare,
//!   de-rotation), gear (retracting after take-off, down well before the
//!   threshold; fixed on the light aircraft), flaps (take-off and landing
//!   settings), landing lights, reversers on the roll, and the seconds since
//!   touchdown (tyre smoke).
//!
//! The airport engine (B216 `airops`, lane/airport) has its own paths with
//! rounded corners, a pitch and a height for every aircraft; it fills the same
//! [`Attitude`] from its `Plane` (see [`Attitude::from_parts`]) so both draw
//! through one renderer. Nothing here is saved: movers never were.
//!
//! Distances are tiles, heights are pixels of lift (the aircraft art's scale:
//! the shadow and the model read the same number).

use crate::flights::AircraftKind;
use crate::rail::Mover;

/// Modes a mover's `mode` byte takes for an aircraft.
pub mod mode {
    /// Taxi out and take off (marks: threshold distance, runway length).
    pub const DEPART: u8 = 0;
    /// Land and taxi in (marks: threshold distance, runway length).
    pub const ARRIVE: u8 = 1;
    /// A club circuit (marks: lift-off, touchdown).
    pub const CIRCUIT: u8 = 2;
    /// Field, water and beach work (the B126 profiles in `flights::lift`).
    pub const WORK: u8 = 3;
    /// A helicopter sortie to a spot and away (marks: the spot, its height).
    pub const SORTIE: u8 = 4;
    /// A slow crossing at a steady height (an airship).
    pub const CROSSING: u8 = 5;
    /// A helicopter orbiting a spot (police, news): the route is a loop.
    pub const ORBIT: u8 = 6;
}

/// How an aircraft is flying this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Attitude {
    /// The drawn position (tiles, the smoothed path).
    pub x: f32,
    pub y: f32,
    /// Unit heading in tile space.
    pub heading: (f32, f32),
    /// Height above the ground, px.
    pub lift: f32,
    /// Nose-up pitch, degrees (negative: a helicopter's nose-down cruise).
    pub pitch: f32,
    /// Bank, degrees, right wing down positive.
    pub bank: f32,
    /// 0 gear up .. 1 down and locked.
    pub gear: f32,
    /// 0 clean .. 1 landing flap.
    pub flaps: f32,
    /// On the ground (wheels, floats or skids).
    pub ground: bool,
    /// Tiles a second.
    pub speed: f32,
    /// Seconds since touchdown on a landing roll (negative: none).
    pub since_touch: f32,
    /// Reversers deployed (jets, turboprops on the landing roll).
    pub reverse: bool,
    /// Landing lights on (low on the approach, on the runway).
    pub landing_lights: bool,
    /// 0..1: how much of the aircraft is visible (it climbs out of sight at
    /// the end of a departure and comes out of it on an arrival).
    pub fade: f32,
}

impl Default for Attitude {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            heading: (1.0, 0.0),
            lift: 0.0,
            pitch: 0.0,
            bank: 0.0,
            gear: 1.0,
            flaps: 0.0,
            ground: true,
            speed: 0.0,
            since_touch: -1.0,
            reverse: false,
            landing_lights: false,
            fade: 1.0,
        }
    }
}

impl Attitude {
    /// The attitude of an aircraft whose motion is known by another engine
    /// (B216 `airops::Plane`: `at`, `dir`, `height`, `pitch`, phase flags).
    /// Bank is passed in from the path's curvature at the plane's speed
    /// ([`bank_for`]).
    #[allow(clippy::too_many_arguments)]
    pub fn from_parts(
        kind: AircraftKind,
        at: (f32, f32),
        dir: (f32, f32),
        lift: f32,
        pitch: f32,
        bank: f32,
        on_ground: bool,
        since_touch: f32,
    ) -> Self {
        let gear = if fixed_gear(kind) || on_ground { 1.0 } else { ((140.0 - lift) / 30.0).clamp(0.0, 1.0) };
        Self {
            x: at.0,
            y: at.1,
            heading: norm(dir),
            lift,
            pitch,
            bank: if on_ground { 0.0 } else { bank },
            gear,
            flaps: if lift < 150.0 && !on_ground { 1.0 } else { 0.0 },
            ground: on_ground,
            speed: 0.0,
            since_touch,
            reverse: on_ground && (0.0..6.0).contains(&since_touch) && reversers(kind),
            landing_lights: lift < 160.0 && (!on_ground || since_touch >= 0.0),
            fade: 1.0,
        }
    }
}

// ------------------------------------------------------------------ the kinds

/// Light aircraft and helicopters keep their wheels (or skids, or floats) down.
pub fn fixed_gear(k: AircraftKind) -> bool {
    matches!(
        k,
        AircraftKind::Cessna
            | AircraftKind::CropDuster
            | AircraftKind::Banner
            | AircraftKind::Seaplane
            | AircraftKind::Helicopter
            | AircraftKind::Military
            | AircraftKind::Airship
            | AircraftKind::Propliner
    )
}

/// Does it reverse thrust on the landing roll?
pub fn reversers(k: AircraftKind) -> bool {
    matches!(
        k,
        AircraftKind::Narrow
            | AircraftKind::Wide
            | AircraftKind::RegionalJet
            | AircraftKind::Cargo
            | AircraftKind::Private
            | AircraftKind::Turboprop
    )
}

/// Rotorcraft: no runway, they tilt to fly.
pub fn rotorcraft(k: AircraftKind) -> bool {
    matches!(k, AircraftKind::Helicopter | AircraftKind::Military)
}

/// The share of the runway a take-off rolls before it lifts off (real
/// figures: ~1,800 m of a 3,000 m runway for a narrow-body; a light single
/// lifts off in a few hundred metres). The same figures as B216 `roll_share`.
pub fn takeoff_share(k: AircraftKind) -> f32 {
    match k {
        AircraftKind::Wide | AircraftKind::Cargo => 0.65,
        AircraftKind::Narrow | AircraftKind::RegionalJet | AircraftKind::Propliner => 0.58,
        AircraftKind::Turboprop | AircraftKind::Private => 0.45,
        _ => 0.22,
    }
}

/// Climb gradient after lift-off, px of lift a tile flown. Jets climb steeply,
/// a light single less so.
pub fn climb_gradient(k: AircraftKind) -> f32 {
    match k {
        AircraftKind::Narrow | AircraftKind::RegionalJet | AircraftKind::Private => 10.0,
        AircraftKind::Wide | AircraftKind::Cargo => 8.0,
        AircraftKind::Turboprop | AircraftKind::Propliner => 8.0,
        _ => 7.0,
    }
}

/// The glide path, px a tile (the same for every kind: a 3° approach drawn at
/// the compressed scale reads as a steady descent).
pub const GLIDE: f32 = 6.0;
/// The flare: the last stretch before touchdown where the sink is checked.
pub const FLARE_TILES: f32 = 1.4;
/// How high a departure climbs before it is out of sight, and an arrival
/// appears from, px.
pub const TOP: f32 = 240.0;
/// A club circuit's height, px.
pub const CIRCUIT_ALT: f32 = 90.0;
/// The tiles of climb-out (or approach) past the threshold an airport route
/// carries (see `Sim::runway_route`).
pub const EXT_TILES: i32 = 28;

/// Rotation (nose-up on the take-off roll) and the attitudes flown, degrees.
fn rotate_deg(k: AircraftKind) -> f32 {
    match k {
        AircraftKind::Wide | AircraftKind::Cargo => 8.0,
        AircraftKind::Narrow | AircraftKind::RegionalJet | AircraftKind::Private => 9.0,
        _ => 7.0,
    }
}

fn approach_deg(k: AircraftKind) -> f32 {
    match k {
        AircraftKind::Turboprop | AircraftKind::Propliner => 1.0,
        AircraftKind::Cessna | AircraftKind::CropDuster | AircraftKind::Banner | AircraftKind::Seaplane => 2.0,
        _ => 2.5,
    }
}

// ------------------------------------------------------------------ marks

/// Two distances along the route (tiles, quarter-tile precision), packed into
/// the mover's `phase` (which a travelling mover otherwise leaves at 0). Movers
/// are never saved, so the packing is free to change.
pub fn pack_marks(a: f32, b: f32) -> f32 {
    let q = |v: f32| ((v.max(0.0) * 4.0).round() as u32).min(4095);
    (q(a) + q(b) * 4096) as f32
}

pub fn marks(phase: f32) -> (f32, f32) {
    let p = phase.max(0.0) as u32;
    ((p % 4096) as f32 / 4.0, (p / 4096) as f32 / 4.0)
}

/// Lift-off and touchdown distances on this mover's route (`None` for one
/// that never uses a runway that way).
pub fn runway_marks(m: &Mover) -> (Option<f32>, Option<f32>) {
    let k = AircraftKind::from_code(m.set);
    let len = m.route_len();
    let (a, b) = marks(m.phase);
    match m.mode {
        mode::DEPART => {
            // Runway from `len - a - n` (the far end) to `len - a` (the
            // threshold the climb-out leaves over).
            let start = len - a - b;
            (Some(start + takeoff_share(k) * b), None)
        }
        mode::ARRIVE => (None, Some(a + 0.8)),
        mode::CIRCUIT => (Some(a), Some(b)),
        _ => (None, None),
    }
}

/// When an arrival reaches the gate it turns round and leaves as the next
/// departure on the reversed route: its marks stay (threshold distance and
/// runway length are the same numbers seen from the other end).
pub fn reverse_marks(m: &Mover) -> f32 {
    m.phase
}

// ------------------------------------------------------------------ profiles

/// Cubic flare: from the glide path (slope `g`, height `g*f` at `d = f`) to
/// the runway with no sink at `d = 0`.
fn flare(d: f32, g: f32, f: f32) -> f32 {
    if d >= f {
        return g * d;
    }
    let t = (d / f).max(0.0);
    g * f * (2.0 * t * t - t * t * t)
}

/// Climb from lift-off: a short rounding (the rotation) then the gradient.
fn climb(d: f32, g: f32) -> f32 {
    let r = 1.2;
    if d <= 0.0 {
        0.0
    } else if d < r {
        g * d * d / (2.0 * r)
    } else {
        g * (d - r * 0.5)
    }
}

/// Smooth minimum (no kink where a climb levels off).
fn smin(a: f32, b: f32, k: f32) -> f32 {
    let h = (0.5 + 0.5 * (b - a) / k).clamp(0.0, 1.0);
    b + (a - b) * h - k * h * (1.0 - h)
}

/// The cruise height and climb gradient a route was planned with, from the
/// mover's `line` byte (0 = the kind's defaults).
fn planned(m: &Mover, k: AircraftKind) -> (f32, f32) {
    let g = climb_gradient(k);
    // A departure's `line` byte is the extra gradient it was planned with
    // (1.5 px/tile a step, where the ground ahead needs it); a circuit's is
    // its height.
    if !matches!(m.mode, mode::DEPART | mode::ARRIVE) || m.line == 0 {
        return (TOP, g);
    }
    (TOP, g + (m.line & 0x0f) as f32 * 1.5)
}

/// Height above the ground at distance `s` along the route, px.
pub fn lift_at(m: &Mover, s: f32) -> f32 {
    let k = AircraftKind::from_code(m.set);
    let len = m.route_len();
    let (_, grad) = planned(m, k);
    match m.mode {
        mode::DEPART => {
            let (lo, _) = runway_marks_at(m);
            let d = s - lo.unwrap_or(len);
            smin(climb(d, grad), TOP, 24.0).max(0.0)
        }
        mode::ARRIVE => {
            let (_, td) = runway_marks_at(m);
            let d = td.unwrap_or(0.0) - s;
            // A steeper approach where the ground under it needs one (the
            // planner's extra steps, a third of the climb's).
            let glide = GLIDE + (grad - climb_gradient(k)) / 3.0;
            if d <= 0.0 {
                0.0
            } else {
                smin(flare(d, glide, FLARE_TILES), TOP, 24.0).max(0.0)
            }
        }
        mode::CIRCUIT => {
            let (a, b) = marks(m.phase);
            if s <= a || s >= b {
                return 0.0;
            }
            let up = climb(s - a, grad);
            let down = flare(b - s, GLIDE, FLARE_TILES);
            // The planner's circuit height over the town (`line`, 4 px a step).
            let alt = CIRCUIT_ALT.max(m.line as f32 * 4.0);
            smin(smin(up, down, 16.0), alt, 16.0).max(0.0)
        }
        mode::SORTIE => {
            let (spot, roof) = marks(m.phase);
            let roof = roof * 4.0;
            // The planner's cruise height over the town (`line`, 4 px a step).
            let cruise = (roof + 70.0).max(120.0).max(m.line as f32 * 4.0);
            let d = (s - spot).abs();
            // Down over the last four tiles to the roof (or the ground), and
            // up again the same way.
            let t = (d / 4.0).clamp(0.0, 1.0);
            let e = t * t * (3.0 - 2.0 * t);
            roof + (cruise - roof) * e
        }
        mode::CROSSING => 150.0f32.max(m.line as f32 * 4.0) + 6.0 * (s * 0.21).sin(),
        mode::ORBIT => 110.0f32.max(m.line as f32 * 4.0) + 4.0 * (s * 0.37).sin(),
        _ => {
            // Field, water and beach work, never lower than the planner's
            // floor over the trees and hills it crosses (`line`, 4 px a step;
            // B126 r2). The floor is reached at four times the profile's own
            // rate, so a floatplane still runs on the water and lifts off.
            let p = crate::flights::lift(m.mode, m.set & 0x0f, s, len) as f32;
            let floor = m.line as f32 * 4.0;
            p.max(floor.min(p * 4.0))
        }
    }
}

fn runway_marks_at(m: &Mover) -> (Option<f32>, Option<f32>) {
    runway_marks(m)
}

/// The integer lift the sim stores on the mover (the damage box and the old
/// readers use it).
pub fn lift_px(m: &Mover) -> i32 {
    lift_at(m, m.travelled).round() as i32
}

/// Tiles a second at distance `s` along the route.
pub fn speed(m: &Mover, s: f32) -> f32 {
    let k = AircraftKind::from_code(m.set);
    let air = k.speed();
    // Taxi: ~20 kt on the straight, ~10 kt in a turn (B216 brief figures),
    // drawn as a slow roll next to the take-off.
    let taxi = 0.9;
    let turn = 0.55;
    let on_bend = |s: f32| -> bool {
        let (_, a) = m.pose_at(s - 0.7);
        let (_, b) = m.pose_at(s + 0.7);
        (a.0 - b.0).abs() + (a.1 - b.1).abs() > 0.5
    };
    match m.mode {
        mode::DEPART | mode::CIRCUIT => {
            let (lo, td) = runway_marks(m);
            let lo = lo.unwrap_or(0.0);
            let len = m.route_len();
            // The take-off roll starts where the runway does.
            let (a, b) = marks(m.phase);
            let roll0 = if m.mode == mode::DEPART { len - a - b } else { lo - takeoff_share(k) * runway_len_of(m) };
            if s < roll0 {
                return if on_bend(s) { turn } else { taxi };
            }
            if s < lo {
                // Accelerating: v grows with the square root of the distance.
                let f = ((s - roll0) / (lo - roll0).max(0.5)).clamp(0.0, 1.0);
                return taxi + (air - taxi) * f.sqrt();
            }
            if let Some(td) = td {
                if s >= td {
                    return rollout(s - td, air, taxi, runway_len_of(m)).max(if on_bend(s) { turn } else { 0.0 });
                }
            }
            air
        }
        mode::ARRIVE => {
            let (_, td) = runway_marks(m);
            let td = td.unwrap_or(0.0);
            if s < td {
                return air;
            }
            let v = rollout(s - td, air, taxi, runway_len_of(m));
            if v <= taxi + 0.01 && on_bend(s) {
                turn
            } else {
                v
            }
        }
        mode::SORTIE => {
            let (spot, _) = marks(m.phase);
            let d = (s - spot).abs();
            // Slows into the hover, speeds away.
            0.6 + (air - 0.6) * (d / 5.0).clamp(0.0, 1.0)
        }
        mode::CROSSING => air,
        mode::ORBIT => air,
        _ => air,
    }
}

fn runway_len_of(m: &Mover) -> f32 {
    match m.mode {
        mode::DEPART | mode::ARRIVE => marks(m.phase).1,
        // A circuit carries its runway length in the high bits of `cars`
        // (the low two are the air era).
        _ => ((m.cars >> 2) as f32).max(4.0),
    }
}

/// Decelerating on the landing roll to taxi speed by ~70 % of the runway.
fn rollout(d: f32, air: f32, taxi: f32, n: f32) -> f32 {
    let stop = (n * 0.7).max(2.0);
    let f = (d / stop).clamp(0.0, 1.0);
    taxi + (air - taxi) * (1.0 - f).sqrt()
}

// ------------------------------------------------------------------ the path

/// The drawn path: the route filtered along its own length with a triangular
/// window of half-width `w` tiles (clamped at the route's ends).
pub fn smooth_at(m: &Mover, s: f32, w: f32) -> (f32, f32) {
    if w <= 0.01 {
        return m.pose_at(s).0;
    }
    let len = m.route_len();
    const N: i32 = 6;
    let (mut x, mut y, mut wt) = (0.0f32, 0.0f32, 0.0f32);
    for i in -N..=N {
        let u = i as f32 / N as f32;
        let k = 1.0 - u.abs() + 0.15;
        let (p, _) = m.pose_at((s + u * w).clamp(0.0, len));
        x += p.0 * k;
        y += p.1 * k;
        wt += k;
    }
    (x / wt, y / wt)
}

/// The filter's half-width at a height: tight fillets on the ground, wide arcs
/// in the air.
pub fn window_for(lift: f32, k: AircraftKind) -> f32 {
    let air = if rotorcraft(k) { 1.6 } else { 2.6 };
    0.45 + (air - 0.45) * (lift / 40.0).clamp(0.0, 1.0)
}

/// Bank for a turn of curvature `kappa` (radians a tile) at `v` tiles a
/// second: the coordinated-turn angle `atan(v^2 kappa / g)` with `g` at the
/// compressed scale, capped at 30° (airliners keep to 25-30°).
pub fn bank_for(kappa: f32, v: f32) -> f32 {
    // g in tiles/s^2 at the drawn scale: tuned so a 3-tile-radius turn at an
    // airliner's 4 tiles/s banks ~25°.
    const G: f32 = 11.0;
    (v * v * kappa / G).atan().to_degrees().clamp(-30.0, 30.0)
}

fn norm(d: (f32, f32)) -> (f32, f32) {
    let n = (d.0 * d.0 + d.1 * d.1).sqrt();
    if n < 1e-5 {
        (1.0, 0.0)
    } else {
        (d.0 / n, d.1 / n)
    }
}

fn cross(a: (f32, f32), b: (f32, f32)) -> f32 {
    a.0 * b.1 - a.1 * b.0
}

/// Everything the renderer needs about one aircraft mover this frame.
pub fn attitude(m: &Mover) -> Attitude {
    let k = AircraftKind::from_code(m.set);
    let s = m.travelled;
    let len = m.route_len();
    let lift = lift_at(m, s);
    let w = window_for(lift, k);
    let (x, y) = smooth_at(m, s, w);
    let e = 0.35;
    let p0 = smooth_at(m, (s - e).max(0.0), w);
    let p1 = smooth_at(m, (s + e).min(len), w);
    let mut heading = norm((p1.0 - p0.0, p1.1 - p0.1));
    if (p1.0 - p0.0).abs() + (p1.1 - p0.1).abs() < 1e-4 {
        heading = norm(m.pose().1);
    }
    let v = speed(m, s);
    let ground = lift < 0.5 && !matches!(m.mode, mode::SORTIE | mode::CROSSING | mode::ORBIT);
    // Curvature: the heading's turn over a tile and a half.
    let h_at = |t: f32| -> (f32, f32) {
        let a = smooth_at(m, (t - e).clamp(0.0, len), w);
        let b = smooth_at(m, (t + e).clamp(0.0, len), w);
        norm((b.0 - a.0, b.1 - a.1))
    };
    let span = 0.75;
    let (ha, hb) = (h_at(s - span), h_at(s + span));
    let dtheta = cross(ha, hb).atan2(ha.0 * hb.0 + ha.1 * hb.1);
    let kappa = dtheta / (2.0 * span);
    // Tile space is mirrored against a map seen from above (x runs to screen
    // right-down, y to screen left-down), so turning from +x towards +y (a
    // positive cross product) is a turn to the right as the pilot sees it:
    // right wing down, positive bank.
    let bank = if ground || k == AircraftKind::Airship { 0.0 } else { bank_for(kappa, v) };
    // Pitch from the flight path and the phase.
    let slope = (lift_at(m, (s + 0.4).min(len)) - lift_at(m, (s - 0.4).max(0.0))) / 0.8;
    // A tile is ~2.4x as long on screen as a px of lift is tall at this scale:
    // the path angle the eye reads.
    // The flight path angle as drawn: px of lift over px of ground run
    // (a tile is ~36 px of screen along its edge).
    let path_deg = (slope / 36.0).atan().to_degrees();
    let (lo, td) = runway_marks(m);
    let mut pitch;
    let mut since_touch = -1.0;
    if rotorcraft(k) {
        // Nose down to fly forward, flat in the hover, a flare as it slows.
        let accel = speed(m, (s + 0.5).min(len)) - speed(m, (s - 0.5).max(0.0));
        pitch = -8.0 * (v / k.speed()).clamp(0.0, 1.0) + (-accel * 6.0).clamp(-4.0, 6.0);
    } else if k == AircraftKind::Airship {
        pitch = path_deg * 0.5;
    } else if ground {
        pitch = 0.0;
        if let Some(lo) = lo {
            // Rotation over the last tile of the roll.
            let r = 1.0;
            if s > lo - r && s <= lo + 0.01 {
                pitch = rotate_deg(k) * ((s - (lo - r)) / r).clamp(0.0, 1.0);
            }
        }
        if let Some(td) = td {
            if s >= td {
                since_touch = (s - td) / v.max(0.3);
                // De-rotation: the nose comes down over 0.9 tiles.
                let d = s - td;
                pitch = pitch.max(5.0 * (1.0 - d / 0.9).max(0.0));
            }
        }
    } else {
        let climbing = matches!(m.mode, mode::DEPART) || (m.mode == mode::CIRCUIT && lo.is_some_and(|lo| s - lo < (td.unwrap_or(len) - lo) * 0.5));
        if climbing && lift < TOP - 30.0 && slope > 0.5 {
            // Hold the rotation attitude in the climb (real initial climbs
            // are flown at 10-15° nose up; drawn a little flatter so the
            // airframe still reads at this size), easing as it levels off.
            let level = ((TOP - lift) / 80.0).clamp(0.0, 1.0);
            pitch = 3.0 + (rotate_deg(k) - 3.0) * level;
        } else if let Some(td) = td.filter(|_| m.mode != mode::DEPART) {
            let d = td - s;
            pitch = approach_deg(k);
            if d < FLARE_TILES && d > 0.0 {
                // The flare: the nose comes up as the sink is checked.
                pitch += (5.5 - approach_deg(k)) * (1.0 - d / FLARE_TILES);
            }
        } else {
            pitch = (path_deg + 2.0).clamp(-4.0, 6.0);
        }
    }
    // Gear and flaps.
    let mut gear = 1.0;
    let mut flaps = 0.0;
    if !fixed_gear(k) {
        if ground {
            gear = 1.0;
        } else if m.mode == mode::DEPART || (m.mode == mode::CIRCUIT && lo.is_some_and(|lo| s - lo < 6.0)) {
            // Positive climb, gear up: retracting between 12 and 40 px.
            gear = 1.0 - ((lift - 12.0) / 28.0).clamp(0.0, 1.0);
        } else {
            // Down and locked well before the threshold.
            gear = ((170.0 - lift) / 30.0).clamp(0.0, 1.0);
        }
        // Flaps: take-off setting on the roll and the first climb, landing
        // flap below the approach gate.
        let to = matches!(m.mode, mode::DEPART | mode::CIRCUIT) && lo.is_some_and(|lo| s <= lo + 8.0);
        if to && lift < 90.0 {
            flaps = 0.4;
        }
        if let Some(td) = td {
            if s < td + 2.0 && s > td - 40.0 && (m.mode == mode::ARRIVE || (m.mode == mode::CIRCUIT && s > td - 20.0)) {
                flaps = if lift < 160.0 { 1.0 } else { 0.5 };
            }
            if s >= td && since_touch > 4.0 {
                flaps = 0.0;
            }
        }
    }
    let reverse = ground && reversers(k) && (0.4..7.0).contains(&since_touch);
    let landing_lights = !rotorcraft(k)
        && k != AircraftKind::Airship
        && ((!ground && lift < 170.0) || (ground && (since_touch >= 0.0 && since_touch < 10.0 || lo.is_some_and(|lo| s > lo - takeoff_share(k) * runway_len_of(m)))));
    // Out of sight at the end of a departure, out of it at the start of an
    // arrival: over the last / first three tiles.
    let fade = match m.mode {
        mode::DEPART => ((len - s) / 3.0).clamp(0.0, 1.0),
        mode::ARRIVE => (s / 3.0).clamp(0.0, 1.0),
        mode::SORTIE | mode::CROSSING => ((len - s) / 2.0).min(s / 2.0).clamp(0.0, 1.0),
        _ => 1.0,
    };
    Attitude {
        x,
        y,
        heading,
        lift,
        pitch,
        bank,
        gear,
        flaps,
        ground,
        speed: v,
        since_touch,
        reverse,
        landing_lights,
        fade,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rail::MoverKind;

    fn mover(route: Vec<(i32, i32)>, kind: AircraftKind, md: u8, a: f32, b: f32) -> Mover {
        Mover {
            kind: MoverKind::Aircraft,
            route,
            travelled: 0.0,
            speed: 1.0,
            shuttle: false,
            back: false,
            cars: 0,
            lift: 0,
            dwell: 0.0,
            cooldown: 0.0,
            set: kind.code(),
            line: 0,
            mode: md,
            phase: pack_marks(a, b),
            turn: 0,
            stock: Default::default(),
        }
    }

    #[test]
    fn marks_round_trip() {
        for (a, b) in [(0.0, 0.0), (12.25, 3.5), (1023.75, 900.0)] {
            let (x, y) = marks(pack_marks(a, b));
            assert!((x - a).abs() < 0.01 && (y - b).abs() < 0.01, "{a},{b} -> {x},{y}");
        }
    }

    /// A take-off: taxi slow, roll and accelerate, rotate, lift off at the
    /// kind's share of the runway, gear up, climb.
    #[test]
    fn a_take_off_rotates_lifts_off_and_retracts_the_gear() {
        // gate, 10 tiles of taxiway, 10 of runway back, 28 of climb-out.
        let mut route = vec![(0, 3)];
        route.extend((0..10).map(|i| (i, 2)));
        route.extend((0..10).rev().map(|i| (i, 0)));
        route.extend((1..=EXT_TILES).map(|i| (-i, 0)));
        let mut m = mover(route, AircraftKind::Narrow, mode::DEPART, EXT_TILES as f32, 10.0);
        let len = m.route_len();
        let (lo, _) = runway_marks(&m);
        let lo = lo.unwrap();
        let mut prev_lift = 0.0;
        let mut seen_rotation = false;
        let mut s = 0.0;
        while s < len {
            m.travelled = s;
            let a = attitude(&m);
            if s < lo - 1.0 {
                assert_eq!(a.lift, 0.0, "airborne at {s} before lift-off at {lo}");
                assert!(a.ground);
            }
            if a.ground && a.pitch > 3.0 {
                seen_rotation = true;
            }
            assert!(a.lift + 0.01 >= prev_lift, "the climb went down at {s}");
            prev_lift = a.lift;
            if a.lift > 45.0 {
                assert!(a.gear < 0.01, "gear still down at {} px", a.lift);
            }
            assert!(a.bank.abs() <= 30.0);
            s += 0.25;
        }
        assert!(seen_rotation, "no rotation on the roll");
        assert!(prev_lift > 150.0, "climbed only to {prev_lift}");
        // Taxi is slow, the climb fast.
        assert!(speed(&m, 2.0) < 1.0);
        assert!(speed(&m, len - 2.0) > 3.0);
    }

    /// A landing: on the glide path, flare (the sink checked), touchdown,
    /// reversers, decelerate to taxi speed.
    #[test]
    fn a_landing_flares_touches_down_and_reverses() {
        let mut route: Vec<(i32, i32)> = (1..=EXT_TILES).rev().map(|i| (-i, 0)).collect();
        route.extend((0..10).map(|i| (i, 0)));
        route.extend((0..10).rev().map(|i| (i, 2)));
        route.push((0, 3));
        let mut m = mover(route, AircraftKind::Narrow, mode::ARRIVE, EXT_TILES as f32, 10.0);
        let (_, td) = runway_marks(&m);
        let td = td.unwrap();
        // The sink rate falls in the flare.
        let sink = |s: f32| lift_at(&m, s - 0.1) - lift_at(&m, s + 0.1);
        assert!(sink(td - 0.1) < sink(td - 5.0) * 0.3, "no flare");
        m.travelled = td - 3.0;
        let a = attitude(&m);
        assert!(a.gear > 0.99 && a.flaps > 0.99, "not configured for landing: {a:?}");
        assert!(a.landing_lights);
        m.travelled = td + 2.5;
        let b = attitude(&m);
        assert!(b.ground && b.since_touch >= 0.0, "{b:?}");
        assert!(b.reverse, "no reversers after touchdown: {b:?}");
        assert!(speed(&m, td + 8.0) < speed(&m, td + 0.5));
    }

    /// A turn in the air banks into it, the right way, and the ground never.
    #[test]
    fn a_turn_banks_into_it() {
        // Straight, then a right-angle corner, at a steady height.
        let mut route: Vec<(i32, i32)> = (0..20).map(|i| (i, 0)).collect();
        route.extend((1..20).map(|j| (19, j)));
        let mut m = mover(route, AircraftKind::Helicopter, mode::ORBIT, 0.0, 0.0);
        m.set = AircraftKind::Narrow.code();
        m.mode = mode::CROSSING;
        m.travelled = 19.0;
        let a = attitude(&m);
        // Heading +x then +y: on screen (x right-down, y left-down) that is a
        // turn to the right as the pilot sees it, so the right wing goes down.
        assert!(a.bank > 8.0, "bank in the turn {a:?}");
        m.travelled = 5.0;
        assert!(attitude(&m).bank.abs() < 1.0, "bank on the straight");
        // Turning the other way banks the other way.
        let mut route: Vec<(i32, i32)> = (0..20).map(|i| (i, 0)).collect();
        route.extend((1..20).map(|j| (19, -j)));
        m.route = route;
        m.travelled = 19.0;
        assert!(attitude(&m).bank < -8.0);
    }

    /// The smoothed path never strays far from the route (it cuts a corner by
    /// less than a tile on the ground).
    #[test]
    fn the_smooth_path_stays_near_the_route() {
        let mut route: Vec<(i32, i32)> = (0..10).map(|i| (i, 0)).collect();
        route.extend((1..10).map(|j| (9, j)));
        let mut m = mover(route, AircraftKind::Narrow, mode::DEPART, 0.0, 0.0);
        let len = m.route_len();
        let mut s = 0.0;
        while s <= len {
            let (p, _) = m.pose_at(s);
            let q = smooth_at(&m, s, window_for(0.0, AircraftKind::Narrow));
            let d = ((p.0 - q.0).powi(2) + (p.1 - q.1).powi(2)).sqrt();
            assert!(d < 0.35, "{d} off the route at {s}");
            s += 0.2;
        }
        m.travelled = 0.0;
    }
}
