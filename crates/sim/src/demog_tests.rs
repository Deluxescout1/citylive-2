//! B155: the city lives on. A long-lived town keeps a stable, renewing
//! population: births need couples of age, newcomers need vacancies, the
//! roster stays the size of the town, and a collapsing save heals.

use crate::life::fertility;
use crate::people::*;
use crate::{Pace, Sim};

fn town(seed: u64, days: usize) -> (Sim, Vec<usize>) {
    // B302 r2: pinned to the pre-B302 ground (the legacy recipe does not mix
    // the land in). Seed 5 rolls a savanna, and the land mix moved its town.
    let recipe = map::WorldRecipe::legacy(map::Biome::pick(seed));
    let ground = map::try_generate_recipe(seed, 71, 71, &recipe, true).unwrap();
    let mut s = Sim::new_on(seed, Pace::Month, 71, 71, ground);
    s.ending.world_days = 1e9;
    let mut living = Vec::new();
    for d in 1..=days {
        s.run_to(d as f64 * 86400.0);
        living.push(s.people.living());
    }
    (s, living)
}

fn adult(age: u16, job: bool) -> Person {
    Person {
        first: 0,
        last: 0,
        age,
        kind: AgeGroup::Adult,
        home: Some((1, 1)),
        job: job.then_some((9, 9)),
        job_kind: if job { JobKind::Shop } else { JobKind::None },
        spouse: None,
        parent: None,
        tone: 0,
        jitter: 0,
        born: -(age as i32),
        life: Life::Alive,
    }
}

fn shop(capacity: u32) -> JobSlot {
    JobSlot { x: 9, y: 9, door: (9, 9), kind: JobKind::Shop, lot: 0, capacity, wage_band: 0 }
}

#[test]
fn a_long_lived_town_keeps_its_people() {
    for seed in [5u64, 7] {
        let (s, living) = town(seed, 160);
        // Day-to-day the small towns jitter by a tenth (a household leaves, a
        // slump slows the door), so judge the weekly mean.
        let week: Vec<usize> = living.windows(7).map(|w| w.iter().sum::<usize>() / 7).collect();
        let peak = *week.iter().max().unwrap();
        assert!(peak > 100, "seed {seed}: the town never grew ({peak})");
        // After the founding growth (day 40), never below 80% of the peak.
        let low = *week[40..].iter().min().unwrap();
        assert!(low * 100 >= peak * 80, "seed {seed}: fell to {low} of a peak {peak}");
        // Nothing fills the roster up with history.
        assert!(
            s.people.list.len() <= s.people.living() + s.people.living() / 2 + 700,
            "seed {seed}: roster {} for {} living",
            s.people.list.len(),
            s.people.living()
        );
    }
}

#[test]
fn the_age_pyramid_stays_within_bounds() {
    let (s, _) = town(5, 120);
    let ages: Vec<u16> = s.people.list.iter().filter(|p| p.alive()).map(|p| p.age).collect();
    let n = ages.len();
    let kids = ages.iter().filter(|&&a| a < 18).count();
    let elders = ages.iter().filter(|&&a| a >= 65).count();
    assert!(kids * 100 >= n * 8 && kids * 100 <= n * 40, "{kids} kids of {n}");
    assert!(elders * 100 >= n * 3 && elders * 100 <= n * 35, "{elders} elders of {n}");
    // No decade holds a third of the town: no cohort wave.
    let mut decade = [0usize; 10];
    for a in &ages {
        decade[(*a as usize / 10).min(9)] += 1;
    }
    assert!(*decade.iter().max().unwrap() * 100 <= n * 30, "decades {decade:?}");
}

#[test]
fn births_need_a_couple_of_age() {
    // No fertility outside 18..=43.
    assert_eq!(fertility(17), 0.0);
    assert_eq!(fertility(44), 0.0);
    assert!(fertility(27) > fertility(40));
    // A grown town, then every living wife is made either young (27) or past
    // childbearing (50) and every woman without a husband is made 27: two days
    // on, babies are born to young wives only.
    let (mut s, _) = town(7, 60);
    // The roster is compacted (B155) whenever its history passes a margin, and that
    // renumbers every id. The test follows its wives by id across two days, so drop
    // the history first: a fresh roster cannot reach the margin again in two days.
    // (B179: the merged town sat right on the margin at day 60 and compacted mid-test.)
    s.compact_people();
    let day = 60i32;
    let n0 = s.people.list.len();
    let set_age = |p: &mut Person, age: u16| {
        p.age = age;
        p.born = day - (age as f64 * LIFE_YEAR_DAYS) as i32;
    };
    let ids: Vec<usize> = (0..n0).collect();
    let mut cohort = std::collections::BTreeMap::new();
    for &i in &ids {
        let alive_sp = s.people.list[i].spouse.map(|sp| s.people.list.get(sp as usize).map(|q| q.alive()).unwrap_or(false)).unwrap_or(false);
        if s.people.list[i].alive() && s.people.list[i].female() {
            let kind = if alive_sp {
                if i % 2 == 0 { "old wife" } else { "young wife" }
            } else {
                "single"
            };
            let age = if kind == "old wife" { 50 } else { 27 };
            set_age(&mut s.people.list[i], age);
            s.people.list[i].kind = AgeGroup::Adult;
            cohort.insert(i as u32, kind);
        }
    }
    s.people.recount();
    for d in 61..=62 {
        s.run_to(d as f64 * 86400.0);
    }
    // Newborns of the people who were here (a newcomer's children are not).
    let mut by = std::collections::BTreeMap::new();
    for p in s.people.list.iter().skip(n0).filter(|p| p.born >= day) {
        if let Some(m) = p.parent {
            if let Some(kind) = cohort.get(&m) {
                *by.entry(*kind).or_insert(0u32) += 1;
            }
        }
    }
    assert!(by.get("young wife").copied().unwrap_or(0) >= 5, "{by:?}");
    assert_eq!(by.get("old wife").copied().unwrap_or(0), 0, "{by:?}");
}

