//! B243 (T145, D196/D197): themed worlds. About one world in seven wears a
//! genre theme instead of the realistic look. The city simulation underneath is
//! the same; a theme swaps what the world *wears*: building skins and heights,
//! set pieces (props), the colour grade, people's dress, the vehicles, the feed's
//! events and the world's name.
//!
//! **Original only** (D141/D196/D197, the repo is public): a theme evokes a
//! genre through its setting and tropes, never a specific work. No names,
//! characters, creatures, places, logos, crests, signature items, map layouts,
//! music or UI from any existing show, film or game. Every name here is built
//! from generic English or invented syllables, and `tests::no_borrowed_names`
//! checks every string the module can produce against an avoid-list.
//!
//! The theme is rolled once per world on its own hash stream (no other roll in
//! the generator moves), saved with the world as one byte ([`Theme::code`]),
//! and an older save loads as [`Theme::None`]. When the world recipe (B223,
//! T125) lands on master the byte becomes one of its slots.
//!
//! Stage 1 builds two themes: the fantasy kingdom and the neon megacity. The
//! others are listed (so their codes are fixed now) but never rolled until
//! their art exists ([`Theme::is_built`]).

use crate::biome::Biome;
use crate::rng::Rng;

/// The chance a new world is themed (D196: "about 1 in 6-8").
pub const THEMED_CHANCE: f32 = 1.0 / 7.0;

/// A world's theme.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash, Default)]
pub enum Theme {
    /// The realistic world (six worlds in seven).
    #[default]
    None,
    /// Concentric ring walls, gate districts, a wall-top garrison, farmland
    /// inside the rings, and rare giants testing the outer wall.
    WalledCity,
    /// A castle town and keep, windmills, forests, old ruins, one great tree,
    /// knights and markets; soft glows at night.
    FantasyKingdom,
    /// A tile-adventure market town: a bank hall, smithy, mines, fishing spots,
    /// a wizard's tower, adventurers training on chickens and small critters.
    AdventureRealm,
    /// Airships, brass towers, steam trains, gaslight, space-age chrome.
    Steampunk,
    /// A rainy neon megacity: signs, flying cars on sky lanes, holograms,
    /// night markets.
    NeonMegacity,
    /// Overgrown ruins being resettled over the week.
    Overgrown,
    /// A dusty boomtown: saloons, the railroad arriving, cattle drives.
    Frontier,
    /// Stilts and floating platforms over the sea.
    FloatingCity,
    /// Fog, crooked spires, lanterns, graveyards and bats.
    Gothic,
}

impl Theme {
    pub const ALL: [Theme; 10] = [
        Theme::None,
        Theme::WalledCity,
        Theme::FantasyKingdom,
        Theme::AdventureRealm,
        Theme::Steampunk,
        Theme::NeonMegacity,
        Theme::Overgrown,
        Theme::Frontier,
        Theme::FloatingCity,
        Theme::Gothic,
    ];

    /// The themes with art today. Only these are rolled. Stage 1 built the
    /// kingdom and the megacity; stage 3 adds the walled city and the
    /// adventure realm.
    pub const BUILT: [Theme; 6] = [
        Theme::FantasyKingdom,
        Theme::NeonMegacity,
        Theme::WalledCity,
        Theme::AdventureRealm,
        Theme::Steampunk,
        Theme::Overgrown,
    ];

    /// The save byte. Fixed forever: a new theme takes a new code.
    pub fn code(self) -> u8 {
        Theme::ALL.iter().position(|t| *t == self).unwrap() as u8
    }

    /// A save byte back to a theme. An unknown byte (a save from a newer build)
    /// reads as the realistic world, never as a panic.
    pub fn from_code(c: u8) -> Theme {
        Theme::ALL.get(c as usize).copied().unwrap_or(Theme::None)
    }

    pub fn is_themed(self) -> bool {
        self != Theme::None
    }

    /// The themes of the walled-town age: horses and carts instead of cars,
    /// lanterns instead of street lights, steep roofs, no motorway, no wires
    /// or masts, no glass towers (the kingdom, the walled city, the
    /// adventure realm).
    pub fn is_medieval(self) -> bool {
        matches!(self, Theme::FantasyKingdom | Theme::WalledCity | Theme::AdventureRealm)
    }

    /// Stage 4: the themes without motor traffic or modern street gear:
    /// carriages and carts on the roads, lanterns or gas lamps for street
    /// lights, no motorway, no wires, masts or panels, no rooftop venues
    /// (the three medieval themes, the brass city's carriage age and the
    /// resettled ruins, where nothing with an engine runs).
    pub fn is_horse_age(self) -> bool {
        self.is_medieval() || matches!(self, Theme::Steampunk | Theme::Overgrown)
    }

    /// Stage 4: the themes whose streets glow warm at night (a lantern or
    /// gas-lamp halo round every street lamp). The resettled ruins have no
    /// street lights at all: their light is the cooking fires.
    pub fn lamp_halos(self) -> bool {
        self.is_medieval() || self == Theme::Steampunk
    }

    pub fn is_built(self) -> bool {
        self == Theme::None || Theme::BUILT.contains(&self)
    }

