//! B230 (D185, D191): a world's architecture: the regional **style set** its
//! founders built in, the 1-3 real **parent cities** it takes after, and a
//! later set for newer districts (an era change, a migration wave, or a
//! colonial mix).
//!
//! This module is only the choice and its codes, so the sim (which saves it)
//! and the kit (which draws it) agree without depending on each other. The
//! tables that turn a set into walls, roofs and windows live in
//! `buildkit::genkit::arch`.
//!
//! Style sets are *original* designs that evoke a region and its cities, never
//! a copy of a named building, logo or sign (D191).
//!
//! A lot carries a packed `u16` code ([`LotArch`]): the set, the parent city
//! and the era the lot was built in. Code 0 is [`StyleSet::Legacy`]: the kit's
//! pre-B230 temperate mix, which is what every old save and every caller that
//! knows nothing about sets keeps drawing.

use crate::Biome;

/// A regional style set (the art bible's ten pages, `docs/art-bible.md` §5).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash, PartialOrd, Ord)]
#[repr(u8)]
pub enum StyleSet {
    /// The pre-B230 kit: the land's `BiomeStyle` tradition and the district
    /// styles, unchanged. Old saves keep it.
    #[default]
    Legacy = 0,
    /// Brick, render and timber; slate and tile gables, mansards in town.
    European = 1,
    /// Clapboard and porches, brick main streets, Deco setbacks, then glass.
    American = 2,
    /// Falu red, ochre and white board; steep dark gables; copper in town.
    Nordic = 3,
    /// Lime-white render, low terracotta hips or flat terraces, shutters.
    Mediterranean = 4,
    /// Adobe and Spanish revival: earth walls, flat roofs and parapets, tile.
    Adobe = 5,
    /// Cream and sand render, roof terraces, arches, courtyards, domes.
    MiddleEastern = 6,
    /// Plaster and dark timber, charcoal tile hips, narrow signed shophouses.
    EastAsian = 7,
    /// Raised houses, verandas, wide eaves, bright board and pastel render.
    Tropical = 8,
    /// A stone ground floor and timber above, wide gables, balconies.
    Alpine = 9,
    /// A planned modern town: concrete, white panel, screens and glass.
    Modern = 10,
}

impl StyleSet {
    /// The ten regional sets (not `Legacy`), in code order.
    pub const ALL: [StyleSet; 10] = [
        StyleSet::European,
        StyleSet::American,
        StyleSet::Nordic,
        StyleSet::Mediterranean,
        StyleSet::Adobe,
        StyleSet::MiddleEastern,
        StyleSet::EastAsian,
        StyleSet::Tropical,
        StyleSet::Alpine,
        StyleSet::Modern,
    ];

    pub fn from_code(c: u8) -> StyleSet {
        match c {
            1 => StyleSet::European,
            2 => StyleSet::American,
            3 => StyleSet::Nordic,
            4 => StyleSet::Mediterranean,
            5 => StyleSet::Adobe,
            6 => StyleSet::MiddleEastern,
            7 => StyleSet::EastAsian,
            8 => StyleSet::Tropical,
            9 => StyleSet::Alpine,
            10 => StyleSet::Modern,
            _ => StyleSet::Legacy,
        }
    }

    pub fn code(self) -> u8 {
        self as u8
    }

    pub fn name(self) -> &'static str {
        match self {
            StyleSet::Legacy => "legacy",
            StyleSet::European => "european",
            StyleSet::American => "american",
            StyleSet::Nordic => "nordic",
            StyleSet::Mediterranean => "mediterranean",
            StyleSet::Adobe => "adobe",
            StyleSet::MiddleEastern => "mideast",
            StyleSet::EastAsian => "eastasian",
            StyleSet::Tropical => "tropical",
            StyleSet::Alpine => "alpine",
            StyleSet::Modern => "modern",
        }
    }

    pub fn parse(s: &str) -> Option<StyleSet> {
        let s = s.to_ascii_lowercase();
        std::iter::once(StyleSet::Legacy)
            .chain(StyleSet::ALL)
            .find(|v| v.name() == s)
            .or(match s.as_str() {
                "middleeastern" | "middle-eastern" => Some(StyleSet::MiddleEastern),
                "eastasia" | "east-asian" => Some(StyleSet::EastAsian),
                "southwest" | "spanish" => Some(StyleSet::Adobe),
                "glass" => Some(StyleSet::Modern),
                _ => None,
            })
    }

    /// Plausible neighbours: where a surprise or a migration wave comes from.
    /// Each is a real pattern (Scandinavian towns on the Minnesota prairie,
    /// Spanish colonial towns in the tropics, Dutch and German towns in the
    /// American Midwest, Moorish building in Spain).
    pub fn neighbours(self) -> &'static [StyleSet] {
        use StyleSet::*;
        match self {
            Legacy => &[],
            European => &[Nordic, Alpine, Mediterranean, American],
            American => &[Nordic, European, Adobe],
            Nordic => &[European, American, Alpine],
            Mediterranean => &[MiddleEastern, Adobe, European],
            Adobe => &[Mediterranean, American, MiddleEastern],
            MiddleEastern => &[Mediterranean, Adobe, Modern],
            EastAsian => &[Tropical, Modern, European],
            Tropical => &[Mediterranean, EastAsian, American],
            Alpine => &[Nordic, European],
            Modern => &[EastAsian, MiddleEastern, American],
        }
    }
}

