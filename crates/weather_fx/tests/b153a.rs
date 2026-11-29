//! B153a: every real weather has its own look, and the ground remembers it.

use render::Framebuffer;
use weather_fx::look::{preset, snow_rate_cm_h, stick, WeatherBook};
use weather_fx::{Fx, Intensity};
use world::weather::c_to_f;
use world::Weather;

fn at(code: u16) -> Weather {
    // A plausible snapshot for the code (°F, km/h, mm, m).
    let mut w = Weather { code, cloud: 90.0, temp: 50.0, wind: 10.0, gust: 18.0, visibility: Some(9_000.0), ..Weather::default() };
    match code {
        56 | 57 | 66 | 67 => w.temp = 28.0,
        71..=77 | 85 | 86 => w.temp = 26.0,
        _ => {}
    }
    w.precip = match code {
        51 | 56 | 61 | 66 | 71 | 77 | 80 | 85 => 0.3,
        73 => 0.5,
        53 | 63 | 81 => 1.0,
        55 | 57 | 65 | 67 | 75 | 82 | 86 | 95 | 96 => 2.5,
        99 => 6.0,
        _ => 0.0,
    };
    w
}

const CODES: [u16; 28] = [
    0, 1, 2, 3, 45, 48, 51, 53, 55, 56, 57, 61, 63, 65, 66, 67, 71, 73, 75, 77, 80, 81, 82, 85, 86, 95, 96, 99,
];

#[test]
fn each_code_maps_to_its_own_condition_and_look_signature() {
    // The weather-driven part of the look (what falls, how it is lying):
    // codes that differ in kind or degree must differ in this tuple.
    let sig = |c: u16| {
        let i = Intensity::from_weather(&at(c));
        let q = |v: f32| (v * 20.0).round() as i32;
        (q(i.rain), q(i.snow), q(i.fog), q(i.hail), q(i.glaze), q(i.grains), i.showers, i.thunder)
    };
    // Precipitation families: light < moderate < heavy, and the siblings differ.
    for fam in [[51u16, 53, 55], [61, 63, 65], [71, 73, 75], [80, 81, 82]] {
        let r = |c: u16| {
            let i = Intensity::from_weather(&at(c));
            i.rain.max(i.snow)
        };
        assert!(r(fam[0]) < r(fam[1]) && r(fam[1]) <= r(fam[2]), "{fam:?}: {} {} {}", r(fam[0]), r(fam[1]), r(fam[2]));
        assert_ne!(sig(fam[0]), sig(fam[1]));
        assert_ne!(sig(fam[1]), sig(fam[2]));
    }
    // Freezing differs from its plain sibling; hail differs from the plain storm; grains from snow.
    assert_ne!(sig(56), sig(51));
    assert_ne!(sig(66), sig(61));
    assert_ne!(sig(57), sig(55));
    assert_ne!(sig(96), sig(95));
    assert_ne!(sig(99), sig(96));
    assert_ne!(sig(77), sig(71));
    // rime fog looks like fog in the air; its difference is on the trees (the book's rime)
    assert!(at(48).flags().rime && !at(45).flags().rime);
    // Light vs heavy freezing, light vs heavy snow showers.
    assert!(Intensity::from_weather(&at(67)).glaze > Intensity::from_weather(&at(66)).glaze);
    assert!(Intensity::from_weather(&at(86)).snow > Intensity::from_weather(&at(85)).snow);
    // Every code has a condition of its own.
    let mut seen = std::collections::HashSet::new();
    for c in CODES {
        assert!(seen.insert(format!("{:?}", at(c).condition())), "{c}");
    }
}

#[test]
fn freezing_types_glaze_and_nothing_else_does() {
    for c in CODES {
        let g = Intensity::from_weather(&at(c)).glaze;
        if matches!(c, 56 | 57 | 66 | 67) {
            assert!(g > 0.4, "{c} must glaze: {g}");
        } else {
            assert_eq!(g, 0.0, "{c} must not glaze");
        }
    }
}

