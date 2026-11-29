//! Street furniture art (B41/D63): painted lines, kerb-side edge lines, street
//! light poles, street-name blades and stop signs, traffic lights, bus stops,
//! and the crews that install them. 64-px art, drawn on the static layer once
//! installed; only the signal lamps and the crews animate.

use crate::framebuffer::{Framebuffer, Rect};
use crate::iso::Camera;
use crate::palette::{self, rgb};
use crate::tex;
use map::TileMap;

/// What the town has installed, in the form the renderer wants.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StreetLook {
    /// (x, y, 1 = dashes, 2 = double line)
    pub paint: Vec<(i32, i32, u8)>,
    /// (x, y) of lamp posts.
    pub lamps: Vec<(i32, i32)>,
    /// (x, y, 0 = name blade, 1 = stop sign)
    pub signs: Vec<(i32, i32, u8)>,
    /// (x, y) of traffic lights.
    pub lights: Vec<(i32, i32)>,
}

impl StreetLook {
    pub fn is_empty(&self) -> bool {
        self.paint.is_empty()
            && self.lamps.is_empty()
            && self.signs.is_empty()
            && self.lights.is_empty()
    }
}

const PAINT_WHITE: palette::Color = rgb(0xe8, 0xe4, 0xd4);
const POLE: palette::Color = rgb(0x3e, 0x42, 0x48);
const POLE_LIT: palette::Color = rgb(0x6a, 0x70, 0x78);
const SIGN_BLADE: palette::Color = rgb(0x3a, 0x6a, 0x48);
const STOP_RED: palette::Color = rgb(0xb8, 0x2a, 0x28);

/// The tile centre and the tile's two screen-space axes, for drawing along a
/// street (a tile is a diamond: the x axis runs down-right, the y down-left).
fn axes(cam: &Camera, map: &TileMap, x: i32, y: i32) -> ((f32, f32), (f32, f32), (f32, f32)) {
    let z = crate::iso::level_px(map.surface_level_at(x as f32 + 0.5, y as f32 + 0.5));
    let c = cam.project(x as f32 + 0.5, y as f32 + 0.5, z);
    let ax = cam.project(x as f32 + 1.5, y as f32 + 0.5, z);
    let ay = cam.project(x as f32 + 0.5, y as f32 + 1.5, z);
    let ux = (ax.0 - c.0, ax.1 - c.1);
    let uy = (ay.0 - c.0, ay.1 - c.1);
    (c, ux, uy)
}

/// B202: a street post's foot on screen: the tile point `map::posts` puts it
/// at, on the tile's own ground.
fn post_px(cam: &Camera, map: &TileMap, x: i32, y: i32, p: (f32, f32)) -> (f32, f32) {
    let z = crate::iso::level_px(map.surface_level_at(x as f32 + 0.5, y as f32 + 0.5));
    cam.project(p.0, p.1, z)
}

/// B123: a fire hydrant at the kerb (`map::posts::hydrant_foot`): a red
/// pillar with a cap and two outlets, about knee high.
pub fn draw_hydrant(fb: &mut Framebuffer, cam: &Camera, map: &TileMap, x: i32, y: i32) {
    let (fx, fy) = post_px(cam, map, x, y, map::posts::hydrant_foot(map, x, y));
    let (cx, cy) = (fx.round() as i32, fy.round() as i32);
    let h = crate::worldscale::pick(4, 7);
    let red = rgb(0xd0, 0x26, 0x20);
    let lit = rgb(0xf0, 0x5a, 0x40);
    let dark = rgb(0x7a, 0x14, 0x12);
    for dy in 0..h {
        fb.put(cx - 1, cy - dy, lit);
        fb.put(cx, cy - dy, red);
        fb.put(cx + 1, cy - dy, dark);
    }
    for dx in -2..=2 {
        fb.put(cx + dx, cy - h, red);
    }
    fb.put(cx, cy - h - 1, lit);
    fb.put(cx - 2, cy - h / 2 - 1, red);
    fb.put(cx + 2, cy - h / 2 - 1, dark);
}

/// Which way the street runs through this tile: true = along x.
fn runs_along_x(map: &TileMap, x: i32, y: i32) -> bool {
    map.at(x - 1, y).kind.is_lane() || map.at(x + 1, y).kind.is_lane()
}

/// The street's own geometry on one tile, in tile units (B159).
///
/// `u` runs along the street, `v` across it; a tile is one unit each way and the
/// carriageway lies inside `|v| < KERB`. A tile is a straight (two opposite
/// arms), a bend (two perpendicular arms), a dead end (one arm) or a junction
/// (three or four arms, which are bare).
struct Geom {
    along_x: bool,
    /// Arms that are lanes: +x, -x, +y, -y.
    arms: [bool; 4],
}

/// Half the paved width we paint inside; the kerb and its gutter are outside.
const KERB: f32 = 0.31;
/// The dash rhythm on a collector, in tiles: one period along the street, the
/// painted part first. It is phased off the absolute coordinate, so the same
/// street has one rhythm from end to end.
const DASH_PERIOD: f32 = 0.5;
const DASH_ON: f32 = 0.25;
/// Markings keep this far clear of a junction mouth (the stop bar and zebra live
/// there) and of a dead end.
const MOUTH_CLEAR: f32 = 0.34;

fn geom(map: &TileMap, x: i32, y: i32) -> Geom {
    let l = |dx: i32, dy: i32| map.at(x + dx, y + dy).kind.is_lane();
    Geom { along_x: runs_along_x(map, x, y), arms: [l(1, 0), l(-1, 0), l(0, 1), l(0, -1)] }
}

impl Geom {
    fn degree(&self) -> u8 {
        self.arms.iter().filter(|&&a| a).count() as u8
    }
    fn is_bend(&self) -> bool {
        self.degree() == 2 && (self.arms[0] || self.arms[1]) && (self.arms[2] || self.arms[3])
    }
}

