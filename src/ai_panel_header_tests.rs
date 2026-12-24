//! The AI panel's header and model picker, on a temporary library
//! (`persistence::TestDir`): never the real one.

use super::{NEW_CHAT, OLLAMA_DOWN, chip_label, civil, history, title_of, when};
use crate::agent_panel::Line;
use crate::app::{Provider, Workspace};
use crate::persistence::ChatSummary;
use gpui::{Entity, TestAppContext, VisualTestContext};

fn chat(id: i64, title: &str, updated: i64) -> ChatSummary {
    ChatSummary { id, title: title.into(), created: updated, updated }
}

/// No name on its way.
fn saved(c: &ChatSummary) -> String {
    c.title.clone()
}

#[test]
fn the_title_is_the_chat_s_or_new_chat() {
    let chats = [chat(1, "Scales practice", 10), chat(2, "  ", 20)];
    assert_eq!(title_of(&chats, Some(1), saved), "Scales practice");
    assert_eq!(title_of(&chats, Some(2), saved), NEW_CHAT, "no title yet");
    assert_eq!(title_of(&chats, None, saved), NEW_CHAT, "not saved yet");
}

#[test]
fn the_history_is_newest_first_and_search_matches_every_word() {
    let chats = [chat(1, "Piano scales", 10), chat(2, "Chords on guitar", 30), chat(3, "Scales for the left hand", 20)];
    let ids = |q: &str| history(&chats, q, saved).iter().map(|c| c.id).collect::<Vec<_>>();
    assert_eq!(ids(""), [2, 3, 1]);
    assert_eq!(ids("scales"), [3, 1]);
    assert_eq!(ids("LEFT scales"), [3], "every word, case ignored");
    assert!(ids("violin").is_empty());
    // One shown as "New chat" is found by that, and by its saved title.
    let ids = |q: &str| history(&chats, q, |c| if c.id == 2 { NEW_CHAT.into() } else { saved(c) }).iter().map(|c| c.id).collect::<Vec<_>>();
    assert_eq!((ids("new"), ids("guitar")), (vec![2], vec![2]));
}

#[test]
fn when_says_today_yesterday_or_the_date() {
    let now = 1_766_000_000;
    let local = |t: i64| t + crate::sidebar::utc_offset(t);
    // Local midnight today, as the function sees it.
    let midnight = now - local(now).rem_euclid(86_400);
    assert_eq!(when(midnight + 14 * 3600 + 32 * 60, now), "Today 14:32");
    assert_eq!(when(midnight - 86_400 + 9 * 3600 + 5 * 60, now), "Yesterday 09:05");
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let label = |t: i64| {
        let (y, m, d) = civil(local(t).div_euclid(86_400));
        let (ny, _, _) = civil(local(now).div_euclid(86_400));
        let mon = MONTHS[(m - 1) as usize];
        if y == ny { format!("{d} {mon}") } else { format!("{d} {mon} {y}") }
    };
    let ten_days = midnight - 10 * 86_400 + 12 * 3600;
    assert_eq!(when(ten_days, now), label(ten_days));
    // 1 766 000 000 is in December 2025: ten days back is the same year.
    assert!(!when(ten_days, now).contains("2025"), "this year: no year");
    let last_year = midnight - 400 * 86_400;
    assert_eq!(when(last_year, now), label(last_year));
    assert!(when(last_year, now).ends_with(" 2024"), "another year: with it");
}

#[test]
fn the_calendar_date_of_a_day() {
    assert_eq!(civil(0), (1970, 1, 1));
    assert_eq!(civil(20_440), (2025, 12, 18));
    assert_eq!(civil(19_782), (2024, 2, 29), "a leap day");
}

#[test]
fn the_chip_names_claude_code_or_the_model() {
    assert_eq!(chip_label(Provider::Claude, "qwen3:8b"), "Claude Code");
    assert_eq!(chip_label(Provider::Ollama, "qwen3:8b"), "qwen3:8b");
}

// ---- in a window ----

