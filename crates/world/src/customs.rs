//! Customs (B212, D182): what a country really does on its calendar days.
//!
//! A curated table, one row per (country, event), as pure functions of the
//! place and the civil day. Midnight fireworks at New Year, national-day
//! parades and shows, Bonfire Night, Diwali, Lunar New Year, summer hanabi,
//! Christmas markets through Advent, Halloween, carnival, a city marathon.
//!
//! The place is B211's `place::Region`: ISO 3166-1 alpha-2 and the holiday
//! table's subdivision code ("SCT", "NW", "67", "VE", "LA"), from the city's
//! coordinates or the settings override. Lunisolar dates (Diwali, Lunar New
//! Year) come from B211's holiday table where it has them for the country, and
//! from the short official-date tables marked `TABLE` otherwise. Everything
//! else is computed from rules (nth weekday, Easter, Advent). Local times are
//! the place's civil clock (B211's IANA zone, with daylight saving).
//!
//! Sources (design notes, cross-checked against each other):
//! * Wikipedia "Public holidays in <country>" and "Culture of <country>",
//!   national tourism boards, government calendars (gov.uk, USA.gov,
//!   service-public.fr, Cabinet Office JP, MHA India, gov.au).
//! * Shows: shell break heights 100-300 m, 10-20 min displays; organisers
//!   cancel above ~30 km/h of wind (`WIND_LIMIT_KMH`).
//! * Marathons: 42.195 km (World Athletics); flagship dates of London, Berlin,
//!   New York, Paris, Tokyo, Melbourne, Mumbai, Mexico City.
//!
//! Days are civil day numbers (`model::days_from_civil`); hours are local.

use crate::calendar::easter_date;
use crate::model::{civil_from_days, days_from_civil};
use crate::place::Region;
use crate::pubhol;

/// Organisers hold a display back above this wind (km/h).
pub const WIND_LIMIT_KMH: f32 = 30.0;

/// Where the user is: B211's country and subdivision code (the holiday
/// table's: "GB"/"SCT", "DE"/"NW", "FR"/"67", "IT"/"VE", "US"/"LA").
#[derive(Clone, Copy, Debug)]
pub struct Place<'a> {
    pub iso: &'a str,
    /// Subdivision code, `None` (or empty) when unknown.
    pub region: Option<&'a str>,
    /// The city's population (gates the city marathon at ~100 000);
    /// `u32::MAX` when not known.
    pub population: u32,
}

impl<'a> Place<'a> {
    pub fn new(iso: &'a str) -> Self {
        Self { iso, region: None, population: u32::MAX }
    }
    pub fn in_region(iso: &'a str, sub: &'a str) -> Self {
        Self { iso, region: Some(sub), population: u32::MAX }
    }
    /// From B211's region.
    pub fn of(r: &'a Region) -> Self {
        Self { iso: &r.country, region: (!r.sub.is_empty()).then_some(r.sub.as_str()), population: u32::MAX }
    }
    /// The same place with the city's population known.
    pub fn with_population(mut self, population: u32) -> Self {
        self.population = population;
        self
    }
    fn region_is(&self, codes: &[&str]) -> bool {
        self.region.is_some_and(|r| codes.iter().any(|c| r.eq_ignore_ascii_case(c)))
    }
    fn holiday_region(&self) -> Region {
        Region::new(self.iso, self.region.unwrap_or(""))
    }
}

/// Names B211's table (python-holidays) uses for the first day of the lunar year.
fn is_lny_name(n: &str) -> bool {
    (n.contains("Chinese New Year") || n.contains("Lunar New Year") || n.contains("Spring Festival") || n == "Tet" || n.contains("Vietnamese New Year"))
        && !n.contains("Eve")
        && !n.contains("Second")
        && !n.contains("Third")
        && !n.contains("observed")
        && !n.contains("Extended")
        && !n.starts_with("29")
}

fn named_on(r: &Region, day: i64, pred: fn(&str) -> bool) -> Option<bool> {
    let (y, m, d) = civil_from_days(day);
    let v = pubhol::days(r, y, m as u8, d as u8);
    // An empty list is "nothing that day" for a country the table knows,
    // "unknown" for one it does not; `pubhol` cannot tell us, so a year with
    // no named day at all on New Year's Day is treated as unknown.
    if v.is_empty() && pubhol::days(r, y, 1, 1).is_empty() {
        return None;
    }
    Some(v.iter().any(|x| pred(x.name)))
}

thread_local! {
    /// (kind, country, sub, year) -> day: the lunisolar lookups scan a month of
    /// the holiday table, and the schedule is read every animation tick.
    static LUNI: std::cell::RefCell<std::collections::HashMap<(u8, String, String, i32), Option<i64>>> = Default::default();
}