/// Painted lines on one paved tile (B41 item 2, redrawn in B83 and B159).
///
/// * **Nothing at a junction.** A centre line stops at the mouth; the junction
///   itself is bare asphalt, which is what makes it read as one paved area
///   instead of two strips laid over each other.
/// * **Centre line by class**: a dashed line on a collector, a double solid
///   line on an avenue, nothing on a residential local street.
/// * **Edge lines only on an avenue**, only where the kerb is, and running the
///   whole tile so they join across tile seams.
/// * **Dashes keep one rhythm**: they are phased off the absolute coordinate and
///   a dash that starts on one tile and ends on the next is drawn on both.
/// * A bend carries the centre line round the corner as an arc; the dead end,
///   the junction mouth and a rail crossing keep their own clear zone.
pub fn draw_paint(fb: &mut Framebuffer, cam: &Camera, map: &TileMap, x: i32, y: i32, style: u8) {
    let g = geom(map, x, y);
    // A dead end is a turning circle: nothing is painted in it.
    if g.degree() >= 3 || g.degree() <= 1 {
        return;
    }
    let (c, ux, uy) = axes(cam, map, x, y);
    // Tile-space position -> screen, for a point at (tx, ty) in 0..1.
    let tile = |tx: f32, ty: f32| (c.0 + ux.0 * (tx - 0.5) + uy.0 * (ty - 0.5), c.1 + ux.1 * (tx - 0.5) + uy.1 * (ty - 0.5));
    if g.is_bend() {
        paint_bend(fb, &tile, &g, x, y, style);
        return;
    }
    let along_x = g.along_x;
    // `at(a, v)`: a along the street (0..1), v across it (centre = 0).
    let at = |along: f32, across: f32| if along_x { tile(along, 0.5 + across) } else { tile(0.5 + across, along) };
    // Which ends of the tile are clear: toward a junction (3+ arms) or a dead end.
    let (lo_arm, hi_arm) = if along_x { ((-1, 0), (1, 0)) } else { ((0, -1), (0, 1)) };
    let end_state = |dx: i32, dy: i32, own_end: bool| -> bool {
        let (nx, ny) = (x + dx, y + dy);
        if !map.at(nx, ny).kind.is_lane() {
            return own_end; // this tile's end is the street's dead end
        }
        lane_degree(map, nx, ny) >= 3
    };
    let clear_lo = end_state(lo_arm.0, lo_arm.1, true);
    let clear_hi = end_state(hi_arm.0, hi_arm.1, true);
    let (lo, hi) = (if clear_lo { MOUTH_CLEAR } else { 0.0 }, if clear_hi { 1.0 - MOUTH_CLEAR } else { 1.0 });
    match style {
        2 => {
            // Avenue: a double solid line, and a lane edge line inside each
            // kerb. Both run the full tile (to its seams) so they join up.
            for off in [-0.05f32, 0.05] {
                fb.line(at(lo, off), at(hi, off), PAINT_WHITE);
            }
            let (px, py) = if along_x { (0, 1) } else { (1, 0) };
            let ink = palette::mix(PAINT_WHITE, palette::rgb(0x6e, 0x6a, 0x60), 0.40);
            for (sign, on) in [
                (1.0f32, !map.at(x + px, y + py).kind.is_lane()),
                (-1.0, !map.at(x - px, y - py).kind.is_lane()),
            ] {
                if on {
                    fb.line(at(0.0, sign * KERB), at(1.0, sign * KERB), ink);
                }
            }
        }
        1 => {
            // Collector: dashes on an absolute rhythm.
            let base = if along_x { x as f32 } else { y as f32 };
            for (a, b) in dash_segments(base, lo, hi) {
                fb.line(at(a, 0.0), at(b, 0.0), PAINT_WHITE);
            }
        }
        _ => {}
    }
}

/// The dashes of one tile whose absolute coordinate along the street is `base`,
/// as `(from, to)` in 0..1 of the tile, clipped to `lo..hi`. A dash that starts
/// on the tile before is included, so the rhythm survives the seam.
fn dash_segments(base: f32, lo: f32, hi: f32) -> Vec<(f32, f32)> {
    let mut out = Vec::new();
    let mut s = ((base - DASH_ON) / DASH_PERIOD).floor() * DASH_PERIOD;
    while s < base + 1.0 {
        let a = (s - base).max(lo);
        let b = (s - base + DASH_ON).min(hi);
        if b > a + 0.02 {
            out.push((a, b));
        }
        s += DASH_PERIOD;
    }
    out
}

/// A bend: the centre line goes round the corner as a quarter arc, centred on
/// the corner the two arms share, kept short of the tile edges so it joins the
/// straights' own line without a double stroke.
fn paint_bend(fb: &mut Framebuffer, tile: &dyn Fn(f32, f32) -> (f32, f32), g: &Geom, _x: i32, _y: i32, style: u8) {
    if style == 0 {
        return;
    }
    // The shared corner of the two arms, in tile space.
    let cx = if g.arms[0] { 1.0f32 } else { 0.0 };
    let cy = if g.arms[2] { 1.0f32 } else { 0.0 };
    let steps = 10;
    // The arc's two ends relative to the corner: the x-arm's edge midpoint lies
    // along y from the corner, the y-arm's along x.
    let to_x = (0.0f32, if cy > 0.5 { -1.0f32 } else { 1.0 });
    let to_y = (if cx > 0.5 { -1.0f32 } else { 1.0 }, 0.0f32);
    let (mut a, mut b) = (to_x.1.atan2(to_x.0), to_y.1.atan2(to_y.0));
    // Take the short way round.
    while b - a > std::f32::consts::PI {
        b -= 2.0 * std::f32::consts::PI;
    }
    while a - b > std::f32::consts::PI {
        a -= 2.0 * std::f32::consts::PI;
    }
    let r = 0.5f32;
    let mut prev: Option<(f32, f32)> = None;
    for i in 0..=steps {
        let t = a + (b - a) * (i as f32 / steps as f32);
        let p = tile(cx + r * t.cos(), cy + r * t.sin());
        let on = style == 2 || i % 4 < 2;
        if let Some(q) = prev {
            if on {
                fb.line(q, p, PAINT_WHITE);
            }
        }
        prev = Some(p);
    }
}

/// How many lane neighbours a tile has (the renderer's copy of the sim's rule).
pub fn lane_degree(map: &TileMap, x: i32, y: i32) -> u8 {
    [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)]
        .iter()
        .filter(|(dx, dy)| map.at(x + dx, y + dy).kind.is_lane())
        .count() as u8
}

