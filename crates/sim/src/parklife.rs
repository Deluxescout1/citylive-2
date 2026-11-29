//! B252 stage C (D209): what a visitor does in a neighbourhood or central park.
//!
//! Stage B gave the big parks their real layout (pitches, courts, a playground,
//! a pond, a square, benches, trees); its visitors still only stood, sat and
//! chatted round it. Here each *visit* gets one activity, chosen from the
//! visitor's age, the hour, the weather, the month and what the park has, and
//! the activity decides where they are (on the pitch, at a swing seat, at the
//! pond's edge, on a bench, on a picnic blanket on the lawn) and what they are
//! doing frame by frame (a run and a kick, a rally, a swing, a slide, a nap).
//!
//! Everything is a function of the person, their visit and the clock: no state
//! is kept, so a save, a reload and a replay show the same park. Every figure
//! here is a resident on a planned visit (the visit's arrival and leaving walks
//! are the caller's); the few objects (a ball, a frisbee, a guitar case, an
//! ice-cream cart, ducks round a feeder) belong to the person beside them and
//! go when they go.

use crate::people::{AgeGroup, Figure, Gait, Person, Pose, Prop, Venue, World};
use crate::LotKind;
use map::parks::{self as mp, FeatureKind, ParkLayout, Rect};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// One visit's activity.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Act {
    /// The old behaviour: stand, sit and chat over the lawn (spots from the
    /// caller), now with the activity groups' social side.
    Lawn,
    Football,
    Basketball,
    Tennis,
    Swing,
    Slide,
    Climb,
    Skate,
    Frisbee,
    Picnic,
    Bench,
    Sunbathe,
    Nap,
    Ducks,
    Busk,
    IceCart,
    IceCream,
    Yoga,
    Birthday,
    Music,
}

impl Act {
    /// Activities that happen on a marked pitch, court or in the playground
    /// (where the stage-B lawn rule keeps everybody else off).
    pub fn plays_on_kit(self) -> bool {
        matches!(self, Act::Football | Act::Basketball | Act::Tennis | Act::Swing | Act::Slide | Act::Climb)
    }
}

/// What the choice needs to know about the visitor and the day.
#[derive(Clone, Copy, Debug)]
pub struct Ctx {
    pub id: usize,
    pub kind: AgeGroup,
    pub age: u16,
    /// Sim day number and which trip of the day brought them (one visit).
    pub day: i64,
    pub visit: u32,
    pub hour: f32,
    pub month: u8,
    pub wet: bool,
    pub snow: bool,
    pub heat: f32,
    pub weekend: bool,
    pub dog: bool,
}

/// A big park as the activities see it: its layout and its lot origin.
pub struct Park {
    pub ox: f32,
    pub oy: f32,
    pub lay: ParkLayout,
}

thread_local! {
    static PARKS: RefCell<HashMap<(u32, u32), Option<Rc<Park>>>> = RefCell::new(HashMap::new());
}

/// The big park behind a venue (cached by the venue's centre), or `None` for
/// a pocket green, a plaza or a door.
pub fn park_of(w: &World, v: &Venue) -> Option<Rc<Park>> {
    if !v.park {
        return None;
    }
    let key = (v.x.to_bits(), v.y.to_bits());
    if let Some(hit) = PARKS.with(|c| c.borrow().get(&key).cloned()) {
        return hit;
    }
    let found = w
        .lots
        .iter()
        .find(|l| {
            l.kind == LotKind::Park
                && (l.x as f32 + l.w as f32 * 0.5 - v.x).abs() < 0.01
                && (l.y as f32 + l.h as f32 * 0.5 - v.y).abs() < 0.01
        })
        .filter(|l| mp::park_size(l.w, l.h) != mp::ParkSize::Pocket)
        .map(|l| Rc::new(Park { ox: l.x as f32, oy: l.y as f32, lay: mp::park_layout(l.w, l.h, map::ParkKind::of_style(l.style)) }));
    PARKS.with(|c| {
        let mut c = c.borrow_mut();
        if c.len() > 512 {
            c.clear();
        }
        c.insert(key, found.clone());
    });
    found
}

fn roll(a: u64, b: u64, salt: u64) -> f32 {
    let mut x = a.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ b.wrapping_mul(0xBF58_476D_1CE4_E5B9) ^ salt.wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^= x >> 29;
    x = x.wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^= x >> 32;
    ((x >> 8) & 0xFFFF) as f32 / 65536.0
}

fn feature(lay: &ParkLayout, want: impl Fn(FeatureKind) -> bool) -> Option<&mp::Feature> {
    lay.features.iter().find(|f| want(f.kind))
}

fn pitch(lay: &ParkLayout) -> Option<&mp::Feature> {
    feature(lay, |k| matches!(k, FeatureKind::Pitch { .. }))
}
fn court(lay: &ParkLayout) -> Option<&mp::Feature> {
    feature(lay, |k| matches!(k, FeatureKind::Basketball | FeatureKind::HalfCourt))
}
fn tennis(lay: &ParkLayout) -> Option<&mp::Feature> {
    feature(lay, |k| k == FeatureKind::Tennis)
}
fn playground(lay: &ParkLayout) -> Option<&mp::Feature> {
    feature(lay, |k| k == FeatureKind::Playground)
}
fn square(lay: &ParkLayout) -> Option<&mp::Feature> {
    feature(lay, |k| k == FeatureKind::Square)
}

