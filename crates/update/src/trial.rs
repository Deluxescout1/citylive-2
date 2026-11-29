//! B239: the two-minute trial after an update, and rollback.
//!
//! Before the new version is started, the old one is copied to
//! `<cache>/update/prev` and `trial.json` records what is on trial. Then:
//!
//! * the new version, at every start, counts its starts and writes its pid
//!   (`health`); after [`OK_SECS`] of running it confirms the update
//!   ([`confirm`]): the trial file and the backup go, the what's-new note is
//!   queued;
//! * a **watchdog** — the *old* program, started from the backup with
//!   `--update-watch <dir>`, outside the wallpaper's own service — checks once
//!   a second that the new one started (within [`START_GRACE_SECS`]) and is
//!   still alive. If not, it rolls back;
//! * the new version also rolls back by itself when it finds it is being
//!   started a second time while still on trial (a service manager restarted
//!   it after a crash).
//!
//! Rolling back puts the backup in place, adds the version to `bad` in
//! `state.json` (it is never offered again on this machine), logs why to
//! `update.log`, leaves a notice for the settings page and starts the old
//! version again. A lock file makes sure only one of the watchdog and the
//! restarted program does it.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The new version must run this long without dying to be kept.
pub const OK_SECS: i64 = 120;
/// ...and must have started (written its health line) within this.
pub const START_GRACE_SECS: i64 = 60;
/// The watchdog gives up waiting (and keeps the new version) after this.
pub const WATCH_MAX_SECS: i64 = OK_SECS + 90;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Health {
    pub pid: u32,
    pub started: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Trial {
    /// The version on trial and the one it replaced.
    pub version: String,
    pub from: String,
    /// When the new files went in (seconds since the epoch).
    pub started: i64,
    /// Linux: the process that exec'd the new binary (exec keeps the pid, so
    /// this is the new version's pid until it writes its own).
    pub pid: u32,
    pub pid_follows: bool,
    pub install_dir: String,
    /// The copy of the old version.
    pub prev: String,
    /// The program (and arguments) to start again after a rollback.
    pub exe: String,
    pub args: Vec<String>,
    /// The systemd user unit the wallpaper runs in, if any.
    pub unit: Option<String>,
    /// `XDG_*` folders at the time of the update (the watchdog may run in a
    /// different environment).
    pub env: Vec<(String, String)>,
    /// How often the new version has been started.
    pub starts: u32,
    pub health: Option<Health>,
}

fn file(dir: &Path) -> PathBuf {
    dir.join("trial.json")
}

pub fn load(dir: &Path) -> Option<Trial> {
    std::fs::read_to_string(file(dir)).ok().and_then(|t| serde_json::from_str(&t).ok())
}

pub fn save(dir: &Path, t: &Trial) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join("trial.json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(t).map_err(std::io::Error::other)?)?;
    std::fs::rename(&tmp, file(dir))
}

pub fn clear(dir: &Path) {
    let _ = std::fs::remove_file(file(dir));
}

pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// `YYYY-MM-DD HH:MM:SS` UTC.
pub fn stamp(t: i64) -> String {
    let (days, rem) = (t.div_euclid(86_400), t.rem_euclid(86_400));
    // Civil from days (Howard Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}", rem / 3600, rem % 3600 / 60, rem % 60)
}

/// One line in `<dir>/update.log` (and on stdout, which is the program's log).
pub fn log(dir: &Path, line: &str) {
    use std::io::Write;
    println!("update: {line}");
    let _ = std::fs::create_dir_all(dir);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("update.log")) {
        let _ = writeln!(f, "{} [{} pid {}] {line}", stamp(now()), crate::VERSION, std::process::id());
    }
}

/// Is process `pid` running (and not a zombie)?
pub fn alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    #[cfg(target_os = "linux")]
    {
        let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else { return false };
        let state = stat.rsplit_once(") ").and_then(|(_, r)| r.chars().next()).unwrap_or('?');
        state != 'Z' && state != 'X'
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).contains(&format!("\"{pid}\"")))
            .unwrap_or(true)
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        true
    }
}

