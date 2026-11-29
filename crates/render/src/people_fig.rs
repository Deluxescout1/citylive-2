//! B158/D143: the figure's animation art. One sprite per (kind, frame, coat,
//! child, view); the frame is chosen by `people::anim_frame` (distance walked
//! for a walk cycle, a per-person timed script for everything else).
//!
//! Everything is drawn on the same [`Canvas`] as before (so the outline and the
//! ground shadow come from the shape), but the limbs are now lines from a joint
//! to a hand or a foot, so a pose is a list of coordinates and a frame is one
//! more row in a table, not a new drawing.

use crate::framebuffer::Sprite;
use crate::palette::{self, Color, pal};
use crate::gait::{self, Build};
use crate::people::{
    K_AIM, K_BAG, K_BOX, K_BUSK, K_CARRY, K_CHAT, K_CLAP, K_CUFF, K_CUFFED, K_DANCE, K_DRIBBLE, K_EAT, K_FEED, K_HANDS_UP, K_HOE, K_KICK, K_LIE,
    K_MOW, K_OBJECT, K_PICNIC, K_PLAY, K_PUSH, K_RACKET, K_RUN, K_SCRUB, K_SELL, K_SHOVEL, K_SIT,
    K_SIT_CHAIR, K_SIT_GROUND, K_SIT_STEP, K_SIT_WALL, K_SITDOWN, K_SKATE, K_SLIDE, K_SQUEEGEE, K_STAND,
    K_SWEEP, K_SWING, K_THROW, K_WALK, K_WATER, K_WAVE, K_WORK, K_YOGA, TONES, TONE_POLICE, coat, hair, is_elder, skin,
    trousers,
};
use crate::people_art::{Canvas, CX, FEET};

const SHOE: Color = palette::rgb(0x2a, 0x24, 0x24);

/// Points of a line from (x0,y0) to (x1,y1), both ends included.
fn pts(x0: i32, y0: i32, x1: i32, y1: i32) -> Vec<(i32, i32)> {
    let n = (x1 - x0).abs().max((y1 - y0).abs()).max(1);
    (0..=n)
        .map(|i| {
            let t = i as f32 / n as f32;
            (
                x0 + ((x1 - x0) as f32 * t).round() as i32,
                y0 + ((y1 - y0) as f32 * t).round() as i32,
            )
        })
        .collect()
}

/// One leg's state in a walk or run cycle: where the foot is (dx from the hip)
/// and how far off the ground, for the leg at cycle phase `ph` (0..1). The stance
/// runs the foot from the front to the back; the swing brings it round, lifted.
fn leg_state(ph: f32, stride: f32, lift: f32) -> (i32, i32) {
    let ph = ph.rem_euclid(1.0);
    if ph < 0.5 {
        ((stride * (1.0 - 4.0 * ph)).round() as i32, 0)
    } else {
        let u = (ph - 0.5) * 2.0;
        (
            (stride * (-1.0 + 2.0 * u)).round() as i32,
            (lift * (std::f32::consts::PI * u).sin()).round() as i32,
        )
    }
}

/// B210: the legs of one walk or run frame: each leg's foot offset from its
/// hip (+ ahead) and lift in pixels, the body's bob (rows lower) and hop (rows
/// off the ground).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LegPose {
    pub near: (i32, i32),
    pub far: (i32, i32),
    pub bob: i32,
    pub hop: i32,
}

/// B210: who walks (the stride follows the body).
pub fn build_of(child: bool, elder: bool) -> Build {
    if child {
        Build::Child
    } else if elder {
        Build::Elder
    } else {
        Build::Adult
    }
}

/// B210: frame `f` of the eight-frame walk. The near leg strikes the ground at
/// the start of the cycle, the far leg half a cycle later; each foot is planted
/// for 60 % of the cycle and swept back at the ground's own speed
/// (`gait::stance_half_px`), so with the frame chosen from the distance walked
/// a planted foot stays on its spot. The body is lowest in double support
/// (both feet down) and highest as one leg passes the other.
pub fn walk_pose(f: usize, b: Build) -> LegPose {
    let n = gait::WALK_FRAMES;
    let ph = gait::frame_phase(f % n, n);
    let half = gait::stance_half_px(gait::walk_cycle_tiles(b), gait::WALK_STANCE);
    // B210: a clear knee lift on the swing (the stance length is fixed by the
    // ground, so the swing is where the step reads at 18 px).
    let lift = match b {
        Build::Adult => 3.0,
        _ => 2.0,
    };
    let leg = |p: f32| {
        let (dx, l) = gait::leg_at(p, half, gait::WALK_STANCE, lift);
        (dx.round() as i32, l.round() as i32)
    };
    let near = leg(ph);
    let far = leg(ph + 0.5);
    // Double support: both feet down.
    let both = near.1 == 0 && far.1 == 0 && ph.rem_euclid(0.5) < 0.5 * (2.0 * gait::WALK_STANCE - 1.0) + 0.0625;
    let bob = if both { 1 } else { 0 };
    // A child skips a little on the passing frames.
    let hop = if b == Build::Child && !both && f % 4 == 2 { 1 } else { 0 };
    LegPose { near, far, bob, hop }
}

/// B210: frame `f` of the six-frame run: a short stance (38 %) locked to the
/// ground, a long swing that kicks up behind and reaches forward, and the two
/// frames in each cycle with neither foot down lifted off the ground.
pub fn run_pose(f: usize) -> LegPose {
    let n = gait::RUN_FRAMES;
    let ph = gait::frame_phase(f % n, n);
    let half = gait::stance_half_px(gait::RUN_CYCLE_TILES, gait::RUN_STANCE);
    let leg = |p: f32| {
        let p = p.rem_euclid(1.0);
        let (dx, l) = gait::leg_at(p, half, gait::RUN_STANCE, 3.0);
        // The swing leg reaches past the stance's ends (heel up behind, knee
        // forward): it is in the air, so it may.
        let dx = if p >= gait::RUN_STANCE {
            let u = (p - gait::RUN_STANCE) / (1.0 - gait::RUN_STANCE);
            dx - 2.0 * (std::f32::consts::TAU * u).sin()
        } else {
            dx
        };
        (dx.round() as i32, l.round() as i32)
    };
    let near = leg(ph);
    let far = leg(ph + 0.5);
    let flight = near.1 > 0 && far.1 > 0;
    LegPose { near, far, bob: if !flight && (near.1 == 0 || far.1 == 0) && f % 3 == 0 { 1 } else { 0 }, hop: if flight { 2 } else { 0 } }
}

/// B210: how far the hand carrying a bag swings on walk frame `f` (a third of
/// a free arm's swing: the weight hangs straight). Shared with the bag sprite.
pub fn bag_swing(f: usize) -> i32 {
    let p = walk_pose(f, Build::Adult);
    -((p.near.0 as f32 * 0.3).round() as i32)
}

/// What the head does this frame.
#[derive(Clone, Copy, Default)]
struct Head {
    /// Rows down (nod, reading) or up (laughing, drinking).
    dy: i32,
    /// Columns forward (a stoop, a head turned to look).
    dx: i32,
    /// 0 two eyes (looking along the way), 1 one eye on the far side (turned to
    /// a friend), 2 eyes shut or hidden.
    eyes: u8,
    /// A laughing mouth.
    mouth: bool,
}