/// B83/B159: the markings at a junction mouth — a stop (give-way) bar across the
/// lane that comes into the junction, and a zebra (bars *along* the street, across
/// the carriageway), both on the approach tile that touches the junction, never
/// inside the junction and never in the middle of a segment. A path that crosses
/// a street mid-block gets its own zebra (and only that).
pub fn draw_mouth(fb: &mut Framebuffer, cam: &Camera, map: &TileMap, x: i32, y: i32) {
    let g = geom(map, x, y);
    if g.degree() != 2 || g.is_bend() {
        return;
    }
    let (c, ux, uy) = axes(cam, map, x, y);
    let tile = |tx: f32, ty: f32| (c.0 + ux.0 * (tx - 0.5) + uy.0 * (ty - 0.5), c.1 + ux.1 * (tx - 0.5) + uy.1 * (ty - 0.5));
    let along_x = g.along_x;
    let at = |along: f32, across: f32| if along_x { tile(along, 0.5 + across) } else { tile(0.5 + across, along) };
    let (dx, dy) = if along_x { (1, 0) } else { (0, 1) };
    let bar = palette::mix(PAINT_WHITE, palette::rgb(0xb0, 0xac, 0x9c), 0.12);
    // A zebra: stripes along the street, from `a` to `b` along it, across the
    // whole carriageway.
    let zebra = |fb: &mut Framebuffer, a: f32, b: f32| {
        let n = 5;
        for i in 0..n {
            let v = -KERB + 0.08 + (2.0 * KERB - 0.16) * (i as f32 / (n - 1) as f32);
            fb.line(at(a, v), at(b, v), bar);
        }
    };
    for sign in [1i32, -1] {
        let (nx, ny) = (x + dx * sign, y + dy * sign);
        if lane_degree(map, nx, ny) >= 3 {
            // Toward the junction: the zebra at the junction edge, the stop bar
            // behind it across the incoming (right-hand) lane only.
            let (z0, z1, sb) = if sign > 0 { (0.80, 0.96, 0.66) } else { (0.04, 0.20, 0.34) };
            zebra(fb, z0, z1);
            // Right-hand traffic heading for the junction keeps the +v side when
            // heading +u and the -v side when heading -u.
            let lane = if sign > 0 { 1.0 } else { -1.0 };
            fb.line(at(sb, lane * 0.02), at(sb, lane * (KERB - 0.02)), PAINT_WHITE);
            continue;
        }
        if sign < 0 {
            continue;
        }
        // A path crossing the street here (not near a junction) gets a zebra.
        let (px, py) = if along_x { (0, 1) } else { (1, 0) };
        for side in [1i32, -1] {
            let (sx, sy) = (x + px * side, y + py * side);
            if !map.in_bounds(sx, sy) || map.at(sx, sy).kind.is_lane() {
                continue;
            }
            if map::WearStage::of(map.wear(sx, sy)) >= map::WearStage::Footpath {
                zebra(fb, 0.38, 0.62);
                break;
            }
        }
    }
}

/// B59: a highway lane. Two lanes share one dashed centre line, and the outer
/// side of the carriageway carries an edge line and a guardrail, so a highway
/// reads as a road that passes the city rather than one more street.
pub fn draw_highway(fb: &mut Framebuffer, cam: &Camera, map: &TileMap, x: i32, y: i32) {
    let (c, ux, uy) = axes(cam, map, x, y);
    let along_x = runs_along_x(map, x, y);
    let (u, v) = if along_x { (ux, uy) } else { (uy, ux) };
    // Dashed centre line: half the tiles paint a dash, so the line reads as
    // dashes at this scale without a per-pixel stipple.
    if (x + y) % 2 == 0 {
        let a = (c.0 + u.0 * -0.5, c.1 + u.1 * -0.5);
        let b = (c.0 + u.0 * 0.5, c.1 + u.1 * 0.5);
        let a2 = (a.0 + (b.0 - a.0) * 0.25, a.1 + (b.1 - a.1) * 0.25);
        let b2 = (a.0 + (b.0 - a.0) * 0.75, a.1 + (b.1 - a.1) * 0.75);
        fb.line(a2, b2, PAINT_WHITE);
    }
    // Edge lines and the guardrail, on the side that is not another lane.
    let mut rail = false;
    for sign in [1.0f32, -1.0] {
        // `v` is a whole tile wide: the edge line stands 0.44 of a tile off the
        // centre line, just inside the kerb (B59b: it was ten tiles off).
        let off = sign * 0.44;
        let edge = (c.0 + v.0 * off, c.1 + v.1 * off);
        let a = (edge.0 + u.0 * -0.5, edge.1 + u.1 * -0.5);
        let b = (edge.0 + u.0 * 0.5, edge.1 + u.1 * 0.5);
        // Which neighbour is across the carriageway this way?
        let (px, py) = if along_x { (0, sign as i32) } else { (sign as i32, 0) };
        if !map.at(x + px, y + py).kind.is_lane() {
            fb.line(a, b, palette::mix(PAINT_WHITE, palette::rgb(0x9a, 0x96, 0x88), 0.30));
            // Guardrail: posts every half tile, with the rail between them.
            let rail_c = palette::rgb(0xb0, 0xb4, 0xb8);
            for t in [0.05f32, 0.55] {
                let p0 = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
                fb.line((p0.0, p0.1 - 4.0), p0, rail_c);
            }
            rail = true;
        }
    }
    let _ = rail;
}

