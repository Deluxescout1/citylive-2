//! B214: which named species play the layer's slots for a place and month.
//!
//! The layer keeps its fixed pool (B22: 12 crossing birds in 3 flocks, 6 gulls,
//! 8 ducks, 4 swans, 2 owls, 4 bats…). `Cast::pick` fills each slot group with a
//! species from the region pool that does that job; a group with no fitting
//! species keeps the generic sprite. Deterministic in (seed, place, month).

use crate::region;
use crate::species_data::{Biome, Flock, Hours, Row, ROWS};

pub const NONE: u8 = 255;

/// What a table row can do in the layer.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Role {
    /// A small or mid-sized bird that crosses the sky in loose flocks.
    Flock,
    Gull,
    /// Dabbling duck (paddles, head down).
    Duck,
    /// Big swimmer: swans and geese.
    Swan,
    Owl,
    /// Soaring bird (raptors, vultures, frigatebirds).
    Soar,
    /// Herons, cranes, waders: not cast into a slot yet (stage 2).
    Wader,
    Mammal,
}

pub fn role(r: &Row) -> Role {
    let g = |p: &str| r.sci.starts_with(p);
    if r.wingspan_m == 0.0 {
        Role::Mammal
    } else if matches!(r.hours, Hours::Night) {
        Role::Owl
    } else if g("Larus") || g("Chroicocephalus") || g("Sterna") {
        Role::Gull
    } else if g("Anas") {
        Role::Duck
    } else if g("Cygnus") || g("Branta") || g("Anser") {
        Role::Swan
    } else if matches!(r.flock, Flock::Soaring) {
        Role::Soar
    } else if g("Ardea") || g("Haematopus") || g("Grus") || g("Antigone") {
        Role::Wader
    } else {
        Role::Flock
    }
}

/// Is this row a swift (they scream low over the roofs on summer evenings)?
pub fn is_swift(r: &Row) -> bool {
    r.sci.starts_with("Apus") || r.sci.starts_with("Chaetura")
}

/// The species' table habitats a world of this biome offers.
pub fn habitats(b: map::Biome) -> &'static [Biome] {
    use map::Biome as M;
    match b {
        M::Desert => &[Biome::Urban, Biome::Desert, Biome::Wetland],
        M::Tropical | M::Bamboo | M::Islands | M::Lagoon => &[Biome::Urban, Biome::Tropical, Biome::Forest, Biome::Coast, Biome::Wetland],
        M::Tundra | M::Alpine | M::Highlands => &[Biome::Urban, Biome::Alpine, Biome::Forest, Biome::Wetland],
        M::Swamp => &[Biome::Urban, Biome::Wetland, Biome::Forest],
        _ => &[Biome::Urban, Biome::Forest, Biome::Coast, Biome::Wetland],
    }
}

/// Row indices present at a place, month and set of habitats (deduped, table order).
pub fn present(lat: f64, lon: f64, month0: u32, hab: &[Biome]) -> Vec<usize> {
    let mut out: Vec<usize> = Vec::new();
    for &b in hab {
        for r in region::pool(lat, lon, b, month0) {
            let i = ROWS.iter().position(|x| std::ptr::eq(x, r)).unwrap();
            if !out.contains(&i) {
                out.push(i);
            }
        }
    }
    out.sort_unstable();
    out
}

/// The cast for one place and month.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cast {
    /// One species per crossing flock.
    pub flock: [u8; 3],
    /// Circling over the water (gid 0..4) and perching on roofs (gid 4..).
    pub gull_circle: u8,
    pub gull_perch: u8,
    pub duck: u8,
    pub swan: u8,
    pub owl: u8,
    /// The species that flies the passage skein this month (geese, cranes).
    pub skein: u8,
    /// The species that murmurates at dusk (starlings).
    pub murm: u8,
}

impl Cast {
    pub const EMPTY: Cast = Cast {
        flock: [NONE; 3],
        gull_circle: NONE,
        gull_perch: NONE,
        duck: NONE,
        swan: NONE,
        owl: NONE,
        skein: NONE,
        murm: NONE,
    };

