//! B126: the aircraft kit — every kind of aeroplane the city flies, drawn at
//! true scale (D108/B109) in the same pixel language as the trains and boats.
//!
//! One sprite per (kind, livery). Aircraft are drawn side-on, as the airliner
//! was before this brief: at 1:1 on a phone-sized wallpaper a 3/4 view of a
//! plane 150 px long is a smear of pixels, while the side view reads as a plane
//! at a glance — the tail fin, the cabin windows, the wing and the engine pods
//! are the shapes the eye uses. Nothing here is a real airline: every livery is
//! invented.
//!
//! Sizes are authored in metres and converted at the *vehicle* scale the engine
//! already draws its movers at ([`PX_PER_M`]), then doubled with the tile at the
//! real scale exactly as the trains are (`rail::vehicle_sprite` multiplies by
//! `tile_k()`). Before B126 the airliner sprite was a fixed 29×15 px at both
//! scales, so at the real (2x) scale the owner sees it was drawn at half the world's
//! size — a toy beside an 18 px person.
//!
//! [`Layout`] holds every point in one place: the sprite, the lights drawn on
//! top of it ([`overlay`]) and the damage box (`Scene::mover_rect`) are all
//! built from it, so they cannot drift apart. The sprite set is small and built
//! once ([`bytes`]); nav lights, the lit cabin and the landing gear ride on top
//! of it inside the same damage rect.

use crate::framebuffer::{Framebuffer, Sprite};
use crate::palette::{self, Color};

/// Aircraft pixels per metre at the real scale. The engine's other movers sit
/// at 3–5 px/m horizontally (a bus body is 41 px for 12 m, a train coach 80 px
/// for 26 m); 4 px/m puts a narrow-body airliner at 152 px and a jumbo at 264,
/// which is what makes them read as airliners next to a 40 px bus.
pub const PX_PER_M: f32 = 4.0;

/// The banner's length behind the tug, at the real scale.
const BANNER_LEN: i32 = 108;
/// The tow line between the tug's tail and the banner.
const BANNER_GAP: i32 = 6;

/// The scale in force: 2 at the real (D108) scale, 1 at the old one.
#[inline]
pub fn k() -> i32 {
    map::iso_consts::tile_k()
}

/// The kinds of aircraft (B126). The sim's `AircraftKind` maps onto this by
/// code; a mover's `set` byte carries `code | livery << 4`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// A single-aisle jet (737/A320 class).
    Narrow,
    /// A twin-aisle jet (777/747 class).
    Wide,
    /// A regional turboprop with wing-mounted props (ATR/Dash-8 class).
    Turboprop,
    /// A regional jet with tail-mounted engines (CRJ/E-Jet class).
    RegionalJet,
    /// A high-wing light single (Cessna class).
    Cessna,
    /// A purpose-built agricultural duster.
    CropDuster,
    /// A floatplane on the lake.
    Seaplane,
    /// A light plane towing an advertising banner.
    Banner,
    /// A freight hauler with a high tail and a blunt nose.
    Cargo,
    /// A business jet.
    Private,
}

/// Every kind, in the order the sheet lays them out.
pub const KINDS: [Kind; 10] = [
    Kind::Narrow,
    Kind::Wide,
    Kind::Turboprop,
    Kind::RegionalJet,
    Kind::Cessna,
    Kind::CropDuster,
    Kind::Seaplane,
    Kind::Banner,
    Kind::Cargo,
    Kind::Private,
];

impl Kind {
    pub fn code(self) -> u8 {
        match self {
            Kind::Narrow => 0,
            Kind::Wide => 1,
            Kind::Turboprop => 2,
            Kind::RegionalJet => 3,
            Kind::Cessna => 4,
            Kind::CropDuster => 5,
            Kind::Seaplane => 6,
            Kind::Banner => 7,
            Kind::Cargo => 8,
            Kind::Private => 9,
        }
    }

    pub fn from_code(c: u8) -> Kind {
        match c & 0x0f {
            1 => Kind::Wide,
            2 => Kind::Turboprop,
            3 => Kind::RegionalJet,
            4 => Kind::Cessna,
            5 => Kind::CropDuster,
            6 => Kind::Seaplane,
            7 => Kind::Banner,
            8 => Kind::Cargo,
            9 => Kind::Private,
            _ => Kind::Narrow,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Kind::Narrow => "narrow-body",
            Kind::Wide => "wide-body",
            Kind::Turboprop => "turboprop",
            Kind::RegionalJet => "regional jet",
            Kind::Cessna => "light single",
            Kind::CropDuster => "crop duster",
            Kind::Seaplane => "seaplane",
            Kind::Banner => "banner plane",
            Kind::Cargo => "freighter",
            Kind::Private => "business jet",
        }
    }

    /// How many liveries this kind is drawn in.
    pub fn liveries(self) -> u8 {
        match self {
            Kind::Narrow | Kind::Wide => 4,
            Kind::Turboprop | Kind::RegionalJet | Kind::Cargo => 3,
            Kind::Banner => 3,
            _ => 2,
        }
    }

    /// Does this kind use an airport runway, or does it work the fields, the
    /// water or the beach?
    pub fn airport(self) -> bool {
        matches!(
            self,
            Kind::Narrow
                | Kind::Wide
                | Kind::Turboprop
                | Kind::RegionalJet
                | Kind::Cessna
                | Kind::Cargo
                | Kind::Private
        )
    }

    /// Tiles per second along its route. A jumbo taxies and rolls slowly; a
    /// duster is quick and nimble.
    pub fn speed(self) -> f32 {
        match self {
            Kind::Wide | Kind::Cargo => 3.6,
            Kind::Narrow => 4.2,
            Kind::Turboprop | Kind::RegionalJet => 4.4,
            Kind::Private => 5.0,
            Kind::Cessna | Kind::Seaplane => 4.6,
            Kind::CropDuster | Kind::Banner => 5.2,
        }
    }
}

