//! B262 (D215): what may be built or moored in water, and how much of the water
//! it may take.
//!
//! One rule, measured from the channel across the flow (not the river's
//! nominal width, which the ragged banks and bends do not keep):
//!
//! * What projects from a bank (a pier, a pile deck) takes at most a quarter of
//!   the width.
//! * Structures plus moored hulls leave a continuous open channel along the
//!   whole river, at least half the width and never narrower than two beams of
//!   the widest boat that uses it ([`open_need`]).
//! * A **stream** (under [`STREAM_MAX`] tiles across) gets no works at all and
//!   only rowing boats; a **navigable river** gets a bankside wharf (quay on the
//!   bank, hulls alongside, parallel to the flow); a **wide river** (from
//!   [`WIDE_MIN`]) also gets short piers. Lakes and the sea keep piers, ferries
//!   and fishing harbours as before.
//!
//! Everything here is derived from the map and the saved structures, so an old
//! save heals on load ([`Sim::heal_waterworks`]) with no save-version change.

use crate::transit::Harbour;
use crate::Sim;
use map::WaterKind;
use std::collections::HashSet;

/// Narrower than this (tiles across the flow) is a stream.
pub const STREAM_MAX: f32 = 4.0;
/// From this width a river takes piers and a ferry that can turn.
pub const WIDE_MIN: f32 = 8.0;
/// A ferry needs this much water to turn round in.
pub const FERRY_MIN: f32 = 10.0;

/// A boat's beam in tiles, by the small-craft index of `render::boats::SMALL`.
pub fn beam_of(small: u8) -> f32 {
    match small {
        12 | 10 => 0.95,
        11 => 0.7,
        5 => 0.55,
        3 | 4 | 6 | 7 => 0.5,
        0 | 1 | 2 | 8 => 0.4,
        9 => 0.3,
        _ => 0.5,
    }
}

/// The widest beam of any boat that may use a river `w` tiles across: a stream
/// takes rowing boats, kayaks and dinghies only; anything wider takes barges.
pub fn widest_beam(w: f32) -> f32 {
    if w < STREAM_MAX {
        0.4
    } else {
        0.95
    }
}

/// The open channel (tiles) that must stay free across a river `w` wide.
pub fn open_need(w: f32) -> f32 {
    (w * 0.5).max(2.0 * widest_beam(w)).min(w)
}

/// May a boat of this small-craft index sail a river `w` tiles across?
pub fn river_boat_ok(small: u8, w: f32) -> bool {
    if w < STREAM_MAX {
        return matches!(small, 1 | 2 | 9);
    }
    2.0 * beam_of(small) <= open_need(w) + 1e-3
}

const DIRS8: [(i32, i32); 8] = [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (-1, -1), (1, -1), (-1, 1)];

impl Sim {
    /// Contiguous water through `(x, y)` along `(dx, dy)` (both ways), in tiles,
    /// not counting `blocked` tiles. A diagonal step is `sqrt 2` long.
    fn water_run(&self, x: i32, y: i32, d: (i32, i32), blocked: &HashSet<(i32, i32)>) -> f32 {
        let ok = |tx: i32, ty: i32| self.map.in_bounds(tx, ty) && self.map.at(tx, ty).is_water() && !blocked.contains(&(tx, ty));
        if !ok(x, y) {
            return 0.0;
        }
        let mut n = 1;
        for sgn in [1i32, -1] {
            for k in 1..48 {
                if !ok(x + d.0 * sgn * k, y + d.1 * sgn * k) {
                    break;
                }
                n += 1;
            }
        }
        n as f32 * if d.0 != 0 && d.1 != 0 { std::f32::consts::SQRT_2 } else { 1.0 }
    }

    /// The channel's width across the flow at a water tile, in tiles (the least
    /// of the four straight runs through it; a diagonal river is measured on
    /// its own diagonal). 0 on land.
    pub fn water_width(&self, x: i32, y: i32) -> f32 {
        self.water_width_dir(x, y).0
    }

