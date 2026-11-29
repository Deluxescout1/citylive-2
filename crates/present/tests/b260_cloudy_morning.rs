//! B260 (the owner, 2026-11-23 08:31: "why is the wallpaper so dark and muted"):
//! a cloudy morning over a desert world drew a fair sky with a few puffs over
//! ground lit at half the light under an even grey veil, the street at the
//! viewer's feet included.
//!
//! The cause was the cover counted three times and in two idioms: the drawn
//! clouds translated the forecast's cover into the land's (a desert's sky is
//! emptier) while the light read the forecast's; the sky palette dimmed the
//! ambient for it, `WeatherLook::tint` dimmed it again by a third, and the
//! overcast wash mixed a blue-grey over every finished row on top.
//!
//! These tests run the wallpaper's own chain (snapshot -> the land's idiom ->
//! the look -> the sky palette -> the light -> the weather's ambient -> the
//! scene) at 08:30 on 2026-11-23 in a New England town, and pin: one cover for the sky
//! and the light, no veil (a grey day lowers the light, it does not lift the
//! darks towards grey), clear daylight as bright as a frame with no weather,
//! and a grey day still darker than a sunny one.

use map::{Biome, Kind, Tile, TileMap, world_for_viewport};
use render::framebuffer::{Framebuffer, Rect};
use render::light::LightState;
use render::{Scene, SceneConfig, SceneMode};

const W: usize = 520;
const H: usize = 320;
const LAT: f64 = 42.36;
const LON: f64 = -71.06;

fn land(kind: Kind) -> Scene {
    let vp = world_for_viewport(W as i32, H as i32);
    let mut map = TileMap::fill(vp.w, vp.h, Tile::flat(2), 5);
    for y in 0..map.h {
        for x in 0..map.w {
            let t = map.at(x, y);
            map.set(x, y, Tile { kind, ..t });
        }
    }
    Scene::from_map_with_sky(
        map,
        SceneConfig { width: W, height: H, seed: 5, mode: SceneMode::Sim, cars: 0, peds: 0, buildings: 0, rain: false },
        0.28,
    )
}

struct Shot {
    fb: Framebuffer,
    look: render::terrain::WeatherLook,
    wash_dim: f32,
}

/// One frame the way `present` lights it. `None` = no weather at all (the
/// palette's own light, no look, no washes): the reference for "bright".
fn shot(kind: Kind, biome: Biome, wx: Option<world::Weather>) -> Shot {
    let mut scene = land(kind);
    let ms = sky::clock_ms(Some("08:30"), Some("2026-11-23"), LON);
    let mut st = sky::state(ms, LAT, LON);
    let (look, ambient) = match &wx {
        Some(wx) => {
            let w = weather_fx::look::for_biome(biome, wx);
            let look = weather_fx::look::WeatherBook::fresh().raw_look(&w);
            let mut fx = weather_fx::look::overlay(5, W, H);
            fx.update(1.0, &w);
            (look, Some(fx.ambient().clone()))
        }
        None => (render::terrain::WeatherLook { cloud: 0.0, ..Default::default() }, None),
    };
    st.cloud = look.cloud.clamp(0.0, 1.0);
    let pal = sky::palette::palette(&st);
    let mut ls = LightState::from_sky(st.sun_alt, st.sun_az, st.moon_alt, st.moon_az, st.moon_illum);
    ls.ambient = if wx.is_some() { look.tint(pal.ambient_tint) } else { pal.ambient_tint };
    ls.glow = pal.window_glow;
    ls.cloud = look.cloud;
    ls.dir_strength = pal.light_dir_strength;
    ls.hour = sky::local_hour(ms, LON);
    scene.set_weather(look);
    scene.set_clouds(look.cloud, look.storm);
    scene.set_light_state(ls);
    while scene.shadow_tick(1.0) {}
    let wash_dim = ambient.as_ref().map_or(0.0, |a| a.dim);
    if let Some(a) = &ambient {
        scene.set_ambient(a, Rect::from_size(W, H));
    }
    let mut fb = Framebuffer::new(W, H);
    scene.composite(&mut fb);
    Shot { fb, look, wash_dim }
}

