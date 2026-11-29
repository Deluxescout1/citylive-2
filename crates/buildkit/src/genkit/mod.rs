//! B73b/B73c: the building kit.
//!
//! A building is not a hand-written archetype any more: it is a kit of parts
//! combined from the lot's seed — a **base** (podium / plinth), a **body** (plan
//! and massing), a **facade** system, a **top** (roof or crown) and a
//! **material** — chosen within what the district, the era and the land allow.
//! The 16 hand-written tower designs in [`crate::catalogue::towers`] stay as
//! rare *signature* towers; everything else comes from here.
//!
//! The module is written as a **general** kit so B73c can reuse it:
//!
//! * [`Base`], [`Body`], [`Massing`], [`Facade`], [`Top`], [`Material`] and
//!   [`Design`] are family-neutral — a house would be a base of none, a body of
//!   one storey, a pitched top and a cladding facade. Only [`Family::Tower`] is
//!   populated by this brief: B73c adds its family's row to the rule tables
//!   ([`bases`], [`bodies`], [`facades`], [`tops`], [`pick_material`]) and its
//!   arm in [`crate::genkit::tower`]'s sibling draw module. The picker, the
//!   district/era/land gates, the neighbour rule ([`design_of`] +
//!   [`nudge_seed`]) and the memory approach in [`crate::lots`] work unchanged.
//! * The pick is a pure function of a [`BuildingSpec`] through [`Ctx`]: the same
//!   lot always gives the same building, so the sprite cache can key on it and
//!   two frames of the same world never disagree.
//! * [`Design::key`] is the triple a touching neighbour may not share.

pub mod arch;
pub mod building;
pub mod paint;
pub mod pick;
pub mod roofs;
pub mod rooftop;
pub mod tower;

#[cfg(test)]
mod tests;

use crate::color;
use crate::style::BiomeStyle;
use crate::types::{BuildingFunction, BuildingSpec, BuildingStyle, BuildingType, Era, Light, Sprite};

// -----------------------------------------------------------------------------
// The parts
// -----------------------------------------------------------------------------

/// What family of building a design is. A tower is B73b's; every other family
/// is B73c's, and each brings its own rule rows ([`pick`]) and its own draw
/// ([`building`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Family {
    Tower,
    House,
    Townhouse,
    Shop,
    Apartment,
    Office,
    Industrial,
    Civic,
}

impl Family {
    /// The function the sim uses for this family (the report groups by it).
    pub fn function(self) -> BuildingFunction {
        match self {
            Family::Tower => BuildingFunction::Tower,
            Family::House => BuildingFunction::House,
            Family::Townhouse => BuildingFunction::Townhouse,
            Family::Shop => BuildingFunction::Shop,
            Family::Apartment => BuildingFunction::Apartment,
            Family::Office => BuildingFunction::Office,
            Family::Industrial => BuildingFunction::Industrial,
            Family::Civic => BuildingFunction::Civic,
        }
    }
}

/// Which civic program a generated civic building keeps (brief §2: a school has
/// a yard, a fire station has bays and a tower — the program is not optional,
/// only the architecture is generated).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CivicKind {
    None,
    School,
    FireStation,
    Library,
    TownHall,
    Hospital,
    Church,
}

/// The plan of a low-rise volume: how the mass sits on its lot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Plan {
    /// One box.
    Box,
    /// A narrow frontage (a terrace house, a city infill).
    Narrow,
    /// A main volume with a wing.
    L,
    /// A main volume with a wing across the back (a T).
    T,
    /// A plus plan.
    Cross,
    /// A split-level: a low volume beside a tall one.
    Split,
    /// A big volume with a low hall or garage beside it.
    Wing,
    /// A walled courtyard (the desert and savanna idiom).
    Courtyard,
    /// A raised floor on posts (stilts, decks, swamps).
    Stilts,
    /// A shop with an arcade through it.
    Arcade,
    /// Paired or triplet terrace row across the lot (stepped party walls).
    Row,
    /// Stepped terrace setbacks rising up storeys.
    Stepped,
    /// Corner chamfer / corner turret prominent massing.
    Corner,
    /// Twin linked gables (courtyard/farmhouse/villa pair).
    TwinGable,
}

/// The form of a roof. The numbers the picker fills (`rise`, eave) come from the
/// land's tradition, so a steep alpine pitch and a shallow desert hip are the
/// same form with different numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RoofForm {
    /// A ridge along one axis, gable ends.
    Gable,
    /// A main gable with a second one across the front.
    GableCross,
    /// Four slopes to a short ridge.
    Hip,
    /// A barn gambrel: two slopes a side.
    Gambrel,
    /// A steep lower slope and a shallow top (the French block).
    Mansard,
    /// A gable with the ridge pushed to one side.
    Saltbox,
    /// One slope (a lean-to, a modern shed).
    Shed,
    /// A gable whose ends are clipped by a small hip.
    HalfHip,
    /// Four slopes to a point (a pavilion, a tower's cap).
    Pyramid,
    /// A parapet and a flat deck.
    Flat,
    /// Steep A-frame triangular prism rising from low wall/plinth to high ridge.
    AFrame,
    /// Raised clerestory monitor roof with glazed side lantern.
    Monitor,
    /// Low copper/stone dome or barrel vault pavilion.
    Dome,
    /// Inverted V gull-wing butterfly roof.
    Butterfly,
}

/// Architectural window and ground-floor opening idiom.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OpeningStyle {
    /// Traditional vertical sash windows with sill & lintel.
    Sash,
    /// Arched head stone/brick openings.
    Arched,
    /// Multi-storey projecting bay windows.
    Bay,
    /// Continuous horizontal modern ribbon glazing.
    Ribbon,
    /// Full-height French windows with iron balconettes.
    FrenchBalcony,
    /// Wide multi-pane casements paired with coloured shutters.
    Casement,
    /// Arched/columnar retail storefront arcade.
    StorefrontArcade,
}

/// Primary architectural ornament / silhouette modifier.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Ornament {
    None,
    /// Projecting bracketed cornice under eaves/parapet.
    Cornice,
    /// Contrasting corner quoins on brick/stone masonry.
    Quoins,
    /// Dutch/Flemish stepped gable or pediment parapet.
    StepGable,
    /// Cantilevered balconies with flower boxes or railings.
    Balconies,
    /// Projecting corner turret / cupola accent.
    Turret,
    /// Columned entrance portico / gable hood.
    Portico,
    /// Shaded timber/adobe pergola trellis.
    Pergola,
}

/// What a roof is covered with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RoofMat {
    /// Asphalt or cedar shingles, staggered courses.
    Shingle,
    /// Slate, fine courses.
    Slate,
    /// Clay or concrete tiles, ribbed.
    Tile,
    /// Standing-seam or corrugated metal.
    Metal,
    /// Straw / palm thatch.
    Thatch,
    /// A built-up flat roof.
    Membrane,
}

/// How a wall is clad. Each finish has a painter in [`building`], and its own
/// small palette ([`pick::paints`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Finish {
    /// Painted horizontal boards.
    Clapboard,
    /// Wall shingles.
    Shingle,
    Brick,
    Stone,
    /// Render / plaster.
    Stucco,
    /// Plaster between dark timber posts (fachwerk).
    Timber,
    /// Round log courses.
    Log,
    /// Sun-baked earth (adobe / mud brick).
    Adobe,
    /// Profiled metal sheet (sheds, works, favelas' better cousin).
    Corrugated,
    /// Flat metal or composite panels (modern low-rise).
    Panel,
    Concrete,
    /// Glass (a modern pavilion).
    Glass,
}


/// The bottom of a building: a podium, a plinth, a raised plaza (brief §2, ≥ 8).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Base {
    /// The body comes straight to the pavement.
    None,
    /// A colonnade: columns and a deep recessed lobby.
    Colonnade,
    /// Shop fronts with a fascia sign band.
    ShopFront,
    /// A two-storey glass lobby that glows warm at night.
    GlassLobby,
    /// A heavy rusticated stone plinth.
    StonePlinth,
    /// A car-park podium: open decks, cars visible.
    Parking,
    /// A retail block with a big bright screen (D80's bright square).
    MallScreen,
    /// A raised plaza with steps and planting.
    RaisedPlaza,
}

