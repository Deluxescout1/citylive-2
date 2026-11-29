//! Precise sun and moon for the sky and the light (B205 / D182 "sky and time").
//!
//! The old ports in [`crate::sun`] (NOAA simplified, city.js `sunTimes`) and
//! [`crate::moon`] (mean lunation + a two-term Moon) stay as they are because the
//! `parity` tests prove them against the original JS. They are not accurate
//! enough for "the sky over the user's place on the user's date" (D181): the
//! mean-lunation phase drifts up to ~14 h from the real phase instants and the
//! two-term Moon is off by up to a degree (several minutes of moonrise). This
//! module is what the sky and the light now read.
//!
//! References (all maths in code, no network):
//! * Jean Meeus, *Astronomical Algorithms*, 2nd ed. (Willmann-Bell 1998):
//!   ch.12 sidereal time, ch.13 horizontal coordinates and ch.14 parallactic
//!   angle, ch.16 refraction (Sæmundsson 1986), ch.22 nutation, ch.25 the Sun
//!   (low accuracy, ~0.01°), ch.40 topocentric correction, ch.47 the Moon
//!   (main ELP-2000/82 terms, ~10″ in longitude), ch.48 illuminated fraction
//!   and the position angle of the bright limb.
//! * ΔT (TT − UT): Espenak & Meeus (2006) polynomial, clamped to the IERS
//!   measured ~69.2 s for 2015–2035.
//! * Rise/set definitions follow USNO (aa.usno.navy.mil, "Rise, Set, and
//!   Twilight Definitions"): the Sun's centre at −0°50′ (34′ refraction + 16′
//!   semi-diameter); the Moon's *topocentric* upper limb on the horizon with 34′
//!   refraction; civil −6°, nautical −12°, astronomical −18°.
//!
//! Checked against the committed USNO fixture `tests/data/usno_2026.csv`
//! (`tests/usno.rs`): sun ≤ 1 min, moon ≤ 3 min, phases ≤ 30 min, illuminated
//! fraction ≤ 1 %.

use crate::astro::{ecl_to_eq, gast, moon_precise, nutation, sun_pos, topo_ra_dec};
use crate::model::julian_from_ms;

const DEG: f64 = std::f64::consts::PI / 180.0;
const AU_KM: f64 = 149_597_870.7;
const MOON_RADIUS_KM: f64 = 1_737.4;
/// USNO standard horizon refraction, 34′.
const REFRACTION_HORIZON: f64 = 34.0 / 60.0;
/// Sun's mean semi-diameter, 16′ (USNO uses the fixed value).
const SUN_SEMIDIAMETER: f64 = 16.0 / 60.0;
const DAY_MS: i64 = 86_400_000;

/// Photographers' light bands (Time and Date "Golden hour", PhotoPills): the
/// golden hour is sun altitude −4° … +6°, the blue hour −6° … −4°.
pub const GOLDEN_LOW: f64 = -4.0;
pub const GOLDEN_HIGH: f64 = 6.0;
pub const BLUE_LOW: f64 = -6.0;
/// USNO twilight depressions.
pub const CIVIL: f64 = -6.0;
pub const NAUTICAL: f64 = -12.0;
pub const ASTRONOMICAL: f64 = -18.0;

#[inline]
fn rev(x: f64) -> f64 {
    x.rem_euclid(360.0)
}

/// ΔT = TT − UT in seconds for a decimal year (Espenak & Meeus 2006; the
/// measured IERS value, ~69.2 s, for 2015–2035 where the polynomial runs high).
pub fn delta_t_seconds(year: f64) -> f64 {
    if (2015.0..=2035.0).contains(&year) {
        69.2
    } else if (2005.0..2050.0).contains(&year) {
        let t = year - 2000.0;
        62.92 + 0.32217 * t + 0.005589 * t * t
    } else {
        let u = (year - 1820.0) / 100.0;
        -20.0 + 32.0 * u * u
    }
}

