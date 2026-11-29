//! B249 (D206): life behind the windows.
//!
//! B81 put one standing figure in a fifth of the lit panes, and on kit sprites
//! the choice was made per building, so a tower showed the same person in every
//! lit window. Here every lit window shows a small room instead: somebody
//! cooking, a couple at the table, the flicker of a TV, a reader in a chair, a
//! desk and a screen, a meeting, a cat on the sill, plants, a party, curtains
//! or blinds drawn, an empty lit room, a bedside lamp before the light goes
//! out. Most rooms have nobody in view; a person standing at the glass is rare.
//!
//! A window's room is a [`Look`]: the scene (5 bits) and its current frame (11
//! bits). The scene comes from the building's use, the hour (each window has
//! its own offset into the evening, so a facade never changes all at once) and
//! the window's hash; the frame from a slow clock with the window's own phase.
//! The scene repaints a window only when its look changes, which for most
//! scenes is every few seconds and for many never, so a city of lit windows
//! costs a few hundred small rects a second.
//!
//! People walk from room to room: a flat (one storey of one building, a few
//! windows wide) has one walker, and the windows it passes show them in turn.
//!
//! Everything is drawn as darker shapes in the window's own light (D198: a lit
//! window stays a clean rectangle in the facade's grid). Only the TV's cool
//! flicker and a party's coloured lights tint the glass, and both stay dim.

use crate::palette::{self, Color};

/// What a building is used for, as the windows read it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum Use {
    #[default]
    Home = 0,
    Office = 1,
    Shop = 2,
    Eat = 3,
}

/// A window's room right now: scene << 11 | frame. 0 is "no scene" (an unlit
/// window, or one too small to hold a room).
pub type Look = u16;

/// The scenes. The numbers are stored in [`Look`]s, so they never change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Scene {
    None = 0,
    Empty = 1,
    Cooking = 2,
    Eating = 3,
    Tv = 4,
    Reading = 5,
    Desk = 6,
    Meeting = 7,
    Walker = 8,
    Dog = 9,
    Cat = 10,
    Plants = 11,
    Party = 12,
    Curtains = 13,
    Blinds = 14,
    Lamp = 15,
    AtGlass = 16,
    Shelves = 17,
    Diners = 18,
    Cleaner = 19,
    /// B252 stage C (D209): a shop's counter with the keeper behind it and the
    /// customers the sim has inside (1..3) in front of it.
    Counter = 20,
}

const ALL: [Scene; 21] = [
    Scene::None,
    Scene::Empty,
    Scene::Cooking,
    Scene::Eating,
    Scene::Tv,
    Scene::Reading,
    Scene::Desk,
    Scene::Meeting,
    Scene::Walker,
    Scene::Dog,
    Scene::Cat,
    Scene::Plants,
    Scene::Party,
    Scene::Curtains,
    Scene::Blinds,
    Scene::Lamp,
    Scene::AtGlass,
    Scene::Shelves,
    Scene::Diners,
    Scene::Cleaner,
    Scene::Counter,
];

/// The scene of a look.
pub fn scene_of(l: Look) -> Scene {
    ALL.get((l >> 11) as usize).copied().unwrap_or(Scene::None)
}

/// The frame of a look.
pub fn frame_of(l: Look) -> u16 {
    l & 0x7FF
}

fn pack(s: Scene, frame: u32) -> Look {
    ((s as u16) << 11) | (frame.min(0x7FF) as u16)
}

/// How often the scene asks for new frames (seconds of real time).
pub const STEP_SECS: f32 = 0.5;

/// A small integer hash.
#[inline]
pub fn mix32(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7FEB_352D);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846C_A68B);
    x ^= x >> 16;
    x
}

#[inline]
fn unit(h: u32) -> f32 {
    (h & 0xFFFF) as f32 / 65535.0
}

/// Weighted pick from `table` with a 0..1 roll.
fn pick_from(table: &[(Scene, u16)], roll: f32) -> Scene {
    let total: u32 = table.iter().map(|e| e.1 as u32).sum();
    let mut r = (roll * total as f32) as u32;
    for &(s, w) in table {
        if r < w as u32 {
            return s;
        }
        r -= w as u32;
    }
    table.last().map(|e| e.0).unwrap_or(Scene::Empty)
}

/// The hour band a window's own clock is in.
fn band(hour: f32) -> u8 {
    // The evening runs past midnight: 0..5 is "night".
    if (5.0..16.5).contains(&hour) {
        0 // day
    } else if (16.5..20.5).contains(&hour) {
        1 // evening
    } else if (20.5..23.0).contains(&hour) {
        2 // late
    } else {
        3 // night
    }
}