/// The plan of the body (brief §2, ≥ 12).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Body {
    Square,
    /// A thin slab, broad across one axis.
    Slab,
    /// A square with its corners cut.
    Chamfered,
    /// An octagonal plan.
    Octagon,
    /// A round drum.
    Drum,
    /// An L-plan: a main volume with a wing.
    LPlan,
    /// A cross-plan: a plus-shaped mass.
    Cross,
    /// The plan narrows with height.
    Tapered,
    /// The floors rotate a little per band.
    Twisting,
    /// Twin volumes joined by a sky bridge.
    Twin,
    /// Offset stacked boxes (cantilevers).
    Stacked,
    /// A wedge: one face leans back to a sloped top.
    Wedge,
    /// B299b: the wedding-cake shaft — five setbacks, each with a terrace,
    /// whether or not the massing rule asked for one.
    Setback,
    /// B299b: a broad podium over the lot with a slim slab rising from it.
    PodiumSlab,
    /// B299b: an ellipse plan (the drum, stretched): a round tower that is not
    /// a circle.
    Oval,
}

/// How the body steps as it rises (brief §2, ≥ 6).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Massing {
    None,
    /// Art-deco wedding cake: several steps, each smaller.
    WeddingCake,
    /// One big step near the top.
    OneStep,
    /// Corners step in on alternate bands.
    Staggered,
    /// A garden gap: an open planted floor between two masses.
    SkyGarden,
    /// A smooth taper over many small steps.
    Tapering,
}

/// The wall system (brief §2, ≥ 14).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Facade {
    /// Curtain wall glass, tinted by the design's material.
    Curtain,
    /// Punched windows in ashlar stone.
    PunchedStone,
    /// Brick with stone trim and lintels.
    BrickTrim,
    /// Horizontal ribbon windows.
    StripWindows,
    /// Vertical fins over glass.
    VerticalFins,
    /// Horizontal louvres over glass.
    Louvres,
    /// Residential balconies.
    Balconies,
    /// A diagrid of crossing steel.
    Diagrid,
    /// An exoskeleton: columns and X-bracing outside the glass.
    Exoskeleton,
    /// Brutalist concrete grid with deep reveals.
    Brutalist,
    /// A sawtooth of angled panels.
    Sawtooth,
    /// Terracotta baguette panels.
    Terracotta,
    /// A perforated metal screen over the glass.
    Perforated,
    /// A checker of glass and solid panels.
    Checker,
}

/// The top of a building: a roof, or a tower's crown (brief §2, ≥ 15).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Top {
    /// Parapet, plant boxes and a stair head.
    FlatPlant,
    /// A water tank on stilts (the old masonry towers).
    WaterTank,
    /// A stepped deco crown with a spire.
    DecoSpire,
    /// A closed pyramid cap.
    PyramidCap,
    /// A needle mast.
    NeedleMast,
    /// A rooftop helipad.
    Helipad,
    /// A glowing lantern.
    Lantern,
    /// An open steel lattice.
    OpenLattice,
    /// A sloped glass cap.
    SlopedGlass,
    /// A stepped ziggurat.
    Ziggurat,
    /// A planted roof garden.
    RoofGarden,
    /// Two cooling towers.
    CoolingTowers,
    /// A lit ring around the top.
    CrownRing,
    /// A cluster of antennae.
    AntennaCluster,
    /// A lit sign box with invented glyphs (B73's signs).
    LightBox,
    /// B299a: a furnished rooftop deck — the bar, the roof garden, the pool, the
    /// court or the working roof of D177, drawn by `genkit::rooftop` on a flat
    /// deck. The kitchen's plant room (`FlatPlant`) is a different crown: this
    /// one exists so "every tall roof is the same plant deck" can be counted
    /// honestly, and it is never picked by [`tops`] — a lot's venue decides it.
    VenueDeck,
}

/// The material palette of a design (walls, glass, metal).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Material {
    Limestone,
    Sandstone,
    RedBrick,
    BuffBrick,
    Brownstone,
    Concrete,
    WhitePanel,
    SilverSteel,
    Champagne,
    Bronze,
    BlackGranite,
    Copper,
    GlassBlue,
    GlassGreen,
    GlassBronze,
    GlassGrey,
    /// B299b: terracotta baguette / faience panels — the warm solid wall of the
    /// art bible's render row, and the one material the palette was missing.
    Terracotta,
}

// -----------------------------------------------------------------------------
// The design
// -----------------------------------------------------------------------------

/// B299: what two buildings that *look* the same share, whatever their paint,
/// trim and roof-tint indices say. Two lots with the same visual key read as one
/// building to the eye at any height, so the repeat rule uses this rather than
/// [`DesignKey`], which counts indices the draw never shows (a tower has one
/// paint, one trim and one roof, all of them invisible).
///
/// The axes are the brief's: the facade system, the material, the top (a tower's
/// crown, a low-rise building's roof), and the plan (a tower's body and how it
/// steps; a low-rise building's plan and roof form). The family is in the key so
/// a house and a shop are never "the same building".
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct VisualKey {
    pub family: Family,
    /// The facade system: curtain wall, exoskeleton, punched stone, ...
    pub facade: Facade,
    /// The wall material: glass, brick, stone, panel, ...
    pub material: Material,
    /// A tower's body — a square shaft, a slab, a drum, a twist, ...
    pub body: Body,
    /// How the body steps: a straight shaft, a setback, a sky garden, ...
    pub massing: Massing,
    /// The top: a tower's crown, a flat-roofed block's roof kit.
    pub top: Top,
    /// The plan of the volumes (low-rise; a tower's plan is its `body`).
    pub plan: Plan,
    /// The roof form (low-rise; a tower's roof is its `top`).
    pub roof: RoofForm,
}

/// What a touching or nearby neighbour may not share: a tower encodes its
/// body, massing, facade, material, crown top, and lattice variant; low/mid-rise
/// buildings encode plan, roof, roof colour, cladding, wall paint, trim accent,
/// openings, ornament, and facade system.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DesignKey {
    /// B299: the family, so a house and a shop that happen to share every other
    /// axis are still two different buildings.
    pub family: Family,
    pub body: Body,
    pub massing: Massing,
    pub facade: Facade,
    pub material: Material,
    pub top: Top,
    pub plan: Plan,
    pub roof: RoofForm,
    pub roof_tint: u8,
    pub finish: Finish,
    pub paint: u8,
    pub trim: u8,
    pub opening: OpeningStyle,
    pub ornament: Ornament,
    pub variant_id: u8,
}

impl DesignKey {
    /// B299: the part of the key the eye can see (see [`VisualKey`]).
    pub fn visual(&self) -> VisualKey {
        VisualKey {
            family: self.family,
            facade: self.facade,
            material: self.material,
            body: self.body,
            massing: self.massing,
            top: self.top,
            plan: self.plan,
            roof: self.roof,
        }
    }
}

/// Everything about one generated building that the draw needs.
#[derive(Clone, Copy, Debug)]
pub struct Design {
    pub family: Family,
    pub base: Base,
    pub body: Body,
    pub massing: Massing,
    pub facade: Facade,
    pub top: Top,
    pub material: Material,
    /// The lot's own height in storeys (the sim's skyline decides it).
    pub storeys: u8,
    /// The body's plan in tiles (a tower is slender; the plan follows its
    /// height, not its lot).
    pub w: f32,
    pub d: f32,
    /// The base's plan: the lot the building stands on (the body is centred on
    /// it and stands back from its edge).
    pub bw: f32,
    pub bd: f32,
    /// Pixels per storey, varied a little per design.
    pub floor: i32,
    /// Height of the base in pixels above the pavement.
    pub z_podium: i32,
    /// Where the body ends and the top begins.
    pub z_top: i32,
    /// Total height including the top, kept under the sprite box.
    pub z_crown: i32,
    /// The lot seed, so every part can hash its own variation.
    pub seed: u64,
    /// Weathering (older districts).
    pub age: f32,
    /// Does this tower's crown carry lamps at night? Most towers are windows
    /// only (D80/B73 q9): the crown is architecture by day and dark by night
    /// unless the design says otherwise.
    pub crown_lights: bool,
    /// Which crown palette: 0 warm white, 1 gold, 2 red, 3 green, 4 blue,
    /// 5 two-tone, 6 cool silver.
    pub crown_pal: u8,
    /// A thin LED line up the tower's corner at night (modern glass only).
    pub led_edge: bool,

