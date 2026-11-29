//! B175 #11: Building added/removed during 1.5s light crossfade ghosts:
//! in scene.rs the static flush writes the fade target (tinted_static) but not
//! the fade source (tinted_next); patch tinted_next too while tint_fade < 1.

use map::{Tile, TileMap, world_for_viewport};
use render::city::{CityObj, ObjKind, Stage};
use render::light::LightState;
use render::{Framebuffer, Scene, SceneConfig, SceneMode};

const W: usize = 640;
const H: usize = 400;

fn make_scene() -> Scene {
    let vp = world_for_viewport(W as i32, H as i32);
    let map = TileMap::fill(vp.w, vp.h, Tile::flat(2), 5);
    let mut scene = Scene::from_map_with_sky(
        map,
        SceneConfig {
            width: W,
            height: H,
            seed: 5,
            mode: SceneMode::Sim,
            cars: 0,
            peds: 0,
            buildings: 0,
            rain: false,
        },
        0.0,
    );
    let mut ls = LightState::default();
    ls.ambient = [1.0; 3];
    ls.hour = 12.0;
    scene.set_async_shadow(true);
    scene.set_light_state(ls);
    while scene.shadow_tick(1.0) {}
    scene.flush_dirty();
    scene
}

fn lot(x: i32, y: i32, kind: ObjKind, storeys: u8, seed: u32) -> CityObj {
    CityObj {
        x,
        y,
        w: 3,
        h: 3,
        level: 2,
        kind,
        storeys,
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

#[test]
fn building_added_during_crossfade_patches_fade_source() {
    let mut scene = make_scene();

    // Trigger a light step big enough to ease in (e.g. night).
    let mut ls = scene.light_state();
    ls.ambient = [0.25, 0.28, 0.35];
    ls.glow = 0.9;
    ls.hour = 22.0;
    scene.set_light_state(ls);

    // Let the background retint finish and publish, which begins the crossfade (tint_fade = 0.0).
    while scene.shadow_tick(0.05) {
        if scene.tint_fade() < 1.0 {
            break;
        }
    }
    assert!(
        scene.tint_fade() < 1.0,
        "a big light step must begin a crossfade (tint_fade was {})",
        scene.tint_fade()
    );
    assert!(
        scene.tinted_next_px().is_some(),
        "tinted_next must be present as the crossfade source"
    );

    // Now, mid-crossfade, add a new building.
    let obj = lot(12, 12, ObjKind::Office, 4, 9999);
    scene.set_city(vec![obj]);
    scene.flush_dirty();

    // Verify that the modified static pixels were patched into BOTH tinted_static
    // and tinted_next!
    let static_px = scene.tinted_px();
    let next_px = scene.tinted_next_px().expect("tinted_next must still be present");

    let (sx, sy) = scene.cam.project(13.5, 13.5, 0);
    let px_i = sy as usize * W + sx as usize;
    assert_ne!(static_px[px_i], 0, "building should have drawn into static layer");
    assert_eq!(
        static_px[px_i], next_px[px_i],
        "tinted_next (fade source) must match tinted_static (fade target) after flush_dirty"
    );

    // Composite at tint_fade < 1.0. The building must be solid, matching the static layer.
    let mut fb = Framebuffer::new(W, H);
    scene.composite(&mut fb);
    assert_eq!(
        fb.px()[px_i], static_px[px_i],
        "composite during crossfade must render the building without ghosting"
    );
}
