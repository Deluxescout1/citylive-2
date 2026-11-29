//! B136: the night looks like night: darker ground, moon glints, fence shadows,
//! cloud shadows that keep a facade's hue.

use map::{Crop, Kind, Tile, TileMap};
use render::framebuffer::Framebuffer;
use render::iso::Camera;
use render::light::{LightState, Orb};
use render::palette;
use render::scene::{ground_night_of, Scene, SceneConfig, SceneMode};
use render::terrain::{glint_path, WaterLook};

const NIGHT_TINT: [f32; 3] = [0.18, 0.24, 0.62];

fn night(moon_alt: f64, illum: f32, cloud: f32) -> LightState {
    LightState {
        sun: Orb::new(-40.0, 0.0),
        moon: Orb::new(moon_alt, 140.0),
        moon_illum: illum,
        ambient: NIGHT_TINT,
        glow: 1.0,
        cloud,
        dir_strength: 0.1,
        hour: 22.0,
    }
}

fn scene_with(ls: LightState) -> Scene {
    let mut s = Scene::new(SceneConfig { width: 640, height: 360, seed: 7, mode: SceneMode::Sim, cars: 0, peds: 0, buildings: 0, rain: false });
    s.set_water_brightness(0.25);
    s.set_light_state(ls);
    s
}

#[test]
fn night_grass_is_darker_and_greyer_than_day() {
    let day = ground_night_of(&[1.0, 1.0, 0.99], &LightState::default());
    assert_eq!(day, (0.0, 0.0));
    let (dim, grey) = ground_night_of(&NIGHT_TINT, &night(-10.0, 0.0, 0.0));
    assert!(dim > 0.3 && grey > 0.4, "{dim} {grey}");
    let grass = palette::rgb(0x3c, 0x7a, 0x38);
    let out = render::scene::ground_grade(grass, dim, grey);
    let lum = |c| palette::r(c) as f32 * 0.3 + palette::g(c) as f32 * 0.55 + palette::b(c) as f32 * 0.15;
    assert!(lum(out) < lum(grass) * 0.7);
    // Greyer: the green channel leads the others by less.
    let lead = |c| palette::g(c) as f32 / palette::r(c).max(1) as f32;
    assert!(lead(out) < lead(grass));
}

#[test]
fn a_full_moon_lifts_the_ground_and_cloud_takes_it_back() {
    let new = ground_night_of(&NIGHT_TINT, &night(40.0, 0.0, 0.0));
    let full = ground_night_of(&NIGHT_TINT, &night(40.0, 1.0, 0.0));
    let veiled = ground_night_of(&NIGHT_TINT, &night(40.0, 1.0, 0.97));
    let down = ground_night_of(&NIGHT_TINT, &night(-20.0, 1.0, 0.0));
    assert!(full.0 < new.0, "full moon is brighter than new");
    assert!(veiled.0 > full.0, "overcast hides the moon");
    assert!((down.0 - new.0).abs() < 1e-6, "a set moon lights nothing");
}

#[test]
fn the_moon_glints_on_water_only_when_up_and_clear() {
    let glint = |ls: LightState, cloud: f32| {
        let mut s = scene_with(ls);
        s.set_weather(render::terrain::WeatherLook { cloud, ..Default::default() });
        s.set_light_state(ls);
        s.water_glint()
    };
    assert!(glint(night(35.0, 1.0, 0.0), 0.0) > 0.3, "clear full moon glints");
    assert_eq!(glint(night(-12.0, 1.0, 0.0), 0.0), 0.0, "moon down: none");
    assert!(glint(night(35.0, 1.0, 0.97), 0.97) < 0.02, "overcast: none");
    // The path is a column under the moon, not the whole sea.
    let look = WaterLook { glint: 0.9, glint_x: 300.0, ..Default::default() };
    assert!(glint_path(&look, (300.0, 300.0)) > 0.5);
    assert_eq!(glint_path(&look, (3000.0, 300.0)), 0.0);
    assert_eq!(glint_path(&WaterLook::default(), (300.0, 300.0)), 0.0);
}

