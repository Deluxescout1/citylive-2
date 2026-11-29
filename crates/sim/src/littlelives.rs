//! B81 (D84, D102): little lives. The small things that make a street look
//! lived in at phone size: people out and about all day, dog walkers on their
//! own routes with dogs that stop to sniff, friends who meet on a corner and
//! part again, window shoppers, a bench with someone on it, kids with a ball,
//! couriers on bikes and on foot with a van at the kerb, a gardener, a window
//! cleaner, a car being washed, pigeons that lift when you walk past and foxes
//! in the quiet streets after dark.
//!
//! Like `week` and `streetlife`, **nothing is stored**: every figure is a pure
//! function of the clock, the day of the week, the month, the weather flag, the
//! seed and what the city has built. A reload shows the same afternoon and a
//! frame needs no state. The actors ride the people layer (an `Object` figure is
//! an animal or a piece of kit with no body) and, for the courier's van and the
//! washed car, the traffic layer.
//!
//! Place rules: a figure that stands, sits or chats is never on a carriageway
//! (`settle` steps it to the pavement); the ones that move follow the town's
//! pavement routes (`People::route_at`), which cross a road only at a crossing.

use crate::landmarks::LandmarkKind;
use crate::people::{door_tile, Figure, Gait, Pose, Prop};
use crate::traffic::{Vehicle, VehicleKind};
use crate::people::{AgeGroup, JobKind};
use crate::{Lot, LotKind, Sim};

/// A hash of three words, 32 bits.
pub(crate) fn h3(a: u32, b: u32, c: u32) -> u32 {
    let mut x = a.wrapping_mul(0x9E37_79B1) ^ b.wrapping_mul(0x85EB_CA6B) ^ c.wrapping_mul(0xC2B2_AE35);
    x ^= x >> 15;
    x = x.wrapping_mul(0x2C1B_3C6D);
    x ^= x >> 12;
    x = x.wrapping_mul(0x297A_2D39);
    x ^= x >> 15;
    x
}

/// 0..1 from a hash.
pub(crate) fn f01(h: u32) -> f32 {
    ((h >> 6) & 0xFFFF) as f32 / 65535.0
}

/// The facing for a step of `(dx, dy)` tiles (0 = +x, 1 = +y, 2 = -x, 3 = -y).
pub(crate) fn dir_vec(dx: f32, dy: f32) -> u8 {
    if dx.abs() >= dy.abs() {
        if dx >= 0.0 {
            0
        } else {
            2
        }
    } else if dy >= 0.0 {
        1
    } else {
        3
    }
}

/// A coat for resident number `h`: mostly the eight shirts, one in seven an
/// elder in the muted coats.
pub(crate) fn coat(h: u32) -> u8 {
    if h % 7 == 0 {
        15 + ((h >> 4) % 3) as u8
    } else {
        ((h >> 8) % 8) as u8
    }
}

/// Piecewise-linear interpolation through `(hour, value)` control points.
fn curve(points: &[(f64, f32)], hour: f64) -> f32 {
    if hour <= points[0].0 {
        return points[0].1;
    }
    for w in points.windows(2) {
        if hour < w[1].0 {
            let t = ((hour - w[0].0) / (w[1].0 - w[0].0)) as f32;
            return w[0].1 + (w[1].1 - w[0].1) * t;
        }
    }
    points[points.len() - 1].1
}

/// How much of a good day's street life is out at `hour` (0..1): the daily curve
/// the brief asks for. A weekday has its two rush hours and a lunch peak, a
/// Saturday fills from mid-morning to the evening, a Sunday starts late.
pub fn day_curve(hour: f64, weekday: i32) -> f32 {
    const WEEKDAY: [(f64, f32); 13] = [
        (6.0, 0.0),
        (7.0, 0.35),
        (8.2, 0.85),
        (9.5, 0.55),
        (12.0, 0.8),
        (13.0, 0.95),
        (14.0, 0.55),
        (16.3, 0.55),
        (17.5, 0.9),
        (18.7, 0.75),
        (20.5, 0.4),
        (22.5, 0.12),
        (23.5, 0.0),
    ];
    const SATURDAY: [(f64, f32); 9] = [
        (7.0, 0.0),
        (8.5, 0.25),
        (10.5, 0.8),
        (13.0, 1.0),
        (16.5, 0.95),
        (18.5, 0.7),
        (21.0, 0.4),
        (22.8, 0.12),
        (23.6, 0.0),
    ];
    const SUNDAY: [(f64, f32); 8] = [
        (7.5, 0.0),
        (9.5, 0.2),
        (11.0, 0.55),
        (13.0, 0.85),
        (17.0, 0.9),
        (19.0, 0.55),
        (21.5, 0.2),
        (23.0, 0.0),
    ];
    match weekday.rem_euclid(7) {
        0 => curve(&SUNDAY, hour),
        6 => curve(&SATURDAY, hour),
        _ => curve(&WEEKDAY, hour),
    }
}

/// How far someone has walked at time `t` when they move for `mv` seconds, then
/// stand for `wait`, at `v` tiles a second (offset `off`), and whether they are
/// standing now.
fn paced(t: f64, off: f64, mv: f64, wait: f64, v: f32) -> (f64, bool) {
    let p = mv + wait;
    let u = t + off;
    let cycles = (u / p).floor();
    let r = u - cycles * p;
    ((cycles * mv + r.min(mv)) * v as f64, r >= mv)
}

/// Distance `d` along a there-and-back walk of `len` tiles: the place (0..1) and
/// whether the walk is on its way back.
/// B210: a courier's pace, tiles per sim second, and how long (in the same
/// distance units: 3.5 s) it stands at each end of its run with a foot down.
pub const BIKE_TILES_S: f32 = 0.55;
const BIKE_DWELL: f64 = 0.55 * 3.5;

/// B210: where a courier is on a there-and-back run of `len` tiles with a stop
/// at each end, after `d` units of its clock: the fraction along the route,
/// whether it is on the way back, the road it has ridden (for the wheels), and
/// whether it is standing at an end.
pub(crate) fn courier_leg(d: f64, len: f32) -> (f32, bool, f32, bool) {
    let len = (len as f64).max(1.0);
    let lap = 2.0 * (len + BIKE_DWELL);
    let laps = (d / lap).floor();
    let q = d - laps * lap;
    let ridden_before = laps * 2.0 * len;
    let (f, back, rode, stopped) = if q < len {
        (q / len, false, ridden_before + q, false)
    } else if q < len + BIKE_DWELL {
        (1.0, false, ridden_before + len, true)
    } else if q < 2.0 * len + BIKE_DWELL {
        let r = q - len - BIKE_DWELL;
        ((len - r) / len, true, ridden_before + len + r, false)
    } else {
        (0.0, true, ridden_before + 2.0 * len, true)
    };
    // Kept within an f32's fine range: the wheel only needs the distance
    // modulo its own cycle, and a day's riding repeats every few hundred tiles.
    (f as f32, back, rode.rem_euclid(4096.0 * 2.2) as f32, stopped)
}

fn ping_pong(d: f64, len: f32) -> (f32, bool) {
    let len = (len as f64).max(1.0);
    let q = d.rem_euclid(2.0 * len);
    if q < len {
        ((q / len) as f32, false)
    } else {
        (((2.0 * len - q) / len) as f32, true)
    }
}

/// B252 (D209): a little-lives walker's episode, in sim seconds: the walk
/// (door to door) happens somewhere inside it, then they are indoors.
pub const STROLL_EPISODE: f64 = 600.0;
pub const DOG_EPISODE: f64 = 900.0;
/// B252: a park football game: a session every `GAME_CYCLE` seconds, of which
/// the first `GAME_ON` are the walk in, the game and the walk off.
pub const GAME_CYCLE: f64 = 4200.0;
pub const GAME_ON: f64 = 3000.0;

/// B252 (D209): somebody who comes out of `door`, stays at `spot` and goes back
/// in: `u` (0..1) through the visit, out until `arrive`, back from `leave`.
/// Returns where they are and, while walking, the facing.
pub(crate) fn door_leg(door: (f32, f32), spot: (f32, f32), u: f32, arrive: f32, leave: f32) -> (f32, f32, Option<u8>) {
    let (dx, dy) = (spot.0 - door.0, spot.1 - door.1);
    if u < arrive {
        let q = u / arrive;
        (door.0 + dx * q, door.1 + dy * q, Some(dir_vec(dx, dy)))
    } else if u > leave {
        let q = (u - leave) / (1.0 - leave);
        (spot.0 - dx * q, spot.1 - dy * q, Some(dir_vec(-dx, -dy)))
    } else {
        (spot.0, spot.1, None)
    }
}

