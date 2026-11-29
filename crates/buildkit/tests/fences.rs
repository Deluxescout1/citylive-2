//! B136b: the kit hands the renderer each lot's fence, wall or hedge, so the
//! shadow bake can cast from it. A cottage's front garden is the common case; a
//! construction site's orange netting is the other.

use buildkit::{BuildingSpec, BuildingStyle, BuildingType, ConstructionStage, Light};

fn spec(seed: u64) -> BuildingSpec {
    // A generated cottage: the house family is the one with a front garden, and
    // the generator is the same at either art scale (unlike the hand-made
    // archetypes, which only reroute to it in the product view).
    let mut s = BuildingType::HouseGenerated.default_spec(seed, 0);
    s.storeys = 2;
    s.style = BuildingStyle::Suburban;
    s.footprint = (2, 2);
    s
}

#[test]
fn a_cottage_exports_its_front_fence() {
    let mut fenced = 0;
    for seed in 1..24u64 {
        let mut out = buildkit::Sprite::new(1, 1);
        buildkit::draw(&spec(seed), &Light::day(), &mut out);
        for f in &out.fences {
            assert!(f.h >= 2.0 && f.h <= 20.0, "a fence is knee to shoulder high ({} px)", f.h);
            assert!(f.solid > 0.3 && f.solid <= 1.0, "solidity {}", f.solid);
            // In the lot's own tiles.
            assert!(f.x0 >= 0.0 && f.x1 <= 2.05 && f.y0 >= 0.0 && f.y1 <= 2.05, "{f:?}");
        }
        if !out.fences.is_empty() {
            fenced += 1;
        }
    }
    assert!(fenced >= 8, "most cottages have a front-garden fence ({fenced} of 23)");
}

#[test]
fn a_site_exports_its_safety_netting() {
    let mut s = spec(3);
    s.stage = ConstructionStage::Excavation;
    let mut out = buildkit::Sprite::new(1, 1);
    buildkit::draw(&s, &Light::day(), &mut out);
    assert!(!out.fences.is_empty(), "the excavation's orange netting is a caster");
    // Nets are open: they only half stop the light.
    assert!(out.fences.iter().any(|f| f.solid < 0.8));
}

#[test]
fn a_fence_does_not_glow_and_a_picket_stops_less_than_a_wall() {
    let mut by_height = std::collections::HashMap::new();
    for seed in 1..40u64 {
        let mut out = buildkit::Sprite::new(1, 1);
        buildkit::draw(&spec(seed), &Light::day(), &mut out);
        for f in &out.fences {
            by_height.entry(f.h.round() as i32).or_insert(f.solid);
        }
    }
    assert!(by_height.len() >= 2, "a low wall, a hedge and a picket are different heights: {by_height:?}");
    assert!(by_height.values().any(|s| *s < 0.6), "an open picket or rail stops less light");
}

/// The city's own lots, through the kit the renderer uses: what the frame's
/// `kit` actually carries.
#[test]
fn city_lots_carry_their_fences() {
    use render::city::{CityObj, ObjKind, Stage};
    let mut fenced = 0;
    let mut total = 0;
    for kind in [ObjKind::House, ObjKind::Townhouse, ObjKind::Shop, ObjKind::Apartment, ObjKind::Office] {
        for seed in [7u32, 11, 42] {
            let o = CityObj {
                x: 10, y: 10, w: 2, h: 2, level: 0, kind, storeys: 2, style: 1,
                stage: Stage::Finished, seed, front: 1, t: 0.0, kit: 1,
                wear: Default::default(), driveway: 0, arch: 0,
            };
            let Some(spec) = buildkit::spec_for(&o) else { continue };
            let mut out = buildkit::Sprite::new(1, 1);
            buildkit::draw(&spec, &Light::day(), &mut out);
            total += 1;
            if !out.fences.is_empty() { fenced += 1; }
            eprintln!("{kind:?} seed {seed}: {} fences ({:?})", out.fences.len(), spec.building_type);
        }
    }
    assert!(total > 0);
    assert!(fenced > 0, "{fenced} of {total} city lots carry a fence");
}
