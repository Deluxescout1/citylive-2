//! B103/D97: the people's pixel art at a size you can see.
//!
//! A grown-up is 18 px tall (a child 12), the height of a car sprite, with a
//! 1 px dark outline all round and a little shadow under the feet, so a figure
//! reads against paving, grass and snow at 7040x1440 and on a phone. Every pose
//! and every prop is drawn here at that scale; `people.rs` keeps the sprite
//! tables, the draw loop and the vehicles that ride along (van, hearse, stall).
//!
//! Drawing happens on a [`Canvas`] (an optional colour per cell) so the outline
//! can be derived from the shape instead of being hand-placed per pose: paint
//! the figure, then `finish` adds the outline and the ground shadow, trims the
//! empty margin and anchors the sprite on the feet.

use crate::framebuffer::Sprite;
use crate::palette::{self, Color};
use crate::people::{
    PROP_BAG, PROP_BALL, PROP_BARROW, PROP_BIN, PROP_BOX,
    PROP_CONFETTI, PROP_DOG, PROP_NONE, PROP_STROLLER,
};

/// Canvas size. A standing adult fills rows `FEET - 17 ..= FEET`; a band's tall
/// hat, a raised tool and an umbrella use the rows above that.
pub const CANVAS_W: usize = 27;
pub const CANVAS_H: usize = 30;
/// The column a figure is centred on, and the row its feet stand on.
pub const CX: i32 = 13;
pub const FEET: i32 = 25;
/// Standing height in pixels (the figure itself, without outline or shadow).
pub const ADULT_PX: i32 = 18;
pub const CHILD_PX: i32 = 12;

/// The outline: a warm near-black, mixed into whatever it borders so a red coat
/// has a dark red edge and a face a dark brown one, not a uniform black cut-out.
const INK: Color = palette::rgb(0x1c, 0x16, 0x1a);
const SHADOW: Color = palette::rgb(0x2a, 0x2a, 0x2c);
const SHOE: Color = palette::rgb(0x2a, 0x24, 0x24);

pub struct Canvas {
    px: Vec<Option<Color>>,
    mirror: bool,
}

impl Canvas {
    pub fn new(mirror: bool) -> Self {
        Self { px: vec![None; CANVAS_W * CANVAS_H], mirror }
    }

    /// Paint one cell. `x` is in "facing right" coordinates; a mirrored sprite
    /// flips about the figure's centre column.
    pub fn put(&mut self, x: i32, y: i32, c: Color) {
        let x = if self.mirror { 2 * CX - x } else { x };
        if x >= 0 && y >= 0 && (x as usize) < CANVAS_W && (y as usize) < CANVAS_H {
            self.px[y as usize * CANVAS_W + x as usize] = Some(c);
        }
    }

    fn at(&self, x: i32, y: i32) -> Option<Color> {
        if x < 0 || y < 0 || x as usize >= CANVAS_W || y as usize >= CANVAS_H {
            return None;
        }
        self.px[y as usize * CANVAS_W + x as usize]
    }

    /// A horizontal run.
    pub fn row(&mut self, x0: i32, x1: i32, y: i32, c: Color) {
        for x in x0..=x1 {
            self.put(x, y, c);
        }
    }

    /// A vertical run.
    pub fn col(&mut self, x: i32, y0: i32, y1: i32, c: Color) {
        for y in y0..=y1 {
            self.put(x, y, c);
        }
    }

    /// B158: lift everything painted so far `n` rows (a jump); the ground
    /// shadow `finish` adds afterwards stays where it was.
    pub fn lift(&mut self, n: i32) {
        for y in 0..CANVAS_H as i32 {
            for x in 0..CANVAS_W {
                let to = y - n;
                let v = self.px[y as usize * CANVAS_W + x].take();
                if to >= 0 {
                    self.px[to as usize * CANVAS_W + x] = v;
                }
            }
        }
    }

    /// B252: move everything painted so far `n` columns forward (the way the
    /// figure faces; a mirrored figure moves the other way): a body on a swing.
    pub fn shift(&mut self, n: i32) {
        let n = if self.mirror { -n } else { n };
        if n == 0 {
            return;
        }
        let w = CANVAS_W as i32;
        let mut px = vec![None; CANVAS_W * CANVAS_H];
        for y in 0..CANVAS_H {
            for x in 0..w {
                let to = x + n;
                if (0..w).contains(&to) {
                    px[y * CANVAS_W + to as usize] = self.px[y * CANVAS_W + x as usize];
                }
            }
        }
        self.px = px;
    }

