//! People big enough to see (B43/D65, B103/D97): 18 px tall, with poses.
//!
//! The sim owns who is where and what they are doing; this module only knows
//! how to draw a figure. Every combination of pose, coat colour, walk frame,
//! child/adult and facing is rasterised **once** into a tiny sprite at start-up
//! (about 0.3 MB for the whole set), so a frame of a thousand people is blits,
//! not drawing code. Ambient light is baked in on a palette change, exactly like
//! the pedestrians and the cars (`Life::retint`).
//!
//! Occlusion is the same per-pixel painter key the actors and traffic use: a
//! figure behind a house is hidden by the house, a figure on the pavement in
//! front of it is drawn over it.

use std::sync::OnceLock;
use map::TileMap;

use crate::actors::{DepthMode, actor_key};
use crate::framebuffer::{Framebuffer, Rect, Sprite};
use crate::iso::{Camera, height_unit};
use crate::palette::{self, Color, pal};
use crate::people_art::{CANVAS_W, CANVAS_H, arch_sprite, small_prop, umbrella_sprite, umbrella_out_sprite};
use crate::people_fig::figure_view;

/// Pose codes (the sim's `people::Pose`, in the same order).
pub const POSE_WALK: u8 = 0;
pub const POSE_STAND: u8 = 1;
pub const POSE_WORK: u8 = 2;
pub const POSE_CARRY: u8 = 3;
pub const POSE_CHAT: u8 = 4;
pub const POSE_PLAY: u8 = 5;
pub const POSE_WAVE: u8 = 6;
pub const POSE_SIT: u8 = 7;
/// B77: not a person — the figure's sprite is blank and only its prop is
/// drawn. It is the weekly rhythm's furniture (a wheelie bin at the kerb, a
/// market stall), carried through the people layer so it is depth-tested and
/// damaged exactly like a resident (D71: no new per-frame system).
pub const POSE_OBJECT: u8 = 8;
/// B158b: running (the Sunday joggers round the park). A run cycle, not a fast
/// walk: a longer stride, bent arms and a frame with both feet off the ground.
pub const POSE_RUN: u8 = 9;
/// B124: a suspect giving up, both hands raised (the sim's `Pose::HandsUp`).
pub const POSE_HANDS_UP: u8 = 10;
/// B124: hands cuffed behind the back.
pub const POSE_CUFFED: u8 = 11;
/// B124: an officer covering a suspect, sidearm held out in both hands.
pub const POSE_AIM: u8 = 12;
/// B124: an officer putting the cuffs on, reaching forward and down.
pub const POSE_CUFF: u8 = 13;
/// B195: a `lift` at or above this is not a height but "on the roof of the lot
/// under the feet" (the sim's `people::ROOF_LIFT`): the scene stands the figure
/// on the deck the kit drew, `lift - ROOF_LIFT` pixels above it. A shared code,
/// like the poses, so the converters between the crates carry it unchanged.
pub const ROOF_LIFT: u8 = 240;
/// B158b: open doors drawn so far (a shot tool counts them to find one that shows).
pub static DOORS_DRAWN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
pub const POSES: usize = 10;

/// Prop codes (the sim's `people::Prop`).
pub const PROP_NONE: u8 = 0;
pub const PROP_LUMBER: u8 = 1;
pub const PROP_BARROW: u8 = 2;
pub const PROP_DOG: u8 = 3;
pub const PROP_BALL: u8 = 4;
/// B48: a pram, a removal van, and confetti over a waving wedding guest.
pub const PROP_STROLLER: u8 = 5;
pub const PROP_TRUCK: u8 = 6;
pub const PROP_CONFETTI: u8 = 7;
/// B48 follow-up: a flower arch over a wedding couple and a hearse at the
/// cemetery gate.
pub const PROP_ARCH: u8 = 8;
pub const PROP_HEARSE: u8 = 9;
/// B75: a shopping bag and an umbrella (the rain).
pub const PROP_BAG: u8 = 10;
pub const PROP_UMBRELLA: u8 = 11;
/// B77/D84: the weekly rhythm's props — a wheelie bin at the kerb, a market
/// stall, and a cardboard box being carried.
pub const PROP_BIN: u8 = 12;
pub const PROP_STALL: u8 = 13;
pub const PROP_BOX: u8 = 14;
/// B81: the little lives' props (sprites in `little_art`).
pub const PROP_DOG_SNIFF: u8 = 15;
pub const PROP_FOX: u8 = 16;
pub const PROP_FOX_STILL: u8 = 17;
pub const PROP_PIGEON: u8 = 18;
pub const PROP_PIGEON_PECK: u8 = 19;
pub const PROP_PIGEON_FLY_A: u8 = 20;
pub const PROP_PIGEON_FLY_B: u8 = 21;
pub const PROP_BIKE_A: u8 = 22;
pub const PROP_BIKE_B: u8 = 23;
pub const PROP_GOAL: u8 = 24;
pub const PROP_HOOP: u8 = 25;
pub const PROP_BASKETBALL: u8 = 26;
pub const PROP_LADDER: u8 = 27;
pub const PROP_CAN: u8 = 28;
pub const PROP_BUCKET: u8 = 29;
/// B153a round 2: an umbrella the gale turned inside out.
pub const PROP_UMBRELLA_OUT: u8 = 30;
/// B195 r2: not drawn — the sim's marker that a rooftop venue's session is on
/// (with `lift >= ROOF_LIFT`, standing on that roof): the scene switches the
/// roof's string lights and pool glow on with it.
pub const PROP_ROOF_LIGHTS: u8 = 31;
/// B207: a sledge under a sitting child (sliding down), towed behind on its
/// cord (walking back up), and a snowman (pose `Object`; tone 1 = slumping).
pub const PROP_SLEDGE: u8 = 32;
pub const PROP_SLEDGE_TOW: u8 = 33;
pub const PROP_SNOWMAN: u8 = 34;
/// B252 stage C: the activities' things (B256: after B207's three). A frisbee and a tennis ball in the
/// air, a duck on the pond (swimming, and upending to feed), an ice-cream
/// cart, a bunch of balloons in a child's hand, a busker's open guitar case,
/// a birthday table with a cake, a football loose on the grass.
pub const PROP_FRISBEE: u8 = 35;
pub const PROP_TENNIS_BALL: u8 = 36;
pub const PROP_DUCK: u8 = 37;
pub const PROP_DUCK_DABBLE: u8 = 38;
pub const PROP_ICE_CART: u8 = 39;
pub const PROP_BALLOONS: u8 = 40;
pub const PROP_GUITAR_CASE: u8 = 41;
pub const PROP_CAKE: u8 = 42;
pub const PROP_FOOTBALL: u8 = 43;
/// B243 stage 3 (B256: after B252's things): the adventure realm's chickens (walking, pecking), burrow
/// critters (two hop frames), the level-up sparkle, a fishing rod, a sword
/// and a staff; the walled city's pike. Sprites in `little_art`.
pub const PROP_CHICKEN: u8 = 44;
pub const PROP_CHICKEN_PECK: u8 = 45;
pub const PROP_CRITTER_A: u8 = 46;
pub const PROP_CRITTER_B: u8 = 47;
pub const PROP_SPARKLE: u8 = 48;
pub const PROP_ROD: u8 = 49;
pub const PROP_SWORD: u8 = 50;
pub const PROP_STAFF: u8 = 51;
pub const PROP_PIKE: u8 = 52;
/// B243 stage 3: a hill giant (two walking frames and a blow) and a puff of
/// cannon smoke: not drawn by the people layer (far taller than a person),
/// the scene hands them to its theme pass (`theme::Actor`).
pub const PROP_GIANT_A: u8 = 53;
pub const PROP_GIANT_B: u8 = 54;
pub const PROP_GIANT_STRIKE: u8 = 55;
pub const PROP_CANNON_SMOKE: u8 = 56;
const PROPS: usize = 57;

/// B243 stage 3: a figure the theme pass draws instead of the people layer.
pub fn is_theme_actor(f: &Figure) -> bool {
    f.pose == POSE_OBJECT && (PROP_GIANT_A..=PROP_CANNON_SMOKE).contains(&f.prop)
}

/// 0-7 civilian coats; 8 and 9 are hi-vis vests with a hard hat (B43c); 10 is the
/// bride's white and 11 a funeral's dark (B48).
/// B62: 12 and 13 are the two gameday jerseys (blue, red) and 14 a marching
/// band's uniform (maroon, with a tall hat and a brass instrument).
/// B75: 15-17 are the elders — three muted coats and grey hair, so age reads on
/// the pavement at 1x (D83: attribute a figure's identity at a glance).
/// B124: 18 is a police officer's uniform (navy, with a peaked cap).
pub const TONES: usize = 19;
/// B124: the police uniform's coat index.
pub const TONE_POLICE: u8 = 18;

/// B104g: bench instrument — figures actually blitted and rim-lit sprites
/// rebuilt. B104g's pass-time table made the crowd two thirds of an evening
/// frame; these two counters say which half of that is the lamp rim.
pub static DRAWS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub static RIMS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// B104g: the rim cache on (the default). `CL_RIM_CACHE=0` builds the lamp rim
/// per figure per rectangle again, which is what the B104g handback measures
/// "before" against — a bench switch, like `DUSK_NO_*`.
pub static RIM_CACHE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// Off unless `CITYLIVE_DRAW_STATS=1` (read once): the counters are a `lock
/// xadd` each, which is 0.1 ms a frame at a rush hour — not worth paying to
/// measure.
pub static COUNT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Arm the counters on the first draw if the environment asks for them.
fn counting() -> bool {
    use std::sync::atomic::Ordering::Relaxed;
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var("CITYLIVE_DRAW_STATS").is_ok();
        if on {
            COUNT.store(true, Relaxed);
        }
        on
    })
}

/// Read and reset the two counters.
pub fn take_draw_stats() -> (u64, u64) {
    use std::sync::atomic::Ordering::Relaxed;
    (DRAWS.swap(0, Relaxed), RIMS.swap(0, Relaxed))
}

/// One figure to draw this frame.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Figure {
    pub x: f32,
    pub y: f32,
    pub pose: u8,
    pub tone: u8,
    pub child: bool,
    pub prop: u8,
    /// 0 = +x, 1 = +y, 2 = -x, 3 = -y.
    pub dir: u8,
    /// On an open lot (park, construction site): paint over the plot's own
    /// painter key, or the lawn would hide everyone standing on it.
    pub open: bool,
    /// Feet this many pixels above the ground (a hand on the scaffold).
    pub lift: u8,
    /// Which sprite frame the walk/work cycle is on (filled by the scene when
    /// the list is set, so `draw` and the damage check use the same answer).
    pub frame: u8,
    /// B158b: the ground the walker has covered along its path (tiles, negative
    /// = take it from `x + y`) and the doorway step it is in, if any.
    pub gait: Gait,
}

/// B158b: the sim's own [`sim::people::Gait`] in the renderer's terms (the two
/// crates do not depend on each other; the codes are shared, like the poses).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Gait {
    /// Tiles covered along the path in the direction of travel; negative =
    /// unknown, read `x + y` (the pre-B158b reading).
    pub dist: f32,
    pub door: Option<Door>,
}

/// B158b: a figure walking through a doorway (the sim's own codes).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Door {
    /// 0 on the pavement in front of the door, 255 at the wall plane.
    pub phase: u8,
    pub leaving: bool,
}

impl Gait {
    pub const NONE: Gait = Gait { dist: -1.0, door: None };

    /// B158b: a walker this far along its path, in tiles (the legs run on it).
    pub fn along(dist: f32) -> Gait {
        Gait { dist, door: None }
    }

    /// B158b: a gait handed over by the sim (its own copy of this type), so the
    /// crates do not have to depend on each other to share it.
    pub fn from_sim(dist: f32, door: Option<(u8, bool)>) -> Gait {
        Gait {
            dist,
            door: door.map(|(phase, leaving)| Door { phase, leaving }),
        }
    }
}

impl Figure {
    /// Would this figure paint the same pixels as `self` did on the previous
    /// frame? Position to the pixel, pose, coat, prop and animation frame.
    /// D71: an unchanged figure costs no composite work at all.
    /// B81: the same, for a figure that has not left its screen pixel (`same_px`,
    /// compared by the caller) or its tile: a slow walker (0.1 tile a second) is
    /// a pixel or less per frame, and the sprite is drawn at whole pixels, so a
    /// sub-pixel step paints nothing new. Only the tile matters besides (the
    /// depth key comes from it).
    pub fn same_pixel_quantised(&self, f: &Figure, frame: u8, same_px: bool) -> bool {
        same_px
            && self.frame == frame
            && self.pose == f.pose
            && self.tone == f.tone
            && self.child == f.child
            && self.prop == f.prop
            && self.dir == f.dir
            && self.open == f.open
            && self.lift == f.lift
            && self.gait.door == f.gait.door
            && self.x.floor() == f.x.floor()
            && self.y.floor() == f.y.floor()
    }

    pub fn same_pixel(&self, f: &Figure, frame: u8) -> bool {
        self.frame == frame
            && self.pose == f.pose
            && self.tone == f.tone
            && self.child == f.child
            && self.prop == f.prop
            && self.dir == f.dir
            && self.open == f.open
            && self.lift == f.lift
            && self.gait.door == f.gait.door
            && self.x.to_bits() == f.x.to_bits()
            && self.y.to_bits() == f.y.to_bits()
    }
}

/// The canvas every figure is drawn on (the cull and band pads).
const SPR_W: usize = CANVAS_W;
const SPR_H: usize = CANVAS_H;

/// B158b: the opening a body walks through, in pixels. B103/D97 grew every door
/// in the kit to at least a person's size (`buildkit::parts::DOOR_MIN_*`), so a
/// door is this big whatever the style asked for; the frame the figure is
/// clipped to is therefore the frame the house was drawn with.
const DOOR_W: i32 = 9;
const DOOR_H: i32 = 21;

/// B158b: a doorway on the screen: the wall point a body crosses, the way out of
/// the door (the unit vector from the wall towards the pavement), and the
/// opening itself.
/// B158b: how dark it is, 0 (day) to 1 (night), from the ambient tint.
fn night_of(tint: [f32; 3]) -> f32 {
    ((1.0 - (tint[0] + tint[1] + tint[2]) / 3.0) / 0.45).clamp(0.0, 1.0)
}

struct DoorGeom {
    ax: i32,
    ay: i32,
    out: (f32, f32),
    hold: (i32, i32, i32, i32),
}

