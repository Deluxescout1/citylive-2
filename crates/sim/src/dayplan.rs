//! A resident's day as a short list of trips (B120/D118).
//!
//! The plan is **generated on demand from (world seed, resident id, day)** and
//! never stored: the same inputs give the same plan on every machine, after a
//! save and a load, and on a replay. A plan holds at most [`MAX_TRIPS`] trips;
//! each is `Trip { depart, from, to, purpose, mode }`. Where the resident is
//! at any hour follows from the plan and how long each trip takes (the length
//! of its route over a walking or driving speed), which the caller supplies.
//!
//! Shifts differ by trade: offices keep nine to five, the works run an early
//! and a late shift, shops open late and close later, and the police, fire,
//! medical and transit trades rotate through days, evenings and nights, which
//! is what gives the town real rush hours and a night shift.

use crate::people::{AgeGroup, JobKind, Person};

pub const MAX_TRIPS: usize = 16;

/// B252 (D209): `Place::Venue(k)` with `k < DOORS` is one of the three nearest
/// parks or plazas (any venue in a town with none); `DOORS..DOORS + 3` are the
/// three nearest doors (a shop, a cafe, the hall, a counter).
pub const DOORS: u8 = 3;
/// B252 stage C: `Place::Venue(MARKET)` is the Saturday market's square
/// (set with the day's plans; see `People::venue_index`).
pub const MARKET: u8 = 7;

/// Walking pace on the pavement, in tiles per sim hour: 0.2 tiles a second —
/// the walking pace [`crate::people::WALK_TILES_S`] declares, and a real walk
/// (B241/D192: 1.24 m/s on the 6.22 m tile of the person ruler, 1.40 m/s on
/// the 7 m terrain tile of `worldscale::PX_PER_M_EDGE`; both inside the
/// brief's 1.2-1.5 m/s). B120b round 2 set it to 470 (0.13 tiles/s) against
/// the old single clock, which walked at about 0.9 m/s — a stroll, not a
/// walk; B163 §3 and B209 asked for the real pace again.
pub const WALK_TILES_PER_HOUR: f32 = 720.0;
/// A car's pace, in tiles per sim hour (traffic is the other clock; this only
/// fixes when the driver is "there" for the plan).
pub const CAR_TILES_PER_HOUR: f32 = 600.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Purpose {
    Work,
    School,
    Shop,
    Errand,
    Leisure,
    Visit,
    /// B120b: out of the office at midday: a walk, or to the shops and back.
    Lunch,
    /// B120b: a coffee or a bite from the nearest counter, there and back.
    Coffee,
    /// B120b: a walk for its own sake (out along a street and back).
    Stroll,
    /// B120b: the dog's walk.
    Dog,
    /// B120b: an evening out.
    Evening,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Walk,
    Car,
}

/// A place a trip starts or ends. `Venue(k)` is the k-th of the resident's
/// habitual places (see [`venue_pick`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Place {
    Home,
    Work,
    Venue(u8),
    /// B252 stage C (D209): a friend's home, by the host's resident id. The
    /// plan writes [`NO_HOST`]; `People::make_plans` picks a neighbour who is
    /// in for the whole visit, or turns the visit into the old outing (the
    /// trip's `vk` names that venue).
    Friend(u32),
}

/// B252 stage C: a visit whose host is not chosen yet.
pub const NO_HOST: u32 = u32::MAX;

impl Place {
    /// Out of the house somewhere that is not work: a venue or a friend's.
    pub fn is_out(self) -> bool {
        matches!(self, Place::Venue(_) | Place::Friend(_))
    }
}

