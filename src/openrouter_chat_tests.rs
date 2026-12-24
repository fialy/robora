//! OpenRouter in a whole `Workspace` on a temporary library, its turns
//! faked (`Chat::fake_openrouter`): what each turn would send is kept in
//! `openrouter_sent`, and nothing is sent anywhere.

use crate::agent_panel::Line;
use crate::app::{Provider, Workspace};
use crate::openrouter::{Event, Spent};
use gpui::{Entity, TestAppContext, VisualTestContext};
use learning_skills_core::DocId;
use learning_skills_core::format::markdown::from_markdown;
use serde_json::{Value, json};

fn guard(name: &str) -> impl Sized {
    crate::persistence::held_test_dir(&format!("openrouter-{name}"))
}

/// A window with "SYNC TEST open" open and "SYNC TEST other" beside it,
/// OpenRouter chosen.
fn open(cx: &mut TestAppContext) -> (Entity<Workspace>, DocId, DocId, &mut VisualTestContext) {
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(Workspace::new_in);
    cx.run_until_parked();
    let one = note(&ws, "SYNC TEST open", "the open body", cx);
    let other = note(&ws, "SYNC TEST other", "the other body", cx);
    ws.update_in(cx, |ws, window, cx| {
        ws.open(one, window, cx);
        ws.agent_open = true;
        ws.chat.update(cx, |c, _| c.provider = Provider::OpenRouter);
    });
    cx.run_until_parked();
    (ws, one, other, cx)
}

fn note(ws: &Entity<Workspace>, title: &str, body: &str, cx: &mut VisualTestContext) -> DocId {
    let id = ws.update(cx, |ws, cx| ws.shared.update(cx, |s, _| s.library.create_note(title, None).unwrap()));
    ws.update(cx, |ws, cx| {
        ws.shared.update(cx, |s, _| {
            s.library.get_mut(id).unwrap().blocks = from_markdown(body);
            crate::persistence::save_changes(&mut s.library)
        })
    });
    id
}

/// Sends `text` with `events` as OpenRouter's turn; what was sent.
fn send(ws: &Entity<Workspace>, text: &str, events: Vec<Event>, cx: &mut VisualTestContext) -> Vec<Value> {
    let (tx, rx) = async_channel::unbounded();
    ws.update_in(cx, |ws, window, cx| {
        ws.chat.update(cx, |c, _| c.fake_openrouter.push_back(rx));
        ws.set_agent_text(text, cx);
        ws.send_agent_message(window, cx);
    });
    for e in events {
        tx.send_blocking(e).unwrap();
    }
    cx.run_until_parked();
    ws.read_with(cx, |ws, cx| ws.chat.read(cx).openrouter_sent.last().cloned().unwrap_or_default())
}

fn answer(text: &str, cost: Option<f64>) -> Vec<Event> {
    vec![Event::Text(text.into()), Event::Done(Spent { model: "DeepSeek V4.1 Flash 1214".into(), cost, tokens_in: 120, tokens_out: 30, ..Default::default() })]
}

fn body_of(sent: &[Value]) -> String {
    serde_json::to_string(sent).unwrap()
}

fn lock(id: DocId) {
    crate::persistence::with_conn(|c| _ = crate::ai_lock_ui::set_in(c, &[id], true).unwrap());
}