    /// A short label for logs, the settings and the art bible.
    pub fn name(self) -> &'static str {
        match self {
            Theme::None => "realistic",
            Theme::WalledCity => "walled city",
            Theme::FantasyKingdom => "fantasy kingdom",
            Theme::AdventureRealm => "adventure realm",
            Theme::Steampunk => "brass city",
            Theme::NeonMegacity => "neon megacity",
            Theme::Overgrown => "resettled ruins",
            Theme::Frontier => "frontier",
            Theme::FloatingCity => "floating city",
            Theme::Gothic => "gothic",
        }
    }

    /// A command-line or env value (`fantasy`, `neon`, `none`, or a full name).
    pub fn parse(s: &str) -> Option<Theme> {
        let s = s.trim().to_ascii_lowercase().replace(['-', '_'], " ");
        let t = match s.as_str() {
            "none" | "realistic" | "off" => Theme::None,
            "walled" | "walled city" => Theme::WalledCity,
            "fantasy" | "kingdom" | "fantasy kingdom" => Theme::FantasyKingdom,
            "adventure" | "adventure realm" => Theme::AdventureRealm,
            "steampunk" | "steam" | "brass" | "brass city" => Theme::Steampunk,
            "neon" | "cyberpunk" | "neon megacity" | "megacity" => Theme::NeonMegacity,
            "overgrown" | "postapoc" | "ruins" | "resettled ruins" => Theme::Overgrown,
            "frontier" | "west" => Theme::Frontier,
            "floating" | "floating city" => Theme::FloatingCity,
            "gothic" | "spooky" => Theme::Gothic,
            _ => return None,
        };
        Some(t)
    }

    /// How well a theme sits on a land (0 = never). A castle kingdom wants green
    /// country. Round 2 (D212): a neon megacity rises only on plains or on a
    /// coast (`coast`: the sea is in the frame), never inland among mountains,
    /// moors, marsh or tundra, so it can read as a megacity.
    fn fit(self, land: Biome, coast: bool) -> u32 {
        match self {
            Theme::FantasyKingdom => match land {
                Biome::Temperate | Biome::Highlands | Biome::Alpine => 4,
                Biome::Tundra | Biome::Swamp | Biome::Mediterranean | Biome::Steppe => 2,
                Biome::Savanna | Biome::Tropical => 1,
                _ => 0,
            },
            // Stage 3: the ring walls stand on open plains and rolling
            // country, where giants can be seen coming from far off.
            Theme::WalledCity => match land {
                Biome::Temperate | Biome::Steppe => 4,
                Biome::Highlands | Biome::Mediterranean | Biome::Savanna => 2,
                Biome::Tundra | Biome::Alpine => 1,
                _ => 0,
            },
            // A market town with mines and fishing spots: green, hilly,
            // watered country.
            Theme::AdventureRealm => match land {
                Biome::Temperate | Biome::Highlands => 4,
                Biome::Alpine | Biome::Mediterranean | Biome::Lagoon | Biome::Islands => 2,
                Biome::Tundra | Biome::Swamp | Biome::Tropical | Biome::Savanna => 1,
                _ => 0,
            },
            // Stage 4: the brass city wants coal country and rivers: green,
            // hilly or cold land; never sand or swamp.
            Theme::Steampunk => match land {
                Biome::Temperate | Biome::Highlands => 4,
                Biome::Alpine | Biome::Tundra | Biome::Mediterranean | Biome::Steppe => 2,
                Biome::Lagoon | Biome::Savanna => 1,
                _ => 0,
            },
            // Stage 4: ruins go green fastest where it is warm and wet; a
            // frozen or mountain land keeps them bare and is left out.
            Theme::Overgrown => match land {
                Biome::Temperate | Biome::Tropical | Biome::Swamp => 4,
                Biome::Mediterranean | Biome::Savanna | Biome::Lagoon => 3,
                Biome::Desert | Biome::Steppe | Biome::Highlands | Biome::Islands => 2,
                _ => 0,
            },
            Theme::NeonMegacity => match land {
                // Coast lands and plains.
                Biome::Lagoon | Biome::Islands | Biome::Tropical => 4,
                Biome::Temperate | Biome::Mediterranean => 3,
                Biome::Savanna | Biome::Steppe | Biome::Desert => 3,
                // Mountains, moors, marsh, ice: only where the sea is.
                _ if coast => 3,
                _ => 0,
            },
            _ => 0,
        }
    }

    /// Is this land a megacity land without a coast (a plain or a coast land)?
    pub fn megacity_inland_ok(land: Biome) -> bool {
        Theme::NeonMegacity.fit(land, false) > 0
    }

    /// The roll for an inland world (no sea in the frame). See [`Theme::roll_on`].
    pub fn roll(seed: u64, land: Biome) -> Theme {
        Theme::roll_on(seed, land, false)
    }

    /// The roll (D196): one per world, from the seed, the land and whether the
    /// sea is in the frame, on a hash stream of its own. About one world in
    /// seven is themed; the theme is one of the built ones that fits the land.
    /// A land neither theme fits is never themed.
    pub fn roll_on(seed: u64, land: Biome, coast: bool) -> Theme {
        let mut rng = Rng::new(seed ^ 0x5448_454D_4500_0243);
        if !rng.chance(THEMED_CHANCE) {
            return Theme::None;
        }
        let ws: Vec<(Theme, u32)> = Theme::BUILT.iter().map(|&t| (t, t.fit(land, coast))).collect();
        let total: u32 = ws.iter().map(|w| w.1).sum();
        if total == 0 {
            return Theme::None;
        }
        let mut r = rng.usize(total as usize) as u32;
        for (t, w) in ws {
            if r < w {
                return t;
            }
            r -= w;
        }
        Theme::None
    }

    /// The world's name for a themed world (`None` for the realistic world,
    /// which keeps the land's own naming). Built from generic syllables.
    pub fn city_name(self, seed: u64) -> Option<String> {
        let mut rng = Rng::new(seed ^ 0x4E41_4D45_0243);
        match self {
            Theme::FantasyKingdom => {
                let a = *rng.pick(FANTASY_A);
                let b = *rng.pick(FANTASY_B);
                let place = format!("{a}{b}");
                let form = *rng.pick(&["Kingdom of {}", "{}", "Realm of {}", "{} Vale"]);
                Some(form.replace("{}", &place))
            }
            Theme::NeonMegacity => {
                let a = *rng.pick(NEON_A);
                let b = *rng.pick(NEON_B);
                let n = rng.range(2, 99);
                // A word on its own takes a capital ("Cipher Bay"); joined to the
                // first it does not ("New Voltcore").
                let cap: String = b[..1].to_ascii_uppercase() + &b[1..];
                let form = *rng.pick(&["{a} {B}", "{a}{b} {n}", "{a} {B} Ward", "New {a}{b}"]);
                Some(
                    form.replace("{a}", a)
                        .replace("{B}", &cap)
                        .replace("{b}", b)
                        .replace("{n}", &n.to_string()),
                )
            }
            Theme::WalledCity => {
                let a = *rng.pick(WALLED_A);
                let b = *rng.pick(WALLED_B);
                let place = format!("{a}{b}");
                let form = *rng.pick(&["{}", "{} Rings", "The Walls of {}", "{} Bastion"]);
                Some(form.replace("{}", &place))
            }
            Theme::AdventureRealm => {
                let a = *rng.pick(ADVENT_A);
                let b = *rng.pick(ADVENT_B);
                let place = format!("{a}{b}");
                let form = *rng.pick(&["{}", "{} Market", "{} Crossing", "Old {}"]);
                Some(form.replace("{}", &place))
            }
            Theme::Steampunk => {
                let a = *rng.pick(BRASS_A);
                let b = *rng.pick(BRASS_B);
                let place = format!("{a}{b}");
                let form = *rng.pick(&["{}", "{} Works", "Port {}", "{} Junction"]);
                Some(form.replace("{}", &place))
            }
            Theme::Overgrown => {
                let a = *rng.pick(RUIN_A);
                let b = *rng.pick(RUIN_B);
                let form = *rng.pick(&["{a} {B}", "New {a}", "{a}{b}", "Camp {a}"]);
                let cap: String = b[..1].to_ascii_uppercase() + &b[1..];
                Some(form.replace("{a}", a).replace("{B}", &cap).replace("{b}", b))
            }
            _ => None,
        }
    }

    /// The theme's kit: everything the renderer, the kit and the feed read.
    pub fn kit(self) -> &'static ThemeKit {
        match self {
            Theme::FantasyKingdom => &FANTASY,
            Theme::NeonMegacity => &NEON,
            Theme::WalledCity => &WALLED,
            Theme::AdventureRealm => &ADVENT,
            Theme::Steampunk => &BRASS,
            Theme::Overgrown => &RUINS,
            _ => &REALISTIC,
        }
    }
}