/// What the day looks like to every scene.
#[derive(Clone, Copy)]
pub(crate) struct Ctx {
    pub(crate) hour: f64,
    pub(crate) time: f64,
    pub(crate) wd: i32,
    weekend: bool,
    /// 1..=12 (the calendar's month, or June with none).
    month: u8,
    pub(crate) wet: bool,
    motor: bool,
    pub(crate) living: usize,
    seed: u32,
    pub(crate) day: i64,
}

impl Ctx {
    /// Spring to autumn: the gardeners and the football season.
    fn growing(&self) -> bool {
        (3..=10).contains(&self.month)
    }
    /// A cold month (the dog still gets walked, nobody sits on a bench).
    fn cold(&self) -> bool {
        matches!(self.month, 12 | 1 | 2)
    }
}

/// One planned delivery: a door, where the courier starts, where the van waits.
#[derive(Clone, Copy, Debug)]
pub struct DeliveryStop {
    pub door: (f32, f32),
    pub start: (f32, f32),
    pub lane: (i32, i32),
    /// 0..1 through the stop's cycle.
    pub u: f32,
    /// B252 stage C: the courier, a resident at work (a depot's or a shop's
    /// hand); `None` only in a town with no day plans (the old crowd).
    pub who: Option<u32>,
}

impl Sim {
    pub(crate) fn ll_ctx(&self, hour: f64, time: f64) -> Ctx {
        let wd = self.week_day();
        Ctx {
            hour,
            time,
            wd,
            weekend: wd == 0 || wd == 6,
            month: self.calendar.map(|c| c.1).unwrap_or(6),
            wet: self.people.wet,
            motor: self.motor_traffic(),
            living: self.people.living(),
            seed: (self.seed as u32) ^ ((self.seed >> 32) as u32),
            day: (time / 86400.0).floor() as i64,
        }
    }

    /// Can a person stand here: on the map, dry, not on a carriageway.
    fn ll_ok(&self, x: f32, y: f32) -> bool {
        let (tx, ty) = (x.floor() as i32, y.floor() as i32);
        if !self.map.in_bounds(tx, ty) {
            return false;
        }
        let t = self.map.at(tx, ty);
        t.kind.is_walkable() && !t.kind.is_lane() && t.relief() < 2
    }

    /// Is the tile under a building (a finished or rising plot that is not a
    /// green)? Standing room is the pavement and the open ground, not a roof.
    fn ll_built(&self, x: f32, y: f32) -> bool {
        let (tx, ty) = (x.floor() as i32, y.floor() as i32);
        self.lots
            .iter()
            .any(|l| l.covers(tx, ty) && !matches!(l.kind, LotKind::Park | LotKind::Landmark(LandmarkKind::Plaza)))
    }

    /// A walkable point near `(x, y)` that is not a carriageway (the same courtesy
    /// the other layers pay at the kerb).
    fn ll_settle(&self, x: f32, y: f32) -> (f32, f32) {
        if self.ll_ok(x, y) {
            return (x, y);
        }
        for r in 1..4 {
            for (dx, dy) in [(0, 1), (1, 0), (0, -1), (-1, 0), (1, 1), (-1, 1), (1, -1), (-1, -1)] {
                let px = x + dx as f32 * r as f32 * 0.5;
                let py = y + dy as f32 * r as f32 * 0.5;
                if self.ll_ok(px, py) {
                    return (px, py);
                }
            }
        }
        (x, y)
    }

    /// The unit step along a lot's frontage (left to right as you face the door)
    /// and the unit step outward from the door.
    fn ll_axes(l: &Lot) -> ((f32, f32), (f32, f32)) {
        let out = match l.front % 4 {
            0 => (1.0, 0.0),
            1 => (0.0, 1.0),
            2 => (-1.0, 0.0),
            _ => (0.0, -1.0),
        };
        ((-out.1, out.0), out)
    }

    /// Everything the little lives put on the street at `hour` (`time` is the
    /// sim clock, seconds). Appended to `out`; called once per display frame, so
    /// it allocates nothing once `out` is warm.
    pub fn little_lives_into(&self, hour: f64, time: f64, out: &mut Vec<Figure>) {
        if self.ending_underway() || self.lots.len() < 6 || self.people.living() < 8 {
            return;
        }
        let c = self.ll_ctx(hour, time);
        // The movers first (they follow the pavement routes and are exempt from
        // the kerb courtesy), then the ones that stand, which are settled.
        self.ll_strollers(&c, out);
        self.ll_dogs(&c, out);
        self.ll_bikes(&c, out);
        self.ll_foxes(&c, out);
        let mark = out.len();
        self.ll_chats(&c, out);
        self.ll_shoppers(&c, out);
        self.ll_kids(&c, out);
        self.ll_couriers(&c, out);
        self.ll_gardens(&c, out);
        self.ll_cleaner(&c, out);
        let world = crate::people::World {
            map: &self.map,
            lots: &self.lots,
            fields: &self.fields,
            seed: self.seed,
            motor: c.motor,
        };
        for f in out[mark..].iter_mut() {
            let (x, y) = self.ll_settle(f.x, f.y);
            // And out of a park's pond or a fountain basin.
            let (x, y) = crate::people::dry(&world, (x, y), (x, y));
            f.x = x;
            f.y = y;
        }
        // B243 round 2: a themed world's market, worked by its townsfolk
        // (inside the reserved square, so not settled off it).
        self.ll_market(&c, out);
        // B243 stage 3: the walled city's garrison and giants, the adventure
        // realm's training field, smithy, mines and jetties.
        self.ll_theme(&c, out);
        let pig = out.len();
        self.ll_pigeons(&c, out);
        for f in out[pig..].iter_mut() {
            let (x, y) = crate::people::dry(&world, (f.x, f.y), (f.x, f.y));
            f.x = x;
            f.y = y;
        }
    }

    /// B243 round 2 (D212): the kingdom's market square (and the megacity's
    /// night market) is worked by the town's people. In its hours a stall
    /// keeper stands behind each stall the square has at its stage, and
    /// shoppers come in from the square's edge, stop at a stall and go away
    /// again with a bag: each visit lasts a few minutes and a new face takes
    /// the slot, so no one stays all day. More shoppers on a market day
    /// (Saturday) and in a bigger town; few in the rain. Until the residents'
    /// own days (B252) reach this branch, the faces are the street's.
    pub(crate) fn ll_market(&self, c: &Ctx, out: &mut Vec<Figure>) {
        for l in self.lots.iter() {
            let Some(kind) = l.theme_piece() else { continue };
            let night = match kind {
                map::theme::PropKind::MarketStalls => false,
                map::theme::PropKind::NightMarket => true,
                _ => continue,
            };
            let open = if night { c.hour >= 18.0 || c.hour < 1.5 } else { (7.5..18.5).contains(&c.hour) };
            if !open {
                continue;
            }
            // The stalls' spots in the square (`buildkit::setpiece`): keepers
            // stand behind the counters.
            let spots: &[(f32, f32)] = if night {
                &[(0.75, 0.8), (1.65, 0.95), (1.05, 1.7)]
            } else {
                &[(0.2, 0.2), (2.0, 0.2), (0.2, 1.9), (2.4, 1.6), (0.9, 2.9), (2.6, 2.9)]
            };
            let stalls = if night { 3 } else { [2usize, 4, 6][l.storeys.min(2) as usize] };
            let (x0, y0) = (l.x as f32, l.y as f32);
            for (i, &(u, v)) in spots.iter().take(stalls).enumerate() {
                out.push(Figure {
                    x: x0 + u + 0.35,
                    y: y0 + v + 0.2,
                    pose: if (c.time as u32 / 9 + i as u32) % 4 == 0 { Pose::Wave } else { Pose::Stand },
                    tone: coat(h3(l.seed, i as u32, 0x3A7)),
                    child: false,
                    prop: Prop::None,
                    dir: 1,
                    open: true,
                    lift: 0,
                    gait: Gait::NONE,
                });
            }
            // Shoppers: slots of a visit each (6 minutes of sim time).
            let busy = (2.0 + c.living as f32 / 300.0).min(10.0) * if c.wd == 6 { 1.5 } else { 1.0 } * if c.wet { 0.3 } else { 1.0 };
            let n = busy.round() as usize;
            for m in 0..n {
                let period = 360.0;
                let phase = f01(h3(l.seed, m as u32, 0x3A8)) * period;
                let t = ((c.time + phase as f64) % period as f64) as f32 / period;
                let visit = ((c.time + phase as f64) / period as f64).floor() as u32;
                let h = h3(l.seed ^ visit, m as u32, 0x3A9);
                let (su, sv) = spots[(h as usize) % stalls];
                // From an edge of the square to the stall's front, a stop, and
                // out by another edge.
                let edge = |k: u32| -> (f32, f32) {
                    match k % 4 {
                        0 => (f01(k.wrapping_mul(7)) * 4.0, 4.0),
                        1 => (4.0, f01(k.wrapping_mul(11)) * 4.0),
                        2 => (f01(k.wrapping_mul(13)) * 4.0, 0.05),
                        _ => (0.05, f01(k.wrapping_mul(17)) * 4.0),
                    }
                };
                let (a, b) = (edge(h >> 4), edge(h >> 9));
                let stall = (su + 0.35, sv + 0.85);
                let (p, walking, prop) = if t < 0.35 {
                    let f = t / 0.35;
                    ((a.0 + (stall.0 - a.0) * f, a.1 + (stall.1 - a.1) * f), true, Prop::None)
                } else if t < 0.65 {
                    (stall, false, Prop::None)
                } else {
                    let f = (t - 0.65) / 0.35;
                    ((stall.0 + (b.0 - stall.0) * f, stall.1 + (b.1 - stall.1) * f), true, Prop::Bag)
                };
                let (tx, ty) = if t < 0.35 { stall } else { b };
                let dir = dir_vec(tx - p.0, ty - p.1);
                let size = if night { 3.0 } else { 4.0 };
                out.push(Figure {
                    x: x0 + p.0.clamp(0.1, size - 0.1),
                    y: y0 + p.1.clamp(0.1, size - 0.1),
                    pose: if walking { Pose::Walk } else { Pose::Stand },
                    tone: coat(h),
                    child: (h >> 20) % 7 == 0,
                    prop,
                    dir: if walking { dir } else { 3 },
                    open: true,
                    lift: 0,
                    gait: if walking { Gait::along(t * 40.0) } else { Gait::NONE },
                });
            }
        }
    }