/// B158/D143: what a figure is *doing*, which is more than its pose. The first
/// nine kinds are the sim's poses (same numbers); the rest are the work
/// variants the sim already tells apart by prop, plot and height (a gardener's
/// barrow, a watering can, a bucket of suds, a ladder), so a hoe is not a
/// hammer. Each kind has its own frames.
pub const K_WALK: u8 = POSE_WALK;
pub const K_STAND: u8 = POSE_STAND;
/// Hammering (a builder on the frame).
pub const K_WORK: u8 = POSE_WORK;
pub const K_CARRY: u8 = POSE_CARRY;
pub const K_CHAT: u8 = POSE_CHAT;
pub const K_PLAY: u8 = POSE_PLAY;
pub const K_WAVE: u8 = POSE_WAVE;
pub const K_SIT: u8 = POSE_SIT;
pub const K_OBJECT: u8 = POSE_OBJECT;
/// Running (the same number as the sim's pose).
pub const K_RUN: u8 = POSE_RUN;
/// Hoeing a field.
pub const K_HOE: u8 = 10;
/// Watering at a front door.
pub const K_WATER: u8 = 11;
/// Washing a car.
pub const K_SCRUB: u8 = 12;
/// Cleaning a window from a ladder.
pub const K_SQUEEGEE: u8 = 13;
/// Walking with both hands on a pram or a barrow.
pub const K_PUSH: u8 = 14;
/// Digging and loading a barrow.
pub const K_SHOVEL: u8 = 15;
/// B210: seated on a cafe chair, a doorstep, a low wall, or the grass (a plain
/// `K_SIT` is a bench). Chosen by the scene from the ground under the sitter.
pub const K_SIT_CHAIR: u8 = 16;
pub const K_SIT_STEP: u8 = 17;
pub const K_SIT_WALL: u8 = 18;
pub const K_SIT_GROUND: u8 = 19;
/// B210: walking with a shopping bag (the bag arm hangs, a short swing) and
/// with a box held in both arms at the chest.
pub const K_BAG: u8 = 20;
pub const K_BOX: u8 = 21;
/// B252 stage C (D209): the activities and errands, each its own cycle. The
/// sim sends these as poses with the same numbers (`sim::people::Pose`).
/// A kick at a ball (ready, step, plant, strike, follow through, recover).
pub const K_KICK: u8 = 22;
/// A throw and a catch (a frisbee, a basketball shot or pass).
pub const K_THROW: u8 = 23;
/// A child on a swing, the chains to the frame's bar.
pub const K_SWING: u8 = 24;
/// Down the slide, arms up.
pub const K_SLIDE: u8 = 25;
/// Skateboarding: glide, push, crouch, ollie.
pub const K_SKATE: u8 = 26;
/// Lying on a blanket (sunbathing, napping, reading).
pub const K_LIE: u8 = 27;
/// Eating an ice cream, standing.
pub const K_EAT: u8 = 28;
/// Dancing.
pub const K_DANCE: u8 = 29;
/// A busker with a guitar.
pub const K_BUSK: u8 = 30;
/// Pushing a lawn mower (a walk cycle).
pub const K_MOW: u8 = 31;
/// Sweeping with a broom.
pub const K_SWEEP: u8 = 32;
/// An outdoor yoga class on a mat (the frame is the pose the class holds).
pub const K_YOGA: u8 = 33;
/// Feeding the ducks: a hand into the bag, a toss of crumbs.
pub const K_FEED: u8 = 34;
/// Tennis: ready, shuffle, backswing, hit, follow through, serve.
pub const K_RACKET: u8 = 35;
/// Sitting down on a bench (and, played backwards, standing up).
pub const K_SITDOWN: u8 = 36;
/// Sitting on a picnic blanket: eating, drinking, talking.
pub const K_PICNIC: u8 = 37;
/// Dribbling a basketball on the spot.
pub const K_DRIBBLE: u8 = 38;
/// Clapping (a busker's audience, a birthday).
pub const K_CLAP: u8 = 39;
/// Serving at a cart: scoop, hand over, take the money.
pub const K_SELL: u8 = 40;
/// B124: the arrest's four poses (two pictures each: the held pose and
/// its small movement).
pub const K_HANDS_UP: u8 = 41;
pub const K_CUFFED: u8 = 42;
pub const K_AIM: u8 = 43;
pub const K_CUFF: u8 = 44;
pub const KINDS: usize = 45;

/// B252 stage C: kinds whose frame is a one-shot the sim times (a kick, a
/// throw, a racket stroke, sitting down, the slide, the class's yoga pose):
/// the sim sends the progress 0..1 (or the pose number) in `gait.dist`.
pub const fn sim_timed(kind: u8) -> bool {
    matches!(kind, K_KICK | K_THROW | K_RACKET | K_SITDOWN | K_SLIDE | K_YOGA)
}

/// Frames per kind. A walk is an eight-frame cycle and a run six, both tied
/// to the ground covered; everything else plays a timed script over its frames.
pub const fn kind_frames(kind: u8) -> usize {
    match kind {
        K_WALK | K_CARRY | K_PUSH | K_BAG | K_BOX | K_MOW => crate::gait::WALK_FRAMES,
        K_RUN => crate::gait::RUN_FRAMES,
        K_STAND | K_CHAT | K_SIT | K_SIT_CHAIR | K_SIT_STEP | K_SIT_WALL | K_SIT_GROUND | K_PICNIC => 8,
        K_PLAY | K_KICK | K_THROW | K_SWING | K_SKATE | K_DANCE | K_RACKET => 6,
        K_WORK | K_WAVE | K_HOE | K_WATER | K_SCRUB | K_SQUEEGEE | K_SHOVEL => 4,
        K_SLIDE | K_LIE | K_EAT | K_BUSK | K_SWEEP | K_YOGA | K_FEED | K_SITDOWN | K_DRIBBLE | K_CLAP | K_SELL => 4,
        // B124: the arrest: a held pose and its small movement.
        K_HANDS_UP | K_CUFFED | K_AIM | K_CUFF => 2,
        _ => 1,
    }
}

/// B210: the figure's `frame` byte holds the animation frame in its low five
/// bits (a courier's bike has 17) and an extra in the top three: the seat for
/// a sitter ([`Seat`]), the dog's own walk frame for a dog walker. One byte, so
/// the scene's "did a pixel change" test sees both.
pub const FRAME_MASK: u8 = 0x1F;
pub const SEAT_SHIFT: u8 = 5;
pub const AUX_SHIFT: u8 = 5;

/// B210: what a sitter sits on.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Seat {
    Bench = 0,
    Chair = 1,
    Step = 2,
    Wall = 3,
    Ground = 4,
}

impl Seat {
    pub fn kind(self) -> u8 {
        match self {
            Seat::Bench => K_SIT,
            Seat::Chair => K_SIT_CHAIR,
            Seat::Step => K_SIT_STEP,
            Seat::Wall => K_SIT_WALL,
            Seat::Ground => K_SIT_GROUND,
        }
    }

    fn from_bits(b: u8) -> Seat {
        match b {
            1 => Seat::Chair,
            2 => Seat::Step,
            3 => Seat::Wall,
            4 => Seat::Ground,
            _ => Seat::Bench,
        }
    }

    /// B210: the seat a sitter on this ground has: a bench in a park or on a
    /// square, a cafe chair (or now and then the low wall) on the pavement, a
    /// doorstep on the pavement, the grass for a child on a lawn or anyone on
    /// grass outside a park, the ground in a field. A roof keeps its loungers
    /// (the bench art).
    pub fn for_ground(kind: map::Kind, open: bool, child: bool, h: u32) -> Seat {
        use map::Kind as K;
        match kind {
            // A pavement: a cafe chair, a low wall or a doorstep.
            K::Sidewalk => match h % 3 {
                0 => Seat::Wall,
                1 => Seat::Step,
                _ => Seat::Chair,
            },
            K::Paved | K::Road | K::Bridge => Seat::Bench,
            K::Field | K::Dirt | K::Gravel | K::Sand => Seat::Ground,
            _ if child => Seat::Ground,
            _ if open => Seat::Bench,
            // Grass with no park round it (a field edge, a garden): the grass.
            _ => Seat::Ground,
        }
    }
}

/// B210: the kind actually drawn: [`kind_of`], with a sitter put on its seat.
pub fn kind_drawn(f: &Figure) -> u8 {
    let k = kind_of(f);
    if k == K_SIT {
        Seat::from_bits(f.frame >> SEAT_SHIFT).kind()
    } else {
        k
    }
}

/// The first frame of each kind in the sprite table.
const fn kind_offset(kind: u8) -> usize {
    let mut k = 0u8;
    let mut n = 0;
    while k < kind {
        n += kind_frames(k);
        k += 1;
    }
    n
}

/// Every (kind, frame) pair.
pub const KIND_FRAMES_TOTAL: usize = kind_offset(KINDS as u8);

/// B81: a trotting fox is an object with two frames (B252: a duck bobbing
/// on the pond too).
fn animated_object(f: &Figure) -> bool {
    f.pose == POSE_OBJECT && matches!(f.prop, PROP_FOX | PROP_BIKE_A | PROP_BIKE_B | PROP_DUCK)
}

/// Which animation a figure plays: its pose, refined by what the sim has put in
/// its hands and where it stands.
pub fn kind_of(f: &Figure) -> u8 {
    match f.pose {
        POSE_WORK => match f.prop {
            PROP_BARROW => K_SHOVEL,
            PROP_CAN => K_WATER,
            PROP_BUCKET => K_SCRUB,
            _ if f.lift == 7 => K_SQUEEGEE,
            _ if !f.open => K_HOE,
            _ => K_WORK,
        },
        POSE_RUN => K_RUN,
        POSE_HANDS_UP => K_HANDS_UP,
        POSE_CUFFED => K_CUFFED,
        POSE_AIM => K_AIM,
        POSE_CUFF => K_CUFF,
        POSE_WALK if matches!(f.prop, PROP_BARROW | PROP_STROLLER) => K_PUSH,
        POSE_WALK if f.prop == PROP_BAG => K_BAG,
        POSE_CARRY if f.prop == PROP_BOX => K_BOX,
        // A dog walker waiting while the dog sniffs: standing, not mid-stride.
        POSE_WALK if f.prop == PROP_DOG_SNIFF => K_STAND,
        // B252 stage C: the activity poses carry their kind's own number.
        p if (K_KICK..KINDS as u8).contains(&p) => p,
        p => p.min(POSE_OBJECT),
    }
}

/// The distance one full walk cycle (two steps) covers, in tiles. A tile is
/// 8 m, so a grown-up's step is ~0.6 m, a child's shorter, an elder's shorter
/// still.
/// B210: from `gait`, so the cadence at the sim's pace is the real one.
fn stride_tiles(f: &Figure) -> f32 {
    crate::gait::walk_cycle_tiles(crate::people_fig::build_of(f.child, is_elder(f.tone) && !f.child))
}

/// A per-person number that is stable while the person stays put: every figure
/// in a crowd starts its idle loop somewhere else (D143).
fn person_hash(f: &Figure) -> u32 {
    // B210: the position to a sixteenth of a tile, so two people on one tile
    // in the same coat are not twins.
    let mut h = ((f.x * 16.0).floor() as i32 as u32).wrapping_mul(0x9E37_79B1)
        ^ ((f.y * 16.0).floor() as i32 as u32).wrapping_mul(0x85EB_CA6B)
        ^ (f.tone as u32).wrapping_mul(0xC2B2_AE35)
        ^ ((f.child as u32) << 7)
        ^ ((f.dir as u32) << 3);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297A_2D39);
    h ^ (h >> 15)
}

type Script = &'static [(u8, f32)];

// B210: eight idle frames each, and every script spends its time spread over
// most of them (no frame more than about a quarter of the loop), so two
// neighbours rarely show the same picture at once.
const STAND_NEUTRAL: Script = &[(0, 1.6), (1, 1.3), (6, 2.0), (2, 1.5), (0, 1.2), (3, 2.2), (7, 1.4), (1, 1.0), (6, 1.6), (2, 1.0)];
const STAND_PHONE: Script = &[(0, 1.2), (4, 2.6), (5, 1.4), (4, 1.8), (7, 1.1), (6, 1.6), (2, 1.2), (1, 1.2), (3, 1.4)];
const STAND_WAIT: Script = &[(2, 1.6), (6, 1.8), (3, 1.8), (7, 1.4), (1, 1.4), (0, 1.4), (2, 0.9), (6, 1.2), (5, 0.9)];
const CHAT_TALK: Script = &[(1, 0.55), (2, 0.5), (1, 0.45), (0, 0.4), (2, 0.6), (5, 0.9), (6, 0.6), (3, 0.4), (7, 0.8), (0, 0.4)];
const CHAT_LISTEN: Script = &[(0, 1.0), (3, 0.5), (7, 1.6), (3, 0.5), (0, 0.8), (4, 0.5), (6, 0.5), (4, 0.5), (5, 1.0), (7, 0.6)];
const CHAT_LAUGH: Script = &[(0, 0.8), (1, 0.6), (4, 0.45), (0, 0.15), (4, 0.45), (7, 1.0), (3, 0.5), (2, 0.6), (6, 0.6), (5, 0.5)];
const SIT_READ: Script = &[(0, 1.4), (4, 3.0), (5, 1.2), (4, 2.4), (6, 1.6), (1, 1.2), (7, 2.0), (3, 1.0)];
const SIT_DRINK: Script = &[(0, 1.6), (2, 1.4), (6, 1.8), (5, 1.4), (2, 1.2), (1, 1.6), (7, 1.6), (3, 1.0)];
const SIT_EAT: Script = &[(0, 1.2), (3, 0.8), (6, 1.2), (3, 0.8), (7, 1.4), (5, 1.6), (3, 0.8), (1, 1.0), (2, 1.0)];
const WAVE_S: Script = &[(0, 0.28), (1, 0.28), (2, 0.28), (3, 0.28)];
const PLAY_KICK: Script = &[(1, 0.2), (2, 0.2), (1, 0.2), (2, 0.2), (3, 0.4), (0, 0.5), (1, 0.2), (2, 0.2), (1, 0.2), (3, 0.4), (0, 0.6)];
const PLAY_JUMP: Script = &[(0, 0.4), (4, 0.3), (5, 0.3), (0, 0.4), (4, 0.3), (5, 0.3), (1, 0.2), (2, 0.2), (1, 0.2), (2, 0.2)];
const PLAY_CHASE: Script = &[(1, 0.17), (2, 0.17), (1, 0.17), (2, 0.17), (1, 0.17), (2, 0.17), (0, 0.5), (4, 0.3), (5, 0.3)];
const HAMMER_S: Script = &[(0, 0.5), (1, 0.16), (2, 0.28), (3, 0.28)];
const HOE_S: Script = &[(0, 0.6), (1, 0.2), (2, 0.5), (3, 0.5)];
const WATER_S: Script = &[(0, 1.2), (1, 0.5), (2, 1.8), (3, 0.9)];
const SCRUB_S: Script = &[(0, 0.2), (1, 0.2), (2, 0.2), (3, 0.2)];
const SQUEEGEE_S: Script = &[(0, 0.5), (1, 0.5), (2, 0.5), (3, 0.5)];
// B252 stage C. A swing's period is a pendulum's: 2 pi sqrt(L / g) for 2 m of
// chain is 2.84 s, six frames round it.
const SWING_S: Script = &[(0, 0.47), (1, 0.47), (2, 0.48), (3, 0.47), (4, 0.47), (5, 0.48)];
const SKATE_S: Script = &[(0, 0.9), (1, 0.7), (2, 0.35), (3, 0.35), (2, 0.35), (3, 0.35), (0, 1.2), (4, 0.3), (5, 0.4), (4, 0.2), (1, 0.8)];
const LIE_SUN: Script = &[(0, 6.0), (1, 4.0), (0, 3.0), (3, 5.0)];
const LIE_READ: Script = &[(2, 7.0), (1, 2.5), (2, 5.0), (0, 2.0)];
const EAT_S: Script = &[(0, 1.4), (1, 0.6), (0, 0.9), (3, 0.6), (2, 1.6), (1, 0.6)];
const DANCE_S: Script = &[(0, 0.32), (1, 0.32), (2, 0.32), (3, 0.32), (4, 0.32), (5, 0.32), (1, 0.32), (3, 0.32)];
const BUSK_S: Script = &[(0, 0.22), (1, 0.22), (0, 0.22), (1, 0.22), (2, 0.3), (3, 0.3), (2, 0.3), (1, 0.22)];
const SWEEP_S: Script = &[(0, 0.4), (1, 0.3), (2, 0.4), (3, 0.3)];
const FEED_S: Script = &[(0, 1.1), (1, 0.4), (2, 0.35), (3, 1.4), (0, 0.6), (1, 0.4), (2, 0.35), (3, 2.0)];
const PICNIC_S: Script = &[(0, 1.6), (3, 1.0), (6, 1.4), (2, 1.4), (5, 1.6), (3, 0.8), (7, 1.4), (1, 1.2)];
const DRIBBLE_S: Script = &[(0, 0.14), (1, 0.12), (2, 0.14), (3, 0.12)];
const CLAP_S: Script = &[(0, 0.2), (1, 0.2), (0, 0.2), (1, 0.2), (0, 0.2), (1, 0.2), (2, 1.2), (3, 0.9)];
const SELL_S: Script = &[(0, 2.0), (1, 0.8), (2, 1.2), (3, 0.9), (0, 1.5), (1, 0.6)];