fn open(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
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

fn click(cx: &mut VisualTestContext, selector: &str) {
    let s: &'static str = Box::leak(selector.to_string().into_boxed_str());
    let b = cx.debug_bounds(s).unwrap_or_else(|| panic!("{s} isn't drawn"));
    cx.simulate_click(b.center(), gpui::Modifiers::none());
    cx.run_until_parked();
}

fn drawn(cx: &mut VisualTestContext, selector: &str) -> bool {
    cx.debug_bounds(Box::leak(selector.to_string().into_boxed_str())).is_some()
}

/// Three saved chats, the last saved newest; the sidebar's list read.
fn three_chats(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> [i64; 3] {
    let line = |t: &str| vec![Line::User(t.into()), Line::Assistant("ok".into())];
    let a = crate::persistence::save_chat(None, "Oldest", &line("a")).unwrap();
    let b = crate::persistence::save_chat(None, "Middle", &line("b")).unwrap();
    let c = crate::persistence::save_chat(None, "Newest", &line("c")).unwrap();
    ws.update(cx, |ws, cx| ws.shared.update(cx, |s, cx| {
        s.chats = crate::persistence::list_chats();
        cx.notify();
    }));
    cx.run_until_parked();
    [a, b, c]
}

/// History lists the chats newest first, the current one ticked; a click
/// switches to it; + starts a new one.
#[gpui::test]
fn history_switches_chats_and_plus_starts_a_new_one(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ai-header-history");
    let (ws, cx) = open(cx);
    let [a, b, c] = three_chats(&ws, cx);
    click(cx, "ai-history");
    assert!(drawn(cx, "ai-history-menu"));
    let ys: Vec<f32> = [c, b, a].iter().map(|id| f32::from(cx.debug_bounds(Box::leak(format!("ai-history-{id}").into_boxed_str())).expect("listed").origin.y)).collect();
    assert!(ys[0] < ys[1] && ys[1] < ys[2], "newest first: {ys:?}");
    click(cx, &format!("ai-history-{b}"));
    assert!(!drawn(cx, "ai-history-menu"), "closed by the pick");
    assert_eq!(ws.read_with(cx, |ws, cx| ws.chat.read(cx).current_chat), Some(b));
    let title = ws.read_with(cx, |ws, cx| title_of(&ws.sh(cx).chats, ws.chat.read(cx).current_chat, saved));
    assert_eq!(title, "Middle", "the header names it");
    click(cx, "ai-new-chat");
    assert_eq!(ws.read_with(cx, |ws, cx| ws.chat.read(cx).current_chat), None, "a new chat, not saved until its first message");
}

/// Past 10 chats the history has a search field, and it narrows the list.
#[gpui::test]
fn past_ten_chats_the_history_can_be_searched(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ai-header-search");
    let (ws, cx) = open(cx);
    let mut ids = Vec::new();
    for i in 0..12 {
        let t = if i == 4 { "Violin bowing".to_string() } else { format!("Chat {i}") };
        ids.push(crate::persistence::save_chat(None, &t, &[Line::User("x".into())]).unwrap());
    }
    ws.update(cx, |ws, cx| ws.shared.update(cx, |s, cx| {
        s.chats = crate::persistence::list_chats();
        cx.notify();
    }));
    click(cx, "ai-history");
    ws.update(cx, |ws, cx| ws.ai_header.history_field.update(cx, |f, cx| f.set_text("violin", cx)));
    cx.run_until_parked();
    assert!(drawn(cx, &format!("ai-history-{}", ids[4])));
    assert!(!drawn(cx, &format!("ai-history-{}", ids[0])), "the others are filtered out");
}

/// The header is the same in two windows: one chat for the app.
#[gpui::test]
fn the_header_is_the_same_in_two_windows(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ai-header-two");
    let mut second = cx.clone();
    let (a, acx) = open(cx);
    let (b, bcx) = open(&mut second);
    let [_, mid, _] = three_chats(&a, acx);
    click(acx, "ai-history");
    click(acx, &format!("ai-history-{mid}"));
    bcx.run_until_parked();
    let title = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| title_of(&ws.sh(cx).chats, ws.chat.read(cx).current_chat, saved));
    assert_eq!(title(&a, acx), "Middle");
    assert_eq!(title(&b, bcx), "Middle");
    assert!(drawn(bcx, "ai-chat-title") && drawn(bcx, "ai-history") && drawn(bcx, "ai-new-chat"));
}

/// A double-click on the title renames the chat there (not in the
/// sidebar's row); Return keeps the new name.
#[gpui::test]
fn a_double_click_on_the_title_renames_the_chat_in_place(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ai-header-rename");
    let (ws, cx) = open(cx);
    let [_, _, c] = three_chats(&ws, cx);
    ws.update_in(cx, |ws, window, cx| ws.open_chat(c, window, cx));
    cx.run_until_parked();
    let at = cx.debug_bounds("ai-chat-title").unwrap().center();
    cx.simulate_event(gpui::MouseDownEvent { position: at, button: gpui::MouseButton::Left, modifiers: Default::default(), click_count: 2, first_mouse: false });
    cx.simulate_event(gpui::MouseUpEvent { position: at, button: gpui::MouseButton::Left, modifiers: Default::default(), click_count: 2 });
    cx.run_until_parked();
    assert_eq!(ws.read_with(cx, |ws, _| (ws.chat_renaming, ws.ai_header.renaming_here)), (Some(c), true));
    assert!(!drawn(cx, "ai-chat-title"), "the title is the field now");
    ws.update(cx, |ws, cx| ws.rename_field.update(cx, |f, cx| f.set_text("Renamed here", cx)));
    cx.simulate_keystrokes("enter");
    let title = ws.read_with(cx, |ws, cx| title_of(&ws.sh(cx).chats, Some(c), saved));
    assert_eq!(title, "Renamed here");
    assert!(crate::persistence::list_chats().iter().any(|s| s.id == c && s.title == "Renamed here"), "saved");
}

/// A fake Ollama that answers `GET /api/tags` with two models, as often
/// as it's asked; its address.
fn fake_ollama() -> String {
    fake_ollama_with(r#"{"models":[{"name":"qwen3:8b"},{"name":"llama3.2:3b"}]}"#)
}

/// A fake Ollama answering `/api/tags` with `body`.
fn fake_ollama_with(body: &'static str) -> String {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        use std::io::{Read, Write};
        for s in l.incoming() {
            let Ok(mut s) = s else { break };
            let mut buf = [0u8; 2048];
            let _ = s.read(&mut buf);
            let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
    format!("http://127.0.0.1:{port}")
}

/// The environment wins over what's saved: these tests choose the host.
fn env_is_set() -> bool {
    std::env::var("OLLAMA_HOST").is_ok() || std::env::var("OLLAMA_MODEL").is_ok()
}

/// Wait (really, the list comes from another thread) until `f` holds.
fn wait_for(cx: &mut VisualTestContext, mut f: impl FnMut(&mut VisualTestContext) -> bool) {
    let t = std::time::Instant::now();
    while !f(cx) {
        assert!(t.elapsed() < std::time::Duration::from_secs(10), "waited too long");
        std::thread::sleep(std::time::Duration::from_millis(20));
        cx.run_until_parked();
    }
}

/// The picker lists Ollama's models; choosing one is saved (a restart
/// reads it back) and the placeholder names it.
#[gpui::test]
fn the_picker_lists_ollama_s_models_and_the_choice_is_saved(cx: &mut TestAppContext) {
    if env_is_set() {
        return;
    }
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ai-header-models");
    crate::persistence::write_meta(crate::settings::AI_OLLAMA_HOST_KEY, &fake_ollama());
    let (ws, cx) = open(cx);
    assert!(drawn(cx, "ai-model-chip"));
    click(cx, "ai-model-chip");
    wait_for(cx, |cx| ws.read_with(cx, |ws, _| ws.ai_header.models.is_some()));
    assert_eq!(ws.read_with(cx, |ws, _| ws.ai_header.models.clone()), Some(Ok(vec![crate::settings::OllamaModel { name: "qwen3:8b".into(), cloud: false }, crate::settings::OllamaModel { name: "llama3.2:3b".into(), cloud: false }])));
    click(cx, "ai-model-llama3.2:3b");
    assert_eq!(ws.read_with(cx, |ws, cx| ws.chat.read(cx).provider), Provider::Ollama);
    assert_eq!(ws.read_with(cx, |ws, _| ws.ai_header.model.clone()), "llama3.2:3b", "the chip and the placeholder (\u{201C}Ask llama3.2:3b\u{2026}\u{201D}) name it");
    // As the next launch reads them.
    let s = crate::persistence::open().map(|c| crate::settings::Settings::load_in(&c)).unwrap();
    assert_eq!((s.provider, s.ollama_model.as_str()), (Provider::Ollama, "llama3.2:3b"));
    click(cx, "ai-model-chip");
    click(cx, "ai-model-claude");
    let s = crate::persistence::open().map(|c| crate::settings::Settings::load_in(&c)).unwrap();
    assert_eq!(s.provider, Provider::Claude);
}

/// Ollama not running: the picker says so, its models can't be chosen,
/// and a message sent to Ollama ends at once with an error.
#[gpui::test]
fn with_ollama_stopped_the_picker_says_so_and_sending_doesn_t_hang(cx: &mut TestAppContext) {
    if env_is_set() {
        return;
    }
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ai-header-down");
    let free = crate::test_ports::refused_port();
    crate::persistence::write_meta(crate::settings::AI_OLLAMA_HOST_KEY, &format!("http://127.0.0.1:{free}"));
    crate::persistence::write_meta(crate::settings::AI_PROVIDER_KEY, "ollama");
    let (ws, cx) = open(cx);
    click(cx, "ai-model-chip");
    wait_for(cx, |cx| ws.read_with(cx, |ws, _| ws.ai_header.models.is_some()));
    assert!(drawn(cx, "ai-models-down"), "\u{201C}{OLLAMA_DOWN}\u{201D}");
    click(cx, "ai-models-down");
    assert!(drawn(cx, "ai-models-menu"), "disabled: nothing happens");
    ws.update(cx, |ws, cx| {
        ws.ai_header.models_menu = None;
        ws.chat.update(cx, |c, _| c.provider = Provider::Ollama);
        ws.set_agent_text("Hello?", cx);
    });
    ws.update_in(cx, |ws, window, cx| ws.send_agent_message(window, cx));
    wait_for(cx, |cx| !ws.read_with(cx, |ws, cx| ws.chat.read(cx).busy()));
    let log = ws.read_with(cx, |ws, cx| ws.chat.read(cx).agent_log.clone());
    assert!(log.iter().any(|l| matches!(l, Line::Error(_))), "{log:?}");
}

/// The header's New Chat: the compose icon, not the tab row's + (that's
/// a new note), named "New Chat", and a click starts a new chat as before.
#[gpui::test]
fn new_chat_is_the_compose_icon_and_starts_a_new_chat(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ai-header-compose");
    let (ws, cx) = open(cx);
    assert_eq!(super::NEW_CHAT_ICON, "square-pen");
    assert_ne!(super::NEW_CHAT_ICON, "plus", "the + is the tab row's new note");
    let svg = gpui::AssetSource::load(&crate::design::icons::Assets, &format!("icons/{}.svg", super::NEW_CHAT_ICON)).unwrap().unwrap();
    assert!(String::from_utf8_lossy(&svg).contains("stroke-width=\"2\""), "drawn at the set's weight");
    assert_eq!(super::NEW_CHAT_LABEL, "New Chat");
    assert!(drawn(cx, "ai-new-chat"));
    let [a, _, _] = three_chats(&ws, cx);
    ws.update_in(cx, |ws, window, cx| ws.open_chat(a, window, cx));
    cx.run_until_parked();
    assert_eq!(ws.read_with(cx, |ws, cx| ws.chat.read(cx).current_chat), Some(a));
    click(cx, "ai-new-chat");
    assert_eq!(ws.read_with(cx, |ws, cx| ws.chat.read(cx).current_chat), None, "a new chat");
}

// ---- A chat's options (owner-fixes-526.md, D) ----

fn press(cx: &mut VisualTestContext, selector: &str, button: gpui::MouseButton) {
    let s: &'static str = Box::leak(selector.to_string().into_boxed_str());
    let at = cx.debug_bounds(s).unwrap_or_else(|| panic!("{s} isn't drawn")).center();
    cx.simulate_mouse_down(at, button, gpui::Modifiers::none());
    cx.simulate_mouse_up(at, button, gpui::Modifiers::none());
    cx.run_until_parked();
}

fn show(ws: &Entity<Workspace>, id: i64, cx: &mut VisualTestContext) {
    ws.update_in(cx, |ws, window, cx| ws.open_chat(id, window, cx));
    cx.run_until_parked();
}

fn width(ws: &Entity<Workspace>, w: f32, cx: &mut VisualTestContext) {
    ws.update_in(cx, |ws, window, cx| {
        ws.set_agent_width(w, window, false);
        cx.notify();
    });
    cx.run_until_parked();
}

const ITEMS: [&str; 3] = ["chat-menu-rename", "chat-menu-copy", "chat-menu-delete"];

/// Opens chat `id`'s menu from each of its four places.
fn places(ws: &Entity<Workspace>, id: i64, cx: &mut VisualTestContext) -> [(&'static str, Box<dyn Fn(&mut VisualTestContext)>); 4] {
    ws.update(cx, |ws, cx| {
        ws.sidebar_open = true;
        ws.set_sidebar_tab(crate::sidebar::SidebarTab::Chats, cx);
    });
    width(ws, 420., cx);
    [
        ("the header's dots", Box::new(|cx| press(cx, "ai-chat-options", gpui::MouseButton::Left))),
        ("the header's title", Box::new(|cx| press(cx, "ai-chat-title", gpui::MouseButton::Right))),
        ("the sidebar", Box::new(move |cx| press(cx, &format!("chat-row-{id}"), gpui::MouseButton::Right))),
        ("the history", Box::new(move |cx| {
            click(cx, "ai-history");
            press(cx, &format!("ai-history-{id}"), gpui::MouseButton::Right);
        })),
    ]
}

/// The same menu in all four places, and Delete asks in each: Cancel
/// keeps the chat.
#[gpui::test]
fn a_chats_menu_is_the_same_in_four_places_and_delete_asks_in_each(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ai-header-menu");
    let (ws, cx) = open(cx);
    let [a, _, _] = three_chats(&ws, cx);
    show(&ws, a, cx);
    for (place, open_menu) in places(&ws, a, cx) {
        open_menu(cx);
        let ys: Vec<f32> = ITEMS.iter().map(|i| f32::from(cx.debug_bounds(i).unwrap_or_else(|| panic!("{place}: no {i}")).origin.y)).collect();
        assert!(ys[0] < ys[1] && ys[1] < ys[2], "{place}: {ys:?}");
        assert!(!drawn(cx, "chat-menu-new"), "{place}: New Chat has its button");
        assert!(!drawn(cx, "ai-history-menu"), "{place}: one menu at a time");
        click(cx, "chat-menu-delete");
        let (msg, detail) = cx.pending_prompt().unwrap_or_else(|| panic!("{place}: it asks"));
        assert_eq!((msg.as_str(), detail.as_str()), ("Delete the chat \u{201C}Oldest\u{201D}?", "This can\u{2019}t be undone."), "{place}");
        cx.simulate_prompt_answer("Cancel");
        cx.run_until_parked();
        assert!(crate::persistence::list_chats().iter().any(|c| c.id == a), "{place}: Cancel keeps it");
        assert_eq!(ws.read_with(cx, |ws, cx| ws.chat.read(cx).current_chat), Some(a));
        assert!(!drawn(cx, "chat-menu-delete"), "{place}: closed");
    }
}

/// The open chat deleted from its header: an empty new chat, and the
/// others stay. Its ⋯ is off then: there's nothing to do with it.
#[gpui::test]
fn the_open_chat_deleted_leaves_a_new_one(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ai-header-delete");
    let (ws, cx) = open(cx);
    let [a, b, c] = three_chats(&ws, cx);
    show(&ws, b, cx);
    press(cx, "ai-chat-options", gpui::MouseButton::Left);
    click(cx, "chat-menu-delete");
    cx.simulate_prompt_answer("Delete");
    cx.run_until_parked();
    let mut left: Vec<i64> = crate::persistence::list_chats().iter().map(|c| c.id).collect();
    left.sort();
    assert_eq!(left, [a, c]);
    ws.read_with(cx, |ws, cx| {
        let chat = ws.chat.read(cx);
        assert!(chat.current_chat.is_none() && chat.agent_log.is_empty());
    });
    press(cx, "ai-chat-options", gpui::MouseButton::Left);
    assert!(!drawn(cx, "chat-menu-delete"), "off for an empty chat");
}

/// While its reply runs a chat isn't deleted; another one can be.
#[gpui::test]
fn delete_is_off_while_the_reply_runs(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ai-header-busy");
    let (ws, cx) = open(cx);
    let [a, b, _] = three_chats(&ws, cx);
    show(&ws, a, cx);
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, cx| {
        c.agent_streaming = true;
        cx.notify();
    }));
    cx.run_until_parked();
    press(cx, "ai-chat-options", gpui::MouseButton::Left);
    click(cx, "chat-menu-delete");
    assert!(!cx.has_pending_prompt() && drawn(cx, "chat-menu-delete"), "off: nothing happens");
    cx.simulate_keystrokes("escape");
    assert!(!drawn(cx, "chat-menu-delete"), "Esc closes it");
    click(cx, "ai-history");
    press(cx, &format!("ai-history-{b}"), gpui::MouseButton::Right);
    click(cx, "chat-menu-rename");
    assert_eq!(ws.read_with(cx, |ws, _| ws.chat_renaming), None, "it would have to be opened first");
    click(cx, "chat-menu-delete");
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Delete");
    cx.run_until_parked();
    assert!(!crate::persistence::list_chats().iter().any(|c| c.id == b));
    assert_eq!(ws.read_with(cx, |ws, cx| ws.chat.read(cx).current_chat), Some(a));
}

/// Rename: in the header from the panel (another chat is opened first),
/// in its row from the sidebar.
#[gpui::test]
fn rename_is_where_the_menu_was(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ai-header-menu-rename");
    let (ws, cx) = open(cx);
    let [a, b, _] = three_chats(&ws, cx);
    show(&ws, a, cx);
    let state = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| (ws.chat_renaming, ws.ai_header.renaming_here, ws.chat.read(cx).current_chat));
    for (place, open_menu) in places(&ws, a, cx) {
        open_menu(cx);
        click(cx, "chat-menu-rename");
        assert_eq!(state(&ws, cx), (Some(a), place != "the sidebar", Some(a)), "{place}");
        assert!(cx.debug_bounds("rename-input").is_some_and(|f| f.size.width > gpui::px(80.)), "{place}: room to type");
        ws.update(cx, |ws, cx| ws.rename_field.update(cx, |f, cx| f.set_text(place, cx)));
        cx.simulate_keystrokes("enter");
        assert!(crate::persistence::list_chats().iter().any(|c| c.id == a && c.title == place), "{place}: kept");
    }
    click(cx, "ai-history");
    press(cx, &format!("ai-history-{b}"), gpui::MouseButton::Right);
    click(cx, "chat-menu-rename");
    assert_eq!(state(&ws, cx), (Some(b), true, Some(b)), "another chat, opened");
    // In the narrowest panel too.
    width(&ws, crate::agent_panel::AGENT_MIN_W, cx);
    assert!(cx.debug_bounds("rename-input").is_some_and(|f| f.size.width > gpui::px(80.)));
}

/// Copy Chat: what was asked and answered, no steps and none of the app's
/// own lines; the same for a chat that isn't open.
#[gpui::test]
fn copy_chat_has_no_steps(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ai-header-copy");
    let (ws, cx) = open(cx);
    let [a, _, _] = three_chats(&ws, cx);
    let step = crate::live_steps::stored_line("search", None);
    let log = [
        Line::User("Which notes?".into()),
        Line::Assistant(String::new()),
        step,
        Line::Assistant("Two:\n\n- One\n- [[Two]]".into()),
        Line::Error("it broke".into()),
        Line::User("Thanks".into()),
    ];
    let id = crate::persistence::save_chat(None, "Steps", &log).unwrap();
    ws.update(cx, |ws, cx| ws.shared.update(cx, |s, cx| {
        s.chats = crate::persistence::list_chats();
        cx.notify();
    }));
    let want = "**You:**\n\nWhich notes?\n\n**Assistant:**\n\nTwo:\n\n- One\n- [[Two]]\n\n**You:**\n\nThanks";
    show(&ws, a, cx);
    for (place, open_menu) in places(&ws, id, cx) {
        if place.starts_with("the header") {
            show(&ws, id, cx);
        }
        open_menu(cx);
        click(cx, "chat-menu-copy");
        assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()).as_deref(), Some(want), "{place}");
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(String::new()));
        show(&ws, a, cx);
    }
}

