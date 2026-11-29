//! B150 stage 2: what stands at an emergency scene — the cordon of cones and
//! yellow tape, the warning flares, the responders at work, the trolley with
//! its covered burden, the sweeper, the shattered glass and the town's
//! memorials (D118/D132).
//!
//! The sim decides *what* stands there ([`sim::emergency::SceneItem`] in the
//! crate's own terms, converted by `transitview::emergency`); this decides how
//! it looks. Everything is drawn per frame and **depth-tested** against the
//! static layer's painter plane the way the technology crews are, so a scene
//! behind a tower stays behind it, and the whole list is sorted by its painter
//! diagonal so a cone never paints over a figure standing in front of it.
//!
//! The figures are the residents' own art (`people_fig::figure_view`) in a
//! responder's coat, so an officer on scene is the same size and style as
//! everybody else on the street.

use crate::actors::actor_key;
use crate::framebuffer::{Framebuffer, Sprite};
use crate::iso::Camera;
use crate::palette::{self, Color};
use map::TileMap;
use std::cell::RefCell;
use std::sync::{Arc, Mutex};

/// What one thing at a scene is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Cone,
    Flare,
    Tape,
    Police,
    Paramedic,
    Investigator,
    Gurney,
    Covered,
    Sweeper,
    Glass,
    Memorial,
    /// B123: the fireground.
    Hydrant,
    Hose,
    Firefighter,
    FireOfficer,
    Jet,
    Steam,
    Ladder,
    Outrigger,
    Evacuee,
}

/// One thing at a scene, in world coordinates.
#[derive(Clone, Copy, Debug)]
pub struct Item {
    pub kind: Kind,
    /// Where its feet are.
    pub at: (f32, f32),
    /// The far end of a tape run (elsewhere the same as `at`).
    pub to: (f32, f32),
    /// Along the street: figures face it, the trolley runs along it.
    pub dir: (f32, f32),
    /// Animation phase, 0..1 (an officer's wave, a flare's flicker).
    pub phase: f32,
    /// What a figure is doing, in `people::Pose`'s codes; `u8::MAX` = decide
    /// from the kind.
    pub pose: u8,
    /// B123: height of `at` and `to` above the ground, in metres (a jet, the
    /// ladder, a resident on it); zero for things on the ground.
    pub lift: (f32, f32),
    /// B123: the building the item works on (its lot's anchor tile), when it
    /// has one: the scene measures that building's drawn storeys from its
    /// window panes and fits the heights on the wall to them
    /// ([`fit_to_wall`]), so the water strikes the windows that burn and the
    /// ladder reaches the real top floor.
    pub bld: Option<(i32, i32)>,
}

/// B123: heights above this many metres are on the building's wall (the
/// branch is at hand height, the turntable at 3 m) and follow its storeys.
pub const WALL_FROM_M: f32 = 3.2;

/// B123: the storey height the building is drawn at, from its window panes
/// (screen rects): the median gap between panes stacked in one column.
/// `None` when the panes don't say (fewer than two in any column).
pub fn storey_px(rects: &[crate::framebuffer::Rect]) -> Option<f32> {
    let mut cols: std::collections::BTreeMap<i32, Vec<i32>> = Default::default();
    for r in rects {
        cols.entry(r.x0).or_default().push(r.y0);
    }
    let mut gaps: Vec<i32> = Vec::new();
    for ys in cols.values_mut() {
        ys.sort_unstable();
        ys.dedup();
        for w in ys.windows(2) {
            let d = w[1] - w[0];
            if d >= 8 {
                gaps.push(d);
            }
        }
    }
    if gaps.is_empty() {
        return None;
    }
    gaps.sort_unstable();
    Some(gaps[gaps.len() / 2] as f32)
}

/// B123: scale an item's on-the-wall heights from the sim's 3 m storeys to
/// the storeys the building is drawn with (`storey` px).
pub fn fit_to_wall(it: &mut Item, storey: f32) {
    let r = storey / m_px(3.0);
    if !(0.5..2.5).contains(&r) {
        return;
    }
    // A storey up the wall is `r` sim storeys drawn: scale from the ground.
    let g = |m: f32| if m > WALL_FROM_M { m * r } else { m };
    it.lift = (g(it.lift.0), g(it.lift.1));
}

/// B123: metres to pixels up the screen, at the scale the buildings are
/// drawn (a 3 m storey is `worldscale::STOREY_PX` at the person's ratio).
pub fn m_px(m: f32) -> f32 {
    m * crate::worldscale::pick(4.0, crate::worldscale::STOREY_PX as f32 / 3.0)
}

/// B123: the screen box an item can paint, for the damage rectangles (a jet
/// or a ladder reaches high up a wall, a hose runs along the ground).
pub fn bounds(cam: &Camera, map: &TileMap, it: &Item) -> (f32, f32, f32, f32) {
    let za = map.ground_px(it.at.0, it.at.1);
    let (sx, sy) = cam.project(it.at.0, it.at.1, za);
    let (mut x0, mut y0, mut x1, mut y1) = (sx - 26.0, sy - 36.0, sx + 26.0, sy + 10.0);
    let reach = matches!(it.kind, Kind::Tape | Kind::Hose | Kind::Jet | Kind::Ladder | Kind::Evacuee | Kind::Steam);
    if reach {
        let zb = map.ground_px(it.to.0, it.to.1);
        let (tx, ty) = cam.project(it.to.0, it.to.1, zb);
        let (ha, hb) = (m_px(it.lift.0), m_px(it.lift.1));
        // A jet arcs above both ends; steam rises and spreads.
        let over = match it.kind {
            Kind::Jet => 0.22 * (hb - ha).abs() + 14.0,
            Kind::Steam => 44.0,
            _ => 0.0,
        };
        let spread = match it.kind {
            Kind::Steam => 30.0,
            Kind::Jet => 14.0,
            _ => 8.0,
        };
        x0 = x0.min(tx - spread).min(sx - spread);
        x1 = x1.max(tx + spread).max(sx + spread);
        y0 = y0.min(ty - hb - over - 18.0).min(sy - ha - over - 18.0);
        y1 = y1.max(ty + 10.0);
        if it.kind == Kind::Jet {
            // The drops fall from the strike, up to 60 px down the wall.
            y1 = y1.max(ty - hb + 4.0 + (hb * 0.6).min(60.0) + 3.0);
        }
    }
    if it.kind == Kind::Outrigger {
        x0 -= 20.0;
        x1 += 20.0;
        y1 += 10.0;
    }
    (x0, y0, x1, y1)
}

