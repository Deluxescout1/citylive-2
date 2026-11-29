//! Sidewalks and crossings (B98/D94).
//!
//! In the cart era a villager may walk the street. Once there are cars, a
//! person stays on the pavement (the kerb band the renderer paints along every
//! street edge, see `render::terrain::draw_street_edges`), on a footpath, in a
//! plaza or a park, and crosses a carriageway only at a **crossing**: a
//! junction tile, or the mouth tile beside a junction where the renderer draws
//! the zebra.
//!
//! Everything here is geometry on the tile map; nothing is stored, so a save
//! needs no new field and an old save behaves the same way.

use map::TileMap;

/// The narrowest kerb band the renderer paints, in tile units (5/32: a village
/// verge; a town pavement is 8/32). A figure inside it is never in the lane.
pub const BAND: f32 = 5.0 / 32.0;
/// The rounded pavement wedge at a corner between two open edges.
pub const WEDGE: f32 = 5.5 / 32.0;
/// How far from the tile edge a walker keeps (mid-pavement).
pub const KEEP: f32 = 0.5 * BAND;

const DIRS: [(i32, i32); 4] = [(0, -1), (1, 0), (0, 1), (-1, 0)];

#[inline]
fn lane(map: &TileMap, x: i32, y: i32) -> bool {
    map.in_bounds(x, y) && map.at(x, y).kind.is_lane()
}

/// How many of the four neighbours are lane tiles.
pub fn degree(map: &TileMap, x: i32, y: i32) -> u8 {
    DIRS.iter().filter(|(dx, dy)| lane(map, x + dx, y + dy)).count() as u8
}

/// Edge `e` (0 = v=0 / north, 1 = u=1 / east, 2 = v=1 / south, 3 = u=0 / west)
/// has a kerb when the tile across it is not a lane.
#[inline]
pub fn closed_edges(map: &TileMap, x: i32, y: i32) -> [bool; 4] {
    let mut c = [true; 4];
    for (e, (dx, dy)) in DIRS.iter().enumerate() {
        c[e] = !lane(map, x + dx, y + dy);
    }
    c
}

/// A crossing tile: a junction, or the mouth beside one (the zebra).
pub fn is_crossing(map: &TileMap, x: i32, y: i32) -> bool {
    let d = degree(map, x, y);
    if d >= 3 {
        return true;
    }
    if d < 2 {
        return false;
    }
    DIRS.iter()
        .any(|(dx, dy)| lane(map, x + dx, y + dy) && degree(map, x + dx, y + dy) >= 3)
}

#[inline]
fn corner_dist(c: usize, u: f32, v: f32) -> f32 {
    let (cu, cv) = match c {
        0 => (u, v),
        1 => (1.0 - u, v),
        2 => (1.0 - u, 1.0 - v),
        _ => (u, 1.0 - v),
    };
    (cu * cu + cv * cv).sqrt()
}

/// Is the point (tile coordinates) on the carriageway: inside a lane tile, away
/// from every kerb band and every rounded corner wedge?
pub fn on_carriageway(map: &TileMap, px: f32, py: f32) -> bool {
    let (tx, ty) = (px.floor() as i32, py.floor() as i32);
    if !lane(map, tx, ty) {
        return false;
    }
    let (u, v) = (px - tx as f32, py - ty as f32);
    let closed = closed_edges(map, tx, ty);
    let dist = [v, 1.0 - u, 1.0 - v, u];
    for e in 0..4 {
        if closed[e] && dist[e] < BAND {
            return false;
        }
    }
    // A corner between two open edges is a pavement wedge.
    for c in 0..4 {
        if !closed[(c + 3) % 4] && !closed[c] && corner_dist(c, u, v) < WEDGE {
            return false;
        }
    }
    // A tile open on all four edges is a pure crossing: the pavements mitre
    // round its corners, so the corner squares are pavement, not road.
    if !closed.iter().any(|&c| c) {
        for c in 0..4 {
            if corner_dist(c, u, v) < BAND {
                return false;
            }
        }
    }
    true
}

