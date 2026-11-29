//! B195/D177: rooftop life — the residents on their own roofs.
//!
//! A block's roof garden at lunch, sunbathers round a tower's pool on a warm
//! Saturday, drinks under the string lights after work and a cosy party on a
//! Friday or Saturday night, joggers on a roof court at seven, a technician on
//! a working roof. Which roof carries which venue is the building's own
//! (`map::rooftop::venue`, the same rule the kit draws the furniture from);
//! this module says **when** a roof is in use and **who** is up there.
//!
//! * **Real rhythm.** Each venue has its sessions (weekday lunch, after work,
//!   the weekend day, the Friday/Saturday party, the early run) and each roof
//!   rolls, per day, whether it holds one, and when it starts and ends. Summer
//!   is busier than winter (the calendar's season).
//! * **Weather.** Nobody goes up in rain or snow, in the cold (under about
//!   10 °C), in a gale or a storm, or with snow lying. A technician still
//!   does the plant on a dry day.
//! * **The residents themselves.** The people on a roof are the building's own
//!   residents (or, on an office, its staff) whose day plan has them indoors
//!   there at that hour, so nobody is drawn twice. A party with more guests
//!   than the building has free residents fills up with friends from
//!   elsewhere (anonymous figures, the town's coats).
//! * **Arriving and leaving.** Everyone comes out of the stair hut's door one
//!   after another and walks to their place, and walks back to the door to
//!   leave; the walk is smooth (a pure function of the clock, D168).
//!
//! Like `week` and `streetlife`, nothing is stored: every figure is a function
//! of the clock, the seed and what is built, so a reload shows the same party.

use map::rooftop::{self, Act, Class, Spot, Venue};

use crate::people::{Figure, Gait, Pose, Prop, ROOF_LIFT};
use crate::{Lot, LotKind, Sim};

/// Walking pace on a roof, in lot tiles per hour (the street's own pace).
const WALK_TPH: f64 = crate::dayplan::WALK_TILES_PER_HOUR as f64;
/// A jog round the ring, in deck laps per hour.
const LAPS_PER_HOUR: f64 = 150.0;

/// One gathering on one roof: when, how many, and what kind.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Session {
    pub start: f64,
    pub end: f64,
    pub crowd: usize,
    pub kind: SessionKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionKind {
    Lunch,
    Day,
    Evening,
    Party,
    Run,
    Plant,
}

impl SessionKind {
    pub fn name(self) -> &'static str {
        match self {
            SessionKind::Lunch => "lunch",
            SessionKind::Day => "day",
            SessionKind::Evening => "evening drinks",
            SessionKind::Party => "party",
            SessionKind::Run => "morning run",
            SessionKind::Plant => "maintenance",
        }
    }
}

/// The class a lot is for the rooftop rule.
pub fn class_of(l: &Lot) -> Option<Class> {
    match l.kind {
        LotKind::Apartment => Some(Class::Apartment),
        LotKind::Office => Some(Class::Office),
        LotKind::Tower => Some(Class::Tower),
        _ => None,
    }
}

/// The venue a lot's roof carries (the shared rule), for a finished lot.
pub fn venue_of(l: &Lot) -> Option<Venue> {
    if !l.finished() {
        return None;
    }
    rooftop::venue(class_of(l)?, l.storeys, l.style, l.seed, l.w, l.h)
}

fn roll(seed: u32, day: i64, salt: u64) -> f64 {
    rooftop::roll(seed ^ (day as u32).wrapping_mul(0x9E37_79B9), salt ^ ((day as u64) << 20)) as f64
}

/// The weather and the season on the roofs: 0 (nobody goes up) .. 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoofSky {
    /// Fair: dry, calm, mild. 0 shuts every social venue.
    pub fair: f64,
    /// The calendar's season, 0 winter .. 1 midsummer.
    pub season: f64,
    /// Dry and calm enough for a technician (cold is fine).
    pub workable: bool,
}