/// Draw a whole scene list. `tint` is the ambient light (day: white, night:
/// the blue the rest of the frame is tinted with) and `glow` how strong the
/// window light is (0..1) — a flare burns brighter against a dark street.
pub fn draw(
    fb: &mut Framebuffer,
    cam: &Camera,
    map: &TileMap,
    items: &[Item],
    depth: &[u16],
    tint: [f32; 3],
    glow: f32,
) {
    if items.is_empty() {
        return;
    }
    // Painter order inside the scene: nearer (bigger diagonal) last, so a
    // figure paints over the cone behind it and under the tape in front.
    let mut order: Vec<(u16, usize)> = items
        .iter()
        .enumerate()
        .map(|(i, it)| (actor_key(it.at.0.floor() as i32, it.at.1.floor() as i32), i))
        .collect();
    order.sort_by_key(|&(k, i)| (k, i));
    for (_, i) in order {
        one(fb, cam, map, &items[i], depth, tint, glow);
    }
}

/// One pixel through the static layer's depth plane: a scene is a thing in the
/// world, so a house in front of it hides it.
#[inline]
fn put_d(fb: &mut Framebuffer, depth: &[u16], key: u16, x: i32, y: i32, c: Color) {
    let clip = fb.clip();
    if x < clip.x0 || x >= clip.x1 || y < clip.y0 || y >= clip.y1 {
        return;
    }
    let i = y as usize * fb.w + x as usize;
    if depth.get(i).is_some_and(|d| *d > key) {
        return;
    }
    fb.put(x, y, c);
}

/// The same, alpha-blended (a flare's glow, a shadow on the road).
#[inline]
fn put_a(fb: &mut Framebuffer, depth: &[u16], key: u16, x: i32, y: i32, c: Color, cov: f32) {
    if cov <= 0.0 {
        return;
    }
    let clip = fb.clip();
    if x < clip.x0 || x >= clip.x1 || y < clip.y0 || y >= clip.y1 {
        return;
    }
    let i = y as usize * fb.w + x as usize;
    if depth.get(i).is_some_and(|d| *d > key) {
        return;
    }
    fb.put_blended(x, y, c, cov.min(1.0));
}

/// The ambient tint applied to one colour (what `light::lut` does, per pixel,
/// without building a table a frame).
#[inline]
fn tinted(c: Color, t: [f32; 3]) -> Color {
    let r = (palette::r(c) as f32 * t[0]).clamp(0.0, 255.0) as u32;
    let g = (palette::g(c) as f32 * t[1]).clamp(0.0, 255.0) as u32;
    let b = (palette::b(c) as f32 * t[2]).clamp(0.0, 255.0) as u32;
    palette::rgb(r as u8, g as u8, b as u8)
}

/// The sprite cache: the responders and the trolley are drawn procedurally,
/// and the wallpaper would rebuild them thirty times a second otherwise.
/// Keyed by what they are and the light they are drawn in (which changes a
/// handful of times a day).
type Sprites = Arc<Mutex<Vec<(u64, [u8; 3], Arc<Sprite>)>>>;

thread_local! {
    static SPRITES: RefCell<Sprites> = RefCell::new(Sprites::default());
}

/// B269: this thread's sprite cache, to lend to the composite's workers. A sprite keeps the exact
/// tint it was built with for the whole quantised step, so a second cache, filled at another
/// moment, could hold other pixels: the workers must read this one.
pub(crate) fn shared_sprites() -> Sprites {
    SPRITES.with(|c| c.borrow().clone())
}

/// B269: use `s` as this thread's cache from now on.
pub(crate) fn adopt_sprites(s: &Sprites) {
    SPRITES.with(|c| {
        let mut c = c.borrow_mut();
        if !Arc::ptr_eq(&c, s) {
            *c = s.clone();
        }
    });
}

/// The light a cached sprite was built in, to a hundredth of a step: coarse
/// enough that a slowly moving sun does not rebuild every figure each frame,
/// fine enough that the tint it was baked with is the tint it is drawn with.
fn quant(t: [f32; 3]) -> [u8; 3] {
    [
        (t[0].clamp(0.0, 4.0) * 64.0).round() as u8,
        (t[1].clamp(0.0, 4.0) * 64.0).round() as u8,
        (t[2].clamp(0.0, 4.0) * 64.0).round() as u8,
    ]
}

/// Build (or fetch) a sprite under `key` and hand it to `f`.
fn with_sprite(key: u64, tint: [f32; 3], build: impl FnOnce() -> Sprite, f: impl FnOnce(&Sprite)) {
    let q = quant(tint);
    let cache = shared_sprites();
    let find = || {
        let c = cache.lock().unwrap_or_else(|e| e.into_inner());
        c.iter().find(|(k, t, _)| *k == key && *t == q).map(|(_, _, s)| s.clone())
    };
    let s = match find() {
        Some(s) => s,
        None => {
            let mut s = build();
            for p in s.px.iter_mut() {
                if *p != palette::TRANSPARENT {
                    *p = tinted(*p, tint);
                }
            }
            let s = Arc::new(s);
            let mut c = cache.lock().unwrap_or_else(|e| e.into_inner());
            // Another worker may have built the same one meanwhile: keep the first.
            if let Some((_, _, had)) = c.iter().find(|(k, t, _)| *k == key && *t == q) {
                had.clone()
            } else {
                if c.len() > 384 {
                    c.remove(0);
                }
                c.push((key, q, s.clone()));
                s
            }
        }
    };
    f(&s);
}

/// The four views of a figure: facing right or left, front or back (the same
/// rule `render::people` uses — +x runs down-right, +y down-left).
fn view_of(dir: u8) -> (bool, bool) {
    match dir % 4 {
        0 => (false, false),
        1 => (true, false),
        2 => (true, true),
        _ => (false, true),
    }
}

/// Which of the four sprite views a world direction needs.
fn dir_code(d: (f32, f32)) -> u8 {
    if d.0.abs() >= d.1.abs() {
        if d.0 >= 0.0 {
            0
        } else {
            2
        }
    } else if d.1 >= 0.0 {
        1
    } else {
        3
    }
}

/// The responder's coat by role: navy for the police, hi-vis for the crews,
/// a pale shirt for the investigator taking notes.
fn coat_of(kind: Kind) -> u8 {
    match kind {
        Kind::Police => 12,
        Kind::Paramedic => 8,
        Kind::Investigator => 4,
        _ => 9,
    }
}

fn pose_of(kind: Kind) -> u8 {
    match kind {
        Kind::Police => crate::people::POSE_WAVE,
        Kind::Paramedic | Kind::Sweeper => crate::people::POSE_WORK,
        _ => crate::people::POSE_STAND,
    }
}

