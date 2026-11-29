//! B167/D156: the ground's light is continuous across re-bake moments.
//!
//! Every path that writes the tinted static layer — the whole-layer pass, the
//! band-at-a-time job (B67) and the dirty-rect flush's patch (B13/B34) — must
//! land the same colour for the same light, or a rectangle patched (or sliced)
//! at another moment shows against its neighbours: the dark and light ground
//! blocks at dusk. These tests compare each writer with a reference built by
//! the whole-layer pass at the same light, so the seam tolerance is what one
//! 8-bit rounding step allows, not the old ~14-level grade miss.

use map::{Kind, Prop, Tile, TileMap, world_for_viewport};
use render::light::LightState;
use render::{Scene, SceneConfig, SceneMode};

const W: usize = 640;
const H: usize = 380;
const TOL: u32 = 2;

/// A flat grass field with a grid of trees (so ground, canopy and built tags
/// are all in play), lit by the given light.
fn grove(ambient: [f32; 3]) -> Scene {
    let vp = world_for_viewport(W as i32, H as i32);
    let mut map = TileMap::fill(vp.w, vp.h, Tile::flat(2), 5);
    for y in 0..map.h {
        for x in 0..map.w {
            let t = map.at(x, y);
            let plant = x % 3 == 1 && y % 3 == 1 && x > 3 && y > 3 && x < map.w - 3 && y < map.h - 3;
            let prop = if plant {
                Prop::Tree
                    { species: map::TreeSpecies::Oak, size: 1, variant: ((x * 7 + y * 13) & 3) as u8 }
            } else {
                Prop::None
            };
            map.set(x, y, Tile { kind: Kind::Grass, prop, ..t });
        }
    }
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
        // No sky band: no distance haze. The grade and the evening cast are the
        // state the patch used to miss, so the test keeps the haze out of the
        // comparison.
        0.0,
    );
    let mut ls = LightState::default();
    ls.ambient = ambient;
    ls.hour = 21.0;
    scene.set_async_shadow(false);
    scene.set_light_state(ls);
    while scene.shadow_tick(1.0) {}
    scene.flush_dirty();
    scene
}

/// Evening light: the tint's luminance sits where both the B104e land cast and
/// the B136 night grade are active at the same time.
const DUSK: [f32; 3] = [0.50, 0.32, 0.38];

/// The worst per-pixel difference between two tinted layers.
fn worst(a: &[render::palette::Color], b: &[render::palette::Color]) -> u32 {
    let mut w = 0u32;
    let mut first_at = None;
    for (i, (pa, pb)) in a.iter().zip(b.iter()).enumerate() {
        let d = (render::palette::r(*pa) as i32 - render::palette::r(*pb) as i32)
            .abs()
            .max((render::palette::g(*pa) as i32 - render::palette::g(*pb) as i32).abs())
            .max((render::palette::b(*pa) as i32 - render::palette::b(*pb) as i32).abs());
        if d as u32 > w {
            w = d as u32;
            first_at = Some(i);
        }
    }
    if let Some(i) = first_at {
        eprintln!("  worst {w} at index {i}");
    }
    w
}

/// B167: a rectangle the dirty-rect flush re-tinted shows nothing against the
/// same scene whose whole layer was re-tinted in one pass: no rectangle may
/// differ from its neighbour because it was patched at another moment.
#[test]
fn flush_patch_matches_the_full_retint() {
    let mut scene = grove(DUSK);
    let reference = scene.tinted_px().to_vec();
    // Patch a wide block of tiles the way a street or city patch does — two
    // disjoint clusters, so abutting-rect merges and lone tiles both run.
    let mut dirtied = 0;
    for (x0, y0) in [(6, 6), (20, 9)] {
        for y in y0..y0 + 9 {
            for x in x0..x0 + 12 {
                if scene.dirty_tile(x, y).area() > 0 {
                    dirtied += 1;
                }
            }
        }
    }
    assert!(dirtied > 0, "the patched tiles must lie inside the frame");
    scene.flush_dirty();
    let w = worst(&reference, scene.tinted_px());
    assert!(
        w <= TOL,
        "a patched rectangle differs from its neighbours by {w} levels (tolerance {TOL})"
    );
}