    /// Outline, shadow, trim, anchor.
    pub fn finish(mut self, outline: bool, shadow: bool) -> Sprite {
        if outline {
            let mut edge: Vec<(usize, Color)> = Vec::new();
            for y in 0..CANVAS_H as i32 {
                for x in 0..CANVAS_W as i32 {
                    if self.at(x, y).is_some() {
                        continue;
                    }
                    let near = [(x, y - 1), (x - 1, y), (x + 1, y), (x, y + 1)];
                    if let Some(c) = near.iter().find_map(|&(nx, ny)| self.at(nx, ny)) {
                        edge.push((y as usize * CANVAS_W + x as usize, palette::mix(c, INK, 0.72)));
                    }
                }
            }
            for (i, c) in edge {
                self.px[i] = Some(c);
            }
        }
        if shadow {
            // The ground shadow: a flat oval two rows deep under the feet.
            let mirror = self.mirror;
            self.mirror = false;
            for (half, y) in [(3, FEET + 1), (2, FEET + 2)] {
                for x in CX - half..=CX + half {
                    if self.at(x, y).is_none() {
                        self.put(x, y, SHADOW);
                    }
                }
            }
            self.mirror = mirror;
        }
        let (mut x0, mut y0, mut x1, mut y1) = (CANVAS_W, CANVAS_H, 0, 0);
        for y in 0..CANVAS_H {
            for x in 0..CANVAS_W {
                if self.px[y * CANVAS_W + x].is_some() {
                    x0 = x0.min(x);
                    y0 = y0.min(y);
                    x1 = x1.max(x);
                    y1 = y1.max(y);
                }
            }
        }
        if x1 < x0 {
            let mut s = Sprite::new(1, 1);
            s.set_anchor(0, 0);
            return s;
        }
        let (w, h) = (x1 - x0 + 1, y1 - y0 + 1);
        let mut s = Sprite::new(w, h);
        for y in y0..=y1 {
            for x in x0..=x1 {
                if let Some(c) = self.px[y * CANVAS_W + x] {
                    s.set(x - x0, y - y0, c);
                }
            }
        }
        s.set_anchor(CX - x0 as i32, FEET - y0 as i32);
        s
    }
}

/// One figure: pose, coat, walk frame, child or adult, facing (B158: the art
/// lives in `people_fig`; this keeps the old entry point for the tools).
pub fn figure_sprite(pose: u8, tone: u8, frame: usize, child: bool, mirror: bool) -> Sprite {
    crate::people_fig::figure_view(pose, tone, frame, child, mirror, false)
}

