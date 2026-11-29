//! B223 (D185): the world recipe. One seeded roll per world that says what the
//! land is made of: the primary landform, up to two secondary features, the
//! water, the relief, and slots that the later variety briefs fill (layout
//! B229, style set B230, mood B228).
//!
//! The recipe is decided once, saved with the world, and read by the
//! generator. A world without one (every save written before B223, and every
//! caller of the old `generate*` entry points) gets [`WorldRecipe::legacy`],
//! which tells the generator to run the pre-B223 pipeline unchanged, so those
//! worlds load byte for byte as they always did.

use crate::biome::Biome;
use crate::rng::Rng;
use crate::tiles::TileMap;
use crate::types::WaterLayout;

/// The recipe format. 0 = legacy (the pre-B223 generator), 1 = B223 stage 1.
pub const RECIPE_VERSION: u8 = 1;

/// The bytes a recipe takes in a save (after a one-byte length).
pub const RECIPE_BYTES: usize = 19;

/// A recipe written before the `form` byte (B223 round 2): it reads with `form = 0`.
const RECIPE_BYTES_V1: usize = 17;

/// A recipe written before the `land_seed` byte (B302): it reads with
/// `land_seed = 0`, so the world keeps the terrain it was generated with.
const RECIPE_BYTES_V2: usize = 18;

/// The world's primary landform.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Landform {
    /// The pre-B223 generator: hills lifted toward an edge, one river, maybe a lake.
    Legacy,
    /// A rolling plain: the old look, now about one world in ten.
    Plain,
    /// Ridge lines with peaks and passes at the back and the sides.
    Mountains,
    /// A V or U valley, the city on the floor (stage 2).
    Valley,
    /// A river cut deep through layered rock, the city on the rim.
    Canyon,
    /// The sea along one side: beach or cliff, headlands and bays.
    Coast,
    /// Two to five islands across straits (stage 2).
    Islands,
    /// A plateau with an escarpment edge (stage 2).
    Plateau,
    /// A river fanning into distributaries where it meets still water.
    Delta,
    /// A lake district: three to eight lakes joined by short rivers (stage 2).
    Lakes,
}

impl Landform {
    pub const ALL: [Landform; 10] = [
        Landform::Legacy,
        Landform::Plain,
        Landform::Mountains,
        Landform::Valley,
        Landform::Canyon,
        Landform::Coast,
        Landform::Islands,
        Landform::Plateau,
        Landform::Delta,
        Landform::Lakes,
    ];

    /// The landforms the generator can build today (B223 stage 1). The roll
    /// only picks from these; stage 2 widens the list.
    pub const BUILT: [Landform; 5] =
        [Landform::Plain, Landform::Mountains, Landform::Canyon, Landform::Coast, Landform::Delta];

    pub fn code(self) -> u8 {
        Landform::ALL.iter().position(|l| *l == self).unwrap() as u8
    }

    pub fn from_code(c: u8) -> Option<Landform> {
        Landform::ALL.get(c as usize).copied()
    }

    pub fn name(self) -> &'static str {
        match self {
            Landform::Legacy => "legacy",
            Landform::Plain => "plain",
            Landform::Mountains => "mountains",
            Landform::Valley => "valley",
            Landform::Canyon => "canyon",
            Landform::Coast => "coast",
            Landform::Islands => "islands",
            Landform::Plateau => "plateau",
            Landform::Delta => "delta",
            Landform::Lakes => "lakes",
        }
    }

    pub fn is_built(self) -> bool {
        self == Landform::Legacy || Landform::BUILT.contains(&self)
    }
}

/// A secondary feature (0-2 per world, land permitting).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Feature {
    Waterfall,
    Oxbow,
    SeaStack,
    LoneButte,
    CraterLake,
    RiverIsland,
    Gorge,
    HotSpring,
}

