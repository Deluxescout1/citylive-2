//! B101: be polite under load (D88: no caps, but no hogging either).
//!
//! The wallpaper runs at the display's rate. When another program takes the CPU
//! (a build, a game that is still showing the desktop, a video call) frames start
//! to miss their deadline, and the usual answer is that the frame rate drops for
//! everything at once. This governor looks for the *pattern* - several late or
//! over-budget frames in the last second - and sheds the cheapest-to-lose motion
//! first: the water's shimmer and the clouds' drift are stepped less often, while
//! everything else (and the frame rate) stays where it is.
//!
//! B176 (D168): the traffic, the trains, the boats and the people are **never**
//! thinned. Stepping them one tick in two or three is exactly "the cars are
//! jumping from place to place" (the owner, 2026-11-17): a car at 1.5 px a frame
//! moved 4.5 px every third frame. A cloud drifts 0.1-0.25 px a frame, so even
//! one step in four moves it less than a pixel at a time and still looks smooth. When the frames are comfortable again for a few seconds it
//! steps back, one level at a time. Every change is logged.

use std::time::Duration;

/// The deepest level.
pub const MAX_LEVEL: u8 = 3;

/// How the two thinnable motion classes are thinned at a level: one tick in
/// `n`. There is deliberately no divisor for anything that travels (B176).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Divisors {
    pub water: u32,
    pub clouds: u32,
}

#[derive(Clone, Debug)]
pub struct Governor {
    level: u8,
    /// One bit per recent frame, newest lowest: set = it missed.
    history: u32,
    /// Frames since misses were last a pattern (B269: an odd miss no longer starts the count again).
    calm: u32,
    /// Fills with every miss, drains with every good frame: full = the misses are a pattern.
    misses: u32,
    /// The work of a frame, smoothed, seconds.
    work: f32,
    /// Frames to wait after a change before another.
    cooldown: u32,
    /// Counts animation ticks (the divisors act on it).
    tick: u64,
    /// Missed frames among the last 30 that raise the level.
    raise_at: u32,
    /// Comfortable frames in a row that lower it (about 5 s at 30 fps at the
    /// start; it grows when the level keeps bouncing, see `frame`).
    calm_needed: u32,
    /// Frames since the level last changed (saturating).
    since_change: u32,
    /// Did the last change lower the level?
    lowered_last: bool,
    /// B261 test knob (`CITYLIVE_LOAD_PIN`): the level is held and never judged.
    pinned: bool,
}

/// The shortest calm stretch that lowers a level (about 5 s at 30 fps).
const CALM_BASE: u32 = 150;
/// A miss weighs this many good frames: one in twenty is the most that can go on being calm.
const MISS_COST: u32 = 20;
/// Four misses together are a pattern again.
const MISS_FULL: u32 = 60;
/// The longest the backoff may grow to (about 80 s at 30 fps).
const CALM_CAP: u32 = 2400;
/// A raise this soon after a lowering counts as a bounce (about 20 s).
const BOUNCE_WITHIN: u32 = 600;
/// Frames at level 0 that forget the backoff (about 5 min).
const FORGET_AFTER: u32 = 9000;

impl Default for Governor {
    fn default() -> Self {
        Self {
            level: 0,
            history: 0,
            calm: 0,
            misses: 0,
            work: 0.0,
            cooldown: 0,
            tick: 0,
            raise_at: 6,
            calm_needed: CALM_BASE,
            since_change: u32::MAX / 2,
            lowered_last: false,
            pinned: false,
        }
    }
}

impl Governor {
    /// Hold `level` (clamped) for the whole run, for measuring one level on its own.
    pub fn pinned_at(level: u8) -> Self {
        Self { level: level.min(MAX_LEVEL), pinned: true, ..Self::default() }
    }

    pub fn level(&self) -> u8 {
        self.level
    }

    /// The thinning at the current level.
    pub fn divisors(&self) -> Divisors {
        match self.level {
            0 => Divisors { water: 1, clouds: 1 },
            1 => Divisors { water: 2, clouds: 2 },
            2 => Divisors { water: 4, clouds: 3 },
            _ => Divisors { water: 8, clouds: 4 },
        }
    }

