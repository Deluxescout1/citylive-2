//! B72 (D78): who is behind each window.
//!
//! Every building's windows are grouped into 64 slots; a slot is a light — a
//! room, a floor, a cleaner's corridor. This module answers, for one hour of
//! one day, which slots of which lot are lit, from the people the sim already
//! has: their home door, their job door, their age, their trade, and the stable
//! per-person phase that staggers every trade's hours.
//!
//! The rules are the real world's, not a curve: a home is lit while someone who
//! lives there is in and awake (and each person keeps their own bedtime, so the
//! lights go out one at a time); an office while its staff are at their desks,
//! with a cleaner's floor and a couple of late workers after that; a shop while
//! it is open; a works while a shift is on; a civic building by its caretaker.
//! Nobody home, nothing lit — an empty building is dark.
//!
//! All of it is a pure function of the sim's state and the hour: the same save
//! at the same hour gives the same windows.

use crate::people::{schedule_at, Act, AgeGroup, People};
use crate::trips::LightState;
use crate::{Lot, LotKind, Sim};
use std::collections::HashMap;

/// Light slots per building: one bit each in the plan's `u64`.
pub const SLOTS: u32 = 64;

/// The hour's own flags, so the plan is one function of (state, clock).
#[derive(Clone, Copy)]
pub struct At {
    pub hour: f64,
    pub weekend: bool,
}

impl At {
    pub fn new(hour: f64, weekend: bool) -> At {
        At {
            hour: hour.rem_euclid(24.0),
            weekend,
        }
    }
}

/// One slot's clock: the hour with its own quarter of an hour of offset. Two windows of
/// the same building never switch in the same minute, which is what keeps a
/// facade from flipping in one frame when a shift ends or a household goes to
/// bed.
fn slot_hour(at: At, lot_seed: u32, j: u32) -> f64 {
    let jitter = (hash(lot_seed as u64 ^ 0x5A5, j as u64) - 0.5) * 0.5;
    (at.hour + jitter as f64).rem_euclid(24.0)
}

/// Stable 0..1 for (lot, slot): the same window is the same room for ever.
fn hash(a: u64, b: u64) -> f32 {
    let mut x = a ^ b.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    x ^= x >> 15;
    x = x.wrapping_mul(0x2545_F491_4F6C_DD1D);
    x ^= x >> 13;
    (x & 0xFFFF) as f32 / 65535.0
}

/// The per-person phase the people layer itself uses (B46c): the same stagger,
/// so a household's lights agree with the walkers on its pavement.
fn phase_of(id: usize) -> f32 {
    ((id as u64).wrapping_mul(2_654_435_761) >> 9) as f32 % 100.0 / 100.0
}

/// When this person goes to bed and gets up: their own, from their phase. The
/// walker's `schedule_at` turns everyone in at half ten; a town's windows do
/// not, and that is the whole point of D78.
fn bed_hours(kind: AgeGroup, phase: f32) -> (f64, f64) {
    match kind {
        AgeGroup::Child => (19.1 + 1.9 * phase as f64, 6.3 + 1.1 * phase as f64),
        AgeGroup::Elder => (20.6 + 1.8 * phase as f64, 5.2 + 1.1 * phase as f64),
        AgeGroup::Adult => (21.7 + 3.2 * phase as f64, 5.5 + 1.6 * phase as f64),
    }
}

/// In bed at `hour`? (A bedtime past midnight wraps.)
fn in_bed(kind: AgeGroup, phase: f32, hour: f64) -> bool {
    let (bed, wake) = bed_hours(kind, phase);
    if bed < 24.0 {
        if hour >= bed {
            return true;
        }
    } else if hour >= bed - 24.0 && hour < wake {
        // 24.x is only reachable when the phase pushes past midnight.
        return hour >= bed - 24.0;
    }
    hour < wake
}

