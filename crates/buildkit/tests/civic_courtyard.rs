//! B268 item 2 r2: the civic hall and library read solid.
//!
//! Claims from H258 + Round 2 (crops 02a/02b/02c):
//! - a town hall could pick `Plan::Courtyard` (thin side arms + hollow notch)
//!   and `Curtain`/`VerticalFins`/glass walls with `Membrane` roofs, reading as
//!   a hollow dark glass box with streaks;
//! - a `Plan::Courtyard` civic building (e.g. school) leaves its court paved;
//! - the library still wore the stone pediment `B175 r2` removed from the town
//!   hall, a grey triangle overlapping the eaves corner.

use buildkit::color;
use buildkit::genkit::{design_of, CivicKind, Facade, Material, Plan, RoofForm, RoofMat};
use buildkit::{BuildingFunction, BuildingSpec, BuildingStyle, ConstructionStage, Era, Light, Sprite};
use render::palette::Color;
use std::sync::Mutex;

static SWITCH_LOCK: Mutex<()> = Mutex::new(());

fn light() -> Light {
    buildkit::light_for([1.0, 1.0, 1.0], 0.0, 12.25)
}

fn spec_townhall(seed: u64) -> BuildingSpec {
    BuildingSpec {
        roof_venue: 0,
        arch: 0,
        building_type: Some(buildkit::BuildingType::CivicTownHall),
        function: BuildingFunction::Civic,
        landmark_kind: None,
        style: BuildingStyle::ModernGlass,
        footprint: (3, 3),
        storeys: 4,
        era: Era::City,
        stage: ConstructionStage::Finished,
        age: 6.0,
        seed,
        variant: 0,
        biome: buildkit::BiomeStyle::Desert,
        front: 1,
        driveway: 0,
    }
}

fn spec_library(seed: u64) -> BuildingSpec {
    BuildingSpec {
        building_type: Some(buildkit::BuildingType::CivicLibrary),
        style: BuildingStyle::European,
        ..spec_townhall(seed)
    }
}

fn spec_school(seed: u64) -> BuildingSpec {
    BuildingSpec { building_type: Some(buildkit::BuildingType::CivicSchool), ..spec_townhall(seed) }
}

fn draw(spec: &BuildingSpec) -> Sprite {
    let mut s = Sprite::new(1, 1);
    buildkit::draw(spec, &light(), &mut s);
    s
}

/// A seed whose school design picks `Plan::Courtyard`.
fn find_courtyard_school(biome: buildkit::BiomeStyle) -> (BuildingSpec, u64) {
    for seed in 0..4000u64 {
        let mut s = spec_school(seed * 7 + 1);
        s.biome = biome;
        if let Some(d) = design_of(&s) {
            if d.civic == CivicKind::School && d.plan == Plan::Courtyard {
                return (s, seed * 7 + 1);
            }
        }
    }
    panic!("no Courtyard school design found in 4000 seeds");
}

fn count_tone(s: &Sprite, want: Color, max_depth: u16) -> usize {
    let mut n = 0usize;
    for (i, &px) in s.px.iter().enumerate() {
        if px == want && s.depth[i] <= max_depth && s.depth[i] > 0 {
            n += 1;
        }
    }
    n
}

