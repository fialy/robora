//! The ⌘, settings popup, drawn in a test window around a small host
//! (the Workspace opens the real library, so it isn't used here).

use super::{
    OllamaTest, OpenSettings, Phone, SECTIONS, Section, SettingsHost, SettingsState, UsageState, accent_id, init, open_settings,
    render, select, theme_help_id, watch,
};
use crate::settings::OllamaEnv;
use crate::settings::{Accent, Appearance, BodyFont, Change, Settings, Spacing, TextSize, Theme};
use gpui::{
    App, Context, Entity, FocusHandle, Focusable, InteractiveElement, IntoElement, Modifiers, ParentElement, Render, Styled,
    TestAppContext, VisualTestContext, Window, div, px, size,
};

struct Host {
    state: SettingsState,
    saved: Settings,
    applied: Vec<Change>,
    editor: FocusHandle,
    renders: usize,
    phones: Vec<Phone>,
    removed: Vec<String>,
    counted: usize,
    offer: Option<crate::update_check::Offer>,
    /// How often choosing a cloud model said where the text goes.
    told_cloud: usize,
    /// The bundle's licences file, and what was opened.
    licences: Option<std::path::PathBuf>,
    opened: Vec<std::path::PathBuf>,
}

impl SettingsHost for Host {
    fn settings(&self) -> &SettingsState {
        &self.state
    }
    fn settings_mut(&mut self) -> &mut SettingsState {
        &mut self.state
    }
    fn load_settings(&self, _: &App) -> Settings {
        self.saved.clone()
    }
    fn ollama_env(&self) -> OllamaEnv {
        OllamaEnv::default()
    }
    /// Nothing is stored here: only a write made to fail fails.
    fn write_setting(&mut self, _: &Change) -> Result<(), crate::persistence::SaveFailure> {
        crate::persistence::test_write_result()
    }
    fn apply_setting(&mut self, change: &Change, _: &mut Window, cx: &mut Context<Self>) {
        self.saved = self.saved.clone().with(change);
        self.applied.push(change.clone());
        cx.notify();
    }
    fn paired_phones(&self) -> Vec<Phone> {
        self.phones.clone()
    }
    fn remove_paired_phone(&mut self, id: &str, cx: &mut Context<Self>) {
        self.removed.push(id.to_string());
        self.phones.retain(|p| p.id != id);
        cx.notify();
    }
    fn library_path(&self) -> std::path::PathBuf {
        "/tmp/library.db".into()
    }
    fn update_offer(&self) -> Option<crate::update_check::Offer> {
        self.offer.clone()
    }
    fn show_library(&mut self, _: &mut Context<Self>) {}
    fn back_up(&mut self, _: &mut Context<Self>) {}
    /// Counted later, by the test (`finish_count`).
    fn count_usage(&mut self, _: &mut Context<Self>) {
        self.counted += 1;
    }
    fn settings_closed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.editor, cx);
    }
    fn cloud_model_chosen(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.told_cloud += 1;
    }
    fn licences_file(&self) -> Option<std::path::PathBuf> {
        self.licences.clone()
    }
    fn open_file(&mut self, path: &std::path::Path, _: &mut Context<Self>) {
        self.opened.push(path.to_path_buf());
    }
}

impl Render for Host {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.renders += 1;
        let overlay = self.state.open.then(|| render(self, window, cx));
        div()
            .size_full()
            .track_focus(&self.editor)
            .on_action(cx.listener(|h, _: &OpenSettings, window, cx| open_settings(h, None, window, cx)))
            .children(overlay)
    }
}

/// The host in a `w` × `h` window, the "editor" focused, the popup shut.
fn host(cx: &mut TestAppContext, saved: Settings, w: f32, h: f32) -> (Entity<Host>, &mut VisualTestContext) {
    cx.update(|cx| {
        crate::design::text_field::init(cx);
        init(cx);
    });
    let (host, cx) = cx.add_window_view(|window, cx| {
        let state = SettingsState::new(cx);
        watch(&state, window, cx).into_iter().for_each(|s| s.detach());
        Host { state, saved, applied: Vec::new(), editor: cx.focus_handle(), renders: 0, phones: Vec::new(), removed: Vec::new(), counted: 0, offer: None, told_cloud: 0, licences: None, opened: Vec::new() }
    });
    cx.simulate_resize(size(px(w), px(h)));
    host.update_in(cx, |h, window, cx| window.focus(&h.editor, cx));
    cx.run_until_parked();
    (host, cx)
}

/// The popup open on `section`.
fn open_on(cx: &mut TestAppContext, saved: Settings, section: Section) -> (Entity<Host>, &mut VisualTestContext) {
    let (host, cx) = host(cx, saved, 1200., 800.);
    host.update_in(cx, |h, window, cx| open_settings(h, Some(section), window, cx));
    cx.run_until_parked();
    (host, cx)
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    down_to(cx, selector);
    let b = cx.debug_bounds(selector).unwrap_or_else(|| panic!("{selector} isn't drawn"));
    cx.simulate_click(b.center(), Modifiers::none());
    cx.run_until_parked();
}

fn is_open(host: &Entity<Host>, cx: &mut VisualTestContext) -> bool {
    host.read_with(cx, |h, _| h.state.open)
}

fn applied(host: &Entity<Host>, cx: &mut VisualTestContext) -> Vec<Change> {
    host.read_with(cx, |h, _| h.applied.clone())
}

#[gpui::test]
fn cmd_comma_opens_it_and_escape_closes_it_with_the_focus_back_on_the_editor(cx: &mut TestAppContext) {
    let (host, cx) = host(cx, Settings::default(), 1200., 800.);
    cx.simulate_keystrokes("cmd-,");
    assert!(is_open(&host, cx));
    assert!(cx.debug_bounds("settings-card").is_some());
    let card_focused = host.update_in(cx, |h, window, _| h.state.focus.is_focused(window));
    assert!(card_focused, "the card takes the keys (↑ ↓, Esc)");

    cx.simulate_keystrokes("escape");
    assert!(!is_open(&host, cx));
    assert!(cx.debug_bounds("settings-card").is_none());
    let editor_focused = host.update_in(cx, |h, window, _| h.editor.is_focused(window));
    assert!(editor_focused);
}

#[gpui::test]
fn a_click_on_the_backdrop_closes_it(cx: &mut TestAppContext) {
    let (host, cx) = open_on(cx, Settings::default(), Section::Appearance);
    cx.simulate_click(gpui::point(px(6.), px(6.)), Modifiers::none());
    cx.run_until_parked();
    assert!(!is_open(&host, cx));
    // A click on the card doesn't.
    host.update_in(cx, |h, window, cx| open_settings(h, None, window, cx));
    cx.run_until_parked();
    click(cx, "settings-section-About");
    assert!(is_open(&host, cx));
}

#[gpui::test]
fn up_and_down_move_between_the_sections(cx: &mut TestAppContext) {
    let (host, cx) = open_on(cx, Settings::default(), Section::Appearance);
    let section = |host: &Entity<Host>, cx: &mut VisualTestContext| host.read_with(cx, |h, _| SECTIONS[h.state.section]);
    // Through AI's four sub-pages too.
    cx.simulate_keystrokes("down down down down down down down");
    assert_eq!(section(&host, cx), Section::Sync);
    cx.simulate_keystrokes("up");
    assert_eq!(section(&host, cx), Section::AiLook);
    cx.simulate_keystrokes("up up up up up up up up");
    assert_eq!(section(&host, cx), Section::Appearance, "stops at the first");
    assert!(cx.debug_bounds("appearance-dark").is_some(), "General's settings are shown");
}

#[gpui::test]
fn there_is_one_entry_per_section_and_no_account_section_yet(cx: &mut TestAppContext) {
    let titles: Vec<&str> = SECTIONS.iter().map(|s| s.title()).collect();
    assert_eq!(titles, ["Appearance", "Editor", "Shortcuts", "Assistant", "What it may do", "Voice", "Look", "Sync", "Privacy", "Account", "About"]);
    let (_host, cx) = open_on(cx, Settings::default(), Section::Appearance);
    for s in SECTIONS {
        assert!(cx.debug_bounds(s.selector()).is_some(), "{}", s.title());
    }
}

#[gpui::test]
fn on_a_wide_window_the_sections_are_a_list_beside_the_settings(cx: &mut TestAppContext) {
    let (_host, cx) = open_on(cx, Settings::default(), Section::Appearance);
    assert!(cx.debug_bounds("settings-sections").is_some());
    assert!(cx.debug_bounds("settings-tabs").is_none());
    let card = cx.debug_bounds("settings-card").unwrap();
    assert_eq!(f32::from(card.size.width), 880.);
}

#[gpui::test]
fn below_640_the_sections_are_tabs_and_the_card_keeps_24_from_the_edges(cx: &mut TestAppContext) {
    let (host, cx) = host(cx, Settings::default(), 500., 520.);
    host.update_in(cx, |h, window, cx| open_settings(h, None, window, cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("settings-tabs").is_some());
    assert!(cx.debug_bounds("settings-sections").is_none());
    let card = cx.debug_bounds("settings-card").unwrap();
    assert!(f32::from(card.left()) >= 24. - 0.5, "{card:?}");
    assert!(f32::from(card.right()) <= 500. - 24. + 0.5, "{card:?}");
    assert!(f32::from(card.bottom()) <= 520. - 24. + 0.5, "{card:?}");
    // One tab per section as before, AI as one: Privacy is still where
    // it was, inside the card.
    for sel in ["settings-section-Appearance", "settings-section-Editor", "settings-section-Shortcuts", "settings-section-AI", "settings-section-Sync", "settings-section-Privacy"] {
        let b = cx.debug_bounds(sel).unwrap_or_else(|| panic!("{sel} is a tab"));
        assert!(b.right() <= card.right() + px(0.5), "{sel} is cut off: {b:?}");
    }
    for sel in ["settings-section-Account", "settings-section-About"] {
        assert!(cx.debug_bounds(sel).is_some(), "{sel} is a tab");
    }
    assert!(cx.debug_bounds(Section::AiMayDo.selector()).is_none(), "AI's pages only while AI is open");
    // A tab switches the section.
    click(cx, "settings-section-Privacy");
    assert!(cx.debug_bounds("setting-web-pictures").is_some());
    // AI opens Assistant, with its pages as a second row.
    click(cx, "settings-section-AI");
    assert_eq!(host.read_with(cx, |h, _| SECTIONS[h.state.section]), Section::Ai);
    click(cx, Section::AiVoice.selector());
    assert_eq!(host.read_with(cx, |h, _| SECTIONS[h.state.section]), Section::AiVoice);
}

#[gpui::test]
fn changing_the_appearance_saves_it_and_redraws_at_once(cx: &mut TestAppContext) {
    let (host, cx) = open_on(cx, Settings::default(), Section::Appearance);
    let before = host.read_with(cx, |h, _| h.renders);
    click(cx, "appearance-dark");
    assert_eq!(applied(&host, cx), [Change::Appearance(Appearance::Dark)]);
    assert!(host.read_with(cx, |h, _| h.renders) > before, "drawn again");
    assert_eq!(host.read_with(cx, |h, _| h.state.values.appearance), Appearance::Dark);
}

#[gpui::test]
fn a_switch_turns_its_setting_over(cx: &mut TestAppContext) {
    let (host, cx) = open_on(cx, Settings::default(), Section::Editor);
    click(cx, "setting-spelling");
    click(cx, "setting-vim");
    assert_eq!(applied(&host, cx), [Change::Spelling(false), Change::Vim(true)]);
    click(cx, "settings-section-Privacy");
    click(cx, "setting-web-pictures");
    assert_eq!(applied(&host, cx).last(), Some(&Change::WebPictures(false)));
}

/// "Rings in the accent colour", in AI.
#[gpui::test]
fn the_rings_switch_is_in_ai(cx: &mut TestAppContext) {
    let (host, cx) = open_on(cx, Settings::default(), Section::AiLook);
    // Down to the row.
    let card = cx.debug_bounds("settings-card").expect("Settings is open");
    cx.simulate_event(gpui::ScrollWheelEvent { position: card.center(), delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(-2000.))), ..Default::default() });
    cx.run_until_parked();
    click(cx, "setting-rings-accent");
    assert_eq!(applied(&host, cx), [Change::RingsAccent(true)]);
}