impl Feature {
    pub const ALL: [Feature; 8] = [
        Feature::Waterfall,
        Feature::Oxbow,
        Feature::SeaStack,
        Feature::LoneButte,
        Feature::CraterLake,
        Feature::RiverIsland,
        Feature::Gorge,
        Feature::HotSpring,
    ];

    pub fn code(self) -> u8 {
        1 + Feature::ALL.iter().position(|f| *f == self).unwrap() as u8
    }

    pub fn from_code(c: u8) -> Option<Feature> {
        if c == 0 { None } else { Feature::ALL.get(c as usize - 1).copied() }
    }

    pub fn name(self) -> &'static str {
        match self {
            Feature::Waterfall => "waterfall",
            Feature::Oxbow => "oxbow lake",
            Feature::SeaStack => "sea stacks",
            Feature::LoneButte => "lone butte",
            Feature::CraterLake => "crater lake",
            Feature::RiverIsland => "river island",
            Feature::Gorge => "gorge",
            Feature::HotSpring => "hot spring",
        }
    }
}

/// How the rivers run.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum RiverStyle {
    /// Single channel in loops (wavelength ~10-14x the channel width).
    Meandering,
    /// Many threads round gravel bars on a steep plain.
    Braided,
    /// Narrow and straight between rock walls.
    StraightCut,
}

impl RiverStyle {
    const ALL: [RiverStyle; 3] = [RiverStyle::Meandering, RiverStyle::Braided, RiverStyle::StraightCut];
    pub fn name(self) -> &'static str {
        match self {
            RiverStyle::Meandering => "meandering",
            RiverStyle::Braided => "braided",
            RiverStyle::StraightCut => "straight-cut",
        }
    }
}

/// A delta's plan form (the Nile's fan, the Mississippi's fingers, the Tiber's point).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum DeltaKind {
    Arcuate,
    BirdsFoot,
    Cuspate,
}

impl DeltaKind {
    const ALL: [DeltaKind; 3] = [DeltaKind::Arcuate, DeltaKind::BirdsFoot, DeltaKind::Cuspate];
    pub fn name(self) -> &'static str {
        match self {
            DeltaKind::Arcuate => "fan",
            DeltaKind::BirdsFoot => "bird's-foot",
            DeltaKind::Cuspate => "pointed",
        }
    }
}

/// How high and steep the land is overall.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash, PartialOrd, Ord)]
pub enum Relief {
    Flat,
    Rolling,
    Hilly,
    Mountainous,
}

impl Relief {
    const ALL: [Relief; 4] = [Relief::Flat, Relief::Rolling, Relief::Hilly, Relief::Mountainous];
    pub fn name(self) -> &'static str {
        match self {
            Relief::Flat => "flat",
            Relief::Rolling => "rolling",
            Relief::Hilly => "hilly",
            Relief::Mountainous => "mountainous",
        }
    }
}

/// The world's water.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub struct Water {
    /// Rivers on the map: the main river plus tributaries (1..=3).
    pub rivers: u8,
    pub style: RiverStyle,
    /// A lake on the main river's course (filled to its spill level).
    pub lake: bool,
    /// The sea's side of the screen: -1 left, +1 right, 0 no sea.
    pub coast: i8,
    /// Islands offshore (0 except island worlds; stage 2).
    pub islands: u8,
    /// A delta's shape (read only by delta worlds).
    pub delta: DeltaKind,
}

impl Water {
    pub fn sea(&self) -> bool {
        self.coast != 0
    }
}

