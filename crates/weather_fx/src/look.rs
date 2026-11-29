//! The weather *book*: what the ground and the overlays are told (B27).
//!
//! `world::Weather` is a snapshot of the last Open-Meteo fetch (or of a
//! `--weather` override). A city, though, has **memory**: the roads are still
//! wet twenty minutes after it stops raining, and snow lies until it melts. This
//! module keeps that small amount of state and translates it into the two things
//! the renderer wants:
//!
//! * [`render::terrain::WeatherLook`] — cloud, wet roads, snow cover (read by the
//!   terrain and the buildings when they are rasterised);
//! * [`Fx`] — the overlay particles (rain streaks, flakes, fog, lightning).
//!
//! Everything is a pure function of the snapshots it has been fed, so replaying
//! the same weather gives the same city.

use render::terrain::WeatherLook;
use world::Weather;

use crate::Fx;

/// How fast the roads dry out (1 = bone dry), and how fast they soak.
const DRY_PER_SEC: f32 = 1.0 / 300.0;
const SOAK_PER_SEC: f32 = 1.0 / 120.0;
/// B153a: snow lies by depth. 8 cm is a full white cover (a deck, a lawn, a
/// roof are all hidden by then); the rate of fall comes from Open-Meteo's
/// `snowfall` (cm in the last hour) or, if it is missing, from the code's own
/// degree. A moderate fall (1 cm/h) is a full cover in eight hours; a heavy
/// one (2.5 cm/h) in about three.
const FULL_CM: f32 = 8.0;
/// B153a: a thaw takes about a centimetre a day off per °C above freezing (the
/// degree-day rule): +5 °C is 5 cm a day, so a full 8 cm cover is gone in a day
/// and a half, and +1 °C takes a week.
const MELT_CM_H_PER_C: f32 = 0.045;
/// Frozen snow sublimates and settles a little: cm per hour below 0 °C.
const SETTLE_CM_H: f32 = 0.03;
/// B76: a dry spell is 3 days of no rain to start showing and 4 more to be a
/// drought (the grass in the parks goes patchy yellow).
const DRY_START_SEC: f32 = 3.0 * 86_400.0;
const DRY_FULL_SEC: f32 = 4.0 * 86_400.0;

/// B153a: the rate of snowfall (cm/h) a snapshot implies.
pub fn snow_rate_cm_h(wx: &Weather) -> f32 {
    use world::weather::{Condition as C, Degree as D};
    let f = wx.flags();
    if !f.snow {
        return 0.0;
    }
    if let Some(r) = wx.snow {
        if r > 0.0 {
            return r;
        }
    }
    let base = match wx.condition() {
        C::Snow(D::Light) | C::SnowShowers(D::Light) => 0.3,
        C::Snow(D::Moderate) => 1.0,
        C::Snow(D::Heavy) | C::SnowShowers(D::Heavy) => 2.5,
        C::SnowGrains => 0.2,
        _ => 0.8,
    };
    if f.showers { base * 0.6 } else { base }
}

/// B153a: how much of a snowfall sticks. Wet snow at the freezing point lies
/// poorly; above ~3.5 °C it does not lie at all.
pub fn stick(tc: f32) -> f32 {
    if tc <= 0.5 {
        1.0
    } else if tc >= 3.5 {
        0.0
    } else {
        1.0 - (tc - 0.5) / 3.0
    }
}

/// Weather with a memory.
#[derive(Debug, Clone, Copy)]
pub struct WeatherBook {
    /// Roads wetness, 0..1.
    pub wet: f32,
    /// Snow lying on the ground and roofs, 0..1 (a full white cover at 8 cm).
    pub snow_cover: f32,
    /// D140: the standing pack in cm, uncapped — what the drawing is to scale
    /// against (3 in a man's ankle, 12 his shin, 24 his knee).
    pub depth_cm: f32,
    /// B153a: glaze ice lying on everything (freezing rain), 0..1.
    pub glaze: f32,
    /// B153a: slush where snow is melting, 0..1.
    pub slush: f32,
    /// B153a: hailstones on the ground, 0..1.
    pub hail_cover: f32,
    /// B153a: rime on trees and fences, 0..1.
    pub rime: f32,
    /// B207: hours since snow last fell on the pack that lies now (0 while it
    /// snows; the snowmen go up the day after).
    pub snow_age_h: f32,
    /// Seconds since the last rain (B76).
    dry_secs: f64,
    /// Frost on the grass, 0..1, set from the hour and the temperature by the
    /// caller (B76).
    frost: f32,
    /// B153a: dew on the grass, 0..1, set by the caller (calm clear morning).
    dew: f32,
    /// Has the first update run (and assumed two hours of history)?
    started: bool,
    /// The last look handed to the renderer.
    pub look: WeatherLook,
    /// B67: the look follows the forecast through a spring (see [`crate::ease`]).
    ease: crate::ease::LookEase,
}