/// A set piece a theme places on open ground.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum PropKind {
    /// The kingdom's keep on its rise: curtain wall, round towers, banners.
    Keep,
    /// A post windmill with turning sails.
    Windmill,
    /// The one great tree, many times a common oak, with a soft glow at night.
    GreatTree,
    /// Broken arches and columns of an older stone age, half in the grass.
    Ruins,
    /// A standing stone ring with glowing runes of our own design at night.
    StoneRing,
    /// Covered market stalls with striped awnings.
    MarketStalls,
    /// A tall hologram pylon throwing a slowly turning figure of light.
    HoloPylon,
    /// A neon billboard on a steel frame.
    NeonBillboard,
    /// A night market: stalls under strings of lanterns.
    NightMarket,
    /// A landing pad for the flying cars, with a lit ring.
    SkyPad,
    /// Steam vents in the street grates (puffs per frame).
    SteamVent,
    /// Round 2: one tile of the kingdom's town wall (a ring the town builds
    /// round itself, and a bigger one when it outgrows it). A lane through it
    /// is a gate.
    Wall,
    /// Round 2: a paved plaza in the megacity's core with a hologram pylon in
    /// the middle and neon billboards at its back corners.
    NeonPlaza,
    /// Stage 3 (walled city): one tile of a great ring wall, twice the
    /// kingdom's town wall, with cannons on its walk and a garrison patrol.
    RingWall,
    /// Stage 3 (walled city): a walled field of crops inside the rings.
    Fields,
    /// Stage 3 (adventure realm): the bank hall, a stone hall with columns
    /// and a strongroom door.
    BankHall,
    /// Stage 3: the smithy, an open-fronted forge with an anvil.
    Smithy,
    /// Stage 3: the wizard's tower, tall and crooked, a lit window at the
    /// top and a glowing orb on its roof.
    WizardTower,
    /// Stage 3: the training field: a fenced paddock where adventurers
    /// spar with chickens and small critters (the critters are figures).
    TrainingField,
    /// Stage 3: a mine mouth in the hillside: timber props, a rail and a
    /// cart, ore heaps.
    Mine,
    /// Stage 3: a fishing spot: a little timber jetty out over the water.
    Jetty,
    /// Stage 4 (brass city): a tall brick clock tower dressed in brass, a
    /// plain dial (no numerals), gears turning on its open belfry.
    ClockTower,
    /// Stage 4: an airship mooring mast, a lattice tower with an airship
    /// moored at its head (the moored ship swings and bobs).
    AirshipMast,
    /// Stage 4: a gasworks: a gas holder inside its iron guide frame, a
    /// retort house and a chimney.
    Gasometer,
    /// Stage 4 (resettled ruins): the shell of an old tower block, vines up
    /// its face, broken floors; resettled over the week (scaffold, then
    /// gardens on its terraces, a wind rotor and lit rooms).
    RuinTower,
    /// Stage 4: a heap of rusted cars on cracked ground, stripped for parts.
    Wrecks,
    /// Stage 4: the salvage market: tarps on poles over trestle stalls,
    /// fire barrels, a water tank.
    SalvageMarket,
    /// Stage 4: the survivors' gardens: raised beds, a plastic tunnel, a
    /// rain tank and a scarecrow.
    Gardens,
}

impl PropKind {
    /// Footprint in tiles (square).
    pub fn size(self) -> i32 {
        match self {
            // Round 2: the keep and the market square are reserved by the sim
            // at their full size, so they grow in place (no jumping).
            PropKind::Keep | PropKind::MarketStalls => 4,
            PropKind::NeonPlaza | PropKind::NightMarket | PropKind::SkyPad => 3,
            PropKind::Fields | PropKind::BankHall | PropKind::TrainingField => 3,
            PropKind::GreatTree | PropKind::Ruins | PropKind::StoneRing => 2,
            PropKind::Smithy | PropKind::WizardTower | PropKind::Mine => 2,
            PropKind::ClockTower | PropKind::AirshipMast | PropKind::RuinTower | PropKind::Wrecks => 2,
            PropKind::Gasometer | PropKind::SalvageMarket | PropKind::Gardens => 3,
            _ => 1,
        }
    }

    /// Every kind, in code order (the code is saved in the sim's site lots).
    pub const ALL: [PropKind; 28] = [
        PropKind::Keep,
        PropKind::Windmill,
        PropKind::GreatTree,
        PropKind::Ruins,
        PropKind::StoneRing,
        PropKind::MarketStalls,
        PropKind::HoloPylon,
        PropKind::NeonBillboard,
        PropKind::NightMarket,
        PropKind::SkyPad,
        PropKind::SteamVent,
        PropKind::Wall,
        PropKind::NeonPlaza,
        PropKind::RingWall,
        PropKind::Fields,
        PropKind::BankHall,
        PropKind::Smithy,
        PropKind::WizardTower,
        PropKind::TrainingField,
        PropKind::Mine,
        PropKind::Jetty,
        PropKind::ClockTower,
        PropKind::AirshipMast,
        PropKind::Gasometer,
        PropKind::RuinTower,
        PropKind::Wrecks,
        PropKind::SalvageMarket,
        PropKind::Gardens,
    ];

    /// The save code. Fixed forever: a new kind takes a new code.
    pub fn code(self) -> u8 {
        PropKind::ALL.iter().position(|k| *k == self).unwrap() as u8
    }

    pub fn from_code(c: u8) -> Option<PropKind> {
        PropKind::ALL.get(c as usize).copied()
    }

    /// Does the town grow round it (in the middle of town), rather than it
    /// standing out in the country?
    pub fn in_town(self) -> bool {
        matches!(
            self,
            PropKind::Keep
                | PropKind::MarketStalls
                | PropKind::NeonPlaza
                | PropKind::NightMarket
                | PropKind::SkyPad
                | PropKind::BankHall
                | PropKind::Smithy
                | PropKind::WizardTower
                | PropKind::ClockTower
                | PropKind::AirshipMast
                | PropKind::SalvageMarket
        )
    }

    /// A wall tile (the kingdom's town wall or the walled city's ring wall):
    /// a lane may pass through it (a gate) and its neighbours make its shape.
    pub fn is_wall(self) -> bool {
        matches!(self, PropKind::Wall | PropKind::RingWall)
    }

    pub fn name(self) -> &'static str {
        match self {
            PropKind::Keep => "keep",
            PropKind::Windmill => "windmill",
            PropKind::GreatTree => "great tree",
            PropKind::Ruins => "ruins",
            PropKind::StoneRing => "stone ring",
            PropKind::MarketStalls => "market stalls",
            PropKind::HoloPylon => "hologram pylon",
            PropKind::NeonBillboard => "neon billboard",
            PropKind::NightMarket => "night market",
            PropKind::SkyPad => "sky pad",
            PropKind::SteamVent => "steam vent",
            PropKind::Wall => "town wall",
            PropKind::NeonPlaza => "neon plaza",
            PropKind::RingWall => "ring wall",
            PropKind::Fields => "walled fields",
            PropKind::BankHall => "bank hall",
            PropKind::Smithy => "smithy",
            PropKind::WizardTower => "wizard's tower",
            PropKind::TrainingField => "training field",
            PropKind::Mine => "mine",
            PropKind::Jetty => "fishing jetty",
            PropKind::ClockTower => "clock tower",
            PropKind::AirshipMast => "airship mast",
            PropKind::Gasometer => "gasworks",
            PropKind::RuinTower => "ruined tower",
            PropKind::Wrecks => "wrecked cars",
            PropKind::SalvageMarket => "salvage market",
            PropKind::Gardens => "survivors' gardens",
        }
    }
}