/// The paint on one airframe.
#[derive(Clone, Copy)]
pub struct Livery {
    pub body: Color,
    pub belly: Color,
    pub trim: Color,
    pub fin: Color,
    /// The airline's (invented) name, for the sheet and the chronicle.
    pub name: &'static str,
}

const WHITE: Color = palette::rgb(0xf2, 0xf4, 0xf6);

/// The livery for `kind`, `i`, wrapping round.
pub fn livery(kind: Kind, i: u8) -> Livery {
    let body = WHITE;
    let belly = palette::rgb(0xc6, 0xcc, 0xd4);
    match kind {
        Kind::Narrow => match i % 4 {
            0 => Livery { body, belly, trim: palette::rgb(0x2e, 0x5a, 0x9a), fin: palette::rgb(0x2e, 0x5a, 0x9a), name: "blue cheat line" },
            1 => Livery { body: palette::rgb(0xf0, 0xe6, 0xd0), belly, trim: palette::rgb(0xb2, 0x2a, 0x28), fin: palette::rgb(0xb2, 0x2a, 0x28), name: "cream and red" },
            2 => Livery { body, belly, trim: palette::rgb(0xe0, 0x7a, 0x22), fin: palette::rgb(0x1e, 0x7a, 0x74), name: "orange over teal" },
            _ => Livery { body: palette::rgb(0xdc, 0xe0, 0xe6), belly, trim: palette::rgb(0x24, 0x50, 0x38), fin: palette::rgb(0x24, 0x50, 0x38), name: "grey and green" },
        },
        Kind::Wide => match i % 4 {
            0 => Livery { body, belly, trim: palette::rgb(0x1e, 0x3c, 0x7a), fin: palette::rgb(0x1e, 0x3c, 0x7a), name: "deep blue" },
            1 => Livery { body, belly, trim: palette::rgb(0xc8, 0x2a, 0x30), fin: palette::rgb(0x8a, 0x1c, 0x22), name: "red band" },
            2 => Livery { body: palette::rgb(0xf4, 0xef, 0xe2), belly, trim: palette::rgb(0xc0, 0x8e, 0x2a), fin: palette::rgb(0xc0, 0x8e, 0x2a), name: "gold on ivory" },
            _ => Livery { body: palette::rgb(0xe6, 0xea, 0xf0), belly, trim: palette::rgb(0x2a, 0x6a, 0x9c), fin: palette::rgb(0xd8, 0x6a, 0x28), name: "blue and orange" },
        },
        Kind::Turboprop => match i % 3 {
            0 => Livery { body, belly, trim: palette::rgb(0x36, 0x6a, 0x9a), fin: palette::rgb(0x36, 0x6a, 0x9a), name: "coastal blue" },
            1 => Livery { body: palette::rgb(0xee, 0xf0, 0xec), belly, trim: palette::rgb(0x9a, 0x2a, 0x62), fin: palette::rgb(0x9a, 0x2a, 0x62), name: "plum" },
            _ => Livery { body, belly, trim: palette::rgb(0xc8, 0x6a, 0x1e), fin: palette::rgb(0xc8, 0x6a, 0x1e), name: "amber" },
        },
        Kind::RegionalJet => match i % 3 {
            0 => Livery { body, belly, trim: palette::rgb(0x2e, 0x5a, 0x9a), fin: palette::rgb(0x2e, 0x5a, 0x9a), name: "blue" },
            1 => Livery { body, belly, trim: palette::rgb(0x1e, 0x6a, 0x5a), fin: palette::rgb(0x1e, 0x6a, 0x5a), name: "teal" },
            _ => Livery { body: palette::rgb(0xe8, 0xe4, 0xda), belly, trim: palette::rgb(0x6a, 0x2a, 0x2a), fin: palette::rgb(0x6a, 0x2a, 0x2a), name: "maroon" },
        },
        Kind::Cessna => match i % 2 {
            0 => Livery { body, belly, trim: palette::rgb(0x2e, 0x5a, 0x9a), fin: palette::rgb(0x2e, 0x5a, 0x9a), name: "white and blue" },
            _ => Livery { body, belly, trim: palette::rgb(0xb2, 0x2a, 0x28), fin: palette::rgb(0xb2, 0x2a, 0x28), name: "white and red" },
        },
        Kind::CropDuster => match i % 2 {
            0 => Livery { body: palette::rgb(0xe6, 0xc0, 0x2a), belly: palette::rgb(0xb8, 0x94, 0x18), trim: palette::rgb(0xf2, 0xf2, 0xe8), fin: palette::rgb(0xf2, 0xf2, 0xe8), name: "yellow duster" },
            _ => Livery { body: palette::rgb(0xee, 0xee, 0xe6), belly: palette::rgb(0xbe, 0xbe, 0xb4), trim: palette::rgb(0xc8, 0x3a, 0x2a), fin: palette::rgb(0xc8, 0x3a, 0x2a), name: "white and red" },
        },
        Kind::Seaplane => match i % 2 {
            0 => Livery { body: palette::rgb(0xe8, 0xc0, 0x3a), belly: palette::rgb(0xb0, 0x8a, 0x1a), trim: palette::rgb(0x2a, 0x4a, 0x7a), fin: palette::rgb(0x2a, 0x4a, 0x7a), name: "yellow bush plane" },
            _ => Livery { body: palette::rgb(0xf0, 0xf2, 0xee), belly: palette::rgb(0xc0, 0xc6, 0xc8), trim: palette::rgb(0x9a, 0x30, 0x28), fin: palette::rgb(0x9a, 0x30, 0x28), name: "floatplane white" },
        },
        Kind::Banner => match i % 3 {
            0 => Livery { body: palette::rgb(0xf0, 0xe8, 0xc0), belly: palette::rgb(0xc0, 0xb4, 0x82), trim: palette::rgb(0xc8, 0x3a, 0x2a), fin: palette::rgb(0xc8, 0x3a, 0x2a), name: "CITYLIVE" },
            1 => Livery { body: palette::rgb(0xe4, 0xf0, 0xf6), belly: palette::rgb(0xb0, 0xc0, 0xc8), trim: palette::rgb(0x1e, 0x6a, 0x9a), fin: palette::rgb(0x1e, 0x6a, 0x9a), name: "BEACH DAY" },
            _ => Livery { body: palette::rgb(0xf6, 0xf0, 0xe0), belly: palette::rgb(0xc6, 0xbe, 0xa8), trim: palette::rgb(0x8a, 0x2a, 0x6a), fin: palette::rgb(0x8a, 0x2a, 0x6a), name: "AIR SHOW" },
        },
        Kind::Cargo => match i % 3 {
            0 => Livery { body: palette::rgb(0xec, 0xe8, 0xda), belly: palette::rgb(0xb8, 0xb2, 0xa2), trim: palette::rgb(0xb2, 0x7a, 0x22), fin: palette::rgb(0xb2, 0x7a, 0x22), name: "parcel brown" },
            1 => Livery { body: palette::rgb(0xe4, 0xe8, 0xea), belly: palette::rgb(0xb4, 0xb8, 0xba), trim: palette::rgb(0xd0, 0x2a, 0x28), fin: palette::rgb(0xd0, 0x2a, 0x28), name: "express red" },
            _ => Livery { body: palette::rgb(0x8a, 0x92, 0x9a), belly: palette::rgb(0x66, 0x6c, 0x74), trim: palette::rgb(0x3a, 0x42, 0x4a), fin: palette::rgb(0x3a, 0x42, 0x4a), name: "grey hauler" },
        },
        Kind::Private => match i % 2 {
            0 => Livery { body, belly, trim: palette::rgb(0xc0, 0x9a, 0x38), fin: palette::rgb(0xc0, 0x9a, 0x38), name: "white and gold" },
            _ => Livery { body: palette::rgb(0x3a, 0x3e, 0x46), belly: palette::rgb(0x26, 0x2a, 0x30), trim: palette::rgb(0xd8, 0xdc, 0xe2), fin: palette::rgb(0xd8, 0xdc, 0xe2), name: "graphite" },
        },
    }
}