impl Default for WeatherBook {
    fn default() -> Self {
        Self {
            wet: 0.0,
            snow_cover: 0.0,
            depth_cm: 0.0,
            glaze: 0.0,
            slush: 0.0,
            hail_cover: 0.0,
            rime: 0.0,
            snow_age_h: 0.0,
            dry_secs: 0.0,
            frost: 0.0,
            dew: 0.0,
            started: false,
            look: WeatherLook::default(),
            ease: crate::ease::LookEase::default(),
        }
    }
}

impl WeatherBook {
    /// B76: the frost this dawn should show (0..1). The caller knows the hour
    /// and the temperature; the book only carries it into the look.
    pub fn set_frost(&mut self, frost: f32) {
        self.frost = frost.clamp(0.0, 1.0);
    }

    /// B153a: dew on the grass (a calm, clear, mild morning), 0..1.
    pub fn set_dew(&mut self, dew: f32) {
        self.dew = dew.clamp(0.0, 1.0);
    }

    /// Advance the book by `dt` seconds of a weather snapshot and return the look.
    ///
    /// The first call assumes the weather has been what it is now for the last
    /// two hours (a wallpaper started in a snowfall is not bare ground).
    pub fn update(&mut self, dt: f32, wx: &Weather) -> WeatherLook {
        if !self.started {
            self.started = true;
            for _ in 0..1440 {
                self.step(5.0, wx);
            }
            // D140: a wallpaper that starts in winter adopts the reported pack
            // (the two hours of assumed history say nothing about a metre of
            // snow that fell last night).
            if let Some(d) = wx.snow_depth {
                if d > self.depth_cm {
                    self.depth_cm = d;
                    self.snow_cover = (d / FULL_CM).min(1.0);
                }
            }
        }
        let raw = self.step(dt, wx);
        self.look = self.ease.step(&raw, dt.clamp(0.0, 5.0));
        self.look
    }

    /// A book that starts empty: no assumed history (tests, the weather lab).
    pub fn fresh() -> Self {
        Self { started: true, ..Self::default() }
    }

    /// The raw (un-eased) look this snapshot makes of the book now.
    pub fn raw_look(&self, wx: &Weather) -> WeatherLook {
        let mut b = *self;
        b.step(0.0, wx)
    }

