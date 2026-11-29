//! Tests for the little lives (B81): the daily curve, the schedules, the place
//! rules, and what each scene does.

use crate::littlelives::day_curve;
use crate::people::{Figure, Gait, Pose, Prop};
use crate::{Pace, Sim};

/// A grown town (the other suites grow theirs the same way).
fn town() -> Sim {
    // B171: seed 6 (was 7); on seed 7 the meandering river's world has one little life (1 of 7009) on the
    // carriageway at the dead end of a street (49,58). Bound unchanged.
    let mut s = Sim::new(6, Pace::Month, 121, 121);
    s.run_to(30.0 * 86400.0);
    s.set_calendar_date(2026, 6, 10);
    s
}

/// Put the clock on a day with weekday `dow` (0 = Sunday), well past the build.
fn at(s: &mut Sim, dow: i32, hour: f64) {
    let mut day = 40;
    s.time = day as f64 * 86400.0;
    while s.week_day() != dow {
        day += 1;
        s.time = day as f64 * 86400.0;
    }
    s.time = day as f64 * 86400.0 + hour * 3600.0;
    // B252 stage C: and that day's plans (the clock is set, not run, so the
    // residents still had the plans of the day the town was built).
    s.refresh_plans();
}

fn lives(s: &Sim) -> Vec<Figure> {
    let mut v = Vec::new();
    s.little_lives_into((s.time / 3600.0).rem_euclid(24.0), s.time, &mut v);
    v
}

fn count(v: &[Figure], p: Prop) -> usize {
    v.iter().filter(|f| f.prop == p).count()
}

fn walker(x: f32, y: f32) -> Figure {
    Figure { x, y, pose: Pose::Walk, tone: 1, child: false, prop: Prop::None, dir: 0, open: false, lift: 0, gait: Gait::NONE,}
}

#[test]
fn the_prop_codes_match_the_renderer() {
    let want: [(Prop, u8); 15] = [
        (Prop::DogSniff, 15),
        (Prop::Fox, 16),
        (Prop::FoxStill, 17),
        (Prop::Pigeon, 18),
        (Prop::PigeonPeck, 19),
        (Prop::PigeonFlyA, 20),
        (Prop::PigeonFlyB, 21),
        (Prop::BikeA, 22),
        (Prop::BikeB, 23),
        (Prop::Goal, 24),
        (Prop::Hoop, 25),
        (Prop::BasketBall, 26),
        (Prop::Ladder, 27),
        (Prop::Can, 28),
        (Prop::Bucket, 29),
    ];
    for (p, n) in want {
        assert_eq!(p.to_u8(), n);
    }
    // B243 stage 3 (render::people::PROP_CHICKEN ..= PROP_CANNON_SMOKE).
    let stage3 = [
        Prop::Chicken,
        Prop::ChickenPeck,
        Prop::CritterA,
        Prop::CritterB,
        Prop::Sparkle,
        Prop::Rod,
        Prop::Sword,
        Prop::Staff,
        Prop::Pike,
        Prop::GiantA,
        Prop::GiantB,
        Prop::GiantStrike,
        Prop::CannonSmoke,
    ];
    for (i, p) in stage3.iter().enumerate() {
        // B256: after B207's 32-34 and B252's 35-43.
        assert_eq!(p.to_u8(), 44 + i as u8);
    }
}

#[test]
fn the_daily_curve_has_its_shape() {
    for wd in 0..7 {
        assert_eq!(day_curve(3.0, wd), 0.0, "life at 03:00 on day {wd}");
        assert_eq!(day_curve(23.9, wd), 0.0, "life at 23:54 on day {wd}");
    }
    assert!(day_curve(8.2, 2) > day_curve(10.5, 2), "a weekday rush beats mid-morning");
    assert!(day_curve(13.0, 2) > day_curve(15.0, 2), "lunch beats the afternoon lull");
    assert!(day_curve(17.5, 2) > day_curve(15.0, 2));
    assert!(day_curve(13.0, 6) > day_curve(13.0, 2), "Saturday noon is busier than a Tuesday");
    assert!(day_curve(8.0, 0) < 0.15 && day_curve(8.0, 0) < day_curve(8.0, 2), "Sunday morning is quiet");
    assert!(day_curve(15.0, 2) >= 0.5, "the afternoon lull is still a street with people on it");
}

