//! B211: local civil time and daylight saving, from the IANA tz database bundled
//! in the binary (`jiff`, public domain data). The sim's calendar and the day's
//! clock follow the *place's* zone, not whatever the PC's zone is, and the day a
//! zone changes its clock the city knows it.

use crate::model::Date;
use jiff::tz::TimeZone;
use jiff::Timestamp;

/// Local time at an instant in a zone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalTime {
    pub date: Date,
    pub minute: u8,
    /// Seconds east of UTC at this instant.
    pub offset_s: i32,
    pub dst: bool,
}

fn zone(name: &str) -> Option<TimeZone> {
    TimeZone::get(name).ok()
}

/// Local time in `zone` at `ms` (Unix milliseconds). `None` for an unknown zone.
pub fn local(zone_name: &str, ms: i64) -> Option<LocalTime> {
    let tz = zone(zone_name)?;
    let ts = Timestamp::from_millisecond(ms).ok()?;
    let info = tz.to_offset_info(ts);
    let dst = info.dst().is_dst();
    let off = info.offset().seconds();
    let z = ts.to_zoned(tz.clone());
    Some(LocalTime {
        date: Date::new(i32::from(z.year()), z.month() as u8, z.day() as u8, z.hour() as u8),
        minute: z.minute() as u8,
        offset_s: off,
        dst,
    })
}

/// The UTC instant (Unix ms) of a local civil date and time in a zone. For a time
/// that does not exist (the hour skipped when clocks go forward) jiff gives the
/// instant after the gap, and for an ambiguous one the earlier.
pub fn utc_ms(zone_name: &str, y: i32, m: u8, d: u8, hh: u8, mm: u8) -> Option<i64> {
    let tz = zone(zone_name)?;
    let z = jiff::civil::date(y as i16, m as i8, d as i8).at(hh as i8, mm as i8, 0, 0).to_zoned(tz).ok()?;
    Some(z.timestamp().as_millisecond())
}

/// One change of the clocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DstChange {
    /// The instant (Unix ms) the clocks changed.
    pub at_ms: i64,
    /// Clocks went forward (spring) rather than back (autumn).
    pub forward: bool,
    /// Change of the UTC offset in seconds (3600 for a normal hour; 1800 at Lord Howe).
    pub delta_s: i32,
}

/// Every change of the UTC offset in a zone during a calendar year (local).
/// Empty for zones with no daylight saving (Tokyo, Phoenix).
pub fn changes_in_year(zone_name: &str, year: i32) -> Vec<DstChange> {
    let Some(tz) = zone(zone_name) else { return Vec::new() };
    let Ok(start) = jiff::civil::date(year as i16, 1, 1).at(0, 0, 0, 0).to_zoned(tz.clone()) else { return Vec::new() };
    let Ok(end) = jiff::civil::date(year as i16 + 1, 1, 1).at(0, 0, 0, 0).to_zoned(tz.clone()) else { return Vec::new() };
    let (s, e) = (start.timestamp(), end.timestamp());
    let mut out = Vec::new();
    let mut prev = tz.to_offset_info(s).offset().seconds();
    for t in tz.following(s) {
        if t.timestamp() >= e {
            break;
        }
        let now = t.offset().seconds();
        if now != prev {
            out.push(DstChange { at_ms: t.timestamp().as_millisecond(), forward: now > prev, delta_s: now - prev });
        }
        prev = now;
    }
    out
}

/// The change that happens during local civil day `y-m-d`, if any.
pub fn change_on(zone_name: &str, y: i32, m: u8, d: u8) -> Option<DstChange> {
    changes_in_year(zone_name, y).into_iter().find(|c| {
        local(zone_name, c.at_ms).map_or(false, |l| l.date.year == y && l.date.month == m && l.date.day == d)
    })
}

/// The chronicle line for the morning after a change of the clocks: the change
/// happened in the last 24 hours before `ms`. `None` on an ordinary day.
pub fn chronicle_line(zone_name: &str, ms: i64) -> Option<String> {
    let l = local(zone_name, ms)?;
    let prev_year = l.date.year - 1;
    let recent = changes_in_year(zone_name, l.date.year)
        .into_iter()
        .chain(changes_in_year(zone_name, prev_year).into_iter().rev().take(1))
        .find(|c| ms >= c.at_ms && ms - c.at_ms < 24 * 3_600_000)?;
    let mins = recent.delta_s.abs() / 60;
    let amount = if mins == 60 { "an hour".to_string() } else { format!("{mins} minutes") };
    Some(if recent.forward {
        format!("Clocks went forward {amount} last night")
    } else {
        format!("Clocks went back {amount} last night")
    })
}