/// Stage 3: the walled city's ring wall height by growth stage, in metres
/// (low courses in the village, full height in the town, raised a last
/// course with the cannon walk in the city). The art and the garrison's
/// footing both read it.
pub const RING_WALL_M: [f32; 3] = [6.0, 11.0, 13.0];
/// Stage 4 (brass city): the clock tower's shaft by growth stage, in metres
/// (the dials sit 3 m under its top; the art and the hands both read it).
pub const CLOCK_M: [f32; 3] = [14.0, 20.0, 25.0];
/// Stage 4: the airship mast's head, in metres (the moored ship rides there).
pub const MAST_M: f32 = 30.0;
/// Stage 3: a hill giant's height, in metres: it can reach the wall's top.
pub const GIANT_M: f32 = 16.0;
/// Pixels per metre at the product view (art bible §3).
pub const PX_PER_M: f32 = 10.29;

/// How a theme's vehicles differ from the realistic set.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum VehicleSet {
    /// Cars, buses, trucks as they are.
    Realistic,
    /// Horse carts and wagons on the roads (cars are drawn as carts).
    Carts,
    /// Ground cars plus flying cars on sky lanes above the streets.
    Flyers,
}

/// Everything a theme swaps. Pure data; the renderer and the kit read it.
#[derive(Debug)]
pub struct ThemeKit {
    pub theme: Theme,
    /// Multiply on the frame's ambient by day and by night (the mood grade).
    pub grade_day: [f32; 3],
    pub grade_night: [f32; 3],
    /// Wall tones the kit pulls building walls towards, and how far (0..1).
    pub walls: &'static [u32],
    pub wall_pull: f32,
    /// Roof tones and how far roofs are pulled towards them.
    pub roofs: &'static [u32],
    pub roof_pull: f32,
    /// The tallest building, in storeys (`None` = the city's own cap).
    pub max_storeys: Option<u8>,
    /// Stage 4: airships drift on sky lanes over the town (the brass city).
    pub airships: bool,
    /// Emissive accents the kit adds on walls at night (neon strips, lanterns).
    pub accents: &'static [u32],
    /// People's clothing colours (body, legs).
    pub dress: &'static [(u32, u32)],
    pub vehicles: VehicleSet,
    /// Round 2: how much taller the tall kinds stand (1.0 = the city's own).
    pub tall_k: f32,
    /// Round 2: the weather's lean. `wet`: the share of dry hours that come
    /// as drizzle or light rain instead; `mist`: the least haze in the air
    /// (0..1), thicker at night and in the morning.
    pub wet: f32,
    pub mist: f32,
    /// Set pieces and how many of each a world places.
    pub props: &'static [(PropKind, u8)],
    /// Event lines the feed can tell (one a week or so).
    pub events: &'static [&'static str],
    /// The world's founding line.
    pub founding: &'static str,
    /// The nod: the tropes a fan recognises (art bible).
    pub nod: &'static [&'static str],
    /// What was deliberately kept original (art bible).
    pub kept_original: &'static [&'static str],
}

const FANTASY_A: &[&str] = &[
    "Thorn", "Ash", "Bright", "Elder", "Wren", "Moss", "Fern", "Oaken", "Silver", "Glen", "Bram", "Hollin",
    "Larch", "Merrow", "Sorrel", "Tansy", "Rowan", "Hazel", "Corrie", "Dunmar",
];
const FANTASY_B: &[&str] = &[
    "vale", "mere", "hollow", "ford", "reach", "holm", "wick", "stead", "crest", "dell", "brook", "moor",
    "field", "combe", "haven",
];
const NEON_A: &[&str] = &[
    "Chrome", "Volt", "Hex", "Arc", "Flux", "Grid", "Lumen", "Static", "Cobalt", "Ion", "Halo", "Pulse",
    "Vector", "Cipher", "Quartz", "Kilo",
];
const NEON_B: &[&str] = &["haven", "port", "line", "sprawl", "core", "stack", "bay", "spire", "deck", "loop"];

static REALISTIC: ThemeKit = ThemeKit {
    theme: Theme::None,
    grade_day: [1.0, 1.0, 1.0],
    grade_night: [1.0, 1.0, 1.0],
    walls: &[],
    wall_pull: 0.0,
    roofs: &[],
    roof_pull: 0.0,
    max_storeys: None,
    accents: &[],
    dress: &[],
    airships: false,
    vehicles: VehicleSet::Realistic,
    tall_k: 1.0,
    wet: 0.0,
    mist: 0.0,
    props: &[],
    events: &[],
    founding: "",
    nod: &[],
    kept_original: &[],
};

static FANTASY: ThemeKit = ThemeKit {
    theme: Theme::FantasyKingdom,
    // Warm, soft, a touch more green-gold by day; a moonlit violet-blue night.
    grade_day: [1.04, 1.02, 0.94],
    grade_night: [0.92, 0.94, 1.10],
    // Limestone, lime plaster, honey sandstone, whitewash, oak-frame cream.
    walls: &[0xd8cfb8, 0xe6dcc4, 0xcdb48a, 0xf0ebe0, 0xb9ad98, 0xd9c9a3],
    wall_pull: 0.55,
    // Blue slate, moss-green slate, weathered red tile, straw thatch.
    roofs: &[0x4a5a78, 0x56664e, 0x9a4a36, 0xa88a52, 0x3e4a66],
    roof_pull: 0.62,
    max_storeys: Some(4),
    // Lanterns: warm amber and a pale magic teal.
    accents: &[0xffc46a, 0xffb050, 0x9ff0e0],
    dress: &[
        (0x6a3c2c, 0x4a3a2a),
        (0x2f5a3a, 0x5a4a32),
        (0x8a2a2a, 0x3a3a3a),
        (0x2c3c6a, 0x5a4a3a),
        (0xb0a080, 0x4a3a2a),
        (0x9a9aa4, 0x5a5a62),
    ],
    airships: false,
    vehicles: VehicleSet::Carts,
    tall_k: 1.0,
    wet: 0.0,
    mist: 0.0,
    props: &[
        (PropKind::Keep, 1),
        (PropKind::GreatTree, 1),
        (PropKind::Windmill, 3),
        (PropKind::Ruins, 2),
        (PropKind::StoneRing, 1),
        (PropKind::MarketStalls, 1),
    ],
    events: &[
        "A tournament is held on the green below the keep.",
        "The harvest fair fills the market with carts of apples and wool.",
        "Lanterns are hung in the great tree for the midsummer night.",
        "A lone wanderer is seen walking the old road past the ruins.",
        "The mill wheels turn day and night after a wet week.",
        "Riders from the keep patrol the ring of standing stones.",
        "Masons begin repairing the broken arches in the old ruins.",
    ],
    founding: "Settlers raise a palisade on the rise where a keep will one day stand.",
    nod: &[
        "a pastoral castle kingdom: keep on a rise, timber-and-stone town below",
        "ancient ruins half in the grass and a standing stone ring",
        "one great tree far larger than any other, glowing softly at night",
        "post windmills, market stalls, knights on the roads, carts not cars",
        "a lone wanderer on the old road (feed line, no character design)",
    ],
    kept_original: &[
        "every name is generated from generic English place syllables",
        "the keep, tree, ruins and runes are our own pixel designs, no crest or emblem",
        "no specific hero, creature, item, map layout, music or UI",
    ],
};

