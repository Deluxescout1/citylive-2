//! B121: the economy on grown cities.

use crate::econ::*;
use crate::landmarks::LandmarkKind;
use crate::people::AgeGroup;
use crate::{LotKind, Sim};

fn grown(seed: u64, days: f64) -> Sim {
    let mut s = Sim::new(seed, crate::Pace::Month, 71, 71);
    s.ending.world_days = 1e9;
    s.run_to(days * 86400.0);
    s
}

fn day_of(s: &Sim) -> i32 {
    (s.time / 86400.0).floor() as i32
}

/// Run the daily books `n` times at a held mood, settling the job pool each day
/// (the people do not age: only the economy moves).
fn hold_mood(s: &mut Sim, mood: f32, n: i32) {
    let mut d = s.econ.day.max(day_of(s)) + 1;
    for _ in 0..n {
        s.civics.mood = mood;
        s.econ_day(d);
        s.sync_people();
        d += 1;
    }
}

#[test]
fn shop_revenue_follows_the_residents_shop_trips() {
    let mut a = grown(3, 30.0);
    let d = day_of(&a) + 1;
    let mut b = grown(3, 30.0);
    a.econ_day(d);
    let sa = a.economy_snapshot();
    // B120b's realistic street (errands a quarter of the day, strolls x0.25)
    // sends fewer people shopping than the plans did when this was written.
    assert!(sa.shop_trips > 50, "the plans send people shopping: {} trips", sa.shop_trips);
    assert!(sa.shop_revenue > 0 && sa.sales_tax > 0, "shops took {}", sa.shop_revenue);
    // The same city with nobody in work: fewer trips are made and less is
    // spent on each, so the shops take far less.
    for p in b.people.list.iter_mut() {
        if p.kind == AgeGroup::Adult {
            p.job = None;
            p.job_kind = crate::people::JobKind::None;
        }
    }
    b.econ_day(d);
    let sb = b.economy_snapshot();
    assert!(sb.laid_off_today == 0);
    assert!(sb.shop_trips_cut > sa.shop_trips_cut + 20, "the unemployed cut trips ({} against {})", sb.shop_trips_cut, sa.shop_trips_cut);
    assert!(sb.shop_revenue * 10 < sa.shop_revenue * 6, "and spends less: {} against {}", sb.shop_revenue, sa.shop_revenue);
    // With the shops shut nothing is taken.
    let mut c = grown(3, 30.0);
    for bz in c.econ.biz.iter_mut() {
        bz.closed = true;
    }
    c.econ_day(d);
    assert_eq!(c.economy_snapshot().shop_revenue, 0);
}

#[test]
fn losses_close_businesses_and_profits_expand_them() {
    let mut s = grown(3, 30.0);
    s.econ_day(day_of(&s) + 1);
    let open0: usize = s.econ.biz.iter().filter(|b| !b.closed).count();
    assert!(open0 > 8, "a city with businesses ({open0})");
    hold_mood(&mut s, -0.9, 45);
    let shut: usize = s.econ.biz.iter().filter(|b| b.closed).count();
    assert!(shut > 0, "a long slump closes some businesses");
    assert!(s.econ.closed_total as usize >= shut);
    // Not all of them in one stroke: the strong outlast the weak.
    assert!(shut < s.econ.biz.len(), "some still trade");
    let grown_before: usize = s.econ.biz.iter().filter(|b| b.grown > 0).count();
    hold_mood(&mut s, 0.9, 70);
    let reopened = s.econ.opened_total;
    assert!(reopened > 0, "a recovery lets new tenants in");
    let grown_after: usize = s.econ.biz.iter().filter(|b| b.grown > 0).count();
    assert!(grown_after > grown_before, "good years expand the businesses that profit ({grown_before} -> {grown_after})");
    // The offices' firms follow their business.
    for c in &s.civics.companies {
        let b = s.econ.biz_at(c.hq.0, c.hq.1).expect("a firm sits on a business");
        assert_eq!(c.closed, b.closed);
    }
}

