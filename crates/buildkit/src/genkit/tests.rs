//! B73b's tests: the generator is deterministic, a big city gets many towers,
//! touching towers never share the triple, every tower stays inside its lot and
//! its height, and no crown goes back to the flat cyan band B99d removed.

use super::*;
use crate::types::{ConstructionStage, Light};

fn spec(seed: u64, style: BuildingStyle, footprint: (u8, u8), storeys: u8) -> BuildingSpec {
    BuildingSpec {
        roof_venue: 0,
        arch: 0,
        building_type: None,
        function: BuildingFunction::Tower,
        landmark_kind: None,
        style,
        footprint,
        storeys,
        era: Era::Metropolis,
        stage: ConstructionStage::Finished,
        age: (seed % 3) as f32 * 20.0,
        seed,
        variant: 0,
        biome: BiomeStyle::Temperate,
        front: 1,
        driveway: 0,
    }
}

/// The districts a grown city puts towers in, cycled so the pick sees them all.
fn district(i: usize) -> BuildingStyle {
    const ALL: [BuildingStyle; 4] = [
        BuildingStyle::ModernGlass,
        BuildingStyle::HighEnd,
        BuildingStyle::BrickMainStreet,
        BuildingStyle::Industrial,
    ];
    ALL[i % ALL.len()]
}

#[test]
fn the_same_lot_always_gives_the_same_tower() {
    for seed in [7u64, 0x51ee_7, 0x9E37_79B9_7F4A_7C15, 42] {
        for style in [BuildingStyle::ModernGlass, BuildingStyle::BrickMainStreet] {
            let s = spec(seed, style, (2, 2), 24);
            let a = design_of(&s).expect("generated");
            let b = design_of(&s).expect("generated");
            assert_eq!(format!("{a:?}"), format!("{b:?}"), "seed {seed} is not deterministic");
        }
    }
}

#[test]
fn a_thousand_seeds_make_many_towers() {
    let mut keys = std::collections::HashSet::new();
    let mut whole = std::collections::HashSet::new();
    for i in 0..1000u64 {
        let storeys = 10 + (i % 25) as u8;
        let fp = [(1, 1), (1, 2), (2, 2)][(i as usize / 3) % 3];
        let s = spec(0x9E37_79B9u64.wrapping_mul(i + 1), district(i as usize), fp, storeys);
        let d = design_of(&s).expect("generated");
        keys.insert(d.key());
        whole.insert(format!("{:?}{:?}{:?}{:?}{:?}", d.key(), d.top, d.base, d.massing, d.storeys));
    }
    assert!(
        whole.len() >= 500,
        "1000 seeds gave only {} distinct towers ({} part triples)",
        whole.len(),
        keys.len()
    );
}

#[test]
fn touching_towers_never_share_the_triple() {
    // A terrace of towers in one street: each is picked, then nudged against
    // the ones already placed that touch it (the rule `lots::attach` applies).
    let mut placed: Vec<(i32, i32, (u8, u8), DesignKey)> = Vec::new();
    for i in 0..40i32 {
        let x = i * 2;
        let mut s = spec(0x1234_5678u64.wrapping_mul(i as u64 + 1), BuildingStyle::ModernGlass, (2, 2), 22);
        let clash = |k: DesignKey| {
            placed.iter().any(|&(nx, ny, (nw, nh), nk)| {
                let gap_x = (x - (nx + nw as i32)).max(nx - (x + 2));
                let gap_y = 0i32.max(-(0));
                gap_x <= 1 && gap_y <= 1 && nk == k
            })
        };
        if let Some(seed) = nudge_seed(&s, clash) {
            s.seed = seed;
        }
        let k = key_of(&s).expect("generated");
        placed.push((x, 0, (2, 2), k));
    }
    for (i, a) in placed.iter().enumerate() {
        for b in &placed[i + 1..] {
            let gap = (a.0 - (b.0 + 2)).max(b.0 - (a.0 + 2));
            if gap <= 1 {
                assert_ne!(a.3, b.3, "touching towers at {} and {} share {:?}", a.0, b.0, a.3);
            }
        }
    }
}

#[test]
fn every_tower_draws_inside_its_lot_and_its_height() {
    for i in 0..120u64 {
        let fp = [(1, 1), (1, 2), (2, 2)][(i as usize) % 3];
        let storeys = 10 + (i % 25) as u8;
        let s = spec(0xABCD_1234u64.wrapping_mul(i + 1), district(i as usize), fp, storeys);
        let d = design_of(&s).expect("generated");
        let mut sprite = crate::Sprite::new(1, 1);
        crate::draw(&s, &Light::day(), &mut sprite);
        let (min_x, max_x) = (-d.bd * 32.0, d.bw * 32.0);
        let (min_y, max_y) = (-(d.z_crown as f32), (d.bw + d.bd) * 16.0);
        let mut top_z = 0u16;
        for y in 0..sprite.h {
            for x in 0..sprite.w {
                let c = sprite.px[y * sprite.w + x];
                if (c >> 24) < 0x80 {
                    continue;
                }
                // The sprite's pixels are screen coordinates; measure from the
                // lot's own ground corner (the anchor at `ox`, `oy`).
                let (fx, fy) = ((x as i32 - sprite.ox) as f32, (y as i32 - sprite.oy) as f32);
                assert!(
                    fx >= min_x - 2.0 && fx <= max_x + 2.0 && fy >= min_y - 4.0 && fy <= max_y + 2.0,
                    "design {i} {d:?} drew at ({x},{y}) = ({fx},{fy}) outside x {min_x}..{max_x} y {min_y}..{max_y}"
                );
                top_z = top_z.max(sprite.depth[y * sprite.w + x]);
            }
        }
        assert!(
            top_z as i32 <= d.z_crown,
            "design {i} draws {} px high, its crown is {}",
            top_z,
            d.z_crown
        );
    }
}

#[test]
fn no_flat_cyan_band_on_a_generated_tower() {
    // B99d's rule, for the crowns the generator makes: a tower's top is a warm
    // lamp at night or metal, never a band of saturated cyan.
    for i in 0..40u64 {
        let s = spec(0x77u64.wrapping_mul(i + 1), district(i as usize), (2, 2), 26);
        for light in [
            Light::day(),
            crate::light_for([1.0, 1.0, 1.0], 0.60, 16.5),
            Light::night(),
        ] {
            let mut sprite = crate::Sprite::new(1, 1);
            crate::draw(&s, &light, &mut sprite);
            for &c in &sprite.px {
                if (c >> 24) < 0x80 {
                    continue;
                }
                let (r, g, b) = ((c >> 16) & 0xFF, (c >> 8) & 0xFF, c & 0xFF);
                assert!(
                    !(b > 0xD0 && g > 0xC0 && r < 0x60),
                    "design {i} paints a cyan pixel #{:06x} at bucket {}",
                    c & 0xFF_FFFF,
                    light.bucket
                );
            }
        }
    }
}

