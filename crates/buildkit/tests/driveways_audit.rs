//! B173: end-to-end buildkit + render + vehaudit check for cars parked on driveways.

use render::city::{ObjKind, Stage};
use render::{CityObj, Framebuffer, Scene, SceneConfig, SceneMode};

#[test]
fn car_on_driveway_audits_cleanly() {
    let mut s = Scene::new(SceneConfig {
        width: 960,
        height: 540,
        seed: 3,
        mode: SceneMode::Sim,
        cars: 0,
        peds: 0,
        buildings: 0,
        rain: false,
    });
    let (cx, cy) = (s.viewport.w / 2, s.viewport.h / 2);
    let lvl = 3u8;
    for y in cy - 3..=cy + 4 {
        for x in cx - 3..=cx + 4 {
            let kind = if y == cy + 2 {
                map::Kind::Road
            } else {
                map::Kind::Grass
            };
            s.map.with_tile_mut(x, y, |t| {
                t.kind = kind;
                t.corner = [lvl; 4];
                t.prop = map::Prop::None;
            });
        }
    }
    let spec = map::driveways::DrivewaySpec {
        surface: map::driveways::Surface::Concrete,
        shelter: map::driveways::Shelter::Pad,
        two_car: false,
        side_hi: true,
        newer: true,
    };
    let obj = CityObj {
        x: cx,
        y: cy,
        w: 2,
        h: 2,
        level: lvl,
        kind: ObjKind::House,
        storeys: 2,
        style: 2,
        stage: Stage::Finished,
        seed: 7,
        front: 1,
        t: 0.0,
        kit: 0,
        wear: Default::default(),
        driveway: spec.encode(),
        arch: 0,
    };
    let bays = map::driveways::bays_world(cx, cy, 2, 2, 1, spec);
    assert_eq!(bays.len(), 1);
    let (bx, by, dir) = bays[0];
    let mut kit = buildkit::KitCache::new();
    let mut objs = vec![obj];
    kit.attach(&mut objs, &buildkit::light_for([1.0, 1.0, 1.0], 0.0, 12.0));
    s.set_city_with_sprites(kit.into_sprites(), objs);
    s.set_parked(vec![render::traffic::Body {
        x: bx,
        y: by,
        dir,
        kind: render::traffic::Kind::Car,
        style: render::traffic::Style::Saloon,
        variant: 1,
        lights: false,
        blink: 0.0,
        lift: 0.0,
        brake: false,
        signal: 0,
        motion: Default::default(), wreck: 0,
    }]);
    let mut fb = Framebuffer::new(s.width(), s.height());
    s.composite(&mut fb);
    let audit = s.audit_vehicles();
    assert_eq!(audit.len(), 1, "expected 1 audited car");
    for smp in &audit[0].samples {
        assert_eq!(
            smp.under,
            render::scene::vehaudit::Under::Sidewalk,
            "driveway sample at {},{} audited as {:?} (drawn_kind={:?})",
            smp.fx,
            smp.fy,
            smp.under,
            smp.drawn_kind
        );
    }
}