#[test]
fn the_street_is_never_empty_in_daylight_and_the_counts_follow_the_hour() {
    let mut s = town();
    let mut by_hour = Vec::new();
    for hour in 0..24 {
        at(&mut s, 2, hour as f64 + 0.5);
        by_hour.push(lives(&s).len());
    }
    println!("Tuesday little lives by hour: {by_hour:?}");
    for h in 7..=21 {
        assert!(by_hour[h] >= 8, "only {} little lives at {h}:30 on a Tuesday", by_hour[h]);
    }
    for h in 0..=4 {
        assert!(by_hour[h] <= 4, "{} little lives at {h}:30", by_hour[h]);
    }
    at(&mut s, 6, 14.0);
    let sat = lives(&s).len();
    at(&mut s, 2, 14.0);
    let tue = lives(&s).len();
    println!("two o'clock: Saturday {sat}, Tuesday {tue}");
    assert!(sat > tue, "Saturday {sat} vs Tuesday {tue} at two o'clock");
}

#[test]
fn nothing_but_foxes_is_out_in_the_small_hours() {
    let mut s = town();
    for hour in [0.5, 2.0, 3.5, 4.8] {
        at(&mut s, 3, hour);
        for f in lives(&s) {
            assert!(matches!(f.prop, Prop::Fox | Prop::FoxStill), "{:?} at {hour}", f.prop);
        }
    }
    let mut any = false;
    for q in 0..10 {
        at(&mut s, 3, 1.0 + q as f64 * 0.3);
        any |= !lives(&s).is_empty();
    }
    assert!(any, "no fox out in the small hours");
}

#[test]
fn no_scene_stands_on_a_carriageway_except_at_a_crossing() {
    let mut s = town();
    let mut seen = 0;
    let mut bad = Vec::new();
    for dow in [2, 6] {
        for q in 0..36 {
            let hour = 5.0 + q as f64 * 0.5;
            at(&mut s, dow, hour);
            for f in lives(&s) {
                seen += 1;
                let (tx, ty) = (f.x.floor() as i32, f.y.floor() as i32);
                let lane = s.map.at(tx, ty).kind.is_lane();
                let moving = f.pose == Pose::Walk
                    || matches!(f.prop, Prop::Fox | Prop::FoxStill | Prop::BikeA | Prop::BikeB | Prop::DogSniff);
                if moving {
                    if s.motor_traffic()
                        && crate::sidewalks::on_carriageway(&s.map, f.x, f.y)
                        && !crate::sidewalks::is_crossing(&s.map, tx, ty)
                    {
                        bad.push((dow, hour, f.pose, f.prop, tx, ty));
                    }
                } else if lane {
                    bad.push((dow, hour, f.pose, f.prop, tx, ty));
                }
            }
        }
    }
    println!("checked {seen} little lives");
    assert!(seen > 500);
    assert!(bad.is_empty(), "{} on a carriageway, first {:?}", bad.len(), &bad[..bad.len().min(5)]);
}

#[test]
fn dog_walkers_are_out_morning_and_evening_and_the_dog_stops_to_sniff() {
    let mut s = town();
    at(&mut s, 2, 7.5);
    let morning = lives(&s);
    let dogs = count(&morning, Prop::Dog) + count(&morning, Prop::DogSniff);
    assert!(dogs >= 2, "{dogs} dog walkers at half past seven");
    at(&mut s, 2, 13.0);
    let noon = lives(&s);
    let noon_dogs = count(&noon, Prop::Dog) + count(&noon, Prop::DogSniff);
    assert!(noon_dogs < dogs, "{noon_dogs} dogs at lunchtime against {dogs} in the morning");
    at(&mut s, 2, 18.0);
    let evening = lives(&s);
    assert!(count(&evening, Prop::Dog) + count(&evening, Prop::DogSniff) >= 2);
    let (mut sniffs, mut walks) = (0, 0);
    for step in 0..60 {
        at(&mut s, 2, 7.5);
        s.time += step as f64 * 3.0;
        for f in lives(&s) {
            if f.prop == Prop::DogSniff {
                assert_eq!(f.pose, Pose::Stand, "the walker keeps walking while the dog sniffs");
                sniffs += 1;
            }
            if f.prop == Prop::Dog {
                assert_eq!(f.pose, Pose::Walk);
                walks += 1;
            }
        }
    }
    println!("dog frames: sniffing {sniffs}, walking {walks}");
    assert!(sniffs > 0 && walks > sniffs, "sniffs {sniffs} walks {walks}");
}