fn one(fb: &mut Framebuffer, cam: &Camera, map: &TileMap, it: &Item, depth: &[u16], tint: [f32; 3], glow: f32) {
    let z = map.ground_px(it.at.0, it.at.1);
    let (sx, sy) = cam.project(it.at.0, it.at.1, z);
    let key = actor_key(it.at.0.floor() as i32, it.at.1.floor() as i32);
    match it.kind {
        Kind::Cone => cone(fb, depth, key, sx, sy, tint),
        Kind::Flare => flare(fb, depth, key, sx, sy, it.phase, tint, glow),
        Kind::Tape => tape(fb, cam, map, it, depth, tint),
        Kind::Glass => glass(fb, depth, key, sx, sy, tint),
        Kind::Memorial => memorial(fb, depth, key, sx, sy, it.phase, tint),
        Kind::Gurney => gurney(fb, depth, key, sx, sy, it.dir, it.phase, tint, false),
        Kind::Covered => gurney(fb, depth, key, sx, sy, it.dir, it.phase, tint, true),
        Kind::Police | Kind::Paramedic | Kind::Investigator | Kind::Sweeper => {
            figure(fb, depth, key, sx, sy, it, tint)
        }
        Kind::Hydrant => hydrant(fb, depth, key, sx, sy, tint),
        Kind::Hose => hose(fb, cam, map, it, depth, tint),
        Kind::Firefighter | Kind::FireOfficer => firefighter(fb, depth, key, sx, sy, it, tint),
        Kind::Jet => jet(fb, cam, map, it, depth, tint, glow),
        Kind::Steam => steam(fb, cam, map, it, depth, fire_lit(tint, glow)),
        Kind::Ladder => ladder(fb, cam, map, it, depth, tint),
        Kind::Outrigger => outrigger(fb, cam, map, it, depth, tint),
        Kind::Evacuee => evacuee(fb, cam, map, it, depth, tint),
    }
}

/// A traffic cone: an orange taper with a white reflective band and a dark
/// base, big enough to be picked out of a phone-sized picture.
fn cone(fb: &mut Framebuffer, depth: &[u16], key: u16, x: f32, y: f32, tint: [f32; 3]) {
    let (cx, cy) = (x.round() as i32, y.round() as i32);
    let body = tinted(palette::rgb(0xe0, 0x5c, 0x16), tint);
    let lit = tinted(palette::rgb(0xf8, 0x8c, 0x36), tint);
    let dark = tinted(palette::rgb(0x8c, 0x34, 0x0e), tint);
    let band = tinted(palette::rgb(0xf4, 0xf0, 0xe6), tint);
    let base = tinted(palette::rgb(0x36, 0x32, 0x30), tint);
    // Its own little shadow on the road.
    for dx in -3..=3 {
        put_a(fb, depth, key, cx + dx, cy, tinted(palette::rgb(0x10, 0x10, 0x14), tint), 0.30);
    }
    const H: i32 = 9;
    for i in 0..H {
        let yy = cy - H + i;
        let w = 1 + (4 * i) / (H - 1);
        for dx in -w..=w {
            let c = if i >= 5 && i <= 6 && dx.abs() < w {
                band
            } else if dx <= -w + 1 {
                lit
            } else if dx >= w - 1 {
                dark
            } else {
                body
            };
            put_d(fb, depth, key, cx + dx, yy, c);
        }
    }
    for dx in -5..=5 {
        put_d(fb, depth, key, cx + dx, cy - 1, base);
        put_d(fb, depth, key, cx + dx, cy, base);
    }
}

/// A warning flare: a glowing ember on the road that flickers, with the light
/// it throws on the tarmac (brighter the darker the street).
fn flare(fb: &mut Framebuffer, depth: &[u16], key: u16, x: f32, y: f32, phase: f32, tint: [f32; 3], glow: f32) {
    let (cx, cy) = (x.round() as i32, y.round() as i32);
    let f = 0.45 + 0.55 * (phase * std::f32::consts::TAU).sin().abs();
    let halo = tinted(palette::rgb(0xff, 0x6a, 0x14), tint);
    let reach = 5.0 + 3.5 * glow;
    for dy in -4i32..=2 {
        for dx in -7i32..=7 {
            let d = ((dx as f32) / reach).powi(2) + ((dy as f32) / (reach * 0.62)).powi(2);
            if d <= 1.0 {
                let a = (0.12 + 0.55 * f * (1.0 - d).powf(1.4)) * (0.6 + 0.4 * glow);
                put_a(fb, depth, key, cx + dx, cy + dy, halo, a);
            }
        }
    }
    // The flare itself: a red stick on the road with a white-hot head.
    let hot = tinted(palette::rgb(0xff, 0xf6, 0xd8), tint);
    let ember = tinted(palette::rgb(0xff, 0x9a, 0x2e), tint);
    let red = tinted(palette::rgb(0xd8, 0x3a, 0x12), tint);
    let holder = tinted(palette::rgb(0x30, 0x2a, 0x28), tint);
    for dx in -1i32..=1 {
        put_d(fb, depth, key, cx + dx, cy, holder);
    }
    put_d(fb, depth, key, cx - 1, cy - 1, red);
    put_d(fb, depth, key, cx, cy - 1, if f > 0.5 { hot } else { ember });
    put_d(fb, depth, key, cx + 1, cy - 1, red);
    put_d(fb, depth, key, cx, cy - 2, if f > 0.7 { hot } else { ember });
    put_d(fb, depth, key, cx - 1, cy - 2, ember);
    put_d(fb, depth, key, cx + 1, cy - 2, ember);
}

