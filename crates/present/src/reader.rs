//! B245: the parts every thin reader shares (the GNOME and X11 presenters).
//!
//! A reader owns the desktop side only: a window (X11 desktop window, GNOME
//! background actor) per monitor. It writes the monitors to a heads file
//! (`headless.rs`), runs the full pipeline as a child process
//! (`citylive-iso --export-shm <dir> --headless <dir>/heads`), and copies each
//! head's shared-memory frame into its window: the damaged rectangles only,
//! each frame pixel blown up to a `k`×`k` block (`k` = the pipeline's integer
//! scale × the monitor's device scale), which is exactly what the layer-shell
//! path does in `slice_into_output`.

use crate::headless::{self, HeadSpec};
use crate::shm::{Frame, FrameReader};
use render::Rect;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

/// The pipeline binary: `$CITYLIVE_PIPELINE_BIN`, else `citylive-iso` next to
/// this executable, else `citylive-iso` on the PATH.
pub fn pipeline_exe() -> PathBuf {
    if let Some(p) = std::env::var_os("CITYLIVE_PIPELINE_BIN").filter(|v| !v.is_empty()) {
        return PathBuf::from(p);
    }
    if let Some(sib) = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("citylive-iso")))
    {
        if sib.is_file() {
            return sib;
        }
    }
    PathBuf::from("citylive-iso")
}

/// Where a reader's frames and heads file live: `$XDG_RUNTIME_DIR/citylive-iso/<kind>`
/// (tmpfs). `kind` keeps the GNOME and X11 readers (and Plasma's `shm`) apart.
pub fn runtime_dir(kind: &str) -> PathBuf {
    crate::plasma::shm_dir()
        .parent()
        .map(|p| p.join(kind))
        .unwrap_or_else(|| PathBuf::from(format!("/tmp/citylive-iso-{kind}")))
}

/// The frame file the pipeline writes for a head named `name` in the heads
/// file (the same two name rules the writer applies).
pub fn frame_path(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!(
        "{}.frame",
        crate::plasma::sanitise(&headless::sanitise_name(name))
    ))
}

/// The pipeline as a child process: started, restarted with a back-off when it
/// dies, stopped with SIGTERM (it saves the world) when the reader stops.
pub struct PipelineChild {
    exe: PathBuf,
    args: Vec<OsString>,
    child: Option<Child>,
    started: Instant,
    next_start: Instant,
    backoff: Duration,
    /// How many times it was (re)started.
    pub starts: u32,
}

impl PipelineChild {
    pub fn new(exe: PathBuf, args: Vec<OsString>) -> Self {
        Self {
            exe,
            args,
            child: None,
            started: Instant::now(),
            next_start: Instant::now(),
            backoff: Duration::from_secs(1),
            starts: 0,
        }
    }

    /// The child's arguments for `dir` plus `extra` (forwarded options).
    pub fn args_for(dir: &Path, extra: &[OsString]) -> Vec<OsString> {
        let mut a: Vec<OsString> = vec![
            "--export-shm".into(),
            dir.as_os_str().to_owned(),
            "--headless".into(),
            dir.join("heads").into_os_string(),
        ];
        a.extend(extra.iter().cloned());
        a
    }

    pub fn pid(&self) -> Option<u32> {
        self.child.as_ref().map(|c| c.id())
    }

    pub fn running(&self) -> bool {
        self.child.is_some()
    }

