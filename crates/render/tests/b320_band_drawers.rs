//! B320: every drawer a composite reaches must work on a band (a window onto some rows of the
//! frame), not only on a whole frame.
//!
//! `composite_rects` cuts a frame's damage into bands and hands each worker a `Framebuffer`
//! window; a drawer that takes `px()`/`px_mut()` panics there (B269's assert). A band panic is
//! caught, and the frame is drawn again in one piece, so the *picture* stays right and only the
//! frame cost doubles — which is why this went out in v0.4.0 and only showed on the owner's tablet:
//! a 1280x853 frame (map 54x54) is small enough that the paint above a building is within the
//! band cut, and a fire (or a lightning flash) drew its light with `px_mut()`.
//!
//! So each test composites a whole frame (what a weather or light step damages) with a pool of
//! threads, and asserts that (a) no band pass panicked, and (b) the banded frame is the serial one
//! byte for byte.

use map::{generate, world_for_viewport};
use render::framebuffer::{Framebuffer, Rect};
use render::light::{LightState, Orb};
use render::par::Pool;
use render::rail::Kind as Rk;
use render::{Scene, SceneConfig, SceneMode};

/// the owner's tablet, T237: one head, 1280x853 (scale 2), a 54x54 map.
const W: usize = 1280;
const H: usize = 853;

fn night() -> LightState {
    let mut ls = LightState::default();
    ls.sun = Orb::new(-30.0, 200.0);
    ls.dir_strength = 0.1;
    ls.ambient = [0.25, 0.3, 0.6];
    ls.glow = 1.0;
    ls
}

fn scene(seed: u64) -> (Scene, i32, i32) {
    let vp = world_for_viewport(W as i32, (H as f32 * 0.7) as i32);
    let cfg = SceneConfig { width: W, height: H, seed, mode: SceneMode::Sim, cars: 8, peds: 12, buildings: 12, rain: false };
    let mut s = Scene::from_map_with_sky(generate(seed, vp.w, vp.h), cfg, 0.30);
    s.set_light_state(night());
    s.set_weather(render::terrain::WeatherLook { cloud: 0.8, wet: 0.5, wind_kmh: 20.0, ..Default::default() });
    s.set_clouds(0.8, 0.3);
    s.set_water_anim(true);
    // A few finished buildings in the middle of the map: a fire needs one to burn, and the
    // station and the boat test need a town for its shapes to have something to stand on.
    let cx = vp.w / 2;
    let cy = vp.h / 2;
    let block = |x: i32, y: i32, storeys: u8| render::CityObj {
        x,
        y,
        w: 3,
        h: 3,
        level: 0,
        kind: render::ObjKind::House,
        storeys,
        style: 0,
        stage: render::BuildStage::Finished,
        seed: 7,
        front: 0,
        t: 0.0,
        kit: 0,
        wear: Default::default(),
        driveway: 0,
        arch: 0,
    };
    s.set_city(vec![block(cx - 2, cy - 2, 3), block(cx + 1, cy - 2, 2), block(cx - 2, cy + 1, 2), block(cx + 1, cy + 1, 2)]);
    while s.shadow_tick(1.0) {}
    s.flush_static();
    s.flush_dirty();
    (s, vp.w, vp.h)
}

/// Composite the whole frame twice: once in one piece, once through the pool's bands. Returns the
/// band panics the parallel pass raised (0 when every drawer is band-safe).
fn composite_both(s: &Scene) -> u64 {
    let mut serial = Framebuffer::new(W, H);
    serial.px_mut().fill(0xFFFF_00FF);
    s.composite_rect(&mut serial, Rect::from_size(W, H));
    let mut banded = Framebuffer::new(W, H);
    banded.px_mut().fill(0xFFFF_00FF);
    let before = render::par::band_panics();
    let pool = Pool::new(4);
    assert!(pool.threads() > 1, "a one-thread pool would test nothing");
    s.composite_rects(&mut banded, &[Rect::from_size(W, H)], &pool);
    let failed = render::par::band_panics() - before;
    for (i, (a, b)) in serial.px().iter().zip(banded.px()).enumerate() {
        assert_eq!(
            a,
            b,
            "pixel {:?} differs between the serial frame and the banded one: {:08x} against {:08x}",
            (i % W, i / W),
            a,
            b
        );
    }
    failed
}

