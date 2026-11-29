//! B211: school terms by country and region.
//!
//! No worldwide dataset exists, so this is a hand-kept table, one row per country
//! or region with its source. A row says when school is **out**: ranges of dates
//! that repeat every year, the weeks round Easter (which moves), and, where an
//! authority publishes them years ahead (Germany's KMK summer holidays), the exact
//! dates per year. Anything not in the table gets a hemisphere pattern, flagged
//! **approximate**. The rows marked `typical` are the usual pattern of the country,
//! not the dates of one school or district: England's are set by each local council,
//! the US's by each district, Canada's and Australia's by each province and state.
//!
//! Rows marked `exact` follow a published schedule for the years it covers. Weekends
//! and public holidays are handled by the caller (the sim has them already).

use crate::place::Region;

/// A stretch of days school is out.
#[derive(Debug, Clone, Copy)]
pub enum Off {
    /// Every year, from (month, day) to (month, day); may wrap the new year.
    Range(u8, u8, u8, u8),
    /// Easter Sunday - before ..= Easter Sunday + after, days.
    Easter(i64, i64),
    /// One year only: (year, month, day, month, day).
    Year(i32, u8, u8, u8, u8),
}

/// How sure the row is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grade {
    /// The usual pattern for the country or state, not one district's dates.
    Typical,
    /// Dates taken from the authority's published schedule for those years.
    Exact,
    /// A hemisphere pattern: no row for the place.
    Approximate,
}

struct Row {
    key: &'static str,
    source: &'static str,
    grade: Grade,
    off: &'static [Off],
}

use Off::{Easter, Range};

const NORTH: &[Off] = &[Range(12, 22, 1, 3), Range(6, 25, 8, 31)];
const SOUTH: &[Off] = &[Range(12, 20, 2, 1), Range(7, 4, 7, 19)];