/// Hours the commute is shifted against the sun on the day of a change: after
/// clocks go forward people still leave at the same *clock* time, so the sun is an
/// hour "earlier" relative to them. Returned as the offset to subtract from the
/// solar hour; zero on an ordinary day.
pub fn commute_shift_hours(zone_name: &str, y: i32, m: u8, d: u8) -> f64 {
    change_on(zone_name, y, m, d).map_or(0.0, |c| f64::from(c.delta_s) / 3600.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ymd(zone: &str, ms: i64) -> (i32, u8, u8, u8, u8) {
        let l = local(zone, ms).unwrap();
        (l.date.year, l.date.month, l.date.day, l.date.hour, l.minute)
    }

    /// 2026 transition instants (UTC) from tzdb itself:
    /// London 29 Mar 01:00Z and 25 Oct 01:00Z; New York 8 Mar 07:00Z and 1 Nov 06:00Z;
    /// Sydney 4 Apr 16:00Z (3 Apr 2026 in AEDT -> AEST at 03:00 local, 5 Apr 02:00 UTC+11...)
    #[test]
    fn dst_instants_2026_match_tzdb() {
        let utc = |y: i32, mo: i32, d: i32, h: i64| crate::model::days_from_civil(y, mo, d) * 86_400_000 + h * 3_600_000;
        let c = changes_in_year("Europe/London", 2026);
        assert_eq!(c.len(), 2);
        assert_eq!((c[0].at_ms, c[0].forward), (utc(2026, 3, 29, 1), true));
        assert_eq!((c[1].at_ms, c[1].forward), (utc(2026, 10, 25, 1), false));
        let c = changes_in_year("America/New_York", 2026);
        assert_eq!((c[0].at_ms, c[1].at_ms), (utc(2026, 3, 8, 7), utc(2026, 11, 1, 6)));
        // Sydney: back on first Sunday of April (3am AEDT = 16:00Z Sat 4th... ), forward in October.
        let c = changes_in_year("Australia/Sydney", 2026);
        assert_eq!(c.len(), 2);
        assert_eq!((c[0].at_ms, c[0].forward), (utc(2026, 4, 4, 16), false));
        assert_eq!((c[1].at_ms, c[1].forward), (utc(2026, 10, 3, 16), true));
        // Santiago: Chile moved to winter time on the first Saturday of April (04:00Z/03:00Z) and back in September.
        let c = changes_in_year("America/Santiago", 2026);
        assert_eq!(c.len(), 2, "Santiago: {c:?}");
        assert_eq!((c[0].at_ms, c[0].forward), (utc(2026, 4, 5, 3), false));
        assert_eq!((c[1].at_ms, c[1].forward), (utc(2026, 9, 6, 4), true));
        assert!(changes_in_year("Asia/Tokyo", 2026).is_empty());
        assert!(changes_in_year("America/Phoenix", 2026).is_empty());
    }

    #[test]
    fn local_to_utc_round_trips_and_follows_dst() {
        // 07:30 in London: 07:30Z in winter, 06:30Z in summer (the morning after the change too).
        let utc = |y: i32, mo: i32, d: i32, h: i64, mi: i64| crate::model::days_from_civil(y, mo, d) * 86_400_000 + h * 3_600_000 + mi * 60_000;
        assert_eq!(utc_ms("Europe/London", 2026, 3, 28, 7, 30), Some(utc(2026, 3, 28, 7, 30)));
        assert_eq!(utc_ms("Europe/London", 2026, 3, 29, 7, 30), Some(utc(2026, 3, 29, 6, 30)));
        assert_eq!(ymd("Europe/London", utc_ms("Europe/London", 2026, 3, 29, 7, 30).unwrap()), (2026, 3, 29, 7, 30));
    }

    #[test]
    fn local_time_follows_the_zone() {
        let utc = |y: i32, mo: i32, d: i32, h: i64| crate::model::days_from_civil(y, mo, d) * 86_400_000 + h * 3_600_000;
        assert_eq!(ymd("Europe/London", utc(2026, 7, 1, 12)), (2026, 7, 1, 13, 0));
        assert_eq!(ymd("Europe/London", utc(2026, 1, 1, 12)), (2026, 1, 1, 12, 0));
        assert_eq!(ymd("Asia/Tokyo", utc(2026, 7, 1, 20)), (2026, 7, 2, 5, 0));
        assert!(local("Nowhere/Land", 0).is_none());
    }

    #[test]
    fn the_morning_after_the_clocks_change_has_a_chronicle_line() {
        let utc = |y: i32, mo: i32, d: i32, h: i64| crate::model::days_from_civil(y, mo, d) * 86_400_000 + h * 3_600_000;
        assert_eq!(
            chronicle_line("Europe/London", utc(2026, 3, 29, 7)).as_deref(),
            Some("Clocks went forward an hour last night")
        );
        assert_eq!(
            chronicle_line("Europe/London", utc(2026, 10, 25, 7)).as_deref(),
            Some("Clocks went back an hour last night")
        );
        assert!(chronicle_line("Europe/London", utc(2026, 3, 31, 7)).is_none());
        assert!(chronicle_line("Asia/Tokyo", utc(2026, 3, 29, 7)).is_none());
        assert_eq!(change_on("Europe/London", 2026, 3, 29).map(|c| c.forward), Some(true));
        assert!(change_on("Europe/London", 2026, 3, 30).is_none());
    }
}
