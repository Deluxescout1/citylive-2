//! B211: which country, region and time zone a point on Earth is in.
//!
//! The boundaries are Natural Earth admin-0 / admin-1 (public domain), simplified to
//! about 1 km and bundled as `data/borders.bin` (see `tools/borders_gen.py` for the
//! format). A point is looked up by even-odd point-in-polygon on the feature rings;
//! a point just off the coast (the simplification moves the line by up to a
//! kilometre, and cities sit on it) falls back to the nearest border vertex within
//! about 80 km. Offline, no network.

use crate::zone_data::{COUNTRY_NAMES, ZONES};
use std::sync::OnceLock;

static BORDERS: &[u8] = include_bytes!("../data/borders.bin");

/// A country (ISO 3166-1 alpha-2) and, where its holidays differ by state or
/// province, the subdivision code the holiday table uses ("BY", "NSW", "ENG").
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Region {
    pub country: String,
    pub sub: String,
}

impl Region {
    pub fn new(country: &str, sub: &str) -> Self {
        Self { country: country.to_ascii_uppercase(), sub: sub.to_string() }
    }
    pub fn is_empty(&self) -> bool {
        self.country.is_empty()
    }
    /// "United Kingdom (England)", for the settings line.
    pub fn label(&self) -> String {
        let name = match self.country.as_str() {
            "GB" => "United Kingdom",
            "KR" => "South Korea",
            "KP" => "North Korea",
            c => country_name(c).unwrap_or(c),
        };
        if self.sub.is_empty() {
            name.to_string()
        } else {
            format!("{name} ({})", sub_name(&self.country, &self.sub))
        }
    }
}

fn sub_name<'a>(cc: &str, sub: &'a str) -> &'a str {
    match (cc, sub) {
        ("GB", "ENG") => "England",
        ("GB", "SCT") => "Scotland",
        ("GB", "WLS") => "Wales",
        ("GB", "NIR") => "Northern Ireland",
        _ => sub,
    }
}

pub fn country_name(cc: &str) -> Option<&'static str> {
    COUNTRY_NAMES.iter().find(|(c, _)| c.eq_ignore_ascii_case(cc)).map(|(_, n)| *n)
}

/// ISO code from a country name as the geolocation services spell it
/// ("United Kingdom", "United States"). Case-insensitive.
pub fn country_code(name: &str) -> Option<&'static str> {
    let n = name.trim();
    let alias = match n.to_ascii_lowercase().as_str() {
        "united states of america" | "usa" | "us" => Some("US"),
        "uk" | "united kingdom" | "britain" | "great britain" | "england" | "scotland" | "wales" => Some("GB"),
        "russia" => Some("RU"),
        "south korea" | "korea" => Some("KR"),
        "czechia" | "czech republic" => Some("CZ"),
        "turkey" | "türkiye" => Some("TR"),
        _ => None,
    };
    if let Some(a) = alias {
        return Some(a);
    }
    COUNTRY_NAMES
        .iter()
        .find(|(_, cn)| cn.eq_ignore_ascii_case(n) || cn.split(" (").next().is_some_and(|b| b.eq_ignore_ascii_case(n)))
        .map(|(c, _)| *c)
}

struct Feature {
    sub: bool,
    cc: [u8; 2],
    code: [u8; 4],
    /// Rings in 1/100 degree, with a bounding box per feature.
    rings: Vec<Vec<(i16, i16)>>,
    bbox: (i16, i16, i16, i16),
}

fn read_varint(b: &[u8], i: &mut usize) -> u32 {
    let (mut v, mut s) = (0u32, 0);
    loop {
        let x = b[*i];
        *i += 1;
        v |= u32::from(x & 0x7F) << s;
        if x & 0x80 == 0 {
            return v;
        }
        s += 7;
    }
}

