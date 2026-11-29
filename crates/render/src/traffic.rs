//! Traffic sprites (B29): cars, vans, buses, trucks, taxis and emergency
//! vehicles as placeholder pixel blocks with the right iso direction, plus
//! headlights and flashing lights.
//!
//! The sim owns where everything is; this module only knows how to draw a
//! vehicle of a given kind at a given pose. Sprites are built once per kind and
//! direction (four axes) at start-up, so a frame is blits and a few glow pixels.

use crate::framebuffer::{Framebuffer, Sprite};
use crate::iso::{Camera, height_unit};
use crate::palette::{self, pal, Color};
use map::TileMap;

/// What is drawn, mirrored from `sim::traffic::VehicleKind` without the
/// dependency (the renderer never depends on the sim).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// A horse and cart (B49): the village's traffic before the motor car.
    Cart,
    Car,
    Van,
    Taxi,
    Bus,
    Truck,
    /// An electric car (B49/D72): quiet, no exhaust, a green plate.
    Ev,
    Emergency,
    /// B75: a cycle, scooter or motorbike — narrow and quick.
    Bike,
}

/// D150/B159: every road vehicle is drawn 12 percent narrower (not shorter) so
/// two cars pass in a street with a clear gap. Render only: footprints are the sim's.
pub const CAR_WIDTH_K: f32 = 0.88;

impl Kind {
    /// Body length along the road, in screen pixels (B32: 2x the 32-px art,
    /// which keeps the same world size on a 64-px tile).
    pub fn length_px(self) -> i32 {
        (map::iso_consts::art_k() * self.length_1x() as f32).round() as i32
    }

    fn length_1x(self) -> i32 {
        match self {
            Kind::Cart => 16,
            Kind::Car | Kind::Taxi | Kind::Ev => 14,
            Kind::Van => 18,
            Kind::Truck => 22,
            Kind::Bus => 28,
            Kind::Emergency => 20,
            Kind::Bike => 6,
        }
    }

    /// Body width across the road, in pixels.
    pub fn width_px(self) -> i32 {
        (map::iso_consts::art_k() * self.width_1x() as f32 * CAR_WIDTH_K).round() as i32
    }

    fn width_1x(self) -> i32 {
        match self {
            Kind::Cart => 6,
            Kind::Car | Kind::Taxi | Kind::Ev => 7,
            Kind::Van => 8,
            Kind::Truck => 9,
            Kind::Bus => 9,
            Kind::Emergency => 8,
            Kind::Bike => 3,
        }
    }

    /// Height above the road, in pixels.
    pub fn height_px(self) -> i32 {
        (self.height_1x() as f32 * hk(self.height_1x() as f32)).round() as i32
    }

    fn height_1x(self) -> i32 {
        match self {
            // The cart reads as a low flat bed with a load, not a car.
            Kind::Cart => 4,
            Kind::Car | Kind::Taxi => 6,
            Kind::Ev => 5,
            Kind::Van => 9,
            Kind::Truck => 11,
            Kind::Bus => 11,
            Kind::Emergency => 8,
            Kind::Bike => 3,
        }
    }

    /// How many colours this kind is drawn in (a car's paint, an EV's).
    pub fn variants(self) -> u8 {
        match self {
            Kind::Car => pal::CAR_BODY.len() as u8,
            Kind::Ev => pal::EV_BODY.len() as u8,
            Kind::Bike => 4,
            _ => 1,
        }
    }

    fn body(self, variant: u8) -> Color {
        match self {
            Kind::Cart => pal::CART,
            Kind::Car => palette::jitter(pal::CAR_BODY[variant as usize % pal::CAR_BODY.len()], 0.5, 0.08),
            Kind::Taxi => pal::TAXI,
            Kind::Ev => palette::jitter(pal::EV_BODY[variant as usize % pal::EV_BODY.len()], 0.5, 0.06),
            Kind::Van => pal::VAN,
            Kind::Bus => pal::BUS,
            Kind::Truck => pal::TRUCK,
            Kind::Emergency => pal::EMERGENCY,
            Kind::Bike => palette::rgb(0x3a, 0x3e, 0x48),
        }
    }
}

/// D108: the height multiplier of a vehicle box at the 2x tile. Length and width
/// double with the tile; the height grows a little more (x3.3 for a car, x2.8 for
/// a bus) so that, after the sim's 0.74 shrink, a car body stands about 15 px
/// beside an 18 px person and a bus is clearly taller than the car.
pub fn hk(h: f32) -> f32 {
    if !map::iso_consts::real() {
        1.0
    } else if map::iso_consts::zoom() {
        if h <= 9.0 { 3.3 } else { 2.8 }
    } else if h <= 9.0 {
        // B157: on the 64 px tile a car is 1.4x as long as the old one but its body stands at
        // the person's ratio: about 11 px for a saloon, a bus a head above a person.
        2.6
    } else {
        2.2
    }
}

/// B75/D83: the *body* of a vehicle, on top of its class. The class (`Kind`)
/// says how it drives — a car, a van, a lorry, a bus; the style says what it
/// looks like, which is what a street full of traffic is actually made of.
/// Invented designs throughout: no real makes, marks or logos.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Style {
    #[default]
    Hatchback,
    Saloon,
    Estate,
    Suv,
    Pickup,
    Minivan,
    CityCar,
    Sports,
    Convertible,
    Classic,
    Camper,
    Motorbike,
    Scooter,
    Bicycle,
    DeliveryVan,
    BoxTruck,
    Lorry,
    BinLorry,
    Sweeper,
    IceCream,
    Coach,
    SchoolBus,
    TowTruck,
    Mixer,
    CraneTruck,
    Tractor,
    /// B75: the three classes that keep their own art — a taxi's roof sign, an
    /// emergency vehicle's white body, the village cart.
    Taxi,
    Emergency,
    Cart,
    /// B76: the winter service — a snowplough with its blade down and a gritter
    /// with its hopper. They come out when snow is lying.
    Plough,
    Gritter,
    /// B150: the response liveries — a red fire engine with its ladder, a
    /// white ambulance with a high-visibility band, a police car with a
    /// blue band and a light bar.
    FireEngine,
    Ambulance,
    Police,
    /// B123: the aerial ladder truck (a long red body with the ladder bedded
    /// along its roof; the raised ladder is the scene's), the chief's red car
    /// with its light bar, and the village's horse-drawn pumper.
    FireLadder,
    FireChief,
    FirePumper,
}

impl Style {
    /// Every style, in index order (the sim's `style` byte indexes this).
    pub const ALL: [Style; 37] = [
        Style::Hatchback,
        Style::Saloon,
        Style::Estate,
        Style::Suv,
        Style::Pickup,
        Style::Minivan,
        Style::CityCar,
        Style::Sports,
        Style::Convertible,
        Style::Classic,
        Style::Camper,
        Style::Motorbike,
        Style::Scooter,
        Style::Bicycle,
        Style::DeliveryVan,
        Style::BoxTruck,
        Style::Lorry,
        Style::BinLorry,
        Style::Sweeper,
        Style::IceCream,
        Style::Coach,
        Style::SchoolBus,
        Style::TowTruck,
        Style::Mixer,
        Style::CraneTruck,
        Style::Tractor,
        Style::Taxi,
        Style::Emergency,
        Style::Cart,
        Style::Plough,
        Style::Gritter,
        Style::FireEngine,
        Style::Ambulance,
        Style::Police,
        Style::FireLadder,
        Style::FireChief,
        Style::FirePumper,
    ];

    pub fn from_u8(v: u8) -> Style {
        *Self::ALL.get(v as usize).unwrap_or(&Style::Hatchback)
    }

    pub fn to_u8(self) -> u8 {
        Self::ALL.iter().position(|s| *s == self).unwrap_or(0) as u8
    }

    pub fn name(self) -> &'static str {
        match self {
            Style::Hatchback => "hatchback",
            Style::Saloon => "saloon",
            Style::Estate => "estate",
            Style::Suv => "suv",
            Style::Pickup => "pickup",
            Style::Minivan => "minivan",
            Style::CityCar => "city car",
            Style::Sports => "sports car",
            Style::Convertible => "convertible",
            Style::Classic => "classic",
            Style::Camper => "campervan",
            Style::Motorbike => "motorbike",
            Style::Scooter => "scooter",
            Style::Bicycle => "bicycle",
            Style::DeliveryVan => "delivery van",
            Style::BoxTruck => "box truck",
            Style::Lorry => "articulated lorry",
            Style::BinLorry => "bin lorry",
            Style::Sweeper => "street sweeper",
            Style::IceCream => "ice-cream van",
            Style::Coach => "tour coach",
            Style::SchoolBus => "school bus",
            Style::TowTruck => "tow truck",
            Style::Mixer => "cement mixer",
            Style::CraneTruck => "crane truck",
            Style::Tractor => "tractor",
            Style::Taxi => "taxi",
            Style::Emergency => "emergency vehicle",
            Style::Cart => "cart",
            Style::Plough => "snowplough",
            Style::Gritter => "gritter",
            Style::FireEngine => "fire engine",
            Style::Ambulance => "ambulance",
            Style::Police => "police cruiser",
            Style::FireLadder => "aerial ladder truck",
            Style::FireChief => "fire chief's car",
            Style::FirePumper => "horse-drawn pumper",
        }
    }

    /// Length, width and height in pixels (a saloon is 15x7x6, the old car).
    pub fn dims(self) -> (f32, f32, f32) {
        let k = map::iso_consts::art_k();
        let (l, w, h) = self.dims_1x();
        (l * k, w * k * CAR_WIDTH_K, h * hk(h))
    }

    fn dims_1x(self) -> (f32, f32, f32) {
        match self {
            Style::Hatchback => (13.0, 7.0, 6.0),
            Style::Saloon => (15.0, 7.0, 6.0),
            Style::Estate => (17.0, 7.0, 6.5),
            Style::Suv => (15.0, 8.0, 8.0),
            Style::Pickup => (17.0, 8.0, 7.5),
            Style::Minivan => (16.0, 8.0, 8.5),
            Style::CityCar => (11.0, 6.0, 6.0),
            Style::Sports => (14.0, 7.0, 4.5),
            Style::Convertible => (14.0, 7.0, 5.0),
            Style::Classic => (15.0, 7.0, 7.5),
            Style::Camper => (19.0, 8.0, 10.0),
            Style::Motorbike => (7.0, 3.0, 5.0),
            Style::Scooter => (6.0, 3.0, 5.0),
            Style::Bicycle => (5.0, 2.0, 4.0),
            Style::DeliveryVan => (17.0, 8.0, 9.0),
            Style::BoxTruck => (20.0, 9.0, 11.0),
            Style::Lorry => (29.0, 9.0, 12.0),
            Style::BinLorry => (20.0, 9.0, 10.0),
            Style::Sweeper => (18.0, 9.0, 8.0),
            Style::IceCream => (17.0, 8.0, 9.0),
            Style::Coach => (30.0, 9.0, 12.0),
            Style::SchoolBus => (26.0, 9.0, 11.0),
            Style::TowTruck => (20.0, 9.0, 8.0),
            Style::Mixer => (22.0, 9.0, 10.0),
            Style::CraneTruck => (24.0, 9.0, 8.0),
            Style::Tractor => (16.0, 8.0, 9.0),
            Style::Taxi => (15.0, 7.0, 6.0),
            Style::Emergency => (20.0, 8.0, 8.0),
            Style::Cart => (10.0, 6.0, 3.0),
            Style::Plough => (20.0, 9.0, 9.0),
            Style::Gritter => (20.0, 9.0, 11.0),
            Style::FireEngine => (24.0, 9.0, 10.0),
            Style::Ambulance => (19.0, 8.5, 10.0),
            Style::Police => (16.0, 7.5, 6.5),
            Style::FireLadder => (30.0, 9.0, 10.0),
            Style::FireChief => (15.0, 8.0, 8.0),
            Style::FirePumper => (10.0, 6.0, 5.0),
        }
    }

    /// How many paints this style is offered in.
    /// B150: the styles that park at an angle on a scene (twelve facings).
    pub fn angled(self) -> bool {
        matches!(self, Style::FireEngine | Style::Ambulance | Style::Police | Style::Emergency | Style::FireLadder | Style::FireChief)
    }

    pub fn variants(self) -> u8 {
        match self {
            Style::Motorbike | Style::Scooter | Style::Bicycle => 4,
            Style::IceCream | Style::Camper | Style::Classic => 4,
            _ => 8,
        }
    }

    /// Is this a work vehicle (fleet liveries) rather than a private car?
    fn fleet(self) -> bool {
        matches!(
            self,
            Style::DeliveryVan
                | Style::BoxTruck
                | Style::Lorry
                | Style::BinLorry
                | Style::Sweeper
                | Style::Coach
                | Style::SchoolBus
                | Style::TowTruck
                | Style::Mixer
                | Style::CraneTruck
                | Style::Tractor
                | Style::Plough
                | Style::Gritter
        )
    }

    /// The paint for a variant, from the right table for the style.
    fn body(self, variant: u8) -> Color {
        match self {
            Style::IceCream => match variant % 2 {
                0 => palette::rgb(0xf4, 0xf0, 0xe8),
                _ => palette::rgb(0xf0, 0xc8, 0xd8),
            },
            Style::Camper => match variant % 3 {
                0 => palette::rgb(0xe8, 0xdc, 0xc0),
                1 => palette::rgb(0x88, 0xb8, 0xb0),
                _ => palette::rgb(0xe0, 0xe0, 0xd8),
            },
            Style::SchoolBus => pal::SCHOOL_BUS,
            Style::Classic => match variant % 4 {
                0 => palette::rgb(0x2e, 0x3a, 0x30),
                1 => palette::rgb(0x50, 0x1e, 0x26),
                2 => palette::rgb(0x20, 0x24, 0x30),
                _ => palette::rgb(0x6a, 0x5a, 0x3a),
            },
            Style::Motorbike | Style::Scooter => match variant % 4 {
                0 => palette::rgb(0xb0, 0x34, 0x30),
                1 => palette::rgb(0x30, 0x38, 0x48),
                2 => palette::rgb(0xe0, 0xdc, 0xd0),
                _ => palette::rgb(0x40, 0x6a, 0x58),
            },
            Style::Bicycle => match variant % 4 {
                0 => palette::rgb(0x3a, 0x3e, 0x48),
                1 => palette::rgb(0x6a, 0x30, 0x2a),
                2 => palette::rgb(0x2e, 0x50, 0x6a),
                _ => palette::rgb(0x50, 0x56, 0x40),
            },
            Style::Taxi => pal::TAXI,
            Style::Emergency => pal::EMERGENCY,
            Style::FireEngine | Style::FireLadder | Style::FireChief | Style::FirePumper => palette::rgb(0xc4, 0x26, 0x22),
            Style::Ambulance => palette::rgb(0xf0, 0xf0, 0xea),
            Style::Police => POLICE_BLUE,
            Style::Cart => pal::CART,
            _ if self.fleet() => pal::FLEET_PAINT[variant as usize % pal::FLEET_PAINT.len()],
            _ => pal::CAR_PAINT[variant as usize % pal::CAR_PAINT.len()],
        }
    }
}

