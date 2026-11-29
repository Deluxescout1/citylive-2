//! Mapping from a [`world::Weather`] snapshot to per-effect intensities (all
//! weights in 0..1).  Pure and allocation-free; called once per `update`.
//!
//! Rain and snow intensity come from the precipitation rate (mm per the
//! Open-Meteo 15-min nowcast bucket: ~1.5 mm is a heavy shower), fog from the
//! fog flag or the reported visibility, dimming and cloud shadows from cloud
//! cover, and the wind slant from wind speed + direction.

use world::Weather;

/// Screen-space horizontal px per km/h of wind (the slant).  At 30 km/h that
/// is ~120 px/s drift against a 420-760 px/s rain fall — clearly slanted,
/// still gentle, matching the old CityLive `wfx` look.
pub const WIND_SLOPE: f32 = 4.0;

fn clamp01(v: f32) -> f32 {
    v.clamp(0.0, 1.0)
}

/// The per-effect weights for one frame.  `Flash`'s envelope is not part of
/// this (it is scheduled, not weather-derived).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Intensity {
    /// Rain density 0..1 (1 = downpour; the pool is full).
    pub rain: f32,
    /// Snow density 0..1.
    pub snow: f32,
    /// Mist strength 0..1 (drives the bottom-of-frame wash).
    pub fog: f32,
    /// Overcast dimming: 0 below 40 % cloud, 1.0 at 100 % cloud.
    pub dim: f32,
    /// Cloud-shadow blobs: 0 below 50 % cloud, 1.0 at 100 %.
    pub shadow: f32,
    /// WMO code ≥ 95: lightning strikes are scheduled.
    pub thunder: bool,
    /// Sandstorm density 0..1 (D66/D68: the desert's idiom for rain).
    pub dust: f32,
    /// Horizontal drift the particles should pick up, px/s, screen space
    /// (negative = left).  The camera faces south (H12 mapping): east is
    /// screen-left, so a wind *from the west* (dir 270°) pushes particles to
    /// the left, exactly like the legacy overlay.
    pub wind_x: f32,
    /// B153a: hail density 0..1 (WMO 96/99): white stones that bounce.
    pub hail: f32,
    /// B153a: glaze ice 0..1 (freezing rain/drizzle, 56/57/66/67).
    pub glaze: f32,
    /// B153a: snow grains share 0..1 (WMO 77): small hard fast grains.
    pub grains: f32,
    /// B153a: gale 0..1 from the gusts (40 km/h → 0, 100 km/h → 1).
    pub gale: f32,
    /// B153a: blizzard 0..1 (snow + gusts + low visibility); 1 = whiteout.
    pub blizzard: f32,
    /// B153a: heat 0..1 (30 °C → 0, 40 °C → 1): shimmer.
    pub heat: f32,
    /// B153a: bitter cold 0..1 (-5 °C → 0, -20 °C → 1): diamond dust, plumes.
    pub cold: f32,
    /// B153a: showers (bursts with sun between), not a steady fall.
    pub showers: bool,
}

/// The floor a degree gives a precipitation intensity, so light, moderate and
/// heavy stay distinct even when the reported rate does not say.
fn floor_of(d: world::weather::Degree) -> f32 {
    use world::weather::Degree::*;
    match d {
        Light => 0.18,
        Moderate => 0.42,
        Heavy => 0.78,
    }
}

