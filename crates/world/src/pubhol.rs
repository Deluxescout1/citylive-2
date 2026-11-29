//! B211: the real public-holiday calendar for a country and region, read from the
//! generated table `holiday_data` (vacanza/holidays, MIT), and the old CityLive
//! keys (`calendar::Holiday`) mapped onto it: July 4 is American, Thanksgiving is
//! the American 4th Thursday of November or the Canadian 2nd Monday of October,
//! and so on. Days that are not public holidays but are kept by custom
//! (Valentine, Halloween, Earth Day, St Patrick's) stay as observances by country.

use crate::calendar::Holiday;
use crate::holiday_data::{COUNTRIES, EPOCH_Y, FIRST_YEAR, LAST_YEAR, NAMES, ROWS, SUBDIVS};
use crate::model::{days_from_civil, Date};
use crate::place::Region;

/// What kind of day it is on the calendar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A public holiday: shops shut where the law says so, Sunday timetable.
    Public,
    /// A bank holiday (the UK sense): public in effect.
    Bank,
    /// A custom without legal force.
    Observance,
}

/// One named day.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Day {
    pub name: &'static str,
    pub kind: Kind,
}

fn country_index(cc: &str) -> Option<u8> {
    COUNTRIES.iter().position(|c| c.eq_ignore_ascii_case(cc)).map(|i| i as u8)
}

fn sub_index(ci: u8, sub: &str) -> u16 {
    if sub.is_empty() {
        return 0;
    }
    SUBDIVS.iter().position(|(c, s)| *c == ci && s.eq_ignore_ascii_case(sub)).map_or(0, |i| i as u16 + 1)
}

/// The table's days for a region on a civil date. Empty outside 2020..=2045 or for a
/// country the library does not know.
pub fn days(region: &Region, y: i32, m: u8, d: u8) -> Vec<Day> {
    if !(FIRST_YEAR..=LAST_YEAR).contains(&y) {
        return Vec::new();
    }
    let Some(ci) = country_index(&region.country) else { return Vec::new() };
    let si = sub_index(ci, &region.sub);
    let day = (days_from_civil(y, i32::from(m), i32::from(d)) - days_from_civil(EPOCH_Y, 1, 1)) as u16;
    let lo = ROWS.partition_point(|r| r.0 < day);
    let today: Vec<_> = ROWS[lo..].iter().take_while(|r| r.0 == day).filter(|r| r.1 == ci).collect();
    let mut out: Vec<Day> = Vec::new();
    for r in &today {
        // Nation-wide days (sub 0) unless this subdivision removes them (kind 3);
        // the subdivision's own days.
        let keep = match r.4 {
            3 => false,
            _ if r.2 == 0 => !(si != 0 && today.iter().any(|x| x.4 == 3 && x.2 == si && x.3 == r.3)),
            _ => r.2 == si,
        };
        if keep {
            let kind = match r.4 {
                0 => Kind::Public,
                1 => Kind::Bank,
                _ => Kind::Observance,
            };
            let name = NAMES[r.3 as usize];
            if !out.iter().any(|o| o.name == name) {
                out.push(Day { name, kind });
            }
        }
    }
    out
}

/// Is it a public (or bank) holiday in this region on this date?
pub fn is_public(region: &Region, y: i32, m: u8, d: u8) -> bool {
    days(region, y, m, d).iter().any(|x| matches!(x.kind, Kind::Public | Kind::Bank))
}

/// The first public holiday's name, for a chronicle line or the settings page.
pub fn public_name(region: &Region, y: i32, m: u8, d: u8) -> Option<&'static str> {
    days(region, y, m, d).into_iter().find(|x| matches!(x.kind, Kind::Public | Kind::Bank)).map(|x| x.name)
}

