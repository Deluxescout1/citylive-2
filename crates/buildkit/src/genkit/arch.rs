//! B230 (D185, D191): the regional style sets as data the picker reads.
//!
//! A [`SetDef`] declares, for each era (settlement, village, town, city,
//! metropolis), what a region builds its homes and its blocks in, the roofs it
//! puts on them, its window rhythm, ornament, colours, tower manner and storey
//! range. A [`Flavour`] is one parent city's manner (D191) laid over its set:
//! extra weight on the materials, roofs, plans, ornament, colours and tower
//! forms that make a Boston street read as Boston and a Miami one as Miami.
//! Everything is an original design in the city's manner; nothing copies a
//! named building, logo or sign.
//!
//! The sources behind every table are cited in `notes/B230.md` (Oliver,
//! *Encyclopedia of Vernacular Architecture of the World*; McAlester, *A Field
//! Guide to American Houses*; the 1916 New York Zoning Resolution; the
//! Haussmann building regulations of 1859/1884; national heritage registers).
//!
//! Era bands: homes and walls change every era; block roofs, block materials
//! and block facades have three bands (traditional = settlement..town, city,
//! metropolis) and towers two (city = the masonry and Deco age, metropolis =
//! the glass age, keeping the region's cues: screens, roof gardens, colours).

use map::arch::{LotArch, Parent, StyleSet};

use super::{Base, Facade, Finish, Massing, Material, OpeningStyle, Ornament, Plan, RoofForm, RoofMat, Top};

pub(crate) type W<T> = &'static [(T, u32)];

/// A set's home vernacular: the roofs, coverings, pitch and yard of its houses.
pub(crate) struct Vern {
    pub roofs: W<RoofForm>,
    pub mats: W<RoofMat>,
    /// Pitch as a percentage of the roof's short side (steep for snow, low for
    /// dry and hot lands).
    pub pitch: (u8, u8),
    /// Eave overhang in hundredths of a tile (wide for rain and sun).
    pub eaves: u8,
    pub porch: W<u8>,
    pub fence: W<u8>,
    pub garden: W<u8>,
    pub stilts: u32,
    pub courtyard: u32,
}

/// A tower's manner in one era band.
pub(crate) struct TowerRow {
    pub bases: W<Base>,
    pub massings: W<Massing>,
    pub facades: W<Facade>,
    pub materials: W<Material>,
    pub tops: W<Top>,
}

pub(crate) struct SetDef {
    pub vern: Vern,
    /// Walls of houses and townhouses, per era (0 settlement … 4 metropolis).
    pub home_fin: [W<Finish>; 5],
    /// Walls of shops, apartments and offices, per era.
    pub block_fin: [W<Finish>; 5],
    /// Roofs of townhouse, shop, apartment and office blocks: traditional,
    /// city, metropolis.
    pub block_roofs: [W<RoofForm>; 3],
    /// The facade materials of mid-rise blocks, per band.
    pub block_mats: [W<Material>; 3],
    /// The facade systems of mid-rise blocks, per band.
    pub block_fac: [W<Facade>; 3],
    pub civic_fin: W<Finish>,
    pub civic_roofs: W<RoofForm>,
    pub industry_fin: W<Finish>,
    pub open_home: W<OpeningStyle>,
    pub open_block: W<OpeningStyle>,
    pub orn_home: W<Ornament>,
    pub orn_block: W<Ornament>,
    pub orn_civic: W<Ornament>,
    /// Preferred paint indices (into `pick::paints(finish)`) per finish.
    pub paints: &'static [(Finish, &'static [u8])],
    /// Preferred roof tint indices (into the `roofs` tint table of each covering).
    pub tints: &'static [(RoofMat, &'static [u8])],
    /// Towers: [city band, metropolis band].
    pub tower: [TowerRow; 2],
    /// The ground floor: what the set builds at the pavement (the bazaar's
    /// arcade, the shophouse's five-foot way, the adobe portal, the glass
    /// lobby). The district's role mixes its own say in on top.
    pub base: W<Base>,
    /// Drawn storeys of a house (real houses: 1 in adobe and ranch country, 2-3
    /// in a terraced town).
    pub house_storeys: (i32, i32),
    /// Shutters on a house wall: the share of buildings that hang them and
    /// their colours (0xRRGGBB). The Mediterranean's green and blue louvres,
    /// none on an adobe or a glass wall.
    pub shutters: (u8, &'static [u32]),
}

/// One parent city's manner (D191), added on top of its set's weights.
#[derive(Clone, Copy)]
pub(crate) struct Flavour {
    pub home_fin: W<Finish>,
    pub block_fin: W<Finish>,
    pub home_roofs: W<RoofForm>,
    pub block_roofs: W<RoofForm>,
    pub plans: W<Plan>,
    pub open: W<OpeningStyle>,
    pub orn: W<Ornament>,
    pub porch: W<u8>,
    pub paints: &'static [(Finish, &'static [u8])],
    pub tints: &'static [(RoofMat, &'static [u8])],
    pub block_mat: W<Material>,
    pub tower_massing: W<Massing>,
    pub tower_fac: W<Facade>,
    pub tower_mat: W<Material>,
    pub tower_top: W<Top>,
    pub tower_base: W<Base>,
}

const NONE: Flavour = Flavour {
    home_fin: &[],
    block_fin: &[],
    home_roofs: &[],
    block_roofs: &[],
    plans: &[],
    open: &[],
    orn: &[],
    porch: &[],
    paints: &[],
    tints: &[],
    block_mat: &[],
    tower_massing: &[],
    tower_fac: &[],
    tower_mat: &[],
    tower_top: &[],
    tower_base: &[],
};

/// Merge a set's weights with a flavour's (the flavour counts `k` times).
pub(crate) fn mix<T: Copy + PartialEq>(a: &[(T, u32)], b: &[(T, u32)], k: u32) -> Vec<(T, u32)> {
    let mut out: Vec<(T, u32)> = a.to_vec();
    for &(v, w) in b {
        if let Some(e) = out.iter_mut().find(|(x, _)| *x == v) {
            e.1 += w * k;
        } else {
            out.push((v, w * k));
        }
    }
    out
}

/// The traditional / city / metropolis band of an era.
pub(crate) fn band(era: u8) -> usize {
    match era {
        0..=2 => 0,
        3 => 1,
        _ => 2,
    }
}

/// The tower band (city = masonry and Deco, metropolis = glass).
pub(crate) fn tower_band(era: u8) -> usize {
    if era <= 3 { 0 } else { 1 }
}

/// A lot's resolved style: its set's tables and its parent's flavour.
pub(crate) struct Resolved {
    pub def: &'static SetDef,
    pub fl: Flavour,
    pub era: u8,
}

pub(crate) fn resolve(a: &LotArch) -> Option<Resolved> {
    let def = set_def(a.set)?;
    Some(Resolved { def, fl: flavour(a.parent), era: a.era.min(4) })
}

// -----------------------------------------------------------------------------
// The ten sets
// -----------------------------------------------------------------------------

use Facade as F;
use Finish::*;
use Massing as M;
use Material as Mt;
use OpeningStyle as O;
use Ornament as Or;
use RoofForm::*;
use Top as Tp;

pub(crate) fn set_def(s: StyleSet) -> Option<&'static SetDef> {
    Some(match s {
        StyleSet::Legacy => return None,
        StyleSet::European => &EUROPEAN,
        StyleSet::American => &AMERICAN,
        StyleSet::Nordic => &NORDIC,
        StyleSet::Mediterranean => &MEDITERRANEAN,
        StyleSet::Adobe => &ADOBE,
        StyleSet::MiddleEastern => &MIDEAST,
        StyleSet::EastAsian => &EASTASIA,
        StyleSet::Tropical => &TROPICAL,
        StyleSet::Alpine => &ALPINE,
        StyleSet::Modern => &MODERN,
    })
}