/// A real city a world takes after (D191). Original buildings in its manner;
/// never a copy of one of its landmarks.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
#[repr(u8)]
pub enum Parent {
    #[default]
    None = 0,
    NewYork,
    Boston,
    Buffalo,
    Chicago,
    NewOrleans,
    Miami,
    LosAngeles,
    SanDiego,
    Houston,
    Dallas,
    Austin,
    Seattle,
    SanFrancisco,
    London,
    Paris,
    Amsterdam,
    Barcelona,
    Rome,
    Prague,
    Tokyo,
    HongKong,
    Seoul,
    Singapore,
    Shanghai,
    Dubai,
    MexicoCity,
    Havana,
    Rio,
    BuenosAires,
    Sydney,
    Stockholm,
    Bergen,
    SantaFe,
    Marrakech,
    Muscat,
    Kyoto,
    Zurich,
    Innsbruck,
    Brasilia,
    Minneapolis,
}

impl Parent {
    pub const ALL: [Parent; 40] = [
        Parent::NewYork,
        Parent::Boston,
        Parent::Buffalo,
        Parent::Chicago,
        Parent::NewOrleans,
        Parent::Miami,
        Parent::LosAngeles,
        Parent::SanDiego,
        Parent::Houston,
        Parent::Dallas,
        Parent::Austin,
        Parent::Seattle,
        Parent::SanFrancisco,
        Parent::London,
        Parent::Paris,
        Parent::Amsterdam,
        Parent::Barcelona,
        Parent::Rome,
        Parent::Prague,
        Parent::Tokyo,
        Parent::HongKong,
        Parent::Seoul,
        Parent::Singapore,
        Parent::Shanghai,
        Parent::Dubai,
        Parent::MexicoCity,
        Parent::Havana,
        Parent::Rio,
        Parent::BuenosAires,
        Parent::Sydney,
        Parent::Stockholm,
        Parent::Bergen,
        Parent::SantaFe,
        Parent::Marrakech,
        Parent::Muscat,
        Parent::Kyoto,
        Parent::Zurich,
        Parent::Innsbruck,
        Parent::Brasilia,
        Parent::Minneapolis,
    ];

    pub fn from_code(c: u8) -> Parent {
        if c == 0 {
            return Parent::None;
        }
        Parent::ALL.get(c as usize - 1).copied().unwrap_or(Parent::None)
    }

    pub fn code(self) -> u8 {
        self as u8
    }