#[test]
fn no_generated_tower_has_a_floating_crown() {
    // H32's bug class: a crown that reads as a slab hanging in the air. The
    // rule is `lots::tests::no_sprite_has_a_floating_roof`'s: a shape 6+ px
    // wide, 4+ rows tall, with a 4+ row gap under it.
    for i in 0..300u64 {
        let fp = [(1, 1), (1, 2), (2, 2)][(i as usize) % 3];
        let storeys = 10 + (i % 25) as u8;
        let s = spec(0x5EEDu64.wrapping_mul(i + 1), district(i as usize), fp, storeys);
        let d = design_of(&s).expect("generated");
        let mut sprite = crate::Sprite::new(1, 1);
        crate::draw(&s, &Light::day(), &mut sprite);
        for x in 0..sprite.w {
            let mut runs: Vec<(usize, usize)> = Vec::new();
            let mut start: Option<usize> = None;
            for y in 0..sprite.h {
                let on = sprite.px[y * sprite.w + x] != 0;
                match (on, start) {
                    (true, None) => start = Some(y),
                    (false, Some(a)) => {
                        runs.push((a, y - 1));
                        start = None;
                    }
                    _ => {}
                }
            }
            if let Some(a) = start {
                runs.push((a, sprite.h - 1));
            }
            for w in runs.windows(2) {
                let (a0, a1) = w[0];
                let (b0, _) = w[1];
                let upper = a1 - a0 + 1;
                let gap = b0 - a1 - 1;
                let mut width = 1;
                let mut xx = x;
                while xx > 0 && sprite.px[a0 * sprite.w + xx - 1] != 0 {
                    xx -= 1;
                    width += 1;
                }
                let mut xx = x;
                while xx + 1 < sprite.w && sprite.px[a0 * sprite.w + xx + 1] != 0 {
                    xx += 1;
                    width += 1;
                }
                if width >= 6 && upper >= 4 && gap >= 4 && std::env::var("B73B_ASCII").is_ok() {
                    println!("design {i} {d:?} sprite {}x{} ox {} oy {}", sprite.w, sprite.h, sprite.ox, sprite.oy);
                    for y in (a1.saturating_sub(6))..(b0 + 6).min(sprite.h) {
                        let mut line = String::new();
                        for xx in x.saturating_sub(25)..(x + 25).min(sprite.w) {
                            line.push(if sprite.px[y * sprite.w + xx] != 0 { '#' } else { '.' });
                        }
                        println!("{y:>4} {line}");
                    }
                }
                assert!(
                    !(width >= 6 && upper >= 4 && gap >= 4),
                    "design {i} ({:?}/{:?}/{:?} top {:?} base {:?} massing {:?}): column {x} has a {width}-wide, {upper}-row slab {gap} rows above the body",
                    d.body, d.facade, d.material, d.top, d.base, d.massing
                );
            }
        }
    }
}


#[test]
fn the_skyline_keeps_the_old_height_range() {
    // Round 2 item 1: the tallest towers of a grown city are as tall as the old
    // catalogue's (its towers ran 120-265 px; a generated tower's height is its
    // crown height), and the profile is varied: short, mid and tall all exist.
    let mut heights = Vec::new();
    for i in 0..240u64 {
        let storeys = 10 + (i % 25) as u8; // the sim's own 10-34 range
        let s = spec(0xC0FFEEu64.wrapping_mul(i + 1), BuildingStyle::ModernGlass, (2, 2), storeys);
        heights.push(design_of(&s).expect("generated").z_crown);
    }
    heights.sort_unstable();
    let min = heights[0];
    let median = heights[heights.len() / 2];
    let max = heights[heights.len() - 1];
    assert!(max >= 250, "the tallest generated tower is {max} px, the old art reached 265");
    assert!(min <= 190, "the shortest generated tower is {min} px: no mid-height profile");
    assert!(median < max - 20, "heights are a wall ({min}/{median}/{max})");
}

#[test]
fn crowns_carry_their_own_colours_and_most_are_dark() {
    // Round 2 item 3: a tower may light its crown in its own colour; most towers
    // are windows only.
    let mut lit = 0;
    let mut pals = std::collections::HashSet::new();
    let mut led = 0;
    let n = 200;
    for i in 0..n {
        let s = spec(0xBEEFu64.wrapping_mul(i as u64 + 1), BuildingStyle::ModernGlass, (2, 2), 26);
        let d = design_of(&s).expect("generated");
        if d.crown_lights {
            lit += 1;
            pals.insert(d.crown_pal);
        }
        led += d.led_edge as usize;
    }
    assert!(lit * 3 < n, "{lit} of {n} towers light their crowns: most should be windows only");
    assert!(lit > n / 20, "only {lit} of {n} towers light a crown: some should");
    assert!(pals.len() >= 3, "crown palettes are not varied: {pals:?}");
    assert!(led > 0 && led < n / 4, "{led} LED edges of {n}");
}

// ---------------------------------------------------------------------------
// B73c: every family, its variety and its determinism
// ---------------------------------------------------------------------------

use crate::BuildingType;

/// The families the brief names, each with the civic program it must keep.
pub(crate) fn b73c_families() -> Vec<(crate::BuildingType, (u8, u8), u8)> {
    use crate::BuildingType as T;
    vec![
        (T::HouseGenerated, (1, 1), 2),
        (T::HouseGenerated, (2, 1), 2),
        (T::TownhouseGenerated, (1, 2), 3),
        (T::ShopGenerated, (2, 1), 3),
        (T::ApartmentGenerated, (2, 2), 5),
        (T::OfficeGenerated, (2, 2), 5),
        (T::IndustrialGenerated, (2, 2), 2),
        (T::CivicSchool, (3, 2), 2),
        (T::CivicFireStation, (2, 1), 2),
        (T::CivicLibrary, (2, 2), 2),
        (T::CivicTownHall, (2, 2), 3),
        (T::CivicHospital, (3, 2), 4),
        (T::CivicChurch, (2, 2), 3),
    ]
}

/// A spec of one family at lot `i`: a different seed, street theme, district,
/// height and era, the way 100 lots of a type in a grown city differ.
pub(crate) fn b73c_spec(bt: BuildingType, footprint: (u8, u8), storeys: u8, i: u64) -> BuildingSpec {
    let seed = 0x9E37_79B9u64.wrapping_mul(i + 1) ^ 0x5DEE_CE66u64;
    let mut s = bt.default_spec(seed, ((i * 37 + 11) % 251) as u8);
    s.footprint = footprint;
    s.storeys = storeys + (i % 3) as u8;
    s.style = [
        BuildingStyle::NewEngland,
        BuildingStyle::BrickMainStreet,
        BuildingStyle::European,
        BuildingStyle::Suburban,
        BuildingStyle::ModernGlass,
        BuildingStyle::HighEnd,
        BuildingStyle::Industrial,
    ][(i as usize) % 7];
    s.biome = [
        BiomeStyle::Temperate,
        BiomeStyle::Temperate,
        BiomeStyle::Desert,
        BiomeStyle::Alpine,
        BiomeStyle::Tropical,
        BiomeStyle::Tundra,
        BiomeStyle::Coastal,
        BiomeStyle::Highlands,
        BiomeStyle::Savanna,
        BiomeStyle::Swamp,
    ][(i as usize) % 10];
    s
}

fn drawn(spec: &BuildingSpec, light: &Light) -> crate::Sprite {
    let mut sp = crate::Sprite::new(1, 1);
    crate::draw(spec, light, &mut sp);
    sp
}

/// How much two sprites differ, as a share of the pixels either of them draws.
/// A pixel counts as different when its colour is more than 24 away in total
/// channel distance, or when one draws and the other does not.
fn mismatch(a: &crate::Sprite, b: &crate::Sprite, ox: i32, oy: i32) -> f32 {
    let (wa, ha) = (a.w as i32, a.h as i32);
    let (wb, hb) = (b.w as i32, b.h as i32);
    let x0 = -ox;
    let y0 = -oy;
    let x1 = (wa.max(wb - ox)).max(x0 + 1);
    let y1 = (ha.max(hb - oy)).max(y0 + 1);
    let (mut diff, mut union) = (0usize, 0usize);
    for y in y0..y1 {
        for x in x0..x1 {
            let pa = if x >= 0 && y >= 0 && x < wa && y < ha {
                a.px[(y * wa + x) as usize]
            } else {
                0
            };
            let (bx, by) = (x + ox, y + oy);
            let pb = if bx >= 0 && by >= 0 && bx < wb && by < hb {
                b.px[(by * wb + bx) as usize]
            } else {
                0
            };
            let da = (pa >> 24) >= 0x80;
            let db = (pb >> 24) >= 0x80;
            if !da && !db {
                continue;
            }
            union += 1;
            if da != db {
                diff += 1;
                continue;
            }
            let d = ((pa >> 16) & 0xFF) as i32 - ((pb >> 16) & 0xFF) as i32;
            let e = ((pa >> 8) & 0xFF) as i32 - ((pb >> 8) & 0xFF) as i32;
            let f = (pa & 0xFF) as i32 - (pb & 0xFF) as i32;
            if d.abs() + e.abs() + f.abs() > 24 {
                diff += 1;
            }
        }
    }
    diff as f32 / union.max(1) as f32
}