    /// Advance the book's memory by `dt` and return the raw look.
    fn step(&mut self, dt: f32, wx: &Weather) -> WeatherLook {
        let dt = dt.clamp(0.0, 5.0);
        let f = wx.flags();
        let tc = wx.temp_c();
        let raining = f.rain || f.drizzle || f.thunder;
        if raining {
            self.wet = (self.wet + dt * SOAK_PER_SEC * 4.0).min(1.0);
            self.dry_secs = 0.0;
        } else {
            self.wet = (self.wet - dt * DRY_PER_SEC).max(0.0);
            self.dry_secs += dt as f64;
        }

        // ---- snow: the pack in cm, D140. Built from the rate of fall and the
        // temperature, melted by the degree-day rule (more with rain, more in
        // sun on a clear sky), packed down by rain, settled a little under
        // its own weight below freezing. `snow_cover` is the *look* (a full
        // white cover at 8 cm); `depth_cm` is the truth the drawing scales.
        let hours = dt / 3600.0;
        let rate = snow_rate_cm_h(wx);
        let stuck = rate * stick(tc);
        // Wet snow that does not lie is slush on the roads.
        let wet_snow = rate > 0.0 && tc > 0.0 && tc < 5.0;
        let sun = (100.0 - wx.cloud.clamp(0.0, 100.0)) / 100.0;
        let mut cm = self.depth_cm + stuck * hours;
        let melt = if tc > 0.0 {
            // Rain on snow takes it faster; a bare sky adds a touch of solar
            // melt (the degree-day rule is the base, the sun only helps).
            tc * MELT_CM_H_PER_C * if raining { 1.6 } else { 1.0 } * (1.0 + 0.03 * sun)
        } else {
            -SETTLE_CM_H
        } + if raining { 0.25 } else { 0.0 }; // rain packs the pack down
        if melt > 0.0 {
            cm = (cm - melt * hours).max(0.0);
        } else {
            cm = (cm + melt * hours).max(0.0);
        }
        self.depth_cm = cm;
        self.snow_cover = (cm / FULL_CM).clamp(0.0, 1.0);
        if stuck > 0.0 || cm < 0.1 {
            self.snow_age_h = 0.0;
        } else {
            self.snow_age_h += hours;
        }

        // Slush: where snow is melting (or wet snow is falling) the ground is a
        // grey mush. It builds fast and clears as the snow is gone and it dries.
        let thaw = tc > 0.3 && (self.snow_cover > 0.02 || wet_snow);
        if thaw {
            let k = (tc / 2.0).clamp(0.2, 1.0);
            let target = if wet_snow { 0.9 } else { (self.snow_cover * 3.0).clamp(0.0, 1.0) * k };
            self.slush += (target - self.slush) * (dt / 300.0).min(1.0);
        } else {
            // frozen or no snow left: it freezes hard / dries out
            self.slush = (self.slush - dt / 1800.0).max(0.0);
        }

        // ---- glaze: freezing rain builds on every surface ---------------------
        if f.freezing && tc < 1.5 {
            let heavy = wx.code == 57 || wx.code == 67;
            let per_sec = if heavy { 1.0 / 1800.0 } else { 1.0 / 5400.0 };
            self.glaze = (self.glaze + dt * per_sec).min(1.0);
        } else if tc > 0.0 {
            // a thaw: the ice goes in an hour or two
            self.glaze = (self.glaze - dt * (tc + 0.5) / 5400.0).max(0.0);
        } else if raining || self.wet > 0.4 {
            // wet roads that freeze make black ice, thin but there
            // (B153a round 2: 0.45 read as nothing; 0.62 carries the sheen).
            self.glaze = (self.glaze + dt * self.wet / 7200.0).min(0.62);
        } else {
            // dry cold: ice lies for days
            self.glaze = (self.glaze - dt / 172_800.0).max(0.0);
        }

        // ---- hail: stones lie where they fall, then melt ---------------------
        if f.hail {
            let per_sec = if wx.code == 99 { 1.0 / 420.0 } else { 1.0 / 900.0 };
            self.hail_cover = (self.hail_cover + dt * per_sec).min(1.0);
            self.wet = (self.wet + dt * SOAK_PER_SEC * 4.0).min(1.0);
        } else {
            let per_sec = if tc > 10.0 { 1.0 / 1500.0 } else if tc > 0.0 { 1.0 / 4500.0 } else { 1.0 / 43_200.0 };
            self.hail_cover = (self.hail_cover - dt * per_sec).max(0.0);
        }

        // ---- rime: forms in rime fog, goes in the sun or a thaw ---------------
        if f.rime || (f.fog && tc < -1.0) {
            self.rime = (self.rime + dt / 1800.0).min(1.0);
        } else {
            let per_sec = if tc > 1.0 { 1.0 / 1800.0 } else { 1.0 / 28_800.0 };
            self.rime = (self.rime - dt * per_sec).max(0.0);
        }

        // B153a: a heat wave bleaches the lawns well before a dry spell would.
        let scorch = ((tc - 30.0) / 10.0).clamp(0.0, 1.0) * 0.6;
        let drought = (((self.dry_secs - DRY_START_SEC as f64) / DRY_FULL_SEC as f64) as f32).clamp(0.0, 1.0).max(scorch);

        // B153a: ground that stays below freezing is white with frost whatever
        // the hour: a little at -2 °C, nearly rimed at -15 °C.
        let cold_frost = if tc < 0.0 && !f.rain && !f.drizzle { (-tc / 14.0).clamp(0.0, 1.0) * 0.85 } else { 0.0 };
        let i = crate::Intensity::from_weather(wx);
        let raw = WeatherLook {
            cloud: (wx.cloud / 100.0).clamp(0.0, 1.0),
            temp_c: tc,
            rain: i.rain,
            snow: i.snow,
            fog: i.fog,
            storm: if i.thunder { 1.0 } else { 0.0 },
            wind_kmh: wx.wind,
            wind_dir: wx.wind_dir.unwrap_or(270.0),
            wet: self.wet,
            snow_cover: self.snow_cover,
            depth_cm: self.depth_cm,
            dust: i.dust,
            drought,
            frost: self.frost.max(cold_frost),
            glaze: self.glaze,
            slush: self.slush,
            hail_cover: self.hail_cover,
            rime: self.rime,
            dew: self.dew,
            gust_kmh: wx.gust,
            // B170: 14 C and under is coat weather, 24 C and over is open-window weather.
            warm: ((wx.temp - 14.0) / 10.0).clamp(0.0, 1.0),
        };
        raw
    }

    /// Jump straight to the next snapshot instead of easing to it (a preset the
    /// user just chose, tests).
    pub fn snap(&mut self) {
        self.ease.snap();
    }
}