/// One vehicle to draw this frame.
#[derive(Clone, Copy, Debug)]
pub struct Body {
    /// Continuous tile position of its centre.
    pub x: f32,
    pub y: f32,
    /// Facing, axis aligned: (1,0) down-right on screen, (0,1) down-left.
    pub dir: (f32, f32),
    pub kind: Kind,
    /// B75: the body. The kind still decides how it drives and which lamps it
    /// carries; the style decides what it looks like (26 invented designs).
    pub style: Style,
    /// Colour pick into the style's own paint table.
    pub variant: u8,
    /// Headlights on (dusk to dawn, and for emergency vehicles always).
    pub lights: bool,
    /// Emergency light phase in seconds (blinks red/blue).
    pub blink: f32,
    /// Height above the ground in pixels: a car on the upper deck of a
    /// multi-storey car park stands on it, not through it (B59).
    pub lift: f32,
    /// Brake lights on: a car holding in a queue, or stopped in a jam (B59).
    pub brake: bool,
    /// B75: the indicator (0 none, 1 one side, 2 the other), blinked in `draw`.
    pub signal: i8,
    /// B94/D91: zero for a vehicle on the move; non-zero for one in a crash (the
    /// value seeds its debris): crumpled, hazard lights flashing, glass and
    /// scraps on the road beside it.
    pub wreck: u32,
    /// B210: how it is moving (wheels, pitch, a kneeling bus).
    pub motion: Motion,
}

/// B210/D182: what the body does as it moves. The wheels turn by the road
/// covered (`gait::wheel_turns`); under braking the nose dips a pixel, pulling
/// away the tail squats a pixel, and a bus at its stop kneels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Motion {
    /// Tiles along its route.
    pub travelled: f32,
    /// Tiles per sim second.
    pub vel: f32,
    /// +1 nose down (braking), -1 tail down (pulling away), 0 level.
    pub pitch: i8,
    pub kneel: bool,
}

impl Motion {
    /// 0 level, 1 nose dip, 2 tail squat, 3 kneel: the derived sprite to draw.
    pub fn shape(&self) -> u8 {
        if self.kneel {
            3
        } else {
            match self.pitch {
                1 => 1,
                -1 => 2,
                _ => 0,
            }
        }
    }
}

/// B210: the hub's grey in the real-scale wheel art (`iso_box_sprite`), which
/// the shrink keeps exactly (nearest sampling): how the hubs are found.
const HUB: Color = palette::rgb(0x8a, 0x8e, 0x94);

/// The tyre a kind runs on, metres across.
fn wheel_m(kind: Kind) -> f32 {
    match kind {
        Kind::Bus => crate::gait::BUS_WHEEL_M,
        Kind::Truck => crate::gait::LORRY_WHEEL_M,
        Kind::Bike => crate::gait::BIKE_WHEEL_M,
        _ => crate::gait::CAR_WHEEL_M,
    }
}

/// B210: the wheels of a sprite: each hub's pixels, found by colour and split
/// left from right.
fn find_hubs(s: &Sprite) -> Vec<Vec<(i16, i16)>> {
    let mut pts: Vec<(i16, i16)> = Vec::new();
    for y in 0..s.h {
        for x in 0..s.w {
            if s.px[y * s.w + x] == HUB {
                pts.push((x as i16, y as i16));
            }
        }
    }
    let mut wheels: Vec<Vec<(i16, i16)>> = Vec::new();
    for p in pts {
        match wheels.iter_mut().find(|w| w.iter().any(|q| (q.0 - p.0).abs() <= 1 && (q.1 - p.1).abs() <= 1)) {
            Some(w) => w.push(p),
            None => wheels.push(vec![p]),
        }
    }
    wheels
}

/// B210: the hub pixel that shows the wheel's mark at quarter `k` (0 top-left,
/// then clockwise as seen when rolling to the right).
fn hub_mark(hub: &[(i16, i16)], k: usize, rightwards: bool) -> (i16, i16) {
    let n = hub.len().max(1) as f32;
    let cx = hub.iter().map(|p| p.0 as f32).sum::<f32>() / n;
    let cy = hub.iter().map(|p| p.1 as f32).sum::<f32>() / n;
    let corners = [(-1.0f32, -1.0f32), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)];
    let k = if rightwards { k % 4 } else { (4 - k % 4) % 4 };
    let (ux, uy) = corners[k];
    *hub.iter()
        .max_by(|a, b| {
            let da = (a.0 as f32 - cx) * ux + (a.1 as f32 - cy) * uy;
            let db = (b.0 as f32 - cx) * ux + (b.1 as f32 - cy) * uy;
            da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
        })
        .unwrap_or(&(0, 0))
}

/// B210: a body pitched or lowered a pixel: the columns of the front half
/// (`front_right`: the nose is on the sprite's right) or the back half, or all
/// of them, move down one row above the wheel line; the wheels stay on the road.
fn lowered(s: &Sprite, cols: (usize, usize), keep_from: usize) -> Sprite {
    let mut o = s.clone();
    let keep = keep_from.min(s.h);
    for x in cols.0..cols.1.min(s.w) {
        for y in (1..keep).rev() {
            o.px[y * s.w + x] = s.px[(y - 1) * s.w + x];
        }
        o.px[x] = 0;
    }
    o
}

/// Vehicles, with the sprites they are drawn from.
pub struct TrafficRenderer {
    /// Per kind, per colour variant, per facing (four axis facings; the three
    /// responder styles carry eight more, angled at a scene: [`fine_dir_index`]).
    sprites: Vec<Vec<Vec<Sprite>>>,
    /// B210: per style and facing, the wheels' hub pixels (the same for every
    /// colour of a style; the four axis facings: an angled responder's own
    /// sprites get no turning marks).
    hubs: Vec<[Vec<Vec<(i16, i16)>>; 4]>,
    /// B210: pitched and kneeling bodies, made on first use:
    /// (style, variant, facing, night, shape) -> sprite.
    /// (B307: a lock, not a `RefCell`: the bands are drawn on several threads.)
    shaped: std::sync::Mutex<std::collections::HashMap<(u8, u8, u8, bool, u8), std::sync::Arc<Sprite>>>,
    /// The same, in the moonlight: a car's paint is not noon-bright at night
    /// (B59b: a lit car park of pastel boxes on a dark lot read as glare).
    night: Vec<Vec<Vec<Sprite>>>,
    kinds: [Kind; 8],
    /// B243 round 2: in a fantasy kingdom every road vehicle is drawn as a
    /// horse-drawn one or a rider ([`crate::kingdom_vehicles`]): per kind,
    /// variant, facing and walking frame, by day and by night. `None` in
    /// every other world (no cost).
    kingdom: Option<Box<KingdomSet>>,
}

/// The kingdom's vehicle sprites (see [`TrafficRenderer::set_theme`]).
pub struct KingdomSet {
    day: Vec<Sprite>,
    night: Vec<Sprite>,
}

const K_VARIANTS: usize = 4;

fn k_index(kind: usize, variant: usize, dir: usize, frame: usize) -> usize {
    ((kind * K_VARIANTS + variant % K_VARIANTS) * 4 + dir) * 2 + frame % 2
}

/// A sprite cut to its own opaque box (anchor kept).
pub(crate) fn trim(s: Sprite) -> Sprite {
    let (mut x0, mut y0, mut x1, mut y1) = (s.w, s.h, 0, 0);
    for y in 0..s.h {
        for x in 0..s.w {
            if (s.px[y * s.w + x] >> 24) > 0 {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x + 1);
                y1 = y1.max(y + 1);
            }
        }
    }
    if x1 <= x0 {
        return s;
    }
    let mut o = Sprite::new(x1 - x0, y1 - y0);
    for y in y0..y1 {
        for x in x0..x1 {
            o.set(x - x0, y - y0, s.px[y * s.w + x]);
        }
    }
    o.set_anchor(s.ax - x0 as i32, s.ay - y0 as i32);
    o
}

impl TrafficRenderer {
    /// B61f: the bytes the sprite table holds (for the memory report).
    pub fn bytes(&self) -> usize {
        let set = |v: &Vec<Vec<Vec<Sprite>>>| {
            v.iter()
                .flat_map(|k| k.iter())
                .flat_map(|d| d.iter())
                .map(|s| s.bytes())
                .sum::<usize>()
        };
        set(&self.sprites)
            + set(&self.night)
            + self.shaped.lock().unwrap_or_else(|e| e.into_inner()).values().map(|s| s.bytes()).sum::<usize>()
            + self.kingdom.as_ref().map_or(0, |k| k.day.iter().chain(k.night.iter()).map(|s| s.bytes()).sum())
    }

    pub fn new() -> Self {
        let kinds = [
            Kind::Cart,
            Kind::Car,
            Kind::Van,
            Kind::Taxi,
            Kind::Bus,
            Kind::Truck,
            Kind::Ev,
            Kind::Emergency,
        ];
        let sprites: Vec<Vec<Vec<Sprite>>> = Style::ALL
            .iter()
            .map(|st| {
                let dirs = if st.angled() { 12 } else { 4 };
                (0..st.variants())
                    .map(|v| {
                        (0..dirs)
                            .map(|d| shrink(&sprite_for_style(*st, d, v), VEHICLE_SCALE * car_scale_factor()))
                            .collect()
                    })
                    .collect()
            })
            .collect();
        let night = sprites
            .iter()
            .map(|set: &Vec<Vec<Sprite>>| set.iter().map(|ds| ds.iter().map(dim).collect()).collect())
            .collect();
        let hubs = sprites
            .iter()
            .map(|set: &Vec<Vec<Sprite>>| {
                let four = &set[0];
                [find_hubs(&four[0]), find_hubs(&four[1]), find_hubs(&four[2]), find_hubs(&four[3])]
            })
            .collect();
        Self { sprites, night, kinds, kingdom: None, hubs, shaped: std::sync::Mutex::new(std::collections::HashMap::new()) }
    }