/// No cached route for this trip (a car trip, or a pair that did not route).
pub const NO_ROUTE: u32 = u32::MAX;
/// Set on `Trip::route` when the route is walked from its far end to its start.
pub const REVERSED: u32 = 0x8000_0000;

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Trip {
    /// Hour of the day (may exceed 24 for a trip that runs past midnight).
    pub depart: f32,
    /// How long it takes, in hours: route length over the pace of its mode.
    /// Filled in once the routes are known (`People::finish_plans`).
    pub dur: f32,
    /// Index into the route cache, with [`REVERSED`] when walked backwards.
    pub route: u32,
    pub from: Place,
    pub to: Place,
    pub purpose: Purpose,
    pub mode: Mode,
    /// B120b: a loop (`from == to`): how far out along the way to the venue
    /// `vk` the walker goes before turning back, in 1/255ths. 0 for a trip
    /// that goes somewhere.
    pub turn: u8,
    pub vk: u8,
    /// B281: the tile of the venue this trip goes to or comes from (filled in
    /// with the route), so a visit stays where it is when the town's list of
    /// places changes under it. `i16::MIN` = none.
    pub vt: (i16, i16),
}

#[derive(Clone, Copy, Debug)]
pub struct DayPlan {
    pub trips: [Trip; MAX_TRIPS],
    pub n: u8,
}

impl DayPlan {
    pub fn as_slice(&self) -> &[Trip] {
        &self.trips[..self.n as usize]
    }
}

const BLANK: Trip = Trip {
    depart: 0.0,
    dur: 0.0,
    route: NO_ROUTE,
    from: Place::Home,
    to: Place::Home,
    purpose: Purpose::Errand,
    mode: Mode::Walk,
    turn: 0,
    vk: 0,
    vt: (i16::MIN, i16::MIN),
};

pub fn plan_blank() -> [Trip; MAX_TRIPS] {
    [BLANK; MAX_TRIPS]
}