    /// Start it if it is due, notice if it died. Call it every loop turn.
    pub fn tick(&mut self) {
        if let Some(c) = self.child.as_mut() {
            match c.try_wait() {
                Ok(None) => return,
                Ok(Some(st)) => {
                    let ran = self.started.elapsed();
                    eprintln!(
                        "reader: the pipeline ({}) stopped after {:.0} s: {st}",
                        self.exe.display(),
                        ran.as_secs_f64()
                    );
                    // A run that lasted a while starts again at once; a crash
                    // loop backs off up to 30 s.
                    if ran > Duration::from_secs(60) {
                        self.backoff = Duration::from_secs(1);
                    }
                    self.next_start = Instant::now() + self.backoff;
                    self.backoff = (self.backoff * 2).min(Duration::from_secs(30));
                    self.child = None;
                }
                Err(e) => {
                    eprintln!("reader: cannot check the pipeline: {e}");
                    return;
                }
            }
        }
        if Instant::now() < self.next_start {
            return;
        }
        let mut cmd = Command::new(&self.exe);
        cmd.args(&self.args);
        // If the reader dies (even by SIGKILL) the pipeline gets SIGTERM and
        // saves the world, instead of running on with nobody showing it.
        unsafe {
            use std::os::unix::process::CommandExt;
            cmd.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM as libc::c_ulong, 0, 0, 0);
                Ok(())
            });
        }
        match cmd.spawn() {
            Ok(c) => {
                println!(
                    "reader: started the pipeline {} (pid {})",
                    self.exe.display(),
                    c.id()
                );
                self.child = Some(c);
                self.started = Instant::now();
                self.starts += 1;
            }
            Err(e) => {
                eprintln!("reader: cannot start {}: {e}", self.exe.display());
                self.next_start = Instant::now() + self.backoff;
                self.backoff = (self.backoff * 2).min(Duration::from_secs(30));
            }
        }
    }

    /// SIGTERM, wait up to `wait` for it to save and leave, then SIGKILL.
    pub fn stop(&mut self, wait: Duration) {
        let Some(mut c) = self.child.take() else { return };
        unsafe {
            libc::kill(c.id() as libc::pid_t, libc::SIGTERM);
        }
        let deadline = Instant::now() + wait;
        loop {
            match c.try_wait() {
                Ok(Some(_)) => return,
                Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
                _ => {
                    let _ = c.kill();
                    let _ = c.wait();
                    return;
                }
            }
        }
    }
}

impl Drop for PipelineChild {
    fn drop(&mut self) {
        self.stop(Duration::from_secs(10));
    }
}

/// One head's frame file, opened when it appears and re-opened when it is
/// replaced (the writer renames a resized frame into place).
pub struct HeadFrame {
    pub spec: HeadSpec,
    path: PathBuf,
    reader: Option<FrameReader>,
    next_try: Instant,
}

impl HeadFrame {
    pub fn new(dir: &Path, spec: HeadSpec) -> Self {
        Self {
            path: frame_path(dir, &spec.name),
            spec,
            reader: None,
            next_try: Instant::now(),
        }
    }

    /// A new frame, if the pipeline published one since the last call.
    pub fn poll(&mut self) -> Option<(&Frame, Option<&[Rect]>)> {
        if self.reader.is_none() {
            if Instant::now() < self.next_try {
                return None;
            }
            match FrameReader::open(&self.path) {
                Ok(r) => self.reader = Some(r),
                Err(_) => {
                    // Not written yet (the pipeline is still founding the
                    // city): look again in a moment.
                    self.next_try = Instant::now() + Duration::from_millis(250);
                    return None;
                }
            }
        }
        let r = self.reader.as_mut()?;
        if !r.poll() {
            return None;
        }
        Some((&r.frame, r.last_damage()))
    }

    /// The newest complete frame taken so far (`None` before the first).
    pub fn frame(&self) -> Option<&Frame> {
        self.reader.as_ref().map(|r| &r.frame).filter(|f| f.seq > 0)
    }

    /// Frames the seqlock threw away (a diagnostic).
    pub fn rejected(&self) -> u64 {
        self.reader.as_ref().map(|r| r.rejected).unwrap_or(0)
    }
}