/// What gives way, and in what order, as the header gets narrower.
#[test]
fn the_header_keeps_what_fits() {
    let _look = crate::design::theme_tests::hold_look();
    for live in [false, true] {
        let mut last = super::fit(700., live);
        assert!(last.title && last.new_chat && last.roomy && [last.live, last.mark, last.word] == [live; 3]);
        for w in (0..700).rev() {
            let p = super::fit(w as f32, live);
            for (was, is) in [(last.new_chat, p.new_chat), (last.live, p.live), (last.mark, p.mark), (last.word, p.word), (last.title, p.title)] {
                assert!(was || !is, "{w}: nothing comes back");
            }
            assert!(!p.title || p.new_chat, "the title goes first");
            assert!(!live || !p.title || p.word);
            assert!(!live || !p.new_chat || p.mark, "New Chat goes before the mark");
            last = p;
        }
    }
    // Three buttons are always there (the AI's, the history, the dots):
    // New Chat needs room for a fourth.
    use super::{BTN, GAP, PAD_TIGHT};
    let four = 4. * BTN + 3. * GAP + PAD_TIGHT;
    assert!(super::fit(four, false).new_chat && !super::fit(four - 1., false).new_chat, "New Chat from {four}pt");
}

/// At each width, with and without Live, and with a study session's chip:
/// every button is inside its part and clear of the window's own, none on
/// another, and New Chat is always somewhere.
#[gpui::test]
fn nothing_in_the_header_goes_under_the_windows_buttons(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ai-header-room");
    let (ws, cx) = open(cx);
    let [a, _, _] = three_chats(&ws, cx);
    show(&ws, a, cx);
    for live in [false, true] {
        for session in [false, true] {
            for w in [280., 320., 360., 420., 560.] {
                ws.update(cx, |ws, cx| {
                    ws.live_on = live;
                    ws.shared.update(cx, |s, _| s.active_session = session.then(|| crate::study::ActiveSession { id: 1, name: "SYNC TEST".into(), started: crate::persistence::now(), paused_at: None, paused_ms: 0, visited: Default::default() }));
                });
                width(&ws, w, cx);
                let at = format!("{w} live {live} session {session}");
                let end = cx.debug_bounds("session-chip").or(cx.debug_bounds("toggle-phone")).unwrap().left();
                let mut x = cx.debug_bounds("ai-strip").unwrap().left();
                for part in ["toggle-agent", "ai-history", "ai-chat-title", "agent-live-sign", "ai-live-badge", "ai-new-chat", "ai-chat-options"] {
                    let Some(b) = cx.debug_bounds(part) else {
                        assert!(!["toggle-agent", "ai-history", "ai-chat-options"].contains(&part), "{at}: no {part}");
                        continue;
                    };
                    assert!(b.left() >= x && b.right() <= end, "{at}: {part} {b:?} from {x:?} to {end:?}");
                    assert!(part != "ai-chat-title" || b.size.width >= gpui::px(40.), "{at}: a stray title");
                    x = b.right();
                }
                let button = drawn(cx, "ai-new-chat");
                press(cx, "ai-chat-options", gpui::MouseButton::Left);
                assert!(drawn(cx, "chat-menu-delete"), "{at}: the dots can be clicked");
                assert_eq!(drawn(cx, "chat-menu-new"), !button, "{at}: New Chat, in one place");
                click(cx, if button { "ai-new-chat" } else { "chat-menu-new" });
                assert_eq!(ws.read_with(cx, |ws, cx| ws.chat.read(cx).current_chat), None, "{at}");
                show(&ws, a, cx);
            }
        }
    }
}

