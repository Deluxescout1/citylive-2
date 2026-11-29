//! B207 r2: the recent-weather anomaly for phenology. The last 30 days of
//! daily mean air temperature from Open-Meteo (`past_days`), compared with the
//! place's WorldClim normal, give how much warmer or colder than usual the
//! season has run. A warm March brings the blossom forward; a cold autumn
//! turns the leaves early.
//!
//! Offline-safe: a good response is cached; with no network the cache is used
//! (if it is younger than a week), and with neither the anomaly is `None`
//! (the caller falls back to the plain normal).

use std::fs;
use std::path::Path;

use serde::Deserialize;

use crate::http::HttpClient;
use crate::phenology::Climate;

/// How old a cached series may be before it is no use (ms).
pub const CACHE_MAX_AGE_MS: i64 = 7 * 86_400_000;
/// e-folding time of the weighting, days: the last fortnight counts most,
/// as it does for buds.
const TAU_DAYS: f32 = 12.0;

pub fn url_for(lat: f64, lon: f64) -> String {
    format!(
        "https://api.open-meteo.com/v1/forecast?latitude={lat:.2}&longitude={lon:.2}&daily=temperature_2m_mean&past_days=30&forecast_days=1&timezone=auto"
    )
}

#[derive(Deserialize)]
struct Resp {
    daily: Option<Daily>,
}

#[derive(Deserialize)]
struct Daily {
    time: Vec<String>,
    temperature_2m_mean: Vec<Option<f32>>,
}

/// (day of year, daily mean °C) from a response body, oldest first; days with
/// no value are skipped.
pub fn parse(body: &str) -> Result<Vec<(f32, f32)>, String> {
    let r: Resp = serde_json::from_str(body).map_err(|e| format!("open-meteo past days: {e}"))?;
    let d = r.daily.ok_or("open-meteo past days: no daily block")?;
    let mut out = Vec::new();
    for (t, v) in d.time.iter().zip(d.temperature_2m_mean.iter()) {
        let (Some(v), Some(doy)) = (v, doy_of_iso(t)) else { continue };
        out.push((doy, *v));
    }
    if out.is_empty() {
        return Err("open-meteo past days: empty series".into());
    }
    Ok(out)
}

fn doy_of_iso(s: &str) -> Option<f32> {
    let mut it = s.split('-');
    let y: i32 = it.next()?.parse().ok()?;
    let m: u8 = it.next()?.parse().ok()?;
    let d: u8 = it.next()?.get(..2)?.parse().ok()?;
    Some(crate::phenology::doy_of(&crate::Date::new(y, m, d, 12)))
}

/// The weighted mean of (observed - normal) over the series, °C, the newest
/// days counting most. Clamped to ±6 °C (what `SeasonLook::at_place` accepts).
pub fn anomaly(series: &[(f32, f32)], climate: &Climate) -> Option<f32> {
    let last = series.last()?.0;
    let (mut sum, mut wsum) = (0.0f32, 0.0f32);
    for &(doy, t) in series {
        let age = (last - doy).rem_euclid(365.25);
        let w = (-age / TAU_DAYS).exp();
        sum += w * (t - climate.temp(doy));
        wsum += w;
    }
    (wsum > 0.0).then(|| (sum / wsum).clamp(-6.0, 6.0))
}