    pub fn pick(seed: u64, lat: f64, lon: f64, month0: u32, biome: map::Biome) -> Cast {
        let ids = present(lat, lon, month0, habitats(biome));
        let of = |want: &dyn Fn(&Row) -> bool| -> Vec<usize> { ids.iter().copied().filter(|&i| want(&ROWS[i])).collect() };
        let flockers = of(&|r| role(r) == Role::Flock && !matches!(r.flock, Flock::Solitary));
        let gulls = of(&|r| role(r) == Role::Gull);
        let coast_soar = of(&|r| role(r) == Role::Soar && r.biomes & Biome::Coast.bit() != 0);
        let ducks = of(&|r| role(r) == Role::Duck);
        let swans = of(&|r| role(r) == Role::Swan);
        let owls = of(&|r| role(r) == Role::Owl);
        let skein = of(&|r| matches!(r.flock, Flock::Skein));
        let murm = of(&|r| matches!(r.flock, Flock::Murmuration));

        // A small stable hash of (seed, month) to rotate the choice.
        let mut h = seed ^ 0x9E37_79B9_7F4A_7C15 ^ ((month0 as u64) << 32);
        let mut next = move || {
            h ^= h << 13;
            h ^= h >> 7;
            h ^= h << 17;
            h
        };
        let one = |v: &[usize], k: u64| -> u8 { if v.is_empty() { NONE } else { v[(k % v.len() as u64) as usize] as u8 } };

        let mut flock = [NONE; 3];
        if !flockers.is_empty() {
            let start = (next() % flockers.len() as u64) as usize;
            for (f, slot) in flock.iter_mut().enumerate() {
                *slot = flockers[(start + f) % flockers.len()] as u8;
            }
        }
        // Summer: put a swallow/swift/martin flock in when one is here, they are
        // the season's sign over a town.
        if let Some(&s) = flockers.iter().find(|&&i| ROWS[i].summer_visitor) {
            if !flock.contains(&(s as u8)) {
                flock[2] = s as u8;
            }
        }
        let gull_perch = one(&gulls, next());
        let gull_circle = if !coast_soar.is_empty() { one(&coast_soar, next()) } else { gull_perch };
        Cast {
            flock,
            gull_circle,
            gull_perch,
            duck: one(&ducks, next()),
            // A swan if the place has one, else a goose.
            swan: swans.first().map_or(NONE, |&i| i as u8),
            owl: one(&owls, next()),
            skein: skein.first().map_or(NONE, |&i| i as u8),
            murm: murm.first().map_or(NONE, |&i| i as u8),
        }
    }
}

/// Approximate sunrise and sunset (local solar hours) for a latitude and the
/// middle of a month (NOAA declination, refraction ignored). The wallpaper's
/// clock is local solar time too (`sky::local_hour`).
pub fn sun_hours(lat: f64, month0: u32) -> (f32, f32) {
    let doy = (month0 as f64) * 30.44 + 15.0;
    let decl = (23.44f64).to_radians() * ((360.0 / 365.0) * (doy + 284.0)).to_radians().sin();
    let x = -(lat.to_radians().tan()) * decl.tan();
    let h = if x <= -1.0 { 12.0 } else if x >= 1.0 { 0.0 } else { x.acos().to_degrees() / 15.0 };
    ((12.0 - h) as f32, (12.0 + h) as f32)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn name(i: u8) -> &'static str {
        if i == NONE { "-" } else { ROWS[i as usize].common }
    }

    #[test]
    fn london_buffalo_sydney_rio_casts() {
        let c = Cast::pick(1, 51.5, -0.12, 0, map::Biome::Temperate);
        assert_eq!(name(c.murm), "Common starling");
        assert!(name(c.gull_perch).contains("gull"), "{}", name(c.gull_perch));
        assert_eq!(name(c.duck), "Mallard");
        assert_eq!(name(c.swan), "Mute swan");
        let c = Cast::pick(1, 51.5, -0.12, 6, map::Biome::Temperate);
        assert!(c.flock.iter().any(|&i| ROWS[i as usize].summer_visitor), "a summer flock in July: {:?}", c.flock.map(name));
        let c = Cast::pick(1, 42.9, -78.9, 9, map::Biome::Temperate);
        assert_eq!(name(c.skein), "Canada goose");
        assert_eq!(name(c.swan), "Canada goose");
        let c = Cast::pick(1, -33.9, 151.2, 0, map::Biome::Temperate);
        assert_eq!(name(c.swan), "Black swan");
        assert_eq!(name(c.gull_perch), "Silver gull");
        assert!(c.flock.iter().any(|&i| name(i) == "Rainbow lorikeet" || name(i) == "Australian white ibis"), "{:?}", c.flock.map(name));
        let c = Cast::pick(1, -22.9, -43.2, 0, map::Biome::Tropical);
        assert!(matches!(name(c.gull_circle), "Magnificent frigatebird" | "Black vulture"), "{}", name(c.gull_circle));
        assert_eq!(name(c.gull_perch), "Kelp gull");
        assert_eq!(c.murm, NONE);
    }

    #[test]
    fn deterministic() {
        for m in 0..12 {
            assert_eq!(Cast::pick(7, 51.5, 0.0, m, map::Biome::Temperate), Cast::pick(7, 51.5, 0.0, m, map::Biome::Temperate));
        }
    }

    #[test]
    fn sun_hours_are_sane() {
        let (r, s) = sun_hours(51.5, 0);
        assert!((7.5..8.5).contains(&r) && (15.5..16.5).contains(&s), "{r} {s}");
        let (r, s) = sun_hours(51.5, 5);
        assert!((3.5..4.5).contains(&r) && (19.5..20.5).contains(&s), "{r} {s}");
        let (r, s) = sun_hours(1.3, 3);
        assert!((5.8..6.2).contains(&r) && (17.8..18.2).contains(&s));
    }
}