/// Which scene a window holds at `hour`. `h` is the window's own hash; the hour
/// is shifted by up to forty minutes either way per window, so the rooms of a
/// facade change one by one through the evening.
pub fn scene_for(h: u32, use_: Use, hour: f32) -> Scene {
    use Scene::*;
    let jitter = (unit(mix32(h ^ 0x51ED)) - 0.5) * 1.4;
    let hj = (hour + jitter).rem_euclid(24.0);
    let b = band(hj);
    // Bedtime: a home's room goes to the bedside lamp at its own hour between
    // 22:30 and 01:00, before the sim switches the light off.
    if use_ == Use::Home && b >= 2 {
        let bed = 22.5 + 2.5 * unit(mix32(h ^ 0xBED));
        let late = if hj < 5.0 { hj + 24.0 } else { hj };
        if late >= bed && unit(mix32(h ^ 0x1A3)) < 0.55 {
            return Lamp;
        }
    }
    // The roll changes when the band does (the same room does something else
    // later), but stays put inside a band.
    let roll = unit(mix32(h ^ (b as u32).wrapping_mul(0x9E37_79B9)));
    let table: &[(Scene, u16)] = match (use_, b) {
        (Use::Home, 0) => &[(Empty, 30), (Plants, 10), (Blinds, 12), (Curtains, 8), (Walker, 10), (Reading, 6), (Cat, 6), (Desk, 8), (Tv, 6), (Cooking, 4)],
        (Use::Home, 1) => &[
            (Empty, 14),
            (Cooking, 10),
            (Eating, 9),
            (Tv, 10),
            (Reading, 6),
            (Walker, 10),
            (Curtains, 8),
            (Blinds, 8),
            (Plants, 6),
            (Cat, 5),
            (Dog, 2),
            (Desk, 3),
            (AtGlass, 2),
            (Party, 1),
        ],
        (Use::Home, 2) => &[
            (Empty, 12),
            (Tv, 18),
            (Reading, 9),
            (Walker, 8),
            (Curtains, 14),
            (Blinds, 10),
            (Plants, 4),
            (Cat, 5),
            (Dog, 1),
            (Eating, 3),
            (Lamp, 6),
            (AtGlass, 1),
            (Party, 2),
            (Desk, 3),
        ],
        (Use::Home, _) => &[(Tv, 14), (Curtains, 24), (Blinds, 14), (Lamp, 22), (Empty, 10), (Reading, 6), (Walker, 3), (Cat, 4), (Party, 1), (Plants, 2)],
        (Use::Office, 0) | (Use::Office, 1) => &[(Desk, 34), (Meeting, 10), (Empty, 20), (Walker, 9), (Blinds, 13), (Plants, 7), (AtGlass, 2), (Cleaner, 2)],
        (Use::Office, _) => &[(Empty, 32), (Desk, 14), (Cleaner, 16), (Blinds, 20), (Plants, 9), (Meeting, 2), (Walker, 4)],
        (Use::Shop, 0) | (Use::Shop, 1) => &[(Shelves, 38), (Walker, 14), (Empty, 14), (Blinds, 14), (Plants, 8), (AtGlass, 4), (Diners, 8)],
        (Use::Shop, _) => &[(Blinds, 30), (Shelves, 28), (Empty, 24), (Cleaner, 12), (Plants, 6)],
        (Use::Eat, 3) => &[(Blinds, 30), (Empty, 26), (Cleaner, 20), (Diners, 14), (Party, 10)],
        (Use::Eat, _) => &[(Diners, 44), (Walker, 16), (Empty, 10), (Plants, 8), (Party, 12), (Blinds, 10)],
    };
    pick_from(table, roll)
}

/// Where a flat's walker is, as a frame for the window at screen x `sx`, `w`
/// pixels wide: 0 when they are not in it, else their x in the window + 4.
///
/// A flat is a few windows of one storey (`flat` is its id); its walker crosses
/// it one way, spends a while in a back room, and comes back, so the windows of
/// a flat show the same person in turn.
pub fn stroll(t: f64, flat: u32, sx: i32, w: i32, speed: f32, away: f32) -> u32 {
    let fh = mix32(flat ^ 0x5717);
    // A flat is 40..90 px of facade.
    let span = 40 + (fh % 51) as i32;
    let off = (mix32(fh) % span as u32) as i32;
    let x0 = sx - (sx - off).rem_euclid(span);
    let rel = (sx - x0) as f32;
    let reach = span as f32 + 6.0;
    let v = speed * (0.75 + 0.5 * unit(fh >> 3));
    let cross = reach / v;
    let pause = away * (0.6 + 0.8 * unit(fh >> 7));
    let cyc = 2.0 * (cross + pause);
    let ph = unit(mix32(fh ^ 0xA11)) as f64 * cyc as f64;
    let tt = ((t + ph) % cyc as f64) as f32;
    let p = if tt < cross {
        -3.0 + v * tt
    } else if tt < cross + pause {
        return 0;
    } else if tt < 2.0 * cross + pause {
        reach - 3.0 - v * (tt - cross - pause)
    } else {
        return 0;
    };
    let local = (p - rel).round() as i32;
    if local < -1 || local > w {
        return 0;
    }
    (local + 4) as u32
}