    /// B210: the sprite for a body in this shape (level, dipped, squatting,
    /// kneeling), made once and kept.
    fn shaped_sprite(&self, si: usize, variant: usize, dir_i: usize, dark: bool, shape: u8, nose_right: bool) -> std::sync::Arc<Sprite> {
        let key = (si as u8, variant as u8, dir_i as u8, dark, shape);
        if let Some(s) = self.shaped.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
            return s.clone();
        }
        {
            let set = if dark { &self.night[si] } else { &self.sprites[si] };
            let base = &set[variant % set.len()][dir_i];
            let hubs = &self.hubs[si][dir_i];
            let wheel_top = hubs.iter().flatten().map(|p| p.1 as usize).min().map(|y| y.saturating_sub(1)).unwrap_or(base.h.saturating_sub(3));
            let half = base.w / 2;
            let cols = match shape {
                1 => if nose_right { (half, base.w) } else { (0, half) },
                2 => if nose_right { (0, half) } else { (half, base.w) },
                _ => (0, base.w),
            };
            let s = lowered(base, cols, wheel_top);
            let s = std::sync::Arc::new(s);
            self.shaped.lock().unwrap_or_else(|e| e.into_inner()).insert(key, s.clone());
            s
        }
    }

    /// B243 round 2: dress the traffic for a world's theme. A fantasy kingdom
    /// builds its horse-drawn set once (~1.5 MB); any other theme drops it.
    pub fn set_theme(&mut self, theme: map::Theme) {
        let want = theme.is_horse_age();
        if want == self.kingdom.is_some() {
            return;
        }
        self.kingdom = if want {
            let mut day = Vec::new();
            for kind in crate::kingdom_vehicles::KVehicle::ALL {
                for v in 0..K_VARIANTS {
                    for dir in 0..4 {
                        for frame in 0..2 {
                            day.push(trim(crate::kingdom_vehicles::sprite(kind, dir, v as u8, frame)));
                        }
                    }
                }
            }
            let night = day.iter().map(dim).collect();
            Some(Box::new(KingdomSet { day, night }))
        } else {
            None
        };
    }

    fn index_of(&self, kind: Kind) -> usize {
        self.kinds.iter().position(|k| *k == kind).unwrap_or(0)
    }

    /// Draw every body, with depth keys so buildings in front hide them.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &self,
        fb: &mut Framebuffer,
        cam: &Camera,
        map: &TileMap,
        bodies: &[Body],
        bands: &crate::bands::Bands,
        depth: &[u16],
        glow: f32,
        mode: crate::actors::DepthMode,
        city_key: &[u16],
        snow: f32,
        sink_px: f32,
    ) {
        // B61e: one vehicle, by list index; the band index below decides which
        // ones a damaged rectangle visits (there are ~300 of them and a rush
        // hour is ~90 rectangles).
        let clip = fb.clip();
        let mut one = |bi: usize| {
            let b = &bodies[bi];
            let z = map.ground_px(b.x, b.y) + b.lift as i32;
            let (sx, sy) = cam.project(b.x, b.y, z);
            let dark = glow > 0.35;
            let si = b.style.to_u8() as usize;
            let set = if dark { &self.night[si] } else { &self.sprites[si] };
            let dir_i = dir_index(b.dir);
            // B243 round 2: a kingdom's horses walk (two frames by the
            // distance along the road). They keep no car's pitch, angle or hubs.
            let kingdom = self.kingdom.as_deref();
            let ds = &set[b.variant as usize % set.len()];
            // B150: a responder parked at an angle on a scene has its own
            // sprite; everything else (and any style without one) is square.
            let fine = fine_dir_index(b.dir);
            // Screen direction of the nose: +x and -y face right.
            let nose_right = b.dir.0 > 0.5 || b.dir.1 < -0.5;
            let shape = if b.wreck != 0 { 0 } else { b.motion.shape() };
            // B210's hub marks are found on the four axis sprites only.
            let square = kingdom.is_none() && (shape != 0 || fine >= ds.len());
            let shaped;
            let s = if let Some(k) = kingdom {
                let h = (b.variant as u32).wrapping_mul(2654435761) ^ (si as u32).wrapping_mul(40503);
                let kv = crate::kingdom_vehicles::KVehicle::of(b.style, h >> 8);
                let ki = crate::kingdom_vehicles::KVehicle::ALL.iter().position(|x| *x == kv).unwrap_or(0);
                let frame = ((b.x + b.y) * 5.0) as i64 as usize;
                let i = k_index(ki, b.variant as usize, dir_i, frame);
                if dark { &k.night[i] } else { &k.day[i] }
            } else if shape == 0 {
                if fine < ds.len() { &ds[fine] } else { &ds[dir_i] }
            } else {
                shaped = self.shaped_sprite(si, b.variant as usize, dir_i, dark, shape, nose_right);
                &*shaped
            };
            let mut key = crate::actors::actor_key(b.x.floor() as i32, b.y.floor() as i32);
            // B59: a car standing in a bay is on a plot, and a plot paints its
            // whole ground with its own (far-corner) key — a car there must
            // beat it or it is drawn behind the asphalt it is parked on.
            let ci = b.y.floor() as i32 * map.w + b.x.floor() as i32;
            if ci >= 0 {
                if let Some(&ck) = city_key.get(ci as usize) {
                    key = key.max(ck);
                    // B124: a squad car in the precinct's yard. A finished
                    // building paints its whole plot, forecourt included, a
                    // step above the ground key, in columns: the car takes
                    // the highest key of its own columns, and that step.
                    if b.style == Style::Police && ck != 0 {
                        for n in [ci - 1, ci + 1, ci - map.w, ci + map.w] {
                            if let Some(&k) = city_key.get(n.max(0) as usize) {
                                if k > key && k <= ck + 4 {
                                    key = k;
                                }
                            }
                        }
                        key += 1;
                    }
                }
            }
            let px = sx as i32 - s.ax;
            let py = sy as i32 - s.ay;
            match mode {
                crate::actors::DepthMode::PerPixel => fb.blit_sprite_depth(s, px, py, key, depth),
                crate::actors::DepthMode::Anchor => {
                    fb.blit_sprite_anchor(s, px, py, key, depth);
                }
                crate::actors::DepthMode::Off => {
                    fb.blit_sprite(s, px, py);
                }
            }
            // B210: the wheels turn by the road covered: one dark mark on each
            // hub, a quarter turn per position, clockwise rolling right. A
            // wheel that turns more than half a turn between frames is left a
            // plain grey disc (a blur), never strobed backwards.
            if b.wreck == 0 && b.kind != Kind::Bike && square {
                let hubs = &self.hubs[si][dir_i];
                if !hubs.is_empty() {
                    let d = wheel_m(b.kind);
                    let turns = crate::gait::wheel_turns(b.motion.travelled, d);
                    let per = b.motion.vel * crate::gait::frame_dt() * crate::gait::TILE_M / (std::f32::consts::PI * d);
                    if let Some(k) = crate::gait::spoke_frame(turns, per, 1, 4) {
                        let mark = if dark { palette::rgb(0x14, 0x14, 0x18) } else { pal::CAR_WHEEL };
                        for hub in hubs {
                            let (hx, hy) = hub_mark(hub, k, nose_right);
                            let (x, y) = (px + hx as i32, py + hy as i32);
                            if x >= 0 && y >= 0 && (x as usize) < fb.w && (y as usize) < fb.h {
                                let i = y as usize * fb.w + x as usize;
                                let vis = match mode {
                                    crate::actors::DepthMode::Off => true,
                                    _ => depth.get(i).map(|dd| *dd <= key).unwrap_or(false),
                                };
                                if vis && x >= clip.x0 && x < clip.x1 && y >= clip.y0 && y < clip.y1 {
                                    fb.put(x, y, mark);
                                }
                            }
                        }
                    }
                }
            }
            // B76: a cap of snow on a parked or moving car — the top row of the
            // body's own box, two pixels deep, so a snowy street's cars read as
            // covered rather than clean.
            if snow > 0.08 {
                let cap = palette::rgb(0xf2, 0xf7, 0xfc);
                let w = s.w as i32;
                let top = py + 1;
                let inset = (w / 6).max(0);
                for xx in (px + inset)..(px + w - inset) {
                    if xx < 0 || top < 0 || xx >= fb.w as i32 || top >= fb.h as i32 {
                        continue;
                    }
                    let i = top as usize * fb.w + xx as usize;
                    let visible = match mode {
                        crate::actors::DepthMode::Off => true,
                        _ => depth.get(i).map(|d| *d <= key).unwrap_or(false),
                    };
                    if visible {
                        fb.put(xx, top, cap);
                    }
                }
            }
            // Headlights and the flashing bar are drawn *through* the same depth
            // plane as the body: a car behind a building must not show its
            // lights on the roof (B29).
            let lit = |fb: &Framebuffer, x: i32, y: i32| -> bool {
                if x < 0 || y < 0 {
                    return false;
                }
                let i = y as usize * fb.w + x as usize;
                match mode {
                    crate::actors::DepthMode::Off => true,
                    _ => depth.get(i).map(|d| *d <= key).unwrap_or(false),
                }
            };
            if kingdom.is_some() {
                // A lantern on the cart or the saddle at night: one warm
                // light, no lamps, no indicators, no flashing bar.
                if b.lights {
                    let p = cam.project(b.x, b.y, z + 14);
                    let (lx, ly) = (p.0 as i32, p.1 as i32);
                    if lit(fb, lx, ly) {
                        fb.put_blended(lx, ly, palette::rgb(0xff, 0xc0, 0x60), 0.95);
                    }
                    if lit(fb, lx, ly + 1) {
                        fb.put_blended(lx, ly + 1, palette::rgb(0xff, 0xa8, 0x40), 0.7);
                    }
                }
                return;
            }
            if b.lights {
                let (fx, fy) = (b.dir.0, b.dir.1);
                let front = cam.project(b.x + fx * 0.45, b.y + fy * 0.45, z);
                let head = if b.kind == Kind::Emergency { pal::EMERGENCY_RED } else { pal::HEADLIGHT };
                // A 2 px cone plus a faint halo: at 1x one pixel is too easy to
                // miss on a dark street (B29 item 2).
                let (hx, hy) = (front.0 as i32, front.1 as i32);
                if lit(fb, hx, hy) {
                    fb.put_blended(hx, hy, head, 0.95);
                }
                if lit(fb, hx + 1, hy) {
                    fb.put_blended(hx + 1, hy, head, 0.75);
                }
                if lit(fb, hx, hy - 1) {
                    fb.put_blended(hx, hy - 1, head, 0.45);
                }
                if lit(fb, hx - 1, hy) {
                    fb.put_blended(hx - 1, hy, head, 0.40);
                }
            }
            if b.brake {
                // A brake light is brighter than a tail light and sits on the
                // back face, which is what makes a rush-hour queue read (D72).
                let (fx, fy) = (b.dir.0, b.dir.1);
                let tail = cam.project(b.x - fx * 0.42, b.y - fy * 0.42, z);
                let (tx, ty) = (tail.0 as i32, tail.1 as i32);
                let strength = if glow > 0.35 { 1.0 } else { 0.75 };
                if lit(fb, tx, ty) {
                    fb.put_blended(tx, ty, pal::TAILLIGHT, strength);
                }
                if lit(fb, tx, ty + 1) {
                    fb.put_blended(tx, ty + 1, pal::TAILLIGHT, strength * 0.6);
                }
            } else if b.lights {
                let (fx, fy) = (b.dir.0, b.dir.1);
                let tail = cam.project(b.x - fx * 0.45, b.y - fy * 0.45, z);
                if lit(fb, tail.0 as i32, tail.1 as i32) {
                    fb.put_blended(tail.0 as i32, tail.1 as i32, pal::TAILLIGHT, 0.55);
                }
            }
            // B153a round 2: a deep pack stands a car in it. The band rises
            // from the sprite's own bottom edge with the depth (3 in hides a
            // bumper, 24 in reaches the door handle), the lying material's
            // own tone — glaze ices, a melt greys.
            if sink_px > 0.5 {
                let tone = crate::snow::snow_colour();
                let d = (sink_px.round() as i32).clamp(1, 12);
                let w = s.w as i32;
                for k in 0..d {
                    let yrow = py + s.h as i32 - 1 - k;
                    if yrow < 0 || yrow >= fb.h as i32 {
                        continue;
                    }
                    let inset = (w / 7).max(0) + k / 4; // the band leans in a bit
                    for xx in (px + inset)..(px + w - inset).max(px + inset + 1) {
                        if xx < 0 || xx >= fb.w as i32 {
                            continue;
                        }
                        let i = yrow as usize * fb.w + xx as usize;
                        let visible = match mode {
                            crate::actors::DepthMode::Off => true,
                            _ => depth.get(i).map(|dep| *dep <= key).unwrap_or(false),
                        };
                        if visible {
                            let c = palette::mix(tone, palette::rgb(0x8e, 0x92, 0x90), 0.10 + 0.16 * k as f32 / d as f32);
                            fb.put(xx, yrow, c);
                        }
                    }
                }
            }
            // B153a round 2: a car's alarm — the hazard corners blink amber
            // (the sim puts it on a share of parked cars during hail).
            // B75: the indicator — an amber pixel on the turning side of the
            // nose, on for the long half of a one-second blink. A parked car's
            // alarm (signal 3) blinks both corners.
            if b.signal != 0 {
                let (fx, fy) = (b.dir.0, b.dir.1);
                // The two corners across the nose, on the 2:1 diamond.
                let side = |s2: i32| {
                    if fx.abs() >= fy.abs() {
                        (fx * 0.42, if s2 == 1 { 0.5 } else { -0.5 })
                    } else {
                        (if s2 == 1 { 0.5 } else { -0.5 }, fy * 0.42)
                    }
                };
                let sides: [(f32, f32); 2] = if b.signal == 3 {
                    [side(1), side(2)]
                } else {
                    [side(b.signal as i32), side(b.signal as i32)]
                };
                let on = (b.blink * 3.0) as i32 % 2 == 0;
                for (cu, cv) in sides {
                    let p = cam.project(b.x + cu, b.y + cv, z);
                    if on && lit(fb, p.0 as i32, p.1 as i32) {
                        fb.put_blended(p.0 as i32, p.1 as i32, palette::rgb(0xf2, 0xa0, 0x28), 0.95);
                    }
                }
            }
            if b.wreck != 0 {
                draw_wreck(fb, cam, b, s, px, py, z, &lit);
            }
            if b.kind == Kind::Emergency && b.blink >= 0.0 && b.style == Style::Police {
                // (B150: a negative `blink` is a unit driving home, beacons off.)
                // B124: the cruiser's bar: a red half and a blue half that
                // swap about three times a second, bright enough to pick out a
                // chase at phone size, with a soft wash round it at dusk and
                // night (a halo on the road and the car's own roof).
                let (cx, cy) = (sx as i32, sy as i32 - police_bar_top().round() as i32 - 1);
                let phase = (b.blink * 3.2) as i32 % 2 == 0;
                let (ca, cb) = if phase { (pal::EMERGENCY_RED, pal::EMERGENCY_BLUE) } else { (pal::EMERGENCY_BLUE, pal::EMERGENCY_RED) };
                let k = if map::iso_consts::real() { 2 } else { 1 };
                if glow > 0.2 {
                    let wash = if phase { ca } else { cb };
                    let r = 3 * k + 2;
                    for dy in -r..=r {
                        for dx in -r * 2..=r * 2 {
                            let d = ((dx as f32 / 2.0).powi(2) + (dy as f32).powi(2)).sqrt() / r as f32;
                            if d < 1.0 && lit(fb, cx + dx, cy + dy + 2) {
                                fb.put_blended(cx + dx, cy + dy + 2, wash, 0.30 * glow.min(1.0) * (1.0 - d));
                            }
                        }
                    }
                }
                for dy in 0..k {
                    for dx in 0..(k + 1) {
                        if lit(fb, cx - 1 - dx, cy + dy) {
                            fb.put_blended(cx - 1 - dx, cy + dy, ca, 1.0);
                        }
                        if lit(fb, cx + 1 + dx, cy + dy) {
                            fb.put_blended(cx + 1 + dx, cy + dy, cb, if phase { 0.55 } else { 1.0 });
                        }
                    }
                }
            } else if b.kind == Kind::Emergency && b.blink >= 0.0 {
                // The light bar on the roof: red and blue halves that swap
                // about twice a second, each flashing double, with a halo that
                // lights the street round it at night (readable at phone size).
                // (on the middle of the roof: the ground point lifted by the
                // body's height)
                let hgt = b.style.dims().2.round() as i32;
                let cx = sx as i32;
                let y = sy as i32 - hgt - 1;
                let k = (map::iso_consts::art_k().round() as i32).max(1);
                let t = b.blink * 2.2;
                let phase = t as i32;
                let flick = (t.fract() * 4.0) as i32 % 2 == 0; // the double flash
                let (lc, rc): (f32, f32) = if phase % 2 == 0 { (1.0, 0.25) } else { (0.25, 1.0) };
                let (lc, rc) = if flick { (lc, rc) } else { (lc * 0.55, rc * 0.55) };
                // A dark base under the lamps so they read on a white roof.
                for dx in -(2 * k)..=(2 * k) {
                    if lit(fb, cx + dx, y + 1) {
                        fb.put_blended(cx + dx, y + 1, palette::rgb(0x30, 0x32, 0x3a), 0.9);
                    }
                }
                for dx in -(2 * k)..=(2 * k) {
                    let (c, a) = if dx < 0 { (pal::EMERGENCY_RED, lc) } else if dx > 0 { (pal::EMERGENCY_BLUE, rc) } else { (palette::rgb(0xf4, 0xf4, 0xf8), 0.6) };
                    let a = 0.35 + 0.65 * a;
                    for dy in 0..k {
                        if lit(fb, cx + dx, y - dy) {
                            fb.put_blended(cx + dx, y - dy, c, a.min(1.0));
                        }
                    }
                }
                if glow > 0.2 {
                    // The halo: the bright side's colour, soft and wide.
                    let (c, a) = if lc > rc { (pal::EMERGENCY_RED, lc) } else { (pal::EMERGENCY_BLUE, rc) };
                    let r = 3 * k;
                    for dy in -r..=r {
                        for dx in -2 * r..=2 * r {
                            let d = ((dx * dx) as f32 / 4.0 + (dy * dy) as f32).sqrt() / r as f32;
                            if d >= 1.0 || (dx.abs() <= k && dy.abs() < k) {
                                continue;
                            }
                            let (hx, hy) = (cx + dx, y + dy);
                            if lit(fb, hx, hy) {
                                fb.put_blended(hx, hy, c, (1.0 - d) * 0.35 * a * glow.min(1.0));
                            }
                        }
                    }
                }
            }
        };
        if bands.is_empty() {
            for i in 0..bodies.len() {
                one(i);
            }
        } else {
            // A vehicle's sprite stands ~40 px above its wheels (a bus more).
            bands.for_each(clip, 48, |i| one(i as usize));
        }
    }
}

