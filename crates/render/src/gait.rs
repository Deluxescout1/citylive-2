//! B210/D182: the numbers behind every cycle — gait, pedalling, wheels, wings.
//!
//! The rule everywhere: a cycle that moves something over the ground takes its
//! frame from the **distance** covered, so a foot on the ground or a tyre on the
//! road never slides; a cycle that does not (an idle shuffle, a wing beat, an
//! indicator) takes it from the **clock**, offset per body by a seed, so a crowd
//! never moves in unison.
//!
//! Sources (all public): human walking cadence 100-120 steps/min and running
//! 160-180 (Perry & Burnfield, *Gait Analysis*: stance 60 % / swing 40 % of a
//! walking cycle; a run spends under 40 % of it on the ground and has a flight
//! phase); children ~140 steps/min with a shorter stride (Muybridge, *The Human
//! Figure in Motion*, 1887); cycling cadence 60-90 rpm on a 0.7 m wheel (2.2 m a
//! turn); car tyres 0.63 m, a bus 1.0 m, a lorry 1.05 m; wing-beat frequencies
//! from Pennycuick (1990, 2008); indicator 90 +- 30 flashes a minute (UN ECE R48).
//!
//! A tile is 3.5 m (`worldscale`), and along a path a tile is 32 px across the
//! screen whichever way the walker faces (the iso diamond is 64 px wide), so a
//! distance in tiles turns into the horizontal travel the sprite has to match.

/// Metres per tile (B109: 64 px diamond = 3.5 m).
pub const TILE_M: f32 = 3.5;
/// Screen pixels across per tile of travel along either axis.
pub const PX_PER_TILE: f32 = 32.0;

/// The sim's pace on a commute corridor (`sim::people::WALK_TILES_S`), tiles
/// per sim second, and the plan walkers' pace (`sim::dayplan`: 470 tiles/h).
pub const WALK_TILES_S: f32 = 0.2;
pub const PLAN_WALK_TILES_S: f32 = 470.0 / 3600.0;
/// A jogger's pace (`sim::week::JOG_TILES_S`).
pub const JOG_TILES_S: f32 = 0.5;
/// A courier's pace (`sim::littlelives::ll_bikes`: 0.55 tiles a second).
pub const BIKE_TILES_S: f32 = 0.55;

/// Frames in a walk cycle (two steps) and a run cycle.
pub const WALK_FRAMES: usize = 8;
pub const RUN_FRAMES: usize = 6;

/// Share of a cycle a foot is on the ground: walking 60 %, running 38 %.
pub const WALK_STANCE: f32 = 0.60;
pub const RUN_STANCE: f32 = 0.38;

/// Who is walking: the stride follows the body.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Build {
    Adult,
    Child,
    Elder,
}

/// One full walk cycle (two steps), in tiles, for this build. Chosen so the
/// cadence at the sim's corridor pace lands in the real range (adult 100-120
/// steps a minute, a child about 140, an elder slower steps that are shorter
/// still): see `cadence_spm`. At the sim's 0.7 m/s that is a short stroll's
/// stride (0.8 m a cycle), which is what people really do at that pace.
pub const fn walk_cycle_tiles(b: Build) -> f32 {
    match b {
        Build::Adult => 0.22,
        Build::Child => 0.17,
        Build::Elder => 0.20,
    }
}

/// One run cycle, in tiles: 170 steps a minute at the joggers' pace.
pub const RUN_CYCLE_TILES: f32 = 0.35;

/// Steps per minute a walker of this cycle length takes at `speed` tiles per
/// second (two steps a cycle).
pub fn cadence_spm(cycle_tiles: f32, speed: f32) -> f32 {
    speed / cycle_tiles * 2.0 * 60.0
}

/// Half the foot's sweep while it is planted, in sprite pixels: the stance
/// carries the foot from `+a` in front of the hip to `-a` behind it while the
/// body covers `stance * cycle` tiles, so a planted foot holds still on the
/// ground (`2a == stance * cycle * PX_PER_TILE`).
pub fn stance_half_px(cycle_tiles: f32, stance: f32) -> f32 {
    stance * cycle_tiles * PX_PER_TILE * 0.5
}

