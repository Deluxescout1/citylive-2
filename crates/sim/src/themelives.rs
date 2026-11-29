//! B243 stage 3: the moving life of the walled city and the adventure realm,
//! as figures (pure functions of the sim clock, like the little lives, so a
//! reload or a catch-up shows the same moment).
//!
//! * **Walled city:** a garrison patrols the ring walls' walks with pikes,
//!   and now and then a hill giant walks out of the plains to the outer
//!   ring, beats on it while the cannons fire, and goes back ([`GiantVisit`]).
//!   The giant and the smoke are handed over as figures with their own prop
//!   codes; the scene draws them in its theme pass (they are far taller than
//!   a person).
//! * **Adventure realm:** chickens and burrow critters on the training field,
//!   adventurers with swords and staves sparring with them, a gold sparkle
//!   now and then over one who levels up; the smith at the anvil; miners
//!   wheeling ore out of the mine mouth; fishers on the jetties; customers in
//!   and out of the bank hall.
//! * **Brass city** (stage 4): the mooring crew walking round the airship
//!   mast's foot; a stoker wheeling coal to the gasworks' retort house.
//! * **Resettled ruins** (stage 4): scavengers wheeling parts away from the
//!   wrecks, gardeners at the beds, builders on a ruin's scaffold while it
//!   is being made good, traders at the salvage market by day and people
//!   round its fire barrels at night.

use map::theme::{PropKind, GIANT_M, PX_PER_M, RING_WALL_M};

use crate::littlelives::{coat, dir_vec, f01, h3, Ctx};
use crate::people::{Figure, Gait, Pose, Prop};
use crate::{Lot, Sim};

/// One giant's visit to the outer wall (one day's).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GiantVisit {
    /// Sim time it sets out (seconds).
    pub start: f64,
    /// The ring-wall tile it comes to.
    pub target: (i32, i32),
    /// Where it walks from (out on the plain) and where it stops (at the
    /// wall's foot, outside).
    pub from: (f32, f32),
    pub at: (f32, f32),
}

/// A visit's phases, in sim seconds from its start: the walk in, the attack
/// on the wall (the cannons firing), the walk back.
pub const GIANT_IN: f64 = 360.0;
pub const GIANT_STRIKE: f64 = 1800.0;
pub const GIANT_OUT: f64 = 420.0;
thread_local! {
    static THEME_LIVES_OFF: bool = std::env::var("B243_NO_LIVES").is_ok();
}

/// About one day in this many brings a giant.
const GIANT_DAYS: u64 = 9;

impl Sim {
    /// The walled city's rings, as (lots of the ring in angle order),
    /// innermost first. A ring's tiles were put down in one go, round the
    /// middle by angle, so consecutive lots of one ring are neighbours on the
    /// wall (but for the gates and gaps).
    pub(crate) fn ring_lots(&self) -> Vec<Vec<&Lot>> {
        let mut rings: Vec<(f64, Vec<&Lot>)> = Vec::new();
        for l in self.lots.iter().filter(|l| l.theme_piece() == Some(PropKind::RingWall)) {
            match rings.iter_mut().find(|r| (r.0 - l.started).abs() < 1.0) {
                Some(r) => r.1.push(l),
                None => rings.push((l.started, vec![l])),
            }
        }
        rings.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
        rings.into_iter().map(|r| r.1).collect()
    }

    /// The middle of the rings (the innermost ring's centre).
    fn ring_middle(&self, rings: &[Vec<&Lot>]) -> Option<(f32, f32)> {
        let r = rings.first()?;
        let (x0, x1) = (r.iter().map(|l| l.x).min()?, r.iter().map(|l| l.x).max()?);
        let (y0, y1) = (r.iter().map(|l| l.y).min()?, r.iter().map(|l| l.y).max()?);
        Some(((x0 + x1) as f32 * 0.5 + 0.5, (y0 + y1) as f32 * 0.5 + 0.5))
    }

