//! B251 stage 4 (D207): the land animals, species by species.
//!
//! Every row is a real animal at its real size (shoulder height and body length
//! from the regional field guides: Kingdon's *Mammals of Africa*, Macdonald &
//! Barrett's *Mammals of Europe*, Reid's *Peterson Field Guide to Mammals of
//! North America*, Menkhorst & Knight's *Field Guide to the Mammals of
//! Australia*, Emmons' *Neotropical Rainforest Mammals*, Francis' *Guide to
//! the Mammals of South-east Asia*). Sizes are adult means. The art is drawn
//! from these numbers by [`crate::land`]: nothing here is copied from any
//! image.
//!
//! D205 class factor: **1.0** for every land animal. Animals are street-scale
//! things (the same class as people), so they are at true size against a
//! person (1.75 m = 18 px): a red fox is 4 px at the shoulder, an elephant 33.

use crate::species_data::Realm;
use map::Biome;
use render::palette::{rgb, Color};

/// The body plan the art and the gaits are built on.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Plan {
    /// Deer, antelope, zebra, cattle kin: long legs, a neck, hooves.
    Hoof,
    /// Wild pigs: a heavy wedge on short legs, a long snout.
    Pig,
    /// Dogs and foxes.
    Dog,
    /// Big cats.
    Cat,
    /// Bears: heavy, a shoulder hump, plantigrade.
    Bear,
    /// Low and long: badgers, otters, raccoons, coatis.
    Low,
    /// Rabbits, hares, squirrels, marmots: a bounding gait.
    Bounder,
    /// Kangaroos and wallabies: upright, hopping on the hind feet.
    Hopper,
    /// Elephants.
    Trunk,
    /// The giraffe.
    Giraffe,
    /// Camels.
    Camel,
    /// Monkeys on the ground.
    Ape,
}

/// Horns, antlers, tusks.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Head {
    None,
    /// A branched rack (males): red deer, white-tail, elk, sambar.
    Antlers,
    /// Small spikes (roe deer, chital).
    Spikes,
    /// Broad palms (the moose bull).
    Palms,
    /// Sweeping rack on both sexes (caribou).
    Caribou,
    /// Lyre horns (impala rams, gazelles both sexes).
    Lyre,
    /// Swept-back scimitars (ibex, wild goats).
    Scimitar,
    /// Short hooks (chamois, mountain goat).
    Hooks,
    /// Down-and-up cow horns (wildebeest, musk ox).
    Cow,
    /// Tusks from the lip (boar, warthog).
    Tusks,
    /// Ossicones (giraffe).
    Knobs,
    /// Pronghorn's forked horns.
    Prong,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tail {
    /// A thin hanging tail with a tuft or none (deer, cattle kin, cats).
    Thin,
    /// A brush (foxes, wolves).
    Brush,
    /// A short flag (deer, rabbits: white underside).
    Flag,
    /// Ringed and bushy (raccoon, coati, lemur-like).
    Ringed,
    /// Curled up and over (monkeys, squirrels).
    Curl,
    /// A thick prop (kangaroos).
    Prop,
    /// A tufted rope (lion, zebra, wildebeest, elephant).
    Tuft,
    /// A stub (bears, badgers, pigs' curl).
    Stub,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Coat {
    Plain,
    /// Zebra stripes.
    Zebra,
    /// Rosettes (jaguar, leopard).
    Rosettes,
    /// Giraffe patches.
    Patches,
    /// Tiger stripes.
    Tiger,
    /// A white face with black stripes (badger).
    Badger,
    /// A dark line down the back, a pale rump (roe, caribou...).
    Rump,
    /// A black mask over the eyes (raccoon).
    Mask,
    /// A mane (lion males; zebra's short mane is part of the stripes).
    Mane,
    /// White spots on the flank (chital, fawns).
    Spots,
    /// A dark side band (gazelles, impala).
    Band,
}

/// When an animal is about.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Hours {
    Day,
    /// Dawn and dusk, and part of the night.
    Twilight,
    Night,
    /// Any hour (rests in the heat or the dark in turns).
    Any,
}

/// What an animal does in the layer.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Role {
    /// Grazes and browses in a herd or alone; flees.
    Grazer,
    /// Stalks and chases grazers (never catches them).
    Hunter,
    /// Forages alone (foxes, badgers, bears, pigs): wary, not hunted here.
    Forager,
    /// Keeps near trees (squirrels, monkeys, coatis).
    Treeside,
}

/// One species.
#[derive(Clone, Copy, Debug)]
pub struct Spec {
    pub name: &'static str,
    pub sci: &'static str,
    pub plan: Plan,
    /// Shoulder height, m.
    pub sh: f32,
    /// Body (trunk) length, chest to rump, m.
    pub len: f32,
    /// Trunk depth, m.
    pub depth: f32,
    /// Neck length (m) and its carriage above level (degrees).
    pub neck: f32,
    pub neck_up: f32,
    /// Head length and depth, m.
    pub head: f32,
    pub head_h: f32,
    /// Ear length, m.
    pub ear: f32,
    pub tail: Tail,
    pub tail_len: f32,
    pub horns: Head,
    pub coat: Coat,
    /// Back, belly, dark (legs, markings), light (rump, throat, tail).
    pub back: Color,
    pub belly: Color,
    pub dark: Color,
    pub light: Color,
    /// Walking, trotting and running speeds, m/s.
    pub walk: f32,
    pub trot: f32,
    pub run: f32,
    /// Herd size: min..=max.
    pub herd: (u8, u8),
    pub hours: Hours,
    pub role: Role,
    /// Flight distance from a person, tiles (a tile is about 3.5 m).
    pub shy: f32,
}

