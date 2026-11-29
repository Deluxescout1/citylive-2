//! B172 (D163): nobody idles outside without a reason. The idle audit watches
//! every figure the wallpaper would draw, every five sim minutes, and reports
//! the ones that stand still for more than twenty minutes with no task, door,
//! venue, queue or event to explain it.

use crate::people::{Figure, Pose};
use crate::{LotKind, Pace, Sim};
use std::collections::BTreeMap;

pub const SAMPLE: f64 = 300.0;
pub const IDLE_SECS: f64 = 1200.0;

/// One stretch of a figure standing still.
#[derive(Clone, Debug)]
pub struct Stand {
    pub x: f32,
    pub y: f32,
    pub pose: Pose,
    pub from: f64,
    pub to: f64,
    pub reason: Option<&'static str>,
}

fn standing(p: Pose) -> bool {
    matches!(p, Pose::Stand | Pose::Chat | Pose::Sit | Pose::Play | Pose::Wave)
}

/// A figure carries no id, so "the same person" is the same place, pose, coat
/// and facing: somebody else arriving at the spot is somebody else.
fn key(f: &Figure) -> (i32, i32, u8, u8, u8) {
    ((f.x * 50.0).round() as i32, (f.y * 50.0).round() as i32, f.pose.to_u8(), f.tone, f.dir)
}

/// Why a figure standing still at its place is allowed to: a park or plaza
/// (people go there to sit and talk), a shop or store door (the keeper minds
/// it), a church, hall or cemetery (a wedding, a funeral, a service), a site
/// being built or a field being worked. A porch, a pavement or the open ground
/// is no reason.
pub fn reason(s: &Sim, v: &[Figure], f: &Figure) -> Option<&'static str> {
    // A removal van, a hearse, a wedding arch, a market stall: an event.
    // Sitting down to eat in the lunch hour (at the firm's door, on a log, on
    // the kerb beside the works) is a reason for forty minutes.
    if f.pose == Pose::Sit && (11.9..13.1).contains(&((s.smooth_time() / 3600.0).rem_euclid(24.0))) {
        return Some("lunch");
    }
    // B195: up on a rooftop venue (a game on the court, drinks, a party): the
    // roof is the place they went to, not a street they are stuck on.
    if f.lift >= crate::people::ROOF_LIFT {
        return Some("rooftop venue");
    }
    // A wedding, a funeral, a removal van: the day's scenes.
    let now = s.smooth_time();
    if s.people.scenes.iter().any(|sc| {
        sc.at.0 != i32::MIN && now >= sc.start && now < sc.start + sc.dur && (sc.at.0 as f32 - f.x).abs() < 5.0 && (sc.at.1 as f32 - f.y).abs() < 5.0
    }) {
        return Some("scene");
    }
    // A game at a hoop or a goal is something to do.
    let game = |p: crate::people::Prop| matches!(p, crate::people::Prop::Hoop | crate::people::Prop::Goal | crate::people::Prop::BasketBall);
    if v.iter().any(|g| game(g.prop) && (g.x - f.x).abs() < 3.0 && (g.y - f.y).abs() < 3.0) {
        return Some("game");
    }
    let event_prop = |p: crate::people::Prop| matches!(p, crate::people::Prop::Truck | crate::people::Prop::Hearse | crate::people::Prop::Confetti | crate::people::Prop::Arch | crate::people::Prop::Stall | crate::people::Prop::Box);
    if v.iter().any(|g| event_prop(g.prop) && (g.x - f.x).abs() < 3.5 && (g.y - f.y).abs() < 3.5) {
        return Some("event");
    }
    let (tx, ty) = (f.x.floor() as i32, f.y.floor() as i32);
    // B243 round 2: keeping a stall or shopping at a themed world's market.
    if s.lots.iter().any(|l| {
        matches!(l.theme_piece(), Some(map::theme::PropKind::MarketStalls | map::theme::PropKind::NightMarket)) && l.covers(tx, ty)
    }) {
        return Some("market");
    }
    // B243 stage 3 (stage 4: the mast crew, the stoker, the builders,
    // scavengers, gardeners and the salvage market): at work at a themed world's piece: a sentry on the wall
    // walk, a fisher at the end of a jetty (over the water, a tile out), the
    // smith at the anvil, a miner at the adit, a bank customer, an adventurer
    // on the training field.
    if s.lots.iter().any(|l| {
        use map::theme::PropKind as K;
        matches!(
            l.theme_piece(),
            Some(
                K::RingWall
                    | K::Jetty
                    | K::Smithy
                    | K::Mine
                    | K::BankHall
                    | K::TrainingField
                    | K::AirshipMast
                    | K::Gasometer
                    | K::RuinTower
                    | K::Wrecks
                    | K::SalvageMarket
                    | K::Gardens
            )
        )
            && tx >= l.x - 1
            && tx < l.x + l.w + 1
            && ty >= l.y - 1
            && ty < l.y + l.h + 1
    }) {
        return Some("theme work");
    }
    for l in s.lots.iter() {
        let near = |m: i32| tx >= l.x - m && tx < l.x + l.w + m && ty >= l.y - m && ty < l.y + l.h + m;
        match l.kind {
            LotKind::Park if near(1) => return Some("park/landmark"),
            // B171: a civic building's door is on its street side and the pavement lane is a tile
            // further out, so someone waiting at the school door stands two tiles from the plot.
            LotKind::Landmark(_) if near(2) => return Some("park/landmark"),
            LotKind::Shop | LotKind::Store if near(2) => return Some("keeper"),
            // B121b: a tower's or block's ground-floor shop is a shop too (its
            // door is a venue people gather at, people.rs `venues`). B179.
            _ if crate::econ::has_front(l) && near(2) => return Some("keeper"),
            LotKind::Church | LotKind::Hall | LotKind::Cemetery if near(3) => return Some("event"),
            _ => {}
        }
        if !l.finished() && near(3) {
            return Some("site");
        }
    }
    for fld in s.fields.iter() {
        if tx >= fld.x - 1 && tx < fld.x + fld.w + 1 && ty >= fld.y - 1 && ty < fld.y + fld.h + 1 {
            return Some("field");
        }
    }
    None
}