fn memo(kind: u8, p: &Place, y: i32, f: impl FnOnce() -> Option<i64>) -> Option<i64> {
    let key = (kind, p.iso.to_ascii_uppercase(), p.region.unwrap_or("").to_string(), y);
    if let Some(v) = LUNI.with(|m| m.borrow().get(&key).copied()) {
        return v;
    }
    let v = f();
    LUNI.with(|m| {
        let mut m = m.borrow_mut();
        if m.len() > 256 {
            m.clear();
        }
        m.insert(key, v);
    });
    v
}

/// Lunar New Year's Day for a place: B211's table, else the `TABLE` below.
pub fn lunar_new_year_in(p: &Place, y: i32) -> Option<i64> {
    memo(0, p, y, || lunar_new_year_scan(p, y))
}

fn lunar_new_year_scan(p: &Place, y: i32) -> Option<i64> {
    let r = p.holiday_region();
    for day in days_from_civil(y, 1, 19)..=days_from_civil(y, 2, 22) {
        if named_on(&r, day, is_lny_name) == Some(true) {
            return Some(day);
        }
    }
    lunar_new_year(y)
}

/// Diwali's main night for a place: B211's table, else the `TABLE` below.
pub fn diwali_in(p: &Place, y: i32) -> Option<i64> {
    memo(1, p, y, || diwali_scan(p, y))
}

fn diwali_scan(p: &Place, y: i32) -> Option<i64> {
    let r = p.holiday_region();
    for day in days_from_civil(y, 10, 15)..=days_from_civil(y, 11, 16) {
        if named_on(&r, day, |n| (n.contains("Diwali") || n.contains("Deepavali")) && !n.contains("observed")) == Some(true) {
            return Some(day);
        }
    }
    // Past India's table: the official table, then Singapore's gazetted
    // Deepavali (the same night in most years; B211's table runs to 2045).
    diwali(y).or_else(|| if r.country != "SG" { diwali_in(&Place::new("SG"), y) } else { None })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Fireworks,
    Parade,
    ChristmasMarket,
    Halloween,
    Carnival,
    Marathon,
    Festival,
    /// The crowd that gathers at the show site for the New Year countdown.
    Countdown,
}

/// When it starts, local.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Start {
    Fixed(f32),
    /// `after_min` minutes after sunset; `fallback` hour when the sunset is unknown.
    Dusk { after_min: f32, fallback: f32 },
}

/// One thing the country does today.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Custom {
    pub kind: Kind,
    /// The real name ("Bonfire Night").
    pub name: &'static str,
    /// The feed/chronicle line.
    pub line: &'static str,
    pub start: Start,
    /// Length in minutes (shows are capped at the renderer's 20).
    pub minutes: f32,
    /// 0..1 how much of a thing it is where the user is (Halloween in Japan is
    /// 0.25: costume parties, no trick-or-treat).
    pub scale: f32,
    /// Children go door to door (Halloween).
    pub door_to_door: bool,
    /// Shell rate of a show (1 = a city display; a long hanabi fires fewer a
    /// minute so the hour costs what twenty minutes did).
    pub rate: f32,
    /// Private rockets over the houses (New Year): 1 = the custom in full,
    /// less where the law limits private fireworks.
    pub private: f32,
}

impl Custom {
    /// Start hour given the local sunset hour (when known).
    pub fn start_hour(&self, sunset: Option<f32>) -> f32 {
        match self.start {
            Start::Fixed(h) => h,
            Start::Dusk { after_min, fallback } => match sunset {
                Some(s) => (s + after_min / 60.0).min(23.5),
                None => fallback,
            },
        }
    }
    pub fn end_hour(&self, sunset: Option<f32>) -> f32 {
        (self.start_hour(sunset) + self.minutes / 60.0).min(24.0)
    }
}

const fn c(kind: Kind, name: &'static str, line: &'static str, start: Start, minutes: f32) -> Custom {
    Custom { kind, name, line, start, minutes, scale: 1.0, door_to_door: false, rate: 1.0, private: 0.0 }
}

fn dusk(after_min: f32, fallback: f32) -> Start {
    Start::Dusk { after_min, fallback }
}

// ---- date helpers ----------------------------------------------------------

fn wd(day: i64) -> u32 {
    (day + 4).rem_euclid(7) as u32
}

/// The `n`th (1-based) weekday `w` (0 = Sunday) of a month.
pub fn nth_weekday(y: i32, m: i32, w: u32, n: i64) -> i64 {
    let first = days_from_civil(y, m, 1);
    let shift = (w as i64 - wd(first)as i64).rem_euclid(7);
    first + shift + (n - 1) * 7
}

/// The first weekday `w` on or after (y, m, d).
fn on_or_after(y: i32, m: i32, d: i32, w: u32) -> i64 {
    let day = days_from_civil(y, m, d);
    day + (w as i64 - wd(day) as i64).rem_euclid(7)
}

/// The weekday `w` closest to (y, m, d).
fn nearest(y: i32, m: i32, d: i32, w: u32) -> i64 {
    let day = days_from_civil(y, m, d);
    let delta = (w as i64 - wd(day) as i64).rem_euclid(7);
    if delta <= 3 { day + delta } else { day + delta - 7 }
}