/// Which sessions a venue holds on a day (`dow` 0 = Sunday), before the
/// weather: the rhythm. `seed` is the lot's.
pub fn sessions(v: Venue, class: Class, seed: u32, day: i64, dow: i64) -> Vec<(Session, f64)> {
    let weekend = dow == 0 || dow == 6;
    let party_night = dow == 5 || dow == 6;
    let r = |salt: u64| roll(seed, day, salt);
    let span = |salt: u64, a: f64, b: f64| a + (b - a) * r(salt);
    let crowd = |salt: u64, lo: usize, hi: usize| lo + ((hi - lo + 1) as f64 * r(salt)) as usize;
    let mut out = Vec::new();
    let mut add = |start: f64, end: f64, crowd: usize, kind: SessionKind, p: f64| {
        out.push((Session { start, end, crowd, kind }, p));
    };
    let office = class == Class::Office;
    match v {
        Venue::Garden => {
            if !weekend {
                let s = span(1, 12.0, 12.4);
                add(s, s + span(2, 0.8, 1.2), crowd(3, 2, 5), SessionKind::Lunch, if office { 0.30 } else { 0.18 });
                if !office {
                    let s = span(4, 18.2, 19.0);
                    add(s, s + span(5, 1.0, 1.8), crowd(6, 2, 4), SessionKind::Evening, 0.12);
                }
            } else if !office {
                let s = span(7, 10.0, 12.5);
                add(s, s + span(8, 3.0, 5.0), crowd(9, 2, 6), SessionKind::Day, 0.20);
                // A weekend evening out on the beds with a drink.
                let s = span(41, 17.5, 18.5);
                add(s, s + span(42, 1.5, 2.5), crowd(43, 2, 5), SessionKind::Evening, 0.14);
            }
        }
        Venue::Bar => {
            if party_night {
                // Early drinks as the sun goes down, then the party.
                let s = span(44, 17.0, 17.8);
                add(s, s + span(45, 1.6, 2.4), crowd(46, 3, 6), SessionKind::Evening, 0.16);
                // The weekend's party: a cosy crowd under the lights.
                let s = span(10, 19.8, 20.8);
                add(s, span(11, 24.6, 25.8), crowd(12, 6, 15), SessionKind::Party, 0.42);
            } else if dow != 0 {
                let s = span(13, 17.4, 18.4);
                add(s, s + span(14, 2.0, 3.5), crowd(15, 3, 7), SessionKind::Evening, 0.16);
            } else {
                let s = span(16, 14.0, 16.0);
                add(s, s + span(17, 2.5, 4.0), crowd(18, 3, 6), SessionKind::Day, 0.16);
            }
            if !weekend && office {
                let s = span(19, 12.0, 12.4);
                add(s, s + 1.0, crowd(20, 2, 4), SessionKind::Lunch, 0.14);
            }
        }
        Venue::Pool => {
            if weekend {
                let s = span(21, 10.5, 12.0);
                add(s, s + span(22, 4.0, 6.5), crowd(23, 3, 7), SessionKind::Day, 0.27);
                if dow == 6 {
                    let s = span(24, 20.0, 21.0);
                    add(s, span(25, 23.5, 24.8), crowd(26, 6, 12), SessionKind::Party, 0.22);
                }
            } else {
                let s = span(27, 16.5, 18.0);
                add(s, s + span(28, 1.5, 2.5), crowd(29, 2, 4), SessionKind::Evening, 0.16);
            }
        }
        Venue::Sports => {
            let s = span(30, 6.4, 7.0);
            add(s, s + span(31, 0.8, 1.5), crowd(32, 1, 3), SessionKind::Run, 0.24);
            if !weekend && office {
                let s = span(33, 12.0, 12.3);
                add(s, s + span(34, 0.8, 1.1), crowd(35, 2, 4), SessionKind::Lunch, 0.26);
            } else if weekend {
                let s = span(36, 10.0, 14.0);
                add(s, s + span(37, 1.5, 3.0), crowd(38, 2, 4), SessionKind::Day, 0.24);
            }
        }
        Venue::Working => {
            if !weekend {
                let s = span(39, 9.5, 13.0);
                add(s, s + span(40, 1.0, 2.5), 1, SessionKind::Plant, 0.10);
            }
        }
    }
    out
}