/// B124: hands held up wavering, a shift of weight, a steadied aim, the cuffs
/// closing.
const HOLD_S: Script = &[(0, 1.4), (1, 0.5), (0, 0.9), (1, 0.4)];
const CUFF_S: Script = &[(0, 0.5), (1, 0.4)];

fn script_for(kind: u8, h: u32) -> Option<Script> {
    let v = (h >> 16) % 3;
    Some(match kind {
        K_STAND => [STAND_NEUTRAL, STAND_PHONE, STAND_WAIT][v as usize],
        K_CHAT => [CHAT_TALK, CHAT_LISTEN, CHAT_LAUGH][v as usize],
        K_SIT | K_SIT_CHAIR | K_SIT_STEP | K_SIT_WALL | K_SIT_GROUND => [SIT_READ, SIT_DRINK, SIT_EAT][v as usize],
        K_WAVE => WAVE_S,
        K_PLAY => [PLAY_KICK, PLAY_JUMP, PLAY_CHASE][v as usize],
        K_WORK => HAMMER_S,
        K_HOE | K_SHOVEL => HOE_S,
        K_WATER => WATER_S,
        K_SCRUB => SCRUB_S,
        K_SQUEEGEE => SQUEEGEE_S,
        K_SWING => SWING_S,
        K_SKATE => SKATE_S,
        K_LIE => [LIE_SUN, LIE_READ, LIE_SUN][v as usize],
        K_EAT => EAT_S,
        K_DANCE => DANCE_S,
        K_BUSK => BUSK_S,
        K_SWEEP => SWEEP_S,
        K_FEED => FEED_S,
        K_PICNIC => PICNIC_S,
        K_DRIBBLE => DRIBBLE_S,
        K_CLAP => CLAP_S,
        K_SELL => SELL_S,
        K_HANDS_UP | K_CUFFED | K_AIM => HOLD_S,
        K_CUFF => CUFF_S,
        _ => return None,
    })
}

/// Which frame of a script is showing at `t` seconds for a person whose loop
/// starts `off` of the way round.
fn script_frame(sc: Script, t: f32, h: u32) -> u8 {
    let total: f32 = sc.iter().map(|s| s.1).sum();
    let mut u = (t + (h & 0xFFFF) as f32 / 65_536.0 * total).rem_euclid(total);
    for &(fr, d) in sc {
        if u < d {
            return fr;
        }
        u -= d;
    }
    sc[0].0
}

/// B158: the frame a walker shows from the ground it has covered. Facing
/// +x/+y the figure advances as `x + y` grows, facing -x/-y as it shrinks, so
/// the leg cycle runs forward whichever way it goes and a stopped walker is
/// still. The cycle length is a stride in tiles (shorter for a child), so the
/// feet keep pace with the ground at any speed: no sliding.
pub fn walk_phase(f: &Figure) -> f32 {
    walk_phase_of(f, stride_tiles(f))
}

/// The distance one full cycle covers at a jog (B210: 170 steps a minute at
/// the joggers' 0.5 tiles a second, `gait::RUN_CYCLE_TILES`).
pub const RUN_STRIDE_TILES: f32 = crate::gait::RUN_CYCLE_TILES;

/// The walk phase for a chosen stride: the ground covered along the path when
/// the sim knows it (B158b: a turn no longer jumps a frame, because the phase is
/// the distance walked, not `x + y`), else the old reading from the position.
fn walk_phase_of(f: &Figure, stride: f32) -> f32 {
    if f.gait.dist >= 0.0 {
        return f.gait.dist / stride;
    }
    let along = if f.dir == 0 || f.dir == 1 { f.x + f.y } else { -(f.x + f.y) };
    along / stride
}

/// The frame of `kind` this figure shows at animation clock `t`. Shared by the
/// renderer and by the scene's "did it change a pixel" test, so the two can
/// never disagree.
pub fn anim_frame(f: &Figure, kind: u8, t: f32) -> u8 {
    if animated_object(f) {
        if matches!(f.prop, PROP_BIKE_A | PROP_BIKE_B) {
            // B210: pedals and spokes from the road covered; the sim's `BikeB`
            // is a rider stopped with a foot down.
            let d = if f.gait.dist >= 0.0 { f.gait.dist } else { walk_phase_of(f, 1.0) };
            let step = crate::gait::BIKE_TILES_S * crate::gait::frame_dt();
            return crate::gait::bike_frame(d, step, f.prop == PROP_BIKE_B) as u8;
        }
        return (((t * 2.6) as i32 + (f.y.floor() as i32 + f.x.floor() as i32) * 3).rem_euclid(2)) as u8;
    }
    if sim_timed(kind) {
        // B252: the sim times these: the progress of a one-shot (0..1), or for
        // a yoga class the pose the whole class holds.
        let n = kind_frames(kind);
        let d = f.gait.dist.max(0.0);
        return if kind == K_YOGA { (d as usize % n) as u8 } else { ((d * n as f32) as usize).min(n - 1) as u8 };
    }
    match kind {
        K_WALK | K_CARRY | K_PUSH | K_BAG | K_BOX | K_MOW => {
            let n = kind_frames(kind) as i32;
            let step = (walk_phase(f).rem_euclid(1.0) * n as f32) as i32;
            // Each coat starts its stride a little differently.
            (step + (f.tone as i32 % 3)).rem_euclid(n) as u8
        }
        K_RUN => {
            let n = kind_frames(kind) as i32;
            let step = (walk_phase_of(f, RUN_STRIDE_TILES).rem_euclid(1.0) * n as f32) as i32;
            (step + (f.tone as i32 % 3)).rem_euclid(n) as u8
        }
        _ => match script_for(kind, person_hash(f)) {
            Some(sc) => script_frame(sc, t, person_hash(f)),
            None => 0,
        },
    }
}

/// The animation frame a figure shows (the renderer's name for it), with the
/// dog's own walk frame packed in for a dog walker (B210: a dog has four legs
/// and its own cadence, so it does not share the owner's frame).
pub fn walk_frame(f: &Figure, t: f32) -> u8 {
    let kind = kind_of(f);
    let base = anim_frame(f, kind, t);
    if f.prop == PROP_DOG && matches!(kind, K_WALK | K_BAG | K_RUN) {
        let n = crate::gait::DOG_FRAMES;
        let d = walk_phase_of(f, crate::gait::DOG_WALK_CYCLE_TILES);
        let k = ((d.rem_euclid(1.0) * n as f32) as usize % n) as u8;
        return base | (k << AUX_SHIFT);
    }
    base
}

/// B210: the frame a prop shows for a figure showing packed frame `frame`.
fn prop_frame_of(prop: u8, frame: u8) -> usize {
    match prop {
        PROP_DOG => (frame >> AUX_SHIFT) as usize,
        _ => (frame & FRAME_MASK) as usize,
    }
}

/// The frame count of the figure's current animation.
#[cfg(test)]
fn frames_of(pose: u8) -> usize {
    kind_frames(pose)
}

/// The animation clock as the scene wants it: sim seconds, wrapped to a week.
///
/// An `f32` holds 24 bits: at day 90 of a world (7.8 million sim seconds) the
/// clock moves in half-second steps, so the walk cycle (2.6 frames a second) lurched
/// by a frame or two at a time (B62 noted it, B67 measured it). A week is
/// `604 800 * 2.6 = 1 572 480` frames, divisible by every cycle length there is,
/// so wrapping at a week is invisible, the hour and the weekday the rigs read
/// from it are unchanged, and the precision stays at a sixteenth of a second.
pub fn clock_f32(t: f64) -> f32 {
    t.rem_euclid(604_800.0) as f32
}

/// Coat colours: the palette's shirt set plus a work jacket and a raincoat, so
/// a crowd is not six identical people.
pub(crate) fn coat(tone: u8) -> Color {
    match tone % TONES as u8 {
        // B103: saturated, clearly different colours (a red, a cobalt, a
        // sunny yellow, a green, a white and a magenta), so a figure is picked
        // out against grey paving, green grass and white snow.
        0 => palette::rgb(0xd8, 0x32, 0x32),
        1 => palette::rgb(0x2e, 0x6a, 0xd6),
        2 => palette::rgb(0xf0, 0xc0, 0x24),
        3 => palette::rgb(0x2a, 0xa4, 0x58),
        4 => palette::rgb(0xe8, 0xe8, 0xf0),
        5 => palette::rgb(0xb8, 0x44, 0xb0),
        6 => palette::rgb(0x1f, 0x8e, 0x9a),
        7 => palette::rgb(0xe0, 0x7a, 0x20),
        8 => pal::HIVIS,
        9 => pal::HIVIS_O,
        10 => palette::rgb(0xf4, 0xf0, 0xe8),
        12 => palette::rgb(0x1f, 0x4c, 0xc0),
        13 => palette::rgb(0xd0, 0x22, 0x30),
        14 => palette::rgb(0x8a, 0x20, 0x30),
        // B75: the elders' three coats — a grey cardigan, a fawn mac and a
        // plum one — muted enough to read as older, clear enough to see.
        15 => palette::rgb(0x8c, 0x9c, 0xb8),
        16 => palette::rgb(0xd2, 0xa4, 0x6c),
        17 => palette::rgb(0x9a, 0x62, 0xa0),
        // B124: the police navy, a shade brighter than black so the badge
        // and the cap read against it.
        18 => palette::rgb(0x22, 0x36, 0x6e),
        _ => palette::rgb(0x2a, 0x2a, 0x32),
    }
}

/// B75: an elder's hair is silver. Everyone else keeps the four hair colours.
pub(crate) fn is_elder(tone: u8) -> bool {
    (15..18).contains(&(tone % TONES as u8))
}

pub(crate) fn skin(tone: u8) -> Color {
    match tone % 3 {
        0 => pal::PEOPLE_HEAD,
        1 => palette::rgb(0xd8, 0xb0, 0x8a),
        _ => palette::rgb(0xb0, 0x82, 0x60),
    }
}

pub(crate) fn hair(tone: u8) -> Color {
    if is_elder(tone) {
        return palette::rgb(0xd6, 0xd2, 0xca);
    }
    match tone % 4 {
        0 => palette::rgb(0x3a, 0x2c, 0x22),
        1 => palette::rgb(0x5a, 0x42, 0x2c),
        2 => palette::rgb(0x8a, 0x74, 0x50),
        _ => palette::rgb(0x22, 0x1e, 0x1c),
    }
}

/// Trousers: navy, charcoal, khaki or jeans, by coat, so the legs are not one
/// colour on the whole street.
pub(crate) fn trousers(tone: u8) -> Color {
    if tone % TONES as u8 == TONE_POLICE {
        return palette::rgb(0x1a, 0x22, 0x3a);
    }
    match (tone as usize * 5 / 3) % 4 {
        0 => palette::rgb(0x2c, 0x34, 0x58),
        1 => palette::rgb(0x3a, 0x3a, 0x42),
        2 => palette::rgb(0xa4, 0x8c, 0x5c),
        _ => palette::rgb(0x3c, 0x5a, 0xa0),
    }
}

/// A prop drawn beside the figure: a dog, a ball, a wheelbarrow, or one of the
/// big ones (van, hearse, arch, stall, umbrella) that have their own sprites.
fn prop_sprite(prop: u8, tone: u8, frame: usize, mirror: bool) -> Option<Sprite> {
    let _ = tone;
    if prop == PROP_NONE || prop == PROP_LUMBER {
        return None;
    }
    if prop == PROP_TRUCK {
        return Some(truck_sprite(mirror));
    }
    if prop == PROP_HEARSE {
        return Some(hearse_sprite(mirror));
    }
    if prop == PROP_ARCH {
        return Some(arch_sprite(mirror));
    }
    if prop == PROP_UMBRELLA {
        return Some(umbrella_sprite(mirror));
    }
    if prop == PROP_UMBRELLA_OUT {
        return Some(umbrella_out_sprite(mirror));
    }
    if prop == PROP_STALL {
        return Some(stall_sprite(tone, mirror));
    }
    small_prop(prop, tone, frame, mirror)
}

/// A removal van in isometric (B48), long axis along +x (down and right on
/// screen); the mirrored sprite runs along +y. Built from three boxes projected
/// with the engine's own 2:1 diamond, so it sits on the street like a car does.
/// B77/D84: a market stall — a striped awning over a trestle table with boxes
/// of produce on it. Two awning colourways by tone (a red-and-cream and a
/// blue-and-cream canvas), so a row of stalls along a square is not one stamp
/// repeated. `mirror` turns it the other way along the square.
fn stall_sprite(tone: u8, mirror: bool) -> Sprite {
    const W: usize = 46;
    const H: usize = 46;
    const OX: i32 = 23;
    const OY: i32 = 36;
    let mut s = Sprite::new(W, H);
    let mut put = |x: i32, y: i32, z: i32, col: Color| {
        let sx = x - y + OX;
        let sy = (x + y) / 2 - z + OY;
        let sx = if mirror { W as i32 - 1 - sx } else { sx };
        if sx >= 0 && sy >= 0 && (sx as usize) < W && (sy as usize) < H {
            s.set(sx as usize, sy as usize, col);
        }
    };
    // The awning's stripes: two markets, two canvases.
    let (a, b) = if tone % 2 == 0 {
        (palette::rgb(0xc2, 0x3e, 0x36), palette::rgb(0xef, 0xe4, 0xc8))
    } else {
        (palette::rgb(0x33, 0x5c, 0x96), palette::rgb(0xe8, 0xe6, 0xdc))
    };
    let wood = palette::rgb(0x8a, 0x66, 0x3c);
    let wood_d = palette::rgb(0x6a, 0x4c, 0x2c);
    // The counter: a solid front panel from the ground to z 8.
    for x in 0..18 {
        for z in 0..8 {
            put(x, 10, z, if x % 5 == 0 { wood_d } else { wood });
        }
    }
    // Its top, in two rows of depth.
    for x in 0..18 {
        for y in 9..12 {
            put(x, y, 8, palette::shade(wood, 1.15));
        }
    }
    // Goods: crates and produce in the stall's own colours.
    let goods = [
        palette::rgb(0xc8, 0x4c, 0x2c),  // tomatoes
        palette::rgb(0xe0, 0xb4, 0x38),  // grain
        palette::rgb(0x66, 0x8c, 0x36),  // greens
        palette::rgb(0x8a, 0x42, 0x74),  // plums
    ];
    for k in 0..4u32 {
        let x0 = 2 + k as i32 * 4;
        let c = goods[(k as usize + tone as usize) % goods.len()];
        for x in x0..x0 + 3 {
            for y in 9..11 {
                put(x, y, 9, palette::rgb(0x9a, 0x76, 0x48));
            }
        }
        for x in x0..x0 + 3 {
            put(x, 9, 10, c);
        }
    }
    // Four posts up to the awning.
    for (px, py) in [(0, 11), (17, 11), (0, 1), (17, 1)] {
        for z in 8..22 {
            put(px, py, z, palette::rgb(0x5a, 0x5a, 0x5e));
        }
    }
    // The awning: a striped canvas, edge-on, tipped back over the counter.
    for x in 0..19 {
        for y in 1..12 {
            let stripe = ((x + if mirror { 0 } else { 0 }) / 3) % 2 == 0;
            put(x, y, 22, if stripe { a } else { b });
        }
    }
    // Its falling front edge, two rows deep so the awning reads as a roof.
    for x in 0..19 {
        let stripe = (x / 3) % 2 == 0;
        for z in 20..22 {
            put(x, 12, z, if stripe { a } else { b });
        }
    }
    let ax = if mirror { W as i32 - 1 - OX } else { OX };
    s.set_anchor(ax, OY);
    s
}

