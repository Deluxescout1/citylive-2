//! The weekly path end to end: a fetcher that serves the saved files instead
//! of the network, the sign it builds, the cache it writes and the sign the
//! boards read back with no fetch at all.

use fuelprice::{bundled_sign, refresh_due, refresh_with, sign_for, Fetch, Place, SourceKind, ALL_COUNTRIES};
use std::cell::RefCell;
use std::path::PathBuf;

/// 2026-11-19T00:00:00Z — the day the fixtures were saved.
const NOW: i64 = 1_795_046_400;

/// Serves the fixtures by matching the URL the source module asks for. Every
/// request is recorded, so a test can prove a bundled country fetches nothing.
struct Fixtures {
    urls: RefCell<Vec<String>>,
}

impl Fixtures {
    fn new() -> Self {
        Self { urls: RefCell::new(Vec::new()) }
    }

    fn asked(&self) -> Vec<String> {
        self.urls.borrow().clone()
    }
}

impl Fetch for Fixtures {
    fn get_text(&self, url: &str) -> Result<String, String> {
        self.urls.borrow_mut().push(url.to_string());
        let body = if url.ends_with(".csv") {
            include_str!("../fixtures/uk-weekly.csv")
        } else if url.contains("pet_pri_gnd_a_epmr") {
            include_str!("../fixtures/eia-regular.html")
        } else if url.contains("pet_pri_gnd_a_epmp") {
            include_str!("../fixtures/eia-premium.html")
        } else if url.contains("weekly-oil-bulletin_en") {
            include_str!("../fixtures/eu-bulletin-page.html")
        } else if url.contains("productID=1") {
            include_str!("../fixtures/canada-regular.html")
        } else if url.contains("productID=3") {
            include_str!("../fixtures/canada-premium.html")
        } else if url.contains("weekly-road-fuel-prices") {
            include_str!("../fixtures/uk-statistics-page.html")
        } else {
            return Err(format!("Fixtures: no file for {url}"));
        };
        Ok(body.to_string())
    }

    fn get_bytes(&self, url: &str) -> Result<Vec<u8>, String> {
        self.urls.borrow_mut().push(url.to_string());
        if url.contains(".xlsx") {
            Ok(include_bytes!("../fixtures/eu-wob-with-taxes.xlsx").to_vec())
        } else {
            Err(format!("Fixtures: no file for {url}"))
        }
    }
}