    // --- 1. the daytime street ------------------------------------------------

    /// Extra people on the pavements by the daily curve, so no street is empty in
    /// daylight: each has a pavement route of their own, a pace, a coat.
    fn ll_strollers(&self, c: &Ctx, out: &mut Vec<Figure>) {
        if self.people.route_count(c.motor) == 0 {
            return;
        }
        // B120b round 2: a few percent of the town, not a sixth of it (the walkers
        // of the people layer are the residents on their trips).
        let scale = (c.living as f32 * 0.02).clamp(3.0, 40.0);
        // B252 (D209): each extra walker makes whole walks, door to door: out of
        // one door at the start of an episode, along a pavement route, in at the
        // door it ends at. Whether a walk happens is settled when it starts (by
        // the daily curve at that minute), so nobody vanishes halfway when the
        // curve falls. Four times as many walkers as the old ping-pong: a walk
        // fills a quarter to a third of its episode.
        let actors = (scale * 4.0) as usize;
        for i in 0..actors {
            let h = h3(c.seed, i as u32, 0x5701);
            let v = 0.10 + f01(h >> 5) * 0.07;
            let Some((pick, f, back, episode)) = self.ll_episode(c, i as u32, 0x5703, STROLL_EPISODE, v, 1.0, |hour| {
                day_curve(hour, c.wd) * if c.wet { 0.5 } else { 1.0 }
            }) else {
                continue;
            };
            let j = f01(h3(c.seed, i as u32, 0x5702));
            let Some((x, y, dir, _)) = self.people.route_at(c.motor, pick, f, j) else { continue };
            let hh = h3(h, episode, 0x5704);
            let child = hh % 13 == 0 && c.hour > 9.0 && c.hour < 19.5;
            out.push(Figure {
                x,
                y,
                pose: Pose::Walk,
                tone: coat(hh),
                child,
                prop: if c.wet {
                    Prop::Umbrella
                } else if hh % 9 == 0 {
                    Prop::Bag
                } else {
                    Prop::None
                },
                dir: if back { (dir + 2) % 4 } else { dir },
                open: false,
                lift: 0,
                gait: Gait::NONE,
            });
        }
    }

    /// B252 (D209): one extra walker's walk at the clock: a route that runs door
    /// to door, walked once from end to end at pace `v` (tiles a second, times
    /// `moving`, the share of the time spent walking) inside an episode of
    /// `period` seconds. `chance(hour)` is how likely a walk is at the hour the
    /// episode starts. Returns (route pick, place 0..1, walked from the far end,
    /// episode number) while the walk is under way, `None` otherwise (indoors).
    #[allow(clippy::too_many_arguments)]
    fn ll_episode(
        &self,
        c: &Ctx,
        i: u32,
        salt: u32,
        period: f64,
        v: f32,
        moving: f32,
        chance: impl Fn(f64) -> f32,
    ) -> Option<(usize, f32, bool, u32)> {
        let off = f01(h3(c.seed, i, salt)) as f64 * period;
        let e = ((c.time + off) / period).floor();
        let into = c.time + off - e * period;
        let ep = e as i64 as u32;
        let h = h3(c.seed ^ salt, i, ep);
        let start_hour = (c.hour - into / 3600.0).rem_euclid(24.0);
        if f01(h) >= chance(start_hour) {
            return None;
        }
        let pick = (h3(h, i, 0x5E) >> 3) as usize;
        let (_, _, _, len) = self.people.route_at(c.motor, pick, 0.0, 0.5)?;
        let secs = len as f64 / (v * moving).max(0.01) as f64;
        // A walk that would not finish inside its episode is not started.
        if secs > period * 0.92 {
            return None;
        }
        // Not every walk leaves at the episode's first second.
        let lead = f01(h >> 7) as f64 * (period * 0.92 - secs);
        let t = into - lead;
        if t < 0.0 || t >= secs {
            return None;
        }
        let f = (t / secs) as f32;
        let back = (h >> 11) & 1 == 1;
        Some((pick, if back { 1.0 - f } else { f }, back, ep))
    }

    /// Window shoppers: one or two people at a shop front, looking in, a bag in
    /// hand, while the shop is open. They come and go every few minutes.
    fn ll_shoppers(&self, c: &Ctx, out: &mut Vec<Figure>) {
        let (open, close) = if c.wd == 0 { (11.0, 16.0) } else { (9.0, 18.0) };
        if !(open..close).contains(&c.hour) || c.wet {
            return;
        }
        let k = day_curve(c.hour, c.wd);
        let slot = (c.time / 240.0).floor() as u32;
        let mut shown = 0;
        for l in self.lots.iter() {
            if !l.finished() || l.front > 1 || !matches!(l.kind, LotKind::Shop | LotKind::Store) {
                continue;
            }
            let h = h3(l.seed, slot, 0x5702);
            // Each shop has someone at the window about a third of the time, more
            // on a Saturday.
            if f01(h) > 0.50 * k + if c.wd == 6 { 0.15 } else { 0.0 } {
                continue;
            }
            let (dx, dy) = door_tile(l);
            let (lat, out_v) = Self::ll_axes(l);
            let n = 1 + (h >> 8) as usize % 2;
            for m in 0..n {
                let s = (m as f32 - (n as f32 - 1.0) * 0.5) * 0.9 + (f01(h >> 3) - 0.5) * 0.5;
                // Beside the door, against the shop window (just off the pavement edge).
                let (wx, wy) = (
                    dx as f32 + 0.5 + lat.0 * (0.9 + s) - out_v.0 * 0.1,
                    dy as f32 + 0.5 + lat.1 * (0.9 + s) - out_v.1 * 0.1,
                );
                // B252 (D209): they come out of the shop's door to the window and
                // go back in through it: nobody appears on the pavement.
                let u = ((c.time / 240.0).fract()) as f32;
                let (door_x, door_y) = (dx as f32 + 0.5, dy as f32 + 0.5);
                let (x, y, walking) = door_leg((door_x, door_y), (wx, wy), u, 0.12, 0.88);
                out.push(Figure {
                    x,
                    y,
                    pose: if walking.is_some() { Pose::Walk } else { Pose::Stand },
                    tone: coat(h3(l.seed, m as u32, 0x5703)),
                    child: false,
                    prop: if (h >> 12) % 3 == 0 { Prop::Bag } else { Prop::None },
                    // Facing the shop front, or the way they walk.
                    dir: walking.unwrap_or((l.front + 2) % 4),
                    open: false,
                    lift: 0,
                    gait: Gait::NONE,
                });
            }
            shown += 1;
            if shown >= 14 {
                break;
            }
        }
    }

