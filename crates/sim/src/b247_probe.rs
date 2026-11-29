//! B247 diagnostics (all `#[ignore]`): save/reload lot loss, the ending save divergence, the cut world, and the desktop-save gridlock. Run with `--ignored --nocapture`; SAVE, SECS, SEED, LAND, PX/PY steer them.
use crate::Sim;

fn would_heal(s: &Sim) -> Vec<String> {
    s.lots
        .iter()
        .filter(|l| {
            let walled = crate::audit::has_walls(l.kind);
            (l.y..l.y + l.h).any(|y| (l.x..l.x + l.w).any(|x| s.map.in_bounds(x, y) && (s.map.at(x, y).kind.is_lane() || (walled && s.on_track_ground(x, y)))))
        })
        .map(|l| {
            let tiles: Vec<_> = (l.y..l.y + l.h)
                .flat_map(|y| (l.x..l.x + l.w).map(move |x| (x, y)))
                .filter(|&(x, y)| s.map.at(x, y).kind.is_lane() || s.on_track_ground(x, y))
                .map(|(x, y)| (x, y, s.map.at(x, y).kind, s.on_track_ground(x, y)))
                .collect();
            format!("{:?} {},{} {}x{} started {:.0} stage {:?} tiles {:?}", l.kind, l.x, l.y, l.w, l.h, l.started / 86400.0, l.stage, tiles)
        })
        .collect()
}

#[test]
#[ignore]
fn b247_heal_probe() {
    let biome = match std::env::var("LAND").as_deref() { Ok("swamp") => map::Biome::Swamp, Ok("desert") => map::Biome::Desert, _ => map::Biome::Islands };
    let seed: u64 = std::env::var("SEED").ok().and_then(|v| v.parse().ok()).unwrap_or(3333);
    let vp = map::world_for_viewport(7040, 1440);
    let focus = map::screen_to_tile(&vp, 3520.0, 720.0);
    let mut s = Sim::with_focus_in(seed, crate::Pace::Month, vp.w, vp.h, focus, Some(biome));
    s.ending.world_days = 1e9;
    for day in [10.0, 20.0, 30.0] {
        s.run_to(day * 86400.0);
        let bad = would_heal(&s);
        eprintln!("day {day}: lots {} would heal {}", s.lots.len(), bad.len());
        for b in &bad {
            eprintln!("   {b}");
        }
        let path = std::path::PathBuf::from(format!("/mnt/storage/citylive-iso/scratch/integ/tmp/b247-{seed}.sav"));
        s.save(&path).unwrap();
        let r = Sim::load(&path).unwrap();
        eprintln!("   reload: lots {} -> {}, people {} -> {}", s.lots.len(), r.lots.len(), s.people.living(), r.people.living());
        if r.lots.len() != s.lots.len() {
            for l in &s.lots {
                if !r.lots.iter().any(|q| q.x == l.x && q.y == l.y && q.kind == l.kind) {
                    eprintln!("   lost {:?} {},{} {}x{} stage {:?}", l.kind, l.x, l.y, l.w, l.h, l.stage);
                }
            }
        }
        if std::env::var("CONTINUE").is_ok() {
            s = r;
        }
    }
}