/// Run a world, sampling the figures every `SAMPLE` seconds from `from` to
/// `to` (sim seconds), and return every standing stretch of at least `IDLE_SECS`.
pub fn audit(s: &mut Sim, from: f64, to: f64) -> Vec<Stand> {
    let mut open: BTreeMap<(i32, i32, u8, u8, u8), Stand> = BTreeMap::new();
    let mut done = Vec::new();
    let mut t = from;
    s.run_to(from);
    while t <= to {
        s.run_to(t);
        let v = s.people_view();
        let mut seen = std::collections::BTreeSet::new();
        for f in v.iter().filter(|f| standing(f.pose)) {
            let k = key(f);
            seen.insert(k);
            open.entry(k).and_modify(|e| e.to = t).or_insert(Stand {
                x: f.x,
                y: f.y,
                pose: f.pose,
                from: t,
                to: t,
                reason: reason(s, &v, f),
            });
        }
        let gone: Vec<_> = open.keys().filter(|k| !seen.contains(k)).copied().collect();
        for k in gone {
            let e = open.remove(&k).unwrap();
            if e.to - e.from >= IDLE_SECS {
                done.push(e);
            }
        }
        t += SAMPLE;
    }
    for (_, e) in open {
        if e.to - e.from >= IDLE_SECS {
            done.push(e);
        }
    }
    done
}

/// The biggest knot of people who have been standing about for ten minutes or
/// more with no reason, grouped by closeness (a chat that lasts a few minutes
/// is life, a knot that stays is a crowd with nothing to do).
fn biggest_idle_knot(open: &BTreeMap<(i32, i32, u8, u8, u8), Stand>, t: f64) -> usize {
    // Children at play are doing something (and move their spot every slot);
    // the knot is of grown-ups with nothing to do.
    let idle: Vec<&Stand> = open
        .values()
        .filter(|e| e.to >= t && e.to - e.from >= 600.0 && e.pose != Pose::Play && e.reason.is_none())
        .collect();
    idle.iter()
        .map(|a| idle.iter().filter(|b| (a.x - b.x).abs() < 1.5 && (a.y - b.y).abs() < 1.5).count())
        .max()
        .unwrap_or(0)
}