/// B153a: the morning's own marks: `(frost, dew)` for a local `hour` and a
/// snapshot. Frost on a cold clear dawn (4-9 h, near freezing, nothing falling),
/// dew on a calm, clear, mild one (3.5-9.5 h, 3-20 °C, under 12 km/h, clear).
pub fn dawn_marks(hour: f32, wx: &Weather) -> (f32, f32) {
    let f = wx.flags();
    let wet = f.rain || f.drizzle || f.snow || f.thunder;
    let tc = wx.temp_c();
    let frost = if (4.0..9.0).contains(&hour) && wx.temp <= 34.0 && !wet {
        (1.0 - (hour - 4.0) / 6.0).clamp(0.3, 1.0)
    } else {
        0.0
    };
    let dew = if (3.5..9.5).contains(&hour) && (3.0..20.0).contains(&tc) && wx.wind < 12.0 && wx.cloud < 55.0 && !wet {
        (1.0 - (hour - 3.5) / 6.0).clamp(0.25, 1.0)
    } else {
        0.0
    };
    (frost, dew)
}

/// A fixed weather for `--weather clear|rain|snow|fog|storm` (and for tests):
/// a plausible snapshot with the right WMO code, temperature and visibility.
pub fn preset(name: &str) -> Option<Weather> {
    // Temperatures are °F, as the request to Open-Meteo asks for (B153a: they
    // used to read as °C, so "clear" was a 12 °F day).
    let mut w = Weather {
        temp: 54.0,
        feels: 54.0,
        precip: 0.0,
        cloud: 20.0,
        wind: 8.0,
        gust: 14.0,
        wind_dir: Some(250.0),
        visibility: Some(20_000.0),
        snow: None,
        snow_depth: None,
        code: 0,
        proj: Default::default(),
    };
    // B260: `wmo:code=45,cloud=20,vis=8000,temp=30,precip=0,wind=5` is any
    // snapshot by hand (the fields not named keep the clear preset's), so a
    // live morning the wallpaper was given can be replayed offline.
    if let Some(spec) = name.strip_prefix("wmo:") {
        for kv in spec.split(',').filter(|p| !p.is_empty()) {
            let (k, v) = kv.split_once('=')?;
            let v: f32 = v.trim().parse().ok()?;
            match k.trim() {
                "code" => w.code = v as u16,
                "cloud" => w.cloud = v,
                "vis" => w.visibility = if v < 0.0 { None } else { Some(v) },
                "temp" => {
                    w.temp = v;
                    w.feels = v;
                }
                "precip" => w.precip = v,
                "wind" => w.wind = v,
                "gust" => w.gust = v,
                _ => return None,
            }
        }
        return Some(w);
    }
    match name {
        "clear" => {}
        "rain" => {
            w.code = 63; // moderate rain
            w.precip = 0.8;
            w.cloud = 95.0;
            w.temp = 52.0;
            w.feels = 50.0;
            w.visibility = Some(8_000.0);
            w.wind = 18.0;
            w.gust = 30.0;
        }
        // B61b: the light end of the rain scale, the case the wallpaper must
        // afford all day (WMO 51 = light drizzle, 0.2 mm/h).
        "drizzle" => {
            w.code = 51;
            w.precip = 0.22;
            w.cloud = 80.0;
            w.temp = 55.0;
            w.feels = 54.0;
            w.visibility = Some(12_000.0);
            w.wind = 10.0;
            w.gust = 16.0;
        }
        "snow" => {
            w.code = 73; // moderate snow
            w.precip = 0.7;
            w.cloud = 98.0;
            w.temp = 28.0;
            w.feels = 21.0;
            w.visibility = Some(4_000.0);
            w.wind = 12.0;
            w.gust = 20.0;
            w.snow = Some(1.0); // cm/h
        }
        "fog" => {
            w.code = 45; // fog
            w.cloud = 90.0;
            w.temp = 43.0;
            w.feels = 41.0;
            w.visibility = Some(400.0);
            w.wind = 4.0;
        }
        "storm" => {
            w.code = 95; // thunderstorm
            w.precip = 2.5;
            w.cloud = 100.0;
            w.temp = 64.0;
            w.feels = 68.0;
            w.visibility = Some(5_000.0);
            w.wind = 38.0;
            w.gust = 65.0;
        }
        // D66/D68: a sandstorm in its own right (a desert world's answer to a
        // snowstorm). WMO 33 is a severe sandstorm.
        "sandstorm" => {
            w.code = 33;
            w.precip = 2.0;
            w.cloud = 85.0;
            w.temp = 96.0;
            w.feels = 99.0;
            w.visibility = Some(2_500.0);
            w.wind = 46.0;
            w.gust = 74.0;
            w.wind_dir = Some(200.0);
        }
        "partly" => {
            w.code = 2; // partly cloudy
            w.cloud = 55.0;
            w.temp = 57.0;
            w.feels = 57.0;
            w.visibility = Some(22_000.0);
        }
        "overcast" => {
            w.code = 3; // overcast
            w.cloud = 100.0;
            w.temp = 48.0;
            w.feels = 46.0;
            w.visibility = Some(14_000.0);
        }
        // B153a: the rarer ones, as a wallpaper `--weather` preset.
        "hail" => {
            w.code = 96;
            w.precip = 3.0;
            w.cloud = 100.0;
            w.temp = 59.0;
            w.visibility = Some(3_500.0);
            w.wind = 34.0;
            w.gust = 62.0;
        }
        "freezing" => {
            w.code = 67; // heavy freezing rain
            w.precip = 1.2;
            w.cloud = 100.0;
            w.temp = 28.0;
            w.feels = 20.0;
            w.visibility = Some(5_000.0);
            w.wind = 14.0;
            w.gust = 24.0;
        }
        "gale" => {
            w.code = 3;
            w.cloud = 90.0;
            w.temp = 50.0;
            w.wind = 58.0;
            w.gust = 96.0;
            w.visibility = Some(14_000.0);
        }
        "blizzard" => {
            w.code = 75;
            w.precip = 1.6;
            w.cloud = 100.0;
            w.temp = 14.0;
            w.feels = -8.0;
            w.visibility = Some(300.0);
            w.wind = 52.0;
            w.gust = 88.0;
            w.snow = Some(3.0);
        }
        "heat" => {
            w.code = 0;
            w.cloud = 5.0;
            w.temp = 99.0;
            w.feels = 106.0;
            w.visibility = Some(24_000.0);
            w.wind = 6.0;
        }
        "cold" => {
            w.code = 0;
            w.cloud = 5.0;
            w.temp = -2.0;
            w.feels = -16.0;
            w.visibility = Some(24_000.0);
            w.wind = 8.0;
        }
        "showers" => {
            w.code = 81;
            w.precip = 1.4;
            w.cloud = 70.0;
            w.temp = 55.0;
            w.visibility = Some(16_000.0);
            w.wind = 16.0;
            w.gust = 36.0;
        }
        _ => return None,
    }
    Some(w)
}

