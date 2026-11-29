//! B176 (D168): everything that moves must move smoothly at the display rate.
//!
//! These tests step a city exactly the way the wallpaper does - `advance` by the
//! frame's real time, then `traffic_step` and `transport_step` by the same `dt` -
//! at 30 frames a second across several planning steps, and check that no
//! moving thing's drawn position steps further in one frame than its speed
//! allows. A thing that is posed off a coarse clock (the 20 s planning step,
//! `self.time`) instead of the smooth one jumps every time that clock ticks,
//! which is what the owner saw ("the cars driving right now are jumping from place
//! to place").
//!
//! Things carry no ids in the views, so each frame's things are matched to the
//! previous frame's by nearest neighbour inside their own source. A jump is a
//! thing that vanished from one place and reappeared a short way off in the
//! next frame (further than any of them can travel in one frame, nearer than a
//! few tiles), or a tracked thing whose step is larger than the cap.

use crate::people::Figure;
use crate::{Pace, Sim};

/// 30 fps, the wallpaper's default.
pub(crate) const DT: f64 = 1.0 / 30.0;

/// The fastest anything on the ground moves, tiles per second (a train or a
/// car on the open road is ~6 tiles/s at the wallpaper's scale; walkers are
/// ~1.5). One frame at this speed plus a small epsilon is the cap on a
/// frame-to-frame step.
const VMAX: f64 = 9.0;

pub(crate) fn fixture() -> Option<Sim> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../handbacks/fixtures");
    let p = root.join("desktop-dusk-2026-11-13.sav");
    Sim::load(&p).ok()
}

/// Steps between two point sets that look like a teleport: a point of `b` with
/// no point of `a` within `cap`, whose nearest point of `a` (that is itself
/// unmatched in `b`) is within `near`. Returns the step lengths.
pub(crate) fn teleports(a: &[(f32, f32)], b: &[(f32, f32)], cap: f32, near: f32) -> Vec<f32> {
    let d2 = |p: (f32, f32), q: (f32, f32)| (p.0 - q.0).powi(2) + (p.1 - q.1).powi(2);
    let lone_b: Vec<(f32, f32)> =
        b.iter().copied().filter(|&p| !a.iter().any(|&q| d2(p, q) <= cap * cap)).collect();
    let lone_a: Vec<(f32, f32)> =
        a.iter().copied().filter(|&p| !b.iter().any(|&q| d2(p, q) <= cap * cap)).collect();
    let mut used = vec![false; lone_a.len()];
    let mut out = Vec::new();
    for p in lone_b {
        let mut best: Option<(usize, f32)> = None;
        for (i, &q) in lone_a.iter().enumerate() {
            if used[i] {
                continue;
            }
            let d = d2(p, q).sqrt();
            if d <= near && best.map_or(true, |(_, bd)| d < bd) {
                best = Some((i, d));
            }
        }
        if let Some((i, d)) = best {
            used[i] = true;
            out.push(d);
        }
    }
    out
}

fn pts(f: &[Figure]) -> Vec<(f32, f32)> {
    f.iter().map(|f| (f.x, f.y)).collect()
}

/// One wallpaper frame: the sim clock, then the traffic and the transport with
/// the same real `dt` (lib.rs `run_loop` + `animate`).
pub(crate) fn frame(s: &mut Sim, real_hour: Option<f64>) {
    if let Some(h) = real_hour {
        s.set_real_clock(h);
    }
    s.advance(DT);
    s.traffic_step(DT);
    s.transport_step(DT);
}

#[derive(Default, Debug)]
pub(crate) struct Jumps {
    pub frames: usize,
    pub by_source: std::collections::BTreeMap<&'static str, (usize, f32)>,
}

impl Jumps {
    fn add(&mut self, src: &'static str, steps: &[f32]) {
        let e = self.by_source.entry(src).or_insert((0, 0.0));
        e.0 += steps.len();
        for &s in steps {
            e.1 = e.1.max(s);
        }
    }
    pub fn total(&self) -> usize {
        self.by_source.values().map(|v| v.0).sum()
    }
}