/// The session a roof holds at `hour` on `day` under this sky, if any (a party
/// that runs past midnight belongs to the day before).
pub fn session_at(v: Venue, class: Class, seed: u32, day: i64, hour: f64, sky: RoofSky) -> Option<Session> {
    for (d, h) in [(day, hour), (day - 1, hour + 24.0)] {
        let dow = (d + 3).rem_euclid(7);
        for (k, (s, p)) in sessions(v, class, seed, d, dow).into_iter().enumerate() {
            if !(s.start..s.end).contains(&h) {
                continue;
            }
            let p = if s.kind == SessionKind::Plant {
                if sky.workable { p } else { 0.0 }
            } else {
                // Summer is busier; a mild spring evening still brings some up.
                p * sky.fair * (0.45 + 0.55 * sky.season)
            };
            if roll(seed, d, 0x500 + k as u64) < p {
                return Some(s.shift(d - day));
            }
        }
    }
    None
}

impl Session {
    /// Express a session of another day in today's hours.
    fn shift(self, days: i64) -> Session {
        let k = days as f64 * 24.0;
        Session { start: self.start + k, end: self.end + k, ..self }
    }
}

/// Where one guest is at `hour`: the walk out of the hut, the spot, the walk
/// back. `k` is the guest's place in the arrival order.
fn guest(s: &Session, k: usize, n: usize, hour: f64, door: (f32, f32), spot: (f32, f32), lot: &Lot, seed: u32) -> Option<(f32, f32, Option<u8>, f32)> {
    let dur = (s.end - s.start).max(0.2);
    // Arrivals spread over the first fifth, leavings over the last (a party
    // fills up and thins out); everyone keeps at least half the session.
    let gap = (dur * 0.2 / n.max(1) as f64).min(0.15);
    let jit = rooftop::roll(seed, 0x600 + k as u64) as f64;
    let arrive = s.start + gap * (k as f64 + 0.6 * jit);
    let leave = s.end - gap * ((n - 1 - k.min(n - 1)) as f64 + 0.6 * (1.0 - jit)) * 0.8;
    if hour < arrive || hour >= leave {
        return None;
    }
    let (dx, dy) = ((spot.0 - door.0) * lot.w as f32, (spot.1 - door.1) * lot.h as f32);
    let dist = (dx * dx + dy * dy).sqrt() as f64;
    let walk = dist / WALK_TPH;
    let lerp = |f: f64| (door.0 + (spot.0 - door.0) * f as f32, door.1 + (spot.1 - door.1) * f as f32);
    if hour < arrive + walk {
        let f = (hour - arrive) / walk.max(1e-6);
        let (u, v) = lerp(f);
        return Some((u, v, Some(dir_of(dx, dy)), (f * dist) as f32));
    }
    if hour >= leave - walk {
        let f = (leave - hour) / walk.max(1e-6);
        let (u, v) = lerp(f);
        return Some((u, v, Some(dir_of(-dx, -dy)), ((1.0 - f) * dist) as f32));
    }
    Some((spot.0, spot.1, None, 0.0))
}

fn dir_of(dx: f32, dy: f32) -> u8 {
    if dx.abs() >= dy.abs() {
        if dx >= 0.0 { 0 } else { 2 }
    } else if dy >= 0.0 {
        1
    } else {
        3
    }
}

/// The figure at a spot, by what the spot is for. `t` is seconds in the day
/// (the dancing sways, the gardener waters, the ball goes round).
fn at_spot(sp: &Spot, k: usize, t: f64) -> (Pose, Prop, u8) {
    match sp.act {
        Act::Sit | Act::Lounge => (Pose::Sit, Prop::None, sp.dir),
        Act::Stand => (Pose::Stand, Prop::None, sp.dir),
        Act::Chat => (Pose::Chat, Prop::None, sp.dir),
        Act::Garden => (Pose::Work, Prop::Can, sp.dir),
        Act::Serve => (Pose::Work, Prop::None, sp.dir),
        Act::Fix => (Pose::Work, Prop::Bucket, sp.dir),
        Act::Play => (Pose::Play, if k == 0 { Prop::Ball } else { Prop::None }, sp.dir),
        Act::Dance => {
            // Gentle dancing: a slow sway between a wave and a step, turning
            // now and then — every few seconds, not every frame.
            let beat = ((t / 1.6) as i64 + k as i64 * 3) as u64;
            let pose = if beat % 3 == 0 { Pose::Wave } else if beat % 3 == 1 { Pose::Chat } else { Pose::Stand };
            let dir = ((sp.dir as u64 + beat / 4) % 4) as u8;
            (pose, Prop::None, dir)
        }
        Act::Jog => (Pose::Run, Prop::None, sp.dir),
    }
}