/// One roll per world (D185).
#[derive(Clone, PartialEq, Eq, Debug, Hash)]
pub struct WorldRecipe {
    /// [`RECIPE_VERSION`] when rolled; 0 for a legacy world.
    pub version: u8,
    pub land: Biome,
    pub landform: Landform,
    /// Up to two secondary features.
    pub features: Vec<Feature>,
    pub water: Water,
    pub relief: Relief,
    /// A rare combination for this land (D185 "with surprises", ~1 in 10).
    pub rare: bool,
    /// Slots for the later variety briefs (0 = not chosen yet).
    pub layout: u8,
    pub style_set: u8,
    pub mood: u8,
    /// B223 round 2: how this world's landform is arranged, so two worlds of
    /// one landform are laid out differently (Round 2 item 3). The generator
    /// reads its bits per landform; a canyon reads bit 0 as "the city on the
    /// floor" (1) or "on the rim" (0). Rolled last, so no other field moves.
    pub form: u8,
    /// B302: 1 when the land is mixed into the terrain seed, so one seed gives
    /// different rivers and hills on every land. 0 = the pre-B302 terrain (the
    /// same hills on every land), which is what every world generated before
    /// this change was built from — an old save loads its own terrain.
    pub land_seed: u8,
}

/// Landform weights per land (stage 1 set), and the combinations that never
/// happen there (a salt flat has no fjord).
fn weights(land: Biome) -> [(Landform, u32); 5] {
    use Landform::*;
    match land {
        Biome::Temperate => [(Plain, 2), (Mountains, 3), (Canyon, 2), (Coast, 3), (Delta, 2)],
        Biome::Desert => [(Plain, 1), (Mountains, 2), (Canyon, 6), (Coast, 1), (Delta, 0)],
        Biome::Tundra => [(Plain, 1), (Mountains, 4), (Canyon, 0), (Coast, 3), (Delta, 1)],
        Biome::Tropical => [(Plain, 1), (Mountains, 2), (Canyon, 1), (Coast, 4), (Delta, 3)],
        Biome::Alpine => [(Plain, 0), (Mountains, 6), (Canyon, 3), (Coast, 0), (Delta, 0)],
        Biome::Savanna => [(Plain, 4), (Mountains, 1), (Canyon, 2), (Coast, 1), (Delta, 2)],
        Biome::Swamp => [(Plain, 2), (Mountains, 0), (Canyon, 0), (Coast, 2), (Delta, 6)],
        Biome::Lagoon => [(Plain, 0), (Mountains, 0), (Canyon, 0), (Coast, 6), (Delta, 3)],
        Biome::Islands => [(Plain, 0), (Mountains, 1), (Canyon, 0), (Coast, 7), (Delta, 1)],
        Biome::Highlands => [(Plain, 2), (Mountains, 3), (Canyon, 2), (Coast, 2), (Delta, 0)],
        _ => [(Plain, 2), (Mountains, 3), (Canyon, 2), (Coast, 3), (Delta, 2)],
    }
}

/// Weight-0 landforms that are still *possible* on a land, as a rare roll
/// (a delta in the desert is the Nile; a fjord coast in the Alps; a canyon cut
/// through tundra). Anything not listed (mountains in a swamp) never happens.
fn rare_landforms(land: Biome) -> &'static [Landform] {
    use Landform::*;
    match land {
        Biome::Desert => &[Delta],
        Biome::Tundra => &[Canyon],
        Biome::Alpine => &[Coast, Delta],
        Biome::Lagoon => &[Plain],
        Biome::Islands => &[Plain],
        Biome::Highlands => &[Delta],
        Biome::Swamp => &[],
        _ => &[],
    }
}

/// Features a land and landform allow (in preference order), and those that
/// are a surprise there.
fn feature_pool(land: Biome, lf: Landform, water: &Water) -> (Vec<Feature>, Vec<Feature>) {
    use Feature::*;
    let mut common = Vec::new();
    let mut rare = Vec::new();
    match lf {
        Landform::Mountains => common.extend([Waterfall, Gorge, CraterLake]),
        Landform::Canyon => common.extend([Waterfall, LoneButte, RiverIsland]),
        Landform::Coast => common.extend([SeaStack, RiverIsland]),
        Landform::Delta => common.extend([RiverIsland, Oxbow]),
        Landform::Plain => common.extend([Oxbow, RiverIsland, LoneButte]),
        _ => {}
    }
    if water.style == RiverStyle::Meandering && !common.contains(&Oxbow) && lf != Landform::Canyon {
        common.push(Oxbow);
    }
    match land {
        Biome::Desert | Biome::Savanna => {
            if !common.contains(&LoneButte) {
                common.push(LoneButte);
            }
        }
        Biome::Tundra | Biome::Alpine | Biome::Highlands => {
            common.push(HotSpring);
        }
        _ => rare.push(HotSpring),
    }
    if !common.contains(&CraterLake) && !matches!(land, Biome::Swamp | Biome::Lagoon) {
        rare.push(CraterLake);
    }
    // A swamp has no rock to fall over or stand up.
    if matches!(land, Biome::Swamp) {
        common.retain(|f| !matches!(f, Waterfall | LoneButte | Gorge | SeaStack));
        rare.retain(|f| !matches!(f, Waterfall | LoneButte | Gorge | SeaStack));
    }
    (common, rare)
}