/// Temperate / European: timber frame and stone, then brick and render
/// terraces, stone mansard blocks in the city, glass that keeps the cornice
/// line in the metropolis.
static EUROPEAN: SetDef = SetDef {
    vern: Vern {
        roofs: &[(Gable, 5), (HalfHip, 2), (Hip, 2), (Mansard, 2), (GableCross, 2), (Gambrel, 1)],
        mats: &[(RoofMat::Slate, 5), (RoofMat::Tile, 4), (RoofMat::Thatch, 1)],
        pitch: (58, 86),
        eaves: 5,
        porch: &[(0, 5), (1, 4), (2, 1)],
        fence: &[(1, 3), (2, 4), (0, 2)],
        garden: &[(1, 4), (0, 2), (2, 2), (5, 1)],
        stilts: 0,
        courtyard: 2,
    },
    home_fin: [
        &[(Timber, 5), (Stone, 4), (Finish::Shingle, 1)],
        &[(Timber, 4), (Stone, 4), (Stucco, 2), (Brick, 1)],
        &[(Brick, 4), (Stucco, 3), (Stone, 2), (Timber, 2)],
        &[(Brick, 4), (Stucco, 4), (Stone, 3)],
        &[(Brick, 3), (Stucco, 3), (Panel, 2), (Stone, 1), (Concrete, 1)],
    ],
    block_fin: [
        &[(Timber, 3), (Stone, 4)],
        &[(Stone, 4), (Timber, 3), (Stucco, 2)],
        &[(Brick, 4), (Stone, 3), (Stucco, 3)],
        &[(Stone, 5), (Stucco, 3), (Brick, 3)],
        &[(Stone, 2), (Panel, 3), (Glass, 3), (Concrete, 1), (Brick, 2)],
    ],
    block_roofs: [
        &[(Gable, 5), (Mansard, 3), (HalfHip, 2), (Hip, 1)],
        &[(Mansard, 6), (Flat, 2), (Gable, 2), (Dome, 1)],
        &[(Flat, 5), (Mansard, 3), (Shed, 1), (Butterfly, 1)],
    ],
    block_mats: [
        &[(Mt::Sandstone, 4), (Mt::Limestone, 3), (Mt::RedBrick, 3), (Mt::BuffBrick, 2)],
        &[(Mt::Limestone, 5), (Mt::Sandstone, 4), (Mt::BuffBrick, 2), (Mt::Copper, 1)],
        &[(Mt::Limestone, 3), (Mt::GlassGrey, 3), (Mt::WhitePanel, 2), (Mt::Copper, 1), (Mt::RedBrick, 1)],
    ],
    block_fac: [
        &[(F::PunchedStone, 4), (F::BrickTrim, 4), (F::Terracotta, 1)],
        &[(F::PunchedStone, 5), (F::Balconies, 3), (F::BrickTrim, 2), (F::Terracotta, 1)],
        &[(F::PunchedStone, 3), (F::Curtain, 2), (F::VerticalFins, 2), (F::Balconies, 2), (F::Checker, 1)],
    ],
    civic_fin: &[(Stone, 6), (Brick, 3), (Stucco, 2)],
    civic_roofs: &[(Mansard, 3), (Hip, 3), (Gable, 3), (Dome, 2), (Pyramid, 1)],
    industry_fin: &[(Brick, 6), (Corrugated, 2), (Concrete, 2)],
    open_home: &[(O::Casement, 4), (O::Sash, 3), (O::FrenchBalcony, 2), (O::Bay, 1)],
    open_block: &[(O::FrenchBalcony, 5), (O::Sash, 3), (O::Arched, 2), (O::Casement, 1)],
    orn_home: &[(Or::StepGable, 3), (Or::Quoins, 2), (Or::Cornice, 2), (Or::None, 2)],
    orn_block: &[(Or::Cornice, 4), (Or::Balconies, 4), (Or::StepGable, 2), (Or::Quoins, 2)],
    orn_civic: &[(Or::Portico, 3), (Or::Cornice, 3), (Or::Quoins, 2), (Or::Turret, 1)],
    paints: &[
        (Brick, &[0, 1, 3, 4, 10]),
        (Stucco, &[0, 1, 2, 4, 13]),
        (Stone, &[0, 2, 4, 5]),
        (Timber, &[0, 1, 2, 3]),
    ],
    tints: &[(RoofMat::Slate, &[0, 1, 5, 2]), (RoofMat::Tile, &[0, 3, 5, 6]), (RoofMat::Metal, &[0, 8])],
    tower: [
        TowerRow {
            bases: &[(Base::Colonnade, 2), (Base::ShopFront, 3), (Base::StonePlinth, 2)],
            massings: &[(M::None, 2), (M::OneStep, 3), (M::WeddingCake, 1)],
            facades: &[(F::PunchedStone, 5), (F::BrickTrim, 2), (F::Balconies, 2)],
            materials: &[(Mt::Limestone, 4), (Mt::Sandstone, 3), (Mt::BuffBrick, 2), (Mt::Copper, 1)],
            tops: &[(Tp::FlatPlant, 2), (Tp::PyramidCap, 2), (Tp::Lantern, 1), (Tp::RoofGarden, 1), (Tp::WaterTank, 1)],
        },
        TowerRow {
            bases: &[(Base::ShopFront, 3), (Base::GlassLobby, 2), (Base::Colonnade, 1)],
            massings: &[(M::None, 3), (M::OneStep, 2), (M::Tapering, 2)],
            facades: &[(F::Curtain, 3), (F::PunchedStone, 2), (F::VerticalFins, 2), (F::Louvres, 1), (F::Checker, 1)],
            materials: &[(Mt::GlassGrey, 3), (Mt::GlassBlue, 2), (Mt::Limestone, 2), (Mt::WhitePanel, 2), (Mt::Copper, 1)],
            tops: &[(Tp::FlatPlant, 2), (Tp::RoofGarden, 3), (Tp::Lantern, 1), (Tp::PyramidCap, 1), (Tp::SlopedGlass, 1)],
        },
    ],
    /// The ground floor this region builds at the pavement.
    base: &[(Base::None, 1), (Base::Colonnade, 2), (Base::StonePlinth, 2), (Base::ShopFront, 2)],
    house_storeys: (2, 3),
    shutters: (55, &[0x2E5A3C, 0x3A5C82, 0x6A3A34, 0x4A4C52, 0x5C7664]),
};

/// American: log and frame, then clapboard and porches, the brick Main
/// Street, Art Deco setback towers, mid-century, then glass.
static AMERICAN: SetDef = SetDef {
    vern: Vern {
        roofs: &[(Gable, 5), (GableCross, 3), (Hip, 3), (Gambrel, 2), (Saltbox, 1), (HalfHip, 1)],
        mats: &[(RoofMat::Shingle, 6), (RoofMat::Metal, 2), (RoofMat::Slate, 1)],
        pitch: (44, 70),
        eaves: 8,
        porch: &[(2, 5), (3, 2), (1, 2), (0, 1)],
        fence: &[(3, 4), (0, 3), (2, 2)],
        garden: &[(0, 6), (1, 2), (2, 1)],
        stilts: 0,
        courtyard: 0,
    },
    home_fin: [
        &[(Log, 5), (Clapboard, 3)],
        &[(Clapboard, 6), (Log, 1), (Finish::Shingle, 2)],
        &[(Clapboard, 5), (Brick, 2), (Finish::Shingle, 2)],
        &[(Clapboard, 3), (Brick, 4), (Stone, 1), (Finish::Shingle, 1)],
        &[(Clapboard, 3), (Brick, 3), (Panel, 2), (Stucco, 1)],
    ],
    block_fin: [
        &[(Clapboard, 4), (Log, 2)],
        &[(Clapboard, 3), (Brick, 3)],
        &[(Brick, 6), (Stone, 1), (Clapboard, 1)],
        &[(Brick, 5), (Stone, 3), (Concrete, 1)],
        &[(Glass, 3), (Panel, 3), (Brick, 2), (Concrete, 1)],
    ],
    block_roofs: [
        &[(Flat, 5), (Gable, 3), (Hip, 1)],
        &[(Flat, 7), (Mansard, 2)],
        &[(Flat, 7), (Shed, 1), (Butterfly, 1)],
    ],
    block_mats: [
        &[(Mt::RedBrick, 6), (Mt::BuffBrick, 3), (Mt::Brownstone, 2)],
        &[(Mt::RedBrick, 4), (Mt::BuffBrick, 4), (Mt::Limestone, 3), (Mt::Brownstone, 2)],
        &[(Mt::GlassBlue, 3), (Mt::WhitePanel, 2), (Mt::SilverSteel, 2), (Mt::RedBrick, 2), (Mt::Concrete, 1)],
    ],
    block_fac: [
        &[(F::BrickTrim, 6), (F::PunchedStone, 2)],
        &[(F::BrickTrim, 4), (F::PunchedStone, 4), (F::Terracotta, 2)],
        &[(F::StripWindows, 3), (F::Curtain, 3), (F::Checker, 1), (F::BrickTrim, 1)],
    ],
    civic_fin: &[(Brick, 4), (Stone, 4), (Clapboard, 1)],
    civic_roofs: &[(Gable, 3), (Hip, 2), (Dome, 2), (Flat, 2), (Pyramid, 1)],
    industry_fin: &[(Brick, 5), (Corrugated, 4), (Concrete, 2)],
    open_home: &[(O::Sash, 6), (O::Bay, 2), (O::Casement, 1)],
    open_block: &[(O::Sash, 4), (O::StorefrontArcade, 3), (O::Ribbon, 2), (O::Bay, 1)],
    orn_home: &[(Or::None, 3), (Or::Portico, 2), (Or::Turret, 1), (Or::Pergola, 1)],
    orn_block: &[(Or::Cornice, 6), (Or::None, 2), (Or::Quoins, 1)],
    orn_civic: &[(Or::Portico, 4), (Or::Cornice, 3), (Or::Turret, 1)],
    paints: &[
        (Clapboard, &[0, 1, 2, 3, 4, 5, 10]),
        (Brick, &[0, 1, 3, 4, 2]),
        (Finish::Shingle, &[0, 1, 7, 6]),
        (Stone, &[0, 1, 2]),
    ],
    tints: &[(RoofMat::Shingle, &[0, 1, 2, 3, 6]), (RoofMat::Metal, &[4, 5, 8]), (RoofMat::Slate, &[0, 1])],
    tower: [
        TowerRow {
            bases: &[(Base::ShopFront, 3), (Base::StonePlinth, 2), (Base::Colonnade, 1)],
            massings: &[(M::WeddingCake, 4), (M::OneStep, 3), (M::None, 2)],
            facades: &[(F::PunchedStone, 4), (F::BrickTrim, 3), (F::Terracotta, 2)],
            materials: &[(Mt::BuffBrick, 4), (Mt::Limestone, 4), (Mt::RedBrick, 2), (Mt::Brownstone, 2)],
            tops: &[(Tp::DecoSpire, 3), (Tp::Ziggurat, 3), (Tp::WaterTank, 3), (Tp::PyramidCap, 1), (Tp::FlatPlant, 1)],
        },
        TowerRow {
            bases: &[(Base::GlassLobby, 3), (Base::RaisedPlaza, 2), (Base::ShopFront, 2), (Base::Parking, 1)],
            massings: &[(M::None, 4), (M::OneStep, 2), (M::Tapering, 2), (M::Staggered, 1)],
            facades: &[(F::Curtain, 6), (F::VerticalFins, 2), (F::StripWindows, 2), (F::Diagrid, 1)],
            materials: &[(Mt::GlassBlue, 5), (Mt::GlassGreen, 3), (Mt::GlassBronze, 2), (Mt::SilverSteel, 2), (Mt::BlackGranite, 1)],
            tops: &[(Tp::FlatPlant, 3), (Tp::Lantern, 2), (Tp::NeedleMast, 2), (Tp::CrownRing, 1), (Tp::Helipad, 1), (Tp::PyramidCap, 1)],
        },
    ],
    /// The ground floor this region builds at the pavement.
    base: &[(Base::None, 3), (Base::ShopFront, 3), (Base::StonePlinth, 1)],
    house_storeys: (1, 2),
    shutters: (60, &[0x1E2A22, 0x2B3A55, 0x5A2A2A, 0x2E4A34, 0x3A3A3E]),
};