/// A turn: its step, its answer, the cost line under it (drawn), and the
/// AI's change undone as Ollama's are.
#[gpui::test]
fn a_turn_shows_its_step_its_answer_and_what_it_cost(cx: &mut TestAppContext) {
    let _g = guard("turn");
    crate::persistence::write_meta(crate::ai_lock::TRUST_KEY, "edits");
    let (ws, _, _, cx) = open(cx);
    let (tx, rx) = async_channel::unbounded();
    ws.update_in(cx, |ws, window, cx| {
        ws.chat.update(cx, |c, _| c.fake_openrouter.push_back(rx));
        ws.set_agent_text("Make me a note.", cx);
        ws.send_agent_message(window, cx);
    });
    cx.run_until_parked();
    let args = json!({ "title": "SYNC TEST made by OpenRouter", "markdown": "hello" });
    tx.send_blocking(Event::ToolCall("create_note".into(), args.clone())).unwrap();
    cx.run_until_parked();
    // The call reaches the app as the real turn's does (`dispatch_pub`).
    let (reply, got) = std::sync::mpsc::channel();
    gpui::TestAppContext::update(cx, |cx| crate::mcp_bridge::route_call(crate::mcp_bridge::Call::new("create_note", args, reply), cx));
    cx.run_until_parked();
    assert!(got.recv().unwrap().is_ok());
    for e in answer("Made it.", Some(0.0012)) {
        tx.send_blocking(e).unwrap();
    }
    cx.run_until_parked();
    let (log, costs, steps) = ws.read_with(cx, |ws, cx| {
        let c = ws.chat.read(cx);
        (c.agent_log.clone(), c.line_costs.clone(), c.steps.len())
    });
    let i = log.iter().rposition(|l| matches!(l, Line::Assistant(t) if t == "Made it.")).expect("the answer");
    assert_eq!(costs.get(&i).map(String::as_str), Some("DeepSeek V4.1 Flash 1214 \u{b7} $0.0012 \u{b7} 30 out"));
    assert!(steps >= 1, "its step is shown");
    assert!(cx.debug_bounds(Box::leak(format!("agent-cost-{i}").into_boxed_str())).is_some(), "the cost line is drawn");
    let made = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| ws.lib(cx).roots().iter().any(|&r| ws.lib(cx).get(r).unwrap().title.text == "SYNC TEST made by OpenRouter"));
    assert!(made(&ws, cx));
    ws.update(cx, |ws, cx| ws.undo_ai_action(cx)).expect("undone");
    cx.run_until_parked();
    assert!(!made(&ws, cx), "Undo takes it away");
}

/// No cost reported: the tokens, said so.
#[gpui::test]
fn without_a_cost_the_line_shows_the_tokens(cx: &mut TestAppContext) {
    let _g = guard("tokens");
    let (ws, _, _, cx) = open(cx);
    send(&ws, "Hi", answer("Hello.", None), cx);
    let costs: Vec<String> = ws.read_with(cx, |ws, cx| ws.chat.read(cx).line_costs.values().cloned().collect());
    assert_eq!(costs, ["DeepSeek V4.1 Flash 1214 \u{b7} 120 tokens in, 30 out (no cost reported)"]);
}

/// The open note locked: its body isn't sent, only that it's locked.
#[gpui::test]
fn a_locked_open_note_is_never_sent(cx: &mut TestAppContext) {
    let _g = guard("locked-open");
    let (ws, one, _, cx) = open(cx);
    lock(one);
    let body = body_of(&send(&ws, "What does this note say?", answer("I can't see it.", Some(0.0001)), cx));
    assert!(!body.contains("the open body") && !body.contains("SYNC TEST open"), "{body}");
    assert!(body.contains(&crate::ai_lock::LOCKED_OPEN.replace('"', "\\\"")) || body.contains("(locked)"), "{body}");
}

/// Asking about a locked note: its body isn't sent.
#[gpui::test]
fn asking_about_a_locked_note_never_sends_it(cx: &mut TestAppContext) {
    let _g = guard("locked-about");
    let (ws, _, other, cx) = open(cx);
    lock(other);
    ws.update_in(cx, |ws, window, cx| ws.ask_about(other, window, cx));
    cx.run_until_parked();
    let body = body_of(&send(&ws, "Summarise it", answer("ok", Some(0.0001)), cx));
    assert!(!body.contains("the other body"), "{body}");
}

/// A selection in a locked note: never sent.
#[gpui::test]
fn a_selection_in_a_locked_note_is_never_sent(cx: &mut TestAppContext) {
    let _g = guard("locked-selection");
    let (ws, one, _, cx) = open(cx);
    ws.update(cx, |ws, cx| {
        ws.editor.update(cx, |ed, _| {
            use learning_skills_core::editor::{Pos, Sel};
            let b = ed.core.doc.blocks.iter().find(|b| b.text.text.contains("the open body")).expect("the body's block").id;
            ed.core.sel = Some(Sel { anchor: Pos { block: b, offset: 0 }, caret: Pos { block: b, offset: 8 } });
        })
    });
    lock(one);
    cx.run_until_parked();
    let body = body_of(&send(&ws, "Fix the selected words", answer("ok", Some(0.0001)), cx));
    assert!(!body.contains("the open body"), "{body}");
}