impl Intensity {
    /// Derive the current weights from a live weather snapshot.
    pub fn from_weather(x: &Weather) -> Self {
        let f = x.flags();

        use world::weather::Condition as C;
        let cond = x.condition();
        let ex = x.extras();

        let mut rain = 0.0f32;
        if f.rain {
            // ~1.5 mm per 15-min bucket reads as a downpour.
            rain = clamp01(x.precip / 1.5);
            if let C::Rain(d) | C::FreezingRain(d) | C::RainShowers(d) = cond {
                rain = rain.max(floor_of(d));
            }
        }
        if f.drizzle {
            // Drizzle is never as dense as rain: light, moderate and dense each
            // have their own ceiling.
            use world::weather::Degree::*;
            let (base, cap) = match cond {
                C::Drizzle(Light) | C::FreezingDrizzle(Light) => (0.12, 0.30),
                C::Drizzle(Moderate) => (0.22, 0.45),
                C::Drizzle(Heavy) | C::FreezingDrizzle(Heavy) => (0.34, 0.62),
                _ => (0.2, 0.55),
            };
            rain = rain.max(clamp01(base + 0.35 * x.precip)).min(cap);
        }
        if f.thunder {
            // Storm codes (95-99) don't set the rain flag themselves, but a
            // thunderstorm is at least a brisk downpour.
            rain = rain.max(0.6).max(clamp01(x.precip / 1.2).min(1.0));
        }

        let mut snow = if f.snow {
            let mut s = clamp01(x.precip / 0.8);
            if let C::Snow(d) | C::SnowShowers(d) = cond {
                // The code's degree sets the base; the rate only adds to it (a
                // light snow at 1 mm is still lighter than a heavy one at 1 mm).
                let f0 = floor_of(d);
                s = f0 + (1.0 - f0) * clamp01(x.precip / 1.0);
            }
            if f.grains {
                s = s.max(0.45);
            }
            s
        } else {
            0.0
        };
        let hail = if f.hail {
            if x.code == 99 { clamp01(0.85 + x.precip / 8.0) } else { clamp01(0.45 + x.precip / 8.0) }
        } else {
            0.0
        };
        let glaze = if f.freezing {
            match cond {
                C::FreezingDrizzle(world::weather::Degree::Light) | C::FreezingRain(world::weather::Degree::Light) => 0.5,
                _ => 0.9,
            }
        } else {
            0.0
        };
        // A blizzard is a snowfall that cannot be seen through: dense, driven.
        let blizzard = if ex.whiteout { 1.0 } else if ex.blizzard { 0.7 } else { 0.0 };
        snow = snow.max(0.85 * blizzard);
        let gale = clamp01((x.gust.max(x.wind) - 40.0) / 60.0);
        let tc = x.temp_c();
        let heat = clamp01((tc - 30.0) / 10.0);
        let cold = clamp01((-5.0 - tc) / 15.0);

        // A dust storm (WMO 30-35) blows like a downpour made of sand.
        let dust = if f.dust {
            clamp01(0.35 + x.precip / 1.6)
        } else {
            0.0
        };

        // Fog flag wins (it *is* fog); otherwise low visibility mists the
        // scene (heavy rain, dust, coastal air). B76: a snowfall already veils
        // the frame with its own flakes and light, so it gets a quarter of that
        // wash. B153a: the scene is a few hundred metres across, so 5 km of
        // sight is clear air and the wash only builds below ~3 km (at 3 km it
        // is a faint milk, at 800 m the far buildings are gone); a fog code with
        // under 2 km of reported sight is graded (400 m or less = the full bank,
        // 1 km a thinner one); without a believable reading the code is the truth.
        let mut fog = if f.fog {
            x.visibility.map_or(1.0, |v| if v >= 2_000.0 { 1.0 } else { clamp01(1.15 - v / 1700.0).max(0.55) })
        } else {
            x.visibility.map_or(0.0, |v| clamp01((5_000.0 - v) / 4_600.0).powf(1.5))
        };
        if f.snow && !f.fog {
            fog *= 0.25;
        }

        if blizzard > 0.0 {
            fog = fog.max(0.35 + 0.5 * blizzard);
        }

        let dim = clamp01((x.cloud - 40.0) / 60.0);
        let shadow = clamp01((x.cloud - 50.0) / 50.0);

        // wind_dir is "from" (0 = N, 90 = E, ...).  Blowing-toward = dir + 180,
        // its east component is sin(to) = -sin(dir); screen-left is east, so
        // screen vx = +sin(dir) · wind · slope.  Missing direction defaults to
        // a west wind (270°), i.e. the legacy leftward slant.
        let dir = x.wind_dir.unwrap_or(270.0);
        // B153a: in a gale the gusts, not the mean, drive the slant.
        let blow = if ex.gale { x.wind.max(x.gust * 0.6) } else { x.wind };
        let wind_x = dir.to_radians().sin() * blow * WIND_SLOPE;

        Self {
            rain,
            snow,
            fog,
            dim,
            shadow,
            thunder: f.thunder,
            dust,
            wind_x,
            hail,
            glaze,
            grains: if f.grains { 1.0 } else { 0.0 },
            gale,
            blizzard,
            heat,
            cold,
            showers: f.showers,
        }
    }

    /// Any *weather-derived* effect to draw (excludes the scheduled flash).
    pub fn any(&self) -> bool {
        self.rain > 0.01
            || self.snow > 0.01
            || self.fog > 0.01
            || self.dust > 0.01
            || self.hail > 0.01
            || self.gale > 0.30
            || self.heat > 0.05
            || self.cold > 0.05
            || self.dim > 0.004
            || self.shadow > 0.004
    }
}
