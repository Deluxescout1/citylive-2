//! B214: where in the world the city is, which species live there, and which are
//! present (or doing what) in a given month and hour.
//!
//! The realm lookup is a coarse rule set (lat/lon boxes, Olson et al. 2001 realm
//! boundaries simplified to continental scale), not a bundled 1° grid: it is
//! exact for the cities this product shows, wrong on realm borders (Sahara
//! edge, Wallace line, Himalaya), and has no data licence. See the handback.

use crate::species_data::{Biome, Flock, Realm, Row, ROWS};

/// WWF biogeographic realm for a lat/lon (degrees).
pub fn realm_of(lat: f64, lon: f64) -> Realm {
    // Australasia: Australia, NZ, New Guinea, Wallacea east of the Wallace line.
    if lon >= 112.0 && lat <= -9.0 && lat >= -48.0 && lon <= 180.0 {
        return Realm::Australasian;
    }
    if lon >= 119.0 && lat < 0.0 && lat > -9.0 && lon <= 180.0 {
        return Realm::Australasian;
    }
    if lon >= 165.0 && lat < -33.0 {
        return Realm::Australasian; // NZ
    }
    // New World: split at Panama/southern Mexico.
    if (-170.0..=-30.0).contains(&lon) {
        if lat >= 23.0 {
            return Realm::Nearctic; // Greenland and Iceland handled below
        }
        return Realm::Neotropical;
    }
    // Iceland and Greenland are Palearctic / Nearctic by convention.
    // Sub-Saharan Africa (and Arabia's south edge ignored).
    if (-20.0..=52.0).contains(&lon) && lat < 18.0 && lat > -36.0 {
        return Realm::Afrotropical;
    }
    // South and south-east Asia.
    if (68.0..=125.0).contains(&lon) && lat < 25.0 && lat > -9.0 {
        return Realm::Indomalayan;
    }
    Realm::Palearctic
}

/// Greenland is Nearctic although east of -30 only at its very tip.
pub fn realm_of_place(lat: f64, lon: f64) -> Realm {
    // Iceland (63-66.6 N, 13-24.5 W) is Palearctic; Greenland (west of 26 W, or
    // north of Iceland's latitudes) is Nearctic.
    if lat > 59.0 && (lon < -26.0 || (lat > 67.0 && lon < -10.0)) && lon > -75.0 {
        return Realm::Nearctic;
    }
    realm_of(lat, lon)
}

/// Month 0..=11 as the *northern-hemisphere band* the table is written in.
/// South of the equator a migrant's calendar is shifted six months.
pub fn band_month(month0: u32, lat: f64) -> u32 {
    let m = month0 % 12;
    if lat < 0.0 { (m + 6) % 12 } else { m }
}

/// The calendar month a migrant's table months are shifted by for a latitude:
/// high latitudes arrive later and leave earlier (about 1 week per 5° north of
/// 45°, rounded to whole months at 10°): cities beyond 58° lose the first and
/// last month of a summer visitor's window.
pub fn present_in(row: &Row, month0: u32, lat: f64) -> bool {
    let m = band_month(month0, lat);
    if row.months & (1 << m) == 0 {
        return false;
    }
    if row.summer_visitor && lat.abs() > 58.0 {
        let prev = (m + 11) % 12;
        let next = (m + 1) % 12;
        return row.months & (1 << prev) != 0 && row.months & (1 << next) != 0;
    }
    true
}

fn biome_ok(row: &Row, biome: Biome) -> bool {
    row.biomes & biome.bit() != 0
}

/// Iceland has no breeding swallows, martins, swifts, wood pigeons, foxes (the
/// arctic fox lives there) or squirrels: it is an island outlier in the
/// Palearctic rows (Svensson; Icelandic Institute of Natural History).
const ICELAND_ABSENT: [&str; 10] = [
    "Barn swallow", "House martin", "Common swift", "Common wood pigeon", "Red fox (urban)",
    "Grey squirrel (UK)", "Roe deer", "Common blackbird", "Eurasian magpie", "Red kite",
];

fn in_iceland(lat: f64, lon: f64) -> bool {
    (63.0..=66.7).contains(&lat) && (-25.0..=-13.0).contains(&lon)
}

/// Species of the pool for a place, biome and month (a month index 0..=11).
pub fn pool(lat: f64, lon: f64, biome: Biome, month0: u32) -> Vec<&'static Row> {
    let realm = realm_of_place(lat, lon);
    ROWS.iter()
        .filter(|r| r.realm == realm && biome_ok(r, biome) && present_in(r, month0, lat))
        .filter(|r| !(in_iceland(lat, lon) && ICELAND_ABSENT.contains(&r.common)))
        .filter(|r| r.max_lat.map_or(true, |l| lat.abs() <= l) && r.min_lat.map_or(true, |l| lat.abs() >= l))
        .collect()
}

