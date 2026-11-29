//! B273 probes (all `#[ignore]`): fresh grown cities stepped with the
//! wallpaper's own loop (`Sim::advance`, then present's `traffic_step` and
//! `transport_step` with the frame's dt), and how much they lock.
//! MODE=adv (default) | bare (`time += dt`, what the older harnesses did).
use crate::{Pace, Sim};
use std::collections::BTreeMap;

fn env<T: std::str::FromStr>(k: &str, d: T) -> T {
    std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(d)
}

fn biome(n: &str) -> map::Biome {
    match n {
        "desert" => map::Biome::Desert,
        "islands" => map::Biome::Islands,
        "tundra" => map::Biome::Tundra,
        _ => map::Biome::Temperate,
    }
}

fn dir() -> String {
    std::env::var("CITIES").unwrap_or("/mnt/storage/citylive-iso/scratch/gridlock/cities2".into())
}

/// A grown city (1920x1080, as H122's), at 06:54 on a weekday. Grown once
/// and kept as a save, so a matrix does not regrow it for every variant.
pub(crate) fn city(land: &str, seed: u64, days: f64) -> Sim {
    let path = std::path::PathBuf::from(format!("{}/{land}-{seed}-{}.sav", dir(), days as u64));
    let vp = map::world_for_viewport(1920, 1080);
    let focus = map::screen_to_tile(&vp, 960.0, 540.0);
    let cached = env("CACHE", 1) == 1;
    let mut s = match if cached { Sim::load(&path).ok() } else { None } {
        Some(s) => s,
        None => {
            let b = if land == "default" { None } else { Some(biome(land)) };
            let mut s = Sim::with_focus_in(seed, Pace::Month, vp.w, vp.h, focus, b);
            s.ending.world_days = 1e9;
            s.set_viewport(vp.origin.0, vp.origin.1, 1920, 1080);
            s.run_to(8.0 * 86400.0);
            s.plan_rail();
            s.run_to(days * 86400.0);
            s.plan_rail();
            while s.weekday() as i64 != 2 {
                s.run_to(s.time + 86400.0);
            }
            if cached {
                s.save(&path).unwrap();
            }
            s
        }
    };
    s.ending.world_days = 1e9;
    s.set_viewport(vp.origin.0, vp.origin.1, 1920, 1080);
    s.set_clock_hour(6.9);
    s
}

pub(crate) fn step(s: &mut Sim, dt: f64, adv: bool) {
    if adv {
        s.advance(dt);
    } else {
        s.time += dt;
    }
    s.traffic_step(dt);
    s.transport_step(dt);
}

fn key(v: &crate::traffic::Vehicle) -> u64 {
    v.started.to_bits() ^ ((v.from.0 as u64) << 40) ^ ((v.from.1 as u64) << 52) ^ ((v.variant as u64) << 3) ^ v.kind as u64
}

#[test]
#[ignore]
fn b273_signal_clock() {
    let adv = std::env::var("MODE").map_or(true, |m| m != "bare");
    let mut s = city(&env("LAND", "default".to_string()), env("SEED", 3), env("DAYS", 100.0));
    let lights: Vec<_> = s.streetworks.lights.iter().copied().collect();
    let dt = 1.0 / 30.0;
    let mut green = vec![[0u32; 2]; lights.len()];
    let n = 600 * 30;
    let mut jumps = 0;
    let mut last = s.motion_time();
    for k in 0..n {
        step(&mut s, dt, adv);
        if s.motion_time() - last > 1.0 {
            jumps += 1;
        }
        last = s.motion_time();
        // (the first minute is the stateless schedule's leftovers)
        if k < 60 * 30 {
            continue;
        }
        for (i, l) in lights.iter().enumerate() {
            if let Some(st) = s.traffic.signals.get(l) {
                if s.motion_time() >= st.start {
                    green[i][st.axis as usize] += 1;
                }
            }
        }
    }
    let m = (n - 60 * 30) as f32;
    eprintln!("adv {adv}: {} lights, {jumps} clock jumps > 1 s in {} s", lights.len(), n / 30);
    for (l, g) in lights.iter().zip(&green) {
        eprintln!("  light {l:?}: green ew {:.0}% ns {:.0}%", 100.0 * g[0] as f32 / m, 100.0 * g[1] as f32 / m);
    }
}