/// Does a person's box (0.1 either side of them) reach more than 0.05 into the
/// carriageway: they are out on it, or stepping out past the kerb. A walker in
/// the middle of the pavement band reaches only 0.02 of a tile: not their
/// street, not in the way.
pub fn box_reaches_road(map: &TileMap, px: f32, py: f32) -> bool {
    if on_carriageway(map, px, py) {
        return true;
    }
    let (tx, ty) = (px.floor() as i32, py.floor() as i32);
    let (u, v) = (px - tx as f32, py - ty as f32);
    let closed = closed_edges(map, tx, ty);
    let dist = [v, 1.0 - u, 1.0 - v, u];
    for e in 0..4 {
        if closed[e] && dist[e] + 0.1 > BAND + 0.05 {
            return true;
        }
    }
    false
}

/// A walker on a carriageway outside a crossing: the thing the brief forbids.
pub fn jaywalking(map: &TileMap, px: f32, py: f32) -> bool {
    on_carriageway(map, px, py) && !is_crossing(map, px.floor() as i32, py.floor() as i32)
}

/// The nearest point on the pavement from a point on the carriageway: the
/// closest kerb band or corner wedge of the same tile.
pub fn to_kerb(map: &TileMap, px: f32, py: f32) -> (f32, f32) {
    if !on_carriageway(map, px, py) {
        return (px, py);
    }
    let (tx, ty) = (px.floor() as i32, py.floor() as i32);
    let (u, v) = (px - tx as f32, py - ty as f32);
    let closed = closed_edges(map, tx, ty);
    let dist = [v, 1.0 - u, 1.0 - v, u];
    let mut edge: Option<(f32, usize)> = None;
    for e in 0..4 {
        if closed[e] && edge.map_or(true, |(d, _)| dist[e] < d) {
            edge = Some((dist[e], e));
        }
    }
    let mut corner: Option<(f32, usize)> = None;
    for c in 0..4 {
        if closed[(c + 3) % 4] || closed[c] {
            continue;
        }
        let d = corner_dist(c, u, v);
        if corner.map_or(true, |(bd, _)| d < bd) {
            corner = Some((d, c));
        }
    }
    // The corner, when it is nearer than any kerb (or there is no kerb).
    if let Some((cd, c)) = corner {
        if edge.map_or(true, |(ed, _)| cd < ed + 0.18) {
            let k = KEEP * 1.4;
            let (cx, cy) = match c {
                0 => (k, k),
                1 => (1.0 - k, k),
                2 => (1.0 - k, 1.0 - k),
                _ => (k, 1.0 - k),
            };
            return (tx as f32 + cx, ty as f32 + cy);
        }
    }
    let Some((_, e)) = edge else { return (px, py) };
    let (mut nu, mut nv) = (u, v);
    match e {
        0 => nv = KEEP,
        1 => nu = 1.0 - KEEP,
        2 => nv = 1.0 - KEEP,
        _ => nu = KEEP,
    }
    (tx as f32 + nu, ty as f32 + nv)
}

/// A pavement route: the path's tile list plus, for each vertex, the offset
/// that moves a walker from the carriageway centre line onto the pavement.
#[derive(Clone, Debug, Default)]
pub struct SideRoute {
    pub tiles: Vec<(i32, i32)>,
    pub off: Vec<(f32, f32)>,
}

fn unit(a: (i32, i32), b: (i32, i32)) -> (f32, f32) {
    let (dx, dy) = ((b.0 - a.0) as f32, (b.1 - a.1) as f32);
    let n = (dx * dx + dy * dy).sqrt();
    if n < 1e-4 {
        (0.0, 0.0)
    } else {
        (dx / n, dy / n)
    }
}

fn normal(d: (f32, f32)) -> (f32, f32) {
    (-d.1, d.0)
}

fn side_of(v: (f32, f32), n: (f32, f32)) -> i8 {
    let d = v.0 * n.0 + v.1 * n.1;
    if d > 0.5 {
        1
    } else if d < -0.5 {
        -1
    } else {
        0
    }
}