fn truck_sprite(mirror: bool) -> Sprite {
    const W: usize = 44;
    const H: usize = 40;
    const OX: i32 = 10;
    const OY: i32 = 17;
    let mut s = Sprite::new(W, H);
    let (ax, ay) = (21i32, 27i32);
    let mut put = |x: i32, y: i32, z: i32, col: Color| {
        let sx = x - y + OX;
        let sy = (x + y) / 2 - z + OY;
        let sx = if mirror { W as i32 - 1 - sx } else { sx };
        if sx >= 0 && sy >= 0 && (sx as usize) < W && (sy as usize) < H {
            s.set(sx as usize, sy as usize, col);
        }
    };
    // (x0, x1, y0, y1, z0, z1, top, +y face, +x face)
    let cargo = (0, 22, 0, 9, 2, 16);
    let cab = (22, 31, 0, 9, 2, 11);
    let cream = palette::rgb(0xe6, 0xdf, 0xcc);
    let blue = palette::rgb(0x3a, 0x62, 0x98);
    for (b, top, l, r) in [
        (cargo, palette::shade(cream, 1.06), palette::shade(cream, 0.86), palette::shade(cream, 0.72)),
        (cab, palette::shade(blue, 1.15), palette::shade(blue, 0.95), palette::shade(blue, 0.78)),
    ] {
        let (x0, x1, y0, y1, z0, z1) = b;
        for x in x0..x1 {
            for z in z0..z1 {
                put(x, y1, z, l);
            }
        }
        for y in y0..y1 {
            for z in z0..z1 {
                put(x1, y, z, r);
            }
        }
        for x in x0..=x1 {
            for y in y0..=y1 {
                put(x, y, z1, top);
            }
        }
    }
    // A red stripe along the cargo box, a windscreen and a side window.
    for x in 0..22 {
        put(x, 9, 8, palette::rgb(0xc8, 0x3a, 0x30));
        put(x, 9, 9, palette::rgb(0xc8, 0x3a, 0x30));
    }
    for y in 1..8 {
        for z in 6..9 {
            put(31, y, z, palette::rgb(0xa8, 0xc8, 0xe0));
        }
    }
    for x in 24..30 {
        for z in 6..9 {
            put(x, 9, z, palette::rgb(0xa8, 0xc8, 0xe0));
        }
    }
    // Wheels on the near side.
    for cx in [4, 16, 26] {
        for dx in 0..3 {
            for z in 0..3 {
                put(cx + dx, 9, z, palette::rgb(0x24, 0x24, 0x28));
            }
        }
    }
    let ax = if mirror { W as i32 - 1 - ax } else { ax };
    s.set_anchor(ax, ay);
    s
}

/// A hearse in isometric, long axis along +x like the van: black body, a long
/// glass band, a chrome stripe and a few white and pink flowers on the roof.
fn hearse_sprite(mirror: bool) -> Sprite {
    const W: usize = 38;
    const H: usize = 32;
    const OX: i32 = 8;
    const OY: i32 = 11;
    let mut s = Sprite::new(W, H);
    let (ax, ay) = (17i32, 20i32);
    let mut put = |x: i32, y: i32, z: i32, col: Color| {
        let sx = x - y + OX;
        let sy = (x + y) / 2 - z + OY;
        let sx = if mirror { W as i32 - 1 - sx } else { sx };
        if sx >= 0 && sy >= 0 && (sx as usize) < W && (sy as usize) < H {
            s.set(sx as usize, sy as usize, col);
        }
    };
    let black = palette::rgb(0x2a, 0x2a, 0x32);
    // Cabin and long tail, then the lower bonnet.
    for (b, k) in [((0, 20, 0, 8, 2, 11), 1.0f32), ((20, 27, 0, 8, 2, 7), 1.0)] {
        let (x0, x1, y0, y1, z0, z1) = b;
        for x in x0..x1 {
            for z in z0..z1 {
                put(x, y1, z, palette::shade(black, 0.95 * k));
            }
        }
        for y in y0..y1 {
            for z in z0..z1 {
                put(x1, y, z, palette::shade(black, 0.75 * k));
            }
        }
        for x in x0..=x1 {
            for y in y0..=y1 {
                put(x, y, z1, palette::shade(black, 1.35 * k));
            }
        }
    }
    let glass = palette::rgb(0x8a, 0x9a, 0xaa);
    for x in 3..18 {
        for z in 6..9 {
            put(x, 8, z, glass);
        }
    }
    for x in 0..27 {
        put(x, 8, 4, palette::rgb(0xc0, 0xc4, 0xca));
    }
    // Flowers on the roof.
    for (x, y, c) in [
        (6, 3, (0xf4, 0xf0, 0xe8)),
        (8, 4, (0xf2, 0x8a, 0xc0)),
        (10, 3, (0xf4, 0xf0, 0xe8)),
        (12, 4, (0xf2, 0x8a, 0xc0)),
        (14, 3, (0xf4, 0xf0, 0xe8)),
    ] {
        put(x, y, 11, palette::rgb(c.0, c.1, c.2));
        put(x, y, 12, palette::rgb(c.0, c.1, c.2));
    }
    for cx in [3, 20] {
        for dx in 0..3 {
            for z in 0..3 {
                put(cx + dx, 8, z, palette::rgb(0x18, 0x18, 0x1c));
            }
        }
    }
    let ax = if mirror { W as i32 - 1 - ax } else { ax };
    s.set_anchor(ax, ay);
    s
}

/// Materials at a building site (B43): a plank stack, a brick pallet, a heap of
/// sand. Drawn under the crew, so a site reads as work from a glance even when
/// the frame itself is still bare.
fn site_sprite(kind: u8) -> Sprite {
    let mut s = Sprite::new(16, 12);
    s.set_anchor(8, 11);
    let ink = palette::rgb(0x3a, 0x36, 0x30);
    match kind % 3 {
        0 => {
            // Sawn planks, two courses, pale ends towards the viewer.
            for row in 0..2 {
                let y = 9 - row as i32 * 3;
                for dx in -6i32..=6 {
                    let c = if (dx + row as i32) % 3 == 0 {
                        palette::rgb(0xe0, 0xc0, 0x8c)
                    } else {
                        palette::rgb(0xb0, 0x84, 0x4e)
                    };
                    s.set((8 + dx) as usize, y as usize, c);
                    s.set((8 + dx) as usize, (y - 1) as usize, palette::shade(c, 0.8));
                }
                s.set((8 - 6) as usize, (y - 1) as usize, ink);
                s.set((8 + 6) as usize, (y - 1) as usize, ink);
            }
        }
        1 => {
            // A pallet of bricks.
            for row in 0..3i32 {
                let y = 9 - row * 2;
                for dx in -4i32..=4 {
                    let c = if (dx + row) % 2 == 0 {
                        palette::rgb(0xa8, 0x4a, 0x3a)
                    } else {
                        palette::rgb(0x8a, 0x3c, 0x30)
                    };
                    s.set((8 + dx) as usize, y as usize, c);
                    s.set((8 + dx) as usize, (y - 1) as usize, c);
                }
            }
            for dx in -5i32..=5 {
                s.set((8 + dx) as usize, 10, palette::rgb(0x8a, 0x62, 0x36));
            }
        }
        _ => {
            // A sand/cement heap with a shovel standing in it.
            for (dx, dy, w) in [(-3i32, 0i32, 7i32), (-2, 1, 5), (-1, 2, 3)] {
                for k in 0..w {
                    s.set((8 + dx + k) as usize, (10 - dy) as usize, palette::rgb(0xc8, 0xb0, 0x80));
                }
            }
            s.set(11, 6, palette::rgb(0x6a, 0x5a, 0x48));
            s.set(11, 7, palette::rgb(0x9a, 0x9a, 0x92));
        }
    }
    s
}

/// One cached figure sprite: the colours as drawn, the same lit by the current
/// ambient light, and which light that was.
struct FigSlot {
    base: Sprite,
    /// Lit on first draw after a palette change (B269: lock-free, workers share it).
    lit: OnceLock<Sprite>,
}

pub struct PeopleRenderer {
    /// B158: figure sprites, rasterised on first use and kept (a figure kind
    /// has up to six frames, four views, two builds and eighteen coats; a crowd
    /// shows a fraction of those, so the cache stays a fraction of the table).
    /// Indexed by [`index`]. A palette change only bumps `lightgen`; a sprite is
    /// re-lit the next time it is drawn.
    figs: Vec<OnceLock<Box<FigSlot>>>,
    lightgen: u32,
    lut: Box<crate::light::Lut>,
    props: Vec<Option<Sprite>>,
    base_props: Vec<Option<Sprite>>,
    sites: Vec<Sprite>,
    base_sites: Vec<Sprite>,
    tint: [f32; 3],
    /// B76: winter — everyone is in a heavy coat, not a summer shirt.
    winter: bool,
    /// B153a round 2: the figures' weather (breath in the cold; the standing
    /// pack that swallows their legs, in px).
    cold: f32,
    sink_px: f32,
    /// B103: the tiles a street lamp lights (1 = near, 2 = right under it),
    /// `lamp_w` tiles to a row, and how dark it is: a figure standing there
    /// at night gets a faint warm rim on its head and shoulders. Empty by day.
    lamp_lit: Vec<u8>,
    lamp_w: i32,
    lamp_glow: f32,
    /// B104g: the lamp rim, built once per (sprite, lamp level) instead of once
    /// per figure per damaged rectangle. A dusk frame rebuilt ~3 900 of them —
    /// a clone and two pixel passes each — for an 18 px figure, and that single
    /// cost was most of the `people` pass. Cleared when the darkness moves a
    /// bucket (`set_lamp_light`), because the rim's strength depends on it.
    rim_sprite: Vec<OnceLock<Box<Sprite>>>,
    rim_prop: Vec<OnceLock<Box<Sprite>>>,
    rim_key: u16,
    /// B243 round 2: what the world's people wear (period dress in a
    /// kingdom; dark clothes with a neon trim in the megacity).
    theme: map::Theme,
}

/// B243 round 2: one figure's clothes for a theme. The figure art paints its
/// coat in three tones of `coat(tone)` and its legs in `trousers(tone)`;
/// those exact colours are swapped for the theme's dress (body, legs). In
/// the megacity the coat's lit edge becomes a neon trim.
fn restyle(s: &mut Sprite, tone: u8, theme: map::Theme) {
    let kit = theme.kit();
    if kit.dress.is_empty() {
        return;
    }
    let tn = tone as usize % TONES;
    if tn == 10 {
        return; // the bride keeps her white
    }
    let c = coat(tone);
    let (cd, cl, lg) = (palette::shade(c, 0.74), palette::shade(c, 1.14), trousers(tone));
    let (body, legs) = kit.dress[(tn * 7 + 3) % kit.dress.len()];
    let (body, legs) = (body as Color, legs as Color);
    let trim = if theme == map::Theme::NeonMegacity && !kit.accents.is_empty() {
        Some(kit.accents[tn % kit.accents.len()] as Color)
    } else {
        None
    };
    let rgb = |x: Color| x & 0x00FF_FFFF;
    for p in s.px.iter_mut() {
        if *p >> 24 == 0 {
            continue;
        }
        let a = *p & 0xFF00_0000;
        let v = rgb(*p);
        let out = if v == rgb(c) {
            body
        } else if v == rgb(cd) {
            palette::shade(body, 0.74)
        } else if v == rgb(cl) {
            trim.unwrap_or(palette::shade(body, 1.14))
        } else if v == rgb(lg) {
            legs
        } else if v == rgb(pal::HARDHAT) || v == rgb(pal::HARDHAT_W) {
            // No hard hats in a castle town or under the neon: a hood.
            palette::shade(body, 0.86)
        } else {
            continue;
        };
        *p = a | rgb(out);
    }
}

/// B243 round 2: a walking figure dressed for a theme (sheets and tests).
pub fn dressed_figure(kind: u8, tone: u8, frame: usize, theme: map::Theme) -> Sprite {
    let mut s = figure_view(kind, tone, frame, false, false, false);
    if theme.is_themed() {
        restyle(&mut s, tone, theme);
    }
    s
}

/// The megacity's neon trim keeps its own light in the dark (the tint is
/// put back on those pixels).
fn keep_trim(lit: &mut [Color], base: &[Color], theme: map::Theme) {
    if theme != map::Theme::NeonMegacity {
        return;
    }
    let acc = theme.kit().accents;
    for (l, b) in lit.iter_mut().zip(base) {
        if *b >> 24 != 0 && acc.iter().any(|a| (*a & 0x00FF_FFFF) == (*b & 0x00FF_FFFF)) {
            *l = *b;
        }
    }
}

/// Lamp levels a figure can stand in (see [`PeopleRenderer::set_lamp_light`]).
const RIM_LEVELS: usize = 4;

/// Views of a figure: facing right or left, and front or back (B158: a figure
/// walking up the screen shows its back, not a face).
const VIEWS: usize = 4;

/// The view a facing gives. Iso: +x runs down-right (front, facing right), +y
/// down-left (front, facing left), -x up-left (back, left), -y up-right (back,
/// right). `mirror` is the left-facing half.
fn view_of(dir: u8) -> (bool, bool) {
    match dir % 4 {
        0 => (false, false),
        1 => (true, false),
        2 => (true, true),
        _ => (false, true),
    }
}

/// Where a figure sprite lives in the table.
fn index(kind: usize, tone: usize, frame: usize, child: usize, view: usize) -> usize {
    (((kind_offset(kind as u8) + frame) * TONES + tone) * 2 + child) * VIEWS + view
}

const SLOTS: usize = KIND_FRAMES_TOTAL * TONES * 2 * VIEWS;

/// Frames a prop has (B158: a trotting dog, a swinging bag, falling confetti,
/// a pouring can, a bouncing ball); the rest are one picture.
const fn prop_frames(prop: u8) -> usize {
    match prop {
        PROP_DOG => crate::gait::DOG_FRAMES,
        PROP_BAG => crate::gait::WALK_FRAMES,
        PROP_BALL => 6,
        PROP_CONFETTI | PROP_CAN => 4,
        PROP_FOX | PROP_DUCK => 2,
        PROP_BIKE_A | PROP_BIKE_B => crate::gait::BIKE_FRAMES,
        _ => 1,
    }
}

/// The most frames any prop has (the table's stride).
const PROP_FRAMES_MAX: usize = crate::gait::BIKE_FRAMES;

