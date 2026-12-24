//! The assistant names a chat (owner-fixes-526.md, E), in a whole
//! `Workspace` on a temporary library, with fake turns and fake names. No
//! test starts the real `claude`.

use super::{Line, PART, Who, clean, command, run, words_of};
use crate::agent_panel::ClaudeEvent;
use crate::app::Workspace;
use crate::chat::{ChildHandle, RunEvent};
use crate::persistence;
use gpui::{Entity, TestAppContext, VisualTestContext};
use std::path::Path;
use std::time::{Duration, Instant};

thread_local! {
    /// Naming is off in tests, unless a test wants it.
    pub(super) static SWITCH: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Every title drawn: the place, the window and the title.
    pub(super) static DRAWN: std::cell::RefCell<Vec<(&'static str, gpui::EntityId, String)>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn open(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    SWITCH.set(true);
    persistence::write_meta(crate::update_check::CHECKED_KEY, &persistence::now().to_string());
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

fn send(ws: &Entity<Workspace>, text: &str, cx: &mut VisualTestContext) -> async_channel::Sender<RunEvent> {
    let (tx, rx) = async_channel::unbounded();
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, _| c.fake_runs.push_back(rx)));
    ws.update_in(cx, |ws, window, cx| {
        ws.set_agent_text(text, cx);
        ws.send_agent_message(window, cx);
    });
    cx.run_until_parked();
    tx
}

/// `text` sent and answered with `reply`.
fn ask(ws: &Entity<Workspace>, text: &str, reply: &str, cx: &mut VisualTestContext) {
    let tx = send(ws, text, cx);
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::Delta(reply.into()))).unwrap();
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::Result { text: reply.into(), is_error: false, session: Some("s1".into()), resume_failed: false })).unwrap();
    tx.send_blocking(RunEvent::Done).unwrap();
    cx.run_until_parked();
}

type Asked = (String, async_channel::Sender<Option<String>>, Who);

/// The names asked for since the last look.
fn asked(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<Asked> {
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, _| std::mem::take(&mut c.fake_names)))
}

fn answer(a: &Asked, name: Option<&str>, cx: &mut VisualTestContext) {
    // Its receiver may be gone (thrown away).
    let _ = a.1.send_blocking(name.map(str::to_string));
    cx.run_until_parked();
}

fn titles() -> Vec<String> {
    persistence::list_chats().into_iter().map(|c| c.title).collect()
}

fn chat_id(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> i64 {
    ws.read_with(cx, |ws, cx| ws.chat.read(cx).current_chat.expect("saved"))
}

/// Named after the first answer, everywhere at once and in the database;
/// not again after the second. It isn't a turn, and holds nothing up.
#[gpui::test]
fn a_chat_is_named_after_its_first_answer_only(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = persistence::TestDir::new("name-first");
    let (ws, cx) = open(cx);
    ask(&ws, "how do I practise scales with both hands", "Start slowly.", cx);
    assert_eq!(titles(), ["how do I practise scales with both hands"], "until the name comes");
    let a = asked(&ws, cx);
    assert_eq!(a.len(), 1);
    ws.read_with(cx, |ws, cx| {
        let c = ws.chat.read(cx);
        assert!(!c.busy() && c.activity_line().is_none() && c.turns() == 1);
    });
    answer(&a[0], Some("\u{201C}Practising Scales Hands Together.\u{201D}\n"), cx);
    assert_eq!(titles(), ["Practising Scales Hands Together"]);
    let shown = ws.read_with(cx, |ws, cx| crate::ai_panel_header::title_of(&ws.sh(cx).chats, ws.chat.read(cx).current_chat, |c| ws.chat.read(cx).shown_title(c)));
    assert_eq!(shown, "Practising Scales Hands Together");
    ask(&ws, "and arpeggios?", "The same way.", cx);
    assert!(asked(&ws, cx).is_empty(), "once per chat");
    assert_eq!(titles(), ["Practising Scales Hands Together"], "kept as the chat is saved again");
}

/// Ollama's chats too, unless the turn failed.
#[gpui::test]
fn an_ollama_chat_is_named_too(cx: &mut TestAppContext) {
    use crate::ollama::OllamaEvent::{AssistantText, Done, Error};
    let _look = crate::design::theme_tests::hold_look();
    let _dir = persistence::TestDir::new("name-ollama");
    let (ws, cx) = open(cx);
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, _| c.provider = crate::app::Provider::Ollama));
    for (events, names) in [(vec![AssistantText("Slow".into()), Error("it broke".into()), Done(Vec::new())], 0), (vec![AssistantText("Slowly.".into()), Done(Vec::new())], 1)] {
        let (tx, rx) = async_channel::unbounded();
        events.into_iter().for_each(|e| tx.send_blocking(e).unwrap());
        ws.update_in(cx, |ws, window, cx| {
            ws.chat.update(cx, |c, _| c.fake_ollama.push_back(rx));
            ws.set_agent_text("scales", cx);
            ws.send_agent_message(window, cx);
        });
        cx.run_until_parked();
        assert_eq!(asked(&ws, cx).len(), names);
    }
}

