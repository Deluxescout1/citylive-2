//! B174 QA: a lit window pane must keep its colour through a full re-tint.
//! The pane switch writes `tinted_static` as an emissive pixel (B165), but the
//! static layer keeps it as `TAG_BUILT`; any later re-tint (a light step, a
//! dirty-rect flush over it) recomputes it from the static layer.

use map::{Tile, TileMap, world_for_viewport};
use render::city::{CityObj, ObjKind, Stage};
use render::light::LightState;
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

fn lot(x: i32, y: i32, kind: ObjKind, storeys: u8, seed: u32) -> CityObj {
    CityObj { x, y, w: 2, h: 2, level: 2, kind, storeys, style: 0, stage: Stage::Finished, seed, front: 1, t: 0.0, kit: 0, wear: Default::default(), driveway: 0, arch: 0 }
}

fn night(scene: &mut Scene, amb: [f32; 3]) {
    let mut ls = scene.light_state();
    ls.ambient = amb;
    ls.glow = 0.9;
    ls.hour = 21.0;
    scene.set_light_state(ls);
    scene.flush_dirty();
}

#[test]
fn a_lit_pane_survives_the_next_retint() {
    let mut scene = scene();
    let o = lot(10, 10, ObjKind::Office, 6, 1234);
    let (x, y) = (o.x, o.y);
    scene.set_city(vec![o]);
    night(&mut scene, [0.22, 0.24, 0.30]);
    let dark = scene.tinted_px().to_vec();
    scene.set_window_plan(&[(x, y, u64::MAX)]);
    assert!(scene.window_counts().1 > 0);
    let lit = scene.tinted_px().to_vec();
    let changed: Vec<usize> = (0..lit.len()).filter(|&i| lit[i] != dark[i]).collect();
    assert!(!changed.is_empty());
    // A tiny light step (one level): every other pixel moves by a level, a lit
    // pane must not move at all.
    night(&mut scene, [0.30, 0.32, 0.38]);
    let after = scene.tinted_px();
    let lum = |c: u32| ((c >> 16 & 0xFF) + (c >> 8 & 0xFF) + (c & 0xFF)) as i32;
    let mut worst = 0;
    let mut dimmed = 0;
    for &i in &changed {
        let d = lum(lit[i]) - lum(after[i]);
        if d > 12 { dimmed += 1; }
        worst = worst.max(d);
    }
    eprintln!("lit pane pixels {} dimmed {} worst luminance drop {}", changed.len(), dimmed, worst);
    for &i in changed.iter().take(3) { eprintln!("  px {i}: dark {:08x} lit {:08x} after {:08x} static {:08x}", dark[i], lit[i], after[i], scene.static_px()[i]); }
    assert_eq!(dimmed, 0, "{dimmed}/{} lit-pane pixels lost their light on a one-level re-tint (worst -{worst})", changed.len());
}

/// The wallpaper's way (async): the light step bakes off screen and publishes.
#[test]
fn a_lit_pane_survives_an_async_retint() {
    let mut scene = scene();
    scene.set_async_shadow(true);
    let o = lot(10, 10, ObjKind::Office, 6, 1234);
    let (x, y) = (o.x, o.y);
    scene.set_city(vec![o]);
    night(&mut scene, [0.22, 0.24, 0.30]);
    for _ in 0..400 { scene.shadow_tick(0.2); }
    scene.flush_dirty();
    let dark = scene.tinted_px().to_vec();
    scene.set_window_plan(&[(x, y, u64::MAX)]);
    let lit = scene.tinted_px().to_vec();
    let changed: Vec<usize> = (0..lit.len()).filter(|&i| lit[i] != dark[i]).collect();
    assert!(!changed.is_empty());
    // Start a light step, toggle nothing, run it to the publish.
    night(&mut scene, [0.30, 0.32, 0.38]);
    for _ in 0..400 { scene.shadow_tick(0.2); }
    scene.flush_dirty();
    let after = scene.tinted_px();
    let lum = |c: u32| ((c >> 16 & 0xFF) + (c >> 8 & 0xFF) + (c & 0xFF)) as i32;
    let dimmed = changed.iter().filter(|&&i| lum(lit[i]) - lum(after[i]) > 12).count();
    eprintln!("async: lit {} dimmed {} counts {:?}", changed.len(), dimmed, scene.window_counts());
    assert_eq!(dimmed, 0);
}