/// Guard A: after a lock in this chat, nothing said before it is sent.
#[gpui::test]
fn after_a_lock_nothing_said_before_it_is_sent(cx: &mut TestAppContext) {
    let _g = guard("cut");
    let (ws, _, _, cx) = open(cx);
    let first = body_of(&send(&ws, "My secret plan is BLUEBIRD", answer("Noted BLUEBIRD.", Some(0.0001)), cx));
    assert!(first.contains("BLUEBIRD"));
    let second = body_of(&send(&ws, "And again?", answer("ok", Some(0.0001)), cx));
    assert!(second.contains("My secret plan is BLUEBIRD"), "the chat goes along: {second}");
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, _| c.cut_here()));
    let third = body_of(&send(&ws, "What was my plan?", answer("I don't know.", Some(0.0001)), cx));
    assert!(!third.contains("BLUEBIRD"), "{third}");
    assert!(third.contains("What was my plan?"));
}

/// Switching to OpenRouter in a chat with lines says, each time, that it
/// goes there with the next message (main's switch notice, 2n); an empty
/// chat says nothing.
#[gpui::test]
fn switching_to_openrouter_says_where_the_chat_goes(cx: &mut TestAppContext) {
    let _g = guard("switch");
    let (ws, _, _, cx) = open(cx);
    let notices = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| {
        ws.read_with(cx, |ws, cx| ws.chat.read(cx).agent_log.iter().filter(|l| matches!(l, Line::System(t) if *t == crate::app::switch_notice("OpenRouter"))).count())
    };
    let switch = |ws: &Entity<Workspace>, p: Provider, cx: &mut VisualTestContext| {
        ws.update(cx, |ws, cx| ws.switch_provider_to(p, cx));
        cx.run_until_parked();
    };
    // Empty: nothing to say.
    switch(&ws, Provider::Ollama, cx);
    switch(&ws, Provider::OpenRouter, cx);
    assert_eq!(notices(&ws, cx), 0);
    // A chat with Ollama on this Mac only.
    switch(&ws, Provider::Ollama, cx);
    let (tx, rx) = async_channel::unbounded();
    ws.update_in(cx, |ws, window, cx| {
        ws.chat.update(cx, |c, _| c.fake_ollama.push_back(rx));
        ws.set_agent_text("Local only", cx);
        ws.send_agent_message(window, cx);
    });
    tx.send_blocking(crate::ollama::OllamaEvent::AssistantText("ok".into())).unwrap();
    tx.send_blocking(crate::ollama::OllamaEvent::Done(Vec::new())).unwrap();
    cx.run_until_parked();
    switch(&ws, Provider::OpenRouter, cx);
    assert_eq!(notices(&ws, cx), 1, "said before the next message");
    // Away and back: said again, as for every switch.
    send(&ws, "Next", answer("ok", Some(0.0001)), cx);
    switch(&ws, Provider::Ollama, cx);
    switch(&ws, Provider::OpenRouter, cx);
    assert_eq!(notices(&ws, cx), 2);
}

/// The made-up key is in nothing the app wrote in the run: the library,
/// its settings, anything in its folder.
#[gpui::test]
fn the_key_is_in_nothing_written(cx: &mut TestAppContext) {
    const KEY: &str = "sk-or-v1-0000madeup9999writtencheck4F2A";
    let _one = crate::openrouter::tests::ONE_KEY.lock().unwrap_or_else(|e| e.into_inner());
    let g = guard("written");
    let (ws, _, _, cx) = open(cx);
    crate::openrouter::set_key(KEY).unwrap();
    ws.update(cx, |ws, cx| ws.check_helper(cx));
    send(&ws, "Hi", answer("Hello.", Some(0.0001)), cx);
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, cx| c.save_current_chat(cx)));
    crate::openrouter::forget_key();
    let dir = crate::persistence::db_path().parent().unwrap().to_path_buf();
    fn walk(d: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            if e.path().is_dir() { walk(&e.path(), out) } else { out.push(e.path()) }
        }
    }
    let mut files = Vec::new();
    walk(&dir, &mut files);
    assert!(!files.is_empty());
    for f in files {
        let bytes = std::fs::read(&f).unwrap_or_default();
        assert!(!bytes.windows(KEY.len()).any(|w| w == KEY.as_bytes()), "the key is in {}", f.display());
        assert!(!bytes.windows(10).any(|w| w == b"madeup9999"), "part of the key is in {}", f.display());
    }
    drop(g);
}

