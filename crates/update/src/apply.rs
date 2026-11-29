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

/// B323: how often the Windows installer may be started for one version: the
/// first try and one retry on the next start. The program cannot see the
/// installer's exit code (it is a separate process), so "still the old version
/// next time" is the signal that it did not take.
pub const MAX_INSTALL_ATTEMPTS: u32 = 2;

/// B323 r2: how many later starts still try to delete the programs the
/// installer moved aside. One of them may still be a program finishing its
/// exit when the confirming start runs; by the next start it is free.
pub const CLEAN_STARTS: u32 = 5;

/// B323 r2: the programs the installer moves aside, in the install folder.
pub const ASIDES: [&str; 3] = ["citylive.exe.old", "citylive-settings.exe.old", "Uninstall.exe.old"];

/// B323: what to do about an install that may not have taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Again {
    /// Start the installer (first try, or the one retry).
    Install,
    /// Tried often enough: give up, mark the version bad, say so.
    GiveUp,
    /// This is already the new version (or newer): forget the record.
    Done,
}

/// B323: the decision, from the attempts recorded and the version this program
/// is. Pure, so it is tested without Windows.
pub fn again(attempts: u32, version: &str, current: &Version) -> Again {
    let Some(wanted) = Version::parse(version) else { return Again::GiveUp };
    if wanted <= *current {
        return Again::Done;
    }
    if attempts >= MAX_INSTALL_ATTEMPTS {
        return Again::GiveUp;
    }
    Again::Install
}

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
///
/// B323: an install that was started and did not take (the Windows installer
/// runs on its own and this program exits before it ends) is retried once from
/// its [`state::Retry`] record, even when a trial rollback has meanwhile put the
/// version in `bad`.
pub fn pending(dir: &Path, current: &Version) -> Option<Staged> {
    let st = state::load(dir);
    if let Some(r) = &st.retry {
        if r.attempts < MAX_INSTALL_ATTEMPTS {
            let newer = Version::parse(&r.version).map(|v| v > *current).unwrap_or(false);
            if !newer {
                return None;
            }
            let h = crate::sha::sha256_file(Path::new(&r.path)).ok()?;
            return (h == r.sha256).then(|| Staged {
                version: r.version.clone(),
                path: r.path.clone(),
                sha256: r.sha256.clone(),
            });
        }
    }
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

/// B323: delete the `*.old` files the installer moved aside. It cannot always
/// do it itself: one may still be a program that has not finished closing. If a
/// half-done install left no program at all, the moved-aside one is put back
/// rather than deleted. Returns the ones that could not be deleted, with the
/// error, so the caller can say so once.
///
/// B323 r2: no longer Windows-only, so the decision and the retry can be
/// tested here; the file names only exist on Windows.
pub fn clean_old_files_in(dir: &Path) -> Vec<String> {
    let gone = dir.join("citylive.exe");
    let aside = dir.join("citylive.exe.old");
    if !gone.exists() && aside.exists() {
        let _ = std::fs::rename(&aside, &gone);
    }
    let mut failed = Vec::new();
    for name in ASIDES {
        let p = dir.join(name);
        if !p.exists() {
            continue;
        }
        if let Err(e) = std::fs::remove_file(&p) {
            failed.push(format!("{} ({e})", p.display()));
        }
    }
    failed
}

/// The folder this program runs from: the install folder on Windows.
pub fn program_dir() -> Option<PathBuf> {
    std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf))
}

/// B323 r2: what to do about the moved-aside programs after a delete attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Clean {
    /// Nothing is left (or was never there).
    Done,
    /// Some file could not be deleted; this many further tries are allowed.
    Again(u32),
}

/// B323 r2: the decision, pure so it is tested without Windows. A failed
/// delete uses up one of the remaining starts; the count never goes below zero
/// (each start still tries once when a file is there).
pub fn clean_after(left: u32, failed: bool) -> Clean {
    if failed { Clean::Again(left.saturating_sub(1)) } else { Clean::Done }
}

/// B323 r2: try to delete the programs the installer moved aside, saying a
/// failure once and remembering the retries in `st`. `progs` is the install
/// folder. Returns what is left.
/// `log_dir` is the update folder: the log never goes into the program folder
/// (the uninstaller would leave it behind).
pub fn sweep(progs: &Path, log_dir: &Path, st: &mut state::State) -> Clean {
    let failed = clean_old_files_in(progs);
    match clean_after(st.clean_left, !failed.is_empty()) {
        Clean::Done => {
            st.clean_left = 0;
            st.clean_said = false;
            Clean::Done
        }
        Clean::Again(left) => {
            if !st.clean_said {
                for f in &failed {
                    crate::trial::log(log_dir, &format!("could not delete {f}; trying again later"));
                }
                st.clean_said = true;
            }
            st.clean_left = left;
            Clean::Again(left)
        }
    }
}

/// B323 r2: the same, for the caller that only has the update folder: loads and
/// saves the state itself. Called at every start, and once when the update is
/// confirmed (by then the old program has finished closing and the file is
/// free — the one clean at the start was too early for it).
pub fn sweep_asides(dir: &Path) {
    let mut st = state::load(dir);
    let progs = program_dir().unwrap_or_else(|| dir.to_path_buf());
    sweep(&progs, dir, &mut st);
    state::save(dir, &st);
}

/// B323 r2: `Citylive2-Setup-<v>.exe` names whose version is this one or
/// older: the installer that took, and whatever it replaced. Anything newer,
/// or not an installer of ours, is left alone. Pure, so it is tested.
pub fn stale_installers(names: &[String], current: &Version) -> Vec<String> {
    names
        .iter()
        .filter(|n| match installer_version(n) {
            Some(v) => v <= *current,
            None => false,
        })
        .cloned()
        .collect()
}

