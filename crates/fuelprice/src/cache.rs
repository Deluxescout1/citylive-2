//! The weekly cache: one JSON file holding the last sign we fetched, its
//! country and when we fetched it. Offline-safe by construction — the file is
//! only ever *read* by the path that draws the boards, and a missing, unreadable
//! or stale file is not an error: the bundled table answers instead.

use crate::Sign;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Refresh once a week: the sources are all weekly (the Canadian page is
/// daily), so a week is one fetch too often, not too seldom.
pub const REFRESH_SECS: i64 = 7 * 24 * 3600;

/// What is in the file.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Cached {
    pub sign: Sign,
    /// Unix seconds when this file was written.
    pub fetched_at: i64,
}

/// `$XDG_CACHE_HOME/citylive-iso/fuelprice.json`, `%LOCALAPPDATA%` on
/// Windows, else `~/.cache/citylive-iso/fuelprice.json` — the same folder the
/// location cache uses, so one cache directory covers the app.
pub fn cache_path() -> PathBuf {
    cache_dir().join("fuelprice.json")
}

fn cache_dir() -> PathBuf {
    let var = |k: &str| std::env::var(k).ok().filter(|v| !v.trim().is_empty());
    if let Some(d) = var("XDG_CACHE_HOME") {
        return PathBuf::from(d).join("citylive-iso");
    }
    #[cfg(target_os = "windows")]
    if let Some(d) = var("LOCALAPPDATA") {
        return PathBuf::from(d).join("citylive-iso");
    }
    if let Some(d) = var("HOME") {
        return PathBuf::from(d).join(".cache").join("citylive-iso");
    }
    std::env::temp_dir().join("citylive-iso")
}

/// The cached sign, if the file is there and readable.
pub fn load(path: &Path) -> Option<Sign> {
    load_meta(path).map(|c| c.sign)
}

/// The whole file, if it is there and readable.
pub fn load_meta(path: &Path) -> Option<Cached> {
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

/// Write the cache. The folder is created if needed; a failure is not fatal,
/// it only means the next run fetches again.
pub fn save(path: &Path, sign: &Sign, now: i64) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("cache dir: {e}"))?;
    }
    let text = serde_json::to_string_pretty(&Cached { sign: sign.clone(), fetched_at: now })
        .map_err(|e| format!("cache encode: {e}"))?;
    std::fs::write(path, text).map_err(|e| format!("cache write: {e}"))
}

/// Is the weekly refresh due for this place? Yes when there is no cache, when
/// the cache holds a different country's figure, or when it is a week old.
pub fn due(now: i64, path: &Path, country: &str) -> bool {
    match load_meta(path) {
        None => true,
        Some(c) => c.sign.country != country || now - c.fetched_at > REFRESH_SECS,
    }
}