    // ---- B73c + B110: the low-rise & parametric design axes ---------------
    /// Which civic program (a school's yard, a fire station's bays).
    pub civic: CivicKind,
    /// B123: the era the lot was built in (a fire station's programme
    /// follows it: the village shed, the town's brick station, the
    /// metropolis's three-bay central station).
    pub era: Era,
    /// The plan of the volume(s).
    pub plan: Plan,
    /// The roof's form.
    pub roof: RoofForm,
    /// What the roof is covered with.
    pub roof_mat: RoofMat,
    /// Which roof colour.
    pub roof_tint: u8,
    /// How the walls are clad.
    pub finish: Finish,
    /// Which paint of that finish's palette.
    pub paint: u8,
    /// Accent trim/door/shutter/awning colour index.
    pub trim: u8,
    /// Window and opening idiom.
    pub opening: OpeningStyle,
    /// Architectural ornament / silhouette feature.
    pub ornament: Ornament,
    /// Sub-archetype / lattice pattern / awning pattern identifier.
    pub variant_id: u8,
    /// Front feature: 0 none, 1 stoop/steps, 2 porch, 3 veranda.
    pub porch: u8,
    /// Dormers on the near slope (0-2).
    pub dormers: u8,
    /// A projecting bay window (0-1).
    pub bay: u8,
    /// 0 no chimney, 1 a chimney stack, 2 a tall mill chimney.
    pub chimney: u8,
    /// 0 none, 1 attached garage, 2 detached garage or carport.
    pub garage: u8,
    /// What the lot's garden is: 0 lawn, 1 flowers, 2 vegetables, 3 gravel,
    /// 4 pool, 5 paved yard.
    pub garden: u8,
    /// The lot's edge: 0 none, 1 low wall, 2 hedge, 3 picket fence.
    pub fence: u8,
    /// Eave overhang in tiles (alpine and tundra are deep, desert is thin).
    pub eaves: u8,
    /// Roof pitch as a percentage of the roof's short side (35-105).
    pub pitch: u8,
    /// The wall colour the design's cladding paints (0 = the material's own).
    pub wall: usize,
    /// Biome hint.
    pub biome: BiomeStyle,
    /// Which side the street is on (0=+x, 1=+y, 2=-x, 3=-y).
    pub front: u8,
    /// Packed `map::driveways::DrivewaySpec` (0 = none).
    pub driveway: u8,
    /// B195: the rooftop venue furnished on the main deck (`map::rooftop::pack`,
    /// 0 = none).
    pub venue: u16,
    /// B230: a style set's shutters — `None` keeps the kit's own choice (a
    /// legacy lot, bit for bit); `Some((on, colour))` is the set's rule: the
    /// green and blue louvres of a Mediterranean street, none on an adobe wall.
    pub shutters: Option<(bool, render::palette::Color)>,
}

/// The crown-lamp palettes, two colours each (the second is the accent row or
/// the second face of a two-tone crown). The same families as B73's business
/// district crowns, so a baked accent and an animated band agree.
pub const CROWN_PALETTES: [[render::palette::Color; 2]; 7] = [
    [0xFFFF_E8C8, 0xFFFF_F2DC], // warm white
    [0xFFE8_C84C, 0xFFFF_DC7E], // gold
    [0xFFD8_4038, 0xFFFF_6A5A], // red
    [0xFF48_B070, 0xFF8C_E0A8], // green
    [0xFF58_90E0, 0xFF9C_C4FF], // blue
    [0xFFFF_6A5A, 0xFF58_90E0], // two-tone: red over blue
    [0xFFC8_D8E8, 0xFFFF_FFFF], // cool silver
];

impl Design {
    /// This design's crown lamp: the palette colour at the evening's level,
    /// tagged emissive. `accent` picks the second colour (two-tone crowns, the
    /// hot bulb row).
    pub fn crown_lamp(&self, light: &Light, accent: bool) -> render::palette::Color {
        let n = light.night.clamp(0.0, 1.0);
        let c = CROWN_PALETTES[(self.crown_pal as usize) % CROWN_PALETTES.len()][accent as usize];
        let level = 0.42 + 0.58 * n;
        let (r, g, b) = (
            ((c >> 16) & 0xFF) as f32,
            ((c >> 8) & 0xFF) as f32,
            (c & 0xFF) as f32,
        );
        render::palette::with_alpha(
            render::palette::rgb(
                (r * level) as u8,
                (g * level) as u8,
                (b * level) as u8,
            ),
            0xFE,
        )
    }
}

impl Design {
    /// B299: the part of the key that the eye can see (see [`VisualKey`]).
    pub fn visual(&self) -> VisualKey {
        self.key().visual()
    }

    pub fn key(&self) -> DesignKey {
        DesignKey {
            family: self.family,
            body: self.body,
            massing: self.massing,
            facade: self.facade,
            material: self.material,
            top: self.top,
            plan: self.plan,
            roof: self.roof,
            roof_tint: self.roof_tint,
            finish: self.finish,
            paint: self.paint,
            trim: self.trim,
            opening: self.opening,
            ornament: self.ornament,
            variant_id: self.variant_id,
        }
    }
}

/// The picker's input: everything a lot knows about itself.
#[derive(Clone, Copy, Debug)]
pub struct Ctx {
    pub family: Family,
    pub civic: CivicKind,
    pub style: BuildingStyle,
    pub era: Era,
    pub biome: BiomeStyle,
    pub footprint: (u8, u8),
    pub storeys: u8,
    pub age: f32,
    pub seed: u64,
    /// The street's own character (a coarser hash than the lot's seed), so a row
    /// of houses shares a paint and a roof family but no two are the same
    /// building (brief §4).
    pub theme: u8,
    pub front: u8,
    pub driveway: u8,
    /// B195: the rooftop venue (`map::rooftop::pack`, 0 = none).
    pub venue: u16,
    /// B230: the lot's style set, parent city and build era (`Legacy` = the
    /// pre-B230 kit, bit for bit).
    pub arch: map::arch::LotArch,
}

impl Ctx {
    /// A lot's context, for any family.
    fn of(spec: &BuildingSpec) -> Self {
        let (family, civic) = family_of(spec);
        Self {
            family,
            civic,
            style: spec.style,
            era: spec.era,
            biome: spec.biome,
            footprint: spec.footprint,
            storeys: if family == Family::Tower {
                spec.storeys.max(6)
            } else {
                spec.storeys.max(1)
            },
            age: spec.age,
            seed: spec.seed,
            theme: spec.variant,
            front: spec.front,
            driveway: spec.driveway,
            venue: match family {
                Family::Apartment | Family::Office | Family::Tower => spec.roof_venue,
                _ => 0,
            },
            arch: map::arch::LotArch::unpack(spec.arch),
        }
    }
}

/// Which family (and civic program) a spec draws from.
pub fn family_of(spec: &BuildingSpec) -> (Family, CivicKind) {
    use BuildingType as T;
    let civic = match spec.building_type {
        Some(T::CivicSchool) => CivicKind::School,
        Some(T::CivicFireStation) => CivicKind::FireStation,
        Some(T::CivicLibrary) => CivicKind::Library,
        Some(T::CivicTownHall) => CivicKind::TownHall,
        Some(T::CivicHospital) => CivicKind::Hospital,
        Some(T::CivicChurch) => CivicKind::Church,
        _ => CivicKind::None,
    };
    let family = match spec.function {
        BuildingFunction::Tower => Family::Tower,
        BuildingFunction::House => Family::House,
        BuildingFunction::Townhouse => Family::Townhouse,
        BuildingFunction::Shop => Family::Shop,
        BuildingFunction::Apartment => Family::Apartment,
        BuildingFunction::Office => Family::Office,
        BuildingFunction::Industrial => Family::Industrial,
        BuildingFunction::Civic => Family::Civic,
        // A landmark is hand-made art, never a generated family.
        BuildingFunction::Landmark => return (Family::Tower, civic),
    };
    (family, civic)
}