fn easter_day(y: i32) -> i64 {
    let (m, d) = easter_date(y);
    days_from_civil(y, m as i32, d as i32)
}

/// First Sunday of Advent: the Sunday from 27 Nov to 3 Dec (four Sundays
/// before Christmas Day).
pub fn first_advent(y: i32) -> i64 {
    on_or_after(y, 11, 27, 0)
}

/// Lunar New Year's Day (Gregorian). TABLE: Hong Kong Observatory / government
/// calendars, 2020-2035. Outside the table: `None`.
pub fn lunar_new_year(y: i32) -> Option<i64> {
    let (m, d) = match y {
        2020 => (1, 25),
        2021 => (2, 12),
        2022 => (2, 1),
        2023 => (1, 22),
        2024 => (2, 10),
        2025 => (1, 29),
        2026 => (2, 17),
        2027 => (2, 6),
        2028 => (1, 26),
        2029 => (2, 13),
        2030 => (2, 3),
        2031 => (1, 23),
        2032 => (2, 11),
        2033 => (1, 31),
        2034 => (2, 19),
        2035 => (2, 8),
        _ => return None,
    };
    Some(days_from_civil(y, m, d))
}

/// Diwali (Lakshmi Puja day, the main night). TABLE: Indian government
/// gazetted holiday lists / Drik Panchang, 2020-2032.
pub fn diwali(y: i32) -> Option<i64> {
    let (m, d) = match y {
        2020 => (11, 14),
        2021 => (11, 4),
        2022 => (10, 24),
        2023 => (11, 12),
        2024 => (10, 31),
        2025 => (10, 20),
        2026 => (11, 8),
        2027 => (10, 29),
        2028 => (10, 17),
        2029 => (11, 5),
        2030 => (10, 26),
        2031 => (11, 14),
        2032 => (11, 2),
        _ => return None,
    };
    Some(days_from_civil(y, m, d))
}

// ---- the table -------------------------------------------------------------

const NYE_COUNTRIES: &[&str] = &[
    "US", "CA", "GB", "IE", "AU", "NZ", "DE", "AT", "CH", "ES", "IT", "PT", "BR", "AR", "CL", "MX", "PH", "TH",
    "SG", "MY", "ID", "ZA", "AE", "RU", "SE", "NO", "DK", "NL", "BE", "PL", "CZ", "GR", "TR", "KR", "CO", "PE",
];

const HALLOWEEN_FULL: &[&str] = &["US", "CA", "IE", "GB"];
const HALLOWEEN_LIGHT: &[&str] = &["AU", "NZ", "JP", "KR", "DE", "FR", "ES", "IT", "NL", "BR", "MX"];

const MARKET_COUNTRIES: &[&str] = &["DE", "AT", "CZ", "CH", "PL", "HU", "SK"];
const LUNAR_COUNTRIES: &[&str] = &["CN", "SG", "TW", "HK", "MY", "VN"];
const DIWALI_COUNTRIES: &[&str] = &["IN", "SG", "MY", "NP"];

