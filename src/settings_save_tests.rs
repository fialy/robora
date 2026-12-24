//! A setting whose write fails is said, and the page shows what's stored,
//! so what's in force (settings-save-said.md). The write is made to fail
//! by the test hook (`persistence::fail_saves_for_test`). A made-up
//! library in a test folder.

use crate::app::Workspace;
use crate::persistence::{TestFail, fail_saves_for_test, read_meta};
use crate::settings_overlay::{Section, open_settings};
use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, px, size};

const FULL: &str = "database or disk is full";
const BROKEN: &str = "disk I/O error";

fn open<'a>(name: &str, section: Section, cx: &'a mut TestAppContext) -> (impl Sized + use<>, Entity<Workspace>, &'a mut VisualTestContext) {
    let dir = crate::persistence::held_test_dir(&format!("settings-save-{name}"));
    fail_saves_for_test(None);
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(Workspace::new_in);
    cx.simulate_resize(size(px(1400.), px(1000.)));
    ws.update_in(cx, |ws, window, cx| open_settings(ws, Some(section), window, cx));
    cx.run_until_parked();
    (dir, ws, cx)
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    let b = cx.debug_bounds(selector).unwrap_or_else(|| panic!("{selector} isn't drawn"));
    cx.simulate_click(b.center(), Modifiers::none());
    cx.run_until_parked();
}