/// Nordic / timber: log and board in Falu red, ochre and white under steep dark
/// gables; stucco and copper in the city; pale panel and timber in the
/// metropolis.
static NORDIC: SetDef = SetDef {
    vern: Vern {
        roofs: &[(Gable, 7), (GableCross, 2), (Saltbox, 1), (HalfHip, 1), (AFrame, 1)],
        mats: &[(RoofMat::Metal, 4), (RoofMat::Slate, 3), (RoofMat::Tile, 2), (RoofMat::Shingle, 1)],
        pitch: (78, 104),
        eaves: 6,
        porch: &[(0, 4), (1, 3), (2, 2)],
        fence: &[(0, 4), (3, 2), (2, 1)],
        garden: &[(0, 4), (1, 2), (2, 2)],
        stilts: 0,
        courtyard: 0,
    },
    home_fin: [
        &[(Log, 6), (Clapboard, 1)],
        &[(Clapboard, 5), (Log, 3)],
        &[(Clapboard, 6), (Stucco, 2), (Log, 1)],
        &[(Clapboard, 4), (Stucco, 3), (Brick, 2)],
        &[(Clapboard, 3), (Panel, 3), (Stucco, 2), (Brick, 1)],
    ],
    block_fin: [
        &[(Clapboard, 4), (Log, 3)],
        &[(Clapboard, 4), (Stucco, 2)],
        &[(Stucco, 4), (Clapboard, 3), (Brick, 2)],
        &[(Stucco, 5), (Brick, 3), (Stone, 2)],
        &[(Panel, 4), (Brick, 2), (Glass, 2), (Clapboard, 1)],
    ],
    block_roofs: [
        &[(Gable, 6), (HalfHip, 2), (Mansard, 1)],
        &[(Gable, 3), (Mansard, 3), (Hip, 2), (Flat, 2)],
        &[(Flat, 4), (Gable, 3), (Shed, 2)],
    ],
    block_mats: [
        &[(Mt::RedBrick, 3), (Mt::BuffBrick, 3), (Mt::WhitePanel, 2)],
        &[(Mt::BuffBrick, 3), (Mt::Sandstone, 3), (Mt::RedBrick, 3), (Mt::Copper, 2)],
        &[(Mt::WhitePanel, 4), (Mt::GlassGrey, 3), (Mt::Copper, 2), (Mt::RedBrick, 1)],
    ],
    block_fac: [
        &[(F::BrickTrim, 4), (F::PunchedStone, 2)],
        &[(F::PunchedStone, 4), (F::BrickTrim, 3), (F::Balconies, 2)],
        &[(F::Balconies, 3), (F::VerticalFins, 2), (F::Checker, 2), (F::Curtain, 1)],
    ],
    civic_fin: &[(Brick, 4), (Stucco, 3), (Stone, 2)],
    civic_roofs: &[(Gable, 4), (Pyramid, 2), (Hip, 2), (Mansard, 1)],
    industry_fin: &[(Brick, 4), (Corrugated, 3), (Clapboard, 2)],
    open_home: &[(O::Casement, 6), (O::Sash, 2)],
    open_block: &[(O::Casement, 4), (O::Sash, 3), (O::FrenchBalcony, 2)],
    orn_home: &[(Or::None, 4), (Or::Portico, 1), (Or::Balconies, 1)],
    orn_block: &[(Or::Cornice, 3), (Or::None, 3), (Or::Balconies, 2)],
    orn_civic: &[(Or::Turret, 3), (Or::Portico, 2), (Or::Cornice, 2)],
    paints: &[
        (Clapboard, &[5, 5, 0, 4, 13, 1, 10]),
        (Log, &[4, 2, 0]),
        (Stucco, &[2, 7, 13, 1, 0]),
        (Brick, &[0, 3, 8]),
    ],
    tints: &[(RoofMat::Metal, &[8, 4, 0]), (RoofMat::Slate, &[1, 6]), (RoofMat::Tile, &[3, 6]), (RoofMat::Shingle, &[3, 2])],
    tower: [
        TowerRow {
            bases: &[(Base::StonePlinth, 3), (Base::ShopFront, 2)],
            massings: &[(M::None, 3), (M::OneStep, 2)],
            facades: &[(F::PunchedStone, 4), (F::BrickTrim, 3)],
            materials: &[(Mt::RedBrick, 3), (Mt::BuffBrick, 3), (Mt::Copper, 2)],
            tops: &[(Tp::PyramidCap, 3), (Tp::Lantern, 2), (Tp::FlatPlant, 2)],
        },
        TowerRow {
            bases: &[(Base::GlassLobby, 2), (Base::ShopFront, 2), (Base::None, 1)],
            massings: &[(M::None, 3), (M::Staggered, 2), (M::Tapering, 1)],
            facades: &[(F::VerticalFins, 3), (F::Checker, 2), (F::Curtain, 2), (F::Balconies, 2)],
            materials: &[(Mt::WhitePanel, 3), (Mt::GlassGrey, 3), (Mt::Copper, 2), (Mt::SilverSteel, 1)],
            tops: &[(Tp::FlatPlant, 2), (Tp::RoofGarden, 2), (Tp::PyramidCap, 2), (Tp::SlopedGlass, 1)],
        },
    ],
    /// The ground floor this region builds at the pavement.
    base: &[(Base::None, 4), (Base::StonePlinth, 2), (Base::ShopFront, 1)],
    house_storeys: (1, 2),
    shutters: (20, &[0xEDEBE4, 0x2E4A3A]),
};

/// Mediterranean whitewash: lime-white rubble and render under low terracotta
/// hips or flat terraces, stucco palazzi in town, 1960s white concrete resorts,
/// then glass with screens.
static MEDITERRANEAN: SetDef = SetDef {
    vern: Vern {
        roofs: &[(Flat, 6), (Hip, 5), (Gable, 1), (Pyramid, 1), (Dome, 1)],
        mats: &[(RoofMat::Tile, 8), (RoofMat::Membrane, 1)],
        pitch: (20, 32),
        eaves: 3,
        porch: &[(0, 5), (1, 2), (2, 2)],
        fence: &[(1, 6), (0, 2)],
        garden: &[(5, 3), (1, 3), (3, 2), (4, 1)],
        stilts: 0,
        courtyard: 12,
    },
    home_fin: [
        &[(Stucco, 6), (Stone, 3)],
        &[(Stucco, 8), (Stone, 2)],
        &[(Stucco, 7), (Stone, 2)],
        &[(Stucco, 6), (Stone, 2), (Concrete, 1)],
        &[(Stucco, 5), (Concrete, 2), (Panel, 2)],
    ],
    block_fin: [
        &[(Stone, 5), (Stucco, 3)],
        &[(Stucco, 5), (Stone, 3)],
        &[(Stucco, 6), (Stone, 3)],
        &[(Stucco, 5), (Stone, 3), (Concrete, 2)],
        &[(Concrete, 3), (Panel, 3), (Stucco, 2), (Glass, 2)],
    ],
    block_roofs: [
        &[(Hip, 5), (Flat, 5)],
        &[(Flat, 5), (Hip, 4), (Dome, 1)],
        &[(Flat, 7), (Butterfly, 1)],
    ],
    block_mats: [
        &[(Mt::Sandstone, 5), (Mt::Limestone, 4)],
        &[(Mt::Limestone, 4), (Mt::Sandstone, 4), (Mt::WhitePanel, 2)],
        &[(Mt::WhitePanel, 4), (Mt::Concrete, 2), (Mt::GlassBlue, 2), (Mt::Limestone, 2)],
    ],
    block_fac: [
        &[(F::PunchedStone, 5), (F::Balconies, 3)],
        &[(F::Balconies, 5), (F::PunchedStone, 3), (F::Louvres, 1)],
        &[(F::Balconies, 4), (F::Louvres, 3), (F::StripWindows, 2), (F::Curtain, 1)],
    ],
    civic_fin: &[(Stucco, 6), (Stone, 3)],
    civic_roofs: &[(Dome, 3), (Hip, 3), (Flat, 2), (Pyramid, 1)],
    industry_fin: &[(Stucco, 3), (Concrete, 3), (Corrugated, 2), (Brick, 1)],
    open_home: &[(O::Casement, 4), (O::FrenchBalcony, 4), (O::Arched, 2)],
    open_block: &[(O::FrenchBalcony, 6), (O::Arched, 2), (O::Casement, 2)],
    orn_home: &[(Or::Pergola, 4), (Or::None, 2), (Or::Balconies, 2)],
    orn_block: &[(Or::Balconies, 6), (Or::Cornice, 2), (Or::Pergola, 2)],
    orn_civic: &[(Or::Portico, 3), (Or::Cornice, 2), (Or::Turret, 2)],
    paints: &[
        (Stucco, &[0, 0, 0, 0, 1, 1, 2, 4, 13]),
        (Stone, &[4, 4, 0]),
        (Concrete, &[2, 4]),
        (Panel, &[0, 5]),
    ],
    tints: &[(RoofMat::Tile, &[0, 1, 5, 3]), (RoofMat::Membrane, &[2, 4])],
    tower: [
        TowerRow {
            bases: &[(Base::Colonnade, 3), (Base::ShopFront, 2)],
            massings: &[(M::None, 3), (M::OneStep, 2)],
            facades: &[(F::Balconies, 4), (F::PunchedStone, 3)],
            materials: &[(Mt::Limestone, 4), (Mt::Sandstone, 3), (Mt::WhitePanel, 2)],
            tops: &[(Tp::RoofGarden, 3), (Tp::FlatPlant, 2), (Tp::Lantern, 1)],
        },
        TowerRow {
            bases: &[(Base::ShopFront, 3), (Base::Colonnade, 1), (Base::GlassLobby, 1)],
            massings: &[(M::None, 3), (M::Staggered, 2), (M::SkyGarden, 2)],
            facades: &[(F::Balconies, 4), (F::Louvres, 3), (F::Curtain, 2)],
            materials: &[(Mt::WhitePanel, 4), (Mt::GlassBlue, 2), (Mt::Limestone, 2), (Mt::Concrete, 1)],
            tops: &[(Tp::RoofGarden, 4), (Tp::FlatPlant, 2), (Tp::Helipad, 1)],
        },
    ],
    /// The ground floor this region builds at the pavement.
    base: &[(Base::None, 2), (Base::Colonnade, 3), (Base::StonePlinth, 2), (Base::ShopFront, 1)],
    house_storeys: (1, 2),
    shutters: (85, &[0x3E7A4E, 0x2F6E8C, 0x3E7A4E, 0x4C8C9C, 0x6E8A3A]),
};

