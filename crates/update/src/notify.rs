//! B239: one-line desktop notifications (what's new, notices). Linux: the
//! freedesktop notification service through `notify-send` or `gdbus`; Windows:
//! a tray balloon, queued here and shown by the tray owner.

use std::sync::Mutex;

static BALLOONS: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

/// Show a notification (never blocks the caller).
pub fn desktop(title: &str, body: &str) {
    println!("update: notify: {title}: {}", body.replace('\n', " / "));
    if cfg!(windows) {
        if let Ok(mut q) = BALLOONS.lock() {
            q.push((title.to_string(), body.to_string()));
        }
        return;
    }
    let (title, body) = (title.to_string(), body.to_string());
    std::thread::spawn(move || {
        use std::process::{Command, Stdio};
        let sent = Command::new("notify-send")
            .args(["--app-name=Citylive 2", "--icon=preferences-desktop-wallpaper", &title, &body])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if !sent {
            let q = |s: &str| format!("'{}'", s.replace('\\', "\\\\").replace('\'', "\\'"));
            let _ = Command::new("gdbus")
                .args([
                    "call",
                    "--session",
                    "--dest",
                    "org.freedesktop.Notifications",
                    "--object-path",
                    "/org/freedesktop/Notifications",
                    "--method",
                    "org.freedesktop.Notifications.Notify",
                    "Citylive 2",
                    "0",
                    "preferences-desktop-wallpaper",
                    &q(&title),
                    &q(&body),
                    "[]",
                    "{}",
                    "10000",
                ])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
    });
}

/// The next queued tray balloon (Windows tray owner).
pub fn take_balloon() -> Option<(String, String)> {
    BALLOONS.lock().ok().and_then(|mut q| if q.is_empty() { None } else { Some(q.remove(0)) })
}