/// the owner's target (D82): at least 100 visibly different variants of every type.
/// "Visibly different" = two of them side by side are clearly not the same
/// building: at 1× at least 6 % of the pixels either draws differ (>72 pixels
/// on a 40×30 house — more than a door or a window, so a recolour of one detail
/// does not count).
#[test]
fn every_family_makes_a_hundred_visibly_different_buildings() {
    let light = Light::day();
    for (bt, fp, storeys) in b73c_families() {
        let sprites: Vec<crate::Sprite> = (0..100)
            .map(|i| drawn(&b73c_spec(bt, fp, storeys, i), &light))
            .collect();
        let (ox, oy) = (sprites[0].ox, sprites[0].oy);
        let mut closest = (1.0f32, 0usize, 0usize);
        for i in 0..sprites.len() {
            for j in (i + 1)..sprites.len() {
                let m = mismatch(&sprites[i], &sprites[j], ox, oy);
                if m < closest.0 {
                    closest = (m, i, j);
                }
            }
        }
        assert!(
            closest.0 >= 0.06,
            "{bt:?}: designs {} and {} are the same building ({:.2}% of pixels differ)",
            closest.1,
            closest.2,
            closest.0 * 100.0
        );
    }
}

/// The brief's second number: ≥ 200 combinations over 1000 seeds, per family.
#[test]
fn a_thousand_seeds_make_two_hundred_designs_per_family() {
    for (bt, fp, storeys) in b73c_families() {
        let mut seen = std::collections::HashSet::new();
        for i in 0..1000u64 {
            let s = b73c_spec(bt, fp, storeys, i);
            if let Some(d) = design_of(&s) {
                seen.insert(format!(
                    "{:?}{:?}{:?}{:?}{:?}{:?}{:?}{:?}{:?}",
                    d.plan, d.roof, d.roof_mat, d.finish, d.paint, d.facade, d.material, d.porch, d.top
                ));
            }
        }
        assert!(
            seen.len() >= 200,
            "{bt:?}: 1000 seeds gave only {} design combinations",
            seen.len()
        );
    }
}

/// The same lot always gives the same building, for every family.
#[test]
fn the_same_lot_always_gives_the_same_building() {
    for (bt, fp, storeys) in b73c_families() {
        for i in [0u64, 7, 41] {
            let s = b73c_spec(bt, fp, storeys, i);
            let a = design_of(&s).expect("generated");
            let b = design_of(&s).expect("generated");
            assert_eq!(format!("{a:?}"), format!("{b:?}"), "{bt:?} seed {i} is not deterministic");
        }
    }
}

/// Neighbours are never the same building: the rule `lots::attach` applies over
/// a row of touching lots, for every family.
#[test]
fn touching_neighbours_never_share_a_design() {
    for (bt, fp, storeys) in b73c_families() {
        let mut placed: Vec<(i32, i32, (u8, u8), DesignKey)> = Vec::new();
        let (w, h) = (fp.0 as i32, fp.1 as i32);
        for i in 0..40i32 {
            let x = i * (w + 1);
            let mut s = b73c_spec(bt, fp, storeys, i as u64);
            let clash = |k: DesignKey| {
                placed.iter().any(|&(nx, ny, (nw, nh), nk)| {
                    let gap_x = (x - (nx + nw as i32)).max(nx - (x + w));
                    let gap_y = (0 - (ny + nh as i32)).max(ny - (0 + h));
                    gap_x <= 1 && gap_y <= 1 && nk == k
                })
            };
            if let Some(seed) = nudge_seed(&s, clash) {
                s.seed = seed;
            }
            let d = design_of(&s).expect("generated");
            let k = d.key();
            let clash_after = placed.iter().any(|&(nx, ny, (nw, nh), nk)| {
                let gap_x = (x - (nx + nw as i32)).max(nx - (x + w));
                let gap_y = (0 - (ny + nh as i32)).max(ny - (0 + h));
                gap_x <= 1 && gap_y <= 1 && nk == k
            });
            assert!(!clash_after, "{bt:?}: house {i} is identical to its neighbour");
            placed.push((x, 0, (w as u8, h as u8), k));
        }
    }
}

/// Every building draws inside its lot: the drawn pixels never reach past the
/// footprint's projected ground diamond (the B74 overlap audit's rule).
#[test]
fn every_family_draws_inside_its_lot() {
    let light = Light::day();
    for (bt, fp, storeys) in b73c_families() {
        for i in 0..24u64 {
            let s = b73c_spec(bt, fp, storeys, i);
            let sp = drawn(&s, &light);
            let (fw, fh) = (fp.0 as i32, fp.1 as i32);
            // The lot's ground diamond: from the anchor (north corner) the
            // diamond spans fw*32 px right-of-anchor on the x edge and fh*32 on
            // the y edge, and (fw+fh)*16 px down. Allow the roof's eave and the
            // foundation a couple of pixels of lip.
            let mut top = i32::MAX;
            let mut bottom = i32::MIN;
            let mut left = i32::MAX;
            let mut right = i32::MIN;
            for y in 0..sp.h {
                for x in 0..sp.w {
                    if (sp.px[y * sp.w + x] >> 24) >= 0x80 {
                        top = top.min(y as i32);
                        bottom = bottom.max(y as i32);
                        left = left.min(x as i32);
                        right = right.max(x as i32);
                    }
                }
            }
            let (ox, oy) = (sp.ox, sp.oy);
            assert!(left >= ox - (fh * 32) - 8, "{bt:?} {i}: draws {} px left of its lot", ox - left);
            assert!(right <= ox + fw * 32 + 8, "{bt:?} {i}: draws {} px right of its lot", right - ox);
            assert!(bottom <= oy + (fw + fh) * 16 + 10, "{bt:?} {i}: draws below its lot");
            assert!(top >= oy - 160, "{bt:?} {i}: draws above its box");
        }
    }
}

#[test]
fn b110_distinct_designs_per_family_exceeds_3x() {
    use std::collections::HashSet;
    for (bt, fp, storeys) in b73c_families() {
        let mut keys = HashSet::new();
        for i in 0..200u64 {
            let mut s = b73c_spec(bt, fp, storeys, i.wrapping_mul(0x9E37_79B9) ^ 0xB110);
            s.style = district(i as usize);
            let k = key_of(&s).expect("generated");
            keys.insert(k);
        }
        assert!(
            keys.len() >= 100,
            "B110: {:?} produced only {} distinct DesignKeys out of 200 seeds (expected >= 100)",
            bt,
            keys.len()
        );
    }
    let mut tower_keys = HashSet::new();
    for i in 0..200u64 {
        let s = spec(i.wrapping_mul(0x9E37_79B9) ^ 0x70E7, district(i as usize), (2, 2), 18 + (i % 16) as u8);
        tower_keys.insert(key_of(&s).expect("tower"));
    }
    assert!(
        tower_keys.len() >= 150,
        "B110: Tower produced only {} distinct DesignKeys out of 200 seeds",
        tower_keys.len()
    );
}