/// The one that answered names the chat, not the one he has switched to
/// since: an Ollama chat, on his own Mac, isn't sent to Claude for a name,
/// and the other way round. The same for Ollama's model.
#[gpui::test]
fn the_provider_that_answered_names_the_chat(cx: &mut TestAppContext) {
    use crate::ollama::OllamaEvent::{AssistantText, Done};
    let _look = crate::design::theme_tests::hold_look();
    let _dir = persistence::TestDir::new("name-provider");
    let (ws, cx) = open(cx);
    persistence::write_meta(crate::settings::AI_OLLAMA_MODEL_KEY, "small-one");
    for switched in [false, true] {
        // Claude's answer.
        let tx = send(&ws, "scales", cx);
        tx.send_blocking(RunEvent::Claude(ClaudeEvent::Delta("Slowly.".into()))).unwrap();
        cx.run_until_parked();
        if switched {
            ws.update(cx, |ws, cx| ws.toggle_provider(cx));
        }
        tx.send_blocking(RunEvent::Claude(ClaudeEvent::Result { text: "Slowly.".into(), is_error: false, session: None, resume_failed: false })).unwrap();
        cx.run_until_parked();
        let who: Vec<Who> = asked(&ws, cx).into_iter().map(|a| a.2).collect();
        assert_eq!(who, [Who::Claude], "switched {switched}");

        // Ollama's.
        ws.update_in(cx, |ws, window, cx| ws.new_chat(window, cx));
        ws.update(cx, |ws, cx| ws.chat.update(cx, |c, _| c.provider = crate::app::Provider::Ollama));
        let (tx, rx) = async_channel::unbounded();
        ws.update_in(cx, |ws, window, cx| {
            ws.chat.update(cx, |c, _| c.fake_ollama.push_back(rx));
            ws.set_agent_text("chords", cx);
            ws.send_agent_message(window, cx);
        });
        tx.send_blocking(AssistantText("Three notes.".into())).unwrap();
        cx.run_until_parked();
        if switched {
            ws.update(cx, |ws, cx| ws.toggle_provider(cx));
            persistence::write_meta(crate::settings::AI_OLLAMA_MODEL_KEY, "another");
        }
        tx.send_blocking(Done(Vec::new())).unwrap();
        cx.run_until_parked();
        let who: Vec<Who> = asked(&ws, cx).into_iter().map(|a| a.2).collect();
        assert!(matches!(&who[..], [Who::Ollama { model, .. }] if model == "small-one"), "switched {switched}: {who:?}");
        ws.update_in(cx, |ws, window, cx| ws.new_chat(window, cx));
        ws.update(cx, |ws, cx| ws.chat.update(cx, |c, _| c.provider = crate::app::Provider::Claude));
    }
}