fn features() -> &'static Vec<Feature> {
    static F: OnceLock<Vec<Feature>> = OnceLock::new();
    F.get_or_init(|| {
        let b = BORDERS;
        assert_eq!(&b[0..4], b"CLB1");
        let n = u16::from_le_bytes([b[4], b[5]]) as usize;
        let mut i = 6;
        let mut out = Vec::with_capacity(n);
        let i16at = |i: usize| i16::from_le_bytes([b[i], b[i + 1]]);
        for _ in 0..n {
            let kind = b[i];
            let cc = [b[i + 1], b[i + 2]];
            let code = [b[i + 3], b[i + 4], b[i + 5], b[i + 6]];
            let nr = u16::from_le_bytes([b[i + 7], b[i + 8]]) as usize;
            i += 9;
            let mut rings = Vec::with_capacity(nr);
            let mut bb = (i16::MAX, i16::MAX, i16::MIN, i16::MIN);
            for _ in 0..nr {
                let np = u16::from_le_bytes([b[i], b[i + 1]]) as usize;
                let (mut x, mut y) = (i16at(i + 2), i16at(i + 4));
                i += 6;
                let mut r = Vec::with_capacity(np);
                r.push((x, y));
                for _ in 1..np {
                    let dx = read_varint(b, &mut i);
                    let dy = read_varint(b, &mut i);
                    x = x.wrapping_add(((dx >> 1) as i32 ^ -((dx & 1) as i32)) as i16);
                    y = y.wrapping_add(((dy >> 1) as i32 ^ -((dy & 1) as i32)) as i16);
                    r.push((x, y));
                }
                for &(px, py) in &r {
                    bb = (bb.0.min(px), bb.1.min(py), bb.2.max(px), bb.3.max(py));
                }
                rings.push(r);
            }
            out.push(Feature { sub: kind == 1, cc, code, rings, bbox: bb });
        }
        out
    })
}

fn inside(f: &Feature, x: f64, y: f64) -> bool {
    if x < f64::from(f.bbox.0) || x > f64::from(f.bbox.2) || y < f64::from(f.bbox.1) || y > f64::from(f.bbox.3) {
        return false;
    }
    let mut odd = false;
    for r in &f.rings {
        let mut j = r.len() - 1;
        for k in 0..r.len() {
            let (xi, yi) = (f64::from(r[k].0), f64::from(r[k].1));
            let (xj, yj) = (f64::from(r[j].0), f64::from(r[j].1));
            if (yi > y) != (yj > y) && x < (xj - xi) * (y - yi) / (yj - yi) + xi {
                odd = !odd;
            }
            j = k;
        }
    }
    odd
}

/// Squared distance (in 1/100 degree units, longitude scaled by `cosl`) from a
/// point to the nearest edge of a feature.
fn edge_dist2(f: &Feature, x: f64, y: f64, cosl: f64) -> f64 {
    let mut best = f64::MAX;
    for r in &f.rings {
        let mut j = r.len() - 1;
        for k in 0..r.len() {
            let (ax, ay) = (f64::from(r[j].0) * cosl, f64::from(r[j].1));
            let (bx, by) = (f64::from(r[k].0) * cosl, f64::from(r[k].1));
            let (px, py) = (x * cosl, y);
            let (dx, dy) = (bx - ax, by - ay);
            let l2 = dx * dx + dy * dy;
            let t = if l2 > 0.0 { (((px - ax) * dx + (py - ay) * dy) / l2).clamp(0.0, 1.0) } else { 0.0 };
            let (qx, qy) = (ax + t * dx - px, ay + t * dy - py);
            best = best.min(qx * qx + qy * qy);
            j = k;
        }
    }
    best
}

fn nearest(fs: &[Feature], x: f64, y: f64, sub_of: Option<[u8; 2]>, max_units: f64) -> Option<usize> {
    let cosl = (y / 100.0).to_radians().cos().max(0.2);
    let mut best = (max_units * max_units, None);
    for (i, f) in fs.iter().enumerate() {
        if f.sub != sub_of.is_some() || sub_of.is_some_and(|c| c != f.cc) {
            continue;
        }
        // Cheap reject: bounding box grown by the search radius.
        let m = max_units as i16 + 1;
        if x < f64::from(f.bbox.0 - m) || x > f64::from(f.bbox.2 + m) || y < f64::from(f.bbox.1 - m) || y > f64::from(f.bbox.3 + m) {
            continue;
        }
        let d = edge_dist2(f, x, y, cosl);
        if d < best.0 {
            best = (d, Some(i));
        }
    }
    best.1
}

/// Country and subdivision for a point. Polygon first, then the nearest border
/// within ~70 km for a country and ~25 km for a subdivision (the simplified coast
/// moves up to a kilometre, and cities sit on it). `None` in the open ocean.
pub fn region_at(lat: f64, lon: f64) -> Option<Region> {
    let (x, y) = (lon * 100.0, lat * 100.0);
    let fs = features();
    let ci = fs
        .iter()
        .position(|f| !f.sub && inside(f, x, y))
        .or_else(|| nearest(fs, x, y, None, 70.0))?;
    let cc = fs[ci].cc;
    let si = fs
        .iter()
        .position(|f| f.sub && f.cc == cc && inside(f, x, y))
        .or_else(|| nearest(fs, x, y, Some(cc), 25.0));
    let sub = si.map(|i| std::str::from_utf8(&fs[i].code).unwrap_or("").trim().to_string()).unwrap_or_default();
    Some(Region { country: std::str::from_utf8(&cc).ok()?.to_string(), sub })
}