#[test]
fn b110_touching_towers_never_share_crown_or_lattice() {
    let mut placed: Vec<(i32, Design)> = Vec::new();
    for i in 0..50i32 {
        let x = i * 3;
        let mut s = spec(0x5555_1234u64.wrapping_mul(i as u64 + 1), BuildingStyle::ModernGlass, (2, 2), 20 + (i % 10) as u8);
        let clash = |k: DesignKey| {
            placed.iter().any(|(nx, nd)| {
                let nk = nd.key();
                let gap = (x - (nx + 2)).max(*nx - (x + 2));
                if gap > 1 {
                    return false;
                }
                nk == k
                    || nk.top == k.top
                    || (nk.body, nk.facade, nk.material) == (k.body, k.facade, k.material)
                    || (matches!(k.facade, Facade::Diagrid | Facade::Exoskeleton)
                        && matches!(nk.facade, Facade::Diagrid | Facade::Exoskeleton)
                        && (nk.facade, nk.variant_id) == (k.facade, k.variant_id))
            })
        };
        if let Some(seed) = nudge_seed(&s, clash) {
            s.seed = seed;
        }
        placed.push((x, design_of(&s).expect("tower")));
    }
    for (i, (ax, ad)) in placed.iter().enumerate() {
        for (bx, bd) in &placed[i + 1..] {
            if (ax - (bx + 2)).max(*bx - (ax + 2)) <= 1 {
                assert_ne!(ad.key(), bd.key(), "touching towers share full DesignKey");
                assert_ne!(ad.top, bd.top, "touching towers at {ax} and {bx} share crown {:?}", ad.top);
                if matches!(ad.facade, Facade::Diagrid | Facade::Exoskeleton)
                    && matches!(bd.facade, Facade::Diagrid | Facade::Exoskeleton)
                {
                    assert_ne!(
                        (ad.facade, ad.variant_id),
                        (bd.facade, bd.variant_id),
                        "touching towers at {ax} and {bx} share lattice {:?}",
                        ad.facade
                    );
                }
            }
        }
    }
}

#[test]
fn b110_street_variety_under_5_percent_within_3_lots() {
    for (bt, fp, storeys) in b73c_families() {
        let mut placed: Vec<(i32, DesignKey)> = Vec::new();
        let w = fp.0 as i32;
        for i in 0..60i32 {
            let x = i * (w + 1);
            let mut s = b73c_spec(bt, fp, storeys, (i as u64 + 1).wrapping_mul(0x9E37));
            let clash = |k: DesignKey| {
                placed.iter().any(|&(nx, nk)| {
                    let gap = (x - (nx + w)).max(nx - (x + w));
                    gap <= 7
                        && (nk == k
                            || (nk.roof, nk.roof_tint, nk.finish, nk.paint, nk.facade, nk.material)
                                == (k.roof, k.roof_tint, k.finish, k.paint, k.facade, k.material))
                })
            };
            if let Some(seed) = nudge_seed(&s, clash) {
                s.seed = seed;
            }
            placed.push((x, key_of(&s).expect("generated")));
        }
        let mut repeats = 0usize;
        for (idx, &(ax, ak)) in placed.iter().enumerate() {
            let rep = placed.iter().enumerate().any(|(j, &(bx, bk))| {
                j != idx
                    && (ax - (bx + w)).max(bx - (ax + w)) <= 7
                    && (ak == bk
                        || (ak.roof, ak.roof_tint, ak.finish, ak.paint, ak.facade, ak.material)
                            == (bk.roof, bk.roof_tint, bk.finish, bk.paint, bk.facade, bk.material))
            });
            if rep {
                repeats += 1;
            }
        }
        let pct = repeats as f32 * 100.0 / placed.len() as f32;
        assert!(pct < 5.0, "{bt:?}: within-3-lots repeat rate {pct:.1}% >= 5%");
    }
}

/// B166: a civic program volume (a school hall, a church tower) shifts the
/// planned wing beside it, and at some lot sizes what was left of the wing was
/// a sliver 0.09 tiles wide — narrower than the roof's own eave. The shadow
/// pass built its rect from those bounds and panicked on the inside-out
/// rectangle (`min = 70.47542, max = 70.470924`: swamp seed 222, a 4 x 3
/// school). No design may hand the renderer a wing that thin, and no roof rect
/// may come out sideways.
#[test]
fn no_wing_is_left_a_sliver_and_no_roof_rect_is_inside_out() {
    let light = Light::day();
    for (bt, fp, storeys) in b73c_families() {
        let civic = matches!(
            bt,
            crate::BuildingType::CivicSchool | crate::BuildingType::CivicFireStation | crate::BuildingType::CivicChurch
        );
        for i in 0..400u64 {
            let sp = drawn(&b73c_spec(bt, fp, storeys, i), &light);
            let Some(r) = sp.roof else { continue };
            let (w, h) = (r.x1 - r.x0, r.y1 - r.y0);
            assert!(
                w > 0.0 && h > 0.0,
                "{bt:?} seed {i}: roof rect inside out ({}, {}) x ({}, {})",
                r.x0,
                r.x1,
                r.y0,
                r.y1
            );
            if civic {
                assert!(
                    w >= 0.25 && h >= 0.25,
                    "{bt:?} seed {i}: the roof is a {w} x {h} sliver, thinner than its own two 0.05 shadow insets"
                );
            }
        }
    }
}

// -----------------------------------------------------------------------------
// B230: regional style sets
// -----------------------------------------------------------------------------

/// Lot `i` of a family in style set `set`, built in `era`, under one of the
/// set's parent cities.
fn b230_spec(bt: BuildingType, fp: (u8, u8), storeys: u8, i: u64, set: map::arch::StyleSet, era: u8) -> BuildingSpec {
    let mut s = b73c_spec(bt, fp, storeys, i);
    let ps = map::arch::parents_of(set);
    let parent = ps[(i as usize) % ps.len()];
    s.arch = map::arch::LotArch { set, parent, era, later: false }.pack();
    s
}

fn b230_tower(i: u64, set: map::arch::StyleSet, era: u8) -> BuildingSpec {
    let mut s = spec(i.wrapping_mul(0x9E37_79B9) ^ 0x230, district(i as usize), (3, 3), 14 + (i % 18) as u8);
    let ps = map::arch::parents_of(set);
    s.arch = map::arch::LotArch { set, parent: ps[(i as usize) % ps.len()], era, later: false }.pack();
    s
}

/// The T30 rule inside every set and era: a row of touching lots never repeats
/// a design, through the same nudge `lots::attach` uses.
#[test]
fn b230_touching_neighbours_never_share_a_design_in_any_set() {
    for set in map::arch::StyleSet::ALL {
        for era in [1u8, 3, 4] {
            for (bt, fp, storeys) in b73c_families() {
                let mut placed: Vec<(i32, (u8, u8), DesignKey)> = Vec::new();
                let (w, h) = (fp.0 as i32, fp.1 as i32);
                for i in 0..16i32 {
                    let x = i * (w + 1);
                    let mut s = b230_spec(bt, fp, storeys, i as u64, set, era);
                    let near = |k: DesignKey, placed: &Vec<(i32, (u8, u8), DesignKey)>| {
                        placed.iter().any(|&(nx, (nw, nh), nk)| {
                            let gap_x = (x - (nx + nw as i32)).max(nx - (x + w));
                            let gap_y = (0 - nh as i32).max(-h);
                            gap_x <= 1 && gap_y <= 1 && nk == k
                        })
                    };
                    if let Some(seed) = nudge_seed(&s, |k| near(k, &placed)) {
                        s.seed = seed;
                    }
                    let k = design_of(&s).expect("generated").key();
                    assert!(!near(k, &placed), "{set:?} era {era} {bt:?}: lot {i} repeats its neighbour");
                    placed.push((x, fp, k));
                }
            }
        }
    }
}

/// Each set still gives many designs per family (B73c's variety, inside the
/// set's own vocabulary).
#[test]
fn b230_every_set_keeps_variety() {
    use std::collections::HashSet;
    let mut report = Vec::new();
    for set in map::arch::StyleSet::ALL {
        for (bt, fp, storeys) in b73c_families() {
            let mut keys = HashSet::new();
            for i in 0..120u64 {
                let s = b230_spec(bt, fp, storeys, i.wrapping_mul(0x9E37_79B9) ^ 0xB230, set, 1 + (i % 4) as u8);
                keys.insert(key_of(&s).expect("generated"));
            }
            report.push(format!("{set:?} {bt:?}: {}", keys.len()));
            assert!(keys.len() >= 60, "{set:?} {bt:?}: only {} designs of 120", keys.len());
        }
        let mut towers = HashSet::new();
        for i in 0..120u64 {
            towers.insert(key_of(&b230_tower(i, set, 3 + (i % 2) as u8)).expect("tower"));
        }
        report.push(format!("{set:?} Tower: {}", towers.len()));
        assert!(towers.len() >= 60, "{set:?} towers: only {} designs of 120", towers.len());
    }
    eprintln!("{}", report.join("\n"));
}