/// Run `frames` frames and collect the jumps per source. `real_hour` drives
/// D100's real clock the way the wallpaper does at the month pace (it moves by
/// `DT` a frame).
pub(crate) fn measure(s: &mut Sim, frames: usize, real_hour: Option<f64>) -> Jumps {
    let cap = (VMAX * DT) as f32 + 0.02;
    let near = 4.0;
    let mut j = Jumps::default();
    let mut prev: Option<Vec<Vec<(f32, f32)>>> = None;
    let mut hour = real_hour;
    for _ in 0..frames {
        frame(s, hour);
        if let Some(h) = hour.as_mut() {
            *h += DT / 3600.0;
        }
        let t = s.motion_smooth();
        // Exactly the hour `people_view_raw_into` uses.
        let hod = ((t + s.clock_offset) / 3600.0).rem_euclid(24.0);
        let mut sets: Vec<Vec<(f32, f32)>> = Vec::new();
        let mut v = Vec::new();
        // The people, source by source (the order of `people_view_raw_into`).
        let world = crate::people::World {
            map: &s.map,
            lots: &s.lots,
            fields: &s.fields,
            seed: s.seed,
            motor: s.motor_traffic(),
        };
        s.people.view_planned_into(&world, hod, t, s.weekday(), &mut v);
        sets.push(pts(&v));
        v.clear();
        s.bay_walkers(hod, &mut v);
        sets.push(pts(&v));
        v.clear();
        s.weekly_figures(hod, t, &mut v);
        sets.push(pts(&v));
        v.clear();
        s.little_lives_into(hod, t, &mut v);
        sets.push(pts(&v));
        v.clear();
        s.waiting_figures(hod, &mut v);
        sets.push(pts(&v));
        // The whole view as drawn (the kerb rule moves people too).
        s.people_view_into(&mut v);
        sets.push(pts(&v));
        // Vehicles: the sim's own, then the week's scheduled ones.
        sets.push(s.vehicles().iter().map(|v| v.pose().0).collect());
        let mut wv = Vec::new();
        s.weekly_vehicles_into(&mut wv);
        sets.push(wv.iter().map(|v| v.pose().0).collect());
        // Rail, trams, buses on lines, boats.
        sets.push(
            s.rail
                .movers
                .iter()
                .map(|m| {
                    let ((x, y), _) = m.boat_pose();
                    let (sx, sy) = if s.rest_heading(m).is_some() { s.rest_shift(m) } else { (0.0, 0.0) };
                    (x + sx, y + sy)
                })
                .collect(),
        );
        if let Some(p) = &prev {
            const NAMES: [&str; 9] = [
                "people.planned",
                "people.bay_walkers",
                "people.weekly",
                "people.little_lives",
                "people.waiting",
                "people.view(all)",
                "vehicles.sim",
                "vehicles.weekly",
                "rail.movers",
            ];
            for (k, name) in NAMES.iter().enumerate() {
                let steps = teleports(&p[k], &sets[k], cap, near);
                if !steps.is_empty() && std::env::var("B176_DUMP").map_or(false, |v| v == *name) {
                    eprintln!("f{} t{:.2} {name} n{}->{} {:?}", j.frames, s.motion_smooth(), p[k].len(), sets[k].len(), steps);
                    let d2 = |a: (f32, f32), b: (f32, f32)| ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt();
                    for (i, &q) in sets[k].iter().enumerate() {
                        if !p[k].iter().any(|&o| d2(o, q) <= cap) {
                            let mut ll = Vec::new();
                            s.little_lives_into(s.hod(), s.motion_smooth(), &mut ll);
                            let tag = if k == 3 { ll.get(i).map(|f| format!("{:?} {:?}", f.pose, f.prop)).unwrap_or_default() } else { String::new() };
                            eprintln!("   new #{i} {q:?} {tag}");
                        }
                    }
                    for (i, &q) in p[k].iter().enumerate() {
                        if !sets[k].iter().any(|&o| d2(o, q) <= cap) {
                            eprintln!("   old #{i} {q:?}");
                        }
                    }
                }
                j.add(name, &steps);
            }
        }
        prev = Some(sets);
        j.frames += 1;
    }
    j
}

