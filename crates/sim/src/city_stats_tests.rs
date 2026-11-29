//! B128: the city statistics feed on grown cities — the parity of every
//! metric with the live sim, the D117 x100 rule, the 30-day history and the
//! reload.

use crate::city_stats::HISTORY_DAYS;
use crate::people::AgeGroup;
use crate::{Sim, display_population, format_people};

fn grown(seed: u64, days: f64) -> Sim {
    let mut s = Sim::new(seed, crate::Pace::Month, 71, 71);
    s.ending.world_days = 1e9;
    s.run_to(days * 86400.0);
    s
}

fn day_of(s: &Sim) -> i32 {
    (s.time / 86400.0).floor() as i32
}

/// Parity: every number the stats page shows is the sim's own figure, read
/// straight from the state a reader could also reach (the books, the roster,
/// the counters). One drift here is a page that lies.
#[test]
fn every_snapshot_metric_matches_the_live_sim() {
    for seed in [1u64, 2, 3, 4] {
        let s = grown(seed, 45.0);
        let st = s.stats_snapshot();
        let e = s.economy_snapshot();

        // --- demography ---------------------------------------------------
        assert_eq!(st.population, s.population(), "seed {seed}: census");
        assert_eq!(st.residents, s.residents(), "seed {seed}: homes");
        let mut children = 0u32;
        let mut adults = 0u32;
        let mut elders = 0u32;
        for p in s.people.list.iter().filter(|p| p.alive()) {
            match p.kind {
                AgeGroup::Child => children += 1,
                AgeGroup::Adult => adults += 1,
                AgeGroup::Elder => elders += 1,
            }
        }
        assert_eq!((st.children, st.adults, st.elders), (children, adults, elders), "seed {seed}: ages");
        // The age census is the living roster by construction, so the three
        // groups add up to everyone.
        assert_eq!(st.children + st.adults + st.elders, s.people.living() as u32, "seed {seed}: census");
        let js = {
            let (_h, jobs) = s.people_slots();
            s.people.job_stats(&jobs)
        };
        assert_eq!(st.employed, js.employed, "seed {seed}: employed");
        assert_eq!(st.seeking, js.seeking, "seed {seed}: seeking");
        assert_eq!(st.unemployment, js.unemployment_rate(), "seed {seed}: unemployment");
        assert_eq!(st.job_capacity, js.capacity, "seed {seed}: job capacity");
        assert_eq!(st.job_free, js.free, "seed {seed}: job free seats");

        // --- treasury: the books of the last day ---------------------------
        assert_eq!(st.treasury, s.econ.treasury, "seed {seed}: treasury");
        assert_eq!(st.floor, s.econ.floor(), "seed {seed}: floor");
        assert_eq!(st.defer, e.defer, "seed {seed}: defer");
        assert_eq!(st.income_tax, e.income_tax, "seed {seed}: income tax");
        assert_eq!(st.sales_tax, e.sales_tax, "seed {seed}: sales tax");
        assert_eq!(st.property_tax, e.property_tax, "seed {seed}: property tax");
        assert_eq!(st.fares, e.fares, "seed {seed}: fares");
        assert_eq!(st.revenue, e.revenue, "seed {seed}: revenue");
        assert_eq!(st.expense, e.expense, "seed {seed}: expense");
        assert_eq!(st.expense_lines, e.expense_lines, "seed {seed}: expense lines");
        assert_eq!(st.bailout_today, e.bailout_today, "seed {seed}: bailout");
        assert_eq!(st.wages_paid, e.wages_paid, "seed {seed}: wages");
        assert_eq!(st.shop_revenue, e.shop_revenue, "seed {seed}: shop revenue");
        assert_eq!(st.prices, e.prices, "seed {seed}: prices");
        assert_eq!(st.households, e.households, "seed {seed}: households");
        assert_eq!(st.median_income, e.median_income, "seed {seed}: median income");
        assert_eq!(st.median_rent, e.median_rent, "seed {seed}: median rent");
        assert_eq!(st.mood, s.civics.mood, "seed {seed}: mood");
        assert_eq!(st.mood_word, s.mood_word(), "seed {seed}: mood word");
        assert_eq!(st.employers.len() <= 8, true, "seed {seed}: employer list");

        // The largest employers' staff is a partition of the roster's jobs:
        // nobody is counted twice, and every name is non-empty.
        let mut staff_sum = 0u32;
        for (i, em) in st.employers.iter().enumerate() {
            assert!(!em.name.is_empty(), "seed {seed}: employer {i} nameless");
            assert!(em.staff > 0, "seed {seed}: employer {i} with no staff");
            assert!(em.capacity >= em.staff, "seed {seed}: employer {i} over capacity");
            staff_sum += em.staff;
            if i > 0 {
                assert!(st.employers[i - 1].staff >= em.staff, "seed {seed}: employers unsorted");
            }
        }
        assert!(staff_sum <= st.employed, "seed {seed}: employer staff exceeds the roster");

        // --- services --------------------------------------------------------
        assert_eq!(st.fires_total, s.civics.fires_seen as u32, "seed {seed}: fires");
        assert_eq!(st.fire_now, s.civics.fire.is_some(), "seed {seed}: fire now");
        let (dm, ch) = s.fire_standards();
        assert_eq!((st.fire_dispatch_minutes, st.fire_containment_hours), (dm, ch));
        assert_eq!(st.fire_dispatch_minutes, 10, "the engine standard is 10 minutes");
        assert_eq!(st.fire_containment_hours, 3, "the containment standard is 3 hours");
        assert_eq!(st.blackouts_total, s.civics.blackouts_seen as u32, "seed {seed}: blackouts");
        assert_eq!(st.blackout_now, s.civics.blackout.is_some(), "seed {seed}: blackout now");
        assert_eq!(st.crashes_total, s.traffic.crashed, "seed {seed}: crashes");
        assert_eq!(
            st.crashes_today,
            s.traffic.crashed.saturating_sub(s.stats_base.crashes),
            "seed {seed}: crashes today"
        );

        // --- transit -----------------------------------------------------------
        assert_eq!(st.boardings_total, s.rail.riders.stats.boarded, "seed {seed}: boardings");
        assert_eq!(
            st.boardings_today,
            s.rail.riders.stats.boarded.saturating_sub(s.stats_base.boardings),
            "seed {seed}: boardings today"
        );
        assert_eq!(st.boardings_rush, s.rail.riders.stats.rush_boarded, "seed {seed}: rush");
        assert_eq!(st.visitors_total, s.rail.riders.stats.visitors, "seed {seed}: visitors");
        assert_eq!(st.bus_lines, s.rail.bus_lines.len());
        assert_eq!(st.bus_stops, s.rail.bus_lines.iter().map(|b| b.stops.len()).sum::<usize>());
        assert_eq!(st.tram_stops, s.rail.tram_stops.len());
        let works = s.subway_works();
        assert_eq!(st.subway_open, works.map_or(false, |(k, _)| k >= 4), "seed {seed}: subway");
        assert_eq!(st.subway_stage, works.map_or(0, |(k, _)| k), "seed {seed}: subway stage");
        assert_eq!(
            st.subway_stations,
            s.rail.subway.as_ref().map_or(0, |s| s.stations.len()),
            "seed {seed}: subway stations"
        );
        assert_eq!(st.station_tier, s.rail.station_build.as_ref().map(|b| b.kind.name()));
        assert_eq!(st.electrified, s.rail.electrified);

        // --- history ---------------------------------------------------------
        assert!(st.history.len() <= HISTORY_DAYS, "seed {seed}: history cap");
        let st2 = s.stats_snapshot();
        assert_eq!(st, st2, "seed {seed}: the snapshot is deterministic");
    }
}