/// The version in `Citylive2-Setup-<v>.exe` (`None` for any other name).
pub fn installer_version(name: &str) -> Option<Version> {
    let v = name.strip_prefix("Citylive2-Setup-")?.strip_suffix(".exe")?;
    Version::parse(v)
}

/// B323 r2: once an update is confirmed, the installer that did it (and any
/// older one still in the update folder) is no longer needed.
fn drop_stale_installers(dir: &Path, current: &Version) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let names: Vec<String> = rd.flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
    for name in stale_installers(&names, current) {
        match std::fs::remove_file(dir.join(&name)) {
            Ok(()) => crate::trial::log(
                dir,
                &format!("removed {name}: this is {current}, so that installer is not needed"),
            ),
            Err(e) => crate::trial::log(dir, &format!("could not remove {name}: {e}")),
        }
    }
}

/// B323: called at every start, before a staged update is applied. When this is
/// the version an install was started for (or a newer one), the install took:
/// forget the record, drop the staged installer, the installers of this version
/// and older, and the files it moved aside. While it is still the old version
/// the record stays, so [`apply_at_start`] can retry once.
pub fn finish_pending(dir: &Path) {
    let progs = program_dir().unwrap_or_else(|| dir.to_path_buf());
    finish_pending_at(dir, &progs);
}

/// [`finish_pending`] with the install folder named (so the deletes are tested
/// on the same code).
pub fn finish_pending_at(dir: &Path, progs: &Path) {
    let mut st = state::load(dir);
    let mut took = None;
    if let Some(r) = st.retry.clone() {
        if let (Some(now), Some(wanted)) = (Version::parse(crate::VERSION), Version::parse(&r.version)) {
            if now >= wanted {
                took = Some((r, now));
            }
        }
    }
    match took {
        Some((r, now)) => {
            st.retry = None;
            st.staged = None;
            // B323 r2: the confirming start is the first to try the deletes (it
            // may find the old program's file still locked), then a few later
            // starts and the confirmation.
            st.clean_left = CLEAN_STARTS;
            state::save(dir, &st);
            let _ = std::fs::remove_file(&r.path);
            crate::trial::log(dir, &format!("{} is in place; the staged installer is gone", r.version));
            drop_stale_installers(dir, &now);
            sweep(progs, dir, &mut st);
            state::save(dir, &st);
        }
        None => {
            // An earlier start left a `*.old` behind (a program still closing,
            // or the state lost): try again, up to CLEAN_STARTS after the
            // update, and once per start even after that when a file is there.
            if st.clean_left > 0 || ASIDES.iter().any(|n| progs.join(n).exists()) {
                sweep(progs, dir, &mut st);
                state::save(dir, &st);
            }
            // An install started by an older updater (0.2.0) leaves no record, so
            // nothing above confirms it: installers for this version or older are
            // of no use whoever started them.
            if let Some(now) = Version::parse(crate::VERSION) {
                drop_stale_installers(dir, &now);
            }
        }
    }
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
    // B323: the installer is a separate process and this program exits before it
    // finishes, so nothing here can see whether it took. The record of the
    // attempt is how the next start knows to try once more (and only once).
    let Some(current) = Version::parse(crate::VERSION) else { return Err("this build has no version".into()) };
    let mut st = state::load(dir);
    let attempts = st.retry.as_ref().filter(|r| r.version == staged.version).map(|r| r.attempts).unwrap_or(0);
    match again(attempts, &staged.version, &current) {
        Again::Done => {
            st.retry = None;
            st.staged = None;
            state::save(dir, &st);
            return Ok(Applied::Nothing);
        }
        Again::GiveUp => {
            crate::trial::log(
                dir,
                &format!(
                    "the installer for {} was started {} time(s) and this is still {}; not trying again",
                    staged.version, attempts, crate::VERSION
                ),
            );
            st.retry = None;
            state::save(dir, &st);
            mark_tried(dir, &staged.version);
            let _ = std::fs::remove_file(&staged.path);
            let mut n = crate::news::load(dir);
            n.notice(
                "install",
                &format!(
                    "The update to {} could not replace Citylive 2 on this computer; it is still {}. The next \
                     release gets a fresh try.",
                    staged.version,
                    crate::VERSION
                ),
            );
            crate::news::save(dir, &n);
            return Ok(Applied::Nothing);
        }
        Again::Install => {}
    }
    // Record the attempt *before* the installer runs, and keep `staged`: when the
    // new files are not there on the next start, `pending` still finds it.
    st.retry = Some(state::Retry {
        version: staged.version.clone(),
        path: staged.path.clone(),
        sha256: staged.sha256.clone(),
        attempts: attempts + 1,
    });
    state::save(dir, &st);
    if attempts > 0 {
        crate::trial::log(dir, &format!("retrying the installer for {} (attempt {} of {MAX_INSTALL_ATTEMPTS})", staged.version, attempts + 1));
    }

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
    crate::trial::log(
        dir,
        &format!(
            "installer for {} started (attempt {attempts_of}); it closes this program, replaces the files and starts the new one",
            staged.version,
            attempts_of = attempts + 1
        ),
    );
    Ok(Applied::Exit)
}

/// Start the freshly installed binary in place of this process (Linux).
#[cfg(unix)]
pub fn relaunch(exe: &Path) -> std::io::Error {
    use std::os::unix::process::CommandExt;
    std::process::Command::new(exe).args(std::env::args_os().skip(1)).exec()
}
