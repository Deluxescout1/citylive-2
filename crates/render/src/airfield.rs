//! B216 (D206): the airfield drawn as a working airport.
//!
//! The geometry is the sim's (`sim::airfield`), handed over as a
//! [`FieldLook`]: the runway with its threshold, designation, touchdown-zone,
//! aiming-point, centre-line and edge markings (ICAO Annex 14 Vol I ch. 5),
//! connectors with holding-position markings (pattern A: two solid lines on
//! the taxiway side, two dashed on the runway side), the parallel taxiway,
//! the apron with lead-in lines, stop bars and stand numbers, the airside
//! service road, the terminal with its gate piers, the control tower, hangars,
//! the fuel farm, the kerb and car park, the perimeter fence, approach lights
//! and the PAPI. After dark or in low visibility the lights follow the ICAO
//! colours: runway edge white (yellow over the last third, the 600 m rule for
//! a short runway), threshold green, runway end red, centre line white then
//! alternating red and white then red near the end, taxiway edge blue and
//! centre line green, stand floodlights, red obstacle lights.
//!
//! The moving parts (aircraft, their ground vehicles, the jet bridges and the
//! aerodrome beacon) are movers: [`draw_airside`].

use crate::framebuffer::Framebuffer;
use crate::iso::Camera;
use crate::palette::{self, Color};
use crate::transit::{
    block_key, emissive, fill_tile_grown, ground_key, guarded, z_of, zone_rect, BLOCK_RISE,
};
use map::TileMap;

/// The frame rows (the sim's `airfield` constants; transitview's test keeps
/// the two in step).
pub const TAXI_ROW: i32 = 5;
pub const APRON_ROW: i32 = 6;
pub const STAND_TAIL: f32 = 7.35;
pub const SERVICE_ROW: i32 = 11;
pub const TERMINAL_ROW: i32 = 12;
pub const KERB_ROW: i32 = 14;
pub const PARK_ROW: i32 = 15;
pub const HOLD_NOSE: f32 = 2.7;

const ASPHALT: Color = palette::rgb(0x3a, 0x3c, 0x42);
const ASPHALT_TAXI: Color = palette::rgb(0x46, 0x48, 0x4e);
const ASPHALT_ROAD: Color = palette::rgb(0x40, 0x42, 0x47);
const CONCRETE: Color = palette::rgb(0xa8, 0xa8, 0xa0);
const CONCRETE_JOINT: Color = palette::rgb(0x96, 0x96, 0x8e);
const PAINT: Color = palette::rgb(0xec, 0xea, 0xe0);
const YELLOW: Color = palette::rgb(0xf0, 0xc2, 0x2a);
const RED_PAINT: Color = palette::rgb(0xc8, 0x3a, 0x30);
const GRASS_MOWN: Color = palette::rgb(0x6e, 0x9a, 0x46);
const GRASS_STRIP: Color = palette::rgb(0x5e, 0x8a, 0x3e);
const GLASS: Color = palette::rgb(0x4e, 0x72, 0x90);
const GLASS_SKY: Color = palette::rgb(0x8a, 0xb4, 0xd0);
const STEEL: Color = palette::rgb(0x9a, 0x9e, 0xa6);
const STEEL_DARK: Color = palette::rgb(0x6a, 0x6e, 0x76);
const ROOF: Color = palette::rgb(0xc8, 0xcc, 0xd0);
const FENCE: Color = palette::rgb(0x8a, 0x8e, 0x92);

/// What the renderer needs of a B216 airfield.
#[derive(Default, Clone, PartialEq, Debug)]
pub struct FieldLook {
    /// The frame: 0 = along tile x; the apron's side; tile (0,0).
    pub axis: u8,
    pub flip: i32,
    pub x: i32,
    pub y: i32,
    /// 0 grass strip, 1 regional, 2 international.
    pub stage: u8,
    pub len: i32,
    pub connectors: Vec<i32>,
    /// (centre along, size 0 GA / 1 code C / 2 wide, jet bridge).
    pub stands: Vec<(f32, u8, bool)>,
    pub terminal: (i32, i32),
    pub tower: Option<i32>,
    pub hangars: Vec<(i32, i32)>,
    /// First tile along, tank count.
    pub fuel: (i32, i32),
    pub park: (i32, i32),
    pub service: (i32, i32),
    /// Where the landside rows (terminal, kerb, car park) end along.
    pub landside: i32,
    /// The runway end in use (0 = take-offs along +i).
    pub end: u8,
    /// Low visibility: the lights are on by day.
    pub low_vis: bool,
    /// The designators of end 0 and end 1.
    pub names: (u8, u8),
    /// The approach lights: tiles out from each threshold.
    pub approach: i32,
    /// The access road tiles.
    pub access: Vec<(i32, i32)>,
    pub windsock: (i32, i32),
    /// Where the wind blows from, degrees true (for the windsock), and how
    /// hard (km/h).
    pub wind: Option<(f32, f32)>,
}

impl FieldLook {
    pub fn tile(&self, i: i32, a: i32) -> (i32, i32) {
        if self.axis == 0 { (self.x + i, self.y + self.flip * a) } else { (self.x + self.flip * a, self.y + i) }
    }

    /// Continuous frame point to tile space.
    pub fn world(&self, i: f32, a: f32) -> (f32, f32) {
        let across = if self.flip > 0 { a } else { 1.0 - a };
        if self.axis == 0 { (self.x as f32 + i, self.y as f32 + across) } else { (self.x as f32 + across, self.y as f32 + i) }
    }

    /// A frame direction in tile space.
    pub fn dir(&self, di: f32, da: f32) -> (f32, f32) {
        let da = da * self.flip as f32;
        if self.axis == 0 { (di, da) } else { (da, di) }
    }

    /// Does `+a` lie on the right of someone heading `di` (±1) along the
    /// runway? Seen from above with north down-screen, a heading `h` has its
    /// right at `(-h.y, h.x)` in tile space.
    pub fn a_is_right(&self, di: f32) -> bool {
        let h = self.dir(di, 0.0);
        let right = (-h.1, h.0);
        let a = self.dir(0.0, 1.0);
        // (The camera sees the digits side-on, so they read as a pilot on
        // the approach reads them, not as the viewer would.)
        right.0 * a.0 + right.1 * a.1 > 0.0
    }

    pub fn frame_of(&self, x: f32, y: f32) -> (f32, f32) {
        let (i, across) = if self.axis == 0 { (x - self.x as f32, y - self.y as f32) } else { (y - self.y as f32, x - self.x as f32) };
        (i, if self.flip > 0 { across } else { 1.0 - across })
    }

    fn apron_end(&self) -> i32 {
        self.service.1
    }

    fn stand_half(size: u8) -> f32 {
        match size {
            0 => 1.0,
            1 => 1.5,
            _ => 2.0,
        }
    }

    /// The true length a runway of this tier stands for (D142), metres.
    fn real_len(&self) -> f32 {
        match self.stage {
            0 => 800.0,
            1 => 2000.0,
            _ => 3000.0,
        }
    }
}

/// What a tile of the airfield is.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Ground {
    Runway,
    Connector,
    Taxiway,
    Apron,
    Service,
    Building,
    Kerb,
    Park,
}

fn classify(f: &FieldLook, i: i32, a: i32) -> Option<Ground> {
    let in_len = i >= 0 && i < f.len;
    if in_len && (0..2).contains(&a) {
        return Some(Ground::Runway);
    }
    if f.connectors.contains(&i) && (2..TAXI_ROW).contains(&a) {
        return Some(Ground::Connector);
    }
    if in_len && a == TAXI_ROW {
        return Some(Ground::Taxiway);
    }
    let ae = f.apron_end();
    if i >= 1 && i < ae {
        if (APRON_ROW..SERVICE_ROW).contains(&a) {
            return Some(Ground::Apron);
        }
        if a == SERVICE_ROW {
            return Some(Ground::Service);
        }
        if i >= f.landside {
            return None;
        }
        if (TERMINAL_ROW..KERB_ROW).contains(&a) {
            return Some(Ground::Building);
        }
        if a == KERB_ROW {
            return Some(Ground::Kerb);
        }
        if (PARK_ROW..PARK_ROW + 2).contains(&a) && i >= f.park.0 && i < f.park.1 {
            return Some(Ground::Park);
        }
    }
    None
}

