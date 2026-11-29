//! B170 (D160): windows open and close.
//!
//! The renderer's half: a sash that the sim says is open is drawn open (a pane
//! that differs from the shut one), a sash going shut swings through a half-open
//! frame and lands shut, the curtain blows out in a wind, nothing moves when the
//! plan does not change, and a window never opens at night as a lit-window
//! rewrite (the night look is kept).

use map::{Tile, TileMap, world_for_viewport};
use render::city::{CityObj, ObjKind, Stage};
use render::framebuffer::Framebuffer;
use render::light::LightState;
use render::terrain::WeatherLook;
use render::{Scene, SceneConfig, SceneMode};

const W: usize = 640;
const H: usize = 400;

fn scene() -> Scene {
    let vp = world_for_viewport(W as i32, H as i32);
    let map = TileMap::fill(vp.w, vp.h, Tile::flat(2), 5);
    let mut scene = Scene::from_map_with_sky(
        map,
        SceneConfig { width: W, height: H, seed: 5, mode: SceneMode::Sim, cars: 0, peds: 0, buildings: 0, rain: false },
        0.24,
    );
    let mut ls = LightState::default();
    ls.ambient = [1.0; 3];
    scene.set_light_state(ls);
    while scene.shadow_tick(1.0) {}
    scene.flush_dirty();
    scene
}

fn house(x: i32, y: i32, seed: u32) -> CityObj {
    CityObj {
        x,
        y,
        w: 2,
        h: 2,
        level: 2,
        kind: ObjKind::House,
        storeys: 2,
        style: 0,
        stage: Stage::Finished,
        seed,
        front: 1,
        driveway: 0,
        t: 0.0,
        kit: 0,
        wear: Default::default(),
        arch: 0,
    }
}

fn frame(scene: &mut Scene) -> Vec<u32> {
    let mut fb = Framebuffer::new(W, H);
    scene.mark_full();
    scene.composite(&mut fb);
    fb.px().to_vec()
}

fn town() -> Scene {
    let mut s = scene();
    s.set_city(vec![house(10, 10, 9), house(16, 10, 31)]);
    s.set_window_plan(&[(10, 10, 0), (16, 10, 0)]);
    s
}

const BOTH: [(i32, i32, u64); 2] = [(10, 10, u64::MAX), (16, 10, u64::MAX)];
const NONE: [(i32, i32, u64); 2] = [(10, 10, 0), (16, 10, 0)];

#[test]
fn an_open_window_is_drawn_open() {
    let mut s = town();
    s.set_window_open(&NONE);
    let shut = frame(&mut s);
    s.set_window_open(&BOTH);
    s.settle_windows();
    assert!(s.windows_open_count() > 4, "open panes: {}", s.windows_open_count());
    let open = frame(&mut s);
    let changed = shut.iter().zip(&open).filter(|(a, b)| a != b).count();
    assert!(changed > 60, "only {changed} pixels differ between a shut and an open street");
    // And shutting them again restores the shut picture exactly.
    s.set_window_open(&NONE);
    s.settle_windows();
    assert_eq!(s.windows_open_count(), 0);
    assert_eq!(frame(&mut s), shut, "a closed window is the shut window");
}

#[test]
fn a_sash_swings_shut_over_about_a_second() {
    let mut s = town();
    s.set_window_open(&BOTH); // first plan lands without swinging
    assert_eq!(s.windows_swinging(), 0, "a world that loads with windows open does not swing them");
    let n = s.windows_open_count();
    assert!(n > 4);
    s.set_window_open(&NONE);
    assert!(s.windows_swinging() > 0, "closing windows swing");
    assert!(s.windows_swinging() >= n / 2, "{} swinging of {n}", s.windows_swinging());
    // Mid swing they are drawn half open: neither the open nor the shut picture.
    let mid = frame(&mut s);
    s.tick_windows(0.3);
    assert!(s.windows_swinging() > 0, "still turning after 0.3 s");
    s.tick_windows(1.5);
    assert_eq!(s.windows_swinging(), 0, "landed by 1.8 s");
    assert_eq!(s.windows_open_count(), 0);
    let shut = frame(&mut s);
    assert_ne!(mid, shut, "the half-open frame is a picture of its own");
}

#[test]
fn nothing_changes_when_the_plan_does_not() {
    let mut s = town();
    s.set_window_open(&BOTH);
    s.settle_windows();
    let a = frame(&mut s);
    s.set_window_open(&BOTH);
    s.tick_windows(0.5);
    assert_eq!(s.windows_swinging(), 0);
    assert_eq!(frame(&mut s), a);
}

#[test]
fn a_wind_blows_the_curtains_out() {
    let mut s = town();
    s.set_weather(WeatherLook { wind_kmh: 5.0, ..Default::default() });
    s.set_window_open(&BOTH);
    s.settle_windows();
    let calm = frame(&mut s);
    s.set_weather(WeatherLook { wind_kmh: 25.0, ..Default::default() });
    s.set_window_open(&NONE);
    s.set_window_open(&BOTH);
    s.settle_windows();
    let windy = frame(&mut s);
    assert_ne!(calm, windy, "a curtain in a wind is not the calm one");
}

#[test]
fn an_open_window_at_night_shows_the_lit_room() {
    let mut s = town();
    let mut ls = s.light_state();
    ls.ambient = [0.22, 0.24, 0.30];
    ls.glow = 0.9;
    ls.hour = 21.0;
    s.set_light_state(ls);
    s.flush_dirty();
    s.set_window_plan(&BOTH);
    s.set_window_open(&NONE);
    let shut = frame(&mut s);
    s.set_window_open(&BOTH);
    s.settle_windows();
    let open = frame(&mut s);
    let warm = |fb: &Vec<u32>| {
        fb.iter()
            .filter(|&&c| {
                let (r, g, b) = (c >> 16 & 0xFF, c >> 8 & 0xFF, c & 0xFF);
                r > 150 && g > 100 && r > b + 40
            })
            .count()
    };
    assert!(warm(&shut) > 0, "the lit house is lit");
    assert!(warm(&open) > warm(&shut) / 3, "an open window at night still glows: {} vs {}", warm(&open), warm(&shut));
    assert_ne!(shut, open);
}