    /// The giant's visit on `day` (days since the epoch of the sim clock),
    /// if one comes: walled cities only, once the rings stand, about one day
    /// in nine, setting out between 08:00 and 13:00 towards a tile of the
    /// outer ring that is in the picture.
    pub fn giant_visit(&self, day: i64) -> Option<GiantVisit> {
        if self.theme != map::Theme::WalledCity || day < 3 {
            return None;
        }
        let h = (self.seed ^ 0x4749_414E_5400_0243)
            .wrapping_add(day as u64)
            .wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let h = h ^ (h >> 31);
        if h % GIANT_DAYS != 0 {
            return None;
        }
        let rings = self.ring_lots();
        let outer = rings.last()?;
        let (cx, cy) = self.ring_middle(&rings)?;
        // A tile of the outer ring where the giant, standing outside it, is
        // wholly in the picture (its feet and its head) and not in the haze
        // behind the town; the ring's sides first, where the wall does not
        // hide it (on the far side it would stand behind the wall).
        let place = |l: &Lot| -> Option<((f32, f32), (f32, f32), f32)> {
            let (tx, ty) = (l.x as f32 + 0.5, l.y as f32 + 0.5);
            let (dx, dy) = (tx - cx, ty - cy);
            let n = (dx * dx + dy * dy).sqrt().max(0.1);
            let (ox, oy) = (dx / n, dy / n);
            let at = (tx + ox * 1.7, ty + oy * 1.7);
            let (ax, ay) = (at.0 as i32, at.1 as i32);
            if !self.map.in_bounds(ax, ay) || self.behind_horizon(ax, ay) {
                return None;
            }
            let z = self.map.at(ax, ay).min_level() as i32 * map::iso_consts::height_unit();
            let head = (GIANT_M * PX_PER_M) as i32 + 20;
            if self.frame_known() && !(self.in_frame(ax, ay, z, 90) && self.in_frame(ax, ay, z + head, 40)) {
                return None;
            }
            // Screen sideways-ness of the outward direction: 1 = straight to
            // a side, 0 = straight towards or away from the camera.
            let side = ((ox - oy).abs() / ((ox - oy).abs() + (ox + oy).abs()).max(0.01)).clamp(0.0, 1.0);
            // Away from the camera (up the screen) is hidden by the wall.
            if ox + oy < -0.5 {
                return None;
            }
            Some((at, (ox, oy), side))
        };
        let mut cands: Vec<(&Lot, (f32, f32), (f32, f32))> = outer
            .iter()
            .filter_map(|l| place(l).filter(|p| p.2 > 0.55).map(|p| (*l, p.0, p.1)))
            .collect();
        if cands.is_empty() {
            cands = outer.iter().filter_map(|l| place(l).map(|p| (*l, p.0, p.1))).collect();
        }
        if cands.is_empty() {
            return None;
        }
        let (t, at, (ox, oy)) = cands[((h >> 8) % cands.len() as u64) as usize];
        let (tx, ty) = (t.x as f32 + 0.5, t.y as f32 + 0.5);
        let lim = |v: f32, m: i32| v.clamp(1.0, m as f32 - 2.0);
        let from = (lim(tx + ox * 22.0, self.map.w), lim(ty + oy * 22.0, self.map.h));
        let hour = 8 + ((h >> 20) % 6) as i64;
        Some(GiantVisit { start: (day * 24 + hour) as f64 * 3600.0, target: (t.x, t.y), from, at })
    }

    /// Where a giant is at `time`: feet, facing, and its prop (walking frame
    /// or the strike), if one is out.
    pub fn giant_now(&self, time: f64) -> Option<((f32, f32), u8, Prop)> {
        let day = (time / 86400.0).floor() as i64;
        let v = self.giant_visit(day)?;
        let s = time - v.start;
        if !(0.0..GIANT_IN + GIANT_STRIKE + GIANT_OUT).contains(&s) {
            return None;
        }
        let lerp = |a: (f32, f32), b: (f32, f32), f: f32| (a.0 + (b.0 - a.0) * f, a.1 + (b.1 - a.1) * f);
        let len = ((v.at.0 - v.from.0).powi(2) + (v.at.1 - v.from.1).powi(2)).sqrt();
        // A stride every ~0.9 tiles of ground.
        let step = |d: f32| if ((d / 0.9) as i32) % 2 == 0 { Prop::GiantA } else { Prop::GiantB };
        if s < GIANT_IN {
            let f = (s / GIANT_IN) as f32;
            let p = lerp(v.from, v.at, f);
            Some((p, dir_vec(v.at.0 - v.from.0, v.at.1 - v.from.1), step(f * len)))
        } else if s < GIANT_IN + GIANT_STRIKE {
            // Blows every few seconds; a step back between some of them.
            let k = s - GIANT_IN;
            let prop = if (k % 5.0) < 1.6 { Prop::GiantStrike } else { Prop::GiantA };
            Some((v.at, dir_vec(v.at.0 - v.from.0, v.at.1 - v.from.1), prop))
        } else {
            let f = ((s - GIANT_IN - GIANT_STRIKE) / GIANT_OUT) as f32;
            let p = lerp(v.at, v.from, f);
            Some((p, dir_vec(v.from.0 - v.at.0, v.from.1 - v.at.1), step(f * len)))
        }
    }

