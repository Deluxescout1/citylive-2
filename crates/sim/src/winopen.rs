//! B170 (D160): people open and close their windows with the weather.
//!
//! The lights plan (`winlights`) says which slots of a building are *in use*;
//! this module says which of those windows stand open. A window is open on a warm,
//! dry afternoon (more of them the warmer it is, fewest at night) and shut in rain,
//! snow, wind, fog and cold. When the weather turns bad each window closes at its
//! own minute over the next few minutes; when it clears each reopens after its own
//! wait, a quarter of an hour to three quarters. A storm closes everything.
//! Hot biomes run their offices and shops on air conditioning, so those stay shut,
//! and their houses shut the sun out through the afternoon.
//!
//! Pure functions of (building, hour, air, minutes since the weather turned): the
//! same save at the same hour in the same weather gives the same open windows.

use crate::{LotKind, Sim};
use map::Biome;

/// The weather as the windows need it. All 0..1 except wind (km/h).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Air {
    pub rain: f32,
    pub snow: f32,
    pub storm: f32,
    pub fog: f32,
    pub wind_kmh: f32,
    /// How mild: 0 = coat weather, 1 = shirt sleeves.
    pub warm: f32,
    /// Snow lying on the ground.
    pub snow_cover: f32,
    /// A dust storm: the desert's rain.
    pub dust: f32,
}

impl Default for Air {
    fn default() -> Air {
        Air { rain: 0.0, snow: 0.0, storm: 0.0, fog: 0.0, wind_kmh: 8.0, warm: 0.8, snow_cover: 0.0, dust: 0.0 }
    }
}

impl Air {
    /// Weather that closes windows (each at its own minute).
    pub fn bad(&self) -> bool {
        self.rain > 0.05
            || self.snow > 0.05
            || self.storm > 0.05
            || self.fog > 0.5
            || self.wind_kmh > 32.0
            || self.snow_cover > 0.2
            || self.dust > 0.1
            || self.warm < 0.12
    }

    /// Weather that shuts every window at once: a thunderstorm or a gale.
    pub fn gale(&self) -> bool {
        self.storm > 0.2 || self.wind_kmh > 48.0 || self.dust > 0.5
    }
}

/// Tracks how long the air has been bad, or good, in sim minutes.
#[derive(Clone, Copy, Debug, Default)]
pub struct AirClock {
    bad_since: Option<f64>,
    good_since: Option<f64>,
}

/// Minutes since the weather turned.
#[derive(Clone, Copy, Debug)]
pub struct Ages {
    /// Minutes the weather has been bad (0 when it is not).
    pub bad: f64,
    /// Minutes since it was last bad (infinite when it never was).
    pub good: f64,
}

impl Ages {
    /// Steady fair weather that has been fair for ever.
    pub const FAIR: Ages = Ages { bad: 0.0, good: f64::INFINITY };
}

impl AirClock {
    pub fn update(&mut self, now_min: f64, air: &Air) -> Ages {
        if air.bad() {
            self.good_since = None;
            let since = *self.bad_since.get_or_insert(now_min);
            Ages { bad: (now_min - since).max(0.0), good: 0.0 }
        } else {
            if self.bad_since.take().is_some() {
                self.good_since = Some(now_min);
            }
            match self.good_since {
                Some(g) => Ages { bad: 0.0, good: (now_min - g).max(0.0) },
                None => Ages::FAIR,
            }
        }
    }
}

fn hash(a: u64, b: u64) -> f32 {
    let mut x = a ^ b.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    x ^= x >> 15;
    x = x.wrapping_mul(0x2545_F491_4F6C_DD1D);
    x ^= x >> 13;
    (x & 0xFFFF) as f32 / 65535.0
}

/// How willing people are to have a window open at this hour, 0..1.
pub fn hour_curve(h: f64) -> f32 {
    const P: [(f64, f32); 10] = [
        (0.0, 0.04),
        (5.0, 0.02),
        (7.0, 0.25),
        (9.0, 0.55),
        (12.0, 0.8),
        (15.0, 1.0),
        (18.0, 0.9),
        (20.0, 0.55),
        (22.0, 0.25),
        (24.0, 0.04),
    ];
    let h = h.rem_euclid(24.0);
    for w in P.windows(2) {
        if h <= w[1].0 {
            let t = ((h - w[0].0) / (w[1].0 - w[0].0)) as f32;
            return w[0].1 + (w[1].1 - w[0].1) * t;
        }
    }
    P[9].1
}