/// A turn with no reply says why in the chat, and its cost never moves
/// under the reply before it.
#[gpui::test]
fn a_turn_without_a_reply_says_so_and_keeps_the_last_cost(cx: &mut TestAppContext) {
    let _g = guard("no-reply");
    let (ws, _, _, cx) = open(cx);
    send(&ws, "first", answer("One.", Some(0.0012)), cx);
    let before = ws.read_with(cx, |ws, cx| ws.chat.read(cx).line_costs.clone());
    assert_eq!(before.len(), 1);
    let said = "DeepSeek V4.1 Flash 1214 ended without an answer. So far: $0.0030.";
    send(&ws, "second", vec![Event::ToolCall("read_note".into(), json!({ "id_or_slug": "1" })), Event::Error(said.into()), Event::Done(Spent { model: "DeepSeek V4.1 Flash 1214".into(), cost: Some(0.003), tokens_in: 9, tokens_out: 9, ..Default::default() })], cx);
    ws.read_with(cx, |ws, cx| {
        let c = ws.chat.read(cx);
        assert_eq!(c.line_costs, before, "the first reply's cost stays its own");
        assert!(c.agent_log.iter().any(|l| matches!(l, Line::Error(e) if e == said)));
    });
}

/// A step that was done before the turn ran out of room isn't shown as
/// failed: OpenRouter's errors come from asking the model, never from a
/// step (a step's own error goes back to the model in words).
#[gpui::test]
fn a_step_done_before_an_error_is_not_failed(cx: &mut TestAppContext) {
    let _g = guard("step-not-failed");
    let (ws, _, other, cx) = open(cx);
    let spent = Spent { model: "DeepSeek V4.1 Flash 1214".into(), cost: Some(0.0031), tokens_in: 9, tokens_out: 9, ..Default::default() };
    send(&ws, "make one like it", vec![Event::ToolCall("read_note".into(), json!({ "id_or_slug": other.0.to_string() })), Event::Error("DeepSeek V4.1 Flash 1214 ran out of room before it answered.".into()), Event::Done(spent)], cx);
    ws.read_with(cx, |ws, cx| {
        let c = ws.chat.read(cx);
        let read = c.agent_log.iter().rposition(|l| crate::live_steps::tool_of(l) == Some("read_note")).expect("the read's line");
        assert!(!c.steps.get(&read).is_some_and(|s| s.failed), "the read was done");
    });
}

/// A tool that really fails gets its ✕; the one before it stays done.
#[gpui::test]
fn a_tool_that_fails_is_marked_failed(cx: &mut TestAppContext) {
    let _g = guard("step-failed");
    let (ws, _, other, cx) = open(cx);
    let spent = Spent { model: "DeepSeek V4.1 Flash 1214".into(), cost: Some(0.001), tokens_in: 9, tokens_out: 9, ..Default::default() };
    let mut events = vec![Event::ToolCall("read_note".into(), json!({ "id_or_slug": other.0.to_string() })), Event::ToolCall("read_note".into(), json!({ "id_or_slug": "nope" })), Event::ToolFailed];
    events.extend(answer("Couldn't find it.", Some(0.001)));
    events.pop();
    events.push(Event::Done(spent));
    send(&ws, "read two", events, cx);
    ws.read_with(cx, |ws, cx| {
        let c = ws.chat.read(cx);
        let reads: Vec<usize> = c.agent_log.iter().enumerate().filter(|(_, l)| crate::live_steps::tool_of(l) == Some("read_note")).map(|(i, _)| i).collect();
        assert_eq!(reads.len(), 2);
        assert!(!c.steps.get(&reads[0]).is_some_and(|s| s.failed), "the first read worked");
        assert!(c.steps.get(&reads[1]).is_some_and(|s| s.failed), "the second failed");
    });
}

