//! A lock cuts the assistant's memory (guard A, `ai-web-tools.md`), in a
//! whole `Workspace` on a temporary library, with fake `claude` runs.

use crate::agent_panel::{ClaudeEvent, Line};
use crate::app::Workspace;
use crate::chat::RunEvent;
use crate::persistence;
use gpui::{Entity, Modifiers, MouseButton, TestAppContext, VisualTestContext};
use learning_skills_core::DocId;

fn open(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    persistence::write_meta(crate::update_check::CHECKED_KEY, &persistence::now().to_string());
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(|window, cx| Workspace::new_in(window, cx));
    ws.update(cx, |ws, cx| {
        ws.sidebar_open = true;
        cx.notify();
    });
    cx.run_until_parked();
    (ws, cx)
}

/// `text` sent in the panel; what's sent on the channel is its run.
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

fn result(text: &str, session: &str) -> RunEvent {
    RunEvent::Claude(ClaudeEvent::Result { text: text.into(), is_error: false, session: Some(session.into()), resume_failed: false })
}

/// `text` sent and answered with `reply`, in session `session`.
fn ask(ws: &Entity<Workspace>, text: &str, reply: &str, session: &str, cx: &mut VisualTestContext) {
    let tx = send(ws, text, cx);
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::Delta(reply.into()))).unwrap();
    tx.send_blocking(result(reply, session)).unwrap();
    tx.send_blocking(RunEvent::Done).unwrap();
    cx.run_until_parked();
    assert!(!ws.read_with(cx, |ws, cx| ws.chat.read(cx).busy()));
}

fn prompt(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> String {
    ws.read_with(cx, |ws, cx| ws.chat.read(cx).prompts.last().cloned().unwrap())
}

fn chat_id(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> i64 {
    ws.read_with(cx, |ws, cx| ws.chat.read(cx).current_chat.expect("saved"))
}

/// Right-click on a note's row, Lock from AI: a note that isn't open.
fn lock_a_note(ws: &Entity<Workspace>, cx: &mut VisualTestContext) {
    let note = ws.read_with(cx, |ws, cx| {
        let lib = ws.lib(cx);
        let notes: Vec<DocId> = lib.roots().iter().flat_map(|&r| std::iter::once(r).chain(lib.children(r).iter().copied())).collect();
        notes.into_iter().find(|&n| ws.tabs.index_of(n).is_none()).expect("a note that isn't open")
    });
    let at = cx.debug_bounds(Box::leak(format!("row-title-{}", note.0).into_boxed_str())).expect("its row").center();
    cx.simulate_mouse_move(at, None, Modifiers::none());
    cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
    cx.run_until_parked();
    let item = cx.debug_bounds("row-menu-ai-lock").expect("the menu's item").center();
    cx.simulate_click(item, Modifiers::none());
    cx.run_until_parked();
    let mut locked = false;
    persistence::with_conn(|c| locked = super::is_locked_in(c, note));
    assert!(locked);
}

/// A lock while a reply runs: it stops, and the next message goes without
/// a word of what was said before. What's said after the lock is remembered again.
#[gpui::test]
fn a_lock_stops_the_reply_and_nothing_before_it_is_sent_again(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = persistence::TestDir::new("ai-cut-open");
    let _turn = crate::ai_ask::tests::turn();
    let (ws, cx) = open(cx);
    ask(&ws, "What is in the diary?", "A zebrafish.", "old", cx);
    let id = chat_id(&ws, cx);
    let tx = send(&ws, "Tell me more", cx);
    assert!(prompt(&ws, cx).contains("zebrafish"), "before the lock the chat goes along");
    lock_a_note(&ws, cx);
    assert!(!ws.read_with(cx, |ws, cx| ws.chat.read(cx).busy()), "it stopped");
    let _ = tx.send_blocking(RunEvent::Claude(ClaudeEvent::Session("late".into())));
    let _ = tx.send_blocking(result("The zebrafish says", "late"));
    cx.run_until_parked();
    let log = ws.read_with(cx, |ws, cx| ws.chat.read(cx).agent_log.clone());
    assert!(log.iter().any(|l| matches!(l, Line::Assistant(t) if t == "A zebrafish.")), "still there to read");
    assert_eq!(persistence::chat_cut(id), log.len());

    ask(&ws, "What is a scale?", "Notes in order.", "new", cx);
    let p = prompt(&ws, cx);
    assert!(!p.contains("zebrafish") && !p.contains("diary") && !p.contains("Tell me more"), "{p}");
    assert_eq!(chat_id(&ws, cx), id);
    ask(&ws, "And a chord?", "Notes at once.", "new", cx);
    let p = prompt(&ws, cx);
    assert!(p.contains("Notes in order.") && !p.contains("zebrafish"), "{p}");
}

/// Another saved chat, opened again after the lock: cut as well, for both
/// providers.
#[gpui::test]
fn a_lock_cuts_the_other_saved_chats_too(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = persistence::TestDir::new("ai-cut-saved");
    let _turn = crate::ai_ask::tests::turn();
    let (ws, cx) = open(cx);
    ask(&ws, "What is in the diary?", "A zebrafish.", "old", cx);
    let id = chat_id(&ws, cx);
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, cx| assert!(c.new_chat(cx))));
    lock_a_note(&ws, cx);
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, cx| assert!(c.open_chat(id, None, cx))));
    let ollama = ws.read_with(cx, |ws, cx| serde_json::to_string(&ws.chat.read(cx).ollama_history).unwrap());
    assert!(!ollama.contains("zebrafish"), "{ollama}");
    let _tx = send(&ws, "Tell me more", cx);
    let p = prompt(&ws, cx);
    assert!(!p.contains("zebrafish") && !p.contains("diary"), "{p}");
}