/// Adobe / Southwest and Spanish revival: earth walls and flat roofs behind
/// parapets, then stucco with red tile, Spanish-revival courts, mid-century,
/// then glass and limestone.
static ADOBE: SetDef = SetDef {
    vern: Vern {
        roofs: &[(Flat, 10), (Hip, 1), (Shed, 1)],
        mats: &[(RoofMat::Tile, 5), (RoofMat::Membrane, 3)],
        pitch: (18, 32),
        eaves: 2,
        porch: &[(2, 4), (0, 3), (1, 1)],
        fence: &[(1, 6), (0, 2)],
        garden: &[(3, 6), (5, 2), (4, 1)],
        stilts: 0,
        courtyard: 30,
    },
    home_fin: [
        &[(Adobe, 8)],
        &[(Adobe, 7), (Stucco, 1)],
        &[(Adobe, 5), (Stucco, 4)],
        &[(Stucco, 6), (Adobe, 3)],
        &[(Stucco, 5), (Adobe, 2), (Panel, 1), (Concrete, 1)],
    ],
    block_fin: [
        &[(Adobe, 7)],
        &[(Adobe, 5), (Stucco, 2)],
        &[(Stucco, 5), (Adobe, 3), (Brick, 1)],
        &[(Stucco, 5), (Stone, 2), (Adobe, 2)],
        &[(Concrete, 2), (Stucco, 3), (Glass, 3), (Panel, 2)],
    ],
    block_roofs: [
        &[(Flat, 8), (Hip, 1)],
        &[(Flat, 5), (Hip, 3)],
        &[(Flat, 8)],
    ],
    block_mats: [
        &[(Mt::Sandstone, 6), (Mt::Limestone, 2)],
        &[(Mt::Sandstone, 4), (Mt::Limestone, 3), (Mt::BuffBrick, 1)],
        &[(Mt::Sandstone, 3), (Mt::GlassBronze, 3), (Mt::Champagne, 2), (Mt::Concrete, 1)],
    ],
    block_fac: [
        &[(F::PunchedStone, 6)],
        &[(F::PunchedStone, 4), (F::Terracotta, 2), (F::Balconies, 2)],
        &[(F::Louvres, 3), (F::PunchedStone, 2), (F::Curtain, 2), (F::Perforated, 1)],
    ],
    civic_fin: &[(Adobe, 4), (Stucco, 4), (Stone, 1)],
    civic_roofs: &[(Flat, 4), (Hip, 2), (Dome, 2), (Pyramid, 1)],
    industry_fin: &[(Corrugated, 4), (Stucco, 2), (Concrete, 2)],
    open_home: &[(O::Casement, 5), (O::Arched, 3)],
    open_block: &[(O::Casement, 3), (O::Arched, 4), (O::StorefrontArcade, 2)],
    orn_home: &[(Or::Pergola, 5), (Or::None, 3), (Or::Portico, 1)],
    orn_block: &[(Or::Pergola, 3), (Or::Cornice, 2), (Or::Balconies, 2), (Or::None, 2)],
    orn_civic: &[(Or::Portico, 3), (Or::Turret, 3), (Or::Pergola, 2)],
    paints: &[
        (Adobe, &[0, 1, 2, 4, 5, 6]),
        (Stucco, &[1, 0, 2, 3, 13]),
        (Stone, &[2, 5]),
    ],
    tints: &[(RoofMat::Tile, &[0, 1, 3]), (RoofMat::Membrane, &[4, 1])],
    tower: [
        TowerRow {
            bases: &[(Base::Colonnade, 2), (Base::ShopFront, 2), (Base::StonePlinth, 2)],
            massings: &[(M::WeddingCake, 3), (M::OneStep, 2), (M::None, 2)],
            facades: &[(F::PunchedStone, 4), (F::Terracotta, 3)],
            materials: &[(Mt::Sandstone, 4), (Mt::Limestone, 3), (Mt::BuffBrick, 2)],
            tops: &[(Tp::Ziggurat, 3), (Tp::PyramidCap, 3), (Tp::FlatPlant, 1)],
        },
        TowerRow {
            bases: &[(Base::RaisedPlaza, 2), (Base::GlassLobby, 2), (Base::ShopFront, 2)],
            massings: &[(M::None, 3), (M::OneStep, 2), (M::Tapering, 1)],
            facades: &[(F::Curtain, 3), (F::Louvres, 3), (F::VerticalFins, 2), (F::Perforated, 1)],
            materials: &[(Mt::GlassBronze, 4), (Mt::Sandstone, 3), (Mt::Champagne, 2), (Mt::GlassBlue, 1)],
            tops: &[(Tp::FlatPlant, 3), (Tp::PyramidCap, 2), (Tp::RoofGarden, 1)],
        },
    ],
    /// The ground floor this region builds at the pavement.
    base: &[(Base::None, 4), (Base::StonePlinth, 3), (Base::ShopFront, 1)],
    house_storeys: (1, 1),
    shutters: (10, &[0x3A6E8C, 0x5A3A26]),
};

/// Middle Eastern: mud brick and cream render around courtyards, flat roof
/// terraces, arches and domes; screened concrete in the city; glass with
/// lattice screens and needle tops in the metropolis.
static MIDEAST: SetDef = SetDef {
    vern: Vern {
        roofs: &[(Flat, 9), (Dome, 2)],
        mats: &[(RoofMat::Membrane, 6), (RoofMat::Tile, 1)],
        pitch: (18, 30),
        eaves: 1,
        porch: &[(0, 6), (1, 2)],
        fence: &[(1, 8)],
        garden: &[(5, 5), (3, 3), (4, 1)],
        stilts: 0,
        courtyard: 40,
    },
    home_fin: [
        &[(Adobe, 7), (Stone, 1)],
        &[(Adobe, 5), (Stucco, 3), (Stone, 1)],
        &[(Stucco, 5), (Adobe, 3), (Stone, 2)],
        &[(Stucco, 6), (Stone, 2), (Concrete, 1)],
        &[(Stucco, 5), (Concrete, 2), (Panel, 2)],
    ],
    block_fin: [
        &[(Adobe, 5), (Stone, 3)],
        &[(Stucco, 4), (Stone, 3), (Adobe, 2)],
        &[(Stucco, 5), (Stone, 4)],
        &[(Stucco, 4), (Stone, 3), (Concrete, 3)],
        &[(Panel, 3), (Glass, 3), (Stucco, 2), (Concrete, 1)],
    ],
    block_roofs: [&[(Flat, 8), (Dome, 1)], &[(Flat, 8), (Dome, 1)], &[(Flat, 9)]],
    block_mats: [
        &[(Mt::Sandstone, 6), (Mt::Limestone, 3)],
        &[(Mt::Sandstone, 4), (Mt::Limestone, 4), (Mt::Concrete, 2)],
        &[(Mt::Champagne, 3), (Mt::Sandstone, 3), (Mt::GlassBronze, 2), (Mt::WhitePanel, 2)],
    ],
    block_fac: [
        &[(F::PunchedStone, 6), (F::Perforated, 1)],
        &[(F::PunchedStone, 3), (F::Perforated, 3), (F::Balconies, 2)],
        &[(F::Perforated, 4), (F::Louvres, 3), (F::Curtain, 2)],
    ],
    civic_fin: &[(Stone, 5), (Stucco, 4)],
    civic_roofs: &[(Dome, 7), (Flat, 3)],
    industry_fin: &[(Concrete, 4), (Corrugated, 3), (Stucco, 2)],
    open_home: &[(O::Arched, 6), (O::Casement, 3)],
    open_block: &[(O::Arched, 5), (O::Casement, 3), (O::StorefrontArcade, 2)],
    orn_home: &[(Or::None, 4), (Or::Pergola, 2), (Or::Turret, 1)],
    orn_block: &[(Or::Cornice, 3), (Or::Balconies, 2), (Or::None, 2), (Or::Turret, 1)],
    orn_civic: &[(Or::Turret, 4), (Or::Portico, 3), (Or::Cornice, 1)],
    paints: &[
        (Adobe, &[0, 3, 5, 1]),
        (Stucco, &[1, 0, 2, 13]),
        (Stone, &[2, 0, 4]),
        (Concrete, &[2, 4]),
    ],
    tints: &[(RoofMat::Membrane, &[4, 1, 2]), (RoofMat::Tile, &[2, 4])],
    tower: [
        TowerRow {
            bases: &[(Base::Colonnade, 3), (Base::StonePlinth, 2)],
            massings: &[(M::None, 3), (M::OneStep, 2)],
            facades: &[(F::Perforated, 4), (F::PunchedStone, 3)],
            materials: &[(Mt::Sandstone, 4), (Mt::Limestone, 3), (Mt::Concrete, 1)],
            tops: &[(Tp::FlatPlant, 2), (Tp::Lantern, 2), (Tp::PyramidCap, 1)],
        },
        TowerRow {
            bases: &[(Base::RaisedPlaza, 3), (Base::GlassLobby, 3), (Base::MallScreen, 1)],
            massings: &[(M::Tapering, 4), (M::None, 2), (M::SkyGarden, 1), (M::Staggered, 1)],
            facades: &[(F::Curtain, 4), (F::Perforated, 3), (F::Louvres, 2), (F::Diagrid, 1)],
            materials: &[(Mt::GlassBlue, 3), (Mt::Champagne, 3), (Mt::GlassBronze, 2), (Mt::SilverSteel, 2)],
            tops: &[(Tp::NeedleMast, 4), (Tp::SlopedGlass, 2), (Tp::CrownRing, 2), (Tp::Helipad, 1), (Tp::Lantern, 1)],
        },
    ],
    /// The ground floor this region builds at the pavement.
    base: &[(Base::None, 2), (Base::Colonnade, 5), (Base::StonePlinth, 1)],
    house_storeys: (1, 2),
    shutters: (45, &[0x6A4A2E, 0x3E5A6E, 0xD8D0C0]),
};

