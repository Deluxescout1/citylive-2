//! B216: the World Magnetic Model (WMM2025) and runway designators.
//!
//! A runway is named for its magnetic heading over ten, rounded (ICAO Annex 14
//! Vol I 5.2.5): a strip laid along true 315° where the compass points 12° west
//! of true north reads 327° magnetic and is painted "33". The declination comes
//! from the NOAA/BGS World Magnetic Model 2025 (public domain, valid 2025.0 to
//! 2030.0), whose 12th-degree coefficients are bundled as
//! `data/WMM2025.COF` (4.5 KB, unchanged from NOAA's release of 2024-11-13).
//!
//! The synthesis follows the WMM2025 technical report: geodetic to geocentric
//! on the WGS-84 ellipsoid, Schmidt semi-normalised associated Legendre
//! functions, the field's north and east components in the geocentric frame
//! rotated back to the ellipsoid, and `D = atan2(Y, X)`. The test checks it
//! against NOAA's own published test values.

/// The coefficient file, as NOAA ships it.
const COF: &str = include_str!("../data/WMM2025.COF");

/// The model's degree.
const N: usize = 12;
/// The model's epoch.
const EPOCH: f64 = 2025.0;
/// The geomagnetic reference radius, km.
const A_REF: f64 = 6371.2;
/// WGS-84.
const WGS_A: f64 = 6378.137;
const WGS_F: f64 = 1.0 / 298.257223563;

struct Coeffs {
    g: [[f64; N + 1]; N + 1],
    h: [[f64; N + 1]; N + 1],
    gd: [[f64; N + 1]; N + 1],
    hd: [[f64; N + 1]; N + 1],
}

fn coeffs() -> &'static Coeffs {
    use std::sync::OnceLock;
    static C: OnceLock<Coeffs> = OnceLock::new();
    C.get_or_init(|| {
        let mut c = Coeffs {
            g: [[0.0; N + 1]; N + 1],
            h: [[0.0; N + 1]; N + 1],
            gd: [[0.0; N + 1]; N + 1],
            hd: [[0.0; N + 1]; N + 1],
        };
        for line in COF.lines().skip(1) {
            let f: Vec<&str> = line.split_whitespace().collect();
            if f.len() < 6 || f[0].starts_with("9999") {
                continue;
            }
            let (Ok(n), Ok(m)) = (f[0].parse::<usize>(), f[1].parse::<usize>()) else {
                continue;
            };
            if n > N || m > n {
                continue;
            }
            let v = |i: usize| f[i].parse::<f64>().unwrap_or(0.0);
            c.g[n][m] = v(2);
            c.h[n][m] = v(3);
            c.gd[n][m] = v(4);
            c.hd[n][m] = v(5);
        }
        c
    })
}

/// Schmidt semi-normalised associated Legendre functions P(n, m) of
/// `x = sin(geocentric latitude)`, `s = cos(...)`.
fn legendre(x: f64, s: f64) -> [[f64; N + 1]; N + 1] {
    let mut p = [[0.0; N + 1]; N + 1];
    p[0][0] = 1.0;
    for n in 1..=N {
        // The sectoral term.
        p[n][n] = if n == 1 {
            s
        } else {
            ((2 * n - 1) as f64 / (2 * n) as f64).sqrt() * s * p[n - 1][n - 1]
        };
        // The rest of the column, by the two-term recursion.
        for m in 0..n {
            let nn = n as f64;
            let mm = m as f64;
            let a = (2.0 * nn - 1.0) * x * p[n - 1][m];
            let b = if n >= 2 { ((nn - 1.0).powi(2) - mm * mm).max(0.0).sqrt() * p[n - 2][m] } else { 0.0 };
            p[n][m] = (a - b) / (nn * nn - mm * mm).sqrt();
        }
    }
    p
}

/// The field's (north X, east Y, down Z) components in nT at a geodetic
/// latitude and longitude (degrees), height above the ellipsoid (km) and
/// decimal year.
pub fn field(lat: f64, lon: f64, h_km: f64, year: f64) -> (f64, f64, f64) {
    let c = coeffs();
    let dt = year - EPOCH;
    let phi = lat.to_radians();
    let lam = lon.to_radians();
    let e2 = WGS_F * (2.0 - WGS_F);
    let rc = WGS_A / (1.0 - e2 * phi.sin().powi(2)).sqrt();
    let p = (rc + h_km) * phi.cos();
    let z = (rc * (1.0 - e2) + h_km) * phi.sin();
    let r = (p * p + z * z).sqrt();
    let phic = (z / r).asin();
    let pl = |ph: f64| legendre(ph.sin(), ph.cos());
    let pn = pl(phic);
    // dP/dphi' by a central difference: the functions are smooth and this keeps
    // the recursion in one place.
    let d = 1e-6;
    let (pa, pb) = (pl(phic + d), pl(phic - d));
    let (mut xs, mut ys, mut zs) = (0.0, 0.0, 0.0);
    for n in 1..=N {
        let ar = (A_REF / r).powi(n as i32 + 2);
        for m in 0..=n {
            let g = c.g[n][m] + dt * c.gd[n][m];
            let hh = c.h[n][m] + dt * c.hd[n][m];
            let (sm, cm) = ((m as f64) * lam).sin_cos();
            let dp = (pa[n][m] - pb[n][m]) / (2.0 * d);
            xs -= ar * (g * cm + hh * sm) * dp;
            ys += ar * (m as f64) * (g * sm - hh * cm) * pn[n][m];
            zs -= ar * (n as f64 + 1.0) * (g * cm + hh * sm) * pn[n][m];
        }
    }
    ys /= phic.cos().max(1e-9);
    // Back from the geocentric frame to the ellipsoid.
    let psi = phic - phi;
    let x = xs * psi.cos() - zs * psi.sin();
    let zz = xs * psi.sin() + zs * psi.cos();
    (x, ys, zz)
}