/// Is this person in the house at `at`? The walkers' own `Act` is about being
/// *visible on the street* — an adult's evening is "Leisure" for three hours
/// whether they are in the park or on the sofa — so a home's light uses the same
/// schedule with a person's own homecoming and habits on top: the town fills from
/// about a quarter to six, each house at its own time, and by nine nearly
/// everyone is in.
fn resident_home(kind: AgeGroup, job: crate::people::JobKind, at: At, phase: f32, id: usize, pl: Option<&People>) -> bool {
    // B120b: the plan says who is in: a night worker's flat is dark by day, a
    // commuter's on the road, a child's at school.
    if let Some(st) = pl.and_then(|p| p.light_state(id, at.hour as f32)) {
        return st == LightState::Home;
    }
    let h = at.hour;
    let act = schedule_at(kind, job, h, at.weekend, phase);
    let out = match act {
        // In bed, in the house, or in for lunch.
        Act::Asleep | Act::Home | Act::Lunch => false,
        // On the way, at work, in class.
        Act::Commute { .. } | Act::Work | Act::School => true,
        // Out in the afternoon, home from this person's own hour — which is the
        // staggered "windows come on one by one" the brief asks for. Noon and
        // evening are the same rule, so no hour of the clock flips a whole
        // street at once.
        Act::Leisure => {
            // Home between a quarter past five and a quarter to seven: by
            // half past seven the street is in. (B72 round 2: the old window ran
            // to half past eight, so a fifth of the town stood dark at 19:30.)
            let home_at = 17.15 + 1.55 * phase as f64;
            // A few go out again after dinner — the pub, the cinema, a late
            // shift — and their rooms go dark while the rest of the house stays
            // lit. That is the last of the evening's switching.
            if h >= 19.9 && h < 19.9 + 1.9 * phase as f64 && hash(id as u64, 7) < 0.14 {
                return false;
            }
            if h >= 17.0 {
                h < home_at
            } else if h < 9.0 {
                true
            } else {
                // Working hours on a day off: some are out, some are in, and it
                // is the same people all day.
                hash(id as u64, 0x1D) < 0.55
            }
        }
    };
    !out
}

/// Would this resident's room be lit: are they in the house, and up?
fn resident_lit(kind: AgeGroup, job: crate::people::JobKind, at: At, phase: f32, id: usize, pl: Option<&People>) -> bool {
    if !resident_home(kind, job, at, phase, id, pl) {
        return false;
    }
    !in_bed(kind, phase, at.hour)
}

/// One household's contribution: the rooms of a home.
///
/// Slot `j` is the room of resident `j % n`, so a household's rooms follow the
/// people who live in them: the children's rooms go dark at eight, the adults'
/// later, and one in five rooms is not in use at all. A house nobody is up in is
/// dark; a house with someone up is never *all* lit.

/// B104f: how much the evening lifts the window count, 0..=1.
///
/// At the blue hour the planner's read of the wallpaper was right: a mid-rise
/// showed one or two lit panes. The per-building rules are *shifts* (arrive by
/// their own minute, leave by their own), so at 18:00 most of the town had
/// already gone home and the leftovers were a couple of late desks. But the
/// blue hour is the hour when people are *in* — cooking, shopping, working
/// late — so the counts are lifted here and only here: nothing before 17:00,
/// a peak across 18:00-20:30, gone again by 22:00 (the night keeps its own,
/// sparser, rules).
fn evening_boost(at: At) -> f32 {
    let h = at.hour;
    let up = ((h - 16.8) / 1.2).clamp(0.0, 1.0);
    let down = ((22.2 - h) / 1.7).clamp(0.0, 1.0);
    (up * down) as f32
}