/// B167: a re-tint sliced into row bands (the wallpaper's way) lands the same
/// layer as the whole-layer pass, with dirty-rect patches interleaved the way
/// the presenter's loops do: no band may differ from its neighbour.
#[test]
fn retint_bands_and_interleaved_patches_match_the_full_retint() {
    let mut full = grove(DUSK);
    let mut sliced = grove(DUSK);
    let mut patches = vec![8usize, 28usize, 52usize];
    let step: [f32; 3] = [0.515, 0.33, 0.395];
    let mut ls = LightState::default();
    ls.ambient = step;
    ls.hour = 21.0;
    full.set_async_shadow(false);
    full.set_light_state(ls);
    while full.shadow_tick(1.0) {}
    full.flush_dirty();

    sliced.set_async_shadow(true);
    sliced.set_light_state(ls);
    let dt = 1.0 / 30.0;
    let mut frames = 0;
    while sliced.shadow_tick(dt) {
        frames += 1;
        // The wallpaper flushes what the sim changed while the band job runs.
        if frames % 9 == 0 {
            let y0 = match patches.pop() {
                Some(y) => y,
                None => 10,
            } as i32;
            for y in y0..y0 + 6 {
                for x in 8..20 {
                    sliced.dirty_tile(x, y);
                }
            }
            sliced.flush_dirty();
        }
    }
    sliced.flush_dirty();
    let w = worst(full.tinted_px(), sliced.tinted_px());
    assert!(
        w <= TOL,
        "the sliced re-tint differs from the whole-layer pass by {w} levels (tolerance {TOL})"
    );
    assert!(frames > 1, "the band job must actually take more than one frame");
}

/// B167/D157: while the band job fills the off-screen layer, the layer on
/// screen must not change at all — no band may be half at the new light, so no
/// seam can sweep down the picture (the owner's "update line").
#[test]
fn no_band_shows_while_the_retint_job_runs() {
    let mut scene = grove(DUSK);
    let mut ls = LightState::default();
    // A big step, the way a fast pace or a weather change moves the light: if
    // any part of the layer were written in place, this is where it would show.
    ls.ambient = [0.24, 0.16, 0.30];
    ls.hour = 22.0;
    scene.set_async_shadow(true);
    let before = scene.tinted_px().to_vec();
    scene.set_light_state(ls);
    let dt = 1.0 / 30.0;
    let mut partial = 0;
    loop {
        // The job is mid-flight for these frames: the visible layer is still the
        // old light, every row of it, so neighbouring rows cannot meet at
        // different lights.
        if scene.retint_pending() {
            assert_eq!(
                scene.tinted_px(),
                &before[..],
                "the layer on screen changed while the re-tint was only part-way"
            );
            partial += 1;
        }
        if !scene.shadow_tick(dt) {
            break;
        }
    }
    assert!(partial > 1, "the job must take more than one frame at this size");
    // Once the job is done the whole layer is at the new light, in one step.
    assert_ne!(scene.tinted_px(), &before[..], "the published layer must take the new light");
    assert!(!scene.retint_pending(), "the job must have finished");
}

// --- B167 r2/D157: the band and the ground are one picture ------------------

/// A 20 px sky band over the grove, so the band, the far shore the band carries
/// and the land under it are all in the frame.
const SKY_FRAC: f32 = 0.12;

fn banded(ambient: [f32; 3], sky_colour: render::palette::Color) -> Scene {
    let vp = world_for_viewport(W as i32, H as i32);
    let mut map = TileMap::fill(vp.w, vp.h, Tile::flat(2), 5);
    for y in 0..map.h {
        for x in 0..map.w {
            let t = map.at(x, y);
            // A canopy or two: the composite draws trees per frame from the
            // tint, so a test that only had bare ground would miss a canopy
            // changing colour before the ground under it.
            let plant = x % 5 == 2 && y % 5 == 2 && x > 3 && y > 1 && x < map.w - 3 && y < map.h - 3;
            let prop = if plant {
                Prop::Tree {
                    species: map::TreeSpecies::Oak,
                    size: 1,
                    variant: ((x * 7 + y * 13) & 3) as u8,
                }
            } else {
                Prop::None
            };
            map.set(x, y, Tile { kind: Kind::Grass, prop, ..t });
        }
    }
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
        SKY_FRAC,
    );
    // B183: the ease is measured through the band's mean light, so the band
    // keeps its flat colour (no far plain recoloured from the land).
    scene.set_far_plain_regrade(false);
    let mut sky = render::framebuffer::Framebuffer::new(W, scene.sky_height());
    sky.clear(sky_colour);
    scene.set_sky(sky);
    let mut ls = LightState::default();
    ls.ambient = ambient;
    ls.hour = 21.0;
    scene.set_async_shadow(false);
    scene.set_light_state(ls);
    while scene.shadow_tick(1.0) {}
    scene.flush_dirty();
    scene
}

