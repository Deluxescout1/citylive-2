//! No network: a fixture transport answers from a table and records requests.

use super::*;
use std::cell::RefCell;
use std::collections::HashMap;

type Calls = RefCell<Vec<(String, Vec<(String, String)>)>>;

struct Fixture {
    routes: HashMap<String, Vec<Reply>>,
    calls: Calls,
}

impl Fixture {
    fn new() -> Self {
        Fixture { routes: HashMap::new(), calls: RefCell::new(Vec::new()) }
    }
    fn route(mut self, url: &str, status: u16, body: &[u8]) -> Self {
        self.routes
            .entry(url.to_string())
            .or_default()
            .push(Reply { status, etag: None, location: None, body: body.to_vec() });
        self
    }
    fn route_etag(mut self, url: &str, status: u16, body: &[u8], etag: &str) -> Self {
        self.routes.entry(url.to_string()).or_default().push(Reply {
            status,
            etag: Some(etag.into()),
            location: None,
            body: body.to_vec(),
        });
        self
    }
    fn redirect(mut self, url: &str, to: &str) -> Self {
        self.routes.entry(url.to_string()).or_default().push(Reply {
            status: 302,
            etag: None,
            location: Some(to.into()),
            body: vec![],
        });
        self
    }
    fn urls(&self) -> Vec<String> {
        self.calls.borrow().iter().map(|c| c.0.clone()).collect()
    }
    fn header_sent(&self, i: usize, name: &str) -> Option<String> {
        self.calls.borrow()[i].1.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone())
    }
}

impl Transport for Fixture {
    fn get(&self, url: &str, headers: &[(&str, &str)], _max: u64) -> Result<Reply, String> {
        self.calls
            .borrow_mut()
            .push((url.to_string(), headers.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()));
        // The last answer registered for a URL repeats; earlier ones are used once.
        let list = self.routes.get(url).ok_or_else(|| format!("no route for {url}"))?;
        let n = self.calls.borrow().iter().filter(|c| c.0 == url).count();
        let r = &list[(n - 1).min(list.len() - 1)];
        Ok(Reply { status: r.status, etag: r.etag.clone(), location: r.location.clone(), body: r.body.clone() })
    }
}

const PAYLOAD: &[u8] = b"pretend installer bytes";

fn tmpdir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("citylive-update-{tag}-{}-{}", std::process::id(), locate::now_secs()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn release_json(tag: &str, plat: Platform, extra: &str) -> String {
    let v = Version::parse(tag).unwrap();
    let name = plat.asset_name(&v);
    format!(
        r#"{{"tag_name":"{tag}","draft":false,"prerelease":false,"body":"Fixes things.",{extra}
        "assets":[
          {{"name":"{name}","browser_download_url":"https://github.com/Deluxescout1/citylive-2/releases/download/{tag}/{name}","size":23}},
          {{"name":"SHA256SUMS","browser_download_url":"https://github.com/Deluxescout1/citylive-2/releases/download/{tag}/SHA256SUMS","size":100}}
        ]}}"#
    )
}

fn sums(plat: Platform, tag: &str, hash: &str) -> String {
    let v = Version::parse(tag).unwrap();
    format!("{hash}  {}\n{}  other-file.zip\n", plat.asset_name(&v), "0".repeat(64))
}

/// A fixture holding a release `tag` for `plat` with a correct (or wrong) checksum.
fn world_with(plat: Platform, tag: &str, good: bool) -> Fixture {
    let name = plat.asset_name(&Version::parse(tag).unwrap());
    let base = format!("https://github.com/Deluxescout1/citylive-2/releases/download/{tag}");
    let hash = if good { sha::sha256_hex(PAYLOAD) } else { "f".repeat(64) };
    Fixture::new()
        .route_etag(API_URL, 200, release_json(tag, plat, "").as_bytes(), "\"etag-1\"")
        .route(&format!("{base}/SHA256SUMS"), 200, sums(plat, tag, &hash).as_bytes())
        // Downloads redirect to a storage host, like the real thing.
        .redirect(&format!("{base}/{name}"), "https://objects.githubusercontent.com/blob/abc")
        .route("https://objects.githubusercontent.com/blob/abc", 200, PAYLOAD)
}

fn updater<'a>(t: &'a dyn Transport, dir: &Path, plat: Platform, current: &str) -> Updater<'a> {
    Updater {
        transport: t,
        dir: dir.to_path_buf(),
        platform: Some(plat),
        current: Version::parse(current).unwrap(),
        api_url: API_URL.to_string(),
        kind: kind::Kind::SelfUpdating,
        os: String::new(),
    }
}

use std::path::Path;

#[test]
fn versions_parse_and_order() {
    let v = |s: &str| Version::parse(s).unwrap();
    assert_eq!(v("v0.2.0").to_string(), "0.2.0");
    assert!(v("0.2.1") > v("0.2.0"));
    assert!(v("0.10.0") > v("0.9.9"));
    assert!(v("1.0.0") > v("0.99.99"));
    assert!(v("1.0.0-rc.1") < v("1.0.0"));
    assert!(v("1.0.0-rc.2") > v("1.0.0-rc.1"));
    assert!(v("1.0.0+build5") == v("1.0.0"));
    for bad in ["", "1", "1.2", "1.2.3.4", "x.y.z", "1.2.3-", "latest"] {
        assert!(Version::parse(bad).is_none(), "{bad}");
    }
    assert!(Version::parse(VERSION).is_some(), "the workspace version is semver");
}

