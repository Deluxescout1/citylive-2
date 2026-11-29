//! B188 stage 4: the railway's network grows with the city (D173).
//!
//! - **Passing loops and double track.** The second track (`rail.twin`) is laid
//!   in stretches beside the main line as the day's peak demand rises: the
//!   station loop (city era, B58), then a passing loop in the longest single
//!   stretch, then one in every long single stretch, then the whole line
//!   doubled wherever the ground is free (streets, buildings and water keep
//!   their single-line pinch points).
//! - **Two-way running.** Once the station stands in a loop, trains run both
//!   ways: the "up" trains on the main line as before, the "down" trains back
//!   the other way, on the second track wherever there is one (right-hand
//!   running), on the main line elsewhere. A single-line stretch is worked one
//!   train at a time (a token, in railway terms): a train may enter it only when
//!   nobody is in it, and only when the loop beyond has room on its own track,
//!   so two trains can never meet head-on and the line can never lock up.
//! - **The depot yard.** Three dead-end roads beside the line where the sets the
//!   hour does not need stand (most of the fleet at night, none at the rush).
//! - **Freight sidings.** A siding by the farms and the port (the works use the
//!   freight yard, B58), with a rake of that cargo's wagons standing in it; a
//!   freight train carrying that cargo calls there to load.
//!
//! Electrification follows the Catenary advance (`transit.rs`).

use crate::fleet::{self, Cargo};
use crate::rail::{block_of, pax_cars, signal_arcs, train_look, Mover, MoverKind, UNIT_BACK, UNIT_HALF};
use crate::{Era, Sim};

/// The shortest loop worth the name. A train waiting in a loop must stand
/// clear of the single line behind it, so while trains run both ways no train
/// is made longer than the shortest loop holds ([`Layout::max_units`]): 10
/// tiles hold an engine and five.
pub const LOOP_MIN: usize = 10;
/// A new passing loop's length, in tiles.
pub const LOOP_LEN: usize = 22;
/// The depot yard: this many roads of this many tiles.
pub const DEPOT_ROADS: i32 = 3;
pub const DEPOT_ROAD: i32 = 8;
/// A loading siding's length, in tiles.
pub const LOAD_LEN: i32 = 6;
/// How long a freight stands at its siding to load, in seconds.
pub const LOAD_DWELL: f32 = 25.0;
/// `Mover::line` for a train: the up direction (the main line, arc 0 at
/// `line[0]`), the down direction (its own route) and a set standing in the
/// yard or a siding (not on the line at all).
pub const UP: u8 = 0;
pub const DOWN: u8 = 1;
pub const YARD: u8 = 3;
/// The small hours (00:30 to 05:00) and the passenger sets they run.
pub const NIGHT: (f64, f64) = (0.5, 5.0);
pub const NIGHT_SETS: usize = 2;
/// How often the network planner looks (sim seconds).
const NET_CHECK: f64 = 6.0 * 3600.0;
/// The farthest a siding may be from what it serves, in tiles.
const SIDING_REACH: i32 = 26;

/// A freight siding: the cargo it loads, the line index of its junction and
/// its track (from the junction outward).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Loading {
    pub cargo: u8,
    pub at: u32,
    pub tiles: Vec<(i32, i32)>,
}

/// Which place a cargo is loaded at: 0 the farms, 1 the works, 2 the port.
pub fn place_of(c: u8) -> Option<u8> {
    match c {
        x if x == Cargo::Grain as u8 || x == Cargo::Chilled as u8 => Some(0),
        x if x == Cargo::Goods as u8 => Some(1),
        x if x == Cargo::Containers as u8 => Some(2),
        _ => None,
    }
}

/// The track layout the trains run on, derived from the line and the second
/// track (never saved; rebuilt when either changes).
#[derive(Clone, Debug, Default)]
pub struct Layout {
    key: (usize, usize, usize),
    /// Loops: inclusive line-index ranges with a second track beside them.
    pub loops: Vec<(usize, usize)>,
    /// The single-line stretches between them (and the line's ends).
    pub singles: Vec<(usize, usize)>,
    /// The second track's tile at each line index, inside loops only.
    pub twin_at: Vec<Option<(i32, i32)>>,
    /// The down route, from the far end of the line back to `line[0]`.
    pub down: Vec<(i32, i32)>,
    /// The line index each down-route tile stands beside (non-increasing).
    pub down_li: Vec<f32>,
    /// The arc (tiles, as `Mover::route_len` counts them) at each down-route
    /// tile: a crossover is a diagonal step, two tiles of arc.
    pub down_arc: Vec<f32>,
    /// Trains run both ways (the station stands in a loop).
    pub two_way: bool,
}

impl Layout {
    /// The line index at an arc along the down route (beyond the route's ends
    /// it carries on at one index a tile).
    pub fn down_li_of(&self, a: f32) -> f32 {
        let n = self.down_li.len();
        if n == 0 {
            return 0.0;
        }
        if a <= 0.0 {
            return self.down_li[0] - a;
        }
        let last = self.down_arc[n - 1];
        if a >= last {
            return self.down_li[n - 1] - (a - last);
        }
        let i = self.down_arc.partition_point(|&x| x <= a).saturating_sub(1).min(n - 2);
        let t = (a - self.down_arc[i]) / (self.down_arc[i + 1] - self.down_arc[i]).max(1e-6);
        self.down_li[i] + (self.down_li[i + 1] - self.down_li[i]) * t
    }

    /// The arc along the down route where it first reaches line index `li`.
    pub fn down_arc_of(&self, li: f32) -> f32 {
        let n = self.down_li.len();
        if n == 0 {
            return 0.0;
        }
        if li >= self.down_li[0] {
            return self.down_li[0] - li;
        }
        for i in 0..n - 1 {
            let (a, b) = (self.down_li[i], self.down_li[i + 1]);
            if a != b && li <= a && li >= b {
                return self.down_arc[i] + (self.down_arc[i + 1] - self.down_arc[i]) * (a - li) / (a - b);
            }
        }
        self.down_arc[n - 1] + (self.down_li[n - 1] - li)
    }

    /// The down route's length (arc).
    pub fn down_len(&self) -> f32 {
        self.down_arc.last().copied().unwrap_or(0.0)
    }