#[test]
fn layoffs_go_back_to_the_job_pool() {
    let mut s = grown(3, 30.0);
    s.civics.mood = 0.3;
    s.people.slump = false;
    s.sync_people();
    s.econ_day(day_of(&s) + 1);
    let before = s.job_stats();
    // Shut every works and office by hand, as a slump would over weeks.
    let mut staff_at_closed = 0u32;
    for b in s.econ.biz.iter_mut() {
        b.closed = true;
        b.closed_day = 10_000;
    }
    s.people.slump = false;
    s.sync_people();
    let after = s.job_stats();
    assert!(after.employed < before.employed, "the closed businesses' staff are out of work ({} -> {})", before.employed, after.employed);
    assert!(after.unemployed > before.unemployed);
    let employers = s.employers();
    for p in s.people.list.iter().filter(|p| p.alive() && p.kind == AgeGroup::Adult) {
        if let Some(d) = p.job {
            if !employers.iter().any(|e| e.door == d) {
                staff_at_closed += 1;
            }
        }
    }
    assert_eq!(staff_at_closed, 0, "nobody keeps a job at a shut door");
    // And when they reopen the pool is drawn on again.
    for b in s.econ.biz.iter_mut() {
        b.closed = false;
    }
    s.civics.mood = 0.3;
    s.people.slump = false;
    s.sync_people();
    assert!(s.job_stats().employed > after.employed, "the reopened businesses hire from the pool");
}

#[test]
fn the_budget_holds_its_floor_and_services_run_through_a_200_day_slump() {
    let mut s = grown(3, 30.0);
    s.econ_day(day_of(&s) + 1);
    let staff = |s: &Sim| -> u32 {
        let st = s.job_stats();
        [crate::people::JobKind::Police, crate::people::JobKind::Firefighter, crate::people::JobKind::Medical, crate::people::JobKind::School]
            .iter()
            .map(|k| st.staff_by_kind[k.index()])
            .sum()
    };
    let services0 = staff(&s);
    let mut d = s.econ.day + 1;
    let mut min_t = i64::MAX;
    let mut deferred = false;
    for _ in 0..200 {
        s.civics.mood = -0.9;
        s.econ_day(d);
        s.sync_people();
        d += 1;
        assert!(s.econ.treasury >= s.econ.floor(), "treasury {} under the floor {}", s.econ.treasury, s.econ.floor());
        min_t = min_t.min(s.econ.treasury);
        deferred |= s.defers_services();
        let e = s.economy_snapshot();
        assert!(e.expense > 0, "the services still cost money every day of the slump");
    }
    assert!(deferred, "a deficit defers new services");
    assert!(min_t < 0, "the slump really did empty the treasury");
    assert!(staff(&s) >= services0, "police, fire, medical and school keep their staff ({} -> {})", services0, staff(&s));
}

