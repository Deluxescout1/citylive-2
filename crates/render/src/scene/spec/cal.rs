//! Calendar events in the scene (B212 stage 2): the marathon (closure,
//! runners, kerb crowds, marshals, water station, clean-up), the parade's
//! barriers and sweeper, the Christmas market, Halloween's trick-or-treaters
//! and pumpkins, the New Year countdown crowd and the private rockets.
//!
//! Every figure here is placed so it stands on open ground or the closed road
//! and never on another one (`event_figure_report` checks it): runners keep to
//! lanes a shoulder apart at one speed per lane, so nobody runs through anybody;
//! spectators stand on a jittered grid off the road; walkers follow pavement
//! lines in front of the houses.

use super::*;
use crate::people::POSE_RUN;

/// The marathon's slot (world::customs): roads closed 07:00, runners from
/// 08:00, the last ones in by ~12:40, clean-up from 13:15, open again at 14:00.
pub(crate) const MARA_HOURS: f32 = 7.0;
const RUN_FROM: f32 = 1.0;
const CLEAN_FROM: f32 = 6.25;
/// A road tile is 3.5 m (worldscale::PX_PER_M_EDGE).
const TILE_M: f32 = 3.5;
const MARATHON_M: f32 = 42_195.0;
/// Lanes on each side of the course: lateral offset (tiles), pace (m/s), gap
/// between runners (tiles). Elite ~5.4 m/s, a 3 h runner ~3.9, 4 h ~2.9
/// (World Athletics / big-city finishing distributions).
const LANES: [(f32, f32, f32); 3] = [(0.10, 5.4, 4.0), (0.24, 3.8, 1.4), (0.38, 2.9, 1.1)];
/// Spectator rows behind the barriers, and the barrier line.
const CROWD_ROWS: [f32; 2] = [0.86, 1.18];
const BARRIER_OFF: f32 = 0.64;

fn hs2(a: u32, b: u32) -> f32 {
    tex::hash1(a.wrapping_mul(0x9E37_79B1) ^ b.wrapping_mul(0x85EB_CA6B).rotate_left(5))
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The out-and-back course along the avenue: out on one side, a U-turn, back
/// on the other, a U-turn at the start line. Each lane is its own loop, the
/// lanes nested, so they never cross.
struct Course<'a> {
    av: &'a [(f32, f32)],
    n: f32,
}

impl Course<'_> {
    fn new(av: &[(f32, f32)]) -> Option<Course<'_>> {
        (av.len() >= 10).then(|| Course { av, n: (av.len() - 1) as f32 })
    }
    fn len(&self, r: f32) -> f32 {
        2.0 * self.n + 2.0 * std::f32::consts::PI * r
    }
    /// Position and heading `u` tiles round the loop of lane radius `r`.
    fn at(&self, r: f32, u: f32) -> (f32, f32, f32, f32) {
        let pi = std::f32::consts::PI;
        let n = self.n;
        let u = u.rem_euclid(self.len(r));
        let nrm = |d: (f32, f32)| (-d.1, d.0);
        if u < n {
            let (x, y) = path_at(self.av, u);
            let d = path_dir(self.av, u);
            let m = nrm(d);
            (x - m.0 * r, y - m.1 * r, d.0, d.1)
        } else if u < n + pi * r {
            let th = (u - n) / r;
            let (cx, cy) = path_at(self.av, n);
            let d = path_dir(self.av, n);
            let m = nrm(d);
            let (s, c) = th.sin_cos();
            (cx + d.0 * r * s - m.0 * r * c, cy + d.1 * r * s - m.1 * r * c, d.0 * c + m.0 * s, d.1 * c + m.1 * s)
        } else if u < 2.0 * n + pi * r {
            let s = n - (u - n - pi * r);
            let (x, y) = path_at(self.av, s);
            let d = path_dir(self.av, s);
            let m = nrm(d);
            (x + m.0 * r, y + m.1 * r, -d.0, -d.1)
        } else {
            let th = (u - 2.0 * n - pi * r) / r;
            let (cx, cy) = path_at(self.av, 0.0);
            let d = path_dir(self.av, 0.0);
            let m = nrm(d);
            let (s, c) = th.sin_cos();
            (cx - d.0 * r * s + m.0 * r * c, cy - d.1 * r * s + m.1 * r * c, -d.0 * c - m.0 * s, -d.1 * c - m.1 * s)
        }
    }
}