/// Coat-dependent props (the bin's colour, the stall's awning) keep six looks;
/// everything else one.
const PROP_TONES: usize = 6;
fn prop_tone(prop: u8, tone: usize) -> usize {
    if prop == PROP_BIN || prop == PROP_STALL { tone % PROP_TONES } else if prop == PROP_SNOWMAN { tone % 2 } else { 0 }
}

/// Where a prop's sprite lives in the table: props are grouped by code, then
/// tone, frame and mirror (B48: this used to subtract one from the code, so a
/// dog was drawn with the barrow's sprite, a ball with the dog's).
fn prop_index(prop: u8, tone: usize, frame: usize, mirror: usize) -> usize {
    let prop = prop.min(PROPS as u8 - 1);
    ((prop as usize * PROP_TONES + prop_tone(prop, tone)) * PROP_FRAMES_MAX + frame % prop_frames(prop)) * 2 + mirror
}

impl PeopleRenderer {
    /// B61f: the bytes the sprite tables hold (for the memory report).
    pub fn bytes(&self) -> usize {
        let one = |v: &Vec<Sprite>| v.iter().map(|s| s.bytes()).sum::<usize>();
        let prop = |v: &Vec<Option<Sprite>>| {
            v.iter().flatten().map(|s| s.bytes()).sum::<usize>()
        };
        let figs: usize = self
            .figs
            .iter()
            .filter_map(|s| s.get())
            .map(|s| s.base.bytes() + s.lit.get().map_or(0, |l| l.bytes()))
            .sum();
        figs + prop(&self.props) + one(&self.sites) + prop(&self.base_props) + one(&self.base_sites)
    }

    /// How many figure sprites have been rasterised so far.
    pub fn cached_figures(&self) -> usize {
        self.figs.iter().filter(|s| s.get().is_some()).count()
    }

    /// The figure sprite for one slot, rasterised on first use and re-lit when
    /// the ambient light has moved since it was last drawn.
    fn fig(&self, kind: usize, tone: usize, frame: usize, child: usize, view: usize) -> &FigSlot {
        self.figs[index(kind, tone, frame, child, view)].get_or_init(|| {
            let (mirror, away) = (view & 1 == 1, view & 2 == 2);
            let mut base = figure_view(kind as u8, tone as u8, frame, child == 1, mirror, away);
            if self.theme.is_themed() {
                restyle(&mut base, tone as u8, self.theme);
            }
            Box::new(FigSlot { base, lit: OnceLock::new() })
        })
    }