#[test]
#[ignore]
fn b247_ending_diverge_probe() {
    use crate::ending::{Ending, Phase};
    let mut base = Sim::new(5, crate::Pace::Month, 71, 71);
    base.run_to(12.0 * 86400.0);
    let dir = std::path::PathBuf::from("/mnt/storage/citylive-iso/scratch/integ/tmp");
    let path = dir.join("b247-div-base.sav");
    base.save(&path).unwrap();
    let mut a = Sim::load(&path).unwrap();
    a.stage_ending(Ending::Meteor, Phase::Warning, 0.6);
    let p1 = dir.join("b247-div-a.sav");
    a.save(&p1).unwrap();
    let mut b = Sim::load(&p1).unwrap();
    let cm = |s: &Sim| s.people.car_mode.iter().enumerate().filter(|x| *x.1).map(|x| x.0).collect::<Vec<_>>();
    eprintln!("car_mode at load: a {} b {} same {}", cm(&a).len(), cm(&b).len(), cm(&a) == cm(&b));
    let ca: Vec<_> = a.people.car_park.clone(); let cb: Vec<_> = b.people.car_park.clone();
    for i in 0..ca.len().max(cb.len()) { if ca.get(i) != cb.get(i) { eprintln!("  car_park {i} {:?} {:?}", ca.get(i), cb.get(i)); } }
    for i in 0..a.people.car_mode.len().max(b.people.car_mode.len()) { if a.people.car_mode.get(i) != b.people.car_mode.get(i) { let p = &a.people.list[i]; eprintln!("  car_mode {i} {:?} {:?} home {:?} job {:?}", a.people.car_mode.get(i), b.people.car_mode.get(i), p.home, p.job); } }
    for step in 0..36 {
        a.advance(50.0);
        b.advance(50.0);
        let la: Vec<_> = a.lots.iter().map(|l| (l.x, l.y, l.w, l.h, l.kind, l.stage, l.seed, l.front)).collect();
        let lb: Vec<_> = b.lots.iter().map(|l| (l.x, l.y, l.w, l.h, l.kind, l.stage, l.seed, l.front)).collect();
        let pa: Vec<_> = a.people.list.iter().map(|p| (p.first, p.last, p.age, p.home, p.job, p.born, p.life.to_u8())).collect();
        let pb: Vec<_> = b.people.list.iter().map(|p| (p.first, p.last, p.age, p.home, p.job, p.born, p.life.to_u8())).collect();
        let parts = [
            ("time", a.time == b.time),
            ("overrides", a.overrides.len() == b.overrides.len()),
            ("lots", la == lb),
            ("people", pa == pb),
            ("scenes", a.people.scenes.len() == b.people.scenes.len()),
            ("story", a.story.hash() == b.story.hash()),
            ("chronicle", a.chronicle.hash() == b.chronicle.hash()),
            ("treasury", a.econ.treasury == b.econ.treasury),
            ("mood", a.civics.mood == b.civics.mood),
            ("hash", a.hash() == b.hash()),
        ];
        let bad: Vec<_> = parts.iter().filter(|p| !p.1).map(|p| p.0).collect();
        if !bad.is_empty() {
            eprintln!("step {step} t {} differs: {bad:?}", a.time);
            eprintln!("  ledger a {:?} {:?}\n  ledger b {:?} {:?}", a.econ.ledger.money, a.econ.ledger.counts, b.econ.ledger.money, b.econ.ledger.counts);
            if la != lb {
                for (x, y) in la.iter().zip(&lb) { if x != y { eprintln!("  lot {x:?} vs {y:?}"); } }
                eprintln!("  nlots {} {}", la.len(), lb.len());
            }
            if pa != pb {
                for (i, (x, y)) in pa.iter().zip(&pb).enumerate() { if x != y { eprintln!("  person {i} {x:?} vs {y:?}"); } }
                eprintln!("  npeople {} {}", pa.len(), pb.len());
            }
            if a.story.hash() != b.story.hash() {
                let ta: Vec<_> = a.story.iter().map(|l| l.text.clone()).collect();
                let tb: Vec<_> = b.story.iter().map(|l| l.text.clone()).collect();
                eprintln!("  story tail a {:?}\n  story tail b {:?}", &ta[ta.len().saturating_sub(3)..], &tb[tb.len().saturating_sub(3)..]);
            }
            break;
        }
    }
}