/// B59b: a ramp tile of an interchange — a leg from the highway to the street.
/// Solid white edge lines and a guardrail on both sides, a chevron showing the
/// way on, and at the mouth (the tile that touches the highway) hatching on the
/// gore and a green sign on a post.
pub fn draw_ramp(fb: &mut Framebuffer, cam: &Camera, map: &TileMap, x: i32, y: i32) {
    let (c, ux, uy) = axes(cam, map, x, y);
    let along_x = runs_along_x(map, x, y);
    let (u, v) = if along_x { (ux, uy) } else { (uy, ux) };
    let edge = palette::rgb(0xe6, 0xe2, 0xd4);
    let rail_c = palette::rgb(0xb0, 0xb4, 0xb8);
    // The highway tile this one joins, if any: the mouth.
    let mouth = [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)]
        .into_iter()
        .find(|&(dx, dy)| map.at(x + dx, y + dy).aux & map::AUX_HIGHWAY != 0);
    for sign in [1.0f32, -1.0] {
        let off = sign * 0.44;
        let ec = (c.0 + v.0 * off, c.1 + v.1 * off);
        let a = (ec.0 + u.0 * -0.5, ec.1 + u.1 * -0.5);
        let b = (ec.0 + u.0 * 0.5, ec.1 + u.1 * 0.5);
        let (px, py) = if along_x { (0, sign as i32) } else { (sign as i32, 0) };
        // No line or rail where another lane (the highway or a street) opens.
        if map.at(x + px, y + py).kind.is_lane() {
            continue;
        }
        fb.line(a, b, edge);
        for t in [0.1f32, 0.5, 0.9] {
            let q = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
            fb.line((q.0, q.1 - 3.0), q, rail_c);
        }
        fb.line((a.0, a.1 - 3.0), (b.0, b.1 - 3.0), palette::shade(rail_c, 0.85));
    }
    // A chevron on the lane, pointing along the ramp (away from the mouth).
    let dir = match mouth {
        Some((dx, dy)) => {
            // Along the ramp, away from the highway.
            let s = if along_x { -(dx as f32) } else { -(dy as f32) };
            s.signum()
        }
        None => 1.0,
    };
    let arrow = palette::rgb(0xd8, 0xd8, 0xcc);
    let tip = (c.0 + u.0 * 0.22 * dir, c.1 + u.1 * 0.22 * dir);
    let tail = (c.0 - u.0 * 0.20 * dir, c.1 - u.1 * 0.20 * dir);
    fb.line(tail, tip, arrow);
    for side in [-1.0f32, 1.0] {
        let wing = (tip.0 - u.0 * 0.13 * dir + v.0 * 0.10 * side, tip.1 - u.1 * 0.13 * dir + v.1 * 0.10 * side);
        fb.line(tip, wing, arrow);
    }
    if let Some((dx, dy)) = mouth {
        // The gore: short diagonal hatching beside the lane where it meets the
        // carriageway.
        let toward = (c.0 + (if dx != 0 { ux.0 * dx as f32 } else { uy.0 * dy as f32 }) * 0.4, c.1 + (if dx != 0 { ux.1 * dx as f32 } else { uy.1 * dy as f32 }) * 0.4);
        for k in 0..4 {
            let f = k as f32 / 3.0 - 0.5;
            let p0 = (toward.0 + v.0 * 0.32 * f - u.0 * 0.0, toward.1 + v.1 * 0.32 * f);
            fb.line(p0, (p0.0 + 3.0, p0.1 - 2.0), palette::rgb(0xe6, 0xe2, 0xd4));
        }
        // The green sign on a post at the roadside.
        let side = if map.at(x + (if along_x { 0 } else { 1 }), y + (if along_x { 1 } else { 0 })).kind.is_lane() { -1.0 } else { 1.0 };
        let foot = (c.0 + v.0 * 0.58 * side, c.1 + v.1 * 0.58 * side);
        let top = (foot.0, foot.1 - 15.0);
        fb.line(foot, top, rail_c);
        let (bx, by) = (top.0 as i32 - 6, top.1 as i32 - 7);
        fb.fill_rect(bx - 1, by - 1, 14, 9, palette::rgb(0xe8, 0xe8, 0xe0));
        fb.fill_rect(bx, by, 12, 7, palette::rgb(0x1e, 0x6a, 0x42));
        // An arrow pointing up the ramp: a shaft and a head.
        fb.fill_rect(bx + 3, by + 3, 6, 1, palette::rgb(0xf4, 0xf4, 0xee));
        fb.put(bx + 8, by + 2, palette::rgb(0xf4, 0xf4, 0xee));
        fb.put(bx + 8, by + 4, palette::rgb(0xf4, 0xf4, 0xee));
    }
}

/// B109: a street lamp's pole, in pixels: 2.1 m at the old scale (it was shorter
/// than the buildings' storeys), 5 m at the real one.
pub fn lamp_h() -> i32 {
    crate::worldscale::pick(21, 42)
}

/// A sign post and a traffic-light post, in pixels (B109): 2.4 m / 4.0 m real.
pub fn sign_post_h() -> i32 {
    crate::worldscale::pick(12, 24)
}
pub fn signal_post_h() -> i32 {
    crate::worldscale::pick(15, 30)
}

/// Where a lamp stands and where its head reaches.
///
/// B42g: the tile axes from [`axes`] are a whole tile wide (32×16 px), not unit
/// vectors, so the 9-px offsets they were multiplied by threw the pole and the
/// head most of a tile away from the kerb — which is why the pool sat diagonally
/// off its head. Everything here is in pixels now.
fn lamp_geom(
    cam: &Camera,
    map: &TileMap,
    x: i32,
    y: i32,
) -> ((f32, f32), (f32, f32), (f32, f32), (f32, f32)) {
    let (c, ux, uy) = axes(cam, map, x, y);
    let along_x = runs_along_x(map, x, y);
    let (px, py) = if along_x { (0, 1) } else { (1, 0) };
    let side = if !map.at(x + px, y + py).kind.is_lane() { 1.0 } else { -1.0 };
    let v = if along_x { uy } else { ux };
    let v = unit(v);
    let u = if along_x { unit(ux) } else { unit(uy) };
    // The pole stands at the kerb, one stride off the tile's centre.
    // B202: at the back of the kerb band (15.5 px), clear of a bus's mirror;
    // on a junction, where both sides are open road, in the near corner wedge
    // of the pavement (`map::posts::lamp_foot`).
    let foot = if map.at(x + px, y + py).kind.is_lane() && map.at(x - px, y - py).kind.is_lane() {
        post_px(cam, map, x, y, map::posts::lamp_foot(map, x, y))
    } else {
        (c.0 + v.0 * 15.5 * side, c.1 + v.1 * 15.5 * side)
    };
    // ...and the head reaches back over the street, a pole's height up.
    let arm = crate::worldscale::pick(13.0, 26.0);
    let head = (foot.0 - v.0 * arm * side, foot.1 - v.1 * arm * side - lamp_h() as f32);
    (foot, head, u, v)
}

fn unit(v: (f32, f32)) -> (f32, f32) {
    let l = (v.0 * v.0 + v.1 * v.1).sqrt();
    if l < 0.001 {
        (0.0, 0.0)
    } else {
        (v.0 / l, v.1 / l)
    }
}

/// Where a street pole stands on screen and how tall it is, in pixels, for the
/// shadow pass (B68): `kind` 0 = lamp, 1 = sign, 2 = traffic light.
pub fn pole_foot(cam: &Camera, map: &TileMap, kind: u8, x: i32, y: i32) -> ((f32, f32), f32) {
    match kind {
        0 => (lamp_geom(cam, map, x, y).0, lamp_h() as f32 + 3.0),
        1 => (post_px(cam, map, x, y, map::posts::sign_foot(map, x, y)), sign_post_h() as f32 + 3.0),
        _ => (post_px(cam, map, x, y, map::posts::signal_foot(map, x, y)), signal_post_h() as f32 + 4.0),
    }
}

/// Screen position of a streetlamp's head `(x, y)` for night rain illumination.
pub fn lamp_head(cam: &Camera, map: &TileMap, x: i32, y: i32) -> (f32, f32) {
    lamp_geom(cam, map, x, y).1
}