static ROWS: &[Row] = &[
    Row { key: "GB-ENG", source: "https://www.gov.uk/school-term-holiday-dates (set by each council; a typical English year)", grade: Grade::Typical,
        off: &[Range(12, 20, 1, 2), Range(2, 14, 2, 22), Easter(8, 9), Range(5, 25, 5, 31), Range(7, 22, 8, 31), Range(10, 24, 11, 1)] },
    Row { key: "GB-SCT", source: "https://www.mygov.scot/school-term-and-holiday-dates/ (typical Scottish year)", grade: Grade::Typical,
        off: &[Range(12, 22, 1, 5), Range(2, 12, 2, 16), Easter(8, 9), Range(6, 27, 8, 17), Range(10, 10, 10, 19)] },
    Row { key: "GB-WLS", source: "https://www.gov.uk/school-term-holiday-dates (Wales: council terms, typical)", grade: Grade::Typical,
        off: &[Range(12, 20, 1, 2), Range(2, 14, 2, 22), Easter(8, 9), Range(5, 25, 5, 31), Range(7, 20, 8, 31), Range(10, 24, 11, 1)] },
    Row { key: "GB-NIR", source: "https://www.education-ni.gov.uk/articles/school-holidays (typical)", grade: Grade::Typical,
        off: &[Range(12, 23, 1, 4), Range(2, 14, 2, 18), Easter(8, 9), Range(7, 1, 8, 31), Range(10, 28, 11, 1)] },
    Row { key: "GB", source: "https://www.gov.uk/school-term-holiday-dates (typical)", grade: Grade::Typical,
        off: &[Range(12, 20, 1, 2), Range(2, 14, 2, 22), Easter(8, 9), Range(5, 25, 5, 31), Range(7, 22, 8, 31), Range(10, 24, 11, 1)] },
    Row { key: "US", source: "typical US district: late August/early September to mid-June (varies by district)", grade: Grade::Typical,
        off: &[Range(12, 21, 1, 2), Range(3, 16, 3, 20), Range(6, 12, 8, 24), Range(11, 25, 11, 27)] },
    Row { key: "CA", source: "typical Canadian province: Sept to late June (ministries of education)", grade: Grade::Typical,
        off: &[Range(12, 21, 1, 3), Range(3, 16, 3, 20), Range(6, 27, 9, 1)] },
    Row { key: "FR", source: "https://www.education.gouv.fr/calendrier-scolaire (zones A/B/C differ; the middle pattern)", grade: Grade::Typical,
        off: &[Range(10, 17, 11, 2), Range(12, 19, 1, 4), Range(2, 14, 3, 1), Range(4, 11, 4, 26), Range(7, 4, 8, 31)] },
    Row { key: "JP", source: "https://www.mext.go.jp/ (school year April-March; typical)", grade: Grade::Typical,
        off: &[Range(3, 25, 4, 5), Range(7, 21, 8, 31), Range(12, 25, 1, 7)] },
    Row { key: "AU-NSW", source: "https://education.nsw.gov.au/ term dates (typical year, school holidays)", grade: Grade::Typical,
        off: &[Range(4, 3, 4, 19), Range(7, 4, 7, 19), Range(9, 26, 10, 11), Range(12, 19, 1, 27)] },
    Row { key: "AU-VIC", source: "https://www.vic.gov.au/school-term-dates-and-holidays-victoria (typical year)", grade: Grade::Typical,
        off: &[Range(4, 4, 4, 19), Range(6, 27, 7, 12), Range(9, 19, 10, 4), Range(12, 19, 1, 27)] },
    Row { key: "AU-QLD", source: "https://education.qld.gov.au/ (typical year)", grade: Grade::Typical,
        off: &[Range(4, 3, 4, 19), Range(6, 27, 7, 12), Range(9, 19, 10, 4), Range(12, 12, 1, 26)] },
    Row { key: "AU", source: "typical Australian state: four terms, holidays Apr, Jul, Sep/Oct, mid-Dec to late Jan", grade: Grade::Typical,
        off: &[Range(4, 3, 4, 19), Range(7, 4, 7, 19), Range(9, 26, 10, 11), Range(12, 19, 1, 27)] },
    Row { key: "NZ", source: "https://www.education.govt.nz/ term dates (typical year)", grade: Grade::Typical,
        off: &[Range(4, 3, 4, 19), Range(7, 4, 7, 19), Range(9, 26, 10, 11), Range(12, 18, 2, 2)] },
    Row { key: "DE", source: "https://www.kmk.org/service/ferienregelung.html (other holidays vary by Land)", grade: Grade::Typical,
        off: &[Range(12, 22, 1, 5), Easter(8, 9), Range(10, 12, 10, 23), Range(7, 10, 8, 31)] },
    Row { key: "AT", source: "https://www.bmbwf.gv.at/ (Schulfrei: summer from early July to early September)", grade: Grade::Typical,
        off: &[Range(12, 24, 1, 6), Easter(7, 9), Range(7, 4, 9, 6), Range(2, 9, 2, 15)] },
    Row { key: "CH", source: "https://www.edk.ch/ (cantons set their own; typical)", grade: Grade::Typical,
        off: &[Range(12, 21, 1, 3), Easter(8, 9), Range(7, 11, 8, 16), Range(10, 3, 10, 18)] },
    Row { key: "NL", source: "https://www.rijksoverheid.nl/onderwerpen/schoolvakanties (three regions; typical)", grade: Grade::Typical,
        off: &[Range(12, 19, 1, 4), Range(2, 14, 2, 22), Range(5, 2, 5, 10), Range(7, 11, 8, 30), Range(10, 17, 10, 25)] },
    Row { key: "ES", source: "https://www.educacionyfp.gob.es/ (regions set their own; typical)", grade: Grade::Typical,
        off: &[Range(12, 23, 1, 6), Easter(7, 9), Range(6, 23, 9, 7)] },
    Row { key: "IT", source: "https://www.miur.gov.it/ (regional calendars; typical)", grade: Grade::Typical,
        off: &[Range(12, 23, 1, 6), Easter(3, 3), Range(6, 11, 9, 13)] },
    Row { key: "PT", source: "https://www.dge.mec.pt/ calendario escolar (typical)", grade: Grade::Typical,
        off: &[Range(12, 18, 1, 2), Easter(8, 9), Range(6, 20, 9, 13), Range(2, 16, 2, 18)] },
    Row { key: "IE", source: "https://www.gov.ie/en/department-of-education/ school year (typical)", grade: Grade::Typical,
        off: &[Range(12, 20, 1, 4), Range(2, 16, 2, 22), Easter(8, 9), Range(6, 27, 8, 31), Range(10, 26, 11, 1)] },
    Row { key: "SE", source: "https://www.skolverket.se/ (municipalities set their own; typical)", grade: Grade::Typical,
        off: &[Range(12, 20, 1, 6), Range(2, 16, 2, 22), Easter(7, 8), Range(6, 11, 8, 17), Range(10, 26, 10, 30)] },
    Row { key: "NO", source: "https://www.udir.no/ (typical)", grade: Grade::Typical,
        off: &[Range(12, 20, 1, 1), Easter(8, 9), Range(6, 20, 8, 17)] },
    Row { key: "DK", source: "https://www.uvm.dk/ (typical)", grade: Grade::Typical,
        off: &[Range(12, 21, 1, 2), Range(2, 14, 2, 22), Easter(8, 9), Range(6, 27, 8, 9), Range(10, 12, 10, 19)] },
    Row { key: "PL", source: "https://www.gov.pl/web/edukacja (typical)", grade: Grade::Typical,
        off: &[Range(12, 23, 1, 1), Range(1, 19, 2, 1), Easter(3, 3), Range(6, 27, 8, 31)] },
    Row { key: "IN", source: "https://www.cbse.gov.in/ academic year April-March (typical)", grade: Grade::Typical,
        off: &[Range(5, 25, 6, 30), Range(12, 25, 1, 1)] },
    Row { key: "CN", source: "http://www.moe.gov.cn/ (summer holiday July-August, winter break around the Spring Festival)", grade: Grade::Typical,
        off: &[Range(7, 1, 8, 31), Range(1, 17, 2, 25)] },
    Row { key: "KR", source: "https://www.moe.go.kr/ (summer break late July-mid-August, winter break from late December)", grade: Grade::Typical,
        off: &[Range(7, 21, 8, 18), Range(12, 26, 2, 28)] },
    Row { key: "BR", source: "https://www.gov.br/mec/ (school year February-December; typical)", grade: Grade::Typical,
        off: &[Range(12, 20, 2, 1), Range(7, 6, 7, 20)] },
    Row { key: "MX", source: "https://www.sep.gob.mx/ calendario escolar (typical)", grade: Grade::Typical,
        off: &[Range(12, 22, 1, 6), Easter(8, 9), Range(7, 16, 8, 30)] },
    Row { key: "AR", source: "https://www.argentina.gob.ar/educacion (provinces vary; typical)", grade: Grade::Typical,
        off: &[Range(12, 20, 2, 28), Range(7, 20, 7, 31)] },
    Row { key: "CL", source: "https://www.mineduc.cl/ (regions vary; typical)", grade: Grade::Typical,
        off: &[Range(7, 6, 7, 17), Range(12, 24, 3, 1)] },
    Row { key: "ZA", source: "https://www.education.gov.za/ school calendar (typical)", grade: Grade::Typical,
        off: &[Range(12, 10, 1, 13), Range(3, 28, 4, 7), Range(6, 27, 7, 20), Range(9, 26, 10, 5)] },
    Row { key: "TR", source: "https://www.meb.gov.tr/ (typical)", grade: Grade::Typical,
        off: &[Range(6, 20, 9, 13), Range(1, 19, 2, 1)] },
    Row { key: "RU", source: "https://edu.gov.ru/ (typical)", grade: Grade::Typical,
        off: &[Range(6, 1, 8, 31), Range(12, 29, 1, 10), Range(3, 23, 3, 29), Range(10, 26, 11, 3)] },
    Row { key: "SG", source: "https://www.moe.gov.sg/ school terms (typical)", grade: Grade::Typical,
        off: &[Range(3, 14, 3, 22), Range(5, 30, 6, 28), Range(9, 5, 9, 13), Range(11, 21, 12, 31)] },
];

