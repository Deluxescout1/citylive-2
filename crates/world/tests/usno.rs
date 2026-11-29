//! B205 accuracy gate: the precise sun and moon (`world::ephem`) against the
//! U.S. Naval Observatory (aa.usno.navy.mil API v4, captured once by
//! `tools/capture_usno.py` into `tests/data/usno_2026.csv`; all UT, rounded
//! to the minute by USNO). Targets (brief B205): sun rise/set ≤ 1 min, moon
//! rise/set ≤ 3 min, phase instants ≤ 30 min, illuminated fraction ≤ 1 %.
//!
//! The 1-minute sun target is checked against the *rounded* USNO minute, so a
//! perfect ephemeris can be up to 30 s off; the limit used is 60 s + 30 s of
//! rounding = 90 s for the sun, and likewise +30 s for the moon (the worst
//! measured residuals are printed and quoted in H205).

use world::ephem;

const MIN: i64 = 60_000;

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

struct Row {
    city: String,
    lat: f64,
    lon: f64,
    day0: i64,
    body: String,
    phen: String,
    value: String,
}

fn rows() -> Vec<Row> {
    let text = include_str!("data/usno_2026.csv");
    text.lines()
        .skip(1)
        .map(|l| {
            let c: Vec<&str> = l.split(',').collect();
            let d: Vec<i64> = c[3].split('-').map(|x| x.parse().unwrap()).collect();
            Row {
                city: c[0].into(),
                lat: c[1].parse().unwrap_or(0.0),
                lon: c[2].parse().unwrap_or(0.0),
                day0: days_from_civil(d[0], d[1], d[2]) * 86_400_000,
                body: c[4].into(),
                phen: c[5].into(),
                value: c[6].into(),
            }
        })
        .collect()
}

fn hhmm(v: &str) -> i64 {
    let (h, m) = v.split_once(':').unwrap();
    h.parse::<i64>().unwrap() * 3_600_000 + m.parse::<i64>().unwrap() * MIN
}

/// Closest crossing of the right direction within ±30 min of USNO's minute.
fn residual(ours: &[ephem::Crossing], usno_ms: i64, rising: bool) -> Option<i64> {
    ours.iter()
        .filter(|c| c.rising == rising)
        .map(|c| c.ms - usno_ms)
        .filter(|d| d.abs() < 30 * MIN)
        .min_by_key(|d| d.abs())
}

#[test]
fn sun_rise_set_and_civil_twilight_match_usno() {
    let mut worst = 0i64;
    let mut n = 0;
    for r in rows().iter().filter(|r| r.body == "sun") {
        let (dep, rising) = match r.phen.as_str() {
            "Rise" => (None, true),
            "Set" => (None, false),
            "Begin Civil Twilight" => (Some(-6.0), true),
            "End Civil Twilight" => (Some(-6.0), false),
            _ => continue,
        };
        let usno = r.day0 + hhmm(&r.value);
        let ours = ephem::sun_crossings(usno - 3_600_000, usno + 3_600_000, r.lat, r.lon, dep);
        let d = residual(&ours, usno, rising)
            .unwrap_or_else(|| panic!("{} {} {}: no crossing near USNO {}", r.city, r.day0, r.phen, r.value));
        assert!(d.abs() <= 90_000, "{} day {} {}: {} s off USNO {}", r.city, r.day0 / 86_400_000, r.phen, d / 1000, r.value);
        worst = worst.max(d.abs());
        n += 1;
    }
    eprintln!("sun: {n} USNO events, worst residual {} s", worst / 1000);
    assert!(n > 200);
}

