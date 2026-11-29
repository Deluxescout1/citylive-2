//! B73c: the picker for every family but towers.
//!
//! A low-rise building is a combination of parts, chosen from the lot's own seed
//! within what the district, the era *and the land* allow — the same shape as
//! [`super::pick_tower`], with the land's building traditions as an extra gate
//! (brief §3):
//!
//! * **plan** — how the mass sits on the lot (a box, an L, a split level, a
//!   terrace frontage, a courtyard, a floor on stilts);
//! * **walls** — a cladding (`Finish`), painted from that finish's own palette;
//! * **roof** — a form and a covering, pitched and eaved by the land's weather;
//! * **features** — porch, dormers, a bay, a chimney, a garage, the garden and
//!   the lot's edge.
//!
//! Mid-rise and commercial families reuse the tower kit's facade systems and
//! material palettes ([`super::facades`], [`super::pick_material`]); their
//! low-rise extras (a shop front, a works, a civic program) are their own.
//!
//! Nothing here allocates per pick on the hot path: every table is static and
//! the weighted picks walk a slice.

use render::palette::{rgb, Color};
use std::sync::atomic::{AtomicU8, Ordering};

/// D219 (B268 item 2): keep OLD civic hall/library lot designs by default until
/// the owner approves `hall-sheet.png`. `CITYLIVE_NEW_CIVIC_HALL=1` or
/// [`set_new_civic_hall`] enables the solid masonry redesign.
static NEW_CIVIC_HALL: AtomicU8 = AtomicU8::new(2);

/// Enable or disable the B268 item 2 solid-masonry civic hall/library design.
pub fn set_new_civic_hall(v: bool) {
    NEW_CIVIC_HALL.store(v as u8, Ordering::Relaxed);
}

/// Whether the B268 item 2 civic hall/library redesign is enabled.
pub fn new_civic_hall() -> bool {
    match NEW_CIVIC_HALL.load(Ordering::Relaxed) {
        0 => false,
        1 => true,
        _ => {
            let v = std::env::var("CITYLIVE_NEW_CIVIC_HALL")
                .map(|s| s == "1" || s.eq_ignore_ascii_case("true"))
                .unwrap_or(false);
            NEW_CIVIC_HALL.store(v as u8, Ordering::Relaxed);
            v
        }
    }
}

use super::{
    bases, facades, material_weight, materials, tops, wears, wpick, Base, Body, CivicKind, Ctx,
    Design, Era, Facade, Family, Finish, Massing, Material, OpeningStyle, Ornament, Plan, RoofForm,
    RoofMat, Top,
};
use super::arch::{self, mix, Resolved};
use crate::color;
use crate::style::BiomeStyle;
use crate::types::BuildingStyle;

/// Rich architectural roof tints (slate, terracotta tile, patina copper,
/// painted metal, cedar, zinc, tar). [`roofs::roof_colour`] filters by `RoofMat`
/// so a clay tile roof always reads as clay/glazed tile and metal reads as copper/tin.
pub const ROOF_TINTS: [Color; 16] = [
    rgb(0x46, 0x48, 0x4e), // 0: charcoal asphalt / tar
    rgb(0x88, 0x66, 0x48), // 1: warm cedar shake
    rgb(0x46, 0x56, 0x6a), // 2: Welsh blue-grey slate
    rgb(0xc6, 0x56, 0x36), // 3: terracotta clay red
    rgb(0xa8, 0x3a, 0x32), // 4: barn crimson metal / tile
    rgb(0x4e, 0x9a, 0x80), // 5: verdigris patina copper
    rgb(0x34, 0x3a, 0x42), // 6: deep graphite standing seam
    rgb(0x94, 0x9e, 0xa8), // 7: bright zinc silver
    rgb(0xd4, 0x74, 0x3e), // 8: Tuscan sun-baked orange tile
    rgb(0x5a, 0x4c, 0x60), // 9: purple plum slate
    rgb(0x2e, 0x62, 0x48), // 10: forest green painted tin
    rgb(0x38, 0x5e, 0x88), // 11: slate-cobalt metal
    rgb(0x9c, 0x5c, 0x3c), // 12: new/weathered copper bronze
    rgb(0x3a, 0x72, 0x68), // 13: glazed sea-teal ceramic tile
    rgb(0x6c, 0x64, 0x58), // 14: driftwood / mossy grey shingle
    rgb(0xc8, 0xca, 0xc8), // 15: cool reflective light membrane
];

/// The wall colours of each cladding, expanded for vivid-yet-believable
/// painted facades, regional vernacular, and pastel terraces.
const OPAQUE: Color = 0xFF00_0000;
const PAINT_CLAPBOARD: [Color; 14] = [
    OPAQUE | 0xF4_F0_E6, // 0: crisp warm white
    OPAQUE | 0xF0_E4_C6, // 1: buttercream
    OPAQUE | 0x86_A8_88, // 2: sage green
    OPAQUE | 0x74_98_B8, // 3: coastal slate-blue
    OPAQUE | 0xEA_CF_78, // 4: warm butter yellow
    OPAQUE | 0xA8_3C_34, // 5: heritage barn red
    OPAQUE | 0x7E_B4_D4, // 6: sky blue
    OPAQUE | 0xD8_B4_C2, // 7: pastel rose
    OPAQUE | 0x84_B8_A8, // 8: seafoam mint
    OPAQUE | 0xDC_84_62, // 9: coral terracotta
    OPAQUE | 0x3A_4E_6A, // 10: Nordic navy
    OPAQUE | 0x42_48_50, // 11: painted charcoal
    OPAQUE | 0xB8_A8_C6, // 12: pale lavender
    OPAQUE | 0xD8_A4_4E, // 13: warm mustard ochre
];
const PAINT_SHINGLE: [Color; 8] = [
    OPAQUE | 0x8E_6E_4E, // cedar
    OPAQUE | 0x9C_96_8C, // weathered grey
    OPAQUE | 0x7A_5A_42, // chestnut brown
    OPAQUE | 0x5A_4A_40, // dark walnut stain
    OPAQUE | 0xB8_A6_88, // pale sand
    OPAQUE | 0x6A_92_78, // sage stain
    OPAQUE | 0x62_82_9A, // coastal blue stain
    OPAQUE | 0x96_48_40, // Cape Cod red
];
const PAINT_BRICK: [Color; 12] = [
    OPAQUE | 0xAA_48_38, // heritage red brick
    OPAQUE | 0xC0_5C_3C, // russet orange brick
    OPAQUE | 0xCC_A4_6E, // golden buff brick
    OPAQUE | 0x7C_38_30, // dark clinker brick
    OPAQUE | 0x8A_54_44, // brownstone
    OPAQUE | 0xE6_E0_D4, // whitewashed brick
    OPAQUE | 0x7E_96_80, // painted sage brick
    OPAQUE | 0x62_7A_8E, // painted slate-blue brick
    OPAQUE | 0xCE_9E_52, // painted ochre brick
    OPAQUE | 0xC2_7A_74, // painted dusty rose brick
    OPAQUE | 0xB8_52_40, // terracotta kiln brick
    OPAQUE | 0x52_54_5C, // painted charcoal brick
];
const PAINT_STONE: [Color; 8] = [
    OPAQUE | 0xDF_D8_C6, // Bath / limestone cream
    OPAQUE | 0xC8_C6_C0, // cool granite
    OPAQUE | 0xDA_C0_98, // warm honey sandstone
    OPAQUE | 0x7E_88_94, // blue-grey stone
    OPAQUE | 0xEC_E8_DC, // limewash stone
    OPAQUE | 0xC4_A4_78, // golden Cotswold ochre
    OPAQUE | 0xB8_84_76, // red sandstone
    OPAQUE | 0x8A_94_84, // serpentine green-grey stone
];
const PAINT_STUCCO: [Color; 14] = [
    OPAQUE | 0xF5_F2_E8, // 0: crisp lime white
    OPAQUE | 0xEC_DC_BE, // 1: warm cream sand
    OPAQUE | 0xE4_BE_78, // 2: golden ochre
    OPAQUE | 0xD6_74_52, // 3: rich terracotta
    OPAQUE | 0xE8_AC_AC, // 4: pastel rose
    OPAQUE | 0x9E_C8_E2, // 5: sky azure
    OPAQUE | 0x9E_D0_B8, // 6: seafoam mint
    OPAQUE | 0xEE_CA_5C, // 7: saffron sunflower
    OPAQUE | 0x8E_AA_8A, // 8: olive sage
    OPAQUE | 0xE2_88_6E, // 9: warm coral salmon
    OPAQUE | 0xC4_B4_D2, // 10: pastel lavender
    OPAQUE | 0x6A_B4_B8, // 11: coastal turquoise
    OPAQUE | 0x48_4E_56, // 12: architectural charcoal
    OPAQUE | 0xD8_96_4C, // 13: apricot amber
];
const PAINT_TIMBER: [Color; 6] = [
    OPAQUE | 0xF2_EA_D6, // cream plaster
    OPAQUE | 0xE4_D6_B8, // straw plaster
    OPAQUE | 0xF8_F5_EC, // chalk white
    OPAQUE | 0xDC_BE_8E, // warm ochre plaster
    OPAQUE | 0xD8_E0_CA, // pale sage plaster
    OPAQUE | 0xE8_C6_BA, // warm rose plaster
];
const PAINT_LOG: [Color; 5] = [
    OPAQUE | 0x94_6C_4A, // honey pine
    OPAQUE | 0x7A_56_3E, // cedar log
    OPAQUE | 0x6A_52_42, // dark spruce
    OPAQUE | 0xA8_84_58, // golden larch
    OPAQUE | 0x8C_3E_34, // Nordic red-stained log
];
const PAINT_ADOBE: [Color; 8] = [
    OPAQUE | 0xE4_C8_9A, // sunlit adobe sand
    OPAQUE | 0xD8_A2_74, // warm clay adobe
    OPAQUE | 0xCC_84_5A, // terracotta adobe
    OPAQUE | 0xEC_DC_BC, // pale desert limewash
    OPAQUE | 0xD8_92_78, // Pueblo rose adobe
    OPAQUE | 0xE0_B8_6A, // desert ochre
    OPAQUE | 0xC8_70_50, // burnt sienna earth
    OPAQUE | 0xA4_B8_AE, // desert oasis sage-wash
];
const PAINT_CORRUGATED: [Color; 8] = [
    OPAQUE | 0x58_82_66, // workshop green
    OPAQUE | 0x9A_54_3E, // iron oxide rust
    OPAQUE | 0x9C_A2_A8, // bright galvanised zinc
    OPAQUE | 0x4A_72_98, // industrial cobalt blue
    OPAQUE | 0xA8_3E_36, // warehouse red
    OPAQUE | 0xC8_96_44, // industrial ochre
    OPAQUE | 0x4C_84_88, // tropical teal tin
    OPAQUE | 0x52_58_62, // slate corrugated
];
const PAINT_PANEL: [Color; 12] = [
    OPAQUE | 0xEC_EE_F2, // crisp architectural white
    OPAQUE | 0x3E_46_50, // graphite charcoal
    OPAQUE | 0x46_8A_86, // celadon teal
    OPAQUE | 0xC6_68_42, // terracotta rainscreen
    OPAQUE | 0x98_A2_AC, // brushed silver
    OPAQUE | 0xD6_C6_AA, // warm champagne panel
    OPAQUE | 0x48_74_A8, // cobalt cladding
    OPAQUE | 0x6A_96_7A, // sage metal panel
    OPAQUE | 0xB8_4A_44, // crimson accent panel
    OPAQUE | 0xD8_B4_64, // anodized gold/amber
    OPAQUE | 0x7A_9C_B8, // sky steel
    OPAQUE | 0xD4_A8_A2, // warm rose composite
];
const PAINT_CONCRETE: [Color; 6] = [
    OPAQUE | 0xB2_B0_AA, // warm architectural concrete
    OPAQUE | 0x96_98_9C, // cool grey concrete
    OPAQUE | 0xC6_BE_B0, // limestone concrete
    OPAQUE | 0x7E_82_88, // dark board-formed concrete
    OPAQUE | 0xCE_C4_B8, // pale travertine tint
    OPAQUE | 0xAA_9A_8E, // warm rosy precast
];
const PAINT_GLASS: [Color; 6] = [
    OPAQUE | 0x6E_A2_CE, // sky-blue glass
    OPAQUE | 0x5C_A8_9C, // emerald-teal glass
    OPAQUE | 0x68_7C_8E, // smoked slate glass
    OPAQUE | 0x8A_AC_C2, // ice silver glass
    OPAQUE | 0x8E_7C_64, // warm bronze glass
    OPAQUE | 0x4C_7C_A8, // deep azure glass
];