impl WorldRecipe {
    /// The recipe of a world built by the pre-B223 generator. Everything but the
    /// version and the land is descriptive only (read from the map when there is
    /// one, see [`WorldRecipe::describe_legacy`]).
    pub fn legacy(land: Biome) -> WorldRecipe {
        WorldRecipe {
            version: 0,
            land,
            landform: Landform::Legacy,
            features: Vec::new(),
            water: Water {
                rivers: 1,
                style: RiverStyle::Meandering,
                lake: false,
                coast: 0,
                islands: 0,
                delta: DeltaKind::Arcuate,
            },
            relief: Relief::Hilly,
            rare: false,
            layout: 0,
            style_set: 0,
            mood: 0,
            form: 0,
            // B302: a legacy recipe is what an *old* world loads with, so it
            // keeps the shared terrain it was generated with. A new world's map
            // says 1 for itself (see `terrain_gen::generate_checked`).
            land_seed: 0,
        }
    }

    /// A legacy world's recipe, filled in from what the map already has (an old
    /// save gets this). The generator still runs the old pipeline for it.
    /// B302: `land_seed` is left 0 here; the generator stamps the world it
    /// actually built (a new world says 1).
    pub fn describe_legacy(map: &TileMap) -> WorldRecipe {
        let mut r = WorldRecipe::legacy(map.biome);
        r.water.lake = map.lake.is_some();
        r.water.coast = map.ocean.as_ref().map(|o| o.side).unwrap_or(0);
        r.landform = Landform::Legacy;
        if map.layout == WaterLayout::Delta {
            r.water.delta = DeltaKind::Arcuate;
        }
        r
    }

    pub fn is_legacy(&self) -> bool {
        self.version == 0 || self.landform == Landform::Legacy
    }