/// Build the overlay for a framebuffer size.
pub fn overlay(seed: u64, w: usize, h: usize) -> Fx {
    Fx::new(seed, w, h)
}

/// D68: real weather, in the land's own idiom.
///
/// the owner's rule is that the biome wins: a snowstorm is a sandstorm on a
/// desert world, heavy rain in the jungle and a blizzard on the tundra. The real
/// time of day, cloud and wind still drive everything — only *what falls* is
/// translated, plus how hard.
pub fn for_biome(biome: map::Biome, wx: &Weather) -> Weather {
    let f = wx.flags();
    let mut w = *wx;
    let raining = f.rain || f.drizzle || f.thunder || f.snow;
    match biome {
        // A desert has no rain: what falls is dust. Snow is a cold, clear day
        // with dust blowing off the dunes.
        map::Biome::Desert => {
            if f.snow || f.rain || f.thunder || f.drizzle {
                w.code = if f.thunder || wx.precip > 1.2 { 33 } else { 31 };
                w.precip = (wx.precip.max(0.6) * 1.2).min(3.0);
                w.cloud = wx.cloud.max(70.0);
                w.wind = wx.wind.max(28.0);
                w.gust = wx.gust.max(48.0);
                w.visibility = Some(wx.visibility.unwrap_or(9_000.0).min(2_500.0));
                w.snow = None;
                // The land is hot regardless of what the forecast says.
                w.temp = w.temp.max(72.0);
            } else if f.fog {
                // Morning mist over the dunes: a dust haze, not a wet fog.
                // B260: as thick as the reported sight says (a fixed 900 m turned
                // every misty dawn into a brown-out over the whole map), and a
                // haze, not a blow: no extra sand in the air.
                w.code = 30;
                w.precip = 0.0;
                w.visibility = Some(wx.visibility.unwrap_or(2_500.0).clamp(400.0, 5_000.0));
            } else {
                w.snow = None;
            }
        }
        // A tundra keeps its snow, harder: rain becomes snow below freezing, and a
        // blizzard is just what a windy snowfall is here.
        map::Biome::Tundra => {
            if (f.rain || f.drizzle || f.thunder) && !f.freezing {
                w.code = if f.thunder { 75 } else { 73 };
                w.precip = wx.precip.max(0.5);
                w.snow = Some(0.5 + wx.precip * 0.5);
                w.temp = w.temp.min(26.0);
            }
            if f.snow || raining {
                w.wind = wx.wind.max(16.0);
                w.visibility = Some(wx.visibility.unwrap_or(8_000.0).min(2_500.0));
            }
            w.cloud = wx.cloud.max(45.0);
        }
        // Jungle rain is a downpour; snow never falls, it is just a cold rain.
        map::Biome::Tropical => {
            if f.snow {
                w.code = 80; // rain showers
                w.snow = None;
                w.precip = wx.precip.max(0.8);
            }
            if f.freezing {
                // nothing freezes in the jungle: it is the same rain
                w.code = if wx.code == 56 || wx.code == 57 { 53 } else { 63 };
                w.precip = wx.precip.max(0.6);
            }
            if f.rain || f.drizzle || f.thunder || wx.code >= 80 {
                w.precip = (wx.precip * 1.8).max(0.6).min(4.0);
                w.cloud = wx.cloud.max(85.0);
                w.temp = w.temp.max(74.0);
                // A wet-season sky drops the light a stop.
                w.visibility = Some(wx.visibility.unwrap_or(12_000.0).min(6_000.0));
            } else if f.fog {
                // Jungle mist rather than a sea fog: warm and close.
                w.code = 45;
                w.visibility = Some(1_200.0);
            }
            w.snow = None;
        }
        // B46e: a valley holds its weather. Snow falls harder and lies, a cold
        // rain is a flurry, and a fog is the valley mist that sits till noon.
        map::Biome::Alpine => {
            if (f.rain || f.drizzle) && !f.freezing {
                if wx.temp < 46.0 {
                    w.code = 71;
                    w.snow = Some(0.4 + wx.precip * 0.4);
                }
            }
            if f.snow {
                w.precip = (wx.precip * 1.25).min(3.0);
                w.wind = wx.wind.max(10.0);
            }
            if f.fog {
                w.visibility = Some(wx.visibility.unwrap_or(1_500.0).min(1_400.0));
            }
        }
        // B46e: a wet season and a dry one. Rain is a downpour, snow never
        // falls, a fog is the dust of the dry season rather than a wet mist.
        map::Biome::Savanna | map::Biome::Steppe => {
            if f.snow {
                w.code = 61;
                w.snow = None;
                w.precip = wx.precip.max(0.5);
            }
            if f.rain || f.drizzle || f.thunder {
                w.precip = (wx.precip * 1.5).clamp(0.6, 3.5);
                w.cloud = wx.cloud.max(80.0);
                w.temp = w.temp.max(66.0);
            } else if f.fog {
                w.code = 30;
                w.precip = 0.25;
                w.visibility = Some(2_200.0);
            } else {
                w.snow = None;
            }
        }
        // B46e: the wet land: mist at every dawn and dusk, drizzle rather than
        // a clean rain, snow a stranger.
        map::Biome::Swamp => {
            if f.snow {
                w.code = 51;
                w.snow = None;
                w.precip = wx.precip.max(0.4);
            }
            if f.fog {
                w.visibility = Some(wx.visibility.unwrap_or(900.0).min(700.0));
            } else if wx.cloud > 40.0 || f.drizzle {
                w.visibility = Some(wx.visibility.unwrap_or(9_000.0).min(3_500.0));
            }
            w.temp = w.temp.max(58.0);
        }
        // B46e: the open sea: always a breeze, short showers, no snow.
        map::Biome::Lagoon | map::Biome::Islands => {
            if f.snow {
                w.code = 80;
                w.snow = None;
                w.precip = wx.precip.max(0.5);
            }
            w.wind = wx.wind.max(7.0);
            if f.rain || f.drizzle {
                w.precip = (wx.precip * 0.8).max(0.3);
            }
            if f.fog {
                w.visibility = Some(wx.visibility.unwrap_or(1_500.0).min(1_200.0));
            }
        }
        // B46e: moor weather: drizzle and mist more than rain.
        map::Biome::Highlands => {
            if f.rain && !f.thunder && wx.precip < 2.0 {
                w.code = 53;
                w.precip = (wx.precip * 0.8).max(0.3);
            }
            if f.rain || f.drizzle {
                w.cloud = wx.cloud.max(75.0);
                w.visibility = Some(wx.visibility.unwrap_or(7_000.0).min(5_500.0));
            }
            if f.fog {
                w.visibility = Some(wx.visibility.unwrap_or(900.0).min(600.0));
            }
        }
        _ => {}
    }
    // B260: the land's sky (D68: a desert's is emptier, a jungle's fuller) is
    // the cover of the *whole* frame. The drawn clouds used to translate the
    // cover on their own while the light, the sky's colour and the overcast
    // dimming read the forecast's: a desert under a cloudy forecast drew a
    // fair sky with a few puffs over ground lit and veiled as a full overcast
    // (the owner, 2026-11-23: "why is the wallpaper so dark and muted"). Now the
    // translation happens once, here, and everything downstream reads it.
    w.cloud = render::clouds::Clouds::translate_cover(biome, w.cloud / 100.0) * 100.0;
    w
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The dry-spell clock is long (a week) and ticks in frames: kept in f32 it
    /// stops resolving a 33 ms step past six days and runs twice too fast.
    #[test]
    fn the_dry_spell_clock_keeps_real_time_late_in_a_drought() {
        let mut b = WeatherBook::fresh();
        b.dry_secs = 540_000.0;
        let clear = preset("clear").unwrap();
        for _ in 0..3000 {
            b.update(0.033, &clear);
        }
        let ran = b.dry_secs - 540_000.0;
        assert!((ran - 99.0).abs() < 0.5, "99 s of dry weather counted as {ran} s");
    }

    #[test]
    fn rain_wets_the_roads_and_they_dry_again() {
        let mut b = WeatherBook::default();
        let rain = preset("rain").unwrap();
        let clear = preset("clear").unwrap();
        for _ in 0..120 {
            b.update(1.0, &rain);
        }
        assert!(b.wet > 0.9, "roads did not soak: {}", b.wet);
        assert!(b.look.rain > 0.3);
        for _ in 0..200 {
            b.update(1.0, &clear);
        }
        assert!(b.wet < 0.5, "roads did not dry: {}", b.wet);
        // B67: the rain itself dies away over minutes, it does not stop.
        assert!(b.look.rain > 0.0 && b.look.rain < 0.3, "rain {}", b.look.rain);
        for _ in 0..600 {
            b.update(1.0, &clear);
        }
        assert!(b.look.rain < 0.01);
    }

    /// B67: no weather change moves the look by more than a sliver in one tick,
    /// whatever the forecast does between two ticks.
    #[test]
    fn a_front_is_a_transition_not_a_step() {
        let clear = preset("clear").unwrap();
        let mut over = preset("rain").unwrap();
        over.cloud = 100.0;
        let mut b = WeatherBook::default();
        for _ in 0..30 {
            b.update(1.0, &clear);
        }
        let mut prev = b.look;
        let mut worst = (0.0f32, 0.0f32, 0.0f32);
        for _ in 0..1500 {
            let l = b.update(1.0, &over);
            worst.0 = worst.0.max((l.cloud - prev.cloud).abs());
            worst.1 = worst.1.max((l.rain - prev.rain).abs());
            worst.2 = worst.2.max((l.fog - prev.fog).abs());
            prev = l;
        }
        assert!(worst.0 < 0.006, "cover moved {} in one second", worst.0);
        assert!(worst.1 < 0.03, "rain moved {} in one second", worst.1);
        assert!(worst.2 < 0.03, "fog moved {} in one second", worst.2);
        assert!(prev.cloud > 0.95, "cover never arrived: {}", prev.cloud);
        // And back to sunny: also over minutes.
        let mut steps = 0;
        let mut last = prev.cloud;
        while b.look.cloud > clear.cloud / 100.0 + 0.05 && steps < 4000 {
            let l = b.update(1.0, &clear);
            assert!((l.cloud - last).abs() < 0.006);
            last = l.cloud;
            steps += 1;
        }
        assert!((400..1400).contains(&steps), "clearing took {steps} s");
    }

    #[test]
    fn snow_lies_and_melts() {
        let mut b = WeatherBook::fresh();
        let snow = preset("snow").unwrap();
        let mut clear = preset("clear").unwrap();
        clear.temp = 41.0; // a 5 °C thaw
        // B76: hours to settle, not minutes.
        for _ in 0..5_040 {
            b.update(5.0, &snow); // 7 h
        }
        assert!(b.snow_cover > 0.5, "no snow on the ground: {}", b.snow_cover);
        // A day of thaw leaves most of it: it melts over days.
        for _ in 0..17_280 {
            b.update(5.0, &clear); // 24 h
        }
        assert!(
            (0.15..0.95).contains(&b.snow_cover),
            "a day of thaw should leave snow: {}",
            b.snow_cover
        );
        for _ in 0..50_000 {
            b.update(5.0, &clear);
        }
        assert!(b.snow_cover < 0.2, "snow never melted: {}", b.snow_cover);
    }

    /// B76: a long dry spell is remembered, real rain wipes it.
    #[test]
    fn a_dry_spell_is_remembered() {
        let clear = preset("clear").unwrap();
        let rain = preset("rain").unwrap();
        let mut b = WeatherBook::default();
        for _ in 0..7 * 86_400 / 5 {
            b.update(5.0, &clear);
        }
        assert!(b.look.drought > 0.95, "a week of sun is a drought: {}", b.look.drought);
        for _ in 0..120 {
            b.update(5.0, &rain); // 10 minutes of rain
        }
        assert!(b.look.drought < 0.05, "rain should end the dry spell: {}", b.look.drought);
    }

    /// The marginal cost of the overlay at 3520x720 (B27: "CPU with rain at
    /// 3520x720"). The scene, the sim and the present are measured elsewhere;
    /// this is what rain adds on top.
    ///
    /// `cargo test --release -p weather_fx -- --ignored --nocapture rain_cost`
    #[test]
    #[ignore = "timing"]
    fn rain_overlay_cost() {
        use std::time::Instant;
        let (w, h) = (3520usize, 720usize);
        let mut fb = render::Framebuffer::new(w, h);
        for name in ["clear", "rain", "snow", "storm"] {
            let wx = preset(name).unwrap();
            let mut fx = overlay(7, w, h);
            fx.update(0.016, &wx);
            let n = 120;
            let t0 = Instant::now();
            for _ in 0..n {
                fx.update(0.016, &wx);
                if fx.is_active() {
                    fx.draw(&mut fb);
                }
            }
            let ms = t0.elapsed().as_secs_f64() * 1000.0 / n as f64;
            println!(
                "{name}: active {} -> {ms:.3} ms per frame at {w}x{h} ({:.1} % of a core at 6 fps)",
                fx.is_active(),
                ms * 6.0 / 10.0
            );
        }
    }

    #[test]
    fn clear_weather_is_free() {
        let mut b = WeatherBook::default();
        let clear = preset("clear").unwrap();
        b.update(1.0, &clear);
        assert!(b.look.is_clear(), "{:?}", b.look);
    }
}