/// Mean luminance of rows `y0..y1` in a composited frame.
fn mean_lum(fb: &render::framebuffer::Framebuffer, y0: usize, y1: usize) -> f64 {
    let w = fb.w;
    let mut sum = 0.0f64;
    let mut n = 0usize;
    for y in y0..y1.min(fb.h) {
        for x in (0..w).step_by(3) {
            let p = fb.px()[y * w + x];
            sum += 0.30 * render::palette::r(p) as f64
                + 0.59 * render::palette::g(p) as f64
                + 0.11 * render::palette::b(p) as f64;
            n += 1;
        }
    }
    sum / n.max(1) as f64
}

/// B167 r2/D157: a band that arrives while the ground is baking is held, goes
/// on in the same frame as the new ground layer, and the whole picture eases
/// from one light to the next over ~1.5 s — the horizon can never be at another
/// hour than the land under it.
#[test]
fn the_band_and_the_ground_publish_and_ease_together() {
    use render::palette;
    let light_sky = palette::rgb(0xE8, 0xDF, 0xC4);
    let night_sky = palette::rgb(0x1C, 0x24, 0x40);
    let mut scene = banded([0.94, 0.90, 0.86], light_sky);
    let sky_h = scene.sky_height();
    assert!(sky_h > 0);

    let mut before = render::framebuffer::Framebuffer::new(W, H);
    scene.composite(&mut before);
    let ground_y = H - 24;
    let old_band = mean_lum(&before, 0, sky_h);
    let old_land = mean_lum(&before, ground_y, H);
    // The same picture at the new light, baked outright: the reference the ease
    // has to land on (one dive from 0 to 1, no job, no fade).
    let mut ref_fb = render::framebuffer::Framebuffer::new(W, H);
    banded([0.20, 0.24, 0.40], night_sky).composite(&mut ref_fb);
    let night_band_ref = mean_lum(&ref_fb, 0, sky_h);
    let night_land_ref = mean_lum(&ref_fb, ground_y, H);

    // The wallpaper's order at a light step: the light, then the new band.
    scene.set_async_shadow(true);
    let mut ls = LightState::default();
    ls.ambient = [0.20, 0.24, 0.40];
    ls.hour = 21.0;
    scene.set_light_state(ls);
    let mut sky = render::framebuffer::Framebuffer::new(W, sky_h);
    sky.clear(night_sky);
    scene.set_sky(sky);

    // While the ground bakes, nothing on screen may move — least of all the
    // band, which used to jump a whole step ahead of the land.
    let mut frame = render::framebuffer::Framebuffer::new(W, H);
    let mut partial = 0;
    let dt = 1.0 / 30.0;
    let mut published_at = None;
    loop {
        if scene.retint_pending() {
            scene.composite(&mut frame);
            assert_eq!(
                frame.px(),
                before.px(),
                "the band or the ground changed while the ground was only part-way baked"
            );
            partial += 1;
        }
        scene.shadow_tick(dt);
        if !scene.retint_pending() {
            // The publish frame itself is composited below; stop here so the
            // ease is measured from its first frame.
            published_at = Some(partial);
            break;
        }
    }
    assert!(partial > 1, "the job must take more than one frame at this size");

    // The publish frame is the first frame of the ease: band and land are both
    // still at (within a frame of) the old light, together, so nothing jumps.
    scene.composite(&mut frame);
    let pub_band = mean_lum(&frame, 0, sky_h);
    let pub_land = mean_lum(&frame, ground_y, H);
    let pub_band_frac = (old_band - pub_band) / (old_band - night_band_ref);
    let pub_land_frac = (old_land - pub_land) / (old_land - night_land_ref);
    assert!(
        pub_band_frac < 0.08 && pub_land_frac < 0.08,
        "the publish frame jumped to {pub_band_frac:.2}/{pub_land_frac:.2} of the step"
    );
    assert!(
        (pub_band_frac - pub_land_frac).abs() < 0.08,
        "the band ({pub_band_frac:.2}) and the land ({pub_land_frac:.2}) left the old light at different speeds"
    );

    // The ease: every frame sits at the *same* fraction of the step for the
    // band and for the land, so no row along the land line can meet another
    // light. And it takes about a second and a half, not a third of a second.
    let mut fades = 0;
    let mut last_frac = 0.0f64;
    let dt = 1.0 / 30.0;
    let mut band_frac = 0.0;
    // B167 r3: no sprite in the haze zone may change by more than the ease's own
    // step from one frame to the next (the far canopies once flashed to full,
    // unhazed colour for a frame at the publish).
    let hz_rows = (sky_h + 60).min(H);
    let mut prev_frame = frame.clone();
    let mut worst_jump = 0i32;
    let jump = |a: &render::framebuffer::Framebuffer, b: &render::framebuffer::Framebuffer| -> i32 {
        let mut m = 0i32;
        for i in 0..a.w * hz_rows {
            let (p, q) = (a.px()[i], b.px()[i]);
            for sh in [16u32, 8, 0] {
                let d = (((p >> sh) & 255) as i32 - ((q >> sh) & 255) as i32).abs();
                m = m.max(d);
            }
        }
        m
    };
    worst_jump = worst_jump.max(jump(&before, &frame));
    while !scene.tint_settled() {
        scene.shadow_tick(dt);
        scene.composite(&mut frame);
        worst_jump = worst_jump.max(jump(&prev_frame, &frame));
        prev_frame = frame.clone();
        let band_now = mean_lum(&frame, 0, sky_h);
        let land_now = mean_lum(&frame, ground_y, H);
        band_frac = (old_band - band_now) / (old_band - night_band_ref);
        let land_frac = (old_land - land_now) / (old_land - night_land_ref);
        assert!(
            (band_frac - land_frac).abs() < 0.08,
            "band eased to {band_frac:.2} of the step while the land is at {land_frac:.2}: a seam along the land line"
        );
        assert!(band_frac >= last_frac - 0.01, "the ease must not go backwards");
        last_frac = band_frac;
        fades += 1;
        assert!(fades < 600, "the ease must end");
    }
    eprintln!("worst per-frame jump above the land line: {worst_jump}");
    assert!(
        worst_jump <= 24,
        "a sprite above the land line jumped {worst_jump} levels in one frame (the ease step is a few)"
    );
    let seconds = fades as f64 * dt as f64;
    assert!(
        (1.0..=2.0).contains(&seconds),
        "the ease should take about 1.5 s, took {seconds:.2} s"
    );
    assert!(band_frac > 0.98, "the ease must land on the new light (got {band_frac:.2})");

    // And the settled frame really is the new light, band and land together.
    scene.composite(&mut frame);
    let settled_band = mean_lum(&frame, 0, sky_h);
    let settled_land = mean_lum(&frame, ground_y, H);
    assert!(
        (settled_band - night_band_ref).abs() < 2.0,
        "the settled band is {} but the new sky is {}",
        settled_band,
        night_band_ref
    );
    assert!(
        (settled_land - night_land_ref).abs() < 3.0,
        "the settled land is {} but the new light is {}",
        settled_land,
        night_land_ref
    );
}

