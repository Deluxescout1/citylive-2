//! B121: the economy's daily table on a saved city or a grown one.
//!   cargo run --release -p sim --example b121_econ -- city.sav 120
//!   cargo run --release -p sim --example b121_econ -- grow:SEED:DAYS 120
use std::time::Instant;

fn main() {
    let arg = std::env::args().nth(1).expect("a save, or grow:SEED:DAYS");
    let run: f64 = std::env::args().nth(2).map(|s| s.parse().unwrap()).unwrap_or(120.0);
    let mut s = if let Some(rest) = arg.strip_prefix("wide:") {
        // A city grown the way the wallpaper grows it (the 7040x1440 desktop world).
        let mut it = rest.split(':');
        let seed: u64 = it.next().unwrap().parse().unwrap();
        let days: f64 = it.next().unwrap().parse().unwrap();
        let (w, h) = (7040i32, 1440i32);
        let vp = map::world_for_viewport(w, h);
        let focus = map::screen_to_tile(&vp, w as f32 * 0.5, h as f32 * 0.5);
        let mut s = sim::Sim::with_focus_in(seed, sim::Pace::Month, vp.w, vp.h, focus, if std::env::var("B121_NOBIOME").is_ok() { None } else { Some(map::Biome::Temperate) });
        s.ending.world_days = 1e9;
        let (ox, oy) = (vp.origin.0, vp.origin.1 + (0.30 * h as f32) as i32);
        s.set_viewport(ox, oy, w, h);
        s.set_horizon((0.30 * h as f32) as i32, 160);
        s.run_to(8.0 * 86400.0);
        s.plan_rail();
        s.run_to(days * 86400.0);
        s.plan_rail();
        s
    } else if let Some(rest) = arg.strip_prefix("grow:") {
        let mut it = rest.split(':');
        let seed: u64 = it.next().unwrap().parse().unwrap();
        let days: f64 = it.next().unwrap().parse().unwrap();
        let mut s = sim::Sim::new(seed, sim::Pace::Month, 71, 71);
        s.ending.world_days = 1e9;
        s.run_to(days * 86400.0);
        s
    } else {
        let mut s = sim::Sim::load(std::path::Path::new(&arg)).expect("load");
        s.ending.world_days = 1e9;
        s
    };
    println!("city: {} residents, {} living, {} lots, day {:.1}", s.residents(), s.people.living(), s.lots.len(), s.time / 86400.0);
    println!("day  mood  treasury   revenue  expense  (inc/sales/prop/fare)  shops o/s  offs o/s  works o/s  opn cls laid exp  unemp% medrent  defer trips  fronts o/s  main-shops o/s");
    // Optional: DAY=path,DAY=path (days after the start) to write saves at.
    let snaps: Vec<(i32, String)> = std::env::args().nth(3).map(|a| a.split(',').filter_map(|p| p.split_once('=')).map(|(d, p)| (d.parse().unwrap(), p.to_string())).collect()).unwrap_or_default();
    // B121_SHOCK=-1 holds the business cycle down (a long slump) from the start; +1 holds a boom.
    let hold: Option<f32> = std::env::var("B121_SHOCK").ok().and_then(|v| v.parse().ok());
    if let Some(v) = hold {
        s.civics.shock = v;
        s.civics.shock_left = 1e9;
    }
    for (sd, sp) in &snaps {
        if *sd == 0 {
            s.save(std::path::Path::new(sp)).expect("save");
            eprintln!("saved {sp} at the start");
        }
    }
    let t0 = s.time;
    let mut econ_us: Vec<u64> = Vec::new();
    let mut worst_us = 0f64;
    let mut total_us = 0f64;
    for d in 1..=(run as i32) {
        let t = Instant::now();
        s.run_to(t0 + d as f64 * 86400.0);
        let us = t.elapsed().as_secs_f64() * 1e6;
        total_us += us;
        worst_us = worst_us.max(us);
        for (sd, sp) in &snaps {
            if *sd == d {
                s.save(std::path::Path::new(sp)).expect("save");
                eprintln!("saved {sp} at day {d}");
            }
        }
        let e = s.economy_snapshot();
        econ_us.push(s.econ_last_us);
        if d % 20 == 1 {
            println!("   lines: police {} fire {} medical {} transit {} schools {} parks {} roads {} other {}; wages {} shop rev {} households {}", e.expense_lines[0], e.expense_lines[1], e.expense_lines[2], e.expense_lines[3], e.expense_lines[4], e.expense_lines[5], e.expense_lines[6], e.expense_lines[7], e.wages_paid, e.shop_revenue, e.households);
        }
        println!(
            "{:3} {:+.2} {:9} {:8} {:8}  ({:6}/{:5}/{:6}/{:4})  {:3}/{:<3}  {:3}/{:<3}  {:3}/{:<3}   {:2} {:2} {:3} {:2}  {:5.1} {:7.1}  {:3}   {:5}  {:3}/{:<3}  {:3}/{:<3}",
            e.day, s.civics.mood, e.treasury, e.revenue, e.expense, e.income_tax, e.sales_tax, e.property_tax, e.fares,
            e.open[0], e.shut[0], e.open[1], e.shut[1], e.open[2], e.shut[2],
            e.opened_today, e.closed_today, e.laid_off_today, e.expanded_today,
            e.unemployment * 100.0, e.median_rent, e.defer, e.shop_trips,
            s.econ.biz.iter().filter(|b| b.front && !b.closed).count(), s.econ.biz.iter().filter(|b| b.front && b.closed).count(),
            e.open[0] - s.econ.biz.iter().filter(|b| b.front && !b.closed).count() as i32, e.shut[0] - s.econ.biz.iter().filter(|b| b.front && b.closed).count() as i32
        );
    }
    println!("sim wall per day: mean {:.0} us, worst {:.0} us (whole day of steps)", total_us / run, worst_us);
    econ_us.sort();
    println!("econ_day us: median {} p95 {} max {}", econ_us[econ_us.len() / 2], econ_us[econ_us.len() * 95 / 100], econ_us[econ_us.len() - 1]);
    let e = s.economy_snapshot();
    println!("prices {:?}; bailed {}; opened {} closed {}", e.prices, e.bailed_total, e.opened_total, e.closed_total);
}
