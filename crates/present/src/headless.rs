//! B245: the pipeline without a compositor connection.
//!
//! GNOME (Mutter) has no layer-shell and X11 has no Wayland at all, so before
//! B245 those desktops ran their own reduced render loops (`present_gnome`,
//! `present_x11`): no sky, weather, day/night, clouds or water. Now they are
//! thin readers, like the Plasma plugin: the reader finds the monitors, writes
//! them to a **heads file**, and starts this pipeline with
//! `--export-shm <dir> --headless <dir>/heads`. The pipeline runs every feature
//! and publishes one shared-memory frame per head (`shm.rs`); the reader copies
//! each frame's damage into its window.
//!
//! # Heads file
//!
//! One head per line, `#` starts a comment:
//!
//! ```text
//! # name x y width height scale
//! DP-1 0 0 2560 1440 1
//! HDMI-1 2560 0 1920 1080 1
//! ```
//!
//! `x y width height` are logical pixels (Wayland's logical layout; on X11
//! simply pixels), `scale` the integer device-pixel factor (GNOME's monitor
//! scale; 1 on X11). Names hold no whitespace (`sanitise_name`). The reader
//! rewrites the file atomically (temp + rename) when the monitors change and the
//! pipeline notices within half a second.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

/// One monitor as a reader names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeadSpec {
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
    pub scale: u32,
}

impl HeadSpec {
    pub fn new(name: &str, x: i32, y: i32, w: u32, h: u32, scale: u32) -> Self {
        Self {
            name: sanitise_name(name),
            x,
            y,
            w,
            h,
            scale: scale.max(1),
        }
    }
}

/// A monitor name as one token: whitespace becomes `_`, an empty name `head`.
pub fn sanitise_name(name: &str) -> String {
    let s: String = name
        .trim()
        .chars()
        .map(|c| if c.is_whitespace() || c == '#' { '_' } else { c })
        .collect();
    if s.is_empty() {
        "head".into()
    } else {
        s
    }
}

/// Parse a heads file. Malformed lines are skipped (a half-written file never
/// reaches the reader: it is renamed into place), zero-sized heads too.
pub fn parse(text: &str) -> Vec<HeadSpec> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.len() < 5 {
            continue;
        }
        let (Ok(x), Ok(y), Ok(w), Ok(h)) = (
            f[1].parse::<i32>(),
            f[2].parse::<i32>(),
            f[3].parse::<u32>(),
            f[4].parse::<u32>(),
        ) else {
            continue;
        };
        let scale = f.get(5).and_then(|v| v.parse::<u32>().ok()).unwrap_or(1);
        if w == 0 || h == 0 || w > 16_384 || h > 16_384 {
            continue;
        }
        out.push(HeadSpec::new(f[0], x, y, w, h, scale));
    }
    out
}

/// The heads file's text for `heads`.
pub fn format(heads: &[HeadSpec]) -> String {
    let mut s = String::from("# name x y width height scale (B245)\n");
    for h in heads {
        s.push_str(&format!(
            "{} {} {} {} {} {}\n",
            sanitise_name(&h.name),
            h.x,
            h.y,
            h.w,
            h.h,
            h.scale.max(1)
        ));
    }
    s
}

/// Write the heads file atomically (temp name in the same directory, then a
/// rename), so the pipeline never reads half a file.
pub fn write_atomic(path: &Path, heads: &[HeadSpec]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "heads".into());
    let tmp = path.with_file_name(format!(".{name}.new"));
    fs::write(&tmp, format(heads))?;
    fs::rename(&tmp, path)
}

/// The heads that form the wallpaper: the same rule as `layout::layout` (real
/// monitors, `include` wins, `ignore` drops; a machine with only virtual
/// outputs, a VM, still gets them).
pub fn live(specs: &[HeadSpec], include: &[String], ignore: &[String]) -> Vec<HeadSpec> {
    let ok = |h: &&HeadSpec| h.w > 0 && h.h > 0;
    let mut v: Vec<HeadSpec> = specs
        .iter()
        .filter(ok)
        .filter(|h| crate::layout::included(&h.name, include, ignore))
        .cloned()
        .collect();
    if v.is_empty() {
        v = specs
            .iter()
            .filter(ok)
            .filter(|h| !ignore.iter().any(|n| *n == h.name))
            .cloned()
            .collect();
    }
    v
}

/// Watches the heads file: `poll` hands back the heads when the file changed.
pub struct HeadsWatch {
    path: PathBuf,
    stamp: Option<(SystemTime, u64, u64)>,
    next: Instant,
}