/// The whole B216 airfield into the static layer.
pub fn draw_field(fb: &mut Framebuffer, cam: &Camera, map: &TileMap, f: &FieldLook, glow: f32) {
    let paved = f.stage >= 1;
    // --- the ground, tile by tile in painter order ---
    let mut tiles: Vec<(i32, i32, i32, i32, Ground)> = Vec::new();
    for a in -1..PARK_ROW + 2 {
        for i in -1..f.len.max(f.apron_end()) + 1 {
            if let Some(g) = classify(f, i, a) {
                let (x, y) = f.tile(i, a);
                if map.in_bounds(x, y) && !map.at(x, y).is_water() {
                    tiles.push((x, y, i, a, g));
                }
            }
        }
    }
    tiles.sort_by_key(|t| (t.0 + t.1, t.0));
    for &(x, y, i, a, g) in &tiles {
        guarded(fb, zone_rect(cam, map, (x, y, 1, 1), 2), ground_key(x, y), true, |fb| {
            ground_tile(fb, cam, map, f, x, y, i, a, g, paved);
        });
    }
    // The access drive, as before.
    let along_x = f.access.windows(2).any(|w| w[0].1 == w[1].1);
    for &(x, y) in &f.access {
        if map.in_bounds(x, y) && classify_tile(f, x, y).is_none() {
            guarded(fb, zone_rect(cam, map, (x, y, 1, 1), 2), ground_key(x, y), true, |fb| {
                crate::transit::draw_access_tile(fb, cam, map, x, y, along_x);
            });
        }
    }
    // --- markings that span tiles (drawn after the tiles, one piece each) ---
    for &(x, y, i, a, g) in &tiles {
        guarded(fb, zone_rect(cam, map, (x, y, 1, 1), 4), ground_key(x, y), true, |fb| {
            markings(fb, cam, map, f, i, a, g, paved);
        });
    }
    // --- lights ---
    let lit = glow > 0.35 || f.low_vis;
    // The bloom: full at night; in fog by day a softer, wider halo.
    let night = ((glow - 0.35) / 0.4).clamp(0.0, 1.0);
    BLOOM.with(|b| b.set((if night > 0.0 { 0.6 + 0.4 * night } else if f.low_vis { 0.7 } else { 0.0 }, night)));
    if lit && paved {
        for &(x, y, i, a, g) in &tiles {
            guarded(fb, zone_rect(cam, map, (x, y, 1, 1), 18), ground_key(x, y), true, |fb| {
                lights(fb, cam, map, f, i, a, g, glow);
            });
        }
    }
    // --- B216 round 3: the floodlit apron ---
    // Each stand lies in the pool of the masts at its ends (ICAO Annex 14
    // 5.3.24: apron floodlighting, uniform over the stand, colour close to
    // daylight so liveries read). Night only: by day in fog the masts are on
    // but the pool is lost in the daylight.
    if night > 0.0 && paved {
        let hw = map::iso_consts::half_w() as f32;
        for s in &f.stands {
            let half = FieldLook::stand_half(s.1);
            let i0 = ((s.0 - half - 1.0).floor() as i32).max(1);
            let i1 = ((s.0 + half + 1.0).ceil() as i32).min(f.apron_end()).max(i0 + 1);
            let z = zone_of(f, i0, APRON_ROW, i1, SERVICE_ROW);
            let (cx, cy) = f.world(s.0, 8.7);
            let (tx, ty) = (cx.floor() as i32, cy.floor() as i32);
            let (ax, ay) = (z.0 + z.2 - 1, z.1 + z.3 - 1);
            if !map.in_bounds(tx, ty) || !map.in_bounds(z.0, z.1) || !map.in_bounds(ax, ay) {
                continue;
            }
            let c = cam.project(cx, cy, z_of(map, tx, ty));
            guarded(fb, zone_rect(cam, map, z, 4), ground_key(z.0 + z.2 - 1, z.1 + z.3 - 1), true, |fb| {
                pool(fb, c, L_FLOOD, 0.8, (half + 1.9) * hw, 1.6, APRON_KEEP);
            });
        }
    }
    // --- the fence, the approach lights, the PAPI ---
    fence(fb, cam, map, f);
    approach_lights(fb, cam, map, f, lit);
    papi(fb, cam, map, f, lit);
    // --- the buildings, far to near ---
    let mut blocks: Vec<(i32, u8, i32)> = Vec::new();
    let key_of = |i: i32, a: i32| {
        let (x, y) = f.tile(i, a);
        x + y
    };
    if f.stage >= 1 {
        // One piece a tile along, each with its own painter key, so an aircraft
        // or a vehicle beside one end is not hidden by the other (a long hall
        // under one key hid stands it was behind).
        for i in f.terminal.0..f.terminal.1 {
            blocks.push((key_of(i, TERMINAL_ROW + 1), 0, i));
        }
    } else {
        blocks.push((key_of(f.terminal.0, TERMINAL_ROW + 1), 6, 0));
    }
    for (n, h) in f.hangars.iter().enumerate() {
        blocks.push((key_of(h.0 + h.1 - 1, SERVICE_ROW - 1).max(key_of(h.0, SERVICE_ROW - 1)), 1, n as i32));
    }
    if let Some(t) = f.tower {
        blocks.push((key_of(t, TERMINAL_ROW), 2, t));
    }
    for k in 0..f.fuel.1 {
        let i = f.fuel.0 + 1 + k;
        blocks.push((key_of(i, TERMINAL_ROW + 1), 3, i));
    }
    // Floodlight masts at the stand boundaries.
    if f.stage >= 1 {
        for (n, s) in f.stands.iter().enumerate() {
            if n % 2 == 0 {
                let i = s.0 - FieldLook::stand_half(s.1);
                blocks.push((key_of(i.floor() as i32, SERVICE_ROW), 4, (i * 100.0) as i32));
            }
        }
    }
    blocks.push((f.windsock.0 + f.windsock.1, 5, 0));
    blocks.sort_by_key(|b| b.0);
    for (_, what, arg) in blocks {
        match what {
            0 => {
                let z = zone_of(f, arg, TERMINAL_ROW, arg + 1, TERMINAL_ROW + 2);
                guarded(fb, zone_rect(cam, map, z, BLOCK_RISE), block_key(z.0 + z.2 - 1, z.1 + z.3 - 1), false, |fb| {
                    terminal_piece(fb, cam, map, f, arg, glow);
                });
            }
            1 => {
                let h = f.hangars[arg as usize];
                let z = zone_of(f, h.0, APRON_ROW + 1, h.0 + h.1, SERVICE_ROW);
                guarded(fb, zone_rect(cam, map, z, BLOCK_RISE), block_key(z.0 + z.2 - 1, z.1 + z.3 - 1), false, |fb| {
                    crate::transit::draw_hangar(fb, cam, map, z);
                    if glow > 0.35 || f.low_vis {
                        obstacle_light(fb, cam, map, f.world(h.0 as f32 + 0.1, APRON_ROW as f32 + 1.1), 18);
                    }
                });
            }
            2 => {
                let (tx, ty) = f.tile(arg, TERMINAL_ROW);
                guarded(fb, zone_rect(cam, map, (tx - 1, ty - 1, 3, 3), BLOCK_RISE), block_key(tx, ty), false, |fb| {
                    tower(fb, cam, map, f, arg, glow);
                });
            }
            3 => {
                let (tx, ty) = f.tile(arg, TERMINAL_ROW + 1);
                guarded(fb, zone_rect(cam, map, (tx, ty, 1, 1), 60), block_key(tx, ty), false, |fb| {
                    fuel_tank(fb, cam, map, f, arg);
                });
            }
            4 => {
                let i = arg as f32 / 100.0;
                let (tx, ty) = f.tile(i.floor() as i32, SERVICE_ROW);
                guarded(fb, zone_rect(cam, map, (tx - 1, ty - 1, 3, 3), 90), block_key(tx, ty), false, |fb| {
                    flood_mast(fb, cam, map, f, i, glow > 0.35 || f.low_vis);
                });
            }
            5 => {
                let (wx, wy) = f.windsock;
                guarded(fb, zone_rect(cam, map, (wx - 1, wy - 1, 3, 3), 80), block_key(wx, wy), false, |fb| {
                    windsock(fb, cam, map, f);
                });
            }
            _ => {
                let z = zone_of(f, f.terminal.0, TERMINAL_ROW, f.terminal.1, TERMINAL_ROW + 2);
                guarded(fb, zone_rect(cam, map, z, BLOCK_RISE), block_key(z.0 + z.2 - 1, z.1 + z.3 - 1), false, |fb| {
                    clubhouse(fb, cam, map, f, glow);
                });
            }
        }
    }
}

fn classify_tile(f: &FieldLook, x: i32, y: i32) -> Option<Ground> {
    let (i, a) = f.frame_of(x as f32 + 0.5, y as f32 + 0.5);
    classify(f, i.floor() as i32, a.floor() as i32)
}

/// A frame rectangle as a tile zone `(x, y, w, h)`.
fn zone_of(f: &FieldLook, i0: i32, a0: i32, i1: i32, a1: i32) -> (i32, i32, i32, i32) {
    let (ax, ay) = f.tile(i0, a0);
    let (bx, by) = f.tile(i1 - 1, a1 - 1);
    (ax.min(bx), ay.min(by), (bx - ax).abs() + 1, (by - ay).abs() + 1)
}

/// A frame-space polygon on the ground at height `z`.
fn poly(fb: &mut Framebuffer, cam: &Camera, f: &FieldLook, z: i32, pts: &[(f32, f32)], c: Color) {
    let p: Vec<(f32, f32)> = pts
        .iter()
        .map(|&(i, a)| {
            let (x, y) = f.world(i, a);
            cam.project(x, y, z)
        })
        .collect();
    fb.fill_poly(&p, c);
}

/// A frame-space rectangle (`i0..i1` x `a0..a1`) on the ground.
fn rect(fb: &mut Framebuffer, cam: &Camera, f: &FieldLook, z: i32, i0: f32, a0: f32, i1: f32, a1: f32, c: Color) {
    poly(fb, cam, f, z, &[(i0, a0), (i1, a0), (i1, a1), (i0, a1)], c);
}

fn seg(fb: &mut Framebuffer, cam: &Camera, f: &FieldLook, z: i32, a: (f32, f32), b: (f32, f32), c: Color) {
    let (ax, ay) = f.world(a.0, a.1);
    let (bx, by) = f.world(b.0, b.1);
    fb.line(cam.project(ax, ay, z), cam.project(bx, by, z), c);
}

#[allow(clippy::too_many_arguments)]
fn ground_tile(fb: &mut Framebuffer, cam: &Camera, map: &TileMap, f: &FieldLook, x: i32, y: i32, i: i32, a: i32, g: Ground, paved: bool) {
    let c = match g {
        Ground::Runway => {
            if paved {
                // The touchdown zones are darker with rubber.
                let td = i <= 3 || i >= f.len - 4;
                if td { palette::shade(ASPHALT, 0.86) } else { ASPHALT }
            } else if (i + a) % 2 == 0 {
                GRASS_MOWN
            } else {
                GRASS_STRIP
            }
        }
        Ground::Connector | Ground::Taxiway => {
            if paved { ASPHALT_TAXI } else { GRASS_MOWN }
        }
        Ground::Apron => {
            if paved || a <= 8 {
                if (i + a) % 2 == 0 { CONCRETE } else { palette::shade(CONCRETE, 0.96) }
            } else {
                GRASS_MOWN
            }
        }
        Ground::Service | Ground::Kerb => ASPHALT_ROAD,
        Ground::Building => palette::shade(CONCRETE, 0.9),
        Ground::Park => palette::shade(ASPHALT_ROAD, 1.05),
    };
    fill_tile_grown(fb, cam, map, x, y, c, 1.2, 0);
    if g == Ground::Apron && paved {
        // Slab joints.
        let z = z_of(map, x, y);
        seg(fb, cam, f, z, (i as f32, a as f32), (i as f32 + 1.0, a as f32), CONCRETE_JOINT);
    }
}

const DIGITS: [[u8; 5]; 10] = [
    [0b111, 0b101, 0b101, 0b101, 0b111],
    [0b010, 0b110, 0b010, 0b010, 0b111],
    [0b111, 0b001, 0b111, 0b100, 0b111],
    [0b111, 0b001, 0b111, 0b001, 0b111],
    [0b101, 0b101, 0b111, 0b001, 0b001],
    [0b111, 0b100, 0b111, 0b001, 0b111],
    [0b111, 0b100, 0b111, 0b101, 0b111],
    [0b111, 0b001, 0b010, 0b010, 0b010],
    [0b111, 0b101, 0b111, 0b101, 0b111],
    [0b111, 0b101, 0b111, 0b001, 0b111],
];