    pub fn name(self) -> &'static str {
        use Parent::*;
        match self {
            None => "-",
            NewYork => "new york",
            Boston => "boston",
            Buffalo => "buffalo",
            Chicago => "chicago",
            NewOrleans => "new orleans",
            Miami => "miami",
            LosAngeles => "los angeles",
            SanDiego => "san diego",
            Houston => "houston",
            Dallas => "dallas",
            Austin => "austin",
            Seattle => "seattle",
            SanFrancisco => "san francisco",
            London => "london",
            Paris => "paris",
            Amsterdam => "amsterdam",
            Barcelona => "barcelona",
            Rome => "rome",
            Prague => "prague",
            Tokyo => "tokyo",
            HongKong => "hong kong",
            Seoul => "seoul",
            Singapore => "singapore",
            Shanghai => "shanghai",
            Dubai => "dubai",
            MexicoCity => "mexico city",
            Havana => "havana",
            Rio => "rio",
            BuenosAires => "buenos aires",
            Sydney => "sydney",
            Stockholm => "stockholm",
            Bergen => "bergen",
            SantaFe => "santa fe",
            Marrakech => "marrakech",
            Muscat => "muscat",
            Kyoto => "kyoto",
            Zurich => "zurich",
            Innsbruck => "innsbruck",
            Brasilia => "brasilia",
            Minneapolis => "minneapolis",
        }
    }

    pub fn parse(s: &str) -> Option<Parent> {
        let s = s.to_ascii_lowercase().replace(['-', '_'], " ");
        Parent::ALL.iter().copied().find(|p| p.name() == s)
    }

    /// The style sets this city's manner belongs to (first = its home set).
    pub fn sets(self) -> &'static [StyleSet] {
        use Parent::*;
        use StyleSet as S;
        match self {
            None => &[],
            NewYork | Boston | Buffalo | Chicago | Seattle | Minneapolis => &[S::American],
            SanFrancisco | Dallas => &[S::American, S::Modern],
            Austin => &[S::American, S::Adobe],
            Houston => &[S::Modern, S::American],
            NewOrleans => &[S::Tropical, S::American],
            Miami => &[S::Tropical, S::Modern],
            LosAngeles | SanDiego => &[S::Adobe, S::Mediterranean],
            London | Amsterdam | Prague => &[S::European],
            Paris | BuenosAires => &[S::European, S::Mediterranean],
            Barcelona | Rome => &[S::Mediterranean, S::European],
            Sydney => &[S::Mediterranean, S::European],
            Havana => &[S::Mediterranean, S::Tropical],
            Rio => &[S::Tropical, S::Modern],
            MexicoCity => &[S::Adobe, S::Mediterranean],
            SantaFe => &[S::Adobe],
            Tokyo | Kyoto | Seoul => &[S::EastAsian],
            Shanghai => &[S::EastAsian, S::Modern],
            HongKong => &[S::EastAsian, S::Tropical, S::Modern],
            Singapore => &[S::Tropical, S::EastAsian, S::Modern],
            Dubai => &[S::MiddleEastern, S::Modern],
            Marrakech | Muscat => &[S::MiddleEastern],
            Stockholm | Bergen => &[S::Nordic],
            Zurich | Innsbruck => &[S::Alpine],
            Brasilia => &[S::Modern],
        }
    }

    /// The era (0 settlement … 4 metropolis) its manner is best known for:
    /// a neighbourhood built in that era leans to this parent (D191 era-true).
    pub fn peak(self) -> u8 {
        use Parent::*;
        match self {
            None => 2,
            Bergen | SantaFe | Kyoto | Marrakech | Innsbruck => 1,
            Boston | NewOrleans | London | Amsterdam | Prague | Rome | Havana | Stockholm | Muscat
            | SanFrancisco | Sydney => 2,
            NewYork | Buffalo | Chicago | Miami | LosAngeles | SanDiego | Paris | Barcelona | BuenosAires
            | MexicoCity | Zurich | Minneapolis | Seattle => 3,
            Houston | Dallas | Austin | Tokyo | HongKong | Seoul | Singapore | Shanghai | Dubai | Rio
            | Brasilia => 4,
        }
    }
}

/// The cities of a set, in the order a world's founders reach for them.
pub fn parents_of(set: StyleSet) -> Vec<Parent> {
    Parent::ALL.iter().copied().filter(|p| p.sets().contains(&set)).collect()
}

/// A lot's architecture: the packed `u16` a `CityObj` and a `BuildingSpec`
/// carry. Bits 0-3 set, 4-9 parent, 10-12 build era, 13 "a later layer".
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub struct LotArch {
    pub set: StyleSet,
    pub parent: Parent,
    /// The era the building went up in (0 settlement … 4 metropolis).
    pub era: u8,
    /// Built in the world's later set (a newer district), not the founders'.
    pub later: bool,
}

impl LotArch {
    pub fn pack(self) -> u16 {
        if self.set == StyleSet::Legacy {
            return 0;
        }
        (self.set.code() as u16 & 0xF)
            | ((self.parent.code() as u16 & 0x3F) << 4)
            | ((self.era.min(4) as u16) << 10)
            | ((self.later as u16) << 13)
    }

    pub fn unpack(c: u16) -> LotArch {
        let set = StyleSet::from_code((c & 0xF) as u8);
        if set == StyleSet::Legacy {
            return LotArch::default();
        }
        LotArch {
            set,
            parent: Parent::from_code(((c >> 4) & 0x3F) as u8),
            era: (((c >> 10) & 0x7) as u8).min(4),
            later: (c >> 13) & 1 == 1,
        }
    }
}

