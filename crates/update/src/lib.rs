//! Citylive 2 auto-update (B97, D92/D93).
//!
//! * [`Updater::run`] asks GitHub Releases for the latest release (no token,
//!   ETag aware, at most one automatic check an hour, backing off on errors),
//!   and when it is newer downloads the file for this OS, verifies its SHA-256
//!   against the release's `SHA256SUMS`, and stages it.
//! * [`apply::apply_at_start`] runs at the next start of the program: Linux
//!   unpacks the tarball and runs its `install.sh --update`, Windows runs the
//!   staged installer silently (`/S /UPDATE`).
//!
//! Everything but the HTTPS transport is pure and tested with fixtures.

pub mod agent;
pub mod apply;
pub mod kind;
pub mod news;
pub mod notify;
pub mod release;
pub mod setup;
pub mod sha;
pub mod state;
pub mod transport;
pub mod trial;
pub mod version;

pub use release::{parse_release, parse_sums, Platform, Release};
pub use state::{State, Staged};
pub use transport::{Reply, Transport};
pub use version::Version;

use std::path::PathBuf;

/// The public repository's latest-release endpoint (D92: public, so no token).
pub const API_URL: &str = "https://api.github.com/repos/Deluxescout1/citylive-2/releases/latest";
/// The version of this build (one version for the whole product).
/// `CITYLIVE_VERSION` at build time overrides it (the B239 update proof builds
/// an "old" and a "new" version from one tree).
pub const VERSION: &str = match option_env!("CITYLIVE_VERSION") {
    Some(v) => v,
    None => env!("CARGO_PKG_VERSION"),
};

/// B239: set when the program should stop for an update (the presenters'
/// loops end, save the world, and `after_run` installs and restarts).
pub static RESTART: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The release endpoint: `CITYLIVE_UPDATE_API`, or the first line of
/// `<cache>/update/api-override` (a private test release server, B239), or
/// GitHub.
pub fn api_url() -> String {
    if let Ok(v) = std::env::var("CITYLIVE_UPDATE_API") {
        if !v.trim().is_empty() {
            return v.trim().to_string();
        }
    }
    if let Ok(t) = std::fs::read_to_string(state::default_dir().join("api-override")) {
        if let Some(l) = t.lines().next().map(str::trim).filter(|l| !l.is_empty()) {
            return l.to_string();
        }
    }
    API_URL.to_string()
}

/// B239 test knobs for the update proof: `CITYLIVE_UPDATE_<NAME>` (e.g.
/// `CITYLIVE_UPDATE_FIRST_SECS`), or a `<name>=<value>` line (e.g.
/// `first_secs=8`) after the URL in `<cache>/update/api-override` (Windows
/// programs started by the installer do not inherit a test shell's
/// environment).
pub fn test_knob(name: &str) -> Option<u64> {
    let env = format!("CITYLIVE_UPDATE_{}", name.to_ascii_uppercase());
    if let Some(v) = std::env::var(&env).ok().and_then(|v| v.trim().parse().ok()) {
        return Some(v);
    }
    let t = std::fs::read_to_string(state::default_dir().join("api-override")).ok()?;
    t.lines().skip(1).find_map(|l| {
        let (k, v) = l.split_once('=')?;
        (k.trim().eq_ignore_ascii_case(name)).then(|| v.trim().parse().ok()).flatten()
    })
}

/// The host of a configured test release server (redirects may stay on it).
pub fn test_host() -> Option<String> {
    let u = api_url();
    if u == API_URL {
        return None;
    }
    transport::host_of(&u)
}
/// Automatic checks are at least this far apart.
pub const MIN_INTERVAL_SECS: i64 = 3600;
/// The program re-checks this often while running.
pub const POLL_SECS: u64 = 6 * 3600;
/// "Check now" may not be pressed more often than this.
pub const FORCE_INTERVAL_SECS: i64 = 15;
const MAX_ASSET: u64 = 256 << 20;

/// What one pass did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Too soon since the last check.
    Throttled,
    /// This OS has no update files (not Windows or Linux x86_64).
    Unsupported,
    /// Running the newest release (or newer).
    UpToDate { latest: String },
    /// A newer release is downloaded, verified and installs at the next quiet moment.
    Staged { version: String },
    /// A newer release exists but this copy does not install it itself (a
    /// system package or a portable copy): `how` says what to do.
    Available { version: String, how: String },
    /// Something went wrong; tried again later.
    Failed(String),
}

impl Outcome {
    /// A line for the log and the settings window.
    pub fn describe(&self) -> String {
        match self {
            Outcome::Throttled => "checked recently".into(),
            Outcome::Unsupported => "updates are not available on this system".into(),
            Outcome::UpToDate { latest } => format!("up to date (latest release {latest})"),
            Outcome::Staged { version } => {
                format!("version {version} is downloaded and installs in a moment")
            }
            Outcome::Available { version, how } => format!("version {version} is available: {how}"),
            Outcome::Failed(e) => format!("update check failed: {e}"),
        }
    }
}