/// One figure. `kind` is the pose code with the work variants past `K_OBJECT`;
/// `frame` runs 0..`kind_frames(kind)`; `away` is the back view (walking up the
/// screen): no face, all hair.
pub fn figure_view(kind: u8, tone: u8, frame: usize, child: bool, mirror: bool, away: bool) -> Sprite {
    if kind == K_OBJECT {
        let mut s = Sprite::new(1, 1);
        s.set_anchor(0, 0);
        return s;
    }
    if kind == K_LIE {
        return lying_view(tone, frame, child, mirror);
    }
    let mut cv = Canvas::new(mirror);
    let c = coat(tone);
    let c_dark = palette::shade(c, 0.74);
    let c_lit = palette::shade(c, 1.14);
    let sk = skin(tone);
    let sk_d = palette::shade(sk, 0.86);
    let hr = hair(tone);
    let tn = tone as usize % TONES;
    let bride = tn == 10;
    let hat_tone = matches!(tn, 8 | 9) && !child;
    let band = tn == 14 && !child;
    let police = tn == TONE_POLICE as usize && !child;
    let elder = is_elder(tone) && !child;
    let lg = if bride { palette::shade(c, 0.9) } else { trousers(tone) };
    let hr = if bride { palette::rgb(0xe8, 0xe6, 0xe2) } else { hr };
    let (hh, th, lh, hw) = if child { (4, 4, 4, 1) } else { (5, 7, 6, 2) };
    let lw = if child { 1 } else { 2 };
    // B252: a yoga class's fourth pose is seated, cross-legged on the mat.
    let yoga_sit = kind == K_YOGA && frame % 4 == 3;
    let sitting = matches!(kind, K_SIT | K_SIT_CHAIR | K_SIT_STEP | K_SIT_WALL | K_SIT_GROUND | K_PICNIC | K_SWING | K_SLIDE)
        || yoga_sit
        || (kind == K_SITDOWN && frame % 4 == 3);
    let drop = if sitting { if child { 1 } else { 3 } } else { 0 };
    // B210: how far the whole seated body sits below a bench's height: a step
    // is lower, the ground lowest (the hips on the ground, the legs out).
    let sink = match kind {
        K_SIT_STEP => if child { 1 } else { 2 },
        K_SIT_GROUND | K_PICNIC | K_SLIDE => if child { 2 } else { 4 },
        K_YOGA if yoga_sit => if child { 2 } else { 4 },
        _ => 0,
    };
    let t_shirt = tn % 3 == 1 && !bride && !hat_tone && !band && !police;
    let eye = palette::rgb(0x24, 0x1c, 0x1c);
    let paper = palette::rgb(0xf2, 0xee, 0xe4);
    let dark = palette::rgb(0x2a, 0x2c, 0x38);

    // ---- the frame's numbers ------------------------------------------------
    // Defaults are a person standing: no bob, legs side by side.
    let mut bob = 0; // torso and head lower, the legs shorten
    let mut hop = 0; // the whole figure off the ground
    let mut head = Head::default();
    let mut torso_dx = 0; // the body leans forward (or back)
    // Each leg: (hip column, foot dx, lift). Far leg first.
    let mut legs: [(i32, i32, i32); 2] = [(CX - hw, 0, 0), (CX + 1, 0, 0)];
    let mut wide = false;
    let stride = if child { 2.0 } else if elder { 2.0 } else { 3.0 };
    let swing = if child { 1.0 } else if elder { 1.0 } else { 2.0 };
    let mut walking = false;
    // B158b: a runner's arms are bent at the elbow, not swinging straight.
    let mut running = false;
    // Arms: (hand x, hand y) of the far and near arm, relative to the shoulder
    // column (lx/rx) and the torso top (tt); `None` hangs.
    let mut far_hand: Option<(i32, i32)> = None;
    let mut near_hand: Option<(i32, i32)> = None;
    // Carried or held things, drawn with the arms.
    let mut phone = false;
    let mut cup = false;
    let mut food = false;
    let mut book = false;
    let mut tool: Option<(i32, i32, i32, i32, u8)> = None; // handle from (x,y) to (x,y), head kind
    let mut cane = elder && matches!(kind, K_WALK | K_STAND | K_CHAT);
    let mut plank = false;
    let mut squeegee: Option<(i32, i32)> = None;
    let mut sponge: Option<(i32, i32)> = None;
    // B252 stage C: the activities' things.
    // A racket's head, from the near hand (columns, rows).
    let mut racket: Option<(i32, i32)> = None;
    // A skateboard under the feet: 1 on the ground, 2 up with the ollie.
    let mut board = 0u8;
    // A swing: how far forward the body has swung (columns) and risen (rows).
    let mut on_swing: Option<(i32, i32)> = None;
    // A blanket (or a yoga mat) under the body.
    let mut blanket: Option<Color> = None;
    let mut guitar = false;
    // A broom's bristles, columns forward of the hand.
    let mut broom: Option<i32> = None;
    let mut mower = false;
    let mut cone = false;
    // Crumbs in the air: 1 just thrown, 2 further out and falling.
    let mut crumbs = 0u8;
    // A basketball in (or bouncing from) the hand: (column, row) in canvas cells.
    let mut held_ball: Option<(i32, i32)> = None;
    // The bench behind a body sitting down on it.
    let mut bench_behind = false;
    // B124: a sidearm in the hands, or a pair of cuffs.
    let mut sidearm = false;
    let mut cuffs = false;

    let f = frame;
    let picnic_rug = [
        palette::rgb(0xc8, 0x3a, 0x3a),
        palette::rgb(0x3a, 0x6a, 0xc0),
        palette::rgb(0xe0, 0xb0, 0x30),
        palette::rgb(0x4a, 0x9a, 0x6a),
    ][(tone as usize / 2) % 4];
    match kind {
        K_WALK | K_CARRY | K_PUSH | K_BAG | K_BOX | K_MOW => {
            walking = true;
            // B210: an eight-frame walk, the feet locked to the ground (stance
            // 60 %, swing 40 %), from `walk_pose`.
            let wp = walk_pose(f, build_of(child, elder));
            let (a, b) = (wp.near, wp.far);
            legs = [(CX - 1, b.0, b.1), (CX, a.0, a.1)];
            bob = wp.bob;
            if child {
                hop = wp.hop;
            }
            // Arms swing against the legs, as far as the feet go.
            let sw = |d: i32| -((d as f32 * 1.0).round() as i32).clamp(-2, 2);
            match kind {
                K_CARRY => plank = true,
                K_PUSH => {
                    far_hand = Some((hw + 2, 4));
                    near_hand = Some((hw + 2, 4));
                }
                K_MOW => {
                    // Both hands on the mower's handle, leaning into it.
                    far_hand = Some((hw + 2, 5));
                    near_hand = Some((hw + 2, 5));
                    torso_dx = 1;
                    mower = true;
                }
                K_BOX => {
                    // Both forearms forward under the box at the chest.
                    far_hand = Some((hw + 1, 3));
                    near_hand = Some((hw + 1, 3));
                }
                K_BAG => {
                    // The near hand holds the bag: a short swing, the arm
                    // straight with the weight; the free arm swings as usual.
                    far_hand = Some((sw(b.0), (alen_of(th) - 1 - (sw(b.0).abs() / 2)) as i32));
                    near_hand = Some((bag_swing(f), alen_of(th) - 1));
                }
                _ => {
                    far_hand = Some((sw(b.0), (alen_of(th) - 1 - (sw(b.0).abs() / 2)) as i32));
                    near_hand = Some((sw(a.0), (alen_of(th) - 1 - (sw(a.0).abs() / 2)) as i32));
                }
            }
            if elder {
                head.dx = 1;
                head.dy = 1;
            }
        }
        K_RUN => {
            // B158b/B210: a jog — six frames, the planted foot locked to the
            // ground (stance 38 %), two frames in the air, arms bent and driving.
            walking = true;
            running = true;
            let rp = run_pose(f);
            let (a, b) = (rp.near, rp.far);
            legs = [(CX - 1, b.0, b.1), (CX, a.0, a.1)];
            hop = rp.hop;
            bob = rp.bob;
            // The hands drive past the ribs, opposite the legs, held high.
            let sw = |d: i32| -((d as f32 * 0.8).round() as i32).clamp(-2, 2);
            near_hand = Some((sw(a.0), 2));
            far_hand = Some((sw(b.0), 2));
        }
        K_STAND => match f % 8 {
            0 => {}
            1 => {
                // Weight onto one hip: the near leg takes it, the foot goes out.
                legs[1].1 = 1;
                legs[0].1 = -1;
                bob = 1;
                near_hand = Some((1, alen_of(th) - 2));
            }
            2 => head = Head { dx: 1, eyes: 0, ..Head::default() },
            3 => {
                // A hand on the hip.
                near_hand = Some((2, 3));
            }
            4 => {
                phone = true;
                head.dy = 1;
                near_hand = Some((hw - 1, 1));
            }
            5 => {
                phone = true;
                near_hand = Some((hw, 0));
                far_hand = Some((hw - 1, 2));
            }
            6 => {
                // B210: arms folded across the chest, weight on the far leg.
                near_hand = Some((-1, 3));
                far_hand = Some((hw + 2, 3));
                legs[0].1 = -1;
            }
            _ => {
                // B210: a look back over the shoulder, the far foot shifting.
                head = Head { dx: -1, eyes: 1, ..Head::default() };
                legs[0].1 = 1;
                far_hand = Some((-1, alen_of(th) - 2));
            }
        },
        K_CHAT => {
            head.eyes = 1;
            match f % 8 {
                0 => {}
                1 => near_hand = Some((2, -2)),
                2 => near_hand = Some((4, 1)),
                3 => head.dy = 1,
                4 => {
                    head = Head { dy: -1, eyes: 2, mouth: true, ..head };
                    bob = 1;
                }
                5 => near_hand = Some((1, -3)),
                6 => {
                    // B210: a shrug, both hands open at the waist.
                    near_hand = Some((3, 3));
                    far_hand = Some((-3, 3));
                    head.dy = -1;
                }
                _ => {
                    // B210: hand to the chin, listening.
                    near_hand = Some((1, -1));
                    head.dx = 1;
                }
            }
            if f % 8 == 1 || f % 8 == 2 {
                far_hand = Some((-1, 4));
            }
        }
        K_PLAY => {
            match f % 6 {
                0 => {
                    near_hand = Some((3, -1));
                    far_hand = Some((-3, -1));
                }
                1 | 2 => {
                    let (a, b) = if f % 6 == 1 { (3, -3) } else { (-3, 3) };
                    let la = leg_state(if f % 6 == 1 { 0.0 } else { 0.5 }, stride, swing);
                    let lb = leg_state(if f % 6 == 1 { 0.5 } else { 0.0 }, stride, swing);
                    legs = [(CX - 1, lb.0, lb.1), (CX, la.0, la.1)];
                    near_hand = Some((a / 2 + 1, -1));
                    far_hand = Some((b / 2 - 1, 0));
                    torso_dx = 1;
                    bob = 1;
                }
                3 => {
                    // The kick: the near leg swings through, arms out.
                    legs = [(CX - 1, -1, 0), (CX, 5, 2)];
                    near_hand = Some((3, 0));
                    far_hand = Some((-3, 1));
                    torso_dx = -1;
                }
                4 => {
                    // The jump: arms up, knees tucked.
                    hop = 2;
                    legs = [(CX - 1, -1, 1), (CX, 1, 2)];
                    near_hand = Some((2, -3));
                    far_hand = Some((-2, -3));
                }
                _ => {
                    // The landing: low, arms out for balance.
                    bob = 2;
                    near_hand = Some((3, 1));
                    far_hand = Some((-3, 1));
                }
            }
            wide = false;
        }
        K_WAVE => {
            let k = f % 4;
            near_hand = Some(([-1, 0, 1, 0][k], -4));
            bob = [0, 0, 1, 0][k];
            head.dx = [0, 0, 0, 0][k];
        }
        K_SIT | K_SIT_CHAIR | K_SIT_STEP | K_SIT_WALL | K_SIT_GROUND | K_PICNIC => {
            if kind == K_PICNIC {
                blanket = Some(picnic_rug);
            }
            match f % 8 {
                0 => {}
                1 => {
                    torso_dx = -1;
                    head.dy = -1;
                }
                2 => {
                    cup = true;
                    head.dy = -1;
                    near_hand = Some((hw, 0));
                }
                3 => {
                    food = true;
                    near_hand = Some((hw, 0));
                    head.dy = 0;
                }
                4 => {
                    book = true;
                    head.dy = 1;
                    near_hand = Some((hw + 1, 2));
                    far_hand = Some((hw, 2));
                }
                5 => head.dx = 1,
                6 => {
                    // B210: leaning forward, elbows on the knees.
                    torso_dx = 1;
                    head.dy = 1;
                    near_hand = Some((hw + 1, 4));
                    far_hand = Some((hw, 4));
                }
                _ => {
                    // B210: on the phone, head down.
                    phone = true;
                    head.dy = 1;
                    near_hand = Some((hw - 1, 1));
                }
            }
        }
        K_WORK => {
            // Hammering at the frame: up, over, down, back. (tip, hand)
            let k = f % 4;
            wide = true;
            match k {
                0 => {
                    near_hand = Some((0, -2));
                    tool = Some((1, -8, 0, -2, 0));
                }
                1 => {
                    near_hand = Some((1, 0));
                    tool = Some((4, -5, 1, 0, 1));
                    bob = 1;
                }
                2 => {
                    near_hand = Some((2, 3));
                    tool = Some((4, 11, 2, 3, 2));
                    bob = 1;
                    head.dx = 1;
                }
                _ => {
                    near_hand = Some((1, 0));
                    tool = Some((3, -4, 1, 0, 1));
                }
            }
        }
        K_HOE | K_SHOVEL => {
            let k = f % 4;
            wide = true;
            let spade = kind == K_SHOVEL;
            let hk = if spade { 4 } else { 3 };
            match k {
                0 => {
                    near_hand = Some((1, -2));
                    tool = Some((2, -8, 1, -2, hk));
                    torso_dx = -1;
                }
                1 => {
                    near_hand = Some((2, 0));
                    tool = Some((5, -4, 2, 0, hk));
                    bob = 1;
                }
                2 => {
                    near_hand = Some((3, 3));
                    tool = Some((6, 11, 3, 3, hk));
                    bob = 1;
                    torso_dx = 1;
                    head.dy = 1;
                }
                _ => {
                    near_hand = Some((2, 3));
                    tool = Some((5, 8, 2, 3, if spade { 5 } else { 3 }));
                    bob = 1;
                }
            }
            far_hand = Some((2, 3));
        }
        K_WATER => {
            let k = f % 4;
            near_hand = Some((hw + 1, 3));
            far_hand = Some(([0, 1, 1, 0][k], 3));
            bob = [0, 0, 1, 1][k];
            head.dy = [0, 0, 1, 1][k];
        }
        K_SCRUB => {
            let k = f % 4;
            bob = 1;
            torso_dx = 1;
            near_hand = Some((hw + 2 + if k % 2 == 0 { 0 } else { 2 }, 4));
            sponge = Some((hw + 2 + if k % 2 == 0 { 0 } else { 2 }, 4));
            far_hand = Some((1, 4));
            head.dy = 1;
        }
        // B124: the arrest. Hands up: both arms straight up past the head.
        K_HANDS_UP => {
            let k = f as i32 % 2;
            far_hand = Some((0, -6 + k));
            near_hand = Some((k, -6));
            head.eyes = 0;
        }
        // Cuffed: both hands behind the back, the head a little down.
        K_CUFFED => {
            far_hand = Some((-1, 4));
            near_hand = Some((-2 * hw, 4));
            head.dy = 1 - f as i32 % 2;
            cuffs = true;
        }
        // Covering: both arms straight out at shoulder height, the sidearm in
        // the hands; a braced stance.
        K_AIM => {
            let k = f as i32 % 2;
            far_hand = Some((3, 1 + k));
            near_hand = Some((3, 1 + k));
            wide = true;
            sidearm = true;
        }
        // Cuffing: leaning in, both hands forward and low.
        K_CUFF => {
            let k = f as i32 % 2;
            far_hand = Some((3, 4 - k));
            near_hand = Some((3 + k, 4));
            torso_dx = 1;
            head.dy = 1;
            cuffs = true;
        }
        K_SQUEEGEE => {
            let k = f % 4;
            let x = [-1, 1, 3, 1][k];
            near_hand = Some((hw + x, -3 + (k as i32 % 2)));
            squeegee = Some((hw + x, -3 + (k as i32 % 2)));
            far_hand = Some((0, 2));
            wide = true;
        }
        K_KICK => {
            // B252: a kick: ready, step in, plant, strike, follow through,
            // recover. The kicking leg is the near one.
            match f % 6 {
                0 => {
                    bob = 1;
                    legs = [(CX - 1, -1, 0), (CX, 1, 0)];
                    near_hand = Some((2, 3));
                    far_hand = Some((-2, 3));
                }
                1 => {
                    legs = [(CX - 1, -2, 0), (CX, 2, 1)];
                    near_hand = Some((-1, 3));
                    far_hand = Some((2, 2));
                    torso_dx = 1;
                }
                2 => {
                    legs = [(CX - 1, 1, 0), (CX, -3, 2)];
                    near_hand = Some((3, 1));
                    far_hand = Some((-3, 1));
                }
                3 => {
                    legs = [(CX - 1, 0, 0), (CX, 5, 3)];
                    near_hand = Some((-2, 1));
                    far_hand = Some((3, 0));
                    torso_dx = -1;
                }
                4 => {
                    legs = [(CX - 1, 0, 0), (CX, 6, 6)];
                    near_hand = Some((-3, 0));
                    far_hand = Some((3, -1));
                    torso_dx = -1;
                    head.dy = -1;
                }
                _ => {
                    legs = [(CX - 1, -1, 0), (CX, 2, 1)];
                    near_hand = Some((1, 3));
                    far_hand = Some((-1, 3));
                    bob = 1;
                }
            }
        }
        K_THROW => {
            // B252: a throw (wind-up, release, follow through) and a catch.
            match f % 6 {
                0 => {
                    near_hand = Some((2, 3));
                    far_hand = Some((1, 3));
                    bob = 1;
                }
                1 => {
                    near_hand = Some((-3, 0));
                    far_hand = Some((2, 1));
                    torso_dx = -1;
                    legs = [(CX - 1, -2, 0), (CX, 2, 0)];
                }
                2 => {
                    near_hand = Some((3, -2));
                    far_hand = Some((-2, 2));
                    torso_dx = 1;
                    legs = [(CX - 1, -2, 0), (CX, 2, 0)];
                }
                3 => {
                    near_hand = Some((3, 3));
                    far_hand = Some((-2, 3));
                    bob = 1;
                    head.dy = 1;
                }
                4 => {
                    // Both hands up for the catch, up on the toes.
                    near_hand = Some((1, -4));
                    far_hand = Some((0, -4));
                    head.dy = -1;
                    hop = 1;
                }
                _ => {
                    near_hand = Some((2, 1));
                    far_hand = Some((1, 1));
                }
            }
        }
        K_RACKET => {
            // B252: tennis. The racket is in the near hand.
            match f % 6 {
                0 => {
                    bob = 1;
                    wide = true;
                    near_hand = Some((2, 2));
                    far_hand = Some((1, 2));
                    racket = Some((2, -3));
                }
                1 => {
                    legs = [(CX - 2, -2, 0), (CX + 1, 2, 1)];
                    near_hand = Some((2, 2));
                    racket = Some((2, -3));
                    bob = 1;
                }
                2 => {
                    near_hand = Some((-3, 1));
                    far_hand = Some((2, 2));
                    racket = Some((-3, -1));
                    torso_dx = -1;
                    legs = [(CX - 1, -2, 0), (CX, 2, 0)];
                }
                3 => {
                    near_hand = Some((3, 1));
                    far_hand = Some((-2, 2));
                    racket = Some((4, -1));
                    torso_dx = 1;
                    legs = [(CX - 1, -2, 0), (CX, 2, 0)];
                }
                4 => {
                    near_hand = Some((0, -3));
                    far_hand = Some((-2, 2));
                    racket = Some((-3, -2));
                    head.dx = 1;
                }
                _ => {
                    // The serve: the ball tossed from the far hand, the racket
                    // up behind the head.
                    far_hand = Some((1, -5));
                    near_hand = Some((-1, -3));
                    racket = Some((-2, -4));
                    head.dy = -1;
                }
            }
        }
        K_SWING => {
            // B252: on a swing: forward and up, back and up, legs out going
            // forward and tucked coming back, hands on the chains.
            let k = f % 6;
            let dx = [2, 4, 2, -2, -4, -2][k];
            let up = [0, 2, 0, 0, 2, 0][k];
            on_swing = Some((dx, up));
            near_hand = Some((1, -1));
            far_hand = Some((1, -1));
            head.dy = if k == 1 { -1 } else { 0 };
            head.mouth = k == 1;
        }
        K_SLIDE => {
            match f % 4 {
                0 => {
                    near_hand = Some((1, 4));
                    far_hand = Some((1, 4));
                }
                1 | 2 => {
                    near_hand = Some((1, -4));
                    far_hand = Some((-1, -4));
                    head = Head { dy: -1, mouth: true, ..Head::default() };
                }
                _ => {
                    near_hand = Some((2, 2));
                    far_hand = Some((2, 2));
                }
            }
        }
        K_SKATE => {
            // B252: side-on on the board: glide, push with the back foot,
            // crouch, ollie.
            board = 1;
            hop = 2;
            match f % 6 {
                0 | 1 => {
                    legs = [(CX - 2, -1, 0), (CX + 1, 1, 0)];
                    near_hand = Some((3, 1));
                    far_hand = Some((-3, 2));
                    bob = 1;
                    head.dx = if f % 6 == 1 { 1 } else { 0 };
                }
                2 => {
                    // The back foot down on the ground behind the board.
                    legs = [(CX - 1, 0, 0), (CX, -4, -2)];
                    near_hand = Some((1, 3));
                    far_hand = Some((2, 2));
                    torso_dx = 1;
                    bob = 1;
                }
                3 => {
                    legs = [(CX - 1, 0, 0), (CX, -2, -1)];
                    near_hand = Some((2, 3));
                    far_hand = Some((0, 3));
                    torso_dx = 1;
                }
                4 => {
                    bob = 2;
                    legs = [(CX - 2, -1, 0), (CX + 1, 1, 0)];
                    near_hand = Some((2, 2));
                    far_hand = Some((-2, 2));
                }
                _ => {
                    // In the air, knees up, the board with the feet.
                    board = 2;
                    hop = 5;
                    legs = [(CX - 2, -1, 1), (CX + 1, 1, 1)];
                    near_hand = Some((3, 0));
                    far_hand = Some((-3, 0));
                }
            }
        }
        K_EAT => {
            cone = true;
            match f % 4 {
                0 => near_hand = Some((hw, 1)),
                1 | 3 => {
                    near_hand = Some((hw - 1, -1));
                    head.dy = 1;
                    head.dx = 1;
                }
                _ => {
                    near_hand = Some((hw + 1, 2));
                    head.eyes = 1;
                    head.mouth = true;
                }
            }
        }
        K_DANCE => {
            match f % 6 {
                0 => {
                    near_hand = Some((2, -4));
                    far_hand = Some((-2, -4));
                }
                1 => {
                    torso_dx = 1;
                    near_hand = Some((3, 0));
                    far_hand = Some((-1, -3));
                    legs = [(CX - 2, -1, 0), (CX + 1, 1, 0)];
                }
                2 => {
                    hop = 1;
                    near_hand = Some((1, -4));
                    far_hand = Some((-1, -4));
                    head.mouth = true;
                    head.eyes = 2;
                }
                3 => {
                    torso_dx = -1;
                    near_hand = Some((1, -3));
                    far_hand = Some((-3, 0));
                    legs = [(CX - 2, -1, 0), (CX + 1, 1, 0)];
                }
                4 => {
                    legs = [(CX - 1, 0, 0), (CX, 1, 4)];
                    near_hand = Some((3, 2));
                    far_hand = Some((-3, 2));
                    bob = 1;
                }
                _ => {
                    near_hand = Some((1, 1));
                    far_hand = Some((2, 1));
                    head.mouth = true;
                }
            }
        }
        K_BUSK => {
            // B252: a guitar across the body: the near hand strums, the far
            // hand holds the neck, the head nods with the beat.
            guitar = true;
            let k = f % 4;
            near_hand = Some((-2, [4, 6, 5, 4][k]));
            far_hand = Some((-4, 1));
            head.dy = [0, 0, 1, 0][k];
            head.mouth = k >= 2;
            head.eyes = if k == 2 { 2 } else { 0 };
        }
        K_SWEEP => {
            let k = f % 4;
            broom = Some([0, 2, 4, 2][k]);
            near_hand = Some((1, 3));
            far_hand = Some((2, 1));
            torso_dx = 1;
            bob = if k == 2 { 1 } else { 0 };
            head.dy = 1;
        }
        K_YOGA => {
            blanket = Some(palette::rgb(0x8a, 0x5a, 0xb8));
            match f % 4 {
                0 => {
                    // Arms up, palms together.
                    near_hand = Some((-1, -5));
                    far_hand = Some((1, -5));
                    head.dy = -1;
                }
                1 => {
                    // The tree: one foot at the other knee, arms up.
                    legs = [(CX - 1, 0, 0), (CX, -2, 6)];
                    near_hand = Some((0, -5));
                    far_hand = Some((0, -5));
                }
                2 => {
                    // The warrior: a wide stance, arms out level.
                    legs = [(CX - 2, -4, 0), (CX + 1, 4, 0)];
                    near_hand = Some((5, 0));
                    far_hand = Some((-4, 0));
                    bob = 2;
                    head.dx = 1;
                }
                _ => {
                    // Seated, cross-legged, hands on the knees.
                    near_hand = Some((hw, 4));
                    far_hand = Some((0, 4));
                    head.eyes = 2;
                }
            }
        }
        K_FEED => {
            match f % 4 {
                0 => {
                    near_hand = Some((1, 4));
                    far_hand = Some((1, 4));
                    head.dy = 1;
                }
                1 => near_hand = Some((-2, 2)),
                2 => {
                    near_hand = Some((4, -1));
                    torso_dx = 1;
                    crumbs = 1;
                }
                _ => {
                    near_hand = Some((3, 2));
                    crumbs = 2;
                    head.dx = 1;
                }
            }
        }
        K_SITDOWN => {
            // B252: lowering onto the bench (played backwards: getting up).
            bench_behind = f % 4 != 3;
            match f % 4 {
                0 => {
                    bob = 1;
                    torso_dx = 1;
                    near_hand = Some((2, 3));
                }
                1 => {
                    bob = 2;
                    torso_dx = 1;
                    near_hand = Some((hw + 1, 5));
                    far_hand = Some((hw, 5));
                    head.dy = 1;
                }
                2 => {
                    bob = 3;
                    near_hand = Some((hw + 1, 4));
                    far_hand = Some((-1, 4));
                }
                _ => {}
            }
        }
        K_DRIBBLE => {
            let k = f % 4;
            bob = 1;
            wide = true;
            near_hand = Some((2, [4, 5, 3, 4][k]));
            far_hand = Some((-2, 2));
            held_ball = Some((3, [7, 10, 0, 10][k]));
            head.dy = 1;
        }
        K_CLAP => match f % 4 {
            0 => {
                near_hand = Some((3, 2));
                far_hand = Some((-1, 2));
            }
            1 => {
                near_hand = Some((1, 2));
                far_hand = Some((2, 2));
                head.mouth = true;
            }
            2 => {
                head.eyes = 1;
            }
            _ => {
                near_hand = Some((1, 1));
                far_hand = Some((2, 1));
                head.dy = -1;
                head.mouth = true;
            }
        },
        K_SELL => {
            match f % 4 {
                0 => {
                    near_hand = Some((3, 4));
                    far_hand = Some((2, 4));
                }
                1 => {
                    near_hand = Some((3, 2));
                    far_hand = Some((2, 4));
                    head.dy = 1;
                }
                2 => {
                    near_hand = Some((5, 0));
                    cone = true;
                    head.eyes = 0;
                    head.mouth = true;
                }
                _ => {
                    near_hand = Some((4, 1));
                    far_hand = Some((2, 3));
                }
            }
        }
        _ => {}
    }

    let top = FEET - (hh + th + lh) + 1 + drop + bob + sink;
    let tt = top + hh;
    let lt = tt + th - drop;
    let alen = alen_of(th);
    let skirt = bride && !sitting;
    let facing_x = |dx: i32| dx + torso_dx;

    // ---- legs ------------------------------------------------------------------
    let draw_leg = |cv: &mut Canvas, hip: i32, dx: i32, lift: i32, col: Color, toe: bool| {
        let yf = (FEET - lift).max(lt + 1);
        let n = (yf - lt).max(1);
        let xs = |y: i32| hip + ((dx as f32) * (y - lt) as f32 / n as f32).round() as i32;
        for y in lt..yf {
            cv.row(xs(y), xs(y) + lw - 1, y, col);
            cv.put(xs(y), y, palette::shade(col, 0.82));
        }
        let x = xs(yf);
        cv.row(x, x + lw - 1, yf, SHOE);
        if toe {
            cv.put(x + lw, yf, SHOE);
        }
    };
    // B252: a picnic blanket or a yoga mat under the body, flat on the ground
    // (a little parallelogram, the iso ground's slant), drawn first.
    if let Some(rug) = blanket {
        let (x0, x1) = if kind == K_YOGA { (CX - 5, CX + 5) } else { (CX - 6, CX + 9) };
        for (k, y) in (FEET - 1..=FEET + 1).enumerate() {
            let sh = k as i32;
            for x in x0 - sh..=x1 - sh {
                let check = kind != K_YOGA && (x + y).rem_euclid(4) < 2;
                cv.put(x, y, if check { palette::shade(rug, 1.18) } else { rug });
            }
        }
        cv.row(x0 - 2, x1 - 2, FEET + 2, palette::shade(rug, 0.7));
    }
    if bench_behind {
        let wood = palette::rgb(0x8a, 0x62, 0x3c);
        let wood_d = palette::rgb(0x5e, 0x40, 0x28);
        let seat = FEET - lh + 1 + if child { 1 } else { 0 };
        cv.row(CX - hw - 4, CX + hw - 2, seat, palette::shade(wood, 1.12));
        cv.row(CX - hw - 4, CX + hw - 2, seat + 1, wood);
        cv.col(CX - hw - 4, seat + 2, FEET, wood_d);
    }
    if sitting {
        // B210: seated on the thing under them, feet on the ground: a bench
        // (wood slats on two legs), a cafe chair (a thin metal seat with a
        // back), a low wall (a block of stone), a doorstep (a low slab), or
        // the grass itself (legs out in front).
        let kick = if matches!(f % 8, 1 | 5) { 1 } else { 0 };
        let thigh = |cv: &mut Canvas| {
            cv.row(CX + 1, CX + hw + 2, lt, lg);
            cv.row(CX + 1, CX + hw + 2, lt + 1, palette::shade(lg, 0.82));
        };
        let shin = |cv: &mut Canvas, x: i32| {
            for y in lt + 1..FEET {
                cv.row(x, x + 1, y, lg);
            }
            cv.row(x, x + 1, FEET, SHOE);
            cv.put(x + 2, FEET, SHOE);
        };
        match kind {
            K_SIT_CHAIR => {
                let metal = palette::rgb(0x3c, 0x40, 0x48);
                let metal_l = palette::rgb(0x8c, 0x92, 0x9c);
                // The back, behind the body, up to the shoulder blades.
                cv.col(CX - hw - 2, tt + 2, lt + 1, metal);
                cv.put(CX - hw - 2, tt + 1, metal_l);
                cv.row(CX - hw - 2, CX + hw, lt + 1, metal_l);
                cv.row(CX - hw - 2, CX + hw, lt + 2, metal);
                cv.col(CX - hw - 2, lt + 3, FEET, metal);
                cv.col(CX + hw, lt + 3, FEET, metal);
                thigh(&mut cv);
                shin(&mut cv, CX + hw + 1 + kick);
            }
            K_SIT_WALL => {
                let stone = palette::rgb(0xa8, 0x9c, 0x8a);
                let stone_l = palette::rgb(0xc8, 0xbe, 0xac);
                let stone_d = palette::rgb(0x78, 0x6e, 0x60);
                for y in lt + 1..=FEET {
                    cv.row(CX - hw - 4, CX + hw + 1, y, stone);
                    cv.put(CX + hw + 1, y, stone_d);
                }
                cv.row(CX - hw - 4, CX + hw + 1, lt + 1, stone_l);
                // Mortar courses.
                cv.row(CX - hw - 4, CX + hw, lt + 4, stone_d);
                if lt + 7 < FEET {
                    cv.row(CX - hw - 4, CX + hw, lt + 7, stone_d);
                }
                thigh(&mut cv);
                // Heels against the wall's face, swinging a little.
                shin(&mut cv, CX + hw + 1 + kick);
            }
            K_SIT_STEP => {
                let slab = palette::rgb(0xb0, 0xae, 0xa6);
                let slab_d = palette::rgb(0x80, 0x7e, 0x78);
                for y in lt + 1..=FEET {
                    cv.row(CX - hw - 4, CX + hw, y, if y == lt + 1 { palette::shade(slab, 1.1) } else { slab });
                    cv.put(CX + hw, y, slab_d);
                }
                // Knees up: the thigh rises to the knee, the shin drops to the
                // pavement in front of the step.
                cv.row(CX + 1, CX + hw + 1, lt, lg);
                cv.row(CX + hw + 1, CX + hw + 2, lt - 1, lg);
                shin(&mut cv, CX + hw + 2 + kick);
            }
            K_SWING => {
                // B252: the swing's seat under the hips; going forward the
                // legs reach out, coming back they tuck under.
                let red = palette::rgb(0xc8, 0x4a, 0x42);
                cv.row(CX - hw - 1, CX + hw + 1, lt + 1, red);
                let (out, tuck) = match on_swing {
                    Some((dx, _)) if dx > 0 => (true, false),
                    Some((dx, _)) if dx < 0 => (false, true),
                    _ => (false, false),
                };
                if out {
                    let reach = if child { 4 } else { 6 };
                    cv.row(CX, CX + reach, lt, lg);
                    cv.row(CX, CX + reach, lt + 1, palette::shade(lg, 0.82));
                    cv.put(CX + reach + 1, lt, SHOE);
                } else {
                    thigh(&mut cv);
                    let x = if tuck { CX + hw - 1 } else { CX + hw + 1 };
                    for y in lt + 1..lt + 4 {
                        cv.row(x, x + 1, y, lg);
                    }
                    cv.row(x, x + 1, lt + 4, SHOE);
                }
            }
            K_YOGA => {
                // Cross-legged: the shins folded in front on the mat.
                cv.row(CX - 2, CX + 3, FEET - 1, lg);
                cv.row(CX - 1, CX + 4, FEET, palette::shade(lg, 0.82));
                cv.put(CX + 4, FEET - 1, sk);
                cv.put(CX - 3, FEET, sk);
            }
            K_SIT_GROUND | K_PICNIC | K_SLIDE => {
                // On the grass: the legs straight out along the ground.
                let reach = if child { 4 } else { 6 };
                cv.row(CX, CX + reach, FEET - 1, lg);
                cv.row(CX, CX + reach, FEET, palette::shade(lg, 0.82));
                cv.put(CX + reach + 1, FEET - 1 - kick, SHOE);
                cv.put(CX + reach + 1, FEET, SHOE);
            }
            _ => {
                let wood = palette::rgb(0x8a, 0x62, 0x3c);
                let wood_d = palette::rgb(0x5e, 0x40, 0x28);
                cv.row(CX - hw - 2, CX + hw, lt, palette::shade(wood, 1.12));
                cv.row(CX - hw - 2, CX + hw, lt + 1, wood);
                cv.row(CX - hw - 2, CX + hw, lt + 2, wood_d);
                cv.col(CX - hw - 2, lt + 3, FEET, wood_d);
                cv.col(CX + hw - 1, lt + 3, FEET, wood_d);
                thigh(&mut cv);
                shin(&mut cv, CX + hw + 1 + kick);
            }
        }
    } else if skirt {
        let sway = if walking { [0, 1, 1, 1, 0, -1, -1, -1][f % 8] } else { 0 };
        for y in lt..=FEET {
            let half = hw + (y - lt + 2) / 3;
            let sx = if y > lt + 2 { sway } else { 0 };
            cv.row(CX - half + sx, CX + half + sx, y, lg);
            cv.put(CX + half + sx, y, palette::shade(lg, 1.08));
            cv.put(CX - half + sx, y, palette::shade(lg, 0.82));
        }
        cv.row(CX - 1, CX + 1, FEET, SHOE);
    } else {
        let spread = if wide { 1 } else { 0 };
        let (fh, nh) = if walking || matches!(kind, K_PLAY) { (legs[0].0, legs[1].0) } else { (legs[0].0 - spread, legs[1].0 + spread) };
        draw_leg(&mut cv, fh, legs[0].1, legs[0].2, palette::shade(lg, 0.88), false);
        draw_leg(&mut cv, nh, legs[1].1, legs[1].2, lg, legs[1].1 >= 0);
    }

    // ---- torso -----------------------------------------------------------------
    let tx = torso_dx;
    for r in tt..lt {
        for dx in -hw..=hw {
            let col = if dx == -hw {
                c_dark
            } else if dx == hw {
                c_lit
            } else {
                c
            };
            cv.put(CX + dx + tx, r, col);
        }
    }
    if !bride {
        match tn % 3 {
            0 => {
                let r = tt + if child { 1 } else { 2 };
                cv.row(CX - hw + tx, CX + hw + tx, r, palette::shade(c, 1.32));
            }
            2 => cv.col(CX + tx, tt + 1, lt - 2, c_dark),
            _ => {}
        }
        cv.row(CX - hw + tx, CX + hw + tx, lt - 1, palette::shade(lg, 0.85));
    } else {
        cv.row(CX - hw + tx, CX + hw + tx, lt - 1, palette::rgb(0xd8, 0xa8, 0xb8));
    }
    if !away {
        cv.put(CX + tx, tt, if t_shirt { sk } else { palette::shade(c, 1.28) });
    }
    // A back view's pack or collar: a darker band across the shoulders.
    if away {
        cv.row(CX - hw + tx, CX + hw + tx, tt, c_dark);
    }

    // B252: a busker's guitar across the body, under the strumming hand: the
    // body low on the near side with its sound hole, the neck up to the far
    // shoulder.
    if guitar {
        let wood = palette::rgb(0xc0, 0x7a, 0x34);
        let wood_d = palette::rgb(0x8a, 0x50, 0x1e);
        let gx = CX + torso_dx;
        for y in lt - 4..=lt - 1 {
            cv.row(gx - 1, gx + 3, y, wood);
        }
        cv.row(gx, gx + 2, lt, wood_d);
        cv.put(gx + 1, lt - 3, palette::rgb(0x2a, 0x1a, 0x10));
        cv.put(gx + 1, lt - 2, palette::rgb(0x2a, 0x1a, 0x10));
        for (x, y) in pts(gx - 1, lt - 4, gx - 5, tt) {
            cv.put(x, y, palette::rgb(0x4a, 0x30, 0x1c));
        }
    }
    // ---- arms --------------------------------------------------------------------
    let (lx, rx) = (CX - hw - 1 + tx, CX + hw + 1 + tx);
    let sy = tt;
    let arm = |cv: &mut Canvas, sx: i32, target: (i32, i32), col: Color| {
        let (hx, hy) = target;
        let p = pts(sx, sy, hx, hy);
        let n = p.len();
        for (i, &(x, y)) in p.iter().enumerate() {
            let hand = i + 1 == n;
            let bare = t_shirt && i + 2 >= n && n >= 4;
            cv.put(x, y, if hand || bare { sk } else { col });
        }
    };
    let hang = (alen - 1).max(1);
    // The far arm first (behind the torso), then the near one.
    let far = far_hand.map(|(dx, dy)| (lx + dx.min(0).max(-4) + dx.max(0), tt + dy));
    let far = far.unwrap_or((lx, tt + hang));
    if kind == K_CARRY {
        arm(&mut cv, lx, (lx + 1, tt + 3), c_dark);
        arm(&mut cv, rx, (rx + 1, tt + 3), c_lit);
    } else if sitting && near_hand.is_none() {
        arm(&mut cv, lx, (lx, tt + (alen - 2).max(1)), c_dark);
        arm(&mut cv, rx, (rx, tt + (alen - 2).max(1)), c_lit);
    } else if running {
        // Shoulder to elbow, elbow to hand: the forearm bent up to the chest.
        let bent = |cv: &mut Canvas, sx: i32, hand: (i32, i32), col: Color| {
            // Elbow down at the ribs, forearm up and in front of the chest.
            let elbow = (sx + (hand.0 - sx).signum(), tt + 3);
            for (x, y) in pts(sx, sy, elbow.0, elbow.1) {
                cv.put(x, y, col);
            }
            for (x, y) in pts(elbow.0, elbow.1, hand.0, hand.1) {
                cv.put(x, y, col);
            }
            cv.put(hand.0, hand.1, sk);
        };
        bent(&mut cv, lx, far, c_dark);
        let near = near_hand.map(|(dx, dy)| (rx + dx, tt + dy)).unwrap_or((rx, tt + hang));
        bent(&mut cv, rx, near, c_lit);
    } else {
        arm(&mut cv, lx, far, c_dark);
        let near = near_hand.map(|(dx, dy)| (rx + dx, tt + dy)).unwrap_or((rx, tt + hang));
        arm(&mut cv, rx, near, c_lit);
    }
    // ---- things in the hands -------------------------------------------------------
    let near = near_hand.map(|(dx, dy)| (rx + dx, tt + dy)).unwrap_or((rx, tt + hang));
    if plank {
        let half = if child { 4 } else { 6 };
        let bobp = 0;
        cv.row(CX - half + tx, CX + half + tx, tt + 2 + bobp, palette::rgb(0xb8, 0x8c, 0x56));
        cv.row(CX - half + tx, CX + half + tx, tt + 3 + bobp, palette::rgb(0x8a, 0x62, 0x36));
    }
    if phone {
        cv.put(near.0 + 1, near.1 - 1, dark);
        cv.put(near.0 + 1, near.1, palette::rgb(0x9a, 0xd0, 0xff));
    }
    if cup {
        cv.put(near.0 + 1, near.1, paper);
        cv.put(near.0 + 1, near.1 - 1, palette::rgb(0x7a, 0x4a, 0x30));
    }
    if food {
        cv.put(near.0 + 1, near.1, palette::rgb(0xd8, 0xa0, 0x50));
    }
    if book {
        // An open book held upright at the chest: pages, then the cover.
        for y in near.1 - 2..=near.1 {
            cv.put(near.0 + 1, y, paper);
            cv.put(near.0 + 2, y, palette::rgb(0x4a, 0x6a, 0xb0));
        }
    }
    if cane {
        for y in near.1 + 1..=FEET {
            cv.put(near.0 + 1, y, palette::rgb(0x6a, 0x4a, 0x2a));
        }
    }
    if let Some((x0, y0, x1, y1, headk)) = tool {
        let metal = palette::rgb(0x9a, 0x9c, 0xa6);
        let wood = palette::rgb(0x8a, 0x62, 0x36);
        // Handle from the hand out to the working end.
        let h0 = (rx + x1, tt + y1);
        let h1 = (rx + x0, tt + y0);
        for (x, y) in pts(h0.0, h0.1, h1.0, h1.1) {
            cv.put(x, y, wood);
        }
        match headk {
            // A hammer: a block across the handle's end.
            0..=2 => {
                cv.row(h1.0 - 1, h1.0 + 2, h1.1, metal);
                cv.row(h1.0 - 1, h1.0 + 2, h1.1 - 1, palette::shade(metal, 1.25));
            }
            // A hoe: a blade at the end, turned down.
            3 => {
                cv.row(h1.0, h1.0 + 1, h1.1, metal);
                cv.put(h1.0 + 1, h1.1 + 1, metal);
            }
            // A spade, empty or with a scoop of earth.
            4 => {
                cv.row(h1.0, h1.0 + 1, h1.1, metal);
                cv.put(h1.0, h1.1 + 1, metal);
            }
            _ => {
                cv.row(h1.0, h1.0 + 1, h1.1, metal);
                cv.put(h1.0, h1.1 - 1, palette::rgb(0x6a, 0x50, 0x34));
                cv.put(h1.0 + 1, h1.1 - 1, palette::rgb(0x6a, 0x50, 0x34));
            }
        }
        let _ = x0;
    }
    if sidearm {
        // A dark pistol shape just past the hands.
        let gun = palette::rgb(0x18, 0x18, 0x1c);
        cv.put(near.0 + 1, near.1, gun);
        cv.put(near.0 + 2, near.1, gun);
        cv.put(near.0 + 1, near.1 + 1, gun);
    }
    if cuffs {
        cv.put(near.0, near.1 + 1, palette::rgb(0xc8, 0xcc, 0xd4));
    }
    if police {
        // The badge: a bright pixel on the chest.
        if !away {
            cv.put(CX + 1 + torso_dx, tt + 2, palette::rgb(0xf0, 0xd0, 0x50));
        }
    }
    if let Some((x, y)) = squeegee {
        let blue = palette::rgb(0x58, 0x8c, 0xd0);
        cv.row(rx + x - 1, rx + x + 1, tt + y - 1, blue);
        cv.put(rx + x, tt + y, palette::rgb(0xea, 0xf2, 0xf8));
    }
    // B252 stage C: what the activities hold.
    if let Some((rdx, rdy)) = racket {
        let grip = palette::rgb(0x30, 0x30, 0x36);
        let frame_c = palette::rgb(0xe8, 0x48, 0x3a);
        let tip = (near.0 + rdx, near.1 + rdy);
        for (x, y) in pts(near.0, near.1, tip.0, tip.1) {
            cv.put(x, y, grip);
        }
        // The head: a ring with pale strings.
        for (dx, dy) in [(-1, -1), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)] {
            cv.put(tip.0 + dx, tip.1 + dy, frame_c);
        }
        cv.put(tip.0, tip.1, palette::rgb(0xf0, 0xf0, 0xe4));
    }
    if let Some(b) = broom {
        let handle = palette::rgb(0x9a, 0x6a, 0x38);
        let bristle = palette::rgb(0xd8, 0xb8, 0x5a);
        let foot = (CX + 3 + b, FEET - 1);
        for (x, y) in pts(near.0, near.1 - 3, foot.0, foot.1) {
            cv.put(x, y, handle);
        }
        cv.row(foot.0 - 2, foot.0 + 2, FEET, bristle);
        cv.row(foot.0 - 1, foot.0 + 1, FEET - 1, palette::shade(bristle, 0.8));
        // A puff of dust as the stroke ends.
        if b == 4 {
            cv.put(foot.0 + 3, FEET - 2, palette::rgb(0xc8, 0xbc, 0xa8));
        }
    }
    if mower {
        // A push mower ahead of the walker: handle down from the hands to a
        // green deck on four small wheels, a grass box behind.
        let deck = palette::rgb(0x3c, 0x9a, 0x44);
        let dark = palette::rgb(0x22, 0x24, 0x28);
        let hx = near.0;
        let (d0, d1) = (hx + 3, hx + 8);
        for (x, y) in pts(hx, near.1, d0 + 1, FEET - 4) {
            cv.put(x, y, dark);
        }
        for y in FEET - 3..=FEET - 1 {
            cv.row(d0, d1, y, if y == FEET - 3 { palette::shade(deck, 1.2) } else { deck });
        }
        cv.put(d0, FEET, dark);
        cv.put(d1, FEET, dark);
        cv.put(d0 + 3, FEET - 4, palette::rgb(0xd0, 0x3a, 0x2a));
    }
    if cone {
        let wafer = palette::rgb(0xd6, 0xa0, 0x5a);
        let scoop = [palette::rgb(0xf6, 0xc0, 0xd0), palette::rgb(0xf8, 0xf2, 0xe0), palette::rgb(0x8a, 0x58, 0x36)][tone as usize % 3];
        cv.put(near.0 + 1, near.1, wafer);
        cv.put(near.0 + 1, near.1 + 1, palette::shade(wafer, 0.8));
        cv.put(near.0 + 1, near.1 - 1, scoop);
        cv.put(near.0 + 2, near.1 - 1, scoop);
    }
    if crumbs > 0 {
        let crumb = palette::rgb(0xe8, 0xd0, 0x98);
        let pts_c: &[(i32, i32)] = if crumbs == 1 { &[(2, -2), (3, -1), (4, -3), (5, -1)] } else { &[(5, 2), (7, 4), (8, 1), (9, 5)] };
        for &(dx, dy) in pts_c {
            cv.put(near.0 + dx, near.1 + dy, crumb);
        }
    }
    if let Some((bx, by)) = held_ball {
        let o = palette::rgb(0xf0, 0x7a, 0x1e);
        let y = if by == 0 { FEET - 2 } else { tt + by };
        let x = rx + bx;
        cv.row(x, x + 1, y, o);
        cv.row(x, x + 1, y + 1, palette::shade(o, 0.8));
    }
    if let Some((x, y)) = sponge {
        cv.put(rx + x, tt + y, palette::rgb(0xf2, 0xd2, 0x4a));
        cv.put(rx + x + 1, tt + y - 1, palette::rgb(0xf6, 0xfa, 0xfc));
    }
    if bride {
        for y in top..tt + 5 {
            cv.put(CX - hw - 1 + tx, y, palette::rgb(0xf2, 0xf0, 0xec));
        }
    }
    if band {
        let brass = palette::rgb(0xf0, 0xc8, 0x40);
        cv.row(rx, rx + 2, tt + 2, brass);
        cv.put(rx + 2, tt + 1, palette::shade(brass, 1.2));
        cv.put(rx + 3, tt + 1, palette::shade(brass, 1.2));
    }

    // ---- head --------------------------------------------------------------------
    let hx = tx + head.dx;
    let ht = top + head.dy;
    let face_rows = hh - 2;
    // A neck pixel, in case the head tipped back or the torso leaned.
    if head.dy < 0 {
        cv.put(CX + tx, tt - 1, sk_d);
    }
    cv.row(CX - 1 + hx, CX + 1 + hx, ht, hr);
    cv.row(CX - 2 + hx, CX + 2 + hx, ht + 1, hr);
    for k in 0..face_rows {
        let y = ht + 2 + k;
        if away {
            cv.row(CX - 2 + hx, CX + 2 + hx, y, hr);
            if k == face_rows - 1 {
                cv.put(CX + 2 + hx, y, sk_d);
            }
            continue;
        }
        if k == face_rows - 1 {
            cv.row(CX - 1 + hx, CX + 1 + hx, y, sk_d);
            cv.put(CX - 2 + hx, y, hr);
            if head.mouth {
                cv.put(CX + 1 + hx, y, palette::rgb(0x8a, 0x2a, 0x2a));
            }
            continue;
        }
        cv.put(CX - 2 + hx, y, hr);
        cv.row(CX - 1 + hx, CX + 2 + hx, y, sk);
    }
    let eye_y = ht + 2 + if face_rows >= 3 { 1 } else { 0 };
    if !away {
        match head.eyes {
            0 => {
                cv.put(CX + hx, eye_y, eye);
                cv.put(CX + 2 + hx, eye_y, eye);
            }
            1 => cv.put(CX + 2 + hx, eye_y, eye),
            _ => {
                // Shut tight: a laughing eye is a dash.
                cv.put(CX + 2 + hx, eye_y, palette::shade(sk, 0.6));
            }
        }
    }
    if hat_tone {
        let hat = if tone % 2 == 0 { pal::HARDHAT } else { pal::HARDHAT_W };
        cv.row(CX - 1 + hx, CX + 1 + hx, ht - 1, palette::shade(hat, 1.1));
        cv.row(CX - 2 + hx, CX + 2 + hx, ht, hat);
        cv.row(CX - 2 + hx, CX + 2 + hx, ht + 1, hat);
        cv.row(CX - 3 + hx, CX + 3 + hx, ht + 1, palette::shade(hat, 0.82));
    }
    if police {
        // The peaked cap: a navy crown, a white band, a black peak forward.
        let cap = palette::rgb(0x16, 0x1e, 0x36);
        cv.row(CX - 2 + hx, CX + 2 + hx, ht - 1, cap);
        cv.row(CX - 2 + hx, CX + 2 + hx, ht, palette::rgb(0xe8, 0xe8, 0xec));
        cv.row(CX - 2 + hx, CX + 3 + hx, ht + 1, palette::rgb(0x10, 0x10, 0x14));
    }
    if band {
        let hat = palette::rgb(0x8a, 0x20, 0x30);
        let gold = palette::rgb(0xe8, 0xc8, 0x50);
        cv.row(CX - 1 + hx, CX + 1 + hx, ht - 3, hat);
        cv.row(CX - 1 + hx, CX + 1 + hx, ht - 2, hat);
        cv.row(CX - 1 + hx, CX + 1 + hx, ht - 1, gold);
        cv.row(CX - 2 + hx, CX + 2 + hx, ht, hat);
        cv.row(CX - 2 + hx, CX + 2 + hx, ht + 1, hat);
        cv.put(CX + hx, ht - 4, palette::rgb(0xf6, 0xf6, 0xf6));
        cv.put(CX + hx, ht - 5, palette::rgb(0xf6, 0xf6, 0xf6));
    }
    let _ = (facing_x, cane.then_some(()));
    cane = false;
    let _ = cane;
    // B252: a swing's chains from the bar (the top of the canvas, 2.4 m up)
    // to the hands, then the whole body is moved along its arc.
    if let Some((dx, up)) = on_swing {
        let chain = palette::rgb(0x8c, 0x94, 0x9a);
        for (x, y) in pts(near.0 - dx, up, near.0, near.1) {
            cv.put(x, y, chain);
        }
        cv.shift(dx);
        hop += up;
    }
    let skate = palette::rgb(0x3a, 0x6a, 0xd0);
    if board == 2 {
        // The ollie: the board comes up with the feet.
        cv.row(CX - 4, CX + 4, FEET + 1, skate);
        cv.put(CX + 5, FEET, skate);
    }
    if hop > 0 {
        cv.lift(hop);
    }
    if board == 1 {
        let wheel = palette::rgb(0xe8, 0xe0, 0xc8);
        cv.row(CX - 4, CX + 4, FEET - 1, skate);
        cv.put(CX + 5, FEET - 2, skate);
        cv.put(CX - 5, FEET - 2, skate);
        cv.put(CX - 3, FEET, wheel);
        cv.put(CX + 3, FEET, wheel);
    }
    cv.finish(true, true)
}

