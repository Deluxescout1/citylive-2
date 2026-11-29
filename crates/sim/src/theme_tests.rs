//! B243: themed worlds in the sim (the theme byte, the name, the feed).

use crate::{Pace, Sim};
use map::Theme;

/// B256: for tests about an ordinary town written before the themes (B243) were
/// merged: about one seed in seven rolls a themed world (seed 7 a kingdom). The
/// realistic world, unless `CITYLIVE_TEST_THEME` says otherwise: a theme's name
/// for that theme, `roll` for whatever the seed rolls.
pub(crate) fn pin(s: &mut Sim) {
    let want = match std::env::var("CITYLIVE_TEST_THEME").as_deref() {
        Ok("roll") => return,
        Ok(n) => Theme::parse(n).expect("CITYLIVE_TEST_THEME"),
        Err(_) => Theme::None,
    };
    if s.theme != want {
        println!("PIN seed {} rolled {:?}, set {want:?}", s.seed, s.theme);
    }
    s.set_theme(want);
}

fn small(seed: u64) -> Sim {
    Sim::with_focus_in(seed, Pace::Month, 60, 60, (30.0, 30.0), Some(map::Biome::Temperate))
}

/// The first seed at or after `from` whose world rolls `want` on temperate land.
fn seed_for(want: Theme, from: u64) -> u64 {
    (from..from + 2000).find(|&s| Theme::roll(s, map::Biome::Temperate) == want).unwrap()
}

#[test]
fn a_new_world_takes_its_rolled_theme_and_name() {
    for want in [Theme::FantasyKingdom, Theme::NeonMegacity, Theme::None] {
        let seed = seed_for(want, 1);
        let s = small(seed);
        assert_eq!(s.theme, want, "seed {seed}");
        match want.city_name(seed) {
            Some(n) => {
                assert_eq!(s.city_name, n);
                assert!(
                    s.story_latest(50).iter().any(|l| l.text == want.kit().founding),
                    "seed {seed}: no founding line"
                );
            }
            None => assert_eq!(s.city_name, crate::story::city_name(seed, map::Biome::Temperate)),
        }
    }
}

#[test]
fn the_theme_survives_a_save_and_reload() {
    let dir = std::env::temp_dir().join("citylive-b243-theme");
    std::fs::create_dir_all(&dir).unwrap();
    for want in [Theme::FantasyKingdom, Theme::NeonMegacity, Theme::None] {
        let seed = seed_for(want, 40);
        let mut a = small(seed);
        a.run_to(3.0 * 86400.0);
        let p = dir.join(format!("t{seed}.sav"));
        a.save(&p).unwrap();
        let b = Sim::load(&p).unwrap();
        assert_eq!(b.theme, want);
        assert_eq!(b.city_name, a.city_name);
        let p2 = dir.join(format!("t{seed}b.sav"));
        b.save(&p2).unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), std::fs::read(&p2).unwrap(), "re-save differs");
    }
}

/// A save written before v35 has no theme byte: it loads as the realistic
/// world whatever its seed would roll today.
#[test]
fn an_older_save_stays_realistic() {
    let dir = std::env::temp_dir().join("citylive-b243-theme-old");
    std::fs::create_dir_all(&dir).unwrap();
    let seed = seed_for(Theme::FantasyKingdom, 300);
    let mut a = small(seed);
    a.set_theme(Theme::None);
    a.run_to(86400.0);
    let p = dir.join("old.sav");
    a.save(&p).unwrap();
    // Rewrite it as a v25 save: version 25 and no trailing theme byte.
    let mut bytes = std::fs::read(&p).unwrap();
    assert_eq!(bytes.pop(), Some(0));
    bytes[4..8].copy_from_slice(&25u32.to_le_bytes());
    crate::save::drop_recipe_block(&mut bytes); // v29's block: a v25 file has none
    std::fs::write(&p, &bytes).unwrap();
    let b = Sim::load(&p).unwrap();
    assert_eq!(b.theme, Theme::None);
    assert_eq!(b.city_name, a.city_name);
}