    /// The most trailing units a train may have so that it stands wholly
    /// inside every loop (nose half a tile short of the far end, the tail clear
    /// of the near end with half a tile to spare). 8 when trains run one way.
    pub fn max_units(&self) -> u8 {
        if !self.two_way {
            return 8;
        }
        let shortest = self.loops.iter().map(|&(a, b)| b + 1 - a).min().unwrap_or(LOOP_MIN) as f32;
        // Body = units x 1.5 + the nose's half unit + the tail's half unit.
        (((shortest - 1.0 - 2.0 * UNIT_HALF) / UNIT_BACK).floor() as u8).clamp(2, 8)
    }

    /// The single stretch holding line index `i`.
    pub fn single_at(&self, i: usize) -> Option<(usize, usize)> {
        self.singles.iter().copied().find(|&(a, b)| a <= i && i <= b)
    }

    /// The loop beyond a single stretch, in a direction.
    fn loop_beyond(&self, sec: (usize, usize), dir: u8) -> Option<(usize, usize)> {
        if dir == DOWN {
            self.loops.iter().copied().find(|l| l.1 + 1 == sec.0)
        } else {
            self.loops.iter().copied().find(|l| l.0 == sec.1 + 1)
        }
    }

    /// May train `me`, heading `dir`, enter the single stretch `sec`? Only
    /// when no other train is anywhere in it and the loop beyond has its own
    /// track clear (a waiting train must be able to stand clear of the single
    /// line, or two could wait for each other forever).
    pub fn single_clear(&self, occ: &[Occ], me: usize, dir: u8, sec: (usize, usize)) -> bool {
        let (a, b) = (sec.0 as f32 - 0.5, sec.1 as f32 + 0.5);
        if occ.iter().any(|o| o.mover != me && o.hi > a && o.lo < b) {
            return false;
        }
        if let Some((la, lb)) = self.loop_beyond(sec, dir) {
            let (la, lb) = (la as f32 - 0.5, lb as f32 + 0.5);
            if occ.iter().any(|o| o.mover != me && o.dir == dir && o.hi > la && o.lo < lb) {
                return false;
            }
        }
        true
    }
}

/// Where a train is, in line indices (tail..nose for up, nose..tail for down).
#[derive(Clone, Copy, Debug)]
pub struct Occ {
    pub mover: usize,
    pub dir: u8,
    pub lo: f32,
    pub hi: f32,
}

fn adjacent(a: (i32, i32), b: (i32, i32)) -> bool {
    (a.0 - b.0).abs() + (a.1 - b.1).abs() == 1
}

impl Sim {
    /// The tile beside line index `i` on the side away from the platform:
    /// where the second track goes (B58).
    pub(crate) fn twin_offset(&self, i: usize) -> Option<(i32, i32)> {
        let (_, _, side) = self.rail.station_platform?;
        let side_vec = match side {
            0 => (1i32, 0i32),
            1 => (-1, 0),
            2 => (0, 1),
            _ => (0, -1),
        };
        let line = &self.rail.line;
        let (x, y) = *line.get(i)?;
        let prev = if i > 0 { Some(line[i - 1]) } else { None };
        let next = line.get(i + 1).copied();
        let (dx, dy) = match (prev, next) {
            (Some(p), Some(n)) => ((n.0 - p.0).signum(), (n.1 - p.1).signum()),
            (_, Some(n)) => ((n.0 - x).signum(), (n.1 - y).signum()),
            (Some(p), None) => ((x - p.0).signum(), (y - p.1).signum()),
            _ => (1, 0),
        };
        let (px, py) = if dx.abs() >= dy.abs() {
            (0, if side_vec.1 != 0 { -side_vec.1 } else { 1 })
        } else {
            (if side_vec.0 != 0 { -side_vec.0 } else { 1 }, 0)
        };
        Some((x + px, y + py))
    }

    /// B273: is the second-track tile `t` on a street that the main line does
    /// not cross beside it (so the track runs along the street, not over it)?
    pub(crate) fn twin_along_street(&self, t: (i32, i32)) -> bool {
        let road = |p: (i32, i32)| self.map.in_bounds(p.0, p.1) && self.map.at(p.0, p.1).kind.is_lane();
        road(t) && !(0..self.rail.line.len()).any(|i| self.twin_offset(i) == Some(t) && road(self.rail.line[i]))
    }

    /// Rebuild the layout if the line or the second track changed.
    pub(crate) fn refresh_layout(&mut self) {
        let key = (self.rail.line.len(), self.rail.twin.len(), self.rail.station.map_or(0, |s| (s.0 * 4096 + s.1) as usize + 1));
        if self.rail.layout.key == key && !self.rail.layout.down.is_empty() {
            return;
        }
        // B273: an older world's second track along a street is taken up.
        let twin = std::mem::take(&mut self.rail.twin);
        self.rail.twin = twin.into_iter().filter(|&t| !self.twin_along_street(t)).collect();
        let key = (key.0, self.rail.twin.len(), key.2);
        let line = &self.rail.line;
        let n = line.len();
        let twin: std::collections::BTreeSet<(i32, i32)> = self.rail.twin.iter().copied().collect();
        let raw: Vec<Option<(i32, i32)>> = (0..n)
            .map(|i| self.twin_offset(i).filter(|t| twin.contains(t) && !line.contains(t)))
            .collect();
        let mut loops = Vec::new();
        let mut i = 0;
        while i < n {
            if raw[i].is_none() {
                i += 1;
                continue;
            }
            let s = i;
            while i + 1 < n && raw[i + 1].is_some_and(|b| adjacent(raw[i].unwrap(), b)) {
                i += 1;
            }
            // Each end must be a clean diagonal crossover from the main line
            // (on a bend the step would cut across the main line's own tile).
            let diag = |a: (i32, i32), b: (i32, i32)| (a.0 - b.0).abs() == 1 && (a.1 - b.1).abs() == 1;
            let (mut s0, mut e0) = (s.max(1), i.min(n.saturating_sub(2)));
            while s0 < e0 && !diag(line[s0 - 1], raw[s0].unwrap()) {
                s0 += 1;
            }
            while e0 > s0 && !diag(line[e0 + 1], raw[e0].unwrap()) {
                e0 -= 1;
            }
            if e0 >= s0 && e0 + 1 - s0 >= LOOP_MIN {
                loops.push((s0, e0));
            }
            i += 1;
        }
        let mut twin_at = vec![None; n];
        for &(a, b) in &loops {
            for j in a..=b {
                twin_at[j] = raw[j];
            }
        }
        let mut singles = Vec::new();
        let mut start = 0usize;
        for &(a, b) in &loops {
            if a > start {
                singles.push((start, a - 1));
            }
            start = b + 1;
        }
        if start < n {
            singles.push((start, n.saturating_sub(1)));
        }
        // The down route: the second track inside loops, the main line
        // elsewhere, a diagonal crossover at each end of a loop (so a down
        // train never stands on the main line inside a loop, where an up train
        // may be waiting).
        let mut down = Vec::with_capacity(n);
        let mut down_li = Vec::with_capacity(n);
        let mut down_arc = Vec::with_capacity(n);
        let mut acc = 0.0f32;
        for j in (0..n).rev() {
            let t = twin_at[j].unwrap_or(line[j]);
            if let Some(&p) = down.last() {
                let p: (i32, i32) = p;
                acc += ((t.0 - p.0).abs() + (t.1 - p.1).abs()) as f32;
            }
            down.push(t);
            down_li.push(j as f32);
            down_arc.push(acc);
        }
        let si = self.rail.station.and_then(|st| line.iter().position(|&p| p == st));
        // Trains run both ways once there is a loop to pass in (a station with
        // no loop of its own is worked as a single-line station).
        let two_way = si.is_some() && !loops.is_empty();
        self.rail.layout = Layout { key, loops, singles, twin_at, down, down_li, down_arc, two_way };
    }