impl Scene {
    /// B212: the road tiles an event has closed now (the parade route or the
    /// marathon course), for the sim to keep clear. Empty when none.
    pub fn event_closure(&mut self) -> Vec<(i32, i32)> {
        self.anchors();
        let ev = self.spec.events;
        if ev.parade.is_none() && ev.marathon.is_none() {
            return Vec::new();
        }
        let Some(a) = self.spec.anchors.as_ref() else { return Vec::new() };
        let mut v: Vec<(i32, i32)> = Vec::new();
        for &(x, y) in &a.avenue {
            let t = (x.floor() as i32, y.floor() as i32);
            if self.map.in_bounds(t.0, t.1) && self.map.at(t.0, t.1).kind.is_lane() && !v.contains(&t) {
                v.push(t);
            }
        }
        v
    }

    /// Hour into the marathon slot (0 at 07:00), when one is on.
    fn mara_h(&self) -> Option<f32> {
        self.spec.events.marathon.map(|p| p * MARA_HOURS)
    }

    /// Is this point open ground a person can stand on (not a building lot, not
    /// water, not a blocking prop, in the map)?
    pub(super) fn standable(&self, x: f32, y: f32, road_ok: bool) -> bool {
        let (ix, iy) = (x.floor() as i32, y.floor() as i32);
        if !self.map.in_bounds(ix, iy) {
            return false;
        }
        let t = self.map.at(ix, iy);
        let solid = self.spec.anchors.as_ref().and_then(|a| a.solid.get((iy * self.map.w + ix) as usize).copied()).unwrap_or(self.city_key[(iy * self.map.w + ix) as usize] != 0);
        !(solid || t.is_water() || blocks(t.prop) || (!road_ok && t.kind.is_lane()))
    }