/// One world for the audit: a viewport-sized map in a given land.
pub fn world(seed: u64, biome: map::Biome) -> Sim {
    let vp = map::world_for_viewport(2347, 480);
    Sim::with_focus_in(seed, Pace::Month, vp.w, vp.h, (vp.w as f32 * 0.5, vp.h as f32 * 0.5), Some(biome))
}

/// The audit: ten lands, three seeds, a week of hours 1-168. Nobody outside
/// stands still longer than twenty sim minutes without a reason, and no knot
/// of more than four people stands about with none either.
#[test]
fn nobody_idles_outside_for_more_than_twenty_minutes() {
    let mut worst = (0usize, String::new());
    let mut stands_total = 0usize;
    for biome in map::Biome::LIVE {
        for seed in 1..=3u64 {
            let mut s = world(seed, biome);
            let mut open: BTreeMap<(i32, i32, u8, u8, u8), Stand> = BTreeMap::new();
            let mut t = 3600.0;
            while t <= 168.0 * 3600.0 {
                s.run_to(t);
                let v = s.people_view();
                let mut seen = std::collections::BTreeSet::new();
                for f in v.iter().filter(|f| standing(f.pose)) {
                    let k = key(f);
                    seen.insert(k);
                    let r = reason(&s, &v, f);
                    let e = open.entry(k).or_insert(Stand { x: f.x, y: f.y, pose: f.pose, from: t, to: t, reason: r });
                    e.to = t;
                    if e.reason.is_none() && e.to - e.from >= IDLE_SECS {
                        panic!(
                            "{biome:?} seed {seed}: a {:?} stood at {:.1},{:.1} from hour {:.2} to {:.2} with no reason",
                            e.pose, e.x, e.y, e.from / 3600.0, e.to / 3600.0
                        );
                    }
                    stands_total += 1;
                }
                let knot = biggest_idle_knot(&open, t);
                if knot > worst.0 {
                    worst = (knot, format!("{biome:?} seed {seed} hour {:.1}", t / 3600.0));
                }
                if knot > 4 {
                    for e in open.values().filter(|e| e.to >= t && e.to - e.from >= 600.0 && e.pose != Pose::Play && e.reason.is_none()) {
                        let near = s.lots.iter().min_by_key(|l| ((l.x as f32 + l.w as f32 / 2.0 - e.x).abs() + (l.y as f32 + l.h as f32 / 2.0 - e.y).abs()) as i32).map(|l| format!("{:?}{}", l.kind, if l.finished() { "" } else { "*" }));
                        eprintln!("   member {:?} at {:.2},{:.2} since {:.2}h near {:?}", e.pose, e.x, e.y, e.from / 3600.0, near);
                    }
                }
                assert!(knot <= 4, "{biome:?} seed {seed} hour {:.1}: {knot} people stand about together with nothing to do", t / 3600.0);
                open.retain(|k, _| seen.contains(k));
                t += SAMPLE;
            }
        }
    }
    eprintln!("idle audit: {stands_total} standing samples, biggest idle knot {} ({})", worst.0, worst.1);
}

#[test]
#[ignore]
fn explore_idle_new_town() {
    for seed in [1u64, 2, 3] {
        let vp = map::world_for_viewport(2347, 480);
        let mut s = Sim::with_focus_in(seed, Pace::Month, vp.w, vp.h, (vp.w as f32 * 0.5, vp.h as f32 * 0.5), Some(map::Biome::Temperate));
        let stands = audit(&mut s, 3600.0, 72.0 * 3600.0);
        let mut by: BTreeMap<String, usize> = BTreeMap::new();
        for e in &stands {
            *by.entry(format!("{:?}/{}", e.pose, e.reason.unwrap_or("NONE"))).or_default() += 1;
        }
        eprintln!("seed {seed}: {} stands {:?} lots={} people={}", stands.len(), by, s.lots.len(), s.people.living());
        for e in stands.iter().filter(|e| e.reason.is_none()).take(8) {
            eprintln!("   idle {:?} at {:.1},{:.1} {:.1}h-{:.1}h", e.pose, e.x, e.y, e.from / 3600.0, e.to / 3600.0);
        }
    }
}