/// The ring a jogger runs, in deck fractions, `a` laps along.
fn ring(a: f64) -> (f32, f32, u8) {
    let f = a.rem_euclid(1.0) as f32 * 4.0;
    let (lo, hi) = (0.10f32, 0.90f32);
    let side = f.floor() as i32;
    let g = f - side as f32;
    match side {
        0 => (lo + (hi - lo) * g, lo, 0),
        1 => (hi, lo + (hi - lo) * g, 1),
        2 => (hi - (hi - lo) * g, hi, 2),
        _ => (lo, hi - (hi - lo) * g, 3),
    }
}

impl Sim {
    /// The roofs' weather and season, from what the wallpaper told the sim.
    pub fn roof_sky(&self) -> RoofSky {
        let mood = self.rail.isles.mood;
        let p = &self.people;
        let wet = p.wet;
        let calm = p.shelter < 0.2 && mood.storm < 0.5 && !p.no_umbrellas;
        let lying = self.snow_cm > 0.5;
        // `warm` is 0 at 10 °C and below: too cold to sit out on a roof.
        let mild = ((mood.warm as f64) / 0.15).clamp(0.0, 1.0);
        let fair = if wet || !calm || lying { 0.0 } else { mild };
        RoofSky { fair, season: mood.season as f64, workable: !wet && calm }
    }

    /// The roofs with a venue: (lot index, venue, class).
    pub fn venue_roofs(&self) -> Vec<(usize, Venue, Class)> {
        self.lots
            .iter()
            .enumerate()
            .filter_map(|(i, l)| Some((i, venue_of(l)?, class_of(l)?)))
            .collect()
    }

    /// B195: the roofs in use at `hour` (sim day from the clock): (lot index,
    /// venue, session). For the figures, the counts and the feed.
    pub fn active_roofs(&self, hour: f64) -> Vec<(usize, Venue, Session)> {
        let day = self.roof_day();
        let sky = self.roof_sky();
        // B195 r2: no rooftop bar or pool before the town era.
        let town = self.era() >= crate::Era::Town;
        self.venue_roofs()
            .into_iter()
            .filter(|&(_, v, _)| town || !matches!(v, Venue::Bar | Venue::Pool))
            .filter_map(|(i, v, c)| session_at(v, c, self.lots[i].seed, day, hour, sky).map(|s| (i, v, s)))
            .collect()
    }

    fn roof_day(&self) -> i64 {
        ((self.motion_smooth() + self.clock_offset) / 86400.0).floor() as i64
    }

    /// B195: everyone on a roof right now, into the frame's figure buffer.
    pub fn rooftop_figures_into(&self, hour: f64, time: f64, out: &mut Vec<Figure>) {
        if std::env::var("B195_OFF").is_ok() {
            return;
        }
        let t = time.rem_euclid(86_400.0);
        for (i, v, s) in self.active_roofs(hour) {
            let lot = &self.lots[i];
            // B195 r2: the roof's lights are on for the whole session (the
            // renderer paints its string lights and pool glow after dark).
            let lay = rooftop::layout(v, rooftop::variant(lot.seed) as u32);
            let door = lay.door;
            let spots = session_spots(&lay, v, s.kind, lot.w, lot.h);
            let guests = self.roof_guests(lot, &s, hour, spots.len());
            // B252 stage C: a roof with nobody of its own up there is shut.
            if guests.is_empty() {
                continue;
            }
            if v.social() {
                let (x, y) = rooftop::deck_to_lot(0.5, 0.5, lot.x, lot.y, lot.w, lot.h);
                out.push(Figure {
                    x,
                    y,
                    pose: Pose::Object,
                    tone: 0,
                    child: false,
                    prop: Prop::RoofLights,
                    dir: 0,
                    open: false,
                    lift: ROOF_LIFT,
                    gait: Gait::NONE,
                });
            }
            let n = guests.len();
            for (k, &tone) in guests.iter().enumerate() {
                let sp = if s.kind == SessionKind::Run {
                    Spot { u: 0.1, v: 0.5, act: Act::Jog, dir: 1 }
                } else {
                    // One person per spot, in the layout's fill order.
                    match spots.get(k) {
                        Some(sp) => *sp,
                        None => continue,
                    }
                };
                // Joggers come out to the ring and run it.
                let target = if sp.act == Act::Jog { (0.10, 0.5) } else { (sp.u, sp.v) };
                let Some((u, vv, walking, dist)) = guest(&s, k, n, hour, door, target, lot, lot.seed ^ (k as u32) << 8) else {
                    continue;
                };
                let (u, vv, pose, prop, dir, gait) = match walking {
                    Some(d) => (u, vv, Pose::Walk, Prop::None, d, Gait::along(dist)),
                    None if sp.act == Act::Jog => {
                        let laps = (hour - s.start) * LAPS_PER_HOUR / (lot.w + lot.h).max(2) as f64 + k as f64 * 0.31;
                        let (ru, rv, d) = ring(laps);
                        (ru, rv, Pose::Run, Prop::None, d, Gait::along((t * 0.33) as f32 + k as f32))
                    }
                    None => {
                        let (pose, prop, d) = at_spot(&sp, k, t);
                        (u, vv, pose, prop, d, Gait::NONE)
                    }
                };
                let (x, y) = rooftop::deck_to_lot(u, vv, lot.x, lot.y, lot.w, lot.h);
                out.push(Figure {
                    x,
                    y,
                    pose,
                    tone,
                    child: false,
                    prop,
                    dir,
                    open: false,
                    lift: ROOF_LIFT,
                    gait,
                });
            }
        }
    }