/// Countries whose law shuts most shops on Sundays and public holidays, so the
/// town's shops are shut on those days (Germany's Ladenschlussgesetz and the
/// Land laws, Austria, Switzerland's cantons, France's Sunday rule with its
/// exceptions, Poland's Sunday ban, Norway, Hungary, Italy's festive days...).
/// In other countries (US, UK for most shops, Japan) the shops open as on a Saturday.
const SHOPS_SHUT: &[&str] = &["DE", "AT", "CH", "FR", "PL", "NO", "HU", "LU", "DK", "FI", "GR", "PT", "BE", "CZ", "SK", "HR", "SI", "LT", "LV", "EE", "IS"];

/// Are the ordinary shops shut today by law (Sunday, or a public holiday), in a
/// country that has such a rule? Saturdays never.
pub fn shops_shut(region: &Region, y: i32, m: u8, d: u8) -> bool {
    if !SHOPS_SHUT.iter().any(|c| c.eq_ignore_ascii_case(&region.country)) {
        return false;
    }
    crate::model::weekday(y, i32::from(m), i32::from(d)) == 0 || is_public(region, y, m, d)
}

/// Does the transit run its Sunday timetable today (a Sunday or a public holiday)?
pub fn sunday_timetable(region: &Region, y: i32, m: u8, d: u8) -> bool {
    crate::model::weekday(y, i32::from(m), i32::from(d)) == 0 || is_public(region, y, m, d)
}

fn has_named(region: &Region, y: i32, m: u8, d: u8, needle: &str) -> bool {
    days(region, y, m, d).iter().any(|x| x.name.contains(needle))
}

fn shift(y: i32, m: u8, d: u8, by: i64) -> (i32, u8, u8) {
    let (yy, mm, dd) = crate::model::civil_from_days(days_from_civil(y, i32::from(m), i32::from(d)) + by);
    (yy, mm as u8, dd as u8)
}

/// Is `date` Easter Saturday or Sunday in this region's own calendar? The region's
/// Easter Monday or Good Friday gives the date (so Orthodox countries use theirs);
/// the US, which has neither as a public holiday, keeps the Western date.
fn easter_here(region: &Region, date: &Date) -> bool {
    let y = date.year;
    for d in [0i64, 1] {
        // today is the Sunday (d = 0) or the Saturday (d = 1): the Monday is 1 / 2 days on.
        let (yy, mm, dd) = shift(y, date.month, date.day, d + 1);
        if has_named(region, yy, mm, dd, "Easter Monday") {
            return true;
        }
        let (yy, mm, dd) = shift(y, date.month, date.day, d - 2);
        if has_named(region, yy, mm, dd, "Good Friday") {
            return true;
        }
    }
    if matches!(region.country.as_str(), "US" | "JP") {
        let (em, ed) = crate::calendar::easter_date(y);
        let easter = days_from_civil(y, i32::from(em), i32::from(ed));
        let today = days_from_civil(y, i32::from(date.month), i32::from(date.day));
        return today == easter || today == easter - 1;
    }
    false
}

const HALLOWEEN: &[&str] = &["US", "CA", "GB", "IE", "AU", "NZ", "JP", "MX"];
const STPATRICK: &[&str] = &["IE", "GB", "US", "CA", "AU", "NZ", "AR"];
const NO_VALENTINE: &[&str] = &["SA", "IR", "AF", "PK", "YE", "SO", "SD", "BN", "OM", "KW", "QA"];
const XMAS_BY_CUSTOM: &[&str] = &["JP", "CN", "TW", "HK", "MO", "VN", "TH", "IL"];
const LANTERN: &[&str] = &["JP", "CN", "TW", "HK", "KR", "VN", "SG"];

