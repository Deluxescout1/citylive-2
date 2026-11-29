//! B281 stage 0: do the people on the street walk without blinking or jumping?
//!
//! `walk_probe` (ignored; `SAVE=<save> HOURS=8,12.5,18 cargo test --release -p
//! sim walk_probe -- --ignored --nocapture`) loads a city as the wallpaper
//! does, warms it for `WARM` minutes (25), and follows everybody by their
//! number (`Gait::who`) for ten minutes at two samples a second and for a
//! minute at thirty, in the raw view (before the courtesy at the kerb, which
//! `glide.rs` eases) and as the wallpaper draws it, eased. Only what is in the frame counts.

use crate::dayplan::{Place, Where};
use crate::people::{Figure, Pose, World};
use crate::Sim;
use std::collections::BTreeMap;

fn in_frame(s: &Sim, x: f32, y: f32) -> bool {
    let t = (x.floor() as i32, y.floor() as i32);
    s.map.in_bounds(t.0, t.1) && s.in_view(t.0, t.1, 0) && !s.behind_horizon(t.0, t.1)
}

fn dist(a: (f32, f32), b: (f32, f32)) -> f32 {
    ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt()
}

/// What each named figure is doing by its plan (the label of its events).
fn label(s: &Sim, f: &Figure, ids: &BTreeMap<u32, usize>, hour: f32) -> &'static str {
    let Some(&id) = ids.get(&(f.gait.who - 1)) else { return "gone" };
    match s.people.resident_at(id, hour) {
        Some((Where::Moving(ti, _), pl)) => {
            let t = &pl.trips[ti as usize];
            if t.mode == crate::dayplan::Mode::Car {
                "driver"
            } else if t.turn > 0 {
                "loop walk"
            } else {
                "trip"
            }
        }
        Some((Where::At(Place::Venue(_), _), _)) => "venue",
        Some((Where::At(Place::Work, _), _)) => "at work",
        Some((Where::At(_, _), _)) => "at home",
        None => "no plan",
    }
}

#[derive(Default)]
struct Tally {
    n: BTreeMap<(&'static str, &'static str), usize>,
    ex: BTreeMap<(&'static str, &'static str), Vec<String>>,
}

impl Tally {
    fn add(&mut self, k: (&'static str, &'static str), e: impl Fn() -> String) {
        *self.n.entry(k).or_default() += 1;
        let v = self.ex.entry(k).or_default();
        if v.len() < 12 {
            v.push(e());
        }
    }
}