#[test]
#[ignore]
fn b247_cut_world_probe() {
    let w: i32 = std::env::var("W").ok().and_then(|v| v.parse().ok()).unwrap_or(7040);
    let h: i32 = std::env::var("H").ok().and_then(|v| v.parse().ok()).unwrap_or(1440);
    let vp = map::world_for_viewport(w, h);
    let focus = map::screen_to_tile(&vp, w as f32 * 0.5, h as f32 * 0.5);
    let seed: u64 = std::env::var("SEED").ok().and_then(|v| v.parse().ok()).unwrap_or(11);
    let biome = match std::env::var("LAND").as_deref() { Ok("tundra") => map::Biome::Tundra, Ok("alpine") => map::Biome::Alpine, Ok("islands") => map::Biome::Islands, Ok("desert") => map::Biome::Desert, _ => map::Biome::Temperate };
    let mut s = Sim::with_focus_in(seed, crate::Pace::Month, vp.w, vp.h, focus, Some(biome));
    s.ending.world_days = 1e9;
    let (ox, oy) = (vp.origin.0, vp.origin.1 + (0.30 * h as f32) as i32);
    s.set_viewport(ox, oy, w, h);
    s.set_horizon((0.30 * h as f32) as i32, (160.0 * h as f32 / 1440.0) as i32);
    s.run_to(8.0 * 86400.0);
    s.plan_rail();
    let mut d = 9.0;
    while d < 40.0 { s.run_to(d * 86400.0); s.plan_rail(); d += 1.0; }
    s.run_to(40.0 * 86400.0);
    s.plan_rail();
    let tiles: Vec<(i32, i32)> = std::env::var("TILES").unwrap_or("115,59;58,116;41,99;24,117".into()).split(';').filter_map(|t| { let (a, b) = t.split_once(',')?; Some((a.parse().ok()?, b.parse().ok()?)) }).collect();
    for (x, y) in tiles {
        eprintln!("tile {x},{y}: {:?} corners {:?}", s.map.at(x, y).kind, s.map.at(x, y).corner);
        for dy in -3..=1 { let row: Vec<String> = (-3..=1).map(|dx| { let t = s.map.at(x + dx, y + dy); format!("{:?}{:?}", t.corner, t.kind).chars().take(26).collect() }).collect(); eprintln!("   {:+} {}", dy, row.join(" | ")); }
        for l in s.lots.iter().filter(|l| (l.x - 4..=l.x + l.w + 1).contains(&x) && (l.y - 4..=l.y + l.h + 1).contains(&y)) {
            eprintln!("   lot {:?} {},{} {}x{} stage {:?} front {}", l.kind, l.x, l.y, l.w, l.h, l.stage, l.front);
        }
    }
}

/// B247 item 2: on a desktop save, does anything hold a vehicle for minutes,
/// and why (3 = a person, 4 = a junction booking)?
#[test]
#[ignore]
fn b247_long_holds_probe() {
    let path = std::env::var("SAVE").unwrap_or("/mnt/storage/citylive-iso/saves/desktop-2026-11-17.sav".into());
    let mut s = Sim::load(std::path::Path::new(&path)).unwrap();
    let secs: usize = std::env::var("SECS").ok().and_then(|v| v.parse().ok()).unwrap_or(1800);
    let mut worst: std::collections::BTreeMap<u8, (f32, String)> = Default::default();
    // B247 r3: the wallpaper runs the trains too (present: traffic_step then
    // transport_step); without them a train standing on a level crossing
    // kept its barriers down for ever. `TRAINS=0` gives the old traffic-only run.
    let trains = std::env::var("TRAINS").map_or(true, |v| v != "0");
    // (a slightly different first step: another run of the same chaotic town)
    let nudge = std::env::var("NUDGE").ok().and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
    if nudge > 0.0 {
        s.time += nudge * 0.01;
        s.traffic_step(nudge * 0.01);
    }
    let mut over = 0.0f64;
    let mut longest_still = (0.0f32, String::new());
    for k in 0..secs * 10 {
        s.time += 0.1;
        s.traffic_step(0.1);
        if trains {
            s.transport_step(0.1);
        }
        for v in &s.traffic.vehicles {
            // (a wreck, or a unit standing at its scene, is meant to stand)
            if v.held > 120.0 && !v.wreck && !v.done_scene() {
                over += 0.1;
            }
            if v.held > longest_still.0 && !v.wreck && !v.done_scene() {
                longest_still = (v.held, format!("{:?} at {:?} why {} deny {:?} t+{}s", v.kind, v.pose().0, v.jn.why, v.jn.deny, (k + 1) / 10));
            }
        }
        if k % 50 == 0 {
            for v in &s.traffic.vehicles {
                let e = worst.entry(v.jn.why).or_insert((0.0, String::new()));
                if v.held > e.0 {
                    *e = (v.held, format!("{:?} unit {} siren {} at {:?} deny {:?} blk {}", v.kind, v.em.unit, v.siren_on(), v.pose().0, v.jn.deny, v.jn.blocker));
                }
            }
        }
        if k % 6000 == 5999 {
            let held: Vec<_> = s.traffic.vehicles.iter().filter(|v| v.held > 120.0).map(|v| (v.jn.why, v.held as i32, v.em.unit)).collect();
            eprintln!("t+{}s vehicles {} held>120s {:?}", (k + 1) / 10, s.traffic.vehicles.len(), held);
            eprintln!("   rings {} forced {} crept {} rerouted {} sent away {} last ring {:?}", s.traffic.rings, s.traffic.forced, s.traffic.crept, s.traffic.rerouted, s.traffic.sent_away, s.traffic.last_ring);
        }
    }
    for (why, (h, d)) in worst {
        eprintln!("why {why}: longest held {h:.0} s: {d}");
    }
    eprintln!("over {over:.0} vehicle-seconds stood past 120 s");
    eprintln!("trains {trains}: longest still (not a wreck or a unit at its scene) {:.0} s: {}", longest_still.0, longest_still.1);
}