    /// Where a train stands along the line, in line indices.
    pub fn train_occ(&self, mi: usize, m: &Mover) -> Occ {
        if m.line == DOWN {
            let lay = &self.rail.layout;
            Occ { mover: mi, dir: DOWN, lo: lay.down_li_of(m.travelled + UNIT_HALF), hi: lay.down_li_of(m.travelled - m.tail_len()) }
        } else {
            Occ { mover: mi, dir: UP, lo: m.travelled - m.tail_len(), hi: m.travelled + UNIT_HALF }
        }
    }

    /// Every train on the line, as spans.
    pub fn trains_occ(&self) -> Vec<Occ> {
        self.rail
            .movers
            .iter()
            .enumerate()
            .filter(|(_, m)| m.kind == MoverKind::Train)
            .map(|(i, m)| self.train_occ(i, m))
            .collect()
    }

    /// May a train start out of the tunnel at this end now? The first block
    /// of its own route clear of trains going its way, and, if the line's end
    /// is single, the single stretch free (see [`Layout::single_clear`]).
    pub(crate) fn portal_clear(&self, dir: u8) -> bool {
        let lay = &self.rail.layout;
        let n = self.rail.line.len();
        let occ = self.trains_occ();
        let route_len = if dir == DOWN { lay.down_len() } else { n.saturating_sub(1) as f32 };
        let bounds = signal_arcs(route_len);
        let first_block_taken = self.rail.movers.iter().any(|m| {
            m.kind == MoverKind::Train && (m.line == DOWN) == (dir == DOWN) && block_of(&bounds, m.travelled - m.tail_len()) == 0
        });
        if first_block_taken {
            return false;
        }
        if !lay.two_way {
            return true;
        }
        let end = if dir == DOWN { n.saturating_sub(1) } else { 0 };
        match lay.single_at(end) {
            Some(sec) => lay.single_clear(&occ, usize::MAX, dir, sec),
            None => true,
        }
    }

    /// B188 stage 4: any two trains that break the signalling right now, as a
    /// message (`None` = all safe). Two trains going the same way never share
    /// a block of their route; two trains never overlap on a single stretch.
    pub fn rail_conflict(&self) -> Option<String> {
        let lay = &self.rail.layout;
        let up_b = signal_arcs(self.rail.line.len().saturating_sub(1) as f32);
        let down_b = signal_arcs(lay.down_len());
        let trains: Vec<(usize, &Mover)> = self.rail.movers.iter().enumerate().filter(|(_, m)| m.kind == MoverKind::Train).collect();
        for (k, &(i, a)) in trains.iter().enumerate() {
            for &(j, b) in &trains[k + 1..] {
                if (a.line == DOWN) == (b.line == DOWN) {
                    let bounds = if a.line == DOWN { &down_b } else { &up_b };
                    let (a0, a1) = (block_of(bounds, a.travelled - a.tail_len()), block_of(bounds, a.travelled + UNIT_HALF));
                    let (b0, b1) = (block_of(bounds, b.travelled - b.tail_len()), block_of(bounds, b.travelled + UNIT_HALF));
                    if !(a1 < b0 || b1 < a0) {
                        return Some(format!("trains {i} and {j} (dir {}) share a block: {a0}..{a1} and {b0}..{b1}", a.line));
                    }
                }
                let (oa, ob) = (self.train_occ(i, a), self.train_occ(j, b));
                for &(s0, s1) in &lay.singles {
                    let (s0, s1) = (s0 as f32 - 0.5, s1 as f32 + 0.5);
                    // Overlap of the two spans with each other, inside the stretch.
                    let lo = oa.lo.max(ob.lo).max(s0);
                    let hi = oa.hi.min(ob.hi).min(s1);
                    if hi > lo + 0.01 {
                        return Some(format!(
                            "trains {i} (dir {}, {:.1}..{:.1}) and {j} (dir {}, {:.1}..{:.1}) meet on the single line {s0}..{s1}",
                            oa.dir, oa.lo, oa.hi, ob.dir, ob.lo, ob.hi
                        ));
                    }
                }
            }
        }
        None
    }

    /// Is this tile free ground for new track (no street, building, water,
    /// field, rail or station; inside the picture)?
    fn free_for_track(&self, p: (i32, i32), lots: &std::collections::BTreeSet<(i32, i32)>) -> bool {
        let (x, y) = p;
        if !self.map.in_bounds(x, y) {
            return false;
        }
        let t = self.map.at(x, y);
        if t.is_water()
            || t.kind.is_lane()
            || matches!(t.kind, map::Kind::Sidewalk | map::Kind::Field | map::Kind::Bridge)
            || lots.contains(&p)
            || self.on_rail_ground(x, y)
            || self.rail.tram_line.contains(&p)
            || self.on_airfield(x, y)
            || self.near_land_line(x, y, 48)
        {
            return false;
        }
        let in_zone = |z: Option<crate::rail::Zone>| z.is_some_and(|z| z.contains(x, y));
        !(in_zone(self.rail.port) || in_zone(self.rail.marina) || in_zone(self.rail.depot))
    }

