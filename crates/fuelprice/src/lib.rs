//! Real fuel prices for the gas station price boards (B242/T144, D181).
//!
//! A station's board in Citylive shows the *actual* pump price for the user's
//! own place: EIA for the US, the European Commission's Weekly Oil Bulletin in
//! the EU, the UK government's weekly road fuel statistics in the UK and
//! Natural Resources Canada in Canada, with a bundled table of recent national
//! averages as the offline and everywhere-else answer. Every source is public
//! and keyless, and every source's URL, format and licence is documented in
//! [`sources`] and in the README's privacy table.
//!
//! Nothing here is called from the render loop:
//!
//! * [`sign_for`] is the offline path — it reads the cache (a JSON file in the
//!   same folder the location cache uses) and falls back to the bundled table.
//!   It never touches the network, so a start-up with no network is instant.
//! * [`refresh`] (feature `net`) is the weekly path: fetch, parse, write the
//!   cache, return the new [`Sign`]. The caller then hands the sign to the
//!   scene, which re-renders the static layer once, so the boards change when
//!   the cache does.
//!
//! Tests drive [`refresh_with`] with a mock [`Fetch`] and the real sources'
//! saved files in `fixtures/`, so no test ever opens a socket.

mod bundle;
mod cache;
mod country;
pub mod sources;

pub use cache::{cache_path, load, save};
pub use country::{country, country_for_name, iso2_for, Country, SourceKind, ALL_COUNTRIES};
pub use sources::{CaTable, EiaTable, SOURCES};

use serde::{Deserialize, Serialize};

/// How one unit of fuel the prices are quoted per.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Unit {
    /// US gallon (only the US and its territories quote in gallons).
    Gallon,
    /// Litre.
    Litre,
}

impl Unit {
    pub fn name(self) -> &'static str {
        match self {
            Unit::Gallon => "gallon",
            Unit::Litre => "litre",
        }
    }

    /// "per gallon", "per litre" — for a tray or feed line, not the board.
    pub fn per(self) -> &'static str {
        match self {
            Unit::Gallon => "per gallon",
            Unit::Litre => "per litre",
        }
    }
}

/// One line of a price board: the local grade name, the digits to paint and
/// the raised tenth-of-a-cent digit when the locale has one (`3.19` + `9`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardLine {
    /// The grade as the country writes it: `REGULAR`, `E10`, `SUPER`, …
    pub grade: String,
    /// The digits with the currency symbol: `$3.19`, `€1.749`.
    pub body: String,
    /// The raised tenth digit (US only), painted small after `body`.
    pub sup: Option<u8>,
}

/// What a price board shows for one place: two grades, their prices and the
/// format the country writes them in. What it does *not* show is where the
/// numbers came from — that lives in [`Sign::source`] and the handback.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Sign {
    /// The two grades the board sells, in board order (cheapest first).
    pub grades: [String; 2],
    /// The two prices, in the local currency and unit.
    pub prices: [f64; 2],
    /// The one-character symbol painted before the digits (`$`, `€`, `£`, …).
    pub symbol: char,
    /// Fraction digits: 3 in a litre country, 2 in the US (plus a tenth digit),
    /// 0 where a currency has no subdivisions in practice (Japan).
    pub decimals: u8,
    /// Paint the tenth digit raised: the US `3.19⁹` convention.
    pub tenths: bool,
    /// ISO 4217 code of the currency, for the tray and the feed.
    pub currency: String,
    /// Gallons or litres.
    pub unit: Unit,
    /// The date of the figures themselves, `YYYY-MM-DD`.
    pub date: String,
    /// Where in the country they came from: a state, a city, a country name.
    pub area: String,
    /// Which public source, in full, with its licence.
    pub source: String,
    /// The ISO 3166-1 alpha-2 code they apply to (`US`, `FR`, …).
    pub country: String,
}

impl Sign {
    /// The two board lines, formatted the country's way.
    pub fn lines(&self) -> [BoardLine; 2] {
        [self.line(0), self.line(1)]
    }

    /// One board line; `i` is 0 for the first grade, 1 for the second.
    pub fn line(&self, i: usize) -> BoardLine {
        let v = self.prices[i.min(1)];
        let (body, sup) = if self.tenths {
            let s = format!("{:.3}", v.max(0.0));
            let (main, frac) = s.split_once('.').unwrap_or((s.as_str(), "000"));
            let cents = &frac.chars().take(2).collect::<String>();
            let tenth: u8 = frac.chars().nth(2).and_then(|c| c.to_digit(10)).unwrap_or(9) as u8;
            (format!("{}{}.{}", self.symbol, main, cents), Some(tenth))
        } else {
            (
                format!("{}{:.*}", self.symbol, self.decimals as usize, v.max(0.0)),
                None,
            )
        };
        BoardLine { grade: self.grades[i.min(1)].clone(), body, sup }
    }

