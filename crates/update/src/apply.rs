//! Installing a staged update at the next start of the program.
//!
//! * Linux: the tarball is unpacked next to the download and its `install.sh
//!   --update --no-restart` swaps the files (each one copied beside the old
//!   and renamed over it, so a running binary is replaced atomically); then
//!   the program starts the new binary in its place ([`Applied::Relaunch`]).
//! * Windows: the staged installer runs silently and per-user
//!   (`/S /UPDATE`); it closes this program, installs and starts the new one
//!   ([`Applied::Exit`]).
//!
//! B239: before the new files go in, the old version is copied aside and a
//! watchdog started (see [`crate::trial`]); a new version that fails to start
//! or dies within two minutes is rolled back and marked bad.

use std::path::{Path, PathBuf};

use crate::state::{self, Staged};
use crate::version::Version;

#[derive(Debug, PartialEq, Eq)]
pub enum Applied {
    /// Nothing staged, or not an installed copy, or the update failed.
    Nothing,
    /// Linux: the new binary is installed here; start it with the same arguments.
    Relaunch(PathBuf),
    /// Windows: the installer took over; leave now.
    Exit,
}

/// The staged update that should be installed now: newer than `current`,
/// not marked bad, its file still there and still matching its SHA-256.
pub fn pending(dir: &Path, current: &Version) -> Option<Staged> {
    let st = state::load(dir);
    let s = st.staged?;
    let v = Version::parse(&s.version)?;
    if v <= *current || st.bad.contains(&s.version) {
        return None;
    }
    let h = crate::sha::sha256_file(Path::new(&s.path)).ok()?;
    (h == s.sha256).then_some(s)
}

/// Remember that `version` was tried (and drop the staged entry).
pub fn mark_tried(dir: &Path, version: &str) {
    let mut st = state::load(dir);
    if !st.bad.iter().any(|b| b == version) {
        st.bad.push(version.to_string());
    }
    st.staged = None;
    state::save(dir, &st);
}

/// Is this program the installed copy (not a build in a source tree)? Only the
/// installed copy updates itself.
pub fn is_installed_copy() -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    let Some(dir) = exe.parent() else { return false };
    #[cfg(windows)]
    {
        dir.join("Uninstall.exe").exists()
    }
    #[cfg(not(windows))]
    {
        let root = install_root();
        exe.canonicalize().map(|e| e.starts_with(&root)).unwrap_or(false) || dir.starts_with(&root)
    }
}

/// `$XDG_DATA_HOME/citylive-2` (default `~/.local/share/citylive-2`).
#[cfg(not(windows))]
pub fn install_root() -> PathBuf {
    let var = |k: &str| std::env::var(k).ok().filter(|v| !v.trim().is_empty());
    if let Some(d) = var("XDG_DATA_HOME") {
        return PathBuf::from(d).join("citylive-2");
    }
    PathBuf::from(var("HOME").unwrap_or_default()).join(".local/share/citylive-2")
}

/// Install a staged update if there is one. Call before anything else starts.
/// `enabled` is the "Check for updates automatically" setting.
pub fn apply_at_start(enabled: bool) -> Applied {
    if !enabled || !crate::kind::detect().self_updating() {
        return Applied::Nothing;
    }
    let dir = state::default_dir();
    let Ok(current) = Version::parse(crate::VERSION).ok_or(()) else { return Applied::Nothing };
    let Some(staged) = pending(&dir, &current) else { return Applied::Nothing };
    apply_now(&staged, &dir)
}

/// B239: install `staged` now. The old version is copied aside, the trial is
/// written and the watchdog (the old program, from the copy) started; then the
/// new files go in and the caller starts the new version (Linux) or leaves the
/// installer to it (Windows).
pub fn apply_now(staged: &Staged, dir: &Path) -> Applied {
    crate::trial::log(dir, &format!("installing {} (from {})", staged.version, crate::VERSION));
    let exe = std::env::current_exe().unwrap_or_default();
    let mut t = crate::trial::Trial {
        version: staged.version.clone(),
        from: crate::VERSION.to_string(),
        started: crate::trial::now(),
        pid: std::process::id(),
        pid_follows: cfg!(unix),
        prev: dir.join("prev").to_string_lossy().to_string(),
        args: std::env::args().skip(1).collect(),
        unit: crate::trial::current_unit(),
        env: crate::trial::xdg_env(),
        ..Default::default()
    };
    match install(staged, dir, &exe, &mut t) {
        Ok(a) => a,
        Err(e) => {
            crate::trial::log(dir, &format!("the update to {} failed: {e}; staying on {}", staged.version, crate::VERSION));
            crate::trial::clear(dir);
            mark_tried(dir, &staged.version);
            Applied::Nothing
        }
    }
}

