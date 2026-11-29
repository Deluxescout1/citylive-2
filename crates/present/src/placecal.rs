//! B211: the city's real calendar: which country and region it stands in, which
//! time zone, and what today is there (public holiday, school out, shops shut).
//! Pure glue over `world::{place, civil, pubhol, school}`; no I/O.

use world::{civil, place, pubhol, school, Date, Region};

#[derive(Clone, Debug, Default)]
pub struct PlaceCalendar {
    /// Where the holidays are kept: the user's override, else the point's country.
    pub region: Region,
    /// IANA zone for the local civil clock; `None` falls back to the solar hour.
    pub zone: Option<String>,
    /// The place is set by hand ("GB-ENG" in the settings), not from the location.
    pub overridden: bool,
}

/// "GB", "GB-ENG", "de-by" -> region.
pub fn parse_override(s: &str) -> Option<Region> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    let (cc, sub) = s.split_once('-').unwrap_or((s, ""));
    let cc = cc.trim();
    if cc.len() == 2 {
        return Some(Region::new(cc, &sub.trim().to_ascii_uppercase()));
    }
    place::country_code(s).map(|c| Region::new(c, ""))
}

impl PlaceCalendar {
    /// From the settings' override (may be empty) and the city's coordinates.
    pub fn resolve(override_: &str, lat: f64, lon: f64) -> Self {
        let at = place::region_at(lat, lon);
        let (region, overridden) = match parse_override(override_) {
            Some(r) => (r, true),
            None => (at.clone().unwrap_or_default(), false),
        };
        // The zone is the point's own country's nearest zone; an override that
        // names another country takes that country's nearest zone to the point.
        let zone = place::zone_near(&region.country, lat, lon).map(str::to_string);
        Self { region, zone, overridden }
    }

    /// Local civil date and hour at `ms`, from the zone when there is one.
    pub fn local(&self, ms: i64) -> Option<civil::LocalTime> {
        civil::local(self.zone.as_deref()?, ms)
    }

    /// The civil clock hour (0..24, fractional) the town lives by; solar hour
    /// (mean, from the longitude) when no zone is known.
    pub fn civil_hour(&self, ms: i64, lon: f64) -> f32 {
        match self.local(ms) {
            Some(l) => f32::from(l.date.hour) + f32::from(l.minute) / 60.0,
            None => {
                let t = ms as f64 / 1000.0 + lon / 15.0 * 3600.0;
                (t.rem_euclid(86400.0) / 3600.0) as f32
            }
        }
    }

    /// B280 + B211: [`Self::civil_hour`] right now, to the millisecond and in
    /// an f64 (the smooth clock `Sim::follow_real_clock` needs). The zone's
    /// offset is read at the whole minute (offsets are whole minutes), then
    /// added to the exact UTC time.
    pub fn civil_hour_now(&self, lon: f64) -> f64 {
        use std::time::{SystemTime, UNIX_EPOCH};
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);
        let minute = (now / 60.0).floor() * 60.0;
        let utc_h = (minute.rem_euclid(86400.0)) / 3600.0;
        let off = self.civil_hour((minute * 1000.0) as i64, lon) as f64 - utc_h;
        (now / 3600.0 + off).rem_euclid(24.0)
    }

    /// What the real calendar says about a local date.
    pub fn rules(&self, lat: f64, date: &Date) -> sim::DayRules {
        let (y, m, d) = (date.year, date.month, date.day);
        let dow = date.weekday() as u8;
        let public = pubhol::is_public(&self.region, y, m, d);
        let school_off = school::school_holiday(&self.region, lat, y, m, d).holiday;
        sim::DayRules { weekday: dow, public_holiday: public, shops_shut: pubhol::shops_shut(&self.region, y, m, d), school_off }
    }

    /// The settings line.
    pub fn describe(&self, lat: f64) -> String {
        if self.region.is_empty() {
            return "Holidays: unknown place (the old calendar)".to_string();
        }
        format!("Holidays: {}{}\n{}", self.region.label(), if self.overridden { " (set by hand)" } else { "" }, school::describe(&self.region, lat))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_german_sunday_has_shops_shut_and_a_uk_bank_holiday_is_a_holiday() {
        let de = PlaceCalendar::resolve("", 48.1351, 11.582);
        assert_eq!(de.region, Region::new("DE", "BY"));
        assert!(matches!(de.zone.as_deref(), Some("Europe/Berlin" | "Europe/Zurich")), "same rules: {:?}", de.zone);
        let sun = de.rules(48.1, &Date::new(2026, 10, 25, 12));
        assert!(sun.shops_shut && sun.weekday == 0);
        let gb = PlaceCalendar::resolve("", 51.5074, -0.1278);
        let bh = gb.rules(51.5, &Date::new(2026, 5, 4, 8));
        assert!(bh.public_holiday && !bh.shops_shut && bh.weekday == 1);
        assert_eq!(bh.effective_weekday(), 6, "a bank holiday Monday: no commute, shops open");
        let us = PlaceCalendar::resolve("", 40.758, -73.9855);
        let school = us.rules(40.7, &Date::new(2026, 10, 13, 8));
        assert!(!school.school_off && !school.public_holiday);
        assert!(us.rules(40.7, &Date::new(2026, 7, 15, 8)).school_off);
    }

    #[test]
    fn the_override_wins_and_the_clock_follows_the_zone() {
        assert_eq!(parse_override("gb-eng"), Some(Region::new("GB", "ENG")));
        assert_eq!(parse_override("Germany"), Some(Region::new("DE", "")));
        assert_eq!(parse_override(""), None);
        let c = PlaceCalendar::resolve("DE-BY", 51.5, -0.12);
        assert!(c.overridden && c.region.country == "DE");
        // London, 08:00 local on 1 July 2026 is 07:00 UTC; the clock says 8.
        let ms = world::model::days_from_civil(2026, 7, 1) * 86_400_000 + 7 * 3_600_000;
        let l = PlaceCalendar::resolve("", 51.5074, -0.1278);
        assert_eq!(l.civil_hour(ms, -0.12), 8.0);
    }
}