/// Germany's summer holidays, per Land and year: the KMK's long-term arrangement
/// 2025-2030 (https://www.kmk.org/fileadmin/Dateien/pdf/Ferienkalender/
/// Sommerferienregelung_2025-2030_2022-09-21.pdf), first and last day of holiday.
static DE_SUMMER: &[(&str, &[(i32, u8, u8, u8, u8)])] = &[
    ("BW", &[(2025,7,31,9,13),(2026,7,30,9,12),(2027,7,29,9,11),(2028,7,27,9,9),(2029,7,26,9,8),(2030,7,25,9,7)]),
    ("BY", &[(2025,8,4,9,15),(2026,8,3,9,14),(2027,8,2,9,13),(2028,7,31,9,11),(2029,7,30,9,10),(2030,7,29,9,9)]),
    ("BE", &[(2025,7,24,9,6),(2026,7,9,8,22),(2027,7,1,8,14),(2028,7,1,8,12),(2029,7,1,8,11),(2030,7,4,8,17)]),
    ("BB", &[(2025,7,24,9,6),(2026,7,9,8,22),(2027,7,1,8,14),(2028,6,29,8,12),(2029,6,28,8,11),(2030,7,4,8,17)]),
    ("HB", &[(2025,7,3,8,13),(2026,7,2,8,12),(2027,7,8,8,18),(2028,7,20,8,30),(2029,7,19,8,29),(2030,7,11,8,21)]),
    ("HH", &[(2025,7,24,9,3),(2026,7,9,8,19),(2027,7,1,8,11),(2028,7,1,8,11),(2029,7,1,8,10),(2030,7,4,8,14)]),
    ("HE", &[(2025,7,7,8,15),(2026,6,29,8,7),(2027,6,28,8,6),(2028,7,3,8,11),(2029,7,16,8,24),(2030,7,22,8,30)]),
    ("MV", &[(2025,7,28,9,6),(2026,7,13,8,22),(2027,7,5,8,14),(2028,6,26,8,5),(2029,6,18,7,28),(2030,7,1,8,10)]),
    ("NI", &[(2025,7,3,8,13),(2026,7,2,8,12),(2027,7,8,8,18),(2028,7,20,8,30),(2029,7,19,8,29),(2030,7,11,8,21)]),
    ("NW", &[(2025,7,14,8,26),(2026,7,20,9,1),(2027,7,19,8,31),(2028,7,10,8,22),(2029,7,2,8,14),(2030,6,24,8,6)]),
    ("RP", &[(2025,7,7,8,15),(2026,6,29,8,7),(2027,6,28,8,6),(2028,7,3,8,11),(2029,7,16,8,24),(2030,7,22,8,30)]),
    ("SL", &[(2025,7,7,8,15),(2026,6,29,8,7),(2027,6,28,8,6),(2028,7,3,8,11),(2029,7,16,8,24),(2030,7,22,8,30)]),
    ("SN", &[(2025,6,28,8,8),(2026,7,4,8,14),(2027,7,10,8,20),(2028,7,22,9,1),(2029,7,21,8,31),(2030,7,13,8,23)]),
    ("ST", &[(2025,6,28,8,8),(2026,7,4,8,14),(2027,7,10,8,20),(2028,7,22,9,1),(2029,7,21,8,31),(2030,7,13,8,23)]),
    ("SH", &[(2025,7,28,9,6),(2026,7,4,8,15),(2027,7,3,8,14),(2028,6,24,8,5),(2029,6,23,8,8),(2030,7,8,8,17)]),
    ("TH", &[(2025,6,28,8,8),(2026,7,4,8,14),(2027,7,10,8,20),(2028,7,22,9,1),(2029,7,21,8,31),(2030,7,13,8,23)]),
];