/// Julian Ephemeris Day (TT) for a Unix ms instant.
pub fn jde(ms: i64) -> f64 {
    let jd = julian_from_ms(ms);
    let year = 2000.0 + (jd - 2_451_545.0) / 365.25;
    jd + delta_t_seconds(year) / 86_400.0
}

/// Apparent geocentric equatorial position.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Equatorial {
    /// Right ascension, degrees.
    pub ra: f64,
    /// Declination, degrees.
    pub dec: f64,
    /// Distance, km.
    pub dist_km: f64,
    /// Apparent ecliptic longitude, degrees (for phases).
    pub lon: f64,
}

/// The Sun, apparent (Meeus ch.25: apparent longitude with aberration and
/// nutation, true obliquity + 0.00256°·cos Ω).
pub fn sun_equatorial(ms: i64) -> Equatorial {
    let jd = jde(ms);
    let (lon, r) = sun_pos(jd);
    let t = (jd - 2_451_545.0) / 36_525.0;
    let om = 125.04 - 1934.136 * t;
    let eps = nutation(jd).1 + 0.002_56 * (om * DEG).cos();
    let e = ecl_to_eq(lon, 0.0, eps);
    Equatorial { ra: e.ra * 15.0, dec: e.dec, dist_km: r * AU_KM, lon }
}

/// The Moon, apparent geocentric (Meeus ch.47 + nutation in longitude).
pub fn moon_equatorial(ms: i64) -> Equatorial {
    let jd = jde(ms);
    let (lon, lat, dist) = moon_precise(jd);
    let (dpsi, eps) = nutation(jd);
    let lon = rev(lon + dpsi);
    let e = ecl_to_eq(lon, lat, eps);
    Equatorial { ra: e.ra * 15.0, dec: e.dec, dist_km: dist, lon }
}

/// Geometric (airless) altitude/azimuth (deg; azimuth from north,
/// east-positive) of an apparent RA/Dec (deg) — Meeus ch.13 with the apparent
/// sidereal time of ch.12 (UT for the Earth's rotation).
pub fn horizontal(ra: f64, dec: f64, ms: i64, lat: f64, lon: f64) -> (f64, f64) {
    let h = rev(gast(julian_from_ms(ms)) + lon - ra) * DEG;
    let (sd, cd) = ((dec * DEG).sin(), (dec * DEG).cos());
    let (sl, cl) = ((lat * DEG).sin(), (lat * DEG).cos());
    let alt = (sd * sl + cd * cl * h.cos()).clamp(-1.0, 1.0).asin();
    // Meeus 13.5 measures from the south; +180 turns it to north-based.
    let az = h.sin().atan2(h.cos() * sl - (dec * DEG).tan() * cl);
    (alt / DEG, rev(az / DEG + 180.0))
}

/// Atmospheric refraction (deg) to add to a *true* altitude (deg): Sæmundsson
/// (1986), Meeus eq. 16.4, for 10 °C and 1010 hPa. Clamped below −1° where the
/// formula is meaningless (the body is out of sight anyway).
pub fn refraction(true_alt: f64) -> f64 {
    let h = true_alt.max(-1.0);
    let r_arcmin = 1.02 / ((h + 10.3 / (h + 5.11)) * DEG).tan();
    // Sæmundsson includes a −0.0019279 arcmin offset so R = 0 at the zenith.
    ((r_arcmin + 0.001_927_9) / 60.0).max(0.0)
}

/// Where a body is for the observer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    /// Apparent altitude (deg) including refraction — what the eye sees.
    pub alt: f64,
    /// Geometric altitude (deg), no refraction (topocentric for the Moon).
    pub alt_true: f64,
    /// Azimuth (deg from north, east-positive).
    pub az: f64,
}