    fn water_width_dir(&self, x: i32, y: i32) -> (f32, (i32, i32)) {
        let none = HashSet::new();
        let mut best = (f32::MAX, (1, 0));
        for d in [(1, 0), (0, 1), (1, 1), (1, -1)] {
            let r = self.water_run(x, y, d, &none);
            if r < best.0 - 1e-4 {
                best = (r, d);
            }
        }
        if best.0 == f32::MAX {
            (0.0, (1, 0))
        } else {
            best
        }
    }

    /// Every water tile something stands in or lies in: piers, hulls alongside,
    /// jetty decks and their berths (a berth holds a hull), the marina pontoon.
    pub fn waterworks_blocked(&self) -> HashSet<(i32, i32)> {
        let mut out = HashSet::new();
        if let Some(h) = &self.rail.harbour {
            Self::harbour_water(h, &mut out);
        }
        for j in &self.rail.isles.jetties {
            out.extend(j.deck.iter().copied());
            out.extend(j.berths());
        }
        if let Some(z) = self.rail.marina {
            for y in z.y..z.y + z.h {
                for x in z.x..z.x + z.w {
                    out.insert((x, y));
                }
            }
        }
        out.retain(|&(x, y)| self.map.in_bounds(x, y) && self.map.at(x, y).is_water());
        out
    }

    fn harbour_water(h: &Harbour, out: &mut HashSet<(i32, i32)>) {
        out.extend(h.piers.iter().flatten().copied());
        out.extend(h.moored.iter().copied());
    }