/// 2m: a cloud model is marked in the picker, and choosing it says once,
/// in the chat, where the text goes; a local one says nothing.
#[gpui::test]
fn the_picker_marks_a_cloud_model_and_choosing_it_says_where_the_text_goes(cx: &mut TestAppContext) {
    if env_is_set() {
        return;
    }
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ai-header-cloud");
    let body = r#"{"models":[{"name":"qwen3:8b","model":"qwen3:8b"},{"name":"gpt-oss:120b-cloud","model":"gpt-oss:120b-cloud","remote_model":"gpt-oss:120b","remote_host":"https://ollama.com:443"}]}"#;
    crate::persistence::write_meta(crate::settings::AI_OLLAMA_HOST_KEY, &fake_ollama_with(body));
    let (ws, cx) = open(cx);
    let told = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| {
        ws.read_with(cx, |ws, cx| ws.chat.read(cx).agent_log.iter().filter(|l| matches!(l, Line::System(t) if t == crate::settings::OLLAMA_CLOUD_NOTICE)).count())
    };
    click(cx, "ai-model-chip");
    wait_for(cx, |cx| ws.read_with(cx, |ws, _| ws.ai_header.models.is_some()));
    assert!(!drawn(cx, "ai-model-qwen3:8b-hint"), "the local one isn't marked");
    assert!(drawn(cx, "ai-model-gpt-oss:120b-cloud-hint"), "the cloud one is");
    click(cx, "ai-model-qwen3:8b");
    assert_eq!(told(&ws, cx), 0);
    click(cx, "ai-model-chip");
    wait_for(cx, |cx| ws.read_with(cx, |ws, _| ws.ai_header.models.is_some()));
    click(cx, "ai-model-gpt-oss:120b-cloud");
    assert_eq!(told(&ws, cx), 1);
    // Chosen again: said once, not again.
    click(cx, "ai-model-chip");
    wait_for(cx, |cx| ws.read_with(cx, |ws, _| ws.ai_header.models.is_some()));
    click(cx, "ai-model-gpt-oss:120b-cloud");
    assert_eq!(told(&ws, cx), 1);
}

