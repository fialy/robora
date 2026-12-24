//! A reply keeps the label of the provider that wrote it, also when the
//! provider is switched in the middle of the answer.

use crate::agent_panel::{ClaudeEvent, Line};
use crate::app::{Provider, Workspace};
use crate::chat::RunEvent;
use crate::ollama::OllamaEvent;
use gpui::{Entity, TestAppContext, VisualTestContext};

fn send(ws: &Entity<Workspace>, text: &str, cx: &mut VisualTestContext) {
    ws.update_in(cx, |ws, window, cx| {
        ws.set_agent_text(text, cx);
        ws.send_agent_message(window, cx);
    });
    cx.run_until_parked();
}

/// Each reply with who wrote it, in order.
fn replies(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<(String, Option<Provider>)> {
    ws.read_with(cx, |ws, cx| {
        let c = ws.chat.read(cx);
        c.agent_log
            .iter()
            .enumerate()
            .filter_map(|(i, l)| match l {
                Line::Assistant(t) => Some((t.clone(), c.line_providers.get(&i).copied())),
                _ => None,
            })
            .collect()
    })
}

#[gpui::test]
fn a_reply_that_goes_on_after_a_switch_keeps_its_writer(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("reply-label");
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(|window, cx| Workspace::new_in(window, cx));
    cx.run_until_parked();

    // Claude answers, looks something up, and goes on in a new line, with
    // the switch in between.
    let (tx, rx) = async_channel::unbounded();
    ws.update(cx, |ws, cx| {
        ws.chat.update(cx, |c, _| {
            c.provider = Provider::Claude;
            c.fake_runs.push_back(rx);
        })
    });
    send(&ws, "scales", cx);
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::Delta("I'll look.".into()))).unwrap();
    cx.run_until_parked();
    ws.update(cx, |ws, cx| ws.toggle_provider(cx));
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::ToolUse("mcp__learning-skills-app__search".into()))).unwrap();
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::MessageStart)).unwrap();
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::Delta("Found it.".into()))).unwrap();
    tx.send_blocking(RunEvent::Done).unwrap();
    cx.run_until_parked();
    let claude = Some(Provider::Claude);
    let mut want = vec![("I'll look.".to_string(), claude), ("Found it.".to_string(), claude)];
    assert_eq!(replies(&ws, cx), want);

    // Ollama answers next, and the switch back comes in the middle of it.
    let (tx, rx) = async_channel::unbounded();
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, _| c.fake_ollama.push_back(rx)));
    send(&ws, "chords", cx);
    tx.send_blocking(OllamaEvent::AssistantText("Wait.".into())).unwrap();
    cx.run_until_parked();
    ws.update(cx, |ws, cx| ws.toggle_provider(cx));
    tx.send_blocking(OllamaEvent::ToolCall("search".into(), serde_json::Value::Null)).unwrap();
    tx.send_blocking(OllamaEvent::AssistantText("Three notes.".into())).unwrap();
    tx.send_blocking(OllamaEvent::Done(Vec::new())).unwrap();
    cx.run_until_parked();
    let ollama = Some(Provider::Ollama);
    want.extend([("Wait.".to_string(), ollama), ("Three notes.".to_string(), ollama)]);
    assert_eq!(replies(&ws, cx), want);
}