/// Below the fold of the card (Settings › AI is longer than the window):
/// scrolled down to, as he would.
pub(crate) fn down_to(cx: &mut VisualTestContext, selector: &'static str) {
    for _ in 0..40 {
        let Some(card) = cx.debug_bounds("settings-card") else { return };
        // Drawn, and inside the card: a row past its edge is clipped.
        if cx.debug_bounds(selector).is_some_and(|b| b.bottom() < card.bottom() - gpui::px(8.)) {
            return;
        }
        cx.simulate_event(gpui::ScrollWheelEvent { position: card.center(), delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(-60.))), ..Default::default() });
        cx.run_until_parked();
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
    }
}

/// "Show the AI's steps", in AI: one line, or the last three.
#[gpui::test]
fn the_steps_choice_is_in_ai(cx: &mut TestAppContext) {
    let (host, cx) = open_on(cx, Settings::default(), Section::AiLook);
    let card = cx.debug_bounds("settings-card").expect("Settings is open");
    cx.simulate_event(gpui::ScrollWheelEvent { position: card.center(), delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(-2000.))), ..Default::default() });
    cx.run_until_parked();
    // A frame drawn at the new scroll.
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    click(cx, "setting-steps-three");
    assert_eq!(applied(&host, cx), [Change::StepsLook(crate::live_steps::Look::LastThree)]);
}

/// "Fade menus and popovers", in Appearance.
#[gpui::test]
fn the_fades_switch_is_in_appearance(cx: &mut TestAppContext) {
    let (host, cx) = open_on(cx, Settings::default(), Section::Appearance);
    click(cx, "setting-fades");
    assert_eq!(applied(&host, cx), [Change::Fades(false)]);
}

#[gpui::test]
fn a_wrong_ollama_address_shows_an_error_under_test(cx: &mut TestAppContext) {
    let free = crate::test_ports::refused_port();
    let saved = Settings { ollama_host: format!("http://127.0.0.1:{free}"), ..Settings::default() };
    let (host, cx) = open_on(cx, saved, Section::Ai);
    assert!(cx.debug_bounds("ollama-error").is_none());
    click(cx, "ollama-test");
    cx.run_until_parked();
    let shown = host.read_with(cx, |h, _| match &h.state.ollama {
        OllamaTest::Failed(e) => e.clone(),
        other => panic!("{other:?}"),
    });
    assert!(shown.contains("Nothing is listening"), "{shown}");
    assert!(cx.debug_bounds("ollama-error").is_some());
    assert!(applied(&host, cx).is_empty(), "testing changes nothing");
}

#[gpui::test]
fn a_typed_value_is_checked_and_saved_on_return(cx: &mut TestAppContext) {
    let (host, cx) = open_on(cx, Settings::default(), Section::Sync);
    let type_in = |host: &Entity<Host>, cx: &mut VisualTestContext, text: &str| {
        host.update_in(cx, |h, window, cx| {
            let f = h.state.port_field.clone();
            f.update(cx, |f, cx| f.set_text(text, cx));
            window.focus(&f.focus_handle(cx), cx);
        });
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
    };
    type_in(&host, cx, "80");
    assert!(applied(&host, cx).is_empty());
    assert!(cx.debug_bounds("port-error").is_some());
    type_in(&host, cx, "48123");
    assert_eq!(applied(&host, cx), [Change::Port(48123)]);
    assert!(cx.debug_bounds("port-error").is_none());
    // The same value again: nothing to save.
    type_in(&host, cx, "48123");
    assert_eq!(applied(&host, cx).len(), 1);
}

#[gpui::test]
fn a_paired_phone_can_be_removed(cx: &mut TestAppContext) {
    let (host, cx) = open_on(cx, Settings::default(), Section::Sync);
    host.update(cx, |h, cx| {
        h.phones = vec![Phone { id: "dev-1".into(), name: "iPhone".into(), last_seen: "2 min ago".into() }];
        cx.notify();
    });
    cx.run_until_parked();
    // Asked first, with Cancel then Remove: Return presses the first
    // button and Escape the one called Cancel, so both keep it.
    let buttons = super::remove_phone_buttons();
    let labels: Vec<String> = buttons.iter().map(|b| b.label().to_string()).collect();
    assert_eq!(labels, ["Cancel", "Remove"]);
    assert!(!buttons[0].is_cancel(), "a gpui Cancel button gets Escape instead of Return");
    // Kept by the owner's choice (2026-12-23): with Full Keyboard Access
    // on, the alert's first focus is the last button that isn't
    // cancel-type, Remove, so Space removes. Said here, not fixed.
    let focus = buttons.iter().enumerate().rev().find(|(_, b)| !b.is_cancel()).map(|(i, _)| i).filter(|&i| i > 0);
    assert_eq!(focus.map(|i| labels[i].as_str()), Some("Remove"));
    for keep in [labels[0].clone(), "Cancel".into()] {
        click(cx, "phone-remove-0");
        let (q, detail) = cx.pending_prompt().expect("asked first");
        assert!(q.contains("\u{201C}iPhone\u{201D}") && detail.contains("pair it again"), "{q} / {detail}");
        cx.simulate_prompt_answer(&keep);
        cx.run_until_parked();
        assert!(host.read_with(cx, |h, _| h.removed.is_empty()), "{keep} removed it");
    }
    click(cx, "phone-remove-0");
    cx.simulate_prompt_answer("Remove");
    cx.run_until_parked();
    assert_eq!(host.read_with(cx, |h, _| h.removed.clone()), ["dev-1"]);
}

#[gpui::test]
fn the_edit_menu_works_in_a_focused_text_field(cx: &mut TestAppContext) {
    use crate::editor::{Copy, Cut, Paste, SelectAll, Undo};
    let (host, cx) = open_on(cx, Settings::default(), Section::Sync);
    let field = host.read_with(cx, |h, _| h.state.port_field.clone());
    host.update_in(cx, |_, window, cx| window.focus(&field.focus_handle(cx), cx));
    let text = |cx: &mut VisualTestContext| field.read_with(cx, |f, _| f.text().to_string());
    // The menu's items send the editor's actions, to whatever has the focus.
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("48123".into()));
    cx.dispatch_action(Paste);
    assert_eq!(text(cx), "48123");
    cx.dispatch_action(SelectAll);
    cx.dispatch_action(Copy);
    assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()).as_deref(), Some("48123"));
    cx.dispatch_action(Cut);
    assert_eq!(text(cx), "");
    cx.dispatch_action(Undo);
    assert_eq!(text(cx), "48123");
}

#[gpui::test]
fn the_editor_section_has_the_notes_look_and_the_settings_moved_from_general(cx: &mut TestAppContext) {
    let (host, cx) = open_on(cx, Settings::default(), Section::Appearance);
    for moved in ["setting-spelling", "setting-vim", "width-full"] {
        assert!(cx.debug_bounds(moved).is_none(), "{moved} isn't in Appearance");
    }
    click(cx, "settings-section-Editor");
    for id in ["text-size-larger", "font-serif", "spacing-relaxed", "width-full", "code-wrap", "setting-spelling", "setting-vim"] {
        assert!(cx.debug_bounds(id).is_some(), "{id} is in Editor");
    }
    for id in ["text-size-larger", "font-serif", "spacing-relaxed", "width-full", "code-wrap", "width-reading", "code-scroll"] {
        click(cx, id);
    }
    assert_eq!(
        applied(&host, cx),
        [
            Change::TextSize(TextSize::Larger),
            Change::BodyFont(BodyFont::Serif),
            Change::Spacing(Spacing::Relaxed),
            Change::FullWidth(true),
            Change::CodeWrap(true),
            Change::FullWidth(false),
            Change::CodeWrap(false),
        ]
    );
    let v = host.read_with(cx, |h, _| h.state.values.look);
    assert_eq!((v.size, v.font, v.spacing, v.code_wrap), (TextSize::Larger, BodyFont::Serif, Spacing::Relaxed, false));
}

