use super::*;

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lsk-sbx-unit-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn the_switch_names_the_folder_and_the_flag_wins() {
    let base = tmp("switch");
    let real = base.join("real");
    std::fs::create_dir_all(&real).unwrap();
    let a = base.join("a").to_string_lossy().to_string();
    let b = base.join("b").to_string_lossy().to_string();
    assert_eq!(resolve(None, &[], &real), Ok(None), "no switch: a normal run");
    assert_eq!(resolve(Some("  "), &[], &real), Ok(None), "an empty variable: a normal run");
    assert_eq!(resolve(Some(&a), &[], &real), Ok(Some(PathBuf::from(&a))));
    let args = vec!["app".to_string(), "--sandbox".to_string(), b.clone()];
    assert_eq!(resolve(Some(&a), &args, &real), Ok(Some(PathBuf::from(&b))), "the flag wins");
    assert!(resolve(None, &["app".into(), "--sandbox".into()], &real).is_err(), "a flag with no folder");
    assert!(resolve(Some("relative/dir"), &[], &real).is_err(), "a relative folder");
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn the_real_folder_is_refused_however_it_is_named() {
    let base = tmp("refuse");
    let real = base.join("Application Support/learning-skills-app");
    std::fs::create_dir_all(&real).unwrap();
    let s = |p: &Path| p.to_string_lossy().to_string();
    assert!(resolve(Some(&s(&real)), &[], &real).is_err(), "the real folder");
    assert!(resolve(Some(&format!("{}/", s(&real))), &[], &real).is_err(), "with a slash");
    assert!(resolve(Some(&s(&real.join("assets"))), &[], &real).is_err(), "inside it");
    assert!(resolve(Some(&s(&base)), &[], &real).is_err(), "a folder holding it");
    let link = base.join("link");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    assert!(resolve(Some(&s(&link)), &[], &real).is_err(), "a link to it");
    assert!(resolve(Some(&s(&base.join("other"))), &[], &real).unwrap().is_some(), "a folder next to it is fine");
    let _ = std::fs::remove_dir_all(&base);
}

/// The seed: a copy made the way SQLite's backup makes it, with the hub
/// off in the copy and the source untouched.
#[test]
fn a_seed_is_copied_with_its_hub_off_and_the_source_unchanged() {
    let base = tmp("seed");
    let seed = base.join("seed.db");
    {
        let c = rusqlite::Connection::open(&seed).unwrap();
        c.execute_batch(
            "CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT);
             INSERT INTO meta VALUES ('hub.on', '1'), ('theme', 'paper');",
        )
        .unwrap();
    }
    let hash = |p: &Path| {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        std::fs::read(p).unwrap().hash(&mut h);
        h.finish()
    };
    let before = hash(&seed);
    let dir = base.join("run");
    std::fs::create_dir_all(&dir).unwrap();
    seed_into(&seed, &dir).unwrap();
    assert_eq!(hash(&seed), before, "the source is only read");
    let c = rusqlite::Connection::open(dir.join("library.db")).unwrap();
    let meta = |k: &str| c.query_row("SELECT value FROM meta WHERE key = ?", [k], |r| r.get::<_, String>(0)).unwrap();
    assert_eq!(meta("hub.on"), "0", "the copy's hub is off");
    assert_eq!(meta("theme"), "paper", "the rest is copied");
    // A second seed keeps what the run has done since.
    c.execute("UPDATE meta SET value = 'night' WHERE key = 'theme'", []).unwrap();
    seed_into(&seed, &dir).unwrap();
    assert_eq!(meta("theme"), "night");
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn a_test_run_has_its_own_keychain_entry_and_title() {
    set_test_on(false);
    assert_eq!(crate::keychain::service(), "learning-skills-app.account");
    assert_eq!(title("learning-skills-app"), "learning-skills-app");
    set_test_on(true);
    assert_eq!(crate::keychain::service(), "learning-skills-app.account.sandbox", "never the owner's sign-in");
    assert_eq!(title("learning-skills-app"), "learning-skills-app \u{2014} test");
    set_test_on(false);
}

#[test]
fn a_test_run_uses_no_account_server_unless_one_is_named() {
    set_test_on(true);
    assert_eq!(crate::account_client::server_for(None), None, "none, not the real one");
    assert_eq!(crate::account_client::server_for(Some("http://127.0.0.1:9")), Some("http://127.0.0.1:9".to_string()));
    set_test_on(false);
}

/// A library whose hub was on: in a test run, no hub starts at launch,
/// and turning it on does nothing.
#[gpui::test]
fn a_test_run_never_starts_the_hub(cx: &mut gpui::TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("sandbox-hub");
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    crate::persistence::write_meta("hub.on", "1");
    set_test_on(true);
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(|window, cx| crate::app::Workspace::new_in(window, cx));
    cx.run_until_parked();
    assert!(ws.read_with(cx, |ws, cx| ws.sh(cx).phone_hub.is_none()), "no hub at launch");
    ws.update(cx, |ws, cx| ws.set_phone_hub(true, cx));
    cx.run_until_parked();
    assert!(ws.read_with(cx, |ws, cx| ws.sh(cx).phone_hub.is_none()), "nor when asked");
    set_test_on(false);
}

/// The window's title is its note's, and " — test" in a test run.
#[gpui::test]
fn a_test_runs_window_says_so(cx: &mut gpui::TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("sandbox-title");
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    set_test_on(true);
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(|window, cx| crate::app::Workspace::new_in(window, cx));
    cx.run_until_parked();
    let shown = ws.read_with(cx, |ws, _| ws.window_title.clone());
    assert!(shown.ends_with(" \u{2014} test"), "{shown:?}");
    set_test_on(false);
}

// ---- the guard in the app: in a test run, nothing outside its folder ----

/// A test run in one folder, with the app's data folder somewhere else
/// (as code that found the real library would have it).
fn elsewhere(name: &str) -> (crate::persistence::TestDir, Off) {
    let data = crate::persistence::TestDir::new(name);
    let run = tmp(&format!("{name}-run"));
    set_test_folder(Some(run.clone()));
    (data, Off(Some(run)))
}

/// The test run ends (and its folder goes) even when the test panics.
struct Off(Option<PathBuf>);
impl Drop for Off {
    fn drop(&mut self) {
        set_test_folder(None);
        if let Some(d) = &self.0 {
            let _ = std::fs::remove_dir_all(d);
        }
    }
}

#[test]
#[should_panic(expected = "stopped before opening it")]
fn the_library_outside_a_test_runs_folder_is_never_opened() {
    let (_data, _off) = elsewhere("guard-open");
    let _ = crate::persistence::open();
}

#[test]
#[should_panic(expected = "stopped before opening it")]
fn the_pictures_folder_outside_a_test_runs_folder_is_refused() {
    let (_data, _off) = elsewhere("guard-assets");
    let _ = crate::persistence::assets_dir();
}

#[test]
#[should_panic(expected = "stopped before opening it")]
fn the_mcp_files_outside_a_test_runs_folder_are_refused() {
    let (_data, _off) = elsewhere("guard-mcp");
    let _ = crate::persistence::mcp_config_path();
}

#[test]
fn inside_its_own_folder_a_test_run_opens_its_library() {
    let _off = Off(None);
    let data = crate::persistence::TestDir::new("guard-inside");
    set_test_folder(Some(data.0.clone()));
    assert!(crate::persistence::open().is_ok());
    assert!(crate::persistence::assets_dir().starts_with(&data.0));
}

fn appearance(dir: &Path) -> Option<String> {
    let conn = learning_skills_store::open_at(&dir.join("library.db")).unwrap();
    learning_skills_store::read_meta_in(&conn, "appearance")
}

/// A throwaway run starts light (the owner, 2026-12-22): a fresh folder's
/// library reads `light`, a library with `light` or `dark` of its own (a
/// seed's, or one set in an earlier run) keeps it, and `system` turns light.
#[test]
fn a_test_run_starts_light_unless_its_library_says_otherwise() {
    let base = tmp("light");
    let fresh = base.join("fresh");
    std::fs::create_dir_all(&fresh).unwrap();
    light_unless_set(&fresh).unwrap();
    assert_eq!(appearance(&fresh).as_deref(), Some("light"), "a fresh test library");
    let kept = base.join("kept");
    std::fs::create_dir_all(&kept).unwrap();
    {
        let conn = learning_skills_store::open_at(&kept.join("library.db")).unwrap();
        learning_skills_store::write_meta_in(&conn, "appearance", "dark").unwrap();
    }
    light_unless_set(&kept).unwrap();
    assert_eq!(appearance(&kept).as_deref(), Some("dark"), "its own choice stays");
    // A seed's "system" is dark on his Mac: a test run makes it light.
    let system = base.join("system");
    std::fs::create_dir_all(&system).unwrap();
    {
        let conn = learning_skills_store::open_at(&system.join("library.db")).unwrap();
        learning_skills_store::write_meta_in(&conn, "appearance", "system").unwrap();
    }
    light_unless_set(&system).unwrap();
    assert_eq!(appearance(&system).as_deref(), Some("light"), "\"system\" counts as unset");
    let _ = std::fs::remove_dir_all(&base);
}

/// The real library's default is untouched: a new library has no
/// `appearance`, which reads as `system` (`theme::sync_dark`).
#[test]
fn a_normal_library_still_follows_the_mac() {
    let base = tmp("system");
    let conn = learning_skills_store::open_at(&base.join("library.db")).unwrap();
    assert_eq!(learning_skills_store::read_meta_in(&conn, "appearance"), None);
    let _ = std::fs::remove_dir_all(&base);
}