static NEON: ThemeKit = ThemeKit {
    theme: Theme::NeonMegacity,
    // Cool smog by day; a magenta-teal night.
    grade_day: [0.94, 0.97, 1.03],
    grade_night: [1.06, 0.82, 1.16],
    // Raw concrete, gunmetal panel, wet asphalt-dark, tile white gone grey.
    walls: &[0x5a5e66, 0x474c56, 0x6a6e72, 0x3c4048, 0x7a7a80, 0x52505a],
    wall_pull: 0.60,
    // Dark membrane roofs with plant and dishes.
    roofs: &[0x2e3038, 0x3a3c44, 0x26282e],
    roof_pull: 0.65,
    max_storeys: None,
    // Neon: hot pink, cyan, acid green, violet, amber.
    accents: &[0xff3ab4, 0x30f0ff, 0x9cff3a, 0xb05cff, 0xffb02e],
    dress: &[
        (0x1e1e26, 0x26262e),
        (0x3a1e4a, 0x1e1e26),
        (0x0e5a6a, 0x26262e),
        (0x6a1e3a, 0x1e1e26),
        // Round 2 (D212): dark dress throughout (the neon trim is the colour).
        (0x2a2e38, 0x1a1a20),
        (0x34283a, 0x1e1e26),
    ],
    airships: false,
    vehicles: VehicleSet::Flyers,
    tall_k: 2.2,
    wet: 0.45,
    mist: 0.30,
    // Round 2: the pylons and billboards stand on plazas in the core.
    props: &[(PropKind::NeonPlaza, 3), (PropKind::NightMarket, 1), (PropKind::SkyPad, 1)],
    events: &[
        "A night market opens under the elevated lanes, stalls steaming in the rain.",
        "A power cut darkens six blocks of signs for an hour.",
        "The sky lanes are rerouted round a new tower crown.",
        "A hologram of a koi swims over the plaza all night.",
        "Rain all week: the streets shine pink and blue.",
        "A courier record is set across the sprawl on the sky lanes.",
        "The arcade district stays lit past dawn.",
    ],
    founding: "Prefab blocks and a power line go up first; the signs follow within the week.",
    nod: &[
        "a rainy neon megacity: dark concrete blocks under pink and cyan signs",
        "flying cars on sky lanes above the streets, landing pads with lit rings",
        "hologram pylons, steam from the street grates, night markets",
    ],
    kept_original: &[
        "no corporation, brand, logo or readable text: signs are abstract glyph shapes",
        "names are generated from generic tech words and numbers",
        "no specific character, vehicle design, skyline or UI",
    ],
};

const WALLED_A: &[&str] = &[
    "Stone", "Iron", "Grey", "High", "Ward", "Hold", "Garth", "Brack", "Caer", "Dun", "Halm", "Rook", "Tor",
    "Wend", "Ost", "Carr",
];
const WALLED_B: &[&str] = &["gard", "hold", "wold", "keep", "burgh", "ring", "fast", "mark", "watch", "stow"];
const ADVENT_A: &[&str] = &[
    "Pebble", "Copper", "Tin", "Barrow", "Mill", "Kettle", "Crow", "Lantern", "Bramble", "Hob", "Nettle", "Pike",
    "Anvil", "Thimble", "Cobble", "Marrow",
];
const ADVENT_B: &[&str] = &["bridge", "ford", "wick", "bury", "cross", "stead", "dale", "ham", "well", "by"];

static WALLED: ThemeKit = ThemeKit {
    theme: Theme::WalledCity,
    // A hard, bright plains light by day; a cold, watchful night.
    grade_day: [1.03, 1.0, 0.95],
    grade_night: [0.90, 0.92, 1.06],
    // Grey ashlar, sandstone, lime render, dark timber: a fortress town.
    walls: &[0xc2bba8, 0xb0a894, 0xd6cdb4, 0x9e968a, 0xcfc4a6, 0xe0d8c4],
    wall_pull: 0.55,
    // Red and brown tile, grey slate: the roofs of a town behind walls.
    roofs: &[0x8a4232, 0x9c5a3a, 0x5a5650, 0x704030, 0x4e5866],
    roof_pull: 0.6,
    max_storeys: Some(5),
    // Torches and braziers along the walls.
    accents: &[0xffb050, 0xff9038, 0xffd27a],
    // Plain working dress: linen, brown wool, a garrison's green and tan.
    dress: &[
        (0x6a5a42, 0x3e3428),
        (0x3e5a3a, 0x4a3e2e),
        (0x8a7a5a, 0x4a3e30),
        (0x5a4632, 0x2e2a26),
        (0x9a8c70, 0x5a4a38),
        (0x46504a, 0x3a3228),
    ],
    airships: false,
    vehicles: VehicleSet::Carts,
    tall_k: 1.0,
    wet: 0.0,
    mist: 0.0,
    props: &[
        (PropKind::Keep, 1),
        (PropKind::MarketStalls, 1),
        (PropKind::Windmill, 2),
    ],
    events: &[
        "The garrison drills on the wall walk at dawn; the cannons are cleaned and oiled.",
        "A scouting party rides out of the outer gate and back before dusk.",
        "Grain carts queue at the inner gate after the harvest in the ring fields.",
        "Masons point the outer wall where the frost opened its joints.",
        "The watch fires are lit on every tower for the long night.",
        "A new bell is hung in the gate tower to warn the fields.",
        "Children sit on the inner wall to watch the plains for giants.",
    ],
    founding: "Settlers lay out a ring of stakes on open ground: walls will follow.",
    nod: &[
        "a city inside great concentric ring walls, the town in the middle",
        "farmland between the rings, gates and gate districts where the roads pass",
        "a garrison patrolling the wall walk, cannons on the walls",
        "rare giants walking out of the plains to test the outer wall",
    ],
    kept_original: &[
        "the giants are our own hill giants of moss, turf and stone, not people-shaped",
        "no named walls, districts, regiments, uniforms, emblems, gear or characters",
        "names are generated from generic English place syllables",
    ],
};