/// One line per case: SEEDS=1,2 LANDS=temperate,desert DAYSL=20,45 SECS=600.
#[test]
#[ignore]
fn b273_matrix() {
    let adv = std::env::var("MODE").map_or(true, |m| m != "bare");
    let dt = 1.0 / env("HZ", 30.0f64);
    let secs: usize = env("SECS", 1200);
    let list = |k: &str, d: &str| -> Vec<String> { std::env::var(k).unwrap_or(d.into()).split(',').map(|x| x.to_string()).collect() };
    let mut cases: Vec<(String, u64, f64, Option<String>)> = Vec::new();
    if let Ok(p) = std::env::var("SAVES") {
        for f in p.split(',') {
            cases.push(("save".into(), 0, 0.0, Some(f.into())));
        }
    } else {
        for l in list("LANDS", "temperate") {
            for d in list("DAYSL", "100") {
                for sd in list("SEEDS", "3") {
                    cases.push((l.clone(), sd.parse().unwrap(), d.parse().unwrap(), None));
                }
            }
        }
    }
    let verbose = std::env::var("V").is_ok();
    // Two cases at a time (`--test-threads` does not split one test).
    let queue = std::sync::Mutex::new(cases.into_iter());
    let work = || loop {
        let Some(case) = queue.lock().unwrap().next() else { break };
        run_case(case, adv, dt, secs, verbose);
    };
    std::thread::scope(|sc| {
        for _ in 0..env("JOBS", 2usize) {
            sc.spawn(work);
        }
    });
}