const fn spec(
    name: &'static str,
    sci: &'static str,
    plan: Plan,
    size: [f32; 3],
    neck: (f32, f32),
    head: (f32, f32, f32),
    tail: (Tail, f32),
    horns: Head,
    coat: Coat,
    col: [Color; 4],
    speed: [f32; 3],
    herd: (u8, u8),
    hours: Hours,
    role: Role,
    shy: f32,
) -> Spec {
    Spec {
        name,
        sci,
        plan,
        sh: size[0],
        len: size[1],
        depth: size[2],
        neck: neck.0,
        neck_up: neck.1,
        head: head.0,
        head_h: head.1,
        ear: head.2,
        tail: tail.0,
        tail_len: tail.1,
        horns,
        coat,
        back: col[0],
        belly: col[1],
        dark: col[2],
        light: col[3],
        walk: speed[0],
        trot: speed[1],
        run: speed[2],
        herd,
        hours,
        role,
        shy,
    }
}

/// Every land animal in the layer.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Beast {
    RedDeer,
    RoeDeer,
    WhiteTail,
    Moose,
    Elk,
    Caribou,
    Boar,
    Warthog,
    RedFox,
    ArcticFox,
    Fennec,
    Coyote,
    Wolf,
    Dingo,
    Jackal,
    Badger,
    Raccoon,
    RedSquirrel,
    GreySquirrel,
    Rabbit,
    Hare,
    BrownBear,
    BlackBear,
    Zebra,
    Impala,
    Wildebeest,
    Elephant,
    Giraffe,
    Lion,
    Camel,
    Gazelle,
    Pronghorn,
    Jackrabbit,
    Kangaroo,
    Wallaby,
    Capybara,
    Tapir,
    Coati,
    Capuchin,
    Macaque,
    Jaguar,
    Tiger,
    Sambar,
    Chital,
    Ibex,
    Chamois,
    Marmot,
    MuskOx,
    Otter,
    MountainGoat,
}

pub const BEASTS: usize = 50;

impl Beast {
    pub const ALL: [Beast; BEASTS] = [
        Beast::RedDeer,
        Beast::RoeDeer,
        Beast::WhiteTail,
        Beast::Moose,
        Beast::Elk,
        Beast::Caribou,
        Beast::Boar,
        Beast::Warthog,
        Beast::RedFox,
        Beast::ArcticFox,
        Beast::Fennec,
        Beast::Coyote,
        Beast::Wolf,
        Beast::Dingo,
        Beast::Jackal,
        Beast::Badger,
        Beast::Raccoon,
        Beast::RedSquirrel,
        Beast::GreySquirrel,
        Beast::Rabbit,
        Beast::Hare,
        Beast::BrownBear,
        Beast::BlackBear,
        Beast::Zebra,
        Beast::Impala,
        Beast::Wildebeest,
        Beast::Elephant,
        Beast::Giraffe,
        Beast::Lion,
        Beast::Camel,
        Beast::Gazelle,
        Beast::Pronghorn,
        Beast::Jackrabbit,
        Beast::Kangaroo,
        Beast::Wallaby,
        Beast::Capybara,
        Beast::Tapir,
        Beast::Coati,
        Beast::Capuchin,
        Beast::Macaque,
        Beast::Jaguar,
        Beast::Tiger,
        Beast::Sambar,
        Beast::Chital,
        Beast::Ibex,
        Beast::Chamois,
        Beast::Marmot,
        Beast::MuskOx,
        Beast::Otter,
        Beast::MountainGoat,
    ];

    pub fn spec(self) -> &'static Spec {
        &SPECS[self as usize]
    }
}

use Coat as C;
use Head as H;
use Hours as Hr;
use Plan as P;
use Role as R;
use Tail as T;

