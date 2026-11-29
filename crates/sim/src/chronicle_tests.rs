//! B51: the chronicle's tests (determinism, the save round trip, an old save
//! backfilling, the size budget, and the text of a staged ending).

use crate::chronicle::*;
use crate::ending::{Ending, Phase};
use crate::{Pace, Sim};

fn world(seed: u64, days: f64) -> Sim {
    let mut s = Sim::new(seed, Pace::Month, 71, 71);
    s.run_to(days * 86400.0);
    s
}

fn tmp(tag: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("citylive-b51-{tag}.sav"))
}

#[test]
fn the_chronicle_is_deterministic() {
    let a = world(11, 8.0);
    let b = world(11, 8.0);
    assert!(!a.chronicle.entries.is_empty());
    assert_eq!(a.chronicle, b.chronicle);
    assert_eq!(a.chronicle_markdown(), b.chronicle_markdown());
    assert_eq!(a.hash(), b.hash());
    let c = world(12, 8.0);
    assert_ne!(a.chronicle_markdown(), c.chronicle_markdown(), "a different world reads differently");
}

#[test]
fn the_chronicle_round_trips_through_a_save() {
    let a = world(5, 8.0);
    let p = tmp("rt");
    a.save(&p).unwrap();
    let b = Sim::load(&p).unwrap();
    assert_eq!(a.chronicle, b.chronicle);
    assert_eq!(a.chronicle_markdown(), b.chronicle_markdown());
    assert_eq!(a.hash(), b.hash());
}

#[test]
fn an_older_save_loads_and_backfills_its_chronicle() {
    let a = world(6, 6.0);
    let p = tmp("old");
    a.save(&p).unwrap();
    let mut bytes = std::fs::read(&p).unwrap();
    // The chronicle is the last block of the file: cut it off and call the
    // file a v15 save.
    let mut block = 4usize;
    for e in &a.chronicle.entries {
        block += 8 + 1 + 4 + 4 + e.text.len();
    }
    bytes.truncate(bytes.len() - block);
    bytes[4..8].copy_from_slice(&15u32.to_le_bytes());
    crate::save::drop_recipe_block(&mut bytes);
    std::fs::write(&p, &bytes).unwrap();
    let b = Sim::load(&p).expect("a v15 save still loads");
    assert!(!b.chronicle.entries.is_empty(), "the chronicle is rebuilt from the feed");
    assert!(b.chronicle_markdown().starts_with("# The Chronicle of "));
}

#[test]
fn the_chronicle_stays_small() {
    let s = world(9, 14.0);
    assert!(s.chronicle.entries.len() <= CHRONICLE_CAP);
    let bytes: usize = s.chronicle.entries.iter().map(|e| 17 + e.text.len()).sum();
    assert!(bytes < 64 * 1024, "{bytes} bytes");
    let mut c = Chronicle::default();
    for i in 0..2000 {
        c.push(i as f64, if i % 5 == 0 { Topic::Era } else { Topic::Note }, 0, &"x".repeat(500));
    }
    assert!(c.entries.len() <= CHRONICLE_CAP);
    assert!(c.entries.iter().all(|e| e.text.len() <= TEXT_CAP));
}

#[test]
fn a_staged_ending_is_written_up() {
    for kind in [Ending::Meteor, Ending::Decline, Ending::Aliens] {
        let mut s = world(7, 9.0);
        s.stage_ending(kind, Phase::Done, 0.5);
        s.run_to(s.time + 3600.0);
        let md = s.chronicle_markdown();
        assert!(md.contains(": The End"), "{kind:?}: {md}");
        assert!(md.contains(&s.city_name));
        assert!(s.chronicle.ended());
        assert!(md.contains("The last days"), "{kind:?}");
    }
}

/// The date phrase a sentence opens with: its shape and, when the phrase
/// prints one, the day number.
fn opener(s: &str) -> Option<(String, Option<u32>)> {
    let w: Vec<&str> = s.split_whitespace().collect();
    let first = w.first()?.trim_end_matches(',');
    let second = w.get(1).map(|t| t.trim_end_matches(',')).unwrap_or("");
    let names_day = matches!((first, second), ("On", "day") | ("By", "day") | ("Around", "day") | ("Then", "on"));
    let shape = match (first, second) {
        ("On", "day") | ("By", "day") | ("Around", "day") | ("Then", "on") | ("In", "the")
        | ("Sometime", "in") => format!("{first} {second}"),
        _ => return None,
    };
    let day = if names_day {
        w.iter()
            .skip(1)
            .find_map(|t| t.trim_matches(',').parse::<u32>().ok())
    } else {
        None
    };
    Some((shape, day))
}