// -----------------------------------------------------------------------------
// Seeded picks with weights
// -----------------------------------------------------------------------------

/// Pick from a weighted table with the seed's own hash (never the frame's).
pub(crate) fn wpick<T: Copy>(seed: u64, salt: u32, items: &[(T, u32)]) -> T {
    let total: u32 = items.iter().map(|(_, w)| *w).sum();
    if total == 0 {
        return items[0].0;
    }
    let mut r = color::hash_seed(seed, salt) % total;
    for (v, w) in items {
        if r < *w {
            return *v;
        }
        r -= *w;
    }
    items[0].0
}

pub(crate) fn bases(style: BuildingStyle, storeys: u8) -> &'static [(Base, u32)] {
    match style {
        // The business district: shop fronts, glass lobbies, a mall block.
        BuildingStyle::ModernGlass => {
            if storeys >= 14 {
                &[
                    (Base::None, 2),
                    (Base::ShopFront, 3),
                    (Base::GlassLobby, 2),
                    (Base::MallScreen, 1),
                    (Base::Parking, 1),
                    (Base::RaisedPlaza, 1),
                ]
            } else {
                &[(Base::None, 2), (Base::ShopFront, 2), (Base::GlassLobby, 1)]
            }
        }
        // The old core and the high street: stone, columns, shops.
        BuildingStyle::BrickMainStreet | BuildingStyle::European => &[
            (Base::None, 1),
            (Base::Colonnade, 2),
            (Base::StonePlinth, 2),
            (Base::ShopFront, 2),
        ],
        // High end: plazas and lobbies, never a car park.
        BuildingStyle::HighEnd => &[
            (Base::None, 2),
            (Base::RaisedPlaza, 2),
            (Base::GlassLobby, 2),
            (Base::Colonnade, 1),
        ],
        // Works: parking decks and plinths.
        BuildingStyle::Industrial => &[(Base::None, 2), (Base::Parking, 2), (Base::StonePlinth, 1)],
        BuildingStyle::NewEngland | BuildingStyle::Suburban => {
            &[(Base::None, 2), (Base::ShopFront, 1), (Base::StonePlinth, 1)]
        }
    }
}

pub(crate) fn bodies(style: BuildingStyle) -> &'static [(Body, u32)] {
    match style {
        // B299b: the square shaft was a fifth of every glass district and the
        // subtle plans read as boxes. The five strong plans (setback, podium
        // and slab, twin, L, oval) now carry most of the row.
        BuildingStyle::ModernGlass => &[
            (Body::Square, 2),
            (Body::Slab, 2),
            (Body::Chamfered, 1),
            (Body::Octagon, 1),
            (Body::Oval, 1),
            (Body::Drum, 1),
            (Body::Tapered, 1),
            (Body::Twisting, 1),
            (Body::Twin, 2),
            (Body::Stacked, 2),
            (Body::Wedge, 1),
            (Body::LPlan, 2),
            (Body::Cross, 1),
            (Body::Setback, 3),
            (Body::PodiumSlab, 3),
        ],
        BuildingStyle::HighEnd => &[
            (Body::Square, 2),
            (Body::Chamfered, 2),
            (Body::Octagon, 2),
            (Body::Oval, 1),
            (Body::Twin, 2),
            (Body::Tapered, 2),
            (Body::Stacked, 1),
            (Body::Wedge, 1),
            (Body::Drum, 1),
            (Body::LPlan, 1),
            (Body::Setback, 2),
            (Body::PodiumSlab, 2),
        ],
        BuildingStyle::BrickMainStreet | BuildingStyle::European => &[
            (Body::Square, 3),
            (Body::Chamfered, 2),
            (Body::Octagon, 1),
            (Body::Slab, 1),
            (Body::Tapered, 2),
            (Body::Stacked, 1),
            (Body::Wedge, 1),
            // The masonry idiom: a wedding cake, a podium and a wing.
            (Body::Setback, 3),
            (Body::LPlan, 1),
            (Body::PodiumSlab, 1),
        ],
        BuildingStyle::Industrial => &[
            (Body::Square, 3),
            (Body::Slab, 2),
            (Body::Wedge, 1),
            (Body::LPlan, 2),
            (Body::Cross, 1),
            (Body::Stacked, 1),
            (Body::PodiumSlab, 2),
            (Body::Twin, 1),
        ],
        BuildingStyle::NewEngland | BuildingStyle::Suburban => {
            &[(Body::Square, 3), (Body::Slab, 1), (Body::Chamfered, 1), (Body::Tapered, 1)]
        }
    }
}

pub(crate) fn massings(style: BuildingStyle, era: Era, storeys: u8) -> &'static [(Massing, u32)] {
    let old = matches!(style, BuildingStyle::BrickMainStreet | BuildingStyle::European);
    match (old, era) {
        // Masonry: the wedding cake and the big step are the idiom.
        (true, _) => &[
            (Massing::None, 2),
            (Massing::WeddingCake, 3),
            (Massing::OneStep, 2),
            (Massing::Staggered, 1),
            (Massing::Tapering, 1),
        ],
        // Glass: sky gardens and tapers.
        _ if storeys >= 18 => &[
            (Massing::None, 3),
            (Massing::OneStep, 2),
            (Massing::SkyGarden, 2),
            (Massing::Tapering, 2),
            (Massing::Staggered, 1),
        ],
        _ => &[(Massing::None, 3), (Massing::OneStep, 2), (Massing::Tapering, 2)],
    }
}

pub(crate) fn facades(style: BuildingStyle) -> &'static [(Facade, u32)] {
    match style {
        // B299b: a downtown built only in curtain walls was the blue wall the owner
        // objected to; the punched, brutalist, baguette and checker systems are
        // the solid half of the district.
        BuildingStyle::ModernGlass => &[
            (Facade::Curtain, 6),
            (Facade::VerticalFins, 3),
            (Facade::Diagrid, 2),
            (Facade::Exoskeleton, 2),
            (Facade::Louvres, 2),
            (Facade::StripWindows, 2),
            (Facade::PunchedStone, 2),
            (Facade::Brutalist, 1),
            (Facade::Terracotta, 2),
            (Facade::Checker, 1),
            (Facade::BrickTrim, 1),
        ],
        BuildingStyle::HighEnd => &[
            (Facade::Curtain, 3),
            (Facade::PunchedStone, 2),
            (Facade::StripWindows, 2),
            (Facade::VerticalFins, 2),
            (Facade::Checker, 1),
            (Facade::Balconies, 1),
        ],
        BuildingStyle::BrickMainStreet | BuildingStyle::European => &[
            (Facade::PunchedStone, 3),
            (Facade::BrickTrim, 3),
            (Facade::Balconies, 2),
            (Facade::StripWindows, 1),
            (Facade::Terracotta, 1),
            (Facade::Checker, 1),
        ],
        BuildingStyle::Industrial => &[
            (Facade::Brutalist, 3),
            (Facade::Sawtooth, 2),
            (Facade::Perforated, 2),
            (Facade::PunchedStone, 1),
            (Facade::StripWindows, 1),
        ],
        BuildingStyle::NewEngland | BuildingStyle::Suburban => &[
            (Facade::BrickTrim, 2),
            (Facade::Balconies, 2),
            (Facade::PunchedStone, 1),
            (Facade::StripWindows, 1),
        ],
    }
}