fn run_case((land, seed, days, save): (String, u64, f64, Option<String>), adv: bool, dt: f64, secs: usize, verbose: bool) {
    {
        let mut s = match &save {
            Some(f) => Sim::load(std::path::Path::new(f)).unwrap(),
            None => city(&land, seed, days),
        };
        // (NUDGE: a hair later, so a chaotic town takes another course.)
        let nudge: f64 = env("NUDGE", 0.0);
        if nudge > 0.0 {
            s.time += nudge * 0.01;
            s.traffic_step(nudge * 0.01);
        }
        let audit = std::env::var("AUDIT").is_ok();
        let hour = s.hod();
        let arrived0 = s.traffic.arrived;
        let hz = (1.0 / dt).round() as usize;
        // per-minute mean speed
        let (mut vs, mut vn) = (0.0f64, 0u64);
        let mut run0 = 0usize; // consecutive minutes under 0.05
        let mut worst0 = 0usize;
        let mut mins: Vec<f32> = Vec::new();
        let mut maxv = 0;
        let mut still: BTreeMap<u64, (f32, String)> = BTreeMap::new();
        let mut longest = (0.0f32, String::new());
        let mut over: BTreeMap<u64, (f32, String)> = BTreeMap::new();
        let t0 = std::time::Instant::now();
        let mut rep = crate::collide::OverlapReport::default();
        let mut hist: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut ev = crate::b273_events::Events::new();
        let (mut reds, mut old_reds, mut red_notes, mut trams_hit) = (0u32, 0u32, Vec::new(), std::collections::BTreeSet::new());
        let mut last: BTreeMap<u64, (i32, i32)> = BTreeMap::new();
        for k in 0..secs * hz {
            // Who sees red now, with its nose still short of the light.
            let mut facing: Vec<(u64, (i32, i32), bool, String)> = Vec::new();
            if audit {
                for v in s.traffic.vehicles.iter().filter(|v| !v.wreck && !v.siren_on() && v.vel > 0.05 && !v.jn.booked) {
                    let n = v.travelled + v.kind.length() * 0.5;
                    let t = v.tile_at(n + 0.12);
                    if t != v.tile_at(n - 0.02) && s.streetworks.lights.contains(&t) && s.light_sees_red(t, v, n + 0.12) {
                        // Red against its axis for over two seconds (no driver
                        // could still have been unable to stop)?
                        let axis = if v.dir_at(v.travelled).0.abs() > 0.5 { 0 } else { 1 };
                        let now = if std::env::var("SIG").is_ok_and(|x| x == "step") { s.motion_time() } else { s.motion_smooth() };
                        let old = s.traffic.signals.get(&t).is_some_and(|q| q.axis != axis && now - q.start > 1.0);
                        facing.push((key(v), t, old, crate::b273_events::before(v)));
                    }
                }
            }
            let ptrace = std::env::var("PTRACE").is_ok();
            if ptrace {
                crate::junction::JTRACE_ON.with(|o| o.set(true));
                crate::junction::JTRACE.with(|t| t.borrow_mut().clear());
            }
            step(&mut s, dt, adv);
            if ptrace {
                let tr: Vec<(usize, String)> = crate::junction::JTRACE.with(|t| t.borrow().clone());
                for (_, l) in tr {
                    let (id, rest) = l.split_once(' ').unwrap_or(("", ""));
                    if rest.starts_with("pair") {
                        continue;
                    }
                    let h = hist.entry(id.to_string()).or_default();
                    // (one line per kind of decision: its numbers change each step)
                    let w = |x: &str| x.split(" gap").next().unwrap_or("").split(" cell").next().unwrap_or("").to_string();
                    if h.last().is_some_and(|p| w(p.split_once(' ').map_or("", |q| q.1)) == w(rest)) {
                        h.pop();
                    }
                    h.push(format!("t+{:.2} {rest}", k as f64 * dt));
                    if h.len() > 24 {
                        h.remove(0);
                    }
                }
            }
            if audit {
                last.clear();
                for v in &s.traffic.vehicles {
                    last.insert(key(v), v.tile_at(v.travelled + v.kind.length() * 0.5 - 0.02));
                }
                for (id, t, old, bf) in &facing {
                    if last.get(id) == Some(t) {
                        if let Some(v) = s.traffic.vehicles.iter().find(|v| key(v) == *id) {
                            ev.red(&s, v, *t, k as f64 / hz as f64, bf);
                        }
                        reds += 1;
                        old_reds += *old as u32;
                        if red_notes.len() < 4 {
                            red_notes.push(format!("t+{} light {t:?}", k / hz));
                        }
                    }
                }
                if k % (hz / 2).max(1) == 0 {
                    s.check_overlaps(&[], &mut rep);
                    ev.sample(&s, k as f64 / hz as f64);
                    for (a, b) in std::mem::take(&mut ev.fresh) {
                        if !ptrace {
                            continue;
                        }
                        for x in [a, b] {
                            let v = &s.traffic.vehicles[x];
                            let id = format!("@{:x}", crate::junction::trace_key(v));
                            eprintln!("PT t+{:.1} #{x} {} route {:?} pass {:?}", k as f64 * dt, crate::b273_events::say(v), v.route, v.jn.pass.as_ref().map(|p| (p.enter, p.exit, p.tiles.clone())));
                            for l in hist.get(&id).into_iter().flatten() {
                                eprintln!("   {l}");
                            }
                        }
                    }
                    let tb = s.tram_bodies();
                    for v in s.traffic.vehicles.iter().filter(|v| !v.wreck) {
                        let f = v.footprint();
                        for b in &tb {
                            let d = (f.x1.min(b.x1) - f.x0.max(b.x0)).min(f.y1.min(b.y1) - f.y0.max(b.y0));
                            if d > 0.12 {
                                trams_hit.insert(key(v));
                            }
                        }
                    }
                }
            }
            // FINE=1460,1466 DUMPBOX=..: the passages of everybody in the box, every step between.
            if let Some((f0, f1)) = std::env::var("FINE").ok().and_then(|x| x.split_once(',').map(|(a, b)| (a.parse::<usize>().unwrap(), b.parse::<usize>().unwrap()))) {
                if k / hz >= f0 && k / hz < f1 {
                    let b: Vec<f32> = std::env::var("DUMPBOX").unwrap().split(',').map(|x| x.parse().unwrap()).collect();
                    for v in &s.traffic.vehicles {
                        let p = v.pose().0;
                        if p.0 >= b[0] && p.1 >= b[1] && p.0 <= b[2] && p.1 <= b[3] {
                            let q = |q: &Option<crate::junction::Passage>| q.as_ref().map(|q| (q.enter, q.exit, q.tiles.iter().map(|t| t.0).collect::<Vec<_>>()));
                            eprintln!("FINE t+{:.2} {} {} pass {:?} next {:?}", k as f32 / hz as f32, key(v) % 10000, crate::b273_events::say(v), q(&v.jn.pass), q(&v.jn.next));
                        }
                    }
                }
            }
            // DUMPAT=1400,1450 DUMPBOX=78,58,96,68: everybody in the box then.
            if k % hz == 0 && std::env::var("DUMPAT").is_ok_and(|x| x.split(',').any(|q| q.parse::<usize>().is_ok_and(|q| q == k / hz))) {
                let b: Vec<f32> = std::env::var("DUMPBOX").unwrap().split(',').map(|x| x.parse().unwrap()).collect();
                for v in &s.traffic.vehicles {
                    let p = v.pose().0;
                    if p.0 >= b[0] && p.1 >= b[1] && p.0 <= b[2] && p.1 <= b[3] {
                        eprintln!("DUMP t+{} #{} {} blk {} ldr {} {}", k / hz, s.traffic.vehicles.iter().position(|w| std::ptr::eq(w, v)).unwrap(), key(v) % 10000, v.jn.blocker as i16, v.jn.leader as i16, crate::b273_events::say(v));
                    }
                }
                for (n, m) in s.rail.movers.iter().enumerate() {
                    let ((x, y), d) = m.pose();
                    if x >= b[0] - 4.0 && y >= b[1] - 4.0 && x <= b[2] + 4.0 && y <= b[3] + 4.0 {
                        eprintln!("DUMP t+{} mover {n} {:?} ({x:.2},{y:.2}) dir {d:?} trav {:.2}/{:.2} speed {:.2} cars {}", k / hz, m.kind, m.travelled, m.route_len(), m.speed, m.cars);
                    }
                }
                for l in s.streetworks.lights.iter().filter(|l| l.0 as f32 >= b[0] && l.0 as f32 <= b[2] && l.1 as f32 >= b[1] && l.1 as f32 <= b[3]) {
                    eprintln!("DUMP t+{} light {l:?} {:?} preempted {} now {:.1}", k / hz, s.traffic.signals.get(l), s.traffic.em.preempted.contains(l), s.motion_smooth());
                }
            }
            maxv = maxv.max(s.traffic.vehicles.len());
            for v in &s.traffic.vehicles {
                if v.wreck || v.done_scene() {
                    continue;
                }
                vs += v.vel as f64;
                vn += 1;
                if v.held > 60.0 {
                    let h = v.held;
                    let e = still.entry(key(v)).or_insert((0.0, String::new()));
                    if h >= e.0 && k % hz == 0 {
                        e.0 = h;
                        e.1 = format!("{:?} at ({:.2},{:.2}) why {} deny {:?} blk {} t+{}s", v.kind, v.pose().0 .0, v.pose().0 .1, v.jn.why, v.jn.deny, v.jn.blocker, k / hz);
                    }
                    if h > longest.0 {
                        longest = (h, e.1.clone());
                    }
                    if h > 300.0 {
                        over.insert(key(v), e.clone());
                    }
                }
            }
            if (k + 1) % (60 * hz) == 0 {
                let m = if vn > 0 { vs / vn as f64 } else { 1.0 };
                mins.push(m as f32);
                if m < 0.05 { run0 += 1 } else { run0 = 0 }
                worst0 = worst0.max(run0);
                (vs, vn) = (0.0, 0);
                if s.traffic.vehicles.is_empty() {
                    still.clear();
                }
            }
        }
        let mean = mins.iter().sum::<f32>() / mins.len().max(1) as f32;
        let tag = save.as_deref().map(|f| f.rsplit('/').next().unwrap().to_string()).unwrap_or(format!("{land} seed {seed} day {days}"));
        eprintln!(
            "ROW {tag} | {hour:.1}h | {} lights | veh max {maxv} end {} | arrived {} | mean {mean:.2} | min<.05 run {worst0} | {} | longest {:.0} s | >60 s {} | >300 s {} | {:.0}s wall | {}",
            s.streetworks.lights.len(), s.traffic.vehicles.len(), s.traffic.arrived - arrived0,
            if worst0 >= 10 { "LOCK" } else { "ok" }, longest.0, still.len(), over.len(), t0.elapsed().as_secs_f32(), longest.1
        );
        if audit {
            eprintln!("   audit {tag}: vehicle pairs {} deep {} deepest {:.2} by motion same/opposite/cross {:?}; buildings {} props {} offroad {}; red runs {reds} (old {old_reds}) {red_notes:?}; trams touched by {}; forced {} crept {} sent away {} rerouted {}", rep.distinct_pairs, rep.deep_pairs, rep.deepest, rep.by_motion, rep.vehicle_building, rep.vehicle_prop, rep.vehicle_offroad, trams_hit.len(), s.traffic.forced, s.traffic.crept, s.traffic.sent_away, s.traffic.rerouted);
            ev.finish(secs as f64);
            for l in &ev.lines { eprintln!("      {tag} # {l}"); }
            for n in rep.examples.iter().take(env("EX", 0usize)) { eprintln!("      {n}"); }
        }
        if verbose {
            eprintln!("   mins {:?}", mins.iter().map(|m| (m * 100.0).round() / 100.0).collect::<Vec<_>>());
            for (_, e) in &over {
                eprintln!("   over300 {:.0} {}", e.0, e.1);
            }
        }
    }
}