/// The old keys, for a place. `Date::hour` matters for New Year's Eve and Day as in
/// the JS. Outside the table's years the legacy rule applies (`calendar::holidays`).
pub fn holidays_for(region: &Region, date: &Date) -> Vec<Holiday> {
    if region.is_empty() || !(FIRST_YEAR..=LAST_YEAR).contains(&date.year) {
        return crate::calendar::holidays(date);
    }
    use Holiday::*;
    let (y, m, d) = (date.year, date.month, date.day);
    let cc = region.country.as_str();
    let hr = date.hour;
    let jan1 = |yy: i32| is_public(region, yy, 1, 1);
    let mut out = Vec::new();
    for h in crate::calendar::CANON_KEYS {
        let on = match h {
            Xmas => {
                let christmas = is_public(region, y, 12, 25) || XMAS_BY_CUSTOM.contains(&cc);
                christmas && m == 12 && (12..=26).contains(&d)
            }
            Halloween => HALLOWEEN.contains(&cc) && m == 10 && d >= 24,
            July4 => cc == "US" && m == 7 && (3..=5).contains(&d),
            Nye => (jan1(y + 1) || jan1(y)) && ((m == 12 && d == 31 && hr >= 18) || (m == 1 && d == 1 && hr < 2)),
            Valentine => !NO_VALENTINE.contains(&cc) && m == 2 && d == 14,
            StPatricks => STPATRICK.contains(&cc) && m == 3 && d == 17,
            Thanks => has_named(region, y, m, d, "Thanksgiving") && !has_named(region, y, m, d, "Labor"),
            Easter => easter_here(region, date),
            NewYearDay => m == 1 && d == 1 && hr >= 2 && jan1(y),
            EarthDay => m == 4 && d == 22,
            MayDay => m == 5 && d == 1 && is_public(region, y, 5, 1),
            Lantern => LANTERN.contains(&cc) && m == 8 && d == 15,
            // Invented by the old game, not on any country's calendar: they stay
            // lit only with no region (the legacy list).
            Kite | Founders => false,
            Harvest => m == 9 && (20..=22).contains(&d),
        };
        if on {
            out.push(h);
        }
    }
    out
}