    /// Does the open channel stay continuous with these tiles blocked? Checked
    /// on the river tiles round the blocked ones: every river tile that is not
    /// within two tiles of a block must still be joined to every other that was
    /// joined to it before, through tiles whose free cross-section is at least
    /// [`open_need`]. `Err` names the first break.
    pub fn channel_ok(&self, blocked: &HashSet<(i32, i32)>) -> Result<(), String> {
        let is_river = |x: i32, y: i32| self.map.in_bounds(x, y) && self.map.at(x, y).is_water() && self.map.water_kind(x, y) == WaterKind::River;
        let mut touch: Vec<(i32, i32)> = blocked
            .iter()
            .copied()
            .filter(|&(x, y)| DIRS8.iter().any(|&(dx, dy)| is_river(x + dx, y + dy)) || is_river(x, y))
            .collect();
        if touch.is_empty() {
            return Ok(());
        }
        touch.sort_unstable();
        let (mut x0, mut y0, mut x1, mut y1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
        for &(x, y) in &touch {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
        }
        let pad = 12;
        let (x0, y0) = ((x0 - pad).max(0), (y0 - pad).max(0));
        let (x1, y1) = ((x1 + pad).min(self.map.w - 1), (y1 + pad).min(self.map.h - 1));
        let (bw, bh) = ((x1 - x0 + 1) as usize, (y1 - y0 + 1) as usize);
        let idx = |x: i32, y: i32| (y - y0) as usize * bw + (x - x0) as usize;
        let inside = |x: i32, y: i32| x >= x0 && x <= x1 && y >= y0 && y <= y1;
        let mut base = vec![false; bw * bh];
        let mut good = vec![false; bw * bh];
        let mut far = vec![false; bw * bh];
        for y in y0..=y1 {
            for x in x0..=x1 {
                if !is_river(x, y) {
                    continue;
                }
                let (w, d) = self.water_width_dir(x, y);
                let need = open_need(w);
                base[idx(x, y)] = true;
                if !blocked.contains(&(x, y)) {
                    good[idx(x, y)] = self.water_run(x, y, d, blocked) >= need - 1e-3;
                    far[idx(x, y)] = !(-2..=2).any(|dy| (-2..=2).any(|dx| blocked.contains(&(x + dx, y + dy))));
                }
            }
        }
        let comps = |on: &[bool]| -> Vec<u32> {
            let mut c = vec![0u32; bw * bh];
            let mut next = 0u32;
            for y in y0..=y1 {
                for x in x0..=x1 {
                    if !on[idx(x, y)] || c[idx(x, y)] != 0 {
                        continue;
                    }
                    next += 1;
                    c[idx(x, y)] = next;
                    let mut st = vec![(x, y)];
                    while let Some((cx, cy)) = st.pop() {
                        for (dx, dy) in DIRS8 {
                            let (nx, ny) = (cx + dx, cy + dy);
                            if inside(nx, ny) && on[idx(nx, ny)] && c[idx(nx, ny)] == 0 {
                                c[idx(nx, ny)] = next;
                                st.push((nx, ny));
                            }
                        }
                    }
                }
            }
            c
        };
        let cb = comps(&base);
        let cg = comps(&good);
        let mut first: std::collections::BTreeMap<u32, (u32, (i32, i32))> = Default::default();
        for y in y0..=y1 {
            for x in x0..=x1 {
                if !far[idx(x, y)] {
                    continue;
                }
                let (b, g) = (cb[idx(x, y)], cg[idx(x, y)]);
                if g == 0 {
                    return Err(format!("river tile {x},{y} is pinched shut ({:.1} across)", self.water_width(x, y)));
                }
                match first.get(&b) {
                    None => {
                        first.insert(b, (g, (x, y)));
                    }
                    Some(&(g0, at)) if g0 != g => {
                        return Err(format!("the channel is cut between {at:?} and {:?}", (x, y)));
                    }
                    _ => {}
                }
            }
        }
        Ok(())
    }

    /// The whole picture's channel check, and every deck's land end: the list
    /// of faults (empty is a pass).
    pub fn waterworks_faults(&self) -> Vec<String> {
        let mut out = Vec::new();
        let blocked = self.waterworks_blocked();
        if let Err(e) = self.channel_ok(&blocked) {
            out.push(e);
        }
        let land = |x: i32, y: i32| self.map.in_bounds(x, y) && !self.map.at(x, y).is_water();
        let deck_ok = |deck: &[(i32, i32)], what: &str, out: &mut Vec<String>| {
            let Some(&(x, y)) = deck.first() else { return };
            if ![(1, 0), (-1, 0), (0, 1), (0, -1)].iter().any(|&(dx, dy)| land(x + dx, y + dy)) {
                out.push(format!("{what} at {x},{y} touches no land"));
            }
        };
        let mut decks: Vec<HashSet<(i32, i32)>> = Vec::new();
        if let Some(h) = &self.rail.harbour {
            for p in &h.piers {
                deck_ok(p, "a pier", &mut out);
                decks.push(p.iter().copied().collect());
            }
            for &(x, y) in &h.moored {
                if !self.map.in_bounds(x, y) || !self.map.at(x, y).is_water() {
                    out.push(format!("a hull at {x},{y} lies on land"));
                }
                if h.piers.iter().flatten().any(|&p| p == (x, y)) {
                    out.push(format!("a hull at {x},{y} lies on a deck"));
                }
            }
            if !h.ferry.is_empty() {
                let w = h.ferry.iter().map(|&(x, y)| self.water_width(x, y)).fold(f32::MAX, f32::min);
                if h.ferry.iter().any(|&(x, y)| self.map.water_kind(x, y) == WaterKind::River) && w < FERRY_MIN {
                    out.push(format!("a ferry on a river only {w:.1} across"));
                }
            }
        }
        for j in &self.rail.isles.jetties {
            deck_ok(&j.deck, "a jetty", &mut out);
        }
        let _ = decks;
        out
    }

    /// Would this harbour keep the rule? A river harbour needs a navigable
    /// channel, piers of at most a quarter of the width, a ferry only where it
    /// can turn, and the open channel kept. Sea and lake harbours are not river
    /// works and pass.
    pub(crate) fn harbour_fits(&self, h: &Harbour) -> bool {
        let wet: Vec<(i32, i32)> = h.water_tiles().into_iter().chain(h.piers.iter().flatten().copied()).chain(h.moored.iter().copied()).collect();
        let river = |&(x, y): &(i32, i32)| self.map.in_bounds(x, y) && self.map.at(x, y).is_water() && self.map.water_kind(x, y) == WaterKind::River;
        if !wet.iter().any(river) {
            return true;
        }
        let w = h.water_tiles().iter().filter(|p| river(p)).map(|&(x, y)| self.water_width(x, y)).fold(f32::MAX, f32::min);
        if w < STREAM_MAX {
            return false;
        }
        let quarter = (w / 4.0).floor() as usize;
        for p in &h.piers {
            if p.len() > quarter {
                return false;
            }
        }
        if !h.ferry.is_empty() && w < FERRY_MIN {
            return false;
        }
        let mut blocked = HashSet::new();
        Self::harbour_water(h, &mut blocked);
        self.channel_ok(&blocked).is_ok()
    }

    /// Rebuild what an older save drew across a river: a harbour that breaks the
    /// rule is taken down (the planner sites it afresh by the new rule), a marina
    /// in a river likewise. Derived from the map, nothing saved.
    pub fn heal_waterworks(&mut self) {
        if let Some(h) = self.rail.harbour.clone() {
            if !self.harbour_fits(&h) {
                self.rail.harbour = None;
                self.rail.harbour_tried = 0.0;
                self.rail.movers.retain(|m| !(m.line == 0 && m.kind == crate::rail::MoverKind::Ferry));
                self.events.push(crate::Event {
                    time: self.time,
                    text: "the river is cleared: a wharf that shut the channel is pulled down".into(),
                });
            }
        }
        if let Some(z) = self.rail.marina {
            let in_river = (z.y..z.y + z.h).any(|y| (z.x..z.x + z.w).any(|x| self.map.water_kind(x, y) == WaterKind::River));
            if in_river {
                self.rail.marina = None;
            }
        }
    }
}

// ---------------------------------------------------------------- hulls (B262 item 5)

/// A drawn hull's size in tiles: half its length, half its beam, how far its
/// wake trails behind the stern and how wide that wake spreads at its end.
/// Derived from `render::boats` (`dims`, `wake`): the sprite grid is in screen
/// pixels, 32 px to a tile along either axis of the tile grid.
#[derive(Clone, Copy, Debug)]
pub struct HullDims {
    pub half: f32,
    pub beam: f32,
    pub wake: f32,
    pub wake_half: f32,
}

/// (length px, half-width px) of the small craft, in `render::boats::SMALL`
/// order, the two ferries, the two ships.
const SMALL_PX: [(f32, f32); 15] = [
    (14.0, 4.0),
    (13.0, 6.0),
    (12.0, 4.0),
    (14.0, 5.0),
    (22.0, 6.0),
    (26.0, 6.0),
    (20.0, 5.0),
    (16.0, 4.0),
    (14.0, 4.0),
    (16.0, 4.0),
    (20.0, 6.0),
    (18.0, 5.0),
    (34.0, 5.0),
    // B215: the pilot launch and the dredger.
    (16.0, 4.0),
    (30.0, 6.0),
];

pub fn hull_dims(kind: crate::rail::MoverKind, set: u8) -> HullDims {
    use crate::rail::MoverKind;
    let k = (set & 31) as usize;
    let ((len, hw), power) = match kind {
        MoverKind::Ferry => (if k % 2 == 0 { (34.0, 6.0) } else { (36.0, 7.0) }, 1.2f32),
        MoverKind::Ship => (if k % 2 == 0 { (54.0, 8.0) } else { (44.0, 6.0) }, 1.2),
        _ => (
            SMALL_PX[k % SMALL_PX.len()],
            match k % SMALL_PX.len() {
                1 | 9 => 0.5,
                10 => 0.35,
                3 | 4 | 2 => 0.7,
                8 => 1.4,
                11 => 1.2,
                _ => 1.0,
            },
        ),
    };
    let n = (5.0 + len * 0.2).min(11.0);
    let step = 1.5 * power.max(0.6);
    HullDims {
        half: len * 0.5 / 32.0,
        beam: hw / 32.0,
        wake: (n * step + 2.0) / 32.0,
        wake_half: (0.8 + n * 0.5 * power + 1.0) / 32.0,
    }
}

/// The points that stand for a hull and its wake: the outline of the hull, the
/// bow wave, and the wake's two arms to their ends. `dir` need not be unit.
pub fn hull_points(d: &HullDims, pos: (f32, f32), dir: (f32, f32), wake: bool) -> Vec<(f32, f32)> {
    let n = (dir.0 * dir.0 + dir.1 * dir.1).sqrt().max(1e-3);
    let (hx, hy) = (dir.0 / n, dir.1 / n);
    let (px, py) = (-hy, hx);
    let mut out = Vec::with_capacity(20);
    let at = |along: f32, across: f32| (pos.0 + hx * along + px * across, pos.1 + hy * along + py * across);
    for a in [-1.0f32, -0.5, 0.0, 0.5, 1.0] {
        for s in [-1.0f32, 0.0, 1.0] {
            out.push(at(d.half * a, d.beam * s));
        }
    }
    if !wake {
        return out;
    }
    // The bow wave, then the wake as it opens.
    out.push(at(d.half, d.beam + 0.2));
    out.push(at(d.half, -d.beam - 0.2));
    for f in [0.5f32, 1.0] {
        for s in [-1.0f32, 1.0] {
            out.push(at(-d.half - d.wake * f, d.wake_half * f * s));
        }
    }
    out
}

/// Are the hull and its wake wholly over water tiles?
pub fn hull_wet(map: &map::TileMap, d: &HullDims, pos: (f32, f32), dir: (f32, f32), wake: bool) -> bool {
    hull_points(d, pos, dir, wake).iter().all(|&(x, y)| {
        let (tx, ty) = (x.floor() as i32, y.floor() as i32);
        map.in_bounds(tx, ty) && map.at(tx, ty).is_water()
    })
}

impl Sim {
    /// Every boat whose drawn hull or wake is over land right now:
    /// (mover index, a point on land).
    pub fn hull_violations(&self) -> Vec<(usize, (f32, f32))> {
        let mut out = Vec::new();
        for (i, m) in self.rail.movers.iter().enumerate() {
            if !matches!(m.kind, crate::rail::MoverKind::Boat | crate::rail::MoverKind::Ferry | crate::rail::MoverKind::Ship) {
                continue;
            }
            // B215: the heading a boat is drawn with (arcs, tacks).
            let (pos, dir) = (m.boat_pose().0, self.boat_heading(m));
            let d = hull_dims(m.kind, m.set);
            if let Some(&p) = hull_points(&d, pos, dir, m.lift == 0 && m.dwell <= 0.0).iter().find(|&&(x, y)| {
                let (tx, ty) = (x.floor() as i32, y.floor() as i32);
                !(self.map.in_bounds(tx, ty) && self.map.at(tx, ty).is_water())
            }) {
                out.push((i, p));
            }
        }
        out
    }

    /// Would this mover's whole route, both ways, keep its hull and wake on
    /// water (at its current lane offset)?
    pub fn route_hull_ok(&self, m: &crate::rail::Mover) -> bool {
        let d = hull_dims(m.kind, m.set);
        let len = m.route_len();
        let span = if m.shuttle { len * 2.0 } else { len };
        let mut t = 0.0f32;
        while t <= span {
            let (pos, dir) = (m.boat_pose_at(t, m.cooldown).0, m.boat_heading_at(t));
            // A service boat tied up at a jetty (line > 0) has no wake there;
            // every other boat is drawn with its wake wherever it stands.
            let at_end = m.line > 0 && (t.min(span - t).min((t - len).abs()) < 0.5 || t < 0.5);
            if !hull_wet(&self.map, &d, pos, dir, !at_end) {
                return false;
            }
            t += 0.25;
        }
        true
    }
}
