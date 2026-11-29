//! B172 (D163): every adult has work in building and keeping the city.
//!
//! A town's employers are its finished shops and offices; before there are
//! any, and for everyone those leave without a seat, the city itself is the
//! employer. Four kinds of *city works* are derived from the lots, the map and
//! the head count on every sync (never saved):
//!
//! * **building crews** at the sites being built (a hand for each position
//!   the old scripted crew had),
//! * **woodcutters** at the edge of a young town (axe at the trees, logs
//!   carried to a pile by the first lot),
//! * **gardeners** in the parks,
//! * **street crews** sweeping and clearing rubbish about the oldest street.
//!
//! They are ordinary [`JobSlot`]s (kind `Construction` or `Sanitation`, no
//! lot index), so the same assignment, shifts, commutes and payroll apply, and
//! at work the resident is drawn by [`work_figure`] doing the task instead of
//! disappearing indoors. The key to which task a worker has is the door tile.

use crate::people::{door_tile, walkable, Figure, Gait, JobKind, JobSlot, Person, Pose, Prop, World};
use crate::{Lot, LotKind, Stage};
use map::TileMap;

/// Most sites that take a crew at once.
pub const MAX_SITES: usize = 8;
/// Woodcutters stop being a town's business once it has this many people.
pub const WOOD_UNTIL: usize = 320;

/// The crew a site takes, matching the old scripted crew size.
pub fn crew_size(l: &Lot) -> u32 {
    ((l.w * l.h) / 3).clamp(3, 5) as u32
}

fn lot_covers(lots: &[Lot], x: i32, y: i32) -> bool {
    lots.iter().any(|l| x >= l.x - 1 && x <= l.x + l.w && y >= l.y - 1 && y <= l.y + l.h)
}

/// A tree to cut and the tile to stand on beside it, near the town's edge:
/// the nearest tree to the town's middle that is outside the lots and has a
/// standable neighbour. Deterministic (scan order).
pub fn wood_spot(map: &TileMap, lots: &[Lot]) -> Option<((i32, i32), (i32, i32))> {
    let fin: Vec<&Lot> = lots.iter().filter(|l| l.finished()).collect();
    if fin.is_empty() {
        return None;
    }
    let cx = fin.iter().map(|l| l.x + l.w / 2).sum::<i32>() / fin.len() as i32;
    let cy = fin.iter().map(|l| l.y + l.h / 2).sum::<i32>() / fin.len() as i32;
    let mut best: Option<(i32, (i32, i32), (i32, i32))> = None;
    for dy in -18..=18i32 {
        for dx in -18..=18i32 {
            let (x, y) = (cx + dx, cy + dy);
            if !map.in_bounds(x, y) || !map.at(x, y).prop.is_tree() || lot_covers(lots, x, y) {
                continue;
            }
            // The score prefers a tree a few tiles out (a clearing's edge),
            // not one inside the street grid, with a stable tie-break.
            let d = dx.abs() + dy.abs();
            if d < 4 {
                continue;
            }
            for (nx, ny) in [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)] {
                if map.in_bounds(nx, ny)
                    && !map.at(nx, ny).prop.is_something()
                    && walkable(map, nx, ny)
                    && !map.at(nx, ny).kind.is_lane()
                    && !lot_covers(lots, nx, ny)
                {
                    let score = d;
                    if best.map_or(true, |(b, _, _)| score < b) {
                        best = Some((score, (x, y), (nx, ny)));
                    }
                    break;
                }
            }
        }
    }
    best.map(|(_, tree, stand)| (tree, stand))
}