#[test]
fn a_deficit_defers_new_services_and_road_works() {
    let services = |s: &Sim| {
        s.lots
            .iter()
            .filter(|l| {
                matches!(
                    l.kind,
                    LotKind::Landmark(
                        LandmarkKind::School
                            | LandmarkKind::Library
                            | LandmarkKind::FireStation
                            | LandmarkKind::PoliceStation
                            | LandmarkKind::Hospital
                            | LandmarkKind::Station
                            | LandmarkKind::PostOffice
                            | LandmarkKind::Courthouse
                    )
                )
            })
            .count()
    };
    let try_services = |deficit: bool| -> (usize, usize) {
        let mut s = grown(3, 40.0);
        s.ending.world_days = 1e9;
        // Take the town's services away so it wants them again.
        s.lots.retain(|l| !matches!(l.kind, LotKind::Landmark(LandmarkKind::School | LandmarkKind::Library | LandmarkKind::FireStation | LandmarkKind::PoliceStation | LandmarkKind::Hospital | LandmarkKind::PostOffice | LandmarkKind::Courthouse)));
        s.econ.defer = if deficit { 1 } else { 0 };
        let before = services(&s);
        for _ in 0..12 {
            s.step_index += 1;
            let _ = s.try_landmark();
        }
        (before, services(&s))
    };
    let (b0, a0) = try_services(false);
    let (b1, a1) = try_services(true);
    assert!(a0 > b0, "a normal city starts a service ({b0} -> {a0})");
    assert_eq!(a1, b1, "a city in deficit starts none ({b1} -> {a1})");
    // The treasury drives the flag: under water for good, services and road
    // works wait; and it clears again once the treasury recovers.
    let mut s = grown(3, 40.0);
    let d = s.econ.day + 1;
    s.econ.treasury = -10_000_000;
    s.econ_day(d);
    assert!(s.defers_services() && s.fleet_growth_factor() < 1.0);
    s.econ.treasury = 50_000;
    s.econ_day(d + 1);
    assert!(!s.defers_services());
}

#[test]
fn prices_drift_up_with_the_era() {
    let mut s = grown(3, 4.0);
    s.econ_day(day_of(&s) + 1);
    let early = s.econ.prices;
    let era0 = s.era();
    let mut d = s.econ.day;
    s.run_to(40.0 * 86400.0);
    for _ in 0..60 {
        d += 1;
        s.econ_day(d);
    }
    let late = s.econ.prices;
    assert!(s.era() > era0, "the city has changed era ({:?} -> {:?})", era0, s.era());
    assert!(late.wage > early.wage * 1.1 && late.goods > early.goods * 1.1 && late.rent > early.rent * 1.1 && late.fare > early.fare * 1.1,
        "prices rise with the era: {early:?} -> {late:?}");
}

#[test]
fn same_seed_same_economy() {
    let a = grown(5, 36.0);
    let b = grown(5, 36.0);
    assert_eq!(a.econ, b.econ);
    assert!(a.econ.day > 20);
    let c = grown(6, 36.0);
    assert_ne!(a.econ.biz, c.econ.biz);
}

#[test]
fn districts_diverge() {
    let mut s = grown(3, 40.0);
    hold_mood(&mut s, -0.6, 12);
    let ps: Vec<f32> = s.econ.hoods.iter().filter(|h| h.residents >= 6).map(|h| h.prosper).collect();
    assert!(ps.len() >= 3, "several districts have residents");
    let (lo, hi) = ps.iter().fold((f32::MAX, f32::MIN), |(l, h), &p| (l.min(p), h.max(p)));
    assert!(hi - lo > 0.25, "districts differ: {lo:.2} .. {hi:.2}");
}

#[test]
fn the_economy_saves_and_reloads_byte_identical() {
    let s = grown(3, 36.0);
    assert!(!s.econ.biz.is_empty() && !s.econ.hoods.is_empty());
    let dir = std::env::temp_dir().join("citylive-b121-save");
    let _ = std::fs::create_dir_all(&dir);
    let (p1, p2) = (dir.join("a.sav"), dir.join("b.sav"));
    s.save(&p1).expect("save");
    let r = Sim::load(&p1).expect("load");
    assert_eq!(r.econ, s.econ, "the economy comes back whole");
    r.save(&p2).expect("save again");
    let (a, b) = (std::fs::read(&p1).unwrap(), std::fs::read(&p2).unwrap());
    assert!(a == b, "a reloaded city saves to the same bytes ({} vs {})", a.len(), b.len());
    // An older save has no economy block and starts afresh on its first day.
    let mut o = Sim::load(&p1).unwrap();
    o.econ = Econ::default();
    let t = o.time + 2.0 * 86400.0;
    o.run_to(t);
    assert!(o.econ.day > 0 && !o.econ.biz.is_empty());
}