/// Every set's buildings draw inside their lot and box (the B74/B100 rule).
#[test]
fn b230_every_set_fits_its_lot() {
    let day = Light::day();
    for set in map::arch::StyleSet::ALL {
        for era in [0u8, 2, 4] {
            for (bt, fp, storeys) in b73c_families() {
                for i in 0..6u64 {
                    let s = b230_spec(bt, fp, storeys, i, set, era);
                    let sp = drawn(&s, &day);
                    let (fw, fh) = (fp.0 as i32, fp.1 as i32);
                    let mut box_ = (i32::MAX, i32::MIN, i32::MAX, i32::MIN);
                    for y in 0..sp.h {
                        for x in 0..sp.w {
                            if (sp.px[y * sp.w + x] >> 24) >= 0x80 {
                                box_ = (box_.0.min(y as i32), box_.1.max(y as i32), box_.2.min(x as i32), box_.3.max(x as i32));
                            }
                        }
                    }
                    let (ox, oy) = (sp.ox, sp.oy);
                    let tag = format!("{set:?} era {era} {bt:?} {i}");
                    assert!(box_.2 >= ox - fh * 32 - 8, "{tag}: draws {} px left of its lot: {:?}", ox - fh * 32 - box_.2, design_of(&s).map(|d| (d.plan, d.roof, d.finish, d.base, d.facade, d.ornament, d.porch, d.eaves, d.w, d.d)));
                    assert!(box_.3 <= ox + fw * 32 + 8, "{tag}: draws right of its lot");
                    assert!(box_.1 <= oy + (fw + fh) * 16 + 10, "{tag}: draws below its lot");
                }
            }
        }
    }
}

/// Minimum lit pane pixels a generated tower must show at night, at the
/// library's default scale (measured floor across all sets and eras: 62).
const TOWER_LIT_FLOOR: usize = 8;

/// Night: no windowless slab, in any style set (B72 window lights, B148).
///
/// Two rules, deliberately kept apart. **Every part draws windows** — lit or
/// not, a building with no glass at all is the dark slab B230 forbids; a
/// building whose lights are simply off is fine (the sim decides that, B72).
/// And **a set lights its windows about as often as the legacy kit** does for
/// the same lots, so a region keeps the city's night rhythm.
///
/// Deliberately *not* wrapped in `worldscale::with_scale(Real, ...)`: that
/// switch is process-wide, this binary runs 50 tests in parallel, and a
/// mid-run flip made four unrelated legacy tests draw the wrong art. The unit
/// test pins the rule at the library's default scale; the product-view night
/// proof is in the rendered frames.
#[test]
fn b230_every_set_lights_its_windows_at_night() {
    let night = Light::night();
    // Lit pane pixels + exported switchable panes: what the city can light.
    let lit = |s: &BuildingSpec| {
        let sp = drawn(s, &night);
        sp.px.iter()
            .filter(|&&c| (c >> 24) >= 0x80 && ((c >> 24) == 0xFE || crate::lots::night_light(c).is_some()))
            .count()
            + sp.win.len()
    };
    // Any window at all: a lit pane, or the kit's own unlit glass (the colour
    // `parts::draw_window` and `paint::pane` bake a dark window to).
    let glassy = |c: u32| {
        let (r, g, b) = (((c >> 16) & 0xFF) as i32, ((c >> 8) & 0xFF) as i32, (c & 0xFF) as i32);
        const NIGHT: [i32; 3] = [0x1a, 0x22, 0x32];
        const DAY: [i32; 3] = [0x3a, 0x48, 0x5e];
        let d = |t: [i32; 3]| (r - t[0]).abs() + (g - t[1]).abs() + (b - t[2]).abs();
        d(NIGHT) < 24 || d(DAY) < 24
    };
    let panes = |s: &BuildingSpec| {
        let sp = drawn(s, &night);
        sp.win.len()
            + sp.px.iter()
                .filter(|&&c| {
                    let a = c >> 24;
                    a >= 0x80 && (a == 0xFE || crate::lots::night_light(c).is_some() || glassy(c))
                })
                .count()
    };
    let families = b73c_families();

    // Rule 1: nothing is a blank slab. Legacy too — the kit is shared, so a
    // wall with no window at all is a bug in both.
    let mut blank: Vec<String> = Vec::new();
    let mut unexported = 0usize;
    let mut parts = 0usize;
    for (bt, fp, st) in &families {
        for i in 0..10u64 {
            let s = b73c_spec(*bt, *fp, *st, i);
            parts += 1;
            if drawn(&s, &night).win.is_empty() {
                unexported += 1;
            }
            if panes(&s) == 0 {
                blank.push(format!("legacy {bt:?} {i}"));
            }
        }
    }
    for set in map::arch::StyleSet::ALL {
        for era in [1u8, 3, 4] {
            for (bt, fp, st) in &families {
                for i in 0..10u64 {
                    let s = b230_spec(*bt, *fp, *st, i, set, era);
                    parts += 1;
                    if drawn(&s, &night).win.is_empty() {
                        unexported += 1;
                    }
                    if panes(&s) == 0 {
                        blank.push(format!("{set:?} era {era} {bt:?} {i}"));
                    }
                }
            }
        }
    }
    let mut unlit: Vec<String> = Vec::new();
    for set in map::arch::StyleSet::ALL {
        for era in [1u8, 3, 4] {
            for (bt, fp, st) in &families {
                for i in 0..10u64 {
                    if lit(&b230_spec(*bt, *fp, *st, i, set, era)) == 0 {
                        unlit.push(format!("{set:?} {era} {bt:?} {i}"));
                    }
                }
            }
        }
    }
    eprintln!(
        "night: {parts} parts, {unexported} export no switchable pane, {} blank, {} with every light off",
        blank.len(),
        unlit.len()
    );
    if !unlit.is_empty() {
        eprintln!("all lights off (legit): {}", unlit.join(", "));
    }
    assert!(
        blank.is_empty(),
        "{} parts draw no window at all (the dark-slab rule): {}",
        blank.len(),
        blank[..blank.len().min(12)].join(", ")
    );

    // Rule 2: a set lights its windows about as often as the legacy kit.
    let share = |code: Option<(map::arch::StyleSet, u8)>| {
        let (mut ok, mut n) = (0, 0);
        for (bt, fp, st) in &families {
            for i in 0..10u64 {
                let s = match code {
                    Some((set, era)) => b230_spec(*bt, *fp, *st, i, set, era),
                    None => b73c_spec(*bt, *fp, *st, i),
                };
                n += 1;
                if lit(&s) >= 6 {
                    ok += 1;
                }
            }
        }
        ok as f32 / n as f32
    };
    let legacy = share(None);
    let mut report = vec![format!("legacy {legacy:.2}")];
    for set in map::arch::StyleSet::ALL {
        for era in [1u8, 3, 4] {
            let v = share(Some((set, era)));
            report.push(format!("{set:?} {era}: {v:.2}"));
            // A dry or cold region really does build fewer, smaller windows
            // than a temperate one (Givoni: window-to-wall 10-15 % hot-arid vs
            // 25-40 % temperate), so the bar is a floor, not parity: no set may
            // fall below 0.70 or more than 15 points behind the legacy kit.
            assert!(v >= 0.70, "{set:?} era {era}: only {v:.2} of its parts light at night");
            assert!(
                v >= legacy - 0.15,
                "{set:?} era {era}: {v:.2} lit vs legacy {legacy:.2}"
            );
        }
    }

    // Rule 3: a tower is never a black slab — it carries a lit crown and panes.
    for set in map::arch::StyleSet::ALL {
        for i in 0..6u64 {
            let n = lit(&b230_tower(i, set, 3 + (i % 2) as u8));
            assert!(n >= TOWER_LIT_FLOOR, "{set:?} tower {i}: {n} lit pane pixels at night (floor {TOWER_LIT_FLOOR})");
        }
    }
    eprintln!("night-lit share (no churches): {}", report.join(", "));
}