/// The Sun for an observer. Parallax (8.8″) is ignored.
pub fn sun_place(ms: i64, lat: f64, lon: f64) -> Place {
    let e = sun_equatorial(ms);
    let (alt, az) = horizontal(e.ra, e.dec, ms, lat, lon);
    Place { alt: alt + refraction(alt), alt_true: alt, az }
}

/// The Moon's topocentric RA/Dec (deg) and distance (km) for the observer
/// (Meeus ch.40: parallax is up to ~1°, which is minutes of moonrise).
fn moon_topocentric(ms: i64, lat: f64, lon: f64) -> (f64, f64, f64) {
    let e = moon_equatorial(ms);
    let (ra, dec, q) = topo_ra_dec(e.ra, e.dec, e.dist_km, julian_from_ms(ms), lat, lon);
    (ra, dec, e.dist_km * q)
}

/// The Moon for an observer (topocentric, refracted).
pub fn moon_place(ms: i64, lat: f64, lon: f64) -> Place {
    let (ra, dec, _) = moon_topocentric(ms, lat, lon);
    let (alt, az) = horizontal(ra, dec, ms, lat, lon);
    Place { alt: alt + refraction(alt), alt_true: alt, az }
}

/// The Moon's illumination, Meeus ch.48.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MoonLight {
    /// Illuminated fraction k = (1 + cos i)/2, 0..=1.
    pub fraction: f64,
    /// Phase angle i (deg), 0 = full, 180 = new.
    pub phase_angle: f64,
    /// Lunation 0 = new … 0.25 first quarter … 0.5 full … 0.75 last quarter,
    /// from the real elongation in longitude (Moon − Sun).
    pub lunation: f64,
    /// Position angle χ of the bright limb's midpoint (deg), from the north
    /// point of the disc towards the east (Meeus 48.5).
    pub limb_pa: f64,
    /// χ − q: the bright limb's angle from the observer's *zenith* (deg),
    /// counter-clockwise on a sky picture (towards the east/left when facing
    /// the Moon). This is the one the screen uses: rotate the lit side by it.
    pub limb_zenith: f64,
}

/// Illuminated fraction, phase angle and bright limb (Meeus ch.48, eqs. 48.2,
/// 48.3, 48.5; parallactic angle 14.1). Geocentric fraction (what USNO lists);
/// the bright limb is turned to the observer's zenith with the parallactic
/// angle so the lit side points at the real sun.
pub fn moon_light(ms: i64, lat: f64, lon: f64) -> MoonLight {
    let s = sun_equatorial(ms);
    let m = moon_equatorial(ms);
    let (a0, d0) = (s.ra * DEG, s.dec * DEG);
    let (a, d) = (m.ra * DEG, m.dec * DEG);
    let cos_psi = d0.sin() * d.sin() + d0.cos() * d.cos() * (a0 - a).cos();
    let psi = cos_psi.clamp(-1.0, 1.0).acos();
    let i = (s.dist_km * psi.sin()).atan2(m.dist_km - s.dist_km * cos_psi);
    let fraction = (1.0 + i.cos()) / 2.0;
    let chi = (d0.cos() * (a0 - a).sin()).atan2(d0.sin() * d.cos() - d0.cos() * d.sin() * (a0 - a).cos());
    // Parallactic angle q (Meeus 14.1) at the Moon's hour angle.
    let h = rev(gast(julian_from_ms(ms)) + lon - m.ra) * DEG;
    let phi = lat * DEG;
    let q = h.sin().atan2(phi.tan() * d.cos() - d.sin() * h.cos());
    MoonLight {
        fraction,
        phase_angle: i / DEG,
        lunation: rev(m.lon - s.lon) / 360.0,
        limb_pa: rev(chi / DEG),
        limb_zenith: rev((chi - q) / DEG),
    }
}

/// Elongation in longitude Moon − Sun (deg, 0..360): 0 new, 90 first quarter,
/// 180 full, 270 last quarter (Meeus ch.49's definition of the phases).
pub fn elongation(ms: i64) -> f64 {
    rev(moon_equatorial(ms).lon - sun_equatorial(ms).lon)
}

