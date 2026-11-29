//! B214: original pixel sprites for the named species, built from each table
//! row's real size and colours (no field-guide art is copied: every sprite is
//! a few rectangles drawn from the row's length, wingspan and colour).
//!
//! Size: the product view draws a 1.75 m person 18 px tall (`PX_PER_M`
//! ≈ 10.3 px/m vertically, `PX_PER_M_EDGE` ≈ 9.1 px/m along a tile edge).
//! A wingspan is measured across the screen, a body length along it; D183
//! asks for birds one pixel bigger than true so a sparrow is still a mark.
//!
//! Built once in `Wildlife::new` (63-odd rows × a handful of tiny sprites);
//! `draw` only looks them up.

use crate::species_data::{Row, ROWS};
use render::framebuffer::Sprite;
use render::palette::{rgb, Color};
use render::worldscale::{PX_PER_M, PX_PER_M_EDGE};

/// Everything drawn for one row.
pub struct RowArt {
    /// Wings up, level, down (a flyer seen from the iso camera: wings across).
    pub fly: [Sprite; 3],
    /// Standing or perched, side on, facing right; second frame = head down
    /// (pecking / dabbling) or a blink for an owl.
    pub sit: [Sprite; 2],
    /// Swimming on the water line (waterfowl; a copy of `sit` for the rest).
    pub swim: [Sprite; 2],
}

/// The sprite set for every row of `ROWS`, in table order.
pub fn build_all() -> Vec<RowArt> {
    ROWS.iter().map(build).collect()
}

/// Wingspan across the screen in px, with the D183 +1.
pub fn span_px(r: &Row) -> i32 {
    ((r.wingspan_m * PX_PER_M_EDGE).round() as i32 + 1).max(3)
}

/// Body length in px, with the D183 +1.
pub fn length_px(r: &Row) -> i32 {
    ((r.length_m * PX_PER_M).round() as i32 + 1).max(2)
}

fn c3(c: [u8; 3]) -> Color {
    rgb(c[0], c[1], c[2])
}

fn shade(c: [u8; 3], k: f32) -> [u8; 3] {
    let f = |v: u8| ((v as f32 * k).round().clamp(0.0, 255.0)) as u8;
    [f(c[0]), f(c[1]), f(c[2])]
}

fn lum(c: [u8; 3]) -> f32 {
    0.299 * c[0] as f32 + 0.587 * c[1] as f32 + 0.114 * c[2] as f32
}

/// Body, wing, head and wingtip colours for a row. The defaults derive from the
/// row's one colour; a handful of species whose pattern *is* the field mark get
/// their second colours from the same guides the row cites.
fn palette(r: &Row) -> ([u8; 3], [u8; 3], [u8; 3], [u8; 3]) {
    let body = r.colour;
    let (mut wing, mut head, mut tip) = if lum(body) > 200.0 {
        // White birds: grey mantle, black tips (gulls, terns, ibis).
        ([165, 172, 182], body, [30, 30, 34])
    } else {
        (shade(body, 0.8), shade(body, 0.7), shade(body, 0.65))
    };
    match r.sci {
        // Lorikeet: green wings, blue head, red-orange breast.
        "Trichoglossus moluccanus" => return ([230, 90, 40], [40, 160, 70], [50, 70, 190], [40, 140, 60]),
        // Cardinal: all red with a dark face.
        "Cardinalis cardinalis" => return ([190, 35, 40], [160, 30, 35], [60, 20, 20], [150, 25, 30]),
        // Blue jay: blue above, white below.
        "Cyanocitta cristata" => return ([220, 225, 230], [70, 115, 190], [70, 115, 190], [30, 40, 70]),
        // Magpies: black and white.
        "Pica pica" | "Gymnorhina tibicen" => return ([235, 235, 235], [20, 20, 28], [20, 20, 28], [20, 20, 28]),
        // Cockatoo: white with a yellow crest, white wings.
        "Cacatua galerita" => return ([245, 245, 235], [235, 235, 225], [240, 210, 60], [225, 225, 215]),
        // Ibis: white, black head and tips.
        "Threskiornis molucca" => return ([240, 240, 240], [235, 235, 235], [25, 25, 28], [25, 25, 28]),
        // Kingfisher: blue above, orange below.
        "Alcedo atthis" => return ([220, 120, 50], [40, 140, 190], [40, 140, 190], [30, 110, 160]),
        // Robins: orange breast on brown.
        "Erithacus rubecula" => return ([200, 100, 50], [120, 95, 70], [200, 100, 50], [110, 85, 65]),
        "Turdus migratorius" => return ([180, 85, 45], [80, 75, 72], [40, 38, 38], [70, 66, 64]),
        // Great tit: yellow below, black head, green back.
        "Parus major" => return ([220, 200, 60], [100, 120, 80], [20, 20, 25], [80, 90, 100]),
        // Oystercatcher: black above, white below, orange bill (head mark).
        "Haematopus ostralegus" => return ([235, 235, 235], [20, 20, 25], [225, 110, 40], [20, 20, 25]),
        // Mallard drake: grey body, green head.
        "Anas platyrhynchos" => return ([150, 145, 135], [120, 100, 80], [40, 110, 60], [80, 70, 60]),
        // Canada goose: brown body, black neck and head.
        "Branta canadensis" => return ([125, 108, 92], [100, 88, 76], [20, 20, 22], [70, 60, 52]),
        // Mute swan: white with an orange bill.
        "Cygnus olor" => return ([245, 245, 245], [235, 235, 235], [225, 120, 40], [230, 230, 230]),
        // Black swan: black with a red bill and white flight feathers.
        "Cygnus atratus" => return ([30, 30, 34], [30, 30, 34], [200, 50, 50], [235, 235, 235]),
        // Frigatebird: black, long angled wings.
        "Fregata magnificens" => return ([25, 25, 30], [20, 20, 25], [25, 25, 30], [15, 15, 18]),
        // Arctic tern: white, grey above, black cap, red bill.
        "Sterna paradisaea" => return ([240, 240, 245], [195, 200, 210], [20, 20, 25], [40, 40, 45]),
        // Black-headed gull (winter: a dark ear spot; summer: brown hood).
        "Chroicocephalus ridibundus" => return ([235, 235, 240], [175, 182, 192], [90, 70, 60], [25, 25, 30]),
        // Kelp gull: very dark mantle.
        "Larus dominicanus" => return ([240, 240, 242], [40, 40, 48], [240, 240, 242], [20, 20, 24]),
        // Red kite: rufous, pale head, dark tips.
        "Milvus milvus" => return ([160, 85, 50], [150, 80, 50], [200, 195, 190], [30, 30, 30]),
        _ => {}
    }
    if r.sci.starts_with("Hirundo") || r.sci.starts_with("Delichon") {
        // Swallows and martins: dark blue above, pale below.
        wing = [30, 45, 85];
        head = [30, 45, 85];
        tip = [20, 30, 60];
        return ([225, 215, 200], wing, head, tip);
    }
    (body, wing, head, tip)
}