fn in_range(_y: i32, m: u8, d: u8, a: (u8, u8), b: (u8, u8)) -> bool {
    let k = (m, d);
    if a <= b { k >= a && k <= b } else { k >= a || k <= b }
}

fn hit(off: &Off, y: i32, m: u8, d: u8) -> bool {
    match *off {
        Off::Range(m1, d1, m2, d2) => in_range(y, m, d, (m1, d1), (m2, d2)),
        Off::Easter(before, after) => {
            let (em, ed) = crate::calendar::easter_date(y);
            let e = crate::model::days_from_civil(y, i32::from(em), i32::from(ed));
            let t = crate::model::days_from_civil(y, i32::from(m), i32::from(d));
            t >= e - before && t <= e + after
        }
        Off::Year(yy, m1, d1, m2, d2) => yy == y && in_range(y, m, d, (m1, d1), (m2, d2)),
    }
}

/// The answer for a day.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchoolDay {
    /// School is out for a holiday (a weekday that is not a term day).
    pub holiday: bool,
    pub grade: Grade,
    pub source: &'static str,
}

fn row_for(region: &Region) -> Option<&'static Row> {
    let full = format!("{}-{}", region.country, region.sub);
    ROWS.iter().find(|r| r.key == full).or_else(|| ROWS.iter().find(|r| r.key == region.country))
}