/// The table, in [`Beast`] order.
pub static SPECS: [Spec; BEASTS] = [
    spec("red deer", "Cervus elaphus", P::Hoof, [1.2, 1.9, 0.62], (0.62, 50.0), (0.42, 0.2, 0.16), (T::Flag, 0.15), H::Antlers, C::Rump,
        [rgb(0x8a, 0x5a, 0x38), rgb(0x9c, 0x7a, 0x58), rgb(0x4a, 0x34, 0x24), rgb(0xd8, 0xc0, 0x98)], [1.3, 3.5, 12.0], (3, 7), Hr::Twilight, R::Grazer, 14.0),
    spec("roe deer", "Capreolus capreolus", P::Hoof, [0.72, 1.1, 0.38], (0.36, 55.0), (0.24, 0.12, 0.11), (T::Stub, 0.03), H::Spikes, C::Rump,
        [rgb(0xa0, 0x5c, 0x30), rgb(0xb0, 0x80, 0x5a), rgb(0x48, 0x30, 0x22), rgb(0xf0, 0xe8, 0xdc)], [1.1, 3.0, 11.0], (1, 3), Hr::Twilight, R::Grazer, 12.0),
    spec("white-tailed deer", "Odocoileus virginianus", P::Hoof, [1.0, 1.7, 0.52], (0.5, 52.0), (0.36, 0.17, 0.15), (T::Flag, 0.25), H::Antlers, C::Plain,
        [rgb(0x96, 0x6c, 0x48), rgb(0xd8, 0xcc, 0xb8), rgb(0x4e, 0x3a, 0x2a), rgb(0xf4, 0xf0, 0xe8)], [1.3, 3.5, 13.0], (2, 6), Hr::Twilight, R::Grazer, 12.0),
    spec("moose", "Alces alces", P::Hoof, [1.9, 2.6, 0.95], (0.55, 30.0), (0.7, 0.32, 0.22), (T::Stub, 0.08), H::Palms, C::Plain,
        [rgb(0x3e, 0x2e, 0x24), rgb(0x52, 0x40, 0x32), rgb(0x8a, 0x7e, 0x70), rgb(0x6a, 0x5a, 0x4a)], [1.4, 4.0, 13.0], (1, 2), Hr::Twilight, R::Grazer, 10.0),
    spec("elk", "Cervus canadensis", P::Hoof, [1.45, 2.3, 0.75], (0.75, 48.0), (0.5, 0.23, 0.18), (T::Stub, 0.1), H::Antlers, C::Rump,
        [rgb(0xa2, 0x7a, 0x52), rgb(0x5a, 0x40, 0x2c), rgb(0x4a, 0x34, 0x26), rgb(0xe0, 0xcc, 0xa0)], [1.4, 3.8, 12.0], (4, 9), Hr::Twilight, R::Grazer, 14.0),
    spec("caribou", "Rangifer tarandus", P::Hoof, [1.15, 1.9, 0.62], (0.55, 40.0), (0.42, 0.2, 0.12), (T::Flag, 0.15), H::Caribou, C::Rump,
        [rgb(0x7a, 0x6a, 0x58), rgb(0xd0, 0xc8, 0xbc), rgb(0x40, 0x36, 0x2e), rgb(0xee, 0xea, 0xe2)], [1.4, 4.0, 12.0], (5, 10), Hr::Any, R::Grazer, 12.0),
    spec("wild boar", "Sus scrofa", P::Pig, [0.85, 1.4, 0.6], (0.1, 5.0), (0.45, 0.28, 0.1), (T::Tuft, 0.25), H::Tusks, C::Plain,
        [rgb(0x4a, 0x40, 0x38), rgb(0x3a, 0x32, 0x2c), rgb(0x24, 0x20, 0x1c), rgb(0x7a, 0x6e, 0x60)], [1.0, 2.5, 10.0], (2, 6), Hr::Twilight, R::Forager, 10.0),
    spec("warthog", "Phacochoerus africanus", P::Pig, [0.7, 1.3, 0.5], (0.1, 10.0), (0.42, 0.26, 0.1), (T::Tuft, 0.4), H::Tusks, C::Plain,
        [rgb(0x6a, 0x5c, 0x52), rgb(0x5a, 0x4e, 0x46), rgb(0x30, 0x28, 0x24), rgb(0xa8, 0x9a, 0x88)], [1.0, 2.8, 12.0], (2, 5), Hr::Day, R::Forager, 10.0),
    spec("red fox", "Vulpes vulpes", P::Dog, [0.4, 0.68, 0.24], (0.16, 40.0), (0.18, 0.1, 0.09), (T::Brush, 0.42), H::None, C::Plain,
        [rgb(0xc8, 0x6a, 0x2c), rgb(0xf0, 0xe8, 0xdc), rgb(0x2a, 0x22, 0x1e), rgb(0xf6, 0xf2, 0xea)], [1.0, 2.5, 13.0], (1, 1), Hr::Twilight, R::Forager, 9.0),
    spec("arctic fox", "Vulpes lagopus", P::Dog, [0.3, 0.58, 0.22], (0.13, 40.0), (0.15, 0.09, 0.05), (T::Brush, 0.32), H::None, C::Plain,
        [rgb(0xee, 0xee, 0xec), rgb(0xf6, 0xf6, 0xf4), rgb(0x6a, 0x66, 0x62), rgb(0xff, 0xff, 0xff)], [1.0, 2.5, 12.0], (1, 1), Hr::Any, R::Forager, 8.0),
    spec("fennec fox", "Vulpes zerda", P::Dog, [0.2, 0.36, 0.14], (0.08, 40.0), (0.09, 0.06, 0.13), (T::Brush, 0.24), H::None, C::Plain,
        [rgb(0xe8, 0xc8, 0x98), rgb(0xf6, 0xec, 0xdc), rgb(0x5a, 0x48, 0x38), rgb(0xfa, 0xf4, 0xea)], [0.8, 2.0, 8.0], (1, 2), Hr::Night, R::Forager, 7.0),
    spec("coyote", "Canis latrans", P::Dog, [0.6, 0.95, 0.32], (0.22, 38.0), (0.24, 0.12, 0.1), (T::Brush, 0.38), H::None, C::Plain,
        [rgb(0x9a, 0x86, 0x6a), rgb(0xd8, 0xcc, 0xb4), rgb(0x4a, 0x40, 0x34), rgb(0xe8, 0xe0, 0xd0)], [1.2, 3.0, 14.0], (1, 3), Hr::Twilight, R::Hunter, 10.0),
    spec("grey wolf", "Canis lupus", P::Dog, [0.8, 1.25, 0.42], (0.3, 36.0), (0.3, 0.15, 0.11), (T::Brush, 0.45), H::None, C::Plain,
        [rgb(0x86, 0x80, 0x78), rgb(0xd4, 0xcc, 0xc0), rgb(0x3a, 0x36, 0x32), rgb(0xe8, 0xe4, 0xdc)], [1.3, 3.2, 15.0], (3, 6), Hr::Twilight, R::Hunter, 12.0),
    spec("dingo", "Canis dingo", P::Dog, [0.56, 1.0, 0.3], (0.22, 40.0), (0.24, 0.12, 0.09), (T::Brush, 0.32), H::None, C::Plain,
        [rgb(0xc8, 0x92, 0x50), rgb(0xf0, 0xe4, 0xcc), rgb(0x7a, 0x5a, 0x34), rgb(0xf8, 0xf2, 0xe6)], [1.2, 3.0, 14.0], (1, 3), Hr::Twilight, R::Hunter, 10.0),
    spec("golden jackal", "Canis aureus", P::Dog, [0.45, 0.8, 0.26], (0.18, 40.0), (0.2, 0.1, 0.09), (T::Brush, 0.28), H::None, C::Plain,
        [rgb(0xb0, 0x8e, 0x5c), rgb(0xe0, 0xd2, 0xb8), rgb(0x4a, 0x3a, 0x2a), rgb(0xee, 0xe6, 0xd6)], [1.1, 2.8, 12.0], (1, 2), Hr::Twilight, R::Hunter, 9.0),
    spec("badger", "Meles meles", P::Low, [0.3, 0.75, 0.24], (0.08, 10.0), (0.2, 0.1, 0.03), (T::Stub, 0.15), H::None, C::Badger,
        [rgb(0x8a, 0x86, 0x82), rgb(0x2a, 0x28, 0x26), rgb(0x1a, 0x18, 0x18), rgb(0xf2, 0xf0, 0xec)], [0.8, 1.6, 7.0], (1, 2), Hr::Night, R::Forager, 7.0),
    spec("raccoon", "Procyon lotor", P::Low, [0.3, 0.6, 0.24], (0.08, 20.0), (0.14, 0.1, 0.05), (T::Ringed, 0.28), H::None, C::Mask,
        [rgb(0x7a, 0x76, 0x72), rgb(0x9a, 0x96, 0x90), rgb(0x2a, 0x28, 0x26), rgb(0xe8, 0xe6, 0xe0)], [0.8, 1.8, 6.0], (1, 3), Hr::Night, R::Forager, 6.0),
    spec("red squirrel", "Sciurus vulgaris", P::Bounder, [0.12, 0.21, 0.09], (0.03, 40.0), (0.06, 0.045, 0.035), (T::Curl, 0.18), H::None, C::Plain,
        [rgb(0xb4, 0x5a, 0x28), rgb(0xf0, 0xe8, 0xd8), rgb(0x6a, 0x32, 0x18), rgb(0xf6, 0xf2, 0xea)], [0.6, 1.5, 5.0], (1, 1), Hr::Day, R::Treeside, 5.0),
    spec("grey squirrel", "Sciurus carolinensis", P::Bounder, [0.13, 0.24, 0.1], (0.03, 40.0), (0.065, 0.05, 0.03), (T::Curl, 0.2), H::None, C::Plain,
        [rgb(0x8c, 0x88, 0x82), rgb(0xe8, 0xe6, 0xe0), rgb(0x5a, 0x50, 0x46), rgb(0xd8, 0xd4, 0xcc)], [0.6, 1.5, 5.0], (1, 1), Hr::Day, R::Treeside, 5.0),
    spec("rabbit", "Oryctolagus cuniculus", P::Bounder, [0.18, 0.38, 0.15], (0.04, 40.0), (0.1, 0.07, 0.09), (T::Flag, 0.05), H::None, C::Plain,
        [rgb(0x8e, 0x7c, 0x66), rgb(0xd0, 0xc6, 0xb4), rgb(0x4e, 0x44, 0x38), rgb(0xfa, 0xf8, 0xf4)], [0.5, 1.6, 9.0], (2, 5), Hr::Twilight, R::Grazer, 6.0),
    spec("brown hare", "Lepus europaeus", P::Bounder, [0.3, 0.55, 0.2], (0.05, 40.0), (0.13, 0.08, 0.12), (T::Flag, 0.08), H::None, C::Plain,
        [rgb(0xa0, 0x80, 0x58), rgb(0xe6, 0xdc, 0xc8), rgb(0x3a, 0x30, 0x26), rgb(0xf6, 0xf2, 0xea)], [0.7, 2.5, 15.0], (1, 2), Hr::Twilight, R::Grazer, 8.0),
    spec("brown bear", "Ursus arctos", P::Bear, [1.15, 2.0, 0.85], (0.3, 10.0), (0.42, 0.28, 0.1), (T::Stub, 0.1), H::None, C::Plain,
        [rgb(0x6a, 0x4a, 0x30), rgb(0x52, 0x3a, 0x26), rgb(0x2e, 0x22, 0x18), rgb(0x8a, 0x6a, 0x48)], [1.2, 2.8, 12.0], (1, 1), Hr::Any, R::Forager, 14.0),
    spec("black bear", "Ursus americanus", P::Bear, [0.9, 1.6, 0.7], (0.25, 10.0), (0.34, 0.22, 0.09), (T::Stub, 0.08), H::None, C::Plain,
        [rgb(0x22, 0x20, 0x1e), rgb(0x1a, 0x18, 0x16), rgb(0x10, 0x0e, 0x0e), rgb(0x9a, 0x7a, 0x5a)], [1.1, 2.6, 11.0], (1, 1), Hr::Any, R::Forager, 12.0),
    spec("plains zebra", "Equus quagga", P::Hoof, [1.3, 2.2, 0.75], (0.75, 45.0), (0.55, 0.24, 0.15), (T::Tuft, 0.45), H::None, C::Zebra,
        [rgb(0xf2, 0xf0, 0xea), rgb(0xf2, 0xf0, 0xea), rgb(0x1a, 0x18, 0x18), rgb(0xff, 0xff, 0xff)], [1.4, 3.8, 15.0], (5, 10), Hr::Day, R::Grazer, 12.0),
    spec("impala", "Aepyceros melampus", P::Hoof, [0.85, 1.3, 0.42], (0.45, 55.0), (0.28, 0.13, 0.12), (T::Flag, 0.28), H::Lyre, C::Band,
        [rgb(0xb8, 0x7a, 0x48), rgb(0xf2, 0xea, 0xdc), rgb(0x3a, 0x2a, 0x20), rgb(0xd8, 0xa8, 0x78)], [1.3, 3.5, 16.0], (6, 12), Hr::Day, R::Grazer, 12.0),
    spec("blue wildebeest", "Connochaetes taurinus", P::Hoof, [1.35, 2.1, 0.8], (0.5, 30.0), (0.55, 0.26, 0.1), (T::Tuft, 0.6), H::Cow, C::Plain,
        [rgb(0x5a, 0x5e, 0x64), rgb(0x46, 0x48, 0x4c), rgb(0x1e, 0x1e, 0x20), rgb(0x8a, 0x8e, 0x92)], [1.3, 3.5, 14.0], (6, 12), Hr::Day, R::Grazer, 12.0),
    spec("African elephant", "Loxodonta africana", P::Trunk, [3.2, 4.4, 2.0], (0.3, 5.0), (1.0, 0.9, 1.7), (T::Tuft, 1.1), H::Tusks, C::Plain,
        [rgb(0x7e, 0x78, 0x74), rgb(0x6e, 0x68, 0x64), rgb(0x4e, 0x4a, 0x48), rgb(0xe8, 0xe2, 0xd6)], [1.5, 3.0, 6.5], (3, 6), Hr::Any, R::Grazer, 12.0),
    spec("giraffe", "Giraffa camelopardalis", P::Giraffe, [3.1, 2.2, 0.9], (2.1, 62.0), (0.6, 0.22, 0.14), (T::Tuft, 0.9), H::Knobs, C::Patches,
        [rgb(0xe8, 0xcc, 0x98), rgb(0xf2, 0xe4, 0xcc), rgb(0x8a, 0x52, 0x2c), rgb(0xf6, 0xee, 0xde)], [1.2, 3.0, 13.0], (2, 5), Hr::Day, R::Grazer, 12.0),
    spec("lion", "Panthera leo", P::Cat, [1.1, 1.9, 0.6], (0.28, 25.0), (0.4, 0.26, 0.08), (T::Tuft, 0.85), H::None, C::Mane,
        [rgb(0xc8, 0x9a, 0x5e), rgb(0xe4, 0xcc, 0xa4), rgb(0x5a, 0x3a, 0x22), rgb(0xf0, 0xe2, 0xc8)], [1.1, 3.0, 15.0], (2, 4), Hr::Twilight, R::Hunter, 10.0),
    spec("dromedary", "Camelus dromedarius", P::Camel, [1.9, 2.4, 0.85], (1.1, 25.0), (0.55, 0.2, 0.08), (T::Tuft, 0.5), H::None, C::Plain,
        [rgb(0xc8, 0xa0, 0x6e), rgb(0xd4, 0xb2, 0x82), rgb(0x7a, 0x5a, 0x3a), rgb(0xe8, 0xd4, 0xb0)], [1.4, 3.5, 11.0], (2, 6), Hr::Day, R::Grazer, 10.0),
    spec("dorcas gazelle", "Gazella dorcas", P::Hoof, [0.6, 1.0, 0.32], (0.36, 55.0), (0.22, 0.1, 0.1), (T::Flag, 0.18), H::Lyre, C::Band,
        [rgb(0xd0, 0xa8, 0x74), rgb(0xf6, 0xf0, 0xe4), rgb(0x5a, 0x44, 0x30), rgb(0xfa, 0xf4, 0xea)], [1.2, 3.5, 18.0], (3, 8), Hr::Twilight, R::Grazer, 12.0),
    spec("pronghorn", "Antilocapra americana", P::Hoof, [0.9, 1.4, 0.45], (0.45, 50.0), (0.3, 0.13, 0.12), (T::Stub, 0.1), H::Prong, C::Rump,
        [rgb(0xc0, 0x8a, 0x52), rgb(0xf6, 0xf2, 0xea), rgb(0x3a, 0x2c, 0x22), rgb(0xfa, 0xf8, 0xf2)], [1.3, 4.0, 20.0], (4, 10), Hr::Day, R::Grazer, 14.0),
    spec("black-tailed jackrabbit", "Lepus californicus", P::Bounder, [0.3, 0.55, 0.2], (0.05, 40.0), (0.13, 0.08, 0.16), (T::Flag, 0.08), H::None, C::Plain,
        [rgb(0xa8, 0x90, 0x70), rgb(0xe8, 0xe0, 0xd0), rgb(0x2a, 0x24, 0x1e), rgb(0xf6, 0xf2, 0xea)], [0.7, 2.5, 15.0], (1, 2), Hr::Twilight, R::Grazer, 8.0),
    spec("red kangaroo", "Osphranter rufus", P::Hopper, [1.4, 1.1, 0.42], (0.25, 70.0), (0.3, 0.14, 0.13), (T::Prop, 1.0), H::None, C::Plain,
        [rgb(0xb4, 0x6a, 0x3a), rgb(0xe8, 0xd8, 0xc4), rgb(0x5a, 0x3a, 0x24), rgb(0xf4, 0xec, 0xe0)], [1.0, 3.0, 13.0], (3, 8), Hr::Twilight, R::Grazer, 10.0),
    spec("agile wallaby", "Notamacropus agilis", P::Hopper, [0.8, 0.7, 0.28], (0.16, 70.0), (0.2, 0.1, 0.09), (T::Prop, 0.7), H::None, C::Plain,
        [rgb(0xa8, 0x8a, 0x62), rgb(0xe6, 0xdc, 0xc8), rgb(0x4a, 0x3a, 0x2a), rgb(0xf2, 0xea, 0xdc)], [0.8, 2.5, 11.0], (2, 5), Hr::Twilight, R::Grazer, 9.0),
    spec("capybara", "Hydrochoerus hydrochaeris", P::Pig, [0.55, 1.15, 0.5], (0.12, 10.0), (0.3, 0.2, 0.05), (T::Stub, 0.0), H::None, C::Plain,
        [rgb(0x8a, 0x64, 0x40), rgb(0x7a, 0x58, 0x38), rgb(0x4a, 0x34, 0x24), rgb(0xa8, 0x82, 0x5a)], [0.8, 2.0, 9.0], (4, 10), Hr::Any, R::Grazer, 7.0),
    spec("lowland tapir", "Tapirus terrestris", P::Pig, [1.0, 1.9, 0.75], (0.2, 10.0), (0.45, 0.25, 0.08), (T::Stub, 0.08), H::None, C::Plain,
        [rgb(0x3e, 0x36, 0x32), rgb(0x34, 0x2e, 0x2a), rgb(0x1e, 0x1a, 0x18), rgb(0xd0, 0xc8, 0xc0)], [0.9, 2.0, 8.0], (1, 1), Hr::Night, R::Forager, 9.0),
    spec("coati", "Nasua nasua", P::Low, [0.3, 0.55, 0.2], (0.08, 20.0), (0.16, 0.07, 0.04), (T::Ringed, 0.5), H::None, C::Plain,
        [rgb(0x8a, 0x64, 0x3c), rgb(0xc8, 0xa8, 0x80), rgb(0x3a, 0x2a, 0x1e), rgb(0xe8, 0xd8, 0xc0)], [0.8, 1.8, 7.0], (4, 10), Hr::Day, R::Treeside, 6.0),
    spec("tufted capuchin", "Sapajus apella", P::Ape, [0.3, 0.42, 0.16], (0.05, 30.0), (0.1, 0.09, 0.03), (T::Curl, 0.45), H::None, C::Plain,
        [rgb(0x6a, 0x4a, 0x30), rgb(0x8a, 0x6a, 0x4a), rgb(0x2a, 0x1e, 0x16), rgb(0xe0, 0xc8, 0xa8)], [0.8, 2.0, 6.0], (4, 9), Hr::Day, R::Treeside, 7.0),
    spec("long-tailed macaque", "Macaca fascicularis", P::Ape, [0.35, 0.48, 0.18], (0.05, 30.0), (0.11, 0.1, 0.03), (T::Thin, 0.5), H::None, C::Plain,
        [rgb(0x8a, 0x7a, 0x60), rgb(0xb8, 0xaa, 0x92), rgb(0x4a, 0x40, 0x34), rgb(0xd8, 0xb8, 0xa0)], [0.9, 2.0, 7.0], (5, 10), Hr::Day, R::Treeside, 6.0),
    spec("jaguar", "Panthera onca", P::Cat, [0.72, 1.6, 0.5], (0.24, 25.0), (0.32, 0.2, 0.06), (T::Thin, 0.6), H::None, C::Rosettes,
        [rgb(0xd0, 0x98, 0x48), rgb(0xf0, 0xe4, 0xcc), rgb(0x22, 0x1a, 0x14), rgb(0xf6, 0xee, 0xde)], [1.0, 2.5, 14.0], (1, 1), Hr::Night, R::Hunter, 12.0),
    spec("tiger", "Panthera tigris", P::Cat, [1.0, 2.0, 0.62], (0.3, 25.0), (0.4, 0.26, 0.07), (T::Thin, 0.9), H::None, C::Tiger,
        [rgb(0xd8, 0x7a, 0x2c), rgb(0xf4, 0xec, 0xe0), rgb(0x1a, 0x16, 0x14), rgb(0xfa, 0xf6, 0xee)], [1.1, 2.8, 15.0], (1, 1), Hr::Twilight, R::Hunter, 14.0),
    spec("sambar", "Rusa unicolor", P::Hoof, [1.3, 2.0, 0.7], (0.6, 45.0), (0.46, 0.22, 0.17), (T::Thin, 0.28), H::Antlers, C::Plain,
        [rgb(0x5e, 0x4a, 0x3a), rgb(0x6e, 0x5a, 0x48), rgb(0x2e, 0x24, 0x1c), rgb(0x9a, 0x86, 0x70)], [1.2, 3.3, 12.0], (1, 4), Hr::Night, R::Grazer, 12.0),
    spec("chital", "Axis axis", P::Hoof, [0.9, 1.4, 0.45], (0.45, 52.0), (0.3, 0.14, 0.13), (T::Flag, 0.2), H::Antlers, C::Spots,
        [rgb(0xb8, 0x6c, 0x34), rgb(0xf2, 0xea, 0xdc), rgb(0x4a, 0x30, 0x20), rgb(0xfa, 0xf6, 0xee)], [1.2, 3.3, 14.0], (5, 12), Hr::Day, R::Grazer, 10.0),
    spec("Alpine ibex", "Capra ibex", P::Hoof, [0.9, 1.4, 0.55], (0.35, 45.0), (0.3, 0.15, 0.09), (T::Stub, 0.12), H::Scimitar, C::Plain,
        [rgb(0x7a, 0x6a, 0x58), rgb(0x9a, 0x8a, 0x76), rgb(0x3a, 0x32, 0x2a), rgb(0xd8, 0xd0, 0xc4)], [0.9, 2.5, 10.0], (3, 7), Hr::Day, R::Grazer, 10.0),
    spec("chamois", "Rupicapra rupicapra", P::Hoof, [0.75, 1.2, 0.42], (0.36, 50.0), (0.26, 0.12, 0.1), (T::Stub, 0.08), H::Hooks, C::Plain,
        [rgb(0x7a, 0x5e, 0x44), rgb(0x8a, 0x6e, 0x52), rgb(0x2a, 0x22, 0x1c), rgb(0xf0, 0xe8, 0xdc)], [1.0, 2.8, 14.0], (3, 8), Hr::Day, R::Grazer, 10.0),
    spec("Alpine marmot", "Marmota marmota", P::Bounder, [0.18, 0.5, 0.2], (0.04, 30.0), (0.1, 0.08, 0.03), (T::Brush, 0.15), H::None, C::Plain,
        [rgb(0x9a, 0x7c, 0x5a), rgb(0xb8, 0xa0, 0x80), rgb(0x4a, 0x3a, 0x2a), rgb(0xd8, 0xcc, 0xb8)], [0.5, 1.2, 4.0], (2, 5), Hr::Day, R::Forager, 6.0),
    spec("musk ox", "Ovibos moschatus", P::Hoof, [1.4, 2.2, 1.0], (0.3, 10.0), (0.5, 0.32, 0.06), (T::Stub, 0.1), H::Cow, C::Plain,
        [rgb(0x3e, 0x2e, 0x24), rgb(0x2a, 0x20, 0x1a), rgb(0x1a, 0x14, 0x10), rgb(0xd8, 0xcc, 0xb4)], [1.0, 2.5, 11.0], (5, 12), Hr::Any, R::Grazer, 10.0),
    spec("Eurasian otter", "Lutra lutra", P::Low, [0.25, 0.7, 0.18], (0.1, 15.0), (0.13, 0.07, 0.02), (T::Thin, 0.4), H::None, C::Plain,
        [rgb(0x5a, 0x40, 0x2c), rgb(0xa8, 0x90, 0x76), rgb(0x2e, 0x22, 0x18), rgb(0xc8, 0xb4, 0x9c)], [0.8, 1.8, 8.0], (1, 2), Hr::Twilight, R::Forager, 7.0),
    spec("mountain goat", "Oreamnos americanus", P::Hoof, [1.0, 1.5, 0.62], (0.35, 40.0), (0.3, 0.15, 0.1), (T::Stub, 0.1), H::Hooks, C::Plain,
        [rgb(0xee, 0xea, 0xe2), rgb(0xe4, 0xe0, 0xd6), rgb(0x2a, 0x28, 0x26), rgb(0xff, 0xff, 0xfc)], [0.9, 2.2, 9.0], (2, 6), Hr::Day, R::Grazer, 10.0),
];