/// A flying bird seen from the iso camera: wings across the screen, body in
/// the middle. `phase` 0 = wings up, 1 = level, 2 = down.
fn fly(r: &Row, phase: i32) -> Sprite {
    let (body, wing, head, tip) = palette(r);
    let w = span_px(r);
    let l = length_px(r);
    // The wing's rise at the tips: about a fifth of the half-span.
    let half = w / 2;
    let rise = (half as f32 * 0.35).round().max(1.0) as i32;
    let bh = if l >= 6 { 2 } else { 1 }; // body thickness
    let h = rise * 2 + bh + 1;
    let mut s = Sprite::new(w as usize, h as usize);
    let cy = rise; // body top row
    let bw = (l / 3).clamp(1, (w - 2).max(1));
    let bx0 = half - bw / 2;
    // Wings: a line from the body to each tip; the tip row depends on phase.
    // Frigatebirds and kites hold an angled (crooked) wing: the bend is a row up.
    let crooked = matches!(r.sci, "Fregata magnificens" | "Milvus milvus" | "Sterna paradisaea");
    for side in [-1i32, 1] {
        for k in 1..=half {
            let x = half + side * k;
            if x < 0 || x >= w {
                continue;
            }
            let t = k as f32 / half.max(1) as f32;
            let dy = match phase {
                0 => -(t * rise as f32).round() as i32,
                2 => (t * rise as f32).round() as i32,
                _ => {
                    if crooked {
                        if t < 0.55 { -(t * 2.0 * 0.6).round() as i32 } else { ((t - 0.55) * 2.0).round() as i32 }
                    } else {
                        0
                    }
                }
            };
            let y = cy + dy;
            let col = if t > 0.78 { tip } else { wing };
            if y >= 0 && y < h {
                s.set(x as usize, y as usize, c3(col));
                // Broad wings (geese, swans, raptors): a second row of feathers.
                if w >= 13 && t < 0.7 && y + 1 < h {
                    s.set(x as usize, (y + 1) as usize, c3(shade(col, 0.85)));
                }
            }
        }
    }
    // Body (drawn over the wing roots), the head one px forward (right).
    for dy in 0..bh {
        for x in bx0..bx0 + bw {
            if x >= 0 && x < w {
                s.set(x as usize, (cy + dy) as usize, c3(body));
            }
        }
    }
    let hx = (bx0 + bw).min(w - 1);
    s.set(hx as usize, cy as usize, c3(head));
    s
}