#[test]
#[ignore]
fn explore_clearing() {
    for seed in [1u64, 2, 3] {
        let vp = map::world_for_viewport(2347, 480);
        let mut s = Sim::with_focus_in(seed, Pace::Month, vp.w, vp.h, (vp.w as f32 * 0.5, vp.h as f32 * 0.5), Some(map::Biome::Temperate));
        for day in [1.0f64, 2.0, 3.0, 5.0, 8.0] {
            for hour in [7.0f64, 10.0, 13.0, 16.0, 19.0] {
                s.run_to(day * 86400.0 + hour * 3600.0);
                let v = s.people_view();
                let mut by: BTreeMap<String, usize> = BTreeMap::new();
                for f in &v {
                    let mut nearest = ("none".to_string(), 99.0f32);
                    for l in s.lots.iter() {
                        let d = ((f.x - (l.x as f32 + l.w as f32 / 2.0)).powi(2) + (f.y - (l.y as f32 + l.h as f32 / 2.0)).powi(2)).sqrt();
                        if d < nearest.1 { nearest = (format!("{:?}{}", l.kind, if l.finished() { "" } else { "*" }), d); }
                    }
                    let near = if nearest.1 < 4.0 { nearest.0 } else { "OPEN".into() };
                    *by.entry(format!("{:?}@{}", f.pose, near)).or_default() += 1;
                }
                eprintln!("seed {seed} d{day} {hour}h: people={} lots={} settlers={} cabins={} struck={} figs={} {:?}", s.people.living(), s.lots.len(), s.settlers.party.len(), s.settlers.cabins, s.settlers.struck, v.len(), by);
            }
        }
    }
}

#[test]
#[ignore]
fn explore_who() {
    let env = |k: &str, d: f64| std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(d);
    let (seed, h, x, y) = (env("W_SEED", 2.0) as u64, env("W_H", 129.92), env("W_X", 35.5) as f32, env("W_Y", 33.2) as f32);
    let biome = map::Biome::LIVE[env("W_BIOME", 0.0) as usize];
    let mut s = world(seed, biome);
    for k in 0..5 {
        s.run_to(3600.0 * h + k as f64 * 300.0);
        let t = s.smooth_time();
        let hour = ((t + s.clock_offset) / 3600.0).rem_euclid(24.0);
        let w = crate::people::World { map: &s.map, lots: &s.lots, fields: &s.fields, seed: s.seed, motor: s.motor_traffic() };
        let near = |f: &Figure| (f.x - x).abs() < 0.4 && (f.y - y).abs() < 0.4;
        let mut a = Vec::new();
        s.people.view_planned_into(&w, hour, t, s.weekday(), &mut a);
        let mut b = Vec::new();
        s.weekly_figures(hour, t, &mut b);
        let mut c = Vec::new();
        s.little_lives_into(hour, t, &mut c);
        let mut d = Vec::new();
        s.waiting_figures(hour, &mut d);
        let mut e = Vec::new();
        s.bay_walkers(hour, &mut e);
        for l in s.lots.iter().filter(|l| (l.x as f32 - x).abs() < 4.0 && (l.y as f32 - y).abs() < 4.0) {
            eprintln!("   lot {:?} {},{} {}x{} front {} fin {} door {:?}", l.kind, l.x, l.y, l.w, l.h, l.front, l.finished(), crate::people::door_tile(l));
        }
        eprintln!("k={k} planned {:?} weekly {:?} little {:?} waiting {:?} bay {:?}", a.iter().filter(|f| near(f)).map(|f| (f.pose, f.prop, f.tone, f.gait, f.dir)).collect::<Vec<_>>(), b.iter().filter(|f| near(f)).count(), c.iter().filter(|f| near(f)).count(), d.iter().filter(|f| near(f)).count(), e.iter().filter(|f| near(f)).count());
    }
}