/// Which animals a land and a realm have, with weights (how often a group of
/// each is out). Hunters are listed last and come out rarely.
pub fn roster(biome: Biome, realm: Realm) -> &'static [(Beast, u8)] {
    use Beast::*;
    use Realm::*;
    match (biome, realm) {
        // --- temperate woods and fields ---------------------------------
        (Biome::Temperate | Biome::Mediterranean, Nearctic) => {
            &[(WhiteTail, 10), (GreySquirrel, 6), (Rabbit, 5), (RedFox, 4), (Raccoon, 4), (BlackBear, 1), (Coyote, 2)]
        }
        (Biome::Temperate | Biome::Mediterranean, Australasian) => &[(Kangaroo, 8), (Wallaby, 6), (Rabbit, 5), (RedFox, 3), (Dingo, 1)],
        (Biome::Temperate | Biome::Mediterranean, _) => {
            &[(RedDeer, 8), (RoeDeer, 8), (Boar, 5), (RedFox, 5), (Badger, 4), (RedSquirrel, 5), (Rabbit, 6), (Hare, 3), (BrownBear, 1), (Wolf, 1)]
        }
        (Biome::Highlands, Nearctic) => &[(Elk, 8), (WhiteTail, 4), (Coyote, 3), (Jackrabbit, 3), (BlackBear, 1), (Wolf, 1)],
        (Biome::Highlands, _) => &[(RedDeer, 10), (Hare, 5), (RedFox, 4), (Boar, 3), (Wolf, 1)],
        (Biome::Alpine, Nearctic) => &[(MountainGoat, 8), (Elk, 4), (Marmot, 4), (BlackBear, 1), (Wolf, 1)],
        (Biome::Alpine, _) => &[(Ibex, 8), (Chamois, 7), (Marmot, 6), (RedDeer, 3), (RedFox, 3), (Wolf, 1)],
        // --- the cold ---------------------------------------------------
        (Biome::Tundra, _) => &[(Caribou, 10), (MuskOx, 5), (ArcticFox, 5), (Hare, 3), (Moose, 2), (Wolf, 2)],
        // --- dry lands --------------------------------------------------
        (Biome::Desert, Nearctic) => &[(Jackrabbit, 8), (Pronghorn, 6), (Coyote, 4)],
        (Biome::Desert, Australasian) => &[(Kangaroo, 10), (Dingo, 3), (Rabbit, 3)],
        (Biome::Desert, _) => &[(Camel, 8), (Gazelle, 8), (Fennec, 6), (Jackal, 2)],
        (Biome::Savanna | Biome::Steppe, Australasian) => &[(Kangaroo, 10), (Wallaby, 6), (Dingo, 2)],
        (Biome::Savanna | Biome::Steppe, Indomalayan) => &[(Chital, 10), (Elephant, 4), (Boar, 4), (Macaque, 4), (Tiger, 1)],
        (Biome::Savanna | Biome::Steppe, Neotropical) => &[(Capybara, 8), (Coati, 4), (Jaguar, 1)],
        (Biome::Savanna | Biome::Steppe, Nearctic) => &[(Pronghorn, 8), (Jackrabbit, 5), (Coyote, 3)],
        (Biome::Savanna | Biome::Steppe, _) => {
            &[(Zebra, 10), (Impala, 10), (Wildebeest, 8), (Elephant, 5), (Giraffe, 5), (Warthog, 5), (Jackal, 2), (Lion, 2)]
        }
        // --- wet and hot ------------------------------------------------
        (Biome::Tropical | Biome::Lagoon | Biome::Islands | Biome::Bamboo | Biome::Volcanic, Neotropical) => {
            &[(Capybara, 8), (Coati, 6), (Capuchin, 6), (Tapir, 3), (Jaguar, 1)]
        }
        (Biome::Tropical | Biome::Lagoon | Biome::Islands | Biome::Bamboo | Biome::Volcanic, Australasian) => {
            &[(Wallaby, 8), (Kangaroo, 4), (Dingo, 1)]
        }
        (Biome::Tropical | Biome::Lagoon | Biome::Islands | Biome::Bamboo | Biome::Volcanic, Afrotropical) => {
            &[(Warthog, 6), (Impala, 5), (Elephant, 3), (Jackal, 1)]
        }
        (Biome::Tropical | Biome::Lagoon | Biome::Islands | Biome::Bamboo | Biome::Volcanic, _) => {
            &[(Macaque, 8), (Sambar, 6), (Chital, 5), (Boar, 5), (Elephant, 2), (Tiger, 1)]
        }
        (Biome::Swamp, Nearctic) => &[(WhiteTail, 8), (Raccoon, 6), (Otter, 4), (BlackBear, 1)],
        (Biome::Swamp, Neotropical) => &[(Capybara, 10), (Coati, 3), (Jaguar, 1)],
        (Biome::Swamp, _) => &[(Boar, 8), (RoeDeer, 6), (Otter, 5), (RedFox, 3)],
    }
}