/// Build the pavement version of a path, or `None` when the walk cannot be
/// made without stepping across a carriageway away from a crossing.
pub fn side_route(map: &TileMap, path: &[(i32, i32)]) -> Option<SideRoute> {
    side_route_with(map, path, false)
}

/// The same for a resident's trip (B120b): the step between a street and the
/// open ground (a doorstep, a path out of a cul-de-sac) is the walker leaving
/// the pavement for good, not crossing the carriageway, and the corner
/// geometry there rejected routes that were fine; a short street between two
/// open stretches with no crossing keeps one side for the whole run. The view's
/// kerb courtesy still stands a walker still if a step strays onto the road.
pub fn side_route_trip(map: &TileMap, path: &[(i32, i32)]) -> Option<SideRoute> {
    side_route_with(map, path, true)
}

fn side_route_with(map: &TileMap, path: &[(i32, i32)], relaxed: bool) -> Option<SideRoute> {
    let n = path.len();
    if n < 2 {
        return None;
    }
    let is_lane: Vec<bool> = path.iter().map(|&(x, y)| lane(map, x, y)).collect();
    // The side (+1 right of travel, -1 left) at every lane vertex.
    let mut side = vec![0i8; n];
    let mut k = 0;
    while k < n {
        if !is_lane[k] {
            k += 1;
            continue;
        }
        let s = k;
        let mut e = k;
        while e + 1 < n && is_lane[e + 1] {
            e += 1;
        }
        let first_dir = if e > s {
            unit(path[s], path[s + 1])
        } else if s > 0 {
            unit(path[s - 1], path[s])
        } else {
            (1.0, 0.0)
        };
        let last_dir = if e > s { unit(path[e - 1], path[e]) } else { first_dir };
        // Which side the street is entered from, and which side it is left to.
        let enter = if s > 0 { side_of(unit(path[s], path[s - 1]), normal(first_dir)) } else { 0 };
        let leave = if e + 1 < n { side_of(unit(path[e], path[e + 1]), normal(last_dir)) } else { 0 };
        let start = if enter != 0 {
            enter
        } else if leave != 0 {
            leave
        } else {
            1
        };
        let mut start = start;
        let end = if leave != 0 { leave } else { start };
        // The side flips once, between two crossing tiles, if the exit is on
        // the other side from the entry.
        let mut switch_at: Option<usize> = None;
        if end != start {
            for i in ((s + 1)..=e).rev() {
                if is_crossing(map, path[i - 1].0, path[i - 1].1) && is_crossing(map, path[i].0, path[i].1) {
                    switch_at = Some(i);
                    break;
                }
            }
            if switch_at.is_none() {
                if !relaxed {
                    return None;
                }
                start = end;
            }
        }
        let mut sd = start;
        for i in s..=e {
            if Some(i) == switch_at {
                sd = end;
            }
            side[i] = sd;
        }
        k = e + 1;
    }
    // Vertex offsets: a mitred normal on the chosen side.
    let mut off = vec![(0.0f32, 0.0f32); n];
    for i in 0..n {
        if !is_lane[i] {
            continue;
        }
        let a = if i > 0 { unit(path[i - 1], path[i]) } else { unit(path[i], path[i + 1]) };
        let b = if i + 1 < n { unit(path[i], path[i + 1]) } else { a };
        let (na, nb) = (normal(a), normal(b));
        let dot = na.0 * nb.0 + na.1 * nb.1;
        let m = if dot > -0.5 {
            let k = 1.0 / (1.0 + dot);
            ((na.0 + nb.0) * k, (na.1 + nb.1) * k)
        } else {
            na
        };
        let l = (0.5 - KEEP) * side[i] as f32;
        off[i] = (m.0 * l, m.1 * l);
        // B252 stage D: on the inside of a bend the pavement is only the
        // rounded wedge in the corner between the two open edges; the mitred
        // point (0.87, 0.87 of the tile) lay on the road there, and every
        // walk turning a corner on its inner kerb was refused (seed 8: most of
        // the routes to the central park with no pavement side). Pull it into
        // the wedge.
        let (x, y) = path[i];
        let straight = (lane(map, x - 1, y) && lane(map, x + 1, y)) || (lane(map, x, y - 1) && lane(map, x, y + 1));
        // (`SideRoute::at` scales an offset by 0.88 to 1.12 across the
        // pavement: 0.44 keeps the near edge inside the wedge and the far edge
        // inside the tile; at 0.47 the far edge left the tile and a walker
        // rounding the corner stepped against its facing.)
        let inner = |k: f32| on_carriageway(map, x as f32 + 0.5 + off[i].0 * k, y as f32 + 0.5 + off[i].1 * k);
        if degree(map, x, y) == 2 && !straight && (inner(0.88) || inner(1.0)) {
            // The inner corner: towards the bend's two open edges. (At the
            // first or last vertex of a run the offset points along one axis
            // only; it still belongs in that corner when it points into it.)
            let ox = if lane(map, x + 1, y) { 1.0 } else { -1.0 };
            let oy = if lane(map, x, y + 1) { 1.0 } else { -1.0 };
            if off[i].0 * ox >= 0.0 && off[i].1 * oy >= 0.0 {
                let c = 0.44;
                off[i] = (c * ox, c * oy);
            }
        }
    }
    let r = SideRoute { tiles: path.to_vec(), off };
    // Verify: sample the route, and reject it if any sample is jaywalking.
    for i in 0..n - 1 {
        if relaxed && is_lane[i] != is_lane[i + 1] && {
            // The lane end of the step: never a junction or a crossing.
            let (lx, ly) = if is_lane[i] { path[i] } else { path[i + 1] };
            degree(map, lx, ly) <= 2 && !is_crossing(map, lx, ly)
        } {
            continue;
        }
        for q in 0..8 {
            let (x, y) = r.at((i as f32 + q as f32 / 8.0) / (n - 1) as f32, if q % 2 == 0 { 0.0 } else { 1.0 });
            if jaywalking(map, x, y) {
                return None;
            }
        }
    }
    Some(r)
}

