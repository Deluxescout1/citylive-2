//! B94b/D91/D94: junction reservations. Road vehicles never share ground.
//!
//! Between junctions a vehicle follows the one in front (`avoid.rs`). Wherever
//! two paths can meet (a crossing, a vehicle turning in or out of a street, a
//! driveway joining it, a car park) every vehicle books the ground it will
//! sweep **before** it gets there, and only goes in when nobody else holds any
//! of it.
//!
//! * Where paths can meet is read off the vehicles' own routes, every step:
//!   a tile is a *meeting place* for a vehicle when another vehicle's route
//!   crosses it the other way, or turns, starts or ends on or beside it, or
//!   when this one turns there and anybody else is about. Two vehicles that go
//!   the same way, or opposite ways in their own lanes, never meet, so a
//!   long straight avenue is not a junction and costs nothing.
//! * The ground is a grid of small cells (a quarter of a tile). A booking is
//!   the set of cells the vehicle's real body sweeps along its real path
//!   through the meeting place (the straight bar, or the swinging body on a
//!   turn), and for each cell the route distance after which the vehicle has
//!   finished with it. A cell is released as the tail passes it, not when the
//!   whole junction is clear.
//! * Bookings are granted first come, first served (the time a vehicle first
//!   asked); a vehicle that has waited a long time is served first and its
//!   place is kept for it. A vehicle that is let in keeps its place against
//!   one that has not asked yet, so a grant does not flicker.
//! * No blocking the box: a vehicle is only let in when the road beyond has
//!   room for its whole body. A vehicle that is refused stops short of the
//!   first cell with the ordinary braking rule.
//! * Lights and shut barriers are an extra gate: nobody is booked in while the
//!   way is red, so a red light never holds cells.
//! * A vehicle that is inside, or too close to stop, is *committed*: it is
//!   never refused. A driver in a lapse (the crash machinery) ignores the whole
//!   thing, and that is what makes a crash.
//!
//! Everything is decided again every step from the vehicles' present state;
//! only the committed vehicles' ground is carried by their own position, so a
//! stale grant can never hold a junction.

use std::collections::HashMap as StdMap;
use std::hash::{BuildHasherDefault, Hasher};

/// A small fast hasher for the tile and cell keys (the standard one is built to
/// resist attack, which these maps do not need).
#[derive(Default, Clone, Copy)]
pub struct Fx(u64);