/// Fetch, cache and reduce to an anomaly. `now_ms` dates the cache.
pub fn fetch(client: &dyn HttpClient, lat: f64, lon: f64, now_ms: i64, cache_path: &Path) -> Option<f32> {
    let climate = Climate::at(lat, lon);
    if let Ok(body) = client.get(&url_for(lat, lon)) {
        if let Ok(s) = parse(&body) {
            if let Some(parent) = cache_path.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let _ = fs::write(cache_path, format!("{now_ms}\n{lat:.2},{lon:.2}\n{body}"));
            return anomaly(&s, &climate);
        }
    }
    let cached = fs::read_to_string(cache_path).ok()?;
    let mut lines = cached.splitn(3, '\n');
    let stamp: i64 = lines.next()?.trim().parse().ok()?;
    let place = lines.next()?.trim().to_string();
    let body = lines.next()?;
    if now_ms - stamp > CACHE_MAX_AGE_MS || place != format!("{lat:.2},{lon:.2}") {
        return None;
    }
    anomaly(&parse(body).ok()?, &climate)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::tests::MapClient;

    fn body(start_doy_date: (i32, u8, u8), days: usize, temp: impl Fn(usize) -> f32) -> String {
        // Build "YYYY-MM-DD" strings from a start date by stepping days.
        const CUM: [u32; 13] = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334, 365];
        let (y, m, d) = start_doy_date;
        let start = CUM[m as usize - 1] + d as u32;
        let mut times = Vec::new();
        let mut vals = Vec::new();
        for i in 0..days {
            let doy = (start + i as u32 - 1) % 365 + 1;
            let mm = (1..=12).find(|&k| doy <= CUM[k]).unwrap();
            times.push(format!("\"{y}-{mm:02}-{:02}\"", doy - CUM[mm - 1]));
            vals.push(format!("{:.1}", temp(i)));
        }
        format!(
            "{{\"latitude\":51.5,\"daily_units\":{{\"temperature_2m_mean\":\"°C\"}},\"daily\":{{\"time\":[{}],\"temperature_2m_mean\":[{}]}}}}",
            times.join(","),
            vals.join(",")
        )
    }

    fn tmp(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join("citylive-world-test").join(format!(
            "{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        std::fs::create_dir_all(&d).unwrap();
        d.join("recent.json")
    }

    #[test]
    fn a_normal_month_has_no_anomaly_and_a_warm_one_does() {
        let c = Climate::at(51.5, -0.12);
        let normal = parse(&body((2026, 3, 1), 31, |i| c.temp(60.0 + i as f32))).unwrap();
        assert!(anomaly(&normal, &c).unwrap().abs() < 0.2);
        let warm = parse(&body((2026, 3, 1), 31, |i| c.temp(60.0 + i as f32) + 3.0)).unwrap();
        assert!((anomaly(&warm, &c).unwrap() - 3.0).abs() < 0.2);
        let hot = parse(&body((2026, 3, 1), 31, |i| c.temp(60.0 + i as f32) + 20.0)).unwrap();
        assert_eq!(anomaly(&hot, &c), Some(6.0), "clamped");
    }

    #[test]
    fn recent_days_count_most() {
        let c = Climate::at(51.5, -0.12);
        // Cold for three weeks, then a warm last ten days.
        let s = parse(&body((2026, 3, 1), 31, |i| c.temp(60.0 + i as f32) + if i > 20 { 4.0 } else { -2.0 })).unwrap();
        let a = anomaly(&s, &c).unwrap();
        let plain = (21.0 * -2.0 + 10.0 * 4.0) / 31.0;
        assert!(a > plain + 0.5, "weighted {a} vs plain mean {plain}");
    }

    #[test]
    fn fetch_caches_and_falls_back_offline() {
        let cache = tmp("recent");
        let c = Climate::at(51.5, -0.12);
        let b = body((2026, 3, 1), 31, |i| c.temp(60.0 + i as f32) + 2.0);
        let client = MapClient::new().ok(&url_for(51.5, -0.12), &b);
        let now = 1_775_000_000_000;
        let a = fetch(&client, 51.5, -0.12, now, &cache).unwrap();
        assert!((a - 2.0).abs() < 0.2);
        // Offline: the cache serves the same answer.
        let off = MapClient::new();
        assert_eq!(fetch(&off, 51.5, -0.12, now + 86_400_000, &cache), Some(a));
        // A week and more later, or somewhere else, the cache is no use.
        assert_eq!(fetch(&off, 51.5, -0.12, now + 8 * 86_400_000, &cache), None);
        assert_eq!(fetch(&off, 40.0, -74.0, now, &cache), None);
    }

    #[test]
    fn a_broken_body_is_not_cached() {
        let cache = tmp("recent-bad");
        let client = MapClient::new().ok(&url_for(51.5, -0.12), "{\"error\":true}");
        assert_eq!(fetch(&client, 51.5, -0.12, 0, &cache), None);
        assert!(!cache.exists());
    }
}
