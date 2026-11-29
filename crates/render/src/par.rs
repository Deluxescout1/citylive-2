//! B269: the composite's thread pool. A few threads that sleep between frames, and the cut of
//! a frame's damage into bands of rows.

use crate::framebuffer::Rect;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// B320: how many band passes have panicked since the process started.
static BAND_PANICS: AtomicU64 = AtomicU64::new(0);
/// B320: when the last failure was logged, so a repeat is said once a minute rather than left
/// only as a wall of identical panics (and never hidden).
static LAST_PANIC_LOG: Mutex<Option<Instant>> = Mutex::new(None);

/// Band passes that panicked (a drawer wrote outside the rows it was given). A nonzero count is a
/// bug: the frame still comes out right (it is drawn again in one piece), but at about twice the
/// cost, and the log says so.
pub fn band_panics() -> u64 {
    BAND_PANICS.load(Ordering::Relaxed)
}

/// Count a band pass that panicked and say so: the first one at once (with its panic above it),
/// then at most once a minute, with the running total.
pub fn note_band_panic() {
    let n = BAND_PANICS.fetch_add(1, Ordering::Relaxed) + 1;
    let mut last = LAST_PANIC_LOG.lock().unwrap_or_else(|e| e.into_inner());
    let now = Instant::now();
    let due = match *last {
        None => true,
        Some(t) => now.duration_since(t) >= Duration::from_secs(60),
    };
    if due {
        *last = Some(now);
        eprintln!(
            "composite: a band pass panicked (a drawer wrote outside its rows: the panic is above); {n} band \
             panic(s) since start. The frame is drawn again in one piece and is still right, but this is a bug. \
             (Saying this once a minute.)"
        );
    }
}

/// What a damaged rectangle costs besides its pixels, in pixels (B261 r1: 56 us against 10.6 ns).
const RECT_COST: i64 = 5300;
/// Less work than this (pixels, with [`RECT_COST`]) is drawn by the caller alone.
const MIN_COST: i64 = 120_000;
/// Work a band should at least hold, and rows it must.
const MIN_BAND_COST: i64 = 40_000;
const MIN_BAND_ROWS: usize = 16;
/// Bands per thread: more than one, so a band dearer than its estimate is made up for by the
/// others; few, because a rectangle on a cut is set up twice.
const BANDS_PER_THREAD: usize = 3;
/// The most threads a composite uses, the caller included.
pub const MAX_THREADS: usize = 6;

/// Where to cut a `w` x `h` frame's damage: half-open row ranges in order, none overlapping, that
/// hold every damaged row. `None` = not worth sharing.
pub fn plan_bands(rects: &[Rect], w: usize, h: usize, threads: usize) -> Option<Vec<(usize, usize)>> {
    let frame = Rect::from_size(w, h);
    // Work per row, as a running difference (a rectangle's work is spread over its rows).
    let mut d = vec![0i64; h + 1];
    let mut total = 0i64;
    for r in rects {
        let r = r.intersect(&frame);
        if r.is_empty() {
            continue;
        }
        let per_row = r.width() as i64 + RECT_COST / r.height() as i64;
        d[r.y0 as usize] += per_row;
        d[r.y1 as usize] -= per_row;
        total += per_row * r.height() as i64;
    }
    if threads < 2 || total < MIN_COST {
        return None;
    }
    let n = (threads * BANDS_PER_THREAD).min((total / MIN_BAND_COST).max(2) as usize) as i64;
    let mut out: Vec<(usize, usize)> = Vec::new();
    let (mut row, mut sum, mut start, mut cut) = (0i64, 0i64, None, 1i64);
    let mut last = 0usize;
    for (y, &dy) in d[..h].iter().enumerate() {
        row += dy;
        if row <= 0 {
            continue;
        }
        let s = *start.get_or_insert(y);
        sum += row;
        last = y + 1;
        if sum * n >= total * cut && last - s >= MIN_BAND_ROWS {
            out.push((s, last));
            start = None;
            while sum * n >= total * cut {
                cut += 1;
            }
        }
    }
    if let Some(s) = start {
        out.push((s, last));
    }
    (out.len() > 1).then_some(out)
}

type Work<'a> = &'a (dyn Fn(usize) + Sync);

/// One call of [`Pool::run`].
struct Job {
    /// The caller's closure. `run` does not return before every thread has let go of it.
    work: Work<'static>,
    n: usize,
    next: AtomicUsize,
    failed: AtomicBool,
}

impl Job {
    /// Draw bands until there are none left.
    fn help(&self) {
        loop {
            let i = self.next.fetch_add(1, Ordering::Relaxed);
            if i >= self.n {
                return;
            }
            if catch_unwind(AssertUnwindSafe(|| (self.work)(i))).is_err() {
                self.failed.store(true, Ordering::Relaxed);
            }
        }
    }
}

#[derive(Default)]
struct State {
    job: Option<Arc<Job>>,
    /// Helpers the job still wants, and helpers at work on it.
    wanted: usize,
    active: usize,
    quit: bool,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    /// A job to help with; the last helper is done.
    wake: Condvar,
    done: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Threads that sleep until there is a frame to share. Dropping it ends them.
pub struct Pool {
    shared: Arc<Shared>,
    threads: Vec<std::thread::JoinHandle<()>>,
}

impl Pool {
    /// `threads` counts the caller, so `new(1)` starts none and everything stays serial. If the
    /// system refuses a thread the pool is smaller.
    pub fn new(threads: usize) -> Self {
        let shared = Arc::new(Shared::default());
        let mut v = Vec::new();
        for _ in 1..threads.clamp(1, MAX_THREADS) {
            let s = shared.clone();
            match std::thread::Builder::new().name("citylive-draw".into()).spawn(move || worker(&s)) {
                Ok(t) => v.push(t),
                Err(_) => break,
            }
        }
        Self { shared, threads: v }
    }