/// A fire's light on the ground, walls and roofs round it (`firelight::apply`) took `px_mut()`:
/// every frame of a burning building panicked one band and was drawn twice (T237's tablet).
#[test]
fn a_fire_lights_a_banded_frame() {
    let (mut s, _mw, _mh) = scene(3);
    // The fire burns a building the scene really has: its panes (and so the light's heat) come
    // from the static layer's own pixels. The tallest finished lot is the surest one.
    let o = s
        .city_objects()
        .iter()
        .filter(|o| o.stage == render::BuildStage::Finished && o.w >= 2 && o.h >= 2)
        .max_by_key(|o| (o.storeys, o.w * o.h))
        .copied()
        .expect("the test scene has a finished building");
    let fire = render::civic::FireLook {
        x: o.x,
        y: o.y,
        w: o.w,
        h: o.h,
        level: o.level,
        wall: 46,
        storeys: o.storeys.max(1),
        stage: 1,
        u: 0.4,
    };
    s.set_civic(render::civic::CivicLook {
        stat: Default::default(),
        dynamic: render::civic::CivicDyn { fires: vec![fire], ..Default::default() },
    });
    s.set_civic_clock(1.0);
    // The light must really be drawn, or this test proves nothing: a frame with it and one
    // without it differ.
    let mut with = Framebuffer::new(W, H);
    s.composite_rect(&mut with, Rect::from_size(W, H));
    s.set_fire_light(false);
    let mut without = Framebuffer::new(W, H);
    s.composite_rect(&mut without, Rect::from_size(W, H));
    s.set_fire_light(true);
    let lit = with.px().iter().zip(without.px()).filter(|(a, b)| a != b).count();
    assert!(lit > 400, "the fire's light reached only {lit} px: the test would not exercise it");
    let failed = composite_both(&s);
    assert_eq!(failed, 0, "a band pass panicked lighting the fire");
}

/// A boat at night (`boats::blit_night`) took `px_mut()`, and a sail in haze (`sail_px`) read
/// `px()`: both panicked in a band.
#[test]
fn boats_at_night_draw_into_a_band() {
    let (mut s, mw, mh) = scene(5);
    let kinds = [Rk::Boat, Rk::Ship, Rk::Ferry];
    let movers = (0..6)
        .map(|i| {
            let (x, y) = (2.0 + (mw as f32 - 4.0) * (i as f32 / 5.0), 3.0 + (mh as f32 - 8.0) * ((i * 3 % 5) as f32 / 4.0));
            render::rail::Body {
                x,
                y,
                dir: if i % 2 == 0 { (1.0, 0.0) } else { (0.0, 1.0) },
                kind: kinds[i % 3],
                cars: 0,
                trail: [(x - 1.0, y); 8],
                lift: 0,
                night: true,
                age: 2.0,
                set: (i % 3) as u8,
                phase: 0.3,
                hidden: 0,
                car: render::trains::CarLook {
                    model: render::trains::Model::from_code(0),
                    livery: 0,
                    flags: 0,
                },
                air: Default::default(),
            }
        })
        .collect();
    s.set_movers(movers);
    let failed = composite_both(&s);
    assert_eq!(failed, 0, "a band pass panicked drawing a boat at night");
}

/// A lightning flash (`draw_flash_light`) took `px_mut()`: a storm panicked every frame of it.
#[test]
fn a_lightning_flash_lights_a_banded_frame() {
    let (mut s, _, _) = scene(7);
    s.set_weather(render::terrain::WeatherLook { storm: 1.0, cloud: 0.95, wind_kmh: 40.0, wet: 0.8, ..Default::default() });
    // The flash needs its shadow masks and face plane baked (the storm's first seconds do that).
    for _ in 0..2000 {
        if s.flash_ready() {
            break;
        }
        s.shadow_tick(4.0);
    }
    assert!(s.flash_ready(), "the flash's masks did not bake");
    let mut air = render::Ambient::default();
    air.flash = 1.0;
    air.flash_kind = 0;
    air.flash_x = 300;
    s.set_ambient(&air, Rect::from_size(W, H));
    let failed = composite_both(&s);
    assert_eq!(failed, 0, "a band pass panicked lighting a flash");
}

/// The theme's halo (`theme::draw_halo_behind`) took `px()` and `px_mut()`: a kingdom's night
/// halo panicked in a band. (It is public, so it is checked on a window directly.)
#[test]
fn a_halo_lights_a_window() {
    let (w, h) = (240usize, 400usize);
    let cam = render::iso::Camera::new(120, 0);
    let halo = render::theme::Halo { x: 4.0, y: 4.0, level: 0, z: 10.0, r: 40.0, c: render::palette::rgb(0xff, 0xb4, 0x5a), k: 1.0 };
    let mut whole = Framebuffer::new(w, h);
    whole.px_mut().fill(0xFF20_2030);
    render::theme::draw_halo(&mut whole, &cam, &halo, 1.0);
    let mut banded = Framebuffer::new(w, h);
    banded.px_mut().fill(0xFF20_2030);
    {
        let px = banded.px_mut();
        let band = 200;
        let (top, _) = px.split_at_mut(band * w);
        Framebuffer::with_window(w, h, 0, top, |win| render::theme::draw_halo(win, &cam, &halo, 1.0));
    }
    // The band's own rows are the serial frame's; below them nothing was drawn (they are not its
    // rows, and the halo does not reach there).
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            if y < 200 {
                assert_eq!(whole.px()[i], banded.px()[i], "({x},{y}): the window differs from the frame");
            } else {
                assert_eq!(banded.px()[i], 0xFF20_2030, "({x},{y}): drawn outside the window's rows");
            }
        }
    }
}