/// A prop drawn beside the figure, in the figure's own space (anchored on the
/// feet, facing right; `mirror` turns it round). `None` for the codes that are
/// drawn elsewhere (van, hearse, arch, stall, umbrella) or not at all.
pub fn small_prop(prop: u8, tone: u8, frame: usize, mirror: bool) -> Option<Sprite> {
    if prop == PROP_NONE {
        return None;
    }
    let mut cv = Canvas::new(mirror);
    let (mut outline, mut shadow) = (true, true);
    match prop {
        PROP_DOG => {
            // A dog at heel, seen from the side, drawn from a picture: pricked
            // ear, head up on a neck, a long body, a wagging tail, thin legs
            // that swap each frame. F fur, D dark, L light belly and muzzle,
            // I eye and nose.
            let fur = palette::rgb(0xa8, 0x70, 0x3a);
            let fur_d = palette::shade(fur, 0.68);
            let fur_l = palette::rgb(0xe4, 0xc2, 0x8a);
            let ink = palette::rgb(0x22, 0x1c, 0x1c);
            // B210: an eight-frame four-beat walk (Muybridge's dog: left hind,
            // left fore, right hind, right fore, a quarter cycle apart), its
            // frame from the ground covered on the dog's own cycle, so the paws
            // hold the ground. The tail wags; the body rises a pixel as the
            // supporting legs pass under it.
            let art: [&str; 6] = [
                "......DD...",
                ".....FFFFF.",
                "....FFFIFLI",
                "..FFFFFFFFL",
                "..FFFFFFFF.",
                "..LLLLLLL..",
            ];
            let n = crate::gait::DOG_FRAMES;
            let k = frame % n;
            let up = if k % 4 == 2 { 1 } else { 0 };
            let (ox, oy) = (CX + 4, FEET - 7 - up);
            for (r, line) in art.iter().enumerate() {
                for (c, ch) in line.chars().enumerate() {
                    let col = match ch {
                        'F' => fur,
                        'D' => fur_d,
                        'L' => fur_l,
                        'I' => ink,
                        _ => continue,
                    };
                    cv.put(ox + c as i32, oy + r as i32, col);
                }
            }
            // The tail, wagging.
            let tail = [(0, 2), (0, 3), (0, 4)][k % 3];
            cv.put(ox + 1, oy + 3, fur_d);
            cv.put(ox + tail.0, oy + tail.1, fur_d);
            // Legs: (column, phase offset) far hind, near hind, near fore, far
            // fore — the lateral-sequence walk. Each paw is down for 75 % of
            // the cycle (a walk always has three feet on the ground) and swept
            // back at the ground's speed; the swing brings it forward, lifted.
            let half = crate::gait::stance_half_px(crate::gait::DOG_WALK_CYCLE_TILES, 0.75);
            for (i, (base, off)) in [(3, 0.5f32), (5, 0.0), (8, 0.25), (10, 0.75)].into_iter().enumerate() {
                let ph = crate::gait::frame_phase(k, n) + off;
                let (dx, lift) = crate::gait::leg_at(ph, half, 0.75, 1.0);
                let dx = dx.round() as i32;
                let lifted = lift > 0.4;
                let col = if i % 3 == 0 { fur_d } else { palette::shade(fur_d, 1.15) };
                cv.put(ox + base + dx / 2, oy + 6, col);
                if !lifted {
                    cv.put(ox + base + dx, oy + 7 + up, col);
                } else {
                    cv.put(ox + base + dx, oy + 6 + up, col);
                }
            }
            let _ = tone;
        }
        PROP_BALL => {
            // B158: the ball is kicked about: at the feet, rolling, then up.
            let red = palette::rgb(0xe0, 0x3a, 0x2e);
            let (dx, up) = [(4, 0), (5, 0), (6, 0), (8, 3), (9, 1), (6, 0)][frame % 6];
            let y = FEET - up;
            cv.row(CX + dx, CX + dx + 2, y - 1, red);
            cv.row(CX + dx, CX + dx + 2, y - 2, red);
            cv.put(CX + dx + 1, y - 3, red);
            cv.put(CX + dx, y - 2, palette::rgb(0xf6, 0xf0, 0xe0));
            cv.put(CX + dx + 1, FEET, palette::shade(red, 0.6));
        }
        PROP_STROLLER => {
            // A pram pushed in front: a hooded basket on two wheels, the handle
            // up to the parent's hand.
            let hood = palette::rgb(0x4e, 0x86, 0xd2);
            let body = palette::rgb(0xcc, 0xdc, 0xf2);
            let dark = palette::rgb(0x30, 0x30, 0x38);
            cv.row(CX + 3, CX + 4, FEET - 8, dark); // handle
            cv.put(CX + 4, FEET - 7, dark);
            for y in FEET - 7..=FEET - 4 {
                cv.row(CX + 5, CX + 10, y, body);
                cv.put(CX + 10, y, palette::shade(body, 0.82));
            }
            cv.row(CX + 7, CX + 10, FEET - 8, hood);
            cv.row(CX + 8, CX + 10, FEET - 9, hood);
            cv.row(CX + 5, CX + 10, FEET - 4, palette::shade(body, 0.86));
            cv.put(CX + 6, FEET - 3, dark);
            cv.row(CX + 5, CX + 6, FEET - 2, dark);
            cv.row(CX + 5, CX + 6, FEET - 1, dark);
            cv.row(CX + 9, CX + 10, FEET - 2, dark);
            cv.row(CX + 9, CX + 10, FEET - 1, dark);
            let _ = tone;
        }
        PROP_CONFETTI => {
            // Bits of colour in the air round a raised hand; the second frame
            // has fallen a pixel. No outline, no shadow: it is in the air.
            outline = false;
            shadow = false;
            let cols = [
                palette::rgb(0xe8, 0x4a, 0x5a),
                palette::rgb(0xf2, 0xd2, 0x4a),
                palette::rgb(0x5a, 0xa8, 0xe8),
                palette::rgb(0xf2, 0x8a, 0xc0),
                palette::rgb(0x6a, 0xd0, 0x7a),
            ];
            let at = [
                (3, 3),
                (12, 4),
                (2, 9),
                (14, 10),
                (8, 2),
                (11, 8),
                (5, 5),
                (15, 6),
                (4, 12),
                (13, 13),
                (7, 9),
                (10, 5),
            ];
            for (k, (x, y)) in at.iter().enumerate() {
                let (x, y) = (*x, *y + frame as i32 * (1 + (k as i32 % 2)));
                cv.put(x, y + 3, cols[k % cols.len()]);
            }
        }
        PROP_BARROW => {
            // A wheelbarrow pushed in front, loaded with earth.
            let wood = palette::rgb(0x8a, 0x62, 0x36);
            let wood_d = palette::rgb(0x62, 0x44, 0x24);
            for dx in 0..8 {
                cv.put(CX + 3 + dx, FEET - 7, palette::shade(wood, 1.15));
                cv.put(CX + 3 + dx, FEET - 6, wood);
                cv.put(CX + 4 + dx.min(6), FEET - 5, wood_d);
            }
            for dx in 1..7 {
                cv.put(CX + 3 + dx, FEET - 8, palette::rgb(0x6a, 0x58, 0x44));
            }
            cv.put(CX + 5, FEET - 9, palette::rgb(0x9a, 0x9a, 0x92));
            cv.row(CX + 9, CX + 11, FEET - 3, palette::rgb(0x2c, 0x2c, 0x30)); // wheel
            cv.row(CX + 9, CX + 11, FEET - 2, palette::rgb(0x46, 0x46, 0x4c));
            cv.row(CX + 9, CX + 11, FEET - 1, palette::rgb(0x2c, 0x2c, 0x30));
            cv.col(CX + 4, FEET - 4, FEET, wood_d); // leg
            cv.row(CX + 2, CX + 3, FEET - 7, wood_d); // handle toward the hands
        }
        PROP_BAG => {
            // A carrier bag hanging from the hand, a dark handle over the top.
            let bag = palette::rgb(0xe2, 0xcc, 0x8e);
            let bag_d = palette::rgb(0xb4, 0x9a, 0x60);
            let handle = palette::rgb(0x5a, 0x4a, 0x3a);
            // B210: it hangs from the hand, a short swing in step with the
            // eight-frame walk (`people_fig::bag_swing`).
            let s = crate::people_fig::bag_swing(frame);
            cv.put(CX + 4 + s, FEET - 8, handle);
            cv.put(CX + 5 + s, FEET - 9, handle);
            cv.put(CX + 6 + s, FEET - 8, handle);
            for y in FEET - 7..=FEET - 2 {
                cv.row(CX + 4 + s, CX + 6 + s, y, bag);
                cv.put(CX + 6 + s, y, bag_d);
            }
            cv.row(CX + 4 + s, CX + 6 + s, FEET - 2, bag_d);
            // A leek or a loaf poking out of the top.
            cv.put(CX + 5 + s, FEET - 8, palette::rgb(0x4a, 0xa0, 0x44));
        }
        PROP_BIN => {
            // A wheelie bin at the kerb: three households, three bins (green,
            // black, blue), a pale lid so the bin reads against dark tarmac. No
            // outline over the lid colour is needed, the bin gets its own.
            let (body, body_d, body_l) = match tone as usize % 3 {
                0 => (
                    palette::rgb(0x44, 0x9a, 0x44),
                    palette::rgb(0x2e, 0x70, 0x30),
                    palette::rgb(0x70, 0xc0, 0x5c),
                ),
                1 => (
                    palette::rgb(0x3c, 0x42, 0x46),
                    palette::rgb(0x28, 0x2c, 0x30),
                    palette::rgb(0x62, 0x6c, 0x72),
                ),
                _ => (
                    palette::rgb(0x2e, 0x62, 0xb0),
                    palette::rgb(0x20, 0x44, 0x80),
                    palette::rgb(0x58, 0x8c, 0xd8),
                ),
            };
            let lid = palette::rgb(0xb4, 0xba, 0xb0);
            let x0 = CX - 3;
            for y in FEET - 11..=FEET - 2 {
                cv.put(x0, y, body_d);
                cv.row(x0 + 1, x0 + 2, y, body);
                cv.row(x0 + 3, x0 + 4, y, body_l);
                cv.put(x0 + 5, y, body_d);
            }
            cv.row(x0, x0 + 5, FEET - 12, lid);
            cv.row(x0 + 1, x0 + 4, FEET - 13, palette::shade(lid, 0.82));
            cv.put(x0 + 5, FEET - 14, lid); // the handle, up
            cv.put(x0, FEET - 1, palette::rgb(0x18, 0x18, 0x1c));
            cv.put(x0 + 1, FEET - 1, palette::rgb(0x18, 0x18, 0x1c));
            cv.put(x0 + 5, FEET - 1, palette::rgb(0x18, 0x18, 0x1c));
            cv.put(x0 + 4, FEET - 1, palette::rgb(0x18, 0x18, 0x1c));
            // A white stencilled number.
            cv.put(x0 + 2, FEET - 7, palette::rgb(0xf0, 0xf0, 0xe8));
            cv.put(x0 + 2, FEET - 6, palette::rgb(0xf0, 0xf0, 0xe8));
        }
        PROP_BOX => {
            // A cardboard box carried in both arms (a moving day).
            let box_c = palette::rgb(0xc4, 0x96, 0x5c);
            let box_l = palette::rgb(0xdc, 0xb2, 0x72);
            let box_d = palette::rgb(0x96, 0x6e, 0x40);
            for y in FEET - 13..=FEET - 7 {
                for x in CX - 4..=CX + 4 {
                    let c = if y == FEET - 13 {
                        box_l
                    } else if x == CX + 4 {
                        box_d
                    } else {
                        box_c
                    };
                    cv.put(x, y, c);
                }
            }
            // The tape down the middle and a hand under it.
            for y in FEET - 13..=FEET - 7 {
                cv.put(CX, y, palette::rgb(0xe6, 0xd8, 0xae));
            }
            cv.put(CX - 3, FEET - 6, palette::rgb(0xe8, 0xc4, 0xa0));
            cv.put(CX + 3, FEET - 6, palette::rgb(0xe8, 0xc4, 0xa0));
        }
        _ => return crate::little_art::prop(prop, tone, frame, mirror),
    }
    // A prop's own ground shadow sits under the prop, not under the figure
    // beside it (the figure's sprite already has its own).
    if shadow {
        let (x0, x1) = match prop {
            PROP_DOG => (CX + 6, CX + 14),
            PROP_STROLLER => (CX + 5, CX + 10),
            PROP_BARROW => (CX + 5, CX + 11),
            PROP_BIN => (CX - 3, CX + 2),
            _ => (CX + 4, CX + 6),
        };
        for x in x0..=x1 {
            cv.put(x, FEET + 1, SHADOW);
        }
    }
    Some(cv.finish(outline, false))
}