/// One leg at cycle phase `ph` (0..1, 0 = heel strike): the foot's offset from
/// the hip in pixels (+ = ahead) and its lift. The stance sweeps the foot back
/// at exactly the ground's speed; the swing brings it forward, lifted.
pub fn leg_at(ph: f32, half: f32, stance: f32, lift: f32) -> (f32, f32) {
    let ph = ph.rem_euclid(1.0);
    if ph < stance {
        let u = ph / stance;
        (half * (1.0 - 2.0 * u), 0.0)
    } else {
        let u = (ph - stance) / (1.0 - stance);
        // From the back of the stance round to the front of the next one.
        (-half + 2.0 * half * u, lift * (std::f32::consts::PI * u).sin())
    }
}

/// The phase a frame shows (the middle of its slice of the cycle).
pub fn frame_phase(frame: usize, n: usize) -> f32 {
    (frame as f32 + 0.5) / n as f32
}

/// The frame for `dist` tiles covered on a cycle of `cycle` tiles and `n` frames.
pub fn frame_for(dist: f32, cycle: f32, n: usize) -> usize {
    ((dist / cycle).rem_euclid(1.0) * n as f32) as usize % n
}

// ---- cycling -------------------------------------------------------------------

/// A bicycle wheel: 0.7 m, so one turn is 2.2 m of road.
pub const BIKE_WHEEL_M: f32 = 0.7;
/// Road covered per crank turn (the gear's "development"), chosen for 72 rpm
/// at the couriers' pace: a low gear, because the sim's couriers ride at 1.9 m/s.
pub const BIKE_DEVELOPMENT_M: f32 = 1.6;
/// Crank positions drawn, and spoke positions per spoke spacing.
pub const CRANK_FRAMES: usize = 4;
pub const SPOKE_FRAMES: usize = 3;
/// Spokes drawn on a wheel (a cross: 4 arms, 90 degrees apart).
pub const SPOKES: usize = 4;

/// Crank turns per minute at `speed` tiles per second.
pub fn pedal_rpm(speed: f32) -> f32 {
    speed * TILE_M / BIKE_DEVELOPMENT_M * 60.0
}

/// A wheel's angle after `dist` tiles, in turns (0..1): distance over the
/// circumference (`pi * diameter`).
pub fn wheel_turns(dist: f32, diameter_m: f32) -> f32 {
    (dist * TILE_M / (std::f32::consts::PI * diameter_m)).rem_euclid(1.0)
}

/// The spoke frame for a wheel at `turns`, or `None` when the wheel moves more
/// than half a spoke spacing between two drawn frames: then the eye cannot
/// follow it and a still picture would strobe backwards (the wagon wheel), so a
/// blur frame is drawn instead.
pub fn spoke_frame(turns: f32, turns_per_frame: f32, spokes: usize, frames: usize) -> Option<usize> {
    let spacing = 1.0 / spokes as f32;
    if turns_per_frame.abs() > spacing * 0.5 {
        return None;
    }
    let within = (turns.rem_euclid(spacing)) / spacing;
    Some((within * frames as f32) as usize % frames)
}

/// The courier sprite's frame: crank position and spoke position from the
/// ground covered, a blur frame when the wheel turns too fast for the frame
/// rate, and a foot-down frame when it has stopped. 0..12 = crank * 3 + spoke,
/// 12 = blur (crank by distance), 13 = foot down.
pub const BIKE_BLUR: usize = CRANK_FRAMES * SPOKE_FRAMES;
pub const BIKE_FOOT_DOWN: usize = BIKE_BLUR + CRANK_FRAMES;
pub const BIKE_FRAMES: usize = BIKE_FOOT_DOWN + 1;