/// Everything the place does on `day`, in start order.
///
/// `population` gates the city marathon (about 100 000 and up).
pub fn customs_on(p: &Place, day: i64, population: u32) -> Vec<Custom> {
    let (y, m, d) = civil_from_days(day);
    let (y, mi, di) = (y, m as i32, d as i32);
    let iso = p.iso.to_ascii_uppercase();
    let iso = iso.as_str();
    let mut v: Vec<Custom> = Vec::new();

    // New Year: a display at local midnight where that is the custom.
    // Japan counts the bells at the temples instead; mainland China keeps the
    // lunar new year; France has a light show, not shells.
    if mi == 1 && di == 1 && NYE_COUNTRIES.contains(&iso) {
        let name = if iso == "GB" && p.region_is(&["SCT"]) { "Hogmanay" } else { "New Year's Eve" };
        let mut nye = c(
            Kind::Fireworks,
            name,
            if name == "Hogmanay" {
                "Hogmanay: the bells, then fireworks over the castle at midnight."
            } else {
                "Midnight: the new year arrives with fireworks over the city."
            },
            Start::Fixed(0.0),
            15.0,
        );
        nye.private = private_rockets(iso);
        v.push(nye);
    }
    // The countdown crowd gathers at the waterfront from late evening and
    // stays for the midnight show.
    if mi == 12 && di == 31 && NYE_COUNTRIES.contains(&iso) {
        v.push(c(Kind::Countdown, "New Year countdown", "New Year's Eve: the crowd is gathering at the waterfront for the countdown.", Start::Fixed(22.5), 89.9));
    }
    if mi == 1 && di == 1 && NYE_COUNTRIES.contains(&iso) {
        v.push(c(Kind::Countdown, "New Year countdown", "Happy New Year!", Start::Fixed(0.0), 40.0));
    }
    // Sydney's early family show.
    if mi == 12 && di == 31 && iso == "AU" {
        v.push(c(Kind::Fireworks, "New Year's Eve family fireworks", "The 9 o'clock family fireworks light the harbour.", Start::Fixed(21.0), 8.0));
    }

    // National days and fixed customs.
    match (iso, mi, di) {
        ("US", 7, 4) => {
            v.push(c(Kind::Parade, "Independence Day parade", "Independence Day: the parade is coming down Main Street.", Start::Fixed(10.0), 120.0));
            v.push(c(Kind::Fireworks, "Fourth of July", "Fourth of July: fireworks at dusk over the water.", dusk(50.0, 21.2), 20.0));
        }
        ("FR", 7, 14) => {
            v.push(c(Kind::Parade, "Bastille Day parade", "Bastille Day: the military parade passes down the avenue.", Start::Fixed(10.0), 120.0));
            v.push(c(Kind::Fireworks, "Bastille Day fireworks", "Bastille Day: fireworks at 11 pm over the city.", Start::Fixed(23.0), 20.0));
        }
        ("CA", 7, 1) => {
            v.push(c(Kind::Parade, "Canada Day parade", "Canada Day: the parade, red and white along the avenue.", Start::Fixed(10.0), 120.0));
            v.push(c(Kind::Fireworks, "Canada Day", "Canada Day: fireworks at dusk.", dusk(75.0, 22.0), 20.0));
        }
        ("AU", 1, 26) => {
            v.push(c(Kind::Fireworks, "Australia Day", "Australia Day: fireworks over the harbour at nine.", Start::Fixed(21.0), 20.0));
        }
        ("MX", 9, 15) => {
            v.push(c(Kind::Fireworks, "El Grito", "El Grito: the cry of independence at 11 pm, then fireworks over the square.", Start::Fixed(23.0), 15.0));
        }
        ("MX", 9, 16) => {
            v.push(c(Kind::Parade, "Desfile de Independencia", "Independence Day: the military parade fills the avenue.", Start::Fixed(9.0), 150.0));
        }
        ("GB", 11, 5) => {
            v.push(c(Kind::Fireworks, "Bonfire Night", "Bonfire Night: fireworks over the river.", Start::Fixed(19.0), 20.0));
        }
        ("IE", 3, 17) | ("US", 3, 17) => {
            v.push(c(Kind::Parade, "St Patrick's Day parade", "St Patrick's Day: green everywhere, the parade is on its way.", Start::Fixed(11.0), 180.0));
        }
        _ => {}
    }
    // Bonfire Night displays are held on the nearest Saturday too.
    if iso == "GB" && mi >= 10 && mi <= 11 && day == nearest(y, 11, 5, 6) && !(mi == 11 && di == 5) {
        v.push(c(Kind::Fireworks, "Bonfire Night", "Bonfire Night weekend: fireworks over the river.", Start::Fixed(19.0), 20.0));
    }

    // Thanksgiving parade: 4th Thursday of November (US).
    if iso == "US" && day == nth_weekday(y, 11, 4, 4) {
        v.push(c(Kind::Parade, "Thanksgiving Day Parade", "Thanksgiving Day Parade: balloons and bands on the avenue.", Start::Fixed(9.0), 180.0));
    }

    // Japan's summer hanabi: Saturdays from the last Saturday of July through
    // August, and 15 August (Obon).
    if iso == "JP" && (mi == 7 || mi == 8) {
        let last_sat_july = {
            let aug1 = days_from_civil(y, 8, 1);
            let sat_before = aug1 - 1 - ((wd(aug1 - 1) as i64 - 6).rem_euclid(7));
            sat_before
        };
        let hanabi = (day >= last_sat_july && wd(day) == 6 && mi * 100 + di <= 829) || (mi == 8 && di == 15);
        if hanabi {
            // Real taikai run 60-90 min; an hour here, at a thinner rate.
            let mut h = c(Kind::Fireworks, "Hanabi taikai", "Hanabi night: the summer fireworks go up over the river, yukata everywhere.", Start::Fixed(19.3), 60.0);
            h.rate = 0.4;
            v.push(h);
        }
    }

    // Diwali: the main night.
    if DIWALI_COUNTRIES.contains(&iso) && diwali_in(p, y) == Some(day) {
        v.push(c(Kind::Fireworks, "Diwali", "Diwali: the lamps are lit and fireworks open over the rooftops.", Start::Fixed(19.5), 20.0));
    }

    // Lunar New Year: lion and dragon dances on the first three days; shells
    // at midnight on the eve where they are allowed.
    if LUNAR_COUNTRIES.contains(&iso) {
        if let Some(lny) = lunar_new_year_in(p, y) {
            if day >= lny && day < lny + 3 {
                v.push(c(Kind::Parade, "Lunar New Year lion and dragon dance", "Lunar New Year: lion and dragon dances come down the street, drums and firecrackers.", Start::Fixed(11.0), 180.0));
            }
            // Many mainland cities restrict shells; the eve's display is for
            // the places that allow it.
            if day == lny && iso != "CN" {
                v.push(c(Kind::Fireworks, "Lunar New Year", "Lunar New Year: fireworks at midnight.", Start::Fixed(0.0), 15.0));
            }
        }
    }

    // Christmas markets: Monday before the first Advent Sunday to 23 Dec.
    let alsace = iso == "FR" && p.region_is(&["67", "68", "6AE"]);
    if MARKET_COUNTRIES.contains(&iso) || alsace {
        let open = first_advent(y) - 6;
        if day >= open && day <= days_from_civil(y, 12, 23) {
            v.push(c(Kind::ChristmasMarket, "Christmas market", "The Christmas market is open: lights, mulled wine, gingerbread.", Start::Fixed(11.0), 600.0));
        }
    }

    // Halloween.
    if mi == 10 && di == 31 {
        if HALLOWEEN_FULL.contains(&iso) {
            let mut h = c(Kind::Halloween, "Halloween", "Halloween: trick-or-treaters are out with their pumpkins.", Start::Fixed(17.0), 240.0);
            h.door_to_door = true;
            v.push(h);
        } else if HALLOWEEN_LIGHT.contains(&iso) {
            let mut h = c(Kind::Halloween, "Halloween", "Halloween: a few costumes about, mostly at parties.", Start::Fixed(18.0), 240.0);
            h.scale = 0.25;
            v.push(h);
        }
    }

    // Carnival: dates from Easter.
    let easter = easter_day(y);
    let shrove_tuesday = easter - 47;
    if iso == "BR" && day >= shrove_tuesday - 4 && day <= shrove_tuesday {
        v.push(c(Kind::Carnival, "Carnaval", "Carnaval: the blocos are out with drums and glitter.", Start::Fixed(16.0), 420.0));
    }
    if iso == "DE" && p.region_is(&["NW", "RP"]) && day == easter - 48 {
        v.push(c(Kind::Carnival, "Rosenmontagszug", "Rosenmontag: the carnival procession winds through the old town.", Start::Fixed(11.0), 300.0));
    }
    if iso == "IT" && p.region_is(&["VE"]) && day >= shrove_tuesday - 17 && day <= shrove_tuesday {
        v.push(c(Kind::Carnival, "Carnevale di Venezia", "Carnevale: masks and costumes fill the square.", Start::Fixed(11.0), 540.0));
    }
    if iso == "US" && p.region_is(&["LA"]) && day == shrove_tuesday {
        v.push(c(Kind::Parade, "Mardi Gras", "Mardi Gras: the krewes roll with floats and beads.", Start::Fixed(10.0), 360.0));
    }

    // The summer street festival: a stage and food stalls on the square on
    // the second Saturday of July (January south of the equator).
    let south = ["AU", "NZ", "AR", "BR", "CL", "ZA", "UY"].contains(&iso);
    if day == if south { nth_weekday(y, 1, 6, 2) } else { nth_weekday(y, 7, 6, 2) } {
        v.push(c(Kind::Festival, "Summer street festival", "Summer street festival: a band on the stage, food stalls and the whole town on the square.", Start::Fixed(11.0), 480.0));
    }

    // The city marathon.
    if population >= 100_000 && marathon_day(iso, y) == Some(day) {
        // Roads closed 07:00-14:00; the start at 08:00 (the renderer's runners,
        // the barriers and the clean-up all hang off this slot).
        v.push(c(Kind::Marathon, "City Marathon", "Marathon morning: roads closed, runners streaming past the crowds.", Start::Fixed(7.0), 420.0));
    }

    v.sort_by(|a, b| a.start_hour(None).partial_cmp(&b.start_hour(None)).unwrap());
    v
}