#[test]
fn newcomers_need_vacancies() {
    let mut p = People::default();
    for _ in 0..200 {
        p.list.push(adult(30, true));
    }
    p.recount();
    let full = vec![shop(200)];
    // Every seat taken, nobody jobless: the base trickle only.
    let base = p.newcomer_allowance(&full, 400);
    assert!(base <= NEWCOMER_BASE + 2 + p.living() / 60, "{base}");
    // Plenty of open seats: the door is as wide as the pace allows.
    let open = vec![shop(400)];
    let wide = p.newcomer_allowance(&open, 400);
    assert!(wide >= base, "{wide} < {base}");
    // Many jobless and no seats: far fewer come.
    for _ in 0..120 {
        p.list.push(adult(30, false));
    }
    p.recount();
    let jobless = p.newcomer_allowance(&full, 400);
    assert!(jobless * 2 <= wide.max(8), "jobless {jobless} vs open {wide}");
    // A slump slows it too.
    let mut q = People::default();
    for _ in 0..200 {
        q.list.push(adult(30, true));
    }
    q.recount();
    let calm = q.newcomer_allowance(&open, 400);
    q.econ_slump = true;
    assert!(q.newcomer_allowance(&open, 400) < calm);
    // A town far below its homes always lets people in: it never empties.
    let empty = People::default();
    assert!(empty.newcomer_allowance(&full, 4000) >= NEWCOMER_BASE);
}

#[test]
fn the_same_seed_gives_the_same_population() {
    let (a, la) = town(7, 70);
    let (b, lb) = town(7, 70);
    assert_eq!(la, lb);
    assert_eq!(a.hash(), b.hash());
    assert_eq!(a.people.list, b.people.list);
}

#[test]
fn compaction_keeps_the_links_and_the_save_round_trips() {
    let (mut a, _) = town(5, 90);
    let before = a.people.living();
    let total = a.people.list.len();
    let dropped_before = a.people.history[0] as usize;
    a.compact_people();
    a.rebuild_people_derived();
    assert_eq!(a.people.living(), before);
    assert!(a.people.list.len() <= total);
    let n = a.people.list.len() as u32;
    for (i, p) in a.people.list.iter().enumerate() {
        for l in [p.spouse, p.parent].into_iter().flatten() {
            assert!(l < n, "dangling link {l} of {n}");
        }
        if p.alive() {
            if let Some(sp) = p.spouse {
                assert_eq!(a.people.list[sp as usize].spouse, Some(i as u32), "one-sided marriage");
            }
        }
    }
    let h = a.people.history;
    assert_eq!(h[0] as usize - dropped_before, total - a.people.list.len());
    let path = std::env::temp_dir().join("citylive-b155-a.save");
    a.save(&path).unwrap();
    let b = Sim::load(&path).unwrap();
    assert_eq!(b.people.history, h);
    assert_eq!(a.people.list, b.people.list);
    assert_eq!(a.people.last_day, b.people.last_day);
    let again = std::env::temp_dir().join("citylive-b155-b.save");
    b.save(&again).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), std::fs::read(&again).unwrap());
}

#[test]
fn a_collapsing_save_heals_over_a_few_days() {
    let (mut s, _) = town(5, 70);
    let peak = s.people.living();
    // Most of the town moves away at once (an old save from a collapse).
    for (i, p) in s.people.list.iter_mut().enumerate() {
        if p.alive() && i % 10 != 0 {
            p.life = Life::Away;
            p.job = None;
            p.job_kind = JobKind::None;
            p.spouse = None;
        }
    }
    s.people.recount();
    let low = s.people.living();
    assert!(low * 100 < peak * 20, "{low} of {peak}");
    let mut living = Vec::new();
    for d in 71..=78 {
        s.run_to(d as f64 * 86400.0);
        living.push(s.people.living());
    }
    // They move in over time (no pop on the first day), and it comes back.
    assert!(living[0] < peak * 60 / 100, "popped back at once: {} of {peak}", living[0]);
    assert!(*living.last().unwrap() * 100 >= peak * 70, "{living:?} of {peak}");
}