impl SideRoute {
    /// B179: the same walk with every step a tile long (see
    /// `people::densify`): a long step's tiles are filled in on the line between
    /// its ends, the pavement offset eased across them.
    pub fn densified(self) -> SideRoute {
        let n = self.tiles.len();
        if n < 2 || self.tiles.windows(2).all(|w| (w[1].0 - w[0].0).abs() + (w[1].1 - w[0].1).abs() <= 1) {
            return self;
        }
        let mut tiles = Vec::with_capacity(n + 8);
        let mut off = Vec::with_capacity(n + 8);
        tiles.push(self.tiles[0]);
        off.push(self.off[0]);
        for k in 1..n {
            let (a, b) = (self.tiles[k - 1], self.tiles[k]);
            let (oa, ob) = (self.off[k - 1], self.off[k]);
            let steps = crate::people::steps_between(a, b);
            let m = (steps.len() - 1).max(1) as f32;
            for (q, &t) in steps.iter().enumerate().skip(1) {
                let f = q as f32 / m;
                tiles.push(t);
                off.push((oa.0 + (ob.0 - oa.0) * f, oa.1 + (ob.1 - oa.1) * f));
            }
        }
        SideRoute { tiles, off }
    }

    /// B194: the way a body at `f` (0..1, walking forward) is moving, in the
    /// renderer's dir codes: the tile step plus the change of the pavement
    /// offset, the derivative of [`SideRoute::at`]. Where the offset swings
    /// across the pavement inside one tile step (a corner, a change of side)
    /// the body moves more sideways than along the tiles, and facing the tile
    /// step turned it side-on to its own walk (seeds 9 and 12, B194). None when
    /// the body is not moving there.
    pub fn heading(&self, f: f32, j: f32) -> Option<u8> {
        let k = 1.0 + (j - 0.5) * 0.24;
        let n = self.tiles.len();
        if n < 2 {
            return None;
        }
        let g = f.clamp(0.0, 1.0) * (n - 1) as f32;
        let i = (g as usize).min(n - 2);
        let (a, b) = (self.tiles[i], self.tiles[i + 1]);
        let (oa, ob) = (self.off[i], self.off[i + 1]);
        let dx = (b.0 - a.0) as f32 + (ob.0 - oa.0) * k;
        let dy = (b.1 - a.1) as f32 + (ob.1 - oa.1) * k;
        if dx.abs() + dy.abs() < 1e-4 {
            return None;
        }
        Some(if dx.abs() >= dy.abs() {
            if dx > 0.0 { 0 } else { 2 }
        } else if dy > 0.0 {
            1
        } else {
            3
        })
    }

