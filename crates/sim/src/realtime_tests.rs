//! B241 (D192): real-time movers, paced growth.
//!
//! the owner: "can we get the people on my desktop to move at a normal pace?" At the
//! day pace (scale 30) the whole sim, movers included, ran 30x real time. Now
//! there are two clocks: the growth clock (`Sim::time`, at the pace scale) and
//! the motion clock (`Sim::motion_time` / `motion_smooth`, at real speed). These
//! tests drive a city frame by frame exactly as the wallpaper does (D100's real
//! clock on, `advance` by the frame's real time, then the traffic and transport
//! by the same `dt`) and check:
//!
//! - a walker covers 1.2-1.5 m/s of real distance per real second at the day
//!   pace, the same as at the month pace;
//! - a car cruises at a town street's real speed at the day pace;
//! - growth keeps the pace (the growth clock runs at 30x real at the day pace)
//!   while the motion clock runs at 1x, and a growth step does not move it;
//! - old saves load with no lag, new saves keep it.
//!
//! Scale: a tile is about 7 m (D108: "the pre-B103 world was already consistent
//! with itself at about 7 m per tile"; the H109 scale table).

use crate::people::Pose;
use crate::{Pace, Sim};

/// Metres per tile: 7.0 — the D108/H109 table ("a tile is about 7 m") and the
/// terrain rule `worldscale::PX_PER_M_EDGE` (9.14 px/m along a 64 px tile
/// edge). The other ruler in the D182 real-proportions table, the person
/// (18 px = 1.75 m → 10.29 px/m → 6.22 m of ground per tile), puts the same
/// walk at 1.24 m/s instead of 1.40: both are inside the brief's 1.2-1.5 m/s,
/// which is why the pace was set to `WALK_TILES_S` (0.2 tiles/s).
const METRES_PER_TILE: f64 = 7.0;

/// The wallpaper's frame. 10 fps keeps the test quick; the clocks are
/// continuous, so the frame rate does not change any speed.
const DT: f64 = 0.1;

/// One wallpaper frame with D100's real clock at `hour` (what `run_loop` does).
fn frame(s: &mut Sim, hour: f64) {
    s.set_real_clock(hour);
    s.advance(DT);
    s.traffic_step(DT);
    s.transport_step(DT);
}

/// The walkers drawn this frame (people on foot, not running, not furniture).
fn walkers(s: &Sim) -> Vec<(f32, f32)> {
    s.people_view()
        .into_iter()
        .filter(|f| f.pose == Pose::Walk && f.lift == 0)
        .map(|f| (f.x, f.y))
        .collect()
}

/// Per-frame steps of walkers matched to their nearest neighbour in the last
/// frame (only unambiguous matches: one candidate within `cap`, and the next
/// nearest at least 3x further). Returns the steps that moved at all.
fn walker_steps(a: &[(f32, f32)], b: &[(f32, f32)], cap: f32) -> Vec<f32> {
    let d = |p: (f32, f32), q: (f32, f32)| ((p.0 - q.0).powi(2) + (p.1 - q.1).powi(2)).sqrt();
    let mut out = Vec::new();
    for &p in b {
        let mut best = f32::MAX;
        let mut second = f32::MAX;
        for &q in a {
            let x = d(p, q);
            if x < best {
                second = best;
                best = x;
            } else if x < second {
                second = x;
            }
        }
        if best > 1e-4 && best <= cap && second >= 3.0 * best.max(0.02) {
            out.push(best);
        }
    }
    out
}

fn median(v: &mut [f32]) -> f32 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[v.len() / 2]
}

/// A grown town to watch: the desktop fixture if it is there, else a grown
/// seed (Month pace while growing, so the city is the same either way).
fn town(pace: Pace) -> Sim {
    let mut s = crate::motion_tests::fixture().unwrap_or_else(|| {
        let mut s = Sim::new(7, Pace::Month, 120, 120);
        s.postpone_ending();
        s.run_to(12.0 * 86400.0);
        s
    });
    s.set_pace(pace);
    s
}