/// The marathon Sunday of a year. A flagship pattern where the country has a
/// well-known one, else spring or autumn by country.
pub fn marathon_day(iso: &str, y: i32) -> Option<i64> {
    let iso = iso.to_ascii_uppercase();
    Some(match iso.as_str() {
        "US" => nth_weekday(y, 11, 0, 1),                  // New York: first Sunday of November
        "GB" => on_or_after(y, 4, 21, 0),                  // London: late April
        "DE" => on_or_after(y, 9, 21, 0),                  // Berlin: late September
        "FR" => on_or_after(y, 4, 6, 0),                   // Paris: early/mid April
        "JP" => nth_weekday(y, 3, 0, 1),                   // Tokyo: first Sunday of March
        "AU" => on_or_after(y, 10, 10, 0),                 // Melbourne: mid October
        "IN" => on_or_after(y, 1, 15, 0),                  // Mumbai: January
        "MX" => on_or_after(y, 8, 24, 0),                  // Mexico City: late August
        "CA" => on_or_after(y, 10, 15, 0),                 // Toronto: October
        "BR" => on_or_after(y, 4, 20, 0),
        "" => return None,
        other => {
            // Spring or autumn by a stable hash of the country.
            let h = other.bytes().fold(7u32, |a, b| a.wrapping_mul(31).wrapping_add(b as u32));
            if h % 2 == 0 { on_or_after(y, 4, 14, 0) } else { on_or_after(y, 10, 6, 0) }
        }
    })
}