    /// B247: how far (tiles, at most 1) a body at `f` is from the nearest place
    /// where its way changes (a corner, or the offset swinging to the other
    /// side of the street): the step's direction, tile step plus offset, is
    /// not the same on both sides of it. See `people::Gait::turn`.
    pub fn turn_dist(&self, f: f32, j: f32) -> f32 {
        let k = 1.0 + (j - 0.5) * 0.24;
        let n = self.tiles.len();
        if n < 3 {
            return 1.0;
        }
        let g = f.clamp(0.0, 1.0) * (n - 1) as f32;
        let i = (g as usize).min(n - 2);
        let seg = |s: usize| {
            let (a, b) = (self.tiles[s], self.tiles[s + 1]);
            let (oa, ob) = (self.off[s], self.off[s + 1]);
            ((b.0 - a.0) as f32 + (ob.0 - oa.0) * k, (b.1 - a.1) as f32 + (ob.1 - oa.1) * k)
        };
        let same = |p: (f32, f32), q: (f32, f32)| (p.0 - q.0).abs() + (p.1 - q.1).abs() < 1e-3;
        let mut d = 1.0f32;
        if i > 0 && !same(seg(i - 1), seg(i)) {
            d = d.min(g - i as f32);
        }
        if i + 2 < n && !same(seg(i + 1), seg(i)) {
            d = d.min(i as f32 + 1.0 - g);
        }
        d.max(0.0)
    }

    /// B252 stage D: the facing of a walker at `f` (0..1, `j` across the
    /// pavement) going the +f way: the step it actually takes, not the tile
    /// path's (a route that turns a bend and crosses at the junction beside it
    /// walks north while its tiles go west). Falls back to the tiles when the
    /// step is too small to say.
    pub fn dir_at(&self, f: f32, j: f32) -> u8 {
        let n = self.tiles.len();
        if n < 2 {
            return 0;
        }
        let e = 0.02 / (n - 1) as f32;
        let (f0, f1) = if f + e <= 1.0 { (f, f + e) } else { (f - e, f) };
        let (a, b) = (self.at(f0, j), self.at(f1, j));
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        if dx.abs() + dy.abs() < 1e-4 {
            return crate::people::dir_along_tiles(&self.tiles, f);
        }
        if dx.abs() >= dy.abs() {
            if dx > 0.0 { 0 } else { 2 }
        } else if dy > 0.0 {
            1
        } else {
            3
        }
    }

    /// Position at `f` (0..1) along the route; `j` (0..1) spreads a crowd
    /// across the width of the pavement.
    pub fn at(&self, f: f32, j: f32) -> (f32, f32) {
        let k = 1.0 + (j - 0.5) * 0.24;
        let n = self.tiles.len();
        let g = f.clamp(0.0, 1.0) * (n - 1) as f32;
        let i = (g as usize).min(n - 2);
        let t = g - i as f32;
        let (a, b) = (self.tiles[i], self.tiles[i + 1]);
        let (oa, ob) = (self.off[i], self.off[i + 1]);
        (
            a.0 as f32 + (b.0 - a.0) as f32 * t + 0.5 + (oa.0 + (ob.0 - oa.0) * t) * k,
            a.1 as f32 + (b.1 - a.1) as f32 * t + 0.5 + (oa.1 + (ob.1 - oa.1) * t) * k,
        )
    }
}