pub fn bike_frame(dist: f32, tiles_per_frame: f32, stopped: bool) -> usize {
    if stopped {
        return BIKE_FOOT_DOWN;
    }
    let crank = ((dist * TILE_M / BIKE_DEVELOPMENT_M).rem_euclid(1.0) * CRANK_FRAMES as f32) as usize % CRANK_FRAMES;
    let turns = wheel_turns(dist, BIKE_WHEEL_M);
    let per = tiles_per_frame * TILE_M / (std::f32::consts::PI * BIKE_WHEEL_M);
    match spoke_frame(turns, per, SPOKES, SPOKE_FRAMES) {
        Some(s) => crank * SPOKE_FRAMES + s,
        None => BIKE_BLUR + crank,
    }
}

/// Sim seconds between two drawn frames (set by the scene as it hands over each
/// frame's people), so a wheel knows whether it turns too far per frame to be
/// drawn (`spoke_frame`). Defaults to a sixth of a second.
static FRAME_DT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x3E2A_AAAB);

pub fn frame_dt() -> f32 {
    f32::from_bits(FRAME_DT.load(std::sync::atomic::Ordering::Relaxed))
}

pub fn set_frame_dt(dt: f32) {
    let dt = if dt.is_finite() { dt.clamp(0.0, 60.0) } else { 1.0 / 6.0 };
    FRAME_DT.store(dt.to_bits(), std::sync::atomic::Ordering::Relaxed);
}

// ---- road vehicles ---------------------------------------------------------------

/// Tyre diameters (m): a car, a bus, a lorry.
pub const CAR_WHEEL_M: f32 = 0.63;
pub const BUS_WHEEL_M: f32 = 1.0;
pub const LORRY_WHEEL_M: f32 = 1.05;
/// A road wheel's hub is drawn with a two-spoke bar (180 degrees apart) in four
/// positions: 0, 45, 90 and 135 degrees.
pub const HUB_SPOKES: usize = 2;
pub const HUB_FRAMES: usize = 4;

/// Indicator flashes a minute: R48 allows 60-120; the renderer blinks at
/// `blink * 3` half-cycles a second.
pub fn indicator_flashes_per_min() -> f32 {
    // `(blink * 3.0) as i32 % 2`: on for 1/3 s, off for 1/3 s.
    60.0 / (2.0 / 3.0)
}

// ---- animals -----------------------------------------------------------------------

/// Wing beats a second (Pennycuick): drawn as the wing frame from the clock.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Flier {
    Pigeon,
    Gull,
    Duck,
    Swan,
    Sparrow,
    Raptor,
}

pub const fn wingbeat_hz(f: Flier) -> f32 {
    match f {
        Flier::Pigeon => 6.0,
        Flier::Gull => 3.0,
        Flier::Duck => 7.0,
        Flier::Swan => 2.5,
        // Faster than any frame rate: drawn as a flicker.
        Flier::Sparrow => 13.0,
        // Soaring: a few beats, then a long glide (beats a second averaged).
        Flier::Raptor => 0.6,
    }
}

/// A dog's walk: four beats, a cycle of about 0.75 m at heel (a 0.5 m dog at
/// 0.7 m/s takes ~1.6 strides a second). Above 1.1 m/s it trots (two-beat
/// diagonal), a cycle of ~1.1 m.
pub const DOG_WALK_CYCLE_TILES: f32 = 0.75 / TILE_M;
pub const DOG_TROT_CYCLE_TILES: f32 = 1.1 / TILE_M;
pub const DOG_FRAMES: usize = 8;

#[cfg(test)]
mod tests {
    use super::*;