    /// The marathon's figures: runners, the crowd behind the barriers,
    /// marshals, the water-station volunteers, the clean-up crew.
    pub(super) fn crowd_marathon(&self, v: &mut Vec<Figure>, a: &Anchors) {
        let Some(h) = self.mara_h() else { return };
        let Some(c) = Course::new(&a.avenue) else { return };
        let seed = self.seed as u32;
        let t = self.spec.day_secs - (7.0 + RUN_FROM) * 3600.0;
        // Runners.
        if t > 0.0 {
            for (j, &(r, mps, gap)) in LANES.iter().enumerate() {
                let l = c.len(r);
                let vt = mps / TILE_M;
                let laps = (MARATHON_M / TILE_M / l).round().max(1.0);
                let finish = laps * l;
                let n = ((l / gap).floor() as i32 - 1).max(1);
                for i in 0..n {
                    let d = vt * t - i as f32 * gap;
                    if d < 0.0 || d > finish {
                        continue;
                    }
                    let (x, y, dx, dy) = c.at(r, d);
                    let hh = hs2(seed ^ 0x3A1, (j * 1000) as u32 + i as u32);
                    let tone = [0u8, 1, 2, 3, 4, 5, 6, 7, 10, 12][(hh * 10.0) as usize % 10];
                    v.push(Figure { x, y, pose: POSE_RUN, tone, child: false, prop: 0, dir: dir_code(dx, dy), open: true, lift: 0, frame: 0, gait: Gait::along(d) });
                }
            }
        }
        let cleaning = h >= CLEAN_FROM;
        let sweep_s = if cleaning { (h - CLEAN_FROM) / (MARA_HOURS - CLEAN_FROM) * c.n } else { -1.0 };
        // The water station, a third of the way out, on the out side.
        let ws = (c.n * 0.4).floor();
        // Spectators: two rows behind the barriers on both kerbs; they come for
        // the start, thin out as the slow runners come in, gone for the sweep.
        let dens = smoothstep(RUN_FROM - 0.6, RUN_FROM + 0.4, h) * (1.0 - smoothstep(4.8, CLEAN_FROM, h)) * 0.9 + 0.06;
        for i in 0..=(c.n as i32) {
            let s = i as f32;
            if cleaning && s < sweep_s + 2.0 {
                continue;
            }
            let (px, py) = path_at(c.av, s);
            let (dx, dy) = path_dir(c.av, s);
            for (si, &side) in [-1.0f32, 1.0].iter().enumerate() {
                for (ri, off) in CROWD_ROWS.iter().enumerate() {
                    let hh = hs2(seed ^ 0x5EC, (i as u32) * 13 + si as u32 * 5 + ri as u32 * 3);
                    if hh > dens * if ri == 0 { 1.0 } else { 0.6 } {
                        continue;
                    }
                    if side < 0.0 && (s - ws).abs() < 1.5 {
                        continue;
                    }
                    let jit = (hs2(seed, i as u32 * 7 + ri as u32 + si as u32 * 31) - 0.5) * 0.36;
                    let (x, y) = (px + dx * jit - dy * side * off, py + dy * jit + dx * side * off);
                    if !self.standable(x, y, false) {
                        continue;
                    }
                    let face = dir_code(dy * side, -dx * side);
                    let pose = if hh < dens * 0.45 { POSE_WAVE } else if hh < dens * 0.7 { POSE_CHAT } else { POSE_STAND };
                    v.push(Figure { x, y, pose, tone: (i as usize * 3 + (hh * 11.0) as usize) as u8 % 8, child: hh > dens * 0.88, prop: 0, dir: face, open: true, lift: 0, frame: 0, gait: Gait::NONE });
                }
            }
        }
        // Marshals in hi-vis every eight tiles, at the kerb inside the barriers.
        if !cleaning {
            for k in 0..((c.n / 8.0) as i32) {
                let s = k as f32 * 8.0 + 4.5;
                let (px, py) = path_at(c.av, s);
                let (dx, dy) = path_dir(c.av, s);
                let side = if k % 2 == 0 { 1.0 } else { -1.0 };
                let (x, y) = (px - dy * side * 0.52, py + dx * side * 0.52);
                if self.standable(x, y, true) {
                    v.push(Figure { x, y, pose: POSE_STAND, tone: 8, child: false, prop: 0, dir: dir_code(dy * side, -dx * side), open: true, lift: 0, frame: 0, gait: Gait::NONE });
                }
            }
            // Two volunteers at the water table, handing out cups.
            if h >= RUN_FROM - 0.2 {
                let (px, py) = path_at(c.av, ws);
                let (dx, dy) = path_dir(c.av, ws);
                for (k, along) in [-0.22f32, 0.22].iter().enumerate() {
                    let (x, y) = (px + dx * along + dy * 0.98, py + dy * along - dx * 0.98);
                    if self.standable(x, y, false) {
                        v.push(Figure { x, y, pose: if k == 0 { POSE_WORK } else { POSE_WAVE }, tone: 8, child: false, prop: 0, dir: dir_code(-dy, dx), open: true, lift: 0, frame: 0, gait: Gait::NONE });
                    }
                }
            }
        } else {
            // The clean-up crew lifting the barriers just ahead of the sweeper.
            for (k, &side) in [-1.0f32, 1.0].iter().enumerate() {
                let s = sweep_s + 1.2 + k as f32 * 0.4;
                if s > c.n {
                    continue;
                }
                let (px, py) = path_at(c.av, s);
                let (dx, dy) = path_dir(c.av, s);
                let (x, y) = (px - dy * side * 0.5, py + dx * side * 0.5);
                if self.standable(x, y, true) {
                    v.push(Figure { x, y, pose: POSE_WORK, tone: 9, child: false, prop: 0, dir: dir_code(-dy * side, dx * side), open: true, lift: 0, frame: 0, gait: Gait::NONE });
                }
            }
        }
    }

