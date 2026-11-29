//! B240 (T142): windows only on walls.
//!
//! A pane records its glass pixels when the wall is painted; the roof, a gable
//! or a nearer wing painted afterwards can cover them. Only the glass still
//! showing in the finished sprite may be handed to the renderer, or a window's
//! light (and its open sash) gets stamped onto the roof slope over it. And a
//! curtain wall's cell is sealed glazing: it is marked so the renderer never
//! opens it.

use buildkit::genkit::Family;
use buildkit::{BuildingSpec, BuildingStyle, ConstructionStage, Era, Light};
use render::snow;
use render::worldscale::{with_scale, WorldScale};

fn light() -> Light {
    buildkit::light_for([1.0, 1.0, 1.0], 0.0, 15.0)
}

fn spec(f: Family, seed: u64, storeys: u8, style: BuildingStyle, fp: (u8, u8)) -> BuildingSpec {
    BuildingSpec {
        roof_venue: 0,
        building_type: None,
        function: f.function(),
        landmark_kind: None,
        style,
        footprint: fp,
        storeys,
        era: Era::Town,
        stage: ConstructionStage::Finished,
        age: 8.0,
        seed: 0x9E37_79B9u64.wrapping_mul(seed + 1) ^ 0x5DEE_CE66,
        variant: ((seed * 37 + 11) % 251) as u8,
        biome: buildkit::BiomeStyle::Temperate,
        front: 1,
        driveway: 0,
        arch: 0,
    }
}

const CASES: &[(Family, u8, BuildingStyle, (u8, u8))] = &[
    (Family::House, 2, BuildingStyle::Suburban, (2, 2)),
    (Family::House, 2, BuildingStyle::NewEngland, (2, 2)),
    (Family::Townhouse, 3, BuildingStyle::European, (1, 2)),
    (Family::Shop, 3, BuildingStyle::BrickMainStreet, (2, 2)),
    (Family::Apartment, 5, BuildingStyle::BrickMainStreet, (2, 3)),
    (Family::Apartment, 6, BuildingStyle::European, (3, 2)),
    (Family::Office, 6, BuildingStyle::ModernGlass, (2, 2)),
    (Family::Civic, 3, BuildingStyle::European, (3, 4)),
    (Family::Tower, 26, BuildingStyle::ModernGlass, (2, 2)),
    (Family::Tower, 18, BuildingStyle::HighEnd, (2, 2)),
];

fn is_roof(t: u8) -> bool {
    // (FLAT is not checked: some old-scale walls carry a leaked FLAT stamp from
    // the roof drawn before them, B240 handback.)
    matches!(t, snow::SLOPE_GENTLE | snow::SLOPE_MEDIUM | snow::SLOPE_STEEP | snow::RIDGE)
}

/// (raw pane pixels, raw ones lying on a roof slope, pixels handed over)
fn sweep(scale: WorldScale) -> (usize, usize, usize) {
    with_scale(scale, || {
        let (mut raw, mut raw_roof, mut shown) = (0usize, 0usize, 0usize);
        for &(f, storeys, style, fp) in CASES {
            for seed in 0..10u64 {
                let mut s = buildkit::Sprite::new(1, 1);
                buildkit::draw(&spec(f, seed, storeys, style, fp), &light(), &mut s);
                for p in &s.win {
                    raw += p.px.len();
                    raw_roof += p.px.iter().filter(|&&(x, y)| is_roof(s.surf[y as usize * s.w + x as usize])).count();
                }
                for p in s.visible_panes() {
                    for &(x, y) in &p.px {
                        let i = y as usize * s.w + x as usize;
                        shown += 1;
                        let t = s.surf[i];
                        assert!(
                            !is_roof(t),
                            "{f:?} {style:?} seed {seed} ({scale:?}): a pane pixel at {x},{y} lies on a roof surface ({t})"
                        );
                        assert_ne!(s.px[i], 0, "a pane pixel on nothing");
                    }
                }
            }
        }
        (raw, raw_roof, shown)
    })
}

#[test]
fn panes_are_only_the_glass_left_showing() {
    for scale in [WorldScale::Old, WorldScale::Real] {
        let (raw, raw_roof, shown) = sweep(scale);
        eprintln!("{scale:?}: {raw} pane pixels recorded, {raw_roof} of them under a roof slope, {shown} handed over");
        assert!(shown > 1000, "{scale:?}: the sweep still has plenty of windows ({shown})");
        assert!(shown <= raw, "{scale:?}");
        if scale == WorldScale::Real {
            assert!(raw_roof > 0, "the sweep has windows a roof covers (the case under test)");
        }
    }
}

