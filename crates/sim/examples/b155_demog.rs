//! B155: daily demography table. births, deaths, arrivals, departures, ages.
//!   b155_demog wide:SEED:GROW_DAYS RUN | city.sav RUN   (set CITYLIVE_WORLD_SCALE=real)
//! Prints one line per day (or every STEP days) and an age pyramid at PYR days.
use std::time::Instant;

fn main() {
    let arg = std::env::args().nth(1).expect("save or wide:SEED:DAYS");
    let run: f64 = std::env::args().nth(2).map(|s| s.parse().unwrap()).unwrap_or(100.0);
    let step: i32 = std::env::var("STEP").ok().and_then(|s| s.parse().ok()).unwrap_or(5);
    let pyr: Vec<i32> = std::env::var("PYR")
        .ok()
        .map(|s| s.split(',').filter_map(|x| x.parse().ok()).collect())
        .unwrap_or_else(|| vec![20, 40, 60, 80]);
    let mut s = if let Some(rest) = arg.strip_prefix("wide:") {
        let mut it = rest.split(':');
        let seed: u64 = it.next().unwrap().parse().unwrap();
        let days: f64 = it.next().unwrap().parse().unwrap();
        let (w, h) = (7040i32, 1440i32);
        let vp = map::world_for_viewport(w, h);
        let focus = map::screen_to_tile(&vp, w as f32 * 0.5, h as f32 * 0.5);
        let mut s = sim::Sim::with_focus_in(seed, sim::Pace::Month, vp.w, vp.h, focus, Some(map::Biome::Temperate));
        s.ending.world_days = 1e9;
        let (ox, oy) = (vp.origin.0, vp.origin.1 + (0.30 * h as f32) as i32);
        s.set_viewport(ox, oy, w, h);
        s.set_horizon((0.30 * h as f32) as i32, 160);
        s.run_to(8.0 * 86400.0);
        s.plan_rail();
        s.run_to(days * 86400.0);
        s.plan_rail();
        s
    } else {
        let mut s = sim::Sim::load(std::path::Path::new(&arg)).expect("load");
        s.ending.world_days = 1e9;
        s
    };
    let t0 = s.time;
    println!("start day {:.1}: living {} roster {}", t0 / 86400.0, s.people.living(), s.people.list.len());
    println!("day  living roster  born arr  died away  med_age kids adults elders  jobs% peak beds free");
    let mut last = s.people.tally;
    let (mut tb, mut ta, mut td, mut tw) = (0u64, 0u64, 0u64, 0u64);
    let mut peak = 0usize;
    let mut tot_us = 0f64;
    for d in 1..=(run as i32) {
        let t = Instant::now();
        s.run_to(t0 + d as f64 * 86400.0);
        tot_us += t.elapsed().as_secs_f64() * 1e6;
        let l = &s.people.list;
        let ty = s.people.tally;
        let (born, arr, dd, aa) = (ty[0] - last[0], ty[1] - last[1], ty[2] - last[2], ty[3] - last[3]);
        last = ty;
        tb += born; ta += arr; td += dd; tw += aa;
        let mut ages: Vec<u16> = l.iter().filter(|p| p.alive()).map(|p| p.age).collect();
        ages.sort();
        let living = ages.len();
        peak = peak.max(living);
        let med = ages.get(living / 2).copied().unwrap_or(0);
        let kids = ages.iter().filter(|&&a| a < 18).count();
        let eld = ages.iter().filter(|&&a| a >= 65).count();
        let js = s.job_stats();
        if d % step == 0 || d == 1 {
            println!(
                "{:3} {:6} {:6} {:5} {:4} {:5} {:4} {:7} {:5} {:5} {:5} {:6.0} {:5} {:5} {:5}",
                d, living, l.len(), born, arr, dd, aa, med, kids, living - kids - eld, eld,
                100.0 * js.employed as f32 / (js.employed + js.unemployed).max(1) as f32, peak, s.residents(), js.free
            );
        }
        if std::env::var("KINDS").is_ok() && (d == 1 || d % 100 == 0) {
            let mut m: std::collections::BTreeMap<String, (u32, u32)> = Default::default();
            for lot in s.lots.iter() {
                let e = m.entry(format!("{:?}", lot.kind)).or_default();
                if lot.finished() { e.0 += 1 } else { e.1 += 1 }
            }
            println!("   day {d} lots (finished,unfinished): {:?}", m);
        }
        if pyr.contains(&d) {
            let lv = |i: u32| l.get(i as usize).map(|q| q.alive()).unwrap_or(false);
            let wives = l.iter().filter(|p| p.alive() && p.female() && (18..=43).contains(&p.age) && p.spouse.map(lv).unwrap_or(false)).count();
            let fem = l.iter().filter(|p| p.alive() && p.female() && (18..=43).contains(&p.age)).count();
            let single_f = l.iter().filter(|p| p.alive() && p.female() && (18..=45).contains(&p.age) && p.spouse.is_none()).count();
            let single_m = l.iter().filter(|p| p.alive() && !p.female() && (18..=45).contains(&p.age) && p.spouse.is_none()).count();
            println!("   day {d}: women 18-43 {fem} (married {wives}); singles 18-45 f {single_f} m {single_m}");
            let mut b = [0usize; 10];
            for a in &ages { b[(*a as usize / 10).min(9)] += 1; }
            println!("   pyramid day {d}: {:?} (per decade 0-9..90+)", b);
        }
    }
    println!("weddings {}", s.people.tally[4]);
    println!("totals: born {tb} arrived {ta} died {td} left {tw}; mean wall per sim day {:.0} us", tot_us / run);
}
