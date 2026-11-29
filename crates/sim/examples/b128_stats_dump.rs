//! B128: the stats page's data on a saved city or a grown one — the same
//! snapshot the settings app renders, printed as lines, plus (with `--save`)
//! the file the settings window reads for the screenshot rig.
//!   cargo run --release -p sim --example b128_stats_dump -- city.sav
//!   cargo run --release -p sim --example b128_stats_dump -- grow:SEED:DAYS [--save out.sav]
//!   cargo run --release -p sim --example b128_stats_dump -- wide:SEED:DAYS [--save out.sav]
use std::time::Instant;

/// Run transport and traffic in lockstep with the sim for `seconds` sim
/// seconds (the wallpaper does this every frame): the services plan, the
/// trains run, residents board, and the counter books fill the way a city
/// that is being watched fills them.
fn soak(s: &mut sim::Sim, seconds: f64) {
    let end = s.time + seconds;
    while s.time + 1e-9 < end {
        s.advance_with_real(0.0, 1.0);
        s.transport_step(1.0);
        s.traffic_step(1.0);
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let arg = args.next().expect("a save, or grow:SEED:DAYS, or wide:SEED:DAYS");
    let mut soak_secs: Option<f64> = None;
    let mut save_out: Option<String> = None;
    let rest: Vec<String> = args.collect();
    for (i, a) in rest.iter().enumerate() {
        if a == "--save" {
            save_out = rest.get(i + 1).cloned();
        } else if let Some(v) = a.strip_prefix("--save=") {
            save_out = Some(v.to_string());
        } else if a == "--soak" {
            soak_secs = rest.get(i + 1).and_then(|v| v.parse().ok());
        } else if let Some(v) = a.strip_prefix("--soak=") {
            soak_secs = v.parse().ok();
        }
    }
    let soak_secs = soak_secs.unwrap_or(2.0 * 86400.0);
    let mut s = if let Some(rest) = arg.strip_prefix("wide:") {
        // A city grown the way the wallpaper grows it (the 7040x1440 desktop world).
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
    if soak_secs > 0.0 {
        let t = Instant::now();
        soak(&mut s, soak_secs);
        eprintln!("soaked {:.1} days of transport+traffic in {:.1}s", soak_secs / 86400.0, t.elapsed().as_secs_f64());
    }
    let t1 = Instant::now();
    let st = s.stats_snapshot();
    let snap_us = t1.elapsed().as_micros();
    println!("city: {} residents, {} living, {} lots, day {:.1} (snapshot {} µs)", s.residents(), s.people.living(), s.lots.len(), s.time / 86400.0, snap_us);
    print_stats(&st);
    if let Some(out) = save_out {
        let t = Instant::now();
        s.save(std::path::Path::new(&out)).expect("save");
        eprintln!("saved {out} in {:.2}s; the settings rig can read it with --save {out}", t.elapsed().as_secs_f64());
    }
}

/// The page's numbers, one line each — the same fields the settings window
/// renders, so this is the parity printout for a city that has no window.
fn print_stats(st: &sim::city_stats::CityStats) {
    let pop = sim::format_people(sim::display_population(st.population));
    let res = sim::format_people(sim::display_population(st.residents));
    println!("{} · day {} · {} · {}", st.city_name, st.day, st.era_name, st.mood_word);
    println!("population: {pop} ({res} residents, {} households)", st.households.max(0),);
    println!(
        "ages: children {} · adults {} · elders {}",
        sim::display_population(st.children),
        sim::display_population(st.adults),
        sim::display_population(st.elders)
    );
    println!(
        "jobs: {} employed of {} working adults ({:.1}%) · {} seeking, {} unemployed, {} seats open · unemployment {:.1}%",
        sim::display_population(st.employed),
        sim::display_population(st.adults),
        if st.adults > 0 { 100.0 * st.employed as f32 / st.adults as f32 } else { 0.0 },
        sim::display_population(st.seeking),
        sim::display_population(st.seeking.saturating_sub(st.employed)),
        sim::display_population(st.job_free),
        st.unemployment * 100.0,
    );
    println!("employers:");
    for e in &st.employers {
        println!(
            "  - {} ({}) {} staff / {} seats",
            e.name,
            sim::city_stats::job_label(e.kind),
            sim::display_population(e.staff),
            sim::display_population(e.capacity)
        );
    }
    println!(
        "money: the page shows credits × 100 (D118 §7) — treasury {} · floor {} · defer {}",
        st.treasury, st.floor, st.defer
    );
    println!(
        "a day: revenue {} (income {} sales {} property {} fares {}) · expense {} (police {} fire {} medical {} transit {} schools {} parks {} roads {} other {})",
        st.revenue, st.income_tax, st.sales_tax, st.property_tax, st.fares,
        st.expense, st.expense_lines[0], st.expense_lines[1], st.expense_lines[2], st.expense_lines[3],
        st.expense_lines[4], st.expense_lines[5], st.expense_lines[6], st.expense_lines[7],
    );
    println!(
        "prices: rent {:.2} wage {:.2} goods {:.2} fare {:.2} · mood {:.2} ({})",
        st.prices.rent, st.prices.wage, st.prices.goods, st.prices.fare, st.mood, st.mood_word
    );
    println!(
        "services: fires {} (engine {} min, held {} h{}) · blackouts {}{} · crash scenes {} ({} today)",
        st.fires_total,
        st.fire_dispatch_minutes,
        st.fire_containment_hours,
        if st.fire_now { ", ONE BURNING NOW" } else { "" },
        st.blackouts_total,
        if st.blackout_now { " (ONE NOW)" } else { "" },
        st.crashes_total, st.crashes_today,
    );
    println!(
        "transit: {} train boardings ({} today, {} rush, {} visitors) · {} bus lines / {} stops · {} tram stops · {}{}",
        st.boardings_total, st.boardings_today, st.boardings_rush, st.visitors_total,
        st.bus_lines, st.bus_stops, st.tram_stops,
        st.station_tier.map_or("no station yet".to_string(), |t| format!("{t}")),
        if st.electrified { " · electric" } else { "" },
    );
    let sub = if st.subway_open {
        format!("subway open ({} stations)", st.subway_stations)
    } else if st.subway_stage > 0 {
        format!("subway works stage {}/4", st.subway_stage)
    } else {
        "no subway".to_string()
    };
    println!("{sub}");
    println!(
        "history: {} samples, day {} – day {}",
        st.history.len(),
        st.history.first().map_or(-1, |h| h.day),
        st.history.last().map_or(-1, |h| h.day)
    );
    for h in &st.history {
        println!("  day {:>3}  pop {:>5}  treasury {:>8}  mood {:+.2}", h.day, h.population, h.treasury, h.mood);
    }
}