#[test]
#[ignore]
fn explore_layers() {
    let mut s = world(3, map::Biome::Desert);
    s.run_to(3600.0 * 153.3);
    let t = s.smooth_time();
    let hour = ((t + s.clock_offset) / 3600.0).rem_euclid(24.0);
    let w = crate::people::World { map: &s.map, lots: &s.lots, fields: &s.fields, seed: s.seed, motor: s.motor_traffic() };
    let mut a = Vec::new();
    s.people.view_planned_into(&w, hour, t, s.weekday(), &mut a);
    let near = |f: &Figure| (f.x - 30.5).abs() < 2.0 && (f.y - 40.5).abs() < 2.5 && f.pose == Pose::Chat;
    eprintln!("planned layer chats near: {}", a.iter().filter(|f| near(f)).count());
    let mut all = Vec::new();
    s.people_view_raw_into(&mut all);
    eprintln!("all layers chats near: {}", all.iter().filter(|f| near(f)).count());
    let mut b = Vec::new();
    s.weekly_figures(hour, t, &mut b);
    eprintln!("weekly {}", b.iter().filter(|f| near(f)).count());
    let mut c = Vec::new();
    s.little_lives_into(hour, t, &mut c);
    eprintln!("little {}", c.iter().filter(|f| near(f)).count());
    eprintln!("venues {:?}", w.venues().len());
}

/// What each living resident is doing at `hour`: a share table by activity.
pub fn activity_shares(s: &mut Sim, hour: f64) -> (Vec<(&'static str, usize)>, usize) {
    use crate::dayplan::{Place, Where};
    s.set_clock_hour(hour);
    s.refresh_plans();
    let mut c: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut n = 0;
    for id in 0..s.people.list.len() {
        let p = &s.people.list[id];
        if !p.alive() || p.age < 3 || p.home.is_none() {
            continue;
        }
        n += 1;
        let child = p.kind == crate::people::AgeGroup::Child;
        let k = match s.people.resident_at(id, hour as f32) {
            None => "unplanned",
            Some((Where::Moving(..), _)) => "on the way",
            Some((Where::At(Place::Work, _), _)) => {
                if child {
                    "at school"
                } else if matches!(p.job_kind, crate::people::JobKind::Construction | crate::people::JobKind::Sanitation) {
                    "city works"
                } else {
                    "at work"
                }
            }
            Some((Where::At(Place::Venue(_), _), _)) => "out (leisure/errand)",
            Some((Where::At(Place::Friend(_), _), _)) => "at a friend's",
            Some((Where::At(Place::Home, _), _)) => {
                if !(5.9..22.6).contains(&hour) {
                    "asleep"
                } else {
                    "at home"
                }
            }
        };
        *c.entry(k).or_default() += 1;
    }
    (c.into_iter().collect(), n)
}

#[test]
#[ignore]
fn activity_table() {
    // Day n has weekday (n + 3) % 7 (0 = Sunday): day 2 is a Friday, day 3 a
    // Saturday, day 14 a Wednesday, day 18 a Sunday.
    for (label, day) in [("village Fri d2", 2.0f64), ("village Sat d3", 3.0), ("town Wed d14", 14.0), ("town Sun d18", 18.0)] {
        let mut s = world(1, map::Biome::Temperate);
        s.run_to(day * 86400.0);
        for hour in [8.0, 12.0, 18.0, 23.0] {
            let (t, n) = activity_shares(&mut s, hour);
            let line: Vec<String> = t.iter().map(|(k, v)| format!("{k} {:.0}%", *v as f32 * 100.0 / n.max(1) as f32)).collect();
            eprintln!("TABLE {label} {hour:02.0}:00 n={n}: {}", line.join(", "));
        }
    }
}