/// The next instant (Unix ms) at or after `from` when the Moon reaches the
/// given phase elongation (0/90/180/270), within 31 days.
pub fn next_phase(from: i64, target_deg: f64) -> Option<i64> {
    let f = |t: i64| {
        let d = rev(elongation(t) - target_deg);
        if d > 180.0 { d - 360.0 } else { d }
    };
    let step = 6 * 3_600_000i64;
    let mut t0 = from;
    let mut f0 = f(t0);
    while t0 < from + 31 * DAY_MS {
        let t1 = t0 + step;
        let f1 = f(t1);
        // Elongation grows ~12°/day; a −→+ crossing near zero is the phase
        // (the ±180 wrap jumps the other way and is skipped).
        if f0 < 0.0 && f1 >= 0.0 && f1 - f0 < 90.0 {
            return Some(bisect(t0, t1, f));
        }
        t0 = t1;
        f0 = f1;
    }
    None
}

fn bisect(mut lo: i64, mut hi: i64, f: impl Fn(i64) -> f64) -> i64 {
    let flo = f(lo) < 0.0;
    while hi - lo > 1_000 {
        let mid = lo + (hi - lo) / 2;
        if (f(mid) < 0.0) == flo {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    lo + (hi - lo) / 2
}

/// A rise, set or twilight crossing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Crossing {
    /// Unix ms.
    pub ms: i64,
    /// True when the body is climbing through the altitude (rise / dawn).
    pub rising: bool,
}

/// Every crossing of geometric altitude `h0` by `alt_of` in [start, end),
/// scanned at 10 min and bisected to 1 s.
fn crossings(start: i64, end: i64, h0: impl Fn(i64) -> f64, alt_of: impl Fn(i64) -> f64) -> Vec<Crossing> {
    let f = |t: i64| alt_of(t) - h0(t);
    let step = 10 * 60_000i64;
    let mut out = Vec::new();
    let mut t0 = start;
    let mut f0 = f(t0);
    while t0 < end {
        let t1 = (t0 + step).min(end);
        let f1 = f(t1);
        if (f0 < 0.0) != (f1 < 0.0) {
            out.push(Crossing { ms: bisect(t0, t1, f), rising: f1 > f0 });
        }
        t0 = t1;
        f0 = f1;
    }
    out
}

/// Sun crossings of a depression in [start, end): `depression = None` is
/// sunrise/sunset (centre at −0°50′, USNO), `Some(-6.0)` civil twilight etc.
pub fn sun_crossings(start: i64, end: i64, lat: f64, lon: f64, depression: Option<f64>) -> Vec<Crossing> {
    let h0 = depression.unwrap_or(-(REFRACTION_HORIZON + SUN_SEMIDIAMETER));
    crossings(start, end, |_| h0, |t| sun_place(t, lat, lon).alt_true)
}

/// Moonrise/moonset in [start, end): the topocentric upper limb on the
/// horizon with 34′ refraction (USNO).
pub fn moon_crossings(start: i64, end: i64, lat: f64, lon: f64) -> Vec<Crossing> {
    // Cache the distance once per call: the semi-diameter changes by < 1″ a day.
    let dist = moon_topocentric(start + (end - start) / 2, lat, lon).2;
    let sd = (MOON_RADIUS_KM / dist).asin() / DEG;
    crossings(start, end, |_| -(REFRACTION_HORIZON + sd), |t| moon_place(t, lat, lon).alt_true)
}

/// The light band the sun's (apparent) altitude is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LightBand {
    Day,
    /// −4° … +6°.
    Golden,
    /// −6° … −4°.
    Blue,
    /// −12° … −6°.
    Nautical,
    /// −18° … −12°.
    Astronomical,
    Night,
}