    /// Who is on this roof for this session: the building's own people whose
    /// plan has them indoors here at this hour (their coats), then friends
    /// from elsewhere for a party. A technician wears the hi-vis.
    fn roof_guests(&self, lot: &Lot, s: &Session, hour: f64, room: usize) -> Vec<u8> {
        if s.kind == SessionKind::Plant {
            // B252 stage D: the technician is a resident at work (a works,
            // office or building hand) for the whole visit, in the hi-vis;
            // nobody on shift, nobody on the roof.
            if self.people.plans_ready() {
                let key = lot.seed ^ (self.roof_day() as u32).wrapping_mul(0x7EC4);
                let on = self.people.on_duty(
                    &[crate::people::JobKind::Factory, crate::people::JobKind::Construction, crate::people::JobKind::Office],
                    key,
                    s.start as f32,
                    (s.end - s.start) as f32,
                    &[],
                    |_, p| p.kind == crate::people::AgeGroup::Adult,
                );
                if on.is_none() {
                    return Vec::new();
                }
            }
            return vec![8];
        }
        let door = crate::people::door_tile(lot);
        let mut out = Vec::with_capacity(s.crowd);
        if let Some(ids) = self.people.roof_roster.get(&door) {
            // Start somewhere different each day so it is not always the same
            // two neighbours up there.
            let start = (rooftop::roll(lot.seed, self.roof_day() as u64) * ids.len() as f32) as usize;
            for j in 0..ids.len() {
                if out.len() >= s.crowd {
                    break;
                }
                let id = ids[(start + j) % ids.len()] as usize;
                let Some(p) = self.people.list.get(id) else { continue };
                if !p.alive() || p.kind == crate::people::AgeGroup::Child {
                    continue;
                }
                let here = match self.people.resident_at(id, hour as f32) {
                    Some((crate::dayplan::Where::At(crate::dayplan::Place::Home, _), _)) => p.home == Some(door),
                    Some((crate::dayplan::Where::At(crate::dayplan::Place::Work, _), _)) => p.job == Some(door),
                    _ => false,
                };
                if here {
                    out.push(crate::people::tone_of(p));
                }
            }
        }
        // A party is the residents and their friends (B252 stage C: the
        // friends are real visitors, residents whose plan has them at a home in
        // this building now; nobody is made up to fill a deck) — as many as the
        // deck holds with one person to a spot and no two heads overlapping
        // (`session_spots`): a big party only on a big deck. Joggers run the
        // ring and need no spot.
        if let Some(ids) = self.people.roof_roster.get(&door) {
            for &host in ids {
                if out.len() >= s.crowd {
                    break;
                }
                if self.people.list.get(host as usize).and_then(|p| p.home) != Some(door) {
                    continue;
                }
                for &g in self.people.guests_of(host) {
                    if out.len() >= s.crowd {
                        break;
                    }
                    if matches!(
                        self.people.resident_at(g as usize, hour as f32),
                        Some((crate::dayplan::Where::At(crate::dayplan::Place::Friend(h), _), _)) if h == host
                    ) {
                        out.push(crate::people::tone_of(&self.people.list[g as usize]));
                    }
                }
            }
        }
        let room = if s.kind == SessionKind::Run { s.crowd } else { room };
        out.truncate(room);
        out
    }
}