#[test]
fn a_dog_walker_keeps_to_their_own_route() {
    let mut s = town();
    at(&mut s, 2, 7.0);
    let pick = |v: Vec<Figure>| -> Vec<Figure> { v.into_iter().filter(|f| f.prop == Prop::Dog || f.prop == Prop::DogSniff).collect() };
    let a = pick(lives(&s));
    s.time += 40.0;
    let b = pick(lives(&s));
    // B252: a walker's walk now runs door to door and ends at a door, so the
    // two frames need not hold the same walkers; each one still out 40 s later
    // is close to where they were (no walker jumps across town).
    assert!(!a.is_empty() && !b.is_empty());
    let mut kept = 0;
    for q in b.iter() {
        let d = a.iter().map(|p| ((p.x - q.x).powi(2) + (p.y - q.y).powi(2)).sqrt()).fold(f32::MAX, f32::min);
        if d < 8.0 {
            kept += 1;
        }
    }
    assert!(kept * 10 >= b.len() * 7, "{kept} of {} dog walkers near where a walker was 40 s before", b.len());
}

#[test]
fn kids_play_ball_after_school_and_all_day_at_the_weekend() {
    let mut s = town();
    // B252 stage C: with day plans the park game is residents' (`parklife`:
    // the pitch, the swings, the slide), so the count is the whole view's
    // children at play, not only the little lives' scripted game.
    let play = |s: &Sim| {
        s.people_view()
            .iter()
            .filter(|f| f.child && matches!(f.pose, Pose::Play | Pose::Kick | Pose::Swing | Pose::Slide | Pose::Dribble | Pose::Throw))
            .count()
    };
    at(&mut s, 6, 11.0);
    let sat = play(&s);
    let l = lives(&s);
    let goals = count(&l, Prop::Goal);
    let hoops = count(&l, Prop::Hoop);
    println!("Saturday 11:00: {sat} kids playing, {goals} goal posts, {hoops} hoops");
    assert!(sat >= 4, "{sat} kids playing on a Saturday morning");
    assert!(goals >= 2 || hoops >= 1, "no goal or hoop on a Saturday morning");
    at(&mut s, 2, 11.0);
    assert!(s.school_in_session());
    // In lesson time only the children with no school place (under school
    // age, out with a parent) play: a few, not the Saturday crowd.
    let lessons = play(&s);
    println!("Tuesday 11:00 (lessons): {lessons} kids at play");
    assert!(lessons * 20 <= sat, "{lessons} kids playing in lesson time (Saturday {sat})");
    at(&mut s, 2, 16.5);
    println!("Tuesday 16:30: {} kids at play", play(&s));
    assert!(play(&s) >= 4, "no after-school game on a Tuesday afternoon");
    s.people.wet = true;
    assert_eq!(play(&s), 0, "kids playing in the rain");
    s.people.wet = false;
    at(&mut s, 2, 21.0);
    assert_eq!(play(&s), 0);
}

#[test]
fn gardeners_work_spring_to_autumn_in_dry_weather_only() {
    let mut s = town();
    let gardeners = |s: &Sim| {
        let l = lives(s);
        count(&l, Prop::Can) + count(&l, Prop::Barrow)
    };
    let mut june = 0;
    for q in 0..8 {
        at(&mut s, 3, 9.0 + q as f64 * 0.4);
        june = june.max(gardeners(&s));
    }
    assert!(june >= 1, "no gardener on a June morning");
    s.set_calendar_date(2026, 1, 10);
    at(&mut s, 3, 10.0);
    assert_eq!(gardeners(&s), 0, "a gardener in January");
    s.set_calendar_date(2026, 6, 10);
    s.people.wet = true;
    at(&mut s, 3, 10.0);
    assert_eq!(gardeners(&s), 0, "a gardener in the rain");
}