    /// The feed's giant lines, from the hourly pass: when one sets out and
    /// when it is driven off.
    pub(crate) fn giant_story(&mut self) {
        let hour = (self.time / 3600.0).floor() as i64;
        let day = hour.div_euclid(24);
        let Some(v) = self.giant_visit(day) else { return };
        let start_h = (v.start / 3600.0).floor() as i64;
        let h = self.seed.wrapping_add(day as u64);
        if std::env::var("THEME_DEBUG").is_ok() && hour == start_h {
            eprintln!("giant visit day {day} start {:.2} h target {:?} from {:?}", v.start / 3600.0 - (day * 24) as f64, v.target, v.from);
        }
        if hour == start_h {
            const OUT: [&str; 3] = [
                "A giant walks out of the plains toward the outer wall. The garrison runs to the cannons.",
                "The bell in the gate tower rings: a giant is coming across the fields outside the outer ring.",
                "A hill giant, moss on its shoulders, is seen striding toward the outer wall.",
            ];
            self.push_story(OUT[(h % 3) as usize]);
        } else if hour == start_h + 1 {
            const BACK: [&str; 3] = [
                "Cannon fire drives the giant back into the plains. The outer wall held.",
                "The giant beats on the outer wall, then turns back under the cannons. No breach.",
                "After half an hour at the outer wall the giant gives up and walks away. The garrison cheers.",
            ];
            self.push_story(BACK[(h % 3) as usize]);
        }
    }

    /// The themes' figures (see the module notes).
    pub(crate) fn ll_theme(&self, c: &Ctx, out: &mut Vec<Figure>) {
        // A bench switch (the handback's cost split): the town without them.
        if THEME_LIVES_OFF.with(|v| *v) {
            return;
        }
        match self.theme {
            map::Theme::WalledCity => self.ll_walled(c, out),
            map::Theme::AdventureRealm => self.ll_realm(c, out),
            map::Theme::Steampunk => self.ll_brass(c, out),
            map::Theme::Overgrown => self.ll_ruins(c, out),
            _ => {}
        }
    }