/// B195 r2: the spots a session's crowd stands on, in fill order: the ones its
/// kind uses (a party skips the gardeners' beds, maintenance is at the plant),
/// thinned so that no two heads overlap on this lot's deck (`map::rooftop::spaced`).
pub fn session_spots(lay: &rooftop::Layout, v: Venue, kind: SessionKind, lw: i32, lh: i32) -> Vec<Spot> {
    let use_it = |sp: &Spot| match kind {
        SessionKind::Party => !matches!(sp.act, Act::Garden | Act::Jog | Act::Fix),
        SessionKind::Plant => sp.act == Act::Fix,
        SessionKind::Evening if v == Venue::Garden => sp.act != Act::Garden,
        _ => sp.act != Act::Jog && sp.act != Act::Fix,
    };
    let cand: Vec<Spot> = lay.spots.iter().copied().filter(use_it).collect();
    let (dw, dh) = rooftop::deck_tiles(lw, lh);
    rooftop::spaced(&cand, lay.door, dw, dh).into_iter().map(|i| cand[i]).collect()
}

/// The feed's line for the first roof people go up to (B195).
pub fn first_line(v: Venue) -> &'static str {
    match v {
        Venue::Garden => "the first roof garden is planted on top of a block: tomatoes and a bench above the traffic",
        Venue::Bar => "the first rooftop bar opens, string lights strung over the parapet",
        Venue::Pool => "a pool deck opens on a tower roof: the first swim above the streets",
        Venue::Sports => "a court is painted on a roof, with a joggers' ring round its edge",
        Venue::Working => "the roofs fill with tanks and plant",
    }
}