#[test]
fn a_fence_line_casts_a_shadow_and_a_hedge_a_darker_one() {
    let mut m = map::generate(3, 40, 40);
    for y in 0..40 {
        for x in 0..40 {
            m.set(x, y, Tile::new(3, Kind::Grass));
        }
    }
    for y in 10..14 {
        for x in 10..14 {
            let mut t = Tile::new(3, Kind::Field);
            map::set_crop(&mut t.aux, Crop::Pasture);
            m.set(x, y, t);
        }
    }
    let cam = Camera::new(0, 0);
    let mut posts = Vec::new();
    render::terrain::field_edge_posts(&m, &cam, &mut posts);
    assert!(posts.len() > 20, "a fenced pasture has edge posts");
    assert!(posts.iter().all(|p| p.2 > 3.0 && p.3 > 0.0));
    // Lay them on a plane under a morning sun.
    let ls = LightState { sun: Orb::new(25.0, 90.0), dir_strength: 1.0, ..Default::default() };
    let c = ls.caster().unwrap();
    let (w, h) = (2400, 1200);
    let mut layer = Framebuffer::new(w, h);
    for p in layer.px_mut().iter_mut() {
        *p = palette::with_alpha(palette::rgb(60, 120, 60), 0xFF);
    }
    let mut plane = vec![0u8; w * h];
    let shifted: Vec<_> = posts.iter().map(|p| (p.0 + 1200.0, p.1 + 300.0, p.2, p.3)).collect();
    render::shadow::stamp_posts_w(&mut plane, &layer, &c, &shifted);
    assert!(plane.iter().filter(|&&v| v > 0).count() > 100, "the fence throws a shadow");
    // A wall (solidity 1) shades harder than a rail fence (0.5).
    let mut p1 = vec![0u8; w * h];
    let mut p2 = vec![0u8; w * h];
    render::shadow::stamp_posts_w(&mut p1, &layer, &c, &[(900.0, 600.0, 8.0, 1.0)]);
    render::shadow::stamp_posts_w(&mut p2, &layer, &c, &[(900.0, 600.0, 8.0, 0.5)]);
    assert!(p1.iter().max() > p2.iter().max());
}

/// B136b: the moon's path on a lake is a few broad rows of light, not a sheet
/// of 1 px hairs. One lake tile under the moon, night: some column of it must
/// hold at least two *stacked* pale rows.
#[test]
fn the_moon_path_is_broad_rows_not_hairs() {
    use render::iso::Camera;
    use render::terrain::WaterLook;
    // A real map: the water class is a grid of its own, so a tile set by hand
    // is dry ground to the water pass.
    let m = map::generate(21, 60, 60);
    let mut tile = None;
    for y in 0..m.h {
        for x in 0..m.w {
            if matches!(m.water_kind(x, y), map::WaterKind::Lake | map::WaterKind::Sea) {
                tile = Some((x, y));
                break;
            }
        }
        if tile.is_some() {
            break;
        }
    }
    let (wx, wy) = tile.expect("the map has water");
    let (x, y) = (wx + 1, wy + 1);
    // Put the tile in the middle of the test frame (and the moon's column over
    // it: `glint_x` is the column the sheet is drawn under).
    let c0 = Camera::new(0, 0);
    let pc = c0.corners(x, y, [0.0; 4]);
    let mid = ((pc[0].0 + pc[2].0) * 0.5, (pc[0].1 + pc[2].1) * 0.5);
    let cam = Camera::new((100.0 - mid.0) as i32, (100.0 - mid.1) as i32);
    let look = WaterLook {
        anim: true,
        brightness: 0.06,
        glint: 1.0,
        glint_x: 100.0,
        glint_c: palette::rgb(0xdc, 0xe6, 0xff),
        ..Default::default()
    };
    let mut fb = Framebuffer::new(200, 200);
    let base = palette::rgb(0x14, 0x22, 0x3c);
    for px in fb.px_mut().iter_mut() {
        *px = palette::with_alpha(base, 0xFF);
    }
    for (dx, dy) in [(0i32, 0i32), (-1, 0), (1, 0), (0, -1), (0, 1)] {
        render::terrain::water_overlay(&mut fb, &cam, &m, &look, x + dx, y + dy);
    }
    let lit = |x: i32, y: i32| {
        let c = fb.px()[y as usize * fb.w + x as usize];
        palette::b(c) as i32 > palette::b(base) as i32 + 10
    };
    let mut stacked = 0;
    let mut rows = 0;
    for x in 0..fb.w as i32 {
        for y in 1..fb.h as i32 {
            if lit(x, y) && lit(x, y - 1) {
                stacked += 1;
            }
        }
        if (0..fb.h as i32).any(|y| lit(x, y)) {
            rows += 1;
        }
    }
    assert!(rows > 8, "the moon path lights some water ({rows} columns)");
    assert!(stacked > rows, "the rows are 2 px broad, not 1 px hairs ({stacked} stacked of {rows} columns)");
}