pub struct Updater<'a> {
    pub transport: &'a dyn Transport,
    pub dir: PathBuf,
    pub platform: Option<Platform>,
    pub current: Version,
    pub api_url: String,
    pub kind: kind::Kind,
    /// `/etc/os-release` ids, for the package-manager command.
    pub os: String,
}

/// [`MIN_INTERVAL_SECS`]; `CITYLIVE_UPDATE_MIN_SECS` shortens it for the
/// update proof (never below 5 s).
fn min_interval() -> i64 {
    test_knob("min_secs").map(|v| (v as i64).max(5)).unwrap_or(MIN_INTERVAL_SECS)
}

fn backoff(fails: u32) -> i64 {
    (900i64 << fails.min(5)).clamp(MIN_INTERVAL_SECS, 6 * 3600)
}

impl<'a> Updater<'a> {
    pub fn new(transport: &'a dyn Transport) -> Self {
        Self {
            transport,
            dir: state::default_dir(),
            platform: Platform::current(),
            current: Version::parse(VERSION).expect("workspace version is semver"),
            api_url: api_url(),
            kind: kind::detect(),
            os: kind::os_ids(),
        }
    }

    /// One check, and the download when something newer exists. `force` is the
    /// "Check now" button: it skips the hourly limit (not the 15 s one).
    pub fn run(&self, now: i64, force: bool) -> Outcome {
        let Some(platform) = self.platform else { return Outcome::Unsupported };
        let mut st = state::load(&self.dir);
        let due = if force { st.last_check + FORCE_INTERVAL_SECS } else { st.next_check };
        if now < due {
            return Outcome::Throttled;
        }
        let out = self.pass(platform, now, &mut st);
        match &out {
            Outcome::Failed(e) => {
                st.fails += 1;
                st.last_error = Some(e.clone());
                st.next_check = now + backoff(st.fails);
            }
            _ => {
                st.fails = 0;
                st.last_error = None;
                st.next_check = now + min_interval();
            }
        }
        st.last_check = now;
        state::save(&self.dir, &st);
        out
    }

    fn pass(&self, platform: Platform, _now: i64, st: &mut State) -> Outcome {
        // Only ask "has it changed?" when there is nothing left to do for the
        // release we already know: a 304 carries no asset list.
        let known = st.latest.as_deref().and_then(Version::parse);
        let settled = match (&known, &st.staged) {
            (Some(k), _) if *k <= self.current => true,
            (Some(k), Some(s)) => s.version == k.to_string() && self.staged_ok(s),
            _ => false,
        };
        let mut headers = vec![("Accept", "application/vnd.github+json")];
        let etag = st.etag.clone().filter(|_| settled);
        if let Some(e) = &etag {
            headers.push(("If-None-Match", e.as_str()));
        }
        let reply = match self.transport.get(&self.api_url, &headers, 4 << 20) {
            Ok(r) => r,
            Err(e) => return Outcome::Failed(e),
        };
        let release = match reply.status {
            304 => {
                let Some(k) = known else { return Outcome::Failed("304 without a known release".into()) };
                if k > self.current && st.staged.as_ref().map(|s| s.version != k.to_string()).unwrap_or(true) {
                    return Outcome::Failed("304 but nothing staged".into());
                }
                return self.after(&k, None, platform, st);
            }
            // No release published yet.
            404 => return Outcome::UpToDate { latest: self.current.to_string() },
            200 => match parse_release(&String::from_utf8_lossy(&reply.body)) {
                Some(r) => r,
                // A draft, a pre-release or an odd tag: nothing to offer.
                None => return Outcome::UpToDate { latest: self.current.to_string() },
            },
            s => return Outcome::Failed(format!("GitHub answered {s}")),
        };
        st.etag = reply.etag;
        st.latest = Some(release.version.to_string());
        st.notes = Some(release.notes.clone());
        let v = release.version.clone();
        self.after(&v, Some(&release), platform, st)
    }

    fn after(&self, latest: &Version, release: Option<&Release>, platform: Platform, st: &mut State) -> Outcome {
        let latest_s = latest.to_string();
        if *latest <= self.current || st.bad.contains(&latest_s) {
            return Outcome::UpToDate { latest: latest_s };
        }
        if !self.kind.self_updating() {
            // B239: never touch files a package manager (or the user) owns;
            // say what to do instead.
            let how = self.kind.how_to_update(&self.os);
            let mut n = news::load(&self.dir);
            n.notice("available", &format!("Version {latest_s} is available: {how}"));
            news::save(&self.dir, &n);
            return Outcome::Available { version: latest_s, how };
        }
        if let Some(s) = &st.staged {
            if s.version == latest_s && self.staged_ok(s) {
                return Outcome::Staged { version: latest_s };
            }
        }
        let Some(release) = release else { return Outcome::Failed("no release data to download from".into()) };
        match self.download(release, platform) {
            Ok(staged) => {
                self.clear_old(Some(&staged.path));
                st.staged = Some(staged);
                Outcome::Staged { version: latest_s }
            }
            Err(e) => Outcome::Failed(e),
        }
    }

    fn staged_ok(&self, s: &Staged) -> bool {
        sha::sha256_file(std::path::Path::new(&s.path)).map(|h| h == s.sha256).unwrap_or(false)
    }