// ------------------------------------------------------------------ geometry

/// The shape of one kind, in metres × [`PX_PER_M`] (real-scale pixels).
#[derive(Clone, Copy)]
struct Spec {
    len: i32,
    thick: i32,
    tail: i32,
    wing: i32,
    nose: i32,
    engines: u8,
    /// 0 = jets, 1 = nose prop, 2 = wing props.
    props: u8,
    high_wing: bool,
    floats: bool,
    /// The engines hang on the tail cone instead of the wings.
    tail_engines: bool,
    /// A freighter's blunt nose.
    blunt: bool,
    banner: bool,
}

fn spec(kind: Kind) -> Spec {
    let m = |v: f32| (v * PX_PER_M).round() as i32;
    // The light aircraft are floored: a Cessna is *really* 8 m long, but 33 px
    // on a phone-sized wallpaper is a smudge. The floor is the smallest length
    // that still reads as an aeroplane at 1:1 (a bus is 41 px).
    let fl = |s: Spec, min_len: i32| Spec { len: s.len.max(min_len), ..s };
    match kind {
        Kind::Narrow => Spec { len: m(38.0), thick: m(4.2), tail: m(8.0), wing: m(6.0), nose: m(3.4), engines: 2, props: 0, high_wing: false, floats: false, tail_engines: false, blunt: false, banner: false },
        Kind::Wide => Spec { len: m(70.0), thick: m(6.4), tail: m(12.0), wing: m(10.0), nose: m(6.0), engines: 2, props: 0, high_wing: false, floats: false, tail_engines: false, blunt: false, banner: false },
        Kind::Turboprop => fl(Spec { len: m(27.0), thick: m(3.4), tail: m(5.2), wing: m(4.8), nose: m(3.0), engines: 0, props: 2, high_wing: true, floats: false, tail_engines: false, blunt: false, banner: false }, 84),
        Kind::RegionalJet => fl(Spec { len: m(32.0), thick: m(3.4), tail: m(5.6), wing: m(4.4), nose: m(3.0), engines: 2, props: 0, high_wing: false, floats: false, tail_engines: true, blunt: false, banner: false }, 96),
        Kind::Cessna => fl(Spec { len: m(8.2), thick: m(1.2), tail: m(1.9), wing: m(2.8), nose: m(1.2), engines: 0, props: 1, high_wing: true, floats: false, tail_engines: false, blunt: false, banner: false }, 52),
        Kind::CropDuster => fl(Spec { len: m(10.0), thick: m(1.5), tail: m(2.0), wing: m(3.0), nose: m(2.2), engines: 0, props: 1, high_wing: false, floats: false, tail_engines: false, blunt: false, banner: false }, 56),
        Kind::Seaplane => fl(Spec { len: m(9.5), thick: m(1.4), tail: m(2.0), wing: m(2.8), nose: m(1.2), engines: 0, props: 1, high_wing: true, floats: true, tail_engines: false, blunt: false, banner: false }, 54),
        Kind::Banner => fl(Spec { len: m(6.9), thick: m(1.2), tail: m(1.6), wing: m(2.2), nose: m(1.0), engines: 0, props: 1, high_wing: true, floats: false, tail_engines: false, blunt: false, banner: true }, 44),
        Kind::Cargo => Spec { len: m(40.0), thick: m(5.4), tail: m(8.0), wing: m(6.8), nose: m(2.0), engines: 4, props: 0, high_wing: false, floats: false, tail_engines: false, blunt: true, banner: false },
        Kind::Private => fl(Spec { len: m(16.0), thick: m(1.8), tail: m(3.0), wing: m(2.8), nose: m(2.0), engines: 2, props: 0, high_wing: false, floats: false, tail_engines: true, blunt: false, banner: false }, 72),
    }
}