/// East Asian: plaster between dark timber under charcoal tile hips, narrow
/// shophouses with signs, tiled concrete and slab blocks in the city, dense
/// signed towers in the metropolis.
static EASTASIA: SetDef = SetDef {
    vern: Vern {
        roofs: &[(Hip, 6), (Gable, 3), (HalfHip, 3), (GableCross, 1)],
        mats: &[(RoofMat::Tile, 7), (RoofMat::Metal, 2)],
        pitch: (40, 62),
        eaves: 13,
        porch: &[(1, 3), (0, 3), (3, 2)],
        fence: &[(1, 5), (2, 3), (0, 1)],
        garden: &[(3, 3), (1, 3), (5, 2)],
        stilts: 0,
        courtyard: 6,
    },
    home_fin: [
        &[(Timber, 7), (Clapboard, 1)],
        &[(Timber, 6), (Stucco, 2)],
        &[(Timber, 4), (Stucco, 3), (Panel, 1)],
        &[(Stucco, 3), (Panel, 3), (Timber, 2), (Brick, 1)],
        &[(Panel, 5), (Stucco, 2), (Concrete, 1)],
    ],
    block_fin: [
        &[(Timber, 6), (Stucco, 1)],
        &[(Timber, 4), (Stucco, 3)],
        &[(Stucco, 3), (Panel, 3), (Brick, 2), (Timber, 1)],
        &[(Panel, 4), (Concrete, 3), (Brick, 2)],
        &[(Panel, 4), (Glass, 3), (Concrete, 2)],
    ],
    block_roofs: [
        &[(Hip, 5), (Gable, 3), (Flat, 1)],
        &[(Flat, 6), (Hip, 2)],
        &[(Flat, 9)],
    ],
    block_mats: [
        &[(Mt::WhitePanel, 4), (Mt::Concrete, 2), (Mt::BuffBrick, 2)],
        &[(Mt::Concrete, 3), (Mt::WhitePanel, 4), (Mt::BuffBrick, 2)],
        &[(Mt::WhitePanel, 4), (Mt::GlassGrey, 3), (Mt::SilverSteel, 2), (Mt::Concrete, 1)],
    ],
    block_fac: [
        &[(F::Checker, 3), (F::StripWindows, 3), (F::PunchedStone, 2)],
        &[(F::StripWindows, 4), (F::Balconies, 3), (F::Checker, 2)],
        &[(F::Checker, 3), (F::StripWindows, 3), (F::Louvres, 2), (F::Balconies, 2)],
    ],
    civic_fin: &[(Timber, 3), (Stucco, 3), (Stone, 2)],
    civic_roofs: &[(Hip, 6), (HalfHip, 2), (Pyramid, 2)],
    industry_fin: &[(Corrugated, 4), (Panel, 3), (Concrete, 2)],
    open_home: &[(O::Casement, 4), (O::Ribbon, 3), (O::Sash, 1)],
    open_block: &[(O::Ribbon, 5), (O::StorefrontArcade, 3), (O::Casement, 2)],
    orn_home: &[(Or::None, 4), (Or::Pergola, 2)],
    orn_block: &[(Or::None, 4), (Or::Balconies, 3), (Or::Cornice, 1)],
    orn_civic: &[(Or::Turret, 3), (Or::Portico, 2), (Or::Cornice, 1)],
    paints: &[
        (Timber, &[2, 0, 1]),
        (Stucco, &[0, 1, 12]),
        (Panel, &[0, 4, 1, 10, 5]),
        (Concrete, &[1, 0, 3]),
    ],
    tints: &[(RoofMat::Tile, &[6, 6, 4, 7]), (RoofMat::Metal, &[8, 6, 7])],
    tower: [
        TowerRow {
            bases: &[(Base::ShopFront, 4), (Base::StonePlinth, 1)],
            massings: &[(M::None, 4), (M::OneStep, 2)],
            facades: &[(F::StripWindows, 3), (F::Checker, 3), (F::PunchedStone, 2)],
            materials: &[(Mt::Concrete, 3), (Mt::WhitePanel, 3), (Mt::BuffBrick, 2)],
            tops: &[(Tp::LightBox, 4), (Tp::AntennaCluster, 2), (Tp::WaterTank, 2), (Tp::FlatPlant, 1)],
        },
        TowerRow {
            bases: &[(Base::ShopFront, 3), (Base::MallScreen, 3), (Base::GlassLobby, 2)],
            massings: &[(M::None, 4), (M::Staggered, 2), (M::Tapering, 2)],
            facades: &[(F::Checker, 3), (F::Curtain, 3), (F::StripWindows, 2), (F::Louvres, 2)],
            materials: &[(Mt::WhitePanel, 3), (Mt::GlassGrey, 3), (Mt::SilverSteel, 2), (Mt::GlassBlue, 2)],
            tops: &[(Tp::LightBox, 4), (Tp::AntennaCluster, 2), (Tp::Helipad, 1), (Tp::NeedleMast, 1), (Tp::FlatPlant, 1)],
        },
    ],
    /// The ground floor this region builds at the pavement.
    base: &[(Base::None, 3), (Base::ShopFront, 4), (Base::Colonnade, 1)],
    house_storeys: (2, 2),
    shutters: (10, &[0x3A2A22, 0x5A3A2A]),
};

/// Tropical / stilt: raised board houses under wide hips and tin, verandas;
/// pastel render and galleries in town; Deco and modernist screens in the
/// city; white balconied towers and roof gardens in the metropolis.
static TROPICAL: SetDef = SetDef {
    vern: Vern {
        roofs: &[(Hip, 6), (Gable, 3), (HalfHip, 2), (Shed, 1)],
        mats: &[(RoofMat::Metal, 5), (RoofMat::Thatch, 2), (RoofMat::Tile, 3)],
        pitch: (34, 56),
        eaves: 13,
        porch: &[(3, 6), (2, 3), (0, 1)],
        fence: &[(0, 4), (2, 3), (3, 1)],
        garden: &[(1, 6), (0, 3), (2, 1)],
        stilts: 24,
        courtyard: 2,
    },
    home_fin: [
        &[(Timber, 4), (Clapboard, 4)],
        &[(Clapboard, 6), (Timber, 2)],
        &[(Clapboard, 4), (Stucco, 4)],
        &[(Stucco, 6), (Clapboard, 2)],
        &[(Stucco, 5), (Panel, 2), (Concrete, 1)],
    ],
    block_fin: [
        &[(Clapboard, 4), (Timber, 2)],
        &[(Clapboard, 3), (Stucco, 3)],
        &[(Stucco, 6), (Clapboard, 2)],
        &[(Stucco, 6), (Concrete, 2)],
        &[(Panel, 3), (Stucco, 3), (Glass, 2), (Concrete, 1)],
    ],
    block_roofs: [
        &[(Hip, 5), (Gable, 2), (Flat, 2)],
        &[(Flat, 6), (Hip, 2)],
        &[(Flat, 7), (Butterfly, 1)],
    ],
    block_mats: [
        &[(Mt::WhitePanel, 4), (Mt::Sandstone, 2)],
        &[(Mt::WhitePanel, 4), (Mt::Sandstone, 2), (Mt::Limestone, 2)],
        &[(Mt::WhitePanel, 4), (Mt::GlassBlue, 2), (Mt::GlassGreen, 2), (Mt::Concrete, 1)],
    ],
    block_fac: [
        &[(F::Balconies, 4), (F::PunchedStone, 2)],
        &[(F::Balconies, 4), (F::StripWindows, 3), (F::Louvres, 2)],
        &[(F::Balconies, 4), (F::Louvres, 3), (F::Curtain, 2)],
    ],
    civic_fin: &[(Stucco, 5), (Clapboard, 2), (Stone, 1)],
    civic_roofs: &[(Hip, 5), (Dome, 2), (Gable, 2)],
    industry_fin: &[(Corrugated, 6), (Concrete, 2)],
    open_home: &[(O::Casement, 4), (O::FrenchBalcony, 3), (O::Sash, 2)],
    open_block: &[(O::FrenchBalcony, 4), (O::Ribbon, 3), (O::Casement, 2)],
    orn_home: &[(Or::Balconies, 3), (Or::Pergola, 3), (Or::None, 2)],
    orn_block: &[(Or::Balconies, 6), (Or::Cornice, 2), (Or::Pergola, 1)],
    orn_civic: &[(Or::Portico, 4), (Or::Cornice, 2)],
    paints: &[
        (Clapboard, &[0, 6, 8, 4, 7, 9, 12]),
        (Stucco, &[5, 6, 4, 9, 11, 7, 10, 0]),
        (Timber, &[3, 1, 0]),
        (Panel, &[0, 2, 10]),
    ],
    tints: &[(RoofMat::Metal, &[4, 5, 6, 9, 7]), (RoofMat::Tile, &[0, 4]), (RoofMat::Thatch, &[0, 1, 2])],
    tower: [
        TowerRow {
            bases: &[(Base::ShopFront, 3), (Base::Colonnade, 2)],
            massings: &[(M::OneStep, 3), (M::None, 2), (M::WeddingCake, 1)],
            facades: &[(F::StripWindows, 3), (F::Balconies, 3), (F::Louvres, 2)],
            materials: &[(Mt::WhitePanel, 4), (Mt::Limestone, 2), (Mt::Sandstone, 2)],
            tops: &[(Tp::Ziggurat, 2), (Tp::DecoSpire, 2), (Tp::RoofGarden, 2), (Tp::FlatPlant, 1)],
        },
        TowerRow {
            bases: &[(Base::ShopFront, 2), (Base::RaisedPlaza, 2), (Base::GlassLobby, 2)],
            massings: &[(M::SkyGarden, 3), (M::None, 3), (M::Staggered, 2)],
            facades: &[(F::Balconies, 4), (F::Curtain, 3), (F::Louvres, 2)],
            materials: &[(Mt::WhitePanel, 3), (Mt::GlassGreen, 3), (Mt::GlassBlue, 3)],
            tops: &[(Tp::RoofGarden, 4), (Tp::FlatPlant, 2), (Tp::Helipad, 1), (Tp::Lantern, 1)],
        },
    ],
    /// The ground floor this region builds at the pavement.
    base: &[(Base::None, 3), (Base::Colonnade, 3), (Base::ShopFront, 2)],
    house_storeys: (1, 2),
    shutters: (70, &[0x2F8C8C, 0x3E8A4E, 0xEDE6D6, 0x2A6A9C, 0xC85A3A]),
};