#[test]
fn moon_rise_set_match_usno() {
    let mut worst = 0i64;
    let mut n = 0;
    for r in rows().iter().filter(|r| r.body == "moon") {
        let rising = match r.phen.as_str() {
            "Rise" => true,
            "Set" => false,
            _ => continue,
        };
        let usno = r.day0 + hhmm(&r.value);
        let ours = ephem::moon_crossings(usno - 3_600_000, usno + 3_600_000, r.lat, r.lon);
        let d = residual(&ours, usno, rising)
            .unwrap_or_else(|| panic!("{} {} {}: no crossing near USNO {}", r.city, r.day0, r.phen, r.value));
        assert!(d.abs() <= 210_000, "{} day {} moon {}: {} s off USNO {}", r.city, r.day0 / 86_400_000, r.phen, d / 1000, r.value);
        worst = worst.max(d.abs());
        n += 1;
    }
    eprintln!("moon: {n} USNO events, worst residual {} s", worst / 1000);
    assert!(n > 100);
}

#[test]
fn moon_phase_instants_match_usno() {
    let mut worst = 0i64;
    let mut n = 0;
    for r in rows().iter().filter(|r| r.city.is_empty()) {
        let target = match r.phen.as_str() {
            "New Moon" => 0.0,
            "First Quarter" => 90.0,
            "Full Moon" => 180.0,
            "Last Quarter" => 270.0,
            _ => continue,
        };
        let usno = r.day0 + hhmm(&r.value);
        let ours = ephem::next_phase(usno - 2 * 86_400_000, target).expect("phase found");
        let d = ours - usno;
        assert!(d.abs() <= 30 * MIN, "{} {}: {} min off", r.phen, r.day0 / 86_400_000, d / MIN);
        worst = worst.max(d.abs());
        n += 1;
    }
    eprintln!("phases: {n} USNO instants, worst residual {} s", worst / 1000);
    assert!(n >= 48);
}

#[test]
fn illuminated_fraction_matches_usno() {
    // USNO's `fracillum` is the percentage at 12:00 of the requested day in the
    // requested time zone (tz=0 here; probed: 00h is up to 5 % off, 12h 0.4 %),
    // rounded to 1 %. Allow 1 % + 0.5 % rounding.
    let mut worst = 0.0f64;
    let mut n = 0;
    for r in rows().iter().filter(|r| r.phen == "fracillum") {
        let usno: f64 = r.value.parse().unwrap();
        let ours = ephem::moon_light(r.day0 + 12 * 3_600_000, r.lat, r.lon).fraction * 100.0;
        let d = ours - usno;
        assert!(d.abs() <= 1.5, "{} day {}: ours {ours:.2}% vs USNO {usno}%", r.city, r.day0 / 86_400_000);
        worst = worst.max(d.abs());
        n += 1;
    }
    eprintln!("fracillum: {n} values, worst residual {worst:.2} %");
}

#[test]
fn old_simplified_paths_vs_usno_for_the_record() {
    // Not a gate: prints how far the old city.js ports (`sun::times`,
    // `moon::Phase`) are from USNO, which is why the sky now reads `ephem`.
    let mut worst_sun = 0i64;
    for r in rows().iter().filter(|r| r.body == "sun" && (r.phen == "Rise" || r.phen == "Set")) {
        let usno = r.day0 + hhmm(&r.value);
        let t = world::sun::times(r.day0 + 12 * 3_600_000, r.lat, r.lon);
        let ev = if r.phen == "Rise" { t.rise } else { t.set };
        if let Some(e) = ev {
            let mut d = (e - usno) % 86_400_000;
            if d > 43_200_000 { d -= 86_400_000; }
            if d < -43_200_000 { d += 86_400_000; }
            worst_sun = worst_sun.max(d.abs());
        }
    }
    let mut worst_phase = 0i64;
    for r in rows().iter().filter(|r| r.city.is_empty() && r.phen == "Full Moon") {
        let usno = r.day0 + hhmm(&r.value);
        // Old full moon = where phase_fraction crosses 0.5.
        let mut best = i64::MAX;
        for k in -48 * 4..48 * 4 {
            let t = usno + k * 15 * MIN;
            let p = world::moon::phase_fraction(t);
            if (p - 0.5).abs() < 0.0006 {
                best = best.min((t - usno).abs());
            }
        }
        if best != i64::MAX {
            worst_phase = worst_phase.max(best);
        }
    }
    eprintln!("old sun::times worst {} s; old moon::phase_fraction full-moon worst {} min", worst_sun / 1000, worst_phase / MIN);
}