/// The look of one window right now. `h` is the window's hash, `flat` the id of
/// the flat it belongs to, `sx` its screen x and `w`/`hh` its glass size.
pub fn look(h: u32, use_: Use, hour: f32, t: f64, flat: u32, sx: i32, w: i32, hh: i32) -> Look {
    if w < 3 || hh < 4 {
        return 0;
    }
    let s = scene_for(h, use_, hour);
    let ph = unit(mix32(h ^ 0xF00D)) as f64 * 97.0;
    let tick = |period: f64| -> u32 { ((t + ph) / period).floor() as u32 };
    let roomy = w >= 4 && hh >= 6;
    // A scene too big for a small window falls back to the light alone.
    let s = match s {
        Scene::Cooking | Scene::Eating | Scene::Reading | Scene::Desk | Scene::Meeting | Scene::AtGlass | Scene::Shelves | Scene::Diners | Scene::Dog | Scene::Cat | Scene::Counter
            if !roomy =>
        {
            Scene::Empty
        }
        s => s,
    };
    // The flat's walker passes through the rooms with nobody else in view.
    let walker_here = |speed: f32, away: f32| stroll(t, flat, sx, w, speed, away);
    let occupied = unit(mix32(flat ^ 0x0CC)) < 0.6;
    let frame = match s {
        Scene::None => 0,
        Scene::Empty | Scene::Plants => {
            if occupied && roomy {
                walker_here(1.4, 16.0)
            } else {
                0
            }
        }
        Scene::Walker => walker_here(1.6, 8.0),
        Scene::Cleaner => walker_here(0.7, 24.0),
        Scene::Curtains | Scene::Blinds => {
            if occupied {
                walker_here(1.3, 18.0)
            } else {
                0
            }
        }
        Scene::Shelves => walker_here(1.1, 14.0),
        Scene::Cooking => tick(4.0) % 4,
        Scene::Eating => tick(4.0) % 4,
        Scene::Tv => mix32(h ^ tick(2.2)) % 4,
        Scene::Reading => tick(11.0) % 2,
        Scene::Desk => {
            // Mostly still: a lean now and then, the screen changing now and then.
            let k = tick(7.0);
            let lean = if mix32(h ^ k) % 3 == 0 { 1 } else { 0 };
            lean | ((mix32(h ^ (k / 2) ^ 0x5C) & 1) << 2)
        }
        Scene::Meeting => tick(7.0) % 4,
        Scene::Dog => {
            // Mostly there, now and then it wanders off.
            let k = tick(3.7);
            if mix32(h ^ k ^ 0xD06) % 5 == 0 { 0 } else { 1 + k % 3 }
        }
        Scene::Cat => {
            let k = tick(4.3);
            let r = mix32(h ^ (k / 3) ^ 0xCA7) % 6;
            if r == 0 { 0 } else { 1 + k % 3 }
        }
        Scene::Party => tick(1.8) % 8,
        Scene::Lamp => 0,
        Scene::AtGlass => tick(6.5) % 4,
        Scene::Diners => tick(4.0) % 4,
        // (Only `look_with` asks for a counter: it knows the customers.)
        Scene::Counter => 1 | ((tick(3.0) % 4) << 2),
    };
    pack(s, frame)
}

/// B252 stage C (D209): the look of a window with the sim's own company
/// behind it: `customers` inside a shop, cafe or hall (shown at the counter
/// while it is open: the day and evening bands) and `guests` at a home (a
/// third of the building's flats show company at the table, a party from
/// three). With nobody, the plain [`look`].
#[allow(clippy::too_many_arguments)]
pub fn look_with(h: u32, use_: Use, hour: f32, t: f64, flat: u32, sx: i32, w: i32, hh: i32, customers: u8, guests: u8) -> Look {
    let roomy = w >= 4 && hh >= 6;
    if roomy && customers > 0 && matches!(use_, Use::Shop | Use::Eat) && (7.0..21.5).contains(&hour) {
        // Most of a shop's front windows show the counter; one in four keeps
        // its shelves (a shop is not all counter).
        if mix32(h ^ 0xC0C0) % 4 != 0 {
            let ph = unit(mix32(h ^ 0xF00D)) as f64 * 97.0;
            let k = ((t + ph) / 3.0).floor() as u32;
            let n = customers.min(3) as u32;
            return pack(Scene::Counter, n | ((k % 4) << 2));
        }
    }
    if roomy && guests > 0 && use_ == Use::Home && unit(mix32(flat ^ 0x6E57)) < 0.34 && (8.0..23.5).contains(&hour) {
        let ph = unit(mix32(h ^ 0xF00D)) as f64 * 97.0;
        let k = ((t + ph) / 4.0).floor() as u32;
        return if guests >= 3 { pack(Scene::Party, k % 8) } else { pack(Scene::Eating, k % 4) };
    }
    look(h, use_, hour, t, flat, sx, w, hh)
}