/// B75: an umbrella over a figure in the rain: a domed canopy in two blues above
/// the head and a stem down to the hand. Its own sprite, anchored on the feet.
pub fn umbrella_sprite(mirror: bool) -> Sprite {
    let mut cv = Canvas::new(mirror);
    let canopy = palette::rgb(0x2c, 0x4e, 0x96);
    let canopy_l = palette::rgb(0x58, 0x84, 0xd0);
    let canopy_d = palette::rgb(0x1e, 0x36, 0x6a);
    // The dome, centred a little to the umbrella's own side of the head.
    let cx = CX + 1;
    for (dy, half) in [(22i32, 1i32), (21, 3), (20, 5), (19, 6), (18, 7)] {
        for dx in -half..=half {
            let c = if dx.abs() == half {
                canopy_d
            } else if (dx + 8) % 3 == 0 {
                canopy_l
            } else {
                canopy
            };
            cv.put(cx + dx, FEET - dy, c);
        }
    }
    // Scalloped rim.
    for dx in [-7, -4, -1, 2, 5, 7] {
        cv.put(cx + dx, FEET - 17, canopy_d);
    }
    // The stem down to the hand at shoulder height, beside the body.
    for dy in 8..=17 {
        cv.put(CX + 3, FEET - dy, palette::rgb(0x58, 0x4e, 0x42));
    }
    cv.put(CX + 3, FEET - 23, palette::rgb(0x58, 0x4e, 0x42));
    cv.finish(true, false)
}

