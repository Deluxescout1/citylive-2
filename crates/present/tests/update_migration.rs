//! B239: a settings file written by an older release loads in this one with the
//! user's values intact and defaults for keys added since (no rewrite needed
//! after an update), and an ending in progress is no moment to restart.

use present::config::Config;

#[test]
fn a_v0_2_0_settings_file_loads_with_its_values() {
    let dir = std::env::temp_dir().join(format!("citylive-b239-cfg-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("config.toml");
    let old = include_str!("fixtures/config-0.2.0.toml");
    std::fs::write(&p, old).unwrap();
    let (c, warn) = Config::load_or_create(&p);
    assert!(warn.is_none(), "an old file must not fall back to defaults: {warn:?}");
    assert_eq!(c.fps, 12);
    assert!(!c.flights);
    assert_eq!(c.location.name, "Old Town");
    assert!(c.auto_update, "updates stay on");
    // Loading never rewrites the user's file.
    assert_eq!(std::fs::read_to_string(&p).unwrap(), old);
    // A key from a newer release (after a rollback) is ignored, not fatal.
    std::fs::write(&p, format!("{old}\nsome_future_setting = 3\n")).unwrap();
    let (c2, warn2) = Config::load_or_create(&p);
    assert!(warn2.is_none(), "{warn2:?}");
    assert_eq!(c2.fps, 12);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn updates_wait_for_the_end_of_an_ending() {
    use sim::ending::Phase;
    for p in [Phase::Warning, Phase::Spectacle, Phase::Aftermath, Phase::Morph] {
        assert!(present::update_unquiet(p), "{p:?}");
    }
    for p in [Phase::Living, Phase::Done] {
        assert!(!present::update_unquiet(p), "{p:?}");
    }
}

#[test]
fn the_simple_presenters_read_the_update_switch() {
    let old = include_str!("fixtures/config-0.2.0.toml");
    assert!(update::parse_auto_update(old));
    assert!(!update::parse_auto_update("fps = 10\nauto_update = false # off\n[location]\n"));
    assert!(update::parse_auto_update("[location]\nauto_update = false\n"), "only the top level counts");
}