/// Is `(x, y)` part of a person standing with their middle at column `cx`, head
/// top at row `top`, down to row `bottom`?
fn person(x: i32, y: i32, cx: i32, top: i32, bottom: i32, w: i32) -> bool {
    if y < top || y > bottom {
        return false;
    }
    let big = w >= 7;
    let hw = if big { 2 } else { 1 };
    let hx0 = cx - if big { 1 } else { 0 };
    if y < top + 2 {
        return x >= hx0 && x < hx0 + hw;
    }
    if big && y == top + 2 && bottom - top >= 7 {
        // the neck
        return x == cx || x == cx - 1;
    }
    let sw = hw + if big { 2 } else { 1 };
    let sx0 = cx - sw / 2;
    x >= sx0 && x < sx0 + sw
}

/// A seated person: head and shoulders only, from row `top` for `rows` rows.
fn seated(x: i32, y: i32, cx: i32, top: i32, rows: i32, w: i32) -> bool {
    person(x, y, cx, top, top + rows - 1, w)
}

fn rgb(r: u8, g: u8, b: u8) -> Color {
    palette::rgb(r, g, b)
}

/// One pixel of a lit window's room. `(x, y)` is from the glass's top left in a
/// `w` x `h` glass, `base` the window's light there and `hash` the window's own.
pub fn px(l: Look, x: i32, y: i32, w: i32, h: i32, base: Color, hash: u32) -> Color {
    let s = scene_of(l);
    if s == Scene::None || w < 1 || h < 1 {
        return base;
    }
    let f = frame_of(l) as i32;
    // B252 stage D (the supervisor's answer 1): a shop at the counter is lit
    // brighter than a home's room (the display light, warm white), so its
    // window stands out at dusk and the people at the counter read.
    let base = if s == Scene::Counter { palette::mix(base, rgb(0xFF, 0xF4, 0xDC), 0.35) } else { base };
    let fig = palette::shade(base, 0.34);
    let furn = palette::shade(base, 0.56);
    let back = palette::shade(base, 0.86);
    let fh = mix32(hash ^ 0x7E57);
    let left = fh & 1 == 0;
    let side = |k: i32| if left { k } else { w - 1 - k };
    let walker = |x: i32, y: i32, f: i32| f > 0 && person(x, y, f - 4, (h as f32 * 0.30).round() as i32, h - 1, w);
    match s {
        Scene::None => base,
        Scene::Empty | Scene::Walker => {
            if walker(x, y, f) {
                return fig;
            }
            room(x, y, w, h, base, back, furn, fh)
        }
        Scene::Plants => {
            if plant(x, y, w, h, fh) {
                return palette::mix(palette::shade(base, 0.30), rgb(0x2E, 0x5A, 0x2A), 0.55);
            }
            if walker(x, y, f) {
                return fig;
            }
            room(x, y, w, h, base, back, furn, fh)
        }
        Scene::Cleaner => {
            if walker(x, y, f) {
                return fig;
            }
            // the cart beside them
            let cart = f > 0 && y >= h - 3 && {
                let cx = f - 4 + if left { 2 } else { -3 };
                x >= cx && x < cx + 2
            };
            if cart {
                return furn;
            }
            room(x, y, w, h, base, back, furn, fh)
        }
        Scene::Cooking => {
            // Wall cupboards at the top, the counter low down, the cook between.
            if y <= 1 && x >= w / 4 && x < w - w / 4 && h >= 8 {
                return furn;
            }
            let counter = h - 3;
            if y == counter {
                return palette::shade(base, 0.48);
            }
            if y > counter {
                return palette::shade(base, 0.62);
            }
            let pos = [w * 3 / 10, w / 2, w * 7 / 10, w / 2][f as usize & 3];
            if person(x, y, pos.max(1), (h as f32 * 0.32).round() as i32, counter - 1, w) {
                return fig;
            }
            back
        }
        Scene::Eating | Scene::Diners => {
            // A table with somebody at each end; one of them leans in to eat.
            let table = (h as f32 * 0.70).round() as i32;
            if y == table && x >= 1 && x < w - 1 {
                return furn;
            }
            if y > table && (x == 1 || x == w - 2) {
                return palette::shade(base, 0.62);
            }
            let top = (h as f32 * 0.42).round() as i32;
            let rows = table - top;
            let la = if f & 1 == 1 { 1 } else { 0 };
            let lb = if f & 2 == 2 { 1 } else { 0 };
            if seated(x, y, 0, top + la, rows - la, 4) || seated(x, y, w - 1, top + lb, rows - lb, 4) {
                return fig;
            }
            // A pendant over the table.
            if x == w / 2 && y <= (h as f32 * 0.22) as i32 {
                return if y == (h as f32 * 0.22) as i32 { palette::shade(base, 1.12) } else { furn };
            }
            if s == Scene::Diners && w >= 8 && x == w / 2 && y > table {
                return furn;
            }
            base
        }
        Scene::Tv => {
            // The room in the TV's light: dim, cool, flickering a step at a time.
            let k = [0.10, 0.18, 0.26, 0.14][f as usize & 3];
            let lvl = [0.66, 0.76, 0.88, 0.72][f as usize & 3];
            let c = palette::mix(palette::shade(base, lvl), rgb(0x86, 0xAE, 0xDA), k);
            let sofa = (h as f32 * 0.76).round() as i32;
            if h >= 6 && y >= sofa {
                return palette::shade(c, 0.50);
            }
            // The back of a head over the sofa, in half of them.
            if w >= 4 && h >= 7 && fh & 6 != 0 {
                let cx = side(w / 3);
                if seated(x, y, cx, sofa - 3, 3, w) {
                    return palette::shade(c, 0.36);
                }
            }
            c
        }
        Scene::Reading => {
            // A floor lamp in one corner, the reader in an armchair in the other.
            let chair_top = (h as f32 * 0.58).round() as i32;
            let cx = side(w / 4);
            let lx = side(w - 2);
            if x == lx && y >= 2 {
                return if y <= 3 { palette::shade(base, 1.18) } else { furn };
            }
            if x == lx && y < 2 {
                return palette::shade(base, 1.10);
            }
            if seated(x, y, cx, chair_top - 3 + f, 3, w) {
                return fig;
            }
            if y >= chair_top && (x - cx).abs() <= 1 + (w >= 7) as i32 {
                return palette::shade(base, 0.50);
            }
            base
        }
        Scene::Desk => {
            let desk = (h as f32 * 0.68).round() as i32;
            if y == desk && x >= 0 && x < w - 1 {
                return furn;
            }
            if y > desk && (x == 1 || x == w - 2) {
                return palette::shade(base, 0.62);
            }
            // The screen: a cool light on the desk; the worker in front of it.
            let mx = side(w - 2);
            let bright = f & 4 == 4;
            if (x == mx || (w >= 7 && x == side(w - 3))) && y >= desk - 2 && y < desk {
                return palette::mix(rgb(0xA8, 0xC8, 0xE8), base, if bright { 0.15 } else { 0.35 });
            }
            let lean = [0, 1, 0][f as usize % 3];
            let cx = side(w / 3 + lean);
            if seated(x, y, cx, desk - 4, 4, w) {
                return fig;
            }
            back
        }
        Scene::Meeting => {
            let table = (h as f32 * 0.72).round() as i32;
            if y == table {
                return furn;
            }
            if y > table {
                return palette::shade(base, 0.70);
            }
            // A screen on the back wall, the speaker moving in front of it, the
            // others seated along the table.
            if w >= 7 && y >= 1 && y <= 3 && x >= 1 && x <= 3 {
                return palette::mix(rgb(0xA8, 0xC8, 0xE8), base, 0.4);
            }
            let sp = [w / 3, w / 2, (w * 2) / 3, w / 2][f as usize & 3];
            if person(x, y, sp, (h as f32 * 0.24).round() as i32, table - 1, w) {
                return fig;
            }
            if seated(x, y, 0, table - 3, 3, 4) || seated(x, y, w - 1, table - 3, 3, 4) {
                return palette::shade(base, 0.40);
            }
            back
        }
        Scene::Dog => {
            // A dog with its chin on the sill, looking out.
            if f > 0 {
                let cx = side(w / 3) + (f - 2).signum() * (w >= 7) as i32;
                let b0 = h - 2;
                if y >= b0 && (x - cx).abs() <= 1 {
                    return fig;
                }
                if y == b0 - 1 && (x == cx || x == cx + if left { 1 } else { -1 }) {
                    return fig;
                }
                if y == b0 - 2 && x == cx - if left { 1 } else { -1 } {
                    return fig; // an ear
                }
            }
            room(x, y, w, h, base, back, furn, fh)
        }
        Scene::Cat => {
            // A cat on the sill: body, head with ears, a tail that moves.
            if f > 0 {
                let cx = side(w / 3);
                let dir = if left { 1 } else { -1 };
                let by = h - 1;
                if y == by && (x == cx || x == cx + dir) {
                    return fig;
                }
                if y == by - 1 && x == cx {
                    return fig;
                }
                if h >= 7 && y == by - 2 && (x == cx || (w >= 6 && x == cx - dir)) {
                    return fig; // ears
                }
                let tx = cx + 2 * dir;
                let tail = match f {
                    1 => y == by && x == tx,
                    2 => y == by - 1 && x == tx,
                    _ => y == by - 2 && x == tx && h >= 7,
                };
                if tail {
                    return fig;
                }
            }
            room(x, y, w, h, base, back, furn, fh)
        }
        Scene::Party => {
            // Coloured light turning, string lights along the top, a few heads.
            const TINT: [(u8, u8, u8); 4] = [(0xE0, 0x70, 0xB0), (0x70, 0xC8, 0xC0), (0xF0, 0xB0, 0x50), (0x90, 0xD0, 0x70)];
            let (r, g, b) = TINT[(f as usize / 2) & 3];
            let c = palette::mix(base, rgb(r, g, b), 0.26);
            if y == 0 && h >= 6 {
                return if (x + f) % 2 == 0 { palette::shade(rgb(0xFF, 0xD8, 0x90), 0.95) } else { palette::shade(c, 0.7) };
            }
            if w >= 4 && h >= 6 {
                let top = (h as f32 * 0.45).round() as i32;
                let mut k = 0;
                let mut cx = if left { 0 } else { 1 };
                while cx < w {
                    let bob = ((k + f) % 2 == 0) as i32;
                    if person(x, y, cx, top + bob, h - 1, 4) {
                        return palette::shade(c, 0.36);
                    }
                    cx += 3;
                    k += 1;
                }
            }
            c
        }
        Scene::Curtains => {
            const CURT: [(u8, u8, u8); 5] = [(0xC8, 0x5A, 0x48), (0xE6, 0xDA, 0xBE), (0x6E, 0x8C, 0xB8), (0x8A, 0xA4, 0x6E), (0xB8, 0x8A, 0x5A)];
            let (r, g, b) = CURT[(fh >> 3) as usize % CURT.len()];
            let cc = palette::shade(palette::mix(base, rgb(r, g, b), 0.50), 0.84);
            // Drawn shut with a chink of light, or half open.
            let gap = if fh & 0x40 != 0 { 1.max(w / 6) } else { 1.max(w / 3) };
            let l_end = (w - gap) / 2;
            let in_curtain = x < l_end || x >= l_end + gap;
            if in_curtain {
                let fold = (x % 2 == 1) && w >= 5;
                let c = if fold { palette::shade(cc, 0.90) } else { cc };
                // Somebody walking about behind it: a soft shadow on the cloth.
                if walker(x, y, f) || (f > 0 && walker(x - 1, y, f)) {
                    return palette::shade(c, 0.74);
                }
                return c;
            }
            if walker(x, y, f) {
                return fig;
            }
            base
        }
        Scene::Blinds => {
            // Half down: slats over the top, the room under them.
            let down = (h as f32 * (0.40 + 0.25 * unit(fh >> 9))).round() as i32;
            if y < down {
                let slat = if y % 2 == 0 { 0.58 } else { 0.80 };
                return palette::shade(palette::mix(base, rgb(0xD8, 0xD0, 0xC0), 0.30), slat);
            }
            if walker(x, y, f) {
                return fig;
            }
            if y >= h - 2 && h >= 7 {
                return furn;
            }
            base
        }
        Scene::Lamp => {
            // Bedtime: the big light off, a bedside lamp on low in a corner.
            let dim = palette::shade(base, 0.46);
            let lx = side(1);
            let ly = h - 3;
            let d = (x - lx).abs() + (y - ly).abs();
            if d == 0 {
                return palette::shade(base, 1.05);
            }
            if d <= 2 {
                return palette::mix(dim, base, 0.55);
            }
            if y >= h - 2 && h >= 6 {
                return palette::shade(dim, 0.70);
            }
            dim
        }
        Scene::AtGlass => {
            // Someone standing at the glass, looking out, shifting their weight.
            let cx = w / 2 + [0, 1, 0, -1][f as usize & 3] * (w >= 6) as i32;
            if person(x, y, cx, (h as f32 * 0.24).round() as i32, h - 1, w.max(7)) {
                return palette::shade(base, 0.30);
            }
            base
        }
        Scene::Counter => {
            // Goods on a shelf high on the back wall, the counter across the
            // lower third, the keeper behind it and the customers before it
            // (darker: nearer the glass), shifting their weight now and then.
            let n = (f & 3).max(1);
            let k = (f >> 2) & 3;
            let counter = (h as f32 * 0.66).round() as i32;
            if y == 1 && h >= 7 && x >= 1 && x < w - 1 {
                return if mix32(fh ^ x as u32) % 3 == 0 { palette::mix(back, rgb(0xC0, 0x50, 0x48), 0.35) } else { furn };
            }
            let keeper = side(w - 2).clamp(1, w - 2);
            // (B252 stage D: the people one shade lighter than a room's
            // figures, 0.56 and 0.46 against 0.44 and 0.34, so they read
            // against the brighter shop.)
            if y < counter && person(x, y, keeper, (h as f32 * 0.28).round() as i32, counter - 1, w) {
                return palette::shade(base, 0.56);
            }
            if y == counter && x >= 1 && x < w - 1 {
                return palette::shade(base, 0.40);
            }
            if y > counter && x >= 1 && x < w - 1 && ((x - keeper).abs() <= 2 || w < 7) {
                return palette::shade(base, 0.58);
            }
            // The customers, from the counter's front edge outwards.
            for c in 0..n {
                let step = (w / 4).max(2);
                let cx = side(1 + c * step + if k == c as i32 { 1 } else { 0 }).clamp(0, w - 1);
                if (cx - keeper).abs() < 2 {
                    continue;
                }
                if person(x, y, cx, (h as f32 * 0.34).round() as i32 + (c & 1), h - 1, w) {
                    return palette::shade(base, 0.46);
                }
            }
            back
        }
        Scene::Shelves => {
            if walker(x, y, f) {
                return fig;
            }
            // Shelves of goods along the back wall.
            let pitch = 3.max(h / 3);
            let rel = y % pitch;
            if rel == pitch - 1 {
                return furn;
            }
            if rel == pitch - 2 {
                const GOODS: [(u8, u8, u8); 5] = [(0xC0, 0x50, 0x48), (0x50, 0x78, 0xB0), (0x68, 0xA0, 0x58), (0xE0, 0xC0, 0x50), (0xE8, 0xE0, 0xD0)];
                let k = mix32(fh ^ (x as u32) ^ ((y as u32) << 8)) % 7;
                if (k as usize) < GOODS.len() {
                    let (r, g, b) = GOODS[k as usize];
                    return palette::mix(palette::shade(base, 0.70), rgb(r, g, b), 0.40);
                }
            }
            base
        }
    }
}