/// Copy `frame` into a device-pixel buffer, each frame pixel a `k`×`k` block
/// (made opaque: the frame's top byte is 0, a Wayland ARGB buffer needs 0xFF).
/// `rects` are frame (head) pixels, `None` = all of it. The destination
/// rectangles written are appended to `out`.
#[allow(clippy::too_many_arguments)]
pub fn blit(
    frame: &Frame,
    k: usize,
    dst: &mut [u32],
    dst_w: usize,
    dst_h: usize,
    dst_stride: usize,
    rects: Option<&[Rect]>,
    out: &mut Vec<Rect>,
) {
    let (fw, fh) = (frame.width as usize, frame.height as usize);
    if fw == 0 || fh == 0 || frame.px.len() < fw * fh || dst_w == 0 || dst_h == 0 {
        return;
    }
    let k = k.max(1);
    let whole = [Rect::new(0, 0, fw as i32, fh as i32)];
    let list = rects.unwrap_or(&whole);
    let mut row: Vec<u32> = Vec::new();
    for r in list {
        let sx0 = (r.x0.max(0) as usize).min(fw);
        let sy0 = (r.y0.max(0) as usize).min(fh);
        let sx1 = (r.x1.max(0) as usize).min(fw);
        let sy1 = (r.y1.max(0) as usize).min(fh);
        let dx0 = sx0 * k;
        let dx1 = (sx1 * k).min(dst_w);
        if sx1 <= sx0 || sy1 <= sy0 || dx1 <= dx0 {
            continue;
        }
        let mut dy_lo = usize::MAX;
        let mut dy_hi = 0;
        for sy in sy0..sy1 {
            let src = &frame.px[sy * fw + sx0..sy * fw + sx1];
            row.clear();
            if k == 1 {
                row.extend(src.iter().map(|p| p | 0xFF00_0000));
            } else {
                for &p in src {
                    let p = p | 0xFF00_0000;
                    for _ in 0..k {
                        row.push(p);
                    }
                }
            }
            let n = dx1 - dx0;
            for dy in sy * k..((sy + 1) * k).min(dst_h) {
                let o = dy * dst_stride + dx0;
                if o + n > dst.len() {
                    break;
                }
                dst[o..o + n].copy_from_slice(&row[..n]);
                dy_lo = dy_lo.min(dy);
                dy_hi = dy_hi.max(dy + 1);
            }
        }
        if dy_hi > dy_lo {
            out.push(Rect::new(dx0 as i32, dy_lo as i32, dx1 as i32, dy_hi as i32));
        }
    }
}

/// Keep the screen side's rectangle count at most `max` (an X request or a
/// Wayland damage call each). Over that, the rectangles are merged per
/// horizontal band (`max` bands over their rows), so scattered rain or water
/// costs a few strips, not the bounding box of the whole head.
pub fn limit_rects(rects: &mut Vec<Rect>, max: usize) {
    if rects.len() <= max || max == 0 {
        return;
    }
    let y0 = rects.iter().map(|r| r.y0).min().unwrap_or(0);
    let y1 = rects.iter().map(|r| r.y1).max().unwrap_or(0);
    let bands = max.max(1) as i32;
    let span = ((y1 - y0) + bands - 1) / bands;
    let span = span.max(1);
    let mut boxes: Vec<Option<Rect>> = vec![None; bands as usize];
    for r in rects.iter() {
        let i = (((r.y0 - y0) / span) as usize).min(boxes.len() - 1);
        boxes[i] = Some(match boxes[i] {
            None => *r,
            Some(b) => Rect::new(b.x0.min(r.x0), b.y0.min(r.y0), b.x1.max(r.x1), b.y1.max(r.y1)),
        });
    }
    rects.clear();
    rects.extend(boxes.into_iter().flatten());
}

/// Device pixels the rectangles cover (overlaps counted twice).
pub fn area(rects: &[Rect]) -> u64 {
    rects
        .iter()
        .map(|r| (r.x1 - r.x0).max(0) as u64 * (r.y1 - r.y0).max(0) as u64)
        .sum()
}

/// CPU ticks (user+system, `USER_HZ`) and RSS (kB) of a process, from /proc.
pub fn proc_cost(pid: Option<u32>) -> Option<(u64, u64)> {
    let base = match pid {
        Some(p) => format!("/proc/{p}"),
        None => "/proc/self".to_string(),
    };
    let stat = std::fs::read_to_string(format!("{base}/stat")).ok()?;
    let rest = stat.rsplit_once(')')?.1;
    let f: Vec<&str> = rest.split_whitespace().collect();
    let ticks = f.get(11)?.parse::<u64>().ok()? + f.get(12)?.parse::<u64>().ok()?;
    let status = std::fs::read_to_string(format!("{base}/status")).ok()?;
    let rss = status
        .lines()
        .find_map(|l| l.strip_prefix("VmRSS:"))
        .and_then(|v| v.split_whitespace().next()?.parse().ok())
        .unwrap_or(0);
    Some((ticks, rss))
}

/// The reader's `--stats` line: its own cost and the pipeline's, every 10 s,
/// and the totals at exit (B245: "cost per desktop").
pub struct CostMeter {
    on: bool,
    kind: &'static str,
    started: Instant,
    last: Instant,
    last_self: u64,
    last_child: u64,
    self0: u64,
    child_total: u64,
    child_pid: Option<u32>,
    /// Frames shown and device pixels copied since the last report / in total.
    pub frames: u64,
    pub px: u64,
    frames_total: u64,
    px_total: u64,
    child_rss_peak: u64,
}