    /// Groups of two to four who meet outside a shop, the church or the hall,
    /// talk for a while and part: they walk in from the two sides of the
    /// frontage, stand in a ring facing each other, and walk off.
    fn ll_chats(&self, c: &Ctx, out: &mut Vec<Figure>) {
        let k = day_curve(c.hour, c.wd);
        if k <= 0.05 || c.wet {
            return;
        }
        let mut shown = 0;
        for l in self.lots.iter() {
            if !l.finished()
                || l.front > 1
                || !matches!(l.kind, LotKind::Shop | LotKind::Store | LotKind::Hall | LotKind::Church | LotKind::Office)
            {
                continue;
            }
            // Each frontage has its own rhythm: a group every 7 to 10 minutes.
            let hh = h3(l.seed, 0, 0x5710);
            let cyc = 420.0 + 60.0 * (hh % 4) as f64;
            let t = c.time + f01(hh >> 4) as f64 * cyc;
            let n = (t / cyc).floor() as u32;
            let h = h3(l.seed, n, 0x5711);
            if f01(h) > 0.42 * k + if c.weekend { 0.12 } else { 0.0 } {
                continue;
            }
            let u = ((t - n as f64 * cyc) / cyc) as f32;
            let members = 2 + (h >> 7) as usize % 3;
            let (dx, dy) = door_tile(l);
            let (lat, out_v) = Self::ll_axes(l);
            // The meeting place: a tile or two along the frontage from the door.
            let side = if (h >> 3) & 1 == 0 { 1.0f32 } else { -1.0 };
            let cx = dx as f32 + 0.5 + lat.0 * side * (1.4 + f01(h >> 5)) - out_v.0 * 0.05;
            let cy = dy as f32 + 0.5 + lat.1 * side * (1.4 + f01(h >> 5)) - out_v.1 * 0.05;
            // Two ways in along the frontage, 2.6 tiles away.
            let ends = [(side, 2.6f32), (-side, 2.6f32)];
            let mut group: [(f32, f32, u8, bool); 4] = [(0.0, 0.0, 0, false); 4];
            let mut ok = self.ll_ok(cx, cy) && !self.ll_built(cx, cy);
            for m in 0..members {
                if !ok {
                    break;
                }
                let a = (m as f32 / members as f32) * std::f32::consts::TAU + f01(h >> 9) * 6.0;
                let (rx, ry) = (cx + a.cos() * 0.30, cy + a.sin() * 0.30);
                let _ = ends[m % 2];
                // B252 (D209): they come out of the door and go back in through
                // it (the shop, the hall, the office): nobody steps out of thin
                // air on the pavement.
                let (ex, ey) = (dx as f32 + 0.5, dy as f32 + 0.5);
                let (ox, oy) = (ex, ey);
                let (arrive, leave) = (0.10, 0.88);
                let (x, y, mv) = if u < arrive {
                    let q = u / arrive;
                    (ex + (rx - ex) * q, ey + (ry - ey) * q, Some((rx - ex, ry - ey)))
                } else if u > leave {
                    let q = (u - leave) / (1.0 - leave);
                    (rx + (ox - rx) * q, ry + (oy - ry) * q, Some((ox - rx, oy - ry)))
                } else {
                    (rx, ry, None)
                };
                // B252: only the ring has to be standing room; the walk to it
                // from the door is settled off the kerb like every walker (a
                // group used to blink out mid-chat when one member's step
                // crossed a kerb).
                if !self.ll_ok(rx, ry) {
                    ok = false;
                    break;
                }
                let walking = mv.is_some();
                let dir = match mv {
                    Some((tx, ty)) => dir_vec(tx, ty),
                    None => dir_vec(cx - x, cy - y),
                };
                group[m] = (x, y, dir, walking);
            }
            if !ok {
                continue;
            }
            for m in 0..members {
                let (x, y, dir, walking) = group[m];
                out.push(Figure {
                    x,
                    y,
                    pose: if walking { Pose::Walk } else { Pose::Chat },
                    tone: coat(h3(l.seed, n.wrapping_add(m as u32 * 31), 0x5712)),
                    child: false,
                    prop: if !walking && m == 0 && (h >> 14) % 4 == 0 { Prop::Bag } else { Prop::None },
                    dir,
                    open: false,
                    lift: 0,
                    gait: Gait::NONE,
                });
            }
            shown += 1;
            if shown >= 16 {
                break;
            }
        }
    }

    // --- 2. dog walkers --------------------------------------------------------

    /// People with dogs, each on a route of their own, out in the morning and the
    /// evening (and across the weekend day). The walker goes along the pavement
    /// at a stroll, and every so often stops while the dog sniffs.
    fn ll_dogs(&self, c: &Ctx, out: &mut Vec<Figure>) {
        let window = if c.weekend {
            curve(&[(6.5, 0.0), (7.5, 1.0), (11.0, 1.0), (13.0, 0.4), (15.5, 0.4), (17.0, 1.0), (20.5, 0.8), (21.8, 0.0)], c.hour)
        } else {
            curve(&[(6.0, 0.0), (6.6, 1.0), (8.6, 0.7), (9.6, 0.15), (16.4, 0.15), (17.0, 1.0), (20.2, 0.8), (21.6, 0.0)], c.hour)
        };
        if window <= 0.0 || self.people.route_count(c.motor) == 0 {
            return;
        }
        let total = (c.living as f32 / 55.0).clamp(2.0, 16.0);
        // B252 (D209): a dog walk goes from a door to a door and is settled when
        // it starts (see `ll_episode`); twice the walkers, as a walk fills about
        // half its episode.
        let wet = if c.wet { 0.4 } else { 1.0 };
        let wd = c.wd;
        let weekend = c.weekend;
        let window_at = move |h: f64| -> f32 {
            let w = if weekend {
                curve(&[(6.5, 0.0), (7.5, 1.0), (11.0, 1.0), (13.0, 0.4), (15.5, 0.4), (17.0, 1.0), (20.5, 0.8), (21.8, 0.0)], h)
            } else {
                curve(&[(6.0, 0.0), (6.6, 1.0), (8.6, 0.7), (9.6, 0.15), (16.4, 0.15), (17.0, 1.0), (20.2, 0.8), (21.6, 0.0)], h)
            };
            let _ = wd;
            w * wet
        };
        let actors = (total * 2.0).ceil() as usize;
        for i in 0..actors {
            let h = h3(c.seed, i as u32, 0xD06);
            let v = 0.11 + f01(h >> 4) * 0.03;
            let wait = 6.0 + (h % 4) as f64;
            // 16 s of walking, then 6 to 9 s while the dog sniffs.
            let moving = (16.0 / (16.0 + wait)) as f32;
            let Some((pick, f, back, _)) = self.ll_episode(c, i as u32, 0xD07, DOG_EPISODE, v, moving, window_at) else { continue };
            let (_, sniffing) = paced(c.time, f01(h) as f64 * 400.0, 16.0, wait, v);
            let Some((x, y, dir, _)) = self.people.route_at(c.motor, pick, f, 0.35) else { continue };
            out.push(Figure {
                x,
                y,
                pose: if sniffing { Pose::Stand } else { Pose::Walk },
                tone: coat(h),
                child: false,
                prop: if sniffing { Prop::DogSniff } else { Prop::Dog },
                dir: if back { (dir + 2) % 4 } else { dir },
                open: false,
                lift: 0,
                gait: Gait::NONE,
            });
        }
    }

    // --- 3. kids ------------------------------------------------------------------