/// Every pixel position of one aircraft, at the scale in force. The sprite, the
/// lights on top of it and the damage box are all read from here.
#[derive(Clone, Copy, Debug)]
pub struct Layout {
    pub w: i32,
    pub h: i32,
    /// The ground line (the sprite's anchor y).
    pub ground: i32,
    /// The fuselage's first and last column.
    pub x0: i32,
    pub x1: i32,
    pub len: i32,
    pub thick: i32,
    /// The fuselage's top line and centre line.
    pub top: i32,
    pub cy: i32,
    pub wing: i32,
    pub nose: i32,
    /// The fin's top row.
    pub fin_top: i32,
    /// The near and far wing tips (where the nav lights sit).
    pub near_tip: (i32, i32),
    pub far_tip: (i32, i32),
    /// The cabin window row, and its first and last column.
    pub win_y: i32,
    pub win_x0: i32,
    pub win_x1: i32,
    pub floats: bool,
    pub banner: bool,
}

/// The wing's span, how far it drops below (or rises above) the fuselage, and
/// how thick it is drawn. A high-wing aircraft shows its wing as one band above
/// the cabin and only a sliver of the near wing below it; a low-wing jet sweeps
/// both wings well clear of the fuselage, which is what makes the X that reads
/// as an aeroplane at 1:1.
fn wing_dims(sp: &Spec, thick: i32) -> (i32, i32, i32) {
    let k = k();
    let span = ((sp.wing * k).max(k * 12)).max(k * 6);
    let thick2 = (thick / 3).max(2);
    let drop = if sp.high_wing { (thick / 2).max(k * 2) } else { span / 2 };
    (span, drop, thick2)
}

pub fn layout(kind: Kind) -> Layout {
    let k = k();
    let sp = spec(kind);
    let sc = |v: i32| (v * k / 2).max(1);
    let (len, thick, tail, nose) = (sc(sp.len), sc(sp.thick), sc(sp.tail), sc(sp.nose));
    let float_drop = if sp.floats { sc(4) } else { 0 };
    let banner = if sp.banner { BANNER_LEN * k / 2 + BANNER_GAP } else { 0 };
    let (span, drop, wing_th) = wing_dims(&sp, thick);
    // How far the paint reaches above the fuselage, and below it. The ground
    // line is the anchor: the lowest thing the aeroplane hangs (a jet's engine
    // pod, a floatplane's floats, the near wingtip) sits just above it, and the
    // wheels reach it.
    let wing_low = thick / 4 + drop + wing_th;
    let eh = (thick / 2 + k / 2).max(2);
    let pod_low = if sp.engines > 0 && !sp.tail_engines && sp.props == 0 {
        let f = if sp.engines >= 4 { 57 } else { 46 };
        thick / 4 + drop * f / 100 + eh
    } else {
        wing_low
    };
    let above = (tail + sc(1)).max(drop + thick / 4 + wing_th).max(if sp.floats { sc(2) } else { 0}) + sc(2);
    let below_body = wing_low.max(pod_low).max(if sp.floats { float_drop } else { 0 }).saturating_sub(thick / 2);
    let anchor = above + thick + below_body + k;
    let h = anchor + 1;
    // B126 r2 (T118/H216): the wheels stand under the fuselage, not on the
    // near wingtip's line: that wingtip hangs low on screen because it is
    // *nearer*, not lower, and gear legs reaching down to it were about twice
    // the fuselage's depth (stilts). A real airliner's belly clears the
    // ground by about half its depth, so the anchor is there.
    let ground = if sp.floats { anchor } else { (above + thick + (thick / 2).max(k)).min(anchor) };
    let top = above;
    let cy = top + thick / 2;
    let x0 = if sp.banner { 2 + BANNER_LEN * k / 2 + BANNER_GAP } else { 1 };
    let x1 = x0 + len;
    let w = x1 + 2;
    let root = x0 + len * 45 / 100;
    let wy1 = cy + thick / 4;
    let wy0 = cy - thick / 4;
    let near = (root + span, wy1 + drop + wing_th - 1);
    let far = (root + span, wy0 - drop - wing_th);
    let win_y = cy;
    let win_x0 = x0 + nose + len / 22;
    let win_x1 = x0 + len - len / 4;
    Layout {
        w,
        h,
        ground,
        x0,
        x1,
        len,
        thick,
        top,
        cy,
        wing: span,
        nose,
        fin_top: top - tail,
        near_tip: near,
        far_tip: far,
        win_y,
        win_x0,
        win_x1,
        floats: sp.floats,
        banner: sp.banner,
    }
}

/// How far the sprite paints from its anchor, in pixels: `(half width, up,
/// down)`. `Scene::mover_rect` builds the damage box from this, so it is the
/// one place an aircraft's box is defined.
pub fn extent(kind: Kind) -> (i32, i32, i32) {
    let l = layout(kind);
    (l.w / 2 + 1, l.ground, l.h - l.ground + 1)
}

/// The bytes the whole kit holds (for the memory report).
pub fn bytes() -> usize {
    let mut n = 0;
    for kind in KINDS {
        let l = layout(kind);
        n += l.w.max(0) as usize * l.h.max(0) as usize * 4 * kind.liveries() as usize;
    }
    n
}

// ------------------------------------------------------------------- drawing

struct Pen<'a> {
    s: &'a mut Sprite,
}

impl Pen<'_> {
    #[inline]
    fn put(&mut self, x: i32, y: i32, c: Color) {
        if x >= 0 && y >= 0 {
            self.s.set(x as usize, y as usize, c);
        }
    }

    #[inline]
    fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: Color) {
        for yy in y..y + h.max(0) {
            for xx in x..x + w.max(0) {
                self.put(xx, yy, c);
            }
        }
    }

    #[inline]
    fn bar(&mut self, x0: i32, x1: i32, y: i32, th: i32, c: Color) {
        self.rect(x0, y, x1 - x0 + 1, th.max(1), c);
    }
}

