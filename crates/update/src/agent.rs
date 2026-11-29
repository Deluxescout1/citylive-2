//! B239: the updater inside a running wallpaper. Each presenter calls
//! [`Agent::tick`] from its loop (cheap: a few `Instant` compares; a file read
//! every ten seconds). It
//!
//! * checks for a release on a thread (first a minute after start, then every
//!   six hours; never while a full-screen app hides the wallpaper);
//! * once an update is downloaded and verified, asks the loop to stop at the
//!   next quiet moment (shown, not in an ending's warning, spectacle,
//!   aftermath or morph); the loop saves the world and [`crate::after_run`]
//!   installs and restarts;
//! * confirms an update on trial after two minutes, and shows the what's-new
//!   note and notices once.
//!
//! Without the `net` feature there is no check to run (`tick` still confirms
//! and announces), so the schedule fields below are unused in that build.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::{news, state, trial, Outcome};

/// What the loop knows about the moment.
#[derive(Clone, Copy, Debug, Default)]
pub struct Quiet {
    /// Hidden behind a full-screen app, locked, or otherwise not shown.
    pub hidden: bool,
    /// The world's ending is under way (warning to morph).
    pub busy: bool,
}

fn knob(k: &str, default: u64) -> u64 {
    crate::test_knob(k).unwrap_or(default)
}

/// The check schedule is only used with the `net` feature (see the module docs).
#[cfg_attr(not(feature = "net"), allow(dead_code))]
pub struct Agent {
    started: Instant,
    next_check: Instant,
    poll: Duration,
    next_news: Instant,
    busy: Arc<AtomicBool>,
    result: Arc<Mutex<Option<Outcome>>>,
    on_trial: bool,
    ready: bool,
    dir: std::path::PathBuf,
}

impl Default for Agent {
    fn default() -> Self {
        Self::new()
    }
}

impl Agent {
    pub fn new() -> Self {
        let dir = state::default_dir();
        let now = Instant::now();
        let cur = crate::Version::parse(crate::VERSION);
        Agent {
            started: now,
            // `first_secs` / `poll_secs`: shorter waits for the update proof.
            next_check: now + Duration::from_secs(knob("first_secs", 60)),
            poll: Duration::from_secs(knob("poll_secs", crate::POLL_SECS).max(5)),
            next_news: now + Duration::from_secs(5),
            busy: Arc::new(AtomicBool::new(false)),
            result: Arc::new(Mutex::new(None)),
            on_trial: trial::load(&dir).map(|t| t.version == crate::VERSION).unwrap_or(false),
            ready: cur.map(|c| crate::apply::pending(&dir, &c).is_some()).unwrap_or(false),
            dir,
        }
    }

    /// One look. `true`: stop the loop now (save and return) for an update;
    /// [`crate::RESTART`] is set.
    pub fn tick(&mut self, enabled: bool, q: Quiet) -> bool {
        let now = Instant::now();
        if self.on_trial && self.started.elapsed() >= Duration::from_secs(trial::OK_SECS as u64) {
            self.on_trial = false;
            if trial::confirm(&self.dir).is_some() {
                // B323 r2: the old program has long gone by now, so the
                // programs the installer moved aside can be deleted even when
                // the start of this version was too early for them.
                crate::apply::sweep_asides(&self.dir);
                let mut n = news::load(&self.dir);
                crate::setup::queue_whats_new(&mut n, &self.dir);
                news::save(&self.dir, &n);
                self.next_news = now;
            }
        }
        if now >= self.next_news {
            self.next_news = now + Duration::from_secs(10);
            if !q.hidden {
                self.announce();
            }
        }
        self.check(enabled, q.hidden, now);
        if let Some(out) = self.result.lock().ok().and_then(|mut g| g.take()) {
            if out != Outcome::Throttled {
                println!("update: {}", out.describe());
            }
            if matches!(out, Outcome::Staged { .. }) {
                self.ready = true;
            }
            if matches!(out, Outcome::Available { .. }) {
                self.next_news = now;
            }
        }
        if self.ready && enabled && !self.on_trial && !q.hidden && !q.busy {
            self.ready = false;
            println!("update: a quiet moment; stopping to install the update");
            crate::RESTART.store(true, Ordering::SeqCst);
            return true;
        }
        false
    }

    #[cfg(feature = "net")]
    fn check(&mut self, enabled: bool, hidden: bool, now: Instant) {
        if now < self.next_check {
            return;
        }
        if hidden || !enabled {
            self.next_check = now + Duration::from_secs(60);
            return;
        }
        self.next_check = now + self.poll;
        if self.busy.swap(true, Ordering::SeqCst) {
            return;
        }
        let (busy, slot) = (self.busy.clone(), self.result.clone());
        std::thread::spawn(move || {
            let out = crate::run_default(false);
            if let Ok(mut g) = slot.lock() {
                *g = Some(out);
            }
            busy.store(false, Ordering::SeqCst);
        });
    }

    #[cfg(not(feature = "net"))]
    fn check(&mut self, _enabled: bool, _hidden: bool, _now: Instant) {}

    /// Show what has not been shown yet: the what's-new note, then notices.
    fn announce(&self) {
        let mut n = news::load(&self.dir);
        let mut changed = false;
        if let Some(w) = n.whats_new.as_mut().filter(|w| !w.shown) {
            let (t, b) = news::whats_new_text(w);
            crate::notify::desktop(&t, &b);
            w.shown = true;
            changed = true;
        }
        for x in n.notices.iter_mut().filter(|x| !x.shown) {
            crate::notify::desktop("Citylive 2", &x.text);
            x.shown = true;
            changed = true;
        }
        if changed {
            news::save(&self.dir, &n);
        }
    }
}