/// Walking speed in m/s over `secs` of real time at `pace`, starting at the
/// real local `hour` (a busy hour so plenty of people are out).
fn walk_speed(pace: Pace, hour: f64, secs: f64) -> (f64, usize) {
    let mut s = town(pace);
    // Settle into the frame loop first (plans, the first step).
    let mut h = hour;
    for _ in 0..10 {
        frame(&mut s, h);
        h += DT / 3600.0;
    }
    let cap = 0.6 * DT as f32 * 10.0; // up to 6 tiles/s
    let mut prev = walkers(&s);
    let mut steps = Vec::new();
    let n = (secs / DT) as usize;
    for _ in 0..n {
        frame(&mut s, h);
        h += DT / 3600.0;
        let now = walkers(&s);
        steps.extend(walker_steps(&prev, &now, cap));
        prev = now;
    }
    let k = steps.len();
    if k == 0 {
        return (0.0, 0);
    }
    steps.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let pct = |p: f64| steps[(steps.len() as f64 * p) as usize % steps.len()] as f64 / DT * METRES_PER_TILE;
    eprintln!(
        "B241 distribution (m/s): p10 {:.2} p25 {:.2} p50 {:.2} p75 {:.2} p90 {:.2} p99 {:.2} max {:.2}",
        pct(0.10),
        pct(0.25),
        pct(0.50),
        pct(0.75),
        pct(0.90),
        pct(0.99),
        pct(0.999)
    );
    (median(&mut steps) as f64 / DT * METRES_PER_TILE, k)
}

#[test]
fn walkers_cover_real_distance_at_the_day_pace() {
    let (day, nd) = walk_speed(Pace::Day, 8.25, 20.0);
    let (month, nm) = walk_speed(Pace::Month, 8.25, 20.0);
    eprintln!("B241 walkers: day pace {day:.2} m/s ({nd} steps), month pace {month:.2} m/s ({nm} steps)");
    assert!(nd > 200 && nm > 200, "too few walker samples (day {nd}, month {nm})");
    assert!((1.2..=1.5).contains(&day), "day pace walkers at {day:.2} m/s, want 1.2-1.5");
    assert!((1.2..=1.5).contains(&month), "month pace walkers at {month:.2} m/s, want 1.2-1.5");
    assert!((day - month).abs() < 0.05, "day {day:.2} vs month {month:.2} m/s");
}

#[test]
fn cars_cruise_at_street_speed_at_the_day_pace() {
    // The fastest free-running car on a town street (not the highway) over
    // ten seconds, in m/s: a town street is 30-50 km/h (8.3-13.9 m/s).
    for pace in [Pace::Day, Pace::Month] {
        let mut s = town(pace);
        let mut h = 17.5;
        let mut top: f32 = 0.0;
        for _ in 0..100 {
            frame(&mut s, h);
            h += DT / 3600.0;
            for v in s.vehicles() {
                if v.kind == crate::traffic::VehicleKind::Car && v.hw.1 <= v.hw.0 && !v.scene {
                    top = top.max(v.vel);
                }
            }
        }
        let ms = top as f64 * METRES_PER_TILE;
        eprintln!("B241 cars: {} pace, top street speed {ms:.1} m/s ({:.0} km/h)", pace.name(), ms * 3.6);
        assert!((8.3..=13.9).contains(&ms), "{} pace car at {ms:.1} m/s", pace.name());
    }
}

#[test]
fn growth_keeps_the_pace_while_motion_runs_real_time() {
    for (pace, scale) in [(Pace::Day, 30.0), (Pace::Week, 4.0), (Pace::Month, 1.0)] {
        let mut s = Sim::new(3, pace, 61, 61);
        let (g0, m0) = (s.smooth_time(), s.motion_smooth());
        // Ten real minutes at 30 fps, with the motion clock checked to be
        // monotonic and smooth (one frame of real time a frame) the whole way:
        // a growth step must never move it.
        let mut last = m0;
        let mut worst: f64 = 0.0;
        for _ in 0..(600 * 30) {
            s.advance(1.0 / 30.0);
            let m = s.motion_smooth();
            worst = worst.max((m - last - 1.0 / 30.0).abs());
            last = m;
        }
        let growth = s.smooth_time() - g0;
        let motion = s.motion_smooth() - m0;
        eprintln!("B241 clocks: {} pace, 600 real s -> growth {growth:.1} s, motion {motion:.1} s, worst frame error {worst:.2e}", pace.name());
        assert!((growth - 600.0 * scale).abs() < 1e-3 * scale, "{}: growth {growth}", pace.name());
        assert!((motion - 600.0).abs() < 1e-6 * scale.max(1.0) * 600.0, "{}: motion {motion}", pace.name());
        assert!(worst < 1e-6, "{}: the motion clock stepped by {worst} s off a frame", pace.name());
        if pace == Pace::Month {
            // The month pace is the old single clock, bit for bit.
            assert_eq!(s.motion_lag, 0.0);
            assert_eq!(s.motion_time(), s.time);
            assert_eq!(s.motion_smooth(), s.smooth_time());
        }
    }
}