/// B94/D91: what a crash looks like at one-to-one: the body is crumpled (a
/// dark, ragged patch where it hit and a dented roof line), the four corner
/// lamps flash amber together, and a scatter of glass, plastic and a scuff of
/// oil lies on the road round it. Everything is a handful of pixels inside the
/// vehicle's own band, drawn through the same depth test as the body.
fn draw_wreck(
    fb: &mut Framebuffer,
    cam: &Camera,
    b: &Body,
    s: &Sprite,
    px: i32,
    py: i32,
    z: i32,
    lit: &dyn Fn(&Framebuffer, i32, i32) -> bool,
) {
    let seed = b.wreck;
    let h = |k: u32| -> u32 {
        let mut x = seed.wrapping_add(k.wrapping_mul(0x9E37_79B9));
        x ^= x >> 15;
        x = x.wrapping_mul(0x2C1B_3C6D);
        x ^= x >> 12;
        x = x.wrapping_mul(0x297A_2D39);
        x ^ (x >> 15)
    };
    let (sx, sy) = cam.project(b.x, b.y, z);
    let (sx, sy) = (sx as i32, sy as i32);
    // B105 item 6: the scene is coned off. Four little cones on the road behind
    // the wreck and one in front of it, two pixels wide with a white band, so a
    // phone-sized picture shows the road is closed — the plan's "visible
    // response ... (police/ambulance, cones)". Drawn before the body, so a cone
    // behind the car never paints over it.
    {
        let (fx, fy) = (b.dir.0, b.dir.1);
        let (lx, ly) = if fx.abs() >= fy.abs() { (0.0f32, 1.0f32) } else { (1.0, 0.0) };
        let cone = palette::rgb(0xff, 0x76, 0x0c);
        let band = palette::rgb(0xff, 0xff, 0xff);
        let base = palette::rgb(0x2c, 0x28, 0x24);
        for k in 0..5i32 {
            let (back, side) = match k {
                0 => (0.62, 0.30),
                1 => (0.92, -0.30),
                2 => (1.24, 0.30),
                3 => (1.56, -0.30),
                _ => (-0.85, 0.28),
            };
            let p = cam.project(b.x - fx * back + lx * side, b.y - fy * back + ly * side, z);
            let (x, y) = (p.0 as i32, p.1 as i32);
            if !lit(fb, x, y) {
                continue;
            }
            fb.put(x, y, base);
            fb.put(x + 1, y, base);
            if lit(fb, x, y - 1) {
                fb.put(x, y - 1, cone);
                fb.put(x + 1, y - 1, cone);
            }
            if lit(fb, x, y - 2) {
                fb.put(x, y - 2, band);
                fb.put(x + 1, y - 2, band);
            }
            if lit(fb, x, y - 3) {
                fb.put(x, y - 3, cone);
            }
        }
    }
    // The crumple: ragged dark pixels over the body, biased to the front.
    let (fx, fy) = (b.dir.0, b.dir.1);
    let nose = cam.project(b.x + fx * 0.22, b.y + fy * 0.22, z);
    let soot = palette::rgb(0x2a, 0x26, 0x24);
    let rust = palette::rgb(0x8a, 0x4a, 0x2a);
    for k in 0..9u32 {
        let dx = (h(k) % 9) as i32 - 4;
        let dy = (h(k + 20) % 5) as i32 - 3;
        let (x, y) = (nose.0 as i32 + dx, nose.1 as i32 + dy);
        let inside = x >= px && y >= py && x < px + s.w as i32 && y < py + s.h as i32;
        if inside && lit(fb, x, y) {
            fb.put_blended(x, y, if k % 3 == 0 { rust } else { soot }, 0.85);
        }
    }
    // Debris on the road: glass, black plastic, a pale scrap, an oil scuff.
    let glass = palette::rgb(0xc8, 0xe4, 0xf2);
    let plastic = palette::rgb(0x1c, 0x1e, 0x22);
    let scrap = palette::rgb(0xb4, 0xb8, 0xbc);
    let oil = palette::rgb(0x18, 0x1a, 0x22);
    for k in 0..14u32 {
        let dx = (h(k + 40) % 25) as i32 - 12;
        let dy = (h(k + 60) % 11) as i32 - 3;
        let (x, y) = (sx + dx, sy + dy);
        let c = match k % 4 {
            0 => glass,
            1 => plastic,
            2 => scrap,
            _ => oil,
        };
        if lit(fb, x, y) {
            fb.put_blended(x, y, c, if k % 4 == 3 { 0.55 } else { 0.95 });
        }
        if k % 4 == 3 && lit(fb, x + 1, y) {
            fb.put_blended(x + 1, y, oil, 0.45);
        }
    }
    // Hazard lights: all four corners, amber, one second on and off.
    if (b.blink * 1.4) as i32 % 2 == 0 {
        let amber = palette::rgb(0xff, 0xb0, 0x20);
        for (ex, ey) in [(0.4f32, 0.0f32), (-0.4, 0.0)] {
            for lat in [-0.5f32, 0.5] {
                let (ox, oy) = if fx.abs() >= fy.abs() { (ex * fx.signum(), lat) } else { (lat, ex * fy.signum()) };
                let p = cam.project(b.x + ox, b.y + oy, z);
                let (x, y) = (p.0 as i32, p.1 as i32);
                if lit(fb, x, y) {
                    fb.put_blended(x, y, amber, 1.0);
                }
                if lit(fb, x + 1, y) {
                    fb.put_blended(x + 1, y, amber, 0.6);
                }
            }
        }
    }
}

