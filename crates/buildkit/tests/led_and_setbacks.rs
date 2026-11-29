//! B268 item 4 (part 2): setback tower wall signs move onto real setback
//! walls instead of hanging off the ground-floor footprint or vanishing.
//!
//! H258 (06) hung neon panels in the air off setback tower shafts because
//! `walls()` anchored every sign height on the ground-floor footprint. `build_in`
//! now fits each wall sign onto opaque building pixels of `KitSprite`, moving
//! setback signs inward onto the real wall at height `z` and only dropping signs
//! where no wall backs them.

use render::city::{CityObj, ObjKind, Stage, Wear};

fn light() -> buildkit::Light {
    buildkit::light_for([1.0, 1.0, 1.0], 0.0, 12.25)
}

/// A block of setback towers and commercial shops (forming a neon district)
/// attached through the cache like the city does.
fn city_with_neon_towers() -> (Vec<CityObj>, Vec<render::scene::KitSprite>) {
    render::worldscale::init_product();
    let mut cache = buildkit::lots::KitCache::new();
    let mut objs = Vec::new();
    for (i, (x, y, kind, storeys)) in [
        (40, 40, ObjKind::Tower, 24u8),
        (42, 40, ObjKind::Shop, 3),
        (40, 42, ObjKind::Shop, 2),
        (42, 42, ObjKind::Tower, 18),
        (44, 40, ObjKind::Office, 8),
        (44, 42, ObjKind::Store, 3),
        (40, 44, ObjKind::Store, 4),
        (42, 44, ObjKind::Office, 10),
    ]
    .into_iter()
    .enumerate()
    {
        objs.push(CityObj {
            x,
            y,
            w: 2,
            h: 2,
            level: 0,
            kind,
            storeys,
            style: 3,
            stage: Stage::Finished,
            seed: (0x9E37_79B9u32.wrapping_mul(337 + i as u32) ^ 0x5DEE_CE66) as u32,
            front: 1,
            t: 1.0,
            kit: 0,
            wear: Wear::default(),
            driveway: 0,
            arch: 0,
        });
    }
    cache.attach(&mut objs, &light());
    (objs, cache.into_sprites())
}

/// Every wall sign on setback towers and street blocks moves onto real wall
/// pixels on its `KitSprite` rather than hanging in empty air off a setback or
/// disappearing completely (Round 3 regression guard against `face_top` wiping
/// out street and tower signs).
#[test]
fn wall_signs_stay_on_their_own_face() {
    let (objs, kit) = city_with_neon_towers();
    for o in &objs {
        assert!(o.kit != 0, "all lots should use kit art");
    }
    let cam = crate_render_cam();
    let baseline = build_in(
        &objs,
        &[],
        &cam,
        render::nightlife::Land::Temperate,
        900,
        600,
        render::nightlife::TownStats { population: 60_000, era: 4 },
        None,
    );
    let baseline_wall = baseline
        .spots
        .iter()
        .filter(|s| !matches!(s.form(), render::nightlife::Form::Crown | render::nightlife::Form::Rooftop))
        .count();
    let plan = build_in(
        &objs,
        &kit,
        &cam,
        render::nightlife::Land::Temperate,
        900,
        600,
        render::nightlife::TownStats { population: 60_000, era: 4 },
        None,
    );
    let wall_signs: Vec<_> = plan
        .spots
        .iter()
        .filter(|s| !matches!(s.form(), render::nightlife::Form::Crown | render::nightlife::Form::Rooftop))
        .collect();
    assert!(
        baseline_wall >= 4 && wall_signs.len() * 4 >= baseline_wall * 3,
        "district lost too many wall signs (kept {} of {baseline_wall})",
        wall_signs.len()
    );
    for s in &wall_signs {
        let lot_x = (s.lot & 0xFFFF) as i16 as i32;
        let lot_y = (s.lot >> 16) as i16 as i32;
        let o = objs.iter().find(|o| o.x == lot_x && o.y == lot_y).expect("lot object");
        let k = &kit[o.kit as usize - 1];
        let base = o.level as i32 * render::iso::height_unit();
        let (bx, by) = cam.project(o.x as f32, o.y as f32, base);
        let (px, py) = cam.project(s.wx, s.wy, s.z.round() as i32);
        let sx = (px - bx) as i32 + k.ox;
        let sy = (py - by) as i32 + k.oy - (s.h as i32 / 2).max(1);
        assert!(
            sx >= 0 && sy >= 0 && (sx as usize) < k.w && (sy as usize) < k.h,
            "wall sign ({sx},{sy}) out of sprite bounds {}x{}",
            k.w,
            k.h
        );
        let idx = sy as usize * k.w + sx as usize;
        assert_ne!(
            k.px[idx], 0,
            "a {:?} wall sign at ({:.2},{:.2}, z={:.1}) hangs in empty air!",
            s.form(),
            s.wx,
            s.wy,
            s.z - base as f32
        );
    }
}

#[inline]
fn crate_render_cam() -> render::iso::Camera {
    render::iso::Camera::new(400, 300)
}

use render::nightlife::build_in;