    /// The roll (D185): one per world, from the seed. `land` is the world's land
    /// when the caller already knows it (a `--biome`, a rebirth's next land).
    pub fn roll(seed: u64, land: Option<Biome>) -> WorldRecipe {
        let land = match land {
            Some(b) if b.is_live() => b,
            _ => Biome::pick(seed),
        };
        let mut rng = Rng::new(seed ^ 0x5245_4349_5045_0001);
        let rare_roll = rng.chance(0.10);
        let ws = weights(land);
        let total: u32 = ws.iter().map(|w| w.1).sum();
        let mut landform = Landform::Plain;
        let mut r = rng.usize(total.max(1) as usize) as u32;
        for (l, w) in ws {
            if r < w {
                landform = l;
                break;
            }
            r -= w;
        }
        // A rare roll: a landform this land almost never has, else a surprising
        // feature (see below).
        let mut rare = false;
        let rl = rare_landforms(land);
        if rare_roll && !rl.is_empty() && rng.chance(0.5) {
            landform = *rng.pick(rl);
            rare = true;
        }
        let relief = match landform {
            Landform::Mountains => {
                if rng.chance(0.7) { Relief::Mountainous } else { Relief::Hilly }
            }
            Landform::Canyon => Relief::Hilly,
            Landform::Coast => {
                if rng.chance(0.5) { Relief::Hilly } else { Relief::Rolling }
            }
            Landform::Delta => Relief::Flat,
            _ => {
                if rng.chance(0.5) { Relief::Rolling } else { Relief::Flat }
            }
        };
        let gravelly = matches!(land, Biome::Tundra | Biome::Alpine | Biome::Highlands);
        let style = match landform {
            Landform::Canyon => RiverStyle::StraightCut,
            Landform::Mountains => {
                if rng.chance(if gravelly { 0.55 } else { 0.30 }) {
                    RiverStyle::Braided
                } else if rng.chance(0.5) {
                    RiverStyle::StraightCut
                } else {
                    RiverStyle::Meandering
                }
            }
            Landform::Delta => RiverStyle::Meandering,
            _ => {
                if rng.chance(if gravelly { 0.35 } else { 0.12 }) { RiverStyle::Braided } else { RiverStyle::Meandering }
            }
        };
        let side: i8 = if rng.chance(0.5) { -1 } else { 1 };
        let coast = match landform {
            Landform::Coast => side,
            // A delta builds into still water: the sea most of the time, a big lake
            // otherwise.
            Landform::Delta => {
                if rng.chance(0.7) { side } else { 0 }
            }
            _ => 0,
        };
        let lake = match landform {
            Landform::Delta => coast == 0,
            Landform::Mountains => rng.chance(0.40),
            Landform::Canyon => rng.chance(0.15),
            Landform::Coast => rng.chance(0.25),
            _ => rng.chance(0.5),
        };
        let rivers = match landform {
            Landform::Delta => 1 + rng.chance(0.3) as u8,
            Landform::Canyon => 1 + rng.chance(0.45) as u8,
            Landform::Mountains => 1 + rng.chance(0.6) as u8 + rng.chance(0.2) as u8,
            _ => 1 + rng.chance(0.5) as u8,
        };
        let delta = *rng.pick(&DeltaKind::ALL);
        let water = Water { rivers, style, lake, coast, islands: 0, delta };

        // Features: 0-2 from the land's pool; a rare roll that did not change the
        // landform brings a surprise feature instead.
        let (common, rare_pool) = feature_pool(land, landform, &water);
        let mut features = Vec::new();
        let n = match rng.usize(10) {
            0..=2 => 0,
            3..=7 => 1,
            _ => 2,
        };
        let mut pool = common.clone();
        for _ in 0..n {
            if pool.is_empty() {
                break;
            }
            let f = pool.remove(rng.usize(pool.len()));
            features.push(f);
        }
        if rare_roll && !rare {
            if !rare_pool.is_empty() {
                let f = *rng.pick(&rare_pool);
                if features.len() >= 2 {
                    features.pop();
                }
                features.push(f);
                rare = true;
            } else if water.rivers < 3 {
                // No surprise feature here: a river more than the land usually has.
                rare = true;
            }
        }
        let mut water = water;
        if rare_roll && rare && rare_pool.is_empty() && features.iter().all(|f| common.contains(f)) {
            water.rivers = (water.rivers + 1).min(3);
        }
        // The arrangement: the last draw, so every field above rolls as it did.
        let form = (rng.next_u64() >> 24) as u8;
        WorldRecipe {
            version: RECIPE_VERSION,
            land,
            landform,
            features,
            water,
            relief,
            rare,
            layout: 0,
            style_set: 0,
            mood: 0,
            form,
            // B302: a rolled world is a new world, so its legacy-pipeline lands
            // mix the land into the terrain seed. (The landform generator shapes
            // each landform from its own recipe and does not read this yet.)
            // B307 r7: only while `terrain_gen::MIX_LAND` is on (off for v0.4.0).
            land_seed: u8::from(crate::terrain_gen::MIX_LAND),
        }
    }

    /// A canyon world with the city on the canyon's floor (under the far wall)
    /// rather than on its rim (B223 round 2).
    pub fn canyon_floor(&self) -> bool {
        self.landform == Landform::Canyon && self.form & 1 == 1
    }