    /// Walking cadence lands in the real range at the sim's corridor pace:
    /// adults 100-120 steps a minute, children around 140, runners 160-180.
    #[test]
    fn cadence_is_in_the_real_range() {
        let a = cadence_spm(walk_cycle_tiles(Build::Adult), WALK_TILES_S);
        assert!((100.0..=120.0).contains(&a), "adult {a} steps/min");
        let c = cadence_spm(walk_cycle_tiles(Build::Child), WALK_TILES_S);
        assert!((130.0..=150.0).contains(&c), "child {c} steps/min");
        let e = cadence_spm(walk_cycle_tiles(Build::Elder), WALK_TILES_S);
        assert!(e > a && e < c, "elder {e} steps/min: shorter steps than an adult's");
        let r = cadence_spm(RUN_CYCLE_TILES, JOG_TILES_S);
        assert!((160.0..=180.0).contains(&r), "run {r} steps/min");
        let p = pedal_rpm(BIKE_TILES_S);
        assert!((60.0..=90.0).contains(&p), "pedalling {p} rpm");
        let i = indicator_flashes_per_min();
        assert!((60.0..=120.0).contains(&i), "indicator {i}/min");
        for f in [Flier::Pigeon, Flier::Gull, Flier::Duck, Flier::Swan, Flier::Sparrow] {
            assert!(wingbeat_hz(f) > 1.0);
        }
        assert!(wingbeat_hz(Flier::Swan) < wingbeat_hz(Flier::Gull));
        assert!(wingbeat_hz(Flier::Gull) < wingbeat_hz(Flier::Pigeon));
        assert!(wingbeat_hz(Flier::Pigeon) < wingbeat_hz(Flier::Sparrow));
    }

    /// The stance sweeps the foot back by exactly the ground covered.
    #[test]
    fn a_planted_foot_holds_still_on_the_ground() {
        for (cyc, st) in [(walk_cycle_tiles(Build::Adult), WALK_STANCE), (RUN_CYCLE_TILES, RUN_STANCE)] {
            let half = stance_half_px(cyc, st);
            let mut prev: Option<f32> = None;
            for i in 0..=100 {
                let ph = st * i as f32 / 100.0 * 0.999;
                let body = ph * cyc * PX_PER_TILE;
                let (dx, lift) = leg_at(ph, half, st, 2.0);
                assert_eq!(lift, 0.0);
                let ground = body + dx;
                if let Some(p) = prev {
                    assert!((ground - p).abs() < 1e-3, "foot moved {} px", ground - p);
                }
                prev = Some(ground);
            }
        }
    }

    /// The wheel turns by distance over circumference, and too fast a wheel is
    /// a blur, never a backwards strobe.
    #[test]
    fn a_wheel_turns_with_the_road() {
        // One circumference of road is one turn.
        let circ_tiles = std::f32::consts::PI * CAR_WHEEL_M / TILE_M;
        assert!(wheel_turns(circ_tiles * 0.25, CAR_WHEEL_M) - 0.25 < 1e-4);
        assert!(wheel_turns(circ_tiles * 3.0 + circ_tiles * 0.5, CAR_WHEEL_M) - 0.5 < 1e-3);
        // A quarter of a spoke spacing per frame: drawn; more than half: blur.
        assert!(spoke_frame(0.1, 0.25 / SPOKES as f32, SPOKES, SPOKE_FRAMES).is_some());
        assert!(spoke_frame(0.1, 0.6 / SPOKES as f32, SPOKES, SPOKE_FRAMES).is_none());
        // The spoke frames advance forwards with the distance (never back).
        let mut last = 0;
        let mut forward = 0;
        for k in 0..300 {
            let d = k as f32 * 0.004;
            let f = bike_frame(d, 0.004, false) % SPOKE_FRAMES;
            if f == (last + 1) % SPOKE_FRAMES {
                forward += 1;
            }
            assert!(f == last || f == (last + 1) % SPOKE_FRAMES, "spoke went {last} -> {f}");
            last = f;
        }
        assert!(forward > 3);
        // A stopped bike puts a foot down.
        assert_eq!(bike_frame(1.0, 0.0, true), BIKE_FOOT_DOWN);
        // A fast frame step is the blur frame.
        assert!(bike_frame(1.0, 0.3, false) >= BIKE_BLUR);
    }
}