    /// Why each single-line index has no second track (for the survey): `.`
    /// free, `L` a building, `S` a street, `W` water, `R` rail ground, `F`
    /// a field, `H` the horizon band, `-` none.
    pub fn twin_refusals(&self) -> String {
        let lots = self.lot_tiles();
        let mut out = String::new();
        for &(a, b) in &self.rail.layout.singles {
            out.push_str(&format!(" {a}-{b}:"));
            for i in a..=b {
                out.push(self.why_not_track(self.twin_offset(i), &lots));
            }
        }
        out
    }

    /// B273 (test): the longest run of line beside which a second track may
    /// legally be laid (as `lay_twin` asks: free ground, or a street the main
    /// line crosses too; never along a street), whatever is laid there now.
    #[cfg(test)]
    pub(crate) fn legal_twin_run(&self) -> usize {
        let n = self.rail.line.len();
        if n < 12 {
            return 0;
        }
        let civic = self.civic_tiles();
        let lots = self.lot_tiles();
        let road = |p: (i32, i32)| self.map.in_bounds(p.0, p.1) && matches!(self.map.at(p.0, p.1).kind, map::Kind::Road | map::Kind::Paved);
        let line = &self.rail.line;
        let cand: Vec<Option<(i32, i32)>> = (0..n)
            .map(|i| {
                self.twin_offset(i).filter(|&t| {
                    (3..=n - 4).contains(&i)
                        && !line.contains(&t)
                        && (self.rail.twin.contains(&t) && !self.twin_along_street(t)
                            || self.free_for_track(t, &civic)
                            || road(line[i]) && road(t) && !lots.contains(&t) && !self.on_rail_ground(t.0, t.1))
                })
            })
            .collect();
        // ... with a clean diagonal crossover at either end, as the layout asks.
        let diag = |a: (i32, i32), b: (i32, i32)| (a.0 - b.0).abs() == 1 && (a.1 - b.1).abs() == 1;
        let (mut best, mut i) = (0, 0);
        while i < n {
            let Some(_) = cand[i] else {
                i += 1;
                continue;
            };
            let s = i;
            while i + 1 < n && cand[i + 1].is_some_and(|b| adjacent(cand[i].unwrap(), b)) {
                i += 1;
            }
            let (mut a, mut b) = (s, i);
            while a < b && !diag(line[a - 1], cand[a].unwrap()) {
                a += 1;
            }
            while b > a && !diag(line[b + 1], cand[b].unwrap()) {
                b -= 1;
            }
            best = best.max(b + 1 - a);
            i += 1;
        }
        best
    }

    fn why_not_track(&self, p: Option<(i32, i32)>, lots: &std::collections::BTreeSet<(i32, i32)>) -> char {
        match p {
            None => '-',
            Some(p) if !self.map.in_bounds(p.0, p.1) => '-',
            Some(p) if lots.contains(&p) => 'L',
            Some(p) if self.map.at(p.0, p.1).is_water() => 'W',
            Some(p) if self.map.at(p.0, p.1).kind.is_lane() || self.map.at(p.0, p.1).kind == map::Kind::Sidewalk => 'S',
            Some(p) if self.map.at(p.0, p.1).kind == map::Kind::Field => 'F',
            Some(p) if self.on_rail_ground(p.0, p.1) => 'R',
            Some(p) if self.near_land_line(p.0, p.1, 48) => 'H',
            Some(p) if !self.near_frame(p.0, p.1, -6) => 'O',
            Some(p) if self.free_for_track(p, lots) => '.',
            Some(_) => '?',
        }
    }

    /// Why no depot yard fits at each line index (for the survey): per
    /// index, how many free roads each side takes (`ab`), `x` not straight.
    pub fn depot_refusals(&self) -> String {
        let line = &self.rail.line;
        let lots = self.lot_tiles();
        let mut out = String::new();
        for i in 0..line.len().saturating_sub(DEPOT_ROAD as usize + 1) {
            let (x, y) = line[i];
            let (dx, dy) = ((line[i + 1].0 - x).signum(), (line[i + 1].1 - y).signum());
            let straight = i >= 2 && (-2..=DEPOT_ROAD + 2).all(|s| line.get((i as i32 + s) as usize) == Some(&(x + dx * s, y + dy * s)));
            if !straight {
                continue;
            }
            out.push_str(&format!(" {i}:"));
            for perp in [(-dy, dx), (dy, -dx)] {
                for k in 1..=2 {
                    for s in 0..DEPOT_ROAD {
                        let p = (x + dx * s + perp.0 * k, y + dy * s + perp.1 * k);
                        out.push(self.why_not_track(Some(p), &lots));
                    }
                    out.push('/');
                }
                out.push('|');
            }
        }
        out
    }

    /// Lay the second track over line indices `lo..=hi` wherever the ground is
    /// free: runs of at least [`LOOP_MIN`] tiles, or shorter runs that extend
    /// a loop already there. Returns the tiles laid.
    fn lay_twin(&mut self, lo: usize, hi: usize) -> usize {
        let n = self.rail.line.len();
        if n < 8 {
            return 0;
        }
        let (lo, hi) = (lo.max(3), hi.min(n - 4));
        if lo >= hi {
            return 0;
        }
        // The operator may buy ordinary plots for the second track (never the
        // hall, a church, the cemetery or a landmark), a few per run; and the
        // second track crosses a street where the main line already does (a
        // level crossing over both tracks, one barrier each).
        let civic = self.civic_tiles();
        let all_lots = self.lot_tiles();
        let has = |s: &Sim, i: usize| s.rail.layout.twin_at.get(i).copied().flatten();
        let road = |s: &Sim, p: (i32, i32)| s.map.in_bounds(p.0, p.1) && matches!(s.map.at(p.0, p.1).kind, map::Kind::Road | map::Kind::Paved);
        let mut cand: Vec<Option<(i32, i32)>> = Vec::with_capacity(hi - lo + 1);
        for i in lo..=hi {
            let line_i = self.rail.line[i];
            let t = self.twin_offset(i).filter(|&t| {
                if self.rail.line.contains(&t) {
                    return false;
                }
                if has(self, i) == Some(t) || self.free_for_track(t, &civic) {
                    return true;
                }
                // A crossing: the road runs across both tracks.
                road(self, line_i) && road(self, t) && !all_lots.contains(&t) && !self.on_rail_ground(t.0, t.1)
            });
            cand.push(t);
        }
        let mut laid = Vec::new();
        let mut k = 0;
        while k < cand.len() {
            if cand[k].is_none() {
                k += 1;
                continue;
            }
            let s = k;
            while k + 1 < cand.len() && cand[k + 1].is_some_and(|b| adjacent(cand[k].unwrap(), b)) {
                k += 1;
            }
            let (i0, i1) = (lo + s, lo + k);
            let joins = |i: Option<usize>, t: (i32, i32)| i.and_then(|i| has(self, i)).is_some_and(|u| adjacent(u, t));
            let long = k + 1 - s >= LOOP_MIN;
            let extends = joins(i0.checked_sub(1), cand[s].unwrap()) || joins(Some(i1 + 1), cand[k].unwrap());
            let cost = self.lots_on(cand[s..=k].iter().flatten().copied());
            if (long || extends) && cost <= 6 {
                for c in &cand[s..=k] {
                    let t = c.unwrap();
                    if !self.rail.twin.contains(&t) {
                        laid.push(t);
                    }
                }
            }
            k += 1;
        }
        if laid.is_empty() {
            return 0;
        }
        let bought = self.buy_plots(&laid);
        if bought > 0 {
            self.push_story(format!("the railway bought {bought} plot{} beside the line for its second track", if bought == 1 { "" } else { "s" }));
        }
        self.rail.twin.extend(laid.iter().copied());
        self.clear_props(&laid);
        self.refresh_layout();
        laid.len()
    }

