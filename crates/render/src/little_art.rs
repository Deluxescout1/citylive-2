//! B81: the little lives' props, drawn at the people's scale (an adult is 18 px).
//!
//! A fox, a pigeon on the ground and in the air, a courier on a bike, a goal, a
//! hoop, a ball in flight, a ladder, a watering can, a bucket and a dog with its
//! nose to the ground. All are `Object`-style props: they ride the people layer
//! (same depth test, same damage rules) and are anchored on the feet. Animals and
//! the cyclist have two frames that the sim swaps by prop code, so the picture
//! changes only when the animal does.
//!
//! Each is a small picture in text (a letter a colour) on the same `Canvas` the
//! people use, so the outline and the trim come from the shape.

use crate::framebuffer::Sprite;
use crate::palette::{self, Color};
use crate::people::*;
use crate::people_art::{Canvas, CX, FEET};

fn paint(cv: &mut Canvas, ox: i32, oy: i32, art: &[&str], col: impl Fn(char) -> Option<Color>) {
    for (r, line) in art.iter().enumerate() {
        for (c, ch) in line.chars().enumerate() {
            if let Some(k) = col(ch) {
                cv.put(ox + c as i32, oy + r as i32, k);
            }
        }
    }
}

const INK: Color = palette::rgb(0x22, 0x1c, 0x1c);

/// A fox: orange coat, dark legs and ear tips, white chest and tail tip.
fn fox_colours(ch: char) -> Option<Color> {
    Some(match ch {
        'O' => palette::rgb(0xd8, 0x66, 0x1e),
        'o' => palette::rgb(0xb0, 0x4a, 0x14),
        'D' => palette::rgb(0x2c, 0x20, 0x1c),
        'W' => palette::rgb(0xf6, 0xee, 0xde),
        'I' => INK,
        _ => return None,
    })
}

fn pigeon_colours(ch: char) -> Option<Color> {
    Some(match ch {
        'G' => palette::rgb(0x8c, 0x96, 0xa8),
        'g' => palette::rgb(0x62, 0x6c, 0x80),
        'H' => palette::rgb(0x46, 0x56, 0x74),
        'N' => palette::rgb(0x3e, 0xa0, 0x8a),
        'W' => palette::rgb(0xe4, 0xe6, 0xee),
        'B' => palette::rgb(0xe8, 0xa8, 0x50),
        'L' => palette::rgb(0xc4, 0x5a, 0x6a),
        'I' => palette::rgb(0xf4, 0xb0, 0x30),
        _ => return None,
    })
}

fn dog_colours(ch: char) -> Option<Color> {
    let fur = palette::rgb(0xa8, 0x70, 0x3a);
    Some(match ch {
        'F' => fur,
        'D' => palette::shade(fur, 0.68),
        'L' => palette::rgb(0xe4, 0xc2, 0x8a),
        'I' => INK,
        _ => return None,
    })
}