fn is_home(k: LotKind) -> bool {
    matches!(
        k,
        LotKind::House | LotKind::Townhouse | LotKind::Apartment | LotKind::LogCabin | LotKind::Farmhouse | LotKind::Motel
    )
}

fn hot(b: Biome) -> bool {
    matches!(b, Biome::Desert | Biome::Tropical | Biome::Savanna | Biome::Volcanic)
}

fn cold(b: Biome) -> bool {
    matches!(b, Biome::Tundra | Biome::Alpine)
}

/// The share of a building's in-use windows that would be open in fair weather
/// at this hour: the cap of its kind times the hour times the warmth.
pub fn fair_share(kind: LotKind, biome: Biome, hour: f64, warm: f32) -> f32 {
    let (cap, ac) = if is_home(kind) {
        (0.55, false)
    } else {
        match kind {
            LotKind::Shop | LotKind::Store => (0.22, true),
            LotKind::Office => (0.10, true),
            // Sealed glazing, civic buildings, works: no.
            _ => (0.0, true),
        }
    };
    if ac && hot(biome) {
        return 0.0;
    }
    let mut warm = warm.clamp(0.0, 1.0);
    if cold(biome) {
        warm = warm.min(0.4);
    }
    let mut c = hour_curve(hour);
    // A hot biome's houses shut the sun out through the middle of the day.
    if hot(biome) && (11.0..18.0).contains(&hour.rem_euclid(24.0)) {
        c *= 0.15;
    }
    cap * c * warm
}

/// Is slot `j` of this building open? `lit` says the room is in use.
pub fn slot_open(
    kind: LotKind,
    seed: u32,
    j: u32,
    in_use: bool,
    biome: Biome,
    hour: f64,
    air: &Air,
    ages: Ages,
) -> bool {
    if air.gale() {
        return false;
    }
    let s = seed as u64;
    let home = is_home(kind);
    // A home's empty room may well have been left open; other buildings only
    // open the windows somebody is working behind.
    if !in_use && !(home && hash(s ^ 0x0E7, j as u64) < 0.50) {
        return false;
    }
    // The window's own minute: it never changes in step with the next one.
    let jitter = (hash(s ^ 0x0E5, j as u64) as f64 - 0.5) * 1.5;
    let p = fair_share(kind, biome, hour + jitter, air.warm);
    if hash(s ^ 0x0E3, j as u64) >= p {
        return false;
    }
    if air.bad() {
        // Closing: this window's own few minutes, 0.3 to 6.8.
        ages.bad < 0.3 + 6.5 * hash(s ^ 0x0E9, j as u64) as f64
    } else {
        // Reopening: its own wait after the weather cleared, 15 to 45 min.
        ages.good >= 15.0 + 30.0 * hash(s ^ 0x0EB, j as u64) as f64
    }
}

/// One building's open mask.
pub fn lot_open(kind: LotKind, seed: u32, lights: u64, biome: Biome, hour: f64, air: &Air, ages: Ages) -> u64 {
    if fair_share(kind, biome, 15.0, 1.0) <= 0.0 || air.gale() {
        return 0;
    }
    let mut bits = 0u64;
    for j in 0..crate::winlights::SLOTS {
        if slot_open(kind, seed, j, (lights >> j) & 1 == 1, biome, hour, air, ages) {
            bits |= 1 << j;
        }
    }
    bits
}