    /// A short line for the tray or the story feed, e.g.
    /// `REGULAR $3.805 per gallon (United States, 2026-11-16)`.
    pub fn describe(&self) -> String {
        let d = self.line(0);
        let tenth = d.sup.map(|t| t.to_string()).unwrap_or_default();
        format!("{} {}{} {} ({}, {})", d.grade, d.body, tenth, self.unit.per(), self.area, self.date)
    }
}

/// A place the prices are looked up for. The location service gives the
/// ISO country, the region and the city when the answer came from an IP
/// lookup; a detected place without them still resolves through its own name
/// ("Berlin, Berlin, Germany" → DE).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub lat: f64,
    pub lon: f64,
    /// "Berlin, Berlin, Germany" — the last component is the country.
    pub name: String,
    /// ISO 3166-1 alpha-2, uppercase, when the source knew it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub country: Option<String>,
    /// Region/state/province name, when the source knew it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    /// City name, when the source knew it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub city: Option<String>,
}

impl Place {
    /// A place with just a coordinate and a name.
    pub fn new(lat: f64, lon: f64, name: impl Into<String>) -> Self {
        Self { lat, lon, name: name.into(), country: None, region: None, city: None }
    }

    /// The place's name split on commas: every service we use writes it as
    /// "City, Region, Country" when it knows all three.
    fn name_parts(&self) -> Vec<&str> {
        self.name.split(',').map(str::trim).filter(|p| !p.is_empty()).collect()
    }

    /// The city: the service's own field when it sent one, else the first
    /// component of the name. A coordinate ("51.48N, 0.00E") is not a city.
    pub fn city_name(&self) -> Option<&str> {
        if let Some(c) = self.city.as_deref().map(str::trim)
            && !c.is_empty()
        {
            return Some(c);
        }
        let parts = self.name_parts();
        let first = *parts.first()?;
        if first.contains('\u{b0}') {
            return None;
        }
        Some(first)
    }

    /// The state, province or region: the service's own field when it sent one,
    /// else the component before the country in the name — but only when the
    /// last component is a country, or when it is not one at all
    /// ("Houston, Texas" has no country, and Texas is the region; "Macon,
    /// Georgia, United States" has one).
    pub fn region_name(&self) -> Option<&str> {
        if let Some(r) = self.region.as_deref().map(str::trim)
            && !r.is_empty()
        {
            return Some(r);
        }
        let parts = self.name_parts();
        match parts.len() {
            n if n >= 3 => Some(parts[n - 2]),
            2 if iso2_for(parts[1]).is_none() && !parts[1].contains('\u{b0}') => Some(parts[1]),
            _ => None,
        }
    }

    /// The place with the structured parts a service knew (B242).
    pub fn with_parts(
        lat: f64,
        lon: f64,
        name: impl Into<String>,
        country: Option<String>,
        region: Option<String>,
        city: Option<String>,
    ) -> Self {
        Self { lat, lon, name: name.into(), country, region, city }
    }
}

/// Something that can fetch a public source. `world::UreqClient` implements it
/// under the `net` feature; the tests implement it over files.
pub trait Fetch {
    /// A text body (the HTML and CSV sources).
    fn get_text(&self, url: &str) -> Result<String, String>;
    /// A binary body (the EU's XLSX).
    fn get_bytes(&self, url: &str) -> Result<Vec<u8>, String>;
}

/// The country whose board this place is showing, or `None` when neither the
/// service nor the place's own name says where it is.
pub fn country_of(place: &Place) -> Option<&'static Country> {
    if let Some(iso) = place.country.as_deref() {
        if let Some(c) = country(iso) {
            return Some(c);
        }
    }
    // The name's last component is a country in every service we use:
    // "Brooklyn, New York, United States", "Berlin, Germany", "Paris, FR".
    let last = place.name.rsplit(',').next().unwrap_or("").trim();
    country_for_name(last)
}