pub fn paints(f: Finish) -> &'static [Color] {
    use Finish::*;
    match f {
        Clapboard => &PAINT_CLAPBOARD,
        Shingle => &PAINT_SHINGLE,
        Brick => &PAINT_BRICK,
        Stone => &PAINT_STONE,
        Stucco => &PAINT_STUCCO,
        Timber => &PAINT_TIMBER,
        Log => &PAINT_LOG,
        Adobe => &PAINT_ADOBE,
        Corrugated => &PAINT_CORRUGATED,
        Panel => &PAINT_PANEL,
        Concrete => &PAINT_CONCRETE,
        Glass => &PAINT_GLASS,
    }
}
/// A land's building tradition (brief §3).
struct Trad {
    /// Roof forms the land builds, with weights.
    roofs: &'static [(RoofForm, u32)],
    /// What it covers them with.
    mats: &'static [(RoofMat, u32)],
    /// What it builds walls in.
    finishes: &'static [(Finish, u32)],
    /// Pitch as a percentage of the roof's short side.
    pitch: (u8, u8),
    /// Eave overhang, in hundredths of a tile.
    eaves: u8,
    /// Front feature weights (0 none, 1 stoop, 2 porch, 3 veranda).
    porch: &'static [(u8, u32)],
    /// Lot edge (0 none, 1 wall, 2 hedge, 3 picket).
    fence: &'static [(u8, u32)],
    /// Garden kinds (0 lawn, 1 flowers, 2 vegetables, 3 gravel, 4 pool, 5 paved).
    garden: &'static [(u8, u32)],
    /// How often a house is raised on posts.
    stilts: u32,
    /// How often the plan is a courtyard.
    courtyard: u32,
}

fn trad(b: BiomeStyle) -> Trad {
    use Finish::*;
    use RoofForm::*;
    use RoofMat::*;
    match b {
        BiomeStyle::Temperate => Trad {
            roofs: &[
                (Gable, 5), (GableCross, 2), (Hip, 3), (Mansard, 2), (Saltbox, 1),
                (HalfHip, 1), (Flat, 1), (AFrame, 1), (Monitor, 1), (Butterfly, 1), (Gambrel, 1),
            ],
            mats: &[(RoofMat::Shingle, 4), (Slate, 3), (Tile, 2), (Metal, 2)],
            finishes: &[(Clapboard, 4), (Brick, 4), (Stucco, 4), (Finish::Shingle, 2), (Stone, 2), (Timber, 1), (Panel, 1)],
            pitch: (45, 75),
            eaves: 9,
            porch: &[(0, 2), (1, 1), (2, 3), (3, 2)],
            fence: &[(0, 2), (2, 3), (3, 2), (1, 1)],
            garden: &[(0, 5), (1, 3), (2, 1), (3, 1), (5, 1)],
            stilts: 0,
            courtyard: 2,
        },
        BiomeStyle::Desert => Trad {
            roofs: &[(Flat, 5), (Hip, 3), (Pyramid, 1), (Shed, 1), (Gable, 1), (Dome, 2), (Butterfly, 1)],
            mats: &[(Tile, 4), (Membrane, 4), (Metal, 1)],
            finishes: &[(Adobe, 4), (Stucco, 5), (Stone, 1), (Brick, 1)],
            pitch: (18, 36),
            eaves: 2,
            porch: &[(2, 2), (0, 3), (1, 1), (3, 1)],
            fence: &[(1, 3), (0, 3), (3, 1)],
            garden: &[(3, 4), (5, 2), (4, 1), (0, 1)],
            stilts: 0,
            courtyard: 35,
        },
        BiomeStyle::Tundra => Trad {
            roofs: &[(Gable, 5), (AFrame, 2), (GableCross, 1), (Hip, 1), (Shed, 1), (Saltbox, 1), (Monitor, 1)],
            mats: &[(Metal, 5), (Slate, 3), (RoofMat::Shingle, 2)],
            finishes: &[(Log, 3), (Timber, 3), (Clapboard, 3), (Corrugated, 2), (Stone, 2), (Panel, 2)],
            pitch: (78, 108),
            eaves: 12,
            porch: &[(2, 3), (3, 2), (0, 1), (1, 1)],
            fence: &[(0, 4), (3, 1)],
            garden: &[(0, 3), (3, 2), (2, 1)],
            stilts: 0,
            courtyard: 0,
        },
        BiomeStyle::Tropical => Trad {
            roofs: &[(Hip, 4), (Gable, 3), (Shed, 2), (HalfHip, 1), (Butterfly, 2), (Flat, 1), (Dome, 1)],
            mats: &[(Metal, 4), (Tile, 3), (Thatch, 2)],
            finishes: &[(Stucco, 4), (Clapboard, 4), (Timber, 2), (Corrugated, 2), (Panel, 1)],
            pitch: (34, 58),
            eaves: 13,
            porch: &[(3, 4), (2, 2), (0, 1), (1, 1)],
            fence: &[(0, 3), (2, 2), (3, 1)],
            garden: &[(1, 5), (0, 3), (2, 1), (3, 1)],
            stilts: 22,
            courtyard: 2,
        },
        BiomeStyle::Alpine => Trad {
            roofs: &[(Gable, 5), (AFrame, 3), (GableCross, 2), (Hip, 1), (Saltbox, 1), (Shed, 1), (Monitor, 1)],
            mats: &[(RoofMat::Shingle, 4), (Metal, 3), (Slate, 3)],
            finishes: &[(Timber, 4), (Stucco, 3), (Stone, 2), (Log, 2), (Clapboard, 2)],
            pitch: (64, 92),
            eaves: 15,
            porch: &[(3, 4), (2, 3), (0, 1), (1, 1)],
            fence: &[(2, 3), (0, 2), (1, 1)],
            garden: &[(1, 4), (0, 3), (2, 2)],
            stilts: 0,
            courtyard: 0,
        },
        BiomeStyle::Savanna => Trad {
            roofs: &[(Gable, 3), (Flat, 3), (Shed, 2), (Hip, 2), (HalfHip, 1), (Dome, 1), (Butterfly, 1)],
            mats: &[(Metal, 4), (Tile, 2), (Thatch, 2), (Membrane, 2)],
            finishes: &[(Adobe, 3), (Stucco, 3), (Corrugated, 3), (Brick, 1), (Timber, 1)],
            pitch: (26, 46),
            eaves: 6,
            porch: &[(2, 3), (3, 2), (0, 2), (1, 1)],
            fence: &[(1, 3), (0, 3), (3, 1)],
            garden: &[(3, 3), (2, 2), (0, 2), (1, 1)],
            stilts: 4,
            courtyard: 25,
        },
        BiomeStyle::Swamp => Trad {
            roofs: &[(Gable, 4), (Shed, 2), (Hip, 2), (HalfHip, 1), (Saltbox, 1), (AFrame, 1)],
            mats: &[(Metal, 4), (RoofMat::Shingle, 3), (Thatch, 2)],
            finishes: &[(Clapboard, 4), (Timber, 3), (Corrugated, 2), (Log, 1)],
            pitch: (50, 72),
            eaves: 11,
            porch: &[(3, 4), (2, 2), (0, 1), (1, 1)],
            fence: &[(0, 3), (2, 2), (3, 1)],
            garden: &[(1, 3), (0, 2), (2, 2)],
            stilts: 45,
            courtyard: 1,
        },
        BiomeStyle::Coastal => Trad {
            roofs: &[(Gable, 3), (Hip, 3), (HalfHip, 2), (Mansard, 1), (Flat, 1), (Butterfly, 1), (Dome, 1)],
            mats: &[(Tile, 4), (Metal, 3), (Slate, 2)],
            finishes: &[(Clapboard, 4), (Stucco, 4), (Stone, 2), (Brick, 1)],
            pitch: (36, 58),
            eaves: 9,
            porch: &[(2, 3), (3, 2), (0, 2), (1, 1)],
            fence: &[(1, 2), (2, 2), (0, 2), (3, 1)],
            garden: &[(1, 5), (0, 3), (2, 1)],
            stilts: 6,
            courtyard: 6,
        },
        BiomeStyle::Highlands => Trad {
            roofs: &[(Gable, 4), (Hip, 2), (Saltbox, 2), (HalfHip, 1), (Shed, 1), (AFrame, 1), (Monitor, 1)],
            mats: &[(Slate, 5), (RoofMat::Shingle, 3), (Metal, 2)],
            finishes: &[(Stone, 4), (Stucco, 3), (Clapboard, 3), (Brick, 2), (Timber, 1)],
            pitch: (55, 82),
            eaves: 8,
            porch: &[(0, 3), (1, 1), (2, 2), (3, 1)],
            fence: &[(1, 3), (2, 2), (0, 2)],
            garden: &[(0, 4), (1, 2), (2, 2), (3, 1)],
            stilts: 0,
            courtyard: 2,
        },
    }
}