/// The near ground: the bottom quarter of the frame (no distance haze there).
fn near_lums(fb: &Framebuffer) -> Vec<f32> {
    let mut v = Vec::new();
    for y in (H * 3 / 4)..H {
        for x in 0..W {
            let c = fb.px()[y * W + x];
            let (r, g, b) = (render::palette::r(c) as f32, render::palette::g(c) as f32, render::palette::b(c) as f32);
            v.push(0.30 * r + 0.59 * g + 0.11 * b);
        }
    }
    v
}

fn mean(v: &[f32]) -> f32 {
    v.iter().sum::<f32>() / v.len().max(1) as f32
}

fn pct(v: &[f32], p: f32) -> f32 {
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap());
    s[((s.len() - 1) as f32 * p) as usize]
}

fn preset(name: &str) -> world::Weather {
    weather_fx::look::preset(name).expect("preset")
}

#[test]
fn a_desert_sky_and_its_light_read_one_cover() {
    for cover in [0.0f32, 20.0, 55.0, 85.0, 100.0] {
        let wx = weather_fx::look::preset(&format!("wmo:code=3,cloud={cover}")).unwrap();
        let w = weather_fx::look::for_biome(Biome::Desert, &wx);
        let look = weather_fx::look::WeatherBook::fresh().raw_look(&w);
        let drawn = render::clouds::Clouds::translate_cover(Biome::Desert, cover / 100.0);
        assert!(
            (look.cloud - drawn).abs() < 0.01,
            "forecast {cover} %: the light reads {:.2}, the sky draws {drawn:.2}",
            look.cloud
        );
    }
}

#[test]
fn an_overcast_lays_no_grey_wash_over_the_frame() {
    for name in ["partly", "overcast", "gale"] {
        let s = shot(Kind::Sand, Biome::Desert, Some(preset(name)));
        assert_eq!(s.wash_dim, 0.0, "{name}: the overcast wash is back");
    }
}

#[test]
fn a_clear_morning_is_as_bright_as_no_weather_and_a_grey_one_is_darker_but_not_veiled() {
    for (kind, biome) in [(Kind::Sand, Biome::Desert), (Kind::Grass, Biome::Temperate)] {
        let none = near_lums(&shot(kind, biome, None).fb);
        let clear = near_lums(&shot(kind, biome, Some(preset("clear"))).fb);
        let grey = shot(kind, biome, Some(preset("overcast")));
        let ovc = near_lums(&grey.fb);
        let (m0, mc, mo) = (mean(&none), mean(&clear), mean(&ovc));
        eprintln!(
            "{biome:?}: near ground none {m0:.1} clear {mc:.1} overcast {mo:.1} (cover {:.2}); p5 clear {:.1} overcast {:.1}",
            grey.look.cloud,
            pct(&clear, 0.05),
            pct(&ovc, 0.05)
        );
        // Clear daylight reads bright: within 10 % of the frame with no weather.
        assert!(mc >= 0.90 * m0, "{biome:?}: clear near ground {mc:.1} vs no weather {m0:.1}");
        // A grey day is darker than a sunny one...
        assert!(mo < 0.97 * mc, "{biome:?}: overcast {mo:.1} is not darker than clear {mc:.1}");
        // ...but not at half the light (about 0.5x under a veil before B260)...
        assert!(mo >= 0.58 * mc, "{biome:?}: overcast near ground {mo:.1} vs clear {mc:.1}");
        // ...and it does not lift the darks towards a grey: no veil.
        assert!(
            pct(&ovc, 0.05) <= pct(&clear, 0.05) + 3.0,
            "{biome:?}: the overcast's darkest ground {:.1} is lifted above clear's {:.1} (a veil)",
            pct(&ovc, 0.05),
            pct(&clear, 0.05)
        );
    }
}