/// Town halls always wear solid opaque masonry/stone facades with clear punched
/// windows, non-glass materials, non-membrane pitched roofs, and a solid front
/// plan (`Box`, `T`, or `Wing`) rather than the thin-armed U-notch `Courtyard`
/// when the D219 switch (`CITYLIVE_NEW_CIVIC_HALL=1`) is enabled.
#[test]
fn town_halls_are_opaque_solid_masonry_not_glass_courtyards() {
    let _g = SWITCH_LOCK.lock().unwrap();
    buildkit::set_new_civic_hall(true);
    for biome in [buildkit::BiomeStyle::Desert, buildkit::BiomeStyle::Temperate] {
        for style in [BuildingStyle::ModernGlass, BuildingStyle::European, BuildingStyle::HighEnd] {
            for k in 0..120u64 {
                let mut spec = spec_townhall(k * 13 + 7);
                spec.biome = biome;
                spec.style = style;
                let d = design_of(&spec).expect("town hall design");
                assert_eq!(d.civic, CivicKind::TownHall);
                assert!(
                    matches!(d.plan, Plan::Box | Plan::T | Plan::Wing),
                    "town hall picked {:?} on {biome:?}/{style:?}",
                    d.plan
                );
                assert!(
                    matches!(d.facade, Facade::PunchedStone | Facade::BrickTrim),
                    "town hall picked glassy/slatted/striped facade {:?} on {biome:?}/{style:?}",
                    d.facade
                );
                assert!(
                    matches!(
                        d.material,
                        Material::Limestone
                            | Material::Sandstone
                            | Material::RedBrick
                            | Material::BuffBrick
                            | Material::Brownstone
                            | Material::Concrete
                            | Material::WhitePanel
                            | Material::Champagne
                    ),
                    "town hall picked dark/glass material {:?}",
                    d.material
                );
                if !matches!(d.roof, RoofForm::Flat | RoofForm::Dome) {
                    assert!(
                        !matches!(d.roof_mat, RoofMat::Membrane | RoofMat::Metal),
                        "pitched civic roof ({:?}) got {:?}",
                        d.roof,
                        d.roof_mat
                    );
                }
            }
        }
    }
    buildkit::set_new_civic_hall(false);
}

/// D219 gate: old lots keep their standing design when the switch is off.
#[test]
fn switch_keeps_old_lot_design_until_enabled() {
    let _g = SWITCH_LOCK.lock().unwrap();
    buildkit::set_new_civic_hall(false);
    let mut saw_courtyard = false;
    for k in 0..200u64 {
        let spec = spec_townhall(k * 13 + 7);
        let d = design_of(&spec).expect("town hall design");
        if d.plan == Plan::Courtyard {
            saw_courtyard = true;
            buildkit::set_new_civic_hall(true);
            let updated = design_of(&spec).expect("town hall design enabled");
            assert_ne!(updated.plan, Plan::Courtyard);
            buildkit::set_new_civic_hall(false);
            break;
        }
    }
    assert!(saw_courtyard, "expected old lot design to keep Courtyard when switch is off");
}

/// Any civic building that still picks `Plan::Courtyard` (schools) paves its
/// court with stone flags at ground depth.
#[test]
fn a_courtyard_civic_paves_its_court() {
    let _g = SWITCH_LOCK.lock().unwrap();
    buildkit::set_new_civic_hall(true);
    let light = light();
    let base = color::surf(color::shade(color::pal::STONE_LIMESTONE, 0.88), &light, color::FACE_TOP);
    let flags = color::surf(color::shade(color::pal::STONE_LIMESTONE, 1.04), &light, color::FACE_TOP);
    for biome in [buildkit::BiomeStyle::Desert, buildkit::BiomeStyle::Temperate] {
        let (spec, seed) = find_courtyard_school(biome);
        let s = draw(&spec);
        let floor_base = count_tone(&s, base, 2);
        let floor_flags = count_tone(&s, flags, 2);
        assert!(floor_base > 240, "courtyard school not paved: {floor_base} (seed {seed})");
        assert!(floor_flags > 60, "courtyard not ashlar: {floor_flags} (seed {seed})");
    }
    buildkit::set_new_civic_hall(false);
}

/// B175 r2 taught the town hall to drop its pediment; the library (H258 02c)
/// still wears one, a grey triangle over the eaves corner. It goes the same way.
#[test]
fn a_library_drops_the_pediment() {
    let _g = SWITCH_LOCK.lock().unwrap();
    buildkit::set_new_civic_hall(true);
    let light = light();
    let pediment_top = color::surf(color::shade(color::pal::STONE_LIMESTONE, 1.05), &light, color::FACE_TOP);
    let mut seen_any = false;
    for seed in 0..800u64 {
        let spec = spec_library(seed * 11 + 5);
        let d = design_of(&spec).expect("library design");
        assert_eq!(d.civic, CivicKind::Library);
        let s = draw(&spec);
        let ped = count_tone(&s, pediment_top, u16::MAX);
        // The gable pediment slope drew ~100–300 px of this exact limestone shade;
        // a limestone dome apex or rooftop detail may contribute <= 4 random px.
        assert!(ped <= 8, "library seed {} still shows {ped} pediment px", seed * 11 + 5);
        seen_any = true;
    }
    assert!(seen_any, "no library seeds drawn");
    buildkit::set_new_civic_hall(false);
}