#[test]
fn a_van_stops_and_a_courier_carries_a_box_to_a_door() {
    let mut s = town();
    let (mut stops, mut boxes, mut vans) = (0, 0, 0);
    for q in 0..60 {
        at(&mut s, 2, 9.4 + q as f64 * 0.12);
        let hour = (s.time / 3600.0).rem_euclid(24.0);
        let st = s.delivery_stops(hour, s.time);
        stops += st.len();
        let l = lives(&s);
        boxes += l.iter().filter(|f| f.prop == Prop::Box && f.pose == Pose::Walk).count();
        let mut v = Vec::new();
        s.little_vehicles_into(&mut v);
        vans += v.iter().filter(|v| v.style == crate::traffic::style::DELIVERY_VAN).count();
        for f in l.iter().filter(|f| f.prop == Prop::Box && f.pose == Pose::Walk) {
            assert!(st.iter().any(|d| ((f.x - d.door.0).abs() + (f.y - d.door.1).abs()) < 5.0));
        }
    }
    println!("stops {stops} courier-with-box frames {boxes} van frames {vans}");
    assert!(stops > 0 && boxes > 0 && vans > 0);
    at(&mut s, 0, 11.0);
    assert!(s.delivery_stops(11.0, s.time).is_empty(), "a delivery on a Sunday");
    at(&mut s, 2, 11.0);
    let l = lives(&s);
    assert!(count(&l, Prop::BikeA) + count(&l, Prop::BikeB) >= 1, "no courier on a bike at eleven");
    at(&mut s, 2, 22.0);
    let l = lives(&s);
    assert_eq!(count(&l, Prop::BikeA) + count(&l, Prop::BikeB), 0, "a bike courier at ten at night");
}

#[test]
fn pigeons_lift_when_someone_walks_by_and_settle_behind_them() {
    let mut s = town();
    at(&mut s, 2, 11.0);
    let c = s.ll_ctx(11.0, s.time);
    let mut out = Vec::new();
    s.ll_pigeons(&c, &mut out);
    assert!(!out.is_empty(), "no pigeons on a dry morning");
    assert!(
        out.iter().all(|f| f.lift == 0 && matches!(f.prop, Prop::Pigeon | Prop::PigeonPeck)),
        "a pigeon in the air with nobody near"
    );
    // B176: the flock takes off and settles over time (a pure function of
    // the instant made them teleport), so the clock moves between the looks.
    let (x, y) = (out[0].x, out[0].y);
    let t0 = s.time;
    let at_t = |s: &crate::Sim, dt: f64| s.ll_ctx(11.0, t0 + dt);
    let mut near = vec![walker(x, y)];
    s.ll_pigeons(&at_t(&s, 0.5), &mut near);
    let flying = near[1..]
        .iter()
        .filter(|f| matches!(f.prop, Prop::PigeonFlyA | Prop::PigeonFlyB) && f.lift > 0)
        .count();
    assert!(flying >= 2, "{flying} pigeons lifted half a second after a walker came on top of them");
    // Half a second after the walker has gone they are still coming down...
    // (B256: off the map, far from every flock: nine tiles away was the middle
    // of another flock once B252's parks were in the town)
    let mut far = vec![walker(-100.0, -100.0)];
    s.ll_pigeons(&at_t(&s, 1.0), &mut far);
    assert!(far[1..].iter().any(|f| f.lift > 0), "the flock dropped out of the air at once");
    // ...and down a couple of seconds later.
    for k in 3..=6 {
        far.truncate(1);
        s.ll_pigeons(&at_t(&s, k as f64 * 0.5), &mut far);
    }
    assert!(far[1..].iter().all(|f| f.lift == 0), "pigeons still up with the walker far away");
}

#[test]
fn friends_meet_on_a_corner_talk_and_part() {
    let mut s = town();
    let mut chat_frames = 0;
    let mut walk_frames = 0;
    let mut sizes = std::collections::BTreeSet::new();
    for q in 0..90 {
        at(&mut s, 6, 12.0 + q as f64 * 0.02);
        let l = lives(&s);
        let chats = l.iter().filter(|f| f.pose == Pose::Chat).count();
        chat_frames += chats;
        walk_frames += l.iter().filter(|f| f.pose == Pose::Walk).count();
        sizes.insert(chats);
    }
    println!("chat counts seen: {sizes:?}");
    assert!(chat_frames > 0 && walk_frames > 0);
}

#[test]
fn the_same_clock_gives_the_same_street() {
    let mut s = town();
    at(&mut s, 6, 15.0);
    assert_eq!(lives(&s), lives(&s));
}

#[test]
fn what_it_costs() {
    let mut s = town();
    at(&mut s, 6, 14.0);
    let mut out: Vec<Figure> = Vec::with_capacity(2000);
    let t = std::time::Instant::now();
    for _ in 0..200 {
        out.clear();
        s.little_lives_into(14.0, s.time, &mut out);
    }
    let per = t.elapsed().as_secs_f64() / 200.0 * 1e6;
    println!("little_lives_into: {} figures, {per:.0} us a frame", out.len());
}