/// A themed world tells its own news about once a week, and only its own.
#[test]
fn themed_news_about_weekly() {
    let seed = seed_for(Theme::NeonMegacity, 7);
    let mut s = small(seed);
    s.run_to(29.0 * 86400.0);
    let ev = Theme::NeonMegacity.kit().events;
    let told = s.story_latest(10_000).iter().filter(|l| ev.contains(&l.text.as_str())).count();
    assert!((1..=10).contains(&told), "{told} themed lines in 4 weeks");
    let fantasy = Theme::FantasyKingdom.kit().events;
    assert!(!s.story_latest(10_000).iter().any(|l| fantasy.contains(&l.text.as_str())));
    // The realistic world tells none.
    let mut r = small(seed_for(Theme::None, 7));
    r.run_to(29.0 * 86400.0);
    assert!(!r.story_latest(10_000).iter().any(|l| ev.contains(&l.text.as_str())));
}

/// Round 2 (D212): a themed world's set pieces stand on ground the sim reserves
/// for them in the town's middle (and out in the country), they never move
/// once reserved, no lane runs through them, and the kingdom raises a town
/// wall once it is a town.
#[test]
fn the_sim_reserves_the_set_pieces_and_they_never_jump() {
    use map::theme::PropKind;
    for want in [Theme::FantasyKingdom, Theme::NeonMegacity] {
        let seed = seed_for(want, 11);
        let mut s = Sim::with_focus_in(seed, Pace::Month, 96, 96, (48.0, 48.0), Some(map::Biome::Temperate));
        assert_eq!(s.theme, want);
        s.run_to(8.0 * 86400.0);
        let sites = |s: &Sim| -> Vec<(PropKind, i32, i32)> {
            s.lots.iter().filter_map(|l| l.theme_piece().filter(|k| *k != PropKind::Wall).map(|k| (k, l.x, l.y))).collect()
        };
        let early = sites(&s);
        let town: Vec<PropKind> = want.kit().props.iter().filter(|p| p.0.in_town()).map(|p| p.0).collect();
        for k in &town {
            assert!(early.iter().any(|e| e.0 == *k), "{want:?} seed {seed}: no {k:?} by day 8: {early:?}");
        }
        s.run_to(36.0 * 86400.0);
        let late = sites(&s);
        for e in &early {
            assert!(late.contains(e), "{want:?}: {e:?} moved or vanished: {late:?}");
        }
        // In the middle: the town pieces are inside the built-up area.
        let homes: Vec<&crate::Lot> = s.lots.iter().filter(|l| l.occupants_now() > 0).collect();
        let (x0, y0) = (homes.iter().map(|l| l.x).min().unwrap(), homes.iter().map(|l| l.y).min().unwrap());
        let (x1, y1) = (homes.iter().map(|l| l.x + l.w).max().unwrap(), homes.iter().map(|l| l.y + l.h).max().unwrap());
        for (k, x, y) in late.iter().filter(|e| e.0.in_town()) {
            assert!(*x > x0 && *x < x1 && *y > y0 && *y < y1, "{want:?}: {k:?} at {x},{y} outside the town {x0},{y0}..{x1},{y1}");
        }
        // No lane through a piece.
        for l in s.lots.iter().filter(|l| l.theme_piece().is_some_and(|k| k != PropKind::Wall)) {
            for y in l.y..l.y + l.h {
                for x in l.x..l.x + l.w {
                    assert!(!s.map.at(x, y).kind.is_lane(), "{want:?}: a lane through {:?} at {x},{y}", l.theme_piece());
                }
            }
        }
        let walls = s.lots.iter().filter(|l| l.is_wall()).count();
        eprintln!(
            "{want:?} seed {seed}: era {:?}, pop {}, {} lots, sites {:?}, {walls} wall tiles, rings {:?}",
            s.era(),
            s.population(),
            s.lots.len(),
            late,
            s.wall_rings()
        );
        if want == Theme::FantasyKingdom && s.era() >= crate::Era::Town {
            assert!(walls > 20, "a town with no wall ({walls} tiles)");
        }
        if want == Theme::NeonMegacity {
            assert_eq!(walls, 0);
        }
    }
}