/// B153a round 2: an umbrella the gale turned inside out: the canopy's rim is
/// blown up past the spread ribs (a jagged V with the light inner side up),
/// the stem still runs down to the hand. Same canvas, anchored on the feet.
pub fn umbrella_out_sprite(mirror: bool) -> Sprite {
    let mut cv = Canvas::new(mirror);
    let shell = palette::rgb(0x24, 0x40, 0x7c);
    let inner = palette::rgb(0x74, 0x9c, 0xd8);
    let tip = palette::rgb(0x58, 0x4e, 0x42);
    // The blown-open shell: rim at the top, the panels fold up towards the
    // centre where the wind carried them, one panel already loose.
    for dx in -7i32..=7 {
        let fold = 2 + (dx.abs() * 2 / 7); // edges reach highest
        let y = FEET - 24 + fold;
        let c = if dx.abs() >= 6 { shell } else if dx % 2 == 0 { shell } else { inner };
        cv.put(CX + 1 + dx, y, c);
        // The torn edge between the panels.
        if dx.abs() < 5 && (dx + 30) % 4 == 2 {
            cv.put(CX + 1 + dx, y - 1, inner);
        }
    }
    // The ribs poking above the rim.
    for dx in [-5, -2, 1, 4, 7] {
        cv.put(CX + 1 + dx, FEET - 25, shell);
    }
    // A torn corner already gone.
    cv.put(CX - 5, FEET - 22, palette::rgb(0x3a, 0x52, 0x86));
    cv.put(CX - 6, FEET - 21, palette::rgb(0x3a, 0x52, 0x86));
    // The stem: it leans, the wind still in it.
    for dy in 8..=17 {
        cv.put(CX + 3, FEET - dy, tip);
    }
    cv.put(CX + 4, FEET - 18, tip);
    cv.finish(true, false)
}