    /// Advance the tick counter (once per animation step) and return it.
    pub fn next_tick(&mut self) -> u64 {
        self.tick = self.tick.wrapping_add(1);
        self.tick
    }

    /// Is this the tick on which a class thinned by `n` should step?
    pub fn due(&self, n: u32) -> bool {
        n <= 1 || self.tick % n as u64 == 0
    }

    /// Feed one finished frame: how long its work took (animate and composite
    /// and present), how late it started against its deadline, and the frame
    /// interval. Returns `(from, to)` when the level changed.
    pub fn frame(&mut self, busy: Duration, late: Duration, interval: Duration) -> Option<(u8, u8)> {
        if self.pinned {
            return None;
        }
        let missed = busy * 4 > interval * 3 || late * 2 > interval;
        self.history = (self.history << 1) | missed as u32;
        let on_time = !missed;
        self.work += (busy.as_secs_f32() - self.work) / 30.0;
        self.misses = if on_time { self.misses.saturating_sub(1) } else { self.misses + MISS_COST };
        self.calm = if self.misses > MISS_FULL { 0 } else { self.calm.saturating_add(1) };
        self.misses = self.misses.min(MISS_FULL + MISS_COST);
        self.cooldown = self.cooldown.saturating_sub(1);
        self.since_change = self.since_change.saturating_add(1);
        // A long quiet spell at the top forgets the backoff.
        if self.level == 0 && self.since_change >= FORGET_AFTER {
            self.calm_needed = CALM_BASE;
        }
        if self.cooldown > 0 {
            return None;
        }
        let recent = (self.history & 0x3FFF_FFFF).count_ones();
        if self.level < MAX_LEVEL && recent >= self.raise_at {
            let from = self.level;
            // Hysteresis: a load that comes straight back after a step down
            // makes the next step down wait twice as long (up to ~80 s), so
            // a periodic load cannot make the level flap every few seconds.
            if self.lowered_last && self.since_change < BOUNCE_WITHIN {
                self.calm_needed = (self.calm_needed * 2).min(CALM_CAP);
            }
            self.level += 1;
            self.history = 0;
            self.cooldown = 45;
            self.since_change = 0;
            self.lowered_last = false;
            return Some((from, self.level));
        }
        // B261/B269: down only with room for the thinned steps' own spikes: half the interval.
        if self.level > 0 && self.calm >= self.calm_needed && self.work * 2.0 <= interval.as_secs_f32() {
            let from = self.level;
            self.level -= 1;
            self.calm = 0;
            self.cooldown = 45;
            self.since_change = 0;
            self.lowered_last = true;
            return Some((from, self.level));
        }
        None
    }

    /// One clear line for the log for a level change (B106 item 6).
    pub fn change_line(&self, from: u8, to: u8) -> String {
        if to > from {
            format!(
                "load: the machine is busy, thinning the water and clouds to level {to} of {MAX_LEVEL} ({})",
                self.describe()
            )
        } else if to == 0 {
            "load: the machine is quiet again, all motion restored".to_string()
        } else {
            format!(
                "load: easing back to level {to} of {MAX_LEVEL} ({})",
                self.describe()
            )
        }
    }