    /// The barriers along a closed route (marathon or parade), the water table,
    /// and the sweeper: drawn per frame under the people.
    pub(super) fn draw_closure(&self, dst: &mut Framebuffer, a: &Anchors) {
        let ev = self.spec.events;
        let mara = self.mara_h();
        if ev.parade.is_none() && mara.is_none() {
            return;
        }
        let Some(c) = Course::new(&a.avenue) else { return };
        let h = mara.unwrap_or(0.0);
        let cleaning = mara.is_some() && h >= CLEAN_FROM;
        let sweep_s = if cleaning { (h - CLEAN_FROM) / (MARA_HOURS - CLEAN_FROM) * c.n } else { -1.0 };
        for i in 0..=(c.n as i32) {
            let s = i as f32;
            if cleaning && s < sweep_s + 1.0 {
                continue;
            }
            let (px, py) = path_at(c.av, s);
            let (dx, dy) = path_dir(c.av, s);
            for side in [-1.0f32, 1.0] {
                let (x, y) = (px - dy * side * BARRIER_OFF, py + dx * side * BARRIER_OFF);
                if !self.standable(x, y, true) {
                    continue;
                }
                let lvl = self.map.surface_level_at(x, y) as u8;
                art::barrier(dst, &self.cam, x, y, lvl, dx.abs() >= dy.abs());
            }
        }
        if mara.is_some() && !cleaning && h >= RUN_FROM - 0.2 {
            let ws = (c.n * 0.4).floor();
            let (px, py) = path_at(c.av, ws);
            let (dx, dy) = path_dir(c.av, ws);
            let (x, y) = (px + dy * 0.76, py - dx * 0.76);
            if self.standable(x, y, false) {
                art::water_table(dst, &self.cam, x, y, self.map.surface_level_at(x, y) as u8);
            }
        }
        // The sweeper: an orange truck brushing the course behind the last
        // runners (marathon), or behind the parade's tail.
        let sw = if cleaning {
            Some(sweep_s)
        } else if let Some(p) = ev.parade {
            self.parade_head(a, p).map(|(head, _)| head - 24.0).filter(|s| *s >= 0.0 && *s <= c.n)
        } else {
            None
        };
        if let Some(s) = sw {
            let (px, py) = path_at(c.av, s);
            let (dx, dy) = path_dir(c.av, s);
            let (x, y) = (px - dy * 0.18, py + dx * 0.18);
            let lvl = self.map.surface_level_at(x, y) as u8;
            art::pickup(dst, &self.cam, x, y, lvl, if dx.abs() >= dy.abs() { if dx > 0.0 { 0 } else { 2 } } else if dy > 0.0 { 1 } else { 3 }, palette::rgb(0xf0, 0x80, 0x20));
        }
    }

    /// The damage the closure's moving parts make: the sweeper and the barriers
    /// it lifts.
    pub(super) fn closure_rects(&self) -> Vec<Rect> {
        let Some(a) = self.spec.anchors.as_ref() else { return Vec::new() };
        let Some(c) = Course::new(&a.avenue) else { return Vec::new() };
        let ev = self.spec.events;
        let s = match (self.mara_h(), ev.parade) {
            (Some(h), _) if h >= CLEAN_FROM => (h - CLEAN_FROM) / (MARA_HOURS - CLEAN_FROM) * c.n,
            (_, Some(p)) => match self.parade_head(a, p) {
                Some((head, _)) => head - 24.0,
                None => return Vec::new(),
            },
            _ => return Vec::new(),
        };
        let mut r = Rect::new(i32::MAX, i32::MAX, i32::MIN, i32::MIN);
        for k in -2..=3 {
            let (x, y) = path_at(c.av, s + k as f32);
            let lvl = self.level_px(self.map.surface_level_at(x, y) as u8);
            let p = self.cam.project(x, y, lvl);
            r = r.union(&Rect::new(p.0 as i32 - 80, p.1 as i32 - 60, p.0 as i32 + 80, p.1 as i32 + 30));
        }
        vec![r]
    }

    /// Doorstep spots of the houses: (pavement point, front, index), in view.
    fn house_doors(&self) -> Vec<((f32, f32), u8, usize)> {
        let mut v = Vec::new();
        for (i, o) in self.city.iter().enumerate() {
            if !matches!(o.kind, crate::city::ObjKind::House | crate::city::ObjKind::Townhouse) || o.stage != crate::city::Stage::Finished {
                continue;
            }
            let (x0, y0, w, h) = (o.x as f32, o.y as f32, o.w as f32, o.h as f32);
            let p = match o.front {
                0 => (x0 + w + 0.3, y0 + h * 0.5),
                1 => (x0 + w * 0.5, y0 + h + 0.3),
                2 => (x0 - 0.3, y0 + h * 0.5),
                _ => (x0 + w * 0.5, y0 - 0.3),
            };
            if self.standable(p.0, p.1, true) && self.is_visible(p.0 as i32, p.1 as i32) {
                v.push((p, o.front, i));
            }
        }
        v
    }