/// The materials a district builds in (brief §2: palettes per era and land).
pub(crate) fn materials(style: BuildingStyle, era: Era) -> &'static [Material] {
    let modern = !matches!(era, Era::Settlement | Era::Village | Era::Town);
    match style {
        // B299b: the glass district is not only glass. Stone, brick, precast
        // concrete, terracotta, dark bronze and white panel are the rest of a
        // downtown; the 45% ceiling in `lots` is what keeps glass in the
        // minority of tall lots.
        BuildingStyle::ModernGlass if modern => &[
            Material::GlassBlue,
            Material::GlassGreen,
            Material::GlassGrey,
            Material::GlassBronze,
            Material::SilverSteel,
            Material::WhitePanel,
            Material::Bronze,
            Material::BlackGranite,
            Material::Champagne,
            Material::Concrete,
            Material::Terracotta,
            Material::Limestone,
            Material::Sandstone,
            Material::RedBrick,
            Material::BuffBrick,
        ],
        BuildingStyle::ModernGlass => &[
            Material::WhitePanel,
            Material::Limestone,
            Material::GlassBlue,
            Material::SilverSteel,
        ],
        BuildingStyle::HighEnd => &[
            Material::Limestone,
            Material::Champagne,
            Material::WhitePanel,
            Material::Sandstone,
            Material::BlackGranite,
            Material::Copper,
        ],
        BuildingStyle::BrickMainStreet => &[
            Material::RedBrick,
            Material::BuffBrick,
            Material::Brownstone,
            Material::Limestone,
            Material::Sandstone,
        ],
        BuildingStyle::European => &[
            Material::Sandstone,
            Material::Limestone,
            Material::BuffBrick,
            Material::RedBrick,
            Material::Copper,
        ],
        BuildingStyle::Industrial => {
            &[Material::Concrete, Material::SilverSteel, Material::BlackGranite, Material::Bronze]
        }
        BuildingStyle::NewEngland => &[Material::RedBrick, Material::BuffBrick, Material::WhitePanel],
        BuildingStyle::Suburban => &[
            Material::WhitePanel,
            Material::RedBrick,
            Material::BuffBrick,
            Material::Concrete,
        ],
    }
}

/// What a facade system can be built in. The picker chooses the facade first,
/// then a material that agrees with it, so a brick brick-trim tower and a
/// glass exoskeleton are both possible and a "brick curtain wall" is not.
pub(crate) fn wears(f: Facade, m: Material) -> bool {
    let glass = matches!(
        m,
        Material::GlassBlue | Material::GlassGreen | Material::GlassGrey | Material::GlassBronze
    );
    let metal = matches!(
        m,
        Material::WhitePanel | Material::SilverSteel | Material::Champagne | Material::Bronze
    );
    let stone = matches!(
        m,
        Material::Limestone | Material::Sandstone | Material::Brownstone | Material::BlackGranite
    );
    let masonry = matches!(m, Material::RedBrick | Material::BuffBrick);
    // B299b: terracotta is a warm solid wall — it wears the punched, brick-trim
    // and baguette systems, never a curtain of glass.
    let warm = m == Material::Terracotta;
    match f {
        Facade::Curtain => glass || metal || stone || m == Material::Concrete,
        Facade::PunchedStone => stone || masonry || warm || m == Material::Concrete,
        Facade::BrickTrim => masonry || warm || matches!(m, Material::Limestone | Material::Concrete),
        Facade::StripWindows => true,
        Facade::VerticalFins => glass || metal || stone,
        Facade::Louvres => glass || metal || stone,
        Facade::Balconies => masonry || warm || metal || m == Material::Concrete,
        Facade::Diagrid => glass || metal || stone,
        Facade::Exoskeleton => glass || metal || stone,
        Facade::Brutalist => m == Material::Concrete || stone,
        Facade::Sawtooth => m == Material::Concrete || metal || masonry || warm,
        Facade::Terracotta => masonry || warm || m == Material::Copper || stone,
        Facade::Perforated => metal || stone,
        // A checker of glass and solid panels needs both halves: the metal,
        // stone and masonry materials supply the solid one.
        Facade::Checker => metal || stone || masonry || warm || m == Material::Concrete,
    }
}

pub(crate) fn tops(style: BuildingStyle, m: Material, body: Body, storeys: u8) -> Vec<(Top, u32)> {
    // B299a: the flat plant deck was the modal crown (58 of 68 downtown towers in
    // H299's crop — most of them because a venue deck is drawn as `FlatPlant`).
    // Weighted 2-3 against 1 for every other top, it still took most of the rest:
    // FlatPlant is now the lightest entry in every row and the other forms —
    // roof gardens, lanterns, rings, ziggurats, spires — carry the skyline.
    let table: &[(Top, u32)] = match style {
        BuildingStyle::Industrial => &[
            (Top::FlatPlant, 1),
            (Top::CoolingTowers, 2),
            (Top::AntennaCluster, 1),
            (Top::WaterTank, 2),
            (Top::RoofGarden, 1),
            (Top::LightBox, 1),
        ],
        BuildingStyle::BrickMainStreet | BuildingStyle::European => &[
            (Top::FlatPlant, 1),
            (Top::WaterTank, 2),
            (Top::DecoSpire, 2),
            (Top::PyramidCap, 2),
            (Top::Ziggurat, 1),
            (Top::RoofGarden, 2),
            (Top::AntennaCluster, 1),
            (Top::Lantern, 1),
        ],
        BuildingStyle::HighEnd => &[
            (Top::FlatPlant, 1),
            (Top::DecoSpire, 2),
            (Top::Lantern, 2),
            (Top::PyramidCap, 2),
            (Top::Ziggurat, 1),
            (Top::RoofGarden, 2),
            (Top::CrownRing, 1),
            (Top::NeedleMast, 1),
            (Top::LightBox, 1),
        ],
        _ => &[
            (Top::FlatPlant, 1),
            (Top::Lantern, 2),
            (Top::SlopedGlass, 1),
            (Top::CrownRing, 2),
            (Top::AntennaCluster, 1),
            (Top::Helipad, 1),
            (Top::OpenLattice, 1),
            (Top::NeedleMast, 1),
            (Top::PyramidCap, 1),
            (Top::RoofGarden, 2),
            (Top::Ziggurat, 1),
            (Top::LightBox, 1),
        ],
    };
    let glass = matches!(
        m,
        Material::GlassBlue | Material::GlassGreen | Material::GlassGrey | Material::GlassBronze
    );
    let metal = matches!(
        m,
        Material::WhitePanel | Material::SilverSteel | Material::Champagne | Material::Bronze
    );
    let stone = matches!(
        m,
        Material::Limestone | Material::Sandstone | Material::Brownstone | Material::BlackGranite
    );
    let _ = (glass, metal, stone);
    let signs = matches!(style, BuildingStyle::ModernGlass | BuildingStyle::HighEnd);
    table
        .iter()
        .map(|&(t, w)| (t, if top_fits(t, signs, m, body, storeys) { w } else { 0 }))
        .filter(|(_, w)| *w > 0)
        .collect()
}

/// The height/plan compatibility rule: a helipad needs a flat top and a tall
/// enough tower; a sloped cap wants a square-ish body; a lit sign box is a
/// downtown/high-end thing (`signs`).
pub(crate) fn top_fits(t: Top, signs: bool, m: Material, body: Body, storeys: u8) -> bool {
    let glass = matches!(
        m,
        Material::GlassBlue | Material::GlassGreen | Material::GlassGrey | Material::GlassBronze
    );
    let stone = matches!(
        m,
        Material::Limestone | Material::Sandstone | Material::Brownstone | Material::BlackGranite
    );
    let big = storeys >= 20;
    match t {
        Top::Helipad => big && !matches!(body, Body::Wedge | Body::Twisting),
        // The sloped-glass "sail" is a signature look: only a tall modern glass
        // tower gets one, and rarely (round 2, Q5).
        Top::SlopedGlass => glass && storeys >= 24 && !matches!(body, Body::Wedge | Body::Drum | Body::Oval),
        Top::PyramidCap => !matches!(body, Body::Wedge | Body::Drum | Body::Oval),
        Top::LightBox => signs,
        Top::OpenLattice | Top::CrownRing | Top::NeedleMast | Top::AntennaCluster | Top::DecoSpire => big,
        Top::WaterTank => stone || !glass,
        // Never picked: a lot's venue sets it (see `rooftop::fit_design`).
        Top::VenueDeck => false,
        _ => true,
    }
}