/// A cache file nobody else uses; the test owns it and removes it first.
fn tmp_cache(tag: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("citylive-fuelprice-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_file(&p);
    p
}

fn place(lat: f64, lon: f64, name: &str, country: &str, region: Option<&str>, city: Option<&str>) -> Place {
    Place::with_parts(
        lat,
        lon,
        name,
        Some(country.to_string()),
        region.map(str::to_string),
        city.map(str::to_string),
    )
}

#[test]
fn the_us_path_uses_the_city_the_eia_prices() {
    let cache = tmp_cache("us");
    let f = Fixtures::new();
    let here = place(29.76, -95.37, "Houston, Texas, United States", "US", Some("Texas"), Some("Houston"));
    let sign = refresh_with(&f, &here, &cache, NOW).expect("US refresh");
    assert_eq!(sign.country, "US");
    assert_eq!(sign.area, "Houston", "the city the EIA publishes");
    assert_eq!(sign.date, "2026-11-16");
    assert_eq!(sign.currency, "USD");
    assert!(sign.prices[0] > 2.0 && sign.prices[0] < 8.0, "regular {}", sign.prices[0]);
    assert!(sign.prices[1] > sign.prices[0], "premium {} > regular {}", sign.prices[1], sign.prices[0]);
    assert!(sign.source.contains("public domain"), "licence in the source line: {}", sign.source);
    // The cache now answers on its own, with no fetcher at all.
    assert_eq!(sign_for(&here, &cache), sign, "the cache answers the boards");
    let _ = std::fs::remove_file(&cache);
}

#[test]
fn the_us_path_falls_back_to_the_padd_when_the_state_has_no_weekly_price() {
    let cache = tmp_cache("padd");
    let f = Fixtures::new();
    let here = place(32.08, -81.09, "Savannah, Georgia, United States", "US", Some("Georgia"), Some("Savannah"));
    let sign = refresh_with(&f, &here, &cache, NOW).expect("US refresh");
    assert_eq!(sign.area, "Lower Atlantic (PADD 1C)", "Georgia's sub-PADD");
    let _ = std::fs::remove_file(&cache);
}

#[test]
fn the_french_path_uses_the_oil_bulletin() {
    let cache = tmp_cache("fr");
    let f = Fixtures::new();
    let here = place(48.86, 2.35, "Paris, Île-de-France, France", "FR", None, Some("Paris"));
    let sign = refresh_with(&f, &here, &cache, NOW).expect("EU refresh");
    assert_eq!(sign.country, "FR");
    assert_eq!(sign.area, "France");
    assert_eq!(sign.date, "2026-11-16");
    assert_eq!(sign.currency, "EUR");
    assert_eq!(sign.grades, ["SUPER", "DIESEL"]);
    assert!((sign.prices[0] - 2.04811).abs() < 1e-6, "€{} per litre", sign.prices[0]);
    assert!((sign.prices[1] - 2.1229).abs() < 1e-6, "€{} per litre", sign.prices[1]);
    assert!(sign.source.contains("CC BY 4.0"), "{}", sign.source);
    // The workbook is the only binary fetch.
    let urls = f.asked();
    assert!(urls.iter().any(|u| u.contains("weekly-oil-bulletin_en")));
    assert!(urls.iter().any(|u| u.contains(".xlsx")));
    assert_eq!(urls.len(), 2, "page then workbook: {urls:?}");
    let _ = std::fs::remove_file(&cache);
}

#[test]
fn the_uk_path_uses_the_government_csv() {
    let cache = tmp_cache("gb");
    let f = Fixtures::new();
    let here = place(51.5, -0.12, "London, England, United Kingdom", "GB", Some("England"), Some("London"));
    let sign = refresh_with(&f, &here, &cache, NOW).expect("UK refresh");
    assert_eq!(sign.country, "GB");
    assert_eq!(sign.date, "2026-11-16");
    assert_eq!(sign.currency, "GBP");
    assert!((sign.prices[0] - 1.6707).abs() < 1e-9, "{}", sign.prices[0]);
    assert!(sign.source.contains("Open Government Licence"), "{}", sign.source);
    let _ = std::fs::remove_file(&cache);
}

#[test]
fn the_canadian_path_asks_for_the_year_it_wants() {
    let cache = tmp_cache("ca");
    let f = Fixtures::new();
    let here = place(43.65, -79.38, "Toronto, Ontario, Canada", "CA", Some("Ontario"), Some("Toronto"));
    let sign = refresh_with(&f, &here, &cache, NOW).expect("CA refresh");
    assert_eq!(sign.country, "CA");
    assert_eq!(sign.area, "Toronto", "the city column the page carries");
    assert_eq!(sign.date, "2026-11-18", "the daily Canadian figure");
    assert_eq!(sign.currency, "CAD");
    assert!(sign.prices[0] > 1.0 && sign.prices[0] < 3.0, "{}", sign.prices[0]);
    let urls = f.asked();
    assert_eq!(urls.len(), 2, "{urls:?}");
    assert!(urls[0].contains("priceYear=2026"), "{}", urls[0]);
    assert!(urls[1].contains("productID=3"), "{}", urls[1]);
    let _ = std::fs::remove_file(&cache);
}

#[test]
fn a_bundled_country_fetches_nothing() {
    let cache = tmp_cache("au");
    let f = Fixtures::new();
    let here = place(-33.87, 151.21, "Sydney, New South Wales, Australia", "AU", None, Some("Sydney"));
    let sign = refresh_with(&f, &here, &cache, NOW).expect("bundled refresh");
    assert_eq!(sign.country, "AU");
    assert!(f.asked().is_empty(), "a country with no live source fetches nothing: {:?}", f.asked());
    assert_eq!(sign.date, "2026-11-15");
    assert!(sign.source.contains("Australian Institute of Petroleum"), "{}", sign.source);
    // And the cache records it so the weekly check is quiet until next week.
    assert!(!refresh_due(NOW, &here, &cache), "just refreshed");
    assert!(refresh_due(NOW + 8 * 24 * 3600, &here, &cache), "a week later");
    let _ = std::fs::remove_file(&cache);
}

#[test]
fn the_refresh_is_weekly_and_follows_the_country() {
    let cache = tmp_cache("due");
    assert!(refresh_due(NOW, &place(40.7, -74.0, "New York, US", "US", None, None), &cache), "no cache yet");

    let f = Fixtures::new();
    let us = place(40.7, -74.0, "New York, US", "US", Some("New York"), Some("New York"));
    refresh_with(&f, &us, &cache, NOW).expect("US refresh");
    assert!(!refresh_due(NOW + 6 * 24 * 3600, &us, &cache), "six days later it waits");
    assert!(refresh_due(NOW + 8 * 24 * 3600, &us, &cache), "eight days later it runs");

    // A holiday in France: the cached US figure must not be shown for France,
    // so the refresh is due at once.
    let fr = place(48.86, 2.35, "Paris, FR", "FR", None, None);
    assert!(refresh_due(NOW + 60, &fr, &cache), "another country is due at once");
    let _ = std::fs::remove_file(&cache);
}

#[test]
fn a_place_nobody_can_place_shows_the_built_in_place() {
    let cache = tmp_cache("none");
    let f = Fixtures::new();
    let here = Place::new(51.48, 0.0, "Greenwich, London");
    // No country anywhere: the refresh refuses rather than fetching the wrong
    // country, and the boards show the product's own built-in place (D16).
    assert!(refresh_with(&f, &here, &cache, NOW).is_err());
    assert!(f.asked().is_empty());
    let shown = sign_for(&here, &cache);
    assert_eq!(shown.country, "GB");
    assert_eq!(shown, bundled_sign("GB"));
    let _ = std::fs::remove_file(&cache);
}

#[test]
fn every_country_in_the_table_answers_from_the_bundled_offline_path() {
    let cache = tmp_cache("bundle");
    for c in ALL_COUNTRIES {
        let sign = bundled_sign(c.iso2);
        assert_eq!(sign.country, c.iso2, "{} has no bundled row", c.name);
        assert_eq!(sign.currency, c.currency);
        assert_eq!(sign.unit, c.unit);
        assert!(sign.prices[0] > 0.0 && sign.prices[1] > 0.0, "{}", c.name);
        assert_eq!(sign.date.len(), 10, "{}: a dated row", c.name);
        assert!(sign.source.contains("https://") || c.source == SourceKind::Bundled, "{} cites its source", c.name);
        // A place with only this country's name still resolves to this row.
        let here = Place::new(0.0, 0.0, format!("Somewhere, {}", c.name));
        assert_eq!(sign_for(&here, &cache).country, c.iso2, "{}`, by name", c.name);
    }
    let _ = std::fs::remove_file(&cache);
}