/// Yellow barrier tape strung between two points, sagging in the middle, with
/// the black print on it.
fn tape(fb: &mut Framebuffer, cam: &Camera, map: &TileMap, it: &Item, depth: &[u16], tint: [f32; 3]) {
    const LIFT: f32 = 8.0;
    let za = map.ground_px(it.at.0, it.at.1);
    let zb = map.ground_px(it.to.0, it.to.1);
    let a = cam.project(it.at.0, it.at.1, za);
    let b = cam.project(it.to.0, it.to.1, zb);
    // Both ends at tape height, the middle sagging a little under its own
    // weight: that is what makes a line of tape read as strung, not painted.
    let ax = a.0;
    let ay = a.1 - LIFT;
    let bx = b.0;
    let by = b.1 - LIFT;
    let mx = (ax + bx) * 0.5;
    let my = (ay + by) * 0.5 + 2.5;
    let yellow = tinted(palette::rgb(0xf6, 0xdc, 0x36), tint);
    let ink = tinted(palette::rgb(0x24, 0x24, 0x28), tint);
    let n = (((bx - ax).abs() + (by - ay).abs()) as i32).max(2);
    for k in 0..=n {
        let t = k as f32 / n as f32;
        let u = 1.0 - t;
        let px = u * u * ax + 2.0 * u * t * mx + t * t * bx;
        let py = u * u * ay + 2.0 * u * t * my + t * t * by;
        let (ix, iy) = (px.round() as i32, py.round() as i32);
        // The tape's own depth is the midpoint of its run.
        let dx = it.at.0 + (it.to.0 - it.at.0) * t;
        let dy = it.at.1 + (it.to.1 - it.at.1) * t;
        let key = actor_key(dx.floor() as i32, dy.floor() as i32);
        put_d(fb, depth, key, ix, iy, if k % 7 < 3 { ink } else { yellow });
        put_d(fb, depth, key, ix, iy + 1, tinted(palette::rgb(0xc4, 0xa8, 0x24), tint));
    }
}

/// Shattered glass on the road: a scatter of bright slivers.
fn glass(fb: &mut Framebuffer, depth: &[u16], key: u16, x: f32, y: f32, tint: [f32; 3]) {
    let (cx, cy) = (x.round() as i32, y.round() as i32);
    let clear = tinted(palette::rgb(0xd8, 0xea, 0xf2), tint);
    let spark = tinted(palette::rgb(0xff, 0xff, 0xff), tint);
    for (dx, dy, c) in [
        (-3i32, 0i32, clear),
        (-1, 1, spark),
        (1, -1, clear),
        (3, 0, clear),
        (0, 2, tinted(palette::rgb(0xb8, 0xd4, 0xe4), tint)),
        (2, 2, clear),
        (-2, -1, spark),
    ] {
        put_d(fb, depth, key, cx + dx, cy + dy, c);
    }
}

/// A responder: the residents' own figure in a responder's coat, at the same
/// size as everybody else on the street.
fn figure(fb: &mut Framebuffer, depth: &[u16], key: u16, x: f32, y: f32, it: &Item, tint: [f32; 3]) {
    let pose = if it.pose == u8::MAX { pose_of(it.kind) } else { it.pose };
    let frames = crate::people::kind_frames(pose).max(1);
    let frame = ((it.phase * frames as f32) as usize).min(frames - 1);
    let tone = coat_of(it.kind);
    let code = dir_code(it.dir);
    let (mirror, away) = view_of(code);
    let k = ((pose as u64) << 40) | ((tone as u64) << 32) | ((frame as u64) << 24) | ((mirror as u64) << 16) | ((away as u64) << 8) | it.kind as u64;
    with_sprite(
        k,
        tint,
        || crate::people_fig::figure_view(pose, tone, frame, false, mirror, away),
        |s| {
            let (ix, iy) = (x.round() as i32 - s.ax, y.round() as i32 - s.ay);
            fb.blit_sprite_depth(s, ix, iy, key, depth);
            // An investigator's notepad, held at chest height where the hand
            // is — not up by the head, where it read as a hat.
            if it.kind == Kind::Investigator {
                let (nx, ny) = (x.round() as i32 + if mirror { -6 } else { 3 }, y.round() as i32 - 8);
                let pad = tinted(palette::rgb(0xf6, 0xf2, 0xe6), tint);
                for dx in 0..3 {
                    put_d(fb, depth, key, nx + dx, ny, pad);
                    put_d(fb, depth, key, nx + dx, ny + 1, if dx == 2 { tinted(palette::rgb(0x8a, 0x94, 0xa4), tint) } else { pad });
                }
                put_d(fb, depth, key, nx + 3, ny + 2, tinted(palette::rgb(0x36, 0x3a, 0x42), tint));
            }
        },
    );
}

/// The trolley: a stretcher on its wheels with the patient on it — under a
/// draped privacy sheet when somebody died (`sheeted`), otherwise blanket and
/// a face. Drawn along the street, so it lies where it was put down.
fn gurney(
    fb: &mut Framebuffer,
    depth: &[u16],
    key: u16,
    x: f32,
    y: f32,
    dir: (f32, f32),
    _phase: f32,
    tint: [f32; 3],
    sheeted: bool,
) {
    let code = dir_code(dir);
    let mirror = code == 2 || code == 3;
    let k = 0x6E_00_00_00_0000_0000u64 ^ (sheeted as u64) << 40 | ((code as u64) << 32);
    with_sprite(
        k,
        tint,
        || trolley_sprite(sheeted, mirror),
        |s| {
            let (ix, iy) = (x.round() as i32 - s.ax, y.round() as i32 - s.ay);
            fb.blit_sprite_depth(s, ix, iy, key, depth);
        },
    );
}

/// The trolley's art: `mirror` turns it the other way along the street.
fn trolley_sprite(sheeted: bool, mirror: bool) -> Sprite {
    // A stretcher seen from the side, running left-right with the iso slope.
    let w = 26i32;
    let h = 16i32;
    let mut s = Sprite::new(w as usize, h as usize);
    let mut put = |s: &mut Sprite, x: i32, y: i32, c: Color| {
        let x = if mirror { w - 1 - x } else { x };
        if x >= 0 && x < w && y >= 0 && y < h {
            s.set(x as usize, y as usize, c);
        }
    };
    let frame = palette::rgb(0xb8, 0xc0, 0xcc);
    let frame_d = palette::rgb(0x74, 0x7c, 0x8a);
    let rubber = palette::rgb(0x24, 0x26, 0x2c);
    let sheet = palette::rgb(0xf2, 0xf0, 0xe8);
    let sheet_d = palette::rgb(0xcc, 0xc8, 0xbe);
    let blanket = palette::rgb(0x8f, 0xbe, 0xb4);
    let skin = palette::rgb(0xe6, 0xc2, 0x9c);
    // Wheels on the ground (row 14-15) and the legs up to the cot.
    for cx in [5i32, 19] {
        for dy in -2..=1 {
            for dx in -2..=1 {
                if dx * dx + dy * dy <= 4 {
                    put(&mut s, cx + dx, 14 + dy, rubber);
                }
            }
        }
        put(&mut s, cx, 11, frame_d);
        put(&mut s, cx, 12, frame_d);
    }
    // The cot: a bar along the street with a lip.
    for x in 2..24 {
        put(&mut s, x, 9, frame);
        put(&mut s, x, 10, frame_d);
    }
    for x in 2..24 {
        put(&mut s, x, 8, frame_d);
    }
    // Handles at both ends.
    for x in [0usize, 1, 24, 25] {
        put(&mut s, x as i32, 8, frame);
        put(&mut s, x as i32, 7, frame);
    }
    if sheeted {
        // The privacy sheet: a draped mound with a fold down its length and a
        // darker hem where it meets the cot.
        for x in 4..22 {
            let t = (x - 4) as f32 / 17.0;
            let dome = (1.0 - ((t - 0.5) * 2.0).powi(2)).max(0.0);
            let top = 8 - (dome * 4.0).round() as i32;
            for y in top..9 {
                let c = if y == top { sheet } else if y >= 8 { sheet_d } else { sheet };
                put(&mut s, x, y, c);
            }
            if x % 5 == 0 {
                put(&mut s, x, top + 1, sheet_d);
            }
        }
    } else {
        // Blanket and a head at the raised end.
        for x in 6..21 {
            put(&mut s, x, 7, blanket);
            put(&mut s, x, 8, palette::rgb(0x6f, 0x9c, 0x94));
        }
        for (dx, dy) in [(0i32, 0i32), (1, 0), (0, 1), (1, 1), (2, 1), (-1, 1)] {
            put(&mut s, 7 + dx, 5 + dy, skin);
        }
        put(&mut s, 6, 6, palette::rgb(0x3a, 0x2c, 0x22));
        put(&mut s, 6, 5, palette::rgb(0x3a, 0x2c, 0x22));
    }
    s.set_anchor(if mirror { w - 13 } else { 13 }, 15);
    s
}