/// Paint one aircraft into a fresh sprite (gear up: see [`overlay`]).
pub fn sprite(kind: Kind, livery_i: u8) -> Sprite {
    sprite_livery(kind, livery(kind, livery_i))
}

/// B251 stage 3: the fire service's water bombers, yellow with a red band.
pub fn fire_livery() -> Livery {
    Livery {
        body: palette::rgb(0xf0, 0xc8, 0x2a),
        belly: palette::rgb(0xc0, 0x9a, 0x1a),
        trim: palette::rgb(0xc8, 0x2a, 0x24),
        fin: palette::rgb(0xc8, 0x2a, 0x24),
        name: "fire service",
    }
}

/// One aircraft in a given livery (gear up: see [`overlay`]).
pub fn sprite_livery(kind: Kind, lv: Livery) -> Sprite {
    let k = k();
    let l = layout(kind);
    let sp = spec(kind);
    let mut s = Sprite::new(l.w as usize, l.h as usize);
    {
        let mut p = Pen { s: &mut s };
        if l.banner {
            let bx1 = l.x0 - BANNER_GAP;
            banner(&mut p, k, 1, bx1, l.cy, lv.trim, lv.name);
        }
        // The fin: a solid triangle whose trailing edge is vertical and whose
        // leading edge runs back from the fuselage's top line.
        let fin_w = (l.len * 18 / 100).max(k * 3);
        let (base, tip) = (l.top, l.fin_top);
        for y in tip..=base {
            let t = (y - tip) as f32 / (base - tip).max(1) as f32; // 0 at the top
            let lead = l.x1 - k - (fin_w as f32 * t) as i32;
            p.bar(lead, l.x1 - k, y, 1, lv.fin);
        }
        // The fin's leading edge in the cheat line's colour, so the livery
        // shows at the back of the plane too.
        for y in tip..=base {
            let t = (y - tip) as f32 / (base - tip).max(1) as f32;
            let lead = l.x1 - k - (fin_w as f32 * t) as i32;
            p.bar(lead, lead + k, y, 1, palette::mix(lv.fin, palette::rgb(0xff, 0xff, 0xff), 0.3));
        }
        // The tailplane: a small swept stub each side of the tail cone.
        for r in 0..3 {
            let x = l.x1 - l.len * 12 / 100;
            p.bar(x, l.x1 - k, l.cy - 1 - (r as i32) * k, k, palette::shade(lv.body, 0.84));
        }
        if sp.tail_engines {
            // The engines hang on the tail cone's sides: from the side they
            // read as a pod filling the join of fuselage and fin.
            let ex = l.x1 - l.len * 28 / 100;
            let ew = (l.len / 4).max(k * 2);
            let eh = (l.thick / 2 + k / 2).max(2);
            let ey = l.cy - l.thick / 2 - k / 2;
            p.rect(ex, ey, ew, eh, lv.trim);
            p.rect(ex, ey, ew, 1, palette::shade(lv.trim, 0.7));
            p.rect(ex, ey, k, eh, palette::rgb(0x22, 0x26, 0x2c));
        }
        // The wings. A high-wing aeroplane (a Cessna, a Beaver, a turboprop)
        // shows its wing as one band above the cabin with a strut or a nacelle
        // under it — that is the silhouette that makes a light plane read at
        // 1:1. A jet shows two shallow sweeps back from the root, the shape the
        // old single airliner used and kept because it is what makes a white
        // bar read as an aeroplane.
        let (span, drop, wing_th) = wing_dims(&sp, l.thick);
        let near = palette::shade(lv.belly, 0.9);
        let far = palette::shade(lv.body, 0.86);
        if sp.high_wing {
            let root = l.x0 + l.len * 8 / 100;
            let wy = l.top - wing_th - k * 2;
            for i in 0..span {
                // A touch of dihedral, and the wing's underside shaded.
                let d = i / 10;
                p.rect(root + i, wy - d, 1, wing_th, far);
                p.put(root + i, wy - d + wing_th - 1, near);
            }
            p.bar(root, root + span / 5, wy, wing_th, lv.trim);
            p.bar(root + span - span / 5, root + span, wy, wing_th, lv.trim);
            // Struts down to the fuselage, or the nacelles of a turboprop.
            if sp.props == 2 {
                for f in [26, 68] {
                    let sx = root + span * f / 100;
                    let eh = (l.thick / 2 + k / 2).max(2);
                    p.rect(sx, wy + wing_th, (l.len / 8).max(k * 2), eh, lv.trim);
                    p.rect(sx, wy + wing_th, (l.len / 8).max(k * 2), 1, palette::shade(lv.trim, 0.7));
                }
            } else {
                for f in [24, 74] {
                    let sx = root + span * f / 100;
                    p.rect(sx, wy + wing_th, k.max(1), l.thick - k, palette::shade(lv.body, 0.68));
                }
            }
        } else {
            let wy1 = l.cy + l.thick / 4;
            let wy0 = l.cy - l.thick / 4;
            let root = l.x0 + l.len * 45 / 100;
            // The near wing sweeps the full span; the far one is foreshortened
            // by the view, so it is drawn shorter and shallower and ends behind
            // the cabin instead of crossing the whole aeroplane.
            let fspan = (span * 45 / 100).max(k * 3);
            for i in 0..fspan {
                let d = i * (drop / 2) / fspan.max(1);
                p.rect(root + i, wy0 - d - wing_th, 1, wing_th, far);
            }
            for i in 0..span {
                let d = i * drop / span.max(1);
                p.rect(root + i, wy1 + d, 1, wing_th, near);
            }
            // The wingtips: a livery streak on the outer third of each wing.
            for i in (span * 2 / 3)..span {
                let d = i * drop / span.max(1);
                p.put(root + i, wy1 + d + wing_th - 1, lv.trim);
            }
            p.put(root + fspan - k, wy0 - (drop / 2) - wing_th, lv.trim);
            // Engine pods: both under the near wing, so nothing floats above
            // the cabin. They cascade down the wing's sweep, which is how a pod
            // reads as hanging under a swept wing.
            if !sp.tail_engines && sp.props == 0 {
                let ew = (l.len / 7).max(k * 2);
                let eh = (l.thick / 2 + k / 2).max(2);
                let n = sp.engines.max(2);
                for i in 0..n as i32 {
                    let f = if n == 2 { 28 + i * 18 } else { 18 + i * 13 };
                    let off = span * f / 100;
                    let od = off * drop / span.max(1);
                    let ex = root + off - ew / 2;
                    let ey = wy1 + od;
                    p.rect(ex, ey, ew, eh, lv.trim);
                    p.rect(ex, ey, ew, 1, palette::shade(lv.trim, 0.72));
                    p.rect(ex, ey, k, eh, palette::rgb(0x2a, 0x30, 0x38));
                    p.rect(ex + ew - k, ey, k, eh, palette::rgb(0x36, 0x3c, 0x44));
                }
            }
        }
        // The fuselage goes on last of the airframe, so the wing roots and the
        // tailplane tuck behind it.
        fuselage(&mut p, k, &l, &lv, sp.blunt);
        // Propellers: the disc a spinning blade leaves, in front of the nose or
        // of each nacelle. It is what says "prop plane" rather than "jet".
        if sp.props == 1 {
            // Three columns fading back from the blade's edge: the smear a
            // spinning propeller leaves, wider than the blade so it reads.
            let disc = (l.len / 9).max(k * 3);
            let px = l.x0 - k;
            // A lens of three columns: widest and palest in the middle, so it
            // reads as a disc and not as a pole.
            for col in 0..3 {
                let inset = (col as i32 - 1).abs() * disc / 3;
                let x = px - (2 - col) * k;
                p.bar(x, x + k - 1, l.cy - disc + inset, disc * 2 - inset * 2 + 1, palette::shade(lv.body, 0.42 + 0.16 * col as f32));
            }
            p.bar(px - k, px - 1, l.cy - k / 2, k, palette::rgb(0x2a, 0x2e, 0x36));
        } else if sp.props == 2 {
            let wspan = (l.len * 38 / 100).max(k * 6);
            let root = l.x0 + l.len * 8 / 100;
            let wy = l.top - (l.thick / 3).max(2) - k;
            for f in [26, 68] {
                let sx = root + wspan * f / 100;
                let disc = (l.len / 7).max(k * 3);
                p.bar(sx - k, sx, wy + (l.thick / 3).max(2) - disc, disc + 1, palette::shade(lv.body, 0.72));
                p.bar(sx - k, sx, wy + (l.thick / 3).max(2) - disc, k.max(1), palette::rgb(0x2e, 0x32, 0x3a));
            }
        }
        // The cabin windows and the cheat line. A freighter has none: its
        // windows would be a passenger aeroplane's.
        let win_h = (l.thick / 4).max(1);
        if sp.blunt {
            // nothing but the freight door line and the cheat stripe
        } else if sp.tail_engines {
            for i in 1..5 {
                let x = l.x0 + l.len * (22 + i * 11) / 100;
                p.rect(x, l.win_y - win_h / 2, (l.thick / 3).max(1), win_h, palette::rgb(0x28, 0x32, 0x40));
            }
        } else {
            let step = (l.len / 20).max(k * 3);
            let mut x = l.win_x0;
            while x < l.win_x1 {
                p.rect(x, l.win_y - win_h / 2, (step / 2).max(1), win_h, palette::rgb(0x28, 0x32, 0x40));
                x += step;
            }
        }
        let cl0 = if sp.blunt { l.x0 + l.nose } else { l.win_x0 + k };
        let cl1 = l.win_x1 - l.len / 8;
        p.bar(cl0, cl1, l.win_y + win_h + win_h / 2, k.max(1), lv.trim);
        // The cockpit glass at the nose.
        p.rect(l.x0 + l.nose / 2, l.top + (l.thick / 6).max(1), (l.nose / 2).max(k), win_h, palette::rgb(0x1e, 0x2a, 0x38));
        if sp.blunt {
            p.bar(l.x0 + 1, l.x0 + 1 + l.nose, l.win_y + l.thick / 4, 1, palette::shade(lv.body, 0.66));
        }
        if l.floats {
            let fl = palette::rgb(0xc8, 0xcc, 0xd0);
            for i in 0..2 {
                let y = l.ground - 1 - i * (k * 3);
                p.bar(l.x0 + l.nose / 2, l.x1 - l.nose - 1, y, (k + 1).max(2), fl);
                p.bar(l.x0 + l.nose / 2, l.x0 + l.nose / 2 + 1, y - 1, 1, fl);
                p.bar(l.x1 - l.nose - 2, l.x1 - l.nose - 1, y - 1, 1, fl);
                p.bar(l.x0 + l.nose / 2, l.x1 - l.nose - 1, y + (k + 1).max(2) - 1, 1, palette::shade(fl, 0.7));
            }
            for i in 0..2 {
                let x = l.x0 + l.len / 3 + i * (l.len / 4);
                p.bar(x, x, l.top + l.thick, l.ground - l.top - l.thick - 1, palette::rgb(0x8a, 0x90, 0x98));
            }
        }
    }
    s.set_anchor(l.w / 2, l.ground);
    s
}