fn home_slots(
    residents: &[(AgeGroup, crate::people::JobKind, usize)],
    at: At,
    lot_seed: u32,
    storeys: u8,
    pl: Option<&People>,
) -> u64 {
    let n = residents.len();
    if n == 0 {
        return 0;
    }
    let mut bits = 0u64;
    let mut any = false;
    // A block of flats lights floor by floor, like the offices do: a 20-storey
    // apartment is not a checkerboard of single rooms.
    let floors = storeys.max(1) as u32;
    let per_floor = (SLOTS / floors).max(1);
    for j in 0..SLOTS {
        let who = (j as usize) % n;
        if storeys >= 4 && hash(lot_seed as u64 ^ 0xF11, (j / per_floor) as u64) < 0.25 {
            continue;
        }
        let (kind, job, id) = residents[who];
        let phase = phase_of(id);
        let slot = At {
            hour: slot_hour(at, lot_seed, j),
            weekend: at.weekend,
        };
        if !resident_lit(kind, job, slot, phase, id, pl) {
            continue;
        }
        // A person lights the room they are in, not every window they own: two
        // rooms in three stay dark, so a home shows **one to three** lit rooms
        // (B72 round 2) instead of every pane it has.
        //
        // B104f: in the evening more of the flat is in use at once — the
        // kitchen, the front room, a bedroom — so the dark share drops from
        // 0.66 to 0.42 at the peak of the blue hour.
        //
        // B165 r2: and it thins with the night — a flat is 30-60 % lit in the
        // evening, about a fifth at eleven, 10-15 % after midnight, and the
        // morning brings it back at dawn.
        let h24 = if at.hour < 12.0 { at.hour + 24.0 } else { at.hour };
        let late = (((h24 - 21.5) / 2.5).clamp(0.0, 1.0) * (1.0 - ((h24 - 29.5) / 1.5).clamp(0.0, 1.0))) as f32;
        let dark_share = 0.66 - 0.24 * evening_boost(at) + 0.22 * late;
        if hash(lot_seed as u64 ^ 0x51, j as u64) < dark_share {
            continue;
        }
        bits |= 1 << j;
        any = true;
    }
    // The bathroom at three in the morning: one slot, in one house in eight —
    // the little "someone is up" the eye catches at night. (Every house at once
    // would read as the whole street being awake.)
    if n >= 2 && (2.2..3.6).contains(&at.hour) && hash(lot_seed as u64, 0x3A3) < 0.13 {
        let j = (hash(lot_seed as u64, 0xB47) * SLOTS as f32) as u32 % SLOTS;
        bits |= 1 << j;
        any = true;
    }
    // A home with somebody up is never completely dark: one room is always in
    // use (the kitchen, the hall).
    if !any {
        for j in 0..SLOTS {
            let who = (j as usize) % n;
            let (kind, job, id) = residents[who];
            let slot = At {
                hour: slot_hour(at, lot_seed, j),
                weekend: at.weekend,
            };
            if resident_lit(kind, job, slot, phase_of(id), id, pl) {
                bits |= 1 << j;
                any = true;
                break;
            }
        }
    }
    if any {
        // The street-facing room: the first window of the first face is the one
        // a small house shows, so a home with somebody up always glows. (A
        // two-pane cottage would otherwise be dark half the evening.)
        bits |= 1;
        bits
    } else {
        0
    }
}

/// An office or a tower: staff at their desks by day, a cleaner's floor and a
/// couple of late workers after.
///
/// Offices let whole floors, so a floor answers first — in use or not — and the
/// rooms inside it are only part lit. That is what a tower looks like at night:
/// blocks of light, not a checkerboard of single panes.
fn office_slots(
    staff: &[(crate::people::JobKind, usize)],
    at: At,
    lot_seed: u32,
    storeys: u8,
    pl: Option<&People>,
) -> u64 {
    let n = staff.len();
    let floors = storeys.max(1) as u32;
    let per_floor = (SLOTS / floors).max(1);
    // B252 (D209): the staff in the order they reach their desks (their plans'
    // arrival), and each floor a run of that order from the ground up, so an
    // office fills floor by floor in the morning instead of a scatter of panes.
    let mut order: Vec<(f32, usize)> = staff
        .iter()
        .enumerate()
        .map(|(k, &(_, id))| (pl.and_then(|p| p.work_arrival(id)).unwrap_or(7.85 + 1.2 * phase_of(id)), k))
        .collect();
    order.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    let mut bits = 0u64;
    for j in 0..SLOTS {
        let floor_of = j / per_floor;
        let at = At {
            hour: slot_hour(at, lot_seed, j),
            weekend: at.weekend,
        };
        // The floor's own state, before any person. Lower floors are let, the
        // crown is emptier (B72 round 2, the supervisor's taste): a tower reads
        // brighter at the base of the shaft.
        let rel = floor_of as f32 / floors.max(1) as f32;
        let let_p = 0.80 - 0.45 * rel;
        let floor_let = hash(lot_seed as u64 ^ 0xF10, floor_of as u64) < let_p;
        // The cleaners come in after the last desk has gone — at their own hour
        // per floor, so a tower's corridors light one floor at a time.
        let h24 = if at.hour < 12.0 { at.hour + 24.0 } else { at.hour };
        let clean_start = 22.2 + 1.6 * hash(lot_seed as u64 ^ 0xABC, floor_of as u64) as f64;
        let cleaner_floor = h24 >= clean_start && h24 < clean_start + 4.2;
        // One floor is being cleaned tonight, not the whole building.
        let clean_this = (hash(lot_seed as u64 ^ 0x77, 3) * floors as f32) as u32 == floor_of;
        if n == 0 {
            // A building nobody works in still has a caretaker's corridor.
            if cleaner_floor && clean_this && hash(lot_seed as u64 ^ 0x79, j as u64) < 0.42 {
                bits |= 1 << j;
            }
            continue;
        }
        let band = n as f32 / floors as f32;
        let lo = (floor_of.min(floors - 1) as f32 * band) as usize;
        let span = (band.ceil() as usize).max(1);
        let pick = order[(lo + (hash(lot_seed as u64 ^ 0x0F, j as u64) * span as f32) as usize).min(n - 1)].1;
        let (_job, id) = staff[pick];
        let phase = phase_of(id);
        // This worker's own day at the desk: in by their own minute, out by
        // their own — so an office empties over an hour and a half, not at one
        // stroke of the clock.
        let arrive = 7.85 + 1.2 * phase as f64;
        let leave = 16.5 + 2.6 * phase as f64;
        // B120b: at the desk when the plan has them at work.
        let present = match pl.and_then(|p| p.light_state(id, at.hour as f32)) {
            Some(st) => st == LightState::Work,
            None => !at.weekend && at.hour >= arrive && at.hour < leave,
        };
        let mut lit = floor_let && present && hash(lot_seed as u64 ^ 0x33, j as u64) < 0.62;
        // A late worker: a few desks stay on into the evening.
        // B104f: the evening shift's desks — more of them, and later.
        let evening = evening_boost(at) as f64;
        if !lit
            && floor_let
            && at.hour >= 16.5
            && at.hour < 17.6 + 2.9 * phase as f64 + 1.6 * evening
            && hash(lot_seed as u64 ^ 0x31, j as u64) < 0.18 + 0.26 * evening as f32
        {
            lit = true;
        }
        // The cleaner's floor: a corridor, some of the rooms on it.
        if !lit && cleaner_floor && clean_this && hash(lot_seed as u64 ^ 0x79, j as u64) < 0.42 {
            lit = true;
        }
        // Downtown never goes completely black: a lobby, a night porter, a
        // floor left on. A couple of slots out of the tower's 64.
        if !lit && (at.hour >= 19.5 || at.hour < 5.5) && hash(lot_seed as u64 ^ 0x9A, j as u64) < 0.03 {
            lit = true;
        }
        if lit {
            bits |= 1 << j;
        }
    }
    bits
}

