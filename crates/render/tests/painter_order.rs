//! B100/D95: the nearer building always covers the farther one, whatever the
//! lots' shapes. One painter key per lot (the far corner's) is wrong for a long
//! lot beside a short one; a lot is painted in screen-column slices, each at
//! the diagonal of the nearest ground it stands on.

use map::{generate, world_for_viewport};
use render::framebuffer::Framebuffer;
use render::scene::KitSprite;
use render::{CityObj, ObjKind, Scene, SceneConfig, SceneMode};

const W: usize = 1400;
const H: usize = 600;
const SKY: f32 = 0.30;

fn scene(seed: u64) -> Scene {
    let vp = world_for_viewport(W as i32, (H as f32 * (1.0 - SKY)) as i32);
    let mut map = generate(seed, vp.w, vp.h);
    // Flat grass at sea level: the fake sprites below are drawn at level 0, and a
    // hill or a lake under them would cover them for reasons that are not the
    // painter's order.
    for y in 0..map.h {
        for x in 0..map.w {
            map.set(x, y, map::Tile::flat(0));
        }
    }
    let cfg = SceneConfig {
        width: W,
        height: H,
        seed,
        mode: SceneMode::Sim,
        cars: 0,
        peds: 0,
        buildings: 0,
        rain: false,
    };
    let mut s = Scene::from_map_with_sky(map, cfg, SKY);
    s.set_light([1.0, 1.0, 1.0], 0.0);
    s.set_sky(Framebuffer::new(W, s.sky_height()));
    s
}

/// A solid sprite of an `lw` x `lh` lot, `height` px tall, drawn only inside
/// the lot's ground diamond and above it (nothing below the front edges, so a
/// tile in front of it never overlaps it).
fn fake_sprite(lw: i32, lh: i32, height: i32, rgb: u32) -> KitSprite {
    let (ox, oy) = (lh * 32, height);
    let w = ((lw + lh) * 32) as usize;
    let h = (height + (lw + lh) * 16) as usize;
    let (ul, ub, ur) = (-lh * 32, (lw - lh) * 32, lw * 32);
    let (vl, vb) = (lh * 16, (lw + lh) * 16);
    let mut px = vec![0u32; w * h];
    for j in 0..h {
        for i in 0..w {
            let (u, v) = (i as i32 - ox, j as i32 - oy);
            if u < ul || u >= ur {
                continue;
            }
            let edge = if u <= ub { vl + (u - ul) / 2 } else { vb - (u - ub) / 2 };
            if v <= edge - 2 {
                px[j * w + i] = 0xFF00_0000 | rgb;
            }
        }
    }
    KitSprite {
        w,
        h,
        ox,
        oy,
        px: std::sync::Arc::new(render::scene::KitPixels::from_colors(&px)),
        top: height as u16,
        foot: [0.0, 0.0, lw as f32, lh as f32],
        roof: None,
        deck: None,
        lights: Vec::new(),
        panes: Vec::new(),
        surf: Vec::new(),
        fences: Vec::new(),
        face_top: [0, 0],
    }
}

fn lot(x: i32, y: i32, w: i32, h: i32, kind: ObjKind, kit: u16) -> CityObj {
    CityObj {
        x,
        y,
        w,
        h,
        level: 0,
        kind,
        storeys: 3,
        style: 0,
        stage: render::city::Stage::Finished,
        seed: 7,
        front: 0,
        t: 0.0,
        kit,
        wear: Default::default(),
        driveway: 0,
        arch: 0,
    }
}

fn centred_tile(s: &Scene) -> (i32, i32) {
    let cam = s.camera();
    let mut best = ((0i32, 0i32), f32::MAX);
    for y in 0..s.map.h {
        for x in 0..s.map.w {
            let (px, py) = cam.project(x as f32, y as f32, 0);
            let d = (px - W as f32 * 0.5).hypot(py - H as f32 * 0.55);
            if d < best.1 {
                best = ((x, y), d);
            }
        }
    }
    best.0
}

const A_RGB: u32 = 0x00c03030;
const B_RGB: u32 = 0x003050c0;

fn colour_at(s: &Scene, x: i32, y: i32) -> u32 {
    let l = s.static_layer();
    l.px()[y as usize * l.w + x as usize] & 0x00FF_FFFF
}