/// How long do the rails run along a street, and which tiles of the tram line
/// do the cars turn off at without its being counted a box?
#[test]
#[ignore]
fn b273_rail_survey() {
    for land in std::env::var("LANDS").unwrap_or("temperate".into()).split(',') {
        for seed in std::env::var("SEEDS").unwrap_or("1".into()).split(',').map(|x| x.parse::<u64>().unwrap()) {
            for day in std::env::var("DAYSL").unwrap_or("100".into()).split(',').map(|x| x.parse::<f64>().unwrap()) {
                let mut s = city(land, seed, day);
                if std::env::var("V").is_ok() { for _ in 0..1200 { step(&mut s, 1.0 / 30.0, true); } }
                let rails: std::collections::BTreeSet<(i32, i32)> = s.level_crossings().into_iter().collect();
                let (mut run, mut cur, mut twin_run, mut tw) = (0, 0, 0, 0);
                let mut prev: Option<(i32, i32)> = None;
                for (i, &p) in s.rail.line.iter().enumerate() {
                    // along: the street runs on from this tile to the next one
                    cur = if rails.contains(&p) && prev.is_some_and(|q| rails.contains(&q)) { cur + 1 } else { 0 };
                    run = run.max(cur);
                    let t = s.twin_offset(i).filter(|t| s.rail.twin.contains(t) && rails.contains(t));
                    tw = if t.is_some() { tw + 1 } else { 0 };
                    twin_run = twin_run.max(tw);
                    prev = Some(p);
                }
                eprintln!("RAIL {land} {seed} {day}: line {} crossings {} longest along {} twin along {} trams {} tram line {}", s.rail.line.len(), rails.len(), run + 1, twin_run, s.rail.movers.iter().filter(|m| m.kind == crate::rail::MoverKind::Tram).count(), s.rail.tram_line.len());
                if std::env::var("V").is_ok() {
                    let t = &s.rail.tram_line;
                    let (x0, x1, y0, y1) = (t.iter().map(|p| p.0).min().unwrap_or(0) - 2, t.iter().map(|p| p.0).max().unwrap_or(0) + 2, t.iter().map(|p| p.1).min().unwrap_or(0) - 3, t.iter().map(|p| p.1).max().unwrap_or(0) + 3);
                    for y in y0..=y1 {
                        let row: String = (x0..=x1).map(|x| { let p = (x, y); if t.contains(&p) { if rails.contains(&p) { '+' } else if s.lane_count(p) > 2 { 'B' } else { 'T' } } else if s.rail.line.contains(&p) { if rails.contains(&p) { 'X' } else { 'l' } } else if s.map.in_bounds(x, y) && s.map.at(x, y).kind.is_lane() { '#' } else { '.' } }).collect();
                        eprintln!("  y{y:3} x{x0} {row}");
                    }
                }
            }
        }
    }
}