impl Sim {
    /// B195: the weekend on the roofs, told once a day at most: Friday and
    /// Saturday nights' parties (or the rain that sends them in), and the
    /// weekend's sunbathers and gardeners. Called once an hour.
    pub(crate) fn rooftop_story(&mut self) {
        let day = self.roof_day();
        let hour = ((self.motion_time() + self.clock_offset) / 3600.0).rem_euclid(24.0);
        let dow = (day + 3).rem_euclid(7);
        let (told_day, mut bits) = self.firsts_roof_told();
        if told_day != day {
            bits = 0;
        }
        let pick = |n: u64, k: usize| (rooftop::roll(self.seed as u32 ^ day as u32, n) * k as f32) as usize % k;
        let mut line: Option<(u8, String)> = None;
        if (dow == 5 || dow == 6) && (21.0..22.0).contains(&hour) && bits & 1 == 0 {
            let bars = self.venue_roofs().iter().filter(|r| matches!(r.1, Venue::Bar | Venue::Pool)).count();
            let parties = self.active_roofs(hour).iter().filter(|r| r.2.kind == SessionKind::Party).count();
            if parties >= 1 {
                let night = if dow == 5 { "Friday" } else { "Saturday" };
                let t = [
                    format!("string lights are on over {parties} rooftops: the {night} parties have started"),
                    format!("music drifts down from {parties} roofs — a {night} night up above the streets"),
                    format!("{parties} rooftop parties tonight; the stair doors keep opening as the guests arrive"),
                ];
                line = Some((1, t[pick(1, 3)].clone()));
            } else if bars > 0 && self.roof_sky().fair == 0.0 {
                let t = [
                    format!("the weather sends the {night} rooftop parties indoors", night = if dow == 5 { "Friday" } else { "Saturday" }),
                    "the string lights shine over empty roofs: nobody goes up in this weather".to_string(),
                ];
                line = Some((1, t[pick(2, 2)].clone()));
            }
        }
        if (dow == 0 || dow == 6) && (13.0..14.0).contains(&hour) && bits & 2 == 0 {
            let up = self.active_roofs(hour).iter().filter(|r| r.2.kind == SessionKind::Day).count();
            if up >= 3 {
                let t = [
                    format!("sunbathers and gardeners are up on {up} roofs this afternoon"),
                    format!("a fine weekend: {up} roof gardens and pool decks are busy"),
                ];
                line = Some((2, t[pick(3, 2)].clone()));
            }
        }
        if let Some((bit, text)) = line {
            self.set_roof_told(day, bits | bit);
            self.push_story(text);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FAIR: RoofSky = RoofSky { fair: 1.0, season: 1.0, workable: true };
    const WET: RoofSky = RoofSky { fair: 0.0, season: 1.0, workable: false };

    #[test]
    fn nobody_goes_up_in_the_rain_but_somebody_does_on_a_fine_saturday_night() {
        let mut fine = 0;
        for seed in 0..400u32 {
            // Day 3 is a Saturday ((3 + 3) % 7 == 6).
            assert_eq!(session_at(Venue::Bar, Class::Tower, seed, 3, 21.5, WET), None);
            if session_at(Venue::Bar, Class::Tower, seed, 3, 21.5, FAIR).is_some() {
                fine += 1;
            }
        }
        assert!(fine > 80, "{fine}");
    }

    #[test]
    fn a_party_is_a_weekend_night_and_runs_past_midnight() {
        let mut parties = 0;
        for seed in 0..400u32 {
            // Tuesday night: drinks maybe, never a party.
            if let Some(s) = session_at(Venue::Bar, Class::Apartment, seed, 0, 21.0, FAIR) {
                assert_ne!(s.kind, SessionKind::Party);
            }
            // Saturday 00:30 is Friday's party.
            if let Some(s) = session_at(Venue::Bar, Class::Apartment, seed, 3, 0.5, FAIR) {
                assert_eq!(s.kind, SessionKind::Party);
                assert!((6..=15).contains(&s.crowd));
                assert!(s.start < 0.0 && s.end > 0.5, "{s:?}");
                parties += 1;
            }
        }
        assert!(parties > 50, "{parties}");
    }

    #[test]
    fn summer_is_busier_than_winter() {
        let count = |season: f64| {
            let sky = RoofSky { fair: 1.0, season, workable: true };
            (0..2000u32).filter(|&s| session_at(Venue::Garden, Class::Apartment, s, 3, 13.0, sky).is_some()).count()
        };
        assert!(count(1.0) > count(0.0) * 3 / 2, "{} {}", count(1.0), count(0.0));
    }

    #[test]
    fn a_guest_walks_out_of_the_hut_and_back() {
        let lot = Lot {
            x: 0,
            y: 0,
            w: 2,
            h: 2,
            level: 1,
            kind: LotKind::Tower,
            storeys: 20,
            style: 3,
            seed: 9,
            front: 0,
            stage: crate::Stage::Finished,
            stage_end: 0.0,
            started: 0.0,
        };
        let s = Session { start: 20.0, end: 23.0, crowd: 6, kind: SessionKind::Party };
        let door = (0.2, 0.3);
        let spot = (0.7, 0.7);
        assert!(guest(&s, 0, 6, 19.9, door, spot, &lot, 1).is_none());
        let mut last: Option<(f32, f32)> = None;
        let mut seen_walk = false;
        let mut h = 20.0;
        while h < 21.0 {
            if let Some((u, v, w, _)) = guest(&s, 0, 6, h, door, spot, &lot, 1) {
                if w.is_some() {
                    seen_walk = true;
                }
                if let Some(p) = last {
                    // Smooth (D168): at 30 fps never more than a hundredth of
                    // the deck a frame.
                    assert!((u - p.0).abs() < 0.01 && (v - p.1).abs() < 0.01, "{p:?} -> {u},{v}");
                }
                last = Some((u, v));
            }
            h += 1.0 / (30.0 * 3600.0);
        }
        assert!(seen_walk);
        assert_eq!(last, Some(spot));
        assert!(guest(&s, 5, 6, 22.999, door, spot, &lot, 1).is_none() || guest(&s, 0, 6, 22.999, door, spot, &lot, 1).is_none());
    }

    #[test]
    fn the_jog_ring_is_continuous() {
        let mut p = ring(0.0);
        for i in 1..4000 {
            let q = ring(i as f64 / 4000.0);
            assert!((q.0 - p.0).abs() < 0.01 && (q.1 - p.1).abs() < 0.01);
            p = q;
        }
    }
}