impl Default for TrafficRenderer {
    fn default() -> Self {
        Self::new()
    }
}

/// A car sprite for the decorative life layer (actors.rs), which has no
/// direction of its own: always +x, colour by `variant`.
pub fn sprite_for_actor(variant: u8) -> Sprite {
    sprite_for(Kind::Car, 0, variant)
}

/// Which of the four sprites a direction needs: 0 = +x, 1 = +y, 2 = -x, 3 = -y.
pub fn dir_index(dir: (f32, f32)) -> usize {
    if dir.0.abs() >= dir.1.abs() {
        if dir.0 >= 0.0 {
            0
        } else {
            2
        }
    } else if dir.1 >= 0.0 {
        1
    } else {
        3
    }
}

/// B150: the facing including the angled ones: 0..4 as [`dir_index`] for a
/// direction on (or near) a grid axis; 4 + 2·axis + {0, 1} for one turned about
/// 30° off that axis (anticlockwise / clockwise in world terms), which is how a
/// unit parks at a scene to shield it. Only the responder styles carry those
/// sprites; a caller falls back to [`dir_index`] when the index is past the set.
pub fn fine_dir_index(dir: (f32, f32)) -> usize {
    let base = dir_index(dir);
    let (big, small) = if dir.0.abs() >= dir.1.abs() { (dir.0.abs(), dir.1.abs()) } else { (dir.1.abs(), dir.0.abs()) };
    if big <= 0.0 || small / big < 0.27 {
        return base;
    }
    // The axis vector and its anticlockwise perpendicular: which way the
    // direction leans off the axis.
    let ax = AXES[base];
    let perp = (-ax.1, ax.0);
    let lean = dir.0 * perp.0 + dir.1 * perp.1;
    4 + 2 * base + if lean >= 0.0 { 0 } else { 1 }
}

/// The world vectors of the four axis facings.
const AXES: [(f32, f32); 4] = [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)];

/// How far an angled facing turns off its axis (radians): a unit parked to
/// shield a scene.
pub const ANGLED_PARK: f32 = 0.52;

/// The world direction of facing `dir` (0..12, see [`fine_dir_index`]).
pub fn facing_vector(dir: usize) -> (f32, f32) {
    if dir < 4 {
        return AXES[dir];
    }
    let ax = AXES[((dir - 4) / 2) % 4];
    let t = if (dir - 4) % 2 == 0 { ANGLED_PARK } else { -ANGLED_PARK };
    let (c, s) = (t.cos(), t.sin());
    (ax.0 * c - ax.1 * s, ax.0 * s + ax.1 * c)
}

/// B94/D94: every road vehicle is drawn at this fraction of the art as
/// designed, so a car sits inside one lane of a street (about eleven pixels
/// across at scale 1) and a bus or lorry is longer, not wider, than a car.
pub const VEHICLE_SCALE: f32 = 0.74;

/// B94d: a comparison aid, not a setting. `CITYLIVE_CAR_SCALE_X=1.3` draws every
/// road vehicle sprite at 1.3 times today's size (the default is 1.0, and the
/// sim's footprints do not follow it), so the look of bigger cars next to the
/// bigger people can be judged from a still. Read once.
pub fn car_scale_factor() -> f32 {
    static F: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *F.get_or_init(|| std::env::var("CITYLIVE_CAR_SCALE_X").ok().and_then(|v| v.parse().ok()).filter(|v: &f32| *v > 0.2 && *v < 3.0).unwrap_or(1.0))
}

/// The sprite at `k` of its size, by nearest sampling of the box each new pixel
/// covers (the darkest-alpha-wins rule keeps outlines), anchor scaled with it.
pub fn shrink(s: &Sprite, k: f32) -> Sprite {
    let w = ((s.w as f32 * k).ceil() as usize).max(1);
    let h = ((s.h as f32 * k).ceil() as usize).max(1);
    let mut o = Sprite::new(w, h);
    o.set_anchor((s.ax as f32 * k).round() as i32, (s.ay as f32 * k).round() as i32);
    for y in 0..h {
        for x in 0..w {
            // The centre of the source box this pixel covers.
            let sx = (((x as f32 + 0.5) / k) as usize).min(s.w - 1);
            let sy = (((y as f32 + 0.5) / k) as usize).min(s.h - 1);
            o.px[y * w + x] = s.px[sy * s.w + sx];
        }
    }
    o
}

/// A sprite as the moon sees it: darker and bluer, windows and lamps aside.
fn dim(s: &Sprite) -> Sprite {
    let mut o = Sprite::new(s.w, s.h);
    o.set_anchor(s.ax, s.ay);
    for (i, &c) in s.px.iter().enumerate() {
        if c == 0 {
            continue;
        }
        let (r, g, b) = (palette::r(c) as f32, palette::g(c) as f32, palette::b(c) as f32);
        o.px[i] = palette::with_alpha(
            palette::rgb((r * 0.50) as u8, (g * 0.56) as u8, (b * 0.72) as u8),
            palette::alpha(c),
        );
    }
    o
}

/// One vehicle as an isometric box: a top face, the two sides that face the
/// camera, a windscreen, wheels and a shadow (B32 — 2× the old 7-px bar, so a
/// car reads as a car at 1×).
fn sprite_for(kind: Kind, dir: usize, variant: u8) -> Sprite {
    // B75: the class's own default body, for the callers that only hold a kind
    // (the decorative actors, the sprite tests).
    let style = match kind {
        Kind::Cart => return cart_sprite(dir, variant),
        Kind::Car => Style::Saloon,
        Kind::Van => Style::DeliveryVan,
        Kind::Taxi => Style::Taxi,
        Kind::Bus => Style::Coach,
        Kind::Truck => Style::BoxTruck,
        Kind::Ev => Style::Hatchback,
        Kind::Emergency => Style::Emergency,
        Kind::Bike => Style::Bicycle,
    };
    sprite_for_style(style, dir, variant)
}

/// The taxi, in its own yellow with a sign on the roof.
fn taxi_sprite(dir: usize) -> Sprite {
    let body = pal::TAXI;
    let spec = BoxSpec {
        len: 15.0,
        wid: 7.0,
        hgt: 6.0,
        body,
        roof: palette::shade(body, 1.08),
        glass: pal::CAR_GLASS,
        windows: false,
        wheels: true,
        iso: true,
        cabin: true,
    };
    let mut s = iso_box_sprite(dir, &spec);
    // The roof sign, a pale pixel row above the cabin.
    let (ax, ay) = (s.ax, s.ay);
    for dx in -1..=1 {
        s.set((ax + dx).max(0) as usize, (ay - 7).max(0) as usize, palette::rgb(0xf4, 0xf0, 0xd8));
    }
    s
}

/// An emergency vehicle: a white box with a red side stripe and a clear deck
/// for the flashing bar the traffic layer draws over it.
fn emergency_sprite(dir: usize) -> Sprite {
    let body = pal::EMERGENCY;
    let spec = BoxSpec {
        len: 20.0,
        wid: 8.0,
        hgt: 8.0,
        body,
        roof: palette::shade(body, 1.04),
        glass: pal::CAR_GLASS,
        windows: false,
        wheels: true,
        iso: true,
        cabin: false,
    };
    let mut s = iso_box_sprite(dir, &spec);
    // The stripe: a red band down the middle of the sprite's visible rows.
    let (ax, ay) = (s.ax, s.ay);
    for dx in -8..=8 {
        let x = ax + dx;
        let y = ay - 3;
        if x >= 0 && y >= 0 && (x as usize) < s.w && (y as usize) < s.h {
            s.set(x as usize, y as usize, palette::rgb(0xc8, 0x2e, 0x28));
        }
    }
    s
}

/// B150: a responder in its livery. The body is the traffic's own box (at the
/// product scale, like every other vehicle); the livery band is a second,
/// lower box whose side faces only are laid over the body's, so it wraps the
/// body at the same height on every face the camera sees.
fn responder_sprite(style: Style, dir: usize) -> Sprite {
    let (len, wid, hgt) = style.dims();
    let body = style.body(0);
    let cabin = matches!(style, Style::Police | Style::FireChief);
    let spec = |h: f32, b: Color, roof: Color, wheels: bool| BoxSpec {
        len,
        wid,
        hgt: h,
        body: b,
        roof,
        glass: pal::CAR_GLASS,
        windows: false,
        wheels,
        iso: true,
        cabin: cabin && h >= hgt,
    };
    let roof = palette::shade(body, 1.06);
    let mut s = iso_box_sprite(dir, &spec(hgt, body, roof, true));
    // The band: (its colour, bottom and top as fractions of the height).
    let (band, z0, z1, band2) = match style {
        // A white band along a red body, a chequer of hi-vis on the ambulance,
        // a deep blue band on the police car.
        Style::FireEngine | Style::FireLadder | Style::FireChief => (palette::rgb(0xf2, 0xf0, 0xe6), 0.30, 0.42, None),
        Style::Ambulance => (palette::rgb(0xd4, 0xe0, 0x2c), 0.24, 0.44, Some(palette::rgb(0x2a, 0x6a, 0xc8))),
        _ => (palette::rgb(0x24, 0x4c, 0xa8), 0.18, 0.40, None),
    };
    // A sentinel roof colour that the overlay skips (its top face lies inside
    // the body).
    const SKIP: Color = 0xFF01_0203;
    let lay = |s: &mut Sprite, h: f32, c: Color, only: Option<&dyn Fn(i32, i32) -> bool>| {
        if h < 1.0 {
            return;
        }
        let o = iso_box_sprite(dir, &spec(h, c, SKIP, false));
        let dx = s.ax - o.ax;
        let dy = s.ay - o.ay;
        for y in 0..o.h as i32 {
            for x in 0..o.w as i32 {
                let p = o.get(x as usize, y as usize);
                if p == crate::palette::TRANSPARENT || p == SKIP {
                    continue;
                }
                if let Some(f) = only {
                    if !f(x + dx, y + dy) {
                        continue;
                    }
                }
                s.set((x + dx).max(0) as usize, (y + dy).max(0) as usize, p);
            }
        }
    };
    let keep = s.clone();
    lay(&mut s, (hgt * z1).round(), band, None);
    if let Some(b2) = band2 {
        // The ambulance's chequer: alternate blocks of the second colour.
        let k = (2.0 * map::iso_consts::art_k()).round().max(2.0) as i32;
        let chk = move |x: i32, y: i32| ((x / k) + (y / k)) % 2 == 0;
        lay(&mut s, (hgt * z1).round(), b2, Some(&chk));
    }
    // Restore the body below the band (and the wheels, arches and seams that
    // were drawn there).
    let low = (hgt * z0).round();
    if low >= 1.0 {
        let o = iso_box_sprite(dir, &spec(low, body, SKIP, false));
        let dx = s.ax - o.ax;
        let dy = s.ay - o.ay;
        for y in 0..o.h as i32 {
            for x in 0..o.w as i32 {
                let p = o.get(x as usize, y as usize);
                if p == crate::palette::TRANSPARENT || p == SKIP {
                    continue;
                }
                let (tx, ty) = ((x + dx).max(0) as usize, (y + dy).max(0) as usize);
                s.set(tx, ty, keep.get(tx, ty));
            }
        }
    }
    // The fire engine's ladder: a pale rail along the roof.
    if matches!(style, Style::FireEngine | Style::FireLadder) {
        // The ladder truck's bed is the full length and wider: its aerial.
        let (lk, wk) = if style == Style::FireLadder { (0.92, 0.5) } else { (0.78, 0.32) };
        let ladder = iso_box_sprite(
            dir,
            &BoxSpec {
                len: len * lk,
                wid: wid * wk,
                hgt: hgt + 2.0 * map::iso_consts::art_k(),
                body: SKIP,
                roof: palette::rgb(0xc8, 0xcc, 0xd0),
                glass: pal::CAR_GLASS,
                windows: false,
                wheels: false,
                iso: true,
                cabin: false,
            },
        );
        let dx = s.ax - ladder.ax;
        let dy = s.ay - ladder.ay;
        for y in 0..ladder.h as i32 {
            for x in 0..ladder.w as i32 {
                let p = ladder.get(x as usize, y as usize);
                if p == crate::palette::TRANSPARENT || p == SKIP || p == pal::CAR_GLASS || p == palette::shade(SKIP, 0.98) || p == palette::shade(SKIP, 0.66) {
                    continue;
                }
                // (only the top face: the rail and its rungs)
                let rung = (x + y) % 3 == 0;
                let c = if rung { palette::rgb(0x8a, 0x8e, 0x94) } else { p };
                s.set((x + dx).max(0) as usize, (y + dy).max(0) as usize, c);
            }
        }
    }
    s
}