pub fn light_band(sun_alt: f64) -> LightBand {
    if sun_alt >= GOLDEN_HIGH {
        LightBand::Day
    } else if sun_alt >= GOLDEN_LOW {
        LightBand::Golden
    } else if sun_alt >= BLUE_LOW {
        LightBand::Blue
    } else if sun_alt >= NAUTICAL {
        LightBand::Nautical
    } else if sun_alt >= ASTRONOMICAL {
        LightBand::Astronomical
    } else {
        LightBand::Night
    }
}

/// 0..1 smooth weight of "golden hour": 1 inside −4°…+6°, eased to 0 over 2°
/// on either side so the light changes minute by minute without a step (D96).
pub fn golden_weight(sun_alt: f64) -> f64 {
    let ease = |x: f64| {
        let u = x.clamp(0.0, 1.0);
        u * u * (3.0 - 2.0 * u)
    };
    ease((sun_alt - (GOLDEN_LOW - 2.0)) / 2.0) * ease(((GOLDEN_HIGH + 2.0) - sun_alt) / 2.0)
}

/// 0..1 smooth weight of "blue hour" (−6°…−4°, eased over 1.5°).
pub fn blue_weight(sun_alt: f64) -> f64 {
    let ease = |x: f64| {
        let u = x.clamp(0.0, 1.0);
        u * u * (3.0 - 2.0 * u)
    };
    ease((sun_alt - (BLUE_LOW - 1.5)) / 1.5) * ease(((GOLDEN_LOW + 1.5) - sun_alt) / 1.5)
}