/// A spoken quiz's first message is the app's, not his: no name from it.
#[gpui::test]
fn a_quiz_isnt_named(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = persistence::TestDir::new("name-quiz");
    let (ws, cx) = open(cx);
    let (tx, rx) = async_channel::unbounded();
    ws.update(cx, |ws, cx| {
        ws.chat.update(cx, |c, _| c.fake_runs.push_back(rx));
        ws.start_quiz(cx);
    });
    cx.run_until_parked();
    assert!(ws.read_with(cx, |ws, cx| ws.chat.read(cx).quiz.is_some()), "it started");
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::Delta("First question?".into()))).unwrap();
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::Result { text: "First question?".into(), is_error: false, session: None, resume_failed: false })).unwrap();
    cx.run_until_parked();
    assert!(!ws.read_with(cx, |ws, cx| ws.chat.read(cx).agent_streaming), "answered");
    assert!(asked(&ws, cx).is_empty());
}

/// Switched off (as in tests, a throwaway run and the demo turn), nothing
/// is asked.
#[gpui::test]
fn switched_off_it_asks_nothing(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = persistence::TestDir::new("name-off");
    let (ws, cx) = open(cx);
    SWITCH.set(false);
    ask(&ws, "scales", "Slowly.", cx);
    assert!(asked(&ws, cx).is_empty());
}

/// A stopped or failed first turn: nothing; the next complete answer is
/// the first.
#[gpui::test]
fn a_stopped_or_failed_answer_names_nothing(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = persistence::TestDir::new("name-stopped");
    let (ws, cx) = open(cx);
    let tx = send(&ws, "scales", cx);
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::Delta("Start".into()))).unwrap();
    cx.run_until_parked();
    ws.update(cx, |ws, cx| _ = ws.stop_ai(cx));
    cx.run_until_parked();
    assert!(asked(&ws, cx).is_empty(), "stopped");
    let tx = send(&ws, "again", cx);
    tx.send_blocking(RunEvent::Err("it broke".into())).unwrap();
    tx.send_blocking(RunEvent::Done).unwrap();
    cx.run_until_parked();
    assert!(asked(&ws, cx).is_empty(), "failed");
    ask(&ws, "once more", "Slowly.", cx);
    assert_eq!(asked(&ws, cx).len(), 1);
}

/// His own name wins: given before the answer, or while the call runs. A
/// chat deleted meanwhile stays deleted.
#[gpui::test]
fn his_own_name_wins(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = persistence::TestDir::new("name-his");
    let (ws, cx) = open(cx);
    ask(&ws, "scales", "Slowly.", cx);
    let a = asked(&ws, cx);
    let id = chat_id(&ws, cx);
    persistence::rename_chat(id, "My scales").unwrap();
    answer(&a[0], Some("Practising Scales"), cx);
    assert_eq!(titles(), ["My scales"]);

    ws.update_in(cx, |ws, window, cx| ws.new_chat(window, cx));
    ask(&ws, "chords", "Three notes.", cx);
    let a = asked(&ws, cx);
    let id = chat_id(&ws, cx);
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, cx| c.delete_chat(id, cx)));
    answer(&a[0], Some("Basic Chords"), cx);
    assert_eq!(titles(), ["My scales"]);
}

/// New Chat and the next message don't wait for a name, and it lands on
/// its own chat.
#[gpui::test]
fn the_name_lands_on_its_own_chat(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = persistence::TestDir::new("name-own");
    let (ws, cx) = open(cx);
    ask(&ws, "scales", "Slowly.", cx);
    ws.update_in(cx, |ws, window, cx| ws.new_chat(window, cx));
    ask(&ws, "chords", "Three notes.", cx);
    let a = asked(&ws, cx);
    assert_eq!(a.len(), 2);
    answer(&a[1], Some("Basic Chords"), cx);
    answer(&a[0], Some("Practising Scales"), cx);
    let mut t = titles();
    t.sort();
    assert_eq!(t, ["Basic Chords", "Practising Scales"]);
}