/// A flower arch over a wedding couple: two posts and a curved top in green,
/// studded with white and pink blooms, taller than the people under it and wide
/// enough for two. Drawn for an arch running along the screen's "\" diagonal
/// (the frontage along x); mirrored for the other.
pub fn arch_sprite(mirror: bool) -> Sprite {
    const W: usize = 28;
    const H: usize = 36;
    let mut s = Sprite::new(W, H);
    let mut put = |x: i32, y: i32, col: Color| {
        let x = if mirror { W as i32 - 1 - x } else { x };
        if x >= 0 && y >= 0 && (x as usize) < W && (y as usize) < H {
            s.set(x as usize, y as usize, col);
        }
    };
    let leaf = palette::rgb(0x4a, 0x84, 0x48);
    let leaf_d = palette::rgb(0x34, 0x62, 0x34);
    let petals = [
        palette::rgb(0xf4, 0xf0, 0xe8),
        palette::rgb(0xf2, 0x8a, 0xc0),
        palette::rgb(0xf4, 0xf0, 0xe8),
        palette::rgb(0xf2, 0xd2, 0x4a),
    ];
    // Posts stand on the "\" diagonal: the left foot is higher on screen than
    // the right, by half a pixel per pixel across.
    let (lx, rx) = (2i32, 25i32);
    let post = 24;
    let foot = |x: i32| 26 + (x - lx) / 2; // ground row at post x
    for px in [lx, rx] {
        let g = foot(px);
        for k in 0..post {
            put(px, g - k, if k % 2 == 0 { leaf } else { leaf_d });
            put(px + 1, g - k, if k % 2 == 0 { leaf_d } else { leaf });
        }
    }
    // The top: a shallow curve between the two post tops.
    let top_y = |x: i32| {
        let t = (x - lx) as f32 / (rx - lx) as f32;
        let top_l = (foot(lx) - post) as f32;
        let top_r = (foot(rx) - post) as f32;
        top_l + (top_r - top_l) * t - (1.0 - (2.0 * t - 1.0).powi(2)) * 5.0
    };
    for x in lx..=rx + 1 {
        let y = top_y(x.min(rx)).round() as i32;
        put(x, y, leaf);
        put(x, y + 1, leaf_d);
        put(x, y + 2, leaf);
    }
    // Blooms along the top and up the posts.
    for (k, x) in (lx..=rx).step_by(2).enumerate() {
        put(x, top_y(x).round() as i32 - 1, petals[k % 4]);
        put(x + 1, top_y(x).round() as i32, petals[(k + 2) % 4]);
    }
    for (k, g) in [
        foot(lx) - 18,
        foot(lx) - 14,
        foot(lx) - 10,
        foot(rx) - 17,
        foot(rx) - 13,
        foot(rx) - 9,
    ]
    .iter()
    .enumerate()
    {
        put(if k < 3 { lx } else { rx }, *g, petals[(k + 1) % 4]);
    }
    s.set_anchor((lx + rx) / 2, 30);
    s
}