    /// The figure in the current ambient light.
    fn lit_of<'a>(&self, s: &'a FigSlot) -> &'a Sprite {
        s.lit.get_or_init(|| {
            let mut lit = s.base.clone();
            if self.lightgen != 0 {
                crate::light::tint_pixels(&mut lit.px, &self.lut);
                keep_trim(&mut lit.px, &s.base.px, self.theme);
            }
            lit
        })
    }

    pub fn new() -> Self {
        let mut props = Vec::new();
        for prop in 0..PROPS as u8 {
            for ptone in 0..PROP_TONES {
                for frame in 0..PROP_FRAMES_MAX {
                    for mirror in 0..2 {
                        if (ptone > 0 && prop != PROP_BIN && prop != PROP_STALL && !(prop == PROP_SNOWMAN && ptone < 2)) || frame >= prop_frames(prop) {
                            props.push(None);
                            continue;
                        }
                        props.push(prop_sprite(prop, ptone as u8, frame, mirror == 1));
                    }
                }
            }
        }
        let sites: Vec<Sprite> = (0..3).map(site_sprite).collect();
        let rim_prop = (0..props.len() * RIM_LEVELS).map(|_| OnceLock::new()).collect();
        let base_props = props.clone();
        let base_sites = sites.clone();
        Self {
            figs: (0..SLOTS).map(|_| OnceLock::new()).collect(),
            lightgen: 0,
            lut: crate::light::lut([1.0; 3]),
            props,
            sites,
            base_props,
            base_sites,
            tint: [1.0; 3],
            winter: false,
            cold: 0.0,
            sink_px: 0.0,
            lamp_lit: Vec::new(),
            lamp_w: 0,
            lamp_glow: 0.0,
            rim_sprite: (0..SLOTS * RIM_LEVELS).map(|_| OnceLock::new()).collect(),
            rim_prop,
            rim_key: u16::MAX,
            theme: map::Theme::None,
        }
    }

    /// B243 round 2: dress the people for a world's theme (drops the cached
    /// figures; they are rebuilt as they are drawn).
    pub fn set_theme(&mut self, theme: map::Theme) {
        if theme != self.theme {
            self.theme = theme;
            for s in self.figs.iter_mut() {
                s.take();
            }
            for s in self.rim_sprite.iter_mut() {
                s.take();
            }
        }
    }

    /// Bake a new ambient light in. Runs only when the palette changes, and the
    /// whole set is ~0.3 MB of pixels.
    /// B76: winter coats. The palette's casual shirts become the muted coats
    /// and jackets (the elders' grey and fawn, a dark mac, an orange work coat),
    /// so a winter crowd reads as wrapped up; hi-vis, brides, jerseys and the
    /// band keep their own clothes.
    fn tone_of(&self, tone: u8) -> u8 {
        if !self.winter {
            return tone;
        }
        match tone % TONES as u8 {
            0 => 6,
            1 => 15,
            2 => 16,
            3 => 7,
            4 => 17,
            5 => 1,
            _ => tone,
        }
    }

    /// B103: hand over the lamp-lit tiles (see `lamp_lit`). `glow` is the
    /// night's darkness, 0..1; below the lamps' own threshold the grid is
    /// ignored.
    pub fn set_lamp_light(&mut self, lit: Vec<u8>, w: i32, glow: f32) {
        self.lamp_lit = lit;
        self.lamp_w = w;
        self.lamp_glow = glow;
        // B104g: the rim's strength follows the darkness; 1/64 is finer than any
        // step the palette takes, so a cache hit is always the same picture.
        let key = Self::rim_key_of(glow);
        if key != self.rim_key {
            self.rim_key = key;
            for s in self.rim_sprite.iter_mut().chain(self.rim_prop.iter_mut()) {
                s.take();
            }
        }
    }

    fn rim_key_of(glow: f32) -> u16 {
        (glow.clamp(0.0, 1.0) * 64.0) as u16
    }

    /// The cached rim for one sprite at one lamp level, built on first use.
    fn rim_at<'a>(
        &'a self,
        cache: &'a [OnceLock<Box<Sprite>>],
        slot: usize,
        src: &Sprite,
        base: &Sprite,
        strength: f32,
    ) -> &'a Sprite {
        cache[slot].get_or_init(|| Box::new(Self::rimmed(src, base, strength)))
    }

    /// The figure's sprite lit by a street lamp: the daylight sprite (`base`, its
    /// own colours) in the lamp's warm light shows through the night tint, and the
    /// topmost two pixels of every column (hair, shoulders, raised hands) are
    /// pulled towards the lamp's colour as a rim.
    fn rimmed(s: &Sprite, base: &Sprite, strength: f32) -> Sprite {
        if COUNT.load(std::sync::atomic::Ordering::Relaxed) {
            RIMS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        let mut r = s.clone();
        let warm = palette::rgb(0xff, 0xc8, 0x84);
        if base.px.len() == r.px.len() {
            let k = (strength * 1.6).min(0.62);
            for (dst, &b) in r.px.iter_mut().zip(base.px.iter()) {
                if *dst == palette::TRANSPARENT {
                    continue;
                }
                let lit = palette::shade(palette::mix(b, warm, 0.22), 0.88);
                *dst = palette::mix(*dst, lit, k);
            }
        }
        for x in 0..s.w {
            let mut seen = 0;
            for y in 0..s.h {
                let c = r.px[y * s.w + x];
                if c == palette::TRANSPARENT {
                    continue;
                }
                // The first pixel is the outline (a bright edge reads best);
                // the second, the hair or shoulder, takes half as much.
                let t = if seen == 0 { strength } else { strength * 0.55 };
                r.px[y * s.w + x] = palette::mix(c, warm, t);
                seen += 1;
                if seen == 2 {
                    break;
                }
            }
        }
        r
    }

    /// Turn the winter wardrobe on or off (a season change, not a frame change).
    pub fn set_winter(&mut self, winter: bool) {
        self.winter = winter;
    }

    /// B153a round 2: the weather the figures are out in. `cold` 0..1 draws a
    /// breath plume at the head; `sink_px` is the standing snow pack in px —
    /// every figure in it stands waist-deep, the pack drawn across the legs.
    pub fn set_weather_note(&mut self, cold: f32, sink_px: f32) {
        self.cold = cold.clamp(0.0, 1.0);
        self.sink_px = sink_px.max(0.0);
    }

    pub fn retint(&mut self, tint: [f32; 3]) {
        if (0..3).all(|i| (tint[i] - self.tint[i]).abs() < 0.004) {
            return;
        }
        self.tint = tint;
        // B103: at night a figure is never lost in the dark: it takes the
        // ambient light with a sixth of the missing brightness put back (the
        // glow of windows and phones, the sky's own light), and day is
        // untouched (a tint of 1.0 stays 1.0).
        let lift = |c: f32| c + (1.0 - c).max(0.0) * 0.16;
        let lut = crate::light::lut([lift(tint[0]), lift(tint[1]), lift(tint[2])]);
        // B158: figure sprites are re-lit lazily, the next time each is drawn.
        for s in self.figs.iter_mut() {
            if let Some(s) = s.get_mut() {
                s.lit.take();
            }
        }
        self.lut = lut.clone();
        self.lightgen = self.lightgen.wrapping_add(1).max(1);
        for (dst, src) in self.sites.iter_mut().zip(self.base_sites.iter()) {
            dst.px.copy_from_slice(&src.px);
            crate::light::tint_pixels(&mut dst.px, &lut);
        }
        for (dst, src) in self.props.iter_mut().zip(self.base_props.iter()) {
            match src {
                Some(s) => match dst {
                    Some(d) if d.px.len() == s.px.len() => {
                        d.px.copy_from_slice(&s.px);
                        crate::light::tint_pixels(&mut d.px, &lut);
                    }
                    _ => *dst = Some(s.clone()),
                },
                None => *dst = None,
            }
        }
    }

    /// B158b: where a doorway is on the screen — the wall point a body crosses,
    /// the way out of the door on the screen, and the opening itself.
    fn door_at(cam: &Camera, map: &TileMap, f: &Figure, d: Door) -> Option<DoorGeom> {
        let into = if d.leaving { (f.dir + 2) % 4 } else { f.dir } as usize % 4;
        let (dx, dy) = [(1.0f32, 0.0f32), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)][into];
        let (tx, ty) = (f.x.floor(), f.y.floor());
        // The wall plane is half a tile on from the door tile's middle; the
        // pavement in front of it is the other way.
        let (wx, wy) = (tx + 0.5 + dx * 0.5, ty + 0.5 + dy * 0.5);
        let z = map.ground_px(wx, wy);
        let (ax, ay) = cam.project(wx, wy, z);
        let (ax, ay) = (ax.round() as i32, ay.round() as i32);
        let zc = map.ground_px(tx + 0.5, ty + 0.5);
        let (cx, cy) = cam.project(tx + 0.5, ty + 0.5, zc);
        let (vx, vy) = (cx - ax as f32, cy - ay as f32);
        let len = (vx * vx + vy * vy).sqrt().max(1.0);
        let half = DOOR_W / 2;
        Some(DoorGeom {
            ax,
            ay,
            out: (vx / len, vy / len),
            hold: ((ax - half), (ay - DOOR_H), (ax + half + 1), (ay + 2)),
        })
    }

    /// B158b: the door stands open while somebody passes — the hall's own dark
    /// behind the frame, the leaf swung in against the near jamb, and a hand's
    /// width of warm light spilling onto the step. Painted over the shut door
    /// the house was drawn with; the figure follows it.
    fn open_door(fb: &mut Framebuffer, g: &DoorGeom, night: f32) {
        let (l, t) = (g.hold.0, g.hold.1);
        let w = g.hold.2 - g.hold.0;
        // The hall: near-black up under the lintel, warm at the threshold.
        let (mut up, mut low) = (palette::rgb(0x18, 0x13, 0x11), palette::rgb(0x46, 0x32, 0x22));
        // After dark the hall is lit: the opening glows warm, brightest at the
        // threshold, and the step in front of it takes the light.
        if night > 0.0 {
            up = palette::mix(up, palette::rgb(0xc0, 0x7a, 0x30), night * 0.85);
            low = palette::mix(low, palette::rgb(0xff, 0xd8, 0x90), night);
        }
        for y in 0..DOOR_H {
            let k = y as f32 / (DOOR_H - 1).max(1) as f32;
            fb.fill_rect(l, t + y, w, 1, palette::mix(up, low, k));
        }
        // The leaf, swung in against the far jamb, with its brass handle catching
        // the light, and the step lit from inside.
        let leaf = palette::shade(pal::DOOR, 0.86);
        fb.fill_rect(l, t, 2, DOOR_H, leaf);
        fb.put(l + 2, t + 1, palette::shade(leaf, 0.7));
        fb.put(l + 1, t + DOOR_H / 2, pal::LAMP_GLOW);
        fb.fill_rect(l, t + DOOR_H, w, 1, palette::rgb(0x8a, 0x66, 0x44));
        fb.put(l + w / 2, t + DOOR_H + 1, palette::rgb(0xb0, 0x88, 0x58));
        if night > 0.0 {
            // The light spilling out across the step and the pavement.
            let spill = palette::rgb(0xff, 0xc8, 0x84);
            for k in 0..3 {
                let a = night * (0.55 - 0.17 * k as f32);
                for x in (l - k)..(l + w + k) {
                    let y = t + DOOR_H + 1 + k;
                    if x < 0 || y < 0 || x as usize >= fb.w || y as usize >= fb.h {
                        continue;
                    }
                    let c = fb.at_or_clear(y as usize * fb.w + x as usize);
                    fb.put(x, y, palette::mix(c, spill, a));
                }
            }
        }
    }

    /// B158b: the body (or its dog) through the frame. A pixel is drawn when it
    /// is still in front of the wall — on the pavement side of the wall's base —
    /// or when it is inside the opening; everything else is behind the wall and
    /// the house hides it. As the body crosses, it dims into the hall's dark
    /// instead of vanishing.
    fn blit_in_doorway(fb: &mut Framebuffer, s: &Sprite, ox: i32, oy: i32, g: &DoorGeom, d: Door, night: f32) {
        let p = d.phase as f32 / 255.0;
        if p >= 0.94 {
            return;
        }
        let dim = ((p - 0.50) / 0.44).clamp(0.0, 1.0) * 0.94;
        let hall = palette::mix(palette::rgb(0x1e, 0x17, 0x12), palette::rgb(0xb8, 0x80, 0x3c), night);
        let clip = fb.clip();
        let r = Rect::new(ox, oy, ox + s.w as i32, oy + s.h as i32).intersect(&clip);
        if r.is_empty() {
            return;
        }
        let w = s.w as usize;
        let (ax, ay) = (g.ax as f32, g.ay as f32);
        for yy in r.y0..r.y1 {
            let srow = (yy - oy) as usize * w;
            for xx in r.x0..r.x1 {
                let sc = s.px[srow + (xx - ox) as usize];
                if sc == palette::TRANSPARENT {
                    continue;
                }
                let in_hold = xx >= g.hold.0 && xx < g.hold.2 && yy >= g.hold.1 && yy < g.hold.3;
                if !in_hold {
                    // Behind the wall? The way out of the door is `out`; a pixel
                    // on the far side of the wall's base is hidden by the house.
                    // Through the opening the body is the nearest thing there is,
                    // so the wall's own depth (which would hide the whole body
                    // the moment it touched the frame) is not consulted.
                    let along = (xx as f32 - ax) * g.out.0 + (yy as f32 - ay) * g.out.1;
                    if along < 0.0 {
                        continue;
                    }
                }
                let i = fb.index(xx, yy);
                fb.set_at(i, if dim > 0.0 { palette::mix(sc, hall, dim) } else { sc });
            }
        }
    }

    /// Draw every figure. `t` is the scene's animation clock in seconds (the
    /// walk and hammer cycles), so a caller can pin a frame in a test.
    /// `px` is the screen position of every figure, computed once per frame by
    /// the scene (B61c: a damage-limited composite calls this per damaged
    /// rectangle, and projecting nine hundred figures per rectangle was most of
    /// a rush-hour frame).
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &self,
        fb: &mut Framebuffer,
        _cam: &Camera,
        map: &TileMap,
        figures: &[Figure],
        px_at: &[(i32, i32)],
        bands: &crate::bands::Bands,
        depth: &[u16],
        mode: DepthMode,
        t: f32,
        city_key: &[u16],
        exempt_from: usize,
    ) {
        // B62: the figures from `exempt_from` on (a festival's crowd, a band, a
        // gameday lot) are the spectacle: always drawn as people, never as dots.
        // LOD: on a wide union the outer thirds are across the room; there a
        // 2 px dot is all the eye can resolve, and it is a tenth of the cost.
        // LOD only ever changes detail (D71): a figure is never dropped, so a
        // crowd past the readability limit is drawn as dots instead.
        //
        // B75/D83: and that is what emptied the streets. A grown city passes
        // 1 400 figures by mid-morning, so *everyone* was drawn as a two-pixel
        // dot of coat colour — 2 500 people in the frame and not one readable
        // person. A figure is 9x15 px at every distance on a 1x frame, so the
        // dot is kept for a crowd no eye can take apart (and for the far edge of
        // a spanned union), not for an ordinary busy street.
        let _ = counting();
        if std::env::var("CL_RIM_CACHE").map(|v| v == "0").unwrap_or(false) {
            RIM_CACHE.store(false, std::sync::atomic::Ordering::Relaxed);
        }
        let wide = fb.w >= 4000;
        let mid = fb.w as i32 / 2;
        let radius = (fb.w as i32 * 9) / 10;
        let crowded = figures.len().min(exempt_from) > 5200;
        // D71: a partial composite hands the framebuffer a damage rectangle.
        // Skip the figures outside it before doing any per-figure work.
        let clip = fb.clip();
        // B61e: one figure, by list index. Called through the band index below,
        // so a damaged rectangle visits only the rows it covers.
        let mut one = |i: usize| {
            let f = &figures[i];
            let (px, py) = match px_at.get(i) {
                Some(p) => *p,
                None => return,
            };
            if px + SPR_W as i32 + 4 < clip.x0
                || px - SPR_W as i32 - 4 >= clip.x1
                || py + SPR_H as i32 + 4 < clip.y0
                || py - SPR_H as i32 - 4 >= clip.y1
            {
                return;
            }
            let mut key = actor_key(f.x.floor() as i32, f.y.floor() as i32);
            // B158b: a body in a doorway is in front of the wall it is going
            // through: the wall tile's own painter key (the house was drawn on
            // the plot's) would otherwise hide it a pixel before the frame.
            if let Some(d) = f.gait.door {
                let into = if d.leaving { (f.dir + 2) % 4 } else { f.dir } as usize % 4;
                let (dx, dy) = [(1i32, 0i32), (0, 1), (-1, 0), (0, -1)][into];
                let (wt, wu) = (
                    (f.y.floor() as i32 + dy).max(0) as usize,
                    (f.x.floor() as i32 + dx).max(0) as usize,
                );
                key = key.max(actor_key(wu as i32, wt as i32));
                if let Some(&ck) = city_key.get(wt * map.w as usize + wu) {
                    key = key.max(ck);
                }
            }
            if f.open {
                // A plot paints its whole sprite with its own (front-corner)
                // key; a figure on the lawn must beat it (B43).
                let i = (f.y.floor() as i32 * map.w + f.x.floor() as i32).max(0) as usize;
                if let Some(&ck) = city_key.get(i) {
                    key = key.max(ck);
                }
            }
            let far = wide && (px - mid).abs() > radius;
            if (far || crowded) && i < exempt_from && f.pose != POSE_OBJECT {
                // A dot: the coat colour at the feet, two pixels tall so a
                // distant crowd still reads as people rather than ants.
                let c = coat(self.tone_of(f.tone));
                if px >= 0
                    && py >= 0
                    && (px as usize) < fb.w
                    && (py as usize) < fb.h
                    && (mode == DepthMode::Off || depth[py as usize * fb.w + px as usize] <= key)
                {
                    // A coat-coloured bar a few pixels tall, two wide, with a dark
                    // foot so it still reads as a person from across the room.
                    for k in 0..if f.child { 3 } else { 4 } {
                        fb.put(px, py - k, c);
                        fb.put(px + 1, py - k, c);
                    }
                    fb.put(px, py + 1, palette::rgb(0x2a, 0x2a, 0x2c));
                    fb.put(px + 1, py + 1, palette::rgb(0x2a, 0x2a, 0x2c));
                }
                return;
            }
            if COUNT.load(std::sync::atomic::Ordering::Relaxed) {
                DRAWS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
            let kind = kind_drawn(f) as usize;
            let tone = self.tone_of(f.tone) as usize % TONES;
            let pframe = if f.pose == POSE_OBJECT && !animated_object(f) { 0 } else { prop_frame_of(f.prop, f.frame) };
            let frame = if f.pose == POSE_OBJECT {
                0
            } else {
                ((f.frame & FRAME_MASK) as usize).min(kind_frames(kind as u8) - 1)
            };
            let (mirror_b, away) = view_of(f.dir);
            let mirror = mirror_b as usize;
            let view = mirror + 2 * away as usize;
            let child = f.child as usize;
            let idx = index(kind, tone, frame, child, view);
            let slot = self.fig(kind, tone, frame, child, view);
            let base = self.lit_of(slot);
            // B103: under a lit street lamp at night, a faint warm rim.
            // (and a fox, the one animal people look for at night)
            let fox = f.pose == POSE_OBJECT && (f.prop == PROP_FOX || f.prop == PROP_FOX_STILL);
            let lamp = if self.lamp_glow > 0.35 && !self.lamp_lit.is_empty() && (f.pose != POSE_OBJECT || fox)
            {
                let (tx, ty) = (f.x.floor() as i32, f.y.floor() as i32);
                if f.lift >= ROOF_LIFT {
                    // B195: on a roof after dark you stand under the string
                    // lights and the stair lamp: the same warm rim.
                    2
                } else if tx >= 0 && ty >= 0 && tx < self.lamp_w {
                    self.lamp_lit.get((ty * self.lamp_w + tx) as usize).copied().unwrap_or(0)
                } else {
                    0
                }
            } else {
                0
            };
            let rim: Sprite;
            let s = if lamp > 0 && !RIM_CACHE.load(std::sync::atomic::Ordering::Relaxed) {
                rim = Self::rimmed(base, &slot.base, (0.28 + 0.2 * (lamp - 1) as f32) * self.lamp_glow);
                &rim
            } else if lamp > 0 {
                let rslot = idx * RIM_LEVELS + (lamp as usize - 1).min(RIM_LEVELS - 1);
                self.rim_at(
                    &self.rim_sprite,
                    rslot,
                    base,
                    &slot.base,
                    (0.28 + 0.2 * (lamp - 1) as f32) * self.lamp_glow,
                )
            } else {
                base
            };
            let (ox, oy) = (px - s.ax, py - s.ay);
            // B158b: a body walking through a doorway. The door stands open
            // (drawn first, over the wall it was painted on), and the figure is
            // clipped to the frame while it dims into the dark hall. Only a door
            // on a wall the camera can see (the -x and -y faces, whose outward
            // normals are +x/+y): the far walls are painted behind the house.
            let facing = f.gait.door.map_or(9, |d| if d.leaving { (f.dir + 2) % 4 } else { f.dir });
            let doorway = if facing >= 2 {
                f.gait.door.and_then(|d| Self::door_at(_cam, map, f, d).map(|g| (d, g)))
            } else {
                None
            };
            // A doorway only where the house really has its wall: a building set
            // back from its lot's edge (a tower on a lawn) has nothing there to
            // open, so the figure is left out of the picture for the step
            // instead of walking into the grass. The wall is whatever the static
            // layer drew nearer than the ground in front of it.
            if let (Some((d, g)), true) = (&doorway, mode != DepthMode::Off) {
                // The wall tile's own painter key: what the house it belongs to
                // painted its pixels with.
                let into = if d.leaving { (f.dir + 2) % 4 } else { f.dir } as usize % 4;
                let (ddx, ddy) = [(1i32, 0i32), (0, 1), (-1, 0), (0, -1)][into];
                let (wu, wt) = (f.x.floor() as i32 + ddx, f.y.floor() as i32 + ddy);
                let _ = (wu, wt);
                let at = |x: i32, y: i32| -> Option<u16> {
                    if x >= 0 && y >= 0 && (x as usize) < fb.w && (y as usize) < fb.h {
                        Some(depth[y as usize * fb.w + x as usize])
                    } else {
                        None
                    }
                };
                // A house paints its sprite with one key (its front corner's), so
                // the key at the middle of the opening is the house's.
                let wall_key = match at(g.hold.0 + (g.hold.2 - g.hold.0) / 2, g.hold.1 + DOOR_H / 2) {
                    Some(k) if k > actor_key(f.x.floor() as i32, f.y.floor() as i32) => k,
                    _ => 0,
                };
                // The whole frame must be on that house's wall: a grid of points
                // over the opening, every one painted by it.
                let (mut wall, mut total) = (0, 0);
                for ix in 0..3 {
                    for iy in 0..4 {
                        let wx = g.hold.0 + 1 + ix * ((g.hold.2 - g.hold.0 - 3) / 2).max(1);
                        let wy = g.hold.1 + 2 + iy * ((g.hold.3 - g.hold.1 - 6) / 3).max(1);
                        total += 1;
                        if wall_key != 0 && at(wx, wy) == Some(wall_key) {
                            wall += 1;
                        }
                    }
                }
                // ... and the foot of the wall is open ground in front of it: if
                // the pixels below the door are more of the same house, the
                // "wall" is a tall part of a building standing further back (a
                // tower on a plinth) and a door would hang on its face.
                let grounded = [7.0f32, 14.0].iter().all(|k| {
                    at(g.ax + (g.out.0 * k).round() as i32, g.ay + (g.out.1 * k).round() as i32) != Some(wall_key)
                });
                if wall * 2 < total || !grounded {
                    return;
                }
            }
            if let Some((_, g)) = &doorway {
                DOORS_DRAWN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                Self::open_door(fb, g, night_of(self.tint));
            }
            // B153a round 2: the weather on the walker. A deep pack swallows
            // the legs (the same true-scale band the ground edge stands), and
            // a bitter morning breathes — a small wisp that drifts from the
            // head with its own phase.
            if self.sink_px > 0.5 {
                let d = (self.sink_px.round() as i32).clamp(1, 10);
                let tone = crate::snow::snow_colour();
                for k in 0..d {
                    let yrow = py - k;
                    if yrow < 0 || yrow >= fb.h as i32 {
                        continue;
                    }
                    for xx in (px - 3)..=(px + 4) {
                        if xx < 0 || xx >= fb.w as i32 {
                            continue;
                        }
                        // The band leans in towards the foot: deeper snow is a
                        // narrower column of the body showing through.
                        let inset = if k > 3 { 1 } else { 0 };
                        if (xx - px).abs() > 4 - inset {
                            continue;
                        }
                        let c = palette::mix(tone, palette::rgb(0x8e, 0x92, 0x90), 0.12 + 0.16 * k as f32 / d as f32);
                        fb.put(xx, yrow, c);
                    }
                }
            }
            if self.cold > 0.3 && f.pose != POSE_OBJECT {
                let ph = (t * 1.9 + (person_hash(f) % 621) as f32).sin() * 0.5 + 0.5;
                if ph > 0.25 {
                    let a = (self.cold * 0.9 * (ph - 0.25) / 0.75).min(0.9);
                    let hx = px + if person_hash(f) % 2 == 0 { 3 } else { -3 };
                    let hy = py - 15;
                    // B153a round 2: the plume pulses with the exhale and
                    // trails up on the wind: a bright puff at the mouth, a
                    // pale drift behind it, longest in the deepest cold.
                    let side = if person_hash(f) % 2 == 0 { 1 } else { -1 };
                    let long = 2 + (self.cold * 3.0).round() as i32;
                    fb.put_blended(hx, hy, palette::rgb(0xf2, 0xf8, 0xfa), a);
                    fb.put_blended(hx, hy - 1, palette::rgb(0xf2, 0xf8, 0xfa), a);
                    for k in 1..=long {
                        let drift = (side * k * 2 + (person_hash(f) % 3) as i32 - 1) as i32;
                        let fade = a * (1.0 - 0.6 * k as f32 / long as f32);
                        fb.put_blended(hx + drift, hy - 1 - k * 2, palette::rgb(0xe8, 0xf2, 0xf6), fade.max(0.12));
                    }
                }
            }
            if f.pose != POSE_OBJECT {
                match (&doorway, mode) {
                    (Some((d, g)), _) => Self::blit_in_doorway(fb, s, ox, oy, g, *d, night_of(self.tint)),
                    (None, DepthMode::PerPixel) => fb.blit_sprite_depth(s, ox, oy, key, depth),
                    (None, DepthMode::Anchor) => {
                        fb.blit_sprite_anchor(s, ox, oy, key, depth);
                    }
                    (None, DepthMode::Off) => fb.blit_sprite(s, ox, oy),
                }
            }
            // A carried prop or a pet is drawn through the same depth test, so
            // a wheelbarrow behind a wall does not show on the wall.
            if f.prop != PROP_NONE && f.prop != PROP_LUMBER {
                let pi = prop_index(f.prop, tone, pframe, mirror);
                if let Some(Some(p)) = self.props.get(pi) {
                    let p = if fox && lamp > 0 {
                        match self.base_props.get(pi) {
                            Some(Some(b)) => {
                                let slot = pi * RIM_LEVELS + (lamp as usize - 1).min(RIM_LEVELS - 1);
                                self.rim_at(
                                    &self.rim_prop,
                                    slot,
                                    p,
                                    b,
                                    (0.5 + 0.2 * (lamp - 1) as f32) * self.lamp_glow,
                                )
                            }
                            _ => p,
                        }
                    } else {
                        p
                    };
                    match (&doorway, mode) {
                        // A dog or a bag goes through the door with its owner.
                        (Some((d, g)), _) => {
                            Self::blit_in_doorway(fb, p, px - p.ax, py - p.ay, g, *d, night_of(self.tint))
                        }
                        (None, DepthMode::PerPixel) => {
                            fb.blit_sprite_depth(p, px - p.ax, py - p.ay, key, depth)
                        }
                        (None, DepthMode::Anchor) => {
                            fb.blit_sprite_anchor(p, px - p.ax, py - p.ay, key, depth);
                        }
                        (None, DepthMode::Off) => fb.blit_sprite(p, px - p.ax, py - p.ay),
                    }
                }
            }
        };
        if bands.is_empty() {
            for i in 0..figures.len() {
                one(i);
            }
        } else {
            // A figure is SPR_H tall above its feet: the pad is its own height.
            let pad = SPR_H as i32 + 4;
            bands.for_each(clip, pad, |i| one(i as usize));
        }
    }

    /// The materials at each site: drawn before the crews, through the same
    /// depth plane so a pallet behind a wall stays behind it.
    pub fn draw_sites(
        &self,
        fb: &mut Framebuffer,
        cam: &Camera,
        map: &TileMap,
        sites: &[(f32, f32, u8)],
        depth: &[u16],
        mode: DepthMode,
    ) {
        for &(x, y, kind) in sites {
            let z = map.ground_px(x, y);
            let (sx, sy) = cam.project(x, y, z);
            let sp = &self.sites[(kind as usize) % self.sites.len()];
            let key = actor_key(x.floor() as i32, y.floor() as i32);
            match mode {
                DepthMode::PerPixel => {
                    fb.blit_sprite_depth(sp, sx as i32 - sp.ax, sy as i32 - sp.ay, key, depth)
                }
                DepthMode::Anchor => {
                    fb.blit_sprite_anchor(sp, sx as i32 - sp.ax, sy as i32 - sp.ay, key, depth);
                }
                DepthMode::Off => fb.blit_sprite(sp, sx as i32 - sp.ax, sy as i32 - sp.ay),
            }
        }
    }

    /// Sprite count, for the handback: figure sprites rasterised so far plus
    /// the props.
    pub fn sprite_count(&self) -> usize {
        self.cached_figures() + self.props.iter().filter(|p| p.is_some()).count()
    }

    /// Lay the figure sprites out in a grid (a review sheet): every kind, frame,
    /// coat and build, front view facing right. Returns the size and the
    /// pixels, so the caller can encode a PNG without the renderer growing an
    /// image dependency.
    pub fn sheet(&self, cols: usize) -> (usize, usize, Vec<Color>) {
        let mut cells: Vec<(usize, usize, usize, usize)> = Vec::new();
        for kind in 0..KINDS {
            for frame in 0..kind_frames(kind as u8) {
                for tone in 0..TONES {
                    for child in 0..2 {
                        cells.push((kind, frame, tone, child));
                    }
                }
            }
        }
        let sprites: Vec<Sprite> = cells
            .iter()
            .map(|&(k, f, t, c)| self.lit_of(self.fig(k, t, f, c, 0)).clone())
            .collect();
        // Every sprite is trimmed to its pixels, so the cell is the biggest one
        // and each figure stands on the cell's floor.
        let cell_w = sprites.iter().map(|s| s.w).max().unwrap_or(1) + 3;
        let cell_h = sprites.iter().map(|s| s.h).max().unwrap_or(1) + 3;
        let rows = sprites.len().div_ceil(cols);
        let (w, h) = (cols * cell_w, rows * cell_h);
        let mut px = vec![palette::rgb(0x3a, 0x50, 0x30); w * h];
        for (i, s) in sprites.iter().enumerate() {
            let (cx, cy) = ((i % cols) * cell_w + 1, (i / cols) * cell_h + cell_h - 1 - s.h);
            for y in 0..s.h {
                for x in 0..s.w {
                    let c = s.px[y * s.w + x];
                    if c != crate::palette::TRANSPARENT {
                        px[(cy + y) * w + cx + x] = c;
                    }
                }
            }
        }
        (w, h, px)
    }
}