/// Round 2: the kingdom's market is worked in its hours (a keeper behind
/// each stall) and its shoppers come and go: none stands in one place for
/// more than a quarter of an hour; at night the square is empty.
#[test]
fn the_market_is_worked_and_its_shoppers_leave() {
    use map::theme::PropKind;
    let seed = seed_for(Theme::FantasyKingdom, 11);
    let mut s = Sim::with_focus_in(seed, Pace::Month, 96, 96, (48.0, 48.0), Some(map::Biome::Temperate));
    s.run_to(10.0 * 86400.0);
    let m = s.lots.iter().find(|l| l.theme_piece() == Some(PropKind::MarketStalls)).expect("a market").clone();
    let inside = |f: &crate::people::Figure| f.x >= m.x as f32 && f.x < (m.x + m.w) as f32 && f.y >= m.y as f32 && f.y < (m.y + m.h) as f32;
    let day0 = (s.time / 86400.0).floor() * 86400.0;
    let mut at: std::collections::HashMap<(i32, i32), u32> = Default::default();
    let mut seen = 0;
    for k in 0..40 {
        let t = day0 + 11.0 * 3600.0 + k as f64 * 60.0;
        let mut out = Vec::new();
        s.little_lives_into(11.0 + k as f64 / 60.0, t, &mut out);
        let here: Vec<_> = out.iter().filter(|f| inside(f)).collect();
        assert!(here.len() >= 2, "minute {k}: {} people at the market", here.len());
        seen = seen.max(here.len());
        for f in here.iter().filter(|f| f.pose == crate::people::Pose::Walk) {
            *at.entry(((f.x * 4.0) as i32, (f.y * 4.0) as i32)).or_default() += 1;
        }
    }
    assert!(at.values().all(|n| *n <= 15), "a shopper stood still for a quarter of an hour");
    let mut night = Vec::new();
    s.little_lives_into(23.0, day0 + 23.0 * 3600.0, &mut night);
    assert!(!night.iter().any(|f| inside(f)), "people at the market at night");
    eprintln!("market: up to {seen} people at 11:00");
}

// --- stage 3: the walled city and the adventure realm -----------------------

fn grown(want: Theme, from: u64, days: f64) -> Sim {
    let seed = seed_for(want, from);
    let mut s = Sim::with_focus_in(seed, Pace::Month, 96, 96, (48.0, 48.0), Some(map::Biome::Temperate));
    assert_eq!(s.theme, want, "seed {seed}");
    s.run_to(days * 86400.0);
    s
}

/// Stage 3: a walled city raises three concentric rings round its village
/// (each a run of wall tiles round the middle), walled fields in the outer
/// band, and tells the feed. Each ring's tiles are listed round it in order,
/// so most consecutive tiles are neighbours (the garrison walks those runs).
#[test]
fn a_walled_city_raises_three_rings_with_fields() {
    use map::theme::PropKind;
    let s = grown(Theme::WalledCity, 3, 8.0);
    let rings = s.ring_lots();
    assert_eq!(rings.len(), 3, "rings: {:?}", rings.iter().map(|r| r.len()).collect::<Vec<_>>());
    let mut prev = 0.0f32;
    let (cx, cy) = {
        let r = &rings[0];
        let xs: Vec<i32> = r.iter().map(|l| l.x).collect();
        let ys: Vec<i32> = r.iter().map(|l| l.y).collect();
        ((xs.iter().min().unwrap() + xs.iter().max().unwrap()) as f32 * 0.5, (ys.iter().min().unwrap() + ys.iter().max().unwrap()) as f32 * 0.5)
    };
    for (i, r) in rings.iter().enumerate() {
        assert!(r.len() > 20, "ring {i}: only {} tiles", r.len());
        let mean = r.iter().map(|l| ((l.x as f32 - cx).powi(2) + (l.y as f32 - cy).powi(2)).sqrt()).sum::<f32>() / r.len() as f32;
        assert!(mean > prev + 5.0, "ring {i} (mean radius {mean:.1}) is not outside ring {} ({prev:.1})", i.max(1) - 1);
        prev = mean;
        let joined = r.windows(2).filter(|w| (w[0].x - w[1].x).abs() + (w[0].y - w[1].y).abs() == 1).count();
        assert!(joined * 10 >= (r.len() - 1) * 7, "ring {i}: only {joined} of {} steps join", r.len() - 1);
        for l in r {
            assert!(!s.map.at(l.x, l.y).kind.is_lane(), "a lane on a wall tile at {},{}", l.x, l.y);
        }
    }
    let fields = s.lots.iter().filter(|l| l.theme_piece() == Some(PropKind::Fields)).count();
    assert!(fields >= 2, "{fields} walled fields");
    assert!(s.story_latest(400).iter().any(|l| l.text.starts_with("Three rings of wall")));
    // A kingdom never raises ring walls, nor a realistic world any site.
    let k = grown(Theme::FantasyKingdom, 3, 8.0);
    assert!(k.ring_lots().is_empty());
}

