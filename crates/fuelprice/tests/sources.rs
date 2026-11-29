//! Every source parser, against the saved copy of what that source returned
//! (`fixtures/`, fetched 2026-11-19). No network, no clock, no temp files.

use fuelprice::sources::{parse_canada, parse_eia, parse_eu_workbook, parse_uk_csv};
use fuelprice::{country, Place, SourceKind};

const EIA_REGULAR: &str = include_str!("../fixtures/eia-regular.html");
const EIA_PREMIUM: &str = include_str!("../fixtures/eia-premium.html");
const EU_PAGE: &str = include_str!("../fixtures/eu-bulletin-page.html");
const EU_XLSX: &[u8] = include_bytes!("../fixtures/eu-wob-with-taxes.xlsx");
const UK_PAGE: &str = include_str!("../fixtures/uk-statistics-page.html");
const UK_CSV: &str = include_str!("../fixtures/uk-weekly.csv");
const CA_REGULAR: &str = include_str!("../fixtures/canada-regular.html");
const CA_PREMIUM: &str = include_str!("../fixtures/canada-premium.html");

// ----------------------------------------------------------------------- US

#[test]
fn eia_regular_table_has_the_week_and_every_kind_of_area() {
    let t = parse_eia(EIA_REGULAR).expect("regular table parses");
    assert_eq!(t.date, "2026-11-16", "the newest week column");
    assert_eq!(t.get("U.S."), Some(3.805), "the national regular price");
    assert_eq!(t.get("California"), Some(5.387), "a state with its own weekly");
    // PADDs, sub-PADDs, states and cities all live in the same table.
    for area in [
        "East Coast (PADD1)",
        "New England (PADD 1A)",
        "Lower Atlantic (PADD 1C)",
        "Midwest (PADD 2)",
        "Gulf Coast (PADD 3)",
        "Rocky Mountain (PADD 4)",
        "West Coast (PADD 5)",
        "Texas",
        "Washington",
        "New York City",
        "Seattle",
    ] {
        let v = t.get(area).unwrap_or_else(|| panic!("{area} missing"));
        assert!(v > 1.0 && v < 20.0, "{area} = {v} is not a US pump price");
    }
    assert_eq!(t.rows.len(), 29, "29 areas: US + PADDs + states + cities (the two section headings are not areas)");
}

#[test]
fn eia_premium_table_is_the_same_week() {
    let t = parse_eia(EIA_PREMIUM).expect("premium table parses");
    assert_eq!(t.date, "2026-11-16");
    let regular = parse_eia(EIA_REGULAR).unwrap();
    for (area, _) in &regular.rows {
        let r = regular.get(area).unwrap();
        let p = t.get(area);
        if let Some(p) = p {
            assert!(p >= r, "premium {area} ({p}) is never below regular ({r})");
        }
    }
}

#[test]
fn the_us_area_follows_the_place() {
    let city = Place::with_parts(
        29.76,
        -95.37,
        "Houston, Texas, United States",
        Some("US".into()),
        Some("Texas".into()),
        Some("Houston".into()),
    );
    assert_eq!(fuelprice::sources::us_area(&city), "Houston");

    let state = Place::with_parts(
        32.8,
        -83.6,
        "Macon, Georgia, United States",
        Some("US".into()),
        Some("Georgia".into()),
        Some("Macon".into()),
    );
    assert_eq!(fuelprice::sources::us_area(&state), "Lower Atlantic (PADD 1C)");

    // A service that only knows the two-letter code of the state, and a city
    // the EIA prices weekly: the city is the more local figure.
    let code = Place::with_parts(37.77, -122.42, "San Francisco, US", Some("US".into()), Some("CA".into()), None);
    assert_eq!(fuelprice::sources::us_area(&code), "San Francisco");
    let state = Place::with_parts(37.77, -122.42, "Vacaville, US", Some("US".into()), Some("CA".into()), Some("Vacaville".into()));
    assert_eq!(fuelprice::sources::us_area(&state), "California");
    // No country, no service: the name alone still gives the state.
    let by_name = Place::new(37.77, -122.42, "Vacaville, California");
    assert_eq!(fuelprice::sources::us_area(&by_name), "California");

    // Nothing but a coordinate: the country's own average, not a guess.
    let bare = Place::new(39.0, -105.0, "39.00N, 105.00W");
    assert_eq!(fuelprice::sources::us_area(&bare), "U.S.");
}

// ----------------------------------------------------------------------- EU

#[test]
fn the_bulletin_page_points_at_this_week_workbook() {
    let href = fuelprice::sources::find_eu_workbook(EU_PAGE).expect("workbook link");
    assert!(
        href.starts_with("https://energy.ec.europa.eu/document/download/"),
        "an absolute link on the Commission's host, got {href}"
    );
    assert!(href.contains("with%20Taxes"), "the prices-with-taxes file, got {href}");
}

