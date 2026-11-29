//! B147: the live story feed — dispatches that name real things, and the pace
//! that keeps them from spamming the tray.

use crate::civics::{Blackout, Fire};
use crate::story::{self, Bulletin, Newsroom, Urgency};
use crate::{LotKind, Pace, Sim};

fn grown(seed: u64, days: f64) -> Sim {
    let mut s = Sim::new(seed, Pace::Month, 71, 71);
    s.ending.world_days = 1e9;
    s.run_to(days * 86400.0);
    // The test starts from an empty live feed, so the ring's content is the
    // event under test rather than three weeks of company news.
    s.newsroom = Newsroom::default();
    s.newsroom.set_scale(Pace::Month.scale());
    s
}

fn a_house(s: &Sim) -> (i32, i32) {
    s.lots
        .iter()
        .find(|l| l.finished() && matches!(l.kind, LotKind::House | LotKind::Townhouse))
        .map(|l| (l.x, l.y))
        .expect("the grown city has a house")
}

/// The fire dispatch names the street it is on, and it is urgent.
#[test]
fn a_fire_dispatches_its_street() {
    let mut s = grown(11, 25.0);
    let (x, y) = a_house(&s);
    let street = s.street_at(x, y);
    s.civics.fire = Some(Fire { x, y, t0: s.time - 1.0, dispatched: true, told: 0 });
    s.run_to(s.time + 40.0);
    let all: Vec<&Bulletin> = s
        .newsroom
        .latest(story::BULLETIN_CAP)
        .into_iter()
        .chain(s.newsroom.waiting().iter())
        .collect();
    assert!(
        all.iter().any(|b| b.urgency == Urgency::Urgent && b.text.contains(&street)),
        "no fire dispatch on {street} among {:?}",
        all.iter().map(|b| &b.text).collect::<Vec<_>>()
    );
    assert!(
        all.iter().any(|b| b.text.contains("truck") || b.text.contains("Engine") || b.text.contains("crews")),
        "the dispatch names the units that answer"
    );
    assert!(s.newsroom.latest(1)[0].at.is_some(), "a fire has a place to mark");
}

/// A blackout names the district that went dark.
#[test]
fn a_blackout_dispatches_its_district() {
    let mut s = grown(11, 25.0);
    let (cx, cy) = s.founding;
    let label = story::district_label(s.district_at(cx, cy));
    s.civics.blackout = Some(Blackout { cx, cy, r: 8, t0: s.time - 30.0, dur: 4.0 * 3600.0, told: 1 });
    s.run_to(s.time + 40.0);
    let all: Vec<&Bulletin> = s
        .newsroom
        .latest(story::BULLETIN_CAP)
        .into_iter()
        .chain(s.newsroom.waiting().iter())
        .collect();
    assert!(
        all.iter().any(|b| b.urgency == Urgency::Urgent && b.text.contains(label)),
        "no blackout dispatch in {label}: {:?}",
        all.iter().map(|b| &b.text).collect::<Vec<_>>()
    );
}

/// A firm's arrival names the firm.
#[test]
fn a_company_dispatch_names_the_firm() {
    let mut s = grown(11, 25.0);
    let c = s.civics.companies.first().cloned().expect("the grown city has a firm");
    let name = c.name();
    s.bulletin_company(&name, c.hq.0, c.hq.1, true);
    let b = s.newsroom.waiting().last().cloned().expect("the dispatch is filed");
    assert!(b.text.contains(&name), "the dispatch names {name}: {}", b.text);
    assert_eq!(b.urgency, Urgency::Notice);
    assert_eq!(b.at, Some(c.hq));
}

/// B147 acceptance: at most two dispatches in any real minute, at least 45 s
/// apart, at the month pace.
#[test]
fn the_pace_never_bursts() {
    let mut n = Newsroom::default();
    for i in 0..12 {
        n.file(Bulletin {
            time: i as f64,
            text: format!("atmosphere {i}"),
            urgency: Urgency::Atmosphere,
            at: None,
        });
    }
    let mut emitted = Vec::new();
    let mut t = 0.0;
    while t < 900.0 {
        if n.pump(t) > 0 {
            emitted.push(t);
        }
        t += 1.0;
    }
    assert_eq!(emitted.len(), 12, "every filed dispatch comes out");
    for w in emitted.windows(2) {
        assert!(w[1] - w[0] >= story::PACING_SECS - 1.0, "gap {:.0} s under the 45 s floor", w[1] - w[0]);
    }
    for w in emitted.windows(3) {
        assert!(w[2] - w[0] > 60.0, "three dispatches in {:.0} s", w[2] - w[0]);
    }
}

/// Urgent dispatches are never dropped, even with a queue full of atmosphere.
#[test]
fn urgent_is_never_dropped() {
    let mut n = Newsroom::default();
    for i in 0..60 {
        n.file(Bulletin {
            time: i as f64,
            text: format!("soft {i}"),
            urgency: Urgency::Atmosphere,
            at: None,
        });
    }
    n.file(Bulletin {
        time: 61.0,
        text: "fire on Oak St".into(),
        urgency: Urgency::Urgent,
        at: Some((3, 4)),
    });
    assert!(n.waiting().len() <= 24, "the queue is bounded");
    assert!(n.waiting().iter().any(|b| b.urgency == Urgency::Urgent));
    let mut t = 0.0;
    while !n.waiting().is_empty() && t < 10_000.0 {
        n.pump(t);
        t += 5.0;
    }
    assert!(
        n.latest(story::BULLETIN_CAP).iter().any(|b| b.text == "fire on Oak St"),
        "the fire still went out"
    );
    // And it went out ahead of the older atmosphere lines.
    let ring: Vec<&str> = n.latest(story::BULLETIN_CAP).iter().map(|b| b.text.as_str()).collect();
    let fire = ring.iter().position(|t| *t == "fire on Oak St").unwrap();
    assert!(ring[0..fire].iter().all(|t| t.starts_with("soft")), "urgent comes first");
}

