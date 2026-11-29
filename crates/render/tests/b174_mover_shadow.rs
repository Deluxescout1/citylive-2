//! B174: a mover's cast shadow under a low sun or moon must be repainted by
//! any damaged rectangle it falls into. A car's shadow was drawn at its full
//! length (~250 px under a 5° light) while the shadow pass culled, and the
//! damage boxes grew, by only 56 px: a small rectangle over the far end of the
//! shadow left it out, so a partial frame differed from the full one. A
//! parked car's shadow was culled where its bay's height-0 point projects,
//! not on its deck, with the same result.

use map::{generate, world_for_viewport};
use render::light::{LightState, Orb};
use render::traffic::{Body, Kind, Style};
use render::{Framebuffer, Rect, Scene, SceneConfig, SceneMode};

const W: usize = 960;
const H: usize = 540;

fn scene() -> Scene {
    let sky = 0.30;
    let land_h = (H as f32 * (1.0 - sky)) as i32;
    let vp = world_for_viewport(W as i32, land_h);
    let map = generate(7, vp.w, vp.h);
    let cfg = SceneConfig {
        width: W,
        height: H,
        seed: 7,
        mode: SceneMode::Sim,
        cars: 0,
        peds: 0,
        buildings: 0,
        rain: false,
    };
    Scene::from_map_with_sky(map, cfg, sky)
}

#[test]
fn a_long_low_light_mover_shadow_is_repainted_by_any_rect_it_reaches() {
    let mut s = scene();
    let vp = world_for_viewport(W as i32, (H as f32 * 0.7) as i32);
    let mut v = Vec::new();
    let kinds = [Kind::Car, Kind::Bus, Kind::Truck, Kind::Van];
    for i in 0..48 {
        v.push(Body {
            x: vp.w as f32 * (0.15 + 0.7 * ((i * 37 % 48) as f32 / 48.0)),
            y: vp.h as f32 * (0.15 + 0.7 * ((i * 11 % 48) as f32 / 48.0)),
            dir: if i % 2 == 0 { (1.0, 0.0) } else { (0.0, 1.0) },
            kind: kinds[i % 4],
            style: Style::default(),
            variant: 0,
            lights: false,
            blink: 0.0,
            lift: 0.0,
            brake: false,
            signal: 0,
            motion: Default::default(), wreck: 0,
        });
    }
    s.set_traffic(v.clone());
    // Cars in bays on a car park's upper deck (lift): their shadow lies on the
    // deck, tens of px above where the bay's ground would put it.
    let parked: Vec<Body> = v
        .iter()
        .enumerate()
        .map(|(i, b)| Body { x: b.x + 0.5, y: b.y - 0.5, lift: 24.0 + (i % 3) as f32 * 16.0, kind: Kind::Car, ..b.clone() })
        .collect();
    s.set_parked(parked);
    // A sun 4° up: every mover's shadow is long (a car's ~250 px uncapped).
    let mut ls = LightState::default();
    ls.sun = Orb::new(4.0, 250.0);
    ls.dir_strength = 1.0;
    ls.ambient = [1.0; 3];
    s.set_light_state(ls);
    while s.shadow_tick(1.0) {}
    s.flush_static();
    s.flush_dirty();

    // The shadow pass alone, on a flat canvas: a clipped draw must put down
    // inside its clip exactly what the full draw does.
    let canvas = |fb: &mut Framebuffer| {
        for p in fb.px_mut().iter_mut() {
            *p = 0xFF80_8080;
        }
    };
    let mut full = Framebuffer::new(W, H);
    canvas(&mut full);
    s.draw_moving_shadows(&mut full);
    let shaded = full.px().iter().filter(|&&p| p != 0xFF80_8080).count();
    assert!(shaded > 2000, "too few shadow pixels to test ({shaded})");

    let mut rng = 0x2545_F491_4F6C_DD1Du64;
    let mut next = |m: i32| {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        (rng % m.max(1) as u64) as i32
    };
    let mut bad_rects = 0;
    let mut first = None;
    let mut part = Framebuffer::new(W, H);
    for _ in 0..3000 {
        let (rw, rh) = (2 + next(24), 2 + next(18));
        let (x, y) = (next(W as i32 - rw), next(H as i32 - rh));
        let r = Rect::new(x, y, x + rw, y + rh);
        canvas(&mut part);
        part.set_clip(r);
        s.draw_moving_shadows(&mut part);
        let mut here = 0;
        for yy in r.y0..r.y1 {
            for xx in r.x0..r.x1 {
                let i = yy as usize * W + xx as usize;
                if part.px()[i] != full.px()[i] {
                    here += 1;
                    first.get_or_insert((xx, yy));
                }
            }
        }
        if here > 0 {
            bad_rects += 1;
        }
    }
    assert_eq!(bad_rects, 0, "{bad_rects} of 3000 rects differ from the full draw (first px {first:?}, {shaded} shadow px)");
}
