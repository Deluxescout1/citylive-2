//! B239: "sets itself back up". The first start of a new version:
//!
//! * **config and saves:** nothing to rewrite — the settings file loads with
//!   defaults for keys it does not have yet, and saves carry their own
//!   version and are migrated when loaded (the tests in `present` cover an
//!   old settings file);
//! * **Linux per-user:** `install.sh --update` (run by the updater) rewrites
//!   the systemd unit, rebuilds the Plasma module if its source changed and
//!   reinstalls the GNOME extension; what it could not do by itself it writes
//!   to `<install>/update-notices`, which is picked up here and shown;
//! * **Windows:** the installer (`/UPDATE`) keeps the start-with-Windows
//!   choice; here the Run value is pointed at this program again in case the
//!   folder moved;
//! * **what's new:** queued once the update is confirmed (at once when it was
//!   not on trial).

use std::path::Path;

use crate::kind::Kind;
use crate::news::{self, News, WhatsNew};
use crate::version::Version;

/// Run the post-update steps if this version did not run here before.
pub fn after_update(dir: &Path, kind: &Kind) {
    let mut n = news::load(dir);
    let last = n.last_run.clone();
    if last.as_deref() == Some(crate::VERSION) {
        pick_up_install_notices(&mut n, dir);
        return;
    }
    let st = crate::state::load(dir);
    // A program updated by a version without B239 has no `last_run`; the
    // updater's state still says which release it fetched.
    let from = last.clone().or_else(|| {
        (st.latest.as_deref() == Some(crate::VERSION) && st.last_check > 0).then(|| "an earlier version".to_string())
    });
    n.last_run = Some(crate::VERSION.to_string());
    let newer = match &from {
        Some(f) => Version::parse(f).map(|v| Version::parse(crate::VERSION).map(|c| v < c).unwrap_or(false)).unwrap_or(true),
        None => false,
    };
    if newer {
        let from = from.unwrap_or_default();
        crate::trial::log(dir, &format!("post-update setup: {from} -> {} ({kind:?})", crate::VERSION));
        n.clear("available");
        n.clear("rollback");
        repair_windows_autostart();
        let on_trial = crate::trial::load(dir).map(|t| t.version == crate::VERSION).unwrap_or(false);
        if !on_trial {
            queue_whats_new(&mut n, dir);
        }
    }
    pick_up_install_notices(&mut n, dir);
    news::save(dir, &n);
}

/// Queue the what's-new note for this version from the release notes the
/// updater saved.
pub fn queue_whats_new(n: &mut News, dir: &Path) {
    let st = crate::state::load(dir);
    let notes = if st.latest.as_deref() == Some(crate::VERSION) { st.notes.unwrap_or_default() } else { String::new() };
    n.whats_new = Some(WhatsNew {
        version: crate::VERSION.to_string(),
        highlights: news::highlights(&notes, 5),
        shown: false,
    });
}

/// Lines `install.sh --update` left in `<install>/update-notices`.
fn pick_up_install_notices(n: &mut News, dir: &Path) {
    #[cfg(not(windows))]
    {
        let f = crate::apply::install_root().join("update-notices");
        if let Ok(text) = std::fs::read_to_string(&f) {
            for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
                let (key, msg) = line.split_once('\t').unwrap_or(("setup", line));
                n.notice(&format!("setup-{key}"), msg);
                crate::trial::log(dir, &format!("setup notice: {msg}"));
            }
            let _ = std::fs::remove_file(&f);
        }
    }
    let _ = (n, dir);
}

fn repair_windows_autostart() {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use std::process::{Command, Stdio};
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
        let Ok(exe) = std::env::current_exe() else { return };
        let want = format!("\"{}\"", exe.display());
        let out = Command::new("reg")
            .args(["query", KEY, "/v", "Citylive 2"])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        let Ok(out) = out else { return };
        if !out.status.success() {
            return; // start with Windows is off: leave it off
        }
        if !String::from_utf8_lossy(&out.stdout).contains(&want) {
            let _ = Command::new("reg")
                .args(["add", KEY, "/v", "Citylive 2", "/d", &want, "/f"])
                .creation_flags(CREATE_NO_WINDOW)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            println!("update: start with Windows now points at {want}");
        }
    }
}