/// An empty lit room: a back wall, a floor, something on the wall, now and then a
/// sofa or a table, all in the window's own light.
fn room(x: i32, y: i32, w: i32, h: i32, base: Color, back: Color, furn: Color, fh: u32) -> Color {
    if h < 6 || w < 4 {
        return base;
    }
    let floor = h - 2;
    if y >= floor {
        return palette::shade(base, 0.72);
    }
    match (fh >> 12) % 4 {
        0 => {
            // a picture on the wall
            let px0 = 1 + ((fh >> 16) % (w as u32 - 2).max(1)) as i32;
            if y >= h / 4 && y < h / 4 + 2 && (x == px0 || (w >= 7 && x == px0 + 1)) {
                return furn;
            }
            back
        }
        1 => {
            // a low sofa
            if y >= floor - 2 && x >= 1 && x < w - 1 {
                return palette::shade(base, 0.60);
            }
            base
        }
        2 => {
            // a ceiling light
            if x == w / 2 && y == 0 {
                return palette::shade(base, 1.12);
            }
            base
        }
        _ => {
            // a table and two chairs
            let t = floor - 3;
            if y == t && x >= 1 && x < w - 1 {
                return furn;
            }
            if y > t && (x == 1 || x == w - 2) {
                return palette::shade(base, 0.62);
            }
            base
        }
    }
}