/// Era-true (D191): a set's buildings must not be one design stretched
/// through the eras — the art bible's own critique of the pre-B230 kit. For
/// every set and family, the village, city and metropolis answers have to
/// differ in at least two of the walls, roof, opening, ornament, material or
/// ground floor.
#[test]
fn b230_every_family_changes_with_the_era() {
    let mut stuck: Vec<String> = Vec::new();
    for set in map::arch::StyleSet::ALL {
        for (bt, fp, st) in b73c_families() {
            let mut seen: Vec<String> = Vec::new();
            for era in [1u8, 3, 4] {
                let d = design_of(&b230_spec(bt, fp, st, 7, set, era)).expect("generated");
                let key = format!(
                    "{:?}/{:?}/{:?}/{:?}/{:?}/{:?}",
                    d.finish, d.roof, d.opening, d.ornament, d.material, d.base
                );
                if !seen.contains(&key) {
                    seen.push(key);
                }
            }
            if seen.len() < 2 {
                stuck.push(format!("{set:?} {bt:?}: {seen:?}"));
            }
        }
    }
    eprintln!("{} of the era answers are stuck", stuck.len());
    for s in &stuck {
        eprintln!("  {s}");
    }
    assert!(
        stuck.is_empty(),
        "{} set/family pairs do not change with the era: {}",
        stuck.len(),
        stuck[..stuck.len().min(8)].join(" | ")
    );
}

/// The same lot in the same set is the same building; a legacy code is the
/// pre-B230 building exactly.
#[test]
fn b230_deterministic_and_legacy_unchanged() {
    for (bt, fp, storeys) in b73c_families() {
        for i in [0u64, 9, 33] {
            let a = b230_spec(bt, fp, storeys, i, map::arch::StyleSet::Nordic, 2);
            assert_eq!(format!("{:?}", design_of(&a)), format!("{:?}", design_of(&a)));
            let mut legacy = b73c_spec(bt, fp, storeys, i);
            let before = format!("{:?}", design_of(&legacy));
            legacy.arch = 0;
            assert_eq!(before, format!("{:?}", design_of(&legacy)));
        }
    }
}

/// The sets really differ: the same lots in two sets share few designs and
/// their walls lean to the set's own materials.
#[test]
fn b230_sets_look_different() {
    use map::arch::StyleSet as S;
    let count = |set: S, f: Finish| {
        (0..60u64)
            .filter(|&i| design_of(&b230_spec(BuildingType::HouseGenerated, (2, 1), 2, i, set, 1)).unwrap().finish == f)
            .count()
    };
    // Adobe village homes are earth walls (stucco where a Spanish-revival
    // parent city leans to it).
    assert!(count(S::Adobe, Finish::Adobe) > 25, "adobe village homes are adobe");
    assert!(count(S::Adobe, Finish::Adobe) + count(S::Adobe, Finish::Stucco) > 55, "adobe village homes are earth or render");
    assert!(count(S::Nordic, Finish::Clapboard) + count(S::Nordic, Finish::Log) > 45, "nordic homes are board and log");
    assert!(count(S::EastAsian, Finish::Timber) > 30, "east asian village homes are timber and plaster");
    assert_eq!(count(S::Mediterranean, Finish::Clapboard), 0, "no clapboard on the Mediterranean");
    let flat = |set: S| {
        (0..60u64)
            .filter(|&i| design_of(&b230_spec(BuildingType::HouseGenerated, (2, 1), 2, i, set, 1)).unwrap().roof == RoofForm::Flat)
            .count()
    };
    assert!(flat(S::MiddleEastern) > 40 && flat(S::Nordic) == 0, "flat roofs in the dry set, none in the snowy one");
    // Deco in the city era for New York: setbacks and spires.
    let ny = (0..80u64)
        .filter(|&i| {
            let mut s = b230_tower(i, S::American, 3);
            s.arch = map::arch::LotArch { set: S::American, parent: map::arch::Parent::NewYork, era: 3, later: false }.pack();
            let d = design_of(&s).unwrap();
            matches!(d.massing, Massing::WeddingCake | Massing::OneStep) || matches!(d.top, Top::DecoSpire | Top::Ziggurat)
        })
        .count();
    assert!(ny > 50, "New York city-era towers step back or wear a Deco crown ({ny}/80)");
}

#[test]
#[ignore]
fn b230_debug() {
    use map::arch::StyleSet as S;
    for i in 0..8u64 {
        let s = b230_spec(BuildingType::HouseGenerated, (2, 1), 2, i, S::Adobe, 1);
        let d = design_of(&s).unwrap();
        eprintln!("adobe {i}: arch {:?} fin {:?} roof {:?}", map::arch::LotArch::unpack(s.arch), d.finish, d.roof);
    }
    let mut zero = std::collections::BTreeMap::<String, (u32, u32)>::new();
    for (bt, fp, st) in b73c_families() {
        for i in 0..60u64 {
            let s = b73c_spec(bt, fp, st, i);
            let d = design_of(&s).unwrap();
            let sp = drawn(&s, &Light::night());
            let n = sp.px.iter().filter(|&&c| (c >> 24) >= 0x80 && ((c >> 24) == 0xFE || crate::lots::night_light(c).is_some())).count();
            let e = zero.entry(format!("{bt:?} {:?}", d.facade)).or_default();
            e.1 += 1;
            if n < 6 { e.0 += 1; }
        }
    }
    for (k, (z, n)) in zero { if z > 0 { eprintln!("legacy {k}: {z}/{n} with <2 panes"); } }
}

/// B230 (continuation): each set must be recognisable by its walls, colours
/// and roofs, not the same kit house in every set. Over 40 lots of every
/// low-rise family in the village era, the share of (finish, paint, roof)
/// answers two sets have in common stays under a half for every pair.
#[test]
fn b230_sets_are_told_apart_by_walls_colours_and_roofs() {
    use std::collections::HashMap;
    let sets = map::arch::StyleSet::ALL;
    let mut hist: Vec<HashMap<String, f32>> = Vec::new();
    for set in sets {
        let mut h: HashMap<String, f32> = HashMap::new();
        let mut n = 0.0;
        for (bt, fp, st) in b73c_families().into_iter().take(7) {
            for i in 0..40u64 {
                let d = design_of(&b230_spec(bt, fp, st, i, set, 1)).expect("generated");
                *h.entry(format!("{:?}/{}/{:?}", d.finish, d.wall, d.roof)).or_default() += 1.0;
                n += 1.0;
            }
        }
        h.values_mut().for_each(|v| *v /= n);
        hist.push(h);
    }
    let mut worst = (0.0f32, String::new());
    for a in 0..sets.len() {
        for b in a + 1..sets.len() {
            let o: f32 = hist[a].iter().map(|(k, p)| p.min(*hist[b].get(k).unwrap_or(&0.0))).sum();
            if o > worst.0 {
                worst = (o, format!("{:?}/{:?}", sets[a], sets[b]));
            }
        }
    }
    eprintln!("most alike pair: {} share {:.2}", worst.1, worst.0);
    assert!(worst.0 < 0.5, "{} share {:.2} of their walls/colours/roofs", worst.1, worst.0);
}

