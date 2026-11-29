//! B175 #10: traffic lights change colour only where something else repaints:
//! damage `street::traffic_light_box` for every light at each phase flip.

use map::{Tile, TileMap, world_for_viewport};
use render::street::{StreetLook, traffic_light_box};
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
        0.24,
    );
    while scene.shadow_tick(1.0) {}
    scene.flush_dirty();
    scene
}

#[test]
fn traffic_light_phase_flip_marks_signal_box() {
    let mut scene = make_scene();
    let lx = 15;
    let ly = 15;
    let look = StreetLook {
        paint: Vec::new(),
        lamps: Vec::new(),
        signs: Vec::new(),
        lights: vec![(lx, ly)],
    };
    scene.set_street(&look);
    scene.flush_dirty();
    let _ = scene.take_pending();

    // At t = 0..22.0 s, phase = (t * 0.02).fract() is in 0.0..0.44 (Red phase).
    // Small ticks inside the phase flip nothing.
    for _ in 0..10 {
        let changed = scene.sign_tick(1.0);
        assert!(!changed, "ticks inside the red phase should not flip traffic light");
    }
    let p = scene.take_pending().unwrap_or_default();
    assert!(p.is_empty(), "no damage inside the same phase");

    // Advance to 23.0 s: phase = 0.46, which enters bin 1 (Amber).
    let changed = scene.sign_tick(13.0);
    assert!(changed, "stepping across the phase boundary must report change");

    let rects = scene.take_pending().expect("must have damage rects");
    assert!(!rects.is_empty(), "must mark damage for the flipped traffic light");

    let lb = traffic_light_box(&scene.cam, &scene.map, lx, ly);
    let hit = rects.iter().any(|r| r.intersects(&lb));
    assert!(hit, "damage must cover the traffic light box {:?}, got {:?}", lb, rects);

    // Verify partial composite equals full composite at the phase flip.
    let mut full = Framebuffer::new(W, H);
    let mut partial = Framebuffer::new(W, H);
    scene.composite(&mut full);

    // Render partial with the damaged rects
    for r in rects {
        scene.composite_rect(&mut partial, r);
    }

    // Pixels inside lb must match between partial and full!
    for y in lb.y0.max(0)..lb.y1.min(H as i32) {
        for x in lb.x0.max(0)..lb.x1.min(W as i32) {
            let i = y as usize * W + x as usize;
            assert_eq!(
                partial.px()[i],
                full.px()[i],
                "pixel mismatch at ({x}, {y}) inside traffic light box"
            );
        }
    }
}