/// Alpine: a stone ground floor, timber above, wide low-pitched gables with
/// deep eaves and balconies; painted render towns; pale panel in the city.
static ALPINE: SetDef = SetDef {
    vern: Vern {
        roofs: &[(Gable, 8), (GableCross, 2), (HalfHip, 2)],
        mats: &[(RoofMat::Shingle, 4), (RoofMat::Slate, 3), (RoofMat::Metal, 2)],
        pitch: (50, 70),
        eaves: 15,
        porch: &[(3, 4), (2, 3), (0, 1)],
        fence: &[(2, 3), (0, 2), (3, 1)],
        garden: &[(1, 5), (0, 3), (2, 2)],
        stilts: 0,
        courtyard: 0,
    },
    home_fin: [
        &[(Log, 6), (Stone, 2)],
        &[(Timber, 4), (Log, 3), (Stone, 2)],
        &[(Timber, 4), (Stucco, 4), (Stone, 2)],
        &[(Stucco, 5), (Timber, 3), (Stone, 1)],
        &[(Stucco, 4), (Panel, 2), (Timber, 2)],
    ],
    block_fin: [
        &[(Stone, 4), (Log, 3)],
        &[(Stone, 3), (Timber, 3), (Stucco, 2)],
        &[(Stucco, 5), (Stone, 3), (Timber, 1)],
        &[(Stucco, 5), (Stone, 3)],
        &[(Stucco, 3), (Panel, 3), (Glass, 2)],
    ],
    block_roofs: [
        &[(Gable, 6), (HalfHip, 3), (Hip, 1)],
        &[(Gable, 4), (Hip, 3), (Mansard, 2), (Flat, 1)],
        &[(Flat, 4), (Gable, 4), (Shed, 1)],
    ],
    block_mats: [
        &[(Mt::Limestone, 4), (Mt::Sandstone, 3)],
        &[(Mt::Limestone, 4), (Mt::Sandstone, 3), (Mt::Copper, 1)],
        &[(Mt::WhitePanel, 3), (Mt::GlassGrey, 3), (Mt::Limestone, 2), (Mt::Copper, 1)],
    ],
    block_fac: [
        &[(F::PunchedStone, 5), (F::Balconies, 3)],
        &[(F::Balconies, 4), (F::PunchedStone, 4)],
        &[(F::Balconies, 3), (F::VerticalFins, 2), (F::Curtain, 2), (F::Checker, 1)],
    ],
    civic_fin: &[(Stucco, 4), (Stone, 4)],
    civic_roofs: &[(Gable, 3), (Hip, 3), (Pyramid, 2), (Dome, 1)],
    industry_fin: &[(Clapboard, 3), (Corrugated, 3), (Concrete, 2)],
    open_home: &[(O::Casement, 6), (O::FrenchBalcony, 2)],
    open_block: &[(O::Casement, 4), (O::FrenchBalcony, 3), (O::Arched, 1)],
    orn_home: &[(Or::Balconies, 6), (Or::None, 1)],
    orn_block: &[(Or::Balconies, 5), (Or::Cornice, 2), (Or::Turret, 1)],
    orn_civic: &[(Or::Turret, 4), (Or::Portico, 2)],
    paints: &[
        (Stucco, &[0, 1, 2, 4, 6, 7]),
        (Timber, &[0, 2, 3]),
        (Log, &[1, 2, 0]),
        (Stone, &[1, 3]),
    ],
    tints: &[(RoofMat::Shingle, &[1, 0, 5, 3]), (RoofMat::Slate, &[1, 6]), (RoofMat::Metal, &[8, 3])],
    tower: [
        TowerRow {
            bases: &[(Base::StonePlinth, 3), (Base::ShopFront, 2)],
            massings: &[(M::None, 3), (M::OneStep, 2)],
            facades: &[(F::PunchedStone, 4), (F::Balconies, 3)],
            materials: &[(Mt::Limestone, 4), (Mt::Sandstone, 2), (Mt::Copper, 1)],
            tops: &[(Tp::PyramidCap, 4), (Tp::Lantern, 2), (Tp::FlatPlant, 1)],
        },
        TowerRow {
            bases: &[(Base::GlassLobby, 2), (Base::ShopFront, 2)],
            massings: &[(M::None, 3), (M::Staggered, 2)],
            facades: &[(F::Balconies, 3), (F::VerticalFins, 3), (F::Curtain, 2)],
            materials: &[(Mt::WhitePanel, 3), (Mt::GlassGrey, 3), (Mt::Limestone, 2)],
            tops: &[(Tp::FlatPlant, 2), (Tp::PyramidCap, 2), (Tp::RoofGarden, 2)],
        },
    ],
    /// The ground floor this region builds at the pavement.
    base: &[(Base::None, 4), (Base::StonePlinth, 3)],
    house_storeys: (2, 2),
    shutters: (80, &[0x2E5A3C, 0x8A2E2E, 0x6A4A2E, 0xE8E2D2]),
};

/// Modern / planned: a new town of concrete slabs, white panel, screens,
/// pilotis and glass (a planned capital, an oil-boom downtown).
static MODERN: SetDef = SetDef {
    vern: Vern {
        roofs: &[(Flat, 6), (Butterfly, 2), (Shed, 3), (Gable, 1)],
        mats: &[(RoofMat::Membrane, 5), (RoofMat::Metal, 3)],
        pitch: (14, 30),
        eaves: 6,
        porch: &[(0, 5), (1, 3)],
        fence: &[(0, 6), (2, 2)],
        garden: &[(0, 4), (5, 3), (4, 2)],
        stilts: 4,
        courtyard: 4,
    },
    home_fin: [
        &[(Clapboard, 4), (Panel, 3)],
        &[(Panel, 4), (Clapboard, 3), (Concrete, 1)],
        &[(Panel, 4), (Concrete, 3), (Brick, 2)],
        &[(Panel, 4), (Concrete, 3), (Brick, 2), (Stucco, 1)],
        &[(Panel, 5), (Concrete, 2), (Glass, 2)],
    ],
    block_fin: [
        &[(Panel, 4), (Concrete, 3)],
        &[(Concrete, 4), (Panel, 4)],
        &[(Concrete, 5), (Panel, 4)],
        &[(Concrete, 5), (Panel, 4), (Glass, 2)],
        &[(Glass, 5), (Panel, 4), (Concrete, 2)],
    ],
    block_roofs: [&[(Flat, 6), (Shed, 2), (Butterfly, 2)], &[(Flat, 8), (Butterfly, 1)], &[(Flat, 9)]],
    block_mats: [
        &[(Mt::Concrete, 5), (Mt::WhitePanel, 4)],
        &[(Mt::Concrete, 5), (Mt::WhitePanel, 4), (Mt::GlassBlue, 1)],
        &[(Mt::GlassBlue, 3), (Mt::WhitePanel, 3), (Mt::SilverSteel, 2), (Mt::Concrete, 2)],
    ],
    block_fac: [
        &[(F::Brutalist, 4), (F::StripWindows, 4), (F::Louvres, 2)],
        &[(F::Brutalist, 4), (F::Louvres, 3), (F::StripWindows, 3)],
        &[(F::Curtain, 4), (F::Louvres, 2), (F::VerticalFins, 2), (F::Checker, 1)],
    ],
    civic_fin: &[(Concrete, 5), (Panel, 3)],
    civic_roofs: &[(Flat, 4), (Dome, 3), (Butterfly, 2)],
    industry_fin: &[(Concrete, 4), (Corrugated, 3), (Panel, 2)],
    open_home: &[(O::Ribbon, 6), (O::Casement, 2)],
    open_block: &[(O::Ribbon, 7), (O::Casement, 1)],
    orn_home: &[(Or::None, 4), (Or::Pergola, 2)],
    orn_block: &[(Or::None, 5), (Or::Balconies, 3)],
    orn_civic: &[(Or::None, 3), (Or::Portico, 3)],
    paints: &[(Panel, &[0, 4, 1, 5, 10]), (Concrete, &[0, 1, 2, 4])],
    tints: &[(RoofMat::Membrane, &[2, 1, 3]), (RoofMat::Metal, &[7, 8])],
    tower: [
        TowerRow {
            bases: &[(Base::RaisedPlaza, 3), (Base::None, 2), (Base::Parking, 1)],
            massings: &[(M::None, 6), (M::OneStep, 1)],
            facades: &[(F::Brutalist, 4), (F::Louvres, 3), (F::StripWindows, 3)],
            materials: &[(Mt::Concrete, 5), (Mt::WhitePanel, 3)],
            tops: &[(Tp::FlatPlant, 3), (Tp::Helipad, 1), (Tp::RoofGarden, 1)],
        },
        TowerRow {
            bases: &[(Base::GlassLobby, 3), (Base::RaisedPlaza, 3), (Base::Parking, 1)],
            massings: &[(M::None, 3), (M::Tapering, 2), (M::SkyGarden, 2), (M::Staggered, 1)],
            facades: &[(F::Curtain, 5), (F::Diagrid, 2), (F::Exoskeleton, 2), (F::VerticalFins, 2)],
            materials: &[(Mt::GlassBlue, 4), (Mt::GlassGreen, 2), (Mt::SilverSteel, 2), (Mt::GlassGrey, 2)],
            tops: &[(Tp::SlopedGlass, 2), (Tp::NeedleMast, 2), (Tp::Helipad, 2), (Tp::FlatPlant, 2), (Tp::CrownRing, 1)],
        },
    ],
    /// The ground floor this region builds at the pavement.
    base: &[(Base::None, 1), (Base::ShopFront, 2), (Base::GlassLobby, 3), (Base::MallScreen, 1), (Base::RaisedPlaza, 1)],
    house_storeys: (1, 2),
    shutters: (0, &[]),
};

