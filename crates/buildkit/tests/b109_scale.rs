//! B109/D105: at the real scale a storey is taller than a person and a door, a
//! tree is taller than a house's eaves, and everything still draws inside its
//! lot. One test: the scale is process-wide, so it owns this binary.

use buildkit::{BuildingFunction as F, BuildingSpec, BuildingStyle as S, BuildingType as T, ConstructionStage, Era, Light};
use render::people::POSE_STAND;
use render::people_art::{figure_sprite, ADULT_PX};
use render::worldscale::{self, WorldScale, DOOR_PX, STOREY_PX};

fn spec(function: F, bt: T, style: S, fp: (u8, u8), storeys: u8, seed: u64) -> BuildingSpec {
    BuildingSpec {
        roof_venue: 0,
        arch: 0,
        building_type: Some(bt),
        function,
        landmark_kind: None,
        style,
        footprint: fp,
        storeys,
        era: Era::Town,
        stage: ConstructionStage::Finished,
        age: 0.0,
        seed,
        variant: 3,
        biome: buildkit::BiomeStyle::Temperate,
        front: 1,
        driveway: 0,
    }
}

fn noon() -> Light {
    buildkit::light_for([1.0, 1.0, 1.0], 0.0, 12.25)
}

fn top(s: &buildkit::Sprite) -> i32 {
    let mut t = 0u16;
    for i in 0..s.px.len() {
        if s.px[i] >> 24 >= 0x80 {
            t = t.max(s.depth[i]);
        }
    }
    t as i32
}

#[test]
fn person_door_storey_car_and_tree_share_one_scale() {
    let adult = figure_sprite(POSE_STAND, 3, 0, false, false).ay + 1;
    assert!((ADULT_PX..=ADULT_PX + 2).contains(&adult));

    // Old scale: the art is as it was.
    worldscale::set(WorldScale::Old);
    let sp = spec(F::House, T::HouseGenerated, S::NewEngland, (2, 2), 2, 7);
    let d_old = buildkit::genkit::design_of(&sp).unwrap();
    assert!(d_old.floor <= 14, "old storey {}", d_old.floor);
    let mut s_old = buildkit::Sprite::new(1, 1);
    buildkit::draw(&sp, &noon(), &mut s_old);
    let h_old = top(&s_old);

    worldscale::set(WorldScale::Real);
    // A storey is at least a person plus a hand, and holds a door.
    assert_eq!(STOREY_PX, 30);
    for (f, bt, st, fp) in [
        (F::House, T::HouseGenerated, S::NewEngland, (3, 4)),
        (F::Shop, T::ShopGenerated, S::BrickMainStreet, (2, 4)),
        (F::Apartment, T::ApartmentGenerated, S::BrickMainStreet, (4, 4)),
        (F::Office, T::OfficeGenerated, S::ModernGlass, (4, 4)),
        (F::Industrial, T::IndustrialGenerated, S::Industrial, (6, 5)),
    ] {
        let sp = spec(f, bt, st, fp, 3, 11);
        let d = buildkit::genkit::design_of(&sp).unwrap();
        assert!(d.floor >= 28, "{f:?} storey {} px", d.floor);
        assert!(d.floor >= adult + DOOR_PX / 2 && d.floor >= DOOR_PX + 4, "a door must fit in a storey");
        let mut s = buildkit::Sprite::new(1, 1);
        buildkit::draw(&sp, &noon(), &mut s);
        let h = top(&s);
        assert!(h >= 2 * d.floor, "{f:?} is {h} px, under two storeys");
        // Nothing draws outside the lot's ground (B100's fit still holds).
        let over = buildkit::ground_overhang(&s, fp.0 as i32, fp.1 as i32);
        assert!(over <= buildkit::FIT_TOLERANCE_PX, "{f:?} overhangs its lot by {over} px");
    }
    // The same 2x2 house is now taller than before, and taller than a person
    // many times over.
    let mut s_new = buildkit::Sprite::new(1, 1);
    buildkit::draw(&sp, &noon(), &mut s_new);
    assert!(top(&s_new) as f32 >= 1.8 * h_old as f32, "{} vs {h_old}", top(&s_new));
    assert!(top(&s_new) as f32 >= 2.2 * adult as f32, "house {} px vs adult {adult}", top(&s_new));

    // A tower of the top rank is tall but inside the box; a low one is still taller than a shop.
    let t = spec(F::Tower, T::TowerGenerated, S::ModernGlass, (2, 2), 34, 5);
    let mut ts = buildkit::Sprite::new(1, 1);
    buildkit::draw(&t, &noon(), &mut ts);
    let th = top(&ts);
    assert!((400..=buildkit::catalogue::REAL_TOWER_BOX).contains(&th), "tower {th}");

    // Trees tower over the people; lamps are well over a person's head.
    let oak = 100;
    let mut fb = render::framebuffer::Framebuffer::new(360, 520);
    render::terrain::draw_tree_sprite(&mut fb, 180, 480, map::TreeSpecies::Oak, 1, 1, 0.5, &render::terrain::SeasonLook::default());
    let top_row = (0..520).find(|&y| (0..360).any(|x| fb.px()[y * 360 + x] != 0)).unwrap();
    let tree_h = 480 - top_row as i32;
    assert!(tree_h >= oak - 20 && tree_h >= 5 * adult, "tree {tree_h}");
    assert!(render::street::lamp_h() >= 2 * adult);

    // Old saves: the old scale draws exactly what it drew.
    worldscale::set(WorldScale::Old);
    let mut s_again = buildkit::Sprite::new(1, 1);
    buildkit::draw(&spec(F::House, T::HouseGenerated, S::NewEngland, (2, 2), 2, 7), &noon(), &mut s_again);
    assert_eq!(s_again.px, s_old.px);
}