/// "Continue" continues: what the last turn did to notes goes with the
/// next turn (after that turn's message, as the AI's), so it knows which
/// note it was writing. Never a note's text; gone after a cut.
#[gpui::test]
fn the_next_turn_knows_which_notes_the_last_one_changed(cx: &mut TestAppContext) {
    let _g = guard("continue");
    let (ws, _, _, cx) = open(cx);
    let done = || Event::Done(Spent { model: "DeepSeek V4.1 Flash 1214".into(), cost: Some(0.001), tokens_in: 10, tokens_out: 5, ..Default::default() });
    let changed = "[In that answer you made note 1697 \u{201C}ACT test v3\u{201D}; added to note 1697 (2 times).]";
    send(&ws, "Write a long test", vec![Event::Changed(changed.into()), Event::Error("It stopped after 30 steps…".into()), done()], cx);
    let sent = send(&ws, "continue", answer("Going on in 1697.", Some(0.001)), cx);
    let i = sent.iter().position(|m| m["content"] == "Write a long test").expect("the first message");
    assert_eq!(sent[i + 1]["role"], "assistant");
    assert_eq!(sent[i + 1]["content"], changed, "{}", body_of(&sent));
    assert_eq!(sent.last().unwrap()["content"], "continue");
    // After a cut (a lock): what came before is never sent, nor this.
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, _| c.cut_here()));
    let after = send(&ws, "and now?", answer("ok", Some(0.001)), cx);
    assert!(!body_of(&after).contains("1697"), "{}", body_of(&after));
}

/// The notes a turn made go with the chat's next turns (so the same
/// title isn't made twice), and only this chat's: a new chat starts empty.
#[gpui::test]
fn the_chats_made_notes_go_with_its_next_turns(cx: &mut TestAppContext) {
    let _g = guard("made");
    let (ws, _, _, cx) = open(cx);
    let done = || Event::Done(Spent { model: "DeepSeek V4.1 Flash 1214".into(), cost: Some(0.001), tokens_in: 10, tokens_out: 5, ..Default::default() });
    send(&ws, "Write a test", vec![Event::Made(1697, "ACT test v3".into()), Event::Text("Made it.".into()), done()], cx);
    send(&ws, "continue", answer("ok", Some(0.001)), cx);
    let made = ws.read_with(cx, |ws, cx| ws.chat.read(cx).openrouter_made.clone());
    assert_eq!(made, [vec![], vec![(1697, "ACT test v3".to_string())]]);
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, cx| c.new_chat(cx)));
    send(&ws, "a new chat", answer("ok", Some(0.001)), cx);
    assert_eq!(ws.read_with(cx, |ws, cx| ws.chat.read(cx).openrouter_made.last().cloned()), Some(vec![]));
}

/// A lock's cut clears the chat's made notes too: nothing from before
/// the cut goes, so a repeated title is made, never pointed at a note
/// that may now be locked.
#[gpui::test]
fn a_cut_forgets_the_notes_made_before_it(cx: &mut TestAppContext) {
    let _g = guard("made-cut");
    let (ws, _, _, cx) = open(cx);
    let done = || Event::Done(Spent { model: "DeepSeek V4.1 Flash 1214".into(), cost: Some(0.001), tokens_in: 10, tokens_out: 5, ..Default::default() });
    send(&ws, "Write a test", vec![Event::Made(1697, "ACT test v3".into()), Event::Text("Made it.".into()), done()], cx);
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, _| c.cut_here()));
    send(&ws, "again", answer("ok", Some(0.001)), cx);
    assert_eq!(ws.read_with(cx, |ws, cx| ws.chat.read(cx).openrouter_made.last().cloned()), Some(vec![]), "nothing from before the cut");
}

/// A streamed answer's pieces grow one reply; text before a step and
/// after it are two replies around the step.
#[gpui::test]
fn streamed_pieces_grow_one_reply(cx: &mut TestAppContext) {
    let _g = guard("pieces");
    let (ws, _, _, cx) = open(cx);
    let done = || Event::Done(Spent { model: "DeepSeek V4.1 Flash 1214".into(), cost: Some(0.001), tokens_in: 10, tokens_out: 5, ..Default::default() });
    send(&ws, "hi", vec![Event::Text("Hel".into()), Event::Text("lo".into()), Event::Text(" there.".into()), done()], cx);
    send(
        &ws,
        "look",
        vec![Event::Text("Looking.".into()), Event::ToolCall("list_notes".into(), json!({})), Event::Text("Found ".into()), Event::Text("two.".into()), done()],
        cx,
    );
    let said: Vec<String> = ws.read_with(cx, |ws, cx| ws.chat.read(cx).agent_log.iter().filter_map(|l| if let Line::Assistant(t) = l { Some(t.clone()) } else { None }).collect());
    assert_eq!(said, ["Hello there.", "Looking.", "Found two."]);
}
