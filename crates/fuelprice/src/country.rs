//! Which country a place is in, and how that country writes a price board:
//! its currency and symbol, gallons or litres, the fraction digits, whether it
//! uses the raised tenth-of-a-cent digit, and the two grade names it puts on
//! the sign.
//!
//! The table is small on purpose: it only holds the countries with a live
//! public source (US, Canada, the UK and the EU-27) plus the `??` row the
//! unknown-country fallback uses. [`crate::bundle`] holds the numbers that go
//! with each row.

use crate::Unit;

/// Where a country's live figures come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceKind {
    /// US Energy Information Administration, weekly retail prices.
    Eia,
    /// European Commission Weekly Oil Bulletin.
    Eu,
    /// UK government weekly road fuel prices.
    Uk,
    /// Natural Resources Canada, daily/weekly averages by city.
    Ca,
    /// No live source: the bundled table only.
    Bundled,
}

/// One country's board format.
#[derive(Clone, Debug)]
pub struct Country {
    /// ISO 3166-1 alpha-2, uppercase.
    pub iso2: &'static str,
    /// English name, as the sources write it.
    pub name: &'static str,
    /// ISO 4217 code.
    pub currency: &'static str,
    /// The one-character symbol painted on the board.
    pub symbol: char,
    pub unit: Unit,
    pub decimals: u8,
    pub tenths: bool,
    /// The two grades, cheapest first, in the names this country uses.
    pub grades: [&'static str; 2],
    pub source: SourceKind,
}

/// The two EU grades the Weekly Oil Bulletin reports: Euro-super 95 and
/// automotive diesel.
const EU: [&str; 2] = ["SUPER", "DIESEL"];

/// Every country the price board knows. `??` is the unknown-country row.
pub const ALL_COUNTRIES: &[Country] = &[
    Country {
        iso2: "US",
        name: "United States",
        currency: "USD",
        symbol: '$',
        unit: Unit::Gallon,
        decimals: 2,
        tenths: true,
        grades: ["REGULAR", "PREMIUM"],
        source: SourceKind::Eia,
    },
    Country {
        iso2: "CA",
        name: "Canada",
        currency: "CAD",
        symbol: '$',
        unit: Unit::Litre,
        decimals: 3,
        tenths: false,
        grades: ["REGULAR", "PREMIUM"],
        source: SourceKind::Ca,
    },
    Country {
        iso2: "GB",
        name: "United Kingdom",
        currency: "GBP",
        symbol: '£',
        unit: Unit::Litre,
        decimals: 3,
        tenths: false,
        grades: ["E10", "DIESEL"],
        source: SourceKind::Uk,
    },
    eu("AT", "Austria"),
    eu("BE", "Belgium"),
    eu("BG", "Bulgaria"),
    eu("HR", "Croatia"),
    eu("CY", "Cyprus"),
    eu("CZ", "Czechia"),
    eu("DK", "Denmark"),
    eu("EE", "Estonia"),
    eu("FI", "Finland"),
    eu("FR", "France"),
    eu("DE", "Germany"),
    eu("GR", "Greece"),
    eu("HU", "Hungary"),
    eu("IE", "Ireland"),
    eu("IT", "Italy"),
    eu("LV", "Latvia"),
    eu("LT", "Lithuania"),
    eu("LU", "Luxembourg"),
    eu("MT", "Malta"),
    eu("NL", "Netherlands"),
    eu("PL", "Poland"),
    eu("PT", "Portugal"),
    eu("RO", "Romania"),
    eu("SK", "Slovakia"),
    eu("SI", "Slovenia"),
    eu("ES", "Spain"),
    eu("SE", "Sweden"),
    // Bundled only: Australia has no live keyless source we can fetch, so its
    // board runs off the bundled table.
    Country {
        iso2: "AU",
        name: "Australia",
        currency: "AUD",
        symbol: '$',
        unit: Unit::Litre,
        decimals: 3,
        tenths: false,
        grades: ["REGULAR", "DIESEL"],
        source: SourceKind::Bundled,
    },
];

/// The product's own built-in place (D16, Greenwich), used by `Sign::default`
/// before anything has resolved a location, and for a place whose country
/// nothing can determine: the place the product already falls back to, rather
/// than an invented figure.
pub const WORLD_DETECTED_PLACE_IS: &str = "GB";

const fn eu(iso2: &'static str, name: &'static str) -> Country {
    Country {
        iso2,
        name,
        currency: "EUR",
        symbol: '€',
        unit: Unit::Litre,
        decimals: 3,
        tenths: false,
        grades: EU,
        source: SourceKind::Eu,
    }
}

/// A country by its ISO code (case-insensitive: the services send `us` and
/// `US`).
pub fn country(iso2: &str) -> Option<&'static Country> {
    let upper = iso2.trim().to_ascii_uppercase();
    ALL_COUNTRIES.iter().find(|c| c.iso2 == upper)
}

/// The names a place's name may end with for us to know the country:
/// English names, the two-letter codes and the names people actually search.
const NAMES: &[(&str, &str)] = &[
    ("United States", "US"),
    ("United States of America", "US"),
    ("USA", "US"),
    ("US", "US"),
    ("America", "US"),
    ("United Kingdom", "GB"),
    ("Great Britain", "GB"),
    ("Britain", "GB"),
    ("UK", "GB"),
    ("England", "GB"),
    ("Scotland", "GB"),
    ("Wales", "GB"),
    ("Northern Ireland", "GB"),
    ("Canada", "CA"),
    ("Australia", "AU"),
    ("Austria", "AT"),
    ("Belgium", "BE"),
    ("Bulgaria", "BG"),
    ("Croatia", "HR"),
    ("Cyprus", "CY"),
    ("Czechia", "CZ"),
    ("Czech Republic", "CZ"),
    ("Denmark", "DK"),
    ("Estonia", "EE"),
    ("Finland", "FI"),
    ("France", "FR"),
    ("Deutschland", "DE"),
    ("Germany", "DE"),
    ("Greece", "GR"),
    ("Hungary", "HU"),
    ("Ireland", "IE"),
    ("Eire", "IE"),
    ("Italia", "IT"),
    ("Italy", "IT"),
    ("Latvia", "LV"),
    ("Lithuania", "LT"),
    ("Luxembourg", "LU"),
    ("Malta", "MT"),
    ("Netherlands", "NL"),
    ("The Netherlands", "NL"),
    ("Poland", "PL"),
    ("Portugal", "PT"),
    ("Romania", "RO"),
    ("Slovakia", "SK"),
    ("Slovenia", "SI"),
    ("España", "ES"),
    ("Spain", "ES"),
    ("Sweden", "SE"),
    ("Sverige", "SE"),
];

/// A country by any name a service or a search result used for it.
pub fn iso2_for(name: &str) -> Option<&'static str> {
    let n = name.trim();
    if n.len() == 2 {
        if let Some(c) = country(n) {
            return Some(c.iso2);
        }
    }
    NAMES
        .iter()
        .find(|(alias, _)| alias.eq_ignore_ascii_case(n))
        .map(|(_, iso)| *iso)
}

/// The country a name ("United Kingdom", "DE", "France") says.
pub fn country_for_name(name: &str) -> Option<&'static Country> {
    iso2_for(name).and_then(country)
}