/// A street light: a pole at the kerb, a head over the road (B41 item 2). The
/// pool on the ground is a second pass (B42f: [`draw_lamp_pool`]).
///
/// B49/D72: the head is whatever the world fits now — a **gas lantern** (a
/// cast-iron post with a glass box), a **sodium** lamp (an orange cobra head),
/// or an **LED** (a slim white head). The night colour follows the head.
pub fn draw_lamp(
    fb: &mut Framebuffer,
    cam: &Camera,
    map: &TileMap,
    x: i32,
    y: i32,
    glow: f32,
    level: u8,
) {
    let (foot, head, _u, _v) = lamp_geom(cam, map, x, y);
    let (bx, by) = foot;
    // Pole: two pixels wide with a lit edge, and a base plate. A gas lamp's post
    // is slimmer and darker (cast iron); the electric ones are steel.
    let pole = match level {
        0 => palette::rgb(0x2e, 0x30, 0x34),
        _ => POLE,
    };
    let lh = lamp_h();
    // B109: a real pole is thicker (about 15 cm at the base, so 3 px).
    let pw = crate::worldscale::pick(2, 4);
    fb.fill_rect(bx as i32, by as i32 - lh, pw, lh, pole);
    fb.fill_rect(bx as i32 + pw - 1, by as i32 - lh, 1, lh, POLE_LIT);
    fb.fill_rect(bx as i32 - 1, by as i32 - 1, 4, 2, palette::rgb(0x55, 0x58, 0x5c));
    match level {
        0 => {
            // Gas: the head sits straight on top of the post, a glass box in a
            // little iron cage.
            let lx = (bx as i32) - 1;
            let ly = by as i32 - lh - 5;
            if glow > 0.35 {
                fb.fill_rect(lx, ly, 4, 5, palette::rgb(0xff, 0xc0, 0x6a));
                fb.fill_rect(lx + 1, ly + 1, 2, 3, palette::rgb(0xff, 0xf0, 0xc0));
            } else {
                fb.fill_rect(lx, ly, 4, 5, palette::rgb(0xd8, 0xd2, 0xb8));
                fb.fill_rect(lx + 1, ly + 1, 2, 3, palette::rgb(0xc4, 0xbe, 0xa4));
            }
            fb.fill_rect(lx - 1, ly - 1, 6, 1, palette::rgb(0x2a, 0x2c, 0x30));
            fb.fill_rect(lx - 1, ly + 5, 6, 1, palette::rgb(0x2a, 0x2c, 0x30));
            fb.put(lx - 1, ly + 2, palette::rgb(0x2a, 0x2c, 0x30));
            fb.put(lx + 4, ly + 2, palette::rgb(0x2a, 0x2c, 0x30));
        }
        1 => {
            // Sodium: the familiar cobra head, a shallow dish of orange light.
            fb.line((bx, by - lh as f32), head, POLE);
            fb.fill_rect(head.0 as i32 - 3, head.1 as i32 - 1, 7, 2, palette::rgb(0x4a, 0x4e, 0x54));
            if glow > 0.35 {
                fb.fill_rect(head.0 as i32 - 2, head.1 as i32 + 1, 5, 2, palette::rgb(0xff, 0x9c, 0x38));
            } else {
                fb.fill_rect(head.0 as i32 - 2, head.1 as i32 + 1, 5, 2, palette::rgb(0xc8, 0xa8, 0x84));
            }
        }
        _ => {
            // LED: a slim white head on the same arm.
            fb.line((bx, by - lh as f32), head, POLE);
            fb.fill_rect(head.0 as i32 - 3, head.1 as i32 - 1, 6, 2, palette::rgb(0x5a, 0x60, 0x68));
            if glow > 0.35 {
                fb.fill_rect(head.0 as i32 - 2, head.1 as i32 + 1, 5, 2, palette::rgb(0xe8, 0xf2, 0xff));
            } else {
                fb.fill_rect(head.0 as i32 - 2, head.1 as i32 + 1, 5, 2, palette::rgb(0xd8, 0xdc, 0xe2));
            }
        }
    }
}