/// B268: a new sky band arriving via `set_sky` while `async_shadow` is on must
/// wait in `sky_hold` and publish together with `retint_soft()`'s baked ground,
/// even when `retint_job` was idle when `set_sky` was called.
#[test]
fn set_sky_under_async_shadow_holds_band_until_ground_publishes() {
    let mut scene = grove([0.92, 0.90, 0.88]);
    // Give the scene a sky band so `far_plain` regrade and `sky_far_raw` are active.
    let sky_frac = 0.25f32;
    let vp = world_for_viewport(W as i32, H as i32);
    let mut map = TileMap::fill(vp.w, vp.h, Tile::flat(2), 5);
    for y in 0..map.h {
        for x in 0..map.w {
            let t = map.at(x, y);
            map.set(x, y, Tile { kind: Kind::Grass, ..t });
        }
    }
    let mut scene = Scene::from_map_with_sky(
        map,
        SceneConfig { width: W, height: H, seed: 5, mode: SceneMode::Sim, cars: 0, peds: 0, buildings: 0, rain: false },
        sky_frac,
    );
    let sky_h = scene.sky_height();
    let band = |c: u32| {
        let mut fb = render::framebuffer::Framebuffer::new(W, sky_h);
        fb.clear(c);
        fb
    };
    scene.set_async_shadow(false);
    scene.set_sky(band(render::palette::rgb(130, 175, 225)));
    while scene.shadow_tick(1.0) {}

    let mut before = render::framebuffer::Framebuffer::new(W, H);
    scene.composite(&mut before);

    scene.set_async_shadow(true);
    // Idle `retint_job` (`tint_fade == 1.0`), then a dimmer/warmer sky arrives.
    scene.set_sky(band(render::palette::rgb(75, 95, 145)));
    assert!(
        scene.retint_pending(),
        "set_sky should start a retint_job so far_ground & haze match"
    );
    let mut during = render::framebuffer::Framebuffer::new(W, H);
    scene.composite(&mut during);
    assert_eq!(
        during.px(),
        before.px(),
        "set_sky published the new sky band before retint_soft finished baking the ground"
    );
}