/// Magnetic declination in degrees (east positive) at sea level.
pub fn declination(lat: f64, lon: f64, year: f64) -> f64 {
    declination_at(lat, lon, 0.0, year)
}

/// Magnetic declination in degrees (east positive) at a height in km.
pub fn declination_at(lat: f64, lon: f64, h_km: f64, year: f64) -> f64 {
    // The model is valid 2025.0..2030.0; outside it the nearest edge is used
    // rather than extrapolating the secular variation for decades.
    let year = year.clamp(2025.0, 2030.0);
    let (x, y, _) = field(lat, lon, h_km, year);
    y.atan2(x).to_degrees()
}

/// The runway designator (1..=36) for a true heading and a declination: the
/// magnetic heading over ten, rounded, with 0 written as 36.
pub fn designator(true_heading: f64, declination: f64) -> u8 {
    let mag = (true_heading - declination).rem_euclid(360.0);
    let n = (mag / 10.0).round() as i32;
    let n = n.rem_euclid(36);
    if n == 0 { 36 } else { n as u8 }
}

/// True heading (degrees) of a step along the tile grid. The world's compass is
/// `render::light`'s: north is down-screen and east screen-left, so tile `+x`
/// points 315° (north-west) and `+y` 045° (north-east).
pub fn tile_heading(dx: f32, dy: f32) -> f64 {
    // toward(az) = ((cos az - sin az), (sin az + cos az)) / sqrt 2, inverted.
    let (x, y) = (dx as f64, dy as f64);
    let c = (x + y) / std::f64::consts::SQRT_2;
    let s = (y - x) / std::f64::consts::SQRT_2;
    s.atan2(c).to_degrees().rem_euclid(360.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// NOAA's WMM2025 test values (WMM2025_TestValues.txt): decimal year,
    /// height km, lat, lon, declination.
    const TV: [(f64, f64, f64, f64, f64); 14] = [
        (2025.0, 28.0, 89.0, -121.0, -99.77),
        (2025.0, 48.0, 80.0, -96.0, -29.91),
        (2025.0, 54.0, 82.0, 87.0, 54.89),
        (2025.0, 65.0, 43.0, 93.0, 0.50),
        (2025.0, 51.0, -33.0, 109.0, -5.49),
        (2025.0, 39.0, -59.0, -8.0, -15.75),
        (2025.0, 3.0, -50.0, -103.0, 27.96),
        (2025.0, 94.0, -29.0, -110.0, 15.74),
        (2025.0, 66.0, 14.0, 143.0, -0.19),
        (2025.0, 18.0, 0.0, 21.0, 1.29),
        (2025.5, 6.0, -36.0, -137.0, 20.28),
        (2025.5, 63.0, 26.0, 81.0, 0.51),
        (2025.5, 44.0, 33.0, -118.0, 11.10),
        (2026.0, 46.0, -24.0, -122.0, 14.01),
    ];

    #[test]
    fn matches_noaa_test_values() {
        for &(yr, h, lat, lon, want) in &TV {
            let got = declination_at(lat, lon, h, yr);
            assert!((got - want).abs() < 0.02, "({lat},{lon}) {yr} h {h}: {got:.3} vs NOAA {want}");
        }
    }

    #[test]
    fn compass_of_the_tile_grid() {
        assert!((tile_heading(1.0, 0.0) - 315.0).abs() < 1e-6);
        assert!((tile_heading(0.0, 1.0) - 45.0).abs() < 1e-6);
        assert!((tile_heading(-1.0, 0.0) - 135.0).abs() < 1e-6);
        assert!((tile_heading(0.0, -1.0) - 225.0).abs() < 1e-6);
        assert!((tile_heading(1.0, 1.0) - 0.0).abs() < 1e-6, "north is +x+y");
    }

    /// B216 acceptance: the painted number follows the WMM declination at three
    /// places with very different declinations.
    #[test]
    fn designators_follow_the_declination() {
        // (place, lat, lon, true heading of the runway, expected designator)
        // The expectation is worked from the published declination (NOAA
        // calculator, WMM2025, 2026-01-01): Pennsylvania ~12° W, London ~1° E,
        // Brisbane ~11° E.
        let cases = [
            ("Pennsylvania", 41.0, -75.0, 315.0, -12.0),
            ("London", 51.47, -0.45, 89.7, 1.0),
            ("Brisbane", -27.38, 153.12, 45.0, 11.3),
        ];
        for (name, lat, lon, th, approx) in cases {
            let d = declination(lat, lon, 2026.0);
            assert!((d - approx).abs() < 1.0, "{name}: declination {d:.2} vs about {approx}");
            let n = designator(th, d);
            let want = designator(th, approx);
            assert_eq!(n, want, "{name}: true {th} with declination {d:.2} gives {n}");
        }
        // The two ends of one runway are 18 apart.
        let d = declination(41.0, -75.0, 2026.0);
        assert_eq!(designator(315.0, d), 33, "Pennsylvania 315 true");
        assert_eq!(designator(135.0, d), 15, "Pennsylvania 135 true");
        // Heathrow's northern runway, true 089.7, is painted 09L/27R.
        let d = declination(51.47, -0.45, 2026.0);
        assert_eq!(designator(89.7, d), 9);
        assert_eq!(designator(269.7, d), 27);
        // North, written 36 not 0.
        assert_eq!(designator(2.0, 0.0), 36);
    }
}