    /// A line for the log.
    pub fn describe(&self) -> String {
        let d = self.divisors();
        format!(
            "water 1/{}, clouds 1/{}; traffic, people and transport every frame",
            d.water, d.clouds
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const I: Duration = Duration::from_micros(33_333);

    fn run(g: &mut Governor, frames: usize, busy_ms: u64, late_ms: u64) -> Vec<(u8, u8)> {
        let mut changes = Vec::new();
        for _ in 0..frames {
            if let Some(c) = g.frame(Duration::from_millis(busy_ms), Duration::from_millis(late_ms), I) {
                changes.push(c);
            }
        }
        changes
    }

    #[test]
    fn comfortable_frames_never_degrade() {
        let mut g = Governor::default();
        assert!(run(&mut g, 3000, 12, 0).is_empty());
        assert_eq!(g.level(), 0);
        assert_eq!(g.divisors(), Divisors { water: 1, clouds: 1 });
    }

    #[test]
    fn a_few_odd_slow_frames_are_not_a_pattern() {
        let mut g = Governor::default();
        for i in 0..600 {
            let busy = if i % 15 == 0 { 40 } else { 10 };
            g.frame(Duration::from_millis(busy), Duration::ZERO, I);
        }
        assert_eq!(g.level(), 0);
    }

    #[test]
    fn repeated_misses_step_the_level_up_to_the_cap_and_back() {
        let mut g = Governor::default();
        let up = run(&mut g, 600, 40, 20);
        assert_eq!(up, vec![(0, 1), (1, 2), (2, 3)]);
        assert_eq!(g.level(), MAX_LEVEL);
        // The load goes away: one step down per calm stretch.
        let down = run(&mut g, 2000, 10, 0);
        assert_eq!(down, vec![(3, 2), (2, 1), (1, 0)]);
        assert_eq!(g.level(), 0);
    }

    #[test]
    fn a_periodic_load_does_not_make_the_level_flap() {
        // 8 s of load, 6 s of calm, again and again (a build, a video call).
        let mut g = Governor::default();
        let mut changes = 0;
        for _ in 0..30 {
            changes += run(&mut g, 240, 40, 20).len();
            changes += run(&mut g, 180, 10, 0).len();
        }
        // 14 s a cycle, 7 minutes: unguarded this flips several times a cycle.
        assert!(changes <= 12, "{changes} level changes in 7 minutes of a periodic load");
        // And when the load really goes, it does come all the way back.
        run(&mut g, 6000, 10, 0);
        assert_eq!(g.level(), 0);
        // A quiet spell forgets the backoff.
        run(&mut g, 12_000, 10, 0);
        let up = run(&mut g, 600, 40, 20);
        assert_eq!(up.len(), 3);
        let down = run(&mut g, 700, 10, 0);
        assert!(!down.is_empty(), "the first recovery is quick again");
    }

    #[test]
    fn odd_misses_do_not_hold_the_level_up() {
        let mut g = Governor::default();
        run(&mut g, 600, 40, 20);
        assert_eq!(g.level(), MAX_LEVEL);
        for i in 0..3000 {
            g.frame(Duration::from_millis(if i % 33 == 0 { 29 } else { 12 }), Duration::ZERO, I);
        }
        assert_eq!(g.level(), 0);
    }

    #[test]
    fn steady_misses_or_no_room_hold_the_level() {
        for (every, work) in [(10, 12), (3000, 21)] {
            let mut g = Governor::default();
            run(&mut g, 600, 40, 20);
            for i in 0..3000 {
                g.frame(Duration::from_millis(if i % every == 0 { 29 } else { work }), Duration::ZERO, I);
            }
            assert_eq!(g.level(), MAX_LEVEL, "every {every} work {work}");
        }
    }

    #[test]
    fn the_log_line_says_what_changed() {
        let mut g = Governor::default();
        g.level = 2;
        let up = g.change_line(1, 2);
        assert!(up.contains("level 2 of 3") && up.contains("water 1/4"), "{up}");
        assert!(g.change_line(2, 1).contains("easing back to level 1"));
        assert!(g.change_line(1, 0).contains("all motion restored"));
    }

    #[test]
    fn lateness_alone_counts() {
        let mut g = Governor::default();
        let up = run(&mut g, 100, 5, 30);
        assert!(!up.is_empty());
    }

    #[test]
    fn the_divisors_thin_but_never_stop() {
        let mut g = Governor::default();
        g.level = MAX_LEVEL;
        let d = g.divisors();
        let mut water = 0;
        for _ in 0..80 {
            g.next_tick();
            if g.due(d.water) {
                water += 1;
            }
        }
        assert_eq!(water, 10);
        assert!(g.describe().contains("water 1/8"));
    }
}