/// B252 stage C: somebody lying on a blanket, seen side on: the head at the
/// near end, the coat, the legs, the shoes. Frames: arms by the sides, a hand
/// behind the head, a book held up over the face, turned on the side with the
/// knees up.
fn lying_view(tone: u8, frame: usize, child: bool, mirror: bool) -> Sprite {
    let mut cv = Canvas::new(mirror);
    let c = coat(tone);
    let sk = skin(tone);
    let hr = hair(tone);
    let lg = trousers(tone);
    let rug = [
        palette::rgb(0xc8, 0x3a, 0x3a),
        palette::rgb(0x3a, 0x6a, 0xc0),
        palette::rgb(0xe0, 0xb0, 0x30),
        palette::rgb(0x4a, 0x9a, 0x6a),
    ][(tone as usize / 2) % 4];
    let len = if child { 10 } else { 15 };
    let x0 = CX - len / 2;
    for (k, y) in (FEET - 1..=FEET + 1).enumerate() {
        for x in x0 - 2 - k as i32..=x0 + len + 2 - k as i32 {
            let check = (x + y).rem_euclid(4) < 2;
            cv.put(x, y, if check { palette::shade(rug, 1.18) } else { rug });
        }
    }
    let k = frame % 4;
    let y = FEET - 2;
    // Shoes, legs, coat, head from the far end to the near.
    let legs = if child { 4 } else { 6 };
    let body = if child { 4 } else { 5 };
    let mut x = x0;
    cv.put(x, y - 1, SHOE);
    cv.put(x, y, SHOE);
    x += 1;
    if k == 3 {
        // On the side, knees up: the thighs rise to a knee and come down.
        let knee = x + legs / 2;
        for (xx, yy) in pts(x, y, knee, y - 3) {
            cv.put(xx, yy, lg);
        }
        for (xx, yy) in pts(knee, y - 3, x + legs, y) {
            cv.put(xx, yy, lg);
        }
    } else {
        cv.row(x, x + legs - 1, y, lg);
        cv.row(x, x + legs - 1, y - 1, palette::shade(lg, 1.1));
    }
    x += legs;
    for xx in x..x + body {
        cv.put(xx, y, palette::shade(c, 0.8));
        cv.put(xx, y - 1, c);
        cv.put(xx, y - 2, palette::shade(c, 1.12));
    }
    x += body;
    // The head: hair at the back, the face up.
    cv.row(x, x + 2, y, hr);
    cv.row(x, x + 2, y - 1, sk);
    cv.row(x, x + 1, y - 2, sk);
    cv.put(x + 2, y - 2, hr);
    match k {
        0 => {
            cv.put(x - 2, y - 3, sk);
        }
        1 => {
            // A hand behind the head, the elbow up.
            cv.put(x + 1, y - 3, c);
            cv.put(x + 2, y - 4, c);
            cv.put(x + 3, y - 3, sk);
        }
        2 => {
            // A book held up over the face.
            cv.put(x - 1, y - 3, sk);
            cv.put(x - 1, y - 4, sk);
            cv.row(x - 1, x + 2, y - 5, palette::rgb(0x4a, 0x6a, 0xb0));
            cv.row(x - 1, x + 2, y - 6, palette::rgb(0xf2, 0xee, 0xe4));
        }
        _ => {
            cv.put(x - 1, y - 3, sk);
        }
    }
    cv.finish(true, false)
}

fn alen_of(th: i32) -> i32 {
    th - 2
}