#[test]
fn the_routines_follow_the_real_hour_at_the_day_pace() {
    // D100 at every pace: the hour the people use is the real local hour, frame
    // after frame, while growth runs at 30x.
    let mut s = Sim::new(5, Pace::Day, 61, 61);
    let mut h = 7.0;
    for _ in 0..(120 * 10) {
        frame(&mut s, h);
        h += DT / 3600.0;
        let people_hour = ((s.motion_smooth() + s.clock_offset) / 3600.0).rem_euclid(24.0);
        assert!((people_hour - h).abs() < 1.0 / 3600.0, "people at {people_hour}, real {h}");
    }
    // Two real minutes: the people's hour moved two minutes, growth an hour.
    assert!(s.days() * 24.0 > 0.99, "growth {} h", s.days() * 24.0);
}

#[test]
fn speed_still_fast_forwards_both_clocks() {
    // `speed` and the timelapse hand the sim more seconds per real second:
    // that is `advance`'s argument, so both clocks move faster.
    let mut s = Sim::new(3, Pace::Day, 61, 61);
    let (g0, m0) = (s.smooth_time(), s.motion_smooth());
    for _ in 0..300 {
        s.advance(4.0 * (1.0 / 30.0)); // speed = 4
    }
    assert!((s.smooth_time() - g0 - 40.0 * 30.0).abs() < 1e-6);
    assert!((s.motion_smooth() - m0 - 40.0).abs() < 1e-6);
}

#[test]
fn a_pace_change_keeps_the_motion_clock_where_it_is() {
    let mut s = Sim::new(3, Pace::Day, 61, 61);
    for _ in 0..100 {
        s.advance(1.0 / 30.0);
    }
    for pace in [Pace::Month, Pace::Week, Pace::Day] {
        let m = s.motion_smooth();
        s.set_pace(pace);
        assert!((s.motion_smooth() - m).abs() < 1e-9, "{}: {} -> {}", pace.name(), m, s.motion_smooth());
    }
}

