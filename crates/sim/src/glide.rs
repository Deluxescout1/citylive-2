//! B280 (T191): the people as the wallpaper draws them, without the jumps of the rules at the kerb.
//!
//! A figure is a pure function of the clock, and the rules that move it off its line (`keep_to_pavement`, `make_room`)
//! are switches: a walker at a crossing is put back on the kerb in the frame a car comes near and out on the road again
//! in the frame it has passed, and one whose line crosses a street in mid block changes kerbs in one frame: 10-34 px at once.
//! Here the frames are followed: a figure's displacement (where the rules want it, less where its line has it) moves
//! towards its target at a brisk walk instead of switching. The rules, the cars' view of the people and the save know nothing of it.

use crate::people::{Figure, Pose};
use crate::Sim;

/// How fast a displacement moves, tiles a second (a walker's line runs at 0.2-1.5), and how much faster per tile it is off.
const SPEED: f32 = 0.8;
const CATCH_UP: f32 = 0.8;
/// Further than this is another place, not a step aside: it is taken at once.
const FAR: f32 = 3.0;
/// The line itself: what the same figure can cover in a frame, tiles a second.
const LINE: f32 = 5.0;
/// How far up or down the list the same figure is looked for.
const REACH: usize = 12;
/// Nobody steps out on the road with a car this near.
const CAR: f32 = 1.1;
/// B307: how fast somebody on the carriageway with a car near gets out of its
/// way, tiles a second (a frame's step stays under the 0.15 a jump is).
const HURRY: f32 = 4.0;

#[derive(Clone, Copy)]
struct Entry {
    id: u32,
    x: f32,
    y: f32,
    tone: u8,
    child: bool,
    /// The drawn displacement; `None` while the figure is not drawn.
    off: Option<(f32, f32)>,
    /// Ground covered by displacement alone: the legs go with it.
    walked: f32,
    /// B307: the line's point the frame before (where `off` was drawn from).
    bx: f32,
    by: f32,
}

/// What the frame before drew. One per viewer; not saved.
#[derive(Default)]
pub struct Glide {
    prev: Vec<Entry>,
    next: Vec<Entry>,
    of: Vec<u32>,
    seq: u32,
    /// A number per figure of the last view, the same from frame to frame (in the order of the view).
    pub ids: Vec<u32>,
    /// Draw the rules' own positions (measuring only).
    pub off: bool,
    /// Follow a line that itself jumps by up to this, tiles (measuring only: the base's one-second clock).
    pub reach: f32,
}

impl Sim {
    /// [`Sim::people_view_into`], with the displacements eased over the frames `g` has seen (`dt` since the last one).
    pub fn people_view_glide_into(&self, out: &mut Vec<Figure>, g: &mut Glide, dt: f32) {
        let w = crate::people::World { map: &self.map, lots: &self.lots, fields: &self.fields, seed: self.seed, motor: self.motor_traffic() };
        crate::people::LotGrid::begin(&w);
        self.people_view_raw_into(out);
        // Who is who: the lists come in the same order, with a few in and out.
        let dt = if dt.is_finite() { dt.clamp(0.0, 0.5) } else { 0.0 };
        let reach2 = (LINE * dt + 0.02 + g.reach).powi(2);
        g.next.clear();
        let mut shift = 0isize;
        let mut used = vec![false; g.prev.len()];
        for (i, f) in out.iter().enumerate() {
            let mut hit = None;
            'look: for k in 0..=REACH as isize {
                for d in [k, -k] {
                    let j = i as isize + shift + d;
                    if j < 0 || j as usize >= g.prev.len() || used[j as usize] {
                        continue;
                    }
                    let p = &g.prev[j as usize];
                    if p.tone == f.tone && p.child == f.child && (p.x - f.x).powi(2) + (p.y - f.y).powi(2) <= reach2 {
                        hit = Some(j as usize);
                        shift = j - i as isize;
                        break 'look;
                    }
                }
            }
            let e = match hit {
                Some(j) => {
                    used[j] = true;
                    Entry { x: f.x, y: f.y, bx: g.prev[j].x, by: g.prev[j].y, ..g.prev[j] }
                }
                None => {
                    g.seq = g.seq.wrapping_add(1);
                    Entry { id: g.seq, x: f.x, y: f.y, tone: f.tone, child: f.child, off: None, walked: 0.0, bx: f.x, by: f.y }
                }
            };
            g.next.push(e);
        }
        // The rules, as `people_view_frame` has them, keeping track of who is left.
        g.of.clear();
        g.of.extend(0..out.len() as u32);
        if self.motor_traffic() {
            self.keep_to_pavement(out);
        }
        let mut n = 0;
        for i in 0..out.len() {
            let f = &out[i];
            let shown = !(self.motor_traffic() && f.gait.door.is_some_and(|d| d.phase == 255)) && self.not_indoors(&w, f);
            if shown {
                out.swap(n, i);
                g.of[n] = i as u32;
                n += 1;
            } else {
                g.next[i].off = None;
            }
        }
        out.truncate(n);
        g.of.truncate(n);
        self.make_room(out);
        g.ids.clear();
        for (f, &o) in out.iter_mut().zip(&g.of) {
            let e = &mut g.next[o as usize];
            g.ids.push(e.id);
            let want = (f.x - e.x, f.y - e.y);
            let Some(have) = e.off.filter(|_| !g.off) else {
                e.off = Some(want);
                continue;
            };
            let d = (want.0 - have.0, want.1 - have.1);
            let len = (d.0 * d.0 + d.1 * d.1).sqrt();
            // A doorway, a roof: placed, not walked.
            if len > FAR || f.gait.door.is_some() || f.lift > 0 {
                e.off = Some(want);
                f.gait.dist += if f.gait.dist >= 0.0 { e.walked } else { 0.0 };
                continue;
            }
            let road = |p: (f32, f32)| crate::sidewalks::on_carriageway(&self.map, e.x + p.0, e.y + p.1);
            // B307: somebody still out on the carriageway with a car coming
            // hurries to where the rules put them (a walk, not a jump: under
            // a frame's step): easing at a stroll left a figure standing in
            // the car's way while it drove through.
            let hurry = road(have) && self.car_close(e.x + have.0, e.y + have.1, CAR);
            let pace = if hurry { HURRY } else { SPEED + CATCH_UP * len };
            let k = if len > 0.0 { (pace * dt / len).min(1.0) } else { 0.0 };
            let mut off = (have.0 + d.0 * k, have.1 + d.1 * k);
            if k < 1.0 && road(off) && !road(have) && self.car_close(e.x + off.0, e.y + off.1, CAR) {
                off = have;
            }
            // B307: and a step never takes anybody into a moving car (they wait
            // beside it while it goes by).
            let in_car = |p: (f32, f32), pad: f32| {
                let (x, y) = (e.x + p.0, e.y + p.1);
                self.traffic.vehicles.iter().any(|c| {
                    let b = c.footprint();
                    c.vel > 0.1 && x > b.x0 - pad && x < b.x1 + pad && y > b.y0 - pad && y < b.y1 + pad
                })
            };
            // (Where they stood last frame, whichever way the line moved.)
            let stood = (have.0 + e.bx - e.x, have.1 + e.by - e.y);
            if road(off) && in_car(off, 0.06) && !in_car(stood, 0.0) {
                off = stood;
            }
            let step = (off.0 - have.0, off.1 - have.1);
            let s = (step.0 * step.0 + step.1 * step.1).sqrt();
            e.off = Some(off);
            (f.x, f.y) = (e.x + off.0, e.y + off.1);
            // Somebody who stands by the rules but is still on the way there walks.
            if k < 1.0 {
                if f.pose == Pose::Stand && s > 0.1 * dt {
                    f.pose = Pose::Walk;
                    f.dir = match (step.0.abs() >= step.1.abs(), step.0 >= 0.0, step.1 >= 0.0) {
                        (true, true, _) => 0,
                        (true, false, _) => 2,
                        (false, _, true) => 1,
                        (false, _, false) => 3,
                    };
                    e.walked += s;
                }
            }
            if f.gait.dist >= 0.0 {
                f.gait.dist += e.walked;
            }
        }
        std::mem::swap(&mut g.prev, &mut g.next);
        crate::people::LotGrid::end();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::motion_tests::{fixture, frame, DT};
    use std::collections::HashMap;