/// The dressing for a place on a date: the first match in the building order.
pub fn decorated_for(region: &Region, date: &Date) -> Option<Holiday> {
    let set = holidays_for(region, date);
    crate::calendar::DECOR_KEYS.iter().find(|h| set.contains(h)).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(cc: &str, sub: &str) -> Region {
        Region::new(cc, sub)
    }

    /// Official 2026 and 2027 lists for ten countries. Sources, checked by hand:
    /// GB gov.uk/bank-holidays (England and Wales; Scotland and NI differ: 2 Jan,
    /// St Andrew's Day; 17 March, 12 July), US OPM federal holidays, DE per Land
    /// (Bayern: 6 Jan, Corpus Christi, 15 Aug in Catholic municipalities, 1 Nov),
    /// FR service-public.fr (11 jours fériés), JP Cabinet Office (kokumin no
    /// kyūjitsu), IN MHA gazetted holidays, BR (federal), AU per state, CA per
    /// province (Quebec: 24 June, Ontario: Family Day), MX (Ley Federal del Trabajo).
    /// Each tuple: (country, sub, [(month, day, a name fragment)...]) for 2026.
    #[test]
    fn official_2026_lists_for_ten_countries() {
        type L = &'static [(u8, u8, &'static str)];
        let cases: &[(&str, &str, L)] = &[
            ("GB", "ENG", &[(1, 1, "New Year"), (4, 3, "Good Friday"), (4, 6, "Easter Monday"), (5, 4, "May Day"), (5, 25, "Spring Bank"), (8, 31, "Summer Bank"), (12, 25, "Christmas"), (12, 28, "Boxing Day")]),
            ("GB", "SCT", &[(1, 2, "New Year"), (6, 15, "World Cup"), (8, 3, "Summer Bank"), (11, 30, "Andrew")]),
            ("US", "", &[(1, 1, "New Year"), (1, 19, "Martin Luther King"), (2, 16, "Washington"), (5, 25, "Memorial"), (6, 19, "Juneteenth"), (7, 3, "Independence"), (9, 7, "Labor"), (10, 12, "Columbus"), (11, 11, "Veterans"), (11, 26, "Thanksgiving"), (12, 25, "Christmas")]),
            ("DE", "BY", &[(1, 1, "New Year"), (1, 6, "Epiphany"), (4, 3, "Good Friday"), (4, 6, "Easter Monday"), (5, 1, "Labor"), (5, 14, ""), (5, 25, "Pentecost Monday"), (6, 4, "Corpus"), (10, 3, "Unity"), (11, 1, "All Saints"), (12, 25, "Christmas"), (12, 26, "Christmas")]),
            ("DE", "BE", &[(3, 8, "Women")]),
            ("FR", "", &[(1, 1, ""), (4, 6, ""), (5, 1, ""), (5, 8, ""), (5, 14, ""), (5, 25, ""), (7, 14, ""), (8, 15, ""), (11, 1, ""), (11, 11, ""), (12, 25, "")]),
            ("JP", "", &[(1, 1, ""), (1, 12, ""), (2, 11, ""), (2, 23, ""), (3, 20, ""), (4, 29, ""), (5, 3, ""), (5, 4, ""), (5, 5, ""), (5, 6, ""), (7, 20, ""), (8, 11, ""), (9, 21, ""), (9, 22, ""), (9, 23, ""), (10, 12, ""), (11, 3, ""), (11, 23, "")]),
            ("IN", "", &[(1, 26, "Republic Day"), (8, 15, "Independence Day"), (10, 2, "Gandhi"), (12, 25, "Christmas")]),
            ("BR", "", &[(1, 1, ""), (4, 3, ""), (4, 21, "Tiradentes"), (5, 1, ""), (9, 7, ""), (10, 12, ""), (11, 2, ""), (11, 15, ""), (12, 25, "")]),
            ("AU", "NSW", &[(1, 1, "New Year"), (1, 26, "Australia Day"), (4, 3, "Good Friday"), (4, 4, "Easter Saturday"), (4, 6, "Easter Monday"), (4, 25, "ANZAC"), (6, 8, "King"), (10, 5, "Lab"), (12, 25, "Christmas"), (12, 26, "Boxing")]),
            ("AU", "VIC", &[(3, 9, "Lab"), (11, 3, "Melbourne Cup")]),
            ("CA", "ON", &[(2, 16, "Family Day"), (5, 18, "Victoria"), (7, 1, "Canada Day"), (9, 7, "Lab"), (10, 12, "Thanksgiving"), (12, 25, "Christmas")]),
            ("CA", "QC", &[(6, 24, "Baptist")]),
            ("MX", "", &[(1, 1, ""), (2, 2, ""), (3, 16, ""), (5, 1, ""), (9, 16, ""), (11, 16, ""), (12, 25, "")]),
        ];
        for (cc, sub, list) in cases {
            let reg = r(cc, sub);
            for (m, d, frag) in *list {
                let found = days(&reg, 2026, *m, *d);
                assert!(
                    found.iter().any(|x| x.name.contains(frag) && !matches!(x.kind, Kind::Observance)) || (frag.is_empty() && !found.is_empty()) ,
                    "{cc}-{sub} 2026-{m}-{d}: wanted a holiday with {frag:?}, found {found:?}"
                );
            }
        }
    }

    /// 2027: the dates that move (Easter, Whit, Thanksgiving, Monday holidays) land right.
    #[test]
    fn official_2027_moving_days() {
        let has = |cc: &str, sub: &str, m, d, frag: &str| {
            let f = days(&r(cc, sub), 2027, m, d);
            assert!(f.iter().any(|x| x.name.contains(frag)), "{cc}-{sub} 2027-{m}-{d} {frag}: {f:?}");
        };
        has("GB", "ENG", 3, 26, "Good Friday");
        has("GB", "ENG", 3, 29, "Easter Monday");
        has("GB", "ENG", 5, 3, "May Day");
        has("GB", "ENG", 5, 31, "Spring Bank");
        has("GB", "ENG", 12, 27, "Christmas"); // Christmas on Saturday: observed Mon 27th
        has("US", "", 11, 25, "Thanksgiving");
        has("US", "", 5, 31, "Memorial");
        has("DE", "BY", 5, 6, "");
        has("DE", "BY", 5, 17, "Pentecost Monday");
        has("FR", "", 3, 29, "");
        has("CA", "ON", 10, 11, "Thanksgiving");
        has("JP", "", 1, 11, "");
        has("AU", "VIC", 4, 25, "ANZAC");
    }

    #[test]
    fn the_old_keys_follow_the_country() {
        let us = r("US", "");
        let gb = r("GB", "ENG");
        let de = r("DE", "BY");
        let ca = r("CA", "ON");
        // July 4 is American.
        assert!(holidays_for(&us, &Date::new(2026, 7, 4, 12)).contains(&Holiday::July4));
        assert!(!holidays_for(&gb, &Date::new(2026, 7, 4, 12)).contains(&Holiday::July4));
        assert!(!holidays_for(&de, &Date::new(2026, 7, 4, 12)).contains(&Holiday::July4));
        // Thanksgiving: American 26 Nov 2026, Canadian 12 Oct 2026, nowhere else.
        assert!(holidays_for(&us, &Date::new(2026, 11, 26, 12)).contains(&Holiday::Thanks));
        assert!(!holidays_for(&gb, &Date::new(2026, 11, 26, 12)).contains(&Holiday::Thanks));
        assert!(holidays_for(&ca, &Date::new(2026, 10, 12, 12)).contains(&Holiday::Thanks));
        assert!(!holidays_for(&us, &Date::new(2026, 10, 12, 12)).contains(&Holiday::Thanks));
        // Easter 2026: 5 April in the West, 12 April in Greece.
        assert!(holidays_for(&gb, &Date::new(2026, 4, 5, 12)).contains(&Holiday::Easter));
        assert!(holidays_for(&us, &Date::new(2026, 4, 5, 12)).contains(&Holiday::Easter));
        let gr = r("GR", "");
        assert!(!holidays_for(&gr, &Date::new(2026, 4, 5, 12)).contains(&Holiday::Easter));
        assert!(holidays_for(&gr, &Date::new(2026, 4, 12, 12)).contains(&Holiday::Easter));
        // Christmas season is dressed where Christmas is kept, not in Saudi Arabia.
        assert!(holidays_for(&gb, &Date::new(2026, 12, 20, 12)).contains(&Holiday::Xmas));
        assert!(!holidays_for(&r("SA", ""), &Date::new(2026, 12, 20, 12)).contains(&Holiday::Xmas));
        // May Day is a public holiday in Germany, not in the US.
        assert!(holidays_for(&de, &Date::new(2026, 5, 1, 12)).contains(&Holiday::MayDay));
        assert!(!holidays_for(&us, &Date::new(2026, 5, 1, 12)).contains(&Holiday::MayDay));
        // No region: the legacy rule, July 4 anywhere.
        assert!(holidays_for(&Region::default(), &Date::new(2026, 7, 4, 12)).contains(&Holiday::July4));
    }

    #[test]
    fn shops_and_timetables() {
        let de = r("DE", "BY");
        // Sunday 25 Oct 2026 and Monday 26 Oct (ordinary), Saturday 24, German Unity Day Sat 3 Oct.
        assert!(shops_shut(&de, 2026, 10, 25));
        assert!(!shops_shut(&de, 2026, 10, 24));
        assert!(!shops_shut(&de, 2026, 10, 26));
        assert!(shops_shut(&de, 2026, 10, 3), "Unity Day is a public holiday");
        // UK bank holiday Monday: shops open (England), timetable is Sunday's.
        let gb = r("GB", "ENG");
        assert!(!shops_shut(&gb, 2026, 5, 4));
        assert!(sunday_timetable(&gb, 2026, 5, 4));
        assert!(!sunday_timetable(&gb, 2026, 5, 5));
        assert!(!shops_shut(&r("US", ""), 2026, 10, 25));
    }
}
