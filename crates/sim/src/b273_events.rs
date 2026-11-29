//! B273 round 3: the safety audit as events (one per pair per contact, one per
//! stay in a building or off the road), each with what a cause can be read from.
use crate::traffic::Vehicle;
use crate::Sim;
use std::collections::BTreeMap;

/// A contact ends when it has not been seen for this long (s).
const GAP: f64 = 2.0;

#[derive(Default)]
pub(crate) struct Events {
    /// what | who -> (start, last seen, deepest, samples, line)
    open: BTreeMap<String, (f64, f64, f32, u32, String)>,
    pub lines: Vec<String>,
    /// The signals' clock is the stepped one (SIG=step: lane/integ).
    stepped: bool,
    /// Pairs that began touching deeply at the last sample (PTRACE).
    pub fresh: Vec<(usize, usize)>,
}

pub(crate) fn who(v: &Vehicle) -> String {
    format!("{:?}{}{}", v.kind, v.started.to_bits() % 100_000, v.variant)
}

pub(crate) fn say(v: &Vehicle) -> String {
    let p = v.pose();
    format!(
        "{:?}({:.2},{:.2}) dir({:.0},{:.0}) vel {:.2} held {:.0} why {} deny {:?} trav {:.1} slot {} scene {} wreck {} unit {} siren {} give {:.1} mode {} booked {} granted {} force {} kerb {:.2}",
        v.kind, p.0 .0, p.0 .1, p.1 .0, p.1 .1, v.vel, v.held, v.jn.why, v.jn.deny, v.travelled, v.slot.is_some(), v.scene, v.wreck, v.em.unit, v.siren_on(), v.em.give, v.em.mode, v.jn.booked, v.jn.granted, v.jn.force_until, v.em.kerb
    )
}

fn depth(a: &crate::collide::Aabb, b: &crate::collide::Aabb) -> f32 {
    (a.x1.min(b.x1) - a.x0.max(b.x0)).min(a.y1.min(b.y1) - a.y0.max(b.y0))
}

impl Events {
    pub fn new() -> Self {
        Events { stepped: std::env::var("SIG").is_ok_and(|x| x == "step"), ..Default::default() }
    }

    fn touch(&mut self, t: f64, id: String, d: f32, line: impl FnOnce() -> String) {
        match self.open.get_mut(&id) {
            Some(e) => {
                e.1 = t;
                e.2 = e.2.max(d);
                e.3 += 1;
            }
            None => {
                self.open.insert(id, (t, t, d, 1, line()));
            }
        }
    }

    fn close(&mut self, t: f64, all: bool) {
        let ids: Vec<String> = self.open.iter().filter(|(_, e)| all || t - e.1 > GAP).map(|(k, _)| k.clone()).collect();
        for id in ids {
            let e = self.open.remove(&id).unwrap();
            self.lines.push(format!("EV {} t+{:.0}..{:.0} depth {:.2} n {} | {}", id.split('|').next().unwrap(), e.0, e.1, e.2, e.3, e.4));
        }
    }

    /// Twice a second, `t` s into the run.
    pub fn sample(&mut self, s: &Sim, t: f64) {
        let vs = &s.traffic.vehicles;
        let bx: Vec<_> = vs.iter().map(|v| v.footprint()).collect();
        for i in 0..vs.len() {
            for j in i + 1..vs.len() {
                if (vs[i].wreck && vs[j].wreck) || !bx[i].overlaps(&bx[j]) {
                    continue;
                }
                let d = depth(&bx[i], &bx[j]);
                let (a, b) = (vs[i].pose().1, vs[j].pose().1);
                let dot = a.0 * b.0 + a.1 * b.1;
                let m = if dot > 0.5 { "same" } else if dot < -0.5 { "opposite" } else { "cross" };
                let mut ids = [who(&vs[i]), who(&vs[j])];
                ids.sort();
                if d > 0.12 && !self.open.contains_key(&format!("pair-{m}|{}|{}", ids[0], ids[1])) {
                    self.fresh.push((i, j));
                }
                self.touch(t, format!("pair-{m}|{}|{}", ids[0], ids[1]), d, || format!("{} // {}", say(&vs[i]), say(&vs[j])));
            }
        }
        for (v, b) in vs.iter().zip(&bx) {
            let c = b.centre();
            let (tx, ty) = (c.0.floor() as i32, c.1.floor() as i32);
            let mut rep = crate::collide::OverlapReport::default();
            s.ground_faults(v, b, &mut rep);
            if rep.vehicle_building > 0 {
                self.touch(t, format!("building|{}", who(v)), 0.0, || format!("{} | {} | {:?}", say(v), rep.examples.join(" ; "), lots(s, tx, ty)));
            }
            if rep.vehicle_offroad > 0 {
                self.touch(t, format!("offroad|{}", who(v)), 0.0, || format!("{} | {} | {:?}", say(v), rep.examples.join(" ; "), lots(s, tx, ty)));
            }
        }
        for (k, b) in s.tram_bodies().iter().enumerate() {
            for (v, f) in vs.iter().zip(&bx).filter(|(v, _)| !v.wreck) {
                let d = depth(f, b);
                if d > 0.12 {
                    self.touch(t, format!("tram|{}", who(v)), d, || format!("body {k} at ({:.2},{:.2}) // {}", b.centre().0, b.centre().1, say(v)));
                }
            }
        }
        self.close(t, false);
    }

    /// One vehicle that drove past a red, seen from just before the step.
    pub fn red(&mut self, s: &Sim, v: &Vehicle, tile: (i32, i32), t: f64, before: &str) {
        let now = if self.stepped { s.motion_time() } else { s.motion_smooth() };
        let n = v.travelled + v.kind.length() * 0.5;
        let (a, b) = (v.dir_at((n - 0.6).max(0.0)), v.dir_at(n + 0.8));
        let cr = a.0 * b.1 - a.1 * b.0;
        let turn = if cr < -0.1 { "left" } else if cr > 0.1 { "right" } else { "ahead" };
        let axis = if a.0.abs() > 0.5 { 0 } else { 1 };
        let sig = s.traffic.signals.get(&tile).map(|q| (q.axis == axis, now - q.start, q.until - now));
        let kind = match sig {
            Some((true, age, _)) if age < 0.0 => "own-allred",
            Some((true, _, _)) => "own-green-left-or-left-phase",
            Some((false, age, _)) if age <= 1.0 => "handover",
            Some((false, _, _)) => "cross-green",
            None => "schedule",
        };
        let pre = s.traffic.em.preempted.contains(&tile);
        self.lines.push(format!("EV red-{kind} t+{t:.1} light {tile:?} turn {turn} sig {sig:?} preempted {pre} | before {before} | {}", say(v)));
    }

    pub fn finish(&mut self, t: f64) {
        self.close(t, true);
    }
}

pub(crate) fn before(v: &Vehicle) -> String {
    format!("[vel {:.2} why {} deny {:?} booked {} granted {} held {:.1} force {} creep {} give {:.1}]", v.vel, v.jn.why, v.jn.deny, v.jn.booked, v.jn.granted, v.held, v.jn.force_until, v.jn.creep_until, v.em.give)
}

fn lots(s: &Sim, tx: i32, ty: i32) -> Vec<String> {
    s.lots.iter().filter(|l| l.covers(tx, ty)).map(|l| format!("{:?} ({},{}) {}x{} finished {}", l.kind, l.x, l.y, l.w, l.h, l.finished())).collect()
}