#[allow(clippy::too_many_arguments)]
fn fuselage(p: &mut Pen, k: i32, l: &Layout, lv: &Livery, blunt: bool) {
    let hi = palette::mix(lv.body, palette::rgb(0xff, 0xff, 0xff), 0.45);
    // The tail cone sweeps up into the fin, the way a jet's does.
    let cone_len = (l.len * 16 / 100).max(k * 4);
    let cone_rise = (l.thick * 3 / 4).max(k);
    for x in l.x0..=l.x1 {
        let from_nose = (x - l.x0) as f32 / (l.nose * 2).max(1) as f32;
        let mut t0 = l.top;
        let mut t1 = l.top + l.thick - 1;
        if blunt {
            if x - l.x0 < l.nose {
                t0 += k;
                t1 -= k;
            }
        } else {
            // A rounded nose: the top and bottom lines curve in over two nose
            // lengths' worth of fuselage.
            let cut = ((1.0 - from_nose).max(0.0) * (l.thick as f32 * 0.45)) as i32;
            t0 += cut;
            t1 -= cut;
        }
        if x > l.x1 - cone_len {
            let t = (x - (l.x1 - cone_len)) as f32 / cone_len as f32;
            t0 -= (t * cone_rise as f32) as i32;
            t1 -= ((t * cone_rise as f32) * 0.75) as i32;
        }
        if t1 < t0 {
            continue;
        }
        for y in t0..=t1 {
            let c = if y == t0 {
                hi
            } else if y >= t1 - (l.thick / 4).max(1) {
                lv.belly
            } else {
                lv.body
            };
            p.put(x, y, c);
        }
    }
}