#[test]
fn hail_is_not_rain() {
    for c in [96u16, 99] {
        let i = Intensity::from_weather(&at(c));
        assert!(i.hail > 0.4 && i.thunder, "{c}: {i:?}");
    }
    assert!(Intensity::from_weather(&at(99)).hail > Intensity::from_weather(&at(96)).hail);
    for c in [61u16, 63, 65, 82, 95] {
        assert_eq!(Intensity::from_weather(&at(c)).hail, 0.0, "{c} has no hail");
    }
    // And the picture differs: a hail frame paints bright stones a rain frame does not.
    let paint = |c: u16| {
        let w = at(c);
        let mut fx = Fx::new(5, 640, 360);
        for _ in 0..90 {
            fx.update(1.0 / 30.0, &w);
        }
        let mut fb = Framebuffer::new(640, 360);
        fx.draw_overlay(&mut fb, 0, 0);
        fb.px().iter().filter(|&&p| render::palette::r(p) > 235 && render::palette::g(p) > 240 && render::palette::b(p) > 245).count()
    };
    assert!(paint(99) > 3 * paint(65).max(1), "hail {} vs rain {}", paint(99), paint(65));
}

#[test]
fn showers_come_in_cells_and_steady_rain_does_not() {
    let sh = at(81);
    let st = at(63);
    let mut fx = Fx::new(3, 320, 200);
    let mut fy = Fx::new(3, 320, 200);
    let (mut lo, mut hi) = (1.0f32, 0.0f32);
    for _ in 0..6000 {
        fx.update(1.0 / 30.0, &sh);
        fy.update(1.0 / 30.0, &st);
        lo = lo.min(fx.burst());
        hi = hi.max(fx.burst());
        assert_eq!(fy.burst(), 1.0, "steady rain has no cells");
    }
    assert!(lo < 0.3 && hi > 0.95, "shower cell range {lo}..{hi}");
}

#[test]
fn gust_thresholds_set_the_gale() {
    let mut w = at(3);
    w.gust = 40.0;
    w.wind = 20.0;
    assert_eq!(Intensity::from_weather(&w).gale, 0.0);
    w.gust = 70.0;
    let g1 = Intensity::from_weather(&w).gale;
    w.gust = 100.0;
    let g2 = Intensity::from_weather(&w).gale;
    assert!(g1 > 0.3 && g2 >= 0.99 && g2 > g1);
    // In a gale the gusts, not the mean wind, slant the fall.
    let mut calm = at(65);
    calm.wind = 20.0;
    calm.gust = 25.0;
    let mut blow = calm;
    blow.gust = 100.0;
    assert!(Intensity::from_weather(&blow).wind_x.abs() > 2.0 * Intensity::from_weather(&calm).wind_x.abs());
}

#[test]
fn blizzard_needs_snow_gusts_and_low_visibility() {
    let mut w = at(75);
    w.wind = 50.0;
    w.gust = 90.0;
    w.visibility = Some(300.0);
    let i = Intensity::from_weather(&w);
    assert!(i.blizzard >= 1.0 && i.fog > 0.8 && i.snow >= 0.8, "{i:?}");
    w.visibility = Some(15_000.0);
    assert_eq!(Intensity::from_weather(&w).blizzard, 0.0);
    w.visibility = Some(300.0);
    w.code = 63;
    assert_eq!(Intensity::from_weather(&w).blizzard, 0.0);
}