/// The tallest sprite a figure can draw (hat, plume, umbrella): the pad the
/// scene's culling and damage boxes use.
pub const REACH_UP: i32 = 30;
/// The widest half-span a figure's own sprites reach to either side.
pub const REACH_SIDE: i32 = 16;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::people::{POSE_CHAT, POSE_PLAY, POSE_WALK};

    fn bounds(s: &Sprite) -> (i32, i32) {
        // Height from the top row to the feet row (anchor), and width.
        (s.ay + 1, s.w as i32)
    }

    #[test]
    fn an_adult_is_as_tall_as_the_art_says_and_a_child_two_thirds_of_that() {
        for pose in [POSE_WALK, 1, POSE_CHAT, POSE_PLAY] {
            let a = figure_sprite(pose, 0, 0, false, false);
            let k = figure_sprite(pose, 0, 0, true, false);
            let (ah, _) = bounds(&a);
            let (kh, _) = bounds(&k);
            // Outline adds a row above and below the figure; the feet row is
            // the anchor, so the height from the top to the feet is ADULT_PX + 1
            // (the outline above the hair), give or take a raised hand.
            assert!(
                (ADULT_PX..=ADULT_PX + 8).contains(&ah),
                "pose {pose}: adult is {ah} px tall"
            );
            assert!(
                (CHILD_PX..=CHILD_PX + 8).contains(&kh),
                "pose {pose}: child is {kh} px tall"
            );
        }
        let a = figure_sprite(1, 0, 0, false, false).ay + 1;
        let k = figure_sprite(1, 0, 0, true, false).ay + 1;
        let ratio = k as f32 / a as f32;
        assert!((0.6..=0.72).contains(&ratio), "a child is {ratio} of an adult");
    }

    #[test]
    fn a_figure_has_an_outline_and_a_shadow() {
        let s = figure_sprite(1, 1, 0, false, false);
        let dark = |c: Color| palette::luma(c) < 60;
        let count = s.px.iter().filter(|&&c| c != palette::TRANSPARENT && dark(c)).count();
        assert!(count >= 30, "only {count} dark outline/shadow pixels");
        // The bottom two rows are the shadow, below the feet.
        let below = s.h as i32 - 1 - s.ay;
        assert_eq!(below, 2, "shadow rows under the feet");
    }

    #[test]
    fn mirrored_sprites_are_mirror_images_about_the_anchor() {
        let a = figure_sprite(POSE_WALK, 3, 1, false, false);
        let b = figure_sprite(POSE_WALK, 3, 1, false, true);
        assert_eq!(a.h, b.h);
        assert_eq!(a.ay, b.ay);
        assert_eq!(a.ax, b.w as i32 - 1 - b.ax);
    }

    #[test]
    fn the_props_are_drawn_at_the_new_scale() {
        for p in [PROP_DOG, PROP_STROLLER, PROP_BARROW, PROP_BAG, PROP_BIN, PROP_BOX, PROP_BALL] {
            let s = small_prop(p, 0, 0, false).expect("a prop sprite");
            assert!(s.h >= 3 && s.w >= 3, "prop {p} is {}x{}", s.w, s.h);
        }
        let pram = small_prop(PROP_STROLLER, 0, 0, false).unwrap();
        assert!(pram.h >= 10, "the pram is {} tall", pram.h);
        let umb = umbrella_sprite(false);
        assert!(umb.ay + 1 >= 20, "the umbrella tops out at {} over the feet", umb.ay + 1);
        let _ = PROP_CONFETTI;
    }
}