/// A lock from AI during the call throws the name away; a chat that was
/// cut by one is never named.
#[gpui::test]
fn a_lock_throws_the_name_away(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = persistence::TestDir::new("name-lock");
    let (ws, cx) = open(cx);
    ask(&ws, "scales", "Slowly.", cx);
    let a = asked(&ws, cx);
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, _| c.cut_here()));
    answer(&a[0], Some("Practising Scales"), cx);
    assert_eq!(titles(), ["scales"]);

    ws.update_in(cx, |ws, window, cx| ws.new_chat(window, cx));
    let tx = send(&ws, "chords", cx);
    tx.send_blocking(RunEvent::Err("it broke".into())).unwrap();
    tx.send_blocking(RunEvent::Done).unwrap();
    cx.run_until_parked();
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, _| c.cut_here()));
    ask(&ws, "again", "Three notes.", cx);
    assert!(asked(&ws, cx).is_empty());
}

/// Only his words and the answer's start are sent: not the open note, and
/// no more than 500 characters of each.
#[gpui::test]
fn the_notes_text_isnt_sent(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = persistence::TestDir::new("name-sent");
    let (ws, cx) = open(cx);
    let note = "SYNC TEST secret words of the note";
    ws.update(cx, |ws, cx| ws.shared.update(cx, |s, _| {
        let id = ws.current.expect("a note is open");
        s.library.get_mut(id).unwrap().title = learning_skills_core::RichText::plain(note);
    }));
    let long = format!("{}END", "é".repeat(PART));
    ask(&ws, &long, &format!("{}TAIL", "ü".repeat(PART)), cx);
    let turn = ws.read_with(cx, |ws, cx| ws.chat.read(cx).prompts.last().cloned().unwrap());
    assert!(turn.contains(note), "the turn itself has it");
    let a = asked(&ws, cx);
    assert_eq!(a[0].0, super::prompt(&"é".repeat(PART), &"ü".repeat(PART)));
}

#[test]
fn only_a_chats_first_complete_answer_counts() {
    let u = |t: &str| Line::User(t.into());
    let r = |t: &str| Line::Assistant(t.into());
    let s = |t: &str| Line::System(t.into());
    let pair = |a: &str, b: &str| Some((a.to_string(), b.to_string()));
    assert_eq!(words_of(&[u("q"), r("a")]), pair("q", "a"));
    assert_eq!(words_of(&[u("q"), r("one"), s("step"), r("two")]), pair("q", "one\ntwo"), "around a step");
    assert_eq!(words_of(&[u("q"), r("a"), u("q2"), r("b")]), None, "the second");
    assert_eq!(words_of(&[u("q"), r("a"), s(crate::chat::STOPPED), u("q2"), r("b")]), pair("q", "b"));
    assert_eq!(words_of(&[u("q"), r("a"), Line::Error("e".into())]), None);
    assert_eq!(words_of(&[u("q"), r("")]), None);
    assert_eq!(words_of(&[]), None);
}

#[test]
fn a_bad_name_keeps_the_title() {
    for (said, name) in [
        ("Practising Scales", "Practising Scales"),
        ("  \"Practising  Scales.\"\n", "Practising Scales"),
        ("**Toonladders oefenen**", "Toonladders oefenen"),
        ("# Learning C#", "Learning C#"),
        ("Fotosynthese", "Fotosynthese"),
        ("音階の練習。", "音階の練習"),
    ] {
        assert_eq!(clean(said).as_deref(), Some(name), "{said:?}");
    }
    let long = "a".repeat(61);
    for bad in ["", "  \n", "\"\"", "...", "One\nTwo", "one two three four five six seven", &long, "See https://example.org now", "<b>Scales</b>", "a\u{202E}b", "[[A note]]"] {
        assert_eq!(clean(bad), None, "{bad:?}");
    }
}