/// B65: two sentences in a row never open with the same date phrase —
/// "On day 3, … By day 3, …" read as a stutter in review.
#[test]
fn consecutive_sentences_never_repeat_a_date_phrase() {
    for kind in [Ending::Meteor, Ending::Decline, Ending::Sunset] {
        for seed in [3u64, 7, 11, 19] {
            let mut s = world(seed, 11.0);
            s.stage_ending(kind, Phase::Done, 0.5);
            s.run_to(s.time + 3600.0);
            let md = s.chronicle_markdown();
            // The markdown's paragraphs are separated by blank lines, not full
            // stops, so flatten the line breaks before splitting sentences.
            let flat = md.replace('\n', " ");
            let mut prev: Option<(String, Option<u32>)> = None;
            let mut prev_sent = String::new();
            let mut checked = 0;
            for sent in flat.split(". ") {
                let Some(now) = opener(sent.trim()) else {
                    prev = None;
                    continue;
                };
                if let Some(p) = &prev {
                    assert_ne!(now.0, p.0, "seed {seed}: two sentences open with {}:\n  {:?}\n  {:?}", now.0, prev_sent, sent);
                    if let (Some(a), Some(b)) = (now.1, p.1) {
                        assert_ne!(a, b, "seed {seed}: day {a} named twice in a row. {md}");
                    }
                }
                checked += 1;
                prev = Some(now);
                prev_sent = sent.trim().to_string();
            }
            assert!(checked > 6, "seed {seed}: only {checked} dated sentences to check");
        }
    }
}

/// B65: the chronicle and the tray count days the same way — from day 0.
#[test]
fn the_chronicle_counts_days_like_the_tray() {
    for t in [0.0, 3600.0, 86_399.0, 86_400.0, 3.5 * 86400.0, 30.9 * 86400.0] {
        let line = crate::story::Line {
            time: t,
            text: "the first cabin is staked".into(),
        };
        let tray = crate::story::tray_line(&line);
        let want = day_number(t);
        assert_eq!(day_number(t), (t / 86400.0) as u32, "one definition of a day");
        assert!(
            tray.starts_with(&format!("day {want} — ")),
            "{tray} should say day {want}"
        );
    }
    // No sentence may name a day later than the world is old: with the old
    // 1-based count the last day's lines all printed one day too many.
    let mut s = world(11, 12.0);
    let md = s.chronicle_markdown();
    let today = day_number(s.time);
    let flat = md.replace('\n', " ");
    let mut named = 0;
    for sent in flat.split(". ") {
        if let Some((_, Some(day))) = opener(sent.trim()) {
            named += 1;
            assert!(day <= today, "day {day} is in the future of a {today}-day world: {sent}");
        }
    }
    assert!(named > 3, "only {named} dated sentences to check");
    // The ending's own list is numbered from the same count.
    s.stage_ending(Ending::Decline, Phase::Done, 0.5);
    s.run_to(s.time + 3600.0);
    let md = s.chronicle_markdown();
    let last = s
        .chronicle
        .entries
        .iter()
        .filter(|e| e.topic == Topic::Ending)
        .next_back()
        .expect("the ending is in the chronicle");
    assert!(
        md.contains(&format!("- Day {}: ", day_number(last.time))),
        "the ending list should say day {}: {md}",
        day_number(last.time)
    );
}

// --- D117: the reader counts people, the sim counts residents ---------------

/// One resident stands for a hundred people, in one place.
#[test]
fn display_population_is_a_hundred_people_per_resident() {
    assert_eq!(crate::PEOPLE_PER_RESIDENT, 100);
    assert_eq!(crate::display_population(0), 0);
    assert_eq!(crate::display_population(1), 100);
    assert_eq!(crate::display_population(50), 5_000);
    assert_eq!(crate::display_population(4_700), 470_000);
    assert_eq!(crate::display_population(20_000), 2_000_000);
}