/// Stage 3: giants come to walled cities only, on days the seed picks (a
/// pure function of the day, so a reload shows the same visit), about one
/// day in nine; one walks from the plain to just outside the outer ring,
/// strikes it, and walks back; the feed tells both ends.
#[test]
fn giants_visit_walled_cities_and_go_away() {
    let mut s = grown(Theme::WalledCity, 3, 4.0);
    let visits: Vec<_> = (3..93).filter_map(|d| s.giant_visit(d)).collect();
    assert!((4..=20).contains(&visits.len()), "{} visits in 90 days", visits.len());
    for d in 3..93 {
        assert_eq!(s.giant_visit(d), s.giant_visit(d), "day {d} is not deterministic");
    }
    let v = visits[0];
    // The rings' middle (the inner ring's box centre, as the sim takes it).
    let rings = s.ring_lots();
    let inner = &rings[0];
    let cx = (inner.iter().map(|l| l.x).min().unwrap() + inner.iter().map(|l| l.x).max().unwrap()) as f32 * 0.5 + 0.5;
    let cy = (inner.iter().map(|l| l.y).min().unwrap() + inner.iter().map(|l| l.y).max().unwrap()) as f32 * 0.5 + 0.5;
    assert!(rings.last().unwrap().iter().any(|l| (l.x, l.y) == v.target), "the target is not on the outer ring");
    let r_outer = ((v.target.0 as f32 + 0.5 - cx).powi(2) + (v.target.1 as f32 + 0.5 - cy).powi(2)).sqrt();
    use crate::themelives::{GIANT_IN, GIANT_OUT, GIANT_STRIKE};
    assert!(s.giant_now(v.start - 60.0).is_none());
    let (at, _, prop) = s.giant_now(v.start + GIANT_IN + 100.0).expect("at the wall");
    assert!(matches!(prop, crate::people::Prop::GiantA | crate::people::Prop::GiantStrike));
    let d = ((at.0 - cx).powi(2) + (at.1 - cy).powi(2)).sqrt();
    assert!(d > r_outer + 1.0, "the giant is not outside the wall it strikes ({d:.1} vs {r_outer:.1})");
    assert!(s.giant_now(v.start + GIANT_IN + GIANT_STRIKE + GIANT_OUT + 60.0).is_none(), "the giant never leaves");
    // Strikes happen during the attack.
    let strikes = (0..60).filter(|k| matches!(s.giant_now(v.start + GIANT_IN + *k as f64), Some((_, _, crate::people::Prop::GiantStrike)))).count();
    assert!(strikes > 5, "{strikes} blows in a minute");
    // The feed's two lines.
    s.run_to(v.start + 2.5 * 3600.0);
    let lines = s.story_latest(400);
    assert!(lines.iter().any(|l| l.text.contains("giant") && (l.text.contains("toward") || l.text.contains("coming"))), "no sighting line");
    assert!(lines.iter().any(|l| l.text.contains("giant") && (l.text.contains("back") || l.text.contains("away"))), "no driven-off line");
    // No giant in any other theme.
    let k = grown(Theme::FantasyKingdom, 3, 4.0);
    assert!((0..200).all(|d| k.giant_visit(d).is_none()));
}