/// A world's architecture, chosen once at founding and saved (sim save v25).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct WorldArch {
    /// The founders' set: the historic core.
    pub core: StyleSet,
    /// The set newer districts build in (== `core` for most worlds).
    pub later: StyleSet,
    /// The era (index) from which newer districts use `later`.
    pub later_from: u8,
    /// The 1-3 parent cities, strongest first.
    pub parents: [Parent; 3],
    pub n_parents: u8,
    /// The land would not have picked this core set: a plausible neighbour's.
    pub surprise: bool,
    /// The core was planted by colonists; the land's own set builds the rest.
    pub colonial: bool,
}

fn h(seed: u64, salt: u64) -> u64 {
    let mut z = seed ^ salt.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xA4C3_B5D1_17E9_2F61;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn wpick<T: Copy>(r: u64, items: &[(T, u32)]) -> T {
    let total: u32 = items.iter().map(|(_, w)| *w).sum();
    let mut r = (r % total.max(1) as u64) as u32;
    for (v, w) in items {
        if r < *w {
            return *v;
        }
        r -= *w;
    }
    items[0].0
}

/// How strongly a land suggests each set (the land fits the style: roof pitch
/// for snow and rain, materials from local supply; see `notes/B230.md`).
pub fn land_weights(b: Biome) -> &'static [(StyleSet, u32)] {
    use StyleSet::*;
    match b {
        Biome::Temperate => &[(American, 5), (European, 5), (Nordic, 1), (Alpine, 1)],
        Biome::Desert => &[(Adobe, 5), (MiddleEastern, 5), (Mediterranean, 1), (Modern, 1)],
        Biome::Tundra => &[(Nordic, 8), (Alpine, 1), (American, 1)],
        Biome::Tropical => &[(Tropical, 7), (Mediterranean, 1), (EastAsian, 1)],
        Biome::Alpine => &[(Alpine, 7), (Nordic, 1), (EastAsian, 1)],
        Biome::Savanna => &[(Adobe, 3), (Mediterranean, 2), (Tropical, 2), (American, 1), (MiddleEastern, 1)],
        Biome::Swamp => &[(Tropical, 4), (American, 3)],
        Biome::Lagoon | Biome::Islands => &[(Tropical, 5), (Mediterranean, 3)],
        Biome::Highlands => &[(European, 5), (Nordic, 3), (Alpine, 1)],
        Biome::Volcanic => &[(EastAsian, 3), (Mediterranean, 3), (Tropical, 1)],
        Biome::Mediterranean => &[(Mediterranean, 8), (MiddleEastern, 1)],
        Biome::Steppe => &[(American, 2), (European, 2), (MiddleEastern, 2), (Nordic, 1)],
        Biome::Bamboo => &[(EastAsian, 8), (Tropical, 1)],
    }
}

impl WorldArch {
    /// The pre-B230 look (old saves; callers that know nothing of sets).
    pub const LEGACY: WorldArch = WorldArch {
        core: StyleSet::Legacy,
        later: StyleSet::Legacy,
        later_from: 5,
        parents: [Parent::None; 3],
        n_parents: 0,
        surprise: false,
        colonial: false,
    };

    pub fn is_legacy(&self) -> bool {
        self.core == StyleSet::Legacy
    }