/// D117: every milestone, said at the display scale, in the chronicle's words.
#[test]
fn count_words_says_every_scaled_milestone() {
    let want: [(u32, &str); 10] = [
        (50, "five thousand"),
        (100, "ten thousand"),
        (250, "twenty-five thousand"),
        (500, "fifty thousand"),
        (1000, "a hundred thousand"),
        (2500, "two hundred and fifty thousand"),
        (5000, "five hundred thousand"),
        (10_000, "a million"),
        (15_000, "one and a half million"),
        (20_000, "two million"),
    ];
    assert_eq!(want.len(), Sim::MILESTONES.len());
    for (i, &m) in Sim::MILESTONES.iter().enumerate() {
        assert_eq!(m, want[i].0, "the milestones and the words disagree at {i}");
        let w = count_words(crate::display_population(m) as i32);
        assert_eq!(w, want[i].1, "{m} residents should read as {} people", m as u64 * 100);
        assert!(!w.chars().any(|c| c.is_ascii_digit()), "{w:?} should be words");
    }
    // The sim-scale phrasings still read as they did (nothing else moves).
    assert_eq!(count_words(50), "fifty");
    assert_eq!(count_words(100), "one hundred");
    assert_eq!(count_words(250), "two hundred and fifty");
    assert_eq!(count_words(500), "five hundred");
    assert_eq!(count_words(1000), "a thousand");
    assert_eq!(count_words(2500), "twenty-five hundred");
    assert_eq!(count_words(5000), "five thousand");
    assert_eq!(count_words(10_000), "ten thousand");
    assert_eq!(count_words(15_000), "fifteen thousand");
    assert_eq!(count_words(20_000), "twenty thousand");
    // Anything between the marks still reads as words, never digits.
    assert_eq!(count_words(470_000), "four hundred and seventy thousand");
    assert_eq!(count_words(1_234_567), "one million two hundred and thirty-four thousand five hundred and sixty-seven");
    assert_eq!(count_words(12_000), "twelve thousand");
}

/// D117: a rendered chronicle counts people — the census, the chapter
/// headcounts and the totals — while the named individuals read as before.
#[test]
fn a_chronicle_counts_people_not_residents() {
    let s = world(11, 12.0);
    let md = s.chronicle_markdown();

    // The ledger's last count: the living roster at the display scale.
    let alive = s.people.list.iter().filter(|p| p.alive()).count() as u32;
    let ledger = format!("{} residents at the last count", crate::format_people(crate::display_population(alive)));
    assert!(md.contains(&ledger), "the ledger should say {ledger}:\n{md}");

    // Every census line in the history speaks in scaled words.
    let mut censuses = 0;
    for e in s.chronicle.entries.iter().filter(|e| e.topic == Topic::Population) {
        let w = count_words(crate::display_population(e.n.max(0) as u32) as i32);
        assert!(md.contains(&w), "{w} missing for the {} mark:\n{md}", e.n);
        censuses += 1;
    }
    assert!(censuses > 0, "a 12-day world has crossed at least the first mark");

    // The chapter headcounts (the era intros' "(N people)") are scaled too.
    let mut intros = 0;
    let mut rest = md.as_str();
    while let Some(i) = rest.find(" (") {
        let tail = &rest[i + 2..];
        let Some(j) = tail.find(" people)") else { break };
        let n: u64 = tail[..j].replace(',', "").parse().expect("an era intro's headcount is a number");
        assert_eq!(
            n % crate::PEOPLE_PER_RESIDENT as u64,
            0,
            "an unscaled era headcount: {n}"
        );
        intros += 1;
        rest = &tail[j..];
    }
    assert!(intros > 0, "the chronicle has no era headcount to check:\n{md}");

    // The totals in the people section add up at the same scale.
    let list = &s.people.list;
    let born = list.iter().filter(|p| p.born >= 0).count() as u32;
    let dead = list.iter().filter(|p| p.life == crate::people::Life::Dead).count() as u32;
    let away = list.iter().filter(|p| p.life == crate::people::Life::Away).count() as u32;
    let totals = format!(
        "In all, {} people called {} home; {} were born here, {} were laid to rest and {} moved away.",
        crate::format_people(crate::display_population(list.len() as u32)),
        s.city_name,
        crate::format_people(crate::display_population(born)),
        crate::format_people(crate::display_population(dead)),
        crate::format_people(crate::display_population(away))
    );
    assert!(md.contains(&totals), "the people section should say {totals}:\n{md}");

    // A named life is not a statistic: the oldest resident keeps their own age.
    if let Some(p) = list
        .iter()
        .filter(|p| p.alive())
        .max_by_key(|p| (p.age, std::cmp::Reverse(p.born)))
    {
        let line = format!("The oldest resident is {}, aged {}.", p.name(), p.age);
        assert!(md.contains(&line), "the oldest resident should read unchanged: {line}");
    }
}

