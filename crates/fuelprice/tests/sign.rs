//! What the boards paint: the country's format turned into the two lines the
//! price pylon draws, and the bounds the drawing code depends on.

use fuelprice::{bundled_sign, Sign, Unit, ALL_COUNTRIES};

#[test]
fn a_us_board_keeps_the_tenth_of_a_cent() {
    let s = bundled_sign("US");
    assert_eq!(s.unit, Unit::Gallon);
    assert!(s.tenths);
    assert_eq!(s.decimals, 2);
    let [a, b] = s.lines();
    assert_eq!(a.grade, "REGULAR");
    assert_eq!(a.body, "$3.80", "3.805 rounds to the tenth of a cent");
    assert_eq!(a.sup, Some(5), "the 5 is the raised tenth digit");
    assert_eq!(b.grade, "PREMIUM");
    assert_eq!(b.body, "$4.83");
    assert_eq!(b.sup, Some(4));
}

#[test]
fn a_litre_board_writes_three_decimals_and_no_tenth_digit() {
    let [a, b] = bundled_sign("GB").lines();
    assert_eq!(a.grade, "E10");
    assert_eq!(a.body, "£1.671", "1.6707 rounds to 1.671");
    assert_eq!(a.sup, None);
    assert_eq!(b.body, "£1.968");

    let [a, b] = bundled_sign("FR").lines();
    assert_eq!(a.body, "€2.048");
    assert_eq!(b.body, "€2.123");

    let [a, b] = bundled_sign("CA").lines();
    assert_eq!(a.body, "$1.524");
    assert_eq!(b.body, "$1.827");
}

#[test]
fn grade_names_are_the_ones_the_country_uses() {
    assert_eq!(bundled_sign("US").grades, ["REGULAR", "PREMIUM"]);
    assert_eq!(bundled_sign("CA").grades, ["REGULAR", "PREMIUM"]);
    assert_eq!(bundled_sign("GB").grades, ["E10", "DIESEL"]);
    assert_eq!(bundled_sign("FR").grades, ["SUPER", "DIESEL"]);
    assert_eq!(bundled_sign("AU").grades, ["REGULAR", "DIESEL"]);
    // Australia's second line is diesel, so its value is the diesel figure.
    let [_, diesel] = bundled_sign("AU").lines();
    assert_eq!(diesel.body, "$2.706");
}

#[test]
fn every_board_fits_the_pylon_it_is_painted_on() {
    // The pylon's panel is 34 px wide with a 1 px border: a label of up to 7
    // glyphs (7*4-1 = 27 px) and a body of up to 6 glyphs (23 px) + a 3 px
    // tenth digit both fit inside the 31 px the paint code gives them. See
    // `render::city::price_pylon`.
    const MAX_GRADE: usize = 7;
    const MAX_BODY: usize = 6; // symbol + digits + decimal point
    for c in ALL_COUNTRIES {
        for g in c.grades {
            assert!(g.chars().count() <= MAX_GRADE, "{} grade '{g}' is too wide", c.name);
        }
        let lines = bundled_sign(c.iso2).lines();
        for l in &lines {
            assert!(l.body.chars().count() <= MAX_BODY, "{} body '{}' is too wide", c.name, l.body);
        }
    }
}

#[test]
fn a_sign_says_where_its_numbers_came_from() {
    let s = bundled_sign("US");
    assert!(s.source.contains("Energy Information Administration"), "{}", s.source);
    assert!(s.source.contains("https://"), "{}", s.source);
    assert_eq!(s.date, "2026-11-16");
    let au = bundled_sign("AU");
    assert!(au.source.contains("https://aip.com.au/"), "{}", au.source);
    assert!(au.date.starts_with("2026-"), "{}", au.date);

    // The tray/feed sentence carries grade, value, unit and date.
    let d = s.describe();
    assert!(d.starts_with("REGULAR $3.805 per gallon (United States, 2026-11-16)"), "{d}");
}

#[test]
fn a_sign_carries_its_live_source_line() {
    // A live source writes the same kind of line, with its licence.
    let mut s = bundled_sign("US");
    s.source = "US Energy Information Administration, weekly retail gasoline prices, Texas — \
                US government work, public domain (https://www.eia.gov/)"
        .to_string();
    s.area = "Texas".into();
    assert!(s.source.contains("public domain"));
    assert!(s.describe().contains("Texas"));
    assert_eq!(s.unit, Unit::Gallon);
    assert!(s.prices.iter().all(|p| p.is_finite() && *p > 0.0));
}

#[test]
fn the_default_sign_is_the_product_built_in_place() {
    // Nothing has resolved a location yet: Greenwich, the same place the
    // location service falls back to (D16).
    assert_eq!(Sign::default().country, "GB");
    assert_eq!(Sign::default(), bundled_sign("GB"));
}