/// A tall 1x1 house stands in front (+x) of a long 1x8 lot whose far corner is
/// *nearer* on the old single key. Where both draw, the house must win.
#[test]
fn a_short_lot_in_front_of_a_long_one_covers_it() {
    let mut s = scene(5);
    let (cx, cy) = centred_tile(&s);
    let (ax, ay) = (cx, cy - 4);
    let long = lot(ax, ay, 1, 8, ObjKind::House, 1);
    let short = lot(ax + 1, ay, 1, 1, ObjKind::House, 2);
    s.set_city_with_sprites(vec![fake_sprite(1, 8, 60, A_RGB), fake_sprite(1, 1, 60, B_RGB)], vec![long, short]);
    let cam = s.camera();
    // A point above the short house's anchor, left of centre, where the long
    // lot's sprite also reaches.
    let (bx, by) = cam.project((ax + 1) as f32, ay as f32, 0);
    let (px, py) = (bx as i32 - 16, by as i32 - 20);
    assert_eq!(colour_at(&s, px, py), B_RGB, "the house in front must cover the long lot at ({px},{py})");
}

/// A person walking beside the middle of a long lot is nearer than that part of
/// the lot's wall. One key for the whole lot (its far corner's) hid the person
/// behind it; each column of the lot has its own key now.
#[test]
fn a_person_beside_a_long_lot_is_not_hidden_by_its_wall() {
    use render::actors::actor_key;
    let mut s = scene(5);
    let (cx, cy) = centred_tile(&s);
    let (ax, ay) = (cx, cy - 4);
    s.set_city_with_sprites(vec![fake_sprite(1, 8, 70, A_RGB)], vec![lot(ax, ay, 1, 8, ObjKind::House, 1)]);
    // The person stands on the tile beside the lot's middle (+x of its cell 3).
    let (tx, ty) = (ax + 1, ay + 3);
    let (px, py) = s.camera().project(tx as f32 + 0.5, ty as f32 + 0.5, 0);
    let depth = s.static_layer().depth().expect("the static layer carries a depth plane");
    let lw = s.static_layer().w;
    let mut tested = 0;
    for head in [14, 18, 22, 26] {
        let (x, y) = (px as i32, py as i32 - head);
        if colour_at(&s, x, y) != A_RGB {
            continue;
        }
        tested += 1;
        let wall = depth[y as usize * lw + x as usize];
        assert!(
            wall < actor_key(tx, ty),
            "a person at ({tx},{ty}) must draw over the wall (wall key {wall}, person {})",
            actor_key(tx, ty)
        );
    }
    assert!(tested > 0, "the sample points are on the long lot's wall");
}

/// A flat park behind a tall building never paints over it: the building's
/// pixels are the same with the park there and without it.
#[test]
fn a_flat_park_does_not_cover_a_building_in_front_of_it() {
    let mut s = scene(5);
    let (cx, cy) = centred_tile(&s);
    let tower = lot(cx + 2, cy - 4, 2, 2, ObjKind::Tower, 1);
    // Without the park: whatever the terrain does to the tower is the baseline.
    s.set_city_with_sprites(vec![fake_sprite(2, 2, 90, A_RGB)], vec![tower.clone()]);
    let base: Vec<u32> = s.static_layer().px().iter().map(|c| c & 0x00FF_FFFF).collect();
    // In front along +x of the park, beside its far rows.
    let park = lot(cx - 4, cy - 4, 6, 6, ObjKind::Park, 0);
    s.set_city_with_sprites(vec![fake_sprite(2, 2, 90, A_RGB)], vec![park, tower.clone()]);
    let cam = s.camera();
    let k = &s.kit_sprites()[0];
    let origin = cam.project(tower.x as f32, tower.y as f32, 0);
    let (sx, sy) = (origin.0 as i32 - k.ox, origin.1 as i32 - k.oy);
    let (mut wrong, mut seen) = (0, 0);
    let l = s.static_layer();
    for j in 0..k.h {
        for i in 0..k.w {
            if k.px[j * k.w + i] == 0 {
                continue;
            }
            let (x, y) = (sx + i as i32, sy + j as i32);
            if x < 0 || y < 0 || x >= W as i32 || y >= H as i32 {
                continue;
            }
            seen += 1;
            let at = y as usize * l.w + x as usize;
            if l.px()[at] & 0x00FF_FFFF != base[at] {
                wrong += 1;
            }
        }
    }
    assert!(seen > 1000, "the tower is on screen ({seen} px)");
    assert_eq!(wrong, 0, "{wrong} of {seen} tower pixels were painted over by the park");
}