/// Which state does a save lose? The same city freshly grown and loaded back:
/// what differs at once, and the first second the traffic differs.
#[test]
#[ignore]
fn b273_load_diff() {
    fn h(x: String) -> String {
        use std::hash::{Hash, Hasher};
        let mut s = std::collections::hash_map::DefaultHasher::new();
        x.hash(&mut s);
        format!("{:08x} ({} chars)", s.finish() as u32, x.len())
    }
    fn facts(s: &Sim) -> Vec<(&'static str, String)> {
        vec![
            ("time", format!("{}", s.time)),
            ("motion_lag", format!("{}", s.motion_lag)),
            ("clock_offset", format!("{}", s.clock_offset)),
            ("acc", format!("{}", s.acc)),
            ("last_dt", format!("{}", s.last_dt)),
            ("step_index", format!("{}", s.step_index)),
            ("next_decision", format!("{}", s.next_decision)),
            ("trip_cursor", format!("{}", s.trip_cursor)),
            ("routes", h(format!("{:?}", s.routes))),
            ("worn", h(format!("{:?}", s.worn))),
            ("land", h(format!("{:?}", s.land))),
            ("map", h((0..s.map.h).flat_map(|y| (0..s.map.w).map(move |x| (x, y))).map(|(x, y)| format!("{:?}", s.map.at(x, y))).collect())),
            ("lots", h(format!("{:?}", s.lots.iter().map(|l| (l.kind, l.x, l.y, l.w, l.h, l.finished())).collect::<Vec<_>>()))),
            ("lots full", h(format!("{:?}", s.lots))),
            ("fields", h(format!("{:?}", s.fields.len()))),
            ("wear", h(format!("{:?}", s.wear.len()))),
            ("snow", format!("{}", s.snow_cm)),
            ("wx", format!("{} {}", s.wx_kind, s.wx_at)),
            ("lights", h(format!("{:?}", s.streetworks.lights))),
            ("rail line", h(format!("{:?} {:?} {:?}", s.rail.line, s.rail.twin, s.rail.tram_line))),
            ("movers", h(format!("{:?}", s.rail.movers.iter().map(|m| (m.kind, m.travelled, m.speed)).collect::<Vec<_>>()))),
            ("bus lines", h(format!("{:?}", s.rail.bus_lines))),
            ("stats", h(format!("{:?}", s.stats))),
            ("era", format!("{:?}", s.era())),
            ("highway", h(format!("{:?}", s.cars.highway))),
            ("vehicles", format!("{}", s.traffic.vehicles.len())),
            ("clock", format!("{}", s.traffic.clock)),
            ("arrived", format!("{}", s.traffic.arrived)),
            ("upgrade", format!("{} {}", s.upgrade_queue.len(), s.upgrade_due.len())),
            ("weekday", format!("{}", s.weekday() as i64)),
        ]
    }
    let (land, seed, day): (String, u64, f64) = (env("LAND", "desert".into()), env("SEED", 27), env("DAYS", 45.0));
    let mut a = city(&land, seed, day);
    let p = std::path::PathBuf::from(format!("{}/load-diff.sav", std::env::temp_dir().display()));
    a.save(&p).unwrap();
    let mut b = Sim::load(&p).unwrap();
    b.ending.world_days = 1e9;
    b.set_viewport(a.viewport.0, a.viewport.1, a.viewport.2, a.viewport.3);
    let diff = |a: &Sim, b: &Sim, w: &str| {
        for (x, y) in facts(a).into_iter().zip(facts(b)) {
            if x != y {
                eprintln!("DIFF {w} {}: grown {} loaded {}", x.0, x.1, y.1);
            }
        }
    };
    diff(&a, &b, "at once");
    for (x, y) in (0..a.map.h).flat_map(|y| (0..a.map.w).map(move |x| (x, y))) {
        let (p, q) = (format!("{:?}", a.map.at(x, y)), format!("{:?}", b.map.at(x, y)));
        if p != q {
            eprintln!("TILE ({x},{y}) grown {p} loaded {q} | loaded map == generated {} | lots {:?}", !a.overrides.contains_key(&(x, y)), a.lots.iter().filter(|l| l.covers(x, y)).map(|l| l.kind).collect::<Vec<_>>());
        }
    }
    eprintln!("STATS {:?} / {:?}", a.stats, b.stats);
    let dt = 1.0 / 30.0;
    let sig = |s: &Sim| s.traffic.vehicles.iter().map(|v| (v.kind as u8, v.route.clone(), (v.travelled * 1000.0) as i32)).collect::<Vec<_>>();
    let mut shown = false;
    for k in 0..env("SECS", 120usize) * 30 {
        step(&mut a, dt, true);
        step(&mut b, dt, true);
        if !shown && sig(&a) != sig(&b) {
            shown = true;
            eprintln!("FIRST traffic difference at t+{:.2}: {} / {} vehicles", k as f64 * dt, a.traffic.vehicles.len(), b.traffic.vehicles.len());
            for (x, y) in sig(&a).iter().zip(sig(&b).iter()).filter(|(x, y)| x != y).take(3) {
                eprintln!("   {x:?}\n   {y:?}");
            }
            diff(&a, &b, "then");
        }
    }
    diff(&a, &b, "end");
}