// -----------------------------------------------------------------------------
// The pick
// -----------------------------------------------------------------------------

/// Pick a design for a context: a tower from the tower kit (B73b), or a
/// low-rise building from its family's kit (B73c).
pub fn pick(ctx: &Ctx) -> Design {
    let mut d = match ctx.family {
        Family::Tower => pick_tower(ctx),
        _ => pick::building(ctx),
    };
    rooftop::fit_design(&mut d, ctx.venue);
    d
}

fn pick_tower(ctx: &Ctx) -> Design {
    let seed = ctx.seed;
    // B230: a tower in a style set takes its set's manner for the era it went
    // up in (the masonry and Deco age, or the glass age with regional cues).
    let set = arch::resolve(&ctx.arch);
    let row = set.as_ref().map(|r| (&r.def.tower[arch::tower_band(r.era)], r.fl, r.era));
    let mut base = match &row {
        Some((t, fl, _)) => wpick(seed, 11, &arch::mix(t.bases, fl.tower_base, 1)),
        None => wpick(seed, 11, bases(ctx.style, ctx.storeys)),
    };
    let body = match &row {
        // A Deco or masonry tower is a square shaft that steps back, never a twist.
        Some((_, _, era)) if *era <= 3 => wpick(
            seed,
            21,
            &[(Body::Square, 5), (Body::Chamfered, 2), (Body::Slab, 2), (Body::Octagon, 1), (Body::Setback, 2), (Body::Tapered, 1)],
        ),
        _ => wpick(seed, 21, bodies(ctx.style)),
    };
    // B299b: the podium *is* the base of a podium-and-slab tower; a second
    // lobby under it would stack two podiums on one another.
    if matches!(body, Body::PodiumSlab) {
        base = Base::None;
    }
    // A twisting, twin or stacked body carries its own massing; a setback rule
    // on top of it would fight it. B299b adds the plans that carry their own
    // shape (a wedding-cake setback, a podium and its slab, an oval).
    let massing = if matches!(
        body,
        Body::Twisting
            | Body::Twin
            | Body::Stacked
            | Body::Drum
            | Body::Wedge
            | Body::Setback
            | Body::PodiumSlab
            | Body::Oval
            | Body::LPlan
    ) {
        Massing::None
    } else {
        match &row {
            Some((t, fl, _)) => wpick(seed, 31, &arch::mix(t.massings, fl.tower_massing, 1)),
            None => wpick(seed, 31, massings(ctx.style, ctx.era, ctx.storeys)),
        }
    };
    let facade = match &row {
        Some((t, fl, _)) => wpick(seed, 41, &arch::mix(t.facades, fl.tower_fac, 1)),
        None => wpick(seed, 41, facades(ctx.style)),
    };
    let material = match &row {
        Some((t, fl, _)) => {
            let ok: Vec<(Material, u32)> =
                arch::mix(t.materials, fl.tower_mat, 1).into_iter().filter(|(m, _)| wears(facade, *m)).collect();
            if ok.is_empty() {
                pick_material(seed, ctx.style, ctx.era, facade)
            } else {
                wpick(seed, 61, &ok)
            }
        }
        None => pick_material(seed, ctx.style, ctx.era, facade),
    };
    // A wedge's roof is its own top: it slopes, so a crown would have to float
    // over the low end of it.
    let top = if matches!(body, Body::Wedge) {
        Top::FlatPlant
    } else if let Some((t, fl, _)) = &row {
        let ok: Vec<(Top, u32)> = arch::mix(t.tops, fl.tower_top, 1)
            .into_iter()
            .filter(|(tp, _)| top_fits(*tp, true, material, body, ctx.storeys))
            .collect();
        if ok.is_empty() { Top::FlatPlant } else { wpick(seed, 51, &ok) }
    } else {
        pick_top(seed, ctx, material, body)
    };

    // Footprint: a tower is slender — its plan follows its height, not its lot,
    // and a big lot becomes a podium or a plaza around it. Either way it never
    // grows past the lot, so every tower draws inside its footprint.
    let fw = ctx.footprint.0.max(1) as f32;
    let fd = ctx.footprint.1.max(1) as f32;
    // B109: at the real scale a 20-storey tower is 25-40 m across, not 3.5 m.
    let slender = if render::worldscale::is_real() {
        (0.95 + ctx.storeys as f32 * 0.03).min(2.7)
    } else {
        (0.55 + ctx.storeys as f32 * 0.022).min(1.35)
    };
    let mut w = slender.min(fw * 0.94);
    let mut d = (slender * 0.92).min(fd * 0.90);
    match body {
        Body::Slab => {
            d = (w * 1.55).min(fd * 0.95);
            w = (d * 0.62).min(fw * 0.94);
        }
        // B299b: a twin needs room for two shafts and a slot between them.
        Body::Twin => {
            w = (slender * 1.75).min(fw * 0.96);
            d = (slender * 0.95).min(fd * 0.92);
        }
        // A podium-and-slab tower is a broad slab on a shallower plan.
        Body::PodiumSlab => {
            w = (slender * 1.45).min(fw * 0.94);
            d = (slender * 0.80).min(fd * 0.90);
        }
        Body::LPlan => {
            w = (slender * 1.20).min(fw * 0.94);
            d = (slender * 1.05).min(fd * 0.92);
        }
        // B299b: the oval is an ellipse: longer across the front than deep.
        Body::Oval => {
            w = (slender * 1.30).min(fw * 0.94);
            d = (slender * 0.82).min(fd * 0.90);
        }
        Body::Drum | Body::Octagon => {
            let side = w.min(d);
            w = side;
            d = side;
        }
        _ => {}
    }
    // The base reaches a little past the body (a pavement's width); the lot
    // itself is the plaza the tower stands on, paved when there is room (Q4).
    let bw = fw * 0.98;
    let bd = fd * 0.96;

    // A podium reads as a podium only if the body stands back from it.
    if !matches!(base, Base::None) {
        w = (w - 0.04).max(0.45);
        d = (d - 0.04).max(0.45);
    }
    // Height: the lot's storeys are the city's *rank*, not a literal pixel
    // count. The sim's towers run 10-34 storeys; the old catalogue's art ran 30
    // to 64 drawn storeys at 4 px each (120-265 px), and that is the range the
    // skyline wants back. So the rank is mapped onto 30-64 drawn storeys at the
    // old 4 px rhythm (windows stay dense), and the very top of the range gets
    // one extra flight, so a grown city has a clear high point or two.
    let rank = ((ctx.storeys as f32 - 10.0) / 24.0).clamp(0.0, 1.0);
    // The lots bunch up at the top of the sim's storey range, so the rank alone
    // makes a wall of equally tall towers. A per-lot spread breaks the bunching
    // into a profile — most mid-height, a few clear tall points — while the very
    // top of the range still gets its extra flight. B299a widens it from ±12 %
    // to ±18 %: two neighbours of the same rank now differ by a third of a tower.
    let spread = 0.82 + 0.36 * color::hash01((seed as i32) ^ 0x51ED, 0x7B);
    let mut drawn = (30.0 + rank * 34.0) * spread;
    if ctx.storeys >= 26 && color::hash_seed(seed, 0x7A) % 4 == 0 {
        drawn += 6.0; // the very tall one or two
    }
    let real = render::worldscale::is_real();
    if real {
        // B109: a storey is 30 px and a drawn storey is a real one. The sim's
        // rank (10-34) maps onto 9-24 storeys (270-720 px), the very top one or
        // two get three more: a tower of the highest rank is about 75 m, which
        // is as tall as a 1440-px screen allows without becoming the picture.
        drawn = (7.0 + rank * 10.0) * spread;
        if ctx.storeys >= 26 && color::hash_seed(seed, 0x7A) % 4 == 0 {
            drawn += 2.0;
        }
    }
    let storeys_drawn = drawn.round().max(if real { 7.0 } else { 14.0 }) as i32;
    let floor = if real { render::worldscale::STOREY_PX } else { 4 };
    let base_floors = match base {
        Base::None => 0,
        Base::StonePlinth => 1,
        Base::ShopFront | Base::RaisedPlaza => 2,
        Base::GlassLobby | Base::Colonnade | Base::MallScreen => 3,
        Base::Parking => 4,
    };
    // A raised plaza is a low public deck, not a storey: two more pixels.
    let mut z_podium = base_floors * floor + if matches!(base, Base::RaisedPlaza) { 2 } else { 0 };
    let mut body_floors = (storeys_drawn - base_floors).max(6);
    if real {
        // The base is a real height, not a count of window rows.
        z_podium = match base {
            Base::None => 0,
            Base::StonePlinth => 8,
            Base::RaisedPlaza => 12,
            Base::ShopFront | Base::MallScreen => 36,
            Base::Colonnade => 42,
            Base::GlassLobby => 48,
            Base::Parking => 60,
        };
        body_floors = (storeys_drawn - 1).max(6);
    }
    let z_top = z_podium + body_floors * floor;
    // The crown's height is exact: every top draws inside `z_crown` (the draw
    // caps itself there), so the sprite box, the test and the shadow all agree.
    let crown_h = if matches!(body, Body::Wedge) {
        0
    } else {
        match top {
        Top::FlatPlant | Top::VenueDeck => 11,
        Top::WaterTank => 11,
        Top::DecoSpire => ((z_top / 8).clamp(10, 20)) + 9,
        Top::PyramidCap => ((w.max(d) * 8.0) as i32 + 6).clamp(8, 18),
        Top::NeedleMast => ((z_top / 6).clamp(10, 24)) + 4,
        Top::Helipad => 4,
        Top::Lantern => 9,
        Top::OpenLattice => 15,
        Top::SlopedGlass => ((w.max(d) * 7.0) as i32 + 6).clamp(8, 16),
        Top::Ziggurat => 15,
        Top::RoofGarden => 4,
        Top::CoolingTowers => 12,
        Top::CrownRing => 4,
        Top::AntennaCluster => 22,
        Top::LightBox => 11,
        }
    };
    // The sprite box is 300 px: the body gives way before the crown, so the
    // tallest tower still draws inside its own height.
    let crown_h = render::worldscale::vy(crown_h);
    let z_top = z_top.min(if real { crate::catalogue::REAL_TOWER_BOX - 10 } else { 290 } - crown_h);
    let z_crown = z_top + crown_h;

    // The night look (round 2 item 3): most towers are windows only. A fifth
    // carry baked crown lamps in their own palette; the crowns that *are* lamps
    // (a lantern, a crown ring, a lit sign box) always light. A few modern glass
    // towers get a thin LED line up a corner.
    let lamp_like = matches!(top, Top::Lantern | Top::CrownRing | Top::LightBox);
    // Most towers are windows only: a lamp-shaped crown lights a little over
    // half the time, any other crown one time in eight.
    let lit_pct = if lamp_like { 55 } else { 12 };
    let crown_lights = color::hash_seed(seed, 0x91) % 100 < lit_pct;
    let crown_pal = (color::hash_seed(seed, 0x93) % 7) as u8;
    let glass_mat = matches!(
        material,
        Material::GlassBlue | Material::GlassGreen | Material::GlassGrey | Material::GlassBronze
    );
    let led_edge = glass_mat
        && matches!(
            facade,
            Facade::Curtain | Facade::VerticalFins | Facade::Diagrid | Facade::Exoskeleton | Facade::StripWindows
        )
        && color::hash_seed(seed, 0x95) % 4 == 0;

    let variant_id = (color::hash_seed(seed, 0xD1A6) % 6) as u8;
    let ornament = if matches!(facade, Facade::Balconies) {
        Ornament::Balconies
    } else if matches!(facade, Facade::PunchedStone | Facade::BrickTrim) && color::hash_seed(seed, 0x97) % 2 == 0 {
        Ornament::Cornice
    } else {
        Ornament::None
    };

    Design {
        era: ctx.era,
        family: Family::Tower,
        base,
        body,
        massing,
        facade,
        top,
        material,
        storeys: ctx.storeys,
        w,
        d,
        bw,
        bd,
        floor,
        z_podium,
        z_top,
        z_crown,
        seed,
        age: ctx.age,
        crown_lights,
        crown_pal,
        led_edge,
        // B73c's fields: a tower is a tower, not a house.
        civic: CivicKind::None,
        plan: Plan::Box,
        roof: RoofForm::Flat,
        roof_mat: RoofMat::Membrane,
        roof_tint: (color::hash_seed(seed, 0x99) % 16) as u8,
        finish: Finish::Panel,
        paint: (color::hash_seed(seed, 0x9B) % 12) as u8,
        trim: (color::hash_seed(seed, 0x9D) % 8) as u8,
        opening: OpeningStyle::Ribbon,
        ornament,
        variant_id,
        porch: 0,
        dormers: 0,
        bay: 0,
        chimney: 0,
        garage: 0,
        garden: 5,
        fence: 0,
        eaves: 0,
        pitch: 0,
        wall: 0,
        biome: ctx.biome,
        front: ctx.front,
        driveway: 0,
        venue: 0,
        shutters: None,
    }
}