fn banner(p: &mut Pen, k: i32, x0: i32, x1: i32, cy: i32, c: Color, text: &'static str) {
    let h = (k * 5).max(5);
    let top = cy - h + 1;
    let paper = palette::rgb(0xf6, 0xf4, 0xea);
    p.bar(x0, x1, top, h, paper);
    p.bar(x0, x1, top, 1, palette::shade(paper, 0.78));
    p.bar(x0, x1, top + h - 1, 1, palette::shade(paper, 0.7));
    p.bar(x1, x1 + BANNER_GAP, cy, 1, palette::rgb(0x6a, 0x6e, 0x74));
    // 3×5 letters, one sprite pixel per glyph pixel at 1x and two at 2x.
    let px = k.max(1);
    let gw = 3 * px;
    let gap = px;
    let n = text.chars().count() as i32;
    let need = n * (gw + gap) - gap;
    let mut x = x0 + ((x1 - x0 - need) / 2).max(1);
    for ch in text.chars() {
        for (row, bits) in glyph(ch).iter().enumerate() {
            for col in 0..3 {
                if bits & (1 << (2 - col)) != 0 {
                    p.rect(x + col * px, top + px + row as i32 * px, px, px, c);
                }
            }
        }
        x += gw + gap;
    }
}

/// A 3×5 font, one byte per row, bit 2 = leftmost.
pub fn glyph(c: char) -> [u8; 5] {
    match c.to_ascii_uppercase() {
        'A' => [0b010, 0b101, 0b111, 0b101, 0b101],
        'B' => [0b110, 0b101, 0b110, 0b101, 0b110],
        'C' => [0b011, 0b100, 0b100, 0b100, 0b011],
        'D' => [0b110, 0b101, 0b101, 0b101, 0b110],
        'E' => [0b111, 0b100, 0b110, 0b100, 0b111],
        'F' => [0b111, 0b100, 0b110, 0b100, 0b100],
        'G' => [0b011, 0b100, 0b101, 0b101, 0b011],
        'H' => [0b101, 0b101, 0b111, 0b101, 0b101],
        'I' => [0b111, 0b010, 0b010, 0b010, 0b111],
        'J' => [0b001, 0b001, 0b001, 0b101, 0b010],
        'K' => [0b101, 0b101, 0b110, 0b101, 0b101],
        'L' => [0b100, 0b100, 0b100, 0b100, 0b111],
        'M' => [0b101, 0b111, 0b111, 0b101, 0b101],
        'N' => [0b111, 0b101, 0b101, 0b101, 0b101],
        'O' => [0b010, 0b101, 0b101, 0b101, 0b010],
        'P' => [0b110, 0b101, 0b110, 0b100, 0b100],
        'Q' => [0b010, 0b101, 0b101, 0b110, 0b011],
        'R' => [0b110, 0b101, 0b110, 0b101, 0b101],
        'S' => [0b011, 0b100, 0b010, 0b001, 0b110],
        'T' => [0b111, 0b010, 0b010, 0b010, 0b010],
        'U' => [0b101, 0b101, 0b101, 0b101, 0b111],
        'V' => [0b101, 0b101, 0b101, 0b101, 0b010],
        'W' => [0b101, 0b101, 0b111, 0b111, 0b101],
        'X' => [0b101, 0b101, 0b010, 0b101, 0b101],
        'Y' => [0b101, 0b101, 0b010, 0b010, 0b010],
        'Z' => [0b111, 0b001, 0b010, 0b100, 0b111],
        '0' => [0b111, 0b101, 0b101, 0b101, 0b111],
        '1' => [0b010, 0b110, 0b010, 0b010, 0b111],
        '2' => [0b110, 0b001, 0b010, 0b100, 0b111],
        '3' => [0b110, 0b001, 0b010, 0b001, 0b110],
        '4' => [0b101, 0b101, 0b111, 0b001, 0b001],
        '5' => [0b111, 0b100, 0b110, 0b001, 0b110],
        '6' => [0b011, 0b100, 0b111, 0b101, 0b111],
        '7' => [0b111, 0b001, 0b010, 0b010, 0b010],
        '8' => [0b111, 0b101, 0b111, 0b101, 0b111],
        '9' => [0b111, 0b101, 0b111, 0b001, 0b110],
        '-' => [0b000, 0b000, 0b111, 0b000, 0b000],
        '.' => [0b000, 0b000, 0b000, 0b000, 0b010],
        ':' => [0b000, 0b010, 0b000, 0b010, 0b000],
        _ => [0; 5],
    }
}

/// Block text for the contact sheet, in the same 3×5 font the banners use.
pub fn draw_label(fb: &mut Framebuffer, x: i32, y: i32, text: &str, px: i32, c: Color) {
    let px = px.max(1);
    let mut cx = x;
    for ch in text.chars() {
        for (row, bits) in glyph(ch).iter().enumerate() {
            for col in 0..3 {
                if bits & (1 << (2 - col)) != 0 {
                    fb.fill_rect(cx + col * px, y + row as i32 * px, px, px, c);
                }
            }
        }
        cx += 4 * px;
    }
}