static ADVENT: ThemeKit = ThemeKit {
    theme: Theme::AdventureRealm,
    // A cheerful, saturated storybook day; a soft blue night.
    grade_day: [1.04, 1.04, 0.96],
    grade_night: [0.94, 0.96, 1.10],
    // Tan sandstone, cream plaster, warm oak: a bright market town.
    walls: &[0xe0cfa8, 0xd2b88a, 0xeee2c6, 0xc4a478, 0xd8c8a0, 0xbfa88a],
    wall_pull: 0.55,
    // Red-brown and orange tile, a little warm thatch.
    roofs: &[0xa8483a, 0xb8603a, 0x9a4232, 0xc07040, 0xa8503a],
    roof_pull: 0.7,
    max_storeys: Some(3),
    accents: &[0xffc46a, 0xffe08a, 0xa0c8ff],
    // Adventurers and townsfolk in bright tunics: blue, red, green, purple.
    dress: &[
        (0x3a5ab0, 0x5a4a32),
        (0xb03a32, 0x4a3a2a),
        (0x3a8a3a, 0x5a4a32),
        (0x7a3aa0, 0x3a3242),
        (0xc8a040, 0x5a4a32),
        (0x8a8a90, 0x4a4a52),
    ],
    airships: false,
    vehicles: VehicleSet::Carts,
    tall_k: 1.0,
    wet: 0.0,
    mist: 0.0,
    props: &[
        (PropKind::MarketStalls, 1),
        (PropKind::BankHall, 1),
        (PropKind::Smithy, 1),
        (PropKind::WizardTower, 1),
        (PropKind::TrainingField, 2),
        (PropKind::Mine, 2),
        (PropKind::Jetty, 3),
        (PropKind::Windmill, 1),
    ],
    events: &[
        "A queue forms outside the bank hall before the market opens.",
        "The smith works the forge all night: a big order of spearheads and shovels.",
        "Adventurers crowd the training field; the chickens win again.",
        "A lantern is seen moving at the top of the wizard's tower all night.",
        "The miners strike a seam of copper ore in the east hill.",
        "A record fish is landed at the jetty and weighed in the market.",
        "Market day: traders lay out hides, ore, bread and feathers.",
    ],
    founding: "A trading post opens at the crossroads, with a smithy and a strongbox.",
    nod: &[
        "a tile-adventure market town: a bank hall, a smithy, a busy market",
        "mines in the hills and fishing spots on the water, figures working them",
        "adventurers training on chickens and small critters in a paddock",
        "level-up sparkles over a training adventurer, a wizard's tower",
    ],
    kept_original: &[
        "no named places, items, skills, quests, monsters, characters or interface",
        "the critters are our own round burrow critters, not any game's creature",
        "the sparkle is a plain gold burst, no game's level-up effect or sound",
    ],
};

const BRASS_A: &[&str] = &[
    "Cog", "Copper", "Brass", "Gasket", "Furnace", "Rivet", "Boiler", "Piston", "Smelt", "Tallow", "Soot",
    "Ingot", "Kiln", "Coke", "Crank", "Flue",
];
const BRASS_B: &[&str] = &["haven", "bridge", "worth", "ford", "bury", "mouth", "ton", "gate", "field", "cross"];
const RUIN_A: &[&str] = &[
    "Ember", "Thistle", "Hollow", "Second", "Willow", "Cinder", "Rook", "Bramble", "Lantern", "Sparrow", "Moss",
    "Kestrel", "Fennel", "Stillwater", "Last", "Ivy",
];
const RUIN_B: &[&str] = &["reach", "hold", "rest", "light", "patch", "yard", "hope", "camp", "fold", "steading"];

static BRASS: ThemeKit = ThemeKit {
    theme: Theme::Steampunk,
    // A smoky sepia day under the chimney haze; a gaslit amber night.
    grade_day: [1.05, 0.99, 0.89],
    grade_night: [1.02, 0.92, 0.92],
    // Soot-dark red brick, blue engineering brick, sandstone dressings,
    // terracotta, cast-iron grey.
    walls: &[0x8a4a3a, 0x74402f, 0x5e3a34, 0xc2ad8c, 0x9c5e3e, 0x5c5a5c],
    wall_pull: 0.55,
    // Verdigris copper, dark slate, raw copper, lead grey.
    roofs: &[0x4f8a74, 0x3c3f48, 0x9a5a32, 0x5a9480, 0x4a4c52],
    roof_pull: 0.6,
    // Brick mills and warehouses rise; no glass towers.
    max_storeys: Some(9),
    airships: true,
    // Gaslight, brass, a verdigris teal.
    accents: &[0xffc070, 0xe0a848, 0x6fd2b0],
    // Frock coats, waistcoats, aprons and goggles in browns, soot, bottle green.
    dress: &[
        (0x3a2e28, 0x2a2624),
        (0x5a3a2a, 0x3a3230),
        (0x2e3a34, 0x2a2a30),
        (0x6a4a2a, 0x3a3028),
        (0x4a2a32, 0x2a2428),
        (0x7a6a50, 0x4a3e30),
    ],
    vehicles: VehicleSet::Carts,
    tall_k: 1.0,
    wet: 0.15,
    mist: 0.22,
    props: &[(PropKind::ClockTower, 1), (PropKind::AirshipMast, 1), (PropKind::Gasometer, 2)],
    events: &[
        "An airship from the coast moors at the mast; crowds watch the crew make fast.",
        "The gasworks lights the whole town an hour early on a dark afternoon.",
        "The great clock is wound and oiled; its gears are seen turning from the street.",
        "A new boiler is hauled through the streets on a team of eight horses.",
        "Smoke hangs low all day: the mills run three shifts.",
        "An inventors' fair fills the square with brass contraptions.",
        "The lamplighters go round at dusk, one gas lamp after another.",
    ],
    founding: "A forge, a coal yard and a boiler house go up by the river; the chimneys follow.",
    nod: &[
        "a brass-and-brick city of the age of steam: chimneys, gas lamps, smoke",
        "airships drifting over the rooftops and one moored at a lattice mast",
        "a brass clock tower with its gears turning, gasworks on the edge of town",
        "carriages and carts in the streets, frock coats and goggles",
    ],
    kept_original: &[
        "no named city, airship, company, inventor, character, crest or emblem",
        "the airship, mast, clock and gasworks are our own pixel designs; the dial has no numerals",
        "names are generated from generic industrial words and English place endings",
    ],
};

