//! B214: the curated species table (stage 1: Palearctic and Nearctic in full,
//! one city's worth of the other realms). Facts only, written from the
//! regional field guides named in each row's `source`; no range maps, images or
//! eBird Status & Trends data are copied (that licence forbids redistribution;
//! eBird was used by hand as a cross-check only).
//!
//! `months` is the *northern-hemisphere band* (bit 0 = January); south of the
//! equator `region::band_month` shifts it six months, so a Palearctic row
//! never needs a southern twin. Residents have all twelve bits.

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Realm {
    Palearctic,
    Nearctic,
    Neotropical,
    Afrotropical,
    Indomalayan,
    Australasian,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Biome {
    Urban,
    Forest,
    Coast,
    Wetland,
    Desert,
    Alpine,
    Tropical,
}

impl Biome {
    pub const fn bit(self) -> u8 {
        1 << (self as u8)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Flock {
    Solitary,
    Pair,
    Loose,
    /// Tight dusk roost swirl (starlings).
    Murmuration,
    /// V / echelon skein on passage (geese, cranes).
    Skein,
    Soaring,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Hours {
    Day,
    Dusk,
    Night,
    AllDay,
}

#[derive(Clone, Copy, Debug)]
pub struct Row {
    pub common: &'static str,
    pub plural: &'static str,
    pub sci: &'static str,
    pub realm: Realm,
    pub biomes: u8,
    pub months: u16,
    pub summer_visitor: bool,
    pub min_lat: Option<f64>,
    pub max_lat: Option<f64>,
    /// Body length, bill to tail tip (m).
    pub length_m: f32,
    /// Wingspan (m); 0 for non-flyers.
    pub wingspan_m: f32,
    /// Main body colour, drawn as an original sprite (not from field-guide art).
    pub colour: [u8; 3],
    pub flock: Flock,
    pub hours: Hours,
    pub source: &'static str,
    pub arrive_phrase: &'static str,
}

const fn bm(b: &[Biome]) -> u8 {
    let mut m = 0u8;
    let mut i = 0;
    while i < b.len() {
        m |= b[i].bit();
        i += 1;
    }
    m
}

/// Inclusive month span, 0 = Jan, wrapping (Oct..Feb = 9,1).
const fn span(a: u32, b: u32) -> u16 {
    let mut m = 0u16;
    let mut x = a;
    loop {
        m |= 1 << x;
        if x == b {
            break;
        }
        x = (x + 1) % 12;
    }
    m
}
const YEAR: u16 = 0x0FFF;

use Biome::*;
use Flock::*;
use Hours::*;
use Realm::*;

const SVEN: &str = "Svensson et al., Collins Bird Guide (2nd ed. 2009)";
const SIB: &str = "Sibley, The Sibley Guide to Birds (2nd ed. 2014); Cornell Birds of the World";
const PIZ: &str = "Pizzey & Knight, Field Guide to the Birds of Australia (9th ed.)";
const RID: &str = "Ridgely & Tudor, Birds of South America; Sigrist, Birds of Brazil";
const ROB: &str = "Robson, A Field Guide to the Birds of South-East Asia";
const MAM: &str = "Macdonald & Barrett, Collins Field Guide: Mammals of Britain & Europe; Kays & Wilson, Mammals of North America";

#[allow(clippy::too_many_arguments)]
const fn row(
    common: &'static str,
    plural: &'static str,
    sci: &'static str,
    realm: Realm,
    biomes: u8,
    months: u16,
    visitor: bool,
    length_m: f32,
    wingspan_m: f32,
    colour: [u8; 3],
    flock: Flock,
    hours: Hours,
    source: &'static str,
) -> Row {
    Row {
        common,
        plural,
        sci,
        realm,
        biomes,
        months,
        summer_visitor: visitor,
        min_lat: None,
        max_lat: None,
        length_m,
        wingspan_m,
        colour,
        flock,
        hours,
        source,
        arrive_phrase: " over the river",
    }
}

const fn lat(r: Row, min: Option<f64>, max: Option<f64>) -> Row {
    Row { min_lat: min, max_lat: max, ..r }
}

const URB: u8 = bm(&[Urban]);
const URB_F: u8 = bm(&[Urban, Forest]);
const URB_W: u8 = bm(&[Urban, Wetland, Coast]);
const WET: u8 = bm(&[Wetland, Coast]);
const COAST: u8 = bm(&[Coast]);
const ALL_T: u8 = bm(&[Urban, Forest, Coast, Wetland]);

pub static ROWS: &[Row] = &[
    // ---- Palearctic -------------------------------------------------------
    row("European robin", "robins", "Erithacus rubecula", Palearctic, bm(&[Urban, Forest]), YEAR, false, 0.14, 0.21, [190, 90, 50], Solitary, AllDay, SVEN),
    row("Common blackbird", "blackbirds", "Turdus merula", Palearctic, URB_F, YEAR, false, 0.25, 0.37, [30, 28, 28], Solitary, AllDay, SVEN),
    row("Common starling", "starlings", "Sturnus vulgaris", Palearctic, ALL_T, YEAR, false, 0.21, 0.38, [40, 38, 50], Murmuration, Dusk, SVEN),
    row("House sparrow", "house sparrows", "Passer domesticus", Palearctic, URB, YEAR, false, 0.15, 0.24, [130, 105, 80], Loose, Day, SVEN),
    row("Great tit", "great tits", "Parus major", Palearctic, URB_F, YEAR, false, 0.14, 0.23, [220, 200, 60], Pair, Day, SVEN),
    row("Eurasian magpie", "magpies", "Pica pica", Palearctic, URB_F, YEAR, false, 0.46, 0.56, [20, 20, 30], Loose, Day, SVEN),
    row("Feral pigeon", "pigeons", "Columba livia domestica", Palearctic, URB, YEAR, false, 0.33, 0.67, [120, 125, 140], Loose, Day, SVEN),
    row("Common wood pigeon", "wood pigeons", "Columba palumbus", Palearctic, URB_F, YEAR, false, 0.41, 0.77, [140, 140, 150], Loose, Day, SVEN),
    row("Carrion crow", "crows", "Corvus corone", Palearctic, URB_F, YEAR, false, 0.47, 0.98, [25, 25, 30], Loose, Day, SVEN),
    row("Barn swallow", "swallows", "Hirundo rustica", Palearctic, bm(&[Urban, Wetland, Coast, Forest]), span(3, 8), true, 0.19, 0.33, [30, 50, 90], Loose, Day, SVEN),
    row("House martin", "house martins", "Delichon urbicum", Palearctic, URB_W, span(4, 8), true, 0.13, 0.28, [25, 30, 60], Loose, Day, SVEN),
    row("Common swift", "swifts", "Apus apus", Palearctic, URB_W, span(4, 6), true, 0.17, 0.43, [45, 40, 38], Loose, Dusk, SVEN),
    row("Black-headed gull", "gulls", "Chroicocephalus ridibundus", Palearctic, bm(&[Urban, Coast, Wetland]), YEAR, false, 0.37, 0.90, [225, 225, 230], Loose, Day, SVEN),
    row("European herring gull", "herring gulls", "Larus argentatus", Palearctic, bm(&[Coast, Urban]), YEAR, false, 0.60, 1.40, [230, 230, 235], Loose, Day, SVEN),
    lat(row("Glaucous gull", "glaucous gulls", "Larus hyperboreus", Palearctic, bm(&[Coast]), span(9, 2), false, 0.64, 1.50, [235, 235, 235], Solitary, Day, SVEN), Some(60.0), None),
    lat(row("Arctic tern", "Arctic terns", "Sterna paradisaea", Palearctic, COAST, span(3, 8), true, 0.34, 0.80, [235, 235, 240], Loose, Day, SVEN), Some(54.0), None),
    row("Mallard", "mallards", "Anas platyrhynchos", Palearctic, WET, YEAR, false, 0.58, 0.90, [70, 110, 80], Pair, AllDay, SVEN),
    row("Mute swan", "swans", "Cygnus olor", Palearctic, WET, YEAR, false, 1.50, 2.10, [245, 245, 245], Pair, Day, SVEN),
    row("Grey heron", "herons", "Ardea cinerea", Palearctic, WET, YEAR, false, 0.95, 1.85, [150, 160, 170], Solitary, Day, SVEN),
    row("Greylag goose", "greylag geese", "Anser anser", Palearctic, WET, YEAR, false, 0.80, 1.65, [150, 140, 125], Skein, Day, SVEN),
    row("Common crane", "cranes", "Grus grus", Palearctic, bm(&[Wetland]), span(2, 3) | span(9, 10), true, 1.15, 2.30, [150, 150, 155], Skein, Day, SVEN),
    row("Eurasian sparrowhawk", "sparrowhawks", "Accipiter nisus", Palearctic, URB_F, YEAR, false, 0.34, 0.65, [110, 110, 125], Solitary, Day, SVEN),
    row("Common buzzard", "buzzards", "Buteo buteo", Palearctic, bm(&[Forest, Wetland]), YEAR, false, 0.54, 1.20, [110, 85, 65], Soaring, Day, SVEN),
    row("Red kite", "red kites", "Milvus milvus", Palearctic, bm(&[Forest, Urban]), YEAR, false, 0.62, 1.65, [150, 85, 55], Soaring, Day, SVEN),
    row("Tawny owl", "tawny owls", "Strix aluco", Palearctic, URB_F, YEAR, false, 0.38, 0.95, [120, 95, 70], Solitary, Night, SVEN),
    row("Eurasian wren", "wrens", "Troglodytes troglodytes", Palearctic, URB_F, YEAR, false, 0.10, 0.16, [130, 100, 75], Solitary, AllDay, SVEN),
    row("Common kingfisher", "kingfishers", "Alcedo atthis", Palearctic, bm(&[Wetland]), YEAR, false, 0.17, 0.25, [40, 140, 190], Solitary, Day, SVEN),
    row("Eurasian oystercatcher", "oystercatchers", "Haematopus ostralegus", Palearctic, COAST, YEAR, false, 0.43, 0.82, [20, 20, 25], Loose, Day, SVEN),
    row("Red fox (urban)", "foxes", "Vulpes vulpes", Palearctic, URB_F, YEAR, false, 0.70, 0.0, [190, 100, 45], Solitary, Dusk, MAM),
    row("Grey squirrel (UK)", "grey squirrels", "Sciurus carolinensis", Palearctic, URB_F, YEAR, false, 0.27, 0.0, [130, 130, 130], Solitary, Day, MAM),
    row("Roe deer", "roe deer", "Capreolus capreolus", Palearctic, bm(&[Forest]), YEAR, false, 1.20, 0.0, [150, 105, 70], Pair, Dusk, MAM),
    // ---- Nearctic ---------------------------------------------------------
    row("Northern cardinal", "cardinals", "Cardinalis cardinalis", Nearctic, URB_F, YEAR, false, 0.22, 0.30, [190, 35, 40], Pair, Day, SIB),
    row("American robin", "robins", "Turdus migratorius", Nearctic, URB_F, YEAR, false, 0.25, 0.38, [150, 85, 50], Loose, Day, SIB),
    row("Blue jay", "blue jays", "Cyanocitta cristata", Nearctic, URB_F, YEAR, false, 0.27, 0.40, [70, 115, 190], Loose, Day, SIB),
    row("European starling", "starlings", "Sturnus vulgaris", Nearctic, ALL_T, YEAR, false, 0.21, 0.38, [40, 38, 50], Murmuration, Dusk, SIB),
    row("House sparrow (N. America)", "house sparrows", "Passer domesticus", Nearctic, URB, YEAR, false, 0.15, 0.24, [130, 105, 80], Loose, Day, SIB),
    row("Rock pigeon", "pigeons", "Columba livia", Nearctic, URB, YEAR, false, 0.33, 0.67, [120, 125, 140], Loose, Day, SIB),
    row("American crow", "crows", "Corvus brachyrhynchos", Nearctic, URB_F, YEAR, false, 0.45, 0.93, [20, 20, 25], Loose, Day, SIB),
    row("Canada goose", "geese", "Branta canadensis", Nearctic, bm(&[Wetland, Urban, Coast]), YEAR, false, 1.00, 1.60, [120, 105, 90], Skein, Day, SIB),
    row("Mallard (N. America)", "mallards", "Anas platyrhynchos", Nearctic, WET, YEAR, false, 0.58, 0.90, [70, 110, 80], Pair, AllDay, SIB),
    row("Ring-billed gull", "gulls", "Larus delawarensis", Nearctic, bm(&[Urban, Coast, Wetland]), YEAR, false, 0.46, 1.20, [230, 230, 235], Loose, Day, SIB),
    row("Barn swallow (N. America)", "swallows", "Hirundo rustica", Nearctic, bm(&[Urban, Wetland, Coast, Forest]), span(3, 8), true, 0.18, 0.32, [30, 50, 90], Loose, Day, SIB),
    row("Chimney swift", "chimney swifts", "Chaetura pelagica", Nearctic, URB_W, span(4, 8), true, 0.13, 0.30, [60, 58, 55], Loose, Dusk, SIB),
    row("Ruby-throated hummingbird", "hummingbirds", "Archilochus colubris", Nearctic, URB_F, span(4, 8), true, 0.09, 0.11, [60, 150, 90], Solitary, Day, SIB),
    row("Red-tailed hawk", "red-tailed hawks", "Buteo jamaicensis", Nearctic, bm(&[Forest, Urban, Wetland]), YEAR, false, 0.55, 1.30, [125, 90, 65], Soaring, Day, SIB),
    row("Turkey vulture", "turkey vultures", "Cathartes aura", Nearctic, bm(&[Forest, Desert, Urban]), span(2, 10), false, 0.70, 1.70, [60, 50, 50], Soaring, Day, SIB),
    row("Great blue heron", "herons", "Ardea herodias", Nearctic, WET, YEAR, false, 1.15, 1.80, [110, 130, 160], Solitary, Day, SIB),
    row("Sandhill crane", "sandhill cranes", "Antigone canadensis", Nearctic, bm(&[Wetland]), span(2, 3) | span(9, 10), true, 1.10, 1.90, [150, 150, 155], Skein, Day, SIB),
    row("Great horned owl", "great horned owls", "Bubo virginianus", Nearctic, URB_F, YEAR, false, 0.55, 1.40, [110, 90, 70], Solitary, Night, SIB),
    row("Raccoon", "raccoons", "Procyon lotor", Nearctic, URB_F, YEAR, false, 0.70, 0.0, [115, 110, 105], Solitary, Night, MAM),
    row("Eastern gray squirrel", "grey squirrels", "Sciurus carolinensis", Nearctic, URB_F, YEAR, false, 0.45, 0.0, [130, 130, 130], Solitary, Day, MAM),
    row("White-tailed deer", "deer", "Odocoileus virginianus", Nearctic, bm(&[Forest]), YEAR, false, 1.80, 0.0, [150, 110, 75], Pair, Dusk, MAM),
    // ---- Australasian -----------------------------------------------------
    row("Rainbow lorikeet", "lorikeets", "Trichoglossus moluccanus", Australasian, bm(&[Urban, Forest, Coast]), YEAR, false, 0.30, 0.46, [40, 160, 70], Loose, Day, PIZ),
    row("Australian white ibis", "ibis", "Threskiornis molucca", Australasian, bm(&[Urban, Wetland, Coast]), YEAR, false, 0.70, 1.20, [240, 240, 240], Loose, Day, PIZ),
    row("Sulphur-crested cockatoo", "cockatoos", "Cacatua galerita", Australasian, bm(&[Urban, Forest]), YEAR, false, 0.50, 0.95, [245, 245, 235], Loose, Day, PIZ),
    row("Welcome swallow", "welcome swallows", "Hirundo neoxena", Australasian, bm(&[Urban, Wetland, Coast]), YEAR, false, 0.15, 0.30, [30, 50, 90], Loose, Day, PIZ),
    row("Silver gull", "silver gulls", "Chroicocephalus novaehollandiae", Australasian, bm(&[Coast, Urban]), YEAR, false, 0.42, 0.95, [235, 235, 240], Loose, Day, PIZ),
    row("Australian magpie", "magpies", "Gymnorhina tibicen", Australasian, URB_F, YEAR, false, 0.40, 0.85, [30, 30, 35], Pair, Day, PIZ),
    row("Pacific black duck", "black ducks", "Anas superciliosa", Australasian, WET, YEAR, false, 0.55, 0.90, [95, 80, 60], Pair, AllDay, PIZ),
    row("Black swan", "black swans", "Cygnus atratus", Australasian, WET, YEAR, false, 1.25, 1.80, [30, 30, 34], Pair, Day, PIZ),
    row("Common brushtail possum", "possums", "Trichosurus vulpecula", Australasian, URB_F, YEAR, false, 0.50, 0.0, [130, 125, 115], Solitary, Night, "Menkhorst & Knight, Field Guide to the Mammals of Australia"),
    // ---- Neotropical ------------------------------------------------------
    row("Magnificent frigatebird", "frigatebirds", "Fregata magnificens", Neotropical, COAST, YEAR, false, 1.00, 2.30, [25, 25, 30], Soaring, Day, RID),
    row("Sayaca tanager", "tanagers", "Thraupis sayaca", Neotropical, URB_F, YEAR, false, 0.18, 0.28, [140, 160, 190], Pair, Day, RID),
    row("Kelp gull", "kelp gulls", "Larus dominicanus", Neotropical, bm(&[Coast, Urban]), YEAR, false, 0.58, 1.35, [240, 240, 242], Loose, Day, RID),
    row("Black vulture", "black vultures", "Coragyps atratus", Neotropical, bm(&[Urban, Forest, Coast]), YEAR, false, 0.62, 1.45, [30, 30, 32], Soaring, Day, RID),
    row("Capybara", "capybaras", "Hydrochoerus hydrochaeris", Neotropical, bm(&[Wetland]), YEAR, false, 1.10, 0.0, [120, 95, 70], Loose, Dusk, "Emmons & Feer, Neotropical Rainforest Mammals"),
    // ---- Indomalayan ------------------------------------------------------
    row("Javan myna", "mynas", "Acridotheres javanicus", Indomalayan, bm(&[Urban, Tropical]), YEAR, false, 0.25, 0.42, [60, 60, 65], Loose, Day, ROB),
    row("Olive-backed sunbird", "sunbirds", "Cinnyris jugularis", Indomalayan, bm(&[Urban, Tropical]), YEAR, false, 0.11, 0.16, [160, 160, 60], Pair, Day, ROB),
];