/// The ring keeps the newest fifty.
#[test]
fn the_ring_keeps_the_last_fifty() {
    let mut n = Newsroom::default();
    let mut t = 0.0;
    // File in twenties and let the pace drain them, the way a city fills the
    // feed over days (the hold queue's own bound is tested above).
    for wave in 0..4 {
        for i in 0..20 {
            let k = wave * 20 + i;
            n.file(Bulletin {
                time: k as f64,
                text: format!("line {k}"),
                urgency: Urgency::Notice,
                at: None,
            });
        }
        while !n.waiting().is_empty() && t < 20_000.0 {
            n.pump(t);
            t += 45.0;
        }
    }
    assert_eq!(n.len(), story::BULLETIN_CAP);
    assert_eq!(n.latest(1)[0].text, "line 79");
    assert_eq!(n.latest(story::BULLETIN_CAP).last().unwrap().text, "line 30");
}

/// The tray's model: the newest ten, newest first, with their places; and
/// "just watch" hides them with the feed.
#[test]
fn the_tray_shows_ten_dispatches_and_just_watch_hides_them() {
    let mut s = grown(11, 25.0);
    for i in 0..12 {
        s.file_bulletin(format!("dispatch {i}"), Urgency::Notice, Some((i, i)));
    }
    s.run_to(s.time + 12.0 * 60.0);
    let st = s.tray_status("", false);
    assert_eq!(st.bulletins.len(), 10, "the tray shows the newest ten");
    assert!(st.bulletins[0].text.ends_with("dispatch 11"), "newest first: {}", st.bulletins[0].text);
    assert!(st.bulletins[9].text.ends_with("dispatch 2"));
    assert!(st.bulletins.iter().all(|b| b.at.is_some()));
    let menu = st.as_menu();
    assert!(menu.iter().any(|l| l == "City now:"));
    let watch = s.tray_status("", true);
    assert!(watch.bulletins.is_empty() && watch.feed.is_empty());
}

/// A collision names the street (or the district) it blocks.
#[test]
fn a_crash_dispatches_the_street_it_blocks() {
    let mut s = grown(11, 25.0);
    let (x, y) = s.lane_tiles()[7];
    let street = s.street_at(x, y);
    let district = story::district_label(s.district_at(x, y));
    s.bulletin_crash(x, y);
    let b = s.newsroom.waiting().last().cloned().expect("the dispatch is filed");
    assert!(
        b.text.contains(&street) || b.text.contains(district),
        "the crash is placed on {street} or in {district}: {}",
        b.text
    );
    assert_eq!(b.urgency, Urgency::Urgent);
    assert_eq!(b.at, Some((x, y)), "a crash has a tile to mark");
}

/// The campaign's beats name the two people standing for mayor.
#[test]
fn an_election_dispatch_names_the_candidates() {
    let mut s = grown(11, 25.0);
    for beat in 0..2u8 {
        s.bulletin_election(beat, "Odette Okonkwo", "Hugh Adeyemi", "the tram extension");
        let b = s.newsroom.waiting().last().cloned().expect("the dispatch is filed");
        assert!(b.text.contains("Odette Okonkwo") && b.text.contains("Hugh Adeyemi"), "beat {beat}: {}", b.text);
        assert_eq!(b.urgency, Urgency::Notice);
        assert!(b.at.is_some(), "a rally has the square to mark");
    }
}

/// The weather is a dispatch to read, not a place to jump to.
#[test]
fn a_weather_dispatch_has_no_place() {
    let mut s = grown(11, 25.0);
    for kind in [0u8, 1, 3, 4, 5, 6, 7, 8] {
        s.bulletin_weather(kind);
        let b = s.newsroom.waiting().last().cloned().expect("the dispatch is filed");
        assert_eq!(b.at, None, "weather covers the whole town: {}", b.text);
        assert!(!b.text.is_empty());
    }
}

/// The tray's line carries the city's clock, and a day stamp where the event
/// is the day's own (the firms' rollover news would else always read 00:00).
#[test]
fn a_dispatch_line_carries_the_clock_or_the_day() {
    let afternoon = Bulletin { time: 14.0 * 3600.0 + 10.0 * 60.0, text: "fire on Oak St".into(), urgency: Urgency::Urgent, at: None };
    assert_eq!(story::bulletin_line(&afternoon), "14:10 — fire on Oak St");
    let rollover = Bulletin { time: 3.0 * 86400.0, text: "Kestrel Group opens its doors".into(), urgency: Urgency::Notice, at: None };
    let line = story::bulletin_line(&rollover);
    assert!(line.starts_with("day 3 — "), "the day stamp: {line}");
}

/// A holiday is told in the square, named with its own name.
#[test]
fn a_holiday_dispatches_the_square() {
    let mut s = grown(11, 25.0);
    s.note_holiday(0); // "christmas"
    let b = s.newsroom.waiting().last().cloned().expect("the dispatch is filed");
    assert!(b.text.contains("Christmas"), "the holiday is named: {}", b.text);
    assert!(b.text.contains("square"), "and placed: {}", b.text);
    assert_eq!(b.urgency, Urgency::Atmosphere);
    assert_eq!(b.at, Some(s.square_tile()));
    // The calendar tells a holiday once; the feed must not file it twice.
    let n = s.newsroom.waiting().len();
    s.note_holiday(0);
    assert_eq!(s.newsroom.waiting().len(), n);
}