/// Stage 3: the garrison walks the wall walks (on wall tiles, lifted to the
/// walk's height, with pikes); fewer at night.
#[test]
fn the_garrison_patrols_the_walls() {
    use crate::people::Prop;
    let mut s = grown(Theme::WalledCity, 3, 9.0);
    let day0 = (s.time / 86400.0).floor() * 86400.0;
    let mut out = Vec::new();
    s.little_lives_into(11.0, day0 + 11.0 * 3600.0, &mut out);
    let pikes: Vec<_> = out.iter().filter(|f| f.prop == Prop::Pike).collect();
    assert!(pikes.len() >= 3, "{} sentries by day", pikes.len());
    for f in &pikes {
        assert!(f.lift > 20, "a sentry on the ground (lift {})", f.lift);
        let (x, y) = (f.x.floor() as i32, f.y.floor() as i32);
        assert!(s.lots.iter().any(|l| l.is_wall() && l.covers(x, y)), "a sentry off the wall at {x},{y}");
    }
    let mut night = Vec::new();
    s.little_lives_into(23.0, day0 + 23.0 * 3600.0, &mut night);
    let n = night.iter().filter(|f| f.prop == Prop::Pike).count();
    assert!(n >= 1 && n < pikes.len(), "{n} sentries at night vs {} by day", pikes.len());
    s.run_to(day0 + 86400.0);
}

/// Stage 3: the adventure realm reserves its bank hall, smithy, wizard's
/// tower and training fields; the field has hens and critters inside its
/// fence, adventurers sparring with swords and staves by day, now and then a
/// level-up sparkle, and no hens at night.
#[test]
fn the_realm_has_its_pieces_and_its_training_field_is_busy() {
    use crate::people::{Pose, Prop};
    use map::theme::PropKind;
    let s = grown(Theme::AdventureRealm, 3, 9.0);
    for k in [PropKind::BankHall, PropKind::Smithy, PropKind::WizardTower, PropKind::TrainingField, PropKind::MarketStalls] {
        assert!(s.lots.iter().any(|l| l.theme_piece() == Some(k)), "no {k:?}");
    }
    assert!(s.ring_lots().is_empty() && !s.lots.iter().any(|l| l.is_wall()), "a realm with walls");
    let f = s.lots.iter().find(|l| l.theme_piece() == Some(PropKind::TrainingField)).unwrap().clone();
    let inside = |x: f32, y: f32| x >= f.x as f32 && x < (f.x + 3) as f32 && y >= f.y as f32 && y < (f.y + 3) as f32;
    let day0 = (s.time / 86400.0).floor() * 86400.0;
    let mut sparkles = 0;
    let mut moved = false;
    let mut last: Vec<(f32, f32)> = Vec::new();
    for k in 0..120 {
        let t = day0 + 11.0 * 3600.0 + k as f64;
        let mut out = Vec::new();
        s.little_lives_into(t / 3600.0 % 24.0, t, &mut out);
        let here: Vec<_> = out.iter().filter(|g| inside(g.x, g.y)).collect();
        let hens = here.iter().filter(|g| matches!(g.prop, Prop::Chicken | Prop::ChickenPeck)).count();
        let critters = here.iter().filter(|g| matches!(g.prop, Prop::CritterA | Prop::CritterB)).count();
        let fighters = here.iter().filter(|g| g.pose == Pose::Work && matches!(g.prop, Prop::Sword | Prop::Staff)).count();
        assert!(hens == 4 && critters == 2, "second {k}: {hens} hens, {critters} critters");
        assert!(fighters >= 2, "second {k}: {fighters} adventurers");
        sparkles += here.iter().filter(|g| g.prop == Prop::Sparkle).count();
        let now: Vec<(f32, f32)> = here.iter().filter(|g| g.pose == Pose::Object).map(|g| (g.x, g.y)).collect();
        if !last.is_empty() && now != last {
            moved = true;
        }
        last = now;
    }
    assert!(sparkles > 0, "no level-up in two minutes");
    assert!(moved, "the creatures never move");
    let mut night = Vec::new();
    s.little_lives_into(23.0, day0 + 23.0 * 3600.0, &mut night);
    assert!(!night.iter().any(|g| inside(g.x, g.y) && matches!(g.prop, Prop::Chicken | Prop::ChickenPeck | Prop::Sword | Prop::Staff)));
}