    /// Halloween: groups of children in costume (a witch in black, a ghost in
    /// white, a pumpkin in orange, a wizard in purple) with a grown-up, walking
    /// the pavement from door to door, 17:00-21:00. Where Halloween is only a
    /// light custom (`scale` < 0.5, e.g. Japan) there is no door-to-door: a few
    /// costumed grown-ups stroll the square instead.
    pub(super) fn crowd_halloween(&self, v: &mut Vec<Figure>, a: &Anchors) {
        let Some(p) = self.spec.events.halloween else { return };
        let scale = self.spec.events.halloween_scale;
        let seed = self.seed as u32;
        let t = self.spec.day_secs;
        let costumes = [11u8, 10, 7, 5];
        if scale < 0.5 {
            if let Some(sq) = a.square {
                // A few costumed grown-ups strolling round the square.
                for (i, (x, y, dx, dy, u)) in aisle_loop(&sq, t, 0.5 * scale / 0.25).into_iter().enumerate() {
                    if self.standable(x, y, false) {
                        v.push(Figure { x, y, pose: POSE_WALK, tone: costumes[i % 4], child: false, prop: 0, dir: dir_code(dx, dy), open: true, lift: 0, frame: 0, gait: Gait::along(u) });
                    }
                }
            }
            return;
        }
        // Peak 18:00-19:30 (the slot is 17:00-21:00).
        let busy = smoothstep(0.0, 0.25, p) * (1.0 - smoothstep(0.7, 1.0, p));
        let doors = self.house_doors();
        // Pair each house with its nearest neighbour on the same side of the
        // street (once each), so no two groups share a stretch of pavement.
        let mut used = vec![false; doors.len()];
        let mut pairs: Vec<(usize, usize)> = Vec::new();
        for i in 0..doors.len() {
            if used[i] {
                continue;
            }
            let mut best: Option<(f32, usize)> = None;
            for j in 0..doors.len() {
                if i == j || used[j] || doors[i].1 != doors[j].1 {
                    continue;
                }
                let (pa, pb) = (doors[i].0, doors[j].0);
                let d = ((pa.0 - pb.0).powi(2) + (pa.1 - pb.1).powi(2)).sqrt();
                // Same pavement line: aligned on the axis across the street.
                let aligned = if doors[i].1 % 2 == 0 { (pa.0 - pb.0).abs() < 0.2 } else { (pa.1 - pb.1).abs() < 0.2 };
                if !aligned || !(1.0..5.0).contains(&d) {
                    continue;
                }
                let clear = (1..10).all(|k| {
                    let f = k as f32 / 10.0;
                    self.standable(pa.0 + (pb.0 - pa.0) * f, pa.1 + (pb.1 - pa.1) * f, true)
                });
                // No other door on the stretch between them (pairs never overlap).
                let between = doors.iter().enumerate().any(|(k, dk)| {
                    k != i && k != j && dk.1 == doors[i].1 && {
                        let q = dk.0;
                        let on_line = if doors[i].1 % 2 == 0 { (q.0 - pa.0).abs() < 0.2 } else { (q.1 - pa.1).abs() < 0.2 };
                        let t = ((q.0 - pa.0) * (pb.0 - pa.0) + (q.1 - pa.1) * (pb.1 - pa.1)) / (d * d);
                        on_line && (-0.15..1.15).contains(&t)
                    }
                });
                if clear && !between && best.map_or(true, |(bd, _)| d < bd) {
                    best = Some((d, j));
                }
            }
            if let Some((_, j)) = best {
                used[i] = true;
                used[j] = true;
                pairs.push((i, j));
            }
        }
        let want = ((pairs.len() as f32) * busy).round() as usize;
        for (g, &(i, j)) in pairs.iter().enumerate().take(want.min(16)) {
            let (pa, pb) = (doors[i].0, doors[j].0);
            let len = ((pa.0 - pb.0).powi(2) + (pa.1 - pb.1).powi(2)).sqrt();
            // ~0.9 m/s walking, a 25 s wait at each door.
            let walk = len * TILE_M / 0.9;
            let period = 2.0 * (walk + 25.0);
            let ph = (t + hs2(seed, 777 + g as u32) * period).rem_euclid(period);
            let (f, fwd) = if ph < 25.0 {
                (0.0, true)
            } else if ph < 25.0 + walk {
                ((ph - 25.0) / walk, true)
            } else if ph < 50.0 + walk {
                (1.0, false)
            } else {
                (1.0 - (ph - 50.0 - walk) / walk, false)
            };
            let (ux, uy) = ((pb.0 - pa.0) / len, (pb.1 - pa.1) / len);
            let (dx, dy) = if fwd { (ux, uy) } else { (-ux, -uy) };
            let walking = (25.0..25.0 + walk).contains(&ph) || ph >= 50.0 + walk;
            let (cx, cy) = (pa.0 + (pb.0 - pa.0) * f, pa.1 + (pb.1 - pa.1) * f);
            let kids = 2 + (hs2(seed, 600 + g as u32) * 2.0) as usize;
            // Side by side across the pavement, a shoulder apart, the grown-up on
            // the kerb side (so nobody changes place when the group turns).
            let out = match doors[i].1 {
                0 => (1.0, 0.0),
                1 => (0.0, 1.0),
                2 => (-1.0, 0.0),
                _ => (0.0, -1.0),
            };
            for k in 0..=kids {
                let lat = k as f32 * 0.15 - 0.1;
                let (x, y) = (cx + out.0 * lat, cy + out.1 * lat);
                let adult = k == kids;
                let pose = if walking { POSE_WALK } else if k == 0 { POSE_WAVE } else { POSE_STAND };
                let tone = if adult { (g as u8 * 3) % 8 } else { costumes[(g + k) % 4] };
                v.push(Figure { x, y, pose, tone, child: !adult, prop: 0, dir: dir_code(dx, dy), open: true, lift: 0, frame: 0, gait: Gait::along(f * len + k as f32 * 0.3) });
            }
        }
    }