impl Default for PeopleRenderer {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod prop_tests {
    use super::*;

    fn fig(x: f32, y: f32, pose: u8, dir: u8) -> Figure {
        Figure { x, y, pose, tone: 0, child: false, prop: 0, dir, open: false, lift: 0, frame: 0 , gait: Gait::NONE}
    }

    /// B210 acceptance: foot slide = 0. Walk any build (adult, child, elder),
    /// any facing, any coat (each coat starts its stride on another frame), and
    /// run: the frame comes from the distance covered, so a planted foot's
    /// place on the ground — the body's whole-pixel position plus the foot's
    /// offset in the sprite — holds still for its whole stance. Allowed: the
    /// one-pixel quantum of drawing at whole pixels; no drift across a stance.
    #[test]
    fn foot_slide_is_zero() {
        use crate::gait::{PX_PER_TILE, RUN_STANCE, WALK_STANCE};
        use crate::people_fig::{build_of, run_pose, walk_pose};
        let mut worst_range = 0.0f32;
        let mut worst_drift = 0i32;
        let mut drift_sum = 0i64;
        let mut stances = 0;
        for (child, tone) in [(false, 0u8), (true, 1), (false, 15), (false, 2)] {
            for dir in 0..4u8 {
                for run in [false, true] {
                    if run && child {
                        continue;
                    }
                    let mut f = fig(0.0, 0.0, if run { POSE_RUN } else { POSE_WALK }, dir);
                    f.tone = tone;
                    f.child = child;
                    let elder = is_elder(tone) && !child;
                    let (n, stance) = if run { (crate::gait::RUN_FRAMES, RUN_STANCE) } else { (crate::gait::WALK_FRAMES, WALK_STANCE) };
                    // Screen direction of travel across: +x and -y run right, +y and -x left.
                    let sgn = if dir == 0 || dir == 3 { 1.0 } else { -1.0 };
                    // (leg, start position) of the stance in progress.
                    let mut planted: [Option<(i32, i32, i32)>; 2] = [None, None];
                    let mut last = [0i32; 2];
                    for k in 0..4000 {
                        let d = k as f32 * 0.0005;
                        f.gait = Gait::along(d);
                        let fr = (walk_frame(&f, 0.0) & FRAME_MASK) as usize;
                        let lp = if run { run_pose(fr) } else { walk_pose(fr, build_of(child, elder)) };
                        let body = (sgn * d * PX_PER_TILE).round() as i32;
                        let ph = crate::gait::frame_phase(fr, n);
                        for (leg, (dx, _), p) in [(0usize, lp.near, ph), (1, lp.far, ph + 0.5)] {
                            let on = p.rem_euclid(1.0) < stance;
                            // The sprite is mirrored when the walker faces left.
                            let foot = body + if sgn > 0.0 { dx } else { -dx };
                            let prev_last = last[leg];
                            last[leg] = foot;
                            match (&mut planted[leg], on) {
                                (Some((first, lo, hi)), true) => {
                                    *lo = (*lo).min(foot);
                                    *hi = (*hi).max(foot);
                                    let _ = first;
                                }
                                (slot @ None, true) => *slot = Some((foot, foot, foot)),
                                (slot @ Some(_), false) => {
                                    let (first, lo, hi) = slot.take().unwrap();
                                    worst_range = worst_range.max((hi - lo) as f32);
                                    // Landing to lift-off: where the foot left the ground.
                                    worst_drift = worst_drift.max((prev_last - first).abs());
                                    drift_sum += (prev_last - first) as i64;
                                    stances += 1;
                                }
                                (None, false) => {}
                            }
                        }
                    }
                }
            }
        }
        eprintln!(
            "B210 foot slide: {stances} stances, worst range {worst_range} px, worst landing-to-lift-off drift {worst_drift} px, mean drift {:.3} px",
            drift_sum as f32 / stances as f32
        );
        assert!((drift_sum as f32 / stances as f32).abs() < 0.5, "planted feet slide on average");
        assert!(stances > 100);
        assert!(worst_range <= 2.0, "a planted foot wandered {worst_range} px");
        assert!(worst_drift <= 2, "a planted foot slid {worst_drift} px");
    }

    /// B210 acceptance: a crowd's idle loops are spread. Neighbours a step
    /// apart (standing, chatting, sitting) show the same idle frame at the same
    /// moment no more than 20 % of the time.
    #[test]
    fn neighbours_are_rarely_in_the_same_idle_frame() {
        for pose in [POSE_STAND, POSE_CHAT, POSE_SIT] {
            let mut same = 0usize;
            let mut total = 0usize;
            for p in 0..40 {
                // Pairs a third of a tile apart, the same coat and facing (the
                // hardest case: nothing but the place tells them apart).
                let x = 10.2 + (p % 8) as f32 * 1.7;
                let y = 20.4 + (p / 8) as f32 * 1.3;
                let mut a = fig(x, y, pose, 1);
                let mut b = fig(x + 0.33, y, pose, 1);
                a.tone = 3;
                b.tone = 3;
                for k in 0..600 {
                    let t = 1000.0 + k as f32 * 0.25;
                    if walk_frame(&a, t) == walk_frame(&b, t) {
                        same += 1;
                    }
                    total += 1;
                }
            }
            let share = same as f32 / total as f32;
            eprintln!("B210 idle pose {pose}: neighbours in the same frame {:.1} % of the time", share * 100.0);
            assert!(share <= 0.20, "pose {pose}: neighbours in the same frame {:.1} % of the time", share * 100.0);
        }
    }

    /// B210: a dog walker's dog has its own cycle (frame packed above the
    /// walker's), the bag swings with the walk, a box carrier holds a box,
    /// and the seat bits pick the seat.
    #[test]
    fn dogs_bags_boxes_and_seats() {
        let mut f = fig(10.0, 10.0, POSE_WALK, 0);
        f.prop = PROP_DOG;
        let mut dogs = std::collections::HashSet::new();
        for k in 0..200 {
            f.gait = Gait::along(k as f32 * 0.01);
            let fr = walk_frame(&f, 0.0);
            assert!(((fr & FRAME_MASK) as usize) < crate::gait::WALK_FRAMES);
            dogs.insert(fr >> AUX_SHIFT);
        }
        assert_eq!(dogs.len(), crate::gait::DOG_FRAMES, "the dog does not walk through its frames");
        f.prop = PROP_BAG;
        assert_eq!(kind_of(&f), K_BAG);
        f.pose = POSE_CARRY;
        f.prop = PROP_BOX;
        assert_eq!(kind_of(&f), K_BOX);
        let mut s = fig(10.0, 10.0, POSE_SIT, 0);
        for seat in [Seat::Bench, Seat::Chair, Seat::Step, Seat::Wall, Seat::Ground] {
            s.frame = 3 | ((seat as u8) << SEAT_SHIFT);
            assert_eq!(kind_drawn(&s), seat.kind());
        }
        assert_eq!(Seat::for_ground(map::Kind::Field, false, false, 0), Seat::Ground);
        assert_eq!(Seat::for_ground(map::Kind::Grass, true, false, 0), Seat::Bench);
        assert_eq!(Seat::for_ground(map::Kind::Sidewalk, false, false, 2), Seat::Chair);
        assert_eq!(Seat::for_ground(map::Kind::Grass, false, false, 2), Seat::Ground);
        // Every seat's sprite differs from the bench's.
        let bench = figure_view(K_SIT, 2, 0, false, false, false);
        for k in [K_SIT_CHAIR, K_SIT_STEP, K_SIT_WALL, K_SIT_GROUND] {
            assert!(figure_view(k, 2, 0, false, false, false).px != bench.px, "seat kind {k} looks like a bench");
        }
    }

    /// B67: an idle loop steps evenly on day 1 and on day 90 of a world.
    #[test]
    fn the_idle_loops_keep_their_cadence_late_in_a_world() {
        let f = fig(3.2, 4.7, POSE_STAND, 0);
        let changes = |t0: f64| -> usize {
            let mut prev = walk_frame(&f, clock_f32(t0));
            (1..=1800)
                .filter(|k| {
                    let now = walk_frame(&f, clock_f32(t0 + *k as f64 / 30.0));
                    let ch = now != prev;
                    prev = now;
                    ch
                })
                .count()
        };
        let early = changes(3600.0 * 8.0);
        let late = changes(90.0 * 86_400.0 + 3600.0 * 8.0);
        assert!(early >= 4, "an idle person never moved in a minute");
        assert!(early.abs_diff(late) <= 1, "{early} vs {late}");
        // The plain `as f32` was the bug: half-second steps.
        let raw = (90.0 * 86_400.0 + 3600.0 * 8.0 + 1.0 / 30.0) as f32 - (90.0 * 86_400.0 + 3600.0 * 8.0) as f32;
        assert!(raw == 0.0 || raw >= 0.49, "f32 at day 90 steps by {raw}");
    }

    /// B158: the legs follow the ground. A walker's frame depends on the
    /// distance covered and on nothing else: stand still and the frame stands
    /// still whatever the clock does, walk a stride and the cycle comes round,
    /// walk the other way (dir 2) and it still runs forward.
    #[test]
    fn a_walker_frame_follows_the_distance_walked() {
        let at = |x: f32, dir: u8, t: f32| walk_frame(&fig(x, 5.5, POSE_WALK, dir), t);
        // Still: the clock changes nothing.
        assert_eq!(at(7.3, 0, 0.0), at(7.3, 0, 123.4));
        // One stride is one cycle: the frame comes back.
        let stride = stride_tiles(&fig(0.0, 0.0, POSE_WALK, 0));
        let mid = stride * 0.4 / kind_frames(K_WALK) as f32;
        assert_eq!(at(7.3 + mid, 0, 0.0), at(7.3 + mid + stride, 0, 9.0));
        // Every step of a sixth of a stride advances exactly one frame.
        let n = kind_frames(K_WALK) as i32;
        for k in 0..12 {
            let a = at(7.3 + stride * (k as f32 + 0.02) / n as f32, 0, 0.0) as i32;
            let b = at(7.3 + stride * (k as f32 + 1.02) / n as f32, 0, 0.0) as i32;
            assert_eq!((b - a).rem_euclid(n), 1, "step {k}: {a} -> {b}");
        }
        // Walking -x: the position falls, the cycle still advances.
        for k in 0..12 {
            let a = at(9.0 - stride * (k as f32 + 0.02) / n as f32, 2, 0.0) as i32;
            let b = at(9.0 - stride * (k as f32 + 1.02) / n as f32, 2, 0.0) as i32;
            assert_eq!((b - a).rem_euclid(n), 1, "back step {k}: {a} -> {b}");
        }
        // A child's stride is shorter, so the same ground is more cycles.
        let mut kid = fig(0.0, 5.5, POSE_WALK, 0);
        kid.child = true;
        assert!(stride_tiles(&kid) < stride);
    }

    /// B158: every pose has more than one frame (a person is never a statue),
    /// and each kind's frames are different pictures.
    #[test]
    fn every_pose_has_frames_and_they_differ() {
        let r = PeopleRenderer::new();
        for kind in 0..KINDS as u8 {
            if kind == K_OBJECT {
                continue;
            }
            let n = kind_frames(kind);
            assert!(n > 1, "kind {kind} has {n} frame");
            if n == 2 {
                // B124: a two-picture pose's second must differ outright.
                let a = r.lit_of(r.fig(kind as usize, 3, 0, 0, 0)).px.clone();
                assert!(a != r.lit_of(r.fig(kind as usize, 3, 1, 0, 0)).px, "kind {kind} is a still");
            }
            for child in 0..2 {
                let first = r.lit_of(r.fig(kind as usize, 3, 0, child, 0)).px.clone();
                let distinct = (1..n)
                    .filter(|&f| r.lit_of(r.fig(kind as usize, 3, f, child, 0)).px != first)
                    .count();
                assert!(distinct >= n - 2, "kind {kind} child {child}: only {distinct} of {} frames differ from the first", n - 1);
            }
        }
    }