/// The call can do nothing: no built-in tool, no MCP server, none of his
/// settings, no session kept.
#[test]
fn the_call_has_no_tools() {
    let cmd = command(Path::new("/bin/claude"), "hi", Path::new("/tmp"));
    let args: Vec<String> = cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
    let after = |k: &str| args.iter().position(|a| a == k).map(|i| args[i + 1].as_str());
    assert_eq!((after("-p"), after("--tools"), after("--model"), after("--setting-sources")), (Some("hi"), Some(""), Some("haiku"), Some("")));
    for flag in ["--strict-mcp-config", "--no-session-persistence", "--disable-slash-commands"] {
        assert!(args.iter().any(|a| a == flag), "{flag}");
    }
    for no in ["--mcp-config", "--allowedTools", "--allowed-tools", "--resume", "WebSearch", "bypass"] {
        assert!(!args.iter().any(|a| a == no || a.contains(no)), "{no}: {args:?}");
    }
    // Its one setting shuts it to other sessions (claude_lockdown_tests);
    // nothing in it allows anything.
    let s: serde_json::Value = serde_json::from_str(after("--settings").unwrap()).unwrap();
    assert!(s["permissions"].get("allow").is_none() && s["permissions"].get("ask").is_none(), "{s}");
}

/// A fake `claude`: its answer is read, an error is none, and one that
/// hangs is ended at the limit.
#[test]
fn a_call_that_fails_or_hangs_gives_no_name() {
    let sh = |script: &str| {
        let mut c = std::process::Command::new("/bin/sh");
        c.args(["-c", script]).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null());
        c
    };
    let go = |script: &str| run(sh(script), Duration::from_secs(5), &ChildHandle::default());
    assert_eq!(go(r#"echo '{"is_error":false,"result":"Scales"}'"#).as_deref(), Some("Scales"));
    assert_eq!(go(r#"echo '{"is_error":true,"result":"Not logged in"}'"#), None);
    assert_eq!(go(r#"echo '{"result":"Scales"}'; exit 1"#), None);
    assert_eq!(go("echo Scales"), None);
    let t = Instant::now();
    let child = ChildHandle::default();
    assert_eq!(run(sh("exec sleep 30"), Duration::from_millis(200), &child), None);
    assert!(t.elapsed() < Duration::from_secs(5), "ended at its limit");
}

/// Cancelled before it starts, `claude` never does: a lock can come while
/// the app still looks for it.
#[test]
fn a_call_cancelled_before_it_starts_never_starts() {
    let file = std::env::temp_dir().join(format!("lsk-name-cancel-{}", std::process::id()));
    let mut cmd = std::process::Command::new("/bin/sh");
    cmd.args(["-c", &format!("echo ran > '{}'; echo '{{\"result\":\"Scales\"}}'", file.display())]).stdout(std::process::Stdio::piped());
    let _ = std::fs::remove_file(&file);
    let child = ChildHandle::default();
    child.kill();
    assert_eq!(run(cmd, Duration::from_secs(5), &child), None);
    assert!(!file.exists(), "it never ran");
}

/// Ollama: only a model that's loaded is asked, and nothing once it's
/// cancelled.
#[test]
fn ollama_is_asked_only_if_the_model_is_loaded() {
    use std::io::{Read, Write};
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let host = format!("http://{}", l.local_addr().unwrap());
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let log = seen.clone();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { break };
            // The headers, then as much of the body as they say.
            let (mut got, mut buf) = (Vec::new(), [0u8; 4096]);
            loop {
                let n = s.read(&mut buf).unwrap_or(0);
                got.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&got).into_owned();
                let need = text.to_lowercase().split("content-length: ").nth(1).and_then(|t| t.split("\r\n").next()?.parse::<usize>().ok()).unwrap_or(0);
                if n == 0 || text.split_once("\r\n\r\n").is_some_and(|(_, b)| b.len() >= need) {
                    break;
                }
            }
            let text = String::from_utf8_lossy(&got).into_owned();
            let body = if text.starts_with("GET /api/ps") { r#"{"models":[{"name":"qwen3:8b"}]}"# } else { r#"{"message":{"content":"Scales"}}"# };
            log.lock().unwrap().push(text);
            let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
    let limit = Duration::from_secs(10);
    assert_eq!(super::ask_ollama(&host, "llama3.2:3b", "x", limit, &ChildHandle::default()), None);
    assert!(seen.lock().unwrap().iter().all(|r| !r.contains("/api/chat")), "not loaded: not asked");
    let cancelled = ChildHandle::default();
    cancelled.kill();
    assert_eq!(super::ask_ollama(&host, "qwen3:8b", "x", limit, &cancelled), None);
    assert!(seen.lock().unwrap().iter().all(|r| !r.contains("/api/chat")), "cancelled: not asked");
    assert_eq!(super::ask_ollama(&host, "qwen3:8b", "SYNC TEST", limit, &ChildHandle::default()).as_deref(), Some("Scales"));
    let chat = seen.lock().unwrap().last().cloned().unwrap();
    assert!(chat.contains("/api/chat") && chat.contains("SYNC TEST") && !chat.contains("\"tools\""));
}

/// The Chats list and the history open too: every place a title shows.
fn show_all(ws: &Entity<Workspace>, cx: &mut VisualTestContext) {
    ws.update(cx, |ws, cx| {
        ws.agent_open = true;
        ws.sidebar_open = true;
        ws.sidebar_tab = crate::sidebar::SidebarTab::Chats;
        ws.ai_header.history = Some(gpui::point(gpui::px(300.), gpui::px(60.)));
        cx.notify();
    });
    cx.run_until_parked();
    DRAWN.with(|d| d.borrow_mut().clear());
}

/// The titles `ws` drew at `place`, each once in a row, since the last look.
fn seen(ws: &Entity<Workspace>, place: &str) -> Vec<String> {
    let mut t: Vec<String> = DRAWN.with(|d| d.borrow().iter().filter(|(p, w, _)| *p == place && *w == ws.entity_id()).map(|(.., t)| t.clone()).collect());
    t.dedup();
    t
}

const PLACES: [&str; 3] = ["header", "list", "history"];

/// Over a whole first turn, each place in both windows says "New chat" and
/// then the name, and nothing in between.
#[gpui::test]
fn it_is_new_chat_and_then_its_name(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = persistence::TestDir::new("name-shown");
    let (ws, cx) = open(cx);
    let mut second = cx.clone();
    let (ws2, cx2) = second.add_window_view(|window, cx| Workspace::new_in(window, cx));
    show_all(&ws2, cx2);
    show_all(&ws, cx);
    let first = "how do I practise scales with both hands";
    let tx = send(&ws, first, cx);
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::Delta("Start slowly.".into()))).unwrap();
    cx.run_until_parked();
    assert_eq!((seen(&ws2, "header"), seen(&ws2, "list")), (vec!["New chat".to_string()], vec![]), "while it's answered: not saved yet");
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::Result { text: "Start slowly.".into(), is_error: false, session: None, resume_failed: false })).unwrap();
    cx.run_until_parked();
    assert_eq!(titles(), [first], "saved as before");
    let id = chat_id(&ws, cx);
    // The question before it's deleted says the same.
    ws.update_in(cx, |ws, window, cx| ws.delete_chat(id, window, cx));
    assert_eq!(cx.pending_prompt().map(|p| p.0).as_deref(), Some("Delete the chat \u{201C}New chat\u{201D}?"));
    cx.simulate_prompt_answer("Cancel");
    let a = asked(&ws, cx);
    answer(&a[0], Some("Practising Scales"), cx);
    for w in [&ws, &ws2] {
        for place in PLACES {
            assert_eq!(seen(w, place), ["New chat", "Practising Scales"], "{place}");
        }
    }
    let tx = send(&ws, "and arpeggios?", cx);
    drop(tx);
    assert_eq!(seen(&ws, "header"), ["New chat", "Practising Scales"], "a later question changes nothing");
}

/// No name comes: "New chat" ends in the first message, everywhere.
#[gpui::test]
fn without_a_name_its_first_message_shows(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = persistence::TestDir::new("name-none");
    let (ws, cx) = open(cx);
    let mut second = cx.clone();
    let (ws2, cx2) = second.add_window_view(|window, cx| Workspace::new_in(window, cx));
    for why in ["stopped", "failed", "refused", "bad name", "too long", "gone", "a lock while it's asked", "a lock during the answer"] {
        ws.update_in(cx, |ws, window, cx| ws.new_chat(window, cx));
        show_all(&ws2, cx2);
        show_all(&ws, cx);
        let first = format!("scales, {why}");
        let tx = send(&ws, &first, cx);
        tx.send_blocking(RunEvent::Claude(ClaudeEvent::Delta("Slowly.".into()))).unwrap();
        cx.run_until_parked();
        match why {
            "stopped" => ws.update(cx, |ws, cx| _ = ws.stop_ai(cx)),
            "failed" => {
                tx.send_blocking(RunEvent::Err("it broke".into())).unwrap();
                tx.send_blocking(RunEvent::Done).unwrap();
            }
            "a lock during the answer" => ws.update(cx, |ws, cx| crate::ai_lock_ui::LockHost::chats_cut(ws, cx)),
            _ => {
                tx.send_blocking(RunEvent::Claude(ClaudeEvent::Result { text: "Slowly.".into(), is_error: false, session: None, resume_failed: false })).unwrap();
                cx.run_until_parked();
                let mut a = asked(&ws, cx);
                assert_eq!((a.len(), seen(&ws, "header").last().map(String::as_str)), (1, Some("New chat")), "{why}");
                match why {
                    // Also Ollama's model not loaded, and a switch to none.
                    "refused" => answer(&a[0], None, cx),
                    "bad name" => answer(&a[0], Some("one\ntwo"), cx),
                    "too long" => {
                        cx.executor().advance_clock(super::LIMIT);
                        cx.run_until_parked();
                        answer(&a[0], Some("Too Late"), cx);
                    }
                    "gone" => drop(a.remove(0)),
                    _ => ws.update(cx, |ws, cx| crate::ai_lock_ui::LockHost::chats_cut(ws, cx)),
                }
            }
        }
        cx.run_until_parked();
        for w in [&ws, &ws2] {
            assert_eq!(seen(w, "header"), ["New chat", &first], "{why}");
            for place in ["list", "history"] {
                assert!(seen(w, place).contains(&first), "{why}: {place}");
            }
        }
        assert!(ws.read_with(cx, |ws, cx| ws.sh(cx).chats.iter().all(|c| !ws.chat.read(cx).name_coming(c))), "{why}: none left");
    }
}

/// The first answer failed, so its message shows. The next one gets the
/// chat its name, without "New chat" in between.
#[gpui::test]
fn a_title_once_shown_isnt_taken_back(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = persistence::TestDir::new("name-later");
    let (ws, cx) = open(cx);
    show_all(&ws, cx);
    let tx = send(&ws, "scales", cx);
    tx.send_blocking(RunEvent::Err("it broke".into())).unwrap();
    tx.send_blocking(RunEvent::Done).unwrap();
    cx.run_until_parked();
    ask(&ws, "again", "Slowly.", cx);
    let a = asked(&ws, cx);
    answer(&a[0], Some("Practising Scales"), cx);
    assert_eq!(seen(&ws, "header"), ["New chat", "scales", "Practising Scales"]);
}

/// Naming off, or Live with Claude: no name will come, so the first
/// message shows as soon as the chat is in the lists. A quiz has its own.
#[gpui::test]
fn no_name_asked_for_no_new_chat(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = persistence::TestDir::new("name-unasked");
    let (ws, cx) = open(cx);
    show_all(&ws, cx);
    // Live with Claude: what the session does.
    ws.update(cx, |ws, cx| {
        ws.chat.update(cx, |c, cx| {
            c.push(Line::User("chords".into()), cx);
            c.push(Line::Assistant("Three notes.".into()), cx);
            c.agent_streaming = true;
            c.finish_reply(cx);
        })
    });
    cx.run_until_parked();
    assert_eq!(seen(&ws, "list"), ["chords"]);
    SWITCH.set(false);
    ws.update_in(cx, |ws, window, cx| ws.new_chat(window, cx));
    show_all(&ws, cx);
    ask(&ws, "arpeggios", "One by one.", cx);
    assert_eq!(seen(&ws, "header"), ["New chat", "arpeggios"]);
    assert!(!seen(&ws, "list").contains(&"New chat".to_string()));
}

/// Rename while the name is on its way: the field starts empty. Nothing
/// typed changes nothing; what he types wins.
#[gpui::test]
fn renamed_meanwhile_the_field_starts_empty(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = persistence::TestDir::new("name-field");
    let (ws, cx) = open(cx);
    ask(&ws, "scales", "Slowly.", cx);
    let id = chat_id(&ws, cx);
    for (typed, then) in [("", "New chat"), ("My scales", "My scales")] {
        ws.update_in(cx, |ws, window, cx| ws.start_chat_rename(id, window, cx));
        assert_eq!(ws.read_with(cx, |ws, cx| ws.rename_field.read(cx).text().to_string()), "");
        ws.update_in(cx, |ws, window, cx| {
            ws.rename_field.update(cx, |f, cx| f.set_text(typed, cx));
            ws.commit_rename(window, cx);
        });
        cx.run_until_parked();
        assert_eq!(seen(&ws, "header").last().unwrap(), then);
    }
    let a = asked(&ws, cx);
    answer(&a[0], Some("Practising Scales"), cx);
    assert_eq!((seen(&ws, "header").last().unwrap().as_str(), titles()), ("My scales", vec!["My scales".to_string()]));
    // Named, the field has its name.
    ws.update_in(cx, |ws, window, cx| ws.start_chat_rename(id, window, cx));
    assert_eq!(ws.read_with(cx, |ws, cx| ws.rename_field.read(cx).text().to_string()), "My scales");
}

/// Two new chats at once: each is "New chat" until its own name lands. And
/// the app closed in the middle: the next start shows the first message.
#[gpui::test]
fn two_at_once_and_a_restart(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = persistence::TestDir::new("name-two");
    let (ws, cx) = open(cx);
    ask(&ws, "scales", "Slowly.", cx);
    ws.update_in(cx, |ws, window, cx| ws.new_chat(window, cx));
    ask(&ws, "chords", "Three notes.", cx);
    let shown = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| {
        ws.read_with(cx, |ws, cx| {
            let mut t: Vec<_> = ws.sh(cx).chats.iter().map(|c| (c.id, ws.chat.read(cx).shown_title(c))).collect();
            t.sort();
            t.into_iter().map(|(_, t)| t).collect::<Vec<_>>()
        })
    };
    assert_eq!(shown(&ws, cx), ["New chat", "New chat"]);
    let a = asked(&ws, cx);
    answer(&a[1], Some("Basic Chords"), cx);
    assert_eq!(shown(&ws, cx), ["New chat", "Basic Chords"]);
    // Nothing of it is saved: another start has only the titles.
    let mut saved = titles();
    saved.sort();
    assert_eq!(saved, ["Basic Chords", "scales"]);
}