// ---- B121b: an economy you can see from across the room ----------------------------------

/// A finished mid-rise block somewhere in the city, forced (the 71x71 test city is
/// too small to grow one by itself).
fn with_block(seed: u64, days: f64) -> (Sim, usize) {
    let mut s = grown(seed, days);
    // (only one block in five has a shop unit: take the first house that gets one)
    for i in 0..s.lots.len() {
        if !s.lots[i].finished() || !matches!(s.lots[i].kind, LotKind::Townhouse | LotKind::House) {
            continue;
        }
        let (k, st) = (s.lots[i].kind, s.lots[i].storeys);
        s.lots[i].kind = LotKind::Apartment;
        s.lots[i].storeys = 6;
        if has_front(&s.lots[i]) {
            return (s, i);
        }
        s.lots[i].kind = k;
        s.lots[i].storeys = st;
    }
    panic!("no house could take a shop unit");
}

#[test]
fn the_look_of_a_business_follows_its_books() {
    let mut e = Econ::default();
    e.day = 100;
    let mut b = Biz {
        x: 4,
        y: 4,
        health: 0.5,
        closed: false,
        closed_day: 0,
        grown: 0,
        loss_days: 0,
        gain_days: 0,
        rev: 100,
        cost: 100,
        staff: 3,
        opened_day: 10,
        front: false,
    };
    assert_eq!(e.look_of(&b, true), 0);
    b.health = 0.9;
    b.rev = 130;
    assert_eq!(e.look_of(&b, true), 16, "a shop doing well shows awnings and planters");
    assert_eq!(e.look_of(&b, false), 0, "an office does not");
    b.closed = true;
    b.closed_day = 95;
    assert_eq!(e.look_of(&b, true), 12, "shut: boarded and to let");
    b.closed_day = 60;
    assert_eq!(e.look_of(&b, true), 14, "shut a long time: weeds and litter");
    b.closed = false;
    b.opened_day = 98;
    assert_eq!(e.look_of(&b, false), 15, "reopened two days ago: fresh sign");
    b.opened_day = 80;
    assert_ne!(e.look_of(&b, false), 15, "and not for ever");
}

#[test]
fn shut_lots_wear_the_stronger_art_and_the_epoch_notices() {
    let mut s = grown(3, 36.0);
    s.econ_day(day_of(&s) + 1);
    let i = s.lots.iter().position(|l| l.finished() && trade_of(l.kind).is_some()).expect("a business");
    let (x, y) = (s.lots[i].x, s.lots[i].y);
    let ep0 = s.civic_epoch();
    let day = s.econ.day;
    {
        let k = s.econ.biz.iter().position(|b| (b.x, b.y, b.front) == (x, y, false)).unwrap();
        s.econ.biz[k].closed = true;
        s.econ.biz[k].closed_day = day - 1;
    }
    assert_eq!(s.civic_ruin_of(i), 12);
    let ep1 = s.civic_epoch();
    assert_ne!(ep0, ep1);
    s.econ.day = day + 20;
    assert_eq!(s.civic_ruin_of(i), 14, "twenty days on, the lot has weeds");
    assert_ne!(s.civic_epoch(), ep1, "and the baked picture is redrawn");
}