#[gpui::test]
fn the_account_section_counts_the_usage_once_and_shows_dots_until_then(cx: &mut TestAppContext) {
    let (host, cx) = open_on(cx, Settings::default(), Section::Appearance);
    assert_eq!(host.read_with(cx, |h, _| h.counted), 0, "not counted before Account is shown");
    click(cx, "settings-section-Account");
    assert_eq!(host.read_with(cx, |h, _| h.counted), 1);
    assert!(cx.debug_bounds("usage-counting").is_some(), "… while counting");
    assert!(cx.debug_bounds("usage-notes").is_none());
    host.update(cx, |h, cx| {
        h.state.usage = UsageState::Counted(crate::account::Usage { notes: 1567, library_bytes: 48_600_000, pictures: 12, picture_bytes: 3_400_000, study_secs: 3900 });
        cx.notify();
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("usage-counting").is_none());
    for id in ["usage-notes", "usage-library", "usage-pictures", "usage-study"] {
        assert!(cx.debug_bounds(id).is_some(), "{id}");
    }
    // Away and back: not counted again while the card is open.
    click(cx, "settings-section-About");
    click(cx, "settings-section-Account");
    assert_eq!(host.read_with(cx, |h, _| h.counted), 1);
    // Opened again later: counted afresh.
    cx.simulate_keystrokes("escape");
    host.update_in(cx, |h, window, cx| open_settings(h, Some(Section::Account), window, cx));
    cx.run_until_parked();
    assert_eq!(host.read_with(cx, |h, _| h.counted), 2);
}

#[gpui::test]
fn sign_in_is_shown_but_does_nothing_until_accounts_exist(cx: &mut TestAppContext) {
    let (host, cx) = open_on(cx, Settings::default(), Section::Account);
    assert!(cx.debug_bounds("account-status").is_some());
    assert!(cx.debug_bounds("account-plan").is_some());
    assert!(cx.debug_bounds("account-ai").is_some());
    click(cx, "sign-in");
    assert!(is_open(&host, cx), "the card stays open");
    assert!(applied(&host, cx).is_empty(), "nothing happens");
}

#[gpui::test]
fn appearance_has_the_mode_a_card_per_theme_and_a_swatch_per_accent(cx: &mut TestAppContext) {
    let (host, cx) = open_on(cx, Settings::default(), Section::Appearance);
    for id in ["appearance-system", "appearance-light", "appearance-dark", "theme-default", "theme-studio", "theme-paper", "theme-ink"] {
        assert!(cx.debug_bounds(id).is_some(), "{id}");
    }
    for a in Accent::ALL {
        assert!(cx.debug_bounds(super::accent_id(a)).is_some(), "{a:?}");
    }
    click(cx, "theme-studio");
    click(cx, super::accent_id(Accent::Clay));
    click(cx, "theme-default");
    assert_eq!(applied(&host, cx), [Change::Theme(Theme::Studio), Change::Accent(Accent::Clay), Change::Theme(Theme::Default)]);
    let v = host.read_with(cx, |h, _| (h.state.values.theme, h.state.values.accent));
    assert_eq!(v, (Theme::Default, Accent::Clay));
}

#[gpui::test]
fn in_studio_the_settings_controls_are_32_points_tall_with_soft_corners(cx: &mut TestAppContext) {
    crate::theme::set_theme(Theme::Studio);
    let (_host, cx) = open_on(cx, Settings::default(), Section::About);
    let h = f32::from(cx.debug_bounds("back-up-button").expect("the button is drawn").size.height);
    crate::theme::set_theme(Theme::Default);
    assert_eq!(h, 32.);
}

#[gpui::test]
fn in_default_the_settings_controls_keep_their_size(cx: &mut TestAppContext) {
    crate::theme::set_theme(Theme::Default);
    let (_host, cx) = open_on(cx, Settings::default(), Section::About);
    let h = f32::from(cx.debug_bounds("back-up-button").expect("the button is drawn").size.height);
    // Sized by its padding (5 above and below, the border, one line of UI
    // text), not Studio's fixed 32: the app's one button (row 24).
    assert_eq!(crate::design::shape::control_h(), None);
    let line = f32::from(cx.update(|window, _| window.line_height()));
    let text = crate::design::shape::ui_text();
    assert!(h != 32. && h <= line.max(text * 1.6) + 12. + 0.5, "the button is sized by its padding: {h}");
}

#[gpui::test]
fn about_shows_the_apps_version(cx: &mut TestAppContext) {
    assert_eq!(super::version_text(), env!("CARGO_PKG_VERSION"));
    assert!(!super::version_text().is_empty());
    let (_host, cx) = open_on(cx, Settings::default(), Section::About);
    assert!(cx.debug_bounds("about-version").is_some(), "the version row is drawn");
}

#[gpui::test]
fn about_offers_a_newer_version_only_when_one_was_found(cx: &mut TestAppContext) {
    let (host, cx) = open_on(cx, Settings::default(), Section::About);
    assert!(cx.debug_bounds("about-update").is_none(), "nothing found, nothing offered");
    host.update(cx, |h, cx| {
        h.offer = Some(crate::update_check::Offer::Update {
            version: "0.2.0".into(),
            url: "https://example.org/a.dmg".into(),
            notes: "Faster sync.".into(),
        });
        cx.notify();
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("about-update").is_some());
    assert!(cx.debug_bounds("about-version").is_some());
}

#[test]
fn the_update_offer_says_what_to_do_without_alarm() {
    use crate::update_check::Offer;
    let (title, detail, url) = super::update_words(Offer::Unsupported { version: "0.5.0".into(), url: "https://example.org/a.dmg".into() });
    assert_eq!(title, "Update to version 0.5.0");
    assert_eq!(detail.as_deref(), Some("This version is no longer supported. Your notes are safe on this Mac."));
    assert_eq!(url, "https://example.org/a.dmg");
    let (title, detail, _) =
        super::update_words(Offer::Update { version: "0.2.0".into(), url: "https://example.org/a.dmg".into(), notes: String::new() });
    assert_eq!((title.as_str(), detail), ("Version 0.2.0 is available", None));
    // It opens the browser and asks nothing more: no "…".
    assert_eq!(super::DOWNLOAD, "Download");
}

/// "Purpleheart" sits on one line under its swatch, as the short names do
/// (it wrapped to "Purplehea / rt" in a 56pt column).
#[gpui::test]
fn a_long_accent_name_stays_on_one_line(cx: &mut TestAppContext) {
    let (_host, cx) = open_on(cx, Settings::default(), Section::Appearance);
    let long = cx.debug_bounds(accent_id(Accent::Purpleheart)).unwrap();
    let short = cx.debug_bounds(accent_id(Accent::Purple)).unwrap();
    assert_eq!(long.size.height, short.size.height, "one line, as Purple's");
    // Its column grows to the name, rather than holding it to 56.
    assert!(long.size.width > short.size.width, "{long:?} vs {short:?}");
}

/// The Theme setting's help line is the chosen theme's own.
#[gpui::test]
fn the_theme_help_is_the_chosen_themes(cx: &mut TestAppContext) {
    for t in Theme::ALL {
        let (_host, cx) = open_on(cx, Settings { theme: t, ..Settings::default() }, Section::Appearance);
        assert!(cx.debug_bounds(theme_help_id(t)).is_some(), "{t:?}'s line is shown");
        for other in Theme::ALL.into_iter().filter(|&o| o != t) {
            assert!(cx.debug_bounds(theme_help_id(other)).is_none(), "not {other:?}'s with {t:?} chosen");
        }
    }
    assert!(Theme::Paper.about().starts_with("Paper"));
    assert!(Theme::Default.about().starts_with("Classic"));
    assert!(Theme::Studio.about().starts_with("Studio"));
    assert!(Theme::Ink.about().starts_with("Ink"));
}

/// What goes where is said beside the switch, with Ollama too; "Ask" is
/// there but greyed until web search is on.
#[gpui::test]
fn web_search_says_what_goes_where(cx: &mut TestAppContext) {
    use super::{WEB_ABOUT, WEB_ABOUT_OLLAMA, WEB_ASK_ABOUT};
    for text in [WEB_ABOUT, WEB_ABOUT_OLLAMA] {
        for part in ["go to Anthropic", "words from your notes", "from this Mac", "internet address"] {
            assert!(text.contains(part), "{part}: {text}");
        }
    }
    assert!(WEB_ABOUT_OLLAMA.starts_with("Works with Claude only") && WEB_ABOUT.contains("not with Ollama"));
    assert!(WEB_ASK_ABOUT.contains("only if you click Search"));
    let (host, cx) = open_on(cx, Settings::default(), Section::AiMayDo);
    cx.simulate_resize(size(px(1000.), px(2000.)));
    cx.run_until_parked();
    assert!(cx.debug_bounds("setting-web-ask").is_some(), "greyed, not hidden");
    click(cx, "setting-web-ask");
    assert_eq!(applied(&host, cx), []);
    click(cx, "setting-web-search");
    click(cx, "setting-web-ask");
    assert_eq!(applied(&host, cx), [Change::WebSearch(true), Change::WebAsk(false)]);
}

/// Scrolls the card (down when `down`) until `id` is inside it.
#[cfg(feature = "openrouter")]
fn reach(cx: &mut VisualTestContext, id: &'static str, down: bool) {
    for _ in 0..60 {
        let card = cx.debug_bounds("settings-card").expect("Settings is open");
        if cx.debug_bounds(id).is_some_and(|b| b.top() > card.top() && b.bottom() < card.bottom()) {
            return;
        }
        let by = if down { -120. } else { 120. };
        cx.simulate_event(gpui::ScrollEvent { position: card.center(), delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(by))), ..Default::default() });
        cx.run_until_parked();
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
    }
    panic!("{id} never came into the card");
}

/// OpenRouter's row: the thinking level and "Cheapest host" are chosen
/// there.
#[cfg(feature = "openrouter")]
#[gpui::test]
fn openrouters_thinking_and_cheapest_host_are_chosen_in_its_row(cx: &mut TestAppContext) {
    let saved = Settings { provider: crate::app::Provider::OpenRouter, ..Settings::default() };
    let (host, cx) = open_on(cx, saved, Section::Ai);
    reach(cx, "openrouter-thinking-low", true);
    click(cx, "openrouter-thinking-low");
    reach(cx, "openrouter-cheapest", true);
    click(cx, "openrouter-cheapest");
    let got = applied(&host, cx);
    assert!(got.contains(&Change::OpenRouterThinking("low".into())), "{got:?}");
    assert!(got.contains(&Change::OpenRouterCheapest(true)), "{got:?}");
    reach(cx, "openrouter-thinking-own", false);
    click(cx, "openrouter-thinking-own");
    assert_eq!(applied(&host, cx).last(), Some(&Change::OpenRouterThinking(String::new())));
}
// ---- 2m: where Ollama's text goes ----

fn models(cloud: &[(&str, bool)]) -> OllamaTest {
    OllamaTest::Found(cloud.iter().map(|(n, c)| crate::settings::OllamaModel { name: n.to_string(), cloud: *c }).collect())
}