impl Hasher for Fx {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0.rotate_left(5) ^ b as u64).wrapping_mul(0x517c_c1b7_2722_0a95);
        }
    }
    fn write_i32(&mut self, i: i32) {
        self.0 = (self.0.rotate_left(5) ^ i as u32 as u64).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
    fn write_u32(&mut self, i: u32) {
        self.0 = (self.0.rotate_left(5) ^ i as u64).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
    fn write_usize(&mut self, i: usize) {
        self.0 = (self.0.rotate_left(5) ^ i as u64).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}

pub type HashMap<K, V> = StdMap<K, V, BuildHasherDefault<Fx>>;

use crate::collide::Aabb;
use crate::traffic::Vehicle;
use crate::Sim;

/// Cell size, in tiles.
const CELL: f32 = 0.25;
/// How far the swept body is inflated, tiles (the sampling step and a little
/// slack for the speed ramp).
const MARGIN: f32 = 0.09;
/// Sampling step along the route, tiles.
const STEP: f32 = 0.07;
/// Longest run of consecutive meeting-place tiles booked as one passage.
const MAX_TILES: usize = 8;
/// How much of its route ahead (and behind) a vehicle shows to the others.
const REACH: f32 = 8.0;
const BEHIND: f32 = 1.4;
/// B94d: a vehicle in the room beyond a junction only counts as driving away
/// (and so as no obstacle) when it is moving at about this speed (tiles per
/// second); a creeping queue is not.
const ROOM_LEADER_VEL: f32 = 0.55;

type Tile = (i32, i32);

#[cfg(test)]
thread_local! {
    /// B193 trace (tests only): why each vehicle holds ground or was let in this step.
    pub(crate) static JTRACE: std::cell::RefCell<Vec<(usize, String)>> = const { std::cell::RefCell::new(Vec::new()) };
    /// B248: the trace is kept only while a test asks for it. Always on, it
    /// grew by every step's lines and was re-walked every step, so a long
    /// siren run (B150's 80,000 steps) went quadratic and never finished.
    pub(crate) static JTRACE_ON: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
#[cfg(test)]
fn jtrace(i: usize, s: String) {
    if JTRACE_ON.with(|o| o.get()) {
        JTRACE.with(|t| t.borrow_mut().push((i, s)));
    }
}
#[cfg(test)]
pub(crate) fn trace_key(v: &Vehicle) -> u64 {
    v.started.to_bits() ^ ((v.from.0 as u64) << 8) ^ ((v.from.1 as u64) << 20) ^ ((v.to.0 as u64) << 32) ^ ((v.to.1 as u64) << 44) ^ ((v.kind as u64) << 56)
}
/// B193: how far ahead (centre, route) a committed vehicle's ground is
/// contested against other committed vehicles.
fn claim_reach() -> f32 {
    #[cfg(test)]
    {
        static R: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
        return *R.get_or_init(|| std::env::var("B193_REACH").ok().and_then(|x| x.parse().ok()).unwrap_or(3.5));
    }
    #[cfg(not(test))]
    3.5
}
/// Tests only: a constant overridden from the environment (tuning runs).
#[cfg(test)]
fn tune(name: &'static str, def: f32) -> f32 {
    use std::sync::Mutex;
    static M: Mutex<Vec<(&'static str, f32)>> = Mutex::new(Vec::new());
    let mut m = M.lock().unwrap();
    if let Some(e) = m.iter().find(|e| e.0 == name) {
        return e.1;
    }
    let v = std::env::var(name).ok().and_then(|x| x.parse().ok()).unwrap_or(def);
    m.push((name, v));
    v
}
#[cfg(not(test))]
#[inline(always)]
fn tune(_name: &'static str, def: f32) -> f32 {
    def
}
/// Tests only: `B193_OFF=1` switches the committed-vehicle yields off (A/B runs).
#[cfg(test)]
fn b193_off() -> bool {
    static OFF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *OFF.get_or_init(|| std::env::var("B193_OFF").is_ok())
}
#[cfg(not(test))]
#[inline(always)]
fn b193_off() -> bool {
    false
}
#[cfg(not(test))]
#[inline(always)]
fn jtrace(_i: usize, _s: String) {}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Deny {
    None,
    /// Somebody holds (or has been waiting longer for) some of the ground.
    Cells,
    /// No room for the whole body beyond.
    Room,
    /// A light or a barrier is against it.
    Gate,
    /// The vehicle in front of it is not through yet.
    Leader,
    /// It holds back for a siren (it stops at its line, as if refused).
    Siren,
}

/// Key for cached turn sweeps per junction shape and vehicle kind.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct PassageKey {
    pub kind: u8,
    pub dir_in: (i8, i8),
    pub dir_out: (i8, i8),
    pub rel_tiles: Vec<(i8, i8)>,
}

#[derive(Clone, Debug)]
pub struct CachedPassage {
    pub rel_cells: Vec<((i32, i32), f32, f32)>,
    pub rel_enter: f32,
    pub rel_exit: f32,
}

/// The managed state of one signalized junction (B94c item 1): which axis
/// has the green, since when, and until when (`start` may sit in the near
/// future — the one-second all-red after a handover).
#[derive(Clone, Copy, Debug)]
pub struct SignalState {
    /// Axis 0 (east-west) or 1 (north-south).
    pub axis: u8,
    /// Sim seconds the current green began.
    pub start: f64,
    /// Sim seconds the current green ends (extended by demand, bounded).
    pub until: f64,
}

/// The ground one vehicle needs for one passage.
#[derive(Clone, Debug)]
pub struct Passage {
    /// Each cell, the route distance (of the vehicle's centre) at which the
    /// body first touches it and the distance after which it has left it.
    pub cells: Vec<((i32, i32), f32, f32)>,
    /// Centre distance at which the body first touches a cell, and at which it
    /// has left the last one.
    pub enter: f32,
    pub exit: f32,
    /// The meeting-place tiles, with the route distance of their centre.
    pub tiles: Vec<(Tile, f32)>,
    /// The route ends inside the passage.
    pub ends: bool,
}

/// One vehicle's booking state.
#[derive(Clone, Debug)]
pub struct Jn {
    pub pass: Option<Passage>,
    pub next: Option<Passage>,
    /// When it first asked for this passage (traffic clock), or < 0, and which
    /// passage (its first tile) that was.
    pub stamp: f64,
    pub stamp_for: Tile,
    pub granted: bool,
    /// The first tile of the passage the last grant was for.
    pub granted_for: Tile,
    /// It was let in by a booking (not merely too close to stop): the lamp
    /// turning red does not stop it inside the junction.
    pub booked: bool,
    pub deny: Deny,
    /// The vehicle it is waiting for.
    pub blocker: u16,
    /// Until this traffic-clock time the vehicle is waiting for people on a
    /// crossing: the walkers who have not stepped out yet wait at the kerb for
    /// it (the people's side of the same courtesy), so a crowd cannot hold a
    /// street for ever.
    pub yield_until: f64,
    /// What held the vehicle back at its last step: 0 nothing, 1 the vehicle in
    /// front, 2 a wreck, 3 a person, 4 a junction booking, 5 a light, 6 a
    /// barrier (diagnostics).
    pub why: u8,
    /// Stuck handling (`jam.rs`): when it last looked for another way, until
    /// when its room-beyond check is waived (a ring that cannot turn), and
    /// whether it has been sent to leave.
    pub reroute_at: f64,
    pub force_until: f64,
    /// B247 r4: until when it may creep past the bookings at walking pace
    /// (a ring nothing else broke, its real body clear of every other).
    pub creep_until: f64,
    /// B247 r5: the clock when that creep began.
    pub creep_from: f64,
    /// ... and the route distance where that passage ends.
    pub creep_to: f32,
    pub leaving: bool,
    /// The vehicle in front of it at its last step (the waiting-for graph).
    pub leader: u16,
    /// B193: it was giving way to another committed vehicle at its last step
    /// (it keeps doing so until that one is through, even once it is too close
    /// to have stopped from full speed: it has been slowing for it).
    pub yielding: bool,
    /// B193: traffic-clock time since when it has been committed to the
    /// ground ahead without a break (< 0: it is not). First committed, first
    /// through, when two committed vehicles want the same cells.
    pub since: f64,
    /// B273: where the body first touches the ground it was refused at its
    /// last step (its stop line is just short of that).
    pub refused_at: f32,
}

impl Default for Jn {
    fn default() -> Self {
        Jn {
            pass: None,
            next: None,
            stamp: -1.0,
            stamp_for: (i32::MIN, i32::MIN),
            granted: false,
            granted_for: (i32::MIN, i32::MIN),
            booked: false,
            deny: Deny::None,
            blocker: u16::MAX,
            yield_until: -1.0,
            why: 0,
            reroute_at: -1000.0,
            force_until: -1.0,
            creep_until: -1.0,
            creep_from: -1.0,
            creep_to: 0.0,
            leaving: false,
            leader: u16::MAX,
            yielding: false,
            since: -1.0,
            refused_at: f32::MAX,
        }
    }
}

impl Jn {
    /// The route changed (a reroute): forget the plan.
    pub fn reset(&mut self) {
        *self = Jn::default();
    }
}

/// What the junctions say about one vehicle this step.
#[derive(Clone, Copy, Debug)]
pub struct JCap {
    pub cap: f32,
    pub by: u16,
}

/// One tile of a vehicle's route as the others see it.
#[derive(Clone, Copy, Debug)]
struct Row {
    t: Tile,
    d: f32,
    /// 0..4 for a straight pass along +x, -x, +y, -y; 4 for a turn, start or
    /// end on or beside the tile.
    kind: u8,
}

fn dir_kind(dx: i32, dy: i32) -> u8 {
    match (dx, dy) {
        (1, 0) => 0,
        (-1, 0) => 1,
        (0, 1) => 2,
        _ => 3,
    }
}

fn cell_of(x: f32) -> i32 {
    (x / CELL).floor() as i32
}

fn cells_of(b: &Aabb, out: &mut Vec<(i32, i32)>) {
    let (x0, x1) = (cell_of(b.x0 + 1e-4), cell_of(b.x1 - 1e-4));
    let (y0, y1) = (cell_of(b.y0 + 1e-4), cell_of(b.y1 - 1e-4));
    for cy in y0..=y1 {
        for cx in x0..=x1 {
            out.push((cx, cy));
        }
    }
}

/// B247 r4: the cells a body (grown by `m`) touches: round a corner, those
/// its real corners reach, not every cell of a box round it.
fn body_cells(b: &crate::collide::Body, m: f32, out: &mut Vec<(i32, i32)>) {
    let mut all = Vec::new();
    cells_of(&grow(b.aabb(), m), &mut all);
    if b.turn.is_none() {
        out.extend(all);
        return;
    }
    for c in all {
        let q = Aabb { x0: c.0 as f32 * CELL + 1e-4, y0: c.1 as f32 * CELL + 1e-4, x1: (c.0 + 1) as f32 * CELL - 1e-4, y1: (c.1 + 1) as f32 * CELL - 1e-4 };
        if b.touches(&q, m) {
            out.push(c);
        }
    }
}

fn grow(b: Aabb, m: f32) -> Aabb {
    Aabb { x0: b.x0 - m, y0: b.y0 - m, x1: b.x1 + m, y1: b.y1 + m }
}

/// The tiles of `v`'s route near it, each with how it uses them.
fn rows_of(v: &Vehicle, rlen: f32, out: &mut Vec<Row>) {
    let c = v.travelled;
    let (lo, hi) = (c - BEHIND, c + tune("B193_ROWS", REACH));
    let nseg = v.route.len().saturating_sub(1);
    let mut acc = 0.0f32;
    let push_turn = |out: &mut Vec<Row>, t: Tile, d: f32| out.push(Row { t, d, kind: 4 });
    for (k, w) in v.route.windows(2).enumerate() {
        let seg = ((w[1].0 - w[0].0).abs() + (w[1].1 - w[0].1).abs()) as f32;
        if seg <= 0.0 {
            continue;
        }
        if acc + seg + 1.0 < lo {
            acc += seg;
            continue;
        }
        if acc - 1.0 > hi {
            break;
        }
        let (dx, dy) = ((w[1].0 - w[0].0).signum(), (w[1].1 - w[0].1).signum());
        let n = seg as i32;
        let kind = dir_kind(dx, dy);
        for j in 0..=n {
            if j == 0 && k > 0 {
                continue;
            }
            let d = acc + j as f32;
            if d < lo - 0.5 || d > hi {
                continue;
            }
            out.push(Row { t: (w[0].0 + dx * j, w[0].1 + dy * j), d, kind });
        }
        // A bend: the node and the tiles either side of it are all swept.
        if k + 1 < nseg {
            let w2 = v.route[k + 2];
            let (dx2, dy2) = ((w2.0 - w[1].0).signum(), (w2.1 - w[1].1).signum());
            if (dx2, dy2) != (dx, dy) && (dx2, dy2) != (0, 0) {
                let d = acc + seg;
                if d >= lo - 1.5 && d <= hi + 1.0 {
                    push_turn(out, w[1], d);
                    push_turn(out, (w[1].0 - dx, w[1].1 - dy), d - 1.0);
                    push_turn(out, (w[1].0 + dx2, w[1].1 + dy2), d + 1.0);
                }
            }
        }
        // Where a vehicle starts, it is not yet in the stream.
        if k == 0 && c < 1.2 {
            push_turn(out, w[0], 0.0);
            push_turn(out, (w[0].0 + dx, w[0].1 + dy), 1.0);
            if seg >= 1.5 {
                push_turn(out, (w[0].0 + dx * 2, w[0].1 + dy * 2), 2.0);
            }
        }
        acc += seg;
    }
    // Where it ends it stops, or leaves the street, there.
    if rlen <= hi + 1.0 && rlen >= lo - 1.0 {
        if let Some(&e) = v.route.last() {
            push_turn(out, e, rlen);
            if v.route.len() >= 2 {
                let p = v.route[v.route.len() - 2];
                let (dx, dy) = ((e.0 - p.0).signum(), (e.1 - p.1).signum());
                push_turn(out, (e.0 - dx, e.1 - dy), rlen - 1.0);
                if ((e.0 - p.0).abs() + (e.1 - p.1).abs()) >= 2 {
                    push_turn(out, (e.0 - dx * 2, e.1 - dy * 2), rlen - 2.0);
                }
            }
        }
    }
}

type Use = [u8; 5];

/// Can a vehicle that uses a tile as `own` meet one that uses it as `tot`
/// (which includes `own`)?
fn meets(own: &Use, tot: &Use) -> bool {
    let mut o = [0u8; 5];
    for k in 0..5 {
        o[k] = tot[k].saturating_sub(own[k]);
    }
    if o[4] > 0 {
        return true;
    }
    let others_any = o[0] + o[1] + o[2] + o[3] > 0;
    if own[4] > 0 && others_any {
        return true;
    }
    let (ax, ay) = (own[0] + own[1] > 0, own[2] + own[3] > 0);
    let (ox, oy) = (o[0] + o[1] > 0, o[2] + o[3] > 0);
    (ax && oy) || (ay && ox)
}

impl Sim {
    /// Keep the set of tiles under car places current.
    pub(crate) fn refresh_drv_tiles(&mut self) {
        if self.traffic.drv_n == self.lots.len() + 1 {
            return;
        }
        let mut set = std::collections::HashSet::new();
        for l in &self.lots {
            if crate::collide::drivable_lot(l.kind) {
                for y in l.y..l.y + l.h {
                    for x in l.x..l.x + l.w {
                        set.insert((x, y));
                    }
                }
            }
        }
        self.traffic.drv_tiles = set;
        self.traffic.drv_n = self.lots.len() + 1;
    }

    /// The passages of one vehicle: the meeting places on its way, in groups
    /// (the first, and the one after it).
    fn passages_of(
        &self,
        v: &Vehicle,
        rows: &[Row],
        usage: &HashMap<Tile, Use>,
        rlen: f32,
    ) -> (Option<Passage>, Option<Passage>) {
        let c = v.travelled;
        let hl = v.kind.length() * 0.5;
        let merge = (v.kind.length() + 0.7).max(1.4);
        // This vehicle's own use of each tile (a handful of tiles: a list).
        let mut own: Vec<(Tile, Use)> = Vec::with_capacity(rows.len());
        for r in rows {
            match own.iter_mut().find(|(t, _)| *t == r.t) {
                Some(e) => e.1[r.kind as usize] += 1,
                None => {
                    let mut u = [0u8; 5];
                    u[r.kind as usize] = 1;
                    own.push((r.t, u));
                }
            }
        }
        let mut zone: Vec<(Tile, f32)> = Vec::new();
        for r in rows {
            if r.d + 0.5 + 0.04 < c - hl {
                continue;
            }
            if zone.iter().any(|z| z.0 == r.t) {
                continue;
            }
            let o = own.iter().find(|(t, _)| *t == r.t).map(|e| e.1).unwrap_or([0; 5]);
            let tot = usage.get(&r.t).copied().unwrap_or([0; 5]);
            // Where this vehicle itself turns, starts or ends is always booked,
            // so the place it has to stop for does not jump about as others
            // come and go.
            if o[4] > 0 || meets(&o, &tot) {
                // The distance of the tile's centre along the route.
                let d = rows.iter().find(|q| q.t == r.t && q.kind < 4).map(|q| q.d).unwrap_or(r.d);
                zone.push((r.t, d));
            }
        }
        if zone.is_empty() {
            return (None, None);
        }
        zone.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
        // Groups: tiles with less than a vehicle's room of street between.
        let mut groups: Vec<Vec<(Tile, f32)>> = Vec::new();
        for z in zone {
            let join = match groups.last() {
                Some(g) => {
                    let last = g[g.len() - 1].1;
                    (z.1 - 0.5) - (last + 0.5) < merge && g.len() < tune("B193_MAXT", MAX_TILES as f32) as usize
                }
                None => false,
            };
            if join {
                groups.last_mut().unwrap().push(z);
            } else {
                if groups.len() == 2 {
                    break;
                }
                groups.push(vec![z]);
            }
        }
        // A passage depends only on the route and on which tiles are meeting
        // places, so while those are the same last step's is used again.
        let reuse = |g: Vec<(Tile, f32)>, old: &Option<Passage>| -> Option<Passage> {
            if let Some(p) = old {
                if p.tiles == g && !p.cells.is_empty() {
                    return Some(p.clone());
                }
            }
            self.sample_passage(v, g, rlen)
        };
        let mut it = groups.into_iter();
        let a = it.next().and_then(|g| {
            // The new first group may be the old second one (the vehicle moved on).
            if v.jn.next.as_ref().map_or(false, |p| p.tiles == g) {
                reuse(g, &v.jn.next)
            } else {
                reuse(g, &v.jn.pass)
            }
        });
        let b = it.next().and_then(|g| {
            if v.jn.next.as_ref().map_or(false, |p| p.tiles == g) {
                reuse(g, &v.jn.next)
            } else {
                reuse(g, &v.jn.pass)
            }
        });
        (a, b)
    }

    /// Sweep the body along the route through one group of tiles and note the
    /// cells it touches, and until when.
    fn sample_passage(&self, v: &Vehicle, tiles: Vec<(Tile, f32)>, rlen: f32) -> Option<Passage> {
        let t0 = tiles[0].0;
        let first_d = tiles[0].1;
        let last_d = tiles[tiles.len() - 1].1;
        let dir_in = {
            let d = v.dir_at((first_d - 0.4).max(0.0));
            (d.0.round() as i8, d.1.round() as i8)
        };
        let dir_out = {
            let d = v.dir_at(last_d + 0.6);
            (d.0.round() as i8, d.1.round() as i8)
        };
        let rel_tiles: Vec<(i8, i8)> = tiles
            .iter()
            .map(|(t, _)| ((t.0 - t0.0) as i8, (t.1 - t0.1) as i8))
            .collect();
        let key = PassageKey {
            kind: v.kind as u8,
            dir_in,
            dir_out,
            rel_tiles,
        };

        let cell_base_x = cell_of(t0.0 as f32);
        let cell_base_y = cell_of(t0.1 as f32);

        let hl = v.kind.length() * 0.5;
        let c_hi = (last_d + 0.5 + hl + 0.45).min(rlen + 0.05);
        // B94d: a sweep clipped by the start or the end of the route is not the
        // sweep of the shape: caching it handed every later vehicle a passage
        // whose `enter` was nearly a body length too late (a vehicle starting
        // in the tile cannot be swept from before its start), so waiting
        // vehicles stood with their noses in the box. Only whole sweeps are
        // cached or read back.
        let whole = first_d - 0.5 - hl - 0.45 >= 0.0 && last_d + 0.5 + hl + 0.45 <= rlen + 0.05;

        // B94c item 5: Turn sweep cache per junction shape and vehicle kind.
        if let Some(cached) = self.traffic.passage_cache.borrow().get(&key).filter(|_| whole) {
            let cells: Vec<((i32, i32), f32, f32)> = cached
                .rel_cells
                .iter()
                .map(|&(c, first, last)| {
                    (
                        (c.0 + cell_base_x, c.1 + cell_base_y),
                        first + first_d,
                        last + first_d,
                    )
                })
                .collect();
            let enter = cached.rel_enter + first_d;
            let exit = cached.rel_exit + first_d;
            return Some(Passage {
                cells,
                enter,
                exit,
                tiles,
                ends: c_hi >= rlen,
            });
        }

        // (Not clipped to the vehicle's own position: the sample grid, and so the
        // place it has to stop for, must not shift as it creeps up to it.)
        let c_lo = (first_d - 0.5 - hl - 0.45).max(0.0);
        if c_lo > c_hi {
            return None;
        }
        let in_zone = |c: (i32, i32)| -> bool {
            let tx = ((c.0 as f32 + 0.5) * CELL).floor() as i32;
            let ty = ((c.1 as f32 + 0.5) * CELL).floor() as i32;
            tiles.iter().any(|(t, _)| *t == (tx, ty))
        };
        let mut cells: Vec<((i32, i32), f32, f32)> = Vec::new();
        let mut enter = f32::MAX;
        let mut exit = f32::MIN;
        let mut buf: Vec<(i32, i32)> = Vec::new();
        let (mut k, mut acc) = (0usize, 0.0f32);
        let mut c = c_lo;
        loop {
            let (body, _, k2, acc2) = v.body_from(c, 0.0, true, k, acc);
            k = k2;
            acc = acc2;
            buf.clear();
            body_cells(&body, MARGIN, &mut buf);
            let mut any = false;
            for &cell in &buf {
                if !in_zone(cell) {
                    continue;
                }
                any = true;
                match cells.iter_mut().find(|(q, _, _)| *q == cell) {
                    Some(e) => e.2 = c,
                    None => cells.push((cell, c, c)),
                }
            }
            if any {
                enter = enter.min(c);
                exit = exit.max(c);
            }
            if c >= c_hi {
                break;
            }
            c = (c + STEP).min(c_hi);
        }
        if cells.is_empty() {
            return None;
        }
        for e in cells.iter_mut() {
            e.1 -= STEP * 0.5;
            e.2 += STEP * 0.5;
        }
        // A booking whose first sample is the vehicle's own position is one it
        // is already in.
        let enter = enter - STEP * 0.5;
        let exit = exit + STEP * 0.5;

        // Memoize the relative sweep
        let rel_cells: Vec<((i32, i32), f32, f32)> = cells
            .iter()
            .map(|&(c, f, l)| {
                (
                    (c.0 - cell_base_x, c.1 - cell_base_y),
                    f - first_d,
                    l - first_d,
                )
            })
            .collect();
        if whole {
            self.traffic.passage_cache.borrow_mut().insert(
                key,
                CachedPassage {
                    rel_cells,
                    rel_enter: enter - first_d,
                    rel_exit: exit - first_d,
                },
            );
        }

        Some(Passage { cells, enter, exit, tiles, ends: c_hi >= rlen })
    }

    /// Demand estimation: count vehicles approaching on each axis of a signalized junction.
    pub(crate) fn light_demand(&self, light_tile: (i32, i32)) -> [u32; 2] {
        let mut demand = [0u32; 2];
        let lt = (light_tile.0 as f32 + 0.5, light_tile.1 as f32 + 0.5);
        for o in &self.traffic.vehicles {
            if o.wreck || o.done_scene() {
                continue;
            }
            let (p, _) = o.pose();
            let dx = (p.0 - lt.0).abs();
            let dy = (p.1 - lt.1).abs();
            if dx <= 8.5 && dy <= 8.5 {
                let dir = o.dir_at(o.travelled);
                let forward = (lt.0 - p.0) * dir.0 + (lt.1 - p.1) * dir.1;
                let perp = ((lt.0 - p.0) * dir.1 - (lt.1 - p.1) * dir.0).abs();
                if forward > -0.2 && forward < 8.5 && perp < 0.8 {
                    let ax = if dir.0.abs() > 0.5 { 0 } else { 1 };
                    demand[ax] += 1;
                }
            }
        }
        demand
    }

    /// B94c item 1: Real signal phases, run on demand.
    ///
    /// Each light keeps a little state of its own (`Traffic::signals`): which
    /// axis has the green, since when, and until when. The step holds the green
    /// while its axis is still queuing (bounded, so the other axis cannot
    /// starve), hands it over once the axis drains and the other is waiting,
    /// and gives the new axis a one-second all-red to clear first. A light no
    /// step has managed yet behaves like the fixed schedule.
    ///
    /// Phase shape: through and right for the axis; on an avenue the last part
    /// of the base green is a protected left (the left crosses the oncoming
    /// lane, so both other halves go red for those seconds). Any extension
    /// after the base green carries through traffic only.
    const SIGNAL_CLEAR: f64 = 1.0;
    const SIGNAL_BASE_GREEN: f64 = 14.0;
    const SIGNAL_MAX_GREEN: f64 = 32.0;

    /// The stateless schedule a light follows before anybody manages it: a
    /// 30 s cycle, 14 s per axis, a 1 s all-red between.
    fn scheduled_signal(&self, lx: i32, ly: i32) -> SignalState {
        let off = ((lx * 7 + ly * 13).abs() % 30) as f64;
        let t = (self.live_clock() + off).rem_euclid(30.0);
        if t < 14.0 {
            SignalState { axis: 0, start: self.live_clock() - t, until: self.live_clock() + (14.0 - t) }
        } else if t < 29.0 {
            let t1 = t - 15.0;
            SignalState {
                axis: 1,
                start: self.live_clock() - t1,
                until: self.live_clock() + (14.0 - t1),
            }
        } else {
            SignalState {
                axis: 0,
                start: self.live_clock() + Self::SIGNAL_CLEAR,
                until: self.live_clock() + Self::SIGNAL_CLEAR + Self::SIGNAL_BASE_GREEN,
            }
        }
    }

    /// One demand step of every managed light. Called once per traffic step.
    pub(crate) fn signal_step(&mut self) {
        if self.streetworks.lights.is_empty() {
            return;
        }
        let lights: Vec<(i32, i32)> = self.streetworks.lights.iter().copied().collect();
        for &(lx, ly) in &lights {
            let tile = (lx, ly);
            let mut st = self
                .traffic
                .signals
                .get(&tile)
                .cloned()
                .unwrap_or_else(|| self.scheduled_signal(lx, ly));
            let demand = self.light_demand(tile);
            // Hold the green while the axis is still queuing it, up to the
            // bound (a rush hour is not a free pass: the other axis is owed
            // its turn before this queue may refill).
            if demand[st.axis as usize] > 0 && st.until - self.live_clock() < 3.0 {
                st.until = (st.until + 4.0).min(st.start + Self::SIGNAL_MAX_GREEN);
            }
            let other: u8 = 1 - st.axis;
            let drained = self.live_clock() >= st.start
                && demand[st.axis as usize] == 0
                && (st.until - self.live_clock()) < 6.0;
            // The green is spent, or the axis is drained and the other is
            // waiting: hand it over.
            if self.live_clock() >= st.until || (drained && demand[other as usize] > 0) {
                st = SignalState {
                    axis: other,
                    start: self.live_clock() + Self::SIGNAL_CLEAR,
                    until: self.live_clock() + Self::SIGNAL_CLEAR + Self::SIGNAL_BASE_GREEN,
                };
            }
            self.traffic.signals.insert(tile, st);
        }
    }

    pub(crate) fn light_sees_red(&self, light_tile: (i32, i32), v: &Vehicle, at_dist: f32) -> bool {
        let dir_in = v.dir_at((at_dist - 0.4).max(0.0));
        let dir_out = v.dir_at(at_dist + 0.6);
        let axis = if dir_in.0.abs() > 0.5 { 0 } else { 1 };
        let cross = dir_in.0 * dir_out.1 - dir_in.1 * dir_out.0;
        let is_left = cross < -0.1;
        let is_ave = if axis == 0 {
            self.road_class(light_tile.0 + 1, light_tile.1) == crate::roads::RoadClass::Avenue
                || self.road_class(light_tile.0 - 1, light_tile.1) == crate::roads::RoadClass::Avenue
        } else {
            self.road_class(light_tile.0, light_tile.1 + 1) == crate::roads::RoadClass::Avenue
                || self.road_class(light_tile.0, light_tile.1 - 1) == crate::roads::RoadClass::Avenue
        };
        let st = self
            .traffic
            .signals
            .get(&light_tile)
            .cloned()
            .unwrap_or_else(|| self.scheduled_signal(light_tile.0, light_tile.1));
        // The wrong axis, or the all-red that follows a handover.
        if st.axis != axis || self.live_clock() < st.start {
            return true;
        }
        if is_ave {
            let t = self.live_clock() - st.start;
            // 0..11 through and right; 11..14 the protected left; an
            // extension beyond 14 carries through traffic only.
            if is_left {
                // B94d: the window is for lefts that have oncoming traffic to
                // wait for. A left with nobody coming the other way goes on the
                // green (the cell bookings still decide any straggler): a head of
                // a queue that missed its three seconds (for room beyond, or for
                // the cell bookings) used to wait a whole cycle, and again.
                !(11.0..14.0).contains(&t) && self.oncoming_near(light_tile, dir_in)
            } else {
                (11.0..14.0).contains(&t) && self.oncoming_left_waits(light_tile, dir_in)
            }
        } else {
            // No avenue: lefts go on the green permissively and give way to
            // the oncoming traffic (the cell bookings decide the crossing).
            false
        }
    }

    /// Is anybody coming at this junction from the opposite side (same axis,
    /// facing the other way, within sight)?
    pub(crate) fn oncoming_near(&self, light_tile: (i32, i32), dir_in: (f32, f32)) -> bool {
        let lt = (light_tile.0 as f32 + 0.5, light_tile.1 as f32 + 0.5);
        self.traffic.vehicles.iter().any(|o| {
            if o.wreck || o.done_scene() {
                return false;
            }
            let (p, _) = o.pose();
            let d = o.dir_at(o.travelled);
            if d.0 * dir_in.0 + d.1 * dir_in.1 > -0.5 {
                return false;
            }
            let forward = (lt.0 - p.0) * d.0 + (lt.1 - p.1) * d.1;
            let perp = ((lt.0 - p.0) * d.1 - (lt.1 - p.1) * d.0).abs();
            forward > -0.2 && forward < 6.0 && perp < 0.8
        })
    }

    /// Is a left turner waiting for the protected window on the other side of
    /// the junction (so through traffic is held red for it)? Nobody waiting:
    /// the through traffic keeps going.
    pub(crate) fn oncoming_left_waits(&self, light_tile: (i32, i32), dir_in: (f32, f32)) -> bool {
        let lt = (light_tile.0 as f32 + 0.5, light_tile.1 as f32 + 0.5);
        self.traffic.vehicles.iter().any(|o| {
            if o.wreck || o.done_scene() || o.vel > 0.3 {
                return false;
            }
            let (p, _) = o.pose();
            let d = o.dir_at(o.travelled);
            if d.0 * dir_in.0 + d.1 * dir_in.1 > -0.5 {
                return false;
            }
            let forward = (lt.0 - p.0) * d.0 + (lt.1 - p.1) * d.1;
            let perp = ((lt.0 - p.0) * d.1 - (lt.1 - p.1) * d.0).abs();
            if !(forward > -0.2 && forward < 3.0 && perp < 0.8) {
                return false;
            }
            // turning left at this junction?
            let dn = o.dir_at(o.travelled + forward + 0.6);
            d.0 * dn.1 - d.1 * dn.0 < -0.1
        })
    }

    /// Whether a light or a barrier is against `v` along its passage.
    fn gate_closed(&self, v: &Vehicle, p: &Passage, shut: &[(i32, i32)]) -> bool {
        if !shut.is_empty() {
            // B247 r3: a crossing the vehicle is already on, and every shut
            // tile joined to it, is driven off, never waited for (as in the
            // traffic step's barrier rule). Counted here, it refused a taxi on
            // the rails its next passage, and the train waited for the taxi:
            // the barriers stayed down for the rest of the run.
            let hl = v.kind.length() * 0.5;
            let on = [v.tile_at((v.travelled - hl).max(0.0)), v.tile_at(v.travelled), v.tile_at(v.travelled + hl - 0.05)];
            let mut through = on.iter().any(|t| shut.contains(t));
            let mut c = p.enter.max(0.0);
            while c <= p.exit + 1.0 {
                let t = v.tile_at(c);
                let shut_here = shut.contains(&t);
                if through && !shut_here && !on.contains(&t) {
                    through = false;
                }
                if shut_here && !through {
                    return true;
                }
                c += 0.25;
            }
        }
        // B150: the lights are pre-empted for a siren.
        if !self.streetworks.lights.is_empty() && !(v.siren_on() && !self.traffic.em.yield_off) {
            for &(t, d) in &p.tiles {
                if self.streetworks.lights.contains(&t) {
                    return self.light_sees_red(t, v, d);
                }
            }
        }
        false
    }

    /// B315: is vehicle `i` stopped at a light the siren has pre-empted, with
    /// its way into the junction barred by that light? Then it cannot move
    /// while the siren passes, and its ground need not hold the siren back.
    fn held_by_preemption(&self, i: usize) -> bool {
        let w = &self.traffic.vehicles[i];
        let pass = match (&w.jn.pass, &w.jn.next) {
            (Some(a), _) if w.travelled <= a.exit => Some(a),
            (_, Some(b)) => Some(b),
            (a, _) => a.as_ref(),
        };
        let Some(p) = pass else { return false };
        let Some(&(t, d)) = p.tiles.iter().find(|(t, _)| self.streetworks.lights.contains(t)) else {
            return false;
        };
        self.traffic.em.preempted.contains(&t) && self.light_sees_red(t, w, d)
    }

    /// B94c item 1: Small-town junctions without lights use priority-to-the-main-road.
    pub(crate) fn junction_priority(&self, junction_tile: (i32, i32), v: &Vehicle, at_dist: f32) -> (u8, bool) {
        let dir_in = v.dir_at((at_dist - 0.4).max(0.0));
        let dir_out = v.dir_at(at_dist + 0.6);
        let axis = if dir_in.0.abs() > 0.5 { 0 } else { 1 };
        let cross = (dir_in.0 * dir_out.1 - dir_in.1 * dir_out.0).abs();
        let is_straight = cross < 0.1;

        let class_0 = self.road_class(junction_tile.0 + 1, junction_tile.1)
            .max(self.road_class(junction_tile.0 - 1, junction_tile.1));
        let class_1 = self.road_class(junction_tile.0, junction_tile.1 + 1)
            .max(self.road_class(junction_tile.0, junction_tile.1 - 1));

        let rank_0 = match class_0 {
            crate::roads::RoadClass::Avenue => 4,
            crate::roads::RoadClass::Collector => 3,
            crate::roads::RoadClass::Local => 2,
            _ => 1,
        };
        let rank_1 = match class_1 {
            crate::roads::RoadClass::Avenue => 4,
            crate::roads::RoadClass::Collector => 3,
            crate::roads::RoadClass::Local => 2,
            _ => 1,
        };

        let prio_axis = if rank_0 > rank_1 {
            0
        } else if rank_1 > rank_0 {
            1
        } else {
            let run_0 = self.run_length_capped(junction_tile.0, junction_tile.1, 20);
            let run_1 = self.run_length_capped(junction_tile.0, junction_tile.1, 20);
            if run_0 >= run_1 { 0 } else { 1 }
        };

        let on_prio_axis = axis == prio_axis;
        let score = if on_prio_axis {
            if is_straight { 8 } else { 6 }
        } else {
            if is_straight { 4 } else { 2 }
        };
        (score, on_prio_axis)
    }

    /// Where the vehicle's body would stand just beyond the passage, with a
    /// little room in front of it.
    fn room_box(&self, v: &Vehicle, p: &Passage) -> Aabb {
        let (b, _) = v.footprint_at(p.exit + 0.1, 0.12);
        // B150: a siren down the middle of the road needs its own width only
        // (the traffic either side of it is in its lane or at the kerb).
        if v.siren_on() && !self.traffic.em.yield_off {
            return b;
        }
        grow(b, 0.10)
    }

    /// What `v` uses of the road ahead of it, as the others see it.
    fn rows_for(&self, v: &Vehicle) -> Vec<Row> {
        let mut r = Vec::new();
        if v.wreck || v.done_scene() {
            // A wreck is a turn, a start and an end all at once.
            let (p, _) = v.pose();
            let t = (p.0.floor() as i32, p.1.floor() as i32);
            for dx in -1..=1 {
                for dy in -1..=1 {
                    r.push(Row { t: (t.0 + dx, t.1 + dy), d: 0.0, kind: 4 });
                }
            }
        } else {
            rows_of(v, crate::avoid::route_len(v), &mut r);
            // The ground it was booking a moment ago stays a meeting place for
            // everybody else while it is booked (so a junction does not flicker
            // in and out of being one as the others come and go).
            for p in [v.jn.pass.as_ref(), v.jn.next.as_ref()].into_iter().flatten() {
                for &(t, d) in &p.tiles {
                    r.push(Row { t, d, kind: 4 });
                }
            }
        }
        r
    }

    /// For a vehicle about to be put on the road at its entry: is the road
    /// clear round the place it appears, and is the ground it will start on
    /// free of anything that is about to cross it?
    pub(crate) fn entry_clear(&self, v: &Vehicle) -> bool {
        let (p, _) = v.pose();
        if self.traffic.vehicles.iter().any(|o| {
            let (q, _) = o.pose();
            (q.0 - p.0).abs() < 1.6 && (q.1 - p.1).abs() < 1.6
        }) {
            return false;
        }
        let mut usage: HashMap<Tile, Use> = HashMap::default();
        for o in &self.traffic.vehicles {
            for q in self.rows_for(o) {
                usage.entry(q.t).or_insert([0; 5])[q.kind as usize] += 1;
            }
        }
        let mine = self.rows_for(v);
        for q in &mine {
            usage.entry(q.t).or_insert([0; 5])[q.kind as usize] += 1;
        }
        let (a, _) = self.passages_of(v, &mine, &usage, crate::avoid::route_len(v));
        let Some(a) = a else { return true };
        if a.enter > v.travelled + 1.2 {
            return true;
        }
        for o in &self.traffic.vehicles {
            let c = o.travelled;
            for q in [o.jn.pass.as_ref(), o.jn.next.as_ref()].into_iter().flatten() {
                if q.enter - c > 7.0 {
                    continue;
                }
                for &(cell, _, last) in &q.cells {
                    if last >= c - 0.01 && a.cells.iter().any(|d| d.0 == cell) {
                        return false;
                    }
                }
            }
        }
        true
    }

    /// The junctions' verdict for every vehicle: a speed cap that stops it
    /// short of ground it has not been given (None: it may go). `leader[i]`
    /// is the vehicle in front of `i` in its own lane, if any.
    pub(crate) fn junction_plan(&mut self, shut: &[(i32, i32)], leader: &[u16], follows: &[u16]) -> Vec<Option<JCap>> {
        self.refresh_drv_tiles();
        let n = self.traffic.vehicles.len();
        let mut out: Vec<Option<JCap>> = vec![None; n];
        if n == 0 {
            return out;
        }
        let clock = self.traffic.clock;
        // 1. What every vehicle uses of the road ahead of it.
        let mut rows: Vec<Vec<Row>> = Vec::with_capacity(n);
        let mut usage: HashMap<Tile, Use> = HashMap::default();
        for v in self.traffic.vehicles.iter() {
            let r = self.rows_for(v);
            for q in &r {
                usage.entry(q.t).or_insert([0; 5])[q.kind as usize] += 1;
            }
            rows.push(r);
        }
        // 2. Each vehicle's passages.
        let mut passes: Vec<(Option<Passage>, Option<Passage>)> = Vec::with_capacity(n);
        for (i, v) in self.traffic.vehicles.iter().enumerate() {
            if v.wreck || v.done_scene() || rows[i].is_empty() {
                passes.push((None, None));
                continue;
            }
            let rlen = crate::avoid::route_len(v);
            passes.push(self.passages_of(v, &rows[i], &usage, rlen));
        }
        let vs = &self.traffic.vehicles;
        // 3. The ground in hand: a passage is held from the moment the body is
        // in it, or too close to stop short of it, or the driver is in a lapse.
        let mut held: HashMap<(i32, i32), (u16, f32)> = HashMap::default();
        let mut rooms: Vec<(u16, Aabb)> = Vec::new();
        let mut committed = vec![false; n];
        // B193: every committed vehicle's remaining cells, with how far its
        // centre still has to go before its body first touches each one.
        // (and, B247 r3, the route stretch over which its body is on the cell)
        let mut claims: Vec<(u16, (i32, i32), f32, f32, f32)> = Vec::new();
        // B193: its body is already in a passage it holds.
        let mut in_box = vec![false; n];
        // The passage each vehicle still has to ask for, if any.
        let mut target: Vec<Option<&Passage>> = vec![None; n];
        for (i, v) in vs.iter().enumerate() {
            if v.wreck || v.done_scene() {
                // A wreck (or a responder at rest) holds the ground it is on.
                let mut buf = Vec::new();
                cells_of(&grow(v.footprint(), MARGIN), &mut buf);
                for c in buf {
                    held.entry(c).or_insert((i as u16, 0.0));
                }
                continue;
            }
            let c = v.travelled;
            let to_stop = v.vel * v.vel / tune("B193_TOSTOP", 2.2) + 0.04;
            let (a, b) = &passes[i];
            for (idx, p) in [a.as_ref(), b.as_ref()].into_iter().enumerate().filter_map(|(k, p)| p.map(|p| (k, p))) {
                // In it, and let in: a vehicle that finds itself in the ground
                // only because the meeting place has grown round it has not been
                // let in, and asks like anybody else.
                let let_in = if idx == 0 { v.jn.granted } else { v.jn.granted_for == p.tiles[0].0 };
                // B273: refused, and still short of the line it was refused at:
                // the meeting place has only grown back over the street it
                // waits in. It holds what it stands on and goes on asking.
                let waits = idx == 0 && v.ignore <= 0.0 && c >= p.enter && waits_outside(v, p);
                let physically_inside = !waits && c >= p.enter && c <= p.exit + v.kind.length() * 0.5 + 0.1;
                if waits {
                    for &(cell, first, last) in &p.cells {
                        if first <= c && c <= last {
                            held.entry(cell).or_insert((i as u16, -1.0));
                        }
                    }
                }
                let gate_shut = self.gate_closed(v, p, shut);
                let cant_stop = let_in && !gate_shut && v.vel > 0.3 && p.enter - c <= to_stop;
                let inside = (c >= p.enter && let_in) || physically_inside;
                let holds_ground = inside || cant_stop;
                // (B150: not a vehicle holding back for a siren: it is not
                // going in, so it keeps nothing booked.)
                let reserve = !gate_shut && v.jn.booked && (p.enter - c) <= 1.8 && (p.enter - c) >= -0.5 && v.em.give <= 0.0;
                if holds_ground || reserve || v.ignore > 0.0 {
                    if holds_ground {
                        committed[i] = true;
                        in_box[i] |= physically_inside;
                        if cfg!(test) {
                            jtrace(i, format!("commit idx{idx} t{:?} let_in {let_in} phys {physically_inside} cant_stop {cant_stop} gap {:.2} to_stop {:.2}", p.tiles[0].0, p.enter - c, to_stop));
                        }
                    }
                    for &(cell, first, last) in &p.cells {
                        if last >= c - 0.01 {
                            held.entry(cell).or_insert((i as u16, first - c - v.kind.length() * 0.5 - 0.15));
                            if holds_ground && v.ignore <= 0.0 && first - c < claim_reach() {
                                claims.push((i as u16, cell, first - c, first, last));
                            }
                        }
                    }
                    if !p.ends && holds_ground {
                        rooms.push((i as u16, self.room_box(v, p)));
                    }
                }
                if !holds_ground {
                    target[i] = Some(p);
                    break;
                }
            }
        }
        // 3b. B193: committed is not a licence to drive through somebody else
        // who is committed too. A long blob of meeting places (a staircase
        // street, two junction tiles one apart) keeps a vehicle "inside" from
        // end to end, so two of them could both hold the same corner and
        // never be booked against each other. For each such pair the one
        // nearer the shared ground goes; the other stops short of it.
        let since: Vec<f64> = vs
            .iter()
            .zip(&committed)
            .map(|(v, &c)| if !c { -1.0 } else if v.jn.since >= 0.0 { v.jn.since } else { clock })
            .collect();
        let in_box_only = tune("B193_INBOX", 1.0) > 0.5;
        // (one already in the box may still give way while nobody is queued
        // behind it: then standing there holds up nobody but itself)
        let mut has_follower = vec![false; n];
        for &l in follows.iter() {
            if (l as usize) < n {
                has_follower[l as usize] = true;
            }
        }
        // B252 stage C: on by default. A long blob of meeting places (a
        // staircase street running into a double-width knot of lanes) keeps two
        // crossing vehicles both "in the box" from end to end; with neither
        // allowed to give way they drove through each other. One already in
        // the box with nobody queued behind it now stops short of the shared
        // ground, which holds up nobody but itself. Measured over 16 runs
        // (seeds 3,7,11,21,5,9,22,13 x 08:00/17:30): overlap frames 131 -> 10,
        // deep pairs 12 -> 2, arrivals 409 -> 391, no new jam.
        let lone_ok = tune("B193_LONE", 1.0) > 0.5;
        let lone: Vec<bool> = (0..n).map(|i| in_box_only && in_box[i] && lone_ok && !has_follower[i]).collect();
        let may_yield: Vec<bool> = (0..n).map(|i| !(in_box_only && in_box[i]) || lone[i]).collect();
        let mut yields = commit_yields(vs, &claims, follows, &since, &may_yield, &lone);
        if b193_off() {
            yields.iter_mut().for_each(|y| *y = None);
        }
        // 4. The requests, in order.
        struct Req {
            i: usize,
            key: (u8, f64),
        }
        let mut reqs: Vec<Req> = Vec::new();
        let mut holding: Vec<usize> = Vec::new();
        for (i, v) in vs.iter().enumerate() {
            let Some(p) = target[i] else { continue };
            let vel = v.vel;
            let horizon = (1.2 + 0.9 * vel + vel * vel / 1.8).min(6.0);
            if p.enter - v.travelled > horizon {
                continue;
            }
            // B150: holding back for a siren: no request until it has gone.
            // B273: but it stops at its line like anybody not let in (its own
            // stop was past the line: over it, it counted as in the box, was
            // committed, and drove out into whoever had booked it).
            if v.em.give > 0.0 && v.em.mode != 0 {
                holding.push(i);
                continue;
            }
            // The time of the first request for this passage.
            let first = p.tiles[0].0;
            let stamp = if v.jn.stamp < 0.0 || (v.jn.stamp_for != first && !waits_outside(v, p)) { clock } else { v.jn.stamp };
            let boost = clock - stamp > 10.0;
            // B124: a police car on a call goes first (the booking still
            // keeps the cells clear).
            let on_call = v.started < 0.0 && v.kind == crate::traffic::VehicleKind::Emergency;
            let tier = if boost || on_call {
                0
            } else if !self.streetworks.lights.contains(&first) {
                // B94c item 1: Small-town junctions without lights use
                // priority-to-the-main-road with stop/give-way signs, not lights.
                let (score, _) = self.junction_priority(first, v, p.enter);
                if score >= 6 { 1 } else { 2 }
            } else {
                1
            };
            // B150: a siren asks first.
            if v.siren_on() && !self.traffic.em.yield_off {
                reqs.push(Req { i, key: (0, f64::MIN) });
                continue;
            }
            reqs.push(Req { i, key: (tier, stamp) });
        }
        reqs.sort_by(|a, b| {
            a.key
                .0
                .cmp(&b.key.0)
                .then(a.key.1.partial_cmp(&b.key.1).unwrap_or(std::cmp::Ordering::Equal))
                .then(a.i.cmp(&b.i))
        });
        let mut verdict: Vec<(usize, Deny, u16)> = Vec::with_capacity(reqs.len());
        let mut granted: Vec<bool> = vec![false; n];
        let mut granted_cells: HashMap<usize, Vec<(i32, i32)>> = HashMap::default();
        // Whoever drives in front of a vehicle is decided first: a vehicle is
        // never let in behind one that is being kept out.
        let mut is_req = vec![false; n];
        for r in &reqs {
            is_req[r.i] = true;
        }
        let mut decided = vec![false; n];
        for &i in &holding {
            (is_req[i], decided[i]) = (true, true);
            verdict.push((i, Deny::Siren, u16::MAX));
        }
        let mut left = reqs.len();
        let mut force = false;
        while left > 0 {
            let before = left;
            for r in &reqs {
                let i = r.i;
                if decided[i] {
                    continue;
                }
                let l = leader.get(i).copied().unwrap_or(u16::MAX) as usize;
                if !force && l < n && is_req[l] && !decided[l] {
                    continue;
                }
                decided[i] = true;
                left -= 1;
                let v = &vs[i];
                let p = target[i].unwrap();
                // The one in front is being kept out: so is this one.
                if l < n && is_req[l] && !granted[l] && !committed[l] {
                    verdict.push((i, Deny::Leader, l as u16));
                    continue;
                }
                // Light or barrier against it: no booking (B247 r5: asked
                // before the jam breaker too, which went through on red).
                if self.gate_closed(v, p, shut) {
                    verdict.push((i, Deny::Gate, u16::MAX));
                    continue;
                }
                // Jam breaker (jam.rs): If force_until is active, let the vehicle through to break the jam!
                let forced = clock < v.jn.force_until;
                if forced {
                    // The ring breaker's licence is the room check and the
                    // reservations ahead — never a body already in the box.
                    // B252 stage D: a body, not its booking's margin. The
                    // cells are a quarter tile grown by `MARGIN`, so the two
                    // lanes of one street share a row: a car stopped with its
                    // tail in the box going the other way "held" the ground a
                    // ring's head needed in its own lane, and two junctions two
                    // tiles apart locked for good (seed 7, 08:00, x 21-30 on row
                    // 8: each queue's tail stood in the other's box). The
                    // holders are asked for their real footprints against this
                    // vehicle's swept path.
                    let mut holders: Vec<usize> = Vec::new();
                    for (cell, _, _) in &p.cells {
                        if let Some(&(o, _)) = held.get(cell) {
                            let o = o as usize;
                            if o != i && committed[o] && !holders.contains(&o) {
                                holders.push(o);
                            }
                        }
                    }
                    let through_a_body = !holders.is_empty() && {
                        let bodies: Vec<Aabb> = holders.iter().map(|&o| grow(vs[o].footprint(), 0.02)).collect();
                        let touch = |a: &Aabb, b: &Aabb| a.x0 < b.x1 && b.x0 < a.x1 && a.y0 < b.y1 && b.y0 < a.y1;
                        let (mut k, mut acc) = (0usize, 0.0f32);
                        let mut c = p.enter.max(v.travelled);
                        let mut hit = false;
                        loop {
                            let (b, _, k2, acc2) = v.box_from(c, 0.0, true, k, acc);
                            k = k2;
                            acc = acc2;
                            if bodies.iter().any(|o| touch(&b, o)) {
                                hit = true;
                                break;
                            }
                            if c >= p.exit {
                                break;
                            }
                            c = (c + STEP).min(p.exit);
                        }
                        hit
                    };
                    if !through_a_body {
                        if cfg!(test) { jtrace(i, "grant-forced".to_string()); }
                        granted[i] = true;
                        let cells: Vec<(i32, i32)> = p.cells.iter().map(|c| c.0).collect();
                        for &(cell, first, _) in &p.cells {
                            held.insert(cell, (i as u16, first - v.travelled - v.kind.length() * 0.5 - 0.15));
                        }
                        granted_cells.insert(i, cells);
                        verdict.push((i, Deny::None, u16::MAX));
                        continue;
                    }
                }
                // B247 r4: a driver edging past a ring (`jam.rs`): let in
                // whatever the bookings say (never a light or a barrier);
                // its speed is the walking pace its real body has room for
                // (`creep_room`, below), and everybody else keeps off it.
                if clock < v.jn.creep_until {
                    if cfg!(test) { jtrace(i, "grant-creep".to_string()); }
                    granted[i] = true;
                    let cells: Vec<(i32, i32)> = p.cells.iter().map(|c| c.0).collect();
                    for &(cell, first, _) in &p.cells {
                        held.insert(cell, (i as u16, first - v.travelled - v.kind.length() * 0.5 - 0.15));
                    }
                    granted_cells.insert(i, cells);
                    verdict.push((i, Deny::None, u16::MAX));
                    continue;
                }
                // Ground held by somebody who is in, or already booked. Not
                // by whoever is driving right behind this vehicle (it is the
                // follower's business to keep back), nor, ahead of its own
                // leaders, ground they have yet to reach.
                let mut anc: [u16; 8] = [u16::MAX; 8];
                let mut a = i;
                for slot in anc.iter_mut() {
                    let la = leader.get(a).copied().unwrap_or(u16::MAX);
                    if la == u16::MAX || la as usize >= n {
                        break;
                    }
                    *slot = la;
                    a = la as usize;
                }
                let mut blocker: Option<u16> = None;
                // B94d: the passage that follows closely (a long blob of
                // meeting places is split into groups of eight tiles, or by a
                // short run of street between them) is part of the same box: a
                // body let into the first with the second held by somebody else
                // stood in the middle of the junction (a bus at the second's red
                // light held the avenue for three minutes). Both are asked for
                // at once.
                let chained: Option<&Passage> = match &passes[i] {
                    (Some(a), Some(b)) if std::ptr::eq(a, p) && b.enter - a.exit < v.kind.length() + 0.5 => Some(b),
                    _ => None,
                };
                for &(cell, v_first, v_last) in p.cells.iter().chain(chained.iter().flat_map(|q| q.cells.iter())) {
                    if let Some(&(o, ahead)) = held.get(&cell) {
                        if o as usize == i {
                            continue;
                        }
                        // B150: a siren is not kept out by a vehicle that has
                        // pulled over to the kerb for it (it passes down the
                        // middle; the footprints keep them apart).
                        // (B247: at the kerb and stopped, whether or not
                        // it is still counting its patience down)
                        if v.siren_on()
                            && vs[o as usize].em.kerb > 0.6
                            && vs[o as usize].vel < 0.05
                            && self.lane_count(vs[o as usize].tile()) <= 2
                        {
                            continue;
                        }
                        // B247: nor anybody by a wreck or a unit standing at
                        // its scene in the street (not in a box): it is going
                        // nowhere, the queue goes round it on the far side
                        // (`pass_lateral`), and the routes ending there made
                        // the whole stretch one meeting place whose cells it
                        // held until the scene timed out, the tow truck
                        // waiting in the queue outside.
                        // (Only on a passage of plain street: past a wreck in
                        // a real junction the car would stop in the box and
                        // lock it; the town's trips halved.)
                        {
                            let w = &vs[o as usize];
                            if (w.wreck || w.done_scene())
                                && w.vel < 0.05
                                && self.lane_count(w.tile()) <= 2
                                && p.tiles.iter().all(|t| self.lane_count(t.0) <= 2)
                            {
                                continue;
                            }
                        }
                        // Nor by a mere booking: only a body that is in the box
                        // (the siren has come past the queue that booked it;
                        // the bookers follow it in).
                        if v.siren_on() && !self.traffic.em.yield_off && !committed[o as usize] && vs[o as usize].vel < 0.05 {
                            continue;
                        }
                        // Nor by the ground a body in the box has yet to reach
                        // (it is queued behind the traffic pulled over beyond;
                        // the following plan keeps the two bodies apart).
                        if v.siren_on() && !self.traffic.em.yield_off && ahead > 0.35 && vs[o as usize].vel < 0.05 && vs[o as usize].held > 2.0 {
                            continue;
                        }
                        // B315: nor by a body standing outside the box whose way
                        // in is barred by the very light the siren has pre-empted:
                        // it cannot move while the siren passes, and the siren's
                        // cap keeps its own body off it. (A truck committed to a
                        // turn, stopped at the line of a pre-empted light, held
                        // the two tiles a siren needed for good: seed 7, 08:00
                        // and 17:24, two call-outs each.)
                        if v.siren_on()
                            && !self.traffic.em.yield_off
                            && vs[o as usize].vel < 0.05
                            && self.lane_count(vs[o as usize].tile()) <= 2
                            && self.held_by_preemption(o as usize)
                        {
                            if cfg!(test) { jtrace(i, format!("skip-preempt {o}")); }
                            continue;
                        }
                        // (anywhere in the line behind it, not only the next one;
                        // and round a corner too, unless each is waiting for the
                        // other, when the bookings decide)
                        let mut f = o as usize;
                        let mut behind = false;
                        for _ in 0..10 {
                            let l = follows.get(f).copied().unwrap_or(u16::MAX);
                            if l == u16::MAX || l as usize >= n {
                                break;
                            }
                            if l as usize == i {
                                behind = follows.get(i).copied() != Some(o);
                                break;
                            }
                            f = l as usize;
                        }
                        if behind {
                            if cfg!(test) { jtrace(i, format!("skip-behind {o}")); }
                            continue;
                        }
                        // B273 r6: nor, on plain street, by one whose whole
                        // body is behind it going the same way (`wholly_behind`).
                        if self.lane_count(v.tile()) <= 2
                            && self.lane_count(vs[o as usize].tile()) <= 2
                            && wholly_behind(v, &vs[o as usize])
                        {
                            if cfg!(test) { jtrace(i, format!("skip-behind-body {o}")); }
                            continue;
                        }
                        // B94c item 2: Look-ahead booking. If the cell is held
                        // by our leader ahead of us in the same stream moving forward,
                        // we book ahead and follow nose-to-tail.
                        let is_stream_leader = {
                            let vo = &vs[o as usize];
                            let do_in = vo.dir_at((vo.travelled - 0.4).max(0.0));
                            let di_in = v.dir_at((v.travelled - 0.4).max(0.0));
                            let same_stream = do_in.0 * di_in.0 + do_in.1 * di_in.1 > 0.5;
                            let forward = in_front_in_lane(v, di_in, vo);
                            // B193: one that turns right round (a dead end) within
                            // this passage comes back through ground its follower crosses.
                            let turns_back = || {
                                tune("B193_UTURN", 1.0) > 0.5 && {
                                    let dn = vo.dir_at(vo.travelled);
                                    (1..=8).any(|k| {
                                        let d = vo.dir_at(vo.travelled + 0.5 * k as f32);
                                        d.0 * dn.0 + d.1 * dn.1 < -0.5
                                    })
                                }
                            };
                            same_stream && (anc.contains(&o) || forward) && !vo.stopped && vo.held < 3.0 && (vo.vel > 0.08 || vo.jn.granted || vo.jn.booked) && !turns_back()
                        };
                        if is_stream_leader {
                            if cfg!(test) { jtrace(i, format!("skip-stream {o}")); }
                            continue;
                        }
                        // (ground well ahead of its leader's body is not in the way)
                        if ahead > 0.0 && anc.contains(&o) {
                            if cfg!(test) { jtrace(i, format!("skip-anc {o}")); }
                            continue;
                        }
                        // B247 r3: two vehicles driving opposite ways, each
                        // straight in its own lane with a body gap between
                        // them, are passing, not crossing. The `MARGIN` slack
                        // pushed a van's or a lorry's swept body over the
                        // centre line into the oncoming lane's cells, so an
                        // oncoming vehicle in the box held a T shut against a
                        // queue that its own turning traffic was waiting on
                        // (a ring on the desktop save for 30+ minutes).
                        // Crossings, turns and same-way traffic keep the
                        // full check.
                        {
                            let vo = &vs[o as usize];
                            let oc = [passes[o as usize].0.as_ref(), passes[o as usize].1.as_ref()]
                                .into_iter()
                                .flatten()
                                .flat_map(|q| q.cells.iter())
                                .find(|q| q.0 == cell);
                            if let Some(&(_, o_first, o_last)) = oc {
                                if tune("B247_PASS", 1.0) > 0.5 && passes_head_on(v, v_first, v_last, vo, o_first, o_last) {
                                    if cfg!(test) { jtrace(i, format!("skip-passing {o}")); }
                                    continue;
                                }
                            }
                        }
                        if cfg!(test) { jtrace(i, format!("deny-cell {o} cell {cell:?} mine {v_first:.2}..{v_last:.2} ahead {ahead:.2}")); }
                        blocker = Some(o);
                        break;
                    }
                }
                if let Some(o) = blocker {
                    verdict.push((i, Deny::Cells, o));
                    continue;
                }
                // Room beyond for the whole body (waived for a driver in a ring
                // that nothing else can break, see `jam.rs`).
                if !p.ends && clock >= v.jn.force_until {
                    let room = self.room_box(v, p);
                    // Somebody on the carriageway at the exit (or in the box): a
                    // body that went in would stand in the junction until they
                    // were across, with the other axis driving into its tail.
                    if !self.traffic.crossings.is_empty() {
                        let (rx0, ry0) = (room.x0.floor() as i32, room.y0.floor() as i32);
                        let (rx1, ry1) = (room.x1.floor() as i32, room.y1.floor() as i32);
                        let blocked = self.traffic.crossings.iter().any(|c| {
                            p.tiles.iter().any(|t| t.0 == *c) || (c.0 >= rx0 && c.0 <= rx1 && c.1 >= ry0 && c.1 <= ry1)
                        });
                        if blocked {
                            verdict.push((i, Deny::Room, u16::MAX));
                            continue;
                        }
                    }
                    let di = v.dir_at((v.travelled - 0.4).max(0.0));
                    // (B150: a siren's room is not taken by the traffic pulled
                    // in to the kerb for it.)
                    let siren = v.siren_on() && !self.traffic.em.yield_off;
                    // B307: nor by the traffic coming the other way, clear of
                    // its own lane there: a siren down the middle was refused
                    // the exit by an oncoming queue that stood at the gate the
                    // siren held (seed 7: every call-out timed out). It takes
                    // its own lane as it comes up to them (`siren_lateral`).
                    let own_lane = if siren {
                        let mut probe = v.clone();
                        probe.em.centre = 0.0;
                        Some(probe.footprint_at(p.exit + 0.1, 0.12).0)
                    } else {
                        None
                    };
                    let dx = v.dir_at(p.exit + 0.1);
                    let oncoming_clear = |o: &Vehicle| {
                        own_lane.as_ref().is_some_and(|b| {
                            let d = o.dir_at((o.travelled - 0.4).max(0.0));
                            d.0 * dx.0 + d.1 * dx.1 < -0.5 && !o.footprint().overlaps(b)
                        })
                    };
                    let by_vehicle = vs
                        .iter()
                        .enumerate()
                        .find(|(j, o)| *j != i && !(siren && o.em.kerb > 0.6 && o.vel < 0.05) && !oncoming_clear(o) && o.footprint().overlaps(&room));
                    if let Some((j, _)) = by_vehicle {
                        let vj = &vs[j];
                        let dj = vj.dir_at((vj.travelled - 0.4).max(0.0));
                        let same_stream = dj.0 * di.0 + dj.1 * di.1 > 0.5;
                        let forward = (vj.pose().0 .0 - v.pose().0 .0) * di.0 + (vj.pose().0 .1 - v.pose().0 .1) * di.1 > 0.0;
                        if same_stream && forward && vj.vel > ROOM_LEADER_VEL {
                            // Leader is driving away down the road: ok!
                        } else {
                            verdict.push((i, Deny::Room, j as u16));
                            continue;
                        }
                    }
                    if let Some(&(rj, ref b)) = rooms.iter().find(|(rj, b)| {
                        if *rj == (i as u16) || anc.contains(rj) {
                            return false;
                        }
                        let vr = &vs[*rj as usize];
                        if siren && vr.em.kerb > 0.6 && vr.vel < 0.05 {
                            return false;
                        }
                        let dr = vr.dir_at((vr.travelled - 0.4).max(0.0));
                        let same_stream = dr.0 * di.0 + dr.1 * di.1 > 0.5;
                        let forward = (vr.pose().0 .0 - v.pose().0 .0) * di.0 + (vr.pose().0 .1 - v.pose().0 .1) * di.1 > 0.0;
                        if same_stream && !forward {
                            // vr is behind me in the same stream: a follower cannot block its leader!
                            return false;
                        }
                        if same_stream && forward && vr.vel > ROOM_LEADER_VEL {
                            // vr is ahead in the same stream driving away: ok!
                            return false;
                        }
                        b.overlaps(&room)
                    }) {
                        verdict.push((i, Deny::Room, rj));
                        continue;
                    }
                    rooms.push((i as u16, room));
                }
                granted[i] = true;
                if cfg!(test) { jtrace(i, format!("grant t{:?} gap {:.2}", p.tiles[0].0, p.enter - v.travelled)); }
                let cells: Vec<(i32, i32)> = p.cells.iter().map(|c| c.0).collect();
                for &(cell, first, _) in &p.cells {
                    held.insert(cell, (i as u16, first - v.travelled - v.kind.length() * 0.5 - 0.15));
                }
                granted_cells.insert(i, cells);
                verdict.push((i, Deny::None, u16::MAX));
            }
            if left == before {
                // A ring of leaders (cannot happen on a road, but never hang).
                force = true;
            }
        }
        // A vehicle that was let in while the one in front of it, which is
        // waiting for the same ground, was not, would only sit on the ground
        // it holds: take its booking back.
        let mut asked = vec![false; n];
        for v in &verdict {
            asked[v.0] = true;
        }
        for _ in 0..6 {
            let mut changed = false;
            for k in 0..verdict.len() {
                let i = verdict[k].0;
                if !granted[i] {
                    continue;
                }
                let l = leader.get(i).copied().unwrap_or(u16::MAX);
                if l == u16::MAX || l as usize >= n {
                    continue;
                }
                let lj = l as usize;
                if asked[lj] && !granted[lj] && !committed[lj] {
                    granted[i] = false;
                    if let Some(cs) = granted_cells.remove(&i) {
                        for c in cs {
                            if held.get(&c).map(|h| h.0) == Some(i as u16) {
                                held.remove(&c);
                            }
                        }
                    }
                    verdict[k] = (i, Deny::Leader, l);
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        // 5. Apply: caps for the refused, stamps and flags.
        let mut applied: Vec<(usize, bool, Deny, u16, f32, Tile)> = Vec::new();
        for (i, d, b) in verdict {
            let p = target[i].unwrap();
            // (one waiting outside keeps its line and its place in the queue)
            let (enter, first) = if waits_outside(&vs[i], p) { (vs[i].jn.refused_at, vs[i].jn.stamp_for) } else { (p.enter, p.tiles[0].0) };
            // (the grant is for the whole passage as it now is)
            let first = if d == Deny::None { p.tiles[0].0 } else { first };
            applied.push((i, d == Deny::None, d, b, enter, first));
        }
        let mut asked_now = vec![false; n];
        for (i, g, d, b, enter, first) in applied {
            asked_now[i] = true;
            let (vel, ignore, trav) = {
                let v = &self.traffic.vehicles[i];
                (v.vel, v.ignore, v.travelled)
            };
            let v = &mut self.traffic.vehicles[i];
            if v.jn.stamp < 0.0 || v.jn.stamp_for != first {
                v.jn.stamp = clock;
                v.jn.stamp_for = first;
            }
            v.jn.granted = g;
            v.jn.booked = g;
            if g {
                v.jn.granted_for = first;
            }
            v.jn.deny = d;
            v.jn.blocker = b;
            v.jn.refused_at = if g { f32::MAX } else { enter };
            if !g && ignore <= 0.0 {
                let gap = (enter - trav - 0.20).max(0.0);
                out[i] = Some(JCap { cap: crate::avoid::cap_for(gap, vel, 0.0), by: b });
            }
        }
        // Those that did not ask this step are not waiting for anything.
        for (i, (v, (a, b))) in self.traffic.vehicles.iter_mut().zip(passes).enumerate() {
            if !asked_now[i] {
                if !committed[i] {
                    v.jn.booked = false;
                }
                v.jn.granted = committed[i];
                v.jn.deny = Deny::None;
                v.jn.blocker = u16::MAX;
                v.jn.stamp = -1.0;
                v.jn.refused_at = f32::MAX;
            }
            v.jn.pass = a;
            v.jn.next = b;
        }
        for (i, y) in yields.into_iter().enumerate() {
            self.traffic.vehicles[i].jn.yielding = y.is_some();
            self.traffic.vehicles[i].jn.since = since[i];
            let Some((gap, by)) = y else { continue };
            let v = &self.traffic.vehicles[i];
            let cap = crate::avoid::cap_for((gap - 0.20).max(0.0), v.vel, 0.0);
            if cfg!(test) {
                jtrace(i, format!("yield-to {by} gap {gap:.2} cap {cap:.2}"));
            }
            if out[i].map_or(true, |o| cap < o.cap) {
                out[i] = Some(JCap { cap, by });
            }
        }
        // B247 r4: a creeping driver goes at walking pace, and only as far as
        // its real body (no margin, the true turn) stays off every other
        // body: the yields and the bookings are what it is edging past.
        for i in 0..n {
            let v = &self.traffic.vehicles[i];
            if clock >= v.jn.creep_until {
                continue;
            }
            let room = self.creep_room(i, 1.5);
            let cap = crate::avoid::cap_for((room - CREEP_GAP).max(0.0), v.vel, 0.0).min(CREEP);
            if cfg!(test) { jtrace(i, format!("creep room {room:.2} cap {cap:.2}")); }
            out[i] = Some(JCap { cap, by: u16::MAX });
        }
        #[cfg(test)]
        if JTRACE_ON.with(|o| o.get()) {
            JTRACE.with(|t| {
                let vs = &self.traffic.vehicles;
                for e in t.borrow_mut().iter_mut() {
                    if e.0 < vs.len() && !e.1.starts_with('@') {
                        e.1 = format!("@{:x} {}", trace_key(&vs[e.0]), e.1);
                    }
                }
            });
        }
        out
    }
}

/// B273: `o` is in front of `v` in its own lane. (Not on a parallel street that
/// happens to head the same way: a bus was let in over the booking of a car
/// two streets off that was about to turn into its lane.)
pub(crate) fn in_front_in_lane(v: &Vehicle, dir: (f32, f32), o: &Vehicle) -> bool {
    let (p, q) = (v.pose().0, o.pose().0);
    let (dx, dy) = (q.0 - p.0, q.1 - p.1);
    dx * dir.0 + dy * dir.1 > 0.0 && (dx * dir.1 - dy * dir.0).abs() < 0.35
}

/// B273 r6: `o`'s whole body is behind `v`'s, on the same carriageway, going
/// the same way: `o` cannot reach any ground ahead of `v` first, so what it
/// holds there is no reason to keep `v` out. The follow chain says the same
/// for an ordinary queue, but it breaks where a link is not "behind its
/// leader": a car that pulled out of a queue to pass a unit parked at its
/// scene, or a queue that pulled over for a siren. On the merged sim
/// (lane/merge-test) the queue behind such a passer held the ground under and
/// just ahead of it; it stood 10 s in the oncoming lane until a car came up
/// nose to nose, and the crash's tow truck queued behind them until the
/// scene timed out (`incidents_cycle_every_state_to_closed`, #5).
pub(crate) fn wholly_behind(v: &Vehicle, o: &Vehicle) -> bool {
    let ((pv, dv), (po, d_o)) = (v.pose(), o.pose());
    let (dx, dy) = (po.0 - pv.0, po.1 - pv.1);
    let back = dx * dv.0 + dy * dv.1;
    let side = (dx * dv.1 - dy * dv.0).abs();
    dv.0 * d_o.0 + dv.1 * d_o.1 > 0.7 && back < -(v.kind.length() + o.kind.length()) * 0.5 && side < 1.0
}

/// B273: `v` was refused this ground at its last step and has not passed the
/// line it was refused at, though the passage now begins behind that line.
fn waits_outside(v: &Vehicle, p: &Passage) -> bool {
    !v.jn.granted
        && v.jn.deny != Deny::None
        && v.jn.refused_at < f32::MAX
        && p.enter < v.jn.refused_at
        && v.travelled < v.jn.refused_at
        && p.tiles.iter().any(|t| t.0 == v.jn.stamp_for)
}

/// B247 r4: walking pace, tiles a second, for a driver edging past a ring.
pub(crate) const CREEP: f32 = 0.25;
/// B247 r4: the gap a creeping body keeps to every other body.
const CREEP_GAP: f32 = 0.06;

impl Sim {
    /// B247 r4: how far (route distance, up to `reach`) vehicle `i` can drive
    /// before its real body (no `MARGIN`, the true corners round a turn)
    /// touches another body: where each one is now, and, for one moving, where
    /// it will be over the next 1.5 s. Somebody it already touches behind it
    /// (its follower) does not count.
    pub(crate) fn creep_room(&self, i: usize, reach: f32) -> f32 {
        let vs = &self.traffic.vehicles;
        let v = &vs[i];
        let here = v.body_from(v.travelled, 0.0, true, 0, 0.0).0;
        let hc = here.aabb().centre();
        let head = v.pose().1;
        let mut bodies: Vec<Aabb> = Vec::new();
        let near = here.aabb();
        for (j, o) in vs.iter().enumerate() {
            if j == i {
                continue;
            }
            let ob = o.body_from(o.travelled, 0.0, true, 0, 0.0).0.aabb();
            if (ob.centre().0 - near.centre().0).abs() > reach + 3.0 || (ob.centre().1 - near.centre().1).abs() > reach + 3.0 {
                continue;
            }
            let behind = (ob.centre().0 - hc.0) * head.0 + (ob.centre().1 - hc.1) * head.1 < 0.0;
            if behind && here.touches(&ob, 0.0) {
                continue;
            }
            bodies.push(ob);
            if o.vel > 0.05 {
                let (mut k, mut acc) = (0usize, 0.0f32);
                let mut d = 0.1f32;
                let span = o.vel * 1.5 + 0.1;
                while d <= span {
                    let (b, _, k2, acc2) = o.body_from(o.travelled + d, 0.0, true, k, acc);
                    k = k2;
                    acc = acc2;
                    bodies.push(b.aabb());
                    d += 0.15;
                }
            }
        }
        let (mut k, mut acc) = (0usize, 0.0f32);
        let mut s = STEP;
        while s <= reach {
            let (b, _, k2, acc2) = v.body_from(v.travelled + s, 0.0, true, k, acc);
            k = k2;
            acc = acc2;
            // (a body gap of zero or more: two lorries passing in their own
            // lanes are 0.03 apart)
            if bodies.iter().any(|q| b.touches(q, 0.0)) {
                return (s - STEP).max(0.0);
            }
            s += STEP;
        }
        reach
    }
}

/// B193: between two committed vehicles that claim some of the same cells, the
/// one whose body is nearer the shared ground keeps it; the other gets the
/// distance (its centre, route) to stop short of the first shared cell. Two
/// that drive one behind the other (the same way, or one waiting on the
/// other) are the followers' business, not this.
/// B247 r3: the centre of `v` runs straight over route distances `[a, b]`:
/// one heading, no corner swing, one lateral line. Gives the heading, the
/// lateral coordinate, and how far right of the street's centre line it keeps
/// (the least over the run; negative: over the line).
fn straight_over(v: &Vehicle, a: f32, b: f32) -> Option<((f32, f32), f32, f32)> {
    let b = b.max(a);
    let (mut k, mut acc) = (0usize, 0.0f32);
    let mut out: Option<((f32, f32), f32, f32)> = None;
    let mut d = a;
    loop {
        let (p, dir, turning, k2, acc2) = v.pose_ex_from(d, k, acc);
        k = k2;
        acc = acc2;
        if turning {
            return None;
        }
        let along_x = dir.0.abs() > 0.5;
        let lat = if along_x { p.1 } else { p.0 };
        // The right-hand normal the pose offsets the lane along.
        let n = if along_x { dir.0 } else { -dir.1 };
        let right = (lat - (lat.floor() + 0.5)) * n;
        match out {
            None => out = Some((dir, lat, right)),
            Some((d0, l0, r0)) => {
                if d0 != dir || (l0 - lat).abs() > 0.02 {
                    return None;
                }
                out = Some((d0, l0, r0.min(right)));
            }
        }
        if d >= b {
            break;
        }
        d = (d + STEP).min(b);
    }
    out
}

/// B247 r3: `v` (touching a cell over `[v_first, v_last]` of its route) and `o`
/// (over `[o_first, o_last]` of its own) pass head-on, not cross: one of them
/// drives straight in its own lane over its stretch, and the other, coming
/// the opposite way, keeps its whole real body (swept round a corner, with no
/// `MARGIN`) on its own side of that street's centre line with a gap of zero
/// or more. A turn across the oncoming lane never passes this; a turn to the
/// near side, away from the oncoming lane, does.
fn passes_head_on(v: &Vehicle, v_first: f32, v_last: f32, o: &Vehicle, o_first: f32, o_last: f32) -> bool {
    side_pass(o, o_first, o_last, v, v_first, v_last) || side_pass(v, v_first, v_last, o, o_first, o_last)
}

/// `s` straight in its own lane over `[s_first, s_last]`; `t`, heading the
/// opposite way now, keeps its body over `[t_first, t_last]` on its own side
/// of `s`'s centre line and clear of `s`'s body.
fn side_pass(s: &Vehicle, s_first: f32, s_last: f32, t: &Vehicle, t_first: f32, t_last: f32) -> bool {
    let sa = s_first.max(s.travelled);
    let Some((ds, lat_s, right_s)) = straight_over(s, sa, s_last) else { return false };
    if right_s < -0.01 {
        return false;
    }
    let dt = t.dir_at(t.travelled);
    if ds.0 * dt.0 + ds.1 * dt.1 > -0.9 {
        return false;
    }
    let along_x = ds.0.abs() > 0.5;
    // Lateral coordinate across `s`'s street, positive to `s`'s right.
    let n = if along_x { ds.0 } else { -ds.1 };
    let centre = lat_s.floor() + 0.5;
    let near_edge = right_s - 0.5 * s.kind.width();
    let limit = near_edge.min(0.02);
    let ta = t_first.max(t.travelled);
    let tb = t_last.max(ta);
    let (mut k, mut acc) = (0usize, 0.0f32);
    let mut c = ta;
    loop {
        let (body, _, k2, acc2) = t.body_from(c, 0.0, true, k, acc);
        k = k2;
        acc = acc2;
        let (lo, hi) = body.extent(if along_x { (0.0, 1.0) } else { (1.0, 0.0) });
        let u = ((lo - centre) * n).max((hi - centre) * n);
        if u > limit {
            return false;
        }
        // (and on the same street: not a body somewhere off to the side)
        if ((lo - centre) * n).min((hi - centre) * n) < -1.0 {
            return false;
        }
        if c >= tb {
            break;
        }
        c = (c + STEP).min(tb);
    }
    true
}

pub(crate) fn commit_yields(vs: &[Vehicle], claims: &[(u16, (i32, i32), f32, f32, f32)], follows: &[u16], since: &[f64], may_yield: &[bool], lone: &[bool]) -> Vec<Option<(f32, u16)>> {
    // B252 stage C: one already in the box (with nobody behind it) gives way
    // only while it is still this far short of the shared ground (route
    // tiles): stopping any closer leaves it standing in the crossing, and
    // a few of those tip a town into a ring.
    let lone_gap = tune("B193_LONE_GAP", 1.2);
    let n = vs.len();
    let mut out: Vec<Option<(f32, u16)>> = vec![None; n];
    if claims.is_empty() {
        return out;
    }
    let mut by_cell: HashMap<(i32, i32), Vec<(u16, f32, f32, f32)>> = HashMap::default();
    for &(i, cell, d, first, last) in claims {
        by_cell.entry(cell).or_default().push((i, d, first, last));
    }
    // For each pair, the nearest each comes to their shared ground.
    let mut pairs: HashMap<(u16, u16), (f32, f32)> = HashMap::default();
    for list in by_cell.values() {
        if list.len() < 2 {
            continue;
        }
        for (k, &(a, da, fa, la)) in list.iter().enumerate() {
            for &(b, db, fb, lb) in &list[k + 1..] {
                if a == b {
                    continue;
                }
                // B247 r3: two passing head-on in their own lanes do not
                // share this cell (the `MARGIN` slack only made them seem to;
                // a bike gave way to an oncoming lorry and closed a ring).
                if tune("B247_PASS", 1.0) > 0.5 && passes_head_on(&vs[a as usize], fa, la, &vs[b as usize], fb, lb) {
                    continue;
                }
                let (key, (x, y)) = if a < b { ((a, b), (da, db)) } else { ((b, a), (db, da)) };
                let e = pairs.entry(key).or_insert((f32::MAX, f32::MAX));
                e.0 = e.0.min(x);
                e.1 = e.1.min(y);
            }
        }
    }
    let chain = |from: usize, to: usize| -> bool {
        let mut f = from;
        for _ in 0..10 {
            let l = follows.get(f).copied().unwrap_or(u16::MAX) as usize;
            if l >= n {
                return false;
            }
            if l == to {
                return true;
            }
            f = l;
        }
        false
    };
    for (&(a, b), &(da, db)) in &pairs {
        let (ai, bi) = (a as usize, b as usize);
        if cfg!(test) {
            jtrace(ai, format!("pair {b} da {da:.2} db {db:.2} chain {}{}", chain(ai, bi) as u8, chain(bi, ai) as u8));
        }
        let (ya, yb) = (vs[ai].jn.yielding, vs[bi].jn.yielding);
        if !ya && !yb && (chain(ai, bi) || chain(bi, ai)) {
            continue;
        }
        let (va, vb) = (&vs[ai], &vs[bi]);
        let dir_a = va.dir_at((va.travelled - 0.4).max(0.0));
        let dir_b = vb.dir_at((vb.travelled - 0.4).max(0.0));
        // (one behind the other in the same lane; two side by side on parallel
        // streets that are about to meet are not following each other)
        let (pa, pb) = (va.pose().0, vb.pose().0);
        let side = ((pb.0 - pa.0) * dir_a.1 - (pb.1 - pa.1) * dir_a.0).abs();
        if dir_a.0 * dir_b.0 + dir_a.1 * dir_b.1 > 0.5 && side < 0.35 {
            continue;
        }
        // Only one that can still stop short of the shared ground gives way
        // (one already on it, or too close, would only stand in the way).
        // (one nearly at rest can stop where it is, short of it by any margin)
        let slow = tune("B193_SLOW", 0.3);
        // (and only one still short of the box: one already in it is let
        // through, or a standoff inside it grows into a jam round it)
        let can_a = (may_yield[ai] || ya) && (!lone[ai] || ya || da >= lone_gap) && da > if ya || va.vel < slow { 0.0 } else { 0.20 + va.vel * va.vel / (2.0 * 0.9) };
        let can_b = (may_yield[bi] || yb) && (!lone[bi] || yb || db >= lone_gap) && db > if yb || vb.vel < slow { 0.0 } else { 0.20 + vb.vel * vb.vel / (2.0 * 0.9) };
        // B247: a siren is never the one that gives way here (B150: the
        // traffic holds for it; this rule came with B193, after it, and held a
        // siren at a junction mouth behind a car parked at the kerb).
        let (can_a, can_b) = match (va.siren_on(), vb.siren_on()) {
            (true, false) => (false, can_b),
            (false, true) => (can_a, false),
            _ => (can_a, can_b),
        };
        let a_goes = match (can_a, can_b) {
            (false, false) => continue,
            (true, false) => false,
            (false, true) => true,
            (true, true) => {
                let (sa, sb) = (since[ai], since[bi]);
                if sa != sb {
                    sa < sb
                } else {
                    da < db || (da == db && a < b)
                }
            }
        };
        let (loser, gap, winner) = if a_goes { (bi, db, a) } else { (ai, da, b) };
        if out[loser].map_or(true, |(g, _)| gap < g) {
            out[loser] = Some((gap, winner));
        }
    }
    // B247 r3: no giving way to one that is itself waiting, through its
    // own leaders or the ground it was refused, for the one giving way: that
    // ring is not all yields, so the pass below never saw it. (On the desktop
    // save an EV in the box gave way to an oncoming taxi queued behind a taxi
    // that waited for the EV; 20 vehicles stood for an hour.)
    if tune("B247_WAITRING", 1.0) > 0.5 {
        // (B273: every one it waits for, not the first: a taxi out on the far
        // side waited both for the car it faced and for the queue beside it,
        // whose head gave way to somebody behind that car.)
        let next = |k: usize, out: &[Option<(f32, u16)>]| -> [usize; 3] {
            let v = &vs[k];
            let ok = |x: u16| if (x as usize) < n { x as usize } else { usize::MAX };
            [
                out[k].map_or(usize::MAX, |(_, w)| ok(w)),
                ok(follows.get(k).copied().unwrap_or(u16::MAX)),
                if matches!(v.jn.deny, Deny::Cells | Deny::Leader) { ok(v.jn.blocker) } else { usize::MAX },
            ]
        };
        let mut seen: Vec<usize> = Vec::new();
        for loser in 0..n {
            let Some((_, w)) = out[loser] else { continue };
            seen.clear();
            seen.push(w as usize);
            let mut at = 0;
            while at < seen.len() && seen.len() < 48 {
                for x in next(seen[at], &out) {
                    if x != usize::MAX && !seen.contains(&x) {
                        seen.push(x);
                    }
                }
                at += 1;
            }
            if seen.contains(&loser) {
                if cfg!(test) {
                    jtrace(loser, format!("unyield-waitring {w}"));
                }
                out[loser] = None;
            }
        }
    }
    // Each gives way to at most one other: a ring of them (each waiting for
    // the next) would stand for ever. In a ring, the one nearest its shared
    // ground goes.
    let mut state = vec![0u8; n]; // 0 unseen, 1 on the current walk, 2 done
    for start in 0..n {
        if state[start] != 0 {
            continue;
        }
        let mut walk: Vec<usize> = Vec::new();
        let mut k = start;
        loop {
            if state[k] == 1 {
                // A ring: from k round to k.
                let pos = walk.iter().position(|&w| w == k).unwrap();
                let ring = &walk[pos..];
                let free = *ring
                    .iter()
                    .min_by(|&&x, &&y| out[x].unwrap().0.partial_cmp(&out[y].unwrap().0).unwrap_or(std::cmp::Ordering::Equal))
                    .unwrap();
                out[free] = None;
                break;
            }
            if state[k] == 2 {
                break;
            }
            state[k] = 1;
            walk.push(k);
            match out[k] {
                Some((_, w)) if (w as usize) < n => k = w as usize,
                _ => break,
            }
        }
        for w in walk {
            state[w] = 2;
        }
    }
    out
}


#[cfg(test)]
mod arc_tests {
    use super::*;
    use crate::traffic::{style, VehicleKind};

    fn truck(route: Vec<(i32, i32)>) -> Vehicle {
        of(VehicleKind::Truck, route)
    }

    fn of(kind: VehicleKind, route: Vec<(i32, i32)>) -> Vehicle {
        Vehicle {
            kind,
            from: route[0],
            to: *route.last().unwrap(),
            route,
            travelled: 0.0,
            pace: 1.0,
            blink: 0.0,
            started: 1.0,
            slot: None,
            variant: 0,
            style: style::SALOON,
            braking: false,
            held: 0.0,
            stopped: false,
            signal: 0,
            hw: (0.0, 0.0),
            vel: 0.0,
            wreck: false,
            ignore: 0.0,
            scene: false,
            rerouted: false,
            jn: Default::default(),
            person: None,
            em: Default::default(),
        }
    }

    /// B247 r4 (i): a lorry turning right swings its real body round the
    /// corner: at the node it points half way round, and the ground it
    /// sweeps is that body's corners plus the bar it is drawn as, never the
    /// square of its longer half. It reaches no further over either centre
    /// line than the square did, and covers
    /// fewer cells, while every cell of the drawn body is still swept (with
    /// the passage's `MARGIN`, as `sample_passage` books it).
    #[test]
    fn a_lorry_turning_right_sweeps_its_real_body_not_a_square() {
        // North up the street at x = 10, right at (10, 15) onto the street
        // east along y = 15. The node is 5 tiles along.
        let v = truck(vec![(10, 20), (10, 15), (16, 15)]);
        let (_, _, turning, _, _, h) = v.pose_hd_from(5.0, 0, 0.0);
        assert!(turning);
        assert!((h.0 - std::f32::consts::FRAC_1_SQRT_2).abs() < 0.02 && (h.1 + std::f32::consts::FRAC_1_SQRT_2).abs() < 0.02, "half way round at the node: {h:?}");
        let hl = v.kind.length() * 0.5;
        let r = hl.max(v.kind.width() * 0.5);
        let (mut new_cells, mut old_cells) = (std::collections::BTreeSet::new(), std::collections::BTreeSet::new());
        // (how far over the north-south centre line x = 10.5, and over the
        // east-west one y = 15.5 into the westbound lane, each reaches)
        let (mut new_over_x, mut old_over_x, mut new_over_y, mut old_over_y) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        let mut turned = 0;
        let mut d = 3.6f32;
        while d <= 6.4 {
            let (body, _, _, _) = v.body_from(d, 0.0, true, 0, 0.0);
            let (p, _, t, _, _, _) = v.pose_hd_from(d, 0, 0.0);
            let mut buf = Vec::new();
            body_cells(&body, MARGIN, &mut buf);
            new_cells.extend(buf.iter().copied());
            // Every cell of the drawn bar is swept.
            let mut bar = Vec::new();
            cells_of(&grow(body.bar, MARGIN), &mut bar);
            for c in &bar {
                assert!(buf.contains(c), "bar cell {c:?} not swept at {d}");
            }
            let sq = if t { Aabb::around(p.0, p.1, r, r) } else { body.bar };
            let mut ob = Vec::new();
            cells_of(&grow(sq, MARGIN), &mut ob);
            old_cells.extend(ob);
            let (x0, _) = body.extent((1.0, 0.0));
            let (y0, _) = body.extent((0.0, 1.0));
            new_over_x = new_over_x.max(10.5 - x0);
            new_over_y = new_over_y.max(15.5 - y0);
            old_over_x = old_over_x.max(10.5 - sq.x0);
            old_over_y = old_over_y.max(15.5 - sq.y0);
            if body.turn.is_some() {
                turned += 1;
            }
            d += STEP;
        }
        eprintln!("cells {} vs {}; over x {new_over_x:.3} vs {old_over_x:.3}; over y {new_over_y:.3} vs {old_over_y:.3}", new_cells.len(), old_cells.len());
        assert!(turned >= 8, "the turn was sampled ({turned})");
        assert!(new_cells.is_subset(&old_cells), "the real body sweeps a cell the square did not");
        assert!(new_cells.len() < old_cells.len(), "no fewer cells: {} vs {}", new_cells.len(), old_cells.len());
        // (No further over the centre lines than the square. On the old
        // corner the body still reached 0.24 over, the path cutting the
        // corner; on the r5 arc path it keeps 0.04 or less, see
        // `a_lorry_and_a_bus_turn_right_on_their_own_side`.)
        assert!(new_over_x <= old_over_x + 1e-4, "over x = 10.5: real {new_over_x:.3}, square {old_over_x:.3}");
        assert!(new_over_y <= old_over_y + 1e-4, "over y = 15.5: real {new_over_y:.3}, square {old_over_y:.3}");
        eprintln!("cells {} vs {}; over x {new_over_x:.3} vs {old_over_x:.3}; over y {new_over_y:.3} vs {old_over_y:.3}", new_cells.len(), old_cells.len());
    }

    /// B247 r5: a lorry and a bus turn right on an arc that keeps all of
    /// them, real body and the four-facing bar they are drawn as, on their
    /// own side of both streets (within 0.045 of the centre lines, the rear
    /// swing-out included), where the old corner reached 0.24 over.
    #[test]
    fn a_lorry_and_a_bus_turn_right_on_their_own_side() {
        if !crate::traffic::arc_path_on() {
            return;
        }
        for kind in [VehicleKind::Truck, VehicleKind::Bus, VehicleKind::Van, VehicleKind::Emergency, VehicleKind::Car] {
            let v = of(kind, vec![(10, 20), (10, 15), (16, 15)]);
            let (mut over_x, mut over_y) = (0.0f32, 0.0f32);
            let mut d = 2.5f32;
            while d <= 7.5 {
                let (body, _, _, _) = v.body_from(d, 0.0, true, 0, 0.0);
                over_x = over_x.max(10.5 - body.extent((1.0, 0.0)).0);
                over_y = over_y.max(15.5 - body.extent((0.0, 1.0)).0);
                d += 0.02;
            }
            eprintln!("{kind:?}: over x {over_x:.3} over y {over_y:.3}");
            assert!(over_x <= 0.045 && over_y <= 0.045, "{kind:?} over a centre line on its right turn: x {over_x:.3}, y {over_y:.3}");
        }
    }

    /// B247 r5: the arc path is continuous for every kind, on a right turn, a
    /// left turn and a one-tile jog (an S-bend whose arcs are cut to fit):
    /// no jump in position or heading anywhere, and it meets the straight
    /// lane exactly at both ends of the arc.
    #[test]
    fn the_arc_path_has_no_jumps() {
        let kinds = [VehicleKind::Car, VehicleKind::Van, VehicleKind::Emergency, VehicleKind::Truck, VehicleKind::Bus, VehicleKind::Bike];
        let routes = [
            vec![(10, 20), (10, 15), (16, 15)],
            vec![(10, 20), (10, 15), (4, 15)],
            vec![(10, 20), (10, 15), (11, 15), (11, 10)],
            vec![(10, 20), (10, 18), (10, 15), (13, 15), (13, 16), (13, 19)],
        ];
        for kind in kinds {
            for r in &routes {
                let v = of(kind, r.clone());
                let len: f32 = r.windows(2).map(|w| ((w[1].0 - w[0].0).abs() + (w[1].1 - w[0].1).abs()) as f32).sum();
                let (mut p0, _, _, _, _, mut h0) = v.pose_hd_from(0.0, 0, 0.0);
                let mut d = 0.005f32;
                while d < len {
                    let (p, _, _, _, _, h) = v.pose_hd_from(d, 0, 0.0);
                    let jump = ((p.0 - p0.0).powi(2) + (p.1 - p0.1).powi(2)).sqrt();
                    let turn = ((h.0 - h0.0).powi(2) + (h.1 - h0.1).powi(2)).sqrt();
                    assert!(jump < 0.02, "{kind:?} {r:?}: position jumps {jump:.3} at {d:.3}");
                    assert!(turn < 0.05, "{kind:?} {r:?}: heading jumps {turn:.3} at {d:.3} ({h0:?} -> {h:?})");
                    assert!(((h.0 * h.0 + h.1 * h.1).sqrt() - 1.0).abs() < 1e-3, "heading not unit");
                    p0 = p;
                    h0 = h;
                    d += 0.005;
                }
            }
        }
    }

    /// B247 r5: a left turn goes round the middle of the junction: its centre
    /// passes over the node's centre, and outside the junction's own tile
    /// every kind's whole body keeps to its own side of the street it is
    /// on (it crosses the other streams only in the box, never at their
    /// stop lines).
    #[test]
    fn a_left_turn_goes_round_the_middle_of_the_junction() {
        if !crate::traffic::arc_path_on() {
            return;
        }
        for kind in [VehicleKind::Truck, VehicleKind::Bus, VehicleKind::Van, VehicleKind::Emergency, VehicleKind::Car] {
            // North up x = 10, left at (10, 15) onto the street west along y = 15.
            let v = of(kind, vec![(10, 20), (10, 15), (4, 15)]);
            let (p, _, turning, _, _, _) = v.pose_hd_from(5.0, 0, 0.0);
            assert!(turning);
            assert!((p.0 - 10.5).abs() < 0.01 && (p.1 - 15.5).abs() < 0.01, "{kind:?} at the node: {p:?}");
            let mut d = 2.5f32;
            while d <= 7.5 {
                let (body, _, _, _) = v.body_from(d, 0.0, true, 0, 0.0);
                let (x0, x1) = body.extent((1.0, 0.0));
                let (y0, y1) = body.extent((0.0, 1.0));
                if y0 >= 16.0 {
                    assert!(x0 >= 10.5 - 0.045, "{kind:?} over x = 10.5 before the box at {d}: {x0:.3}");
                }
                if x1 <= 10.0 {
                    assert!(y1 <= 15.5 + 0.045, "{kind:?} over y = 15.5 past the box at {d}: {y1:.3}");
                }
                d += 0.02;
            }
        }
    }
}