#[test]
fn teleport_finder_sees_a_jump_and_not_a_glide() {
    let a = vec![(1.0, 1.0), (5.0, 5.0)];
    let b = vec![(1.1, 1.0), (6.5, 5.0)];
    let t = teleports(&a, &b, 0.32, 4.0);
    assert_eq!(t.len(), 1);
    assert!((t[0] - 1.5).abs() < 1e-4);
}

/// The diagnostic behind B176: prints the jumps per source over 50 s at 30 fps
/// (two and a half planning steps) at a few hours. `cargo test -p sim --release
/// motion_report -- --ignored --nocapture`.
#[test]
#[ignore]
fn motion_report() {
    for hour in [8.0f64, 13.0, 17.5, 21.0] {
        let Some(mut s) = fixture() else {
            eprintln!("no fixture");
            return;
        };
        let pace = match std::env::var("B176_PACE").as_deref() {
            Ok("day") => Pace::Day,
            Ok("week") => Pace::Week,
            _ => Pace::Month,
        };
        s.set_pace(pace);
        s.set_clock_hour(hour);
        let j = measure(&mut s, 1500, if pace == Pace::Day { None } else { Some(hour) });
        eprintln!("hour {hour}: {} frames, {} jumps: {:?}", j.frames, j.total(), j.by_source);
    }
}

/// D100's real clock: the hour everything is posed off (`smooth_time +
/// clock_offset`, as `people_view_raw_into` computes it) must advance by one
/// frame's time every frame. Before B176 the offset was pinned against the
/// planning-step clock, so the hour ran up to 20 s ahead and snapped back at
/// every planning step.
#[test]
fn the_drawn_hour_is_continuous_under_the_real_clock() {
    let mut s = Sim::new(5, Pace::Month, 41, 41);
    s.run_to(86400.0);
    let mut real = 10.0f64;
    let mut prev: Option<f64> = None;
    for _ in 0..(3.0 * crate::PLANNING_STEP / DT) as usize {
        s.set_real_clock(real);
        s.advance(DT);
        real += DT / 3600.0;
        let h = ((s.motion_smooth() + s.clock_offset) / 3600.0).rem_euclid(24.0) * 3600.0;
        if let Some(p) = prev {
            let d = h - p;
            assert!((d - DT).abs() < 0.01, "the drawn clock stepped {d:.3} s in a {DT:.3} s frame");
        }
        prev = Some(h);
    }
}

/// B280 (T191): under the wallpaper's real clock the drawn hour moves by exactly the frame's motion time, also when
/// the wall clock reads unevenly (late frames, several loop turns a frame), at any growth speed, and it still ends
/// up at the real time.
#[test]
fn the_followed_clock_never_steps_the_drawn_hour() {
    for speed in [1.0f64, 0.4, 60.0] {
        let mut s = Sim::new(5, Pace::Month, 41, 41);
        s.run_to(86400.0);
        // a wall clock whose reading jitters by +-20 ms round the motion's own time, trailing by 80 ms
        let mut wall = 16.3 * 3600.0;
        s.follow_real_clock(wall / 3600.0, 0.0, 0.0);
        let hour = |s: &Sim| (s.motion_smooth() + s.clock_offset).rem_euclid(86400.0);
        let mut prev = hour(&s);
        for k in 0..3000u32 {
            wall += DT;
            let jitter = ((k * 7919) % 41) as f64 / 1000.0 - 0.02 + 0.08;
            s.follow_real_clock((wall + jitter) / 3600.0, DT, DT * speed);
            s.advance_with_real(DT, DT * speed);
            let h = hour(&s);
            assert!((h - prev - DT).abs() < 1e-6, "speed {speed} frame {k}: the drawn hour stepped {:.4} s in a {DT:.4} s frame", h - prev);
            prev = h;
        }
        assert!((prev - wall).abs() < 0.3, "speed {speed}: {prev} against {wall}");
    }
}