/// Windows switched *while* the async bake is in flight must survive its publish.
#[test]
fn a_pane_switched_mid_bake_survives_the_publish() {
    let mut scene = scene();
    scene.set_async_shadow(true);
    let o = lot(10, 10, ObjKind::Office, 6, 1234);
    let (x, y) = (o.x, o.y);
    scene.set_city(vec![o]);
    night(&mut scene, [0.22, 0.24, 0.30]);
    for _ in 0..400 { scene.shadow_tick(0.2); }
    scene.flush_dirty();
    // Start a light step, run one slice of it, then switch the lights on.
    night(&mut scene, [0.30, 0.32, 0.38]);
    let pending = scene.retint_pending();
    scene.shadow_tick(0.0);
    let dark = scene.tinted_px().to_vec();
    scene.set_window_plan(&[(x, y, u64::MAX)]);
    let lit = scene.tinted_px().to_vec();
    let changed: Vec<usize> = (0..lit.len()).filter(|&i| lit[i] != dark[i]).collect();
    for _ in 0..400 { scene.shadow_tick(0.2); }
    scene.flush_dirty();
    let after = scene.tinted_px();
    let lum = |c: u32| ((c >> 16 & 0xFF) + (c >> 8 & 0xFF) + (c & 0xFF)) as i32;
    let dimmed = changed.iter().filter(|&&i| lum(lit[i]) - lum(after[i]) > 12).count();
    eprintln!("mid-bake (job pending {pending}): lit {} dimmed {}", changed.len(), dimmed);
    assert_eq!(dimmed, 0);
}

/// The product view's buildings are kit sprites: the same check on a kit pane.
#[test]
fn a_lit_kit_pane_survives_the_next_retint() {
    use render::scene::{KitPixels, KitSprite, KitSpritePane};
    let mut scene = scene();
    let (lw, lh, height) = (2i32, 2i32, 80i32);
    let (ox, oy) = (lh * 32, height);
    let w = ((lw + lh) * 32) as usize;
    let h = (height + (lw + lh) * 16) as usize;
    let mut px = vec![0u32; w * h];
    for j in 0..h { for i in 0..w {
        let (u, v) = (i as i32 - ox, j as i32 - oy);
        let (ul, ub, ur) = (-lh * 32, (lw - lh) * 32, lw * 32);
        let (vl, vb) = (lh * 16, (lw + lh) * 16);
        if u < ul || u >= ur { continue; }
        let edge = if u <= ub { vl + (u - ul) / 2 } else { vb - (u - ub) / 2 };
        if v <= edge - 2 { px[j * w + i] = 0xFF00_0000 | 0x00a08060; }
    }}
    let mut panes = Vec::new();
    for (x0, y0) in [(20i16, 30i16), (40, 30), (20, 60), (40, 60)] {
        let mut p = Vec::new();
        for y in y0..y0 + 12 { for x in x0..x0 + 8 {
            px[y as usize * w + x as usize] = 0xFF00_0000 | 0x00283040;
            p.push((x, y));
        }}
        panes.push(KitSpritePane { px: p, warm: true, sealed: false, floor: 0, floors: 1 });
    }
    let spr = KitSprite { w, h, ox, oy, px: std::sync::Arc::new(KitPixels::from_colors(&px)), top: height as u16,
        foot: [0.0, 0.0, lw as f32, lh as f32], roof: None, deck: None, lights: Vec::new(), panes, surf: Vec::new(), fences: Vec::new(), face_top: [0, 0] };
    let mut o = lot(10, 10, ObjKind::Office, 6, 1234);
    o.kit = 1;
    let (x, y) = (o.x, o.y);
    scene.set_city_with_sprites(vec![spr], vec![o]);
    night(&mut scene, [0.22, 0.24, 0.30]);
    let dark = scene.tinted_px().to_vec();
    scene.set_window_plan(&[(x, y, u64::MAX)]);
    let lit = scene.tinted_px().to_vec();
    let changed: Vec<usize> = (0..lit.len()).filter(|&i| lit[i] != dark[i]).collect();
    assert!(!changed.is_empty(), "kit panes did not light: {:?}", scene.window_counts());
    night(&mut scene, [0.30, 0.32, 0.38]);
    let after = scene.tinted_px();
    let lum = |c: u32| ((c >> 16 & 0xFF) + (c >> 8 & 0xFF) + (c & 0xFF)) as i32;
    let dimmed = changed.iter().filter(|&&i| lum(lit[i]) - lum(after[i]) > 12).count();
    let worst = changed.iter().map(|&i| lum(lit[i]) - lum(after[i])).max().unwrap_or(0);
    eprintln!("kit: lit {} dimmed {} worst {worst}", changed.len(), dimmed);
    for &i in changed.iter().take(3) { eprintln!("  px {i}: dark {:08x} lit {:08x} after {:08x} static {:08x}", dark[i], lit[i], after[i], scene.static_px()[i]); }
    assert_eq!(dimmed, 0);
}