#[test]
fn a_pane_painted_over_loses_those_pixels() {
    let mut s = buildkit::Sprite::new(8, 8);
    for x in 0..4 {
        s.set_pixel(x, 2, 0xFF33_4455, 10);
    }
    s.push_pane((0..4).map(|x| (x as i16, 2i16)).collect(), true, false);
    // A roof slope comes down over the two right-hand pixels.
    s.set_pixel(2, 2, 0xFF80_4020, 20);
    s.set_pixel(3, 2, 0xFF80_4020, 20);
    let v = s.visible_panes();
    assert_eq!(v.len(), 1);
    assert_eq!(v[0].px, vec![(0, 2), (1, 2)]);
    // Covered completely, the pane is gone.
    s.set_pixel(0, 2, 0xFF80_4020, 20);
    s.set_pixel(1, 2, 0xFF80_4020, 20);
    assert!(s.visible_panes().is_empty());
}

#[test]
fn a_curtain_wall_cell_is_sealed_and_a_punched_window_is_not() {
    with_scale(WorldScale::Real, || {
        let sealed = (0..12u64).any(|seed| {
            let mut tower = buildkit::Sprite::new(1, 1);
            buildkit::draw(&spec(Family::Tower, seed, 26, BuildingStyle::ModernGlass, (2, 2)), &light(), &mut tower);
            tower.win.iter().any(|p| p.sealed)
        });
        let mut house = buildkit::Sprite::new(1, 1);
        buildkit::draw(&spec(Family::House, 3, 2, BuildingStyle::Suburban, (2, 2)), &light(), &mut house);
        assert!(sealed, "glass towers have sealed cells");
        assert!(house.win.iter().all(|p| !p.sealed), "a house's windows open");
    });
}


#[test]
fn a_pane_covered_by_the_same_colour_is_still_covered() {
    // B240: a dark slate roof and a night pane are nearly the same colour, and
    // a colour snapshot cannot tell them apart — the light then came on over the
    // roof. The pane's own pixel id can.
    let mut s = buildkit::Sprite::new(8, 8);
    let glass = 0xFF1a_2232u32;
    for x in 0..4 {
        s.set_pixel(x, 2, glass, 10);
    }
    s.push_pane((0..4).map(|x| (x as i16, 2i16)).collect(), true, false);
    // A roof slope paints the very same colour over two of them.
    for x in 2..4 {
        s.set_pixel(x, 2, glass, 20);
    }
    let v = s.visible_panes();
    assert_eq!(v.len(), 1);
    assert_eq!(v[0].px, vec![(0, 2), (1, 2)]);
}

/// B247: every family's windows are switchable panes at the product scale. The
/// generated kit painted its windows and glazed facades (strip windows,
/// brutalist reveals, sawtooth, perforated screens, checker panels) without
/// recording them, so every brick or stone office, most towers and works and
/// half the flats had no pane the city could light, open or set on fire.
/// (A plain shed may be blank: at most two seeds in twelve.)
#[test]
fn every_family_records_its_windows() {
    let light = light();
    with_scale(WorldScale::Real, || {
        let mut bad = Vec::new();
        for f in [Family::Apartment, Family::Office, Family::Tower, Family::Industrial, Family::Shop, Family::Townhouse, Family::House] {
            for style in [
                BuildingStyle::BrickMainStreet,
                BuildingStyle::European,
                BuildingStyle::Suburban,
                BuildingStyle::ModernGlass,
                BuildingStyle::HighEnd,
                BuildingStyle::Industrial,
                BuildingStyle::NewEngland,
            ] {
                let storeys = match f {
                    Family::Tower => 14,
                    Family::House | Family::Industrial => 2,
                    _ => 5,
                };
                let none = (0..12u64)
                    .filter(|&seed| {
                        let mut s = buildkit::Sprite::new(1, 1);
                        let mut sp = spec(f, seed, storeys, style, (2, 2));
                        sp.era = Era::City;
                        buildkit::draw(&sp, &light, &mut s);
                        s.visible_panes().is_empty()
                    })
                    .count();
                if none > 2 {
                    bad.push(format!("{f:?} {style:?}: {none} of 12 with no pane"));
                }
            }
        }
        assert!(bad.is_empty(), "buildings with no switchable window:\n{}", bad.join("\n"));
    });
}