/// A grown city's history is the days it lived, oldest first, one sample a
/// day, and the 30-day caps hold.
#[test]
fn the_history_is_one_sample_a_day_and_capped() {
    let mut s = grown(3, 60.0);
    assert!(!s.stats_history.is_empty(), "65 days: there is a history");
    assert!(s.stats_history.len() <= HISTORY_DAYS, "the window caps");
    for w in s.stats_history.windows(2) {
        assert!(w[0].day < w[1].day, "days run in order, strictly rising");
        assert_eq!(w[1].day - w[0].day, 1, "one sample a day");
    }
    let last_day = (s.time / 86400.0).floor() as i32;
    let first = s.stats_history.first().unwrap().day;
    assert!(last_day - first < HISTORY_DAYS as i32, "the window covers the recent days only");
    assert_eq!(s.stats_history.last().unwrap().day, last_day, "the last day of the run is in the window");
    // A further day extends it and the window stays put.
    let d = day_of(&s) + 1;
    s.run_to(d as f64 * 86400.0 + 100.0);
    assert!(s.stats_history.len() <= HISTORY_DAYS, "still capped after growth");
    assert_eq!(s.stats_history.last().unwrap().day, day_of(&s), "the new day is sampled");
}

/// The history and the counters survive a save/load byte-identically, so the
/// page tells the same story after a restart.
#[test]
fn the_history_and_counters_survive_a_reload() {
    let dir = std::env::temp_dir().join("citylive-b128-stats");
    std::fs::create_dir_all(&dir).unwrap();
    let s = grown(5, 40.0);
    // One reload, mid-history.
    let p1 = dir.join("stats1.sav");
    let p2 = dir.join("stats2.sav");
    s.save(&p1).unwrap();
    let t = Sim::load(&p1).unwrap();
    t.save(&p2).unwrap();
    let x = std::fs::read(&p1).unwrap();
    let y = std::fs::read(&p2).unwrap();
    assert_eq!(x, y, "a reload keeps the stats block byte-identical");
    assert_eq!(t.stats_history.len(), s.stats_history.len(), "history survives");
    assert_eq!(t.stats_history, s.stats_history, "history survives exactly");
    assert_eq!(t.stats_base, s.stats_base, "the day bases survive");
    assert_eq!(t.rail.riders.stats.boarded, s.rail.riders.stats.boarded, "boardings survive");
    assert_eq!(t.traffic.crashed, s.traffic.crashed, "crashes survive");
    // The snapshot of the loaded city is the same page.
    let a = s.stats_snapshot();
    let b = t.stats_snapshot();
    assert_eq!(a, b, "the loaded city shows the same numbers");
}