/// How much a district builds in a material (D80 + B110: rich glass blues/teals,
/// warm bronze/champagne, crisp white/silver, plus classic brick/terracotta high-rises).
pub(crate) fn material_weight(style: BuildingStyle, m: Material) -> u32 {
    use Material::*;
    match style {
        // B299b: glass was 22 of 35 weight points in the glass district; the
        // ceiling cannot be met by a table that draws glass four times as often
        // as stone, so the weights now favour the solid walls and let the 45 %
        // budget be the thing that decides how much glass a downtown wears.
        BuildingStyle::ModernGlass => match m {
            GlassBlue => 5,
            GlassGreen => 5,
            GlassGrey => 2,
            GlassBronze => 3,
            SilverSteel => 3,
            WhitePanel => 3,
            BlackGranite => 2,
            Champagne => 2,
            Bronze => 2,
            Copper => 1,
            Limestone => 3,
            Concrete => 3,
            Terracotta => 3,
            Sandstone => 2,
            RedBrick | BuffBrick => 2,
            _ => 1,
        },
        BuildingStyle::HighEnd => match m {
            Limestone => 4,
            Champagne => 4,
            WhitePanel => 4,
            Sandstone => 3,
            SilverSteel => 3,
            GlassBlue => 3,
            GlassGreen | GlassBronze => 2,
            Copper | Bronze | BuffBrick | BlackGranite => 2,
            _ => 1,
        },
        BuildingStyle::BrickMainStreet => match m {
            RedBrick => 6,
            BuffBrick => 5,
            Brownstone => 3,
            Limestone => 2,
            Sandstone => 3,
            Copper => 1,
            _ => 1,
        },
        BuildingStyle::European => match m {
            Sandstone => 5,
            Limestone => 4,
            BuffBrick => 3,
            RedBrick => 3,
            Copper => 2,
            Champagne => 2,
            _ => 1,
        },
        BuildingStyle::Industrial => match m {
            RedBrick => 4,
            Concrete => 4,
            SilverSteel => 3,
            Bronze => 2,
            BlackGranite => 2,
            _ => 1,
        },
        BuildingStyle::NewEngland | BuildingStyle::Suburban => match m {
            RedBrick | WhitePanel => 4,
            BuffBrick | Limestone | Sandstone => 3,
            Concrete => 1,
            _ => 1,
        },
    }
}