/// The painted cells (frame rects `i0, a0, i1, a1`) of a digit (3 x 5
/// cells) laid on the runway, reading from the approach: rows run along the
/// runway (`+di`), columns across.
#[allow(clippy::too_many_arguments)]
fn digit_cells(f: &FieldLook, d: u8, i0: f32, a0: f32, di: f32, cell_i: f32, cell_a: f32, out: &mut Vec<[f32; 4]>) {
    let g = DIGITS[(d % 10) as usize];
    // Read from the approach: the top row is furthest down the runway, and
    // the columns run left to right as the pilot sees them.
    for (r, bits) in g.iter().enumerate() {
        for col in 0..3 {
            if bits >> (2 - col) & 1 == 0 {
                continue;
            }
            let ii = i0 + di * (4 - r) as f32 * cell_i;
            let side = if f.a_is_right(di) { col as f32 } else { (2 - col) as f32 };
            let aa = a0 + side * cell_a;
            let (ia, ib) = if di > 0.0 { (ii, ii + cell_i) } else { (ii - cell_i, ii) };
            out.push([ia, aa, ib, aa + cell_a]);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_digit(fb: &mut Framebuffer, cam: &Camera, f: &FieldLook, z: i32, d: u8, i0: f32, a0: f32, di: f32, cell_i: f32, cell_a: f32) {
    let mut cells = Vec::with_capacity(15);
    digit_cells(f, d, i0, a0, di, cell_i, cell_a, &mut cells);
    for c in cells {
        rect(fb, cam, f, z, c[0], c[1], c[2], c[3], PAINT);
    }
}

/// The painted cells of the designator at `end` (0 = the `i = 1` end, read
/// by a pilot landing along `+i`). Two digits side by side across the centre
/// line, the tens on the pilot's left. A pilot reads them upright from the
/// approach, so from the camera the far end's numbers stand upside down, as
/// they do on an aerial photo ("33" looks like "EE").
fn designator_cells(f: &FieldLook, end: u8) -> Vec<[f32; 4]> {
    let mut out = Vec::new();
    let last = f.len - 1;
    let (n, di, i0) = if end == 0 { (f.names.0, 1.0, 1.1) } else { (f.names.1, -1.0, (last - 1) as f32 + 0.9) };
    let (cell_i, cell_a) = (0.16, 0.12);
    let (tens, ones) = (n / 10, n % 10);
    let (a_tens, a_ones) = if f.a_is_right(di) { (0.55, 1.09) } else { (1.09, 0.55) };
    digit_cells(f, tens, i0, a_tens, di, cell_i, cell_a, &mut out);
    digit_cells(f, ones, i0, a_ones, di, cell_i, cell_a, &mut out);
    out
}

#[allow(clippy::too_many_arguments)]
fn markings(fb: &mut Framebuffer, cam: &Camera, map: &TileMap, f: &FieldLook, i: i32, a: i32, g: Ground, paved: bool) {
    let (x, y) = f.tile(i, a);
    let z = z_of(map, x, y);
    let (fi, fa) = (i as f32, a as f32);
    match g {
        Ground::Runway if paved => {
            // Edge lines.
            if a == 0 {
                rect(fb, cam, f, z, fi - 0.01, 0.06, fi + 1.01, 0.12, PAINT);
            } else {
                rect(fb, cam, f, z, fi - 0.01, 1.88, fi + 1.01, 1.94, PAINT);
            }
            let last = f.len - 1;
            // Threshold piano keys at both ends: four stripes a row.
            if i == 0 || i == last {
                let (k0, k1) = if i == 0 { (fi + 0.12, fi + 0.62) } else { (fi + 0.38, fi + 0.88) };
                for s in 0..4 {
                    let a0 = fa + 0.08 + s as f32 * 0.23;
                    rect(fb, cam, f, z, k0, a0, k1, a0 + 0.12, PAINT);
                }
                // The threshold bar.
                let tb = if i == 0 { fi + 0.04 } else { fi + 0.9 };
                rect(fb, cam, f, z, tb, fa, tb + 0.06, fa + 1.0, PAINT);
            }
            // The designators, one per end, on the centre line beyond the keys.
            if a == 0 && (i == 1 || i == last - 1) && f.len >= 8 {
                for c in designator_cells(f, if i == 1 { 0 } else { 1 }) {
                    rect(fb, cam, f, z, c[0], c[1], c[2], c[3], PAINT);
                }
            }
            // Touchdown-zone pairs and the aiming point (a thick pair a sixth of
            // the way down from each threshold).
            let aim = ((f.len as f32) * 0.13).round() as i32;
            for (from, dir) in [(0, 1), (last, -1)] {
                let k = (i - from) * dir;
                if k == aim {
                    for side in [0.28f32, 1.46] {
                        let aa = if a == 0 && side < 1.0 || a == 1 && side > 1.0 { side } else { continue };
                        rect(fb, cam, f, z, fi + 0.1, aa, fi + 0.9, aa + 0.26, PAINT);
                    }
                } else if k >= 2 && k <= aim + 3 && k != aim && k % 2 == 0 {
                    for side in [0.36f32, 1.5] {
                        let aa = if a == 0 && side < 1.0 || a == 1 && side > 1.0 { side } else { continue };
                        rect(fb, cam, f, z, fi + 0.25, aa, fi + 0.7, aa + 0.08, PAINT);
                        rect(fb, cam, f, z, fi + 0.25, aa + 0.13, fi + 0.7, aa + 0.21, PAINT);
                    }
                }
            }
            // The centre line: dashes on the seam, between the ends' markings.
            if i >= 2 && i <= last - 2 && a == 0 && i % 2 == 0 {
                rect(fb, cam, f, z, fi + 0.1, 0.97, fi + 0.9, 1.03, PAINT);
            }
        }
        Ground::Connector if paved => {
            let ci = fi + 0.5;
            // The yellow centre line from the runway edge to the taxiway's.
            rect(fb, cam, f, z, ci - 0.025, fa, ci + 0.025, fa + 1.0, YELLOW);
            // Holding-position marking (pattern A) on the hold line.
            if (fa..fa + 1.0).contains(&HOLD_NOSE) {
                let h = HOLD_NOSE;
                for k in 0..2 {
                    let aa = h + 0.1 + k as f32 * 0.08;
                    rect(fb, cam, f, z, fi + 0.06, aa, fi + 0.94, aa + 0.04, YELLOW);
                }
                for k in 0..2 {
                    let aa = h - 0.04 - k as f32 * 0.08;
                    let mut s = fi + 0.06;
                    while s < fi + 0.94 {
                        rect(fb, cam, f, z, s, aa - 0.04, (s + 0.1).min(fi + 0.94), aa, YELLOW);
                        s += 0.18;
                    }
                }
            }
            // Edge lines.
            rect(fb, cam, f, z, fi + 0.02, fa, fi + 0.05, fa + 1.0, YELLOW);
            rect(fb, cam, f, z, fi + 0.95, fa, fi + 0.98, fa + 1.0, YELLOW);
        }
        Ground::Taxiway if paved => {
            rect(fb, cam, f, z, fi - 0.01, fa + 0.475, fi + 1.01, fa + 0.525, YELLOW);
            // Edge markings (a pair of yellow lines), broken at the connectors
            // and stand entries.
            if !f.connectors.contains(&i) {
                rect(fb, cam, f, z, fi, fa + 0.03, fi + 1.0, fa + 0.06, YELLOW);
            }
            // The turns onto the connectors.
            if f.connectors.contains(&i) {
                let ci = fi + 0.5;
                for s in [-1.0f32, 1.0] {
                    let mut last: Option<(f32, f32)> = None;
                    for k in 0..=8 {
                        let t = k as f32 / 8.0 * std::f32::consts::FRAC_PI_2;
                        let p = (ci + s * 0.5 * (1.0 - t.cos()), fa + 0.5 - 0.5 * t.sin());
                        if let Some(l) = last {
                            seg(fb, cam, f, z, l, p, YELLOW);
                        }
                        last = Some(p);
                    }
                }
            }
        }
        Ground::Apron if paved => {
            for (n, s) in f.stands.iter().enumerate() {
                let half = FieldLook::stand_half(s.1);
                if fi + 1.0 <= s.0 - half || fi >= s.0 + half {
                    continue;
                }
                // The lead-in line from the taxiway into the stand.
                if (s.0 >= fi) && (s.0 < fi + 1.0) {
                    rect(fb, cam, f, z, s.0 - 0.025, fa, s.0 + 0.025, fa + 1.0, YELLOW);
                    // The stop bar where the nose stops.
                    let nose = STAND_TAIL + match s.1 { 0 => 0.6, 1 => 1.9, _ => 3.5 };
                    if (fa..fa + 1.0).contains(&nose) {
                        rect(fb, cam, f, z, s.0 - 0.3, nose - 0.03, s.0 + 0.3, nose + 0.03, YELLOW);
                    }
                    // The stand number at the head of the stand.
                    if a == SERVICE_ROW - 1 {
                        let num = (n + 1) as u8;
                        paint_digit_small(fb, cam, f, z, num, s.0 + 0.15, fa + 0.55);
                    }
                }
                // The red equipment restraint line round the stand.
                if a >= APRON_ROW + 1 {
                    for edge in [s.0 - half + 0.05, s.0 + half - 0.05] {
                        if edge >= fi && edge < fi + 1.0 {
                            rect(fb, cam, f, z, edge - 0.015, fa, edge + 0.015, fa + 1.0, RED_PAINT);
                        }
                    }
                }
            }
            // The apron's edge line along the taxiway.
            if a == APRON_ROW {
                rect(fb, cam, f, z, fi, fa + 0.02, fi + 1.0, fa + 0.05, YELLOW);
            }
        }
        Ground::Service => {
            // A solid line on the apron side, a dashed one between the lanes.
            rect(fb, cam, f, z, fi, fa + 0.04, fi + 1.0, fa + 0.07, PAINT);
            rect(fb, cam, f, z, fi + 0.1, fa + 0.46, fi + 0.5, fa + 0.49, PAINT);
        }
        Ground::Kerb => {
            rect(fb, cam, f, z, fi, fa + 0.04, fi + 1.0, fa + 0.08, YELLOW);
            rect(fb, cam, f, z, fi + 0.1, fa + 0.48, fi + 0.55, fa + 0.51, PAINT);
        }
        Ground::Park => {
            // Bays and a car in most of them.
            for k in 0..4 {
                let b = fi + k as f32 * 0.25;
                rect(fb, cam, f, z, b, fa + 0.1, b + 0.015, fa + 0.45, PAINT);
                rect(fb, cam, f, z, b, fa + 0.55, b + 0.015, fa + 0.9, PAINT);
                let h = ((i * 7 + a * 13 + k * 5) as u32).wrapping_mul(2654435761) >> 24;
                for (row, a0) in [(0, fa + 0.14), (1, fa + 0.59)] {
                    if (h >> row) & 3 != 0 {
                        let cols = [
                            palette::rgb(0xc0, 0x3a, 0x34),
                            palette::rgb(0x2e, 0x5a, 0x9a),
                            palette::rgb(0xd8, 0xd8, 0xd4),
                            palette::rgb(0x2a, 0x2c, 0x30),
                            palette::rgb(0x8a, 0x8e, 0x94),
                            palette::rgb(0x4a, 0x7a, 0x46),
                        ];
                        let c = cols[((h >> 3) as usize + row) % cols.len()];
                        car_box(fb, cam, f, z, b + 0.05, a0, b + 0.2, a0 + 0.28, c);
                    }
                }
            }
        }
        _ => {}
    }
}

fn paint_digit_small(fb: &mut Framebuffer, cam: &Camera, f: &FieldLook, z: i32, n: u8, i0: f32, a0: f32) {
    if n >= 10 {
        paint_digit(fb, cam, f, z, n / 10, i0 - 0.2, a0, -1.0, 0.07, 0.06);
    }
    paint_digit(fb, cam, f, z, n % 10, i0, a0, -1.0, 0.07, 0.06);
}

/// A parked car: a small box with a darker roof.
fn car_box(fb: &mut Framebuffer, cam: &Camera, f: &FieldLook, z: i32, i0: f32, a0: f32, i1: f32, a1: f32, c: Color) {
    let h = 4;
    let p = |i: f32, a: f32, zz: i32| {
        let (x, y) = f.world(i, a);
        cam.project(x, y, zz)
    };
    let corners = [(i0, a0), (i1, a0), (i1, a1), (i0, a1)];
    let top: Vec<_> = corners.iter().map(|&(i, a)| p(i, a, z + h)).collect();
    // The two sides nearest the camera: the ones whose base is lowest on screen.
    for k in 0..4 {
        let (u, v) = (corners[k], corners[(k + 1) % 4]);
        let (pu, pv) = (p(u.0, u.1, z), p(v.0, v.1, z));
        let mid = p((u.0 + v.0) / 2.0, (u.1 + v.1) / 2.0, z);
        let cen = p((i0 + i1) / 2.0, (a0 + a1) / 2.0, z);
        if mid.1 > cen.1 {
            fb.fill_poly(&[pu, pv, p(v.0, v.1, z + h), p(u.0, u.1, z + h)], palette::shade(c, 0.72));
        }
    }
    fb.fill_poly(&top, c);
    let roof: Vec<_> = [(0.3f32, 0.25f32), (0.7, 0.25), (0.7, 0.75), (0.3, 0.75)]
        .iter()
        .map(|&(u, v)| p(i0 + (i1 - i0) * u, a0 + (a1 - a0) * v, z + h + 2))
        .collect();
    fb.fill_poly(&roof, palette::shade(c, 0.8));
}

/// One lamp: a bright core and a soft halo.
thread_local! {
    /// The ground lights' bloom for this bake: (strength, night). Set by
    /// [`draw_field`] from the glow and the visibility.
    static BLOOM: std::cell::Cell<(f32, f32)> = const { std::cell::Cell::new((0.0, 0.0)) };
}

/// The ground's colour under the full night tint, fitted to the product
/// frames (day grass (155, 201, 98) is (28, 35, 31) at night, day asphalt
/// (56, 58, 63) is (21, 25, 45)): `c * 0.08 + NIGHT_FLOOR`. The bloom starts
/// from it so its rim melts into the tinted ground instead of leaving a
/// day-bright ring (bloom pixels carry the emissive tag, which the tint
/// leaves alone).
const NIGHT_FLOOR: [f32; 3] = [17.0, 21.0, 37.0];
/// B216 round 3: the apron's concrete keeps more of its colour under the
/// night tint than grass or asphalt (day (168, 168, 160) is (40, 45, 75) at
/// night in the product frames), so a floodlight's pool melts into it with
/// no dark rim.
const APRON_KEEP: [f32; 3] = [0.14, 0.15, 0.24];

/// B216 round 2: a ground light's bloom, like a street lamp's pool but
/// round and small, so the runway, taxiway and approach lights read as a
/// lit outline at phone size. Ground only (props and other lights' cores
/// keep their colour); overlapping blooms take the brighter of the two.
fn bloom(fb: &mut Framebuffer, pt: (f32, f32), c: Color, k: f32) {
    let night = BLOOM.with(|b| b.get()).1;
    // An ellipse flattened like the iso ground; a little wider in fog.
    pool(fb, pt, c, k, 9.0 + 3.0 * (1.0 - night), 1.3, [0.08; 3]);
}

/// A lit ellipse on the ground, `rx` px wide each side (iso-flattened), its
/// edge falling off as `(1 - e)^fall`: a lamp's bloom, or (B216 round 3) a
/// floodlight's pool over a stand. `keep` is the share of the day colour
/// the night tint leaves, per channel (see [`NIGHT_FLOOR`]).
#[allow(clippy::too_many_arguments)]
fn pool(fb: &mut Framebuffer, pt: (f32, f32), c: Color, k: f32, rx: f32, fall: f32, keep: [f32; 3]) {
    let (strength, night) = BLOOM.with(|b| b.get());
    let gain = strength * k;
    if gain <= 0.02 {
        return;
    }
    let ry = rx * 0.5;
    let (cx, cy) = pt;
    let clip = fb.clip();
    let w = fb.w as i32;
    let depth_keys = fb.depth().is_some();
    for py in (cy - ry).floor() as i32..=(cy + ry).ceil() as i32 {
        for px in (cx - rx).floor() as i32..=(cx + rx).ceil() as i32 {
            if px < clip.x0 || px >= clip.x1 || py < clip.y0 || py >= clip.y1 {
                continue;
            }
            let e = (((px as f32 + 0.5 - cx) / rx).powi(2) + ((py as f32 + 0.5 - cy) / ry).powi(2)).sqrt();
            if e >= 1.0 {
                continue;
            }
            let i = (py * w + px) as usize;
            let cur = fb.px()[i];
            let tag = palette::alpha(cur);
            if cur == palette::TRANSPARENT || tag == crate::framebuffer::TAG_PROP {
                continue;
            }
            if depth_keys {
                let key = fb.depth().map(|d| d[i]).unwrap_or(0);
                if key != 0 && key & 1 == 0 {
                    continue;
                }
            }
            let a = (gain * (1.0 - e).powf(fall)).min(0.85);
            let new = if tag == 0xFE {
                // Already lit (another bloom, a lamp core): the brighter wins.
                let lit = palette::mix(cur, c, a * 0.5);
                palette::rgb(palette::r(cur).max(palette::r(lit)), palette::g(cur).max(palette::g(lit)), palette::b(cur).max(palette::b(lit)))
            } else {
                let ch = |v: u8, k: usize| -> u8 {
                    let n = v as f32 * keep[k] + NIGHT_FLOOR[k];
                    (v as f32 + (n - v as f32) * night).clamp(0.0, 255.0) as u8
                };
                let base = palette::rgb(ch(palette::r(cur), 0), ch(palette::g(cur), 1), ch(palette::b(cur), 2));
                palette::mix(base, c, a)
            };
            // At night the halo keeps its brightness under the tint (the
            // emissive tag); in fog by day it keeps the ground's own tag, so
            // the fog wash lies over it as over the ground (tagged, it stood
            // out of the fog as flat clear discs).
            let keep = if night > 0.0 { 0xFE } else { tag };
            fb.px_mut()[i] = palette::with_alpha(new, keep);
        }
    }
}

/// A ground light: its bloom, then the lamp.
fn ground_lamp(fb: &mut Framebuffer, pt: (f32, f32), c: Color, big: bool) {
    bloom(fb, pt, c, if big { 0.9 } else { 0.7 });
    lamp(fb, pt, c, big);
}

fn lamp(fb: &mut Framebuffer, pt: (f32, f32), c: Color, big: bool) {
    let (x, y) = (pt.0 as i32, pt.1 as i32);
    if big {
        fb.fill_rect(x - 1, y - 1, 2, 2, emissive(c));
    } else {
        fb.put(x, y, emissive(c));
    }
    for (dx, dy, a) in [(-1, 0, 0.45f32), (1, 0, 0.45), (0, -1, 0.35), (0, 1, 0.35), (-2, 0, 0.18), (2, 0, 0.18)] {
        fb.put_blended(x + dx, y + dy, c, a);
    }
}

const L_WHITE: Color = palette::rgb(0xff, 0xf4, 0xd8);
const L_YELLOW: Color = palette::rgb(0xff, 0xc8, 0x40);
const L_GREEN: Color = palette::rgb(0x50, 0xff, 0x70);
const L_RED: Color = palette::rgb(0xff, 0x44, 0x38);
const L_BLUE: Color = palette::rgb(0x58, 0x8c, 0xff);
/// Apron floodlight: a neutral-warm white (~4000 K LED).
const L_FLOOD: Color = palette::rgb(0xff, 0xe9, 0xc4);

#[allow(clippy::too_many_arguments)]
fn lights(fb: &mut Framebuffer, cam: &Camera, map: &TileMap, f: &FieldLook, i: i32, a: i32, g: Ground, glow: f32) {
    let (x, y) = f.tile(i, a);
    let z = z_of(map, x, y) + 1;
    let at = |ii: f32, aa: f32| {
        let (wx, wy) = f.world(ii, aa);
        cam.project(wx, wy, z)
    };
    let (fi, fa) = (i as f32, a as f32);
    let last = f.len - 1;
    // Distance to go (tiles) in the direction take-offs and landings run.
    let to_go = if f.end == 0 { (last - i) as f32 + 0.5 } else { i as f32 + 0.5 };
    let m_per_tile = f.real_len() / f.len.max(1) as f32;
    let to_go_m = to_go * m_per_tile;
    match g {
        Ground::Runway => {
            // Edge lights: white, yellow over the last 600 m or third.
            let caution = f.real_len().min(1800.0) / 3.0;
            let edge = if to_go_m <= caution.min(600.0) { L_YELLOW } else { L_WHITE };
            if a == 0 {
                ground_lamp(fb, at(fi + 0.5, 0.02), edge, true);
            } else {
                ground_lamp(fb, at(fi + 0.5, 1.98), edge, true);
            }
            // Centre line: white, alternating red and white from 900 m to
            // 300 m out, red over the last 300 m.
            if a == 0 && f.stage >= 2 {
                for k in 0..2 {
                    let ii = fi + 0.25 + k as f32 * 0.5;
                    let tg = (if f.end == 0 { f.len as f32 - ii } else { ii }) * m_per_tile;
                    let c = if tg <= 300.0 {
                        L_RED
                    } else if tg <= 900.0 {
                        if (i * 2 + k) % 2 == 0 { L_RED } else { L_WHITE }
                    } else {
                        L_WHITE
                    };
                    ground_lamp(fb, at(ii, 1.0), c, false);
                }
            }
            // Threshold green at the landing end, runway end red at the far end.
            let thr = if f.end == 0 { 0 } else { last };
            let far = if f.end == 0 { last } else { 0 };
            for (ti, c) in [(thr, L_GREEN), (far, L_RED)] {
                if i == ti {
                    let ii = if ti == 0 { fi + 0.03 } else { fi + 0.97 };
                    for k in 0..4 {
                        ground_lamp(fb, at(ii, fa + 0.12 + k as f32 * 0.25), c, true);
                    }
                }
            }
        }
        Ground::Taxiway => {
            // Blue edge lights, green centre line.
            ground_lamp(fb, at(fi + 0.5, fa + 0.04), L_BLUE, false);
            ground_lamp(fb, at(fi + 0.5, fa + 0.96), L_BLUE, false);
            if f.stage >= 2 || f.low_vis {
                ground_lamp(fb, at(fi + 0.25, fa + 0.5), L_GREEN, false);
                ground_lamp(fb, at(fi + 0.75, fa + 0.5), L_GREEN, false);
            }
        }
        Ground::Connector => {
            ground_lamp(fb, at(fi + 0.04, fa + 0.5), L_BLUE, false);
            ground_lamp(fb, at(fi + 0.96, fa + 0.5), L_BLUE, false);
            if f.stage >= 2 || f.low_vis {
                ground_lamp(fb, at(fi + 0.5, fa + 0.5), L_GREEN, false);
            }
            // The stop bar at the hold line in low visibility (red across).
            if f.low_vis && (fa..fa + 1.0).contains(&HOLD_NOSE) {
                for k in 0..4 {
                    ground_lamp(fb, at(fi + 0.15 + k as f32 * 0.23, HOLD_NOSE), L_RED, false);
                }
            }
        }
        Ground::Apron => {
            // The floodlit pools under the masts.
            let _ = glow;
        }
        _ => {}
    }
}

/// The perimeter fence: posts and a mesh line round the airfield.
fn fence(fb: &mut Framebuffer, cam: &Camera, map: &TileMap, f: &FieldLook) {
    let i_end = f.len.max(f.apron_end()) + 1;
    let (a0, a1) = (-2.6f32, (PARK_ROW + 2) as f32 + 0.4);
    let mut runs: Vec<((f32, f32), (f32, f32))> = Vec::new();
    let i0 = -1.6f32;
    let i1 = i_end as f32 + 0.6;
    runs.push(((i0, a0), (i1, a0)));
    runs.push(((i1, a0), (i1, a1)));
    runs.push(((i1, a1), (i0, a1)));
    runs.push(((i0, a1), (i0, a0)));
    for (p, q) in runs {
        let n = ((q.0 - p.0).abs() + (q.1 - p.1).abs()).ceil() as i32 * 2;
        for k in 0..n {
            let t0 = k as f32 / n as f32;
            let t1 = (k + 1) as f32 / n as f32;
            let u = (p.0 + (q.0 - p.0) * t0, p.1 + (q.1 - p.1) * t0);
            let v = (p.0 + (q.0 - p.0) * t1, p.1 + (q.1 - p.1) * t1);
            let (ux, uy) = f.world(u.0, u.1);
            let (vx, vy) = f.world(v.0, v.1);
            let (tx, ty) = (ux.floor() as i32, uy.floor() as i32);
            if !map.in_bounds(tx, ty) || map.at(tx, ty).is_water() || f.access.contains(&(tx, ty)) {
                continue;
            }
            let z = z_of(map, tx, ty);
            guarded(fb, zone_rect(cam, map, (tx, ty, 1, 1), 10), block_key(tx, ty), false, |fb| {
                let pu = cam.project(ux, uy, z);
                let pv = cam.project(vx, vy, z);
                fb.line((pu.0, pu.1 - 5.0), (pv.0, pv.1 - 5.0), FENCE);
                fb.line((pu.0, pu.1 - 2.0), (pv.0, pv.1 - 2.0), palette::shade(FENCE, 0.85));
                fb.line(pu, (pu.0, pu.1 - 6.0), palette::shade(FENCE, 0.7));
            });
        }
    }
}

/// Approach lights beyond each threshold: a row of white bars on posts down
/// the extended centre line with a crossbar, and red side rows for the
/// international field's precision system.
fn approach_lights(fb: &mut Framebuffer, cam: &Camera, map: &TileMap, f: &FieldLook, lit: bool) {
    if f.approach <= 0 {
        return;
    }
    for (end, sign) in [(0u8, -1i32), (1, 1)] {
        for k in 1..=f.approach {
            let i = if sign < 0 { -k } else { f.len - 1 + k };
            let (x, y) = f.tile(i, 0);
            if !map.in_bounds(x, y) || map.at(x, y).is_water() {
                continue;
            }
            let z = z_of(map, x, y);
            let ci = i as f32 + 0.5;
            guarded(fb, zone_rect(cam, map, (x, y, 1, 2), 20), block_key(x, y), false, |fb| {
                let bar = if k == 2 { 0.9 } else { 0.3 };
                let post = |fb: &mut Framebuffer, a: f32, c: Color, on: bool| {
                    let (wx, wy) = f.world(ci, a);
                    let p = cam.project(wx, wy, z);
                    fb.line(p, (p.0, p.1 - 4.0), STEEL_DARK);
                    if on {
                        // The bloom on the ground under the post.
                        bloom(fb, p, c, 0.75);
                        lamp(fb, (p.0, p.1 - 4.0), c, false);
                    } else {
                        fb.put(p.0 as i32, p.1 as i32 - 4, palette::shade(c, 0.6));
                    }
                };
                let n = (bar / 0.15) as i32;
                for s in -n..=n {
                    post(fb, 1.0 + s as f32 * 0.15, L_WHITE, lit);
                }
                if f.stage >= 2 && k <= 2 {
                    for s in [-0.6f32, 0.6] {
                        post(fb, 1.0 + s, L_RED, lit);
                    }
                }
                // A sequenced flasher (the rabbit) is a moving light: the
                // static picture shows its fixture.
                let _ = end;
            });
        }
    }
}

/// The PAPI beside the touchdown zone of the end in use, on the pilot's left:
/// four light units; on the 3° path a pilot sees two white and two red.
fn papi(fb: &mut Framebuffer, cam: &Camera, map: &TileMap, f: &FieldLook, lit: bool) {
    if f.stage < 1 {
        return;
    }
    let aim = (f.len as f32 * 0.13).round();
    let (ii, dir) = if f.end == 0 { (aim + 0.5, 1.0) } else { (f.len as f32 - aim - 0.5, -1.0) };
    // The pilot's left is the far side of the runway from the apron for one
    // direction and the apron side for the other; it goes on the strip side
    // (a = -0.6) or among the connectors' grass (a = 2.4).
    let left_a = if (dir > 0.0) == (f.flip * if f.axis == 0 { 1 } else { -1 } > 0) { -0.5 } else { 2.35 };
    let (x, y) = {
        let (wx, wy) = f.world(ii, left_a);
        (wx.floor() as i32, wy.floor() as i32)
    };
    if !map.in_bounds(x, y) {
        return;
    }
    let z = z_of(map, x, y);
    guarded(fb, zone_rect(cam, map, (x, y, 1, 1), 12), block_key(x, y), false, |fb| {
        for k in 0..4 {
            let a = left_a + (k as f32 - 1.5) * 0.12 * if left_a < 0.0 { -1.0 } else { 1.0 };
            let (wx, wy) = f.world(ii, a);
            let p = cam.project(wx, wy, z);
            fb.fill_rect(p.0 as i32 - 1, p.1 as i32 - 2, 3, 2, STEEL_DARK);
            let c = if k < 2 { L_WHITE } else { L_RED };
            if lit {
                ground_lamp(fb, (p.0, p.1 - 2.0), c, true);
            } else {
                fb.put(p.0 as i32, p.1 as i32 - 2, palette::shade(c, 0.7));
            }
        }
    });
}

/// A box in frame space: corners `(i0, a0)`-`(i1, a1)`, from `z0` up `h` px,
/// its camera-facing sides shaded.
#[allow(clippy::too_many_arguments)]
fn fbox(fb: &mut Framebuffer, cam: &Camera, f: &FieldLook, z0: i32, i0: f32, a0: f32, i1: f32, a1: f32, h: i32, top: Color, side: Color) {
    let (x0, y0) = f.world(i0, a0);
    let (x1, y1) = f.world(i1, a1);
    let (xa, xb) = (x0.min(x1), x0.max(x1));
    let (ya, yb) = (y0.min(y1), y0.max(y1));
    crate::transit::box_at(fb, cam, xa, ya, z0, xb - xa, yb - ya, h, top, side, palette::shade(side, 0.82));
}

/// One tile-long piece of the terminal: a long glass hall on rows 12-13
/// with a gate pier at every bridged stand, a roof with skylights and plant,
/// and the name on its face. Pieces are drawn far to near, so each one's
/// front covers the joint with the one behind and the hall reads as one.
fn terminal_piece(fb: &mut Framebuffer, cam: &Camera, map: &TileMap, f: &FieldLook, ti: i32, glow: f32) {
    let (t0, t1) = f.terminal;
    let (x, y) = f.tile(ti, TERMINAL_ROW);
    let z = z_of(map, x, y);
    let h = if f.stage >= 2 { 30 } else { 22 };
    let lit = glow > 0.35;
    let pane = if lit { emissive(palette::rgb(0xe8, 0xe0, 0xc0)) } else { GLASS };
    let a0 = TERMINAL_ROW as f32 + 0.06;
    let a1 = TERMINAL_ROW as f32 + 1.94;
    let i0 = if ti == t0 { ti as f32 + 0.05 } else { ti as f32 };
    let i1 = if ti == t1 - 1 { ti as f32 + 0.95 } else { ti as f32 + 1.0 };
    // The plinth and the hall.
    fbox(fb, cam, f, z, i0, a0, i1, a1, 3, palette::shade(CONCRETE, 0.9), palette::shade(CONCRETE, 0.8));
    fbox(fb, cam, f, z + 3, i0, a0, i1, a1, h - 3, ROOF, STEEL);
    // Curtain walls: glass bands with mullions on every face the camera sees.
    let faces: [((f32, f32), (f32, f32)); 4] = [((i0, a0), (i1, a0)), ((i1, a0), (i1, a1)), ((i1, a1), (i0, a1)), ((i0, a1), (i0, a0))];
    let cen = {
        let (wx, wy) = f.world((i0 + i1) / 2.0, (a0 + a1) / 2.0);
        cam.project(wx, wy, z)
    };
    for (n, (p, q)) in faces.into_iter().enumerate() {
        // The joints between pieces are inside the hall.
        let end_face = n == 1 || n == 3;
        if end_face && !((n == 1 && ti == t1 - 1) || (n == 3 && ti == t0)) {
            continue;
        }
        let mid = {
            let (wx, wy) = f.world((p.0 + q.0) / 2.0, (p.1 + q.1) / 2.0);
            cam.project(wx, wy, z)
        };
        if mid.1 <= cen.1 {
            continue; // a back face
        }
        let len = ((q.0 - p.0).abs() + (q.1 - p.1).abs()).max(0.1);
        let nb = (len * 5.0).round().max(1.0) as i32;
        for k in 0..nb {
            let t0 = (k as f32 + 0.12) / nb as f32;
            let t1 = (k as f32 + 0.88) / nb as f32;
            let u = (p.0 + (q.0 - p.0) * t0, p.1 + (q.1 - p.1) * t0);
            let v = (p.0 + (q.0 - p.0) * t1, p.1 + (q.1 - p.1) * t1);
            let (ux, uy) = f.world(u.0, u.1);
            let (vx, vy) = f.world(v.0, v.1);
            for (lo, hi) in [(5, h - 13), (h - 11, h - 3)] {
                let c = if lit && ((ti * 5 + k) * 7 + lo) % 5 == 0 { palette::shade(pane, 0.82) } else if lit { pane } else if lo == 5 { GLASS } else { GLASS_SKY };
                fb.fill_poly(&[cam.project(ux, uy, z + hi), cam.project(vx, vy, z + hi), cam.project(vx, vy, z + lo), cam.project(ux, uy, z + lo)], c);
            }
        }
    }
    // A skylight every other piece, plant at the far end.
    if (ti - t0) % 2 == 1 {
        rect(fb, cam, f, z + h, i0 + 0.2, a0 + 0.5, i1 - 0.2, a1 - 0.5, palette::rgb(0x8e, 0xb4, 0xc8));
    }
    if ti == t1 - 2 {
        fbox(fb, cam, f, z + h, i0 + 0.2, a0 + 0.3, i0 + 0.8, a0 + 0.9, 4, palette::rgb(0x8a, 0x8e, 0x92), palette::rgb(0x6e, 0x72, 0x76));
    }
    // Gate piers: a glazed box on the airside face at each bridged stand,
    // where the jet bridge's rotunda meets the hall.
    for st in &f.stands {
        let gi = st.0 - 0.35;
        if !st.2 || gi < ti as f32 || gi >= ti as f32 + 1.0 {
            continue;
        }
        fbox(fb, cam, f, z, gi - 0.22, TERMINAL_ROW as f32 - 0.18, gi + 0.22, TERMINAL_ROW as f32 + 0.1, 16, ROOF, if lit { pane } else { GLASS });
    }
    // The name on the face, on the middle piece: a blue board.
    if ti == (t0 + t1) / 2 {
        let (wx, wy) = f.world(ti as f32 + 0.5, if f.flip > 0 { a1 } else { a0 });
        let sgn = cam.project(wx, wy, z + h - 1);
        fb.fill_rect(sgn.0 as i32 - 9, sgn.1 as i32, 19, 3, palette::rgb(0x24, 0x4e, 0x86));
        for k in 0..5 {
            fb.put(sgn.0 as i32 - 7 + k * 4, sgn.1 as i32 + 1, PAINT);
        }
    }
    if ti == t1 - 1 && (glow > 0.35 || f.low_vis) {
        obstacle_light(fb, cam, map, f.world(i1 - 0.1, a0 + 0.1), h + 2);
    }
}

/// Draw `f` (a mover) and then put back every pixel in `r` where the static
/// layer holds something nearer than `key`: a ground vehicle or a jet bridge
/// behind the terminal stays behind it.
pub fn depth_guard(fb: &mut Framebuffer, r: crate::framebuffer::Rect, key: u16, depth: &[u16], f: impl FnOnce(&mut Framebuffer)) {
    let r = r.intersect(&crate::framebuffer::Rect::new(0, 0, fb.w as i32, fb.h as i32));
    if r.is_empty() || depth.len() < fb.w * fb.h {
        f(fb);
        return;
    }
    let w = (r.x1 - r.x0) as usize;
    let mut saved: Vec<u32> = Vec::with_capacity(w * (r.y1 - r.y0) as usize);
    for yy in r.y0..r.y1 {
        let row = yy as usize * fb.w;
        saved.extend_from_slice(&fb.px()[row + r.x0 as usize..row + r.x1 as usize]);
    }
    f(fb);
    let fw = fb.w;
    let px = fb.px_mut();
    for (n, yy) in (r.y0..r.y1).enumerate() {
        let row = yy as usize * fw;
        for xx in r.x0..r.x1 {
            let i = row + xx as usize;
            if depth[i] > key {
                px[i] = saved[n * w + (xx - r.x0) as usize];
            }
        }
    }
}

fn rect_z(fb: &mut Framebuffer, cam: &Camera, f: &FieldLook, z: i32, i0: f32, a0: f32, i1: f32, a1: f32, c: Color) {
    rect(fb, cam, f, z, i0, a0, i1, a1, c);
}

/// A grass field's clubhouse: a small timber building with a veranda.
fn clubhouse(fb: &mut Framebuffer, cam: &Camera, map: &TileMap, f: &FieldLook, glow: f32) {
    let (x, y) = f.tile(f.terminal.0, TERMINAL_ROW);
    let z = z_of(map, x, y);
    let i0 = f.terminal.0 as f32 + 0.2;
    let i1 = (f.terminal.0 + 2) as f32 - 0.2;
    let (a0, a1) = (TERMINAL_ROW as f32 + 0.2, TERMINAL_ROW as f32 + 1.4);
    fbox(fb, cam, f, z, i0, a0, i1, a1, 14, palette::rgb(0x8a, 0x5a, 0x3a), palette::rgb(0xc8, 0xa8, 0x78));
    fbox(fb, cam, f, z + 14, i0 - 0.05, a0 - 0.05, i1 + 0.05, a1 + 0.05, 3, palette::rgb(0x7a, 0x3a, 0x2e), palette::rgb(0x6a, 0x32, 0x28));
    if glow > 0.35 {
        let (wx, wy) = f.world((i0 + i1) / 2.0, a0);
        let p = cam.project(wx, wy, z + 7);
        fb.fill_rect(p.0 as i32 - 2, p.1 as i32 - 2, 4, 3, emissive(palette::rgb(0xff, 0xd8, 0x90)));
    }
}

fn obstacle_light(fb: &mut Framebuffer, cam: &Camera, map: &TileMap, at: (f32, f32), h: i32) {
    let (tx, ty) = (at.0.floor() as i32, at.1.floor() as i32);
    let z = if map.in_bounds(tx, ty) { z_of(map, tx, ty) } else { 0 };
    let p = cam.project(at.0, at.1, z + h);
    lamp(fb, p, L_RED, true);
}

/// The control tower: a tapering shaft, a glazed octagonal cab with a lip
/// and an antenna, the obstacle light on top. Taller at an international
/// field (the cab must see every stand).
fn tower(fb: &mut Framebuffer, cam: &Camera, map: &TileMap, f: &FieldLook, ti: i32, glow: f32) {
    let (x, y) = f.tile(ti, TERMINAL_ROW);
    let z = z_of(map, x, y);
    let (cx, cy) = f.world(ti as f32 + 0.5, TERMINAL_ROW as f32 + 0.5);
    let h = if f.stage >= 2 { 78 } else { 50 };
    let base = cam.project(cx, cy, z);
    let (bx, by) = (base.0 as i32, base.1 as i32);
    // The base building.
    crate::transit::box_at(fb, cam, cx - 0.35, cy - 0.35, z, 0.7, 0.7, 10, ROOF, STEEL, STEEL_DARK);
    // The shaft: concrete, lit stair windows.
    for k in 10..h - 12 {
        let w = 4 - (k * 2 / h);
        let c = if k % 6 < 3 { palette::rgb(0xc8, 0xc6, 0xbe) } else { palette::rgb(0xb8, 0xb6, 0xae) };
        fb.fill_rect(bx - w, by - k, w, 1, c);
        fb.fill_rect(bx, by - k, w, 1, palette::shade(c, 0.8));
        if k % 9 == 0 && glow > 0.35 {
            fb.put(bx - 1, by - k, emissive(palette::rgb(0xff, 0xe0, 0xa0)));
        }
    }
    // The cab.
    let cy0 = by - h + 2;
    fb.fill_rect(bx - 8, cy0 + 9, 17, 3, palette::rgb(0xd0, 0xd0, 0xc8));
    fb.fill_rect(bx - 7, cy0 + 1, 15, 8, if glow > 0.35 { emissive(palette::rgb(0x6a, 0xb0, 0x9a)) } else { palette::rgb(0x5a, 0x8a, 0x96) });
    for k in 0..7 {
        fb.put(bx - 6 + k * 2, cy0 + 1, palette::rgb(0xb8, 0xe0, 0xe8));
        fb.fill_rect(bx - 7 + k * 2 + 1, cy0 + 1, 1, 8, palette::rgb(0x3a, 0x40, 0x46));
    }
    fb.fill_rect(bx - 9, cy0, 19, 1, palette::rgb(0xf0, 0xf0, 0xea));
    fb.fill_rect(bx - 6, cy0 - 2, 13, 2, palette::rgb(0x9a, 0x9e, 0xa2));
    // Antenna and the obstacle light.
    fb.line((bx as f32 + 3.0, cy0 as f32 - 2.0), (bx as f32 + 3.0, cy0 as f32 - 10.0), STEEL_DARK);
    if glow > 0.35 || f.low_vis {
        lamp(fb, (bx as f32 + 3.0, cy0 as f32 - 10.0), L_RED, true);
    }
}

/// A fuel tank: a white cylinder with a grey roof inside a bund.
fn fuel_tank(fb: &mut Framebuffer, cam: &Camera, map: &TileMap, f: &FieldLook, i: i32) {
    let (x, y) = f.tile(i, TERMINAL_ROW + 1);
    let z = z_of(map, x, y);
    let (cx, cy) = f.world(i as f32 + 0.5, TERMINAL_ROW as f32 + 1.0);
    let c = cam.project(cx, cy, z);
    let r = 12.0;
    let h = 16;
    // The bund wall.
    rect(fb, cam, f, z, i as f32 + 0.05, TERMINAL_ROW as f32 + 0.1, i as f32 + 0.95, TERMINAL_ROW as f32 + 1.9, palette::rgb(0x8a, 0x86, 0x7e));
    // The shell: a vertical band of shaded columns.
    for dx in -(r as i32)..=(r as i32) {
        let t = dx as f32 / r;
        let ey = (1.0 - t * t).max(0.0).sqrt() * r * 0.5;
        let shade = 0.72 + 0.28 * (1.0 - (t + 0.4).abs().min(1.0));
        let col = palette::shade(palette::rgb(0xec, 0xea, 0xe2), shade);
        let x0 = c.0 as i32 + dx;
        fb.line((x0 as f32, c.1 + ey - h as f32), (x0 as f32, c.1 + ey), col);
    }
    // The roof ellipse.
    for dy in -(r as i32 / 2)..=(r as i32 / 2) {
        let t = dy as f32 / (r * 0.5);
        let w = ((1.0 - t * t).max(0.0)).sqrt() * r;
        fb.fill_rect((c.0 - w) as i32, (c.1 - h as f32 + dy as f32) as i32, (2.0 * w) as i32 + 1, 1, palette::rgb(0xb4, 0xb6, 0xb8));
    }
    // A red band and the stair.
    fb.fill_rect(c.0 as i32 - r as i32, c.1 as i32 - 4, 2 * r as i32 + 1, 1, palette::rgb(0xc8, 0x3a, 0x30));
    fb.line((c.0 + 5.0, c.1 + 3.0), (c.0 + 9.0, c.1 - h as f32 + 2.0), STEEL_DARK);
}

/// A floodlight mast at a stand boundary: a tall pole with a lamp head, and
/// at night a warm pool on the apron.
fn flood_mast(fb: &mut Framebuffer, cam: &Camera, map: &TileMap, f: &FieldLook, i: f32, lit: bool) {
    let a = SERVICE_ROW as f32 - 0.15;
    let (x, y) = f.world(i, a);
    let (tx, ty) = (x.floor() as i32, y.floor() as i32);
    if !map.in_bounds(tx, ty) {
        return;
    }
    let z = z_of(map, tx, ty);
    let p = cam.project(x, y, z);
    // (The pool it throws is drawn with the apron: `draw_field`.)
    let h = 46.0;
    fb.line(p, (p.0, p.1 - h), STEEL_DARK);
    fb.line((p.0 + 1.0, p.1), (p.0 + 1.0, p.1 - h), STEEL);
    fb.fill_rect(p.0 as i32 - 3, (p.1 - h) as i32 - 2, 7, 2, palette::rgb(0x5a, 0x5e, 0x64));
    if lit {
        for k in 0..3 {
            fb.put(p.0 as i32 - 2 + k * 2, (p.1 - h) as i32, emissive(palette::rgb(0xff, 0xf0, 0xc8)));
        }
        lamp(fb, (p.0, p.1 - h - 3.0), L_RED, false);
    }
}

/// The windsock, streaming with the wind (from `f.wind`), striped orange
/// and white; limp in a calm, straight out in a 15 kt wind.
fn windsock(fb: &mut Framebuffer, cam: &Camera, map: &TileMap, f: &FieldLook) {
    let (wx, wy) = f.windsock;
    let z = z_of(map, wx, wy);
    let p = cam.project(wx as f32 + 0.5, wy as f32 + 0.5, z);
    fb.line(p, (p.0, p.1 - 16.0), palette::rgb(0xd8, 0xd8, 0xd0));
    let (from, kmh) = f.wind.unwrap_or((270.0, 10.0));
    // It streams *downwind*: towards (from + 180).
    let az = (from + 180.0).to_radians();
    let dir = ((az.cos() - az.sin()) / std::f32::consts::SQRT_2, (az.sin() + az.cos()) / std::f32::consts::SQRT_2);
    let tip = cam.project(wx as f32 + 0.5 + dir.0 * 0.4, wy as f32 + 0.5 + dir.1 * 0.4, z);
    let (dx, dy) = (tip.0 - p.0, tip.1 - p.1);
    let l = (dx * dx + dy * dy).sqrt().max(1.0);
    let (ux, uy) = (dx / l, dy / l);
    let stiff = (kmh / 28.0).clamp(0.15, 1.0);
    let top = (p.0, p.1 - 16.0);
    for k in 0..5 {
        let t = k as f32 * 2.0;
        let sag = (1.0 - stiff) * t * 0.9;
        let c = if k % 2 == 0 { palette::rgb(0xf0, 0x7a, 0x22) } else { palette::rgb(0xf4, 0xf0, 0xe8) };
        let w = 3 - k / 2;
        fb.fill_rect((top.0 + ux * t * 1.4) as i32, (top.1 + uy * t * 0.7 + sag) as i32, 2, w.max(1), c);
    }
}

// ---------------------------------------------------------------- movers

/// What an airside mover is (`Body::set` for `Kind::Airside`).
pub mod code {
    pub const TUG: u8 = 0;
    pub const BAGGAGE: u8 = 1;
    pub const BELT: u8 = 2;
    pub const FUEL: u8 = 3;
    pub const CATERING: u8 = 4;
    pub const STAIRS: u8 = 5;
    pub const WATER: u8 = 6;
    pub const DEICER: u8 = 7;
    pub const FOLLOW_ME: u8 = 8;
    pub const BRIDGE: u8 = 20;
    pub const BEACON: u8 = 21;
}

/// An oriented box on the ground: centre, heading (tile space), half length
/// and width (tiles), from `z0` up `h` px.
#[allow(clippy::too_many_arguments)]
fn obox(fb: &mut Framebuffer, cam: &Camera, c: (f32, f32), d: (f32, f32), hl: f32, hw: f32, z0: i32, h: i32, top: Color, side: Color) {
    let n = (-d.1, d.0);
    let corners = [
        (c.0 + d.0 * hl + n.0 * hw, c.1 + d.1 * hl + n.1 * hw),
        (c.0 + d.0 * hl - n.0 * hw, c.1 + d.1 * hl - n.1 * hw),
        (c.0 - d.0 * hl - n.0 * hw, c.1 - d.1 * hl - n.1 * hw),
        (c.0 - d.0 * hl + n.0 * hw, c.1 - d.1 * hl + n.1 * hw),
    ];
    let cen = cam.project(c.0, c.1, z0);
    for k in 0..4 {
        let (u, v) = (corners[k], corners[(k + 1) % 4]);
        let mid = cam.project((u.0 + v.0) / 2.0, (u.1 + v.1) / 2.0, z0);
        if mid.1 >= cen.1 - 0.01 {
            let shade = if (mid.0 - cen.0) < 0.0 { 0.86 } else { 0.7 };
            fb.fill_poly(
                &[cam.project(u.0, u.1, z0), cam.project(v.0, v.1, z0), cam.project(v.0, v.1, z0 + h), cam.project(u.0, u.1, z0 + h)],
                palette::shade(side, shade),
            );
        }
    }
    let t: Vec<_> = corners.iter().map(|p| cam.project(p.0, p.1, z0 + h)).collect();
    fb.fill_poly(&t, top);
}

/// One ground vehicle (B216): drawn at the aircraft's own scale (20 m a tile),
/// so a tug is a tug beside a 737 and not a car. `raise` lifts the catering
/// truck's box, the belt loader's belt and the de-icer's boom.
#[allow(clippy::too_many_arguments)]
pub fn draw_gse(fb: &mut Framebuffer, cam: &Camera, map: &TileMap, x: f32, y: f32, dir: (f32, f32), kind: u8, raise: f32, night: bool, age: f32) {
    let z = map.ground_px(x, y);
    let m = |metres: f32| metres / 20.0;
    let d = {
        let l = (dir.0 * dir.0 + dir.1 * dir.1).sqrt().max(1e-4);
        (dir.0 / l, dir.1 / l)
    };
    let at = |along: f32| (x + d.0 * along, y + d.1 * along);
    let yellow = palette::rgb(0xe8, 0xb8, 0x2a);
    let white = palette::rgb(0xe6, 0xe6, 0xe0);
    let grey = palette::rgb(0x6a, 0x6e, 0x74);
    let cab_glass = palette::rgb(0x3a, 0x4a, 0x5a);
    match kind {
        code::TUG => {
            // A low, wide, heavy tug with a cab at the back.
            obox(fb, cam, (x, y), d, m(3.0), m(1.3), z, 3, palette::rgb(0x3a, 0x3e, 0x46), palette::rgb(0x2a, 0x2e, 0x34));
            obox(fb, cam, at(-m(1.6)), d, m(0.9), m(0.9), z + 3, 3, cab_glass, palette::rgb(0x2a, 0x2e, 0x34));
        }
        code::BAGGAGE => {
            // Tractor and three carts on a towbar, trailing behind.
            obox(fb, cam, (x, y), d, m(1.5), m(0.8), z, 3, palette::rgb(0x2e, 0x6a, 0xb0), palette::rgb(0x24, 0x52, 0x88));
            for k in 1..=3 {
                let c = at(-m(3.2) * k as f32);
                obox(fb, cam, c, d, m(1.3), m(0.8), z, 2, palette::rgb(0x8a, 0x8e, 0x94), grey);
                // Bags on the cart.
                obox(fb, cam, c, d, m(0.9), m(0.6), z + 2, 2, palette::rgb(0x5a, 0x3a, 0x2a), palette::rgb(0x4a, 0x2e, 0x22));
            }
        }
        code::BELT => {
            // The chassis and the inclined belt rising towards the hold door.
            obox(fb, cam, (x, y), d, m(4.0), m(1.1), z, 2, yellow, palette::shade(yellow, 0.8));
            let up = (3.0 + raise * 6.0) as i32;
            let a = cam.project(at(-m(3.5)).0, at(-m(3.5)).1, z + 3);
            let b = cam.project(at(m(3.8)).0, at(m(3.8)).1, z + up);
            fb.line(a, b, palette::rgb(0x2a, 0x2a, 0x2e));
            fb.line((a.0, a.1 - 1.0), (b.0, b.1 - 1.0), palette::rgb(0x4a, 0x4a, 0x50));
        }
        code::FUEL => {
            // A tanker: cab and a white tank.
            obox(fb, cam, at(m(3.6)), d, m(1.2), m(1.2), z, 5, palette::rgb(0xc8, 0x3a, 0x30), palette::rgb(0xa0, 0x2e, 0x26));
            obox(fb, cam, at(-m(1.2)), d, m(3.6), m(1.2), z + 1, 5, white, palette::rgb(0xb8, 0xb8, 0xb2));
            fb.fill_rect(cam.project(x, y, z + 3).0 as i32 - 1, cam.project(x, y, z + 3).1 as i32, 3, 1, palette::rgb(0xc8, 0x3a, 0x30));
        }
        code::CATERING => {
            // A cab and a white box on a scissor lift, raised to the galley door.
            obox(fb, cam, at(m(3.0)), d, m(1.0), m(1.2), z, 5, palette::rgb(0xe0, 0xe0, 0xd8), grey);
            obox(fb, cam, at(-m(1.0)), d, m(3.0), m(1.2), z, 2, grey, palette::rgb(0x4a, 0x4e, 0x54));
            let lift = (raise * 9.0) as i32;
            if lift > 0 {
                let p = cam.project(at(-m(1.0)).0, at(-m(1.0)).1, z + 2);
                for k in 0..lift {
                    let w = if k % 3 == 0 { 2 } else { 1 };
                    fb.fill_rect(p.0 as i32 - w, p.1 as i32 - k, 2 * w, 1, palette::rgb(0x3a, 0x3e, 0x44));
                }
            }
            obox(fb, cam, at(-m(1.0)), d, m(2.8), m(1.2), z + 2 + lift, 6, white, palette::rgb(0xd0, 0xd0, 0xca));
        }
        code::STAIRS => {
            // A stair truck: the stair rising towards the door.
            obox(fb, cam, (x, y), d, m(3.0), m(1.1), z, 3, palette::rgb(0xe0, 0xe0, 0xd8), grey);
            let a = cam.project(at(-m(2.5)).0, at(-m(2.5)).1, z + 3);
            let b = cam.project(at(m(3.2)).0, at(m(3.2)).1, z + 10);
            for k in 0..4 {
                let t = k as f32 / 3.0;
                fb.put((a.0 + (b.0 - a.0) * t) as i32, (a.1 + (b.1 - a.1) * t) as i32, palette::rgb(0x3a, 0x3e, 0x44));
            }
            fb.line(a, b, palette::rgb(0x9a, 0x9e, 0xa6));
        }
        code::WATER => {
            obox(fb, cam, (x, y), d, m(3.0), m(1.1), z, 4, palette::rgb(0x3a, 0x7a, 0xb8), palette::rgb(0x2e, 0x62, 0x92));
        }
        code::DEICER => {
            // A truck with a tank and a boom with a basket, spraying when up.
            obox(fb, cam, at(m(3.0)), d, m(1.3), m(1.3), z, 5, palette::rgb(0xf0, 0x8a, 0x22), palette::rgb(0xc8, 0x6a, 0x18));
            obox(fb, cam, at(-m(1.4)), d, m(3.2), m(1.3), z + 1, 5, palette::rgb(0xe8, 0xe4, 0xd8), grey);
            let base = cam.project(at(-m(2.5)).0, at(-m(2.5)).1, z + 7);
            let up = 6.0 + raise * 16.0;
            let tip = (base.0 + 3.0 + raise * 4.0, base.1 - up);
            fb.line(base, tip, palette::rgb(0xd8, 0xd8, 0xd0));
            fb.fill_rect(tip.0 as i32 - 1, tip.1 as i32 - 2, 3, 2, palette::rgb(0xf0, 0x8a, 0x22));
            if raise > 0.6 {
                // The glycol spray: an orange-tinged mist on the wing.
                for k in 0..14 {
                    let t = ((age * 7.0 + k as f32 * 1.7) % 9.0) / 9.0;
                    let px = tip.0 + 2.0 + t * 10.0 + ((k * 37) % 5) as f32 - 2.0;
                    let py = tip.1 + 2.0 + t * 7.0;
                    fb.put_blended(px as i32, py as i32, palette::rgb(0xff, 0xd0, 0x8a), 0.5 * (1.0 - t));
                }
            }
        }
        _ => {
            // Follow-me: a small yellow car with a chequer and a light bar.
            obox(fb, cam, (x, y), d, m(2.2), m(0.9), z, 4, yellow, palette::shade(yellow, 0.8));
        }
    }
    // The amber beacon every airside vehicle carries, flashing.
    if kind != code::BAGGAGE || night {
        let top = cam.project(x, y, z + 7);
        if ((age * 2.5 + x * 3.0) as i32) % 2 == 0 {
            if night {
                lamp(fb, top, palette::rgb(0xff, 0xa8, 0x30), false);
            } else {
                fb.put(top.0 as i32, top.1 as i32, palette::rgb(0xff, 0xa8, 0x30));
            }
        }
    }
    if night {
        // Headlights.
        let h = cam.project(at(m(4.0)).0, at(m(4.0)).1, z + 2);
        fb.put_blended(h.0 as i32, h.1 as i32, palette::rgb(0xff, 0xf4, 0xd0), 0.9);
    }
}

/// A jet bridge: the rotunda at the terminal (`root`), the telescoping tunnel
/// out to the door (`door`), the cab on its wheel bogie. `ext` 0 = parked
/// back against the terminal, 1 = on the aircraft.
#[allow(clippy::too_many_arguments)]
///
/// B126 r2: `door_h` is the (sill, top) of the door it serves, px above the
/// apron (`aircraft_model::door_px`): the tunnel and the cab ride at the
/// door's height, not at a fixed one above the aircraft's roof.
pub fn draw_bridge(fb: &mut Framebuffer, cam: &Camera, map: &TileMap, root: (f32, f32), door: (f32, f32), ext: f32, night: bool, door_h: (i32, i32)) {
    let parked = (root.0 + (door.0 - root.0) * 0.35, root.1 + (door.1 - root.1) * 0.35);
    let e = ext.clamp(0.0, 1.0);
    let end = (parked.0 + (door.0 - parked.0) * e, parked.1 + (door.1 - parked.1) * e);
    let z = map.ground_px(root.0, root.1);
    let h = door_h.0.max(3);
    let cab_h = (door_h.1 - door_h.0).max(3) + 1;
    let d = (end.0 - root.0, end.1 - root.1);
    let l = (d.0 * d.0 + d.1 * d.1).sqrt().max(1e-3);
    let dir = (d.0 / l, d.1 / l);
    let mid = ((root.0 + end.0) / 2.0, (root.1 + end.1) / 2.0);
    // The bogie leg under the cab.
    let leg = cam.project(end.0 - dir.0 * 0.08, end.1 - dir.1 * 0.08, z);
    fb.line(leg, (leg.0, leg.1 - h as f32), STEEL_DARK);
    fb.fill_rect(leg.0 as i32 - 2, leg.1 as i32 - 1, 5, 2, palette::rgb(0x2a, 0x2c, 0x30));
    // The tunnel: glass and steel at bridge height.
    obox(fb, cam, mid, dir, l / 2.0, 0.07, z + h, cab_h.min(5), ROOF, STEEL);
    let glass = if night { emissive(palette::rgb(0xf0, 0xe4, 0xc0)) } else { GLASS };
    let a = cam.project(root.0, root.1, z + h + cab_h.min(5) / 2 + 1);
    let b = cam.project(end.0, end.1, z + h + cab_h.min(5) / 2 + 1);
    fb.line(a, b, glass);
    // The cab at the door.
    obox(fb, cam, end, dir, 0.08, 0.1, z + h - 1, cab_h + 1, ROOF, palette::rgb(0x8a, 0x8e, 0x96));
    // The rotunda at the terminal.
    obox(fb, cam, root, (1.0, 0.0), 0.1, 0.1, z, h + 6, ROOF, STEEL);
}

/// The aerodrome beacon: alternating green and white flashes (civil land
/// aerodrome, ICAO Annex 14 5.3.3), about twelve a minute of each.
pub fn draw_beacon(fb: &mut Framebuffer, cam: &Camera, map: &TileMap, x: f32, y: f32, h: i32, angle: f32) {
    let z = map.ground_px(x, y);
    let p = cam.project(x, y, z + h);
    // Two lamps back to back: the flash is seen when one faces the camera.
    let a = angle.rem_euclid(360.0);
    let (on, c) = if a < 22.0 {
        (1.0 - a / 22.0, L_GREEN)
    } else if (180.0..202.0).contains(&a) {
        (1.0 - (a - 180.0) / 22.0, L_WHITE)
    } else {
        (0.0, L_WHITE)
    };
    fb.fill_rect(p.0 as i32 - 1, p.1 as i32, 3, 2, STEEL_DARK);
    if on > 0.0 {
        fb.fill_rect(p.0 as i32 - 1, p.1 as i32 - 2, 3, 2, emissive(c));
        let r = (3.0 + on * 6.0) as i32;
        for dx in -r..=r {
            let t = 1.0 - dx.abs() as f32 / r as f32;
            fb.put_blended(p.0 as i32 + dx, p.1 as i32 - 1, c, t * on * 0.7);
        }
        for dy in -3..=3 {
            fb.put_blended(p.0 as i32, p.1 as i32 - 1 + dy, c, on * 0.5 * (1.0 - dy.abs() as f32 / 4.0));
        }
    }
}

#[cfg(test)]
mod designator_tests {
    use super::*;

    /// Read the designator at `end` the way the pilot landing there sees it:
    /// "forward" and "right" come from the screen projection, not from
    /// `a_is_right`, so a handedness slip in the frame maths shows up.
    fn read_as_pilot(f: &FieldLook, end: u8) -> String {
        let cam = Camera::new(0, 0);
        let di = if end == 0 { 1.0 } else { -1.0 };
        let scr = |i: f32, a: f32| {
            let (x, y) = f.world(i, a);
            cam.project(x, y, 0)
        };
        let o = scr(5.0, 1.0);
        let fwd = { let p = scr(5.0 + di, 1.0); (p.0 - o.0, p.1 - o.1) };
        // Screen y runs down, so a heading (1, 0) has its right at (0, 1).
        let right = (-fwd.1, fwd.0);
        let pa = { let p = scr(5.0, 2.0); (p.0 - o.0, p.1 - o.1) };
        let s = if right.0 * pa.0 + right.1 * pa.1 > 0.0 { 1.0 } else { -1.0 };
        let cells: Vec<(f32, f32)> = designator_cells(f, end)
            .iter()
            .map(|c| (s * (c[1] + c[3]) * 0.5, di * (c[0] + c[2]) * 0.5))
            .collect();
        let mid = cells.iter().map(|c| c.0).sum::<f32>() / cells.len() as f32;
        let mut out = String::new();
        for left in [true, false] {
            let g: Vec<_> = cells.iter().filter(|c| (c.0 < mid) == left).collect();
            let x0 = g.iter().map(|c| c.0).fold(f32::MAX, f32::min);
            let y1 = g.iter().map(|c| c.1).fold(f32::MIN, f32::max);
            let mut rows = [0u8; 5];
            for c in &g {
                let col = ((c.0 - x0) / 0.12).round() as i32;
                let row = ((y1 - c.1) / 0.16).round() as i32;
                assert!((0..3).contains(&col) && (0..5).contains(&row), "cell off the grid: {col} {row}");
                rows[row as usize] |= 1 << (2 - col);
            }
            let d = DIGITS.iter().position(|r| *r == rows).unwrap_or_else(|| panic!("no digit reads {rows:?}"));
            out.push_str(&d.to_string());
        }
        out
    }

    #[test]
    fn designators_read_from_both_approaches_on_every_heading() {
        for axis in [0u8, 1] {
            for flip in [1, -1] {
                for names in [(15u8, 33u8), (9, 27), (36, 18), (24, 6), (12, 30)] {
                    let f = FieldLook { axis, flip, x: 10, y: 10, len: 27, names, stage: 2, ..Default::default() };
                    assert_eq!(read_as_pilot(&f, 0), format!("{:02}", names.0), "axis {axis} flip {flip} end 0");
                    assert_eq!(read_as_pilot(&f, 1), format!("{:02}", names.1), "axis {axis} flip {flip} end 1");
                }
            }
        }
    }
}