#[test]
#[ignore]
fn b247_knot_probe() {
    let path = std::env::var("SAVE").unwrap_or("/mnt/storage/citylive-iso/saves/desktop-2026-11-17.sav".into());
    let mut s = Sim::load(std::path::Path::new(&path)).unwrap();
    let secs: usize = std::env::var("SECS").ok().and_then(|v| v.parse().ok()).unwrap_or(300);
    let trains = std::env::var("TRAINS").map_or(true, |v| v != "0");
    let nudge = std::env::var("NUDGE").ok().and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
    if nudge > 0.0 {
        s.time += nudge * 0.01;
        s.traffic_step(nudge * 0.01);
    }
    for _ in 0..secs * 10 {
        s.time += 0.1;
        s.traffic_step(0.1);
        if trains {
            s.transport_step(0.1);
        }
    }
    for (i, v) in s.traffic.vehicles.iter().enumerate() {
        if v.held < 60.0 { continue; }
        let p = v.pose();
        eprintln!("#{i} {:?} pos ({:.2},{:.2}) dir {:?} why {} deny {:?} blk {} ldr {} held {:.0} trav {:.1}/{:.1} granted {} tile {:?} lc {}", v.kind, p.0.0, p.0.1, p.1, v.jn.why, v.jn.deny, v.jn.blocker, v.jn.leader, v.held, v.travelled, crate::avoid::route_len(v), v.jn.granted, v.tile(), s.lane_count(v.tile()));
        for (nm, ps) in [("pass", &v.jn.pass), ("next", &v.jn.next)] { if let Some(ps) = ps { eprintln!("     {nm} enter {:.1} exit {:.1} tiles {:?} cells {:?}", ps.enter, ps.exit, ps.tiles.iter().map(|t| t.0).collect::<Vec<_>>(), ps.cells.iter().map(|c| (c.0, (c.1 * 10.0).round() / 10.0, (c.2 * 10.0).round() / 10.0)).collect::<Vec<_>>()); } }
        let r: Vec<_> = v.route.iter().take(12).collect();
        eprintln!("     route {:?}", r);
    }
    {
        let shut = s.shut_crossings();
        let av = s.avoid_plan_with(&shut);
        for (i, v) in s.traffic.vehicles.iter().enumerate() {
            if v.held > 60.0 && v.jn.granted {
                eprintln!("GRANTED #{i} {:?} cap {:.3} hit {:?} by {} route {:?}", v.kind, av[i].cap, av[i].hit, av[i].by, v.route);
                for (nm, ps) in [("pass", &v.jn.pass), ("next", &v.jn.next)] { if let Some(ps) = ps { eprintln!("     G {nm} enter {:.1} exit {:.1} trav {:.1} tiles {:?}", ps.enter, ps.exit, v.travelled, ps.tiles.iter().map(|t| t.0).collect::<Vec<_>>()); } }
            }
        }
    }
    crate::junction::JTRACE_ON.with(|o| o.set(true));
    let (wx, wy) = (std::env::var("PX").ok().and_then(|v| v.parse::<f32>().ok()).unwrap_or(82.33), std::env::var("PY").ok().and_then(|v| v.parse::<f32>().ok()).unwrap_or(71.5));
    let mut watch: Vec<usize> = vec![0, 5, 15, 2];
    for (i, v) in s.traffic.vehicles.iter().enumerate() {
        let q = v.pose().0;
        if v.held > 200.0 && (q.0 - wx).abs() < 0.3 && (q.1 - wy).abs() < 0.3 { watch = vec![i]; if let Some(_) = s.traffic.vehicles.get(v.jn.blocker as usize) { watch.push(v.jn.blocker as usize); } }
    }
    if let Ok(w) = std::env::var("WATCH") {
        watch = w.split(',').filter_map(|x| x.parse().ok()).collect();
    }
    eprintln!("WATCH {watch:?}");
    for &i in &watch {
        if let Some(v) = s.traffic.vehicles.get(i) {
            let (p, d, t, _, _, h) = v.pose_hd_from(v.travelled, 0, 0.0);
            eprintln!("POSE #{i} {:?} ({:.2},{:.2}) dir {d:?} turning {t} hd ({:.2},{:.2}) vel {:.2} held {:.0} why {} deny {:?} blk {} ldr {} granted {} yielding {} creep {:.1} force {:.1}", v.kind, p.0, p.1, h.0, h.1, v.vel, v.held, v.jn.why, v.jn.deny, v.jn.blocker, v.jn.leader, v.jn.granted, v.jn.yielding, v.jn.creep_until - s.traffic.clock, v.jn.force_until - s.traffic.clock);
        }
    }
    for _ in 0..5 {
        crate::junction::JTRACE.with(|t| t.borrow_mut().clear());
        s.time += 0.1;
        s.traffic_step(0.1);
        crate::junction::JTRACE.with(|t| for (i, l) in t.borrow().iter() { if watch.contains(i) { eprintln!("TRACE #{i} {l}"); } });
        for (i, v) in s.traffic.vehicles.iter().enumerate() {
            let q = v.pose().0; if v.held > 200.0 && (q.0 - wx).abs() < 0.3 && (q.1 - wy).abs() < 0.3 {
                eprintln!("STEP #{i} why {} deny {:?} blk {} ldr {} vel {:.3} trav {:.3} stopped {} give {:.1} mode {} rest {:.1} kerb {:.2} centre {:.2} ignore {:.1} braking {} yield_until {:.1} clock {:.1} slot {} person {:?} unit {} scene {} wreck {} force {:.1}", v.jn.why, v.jn.deny, v.jn.blocker, v.jn.leader, v.vel, v.travelled, v.stopped, v.em.give, v.em.mode, v.em.rest, v.em.kerb, v.em.centre, v.ignore, v.braking, v.jn.yield_until, s.traffic.clock, v.slot.is_some(), v.person, v.em.unit, v.scene, v.wreck, v.jn.force_until);
                for (nm, ps) in [("pass", &v.jn.pass), ("next", &v.jn.next)] { if let Some(ps) = ps { eprintln!("     STEP {nm} enter {:.1} exit {:.1} tiles {:?} cells {:?}", ps.enter, ps.exit, ps.tiles.iter().map(|t| t.0).collect::<Vec<_>>(), ps.cells.iter().map(|c| c.0).collect::<Vec<_>>()); } }
                if let Some(b) = s.traffic.vehicles.get(v.jn.blocker as usize) { eprintln!("     STEP blocker {:?} at {:?} dir {:?} fp {:?}", b.kind, b.pose().0, b.pose().1, b.footprint()); }
                eprintln!("     STEP van fp {:?}", v.footprint());
            }
        }
    }
    // B247 r4: why each long Gate refusal: the light on its passage, its
    // phase over the next 60 s, and the left-turn tests.
    for (i, v) in s.traffic.vehicles.iter().enumerate() {
        if v.held < 300.0 || v.jn.deny != crate::junction::Deny::Gate { continue; }
        for ps in [v.jn.pass.as_ref(), v.jn.next.as_ref()].into_iter().flatten() {
            for &(t, d) in &ps.tiles {
                if s.streetworks.lights.contains(&t) {
                    let di = v.dir_at((d - 0.4).max(0.0));
                    let dout = v.dir_at(d + 0.6);
                    let st = s.traffic.signals.get(&t).cloned();
                    eprintln!("GATE #{i} {:?} light {:?} at d {:.1} in {:?} out {:?} red {} sig {:?} now {:.1} oncoming_near {} left_waits {} shut {:?}", v.kind, t, d, di, dout, s.light_sees_red(t, v, d), st.map(|q| (q.axis, q.start, q.until)), s.motion_time(), s.oncoming_near(t, di), s.oncoming_left_waits(t, di), s.shut_crossings());
                }
            }
        }
    }
    let px = std::env::var("PX").ok().and_then(|v| v.parse::<f32>().ok()).unwrap_or(82.33);
    let py = std::env::var("PY").ok().and_then(|v| v.parse::<f32>().ok()).unwrap_or(71.5);
    eprintln!("trains {:?}", s.trains_occ());
    for b in s.tram_bodies() {
        for (i, v) in s.traffic.vehicles.iter().enumerate() {
            let f = v.footprint();
            if (f.centre().0 - b.centre().0).abs() + (f.centre().1 - b.centre().1).abs() < 1.6 {
                eprintln!("TRAM {b:?} near #{i} {:?} bar {f:?} overlap {} body {:?} held {:.0}", v.kind, f.overlaps(&b), v.body_from(v.travelled, 0.0, true, 0, 0.0).0.aabb(), v.held);
            }
        }
    }
    for m in s.rail.movers.iter().filter(|m| m.kind != crate::rail::MoverKind::Train) {
        let ((x, y), d) = m.pose_at(m.travelled);
        if (x - px).abs() < 3.0 && (y - py).abs() < 3.0 {
            eprintln!("MOVER {:?} ({x:.2},{y:.2}) dir {d:?} speed {:.2} dwell {:.1}", m.kind, m.speed, m.dwell);
        }
    }
    for m in s.rail.movers.iter().filter(|m| m.kind == crate::rail::MoverKind::Train) {
        let ((x, y), dir) = m.pose_at(m.travelled + m.speed * 0.1 + 0.6);
        let head = if dir.0.abs() >= dir.1.abs() { crate::collide::Aabb::around(x, y, 0.5, 0.2) } else { crate::collide::Aabb::around(x, y, 0.2, 0.5) };
        eprintln!("train trav {:.2} speed {:.2} dwell {:.1} head ({x:.2},{y:.2}) dir {dir:?}", m.travelled, m.speed, m.dwell);
        for (i, v) in s.traffic.vehicles.iter().enumerate() {
            if v.footprint().overlaps(&head) {
                eprintln!("   in the train's way: #{i} {:?} fp {:?}", v.kind, v.footprint());
            }
        }
    }
    eprintln!("shut crossings {:?} lights near {:?}", s.shut_crossings(), s.streetworks.lights.iter().filter(|t| (t.0 as f32 - px).abs() < 12.0 && (t.1 as f32 - py).abs() < 12.0).collect::<Vec<_>>());
    eprintln!("last_ring {:?} rings {} forced {} rerouted {}", s.traffic.last_ring, s.traffic.rings, s.traffic.forced, s.traffic.rerouted);
    for (i, v) in s.traffic.vehicles.iter().enumerate() { if v.held > 60.0 { eprintln!("Y #{i} yielding {} force {:.0} clock {:.0} leaving {}", v.jn.yielding, v.jn.force_until, s.traffic.clock, v.jn.leaving); } }
    for y in 66..76 { let row: String = (78..88).map(|x| { let k = s.map.at(x, y).kind; let c = s.lane_count((x, y)); if k.is_lane() { char::from_digit(c.min(9), 10).unwrap() } else { '.' } }).collect(); eprintln!("  y{y} {row}"); }
}