// -----------------------------------------------------------------------------
// Parent cities (D191)
// -----------------------------------------------------------------------------

/// A parent city's manner over its set. Values cited in `notes/B230.md`.
pub(crate) fn flavour(p: Parent) -> Flavour {
    use Parent::*;
    match p {
        Parent::None => NONE,
        // 1920s-50s setback towers under the 1916 zoning envelope; brownstone rows.
        NewYork => Flavour {
            block_fin: &[(Brick, 3), (Stone, 2)],
            plans: &[(Plan::Row, 4), (Plan::Narrow, 2)],
            orn: &[(Or::Cornice, 4)],
            paints: &[(Brick, &[4, 4, 0, 2])],
            block_mat: &[(Mt::Brownstone, 4), (Mt::BuffBrick, 2)],
            tower_massing: &[(M::WeddingCake, 8), (M::OneStep, 3)],
            tower_top: &[(Tp::DecoSpire, 6), (Tp::Ziggurat, 3), (Tp::WaterTank, 4)],
            tower_mat: &[(Mt::Limestone, 3), (Mt::BuffBrick, 3), (Mt::Brownstone, 2)],
            ..NONE
        },
        // Red brick rows and bow fronts, mansard tops.
        Boston => Flavour {
            home_fin: &[(Brick, 6)],
            block_fin: &[(Brick, 6)],
            block_roofs: &[(Mansard, 4)],
            plans: &[(Plan::Row, 5)],
            open: &[(O::Bay, 6)],
            orn: &[(Or::Cornice, 2)],
            paints: &[(Brick, &[0, 0, 3, 4])],
            tints: &[(RoofMat::Slate, &[1, 0])],
            ..NONE
        },
        // Beaux-Arts civic halls, grain elevators, a Deco city hall.
        Buffalo => Flavour {
            block_fin: &[(Stone, 4), (Brick, 3)],
            orn: &[(Or::Portico, 4), (Or::Cornice, 3)],
            paints: &[(Stone, &[0, 1]), (Brick, &[2, 0])],
            tower_top: &[(Tp::Ziggurat, 5), (Tp::PyramidCap, 2)],
            tower_massing: &[(M::WeddingCake, 3)],
            tower_base: &[(Base::Colonnade, 4)],
            ..NONE
        },
        // The Chicago school: masonry piers, wide three-part windows, flat tops.
        Chicago => Flavour {
            block_fin: &[(Brick, 3), (Stone, 3)],
            block_roofs: &[(Flat, 5)],
            open: &[(O::Ribbon, 3)],
            orn: &[(Or::Cornice, 5)],
            tower_fac: &[(F::StripWindows, 5), (F::Terracotta, 3), (F::PunchedStone, 2)],
            tower_mat: &[(Mt::BuffBrick, 3), (Mt::Limestone, 3)],
            tower_top: &[(Tp::FlatPlant, 3), (Tp::Lantern, 2)],
            ..NONE
        },
        // Shotgun houses, Creole cottages, cast-iron galleries.
        NewOrleans => Flavour {
            home_fin: &[(Clapboard, 6)],
            block_fin: &[(Brick, 3), (Stucco, 3)],
            plans: &[(Plan::Narrow, 8), (Plan::Row, 3)],
            orn: &[(Or::Balconies, 7)],
            porch: &[(2, 4), (3, 3)],
            paints: &[(Clapboard, &[1, 3, 4, 6, 7, 8, 9, 12]), (Stucco, &[4, 2, 9, 6])],
            ..NONE
        },
        // Deco pastels with eyebrows, then white balconied towers.
        Miami => Flavour {
            home_fin: &[(Stucco, 6)],
            block_fin: &[(Stucco, 6)],
            block_roofs: &[(Flat, 8)],
            orn: &[(Or::Cornice, 4)],
            open: &[(O::Ribbon, 3)],
            paints: &[(Stucco, &[4, 5, 6, 10, 11, 0])],
            tower_fac: &[(F::Balconies, 5)],
            tower_mat: &[(Mt::WhitePanel, 4)],
            tower_top: &[(Tp::Ziggurat, 3)],
            ..NONE
        },
        // Spanish revival courts and mid-century low roofs.
        LosAngeles => Flavour {
            home_fin: &[(Stucco, 6)],
            home_roofs: &[(Hip, 3), (Butterfly, 3), (Flat, 2)],
            plans: &[(Plan::Courtyard, 3), (Plan::L, 3), (Plan::Wing, 2)],
            orn: &[(Or::Pergola, 3)],
            open: &[(O::Arched, 3), (O::Ribbon, 2)],
            paints: &[(Stucco, &[0, 1, 2, 13])],
            tints: &[(RoofMat::Tile, &[1, 0])],
            tower_fac: &[(F::Curtain, 3)],
            ..NONE
        },
        SanDiego => Flavour {
            home_fin: &[(Stucco, 6)],
            home_roofs: &[(Hip, 4)],
            plans: &[(Plan::Courtyard, 4)],
            open: &[(O::Arched, 5)],
            orn: &[(Or::Turret, 2), (Or::Pergola, 2)],
            paints: &[(Stucco, &[0, 1])],
            tints: &[(RoofMat::Tile, &[1, 0])],
            ..NONE
        },
        // Glass downtown, ranch houses on wide lots.
        Houston => Flavour {
            home_fin: &[(Brick, 4)],
            home_roofs: &[(Hip, 5)],
            plans: &[(Plan::Wing, 4), (Plan::L, 3)],
            tower_fac: &[(F::Curtain, 5)],
            tower_mat: &[(Mt::GlassBlue, 3), (Mt::BlackGranite, 2)],
            tower_top: &[(Tp::PyramidCap, 3), (Tp::FlatPlant, 2)],
            tower_base: &[(Base::Parking, 3)],
            ..NONE
        },
        Dallas => Flavour {
            home_fin: &[(Brick, 4)],
            home_roofs: &[(Hip, 4)],
            plans: &[(Plan::Wing, 3)],
            tower_mat: &[(Mt::GlassGreen, 4), (Mt::GlassBlue, 2)],
            tower_top: &[(Tp::CrownRing, 4), (Tp::Lantern, 2)],
            ..NONE
        },
        // Limestone homes and a glass downtown.
        Austin => Flavour {
            home_fin: &[(Stone, 6)],
            block_fin: &[(Stone, 4)],
            paints: &[(Stone, &[0, 4, 2])],
            home_roofs: &[(Hip, 3)],
            tints: &[(RoofMat::Metal, &[7])],
            tower_fac: &[(F::Curtain, 4)],
            ..NONE
        },
        // Craftsman bungalows, shingle, then grey glass.
        Seattle => Flavour {
            home_fin: &[(Finish::Shingle, 4), (Clapboard, 3)],
            porch: &[(2, 5)],
            home_roofs: &[(Gable, 4)],
            paints: &[(Clapboard, &[2, 3, 11, 10]), (Finish::Shingle, &[1, 5, 6])],
            tower_mat: &[(Mt::GlassGrey, 4)],
            ..NONE
        },
        // Painted Victorians with bay windows on narrow lots.
        SanFrancisco => Flavour {
            home_fin: &[(Clapboard, 7)],
            block_fin: &[(Clapboard, 3)],
            plans: &[(Plan::Narrow, 6), (Plan::Row, 4)],
            open: &[(O::Bay, 8)],
            orn: &[(Or::Cornice, 3), (Or::Turret, 2)],
            paints: &[(Clapboard, &[1, 3, 4, 6, 7, 8, 12, 13])],
            ..NONE
        },
        // Terraces of stock brick and white stucco, sash windows.
        London => Flavour {
            home_fin: &[(Brick, 5), (Stucco, 2)],
            block_fin: &[(Brick, 4)],
            plans: &[(Plan::Row, 6)],
            open: &[(O::Sash, 6), (O::Bay, 2)],
            paints: &[(Brick, &[2, 2, 3, 0]), (Stucco, &[0, 1])],
            tints: &[(RoofMat::Slate, &[0, 1])],
            ..NONE
        },
        // Haussmann: cream stone, iron balconies, zinc mansards (6-7 storeys).
        Paris => Flavour {
            block_fin: &[(Stone, 7)],
            block_roofs: &[(Mansard, 8)],
            open: &[(O::FrenchBalcony, 7)],
            orn: &[(Or::Balconies, 4), (Or::Cornice, 4)],
            paints: &[(Stone, &[0, 0, 4])],
            tints: &[(RoofMat::Slate, &[4, 0]), (RoofMat::Metal, &[7])],
            block_mat: &[(Mt::Limestone, 6)],
            tower_mat: &[(Mt::Limestone, 3)],
            ..NONE
        },
        // Narrow brick canal houses with step and neck gables.
        Amsterdam => Flavour {
            home_fin: &[(Brick, 6)],
            block_fin: &[(Brick, 6)],
            plans: &[(Plan::Narrow, 8), (Plan::Row, 3)],
            orn: &[(Or::StepGable, 8)],
            block_roofs: &[(Gable, 5)],
            paints: &[(Brick, &[3, 0, 4, 11])],
            ..NONE
        },
        // Eixample chamfered blocks, iron balconies, stone and render.
        Barcelona => Flavour {
            block_fin: &[(Stone, 3), (Stucco, 3)],
            plans: &[(Plan::Corner, 6), (Plan::Courtyard, 3)],
            orn: &[(Or::Balconies, 6)],
            paints: &[(Stucco, &[1, 2, 13]), (Stone, &[2, 0])],
            ..NONE
        },
        // Ochre and terracotta render, tile hips, cornices.
        Rome => Flavour {
            home_fin: &[(Stucco, 4)],
            block_fin: &[(Stucco, 5)],
            orn: &[(Or::Cornice, 4)],
            paints: &[(Stucco, &[2, 3, 13, 9, 1])],
            tints: &[(RoofMat::Tile, &[0, 3, 5])],
            ..NONE
        },
        // Baroque pastel render, red tile, towers and domes.
        Prague => Flavour {
            home_fin: &[(Stucco, 5)],
            block_fin: &[(Stucco, 5)],
            orn: &[(Or::Turret, 3), (Or::Cornice, 2)],
            block_roofs: &[(Mansard, 2), (Dome, 1)],
            paints: &[(Stucco, &[1, 2, 4, 7, 13, 6])],
            tints: &[(RoofMat::Tile, &[0, 1]), (RoofMat::Metal, &[0])],
            ..NONE
        },
        // Narrow houses, dense signed towers.
        Tokyo => Flavour {
            plans: &[(Plan::Narrow, 7)],
            home_fin: &[(Panel, 3)],
            tower_top: &[(Tp::LightBox, 6), (Tp::AntennaCluster, 2)],
            tower_fac: &[(F::Checker, 3), (F::StripWindows, 2)],
            tower_base: &[(Base::MallScreen, 3)],
            ..NONE
        },
        // Machiya: dark timber lattice, charcoal tile, narrow and deep.
        Kyoto => Flavour {
            home_fin: &[(Timber, 7)],
            block_fin: &[(Timber, 4)],
            plans: &[(Plan::Narrow, 5), (Plan::Row, 4)],
            tints: &[(RoofMat::Tile, &[6])],
            ..NONE
        },
        // Hanok tile hips and white slab apartment towers.
        Seoul => Flavour {
            home_roofs: &[(Hip, 4)],
            block_fin: &[(Concrete, 3), (Panel, 3)],
            tower_fac: &[(F::Balconies, 5), (F::StripWindows, 2)],
            tower_mat: &[(Mt::WhitePanel, 4), (Mt::Concrete, 2)],
            tower_massing: &[(M::None, 6)],
            ..NONE
        },
        // Grey-brick lane houses, the stone Bund, then supertalls.
        Shanghai => Flavour {
            home_fin: &[(Brick, 4)],
            block_fin: &[(Brick, 3), (Stone, 2)],
            paints: &[(Brick, &[11, 3, 0])],
            tower_massing: &[(M::WeddingCake, 2), (M::Tapering, 3)],
            tower_top: &[(Tp::NeedleMast, 3), (Tp::SlopedGlass, 2), (Tp::Lantern, 2)],
            ..NONE
        },
        // Slab towers with balconies, dense and tall.
        HongKong => Flavour {
            tower_fac: &[(F::Balconies, 6), (F::Checker, 2)],
            tower_mat: &[(Mt::WhitePanel, 4), (Mt::Concrete, 3)],
            tower_massing: &[(M::None, 6)],
            tower_top: &[(Tp::AntennaCluster, 2), (Tp::LightBox, 2)],
            ..NONE
        },
        // Shophouses with five-foot ways, sky gardens.
        Singapore => Flavour {
            block_fin: &[(Stucco, 4)],
            plans: &[(Plan::Row, 5), (Plan::Arcade, 5)],
            paints: &[(Stucco, &[5, 6, 4, 11, 7, 0])],
            tower_massing: &[(M::SkyGarden, 5)],
            tower_top: &[(Tp::RoofGarden, 4)],
            ..NONE
        },
        // Courtyard houses with wind towers, then glass needles.
        Dubai => Flavour {
            home_fin: &[(Stucco, 4)],
            plans: &[(Plan::Courtyard, 4)],
            orn: &[(Or::Turret, 2)],
            tower_massing: &[(M::Tapering, 5)],
            tower_top: &[(Tp::NeedleMast, 5), (Tp::SlopedGlass, 2)],
            tower_mat: &[(Mt::GlassBlue, 3), (Mt::SilverSteel, 2)],
            ..NONE
        },
        // Red earth walls and riads.
        Marrakech => Flavour {
            home_fin: &[(Adobe, 6)],
            block_fin: &[(Adobe, 4)],
            plans: &[(Plan::Courtyard, 6)],
            open: &[(O::Arched, 4)],
            paints: &[(Adobe, &[4, 2, 6, 1])],
            ..NONE
        },
        // White render, small arched windows, domes.
        Muscat => Flavour {
            home_fin: &[(Stucco, 5)],
            paints: &[(Stucco, &[0, 0, 1])],
            orn: &[(Or::Turret, 2)],
            home_roofs: &[(Dome, 1)],
            ..NONE
        },
        // Bright painted render around courtyards, red volcanic stone.
        MexicoCity => Flavour {
            home_fin: &[(Stucco, 5)],
            block_fin: &[(Stucco, 4), (Stone, 2)],
            plans: &[(Plan::Courtyard, 3), (Plan::Arcade, 2)],
            orn: &[(Or::Balconies, 3)],
            paints: &[(Stucco, &[3, 5, 7, 9, 11, 4]), (Stone, &[6])],
            ..NONE
        },
        // Pastel colonnades (portales) and balconies.
        Havana => Flavour {
            block_fin: &[(Stucco, 5)],
            plans: &[(Plan::Arcade, 6)],
            orn: &[(Or::Balconies, 4)],
            paints: &[(Stucco, &[4, 5, 6, 7, 11, 9])],
            ..NONE
        },
        // Modernist screens (brise-soleil) and white towers by the beach.
        Rio => Flavour {
            block_fin: &[(Concrete, 2), (Stucco, 3)],
            tower_fac: &[(F::Louvres, 5), (F::Balconies, 3)],
            tower_mat: &[(Mt::WhitePanel, 3)],
            ..NONE
        },
        // Parisian mansards in the south.
        BuenosAires => Flavour {
            block_fin: &[(Stone, 4), (Stucco, 2)],
            block_roofs: &[(Mansard, 5), (Dome, 1)],
            open: &[(O::FrenchBalcony, 4)],
            orn: &[(Or::Balconies, 3), (Or::Turret, 2)],
            ..NONE
        },
        // Federation red brick, terracotta, iron-lace verandas.
        Sydney => Flavour {
            home_fin: &[(Brick, 5)],
            porch: &[(3, 5)],
            orn: &[(Or::Balconies, 3)],
            paints: &[(Brick, &[0, 1, 10])],
            tints: &[(RoofMat::Tile, &[0, 3])],
            ..NONE
        },
        // Ochre and yellow stucco, copper roofs.
        Stockholm => Flavour {
            home_fin: &[(Stucco, 3)],
            block_fin: &[(Stucco, 5)],
            paints: &[(Stucco, &[2, 7, 13, 1])],
            tints: &[(RoofMat::Metal, &[0, 1])],
            orn: &[(Or::Cornice, 2), (Or::Turret, 1)],
            ..NONE
        },
        // Painted board wharf houses, gables to the street.
        Bergen => Flavour {
            home_fin: &[(Clapboard, 6)],
            block_fin: &[(Clapboard, 4)],
            plans: &[(Plan::Narrow, 5), (Plan::Row, 4)],
            paints: &[(Clapboard, &[5, 0, 13, 4, 1])],
            ..NONE
        },
        // Pueblo revival: earth walls, vigas, portals.
        SantaFe => Flavour {
            home_fin: &[(Adobe, 6)],
            block_fin: &[(Adobe, 5)],
            orn: &[(Or::Pergola, 5)],
            porch: &[(2, 4)],
            paints: &[(Adobe, &[0, 1, 5])],
            ..NONE
        },
        Zurich => Flavour {
            block_fin: &[(Stucco, 4), (Stone, 2)],
            paints: &[(Stucco, &[0, 1, 12])],
            tower_mat: &[(Mt::GlassGrey, 3), (Mt::WhitePanel, 2)],
            ..NONE
        },
        Innsbruck => Flavour {
            home_fin: &[(Stucco, 4)],
            block_fin: &[(Stucco, 4)],
            paints: &[(Stucco, &[2, 4, 6, 7])],
            orn: &[(Or::Balconies, 3), (Or::Turret, 2)],
            ..NONE
        },
        // A planned modernist capital: pilotis, screens, white concrete.
        Brasilia => Flavour {
            block_fin: &[(Concrete, 4)],
            plans: &[(Plan::Stilts, 3)],
            tower_fac: &[(F::Louvres, 4), (F::Brutalist, 2)],
            tower_mat: &[(Mt::WhitePanel, 3), (Mt::Concrete, 3)],
            ..NONE
        },
        // Scandinavian settlers on the prairie: board, brick and grain.
        Minneapolis => Flavour {
            home_fin: &[(Clapboard, 4)],
            block_fin: &[(Brick, 4)],
            paints: &[(Clapboard, &[5, 0, 10, 13])],
            tower_massing: &[(M::OneStep, 2)],
            ..NONE
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_table_is_non_empty() {
        for s in StyleSet::ALL {
            let d = set_def(s).expect("set");
            for era in 0..5 {
                assert!(!d.home_fin[era].is_empty() && !d.block_fin[era].is_empty(), "{s:?}");
            }
            for b in 0..3 {
                assert!(!d.block_roofs[b].is_empty() && !d.block_mats[b].is_empty() && !d.block_fac[b].is_empty());
            }
            for t in &d.tower {
                assert!(!t.bases.is_empty() && !t.massings.is_empty() && !t.facades.is_empty());
                assert!(!t.materials.is_empty() && !t.tops.is_empty());
            }
            assert!(!d.base.is_empty(), "{s:?} needs a ground floor");
            assert!(d.house_storeys.0 >= 1 && d.house_storeys.1 >= d.house_storeys.0);
        }
        assert!(set_def(StyleSet::Legacy).is_none());
    }

    #[test]
    fn paint_and_tint_indices_are_in_range() {
        let check = |paints: &[(Finish, &[u8])], tints: &[(RoofMat, &[u8])]| {
            for (f, ix) in paints {
                let n = super::super::pick::paints(*f).len();
                assert!(ix.iter().all(|i| (*i as usize) < n), "{f:?} {ix:?}");
            }
            for (_, ix) in tints {
                assert!(ix.iter().all(|i| *i < 16));
            }
        };
        for s in StyleSet::ALL {
            let d = set_def(s).unwrap();
            check(d.paints, d.tints);
        }
        for p in Parent::ALL {
            let f = flavour(p);
            check(f.paints, f.tints);
        }
    }
}