/// B124: the cruiser's blue and white, and its livery: the panels over the
/// body. Three liveries (by variant): blue with white doors, white with a blue
/// band, black with white doors.
const POLICE_BLUE: Color = palette::rgb(0x24, 0x48, 0x9c);
const POLICE_WHITE: Color = palette::rgb(0xf2, 0xf3, 0xf6);

/// B124: how far the top of the cruiser's light bar stands above the road, in
/// px of the drawn (shrunk) sprite.
fn police_bar_top() -> f32 {
    let (_, _, hgt) = Style::Police.dims();
    let k = if map::iso_consts::real() { 2.0 } else { 1.0 };
    (hgt + k) * VEHICLE_SCALE * car_scale_factor()
}

/// B124: a police cruiser at the same scale as the saloons beside it: the
/// saloon's own box, its near side painted in the livery, a white roof and a
/// light bar across it (dark here: the traffic layer flashes it on a call).
fn police_sprite(dir: usize, variant: u8) -> Sprite {
    let (len, wid, hgt) = Style::Police.dims();
    let (body, panel) = match variant % 3 {
        0 => (POLICE_BLUE, POLICE_WHITE),
        1 => (POLICE_WHITE, POLICE_BLUE),
        _ => (palette::rgb(0x30, 0x32, 0x3c), POLICE_WHITE),
    };
    let main = iso_box_sprite(
        dir,
        &BoxSpec {
            len,
            wid,
            hgt,
            body,
            roof: POLICE_WHITE,
            glass: pal::CAR_GLASS,
            windows: false,
            wheels: true,
            iso: true,
            cabin: true,
        },
    );
    // The box's own projection, with room for the bar above.
    let k = if map::iso_consts::real() { 2 } else { 1 };
    let up = 2 * k;
    let mut fb = Framebuffer::new(main.w, main.h + up as usize);
    fb.blit_sprite(&main, 0, up);
    let a = travel_axis(dir);
    let p = (-a.0, a.1);
    let (hl, hw2) = (len * 0.5, wid * 0.5);
    let (ox, oy) = (main.w as f32 * 0.5, (main.ay + up) as f32);
    let proj = |u: f32, v: f32, z: f32| (ox + u * a.0 + v * p.0, oy + u * a.1 + v * p.1 - z);
    let vv = if p.1 > 0.0 { hw2 } else { -hw2 };
    let side = palette::shade(panel, if a.0 * a.1 > 0.0 { 0.98 } else { 0.80 });
    let h1 = (hgt * 0.5).round().max(2.0);
    let (u0, u1, z0, z1) = match variant % 3 {
        // The band runs the whole side, clear of the wheels.
        1 => (-hl, hl, h1 * 0.55, h1 * 0.85),
        _ => (-hl * 0.30, hl * 0.36, 1.0, h1),
    };
    fb.fill_poly(&[proj(u0, vv, z1), proj(u1, vv, z1), proj(u1, vv, z0), proj(u0, vv, z0)], side);
    // The bar: a dark strip across the middle of the roof.
    let bu = -hl * 0.06;
    let (b0, b1) = (proj(bu, -hw2 * 0.62, hgt), proj(bu, hw2 * 0.62, hgt));
    for z in 0..=k {
        fb.line((b0.0, b0.1 - z as f32), (b1.0, b1.1 - z as f32), palette::rgb(0x3a, 0x3e, 0x4a));
    }
    let mut s = Sprite::new(fb.w, fb.h);
    for y in 0..fb.h {
        for x in 0..fb.w {
            let c = fb.px()[y * fb.w + x];
            if c != 0 {
                s.set(x, y, c);
            }
        }
    }
    s.set_anchor(main.ax, main.ay + up);
    s
}

/// B75: the sprite for a style, for the review sheet and the tests.
pub fn style_sprite(style: Style, dir: usize, variant: u8) -> Sprite {
    sprite_for_style(style, dir, variant)
}

/// B75: a whole style as an isometric body plus whatever makes it that style —
/// an articulated trailer, a drum, a jib, a cone. Every part is the same box
/// the traffic has always used, so all of them sit on the road the same way.
fn sprite_for_style(style: Style, dir: usize, variant: u8) -> Sprite {
    match style {
        Style::Cart => return cart_sprite(dir, variant),
        Style::Taxi => return taxi_sprite(dir),
        Style::Emergency => return emergency_sprite(dir),
        Style::FireEngine | Style::Ambulance | Style::FireLadder | Style::FireChief => return responder_sprite(style, dir),
        Style::FirePumper => return pumper_sprite(dir),
        Style::Police => return police_sprite(dir, variant),
        _ => {}
    }
    let (len, wid, hgt) = style.dims();
    let body = style.body(variant);
    let cabin = matches!(
        style,
        Style::Hatchback
            | Style::Saloon
            | Style::Estate
            | Style::Suv
            | Style::Pickup
            | Style::Minivan
            | Style::CityCar
            | Style::Sports
            | Style::Convertible
            | Style::Classic
            | Style::Camper
    );
    let windows = matches!(style, Style::Coach | Style::SchoolBus | Style::Minivan);
    let spec = BoxSpec {
        len,
        wid,
        hgt,
        body,
        roof: palette::shade(body, 1.08),
        glass: pal::CAR_GLASS,
        windows,
        wheels: style != Style::Bicycle,
        iso: true,
        cabin,
    };
    let main = iso_box_sprite(dir, &spec);
    let axis = travel_axis(dir);
    // A part: another box, placed `off` tiles along the travel axis (positive
    // is towards the front).
    let tk = map::iso_consts::art_k();
    let part = |l: f32, w: f32, h: f32, b: Color, off: f32| -> (Sprite, f32) {
        let (l, w, h, off) = (l * tk, w * tk, h * hk(h), off * tk);
        let sp = iso_box_sprite(
            dir,
            &BoxSpec {
                len: l,
                wid: w,
                hgt: h,
                body: b,
                roof: palette::shade(b, 1.12),
                glass: pal::CAR_GLASS,
                windows: false,
                wheels: false,
                iso: true,
                cabin: false,
            },
        );
        (sp, off)
    };
    let extra: Option<(Sprite, f32)> = match style {
        // The lorry is drawn as a cab and a trailer, not one long box.
        Style::Lorry => None,
        Style::Mixer => Some(part(12.0, 7.0, 10.0, palette::rgb(0xd8, 0xd2, 0xc2), -2.5)),
        Style::CraneTruck => Some(part(15.0, 2.5, 2.5, pal::HIVIS_O, 5.0)),
        Style::BinLorry => Some(part(9.0, 8.5, 8.0, palette::shade(body, 0.92), -3.0)),
        Style::IceCream => Some(part(3.0, 3.0, 6.0, palette::rgb(0xe8, 0xc0, 0x60), 2.0)),
        Style::Camper => Some(part(8.0, 7.0, 3.0, palette::rgb(0xf4, 0xf0, 0xe8), 3.0)),
        Style::TowTruck => Some(part(11.0, 2.0, 2.0, palette::rgb(0xd0, 0x3c, 0x30), -4.0)),
        Style::Tractor => Some(part(6.0, 9.5, 6.0, palette::rgb(0x28, 0x28, 0x2c), -5.0)),
        // B76: the plough's blade sits across the nose, low and wide; a
        // gritter's hopper rides behind the cab.
        Style::Plough => Some(part(2.0, 12.0, 3.0, palette::rgb(0xd8, 0xd2, 0xc8), 9.0)),
        Style::Gritter => Some(part(9.0, 8.0, 5.0, palette::rgb(0xc8, 0x9a, 0x2e), -3.0)),
        // B75: a rider, so two wheels read as a person on a bike rather than a
        // speck of paint. A dark jacket, a pale head.
        Style::Motorbike | Style::Scooter | Style::Bicycle => {
            Some(part(2.6, 2.6, 6.5, palette::rgb(0x38, 0x3a, 0x44), -0.4))
        }
        _ => None,
    };
    match style {
        Style::Lorry => {
            // A short cab in front, the long trailer behind it.
            let cab = iso_box_sprite(
                dir,
                &BoxSpec { len: 8.0 * tk, wid: 9.0 * tk, hgt: 12.0 * hk(12.0), body, roof: palette::shade(body, 1.1), glass: pal::CAR_GLASS, windows: false, wheels: true, iso: true, cabin: false },
            );
            let trailer = iso_box_sprite(
                dir,
                &BoxSpec { len: 19.0 * tk, wid: 9.0 * tk, hgt: 11.0 * hk(11.0), body: palette::shade(body, 0.94), roof: palette::shade(body, 1.04), glass: pal::CAR_GLASS, windows: false, wheels: true, iso: true, cabin: false },
            );
            let mut both = Sprite::new(
                (cab.w.max(trailer.w) + 20).max(1),
                (cab.h.max(trailer.h) + 10).max(1),
            );
            both.set_anchor((both.w / 2) as i32, (both.h - 4) as i32);
            let (ax, ay) = (both.ax, both.ay);
            both.blit(
                &trailer,
                ax - (axis.0 * 5.0 * tk) as i32 - trailer.ax,
                ay - (axis.1 * 5.0 * tk) as i32 - trailer.ay,
            );
            both.blit(
                &cab,
                ax + (axis.0 * 8.0 * tk) as i32 - cab.ax,
                ay + (axis.1 * 8.0 * tk) as i32 - cab.ay,
            );
            both
        }
        _ => match extra {
            None => main,
            Some((p, off)) => {
                let w = main.w.max(p.w) + 24;
                let h = main.h.max(p.h) + 8;
                let mut combined = Sprite::new(w, h);
                combined.set_anchor((w / 2) as i32, (h - 4) as i32);
                let (ax, ay) = (combined.ax, combined.ay);
                combined.blit(&main, ax - main.ax, ay - main.ay);
                combined.blit(
                    &p,
                    ax + (axis.0 * off) as i32 - p.ax,
                    ay + (axis.1 * off) as i32 - p.ay,
                );
                combined
            }
        },
    }
}

/// The screen-space direction a vehicle travels, as a unit vector on the 2:1
/// diamond (used to place the parts of a multi-box design).
fn travel_axis(dir: usize) -> (f32, f32) {
    match dir {
        0 => (0.894, 0.447),
        1 => (-0.894, 0.447),
        2 => (-0.894, -0.447),
        _ => (0.894, -0.447),
    }
}

/// A horse and cart (B49): a flat timber bed with a load, and the horse in
/// front of it. Two boxes would read as a lorry; the horse is a small dark shape
/// with a neck and legs, which is enough at this scale.
/// B123: the village's horse-drawn pumper — the cart's horse and a red
/// wagon carrying a brass pump cylinder.
fn pumper_sprite(dir: usize) -> Sprite {
    let mut s = cart_sprite(dir, 0);
    let red = palette::rgb(0xc4, 0x26, 0x22);
    let red_d = palette::rgb(0x82, 0x18, 0x16);
    let brass = palette::rgb(0xe0, 0xb8, 0x48);
    let cart = pal::CART;
    let load: Vec<Color> = pal::CART_LOAD.to_vec();
    // The wagon's planks and load go red; the top of the load gets a brass
    // pump drum.
    let mut top = (usize::MAX, 0usize, 0usize);
    for y in 0..s.h {
        for x in 0..s.w {
            let p = s.get(x, y);
            if p == palette::TRANSPARENT {
                continue;
            }
            let lp = load.iter().any(|&c| p == c || p == palette::shade(c, 0.98) || p == palette::shade(c, 0.66));
            if p == cart || p == palette::shade(cart, 0.98) || p == palette::shade(cart, 0.66) || lp {
                s.set(x, y, if lp || p == cart { red } else { red_d });
                if lp && y < top.0 {
                    top = (y, x, x);
                }
            }
        }
    }
    if top.0 != usize::MAX {
        let (y, x, _) = top;
        for dy in 0..3usize {
            for dx in 0..3usize {
                if y >= dy && x + dx < s.w {
                    s.set(x + dx, y - dy, if dx == 0 { palette::shade(brass, 1.15) } else { brass });
                }
            }
        }
    }
    s
}

