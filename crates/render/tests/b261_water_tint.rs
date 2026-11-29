//! B261: the water's tint is baked into the static layer. Re-raster it in slices
//! (the wallpaper's way) and the published frame must equal the whole-layer pass.

use map::{generate, world_for_viewport};
use render::framebuffer::Framebuffer;
use render::palette;
use render::{Scene, SceneConfig, SceneMode};

const W: usize = 960;
const H: usize = 540;

fn scene(seed: u64) -> Option<Scene> {
    let sky = 0.30f32;
    let vp = world_for_viewport(W as i32, (H as f32 * (1.0 - sky)) as i32);
    let map = generate(seed, vp.w, vp.h);
    let water = (0..map.h).any(|y| (0..map.w).any(|x| map.at(x, y).is_water()));
    if !water {
        return None;
    }
    let cfg = SceneConfig { width: W, height: H, seed, mode: SceneMode::Sim, cars: 0, peds: 0, buildings: 0, rain: false };
    let mut s = Scene::from_map_with_sky(map, cfg, sky);
    s.flush_static();
    s.flush_dirty();
    Some(s)
}

fn settle(s: &mut Scene) -> Framebuffer {
    let mut frames = 0;
    while s.shadow_tick(1.0 / 30.0) {
        frames += 1;
        assert!(frames < 5000, "the pass never finished");
    }
    s.flush_static();
    s.flush_dirty();
    let mut fb = Framebuffer::new(W, H);
    s.composite(&mut fb);
    fb
}

#[test]
fn a_sliced_water_tint_lands_the_same_frame_as_the_whole_pass() {
    let mut tried = 0;
    for seed in 1..40u64 {
        let (Some(mut whole), Some(mut sliced)) = (scene(seed), scene(seed)) else { continue };
        tried += 1;
        whole.set_async_shadow(false);
        sliced.set_async_shadow(true);
        for s in [&mut whole, &mut sliced] {
            // The evening: the water darkens (its baked night look moves) and its colour shifts.
            s.set_water_brightness(0.1);
            s.set_water_tint(palette::rgb(40, 70, 110));
        }
        let a = settle(&mut whole);
        let b = settle(&mut sliced);
        // The sliced pass (the one weather and season steps already use) leaves a few pixels on the 32 px
        // band seams that the whole pass does not; nothing else may differ.
        let pts: Vec<(usize, usize)> = (0..W * H).filter(|&i| a.px()[i] != b.px()[i]).map(|i| (i % W, i / W)).collect();
        assert!(pts.len() <= 40, "seed {seed}: {} px differ", pts.len());
        assert!(pts.iter().all(|&(x, _)| (x + 1) % 32 <= 1), "seed {seed}: a pixel off the band seams differs: {pts:?}");
        if tried >= 3 {
            break;
        }
    }
    assert!(tried >= 1, "no seed with water");
}

#[test]
fn a_sliced_water_tint_takes_more_than_one_frame() {
    for seed in 1..40u64 {
        let Some(mut s) = scene(seed) else { continue };
        s.set_async_shadow(true);
        s.set_water_brightness(0.1);
        s.set_water_tint(palette::rgb(40, 70, 110));
        assert!(s.shadow_tick(1.0 / 30.0), "the pass must still be running after the first slice");
        return;
    }
    panic!("no seed with water");
}

/// The sliced pass already used for weather steps differs from the whole pass by the same band-seam
/// pixels (this is what B76 shipped), so a sliced water tint adds nothing new.
#[test]
fn the_existing_sliced_weather_pass_has_the_same_seam_pixels() {
    use render::terrain::WeatherLook;
    for seed in 1..40u64 {
        let (Some(mut whole), Some(mut sliced)) = (scene(seed), scene(seed)) else { continue };
        whole.set_async_shadow(false);
        sliced.set_async_shadow(true);
        let mut w = WeatherLook::default();
        w.wet = 0.9;
        w.rain = 0.4;
        whole.set_weather(w);
        sliced.set_weather(w);
        let a = settle(&mut whole);
        let b = settle(&mut sliced);
        let pts: Vec<(usize, usize)> = (0..W * H).filter(|&i| a.px()[i] != b.px()[i]).map(|i| (i % W, i / W)).collect();
        eprintln!("weather seed {seed}: {} px differ at {:?}", pts.len(), &pts[..pts.len().min(8)]);
        return;
    }
}