/// B268 (H258 06) r2: the LED edge line steps with the massing. Each line
/// pixel must lie on (or within 1.5 px of) one of its own band's corner
/// lines — the old code ran the body's full corner from podium to top drawn
/// before the walls, so on a stepped tower only its off-wall overhangs
/// survived, a bright vertical line floating clear of the building.
#[test]
fn the_led_line_hugs_every_band() {
    use tower::bands;
    let light = crate::light_for([1.0, 1.0, 1.0], 1.0, 21.0);
    let mut tried = 0usize;
    for seed in 0..4000u64 {
        let s = spec(seed * 13 + 1, BuildingStyle::ModernGlass, (2, 2), 22);
        let Some(d) = design_of(&s) else { continue };
        if !d.led_edge || matches!(d.massing, Massing::None | Massing::SkyGarden | Massing::Staggered) {
            continue;
        }
        tried += 1;
        if tried > 3 {
            break;
        }
        let mut sprite = crate::Sprite::new(1, 1);
        crate::draw(&s, &light, &mut sprite);
        let bx = ((d.bw - d.w) / 2.0).max(0.0);
        let by = ((d.bd - d.d) / 2.0).max(0.0);
        let led = d.crown_lamp(&light, false) & 0x00FF_FFFF;
        let stray = {
            let mut stray = 0usize;
            let mut total = 0usize;
            // The crown's own lamps use the same colour and are not the corner
            // line: they live in (about) the crown band's top rows. The test
            // judges only pixels in the bands' z ranges.
            let crown_start = bands(&d).last().map(|b| b.z1).unwrap_or(0);
            for (y, x) in (0..sprite.h).flat_map(|y| (0..sprite.w).map(move |x| (y, x))) {
                let i = y * sprite.w + x;
                if (sprite.px[i] & 0x00FF_FFFF) != led {
                    continue;
                }
                // The crown's own lamps keep the same colour above the top
                // band; they are not the corner line. Only pixels inside the
                // bands' z range belong to the stepped corner line.
                if sprite.depth[i] as i32 > crown_start {
                    continue;
                }
                total += 1;
                let mut on = false;
                for b in bands(&d).iter().filter(|b| !b.garden) {
                    let cy_ = b.y1;
                    let (x0, y0) = crate::geom::project(b.x1, cy_, b.z0 as f32, sprite.ox as f32, sprite.oy as f32);
                    let (x1, y1) = crate::geom::project(b.x1, cy_, b.z1 as f32, sprite.ox as f32, sprite.oy as f32);
                    let (ax, ay) = (x as f32, y as f32);
                    let (bxp, byp) = (x0, y0);
                    let (cxp, cyp) = (x1, y1);
                    let (vx, vy) = (cxp - bxp, cyp - byp);
                    let l2 = vx * vx + vy * vy;
                    let t = if l2 <= 0.0 { 0.0 } else { (((ax - bxp) * vx + (ay - byp) * vy) / l2).clamp(0.0, 1.0) };
                    let dist = (ax - bxp - t * vx).hypot(ay - byp - t * vy);
                    if dist <= 1.5 {
                        on = true;
                    }
                }
                if !on {
                    stray += 1;
                    if stray < 8 {
                        eprintln!("stray led px u={} v={} depth={}", x, y, sprite.depth[i]);
                    }
                }
            }
            (stray, total)
        };
        assert!(
            stray.1 >= 8 && stray.0 == 0,
            "seed {}: {} led px, {} off every band corner line",
            seed * 13 + 1,
            stray.1,
            stray.0
        );
    }
    assert!(tried >= 2, "no led_edge stepped tower designs tried ({tried})");
}

#[test]
fn dbg_led_strays() {
    use tower::bands;
    let light = crate::light_for([1.0, 1.0, 1.0], 1.0, 21.0);
    let seed = 66u64;
    let s = spec(seed * 13 + 1, BuildingStyle::ModernGlass, (2, 2), 22);
    let d = design_of(&s).expect("d");
    eprintln!("massing={:?} body={:?} w={:.2} d={:.2} bw={:.2} bd={:.2} zpod={} ztop={} led={}", d.massing, d.body, d.w, d.d, d.bw, d.bd, d.z_podium, d.z_top, d.led_edge);
    for (i, b) in bands(&d).iter().enumerate() {
        eprintln!("band {i}: x [{:.3},{:.3}] y [{:.3},{:.3}] z [{},{}] garden {}", b.x0, b.x1, b.y0, b.y1, b.z0, b.z1, b.garden);
    }
    let mut sprite = crate::Sprite::new(1, 1);
    crate::draw(&s, &light, &mut sprite);
    let led = d.crown_lamp(&light, false) & 0x00FF_FFFF;
    let mut n = 0;
    for (y, x) in (0..sprite.h).flat_map(|y| (0..sprite.w).map(move |x| (y, x))) {
        if (sprite.px[y * sprite.w + x] & 0x00FF_FFFF) == led && n < 10 {
            eprintln!("led px u={} v={} depth {}", x, y, sprite.px[y * sprite.w + x] >> 24);
            n += 1;
        }
    }
}

/// B299a: the heights are a profile, not one clamp. An apartment or office block
/// used to draw 3-5 storeys whatever its lot (a downtown lot of 26 and an edge
/// lot of 8 came out the same), so every street lined up at one height. Now the
/// block follows the lot's rank with a per-lot spread: downtown is clearly
/// taller than the edge (D177), and two lots of the same rank draw different
/// heights. The towers' own spread is wider for the same reason.
#[test]
fn b299a_blocks_and_towers_do_not_line_up_at_one_height() {
    use std::collections::BTreeSet;
    let drawn = |f: BuildingFunction, style: BuildingStyle, storeys: u8, seed: u64| {
        let mut s = spec(seed, style, (2, 2), storeys);
        s.function = f;
        let d = design_of(&s).expect("generated");
        (d.z_top - d.z_podium).max(0) / d.floor.max(1)
    };
    for f in [BuildingFunction::Apartment, BuildingFunction::Office] {
        for style in [BuildingStyle::ModernGlass, BuildingStyle::BrickMainStreet] {
            let heights: Vec<i32> =
                (0..48u64).map(|i| drawn(f, style, 14, 0x51ED_0000 + i)).collect();
            let distinct: BTreeSet<i32> = heights.iter().copied().collect();
            assert!(
                distinct.len() >= 3,
                "{f:?}/{style:?}: 48 lots of 14 storeys drew only {distinct:?}"
            );
            // The peak stays downtown: every core lot is taller than every edge one.
            let edge = (0..24u64).map(|i| drawn(f, style, 6, 0x77E0_0000 + i)).max().unwrap();
            let core = (0..24u64).map(|i| drawn(f, style, 22, 0x77E0_0000 + i)).min().unwrap();
            assert!(core > edge, "{f:?}/{style:?}: core {core} is not above the edge {edge}");
        }
    }
    // Towers: two of one rank differ (the spread), and the top rank still wins.
    let t = |storeys: u8, seed: u64| drawn(BuildingFunction::Tower, BuildingStyle::ModernGlass, storeys, seed);
    let same: BTreeSet<i32> = (0..32u64).map(|i| t(20, 0xA5A5_0000 + i)).collect();
    assert!(same.len() >= 3, "32 towers of one rank drew {} heights", same.len());
    let top = (0..32u64).map(|i| t(26, 0x9000_0000 + i)).min().unwrap();
    let low = (0..32u64).map(|i| t(12, 0x9000_0000 + i)).max().unwrap();
    assert!(top > low, "the downtown peak ({top}) does not stand above the edge ({low})");
}

