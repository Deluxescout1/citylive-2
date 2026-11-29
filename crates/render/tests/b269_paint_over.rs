//! B269 r7: the wallpaper's weather step re-draws the static layer a few diagonals a frame, over
//! the old pixels (B76 r2). Two faults seen at dusk on lane/merge-test a2b6d767 (frames 7 and 14):
//! - flat walls: the pass draws every wall over its lit panes, and the window field, unchanged,
//!   never repainted them (a pane whose recorded state matches costs a compare, nothing more);
//! - tower tops floating over the far plain: a light step mid-pass started a re-tint that
//!   published the half-drawn layer (the back diagonals, the plain, drawn over towers whose own
//!   diagonals had not come round yet).

use map::{Tile, TileMap, world_for_viewport};
use render::city::{CityObj, ObjKind, Stage};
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
    scene.set_async_shadow(true);
    scene
}

fn lot(x: i32, y: i32, storeys: u8, seed: u32) -> CityObj {
    CityObj { x, y, w: 2, h: 2, level: 2, kind: ObjKind::Office, storeys, style: 0, stage: Stage::Finished, seed, front: 1, t: 0.0, kit: 0, wear: Default::default(), driveway: 0, arch: 0 }
}

fn light(scene: &mut Scene, amb: [f32; 3], glow: f32, hour: f32) {
    let mut ls = scene.light_state();
    ls.ambient = amb;
    ls.glow = glow;
    ls.hour = hour;
    scene.set_light_state(ls);
}

fn settle(scene: &mut Scene) {
    for _ in 0..4000 {
        if !scene.shadow_tick(0.2) && scene.rebuild_progress().is_none() && !scene.retint_pending() {
            break;
        }
    }
    scene.flush_dirty();
}

fn wet() -> WeatherLook {
    let mut w = WeatherLook::default();
    w.wet = 0.9;
    w.rain = 0.4;
    w
}

#[test]
fn lit_panes_survive_a_sliced_weather_pass() {
    let mut scene = scene();
    let o = lot(10, 10, 8, 1234);
    let (x, y) = (o.x, o.y);
    scene.set_city(vec![o]);
    light(&mut scene, [0.22, 0.24, 0.30], 0.9, 21.0);
    settle(&mut scene);
    let dark = scene.tinted_px().to_vec();
    scene.set_window_plan(&[(x, y, u64::MAX)]);
    let lit = scene.tinted_px().to_vec();
    let changed: Vec<usize> = (0..lit.len()).filter(|&i| lit[i] != dark[i]).collect();
    assert!(changed.len() > 50, "no lit panes to watch ({})", changed.len());
    assert!(scene.set_weather(wet()), "the step must re-draw the static layer");
    assert!(scene.rebuild_progress().is_some(), "the wallpaper's pass is the sliced one");
    settle(&mut scene);
    let after = scene.tinted_px();
    let lum = |c: u32| ((c >> 16 & 0xFF) + (c >> 8 & 0xFF) + (c & 0xFF)) as i32;
    let lost = changed.iter().filter(|&&i| lum(lit[i]) - lum(after[i]) > 30).count();
    eprintln!("lit pane px {} lost {}", changed.len(), lost);
    assert!(lost * 20 < changed.len(), "{lost} of {} lit-pane pixels went dark after the weather pass", changed.len());
}

#[test]
fn a_light_step_mid_pass_does_not_publish_the_half_drawn_layer() {
    let mut scene = scene();
    scene.set_city((0..6).map(|i| lot(6 + 3 * i, 8 + 2 * i, 20, 77 + i as u32)).collect());
    light(&mut scene, [0.80, 0.70, 0.75], 0.2, 16.5);
    settle(&mut scene);
    assert!(scene.set_weather(wet()));
    scene.shadow_tick(0.05);
    assert!(scene.rebuild_progress().is_some());
    let shown = scene.tinted_px().to_vec();
    // The air thickens while the pass is still drawing (the murk branch of `set_weather`
    // re-tints at once; the sky's own refresh does the same through `set_sky`).
    let mut w = wet();
    w.fog = 0.3;
    assert!(!scene.set_weather(w), "a murk step re-tints, it does not re-draw");
    // A re-tint job reads the static layer for the screen: none may run on a half-drawn one (at
    // 7040x1440 it finishes long before the pass and publishes what it read).
    let mut reads = 0usize;
    let mut worst = 0usize;
    for _ in 0..4000 {
        if scene.rebuild_progress().is_none() {
            break;
        }
        reads += scene.retint_pending() as usize;
        scene.shadow_tick(0.05);
        if scene.rebuild_progress().is_some() {
            let now = scene.tinted_px();
            worst = worst.max((0..now.len()).filter(|&i| now[i] != shown[i]).count());
        }
    }
    eprintln!("ticks with a re-tint reading the half-drawn layer: {reads}; screen px changed meanwhile: {worst}");
    assert_eq!(reads, 0, "a re-tint ran on the half-drawn static layer for {reads} ticks");
    assert_eq!(worst, 0, "the screen took {worst} px of a half-drawn static layer");
    settle(&mut scene);
    assert!(!scene.retint_pending() && scene.rebuild_progress().is_none());
}