/// A stable pseudo-random number in 0..1 from the plan's inputs.
pub fn roll(seed: u64, id: u32, day: i64, salt: u32) -> f32 {
    let mut x = seed
        ^ (id as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ (day as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9)
        ^ (salt as u64).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^= x >> 30;
    x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^= x >> 31;
    ((x >> 40) as f32) / (1u64 << 24) as f32
}

/// Which of the resident's habitual venues trip `k` goes to: the nearest
/// three to home by block, chosen by the resident's own hash (so it is the
/// same place on the same day).
pub fn venue_pick(seed: u64, id: u32, salt: u32) -> u8 {
    (roll(seed, id, 0, 0x7E00 + salt) * 3.0) as u8 % 3
}

/// The shift a trade keeps: (start, end) in hours at the workplace for this
/// resident on this day, or `None` on a day off.
pub fn shift(seed: u64, id: u32, day: i64, job: JobKind, weekend: bool) -> Option<(f32, f32)> {
    let p = roll(seed, id, 0, 1); // a stable personal spread
    let q = roll(seed, id, day, 2);
    if job.keeps_nights() {
        // Five days in seven, whatever the calendar says.
        if (id as i64 + day).rem_euclid(7) >= 5 {
            return None;
        }
        // The rota: a stable crew, rotating by the week.
        let crew = ((id as i64 + day.div_euclid(7)) as u64 % 3) as u8;
        return Some(match crew {
            0 => (7.0, 15.0),
            1 => (15.0, 23.0),
            _ => (23.0, 31.0), // nights: to seven the next morning
        });
    }
    if weekend {
        // Shops and the works' skeleton crew work Saturdays; no one else.
        let sat = ((day + 3).rem_euclid(7)) == 6;
        return match job {
            // B252 stage C (D209): a third of the shops' hands keep a market
            // stall on Saturdays: in at six to put it up, packed by half five.
            JobKind::Shop if sat && p < MARKET_TRADERS => Some((6.0 + 0.4 * p, 17.6)),
            JobKind::Shop if sat || q < 0.35 => Some((9.0 + 1.5 * p, 17.0 + 1.5 * p)),
            // B172: building crews work the Saturday half day, like the sites do.
            JobKind::Construction if sat => Some((7.2 + 0.6 * p, 13.0)),
            _ => None,
        };
    }
    Some(match job {
        JobKind::Office => (7.7 + 1.8 * p, 16.4 + 1.8 * p),
        // Early shift or late shift: two crews, so the works make a rush at
        // six and another at two and a late one at ten.
        JobKind::Factory => {
            if p < 0.5 {
                (6.0 + 0.4 * p, 14.4 + 0.4 * p)
            } else {
                (13.6 + 0.4 * p, 21.6 + 0.4 * p)
            }
        }
        // Shops open late and keep late hours.
        JobKind::Shop => (8.8 + 2.0 * p, 17.6 + 3.0 * p),
        JobKind::School => (7.7 + 0.4 * p, 15.9 + 0.6 * p),
        JobKind::Farm => (6.2, 17.8),
        JobKind::Sanitation => (5.8 + 0.5 * p, 14.2 + 0.5 * p),
        JobKind::Funeral | JobKind::Construction => (7.2 + 0.6 * p, 16.2 + 0.8 * p),
        _ => (8.2 + 0.9 * p, 16.9 + 1.0 * p),
    })
}

/// How eagerly a free resident goes for a walk at `hour`: the chance, in each
/// half hour, that they set out on one (B120b). It follows the street's own
/// daily curve (`people::street_rate`), scaled per kind of person, so the
/// streets fill and thin the way the town does and what walks is a resident
/// with a reason, not a filler.
pub fn walk_eagerness(hour: f32, weekday: u32, k: f32) -> f32 {
    let r = crate::people::street_rate(hour as f64, weekday as f64);
    // The shape of the day on top of the street's curve: a walk before work
    // is a short one, the walk home is the busiest, the late evening thins.
    let band = if hour < 9.0 {
        BAND_MORNING
    } else if (16.7..19.0).contains(&hour) {
        BAND_HOMEWARD
    } else if hour >= 19.0 {
        BAND_EVENING
    } else {
        1.0
    };
    (r * k * band).min(0.5)
}

/// Strolls are 20 to 45 minutes out and back.
const STROLL_HOURS: f32 = 0.55;

struct Build {
    out: DayPlan,
    /// Spans of the day the resident is spoken for (an hour pair each).
    busy: [(f32, f32); 12],
    nb: usize,
}

impl Build {
    fn push(&mut self, t: Trip) {
        if (self.out.n as usize) < MAX_TRIPS {
            self.out.trips[self.out.n as usize] = t;
            self.out.n += 1;
        }
    }

    fn span(&mut self, a: f32, b: f32) {
        if self.nb < self.busy.len() {
            self.busy[self.nb] = (a, b);
            self.nb += 1;
        }
    }

    fn free(&self, a: f32, b: f32) -> bool {
        self.busy[..self.nb].iter().all(|&(x, y)| b <= x || a >= y)
    }
}

/// A resident's plan for `day`. `weekday` is 0 = Sunday .. 6 = Saturday;
/// `car` says the commute is by car (decided by the sim from income, distance
/// and a place to park); `has_venue` says the town has somewhere to go.
#[allow(clippy::too_many_arguments)]
pub fn plan(
    seed: u64,
    id: u32,
    day: i64,
    p: &Person,
    weekday: u32,
    car: bool,
    has_venue: bool,
) -> DayPlan {
    let mut b = Build { out: DayPlan { trips: [BLANK; MAX_TRIPS], n: 0 }, busy: [(0.0, 0.0); 12], nb: 0 };
    let weekend = weekday == 0 || weekday == 6;
    let r = |salt: u32| roll(seed, id, day, 0x100 + salt);
    let mode_of_work = if car { Mode::Car } else { Mode::Walk };
    let go = |depart: f32, from: Place, to: Place, purpose: Purpose, mode: Mode| Trip {
        depart,
        dur: 0.0,
        route: NO_ROUTE,
        from,
        to,
        purpose,
        mode,
        turn: 0,
        vk: 0,
        vt: (i16::MIN, i16::MIN),
    };
    // A walk out along the way to one of the three nearest venues and back.
    let stroll = |depart: f32, at: Place, purpose: Purpose, salt: u32| Trip {
        depart,
        dur: 0.0,
        route: NO_ROUTE,
        from: at,
        to: at,
        purpose,
        mode: Mode::Walk,
        turn: (90.0 + 165.0 * r(0x300 + salt)) as u8,
        vk: (r(0x340 + salt) * 3.0) as u8 % 3,
        vt: (i16::MIN, i16::MIN),
    };
    let venue = |salt: u32| Place::Venue(venue_pick(seed, id, salt));
    // B252 stage C (D209): a visit to a friend's home, there and back; `vk`
    // keeps the outing it falls back to when no neighbour is in.
    let visit = |b: &mut Build, a: f32, back: f32, fallback: Place, purpose: Purpose| {
        let k = match fallback {
            Place::Venue(k) => k,
            _ => 0,
        };
        let mut there = go(a, Place::Home, Place::Friend(NO_HOST), purpose, Mode::Walk);
        there.vk = k;
        let mut home = go(back, Place::Friend(NO_HOST), Place::Home, purpose, Mode::Walk);
        home.vk = k;
        b.push(there);
        b.push(home);
    };
    // B252 (D209): a shop, an errand, a coffee or lunch out goes to a door (a
    // shop, a cafe, a counter), never a park: `Venue(3..6)` are the three
    // nearest doors.
    let door = |salt: u32| Place::Venue(DOORS + venue_pick(seed, id, salt));
    // The free half hours of the day become walks, by the street's curve.
    let fill = |b: &mut Build, from: f32, to: f32, k: f32, purposes: (Purpose, Purpose)| {
        if !has_venue {
            return;
        }
        let mut t = from;
        let mut n = 0u32;
        while t < to {
            let start = t + 0.5 * r(0x200 + n);
            n += 1;
            if start + STROLL_HOURS > to + 0.2 {
                break;
            }
            if b.free(start, start + STROLL_HOURS)
                && r(0x240 + n) < walk_eagerness(start, weekday, k) * filler(start)
            {
                let purpose = if p.prop_dog(id) { Purpose::Dog } else if r(0x280 + n) < 0.5 { purposes.0 } else { purposes.1 };
                b.push(stroll(start, Place::Home, purpose, n));
                b.span(start, start + STROLL_HOURS + 0.1);
                t = start + STROLL_HOURS + 0.1;
            } else {
                t += 0.5;
            }
        }
    };
    match p.kind {
        AgeGroup::Child => {
            if !weekend && p.job_kind == JobKind::School && p.job.is_some() {
                let p0 = roll(seed, id, 0, 3);
                // Out of the door twenty-odd minutes before the bell.
                b.push(go(6.95 + 0.75 * p0, Place::Home, Place::Work, Purpose::School, Mode::Walk));
                let out_at = 15.15 + 0.55 * p0;
                b.push(go(out_at, Place::Work, Place::Home, Purpose::School, Mode::Walk));
                b.span(6.0, out_at + 0.5);
                if has_venue && r(1) < 0.45 {
                    b.push(go(16.3 + 0.6 * r(2), Place::Home, venue(0), Purpose::Leisure, Mode::Walk));
                    b.push(go(18.0 + 0.5 * r(3), venue(0), Place::Home, Purpose::Leisure, Mode::Walk));
                    b.span(16.3, 18.6);
                }
                fill(&mut b, out_at + 0.6, 19.5, KID_WALK, (Purpose::Stroll, Purpose::Leisure));
            } else {
                if has_venue && (weekend || p.job.is_none()) && r(4) < 0.8 {
                    // B252 (D209): a morning out and an afternoon out, each a
                    // real visit (the park keeps nobody all day: lunch is at
                    // home), not one stay from half past nine until six.
                    let a = 9.5 + 1.5 * r(5);
                    b.push(go(a, Place::Home, venue(0), Purpose::Leisure, Mode::Walk));
                    let back = a + 0.6 + 1.3 * r(6);
                    b.push(go(back, venue(0), Place::Home, Purpose::Leisure, Mode::Walk));
                    b.span(a, back + 0.4);
                    if r(25) < 0.65 {
                        // (B252 stage C: a weekend's afternoon out can start
                        // straight after lunch: the park is not empty at one.)
                        let a = if weekend { 13.0 + 2.8 * r(26) } else { 14.2 + 1.6 * r(26) };
                        b.push(go(a, Place::Home, venue(2), Purpose::Leisure, Mode::Walk));
                        let back = a + 0.6 + 1.3 * r(27);
                        b.push(go(back, venue(2), Place::Home, Purpose::Leisure, Mode::Walk));
                        b.span(a, back + 0.4);
                    }
                }
                fill(&mut b, 8.5, 19.5, KID_WALK, (Purpose::Stroll, Purpose::Leisure));
            }
        }
        AgeGroup::Elder => {
            if has_venue {
                if r(7) < 0.5 {
                    // The morning shop or errand.
                    let a = 8.8 + 1.8 * r(8);
                    b.push(go(a, Place::Home, door(1), Purpose::Shop, Mode::Walk));
                    let back = a + 0.7 + 0.6 * r(9);
                    b.push(go(back, door(1), Place::Home, Purpose::Shop, Mode::Walk));
                    b.span(a, back + 0.4);
                }
                if r(10) < 0.35 {
                    let a = 13.8 + 1.8 * r(11);
                    let back = a + 1.2 + 1.0 * r(12);
                    // B252 stage C: an afternoon in two is tea at a friend's.
                    if r(38) < ELDER_VISIT {
                        visit(&mut b, a, back, venue(0), Purpose::Visit);
                    } else {
                        b.push(go(a, Place::Home, venue(0), Purpose::Leisure, Mode::Walk));
                        b.push(go(back, venue(0), Place::Home, Purpose::Leisure, Mode::Walk));
                    }
                    b.span(a, back + 0.4);
                }
            }
            fill(&mut b, 6.5, 20.5, ELDER_WALK, (Purpose::Stroll, Purpose::Errand));
        }
        AgeGroup::Adult => {
            let working = p.job.is_some();
            let sh = if working { shift(seed, id, day, p.job_kind, weekend) } else { None };
            if let Some((start, end)) = sh {
                // Leave home early enough to be at the door at `start`: the
                // caller's trip length is added when it works out arrival, so
                // the plan says when they *leave*, from a nominal quarter
                // hour plus a personal spread.
                let lead = 0.1 + 0.3 * roll(seed, id, 0, 4);
                let out_at = start - lead;
                b.push(go(out_at, Place::Home, Place::Work, Purpose::Work, mode_of_work));
                b.push(go(end, Place::Work, Place::Home, Purpose::Work, mode_of_work));
                if p.job_kind.keeps_nights() {
                    // Their own rota; the day belongs to sleep.
                } else {
                    // The working day itself is spoken for, travel included.
                    b.span(out_at - 0.05, end + 0.3);
                    if has_venue {
                        let day_shift = !matches!(p.job_kind, JobKind::Farm);
                        // Out at midday, from the door and back to it.
                        if day_shift && end - start > 6.0 {
                            let l = 11.9 + 0.9 * r(30);
                            let pick = r(31);
                            if pick < LUNCH_WALK {
                                b.push(stroll(l, Place::Work, Purpose::Lunch, 90));
                            } else if pick < LUNCH_WALK + LUNCH_OUT {
                                let k = DOORS + venue_pick(seed, id, 5);
                                b.push(go(l, Place::Work, Place::Venue(k), Purpose::Lunch, Mode::Walk));
                                b.push(go(l + 0.5 + 0.3 * r(32), Place::Venue(k), Place::Work, Purpose::Lunch, Mode::Walk));
                            }
                            // A coffee mid-morning and mid-afternoon.
                            if r(33) < COFFEE {
                                let k = DOORS + venue_pick(seed, id, 6);
                                let a = 10.0 + 0.8 * r(34);
                                b.push(go(a, Place::Work, Place::Venue(k), Purpose::Coffee, Mode::Walk));
                                b.push(go(a + 0.3, Place::Venue(k), Place::Work, Purpose::Coffee, Mode::Walk));
                            }
                            if r(35) < COFFEE {
                                let k = DOORS + venue_pick(seed, id, 7);
                                let a = 14.6 + 0.9 * r(36);
                                b.push(go(a, Place::Work, Place::Venue(k), Purpose::Coffee, Mode::Walk));
                                b.push(go(a + 0.3, Place::Venue(k), Place::Work, Purpose::Coffee, Mode::Walk));
                            }
                        }
                        // After the shift: an errand on the way home, an evening
                        // out; before it, the dog.
                        if end < 19.0 && r(13) < 0.25 {
                            b.push(go(end + 0.3, Place::Home, door(1), Purpose::Shop, Mode::Walk));
                            let back = end + 1.1 + 0.6 * r(14);
                            b.push(go(back, door(1), Place::Home, Purpose::Shop, Mode::Walk));
                            b.span(end + 0.55, back + 0.4);
                        }
                        // B252 (D209): an evening out (a cafe, the pub, friends
                        // in the park) is a real part of the week, not a rarity.
                        if end < 18.0 && r(15) < EVENING_OUT {
                            let a = (end + 0.9).max(18.4) + 1.0 * r(16);
                            let back = 20.8 + 0.9 * r(17);
                            if r(40) < EVENING_VISIT {
                                visit(&mut b, a, back, venue(0), Purpose::Evening);
                            } else {
                                b.push(go(a, Place::Home, venue(0), Purpose::Evening, Mode::Walk));
                                b.push(go(back, venue(0), Place::Home, Purpose::Evening, Mode::Walk));
                            }
                            b.span(a, back + 0.4);
                        }
                        fill(&mut b, 6.0, out_at - 0.05, WORKER_WALK, (Purpose::Stroll, Purpose::Stroll));
                        fill(&mut b, end + 0.35, 22.5, WORKER_WALK, (Purpose::Stroll, Purpose::Evening));
                    }
                }
            } else if has_venue {
                // A day off, or no job: the shops in the morning, the park or
                // a friend's in the afternoon.
                let busy = if weekend { 0.58 } else { 0.30 };
                // B247: the morning after a night shift (to seven this
                // morning) is for sleep, rota day off or not: a transit
                // driver off nights went shopping at a quarter to ten.
                let slept_in = p.job_kind.keeps_nights() && shift(seed, id, day - 1, p.job_kind, weekend).is_some_and(|(_, e)| e > 24.0);
                let mut home_by = 0.0f32;
                if r(18) < busy && !slept_in {
                    let a = 9.4 + 2.6 * r(19);
                    b.push(go(a, Place::Home, door(1), Purpose::Shop, Mode::Walk));
                    let back = a + 0.8 + 0.8 * r(20);
                    b.push(go(back, door(1), Place::Home, Purpose::Shop, Mode::Walk));
                    b.span(a, back + 0.4);
                    home_by = back + 0.4;
                }
                if r(21) < busy {
                    // (B252 stage C: at the weekend from lunchtime, a
                    // picnic lunch in the park among them.)
                    let a = if weekend { (12.3 + 5.0 * r(22)).max(home_by) } else { 14.0 + 3.5 * r(22) };
                    let back = a + 1.0 + 1.6 * r(24);
                    if r(23) < 0.35 {
                        // B252 stage C: a visit is to a friend's home, not the park.
                        visit(&mut b, a, back, venue(0), Purpose::Visit);
                    } else {
                        b.push(go(a, Place::Home, venue(0), Purpose::Leisure, Mode::Walk));
                        b.push(go(back, venue(0), Place::Home, Purpose::Leisure, Mode::Walk));
                    }
                    b.span(a, back + 0.4);
                }
                // B252 (D209): and the evening: out to a cafe, a friend's, the
                // park, for an hour or so, home before ten.
                if r(28) < EVENING_OUT + 0.08 {
                    let a = 18.3 + 1.2 * r(29);
                    let back = a + 0.8 + 0.7 * r(37);
                    if r(39) < EVENING_VISIT {
                        visit(&mut b, a, back, venue(3), Purpose::Evening);
                    } else {
                        b.push(go(a, Place::Home, venue(3), Purpose::Evening, Mode::Walk));
                        b.push(go(back, venue(3), Place::Home, Purpose::Evening, Mode::Walk));
                    }
                    b.span(a, back + 0.4);
                }
                if !p.job_kind.keeps_nights() {
                    fill(&mut b, 6.0, 22.5, FREE_WALK, (Purpose::Stroll, Purpose::Errand));
                }
            }
        }
    }
    // Trips in time order (a plan is built in order, but an errand and the
    // commute home may interleave).
    let mut out = b.out;
    let n = out.n as usize;
    out.trips[..n].sort_by(|a, b| a.depart.partial_cmp(&b.depart).unwrap_or(std::cmp::Ordering::Equal));
    out
}

/// How keen each kind of free resident is on a walk (scales the street's
/// curve; see [`walk_eagerness`]). Tuned against `b120b_crowd`.
pub const BAND_MORNING: f32 = 1.0;
pub const BAND_HOMEWARD: f32 = 1.0;
pub const BAND_EVENING: f32 = 1.0;
pub const KID_WALK: f32 = 1.0;
pub const ELDER_WALK: f32 = 1.0;
pub const WORKER_WALK: f32 = 0.7;
pub const FREE_WALK: f32 = 1.0;
/// B281: the walks the ambient filler used to add (15 % of the street's target)
/// are the residents' own.
pub const FILLER: f32 = 1.5;
/// ... and more of them after work, when the filler was thickest.
pub const FILLER_EVENING: f32 = 2.2;
/// ... and through the working day, when the commuters are in and the street
/// thinned below the 5 % `the_street_is_alive_all_day` asks (25 for 554 at
/// 09:30; 30 with this). Only walks that set out from 08:30 on (a stroll is
/// about half an hour), so no walk out at 08:00 is added (the grown town's
/// dice still move: `rush_hour_fills_the_street` stays green at 2.5, not at 2.8).
pub const FILLER_DAY: f32 = 2.5;
/// Shares of the lunching workers who walk round the block, who go to a
/// venue and back (the rest eat at their desk or the door).
pub const LUNCH_WALK: f32 = 0.07;
pub const LUNCH_OUT: f32 = 0.05;
/// B252: the share of day workers who go out for the evening (was 0.12).
pub const EVENING_OUT: f32 = 0.22;
/// B252 stage C: the share of the shops' hands who keep a Saturday market stall.
pub const MARKET_TRADERS: f32 = 0.33;
/// B252 stage C: the share of the elders' afternoons out spent at a friend's,
/// and of the evenings out (a supper, a drink at a neighbour's).
pub const ELDER_VISIT: f32 = 0.5;
pub const EVENING_VISIT: f32 = 0.3;
/// Chance of a coffee run, morning and afternoon each.
pub const COFFEE: f32 = 0.05;

/// B281: the share of walks at `hour` (the evening has its own).
fn filler(hour: f32) -> f32 {
    if hour >= 16.7 {
        FILLER_EVENING
    } else if (8.5..16.7).contains(&hour) {
        FILLER_DAY
    } else {
        FILLER
    }
}

/// Where a resident is, given their plan and each trip's duration.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Where {
    /// At a place: home, the workplace, a venue; and the trip that brought
    /// them there (`None` at the start of the day, at home).
    At(Place, Option<u8>),
    /// On the way: trip index and how far along (0..1).
    Moving(u8, f32),
}