/// B230: a style set's home vernacular as a tradition, its walls for the
/// lot's own era.
fn set_trad(r: &Resolved) -> Trad {
    let v = &r.def.vern;
    Trad {
        roofs: v.roofs,
        mats: v.mats,
        finishes: r.def.home_fin[r.era as usize],
        pitch: v.pitch,
        eaves: v.eaves,
        porch: v.porch,
        fence: v.fence,
        garden: v.garden,
        stilts: v.stilts,
        courtyard: v.courtyard,
    }
}

/// B230: the roofs a family wears in a style set (the parent city's taste on top).
fn set_roofs(f: Family, r: &Resolved) -> Vec<(RoofForm, u32)> {
    let d = r.def;
    match f {
        Family::House => {
            // Era-true (D191): a settler's or a village house wears the
            // vernacular roof; from the town on it wears the block's — a
            // mid-century ranch is flat where the settler's gable was pitched.
            let k = r.era.saturating_sub(2);
            let own = if k == 0 {
                d.vern.roofs.to_vec()
            } else {
                mix(d.vern.roofs, d.block_roofs[arch::band(r.era)], k as u32)
            };
            mix(&own, r.fl.home_roofs, 1)
        }
        Family::Townhouse | Family::Shop | Family::Apartment | Family::Office => {
            let b = arch::band(r.era);
            let mut out = mix(d.block_roofs[b], r.fl.block_roofs, 1);
            // A terraced townhouse in a pitched-roof land keeps its gable.
            if f == Family::Townhouse && b == 0 {
                out = mix(&out, d.vern.roofs, 1);
            }
            out
        }
        Family::Industrial => {
            // A works follows its town too: a corrugated shed in the village,
            // the block's flat roof and glass by the metropolis.
            let k = r.era as u32;
            let own = if k == 0 {
                vec![(RoofForm::Shed, 3), (RoofForm::Flat, 3), (RoofForm::Gable, 2), (RoofForm::Monitor, 3)]
            } else {
                mix(
                    &[(RoofForm::Shed, 3), (RoofForm::Flat, 3), (RoofForm::Gable, 2), (RoofForm::Monitor, 3)],
                    d.block_roofs[arch::band(r.era)],
                    k,
                )
            };
            mix(&own, r.fl.block_roofs, 1)
        }
        Family::Civic => {
            // A civic roof ages with its town: the region's own dome or
            // mansard in the village, the block's roof by the metropolis.
            let k = r.era.saturating_sub(2) as u32;
            if k == 0 {
                d.civic_roofs.to_vec()
            } else {
                mix(d.civic_roofs, d.block_roofs[arch::band(r.era)], k)
            }
        }
        _ => vec![(RoofForm::Shed, 3), (RoofForm::Flat, 3), (RoofForm::Gable, 2), (RoofForm::Monitor, 3)],
    }
}

/// B230: what a style set covers a roof with.
fn set_roof_mats(f: Family, roof: RoofForm, r: &Resolved, t: &Trad) -> Vec<(RoofMat, u32)> {
    let has_membrane = r.def.vern.mats.iter().any(|(m, _)| *m == RoofMat::Membrane);
    if matches!(roof, RoofForm::Flat) {
        return if has_membrane {
            vec![(RoofMat::Membrane, 8), (RoofMat::Metal, 1)]
        } else {
            roof_mats(f, roof, t).to_vec()
        };
    }
    if matches!(roof, RoofForm::Dome | RoofForm::AFrame)
        || f == Family::Industrial
        || (new_civic_hall() && f == Family::Civic)
    {
        return roof_mats(f, roof, t).to_vec();
    }
    let out: Vec<(RoofMat, u32)> = r.def.vern.mats.iter().copied().filter(|(m, _)| *m != RoofMat::Membrane).collect();
    if out.is_empty() {
        vec![(RoofMat::Tile, 4), (RoofMat::Metal, 2)]
    } else {
        out
    }
}

/// B230: the walls a family builds in a style set, with the district's role
/// (the old `BuildingStyle`) inside it.
fn set_finishes(f: Family, style: BuildingStyle, r: &Resolved) -> Vec<(Finish, u32)> {
    let d = r.def;
    let e = r.era as usize;
    let mut out = match f {
        Family::House | Family::Townhouse => mix(d.home_fin[e], r.fl.home_fin, 1),
        Family::Shop | Family::Apartment | Family::Office => mix(d.block_fin[e], r.fl.block_fin, 1),
        // A town hall or a church is rebuilt in its town's own material: stone
        // and render in the village, the block's brick and concrete after.
        Family::Civic => mix(d.civic_fin, d.block_fin[e], r.era as u32),
        // A works ages with its town: corrugated shed in the settlement, the
        // block's concrete and glass by the metropolis.
        Family::Industrial => mix(d.industry_fin, d.block_fin[e], r.era as u32),
        Family::Tower => vec![(Finish::Panel, 1)],
    };
    if new_civic_hall() && f == Family::Civic {
        out.retain(|(fin, _)| !matches!(fin, Finish::Glass));
        if style == BuildingStyle::HighEnd {
            out = mix(&out, &out_static_best(&out), 1);
        }
        if out.is_empty() {
            out.push((Finish::Stone, 1));
        }
    } else if matches!(f, Family::Shop | Family::Apartment | Family::Office | Family::Civic) {
        match style {
            // The wealthy quarter builds in the set's best material.
            BuildingStyle::HighEnd => out = mix(&out, &out_static_best(&out), 1),
            // Downtown takes the new materials first once the city era comes.
            BuildingStyle::ModernGlass if r.era >= 3 => {
                out = mix(&out, &[(Finish::Glass, 2), (Finish::Panel, 2)], 1)
            }
            _ => {}
        }
    }
    out
}

/// The richest finish already in a list (stone over render over brick), boosted.
fn out_static_best(list: &[(Finish, u32)]) -> [(Finish, u32); 1] {
    let rank = |f: Finish| match f {
        Finish::Stone => 6,
        Finish::Glass => 5,
        Finish::Stucco => 4,
        Finish::Brick => 3,
        Finish::Panel => 2,
        _ => 1,
    };
    let best = list.iter().map(|(f, _)| *f).max_by_key(|f| rank(*f)).unwrap_or(Finish::Stone);
    [(best, 4)]
}