/// B243 round 2 (D212): a themed world's weather lean, after the land's own
/// idiom (`for_biome`). The megacity is rainy and misty: a share of its dry
/// three-hour spells (`ThemeKit::wet`) come as drizzle or light rain, and on
/// dry nights and mornings a share (`ThemeKit::mist`) come as mist. Snow,
/// storms and real rain pass through. Deterministic in `(seed, hour)`, so a
/// still and the wallpaper agree. Other themes pass the weather through.
pub fn for_theme(theme: map::Theme, wx: &Weather, seed: u64, hour: i64) -> Weather {
    let kit = theme.kit();
    if kit.wet <= 0.0 && kit.mist <= 0.0 {
        return *wx;
    }
    let f = wx.flags();
    if f.rain || f.drizzle || f.thunder || f.snow || f.dust || f.freezing {
        return *wx;
    }
    let block = hour.div_euclid(3) as u64;
    let mut h = (seed ^ 0x5745_5400_0243).wrapping_add(block.wrapping_mul(0x9E37_79B9_7F4A_7C15));
    h ^= h >> 31;
    h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    h ^= h >> 29;
    let r = (h % 10_000) as f32 / 10_000.0;
    let mut w = *wx;
    if r < kit.wet {
        // Drizzle mostly, light rain sometimes.
        let rain = r < kit.wet * 0.35;
        w.code = if rain { 61 } else { 51 };
        w.precip = if rain { 0.9 } else { 0.3 };
        w.cloud = w.cloud.max(88.0);
        w.visibility = Some(w.visibility.unwrap_or(20_000.0).min(if rain { 5_000.0 } else { 8_000.0 }));
        return w;
    }
    let hod = hour.rem_euclid(24);
    let dim = !(9..19).contains(&hod);
    if !f.fog && dim && r < kit.wet + kit.mist {
        w.code = 45;
        w.visibility = Some(w.visibility.unwrap_or(20_000.0).min(1_400.0));
        w.cloud = w.cloud.max(60.0);
    }
    w
}