#[test]
fn the_whole_pass_keeps_lit_panes_too() {
    let mut scene = scene();
    scene.set_async_shadow(false);
    let o = lot(10, 10, 8, 1234);
    let (x, y) = (o.x, o.y);
    scene.set_city(vec![o]);
    light(&mut scene, [0.22, 0.24, 0.30], 0.9, 21.0);
    settle(&mut scene);
    let dark = scene.tinted_px().to_vec();
    scene.set_window_plan(&[(x, y, u64::MAX)]);
    let lit = scene.tinted_px().to_vec();
    let changed: Vec<usize> = (0..lit.len()).filter(|&i| lit[i] != dark[i]).collect();
    scene.set_weather(wet());
    settle(&mut scene);
    let after = scene.tinted_px();
    let lum = |c: u32| ((c >> 16 & 0xFF) + (c >> 8 & 0xFF) + (c & 0xFF)) as i32;
    let lost = changed.iter().filter(|&&i| lum(lit[i]) - lum(after[i]) > 30).count();
    eprintln!("whole pass: lit pane px {} lost {}", changed.len(), lost);
    assert_eq!(lost, 0);
}

/// B303: the end-of-pass window repaint (H269 r7's last known cost: 38-47 ms in one frame at
/// 7040x1440) is spread over frames. Wall-clock is machine-dependent, so this counts panes per
/// slice — the work a frame does — and checks the publish waits for the last slice.
#[test]
fn the_end_of_pass_window_repaint_is_spread_over_frames() {
    let mut scene = scene();
    let vp = world_for_viewport(W as i32, H as i32);
    let lots: Vec<CityObj> = (0..36).map(|i| lot(vp.w / 4 + (i % 6) * 3, vp.h / 4 + (i / 6) * 3, 12, 700 + i as u32)).collect();
    let plan: Vec<(i32, i32, u64)> = lots.iter().map(|o| (o.x, o.y, u64::MAX)).collect();
    scene.set_city(lots);
    light(&mut scene, [0.22, 0.24, 0.30], 0.9, 21.0);
    settle(&mut scene);
    // (The build's flush is budgeted like the wallpaper's: finish the queue.)
    for _ in 0..400 {
        if !scene.has_dirty() {
            break;
        }
        scene.flush_dirty();
    }
    scene.set_window_plan(&plan);
    assert!(scene.set_weather(wet()), "the step must re-draw the static layer");
    assert!(scene.rebuild_progress().is_some());
    let (mut max_slice, mut total, mut slices) = (0usize, 0usize, 0u32);
    let mut published_early = 0usize;
    while scene.static_rebuild_pending() {
        scene.shadow_tick(0.05);
        let (panes, n) = scene.window_slice_stats();
        if n > 0 {
            slices = n;
            total += panes;
            max_slice = max_slice.max(panes);
        }
        if scene.static_rebuild_pending() && scene.retint_pending() {
            published_early += 1;
        }
    }
    eprintln!("end-of-pass windows: {total} pane-visits in {slices} slices, busiest slice {max_slice}; published during the slices: {published_early}");
    assert!(total > 1000, "too few panes to prove the spread ({total})");
    assert!(slices >= 3, "the repaint took {slices} slice(s)");
    assert_eq!(published_early, 0, "the pass published while its window slices were still running");
    // `WIN_SLICE_PANES` (512) is the same bound in work as the 4 ms budget is in time; with the
    // clock bound also in force a slice can only take fewer.
    assert!(max_slice <= 512, "a slice walked {max_slice} panes");
}

/// The far plain must not show through the back towers while the pass draws (frames 7 and 14):
/// the composite hid "ground" above the land line by reading the half-drawn layer.
#[test]
fn the_frame_does_not_change_while_the_pass_draws() {
    use render::Framebuffer;
    let mut scene = scene();
    // Tall towers in the middle of the map: the back rows' ground lies behind them, above the land line.
    let vp = world_for_viewport(W as i32, H as i32);
    let mut lots = Vec::new();
    for i in 0..10 {
        lots.push(lot(vp.w / 4 + 3 * i, vp.h / 4 + 3 * i, 60, 300 + i as u32));
    }
    scene.set_city(lots);
    light(&mut scene, [0.80, 0.70, 0.75], 0.2, 16.5);
    settle(&mut scene);
    let mut before = Framebuffer::new(W, H);
    scene.composite(&mut before);
    assert!(scene.set_weather(wet()));
    let mut worst = 0usize;
    let mut ticks = 0;
    let mut now = Framebuffer::new(W, H);
    while scene.rebuild_progress().is_some() && ticks < 4000 {
        scene.shadow_tick(0.05);
        ticks += 1;
        if scene.rebuild_progress().is_some() {
            scene.composite(&mut now);
            // (The upper half: the land line and the towers above it. Lower down a tree can blink
            // mid-pass, as the canopies are depth-tested against the live layer: a known, smaller fault.)
            let diff: Vec<usize> = (0..W * H / 2).filter(|&i| now.px()[i] != before.px()[i]).collect();
            if std::env::var("B269_DBG").is_ok() && !diff.is_empty() {
                let (ys, xs): (Vec<usize>, Vec<usize>) = diff.iter().map(|&i| (i / W, i % W)).unzip();
                eprintln!("tick {ticks} progress {:?}: {} px, rows {}..{}, cols {}..{}, e.g. {:08x} -> {:08x}", scene.rebuild_progress(), diff.len(), ys.iter().min().unwrap(), ys.iter().max().unwrap(), xs.iter().min().unwrap(), xs.iter().max().unwrap(), before.px()[diff[0]], now.px()[diff[0]]);
            }
            worst = worst.max(diff.len());
        }
    }
    eprintln!("pass ticks {ticks}, worst frame change mid-pass {worst} px");
    assert!(ticks > 2, "the pass must take several ticks");
    assert_eq!(worst, 0, "the frame changed by {worst} px while the static layer was half drawn");
}
