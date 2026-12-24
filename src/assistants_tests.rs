//! "Choose an assistant" in the app (local-ai.md §4): a library with none
//! chosen, each way in without one, and the same order everywhere. A
//! temporary library each; nothing reaches a real program.

use super::{CHOOSE, Found};
use crate::agent_panel::Line;
use crate::app::{Provider, Workspace};
use crate::helper_check::CHOOSE_FIRST;
use gpui::{Entity, TestAppContext, VisualTestContext};

/// A brand-new library: the app's own first run says "none". The look and
/// the turn are taken first and let go last (`held_test_dir`).
fn guard(name: &str) -> impl Sized {
    let (look, turn) = (crate::design::theme_tests::hold_look(), crate::ai_ask::tests::turn());
    (crate::persistence::TestDir::new_library(&format!("assistants-{name}")), turn, look)
}

/// The app on a library whose saved assistant is `saved` (None: nothing saved).
fn open<'a>(cx: &'a mut TestAppContext, saved: Option<&str>) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    if let Some(s) = saved {
        crate::persistence::write_meta(crate::settings::AI_PROVIDER_KEY, s);
    }
    // Ollama and the AI on this Mac are never found: nothing answers here.
    crate::persistence::write_meta(crate::settings::AI_LOCAL_HOST_KEY, "");
    crate::persistence::write_meta(crate::settings::AI_OLLAMA_HOST_KEY, "http://127.0.0.1:9");
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(|window, cx| Workspace::new_in(window, cx));
    ws.update(cx, |ws, cx| {
        ws.agent_open = true;
        cx.notify();
    });
    cx.run_until_parked();
    (ws, cx)
}

fn click(cx: &mut VisualTestContext, s: &str) {
    let s: &'static str = Box::leak(s.to_string().into_boxed_str());
    let b = cx.debug_bounds(s).unwrap_or_else(|| panic!("{s} isn't drawn"));
    cx.simulate_click(b.center(), gpui::Modifiers::none());
    cx.run_until_parked();
}

fn top(cx: &mut VisualTestContext, s: &'static str) -> f32 {
    f32::from(cx.debug_bounds(s).unwrap_or_else(|| panic!("{s} isn't drawn")).top())
}