    pub fn has(&self, f: Feature) -> bool {
        self.features.contains(&f)
    }

    /// The bytes a save keeps ([`RECIPE_BYTES`] long).
    pub fn to_bytes(&self) -> [u8; RECIPE_BYTES] {
        let f = |i: usize| self.features.get(i).map(|f| f.code()).unwrap_or(0);
        [
            self.version,
            self.land.id(),
            self.landform.code(),
            self.features.len().min(2) as u8,
            f(0),
            f(1),
            self.water.rivers,
            RiverStyle::ALL.iter().position(|s| *s == self.water.style).unwrap() as u8,
            self.water.lake as u8,
            self.water.coast as u8,
            self.water.islands,
            DeltaKind::ALL.iter().position(|s| *s == self.water.delta).unwrap() as u8,
            Relief::ALL.iter().position(|s| *s == self.relief).unwrap() as u8,
            self.rare as u8,
            self.layout,
            self.style_set,
            self.mood,
            self.form,
            self.land_seed,
        ]
    }

    /// Read a recipe back; `None` when the bytes are not a recipe this build
    /// knows (a newer format, a corrupt file).
    pub fn from_bytes(b: &[u8]) -> Option<WorldRecipe> {
        if b.len() < RECIPE_BYTES_V1 || b[0] > RECIPE_VERSION {
            return None;
        }
        let nf = b[3].min(2) as usize;
        let mut features = Vec::new();
        for &c in &b[4..4 + nf] {
            features.push(Feature::from_code(c)?);
        }
        Some(WorldRecipe {
            version: b[0],
            land: Biome::from_id(b[1]),
            landform: Landform::from_code(b[2])?,
            features,
            water: Water {
                rivers: b[6].clamp(1, 3),
                style: *RiverStyle::ALL.get(b[7] as usize)?,
                lake: b[8] != 0,
                coast: (b[9] as i8).signum(),
                islands: b[10],
                delta: *DeltaKind::ALL.get(b[11] as usize)?,
            },
            relief: *Relief::ALL.get(b[12] as usize)?,
            rare: b[13] != 0,
            layout: b[14],
            style_set: b[15],
            mood: b[16],
            form: b.get(17).copied().unwrap_or(0),
            // B302: absent in a recipe written before this byte (≤ V2), which
            // means the world keeps the shared terrain it was built with.
            land_seed: if b.len() >= RECIPE_BYTES { b[18] } else { 0 },
        })
    }