/// The town's memorial: a plaque on a post, or a bench to sit at.
fn memorial(fb: &mut Framebuffer, depth: &[u16], key: u16, x: f32, y: f32, kind: f32, tint: [f32; 3]) {
    let (cx, cy) = (x.round() as i32, y.round() as i32);
    let bench = kind >= 0.5;
    if bench {
        let wood = tinted(palette::rgb(0x9a, 0x64, 0x38), tint);
        let wood_d = tinted(palette::rgb(0x64, 0x40, 0x22), tint);
        let iron = tinted(palette::rgb(0x36, 0x3a, 0x40), tint);
        for dx in -8i32..=8 {
            put_d(fb, depth, key, cx + dx, cy - 1, wood);
            put_d(fb, depth, key, cx + dx, cy, wood_d);
            put_d(fb, depth, key, cx + dx, cy - 6, wood);
            put_d(fb, depth, key, cx + dx, cy - 5, wood_d);
        }
        for dx in [-7i32, 6] {
            for dy in -6..0 {
                put_d(fb, depth, key, cx + dx, cy + dy, iron);
            }
        }
        for dx in -8i32..=8 {
            put_d(fb, depth, key, cx + dx, cy - 7, wood_d);
        }
    } else {
        let post = tinted(palette::rgb(0x5a, 0x60, 0x68), tint);
        let plate = tinted(palette::rgb(0xd8, 0xd2, 0xc0), tint);
        let ink = tinted(palette::rgb(0x40, 0x44, 0x4c), tint);
        for dy in -10i32..0 {
            put_d(fb, depth, key, cx, cy + dy, post);
            put_d(fb, depth, key, cx + 1, cy + dy, tinted(palette::rgb(0x44, 0x48, 0x50), tint));
        }
        for dx in -4i32..=4 {
            for dy in -16..-10 {
                put_d(fb, depth, key, cx + dx, cy + dy, plate);
            }
        }
        for dx in -3i32..=3 {
            put_d(fb, depth, key, cx + dx, cy - 14, ink);
            put_d(fb, depth, key, cx + dx, cy - 12, ink);
        }
        for dx in -5i32..=5 {
            put_d(fb, depth, key, cx + dx, cy - 1, tinted(palette::rgb(0x4a, 0x4e, 0x56), tint));
        }
    }
}

// ---------------------------------------------------------------------------
// B123: the fireground
// ---------------------------------------------------------------------------

/// A world point `lift` metres up, on the screen.
fn up(cam: &Camera, map: &TileMap, p: (f32, f32), lift: f32) -> (f32, f32) {
    let z = map.ground_px(p.0, p.1);
    let (x, y) = cam.project(p.0, p.1, z);
    (x, y - m_px(lift))
}

/// The depth key of the ground under a world point.
fn key_at(p: (f32, f32)) -> u16 {
    actor_key(p.0.floor() as i32, p.1.floor() as i32)
}

/// A kerbside fire hydrant: a red pillar with a cap and two side outlets.
fn hydrant(fb: &mut Framebuffer, depth: &[u16], key: u16, x: f32, y: f32, tint: [f32; 3]) {
    let (cx, cy) = (x.round() as i32, y.round() as i32);
    let red = tinted(palette::rgb(0xd0, 0x26, 0x20), tint);
    let lit = tinted(palette::rgb(0xf0, 0x5a, 0x40), tint);
    let dark = tinted(palette::rgb(0x7a, 0x14, 0x12), tint);
    for dy in 0..7 {
        put_d(fb, depth, key, cx - 1, cy - dy, lit);
        put_d(fb, depth, key, cx, cy - dy, red);
        put_d(fb, depth, key, cx + 1, cy - dy, dark);
    }
    for dx in -2..=2 {
        put_d(fb, depth, key, cx + dx, cy - 7, red);
    }
    put_d(fb, depth, key, cx, cy - 8, lit);
    put_d(fb, depth, key, cx - 2, cy - 4, red);
    put_d(fb, depth, key, cx + 2, cy - 4, dark);
    for dx in -2..=2 {
        put_a(fb, depth, key, cx + dx, cy + 1, tinted(palette::rgb(0x10, 0x10, 0x14), tint), 0.3);
    }
}