    /// The thread count for this machine: `CITYLIVE_DRAW_THREADS`, else a quarter of the cores, 1 to 4.
    pub fn default_threads() -> usize {
        if let Some(n) = std::env::var("CITYLIVE_DRAW_THREADS").ok().and_then(|v| v.parse::<usize>().ok()) {
            return n.clamp(1, MAX_THREADS);
        }
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        (cores / 4).max(cores / 2 - cores / 4).clamp(1, 4)
    }

    /// How many threads draw, the caller included.
    pub fn threads(&self) -> usize {
        self.threads.len() + 1
    }

    /// Call `work(i)` once for every `i < n`, on this thread and the pool's. Returns when all are
    /// done: false if any panicked. (One caller at a time: the pool belongs to the presenter; a
    /// second caller would simply do its own work alone.)
    pub fn run(&self, n: usize, work: Work<'_>) -> bool {
        // SAFETY: the closure's lifetime is only erased for the helpers, and this function does not
        // return until no helper is active and none can start (`Retire`, also on unwind).
        let work: Work<'static> = unsafe { std::mem::transmute::<Work<'_>, Work<'static>>(work) };
        let job = Arc::new(Job { work, n, next: AtomicUsize::new(0), failed: AtomicBool::new(false) });
        let helpers = self.threads.len().min(n.saturating_sub(1));
        let mine = {
            let mut st = self.shared.lock();
            let free = helpers > 0 && st.job.is_none();
            if free {
                st.job = Some(job.clone());
                st.wanted = helpers;
            }
            free
        };
        struct Retire<'a>(&'a Shared, bool);
        impl Drop for Retire<'_> {
            fn drop(&mut self) {
                if !self.1 {
                    return;
                }
                let mut st = self.0.lock();
                st.wanted = 0; // nobody new
                while st.active > 0 {
                    st = self.0.done.wait(st).unwrap_or_else(|e| e.into_inner());
                }
                st.job = None;
            }
        }
        let retire = Retire(&self.shared, mine);
        if mine {
            for _ in 0..helpers {
                self.shared.wake.notify_one();
            }
        }
        job.help();
        drop(retire);
        !job.failed.load(Ordering::Relaxed)
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        self.shared.lock().quit = true;
        self.shared.wake.notify_all();
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}

fn worker(s: &Shared) {
    let mut st = s.lock();
    loop {
        if st.quit {
            return;
        }
        if st.wanted > 0 {
            if let Some(job) = st.job.clone() {
                st.wanted -= 1;
                st.active += 1;
                drop(st);
                job.help();
                drop(job);
                st = s.lock();
                st.active -= 1;
                if st.active == 0 {
                    s.done.notify_one();
                }
                continue;
            }
        }
        st = s.wake.wait(st).unwrap_or_else(|e| e.into_inner());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// B320: a band that panics is counted, and the count is what a repeated failure is said
    /// from once a minute (the first one at once). It must never be silent.
    #[test]
    fn a_band_panic_is_counted() {
        let before = band_panics();
        note_band_panic();
        note_band_panic();
        assert_eq!(band_panics() - before, 2, "each panic is counted");
    }

    #[test]
    fn every_index_runs_once_and_the_closure_is_free_afterwards() {
        for threads in [1, 2, 4, 6] {
            let p = Pool::new(threads);
            for round in 0..300usize {
                let n = round % 23;
                let hits: Vec<AtomicUsize> = (0..n).map(|_| AtomicUsize::new(0)).collect();
                assert!(p.run(n, &|i| {
                    hits[i].fetch_add(1, Ordering::Relaxed);
                }));
                assert!(hits.iter().all(|h| h.load(Ordering::Relaxed) == 1));
            }
        }
    }

    #[test]
    fn a_panic_is_reported_and_the_pool_lives_on() {
        let p = Pool::new(4);
        assert!(!p.run(8, &|i| assert!(i != 3, "on purpose")));
        assert!(p.run(8, &|_| {}));
    }

    #[test]
    fn bands_cover_the_damage_in_order_without_overlap() {
        let mut s = 0x9E37_79B9u32;
        let mut rnd = |n: i32| {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            (s % n as u32) as i32
        };
        for _ in 0..500 {
            let rects: Vec<Rect> = (0..1 + rnd(60))
                .map(|_| {
                    let (x, y) = (rnd(7200) - 80, rnd(1500) - 30);
                    Rect::new(x, y, x + 1 + rnd(400), y + 1 + rnd(200))
                })
                .collect();
            let Some(b) = plan_bands(&rects, 7040, 1440, 4) else { continue };
            assert!(b.len() <= 4 * BANDS_PER_THREAD + 1);
            let mut at = 0;
            for &(y0, y1) in &b {
                assert!(y0 >= at && y1 > y0 && y1 <= 1440);
                at = y1;
            }
            for r in &rects {
                let r = r.intersect(&Rect::from_size(7040, 1440));
                for y in r.y0..r.y1 {
                    if !r.is_empty() {
                        assert!(b.iter().any(|&(a, e)| (a..e).contains(&(y as usize))), "row {y} of {r:?}");
                    }
                }
            }
        }
        // The whole frame is shared; one figure is not.
        assert_eq!(plan_bands(&[Rect::from_size(7040, 1440)], 7040, 1440, 4).unwrap().len(), 12);
        assert!(plan_bands(&[Rect::new(10, 10, 60, 90)], 7040, 1440, 4).is_none());
    }
}