#[test]
fn heat_cold_and_visibility_come_from_their_fields() {
    let mut w = at(0);
    w.temp = c_to_f(31.0);
    assert!(Intensity::from_weather(&w).heat < 0.2);
    w.temp = c_to_f(38.0);
    assert!(Intensity::from_weather(&w).heat > 0.7);
    w.temp = c_to_f(-4.0);
    assert_eq!(Intensity::from_weather(&w).cold, 0.0);
    w.temp = c_to_f(-18.0);
    assert!(Intensity::from_weather(&w).cold > 0.8);
    // Mist: 3 km of sight is a thin veil, 800 m a thick one, 10 km none; fog code is a bank.
    let mut m = at(3);
    m.visibility = Some(10_000.0);
    assert_eq!(Intensity::from_weather(&m).fog, 0.0);
    m.visibility = Some(3_000.0);
    let a = Intensity::from_weather(&m).fog;
    m.visibility = Some(800.0);
    let b = Intensity::from_weather(&m).fog;
    assert!(a > 0.1 && a < 0.45 && b > 0.75, "{a} {b}");
    m.code = 45;
    m.visibility = Some(250.0);
    assert!(Intensity::from_weather(&m).fog > 0.95);
    // a fog code with no believable sight reading is still a full bank
    m.visibility = Some(15_000.0);
    assert_eq!(Intensity::from_weather(&m).fog, 1.0);
}

fn hours(book: &mut WeatherBook, w: &Weather, h: f32) {
    for _ in 0..(h * 720.0) as usize {
        book.update(5.0, w);
    }
}

#[test]
fn freezing_rain_builds_glaze_and_a_thaw_takes_it() {
    let mut b = WeatherBook::fresh();
    hours(&mut b, &at(67), 1.5);
    assert!(b.glaze > 0.6 && b.look.glaze > 0.6, "glaze {}", b.glaze);
    // plain cold rain does not glaze a bare book
    let mut c = WeatherBook::fresh();
    let mut cold_rain = at(63);
    cold_rain.temp = 36.0;
    hours(&mut c, &cold_rain, 3.0);
    assert!(c.glaze < 0.5);
    let mut warm = at(3);
    warm.temp = c_to_f(4.0);
    hours(&mut b, &warm, 3.0);
    assert!(b.glaze < 0.05, "a thaw clears glaze: {}", b.glaze);
}

#[test]
fn hail_lies_then_melts() {
    let mut b = WeatherBook::fresh();
    hours(&mut b, &at(99), 0.3);
    assert!(b.hail_cover > 0.5, "{}", b.hail_cover);
    let mut r = WeatherBook::fresh();
    hours(&mut r, &at(65), 1.0);
    assert_eq!(r.hail_cover, 0.0, "rain leaves no stones");
    let mut warm = at(1);
    warm.temp = 75.0;
    hours(&mut b, &warm, 2.0);
    assert!(b.hail_cover < 0.1, "{}", b.hail_cover);
}

#[test]
fn snow_accumulates_with_fall_and_temperature_and_melts() {
    let mut mild = at(73);
    mild.snow = Some(1.0);
    let mut heavy = at(75);
    heavy.snow = Some(2.5);
    let mut light = at(71);
    light.snow = Some(0.3);
    let run = |w: &Weather, h: f32| {
        let mut b = WeatherBook::fresh();
        hours(&mut b, w, h);
        b.snow_cover
    };
    // depth follows the rate
    assert!(run(&light, 3.0) < run(&mild, 3.0) && run(&mild, 3.0) < run(&heavy, 3.0));
    // and the time: an hour is a dusting, eight hours a full cover
    assert!(run(&mild, 1.0) < 0.2 && run(&mild, 9.0) > 0.95);
    // it does not lie when it is warm: wet snow at +2 °C sticks poorly, at +5 °C not at all
    let mut wet = mild;
    wet.temp = c_to_f(2.0);
    let mut warm = mild;
    warm.temp = c_to_f(5.0);
    assert!(run(&wet, 4.0) < 0.6 * run(&mild, 4.0));
    assert_eq!(run(&warm, 4.0), 0.0);
    assert!(stick(-3.0) == 1.0 && stick(4.0) == 0.0);
    // rate falls back to the code's own degree when the field is missing
    let mut nothing = at(75);
    nothing.snow = None;
    assert!(snow_rate_cm_h(&nothing) > snow_rate_cm_h(&at(71)));
    // a thaw melts it (a few cm a day) and makes slush on the way
    let mut b = WeatherBook::fresh();
    hours(&mut b, &mild, 9.0);
    let full = b.snow_cover;
    let mut thaw = at(3);
    thaw.temp = c_to_f(6.0);
    hours(&mut b, &thaw, 2.0);
    assert!(b.slush > 0.4, "slush {}", b.slush);
    hours(&mut b, &thaw, 30.0);
    assert!(b.snow_cover < 0.2 * full, "{} of {full}", b.snow_cover);
    // and it keeps below freezing
    let mut frost = at(0);
    frost.temp = c_to_f(-5.0);
    let mut c = WeatherBook::fresh();
    hours(&mut c, &mild, 9.0);
    let before = c.snow_cover;
    hours(&mut c, &frost, 24.0);
    assert!(c.snow_cover > 0.9 * before);
}