/// B247 #20 with the shot tool's world (viewport, horizon, rail planned daily),
/// as the soak grows it: which lots does a reload remove?
#[test]
#[ignore]
fn b247_heal_shot_world_probe() {
    let (w, h) = (7040i32, 1440i32);
    let vp = map::world_for_viewport(w, h);
    let focus = map::screen_to_tile(&vp, w as f32 * 0.5, h as f32 * 0.5);
    let seed: u64 = std::env::var("SEED").ok().and_then(|v| v.parse().ok()).unwrap_or(3333);
    let biome = match std::env::var("LAND").as_deref() { Ok("swamp") => map::Biome::Swamp, Ok("tundra") => map::Biome::Tundra, _ => map::Biome::Islands };
    let mut s = Sim::with_focus_in(seed, crate::Pace::Month, vp.w, vp.h, focus, Some(biome));
    s.ending.world_days = 1e9;
    s.set_viewport(vp.origin.0, vp.origin.1 + (0.30 * h as f32) as i32, w, h);
    s.set_horizon((0.30 * h as f32) as i32, 160);
    s.run_to(8.0 * 86400.0);
    s.plan_rail();
    let mut d = 9.0;
    while d <= 10.0 {
        s.run_to(d * 86400.0);
        s.plan_rail();
        d += 1.0;
    }
    // the soak: save at day 10, live on the reloaded world, run_to day 20
    // without planning the railway in between
    let p10 = std::path::PathBuf::from(format!("/mnt/storage/citylive-iso/scratch/integ/tmp/b247-shot10-{seed}.sav"));
    s.save(&p10).unwrap();
    let mut s = Sim::load(&p10).unwrap();
    s.set_viewport(vp.origin.0, vp.origin.1 + (0.30 * h as f32) as i32, w, h);
    s.set_horizon((0.30 * h as f32) as i32, 160);
    if std::env::var("PLAN").is_ok() {
        let mut d = 11.0;
        while d <= 20.0 { s.run_to(d * 86400.0); s.plan_rail(); d += 1.0; }
    } else {
        let t = s.time + 10.0 * 86400.0;
        s.run_to(t);
    }
    let bad = would_heal(&s);
    eprintln!("day 20: lots {} would heal {} (rail line {} planned {})", s.lots.len(), bad.len(), s.rail.line.len(), s.rail.planned);
    for b in &bad {
        eprintln!("   {b}");
    }
    let path = std::path::PathBuf::from(format!("/mnt/storage/citylive-iso/scratch/integ/tmp/b247-shot-{seed}.sav"));
    s.save(&path).unwrap();
    let r = Sim::load(&path).unwrap();
    eprintln!("   reload: lots {} -> {}, people {} -> {}", s.lots.len(), r.lots.len(), s.people.living(), r.people.living());
    for l in &s.lots {
        if !r.lots.iter().any(|q| q.x == l.x && q.y == l.y && q.kind == l.kind) {
            let tiles: Vec<_> = (l.y..l.y + l.h).flat_map(|y| (l.x..l.x + l.w).map(move |x| (x, y))).map(|(x, y)| (x, y, s.map.at(x, y).kind, r.map.at(x, y).kind, s.on_track_ground(x, y), r.on_track_ground(x, y))).filter(|t| t.2 != t.3 || t.4 || t.5 || t.3.is_lane()).collect();
            eprintln!("   lost {:?} {},{} {}x{} stage {:?} tiles(live kind, loaded kind, live track, loaded track) {:?}", l.kind, l.x, l.y, l.w, l.h, l.stage, tiles);
        }
    }
}