#[test]
fn the_workbook_carries_the_week_and_every_member_state() {
    let (date, rows) = parse_eu_workbook(EU_XLSX).expect("workbook parses");
    assert_eq!(date, "2026-11-16", "the Excel serial in A2 is the Monday");
    assert!(rows.len() >= 27, "at least the EU-27, got {}", rows.len());
    let find = |name: &str| rows.iter().find(|(n, _, _)| n == name).cloned();
    let (fr, de, nl) = (find("France").expect("France"), find("Germany").expect("Germany"), find("Netherlands").expect("Netherlands"));
    // The bulletin quotes euros per 1000 litres.
    assert!((fr.1 - 2048.11).abs() < 0.01, "France super 95 = {}", fr.1);
    assert!((de.1 - 2030.0).abs() < 0.01, "Germany super 95 = {}", de.1);
    assert!((fr.2 - 2122.9).abs() < 0.01, "France diesel = {}", fr.2);
    assert!(nl.1 > 1000.0);
    for (name, s95, diesel) in &rows {
        assert!(*s95 > 500.0 && *s95 < 5000.0, "{name} super 95 = {s95}");
        assert!(*diesel > 500.0 && *diesel < 5000.0, "{name} diesel = {diesel}");
    }
}

// ----------------------------------------------------------------------- UK

#[test]
fn the_uk_statistics_page_points_at_the_current_csv() {
    let href = fuelprice::sources::find_uk_csv(UK_PAGE).expect("csv link");
    assert!(
        href.starts_with("https://assets.publishing.service.gov.uk/"),
        "the file, not the preview page, got {href}"
    );
    assert!(href.to_ascii_lowercase().contains("2018"), "the current series, got {href}");
}

#[test]
fn the_uk_csv_gives_pounds_per_litre() {
    let (date, petrol, diesel) = parse_uk_csv(UK_CSV).expect("csv parses");
    assert_eq!(date, "2026-11-16");
    assert!((petrol - 1.6707).abs() < 1e-9, "unleaded = {petrol}");
    assert!((diesel - 1.9677).abs() < 1e-9, "diesel = {diesel}");
}

// ---------------------------------------------------------------------- CA

#[test]
fn the_canadian_tables_give_cents_per_litre_by_city() {
    let reg = parse_canada(CA_REGULAR).expect("regular parses");
    assert_eq!(reg.date, "2026-11-18", "the newest day, not the oldest");
    assert_eq!(reg.get("Canada"), Some(1.524), "152.4 cents ÷ 100");
    assert!(reg.get("Calgary").is_some(), "the city columns come with it");
    assert_eq!(reg.places.len(), 4, "Canada, Calgary, Halifax, Toronto");

    let prem = parse_canada(CA_PREMIUM).expect("premium parses");
    assert_eq!(prem.date, "2026-11-18");
    assert_eq!(prem.get("Canada"), Some(1.827));
    let c = prem.get("Canada").unwrap();
    let r = reg.get("Canada").unwrap();
    assert!(c > r, "premium ({c}) above regular ({r})");
}

// ----------------------------------------------------------------- countries

#[test]
fn a_place_name_and_an_iso_code_both_name_the_country() {
    assert_eq!(fuelprice::country_of(&Place::new(48.86, 2.35, "Paris, Île-de-France, France")).unwrap().iso2, "FR");
    assert_eq!(fuelprice::country_of(&Place::new(40.7, -74.0, "Brooklyn, New York, United States")).unwrap().iso2, "US");
    assert_eq!(fuelprice::country_of(&Place::new(52.5, 13.4, "Berlin, Berlin, Germany")).unwrap().iso2, "DE");
    // A place with a country code but no name at all.
    assert_eq!(fuelprice::country_of(&Place::with_parts(0.0, 0.0, "", Some("gb".into()), None, None)).unwrap().iso2, "GB");
    // And one nobody can place: no country, rather than the wrong one.
    assert!(fuelprice::country_of(&Place::new(0.0, 0.0, "0.00°N, 0.00°E")).is_none());
}

#[test]
fn every_live_country_is_reachable_by_its_own_names() {
    for c in fuelprice::ALL_COUNTRIES {
        if c.source == SourceKind::Bundled && c.iso2 != "AU" {
            continue;
        }
        let found = fuelprice::country_for_name(c.name).unwrap_or_else(|| panic!("{}", c.name));
        assert_eq!(found.iso2, c.iso2);
    }
    assert_eq!(fuelprice::country_for_name("Deutschland").unwrap().iso2, "DE");
    assert_eq!(fuelprice::country_for_name("Czech Republic").unwrap().iso2, "CZ");
    assert_eq!(country("gb").unwrap().iso2, "GB");
}

#[test]
fn the_city_and_region_come_from_the_service_or_from_the_name() {
    let named = Place::new(40.7, -74.0, "Brooklyn, New York, United States");
    assert_eq!(named.city_name(), Some("Brooklyn"));
    assert_eq!(named.region_name(), Some("New York"));
    assert_eq!(fuelprice::country_of(&named).unwrap().iso2, "US");

    // A name with no country in it: the last part is the state.
    let two = Place::new(29.76, -95.37, "Houston, Texas");
    assert_eq!(two.city_name(), Some("Houston"));
    assert_eq!(two.region_name(), Some("Texas"));
    assert!(fuelprice::country_of(&two).is_none(), "Texas is not a country");

    // The service's own fields win over the name.
    let structured = Place::with_parts(
        0.0,
        0.0,
        "Somewhere",
        Some("US".into()),
        Some("Georgia".into()),
        Some("Savannah".into()),
    );
    assert_eq!(structured.city_name(), Some("Savannah"));
    assert_eq!(structured.region_name(), Some("Georgia"));

    // A coordinate is neither a city nor a region.
    let coord = Place::new(51.48, 0.0, "51.48\u{b0}N, 0.00\u{b0}E");
    assert_eq!(coord.city_name(), None);
    assert_eq!(coord.region_name(), None);
}