/// A shop: open by its own hours (staggered by the keeper's phase), a few lights
/// while it is being cleaned up, a security light all night.
fn shop_slots(staff: &[(crate::people::JobKind, usize)], at: At, lot_seed: u32, pl: Option<&People>) -> u64 {
    // B120b: open while the staff the plans put at the counter are there.
    let present = |h: f64| -> Option<bool> {
        let p = pl?;
        let mut any = false;
        for &(_, id) in staff.iter().take(6) {
            if id >= 0x4000_0000 {
                return None; // a placeholder crew: the trade's own hours
            }
            match p.light_state(id, h.rem_euclid(24.0) as f32) {
                Some(LightState::Work) => any = true,
                Some(_) => {}
                None => return None,
            }
        }
        if staff.is_empty() { None } else { Some(any) }
    };
    let phase = staff
        .first()
        .map(|&(_, id)| phase_of(id))
        .unwrap_or(hash(lot_seed as u64, 3));
    let open = 7.6 + 2.0 * phase as f64;
    let close = 17.0 + 4.2 * phase as f64;
    let mut bits = 0u64;
    for j in 0..SLOTS {
        let h = slot_hour(at, lot_seed, j);
        let (trading, tidying) = match present(h) {
            Some(now) => (now, !now && present(h - 0.5) == Some(true)),
            None => (h >= open && h < close, h >= close && h < close + 0.9),
        };
        let evening = evening_boost(at);
        let lit = if trading {
            // The window displays, not every pane.
            hash(lot_seed as u64 ^ 0x11, j as u64) < 0.72 + 0.12 * evening
        } else if tidying {
            hash(lot_seed as u64 ^ 0x12, j as u64) < 0.35 + 0.25 * evening
        } else {
            // One small light on inside, all night.
            j == 0 && hash(lot_seed as u64 ^ 0x13, 0) < 0.55
        };
        if lit {
            bits |= 1 << j;
        }
    }
    bits
}