/// Everything that is the same for a place and month, resolved once and handed
/// to the layer (cheap `Copy`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Presence {
    pub realm: Realm,
    /// Bats fly (temperate winter: they hibernate; 0 below ~7 °C months).
    pub bats: bool,
    /// A starling-style murmuration may form at dusk.
    pub murmuration: bool,
    /// Passage skeins (geese / cranes) overhead this month.
    pub skeins: bool,
    /// Fraction of the generic bird slots in use (summer visitors lift it).
    pub bird_scale: f32,
}

pub fn presence(lat: f64, lon: f64, month0: u32) -> Presence {
    let realm = realm_of_place(lat, lon);
    let band = band_month(month0, lat);
    let a = lat.abs();
    // Temperate zones hibernate their bats Nov–Mar (band months); warm zones never.
    let bats = if a < 30.0 { true } else if a < 60.0 { (3..=9).contains(&band) } else { (5..=7).contains(&band) };
    let murm = matches!(realm, Realm::Palearctic) && a > 40.0 && (a < 62.0) && (band >= 9 || band <= 1);
    let skeins = matches!(realm, Realm::Palearctic | Realm::Nearctic) && a > 35.0 && matches!(band, 2 | 3 | 9 | 10 | 11);
    let bird_scale = if a > 40.0 {
        match band {
            11 | 0 | 1 => 0.6,
            2 | 3 | 10 => 0.8,
            _ => 1.0,
        }
    } else {
        1.0
    };
    Presence { realm, bats, murmuration: murm, skeins, bird_scale }
}

/// Is a murmuration forming right now: Oct–Feb, in the 50 minutes before and
/// after sunset (`tod` hours, `sunset` hours).
pub fn murmuration_now(p: &Presence, tod: f32, sunset: f32) -> bool {
    p.murmuration && tod >= sunset - 0.6 && tod <= sunset + 0.4
}

/// The dawn chorus: 30–60 min before sunrise to 30 min after, in spring/summer.
pub fn dawn_chorus_now(lat: f64, month0: u32, tod: f32, sunrise: f32) -> bool {
    let band = band_month(month0, lat);
    (2..=6).contains(&band) && tod >= sunrise - 1.0 && tod <= sunrise + 0.5
}

/// Chronicle line for a species arriving or leaving between two months, if any.
pub fn feed_line(lat: f64, lon: f64, biome: Biome, month0: u32) -> Option<String> {
    let prev = (month0 + 11) % 12;
    let (now, before) = (pool(lat, lon, biome, month0), pool(lat, lon, biome, prev));
    for r in &now {
        if r.summer_visitor && !before.iter().any(|b| b.common == r.common) {
            return Some(format!("The first {} are back{}", r.plural, r.arrive_phrase));
        }
    }
    for r in &before {
        if r.summer_visitor && !now.iter().any(|b| b.common == r.common) {
            return Some(format!("The last {} have gone south", r.plural));
        }
    }
    if presence(lat, lon, month0).murmuration && !presence(lat, lon, prev).murmuration {
        return Some("A murmuration begins over the station at dusk".to_string());
    }
    None
}

pub fn flock_of(r: &Row) -> Flock {
    r.flock
}

#[cfg(test)]
mod tests {
    use super::*;
    fn has(lat: f64, lon: f64, b: Biome, m: u32, name: &str) -> bool {
        pool(lat, lon, b, m).iter().any(|r| r.common == name)
    }
    const LON: (f64, f64) = (51.5, -0.12);
    const BUF: (f64, f64) = (42.9, -78.9);
    const SYD: (f64, f64) = (-33.9, 151.2);
    const RIO: (f64, f64) = (-22.9, -43.2);
    const SIN: (f64, f64) = (1.35, 103.8);
    const REY: (f64, f64) = (64.15, -21.9);

    #[test]
    fn realms() {
        assert_eq!(realm_of_place(LON.0, LON.1), Realm::Palearctic);
        assert_eq!(realm_of_place(BUF.0, BUF.1), Realm::Nearctic);
        assert_eq!(realm_of_place(SYD.0, SYD.1), Realm::Australasian);
        assert_eq!(realm_of_place(RIO.0, RIO.1), Realm::Neotropical);
        assert_eq!(realm_of_place(SIN.0, SIN.1), Realm::Indomalayan);
        assert_eq!(realm_of_place(REY.0, REY.1), Realm::Palearctic);
    }

    #[test]
    fn london_jan_and_jul() {
        assert!(has(LON.0, LON.1, Biome::Urban, 0, "European robin"));
        assert!(has(LON.0, LON.1, Biome::Urban, 0, "Common starling"));
        assert!(!has(LON.0, LON.1, Biome::Urban, 0, "Barn swallow"));
        assert!(has(LON.0, LON.1, Biome::Urban, 6, "Barn swallow"));
        assert!(has(LON.0, LON.1, Biome::Urban, 6, "Common swift"));
        assert!(!has(LON.0, LON.1, Biome::Urban, 8, "Common swift"), "swifts leave early Aug");
    }