/// Is school on holiday at `y-m-d` here (ignoring weekends and public holidays)?
/// `lat` picks the hemisphere pattern for a place with no row.
pub fn school_holiday(region: &Region, lat: f64, y: i32, m: u8, d: u8) -> SchoolDay {
    if region.country == "DE" {
        if let Some((_, yrs)) = DE_SUMMER.iter().find(|(s, _)| *s == region.sub) {
            if (2025..=2030).contains(&y) {
                let summer = yrs.iter().any(|&(yy, m1, d1, m2, d2)| yy == y && in_range(y, m, d, (m1, d1), (m2, d2)));
                let base = row_for(region).expect("DE row");
                let other = base.off.iter().take(3).any(|o| hit(o, y, m, d));
                return SchoolDay {
                    holiday: summer || other,
                    grade: Grade::Exact,
                    source: "https://www.kmk.org/service/ferienregelung.html (summer: exact per Land; other holidays typical)",
                };
            }
        }
    }
    match row_for(region) {
        Some(r) => SchoolDay { holiday: r.off.iter().any(|o| hit(o, y, m, d)), grade: r.grade, source: r.source },
        None => {
            let off = if lat >= 0.0 { NORTH } else { SOUTH };
            SchoolDay {
                holiday: off.iter().any(|o| hit(o, y, m, d)),
                grade: Grade::Approximate,
                source: "hemisphere pattern (no table row for this country)",
            }
        }
    }
}

/// The settings line: "School terms: typical England pattern" / "approximate".
pub fn describe(region: &Region, lat: f64) -> String {
    match school_holiday(region, lat, 2026, 1, 1).grade {
        Grade::Exact => format!("School terms: published dates ({})", region.label()),
        Grade::Typical => format!("School terms: typical for {}", region.label()),
        Grade::Approximate => "School terms: approximate (hemisphere pattern)".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn german_summer_holidays_follow_the_kmk_per_land() {
        let by = Region::new("DE", "BY");
        let nw = Region::new("DE", "NW");
        // Bavaria 3 Aug - 14 Sep 2026, NRW 20 Jul - 1 Sep 2026.
        assert!(school_holiday(&by, 48.0, 2026, 8, 3).holiday);
        assert!(!school_holiday(&by, 48.0, 2026, 7, 31).holiday);
        assert!(school_holiday(&by, 48.0, 2026, 9, 14).holiday);
        assert!(!school_holiday(&by, 48.0, 2026, 9, 15).holiday);
        assert!(school_holiday(&nw, 51.0, 2026, 7, 20).holiday);
        assert!(!school_holiday(&nw, 51.0, 2026, 9, 2).holiday);
        // 2027, Berlin 1 Jul - 14 Aug.
        let be = Region::new("DE", "BE");
        assert!(school_holiday(&be, 52.5, 2027, 7, 1).holiday);
        assert!(!school_holiday(&be, 52.5, 2027, 8, 15).holiday);
        assert_eq!(school_holiday(&be, 52.5, 2027, 7, 1).grade, Grade::Exact);
    }

    #[test]
    fn us_school_day_and_summer_holiday() {
        let us = Region::new("US", "NY");
        assert!(!school_holiday(&us, 40.7, 2026, 10, 13).holiday, "a Tuesday in October is school");
        assert!(school_holiday(&us, 40.7, 2026, 7, 15).holiday);
        assert!(!school_holiday(&us, 40.7, 2026, 9, 2).holiday);
    }

    #[test]
    fn southern_hemisphere_and_fallbacks() {
        // Australia: January is the long holiday, February is school.
        let au = Region::new("AU", "NSW");
        assert!(school_holiday(&au, -33.9, 2026, 1, 15).holiday);
        assert!(!school_holiday(&au, -33.9, 2026, 3, 10).holiday);
        // A country with no row: approximate, by hemisphere.
        let kz = Region::new("KZ", "");
        let n = school_holiday(&kz, 48.0, 2026, 7, 15);
        assert!(n.holiday && n.grade == Grade::Approximate);
        let s = school_holiday(&Region::new("PE", ""), -12.0, 2026, 7, 15);
        assert!(s.holiday && s.grade == Grade::Approximate);
        assert!(describe(&kz, 48.0).contains("approximate"));
        assert!(describe(&Region::new("GB", "ENG"), 51.0).contains("typical"));
    }

    #[test]
    fn england_term_time_and_holidays() {
        let gb = Region::new("GB", "ENG");
        assert!(!school_holiday(&gb, 51.5, 2026, 10, 13).holiday);
        assert!(school_holiday(&gb, 51.5, 2026, 10, 27).holiday, "October half term");
        assert!(school_holiday(&gb, 51.5, 2026, 8, 11).holiday);
        // Easter 2026 is 5 April: the two weeks round it are off.
        assert!(school_holiday(&gb, 51.5, 2026, 4, 1).holiday);
        assert!(!school_holiday(&gb, 51.5, 2026, 4, 20).holiday);
    }
}