/// B42f/B42g: the warm pool a lit street light throws on the road and pavement.
///
/// * **Under the head.** The pool is centred on the ground point directly below
///   the lamp head, not on the head itself (B42g: it sat diagonally off).
/// * **Ground only.** It brightens ground, road and pavement pixels and nothing
///   else: a building, a roof or a tree crown keeps its colour, so a house in
///   front hides the pool the way depth order says it should.
/// * **Along the street.** The falloff is an ellipse in *tile* space (long along
///   the street, narrow across it), so it follows the iso diamond instead of
///   being a screen-aligned blob.
/// * Pool pixels are written with the emissive tag (`0xFE`), so the night tint
///   keeps them bright and a re-bake never dims or stacks them.
///
/// A junction (two or more lamps within two tiles) gets a wider, brighter pool.
pub fn draw_lamp_pool(
    fb: &mut Framebuffer,
    cam: &Camera,
    map: &TileMap,
    x: i32,
    y: i32,
    glow: f32,
    neighbours: u8,
    level: u8,
) {
    if glow <= 0.35 {
        return;
    }
    let (tc, ux, uy) = axes(cam, map, x, y);
    let (_foot, head, _u, _v) = lamp_geom(cam, map, x, y);
    // The ground directly below the head: the head hangs 21 px above the pole.
    let cx = head.0;
    let cy = head.1 + lamp_h() as f32;
    let along_x = runs_along_x(map, x, y);
    let busy = neighbours >= 2;
    // Radii in **tiles**: long along the street, narrow across it.
    // One pool per lamp, not a continuous ribbon: the reach stays under the
    // spacing the crews use (a lamp every two or three tiles).
    let pool_k = crate::worldscale::pick(1.0f32, 0.46);
    let (r_along, r_across) = if busy { (0.74f32 * pool_k, 0.40f32 * pool_k) } else { (0.60f32 * pool_k, 0.32f32 * pool_k) };
    // B49/D72: the colour of the light is the technology's. Gas is a dim amber
    // patch, sodium throws a wide orange one, LED a tighter, brighter white.
    let (light, gain_k) = match level {
        0 => (palette::rgb(0xff, 0xc0, 0x74), 0.24),
        1 => (palette::rgb(0xff, 0xa8, 0x50), 0.32),
        _ => (palette::rgb(0xf0, 0xea, 0xd6), 0.34),
    };
    let gain = if busy { gain_k + 0.06 } else { gain_k } * glow;
    // Screen delta -> tile delta (the inverse of the iso projection).
    let det = ux.0 * uy.1 - ux.1 * uy.0;
    if det.abs() < 0.001 {
        return;
    }
    let to_tile = |dx: f32, dy: f32| {
        (
            (dx * uy.1 - dy * uy.0) / det,
            (ux.0 * dy - ux.1 * dx) / det,
        )
    };
    let reach = 52.0f32;
    let w = fb.w as i32;
    let clipped = fb.clip();
    let (x0, x1) = ((cx - reach) as i32, (cx + reach) as i32);
    let (y0, y1) = ((cy - reach * 0.8) as i32, (cy + reach * 0.8) as i32);
    for py in y0..=y1 {
        for px in x0..=x1 {
            if px < 0 || py < 0 || px >= w || py >= fb.h as i32 {
                continue;
            }
            if px < clipped.x0 || px >= clipped.x1 || py < clipped.y0 || py >= clipped.y1 {
                continue;
            }
            // B269: a pixel already in a pool takes no more (below); asked first, it makes
            // repainting a lit street nearly free.
            let a_cur = palette::alpha(fb.at(py as usize * w as usize + px as usize));
            if a_cur == 0xFE {
                continue;
            }
            let (a_t, b_t) = to_tile(px as f32 - cx, py as f32 - cy);
            let (along, across) = if along_x { (a_t, b_t) } else { (b_t, a_t) };
            let e = ((along / r_along).powi(2) + (across / r_across).powi(2)).sqrt();
            if e >= 1.0 {
                continue;
            }
            // D108: the light lies on paving only (it was washing the grass
            // beside the street a bright green).
            if crate::worldscale::is_real() {
                let (ttx, tty) = to_tile(px as f32 - tc.0, py as f32 - tc.1);
                let k = map.at((x as f32 + 0.5 + ttx).floor() as i32, (y as f32 + 0.5 + tty).floor() as i32).kind;
                if !matches!(
                    k,
                    map::Kind::Road | map::Kind::Sidewalk | map::Kind::Paved | map::Kind::Gravel | map::Kind::Bridge
                ) {
                    continue;
                }
            }
            let i = py as usize * w as usize + px as usize;
            let cur = fb.px()[i];
            let a_cur = palette::alpha(cur);
            // Ground only: a prop's crown or a building's wall keeps its
            // colour. Roads and pavements carry the "built" alpha tag (they are
            // man-made and must not take the haze), so buildings are told apart
            // by the painter key: tiles are odd, buildings even (`static_key`).
            // A building in front of the road therefore hides the pool.
            if cur == palette::TRANSPARENT || a_cur == 0xFE || a_cur == crate::framebuffer::TAG_PROP {
                continue;
            }
            if let Some(depth) = fb.depth() {
                let key = depth[i];
                if key != 0 && key & 1 == 0 {
                    continue;
                }
            }
            // Smooth falloff, then an ordered dither at a fine quantum: the
            // gradient has no visible ring, and the dither is subtle because
            // the step is 3 % alpha (B42g: a coarse rim dither read as
            // salt-and-pepper over the whole street).
            let a = gain * (1.0 - e).powf(2.0);
            const STEP: f32 = 0.03;
            let q = a / STEP;
            let base = q.floor();
            let mut a = base * STEP;
            if q - base > hash01(px, py) {
                a += STEP;
            }
            if a <= 0.0 {
                continue;
            }
            let blended = palette::mix(cur, light, a.clamp(0.0, 0.9));
            fb.px_mut()[i] = palette::with_alpha(blended, 0xFE);
        }
    }
}

/// A deterministic 0..1 from a pixel position (the pool's rim dither).
fn hash01(x: i32, y: i32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x9E37_79B1) ^ (y as u32).wrapping_mul(0x85EB_CA6B);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2545_F491);
    h ^= h >> 13;
    (h & 0xFFFF) as f32 / 65535.0
}

/// A street-name blade (at a junction) or a stop sign (on a minor approach).
pub fn draw_sign(fb: &mut Framebuffer, cam: &Camera, map: &TileMap, x: i32, y: i32, kind: u8) {
    let (bx, by) = post_px(cam, map, x, y, map::posts::sign_foot(map, x, y));
    let sh = sign_post_h();
    fb.line((bx, by), (bx, by - sh as f32), POLE);
    if kind == 1 {
        // A stop sign: a red octagon on the pole.
        let (cx, cy) = (bx as i32, by as i32 - sh - 2);
        fb.fill_rect(cx - 3, cy - 2, 7, 5, STOP_RED);
        fb.fill_rect(cx - 2, cy - 3, 5, 7, STOP_RED);
        fb.fill_rect(cx - 1, cy - 1, 3, 3, rgb(0xe8, 0xe4, 0xd8));
        fb.put(cx, cy - 1, STOP_RED);
    } else {
        // A street-name blade: a green plate with a pale border, set crosswise.
        let (cx, cy) = (bx as i32, by as i32 - sh - 3);
        fb.fill_rect(cx - 8, cy - 2, 17, 5, rgb(0x24, 0x40, 0x2c));
        fb.fill_rect(cx - 7, cy - 1, 15, 3, SIGN_BLADE);
        fb.fill_rect(cx - 6, cy, 13, 1, rgb(0xd8, 0xd4, 0xc0));
    }
}

/// A traffic light: a pole with a three-lamp head. `phase` is 0..1 through the
/// cycle; the lit lamp glows at night (B41 item 2).
/// B174: the screen box a traffic light at `(x, y)` paints (pole, head and a
/// little glow), at the tile's real ground height — the scene culls and
/// occludes with it, so it must be the box [`draw_traffic_light`] draws in.
pub fn traffic_light_box(cam: &Camera, map: &TileMap, x: i32, y: i32) -> Rect {
    let (fx, fy) = post_px(cam, map, x, y, map::posts::signal_foot(map, x, y));
    let (bx, by) = (fx as i32, fy as i32);
    let sp = signal_post_h();
    Rect::new(bx - 8, by - sp - 12, bx + 8, by + 4)
}

/// B175 #10: the phase bin of a traffic light (0..=3), for tracking when lamp colours flip.
pub fn traffic_light_phase_bin(phase: f32) -> u8 {
    let p = phase.fract();
    let p = if p < 0.0 { p + 1.0 } else { p };
    if p < 0.45 {
        0
    } else if p < 0.52 {
        1
    } else if p < 0.95 {
        2
    } else {
        3
    }
}