/// A hose on the ground: a supply line (`phase` 1) is a fat pale canvas
/// line, an attack line a thinner red one. It snakes a little, the way a
/// charged hose lies.
fn hose(fb: &mut Framebuffer, cam: &Camera, map: &TileMap, it: &Item, depth: &[u16], tint: [f32; 3]) {
    let a = up(cam, map, it.at, 0.0);
    let b = up(cam, map, it.to, 0.0);
    let supply = it.phase >= 0.5;
    let (c, cd) = if supply {
        (tinted(palette::rgb(0xec, 0xe4, 0xcc), tint), tinted(palette::rgb(0xa8, 0xa0, 0x88), tint))
    } else {
        (tinted(palette::rgb(0xd8, 0x30, 0x28), tint), tinted(palette::rgb(0x84, 0x1a, 0x16), tint))
    };
    let len = ((b.0 - a.0).abs() + (b.1 - a.1).abs()).max(1.0);
    let n = len as i32 + 1;
    // Perpendicular on screen, for the snake.
    let (dx, dy) = ((b.0 - a.0) / len, (b.1 - a.1) / len);
    let (px, py) = (-dy, dx);
    for k in 0..=n {
        let t = k as f32 / n as f32;
        let wob = (t * std::f32::consts::PI * 2.0).sin() * (len * 0.04).min(3.0) * (t * (1.0 - t) * 4.0);
        let x = a.0 + (b.0 - a.0) * t + px * wob;
        let y = a.1 + (b.1 - a.1) * t + py * wob;
        let w = it.at.0 + (it.to.0 - it.at.0) * t;
        let h = it.at.1 + (it.to.1 - it.at.1) * t;
        let key = key_at((w, h));
        let (ix, iy) = (x.round() as i32, y.round() as i32);
        put_d(fb, depth, key, ix, iy - 1, c);
        put_d(fb, depth, key, ix, iy, cd);
        if supply {
            put_d(fb, depth, key, ix + 1, iy - 1, c);
            put_d(fb, depth, key, ix + 1, iy, cd);
        }
    }
}

/// A firefighter: the residents' figure, recoloured into turnout gear (tan
/// coat and trousers with reflective bands) and a helmet — black for the
/// crew, white for the officer. Holding the branch, a short brass nozzle
/// points at the building.
fn firefighter(fb: &mut Framebuffer, depth: &[u16], key: u16, x: f32, y: f32, it: &Item, tint: [f32; 3]) {
    let pose = if it.pose == u8::MAX { crate::people::POSE_STAND } else { it.pose };
    let frames = crate::people::kind_frames(pose).max(1);
    let frame = ((it.phase * frames as f32) as usize).min(frames - 1);
    let code = dir_code(it.dir);
    let (mirror, away) = view_of(code);
    let officer = it.kind == Kind::FireOfficer;
    let k = 0xF1_00_0000_0000_0000u64 | ((pose as u64) << 40) | ((frame as u64) << 24) | ((mirror as u64) << 16) | ((away as u64) << 8) | officer as u64;
    with_sprite(
        k,
        tint,
        || turnout_sprite(pose, frame, mirror, away, officer),
        |s| {
            let (ix, iy) = (x.round() as i32 - s.ax, y.round() as i32 - s.ay);
            fb.blit_sprite_depth(s, ix, iy, key, depth);
        },
    );
}

/// The firefighter's sprite: the figure in tone 2 (the sunny coat), the coat,
/// sleeves and trousers taken to turnout tan with two reflective bands, and
/// a helmet with a brim on the head.
fn turnout_sprite(pose: u8, frame: usize, mirror: bool, away: bool, officer: bool) -> Sprite {
    let mut s = crate::people_fig::figure_view(pose, 2, frame, false, mirror, away);
    let coat = crate::people::coat(2);
    let trou = crate::people::trousers(2);
    let gear = palette::rgb(0xc8, 0xa2, 0x3c);
    let gear_d = palette::rgb(0x8e, 0x70, 0x24);
    let band = palette::rgb(0xf4, 0xf6, 0x9a);
    // The coat's own shades (lit, plain, dark) and the trousers map to gear.
    let shades = [palette::shade(coat, 1.14), coat, palette::shade(coat, 0.74), palette::shade(coat, 0.86)];
    let mut top = usize::MAX;
    let mut bottom = 0usize;
    for y in 0..s.h {
        for x in 0..s.w {
            let p = s.get(x, y);
            if p == palette::TRANSPARENT {
                continue;
            }
            top = top.min(y);
            bottom = bottom.max(y);
            if shades.contains(&p) {
                s.set(x, y, if p == shades[2] { gear_d } else { gear });
            } else if p == trou || p == palette::shade(trou, 0.8) || p == palette::shade(trou, 0.86) {
                s.set(x, y, gear_d);
            }
        }
    }
    if top == usize::MAX {
        return s;
    }
    // Reflective bands: one at the coat's hem, one on the trousers.
    let h = bottom - top + 1;
    for &fy in &[0.58f32, 0.82] {
        let yy = top + (h as f32 * fy) as usize;
        for x in 0..s.w {
            let p = s.get(x, yy);
            if p == gear || p == gear_d {
                s.set(x, yy, band);
            }
        }
    }
    // The helmet: over the top three rows of the head, with a brim.
    let helmet = if officer { palette::rgb(0xf4, 0xf4, 0xf0) } else { palette::rgb(0x22, 0x22, 0x26) };
    let shine = if officer { palette::rgb(0xff, 0xff, 0xff) } else { palette::rgb(0x5a, 0x5c, 0x66) };
    let mut cols: Vec<usize> = (0..s.w).filter(|&x| s.get(x, top) != palette::TRANSPARENT).collect();
    if cols.is_empty() {
        cols.push(s.w / 2);
    }
    let (c0, c1) = (*cols.first().unwrap(), *cols.last().unwrap());
    for dy in 0..2 {
        for x in c0..=c1 {
            s.set(x, top + dy, if dy == 0 && x == c0 + 1 { shine } else { helmet });
        }
    }
    // The brim, a pixel wider each side (the sprite may need to grow).
    let yb = top + 2;
    for x in c0.saturating_sub(1)..=(c1 + 1).min(s.w - 1) {
        s.set(x, yb, palette::shade(helmet, 0.8));
    }
    // A brass branch held at the chest, pointing the way they face.
    if pose == crate::people::POSE_CARRY {
        let yy = top + (h as f32 * 0.42) as usize;
        let brass = palette::rgb(0xe0, 0xb8, 0x48);
        let dark = palette::rgb(0x30, 0x30, 0x34);
        let reach: Vec<usize> = if mirror { (0..c0.min(3)).rev().collect() } else { ((c1 + 1).min(s.w)..s.w).collect() };
        for (i, &x) in reach.iter().take(3).enumerate() {
            s.set(x, yy, if i == 2 { brass } else { dark });
        }
    }
    s
}