impl CostMeter {
    pub fn new(on: bool, kind: &'static str) -> Self {
        let s0 = proc_cost(None).map(|c| c.0).unwrap_or(0);
        Self {
            on,
            kind,
            started: Instant::now(),
            last: Instant::now(),
            last_self: s0,
            last_child: 0,
            self0: s0,
            child_total: 0,
            child_pid: None,
            frames: 0,
            px: 0,
            frames_total: 0,
            px_total: 0,
            child_rss_peak: 0,
        }
    }

    /// Count one shown frame of `px` device pixels.
    pub fn shown(&mut self, px: u64) {
        self.frames += 1;
        self.px += px;
    }

    fn child_sample(&mut self, pid: Option<u32>) -> (u64, u64) {
        if pid != self.child_pid {
            self.child_pid = pid;
            self.last_child = pid.and_then(|p| proc_cost(Some(p))).map(|c| c.0).unwrap_or(0);
        }
        let Some(p) = pid else { return (0, 0) };
        let (t, rss) = proc_cost(Some(p)).unwrap_or((self.last_child, 0));
        let d = t.saturating_sub(self.last_child);
        self.last_child = t;
        self.child_total += d;
        self.child_rss_peak = self.child_rss_peak.max(rss);
        (d, rss)
    }

    pub fn tick(&mut self, child: Option<u32>) {
        if !self.on {
            return;
        }
        if child != self.child_pid {
            // A (re)started pipeline: its ticks count from now.
            self.child_pid = child;
            self.last_child = child.and_then(|p| proc_cost(Some(p))).map(|c| c.0).unwrap_or(0);
        }
        if self.last.elapsed() < Duration::from_secs(10) {
            return;
        }
        let span = self.last.elapsed().as_secs_f64();
        let (st, srss) = proc_cost(None).unwrap_or((self.last_self, 0));
        let ds = st.saturating_sub(self.last_self);
        self.last_self = st;
        let (dc, crss) = self.child_sample(child);
        let hz = crate::procstat::USER_HZ;
        println!(
            "[{:>6.1}s] {} reader: frames {} ({:.1}/s) copied {:.1} Mpx/s cpu {:.1}% rss {} kB | pipeline cpu {:.1}% rss {} kB",
            self.started.elapsed().as_secs_f64(),
            self.kind,
            self.frames,
            self.frames as f64 / span,
            self.px as f64 / span / 1e6,
            ds as f64 / hz / span * 100.0,
            srss,
            dc as f64 / hz / span * 100.0,
            crss
        );
        self.frames_total += self.frames;
        self.px_total += self.px;
        self.frames = 0;
        self.px = 0;
        self.last = Instant::now();
    }