/// A resident who busks, or sells ice cream from a cart, on their park days:
/// a few in a thousand adults (a trait of the person, not of the day).
fn is_busker(id: usize) -> bool {
    roll(id as u64, 0, 0xB05C) < 0.006
}
fn is_vendor(id: usize) -> bool {
    roll(id as u64, 0, 0x1CE) < 0.005
}

/// The visit's activity. Stable for the visit (the person, the day and which
/// trip brought them), so a footballer stays a footballer until they leave.
pub fn choose(park: &Park, c: &Ctx) -> Act {
    let lay = &park.lay;
    let h = c.hour;
    let summer = matches!(c.month, 5..=9) || (c.month == 0 && c.heat > 0.3);
    let mild = summer || matches!(c.month, 4 | 10);
    let dry = !c.wet && !c.snow;
    let dark = !(7.0..20.5).contains(&h);
    let child = c.kind == AgeGroup::Child;
    let elder = c.kind == AgeGroup::Elder;
    let mut opts: Vec<(Act, f32)> = Vec::with_capacity(16);
    let mut add = |a: Act, w: f32| {
        if w > 0.0 {
            opts.push((a, w));
        }
    };
    if dark {
        // After dark the park is for a walk and a talk on a lit bench.
        add(Act::Lawn, 3.0);
        add(Act::Bench, 1.0);
    } else if child {
        let kit = playground(lay).is_some();
        add(Act::Swing, if kit && dry && c.age < 12 { 3.0 } else { 0.0 });
        add(Act::Slide, if kit && dry && c.age < 11 { 2.5 } else { 0.0 });
        add(Act::Climb, if kit && dry && c.age < 12 { 1.5 } else { 0.0 });
        add(Act::Football, if pitch(lay).is_some() && c.age >= 7 && !c.wet { 3.0 } else { 0.0 });
        add(Act::Basketball, if court(lay).is_some() && c.age >= 11 && dry { 2.0 } else { 0.0 });
        add(Act::Skate, if skate_line(lay, 0.0).is_some() && c.age >= 10 && dry { 1.2 } else { 0.0 });
        add(Act::IceCream, if summer && dry && (12.0..19.0).contains(&h) { 1.0 } else { 0.0 });
        add(Act::Birthday, if c.weekend && dry && mild && (11.0..17.0).contains(&h) { 0.4 } else { 0.0 });
        add(Act::Ducks, if lay.pond.is_some() && c.age < 10 { 1.0 } else { 0.0 });
        add(Act::Lawn, 1.0);
    } else {
        if c.kind == AgeGroup::Adult && is_busker(c.id) && dry && (11.0..20.0).contains(&h) {
            return Act::Busk;
        }
        if c.kind == AgeGroup::Adult && is_vendor(c.id) && summer && dry && (11.0..19.5).contains(&h) {
            return Act::IceCart;
        }
        let young = c.age < 45 && !elder;
        add(Act::Football, if young && pitch(lay).is_some() && !c.snow && !c.wet { if c.age < 30 { 2.0 } else { 0.8 } } else { 0.0 });
        add(Act::Basketball, if young && c.age < 35 && court(lay).is_some() && dry { 1.2 } else { 0.0 });
        add(Act::Tennis, if tennis(lay).is_some() && dry && c.age < 70 && (8.0..20.0).contains(&h) { if elder { 0.4 } else { 1.0 } } else { 0.0 });
        add(Act::Frisbee, if young && dry && mild { 0.8 } else { 0.0 });
        add(Act::Skate, if c.age < 30 && dry && skate_line(lay, 0.0).is_some() { 0.5 } else { 0.0 });
        add(Act::Picnic, if dry && mild && (11.0..19.0).contains(&h) { if c.weekend { 1.6 } else { 0.9 } } else { 0.0 });
        add(Act::Sunbathe, if dry && summer && (11.0..17.5).contains(&h) && !elder { 1.0 + 2.0 * c.heat } else { 0.0 });
        add(Act::Nap, if dry && summer && (12.0..17.0).contains(&h) { 0.6 } else { 0.0 });
        add(Act::Ducks, if lay.pond.is_some() { if elder { 2.0 } else { 0.6 } } else { 0.0 });
        add(Act::Bench, if elder { 3.0 } else { 1.2 });
        add(Act::Yoga, if dry && mild && !elder && (7.0..10.5).contains(&h) && c.weekend { 1.5 } else { 0.0 });
        add(Act::IceCream, if summer && dry && (12.0..19.0).contains(&h) { 0.5 } else { 0.0 });
        add(Act::Music, if dry && c.age < 35 && (16.0..20.5).contains(&h) && (c.weekend || c.month == 0 || summer) { 0.5 } else { 0.0 });
        add(Act::Lawn, if c.wet { 4.0 } else { 2.0 });
    }
    let total: f32 = opts.iter().map(|o| o.1).sum();
    let mut r = roll(c.id as u64, (c.day as u64) << 8 | c.visit as u64, 0xAC7) * total;
    for &(a, w) in &opts {
        if r < w {
            return a;
        }
        r -= w;
    }
    Act::Lawn
}