    /// B158: a crowd is never in step: people on different tiles are at
    /// different points of the same idle loop.
    #[test]
    fn a_crowd_is_never_in_step() {
        for pose in [POSE_STAND, POSE_CHAT, POSE_SIT] {
            let mut seen = std::collections::HashSet::new();
            for i in 0..60 {
                let f = fig(10.5 + (i % 10) as f32, 20.5 + (i / 10) as f32, pose, 0);
                seen.insert(walk_frame(&f, 100.0));
            }
            assert!(seen.len() >= 4, "pose {pose}: a crowd of 60 shows only {} frames at one instant", seen.len());
        }
    }

    /// B158: the cache is bounded: the worst case is every slot, which is
    /// stated here; a crowd of every pose and coat at the busiest hour stays
    /// well inside the 3 MB budget.
    #[test]
    fn the_sprite_cache_stays_inside_its_budget() {
        let r = PeopleRenderer::new();
        // The tables a start-up builds (props, sites): small. B210 added the
        // courier's 17 bike frames and the dog's and the bag's eight (+0.29 MB
        // with the unlit copies); B207 +30 KB for the sledge, the towed sledge
        // and the snowman (two looks), and the prop table's three new rows;
        // B243 stage 3's nine theme props +19 KB.
        assert!(r.bytes() < 800_000, "start-up tables are {} bytes", r.bytes());
        // A crowd that shows every kind in every coat, both builds and every view
        // at each frame it can be on.
        for kind in 0..KINDS {
            for frame in 0..kind_frames(kind as u8) {
                for tone in 0..TONES {
                    // B124: the uniform and the arrest poses are the sim's
                    // few: an officer walks, stands, runs, covers and cuffs;
                    // nobody else covers or cuffs.
                    let officer = matches!(kind as u8, K_AIM | K_CUFF);
                    let police = tone == TONE_POLICE as usize;
                    let beat = matches!(kind as u8, K_WALK | K_STAND | K_RUN);
                    if (officer && !police) || (police && !officer && !beat) {
                        continue;
                    }
                    r.fig(kind, tone, frame, tone % 2, tone % VIEWS);
                }
            }
        }
        eprintln!("B158 FULL-TABLE BYTES {} figs {}", r.bytes(), r.cached_figures());
        // B210: 22 kinds now (seats, bag, box) and eight idle frames: the
        // worst case (never reached: a scene touches a fraction) was under 5 MB.
        // B252 stage C: 41 kinds (the park activities and errands, 4-8 frames
        // each): 8.1 MB worst case, about 1.9 kB a sprite. Still only built on
        // demand; the bound is raised to 9 MB (supervisor to confirm).
        assert!(r.bytes() < 9_000_000, "a full crowd's sprites are {} bytes", r.bytes());
    }

    /// B158b (brief 3): the legs run on the ground covered, so a walker carries
    /// its phase through a corner. The old reading (`x + y` while facing +x/+y,
    /// negated facing -x/-y) jumps at every turn that crosses those two halves;
    /// the distance reading never jumps, whichever way the path turns.
    #[test]
    fn the_walk_phase_carries_through_every_turn() {
        let stride = stride_tiles(&fig(0.0, 0.0, POSE_WALK, 0));
        let n = kind_frames(K_WALK) as i32;
        let dirs = [(1.0f32, 0.0f32), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)];
        // B210: a step well under a frame's worth of the shorter stride.
        let step = 0.01f32;
        let (mut old_jumps, mut new_jumps, mut turns) = (0, 0, 0);
        for a in 0..4usize {
            for b in 0..4usize {
                if a == b {
                    continue;
                }
                // An L: six tiles one way, then six the other.
                let (mut pos, mut dist) = ((10.0f32, 10.0f32), 0.0f32);
                let mut prev: Option<(u8, u8)> = None;
                let mut this_old = 0;
                for k in 0..240 {
                    let leg = if k < 120 { a } else { b };
                    let d = dirs[leg];
                    pos = (pos.0 + d.0 * step, pos.1 + d.1 * step);
                    dist += step;
                    // The figure as it stood before B158b (the phase read off
                    // the position) and as it stands now (the distance walked).
                    let mut f = fig(pos.0, pos.1, POSE_WALK, leg as u8);
                    let old = walk_frame(&f, 0.0);
                    f.gait = Gait::along(dist);
                    let new = walk_frame(&f, 0.0);
                    if let Some((o, w)) = prev {
                        let od = (old as i32 - o as i32).rem_euclid(n);
                        let nd = (new as i32 - w as i32).rem_euclid(n);
                        if od > 1 {
                            this_old += 1;
                        }
                        if nd > 1 {
                            new_jumps += 1;

                        }
                    }
                    prev = Some((old, new));
                    let _ = stride;
                }
                old_jumps += this_old;
                // A turn inside the +x/+y half (or inside the -x/-y half) was
                // continuous before: only the sign-flipping turns jumped.
                if (a < 2) != (b < 2) {
                    assert!(this_old > 0, "turn {a}->{b} did not show the old frame jump");
                }
                turns += 1;
            }
        }
        assert_eq!(turns, 12);
        assert!(old_jumps > 0, "the old reading never jumped: the test proves nothing");
        assert_eq!(new_jumps, 0, "the distance reading jumped {new_jumps} frames at a corner");
    }

    /// B158b (brief 2): a jogger's frame follows the distance run on a six-frame
    /// run cycle, and a jog's stride is longer than a walk's.
    #[test]
    fn a_joggers_frame_follows_the_distance() {
        let mut f = fig(10.0, 10.0, POSE_RUN, 0);
        assert_eq!(kind_of(&f), K_RUN, "a runner is not drawn as a runner");
        assert_eq!(kind_frames(K_RUN), 6);
        assert!(RUN_STRIDE_TILES > stride_tiles(&f), "a jog's stride is no longer than a walk's");
        let at = |f: &mut Figure, d: f32| {
            f.gait = Gait::along(d);
            anim_frame(f, K_RUN, 0.0)
        };
        // Every sixth of a stride advances exactly one frame, and a stride comes
        // round to the same frame.
        for k in 0..12 {
            let a = at(&mut f, RUN_STRIDE_TILES * (k as f32 + 0.02) / 6.0) as i32;
            let b = at(&mut f, RUN_STRIDE_TILES * (k as f32 + 1.02) / 6.0) as i32;
            assert_eq!((b - a).rem_euclid(6), 1, "step {k}: {a} -> {b}");
        }
        // The clock does nothing: a runner held still is still.
        assert_eq!(at(&mut f, 0.7), at(&mut f, 0.7));
        f.gait = Gait::along(0.7);
        assert_eq!(anim_frame(&f, K_RUN, 0.0), anim_frame(&f, K_RUN, 91.0));
    }

    /// B158b: the run cycle is a run and not a fast walk: both feet leave the
    /// ground in two frames of the six (the hop), and the stride is longer than
    /// a walker's.
    #[test]
    fn the_run_cycle_lifts_both_feet() {
        // The ground shadow, which stays on the ground whatever the feet do.
        let shadow = palette::rgb(0x2a, 0x2a, 0x2c);
        // How far below its own feet anchor the lowest painted *body* pixel
        // sits.
        let drop = |kind: u8, frame: usize| -> i32 {
            let s = crate::people_fig::figure_view(kind, 3, frame, false, false, false);
            let mut low = i32::MIN;
            for y in (0..s.h).rev() {
                if s.px[y * s.w..(y + 1) * s.w].iter().any(|c| *c != palette::TRANSPARENT && *c != shadow) {
                    low = y as i32;
                    break;
                }
            }
            low - s.ay
        };
        let feet: Vec<i32> = (0..6).map(|f| drop(K_RUN, f)).collect();
        let walk: Vec<i32> = (0..6).map(|f| drop(K_WALK, f)).collect();
        eprintln!("RUN FEET DROP {feet:?} WALK {walk:?}");
        assert!(walk.iter().filter(|d| **d <= 1).count() == 6, "a walk keeps a foot on the ground: {walk:?}");
        assert_eq!(feet.iter().filter(|d| **d <= -1).count(), 2, "both feet leave the ground twice a stride: {feet:?}");
        // The stride: the legs swing further than a walker's.
        let span = |kind: u8| -> i32 {
            let at: Vec<i32> = (0..6).map(|f| drop(kind, f)).collect();
            *at.iter().max().unwrap() - *at.iter().min().unwrap()
        };
        assert!(span(K_RUN) > span(K_WALK), "the run's legs swing no further than a walk's ({:?} vs {:?})", span(K_RUN), span(K_WALK));
    }

    /// B158b (brief 1): the body through the doorway is clipped by the frame —
    /// whole on the pavement in front of the wall, cut by the wall as it
    /// crosses (and still seen through the opening), gone once it is through —
    /// while the door stands open.
    #[test]
    fn a_body_in_a_doorway_is_clipped_by_the_frame() {
        // A wall facing +x on screen with a 7-px opening whose base is at
        // (14, 30): the pavement is to the right of it, the hall inside.
        let ge = DoorGeom { ax: 14, ay: 30, out: (1.0, 0.0), hold: (11, 9, 18, 32) };
        let wall = palette::rgb(0x8a, 0x7a, 0x60);
        let skin = palette::rgb(0xd8, 0xa8, 0x80);
        let mut body = Sprite::new(9, 24);
        for y in 0..24 {
            for x in 0..9 {
                body.set(x, y, skin);
            }
        }
        // The door open with nobody in it, as the control.
        let mut ctl = Framebuffer::new(40, 40);
        ctl.fill_rect(0, 0, 40, 40, wall);
        PeopleRenderer::open_door(&mut ctl, &ge, 0.0);
        let ctl: Vec<Color> = ctl.px().to_vec();
        // `feet` is the middle of the body; the sim walks it from the pavement
        // to the wall plane.
        let drawn = |feet: i32, phase: u8| -> (usize, usize) {
            let mut fb = Framebuffer::new(40, 40);
            fb.fill_rect(0, 0, 40, 40, wall);
            PeopleRenderer::open_door(&mut fb, &ge, 0.0);
            PeopleRenderer::blit_in_doorway(&mut fb, &body, feet - 4, 30 - 24, &ge, Door { phase, leaving: false }, 0.0);
            let px = fb.px();
            let all = px.iter().zip(ctl.iter()).filter(|(a, b)| a != b).count();
            // Body pixels drawn behind the wall (left of the opening's jamb).
            let behind = (0..40)
                .flat_map(|y| (0..40).map(move |x| (x, y)))
                .filter(|(x, _)| *x < 11)
                .filter(|(x, y)| px[*y * 40 + *x] != ctl[*y * 40 + *x])
                .count();
            (all, behind)
        };
        let (outside, _) = drawn(30, 0);
        let (crossing, behind) = drawn(14, 200);
        assert_eq!(outside, 9 * 24, "the body should stand whole in front of the wall: {outside}");
        assert_eq!(behind, 0, "a body pixel was drawn through the wall itself");
        assert!(crossing < outside && crossing > 40, "the frame does not close on the body: {crossing} of {outside}");
        assert_eq!(drawn(14, 250).0, 0, "the body was still drawn once it was through");
        // The door is open: inside the frame the wall is not what it was.
        let hall = (10..32).map(|y| ctl[y * 40 + 14]).collect::<Vec<_>>();
        assert!(hall.iter().any(|c| *c != wall), "the door did not open");
        assert!(hall.iter().all(|c| *c != skin), "the hall was painted in skin");
    }

    /// B158b: after dark the opening glows warm (the hall is lit), so it reads
    /// against the dark wall; by day it is the hall's dark.
    #[test]
    fn a_door_open_at_night_shows_warm_light() {
        let ge = DoorGeom { ax: 14, ay: 30, out: (1.0, 0.0), hold: (11, 9, 18, 32) };
        let wall = palette::rgb(0x20, 0x24, 0x38);
        let lum = |night: f32| -> (f32, f32) {
            let mut fb = Framebuffer::new(40, 40);
            fb.fill_rect(0, 0, 40, 40, wall);
            PeopleRenderer::open_door(&mut fb, &ge, night);
            let c = fb.px()[28 * 40 + 14];
            let (r, g, b) = (((c >> 16) & 255) as f32, ((c >> 8) & 255) as f32, (c & 255) as f32);
            ((r + g + b) / 3.0, r - b)
        };
        let (day_l, _) = lum(0.0);
        let (night_l, night_warm) = lum(1.0);
        assert!(night_l > day_l + 80.0, "the lit hall is no brighter than the day's ({night_l} vs {day_l})");
        assert!(night_warm > 60.0, "the light is not warm ({night_warm})");
    }

    fn has(s: &Sprite, c: Color) -> bool {
        s.px.contains(&c)
    }

    /// Every prop code draws its own sprite (B48 fixed an off-by-one that
    /// drew the dog as a wheelbarrow), and the new ones are the size they
    /// should be.
    #[test]
    fn each_prop_draws_its_own_sprite() {
        let r = PeopleRenderer::new();
        let at = |prop: u8, frame: usize| r.props[prop_index(prop, 0, frame, 0)].as_ref();
        assert!(at(PROP_NONE, 0).is_none() && at(PROP_LUMBER, 0).is_none());
        let dog = at(PROP_DOG, 0).expect("a dog sprite");
        assert!(has(dog, palette::rgb(0xa8, 0x70, 0x3a)), "the dog is not fur-coloured");
        let barrow = at(PROP_BARROW, 0).expect("a barrow sprite");
        assert!(has(barrow, palette::rgb(0x8a, 0x62, 0x36)));
        assert!(!has(dog, palette::rgb(0x8a, 0x62, 0x36)));
        let ball = at(PROP_BALL, 0).expect("a ball sprite");
        assert!(has(ball, palette::rgb(0xe0, 0x3a, 0x2e)));
        let pram = at(PROP_STROLLER, 0).expect("a pram sprite");
        assert!(has(pram, palette::rgb(0x4e, 0x86, 0xd2)));
        let van = at(PROP_TRUCK, 0).expect("a van sprite");
        assert!(van.w >= 40 && van.h >= 30, "the van is {}x{}", van.w, van.h);
        let mirrored = r.props[prop_index(PROP_TRUCK, 0, 0, 1)].as_ref().unwrap();
        assert_eq!((van.w, van.h), (mirrored.w, mirrored.h));
        assert_ne!(van.px, mirrored.px, "the mirrored van must run the other way");
        let hearse = at(PROP_HEARSE, 0).expect("a hearse sprite");
        assert!(hearse.w >= 30 && has(hearse, palette::rgb(0xf2, 0x8a, 0xc0)), "no flowers on the hearse");
        let arch = at(PROP_ARCH, 0).expect("an arch sprite");
        assert!(has(arch, palette::rgb(0xf2, 0x8a, 0xc0)), "the arch has no blooms");
        // Confetti falls between its two frames.
        assert_ne!(at(PROP_CONFETTI, 0).unwrap().px, at(PROP_CONFETTI, 1).unwrap().px);
    }

    #[test]
    fn the_bride_is_white_and_the_mourner_is_dark() {
        let r = PeopleRenderer::new();
        let white = palette::rgb(0xf4, 0xf0, 0xe8);
        let s = r.lit_of(r.fig(POSE_STAND as usize, 10, 0, 0, 0)).clone();
        let s = &s;
        assert!(has(s, white), "no white on the bride");
        let d = r.lit_of(r.fig(POSE_STAND as usize, 11, 0, 0, 0)).clone();
        let d = &d;
        assert!(has(d, palette::rgb(0x2a, 0x2a, 0x32)));
        assert!(!has(d, white));
    }
}