    /// Lit pumpkins on the doorsteps facing the camera (Halloween, full custom).
    pub(super) fn draw_pumpkins(&self, dst: &mut Framebuffer, lit: bool) {
        let ev = self.spec.events;
        if ev.halloween.is_none() || ev.halloween_scale < 0.5 {
            return;
        }
        let seed = self.seed as u32;
        for o in &self.city {
            if !matches!(o.kind, crate::city::ObjKind::House | crate::city::ObjKind::Townhouse) || o.stage != crate::city::Stage::Finished || o.front > 1 {
                continue;
            }
            // About two houses in three put pumpkins out (US surveys: ~45-70 %
            // of households carve one), two or three on the step.
            if hs2(seed ^ 0x9A3, o.seed) > 0.65 {
                continue;
            }
            let (x0, y0, w, h) = (o.x as f32, o.y as f32, o.w as f32, o.h as f32);
            let lvl = self.level_px(o.level);
            let n = 2 + (hs2(seed ^ 0x9A4, o.seed) * 2.0) as i32;
            for k in 0..n {
                let f = 0.5 + k as f32 * 0.09;
                let (x, y) = if o.front == 0 { (x0 + w + 0.07, y0 + h * f) } else { (x0 + w * f, y0 + h + 0.07) };
                let p = self.cam.project(x, y, lvl);
                art::pumpkin(dst, p.0 as i32, p.1 as i32, lit);
            }
        }
    }

    /// The New Year countdown crowd at the waterfront: a dense, jittered grid of
    /// people on the open ground round the show site, facing the show; they
    /// cheer once it is midnight.
    pub(super) fn crowd_countdown(&self, v: &mut Vec<Figure>, a: &Anchors) {
        let Some(p) = self.spec.events.countdown else { return };
        let Some((sx, sy)) = a.show_tile else { return };
        let seed = self.seed as u32;
        let hour = self.spec.day_secs / 3600.0;
        let cheer = hour < 1.0;
        // It fills over the evening; after midnight it drifts home.
        let fill = if cheer { 1.0 - smoothstep(0.3, 1.0, p) * 0.8 } else { 0.25 + 0.75 * smoothstep(0.0, 0.85, p) };
        let step = 0.34f32;
        let rad = 6.0f32;
        let n = (rad * 2.0 / step) as i32;
        for gy in 0..n {
            for gx in 0..n {
                let (x0, y0) = (sx - rad + gx as f32 * step, sy - rad + gy as f32 * step);
                let d = ((x0 - sx).powi(2) + (y0 - sy).powi(2)).sqrt();
                if d > rad || d < 0.6 {
                    continue;
                }
                let h = hs2(seed ^ 0xC0DE, (gy * 977 + gx) as u32);
                // Thicker near the water.
                if h > fill * (1.1 - d / rad * 0.7) {
                    continue;
                }
                let (x, y) = (x0 + (hs2(seed, (gy * 31 + gx) as u32) - 0.5) * 0.14, y0 + (hs2(seed, (gy * 37 + gx) as u32 + 5) - 0.5) * 0.14);
                if !self.standable(x, y, false) {
                    continue;
                }
                let pose = if cheer { if h < 0.6 { POSE_WAVE } else { POSE_PLAY } } else if h < 0.3 { POSE_CHAT } else { POSE_STAND };
                v.push(Figure { x, y, pose, tone: (h * 97.0) as u8 % 8, child: h > 0.9, prop: 0, dir: dir_code(sx - x, sy - y), open: true, lift: 0, frame: 0, gait: Gait::NONE });
            }
        }
    }