/// A clock that is wrong by seconds is worked off at 5 % of real time; one that is wrong by more is set.
#[test]
fn the_followed_clock_slews_small_errors_and_sets_large_ones() {
    let mut s = Sim::new(5, Pace::Month, 41, 41);
    s.run_to(86400.0);
    let mut wall = 9.0 * 3600.0;
    s.follow_real_clock(9.0, 0.0, 0.0);
    wall += 2.0;
    let mut prev = s.motion_smooth() + s.clock_offset;
    for _ in 0..(60.0 / DT) as usize {
        wall += DT;
        s.follow_real_clock(wall / 3600.0, DT, DT);
        s.advance(DT);
        let h = s.motion_smooth() + s.clock_offset;
        assert!(h - prev >= DT - 1e-9 && h - prev <= DT * 1.051, "{}", h - prev);
        prev = h;
    }
    assert!((prev.rem_euclid(86400.0) - wall).abs() < 0.3);
    s.follow_real_clock(11.0, DT, DT);
    s.advance(DT);
    assert!((s.hod() - 11.0).abs() < 0.01);
}

/// The residents on their trips, the sim's own vehicles and the rail, tram, bus
/// and boat movers never teleport, at month pace with the real clock on, across
/// planning steps, morning and evening rush (the fixture is the owner's desktop city).
#[test]
fn walkers_vehicles_and_transport_do_not_jump() {
    for hour in [8.0f64, 17.5] {
        let Some(mut s) = fixture() else { panic!("fixture missing") };
        s.set_pace(Pace::Month);
        s.set_clock_hour(hour);
        // 45 s: two planning steps.
        let j = measure(&mut s, 1350, Some(hour));
        for src in ["people.planned", "vehicles.sim", "vehicles.weekly", "rail.movers", "people.waiting", "people.weekly"] {
            let n = j.by_source.get(src).map_or(0, |v| v.0);
            assert_eq!(n, 0, "hour {hour}: {n} jumps in {src} ({:?})", j.by_source);
        }
    }
}

/// The week's scheduled vehicles (the bin lorry, the market vans, the buses of
/// the week) glide: their list is in a fixed order, so each one is followed by
/// index, and no frame moves one further than a frame at their speed allows.
#[test]
fn scheduled_vehicles_glide() {
    let Some(mut s) = fixture() else { panic!("fixture missing") };
    s.set_pace(Pace::Month);
    let cap = (VMAX * DT) as f32 + 0.02;
    let mut seen = 0usize;
    for hour in [7.0f64, 8.5, 10.0, 12.0, 16.8, 20.0, 23.5] {
        s.set_clock_hour(hour);
        let mut prev: Vec<(f32, f32)> = Vec::new();
        let mut real = hour;
        for _ in 0..700 {
            frame(&mut s, Some(real));
            real += DT / 3600.0;
            let mut v = Vec::new();
            s.weekly_vehicles_into(&mut v);
            let now: Vec<(f32, f32)> = v.iter().map(|v| v.pose().0).collect();
            if now.len() == prev.len() {
                for (a, b) in prev.iter().zip(now.iter()) {
                    let d = ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt();
                    assert!(d <= cap, "hour {hour}: a scheduled vehicle stepped {d:.2} tiles in one frame");
                    seen += 1;
                }
            }
            prev = now;
        }
    }
    assert!(seen > 500, "only {seen} scheduled-vehicle steps measured: the test saw no lorry, van or bus");
}