/// Start the watchdog from the backup, outside our own service (a crash of
/// the new version must not take the watchdog down with it).
fn start_watchdog(t: &crate::trial::Trial, dir: &Path) -> Result<(), String> {
    let prev = Path::new(&t.prev);
    let watcher = if cfg!(windows) { prev.join("citylive.exe") } else { prev.join("bin/citylive-iso") };
    if !watcher.is_file() {
        return Err(format!("no watchdog program at {}", watcher.display()));
    }
    #[cfg(target_os = "linux")]
    if t.unit.is_some() {
        let name = format!("citylive-2-update-watch-{}", t.started);
        let ok = std::process::Command::new("systemd-run")
            .args(["--user", "--quiet", "--collect", "--unit", &name, "--"])
            .arg(&watcher)
            .arg("--update-watch")
            .arg(dir)
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if ok {
            return Ok(());
        }
    }
    let mut cmd = std::process::Command::new(&watcher);
    cmd.arg("--update-watch").arg(dir).stdin(std::process::Stdio::null());
    crate::trial::spawn_detached(&mut cmd).map(|_| ()).map_err(|e| format!("cannot start the watchdog: {e}"))
}

#[cfg(not(windows))]
fn install(staged: &Staged, dir: &Path, exe: &Path, t: &mut crate::trial::Trial) -> Result<Applied, String> {
    use std::process::Command;
    let root = install_root();
    t.install_dir = root.to_string_lossy().to_string();
    // The same program in its new version (citylive-iso, -gnome or -x11).
    let name = exe.file_name().map(|n| n.to_owned()).unwrap_or_else(|| "citylive-iso".into());
    let new_exe = root.join("bin").join(&name);
    t.exe = new_exe.to_string_lossy().to_string();
    let prev = PathBuf::from(&t.prev);
    crate::trial::backup(&root, &prev, false).map_err(|e| format!("cannot back up the current version: {e}"))?;

    let unpack = dir.join("unpack");
    let _ = std::fs::remove_dir_all(&unpack);
    std::fs::create_dir_all(&unpack).map_err(|e| e.to_string())?;
    let ok = Command::new("tar")
        .arg("-xzf")
        .arg(&staged.path)
        .arg("-C")
        .arg(&unpack)
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if !ok {
        return Err(format!("could not unpack {}", staged.path));
    }
    let top = std::fs::read_dir(&unpack)
        .ok()
        .and_then(|rd| rd.flatten().map(|e| e.path()).find(|p| p.join("install.sh").is_file()))
        .ok_or("the tarball has no install.sh")?;
    crate::trial::save(dir, t).map_err(|e| format!("cannot write the trial: {e}"))?;
    start_watchdog(t, dir)?;
    let ran = Command::new("sh")
        .arg(top.join("install.sh"))
        .args(["--update", "--no-restart"])
        .stdin(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    let _ = std::fs::remove_dir_all(&unpack);
    if !ran || !new_exe.is_file() {
        // Half a swap is worse than none: put the old files back.
        let _ = crate::trial::restore(t);
        return Err("install.sh failed".into());
    }
    let _ = std::fs::remove_file(&staged.path);
    let mut st = state::load(dir);
    st.staged = None;
    state::save(dir, &st);
    crate::trial::log(dir, &format!("files of {} in place; starting it", staged.version));
    Ok(Applied::Relaunch(new_exe))
}

#[cfg(windows)]
fn install(staged: &Staged, dir: &Path, exe: &Path, t: &mut crate::trial::Trial) -> Result<Applied, String> {
    let root = exe.parent().ok_or("no install folder")?.to_path_buf();
    t.install_dir = root.to_string_lossy().to_string();
    t.exe = root.join("citylive.exe").to_string_lossy().to_string();
    t.args.clear();
    let prev = PathBuf::from(&t.prev);
    crate::trial::backup(&root, &prev, true).map_err(|e| format!("cannot back up the current version: {e}"))?;
    crate::trial::save(dir, t).map_err(|e| format!("cannot write the trial: {e}"))?;
    start_watchdog(t, dir)?;
    let mut cmd = std::process::Command::new(&staged.path);
    cmd.args(["/S", "/UPDATE"]);
    crate::trial::spawn_detached(&mut cmd).map_err(|e| format!("could not start the installer: {e}"))?;
    let mut st = state::load(dir);
    st.staged = None;
    state::save(dir, &st);
    crate::trial::log(dir, &format!("installer for {} started; it closes this program and starts the new one", staged.version));
    Ok(Applied::Exit)
}

/// Start the freshly installed binary in place of this process (Linux).
#[cfg(unix)]
pub fn relaunch(exe: &Path) -> std::io::Error {
    use std::os::unix::process::CommandExt;
    std::process::Command::new(exe).args(std::env::args_os().skip(1)).exec()
}