    /// The Christmas market: huts at the stall spots and the tree, drawn per
    /// frame (snow on the roofs when it lies).
    pub(super) fn draw_xmas_market(&self, dst: &mut Framebuffer, a: &Anchors, lit: bool) {
        if self.spec.events.christmas_market.is_none() {
            return;
        }
        let Some(sq) = a.square else { return };
        let snow = self.weather.snow_cover > 0.15;
        let (tx, ty) = xmas_tree_spot(&sq);
        let mut items: Vec<(f32, f32, i32)> = sq.stall_spots(true).iter().enumerate().map(|(i, &(x, y))| (x, y, i as i32)).collect();
        items.push((tx, ty, -1));
        // Back to front, so a nearer hut hides the one behind it.
        items.sort_by(|p, q| (p.0 + p.1).partial_cmp(&(q.0 + q.1)).unwrap());
        for (x, y, i) in items {
            if i < 0 {
                art::xmas_tree(dst, &self.cam, x, y, sq.level, snow, lit, self.seed as u32);
            } else {
                art::xmas_hut(dst, &self.cam, x, y, sq.level, i as u8, snow, lit);
            }
        }
    }

    /// The private rockets over the houses at New Year (fewer where the law
    /// limits them): screen points of houses, in view.
    pub(super) fn rocket_sites(&self) -> Vec<(f32, f32)> {
        let mut v = Vec::new();
        for o in &self.city {
            if !matches!(o.kind, crate::city::ObjKind::House) || o.stage != crate::city::Stage::Finished {
                continue;
            }
            let lvl = self.level_px(o.level);
            let p = self.cam.project(o.x as f32 + o.w as f32 * 0.5 + 0.6, o.y as f32 + o.h as f32 * 0.5 + 0.6, lvl);
            if p.0 > 40.0 && p.0 < self.width() as f32 - 40.0 && p.1 > self.sky_h as f32 + 120.0 {
                v.push(p);
            }
        }
        v.truncate(80);
        v
    }

    /// Every event figure now on stands somewhere a person can stand and no two
    /// share the same spot: (figures, on blocked ground, overlapping pairs).
    /// The B202-style physics check for the calendar events (B212).
    pub fn event_figure_report(&self) -> (usize, usize, usize) {
        let figs = &self.spec.extra;
        let mut bad = 0;
        for f in figs {
            if f.lift == 0 && !self.standable(f.x, f.y, true) {
                bad += 1;
            }
        }
        // The event's own props: a figure is not inside a hut, the tree, the
        // water table or a barrier.
        let mut props: Vec<(f32, f32, f32)> = Vec::new();
        if let Some(a) = self.spec.anchors.as_ref() {
            if let (Some(sq), true) = (a.square, self.spec.events.christmas_market.is_some()) {
                for (x, y) in sq.stall_spots(true) {
                    props.push((x, y, 0.3));
                }
                let (tx, ty) = xmas_tree_spot(&sq);
                props.push((tx, ty, 0.35));
            }
            if let (Some(c), true) = (Course::new(&a.avenue), self.spec.events.parade.is_some() || self.mara_h().is_some()) {
                for i in 0..=(c.n as i32) {
                    let (px, py) = path_at(c.av, i as f32);
                    let (dx, dy) = path_dir(c.av, i as f32);
                    for side in [-1.0f32, 1.0] {
                        props.push((px - dy * side * BARRIER_OFF, py + dx * side * BARRIER_OFF, 0.08));
                    }
                }
            }
        }
        for f in figs {
            if f.lift == 0 && props.iter().any(|&(x, y, r)| (f.x - x).powi(2) + (f.y - y).powi(2) < r * r) {
                bad += 1;
            }
        }
        // Pairs closer than a shoulder width (0.12 tiles = 0.42 m), on a grid.
        let mut grid: std::collections::HashMap<(i32, i32), Vec<usize>> = Default::default();
        for (i, f) in figs.iter().enumerate() {
            grid.entry(((f.x * 4.0).floor() as i32, (f.y * 4.0).floor() as i32)).or_default().push(i);
        }
        let mut pairs = 0;
        for (i, f) in figs.iter().enumerate() {
            let (cx, cy) = ((f.x * 4.0).floor() as i32, (f.y * 4.0).floor() as i32);
            for dy in -1..=1 {
                for dx in -1..=1 {
                    if let Some(list) = grid.get(&(cx + dx, cy + dy)) {
                        for &j in list {
                            if j > i && figs[j].lift == f.lift {
                                let d = ((figs[j].x - f.x).powi(2) + (figs[j].y - f.y).powi(2)).sqrt();
                                if d < 0.12 {
                                    pairs += 1;
                                }
                            }
                        }
                    }
                }
            }
        }
        (figs.len(), bad, pairs)
    }
}