/// The water: a stream from the branch to the wall. It leaves the nozzle
/// in a tight white-blue rope, arcs above the line between the ends (water
/// is thrown up and falls onto the target), breaks into slugs that travel
/// along it (`phase`), and spreads into spray where it strikes, with drops
/// falling below.
fn jet(fb: &mut Framebuffer, cam: &Camera, map: &TileMap, it: &Item, depth: &[u16], tint: [f32; 3], glow: f32) {
    // At night the water catches the blaze's light rather than going navy.
    let tint = fire_lit(tint, glow);
    let a = up(cam, map, it.at, it.lift.0);
    let b = up(cam, map, it.to, it.lift.1);
    // The arc's apex above the higher end.
    let rise = (a.1 - b.1).abs() * 0.22 + 10.0;
    let c = ((a.0 + b.0) * 0.5 + (b.0 - a.0) * 0.18, a.1.min(b.1) - rise);
    let core = tinted(palette::rgb(0xf4, 0xfa, 0xff), tint);
    let body = tinted(palette::rgb(0xb4, 0xd8, 0xf0), tint);
    let edge = tinted(palette::rgb(0x7c, 0xb0, 0xd8), tint);
    let n = (((b.0 - a.0).abs() + (b.1 - a.1).abs() + rise) * 1.2) as i32 + 4;
    let key_a = key_at(it.at);
    let key_b = key_at(it.to);
    // The stream is the nearer of its two ends in depth while it rises, the
    // wall's at the end: a building in front of the branch still hides it.
    let night = (glow - 0.3).max(0.0);
    for k in 0..=n {
        let t = k as f32 / n as f32;
        let u = 1.0 - t;
        let x = u * u * a.0 + 2.0 * u * t * c.0 + t * t * b.0;
        let y = u * u * a.1 + 2.0 * u * t * c.1 + t * t * b.1;
        // Slugs: the rope thins in moving gaps further out.
        let slug = ((t * 9.0 - it.phase * 3.0).rem_euclid(1.0)) < 0.78 || t < 0.25;
        if !slug {
            continue;
        }
        let key = if t < 0.5 { key_a.max(key_b) } else { key_b };
        let (ix, iy) = (x.round() as i32, y.round() as i32);
        let w = if t < 0.3 { 1 } else if t < 0.75 { 2 } else { 3 };
        put_a(fb, depth, key, ix, iy, core, 0.95);
        put_a(fb, depth, key, ix, iy + 1, body, 0.85);
        if w >= 2 {
            put_a(fb, depth, key, ix + 1, iy, body, 0.75);
            put_a(fb, depth, key, ix, iy - 1, edge, 0.55 + night * 0.3);
        }
        if w >= 3 {
            put_a(fb, depth, key, ix - 1, iy + 1, edge, 0.5);
            put_a(fb, depth, key, ix + 1, iy + 2, edge, 0.45);
        }
    }
    // Spray at the wall and drops falling below it.
    let (bx, by) = (b.0.round() as i32, b.1.round() as i32);
    for i in 0..22 {
        let h = hash3(i, (it.to.0 * 31.0) as i32, (it.to.1 * 17.0) as i32);
        let ang = h * std::f32::consts::TAU;
        let r = 2.0 + 7.0 * hash3(i, 7, 11);
        let px = bx + (ang.cos() * r) as i32;
        let py = by + (ang.sin() * r * 0.7) as i32;
        let on = ((h * 5.0 + it.phase * 2.0).fract()) < 0.6;
        if on {
            put_a(fb, depth, key_b, px, py, core, 0.7);
        }
    }
    for i in 0..10 {
        let f = (it.phase + i as f32 * 0.1).fract();
        let dx = ((hash3(i, 3, 5) - 0.5) * 10.0) as i32;
        let dy = (f * (m_px(it.lift.1) * 0.6).min(60.0)) as i32;
        put_a(fb, depth, key_b, bx + dx, by + 4 + dy, body, 0.6 * (1.0 - f));
    }
}

fn hash3(a: i32, b: i32, c: i32) -> f32 {
    let mut h = (a as u32).wrapping_mul(0x9E37_79B9) ^ (b as u32).wrapping_mul(0x85EB_CA6B) ^ (c as u32).wrapping_mul(0xC2B2_AE35);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    (h & 0xFFFF) as f32 / 65535.0
}

/// Steam and wet grey smoke where the water strikes: soft two-tone puffs
/// that rise and swell over `phase` (no dither, D151), three a cycle.
/// B123: the ambient tint pulled towards the fire's warm light after dark
/// (water and steam beside a blaze are lit by it).
fn fire_lit(tint: [f32; 3], glow: f32) -> [f32; 3] {
    let k = ((glow - 0.3) / 0.5).clamp(0.0, 1.0) * 0.7;
    let warm = [1.0, 0.82, 0.62];
    [tint[0] + (warm[0] - tint[0]) * k, tint[1] + (warm[1] - tint[1]) * k, tint[2] + (warm[2] - tint[2]) * k]
}

fn steam(fb: &mut Framebuffer, cam: &Camera, map: &TileMap, it: &Item, depth: &[u16], tint: [f32; 3]) {
    let b = up(cam, map, it.to, it.lift.1);
    let key = key_at(it.to);
    let pale = tinted(palette::rgb(0xec, 0xee, 0xf0), tint);
    let grey = tinted(palette::rgb(0xb6, 0xba, 0xc0), tint);
    for k in 0..3 {
        let f = (it.phase + k as f32 / 3.0).fract();
        let r = 3.0 + f * 9.0;
        let cx = b.0 + (k as f32 - 1.0) * 4.0 + f * 6.0;
        let cy = b.1 - 4.0 - f * 34.0;
        let a = 0.55 * (1.0 - f).powf(0.8);
        let ri = r.ceil() as i32;
        for dy in -ri..=ri {
            for dx in -ri..=ri {
                let d = ((dx * dx + dy * dy) as f32).sqrt() / r;
                if d > 1.0 {
                    continue;
                }
                let c = if dy < 0 && d < 0.75 { pale } else { grey };
                put_a(fb, depth, key, cx as i32 + dx, cy as i32 + dy, c, a);
            }
        }
    }
}