/// The systemd unit this process runs in (`citylive-2.service`), if any.
pub fn current_unit() -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        std::env::var_os("INVOCATION_ID")?;
        let cg = std::fs::read_to_string("/proc/self/cgroup").ok()?;
        let last = cg.lines().next()?.rsplit('/').next()?.to_string();
        last.ends_with(".service").then_some(last)
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

/// The `XDG_*` folders worth carrying over to the watchdog.
pub fn xdg_env() -> Vec<(String, String)> {
    ["XDG_DATA_HOME", "XDG_CONFIG_HOME", "XDG_CACHE_HOME", "XDG_RUNTIME_DIR", "LOCALAPPDATA", "HOME"]
        .iter()
        .filter_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()).map(|v| (k.to_string(), v)))
        .collect()
}

/// Copy a folder tree (files keep their permissions).
pub fn copy_tree(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for e in std::fs::read_dir(src)? {
        let e = e?;
        let p = e.path();
        let to = dst.join(e.file_name());
        if p.is_dir() {
            copy_tree(&p, &to)?;
        } else {
            std::fs::copy(&p, &to)?;
        }
    }
    Ok(())
}

/// The parts of a per-user Linux install that make up a version (the
/// tarball's layout, so the copy can be reinstalled with its own install.sh).
pub const LINUX_PARTS: &[&str] =
    &["bin", "plasma", "gnome-extension", "share", "VERSION", "LICENSE", "README.txt", "install.sh", "uninstall.sh"];

/// Copy the installed version to `prev` (replacing an older copy).
pub fn backup(install_dir: &Path, prev: &Path, windows: bool) -> std::io::Result<()> {
    let _ = std::fs::remove_dir_all(prev);
    if windows {
        return copy_tree(install_dir, prev);
    }
    std::fs::create_dir_all(prev)?;
    for part in LINUX_PARTS {
        let p = install_dir.join(part);
        if p.is_dir() {
            copy_tree(&p, &prev.join(part))?;
        } else if p.is_file() {
            std::fs::copy(&p, prev.join(part))?;
        }
    }
    if !prev.join("bin").is_dir() {
        return Err(std::io::Error::other(format!("{} has no bin folder", install_dir.display())));
    }
    Ok(())
}

/// The child gets the update-time environment.
fn with_env(cmd: &mut Command, t: &Trial) {
    for (k, v) in &t.env {
        cmd.env(k, v);
    }
}