/// The IANA zone nearest a point among its country's zones (zone1970.tab points).
/// A fallback for when the weather feed has not named the zone.
pub fn zone_near(country: &str, lat: f64, lon: f64) -> Option<&'static str> {
    let cosl = lat.to_radians().cos().max(0.2);
    ZONES
        .iter()
        .filter(|z| z.0.eq_ignore_ascii_case(country))
        .min_by(|a, b| {
            let d = |z: &(&str, f32, f32, &str)| {
                let (dy, dx) = (f64::from(z.1) - lat, (f64::from(z.2) - lon) * cosl);
                dx * dx + dy * dy
            };
            d(a).partial_cmp(&d(b)).unwrap()
        })
        .map(|z| z.3)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 24 points, each with the country (and subdivision where the table has one).
    const POINTS: &[(f64, f64, &str, &str, &str)] = &[
        (51.5074, -0.1278, "London", "GB", "ENG"),
        (55.9533, -3.1883, "Edinburgh", "GB", "SCT"),
        (51.4816, -3.1791, "Cardiff", "GB", "WLS"),
        (54.5973, -5.9301, "Belfast", "GB", "NIR"),
        (40.7580, -73.9855, "New York", "US", "NY"),
        (37.7749, -122.4194, "San Francisco", "US", "CA"),
        (21.3069, -157.8583, "Honolulu", "US", "HI"),
        (48.1351, 11.5820, "Munich", "DE", "BY"),
        (52.5200, 13.4050, "Berlin", "DE", "BE"),
        (50.9375, 6.9603, "Cologne", "DE", "NW"),
        (48.8566, 2.3522, "Paris", "FR", ""),
        (35.6762, 139.6503, "Tokyo", "JP", ""),
        (28.6139, 77.2090, "Delhi", "IN", "DL"),
        (-23.5505, -46.6333, "Sao Paulo", "BR", "SP"),
        (-33.8688, 151.2093, "Sydney", "AU", "NSW"),
        (-37.8136, 144.9631, "Melbourne", "AU", "VIC"),
        (43.6532, -79.3832, "Toronto", "CA", "ON"),
        (45.5017, -73.5673, "Montreal", "CA", "QC"),
        (19.4326, -99.1332, "Mexico City", "MX", ""),
        (-33.4489, -70.6693, "Santiago", "CL", "RM"),
        (47.3769, 8.5417, "Zurich", "CH", "ZH"),
        (-26.2041, 28.0473, "Johannesburg", "ZA", ""),
        (59.3293, 18.0686, "Stockholm", "SE", ""),
        (-41.2866, 174.7756, "Wellington", "NZ", ""),
    ];

    #[test]
    fn twenty_four_points_resolve_to_the_right_country_and_region() {
        for &(lat, lon, name, cc, sub) in POINTS {
            let r = region_at(lat, lon).unwrap_or_else(|| panic!("{name}: no region"));
            assert_eq!(r.country, cc, "{name}");
            if !sub.is_empty() {
                assert_eq!(r.sub, sub, "{name}: subdivision");
            }
        }
    }

    #[test]
    fn open_ocean_has_no_country_and_a_coastal_point_snaps_to_land() {
        assert!(region_at(0.0, -30.0).is_none());
        // Off Dover, in the Channel, a few km from England.
        assert_eq!(region_at(51.05, 1.45).map(|r| r.country), Some("GB".to_string()).or(Some("FR".to_string())));
    }

    #[test]
    fn names_codes_and_zones() {
        assert_eq!(Region::new("GB", "ENG").label(), "United Kingdom (England)");
        assert_eq!(Region::new("DE", "").label(), "Germany");
        assert_eq!(country_code("United Kingdom"), Some("GB"));
        assert_eq!(country_code("united states"), Some("US"));
        assert_eq!(zone_near("US", 40.7, -74.0), Some("America/New_York"));
        assert_eq!(zone_near("AU", -33.9, 151.2), Some("Australia/Sydney"));
        assert_eq!(zone_near("AU", -31.9, 115.9), Some("Australia/Perth"));
    }
}