#[test]
fn release_json_and_sums() {
    let r = parse_release(&release_json("v0.3.0", Platform::LinuxX64, "")).unwrap();
    assert_eq!(r.version.to_string(), "0.3.0");
    assert_eq!(r.assets.len(), 2);
    assert!(r.asset("SHA256SUMS").is_some());
    let draft = release_json("v0.3.0", Platform::LinuxX64, "").replace("\"draft\":false", "\"draft\":true");
    assert!(parse_release(&draft).is_none());
    let pre = release_json("v0.3.0", Platform::LinuxX64, "").replace("\"prerelease\":false", "\"prerelease\":true");
    assert!(parse_release(&pre).is_none());
    assert!(parse_release(&release_json("v0.3.0-rc.1", Platform::LinuxX64, "")).is_none());
    assert!(parse_release("not json").is_none());
    assert!(parse_release(r#"{"tag_name":"nightly"}"#).is_none());

    let m = parse_sums(&format!("{}  a.exe\n{} *b.tar.gz\nbogus line\nabc  short\n", "A".repeat(64), "b".repeat(64)));
    assert_eq!(m.len(), 2);
    assert_eq!(m["a.exe"], "a".repeat(64), "hex is lower-cased");
    assert_eq!(m["b.tar.gz"], "b".repeat(64));
}

#[test]
fn asset_names_match_the_packaging() {
    let v = Version::parse("0.2.0").unwrap();
    assert_eq!(Platform::WindowsX64.asset_name(&v), "Citylive2-Setup-0.2.0.exe");
    assert_eq!(Platform::LinuxX64.asset_name(&v), "citylive-2-0.2.0-linux-x86_64.tar.gz");
}

#[test]
fn sha256_known_vectors() {
    assert_eq!(sha::sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    assert_eq!(sha::sha256_hex(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
    let d = tmpdir("sha");
    let f = d.join("x");
    std::fs::write(&f, b"abc").unwrap();
    assert_eq!(sha::sha256_file(&f).unwrap(), sha::sha256_hex(b"abc"));
}

#[test]
fn a_newer_release_is_downloaded_verified_and_staged() {
    for plat in [Platform::WindowsX64, Platform::LinuxX64] {
        let d = tmpdir("stage");
        let t = world_with(plat, "v0.3.0", true);
        let out = updater(&t, &d, plat, "0.2.0").run(10_000, false);
        assert_eq!(out, Outcome::Staged { version: "0.3.0".into() });
        let st = state::load(&d);
        let staged = st.staged.expect("staged");
        assert_eq!(std::fs::read(&staged.path).unwrap(), PAYLOAD);
        assert_eq!(staged.sha256, sha::sha256_hex(PAYLOAD));
        assert_eq!(st.latest.as_deref(), Some("0.3.0"));
        assert_eq!(st.etag.as_deref(), Some("\"etag-1\""));
        assert!(!d.join(format!("{}.part", plat.asset_name(&Version::parse("0.3.0").unwrap()))).exists());
        // The API asked for the GitHub JSON and sent no token.
        assert_eq!(t.header_sent(0, "Accept").as_deref(), Some("application/vnd.github+json"));
        assert!(t.calls.borrow()[0].1.iter().all(|(k, _)| !k.eq_ignore_ascii_case("authorization")));
        // And the installer is what pending() hands the next start.
        let p = apply::pending(&d, &Version::parse("0.2.0").unwrap()).expect("pending");
        assert_eq!(p.version, "0.3.0");
        assert!(apply::pending(&d, &Version::parse("0.3.0").unwrap()).is_none(), "already running it");
    }
}

#[test]
fn a_wrong_checksum_is_refused_and_nothing_is_staged() {
    let d = tmpdir("badsum");
    let plat = Platform::LinuxX64;
    let t = world_with(plat, "v0.3.0", false);
    let out = updater(&t, &d, plat, "0.2.0").run(10_000, false);
    assert!(matches!(&out, Outcome::Failed(e) if e.contains("checksum mismatch")), "{out:?}");
    let st = state::load(&d);
    assert!(st.staged.is_none());
    assert_eq!(st.fails, 1);
    let leftovers: Vec<_> = std::fs::read_dir(&d)
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("citylive-2-"))
        .collect();
    assert!(leftovers.is_empty(), "no unverified file stays on disk");
}

#[test]
fn a_missing_sums_file_or_asset_fails() {
    let d = tmpdir("nosums");
    let plat = Platform::LinuxX64;
    let json = release_json("v0.3.0", plat, "").replace("SHA256SUMS", "SOMETHING-ELSE");
    let t = Fixture::new().route(API_URL, 200, json.as_bytes());
    let out = updater(&t, &d, plat, "0.2.0").run(10_000, false);
    assert!(matches!(&out, Outcome::Failed(e) if e.contains("SHA256SUMS")), "{out:?}");

    let d = tmpdir("noasset");
    let json = release_json("v0.3.0", Platform::WindowsX64, "");
    let t = Fixture::new().route(API_URL, 200, json.as_bytes());
    let out = updater(&t, &d, plat, "0.2.0").run(10_000, false);
    assert!(matches!(&out, Outcome::Failed(e) if e.contains("no citylive-2-0.3.0")), "{out:?}");
}

#[test]
fn same_or_older_release_does_nothing() {
    let plat = Platform::WindowsX64;
    for current in ["0.3.0", "0.4.0"] {
        let d = tmpdir("same");
        let t = world_with(plat, "v0.3.0", true);
        let out = updater(&t, &d, plat, current).run(10_000, false);
        assert_eq!(out, Outcome::UpToDate { latest: "0.3.0".into() });
        assert_eq!(t.urls(), vec![API_URL.to_string()], "no download for an old release");
        assert!(state::load(&d).staged.is_none());
    }
}

#[test]
fn checks_are_at_most_hourly_and_the_etag_is_honoured() {
    let plat = Platform::LinuxX64;
    let d = tmpdir("etag");
    let t = Fixture::new()
        .route_etag(API_URL, 200, release_json("v0.2.0", plat, "").as_bytes(), "\"e1\"")
        .route(API_URL, 304, b"");
    let u = updater(&t, &d, plat, "0.2.0");
    assert_eq!(u.run(1_000, false), Outcome::UpToDate { latest: "0.2.0".into() });
    assert_eq!(u.run(1_000 + 3_599, false), Outcome::Throttled, "less than an hour");
    assert_eq!(t.urls().len(), 1);
    // After the hour: conditional request, 304 answer, still up to date.
    assert_eq!(u.run(1_000 + 3_600, false), Outcome::UpToDate { latest: "0.2.0".into() });
    assert_eq!(t.header_sent(1, "If-None-Match").as_deref(), Some("\"e1\""));
    // "Check now" skips the hour but not the 15 s guard.
    assert_eq!(u.run(1_000 + 3_600 + 5, true), Outcome::Throttled);
    assert_eq!(u.run(1_000 + 3_600 + 20, true), Outcome::UpToDate { latest: "0.2.0".into() });
}

#[test]
fn a_304_never_hides_an_update_that_was_not_downloaded() {
    // The release is newer, the first download failed: the next check must
    // not send the ETag (a 304 has no asset list) and must retry the download.
    let plat = Platform::LinuxX64;
    let d = tmpdir("retry");
    let bad = world_with(plat, "v0.3.0", false);
    let out = updater(&bad, &d, plat, "0.2.0").run(1_000, false);
    assert!(matches!(out, Outcome::Failed(_)));
    let good = world_with(plat, "v0.3.0", true);
    let out = updater(&good, &d, plat, "0.2.0").run(1_000 + 6 * 3_600, false);
    assert_eq!(out, Outcome::Staged { version: "0.3.0".into() });
    assert!(good.header_sent(0, "If-None-Match").is_none());
}

#[test]
fn a_staged_update_is_not_downloaded_twice() {
    let plat = Platform::LinuxX64;
    let d = tmpdir("twice");
    let t = world_with(plat, "v0.3.0", true);
    let u = updater(&t, &d, plat, "0.2.0");
    assert_eq!(u.run(1_000, false), Outcome::Staged { version: "0.3.0".into() });
    let n = t.urls().len();
    assert_eq!(u.run(1_000 + 3_600, false), Outcome::Staged { version: "0.3.0".into() });
    assert_eq!(t.urls().len(), n + 1, "only the API call is repeated");
}

#[test]
fn errors_back_off() {
    let plat = Platform::LinuxX64;
    let d = tmpdir("backoff");
    let t = Fixture::new().route(API_URL, 500, b"oops");
    let u = updater(&t, &d, plat, "0.2.0");
    assert!(matches!(u.run(1_000, false), Outcome::Failed(_)));
    let s1 = state::load(&d);
    assert_eq!(s1.fails, 1);
    assert!(s1.next_check - 1_000 >= MIN_INTERVAL_SECS);
    assert_eq!(u.run(1_000 + 60, false), Outcome::Throttled);
    assert!(matches!(u.run(s1.next_check, false), Outcome::Failed(_)));
    let s2 = state::load(&d);
    assert_eq!(s2.fails, 2);
    assert!(s2.next_check - s1.next_check >= s1.next_check - 1_000, "no faster than before");
    assert!(s2.last_error.unwrap().contains("500"));
    // The limit: never longer than six hours.
    assert_eq!(backoff(40), 6 * 3600);
    // A network failure counts too.
    let d = tmpdir("backoff2");
    let t = Fixture::new();
    assert!(matches!(updater(&t, &d, plat, "0.2.0").run(1_000, false), Outcome::Failed(_)));
}

#[test]
fn no_release_yet_is_quiet() {
    let d = tmpdir("404");
    let t = Fixture::new().route(API_URL, 404, b"{}");
    let out = updater(&t, &d, Platform::LinuxX64, "0.2.0").run(1_000, false);
    assert_eq!(out, Outcome::UpToDate { latest: "0.2.0".into() });
    assert_eq!(state::load(&d).fails, 0);
}

#[test]
fn unsupported_systems_get_no_updates() {
    let d = tmpdir("unsupported");
    let t = Fixture::new();
    let mut u = updater(&t, &d, Platform::LinuxX64, "0.2.0");
    u.platform = None;
    assert_eq!(u.run(1_000, false), Outcome::Unsupported);
    assert!(t.urls().is_empty());
}

#[test]
fn redirects_stay_on_github() {
    assert!(transport::redirect_allowed("https://objects.githubusercontent.com/x"));
    assert!(transport::redirect_allowed("https://github.com/a/b"));
    assert!(transport::redirect_allowed("https://api.github.com/x"));
    assert!(!transport::redirect_allowed("http://github.com/x"), "https only");
    assert!(!transport::redirect_allowed("https://github.com.evil.example/x"));
    assert!(!transport::redirect_allowed("https://evilgithub.com/x"));
    assert!(!transport::redirect_allowed("https://example.com/x"));

    let t = Fixture::new().redirect("https://github.com/a", "https://example.com/payload");
    assert!(transport::get_following(&t, "https://github.com/a", &[], 10).is_err());
    let loops = Fixture::new().redirect("https://github.com/a", "https://github.com/a");
    assert!(transport::get_following(&loops, "https://github.com/a", &[], 10).unwrap_err().contains("too many"));
}

#[test]
fn a_tried_version_is_not_tried_again() {
    let plat = Platform::LinuxX64;
    let d = tmpdir("bad");
    let t = world_with(plat, "v0.3.0", true);
    let u = updater(&t, &d, plat, "0.2.0");
    assert_eq!(u.run(1_000, false), Outcome::Staged { version: "0.3.0".into() });
    let cur = Version::parse("0.2.0").unwrap();
    assert!(apply::pending(&d, &cur).is_some());
    apply::mark_tried(&d, "0.3.0");
    assert!(apply::pending(&d, &cur).is_none(), "not retried after a failed attempt");
    // And the checker does not download it again either.
    let t2 = world_with(plat, "v0.3.0", true);
    let out = updater(&t2, &d, plat, "0.2.0").run(1_000 + 7_200, false);
    assert_eq!(out, Outcome::UpToDate { latest: "0.3.0".into() });
    assert!(!t2.urls().iter().any(|u| u.contains("objects.")), "no download");
}

#[test]
fn a_corrupted_staged_file_is_not_applied() {
    let plat = Platform::WindowsX64;
    let d = tmpdir("corrupt");
    let t = world_with(plat, "v0.3.0", true);
    assert!(matches!(updater(&t, &d, plat, "0.2.0").run(1_000, false), Outcome::Staged { .. }));
    let staged = state::load(&d).staged.unwrap();
    std::fs::write(&staged.path, b"tampered").unwrap();
    assert!(apply::pending(&d, &Version::parse("0.2.0").unwrap()).is_none());
}

#[test]
fn a_development_build_does_not_update_itself() {
    // The test binary lives in a target directory, not an install.
    assert!(!apply::is_installed_copy());
    assert_eq!(kind::detect(), kind::Kind::Dev);
    assert_eq!(apply::apply_at_start(true), apply::Applied::Nothing);
}

// ------------------------------------------------------------------ B323

#[test]
fn a_windows_install_is_retried_once_and_then_given_up() {
    use apply::{again, Again, MAX_INSTALL_ATTEMPTS};
    let cur = Version::parse("0.4.1").unwrap();
    assert_eq!(again(0, "0.5.0", &cur), Again::Install, "the first start installs");
    assert_eq!(again(1, "0.5.0", &cur), Again::Install, "still the old version: one retry");
    assert_eq!(again(2, "0.5.0", &cur), Again::GiveUp, "never a third try");
    assert_eq!(again(MAX_INSTALL_ATTEMPTS, "0.5.0", &cur), Again::GiveUp);
    // The install took: this program is the new version.
    assert_eq!(again(1, "0.4.1", &cur), Again::Done);
    assert_eq!(again(2, "0.4.1", &cur), Again::Done, "even after two attempts");
    // ...or a newer one (an update from elsewhere, or a later trial).
    assert_eq!(again(0, "0.4.0", &cur), Again::Done, "an older target is not installed");
    assert_eq!(again(0, "0.4.2", &Version::parse("0.4.2").unwrap()), Again::Done);
    // Garbage in the record ends it instead of looping.
    assert_eq!(again(0, "not-a-version", &cur), Again::GiveUp);
}

#[test]
fn an_install_that_did_not_take_is_retried_even_after_a_rollback() {
    let plat = Platform::WindowsX64;
    let d = tmpdir("retrybad");
    let t = world_with(plat, "v0.3.0", true);
    assert!(matches!(updater(&t, &d, plat, "0.2.0").run(1_000, false), Outcome::Staged { .. }));
    let cur = Version::parse("0.2.0").unwrap();
    let staged = apply::pending(&d, &cur).unwrap();

    // The installer was started once. The watchdog's rollback then put the
    // version in `bad` and dropped the staged entry, as it always did.
    let mut st = state::load(&d);
    st.retry = Some(state::Retry {
        version: staged.version.clone(),
        path: staged.path.clone(),
        sha256: staged.sha256.clone(),
        attempts: 1,
    });
    st.bad.push(staged.version.clone());
    st.staged = None;
    state::save(&d, &st);

    // The record alone is enough for the one retry...
    assert_eq!(apply::pending(&d, &cur).map(|s| s.version), Some(staged.version.clone()));
    // ...and not for a third attempt.
    let mut st = state::load(&d);
    st.retry.as_mut().unwrap().attempts = apply::MAX_INSTALL_ATTEMPTS;
    state::save(&d, &st);
    assert!(apply::pending(&d, &cur).is_none());

    // A missing installer file is nothing to retry with.
    let mut st = state::load(&d);
    st.retry.as_mut().unwrap().attempts = 1;
    state::save(&d, &st);
    std::fs::remove_file(&staged.path).unwrap();
    assert!(apply::pending(&d, &cur).is_none());
}

#[test]
fn a_finished_install_is_forgotten_and_its_files_go() {
    let d = tmpdir("finished");
    let staged = d.join("Citylive2-Setup-9.9.9.exe");
    std::fs::write(&staged, PAYLOAD).unwrap();
    let path = staged.to_string_lossy().to_string();
    let mut st = State::default();
    st.staged = Some(Staged { version: "9.9.9".into(), path: path.clone(), sha256: "0".repeat(64) });
    st.retry = Some(state::Retry { version: "9.9.9".into(), path: path.clone(), sha256: "0".repeat(64), attempts: 1 });
    state::save(&d, &st);

    // Still the old version: the record and the installer stay (this is what
    // makes the retry possible).
    apply::finish_pending(&d);
    assert!(state::load(&d).retry.is_some());
    assert!(staged.exists());

    // This program is the version the install was for: it took.
    let mut st = state::load(&d);
    st.retry.as_mut().unwrap().version = VERSION.to_string();
    state::save(&d, &st);
    apply::finish_pending(&d);
    let after = state::load(&d);
    assert!(after.retry.is_none(), "the record goes");
    assert!(after.staged.is_none(), "so does the staged entry");
    assert!(!staged.exists(), "and the installer file");
}

// ------------------------------------------------------------------ B323 r2

#[test]
fn a_failed_delete_is_retried_on_a_few_starts() {
    use apply::{Clean, CLEAN_STARTS, clean_after};
    assert_eq!(clean_after(CLEAN_STARTS, false), Clean::Done, "nothing left: done");
    assert_eq!(clean_after(CLEAN_STARTS, true), Clean::Again(CLEAN_STARTS - 1), "one start used");
    assert_eq!(clean_after(1, true), Clean::Again(0));
    assert_eq!(clean_after(0, true), Clean::Again(0), "never below zero: still one try a start");
}

#[test]
fn the_moved_aside_programs_go_on_a_later_start() {
    use std::os::unix::fs::PermissionsExt;
    let d = tmpdir("asides");
    std::fs::write(d.join("citylive.exe"), b"the new program").unwrap();
    for n in apply::ASIDES {
        std::fs::write(d.join(n), b"the old program").unwrap();
    }
    let mode = std::fs::metadata(&d).unwrap().permissions().mode();
    let mut st = State::default();
    st.clean_left = apply::CLEAN_STARTS;

    // The old program is still closing: nothing can be deleted yet.
    std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o555)).unwrap();
    if std::fs::write(d.join("probe"), b"x").is_ok() {
        // running as root: a delete is not stopped by permissions
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(mode)).unwrap();
        return;
    }
    assert_eq!(apply::sweep(&d, &d, &mut st), apply::Clean::Again(apply::CLEAN_STARTS - 1), "one start used");
    assert_eq!(st.clean_left, apply::CLEAN_STARTS - 1);
    assert!(st.clean_said, "the failure is said once");
    apply::sweep(&d, &d, &mut st);
    assert_eq!(st.clean_left, apply::CLEAN_STARTS - 2);
    assert!(st.clean_said, "and not said again on every start");

    // A later start finds them free and ends it.
    std::fs::set_permissions(&d, std::fs::Permissions::from_mode(mode)).unwrap();
    assert_eq!(apply::sweep(&d, &d, &mut st), apply::Clean::Done);
    assert_eq!(st.clean_left, 0);
    assert!(!st.clean_said);
    for n in apply::ASIDES {
        assert!(!d.join(n).exists(), "{n} went");
    }
    assert!(d.join("citylive.exe").exists(), "the program itself stays");
}

#[test]
fn a_half_done_install_puts_the_moved_aside_program_back() {
    let d = tmpdir("restore");
    std::fs::write(d.join("citylive.exe.old"), b"the old program").unwrap();
    std::fs::write(d.join("citylive-settings.exe.old"), b"the old settings").unwrap();
    assert!(apply::clean_old_files_in(&d).is_empty());
    assert_eq!(std::fs::read(d.join("citylive.exe")).unwrap(), b"the old program", "put back, not deleted");
    assert!(!d.join("citylive.exe.old").exists());
    assert!(!d.join("citylive-settings.exe.old").exists());
}

#[test]
fn the_installers_of_this_version_and_older_go() {
    let cur = Version::parse("0.4.1").unwrap();
    let names: Vec<String> = [
        "Citylive2-Setup-0.2.0.exe",
        "Citylive2-Setup-0.4.0.exe",
        "Citylive2-Setup-0.4.1.exe",
        "Citylive2-Setup-0.4.2.exe",
        "Citylive2-Setup-0.4.1.exe.part",
        "Citylive2-Setup-oops.exe",
        "Citylive2-0.4.1-windows-x64.zip",
        "state.json",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    assert_eq!(
        apply::stale_installers(&names, &cur),
        vec!["Citylive2-Setup-0.2.0.exe", "Citylive2-Setup-0.4.0.exe", "Citylive2-Setup-0.4.1.exe"],
        "this version and older; a newer one, a partial download and other files stay"
    );
    assert_eq!(apply::installer_version("Citylive2-Setup-0.4.1.exe").unwrap().to_string(), "0.4.1");
    assert!(apply::installer_version("citylive-2-0.4.1-x86_64.tar.gz").is_none());
}

#[test]
fn a_confirmed_install_drops_the_older_installers_too() {
    let d = tmpdir("stale-apply");
    let new = d.join(format!("Citylive2-Setup-{VERSION}.exe"));
    let old = d.join("Citylive2-Setup-0.1.0.exe");
    let newer = d.join("Citylive2-Setup-9.9.9.exe");
    for p in [&new, &old, &newer] {
        std::fs::write(p, PAYLOAD).unwrap();
    }
    let mut st = State::default();
    st.retry = Some(state::Retry {
        version: VERSION.to_string(),
        path: new.to_string_lossy().to_string(),
        sha256: "0".repeat(64),
        attempts: 1,
    });
    state::save(&d, &st);

    apply::finish_pending_at(&d, &d);
    assert!(!new.exists(), "the installer that took goes");
    assert!(!old.exists(), "so does an older one still lying there");
    assert!(newer.exists(), "a newer one is not this update's business");
    let s = state::load(&d);
    assert!(s.retry.is_none());
    assert_eq!(s.clean_left, 0, "nothing was left aside here, so no retries to allow");
}

#[test]
fn a_locked_aside_keeps_the_retries_coming_after_a_confirmed_install() {
    use std::os::unix::fs::PermissionsExt;
    let d = tmpdir("stale-locked");
    let progs = d.join("programs");
    std::fs::create_dir_all(&progs).unwrap();
    let new = d.join(format!("Citylive2-Setup-{VERSION}.exe"));
    std::fs::write(&new, PAYLOAD).unwrap();
    std::fs::write(progs.join("citylive.exe"), b"the new program").unwrap();
    std::fs::write(progs.join("citylive.exe.old"), b"the old program").unwrap();
    let mut st = State::default();
    st.retry = Some(state::Retry {
        version: VERSION.to_string(),
        path: new.to_string_lossy().to_string(),
        sha256: "0".repeat(64),
        attempts: 1,
    });
    state::save(&d, &st);

    // The start that confirms the update cannot delete the old program's file
    // yet (this is the VM report): the state keeps the retries for later.
    let mode = std::fs::metadata(&progs).unwrap().permissions().mode();
    std::fs::set_permissions(&progs, std::fs::Permissions::from_mode(0o555)).unwrap();
    if std::fs::write(progs.join("probe"), b"x").is_ok() {
        std::fs::set_permissions(&progs, std::fs::Permissions::from_mode(mode)).unwrap();
        return;
    }
    apply::finish_pending_at(&d, &progs);
    let s = state::load(&d);
    assert_eq!(s.clean_left, apply::CLEAN_STARTS - 1, "a few more starts will try");
    assert!(s.clean_said);
    assert!(progs.join("citylive.exe.old").exists());

    // The next start (here, the confirmation) finds it free and it goes.
    std::fs::set_permissions(&progs, std::fs::Permissions::from_mode(mode)).unwrap();
    apply::finish_pending_at(&d, &progs);
    let s = state::load(&d);
    assert_eq!(s.clean_left, 0);
    assert!(!progs.join("citylive.exe.old").exists(), "the 0.2.0 program is gone at last");
    assert!(progs.join("citylive.exe").exists());
}

#[test]
fn state_survives_garbage() {
    let d = tmpdir("garbage");
    std::fs::write(d.join("state.json"), "{{{{").unwrap();
    assert_eq!(state::load(&d), State::default());
    std::fs::write(d.join("state.json"), r#"{"latest":"1.2.3","future_field":1}"#).unwrap();
    assert_eq!(state::load(&d).latest.as_deref(), Some("1.2.3"));
}

// ------------------------------------------------------------------ B239

#[test]
fn install_kinds_are_told_apart() {
    use kind::{classify, Kind, Pkg};
    let user = Path::new("/home/u/.local/share/citylive-2");
    let deb = |_: &Path| Some(Pkg::Deb);
    let none = |_: &Path| None;
    assert_eq!(classify(&user.join("bin/citylive-iso"), user, false, &none), Kind::SelfUpdating);
    assert_eq!(classify(Path::new("/usr/lib/citylive-2/bin/citylive-iso"), user, false, &deb), Kind::Package(Pkg::Deb));
    assert_eq!(classify(Path::new("/opt/citylive-2/citylive-iso"), user, false, &none), Kind::Package(Pkg::Other));
    assert_eq!(classify(Path::new("/srv/x/target/release/citylive-iso"), user, false, &none), Kind::Dev);
    // An unpacked tarball run in place.
    let d = tmpdir("portable");
    std::fs::create_dir_all(d.join("bin")).unwrap();
    std::fs::write(d.join("install.sh"), "").unwrap();
    std::fs::write(d.join("VERSION"), "0.3.0").unwrap();
    assert_eq!(classify(&d.join("bin/citylive-iso"), user, false, &none), Kind::Portable);
    // Windows: the installer leaves Uninstall.exe beside the program.
    std::fs::write(d.join("bin/Uninstall.exe"), "").unwrap();
    assert_eq!(classify(&d.join("bin/citylive.exe"), user, true, &none), Kind::SelfUpdating);
    assert_eq!(classify(Path::new("C:/zip/citylive.exe"), user, true, &none), Kind::Portable);
}

#[test]
fn package_installs_get_their_distros_command() {
    use kind::{upgrade_command, Pkg};
    assert!(upgrade_command(Pkg::Deb, "ubuntu debian").contains("apt install --only-upgrade citylive-2"));
    assert!(upgrade_command(Pkg::Rpm, "fedora").contains("dnf upgrade"));
    assert!(upgrade_command(Pkg::Rpm, "opensuse-tumbleweed suse opensuse").contains("zypper"));
    assert!(upgrade_command(Pkg::Pacman, "arch").contains("-Syu citylive-2"));
    assert!(kind::Kind::Portable.how_to_update("").contains("/releases"));
}

#[test]
fn a_package_install_is_told_not_updated() {
    let plat = Platform::LinuxX64;
    let d = tmpdir("pkg");
    let t = world_with(plat, "v0.4.0", true);
    let mut u = updater(&t, &d, plat, "0.3.0");
    u.kind = kind::Kind::Package(kind::Pkg::Rpm);
    u.os = "fedora".into();
    match u.run(1_000, false) {
        Outcome::Available { version, how } => {
            assert_eq!(version, "0.4.0");
            assert!(how.contains("dnf upgrade --refresh citylive-2"), "{how}");
        }
        o => panic!("expected Available, got {o:?}"),
    }
    assert!(!t.urls().iter().any(|u| u.contains("objects.") || u.ends_with("SHA256SUMS")), "nothing downloaded");
    assert!(state::load(&d).staged.is_none());
    let n = news::load(&d);
    assert!(n.notices.iter().any(|x| x.key == "available" && x.text.contains("0.4.0 is available")));
}

#[test]
fn plain_http_is_only_for_a_local_test_server() {
    use transport::plain_http_allowed as ok;
    assert!(ok("http://127.0.0.1:8765/repos/x/releases/latest"));
    assert!(ok("http://localhost/x"));
    assert!(ok("http://10.0.2.2:8765/x"), "the VM's host");
    assert!(!ok("http://example.com/x"));
    assert!(!ok("http://192.168.1.10/x"));
    assert!(!ok("https://127.0.0.1/x"));
    assert!(transport::PlainHttp.get("http://example.com/x", &[], 10).is_err());
    assert_eq!(transport::host_of("http://10.0.2.2:8765/a/b").as_deref(), Some("10.0.2.2:8765"));
}

#[test]
fn plain_http_talks_to_a_local_server() {
    use std::io::{Read, Write};
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let h = std::thread::spawn(move || {
        let (mut s, _) = l.accept().unwrap();
        let mut buf = [0u8; 2048];
        let n = s.read(&mut buf).unwrap();
        let req = String::from_utf8_lossy(&buf[..n]).to_string();
        s.write_all(b"HTTP/1.0 200 OK\r\nETag: \"e1\"\r\nContent-Length: 5\r\n\r\nhello").unwrap();
        req
    });
    let r = transport::PlainHttp
        .get(&format!("http://127.0.0.1:{port}/repos/a/b"), &[("Accept", "application/vnd.github+json")], 100)
        .unwrap();
    assert_eq!((r.status, r.body.as_slice(), r.etag.as_deref()), (200, &b"hello"[..], Some("\"e1\"")));
    let req = h.join().unwrap();
    assert!(req.starts_with("GET /repos/a/b HTTP/1.1\r\n") && req.contains("Accept: application/vnd.github+json"));
    // A short body is refused like the HTTPS client does.
    assert!(transport::parse_response(b"HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\nabc").is_err());
}

#[test]
fn whats_new_highlights_come_from_the_release_notes() {
    let body = "## Citylive 2 0.4.0\n\nThe big one.\n\n- **Auto-update** that rolls back\n* Trains at night\n- `Settings` page\n";
    assert_eq!(news::highlights(body, 5), vec!["Auto-update that rolls back", "Trains at night", "Settings page"]);
    assert_eq!(news::highlights(body, 1).len(), 1);
    assert_eq!(news::highlights("# Title\nJust fixes.\n", 5), vec!["Just fixes."]);
    let (t, b) = news::whats_new_text(&news::WhatsNew { version: "0.4.0".into(), highlights: vec!["A".into()], shown: false });
    assert!(t.contains("0.4.0") && b.contains("• A"));
}

#[test]
fn a_notice_is_announced_once_per_text() {
    let mut n = news::News::default();
    n.notice("available", "v1");
    n.notices[0].shown = true;
    n.notice("available", "v1");
    assert!(n.notices[0].shown, "same text: not again");
    n.notice("available", "v2");
    assert_eq!(n.notices.len(), 1);
    assert!(!n.notices[0].shown, "new text: announce");
    n.clear("available");
    assert!(n.notices.is_empty());
}

#[test]
fn stamps_are_utc_dates() {
    assert_eq!(trial::stamp(0), "1970-01-01 00:00:00");
    assert_eq!(trial::stamp(1_795_000_000), "2026-11-18 11:06:40");
}

/// A per-user install in a temp folder: `<d>/data/citylive-2` holding
/// `new_ver`, and its backup `<d>/cache/prev` holding `old_ver` with the real
/// install.sh, so restoring runs the shipped script.
fn fake_install(d: &Path, old_ver: &str, new_ver: &str) -> trial::Trial {
    let data = d.join("data/citylive-2");
    let prev = d.join("cache/prev");
    for (root, ver) in [(&data, new_ver), (&prev, old_ver)] {
        std::fs::create_dir_all(root.join("bin")).unwrap();
        std::fs::write(root.join("VERSION"), format!("{ver}\n")).unwrap();
        let script = format!("#!/bin/sh\necho {ver} >> \"{}\"\n", d.join("started").display());
        for b in ["citylive-iso", "citylive-iso-settings"] {
            std::fs::write(root.join("bin").join(b), &script).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(root.join("bin").join(b), std::fs::Permissions::from_mode(0o755)).unwrap();
            }
        }
    }
    let repo_install = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../install.sh");
    std::fs::copy(repo_install, prev.join("install.sh")).unwrap();
    trial::Trial {
        version: new_ver.into(),
        from: old_ver.into(),
        started: trial::now(),
        install_dir: data.to_string_lossy().into(),
        prev: prev.to_string_lossy().into(),
        exe: data.join("bin/citylive-iso").to_string_lossy().into(),
        env: vec![
            ("HOME".into(), d.join("home").to_string_lossy().into()),
            ("XDG_CONFIG_HOME".into(), d.join("config").to_string_lossy().into()),
            ("PATH".into(), "/usr/bin:/bin".into()),
        ],
        ..Default::default()
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_new_version_restarted_while_on_trial_rolls_back_by_itself() {
    let d = tmpdir("selfroll");
    let cache = d.join("cache");
    let t = fake_install(&d, "0.0.1", VERSION);
    trial::save(&cache, &t).unwrap();
    // First start: on trial, health written.
    assert_eq!(trial::on_start(&cache), trial::OnStart::OnTrial);
    let t1 = trial::load(&cache).unwrap();
    assert_eq!((t1.starts, t1.health.as_ref().map(|h| h.pid)), (1, Some(std::process::id())));
    // Second start before it was confirmed: it crashed and was restarted.
    match trial::on_start(&cache) {
        trial::OnStart::RolledBack(exe) => assert_eq!(exe, Path::new(&t.exe)),
        o => panic!("expected a rollback, got {o:?}"),
    }
    let data = Path::new(&t.install_dir);
    assert_eq!(std::fs::read_to_string(data.join("VERSION")).unwrap().trim(), "0.0.1", "old version back");
    assert!(trial::load(&cache).is_none(), "trial over");
    let st = state::load(&cache);
    assert!(st.bad.contains(&VERSION.to_string()), "marked bad");
    assert!(st.last_error.unwrap().contains("rolled back"));
    let n = news::load(&cache);
    assert!(n.notices.iter().any(|x| x.key == "rollback" && x.text.contains("went back to 0.0.1")));
    assert_eq!(n.last_run.as_deref(), Some("0.0.1"));
    let log = std::fs::read_to_string(cache.join("update.log")).unwrap();
    assert!(log.contains("rolling back") && log.contains("restarted"), "{log}");
    // Nothing leaked into a real home: install.sh used the trial's folders.
    assert!(d.join("home/.local/bin/citylive-2").exists());
}

#[cfg(target_os = "linux")]
#[test]
fn the_watchdog_rolls_back_a_version_that_never_starts() {
    let d = tmpdir("watchdead");
    let cache = d.join("cache");
    let mut t = fake_install(&d, "0.0.1", "9.9.9");
    // The process that exec'd the new binary is gone and never wrote health.
    let mut c = std::process::Command::new("true").spawn().unwrap();
    t.pid = c.id();
    c.wait().unwrap();
    t.pid_follows = true;
    trial::save(&cache, &t).unwrap();
    assert_eq!(trial::watch_with(&cache, std::time::Duration::from_millis(20)), 1);
    assert_eq!(std::fs::read_to_string(Path::new(&t.install_dir).join("VERSION")).unwrap().trim(), "0.0.1");
    assert!(state::load(&cache).bad.contains(&"9.9.9".to_string()));
    // ...and starts the old version again.
    let started = d.join("started");
    for _ in 0..100 {
        if started.exists() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(std::fs::read_to_string(&started).unwrap().trim(), "0.0.1");
    let log = std::fs::read_to_string(cache.join("update.log")).unwrap();
    assert!(log.contains("exited before it started"), "{log}");
}

#[cfg(target_os = "linux")]
#[test]
fn the_watchdog_rolls_back_a_crash_and_keeps_a_survivor() {
    // Crash: health written, then the process died.
    let d = tmpdir("watchcrash");
    let cache = d.join("cache");
    let mut t = fake_install(&d, "0.0.1", "9.9.8");
    let mut c = std::process::Command::new("true").spawn().unwrap();
    t.health = Some(trial::Health { pid: c.id(), started: trial::now() - 30 });
    c.wait().unwrap();
    trial::save(&cache, &t).unwrap();
    assert_eq!(trial::watch_with(&cache, std::time::Duration::from_millis(20)), 1);
    // The count is whole seconds between two clock reads (the health line's
    // stamp and the watchdog's tick), so it is 30 or, when the second ticks
    // over in between, one or two more on a busy machine.
    let log = std::fs::read_to_string(cache.join("update.log")).unwrap();
    let stopped: i64 = log
        .split("the new version stopped ")
        .nth(1)
        .and_then(|rest| rest.split(" s after starting").next())
        .and_then(|n| n.trim().parse().ok())
        .unwrap_or_else(|| panic!("no stop time in the log:\n{log}"));
    assert!((30..=32).contains(&stopped), "stopped {stopped} s after starting:\n{log}");

    // Survivor: alive past the watch window.
    let d2 = tmpdir("watchok");
    let cache2 = d2.join("cache");
    let mut t2 = fake_install(&d2, "0.0.1", "9.9.7");
    let mut c2 = std::process::Command::new("sleep").arg("30").spawn().unwrap();
    t2.health = Some(trial::Health { pid: c2.id(), started: trial::now() });
    t2.started = trial::now() - trial::WATCH_MAX_SECS - 1;
    trial::save(&cache2, &t2).unwrap();
    assert_eq!(trial::watch_with(&cache2, std::time::Duration::from_millis(20)), 0);
    let _ = c2.kill();
    let _ = c2.wait();
    assert!(trial::load(&cache2).is_none());
    assert_eq!(std::fs::read_to_string(Path::new(&t2.install_dir).join("VERSION")).unwrap().trim(), "9.9.7", "kept");
}

#[test]
fn a_confirmed_update_ends_the_trial_and_drops_the_backup() {
    let d = tmpdir("confirm");
    let t = fake_install(&d, "0.0.1", VERSION);
    let cache = d.join("cache");
    trial::save(&cache, &t).unwrap();
    assert_eq!(trial::confirm(&cache).as_deref(), Some("0.0.1"));
    assert!(trial::load(&cache).is_none());
    assert!(!Path::new(&t.prev).exists());
    assert_eq!(trial::confirm(&cache), None, "only once");
}

#[test]
fn a_trial_for_another_version_is_left_alone() {
    let d = tmpdir("othertrial");
    let t = fake_install(&d, "0.0.1", "9.9.9");
    let cache = d.join("cache");
    trial::save(&cache, &t).unwrap();
    // The old version (or the watchdog) starting does not count as a start.
    assert_eq!(trial::on_start(&cache), trial::OnStart::Normal);
    assert_eq!(trial::load(&cache).unwrap().starts, 0);
}

#[test]
fn the_backup_has_the_tarball_layout() {
    let d = tmpdir("backup");
    let t = fake_install(&d, "0.0.1", "0.0.2");
    let prev2 = d.join("prev2");
    trial::backup(Path::new(&t.install_dir), &prev2, false).unwrap();
    assert!(prev2.join("bin/citylive-iso").is_file());
    assert_eq!(std::fs::read_to_string(prev2.join("VERSION")).unwrap().trim(), "0.0.2");
    assert!(trial::backup(&d.join("nothing-here"), &d.join("prev3"), false).is_err());
}

#[test]
fn an_install_started_by_an_old_updater_still_loses_its_old_installers() {
    // 0.2.0 starts the installer without leaving a retry record: the next start
    // of the new version must still drop installers for itself and older.
    let d = tmpdir("norecord");
    let progs = tmpdir("norecord-progs");
    state::save(&d, &State::default());
    std::fs::write(d.join("Citylive2-Setup-0.0.1.exe"), PAYLOAD).unwrap();
    std::fs::write(d.join(format!("Citylive2-Setup-{VERSION}.exe")), PAYLOAD).unwrap();
    std::fs::write(d.join("Citylive2-Setup-99.0.0.exe"), PAYLOAD).unwrap();
    apply::finish_pending_at(&d, &progs);
    assert!(!d.join("Citylive2-Setup-0.0.1.exe").exists(), "an older installer goes");
    assert!(!d.join(format!("Citylive2-Setup-{VERSION}.exe")).exists(), "this version's installer goes");
    assert!(d.join("Citylive2-Setup-99.0.0.exe").exists(), "a newer, still-pending one stays");
    assert!(!progs.join("update.log").exists(), "nothing is logged into the program folder");
}