impl HeadsWatch {
    pub fn new(path: &Path) -> Self {
        Self {
            path: path.to_path_buf(),
            stamp: None,
            next: Instant::now(),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn stamp(&self) -> Option<(SystemTime, u64, u64)> {
        use std::os::unix::fs::MetadataExt;
        let md = fs::metadata(&self.path).ok()?;
        Some((md.modified().ok()?, md.len(), md.ino()))
    }

    /// New heads if the file changed since the last call (at most every
    /// `every`; the first call always reads it).
    pub fn poll(&mut self, every: Duration) -> Option<Vec<HeadSpec>> {
        let now = Instant::now();
        if now < self.next {
            return None;
        }
        self.next = now + every;
        let st = self.stamp()?;
        if self.stamp == Some(st) {
            return None;
        }
        let text = fs::read_to_string(&self.path).ok()?;
        self.stamp = Some(st);
        let heads = parse(&text);
        if heads.is_empty() {
            return None;
        }
        Some(heads)
    }
}

/// How often the headless loop looks at the heads file.
pub const HEADS_POLL: Duration = Duration::from_millis(500);

/// Run the full pipeline with no compositor: the heads come from `heads_path`
/// and the frames go to `config.export_shm` (required). Returns when the
/// pipeline stops (signal, `--seconds`, an update).
pub fn run_headless(
    config: crate::WallpaperConfig,
    heads_path: &Path,
) -> Result<crate::RunStats, Box<dyn std::error::Error>> {
    if config.export_shm.is_none() {
        return Err("--headless needs --export-shm (the readers show the shared-memory frames)".into());
    }
    crate::setup_signal_handlers();
    let mut watch = HeadsWatch::new(heads_path);
    // The reader writes the file before it starts us; wait a little for it
    // anyway (a slow disk, a reader that restarts).
    let deadline = Instant::now() + Duration::from_secs(10);
    let first = loop {
        if let Some(h) = watch.poll(Duration::ZERO) {
            break h;
        }
        if Instant::now() > deadline {
            return Err(format!("no heads in {}", heads_path.display()).into());
        }
        if crate::TERMINATING.load(std::sync::atomic::Ordering::Relaxed) {
            return Err("stopped before any heads were named".into());
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    println!(
        "headless: {} head(s) from {}: {}",
        first.len(),
        heads_path.display(),
        first
            .iter()
            .map(|h| format!("{} {}x{}+{}+{} @{}", h.name, h.w, h.h, h.x, h.y, h.scale))
            .collect::<Vec<_>>()
            .join(", ")
    );
    let mut state = crate::WallpaperState::new(config.clone(), None);
    state.set_headless_heads(&first);
    crate::run_loop(
        config,
        state,
        &mut |state, timeout| {
            // No events to wait on: sleep in short slices so a signal, or a
            // monitor change in the heads file, is seen promptly.
            let until = Instant::now() + timeout;
            loop {
                if let Some(h) = watch.poll(HEADS_POLL) {
                    println!("headless: heads changed ({} head(s))", h.len());
                    state.set_headless_heads(&h);
                    break;
                }
                let now = Instant::now();
                if now >= until || crate::TERMINATING.load(std::sync::atomic::Ordering::Relaxed) {
                    break;
                }
                std::thread::sleep((until - now).min(Duration::from_millis(100)));
            }
            Ok(())
        },
        &mut || {},
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heads_file_round_trips() {
        let heads = vec![
            HeadSpec::new("DP-1", 0, 0, 2560, 1440, 1),
            HeadSpec::new("HDMI-A-1", 2560, -120, 1920, 1080, 2),
        ];
        assert_eq!(parse(&format(&heads)), heads);
    }

    #[test]
    fn bad_lines_and_comments_are_skipped() {
        let text = "# hi\nDP-1 0 0 1920 1080 1 # trailing\nbroken 1 2\nzero 0 0 0 1080 1\nVirtual-1 0 0 1280 800\n";
        let h = parse(text);
        assert_eq!(h.len(), 2);
        assert_eq!(h[0], HeadSpec::new("DP-1", 0, 0, 1920, 1080, 1));
        // A missing scale is 1.
        assert_eq!(h[1].scale, 1);
    }

    #[test]
    fn names_are_one_token() {
        assert_eq!(sanitise_name("Built-in display"), "Built-in_display");
        assert_eq!(sanitise_name("  "), "head");
        let h = parse(&format(&[HeadSpec::new("A B", 0, 0, 10, 10, 1)]));
        assert_eq!(h[0].name, "A_B");
    }

    #[test]
    fn virtual_heads_only_when_nothing_real() {
        let vm = vec![HeadSpec::new("Virtual-1", 0, 0, 1920, 1080, 1)];
        assert_eq!(live(&vm, &[], &[]).len(), 1, "a VM's only output is used");
        let desk = vec![
            HeadSpec::new("DP-1", 0, 0, 2560, 1440, 1),
            HeadSpec::new("HEADLESS-1", 0, 1440, 1920, 1080, 1),
        ];
        let l = live(&desk, &[], &[]);
        assert_eq!(l.len(), 1);
        assert_eq!(l[0].name, "DP-1");
        assert!(live(&vm, &[], &["Virtual-1".into()]).is_empty());
    }

    #[test]
    fn watch_sees_a_rewrite() {
        let dir = std::env::temp_dir().join(format!("clheads-{}", std::process::id()));
        let path = dir.join("heads");
        write_atomic(&path, &[HeadSpec::new("A", 0, 0, 100, 50, 1)]).unwrap();
        let mut w = HeadsWatch::new(&path);
        assert_eq!(w.poll(Duration::ZERO).unwrap()[0].w, 100);
        assert!(w.poll(Duration::ZERO).is_none(), "unchanged file is not re-read");
        write_atomic(&path, &[HeadSpec::new("A", 0, 0, 200, 50, 1)]).unwrap();
        assert_eq!(w.poll(Duration::ZERO).unwrap()[0].w, 200, "rename gives a new inode");
        let _ = fs::remove_dir_all(&dir);
    }
}