    fn ll_walled(&self, c: &Ctx, out: &mut Vec<Figure>) {
        let rings = self.ring_lots();
        let night = !(6.0..21.0).contains(&c.hour);
        for (ri, ring) in rings.iter().enumerate() {
            let n = (ring.len() / 14).clamp(1, 8) / if night { 2 } else { 1 };
            for k in 0..n.max(1) {
                let j = (k * ring.len()) / n.max(1) + (h3(ri as u32, k as u32, 0x5E7) % 5) as usize;
                // A run of five wall tiles, each beside the last.
                let run: Vec<&Lot> = ring.iter().skip(j).take(5).copied().collect();
                if run.len() < 5 || run.windows(2).any(|w| (w[0].x - w[1].x).abs() + (w[0].y - w[1].y).abs() != 1) {
                    continue;
                }
                let stage = run[0].storeys.min(2) as usize;
                let lift = (RING_WALL_M[stage] * PX_PER_M * 0.5).round() as u8;
                // Up and down the run, 0.25 tiles a second, a pause at each end.
                let period = 44.0f64;
                let ph = (c.time + f01(h3(ri as u32, k as u32, 0x5E8)) as f64 * period) % period;
                let (f, walking, back) = if ph < 18.0 {
                    (ph / 18.0, true, false)
                } else if ph < 22.0 {
                    (1.0, false, false)
                } else if ph < 40.0 {
                    (1.0 - (ph - 22.0) / 18.0, true, true)
                } else {
                    (0.0, false, true)
                };
                let pos = f as f32 * 4.0;
                let i = (pos.floor() as usize).min(3);
                let t = pos - i as f32;
                let (a, b) = (run[i], run[i + 1]);
                let x = a.x as f32 + 0.5 + (b.x - a.x) as f32 * t;
                let y = a.y as f32 + 0.5 + (b.y - a.y) as f32 * t;
                let (ddx, ddy) = ((b.x - a.x) as f32, (b.y - a.y) as f32);
                let dir = if back { dir_vec(-ddx, -ddy) } else { dir_vec(ddx, ddy) };
                out.push(Figure {
                    x,
                    y,
                    pose: if walking { Pose::Walk } else { Pose::Stand },
                    tone: 2 + (k as u8 % 3),
                    child: false,
                    prop: Prop::Pike,
                    dir,
                    open: true,
                    lift,
                    gait: if walking { Gait::along((c.time * 0.22) as f32) } else { Gait::NONE },
                });
            }
        }
        // The giant and, while it is at the wall, the cannons' smoke along
        // the walk either side of it.
        if let Some((p, dir, prop)) = self.giant_now(c.time) {
            out.push(Figure {
                x: p.0,
                y: p.1,
                pose: Pose::Object,
                tone: 0,
                child: false,
                prop,
                dir,
                open: true,
                lift: 0,
                gait: Gait::NONE,
            });
            let day = (c.time / 86400.0).floor() as i64;
            if let (Some(v), Some(outer)) = (self.giant_visit(day), rings.last()) {
                let s = c.time - v.start;
                if (GIANT_IN..GIANT_IN + GIANT_STRIKE).contains(&s) {
                    let at = outer.iter().position(|l| (l.x, l.y) == v.target).unwrap_or(0);
                    for (m, off) in [-4i32, -2, 2, 4].iter().enumerate() {
                        let idx = (at as i32 + off).rem_euclid(outer.len() as i32) as usize;
                        let l = outer[idx];
                        // Each gun fires every 7 s; the puff hangs 2.5 s.
                        let ph = (s + m as f64 * 1.9) % 7.0;
                        if ph > 2.5 {
                            continue;
                        }
                        let stage = l.storeys.min(2) as usize;
                        let rise = (ph * 6.0) as u8;
                        out.push(Figure {
                            x: l.x as f32 + 0.5,
                            y: l.y as f32 + 0.5,
                            pose: Pose::Object,
                            tone: (ph * 4.0) as u8,
                            child: false,
                            prop: Prop::CannonSmoke,
                            dir: 0,
                            open: true,
                            lift: (RING_WALL_M[stage] * PX_PER_M * 0.5) as u8 + rise,
                            gait: Gait::NONE,
                        });
                    }
                }
            }
        }
    }

