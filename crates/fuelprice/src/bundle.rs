//! The bundled table: a recent, dated figure for every country whose live
//! source we cannot (or do not) fetch, plus every covered country so a start-up
//! with no network still shows real numbers.
//!
//! Every row is a snapshot of one public source, taken on the date in the row
//! and cited in the row: the source's name, its URL and the date of the figures
//! themselves (not the date the file was written). Refreshing a row is a
//! release job: fetch the source, update the two numbers and the date, commit.
//! Nothing here is fetched at run time and nothing here is guessed.

use crate::country::{country, WORLD_DETECTED_PLACE_IS};
use crate::{Sign, Unit};

/// One bundled row.
pub struct Row {
    pub iso2: &'static str,
    /// The two prices in the country's own currency and unit.
    pub prices: [f64; 2],
    /// The date of the figures, `YYYY-MM-DD`.
    pub date: &'static str,
    /// The source, in the words the source uses.
    pub source: &'static str,
    /// Where it came from.
    pub url: &'static str,
}

/// The table. Values are per gallon for the US, per litre everywhere else.
pub const ROWS: &[Row] = &[
    Row {
        iso2: "US",
        prices: [3.805, 4.834],
        date: "2026-11-16",
        source: "US Energy Information Administration, weekly retail gasoline prices, US national average (regular and premium)",
        url: "https://www.eia.gov/petroleum/gasdiesel/",
    },
    Row {
        iso2: "CA",
        prices: [1.524, 1.827],
        date: "2026-11-18",
        source: "Natural Resources Canada, daily average retail prices, Canada (regular and premium gasoline, cents per litre ÷ 100)",
        url: "https://www2.nrcan.gc.ca/eneene/sources/pripri/prices_bycity_e.cfm",
    },
    Row {
        iso2: "GB",
        prices: [1.6707, 1.9677],
        date: "2026-11-16",
        source: "UK government weekly road fuel prices, UK average (unleaded and diesel, pence per litre ÷ 100)",
        url: "https://www.gov.uk/government/statistics/weekly-road-fuel-prices",
    },
    Row {
        iso2: "AU",
        prices: [2.230, 2.706],
        date: "2026-11-15",
        source: "Australian Institute of Petroleum weekly prices report, national average retail (petrol and diesel, cents per litre ÷ 100)",
        url: "https://aip.com.au/pricing/",
    },
    Row { iso2: "AT", prices: [1.607, 2.035], date: "2026-11-16", source: EU_SRC, url: EU_URL },
    Row { iso2: "BE", prices: [1.784, 2.279], date: "2026-11-16", source: EU_SRC, url: EU_URL },
    Row { iso2: "BG", prices: [1.522, 1.856], date: "2026-11-16", source: EU_SRC, url: EU_URL },
    Row { iso2: "HR", prices: [1.667, 1.974], date: "2026-11-16", source: EU_SRC, url: EU_URL },
    Row { iso2: "CY", prices: [1.625, 1.986], date: "2026-11-16", source: EU_SRC, url: EU_URL },
    Row { iso2: "CZ", prices: [1.614, 1.818], date: "2026-11-16", source: EU_SRC, url: EU_URL },
    Row { iso2: "DK", prices: [2.364, 2.368], date: "2026-11-16", source: EU_SRC, url: EU_URL },
    Row { iso2: "EE", prices: [1.751, 2.045], date: "2026-11-16", source: EU_SRC, url: EU_URL },
    Row { iso2: "FI", prices: [2.201, 2.564], date: "2026-11-16", source: EU_SRC, url: EU_URL },
    Row { iso2: "FR", prices: [2.048, 2.123], date: "2026-11-16", source: EU_SRC, url: EU_URL },
    Row { iso2: "DE", prices: [2.030, 2.215], date: "2026-11-16", source: EU_SRC, url: EU_URL },
    Row { iso2: "GR", prices: [1.969, 2.038], date: "2026-11-16", source: EU_SRC, url: EU_URL },
    Row { iso2: "HU", prices: [1.630, 1.922], date: "2026-11-16", source: EU_SRC, url: EU_URL },
    Row { iso2: "IE", prices: [1.947, 2.114], date: "2026-11-16", source: EU_SRC, url: EU_URL },
    Row { iso2: "IT", prices: [1.970, 2.210], date: "2026-11-16", source: EU_SRC, url: EU_URL },
    Row { iso2: "LV", prices: [1.750, 2.012], date: "2026-11-16", source: EU_SRC, url: EU_URL },
    Row { iso2: "LT", prices: [1.764, 2.166], date: "2026-11-16", source: EU_SRC, url: EU_URL },
    Row { iso2: "LU", prices: [1.595, 1.987], date: "2026-11-16", source: EU_SRC, url: EU_URL },
    Row { iso2: "MT", prices: [1.340, 1.210], date: "2026-11-16", source: EU_SRC, url: EU_URL },
    Row { iso2: "NL", prices: [2.151, 2.294], date: "2026-11-16", source: EU_SRC, url: EU_URL },
    Row { iso2: "PL", prices: [1.352, 1.676], date: "2026-11-16", source: EU_SRC, url: EU_URL },
    Row { iso2: "PT", prices: [1.887, 2.078], date: "2026-11-16", source: EU_SRC, url: EU_URL },
    Row { iso2: "RO", prices: [1.766, 2.004], date: "2026-11-16", source: EU_SRC, url: EU_URL },
    Row { iso2: "SK", prices: [1.624, 1.893], date: "2026-11-16", source: EU_SRC, url: EU_URL },
    Row { iso2: "SI", prices: [1.568, 1.904], date: "2026-11-16", source: EU_SRC, url: EU_URL },
    Row { iso2: "ES", prices: [1.624, 1.837], date: "2026-11-16", source: EU_SRC, url: EU_URL },
    Row { iso2: "SE", prices: [1.408, 1.910], date: "2026-11-16", source: EU_SRC, url: EU_URL },
];