/// The Christmas market's visitors: strollers going round the aisle on one
/// loop (up one side, back the other, at one walking pace, so nobody walks
/// through anybody) and customers at the side huts' counters.
pub(super) fn crowd_xmas(v: &mut Vec<Figure>, sq: &Square, t: f32, seed: u32) {
    for (i, (x, y, dx, dy, u)) in aisle_loop(sq, t, 1.0).into_iter().enumerate() {
        let h = hs2(seed ^ 0x4A5, i as u32);
        v.push(Figure { x, y, pose: POSE_WALK, tone: (i * 3) as u8 % 8, child: h > 0.85, prop: 0, dir: dir_code(dx, dy), open: true, lift: 0, frame: 0, gait: Gait::along(u) });
    }
    // Customers at the counters of the side huts (not the back row).
    for (k, &(x, y)) in sq.stall_spots(false).iter().enumerate() {
        if hs2(seed, k as u32 + 5000) < 0.75 {
            let toward = if x < sq.x + sq.w * 0.5 { 0.5 } else { -0.5 };
            v.push(Figure { x: x + toward, y: y + 0.12, pose: POSE_CHAT, tone: (k + 4) as u8 % 8, child: false, prop: 0, dir: if toward > 0.0 { 2 } else { 0 }, open: true, lift: 0, frame: 0, gait: Gait::NONE });
        }
    }
}

/// Walkers going round the square's aisle on one loop (up one side, back the
/// other, one pace): position, heading and distance walked. `fill` 0..1 of the
/// loop's room (one walker every 0.55 tiles at 1).
pub(super) fn aisle_loop(sq: &Square, t: f32, fill: f32) -> Vec<(f32, f32, f32, f32, f32)> {
    let ((ax, ay), (_, by)) = sq.aisle();
    let (y0, y1) = (ay + 0.2, by - 0.7);
    let r = 0.17f32;
    let mut out = Vec::new();
    if y1 <= y0 + 0.5 {
        return out;
    }
    let pi = std::f32::consts::PI;
    let leg = y1 - y0;
    let len = 2.0 * leg + 2.0 * pi * r;
    let slots = (len / 0.55) as i32;
    let speed = 0.9 / TILE_M * 0.8;
    for i in 0..slots {
        if (i as f32 + 0.5) / slots as f32 > fill {
            continue;
        }
        let u = (t * speed + i as f32 * len / slots as f32).rem_euclid(len);
        out.push(if u < leg {
            (ax + r, y0 + u, 0.0, 1.0, u)
        } else if u < leg + pi * r {
            let th = (u - leg) / r;
            (ax + r * th.cos(), y1 + r * th.sin(), -th.sin(), th.cos(), u)
        } else if u < 2.0 * leg + pi * r {
            (ax - r, y1 - (u - leg - pi * r), 0.0, -1.0, u)
        } else {
            let th = (u - 2.0 * leg - pi * r) / r;
            (ax - r * th.cos(), y0 - r * th.sin(), th.sin(), -th.cos(), u)
        });
    }
    out
}

/// Where the market's tree stands: the front-left of the square, clear of the
/// stage (front right) and the fountain (middle).
pub(super) fn xmas_tree_spot(sq: &Square) -> (f32, f32) {
    (sq.x + sq.w * 0.3, sq.y + 0.75)
}