    fn ll_realm(&self, c: &Ctx, out: &mut Vec<Figure>) {
        let day = (6.5..20.5).contains(&c.hour);
        let obj = |x: f32, y: f32, prop: Prop, dir: u8, lift: u8| Figure {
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
        for l in &self.lots {
            let Some(kind) = l.theme_piece() else { continue };
            let (x0, y0) = (l.x as f32, l.y as f32);
            let seed = l.seed;
            match kind {
                PropKind::TrainingField => {
                    // The creatures wander between spots inside the fence.
                    let spot = |k: u32, seg: u32| -> (f32, f32) {
                        let h = h3(seed, k, seg);
                        (0.45 + f01(h) * 2.1, 0.45 + f01(h >> 7) * 2.1)
                    };
                    let mut beasts: Vec<(f32, f32)> = Vec::new();
                    for k in 0..6u32 {
                        let critter = k >= 4;
                        if !day && !critter {
                            continue; // the hens are shut in at night
                        }
                        let period = if critter { 9.0 } else { 14.0 };
                        let seg = (c.time / period).floor() as u32 + k * 31;
                        let f = ((c.time / period).fract()) as f32;
                        let (a, b) = (spot(k, seg), spot(k, seg + 1));
                        // Move for the first half of a stretch, then stop.
                        let m = (f * 2.0).min(1.0);
                        let p = (a.0 + (b.0 - a.0) * m, a.1 + (b.1 - a.1) * m);
                        let dir = dir_vec(b.0 - a.0, b.1 - a.1);
                        let prop = if critter {
                            if m < 1.0 && (c.time * 3.0) as i64 % 2 == 0 { Prop::CritterB } else { Prop::CritterA }
                        } else if m >= 1.0 && (c.time * 1.5 + k as f64) as i64 % 3 != 0 {
                            Prop::ChickenPeck
                        } else {
                            Prop::Chicken
                        };
                        out.push(obj(x0 + p.0, y0 + p.1, prop, dir, 0));
                        beasts.push(p);
                    }
                    if !day || c.wet && (c.time as i64 / 600) % 2 == 0 {
                        continue;
                    }
                    // Adventurers: each closes on a creature, then swings.
                    let n = 2 + (c.living / 900).min(2);
                    for m in 0..n {
                        let target = beasts.get(m % beasts.len().max(1)).copied().unwrap_or((1.5, 1.5));
                        let hm = h3(seed, m as u32, 0xAD7);
                        let side = [(0.45f32, 0.0f32), (0.0, 0.45), (-0.45, 0.0), (0.0, -0.45)][(hm % 4) as usize];
                        let at = ((target.0 + side.0).clamp(0.2, 2.8), (target.1 + side.1).clamp(0.2, 2.8));
                        let dir = dir_vec(target.0 - at.0, target.1 - at.1);
                        let staff = hm % 3 == 0;
                        out.push(Figure {
                            x: x0 + at.0,
                            y: y0 + at.1,
                            pose: Pose::Work,
                            tone: coat(hm),
                            child: false,
                            prop: if staff { Prop::Staff } else { Prop::Sword },
                            dir,
                            open: true,
                            lift: 0,
                            gait: Gait::NONE,
                        });
                        // Now and then a level-up: a gold burst rising for
                        // three seconds over the adventurer.
                        let cycle = 40.0 + (hm % 25) as f64;
                        let ph = (c.time + (hm % 97) as f64) % cycle;
                        if ph < 3.0 {
                            let rise = (ph * 7.0) as u8;
                            out.push(obj(x0 + at.0, y0 + at.1 + 0.02, Prop::Sparkle, 0, rise));
                        }
                    }
                }
                PropKind::Smithy if (6.0..20.0).contains(&c.hour) => {
                    out.push(Figure {
                        x: x0 + 1.0,
                        y: y0 + 1.25,
                        pose: Pose::Work,
                        tone: 5,
                        child: false,
                        prop: Prop::None,
                        dir: 1,
                        open: true,
                        lift: 0,
                        gait: Gait::NONE,
                    });
                    // A customer waits at the front now and then.
                    if (c.time / 300.0) as i64 % 3 != 0 {
                        out.push(Figure {
                            x: x0 + 1.5,
                            y: y0 + 1.85,
                            pose: Pose::Stand,
                            tone: coat(h3(seed, (c.time / 300.0) as u32, 0x5A1)),
                            child: false,
                            prop: Prop::Sword,
                            dir: 3,
                            open: true,
                            lift: 0,
                            gait: Gait::NONE,
                        });
                    }
                }
                PropKind::Mine if (6.0..19.0).contains(&c.hour) => {
                    // A miner wheels ore from the mouth to the heap and back.
                    for m in 0..2u32 {
                        let period = 60.0;
                        let ph = ((c.time + m as f64 * 30.0) % period) / period;
                        let (a, b) = ((0.6f32, 0.9f32), (1.6f32, 1.7f32));
                        let (f, out_bound) = if ph < 0.5 { (ph * 2.0, true) } else { (2.0 - ph * 2.0, false) };
                        let f = f as f32;
                        let p = (a.0 + (b.0 - a.0) * f, a.1 + (b.1 - a.1) * f);
                        let dir = if out_bound { dir_vec(b.0 - a.0, b.1 - a.1) } else { dir_vec(a.0 - b.0, a.1 - b.1) };
                        out.push(Figure {
                            x: x0 + p.0,
                            y: y0 + p.1,
                            pose: Pose::Walk,
                            tone: 6 + m as u8,
                            child: false,
                            prop: if out_bound { Prop::Barrow } else { Prop::None },
                            dir,
                            open: true,
                            lift: 0,
                            gait: Gait::along((c.time * 0.3) as f32),
                        });
                    }
                }
                PropKind::Jetty if (5.0..21.0).contains(&c.hour) && !(c.wet && seed % 2 == 0) => {
                    // At the jetty's end, facing the water.
                    let (dx, dy) = [(1.0f32, 0.0f32), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)][(l.front % 4) as usize];
                    out.push(Figure {
                        x: x0 + 0.5 + dx * 0.75,
                        y: y0 + 0.5 + dy * 0.75,
                        pose: Pose::Stand,
                        tone: coat(seed),
                        child: false,
                        prop: Prop::Rod,
                        dir: l.front % 4,
                        open: true,
                        lift: 2,
                        gait: Gait::NONE,
                    });
                }
                PropKind::BankHall if (8.0..17.0).contains(&c.hour) => {
                    // Customers in and out of the door (on the hall's front).
                    for m in 0..3u32 {
                        let period = 80.0;
                        let ph = ((c.time + m as f64 * 27.0) % period) / period;
                        let door = (1.5f32, 3.0f32);
                        let away = (0.4 + m as f32 * 1.1, 3.6f32);
                        let (f, going) = if ph < 0.5 { (ph * 2.0, true) } else { (2.0 - ph * 2.0, false) };
                        let f = f as f32;
                        let p = (away.0 + (door.0 - away.0) * f, away.1 + (door.1 - away.1) * f);
                        let dir = if going { dir_vec(door.0 - away.0, door.1 - away.1) } else { dir_vec(away.0 - door.0, away.1 - door.1) };
                        out.push(Figure {
                            x: x0 + p.0,
                            y: y0 + p.1,
                            pose: Pose::Walk,
                            tone: coat(h3(seed, m, (c.time / period) as u32)),
                            child: false,
                            prop: if going { Prop::None } else { Prop::Bag },
                            dir,
                            open: true,
                            lift: 0,
                            gait: Gait::along((c.time * 0.25) as f32),
                        });
                    }
                }
                _ => {}
            }
        }
    }