    /// The world's architecture from its seed and land (deterministic).
    pub fn pick(seed: u64, biome: Biome) -> WorldArch {
        let land = wpick(h(seed, 1), land_weights(biome));
        let roll = h(seed, 2) % 12;
        // ~1 world in 6 is a surprise: half a neighbour's set, half a colonial
        // core in the land's own vernacular.
        let (core, mut later, surprise, colonial) = match roll {
            0 => {
                let n = land.neighbours();
                (n[(h(seed, 3) % n.len() as u64) as usize], land, true, false)
            }
            1 => {
                let colonists: &[StyleSet] = match land {
                    StyleSet::Tropical | StyleSet::Adobe => &[StyleSet::Mediterranean, StyleSet::European],
                    StyleSet::EastAsian | StyleSet::MiddleEastern => &[StyleSet::European, StyleSet::Mediterranean],
                    StyleSet::American | StyleSet::Nordic | StyleSet::Alpine => &[StyleSet::European],
                    _ => &[StyleSet::European, StyleSet::American],
                };
                let c = colonists[(h(seed, 4) % colonists.len() as u64) as usize];
                if c == land {
                    (land, land, false, false)
                } else {
                    (c, land, true, true)
                }
            }
            _ => (land, land, false, false),
        };
        let mut later_from = if colonial { 1 } else { 5 };
        if !colonial {
            // A migration wave or an era change brings a second set to the newer
            // districts in ~1 world in 3.
            let r = h(seed, 5) % 100;
            if r < 22 {
                let n = core.neighbours();
                later = n[(h(seed, 6) % n.len() as u64) as usize];
                later_from = 2 + (h(seed, 7) % 2) as u8;
            } else if r < 34 {
                later = StyleSet::Modern;
                later_from = 3 + (h(seed, 8) % 2) as u8;
            } else {
                later = core;
            }
            if later == core {
                later_from = 5;
            }
        }
        // Parent cities: 1-3, the first from the core's own cities.
        let n_parents = 1 + (h(seed, 9) % 3) as u8;
        let mut parents = [Parent::None; 3];
        let core_cities = parents_of(core);
        let later_cities = parents_of(later);
        let mut k = 0usize;
        let mut salt = 10u64;
        while k < n_parents as usize && salt < 40 {
            let pool = if k == 2 && later != core && !later_cities.is_empty() { &later_cities } else { &core_cities };
            let p = pool[(h(seed, salt) % pool.len() as u64) as usize];
            salt += 1;
            if !parents[..k].contains(&p) {
                parents[k] = p;
                k += 1;
            }
        }
        if later != core && !later_cities.is_empty() && !parents[..k].iter().any(|p| p.sets().contains(&later)) {
            // Newer districts need a parent of their own set.
            let p = later_cities[(h(seed, 41) % later_cities.len() as u64) as usize];
            if k < 3 {
                parents[k] = p;
                k += 1;
            } else {
                parents[2] = p;
            }
        }
        WorldArch { core, later, later_from, parents, n_parents: k as u8, surprise, colonial }
    }

    /// The same world with its core set forced (shot tools, the worlds sheet).
    pub fn with_core(seed: u64, set: StyleSet) -> WorldArch {
        if set == StyleSet::Legacy {
            return WorldArch::LEGACY;
        }
        let cities = parents_of(set);
        let n = (1 + h(seed, 9) % 3).min(cities.len() as u64) as usize;
        let mut parents = [Parent::None; 3];
        let start = (h(seed, 10) % cities.len().max(1) as u64) as usize;
        for (i, slot) in parents.iter_mut().enumerate().take(n) {
            *slot = cities[(start + i) % cities.len()];
        }
        WorldArch {
            core: set,
            later: set,
            later_from: 5,
            parents,
            n_parents: n as u8,
            surprise: false,
            colonial: false,
        }
    }

    /// The architecture of one lot: `(x, y)` its anchor, `dist` its distance in
    /// tiles from the founding, `core_r` the historic core's radius, `era` the
    /// era it was built in.
    pub fn lot(&self, x: i32, y: i32, dist: f32, core_r: f32, era: u8) -> LotArch {
        if self.is_legacy() {
            return LotArch::default();
        }
        let later = self.later != self.core && era >= self.later_from && dist > core_r;
        let set = if later { self.later } else { self.core };
        // The parent is per neighbourhood (9x9 tiles), leaning to the parent
        // whose manner peaks in the lot's era and to the world's first parent.
        let mut cand: [(Parent, u32); 3] = [(Parent::None, 0); 3];
        let mut n = 0;
        for (i, p) in self.parents[..self.n_parents as usize].iter().enumerate() {
            if p.sets().contains(&set) {
                let w = (3 - i as u32) + if p.peak() == era { 3 } else { 0 };
                cand[n] = (*p, w);
                n += 1;
            }
        }
        let parent = if n == 0 {
            let cities = parents_of(set);
            if cities.is_empty() {
                Parent::None
            } else {
                cities[(h(self.core as u64 * 131 + set as u64, 77) % cities.len() as u64) as usize]
            }
        } else {
            let hood = h(((x.div_euclid(9) as u64) << 32) ^ (y.div_euclid(9) as u32 as u64), 0x5E7 + set as u64);
            wpick(hood, &cand[..n])
        };
        LotArch { set, parent, era: era.min(4), later }
    }

