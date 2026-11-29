//! B269: named timings inside the scene's calls, for the presenter's slow-frame lines.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

static ON: AtomicBool = AtomicBool::new(false);
static SINK: OnceLock<fn(&'static str, Duration)> = OnceLock::new();

/// Send the steps to `sink` from now on (`--stats`).
pub fn set_sink(sink: fn(&'static str, Duration)) {
    let _ = SINK.set(sink);
    ON.store(true, Ordering::Relaxed);
}

/// Run `f` as step `name`.
pub fn timed<R>(name: &'static str, f: impl FnOnce() -> R) -> R {
    if !ON.load(Ordering::Relaxed) {
        return f();
    }
    let t = Instant::now();
    let r = f();
    if let Some(s) = SINK.get() {
        s(name, t.elapsed());
    }
    r
}

/// A step that began at `t`.
pub fn note(name: &'static str, t: Instant) {
    if ON.load(Ordering::Relaxed) {
        if let Some(s) = SINK.get() {
            s(name, t.elapsed());
        }
    }
}