/// What rides on top of the sprite: the landing gear while it is low, the cabin
/// lit after dark, the navigation lights and the strobe at night. Painted
/// inside the sprite's own box so the damage rect stays tight.
#[allow(clippy::too_many_arguments)]
pub fn overlay(fb: &mut Framebuffer, kind: Kind, ax: i32, ay: i32, night: bool, lift: i32, age: f32, flip: bool) {
    let l = layout(kind);
    let px = |x: i32, y: i32| -> (i32, i32) {
        let sxx = if flip { l.w - 1 - x } else { x };
        (ax + sxx, ay + y)
    };
    let k = k();
    // The gear: down while it is low and slow, up once it has climbed.
    if lift <= 14 && !l.floats {
        let tyre = palette::rgb(0x2a, 0x2c, 0x30);
        let strut = palette::rgb(0x8a, 0x8e, 0x94);
        let belly = l.cy + l.thick / 2;
        for xx in [l.x0 + l.len / 6, l.x0 + l.len * 3 / 5] {
            let (gx, _) = px(xx, belly);
            // A gear leg from the belly down to the wheels on the ground line.
            fb.fill_rect(gx, ay + belly, k, (l.ground - belly).max(k), strut);
            fb.fill_rect(gx - k / 2, ay + l.ground, k + k / 2, 1, tyre);
        }
    }
    if !night {
        return;
    }
    // The cabin: a warm strip where the windows are, so a plane at night reads
    // as a plane full of people.
    let warm = palette::rgb(0xff, 0xd8, 0x8a);
    if !kind_is_freight(kind) {
        let (x0, y0) = px(l.win_x0, l.win_y - l.thick / 6);
        let (x1, _) = px(l.win_x1, l.win_y);
        let (a, b) = if x0 <= x1 { (x0, x1) } else { (x1, x0) };
        for x in a..b {
            if (x - a) % 3 != 0 {
                fb.put_blended(x, y0, warm, 0.8);
            }
        }
    }
    // Navigation lights: red on the near (port) wing tip, green on the far
    // (starboard), and a white strobe on the fin twice a second.
    let (nx, ny) = px(l.near_tip.0, l.near_tip.1);
    fb.put_blended(nx, ny, palette::rgb(0xff, 0x3a, 0x2a), 0.95);
    let (fx, fy) = px(l.far_tip.0, l.far_tip.1);
    fb.put_blended(fx, fy, palette::rgb(0x3a, 0xff, 0x60), 0.95);
    if (age * 2.0) as i32 % 2 == 0 {
        let (sx, sy) = px(l.x1 - l.len / 10, l.fin_top);
        fb.put_blended(sx, sy, palette::rgb(0xff, 0xff, 0xf4), 1.0);
        fb.put_blended(sx + 1, sy, palette::rgb(0xff, 0xff, 0xf4), 0.6);
    }
}

fn kind_is_freight(kind: Kind) -> bool {
    kind == Kind::Cargo
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The world scale is process-wide, so the two tests that care about it run
    /// one at a time.
    static SCALE: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn every_kind_and_livery_draws_inside_its_extent() {
        let _guard = SCALE.lock().unwrap_or_else(|e| e.into_inner());
        // The damage rect is built from `extent`; a sprite that paints outside
        // it leaves a smear behind when the aircraft moves on.
        for kind in KINDS {
            let (hw, up, down) = extent(kind);
            for i in 0..kind.liveries() {
                let s = sprite(kind, i);
                assert!(s.w as i32 <= hw * 2 + 1, "{kind:?} {i}: {} wide, box {}", s.w, hw * 2);
                assert!(s.ay <= up, "{kind:?} {i}: anchor {} above box {up}", s.ay);
                assert!(s.h as i32 - s.ay <= down, "{kind:?} {i}: {} below anchor, box {down}", s.h as i32 - s.ay);
                let painted = s.px.iter().filter(|&&c| c != palette::TRANSPARENT).count();
                let k = k() as usize;
                assert!(painted > 40 * k * k, "{kind:?} {i} paints only {painted} px");
            }
        }
    }

    #[test]
    fn the_world_scale_doubles_the_aircraft() {
        let _guard = SCALE.lock().unwrap_or_else(|e| e.into_inner());
        let _shared = crate::worldscale::SCALE_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        // B126: at the real (2x) scale the aircraft must double with the world,
        // as the trains do — before this brief the airliner sprite did not.
        let old = map::iso_consts::real();
        map::iso_consts::set_real(false);
        let a = sprite(Kind::Narrow, 0);
        map::iso_consts::set_zoom();
        let b = sprite(Kind::Narrow, 0);
        let (e2, _, _) = extent(Kind::Narrow);
        map::iso_consts::set_real(old);
        assert!((b.w as f32 / a.w as f32 - 2.0).abs() < 0.12, "{} -> {}", a.w, b.w);
        assert!(b.w as i32 <= e2 * 2 + 1);
    }

    #[test]
    fn the_sizes_follow_the_aircraft_they_claim_to_be() {
        let len = |kd: Kind| layout(kd).w;
        assert!(len(Kind::Wide) > len(Kind::Narrow), "a jumbo is the longest");
        assert!(len(Kind::Banner) > len(Kind::Narrow), "the banner trails");
        assert!(len(Kind::Narrow) > len(Kind::Turboprop));
        assert!(len(Kind::Turboprop) > len(Kind::Private));
        assert!(len(Kind::Private) > len(Kind::CropDuster));
        assert!(len(Kind::CropDuster) > len(Kind::Cessna));
        assert!(layout(Kind::Wide).h > layout(Kind::Narrow).h, "and the tallest");
        let _ = k();
    }
}