/// The city's own jobs, to be appended to the employers.
pub fn city_works(map: &TileMap, lots: &[Lot], living: usize, motor: bool) -> Vec<JobSlot> {
    let mut out = Vec::new();
    let slot = |door: (i32, i32), kind: JobKind, capacity: u32| JobSlot {
        x: door.0,
        y: door.1,
        door,
        kind,
        lot: u32::MAX,
        capacity,
        wage_band: 0,
    };
    for l in lots.iter().filter(|l| !l.finished() && l.stage >= Stage::Foundation).take(MAX_SITES) {
        out.push(slot(door_tile(l), JobKind::Construction, crew_size(l)));
    }
    // B252 stage C: every neighbourhood and central park keeps its own
    // gardeners (two; four for a central park's lawns and paths); the first
    // six pocket greens share the old posts.
    let big = |l: &&Lot| map::parks::park_size(l.w, l.h) != map::parks::ParkSize::Pocket;
    for l in lots.iter().filter(|l| l.kind == LotKind::Park && l.finished()).filter(big) {
        let central = map::parks::park_size(l.w, l.h) == map::parks::ParkSize::Central;
        out.push(slot(door_tile(l), JobKind::Sanitation, if central { 4 } else { 2 }));
    }
    for l in lots.iter().filter(|l| l.kind == LotKind::Park).filter(|l| !big(l)).take(6) {
        out.push(slot(door_tile(l), JobKind::Sanitation, if l.w * l.h >= 40 { 3 } else { 2 }));
    }
    if let Some(l) = lots.iter().find(|l| l.finished() && matches!(l.kind, LotKind::House | LotKind::LogCabin | LotKind::Townhouse)) {
        out.push(slot(door_tile(l), JobKind::Sanitation, (living as u32 / 25).clamp(2, 10)));
    }
    if living < WOOD_UNTIL && !motor {
        if let Some((_, stand)) = wood_spot(map, lots) {
            out.push(slot(stand, JobKind::Construction, (living as u32 / 5).clamp(4, 14)));
        }
    }
    // One employer per door (a park beside a site, say, must not share a post).
    let mut seen = std::collections::BTreeSet::new();
    out.retain(|j| seen.insert(j.door));
    out
}

fn hash(a: u64, b: u64) -> f32 {
    let mut x = a.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ b.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x ^= x >> 29;
    x = x.wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^= x >> 32;
    ((x >> 8) & 0xFFFF) as f32 / 65536.0
}

fn tri(t: f32) -> f32 {
    let t = t.rem_euclid(2.0);
    if t < 1.0 { t } else { 2.0 - t }
}