    /// B188 stage 4: the network planner (every six sim hours): the depot
    /// yard, the freight sidings, and more track as the peak demand rises.
    pub(crate) fn grow_network(&mut self) {
        if self.rail.line.len() <= 12 || self.era() < Era::Town {
            return;
        }
        if self.rail.net_checked > 0.0 && self.time - self.rail.net_checked < NET_CHECK {
            return;
        }
        self.rail.net_checked = self.time.max(1.0);
        self.refresh_layout();
        if self.rail.depot_roads.is_empty() && self.plan_depot_yard() {
            self.push_story("the railway's depot yard opened beside the line: three roads where the sets stand between turns");
        }
        self.refresh_demand();
        self.plan_loading();
        // More track as the peak hour fills more trains: the station loop is
        // the city era's (B58); a passing loop at two sets in the peak hour,
        // loops in every long single stretch at three, and the whole line
        // doubled wherever the ground allows at four.
        if self.era() < Era::City || self.rail.station_platform.is_none() {
            return;
        }
        let want = self.fleet_want().0;
        let level = match want {
            0..=1 => 0u8,
            2 => 1,
            3 => 2,
            _ => 3,
        };
        while self.rail.track_level < level {
            let next = self.rail.track_level + 1;
            let laid = self.lay_level(next);
            self.rail.track_level = next;
            if laid > 0 {
                let text = match next {
                    1 => "a passing loop was laid on the railway: trains now pass each other on the line instead of waiting at the tunnel",
                    2 => "more passing loops went in along the line as the trains grew busier",
                    _ => "the railway was doubled: a second track now runs beside the first nearly the whole way",
                };
                self.push_story_t(crate::chronicle::Topic::Tech, 160 + next as i32, text);
            }
        }
    }

    /// Lay what a track level asks for. Returns the tiles laid.
    fn lay_level(&mut self, level: u8) -> usize {
        self.refresh_layout();
        let singles = self.rail.layout.singles.clone();
        let n = self.rail.line.len();
        let mut laid = 0;
        // First a loop at the station, so the trains can pass at the platforms.
        if level >= 1 {
            if let Some(si) = self.rail.station.and_then(|st| self.rail.line.iter().position(|&p| p == st)) {
                if !self.rail.layout.loops.iter().any(|&(a, b)| a <= si && si <= b) {
                    laid += self.lay_twin(si.saturating_sub(LOOP_LEN / 2 + 2), si + LOOP_LEN / 2 + 2);
                }
            }
        }
        match level {
            1 | 2 => {
                let mut secs: Vec<(usize, usize)> = singles.into_iter().filter(|&(a, b)| b - a + 1 >= LOOP_MIN + 8).collect();
                secs.sort_by_key(|&(a, b)| std::cmp::Reverse(b - a));
                for (a, b) in secs {
                    // A loop as near the middle of the stretch as the ground
                    // allows, three tiles of single line kept at either end.
                    let mid = (a + b) / 2;
                    let mut starts: Vec<usize> = (a + 3..=(b - 2).saturating_sub(LOOP_MIN)).collect();
                    starts.sort_by_key(|&st| (st + LOOP_LEN / 2).abs_diff(mid));
                    for st in starts {
                        let got = self.lay_twin(st, (st + LOOP_LEN - 1).min(b - 3));
                        if got > 0 {
                            laid += got;
                            break;
                        }
                    }
                    if level == 1 && laid > 0 {
                        break;
                    }
                }
            }
            _ => {
                for (a, b) in singles {
                    laid += self.lay_twin(a.saturating_sub(1), (b + 1).min(n - 1));
                }
            }
        }
        laid
    }

    /// B188 stage 4: the depot yard: three dead-end roads side by side,
    /// branching off a straight stretch of the line on the platform side, on
    /// free ground in the picture, near the station but clear of it.
    fn plan_depot_yard(&mut self) -> bool {
        let line = self.rail.line.clone();
        let n = line.len();
        if n < 30 {
            return false;
        }
        let si = self.rail.station.and_then(|st| line.iter().position(|&p| p == st)).unwrap_or(n / 2);
        let mut order: Vec<usize> = (4..n.saturating_sub(DEPOT_ROAD as usize + 4)).filter(|&i| i.abs_diff(si) >= 8).collect();
        order.sort_by_key(|&i| i.abs_diff(si));
        // Free ground first; else the operator buys a few ordinary plots (never
        // the hall, a church, the cemetery or a landmark), the fewest it can.
        let lots = self.lot_tiles();
        let mut pick: Option<(usize, Vec<Vec<(i32, i32)>>)> = None;
        for &i in &order {
            if let Some(roads) = self.parallel_roads(&line, i, DEPOT_ROAD, DEPOT_ROADS, None, &lots, 2) {
                pick = Some((0, roads));
                break;
            }
        }
        if pick.is_none() {
            let civic = self.civic_tiles();
            for &i in &order {
                if let Some(roads) = self.parallel_roads(&line, i, DEPOT_ROAD, DEPOT_ROADS, None, &civic, 2) {
                    let cost = self.lots_on(roads.iter().flatten().copied());
                    if cost <= 12 && pick.as_ref().is_none_or(|p| cost < p.0) {
                        pick = Some((cost, roads));
                    }
                }
            }
        }
        if pick.is_none() {
            // Last, the freight yard (B58) doubles as the depot: its sidings
            // are lengthened outward where the ground is free, and the
            // stabled sets stand there instead of the odd wagon.
            if let Some(roads) = self.yard_as_depot() {
                self.rail.parked_wagons.clear();
                self.rail.depot_roads = roads;
                self.heal_footprints();
                return true;
            }
            return false;
        }
        let Some((cost, roads)) = pick else { return false };
        if cost > 0 {
            let tiles: Vec<(i32, i32)> = roads.iter().flatten().copied().collect();
            let n = self.buy_plots(&tiles);
            self.push_story(format!("the railway bought {n} plot{} beside the line for its depot yard", if n == 1 { "" } else { "s" }));
        }
        for r in &roads {
            self.rail.sidings.extend(r.iter().copied());
            self.clear_props(r);
        }
        self.rail.depot_roads = roads;
        self.heal_footprints();
        true
    }