    /// The chronicle's first line: where the city was founded (D185).
    pub fn describe(&self) -> String {
        let river = |n: u8, style: RiverStyle| -> String {
            let kind = match style {
                RiverStyle::Meandering => "a winding river",
                RiverStyle::Braided => "a braided river",
                RiverStyle::StraightCut => "a swift river",
            };
            if n >= 2 { format!("{kind} and its tributar{}", if n > 2 { "ies" } else { "y" }) } else { kind.to_string() }
        };
        let sea = |c: i8| if c < 0 { "the sea to the west" } else { "the sea to the east" };
        let mut s = match self.landform {
            Landform::Legacy => {
                if self.water.coast != 0 {
                    format!("Founded on the coast, by {} and {}", river(1, self.water.style), sea(self.water.coast))
                } else if self.water.lake {
                    "Founded in the hills, between a river and a lake".to_string()
                } else {
                    "Founded in the hills, beside a river".to_string()
                }
            }
            Landform::Plain => format!("Founded on an open plain, beside {}", river(self.water.rivers, self.water.style)),
            Landform::Mountains => format!(
                "Founded below the mountains, where {} {} down from the passes",
                river(self.water.rivers, self.water.style),
                if self.water.rivers >= 2 { "come" } else { "comes" }
            ),
            Landform::Valley => format!("Founded on a valley floor, beside {}", river(self.water.rivers, self.water.style)),
            Landform::Canyon if self.canyon_floor() => format!(
                "Founded on the floor of a canyon, under walls of banded rock, beside {}",
                river(self.water.rivers, self.water.style)
            ),
            Landform::Canyon => format!("Founded on the rim of a canyon cut by {}", river(self.water.rivers, self.water.style)),
            Landform::Coast => format!(
                "Founded on the coast, with {} and {}",
                sea(self.water.coast),
                river(self.water.rivers, self.water.style)
            ),
            Landform::Islands => "Founded on an island across the straits".to_string(),
            Landform::Plateau => "Founded on a plateau above an escarpment".to_string(),
            Landform::Delta => format!(
                "Founded on the {} delta of a wide river, where it meets {}",
                self.water.delta.name(),
                if self.water.coast != 0 { "the sea" } else { "a great lake" }
            ),
            Landform::Lakes => "Founded among the lakes".to_string(),
        };
        if self.water.lake && !matches!(self.landform, Landform::Legacy | Landform::Delta) {
            s.push_str(", near a lake");
        }
        if !self.features.is_empty() {
            // "with an oxbow lake", "with some sea stacks": the article has to
            // follow the feature's own name.
            let one = |f: Feature| -> String {
                let n = f.name();
                let art = if n.ends_with('s') && !n.ends_with("ss") {
                    "some"
                } else if "aeiou".contains(n.chars().next().unwrap_or(' ')) {
                    "an"
                } else {
                    "a"
                };
                format!("{art} {n}")
            };
            let names: Vec<String> = self.features.iter().map(|&f| one(f)).collect();
            s.push_str(&format!(", with {} nearby", names.join(" and ")));
        }
        s.push('.');
        s
    }

    /// A short label for sheets and logs: "canyon/desert straight-cut x2 +waterfall".
    pub fn label(&self) -> String {
        let lf = match self.landform {
            Landform::Canyon if self.canyon_floor() => "canyon-floor".to_string(),
            Landform::Canyon => "canyon-rim".to_string(),
            l => l.name().to_string(),
        };
        let mut s = format!(
            "{} / {} / {} r{}",
            lf,
            self.land.name(),
            self.water.style.name(),
            self.water.rivers
        );
        if self.water.coast != 0 {
            s.push_str(if self.water.coast < 0 { " sea-W" } else { " sea-E" });
        }
        if self.water.lake {
            s.push_str(" lake");
        }
        for f in &self.features {
            s.push_str(" +");
            s.push_str(f.name());
        }
        if self.rare {
            s.push_str(" [rare]");
        }
        s
    }