/// A works: the shift that is on, which changes three times a day.
fn works_slots(at: At, lot_seed: u32, day: u64, staff: &[(crate::people::JobKind, usize)], pl: Option<&People>) -> u64 {
    let shift = ((day + (hash(lot_seed as u64, 9) * 3.0) as u64) % 3) as u8;
    let mut bits = 0u64;
    for j in 0..SLOTS {
        let at = At {
            hour: slot_hour(at, lot_seed, j),
            weekend: at.weekend,
        };
        // B120b: a shift is on while the plans have hands at the works.
        let crew = match pl {
            Some(p) if !staff.is_empty() => Some(
                staff.iter().take(8).any(|&(_, id)| p.light_state(id, at.hour as f32) == Some(LightState::Work)),
            ),
            _ => None,
        };
        let on = match crew {
            Some(c) => c,
            None => match shift {
                0 => at.hour >= 6.0 && at.hour < 14.0,
                1 => at.hour >= 14.0 && at.hour < 22.0,
                _ => at.hour >= 22.0 || at.hour < 6.0,
            },
        };
        let lit = if on {
            // A factory works with its lights on, but not in every room: the
            // floor, the office, the canteen.
            hash(lot_seed as u64 ^ 0x21, j as u64) < 0.34
        } else {
            // Between shifts: the plant's own lamps.
            hash(lot_seed as u64 ^ 0x22, j as u64) < 0.10
        };
        if lit {
            bits |= 1 << j;
        }
    }
    bits
}

/// A civic building: a caretaker's round and the evening's business.
fn civic_slots(at: At, lot_seed: u32) -> u64 {
    let mut bits = 0u64;
    for j in 0..SLOTS {
        let at = At {
            hour: slot_hour(at, lot_seed, j),
            weekend: at.weekend,
        };
        let lit = if at.hour >= 8.5 && at.hour < 17.0 {
            hash(lot_seed as u64 ^ 0x41, j as u64) < 0.45
        } else if at.hour >= 18.0 && at.hour < 22.5 {
            hash(lot_seed as u64 ^ 0x42, j as u64) < 0.30
        } else {
            // A caretaker's round: one corridor, two floors.
            j < 2 && hash(lot_seed as u64 ^ 0x43, j as u64) < 0.6
        };
        if lit {
            bits |= 1 << j;
        }
    }
    bits
}

