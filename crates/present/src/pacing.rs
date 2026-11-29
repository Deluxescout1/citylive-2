//! B269: the motion clock's step after a late frame.
//!
//! Every frame moves the city by the real time since the frame before it began. A frame that took
//! 60 ms therefore hands its successor a 60 ms step, shown a few milliseconds after the late picture:
//! a visible lurch right after the pause. Here the part of a late gap beyond one frame is owed
//! instead, and paid back a quarter of a frame at a time, so a single late frame is followed by steps
//! of at most 1.25 frames. No time is lost: the city runs at most [`MAX_LAG`] behind the clock and
//! catches up; when every frame is late the debt stays full and the steps are the real ones again.

/// The most the motion may trail the clock, seconds.
const MAX_LAG: f64 = 0.100;
/// A gap longer than this many frames is late.
const LATE: f64 = 1.25;
/// How much of each step's length is added to pay back.
const PAY: f64 = 0.25;

#[derive(Default)]
pub struct Motion {
    lag: f64,
    since_frame: f64,
}

impl Motion {
    /// The loop's real time since its last turn, in; the motion's, out. `smooth` false: as it is
    /// (and whatever is owed is paid at once).
    pub fn step(&mut self, real: f64, frame: f64, smooth: bool) -> f64 {
        let real = real.max(0.0);
        let out = if !smooth || frame <= 0.0 {
            real + std::mem::take(&mut self.lag)
        } else {
            // What the gap has beyond a frame is owed, as far as the debt goes.
            let is_late = real > frame * LATE;
            let late = if is_late { (real - frame).min(MAX_LAG - self.lag).max(0.0) } else { 0.0 };
            self.lag += late;
            // Nothing is paid back in a late gap, also when the debt is full and no more can be owed:
            // the step is the real one.
            let pay = if is_late { 0.0 } else { (real.min(frame) * PAY).min(self.lag) };
            self.lag -= pay;
            real - late + pay
        };
        self.since_frame += out;
        out
    }

    /// The motion time since the last call: the animation step.
    pub fn take(&mut self) -> f64 {
        std::mem::take(&mut self.since_frame)
    }
}

/// B269 r3: a heavy `update_city` and the repaint it asks for do not share a frame: the flush waits one
/// frame, never two in a row (a town that changes every frame is still repainted every other one).
#[derive(Default)]
pub struct FlushHold {
    want: bool,
    held: bool,
}

impl FlushHold {
    const HEAVY: std::time::Duration = std::time::Duration::from_millis(8);

    /// An `update_city` took this long.
    pub fn after(&mut self, took: std::time::Duration) {
        self.want |= took > Self::HEAVY;
    }

    /// Once a frame, before the flush: is it held? `budgeted`: the wallpaper's spread flush is on.
    pub fn take(&mut self, budgeted: bool) -> bool {
        self.held = std::mem::take(&mut self.want) && !self.held && budgeted;
        self.held
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const F: f64 = 1.0 / 30.0;

    #[test]
    fn a_late_frame_is_not_followed_by_a_doubled_step_and_no_time_is_lost() {
        let mut m = Motion::default();
        let gaps = [F, F, 0.062, F, F, F, F, F, F, F, F];
        let steps: Vec<f64> = gaps.iter().map(|&g| m.step(g, F, true)).collect();
        assert!(steps.iter().all(|&s| s <= F * 1.2501 && s >= F * 0.999), "{steps:?}");
        let (a, b): (f64, f64) = (gaps.iter().sum(), steps.iter().sum());
        assert!((a - b).abs() < 1e-9, "{a} against {b}");
        assert!((m.take() - b).abs() < 1e-9 && m.take() == 0.0);
    }

    #[test]
    fn a_machine_that_is_always_late_moves_at_the_real_rate() {
        let mut m = Motion::default();
        let total: f64 = (0..200).map(|_| m.step(0.060, F, true)).sum();
        assert!(200.0 * 0.060 - total <= MAX_LAG + 1e-9);
        assert!((m.step(0.060, F, true) - 0.060).abs() < 1e-9);
    }

    #[test]
    fn a_still_or_hidden_wallpaper_is_not_smoothed() {
        let mut m = Motion::default();
        m.step(0.062, F, true);
        let owed = m.step(1.0, F, false) - 1.0;
        assert!(owed > 0.02 && m.step(0.5, F, false) == 0.5);
    }

    #[test]
    fn a_heavy_city_update_holds_the_flush_one_frame_only() {
        let ms = std::time::Duration::from_millis;
        let mut h = FlushHold::default();
        h.after(ms(3));
        assert!(!h.take(true), "a light one does not");
        h.after(ms(20));
        h.after(ms(1));
        assert!(h.take(true));
        assert!(!h.take(true), "one frame");
        let held = (0..10).filter(|_| { h.after(ms(20)); h.take(true) }).count();
        assert_eq!(held, 5, "never two in a row");
        let mut h = FlushHold::default();
        h.after(ms(20));
        assert!(!h.take(false), "only with the spread flush");
    }
}