    /// How different two recipes are, 0 (same) .. ~1 (nothing shared). Used by
    /// the worlds sheet next to the picture difference.
    pub fn distance(&self, o: &WorldRecipe) -> f32 {
        let mut d = 0.0;
        if self.landform != o.landform {
            d += 0.40;
        }
        if self.land != o.land {
            d += 0.20;
        }
        // The arrangement: a canyon with the city on its floor is another
        // place from one with the city on its rim.
        if self.landform == o.landform && self.landform == Landform::Canyon && self.canyon_floor() != o.canyon_floor() {
            d += 0.15;
        }
        if self.water.coast.signum() != o.water.coast.signum() {
            d += 0.10;
        } else if self.water.coast != o.water.coast {
            d += 0.05;
        }
        if self.water.style != o.water.style {
            d += 0.08;
        }
        if self.water.lake != o.water.lake {
            d += 0.05;
        }
        if self.water.rivers != o.water.rivers {
            d += 0.04;
        }
        if self.relief != o.relief {
            d += 0.05;
        }
        let shared = self.features.iter().filter(|f| o.features.contains(f)).count();
        let total = self.features.len().max(o.features.len());
        if total > 0 {
            d += 0.08 * (1.0 - shared as f32 / total as f32);
        }
        d
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recipe_round_trips_through_bytes() {
        for seed in 0..400u64 {
            let r = WorldRecipe::roll(seed, None);
            let back = WorldRecipe::from_bytes(&r.to_bytes()).expect("reads back");
            assert_eq!(r, back, "seed {seed}");
        }
        let l = WorldRecipe::legacy(Biome::Desert);
        assert_eq!(WorldRecipe::from_bytes(&l.to_bytes()).unwrap(), l);
    }

    #[test]
    fn roll_is_deterministic_and_respects_the_land() {
        for seed in 0..2000u64 {
            let a = WorldRecipe::roll(seed, None);
            assert_eq!(a, WorldRecipe::roll(seed, None));
            assert!(a.landform.is_built(), "{seed}: {:?}", a.landform);
            assert!(a.features.len() <= 2);
            // A delta only where there is still water to build into.
            if a.landform == Landform::Delta {
                assert!(a.water.coast != 0 || a.water.lake, "{seed}");
            }
            if a.landform == Landform::Coast {
                assert!(a.water.coast != 0);
            }
            // Never: mountains or canyons in a swamp, a lagoon with mountains.
            if a.land == Biome::Swamp {
                assert!(!matches!(a.landform, Landform::Mountains | Landform::Canyon), "{seed}");
                assert!(!a.features.iter().any(|f| matches!(f, Feature::Waterfall | Feature::LoneButte)));
            }
        }
    }

    #[test]
    fn variety_mix_is_close_to_the_brief() {
        let n = 4000u64;
        let mut plain = 0;
        let mut rare = 0;
        let mut seen = std::collections::HashSet::new();
        for seed in 0..n {
            let r = WorldRecipe::roll(seed, None);
            if r.landform == Landform::Plain {
                plain += 1;
            }
            if r.rare {
                rare += 1;
            }
            seen.insert(r.landform);
        }
        let pf = plain as f32 / n as f32;
        let rf = rare as f32 / n as f32;
        assert!((0.05..=0.18).contains(&pf), "plain {pf}");
        assert!((0.06..=0.14).contains(&rf), "rare {rf}");
        for l in Landform::BUILT {
            assert!(seen.contains(&l), "{l:?} never rolled");
        }
    }

    /// Every founding line is a sentence with the article its words need:
    /// "an oxbow lake", "some sea stacks", never "a oxbow" or "a sea stacks".
    #[test]
    fn the_description_reads_as_a_sentence() {
        let vowel = |s: &str| "aeiou".contains(s.chars().next().unwrap_or(' '));
        let articles_ok = |d: &str| -> bool {
            let w: Vec<&str> = d.split_whitespace().collect();
            w.iter().enumerate().all(|(i, t)| {
                if *t != "a" && *t != "an" {
                    return true;
                }
                match w.get(i + 1) {
                    Some(next) => vowel(next) == (*t == "an"),
                    None => true,
                }
            })
        };
        let features_ok = |d: &str| -> bool {
            Feature::ALL.iter().all(|&f| {
                let n = f.name();
                let want = if n.ends_with('s') && !n.ends_with("ss") {
                    "some"
                } else if vowel(n) {
                    "an"
                } else {
                    "a"
                };
                !d.contains(&format!(" {n}")) || d.contains(&format!(" {want} {n}"))
            })
        };
        for seed in 0..50u64 {
            let d = WorldRecipe::roll(seed, None).describe();
            assert!(d.starts_with("Founded"), "{d}");
            assert!(d.ends_with('.'));
            assert!(articles_ok(&d), "{d}");
            assert!(features_ok(&d), "{d}");
        }
        // Every landform with every feature, alone and in a pair: a rare
        // combination the rolls above may never reach.
        for lf in Landform::ALL {
            for f in Feature::ALL {
                for pair in [vec![f], vec![f, Feature::HotSpring], vec![Feature::Oxbow, f]] {
                    let mut r = WorldRecipe::roll(3, Some(Biome::Temperate));
                    r.landform = lf;
                    r.features = pair;
                    let d = r.describe();
                    assert!(articles_ok(&d), "{d}");
                    assert!(features_ok(&d), "{d}");
                }
            }
        }
    }
}