fn said(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<String> {
    ws.read_with(cx, |ws, _| crate::settings_overlay::not_saved_of(&ws.settings))
}

/// 1. Web search on → off, the write failing: the switch still shows on,
/// it's said, and what's stored (and so in force) is still on.
#[gpui::test]
fn web_search_off_that_isnt_stored_stays_shown_on(cx: &mut TestAppContext) {
    let (_dir, ws, cx) = open("web", Section::AiMayDo, cx);
    crate::persistence::write_meta(crate::web_pages::KEY, "1");
    ws.update_in(cx, |ws, window, cx| {
        crate::settings_overlay::close_settings(ws, window, cx);
        open_settings(ws, Some(Section::AiMayDo), window, cx);
    });
    cx.run_until_parked();
    assert!(ws.read_with(cx, |ws, _| ws.settings.values.web_search), "on to begin with");
    fail_saves_for_test(Some(TestFail::Save(BROKEN.into())));
    click(cx, "setting-web-search");
    assert!(ws.read_with(cx, |ws, _| ws.settings.values.web_search), "the switch shows what's stored: on");
    assert_eq!(read_meta(crate::web_pages::KEY).as_deref(), Some("1"), "still on where it's read");
    assert_eq!(said(&ws, cx).as_deref(), Some(crate::save_health::SETTING_NOT_SAVED));
    fail_saves_for_test(None);
}

/// 2. Dictation on this Mac only turned on, the write failing: it shows
/// off, and it's said.
#[gpui::test]
fn dictation_on_this_mac_that_isnt_stored_stays_shown_off(cx: &mut TestAppContext) {
    let (_dir, ws, cx) = open("dictation", Section::Privacy, cx);
    crate::persistence::write_meta(crate::settings::DICTATION_ON_DEVICE_KEY, "0");
    ws.update_in(cx, |ws, window, cx| {
        crate::settings_overlay::close_settings(ws, window, cx);
        open_settings(ws, Some(Section::Privacy), window, cx);
    });
    cx.run_until_parked();
    assert!(!ws.read_with(cx, |ws, _| ws.settings.values.dictation_on_device), "off to begin with");
    fail_saves_for_test(Some(TestFail::Save(FULL.into())));
    click(cx, "setting-dictation-on-device");
    assert!(!ws.read_with(cx, |ws, _| ws.settings.values.dictation_on_device), "still shown off");
    assert!(!crate::settings::dictation_on_device(), "and off where it's read");
    assert_eq!(said(&ws, cx).as_deref(), Some(crate::save_health::SETTING_DISK_FULL), "a full disk in its own words");
    fail_saves_for_test(None);
}

/// 3. Trust made stricter, the write failing: the old level shows.
#[gpui::test]
fn a_stricter_trust_that_isnt_stored_shows_the_old_one(cx: &mut TestAppContext) {
    let (_dir, ws, cx) = open("trust", Section::AiMayDo, cx);
    let before = ws.read_with(cx, |ws, _| ws.settings.values.trust);
    assert_ne!(before, crate::settings::Trust::ReadOnly);
    fail_saves_for_test(Some(TestFail::Save(BROKEN.into())));
    click(cx, "trust-read-only");
    assert_eq!(ws.read_with(cx, |ws, _| ws.settings.values.trust), before);
    assert!(said(&ws, cx).is_some());
    fail_saves_for_test(None);
}

/// 4. A working write: as today, stored and shown, nothing said.
#[gpui::test]
fn a_working_write_is_as_before(cx: &mut TestAppContext) {
    let (_dir, ws, cx) = open("works", Section::AiMayDo, cx);
    let on = ws.read_with(cx, |ws, _| ws.settings.values.web_search);
    click(cx, "setting-web-search");
    assert_eq!(ws.read_with(cx, |ws, _| ws.settings.values.web_search), !on);
    assert_eq!(read_meta(crate::web_pages::KEY).as_deref(), Some(if on { "0" } else { "1" }));
    assert_eq!(said(&ws, cx), None);
}

/// 5. A typed setting (Ollama's address), the write failing: the typed
/// text stays in the field, and its line says it wasn't saved.
#[gpui::test]
fn a_typed_setting_that_isnt_stored_keeps_the_text_and_says_so(cx: &mut TestAppContext) {
    let (_dir, ws, cx) = open("host", Section::Ai, cx);
    fail_saves_for_test(Some(TestFail::Save(BROKEN.into())));
    let typed = "http://192.168.1.50:11434";
    ws.update_in(cx, |ws, window, cx| {
        ws.settings.host_field.update(cx, |f, cx| f.set_text(typed, cx));
        crate::settings_overlay::commit_for_test(ws, crate::settings_overlay::Field::OllamaHost, window, cx);
    });
    cx.run_until_parked();
    assert_eq!(ws.read_with(cx, |ws, cx| ws.settings.host_field.read(cx).text().to_string()), typed, "the typed text stays");
    let line = ws.read_with(cx, |ws, _| ws.settings.errors.get(&crate::settings_overlay::Field::OllamaHost).cloned());
    assert_eq!(line.as_deref(), Some(crate::save_health::FIELD_NOT_SAVED));
    assert_ne!(ws.read_with(cx, |ws, _| ws.settings.values.ollama_host.clone()), typed, "the page holds what's stored");
    fail_saves_for_test(None);
}

/// 6. The AI panel's choice (a provider and its model) is stored first, as
/// Settings' own is: when the write fails, it's said in the setting's
/// words and nothing changes, neither in force nor stored.
#[gpui::test]
fn an_ai_panel_choice_that_isnt_stored_takes_no_effect(cx: &mut TestAppContext) {
    let (_dir, ws, cx) = open("ai-panel", Section::Ai, cx);
    ws.update_in(cx, |ws, window, cx| crate::settings_overlay::close_settings(ws, window, cx));
    cx.run_until_parked();
    let before = ws.read_with(cx, |ws, cx| ws.chat.read(cx).provider);
    let stored = || crate::persistence::open().map(|c| crate::settings::Settings::load_in(&c)).unwrap();
    let (was, was_model) = { let s = stored(); (s.provider, s.ollama_model) };
    fail_saves_for_test(Some(TestFail::Save(FULL.into())));
    ws.update_in(cx, |ws, window, cx| ws.set_provider(crate::app::Provider::Ollama, Some("SYNC-TEST-model".into()), window, cx));
    cx.run_until_parked();
    assert_eq!(ws.read_with(cx, |ws, cx| ws.chat.read(cx).provider), before, "not in force");
    let s = stored();
    assert_eq!((s.provider, s.ollama_model), (was, was_model), "not stored");
    let shown = ws.read_with(cx, |ws, cx| ws.editor.read(cx).notice_text());
    assert_eq!(shown.as_deref(), Some(crate::save_health::SETTING_DISK_FULL), "said in the setting's words");
    fail_saves_for_test(None);
}