#[test]
fn the_motion_lag_survives_a_save() {
    // Every pace (B241 work item 3): the lag is whatever the pace made it, and
    // a save brings it back to the bit.
    for pace in [Pace::Day, Pace::Week, Pace::Month] {
        let mut a = Sim::new(3, pace, 61, 61);
        let t0 = a.time;
        for _ in 0..(120 * 30) {
            a.advance(1.0 / 30.0);
        }
        // Every growth second that was not motion second: growth = motion x
        // scale. (The leftover `acc` under one planning step is not growth yet
        // — `time` is the stepped growth, `smooth_time` would count it.)
        let growth = a.time - t0;
        let want_lag = growth * (1.0 - 1.0 / pace.scale());
        assert!(
            (a.motion_lag - want_lag).abs() < 1e-6 * growth.max(1.0),
            "{}: lag {} want {} of growth {}",
            pace.name(),
            a.motion_lag,
            want_lag,
            growth
        );
        let dir = std::env::temp_dir().join(format!("b241-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join(format!("{}.sav", pace.name()));
        a.save(&p).unwrap();
        let b = Sim::load(&p).unwrap();
        assert_eq!(b.motion_lag.to_bits(), a.motion_lag.to_bits(), "{}", pace.name());
        assert_eq!(b.motion_time().to_bits(), a.motion_time().to_bits(), "{}", pace.name());
        assert_eq!(b.motion_smooth().to_bits(), a.motion_smooth().to_bits(), "{}", pace.name());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// The growth state a milestone is: era, people, lots and their layout.
fn milestone(s: &Sim) -> String {
    let lots: Vec<String> = s
        .lots
        .iter()
        .map(|l| format!("{:?} {} {} {} {} {}", l.kind, l.x, l.y, l.w, l.h, l.finished() as u8))
        .collect();
    format!(
        "{} era {} residents {} population {} lots {}",
        s.days(),
        s.era().name(),
        s.residents(),
        s.population(),
        lots.join(",")
    )
}

#[test]
fn growth_milestones_do_not_read_the_real_hour() {
    // B241 consequence: at the day pace growth runs 30x, so the real hour it
    // happens to be must not steer it. Two cities grown from the same seed at
    // the same day pace, one with the people's clock pulled to 08:00 and one to
    // 22:00, must reach the same milestones at the same growth days: the same
    // era, residents, population and the same layout, tile for tile. (This is
    // what caught the desire-path wear reading `activity()` — the real hour's
    // rush — and handing back a different town.)
    let grow = |hour: f64| {
        let mut s = Sim::new(7, Pace::Day, 61, 61);
        s.postpone_ending();
        // Three real hours, one `advance` a real second, the people's clock
        // pinned at `hour` (the wallpaper's own cadence).
        for _ in 0..(3 * 3600) {
            s.set_real_clock(hour);
            s.advance(1.0);
            s.traffic_step(1.0);
        }
        s
    };
    let morning = grow(8.0);
    let evening = grow(22.0);
    eprintln!(
        "B241 growth: 08:00 -> {} | 22:00 -> {}",
        milestone(&morning),
        milestone(&evening)
    );
    assert!(
        (morning.days() - evening.days()).abs() < 1e-9,
        "growth days {} vs {}",
        morning.days(),
        evening.days()
    );
    assert_eq!(milestone(&morning), milestone(&evening));
    // And growth really did happen in those three real hours (day pace: 3.75
    // growth days), so the comparison is not two empty settlements matching.
    assert!(morning.days() > 3.0 && morning.residents() > 80, "{}", milestone(&morning));
}

/// B241 consequence (T43/B172): growth makes new households at the pace, but
/// the truck at the door is a mover, drawn off the motion clock — so its
/// "next nine o'clock" has to be nine of the **real** day. Six real hours at
/// the day pace is 7.5 growth days and 7.25 days of motion lag: a scene
/// stamped on the growth clock would stand six days out in the motion future
/// and nobody would ever see the van arrive.
#[test]
fn a_new_household_arrives_by_a_van_on_the_real_day() {
    let mut s = Sim::new(7, Pace::Day, 61, 61);
    s.postpone_ending();
    for _ in 0..(6 * 3600) {
        s.advance(1.0);
    }
    let motion = s.motion_time();
    let vans: Vec<f64> = s
        .people
        .scenes
        .iter()
        .filter(|sc| sc.kind == crate::life::SceneKind::Move)
        .map(|sc| sc.start)
        .collect();
    eprintln!(
        "B241 van: growth {:.2} d, motion {:.2} d, lag {:.2} d, {} moving vans, nearest {:+.2} motion days",
        s.days(),
        motion / 86400.0,
        s.motion_lag / 86400.0,
        vans.len(),
        vans.iter().map(|v| v - motion).fold(f64::MAX, f64::min) / 86400.0,
    );
    assert!(s.days() > 7.0, "growth {} days", s.days());
    assert!(!vans.is_empty(), "nobody moved in over 7.5 growth days");
    for &v in &vans {
        let away = v - motion;
        assert!(
            (-86400.0..=5.0 * 86400.0).contains(&away),
            "a van {away:.2} motion days away (start {v}, motion {motion}): on the growth clock, not the real day"
        );
        let hod = v.rem_euclid(86400.0);
        assert!(
            (9.0 * 3600.0 - 60.0..=13.0 * 3600.0).contains(&hod),
            "a van at {hod} s of its motion day: the rule is the next 9 o'clock"
        );
    }
}

#[test]
fn an_old_save_loads_with_no_lag() {
    // The desktop fixture is a v<25 save: its motion clock is its sim clock.
    if let Some(s) = crate::motion_tests::fixture() {
        assert_eq!(s.motion_lag, 0.0);
        assert_eq!(s.motion_time(), s.time);
    }
}