#[cfg(test)]
mod theme_tests {
    use super::*;

    #[test]
    fn the_megacity_is_rainy_and_misty_and_the_rest_is_untouched() {
        let dry = Weather { code: 1, cloud: 20.0, precip: 0.0, ..Weather::default() };
        let (mut wet, mut mist) = (0, 0);
        for hour in 0..24 * 60 {
            let w = for_theme(map::Theme::NeonMegacity, &dry, 7, hour);
            let f = w.flags();
            if f.rain || f.drizzle {
                wet += 1;
            }
            if f.fog {
                mist += 1;
            }
            assert_eq!(for_theme(map::Theme::NeonMegacity, &dry, 7, hour).code, w.code, "deterministic");
            assert_eq!(for_theme(map::Theme::FantasyKingdom, &dry, 7, hour).code, 1);
            assert_eq!(for_theme(map::Theme::None, &dry, 7, hour).code, 1);
        }
        let n = 24 * 60;
        assert!(wet * 100 / n > 30 && wet * 100 / n < 60, "wet {wet}/{n}");
        assert!(mist > n / 20, "mist {mist}/{n}");
        // Snow stays snow.
        let snow = Weather { code: 73, ..dry };
        assert_eq!(for_theme(map::Theme::NeonMegacity, &snow, 7, 5).code, 73);
    }
}