    pub fn finish(&mut self, child: Option<u32>) {
        if !self.on {
            return;
        }
        let _ = self.child_sample(child);
        self.frames_total += self.frames;
        self.px_total += self.px;
        let el = self.started.elapsed().as_secs_f64().max(1e-9);
        let st = proc_cost(None).map(|c| c.0).unwrap_or(self.self0);
        let hz = crate::procstat::USER_HZ;
        let rss_peak = std::fs::read_to_string("/proc/self/status")
            .ok()
            .and_then(|s| {
                s.lines()
                    .find_map(|l| l.strip_prefix("VmHWM:"))
                    .and_then(|v| v.split_whitespace().next()?.parse::<u64>().ok())
            })
            .unwrap_or(0);
        println!(
            "RESULT mode={} reader_frames={} reader_fps={:.2} reader_cpu_pct={:.2} reader_rss_peak_kb={} pipeline_cpu_pct={:.2} pipeline_rss_peak_kb={} seconds={:.1}",
            self.kind,
            self.frames_total,
            self.frames_total as f64 / el,
            st.saturating_sub(self.self0) as f64 / hz / el * 100.0,
            rss_peak,
            self.child_total as f64 / hz / el * 100.0,
            self.child_rss_peak,
            el
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(w: u32, h: u32) -> Frame {
        Frame {
            width: w,
            height: h,
            scale: 1,
            screen: (w, h),
            fps: 30,
            seq: 1,
            px: (0..w * h).collect(),
        }
    }

    #[test]
    fn blit_at_one_is_a_copy_made_opaque() {
        let f = frame(4, 3);
        let mut dst = vec![0u32; 12];
        let mut out = Vec::new();
        blit(&f, 1, &mut dst, 4, 3, 4, None, &mut out);
        for (i, p) in dst.iter().enumerate() {
            assert_eq!(*p, i as u32 | 0xFF00_0000);
        }
        assert_eq!(out, vec![Rect::new(0, 0, 4, 3)]);
    }

    #[test]
    fn blit_scales_blocks_and_only_the_damage() {
        let f = frame(4, 3);
        let (w, h) = (8, 6);
        let mut dst = vec![7u32; w * h];
        let mut out = Vec::new();
        blit(&f, 2, &mut dst, w, h, w, Some(&[Rect::new(1, 1, 2, 2)]), &mut out);
        // Frame pixel (1,1) = 5 covers device (2..4, 2..4).
        for y in 0..h {
            for x in 0..w {
                let want = if (2..4).contains(&x) && (2..4).contains(&y) { 5 | 0xFF00_0000 } else { 7 };
                assert_eq!(dst[y * w + x], want, "at {x},{y}");
            }
        }
        assert_eq!(out, vec![Rect::new(2, 2, 4, 4)]);
    }

    #[test]
    fn blit_clips_to_the_destination() {
        // A crop rounded up past the screen (ceil) must not write outside it.
        let f = frame(5, 5);
        let mut dst = vec![0u32; 9 * 9];
        let mut out = Vec::new();
        blit(&f, 2, &mut dst, 9, 9, 9, None, &mut out);
        assert_eq!(out, vec![Rect::new(0, 0, 9, 9)]);
        assert_eq!(dst[8 * 9 + 8], 24 | 0xFF00_0000);
    }

    #[test]
    fn frame_path_matches_the_writer() {
        let d = Path::new("/x");
        assert_eq!(frame_path(d, "DP-1"), PathBuf::from("/x/DP-1.frame"));
        // The heads file turns spaces into '_', the writer keeps [A-Za-z0-9_-].
        assert_eq!(frame_path(d, "Built-in display"), PathBuf::from("/x/Built-in_display.frame"));
    }

    #[test]
    fn many_rects_merge_per_band() {
        let mut v: Vec<Rect> = (0..10).map(|i| Rect::new(i, i * 10, i + 1, i * 10 + 1)).collect();
        limit_rects(&mut v, 5);
        assert_eq!(v.len(), 5);
        // Every original rectangle is still covered.
        for i in 0..10 {
            let r = Rect::new(i, i * 10, i + 1, i * 10 + 1);
            assert!(v.iter().any(|b| b.x0 <= r.x0 && b.y0 <= r.y0 && b.x1 >= r.x1 && b.y1 >= r.y1));
        }
        let mut few = vec![Rect::new(0, 0, 1, 1)];
        limit_rects(&mut few, 5);
        assert_eq!(few.len(), 1);
    }

    #[test]
    fn reader_round_trip_through_the_writer() {
        // The writer publishes a head, the reader's HeadFrame takes it whole,
        // then only the damaged rectangle.
        let dir = std::env::temp_dir().join(format!("clreader-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let spec = HeadSpec::new("T-1", 0, 0, 8, 4, 1);
        let path = frame_path(&dir, &spec.name);
        let mut wr = crate::shm::ShmWriter::open(&path, 8, 4, 1, (8, 4), 30).unwrap();
        let mut src: Vec<u32> = (0..32).collect();
        let crop = crate::slice::HeadCrop { x: 0, y: 0, w: 8, h: 4 };
        wr.publish(1, &src, 8, &crop, &[Rect::new(0, 0, 8, 4)], true);
        let mut hf = HeadFrame::new(&dir, spec);
        {
            let (f, d) = hf.poll().expect("first frame");
            assert_eq!(f.px, src);
            assert!(d.is_none(), "a fresh reader copies everything");
        }
        src[9] = 999;
        wr.publish(2, &src, 8, &crop, &[Rect::new(1, 1, 2, 2)], false);
        let (f, d) = hf.poll().expect("second frame");
        assert_eq!(f.px[9], 999);
        assert_eq!(d.unwrap(), &[Rect::new(1, 1, 2, 2)]);
        assert!(hf.poll().is_none(), "nothing new");
        drop(wr);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