impl Sim {
    /// B170: which windows of every lot stand open. `lights` is the lights plan
    /// for the same hour (`window_plan`); indexed by lot.
    pub fn window_open_plan(&self, lights: &[u64], hour: f64, air: &Air, ages: Ages) -> Vec<u64> {
        self.lots
            .iter()
            .enumerate()
            .map(|(i, l)| {
                if !l.finished() {
                    return 0;
                }
                lot_open(l.kind, l.seed, lights.get(i).copied().unwrap_or(0), self.biome, hour, air, ages)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn share(kind: LotKind, biome: Biome, hour: f64, air: &Air, ages: Ages) -> f32 {
        let (mut open, mut total) = (0u32, 0u32);
        for seed in 0..400u32 {
            let m = lot_open(kind, seed.wrapping_mul(2654435761), u64::MAX, biome, hour, air, ages);
            open += m.count_ones();
            total += 64;
        }
        open as f32 / total as f32
    }

    fn warm_dry() -> Air {
        Air { warm: 1.0, ..Air::default() }
    }

    #[test]
    fn open_share_follows_weather_and_hour() {
        let k = LotKind::House;
        let b = Biome::Temperate;
        let afternoon = share(k, b, 15.0, &warm_dry(), Ages::FAIR);
        let night = share(k, b, 3.0, &warm_dry(), Ages::FAIR);
        let cool = share(k, b, 15.0, &Air { warm: 0.4, ..Air::default() }, Ages::FAIR);
        let cold_day = share(k, b, 15.0, &Air { warm: 0.0, ..Air::default() }, Ages { bad: 60.0, good: 0.0 });
        eprintln!("afternoon {afternoon} night {night} cool {cool} cold {cold_day}");
        assert!((0.30..=0.56).contains(&afternoon), "warm afternoon {afternoon}");
        assert!(night < 0.04, "night {night}");
        assert!(cool < afternoon * 0.6 && cool > 0.05, "cool {cool}");
        assert_eq!(cold_day, 0.0);
    }

    #[test]
    fn rain_closes_every_window_within_seven_minutes() {
        let rain = Air { rain: 0.5, warm: 1.0, ..Air::default() };
        let dry = share(LotKind::House, Biome::Temperate, 15.0, &warm_dry(), Ages::FAIR);
        let at0 = share(LotKind::House, Biome::Temperate, 15.0, &rain, Ages { bad: 0.0, good: 0.0 });
        let at3 = share(LotKind::House, Biome::Temperate, 15.0, &rain, Ages { bad: 3.0, good: 0.0 });
        let at7 = share(LotKind::House, Biome::Temperate, 15.0, &rain, Ages { bad: 7.0, good: 0.0 });
        eprintln!("dry {dry} rain+0 {at0} +3 {at3} +7 {at7}");
        assert!(at0 > dry * 0.9, "not all at once");
        assert!(at3 < at0 * 0.75 && at3 > 0.0, "a few minutes in: some shut some not");
        assert_eq!(at7, 0.0);
    }

    #[test]
    fn reopening_takes_a_while_and_a_storm_shuts_all() {
        let dry = warm_dry();
        let just = share(LotKind::House, Biome::Temperate, 15.0, &dry, Ages { bad: 0.0, good: 5.0 });
        let later = share(LotKind::House, Biome::Temperate, 15.0, &dry, Ages { bad: 0.0, good: 50.0 });
        assert_eq!(just, 0.0);
        assert!(later > 0.3);
        let storm = Air { storm: 1.0, rain: 0.9, wind_kmh: 60.0, warm: 1.0, ..Air::default() };
        for ages in [Ages::FAIR, Ages { bad: 0.0, good: 0.0 }, Ages { bad: 1.0, good: 0.0 }] {
            assert_eq!(share(LotKind::House, Biome::Temperate, 15.0, &storm, ages), 0.0);
        }
    }

    #[test]
    fn hot_biomes_keep_offices_shut() {
        let a = warm_dry();
        assert_eq!(share(LotKind::Office, Biome::Desert, 15.0, &a, Ages::FAIR), 0.0);
        assert_eq!(share(LotKind::Shop, Biome::Tropical, 15.0, &a, Ages::FAIR), 0.0);
        assert_eq!(share(LotKind::Tower, Biome::Temperate, 15.0, &a, Ages::FAIR), 0.0);
        assert!(share(LotKind::Office, Biome::Temperate, 15.0, &a, Ages::FAIR) > 0.03);
        let desert_noon = share(LotKind::House, Biome::Desert, 14.0, &a, Ages::FAIR);
        let desert_dusk = share(LotKind::House, Biome::Desert, 19.0, &a, Ages::FAIR);
        assert!(desert_noon < 0.1 && desert_dusk > desert_noon * 3.0);
    }

    #[test]
    fn a_sandstorm_shuts_the_desert() {
        let dust = Air { dust: 0.8, warm: 1.0, ..Air::default() };
        for ages in [Ages::FAIR, Ages { bad: 0.0, good: 0.0 }] {
            assert_eq!(share(LotKind::House, Biome::Desert, 19.0, &dust, ages), 0.0);
        }
        let haze = Air { dust: 0.2, warm: 1.0, ..Air::default() };
        assert!(share(LotKind::House, Biome::Desert, 19.0, &haze, Ages { bad: 0.0, good: 0.0 }) > 0.0, "a haze closes them over minutes, not at once");
        assert_eq!(share(LotKind::House, Biome::Desert, 19.0, &haze, Ages { bad: 8.0, good: 0.0 }), 0.0);
    }

    #[test]
    fn the_air_clock_counts_minutes() {
        let mut c = AirClock::default();
        let dry = Air::default();
        let rain = Air { rain: 0.4, ..Air::default() };
        assert!(c.update(0.0, &dry).good.is_infinite());
        assert_eq!(c.update(10.0, &rain).bad, 0.0);
        assert_eq!(c.update(14.0, &rain).bad, 4.0);
        assert_eq!(c.update(20.0, &dry).good, 0.0);
        assert_eq!(c.update(35.0, &dry).good, 15.0);
    }

    fn grown() -> Sim {
        let mut sim = Sim::with_focus_in(3, crate::Pace::Month, 82, 82, (41.0, 41.0), None);
        sim.run_to(45.0 * 86400.0);
        // The seed picks the biome; the test is about a mild-climate town.
        sim.biome = Biome::Temperate;
        sim
    }

    fn open_of(sim: &Sim, hour: f64, air: &Air, ages: Ages) -> u64 {
        let lights = sim.window_plan(hour, false);
        sim.window_open_plan(&lights, hour, air, ages).iter().map(|b| b.count_ones() as u64).sum()
    }

    /// The whole town: windows open on a warm afternoon (a fair few, not a
    /// facade of them), fewer at night, none in a storm, none seven minutes into
    /// rain, and the same save gives the same windows.
    #[test]
    fn a_town_opens_its_windows_by_weather_and_hour() {
        let sim = grown();
        let warm = warm_dry();
        let t = std::time::Instant::now();
        let aft = open_of(&sim, 15.0, &warm, Ages::FAIR);
        eprintln!("open plan + lights plan: {:.2} ms", t.elapsed().as_secs_f64() * 1000.0);
        let night = open_of(&sim, 3.0, &warm, Ages::FAIR);
        let cool = open_of(&sim, 15.0, &Air { warm: 0.4, ..Air::default() }, Ages::FAIR);
        let storm = Air { storm: 1.0, rain: 0.9, wind_kmh: 60.0, warm: 1.0, ..Air::default() };
        let rain = Air { rain: 0.5, warm: 1.0, ..Air::default() };
        let lots = sim.lots.iter().filter(|l| l.finished()).count() as u64;
        eprintln!("biome {:?} lots {lots}: afternoon {aft}, night {night}, cool {cool}", sim.biome);
        assert!(aft > lots / 2, "a warm afternoon has open windows: {aft} over {lots} lots");
        assert!(aft < lots * 20, "but not all of them: {aft}");
        assert!(night * 10 < aft, "night {night} vs afternoon {aft}");
        assert!(cool < aft, "cool {cool} vs warm {aft}");
        for ages in [Ages::FAIR, Ages { bad: 0.0, good: 0.0 }, Ages { bad: 3.0, good: 0.0 }] {
            assert_eq!(open_of(&sim, 15.0, &storm, ages), 0, "no window is open in a storm");
        }
        let r0 = open_of(&sim, 15.0, &rain, Ages { bad: 0.0, good: 0.0 });
        let r3 = open_of(&sim, 15.0, &rain, Ages { bad: 3.0, good: 0.0 });
        let r7 = open_of(&sim, 15.0, &rain, Ages { bad: 7.0, good: 0.0 });
        eprintln!("rain +0 {r0}, +3 {r3}, +7 {r7}");
        assert!(r0 > aft * 9 / 10, "rain has just begun: most are still open");
        assert!(r3 < r0 && r3 > 0, "three minutes on: some shut, some not");
        assert_eq!(r7, 0, "seven minutes on: all shut");
        assert_eq!(aft, open_of(&sim, 15.0, &warm, Ages::FAIR), "same save, same windows");
    }
}