    /// The tiles of the buildings the railway never buys: the hall, the
    /// churches, the cemetery and the landmarks.
    fn civic_tiles(&self) -> std::collections::BTreeSet<(i32, i32)> {
        let keep = |k: crate::LotKind| matches!(k, crate::LotKind::Hall | crate::LotKind::Church | crate::LotKind::Cemetery | crate::LotKind::Landmark(_));
        let mut civic = std::collections::BTreeSet::new();
        for l in self.lots.iter().filter(|l| keep(l.kind)) {
            for ty in l.y..l.y + l.h {
                for tx in l.x..l.x + l.w {
                    civic.insert((tx, ty));
                }
            }
        }
        civic
    }

    /// Take down every lot standing on these tiles (the railway bought them).
    /// Returns how many.
    fn buy_plots(&mut self, tiles: &[(i32, i32)]) -> usize {
        let tiles: std::collections::BTreeSet<(i32, i32)> = tiles.iter().copied().collect();
        let gone: Vec<usize> = self
            .lots
            .iter()
            .enumerate()
            .filter(|(_, l)| (l.y..l.y + l.h).any(|ty| (l.x..l.x + l.w).any(|tx| tiles.contains(&(tx, ty)))))
            .map(|(i, _)| i)
            .collect();
        for &i in gone.iter().rev() {
            let l = self.lots.remove(i);
            self.retire_roof_fittings(l.x, l.y, l.w, l.h);
        }
        gone.len()
    }

    /// How many lots stand on any of these tiles.
    fn lots_on(&self, tiles: impl Iterator<Item = (i32, i32)>) -> usize {
        let tiles: std::collections::BTreeSet<(i32, i32)> = tiles.collect();
        self.lots.iter().filter(|l| (l.y..l.y + l.h).any(|ty| (l.x..l.x + l.w).any(|tx| tiles.contains(&(tx, ty))))).count()
    }

    /// The freight yard's sidings as depot roads, each lengthened outward to
    /// [`DEPOT_ROAD`] tiles where the ground is free. At least two roads of
    /// six tiles, or none.
    fn yard_as_depot(&mut self) -> Option<Vec<Vec<(i32, i32)>>> {
        let yard = self.rail.yard?;
        let sid: Vec<(i32, i32)> = self.rail.sidings.iter().copied().filter(|&(x, y)| yard.contains(x, y)).collect();
        if sid.len() < 6 {
            return None;
        }
        // The yard's roads, as laid (from the junction outward).
        let mut roads: Vec<Vec<(i32, i32)>> = Vec::new();
        for &p in &sid {
            match roads.last_mut() {
                Some(r) if r.last().is_some_and(|&q| adjacent(p, q)) => r.push(p),
                _ => roads.push(vec![p]),
            }
        }
        let lots = self.civic_tiles();
        let mut out: Vec<(Vec<(i32, i32)>, Vec<(i32, i32)>)> = Vec::new();
        for mut r in roads.into_iter().filter(|r| r.len() >= 3) {
            let (a, b) = (r[r.len() - 2], r[r.len() - 1]);
            let d = (b.0 - a.0, b.1 - a.1);
            let mut ext = Vec::new();
            while r.len() + ext.len() < DEPOT_ROAD as usize {
                let last = ext.last().copied().unwrap_or(b);
                let p = (last.0 + d.0, last.1 + d.1);
                if !self.free_for_track(p, &lots) || self.lots_on(ext.iter().copied().chain([p])) > 2 {
                    break;
                }
                ext.push(p);
            }
            r.extend(ext.iter().copied());
            if r.len() >= 6 {
                out.push((r, ext));
            }
        }
        if out.len() < 2 {
            return None;
        }
        // Each road is kept whole and in order in the siding list (the
        // renderer joins a siding tile to the ones laid before and after it).
        let old: std::collections::BTreeSet<(i32, i32)> = out.iter().flat_map(|(r, _)| r.iter().copied()).collect();
        self.rail.sidings.retain(|p| !old.contains(p));
        let mut roads = Vec::new();
        for (r, ext) in out {
            let n = self.buy_plots(&ext);
            if n > 0 {
                self.push_story(format!("the railway bought {n} plot{} to lengthen its yard", if n == 1 { "" } else { "s" }));
            }
            self.clear_props(&ext);
            self.rail.sidings.extend(r.iter().copied());
            roads.push(r);
        }
        Some(roads)
    }