/// B299a: the flat plant deck is no longer the modal crown. H299 counted 58 of
/// 68 downtown towers wearing one; here the picker, with no venue on the lot
/// (a venue is drawn on a flat deck by construction), must keep it under the
/// brief's ~35 % and wear at least six other crowns.
#[test]
fn b299a_the_flat_deck_is_no_longer_the_modal_crown() {
    use std::collections::BTreeSet;
    for style in [BuildingStyle::ModernGlass, BuildingStyle::HighEnd, BuildingStyle::BrickMainStreet] {
        let mut flat = 0;
        let mut tops: BTreeSet<String> = BTreeSet::new();
        let n = 600u64;
        for i in 0..n {
            let s = spec(0x3000_0000 + i, style, (2, 2), 24);
            let d = design_of(&s).expect("generated");
            tops.insert(format!("{:?}", d.top));
            if d.top == Top::FlatPlant {
                flat += 1;
            }
        }
        assert!(tops.len() >= 6, "{style:?}: only {} crowns {tops:?}", tops.len());
        assert!(flat * 100 <= 35 * n, "{style:?}: {flat} of {n} towers wear a flat deck");
    }
}

/// B299a: a tall apartment or office block is not one extruded slab. Its body
/// names the massing its plan draws (L, cross, twin, corner, stepped, tapered),
/// and a tall block picks those plans more often than a plain box — so the
/// skyline skirt is a run of different masses, and the visual key no longer says
/// "Slab" about every one of them.
#[test]
fn b299a_tall_blocks_draw_bodies_other_than_the_slab() {
    use std::collections::{BTreeSet};
    for f in [BuildingFunction::Apartment, BuildingFunction::Office] {
        let mut bodies = BTreeSet::new();
        let mut plans = BTreeSet::new();
        let mut boxes = 0;
        let n = 300u64;
        for i in 0..n {
            let mut s = spec(0xB0D1_0000 + i, BuildingStyle::ModernGlass, (2, 2), 14);
            s.function = f;
            let d = design_of(&s).expect("generated");
            bodies.insert(format!("{:?}", d.body));
            plans.insert(format!("{:?}", d.plan));
            if d.plan == Plan::Box {
                boxes += 1;
            }
            // The body agrees with the plan that is drawn.
            match d.plan {
                Plan::L | Plan::Wing => assert_eq!(d.body, Body::LPlan),
                Plan::T | Plan::Cross => assert_eq!(d.body, Body::Cross),
                Plan::Split | Plan::TwinGable => assert_eq!(d.body, Body::Twin),
                Plan::Corner => assert_eq!(d.body, Body::Chamfered),
                Plan::Stepped => assert!(matches!(d.body, Body::Stacked | Body::Tapered)),
                // A slab is only a terrace row or a narrow infill, never a block.
                Plan::Row | Plan::Narrow => assert_eq!(d.body, Body::Slab),
                _ => assert_ne!(d.body, Body::Slab, "{:?} draws a slab", d.plan),
            }
        }
        assert!(
            bodies.len() >= 4,
            "{f:?}: only {} bodies for 300 tall blocks {bodies:?}",
            bodies.len()
        );
        let shaped = bodies.iter().filter(|b| *b != "Slab").count();
        assert!(shaped >= 4, "{f:?}: only {shaped} non-slab bodies {bodies:?}");
        assert!(plans.len() >= 5, "{f:?}: only {} plans {plans:?}", plans.len());
        assert!(boxes * 100 <= 25 * n as usize, "{f:?}: {boxes} of {n} tall blocks are a plain box");
    }
}

// -----------------------------------------------------------------------------
// B299b: the new tower plans
// -----------------------------------------------------------------------------

/// The first seed that the real picker draws as `body`, in one of the districts
/// that carries it.
fn tower_of_body(body: Body) -> (BuildingSpec, Design) {
    for style in [BuildingStyle::ModernGlass, BuildingStyle::HighEnd, BuildingStyle::BrickMainStreet] {
        for i in 0..800u64 {
            let s = spec(i.wrapping_mul(0x9E37_79B9) ^ 0x299B, style, (3, 2), 22);
            if let Some(d) = design_of(&s) {
                if d.body == body {
                    return (s, d);
                }
            }
        }
    }
    panic!("{body:?} is never picked");
}

fn night_pixels(sp: &crate::Sprite) -> usize {
    sp.px
        .iter()
        .filter(|&&c| {
            let a = c >> 24;
            a >= 0x80 && (a == 0xFE || crate::lots::night_light(c).is_some())
        })
        .count()
}

/// B299b: each of the five new plans is reachable from the picker (they are not
/// declared and never picked), draws a silhouette unlike one box, keeps its
/// windows (the facade painters run on every mass), and lights them at night.
#[test]
fn b299b_the_new_tower_plans_are_picked_and_change_the_silhouette() {
    let day = Light::day();
    let night = Light::night();
    for body in [Body::Setback, Body::PodiumSlab, Body::LPlan, Body::Twin, Body::Oval] {
        let (s, d) = tower_of_body(body);
        assert_eq!(d.body, body);
        let bands = tower::bands(&d);
        assert!(bands.len() >= 1, "{body:?} draws no band");
        let crown_bands = bands.iter().filter(|b| b.crown_band).count();
        assert_eq!(crown_bands, 1, "{body:?} has {crown_bands} crown bands");
        // Every band inside the lot, and no band inside out.
        for b in &bands {
            assert!(b.x1 - b.x0 >= 0.25 && b.y1 - b.y0 >= 0.25, "{body:?} band sliver {b:?}");
            assert!(b.x0 >= 0.0 && b.y0 >= 0.0 && b.x1 <= d.bw && b.y1 <= d.bd, "{body:?} outside the lot {b:?}");
        }
        // The shape itself: the bands stop being one prism.
        let widths: Vec<f32> = bands.iter().map(|b| b.x1 - b.x0).collect();
        match body {
            Body::Setback => assert!(
                bands.len() >= 4
                    && widths.windows(2).all(|w| w[1] <= w[0] + 0.001)
                    && widths[0] > widths[widths.len() - 1] + 0.05,
                "the setback does not step: {widths:?}"
            ),
            Body::PodiumSlab => {
                assert!(bands[0].x1 - bands[0].x0 > bands[1].x1 - bands[1].x0, "no podium under the slab");
                assert_eq!(bands[0].z0, d.z_podium);
            }
            Body::LPlan => {
                // Two masses of different heights: the wing stops below the main.
                let low = bands.iter().filter(|b| b.z1 < d.z_top).count();
                assert!(low >= 1, "the L has no lower wing");
            }
            Body::Twin => {
                // Two shafts, two tops: the second shaft is the shorter one.
                let tops: Vec<i32> = bands.iter().map(|b| b.z1).collect();
                assert!(tops.iter().any(|&z| z < d.z_top), "the twins are one height: {tops:?}");
            }
            Body::Oval => assert!((d.w - d.d).abs() > 0.1, "the oval is a circle"),
            _ => {}
        }
        // Windows: a facade painted on the masses (day) and lit panes (night).
        let sp_day = drawn(&s, &day);
        assert!(sp_day.px.iter().any(|&c| (c >> 24) >= 0x80), "{body:?} draws nothing");
        let sp_night = drawn(&s, &night);
        // B299b: every mass exports switchable panes (the curved wall too) —
        // the sim lights them, so a window-less shape is not accepted.
        assert!(
            sp_night.win.len() >= 6,
            "{body:?} exports only {} switchable panes",
            sp_night.win.len()
        );
    }
}

/// The square shaft is no longer the common tower: B299b halves its weight and
/// gives the strong plans most of the row.
#[test]
fn b299b_the_square_shaft_is_no_longer_the_common_tower() {
    let mut n = 0usize;
    let mut square = 0usize;
    let mut set = std::collections::HashSet::new();
    for i in 0..1200u64 {
        let s = spec(i.wrapping_mul(0x51ED_2701) ^ 0xB299, district(i as usize), (2, 2), 14 + (i % 18) as u8);
        let Some(d) = design_of(&s) else { continue };
        n += 1;
        if d.body == Body::Square {
            square += 1;
        }
        set.insert(format!("{:?}", d.body));
    }
    assert!(n >= 1000);
    assert!(square * 100 <= 22 * n, "{square} of {n} towers are a plain square shaft");
    assert!(set.len() >= 12, "only {} bodies are reachable: {set:?}", set.len());
}