/// The plan: `out[i]` is lot `i`'s lit slots at `at`.
pub fn plan(sim: &Sim, at: At) -> Vec<u64> {
    let lots: &[Lot] = &sim.lots;
    let mut out = vec![0u64; lots.len()];
    // B77: the town's one bakery keeps its own hours.
    let bakery = sim.bakery_index();
    // A door is a tile just outside a lot, and two neighbouring lots can share
    // one — so a door is a *group* of lots, and the people who use it are dealt
    // out among them: by bed for a home, by turns for a workplace. (Reading only
    // the first lot per door put nine residents in a two-bedroom house.)
    let mut home_door: HashMap<(i32, i32), Vec<usize>> = HashMap::new();
    let mut work_door: HashMap<(i32, i32), Vec<usize>> = HashMap::new();
    for (i, l) in lots.iter().enumerate() {
        let door = crate::people::door_tile(l);
        match l.kind {
            LotKind::House
            | LotKind::Townhouse
            | LotKind::Apartment
            | LotKind::LogCabin
            | LotKind::Motel => home_door.entry(door).or_default().push(i),
            _ => {}
        }
        match l.kind {
            LotKind::Office
            | LotKind::Tower
            | LotKind::Industry
            | LotKind::Shop
            | LotKind::Store
            | LotKind::Landmark(_) => work_door.entry(door).or_default().push(i),
            _ => {}
        }
    }
    let mut residents: Vec<Vec<(AgeGroup, crate::people::JobKind, usize)>> = vec![Vec::new(); lots.len()];
    let mut staff: Vec<Vec<(crate::people::JobKind, usize)>> = vec![Vec::new(); lots.len()];
    // How many people of each door each lot has taken, for the dealing out.
    let mut home_fill: HashMap<(i32, i32), usize> = HashMap::new();
    let mut work_turn: HashMap<(i32, i32), usize> = HashMap::new();
    for (id, p) in sim.people.list.iter().enumerate() {
        if !p.alive() {
            continue;
        }
        if let Some(h) = p.home {
            if let Some(group) = home_door.get(&h) {
                // Fill the lots of this door in order, each to its own beds.
                let taken = home_fill.entry(h).or_insert(0);
                let mut seat = group.len() - 1;
                let mut acc = 0usize;
                for &li in group {
                    let beds = lots[li].occupants_now().max(1) as usize;
                    if *taken < acc + beds {
                        seat = group.iter().position(|&x| x == li).unwrap_or(seat);
                        break;
                    }
                    acc += beds;
                }
                *taken += 1;
                residents[group[seat]].push((p.kind, p.job_kind, id));
            }
        }
        if let Some(j) = p.job {
            if let Some(group) = work_door.get(&j) {
                let turn = work_turn.entry(j).or_insert(0);
                let li = group[*turn % group.len()];
                *turn += 1;
                staff[li].push((p.job_kind, id));
            }
        }
    }
    let day = sim.time as u64 / 86400;
    let pl = if sim.people.plans_ready() { Some(&sim.people) } else { None };
    for (i, l) in lots.iter().enumerate() {
        if !l.finished() {
            continue;
        }
        // A building whose staff the people layer never filled (a tower that
        // went up last week, a shop nobody works in yet) is still a *building*:
        // it keeps its trade's hours with a few people's worth of rooms, from its
        // own seed. (Otherwise half a downtown stands black all night.)
        if staff[i].is_empty()
            && matches!(
                l.kind,
                LotKind::Office | LotKind::Tower | LotKind::Shop | LotKind::Store
            )
        {
            let n = 4u32;
            for k in 0..n {
                let id = 0x4000_0000usize ^ (l.seed as usize).wrapping_mul(31) ^ (k as usize).wrapping_mul(0x9E37);
                staff[i].push((crate::people::JobKind::Office, id));
            }
        }
        out[i] = match l.kind {
            LotKind::House
            | LotKind::Townhouse
            | LotKind::Apartment
            | LotKind::LogCabin
            | LotKind::Motel => home_slots(&residents[i], at, l.seed, l.storeys, pl),
            LotKind::Office | LotKind::Tower => office_slots(&staff[i], at, l.seed, l.storeys, pl),
            LotKind::Shop | LotKind::Store => shop_slots(&staff[i], at, l.seed, pl),
            LotKind::Industry | LotKind::Barn => works_slots(at, l.seed, day, &staff[i], pl),
            LotKind::Church
            | LotKind::Farmhouse
            | LotKind::Hall
            | LotKind::Landmark(_)
            | LotKind::GasStation
            | LotKind::DriveThrough
            | LotKind::CarWash
            | LotKind::Dealership => civic_slots(at, l.seed),
            // Nothing behind these windows: parks, plots, car parks.
            _ => 0,
        };
        // B77/D84: the bakery is up before the town is — one window lit on the
        // shop front and one above it from half four, so the small hours have a
        // place that is awake.
        if bakery == Some(i) && (4.3..7.6).contains(&at.hour) {
            out[i] |= 0b11;
        }
    }
    out
}

impl Sim {
    /// B72: which windows of every lot are lit at `hour` — the plan the renderer
    /// paints. Indexed by lot.
    pub fn window_plan(&self, hour: f64, weekend: bool) -> Vec<u64> {
        plan(self, At::new(hour, weekend))
    }

    /// B252 stage C (D209): who is inside each lot at `hour` by the plans,
    /// indexed by lot: (customers in a shop, cafe or hall; guests at a home).
    /// The renderer shows them through the window: customers at the counter,
    /// company at the table.
    pub fn window_company(&self, hour: f64) -> Vec<(u8, u8)> {
        let w = crate::people::World { map: &self.map, lots: &self.lots, fields: &self.fields, seed: self.seed, motor: self.motor_traffic() };
        let by_door = self.people.company(&w, hour as f32);
        self.lots
            .iter()
            .map(|l| if by_door.is_empty() { (0, 0) } else { by_door.get(&crate::people::door_tile(l)).copied().unwrap_or((0, 0)) })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bedtime_is_a_persons_own() {
        // Two people, two phases: their rooms do not go dark in the same minute.
        let a = bed_hours(AgeGroup::Adult, 0.05);
        let b = bed_hours(AgeGroup::Adult, 0.95);
        assert!(a.0 < b.0, "{:?} {:?}", a, b);
        assert!(!in_bed(AgeGroup::Adult, 0.05, 21.5)); // bed at ~21:52
        assert!(in_bed(AgeGroup::Adult, 0.95, 1.0)); // bed at ~00:44
    }

    #[test]
    fn an_empty_house_has_no_lights() {
        let bits = home_slots(&[], At { hour: 21.0, weekend: false }, 7, 2, None);
        assert_eq!(bits, 0);
    }
}

#[cfg(test)]
mod evening_tests {
    use super::*;