/// A town younger than the daily civic step has no history yet (nothing to
/// chart), and the snapshot still holds together.
#[test]
fn a_young_town_is_a_coherent_page() {
    let s = Sim::new(9, crate::Pace::Month, 41, 41);
    let st = s.stats_snapshot();
    assert!(st.history.is_empty(), "nothing has been sampled yet");
    assert_eq!(st.population, s.population());
    assert_eq!(st.boardings_total, 0);
    assert_eq!(st.crashes_total, 0);
    assert!(st.employers.is_empty(), "no jobs yet");
}

/// D117: the page's people counts are ×100 and formatted through the sim's
/// own helpers — one place to change the scale.
#[test]
fn people_counts_show_at_the_d117_scale() {
    let s = grown(2, 45.0);
    let st = s.stats_snapshot();
    assert_eq!(format_people(display_population(st.population)), format_people(s.population() as u64 * 100));
    assert_eq!(display_population(st.residents), st.residents as u64 * 100);
    assert_eq!(display_population(0), 0);
    assert_eq!(format_people(78_400), "78,400");
    // The chart's day samples carry sim counts too, so a chart line and the
    // headline agree once the same helper is applied.
    if let Some(h) = st.history.last() {
        assert_eq!(format_people(display_population(h.population)), format_people(s.population() as u64 * 100));
    }
}

/// The "today" figures work across a reload mid-day: the bases ride in the
/// save, so a day's boardings and crashes keep counting over a restart.
#[test]
fn today_keeps_counting_across_a_reload() {
    let dir = std::env::temp_dir().join("citylive-b128-stats");
    std::fs::create_dir_all(&dir).unwrap();
    let mut s = grown(6, 41.0);
    // Ride to a new day so the bases are set, then reload the same instant.
    let d = day_of(&s) + 1;
    s.run_to(d as f64 * 86400.0);
    let base = s.stats_base;
    let p = dir.join("stats-today.sav");
    s.save(&p).unwrap();
    let t = Sim::load(&p).unwrap();
    assert_eq!(t.stats_base, base, "the bases ride in the save");
    // "Today" is a difference of the totals, so a restart mid-day keeps sums.
    assert_eq!(
        t.stats_snapshot().boardings_today,
        t.rail.riders.stats.boarded.saturating_sub(t.stats_base.boardings),
        "boardings today on the loaded city"
    );
    assert_eq!(
        t.stats_snapshot().crashes_today,
        t.traffic.crashed.saturating_sub(t.stats_base.crashes),
        "crashes today on the loaded city"
    );
    // The next day rolls the bases forward on the loaded city too.
    let d2 = day_of(&t) + 1;
    let mut t = t;
    t.run_to(d2 as f64 * 86400.0);
    let (rb, rc) = (t.rail.riders.stats.boarded, t.traffic.crashed);
    assert_eq!(t.stats_base.boardings, rb, "the base caught the totals at the roll-over");
    assert_eq!(t.stats_base.crashes, rc, "the base caught the totals at the roll-over");
}