/// Put the old version back in place (no restart).
pub fn restore(t: &Trial) -> Result<(), String> {
    let prev = PathBuf::from(&t.prev);
    let dir = PathBuf::from(&t.install_dir);
    if !prev.is_dir() {
        return Err(format!("the backup {} is missing", prev.display()));
    }
    if cfg!(windows) {
        if let Some(h) = &t.health {
            kill(h.pid);
        }
        // The installer may still be closing; give the files a moment.
        let mut last = String::new();
        for _ in 0..10 {
            match copy_tree(&prev, &dir) {
                Ok(()) => {
                    set_windows_display_version(&t.from);
                    return Ok(());
                }
                Err(e) => last = e.to_string(),
            }
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
        return Err(format!("could not copy the old version back: {last}"));
    }
    let mut cmd = Command::new("sh");
    cmd.arg(prev.join("install.sh")).args(["--update", "--no-restart"]);
    with_env(&mut cmd, t);
    // install.sh finds the install folder through XDG_DATA_HOME.
    if let Some(data) = dir.parent() {
        cmd.env("XDG_DATA_HOME", data);
    }
    cmd.env("CITYLIVE_ROLLBACK", "1");
    let ok = cmd.stdin(Stdio::null()).status().map(|s| s.success()).unwrap_or(false);
    let ver = std::fs::read_to_string(dir.join("VERSION")).unwrap_or_default();
    if !ok || ver.trim() != t.from {
        return Err(format!("reinstalling {} failed (install folder says '{}')", t.from, ver.trim()));
    }
    Ok(())
}

fn set_windows_display_version(_v: &str) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let _ = Command::new("reg")
            .args([
                "add",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Citylive2",
                "/v",
                "DisplayVersion",
                "/d",
                _v,
                "/f",
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

fn kill(pid: u32) {
    if pid == 0 || pid == std::process::id() || !alive(pid) {
        return;
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let _ = Command::new("taskkill")
            .args(["/F", "/PID", &pid.to_string()])
            .creation_flags(CREATE_NO_WINDOW)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    #[cfg(not(windows))]
    {
        let _ = Command::new("kill").arg(pid.to_string()).stderr(Stdio::null()).status();
        for _ in 0..30 {
            if !alive(pid) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        let _ = Command::new("kill").args(["-KILL", &pid.to_string()]).stderr(Stdio::null()).status();
    }
}

/// Roll back: restore, mark the version bad, log, leave a notice, end the
/// trial. `Err` when another process is already doing it (or restoring
/// failed; then the trial stays for the other party to try).
pub fn rollback(dir: &Path, t: &Trial, reason: &str) -> Result<(), String> {
    let lock = dir.join("rollback.lock");
    let stale = std::fs::metadata(&lock)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|m| m.elapsed().ok())
        .map(|e| e.as_secs() > 600)
        .unwrap_or(false);
    if stale {
        let _ = std::fs::remove_file(&lock);
    }
    if std::fs::OpenOptions::new().write(true).create_new(true).open(&lock).is_err() {
        return Err("a rollback is already running".into());
    }
    // The other party may have finished between our check and the lock.
    if load(dir).map(|cur| cur.version != t.version).unwrap_or(true) {
        let _ = std::fs::remove_file(&lock);
        return Err("the trial is already over".into());
    }
    log(dir, &format!("rolling back {} -> {}: {reason}", t.version, t.from));
    let res = restore(t);
    match &res {
        Ok(()) => {
            let mut st = crate::state::load(dir);
            if !st.bad.contains(&t.version) {
                st.bad.push(t.version.clone());
            }
            st.staged = None;
            st.last_error = Some(format!("the update to {} was rolled back: {reason}", t.version));
            crate::state::save(dir, &st);
            let mut n = crate::news::load(dir);
            n.notice(
                "rollback",
                &format!(
                    "Version {} did not run properly on this computer ({reason}). Citylive 2 went back to {} and \
                     will not install {} again; the next release gets a fresh try.",
                    t.version, t.from, t.version
                ),
            );
            n.last_run = Some(t.from.clone());
            crate::news::save(dir, &n);
            clear(dir);
            log(dir, &format!("rolled back to {}; {} is marked bad on this machine", t.from, t.version));
        }
        Err(e) => log(dir, &format!("rollback failed: {e}")),
    }
    let _ = std::fs::remove_file(&lock);
    res
}

/// Start the old version again after the watchdog rolled back.
pub fn restart_old(t: &Trial) {
    if let Some(unit) = &t.unit {
        let mut cmd = Command::new("systemctl");
        cmd.args(["--user", "restart", unit]);
        with_env(&mut cmd, t);
        if cmd.status().map(|s| s.success()).unwrap_or(false) {
            return;
        }
    }
    if let Some(h) = &t.health {
        kill(h.pid);
    }
    if t.pid_follows {
        kill(t.pid);
    }
    let mut cmd = Command::new(&t.exe);
    cmd.args(&t.args).stdin(Stdio::null());
    with_env(&mut cmd, t);
    if let Err(e) = spawn_detached(&mut cmd) {
        eprintln!("update: could not start {} again: {e}", t.exe);
    }
}

/// Start a process that outlives this one (its own session on Linux, a
/// detached process on Windows).
pub fn spawn_detached(cmd: &mut Command) -> std::io::Result<std::process::Child> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    cmd.spawn()
}

/// What the new version learnt at its start.
#[derive(Debug, PartialEq, Eq)]
pub enum OnStart {
    /// No update on trial (or not this version's).
    Normal,
    /// This is the new version on trial; keep running.
    OnTrial,
    /// The new version was restarted while on trial; the old one is back in
    /// place and should be started instead.
    RolledBack(PathBuf),
}

/// Called at every start, before anything else.
pub fn on_start(dir: &Path) -> OnStart {
    let Some(mut t) = load(dir) else {
        // A backup left over from a confirmed update (Windows cannot delete
        // it while the watchdog runs from it).
        let prev = dir.join("prev");
        if prev.exists() {
            let _ = std::fs::remove_dir_all(prev);
        }
        return OnStart::Normal;
    };
    if t.version != crate::VERSION {
        return OnStart::Normal;
    }
    t.starts += 1;
    if t.starts > 1 {
        let reason = match &t.health {
            Some(h) => format!("it stopped {} s after starting and was restarted", now() - h.started),
            None => "it was restarted before it finished starting".into(),
        };
        let _ = save(dir, &t);
        if rollback(dir, &t, &reason).is_ok() {
            return OnStart::RolledBack(PathBuf::from(&t.exe));
        }
        return OnStart::OnTrial;
    }
    t.health = Some(Health { pid: std::process::id(), started: now() });
    let _ = save(dir, &t);
    log(dir, &format!("started {} on trial (from {}); kept after {OK_SECS} s without a crash", t.version, t.from));
    OnStart::OnTrial
}

/// The new version has run [`OK_SECS`]: keep it. Returns the version it
/// replaced when this call ended a trial.
pub fn confirm(dir: &Path) -> Option<String> {
    let t = load(dir)?;
    if t.version != crate::VERSION {
        return None;
    }
    clear(dir);
    let _ = std::fs::remove_dir_all(&t.prev);
    log(dir, &format!("update {} -> {} confirmed after {} s", t.from, t.version, now() - t.started));
    Some(t.from)
}

/// `--update-watch <dir>`: the watchdog (run from the backup of the old
/// version). Returns the exit code.
pub fn watch(dir: &Path) -> i32 {
    watch_with(dir, std::time::Duration::from_secs(1))
}

pub fn watch_with(dir: &Path, tick: std::time::Duration) -> i32 {
    let Some(first) = load(dir) else { return 0 };
    log(dir, &format!("watchdog: watching {} (from {})", first.version, first.from));
    loop {
        std::thread::sleep(tick);
        let Some(t) = load(dir) else {
            println!("update: watchdog: the trial is over");
            return 0;
        };
        if t.version != first.version {
            return 0;
        }
        let el = now() - t.started;
        let failure = match &t.health {
            None if t.pid_follows && !alive(t.pid) => Some("the new version exited before it started".to_string()),
            None if el > START_GRACE_SECS => Some(format!("the new version did not start within {START_GRACE_SECS} s")),
            Some(h) if !alive(h.pid) => Some(format!("the new version stopped {} s after starting", now() - h.started)),
            _ => None,
        };
        if let Some(reason) = failure {
            match rollback(dir, &t, &reason) {
                Ok(()) => {
                    restart_old(&t);
                    log(dir, &format!("watchdog: started {} again", t.from));
                    return 1;
                }
                Err(e) => {
                    println!("update: watchdog: {e}");
                    if load(dir).is_none() {
                        return 1;
                    }
                }
            }
        }
        if el > WATCH_MAX_SECS {
            log(dir, &format!("watchdog: {} is running; keeping it", t.version));
            let _ = confirm_as_watchdog(dir, &t);
            return 0;
        }
    }
}

/// The watchdog keeps a version that runs but never confirmed (e.g. its
/// clock jumped): end the trial without deleting the folder it runs from.
fn confirm_as_watchdog(dir: &Path, t: &Trial) -> Option<()> {
    let cur = load(dir)?;
    (cur.version == t.version).then(|| clear(dir))
}