/// Stage 4: the brass city reserves its clock tower, airship mast and
/// gasworks (and a keep-less town: no walls, no motorway); the mast's crew
/// walk its foot by day and a stoker wheels coal to the gasworks.
#[test]
fn the_brass_city_has_its_pieces_and_its_crews() {
    use crate::people::Prop;
    use map::theme::PropKind;
    let s = grown(Theme::Steampunk, 3, 9.0);
    for k in [PropKind::ClockTower, PropKind::AirshipMast, PropKind::Gasometer] {
        assert!(s.lots.iter().any(|l| l.theme_piece() == Some(k)), "no {k:?}");
    }
    assert!(!s.lots.iter().any(|l| l.is_wall()), "a brass city with walls");
    let mast = s.lots.iter().find(|l| l.theme_piece() == Some(PropKind::AirshipMast)).unwrap().clone();
    let near = |l: &crate::Lot, x: f32, y: f32| {
        x >= l.x as f32 - 0.5 && x < (l.x + l.w) as f32 + 0.5 && y >= l.y as f32 - 0.5 && y < (l.y + l.h) as f32 + 0.5
    };
    let day0 = (s.time / 86400.0).floor() * 86400.0;
    let mut out = Vec::new();
    s.little_lives_into(11.0, day0 + 11.0 * 3600.0, &mut out);
    let crew = out.iter().filter(|f| near(&mast, f.x, f.y)).count();
    assert!(crew >= 3, "{crew} crew at the mast");
    assert!(out.iter().any(|f| f.prop == Prop::Barrow && s.lots.iter().any(|l| l.theme_piece() == Some(PropKind::Gasometer) && near(l, f.x, f.y))), "no stoker");
    let mut night = Vec::new();
    s.little_lives_into(2.0, day0 + 2.0 * 3600.0, &mut night);
    assert!(!night.iter().any(|f| near(&mast, f.x, f.y)), "the mast crew work all night");
}

/// Stage 4: the resettled ruins are a ruin land being made good over the
/// week: shells, wrecks, gardens and a salvage market are reserved; the
/// shells start bare, get scaffolds and then lit rooms as the days pass (a
/// stage never goes back); scavengers and gardeners work by day and people
/// gather round the market's fire barrels at night.
#[test]
fn the_ruins_are_resettled_over_the_week() {
    use crate::people::Prop;
    use map::theme::PropKind;
    let seed = seed_for(Theme::Overgrown, 3);
    let mut s = Sim::with_focus_in(seed, Pace::Month, 96, 96, (48.0, 48.0), Some(map::Biome::Temperate));
    assert_eq!(s.theme, Theme::Overgrown);
    let stages = |s: &Sim| -> Vec<u8> { s.lots.iter().filter(|l| l.theme_piece() == Some(PropKind::RuinTower)).map(|l| l.storeys).collect() };
    let mut seen: Vec<u8> = Vec::new();
    let mut last_max = 0u8;
    for d in [1.5f64, 3.0, 5.5, 8.0] {
        s.run_to(d * 86400.0);
        let st = stages(&s);
        if let Some(&m) = st.iter().max() {
            assert!(m >= last_max, "a ruin went back a stage on day {d}");
            last_max = m;
            seen.push(m);
        }
    }
    assert!(!seen.is_empty(), "no ruined towers");
    assert_eq!(last_max, 2, "the ruins are not lived in by day 8: {seen:?}");
    assert!(seen.first() < seen.last(), "the ruins never change: {seen:?}");
    for k in [PropKind::RuinTower, PropKind::Wrecks, PropKind::Gardens, PropKind::SalvageMarket] {
        assert!(s.lots.iter().any(|l| l.theme_piece() == Some(k)), "no {k:?}");
    }
    let near = |l: &crate::Lot, x: f32, y: f32| {
        x >= l.x as f32 - 0.5 && x < (l.x + l.w) as f32 + 0.5 && y >= l.y as f32 - 0.5 && y < (l.y + l.h) as f32 + 0.5
    };
    let on = |k: PropKind, v: &[crate::people::Figure]| v.iter().filter(|f| s.lots.iter().any(|l| l.theme_piece() == Some(k) && near(l, f.x, f.y))).count();
    let day0 = (s.time / 86400.0).floor() * 86400.0;
    let mut out = Vec::new();
    s.little_lives_into(11.0, day0 + 11.0 * 3600.0, &mut out);
    assert!(on(PropKind::Gardens, &out) >= 1, "no gardeners");
    assert!(on(PropKind::SalvageMarket, &out) >= 4, "no market");
    assert!(out.iter().any(|f| f.prop == Prop::Barrow), "no scavenger wheeling parts");
    let mut night = Vec::new();
    s.little_lives_into(21.0, day0 + 21.0 * 3600.0, &mut night);
    assert!(on(PropKind::SalvageMarket, &night) >= 6, "nobody round the fire barrels");
    assert_eq!(on(PropKind::Gardens, &night), 0, "gardening at night");
    // The feed tells the founding.
    assert!(s.story_latest(800).iter().any(|l| l.text.contains("survivors")), "no founding line");
}