pub fn draw_traffic_light(
    fb: &mut Framebuffer,
    cam: &Camera,
    map: &TileMap,
    x: i32,
    y: i32,
    phase: f32,
    glow: f32,
) {
    let (bx, by) = post_px(cam, map, x, y, map::posts::signal_foot(map, x, y));
    let sp = signal_post_h();
    fb.line((bx, by), (bx, by - sp as f32), POLE);
    let (hx, hy) = (bx as i32, by as i32 - sp - 4);
    fb.fill_rect(hx - 2, hy - 3, 5, 10, palette::rgb(0x26, 0x2a, 0x2e));
    fb.fill_rect(hx - 1, hy - 2, 3, 8, palette::rgb(0x3a, 0x3e, 0x44));
    // Red for the first half of the cycle, green for the second (an amber flash
    // either side of the change).
    let red = phase < 0.45;
    let amber = (0.45..0.52).contains(&phase) || (0.95..1.0).contains(&phase);
    let green = phase >= 0.52 && phase < 0.95;
    let dim = |c: palette::Color| palette::mix(c, palette::rgb(0x20, 0x20, 0x22), 0.55);
    let red_c = if red || amber {
        rgb(0xff, 0x4a, 0x38)
    } else {
        dim(rgb(0x8a, 0x24, 0x20))
    };
    let amber_c = if amber {
        rgb(0xff, 0xc0, 0x40)
    } else {
        dim(rgb(0x8a, 0x6a, 0x20))
    };
    let green_c = if green {
        rgb(0x48, 0xf0, 0x78)
    } else {
        dim(rgb(0x1e, 0x6a, 0x34))
    };
    fb.fill_rect(hx - 1, hy - 2, 3, 2, red_c);
    fb.fill_rect(hx - 1, hy + 1, 3, 2, amber_c);
    fb.fill_rect(hx - 1, hy + 4, 3, 2, green_c);
    if glow > 0.35 {
        let lit = if red {
            red_c
        } else if green {
            green_c
        } else {
            amber_c
        };
        let ly = if red {
            hy - 1
        } else if green {
            hy + 5
        } else {
            hy + 2
        };
        for dy in -3i32..=3 {
            for dx in -4i32..=4 {
                let d = ((dx * dx) as f32 / 16.0 + (dy * dy) as f32 / 9.0).sqrt();
                let a = (1.0 - d).clamp(0.0, 1.0) * 0.5 * glow;
                if a > 0.03 {
                    fb.put_blended(hx + dx, ly + dy, lit, a);
                }
            }
        }
    }
}

/// A crew at work on the street: a paint truck (kind 0) or a worker with a
/// sign/light (1-3). Drawn over the road, so it is visible moving along it.
pub fn draw_crew(fb: &mut Framebuffer, cam: &Camera, map: &TileMap, x: i32, y: i32, kind: u8) {
    let (c, ux, uy) = axes(cam, map, x, y);
    let along_x = runs_along_x(map, x, y);
    let (u, v) = if along_x { (ux, uy) } else { (uy, ux) };
    let bx = c.0 + u.0 * 0.15;
    let by = c.1 + u.1 * 0.15;
    if kind >= 4 {
        // B49: a service van and its worker — a fitting crew (lamps, small
        // cells, charger bays) parked at the kerb with the beacon on.
        let (vx, vy) = (bx as i32 - 8, by as i32 - 9);
        fb.fill_rect(vx, vy, 15, 7, rgb(0xf2, 0xf0, 0xe8));
        fb.fill_rect(vx, vy, 15, 1, rgb(0xd8, 0xd4, 0xca));
        fb.fill_rect(vx + 1, vy + 2, 4, 3, palette::rgb(0x8a, 0x96, 0xa4));
        fb.fill_rect(vx + 6, vy + 2, 5, 3, palette::rgb(0x8a, 0x96, 0xa4));
        fb.fill_rect(vx + 12, vy + 2, 2, 3, palette::rgb(0x9a, 0xa6, 0xb4));
        fb.fill_rect(vx + 2, vy - 1, 4, 2, rgb(0xe0, 0x7a, 0x28));
        fb.fill_rect(vx + 3, vy - 2, 2, 1, rgb(0xf4, 0xd0, 0x40));
        fb.fill_rect(vx + 3, vy + 7, 2, 1, palette::rgb(0x28, 0x28, 0x2e));
        fb.fill_rect(vx + 11, vy + 7, 2, 1, palette::rgb(0x28, 0x28, 0x2e));
        // The worker beside it, with the tool.
        let (px, py) = (vx + 17, by as i32 - 4);
        fb.fill_rect(px, py - 4, 3, 5, rgb(0xf0, 0x8a, 0x2a));
        fb.fill_rect(px, py - 7, 3, 3, palette::rgb(0xe8, 0xc4, 0xa0));
        fb.fill_rect(px, py - 7, 3, 1, rgb(0xf4, 0xd0, 0x40));
        fb.fill_rect(px, py, 1, 2, palette::rgb(0x3a, 0x3a, 0x44));
        fb.fill_rect(px + 2, py, 1, 2, palette::rgb(0x3a, 0x3a, 0x44));
        fb.line((px as f32 + 4.0, py as f32 - 4.0), (px as f32 + 4.0, py as f32 - 16.0), rgb(0x6a, 0x6e, 0x76));
    } else if kind == 0 {
        // The line-painting truck: a white cab, an orange tank, a spray bar.
        fb.fill_rect(bx as i32 - 7, by as i32 - 7, 15, 5, rgb(0xf0, 0xee, 0xe6));
        fb.fill_rect(bx as i32 - 7, by as i32 - 7, 15, 1, rgb(0xc8, 0xc4, 0xb8));
        fb.fill_rect(bx as i32 - 3, by as i32 - 10, 7, 4, rgb(0xe0, 0x7a, 0x28));
        fb.fill_rect(bx as i32 - 3, by as i32 - 10, 7, 1, rgb(0xf4, 0xa0, 0x50));
        fb.fill_rect(bx as i32 - 7, by as i32 - 3, 2, 2, rgb(0x2c, 0x2c, 0x30));
        fb.fill_rect(bx as i32 + 5, by as i32 - 3, 2, 2, rgb(0x2c, 0x2c, 0x30));
        // The spray bar behind, and a fresh white stripe under it.
        fb.line(
            (bx - u.0 * 9.0 - v.0 * 6.0, by - u.1 * 9.0 - v.1 * 6.0),
            (bx - u.0 * 9.0 + v.0 * 6.0, by - u.1 * 9.0 + v.1 * 6.0),
            rgb(0x9a, 0x9a, 0x9a),
        );
        fb.fill_rect(bx as i32 - 4, by as i32 - 2, 9, 1, PAINT_WHITE);
        // A worker walking behind the truck.
        fb.fill_rect(bx as i32 - 11, by as i32 - 8, 3, 5, rgb(0xf0, 0x8a, 0x2a));
        fb.fill_rect(bx as i32 - 11, by as i32 - 11, 3, 3, palette::rgb(0xe8, 0xc4, 0xa0));
        fb.fill_rect(bx as i32 - 11, by as i32 - 11, 3, 1, rgb(0xf4, 0xd0, 0x40));
    } else {
        // A worker with a pole: an orange vest and a tool over the shoulder.
        let (px, py) = (bx as i32 - 4, by as i32 - 4);
        fb.fill_rect(px, py - 4, 3, 5, rgb(0xf0, 0x8a, 0x2a));
        fb.fill_rect(px, py - 7, 3, 3, palette::rgb(0xe8, 0xc4, 0xa0));
        fb.fill_rect(px, py - 7, 3, 1, rgb(0xf4, 0xd0, 0x40));
        fb.fill_rect(px, py, 1, 2, palette::rgb(0x3a, 0x3a, 0x44));
        fb.line(
            (px as f32 + 4.0, py as f32 - 3.0),
            (px as f32 + 4.0, py as f32 - 16.0),
            rgb(0x6a, 0x6e, 0x76),
        );
    }
    let _ = tex::hash2;
}