pub(crate) fn pick_material(seed: u64, style: BuildingStyle, era: Era, facade: Facade) -> Material {
    let all = materials(style, era);
    let weighted: Vec<(Material, u32)> = all
        .iter()
        .copied()
        .filter(|m| wears(facade, *m))
        .map(|m| (m, material_weight(style, m)))
        .collect();
    if weighted.is_empty() {
        let flat: Vec<(Material, u32)> = all.iter().map(|m| (*m, 1)).collect();
        return wpick(seed, 61, &flat);
    }
    wpick(seed, 61, &weighted)
}

pub(crate) fn pick_top(seed: u64, ctx: &Ctx, m: Material, body: Body) -> Top {
    let list = tops(ctx.style, m, body, ctx.storeys);
    if list.is_empty() {
        Top::FlatPlant
    } else {
        wpick(seed, 51, &list)
    }
}

// -----------------------------------------------------------------------------
// Spec glue: a generated design, the neighbour triple, and the nudge
// -----------------------------------------------------------------------------

/// The generated design for a spec, or `None` when it is hand-made art (a
/// landmark, or one of the catalogue's rare signature towers).
pub fn design_of(spec: &BuildingSpec) -> Option<Design> {
    use BuildingType as T;
    if spec.function == BuildingFunction::Landmark {
        return None;
    }
    // An explicit hand-made archetype is signature art and draws itself;
    // `*Generated` (the catalogue's own name for "from the kit") is ours.
    let generated = match spec.building_type {
        None
        | Some(T::TowerGenerated)
        | Some(T::HouseGenerated)
        | Some(T::TownhouseGenerated)
        | Some(T::ShopGenerated)
        | Some(T::ApartmentGenerated)
        | Some(T::OfficeGenerated)
        | Some(T::IndustrialGenerated)
        | Some(T::CivicGenerated) => true,
        // The civic types keep their program and are generated (B73c §2).
        Some(T::CivicSchool)
        | Some(T::CivicFireStation)
        | Some(T::CivicLibrary)
        | Some(T::CivicTownHall)
        | Some(T::CivicHospital)
        | Some(T::CivicChurch) => true,
        Some(_) => false,
    };
    if !generated {
        return None;
    }
    let mut d = pick(&Ctx::of(spec));
    // B243 round 2: the theme the kit is drawing for dresses the design.
    crate::theme::shape(&mut d);
    Some(d)
}

/// The triple a touching neighbour must not share.
pub fn key_of(spec: &BuildingSpec) -> Option<DesignKey> {
    design_of(spec).map(|d| d.key())
}

/// The neighbour rule: if the design at `spec.seed` clashes (the caller says
/// which of the touching neighbours already wear that key), step the seed until
/// it does not. `None` means no change is needed (or none was found in a dozen
/// tries, in which case the caller keeps the lot as it is).
///
/// B299: `lots` uses [`nudge_seed_spread`] now, which also steps when the
/// district has worn a look out and has a fallback instead of giving up. This one
/// stays for the older neighbour tests and for callers that only have a yes/no
/// rule.
pub fn nudge_seed(spec: &BuildingSpec, mut clash: impl FnMut(DesignKey) -> bool) -> Option<u64> {
    if design_of(spec).is_none() {
        return None;
    }
    let base = Ctx::of(spec);
    if !clash(pick(&base).key()) {
        return None;
    }
    let mut seed = spec.seed;
    for step in 1..=40u64 {
        seed = seed
            .wrapping_add(0x9E37_79B9_7F4A_7C15)
            .rotate_left(7)
            .wrapping_add(step.wrapping_mul(0x517C_C1B7_2722_0A95));
        let mut c = base;
        c.seed = seed;
        if !clash(pick(&c).key()) {
            return Some(seed);
        }
    }
    None
}

/// As [`nudge_seed`], for B299's repeat rule: the design must not repeat its
/// [`VisualKey`] within reach of the lot or more often than a district allows
/// (`clash`). When no free variant turns up in `TRIES` steps the pick goes to the
/// best-scored one instead — `score` is (how many lots within reach already wear
/// the look, how many in the district do), lower is better, so a crowded
/// district first keeps a skin away from itself and only then spreads the count.
/// Ties go to the first step, so the result is a pure function of the seed and
/// the same answers. `None` means the lot keeps its seed.
pub fn nudge_seed_spread(
    spec: &BuildingSpec,
    mut clash: impl FnMut(DesignKey) -> bool,
    mut score: impl FnMut(DesignKey) -> (u16, u16),
) -> Option<u64> {
    const TRIES: u64 = 96;
    if design_of(spec).is_none() {
        return None;
    }
    let base = Ctx::of(spec);
    if !clash(pick(&base).key()) {
        return None;
    }
    let mut best: Option<((u16, u16), u64)> = None;
    let mut seed = spec.seed;
    for step in 1..=TRIES {
        seed = seed
            .wrapping_add(0x9E37_79B9_7F4A_7C15)
            .rotate_left(7)
            .wrapping_add(step.wrapping_mul(0x517C_C1B7_2722_0A95));
        let mut c = base;
        c.seed = seed;
        let k = pick(&c).key();
        if !clash(k) {
            return Some(seed);
        }
        let n = score(k);
        if best.is_none_or(|(bn, _)| n < bn) {
            best = Some((n, seed));
        }
    }
    best.map(|(_, seed)| seed)
}

/// B299a: step the seed until the drawn crown is anything but the plain flat
/// plant deck — a roof garden, a lantern, a ring, a spire, a ziggurat, a water
/// tank, or a pitched roof, which a block draws instead of a crown at all.
///
/// This exists because the neighbour rule has its own fallback: in a big district
/// every skin is worn out, the search hands back the least-worn one, and that can
/// be a flat deck again. When the district's tall skyline is at its flat-deck
/// ceiling the crown wins over the rare repeated skin (the two crowns differ
/// anyway, so the skin is not the same building).
pub fn nudge_crown(spec: &BuildingSpec) -> Option<u64> {
    nudge_tall(spec, |d| {
        !(d.top == Top::FlatPlant && (d.family == Family::Tower || d.roof == RoofForm::Flat))
    })
}

/// B299b: does a design read as a glass or metal curtain wall? That is what a
/// district's tall-lot ceiling counts. Stone, brick, precast concrete,
/// terracotta, dark bronze and white panel are the solid walls the brief wants
/// on the rest, so a bronze or white *punched* tower is not glass: the material
/// alone would misclassify it.
pub fn wall_glassy(key: &DesignKey) -> bool {
    let glass = matches!(
        key.material,
        Material::GlassBlue | Material::GlassGreen | Material::GlassGrey | Material::GlassBronze
    );
    let curtain = matches!(
        key.facade,
        Facade::Curtain | Facade::VerticalFins | Facade::Diagrid | Facade::Exoskeleton | Facade::Louvres
    );
    glass || curtain
}

/// B299b: step the seed until the design passes every tall-lot gate the caller
/// names (`ok`). The crown ceiling and the glass ceiling answer the same
/// question — "may this tall lot wear this look?" — so one walk serves both, and
/// a lot can never leave the flat deck by landing on a curtain wall (or the
/// other way round). `None` keeps the lot's own seed.
pub fn nudge_tall(spec: &BuildingSpec, mut ok: impl FnMut(&Design) -> bool) -> Option<u64> {
    const TRIES: u64 = 96;
    if design_of(spec).is_none() {
        return None;
    }
    let base = Ctx::of(spec);
    let mut seed = spec.seed;
    for step in 1..=TRIES {
        seed = seed
            .wrapping_add(0x9E37_79B9_7F4A_7C15)
            .rotate_left(7)
            .wrapping_add(step.wrapping_mul(0x517C_C1B7_2722_0A95));
        let mut c = base;
        c.seed = seed;
        if ok(&pick(&c)) {
            return Some(seed);
        }
    }
    None
}

/// Draw a design into `sprite` at the sprite's anchor.
pub fn draw(spec: &BuildingSpec, d: &Design, light: &Light, sprite: &mut Sprite, ox: f32, oy: f32) {
    match d.family {
        Family::Tower => tower::draw(spec, d, light, sprite, ox, oy),
        _ => building::draw(spec, d, light, sprite, ox, oy),
    }
}