/// B230: a preferred index from a set's (or its parent city's) colour list.
fn set_pick_index(
    seed: u64,
    salt: u32,
    theme: u8,
    lists: [&[(Finish, &'static [u8])]; 2],
    finish: Finish,
    n: usize,
) -> Option<u8> {
    let own = |l: &[(Finish, &'static [u8])]| l.iter().find(|(f, _)| *f == finish).map(|(_, ix)| *ix);
    let fl = own(lists[0]);
    let set = own(lists[1]);
    let h = color::hash_seed(seed, salt);
    let list = match (fl, set) {
        (Some(a), Some(b)) => if h % 100 < 60 { a } else { b },
        (Some(a), None) => a,
        (None, Some(b)) => b,
        (None, None) => return None,
    };
    // B230: a set's colours are its identity (the lime white of a
    // Mediterranean street, the falu red of a Nordic one), so a listed finish
    // always takes them; only an unlisted finish falls back to the kit's.
    if list.is_empty() {
        return None;
    }
    // The street shares a colour about a third of the time (brief §4 of B73c).
    let i = if (h >> 16) % 100 < 34 {
        (theme as usize >> 1) % list.len()
    } else {
        (color::hash_seed(seed, salt ^ 0x5A5A) as usize) % list.len()
    };
    Some(list[i] % n.max(1) as u8)
}

/// B230: a roof tint from the set's (or its parent city's) list for the covering.
fn set_roof_tint(seed: u64, r: &Resolved, mat: RoofMat) -> Option<u8> {
    let own = |l: &[(RoofMat, &'static [u8])]| l.iter().find(|(m, _)| *m == mat).map(|(_, ix)| *ix);
    let h = color::hash_seed(seed, 0x2E);
    let list = match (own(r.fl.tints), own(r.def.tints)) {
        (Some(a), Some(b)) => if h % 100 < 55 { a } else { b },
        (Some(a), None) => a,
        (None, Some(b)) => b,
        (None, None) => return None,
    };
    if list.is_empty() {
        return None;
    }
    Some(list[(color::hash_seed(seed, 0x2F) as usize) % list.len()])
}

fn plans(f: Family, t: &Trad) -> Vec<(Plan, u32)> {
    let base: &[(Plan, u32)] = match f {
        Family::House => &[
            (Plan::Box, 3),
            (Plan::Narrow, 1),
            (Plan::L, 3),
            (Plan::T, 2),
            (Plan::Cross, 1),
            (Plan::Split, 2),
            (Plan::Wing, 2),
            (Plan::Courtyard, 1),
            (Plan::Stilts, 1),
            (Plan::TwinGable, 2),
            (Plan::Corner, 1),
        ],
        Family::Townhouse => &[
            (Plan::Row, 5),
            (Plan::Narrow, 4),
            (Plan::Box, 2),
            (Plan::L, 2),
            (Plan::Corner, 2),
            (Plan::Arcade, 1),
            (Plan::Stepped, 1),
        ],
        Family::Shop => &[
            (Plan::Box, 3),
            (Plan::Narrow, 2),
            (Plan::Arcade, 3),
            (Plan::Corner, 3),
            (Plan::L, 2),
            (Plan::Row, 2),
            (Plan::TwinGable, 1),
        ],
        Family::Apartment => &[
            (Plan::Box, 3),
            (Plan::L, 3),
            (Plan::T, 2),
            (Plan::Cross, 2),
            (Plan::Stepped, 3),
            (Plan::Courtyard, 2),
            (Plan::Corner, 2),
            (Plan::Wing, 2),
            (Plan::Row, 2),
        ],
        Family::Office => &[
            (Plan::Box, 3),
            (Plan::L, 2),
            (Plan::Stepped, 3),
            (Plan::Wing, 2),
            (Plan::Courtyard, 2),
            (Plan::Corner, 2),
            (Plan::Narrow, 1),
        ],
        Family::Industrial => &[
            (Plan::Wing, 3),
            (Plan::Box, 3),
            (Plan::L, 2),
            (Plan::T, 2),
            (Plan::TwinGable, 2),
        ],
        Family::Civic => &[
            (Plan::Wing, 3),
            (Plan::Box, 3),
            (Plan::L, 2),
            (Plan::T, 2),
            (Plan::Courtyard, 2),
        ],
        Family::Tower => &[(Plan::Box, 1)],
    };
    base.iter()
        .map(|&(p, w)| {
            let w = match p {
                Plan::Stilts => w * t.stilts.max(1) / 6,
                Plan::Courtyard => w * t.courtyard.max(1) / 8,
                _ => w,
            };
            (p, w.max(1))
        })
        .collect()
}

/// Roof forms a family may wear. Mansards, monitors, butterflies and domes break up
/// mid-rise skylines alongside flat roofs and traditional gables.
fn roofs(f: Family, style: BuildingStyle, era: Era, t: &Trad) -> Vec<(RoofForm, u32)> {
    use RoofForm::*;
    let old = matches!(
        style,
        BuildingStyle::BrickMainStreet | BuildingStyle::European | BuildingStyle::HighEnd
    );
    let modern = matches!(style, BuildingStyle::ModernGlass)
        && matches!(era, Era::City | Era::Metropolis);
    let list: Vec<(RoofForm, u32)> = match f {
        Family::House => t.roofs.to_vec(),
        Family::Townhouse => {
            if old {
                vec![
                    (Mansard, 4), (Gable, 4), (Flat, 2), (HalfHip, 2),
                    (Saltbox, 1), (Hip, 2), (Gambrel, 1),
                ]
            } else {
                vec![(Flat, 3), (Gable, 4), (Hip, 2), (Mansard, 3), (Butterfly, 1)]
            }
        }
        Family::Shop => {
            if modern {
                vec![(Flat, 4), (Shed, 2), (Butterfly, 2), (Monitor, 1)]
            } else if old {
                vec![(Flat, 3), (Mansard, 4), (Gable, 3), (Hip, 2), (Gambrel, 1)]
            } else {
                vec![(Flat, 3), (Gable, 3), (Hip, 2), (Mansard, 2), (Butterfly, 1)]
            }
        }
        Family::Apartment => {
            if modern {
                vec![(Flat, 4), (Shed, 2), (Butterfly, 2), (Monitor, 1), (Mansard, 1)]
            } else {
                vec![(Flat, 4), (Mansard, 3), (Gable, 2), (Hip, 2), (Monitor, 1)]
            }
        }
        Family::Office => {
            if modern {
                vec![(Flat, 5), (Shed, 2), (Butterfly, 2), (Monitor, 1)]
            } else {
                vec![(Flat, 4), (Mansard, 3), (Hip, 1), (Dome, 1), (Shed, 1)]
            }
        }
        Family::Industrial => vec![(Shed, 3), (Flat, 3), (Gable, 2), (Monitor, 3), (Gambrel, 2), (Dome, 1)],
        Family::Civic => vec![(Flat, 2), (Hip, 3), (Gable, 3), (Mansard, 2), (Pyramid, 1), (Dome, 3), (Monitor, 1)],
        Family::Tower => vec![(Flat, 1)],
    };
    if t.pitch.0 >= 78 && f != Family::Industrial {
        let mut out = list;
        out.extend(t.roofs.iter().copied().filter(|(r, _)| *r != Flat));
        return out;
    }
    list
}

fn roof_mats(f: Family, roof: RoofForm, t: &Trad) -> &'static [(RoofMat, u32)] {
    if matches!(roof, RoofForm::Flat) {
        return &[(RoofMat::Membrane, 6), (RoofMat::Metal, 2), (RoofMat::Slate, 1)];
    }
    if matches!(roof, RoofForm::Dome) {
        return &[(RoofMat::Metal, 7), (RoofMat::Tile, 3), (RoofMat::Slate, 2)];
    }
    if matches!(roof, RoofForm::AFrame) {
        return &[(RoofMat::Metal, 4), (RoofMat::Shingle, 4), (RoofMat::Slate, 2)];
    }
    match f {
        Family::Industrial => &[(RoofMat::Metal, 5), (RoofMat::Membrane, 2), (RoofMat::Tile, 1)],
        Family::Office => &[(RoofMat::Metal, 4), (RoofMat::Slate, 3), (RoofMat::Tile, 2)],
        Family::Apartment | Family::Shop => &[(RoofMat::Slate, 3), (RoofMat::Tile, 3), (RoofMat::Metal, 3), (RoofMat::Shingle, 2)],
        Family::Civic if new_civic_hall() => &[(RoofMat::Tile, 4), (RoofMat::Slate, 4), (RoofMat::Shingle, 2)],
        _ => t.mats,
    }
}

fn finishes(f: Family, style: BuildingStyle, t: &Trad) -> Vec<(Finish, u32)> {
    use Finish::*;
    let mut out: Vec<(Finish, u32)> = t.finishes.to_vec();
    match f {
        Family::Apartment | Family::Office | Family::Shop if style == BuildingStyle::ModernGlass => {
            out.extend([(Panel, 4), (Glass, 3), (Stucco, 2), (Brick, 2), (Concrete, 1)]);
        }
        Family::Apartment | Family::Office | Family::Shop if style == BuildingStyle::BrickMainStreet => {
            out.extend([(Brick, 5), (Stucco, 3), (Stone, 2), (Clapboard, 1)]);
        }
        Family::Apartment | Family::Office | Family::Shop if style == BuildingStyle::HighEnd => {
            out.extend([(Stone, 4), (Stucco, 3), (Panel, 2), (Brick, 2)]);
        }
        Family::Industrial => {
            out.extend([(Brick, 4), (Corrugated, 5), (Panel, 3), (Concrete, 2)]);
        }
        Family::Civic => {
            out.extend([(Brick, 3), (Stone, 3), (Stucco, 3), (Panel, 2)]);
        }
        _ => {}
    }
    out
}

/// The podium a commercial family stands on (the tower kit's own bases).
fn base_for(f: Family, style: BuildingStyle, ctx: &Ctx, set: Option<&arch::Resolved>) -> Base {
    let district = bases(style, ctx.storeys);
    // B230: the set decides what stands at the pavement — the bazaar's arcade,
    // the shophouse's five-foot way, the adobe portal, the glass lobby — and
    // the district's role (the old `BuildingStyle`) mixes its own say in on
    // top, so downtown still reads as downtown inside the set.
    let own = |fallback: &'static [(Base, u32)]| match set {
        Some(r) => arch::mix(r.def.base, fallback, 1),
        None => fallback.to_vec(),
    };
    match f {
        Family::Shop => Base::ShopFront,
        Family::Apartment => {
            if style == BuildingStyle::HighEnd {
                Base::Colonnade
            } else {
                let t = own(&[(Base::None, 3), (Base::ShopFront, 1), (Base::StonePlinth, 1)]);
                wpick(ctx.seed, 0x61, &t)
            }
        }
        Family::Office => {
            let t = own(district);
            wpick(ctx.seed, 0x62, &t)
        }
        Family::Civic => {
            let t = own(&[
                (Base::None, 2),
                (Base::Colonnade, 3),
                (Base::StonePlinth, 1),
                (Base::RaisedPlaza, 1),
            ]);
            wpick(ctx.seed, 0x63, &t)
        }
        Family::Industrial => {
            let t = own(&[(Base::None, 3), (Base::StonePlinth, 1)]);
            wpick(ctx.seed, 0x64, &t)
        }
        _ => Base::None,
    }
}

/// The tallest crown each family may draw (its `max_height` in the catalogue).
fn crown_cap(f: Family, civic: CivicKind) -> i32 {
    // B109: the real scale's storeys are 30 px, so the boxes grow with them.
    if render::worldscale::is_real() {
        return match (f, civic) {
            (Family::House, _) => 130,
            (Family::Townhouse, _) => 175,
            (Family::Shop, _) => 185,
            (Family::Apartment, _) => 275,
            (Family::Office, _) => 300,
            (Family::Industrial, _) => 190,
            (Family::Civic, CivicKind::Hospital) => 250,
            (Family::Civic, CivicKind::Church) => 270,
            (Family::Civic, _) => 235,
            (Family::Tower, _) => crate::catalogue::REAL_TOWER_BOX - 4,
        };
    }
    match (f, civic) {
        (Family::House, _) => 56,
        (Family::Townhouse, _) => 90,
        (Family::Shop, _) => 82,
        (Family::Apartment, _) => 106,
        (Family::Office, _) => 144,
        (Family::Industrial, _) => 98,
        (Family::Civic, CivicKind::Hospital) => 124,
        (Family::Civic, _) => 112,
        (Family::Tower, _) => 296,
    }
}

/// Street-harmonic + regionally flavoured wall paint selection.
///
/// ~36 % of lots take one of two harmonious street hues (`ctx.theme`), while
/// ~64 % pull across the finish's full palette with subtle biome weighting so a
/// desert street leans terracotta/ochre/sand and a tropical street leans crisp
/// pastels, turquoise, coral, and sunlit cream without any block turning uniform.
fn pick_wall_paint(ctx: &Ctx, finish: Finish, n: usize) -> u8 {
    if n <= 1 {
        return 0;
    }
    let seed = ctx.seed;
    let h1 = color::hash_seed(seed, 0x26);
    if h1 % 100 < 36 {
        let base_idx = ((ctx.theme as u32 >> 1) as usize) % n;
        let step = (color::hash_seed(seed, 0x28) % 3) as usize;
        return ((base_idx + step) % n) as u8;
    }
    let h2 = color::hash_seed(seed, 0x27) as usize;
    // Biome colour flavouring for painted/rendered surfaces (indices correspond to
    // the curated arrays in `PAINT_*` where warm hues sit near the top and
    // vivid/cool pastels sit in the second half).
    let half = (n / 2).max(1);
    match ctx.biome {
        BiomeStyle::Desert | BiomeStyle::Savanna => {
            if matches!(finish, Finish::Adobe | Finish::Stucco | Finish::Brick) && h1 % 100 < 78 {
                (h2 % (half + 2).min(n)) as u8
            } else {
                (h2 % n) as u8
            }
        }
        BiomeStyle::Tropical | BiomeStyle::Coastal => {
            if matches!(finish, Finish::Stucco | Finish::Clapboard | Finish::Panel) && h1 % 100 < 72 {
                (((n / 3) + (h2 % (n - n / 3).max(1))) % n) as u8
            } else {
                (h2 % n) as u8
            }
        }
        BiomeStyle::Tundra | BiomeStyle::Alpine | BiomeStyle::Highlands | BiomeStyle::Swamp => {
            // Nordic reds, ochres, deep blues, crisp white & spruce green.
            (h2 % n) as u8
        }
        BiomeStyle::Temperate => (h2 % n) as u8,
    }
}

/// Pick a low-rise or mid-rise design for a context.
pub(crate) fn building(ctx: &Ctx) -> Design {
    let seed = ctx.seed;
    let f = ctx.family;
    // B230: a lot in a style set builds in its set's tables; a legacy lot in
    // its land's tradition, exactly as before.
    let set = arch::resolve(&ctx.arch);
    let t = match &set {
        Some(r) => set_trad(r),
        None => trad(ctx.biome),
    };
    let style = ctx.style;
    let era = ctx.era;

    let mut plan_list = plans(f, &t);
    if matches!(f, Family::Apartment | Family::Office) && ctx.storeys >= 8 {
        // B299a: a tall block is not always one extruded box. The plain box loses
        // two thirds of its weight and the plans whose silhouettes step, branch
        // or anchor a corner gain: the downtown skirt becomes a run of L, cross,
        // stepped and corner masses beside the towers, not a wall of slabs.
        for e in plan_list.iter_mut() {
            match e.0 {
                Plan::Box => e.1 = (e.1 / 3).max(1),
                Plan::Stepped | Plan::L | Plan::Cross | Plan::Corner => e.1 += 2,
                _ => {}
            }
        }
    }
    if let Some(r) = &set {
        // The parent city's plans (Amsterdam's narrow fronts, Havana's arcades)
        // weigh more, among the plans the family already builds.
        for &(p, w) in r.fl.plans {
            if let Some(e) = plan_list.iter_mut().find(|(q, _)| *q == p) {
                e.1 += w;
            }
        }
    }
    let mut plan = wpick(seed, 0x11, &plan_list);
    // A civic program has its own massing varied across multiple archetypes so
    // two schools, churches, or hospitals read as distinct civic landmarks.
    if f == Family::Civic {
        let pick = (color::hash_seed(seed, 0x14) % 3) as u8;
        plan = match ctx.civic {
            CivicKind::Church => [Plan::Box, Plan::Cross, Plan::TwinGable][pick as usize],
            CivicKind::FireStation => [Plan::Box, Plan::L, Plan::Corner][pick as usize],
            CivicKind::Library | CivicKind::TownHall => if new_civic_hall() {
                [Plan::Box, Plan::T, Plan::Wing][pick as usize]
            } else {
                [Plan::Box, Plan::Wing, Plan::Courtyard][pick as usize]
            },
            CivicKind::School => [Plan::Wing, Plan::L, Plan::Courtyard][pick as usize],
            CivicKind::Hospital => [Plan::Wing, Plan::Stepped, Plan::L][pick as usize],
            CivicKind::None => plan,
        };
    }
    let roof_list = match &set {
        Some(r) => set_roofs(f, r),
        None => roofs(f, style, era, &t),
    };
    // The street keeps a roof family (~30% of lots take the street's form);
    // the lot decides the rest.
    let street_roof = (ctx.theme / 3) as usize % roof_list.len().max(1);
    let mut roof = if color::hash_seed(seed, 0x21) % 100 < 30 {
        roof_list[street_roof].0
    } else {
        wpick(seed, 0x22, &roof_list)
    };
    if matches!(roof, RoofForm::AFrame) {
        // A-frames work cleanly on box, L, or split plans.
        if !matches!(plan, Plan::Box | Plan::L | Plan::Split) {
            plan = Plan::Box;
        }
    }
    let roof_mat = match &set {
        Some(r) => wpick(seed, 0x23, &set_roof_mats(f, roof, r, &t)),
        None => wpick(seed, 0x23, roof_mats(f, roof, &t)),
    };
    let roof_tint = set
        .as_ref()
        .and_then(|r| set_roof_tint(seed, r, roof_mat))
        .unwrap_or((color::hash_seed(seed, 0x24) as usize % ROOF_TINTS.len()) as u8);

    let fin_list = match &set {
        Some(r) => set_finishes(f, style, r),
        None => finishes(f, style, &t),
    };
    let mut finish = wpick(seed, 0x25, &fin_list);
    // B123: a fire station is built in its era's way: the village company's
    // timber shed, the town's red brick, the metropolis's modern panels.
    if ctx.civic == CivicKind::FireStation {
        finish = if ctx.storeys <= 1 || matches!(ctx.era, Era::Settlement | Era::Village) {
            Finish::Clapboard
        } else if matches!(ctx.era, Era::Metropolis) {
            Finish::Panel
        } else {
            Finish::Brick
        };
    }
    let pal = paints(finish);
    let n = pal.len().max(1);
    let paint = set
        .as_ref()
        .and_then(|r| set_pick_index(seed, 0x29, ctx.theme, [r.fl.paints, r.def.paints], finish, n))
        .unwrap_or_else(|| pick_wall_paint(ctx, finish, n));

    // Extras: residential lots carry porches, chimneys, gardens; mid-rise and
    // commercial lots carry balconies, awnings, cornices, skylights and rooftop plant.
    let house_like = matches!(f, Family::House | Family::Townhouse);
    let porch = if house_like {
        match &set {
            Some(r) if !r.fl.porch.is_empty() => wpick(seed, 0x31, &mix(t.porch, r.fl.porch, 1)),
            _ => wpick(seed, 0x31, t.porch),
        }
    } else {
        0
    };
    let dormers = if house_like && !matches!(roof, RoofForm::Flat | RoofForm::AFrame | RoofForm::Dome | RoofForm::Butterfly | RoofForm::Monitor | RoofForm::Shed) {
        if matches!(roof, RoofForm::Mansard) {
            wpick(seed, 0x32, &[(0u8, 7), (1, 2)])
        } else {
            wpick(seed, 0x32, &[(0u8, 4), (1, 3), (2, 2)])
        }
    } else if matches!(f, Family::Apartment | Family::Shop) && matches!(roof, RoofForm::Gable | RoofForm::Hip) {
        wpick(seed, 0x32, &[(0u8, 4), (1, 2)])
    } else {
        0
    };
    let bay = if matches!(f, Family::House | Family::Townhouse | Family::Shop | Family::Apartment) {
        (color::hash_seed(seed, 0x33) % 100 < 44) as u8
    } else {
        0
    };
    let chimney = match f {
        // B230: a set's flat-roofed house in a hot land has no hearth stack
        // (the adobe's corner fireplace vents through the parapet).
        Family::House if set.is_some() && matches!(roof, RoofForm::Flat | RoofForm::Dome) => {
            wpick(seed, 0x34, &[(0u8, 6), (1, 1)])
        }
        Family::House => wpick(seed, 0x34, &[(0u8, 3), (1, 4), (2, 2)]),
        Family::Townhouse => wpick(seed, 0x35, &[(0u8, 4), (1, 3)]),
        Family::Industrial => ctx.theme % 3,
        Family::Civic => if ctx.civic == CivicKind::Church { 1 } else { 0 },
        _ => 0,
    };
    let dspec = if f == Family::House {
        map::driveways::DrivewaySpec::decode(ctx.driveway)
    } else {
        map::driveways::DrivewaySpec::default()
    };
    let garage = if f == Family::House && dspec.has_driveway() {
        match dspec.shelter {
            map::driveways::Shelter::Pad => 0,
            map::driveways::Shelter::Carport => 1,
            map::driveways::Shelter::Garage => 2,
        }
    } else if f == Family::House {
        wpick(seed, 0x36, &[(0u8, 4), (1, 3), (2, 2)])
    } else {
        0
    };
    let garden = if matches!(f, Family::House | Family::Townhouse) {
        wpick(seed, 0x37, t.garden)
    } else if f == Family::Civic {
        wpick(seed, 0x38, &[(0u8, 3), (5, 3), (1, 2)])
    } else {
        5
    };
    let fence = if house_like {
        wpick(seed, 0x39, t.fence)
    } else {
        0
    };

    // Proportions. A house stands back from the pavement (a front garden); a
    // block fills its lot; a works spreads across it.
    let fw = ctx.footprint.0.max(1) as f32;
    let fd = ctx.footprint.1.max(1) as f32;
    let (fx, fy) = match f {
        Family::House => (0.60 + 0.24 * color::hash01((seed as i32) ^ 0x11, 0x41), 0.55 + 0.24 * color::hash01((seed as i32) ^ 0x12, 0x42)),
        Family::Townhouse => (0.66 + 0.24 * color::hash01(seed as i32, 0x43), 0.64 + 0.24 * color::hash01(seed as i32, 0x44)),
        Family::Shop | Family::Apartment | Family::Office => (0.82 + 0.12 * color::hash01(seed as i32, 0x45), 0.78 + 0.14 * color::hash01(seed as i32, 0x46)),
        Family::Industrial => (0.64 + 0.12 * color::hash01(seed as i32, 0x47), 0.78 + 0.12 * color::hash01(seed as i32, 0x48)),
        Family::Civic => (0.84 + 0.12 * color::hash01(seed as i32, 0x47), 0.78 + 0.14 * color::hash01(seed as i32, 0x48)),
        Family::Tower => (0.94, 0.94),
    };
    let mut w = fw * fx;
    let mut d = fd * fy;
    if matches!(plan, Plan::Narrow) && !dspec.has_driveway() {
        w *= 0.64;
    }
    if f == Family::Civic && (ctx.civic == CivicKind::Church || ctx.civic == CivicKind::FireStation) {
        w = (w * 0.96).min(fw * 0.96);
    }
    if matches!(plan, Plan::Courtyard) {
        d *= 0.92;
    }
    if let Some(lay) = map::driveways::layout(ctx.footprint.0 as i32, ctx.footprint.1 as i32, ctx.front, dspec) {
        let f = map::carplaces::Frame::new(0, 0, ctx.footprint.0 as i32, ctx.footprint.1 as i32, ctx.front);
        let (hx0, hy0, hx1, hy1) = map::driveways::rect_to_world(&f, lay.house_rect);
        let max_w = (hx1 - hx0).max(0.45);
        let max_d = (hy1 - hy0).max(0.45);
        w = (max_w * (0.80 + 0.16 * color::hash01((seed as i32) ^ 0x11, 0x41))).max(0.45).min(max_w * 0.98);
        d = (max_d * (0.76 + 0.20 * color::hash01((seed as i32) ^ 0x12, 0x42))).max(0.45).min(max_d * 0.96);
    } else {
        w = w.max(0.45).min(fw * 0.98);
        d = d.max(0.45).min(fd * 0.98);
    }

    let floor = if render::worldscale::is_real() {
        // B109: a storey is 3 m = 30 px (a works' hall is taller, a house a touch lower).
        match f {
            Family::House => 29,
            Family::Industrial => 36,
            Family::Civic => 32,
            _ => 30,
        }
    } else {
        match f {
            Family::House => 12,
            Family::Townhouse => 11,
            Family::Shop => 11,
            Family::Apartment => 10,
            Family::Office => 10,
            Family::Industrial => 13,
            Family::Civic => 11,
            Family::Tower => 4,
        }
    };
    let mut drawn = match f {
        Family::House => {
            if matches!(roof, RoofForm::AFrame) {
                1
            } else if let Some(r) = &set {
                // B230: the set's own house height (one storey in adobe and
                // ranch country, two in a terraced or timber town).
                let (lo, hi) = r.def.house_storeys;
                let lo = if matches!(plan, Plan::Split | Plan::TwinGable) { lo.max(2).min(hi) } else { lo };
                lo + (color::hash_seed(seed, 0x51) % (hi - lo + 1).max(1) as u32) as i32
            } else if matches!(plan, Plan::Split | Plan::Wing | Plan::TwinGable) || ctx.storeys >= 3 {
                2
            } else {
                1 + (color::hash_seed(seed, 0x51) % 2) as i32
            }
        }
        Family::Townhouse | Family::Shop => (ctx.storeys as i32).clamp(2, 4),
        Family::Apartment | Family::Office => block_height(f, ctx.storeys, seed),
        Family::Industrial => (ctx.storeys as i32).clamp(1, 2),
        Family::Civic => match ctx.civic {
            CivicKind::Hospital => (ctx.storeys as i32).clamp(2, 5),
            CivicKind::School | CivicKind::TownHall => 2,
            CivicKind::Church => 3,
            _ => (ctx.storeys as i32).clamp(1, 3),
        },
        Family::Tower => 0,
    };

    // Keep Mansard, Monitor, Butterfly, Dome at all block heights, and keep pitched
    // roofs on old-core / main-street blocks up to 5 storeys so mid-rise blocks
    // don't all collapse into identical flat slabs.
    if matches!(f, Family::Apartment | Family::Shop | Family::Townhouse | Family::Office)
        && !matches!(roof, RoofForm::Flat | RoofForm::Shed | RoofForm::Mansard | RoofForm::Monitor | RoofForm::Butterfly | RoofForm::Dome)
        && (drawn >= 6 || (drawn >= 4 && style == BuildingStyle::ModernGlass && matches!(era, Era::City | Era::Metropolis)))
    {
        roof = if color::hash_seed(seed, 0x55) % 4 == 0 {
            RoofForm::Mansard
        } else {
            RoofForm::Flat
        };
    }
    if matches!(roof, RoofForm::Monitor | RoofForm::Butterfly | RoofForm::AFrame | RoofForm::Dome)
        && ((matches!(roof, RoofForm::Monitor) && matches!(finish, Finish::Glass))
            || !matches!(plan, Plan::Box | Plan::Narrow | Plan::Stilts))
    {
        roof = if matches!(f, Family::Apartment | Family::Office | Family::Industrial) {
            RoofForm::Flat
        } else if set.is_some() {
            // B230: fall back to the set's own commonest roof that fits (a
            // flat roof behind a parapet in a dry land, not a foreign gable).
            let mut own: Vec<(RoofForm, u32)> = roof_list
                .iter()
                .copied()
                .filter(|(rf, _)| !matches!(rf, RoofForm::Monitor | RoofForm::Butterfly | RoofForm::AFrame | RoofForm::Dome))
                .collect();
            own.sort_by(|a, b| b.1.cmp(&a.1));
            own.first().map(|x| x.0).unwrap_or(RoofForm::Gable)
        } else {
            RoofForm::Gable
        };
    }
    // Re-pick civic roof material if a Dome/AFrame fell back to a pitched roof.
    let roof_mat = if new_civic_hall()
        && f == Family::Civic
        && !matches!(roof, RoofForm::Flat | RoofForm::Dome)
        && matches!(roof_mat, RoofMat::Membrane | RoofMat::Metal)
    {
        wpick(seed, 0x23, roof_mats(f, roof, &t))
    } else {
        roof_mat
    };

    // The base band's height: a shop front or a colonnade is a storey of its own.
    let base = base_for(f, style, ctx, set.as_ref());
    let base_floors = match base {
        Base::None => 0,
        Base::StonePlinth | Base::RaisedPlaza => 0,
        Base::ShopFront | Base::Colonnade | Base::GlassLobby | Base::MallScreen => 1,
        Base::Parking => 1,
    };
    let z_podium = base_floors * floor;

    // Height budget: the family's crown cap is the sprite box, so a tall lot in
    // a small box gives way (a drawn storey fewer) rather than being clipped.
    let mut z_top;
    let mut rise;
    let mut z_crown;
    let pct = t.pitch.0 as f32
        + (t.pitch.1 - t.pitch.0) as f32 * color::hash01((seed as i32) ^ 0x61, 0x62);
    // B230: a stilt house stands on its posts — `volumes()` lifts the body by
    // `vy(7)` — so the height budget has to include that raise. It did not, so
    // a one-storey stilt house got a 12 px budget for a 7 px post: a 5 px wall
    // too short for a single window row, and the house read as a roof with a
    // blank band under it.
    let stilt = if matches!(plan, Plan::Stilts) { render::worldscale::vy(7) } else { 0 };
    loop {
        z_top = z_podium + stilt + drawn * floor;
        let flat = matches!(roof, RoofForm::Flat);
        let span = w.min(d) * crate::geom::hw();
        let pitched = (span * pct / 100.0) as i32;
        let vy = render::worldscale::vy;
        rise = if flat {
            vy(4)
        } else if matches!(roof, RoofForm::AFrame) {
            (pitched * 3 / 2).clamp(vy(12), vy(30))
        } else if matches!(roof, RoofForm::Dome) {
            (pitched * 8 / 10).clamp(vy(8), vy(22))
        } else if matches!(roof, RoofForm::Mansard) {
            (pitched * 7 / 10).clamp(vy(7), vy(20))
        } else if matches!(roof, RoofForm::Monitor) {
            (pitched * 6 / 10).clamp(vy(6), vy(16))
        } else if matches!(roof, RoofForm::Butterfly) {
            (pitched / 2).clamp(vy(5), vy(13))
        } else if matches!(f, Family::House) {
            pitched.clamp(vy(5), vy(26))
        } else if matches!(f, Family::Townhouse | Family::Shop) {
            pitched.clamp(vy(5), vy(16))
        } else {
            pitched.clamp(vy(4), vy(13))
        };
        z_crown = z_top + rise;
        if z_crown <= crown_cap(f, ctx.civic) || drawn <= 1 {
            break;
        }
        drawn -= 1;
    }

    // Facade selection: give every family genuine variety without putting raw
    // skyscraper diagrids onto traditional cottages or pitched shop-with-flats.
    let facade = if matches!(finish, Finish::Glass) && matches!(f, Family::Office | Family::Apartment) {
        Facade::Curtain
    } else if matches!(f, Family::House) {
        match finish {
            Finish::Brick | Finish::Stone if color::hash_seed(seed, 0x71) % 3 == 0 => {
                wpick(seed, 0x72, &[(Facade::PunchedStone, 3), (Facade::BrickTrim, 4), (Facade::Terracotta, 2)])
            }
            _ => Facade::BrickTrim,
        }
    } else if let (Some(r), true) = (&set, matches!(f, Family::Townhouse | Family::Shop)) {
        // B230: a terrace or a shop wears its set's block facades (the
        // Mediterranean balcony front, the shophouse's louvres), with the
        // kit's house wall (`BrickTrim`: shutters, arches, flower boxes) as
        // the set's own vernacular front.
        let mut t = mix(r.def.block_fac[arch::band(r.era)], &[(Facade::BrickTrim, 3)], 1);
        t.retain(|(fc, _)| !matches!(fc, Facade::Diagrid | Facade::Exoskeleton));
        if !matches!(roof, RoofForm::Flat | RoofForm::Butterfly) {
            t.retain(|(fc, _)| {
                !matches!(
                    fc,
                    Facade::Curtain | Facade::VerticalFins | Facade::Louvres | Facade::Sawtooth | Facade::Checker | Facade::StripWindows
                )
            });
        }
        wpick(seed, 0x71, &t)
    } else if matches!(f, Family::Townhouse) {
        wpick(seed, 0x71, &[
            (Facade::BrickTrim, 5),
            (Facade::PunchedStone, 3),
            (Facade::Terracotta, 2),
            (Facade::Balconies, 2),
        ])
    } else if matches!(f, Family::Shop) {
        let raw = wpick(seed, 0x71, &[
            (Facade::BrickTrim, 4),
            (Facade::PunchedStone, 3),
            (Facade::Terracotta, 3),
            (Facade::Balconies, 2),
            (Facade::Checker, 2),
            (Facade::StripWindows, 1),
        ]);
        if matches!(raw, Facade::Checker | Facade::StripWindows)
            && !matches!(roof, RoofForm::Flat | RoofForm::Butterfly)
        {
            Facade::BrickTrim
        } else {
            raw
        }
    } else {
        let mut raw = match &set {
            Some(r) if matches!(f, Family::Apartment | Family::Office | Family::Civic) => {
                wpick(seed, 0x71, r.def.block_fac[arch::band(r.era)])
            }
            _ => wpick(seed, 0x71, facades(style)),
        };
        let pitched_roof = matches!(
            roof,
            RoofForm::Gable
                | RoofForm::GableCross
                | RoofForm::Hip
                | RoofForm::Pyramid
                | RoofForm::Saltbox
                | RoofForm::HalfHip
                | RoofForm::Gambrel
                | RoofForm::Shed
                | RoofForm::AFrame
                | RoofForm::Monitor
                | RoofForm::Mansard
                | RoofForm::Dome
        );
        // B268 (H258 02a/02b): civic halls and libraries are solid opaque masonry
        // with clear punched windows — never glass curtain walls, vertical fins,
        // louvres, diagrids, terracotta baguettes or slatted grilles that read
        // hollow or vertically striped at 1x.
        if new_civic_hall() && f == Family::Civic {
            if !matches!(raw, Facade::PunchedStone | Facade::BrickTrim) {
                raw = wpick(
                    seed,
                    0x72,
                    &[(Facade::PunchedStone, 5), (Facade::BrickTrim, 4)],
                );
            }
        } else if matches!(raw, Facade::Diagrid | Facade::Exoskeleton)
            && (!matches!(f, Family::Office | Family::Tower)
                || !matches!(roof, RoofForm::Flat | RoofForm::Butterfly))
        {
            raw = if matches!(f, Family::Office) {
                Facade::PunchedStone
            } else {
                Facade::Balconies
            };
        } else if pitched_roof
            && matches!(
                raw,
                Facade::Curtain
                    | Facade::VerticalFins
                    | Facade::Louvres
                    | Facade::Sawtooth
                    | Facade::Checker
                    | Facade::StripWindows
            )
        {
            raw = match f {
                Family::Office => Facade::PunchedStone,
                _ => Facade::Terracotta,
            };
        }
        raw
    };
    let material = match finish {
        Finish::Glass => Material::GlassBlue,
        Finish::Brick => Material::RedBrick,
        Finish::Stone => Material::Limestone,
        Finish::Concrete => Material::Concrete,
        Finish::Panel => Material::WhitePanel,
        Finish::Corrugated | Finish::Log | Finish::Timber => Material::SilverSteel,
        Finish::Adobe | Finish::Stucco => Material::Sandstone,
        Finish::Clapboard | Finish::Shingle => Material::WhitePanel,
    };
    let material = if matches!(f, Family::House | Family::Townhouse) {
        material
    } else if new_civic_hall() && f == Family::Civic {
        // Civic halls keep opaque architectural masonry/stone/panel materials.
        let civic_ok = |m: Material| {
            matches!(
                m,
                Material::Limestone
                    | Material::Sandstone
                    | Material::RedBrick
                    | Material::BuffBrick
                    | Material::Brownstone
                    | Material::Concrete
                    | Material::WhitePanel
                    | Material::Champagne
            )
        };
        let picked = if let Some(r) = &set {
            let all: Vec<(Material, u32)> = mix(r.def.block_mats[arch::band(r.era)], r.fl.block_mat, 1)
                .into_iter()
                .filter(|(m, _)| wears(facade, *m) && civic_ok(*m))
                .collect();
            if all.is_empty() || (wears(facade, material) && civic_ok(material) && color::hash_seed(seed, 0x82) % 100 < 50) {
                if civic_ok(material) { material } else { Material::Limestone }
            } else {
                wpick(seed, 0x81, &all)
            }
        } else {
            let m = pick_material_weighted(seed, style, era, facade, material);
            if civic_ok(m) {
                m
            } else if civic_ok(material) {
                material
            } else {
                Material::Limestone
            }
        };
        picked
    } else if let Some(r) = &set {
        let all: Vec<(Material, u32)> = mix(r.def.block_mats[arch::band(r.era)], r.fl.block_mat, 1)
            .into_iter()
            .filter(|(m, _)| wears(facade, *m))
            .collect();
        if all.is_empty() || (wears(facade, material) && color::hash_seed(seed, 0x82) % 100 < 35) {
            material
        } else {
            wpick(seed, 0x81, &all)
        }
    } else {
        pick_material_weighted(seed, style, era, facade, material)
    };

    // Rich window opening styles & ornament language by family and era.
    let set_opening = set.as_ref().and_then(|r| {
        // Era-true (D191): the village keeps the region's own openings; from
        // the town on, a house picks up the block's (a shopfront, a ribbon).
        let era_home = mix(r.def.open_home, r.def.open_block, r.era.saturating_sub(1) as u32);
        match f {
            Family::House | Family::Townhouse | Family::Industrial => {
                Some(wpick(seed, 0x73, &mix(&era_home, r.fl.open, 1)))
            }
            Family::Shop | Family::Apartment | Family::Office => {
                Some(wpick(seed, 0x73, &mix(r.def.open_block, r.fl.open, 1)))
            }
            _ => None,
        }
    });
    let set_ornament = set.as_ref().and_then(|r| {
        let era_home = mix(r.def.orn_home, r.def.orn_block, r.era.saturating_sub(1) as u32);
        match f {
            Family::House | Family::Townhouse | Family::Industrial => {
                Some(wpick(seed, 0x74, &mix(&era_home, r.fl.orn, 1)))
            }
            Family::Shop | Family::Apartment => {
                Some(wpick(seed, 0x74, &mix(r.def.orn_block, r.fl.orn, 1)))
            }
            Family::Civic => Some(wpick(
                seed,
                0x74,
                &mix(r.def.orn_civic, r.def.orn_block, r.era.saturating_sub(1) as u32),
            )),
            _ => None,
        }
    });
    let opening = if let Some(o) = set_opening { o } else { match f {
        Family::House | Family::Townhouse => wpick(seed, 0x73, &[
            (OpeningStyle::Sash, 3),
            (OpeningStyle::Casement, 3),
            (OpeningStyle::Arched, 2),
            (OpeningStyle::FrenchBalcony, 2),
            (OpeningStyle::Bay, 2),
        ]),
        Family::Shop => wpick(seed, 0x73, &[
            (OpeningStyle::StorefrontArcade, 3),
            (OpeningStyle::Arched, 2),
            (OpeningStyle::Sash, 2),
            (OpeningStyle::FrenchBalcony, 2),
            (OpeningStyle::Bay, 1),
        ]),
        Family::Apartment => wpick(seed, 0x73, &[
            (OpeningStyle::FrenchBalcony, 3),
            (OpeningStyle::Sash, 2),
            (OpeningStyle::Casement, 2),
            (OpeningStyle::Bay, 2),
            (OpeningStyle::Ribbon, 2),
        ]),
        Family::Office => wpick(seed, 0x73, &[
            (OpeningStyle::Ribbon, 3),
            (OpeningStyle::Casement, 2),
            (OpeningStyle::Arched, 1),
            (OpeningStyle::Sash, 2),
        ]),
        Family::Civic => wpick(seed, 0x73, &[
            (OpeningStyle::Arched, 4),
            (OpeningStyle::Sash, 2),
            (OpeningStyle::Casement, 2),
        ]),
        _ => OpeningStyle::Casement,
    } };
    let ornament = if let Some(o) = set_ornament { o } else { match f {
        Family::House => wpick(seed, 0x74, &[
            (Ornament::None, 2),
            (Ornament::Pergola, 2),
            (Ornament::Portico, 2),
            (Ornament::Quoins, 2),
            (Ornament::Turret, 1),
            (Ornament::Balconies, 2),
        ]),
        Family::Townhouse => wpick(seed, 0x74, &[
            (Ornament::None, 1),
            (Ornament::StepGable, 2),
            (Ornament::Balconies, 3),
            (Ornament::Quoins, 2),
            (Ornament::Cornice, 2),
        ]),
        Family::Shop => wpick(seed, 0x74, &[
            (Ornament::Cornice, 3),
            (Ornament::Balconies, 2),
            (Ornament::StepGable, 2),
            (Ornament::Quoins, 1),
            (Ornament::Turret, 1),
        ]),
        Family::Apartment => wpick(seed, 0x74, &[
            (Ornament::Balconies, 4),
            (Ornament::Cornice, 3),
            (Ornament::Pergola, 2),
            (Ornament::Quoins, 1),
        ]),
        Family::Office | Family::Industrial => wpick(seed, 0x74, &[
            (Ornament::Cornice, 3),
            (Ornament::None, 3),
            (Ornament::Pergola, 1),
        ]),
        Family::Civic => wpick(seed, 0x74, &[
            (Ornament::Portico, 4),
            (Ornament::Cornice, 3),
            (Ornament::Quoins, 2),
        ]),
        Family::Tower => Ornament::Cornice,
    } };
    let trim = (color::hash_seed(seed, 0x75) % 12) as u8;
    let variant_id = (color::hash_seed(seed, 0x76) % 12) as u8;

    let top = if matches!(roof, RoofForm::Flat | RoofForm::Butterfly | RoofForm::Monitor) && !matches!(f, Family::House) {
        pick_roof_kit(seed, style, f, material)
    } else {
        Top::FlatPlant
    };
    Design {
        era: ctx.era,
        family: f,
        base,
        body: body_of(f, plan, ctx.storeys, seed),
        massing: Massing::None,
        facade,
        top,
        material,
        storeys: ctx.storeys,
        w,
        d,
        bw: fw,
        bd: fd,
        floor,
        z_podium,
        // A house stands back from the street for its front garden; a block
        // fills its lot. The draw uses these to place the volumes.
        z_top,
        z_crown,
        seed,
        age: ctx.age,
        crown_lights: false,
        crown_pal: 0,
        led_edge: false,
        civic: ctx.civic,
        plan,
        roof,
        roof_mat,
        roof_tint,
        finish,
        paint,
        trim,
        opening,
        ornament,
        variant_id,
        porch,
        dormers,
        bay,
        chimney,
        garage,
        garden,
        fence,
        // B230: a set's deep eaves are for its houses; a block or a civic hall
        // keeps a lot-safe overhang.
        eaves: if set.is_some() && !house_like { t.eaves.min(9) } else { t.eaves },
        pitch: pct.round().clamp(0.0, 255.0) as u8,
        wall: pal[paint as usize % n] as usize,
        biome: ctx.biome,
        front: ctx.front,
        driveway: ctx.driveway,
        venue: 0,
        shutters: set.as_ref().map(|r| {
            let (pct, cols) = r.def.shutters;
            let h = color::hash_seed(seed, 0x401);
            let on = !cols.is_empty() && h % 100 < pct as u32;
            let c = cols.get((color::hash_seed(seed, 0x402) as usize) % cols.len().max(1)).copied().unwrap_or(0);
            (on, render::palette::OPAQUE | c)
        }),
    }
}

/// B299a: how tall a block is drawn. It used to be clamped to 3-5 storeys, so a
/// downtown lot of 8 storeys and one of 26 drew the same 3-5 storey block and
/// every street lined up at one height. Now a block follows the lot's own rank
/// (the sim's skyline, whose peak is downtown, D177) up to the family's drawn
/// cap, with a per-lot spread so two neighbours of the same rank differ.
fn block_height(f: Family, storeys: u8, seed: u64) -> i32 {
    let real = render::worldscale::is_real();
    let (lo, cap) = match f {
        Family::Apartment => (3, if real { 8 } else { 10 }),
        _ => (2, if real { 9 } else { 11 }),
    };
    // The sim's own rank: a downtown lot (18+) draws near the cap, an edge lot
    // (6) near the bottom, and anything shorter keeps its storeys.
    let low_rank = if real { 6 } else { 6 };
    let rank = ((storeys as f32 - low_rank as f32) / 14.0).clamp(0.0, 1.0);
    let mid = (lo as f32 + rank * (cap - lo) as f32).round() as i32;
    // A per-lot spread of one storey (two on a tall lot), deterministic from the
    // lot: a street of the same-ranked blocks steps up and down instead of
    // ending in one straight line.
    let w = if storeys >= 12 { 2 } else { 1 };
    let spread = (color::hash_seed(seed, 0x5A) % (2 * w as u32 + 1)) as i32 - w;
    (mid + spread).clamp(lo, cap)
}

/// B299a: the body a block's plan draws. `Body` was `Slab` for every apartment,
/// office and shop — an axis of the skin the low-rise draw never read, so it
/// called an L-plan block and a stepped one "slab" alike (and stage 1's visual
/// key, which carries it, could not tell those apart). A block's silhouette *is*
/// its plan (`building::volumes`), so the body now names it: a cross-plan block
/// is a `Cross`, a stepped one is `Stacked`/`Tapered`, a corner-anchored one is
/// `Chamfered`, twin bays are a `Twin`, an L is an `LPlan`.
fn body_of(f: Family, plan: Plan, storeys: u8, seed: u64) -> Body {
    match f {
        Family::House | Family::Townhouse | Family::Industrial | Family::Civic | Family::Tower => {
            Body::Square
        }
        Family::Shop => Body::Slab,
        Family::Apartment | Family::Office => match plan {
            Plan::L | Plan::Wing => Body::LPlan,
            Plan::T | Plan::Cross => Body::Cross,
            Plan::Split | Plan::TwinGable => Body::Twin,
            Plan::Corner => Body::Chamfered,
            // A stepped block steps its own top; a tall one now and then narrows
            // with height instead.
            Plan::Stepped => {
                if storeys >= 12 && color::hash_seed(seed, 0x5B) % 3 == 0 {
                    Body::Tapered
                } else {
                    Body::Stacked
                }
            }
            Plan::Row | Plan::Narrow => Body::Slab,
            _ => Body::Square,
        },
    }
}

/// A material that wears the picked facade, keeping the district's own bias.
fn pick_material_weighted(
    seed: u64,
    style: BuildingStyle,
    era: Era,
    facade: Facade,
    fallback: Material,
) -> Material {
    let all: Vec<(Material, u32)> = materials(style, era)
        .iter()
        .copied()
        .filter(|m| wears(facade, *m))
        .map(|m| (m, material_weight(style, m)))
        .collect();
    if all.len() <= 1 {
        return fallback;
    }
    let m = wpick(seed, 0x81, &all);
    // Keep a nod to the cladding where it is compatible.
    if wears(facade, fallback) && color::hash_seed(seed, 0x82) % 100 < 35 {
        fallback
    } else {
        m
    }
}

/// The rooftop kit on a flat roof (rich variety of equipment, tanks, gardens, skylights).
fn pick_roof_kit(seed: u64, style: BuildingStyle, f: Family, m: Material) -> Top {
    // B299a: a mid-rise flat roof was FlatPlant two times in six and nothing
    // else but plant, so every block in a street carried the same deck. The pool
    // is the whole set of tops a 6-storey block can wear (a deco crown, a roof
    // garden, a water tank, a lantern, a sign box), not just the plant room.
    // The table is asked at a tall-storey count so the height-gated crowns
    // (a lit ring, a lantern row) are in the pool; the forms that need a real
    // tower (a helipad, an open lattice, a needle) are filtered out below.
    let table = tops(style, m, Body::Square, 20);
    let ok: Vec<(Top, u32)> = table
        .into_iter()
        .filter(|(t, _)| {
            matches!(
                t,
                Top::FlatPlant
                    | Top::WaterTank
                    | Top::RoofGarden
                    | Top::Lantern
                    | Top::CrownRing
                    | Top::Ziggurat
                    | Top::PyramidCap
                    | Top::AntennaCluster
                    | Top::CoolingTowers
                    | Top::Helipad
                    | Top::LightBox
            ) && match f {
                Family::Industrial => !matches!(t, Top::Helipad | Top::LightBox | Top::RoofGarden | Top::Lantern),
                Family::Civic => !matches!(t, Top::Helipad | Top::LightBox),
                Family::Shop => !matches!(t, Top::CoolingTowers | Top::Helipad | Top::AntennaCluster),
                _ => !matches!(t, Top::Helipad),
            }
        })
        .collect();
    if ok.is_empty() {
        Top::FlatPlant
    } else {
        wpick(seed, 0x91, &ok)
    }
}