#[test]
fn rime_fog_frosts_things_and_plain_fog_does_not() {
    let mut r = at(48);
    r.temp = 21.0;
    let mut b = WeatherBook::fresh();
    hours(&mut b, &r, 1.0);
    assert!(b.rime > 0.5);
    let mut f = at(45);
    f.temp = 50.0;
    let mut c = WeatherBook::fresh();
    hours(&mut c, &f, 2.0);
    assert_eq!(c.rime, 0.0);
}

/// D140: the standing pack in cm grows with the rate, melts and compacts, and
/// a reported Open-Meteo depth is adopted (a wallpaper starting mid-winter
/// does not start from bare ground).
#[test]
fn the_pack_grows_to_its_inches_melts_and_compacts() {
    // 1 cm of fall an hour at -3 °C lies at full depth.
    let mut w = at(73);
    w.snow = Some(1.0);
    w.temp = c_to_f(-3.0);
    let mut b = WeatherBook::fresh();
    hours(&mut b, &w, 12.0);
    assert!(
        (b.depth_cm - 12.0).abs() < 1.0,
        "12 h at 1 cm/h left {:.2} cm",
        b.depth_cm
    );
    for (inches, cm) in [(1.0f32, 2.54), (3.0, 7.62), (12.0, 30.48), (24.0, 60.96)] {
        let mut c = WeatherBook::fresh();
        hours(&mut c, &w, cm);
        let want = cm;
        // Tolerate the settle (a third of a millimetre an hour of sublimation).
        assert!(
            (c.depth_cm - want).abs() < 0.04 * want + 0.5,
            "{inches} in wanted {want:.1} cm, built {:.2}",
            c.depth_cm
        );
    }
    // A reported pack is adopted at the first update.
    let mut d = WeatherBook::default();
    let mut deep = w.clone();
    deep.snow_depth = Some(45.0);
    d.update(1.0, &deep);
    assert!(d.depth_cm >= 44.5, "adopted {:.2}", d.depth_cm);
    // A melt thins it (and rain on the pack takes it faster than dry cold).
    let mut thaw = at(3);
    thaw.temp = c_to_f(6.0);
    hours(&mut d, &thaw, 12.0);
    assert!(d.depth_cm < 44.0, "a +6 °C day melts something: {:.2}", d.depth_cm);
    let mut cold = WeatherBook::default();
    cold.update(1.0, &deep);
    hours(&mut cold, &w, 2.0);
    let mut e = WeatherBook::default();
    e.update(1.0, &deep);
    let mut rainy = w.clone();
    rainy.code = 63; // rain on the pack compacts it
    rainy.snow = None;
    hours(&mut e, &rainy, 2.0);
    assert!(
        e.depth_cm < cold.depth_cm - 0.4,
        "rain packs the pack down: {:.2} vs dry {:.2}",
        e.depth_cm,
        cold.depth_cm
    );
    // Below freezing with nothing falling it only settles a little.
    let mut f = WeatherBook::default();
    f.update(1.0, &deep);
    hours(&mut f, &w, 24.0);
    assert!(f.depth_cm > 40.0, "a cold dry day keeps the pack: {:.2}", f.depth_cm);
}