    /// A figure doing one thing on the spot (or walking, with `walk`).
    #[allow(clippy::too_many_arguments)]
    fn fig(x: f32, y: f32, pose: Pose, tone: u8, prop: Prop, dir: u8, lift: u8, gait: Gait) -> Figure {
        Figure { x, y, pose, tone, child: false, prop, dir, open: true, lift, gait }
    }

    /// A walker shuttling between two spots of a piece over `period` s
    /// (out with `prop`, back empty-handed).
    fn shuttle(c: &Ctx, x0: f32, y0: f32, a: (f32, f32), b: (f32, f32), period: f64, off: f64, tone: u8, prop: Prop) -> Figure {
        let ph = ((c.time + off) % period) / period;
        let (f, out_bound) = if ph < 0.5 { (ph * 2.0, true) } else { (2.0 - ph * 2.0, false) };
        let f = f as f32;
        let p = (a.0 + (b.0 - a.0) * f, a.1 + (b.1 - a.1) * f);
        let dir = if out_bound { dir_vec(b.0 - a.0, b.1 - a.1) } else { dir_vec(a.0 - b.0, a.1 - b.1) };
        Sim::fig(
            x0 + p.0,
            y0 + p.1,
            Pose::Walk,
            tone,
            if out_bound { prop } else { Prop::None },
            dir,
            0,
            Gait::along((c.time * 0.28) as f32),
        )
    }

    fn ll_brass(&self, c: &Ctx, out: &mut Vec<Figure>) {
        let day = (6.0..21.0).contains(&c.hour);
        for l in &self.lots {
            let Some(kind) = l.theme_piece() else { continue };
            let (x0, y0) = (l.x as f32, l.y as f32);
            let seed = l.seed;
            match kind {
                PropKind::AirshipMast if day => {
                    // Two of the crew walk the mast's foot, one hauls a line.
                    for m in 0..2u32 {
                        let period = 50.0 + m as f64 * 13.0;
                        let a = ((c.time / period + m as f64 * 0.5) % 1.0) as f32 * std::f32::consts::TAU;
                        let (px, py) = (1.0 + a.cos() * 0.8, 1.0 + a.sin() * 0.8);
                        let dir = dir_vec(-a.sin(), a.cos());
                        out.push(Sim::fig(x0 + px, y0 + py, Pose::Walk, coat(h3(seed, m, 0xB1)), Prop::None, dir, 0, Gait::along((c.time * 0.25) as f32)));
                    }
                    out.push(Sim::fig(x0 + 1.55, y0 + 1.6, Pose::Work, coat(h3(seed, 9, 0xB2)), Prop::None, 3, 0, Gait::NONE));
                }
                PropKind::Gasometer if (5.0..22.0).contains(&c.hour) => {
                    out.push(Sim::shuttle(c, x0, y0, (0.4, 2.6), (2.4, 2.7), 70.0, (seed % 37) as f64, 6, Prop::Barrow));
                }
                _ => {}
            }
        }
    }