/// B136b: overcast is a notch lighter than B136's starlight floor — dark, not
/// black (the owner: realism, not black).
#[test]
fn a_moonless_night_is_dark_but_not_black() {
    let (dim, grey) = ground_night_of(&NIGHT_TINT, &night(-20.0, 0.0, 0.97));
    assert!(dim < 0.34 && dim > 0.28, "{dim}");
    assert!(grey < 0.48 && grey > 0.42, "{grey}");
}

/// B136b: a lot's own fence (a front garden's wall, hedge or picket) is handed
/// over by the kit as a rect and laid on the shadow plane like any other fence,
/// so it throws the hour's shadow. The kit's own art is a placeholder here: what
/// is under test is the run the builder exports, not the sprite.
#[test]
fn a_lot_fence_casts_a_shadow() {
    use render::city::{CityObj, ObjKind, Stage};
    use render::framebuffer::Framebuffer;
    use render::scene::{FenceRun, KitPixels, KitSprite};
    use render::{Scene, SceneConfig, SceneMode};

    let build = |with_fence: bool| -> Vec<u8> {
        const W: usize = 420;
        const H: usize = 280;
        let vp = map::world_for_viewport(W as i32, H as i32);
        let mut m = TileMap::fill(vp.w, vp.h, Tile::flat(2), 5);
        for y in 0..m.h {
            for x in 0..m.w {
                let t = m.at(x, y);
                m.set(x, y, Tile { kind: Kind::Grass, ..t });
            }
        }
        let mut s = Scene::from_map_with_sky(
            m,
            SceneConfig { width: W, height: H, seed: 5, mode: SceneMode::Sim, cars: 0, peds: 0, buildings: 0, rain: false },
            0.0,
        );
        // The plot at the middle of the band (the camera, not the map, decides
        // where that is).
        let cam = s.camera();
        let u = (W as f32 * 0.5 - cam.ox as f32) / map::iso_consts::half_w() as f32;
        let v = (H as f32 * 0.55 - cam.oy as f32) / map::iso_consts::half_h() as f32;
        let (cx, cy) = (((u + v) * 0.5) as i32 - 1, ((v - u) * 0.5) as i32 - 1);
        // A 2x2 plot with a low house on it and, along its front edge, a hedge.
        let (w, h) = (100usize, 110usize);
        let mut px = vec![0u32; w * h];
        for j in 22..h {
            for i in 10..w - 10 {
                px[j * w + i] = 0xFF00_0000 | 0x00c0_5a_3c;
            }
        }
        let k = KitSprite {
            w,
            h,
            ox: 50,
            oy: 22,
            px: std::sync::Arc::new(KitPixels::from_colors(&px)),
            top: 40,
            foot: [0.1, 0.1, 1.9, 1.9],
            roof: None,
            deck: None,
            lights: Vec::new(),
            panes: Vec::new(),
            surf: Vec::new(),
            fences: if with_fence {
                vec![FenceRun { x0: 0.05, y0: 1.86, x1: 1.95, y1: 1.9, h: 17.0, solid: 1.0 }]
            } else {
                Vec::new()
            },
            face_top: [0, 0],
        };
        let o = CityObj {
            x: cx,
            y: cy,
            w: 2,
            h: 2,
            level: 2,
            kind: ObjKind::House,
            storeys: 2,
            style: 0,
            stage: Stage::Finished,
            seed: 3,
            front: 0,
            t: 0.0,
            kit: 1,
            wear: Default::default(),
            driveway: 0,
            arch: 0,
        };
        s.set_city_with_sprites(vec![k], vec![o]);
        let mut ls = LightState { sun: Orb::new(22.0, 90.0), dir_strength: 1.0, ambient: [1.0; 3], ..Default::default() };
        ls.cloud = 0.0;
        s.set_light_state(ls);
        while s.shadow_tick(1.0) {}
        s.shadow_plane().to_vec()
    };
    let plain = build(false);
    let fenced = build(true);
    let ink = |p: &[u8]| p.iter().map(|&v| v as u64).sum::<u64>();
    let diff = plain.iter().zip(&fenced).filter(|(a, b)| a != b).count();
    let gain: i64 = ink(&fenced) as i64 - ink(&plain) as i64;
    eprintln!("fence: {diff} px differ, ink {gain:+}");
    // A fence is knee to shoulder high, so its shadow is a thin line, not a
    // band: it darkens a few pixels of the ground beside it.
    assert!(diff >= 4, "the lot's fence adds a shadow ({diff} px differ)");
    assert!(gain > 0, "the fence's shadow lands on the ground ({gain:+})");
}