/// B247 r3: the level crossings by the desktop save's T over time: which are
/// shut, and where each train is and what it is doing (`FROM`..`SECS`).
#[test]
#[ignore]
fn b247_crossing_probe() {
    let path = std::env::var("SAVE").unwrap_or("/mnt/storage/citylive-iso/saves/desktop-2026-11-17.sav".into());
    let mut s = Sim::load(std::path::Path::new(&path)).unwrap();
    let secs: usize = std::env::var("SECS").ok().and_then(|v| v.parse().ok()).unwrap_or(3600);
    let from: usize = std::env::var("FROM").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
    let every: usize = std::env::var("EVERY").ok().and_then(|v| v.parse().ok()).unwrap_or(100);
    for k in 0..secs * 10 {
        s.time += 0.1;
        s.traffic_step(0.1);
        s.transport_step(0.1);
        if k >= from * 10 && k % every == 0 {
            let tr: Vec<String> = s
                .rail
                .movers
                .iter()
                .filter(|m| m.kind == crate::rail::MoverKind::Train)
                .map(|m| {
                    let ((x, y), _) = m.pose_at(m.travelled);
                    format!("trav {:.1} spd {:.1} dwell {:.1} at ({x:.1},{y:.1})", m.travelled, m.speed, m.dwell)
                })
                .collect();
            eprintln!("t+{:.0}s shut {:?} trains {:?}", k as f32 / 10.0, s.shut_crossings(), tr);
        }
    }
}