    fn ll_ruins(&self, c: &Ctx, out: &mut Vec<Figure>) {
        let day = (6.5..20.0).contains(&c.hour);
        for l in &self.lots {
            let Some(kind) = l.theme_piece() else { continue };
            let (x0, y0) = (l.x as f32, l.y as f32);
            let seed = l.seed;
            let stage = l.storeys.min(2);
            match kind {
                PropKind::Wrecks if day && !(c.wet && seed % 2 == 0) => {
                    // One strips a car on its knees, one wheels the parts away.
                    out.push(Sim::fig(x0 + 1.3, y0 + 1.75, Pose::Work, coat(h3(seed, 1, 0xC1)), Prop::None, 3, 0, Gait::NONE));
                    out.push(Sim::shuttle(c, x0, y0, (1.7, 1.9), (2.6, 3.2), 64.0, (seed % 41) as f64, coat(h3(seed, 2, 0xC1)), Prop::Barrow));
                }
                PropKind::Gardens if day => {
                    for m in 0..(1 + stage as u32) {
                        let k = h3(seed, m, (c.time / 240.0) as u32);
                        let (u, v) = (0.5 + f01(k) * 2.0, 0.5 + f01(k >> 8) * 2.0);
                        out.push(Sim::fig(x0 + u, y0 + v, Pose::Work, coat(h3(seed, m, 0xC2)), if m == 1 { Prop::Bucket } else { Prop::None }, (k % 4) as u8, 0, Gait::NONE));
                    }
                }
                // The builders while the shell is being made good.
                PropKind::RuinTower if day && stage == 1 => {
                    for m in 0..2u32 {
                        let lift = (40 + m * 60) as u8;
                        let shift = ((c.time / 90.0 + m as f64) % 2.0) as f32 * 0.5;
                        out.push(Sim::fig(x0 + 1.6 + shift, y0 + 1.95, Pose::Work, coat(h3(seed, m, 0xC3)), Prop::None, 1, lift, Gait::NONE));
                    }
                }
                PropKind::SalvageMarket => {
                    if day {
                        // Traders behind their trestles, buyers coming and going.
                        for m in 0..3u32 {
                            out.push(Sim::fig(x0 + 0.7 + m as f32 * 0.8, y0 + 0.9, Pose::Stand, coat(h3(seed, m, 0xC4)), Prop::None, 1, 0, Gait::NONE));
                        }
                        let n = 2 + (c.living / 1200).min(3) as u32;
                        for m in 0..n {
                            let a = (0.3 + f01(h3(seed, m, 0xC5)) * 2.4, 3.2f32);
                            let b = (0.7 + (m % 3) as f32 * 0.8, 1.6f32);
                            out.push(Sim::shuttle(c, x0, y0, a, b, 90.0, m as f64 * 23.0, coat(h3(seed, m, 0xC6)), Prop::Bag));
                        }
                    } else if c.hour >= 20.0 || c.hour < 1.0 {
                        // Round the fire barrels in the evening.
                        for (b, (bu, bv)) in [(0.6f32, 2.3f32), (2.3, 2.2)].iter().enumerate() {
                            for m in 0..3u32 {
                                let a = m as f32 * 2.1 + b as f32;
                                let (u, v) = (bu + a.cos() * 0.42, bv + a.sin() * 0.42);
                                out.push(Sim::fig(x0 + u, y0 + v, Pose::Stand, coat(h3(seed, m + b as u32 * 5, 0xC7)), Prop::None, dir_vec(bu - u, bv - v), 0, Gait::NONE));
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
}