    /// Kids' football on the park lawns and basketball at hoops in the drives, on
    /// weekends and holidays all day and after school on a school day.
    fn ll_kids(&self, c: &Ctx, out: &mut Vec<Figure>) {
        if c.wet || c.cold() && c.hour > 17.0 {
            return;
        }
        let school_day = self.school_in_session();
        let (from, to) = if school_day { (15.4, 18.6) } else { (9.8, 18.2) };
        if !(from..to).contains(&c.hour) {
            return;
        }
        // Football on the biggest greens. B252 stage C: not with day plans:
        // then the players are residents on a park visit (`parklife`, on the
        // real pitch). This game was five children nobody owned, and on a
        // small green its clamped ball path jumped them 2-4 tiles a second
        // (the pop test's residue on seed 6).
        let mut parks: Vec<&Lot> = self
            .lots
            .iter()
            .filter(|l| !self.people.plans_ready() && l.finished() && l.kind == LotKind::Park && l.w >= 3 && l.h >= 3)
            .collect();
        // B252: the game needs a dry pitch. A ball path across a pond had the
        // players snapped round its rim from frame to frame (they jumped).
        // Stage B of the brief lays real pitches; until then a park with water
        // on it has no game. Biggest first, and only until two dry ones are
        // found (testing every park cost 6 ms a frame on a Saturday).
        let world = crate::people::World { map: &self.map, lots: &self.lots, fields: &self.fields, seed: self.seed, motor: c.motor };
        parks.sort_by_key(|l| std::cmp::Reverse((l.w * l.h, l.x, l.y)));
        let mut dry: Vec<&Lot> = Vec::with_capacity(2);
        for l in parks.iter() {
            if dry.len() == 2 {
                break;
            }
            let wet = (0..=4).any(|i| (0..=4).any(|j| world.in_park_water(l.x as f32 + l.w as f32 * i as f32 / 4.0, l.y as f32 + l.h as f32 * j as f32 / 4.0)));
            if !wet {
                dry.push(l);
            }
        }
        let parks = dry;
        for (pi, l) in parks.iter().take(2).enumerate() {
            let (ax, ay) = ((l.w as f32 - 2.0) * 0.5, (l.h as f32 - 2.0) * 0.5);
            let (cx, cy) = (l.x as f32 + l.w as f32 * 0.5, l.y as f32 + l.h as f32 * 0.5);
            let t = c.time as f32;
            let ph = pi as f32 * 2.1;
            // B252 (D209): a game is a session, not the whole day: about fifty
            // minutes of play, the players walking in from the park's gate (the
            // middle of its front edge) and walking off to it at the end, then
            // the pitch is empty for a while before the next lot turn up.
            let off = f01(h3(l.seed, pi as u32, 0xF0)) as f64 * GAME_CYCLE;
            let session = ((c.time + off) / GAME_CYCLE).floor();
            let u = (c.time + off - session * GAME_CYCLE) as f32;
            if u >= GAME_ON as f32 {
                continue;
            }
            let gate = (cx, (l.y + l.h) as f32 - 0.2);
            // The ball goes up and down the pitch; the players run after it.
            // B252: at a child's running pace whatever the pitch (a tile is
            // 3.5 m: 0.55 tiles a second is about 2 m/s, a jog with a sprint
            // in it), not faster on a big park.
            let (amp_x, amp_y) = (ax * 0.8, ay * 0.8);
            let wx = 0.21f32.min(0.55 / amp_x.max(0.1));
            let wy = 0.17f32.min(0.45 / amp_y.max(0.1));
            let (bx, by) = (cx + amp_x * (wx * t + ph).sin(), cy + amp_y * (wy * t + ph + 1.0).sin());
            let players = 5usize;
            for m in 0..players {
                let a = m as f32 * 1.26 + 0.35 * t * (0.6 + 0.1 * m as f32) / 3.0;
                let r = 0.35 + 0.18 * (m % 3) as f32;
                let px = (bx + a.cos() * r).clamp(l.x as f32 + 0.5, (l.x + l.w) as f32 - 0.5);
                let py = (by + a.sin() * r * 0.7).clamp(l.y as f32 + 0.5, (l.y + l.h) as f32 - 0.5);
                let (x, y, walking) = door_leg(gate, (px, py), u / GAME_ON as f32, 0.05, 0.95);
                out.push(Figure {
                    x,
                    y,
                    pose: if walking.is_some() { Pose::Walk } else { Pose::Play },
                    // Two teams: blue and red shirts.
                    tone: if m % 2 == 0 { 12 } else { 13 },
                    child: true,
                    prop: if m == 0 && walking.is_none() { Prop::Ball } else { Prop::None },
                    dir: walking.unwrap_or(dir_vec(bx - x, by - y)),
                    open: true,
                    lift: 0,
                    gait: Gait::NONE,
                });
            }
            // The goals at the two ends of the lawn.
            for e in 0..2 {
                let gx = if e == 0 { l.x as f32 + 0.45 } else { (l.x + l.w) as f32 - 0.45 };
                out.push(Figure {
                    x: gx,
                    y: cy,
                    pose: Pose::Object,
                    tone: 0,
                    child: false,
                    prop: Prop::Goal,
                    dir: if e == 0 { 0 } else { 2 },
                    open: true,
                    lift: 0,
                    gait: Gait::NONE,
                });
            }
        }
        // Hoops over the drives: up to four houses on the first streets.
        let mut shown = 0;
        let mut hoops: Vec<(f32, f32)> = Vec::new();
        for l in self.lots.iter() {
            if shown >= 4 {
                break;
            }
            if !l.finished() || l.front > 1 || !matches!(l.kind, LotKind::House | LotKind::Townhouse) {
                continue;
            }
            let h = h3(l.seed, 0, 0xBA5);
            let (dx, dy) = door_tile(l);
            // B252 stage D: a hoop goes up where a child of the age lives
            // (with day plans: the household's own children play at it), not
            // at one house in four by lot.
            if self.people.plans_ready() {
                if !self.people.has_kid_for_hoop((dx, dy)) {
                    continue;
                }
            } else if h % 4 != 0 {
                continue;
            }
            let (lat, out_v) = Self::ll_axes(l);
            let side = if (h >> 5) & 1 == 0 { 1.0f32 } else { -1.0 };
            let spot = |side: f32| (dx as f32 + 0.5 + lat.0 * side, dy as f32 + 0.5 + lat.1 * side);
            let clear = |(x, y): (f32, f32), up: &[(f32, f32)]| {
                self.ll_ok(x, y) && !self.ll_built(x, y) && !up.iter().any(|p| (p.0 - x).abs() < 2.4 && (p.1 - y).abs() < 2.4)
            };
            // B256: two drives side by side had their hoops a tile apart and
            // the two games in each other; the second goes on its drive's other
            // side, or there is none.
            let Some((hx, hy)) = [side, -side].into_iter().map(spot).find(|&p| clear(p, &hoops)) else {
                continue;
            };
            hoops.push((hx, hy));
            let t = c.time as f32;
            let ph = f01(h >> 8) * 6.0;
            out.push(Figure {
                x: hx,
                y: hy,
                pose: Pose::Object,
                tone: 0,
                child: false,
                prop: Prop::Hoop,
                dir: (l.front + 2) % 4,
                open: false,
                lift: 0,
                gait: Gait::NONE,
            });
            // B252 stage D: the players are the house's own children, at home
            // and up by their plans (with day plans; the old pair otherwise).
            // No child in, no game: the hoop stands on its own.
            let kids: Vec<Option<u32>> = if self.people.plans_ready() {
                self.people.kids_at_home_of((dx, dy), c.hour as f32, 2).into_iter().map(Some).collect()
            } else {
                vec![None, None]
            };
            if kids.is_empty() {
                // (The hoop is still one of the four: it does not move to
                // another house while these children are out.)
                shown += 1;
                continue;
            }
            // Two kids: one shoots, one waits for the rebound. The ball rises
            // and falls (a bounce, a shot every 3 seconds).
            for (m, kid) in kids.iter().enumerate() {
                let a = ph + m as f32 * 2.4 + 0.5 * t.sin() * 0.0;
                let (x, y) = (
                    hx - out_v.0 * (0.55 + 0.2 * m as f32) + lat.0 * (m as f32 - 0.5) * 0.5,
                    hy - out_v.1 * (0.55 + 0.2 * m as f32) + lat.1 * (m as f32 - 0.5) * 0.5,
                );
                let _ = a;
                out.push(Figure {
                    x,
                    y,
                    pose: if m == 0 { Pose::Play } else { Pose::Stand },
                    tone: match kid {
                        Some(id) => crate::people::tone_of(&self.people.list[*id as usize]),
                        None => ((h >> 3) as u8).wrapping_add(m as u8 * 3) % 8,
                    },
                    child: true,
                    prop: Prop::None,
                    dir: dir_vec(hx - x, hy - y),
                    open: false,
                    lift: 0,
                    gait: Gait::NONE,
                });
            }
            let q = ((t + ph * 3.0) % 3.0) / 3.0;
            let up = (std::f32::consts::PI * q).sin().abs();
            out.push(Figure {
                x: hx - out_v.0 * 0.5,
                y: hy - out_v.1 * 0.5,
                pose: Pose::Object,
                tone: 0,
                child: false,
                prop: Prop::BasketBall,
                dir: 0,
                open: false,
                lift: (3.0 + up * 8.0) as u8,
                gait: Gait::NONE,
            });
            shown += 1;
        }
    }

    // --- 4. deliveries -----------------------------------------------------------

    /// Couriers on bikes along the pavements, weekdays and Saturday by day.
    fn ll_bikes(&self, c: &Ctx, out: &mut Vec<Figure>) {
        if c.wd == 0 || !(8.5..20.0).contains(&c.hour) || self.people.route_count(c.motor) == 0 {
            return;
        }
        let rush = curve(&[(8.5, 0.5), (10.0, 1.0), (14.0, 1.0), (17.5, 0.8), (20.0, 0.0)], c.hour);
        let n = ((c.living as f32 / 160.0).clamp(1.0, 5.0) * rush * if c.wet { 0.5 } else { 1.0 }).ceil() as usize;
        for i in 0..n {
            let h = h3(c.seed, i as u32, 0xB1C);
            let pick = (h >> 3) as usize;
            let Some((_, _, _, len)) = self.people.route_at(c.motor, pick, 0.5, 0.5) else { continue };
            // B210: at each end of the run the courier stops for a few seconds
            // (a foot down, `Prop::BikeB`) before turning back; the renderer
            // turns the pedals and the wheels by the road covered (`gait`).
            let (f, back, rode, stopped) = courier_leg(c.time * BIKE_TILES_S as f64 + f01(h) as f64 * len as f64 * 2.0, len);
            let Some((x, y, dir, _)) = self.people.route_at(c.motor, pick, f, 0.7) else { continue };
            out.push(Figure {
                x,
                y,
                pose: Pose::Object,
                tone: 9,
                child: false,
                prop: if stopped { Prop::BikeB } else { Prop::BikeA },
                dir: if back { (dir + 2) % 4 } else { dir },
                open: false,
                lift: 0,
                gait: Gait::along(rode),
            });
        }
    }