/// What a city-works hand is doing at their post right now, or `None` for a
/// resident whose job is not one of the city's. `rank` is this hand's place in
/// the crew at the same door (0, 1, 2...), `hour`/`time` the clock.
/// `mowing`: the grass is growing and dry (spring to autumn, no rain or snow),
/// so a park's gardener may be out with the mower (B252 stage C).
pub fn work_figure(w: &World, p: &Person, id: usize, rank: usize, hour: f64, time: f64, mowing: bool) -> Option<Figure> {
    if !matches!(p.job_kind, JobKind::Construction | JobKind::Sanitation) {
        return None;
    }
    let door = p.job?;
    let lunch = (12.0..12.8).contains(&hour);
    // At the lunch hour a third of the crew sits out to eat, spread along the
    // ground; the rest are in the cab, the hut or the shop.
    if lunch && rank % 3 != 0 {
        return None;
    }
    let mk = |x: f32, y: f32, pose: Pose, prop: Prop, dir: u8, lift: u8, tone: u8, open: bool| Figure {
        x,
        y,
        pose: if lunch && pose != Pose::Walk { Pose::Sit } else { pose },
        tone,
        child: false,
        prop: if lunch { Prop::None } else { prop },
        dir,
        open,
        lift: if lunch { 0 } else { lift },
        gait: Gait::NONE,
    };
    let tone = crate::people::tone_of(p);
    let off_lane = |x: f32, y: f32| {
        if w.map.at(x.floor() as i32, y.floor() as i32).kind.is_lane() { None } else { Some((x, y)) }
    };
    match p.job_kind {
        JobKind::Construction => {
            if let Some(l) = w.lots.iter().find(|l| !l.finished() && door_tile(l) == door) {
                let (mut x, mut y, pose, prop, lift, dir) = crate::people::builder_pose_pub(l, rank % 5, time, l.front);
                if w.map.at(x.floor() as i32, y.floor() as i32).kind.is_lane() {
                    if x > l.x as f32 + l.w as f32 {
                        x = l.x as f32 + l.w as f32 - 0.45;
                    } else {
                        y = l.y as f32 + l.h as f32 - 0.45;
                    }
                }
                return Some(mk(x, y, pose, prop, dir, lift, 8 + (rank % 2) as u8, true));
            }
            // A woodcutter at a tree: find the tree next to the standing tile.
            let (sx, sy) = door;
            let tree = [(sx + 1, sy), (sx - 1, sy), (sx, sy + 1), (sx, sy - 1)]
                .into_iter()
                .find(|&(x, y)| w.map.in_bounds(x, y) && w.map.at(x, y).prop.is_tree());
            let dir_to = |tx: i32, ty: i32| -> u8 {
                if tx > sx { 0 } else if ty > sy { 1 } else if tx < sx { 2 } else { 3 }
            };
            // Hands alternate: axe at the tree, then the carrier to the pile.
            let spread = (rank / 2) as f32 * 0.42 - 0.3;
            if rank % 2 == 0 {
                let (tx, ty) = tree.unwrap_or((sx + 1, sy));
                let (dx, dy) = if tx != sx { (0.0, spread * 0.5) } else { (spread * 0.5, 0.0) };
                return Some(mk(sx as f32 + 0.5 + dx, sy as f32 + 0.5 + dy, Pose::Work, Prop::None, dir_to(tx, ty), 0, tone, false));
            }
            // The woodpile: the first finished lot's door, not further than ten tiles on.
            let pile = w
                .lots
                .iter()
                .filter(|l| l.finished())
                .map(door_tile)
                .min_by_key(|d| (d.0 - sx).abs() + (d.1 - sy).abs())
                .unwrap_or((sx, sy + 3));
            let (px, py) = ((pile.0 - sx).clamp(-9, 9) as f32, (pile.1 - sy).clamp(-9, 9) as f32);
            let phase = hash(id as u64, 91) * 2.0;
            let t = (time as f32 * 0.045 + phase).rem_euclid(2.0);
            let f = tri(t);
            let (x, y) = (sx as f32 + 0.5 + px * f + spread * 0.3, sy as f32 + 0.5 + py * f);
            let (x, y) = off_lane(x, y).unwrap_or((sx as f32 + 0.5, sy as f32 + 0.5));
            let out_way = t < 1.0; // towards the pile, loaded
            let d = if px.abs() >= py.abs() {
                if (px > 0.0) == out_way { 0 } else { 2 }
            } else if (py > 0.0) == out_way {
                1
            } else {
                3
            };
            Some(mk(
                x,
                y,
                if f > 0.04 && f < 0.96 { Pose::Carry } else { Pose::Work },
                if out_way { Prop::Lumber } else { Prop::None },
                d,
                0,
                tone,
                false,
            ))
        }
        JobKind::Sanitation => {
            if let Some(l) = w.lots.iter().find(|l| l.kind == LotKind::Park && door_tile(l) == door) {
                // B252 stage C (D209): in a neighbourhood or central park the
                // gardeners mow the lawn in stripes and sweep the paths.
                if map::parks::park_size(l.w, l.h) != map::parks::ParkSize::Pocket && rank % 3 != 2 {
                    let lay = map::parks::park_layout(l.w, l.h, map::ParkKind::of_style(l.style));
                    let (ox, oy) = (l.x as f32, l.y as f32);
                    if rank % 3 == 0 && mowing {
                        // A stripe of open lawn along x, found from a hashed
                        // start; the mower walks it at about 1 m/s and back.
                        for k in 0..24u64 {
                            let sx = 1.0 + hash(id as u64, 40 + k) * (lay.w - 2.0);
                            let sy = 1.0 + hash(id as u64, 80 + k) * (lay.h - 2.0);
                            let mut len = 0.0f32;
                            while len < 5.0 && map::parks::standable(&lay, sx + len + 0.3, sy) {
                                len += 0.25;
                            }
                            if len < 2.0 || !map::parks::standable(&lay, sx, sy) {
                                continue;
                            }
                            let pace = 0.29; // tiles a second
                            let per = 2.0 * len / pace;
                            let t = (time as f32 + hash(id as u64, 3) * per).rem_euclid(per);
                            let (d, dir) = if t * pace < len { (t * pace, 0) } else { (2.0 * len - t * pace, 2) };
                            let mut f = mk(ox + sx + d, oy + sy, Pose::Mow, Prop::None, dir, 0, 8, true);
                            f.gait = Gait::along(t * pace);
                            return Some(f);
                        }
                    }
                    if !lay.paths.is_empty() {
                        // Sweeping a path: a few metres along it and back, slowly.
                        let (a, b) = lay.paths[(id * 7 + rank) % lay.paths.len()];
                        let len = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt().max(0.5);
                        let t = (time as f32 * 0.012 + hash(id as u64, 9) * 2.0).rem_euclid(2.0);
                        let u = 0.2 + 0.6 * tri(t);
                        let (x, y) = (a.0 + (b.0 - a.0) * u, a.1 + (b.1 - a.1) * u);
                        let (dx, dy) = ((b.0 - a.0) / len, (b.1 - a.1) / len);
                        let fwd = t < 1.0;
                        let dir = if dx.abs() >= dy.abs() {
                            if (dx > 0.0) == fwd { 0 } else { 2 }
                        } else if (dy > 0.0) == fwd {
                            1
                        } else {
                            3
                        };
                        return Some(mk(ox + x, oy + y, Pose::Sweep, Prop::None, dir, 0, 8, true));
                    }
                }
                // A gardener: water the beds, rake the lawn, the odd stroll.
                let a = hash(id as u64, 17);
                let b = hash(id as u64, 29);
                let x = l.x as f32 + 0.8 + a * (l.w as f32 - 1.6).max(0.2);
                let y = l.y as f32 + 0.8 + b * (l.h as f32 - 1.6).max(0.2);
                let (x, y) = if w.in_park_water(x, y) { (door.0 as f32 + 0.5, door.1 as f32 + 0.5) } else { (x, y) };
                let walking = rank % 3 == 2;
                if walking {
                    let t = (time as f32 * 0.04 + a * 2.0).rem_euclid(2.0);
                    let f = tri(t);
                    let (x2, y2) = (x + (f - 0.5) * 2.0, y);
                    let (x2, y2) = if w.in_park_water(x2, y2) { (x, y) } else { (x2, y2) };
                    return Some(mk(x2, y2, Pose::Walk, Prop::Barrow, if t < 1.0 { 0 } else { 2 }, 0, 8, true));
                }
                return Some(mk(x, y, Pose::Work, if rank % 3 == 0 { Prop::Can } else { Prop::None }, (rank % 4) as u8, 0, 8, true));
            }
            // The street crew: sweeping the length of the frontage, a bin cart behind.
            let along = if door.1 != 0 && w.lots.iter().find(|l| door_tile(l) == door).map_or(0, |l| l.front % 2) == 0 { (0.0, 1.0) } else { (1.0, 0.0) };
            let t = (time as f32 * 0.03 + hash(id as u64, 5) * 2.0).rem_euclid(2.0);
            let f = tri(t);
            let span = 4.0 + (rank % 3) as f32 * 1.5;
            let off = (rank / 3) as f32 * 0.4;
            let (x, y) = (
                door.0 as f32 + 0.5 + along.0 * (f - 0.5) * span + along.1 * off,
                door.1 as f32 + 0.5 + along.1 * (f - 0.5) * span + along.0 * off,
            );
            let (x, y) = off_lane(x, y).unwrap_or((door.0 as f32 + 0.5, door.1 as f32 + 0.5));
            let d = if t < 1.0 {
                if along.0 > 0.0 { 0 } else { 1 }
            } else if along.0 > 0.0 {
                2
            } else {
                3
            };
            // (B252 stage C: the crew's brooms are a sweep cycle, not the
            // generic work loop.)
            Some(mk(x, y, if rank % 3 == 0 { Pose::Walk } else { Pose::Sweep }, if rank % 3 == 0 { Prop::Barrow } else { Prop::None }, d, 0, 8, false))
        }
        _ => None,
    }
}