/// B255: setting the sky band before the night light must still grade the far
/// plain and its haze row into the near ground's night luminance range, matching
/// the light-before-sky order.
#[test]
fn far_field_takes_the_night_grade_regardless_of_call_order() {
    use render::framebuffer::Framebuffer;
    use render::horizon::Horizon;
    use render::{Scene, SceneConfig, SceneMode};

    const W: usize = 640;
    const H: usize = 360;
    const SKY: f32 = 0.30;
    let make = |sky_first: bool| {
        let land_h = (H as f32 * (1.0 - SKY)) as i32;
        let vp = map::world_for_viewport(W as i32, land_h);
        let mut m = TileMap::fill(vp.w, vp.h, Tile::flat(2), 5);
        for y in 0..m.h {
            for x in 0..m.w {
                let t = m.at(x, y);
                m.set(x, y, Tile { kind: Kind::Grass, ..t });
            }
        }
        let mut s = Scene::from_map_with_sky(
            m,
            SceneConfig { width: W, height: H, seed: 18, mode: SceneMode::Sim, cars: 0, peds: 0, buildings: 0, rain: false },
            SKY,
        );
        let sky_h = s.sky_height();
        let fg = render::horizon::far_ground_h(sky_h as i32) as usize;
        let mut sky = Framebuffer::new(W, sky_h);
        for y in 0..sky_h {
            for x in 0..W {
                sky.px_mut()[y * W + x] = if y + fg >= sky_h {
                    palette::rgb(96, 128, 64)
                } else {
                    palette::rgb(16, 22, 48)
                };
            }
        }
        let ls = night(20.0, 0.4, 0.2);
        s.set_horizon_air(palette::rgb(8, 12, 34));
        if sky_first {
            s.set_sky(sky);
            s.set_light_state(ls);
        } else {
            s.set_light_state(ls);
            s.set_sky(sky);
        }
        (s, sky_h)
    };

    let (s_sky_first, sky_h) = make(true);
    let (s_light_first, _) = make(false);
    let mut fb_a = Framebuffer::new(W, H);
    let mut fb_b = Framebuffer::new(W, H);
    s_sky_first.composite(&mut fb_a);
    s_light_first.composite(&mut fb_b);
    if s_sky_first.horizon() != Horizon::Coast {
        assert_eq!(fb_a.px(), fb_b.px(), "sky->light and light->sky must match");
        let lum = |c: palette::Color| {
            0.2126 * palette::r(c) as f32 + 0.7152 * palette::g(c) as f32 + 0.0722 * palette::b(c) as f32
        };
        let band_lum = lum(fb_a.px()[(sky_h - 4) * W + W / 2]);
        let near_lum = lum(fb_a.px()[(H - 40) * W + W / 2]);
        assert!(
            band_lum <= near_lum * 1.35 + 4.0,
            "far field band_lum {band_lum:.1} must stay in near night range ({near_lum:.1})"
        );
    }
}