/// What the board shows with no network and no cache: the bundled figure for
/// this place's country, or the bundled world median when the country is
/// unknown. Never blocks, never fails.
pub fn sign_for(place: &Place, cache: &Path) -> Sign {
    let iso = country_of(place).map(|c| c.iso2).unwrap_or(country::WORLD_DETECTED_PLACE_IS);
    if let Some(s) = cache::load(cache).filter(|c| c.country == iso) {
        return s;
    }
    bundled_sign(iso)
}

/// The bundled figure for a country, formatted its way (offline path).
pub fn bundled_sign(iso: &str) -> Sign {
    bundle::sign(iso)
}

/// Should the weekly refresh run for this place? Once a week, and again
/// whenever the place moves to another country (its figure would change too).
pub fn refresh_due(now: i64, place: &Place, cache: &Path) -> bool {
    let iso = country_of(place).map(|c| c.iso2).unwrap_or(country::WORLD_DETECTED_PLACE_IS);
    cache::due(now, cache, iso)
}

/// The weekly path: fetch every source this country uses, build the sign and
/// write the cache. On any failure the cache and the bundled table are left
/// alone and the caller keeps the sign it already has.
pub fn refresh_with(
    f: &dyn Fetch,
    place: &Place,
    cache: &Path,
    now: i64,
) -> Result<Sign, String> {
    let c = country_of(place).ok_or_else(|| format!("no country for {}", place.name))?;
    // A country with no live source answers straight from the bundled table;
    // the cache still records it (with the time of this run) so the weekly
    // check does not fetch a country that has nothing to fetch.
    let sign = if c.source == SourceKind::Bundled {
        bundle::sign(c.iso2)
    } else {
        sources::fetch_sign(f, place, c, now)?
    };
    cache::save(cache, &sign, now)?;
    Ok(sign)
}

/// The weekly path against the real network (feature `net`). Returns the sign
/// the cache already holds, or the bundled one, when the fetch fails, so the
/// boards always show something true.
#[cfg(feature = "net")]
pub fn refresh(place: &Place, cache: &Path, now: i64) -> Sign {
    struct Client(world::UreqClient);
    impl Fetch for Client {
        fn get_text(&self, url: &str) -> Result<String, String> {
            self.0.get(url).map_err(|e| e.to_string())
        }
        fn get_bytes(&self, url: &str) -> Result<Vec<u8>, String> {
            // The updater's own path: a raw GET with the body kept as bytes.
            let r = self.0.request(url, &[], 8 << 20).map_err(|e| e.to_string())?;
            if !(200..300).contains(&r.status) {
                return Err(format!("bad status {}", r.status));
            }
            Ok(r.body)
        }
    }
    let client = Client(world::UreqClient::new());
    refresh_with(&client, place, cache, now).unwrap_or_else(|e| {
        eprintln!("fuel prices: {e}");
        sign_for(place, cache)
    })
}

use std::path::Path;

/// The real client's `get` comes from the workspace's HTTP trait.
#[cfg(feature = "net")]
use world::HttpClient as _;

/// `$XDG_CACHE_HOME/citylive-iso`, `%LOCALAPPDATA%\citylive-iso` on Windows,
/// else `~/.cache/citylive-iso` — the same folder the location cache uses
/// (`locate::cache_dir`), copied here so this crate stays out of the OS
/// location machinery.

// ------------------------------------------------------------- shared sign

/// The sign every price board in the process paints. It is process-wide for
/// the same reason the art scale is: the boards are baked into the static
/// layer, which is rebuilt from whatever the sign is when it rebuilds.
static CURRENT: std::sync::RwLock<Option<Sign>> = std::sync::RwLock::new(None);

/// The sign the boards paint now: the one the last refresh installed, or the
/// bundled figure for the built-in place while nothing has. Only called while
/// the static layer is built, never per frame.
pub fn current() -> Sign {
    match CURRENT.read() {
        Ok(g) => g.clone().unwrap_or_default(),
        Err(e) => e.into_inner().clone().unwrap_or_default(),
    }
}

/// Install the sign the boards paint. Returns `true` when it changed, so the
/// caller re-renders the static layer once — the boards only change when the
/// weekly cache does.
pub fn set_current(sign: Sign) -> bool {
    let mut g = match CURRENT.write() {
        Ok(g) => g,
        Err(e) => e.into_inner(),
    };
    if g.as_ref() == Some(&sign) {
        false
    } else {
        *g = Some(sign);
        true
    }
}

/// The product's own built-in place is Greenwich (D16), so an unset sign is
/// the British one the default place would show.
impl Default for Sign {
    fn default() -> Self {
        bundled_sign(country::WORLD_DETECTED_PLACE_IS)
    }
}