    /// Steps over `cap` tiles in one frame of figures followed by id, and how many figures stood in a moving car.
    fn run(off: bool, frames: usize) -> (usize, usize, usize, f32) {
        let mut s = fixture().expect("fixture");
        s.set_pace(crate::Pace::Month);
        s.set_clock_hour(8.0);
        let mut hour = 8.0;
        let (mut g, mut v) = (Glide { off, ..Glide::default() }, Vec::new());
        let mut prev: HashMap<u32, (f32, f32)> = HashMap::new();
        let (mut jumps, mut hit, mut seen, mut worst) = (0, 0, 0, 0.0f32);
        for _ in 0..frames {
            frame(&mut s, Some(hour));
            hour += DT / 3600.0;
            s.people_view_glide_into(&mut v, &mut g, DT as f32);
            assert_eq!(v.len(), g.ids.len());
            for (f, &id) in v.iter().zip(&g.ids) {
                if let Some(p) = prev.get(&id) {
                    let d = ((p.0 - f.x).powi(2) + (p.1 - f.y).powi(2)).sqrt();
                    seen += 1;
                    // (a pigeon in flight covers more)
                    if d > 0.15 && f.pose != Pose::Object {
                        jumps += 1;
                        worst = worst.max(d);
                    }
                }
                if s.traffic.vehicles.iter().any(|c| {
                    let b = c.footprint();
                    c.vel > 0.1 && f.x > b.x0 && f.x < b.x1 && f.y > b.y0 && f.y < b.y1
                }) {
                    hit += 1;
                }
            }
            prev = v.iter().zip(&g.ids).map(|(f, &i)| (i, (f.x, f.y))).collect();
        }
        (jumps, hit, seen, worst)
    }

    /// The rules at the kerb no longer throw anybody across the street in a frame, and the way there is not walked through cars.
    #[test]
    fn nobody_jumps_across_the_street() {
        let a = run(true, 900);
        let b = run(false, 900);
        eprintln!("glide: (jumps, frames inside a moving car, steps, worst) rules {a:?} eased {b:?}");
        assert!(a.0 > 5, "the fixture shows no jump to ease: {a:?}");
        assert!(b.2 > 50_000 && b.0 == 0 && b.1 == 0, "rules {a:?} eased {b:?}");
    }

    /// Where the rules move nobody, the eased view is the plain view, figure for figure.
    #[test]
    fn a_still_frame_is_the_plain_view() {
        let mut s = fixture().expect("fixture");
        s.set_clock_hour(12.0);
        s.warm_traffic(30.0);
        let (mut g, mut v, mut p) = (Glide::default(), Vec::new(), Vec::new());
        s.people_view_glide_into(&mut v, &mut g, DT as f32);
        s.people_view_into(&mut p);
        assert_eq!(v, p);
        s.people_view_glide_into(&mut v, &mut g, DT as f32);
        assert_eq!(v, p);
    }
}