type Snap = BTreeMap<u32, (Figure, &'static str)>;

fn snap(s: &Sim, v: &[Figure], ids: &BTreeMap<u32, usize>, hour: f32) -> Snap {
    v.iter().filter(|f| f.gait.who > 0 && f.pose != Pose::Object).map(|f| (f.gait.who, (*f, label(s, f, ids, hour)))).collect()
}

/// The lot whose door is nearest (for the examples).
fn kind_at(s: &Sim, f: &Figure) -> String {
    let near = s.lots.iter().filter(|l| l.finished()).map(|l| {
        let d = crate::people::door_tile(l);
        ((d.0 as f32 + 0.5 - f.x).abs() + (d.1 as f32 + 0.5 - f.y).abs(), l)
    });
    near.min_by(|a, b| a.0.total_cmp(&b.0)).map_or(String::new(), |(d, l)| format!("{:?} {d:.1} away", l.kind))
}

fn near_door(s: &Sim, f: &Figure) -> bool {
    s.lots.iter().any(|l| {
        let d = crate::people::door_tile(l);
        l.finished() && (d.0 as f32 + 0.5 - f.x).abs() < 1.1 && (d.1 as f32 + 0.5 - f.y).abs() < 1.1
    })
}

/// In the wall of a building behind its doorstep, or beside their own car.
fn at_a_door(s: &Sim, f: &Figure, ids: &BTreeMap<u32, usize>, near: f32) -> bool {
    if f.gait.door.is_some() {
        return true;
    }
    let wall = s.lots.iter().any(|l| {
        let d = crate::people::door_tile(l);
        let (dx, dy) = [(-1.0, 0.0), (0.0, -1.0), (1.0, 0.0), (0.0, 1.0)][l.front as usize % 4];
        l.finished() && dist((f.x, f.y), (d.0 as f32 + 0.5 + dx * 0.5, d.1 as f32 + 0.5 + dy * 0.5)) < near
    });
    let id = ids.get(&(f.gait.who - 1)).map(|&i| i as u32);
    // (the car that has just set off is at its bay still)
    let driving = s.traffic.vehicles.iter().any(|v| v.person.is_some() && v.person == id && dist((f.x, f.y), v.pose().0) < 1.5);
    wall || driving || s.cars.parked.iter().any(|p| {
        p.slot.person == id && (dist((f.x, f.y), (p.slot.bay.x, p.slot.bay.y)) < 0.5 || p.slot.mouth.is_some_and(|m| dist((f.x, f.y), (m.0 as f32 + 0.5, m.1 as f32 + 0.5)) < 0.72))
    })
}

fn compare(s: &Sim, a: &Snap, b: &Snap, cap: f32, hour: f64, ids: &BTreeMap<u32, usize>, t: &mut Tally) {
    // (Half a second is most of the step at a door.)
    let near = if cap > 0.5 { 0.62 } else { 0.3 };
    for (w, (f, l)) in b {
        match a.get(w) {
            Some((g, gl)) => {
                let d = dist((f.x, f.y), (g.x, g.y));
                if d > cap && (in_frame(s, f.x, f.y) || in_frame(s, g.x, g.y)) {
                    let k = if l == gl { *l } else { "state change" };
                    t.add((k, if d > 2.0 { "jump >2" } else { "jump" }), || format!("{hour:.4} who {w} {gl}->{l} {d:.2}: ({:.2},{:.2}) door {:?} -> ({:.2},{:.2}) door {:?}", g.x, g.y, g.gait.door, f.x, f.y, f.gait.door));
                }
            }
            None if in_frame(s, f.x, f.y) => {
                let k = if at_a_door(s, f, ids, near) { "appear, door step" } else if near_door(s, f) { "APPEAR by a door, no step" } else { "APPEAR in the open" };
                t.add((l, k), || format!("{hour:.4} who {w} ({:.2},{:.2}) {:?} {}", f.x, f.y, f.pose, kind_at(s, f)));
            }
            None => {}
        }
    }
    for (w, (g, l)) in a {
        if !b.contains_key(w) && in_frame(s, g.x, g.y) {
            let k = if at_a_door(s, g, ids, near) { "vanish, door step" } else if near_door(s, g) { "VANISH by a door, no step" } else { "VANISH in the open" };
            t.add((l, k), || format!("{hour:.4} who {w} ({:.2},{:.2}) {:?} {}", g.x, g.y, g.pose, kind_at(s, g)));
        }
    }
}

/// The resident and bay-walker layers alone, before the courtesy at the kerb.
fn raw_view(s: &Sim, out: &mut Vec<Figure>) {
    let t = s.motion_smooth();
    let hour = ((t + s.clock_offset) / 3600.0).rem_euclid(24.0);
    let w = World { map: &s.map, lots: &s.lots, fields: &s.fields, seed: s.seed, motor: s.motor_traffic() };
    crate::people::LotGrid::begin(&w);
    s.people.view_planned_into(&w, hour, t, s.weekday(), out);
    s.bay_walkers(hour, out);
    crate::people::LotGrid::end();
}

pub(crate) fn load(path: &str) -> Sim {
    let mut s = Sim::load(std::path::Path::new(path)).expect("load the save");
    let vp = map::world_for_viewport(7040, 1440);
    let sky = (0.30 * 1440.0) as i32;
    s.set_viewport(vp.origin.0, vp.origin.1 + sky, 7040, 1440);
    s.set_horizon(sky, 160);
    s.ending.world_days = 1e9;
    s
}

fn step(s: &mut Sim, dt: f64) {
    s.advance(dt);
    s.transport_step(dt);
    s.traffic_step(dt);
}

fn report(name: &str, t: &Tally, verbose: bool) -> (usize, usize, usize) {
    let (mut bad, mut jumps, mut far) = (0, 0, 0);
    for ((l, k), n) in &t.n {
        println!("  {name} {l:14} {k:28} {n}");
        if k.starts_with("jump") {
            jumps += n;
        }
        if *k == "jump >2" {
            far += n;
        }
        if k.starts_with("APPEAR") || k.starts_with("VANISH") {
            bad += n;
        }
        if verbose && !k.ends_with("door step") {
            for e in &t.ex[&(*l, *k)] {
                println!("        {e}");
            }
        }
    }
    println!("  {name} TOTAL appear/vanish without a step {bad}, jumps {jumps} (over 2 tiles {far})");
    (bad, jumps, far)
}

#[test]
#[ignore]
fn walk_probe() {
    let save = std::env::var("SAVE").expect("SAVE");
    let get = |k: &str, d: f64| std::env::var(k).ok().and_then(|v| v.parse::<f64>().ok()).unwrap_or(d);
    let verbose = std::env::var("EX").is_ok();
    let hours: Vec<f64> = std::env::var("HOURS").ok().map_or(vec![8.0, 12.5, 18.0], |v| v.split(',').filter_map(|x| x.parse().ok()).collect());
    let mut jobs = Vec::new();
    for h in hours {
        let save = save.clone();
        let (warm, mins) = (get("WARM", 25.0), get("MINS", 10.0));
        jobs.push(std::thread::spawn(move || {
            let mut s = load(&save);
            s.set_clock_hour(h - warm / 60.0);
            s.set_calendar_date(2026, 11, 24);
            s.plan_rail();
            s.advance(0.1);
            for _ in 0..(warm * 600.0) as usize {
                step(&mut s, 0.1);
            }
            let mut res = Vec::new();
            for (name, dt, n, cap) in [("10min@2", 0.5, (mins * 120.0) as usize, 0.8f32), ("60s@30", 1.0 / 30.0, 1800, 0.3)] {
                let (mut tr, mut tf) = (Tally::default(), Tally::default());
                let mut prev: Option<(Snap, Snap)> = None;
                let (mut v, mut f) = (Vec::new(), Vec::new());
                let mut g = crate::glide::Glide::default();
                s.people_view_glide_into(&mut f, &mut g, 0.0);
                let mut shown = 0;
                for _ in 0..n {
                    if dt > 0.1 {
                        for _ in 0..15 {
                            step(&mut s, 1.0 / 30.0);
                            s.people_view_glide_into(&mut f, &mut g, 1.0 / 30.0);
                        }
                    } else {
                        step(&mut s, dt);
                        s.people_view_glide_into(&mut f, &mut g, dt as f32);
                    }
                    let ids: BTreeMap<u32, usize> = (0..s.people.list.len()).map(|i| (s.people.walk_key(i as u32), i)).collect();
                    raw_view(&s, &mut v);
                    let hour = s.hod();
                    let now = (snap(&s, &v, &ids, hour as f32), snap(&s, &f, &ids, hour as f32));
                    shown = now.0.values().filter(|(f, _)| in_frame(&s, f.x, f.y)).count();
                    if let Some(p) = &prev {
                        compare(&s, &p.0, &now.0, cap, hour, &ids, &mut tr);
                        compare(&s, &p.1, &now.1, cap, hour, &ids, &mut tf);
                    }
                    prev = Some(now);
                }
                res.push((name, shown, tr, tf));
            }
            (h, res, s.people.route_counts())
        }));
    }
    for j in jobs {
        let (h, res, routes) = j.join().unwrap();
        println!("HOUR {h}: routes {routes:?}");
        for (name, shown, tr, tf) in &res {
            println!(" {name}: named figures in frame at the end {shown}");
            report("raw  ", tr, verbose);
            report("drawn", tf, verbose);
        }
    }
}

#[test]
#[ignore]
fn pair_count() {
    let mut s = load(&std::env::var("SAVE").expect("SAVE"));
    let t = std::time::Instant::now();
    s.people.routes = Default::default();
    s.rebuild_people_derived();
    println!("rebuild {:.0} ms, searches {} routes {:?} bytes {}", t.elapsed().as_secs_f64() * 1e3, s.people.routes.searches, s.people.route_counts(), s.people.routes.bytes());
    let mut pairs = std::collections::BTreeSet::new();
    let mut blocks = std::collections::BTreeSet::new();
    let mut doors = std::collections::BTreeSet::new();
    for (id, p) in s.people.list.iter().enumerate() {
        let (true, Some(h)) = (p.alive(), p.home) else { continue };
        doors.insert(h);
        if let Some(j) = p.job {
            doors.insert(j);
            let v = crate::trips::variant_of(s.seed, id as u32);
            pairs.insert((h.min(j), h.max(j), v));
            blocks.insert((crate::trips::block_key(h.min(j)), crate::trips::block_key(h.max(j)), v));
        }
    }
    println!("doors {} (venue pairs up to {}), home-job pairs by door {} by block {}", doors.len(), doors.len() * 3, pairs.len(), blocks.len());
    let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
    for l in s.lots.iter().filter(|l| l.finished() && doors.contains(&crate::people::door_tile(l))) {
        *kinds.entry(format!("{:?}", l.kind)).or_default() += 1;
    }
    println!("doors by kind {kinds:?}");
    let (mut none, mut shared) = (0, 0);
    for d in &doors {
        let n = s.lots.iter().filter(|l| l.finished() && crate::people::door_tile(l) == *d).count();
        none += (n == 0) as usize;
        shared += (n > 1) as usize;
    }
    println!("doors with no lot {none}, shared by lots {shared}");
}


/// How fast the pavement lines run: the longest body step per tile step of any
/// cached route (a walk at a steady pace along a line like that is not steady).
#[test]
#[ignore]
fn route_steps() {
    let vp = map::world_for_viewport(2347, 480);
    let mut s = Sim::with_focus_in(15, crate::Pace::Month, vp.w, vp.h, (vp.w as f32 * 0.5, vp.h as f32 * 0.5), None);
    s.run_to(40.0 * 86400.0);
    let (mut n, mut fast) = (0, 0);
    for e in &s.people.routes.entries {
        let Some(r) = &e.side else { continue };
        for i in 0..r.tiles.len() - 1 {
            let (a, b) = (r.at(i as f32 / (r.tiles.len() - 1) as f32, 0.5), r.at((i + 1) as f32 / (r.tiles.len() - 1) as f32, 0.5));
            n += 1;
            if dist(a, b) > 1.9 {
                fast += 1;
                if fast < 6 {
                    println!("step {:.2}: {:?} -> {:?} off {:?} {:?} len {} tiles {} path {}", dist(a, b), r.tiles[i], r.tiles[i + 1], r.off[i], r.off[i + 1], e.len, r.tiles.len(), e.path.len());
                }
            }
        }
    }
    println!("{fast} of {n} steps over 1.9 tiles, routes {:?} searches {}", s.people.route_counts(), s.people.routes.searches);
}


/// Grow a few towns and print what they are (the walks must not change a city).
#[test]
#[ignore]
fn growth_prints() {
    for seed in [3u64, 7] {
        let mut s = Sim::new(seed, crate::Pace::Month, 71, 71);
        s.run_to(30.0 * 86400.0);
        let p = std::env::temp_dir().join(format!("wf-{seed}-{}.sav", std::process::id()));
        s.save(&p).unwrap();
        let b = std::fs::read(&p).unwrap();
        let h = b.iter().fold(0xcbf29ce484222325u64, |h, &x| (h ^ x as u64).wrapping_mul(0x100000001b3));
        println!("GROW {seed}: lots {} people {} employed {} treasury {} bytes {} hash {h:016x} keys {}", s.lots.len(), s.people.list.len(), s.people.list.iter().filter(|p| p.job.is_some()).count(), s.econ.treasury, b.len(), s.people.work_keys.len());
        let _ = std::fs::remove_file(&p);
    }
}

/// Two people with one number (they read as one who jumps)?
#[test]
#[ignore]
fn shared_numbers() {
    let mut s = load(&std::env::var("SAVE").expect("SAVE"));
    s.set_clock_hour(8.0 - 25.0 / 60.0);
    s.set_calendar_date(2026, 11, 24);
    s.plan_rail();
    s.advance(0.1);
    for m in 0..35 {
        for _ in 0..600 {
            step(&mut s, 0.1);
        }
        let mut k: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
        for i in 0..s.people.list.len() {
            k.entry(s.people.walk_key(i as u32)).or_default().push(i);
        }
        let dup: Vec<_> = k.iter().filter(|(_, v)| v.len() > 1).collect();
        println!("min {m}: {} people, {} shared numbers", s.people.list.len(), dup.len());
        for (w, v) in dup.iter().take(4) {
            for &i in v.iter() {
                println!("   {w} {i} work key {} {:?}", s.people.work_key(i as u32), s.people.list[i]);
            }
        }
        let mut v = Vec::new();
        raw_view(&s, &mut v);
        let mut n: BTreeMap<u32, Vec<(f32, f32)>> = BTreeMap::new();
        for f in v.iter().filter(|f| f.gait.who > 0 && f.pose != Pose::Object) {
            n.entry(f.gait.who).or_default().push((f.x, f.y));
        }
        for (w, p) in n.iter().filter(|(_, p)| p.len() > 1 && p.iter().any(|q| dist(*q, p[0]) > 1.5)).take(4) {
            println!("   drawn twice: {w} {p:?} residents {:?}", k.get(&(w - 1)));
            for &i in k.get(&(w - 1)).into_iter().flatten() {
                let h = s.hod() as f32;
                println!("      at {h:.4} {:?}", s.people.list[i]);
                println!("      today {:?}", s.people.plans[i].as_slice());
                println!("      yesterday {:?}", s.people.yplans.get(i).map(|y| y.as_slice().to_vec()));
                println!("      car {:?}", s.cars.parked.iter().any(|p| p.slot.person == Some(i as u32)));
            }
        }
    }
}

/// What stands around a tile (AT=64,67), and who lives or works behind it.
#[test]
#[ignore]
fn what_is_at() {
    let mut s = load(&std::env::var("SAVE").expect("SAVE"));
    if let Some(h) = std::env::var("H").ok().and_then(|v| v.parse::<f64>().ok()) {
        s.set_clock_hour(h - 25.0 / 60.0);
        s.set_calendar_date(2026, 11, 24);
        s.plan_rail();
        for _ in 0..15000 {
            step(&mut s, 0.1);
        }
    }
    let at: Vec<i32> = std::env::var("AT").expect("AT").split(',').filter_map(|v| v.parse().ok()).collect();
    for y in at[1] - 2..=at[1] + 2 {
        for x in at[0] - 2..=at[0] + 2 {
            println!("tile {x},{y} {:?}", s.map.at(x, y).kind);
        }
    }
    for l in &s.lots {
        let d = crate::people::door_tile(l);
        if (l.x - at[0]).abs() < 7 && (l.y - at[1]).abs() < 7 {
            println!("lot {:?} at {},{} {}x{} front {} door {d:?} finished {} {:?}", l.kind, l.x, l.y, l.w, l.h, l.front, l.finished(), l.stage);
        }
    }
    for p in s.people.list.iter().filter(|p| p.alive()) {
        let near = |t: Option<(i32, i32)>| t.is_some_and(|t| (t.0 - at[0]).abs() < 2 && (t.1 - at[1]).abs() < 2);
        if near(p.home) || near(p.job) {
            println!("person home {:?} job {:?} {:?}", p.home, p.job, p.job_kind);
        }
    }
}

/// B281: nobody's car drives off while they are still out walking (a dog walk
/// that ran past the start of the drive had its driver drawn at both ends).
/// The plan is the one found in the desktop save: out with the dog at 7:21 for
/// 53 minutes, the car to work at 8:08.
#[test]
fn the_car_waits_for_whoever_is_on_foot() {
    use crate::dayplan::{trip_start, DayPlan, Mode, Purpose};
    let mut s = Sim::new(3, crate::Pace::Month, 71, 71);
    s.run_to(30.0 * 86400.0);
    let id = (0..s.people.list.len()).find(|&i| s.people.list[i].home.is_some() && s.people.list[i].job.is_some_and(|j| Some(j) != s.people.list[i].home)).expect("a worker");
    let ends = (s.people.list[id].home.unwrap(), s.people.list[id].job);
    let (dog, car) = (
        crate::dayplan::Trip { depart: 7.3576674, from: Place::Home, to: Place::Home, purpose: Purpose::Dog, mode: Mode::Walk, turn: 247, route: crate::dayplan::NO_ROUTE, dur: 0.05, vk: 1, vt: (i16::MIN, i16::MIN) },
        crate::dayplan::Trip { depart: 8.128844, from: Place::Home, to: Place::Work, purpose: Purpose::Work, mode: Mode::Car, turn: 0, route: crate::dayplan::NO_ROUTE, dur: 0.05, vk: 1, vt: (i16::MIN, i16::MIN) },
    );
    let venues = crate::people::World { map: &s.map, lots: &s.lots, fields: &s.fields, seed: s.seed, motor: s.motor_traffic() }.venues();
    assert!(!venues.is_empty(), "somewhere to walk to");
    let mut walk_home = dog;
    (walk_home.turn, walk_home.from, walk_home.depart) = (0, Place::Work, 8.12);
    // B307: the walk home starts at work, so the plan takes them there first
    // (B252's one-body pass drops a trip that starts where the person is not).
    let mut walk_out = dog;
    (walk_out.turn, walk_out.to, walk_out.depart, walk_out.purpose) = (0, Place::Work, 7.0, Purpose::Work);
    for (trips, waits) in [(vec![dog, car], false), (vec![walk_out, walk_home, car], true)] {
        let mut pl = s.people.plans[id];
        pl.n = trips.len() as u8;
        pl.trips[..trips.len()].copy_from_slice(&trips);
        s.people.finish_plan(&mut pl, id, ends, &venues, s.seed, s.motor_traffic(), 0);
        assert_eq!(pl.n as usize, trips.len(), "{:?}", pl.as_slice());
        let (w, c) = (trips.len() - 2, trips.len() - 1);
        let end = trip_start(&pl, w) + pl.trips[w].dur;
        assert!(pl.trips[c].depart + 1e-4 >= end, "the car leaves at {} and the walk ends at {end}", pl.trips[c].depart);
        assert_eq!(pl.trips[c].depart > car.depart, waits, "{:?}", pl.as_slice());
    }
}

/// What the people pass costs (HOURS, ms a frame).
#[test]
#[ignore]
fn people_cost() {
    for h in [12.5, 18.0] {
        let mut s = load(&std::env::var("SAVE").expect("SAVE"));
        s.set_clock_hour(h - 0.1);
        s.set_calendar_date(2026, 11, 24);
        s.plan_rail();
        for _ in 0..3600 {
            step(&mut s, 0.1);
        }
        let mut f = Vec::new();
        let mut g = crate::glide::Glide::default();
        let mut ms = Vec::new();
        for _ in 0..600 {
            step(&mut s, 1.0 / 30.0);
            let t = std::time::Instant::now();
            s.people_view_glide_into(&mut f, &mut g, 1.0 / 30.0);
            ms.push(t.elapsed().as_secs_f64() * 1000.0);
        }
        ms.sort_by(f64::total_cmp);
        println!("COST {h}: median {:.2} p95 {:.2} ms, {} figures", ms[300], ms[570], f.len());
    }
}

/// A remembered way is forgotten when the ground or the buildings under it
/// change: the answer is always the one worked out afresh.
#[test]
fn remembered_ways_follow_the_town() {
    let mut s = Sim::new(7, crate::Pace::Month, 71, 71);
    s.run_to(20.0 * 86400.0);
    let doors: Vec<(i32, i32)> = s.lots.iter().filter(|l| l.finished()).map(crate::people::door_tile).filter(|d| s.map.in_bounds(d.0 - 3, d.1 - 3) && s.map.in_bounds(d.0 + 3, d.1 + 3)).collect();
    let ask = |s: &Sim| {
        let w = World { map: &s.map, lots: &s.lots, fields: &s.fields, seed: s.seed, motor: s.motor_traffic() };
        crate::people::LotGrid::begin(&w);
        let v: Vec<_> = doors.iter().flat_map(|&d| [(1.7f32, 0.3f32), (-1.2, 1.4), (0.2, -1.6)].map(|o| crate::people::step_way(&w, d, (d.0 as f32 + 0.5 + o.0, d.1 as f32 + 0.5 + o.1)))).collect();
        crate::people::LotGrid::end();
        v
    };
    let mut before = ask(&s);
    for (n, what) in ["ground", "lots"].into_iter().enumerate() {
        if n == 0 {
            for (i, t) in s.map.tiles.iter_mut().enumerate().filter(|(i, _)| i % 3 == 0) {
                t.corner[i % 4] += 2;
                t.aux ^= 0xAA;
            }
        } else {
            s.lots.iter_mut().step_by(2).for_each(|l| l.stage = crate::Stage::Scaffold);
        }
        let kept = ask(&s);
        crate::people::forget_ways();
        let fresh = ask(&s);
        assert!(kept == fresh, "{what}: a way of before was kept");
        assert!(fresh != before, "{what}: the change changed no way, so this asks nothing");
        before = fresh;
    }
}