    /// The day's deliveries: a van stops at the kerb and a courier carries a box
    /// to a door and back. Shared by the figures and the van.
    pub fn delivery_stops(&self, hour: f64, time: f64) -> Vec<DeliveryStop> {
        let mut stops = Vec::new();
        let wd = self.week_day();
        let ok_day = match wd {
            0 => false,
            6 => (10.0..14.0).contains(&hour),
            _ => (9.3..17.6).contains(&hour),
        };
        if !ok_day || self.people.living() < 10 || self.lots.is_empty() {
            return stops;
        }
        let seed = (self.seed as u32) ^ ((self.seed >> 32) as u32);
        let k = (self.people.living() / 220).clamp(1, 4);
        for s in 0..k as u32 {
            // A stop every 10 minutes or so, each in its own place.
            let cyc = 540.0 + 60.0 * s as f64;
            let t = time + s as f64 * 211.0;
            let n = (t / cyc).floor() as u32;
            let u = ((t - n as f64 * cyc) / cyc) as f32;
            let h = h3(seed, n.wrapping_add(s * 4099), 0xDE1);
            if f01(h) > 0.75 {
                continue;
            }
            // The pavement stretch the courier walks (a few tiles of a pavement
            // route, so it is a pavement in a town of kerb bands too), ending at a
            // door the camera sees.
            let mut found = None;
            'tries: for k in 0..6u32 {
                let pick = (h3(h, k, 0xDE2) >> 3) as usize;
                let Some((_, _, _, len)) = self.people.route_at(self.motor_traffic(), pick, 0.5, 0.5) else { continue };
                let f0 = f01(h3(h, k, 0xDE3)) * (1.0 - 3.5 / len).max(0.0);
                let (Some((sx, sy, _, _)), Some((ex, ey, _, _))) = (
                    self.people.route_at(self.motor_traffic(), pick, f0, 0.5),
                    self.people.route_at(self.motor_traffic(), pick, (f0 + 3.0 / len).min(1.0), 0.5),
                ) else { continue };
                for l in self.lots.iter() {
                    if !l.finished()
                        || l.front > 1
                        || !matches!(l.kind, LotKind::House | LotKind::Townhouse | LotKind::Apartment | LotKind::Shop | LotKind::Store | LotKind::Office)
                    {
                        continue;
                    }
                    let (dx, dy) = door_tile(l);
                    let (ddx, ddy) = (dx as f32 + 0.5 - ex, dy as f32 + 0.5 - ey);
                    if ddx * ddx + ddy * ddy <= 1.6 * 1.6 {
                        found = Some(((sx, sy), (ex, ey)));
                        break 'tries;
                    }
                }
            }
            let Some((start, door)) = found else { continue };
            let Some(lane) = self.nearest_lane((start.0.floor() as i32, start.1.floor() as i32)) else { continue };
            if (lane.0 - start.0.floor() as i32).abs() + (lane.1 - start.1.floor() as i32).abs() > 2 {
                continue;
            }
            // B252 stage C (D209): the round is somebody's job: a hand from
            // the works or a shop, at work by their plan (so seen nowhere
            // else). No hand on duty, no round. Picked once per stop, at its
            // start, so the courier does not change under the box.
            let who = if self.people.plans_ready() {
                let taken: Vec<u32> = stops.iter().filter_map(|s: &DeliveryStop| s.who).collect();
                let at = (hour - u as f64 * cyc / 3600.0).rem_euclid(24.0) as f32;
                match self.people.on_duty(&[JobKind::Factory, JobKind::Shop], h, at, (cyc / 3600.0) as f32, &taken, |id, p| p.kind == AgeGroup::Adult && !self.market_trader(id, p)) {
                    Some(id) => Some(id),
                    None => continue,
                }
            } else {
                None
            };
            stops.push(DeliveryStop { door, start, lane, u, who });
        }
        stops
    }

    /// The courier on foot: from the van to the door with a box, a knock, back.
    fn ll_couriers(&self, c: &Ctx, out: &mut Vec<Figure>) {
        for st in self.delivery_stops(c.hour, c.time) {
            let u = st.u;
            // 0.00-0.10 the van pulls in; 0.10-0.35 out to the door; 0.35-0.55 at
            // the door; 0.55-0.80 back; 0.80-1.00 the van leaves.
            let (x, y, pose, prop, dir) = if u < 0.10 || u > 0.80 {
                continue;
            } else if u < 0.35 {
                let q = (u - 0.10) / 0.25;
                (
                    st.start.0 + (st.door.0 - st.start.0) * q,
                    st.start.1 + (st.door.1 - st.start.1) * q,
                    Pose::Walk,
                    Prop::Box,
                    dir_vec(st.door.0 - st.start.0, st.door.1 - st.start.1),
                )
            } else if u < 0.55 {
                let wave = (u - 0.35) / 0.20 > 0.55;
                (st.door.0, st.door.1, if wave { Pose::Wave } else { Pose::Stand }, if wave { Prop::None } else { Prop::Box }, dir_vec(st.door.0 - st.start.0, st.door.1 - st.start.1))
            } else {
                let q = (u - 0.55) / 0.25;
                (
                    st.door.0 + (st.start.0 - st.door.0) * q,
                    st.door.1 + (st.start.1 - st.door.1) * q,
                    Pose::Walk,
                    Prop::None,
                    dir_vec(st.start.0 - st.door.0, st.start.1 - st.door.1),
                )
            };
            let tone = st.who.and_then(|id| self.people.list.get(id as usize)).map_or(9, crate::people::tone_of);
            out.push(Figure { x, y, pose, tone, child: false, prop, dir, open: false, lift: 0, gait: Gait::NONE,});
        }
    }

    /// The courier's van at the kerb, and a car with someone washing it.
    /// B241: the van must stand exactly where the courier's own legs are, so it
    /// is posed off the same clock `little_lives_into` gets — the motion clock,
    /// with the day's real offset on it.
    pub(crate) fn little_vehicles_into(&self, out: &mut Vec<Vehicle>) {
        let now = self.motion_smooth();
        let hour = ((now + self.clock_offset) / 3600.0).rem_euclid(24.0);
        for st in self.delivery_stops(hour, now) {
            // The van is there from just before the courier steps out until he is back.
            if st.u > 0.02 && st.u < 0.92 {
                out.push(crate::week::sched_vehicle(
                    VehicleKind::Van,
                    crate::traffic::style::DELIVERY_VAN,
                    vec![st.lane, st.lane],
                    0.0,
                    self.seed ^ 0xDE11 ^ (st.lane.0 as u64 * 131 + st.lane.1 as u64),
                ));
            }
        }
        for (lot, lane) in self.car_wash_spots(now) {
            out.push(crate::week::sched_vehicle(
                VehicleKind::Car,
                (h3(lot.seed, 1, 0xCA2) % 6) as u8,
                vec![lane, lane],
                0.0,
                self.seed ^ 0xCA2 ^ lot.seed as u64,
            ));
        }
    }

    // --- 5. gardens, car wash, window cleaner ---------------------------------

    /// Houses where someone is washing the car (Saturday and Sunday morning, a
    /// summer evening): the lot and the lane tile the car stands on.
    pub fn car_wash_spots(&self, time: f64) -> Vec<(&Lot, (i32, i32))> {
        let mut spots = Vec::new();
        let c = self.ll_ctx((time / 3600.0).rem_euclid(24.0), time);
        let ok = c.growing()
            && !c.wet
            && (c.weekend && (9.0..12.5).contains(&c.hour) || (17.5..19.5).contains(&c.hour) && c.wd != 0);
        if !ok {
            return spots;
        }
        let slot = (time / 1800.0).floor() as u32;
        for l in self.lots.iter() {
            if spots.len() >= 2 {
                break;
            }
            if !l.finished() || l.front > 1 || !matches!(l.kind, LotKind::House | LotKind::Townhouse) {
                continue;
            }
            let h = h3(l.seed, slot, 0xCA3);
            if h % 24 != 0 {
                continue;
            }
            let (dx, dy) = door_tile(l);
            // B252 stage C: someone of the house is in to wash it.
            if self.people.plans_ready() && self.car_washer(l, c.hour).is_none() {
                continue;
            }
            if let Some(lane) = self.nearest_lane((dx, dy)) {
                if (lane.0 - dx).abs() + (lane.1 - dy).abs() <= 2 {
                    spots.push((l, lane));
                }
            }
        }
        spots
    }

    /// B252 stage C: a shop hand who keeps the Saturday market stall (kept
    /// out of the couriers and cleaners: they are at the market).
    pub(crate) fn market_trader(&self, id: u32, p: &crate::people::Person) -> bool {
        p.job_kind == JobKind::Shop && crate::dayplan::roll(self.seed, id, 0, 1) < crate::dayplan::MARKET_TRADERS
    }

    /// B252 stage C: who of the house washes the car (at home by their plan).
    fn car_washer(&self, l: &Lot, hour: f64) -> Option<u32> {
        self.people.at_home_of(door_tile(l), h3(l.seed, 0, 0xCA4), hour as f32, &[])
    }

    /// Gardeners at the front of the houses and in the parks (spring to autumn,
    /// dry weather), and someone with a bucket beside a car.
    fn ll_gardens(&self, c: &Ctx, out: &mut Vec<Figure>) {
        if c.wet {
            return;
        }
        if c.growing() && (8.0..18.5).contains(&c.hour) {
            let slot = (c.time / 1500.0).floor() as u32;
            let mut shown = 0;
            for l in self.lots.iter() {
                if shown >= 8 {
                    break;
                }
                if !l.finished() || (l.front > 1 && l.kind != LotKind::Park) || !matches!(l.kind, LotKind::House | LotKind::Townhouse | LotKind::Park) {
                    continue;
                }
                let h = h3(l.seed, slot, 0x6A2);
                // B252 stage C: with day plans the parks' gardeners are the
                // residents at their posts (`works::work_figure`).
                if l.kind == LotKind::Park && self.people.plans_ready() {
                    continue;
                }
                if l.kind == LotKind::Park {
                    // The parks' gardener: a barrow, a hoe, at the edge of the lawn.
                    if f01(h) > 0.7 || l.w < 2 {
                        continue;
                    }
                    let t = c.time as f32;
                    let sx = l.x as f32 + 0.8 + (l.w as f32 - 1.6) * (0.5 + 0.35 * (0.05 * t + f01(h) * 6.0).sin());
                    out.push(Figure {
                        x: sx,
                        y: l.y as f32 + 0.9,
                        pose: if ((c.time / 8.0) as i64 & 1) == 0 { Pose::Work } else { Pose::Walk },
                        tone: 3,
                        child: false,
                        prop: Prop::Barrow,
                        // B158: facing the way it moves along the lawn's edge.
                        dir: if (0.05 * t + f01(h) * 6.0).cos() >= 0.0 { 0 } else { 2 },
                        open: true,
                        lift: 0,
                        gait: Gait::NONE,
                    });
                    shown += 1;
                    continue;
                }
                if h % 6 != 0 {
                    continue;
                }
                let (dx, dy) = door_tile(l);
                // B252 stage C (D209): the gardener is one of the house, in by
                // their plan (so not also out on the street).
                let mut tone = coat(h);
                if self.people.plans_ready() {
                    let Some(id) = self.people.at_home_of((dx, dy), h, c.hour as f32, &[]) else { continue };
                    if c.hour >= 17.5 {
                        continue;
                    }
                    tone = crate::people::tone_of(&self.people.list[id as usize]);
                }
                let (lat, _) = Self::ll_axes(l);
                let side = if (h >> 6) & 1 == 0 { 1.0f32 } else { -1.0 };
                out.push(Figure {
                    x: dx as f32 + 0.5 + lat.0 * side * 0.9,
                    y: dy as f32 + 0.5 + lat.1 * side * 0.9,
                    pose: Pose::Work,
                    tone,
                    child: false,
                    prop: Prop::Can,
                    dir: (l.front + 2) % 4,
                    open: false,
                    lift: 0,
                    gait: Gait::NONE,
                });
                shown += 1;
            }
        }
        // Washing the car, the car being the vehicle layer's.
        for (l, lane) in self.car_wash_spots(c.time) {
            let (dx, dy) = door_tile(l);
            // Beside the car: a step off the lane tile towards the door.
            let (lx, ly) = (lane.0 as f32 + 0.5, lane.1 as f32 + 0.5);
            let (x, y) = (lx + (dx as f32 + 0.5 - lx) * 0.9, ly + (dy as f32 + 0.5 - ly) * 0.9);
            let tone = match self.car_washer(l, c.hour) {
                Some(id) => crate::people::tone_of(&self.people.list[id as usize]),
                None => coat(l.seed),
            };
            out.push(Figure {
                x,
                y,
                pose: Pose::Work,
                tone,
                child: false,
                prop: Prop::Bucket,
                dir: dir_vec(lx - x, ly - y),
                open: false,
                lift: 0,
                gait: Gait::NONE,
            });
        }
    }

    /// The window cleaner: a ladder against a shop or office front, someone on it
    /// with a squeegee, a bucket at the foot, weekday mornings in dry weather.
    fn ll_cleaner(&self, c: &Ctx, out: &mut Vec<Figure>) {
        if c.weekend || c.wet || !(8.6..12.0).contains(&c.hour) {
            return;
        }
        let cyc = 1800.0;
        let n = (c.time / cyc).floor() as u32;
        let u = ((c.time - n as f64 * cyc) / cyc) as f32;
        // Twenty-five minutes at each building, then a pause to move the ladder.
        if u > 0.88 {
            return;
        }
        for s in 0..2u32 {
            let h = h3(c.seed, n.wrapping_add(s * 7919), 0xC1E);
            let mut idx = h as usize % self.lots.len();
            let mut pick = None;
            for _ in 0..60 {
                let l = &self.lots[idx];
                if l.finished() && matches!(l.kind, LotKind::Shop | LotKind::Store | LotKind::Office) && l.front < 2 {
                    pick = Some(l);
                    break;
                }
                idx = (idx + 1) % self.lots.len();
            }
            let Some(l) = pick else { continue };
            // B252 stage C (D209): the cleaner is a resident at work (a
            // shop's or a works' hand), the same one for the whole job.
            let mut tone = 8;
            if self.people.plans_ready() {
                let at = (c.hour - u as f64 * cyc / 3600.0) as f32;
                let Some(id) = self.people.on_duty(&[JobKind::Shop, JobKind::Factory], h, at, (cyc / 3600.0) as f32, &[], |id, p| p.kind == AgeGroup::Adult && !self.market_trader(id, p)) else { continue };
                tone = crate::people::tone_of(&self.people.list[id as usize]);
            }
            let (dx, dy) = door_tile(l);
            let (lat, out_v) = Self::ll_axes(l);
            let (x, y) = (dx as f32 + 0.5 + lat.0 * 1.2 - out_v.0 * 0.25, dy as f32 + 0.5 + lat.1 * 1.2 - out_v.1 * 0.25);
            if !self.ll_ok(x, y) {
                continue;
            }
            out.push(Figure { x, y, pose: Pose::Object, tone: 0, child: false, prop: Prop::Ladder, dir: l.front % 2, open: false, lift: 0, gait: Gait::NONE,});
            out.push(Figure {
                x: x - out_v.0 * 0.05,
                y: y - out_v.1 * 0.05,
                pose: Pose::Work,
                tone,
                child: false,
                prop: Prop::None,
                dir: (l.front + 2) % 4,
                open: false,
                // Up the ladder: 7 steps of 2 px.
                lift: 7,
                gait: Gait::NONE,
            });
            break;
        }
    }

    // --- 6. pigeons and foxes -----------------------------------------------------

    /// Foxes in the quiet streets, from late evening to first light. Each keeps to
    /// the pool of one street lamp (that is where a fox can be seen at night):
    /// it trots up and down the pavement under it, stops to sniff, and slips
    /// away when someone comes near.
    fn ll_foxes(&self, c: &Ctx, out: &mut Vec<Figure>) {
        let night = c.hour >= 22.0 || c.hour < 5.4;
        let dusk = (20.5..22.0).contains(&c.hour) || (5.4..6.3).contains(&c.hour);
        let lamps = &self.streetworks.lamps;
        if !(night || dusk) || lamps.is_empty() || self.lots.len() < 10 {
            return;
        }
        let n = (self.lots.len() / 90).clamp(1, 4);
        let around = out.len();
        for i in 0..n {
            let h = h3(c.seed, i as u32, 0xF0C);
            // Not every fox is out every night, and a night's fox has its own lamp.
            let hn = h3(c.seed ^ (c.day as u32).wrapping_mul(2654435761), i as u32, 0xF0D);
            if f01(hn) > 0.8 || (dusk && i > 0) {
                continue;
            }
            // A stretch of pavement under a street lamp: of three routes, the first
            // with a lit spot (the pavement band lies inside the lane tile, so the
            // routes, not the free tiles, are where a fox may go).
            let lit = |x: f32, y: f32| {
                let (tx, ty) = (x.floor() as i32, y.floor() as i32);
                (-1..=1).any(|dy| (-1..=1).any(|dx| lamps.contains(&(tx + dx, ty + dy))))
            };
            let mut beat = None;
            'picks: for k in 0..3u32 {
                let pick = (h3(hn, k, 0xF0E) >> 3) as usize;
                let Some((_, _, _, len)) = self.people.route_at(c.motor, pick, 0.5, 0.5) else { continue };
                let start = (f01(h3(hn, k, 0xF0F)) * 14.0) as u32;
                for q in 0..14u32 {
                    let f = ((start + q) % 14) as f32 / 14.0;
                    if let Some((x, y, _, _)) = self.people.route_at(c.motor, pick, f, 0.2) {
                        if lit(x, y) {
                            beat = Some((pick, f, len));
                            break 'picks;
                        }
                    }
                }
            }
            let Some((pick, f0, len)) = beat else { continue };
            // A beat of about three tiles each side of the lamp's spot.
            let reach = (1.5 / len).min(0.4);
            let (d, still) = paced(c.time, f01(h) as f64 * 300.0, 12.0, 6.0 + (h % 5) as f64, 0.36);
            let (u, back) = ping_pong(d, 2.0 * 1.5);
            let f = (f0 - reach + u * 2.0 * reach).clamp(0.0, 1.0);
            let Some((x, y, dir0, _)) = self.people.route_at(c.motor, pick, f, 0.2) else { continue };
            // Shy: somebody within three tiles and the fox is gone.
            let shy = out[..around].iter().any(|g| {
                g.pose != Pose::Object && (g.x - x) * (g.x - x) + (g.y - y) * (g.y - y) < 9.0
            });
            if shy {
                continue;
            }
            out.push(Figure {
                x,
                y,
                pose: Pose::Object,
                tone: 0,
                child: false,
                prop: if still { Prop::FoxStill } else { Prop::Fox },
                dir: if back { (dir0 + 2) % 4 } else { dir0 },
                open: false,
                lift: 0,
                gait: Gait::NONE,
            });
        }
    }

    /// Pigeon flocks on the squares and lawns, pecking about. When someone walks
    /// by they lift and flutter off, and settle again behind the walker: a
    /// flock's state is a function of the nearest walker's distance, so it
    /// needs no memory.
    /// B176: ease one flock's flush toward `target` (rise 3/s, fall 0.6/s of
    /// smooth time) and keep the last flight direction while it settles. A
    /// flock not seen for over a second starts again from the target (the view
    /// was not being drawn, so there is nothing on screen to be continuous with).
    fn pigeon_eased(&self, key: u64, target: f32, dir: (f32, f32), t: f64) -> (f32, (f32, f32)) {
        let Ok(mut g) = self.pigeon_ease.lock() else { return (target, dir) };
        let slot = match g.iter().position(|e| e.0 == key) {
            Some(i) => i,
            None => {
                if g.len() > 64 {
                    g.remove(0);
                }
                g.push((key, target, dir, t));
                return (target, dir);
            }
        };
        let e = &mut g[slot];
        let dt = t - e.3;
        if !(0.0..=1.0).contains(&dt) {
            *e = (key, target, dir, t);
            return (target, dir);
        }
        // B256: no time has passed, so nothing has turned. (Renormalising the
        // stored direction moved its last digit: two looks at one clock differed.)
        if dt == 0.0 {
            return (e.1, e.2);
        }
        let dt = dt as f32;
        let cur = e.1;
        let next = if target > cur { (cur + 3.0 * dt).min(target) } else { (cur - 0.6 * dt).max(target) };
        // The birds fly away from whoever flushed them, and turn (rather than
        // jump) when someone else becomes the nearest; once nobody is near they
        // come back down along the line they last flew.
        let unit = |v: (f32, f32)| {
            let l = (v.0 * v.0 + v.1 * v.1).sqrt();
            (l > 1e-4).then(|| (v.0 / l, v.1 / l))
        };
        if target > 0.0 {
            if let (Some(want), Some(have)) = (unit(dir), unit(e.2)) {
                let k = (4.0 * dt).min(1.0);
                let mixed = (have.0 + (want.0 - have.0) * k, have.1 + (want.1 - have.1) * k);
                // Straight behind: turn through the side instead of through zero.
                e.2 = unit(mixed).unwrap_or((-have.1, have.0));
            } else if let Some(want) = unit(dir) {
                e.2 = want;
            }
        }
        e.1 = next;
        e.3 = t;
        (next, e.2)
    }

    pub(crate) fn ll_pigeons(&self, c: &Ctx, out: &mut Vec<Figure>) {
        if !(6.5..19.5).contains(&c.hour) || (c.wet && c.hour > 0.0 && f01(h3(c.seed, c.day as u32, 0x91)) < 0.6) {
            return;
        }
        let walkers = out.len();
        let mut flocks = 0;
        let mut placed: Vec<Figure> = Vec::new();
        for l in self.lots.iter() {
            if flocks >= 8 {
                break;
            }
            let plaza = matches!(l.kind, LotKind::Landmark(LandmarkKind::Plaza));
            let ok = l.finished() && (plaza || l.kind == LotKind::Park || l.kind == LotKind::Church);
            if !ok {
                continue;
            }
            let h = h3(l.seed, 0, 0x91C);
            // A square always has its flock; a park has one a few days of five.
            if !plaza && h % 5 > 2 {
                continue;
            }
            let (cx, cy) = if l.kind == LotKind::Church {
                let (dx, dy) = door_tile(l);
                (dx as f32 + 0.5, dy as f32 + 0.5)
            } else {
                (l.x as f32 + l.w as f32 * (0.35 + 0.3 * f01(h >> 4)), l.y as f32 + l.h as f32 * (0.35 + 0.3 * f01(h >> 8)))
            };
            if !self.ll_ok(cx, cy) {
                continue;
            }
            // How close the nearest person is, and which way they are.
            let (mut near, mut ax, mut ay) = (99.0f32, 0.0f32, 0.0f32);
            for g in out[..walkers].iter() {
                // Only someone on the move flushes them; a crowd standing about does not.
                if g.pose != Pose::Walk {
                    continue;
                }
                let (ddx, ddy) = (cx - g.x, cy - g.y);
                let d2 = ddx * ddx + ddy * ddy;
                if d2 < near * near {
                    near = d2.sqrt();
                    ax = ddx;
                    ay = ddy;
                }
            }
            let target = ((2.4 - near) / 1.4).clamp(0.0, 1.0);
            // B176 (D168): the flock takes off quickly and settles slowly, but
            // never jumps: `target` is a step whenever the nearest walker stops,
            // sets off or changes, and the birds' place follows it.
            let (scare, (ax, ay)) = self.pigeon_eased(l.seed as u64, target, (ax, ay), c.time);
            let al = (ax * ax + ay * ay).sqrt().max(0.01);
            let birds = 4 + (h >> 12) as usize % 4;
            for b in 0..birds {
                let hb = h3(l.seed, b as u32, 0x91D);
                let a = f01(hb) * std::f32::consts::TAU;
                let r = 0.25 + f01(hb >> 8) * 0.75;
                let (px, py) = (cx + a.cos() * r, cy + a.sin() * r * 0.8);
                // Flushed away from the walker, and up.
                let (fx, fy) = (px + ax / al * scare * (1.2 + 1.5 * f01(hb >> 12)), py + ay / al * scare * (1.2 + 1.5 * f01(hb >> 12)));
                let up = scare * (6.0 + 5.0 * f01(hb >> 4));
                let flap = ((c.time * 5.0 + b as f64) as i64 & 1) == 0;
                let peck = ((c.time * 0.7 + f01(hb) as f64 * 9.0) as i64 & 3) == 0;
                let prop = if scare > 0.12 {
                    if flap {
                        Prop::PigeonFlyA
                    } else {
                        Prop::PigeonFlyB
                    }
                } else if peck {
                    Prop::PigeonPeck
                } else {
                    Prop::Pigeon
                };
                let (x, y) = if scare > 0.0 { (fx, fy) } else { (px, py) };
                if !self.ll_ok(x, y) {
                    continue;
                }
                placed.push(Figure {
                    x,
                    y,
                    pose: Pose::Object,
                    tone: 0,
                    child: false,
                    prop,
                    dir: if scare > 0.0 { dir_vec(ax, ay) } else { (hb >> 20) as u8 % 4 },
                    open: !matches!(l.kind, LotKind::Church),
                    lift: up as u8,
                    gait: Gait::NONE,
                });
            }
            flocks += 1;
        }
        out.extend(placed);
    }
}
