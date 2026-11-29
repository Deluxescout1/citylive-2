//! B239: what the user is told about updates, in `<cache>/update/news.json`
//! (its own file, so the background check never overwrites it):
//!
//! * **What's new:** after an update has proven itself (two minutes without a
//!   crash), the release's changelog highlights are shown once (a desktop
//!   notification or tray balloon) and stay on the settings page until
//!   dismissed.
//! * **Notices:** things the update could not do by itself ("the Plasma
//!   module needs cmake to rebuild", "log out and in to load the new GNOME
//!   extension"), a package-manager upgrade hint, a rollback.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WhatsNew {
    pub version: String,
    pub highlights: Vec<String>,
    /// The one-time notification went out.
    pub shown: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Notice {
    /// Notices with the same key replace each other (e.g. `available`).
    pub key: String,
    pub text: String,
    pub shown: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct News {
    /// The version that ran last on this machine (post-update setup runs when
    /// it changes).
    pub last_run: Option<String>,
    pub whats_new: Option<WhatsNew>,
    pub notices: Vec<Notice>,
}

fn file(dir: &Path) -> PathBuf {
    dir.join("news.json")
}

pub fn load(dir: &Path) -> News {
    std::fs::read_to_string(file(dir)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

pub fn save(dir: &Path, n: &News) {
    let _ = std::fs::create_dir_all(dir);
    let tmp = dir.join("news.json.tmp");
    if let Ok(text) = serde_json::to_string_pretty(n) {
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(&tmp, file(dir));
        }
    }
}

impl News {
    /// Add or replace the notice with this key (an unchanged text keeps its
    /// `shown` mark, so it is not announced twice).
    pub fn notice(&mut self, key: &str, text: &str) {
        if let Some(n) = self.notices.iter_mut().find(|n| n.key == key) {
            if n.text != text {
                n.text = text.to_string();
                n.shown = false;
            }
            return;
        }
        self.notices.push(Notice { key: key.into(), text: text.into(), shown: false });
    }

    pub fn clear(&mut self, key: &str) {
        self.notices.retain(|n| n.key != key);
    }
}

/// The highlights of a release body (GitHub release notes, Markdown): the
/// bullet points, at most `max`, without Markdown decoration. A body without
/// bullets gives its first non-heading lines.
pub fn highlights(body: &str, max: usize) -> Vec<String> {
    let clean = |s: &str| s.replace("**", "").replace('`', "").trim().to_string();
    let bullets: Vec<String> = body
        .lines()
        .map(str::trim)
        .filter_map(|l| l.strip_prefix("- ").or_else(|| l.strip_prefix("* ")))
        .map(clean)
        .filter(|l| !l.is_empty())
        .take(max)
        .collect();
    if !bullets.is_empty() {
        return bullets;
    }
    body.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(clean)
        .take(max.min(3))
        .collect()
}

/// One notification's text for a what's-new note.
pub fn whats_new_text(w: &WhatsNew) -> (String, String) {
    let title = format!("Citylive 2 updated to {}", w.version);
    let body = if w.highlights.is_empty() {
        "See the settings page for details.".to_string()
    } else {
        w.highlights.iter().map(|h| format!("• {h}")).collect::<Vec<_>>().join("\n")
    };
    (title, body)
}