/// The aerial ladder: two rails and the rungs between them, from the
/// turntable to as far as it has run out (`phase`), with the red turntable
/// box at its foot and a basket rail at the tip.
fn ladder(fb: &mut Framebuffer, cam: &Camera, map: &TileMap, it: &Item, depth: &[u16], tint: [f32; 3]) {
    let a = up(cam, map, it.at, it.lift.0);
    let full = up(cam, map, it.to, it.lift.1);
    let e = it.phase.clamp(0.0, 1.0);
    // It rises first, then runs out: the angle comes up over the first third.
    let rise = (e / 0.35).min(1.0);
    let flat = (full.0, a.1 - 4.0);
    let aim = (flat.0 + (full.0 - flat.0) * rise, flat.1 + (full.1 - flat.1) * rise);
    let run = ((e - 0.2) / 0.8).clamp(0.12, 1.0);
    let b = (a.0 + (aim.0 - a.0) * run, a.1 + (aim.1 - a.1) * run);
    let rail = tinted(palette::rgb(0xe8, 0xea, 0xee), tint);
    let rail_d = tinted(palette::rgb(0x8c, 0x92, 0x9c), tint);
    let rung = tinted(palette::rgb(0xb4, 0xb8, 0xc0), tint);
    let red = tinted(palette::rgb(0xc4, 0x26, 0x22), tint);
    let red_d = tinted(palette::rgb(0x7e, 0x16, 0x14), tint);
    let key0 = key_at(it.at);
    let key1 = key_at(it.to);
    let len = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt().max(1.0);
    let (dx, dy) = ((b.0 - a.0) / len, (b.1 - a.1) / len);
    // The rails 5 px apart across the ladder's line, each two pixels.
    let (px, py) = (-dy * 2.6, dx * 2.6);
    let n = len as i32;
    for k in 0..=n {
        let t = k as f32 / n.max(1) as f32;
        let key = if t < 0.5 { key0 } else { key0.min(key1).max(key0.saturating_sub(2)) };
        let x = a.0 + (b.0 - a.0) * t;
        let y = a.1 + (b.1 - a.1) * t;
        for (o, c) in [(1.0f32, rail), (0.6, rail), (-0.6, rail_d), (-1.0, rail_d)] {
            put_d(fb, depth, key, (x + px * o).round() as i32, (y + py * o).round() as i32, c);
        }
        if k % 4 == 0 {
            for o in [-0.3f32, 0.0, 0.3] {
                put_d(fb, depth, key, (x + px * o).round() as i32, (y + py * o).round() as i32, rung);
            }
        }
    }
    // The turntable at its foot.
    let (fx, fy) = (a.0.round() as i32, a.1.round() as i32);
    for yy in 0..4 {
        for xx in -4..=4 {
            put_d(fb, depth, key0, fx + xx, fy + yy, if yy == 0 { red } else { red_d });
        }
    }
    // The basket at the tip.
    if e > 0.9 {
        let (tx, ty) = (b.0.round() as i32, b.1.round() as i32);
        for xx in -3..=3 {
            put_d(fb, depth, key0, tx + xx, ty, rail);
            put_d(fb, depth, key0, tx + xx, ty + 3, rail_d);
        }
        put_d(fb, depth, key0, tx - 3, ty + 1, rail);
        put_d(fb, depth, key0, tx - 3, ty + 2, rail);
        put_d(fb, depth, key0, tx + 3, ty + 1, rail);
        put_d(fb, depth, key0, tx + 3, ty + 2, rail);
    }
}

/// The ladder truck's outriggers: four legs swung out from the body to
/// pads on the road, out by `phase`. Only the two on the camera's side show
/// their legs; the far pads peep out beyond the body.
fn outrigger(fb: &mut Framebuffer, cam: &Camera, map: &TileMap, it: &Item, depth: &[u16], tint: [f32; 3]) {
    let e = it.phase.clamp(0.0, 1.0);
    if e <= 0.0 {
        return;
    }
    let (hx, hy) = it.dir;
    let l = (hx * hx + hy * hy).sqrt().max(0.001);
    let (hx, hy) = (hx / l, hy / l);
    let (sx, sy) = (-hy, hx);
    let leg = tinted(palette::rgb(0xd8, 0xdc, 0xe0), tint);
    let stripe = tinted(palette::rgb(0xe8, 0x40, 0x30), tint);
    let pad = tinted(palette::rgb(0x2c, 0x2c, 0x30), tint);
    for &along in &[-0.28f32, 0.22] {
        for &side in &[-1.0f32, 1.0] {
            let base = (it.at.0 + hx * along + sx * side * 0.12, it.at.1 + hy * along + sy * side * 0.12);
            let foot = (base.0 + sx * side * 0.2 * e, base.1 + sy * side * 0.2 * e);
            let pa = up(cam, map, base, 0.9);
            let pb = up(cam, map, foot, 0.0);
            // Nearer the camera = larger x + y.
            let near = (foot.0 + foot.1) > (it.at.0 + it.at.1);
            let key = key_at(foot).saturating_add(if near { 13 } else { 0 });
            if near {
                let n = ((pb.0 - pa.0).abs() + (pb.1 - pa.1).abs()) as i32 + 1;
                for k in 0..=n {
                    let t = k as f32 / n as f32;
                    let x = (pa.0 + (pb.0 - pa.0) * t).round() as i32;
                    let y = (pa.1 + (pb.1 - pa.1) * t).round() as i32;
                    put_d(fb, depth, key, x, y, if k % 4 < 2 { leg } else { stripe });
                }
            }
            let (fx, fy) = (pb.0.round() as i32, pb.1.round() as i32);
            for xx in -2..=2 {
                put_d(fb, depth, key, fx + xx, fy, pad);
            }
            put_d(fb, depth, key, fx, fy - 1, leg);
        }
    }
}

/// A resident brought down the ladder: a figure on the rails at `phase` of
/// the way from the tip to the turntable, with a firefighter a rung above.
fn evacuee(fb: &mut Framebuffer, cam: &Camera, map: &TileMap, it: &Item, depth: &[u16], tint: [f32; 3]) {
    let a = up(cam, map, it.at, it.lift.0);
    let b = up(cam, map, it.to, it.lift.1);
    let p = it.phase.clamp(0.0, 1.0);
    let pos = (b.0 + (a.0 - b.0) * p, b.1 + (a.1 - b.1) * p);
    let key = key_at(it.at);
    let tone = (hash3((it.to.0 * 10.0) as i32, (it.to.1 * 10.0) as i32, 3) * 7.0) as u8;
    let code = dir_code((-it.dir.0, -it.dir.1));
    let (mirror, away) = view_of(code);
    let k = 0xE7_00_0000_0000_0000u64 | ((tone as u64) << 32) | ((mirror as u64) << 16) | ((away as u64) << 8);
    with_sprite(
        k,
        tint,
        || crate::people_fig::figure_view(crate::people::POSE_STAND, tone, 0, false, mirror, away),
        |s| fb.blit_sprite_depth(s, pos.0.round() as i32 - s.ax, pos.1.round() as i32 - s.ay + 2, key, depth),
    );
    let q = (pos.0 + (b.0 - a.0) * 0.12, pos.1 + (b.1 - a.1) * 0.12);
    let kf = 0xF2_00_0000_0000_0000u64 | ((mirror as u64) << 16) | ((away as u64) << 8);
    with_sprite(
        kf,
        tint,
        || turnout_sprite(crate::people::POSE_STAND, 0, mirror, away, false),
        |s| fb.blit_sprite_depth(s, q.0.round() as i32 - s.ax, q.1.round() as i32 - s.ay + 2, key, depth),
    );
}