/// Only the cloud model is marked; choosing it says where the text goes,
/// choosing the other doesn't.
#[gpui::test]
fn a_cloud_model_is_marked_and_choosing_it_says_so(cx: &mut TestAppContext) {
    let (host, cx) = open_on(cx, Settings::default(), Section::Ai);
    host.update(cx, |h, cx| {
        h.state.ollama = models(&[("qwen3:8b", false), ("gpt-oss:120b-cloud", true)]);
        cx.notify();
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("ollama-cloud-0").is_none(), "the local one isn't marked");
    assert!(cx.debug_bounds("ollama-cloud-1").is_some(), "the cloud one is");
    click(cx, "ollama-model-0");
    assert_eq!(host.read_with(cx, |h, _| h.told_cloud), 0);
    click(cx, "ollama-model-1");
    assert_eq!(host.read_with(cx, |h, _| h.told_cloud), 1);
    assert_eq!(applied(&host, cx).last(), Some(&Change::OllamaModel("gpt-oss:120b-cloud".into())));
}

/// "On this Mac" only for the host itself.
#[test]
fn only_this_mac_is_on_this_mac() {
    use crate::settings_overlay::ollama_where;
    for h in ["http://localhost", "http://localhost:11434", "http://127.0.0.1", "http://127.0.0.1:11434", "http://[::1]", "http://[::1]:11434", "https://LOCALHOST:11434/"] {
        assert_eq!(ollama_where(h), "Ollama, on this Mac", "{h}");
    }
    for h in ["http://localhost.example.com", "http://127.0.0.1.example.com", "http://localhost@example.com", "http://localhost:x@example.com:11434", "http://10.0.0.2:11434", "http://studio.local:11434", "http://evil.com?@localhost", "http://evil.com#@localhost", "http://evil.com\\@localhost"] {
        assert_eq!(ollama_where(h), format!("Ollama, at {h}"), "{h}");
    }
}

/// The line about plain http shows for another computer only.
#[gpui::test]
fn plain_http_to_another_computer_is_said(cx: &mut TestAppContext) {
    for (saved, shown) in [("http://10.0.0.2:11434", true), ("https://ollama.example.com", false), ("http://127.0.0.1:11434", false), ("http://localhost.example.com", true)] {
        let (_, vcx) = open_on(cx, Settings { ollama_host: saved.into(), ..Settings::default() }, Section::Ai);
        assert_eq!(vcx.debug_bounds("ollama-plain-http").is_some(), shown, "{saved}");
    }
}

/// 2o: About has the licences; the button opens the bundle's file. Not
/// built into a bundle (a test or `cargo run`): it says where they are.
#[gpui::test]
fn about_opens_the_licences(cx: &mut TestAppContext) {
    let (host, cx) = open_on(cx, Settings::default(), Section::About);
    assert!(cx.debug_bounds("about-licences").is_some());
    assert!(cx.debug_bounds("show-licences").is_none(), "no file, no button");
    assert!(cx.debug_bounds("licences-missing").is_some());
    host.update(cx, |h, cx| {
        h.licences = Some("/Applications/Robora.app/Contents/Resources/Licences.txt".into());
        cx.notify();
    });
    cx.run_until_parked();
    click(cx, "show-licences");
    assert_eq!(host.read_with(cx, |h, _| h.opened.clone()), [std::path::PathBuf::from("/Applications/Robora.app/Contents/Resources/Licences.txt")]);
}

/// The file is looked for next to the app's binary, in its Resources.
#[test]
fn the_licences_are_in_the_bundle_s_resources() {
    let dir = std::env::temp_dir().join(format!("lsk-licences-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let exe = dir.join("Robora.app/Contents/MacOS/learning-skills-app");
    std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
    assert_eq!(super::bundled_licences(&exe), None, "not there: none");
    let res = dir.join("Robora.app/Contents/Resources");
    std::fs::create_dir_all(&res).unwrap();
    std::fs::write(res.join("Licences.txt"), "x").unwrap();
    assert_eq!(super::bundled_licences(&exe), Some(res.join("Licences.txt")));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A backup that failed: what happened and what to do; the raw error only
/// behind Copy Details (brand round 3).
#[gpui::test]
fn a_failed_backup_says_what_to_do_and_keeps_the_raw_error(cx: &mut TestAppContext) {
    let failed = super::Backup::failed("backup failed: No space left on device (os error 28)");
    let super::Backup::Failed { shown, .. } = &failed else { panic!("{failed:?}") };
    assert_eq!(shown, FULL);
    let (host, cx) = open_on(cx, Settings::default(), Section::About);
    host.update(cx, |h, cx| {
        h.state.backup = failed.clone();
        cx.notify();
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("backup-error").is_some());
    click(cx, "backup-copy-details");
    let copied = cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default();
    assert!(copied.contains("os error 28"), "{copied}");
}

const FULL: &str = "Couldn\u{2019}t back up, so nothing was copied. Check there\u{2019}s room on the disk, then try again.";
const AGAIN: &str = "Couldn\u{2019}t back up, so nothing was copied. Try again in a moment.";

/// The disk's action only for a full disk, in either of the ways it's
/// said (SQLite's, the system's); any other failure (two backups in the
/// same second, no permission) says to try again in a moment.
#[test]
fn a_failed_backup_gives_the_disk_action_only_for_a_full_disk() {
    let shown = |e: &str| match super::Backup::failed(e) {
        super::Backup::Failed { shown, details } => {
            assert!(details.contains(e), "{details}");
            shown
        }
        other => panic!("{other:?}"),
    };
    assert_eq!(shown("backup failed: No space left on device (os error 28)"), FULL);
    assert_eq!(shown("backup failed: database or disk is full"), FULL);
    assert_eq!(shown("/x/library.db.backup-20261222-1530 exists already; nothing was changed"), AGAIN);
    assert_eq!(shown("backup failed: Permission denied (os error 13)"), AGAIN);
    // The copy's time limit (backup-copy-bounded.md).
    assert_eq!(
        shown(learning_skills_store::BACKUP_KEPT_CHANGING),
        "Couldn\u{2019}t back up, because the library kept changing. Try again when nothing is syncing."
    );
}

/// "Drag Blocks to Move Them" in Editor, on by default; its switch turns
/// it off (block-drag-switch.md).
#[gpui::test]
fn the_block_drag_switch_is_in_editor_and_on_by_default(cx: &mut TestAppContext) {
    assert!(Settings::default().block_drag, "on by default");
    let (host, cx) = open_on(cx, Settings::default(), Section::Editor);
    click(cx, "setting-block-drag");
    assert_eq!(applied(&host, cx), [Change::BlockDrag(false)]);
}

/// The Space keys moved to Settings › Shortcuts (keys-page-and-q.md):
/// Editor has no list of them now, with Vim keys on or off.
#[gpui::test]
fn the_space_keys_are_listed_in_shortcuts_not_editor(cx: &mut TestAppContext) {
    let (_host, cx) = open_on(cx, Settings { vim: true, ..Settings::default() }, Section::Editor);
    assert!(cx.debug_bounds("setting-vim").is_some());
    assert!(cx.debug_bounds("leader-keys").is_none(), "moved to Shortcuts");
    assert!(cx.debug_bounds("shortcuts-group-Vim leader").is_none());
}

#[gpui::test]
fn without_vim_keys_there_is_no_list(cx: &mut TestAppContext) {
    let (_host, cx) = open_on(cx, Settings::default(), Section::Editor);
    assert!(cx.debug_bounds("setting-vim").is_some());
    assert!(cx.debug_bounds("leader-keys").is_none());
}

/// The smallest window the app allows (`main.rs`: `DOC_MIN_W` × 480).
const SMALLEST: (f32, f32) = (crate::app::DOC_MIN_W, 480.);

/// The owner, on 1019: "adding scroll to the settings page". At the
/// smallest window, every page scrolls to its end with the wheel: the end
/// comes inside the card, the sections stay put, and a page taller than
/// the card has the app's scroll bar.
#[gpui::test]
fn every_page_reaches_its_end_at_the_smallest_window(cx: &mut TestAppContext) {
    let (host, cx) = host(cx, Settings::default(), SMALLEST.0, SMALLEST.1);
    host.update_in(cx, |h, window, cx| open_settings(h, Some(Section::Appearance), window, cx));
    cx.run_until_parked();
    let mut cut = Vec::new();
    for (i, sec) in SECTIONS.iter().enumerate() {
        host.update(cx, |h, cx| select(h, i, cx));
        cx.run_until_parked();
        let sections = cx.debug_bounds("settings-sections").or_else(|| cx.debug_bounds("settings-tabs"));
        let mut at_end = false;
        for _ in 0..80 {
            let card = cx.debug_bounds("settings-card").expect("Settings is open");
            if cx.debug_bounds("settings-end").is_some_and(|b| b.bottom() <= card.bottom() && b.top() >= card.top()) {
                at_end = true;
                break;
            }
            cx.simulate_event(gpui::ScrollWheelEvent { position: card.center(), delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-200.))), ..Default::default() });
            cx.run_until_parked();
            cx.update(|window, _| window.refresh());
            cx.run_until_parked();
        }
        if !at_end {
            cut.push(sec.title());
        }
        let after = cx.debug_bounds("settings-sections").or_else(|| cx.debug_bounds("settings-tabs"));
        assert_eq!(sections.map(|b| b.origin), after.map(|b| b.origin), "{}: the sections stay put", sec.title());
    }
    assert!(cut.is_empty(), "the end can't be reached on: {cut:?}");
}

/// Page Down, End and Home scroll the page when it has the keys; another
/// page starts at its top.
#[gpui::test]
fn the_keys_scroll_the_page(cx: &mut TestAppContext) {
    let (host, cx) = host(cx, Settings::default(), SMALLEST.0, SMALLEST.1);
    host.update_in(cx, |h, window, cx| open_settings(h, Some(Section::Ai), window, cx));
    cx.run_until_parked();
    host.update_in(cx, |h, window, cx| window.focus(&h.settings().focus, cx));
    cx.run_until_parked();
    let top = |host: &Entity<Host>, cx: &mut VisualTestContext| host.read_with(cx, |h, _| -f32::from(h.settings().scroll.offset().y));
    let max = host.read_with(cx, |h, _| f32::from(h.settings().scroll.max_offset().y));
    assert!(max > 100., "AI is taller than the smallest card ({max})");
    cx.simulate_keystrokes("pagedown");
    cx.run_until_parked();
    let one = top(&host, cx);
    assert!(one > 100. && one < max + 1., "Page Down: a page ({one})");
    cx.simulate_keystrokes("end");
    cx.run_until_parked();
    assert!((top(&host, cx) - max).abs() < 1., "End: the end");
    cx.simulate_keystrokes("home");
    cx.run_until_parked();
    assert_eq!(top(&host, cx), 0., "Home: the top");
    cx.simulate_keystrokes("end down");
    cx.run_until_parked();
    assert_eq!(top(&host, cx), 0., "the next page starts at its top");
}

// ---- Settings A, step 1: the layout (settings-page-a.md) ----

/// The rows a page draws (`row` and `block` labels), in order.
fn rows_of(host: &Entity<Host>, cx: &mut VisualTestContext, sec: Section) -> Vec<String> {
    let i = SECTIONS.iter().position(|&s| s == sec).unwrap();
    host.update(cx, |h, cx| super::select(h, i, cx));
    cx.run_until_parked();
    super::SHOWN.with(|s| s.borrow_mut().clear());
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    super::SHOWN.with(|s| s.borrow().clone())
}

/// Today's AI page (3f06a28), with the default settings and no phone.
const AI_TODAY: [&str; 13] = [
    "Default provider",
    "Ollama address",
    "Ollama model",
    "What the assistant may change",
    "Let the assistant search the web",
    "Ask before each web search",
    "Let my iPhone use this Mac\u{2019}s AI",
    "Rings in the accent colour",
    "Show the AI\u{2019}s steps",
    "Speak replies to spoken questions",
    "Hold \u{2325}Space to",
    "Live sends after a pause of",
    "Spoken quiz",
];

/// Every page shows the settings it did, the AI page's now on its four
/// sub-pages, each in today's order: nothing added, lost or reworded.
#[gpui::test]
fn every_page_shows_the_same_settings_as_before(cx: &mut TestAppContext) {
    // The app's keys, as it runs: the Voice page names push-to-talk's.
    cx.update(|cx| cx.bind_keys(crate::app::workspace_keys(cx)));
    let (host, cx) = open_on(cx, Settings::default(), Section::Appearance);
    let want: [(Section, &[&str]); 11] = [
        (Section::Appearance, &["Mode", "Theme", "Accent", "Fade menus and popovers", "Smooth glide ends"]),
        (
            Section::Editor,
            &["Text size", "Font", "Line spacing", "Width", "Long code lines", "Check spelling", "Vim keys", "Drag Blocks to Move Them"],
        ),
        (Section::Shortcuts, &["Shortcuts"]),
        (Section::Ai, &AI_TODAY[0..3]),
        (Section::AiMayDo, &AI_TODAY[3..7]),
        (Section::AiVoice, &["Speak replies to spoken questions", "Hold \u{2325}Space to", "Live sends after a pause of", "Spoken quiz", "Speech language"]),
        (Section::AiLook, &AI_TODAY[7..9]),
        (Section::Sync, &["Sync with iPhone", "Port", "This Mac is called", "Paired iPhones"]),
        (
            Section::Privacy,
            &[
                "Load pictures from the web",
                "Dictation on this Mac only",
                "The AI\u{2019}s Undo list",
                #[cfg(feature = "openrouter")]
                "OpenRouter",
                "Web search",
                "YouTube",
                "Interactive pages",
                "Claude Code",
                "Copying",
                "Time Machine",
                "Backups",
            ],
        ),
        (Section::Account, &["Not signed in", "Plan", "Usage", "AI", "Account"]),
        (Section::About, &["Library", "Back up now", "Version", "Licences"]),
    ];
    assert_eq!(want.iter().map(|w| w.0).collect::<Vec<_>>(), SECTIONS.to_vec(), "every page, in the list's order");
    for (sec, rows) in want {
        assert_eq!(rows_of(&host, cx, sec), rows.to_vec(), "{}", sec.title());
    }
}

/// The AI section's sub-pages sit under "AI" in the list; picking "AI"
/// opens its first, Assistant.
#[gpui::test]
fn the_ai_section_has_four_sub_pages(cx: &mut TestAppContext) {
    let (host, cx) = open_on(cx, Settings::default(), Section::Appearance);
    let titles: Vec<&str> = [Section::Ai, Section::AiMayDo, Section::AiVoice, Section::AiLook].iter().map(|s| s.title()).collect();
    assert_eq!(titles, ["Assistant", "What it may do", "Voice", "Look"]);
    let ai = cx.debug_bounds("settings-section-AI").expect("AI in the list");
    let mut above = ai.bottom();
    for s in [Section::Ai, Section::AiMayDo, Section::AiVoice, Section::AiLook] {
        let b = cx.debug_bounds(s.selector()).unwrap_or_else(|| panic!("{} in the list", s.title()));
        assert!(b.top() >= above && b.left() > ai.left(), "{} is under AI, indented", s.title());
        above = b.bottom();
    }
    click(cx, "settings-section-AI");
    assert_eq!(host.read_with(cx, |h, _| SECTIONS[h.state.section]), Section::Ai);
}

/// Rows sit in rounded group boxes, and at the card's smallest size,
/// light and dark, no box is wider than the page.
#[gpui::test]
fn the_groups_fit_the_page_at_the_smallest_size(cx: &mut TestAppContext) {
    for appearance in [Appearance::Light, Appearance::Dark] {
        let (host, cx) = host(cx, Settings { appearance, ..Settings::default() }, SMALLEST.0, SMALLEST.1);
        host.update_in(cx, |h, window, cx| open_settings(h, Some(Section::Appearance), window, cx));
        cx.run_until_parked();
        let mut clipped = Vec::new();
        for (i, sec) in SECTIONS.iter().enumerate() {
            if *sec == Section::Shortcuts {
                continue;
            }
            host.update(cx, |h, cx| select(h, i, cx));
            cx.run_until_parked();
            let pane = cx.debug_bounds("settings-pane").expect("the page");
            assert!(cx.debug_bounds("settings-group-0").is_some(), "{}: its rows are in a group", sec.title());
            for n in 0..8 {
                let sel: &'static str = format!("settings-group-{n}").leak();
                if let Some(b) = cx.debug_bounds(sel)
                    && (b.left() < pane.left() || b.right() > pane.right() + px(0.5))
                {
                    clipped.push(format!("{} group {n}", sec.title()));
                }
            }
        }
        assert!(clipped.is_empty(), "{appearance:?}: cut at the sides: {clipped:?}");
    }
}

// ---- Settings A, step 2: search across settings (settings-page-a.md) ----

/// The frame a clicked match asks for, delivered as the Mac would (the
/// test platform has no frame loop): one must have been asked for.
fn next_frame(cx: &mut VisualTestContext) {
    let asked = cx.update(|window, cx| window.simulate_next_frame(cx));
    assert!(asked > 0, "the page asked for the frame that scrolls it");
    cx.run_until_parked();
}

/// Types `text` into the search on top of the sections.
fn search(host: &Entity<Host>, cx: &mut VisualTestContext, text: &str) {
    let field = host.read_with(cx, |h, _| h.state.search_field.clone());
    cx.update(|window, cx| {
        let f = field.read(cx).focus_handle(cx);
        window.focus(&f, cx);
    });
    cx.simulate_input(text);
    cx.run_until_parked();
}

fn hit(section: Section, label: &str) -> &'static str {
    format!("settings-hit-{}-{label}", section.title()).leak()
}

fn shown_section(host: &Entity<Host>, cx: &mut VisualTestContext) -> Section {
    host.read_with(cx, |h, _| SECTIONS[h.state.section])
}

/// Row `label` is drawn inside the page, not past its edges.
fn row_in_view(cx: &mut VisualTestContext, label: &str) -> bool {
    let pane = cx.debug_bounds("settings-pane").expect("the page");
    let sel: &'static str = format!("setting-row-{label}").leak();
    cx.debug_bounds(sel).is_some_and(|b| b.top() >= pane.top() - px(0.5) && b.bottom() <= pane.bottom() + px(0.5))
}

/// Every word must be somewhere in the setting's name, its explanation
/// or its section's name, any case; the words are marked where they are.
#[test]
fn every_word_is_found_in_a_name_an_explanation_or_a_section() {
    let e = |section, label: &str, about: Option<&str>| super::Entry { section, label: label.into(), about: about.map(Into::into) };
    let all = [
        e(Section::Privacy, "Speech language", Some("The language you speak to the mic in.")),
        e(Section::Editor, "Vim keys", None),
        e(Section::AiVoice, "Spoken quiz", Some("Asks you out loud.")),
    ];
    let labels = |q: &str| super::find(&all, q).iter().map(|h| all[h.entry].label.clone()).collect::<Vec<_>>();
    assert_eq!(labels("speech"), ["Speech language"]);
    assert_eq!(labels("SPEECH privacy"), ["Speech language"], "a section's name counts");
    assert_eq!(labels("mic"), ["Speech language"], "an explanation counts");
    assert_eq!(labels("ai loud"), ["Spoken quiz"], "AI's pages are AI's");
    assert!(labels("speech vim").is_empty(), "every word, not any");
    assert!(labels("  ").is_empty(), "nothing typed finds nothing");
    let found = super::find(&all, "lang speech");
    assert_eq!(found[0].label_marks, [0..6, 7..11], "both words marked in the name");
}

/// "speech" lists Speech language under its section, a click opens that
/// page with the row in view, and an empty search shows the sections
/// again.
#[gpui::test]
fn speech_finds_speech_language_and_a_click_opens_it(cx: &mut TestAppContext) {
    let (host, cx) = open_on(cx, Settings::default(), Section::Appearance);
    assert!(cx.debug_bounds("settings-search").is_some(), "the search on top of the sections");
    search(&host, cx, "speech");
    assert!(cx.debug_bounds("settings-sections").is_none(), "the matches instead of the sections");
    // On AI › Voice since step 7a.
    assert!(cx.debug_bounds("settings-results-Voice").is_some(), "grouped by section");
    click(cx, hit(Section::AiVoice, "Speech language"));
    assert_eq!(shown_section(&host, cx), Section::AiVoice);
    next_frame(cx);
    assert!(row_in_view(cx, "Speech language"));
    cx.simulate_keystrokes("cmd-a backspace");
    cx.run_until_parked();
    assert!(cx.debug_bounds("settings-sections").is_some(), "the sections again");
    assert!(cx.debug_bounds("settings-results").is_none());
}

/// A row far down its page is scrolled to.
#[gpui::test]
fn a_match_far_down_its_page_is_scrolled_into_view(cx: &mut TestAppContext) {
    let (host, cx) = host(cx, Settings::default(), 1000., 420.);
    host.update_in(cx, |h, window, cx| open_settings(h, Some(Section::Appearance), window, cx));
    cx.run_until_parked();
    search(&host, cx, "quiz");
    click(cx, hit(Section::AiVoice, "Spoken quiz"));
    assert_eq!(shown_section(&host, cx), Section::AiVoice);
    next_frame(cx);
    assert!(row_in_view(cx, "Spoken quiz"));
}

/// "key" finds Vim keys, and the Shortcuts page's own matches: a click
/// there opens Shortcuts searching for the same words.
#[gpui::test]
fn key_finds_vim_keys_and_links_into_shortcuts(cx: &mut TestAppContext) {
    let (host, cx) = open_on(cx, Settings::default(), Section::Appearance);
    search(&host, cx, "key");
    assert!(cx.debug_bounds(hit(Section::Editor, "Vim keys")).is_some());
    click(cx, "settings-hit-shortcuts");
    assert_eq!(shown_section(&host, cx), Section::Shortcuts);
    assert_eq!(host.read_with(cx, |h, cx| h.state.shortcuts_field.read(cx).text().to_string()), "key");
}

/// Nothing found says so.
#[gpui::test]
fn nothing_found_says_so(cx: &mut TestAppContext) {
    let (host, cx) = open_on(cx, Settings::default(), Section::Appearance);
    search(&host, cx, "zzqx");
    assert!(cx.debug_bounds("settings-results-none").is_some());
}

/// With OpenRouter chosen, "key" finds its key.
#[cfg(feature = "openrouter")]
#[gpui::test]
fn key_finds_the_openrouter_key(cx: &mut TestAppContext) {
    // Its model's name, on the Account page, is read from the library.
    let _dir = crate::persistence::TestDir::new("settings-search-openrouter");
    let saved = Settings { provider: crate::app::Provider::OpenRouter, ..Settings::default() };
    let (host, cx) = open_on(cx, saved, Section::Appearance);
    search(&host, cx, "key");
    assert!(cx.debug_bounds(hit(Section::Ai, "OpenRouter key")).is_some());
}

/// The list searched is made once for the settings as they are, not at
/// each frame (it draws every page), and again when a setting changes.
#[gpui::test]
fn the_search_list_is_made_once_per_change(cx: &mut TestAppContext) {
    let (host, cx) = open_on(cx, Settings::default(), Section::Appearance);
    search(&host, cx, "vim");
    let made = || super::INDEXED.with(|n| n.get());
    let once = made();
    assert!(once >= 1);
    for _ in 0..3 {
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
    }
    cx.simulate_input(" keys");
    cx.run_until_parked();
    assert_eq!(made(), once, "not again for frames or keys typed");
    host.update_in(cx, |h, window, cx| super::change(h, Change::Fades(false), window, cx));
    cx.run_until_parked();
    assert_eq!(made(), once + 1, "again once a setting changed");
}

// ---- Settings A, step 3: the keys (settings-page-a.md) ----

fn search_has_keys(host: &Entity<Host>, cx: &mut VisualTestContext) -> bool {
    let field = host.read_with(cx, |h, _| h.state.search_field.clone());
    cx.update(|window, cx| field.read(cx).focus_handle(cx).is_focused(window))
}

fn search_text(host: &Entity<Host>, cx: &mut VisualTestContext) -> String {
    host.read_with(cx, |h, cx| h.state.search_field.read(cx).text().to_string())
}

/// ⌘F puts the keys in the search, from the card or a field on a page.
#[gpui::test]
fn cmd_f_goes_to_the_search(cx: &mut TestAppContext) {
    let (host, cx) = open_on(cx, Settings::default(), Section::Appearance);
    assert!(!search_has_keys(&host, cx));
    cx.simulate_keystrokes("cmd-f");
    assert!(search_has_keys(&host, cx), "from the card");
    cx.simulate_input("vim");
    cx.run_until_parked();
    assert!(cx.debug_bounds("settings-results").is_some());
    // From a field on a page (Sync's port).
    host.update(cx, |h, cx| select(h, SECTIONS.iter().position(|s| *s == Section::Sync).unwrap(), cx));
    let port = host.read_with(cx, |h, _| h.state.port_field.clone());
    cx.update(|window, cx| {
        let f = port.read(cx).focus_handle(cx);
        window.focus(&f, cx);
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("cmd-f");
    assert!(search_has_keys(&host, cx), "from a field");
}

/// ↓ from AI's first page goes to its next one, not past AI.
#[gpui::test]
fn down_goes_through_ais_pages(cx: &mut TestAppContext) {
    let (host, cx) = open_on(cx, Settings::default(), Section::Ai);
    let section = |host: &Entity<Host>, cx: &mut VisualTestContext| host.read_with(cx, |h, _| SECTIONS[h.state.section]);
    for want in [Section::AiMayDo, Section::AiVoice, Section::AiLook, Section::Sync] {
        cx.simulate_keystrokes("down");
        assert_eq!(section(&host, cx), want);
    }
}

/// Esc clears the search first, and closes the card only when there's
/// nothing in it: from the search, and from the card.
#[gpui::test]
fn escape_clears_the_search_then_closes(cx: &mut TestAppContext) {
    let (host, cx) = open_on(cx, Settings::default(), Section::Appearance);
    search(&host, cx, "speech");
    cx.simulate_keystrokes("escape");
    assert!(is_open(&host, cx), "still open");
    assert_eq!(search_text(&host, cx), "", "cleared");
    assert!(cx.debug_bounds("settings-sections").is_some(), "the sections again");
    cx.simulate_keystrokes("escape");
    assert!(!is_open(&host, cx), "then closed");

    // With the keys on the card, not the search.
    host.update_in(cx, |h, window, cx| open_settings(h, Some(Section::Appearance), window, cx));
    cx.run_until_parked();
    search(&host, cx, "vim");
    let card = host.read_with(cx, |h, _| h.state.focus.clone());
    cx.update(|window, cx| window.focus(&card, cx));
    cx.run_until_parked();
    cx.simulate_keystrokes("escape");
    assert!(is_open(&host, cx));
    assert_eq!(search_text(&host, cx), "");
    cx.simulate_keystrokes("escape");
    assert!(!is_open(&host, cx));
}

/// A match's scroll to a row that isn't drawn is dropped when another page
/// is chosen or the card closes, not kept for a row of that name later.
#[gpui::test]
fn a_scroll_to_a_row_not_drawn_is_dropped(cx: &mut TestAppContext) {
    let (host, cx) = open_on(cx, Settings::default(), Section::Appearance);
    let pending = || super::GO_TO.with(|g| g.borrow().is_some());
    host.update(cx, |h, cx| super::go_to(h, 0, "No such row".into(), cx));
    cx.run_until_parked();
    assert!(pending(), "not drawn, so still waiting");
    host.update(cx, |h, cx| select(h, 1, cx));
    assert!(!pending(), "another page");
    host.update(cx, |h, cx| super::go_to(h, 0, "No such row".into(), cx));
    host.update_in(cx, super::close_settings);
    assert!(!pending(), "closed");
}

// ---- Settings A, step 4: the short lines and ⓘ (settings-page-a.md) ----

/// The short lines that say where text goes, and the lines kept as they
/// were because they warn, each still hold the words that say it: a
/// reword that drops one fails here.
#[test]
fn the_short_lines_still_say_where_text_goes() {
    use super::*;
    let pinned: &[(&str, &[&str])] = &[
        (SHORT_WEB, &["Anthropic", "words from your notes", "this Mac"]),
        (SHORT_WEB_OLLAMA, &["Claude only", "Anthropic", "words from your notes"]),
        (SHORT_IPHONE, &["Your iPhone", "this Mac", "notes", "locks", "5 minutes"]),
        (SHORT_LOCAL, &["this program", "can\u{2019}t see"]),
        (PICTURES_ABOUT, &["your IP address"]),
        (DICTATION_ABOUT, &["Apple"]),
        (crate::assistants::CLAUDE_TRAINING, &["training"]),
    ];
    for (line, words) in pinned {
        for w in *words {
            assert!(line.contains(w), "{w:?} is gone from {line:?}");
        }
    }
}

#[cfg(feature = "openrouter")]
#[test]
fn openrouters_short_lines_still_say_where_text_goes() {
    use super::openrouter_settings::{KEY_ABOUT, SHORT_LIMIT, SHORT_WORKS};
    for (line, words) in [(SHORT_WORKS, &["locked note", "keep nothing"][..]), (KEY_ABOUT, &["never saved"][..]), (SHORT_LIMIT, &["stops"][..])] {
        for w in words {
            assert!(line.contains(w), "{w:?} is gone from {line:?}");
        }
    }
}

/// Opens `key`'s ⓘ (scrolled to first) and gives the text it shows.
fn info_text(cx: &mut VisualTestContext, key: &str) -> String {
    let button: &'static str = format!("info-{key}").leak();
    click(cx, button);
    let pop: &'static str = format!("info-text-{key}").leak();
    assert!(cx.debug_bounds(pop).is_some(), "{key}'s ⓘ opens");
    super::INFO_SHOWN.with(|s| s.borrow().clone()).expect("its text")
}

/// Each setting shows its short line, and its ⓘ the whole text it had,
/// word for word.
#[gpui::test]
fn each_short_line_has_the_old_text_behind_its_info(cx: &mut TestAppContext) {
    use super::*;
    let shorts = |cx: &mut VisualTestContext| {
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        super::SHORTS.with(|s| s.borrow().clone())
    };
    let (host, cx) = open_on(cx, Settings::default(), Section::AiMayDo);
    host.update(cx, |h, _| h.phones = vec![super::Phone { id: "p".into(), name: "SYNC TEST phone".into(), last_seen: "today".into() }]);
    super::SHORTS.with(|s| s.borrow_mut().clear());
    let got = shorts(cx);
    assert!(got.contains(&("web", SHORT_WEB)), "{got:?}");
    assert!(got.contains(&("iphone", SHORT_IPHONE)), "{got:?}");
    assert_eq!(info_text(cx, "web"), WEB_ABOUT);
    cx.simulate_keystrokes("escape");
    assert_eq!(info_text(cx, "iphone"), IPHONE_ABOUT);

    let (_host, cx) = open_on(cx, Settings { provider: crate::app::Provider::Ollama, ..Settings::default() }, Section::AiMayDo);
    assert!(shorts(cx).contains(&("web", SHORT_WEB_OLLAMA)));
    assert_eq!(info_text(cx, "web"), WEB_ABOUT_OLLAMA);

    let (_host, cx) = open_on(cx, Settings::default(), Section::AiVoice);
    let got = shorts(cx);
    assert!(got.contains(&("speak", SHORT_SPEAK)) && got.contains(&("live-pause", SHORT_LIVE_PAUSE)), "{got:?}");
    assert_eq!(info_text(cx, "speak"), SPEAK_ABOUT);
    cx.simulate_keystrokes("escape");
    assert_eq!(info_text(cx, "live-pause"), LIVE_PAUSE_ABOUT);

    let (_host, cx) = open_on(cx, Settings { provider: crate::app::Provider::Local, ..Settings::default() }, Section::Ai);
    assert!(shorts(cx).contains(&("local", SHORT_LOCAL)));
    assert_eq!(info_text(cx, "local"), LOCAL_ABOUT);
}

/// Without a paired phone, the iPhone row keeps its one line ("Pair your
/// iPhone first"), with no ⓘ.
#[gpui::test]
fn the_iphone_row_without_a_phone_keeps_its_line(cx: &mut TestAppContext) {
    let (_host, cx) = open_on(cx, Settings::default(), Section::AiMayDo);
    assert!(cx.debug_bounds("info-iphone").is_none());
    assert!(cx.debug_bounds("info-web").is_some());
}

/// The ⓘ is reached with Tab, opened with Return, and Esc closes it
/// before anything else.
#[gpui::test]
fn the_info_is_reached_and_opened_by_keys(cx: &mut TestAppContext) {
    let (host, cx) = open_on(cx, Settings::default(), Section::AiVoice);
    cx.simulate_keystrokes("tab");
    let focused = |host: &Entity<Host>, cx: &mut VisualTestContext, key: &'static str| {
        let f = host.read_with(cx, |h, _| h.state.info_focus[key].clone());
        cx.update(|window, _| f.is_focused(window))
    };
    assert!(focused(&host, cx, "speak"), "Tab to the first ⓘ");
    cx.simulate_keystrokes("tab");
    assert!(focused(&host, cx, "live-pause"), "and the next");
    cx.simulate_keystrokes("shift-tab enter");
    assert!(cx.debug_bounds("info-text-speak").is_some(), "Return opens it");
    cx.simulate_keystrokes("escape");
    assert!(cx.debug_bounds("info-text-speak").is_none(), "Esc closes it");
    assert!(is_open(&host, cx), "and not the card");
    cx.simulate_keystrokes("space");
    assert!(cx.debug_bounds("info-text-speak").is_some(), "Space opens it too");
}

/// The words behind ⓘ are found by the search too.
#[gpui::test]
fn the_search_finds_words_behind_the_info(cx: &mut TestAppContext) {
    let (host, cx) = open_on(cx, Settings::default(), Section::Appearance);
    // In the whole line only: "in the Mac's own voice".
    search(&host, cx, "own voice");
    assert!(cx.debug_bounds(hit(Section::AiVoice, "Speak replies to spoken questions")).is_some());
}

/// OpenRouter's two: the price limit and what works, each with its old
/// text behind ⓘ.
#[cfg(feature = "openrouter")]
#[gpui::test]
fn openrouters_short_lines_have_the_old_text_behind_their_info(cx: &mut TestAppContext) {
    use super::openrouter_settings::{SHORT_LIMIT, SHORT_WORKS, WORKS_ABOUT};
    let saved = Settings { provider: crate::app::Provider::OpenRouter, ..Settings::default() };
    let (_host, cx) = open_on(cx, saved, Section::Ai);
    super::SHORTS.with(|s| s.borrow_mut().clear());
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    let got = super::SHORTS.with(|s| s.borrow().clone());
    assert!(got.contains(&("openrouter-limit", SHORT_LIMIT)) && got.contains(&("openrouter-works", SHORT_WORKS)), "{got:?}");
    assert_eq!(info_text(cx, "openrouter-limit"), crate::openrouter::LIMIT_ABOUT);
    cx.simulate_keystrokes("escape");
    assert_eq!(info_text(cx, "openrouter-works"), WORKS_ABOUT);
}

// ---- Settings A, step 5: the assistant cards (settings-page-a.md) ----

/// AI › Assistant starts with a card per assistant, in "Choose an
/// assistant"'s order, each with its line on where the text goes.
#[gpui::test]
fn each_assistant_is_a_card_saying_where_the_text_goes(cx: &mut TestAppContext) {
    let (_host, cx) = open_on(cx, Settings::default(), Section::Ai);
    let rows = crate::assistants::rows(Default::default());
    let mut left = f32::MIN;
    for r in &rows {
        let key = crate::assistants::key(r.provider);
        let card: &'static str = format!("provider-{key}").leak();
        let b = cx.debug_bounds(card).unwrap_or_else(|| panic!("{card}"));
        assert!(f32::from(b.left()) > left || f32::from(b.top()) > 0., "in order");
        left = f32::from(b.left());
        let goes: &'static str = format!("provider-goes-{key}").leak();
        let g = cx.debug_bounds(goes).unwrap_or_else(|| panic!("{goes}: where the text goes"));
        assert!(b.contains(&g.center()), "{goes} is on its card");
    }
}

/// A card sets `ai.provider` as the old choice did, and the rows under
/// the cards follow it: Claude's privacy line, this Mac's program's block.
/// Ollama's address stays, chosen or not (a chat can use Ollama while
/// another one is the default).
#[gpui::test]
fn a_card_picks_the_assistant_and_its_rows_follow(cx: &mut TestAppContext) {
    let (host, cx) = open_on(cx, Settings::default(), Section::Ai);
    assert!(cx.debug_bounds("provider-claude-privacy").is_some(), "Claude chosen: its privacy line");
    assert!(cx.debug_bounds("local-ai").is_none());
    click(cx, "provider-local");
    assert_eq!(applied(&host, cx), [Change::Provider(crate::app::Provider::Local)]);
    assert!(cx.debug_bounds("local-ai").is_some(), "its block, under the cards");
    assert!(cx.debug_bounds("provider-claude-privacy").is_none());
    click(cx, "provider-ollama");
    assert_eq!(applied(&host, cx).last(), Some(&Change::Provider(crate::app::Provider::Ollama)));
    assert!(cx.debug_bounds("local-ai").is_none());
    click(cx, "provider-claude");
    assert!(cx.debug_bounds("ollama-test").is_some(), "Ollama's address with Claude chosen too");
}

// ---- Settings A, step 6: the OpenRouter key's Check (settings-page-a.md) ----
// A made-up key against a server on this Mac: never OpenRouter, never a
// real key.

#[cfg(feature = "openrouter")]
mod key_check {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    const MADE_UP: &str = "sk-or-test-0000";

    /// A server answering one request with `status` and `body`, keeping
    /// its first line and its headers.
    fn stub(status: u16, body: &'static str) -> Arc<Mutex<Vec<String>>> {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}/api/v1", l.local_addr().unwrap());
        let got = Arc::new(Mutex::new(Vec::new()));
        let g = got.clone();
        std::thread::spawn(move || {
            if let Some(Ok(mut c)) = l.incoming().next() {
                let mut r = BufReader::new(c.try_clone().unwrap());
                let mut asked = String::new();
                loop {
                    let mut line = String::new();
                    if r.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                    asked += &line;
                }
                g.lock().unwrap().push(asked);
                let _ = write!(c, "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
            }
        });
        crate::openrouter::test_base::set(Some(base));
        got
    }

    fn opened(cx: &mut TestAppContext) -> (Entity<Host>, &mut VisualTestContext) {
        crate::openrouter::set_key(MADE_UP).unwrap();
        let saved = Settings { provider: crate::app::Provider::OpenRouter, ..Settings::default() };
        open_on(cx, saved, Section::Ai)
    }

    fn check_of(host: &Entity<Host>, cx: &mut VisualTestContext) -> super::super::openrouter_settings::KeyCheck {
        host.read_with(cx, |h, _| h.state.openrouter.check.clone())
    }

    /// No file in the test's folder holds the key.
    fn nowhere_on_disk(dir: &std::path::Path) {
        for e in walk(dir) {
            let bytes = std::fs::read(&e).unwrap_or_default();
            assert!(!String::from_utf8_lossy(&bytes).contains(MADE_UP), "the key is in {}", e.display());
        }
    }

    fn walk(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
        let mut out = Vec::new();
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() { out.extend(walk(&p)) } else { out.push(p) }
        }
        out
    }

    /// Check asks OpenRouter's free key endpoint once, and only it; then
    /// the row says "Key added ✓", with Remove, and never the key.
    #[gpui::test]
    fn check_asks_only_the_free_endpoint_and_says_added(cx: &mut TestAppContext) {
        let _one = crate::openrouter::tests::ONE_KEY.lock().unwrap_or_else(|e| e.into_inner());
        let dir = crate::persistence::TestDir::new("key-check-good");
        let got = stub(200, r#"{"data":{"label":"made up","usage":0}}"#);
        let (host, cx) = opened(cx);
        click(cx, "openrouter-key-check");
        cx.run_until_parked();
        assert_eq!(check_of(&host, cx), super::super::openrouter_settings::KeyCheck::Good);
        assert!(cx.debug_bounds("openrouter-key-checked").is_some(), "Key added ✓");
        assert!(cx.debug_bounds("openrouter-key-added").is_none(), "\u{2713} instead of the plain line");
        assert!(cx.debug_bounds("openrouter-key-remove").is_some());
        let asked = got.lock().unwrap().clone();
        assert_eq!(asked.len(), 1, "one call");
        assert!(asked[0].starts_with("GET /api/v1/key HTTP/1.1\r\n"), "{}", asked[0].lines().next().unwrap_or(""));
        assert!(asked[0].to_lowercase().contains(&format!("authorization: bearer {MADE_UP}")));
        nowhere_on_disk(&dir.0);
        crate::openrouter::test_base::set(None);
        crate::openrouter::forget_key();
    }

    /// A key OpenRouter refuses: the row says why, never with the key, and
    /// it can be checked again.
    #[gpui::test]
    fn a_refused_key_says_why(cx: &mut TestAppContext) {
        let _one = crate::openrouter::tests::ONE_KEY.lock().unwrap_or_else(|e| e.into_inner());
        let dir = crate::persistence::TestDir::new("key-check-refused");
        stub(401, r#"{"error":{"message":"No auth credentials found for sk-or-test-0000","code":401}}"#);
        let (host, cx) = opened(cx);
        click(cx, "openrouter-key-check");
        cx.run_until_parked();
        let super::super::openrouter_settings::KeyCheck::Failed(why) = check_of(&host, cx) else { panic!("{:?}", check_of(&host, cx)) };
        assert!(why.contains("didn\u{2019}t take this key"), "{why}");
        assert!(!why.contains(MADE_UP));
        assert!(cx.debug_bounds("openrouter-key-check-error").is_some());
        assert!(cx.debug_bounds("openrouter-key-check").is_some(), "Check again");
        nowhere_on_disk(&dir.0);
        crate::openrouter::test_base::set(None);
        crate::openrouter::forget_key();
    }

    /// Nothing answering: said so.
    #[gpui::test]
    fn no_answer_says_so(cx: &mut TestAppContext) {
        let _one = crate::openrouter::tests::ONE_KEY.lock().unwrap_or_else(|e| e.into_inner());
        let _dir = crate::persistence::TestDir::new("key-check-none");
        let port = crate::test_ports::refused_port();
        crate::openrouter::test_base::set(Some(format!("http://127.0.0.1:{port}/api/v1")));
        let (host, cx) = opened(cx);
        click(cx, "openrouter-key-check");
        cx.run_until_parked();
        let super::super::openrouter_settings::KeyCheck::Failed(why) = check_of(&host, cx) else { panic!("{:?}", check_of(&host, cx)) };
        assert!(why.contains("Couldn't reach OpenRouter"), "{why}");
        crate::openrouter::test_base::set(None);
        crate::openrouter::forget_key();
    }

    /// A server answering by the key asked with: `refused` gets 401 (after a
    /// while), any other 200. As many requests as come.
    fn stub_by_key(refused: &'static str) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        crate::openrouter::test_base::set(Some(format!("http://{}/api/v1", l.local_addr().unwrap())));
        std::thread::spawn(move || {
            for c in l.incoming() {
                let Ok(mut c) = c else { break };
                let mut r = BufReader::new(c.try_clone().unwrap());
                let mut asked = String::new();
                loop {
                    let mut line = String::new();
                    if r.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                    asked += &line;
                }
                let (status, body) = if asked.contains(refused) {
                    std::thread::sleep(std::time::Duration::from_millis(50));
                    (401, "{}")
                } else {
                    (200, "{}")
                };
                let _ = write!(c, "HTTP/1.1 {status} X\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
            }
        });
    }

    /// Check on one key, Remove, another key and Check before the first
    /// answer comes: only the second key's answer counts, whichever comes
    /// last.
    #[gpui::test(iterations = 20)]
    fn an_old_checks_answer_never_lands_on_a_new_key(cx: &mut TestAppContext) {
        use super::super::openrouter_settings::KeyCheck;
        let _one = crate::openrouter::tests::ONE_KEY.lock().unwrap_or_else(|e| e.into_inner());
        let _dir = crate::persistence::TestDir::new("key-check-race");
        stub_by_key("sk-or-test-1111");
        crate::openrouter::set_key("sk-or-test-1111").unwrap();
        let saved = Settings { provider: crate::app::Provider::OpenRouter, ..Settings::default() };
        let (host, cx) = open_on(cx, saved, Section::Ai);
        host.update(cx, |h, cx| {
            super::super::openrouter_settings::check(h, cx);
            // Remove, a new key, Check: before the first answer.
            crate::openrouter::forget_key();
            super::super::openrouter_settings::key_set(h);
            crate::openrouter::set_key(MADE_UP).unwrap();
            super::super::openrouter_settings::key_set(h);
            super::super::openrouter_settings::check(h, cx);
        });
        cx.run_until_parked();
        assert_eq!(check_of(&host, cx), KeyCheck::Good, "the new key's answer");
        crate::openrouter::test_base::set(None);
        crate::openrouter::forget_key();
    }

    /// No line of the key's row ever holds the key's last four characters:
    /// before Check, checked, refused (the owner's "shown only as Key added
    /// ✓", 2026-12-23).
    #[gpui::test]
    fn the_key_row_never_shows_the_keys_ending(cx: &mut TestAppContext) {
        use super::super::openrouter_settings::KEY_SAID;
        let _one = crate::openrouter::tests::ONE_KEY.lock().unwrap_or_else(|e| e.into_inner());
        let _dir = crate::persistence::TestDir::new("key-check-ending");
        let said = |cx: &mut VisualTestContext| {
            cx.update(|window, _| window.refresh());
            cx.run_until_parked();
            KEY_SAID.with(|k| std::mem::take(&mut *k.borrow_mut()))
        };
        let ok = |lines: &[String], state: &str| {
            assert!(!lines.is_empty(), "{state}: the row was drawn");
            for l in lines {
                assert!(!l.contains("7Q9Z"), "{state}: {l}");
            }
        };
        crate::openrouter::set_key("sk-or-test-7Q9Z").unwrap();
        let saved = Settings { provider: crate::app::Provider::OpenRouter, ..Settings::default() };
        let (_host, cx) = open_on(cx, saved, Section::Ai);
        let before = said(cx);
        ok(&before, "before Check");
        assert!(before.iter().any(|l| l == "Key added"), "{before:?}");
        stub(401, r#"{"error":{"message":"refused 7Q9Z"}}"#);
        click(cx, "openrouter-key-check");
        ok(&said(cx), "refused");
        stub(200, "{}");
        click(cx, "openrouter-key-check");
        let checked = said(cx);
        ok(&checked, "checked");
        assert!(checked.iter().any(|l| l == "Key added \u{2713}"), "{checked:?}");
        crate::openrouter::test_base::set(None);
        crate::openrouter::forget_key();
    }

    /// Removed while it's checked: the answer doesn't bring "Key added ✓"
    /// back; a new key starts unchecked.
    #[gpui::test]
    fn remove_and_a_new_key_start_unchecked(cx: &mut TestAppContext) {
        let _one = crate::openrouter::tests::ONE_KEY.lock().unwrap_or_else(|e| e.into_inner());
        let _dir = crate::persistence::TestDir::new("key-check-remove");
        stub(200, r#"{"data":{}}"#);
        let (host, cx) = opened(cx);
        click(cx, "openrouter-key-check");
        cx.run_until_parked();
        click(cx, "openrouter-key-remove");
        assert_eq!(check_of(&host, cx), super::super::openrouter_settings::KeyCheck::NotYet);
        assert!(crate::openrouter::key().is_none());
        crate::openrouter::test_base::set(None);
    }
}

// ---- Settings A, step 7a: Speech language to AI › Voice ----

/// Speech language is on AI › Voice now, not Privacy, and sets the same
/// stored value as before.
#[gpui::test]
fn speech_language_is_on_ai_voice(cx: &mut TestAppContext) {
    let (host, cx) = open_on(cx, Settings::default(), Section::Privacy);
    assert!(cx.debug_bounds("speech-language-nl").is_none(), "not on Privacy");
    host.update(cx, |h, cx| select(h, SECTIONS.iter().position(|s| *s == Section::AiVoice).unwrap(), cx));
    cx.run_until_parked();
    click(cx, "speech-language-nl");
    assert_eq!(applied(&host, cx), [Change::SpeechLanguage(crate::settings::SpeechLanguage::Nl)]);
    let saved = Settings::default().with(&Change::SpeechLanguage(crate::settings::SpeechLanguage::Nl));
    assert_eq!(saved.speech_language, crate::settings::SpeechLanguage::Nl);
}

// ---- Settings A, step 7c: Back up now to the top of About ----

/// About opens with a "Library" group: where the library is (Show in
/// Finder) and Back up now; then Robora's own rows.
#[gpui::test]
fn about_starts_with_the_library_and_back_up_now(cx: &mut TestAppContext) {
    let (host, cx) = open_on(cx, Settings::default(), Section::Appearance);
    super::HEADINGS.with(|h| h.borrow_mut().clear());
    assert_eq!(rows_of(&host, cx, Section::About), ["Library", "Back up now", "Version", "Licences"]);
    let headings = super::HEADINGS.with(|h| std::mem::take(&mut *h.borrow_mut()));
    assert_eq!(headings.iter().rev().take(2).rev().copied().collect::<Vec<_>>(), ["Library", "Robora"], "{headings:?}");
    let first = cx.debug_bounds("settings-group-0").expect("the first group");
    for sel in ["setting-row-Library", "setting-row-Back up now", "back-up-button"] {
        let b = cx.debug_bounds(sel).unwrap_or_else(|| panic!("{sel}"));
        assert!(first.contains(&b.origin), "{sel} in the Library group");
    }
    let second = cx.debug_bounds("settings-group-1").expect("Robora's group");
    assert!(second.contains(&cx.debug_bounds("setting-row-Version").unwrap().origin));
}

/// Back up now's words are as they were before the move (step 7c).
#[gpui::test]
fn back_up_nows_words_are_kept(cx: &mut TestAppContext) {
    let (host, cx) = open_on(cx, Settings::default(), Section::About);
    let mut said = |b: super::Backup| {
        host.update(cx, |h, cx| {
            h.state.backup = b;
            cx.notify();
        });
        super::BACKUP_SAID.with(|s| s.borrow_mut().clear());
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        super::BACKUP_SAID.with(|s| std::mem::take(&mut *s.borrow_mut()))
    };
    assert_eq!(said(super::Backup::Running), ["Backing up\u{2026}"]);
    assert_eq!(said(super::Backup::Done("library 2026-12-24 10.00.db".into())), ["Saved as library 2026-12-24 10.00.db"]);
    assert_eq!(said(super::Backup::failed("os error 28")), [FULL, "Copy Details"]);
    assert_eq!(said(super::Backup::failed("disk I/O error")), ["Couldn\u{2019}t back up, so nothing was copied. Try again in a moment.", "Copy Details"]);
}

// ---- scroll-views-settle (steps 2–3): the glide's end on Settings' page ----

mod glide_end {
    use super::*;
    use crate::design::pace::tests::tail::Frame;
    use crate::design::paced_scroll::tests::{assert_even, assert_raw, replay};

    /// Settings on Shortcuts, its longest page, from the top; his glide
    /// over the page.
    fn glide<'a>(cx: &'a mut TestAppContext, hz: f32, paced: bool, each: &mut dyn FnMut(&Entity<Host>, &mut VisualTestContext, f32)) -> (Entity<Host>, Vec<Frame>, &'a mut VisualTestContext) {
        let (host, cx) = host(cx, Settings::default(), 1100., 700.);
        host.update_in(cx, |h, window, cx| open_settings(h, Some(Section::Shortcuts), window, cx));
        cx.run_until_parked();
        let at = cx.debug_bounds("settings-pane").expect("the page").center();
        let h2 = host.clone();
        let top = move |cx: &mut VisualTestContext| h2.read_with(cx, |h, _| -f32::from(h.state.scroll.offset().y));
        let h3 = host.clone();
        let frames = replay(cx, at, hz, paced, &top, &mut |cx, ms| each(&h3, cx, ms));
        (host, frames, cx)
    }

    /// 1. His glide on Settings ends as evenly as a note's, at 120 and
    /// 60 Hz, exactly where the wheel stopped.
    #[gpui::test]
    fn settings_glide_ends_evenly_120(cx: &mut TestAppContext) {
        let (_, frames, _) = glide(cx, 120., true, &mut |_, _, _| {});
        assert_even(&frames, 120., "Settings");
    }

    #[gpui::test]
    fn settings_glide_ends_evenly_60(cx: &mut TestAppContext) {
        let (_, frames, _) = glide(cx, 60., true, &mut |_, _, _| {});
        assert_even(&frames, 60., "Settings");
    }

    /// 2. "Smooth glide ends" off: where the wheel put the page, every
    /// frame, as today; and that path is uneven, so test 1 tells them apart.
    #[gpui::test]
    fn settings_with_the_switch_off_is_todays_path(cx: &mut TestAppContext) {
        let (_, frames, _) = glide(cx, 120., false, &mut |_, _, _| {});
        assert_raw(&frames, "Settings, off");
        assert!(crate::design::pace::tests::tail::uneven(&frames).0 > 5, "raw is uneven");
    }

    /// 4. Another page picked during the tail wins: the follower stops,
    /// and the new page stays where it opened.
    #[gpui::test]
    fn another_page_during_the_tail_stops_it(cx: &mut TestAppContext) {
        let editor = SECTIONS.iter().position(|s| *s == Section::Editor).unwrap();
        let mut picked = None;
        let (host, frames, cx) = glide(cx, 120., true, &mut |host, cx, ms| {
            // In the tail: past the fingers and the fast part.
            if picked.is_none() && ms >= 900. {
                host.update(cx, |h, cx| select(h, editor, cx));
                picked = Some(ms);
            }
        });
        let from = picked.expect("picked in the replay");
        let after: Vec<f32> = frames.iter().filter(|f| f.ms >= from).map(|f| f.top).collect();
        assert!(after.iter().all(|t| *t == 0.), "the new page stays at its top: {after:?}");
        assert!(!host.read_with(cx, |h, _| h.state.pace.running()), "the follower stopped");
    }

    /// ↓ to the next page while a glide has barely moved this one (too
    /// little for the follower to see it as a jump): the rest of the glide
    /// doesn't move the new page.
    #[gpui::test]
    fn a_step_to_the_next_page_stops_the_glide(cx: &mut TestAppContext) {
        use crate::design::pace::TEST_PHASES;
        let (host, cx) = host(cx, Settings::default(), 1100., 700.);
        host.update_in(cx, |h, window, cx| open_settings(h, Some(Section::Appearance), window, cx));
        cx.run_until_parked();
        let at = cx.debug_bounds("settings-pane").expect("the page").center();
        crate::design::pace::set_on(true);
        cx.simulate_mouse_move(at, None, Modifiers::none());
        let event = |cx: &mut VisualTestContext, dy: f32| {
            cx.executor().advance_clock(std::time::Duration::from_millis(8));
            TEST_PHASES.set(Some((0, 4)));
            cx.simulate_event(gpui::ScrollEvent { position: at, delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(dy))), modifiers: Modifiers::none(), ..Default::default() });
            TEST_PHASES.set(None);
        };
        let frame = |cx: &mut VisualTestContext| {
            cx.update(|window, cx| {
                window.simulate_next_frame(cx);
                window.refresh();
            });
            cx.run_until_parked();
        };
        frame(cx);
        // The glide's first small step, not drawn yet: the page is still
        // at its top as ↓ comes.
        event(cx, -0.3);
        assert!(host.read_with(cx, |h, _| h.state.pace.running()), "the glide is the follower's");
        host.update(cx, |h, cx| super::super::step(h, 1, cx));
        frame(cx);
        for _ in 0..6 {
            event(cx, -2.);
            frame(cx);
        }
        crate::design::pace::set_on(false);
        assert_eq!(host.read_with(cx, |h, _| h.state.section), SECTIONS.iter().position(|s| *s == Section::Editor).unwrap());
        assert_eq!(host.read_with(cx, |h, _| -f32::from(h.state.scroll.offset().y)), 0., "the new page stays at its top");
    }
}

// ---- Settings A, step 7b: Smooth glide ends to Appearance ----

/// "Smooth glide ends" is on Appearance, under Motion, now that it covers
/// Settings and the AI panel too (2b); not on Editor. It sets the same
/// stored switch as before.
#[gpui::test]
fn smooth_glide_ends_is_on_appearance(cx: &mut TestAppContext) {
    let (host, cx) = open_on(cx, Settings::default(), Section::Editor);
    assert!(cx.debug_bounds("setting-paced-scroll").is_none(), "not on Editor");
    host.update(cx, |h, cx| select(h, SECTIONS.iter().position(|s| *s == Section::Appearance).unwrap(), cx));
    cx.run_until_parked();
    super::HEADINGS.with(|h| h.borrow_mut().clear());
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    let headings = super::HEADINGS.with(|h| std::mem::take(&mut *h.borrow_mut()));
    assert_eq!(headings, ["Theme and colours", "Motion"]);
    let motion = cx.debug_bounds("settings-group-1").expect("Motion");
    let row = cx.debug_bounds("setting-row-Smooth glide ends").expect("the row on Appearance");
    assert!(motion.contains(&row.origin), "in Motion");
    let on = Settings::default().paced_scroll;
    click(cx, "setting-paced-scroll");
    assert_eq!(applied(&host, cx), [Change::PacedScroll(!on)]);
}

#[test]
fn a_long_phone_name_is_cut_in_the_question() {
    assert_eq!(super::shown_name("  iPhone  "), "iPhone");
    let long = "é".repeat(200);
    let cut = super::shown_name(&long);
    assert_eq!(cut.chars().count(), 60);
    assert!(cut.ends_with('\u{2026}'));
    assert_eq!(super::shown_name(&"a".repeat(60)), "a".repeat(60));
}

/// Settings › Privacy says what the AI's Undo list keeps and where it
/// never goes (ai-undo-survives-restart.md).
#[gpui::test]
fn privacy_says_what_the_ai_undo_list_keeps(cx: &mut TestAppContext) {
    let (_host, cx) = open_on(cx, Settings::default(), Section::Privacy);
    down_to(cx, "privacy-ai-undo");
    assert!(cx.debug_bounds("privacy-ai-undo").is_some());
}

/// Settings › Privacy, "What goes where": each sentence is shown, in the
/// page's fourth group. OpenRouter's only in a build that has OpenRouter.
#[gpui::test]
fn privacy_says_what_goes_where(cx: &mut TestAppContext) {
    let (_host, cx) = open_on(cx, Settings::default(), Section::Privacy);
    super::HEADINGS.with(|h| h.borrow_mut().clear());
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    let headings = super::HEADINGS.with(|h| std::mem::take(&mut *h.borrow_mut()));
    assert_eq!(headings, ["Pictures", "Speech", "AI", "What goes where"]);
    for id in ["privacy-web", "privacy-youtube", "privacy-pages", "privacy-claude", "privacy-copy", "privacy-time-machine", "privacy-backups"] {
        down_to(cx, id);
        let row = cx.debug_bounds(id).unwrap_or_else(|| panic!("{id} isn't shown"));
        let group = cx.debug_bounds("settings-group-3").expect("the fourth group");
        assert!(group.contains(&row.origin), "{id} is under What goes where");
    }
    assert_eq!(cx.debug_bounds("privacy-openrouter").is_some(), cfg!(feature = "openrouter"), "OpenRouter's sentence only where OpenRouter is");
}

/// Claude Code's sentence is about this Mac's copy only: it mustn't read
/// as "nothing is kept anywhere".
#[test]
fn the_claude_code_sentence_is_about_this_macs_copy() {
    assert_eq!(super::GOES_WHERE_CLAUDE, "Claude Code on this Mac keeps no copy of the app\u{2019}s chats.");
}

/// The backups sentence takes its number from the store's `KEEP`.
#[test]
fn the_backups_sentence_says_how_many_are_kept() {
    let keep = learning_skills_store::backups::KEEP;
    assert_eq!(keep, 5);
    assert_eq!(super::goes_where_backups(), format!("The app keeps its last {keep} automatic backups. Backups you make yourself stay until you remove them."));
}

/// Settings › AI, Claude chosen: "What goes where" under its privacy line
/// opens Settings › Privacy. An assistant with no such line has no link.
#[gpui::test]
fn what_goes_where_on_the_ai_page_opens_privacy(cx: &mut TestAppContext) {
    let (host, cx) = open_on(cx, Settings::default(), Section::Ai);
    let (line, link) = (cx.debug_bounds("provider-claude-privacy").expect("Claude's line"), cx.debug_bounds("provider-what-goes-where").expect("the link"));
    assert!(link.top() >= line.bottom(), "under the line");
    click(cx, "provider-what-goes-where");
    assert_eq!(host.read_with(cx, |h, _| SECTIONS[h.state.section]), Section::Privacy);
    down_to(cx, "privacy-web");
    assert!(cx.debug_bounds("privacy-web").is_some(), "the page is shown");
    host.update(cx, |h, cx| select(h, SECTIONS.iter().position(|s| *s == Section::Ai).unwrap(), cx));
    cx.run_until_parked();
    click(cx, "provider-local");
    assert!(cx.debug_bounds("provider-what-goes-where").is_none(), "no line, no link");
}

/// OpenRouter chosen: its sentence where Claude's line shows for Claude,
/// and the same link under it.
#[cfg(feature = "openrouter")]
#[gpui::test]
fn openrouter_chosen_shows_its_sentence_and_the_link(cx: &mut TestAppContext) {
    let saved = Settings::default().with(&Change::Provider(crate::app::Provider::OpenRouter));
    let (host, cx) = open_on(cx, saved, Section::Ai);
    assert!(cx.debug_bounds("provider-claude-privacy").is_none());
    let (line, link) = (cx.debug_bounds("provider-openrouter-privacy").expect("OpenRouter's sentence"), cx.debug_bounds("provider-what-goes-where").expect("the link"));
    assert!(link.top() >= line.bottom(), "under the sentence");
    click(cx, "provider-what-goes-where");
    assert_eq!(host.read_with(cx, |h, _| SECTIONS[h.state.section]), Section::Privacy);
    down_to(cx, "privacy-openrouter");
    assert!(cx.debug_bounds("privacy-openrouter").is_some());
}