/// B247 r5: one long stand over time. From FROM s, every EVERY s to SECS s:
/// the vehicle nearest PX,PY held > 30 s, its refusal, its blocker (where,
/// how fast, granted, whether its body is inside its own passage), and the
/// creep room over the passage it waits for.
#[test]
#[ignore]
fn b247_stand_probe() {
    let path = std::env::var("SAVE").unwrap_or("/mnt/storage/citylive-iso/saves/desktop-2026-11-17.sav".into());
    let mut s = Sim::load(std::path::Path::new(&path)).unwrap();
    let env = |k: &str, d: f32| std::env::var(k).ok().and_then(|v| v.parse::<f32>().ok()).unwrap_or(d);
    let (secs, from, every, px, py) = (env("SECS", 5272.0) as usize, env("FROM", 4500.0) as usize, env("EVERY", 20.0) as usize, env("PX", 79.53), env("PY", 75.7));
    for k in 0..secs * 10 {
        s.time += 0.1;
        s.traffic_step(0.1);
        s.transport_step(0.1);
        let t = (k + 1) / 10;
        if t < from || (k + 1) % (every * 10) != 0 {
            continue;
        }
        let vs = &s.traffic.vehicles;
        let best = vs.iter().enumerate().filter(|(_, v)| v.held > 30.0).min_by(|a, b| {
            let da = (a.1.pose().0 .0 - px).abs() + (a.1.pose().0 .1 - py).abs();
            let db = (b.1.pose().0 .0 - px).abs() + (b.1.pose().0 .1 - py).abs();
            da.partial_cmp(&db).unwrap()
        });
        let Some((i, v)) = best else { eprintln!("t {t}: nobody held near"); continue };
        let p = v.pose().0;
        if (p.0 - px).abs() + (p.1 - py).abs() > 3.0 { eprintln!("t {t}: nearest held #{i} at ({:.2},{:.2}) far", p.0, p.1); continue; }
        let need = [v.jn.pass.as_ref(), v.jn.next.as_ref()].into_iter().flatten().map(|q| q.exit).find(|&e| e > v.travelled).map_or(0.0, |e| (e - v.travelled).min(8.0));
        eprintln!("t {t}: #{i} {:?} ({:.2},{:.2}) held {:.0} why {} deny {:?} blk {} granted {} creep_until {:.0} room {:.2}/{:.2} room1 {:.2}", v.kind, p.0, p.1, v.held, v.jn.why, v.jn.deny, v.jn.blocker, v.jn.granted, v.jn.creep_until - s.traffic.clock, s.creep_room(i, need), need, s.creep_room(i, 1.0));
        let mut b = v.jn.blocker as usize;
        for _ in 0..4 {
            let Some(o) = vs.get(b) else { break };
            let q = o.pose();
            let inside = o.jn.pass.as_ref().map_or(false, |ps| o.travelled >= ps.enter);
            eprintln!("    <- #{b} {:?} ({:.2},{:.2}) dir {:?} vel {:.2} held {:.0} why {} deny {:?} blk {} ldr {} granted {} inside {} route_end {:?}", o.kind, q.0 .0, q.0 .1, q.1, o.vel, o.held, o.jn.why, o.jn.deny, o.jn.blocker, o.jn.leader, o.jn.granted, inside, o.route.last());
            b = if o.jn.blocker != u16::MAX { o.jn.blocker as usize } else { o.jn.leader as usize };
        }
    }
}