/// The realm a land is in when the wallpaper has no place set.
pub fn default_realm(biome: Biome) -> Realm {
    match biome {
        Biome::Savanna => Realm::Afrotropical,
        Biome::Tropical | Biome::Lagoon | Biome::Islands | Biome::Bamboo | Biome::Volcanic => Realm::Neotropical,
        Biome::Desert => Realm::Palearctic,
        _ => Realm::Palearctic,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_is_in_enum_order_and_sane() {
        for (i, b) in Beast::ALL.iter().enumerate() {
            assert_eq!(*b as usize, i);
            let s = b.spec();
            assert!(s.sh > 0.05 && s.sh < 4.0, "{}", s.name);
            assert!(s.len > s.depth, "{}", s.name);
            assert!(s.walk < s.trot && s.trot < s.run, "{}", s.name);
            assert!(s.herd.0 >= 1 && s.herd.0 <= s.herd.1, "{}", s.name);
        }
    }

    #[test]
    fn every_live_land_has_animals_in_every_realm() {
        let realms = [Realm::Palearctic, Realm::Nearctic, Realm::Neotropical, Realm::Afrotropical, Realm::Indomalayan, Realm::Australasian];
        for b in Biome::ALL {
            for r in realms {
                let ro = roster(b, r);
                assert!(!ro.is_empty());
                assert!(ro.iter().any(|(k, _)| k.spec().role != Role::Hunter), "{b:?} {r:?}");
            }
        }
    }
}
