//! B202/D182: where a street post stands on its tile, in tile units, so the
//! renderer that draws it and the sim that keeps everything else out of it
//! agree to the hundredth of a tile.
//!
//! A post belongs on the pavement. It used to stand at the tile's centre (a
//! sign) or just off it (a signal), which is the middle of the carriageway: a
//! tram ran through every sign on its avenue and lorries clipped the signals.
//! Now a post stands in the kerb band of a closed edge of its lane tile, or, on
//! a crossing open on all four sides, in a corner wedge of the pavement.

use crate::TileMap;

/// How far a post stands from the tile edge it is set against (inside the
/// narrowest kerb band, 5/32 of a tile).
pub const KERB_INSET: f32 = 0.09;

fn lane(map: &TileMap, x: i32, y: i32) -> bool {
    map.in_bounds(x, y) && map.at(x, y).kind.is_lane()
}

/// The four edges in the order `[-y, +x, +y, -x]`, nearest the camera first:
/// the +y and +x kerbs face the viewer, so a post there is seen.
const PREF: [usize; 4] = [2, 1, 0, 3];

/// A post on lane tile `(x, y)`: `along` is how far along the kerb it stands
/// (0..1), `corner` which wedge it takes on a crossing open on all sides
/// (0..4, clockwise from the tile's origin corner).
fn post(map: &TileMap, x: i32, y: i32, along: f32, corner: usize) -> (f32, f32) {
    let dirs = [(0, -1), (1, 0), (0, 1), (-1, 0)];
    let (fx, fy) = (x as f32, y as f32);
    for e in PREF {
        let (dx, dy) = dirs[e];
        if lane(map, x + dx, y + dy) {
            continue;
        }
        let k = KERB_INSET;
        return match e {
            0 => (fx + along, fy + k),
            1 => (fx + 1.0 - k, fy + along),
            2 => (fx + 1.0 - along, fy + 1.0 - k),
            _ => (fx + k, fy + 1.0 - along),
        };
    }
    let k = KERB_INSET;
    match corner % 4 {
        0 => (fx + k, fy + k),
        1 => (fx + 1.0 - k, fy + k),
        2 => (fx + 1.0 - k, fy + 1.0 - k),
        _ => (fx + k, fy + 1.0 - k),
    }
}

/// Where a street-name blade or a stop sign stands on lane tile `(x, y)`.
pub fn sign_foot(map: &TileMap, x: i32, y: i32) -> (f32, f32) {
    post(map, x, y, 0.5, 2)
}

/// Where a traffic signal's post stands on lane tile `(x, y)`: along the same
/// kerb as a sign would, further on, so the two never share a spot.
pub fn signal_foot(map: &TileMap, x: i32, y: i32) -> (f32, f32) {
    post(map, x, y, 0.82, 1)
}

/// Where a street lamp's pole stands on a lane tile with open road on both
/// sides across it (a junction): the near corner wedge of the pavement. On
/// any other tile the renderer keeps the pole at the back of the kerb band.
pub fn lamp_foot(map: &TileMap, x: i32, y: i32) -> (f32, f32) {
    let k = KERB_INSET;
    let _ = map;
    (x as f32 + 1.0 - k, y as f32 + 1.0 - k)
}

/// B123: does the lamp post on lane tile `(x, y)` have a fire hydrant at the
/// kerb beside it? About one lamp in three. A pure function of the tile, so
/// the street renderer that draws it and the fire crews who run their supply
/// hose from it agree without anything being saved.
pub fn hydrant(x: i32, y: i32) -> bool {
    crate::rng::hash2(x, y, 0x4D2A_11D0) < 0.34
}

/// B123: where a hydrant stands on lane tile `(x, y)`: in the kerb band of a
/// closed edge (the side facing the camera first), a short way along from
/// the tile's corner, clear of a sign (0.5) and a signal (0.82).
pub fn hydrant_foot(map: &TileMap, x: i32, y: i32) -> (f32, f32) {
    post(map, x, y, 0.2, 3)
}