#[test]
fn same_inputs_same_look() {
    let run = |code: u16| {
        let w = at(code);
        let mut fx = Fx::new(9, 400, 240);
        let mut b = WeatherBook::fresh();
        for _ in 0..100 {
            fx.update(1.0 / 30.0, &w);
            b.update(5.0, &w);
        }
        fx.trigger_lightning();
        fx.update(0.02, &w);
        let mut fb = Framebuffer::new(400, 240);
        fx.draw(&mut fb);
        (fb.px().to_vec(), format!("{:?}", b.look))
    };
    for c in [99u16, 67, 86, 65, 77] {
        assert!(run(c) == run(c), "code {c} drew two different pictures");
    }
}

/// Every pixel a frame of the overlay changes lies in a rectangle the overlay
/// reported (the wallpaper repaints exactly those rectangles).
#[test]
fn the_overlay_only_paints_inside_its_reported_rects() {
    let cases: Vec<(&str, Weather)> = vec![
        ("hail", at(99)),
        ("blizzard", {
            let mut w = at(75);
            w.wind = 52.0;
            w.gust = 90.0;
            w.visibility = Some(300.0);
            w
        }),
        ("grains", at(77)),
        ("gale", {
            let mut w = at(3);
            w.wind = 60.0;
            w.gust = 100.0;
            w
        }),
        ("heat", {
            let mut w = at(0);
            w.temp = 104.0;
            w.cloud = 3.0;
            w
        }),
        ("cold", {
            let mut w = at(0);
            w.temp = -4.0;
            w.cloud = 3.0;
            w
        }),
        ("storm", at(95)),
    ];
    for (name, w) in cases {
        let (fw, fh) = (480usize, 300usize);
        let mut fx = Fx::new(21, fw, fh);
        for _ in 0..90 {
            fx.update(1.0 / 30.0, &w);
        }
        // a few strikes: the bolt must be inside its box too
        for _ in 0..3 {
            fx.trigger_lightning();
            for _ in 0..6 {
                fx.update(0.02, &w);
                let mut fb = Framebuffer::new(fw, fh);
                for p in fb.px_mut() {
                    *p = render::palette::rgb(40, 60, 80);
                }
                let before = fb.px().to_vec();
                fx.draw_overlay(&mut fb, 0, 0);
                let mut rects = Vec::new();
                fx.overlay_rects(&mut rects);
                for y in 0..fh {
                    for x in 0..fw {
                        if fb.px()[y * fw + x] != before[y * fw + x] {
                            let hit = rects.iter().any(|r| (x as i32) >= r.x0 && (x as i32) < r.x1 && (y as i32) >= r.y0 && (y as i32) < r.y1);
                            assert!(hit, "{name}: pixel ({x},{y}) painted outside every rect");
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn presets_are_fahrenheit_and_complete() {
    for n in ["clear", "rain", "drizzle", "snow", "fog", "storm", "sandstorm", "partly", "overcast", "hail", "freezing", "gale", "blizzard", "heat", "cold", "showers"] {
        let w = preset(n).unwrap_or_else(|| panic!("no preset {n}"));
        // a °C-looking number (12) where °F was meant would read as a 12 °F day
        assert!(w.temp > -10.0 && w.temp < 115.0);
    }
    assert!(preset("clear").unwrap().temp > 45.0, "a clear day is not 12 °F");
    assert!(preset("snow").unwrap().temp < 32.0);
    assert!(preset("rain").unwrap().temp > 32.0);
    assert!(preset("freezing").unwrap().flags().freezing);
    assert!(preset("hail").unwrap().flags().hail);
    assert!(preset("blizzard").unwrap().extras().blizzard);
    assert!(preset("gale").unwrap().extras().gale);
    assert!(preset("heat").unwrap().extras().heat);
    assert!(preset("cold").unwrap().extras().bitter_cold);
}