/// Stage 4: the rail router's hard tiles. A lot on the straight path is only
/// a cost (the railway may cut a block); a set piece's tiles are refused.
#[test]
fn the_railway_never_crosses_a_set_piece() {
    let s = small(5);
    // A dry, flat run across the map: find a row where a straight path exists.
    let (y, x0, x1) = (20..40)
        .find_map(|y| {
            let ok = |x: i32| !s.map.at(x, y).is_water() && s.map.at(x, y).relief() < 2 && s.map.at(x, y).kind != map::Kind::Rock;
            (10..30).find(|&x0| (x0..x0 + 20).all(ok)).map(|x0| (y, x0, x0 + 19))
        })
        .expect("a flat row");
    let mut soft = std::collections::BTreeSet::new();
    for yy in y - 1..=y + 1 {
        for xx in x0 + 8..x0 + 11 {
            soft.insert((xx, yy));
        }
    }
    let mut hard = soft.clone();
    for &(xx, yy) in &soft {
        hard.insert((xx, yy + crate::grid::RAIL_HARD));
    }
    let crosses = |b: &std::collections::BTreeSet<(i32, i32)>| {
        crate::grid::route_rail(&s.map, (x0, y), (x1, y), 1, b).map(|p| p.iter().any(|q| soft.contains(q)))
    };
    assert_eq!(crosses(&soft), Some(true), "a soft block should be cheap enough to cross on a straight run");
    assert_eq!(crosses(&hard), Some(false), "the line runs through a hard-blocked piece");
}

/// Stage 4: a set piece, once the sim has placed it, stays for good: the
/// railway (its line, the station stretch and the second track) is routed
/// round it, never through it (the heal pass used to clear a piece the line
/// had crossed: seed 18's brass city lost its clock tower and mast on day 26).
#[test]
fn set_pieces_outlast_the_railway() {
    for want in [Theme::Steampunk, Theme::Overgrown, Theme::FantasyKingdom] {
        let seed = seed_for(want, 11);
        let mut s = Sim::with_focus_in(seed, Pace::Month, 96, 96, (48.0, 48.0), Some(map::Biome::Temperate));
        let sites = |s: &Sim| -> Vec<(i32, i32)> { s.lots.iter().filter(|l| l.theme_piece().is_some() && !l.is_wall()).map(|l| (l.x, l.y)).collect() };
        let mut seen: Vec<(i32, i32)> = Vec::new();
        for d in [6.0f64, 12.0, 18.0, 24.0] {
            s.run_to(d * 86400.0);
            let now = sites(&s);
            for p in &seen {
                assert!(now.contains(p), "{want:?} seed {seed}: the piece at {p:?} is gone by day {d}");
            }
            seen = now;
            for l in s.lots.iter().filter(|l| l.theme_piece().is_some() && !l.is_wall()) {
                let on = s.rail.line.iter().chain(s.rail.twin.iter()).chain(s.rail.sidings.iter()).any(|p| l.covers(p.0, p.1));
                assert!(!on, "{want:?} seed {seed}: track over the {:?} at {},{}", l.theme_piece(), l.x, l.y);
            }
        }
        assert!(!seen.is_empty(), "{want:?}: no pieces");
    }
}