    /// Up to `count` parallel tracks of `len` tiles beside line index `i`,
    /// running the line's way (the line must be straight there), offset 1, 2,
    /// ... tiles to one side (`toward`'s side if given, else either). Every
    /// tile must be free ground in the picture. At least `min` tracks or none.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn parallel_roads(
        &self,
        line: &[(i32, i32)],
        i: usize,
        len: i32,
        count: i32,
        toward: Option<(i32, i32)>,
        lots: &std::collections::BTreeSet<(i32, i32)>,
        min: usize,
    ) -> Option<Vec<Vec<(i32, i32)>>> {
        let (x, y) = line[i];
        let j = i + len as usize;
        if j >= line.len() {
            return None;
        }
        let (dx, dy) = ((line[i + 1].0 - x).signum(), (line[i + 1].1 - y).signum());
        if (dx != 0) == (dy != 0) {
            return None;
        }
        // Straight for the whole length and two tiles either side, so no
        // switch stands where a widened bend (B185) begins to curve.
        if i < 2 {
            return None;
        }
        for s in -2..=len + 2 {
            if line.get((i as i32 + s) as usize) != Some(&(x + dx * s, y + dy * s)) {
                return None;
            }
        }
        // Keep the second track's side free for future loops: the yard goes on
        // the platform side unless a siding must reach something on the other.
        let twin_side = self.twin_offset(i).map(|t| (t.0 - x, t.1 - y));
        let mut sides: Vec<(i32, i32)> = vec![(-dy, dx), (dy, -dx)];
        if let Some(to) = toward {
            sides.sort_by_key(|p| -((to.0 - x) * p.0 + (to.1 - y) * p.1));
            sides.truncate(1);
        } else if let Some(ts) = twin_side {
            // The platform side first; the other only away from any loop.
            sides.sort_by_key(|&p| p == ts);
            if self.rail.layout.loops.iter().any(|&(a, b)| i + len as usize + 2 >= a && i <= b + 2) {
                sides.retain(|&p| p != ts);
            }
        }
        for perp in sides {
            let mut roads = Vec::new();
            for k in 1..=count {
                let road: Vec<(i32, i32)> = (0..len).map(|s| (x + dx * s + perp.0 * k, y + dy * s + perp.1 * k)).collect();
                if road.iter().all(|&p| self.free_for_track(p, lots) && self.near_frame(p.0, p.1, -6)) {
                    roads.push(road);
                } else {
                    break;
                }
            }
            if roads.len() >= min {
                return Some(roads);
            }
        }
        None
    }

    /// B188 stage 4: a siding by the farms and one by the port, each at the
    /// line tile nearest the source that has free ground beside it; the works
    /// load in the freight yard (B58). A siding is laid once its cargo flows.
    fn plan_loading(&mut self) {
        let line = self.rail.line.clone();
        let n = line.len();
        if n < 30 {
            return;
        }
        // The works: the freight yard's sidings branch off the line already.
        if !self.rail.loading.iter().any(|l| place_of(l.cargo) == Some(1)) && self.rail.demand.flows.iter().any(|f| f.cargo == Cargo::Goods) {
            if let Some(&first) = self.rail.sidings.first().filter(|_| self.rail.yard.is_some()) {
                if let Some(at) = line.iter().position(|&p| adjacent(p, first)) {
                    let tiles: Vec<(i32, i32)> = self.rail.sidings.iter().copied().take(5).collect();
                    self.rail.loading.push(Loading { cargo: Cargo::Goods as u8, at: at as u32, tiles });
                }
            }
        }
        let si = self.rail.station.and_then(|st| line.iter().position(|&p| p == st)).unwrap_or(n / 2);
        let flows = self.rail.demand.flows.clone();
        let lots = self.lot_tiles();
        for f in flows {
            let Some(place) = place_of(f.cargo as u8) else { continue };
            if place == 1 || self.rail.loading.iter().any(|l| place_of(l.cargo) == Some(place)) {
                continue;
            }
            let busy: Vec<usize> = self.rail.loading.iter().map(|l| l.at as usize).collect();
            let depot_at: Option<usize> = self.rail.depot_roads.first().and_then(|r| r.first()).and_then(|&p| line.iter().position(|&q| adjacent(p, q)));
            let mut order: Vec<(usize, i32)> = (6..n.saturating_sub(LOAD_LEN as usize + 6))
                .filter(|&i| i.abs_diff(si) >= 10)
                .filter(|&i| busy.iter().chain(depot_at.iter()).all(|&b| i.abs_diff(b) >= 12))
                .map(|i| (i, (line[i].0 - f.at.0).abs() + (line[i].1 - f.at.1).abs()))
                .filter(|&(_, d)| d <= SIDING_REACH)
                .collect();
            order.sort_by_key(|&(_, d)| d);
            for (i, _) in order {
                if let Some(mut roads) = self.parallel_roads(&line, i, LOAD_LEN, 1, Some(f.at), &lots, 1) {
                    let tiles = roads.remove(0);
                    self.rail.sidings.extend(tiles.iter().copied());
                    self.clear_props(&tiles);
                    self.rail.loading.push(Loading { cargo: f.cargo as u8, at: i as u32, tiles });
                    let text = match place {
                        0 => "a siding was laid to the farms: the harvest goes away by rail now",
                        _ => "a siding was laid to the port: container trains load beside the cranes",
                    };
                    self.push_story_t(crate::chronicle::Topic::Tech, 170 + place as i32, text);
                    self.heal_footprints();
                    break;
                }
            }
        }
    }

    /// Where a freight carrying `cargo` calls to load, as an arc along its
    /// route: the nose a tile past the siding's far end, so the wagons stand
    /// along it. `None` = no siding for that cargo.
    pub(crate) fn loading_stop(&self, cargo: u8, dir: u8) -> Option<f32> {
        self.loading_stop_for(&self.rail.layout, cargo, dir, 0.0)
    }

    /// B247: the same for a train whose last wagon is `tail` (line tiles)
    /// behind its engine: it draws up so the wagons stand along the siding
    /// (line indices `at` to `at + LOAD_LEN - 1`). A long freight (the bigger
    /// towns since D202 run longer ones) stopped with its engine at the
    /// siding's end, and on the down line its last wagon stood three tiles
    /// beyond the siding.
    pub(crate) fn loading_stop_for(&self, lay: &Layout, cargo: u8, dir: u8, tail: f32) -> Option<f32> {
        let place = place_of(cargo)?;
        let l = self.rail.loading.iter().find(|l| place_of(l.cargo) == Some(place))?;
        let at = l.at as f32;
        let last = at + (LOAD_LEN - 1) as f32;
        if dir == DOWN {
            Some(lay.down_arc_of((at - 1.0).min(last - tail)))
        } else {
            Some((at + LOAD_LEN as f32).max(at + tail))
        }
    }

    /// B188 stage 4: the passenger sets an hour keeps out on the line: as many
    /// as its headway needs over a run of the line, at least one. The small
    /// hours run a skeleton service, however big the city: the rest are
    /// stabled for cleaning (a full yard at night is what tells the hour on
    /// the railway; trains are always platform length, so the hour shows in
    /// how many run and how often).
    pub fn pax_sets_at(&self, hod: f64) -> usize {
        use crate::demand::{pax_headway, pax_per_hour, sets_needed, MAX_PAX_SETS};
        let pax_h = pax_per_hour(self.rail.demand.pop, hod, 0);
        let mut need = sets_needed(pax_headway(pax_h), self.line_run_secs(3.5), MAX_PAX_SETS).max(1);
        if (NIGHT.0..NIGHT.1).contains(&hod) {
            need = need.min(NIGHT_SETS);
        }
        need
    }

    /// The sets the hour does not need, which stand in the depot yard (unit
    /// indices). The hour's own demand (no platform crowd, so a set does not
    /// come and go with every arrival) sizes the service; the rest are stabled.
    /// The surplus are the last sets of each kind; one still out on the line
    /// finishes its run and then stands in the yard ([`Sim::yard_trains`]).
    pub fn stabled(&self) -> Vec<usize> {
        if self.rail.depot_roads.is_empty() || self.rail.line.len() <= 8 {
            return Vec::new();
        }
        use crate::demand::{freight_headway, sets_needed, MAX_FREIGHT_SETS};
        let need_p = self.pax_sets_at(self.hod());
        let need_f = if self.rail.demand.flows.is_empty() {
            1
        } else {
            sets_needed(freight_headway(self.rail.demand.tons()), self.line_run_secs(2.8), MAX_FREIGHT_SETS).max(1)
        };
        let mut out = Vec::new();
        for (pax, need) in [(true, need_p), (false, need_f)] {
            let idx: Vec<usize> = self.rail.fleet.units.iter().enumerate().filter(|(_, u)| u.pax == pax).map(|(i, _)| i).collect();
            let surplus = idx.len().saturating_sub(need);
            out.extend(idx.iter().rev().copied().take(surplus));
        }
        out
    }

    /// The trains standing still off the line, as movers for the renderer:
    /// the stabled sets on the depot roads (as many as there are roads), and a
    /// rake of wagons in each freight siding.
    pub fn yard_trains(&self) -> Vec<Mover> {
        let mut out = Vec::new();
        let now = self.time;
        let day = now / fleet::DAY;
        let running: Vec<u16> = self.rail.movers.iter().filter(|m| m.kind == MoverKind::Train).map(|m| m.stock.no).collect();
        let stabled: Vec<usize> = self.stabled().into_iter().filter(|&i| !running.contains(&self.rail.fleet.units[i].no)).collect();
        for (road, &ui) in self.rail.depot_roads.iter().zip(stabled.iter()) {
            let u = &self.rail.fleet.units[ui];
            let Some(sp) = fleet::spec(u.engine) else { continue };
            let steam = sp.power == fleet::Power::Steam;
            let multiple = sp.role == fleet::Role::Unit;
            let len = (road.len() as f32 - 1.0).max(1.0);
            let head = len - 0.4;
            // As many units as the road holds, the tail clear of the turnout.
            let fit = (((head - 0.6 - UNIT_HALF) / UNIT_BACK).floor() as u8).clamp(1, 8);
            let mut stock = fleet::Stock { no: u.no, engine: u.engine, wear: u.wear_level(now), livery: u.livery, ..Default::default() };
            let (set, cars) = if u.pax {
                let platform = self.rail.station_build.as_ref().map_or(3, |s| s.kind.platform_len());
                let cars = pax_cars(platform, steam, multiple).min(fit);
                for i in 0..cars as usize {
                    stock.cars[i] = if steam && i == 0 { fleet::TENDER } else if multiple { u.engine } else { u.coach };
                }
                (if multiple { 1u8 } else { 0 }, cars)
            } else {
                let first = if steam { 1 } else { 0 };
                let cargo = self.rail.demand.flows.first().map_or(Cargo::Goods, |f| f.cargo);
                let wagon = fleet::wagon_for(cargo, u.built / fleet::DAY, Era::from_index(u.era_built))
                    .or_else(|| fleet::wagon_for(cargo, day, self.era()))
                    .unwrap_or(fleet::NONE);
                let cars = fit;
                for i in 0..cars as usize {
                    stock.cars[i] = if i < first { fleet::TENDER } else { wagon };
                }
                stock.cargo = cargo as u8;
                (2u8, cars)
            };
            let era_code = match sp.palette {
                0 => Era::Town as u8,
                1 => Era::City as u8,
                _ => Era::Metropolis as u8,
            };
            out.push(standing(road.clone(), head, cars, set, train_look(era_code, u.livery), stock));
        }
        // The sidings' rakes: today's wagons for that cargo, no engine.
        for l in &self.rail.loading {
            if place_of(l.cargo) == Some(1) {
                continue; // the freight yard keeps its own parked wagons (B58)
            }
            let cargo = match l.cargo {
                x if x == Cargo::Grain as u8 => Cargo::Grain,
                x if x == Cargo::Chilled as u8 => Cargo::Chilled,
                _ => Cargo::Containers,
            };
            let Some(wagon) = fleet::wagon_for(cargo, day, self.era()) else { continue };
            let len = (l.tiles.len() as f32 - 1.0).max(1.0);
            let head = len - 0.4;
            let cars = (((head - 0.6 - UNIT_HALF) / UNIT_BACK).floor() as u8).clamp(1, 3);
            let mut stock = fleet::Stock { no: 0xFFFF, engine: wagon, cargo: cargo as u8, ..Default::default() };
            for i in 0..cars as usize {
                stock.cars[i] = wagon;
            }
            out.push(standing(l.tiles.clone(), head, cars, 2, train_look(Era::City as u8, 0), stock));
        }
        out
    }

    /// B188 stage 4: a down train's stop at the far platform, as an arc along
    /// the down route, for a train of `cars` trailing units (`None` without a
    /// station).
    pub(crate) fn down_stop(&self, cars: u8) -> Option<f32> {
        let si = self.rail.station.and_then(|st| self.rail.line.iter().position(|&p| p == st))? as f32;
        let half = self.rail.station_build.as_ref().map(|b| b.kind.platform_len() as f32 / 2.0).unwrap_or(1.0).floor();
        let k = self.rail.layout.down_arc_of(si);
        let units = cars as f32 + 1.0;
        Some((k - half - 0.5 + units * UNIT_BACK - UNIT_HALF).max(k + half).max(2.5))
    }
}

/// A set standing still on a dead-end track, nose at `head` along it.
fn standing(route: Vec<(i32, i32)>, head: f32, cars: u8, set: u8, mode: u8, stock: fleet::Stock) -> Mover {
    Mover {
        kind: MoverKind::Train,
        route,
        travelled: head,
        speed: 0.0,
        shuttle: false,
        back: false,
        cars,
        lift: 0,
        // Standing (not moving: no smoke, no motion blur), doors shut.
        dwell: 0.01,
        cooldown: 0.0,
        set,
        line: YARD,
        mode,
        phase: 0.0,
        turn: 0,
        stock,
    }
}