    fn grown() -> crate::Sim {
        let mut sim = crate::Sim::with_focus_in(3, crate::Pace::Month, 82, 82, (41.0, 41.0), None);
        // B256: an ordinary town's test (see `theme_tests::pin`).
        crate::theme_tests::pin(&mut sim);
        sim.run_to(45.0 * 86400.0);
        sim
    }

    fn lit(sim: &crate::Sim, hour: f64) -> u64 {
        sim.window_plan(hour, sim.is_weekend())
            .iter()
            .map(|b| b.count_ones() as u64)
            .sum()
    }

    /// B104f: the blue hour is the hour when people are *in*. Far more windows
    /// are lit at 18:00-21:00 than the plain shift rules give, and the late
    /// night is untouched.
    #[test]
    fn the_blue_hour_lights_more_windows() {
        let sim = grown();
        let dusk = lit(&sim, 19.0);
        let late = lit(&sim, 23.0);
        eprintln!("lit panes: 19:00 {dusk}, 23:00 {late}, 20:00 {}, 21:30 {}", lit(&sim, 20.0), lit(&sim, 21.5));
        assert!(
            dusk > 5_000,
            "19:00 has only {dusk} lit panes over the town (the blue hour needs more)"
        );
        assert!(dusk > 3 * late, "19:00 {dusk} vs 23:00 {late}: evening not much fuller than night");
        // And it is the evening only: midnight and the afternoon are unchanged.
        assert!(lit(&sim, 23.5) < 2_500, "23:30 is not the blue hour");
    }
}

#[cfg(test)]
mod b240_share_tests {
    use super::*;

    /// The lit share of each use's slots at `hour`: (offices, homes).
    fn shares(sim: &crate::Sim, hour: f64) -> (f32, f32) {
        let plan = sim.window_plan(hour, false);
        let (mut on_o, mut n_o, mut on_h, mut n_h) = (0u32, 0u32, 0u32, 0u32);
        for (l, bits) in sim.lots.iter().zip(&plan) {
            if !l.finished() {
                continue;
            }
            match l.kind {
                LotKind::Office | LotKind::Tower => {
                    on_o += bits.count_ones();
                    n_o += SLOTS;
                }
                LotKind::Apartment | LotKind::Townhouse | LotKind::House => {
                    on_h += bits.count_ones();
                    n_h += SLOTS;
                }
                _ => {}
            }
        }
        (on_o as f32 / n_o.max(1) as f32, on_h as f32 / n_h.max(1) as f32)
    }

    /// B240 round 2 (the art bible): offices 15-30 % lit at 19:30 and under 10 %
    /// after 22:00; homes 30-50 % in the evening. A downtown at dusk is dark walls
    /// with some lit floors, not a patchwork of gold.
    #[test]
    fn the_lit_share_follows_the_use_and_the_hour() {
        let mut sim = crate::Sim::with_focus_in(7, crate::Pace::Month, 82, 82, (41.0, 41.0), None);
        // B256: an ordinary town's test (see `theme_tests::pin`).
        crate::theme_tests::pin(&mut sim);
        sim.run_to(45.0 * 86400.0);
        let offices = sim.lots.iter().filter(|l| l.finished() && matches!(l.kind, LotKind::Office | LotKind::Tower)).count();
        let homes = sim.lots.iter().filter(|l| l.finished() && matches!(l.kind, LotKind::Apartment | LotKind::Townhouse | LotKind::House)).count();
        eprintln!("{offices} offices/towers, {homes} homes finished by day 45");
        for h in [18.5, 19.5, 21.0, 23.0] {
            let (o, m) = shares(&sim, h);
            eprintln!("{h:5.2}: offices {:.1} %, homes {:.1} %", o * 100.0, m * 100.0);
        }
        let (o, m) = shares(&sim, 19.5);
        assert!((0.15..=0.30).contains(&o), "offices at 19:30: {:.1} %", o * 100.0);
        assert!((0.30..=0.50).contains(&m), "homes at 19:30: {:.1} %", m * 100.0);
        let (o, _) = shares(&sim, 23.0);
        assert!(o < 0.10, "offices at 23:00: {:.1} %", o * 100.0);
    }
}