/// Side-on standing/perched bird or mammal, facing right. `down` = head lowered.
fn sit(r: &Row, down: bool) -> Sprite {
    let (body, wing, head, _tip) = palette(r);
    let l = length_px(r);
    let mammal = r.wingspan_m == 0.0;
    let owl = matches!(r.hours, crate::species_data::Hours::Night) && !mammal;
    if owl {
        // Upright: as tall as long, half as wide.
        let h = l.max(4);
        let w = (l / 2).max(3);
        let mut s = Sprite::new(w as usize, h as usize);
        for y in 0..h {
            for x in 0..w {
                let edge = (y == 0 && (x == 0 || x == w - 1)) || (y == h - 1 && (x == 0 || x == w - 1));
                if !edge {
                    s.set(x as usize, y as usize, c3(if x == 0 { wing } else { body }));
                }
            }
        }
        if !down && w >= 3 && h >= 4 {
            let eye = rgb(0x10, 0x10, 0x10);
            s.set(1, 1, eye);
            if w >= 4 {
                s.set((w - 2) as usize, 1, eye);
            }
        }
        return s;
    }
    let bh = ((l as f32) * if mammal { 0.4 } else { 0.32 }).round().max(1.0) as i32;
    let legs = if mammal { (bh / 2).max(1) } else { 1 };
    let w = l;
    let h = bh + legs + 1; // +1 for the head row
    let mut s = Sprite::new(w.max(2) as usize, h as usize);
    // Body
    for y in 1..1 + bh {
        for x in 0..w {
            let tail = x == 0 && y == 1 && !mammal; // the tail sits a row low
            if !tail {
                s.set(x as usize, y as usize, c3(if y == 1 && !mammal { wing } else { body }));
            }
        }
    }
    // Head at the front: up on the top row, or down in front of the body.
    let hx = (w - 1).max(0);
    if down {
        s.set(hx as usize, (bh).min(h - 1) as usize, c3(head));
    } else {
        s.set(hx as usize, 0, c3(head));
        if w >= 6 {
            s.set((hx - 1) as usize, 0, c3(head));
        }
    }
    // Legs
    let leg = c3(shade(body, 0.5));
    for y in 1 + bh..h {
        if mammal {
            s.set(1.min(w - 1) as usize, y as usize, leg);
            s.set((w - 2).max(0) as usize, y as usize, leg);
        } else {
            s.set((w / 2) as usize, y as usize, leg);
        }
    }
    s
}

/// Waterfowl on the water: no legs, a low body, swans and geese carry a neck.
fn swim(r: &Row, down: bool) -> Sprite {
    let (body, wing, head, _tip) = palette(r);
    let l = length_px(r);
    let neck = r.sci.starts_with("Cygnus") || r.sci.starts_with("Branta") || r.sci.starts_with("Anser");
    let bh = ((l as f32) * 0.28).round().max(2.0) as i32;
    let nh = if neck { ((l as f32) * 0.35).round().max(2.0) as i32 } else { 1 };
    let w = l.max(3);
    let h = bh + nh;
    let mut s = Sprite::new(w as usize, h as usize);
    for y in nh..h {
        for x in 0..w {
            let round = (y == nh && (x == 0 || x == w - 1)) || (y == h - 1 && x == w - 1);
            if !round {
                s.set(x as usize, y as usize, c3(if y == nh { wing } else { body }));
            }
        }
    }
    let nx = w - 2;
    if down {
        // Dabbling: the head goes under, the tail tips up.
        s.set(0, (nh - 1).max(0) as usize, c3(wing));
    } else {
        // Geese carry a dark neck; a swan's neck is its body colour and the
        // `head` colour is its bill, on the tip only.
        let goose = r.sci.starts_with("Branta") || r.sci.starts_with("Anser");
        for y in 0..nh {
            let c = if !neck || goose { head } else { body };
            s.set(nx.max(0) as usize, y as usize, c3(c));
        }
        if neck {
            s.set((nx + 1).min(w - 1) as usize, 0, c3(head));
        }
    }
    // A pale wake pixel at the water line.
    s.set((w - 1) as usize, (h - 1) as usize, rgb(0xc4, 0xe2, 0xf2));
    s
}

fn build(r: &Row) -> RowArt {
    RowArt {
        fly: [fly(r, 0), fly(r, 1), fly(r, 2)],
        sit: [sit(r, false), sit(r, true)],
        swim: [swim(r, false), swim(r, true)],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_follow_the_table() {
        let by = |n: &str| ROWS.iter().find(|r| r.common == n).unwrap();
        // A herring gull (1.40 m span) is about 14 px across; a robin is 3.
        let g = span_px(by("European herring gull"));
        assert!((13..=15).contains(&g), "{g}");
        assert!(span_px(by("European robin")) <= 4);
        // A goose is bigger than a starling, a swan bigger than a mallard.
        assert!(span_px(by("Canada goose")) > 3 * span_px(by("European starling")) / 2);
        assert!(length_px(by("Mute swan")) > length_px(by("Mallard")));
        for a in build_all() {
            for s in a.fly.iter().chain(a.sit.iter()).chain(a.swim.iter()) {
                assert!(s.w > 0 && s.h > 0);
                assert!(s.px.iter().any(|&c| c >> 24 != 0), "every sprite paints something");
            }
        }
    }
}