#[cfg(test)]
mod road_tests {
    use super::*;
    use crate::framebuffer::Framebuffer;

    /// A straight street (3..=18 at y=10) with a T at (10,10) going north.
    fn street_map() -> TileMap {
        let mut m = map::generate_with(3, 21, 21, Some(map::Biome::Temperate)).expect("map");
        for y in 0..m.h {
            for x in 0..m.w {
                m.with_tile_mut(x, y, |t| {
                    t.kind = map::Kind::Grass;
                    t.corner = [4; 4];
                    t.prop = map::Prop::None;
                });
            }
        }
        for x in 3..=18 {
            m.with_tile_mut(x, 10, |t| t.kind = map::Kind::Paved);
        }
        for y in 6..=10 {
            m.with_tile_mut(10, y, |t| t.kind = map::Kind::Paved);
        }
        m.wear.iter_mut().for_each(|w| *w = 0);
        m
    }

    fn painted(fb: &Framebuffer) -> usize {
        fb.px().iter().filter(|&&p| p == PAINT_WHITE).count()
    }

    /// B83: a junction is bare asphalt — a centre line through it is what made
    /// the crossings look like two strips laid over each other.
    #[test]
    fn no_marking_is_painted_inside_a_junction() {
        let m = street_map();
        assert_eq!(lane_degree(&m, 10, 10), 3, "the T is not a T");
        let cam = Camera::new(320, -180);
        let mut fb = Framebuffer::new(640, 280);
        for style in [1u8, 2] {
            draw_paint(&mut fb, &cam, &m, 10, 10, style);
            assert_eq!(painted(&fb), 0, "style {style} painted the junction tile");
        }
    }

    /// B83: the stop bar and the zebra are on the approach, at the mouth — not in
    /// the middle of the segment, and never on a tile that touches nothing.
    #[test]
    fn mouth_markings_are_at_the_mouth_only() {
        let m = street_map();
        let cam = Camera::new(320, -180);
        // The approach west of the T, whose +x side is the junction.
        let mut fb = Framebuffer::new(640, 280);
        draw_mouth(&mut fb, &cam, &m, 9, 10);
        let n = painted(&fb);
        assert!(n > 0, "the approach tile has no mouth markings");
        let (cx, _) = cam.project(9.5, 10.5, 0); // tile centre
        // Every bar sits on the junction half of the tile.
        let mut min_x = f32::MAX;
        for (i, &p) in fb.px().iter().enumerate() {
            if p == PAINT_WHITE {
                min_x = min_x.min((i % fb.w) as f32);
            }
        }
        assert!(min_x > cx - 6.0, "markings run back into the segment (x {min_x}, centre {cx})");

        // A tile two streets away from any junction gets nothing at all.
        let mut fb2 = Framebuffer::new(640, 280);
        draw_mouth(&mut fb2, &cam, &m, 16, 10);
        assert_eq!(painted(&fb2), 0, "a plain segment got a zebra");
    }

    /// B83: the renderer's lane degree agrees with the map it is looking at.
    #[test]
    fn lane_degree_counts_the_arms() {
        let m = street_map();
        assert_eq!(lane_degree(&m, 16, 10), 2);
        assert_eq!(lane_degree(&m, 10, 10), 3);
        assert_eq!(lane_degree(&m, 10, 6), 1);
        assert_eq!(lane_degree(&m, 1, 1), 0);
    }

    /// B159: the dash rhythm is one rhythm along a whole street: laid end to end
    /// in absolute coordinates the dashes are all `DASH_ON` long, `DASH_PERIOD`
    /// apart, whichever tile they fall on (a dash across a seam joins up).
    #[test]
    fn dash_phase_is_continuous_across_tiles() {
        let mut all: Vec<(f32, f32)> = Vec::new();
        for x in 3..=18 {
            for (a, b) in dash_segments(x as f32, 0.0, 1.0) {
                all.push((x as f32 + a, x as f32 + b));
            }
        }
        // Join the two halves of a dash that crosses a seam.
        let mut joined: Vec<(f32, f32)> = Vec::new();
        for seg in all {
            match joined.last_mut() {
                Some(last) if (last.1 - seg.0).abs() < 1e-4 => last.1 = seg.1,
                _ => joined.push(seg),
            }
        }
        assert!(joined.len() > 10);
        for w in joined.windows(2) {
            assert!(((w[1].0 - w[0].0) - DASH_PERIOD).abs() < 1e-3, "uneven pitch {:?}", w);
        }
        for d in &joined[1..joined.len() - 1] {
            assert!(((d.1 - d.0) - DASH_ON).abs() < 1e-3, "dash {:?} is not {DASH_ON} long", d);
        }
    }

    /// B159: no marking in a four-way junction, none in a dead end, none on a
    /// bend that is not a bend.
    #[test]
    fn crossroads_and_dead_ends_are_bare() {
        let mut m = street_map();
        for y in 11..=14 {
            m.with_tile_mut(10, y, |t| t.kind = map::Kind::Paved);
        }
        assert_eq!(lane_degree(&m, 10, 10), 4);
        let cam = Camera::new(320, -180);
        for style in [1u8, 2] {
            let mut fb = Framebuffer::new(640, 280);
            draw_paint(&mut fb, &cam, &m, 10, 10, style);
            assert_eq!(painted(&fb), 0, "style {style} painted the crossroads");
        }
        // (10,6) is the dead end of the northern arm.
        let mut fb = Framebuffer::new(640, 280);
        draw_paint(&mut fb, &cam, &m, 10, 6, 1);
        draw_mouth(&mut fb, &cam, &m, 10, 6);
        assert_eq!(painted(&fb), 0, "the dead end was painted");
    }
}
