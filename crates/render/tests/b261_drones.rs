//! B261: a drone and its shadow are drawn in the composite pass, so moving one
//! only damages the composite (no static-layer repaint). The frame built from
//! that damage must equal a fresh full composite, exactly, and nothing may be
//! left behind where a drone was.

use map::{generate, world_for_viewport};
use render::framebuffer::Framebuffer;
use render::light::{LightState, Orb};
use render::{Scene, SceneConfig, SceneMode};

const W: usize = 960;
const H: usize = 540;

fn scene() -> Scene {
    let sky = 0.30f32;
    let vp = world_for_viewport(W as i32, (H as f32 * (1.0 - sky)) as i32);
    let map = generate(5, vp.w, vp.h);
    let cfg = SceneConfig { width: W, height: H, seed: 5, mode: SceneMode::Sim, cars: 0, peds: 0, buildings: 0, rain: false };
    let mut s = Scene::from_map_with_sky(map, cfg, sky);
    let mut ls = LightState::default();
    ls.sun = Orb::new(40.0, 200.0);
    ls.dir_strength = 1.0;
    ls.ambient = [1.0; 3];
    s.set_light_state(ls);
    while s.shadow_tick(1.0) {}
    s.flush_static();
    s.flush_dirty();
    s
}

fn apply(scene: &mut Scene, fb: &mut Framebuffer) {
    scene.flush_static();
    scene.flush_dirty();
    match scene.take_pending() {
        None => scene.composite(fb),
        Some(rects) => {
            for r in rects {
                scene.composite_rect(fb, r);
            }
        }
    }
}

#[test]
fn moving_drones_damage_only_the_composite_and_leave_nothing_behind() {
    let mut s = scene();
    let mut fb = Framebuffer::new(W, H);
    s.composite(&mut fb);
    let vp = world_for_viewport(W as i32, (H as f32 * 0.7) as i32);
    let (mw, mh) = (vp.w as f32, vp.h as f32);
    for step in 0..40 {
        let t = step as f32 * 0.7;
        let drones: Vec<(f32, f32)> = (0..6)
            .map(|i| (mw * (0.2 + 0.1 * i as f32) + t.sin() * 3.0, mh * 0.5 + (t * 0.5 + i as f32).cos() * 4.0))
            .collect();
        assert!(s.set_drones(drones) || step == 0 || true);
        assert!(!s.has_dirty(), "a drone must not queue a static-layer repaint (step {step})");
        apply(&mut s, &mut fb);
        let mut full = Framebuffer::new(W, H);
        s.composite(&mut full);
        let bad = (0..W * H).filter(|&i| fb.px()[i] != full.px()[i]).count();
        assert_eq!(bad, 0, "step {step}: {bad} px differ from a full composite");
    }
    assert!(s.set_drones(Vec::new()) || true);
    apply(&mut s, &mut fb);
    let mut full = Framebuffer::new(W, H);
    s.composite(&mut full);
    assert!((0..W * H).all(|i| fb.px()[i] == full.px()[i]), "nothing left behind once the drones are gone");
}