#[test]
fn towers_and_blocks_get_a_ground_floor_shop_the_books_count() {
    let (mut s, i) = with_block(3, 30.0);
    let (x, y) = (s.lots[i].x, s.lots[i].y);
    let d = day_of(&s) + 1;
    s.econ_day(d);
    let f = s.econ.front_at(x, y).cloned().expect("the block has a shop unit");
    assert!(f.front && !f.closed);
    assert!(s.econ.biz_at(x, y).is_none(), "an apartment block has no firm of its own");
    assert!(f.rev > 0, "shop trips reach it: {}", f.rev);
    let snap = s.economy_snapshot();
    let shops_with = snap.open[0] + snap.shut[0];
    // The same city without the block's shop has one shop fewer in the books.
    let mut t = grown(3, 30.0);
    t.econ_day(d);
    assert_eq!(t.economy_snapshot().open[0] + t.economy_snapshot().shut[0] + 1, shops_with);
    // It is a named shop, the same name every time it is asked.
    assert_eq!(shop_name(s.seed, x, y, f.opened_day), shop_name(s.seed, x, y, f.opened_day));
    // Shut, it shows boarded at the foot of the block while the block above stays as it was.
    let k = s.econ.biz.iter().position(|b| b.front && (b.x, b.y) == (x, y)).unwrap();
    s.econ.biz[k].closed = true;
    s.econ.biz[k].closed_day = d;
    assert_eq!(s.civic_ruin_of(i), crate::civics::CODE_SHUT_FRONT);
    // The shop unit saves and reloads byte-identical.
    let dir = std::env::temp_dir().join("citylive-b121b-save");
    let _ = std::fs::create_dir_all(&dir);
    let (p1, p2) = (dir.join("a.sav"), dir.join("b.sav"));
    s.save(&p1).expect("save");
    let r = Sim::load(&p1).expect("load");
    assert_eq!(r.econ, s.econ);
    r.save(&p2).expect("save again");
    assert!(std::fs::read(&p1).unwrap() == std::fs::read(&p2).unwrap());
}

#[test]
fn growth_keeps_a_shop_while_the_district_needs_one() {
    let mut s = grown(3, 45.0);
    let i = s.lots.iter().position(|l| l.finished() && matches!(l.kind, LotKind::Shop | LotKind::Store)).expect("a shop");
    // With no other shop near, it is never built over.
    for j in 0..s.lots.len() {
        if j != i && matches!(s.lots[j].kind, LotKind::Shop | LotKind::Store) {
            s.lots[j].kind = LotKind::Townhouse;
        }
        // (a tower's or block's ground-floor shop is a shop too)
        if crate::econ::has_front(&s.lots[j]) {
            s.lots[j].kind = LotKind::Office;
        }
    }
    assert!(!s.can_spare_shop(i), "the last shop of its district stays");
    // Nor when the town has fewer shops than its residents want.
    s.lots[i].kind = LotKind::Shop;
    assert!(s.residents() / crate::forever::SHOP_RESIDENTS >= 1);
    assert!(!s.can_spare_shop(i));
}

#[test]
fn a_slump_lays_hands_off_over_days_not_in_one_stroke() {
    let mut s = grown(3, 40.0);
    s.econ_day(day_of(&s) + 1);
    s.sync_people();
    s.civics.shock = -1.0;
    s.civics.shock_left = 1e9;
    let mut prev = s.economy_snapshot().unemployment;
    let mut worst_step = 0f32;
    let mut peak = prev;
    for _ in 0..10 {
        let t = s.time + 86400.0;
        s.run_to(t);
        let u = s.economy_snapshot().unemployment;
        worst_step = worst_step.max(u - prev);
        peak = peak.max(u);
        prev = u;
    }
    assert!(worst_step < 0.15, "unemployment moved {:.0} points in one day", worst_step * 100.0);
    assert!(peak > 0.0, "but a slump does cost jobs: peak {peak}");
}

/// B242: the economy can read the real pump price without the sim having to
/// fetch anything or change a single behaviour.
#[test]
fn the_real_fuel_price_is_readable_and_real() {
    let s = real_fuel_prices();
    assert!(s.prices[0].is_finite() && s.prices[0] > 0.0, "regular {}", s.prices[0]);
    assert!(s.prices[1] > 0.0, "second grade {}", s.prices[1]);
    assert_eq!(s.date.len(), 10, "a dated figure, got '{}'", s.date);
    assert!(!s.currency.is_empty());
    assert!(!s.source.is_empty(), "the figure says where it came from");
}