/// Whichever AI is chosen, the model picker sits in the composer, below
/// the title bar, not in it. (Whether the title bar names an AI isn't
/// checked here: 5b62430's old chip had no debug selector, so a test
/// can't see it.)
#[gpui::test]
fn the_model_picker_sits_below_the_title_bar(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ai-header-title-bar");
    let (ws, cx) = open(cx);
    for p in [Provider::Claude, Provider::Ollama] {
        ws.update(cx, |ws, cx| {
            ws.chat.update(cx, |c, _| c.provider = p);
            cx.notify();
        });
        cx.run_until_parked();
        let bar = cx.debug_bounds("title-bar").expect("the title bar is drawn");
        let chip = cx.debug_bounds("ai-model-chip").expect("the picker is drawn");
        assert!(chip.top() >= bar.bottom(), "{p:?}: the picker is below the title bar: {chip:?} {bar:?}");
    }
}

// ---- The AI's button travels with its panel (ai-button-in-its-header.md) ----

/// Closed, it's in the title row's right group, between Live and the right
/// panel's button; a click shows the panel and it's the header's first
/// button, left of the history; a click there hides the panel and it's
/// back where it was. One button, with the right panel open or closed.
#[gpui::test]
fn the_ai_button_travels_with_its_panel(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ai-header-door");
    let (ws, cx) = open(cx);
    let at = |cx: &mut VisualTestContext, s: &'static str| cx.debug_bounds(s).unwrap_or_else(|| panic!("{s} isn't drawn"));
    let near = |a: gpui::Pixels, b: gpui::Pixels| (a - b).abs() < gpui::px(0.5);
    let inside = |a: gpui::Bounds<gpui::Pixels>, b: gpui::Bounds<gpui::Pixels>| a.left() >= b.left() && a.right() <= b.right() && a.top() >= b.top() && a.bottom() <= b.bottom();
    let keys_in_field = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| ws.update_in(cx, |ws, window, cx| gpui::Focusable::focus_handle(ws.agent_field.read(cx), cx).is_focused(window));
    for right in [false, true] {
        ws.update_in(cx, |ws, window, cx| {
            if ws.agent_open {
                ws.toggle_agent(window, cx);
            }
            if ws.subtree_open != right {
                ws.toggle_subtree(window, cx);
            }
        });
        cx.run_until_parked();
        let window_w = cx.update(|window, _| window.viewport_size().width);

        // Closed: where it always was.
        let closed = at(cx, "toggle-agent");
        let (live, sub) = (at(cx, "toggle-live"), at(cx, "toggle-subtree"));
        assert!(!drawn(cx, "ai-strip") && inside(closed, at(cx, "title-panels")), "right {right}: closed, in the right group: {closed:?}");
        assert!(near(closed.left() - live.right(), gpui::px(4.)) && near(sub.left() - closed.right(), gpui::px(4.)), "right {right}: between Live and the right panel's: {live:?} {closed:?} {sub:?}");
        assert!(near(window_w - sub.right(), gpui::px(8.)), "right {right}: 8pt from the window's edge: {sub:?}");
        if right {
            assert!(closed.left() >= at(cx, "right-column").left(), "over the right panel");
        }

        // A click shows the panel: the header's first button now.
        click(cx, "toggle-agent");
        assert!(ws.read_with(cx, |ws, _| ws.agent_open) && keys_in_field(&ws, cx), "right {right}: shown, the keys in its field");
        let (open, history) = (at(cx, "toggle-agent"), at(cx, "ai-history"));
        assert!(inside(open, at(cx, "ai-strip")), "right {right}: open, in the header: {open:?}");
        assert!(near(history.left() - open.right(), gpui::px(4.)) && near(open.center().y, history.center().y), "right {right}: left of the history: {open:?} {history:?}");
        assert!(near(open.size.width, gpui::px(28.)) && near(open.size.height, gpui::px(28.)), "{open:?}");
        // The right-most never moves; Live closes up to it.
        let (live, sub) = (at(cx, "toggle-live"), at(cx, "toggle-subtree"));
        assert!(near(window_w - sub.right(), gpui::px(8.)) && near(sub.left() - live.right(), gpui::px(4.)), "right {right}: {live:?} {sub:?}");

        // A click there hides it: back where it was.
        click(cx, "toggle-agent");
        assert!(!ws.read_with(cx, |ws, _| ws.agent_open) && !keys_in_field(&ws, cx), "right {right}: hidden, the keys back");
        assert!(ws.update_in(cx, |ws, window, cx| ws.editor.read(cx).focus.is_focused(window)), "right {right}: the keys in the note");
        assert_eq!(at(cx, "toggle-agent"), closed, "right {right}: back in its place");
    }
}

/// Its tooltip's key is the one bound to Go to AI Panel, not typed by
/// hand; its words are the View menu's.
#[gpui::test]
fn the_ai_buttons_key_is_read_from_the_binding(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ai-header-door-key");
    let (_ws, cx) = open(cx);
    let drawn_key = |keys: &'static str| gpui::SharedString::from(crate::shortcuts::mac(&gpui::Keystroke::parse(keys).unwrap()));
    assert_eq!(cx.update(|_, cx| super::door_key(cx)), Some(drawn_key("cmd-j")));
    cx.update(|_, cx| {
        cx.clear_key_bindings();
        assert_eq!(super::door_key(cx), None, "no key: the words alone");
        cx.bind_keys([gpui::KeyBinding::new("cmd-shift-j", crate::app::FocusAgent, Some("Workspace"))]);
        assert_eq!(super::door_key(cx), Some(drawn_key("cmd-shift-j")), "bound again: the new key");
    });
    assert!(!include_str!("app.rs").contains(concat!("(\"AI panel\", ", "Some(")), "the title row no longer types the key");
    assert_eq!((super::door_label(false), super::door_label(true)), ("Show AI Panel", "Hide AI Panel"));
    assert_eq!(super::AI_ICON, "sparkles");
}