/// Where a skater rides: along the paved square, or else along the longest
/// straight path in the park (the loop walk's long side). Lot-local ends.
fn skate_line(lay: &ParkLayout, lane: f32) -> Option<((f32, f32), (f32, f32))> {
    if let Some(f) = square(lay) {
        let y = f.inner.y0 + f.inner.h() * (0.25 + 0.5 * lane);
        return Some(((f.inner.x0 + f.inner.w() * 0.15, y), (f.inner.x1 - f.inner.w() * 0.15, y)));
    }
    let &(a, b) = lay.paths.iter().max_by(|p, q| {
        let l = |s: &((f32, f32), (f32, f32))| (s.1 .0 - s.0 .0).abs() + (s.1 .1 - s.0 .1).abs();
        l(p).partial_cmp(&l(q)).unwrap_or(std::cmp::Ordering::Equal)
    })?;
    // The middle half of it, clear of the corners where walkers turn.
    Some((lerp(a, b, 0.25), lerp(a, b, 0.75)))
}

fn len_of(a: (f32, f32), b: (f32, f32)) -> f32 {
    ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt()
}

fn lerp(a: (f32, f32), b: (f32, f32), t: f32) -> (f32, f32) {
    (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t)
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

fn in_rect(r: &Rect, u: f32, v: f32) -> (f32, f32) {
    (r.x0 + r.w() * u, r.y0 + r.h() * v)
}

/// A child at the playground goes round its kit, a turn each slot: the two
/// swing seats, the slide, the climbing frame, the sand pit. Two children
/// meet on one piece only when their turns coincide (one in five).
fn kit_turn(act: Act, id: usize, st: usize) -> (Act, usize) {
    if !matches!(act, Act::Swing | Act::Slide | Act::Climb) {
        return (act, 0);
    }
    match (id * 3 + st) % 5 {
        0 => (Act::Swing, 0),
        1 => (Act::Swing, 1),
        2 => (Act::Slide, 0),
        3 => (Act::Climb, 0),
        _ => (Act::Climb, 1),
    }
}

/// Where the visitor is for slot `st` of the visit, in world tiles (`None`
/// for an activity that uses the caller's lawn spot).
pub fn station(park: &Park, act: Act, id: usize, st: usize) -> Option<(f32, f32)> {
    let lay = &park.lay;
    let (act, piece) = kit_turn(act, id, st);
    let o = |p: (f32, f32)| (park.ox + p.0, park.oy + p.1);
    let r = |k: u64| roll(id as u64, (st / 2) as u64, k);
    Some(o(match act {
        Act::Football => {
            let f = pitch(lay)?;
            in_rect(&f.inner, 0.1 + 0.8 * r(1), 0.12 + 0.76 * r(2))
        }
        Act::Basketball => {
            let f = court(lay)?;
            in_rect(&f.inner, 0.15 + 0.7 * r(3), 0.15 + 0.7 * r(4))
        }
        Act::Tennis => {
            // Each player keeps a baseline: the court's long axis, one end each.
            let f = tennis(lay)?;
            let side = (id % 2) as f32;
            let across = 0.3 + 0.4 * r(5);
            let end = 0.06 + 0.88 * side;
            if f.inner.w() >= f.inner.h() { in_rect(&f.inner, end, across) } else { in_rect(&f.inner, across, end) }
        }
        Act::Swing => {
            let f = playground(lay)?;
            let kit = mp::play_kit(&f.rect);
            kit.seats[piece]
        }
        Act::Slide => {
            let f = playground(lay)?;
            mp::play_kit(&f.rect).slide_foot
        }
        Act::Climb => {
            let f = playground(lay)?;
            if piece == 1 {
                // The sand pit: the playground's far corner from the swings.
                in_rect(&f.rect, 0.7 + 0.15 * r(6), 0.62 + 0.2 * r(7))
            } else {
                let k = mp::play_kit(&f.rect).climber;
                (k.0 + (r(6) - 0.5) * 0.5, k.1 + (r(7) - 0.5) * 0.4)
            }
        }
        Act::Skate => skate_line(lay, roll(id as u64, 0, 8))?.0,
        Act::Bench => {
            if lay.benches.is_empty() {
                return None;
            }
            let (bx, by, along_x) = lay.benches[(id * 7 + st / 4) % lay.benches.len()];
            let s = if id % 2 == 0 { -0.22 } else { 0.22 };
            if along_x { (bx + s, by) } else { (bx, by + s) }
        }
        Act::Nap => {
            // In a tree's shade (north-east of the trunk at midday is behind it
            // in the view; the shade side drawn is the near one).
            if lay.trees.is_empty() {
                return None;
            }
            let (tx, ty, _) = lay.trees[(id * 13) % lay.trees.len()];
            let p = (tx + 0.55, ty + 0.35);
            if !mp::standable(lay, p.0, p.1) {
                return None;
            }
            p
        }
        Act::Ducks => {
            let (cx, cy, rad) = lay.pond?;
            let a = roll(id as u64, 0, 0xD0C) * std::f32::consts::TAU;
            let d = rad + mp::POND_BANK + 0.32;
            let p = (cx + a.cos() * d, cy + a.sin() * d);
            if p.0 < 0.4 || p.1 < 0.4 || p.0 > lay.w - 0.4 || p.1 > lay.h - 0.4 {
                return None;
            }
            p
        }
        Act::Busk | Act::Music => {
            // A busker's pitch: the square's front edge (its middle is the
            // statue), or a little way in from a gate on open lawn. Each
            // busker their own pitch; the dancers ring the first one.
            let who = if act == Act::Busk { id } else { 0 };
            let c = busk_pitch(lay, who)?;
            if act == Act::Busk {
                c
            } else {
                // A loose ring round the music, 1.2-2 tiles out.
                let a = roll(id as u64, st as u64, 0x35) * std::f32::consts::TAU;
                let d = 1.2 + 0.8 * roll(id as u64, st as u64, 0x36);
                let p = (c.0 + a.cos() * d, c.1 + a.sin() * d * 0.8);
                if !mp::standable(lay, p.0, p.1) && square(lay).map_or(true, |f| !f.rect.contains(p.0, p.1, 0.0)) {
                    return None;
                }
                p
            }
        }
        Act::IceCart => {
            let g = *lay.gates.get(1).or(lay.gates.first())?;
            lerp(g, (lay.w * 0.5, lay.h * 0.5), 1.2 / (lay.w.min(lay.h) * 0.5))
        }
        Act::Yoga => {
            // The class: a grid on open lawn, the same place each morning.
            let base = yoga_corner(lay)?;
            let k = id % 12;
            (base.0 + (k % 4) as f32 * 0.75, base.1 + (k / 4) as f32 * 0.75)
        }
        _ => return None,
    }))
}

/// Where busker `who` plays (lot-local): the square's front edge, or in from
/// a gate on open lawn (each busker their own gate, then the next).
fn busk_pitch(lay: &ParkLayout, who: usize) -> Option<(f32, f32)> {
    if let Some(f) = square(lay) {
        return Some(in_rect(&f.inner, 0.2 + 0.6 * roll(who as u64, 0, 0xB5), 0.85));
    }
    let n = lay.gates.len();
    let mid = (lay.w * 0.5, lay.h * 0.5);
    for k in 0..n {
        let g = lay.gates[(who + k) % n];
        for step in [1.4f32, 2.0, 2.6] {
            let t = step / (((mid.0 - g.0).powi(2) + (mid.1 - g.1).powi(2)).sqrt().max(1.0));
            let on = lerp(g, mid, t.min(0.9));
            // Off the gate's path to one side, on the grass.
            let side = if (g.0 - mid.0).abs() > (g.1 - mid.1).abs() { (0.0, 0.9) } else { (0.9, 0.0) };
            for s in [1.0f32, -1.0] {
                let p = (on.0 + side.0 * s, on.1 + side.1 * s);
                if mp::standable(lay, p.0, p.1) && mp::standable(lay, p.0 + 0.1, p.1 + 0.35) {
                    return Some(p);
                }
            }
        }
    }
    None
}

/// The yoga class's corner: the first open stretch of lawn 3 x 2.25 tiles.
fn yoga_corner(lay: &ParkLayout) -> Option<(f32, f32)> {
    let step = 0.5;
    let mut y = 1.5;
    while y + 2.3 < lay.h - 1.0 {
        let mut x = 1.5;
        while x + 3.0 < lay.w - 1.0 {
            let ok = (0..5).all(|i| (0..4).all(|j| mp::standable(lay, x + i as f32 * 0.75, y + j as f32 * 0.75)));
            if ok {
                return Some((x, y));
            }
            x += step;
        }
        y += step;
    }
    None
}

/// The visitor's figure (and the objects that go with them) at `time`, once
/// they are at their station for slot `st`. `settled` is how long they have
/// been there (seconds), so a run starts where the walk in ended. Returns
/// false when the activity has nothing to draw here (the caller draws the
/// ordinary lawn figure).
#[allow(clippy::too_many_arguments)]
pub fn draw(
    park: &Park,
    act: Act,
    p: &Person,
    id: usize,
    tone: u8,
    st: usize,
    at: (f32, f32),
    time: f64,
    settled: f64,
    out: &mut Vec<Figure>,
) -> bool {
    let lay = &park.lay;
    let child = p.kind == AgeGroup::Child;
    let act = kit_turn(act, id, st).0;
    let off = (id as f64 * 1.37).fract() * 10.0;
    let ph = |period: f64| (((time + off) / period).fract()) as f32;
    let person = |x: f32, y: f32, pose: Pose, dir: u8, prop: Prop, gait: Gait| Figure {
        x,
        y,
        pose,
        tone,
        child,
        prop,
        dir,
        open: true,
        lift: 0,
        gait,
    };
    let object = |x: f32, y: f32, prop: Prop, lift: u8, dir: u8| Figure {
        x,
        y,
        pose: Pose::Object,
        tone: 0,
        child: false,
        prop,
        dir,
        open: true,
        lift,
        gait: Gait::NONE,
    };
    let world = |q: (f32, f32)| (park.ox + q.0, park.oy + q.1);
    match act {
        Act::Football => {
            // Jogs of a few seconds (about 3 m/s) to a point 5-12 m from the
            // station and back, a kick at the far end: 10 s a cycle.
            let cyc = 10.0;
            let k = (settled / cyc).floor() as u64;
            let u = ((settled / cyc).fract()) as f32;
            let a = roll(id as u64, k, 0xF0) * std::f32::consts::TAU;
            let d = 1.5 + 1.8 * roll(id as u64, k, 0xF1);
            let far = (at.0 + a.cos() * d, at.1 + a.sin() * d * 0.7);
            let pitch_r = pitch(lay).map(|f| f.inner);
            let far = match pitch_r {
                Some(r) => {
                    let lo = world((r.x0 + 0.2, r.y0 + 0.2));
                    let hi = world((r.x1 - 0.2, r.y1 - 0.2));
                    (far.0.clamp(lo.0, hi.0), far.1.clamp(lo.1, hi.1))
                }
                None => far,
            };
            let run_secs = (len_of(at, far) / 0.9).clamp(1.0, 3.7); // ~3 m/s
            let out_end = run_secs / cyc as f32;
            let kick_end = out_end + 1.5 / cyc as f32;
            let back_end = kick_end + run_secs / cyc as f32;
            let len = ((far.0 - at.0).powi(2) + (far.1 - at.1).powi(2)).sqrt();
            let walked = k as f32 * 2.0 * len;
            if u < out_end {
                let t = u / out_end;
                let (x, y) = lerp(at, far, t);
                out.push(person(x, y, Pose::Run, dir_of(far.0 - at.0, far.1 - at.1), Prop::None, Gait::along(walked + len * t)));
                if id % 4 == 0 {
                    let b = lerp(at, far, (t + 0.08).min(1.0));
                    out.push(object(b.0 + 0.12, b.1 + 0.05, Prop::Football, 0, 0));
                }
            } else if u < kick_end {
                let t = (u - out_end) / (kick_end - out_end);
                let dir = dir_of(at.0 - far.0, at.1 - far.1);
                out.push(person(far.0, far.1, Pose::Kick, dir, Prop::None, Gait::timed(t)));
                if id % 4 == 0 {
                    // The ball leaves the foot at the strike and flies on.
                    let fly = ((t - 0.5) / 0.5).clamp(0.0, 1.0);
                    let b = lerp(far, at, fly * 0.9);
                    let lift = (fly * (1.0 - fly) * 4.0 * 10.0) as u8;
                    out.push(object(b.0 + 0.1, b.1 + 0.05, Prop::Football, lift, 0));
                }
            } else if u < back_end {
                let t = (u - kick_end) / (back_end - kick_end);
                let (x, y) = lerp(far, at, t);
                out.push(person(x, y, Pose::Run, dir_of(at.0 - far.0, at.1 - far.1), Prop::None, Gait::along(walked + len * (1.0 + t))));
            } else {
                // Waiting for the ball, ready.
                let dir = dir_of(far.0 - at.0, far.1 - at.1);
                out.push(person(at.0, at.1, Pose::Stand, dir, Prop::None, Gait::NONE));
            }
            true
        }
        Act::Basketball => {
            // Dribbling on the spot; every 9 s a shot.
            let u = ph(9.0);
            let hoop = court(lay).map(|f| world(f.inner.centre())).unwrap_or(at);
            let dir = dir_of(hoop.0 - at.0, hoop.1 - at.1);
            if u > 0.8 {
                out.push(person(at.0, at.1, Pose::Throw, dir, Prop::None, Gait::timed((u - 0.8) / 0.2)));
            } else {
                out.push(person(at.0, at.1, Pose::Dribble, dir, Prop::None, Gait::NONE));
            }
            true
        }
        Act::Tennis => {
            // A rally: each end strikes once every 2.6 s, the far end half a
            // beat later; the near player (even id) carries the ball's flight.
            let beat = 2.6;
            let side = id % 2;
            let f = match tennis(lay) {
                Some(f) => f,
                None => return false,
            };
            let along = f.inner.w() >= f.inner.h();
            let dir = match (along, side) {
                (true, 0) => 0,
                (true, _) => 2,
                (false, 0) => 1,
                _ => 3,
            };
            let u = (((time + if side == 0 { 0.0 } else { beat * 0.5 }) / beat).fract()) as f32;
            out.push(person(at.0, at.1, Pose::Racket, dir, Prop::None, Gait::timed(u)));
            if side == 0 {
                // The ball from this end to the other and back.
                let far = if along { (f.inner.x1 - f.inner.w() * 0.06, f.inner.y0 + f.inner.h() * 0.5) } else { (f.inner.x0 + f.inner.w() * 0.5, f.inner.y1 - f.inner.h() * 0.06) };
                let far = world(far);
                let s = (u * 2.0).fract();
                let (a, b) = if u < 0.5 { (at, far) } else { (far, at) };
                let (x, y) = lerp(a, b, s);
                let lift = (s * (1.0 - s) * 4.0 * 12.0) as u8 + 3;
                out.push(object(x, y, Prop::TennisBall, lift, 0));
            }
            true
        }
        Act::Swing => {
            let kit = match playground(lay) {
                Some(f) => mp::play_kit(&f.rect),
                None => return false,
            };
            // Facing across the bar.
            let dir = if kit.swing_along_x { 1 } else { 0 };
            // Taking turns: two children whose turns at the kit fall on the
            // same seat share it, one swinging while the other waits in front
            // of it, swapping every two and a half minutes (a short walk).
            let win = 150.0;
            let k = (time / win).floor() as usize;
            let mine = (k + id / 5) % 2 == 0;
            let wait = if kit.swing_along_x { (at.0, at.1 + 0.9) } else { (at.0 + 0.9, at.1) };
            let into = (time - k as f64 * win) as f32;
            let walk = 2.0;
            if mine {
                if into < walk && k > 0 {
                    let (x, y) = lerp(wait, at, into / walk);
                    out.push(person(x, y, Pose::Walk, dir_of(at.0 - wait.0, at.1 - wait.1), Prop::None, Gait::along(0.9 * into / walk)));
                } else {
                    out.push(person(at.0, at.1, Pose::Swing, dir, Prop::None, Gait::NONE));
                }
            } else if into < walk && k > 0 {
                let (x, y) = lerp(at, wait, into / walk);
                out.push(person(x, y, Pose::Walk, dir_of(wait.0 - at.0, wait.1 - at.1), Prop::None, Gait::along(0.9 * into / walk)));
            } else {
                out.push(person(wait.0, wait.1, Pose::Play, (dir + 2) % 4, Prop::None, Gait::NONE));
            }
            true
        }
        Act::Slide => {
            let kit = match playground(lay) {
                Some(f) => mp::play_kit(&f.rect),
                None => return false,
            };
            let (deck, foot) = (world(kit.slide_deck), world(kit.slide_foot));
            // Round the back to the ladder (6 s), down the slide (2 s), a
            // moment at the bottom (2 s).
            let u = ph(10.0);
            let dir_down = dir_of(foot.0 - deck.0, foot.1 - deck.1);
            if u < 0.6 {
                let t = u / 0.6;
                let (x, y) = lerp(foot, deck, t);
                let len = ((deck.0 - foot.0).powi(2) + (deck.1 - foot.1).powi(2)).sqrt();
                out.push(person(x, y, Pose::Walk, dir_of(deck.0 - foot.0, deck.1 - foot.1), Prop::None, Gait::along(len * t)));
            } else if u < 0.8 {
                let t = (u - 0.6) / 0.2;
                let (x, y) = lerp(deck, foot, t);
                out.push(person(x, y, Pose::Slide, dir_down, Prop::None, Gait::timed(t)));
            } else {
                out.push(person(foot.0, foot.1, Pose::Play, dir_down, Prop::None, Gait::NONE));
            }
            true
        }
        Act::Climb => {
            out.push(person(at.0, at.1, Pose::Play, (id % 4) as u8, Prop::None, Gait::NONE));
            true
        }
        Act::Skate => {
            // Back and forth along the square or a straight path at about
            // 3 m/s (0.85 tiles a second), a turn at each end.
            let (a, b) = match skate_line(lay, roll(id as u64, 0, 8)) {
                Some((a, b)) => (world(a), world(b)),
                None => return false,
            };
            let len = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt().max(0.5);
            let ride = (len / 0.85) as f64;
            let per = 2.0 * ride + 3.0;
            let t = (settled + off) % per;
            let (pos, toward) = if t < ride {
                (lerp(a, b, (t / ride) as f32), b)
            } else if t < ride + 1.5 {
                (b, a)
            } else if t < 2.0 * ride + 1.5 {
                (lerp(b, a, ((t - ride - 1.5) / ride) as f32), a)
            } else {
                (a, b)
            };
            let dir = dir_of(toward.0 - pos.0, toward.1 - pos.1);
            out.push(person(pos.0, pos.1, Pose::Skate, dir, Prop::None, Gait::NONE));
            true
        }
        Act::Frisbee => {
            // A throw every 7 s; the frisbee sails out four tiles and comes
            // back (the friend or the dog the other side of it).
            let u = ph(7.0);
            let dir = (id % 4) as u8;
            let v = match dir {
                0 => (1.0, 0.0),
                1 => (0.0, 1.0),
                2 => (-1.0, 0.0),
                _ => (0.0, -1.0),
            };
            let throw = (u / 0.25).min(1.0);
            out.push(person(at.0, at.1, if u < 0.25 { Pose::Throw } else { Pose::Stand }, dir, Prop::None, Gait::timed(throw)));
            if (0.12..0.95).contains(&u) {
                let s = ((u - 0.12) / 0.83) * 2.0;
                let d = if s < 1.0 { s } else { 2.0 - s } * 3.5;
                let (x, y) = (at.0 + v.0 * d, at.1 + v.1 * d);
                if mp::standable(lay, x - park.ox, y - park.oy) || d < 0.6 {
                    out.push(object(x, y, Prop::Frisbee, (8.0 + 6.0 * (d / 3.5)) as u8, dir));
                }
            }
            true
        }
        Act::Picnic => {
            out.push(person(at.0, at.1, Pose::Picnic, (id % 4) as u8, Prop::None, Gait::NONE));
            true
        }
        Act::Bench => {
            // On the seat, facing out over the lawn.
            let dir = (id % 2) as u8 * 2 + 1;
            out.push(person(at.0, at.1, Pose::Sit, dir, Prop::None, Gait::NONE));
            true
        }
        Act::Sunbathe | Act::Nap => {
            out.push(person(at.0, at.1, Pose::Lie, (id % 2) as u8 * 2, Prop::None, Gait::NONE));
            true
        }
        Act::Ducks => {
            let (cx, cy, rad) = match lay.pond {
                Some(p) => p,
                None => return false,
            };
            let c = world((cx, cy));
            let dir = dir_of(c.0 - at.0, c.1 - at.1);
            out.push(person(at.0, at.1, Pose::Feed, dir, Prop::None, Gait::NONE));
            // Two or three ducks on the water in front, paddling about; one
            // upends now and then for the crumbs.
            let to = ((c.0 - at.0), (c.1 - at.1));
            let l = (to.0 * to.0 + to.1 * to.1).sqrt().max(0.01);
            let n = 2 + id % 2;
            for k in 0..n {
                let drift = (time * 0.07 + k as f64 * 2.1 + off).sin() as f32 * 0.3;
                let reach = (mp::POND_BANK + 0.35 + 0.3 * k as f32).min(rad * 0.9);
                let side = (k as f32 - 1.0) * 0.35 + drift;
                let (x, y) = (at.0 + to.0 / l * (reach + 0.32) - to.1 / l * side, at.1 + to.1 / l * (reach + 0.32) + to.0 / l * side);
                let dabble = ((time * 0.25 + k as f64 * 1.7 + off) as f32).sin() > 0.75;
                out.push(object(x, y, if dabble { Prop::DuckDabble } else { Prop::Duck }, 0, dir_of(-to.0, -to.1)));
            }
            true
        }
        Act::Busk => {
            out.push(person(at.0, at.1, Pose::Busk, 1, Prop::None, Gait::NONE));
            out.push(object(at.0 + 0.1, at.1 + 0.35, Prop::GuitarCase, 0, 0));
            true
        }
        Act::Music => {
            // Dancing to the busker (or a phone speaker); every so often a clap.
            let u = ph(14.0);
            let pose = if u < 0.75 || child { Pose::Dance } else { Pose::Clap };
            out.push(person(at.0, at.1, pose, (id % 4) as u8, Prop::None, Gait::NONE));
            true
        }
        Act::IceCart => {
            out.push(person(at.0, at.1, Pose::Sell, 1, Prop::None, Gait::NONE));
            out.push(object(at.0 + 0.05, at.1 + 0.3, Prop::IceCart, 0, 0));
            true
        }
        Act::IceCream => {
            out.push(person(at.0, at.1, Pose::Eat, (id % 4) as u8, Prop::None, Gait::NONE));
            true
        }
        Act::Yoga => {
            // The class holds each pose for 20 s, all together.
            let pose_no = ((time / 20.0).floor() as i64).rem_euclid(4) as f32;
            out.push(person(at.0, at.1, Pose::Yoga, 1, Prop::None, Gait::timed(pose_no)));
            true
        }
        Act::Birthday => {
            // The birthday child with the balloons; a host child (one in
            // three) has the table with the cake beside them and claps.
            let host = id % 3 == 0;
            if host {
                out.push(person(at.0, at.1, Pose::Clap, 1, Prop::None, Gait::NONE));
                out.push(object(at.0 + 0.45, at.1 + 0.1, Prop::Cake, 0, 0));
            } else {
                out.push(person(at.0, at.1, Pose::Stand, (id % 4) as u8, Prop::Balloons, Gait::NONE));
            }
            let _ = st;
            true
        }
        Act::Lawn => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn central() -> Park {
        Park { ox: 0.0, oy: 0.0, lay: mp::park_layout(26, 26, map::ParkKind::Sports) }
    }

    fn ctx(id: usize, kind: AgeGroup, age: u16, hour: f32) -> Ctx {
        Ctx { id, kind, age, day: 60, visit: 1, hour, month: 7, wet: false, snow: false, heat: 0.0, weekend: true, dog: false }
    }

    /// Every activity group turns up over a summer Saturday's visits, and
    /// the night and the rain change what people do.
    #[test]
    fn the_park_has_all_four_activity_groups_by_time_and_weather() {
        let park = central();
        let mut seen: HashMap<Act, u32> = HashMap::new();
        for id in 0..4000 {
            let (kind, age) = match id % 5 {
                0 | 1 => (AgeGroup::Child, 5 + (id % 13) as u16),
                4 => (AgeGroup::Elder, 70),
                _ => (AgeGroup::Adult, 20 + (id % 40) as u16),
            };
            for hour in [8.5f32, 12.0, 15.0, 18.0] {
                *seen.entry(choose(&park, &ctx(id, kind, age, hour))).or_default() += 1;
            }
        }
        for a in [Act::Football, Act::Swing, Act::Slide, Act::Skate, Act::Frisbee, Act::Picnic, Act::Bench, Act::Sunbathe, Act::Ducks, Act::Yoga, Act::IceCream, Act::Music, Act::Busk, Act::IceCart, Act::Birthday] {
            assert!(seen.get(&a).copied().unwrap_or(0) > 0, "{a:?} never chosen: {seen:?}");
        }
        // Night: nobody plays football or sunbathes.
        for id in 0..2000 {
            let a = choose(&park, &ctx(id, AgeGroup::Adult, 25, 22.5));
            assert!(matches!(a, Act::Lawn | Act::Bench), "{a:?} at 22:30");
        }
        // Rain: no picnics, sunbathing or tennis.
        for id in 0..2000 {
            let mut c = ctx(id, AgeGroup::Adult, 25, 14.0);
            c.wet = true;
            let a = choose(&park, &c);
            assert!(!matches!(a, Act::Picnic | Act::Sunbathe | Act::Tennis | Act::Yoga | Act::Nap), "{a:?} in the rain");
        }
        // Winter: no sunbathing or ice cream.
        for id in 0..2000 {
            let mut c = ctx(id, AgeGroup::Adult, 25, 14.0);
            c.month = 1;
            let a = choose(&park, &c);
            assert!(!matches!(a, Act::Sunbathe | Act::IceCream | Act::IceCart | Act::Nap), "{a:?} in January");
        }
    }

    /// The stations are where the activity really happens: players on the
    /// pitch, swingers on a seat, duck feeders on the bank (not in the water),
    /// bench sitters on a bench, yoga on open lawn.
    #[test]
    fn activities_happen_in_their_real_places() {
        let park = central();
        let lay = &park.lay;
        for id in 0..300 {
            for st in 0..8 {
                if let Some(p) = station(&park, Act::Football, id, st) {
                    let f = pitch(lay).unwrap();
                    assert!(f.inner.contains(p.0, p.1, 0.01), "player off the pitch {p:?}");
                }
                if let Some(p) = station(&park, Act::Ducks, id, st) {
                    let (cx, cy, r) = lay.pond.unwrap();
                    let d = ((p.0 - cx).powi(2) + (p.1 - cy).powi(2)).sqrt();
                    assert!(d > r + mp::POND_BANK, "feeding the ducks from the water");
                    assert!(d < r + mp::POND_BANK + 0.6, "too far from the pond to feed ducks");
                }
                if let Some(p) = station(&park, Act::Yoga, id, st) {
                    assert!(mp::standable(lay, p.0, p.1), "yoga mat on a feature at {p:?}");
                }
                if let Some(p) = station(&park, Act::Bench, id, st) {
                    assert!(lay.benches.iter().any(|b| (b.0 - p.0).abs() < 0.3 && (b.1 - p.1).abs() < 0.3), "not on a bench");
                }
            }
        }
    }

    /// Every activity draws its own action: no visitor in an activity is a
    /// plain standing figure for the whole of it.
    #[test]
    fn every_activity_has_its_own_action() {
        let park = central();
        let p = Person {
            first: 0,
            last: 0,
            age: 25,
            kind: AgeGroup::Adult,
            home: Some((1, 1)),
            job: None,
            job_kind: crate::people::JobKind::None,
            spouse: None,
            parent: None,
            tone: 0,
            jitter: 0,
            born: -25,
            life: crate::people::Life::Alive,
        };
        let mut kid = p.clone();
        kid.kind = AgeGroup::Child;
        kid.age = 8;
        let all = [
            (Act::Football, Pose::Kick),
            (Act::Basketball, Pose::Dribble),
            (Act::Tennis, Pose::Racket),
            (Act::Swing, Pose::Swing),
            (Act::Slide, Pose::Slide),
            (Act::Skate, Pose::Skate),
            (Act::Frisbee, Pose::Throw),
            (Act::Picnic, Pose::Picnic),
            (Act::Bench, Pose::Sit),
            (Act::Sunbathe, Pose::Lie),
            (Act::Ducks, Pose::Feed),
            (Act::Busk, Pose::Busk),
            (Act::Music, Pose::Dance),
            (Act::IceCart, Pose::Sell),
            (Act::IceCream, Pose::Eat),
            (Act::Yoga, Pose::Yoga),
        ];
        for (act, want) in all {
            let who = if matches!(act, Act::Swing | Act::Slide) { &kid } else { &p };
            let mut seen = false;
            // (a child takes the playground's pieces in turn, a slot each)
            for st in 0..5 {
                let at = station(&park, act, 4, st).unwrap_or((10.0, 10.0));
                for k in 0..200 {
                    let t = 1000.0 + k as f64 * 0.37;
                    let mut out = Vec::new();
                    assert!(draw(&park, act, who, 4, 0, st, at, t, t - 1000.0, &mut out), "{act:?} draws nothing");
                    seen |= out.iter().any(|f| f.pose == want);
                }
            }
            assert!(seen, "{act:?} never shows {want:?}");
        }
    }
}