fn cart_sprite(dir: usize, variant: u8) -> Sprite {
    let load = pal::CART_LOAD[variant as usize % pal::CART_LOAD.len()];
    let bed = iso_box_sprite(
        dir,
        &BoxSpec {
            len: 7.0,
            wid: 6.0,
            hgt: 3.0,
            body: pal::CART,
            roof: load,
            glass: pal::CART,
            windows: false,
            wheels: true,
            iso: true,
            cabin: false,
        },
    );
    let horse = iso_box_sprite(
        dir,
        &BoxSpec {
            len: 5.0,
            wid: 3.0,
            hgt: 7.0,
            body: pal::HORSE,
            roof: pal::HORSE_DARK,
            glass: pal::HORSE_DARK,
            windows: false,
            wheels: false,
            iso: true,
            cabin: false,
        },
    );
    // The travel axis on screen, so the horse goes in front of the bed.
    let axis: (f32, f32) = match dir {
        0 => (2.0, 1.0),
        1 => (-2.0, 1.0),
        2 => (-2.0, -1.0),
        _ => (2.0, -1.0),
    };
    let al = (axis.0 * axis.0 + axis.1 * axis.1).sqrt();
    let a = (axis.0 / al, axis.1 / al);
    let w = bed.w.max(horse.w) + 16;
    let h = bed.h.max(horse.h) + 6;
    let mut s = Sprite::new(w, h);
    let ax = (w / 2) as i32;
    let ay = (h - 3) as i32;
    s.set_anchor(ax, ay);
    // The bed sits back, the horse ahead of it.
    s.blit(
        &bed,
        ax - (a.0 * 4.0) as i32 - bed.ax,
        ay - (a.1 * 4.0) as i32 - bed.ay,
    );
    s.blit(
        &horse,
        ax + (a.0 * 5.0) as i32 - horse.ax,
        ay + (a.1 * 5.0) as i32 - horse.ay,
    );
    s
}

/// What an isometric vehicle box is made of.
pub struct BoxSpec {
    /// Length along the road, in screen pixels.
    pub len: f32,
    /// Width across the road, in pixels.
    pub wid: f32,
    /// Height above the ground, in pixels.
    pub hgt: f32,
    pub body: Color,
    pub roof: Color,
    pub glass: Color,
    /// A lit window strip along the sides (buses, trams, train cars).
    pub windows: bool,
    /// Two dark wheels at the bottom of the visible side.
    pub wheels: bool,
    /// B59b: the width runs along the *other isometric axis* (a true box on
    /// the tile grid), not the screen-perpendicular. Road vehicles use it so a
    /// car stands square in a bay and in its lane; the rail art keeps its look.
    pub iso: bool,
    /// A glazed cabin over a lower body (cars); otherwise a plain box.
    pub cabin: bool,
}

/// Draw an axis-aligned isometric box as a sprite, anchored on its ground point.
/// Used for every vehicle in the game (traffic, trains, trams, boats, ships), so
/// they all sit on the ground plane the same way — which is what puts a train
/// car on its rails instead of beside them (H31b).
pub fn iso_box_sprite(dir: usize, spec: &BoxSpec) -> Sprite {
    if spec.iso {
        return iso_vehicle_sprite(dir, spec);
    }
    let (len, wid, hgt) = (spec.len, spec.wid, spec.hgt);
    // Screen axis of travel, and the axis across the road (2:1 iso).
    let axis: (f32, f32) = match dir {
        0 => (2.0, 1.0),
        1 => (-2.0, 1.0),
        2 => (-2.0, -1.0),
        _ => (2.0, -1.0),
    };
    let al = (axis.0 * axis.0 + axis.1 * axis.1).sqrt();
    let a = (axis.0 / al, axis.1 / al);
    let p = if spec.iso { (-a.0, a.1) } else { (-a.1, a.0) };
    let (hl, hw2) = (len * 0.5, wid * 0.5);
    let he = a.0.abs() * hl + p.0.abs() * hw2;
    let ve = a.1.abs() * hl + p.1.abs() * hw2;
    let w = (2.0 * he + 6.0).ceil() as usize;
    let h = (2.0 * ve + hgt + 4.0).ceil() as usize;
    let mut fb = Framebuffer::new(w, h);
    let (ox, oy) = (w as f32 * 0.5, h as f32 - ve - 2.0);
    let proj = |u: f32, v: f32, z: f32| -> (f32, f32) {
        (ox + u * a.0 + v * p.0, oy + u * a.1 + v * p.1 - z)
    };
    let body = spec.body;
    let top = spec.roof;
    let lit = palette::shade(body, 0.98);
    let shade = palette::shade(body, 0.68);
    // B60/D74: no baked shadow in the sprite any more — the vehicle's shadow is
    // projected each frame from the same light everything else reads, so it
    // turns with the sun instead of always pointing the same way.
    // The four side faces: draw the ones that face the camera.
    let sides = [
        ((0.0, -hw2), (len, 0.0)),
        ((0.0, hw2), (len, 0.0)),
        ((-hl, 0.0), (0.0, wid)),
        ((hl, 0.0), (0.0, wid)),
    ];
    for (i, (o, d)) in sides.into_iter().enumerate() {
        // Outward normal of this side, in (u, v) space, then on screen.
        let outward = if i == 0 || i == 2 { -1.0 } else { 1.0 };
        let n = if i < 2 {
            (0.0, outward)
        } else {
            (outward, 0.0)
        };
        let nx = n.0 * a.0 + n.1 * p.0;
        let ny = n.0 * a.1 + n.1 * p.1;
        if (spec.iso && ny <= 0.0) || (ny <= 0.0 && nx <= 0.0) {
            continue;
        }
        let c0 = (o.0, o.1);
        let c1 = (o.0 + d.0, o.1 + d.1);
        let col = if ny > nx * 0.4 { shade } else { lit };
        fb.fill_poly(
            &[
                proj(c0.0, c0.1, hgt),
                proj(c1.0, c1.1, hgt),
                proj(c1.0, c1.1, 0.0),
                proj(c0.0, c0.1, 0.0),
            ],
            col,
        );
        if spec.windows && hgt > 4.0 {
            // A strip of lit windows along the upper half of the side.
            let steps = (len / 4.0).max(2.0) as i32;
            for k in 0..steps {
                let t0 = k as f32 / steps as f32;
                let t1 = (k as f32 + 0.6) / steps as f32;
                let pa = (c0.0 + d.0 * t0, c0.1 + d.1 * t0);
                let pb = (c0.0 + d.0 * t1, c0.1 + d.1 * t1);
                fb.fill_poly(
                    &[
                        proj(pa.0, pa.1, hgt - 1.5),
                        proj(pb.0, pb.1, hgt - 1.5),
                        proj(pb.0, pb.1, hgt * 0.5),
                        proj(pa.0, pa.1, hgt * 0.5),
                    ],
                    pal::BUS_WINDOW,
                );
            }
        }
        if i == 3 {
            // Windscreen on the front face.
            fb.fill_poly(
                &[
                    proj(c0.0, c0.1, hgt - 1.0),
                    proj(c1.0, c1.1, hgt - 1.0),
                    proj(c1.0, c1.1, hgt * 0.45),
                    proj(c0.0, c0.1, hgt * 0.45),
                ],
                spec.glass,
            );
        }
    }
    // The top face, with a highlight down the sunlit side.
    fb.fill_poly(
        &[
            proj(-hl, -hw2, hgt),
            proj(hl, -hw2, hgt),
            proj(hl, hw2, hgt),
            proj(-hl, hw2, hgt),
        ],
        top,
    );
    let (r0, r1) = (
        proj(-hl * 0.6, -hw2 * 0.55, hgt),
        proj(hl * 0.6, -hw2 * 0.55, hgt),
    );
    fb.line(r0, r1, palette::shade(top, 1.12));
    if spec.wheels {
        let k = if map::iso_consts::real() { 2 } else { 1 };
        for u in [-hl * 0.6, hl * 0.6] {
            let c = proj(u, hw2, 1.0);
            if k > 1 {
                let (cx, cy) = (c.0 as i32, c.1 as i32);
                fb.fill_rect(cx - 3, cy - 4, 7, 6, palette::shade(spec.body, 0.45));
                fb.fill_rect(cx - 2, cy - 3, 5, 5, pal::CAR_WHEEL);
                fb.fill_rect(cx - 1, cy - 2, 3, 3, palette::rgb(0x8a, 0x8e, 0x94));
            } else {
                fb.fill_rect(c.0 as i32 - 1, c.1 as i32 - 1, 2, 2, pal::CAR_WHEEL);
            }
        }
    }
    // Copy into a sprite, dropping the transparent background.
    let mut s = Sprite::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let c = fb.px()[y * w + x];
            if c != 0 {
                s.set(x, y, c);
            }
        }
    }
    s.set_anchor(ox as i32, oy as i32);
    s
}