static RUINS: ThemeKit = ThemeKit {
    theme: Theme::Overgrown,
    // A washed, green-grey day; a dark night lit only by fires.
    grade_day: [0.97, 1.01, 0.92],
    grade_night: [0.82, 0.84, 0.94],
    // Weathered concrete, stained render, faded brick, grey block.
    walls: &[0x8a8a80, 0x7a7a6e, 0x9a907a, 0x6a6c62, 0x8a6e5c, 0xa29a86],
    wall_pull: 0.45,
    // Rusted sheet, tar gone grey, moss.
    roofs: &[0x8a4e2e, 0x6a5a48, 0x5a6a3a, 0x4a4a44, 0x7a5a3a],
    roof_pull: 0.5,
    max_storeys: None,
    airships: false,
    // Cooking fires and lanterns.
    accents: &[0xff9a40, 0xffc070],
    // Patched work clothes: olive, rust, faded denim, khaki.
    dress: &[
        (0x5a5a3a, 0x3e3a30),
        (0x6a4a32, 0x3a3a36),
        (0x4a5a5e, 0x3a3630),
        (0x7a6a4a, 0x4a3e30),
        (0x3a4a3a, 0x2e2e2a),
        (0x8a5a3a, 0x4a4038),
    ],
    vehicles: VehicleSet::Carts,
    tall_k: 1.0,
    wet: 0.1,
    mist: 0.12,
    props: &[
        (PropKind::SalvageMarket, 1),
        (PropKind::RuinTower, 4),
        (PropKind::Wrecks, 3),
        (PropKind::Gardens, 2),
    ],
    events: &[
        "A salvage crew strips copper from the old cars on the ring road.",
        "The first tomatoes come in from the gardens; the market trades them for nails.",
        "A family moves into the third floor of the old tower and hangs a lantern out.",
        "Volunteers clear the vines from the clinic's windows.",
        "A wind rotor is raised on the ruin's roof; three rooms have light tonight.",
        "Rain tanks overflow after the storm; the gardens are saved.",
        "Trade carts arrive from the next settlement with seed and salt.",
    ],
    founding: "Survivors clear a street of the old town and light the first fire in a generation.",
    nod: &[
        "an old city grown over, vines on its towers and rusted cars in the streets",
        "survivors resettling it over the week: scaffolds, gardens, lit rooms appear",
        "a salvage market of tarps and fire barrels, carts instead of cars",
    ],
    kept_original: &[
        "no named ruin land, faction, shelter, mascot, creature, logo or character",
        "no bunker doors, mutants, hazard signs or any game's look: just ruins and gardens",
        "names are generated from generic nature and hope words",
    ],
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_round_trip_and_unknown_is_none() {
        for t in Theme::ALL {
            assert_eq!(Theme::from_code(t.code()), t);
        }
        assert_eq!(Theme::from_code(200), Theme::None);
        assert_eq!(Theme::None.code(), 0, "an all-zero byte is the realistic world");
    }

    /// The pick rate (brief acceptance): 1 in 6-8 over 1000 seeds, on every
    /// live land, and only built themes are ever rolled.
    #[test]
    fn pick_rate_is_one_in_six_to_eight() {
        let lands = [
            Biome::Temperate,
            Biome::Desert,
            Biome::Tundra,
            Biome::Tropical,
            Biome::Alpine,
            Biome::Savanna,
            Biome::Swamp,
            Biome::Lagoon,
            Biome::Islands,
            Biome::Highlands,
        ];
        for land in lands {
            let mut themed = 0;
            let mut per = [0u32; 10];
            for seed in 0..1000u64 {
                let t = Theme::roll(seed, land);
                assert!(t.is_built(), "{land:?} rolled unbuilt {t:?}");
                per[t.code() as usize] += 1;
                if t.is_themed() {
                    themed += 1;
                }
            }
            eprintln!(
                "pick rate {land:?}: {themed}/1000 themed (fantasy {}, neon {})",
                per[Theme::FantasyKingdom.code() as usize],
                per[Theme::NeonMegacity.code() as usize]
            );
            assert!(
                (125..=167).contains(&themed),
                "{land:?}: {themed} themed in 1000 (want 1 in 6-8: 125..=167)"
            );
            // A land that fits both themes sees both (stage 4: six themes
            // share the one in seven, so a weight-1 land sees a handful).
            if Theme::FantasyKingdom.fit(land, false) > 0 {
                assert!(per[Theme::FantasyKingdom.code() as usize] > 4, "{land:?} {per:?}");
            }
            if Theme::NeonMegacity.fit(land, false) > 0 {
                assert!(per[Theme::NeonMegacity.code() as usize] > 10, "{land:?} {per:?}");
            } else {
                assert_eq!(per[Theme::NeonMegacity.code() as usize], 0, "{land:?}: an inland megacity");
            }
        }
    }

    #[test]
    fn roll_is_deterministic() {
        for seed in 0..200 {
            assert_eq!(Theme::roll(seed, Biome::Temperate), Theme::roll(seed, Biome::Temperate));
        }
    }

    /// Round 2 (D212): a megacity only on plains or a coast. Inland mountain,
    /// moor, marsh and tundra worlds never roll one; the same lands with the
    /// sea in the frame can.
    #[test]
    fn a_megacity_needs_a_plain_or_a_coast() {
        for land in [Biome::Alpine, Biome::Highlands, Biome::Tundra, Biome::Swamp] {
            assert!((0..3000).all(|s| Theme::roll_on(s, land, false) != Theme::NeonMegacity), "{land:?}");
            assert!((0..3000).any(|s| Theme::roll_on(s, land, true) == Theme::NeonMegacity), "{land:?} coast");
            assert!(!Theme::megacity_inland_ok(land));
        }
        for land in [Biome::Temperate, Biome::Lagoon, Biome::Islands, Biome::Savanna, Biome::Desert] {
            assert!(Theme::megacity_inland_ok(land), "{land:?}");
        }
    }

    #[test]
    fn prop_codes_round_trip() {
        for k in PropKind::ALL {
            assert_eq!(PropKind::from_code(k.code()), Some(k));
        }
        assert_eq!(PropKind::from_code(200), None);
    }

    /// Stage 3: the walled city and the adventure realm are rolled, on green
    /// or open land, never in a desert or a lagoon (walled city) or a desert
    /// (realm); the four built themes share the one-in-seven.
    #[test]
    fn stage_three_themes_roll_on_their_lands() {
        let count = |t: Theme, land: Biome| (0..7000).filter(|&s| Theme::roll(s, land) == t).count();
        assert!(count(Theme::WalledCity, Biome::Temperate) > 100, "{}", count(Theme::WalledCity, Biome::Temperate));
        assert!(count(Theme::AdventureRealm, Biome::Temperate) > 100);
        assert!(count(Theme::WalledCity, Biome::Steppe) > 100);
        assert_eq!(count(Theme::WalledCity, Biome::Desert), 0);
        assert_eq!(count(Theme::WalledCity, Biome::Lagoon), 0);
        assert_eq!(count(Theme::AdventureRealm, Biome::Desert), 0);
        for t in [Theme::WalledCity, Theme::AdventureRealm, Theme::FantasyKingdom] {
            assert!(t.is_medieval() && t.kit().vehicles == VehicleSet::Carts, "{t:?}");
        }
        assert!(!Theme::NeonMegacity.is_medieval() && !Theme::None.is_medieval());
        assert!(PropKind::RingWall.is_wall() && PropKind::Wall.is_wall() && !PropKind::Fields.is_wall());
    }

    /// Stage 4: the brass city and the resettled ruins are rolled on their
    /// lands; both run carriages and carts, only the brass city has airships
    /// and gas-lamp halos.
    #[test]
    fn stage_four_themes_roll_on_their_lands() {
        let count = |t: Theme, land: Biome| (0..7000).filter(|&s| Theme::roll(s, land) == t).count();
        assert!(count(Theme::Steampunk, Biome::Temperate) > 100, "{}", count(Theme::Steampunk, Biome::Temperate));
        assert!(count(Theme::Overgrown, Biome::Temperate) > 100);
        assert!(count(Theme::Overgrown, Biome::Tropical) > 100);
        assert_eq!(count(Theme::Steampunk, Biome::Desert), 0);
        assert_eq!(count(Theme::Steampunk, Biome::Swamp), 0);
        assert_eq!(count(Theme::Overgrown, Biome::Alpine), 0);
        assert_eq!(count(Theme::Overgrown, Biome::Tundra), 0);
        for t in [Theme::Steampunk, Theme::Overgrown] {
            assert!(t.is_horse_age() && !t.is_medieval(), "{t:?}");
            assert_eq!(t.kit().vehicles, VehicleSet::Carts);
            assert!(t.is_built());
        }
        assert!(Theme::Steampunk.kit().airships && !Theme::Overgrown.kit().airships);
        assert!(Theme::Steampunk.lamp_halos() && !Theme::Overgrown.lamp_halos());
        assert!(!Theme::NeonMegacity.is_horse_age() && !Theme::None.is_horse_age());
        for k in [PropKind::ClockTower, PropKind::AirshipMast, PropKind::SalvageMarket] {
            assert!(k.in_town(), "{k:?}");
        }
        for k in [PropKind::Gasometer, PropKind::RuinTower, PropKind::Wrecks, PropKind::Gardens] {
            assert!(!k.in_town() && !k.is_wall(), "{k:?}");
        }
    }

    #[test]
    fn a_desert_is_never_a_castle_kingdom() {
        assert!((0..3000).all(|s| Theme::roll(s, Biome::Desert) != Theme::FantasyKingdom));
    }

    #[test]
    fn parse_names() {
        assert_eq!(Theme::parse("fantasy"), Some(Theme::FantasyKingdom));
        assert_eq!(Theme::parse("Neon-Megacity"), Some(Theme::NeonMegacity));
        assert_eq!(Theme::parse("none"), Some(Theme::None));
        assert_eq!(Theme::parse("castle-of-nowhere"), None);
        for t in Theme::ALL {
            assert_eq!(Theme::parse(t.name()), Some(t));
        }
    }

    #[test]
    fn built_themes_have_a_full_kit() {
        for t in Theme::BUILT {
            let k = t.kit();
            assert_eq!(k.theme, t);
            assert!(!k.walls.is_empty() && !k.roofs.is_empty() && !k.dress.is_empty());
            assert!(k.props.len() >= 3 && k.events.len() >= 5 && !k.founding.is_empty());
            assert!(!k.nod.is_empty() && !k.kept_original.is_empty());
            assert!(t.city_name(1).is_some());
            for seed in 0..200 {
                let n = t.city_name(seed).unwrap();
                assert!(
                    n.split(' ').all(|w| w.chars().next().is_some_and(|c| c.is_ascii_uppercase() || c.is_ascii_digit()) || w == "of"),
                    "{n:?} is not in title case"
                );
            }
        }
        assert!(Theme::None.city_name(1).is_none());
    }

    /// The originality check (brief acceptance, D141/D197): nothing this module
    /// can say (names over 5000 seeds, events, founding lines, notes) contains
    /// a name from an existing show, film or game. The list is an avoid-list of
    /// the works the themes are nods to and their neighbours; it grows with
    /// every stage.
    #[test]
    fn no_borrowed_names() {
        const AVOID: &[&str] = &[
            // fantasy adventure games and novels
            "hyrule", "kakariko", "zelda", "link", "ganon", "triforce", "korok", "deku", "gondor", "rohan",
            "shire", "mordor", "rivendell", "hobbit", "narnia", "westeros", "skyrim", "whiterun", "tamriel",
            "azeroth", "stormwind", "camelot", "excalibur", "avalon", "elden", "lordran", "erdtree",
            // tile-adventure MMOs
            "lumbridge", "varrock", "falador", "gielinor", "runescape", "draynor", "camelot", "ardougne",
            // walled city vs giants
            "titan", "paradis", "shiganshina", "maria", "rose", "sina", "eldia", "marley",
            // cyberpunk
            "night city", "neo-tokyo", "neo tokyo", "akira", "arasaka", "militech", "blade runner", "tyrell",
            "mega-city", "megacity one", "midgar", "shinra", "ghost in", "section 9", "deckard", "wintermute",
            "chiba", "sprawl trilogy", "tron",
            // neighbours of later themes
            "rapture", "columbia", "vault-tec", "vault tec", "fallout", "gotham", "arkham", "silent hill",
            "bioshock", "deadwood", "tombstone",
            // stage 3: walled city vs giants, tile-adventure MMOs
            "survey corps", "scout regiment", "garrison regiment", "trost", "stohess", "karanes", "levi", "eren",
            "mikasa", "armin", "colossal", "armored", "grand exchange", "zanaris", "taverley", "catherby",
            "karamja", "edgeville", "barbarian village", "wise old man", "goblin village", "rune", "mithril",
            "adamant", "tibia", "thais", "maple", "henesys", "britain", "trammel",
            // stage 4: steam and brass, after the fall
            "dishonored", "dunwall", "frostpunk", "new london", "steamboy", "mortal engines", "london",
            "victoria", "nautilus", "nemo", "hindenburg", "zeppelin", "big ben", "wasteland", "megaton",
            "diamond city", "commonwealth", "mojave", "vault", "last of us", "fireflies", "jackson",
            "mad max", "bartertown", "gastown", "walking dead", "alexandria", "hilltop", "sanctuary",
            "stalker", "zone", "metro", "horizon", "aloy", "rust",
        ];
        let mut texts: Vec<String> = Vec::new();
        for t in Theme::ALL {
            texts.push(t.name().into());
            let k = t.kit();
            texts.extend(k.events.iter().map(|s| s.to_string()));
            texts.extend(k.nod.iter().map(|s| s.to_string()));
            texts.extend(k.kept_original.iter().map(|s| s.to_string()));
            texts.push(k.founding.into());
            for seed in 0..5000 {
                if let Some(n) = t.city_name(seed) {
                    texts.push(n);
                }
            }
        }
        for p in PropKind::ALL {
            texts.push(p.name().into());
        }
        for text in &texts {
            let low = text.to_ascii_lowercase();
            for word in AVOID {
                // Whole-word match for short words ("link", "rose", "tron"),
                // substring for the rest.
                let hit = if word.len() <= 5 {
                    low.split(|c: char| !c.is_ascii_alphanumeric()).any(|w| w == *word)
                } else {
                    low.contains(word)
                };
                assert!(!hit, "{text:?} contains the borrowed name {word:?}");
            }
        }
    }
}