const EU_SRC: &str = "European Commission Weekly Oil Bulletin, prices with taxes (Euro-super 95 and automotive diesel, € per 1000 l ÷ 1000)";
const EU_URL: &str = "https://energy.ec.europa.eu/data-and-analysis/weekly-oil-bulletin_en";

/// The bundled sign for a country: its own row, or the built-in default
/// place's row (Greenwich, D16) when the country has no row at all — a
/// country we have no figure for gets the place the product already defaults
/// to, rather than an invented number.
pub fn sign(iso2: &str) -> Sign {
    // No row for this country: use the built-in default place's row (Greenwich,
    // D16). A country we have no figure for gets the place the product already
    // defaults to rather than an invented number.
    let row = ROWS
        .iter()
        .find(|r| r.iso2 == iso2)
        .or_else(|| ROWS.iter().find(|r| r.iso2 == WORLD_DETECTED_PLACE_IS));
    let (Some(row), Some(c)) = (row, country(iso2).or_else(|| country(WORLD_DETECTED_PLACE_IS)))
    else {
        // Cannot happen: the default place is in both the table and the country
        // list. Keep a value so a board is never blank after a bad edit.
        return Sign {
            grades: ["REGULAR".into(), "PREMIUM".into()],
            prices: [0.0, 0.0],
            symbol: '$',
            decimals: 2,
            tenths: false,
            currency: "USD".into(),
            unit: Unit::Litre,
            date: String::new(),
            area: String::new(),
            source: String::new(),
            country: WORLD_DETECTED_PLACE_IS.to_string(),
        };
    };
    Sign {
        grades: [c.grades[0].to_string(), c.grades[1].to_string()],
        prices: row.prices,
        symbol: c.symbol,
        decimals: c.decimals,
        tenths: c.tenths,
        currency: c.currency.to_string(),
        unit: c.unit,
        date: row.date.to_string(),
        area: c.name.to_string(),
        source: format!("{} ({})", row.source, row.url),
        country: c.iso2.to_string(),
    }
}