/// A prop of the little lives, or `None` for a code that is not one of them.
pub fn prop(prop: u8, tone: u8, frame: usize, mirror: bool) -> Option<Sprite> {
    let mut cv = Canvas::new(mirror);
    let mut outline = true;
    let mut ground = None::<(i32, i32)>;
    match prop {
        PROP_DOG_SNIFF => {
            // The dog at heel with its nose down in the grass, tail up, the lead slack.
            let art = [
                "D.........",
                ".D.FFFFF..",
                "..FFFFFFFF",
                "..FFFFFFFF",
                "..LLLLLLFF",
                "...D.D.DDL",
                "...D.D.DI.",
            ];
            paint(&mut cv, CX + 4, FEET - 6, &art, dog_colours);
            ground = Some((CX + 6, CX + 14));
        }
        PROP_FOX | PROP_FOX_STILL => {
            // Standalone, facing right: brush on the left, head on the right.
            // Legs are drawn in a darker brown than the shadow so they read.
            let trot_a = [
                "........D.D..",
                ".......OOOOO.",
                "WWO.OOOOOOOWI",
                "WOOOOOOOOOWWW",
                ".OOOOOOOOWW..",
                "..OOOOOOOO...",
                "..l.l...l.l..",
                "..l.....l..l.",
            ];
            let trot_b = [
                "........D.D..",
                ".......OOOOO.",
                "WWO.OOOOOOOWI",
                "WOOOOOOOOOWWW",
                ".OOOOOOOOWW..",
                "..OOOOOOOO...",
                ".l..l...l.l..",
                ".l.l.....l.l.",
            ];
            let still = [
                ".........D.D.",
                "........OOOOO",
                "........OOOWI",
                "WOO.OOOOOOWWW",
                "WWOOOOOOOWW..",
                ".OOOOOOOOW...",
                "..OOOOOOOO...",
                "..l..l.l.l...",
                "..l..l.l.l...",
            ];
            let art: &[&str] = if prop == PROP_FOX_STILL {
                &still
            } else if frame % 2 == 0 {
                &trot_a
            } else {
                &trot_b
            };
            let h = art.len() as i32;
            let col = |ch: char| match ch {
                'l' => Some(palette::rgb(0x5a, 0x34, 0x22)),
                c => fox_colours(c),
            };
            paint(&mut cv, CX - 6, FEET - h + 1, art, col);
            ground = Some((CX - 3, CX + 3));
        }
        PROP_PIGEON | PROP_PIGEON_PECK => {
            let walk = [
                ".....gg.",
                "....gHHB",
                ".GGGGNNg",
                "GGGGGGG.",
                ".GGGGG..",
                "..L.L...",
            ];
            let peck = [
                "........",
                ".GGGG...",
                "GGGGGGg.",
                ".GGGGGHH",
                "..L.L.NB",
            ];
            let art: &[&str] = if prop == PROP_PIGEON { &walk } else { &peck };
            let h = art.len() as i32;
            paint(&mut cv, CX - 4, FEET - h + 1, art, pigeon_colours);
        }
        PROP_PIGEON_FLY_A | PROP_PIGEON_FLY_B => {
            outline = true;
            let up = [
                "W.....W..",
                "GW...WG..",
                ".GW.WG...",
                "..GGGGgHB",
                "...GGGg..",
            ];
            let down = [
                "....gH...",
                "..GGGGgHB",
                ".GGGGGg..",
                "GG.GG.GW.",
                "G...W..W.",
            ];
            let art: &[&str] = if prop == PROP_PIGEON_FLY_A { &up } else { &down };
            let h = art.len() as i32;
            paint(&mut cv, CX - 4, FEET - h + 1, art, pigeon_colours);
        }
        PROP_BIKE_A | PROP_BIKE_B => {
            // B210: a courier's bike that really rolls. `frame` is
            // `gait::bike_frame`: the crank's quarter turn and the spokes'
            // position from the road covered, a blur when the wheel turns too
            // far between two frames to follow, or a foot down when stopped.
            use crate::gait::{BIKE_BLUR, BIKE_FOOT_DOWN, CRANK_FRAMES, SPOKE_FRAMES, SPOKES};
            let jacket = palette::rgb(0xf2, 0x7a, 0x1a);
            let jacket_d = palette::shade(jacket, 0.72);
            let skin = palette::rgb(0xe8, 0xb8, 0x8c);
            let helmet = palette::rgb(0x2a, 0x6c, 0xd8);
            let trou = palette::rgb(0x2c, 0x34, 0x58);
            let trou_far = palette::shade(trou, 0.8);
            let tyre = palette::rgb(0x4a, 0x4a, 0x54);
            let spoke_c = palette::rgb(0x9a, 0x9a, 0xa2);
            let blur_c = palette::rgb(0x6e, 0x6e, 0x76);
            let frame_c = palette::rgb(0xc8, 0x28, 0x30);
            let boxc = palette::rgb(0x28, 0xa0, 0x98);
            let box_d = palette::shade(boxc, 0.74);
            let foot_down = frame == BIKE_FOOT_DOWN;
            let blur = (BIKE_BLUR..BIKE_FOOT_DOWN).contains(&frame);
            let (crank, spoke) = if foot_down {
                (0, 0)
            } else if blur {
                (frame - BIKE_BLUR, 0)
            } else {
                (frame / SPOKE_FRAMES, frame % SPOKE_FRAMES)
            };
            // Wheels: rings of radius 4 (9 px), 12 px apart, with a cross of
            // spokes turned clockwise (the bike rides to the right).
            let wheel = |cv: &mut Canvas, cx: i32, cy: i32| {
                for (dx, dy) in [
                    (-4, -1), (-4, 0), (-4, 1), (4, -1), (4, 0), (4, 1),
                    (-1, -4), (0, -4), (1, -4), (-1, 4), (0, 4), (1, 4),
                    (-3, -3), (3, -3), (-3, 3), (3, 3),
                ] {
                    cv.put(cx + dx, cy + dy, tyre);
                }
                if blur {
                    // Spokes too fast to see: a grey disc.
                    for dy in -2..=2i32 {
                        for dx in -2..=2i32 {
                            if dx * dx + dy * dy <= 6 {
                                cv.put(cx + dx, cy + dy, blur_c);
                            }
                        }
                    }
                } else {
                    let base = spoke as f32 / SPOKE_FRAMES as f32 / SPOKES as f32 * std::f32::consts::TAU;
                    for s in 0..SPOKES {
                        let a = base + s as f32 / SPOKES as f32 * std::f32::consts::TAU;
                        for r in 1..=3 {
                            let x = (a.cos() * r as f32).round() as i32;
                            let y = (a.sin() * r as f32).round() as i32;
                            cv.put(cx + x, cy + y, spoke_c);
                        }
                    }
                }
                cv.put(cx, cy, palette::rgb(0xc8, 0xc8, 0xd0));
            };
            let (rx, fx, wy) = (CX - 6, CX + 6, FEET - 4);
            wheel(&mut cv, rx, wy);
            wheel(&mut cv, fx, wy);
            // The frame: chain stay, top tube, seat tube, fork, bars.
            cv.row(rx, rx + 5, wy - 1, frame_c);
            cv.row(CX - 3, CX + 2, wy - 5, frame_c);
            cv.col(CX - 3, wy - 6, wy - 1, frame_c);
            cv.col(fx - 1, wy - 5, wy, frame_c);
            cv.row(fx - 2, fx, wy - 6, palette::rgb(0x44, 0x44, 0x4c));
            // The crank at the bottom bracket, and the pedals on it.
            let bb = (CX - 1, wy - 1);
            let ca = crank as f32 / CRANK_FRAMES as f32 * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
            let pedal = |a: f32| (bb.0 + (a.cos() * 2.0).round() as i32, bb.1 + (a.sin() * 2.0).round() as i32);
            let near_p = pedal(ca);
            let far_p = pedal(ca + std::f32::consts::PI);
            // A leg from the hip to a foot: the knee bent up and forward.
            let hip = (CX - 3, wy - 7);
            let leg = |cv: &mut Canvas, foot: (i32, i32), col: Color| {
                let knee = (((hip.0 + foot.0) / 2) + 2, ((hip.1 + foot.1) / 2) - 1);
                for (x0, y0, x1, y1) in [(hip.0, hip.1, knee.0, knee.1), (knee.0, knee.1, foot.0, foot.1)] {
                    let n = (x1 - x0).abs().max((y1 - y0).abs()).max(1);
                    for i in 0..=n {
                        let t = i as f32 / n as f32;
                        cv.put(x0 + ((x1 - x0) as f32 * t).round() as i32, y0 + ((y1 - y0) as f32 * t).round() as i32, col);
                    }
                }
                cv.put(foot.0 + 1, foot.1, palette::rgb(0x22, 0x22, 0x26));
            };
            if foot_down {
                // Stopped: the far foot on the top pedal, the near foot down on
                // the pavement beside the front wheel.
                leg(&mut cv, pedal(-std::f32::consts::FRAC_PI_2), trou_far);
                leg(&mut cv, (CX + 2, FEET), trou);
            } else {
                leg(&mut cv, far_p, trou_far);
            }
            // The rider, leaning forward over the bars (upright when stopped).
            let lean = if foot_down { -1 } else { 0 };
            cv.row(CX - 4, CX - 2, wy - 7, trou);
            for y in wy - 13..=wy - 8 {
                cv.row(CX - 3 + lean, CX + 1 + lean, y, jacket);
                cv.put(CX - 3 + lean, y, jacket_d);
            }
            cv.row(CX + 1 + lean, CX + 4, wy - 11, jacket); // arm to the bars
            cv.put(CX + 5, wy - 10, skin);
            if !foot_down {
                leg(&mut cv, near_p, trou);
            }
            // The head, in a helmet.
            for (x, y) in [(CX + 1 + lean, wy - 17), (CX + 2 + lean, wy - 17), (CX + lean, wy - 16), (CX + 3 + lean, wy - 16)] {
                cv.put(x, y, helmet);
            }
            cv.row(CX + lean, CX + 3 + lean, wy - 15, helmet);
            cv.row(CX + 1 + lean, CX + 3 + lean, wy - 14, skin);
            // The delivery box on the back.
            for y in wy - 14..=wy - 9 {
                cv.row(CX - 9, CX - 4, y, boxc);
                cv.put(CX - 4, y, box_d);
            }
            cv.row(CX - 9, CX - 4, wy - 14, palette::shade(boxc, 1.2));
        }
        PROP_GOAL => {
            // A football goal seen across its span: two white posts, a bar, a net.
            let post = palette::rgb(0xf4, 0xf4, 0xf0);
            let net = palette::rgb(0xc4, 0xcc, 0xd2);
            // Span runs down-left (the +y axis): the right post stands higher.
            for i in 0..16i32 {
                let x = CX + 8 - i;
                let top = FEET - 12 + i / 2;
                // Crossbar.
                cv.put(x, top, post);
                // Net: a hatch below the bar, every other pixel.
                for d in 1..9 {
                    if (i + d) % 2 == 0 {
                        cv.put(x, top + d, net);
                    }
                }
            }
            for d in 0..=11 {
                cv.put(CX + 8, FEET - 12 + d - 4 + 4, post);
                cv.put(CX - 7, FEET - 4 + d - 11 + 7 - 0, post);
            }
            ground = Some((CX - 8, CX + 8));
        }
        PROP_HOOP => {
            // A pole with a backboard, a ring and a net, reaching up to 26 px.
            let pole = palette::rgb(0x56, 0x5a, 0x66);
            let board = palette::rgb(0xf0, 0xf0, 0xf4);
            let red = palette::rgb(0xd8, 0x30, 0x2a);
            let ring = palette::rgb(0xf0, 0x6a, 0x14);
            cv.col(CX - 2, FEET - 24, FEET, pole);
            cv.col(CX - 1, FEET - 24, FEET, palette::shade(pole, 1.25));
            for y in FEET - 28..=FEET - 21 {
                cv.row(CX, CX + 1, y, board);
            }
            cv.put(CX, FEET - 25, red);
            cv.put(CX + 1, FEET - 25, red);
            cv.row(CX + 2, CX + 6, FEET - 22, ring);
            for (x, y) in [(CX + 3, FEET - 21), (CX + 5, FEET - 21), (CX + 4, FEET - 20), (CX + 3, FEET - 19), (CX + 5, FEET - 19)] {
                cv.put(x, y, palette::rgb(0xee, 0xee, 0xee));
            }
            cv.row(CX - 3, CX, FEET, palette::rgb(0x40, 0x44, 0x4e));
            ground = Some((CX - 3, CX + 1));
        }
        PROP_BASKETBALL => {
            outline = true;
            let o = palette::rgb(0xf0, 0x7a, 0x1e);
            let s = palette::rgb(0x6a, 0x30, 0x10);
            cv.row(CX - 1, CX + 1, FEET - 4, o);
            cv.row(CX - 2, CX + 2, FEET - 3, o);
            cv.row(CX - 2, CX + 2, FEET - 2, o);
            cv.row(CX - 1, CX + 1, FEET - 1, o);
            cv.col(CX, FEET - 4, FEET - 1, s);
            cv.row(CX - 2, CX + 2, FEET - 2, s);
        }
        PROP_LADDER => {
            // A ladder leaning on the wall, with a bucket at its foot.
            let rail = palette::rgb(0xb0, 0x84, 0x4c);
            let rail_d = palette::rgb(0x7c, 0x58, 0x30);
            for i in 0..30i32 {
                let lean = i / 10;
                cv.put(CX - 3 + lean, FEET - i, rail);
                cv.put(CX + 1 + lean, FEET - i, rail_d);
                if i % 4 == 2 {
                    cv.row(CX - 2 + lean, CX + lean, FEET - i, palette::rgb(0xd4, 0xa8, 0x6c));
                }
            }
            // The bucket.
            let b = palette::rgb(0x58, 0x8c, 0xd0);
            for y in FEET - 5..=FEET {
                cv.row(CX + 3, CX + 7, y, b);
                cv.put(CX + 7, y, palette::shade(b, 0.7));
            }
            cv.row(CX + 3, CX + 7, FEET - 5, palette::rgb(0xea, 0xf2, 0xf8));
            ground = Some((CX - 3, CX + 7));
        }
        PROP_CAN => {
            // A watering can held out: green body, a long spout, a handle.
            let g = palette::rgb(0x3a, 0x9a, 0x4a);
            let gd = palette::shade(g, 0.7);
            for y in FEET - 8..=FEET - 4 {
                cv.row(CX + 3, CX + 7, y, g);
                cv.put(CX + 7, y, gd);
            }
            cv.put(CX + 8, FEET - 7, g);
            cv.put(CX + 9, FEET - 8, g);
            cv.put(CX + 10, FEET - 9, g);
            cv.col(CX + 2, FEET - 10, FEET - 6, gd);
            cv.row(CX + 3, CX + 5, FEET - 10, gd);
            // Drops.
            let w = palette::rgb(0x8c, 0xd0, 0xf4);
            // B158: the water falls in four frames.
            match frame % 4 {
                1 => cv.put(CX + 11, FEET - 6, w),
                2 => {
                    cv.put(CX + 11, FEET - 4, w);
                    cv.put(CX + 12, FEET - 6, w);
                }
                3 => {
                    cv.put(CX + 11, FEET - 6, w);
                    cv.put(CX + 12, FEET - 3, w);
                    cv.put(CX + 11, FEET - 2, w);
                }
                _ => {}
            }
            outline = true;
        }
        PROP_BUCKET => {
            // A bucket of suds and a sponge at the kerb.
            let b = palette::rgb(0x58, 0x8c, 0xd0);
            for y in FEET - 5..=FEET {
                cv.row(CX + 5, CX + 9, y, b);
                cv.put(CX + 9, y, palette::shade(b, 0.7));
            }
            cv.row(CX + 5, CX + 9, FEET - 6, palette::rgb(0xf2, 0xf6, 0xfa));
            cv.put(CX + 6, FEET - 7, palette::rgb(0xf2, 0xf6, 0xfa));
            cv.put(CX + 8, FEET - 8, palette::rgb(0xf2, 0xf6, 0xfa));
            cv.put(CX + 7, FEET - 7, palette::rgb(0xf2, 0xd2, 0x4a));
            ground = Some((CX + 5, CX + 9));
        }
        PROP_SLEDGE | PROP_SLEDGE_TOW => {
            // B207: a red toboggan with a curled-up front. Under a sitting
            // child (the legs are inside it) or towed behind on its cord.
            let _ = frame;
            let body = palette::rgb(0xd8, 0x30, 0x2c);
            let body_l = palette::rgb(0xf0, 0x62, 0x52);
            let body_d = palette::rgb(0x8e, 0x1c, 0x1c);
            let runner = palette::rgb(0x3a, 0x36, 0x38);
            let (x0, x1, y) = if prop == PROP_SLEDGE { (CX - 5, CX + 5, FEET - 1) } else { (CX - 14, CX - 6, FEET - 1) };
            cv.row(x0, x1, y - 2, body_l);
            cv.row(x0, x1, y - 1, body);
            cv.row(x0, x1, y, body_d);
            cv.row(x0 + 1, x1 - 1, y + 1, runner);
            // The curl at the front.
            cv.col(x1 + 1, y - 4, y, body);
            cv.put(x1 + 1, y - 5, body_l);
            cv.put(x1, y - 5, body_l);
            if prop == PROP_SLEDGE_TOW {
                // The cord up to the hand.
                let cord = palette::rgb(0xe8, 0xd0, 0x6a);
                cv.put(x1 + 2, y - 5, cord);
                cv.put(x1 + 3, y - 6, cord);
                cv.put(x1 + 4, y - 6, cord);
                cv.put(x1 + 5, y - 7, cord);
                cv.put(x1 + 6, y - 7, cord);
            }
            ground = Some((x0, x1));
        }
        PROP_SNOWMAN => {
            // B207: a snowman in the garden the day after the snow — three
            // balls, coal eyes and buttons, a carrot, a hat and a scarf. Tone 1
            // is the thaw: squat, leaning, the hat gone.
            let snow = palette::rgb(0xf6, 0xfa, 0xff);
            let snow_s = palette::rgb(0xc8, 0xd4, 0xe4);
            let coal = palette::rgb(0x22, 0x20, 0x24);
            let carrot = palette::rgb(0xf0, 0x82, 0x22);
            let scarf = palette::rgb(0xc8, 0x2a, 0x34);
            let stick = palette::rgb(0x6a, 0x48, 0x2c);
            let melt = tone % 2 == 1;
            let mut ball = |cv: &mut Canvas, cx: i32, cy: i32, r: i32, squash: f32| {
                for dy in -r..=r {
                    for dx in -r..=r {
                        let ny = dy as f32 / (r as f32 * squash);
                        let nx = dx as f32 / r as f32;
                        if nx * nx + ny * ny <= 1.15 {
                            // Lit from the upper left, shaded low right.
                            let c = if dx + dy > r / 2 { snow_s } else { snow };
                            cv.put(cx + dx, cy + dy, c);
                        }
                    }
                }
            };
            if !melt {
                ball(&mut cv, CX, FEET - 4, 4, 1.0);
                ball(&mut cv, CX, FEET - 10, 3, 1.0);
                ball(&mut cv, CX, FEET - 15, 2, 1.0);
                // Hat.
                cv.row(CX - 3, CX + 3, FEET - 17, coal);
                cv.row(CX - 2, CX + 2, FEET - 18, coal);
                cv.row(CX - 2, CX + 2, FEET - 19, coal);
                cv.row(CX - 2, CX + 2, FEET - 20, coal);
                // Face.
                cv.put(CX - 1, FEET - 16, coal);
                cv.put(CX + 1, FEET - 16, coal);
                cv.put(CX + 2, FEET - 15, carrot);
                cv.put(CX + 3, FEET - 15, carrot);
                // Scarf.
                cv.row(CX - 2, CX + 2, FEET - 13, scarf);
                cv.col(CX + 2, FEET - 12, FEET - 10, scarf);
                // Buttons and arms.
                cv.put(CX, FEET - 10, coal);
                cv.put(CX, FEET - 8, coal);
                cv.put(CX - 4, FEET - 11, stick);
                cv.put(CX - 5, FEET - 12, stick);
                cv.put(CX - 6, FEET - 13, stick);
                cv.put(CX + 4, FEET - 11, stick);
                cv.put(CX + 5, FEET - 12, stick);
                cv.put(CX + 6, FEET - 12, stick);
            } else {
                ball(&mut cv, CX, FEET - 3, 4, 0.75);
                ball(&mut cv, CX + 1, FEET - 8, 3, 0.8);
                ball(&mut cv, CX + 2, FEET - 12, 2, 0.9);
                cv.put(CX + 1, FEET - 13, coal);
                cv.put(CX + 3, FEET - 13, coal);
                cv.put(CX + 4, FEET - 12, carrot);
                cv.row(CX - 1, CX + 3, FEET - 10, scarf);
                cv.put(CX + 4, FEET - 8, stick);
                cv.put(CX + 5, FEET - 7, stick);
            }
            ground = Some((CX - 4, CX + 4));
        }
        // ---- B252 stage C: the activities' things ------------------------------
        PROP_FRISBEE => {
            // A disc in flight (the sim lifts it): a flat bright ellipse.
            let d = [palette::rgb(0xf2, 0x5a, 0x2a), palette::rgb(0x3a, 0xc8, 0xe8), palette::rgb(0xf0, 0xe0, 0x3a)][tone as usize % 3];
            cv.row(CX - 1, CX + 1, FEET - 1, palette::shade(d, 1.2));
            cv.row(CX - 2, CX + 2, FEET, d);
        }
        PROP_TENNIS_BALL => {
            let y = palette::rgb(0xd8, 0xf0, 0x3a);
            cv.row(CX, CX + 1, FEET - 1, y);
            cv.row(CX, CX + 1, FEET, palette::shade(y, 0.8));
        }
        PROP_FOOTBALL => {
            // A ball loose on the grass or in the air: white with dark patches.
            let w = palette::rgb(0xf6, 0xf6, 0xf0);
            let k = palette::rgb(0x30, 0x30, 0x34);
            cv.row(CX - 1, CX + 1, FEET - 2, w);
            cv.row(CX - 1, CX + 1, FEET - 1, w);
            cv.row(CX - 1, CX + 1, FEET, palette::shade(w, 0.8));
            cv.put(CX + (frame as i32 % 2), FEET - 1, k);
        }
        PROP_DUCK | PROP_DUCK_DABBLE => {
            // A mallard on the water: green head, white collar, brown breast,
            // grey back, the tail up; dabbling, the tail is all that shows.
            let swim = [
                ".......GG.",
                "......GGGY",
                "......WG..",
                ".TgggBBB..",
                "..gggBB...",
            ];
            let bob = [
                ".......GG.",
                "......GGGY",
                ".TgggWBB..",
                "..gggBBB..",
                "..........",
            ];
            let dabble = [
                "....T.....",
                "...gg.....",
                "..ggggB...",
                "...gggBB..",
            ];
            let art: &[&str] = if prop == PROP_DUCK_DABBLE { &dabble } else if frame % 2 == 0 { &swim } else { &bob };
            let h = art.len() as i32;
            paint(&mut cv, CX - 5, FEET - h + 1, art, |ch| {
                Some(match ch {
                    'G' => palette::rgb(0x1e, 0x6a, 0x3a),
                    'Y' => palette::rgb(0xe8, 0xc0, 0x30),
                    'W' => palette::rgb(0xf4, 0xf4, 0xee),
                    'B' => palette::rgb(0x7a, 0x4a, 0x34),
                    'g' => palette::rgb(0x9a, 0x9a, 0x94),
                    'T' => palette::rgb(0x2a, 0x2a, 0x30),
                    _ => return None,
                })
            });
            // A ripple on the water round it.
            let rip = palette::rgb(0xc8, 0xe0, 0xf0);
            cv.put(CX - 6, FEET + 1, rip);
            cv.put(CX + 4, FEET + 1, rip);
        }
        PROP_ICE_CART => {
            // An ice-cream cart in front of the vendor: a white box on two
            // wheels with a pink band and cones on top, a striped parasol
            // over vendor and cart.
            let body = palette::rgb(0xf4, 0xf2, 0xec);
            let band = palette::rgb(0xe8, 0x6a, 0x9a);
            let dark = palette::rgb(0x2c, 0x2c, 0x32);
            let (x0, x1) = (CX + 2, CX + 12);
            for y in FEET - 9..=FEET - 2 {
                cv.row(x0, x1, y, if y == FEET - 9 { palette::shade(body, 1.05) } else { body });
                cv.put(x1, y, palette::shade(body, 0.8));
            }
            cv.row(x0, x1, FEET - 6, band);
            cv.row(x0, x1, FEET - 5, band);
            for k in 0..3 {
                cv.put(x0 + 2 + k * 3, FEET - 10, [palette::rgb(0xf6, 0xc0, 0xd0), palette::rgb(0xf8, 0xf2, 0xe0), palette::rgb(0x8a, 0x58, 0x36)][k as usize]);
            }
            cv.row(x0 + 1, x0 + 2, FEET - 1, dark);
            cv.row(x1 - 2, x1 - 1, FEET - 1, dark);
            cv.row(x0 + 1, x0 + 2, FEET, dark);
            cv.row(x1 - 2, x1 - 1, FEET, dark);
            // The parasol.
            let pole = palette::rgb(0x8c, 0x94, 0x9a);
            cv.col(x0 + 5, FEET - 22, FEET - 10, pole);
            for (r, half) in [(FEET - 24, 3), (FEET - 23, 6), (FEET - 22, 8)] {
                for x in x0 + 5 - half..=x0 + 5 + half {
                    cv.put(x, r, if (x / 2) % 2 == 0 { palette::rgb(0xe8, 0x4a, 0x5a) } else { palette::rgb(0xf6, 0xf2, 0xe8) });
                }
            }
            ground = Some((x0, x1));
        }
        PROP_BALLOONS => {
            // A bunch of balloons on strings from a child's hand.
            let cols = [palette::rgb(0xe8, 0x3a, 0x4a), palette::rgb(0x3a, 0x8a, 0xe8), palette::rgb(0xf0, 0xd0, 0x30)];
            let string = palette::rgb(0xd8, 0xd8, 0xd0);
            let hand = (CX + 4, FEET - 7);
            let tops = [(CX + 2, FEET - 19), (CX + 5, FEET - 21), (CX + 7, FEET - 18)];
            for (k, &(bx, by)) in tops.iter().enumerate() {
                let c = cols[(k + tone as usize) % 3];
                let up = if frame % 2 == 1 && k == 1 { 1 } else { 0 };
                for (dx, dy) in [(0, -1), (-1, 0), (0, 0), (1, 0), (0, 1)] {
                    cv.put(bx + dx, by + dy - up, c);
                }
                cv.put(bx - 1, by - 1 - up, palette::shade(c, 1.3));
                let n = (hand.1 - by - 2).max(1);
                for i in 0..n {
                    let t = i as f32 / n as f32;
                    cv.put(bx + ((hand.0 - bx) as f32 * t).round() as i32, by + 2 + i, string);
                }
            }
            outline = false;
        }
        PROP_GUITAR_CASE => {
            // The busker's case open on the ground, coins in its red lining.
            let case = palette::rgb(0x2a, 0x26, 0x24);
            let lining = palette::rgb(0xa8, 0x24, 0x34);
            for y in FEET - 2..=FEET {
                cv.row(CX + 5, CX + 12, y, case);
            }
            cv.row(CX + 6, CX + 11, FEET - 1, lining);
            cv.put(CX + 7, FEET - 1, palette::rgb(0xf0, 0xc8, 0x40));
            cv.put(CX + 10, FEET - 1, palette::rgb(0xd8, 0xd8, 0xd0));
            cv.row(CX + 5, CX + 12, FEET - 4, case);
            cv.put(CX + 5, FEET - 3, case);
            ground = Some((CX + 5, CX + 12));
        }
        PROP_CAKE => {
            // A folding table with a birthday cake, candles lit, and cups.
            let top = palette::rgb(0xf0, 0xf0, 0xea);
            let leg = palette::rgb(0x8c, 0x94, 0x9a);
            cv.row(CX - 5, CX + 5, FEET - 7, top);
            cv.row(CX - 5, CX + 5, FEET - 6, palette::shade(top, 0.8));
            for x in [CX - 4, CX + 4] {
                cv.col(x, FEET - 5, FEET, leg);
            }
            let cake = palette::rgb(0xf6, 0xc8, 0xd8);
            cv.row(CX - 2, CX + 1, FEET - 9, cake);
            cv.row(CX - 2, CX + 1, FEET - 8, palette::rgb(0xd8, 0x8a, 0xa8));
            cv.put(CX - 1, FEET - 10, palette::rgb(0xf8, 0xf8, 0xf0));
            cv.put(CX + 1, FEET - 10, palette::rgb(0xf8, 0xf8, 0xf0));
            cv.put(CX - 1, FEET - 11, palette::rgb(0xff, 0xc8, 0x40));
            cv.put(CX + 1, FEET - 11, palette::rgb(0xff, 0xc8, 0x40));
            cv.put(CX + 3, FEET - 8, palette::rgb(0x3a, 0x8a, 0xe8));
            cv.put(CX - 4, FEET - 8, palette::rgb(0xe8, 0x3a, 0x4a));
            ground = Some((CX - 5, CX + 5));
        }
        PROP_CHICKEN | PROP_CHICKEN_PECK => {
            // A white hen: red comb, yellow beak and legs, a brown wing.
            let up = [
                "....RR.",
                "....WWY",
                ".T..WW.",
                "TWWWWW.",
                "WWbbWW.",
                ".WWWW..",
                "..y.y..",
            ];
            let peck = [
                ".......",
                ".T.....",
                "TWWWW..",
                "WWbbWWR",
                ".WWWWWY",
                "..y.y..",
            ];
            let art: &[&str] = if prop == PROP_CHICKEN { &up } else { &peck };
            let h = art.len() as i32;
            let col = |ch: char| {
                Some(match ch {
                    'W' => palette::rgb(0xf4, 0xf0, 0xe6),
                    'T' => palette::rgb(0xd8, 0xd2, 0xc4),
                    'b' => palette::rgb(0xb8, 0x8a, 0x5a),
                    'R' => palette::rgb(0xd8, 0x30, 0x2a),
                    'Y' | 'y' => palette::rgb(0xf0, 0xb0, 0x2a),
                    _ => return None,
                })
            };
            paint(&mut cv, CX - 3, FEET - h + 1, art, col);
        }
        PROP_CRITTER_A | PROP_CRITTER_B => {
            // A round burrow critter of our own: rust coat with dark bands,
            // big pale eyes, stubby ears; the hop frame is lifted off the
            // ground with its feet tucked.
            let sit = [
                "..d...d..",
                "..OO.OO..",
                ".OOOOOOO.",
                "OOEkOEkOO",
                "OdOOOOOdO",
                "OOddOddOO",
                ".OOOOOOO.",
                "..f...f..",
            ];
            let art: &[&str] = &sit;
            let h = art.len() as i32;
            let col = |ch: char| {
                Some(match ch {
                    'O' => palette::rgb(0xc8, 0x6a, 0x2e),
                    'd' => palette::rgb(0x6a, 0x34, 0x1a),
                    'E' => palette::rgb(0xf6, 0xf0, 0xd8),
                    'k' => palette::rgb(0x1a, 0x14, 0x14),
                    'f' => palette::rgb(0x4a, 0x2a, 0x18),
                    _ => return None,
                })
            };
            paint(&mut cv, CX - 4, FEET - h + 1, art, col);
            if prop == PROP_CRITTER_B {
                cv.lift(4);
            }
            ground = Some((CX - 3, CX + 3));
        }
        PROP_SPARKLE => {
            // A burst of gold: four-point stars of three sizes round a
            // bright core, above the head.
            let gold = palette::rgb(0xff, 0xd8, 0x40);
            let pale = palette::rgb(0xff, 0xf6, 0xc0);
            let star = |cv: &mut Canvas, x: i32, y: i32, r: i32| {
                for d in -r..=r {
                    cv.put(x + d, y, gold);
                    cv.put(x, y + d, gold);
                }
                cv.put(x, y, pale);
            };
            star(&mut cv, CX, FEET - 20, 3);
            star(&mut cv, CX - 6, FEET - 17, 2);
            star(&mut cv, CX + 6, FEET - 19, 2);
            star(&mut cv, CX - 3, FEET - 24, 1);
            star(&mut cv, CX + 4, FEET - 25, 1);
            star(&mut cv, CX + 8, FEET - 13, 1);
            star(&mut cv, CX - 8, FEET - 11, 1);
            outline = false;
        }
        PROP_ROD => {
            // A rod held out over the water, its line hanging to a float.
            let cane = palette::rgb(0x8a, 0x6a, 0x3a);
            for k in 0..9 {
                cv.put(CX + 4 + k, FEET - 9 - k * 6 / 8, cane);
            }
            for y in FEET - 15..=FEET - 2 {
                cv.put(CX + 13, y, palette::rgb(0xd8, 0xd8, 0xd0));
            }
            cv.put(CX + 13, FEET - 1, palette::rgb(0xe0, 0x30, 0x30));
            outline = false;
        }
        PROP_SWORD => {
            // A blade up and forward from the hand, a crossguard.
            let steel = palette::rgb(0xd8, 0xdc, 0xe4);
            for k in 0..8 {
                cv.put(CX + 4 + k / 2, FEET - 10 - k, steel);
            }
            cv.put(CX + 3, FEET - 9, palette::rgb(0x8a, 0x6a, 0x3a));
            cv.row(CX + 2, CX + 5, FEET - 10, palette::rgb(0xc8, 0xa0, 0x3a));
        }
        PROP_STAFF => {
            // A tall wooden staff with a glowing blue stone at the top.
            let wood = palette::rgb(0x7a, 0x5a, 0x34);
            cv.col(CX + 5, FEET - 18, FEET, wood);
            let stone = palette::rgb(0x7a, 0xd8, 0xff);
            cv.row(CX + 4, CX + 6, FEET - 20, stone);
            cv.col(CX + 5, FEET - 21, FEET - 19, stone);
        }
        PROP_PIKE => {
            // A sentry's pike: a long shaft, a steel head.
            cv.col(CX + 5, FEET - 22, FEET, palette::rgb(0x6a, 0x4e, 0x30));
            cv.col(CX + 5, FEET - 25, FEET - 23, palette::rgb(0xd0, 0xd4, 0xdc));
            cv.put(CX + 4, FEET - 23, palette::rgb(0xd0, 0xd4, 0xdc));
            cv.put(CX + 6, FEET - 23, palette::rgb(0xd0, 0xd4, 0xdc));
        }
        _ => return None,
    }
    if let Some((x0, x1)) = ground {
        for x in x0..=x1 {
            cv.put(x, FEET + 1, palette::rgb(0x2a, 0x2a, 0x2c));
        }
    }
    Some(cv.finish(outline, false))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_codes_are_the_ones_the_sim_sends() {
        // `sim::people::Prop::to_u8` (checked on its side, too).
        let want = [
            (PROP_DOG_SNIFF, 15),
            (PROP_FOX, 16),
            (PROP_FOX_STILL, 17),
            (PROP_PIGEON, 18),
            (PROP_PIGEON_PECK, 19),
            (PROP_PIGEON_FLY_A, 20),
            (PROP_PIGEON_FLY_B, 21),
            (PROP_BIKE_A, 22),
            (PROP_BIKE_B, 23),
            (PROP_GOAL, 24),
            (PROP_HOOP, 25),
            (PROP_BASKETBALL, 26),
            (PROP_LADDER, 27),
            (PROP_CAN, 28),
            (PROP_BUCKET, 29),
        ];
        for (c, n) in want {
            assert_eq!(c, n);
        }
    }

    #[test]
    fn every_little_prop_has_a_picture() {
        for p in PROP_DOG_SNIFF..=PROP_BUCKET {
            for frame in 0..2 {
                for mirror in [false, true] {
                    let s = prop(p, 0, frame, mirror).unwrap_or_else(|| panic!("prop {p} has no sprite"));
                    assert!(s.w >= 4 && s.h >= 4, "prop {p} is {}x{}", s.w, s.h);
                    assert!(s.h <= 38, "prop {p} is {} tall", s.h);
                }
            }
        }
    }

    #[test]
    fn the_animals_are_small_and_the_kit_is_person_sized() {
        let fox = prop(PROP_FOX, 0, 0, false).unwrap();
        let pigeon = prop(PROP_PIGEON, 0, 0, false).unwrap();
        let bike = prop(PROP_BIKE_A, 0, 0, false).unwrap();
        let hoop = prop(PROP_HOOP, 0, 0, false).unwrap();
        // A person is 18 px; a fox comes to about a third of that, a pigeon a
        // fifth, a cyclist is as tall as a walker, a hoop taller.
        assert!((6..=12).contains(&(fox.ay + 1)), "fox {}", fox.ay + 1);
        assert!((4..=8).contains(&(pigeon.ay + 1)), "pigeon {}", pigeon.ay + 1);
        assert!((16..=24).contains(&(bike.ay + 1)), "bike {}", bike.ay + 1);
        assert!(hoop.ay + 1 >= 24, "hoop {}", hoop.ay + 1);
    }

    #[test]
    fn the_two_frames_of_a_trot_and_a_pedal_differ() {
        let a = prop(PROP_FOX, 0, 0, false).unwrap();
        let b = prop(PROP_FOX, 0, 1, false).unwrap();
        assert!(a.px != b.px, "the fox's frames are identical");
        // B210: every crank and spoke position, the blur and the foot down differ.
        use crate::gait::{BIKE_FOOT_DOWN, BIKE_FRAMES};
        let all: Vec<_> = (0..BIKE_FRAMES).map(|k| prop(PROP_BIKE_A, 0, k, false).unwrap().px).collect();
        for i in 0..BIKE_FRAMES {
            for j in i + 1..BIKE_FRAMES {
                assert!(all[i] != all[j], "the cyclist's frames {i} and {j} are identical");
            }
        }
        let _ = BIKE_FOOT_DOWN;
    }
}