    #[test]
    fn swallows_absent_in_european_december() {
        for city in [LON, (48.85, 2.35), (52.5, 13.4)] {
            assert!(!has(city.0, city.1, Biome::Urban, 11, "Barn swallow"));
            assert!(!has(city.0, city.1, Biome::Coast, 11, "Barn swallow"));
        }
    }

    #[test]
    fn murmuration_only_oct_to_feb_at_dusk() {
        for m in 0..12 {
            let p = presence(LON.0, LON.1, m);
            let expect = m >= 9 || m <= 1;
            assert_eq!(p.murmuration, expect, "month {m}");
            assert_eq!(murmuration_now(&p, 16.2, 16.0), expect);
            assert!(!murmuration_now(&p, 12.0, 16.0), "never at noon");
        }
        assert!(!presence(SYD.0, SYD.1, 0).murmuration);
    }

    #[test]
    fn bats_zero_in_temperate_winter() {
        for c in [LON, BUF, REY] {
            assert!(!presence(c.0, c.1, 0).bats, "{c:?} January");
            assert!(!presence(c.0, c.1, 11).bats);
        }
        assert!(presence(LON.0, LON.1, 6).bats);
        assert!(presence(BUF.0, BUF.1, 6).bats);
        assert!(presence(SIN.0, SIN.1, 0).bats, "tropics: all year");
        // southern hemisphere flips: Sydney winter is June–Aug
        assert!(!presence(SYD.0, SYD.1, 6).bats);
        assert!(presence(SYD.0, SYD.1, 0).bats);
    }

    #[test]
    fn buffalo_geese_skeins_spring_and_autumn() {
        assert!(presence(BUF.0, BUF.1, 9).skeins);
        assert!(presence(BUF.0, BUF.1, 2).skeins);
        assert!(!presence(BUF.0, BUF.1, 6).skeins);
        assert!(has(BUF.0, BUF.1, Biome::Wetland, 9, "Canada goose"));
        assert!(has(BUF.0, BUF.1, Biome::Urban, 0, "Northern cardinal"));
    }

    #[test]
    fn southern_cities() {
        assert!(has(SYD.0, SYD.1, Biome::Urban, 0, "Rainbow lorikeet"));
        assert!(has(SYD.0, SYD.1, Biome::Urban, 6, "Rainbow lorikeet"));
        assert!(has(SYD.0, SYD.1, Biome::Urban, 0, "Australian white ibis"));
        assert!(has(RIO.0, RIO.1, Biome::Coast, 0, "Magnificent frigatebird"));
        assert!(has(RIO.0, RIO.1, Biome::Urban, 6, "Sayaca tanager"));
        assert!(has(SIN.0, SIN.1, Biome::Urban, 0, "Javan myna"));
        assert!(has(SYD.0, SYD.1, Biome::Urban, 6, "Welcome swallow"), "resident at Sydney");
    }

    #[test]
    fn reykjavik() {
        assert!(has(REY.0, REY.1, Biome::Coast, 6, "Arctic tern"));
        assert!(!has(REY.0, REY.1, Biome::Coast, 0, "Arctic tern"));
        assert!(has(REY.0, REY.1, Biome::Coast, 0, "Glaucous gull"));
        assert!(!has(REY.0, REY.1, Biome::Urban, 5, "Barn swallow"), "no breeding swallows in Iceland");
        // High latitude trims the first and last month of a visitor window.
        assert!(!has(REY.0, REY.1, Biome::Coast, 3, "Arctic tern"));
        assert!(!has(REY.0, REY.1, Biome::Coast, 8, "Arctic tern"));
    }

    #[test]
    fn pools_are_deterministic_and_data_is_sane() {
        assert_eq!(pool(51.5, -0.1, Biome::Urban, 3).len(), pool(51.5, -0.1, Biome::Urban, 3).len());
        for r in ROWS.iter() {
            assert!(r.months != 0 && r.months < (1 << 12), "{}", r.common);
            assert!(!r.sci.is_empty() && !r.source.is_empty(), "{}", r.common);
            assert!(r.length_m > 0.03 && r.length_m < 2.0, "{}", r.common);
        }
        assert!(ROWS.len() >= 40);
    }

    #[test]
    fn feed_lines() {
        let l = feed_line(LON.0, LON.1, Biome::Urban, 3).unwrap();
        assert!(l.contains("swallows") || l.contains("swifts") || l.contains("martins"), "{l}");
        assert!(feed_line(LON.0, LON.1, Biome::Urban, 9).is_some());
    }
}