/// How much private New Year rocketry the law allows (1 = the custom in full).
/// Germany: sales only 29-31 Dec and firework-free zones in many city centres
/// (Sprengstoffverordnung; Berlin, Munich, Hamburg zones). Netherlands:
/// consumer rockets banned since 2020 and private fireworks limited further by
/// many municipalities. Elsewhere in the list: the custom in full.
pub fn private_rockets(iso: &str) -> f32 {
    match iso {
        "DE" => 0.55,
        "NL" => 0.3,
        "BE" | "AT" | "CH" => 0.7,
        "AU" | "SG" | "IE" => 0.1, // private fireworks are illegal; the city display only
        _ => 1.0,
    }
}

/// Do the weather and the rules let a show go ahead? Organisers hold shells
/// back above ~30 km/h of wind and in a thunderstorm.
pub fn fireworks_allowed(wind_kmh: f32, storm: bool) -> bool {
    wind_kmh <= WIND_LIMIT_KMH && !storm
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(y: i32, m: i32, dd: i32) -> i64 {
        days_from_civil(y, m, dd)
    }
    fn on(iso: &str, y: i32, m: i32, dd: i32) -> Vec<Custom> {
        customs_on(&Place::new(iso), d(y, m, dd), 500_000)
    }
    fn on_in(iso: &str, region: &str, y: i32, m: i32, dd: i32) -> Vec<Custom> {
        customs_on(&Place::in_region(iso, region), d(y, m, dd), 500_000)
    }
    fn has(v: &[Custom], k: Kind) -> bool {
        v.iter().any(|x| x.kind == k)
    }
    fn fw(v: &[Custom]) -> Vec<&Custom> {
        v.iter().filter(|x| x.kind == Kind::Fireworks).collect()
    }

    #[test]
    fn nth_weekday_and_advent_2026() {
        // 4th Thursday of Nov 2026 is the 26th; first Advent 2026 is 29 Nov.
        assert_eq!(civil_from_days(nth_weekday(2026, 11, 4, 4)), (2026, 11, 26));
        assert_eq!(civil_from_days(first_advent(2026)), (2026, 11, 29));
        assert_eq!(civil_from_days(first_advent(2027)), (2027, 11, 28));
        assert_eq!(civil_from_days(first_advent(2023)), (2023, 12, 3));
    }

    #[test]
    fn new_year_midnight_in_the_countries_that_do_it() {
        for iso in ["US", "GB", "DE", "BR", "AU", "ES"] {
            let v = on(iso, 2026, 1, 1);
            let f = fw(&v);
            assert_eq!(f.len(), 1, "{iso}");
            assert_eq!(f[0].start_hour(None), 0.0, "{iso}: local midnight");
        }
        // Japan counts the temple bells; France has a light show; China keeps the lunar year.
        for iso in ["JP", "FR", "CN"] {
            assert!(fw(&on(iso, 2026, 1, 1)).is_empty(), "{iso}");
        }
        assert_eq!(fw(&on_in("GB", "SCT", 2026, 1, 1))[0].name, "Hogmanay");
        assert_eq!(fw(&on("GB", 2026, 1, 1))[0].name, "New Year's Eve");
        // Sydney has a 9 pm family show on the 31st as well.
        assert_eq!(fw(&on("AU", 2026, 12, 31))[0].start_hour(None), 21.0);
    }

    #[test]
    fn national_days_2026() {
        // US July 4 2026 (a Saturday): parade, fireworks after sunset.
        let us = on("US", 2026, 7, 4);
        assert!(has(&us, Kind::Parade));
        let f = fw(&us)[0];
        assert!((f.start_hour(Some(20.5)) - 21.333).abs() < 0.01, "dusk follows the sunset");
        assert_eq!(f.start_hour(None), 21.2);
        assert!(on("DE", 2026, 7, 4).is_empty());
        // France July 14: parade at 10, fireworks at 23.
        let fr = on("FR", 2026, 7, 14);
        assert_eq!(fr.iter().find(|x| x.kind == Kind::Parade).unwrap().start_hour(None), 10.0);
        assert_eq!(fw(&fr)[0].start_hour(None), 23.0);
        assert!(!has(&on("US", 2026, 7, 14), Kind::Parade));
        // UK Bonfire Night: Thursday 5 Nov and the nearest Saturday, 7 Nov.
        assert_eq!(fw(&on("GB", 2026, 11, 5))[0].name, "Bonfire Night");
        assert_eq!(fw(&on("GB", 2026, 11, 7))[0].name, "Bonfire Night");
        assert!(fw(&on("GB", 2026, 11, 6)).is_empty());
        assert!(fw(&on("US", 2026, 11, 5)).is_empty());
        // Canada Day, Australia Day, Mexico's Grito and parade.
        assert!(!fw(&on("CA", 2026, 7, 1)).is_empty());
        assert!(!fw(&on("AU", 2026, 1, 26)).is_empty());
        assert_eq!(fw(&on("MX", 2026, 9, 15))[0].start_hour(None), 23.0);
        assert!(has(&on("MX", 2026, 9, 16), Kind::Parade));
    }

    #[test]
    fn diwali_and_lunar_new_year_2026() {
        assert!(!fw(&on("IN", 2026, 11, 8)).is_empty(), "Diwali 2026 is 8 November");
        assert!(fw(&on("IN", 2026, 11, 7)).is_empty());
        assert!(fw(&on("US", 2026, 11, 8)).is_empty());
        for dd in 17..20 {
            assert!(has(&on("SG", 2026, 2, dd), Kind::Parade), "lion dance on {dd} Feb");
        }
        assert!(!has(&on("SG", 2026, 2, 20), Kind::Parade));
        assert!(!has(&on("IN", 2026, 2, 17), Kind::Parade));
        assert!(fw(&on("CN", 2026, 2, 17)).is_empty(), "shells restricted in mainland cities");
        assert!(!fw(&on("SG", 2026, 2, 17)).is_empty());
    }

    #[test]
    fn japan_hanabi_in_summer_not_in_winter() {
        // 2026: last Saturday of July is the 25th; 15 Aug is Obon.
        assert!(!fw(&on("JP", 2026, 7, 25)).is_empty());
        assert!(!fw(&on("JP", 2026, 8, 8)).is_empty());
        assert!(!fw(&on("JP", 2026, 8, 15)).is_empty());
        assert!(fw(&on("JP", 2026, 7, 24)).is_empty(), "a Friday");
        assert!(fw(&on("JP", 2026, 7, 18)).is_empty(), "before the season");
        assert!(fw(&on("JP", 2026, 1, 1)).is_empty());
    }

    #[test]
    fn christmas_markets_run_advent_in_germany_not_in_brazil() {
        // 2026: first Advent 29 Nov, so the market opens Monday 23 Nov.
        assert!(!has(&on("DE", 2026, 11, 22), Kind::ChristmasMarket));
        assert!(has(&on("DE", 2026, 11, 23), Kind::ChristmasMarket));
        assert!(has(&on("DE", 2026, 12, 23), Kind::ChristmasMarket));
        assert!(!has(&on("DE", 2026, 12, 24), Kind::ChristmasMarket));
        assert!(has(&on("AT", 2026, 12, 10), Kind::ChristmasMarket));
        assert!(has(&on_in("FR", "67", 2026, 12, 10), Kind::ChristmasMarket));
        assert!(!has(&on("FR", 2026, 12, 10), Kind::ChristmasMarket), "Paris is not Strasbourg");
        for iso in ["BR", "JP", "AU", "US", "GB", "IN"] {
            for dd in 20..24 {
                assert!(!has(&on(iso, 2026, 12, dd), Kind::ChristmasMarket), "{iso}");
            }
        }
    }

    #[test]
    fn halloween_is_full_light_or_absent_by_country() {
        for iso in ["US", "CA", "IE", "GB"] {
            let h = on(iso, 2026, 10, 31);
            let h = h.iter().find(|x| x.kind == Kind::Halloween).unwrap();
            assert!(h.door_to_door && h.scale == 1.0, "{iso}");
            assert_eq!(h.start_hour(None), 17.0);
        }
        let jp = on("JP", 2026, 10, 31);
        let jp = jp.iter().find(|x| x.kind == Kind::Halloween).unwrap();
        assert!(!jp.door_to_door && jp.scale <= 0.25, "Japan: light");
        assert!(!has(&on("IN", 2026, 10, 31), Kind::Halloween));
        assert!(!has(&on("US", 2026, 10, 30), Kind::Halloween));
    }

    #[test]
    fn carnival_and_easter_dates() {
        // Easter 2026 is 5 April: Shrove Tuesday 17 Feb, Rosenmontag 16 Feb.
        assert!(has(&on("BR", 2026, 2, 17), Kind::Carnival));
        assert!(has(&on("BR", 2026, 2, 13), Kind::Carnival));
        assert!(!has(&on("BR", 2026, 2, 18), Kind::Carnival), "Ash Wednesday");
        assert!(!has(&on("BR", 2026, 2, 12), Kind::Carnival));
        assert!(has(&on_in("DE", "NW", 2026, 2, 16), Kind::Carnival));
        assert!(!has(&on("DE", 2026, 2, 16), Kind::Carnival), "carnival is a Rhineland custom");
        assert!(!has(&on_in("DE", "BY", 2026, 2, 16), Kind::Carnival));
        assert!(has(&on_in("IT", "VE", 2026, 2, 1), Kind::Carnival));
        assert!(!has(&on_in("IT", "VE", 2026, 1, 30), Kind::Carnival));
        assert!(has(&on_in("US", "LA", 2026, 2, 17), Kind::Parade));
        assert!(!has(&on("US", 2026, 2, 17), Kind::Parade));
    }

    #[test]
    fn thanksgiving_parade_and_marathons() {
        assert!(has(&on("US", 2026, 11, 26), Kind::Parade));
        assert!(!has(&on("US", 2026, 11, 19), Kind::Parade));
        assert!(!has(&on("CA", 2026, 11, 26), Kind::Parade));
        // Marathon Sundays, 2026: NYC 1 Nov, London 26 Apr, Berlin 27 Sep, Tokyo 1 Mar.
        for (iso, m, dd) in [("US", 11, 1), ("GB", 4, 26), ("DE", 9, 27), ("JP", 3, 1), ("FR", 4, 12)] {
            let day = d(2026, m, dd);
            assert_eq!(wd(day), 0);
            assert!(has(&customs_on(&Place::new(iso), day, 400_000), Kind::Marathon), "{iso}");
        }
        // Too small a town: no marathon. Always a Sunday, always spring or autumn.
        assert!(!has(&customs_on(&Place::new("US"), d(2026, 11, 1), 40_000), Kind::Marathon));
        for iso in ["US", "GB", "DE", "FR", "JP", "AU", "IN", "BR", "CA", "MX", "ZA", "XX"] {
            let day = marathon_day(iso, 2026).unwrap();
            assert_eq!(wd(day), 0, "{iso}");
        }
    }

    #[test]
    fn every_show_fits_the_renderer_and_the_day() {
        for iso in ["US", "GB", "DE", "FR", "JP", "IN", "BR", "AU", "CA", "MX", "SG", "CN"] {
            for day in d(2026, 1, 1)..d(2027, 1, 1) {
                for x in customs_on(&Place::new(iso), day, 500_000) {
                    let (s, e) = (x.start_hour(Some(21.0)), x.end_hour(Some(21.0)));
                    assert!(s >= 0.0 && e <= 24.0 && s < e, "{iso} {} {s} {e}", x.name);
                    if x.kind == Kind::Fireworks {
                        // City shows 10-20 min; a hanabi taikai an hour at a thinner rate.
                        assert!(x.minutes <= 20.0 || (x.name == "Hanabi taikai" && x.minutes <= 60.0 && x.rate < 0.5), "{}", x.name);
                    }
                }
            }
        }
    }

    #[test]
    fn b211_holiday_table_agrees_with_the_lunisolar_tables() {
        // Where B211's table knows the country, its dates are the ones used;
        // they must match the official-date tables they replace.
        for y in 2020..=2032 {
            assert_eq!(diwali_in(&Place::new("IN"), y), diwali(y), "Diwali {y}");
            for iso in ["SG", "MY"] {
                assert_eq!(lunar_new_year_in(&Place::new(iso), y), lunar_new_year(y), "{iso} LNY {y}");
            }
        }
        // And past the old tables' end, B211's table still answers.
        assert!(lunar_new_year_in(&Place::new("SG"), 2040).is_some());
        assert_eq!(diwali_in(&Place::new("SG"), 2040).map(civil_from_days), Some((2040, 11, 4)));
        assert!(diwali_in(&Place::new("IN"), 2040).is_some(), "India falls back to Singapore's Deepavali");
    }

    #[test]
    fn regions_come_from_b211_coordinates() {
        // The region codes the customs ask for are the ones B211 finds.
        let at = |la, lo| crate::place::region_at(la, lo).unwrap();
        let ed = at(55.95, -3.19);
        assert_eq!(fw(&customs_on(&Place::of(&ed), d(2026, 1, 1), 500_000))[0].name, "Hogmanay");
        let col = at(50.94, 6.96);
        assert!(has(&customs_on(&Place::of(&col), d(2026, 2, 16), 500_000), Kind::Carnival), "Cologne {col:?}");
        let sxb = at(48.58, 7.75);
        assert!(has(&customs_on(&Place::of(&sxb), d(2026, 12, 10), 500_000), Kind::ChristmasMarket), "Strasbourg {sxb:?}");
        let ve = at(45.44, 12.33);
        assert!(has(&customs_on(&Place::of(&ve), d(2026, 2, 10), 500_000), Kind::Carnival), "Venice {ve:?}");
        let nola = at(29.95, -90.07);
        assert!(has(&customs_on(&Place::of(&nola), d(2026, 2, 17), 500_000), Kind::Parade), "New Orleans {nola:?}");
        let lon = at(51.51, -0.13);
        assert_eq!(fw(&customs_on(&Place::of(&lon), d(2026, 1, 1), 500_000))[0].name, "New Year's Eve");
    }

    #[test]
    fn private_rockets_are_fewer_where_the_law_limits_them() {
        let nye = |iso| fw(&on(iso, 2026, 1, 1))[0].private;
        assert_eq!(nye("GB"), 1.0);
        assert!(nye("DE") < 0.7 && nye("NL") < nye("DE"));
        assert!(nye("AU") <= 0.1, "Australia: private fireworks illegal, the harbour show only");
    }

    #[test]
    fn wind_and_storms_hold_a_show_back() {
        assert!(fireworks_allowed(12.0, false));
        assert!(fireworks_allowed(30.0, false));
        assert!(!fireworks_allowed(38.0, false));
        assert!(!fireworks_allowed(5.0, true));
    }
}