/// When trip `i` of the plan really sets off (a trip that begins before the
/// previous one has ended starts when the person is free): the same replay
/// [`where_at`] makes.
pub fn trip_start(plan: &DayPlan, i: usize) -> f32 {
    let mut free = f32::NEG_INFINITY;
    for (k, t) in plan.as_slice().iter().enumerate() {
        let start = t.depart.max(free);
        if k == i {
            return start;
        }
        free = start + t.dur.max(0.02);
    }
    free
}

/// Resolve the plan at `hour` (0..24), using each trip's own duration.
/// Trips run in order, so a trip that begins before the previous one has
/// ended (a short gap) simply starts when the person is free.
pub fn where_at(plan: &DayPlan, hour: f32) -> Where {
    // A plan that ran past midnight belongs to yesterday's tail: callers also
    // ask with hour + 24 for that. Here, plain forward scan.
    let mut at = Place::Home;
    let mut via: Option<u8> = None;
    let mut free_from = f32::NEG_INFINITY;
    for (i, t) in plan.as_slice().iter().enumerate() {
        let start = t.depart.max(free_from);
        if hour < start {
            break;
        }
        let d = t.dur.max(0.02);
        if hour < start + d {
            return Where::Moving(i as u8, ((hour - start) / d).clamp(0.0, 1.0));
        }
        free_from = start + d;
        at = t.to;
        via = Some(i as u8);
    }
    Where::At(at, via)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::people::Life;

    fn person(kind: AgeGroup, job: JobKind) -> Person {
        Person {
            first: 0,
            last: 0,
            age: 30,
            kind,
            home: Some((1, 1)),
            job: if job == JobKind::None { None } else { Some((9, 9)) },
            job_kind: job,
            spouse: None,
            parent: None,
            tone: 0,
            jitter: 0,
            born: -9000,
            life: Life::Alive,
        }
    }

    #[test]
    fn the_same_inputs_give_the_same_plan() {
        let p = person(AgeGroup::Adult, JobKind::Office);
        for id in 0..50u32 {
            let a = plan(7, id, 12, &p, 2, false, true);
            let b = plan(7, id, 12, &p, 2, false, true);
            assert_eq!(a.as_slice(), b.as_slice());
        }
        // A different day or seed is a different plan, somewhere.
        let differs = (0..50u32).any(|id| {
            plan(7, id, 12, &p, 2, false, true).as_slice() != plan(7, id, 13, &p, 3, false, true).as_slice()
                || plan(7, id, 12, &p, 2, false, true).as_slice() != plan(8, id, 12, &p, 2, false, true).as_slice()
        });
        assert!(differs);
    }

    fn on_street(plan: &DayPlan, h: f32) -> bool {
        let mut p = *plan;
        for t in p.trips.iter_mut() {
            t.dur = 0.3;
        }
        // The commute only: the rushes are the trips to and from work.
        matches!(where_at(&p, h), Where::Moving(i, _) if p.trips[i as usize].purpose == Purpose::Work)
    }

    #[test]
    fn shifts_make_morning_and_evening_peaks_and_a_night_shift() {
        let mut moving = [0u32; 24];
        for id in 0..600u32 {
            let job = [JobKind::Office, JobKind::Factory, JobKind::Shop, JobKind::Police, JobKind::Medical, JobKind::Firefighter][id as usize % 6];
            let p = person(AgeGroup::Adult, job);
            let pl = plan(3, id, 10, &p, 3, false, true); // a Wednesday
            for h in 0..24 {
                // Every quarter hour, so a short trip is not stepped over.
                for q in 0..4 {
                    if on_street(&pl, h as f32 + 0.125 + 0.25 * q as f32) {
                        moving[h] += 1;
                    }
                }
            }
        }
        let rush_am = moving[7] + moving[8];
        let rush_pm = moving[16] + moving[17];
        let noon = moving[11] + moving[12];
        let small = moving[2] + moving[3];
        assert!(rush_am > noon * 2, "morning {rush_am} vs noon {noon}: {moving:?}");
        assert!(rush_pm > noon * 2, "evening {rush_pm} vs noon {noon}: {moving:?}");
        assert!(small <= rush_am / 4, "3am {small} vs rush {rush_am}: {moving:?}");
        // The night crew: somebody is on the road after eleven and before six.
        let night = moving[22] + moving[23] + moving[5] + moving[6] + moving[0] + moving[1];
        assert!(night > 0, "no night workers: {moving:?}");
    }

    #[test]
    fn night_trades_work_nights() {
        let p = person(AgeGroup::Adult, JobKind::Police);
        let mut nights = 0;
        for id in 0..60u32 {
            for day in 0..14i64 {
                if let Some((s, e)) = shift(5, id, day, JobKind::Police, false) {
                    if s >= 22.0 && e > 24.0 {
                        nights += 1;
                    }
                }
            }
        }
        assert!(nights > 100, "{nights}");
        let _ = p;
    }

    #[test]
    fn a_day_off_has_no_commute() {
        let p = person(AgeGroup::Adult, JobKind::Office);
        let pl = plan(1, 4, 5, &p, 0, false, true); // Sunday
        assert!(pl.as_slice().iter().all(|t| t.purpose != Purpose::Work));
    }
}