/// A road vehicle as a true isometric box (B59b): the body on the tile grid, so
/// it stands square in a lane or a bay, with a glazed cabin on top of the
/// cars and the vans' windscreens. Same pixel sizes as before: a car is 14 px
/// long, 7 wide and 6 high.
fn iso_vehicle_sprite(dir: usize, spec: &BoxSpec) -> Sprite {
    let (len, wid, hgt) = (spec.len, spec.wid, spec.hgt);
    let (a, p) = if dir < 4 {
        let axis: (f32, f32) = match dir {
            0 => (2.0, 1.0),
            1 => (-2.0, 1.0),
            2 => (-2.0, -1.0),
            _ => (2.0, -1.0),
        };
        let al = (axis.0 * axis.0 + axis.1 * axis.1).sqrt();
        let a = (axis.0 / al, axis.1 / al);
        (a, (-a.0, a.1))
    } else {
        // B150: a box turned off the grid (a unit parked at an angle). The
        // world's own axes projected 2:1 and scaled so a grid-aligned box
        // keeps its pixel length: a world step (x, y) is (2(x - y), x + y)
        // on screen.
        let d = facing_vector(dir);
        let q = (-d.1, d.0);
        let k = 1.0 / 5f32.sqrt();
        let pr = |w: (f32, f32)| (2.0 * (w.0 - w.1) * k, (w.0 + w.1) * k);
        (pr(d), pr(q))
    };
    let (hl, hw2) = (len * 0.5, wid * 0.5);
    let he = a.0.abs() * hl + p.0.abs() * hw2;
    let ve = a.1.abs() * hl + p.1.abs() * hw2;
    let w = (2.0 * he + 6.0).ceil() as usize;
    let h = (2.0 * ve + hgt + 4.0).ceil() as usize;
    let mut fb = Framebuffer::new(w, h);
    let (ox, oy) = (w as f32 * 0.5, h as f32 - ve - 2.0);
    let proj = |u: f32, v: f32, z: f32| -> (f32, f32) {
        (ox + u * a.0 + v * p.0, oy + u * a.1 + v * p.1 - z)
    };
    // The two faces that look at the camera: the one whose outward vector
    // points down-left is the lit one, the down-right one is in shade.
    let u_out = if a.1 > 0.0 { 1.0f32 } else { -1.0 };
    let v_out = if p.1 > 0.0 { 1.0f32 } else { -1.0 };
    let left_is_u = (a.0 * u_out) < 0.0;
    let paint = |fb: &mut Framebuffer,
                 (u0, u1): (f32, f32),
                 (v0, v1): (f32, f32),
                 (z0, z1): (f32, f32),
                 side: Color,
                 top: Color,
                 uface: Option<Color>| {
        // The face at the far end along u (or near end, by what the camera
        // sees), then the face along v, then the top.
        let uu = if u_out > 0.0 { u1 } else { u0 };
        let vv = if v_out > 0.0 { v1 } else { v0 };
        let lit = palette::shade(side, 0.98);
        let dark = palette::shade(side, 0.66);
        let (uc, vc) = if left_is_u { (lit, dark) } else { (dark, lit) };
        let uc = uface.unwrap_or(uc);
        fb.fill_poly(
            &[proj(uu, v0, z1), proj(uu, v1, z1), proj(uu, v1, z0), proj(uu, v0, z0)],
            uc,
        );
        fb.fill_poly(
            &[proj(u0, vv, z1), proj(u1, vv, z1), proj(u1, vv, z0), proj(u0, vv, z0)],
            vc,
        );
        fb.fill_poly(
            &[proj(u0, v0, z1), proj(u1, v0, z1), proj(u1, v1, z1), proj(u0, v1, z1)],
            top,
        );
    };
    let body = spec.body;
    let cab = matches!(spec.cabin, true);
    if cab {
        // Sedan: a body with a hood and a boot, a glazed cabin over the middle.
        let h1 = (hgt * 0.5).round().max(2.0);
        paint(&mut fb, (-hl, hl), (-hw2, hw2), (0.0, h1), body, palette::shade(body, 1.08), None);
        let cu = (-hl * 0.42, hl * 0.30);
        let cv = (-hw2 * 0.80, hw2 * 0.80);
        // Glass on the cabin's visible faces, the roof in the body colour.
        paint(
            &mut fb,
            cu,
            cv,
            (h1, hgt),
            spec.glass,
            spec.roof,
            None,
        );
        // A pillar of body colour at the far corner so the glass reads as
        // windows, not a black block.
        let uu = if u_out > 0.0 { cu.1 } else { cu.0 };
        let vv = if v_out > 0.0 { cv.1 } else { cv.0 };
        let (px0, py0) = proj(uu, vv, h1);
        let (px1, py1) = proj(uu, vv, hgt);
        fb.line((px0, py0), (px1, py1), palette::shade(body, 0.85));
    } else {
        paint(&mut fb, (-hl, hl), (-hw2, hw2), (0.0, hgt), body, spec.roof, None);
        // A windscreen band on the leading face.
        let uu = hl;
        let (v0, v1) = (-hw2 * 0.86, hw2 * 0.86);
        if (u_out > 0.0) && hgt > 4.0 {
            fb.fill_poly(
                &[
                    proj(uu, v0, hgt - 1.0),
                    proj(uu, v1, hgt - 1.0),
                    proj(uu, v1, hgt * 0.45),
                    proj(uu, v0, hgt * 0.45),
                ],
                spec.glass,
            );
        }
        if spec.windows && hgt > 4.0 {
            // A strip of lit windows along the upper half of the near side.
            let vv = if v_out > 0.0 { hw2 } else { -hw2 };
            let steps = (len / 4.0).max(2.0) as i32;
            for k in 0..steps {
                let t0 = -hl + len * k as f32 / steps as f32 + 0.5;
                let t1 = -hl + len * (k as f32 + 0.7) / steps as f32;
                fb.fill_poly(
                    &[
                        proj(t0, vv, hgt - 1.5),
                        proj(t1, vv, hgt - 1.5),
                        proj(t1, vv, hgt * 0.5),
                        proj(t0, vv, hgt * 0.5),
                    ],
                    pal::BUS_WINDOW,
                );
            }
        }
    }
    if spec.wheels {
        // Wheels on the near side: two dark pixels pairs at the bottom.
        let vv = if v_out > 0.0 { hw2 } else { -hw2 };
        let k = if map::iso_consts::real() { 2 } else { 1 };
        for u in [-hl * 0.6, hl * 0.6] {
            let c = proj(u, vv, 1.0);
            if k > 1 {
                // D108: a real tyre with a hub, and an arch over it.
                let (cx, cy) = (c.0 as i32, c.1 as i32);
                fb.fill_rect(cx - 3, cy - 4, 7, 6, palette::shade(spec.body, 0.45));
                fb.fill_rect(cx - 2, cy - 3, 5, 5, pal::CAR_WHEEL);
                fb.fill_rect(cx - 1, cy - 2, 3, 3, palette::rgb(0x8a, 0x8e, 0x94));
            } else {
                fb.fill_rect(c.0 as i32 - 1, c.1 as i32 - 1, 2, 2, pal::CAR_WHEEL);
            }
        }
        if k > 1 {
            // Door seams and a handle on the near side; head and tail lamps.
            let seam = palette::shade(spec.body, 0.62);
            let z1 = if cab { hgt * 0.5 } else { hgt * 0.8 };
            for u in [-hl * 0.18, hl * 0.42] {
                let (a0, a1) = (proj(u, vv, 2.0), proj(u, vv, z1));
                fb.line(a0, a1, seam);
            }
            let hd = proj(hl * 0.05, vv, z1 * 0.8);
            fb.put(hd.0 as i32, hd.1 as i32, palette::rgb(0xd8, 0xdc, 0xe0));
            let uu = if u_out > 0.0 { hl } else { -hl };
            for sv in [-hw2 * 0.7, hw2 * 0.7] {
                let l = proj(uu, sv, hgt * 0.28);
                fb.fill_rect(l.0 as i32 - 1, l.1 as i32 - 1, 3, 2, palette::rgb(0xff, 0xf0, 0xb8));
            }
        }
    }
    let mut s = Sprite::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let c = fb.px()[y * w + x];
            if c != 0 {
                s.set(x, y, c);
            }
        }
    }
    s.set_anchor(ox as i32, oy as i32);
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direction_maps_to_a_sprite() {
        assert_eq!(dir_index((1.0, 0.0)), 0);
        assert_eq!(dir_index((0.0, 1.0)), 1);
        assert_eq!(dir_index((-1.0, 0.0)), 2);
        assert_eq!(dir_index((0.0, -1.0)), 3);
    }

    #[test]
    fn a_sprite_actually_has_pixels() {
        for d in 0..4 {
            let s = sprite_for(Kind::Car, d, 0);
            let set = s.px.iter().filter(|c| **c != 0).count();
            assert!(set >= 6, "dir {d}: only {set} pixels set");
        }
    }

    #[test]
    fn every_kind_has_a_sprite_of_its_own_size() {
        for k in [Kind::Car, Kind::Bus, Kind::Truck, Kind::Emergency] {
            let s = sprite_for(k, 0, 0);
            assert!(s.w > 2 && s.h > 2, "{:?} sprite is {}x{}", k, s.w, s.h);
        }
    }
}

#[cfg(test)]
mod sprite_dump {
    use super::*;
    #[test]
    fn dump() {
        for d in 0..4 {
            let s = sprite_for(Kind::Car, d, 0);
            eprintln!("dir {d}: {}x{}", s.w, s.h);
            for y in 0..s.h {
                let mut row = String::new();
                for x in 0..s.w {
                    let c = s.get(x, y);
                    row.push(if c == 0 { '.' } else if c == pal::CAR_WHEEL { 'W' } else if c == pal::CAR_GLASS { 'G' } else { '#' });
                }
                eprintln!("{row}");
            }
        }
    }
}

#[cfg(test)]
mod b210_tests {
    use super::*;

    fn wheel_sprite() -> Sprite {
        // Two 2x2 hubs in a 12x6 body.
        let mut s = Sprite::new(12, 6);
        for y in 0..6 {
            for x in 0..12 {
                s.set(x, y, palette::rgb(0x40, 0x60, 0xa0));
            }
        }
        for (x, y) in [(2, 4), (3, 4), (2, 5), (3, 5), (8, 4), (9, 4), (8, 5), (9, 5)] {
            s.set(x, y, HUB);
        }
        s
    }

    /// The hubs are found, one per wheel, and the mark goes round clockwise
    /// rolling right (anticlockwise rolling left), a quarter turn a position.
    #[test]
    fn the_hub_mark_goes_round_the_right_way() {
        let s = wheel_sprite();
        let hubs = find_hubs(&s);
        assert_eq!(hubs.len(), 2);
        let h = &hubs[0];
        let right: Vec<_> = (0..4).map(|k| hub_mark(h, k, true)).collect();
        assert_eq!(right, vec![(2, 4), (3, 4), (3, 5), (2, 5)], "rolling right: top-left, top-right, bottom-right, bottom-left");
        let left: Vec<_> = (0..4).map(|k| hub_mark(h, k, false)).collect();
        assert_eq!(left, vec![(2, 4), (2, 5), (3, 5), (3, 4)]);
    }

    /// A braking body's nose drops a pixel, a pulling-away body's tail, a
    /// kneeling bus all of it; the wheels stay where they were.
    #[test]
    fn pitch_and_kneel_move_the_body_not_the_wheels() {
        let s = wheel_sprite();
        let dip = lowered(&s, (6, 12), 3);
        assert_eq!(dip.px[0 * 12 + 9], 0, "the nose's top row is empty after a dip");
        assert_ne!(dip.px[0 * 12 + 2], 0, "the tail did not move");
        for (x, y) in [(2, 4), (3, 5), (8, 4), (9, 5)] {
            assert_eq!(dip.px[y * 12 + x], HUB, "a wheel moved");
        }
        let kneel = lowered(&s, (0, 12), 3);
        assert!((0..12).all(|x| kneel.px[x] == 0));
        let m = Motion { travelled: 0.0, vel: 0.0, pitch: 1, kneel: false };
        assert_eq!(m.shape(), 1);
        assert_eq!(Motion { pitch: -1, ..m }.shape(), 2);
        assert_eq!(Motion { kneel: true, ..m }.shape(), 3);
        assert_eq!(Motion::default().shape(), 0);
    }
}

#[cfg(test)]
mod b124_tests {
    use super::*;

    /// B124: every cruiser livery is its own sprite in all four directions
    /// (`B124_SHEET=DIR` writes them, beside the saloon, at 1x and 6x as PPM).
    #[test]
    fn b124_cruiser_liveries() {
        for d in 0..4 {
            let v: Vec<Sprite> = (0..3).map(|v| style_sprite(Style::Police, d, v)).collect();
            assert!(v[0].px != v[1].px && v[1].px != v[2].px && v[0].px != v[2].px);
        }
        let Ok(dir) = std::env::var("B124_SHEET") else { return };
        let mut fb = Framebuffer::new(4 * 34, 4 * 30);
        fb.clear(palette::rgb(0x50, 0x54, 0x5c));
        for r in 0..4usize {
            for d in 0..4 {
                let s = if r < 3 { style_sprite(Style::Police, d, r as u8) } else { style_sprite(Style::Saloon, d, 1) };
                let s = shrink(&s, VEHICLE_SCALE);
                fb.blit_sprite(&s, d as i32 * 34 + 17 - s.ax, r as i32 * 30 + 22 - s.ay);
            }
        }
        let mut o = format!("P6 {} {} 255\n", fb.w * 6, fb.h * 6).into_bytes();
        for y in 0..fb.h * 6 {
            for x in 0..fb.w * 6 {
                let c = fb.px()[(y / 6) * fb.w + x / 6];
                o.extend([palette::r(c), palette::g(c), palette::b(c)]);
            }
        }
        std::fs::write(format!("{dir}/b124_cruisers.ppm"), o).unwrap();
        // B256 (D216): the same at 1:1 beside the 18 px person, the length drawn printed.
        crate::worldscale::init_product();
        let mut fb = Framebuffer::new(6 * 40, 4 * 34);
        fb.clear(palette::rgb(0x50, 0x54, 0x5c));
        for r in 0..4usize {
            let p = crate::people_art::figure_sprite(0, 0, 0, false, false);
            fb.blit_sprite(&p, 20 - p.ax, r as i32 * 34 + 26 - p.ay);
            for d in 0..4 {
                let s = if r < 3 { style_sprite(Style::Police, d, r as u8) } else { style_sprite(Style::Saloon, d, 1) };
                let s = shrink(&s, VEHICLE_SCALE);
                fb.blit_sprite(&s, (d as i32 + 1) * 40 + 20 - s.ax, r as i32 * 34 + 26 - s.ay);
                let (mut x0, mut x1, mut y0, mut y1) = (s.w, 0, s.h, 0);
                for y in 0..s.h {
                    for x in 0..s.w {
                        if s.px[y * s.w + x] >> 24 != 0 {
                            (x0, x1, y0, y1) = (x0.min(x), x1.max(x), y0.min(y), y1.max(y));
                        }
                    }
                }
                println!("row {r} dir {d}: {}x{} px drawn", x1 + 1 - x0, y1 + 1 - y0);
            }
        }
        let mut o = format!("P6 {} {} 255\n", fb.w, fb.h).into_bytes();
        for c in fb.px() {
            o.extend([palette::r(*c), palette::g(*c), palette::b(*c)]);
        }
        std::fs::write(format!("{dir}/b256_cruisers_1to1.ppm"), o).unwrap();
    }
}