/// A potted plant on the sill, at one side, and sometimes a trailing one.
fn plant(x: i32, y: i32, w: i32, h: i32, fh: u32) -> bool {
    let left = (fh >> 1) & 1 == 0;
    let u = if left { x } else { w - 1 - x };
    let top = h - 1 - (h / 3).max(2);
    if y >= top && y < h && u <= 1 + (y - top) % 2 {
        return true;
    }
    if fh & 0x200 != 0 && h >= 8 {
        let v = w - 1 - u;
        return y < h / 3 && v == (y % 2);
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn many(use_: Use, hour: f32) -> Vec<Scene> {
        (0..4000u32).map(|i| scene_for(mix32(i.wrapping_mul(0x9E37_79B1)), use_, hour)).collect()
    }

    #[test]
    fn customers_inside_show_at_the_counter_and_none_without() {
        // B252 stage C: a shop with customers inside (by the sim's plans) shows
        // most of its windows as the counter with that many in front of it; a
        // shop with nobody inside never does.
        let base = palette::rgb(0xF0, 0xD8, 0xA0);
        let mut counters = 0;
        for i in 0..400u32 {
            let h = mix32(i.wrapping_mul(0x9E37_79B1));
            let none = look_with(h, Use::Shop, 17.0, 3.0, 7, 0, 10, 12, 0, 0);
            assert_ne!(scene_of(none), Scene::Counter);
            let l = look_with(h, Use::Shop, 17.0, 3.0, 7, 0, 10, 12, 2, 0);
            if scene_of(l) == Scene::Counter {
                counters += 1;
                assert_eq!(frame_of(l) & 3, 2, "two customers");
                // Someone is drawn: some pixels are the customers' shade (B252
                // stage D: 0.46 of the shop's brighter display light).
                let lit = palette::mix(base, rgb(0xFF, 0xF4, 0xDC), 0.35);
                let dark = (0..10).flat_map(|x| (0..12).map(move |y| (x, y))).filter(|&(x, y)| px(l, x, y, 10, 12, base, h) == palette::shade(lit, 0.46)).count();
                assert!(dark >= 10, "a counter with nobody drawn ({dark} px)");
            }
        }
        assert!(counters > 250 && counters < 360, "{counters} of 400 windows at the counter");
        // A home with a guest: a third of its flats show company at the table.
        let eat = (0..300u32).filter(|&f| scene_of(look_with(f, Use::Home, 19.0, 3.0, mix32(f), 0, 10, 12, 0, 1)) == Scene::Eating).count();
        assert!(eat > 60 && eat < 160, "{eat} of 300 flats at the table with a guest");
    }

    #[test]
    fn homes_hold_many_scenes_and_mostly_nobody_at_the_glass() {
        for hour in [18.0, 21.0, 23.5] {
            let s = many(Use::Home, hour);
            let kinds: std::collections::HashSet<u8> = s.iter().map(|&k| k as u8).collect();
            assert!(kinds.len() >= 8, "{hour}: {} kinds", kinds.len());
            let glass = s.iter().filter(|&&k| k == Scene::AtGlass).count();
            assert!(glass * 100 / s.len() <= 3, "{hour}: {glass} at the glass");
        }
    }

    #[test]
    fn bedtime_brings_the_lamps_and_curtains() {
        let eve = many(Use::Home, 18.0).iter().filter(|&&k| k == Scene::Lamp).count();
        let late = many(Use::Home, 0.5).iter().filter(|&&k| k == Scene::Lamp).count();
        assert!(eve < 40 && late > 1000, "lamps {eve} at 18:00, {late} at 00:30");
    }

    #[test]
    fn offices_work_in_the_evening_and_are_cleaned_at_night() {
        let desk = many(Use::Office, 18.0).iter().filter(|&&k| k == Scene::Desk).count();
        let clean = many(Use::Office, 23.5).iter().filter(|&&k| k == Scene::Cleaner).count();
        assert!(desk > 1000 && clean > 300, "desk {desk}, cleaners {clean}");
    }

    #[test]
    fn a_facade_does_not_change_all_at_once() {
        // Between 20:00 and 21:00 some of the rooms change, never all of them.
        let a = many(Use::Home, 20.0);
        let b = many(Use::Home, 21.0);
        let changed = a.iter().zip(&b).filter(|(x, y)| x != y).count();
        assert!(changed > 200 && changed < 3000, "{changed} of 4000 changed");
    }

    #[test]
    fn rooms_move_out_of_step() {
        // Over a minute the TVs flicker at different moments.
        let mut first_change = std::collections::HashSet::new();
        for i in 0..200u32 {
            let h = mix32(i ^ 0xABC);
            let l0 = look(h, Use::Home, 21.0, 0.0, 1, 0, 8, 12);
            if scene_of(l0) != Scene::Tv {
                continue;
            }
            for k in 1..120 {
                if look(h, Use::Home, 21.0, k as f64 * 0.5, 1, 0, 8, 12) != l0 {
                    first_change.insert(k);
                    break;
                }
            }
        }
        assert!(first_change.len() >= 3, "{first_change:?}");
    }

    #[test]
    fn a_walker_crosses_the_windows_of_a_flat_in_turn() {
        // Two neighbouring windows of one flat see the walker at different times.
        let (mut seen_a, mut seen_b) = (Vec::new(), Vec::new());
        for k in 0..600 {
            let t = k as f64 * 0.5;
            if stroll(t, 77, 100, 8, 2.6, 6.0) > 0 {
                seen_a.push(k);
            }
            if stroll(t, 77, 112, 8, 2.6, 6.0) > 0 {
                seen_b.push(k);
            }
        }
        assert!(!seen_a.is_empty() && !seen_b.is_empty());
        assert!(seen_a != seen_b);
        // and nobody is there most of the time
        assert!(seen_a.len() < 300, "{}", seen_a.len());
    }

    #[test]
    fn scenes_are_darker_shapes_in_the_light() {
        // D198: no scene pixel is far brighter than the window's own light.
        let base = palette::rgb(0xF0, 0xC0, 0x70);
        let lum = |c: Color| palette::r(c) as u32 + palette::g(c) as u32 + palette::b(c) as u32;
        for s in 1..20u16 {
            for f in 0..8u16 {
                let l = (s << 11) | f;
                for y in 0..12 {
                    for x in 0..8 {
                        let c = px(l, x, y, 8, 12, base, 0x1234 + s as u32);
                        assert!(lum(c) <= lum(base) * 125 / 100, "scene {s} frame {f} at {x},{y}");
                    }
                }
            }
        }
    }

    #[test]
    fn small_windows_keep_their_light() {
        assert_eq!(look(5, Use::Home, 21.0, 0.0, 1, 0, 2, 3), 0);
    }
}