/// H281: a save loaded at an hour, run under the wallpaper's loop: how many
/// stand over a minute, and is the spawn gate ("more than a third stand")
/// shut? FILE, HOURS=12,15.5,18.5 (start), MINS=15; every EVERY s a line.
#[test]
#[ignore]
fn b273_gate() {
    let file = std::env::var("FILE").unwrap();
    let dt = 1.0 / 30.0;
    for h in std::env::var("HOURS").unwrap_or("12".into()).split(',').map(|x| x.parse::<f64>().unwrap()) {
        let mut s = Sim::load(std::path::Path::new(&file)).unwrap();
        s.ending.world_days = 1e9;
        s.set_clock_hour(h);
        let nudge: f64 = env("NUDGE", 0.0);
        s.time += nudge * 0.01;
        let (secs, every) = (env("MINS", 15usize) * 60, env("EVERY", 300usize));
        let (mut shut, mut run, mut longest, mut still_min) = (0usize, 0usize, 0usize, 0usize);
        let (arr0, sp0) = (s.traffic.arrived, s.traffic.spawned);
        eprintln!("GATE start {h}: {} vehicles, {} pending", s.traffic.vehicles.len(), s.traffic.pending.len());
        for k in 0..secs * 30 {
            step(&mut s, dt, true);
            if (k + 1) % 30 != 0 {
                continue;
            }
            let sec = (k + 1) / 30;
            let vs = &s.traffic.vehicles;
            // LOOK=18800,18810 DUMPBOX=60,64,72,72: everybody (wrecks too) and every mover in the box at these seconds.
            if std::env::var("LOOK").is_ok_and(|x| x.split(',').any(|q| q.parse::<usize>().is_ok_and(|q| q == sec))) {
                let b: Vec<f32> = std::env::var("DUMPBOX").unwrap().split(',').map(|x| x.parse().unwrap()).collect();
                for (i, v) in vs.iter().enumerate() {
                    let p = v.pose().0;
                    if p.0 >= b[0] && p.1 >= b[1] && p.0 <= b[2] && p.1 <= b[3] {
                        eprintln!("LOOK t+{sec} {:.3}h #{i} blk {} ldr {} {}", s.hod(), v.jn.blocker as i16, v.jn.leader as i16, crate::b273_events::say(v));
                    }
                }
                for (i, v) in vs.iter().enumerate() {
                    let p = v.pose().0;
                    if std::env::var("BODIES").is_ok() && p.0 >= b[0] && p.1 >= b[1] && p.0 <= b[2] && p.1 <= b[3] {
                        eprintln!("LOOK t+{sec} body #{i} now {:?} to come {:?}", v.footprint(), [0.1f32, 0.2, 0.3, 0.5].map(|s| v.footprint_at(v.travelled + s, 0.0).0));
                    }
                }
                if std::env::var("BODIES").is_ok() {
                    for t in s.tram_bodies().iter().filter(|t| t.x1 >= b[0] && t.x0 <= b[2] && t.y1 >= b[1] && t.y0 <= b[3]) {
                        eprintln!("LOOK t+{sec} tram unit {t:?}");
                    }
                    for (n, m) in s.rail.movers.iter().enumerate() {
                        eprintln!("LOOK t+{sec} mover {n} {:?} head {:?} cars {} dwell {:.1}", m.kind, m.tram_pose_at(m.travelled), m.cars, m.dwell);
                    }
                }
                for (n, m) in s.rail.movers.iter().enumerate() {
                    let ((x, y), d) = m.pose();
                    if x >= b[0] - 4.0 && y >= b[1] - 4.0 && x <= b[2] + 4.0 && y <= b[3] + 4.0 {
                        eprintln!("LOOK t+{sec} mover {n} {:?} ({x:.2},{y:.2}) dir {d:?} trav {:.2}/{:.2} speed {:.2}", m.kind, m.travelled, m.route_len(), m.speed);
                    }
                }
            }
            let standing = vs.iter().filter(|v| v.held > 6.0 && !v.wreck && !v.scene).count();
            if standing * 3 > vs.len() + 2 {
                shut += 1;
                run += 1;
            } else {
                run = 0;
            }
            longest = longest.max(run);
            if sec % every == 0 {
                let min = vs.iter().filter(|v| v.held > 60.0 && !v.wreck && !v.scene).count();
                still_min = min;
                let mean = vs.iter().map(|v| v.vel).sum::<f32>() / vs.len().max(1) as f32;
                eprintln!("GATE {h} t+{sec} {:.2}h: vehicles {} standing>60s {min} >6s {standing} mean {mean:.2} gate {} shut for {run} s (total {shut}) arrived {} spawned {}", s.hod(), vs.len(), if run > 0 { "SHUT" } else { "open" }, s.traffic.arrived - arr0, s.traffic.spawned as i64 - sp0 as i64);
                if std::env::var("WHO").is_ok() {
                    let mut w: Vec<_> = vs.iter().enumerate().filter(|(_, v)| v.held > 60.0).collect();
                    w.sort_by(|a, b| b.1.held.total_cmp(&a.1.held));
                    for (i, v) in w.iter().take(env("TOP", 8)) {
                        eprintln!("   #{i} blk {} ldr {} {}", v.jn.blocker as i16, v.jn.leader as i16, crate::b273_events::say(v));
                    }
                }
            }
        }
        eprintln!("GATE END {h}: standing>60s {still_min} of {}; gate shut {shut} of {secs} s, longest {longest} s, at the end {}", s.traffic.vehicles.len(), if run > 0 { "SHUT" } else { "open" });
    }
}