fn provider(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Provider {
    ws.read_with(cx, |ws, cx| ws.chat.read(cx).provider)
}

fn saved() -> Option<String> {
    crate::persistence::open().ok().and_then(|c| learning_skills_store::read_meta_in(&c, crate::settings::AI_PROVIDER_KEY))
}

/// A library of today, which never saved an assistant, opens with
/// Claude Code as before, and nothing is written for it.
#[gpui::test]
fn a_library_of_today_keeps_claude_code(cx: &mut TestAppContext) {
    let _g = guard("today");
    // Opened before, with a note of his: the welcome writes nothing.
    crate::persistence::write_meta(crate::welcome::META_KEY, "1");
    let (ws, cx) = open(cx, None);
    assert_eq!(provider(&ws, cx), Provider::Claude);
    assert!(cx.debug_bounds("agent-choose").is_none());
    assert_eq!(saved(), None);
}

/// None chosen: the panel lists them, on this Mac first, each group in
/// alphabetical order, and choosing one chooses it, saved.
#[gpui::test]
fn the_panel_asks_once_and_the_choice_is_saved(cx: &mut TestAppContext) {
    let _g = guard("panel");
    let (ws, cx) = open(cx, None);
    assert_eq!(provider(&ws, cx), Provider::Nobody);
    assert!(cx.debug_bounds("agent-choose").is_some(), "{CHOOSE}");
    let (local, ollama, claude) = (top(cx, "choose-local"), top(cx, "choose-ollama"), top(cx, "choose-claude"));
    assert!(local < ollama && ollama < claude, "{local} {ollama} {claude}");
    assert!(cx.debug_bounds("choose-claude-privacy").is_some(), "Claude Code's line about training");
    assert!(cx.debug_bounds("choose-claude-installed").is_none());
    click(cx, "choose-ollama");
    assert_eq!(provider(&ws, cx), Provider::Ollama);
    assert_eq!(saved().as_deref(), Some("ollama"));
    assert!(cx.debug_bounds("agent-choose").is_none(), "asked once");
}

/// "Installed" where it's found, and only there.
#[gpui::test]
fn installed_where_it_s_found(cx: &mut TestAppContext) {
    let _g = guard("installed");
    let (ws, cx) = open(cx, None);
    ws.update(cx, |ws, cx| {
        ws.assistants_found = Found { claude: true, ollama: false, local: true };
        cx.notify();
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("choose-claude-installed").is_some());
    assert!(cx.debug_bounds("choose-local-installed").is_some());
    assert!(cx.debug_bounds("choose-ollama-installed").is_none());
}

/// Send without a choice: nothing is sent, his text stays, and it says
/// what to do (once, however often he presses it).
#[gpui::test]
fn send_without_a_choice_says_what_to_do(cx: &mut TestAppContext) {
    let _g = guard("send");
    let (ws, cx) = open(cx, None);
    for _ in 0..2 {
        ws.update(cx, |ws, cx| ws.set_agent_text("Hello?", cx));
        ws.update_in(cx, |ws, window, cx| ws.send_agent_message(window, cx));
        cx.run_until_parked();
    }
    let log = ws.read_with(cx, |ws, cx| ws.chat.read(cx).agent_log.clone());
    assert!(matches!(log.as_slice(), [Line::Error(t)] if t == CHOOSE_FIRST), "{log:?}");
    assert_eq!(ws.read_with(cx, |ws, cx| ws.agent_text(cx)), "Hello?");
    assert!(!ws.read_with(cx, |ws, cx| ws.chat.read(cx).busy()));
    let blocked = ws.read_with(cx, |ws, _| crate::helper_check::shown(&ws.helper, Provider::Nobody).send_blocked());
    assert_eq!(blocked.as_deref(), Some(CHOOSE_FIRST), "Send is dimmed, with why");
    // Asked from elsewhere (a quiz, Ask About, a tool): no turn either.
    let r = ws.update(cx, |ws, cx| ws.chat.update(cx, |c, cx| c.start_about(Vec::new(), "x".into(), None, None, false, cx)));
    assert!(r.is_err());
}

/// Live without a choice: it doesn't start, and says what to do.
#[gpui::test]
fn live_without_a_choice_says_what_to_do(cx: &mut TestAppContext) {
    let _g = guard("live");
    let (ws, cx) = open(cx, None);
    ws.update_in(cx, |ws, window, cx| ws.toggle_live(window, cx));
    cx.run_until_parked();
    assert!(!ws.read_with(cx, |ws, _| ws.live_on));
    let log = ws.read_with(cx, |ws, cx| ws.chat.read(cx).agent_log.clone());
    assert!(matches!(log.as_slice(), [Line::Error(t)] if t == CHOOSE_FIRST), "{log:?}");
}

/// Settings › AI and the model menu: the same rows, the same order.
#[gpui::test]
fn settings_and_the_model_menu_have_the_same_order(cx: &mut TestAppContext) {
    let _g = guard("order");
    let (ws, cx) = open(cx, None);
    click(cx, "ai-model-chip");
    let (local, ollama, claude) = (top(cx, "ai-local-heading"), top(cx, "ai-ollama-heading"), top(cx, "ai-model-claude"));
    assert!(local < ollama && ollama < claude, "the menu: {local} {ollama} {claude}");
    ws.update(cx, |ws, cx| {
        ws.ai_header.models_menu = None;
        cx.notify();
    });
    ws.update_in(cx, |ws, window, cx| crate::settings_overlay::open_settings(ws, Some(crate::settings_overlay::Section::Ai), window, cx));
    cx.run_until_parked();
    let left = |cx: &mut VisualTestContext, s: &'static str| f32::from(cx.debug_bounds(s).unwrap_or_else(|| panic!("{s}")).left());
    let (local, ollama, claude) = (left(cx, "provider-local"), left(cx, "provider-ollama"), left(cx, "provider-claude"));
    assert!(local < ollama && ollama < claude, "Settings, in a row: {local} {ollama} {claude}");
    click(cx, "provider-claude");
    assert!(cx.debug_bounds("provider-claude-privacy").is_some(), "Claude Code's line about training");
    click(cx, "provider-local");
    assert_eq!(provider(&ws, cx), Provider::Local);
    assert_eq!(saved().as_deref(), Some("local"));
}