/// D117: counts read with thousands separators; a named family is not scaled.
#[test]
fn people_counts_have_separators_and_families_stay_people() {
    assert_eq!(crate::format_people(0), "0");
    assert_eq!(crate::format_people(999), "999");
    assert_eq!(crate::format_people(78_400), "78,400");
    assert_eq!(crate::format_people(2_000_000), "2,000,000");
    let md = world(11, 12.0).chronicle_markdown();
    if let Some(i) = md.find("The founding generation counted ") {
        let rest = &md[i..];
        assert!(!rest[..rest.find(" of the ").unwrap()].contains("thousand"), "a family of thousands: {rest}");
    }
}

/// D117: the tray's headcount is people, on the same ×100 census and with the
/// same wording as the stats page's header ("N people · city"), so the tray and
/// T21 can never disagree (B147 round 2).
#[test]
fn the_tray_shows_people_not_residents() {
    let s = world(11, 10.0);
    let st = s.tray_status("", false);
    let want = format!("{} people · ", crate::format_people(crate::display_population(s.population())));
    assert!(st.line.starts_with(&want), "{:?} should start with {want:?}", st.line);
    // The tally itself is the sim's, scaled once: what the stats page (B128,
    // T21) prints for the same census.
    assert_eq!(crate::display_population(s.population()), s.population() as u64 * 100);
}

/// B207 r3: the winter play and a strike on the tallest roof make the feed,
/// each told once (a snowfall, three hours), naming the street.
#[test]
fn snowmen_sledging_and_a_tower_strike_are_told_once() {
    let mut s = Sim::new(11, Pace::Month, 71, 71);
    s.run_to(2.0 * 86400.0);
    let weather = |s: &Sim| s.chronicle.entries.iter().filter(|e| matches!(e.topic, Topic::Weather)).count();
    let before = weather(&s);
    s.set_snow_depth(14.0);
    s.note_snow_play(5, Some((30, 30)), Some((20, 25)));
    assert_eq!(weather(&s), before + 2, "snowmen and sledging are two lines");
    s.note_snow_play(6, Some((31, 30)), Some((20, 25)));
    assert_eq!(weather(&s), before + 2, "told once a snowfall");
    // The snow goes, the next snowfall is told again.
    s.set_snow_depth(0.0);
    s.note_snow_play(0, None, None);
    s.set_snow_depth(9.0);
    s.note_snow_play(3, Some((30, 30)), None);
    assert_eq!(weather(&s), before + 3);
    let last = &s.chronicle.entries.last().unwrap().text;
    assert!(last.contains("snowm"), "{last}");
    // One snowman is no story.
    s.set_snow_depth(0.0);
    s.note_snow_play(0, None, None);
    s.set_snow_depth(9.0);
    s.note_snow_play(1, Some((30, 30)), None);
    assert_eq!(weather(&s), before + 3);
    // The tower strike: once in three hours.
    s.note_lightning_strike((35, 35));
    s.note_lightning_strike((35, 35));
    assert_eq!(weather(&s), before + 4);
    let last = &s.chronicle.entries.last().unwrap().text;
    assert!(last.contains("tower") && !last.contains("{street}"), "{last}");
    let n = weather(&s);
    let t = s.time;
    s.run_to(t + 4.0 * 3600.0);
    // (Running on may add the sim's own weather lines.)
    let n2 = weather(&s);
    s.note_lightning_strike((35, 35));
    assert_eq!(weather(&s), n2 + 1, "a later storm is told again (was {n})");
}