    fn clear_old(&self, keep: Option<&str>) {
        let Ok(rd) = std::fs::read_dir(&self.dir) else { return };
        for e in rd.flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().to_string();
            let ours = name.starts_with("Citylive2-Setup-") || name.starts_with("citylive-2-");
            if ours && Some(p.to_string_lossy().as_ref()) != keep {
                let _ = std::fs::remove_file(&p);
            }
        }
    }

    fn download(&self, release: &Release, platform: Platform) -> Result<Staged, String> {
        let name = platform.asset_name(&release.version);
        let asset = release.asset(&name).ok_or_else(|| format!("release has no {name}"))?;
        let sums_asset = release.asset("SHA256SUMS").ok_or("release has no SHA256SUMS")?;
        let sums = transport::get_following(self.transport, &sums_asset.browser_download_url, &[], 1 << 20)?;
        if sums.status != 200 {
            return Err(format!("SHA256SUMS: HTTP {}", sums.status));
        }
        let sums = parse_sums(&String::from_utf8_lossy(&sums.body));
        let want = sums.get(&name).ok_or_else(|| format!("SHA256SUMS has no entry for {name}"))?.clone();
        let file = transport::get_following(self.transport, &asset.browser_download_url, &[], MAX_ASSET)?;
        if file.status != 200 {
            return Err(format!("{name}: HTTP {}", file.status));
        }
        let got = sha::sha256_hex(&file.body);
        if got != want {
            return Err(format!("{name}: checksum mismatch (got {got}, expected {want}); download discarded"));
        }
        std::fs::create_dir_all(&self.dir).map_err(|e| e.to_string())?;
        let path = self.dir.join(&name);
        let part = self.dir.join(format!("{name}.part"));
        std::fs::write(&part, &file.body).map_err(|e| e.to_string())?;
        std::fs::rename(&part, &path).map_err(|e| e.to_string())?;
        Ok(Staged { version: release.version.to_string(), path: path.to_string_lossy().to_string(), sha256: got })
    }
}

/// One check with the real HTTPS client (plain HTTP only for a private test
/// server) and the default folder.
#[cfg(feature = "net")]
pub fn run_default(force: bool) -> Outcome {
    let t = transport::AutoTransport::new();
    Updater::new(&t).run(locate::now_secs(), force)
}

/// B239: call first thing at every start (before the world loads). Handles a
/// trial in progress (rolling back if the new version is being restarted
/// after a crash), the post-update setup, and a staged update left from
/// before (installed now). The caller acts on the answer like after
/// [`after_run`].
pub fn startup(enabled: bool) -> apply::Applied {
    let dir = state::default_dir();
    // B323: an install that was started last time has taken (or this is even
    // newer): forget it and clean up before anything else looks at the state.
    apply::finish_pending(&dir);
    match trial::on_start(&dir) {
        trial::OnStart::RolledBack(exe) => {
            if cfg!(windows) {
                let mut cmd = std::process::Command::new(&exe);
                let _ = trial::spawn_detached(&mut cmd);
                return apply::Applied::Exit;
            }
            return apply::Applied::Relaunch(exe);
        }
        trial::OnStart::OnTrial | trial::OnStart::Normal => {}
    }
    setup::after_update(&dir, &kind::detect());
    apply::apply_at_start(enabled)
}

/// B239: after the presenter's loop ended (and saved the world): install the
/// staged update if the loop stopped for one.
pub fn after_run() -> apply::Applied {
    if !RESTART.load(std::sync::atomic::Ordering::SeqCst) {
        return apply::Applied::Nothing;
    }
    let dir = state::default_dir();
    let Some(cur) = Version::parse(VERSION) else { return apply::Applied::Nothing };
    match apply::pending(&dir, &cur) {
        Some(s) => apply::apply_now(&s, &dir),
        None => apply::Applied::Nothing,
    }
}

#[cfg(test)]
mod tests;

/// The "check for updates automatically" setting, read straight from the
/// settings file (`auto_update = false` turns it off; anything else is on),
/// for the presenters that do not load the full settings.
pub fn auto_update_setting() -> bool {
    let var = |k: &str| std::env::var(k).ok().filter(|v| !v.trim().is_empty());
    let path = match var("XDG_CONFIG_HOME") {
        Some(d) => PathBuf::from(d).join("citylive-iso/config.toml"),
        None => PathBuf::from(var("HOME").unwrap_or_default()).join(".config/citylive-iso/config.toml"),
    };
    let text = std::fs::read_to_string(path).unwrap_or_default();
    parse_auto_update(&text)
}

/// `auto_update = false` at the top level of a TOML text.
pub fn parse_auto_update(text: &str) -> bool {
    for line in text.lines() {
        let l = line.trim();
        if l.starts_with('[') {
            break; // past the top-level keys
        }
        if let Some(v) = l.strip_prefix("auto_update").map(str::trim_start).and_then(|r| r.strip_prefix('=')) {
            return v.split('#').next().unwrap_or("").trim() != "false";
        }
    }
    true
}