    pub fn to_bytes(&self) -> [u8; 8] {
        [
            self.core.code(),
            self.later.code(),
            self.later_from,
            self.parents[0].code(),
            self.parents[1].code(),
            self.parents[2].code(),
            self.n_parents,
            (self.surprise as u8) | ((self.colonial as u8) << 1),
        ]
    }

    pub fn from_bytes(b: [u8; 8]) -> WorldArch {
        WorldArch {
            core: StyleSet::from_code(b[0]),
            later: StyleSet::from_code(b[1]),
            later_from: b[2],
            parents: [Parent::from_code(b[3]), Parent::from_code(b[4]), Parent::from_code(b[5])],
            n_parents: b[6].min(3),
            surprise: b[7] & 1 != 0,
            colonial: b[7] & 2 != 0,
        }
    }

    /// One line for the debug overlay and the sheets.
    pub fn describe(&self) -> String {
        if self.is_legacy() {
            return "legacy".into();
        }
        let ps: Vec<&str> = self.parents[..self.n_parents as usize].iter().map(|p| p.name()).collect();
        let mut s = format!("{} after {}", self.core.name(), ps.join(", "));
        if self.later != self.core {
            s += &format!("; later {} from era {}", self.later.name(), self.later_from);
        }
        if self.colonial {
            s += " (colonial)";
        } else if self.surprise {
            s += " (surprise)";
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_round_trip() {
        for set in StyleSet::ALL {
            for p in Parent::ALL {
                for era in 0..5 {
                    for later in [false, true] {
                        let a = LotArch { set, parent: p, era, later };
                        assert_eq!(LotArch::unpack(a.pack()), a);
                    }
                }
            }
        }
        assert_eq!(LotArch::unpack(0), LotArch::default());
        let w = WorldArch::pick(77, Biome::Desert);
        assert_eq!(WorldArch::from_bytes(w.to_bytes()), w);
        assert_eq!(WorldArch::from_bytes(WorldArch::LEGACY.to_bytes()), WorldArch::LEGACY);
    }

    #[test]
    fn every_set_has_parents_and_every_parent_a_set() {
        for s in StyleSet::ALL {
            assert!(parents_of(s).len() >= 2, "{s:?} needs 2+ parent cities");
        }
        for p in Parent::ALL {
            assert!(!p.sets().is_empty());
            assert_eq!(Parent::from_code(p.code()), p);
            assert_eq!(Parent::parse(p.name()), Some(p));
        }
    }

    #[test]
    fn sets_fit_the_land_with_surprises() {
        let mut fits = 0;
        let mut surprises = 0;
        let n = 600u64;
        for seed in 0..n {
            let b = Biome::ALL[(seed % 4) as usize];
            let w = WorldArch::pick(seed * 7919, b);
            assert_eq!(w, WorldArch::pick(seed * 7919, b), "deterministic");
            assert!(!w.is_legacy());
            assert!(w.n_parents >= 1);
            for p in &w.parents[..w.n_parents as usize] {
                assert!(p.sets().contains(&w.core) || p.sets().contains(&w.later), "{w:?}");
            }
            if land_weights(b).iter().any(|(s, _)| *s == w.core) {
                fits += 1;
            }
            if w.surprise {
                surprises += 1;
            }
        }
        let rate = surprises as f32 / n as f32;
        assert!((0.10..0.24).contains(&rate), "surprise rate {rate}");
        assert!(fits as f32 / n as f32 > 0.80, "fits {fits}/{n}");
    }

    #[test]
    fn desert_never_builds_nordic_unless_surprised() {
        for seed in 0..400u64 {
            let w = WorldArch::pick(seed, Biome::Desert);
            if !w.surprise {
                assert!(matches!(
                    w.core,
                    StyleSet::Adobe | StyleSet::MiddleEastern | StyleSet::Mediterranean | StyleSet::Modern
                ));
            }
        }
    }

    #[test]
    fn later_set_only_outside_the_core_and_after_its_era() {
        let mut w = WorldArch::with_core(5, StyleSet::American);
        w.later = StyleSet::Modern;
        w.later_from = 3;
        assert_eq!(w.lot(0, 0, 5.0, 10.0, 4).set, StyleSet::American);
        assert_eq!(w.lot(0, 0, 20.0, 10.0, 2).set, StyleSet::American);
        assert_eq!(w.lot(0, 0, 20.0, 10.0, 3).set, StyleSet::Modern);
        assert!(WorldArch::LEGACY.lot(1, 2, 3.0, 4.0, 2).pack() == 0);
    }
}