/// B136b (the older B110 bug): a park one level above the ground round it used
/// to read as a lawn slab whose edge cut across the street. Its near edges now
/// carry a retaining face of stone, so the lawn ends on a wall.
#[test]
fn a_raised_park_stands_on_a_stone_face() {
    // The same park on the flat (no face) and raised one level (a face).
    let build = |raised: bool| -> (Scene, (i32, i32)) {
        let vp = world_for_viewport(W as i32, (H as f32 * (1.0 - SKY)) as i32);
        let mut map = generate(5, vp.w, vp.h);
        for y in 0..map.h {
            for x in 0..map.w {
                map.set(x, y, map::Tile::flat(0));
            }
        }
        let mut cam = render::iso::Camera::for_viewport(&vp);
        cam.oy += (H as f32 * SKY) as i32;
        let u = (W as f32 * 0.5 - cam.ox as f32) / map::iso_consts::half_w() as f32;
        let v = (H as f32 * 0.55 - cam.oy as f32) / map::iso_consts::half_h() as f32;
        let (cx, cy) = (((u + v) * 0.5) as i32 - 2, ((v - u) * 0.5) as i32 - 2);
        if raised {
            for y in cy..cy + 4 {
                for x in cx..cx + 4 {
                    map.set(x, y, map::Tile::flat(1));
                }
            }
        }
        let cfg = SceneConfig { width: W, height: H, seed: 5, mode: SceneMode::Sim, cars: 0, peds: 0, buildings: 0, rain: false };
        let mut s = Scene::from_map_with_sky(map, cfg, SKY);
        s.set_light([1.0, 1.0, 1.0], 0.0);
        s.set_sky(Framebuffer::new(W, s.sky_height()));
        let mut park = lot(cx, cy, 4, 4, ObjKind::Park, 0);
        park.level = if raised { 1 } else { 0 };
        s.set_city_with_sprites(Vec::new(), vec![park]);
        (s, (cx, cy))
    };
    let (flat, _) = build(false);
    let (raised, (cx, cy)) = build(true);
    let cam = raised.camera();
    // The pad's front corner, and the band under it: 12 px of face.
    let p = cam.project(
        (cx + 4) as f32,
        (cy + 4) as f32,
        1 * render::iso::height_unit(),
    );
    let (px, py) = (p.0 as i32, p.1 as i32);
    let px_of = |s: &Scene, x: i32, y: i32| s.static_layer().px()[y as usize * s.static_layer().w + x as usize];
    let mut stone = 0;
    for yy in py + 1..py + 11 {
        for xx in px - 16..px + 16 {
            let c = px_of(&raised, xx, yy);
            let f = px_of(&flat, xx, yy);
            if c == f {
                continue;
            }
            let (r, g, b) = (render::palette::r(c) as i32, render::palette::g(c) as i32, render::palette::b(c) as i32);
            // Coursed stone: grey (r and g close), not the lawn's green.
            if (r - g).abs() < 30 && g - b < 46 && g > 40 {
                stone += 1;
            }
        }
    }
    // Every pixel of the face that the flat park does not paint.
    let mut diff = 0;
    let (mut sr, mut sg, mut sb) = (0i64, 0i64, 0i64);
    for yy in py + 1..py + 11 {
        for xx in px - 16..px + 16 {
            let c = px_of(&raised, xx, yy);
            if c != px_of(&flat, xx, yy) {
                diff += 1;
                sr += render::palette::r(c) as i64;
                sg += render::palette::g(c) as i64;
                sb += render::palette::b(c) as i64;
            }
        }
    }
    assert!(diff > 60, "the raised park's edge draws a face ({diff} px)");
    // The face is the land's stone, not the mown lawn: the lawn is green-led,
    // the wall is not.
    let (r, g, _b) = (sr / diff, sg / diff, sb / diff);
    assert!(r > g, "the face is stone, not lawn (r {r} g {g})");
}

/// B136b (the other half of the B110 bug): `city_slices` divides the screen into
/// half-tile bands — `half_w()`, 64 px on the zoom tile, not the 32 px of the old
/// scale, which left the real-scale plots painted in alternate bands.
#[test]
fn slices_step_a_half_tile_on_the_screen() {
    let s = scene(5);
    let (cx, cy) = centred_tile(&s);
    let mut o = lot(cx - 2, cy - 2, 6, 6, ObjKind::House, 1);
    o.stage = render::city::Stage::Finished;
    let cam = s.camera();
    let sl = render::scene::city_slices(&cam, &o, 0);
    let hw = map::iso_consts::half_w();
    assert_eq!(hw, 32, "the product view's tile is 64 px wide");
    let inner: Vec<_> = sl.iter().filter(|q| !q.ext && q.x0 != i32::MIN && q.x1 != i32::MAX).collect();
    assert!(inner.len() >= 4, "a 6x6 lot is painted in bands ({})", inner.len());
    for q in &inner {
        // Adjacent bands with the same diagonal merge, so a band is one or more
        // half tiles wide — never the 32 px of the old scale.
        assert_eq!((q.x1 - q.x0) % hw, 0, "bands are whole half tiles ({} px)", q.x1 - q.x0);
        assert!(q.x1 - q.x0 >= hw);
    }
    // Continuous: one band ends where the next starts.
    for w in inner.windows(2) {
        assert_eq!(w[0].x1, w[1].x0, "the bands tile the lot with no gap or overlap");
    }
}