/// Bortle-like naked-eye limiting magnitude for a light-pollution level
/// 0 (dark site) … 1 (city centre): ~4.5 rural, ~3 suburb, ~2 city centre
/// (B205; Bortle 2001 *Sky & Telescope* scale, the bundled catalogue stops at
/// 4.5). Twilight lowers it further: below the sun at −18° nothing changes, at
/// −6° only the ~mag 1 stars are left.
pub fn limiting_magnitude(light_pollution: f64, sun_alt: f64) -> f64 {
    let lp = light_pollution.clamp(0.0, 1.0);
    // 0 → 4.5, 0.4 → 3.0, 0.85+ → 2.0 (piecewise linear).
    let city = if lp < 0.4 { 4.5 - 1.5 * lp / 0.4 } else { (3.0 - (lp - 0.4) / 0.45).max(2.0) };
    let tw = ((sun_alt - ASTRONOMICAL) / (CIVIL - ASTRONOMICAL)).clamp(0.0, 1.0);
    city - tw * (city - 1.0).max(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meeus_example_25a_sun() {
        // Meeus example 25.a: 1992 Oct 13.0 TD, apparent RA 198.38083°, Dec −7.78507°.
        let jd = 2_448_908.5;
        let ms = ((jd - 2_440_587.5) * 86_400_000.0) as i64 - (delta_t_seconds(1992.8) * 1000.0) as i64;
        let e = sun_equatorial(ms);
        assert!((e.ra - 198.380_83).abs() < 0.01, "ra {}", e.ra);
        assert!((e.dec - -7.785_07).abs() < 0.01, "dec {}", e.dec);
    }

    #[test]
    fn meeus_example_48a_illuminated_fraction() {
        // Example 48.a: 1992 April 12, 0h TD → k = 0.6786.
        let jd = 2_448_724.5;
        let ms = ((jd - 2_440_587.5) * 86_400_000.0) as i64 - (delta_t_seconds(1992.3) * 1000.0) as i64;
        let l = moon_light(ms, 0.0, 0.0);
        assert!((l.fraction - 0.6786).abs() < 0.002, "k {}", l.fraction);
        // χ = 285.0° in the example.
        assert!((l.limb_pa - 285.0).abs() < 0.5, "chi {}", l.limb_pa);
    }

    #[test]
    fn refraction_at_horizon_is_about_34_arcmin() {
        let r = refraction(-0.5) * 60.0;
        assert!((r - 34.0).abs() < 4.0, "{r}");
        assert!(refraction(90.0).abs() < 1e-4);
    }

    #[test]
    fn golden_and_blue_hour_bands_are_at_the_stated_altitudes() {
        assert_eq!(light_band(6.01), LightBand::Day);
        assert_eq!(light_band(5.99), LightBand::Golden);
        assert_eq!(light_band(-3.99), LightBand::Golden);
        assert_eq!(light_band(-4.01), LightBand::Blue);
        assert_eq!(light_band(-5.99), LightBand::Blue);
        assert_eq!(light_band(-6.01), LightBand::Nautical);
        assert_eq!(light_band(-12.01), LightBand::Astronomical);
        assert_eq!(light_band(-18.01), LightBand::Night);
        assert_eq!(golden_weight(0.0), 1.0);
        assert_eq!(golden_weight(-4.0), 1.0);
        assert_eq!(golden_weight(6.0), 1.0);
        assert_eq!(golden_weight(9.0), 0.0);
        assert_eq!(golden_weight(-7.0), 0.0);
        assert_eq!(blue_weight(-5.0), 1.0);
        assert_eq!(blue_weight(0.0), 0.0);
        // Smooth: no step bigger than 0.05 per 0.05° (≈ 12 s of sun motion).
        let mut prev = golden_weight(-10.0);
        let mut a = -10.0;
        while a < 10.0 {
            a += 0.05;
            let g = golden_weight(a);
            assert!((g - prev).abs() < 0.05, "step at {a}");
            prev = g;
        }
    }

    #[test]
    fn limiting_magnitude_follows_bortle() {
        assert!((limiting_magnitude(0.0, -30.0) - 4.5).abs() < 1e-9);
        assert!((limiting_magnitude(0.4, -30.0) - 3.0).abs() < 1e-9);
        assert!((limiting_magnitude(0.85, -30.0) - 2.0).abs() < 1e-9);
        assert!((limiting_magnitude(0.0, -6.0) - 1.0).abs() < 1e-9);
    }

    #[test]
    fn bright_limb_points_at_the_sun_on_the_sky() {
        // Cross-check χ − q against the great-circle direction to the Sun in
        // the observer's own frame, for many instants and two hemispheres.
        let base = 1_782_777_600_000i64;
        for (lat, lon) in [(51.5, -0.13), (-33.87, 151.21)] {
            for k in 0..60 {
                let ms = base + k * 11 * 3_600_000;
                let m = moon_place(ms, lat, lon);
                let s = sun_place(ms, lat, lon);
                let l = moon_light(ms, lat, lon);
                if l.fraction > 0.97 || l.fraction < 0.03 {
                    continue; // limb direction is ill-defined near full/new
                }
                let v = |alt: f64, az: f64| {
                    let (a, z) = (alt * DEG, az * DEG);
                    [a.cos() * z.sin(), a.cos() * z.cos(), a.sin()] // east, north, up
                };
                let pm = v(m.alt_true, m.az);
                let ps = v(s.alt_true, s.az);
                // Tangent-plane basis at the Moon: "up" towards the zenith, "left"
                // (decreasing azimuth) as seen facing the Moon.
                let (a, z) = (m.alt_true * DEG, m.az * DEG);
                let up = [-a.sin() * z.sin(), -a.sin() * z.cos(), a.cos()];
                let left = [-z.cos(), z.sin(), 0.0];
                let dot = |p: [f64; 3], q: [f64; 3]| p[0] * q[0] + p[1] * q[1] + p[2] * q[2];
                let d = [ps[0] - pm[0], ps[1] - pm[1], ps[2] - pm[2]];
                let ang = rev(dot(d, left).atan2(dot(d, up)) / DEG);
                let diff = (ang - l.limb_zenith + 540.0).rem_euclid(360.0) - 180.0;
                assert!(diff.abs() < 3.0, "lat {lat} k {k}: tangent {ang} vs chi-q {}", l.limb_zenith);
            }
        }
    }
}
