//! The AI's steps, live and folded (docs/tasks/ai-live-steps.md).

use super::{Item, Kind, Step, view};
use crate::agent_panel::{ClaudeEvent, Line};
use crate::app::Workspace;
use crate::chat::{Activity, RunEvent, TurnEvent};
use gpui::{Entity, TestAppContext, VisualTestContext};
use learning_skills_core::DocId;
use serde_json::json;
use std::collections::{HashMap, HashSet};

fn step(tool: &str, args: serde_json::Value, a: Activity) -> Step {
    super::for_call(tool, &args, &a)
}

#[test]
fn a_search_is_named_by_its_query() {
    let s = step("search", json!({ "query": "wgpu shaders" }), Activity::Searching);
    assert_eq!(s.live, "Searching for \u{201C}wgpu shaders\u{201D}\u{2026}");
    assert_eq!(s.done, "Searched for \u{201C}wgpu shaders\u{201D}");
    let long = format!("one\ntwo {}", "x".repeat(200));
    let q = super::trimmed(&long);
    assert!(q.starts_with("one two ") && q.ends_with('\u{2026}') && q.chars().count() == super::QUERY_MAX, "{q}");
}

#[test]
fn reads_and_edits_are_named_by_title_and_a_locked_one_never() {
    let r = step("read_note", json!({}), Activity::Reading(Some("GPU basics".into())));
    assert_eq!(r.live, "Reading \u{201C}GPU basics\u{201D}\u{2026}");
    let locked = step("read_note", json!({}), Activity::Reading(None));
    assert_eq!((locked.live.as_str(), locked.done.as_str()), ("Reading a note\u{2026}", "Read a note"));
    let add = step("append_to_note", json!({}), Activity::Writing(Some("GPU basics".into())));
    assert_eq!(add.live, "Adding to \u{201C}GPU basics\u{201D}\u{2026}");
    let make = step("create_note", json!({ "title": "SYNC TEST new" }), Activity::Making);
    assert_eq!(make.live, "Making a note \u{201C}SYNC TEST new\u{201D}\u{2026}");
}

/// Until the owner says yes to saving labels, a step is stored as today.
#[test]
fn the_stored_line_stays_the_tools_name() {
    let s = step("search", json!({ "query": "wgpu shaders" }), Activity::Searching);
    assert!(matches!(super::stored_line("search", Some(&s)), Line::System(t) if t == "\u{2192} search"));
}

fn log_of(tools: &[&str], answer: Option<&str>) -> Vec<Line> {
    let mut log = vec![Line::User("q".into())];
    log.extend(tools.iter().map(|t| super::stored_line(t, None)));
    if let Some(a) = answer {
        log.push(Line::Assistant(a.into()));
    }
    log
}

fn searches(n: usize) -> HashMap<usize, Step> {
    (1..=n).map(|i| (i, step("search", json!({ "query": format!("q{i}") }), Activity::Searching))).collect()
}

#[test]
fn five_searches_group_and_fold_once_the_answer_starts() {
    let log = log_of(&["search"; 5], None);
    // While they run: folded from the start, the running one the
    // placeholder's; in one line, the count of all five.
    let live = view(&log, true, &searches(5), &HashSet::new(), super::Look::OneLine);
    assert_eq!(live.len(), 1);
    assert_eq!((live[0].folded.as_deref(), live[0].live), (Some("Searched 4 times"), Some(5)));
    assert!(live[0].items.is_empty() && live[0].inside.is_empty());
    let opened = view(&log, true, &searches(5), &HashSet::from([1]), super::Look::OneLine);
    match &opened[0].inside[..] {
        [Item::Group { words, steps }] => {
            assert_eq!(words, "Searched 4 times");
            assert_eq!(steps.iter().map(|s| s.words.as_str()).collect::<Vec<_>>(), ["Searched for \u{201C}q1\u{201D}", "Searched for \u{201C}q2\u{201D}", "Searched for \u{201C}q3\u{201D}", "Searched for \u{201C}q4\u{201D}"]);
        }
        other => panic!("{other:?}"),
    }
    // The answer starts: one line.
    let log = log_of(&["search"; 5], Some("Here."));
    let folded = view(&log, true, &searches(5), &HashSet::new(), super::Look::OneLine);
    assert_eq!(folded[0].folded.as_deref(), Some("Searched 5 times"));
    assert!(folded[0].items.is_empty());
    // Opened: the five queries inside.
    let opened = view(&log, false, &searches(5), &HashSet::from([1]), super::Look::OneLine);
    assert_eq!((opened[0].folded.as_deref(), opened[0].open), (Some("Searched 5 times"), true));
    assert!(matches!(&opened[0].inside[..], [Item::Group { words, steps }] if words == "Searched 5 times" && steps.len() == 5));
}

#[test]
fn the_folded_line_counts_each_kind() {
    assert_eq!(super::summary(&[Kind::Search, Kind::Read, Kind::Search, Kind::Read, Kind::Edit]), "Searched 2 times, read 2 notes");
    assert_eq!(super::summary(&[Kind::Read]), "Read a note");
    assert_eq!(super::summary(&[Kind::Search]), "Searched once");
}

#[test]
fn an_edit_stays_visible_when_folded() {
    let log = log_of(&["search", "append_to_note"], Some("Added it."));
    let mut steps = searches(1);
    let mut add = step("append_to_note", json!({}), Activity::Writing(Some("GPU basics".into())));
    add.journal = Some(7);
    steps.insert(2, add);
    let b = view(&log, false, &steps, &HashSet::new(), super::Look::OneLine);
    assert_eq!(b[0].folded.as_deref(), Some("Searched for \u{201C}q1\u{201D}"), "one step: its own words");
    assert!(matches!(&b[0].items[..], [Item::Step(s)] if s.words == "Added to \u{201C}GPU basics\u{201D}" && s.journal == Some(7)));
}

/// A chat opened again has no labels: it folds by the stored names.
#[test]
fn a_chat_opened_again_folds_by_the_stored_names() {
    let log = log_of(&["search", "search", "read_note"], Some("Done."));
    let b = view(&log, false, &HashMap::new(), &HashSet::new(), super::Look::OneLine);
    assert_eq!(b[0].folded.as_deref(), Some("Searched 2 times, read a note"));
}

#[test]
fn a_failed_turn_says_it_stopped() {
    let mut log = log_of(&["search", "read_note"], None);
    log.push(Line::Error("It failed.".into()));
    let b = view(&log, false, &searches(1), &HashSet::new(), super::Look::OneLine);
    assert_eq!(b[0].folded.as_deref(), Some("Searched once, read a note, then stopped"), "an error");
    let mut steps = searches(1);
    steps.get_mut(&1).unwrap().failed = true;
    let b = view(&log_of(&["search"], None), false, &steps, &HashSet::from([1]), super::Look::OneLine);
    assert_eq!(b[0].folded, None, "nothing left to fold");
    assert!(matches!(&b[0].items[..], [Item::Step(s)] if s.failed), "the failed one is a row");
    // Stopped while the answer came, and read from disk: it says so too.
    let mut log = log_of(&["search"], Some("Half an"));
    log.push(Line::System(crate::chat::STOPPED.into()));
    let b = view(&log, false, &HashMap::new(), &HashSet::new(), super::Look::OneLine);
    assert_eq!(b[0].folded.as_deref(), Some("Searched, then stopped"), "one step, no label: its plain words");
}

/// VoiceOver says each step's state in words, not a symbol, and what the
/// folded line does.
#[test]
fn voiceover_says_the_state_in_words() {
    let shown = |failed, journal| super::Shown { at: 1, tool: String::new(), words: "Searched for \u{201C}naga\u{201D}".into(), kind: Kind::Search, failed, waiting: false, journal, missed: false, whole: None, why: None };
    assert_eq!(super::spoken_step(&shown(false, None)), "Searched for \u{201C}naga\u{201D}, done");
    assert_eq!(super::spoken_step(&shown(true, None)), "Searched for \u{201C}naga\u{201D}, failed");
    assert_eq!(super::spoken_fold("Read 2 notes", false), "Read 2 notes, closed. Shows the steps");
    assert_eq!(super::spoken_fold("Read 2 notes", true), "Read 2 notes, open. Hides the steps");
    assert_eq!(super::spoken_group("Searched 3 times", 3), "Searched 3 times, 3 steps");
}

// In a window, with fake turns.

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

fn send(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> async_channel::Sender<RunEvent> {
    let (tx, rx) = async_channel::unbounded();
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, _| c.fake_runs.push_back(rx)));
    ws.update_in(cx, |ws, window, cx| {
        ws.set_agent_text("Find my notes about shaders.", cx);
        ws.send_agent_message(window, cx);
    });
    cx.run_until_parked();
    tx
}

fn ev(tx: &async_channel::Sender<RunEvent>, e: RunEvent, cx: &mut VisualTestContext) {
    tx.send_blocking(e).unwrap();
    cx.run_until_parked();
}

/// A tool step as Claude makes it: the stream's line, then the bridge's
/// call.
fn tool(tx: &async_channel::Sender<RunEvent>, name: &str, args: serde_json::Value, cx: &mut VisualTestContext) {
    ev(tx, RunEvent::Claude(ClaudeEvent::ToolUse(format!("mcp__learning-skills-app__{name}"))), cx);
    let (reply, _got) = std::sync::mpsc::channel();
    let name = name.to_string();
    gpui::TestAppContext::update(cx, |cx| crate::mcp_bridge::route_call(crate::mcp_bridge::Call::new(&name, args, reply), cx));
    cx.run_until_parked();
}

fn guard(name: &str) -> impl Sized + use<> {
    crate::persistence::held_test_dir(&format!("steps-{name}"))
}

fn words(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> String {
    ws.read_with(cx, |ws, cx| ws.chat.read(cx).state_words())
}

fn tool_lines(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<String> {
    ws.read_with(cx, |ws, cx| ws.chat.read(cx).agent_log.iter().filter_map(|l| super::tool_of(l).map(String::from)).collect())
}

#[gpui::test]
fn a_search_is_one_live_line_with_its_query_and_the_relay_gets_the_label(cx: &mut TestAppContext) {
    let _g = guard("one");
    let (ws, cx) = open(cx);
    let events = ws.update(cx, |ws, cx| ws.chat.update(cx, |c, _| c.subscribe()));
    let tx = send(&ws, cx);
    tool(&tx, "search", json!({ "query": "wgpu shaders" }), cx);
    assert_eq!(words(&ws, cx), "Searching for \u{201C}wgpu shaders\u{201D}\u{2026}", "the placeholder's words");
    assert!(cx.debug_bounds("agent-working-words").is_some());
    assert_eq!(tool_lines(&ws, cx), ["search"], "one line, not also another");
    // A second step: the first is finished, behind the live line's count.
    tool(&tx, "search", json!({ "query": "naga" }), cx);
    assert!(cx.debug_bounds("agent-step-1").is_none(), "folded");
    assert!(cx.debug_bounds("agent-steps-count").is_some());
    assert_eq!(live_count(&ws, cx), Some(2));
    click("agent-steps-count", cx);
    assert!(cx.debug_bounds("agent-step-1").is_some(), "the finished step, with its words");
    assert_eq!(tool_lines(&ws, cx), ["search", "search"]);
    ev(&tx, RunEvent::Claude(ClaudeEvent::Delta("Found two.".into())), cx);
    ev(&tx, RunEvent::Done, cx);
    let got: Vec<TurnEvent> = std::iter::from_fn(|| events.try_recv().ok()).collect();
    let tools: Vec<_> = got.iter().filter(|e| matches!(e, TurnEvent::Tool { .. })).cloned().collect();
    assert_eq!(
        tools,
        [
            TurnEvent::Tool { name: "search".into(), label: Some("Searching for \u{201C}wgpu shaders\u{201D}\u{2026}".into()) },
            TurnEvent::Tool { name: "search".into(), label: Some("Searching for \u{201C}naga\u{201D}\u{2026}".into()) },
        ],
        "one event a step, with its label"
    );
}

#[gpui::test]
fn the_steps_fold_when_the_answer_starts_and_a_click_opens_them(cx: &mut TestAppContext) {
    let _g = guard("fold");
    let (ws, cx) = open(cx);
    let tx = send(&ws, cx);
    for q in ["a", "b", "c"] {
        tool(&tx, "search", json!({ "query": q }), cx);
    }
    assert!(cx.debug_bounds("agent-steps-fold-1").is_none(), "open while they run");
    ev(&tx, RunEvent::Claude(ClaudeEvent::Delta("Here.".into())), cx);
    assert!(cx.debug_bounds("agent-steps-fold-1").is_some(), "folded at the first word");
    assert!(cx.debug_bounds("agent-step-1").is_none());
    let b = cx.debug_bounds("agent-steps-fold-1").unwrap();
    cx.simulate_click(b.center(), gpui::Modifiers::none());
    cx.run_until_parked();
    assert!(cx.debug_bounds("agent-steps-group-1").is_some(), "opened: the group with the three");
    assert!(cx.debug_bounds("agent-step-2").is_some());
}

#[gpui::test]
fn stop_mid_step_closes_the_list_with_that_step_marked_beside_it(cx: &mut TestAppContext) {
    let _g = guard("stop");
    let (ws, cx) = open(cx);
    let tx = send(&ws, cx);
    tool(&tx, "search", json!({ "query": "a" }), cx);
    tool(&tx, "search", json!({ "query": "b" }), cx);
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, cx| c.stop(cx)));
    cx.run_until_parked();
    let blocks = ws.read_with(cx, |ws, cx| {
        let c = ws.chat.read(cx);
        view(&c.agent_log, c.agent_streaming, &c.steps, &c.opened_steps, super::look())
    });
    // The one finished step is the closed line's own words: nothing to open.
    assert_eq!(blocks[0].folded.as_deref(), Some("Searched for \u{201C}a\u{201D}, then stopped"));
    assert!(blocks[0].lone && blocks[0].inside.is_empty(), "{blocks:?}");
    assert!(matches!(&blocks[0].items[..], [Item::Step(s)] if s.failed && s.at == 2), "the stopped one beside it: {blocks:?}");
    assert!(cx.debug_bounds("agent-step-2").is_some());
    assert!(cx.debug_bounds("agent-steps-fold-1").is_some(), "the closed line is drawn");
}

#[gpui::test]
fn a_locked_notes_title_is_never_shown(cx: &mut TestAppContext) {
    let _g = guard("locked");
    let (ws, cx) = open(cx);
    let (id, title) = ws.read_with(cx, |ws, cx| {
        let id = ws.current.unwrap();
        (id, ws.lib(cx).get(id).unwrap().title.text.clone())
    });
    crate::persistence::with_conn(|c| crate::ai_lock::set_locked_in(c, &[id], true).unwrap());
    let events = ws.update(cx, |ws, cx| ws.chat.update(cx, |c, _| c.subscribe()));
    let tx = send(&ws, cx);
    tool(&tx, "read_note", json!({ "id_or_slug": id.0.to_string() }), cx);
    assert_eq!(words(&ws, cx), "Reading a note\u{2026}");
    tool(&tx, "search", json!({ "query": "x" }), cx);
    ev(&tx, RunEvent::Claude(ClaudeEvent::Delta("Done.".into())), cx);
    ev(&tx, RunEvent::Done, cx);
    let shown = ws.read_with(cx, |ws, cx| {
        let c = ws.chat.read(cx);
        let mut all: Vec<String> = c.steps.values().flat_map(|s| [s.live.clone(), s.done.clone()]).collect();
        all.extend(view(&c.agent_log, false, &c.steps, &HashSet::from([1]), super::look()).into_iter().flat_map(|b| b.folded.into_iter().chain(b.inside.into_iter().chain(b.items).flat_map(|i| match i {
            Item::Step(s) => vec![s.words],
            Item::Group { words, steps } | Item::Fold { words, steps, .. } => std::iter::once(words).chain(steps.into_iter().map(|s| s.words)).collect(),
        }))));
        all.extend(c.agent_log.iter().map(|l| format!("{l:?}")));
        all
    });
    let relayed: Vec<String> = std::iter::from_fn(|| events.try_recv().ok()).map(|e| format!("{e:?}")).collect();
    assert!(!title.trim().is_empty());
    for s in shown.iter().chain(&relayed) {
        assert!(!s.contains(&title), "{s}");
    }
}

#[gpui::test]
fn an_edit_keeps_its_line_and_the_journals_undo_when_folded(cx: &mut TestAppContext) {
    let _g = guard("edit");
    let (ws, cx) = open(cx);
    let id = ws.read_with(cx, |ws, _| ws.current.unwrap());
    let tx = send(&ws, cx);
    tool(&tx, "search", json!({ "query": "a" }), cx);
    tool(&tx, "append_to_note", json!({ "id_or_slug": id.0.to_string(), "markdown": "SYNC TEST added line" }), cx);
    ev(&tx, RunEvent::Claude(ClaudeEvent::Delta("Added it.".into())), cx);
    ev(&tx, RunEvent::Done, cx);
    let journal = ws.read_with(cx, |ws, cx| ws.chat.read(cx).steps.get(&2).and_then(|s| s.journal));
    let entry = crate::ai_journal::journal().entries.last().map(|e| e.id);
    assert!(journal.is_some() && journal == entry, "the step names the journal's entry: {journal:?} {entry:?}");
    assert!(cx.debug_bounds("agent-steps-fold-1").is_some(), "folded");
    assert!(cx.debug_bounds("agent-step-2").is_some(), "the edit's line stays");
    let undo = cx.debug_bounds("agent-step-undo-2").expect("its Undo");
    cx.simulate_click(undo.center(), gpui::Modifiers::none());
    cx.run_until_parked();
    assert!(cx.debug_bounds("agent-step-undone-2").is_some(), "undone, by the journal");
    assert!(crate::ai_journal::journal().entries.last().unwrap().undone, "the same entry");
}

/// The chat opened again: folded, by the stored names.
#[gpui::test]
fn a_chat_opened_again_stays_folded(cx: &mut TestAppContext) {
    let _g = guard("reopen");
    let (ws, cx) = open(cx);
    ws.update(cx, |ws, cx| {
        ws.chat.update(cx, |c, cx| {
            c.show_chat(Some(1), log_of(&["search", "read_note"], Some("Done.")), None);
            cx.notify();
        })
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("agent-steps-fold-1").is_some());
}

/// Two windows share the one chat: both fold its steps, and opening the
/// fold in one opens it in both.
#[gpui::test]
fn the_fold_is_the_same_in_two_windows(cx: &mut TestAppContext) {
    let _g = guard("two");
    let mut second = cx.clone();
    let (a, acx) = open(cx);
    let (_b, bcx) = open(&mut second);
    let tx = send(&a, acx);
    tool(&tx, "search", json!({ "query": "a" }), acx);
    tool(&tx, "search", json!({ "query": "b" }), acx);
    ev(&tx, RunEvent::Claude(ClaudeEvent::Delta("Here.".into())), acx);
    ev(&tx, RunEvent::Done, acx);
    bcx.run_until_parked();
    assert!(acx.debug_bounds("agent-steps-fold-1").is_some());
    assert!(bcx.debug_bounds("agent-steps-fold-1").is_some(), "folded in the other window too");
    let b = acx.debug_bounds("agent-steps-fold-1").unwrap();
    acx.simulate_click(b.center(), gpui::Modifiers::none());
    acx.run_until_parked();
    bcx.run_until_parked();
    assert!(acx.debug_bounds("agent-steps-group-1").is_some());
    assert!(bcx.debug_bounds("agent-steps-group-1").is_some(), "opened in both");
    // And closed again from the other window.
    click("agent-steps-fold-1", bcx);
    acx.run_until_parked();
    assert!(acx.debug_bounds("agent-steps-group-1").is_none() && bcx.debug_bounds("agent-steps-group-1").is_none());
}

/// A finished turn saved, and the chat opened again from disk: its steps
/// fold again by their stored names, whatever was opened before.
#[gpui::test]
fn a_saved_chat_opened_again_from_disk_folds_again(cx: &mut TestAppContext) {
    let _g = guard("disk");
    let (ws, cx) = open(cx);
    let tx = send(&ws, cx);
    tool(&tx, "search", json!({ "query": "a" }), cx);
    tool(&tx, "search", json!({ "query": "b" }), cx);
    tool(&tx, "read_note", json!({ "id_or_slug": "nope" }), cx);
    ev(&tx, RunEvent::Claude(ClaudeEvent::Delta("Here.".into())), cx);
    ev(&tx, RunEvent::Done, cx);
    let b = cx.debug_bounds("agent-steps-fold-1").expect("folded");
    cx.simulate_click(b.center(), gpui::Modifiers::none());
    cx.run_until_parked();
    assert!(cx.debug_bounds("agent-steps-group-1").is_some(), "opened");
    let id = ws.read_with(cx, |ws, cx| ws.chat.read(cx).current_chat).expect("saved");
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, cx| assert!(c.new_chat(cx))));
    cx.run_until_parked();
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, cx| assert!(c.open_chat(id, None, cx))));
    cx.run_until_parked();
    let blocks = ws.read_with(cx, |ws, cx| {
        let c = ws.chat.read(cx);
        view(&c.agent_log, c.agent_streaming, &c.steps, &c.opened_steps, super::look())
    });
    assert_eq!(blocks.len(), 1);
    assert_eq!(blocks[0].folded.as_deref(), Some("Searched 2 times, read a note"), "by the stored names");
    assert!(cx.debug_bounds("agent-steps-fold-1").is_some());
}

/// Ollama's steps: its tool call reaches the app as Claude's do (the
/// bridge's `route_call`, where `in_app` sends it), and gets the same
/// label, live and on the relay; a locked note's title is never in one.
#[gpui::test]
fn an_ollama_step_gets_the_same_label_and_never_a_locked_title(cx: &mut TestAppContext) {
    let _g = guard("ollama");
    let (ws, cx) = open(cx);
    let (id, title) = ws.read_with(cx, |ws, cx| {
        let id = ws.current.unwrap();
        (id, ws.lib(cx).get(id).unwrap().title.text.clone())
    });
    crate::persistence::with_conn(|c| crate::ai_lock::set_locked_in(c, &[id], true).unwrap());
    let events = ws.update(cx, |ws, cx| ws.chat.update(cx, |c, _| c.subscribe()));
    let (tx, rx) = async_channel::unbounded();
    ws.update(cx, |ws, cx| {
        ws.chat.update(cx, |c, _| {
            c.provider = crate::app::Provider::Ollama;
            c.fake_ollama.push_back(rx);
        })
    });
    ws.update_in(cx, |ws, window, cx| {
        ws.set_agent_text("Find my notes about shaders.", cx);
        ws.send_agent_message(window, cx);
    });
    cx.run_until_parked();
    let step = |name: &str, args: serde_json::Value, cx: &mut VisualTestContext| {
        tx.send_blocking(crate::ollama::OllamaEvent::ToolCall(name.into(), args.clone())).unwrap();
        cx.run_until_parked();
        let (reply, _got) = std::sync::mpsc::channel();
        let name = name.to_string();
        gpui::TestAppContext::update(cx, |cx| crate::mcp_bridge::route_call(crate::mcp_bridge::Call::new(&name, args, reply), cx));
        cx.run_until_parked();
    };
    step("search", json!({ "query": "wgpu shaders" }), cx);
    assert_eq!(words(&ws, cx), "Searching for \u{201C}wgpu shaders\u{201D}\u{2026}", "the same words as Claude's");
    step("read_note", json!({ "id_or_slug": id.0.to_string() }), cx);
    assert_eq!(words(&ws, cx), "Reading a note\u{2026}", "a locked note: no title");
    tx.send_blocking(crate::ollama::OllamaEvent::AssistantText("Found them.".into())).unwrap();
    tx.send_blocking(crate::ollama::OllamaEvent::Done(Vec::new())).unwrap();
    cx.run_until_parked();
    let got: Vec<TurnEvent> = std::iter::from_fn(|| events.try_recv().ok()).collect();
    let tools: Vec<_> = got.iter().filter(|e| matches!(e, TurnEvent::Tool { .. })).cloned().collect();
    assert_eq!(
        tools,
        [
            TurnEvent::Tool { name: "search".into(), label: Some("Searching for \u{201C}wgpu shaders\u{201D}\u{2026}".into()) },
            TurnEvent::Tool { name: "read_note".into(), label: Some("Reading a note\u{2026}".into()) },
        ],
        "the relay gets the same labels"
    );
    let all: Vec<String> = ws.read_with(cx, |ws, cx| ws.chat.read(cx).steps.values().flat_map(|s| [s.live.clone(), s.done.clone()]).collect());
    assert!(!title.is_empty() && all.iter().all(|w| !w.contains(&title)), "{all:?}");
    assert!(cx.debug_bounds("agent-steps-fold-1").is_some(), "folded once the answer came");
}

// ---- A step has its name while it's written (owner-fixes-526.md, A) ----

fn call_starts(tx: &async_channel::Sender<RunEvent>, name: &str, cx: &mut VisualTestContext) {
    ev(tx, RunEvent::Claude(ClaudeEvent::ToolUse(format!("mcp__learning-skills-app__{name}"))), cx);
}

fn input(tx: &async_channel::Sender<RunEvent>, piece: &str, cx: &mut VisualTestContext) {
    ev(tx, RunEvent::Claude(ClaudeEvent::ToolInput(piece.into())), cx);
}

/// The call reaches the app and is done.
fn bridge(name: &str, args: serde_json::Value, cx: &mut VisualTestContext) {
    let (reply, _got) = std::sync::mpsc::channel();
    gpui::TestAppContext::update(cx, |cx| crate::mcp_bridge::route_call(crate::mcp_bridge::Call::new(name, args, reply), cx));
    cx.run_until_parked();
}

/// The live line's count, if the one-line look draws one.
fn live_count(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<usize> {
    ws.read_with(cx, |ws, cx| {
        let c = ws.chat.read(cx);
        view(&c.agent_log, c.agent_streaming, &c.steps, &c.opened_steps, super::look()).iter().find_map(|b| b.live)
    })
}

/// The steps as drawn: (words, waiting, failed), groups and folds opened
/// out.
fn drawn(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<(String, bool, bool)> {
    ws.read_with(cx, |ws, cx| {
        let c = ws.chat.read(cx);
        let all: HashSet<usize> = view(&c.agent_log, c.agent_streaming, &c.steps, &HashSet::new(), super::look()).iter().map(|b| b.start).collect();
        view(&c.agent_log, c.agent_streaming, &c.steps, &all, super::look())
            .into_iter()
            .flat_map(|b| b.inside.into_iter().chain(b.items))
            .flat_map(|i| match i {
                Item::Step(s) => vec![s],
                Item::Group { steps, .. } | Item::Fold { steps, .. } => steps,
            })
            .map(|s| (s.words, s.waiting, s.failed))
            .collect()
    })
}

/// Three notes and their titles, made by the app itself.
fn three_notes(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<DocId> {
    ws.update(cx, |ws, cx| {
        ws.shared.update(cx, |sh, _| {
            let ids = ["Alpha", "Beta", "Gamma"].map(|t| sh.library.create_note(t, None).unwrap()).to_vec();
            crate::persistence::save_changes(&mut sh.library);
            ids
        })
    })
}

/// Three reads in one message: Claude makes them only when the whole
/// message is written. Each has its name before that, and none looks done.
#[gpui::test]
fn every_call_of_a_message_has_its_name_before_the_first_is_made(cx: &mut TestAppContext) {
    let _g = guard("names");
    let (ws, cx) = open(cx);
    // The last three: Alpha and Beta stay rows beside the running Gamma.
    super::set_look(super::Look::LastThree);
    let ids = three_notes(&ws, cx);
    let events = ws.update(cx, |ws, cx| ws.chat.update(cx, |c, _| c.subscribe()));
    let tx = send(&ws, cx);
    ev(&tx, RunEvent::Claude(ClaudeEvent::MessageStart), cx);
    for id in &ids {
        call_starts(&tx, "read_note", cx);
        let before = tool_lines(&ws, cx).len();
        input(&tx, "", cx);
        input(&tx, "{\"id_or_", cx);
        input(&tx, &format!("slug\": \"{}", id.0), cx);
        assert_eq!(tool_lines(&ws, cx).len(), before, "no line without its name");
        input(&tx, "\"", cx);
        assert_eq!(tool_lines(&ws, cx).len(), before + 1);
        input(&tx, "}", cx);
        ev(&tx, RunEvent::Claude(ClaudeEvent::BlockEnd), cx);
    }
    let live = |t: &str| format!("Reading \u{201C}{t}\u{201D}\u{2026}");
    assert_eq!(drawn(&ws, cx), [(live("Alpha"), true, false), (live("Beta"), true, false)]);
    assert_eq!(words(&ws, cx), live("Gamma"), "the last is the state line's");
    assert!(cx.debug_bounds("agent-step-1").is_some());
    let row = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| {
        ws.read_with(cx, |ws, cx| {
            let c = ws.chat.read(cx);
            match view(&c.agent_log, true, &c.steps, &c.opened_steps, super::look()).remove(0).items.remove(0) {
                Item::Step(s) => super::spoken_step(&s),
                g => panic!("{g:?}"),
            }
        })
    };
    assert_eq!(row(&ws, cx), format!("{}, not started", live("Alpha")));

    // The calls, in another order: each marks its own line, no words move.
    let done = |t: &str| format!("Read \u{201C}{t}\u{201D}");
    bridge("read_note", json!({ "id_or_slug": ids[1].0.to_string() }), cx);
    assert_eq!(drawn(&ws, cx), [(live("Alpha"), true, false), (done("Beta"), false, false)]);
    bridge("read_note", json!({ "id_or_slug": ids[0].0.to_string() }), cx);
    bridge("read_note", json!({ "id_or_slug": ids[2].0.to_string() }), cx);
    assert_eq!(drawn(&ws, cx), [(done("Alpha"), false, false), (done("Beta"), false, false)]);
    assert_eq!(words(&ws, cx), live("Gamma"));
    assert_eq!(tool_lines(&ws, cx).len(), 3, "the bridge adds no line");
    let told: Vec<_> = std::iter::from_fn(|| events.try_recv().ok()).filter(|e| matches!(e, TurnEvent::Tool { .. })).collect();
    let want: Vec<_> = ["Alpha", "Beta", "Gamma"].map(|t| TurnEvent::Tool { name: "read_note".into(), label: Some(live(t)) }).into();
    assert_eq!(told, want, "each told once");
}

/// A search's words, in pieces: nothing nameless in between; "Thinking…"
/// stays till it's known.
#[gpui::test]
fn a_searchs_words_come_whole(cx: &mut TestAppContext) {
    let _g = guard("pieces");
    let (ws, cx) = open(cx);
    let tx = send(&ws, cx);
    ev(&tx, RunEvent::Claude(ClaudeEvent::MessageStart), cx);
    ev(&tx, RunEvent::Claude(ClaudeEvent::Delta("Let me look.".into())), cx);
    assert_eq!(words(&ws, cx), "Writing\u{2026}", "text streams");
    call_starts(&tx, "search", cx);
    assert!(cx.debug_bounds("agent-working-words").is_some(), "still there while the call is written");
    for piece in ["", "{\"que", "ry\": \"a \\\"b", "\\\" {c, "] {
        input(&tx, piece, cx);
        assert_eq!((tool_lines(&ws, cx).len(), words(&ws, cx)), (0, "Thinking\u{2026}".into()), "{piece}");
    }
    input(&tx, "d\"}", cx);
    assert_eq!(words(&ws, cx), "Searching for \u{201C}a \"b\" {c, d\u{201D}\u{2026}");
}

/// An edit has its name while its text is still being written, wherever
/// the text comes; its Undo is on that line.
#[gpui::test]
fn an_edit_is_named_before_its_text_is_written(cx: &mut TestAppContext) {
    let _g = guard("long");
    let (ws, cx) = open(cx);
    let id = three_notes(&ws, cx)[0];
    let tx = send(&ws, cx);
    call_starts(&tx, "append_to_note", cx);
    input(&tx, &format!("{{\"id_or_slug\": \"{}\", \"markdown\": \"SYNC", id.0), cx);
    assert_eq!(words(&ws, cx), "Adding to \u{201C}Alpha\u{201D}\u{2026}");
    input(&tx, " TEST added\"}", cx);
    ev(&tx, RunEvent::Claude(ClaudeEvent::BlockEnd), cx);
    // The text first: named once the note is known.
    call_starts(&tx, "append_to_note", cx);
    input(&tx, "{\"markdown\": \"SYNC TEST more, \\\"id_or_slug\\\": \\\"no\\\"\", ", cx);
    assert_eq!(tool_lines(&ws, cx).len(), 1, "not yet");
    input(&tx, &format!("\"id_or_slug\": \"{}\"}}", id.0), cx);
    assert_eq!(tool_lines(&ws, cx).len(), 2);
    assert_eq!(drawn(&ws, cx), [("Adding to \u{201C}Alpha\u{201D}\u{2026}".into(), true, false)]);
    bridge("append_to_note", json!({ "id_or_slug": id.0.to_string(), "markdown": "SYNC TEST added" }), cx);
    let entry = crate::ai_journal::journal().entries.last().map(|e| e.id);
    assert!(entry.is_some());
    let journals = ws.read_with(cx, |ws, cx| (1..=2).map(|at| ws.chat.read(cx).steps[&at].journal).collect::<Vec<_>>());
    assert_eq!(journals, [entry, None], "the first call's own line has the Undo");
}

/// A locked note: the general words at every stage, and nothing of the
/// note. So for a note that isn't there.
#[gpui::test]
fn a_locked_note_is_only_a_note_while_its_call_is_written(cx: &mut TestAppContext) {
    let _g = guard("locked-stream");
    let (ws, cx) = open(cx);
    let id = three_notes(&ws, cx)[0];
    crate::persistence::with_conn(|c| crate::ai_lock::set_locked_in(c, &[id], true).unwrap());
    let slug = ws.read_with(cx, |ws, cx| ws.lib(cx).slug(id).unwrap().to_string());
    let tx = send(&ws, cx);
    for target in [slug.as_str(), "no-such-note"] {
        call_starts(&tx, "read_note", cx);
        input(&tx, &format!("{{\"id_or_slug\": \"{target}\""), cx);
        assert_eq!(words(&ws, cx), "Reading a note\u{2026}");
        input(&tx, "}", cx);
        ev(&tx, RunEvent::Claude(ClaudeEvent::BlockEnd), cx);
        bridge("read_note", json!({ "id_or_slug": target }), cx);
        assert_eq!(words(&ws, cx), "Reading a note\u{2026}");
    }
    let all = ws.read_with(cx, |ws, cx| format!("{:?} {:?}", ws.chat.read(cx).steps, ws.chat.read(cx).agent_log));
    assert!(!all.contains("Alpha") && !all.contains(&slug) && !all.contains("no-such-note"), "{all}");
}

/// Stopped while the calls wait: none of them looks done, and one still
/// being written leaves no line.
#[gpui::test]
fn stopped_before_they_are_made_the_calls_arent_done(cx: &mut TestAppContext) {
    let _g = guard("stop-waiting");
    let (ws, cx) = open(cx);
    let tx = send(&ws, cx);
    for q in ["a", "b"] {
        call_starts(&tx, "search", cx);
        input(&tx, &json!({ "query": q }).to_string(), cx);
        ev(&tx, RunEvent::Claude(ClaudeEvent::BlockEnd), cx);
    }
    call_starts(&tx, "search", cx);
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, cx| c.stop(cx)));
    cx.run_until_parked();
    let d = drawn(&ws, cx);
    assert_eq!(d.len(), 2, "{d:?}");
    assert!(d.iter().all(|(_, waiting, failed)| !waiting && *failed), "{d:?}");
    // Each ✕ is a row of its own, not in a fold (ai-steps-live.md).
    assert_eq!((folds(cx), lines(cx)), (vec![], vec![1, 2]));
}

/// A call without arguments is named when it's written; the message after
/// the calls says they were made.
#[gpui::test]
fn a_call_without_arguments_and_the_next_message(cx: &mut TestAppContext) {
    let _g = guard("no-args");
    let (ws, cx) = open(cx);
    let tx = send(&ws, cx);
    for _ in 0..2 {
        call_starts(&tx, "list_notes", cx);
        input(&tx, "{}", cx);
        ev(&tx, RunEvent::Claude(ClaudeEvent::BlockEnd), cx);
        assert_eq!(words(&ws, cx), "Listing notes\u{2026}");
    }
    assert_eq!(drawn(&ws, cx), [("Listing notes\u{2026}".into(), true, false)]);
    // Text in the same message doesn't mean they were made.
    let waits = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| ws.chat.read(cx).steps.values().filter(|s| s.waiting).count());
    ev(&tx, RunEvent::Claude(ClaudeEvent::Delta(String::new())), cx);
    assert_eq!(waits(&ws, cx), 2);
    ev(&tx, RunEvent::Claude(ClaudeEvent::MessageStart), cx);
    assert_eq!(waits(&ws, cx), 0);
    assert_eq!(drawn(&ws, cx), [("Listed notes".into(), false, false)]);
}

/// Live gets whole messages, arguments and all.
#[gpui::test]
fn a_live_step_has_its_name(cx: &mut TestAppContext) {
    let _g = guard("live");
    let (ws, cx) = open(cx);
    let id = three_notes(&ws, cx)[1];
    let (tx, rx) = async_channel::unbounded();
    ws.update(cx, |ws, cx| {
        ws.chat.update(cx, |c, _| c.agent_streaming = true);
        ws.spawn_live_claude_pump(rx, cx);
    });
    for args in [json!({ "id_or_slug": id.0.to_string() }), json!({ "id_or_slug": "none" })] {
        tx.send_blocking(crate::live::LiveEvent::ToolCall("mcp__learning-skills-app__read_note".into(), args)).unwrap();
    }
    cx.executor().advance_clock(crate::app::Workspace::LIVE_POLL);
    cx.run_until_parked();
    assert_eq!(drawn(&ws, cx), [("Reading \u{201C}Beta\u{201D}\u{2026}".into(), true, false)]);
    bridge("read_note", json!({ "id_or_slug": id.0.to_string() }), cx);
    assert_eq!(drawn(&ws, cx), [("Read \u{201C}Beta\u{201D}".into(), false, false)]);
}

/// A long text written into a note doesn't draw the panel again for each
/// piece; the piece that names the step does.
#[gpui::test]
fn a_notes_text_streaming_in_redraws_nothing(cx: &mut TestAppContext) {
    let _g = guard("quiet");
    let (ws, cx) = open(cx);
    let id = three_notes(&ws, cx)[0];
    let tx = send(&ws, cx);
    call_starts(&tx, "write_note", cx);
    let told = std::rc::Rc::new(std::cell::Cell::new(0));
    let chat = ws.read_with(cx, |ws, _| ws.chat.clone());
    let n = told.clone();
    let _sub = cx.update(|_, cx| cx.observe(&chat, move |_, _| n.set(n.get() + 1)));
    input(&tx, &format!("{{\"id_or_slug\": \"{}\", \"markdown\": \"", id.0), cx);
    assert!(told.get() > 0, "named: drawn");
    told.set(0);
    for _ in 0..20 {
        input(&tx, "SYNC TEST words ", cx);
    }
    assert_eq!(told.get(), 0);
}

/// A run that fails while a call is written: the error is the last line.
#[gpui::test]
fn a_call_cut_off_by_an_error_leaves_no_line(cx: &mut TestAppContext) {
    let _g = guard("cut-off");
    let (ws, cx) = open(cx);
    let tx = send(&ws, cx);
    call_starts(&tx, "search", cx);
    ev(&tx, RunEvent::Err("it broke".into()), cx);
    ev(&tx, RunEvent::Done, cx);
    assert!(tool_lines(&ws, cx).is_empty());
    assert!(ws.read_with(cx, |ws, cx| matches!(ws.chat.read(cx).agent_log.last(), Some(Line::Error(_)))));
}

// ---- The steps close when the turn ends (owner-fixes-526.md, A2) ----

fn text(tx: &async_channel::Sender<RunEvent>, t: &str, cx: &mut VisualTestContext) {
    ev(tx, RunEvent::Claude(ClaudeEvent::MessageStart), cx);
    ev(tx, RunEvent::Claude(ClaudeEvent::Delta(t.into())), cx);
}

/// The folded lines drawn, by where they start.
fn folds(cx: &mut VisualTestContext) -> Vec<usize> {
    (0..40).filter(|i| cx.debug_bounds(Box::leak(format!("agent-steps-fold-{i}").into_boxed_str())).is_some()).collect()
}

/// The steps drawn, each a line of its own.
fn lines(cx: &mut VisualTestContext) -> Vec<usize> {
    (0..40).filter(|i| cx.debug_bounds(Box::leak(format!("agent-step-{i}").into_boxed_str())).is_some()).collect()
}

/// Scrolled back to the chat's start: a new message goes to the room's top
/// (`agent_panel::render`), and the turn before it is above, out of sight.
fn to_the_start(ws: &Entity<Workspace>, cx: &mut VisualTestContext) {
    ws.update(cx, |ws, cx| {
        ws.agent_scroll.set_offset(gpui::point(gpui::px(0.), gpui::px(0.)));
        cx.notify();
    });
    cx.run_until_parked();
}

fn click(what: &'static str, cx: &mut VisualTestContext) {
    let b = cx.debug_bounds(what).unwrap_or_else(|| panic!("{what} isn't drawn"));
    cx.simulate_click(b.center(), gpui::Modifiers::none());
    cx.run_until_parked();
}

#[gpui::test]
fn a_click_opens_the_steps_and_a_click_on_the_same_line_closes_them(cx: &mut TestAppContext) {
    let _g = guard("toggle");
    let (ws, cx) = open(cx);
    // A note that is there: one that isn't is a row of its own (step 1).
    let id = ws.read_with(cx, |ws, _| ws.current.unwrap());
    let tx = send(&ws, cx);
    tool(&tx, "search", json!({ "query": "a" }), cx);
    tool(&tx, "read_note", json!({ "id_or_slug": id.0.to_string() }), cx);
    text(&tx, "Here.", cx);
    ev(&tx, RunEvent::Done, cx);
    assert_eq!((folds(cx), lines(cx)), (vec![1], vec![]), "closed");
    click("agent-steps-fold-1", cx);
    assert_eq!((folds(cx), lines(cx)), (vec![1], vec![1, 2]), "open, its line still there");
    click("agent-steps-fold-1", cx);
    assert_eq!((folds(cx), lines(cx)), (vec![1], vec![]), "closed again");
}

#[gpui::test]
fn text_between_the_steps_still_leaves_one_closed_line(cx: &mut TestAppContext) {
    let _g = guard("between");
    let (ws, cx) = open(cx);
    let id = three_notes(&ws, cx)[0].0.to_string();
    let tx = send(&ws, cx);
    tool(&tx, "search", json!({ "query": "a" }), cx); // 1
    text(&tx, "Let me read it.", cx); // 2
    tool(&tx, "read_note", json!({ "id_or_slug": id }), cx); // 3
    tool(&tx, "append_to_note", json!({ "id_or_slug": id, "markdown": "SYNC TEST one" }), cx); // 4
    text(&tx, "Once more.", cx); // 5
    tool(&tx, "search", json!({ "query": "b" }), cx); // 6
    text(&tx, "Done.", cx); // 7
    ev(&tx, RunEvent::Done, cx);
    assert_eq!((folds(cx), lines(cx)), (vec![1], vec![4]), "one line for the turn, and the edit's own");
    let texts = ws.read_with(cx, |ws, cx| ws.chat.read(cx).agent_log.iter().filter(|l| matches!(l, Line::Assistant(t) if !t.is_empty())).count());
    assert_eq!(texts, 3, "the texts stay");
    // The edit doesn't move or lose its Undo, open or closed.
    let closed = cx.debug_bounds("agent-step-4").unwrap();
    assert!(cx.debug_bounds("agent-step-undo-4").is_some());
    click("agent-steps-fold-1", cx);
    assert_eq!((folds(cx), lines(cx)), (vec![1], vec![1, 3, 4, 6]));
    click("agent-steps-fold-1", cx);
    assert_eq!(cx.debug_bounds("agent-step-4").unwrap(), closed);
    click("agent-step-undo-4", cx);
    assert!(cx.debug_bounds("agent-step-undone-4").is_some(), "Undo works with the line closed");
}

#[gpui::test]
fn a_stopped_turns_steps_are_closed_too(cx: &mut TestAppContext) {
    let _g = guard("stopped-closed");
    let (ws, cx) = open(cx);
    let tx = send(&ws, cx);
    for q in ["a", "b", "c"] {
        tool(&tx, "search", json!({ "query": q }), cx);
    }
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, cx| c.stop(cx)));
    cx.run_until_parked();
    assert_eq!((folds(cx), lines(cx)), (vec![1], vec![3]), "the one stopped stays a row");
}

#[gpui::test]
fn a_failed_turns_steps_are_closed_too(cx: &mut TestAppContext) {
    let _g = guard("failed-closed");
    let (ws, cx) = open(cx);
    let tx = send(&ws, cx);
    tool(&tx, "search", json!({ "query": "a" }), cx);
    ev(&tx, RunEvent::Err("it broke".into()), cx);
    ev(&tx, RunEvent::Done, cx);
    assert_eq!((folds(cx), lines(cx)), (vec![], vec![1]), "its one step failed: a row, nothing to fold");
}

/// Only edits: their lines, and nothing to fold.
#[gpui::test]
fn a_turn_with_only_edits_has_no_fold(cx: &mut TestAppContext) {
    let _g = guard("edits");
    let (ws, cx) = open(cx);
    let id = three_notes(&ws, cx)[0].0.to_string();
    let tx = send(&ws, cx);
    for n in 0..2 {
        tool(&tx, "append_to_note", json!({ "id_or_slug": id, "markdown": format!("SYNC TEST {n}") }), cx);
        text(&tx, "Added.", cx);
    }
    ev(&tx, RunEvent::Done, cx);
    assert_eq!((folds(cx), lines(cx)), (vec![], vec![1, 3]));
    assert!(cx.debug_bounds("agent-step-undo-1").is_some() && cx.debug_bounds("agent-step-undo-3").is_some());
}

/// What he opened closes at the turn's end, and at the next turn.
#[gpui::test]
fn the_end_of_a_turn_and_a_new_one_close_what_was_opened(cx: &mut TestAppContext) {
    let _g = guard("next");
    let (ws, cx) = open(cx);
    let tx = send(&ws, cx);
    // Two steps: one alone would be its own words, with nothing to open.
    tool(&tx, "search", json!({ "query": "a" }), cx);
    tool(&tx, "search", json!({ "query": "b" }), cx);
    text(&tx, "Here", cx);
    click("agent-steps-fold-1", cx);
    assert_eq!(lines(cx), [1, 2], "opened while the answer streams");
    ev(&tx, RunEvent::Done, cx);
    assert_eq!(lines(cx), [0; 0], "closed when it's finished");
    click("agent-steps-fold-1", cx);
    assert_eq!(lines(cx), [1, 2]);
    let tx = send(&ws, cx);
    assert_eq!(lines(cx), [0; 0], "a new turn closes the earlier one");
    to_the_start(&ws, cx);
    // Opened again during the new turn: its end leaves that one alone.
    click("agent-steps-fold-1", cx);
    text(&tx, "Yes.", cx);
    ev(&tx, RunEvent::Done, cx);
    assert_eq!(lines(cx), [1, 2]);
}

/// Live: a turn's steps close at its result, and the next words he says
/// close what he opened.
#[gpui::test]
fn a_live_turns_steps_close_too(cx: &mut TestAppContext) {
    let _g = guard("live-close");
    let (ws, cx) = open(cx);
    let (tx, rx) = async_channel::unbounded();
    ws.update(cx, |ws, cx| {
        ws.chat.update(cx, |c, _| {
            c.agent_log.push(Line::User("SYNC TEST".into()));
            c.agent_streaming = true;
        });
        ws.spawn_live_claude_pump(rx, cx);
    });
    let say = |e: crate::live::LiveEvent, cx: &mut VisualTestContext| {
        tx.send_blocking(e).unwrap();
        cx.executor().advance_clock(crate::app::Workspace::LIVE_POLL);
        cx.run_until_parked();
    };
    let search = |q: &str| crate::live::LiveEvent::ToolCall("mcp__learning-skills-app__search".into(), json!({ "query": q }));
    say(search("a"), cx);
    say(crate::live::LiveEvent::AssistantText("One moment.".into()), cx);
    say(search("b"), cx);
    say(crate::live::LiveEvent::AssistantText("Here.".into()), cx);
    say(crate::live::LiveEvent::Result, cx);
    assert_eq!((folds(cx), lines(cx)), (vec![1], vec![]));
    click("agent-steps-fold-1", cx);
    assert_eq!(lines(cx), [1, 3]);
    ws.update(cx, |ws, cx| ws.dispatch_live_utterance("SYNC TEST again".into(), cx));
    cx.run_until_parked();
    assert_eq!(lines(cx), [0; 0]);
}

/// A chat loaded again: one line a turn, by the stored names, and it says
/// that a turn was stopped.
#[gpui::test]
fn a_loaded_chat_has_one_closed_line_a_turn(cx: &mut TestAppContext) {
    let _g = guard("loaded");
    let (ws, cx) = open(cx);
    let t = |tool: &str| super::stored_line(tool, None);
    let say = |s: &str| Line::Assistant(s.into());
    let log = vec![
        Line::User("q".into()),
        t("search"), // 1
        say("Hm."),
        t("read_note"), // 3
        t("write_note"), // 4
        say("Done."),
        Line::User("again".into()),
        t("search"), // 7
        Line::System(crate::chat::STOPPED.into()),
    ];
    ws.update(cx, |ws, cx| {
        ws.chat.update(cx, |c, cx| {
            c.show_chat(Some(1), log, None);
            cx.notify();
        })
    });
    cx.run_until_parked();
    assert_eq!((folds(cx), lines(cx)), (vec![1, 7], vec![4]));
}

// ---- Web searches and pages (ai-web-tools.md, phase 2, step 4) ----

fn web_call(tx: &async_channel::Sender<RunEvent>, id: &str, tool: &str, args: &serde_json::Value, cx: &mut VisualTestContext) {
    let line = json!({ "type": "stream_event", "event": { "type": "content_block_start", "content_block": { "type": "tool_use", "id": id, "name": tool, "input": {} } } });
    ev(tx, RunEvent::Claude(crate::agent_panel::parse_stream_line(&line.to_string()).unwrap()), cx);
    input(tx, &args.to_string(), cx);
    ev(tx, RunEvent::Claude(ClaudeEvent::BlockEnd), cx);
}

/// A call's result, as Claude Code writes it.
fn web_line(id: &str, r: serde_json::Value) -> serde_json::Value {
    json!({ "type": "user", "tool_use_result": r, "message": { "role": "user", "content": [{ "tool_use_id": id, "type": "tool_result", "content": "x", "is_error": r.is_string() }] } })
}

fn web_result(tx: &async_channel::Sender<RunEvent>, id: &str, r: serde_json::Value, cx: &mut VisualTestContext) {
    ev(tx, RunEvent::Claude(crate::agent_panel::parse_stream_line(&web_line(id, r).to_string()).unwrap()), cx);
}

fn page(url: &str) -> serde_json::Value {
    json!({ "bytes": 1, "code": 200, "codeText": "OK", "result": "x", "durationMs": 1, "url": url })
}

fn links(query: &str, url: &str) -> serde_json::Value {
    json!({ "query": query, "results": [{ "tool_use_id": "s", "content": [{ "title": "t", "url": url }] }] })
}

/// The search by its words and the page by its site, named while they're
/// written, ticked when they're over; and what the turn folds to.
#[gpui::test]
fn a_web_search_and_a_page_say_what_they_do(cx: &mut TestAppContext) {
    let _g = guard("web-steps");
    crate::persistence::write_meta(crate::web_pages::KEY, "1");
    let (ws, cx) = open(cx);
    let tx = send(&ws, cx);
    ev(&tx, RunEvent::Claude(ClaudeEvent::MessageStart), cx);
    web_call(&tx, "a", "WebSearch", &json!({ "query": "minor  scales", "mode": "standard" }), cx);
    assert_eq!(words(&ws, cx), "Searching the web for \u{201C}minor scales\u{201D}\u{2026}");
    web_result(&tx, "a", links("minor scales", "https://www.scales.example/minor?key=a"), cx);
    ev(&tx, RunEvent::Claude(ClaudeEvent::MessageStart), cx);
    web_call(&tx, "b", "WebFetch", &json!({ "url": "https://www.scales.example/minor?key=a", "prompt": "x" }), cx);
    assert_eq!(words(&ws, cx), "Reading www.scales.example\u{2026}");
    web_result(&tx, "b", page("https://www.scales.example/minor?key=a"), cx);
    assert_eq!(tool_lines(&ws, cx), ["WebSearch", "WebFetch"], "stored by the tools' names, as the others");
    ev(&tx, RunEvent::Claude(ClaudeEvent::Delta("Here".into())), cx);
    let fold = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| {
        let c = ws.chat.read(cx);
        view(&c.agent_log, c.agent_streaming, &c.steps, &c.opened_steps, super::look()).into_iter().filter_map(|b| b.folded).collect::<Vec<_>>()
    });
    assert_eq!(fold(cx), ["Searched the web once, read a web page"]);
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, cx| { c.toggle_steps(1); cx.notify(); }));
    cx.run_until_parked();
    assert_eq!(drawn(&ws, cx), [("Searched the web for \u{201C}minor scales\u{201D}".into(), false, false), ("Read www.scales.example".into(), false, false)]);
    // The whole address, on hover.
    let at = cx.debug_bounds("agent-step-2").expect("drawn").center();
    cx.simulate_mouse_move(at, None, gpui::Modifiers::default());
    cx.executor().advance_clock(std::time::Duration::from_secs(2));
    cx.run_until_parked();
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    assert!(cx.debug_bounds("tooltip").is_some());
    let whole = ws.read_with(cx, |ws, cx| [1, 2].map(|i| ws.chat.read(cx).steps[&i].whole.clone().unwrap()));
    assert_eq!(whole, ["minor  scales", "https://www.scales.example/minor?key=a"]);
}

/// A long search's running line ends inside the panel.
#[gpui::test]
fn a_long_searchs_line_stays_in_the_panel(cx: &mut TestAppContext) {
    let _g = guard("web-wide");
    let (ws, cx) = open(cx);
    let tx = send(&ws, cx);
    ev(&tx, RunEvent::Claude(ClaudeEvent::MessageStart), cx);
    web_call(&tx, "a", "WebSearch", &json!({ "query": "what is the relative minor of E flat major and how are the scales related" }), cx);
    let (words, panel) = (cx.debug_bounds("agent-working-words").unwrap(), cx.debug_bounds("agent-panel").unwrap());
    assert!(words.right() <= panel.right(), "{words:?} in {panel:?}");
}

/// As in a real turn: two pages asked for, and the second one's refusal
/// comes before the first one's page. Each goes to its own step, and the
/// turn doesn't say that it stopped.
#[gpui::test]
fn overlapping_results_go_to_their_own_steps(cx: &mut TestAppContext) {
    let _g = guard("web-overlap");
    crate::persistence::write_meta(crate::web_pages::KEY, "1");
    let (ws, cx) = open(cx);
    let tx = send(&ws, cx);
    ev(&tx, RunEvent::Claude(ClaudeEvent::MessageStart), cx);
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, _| c.web_found.insert("https://good.example/".into())));
    web_call(&tx, "a", "WebFetch", &json!({ "url": "https://good.example/", "prompt": "x" }), cx);
    web_call(&tx, "b", "WebFetch", &json!({ "url": "https://bad.example/?q=note", "prompt": "x" }), cx);
    // The one named last is the running line; both are waited for.
    let steps = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| {
        let s = &ws.chat.read(cx).steps;
        [1, 2].map(|i| (if s[&i].waiting { s[&i].live.clone() } else { s[&i].done.clone() }, s[&i].missed))
    });
    assert_eq!(steps(cx), [("Reading good.example\u{2026}".into(), false), ("Reading bad.example\u{2026}".into(), false)]);
    web_result(&tx, "b", json!("Error: That address wasn't given"), cx);
    assert_eq!(steps(cx), [("Reading good.example\u{2026}".into(), false), ("Couldn't open bad.example".into(), true)]);
    web_result(&tx, "a", page("https://good.example/"), cx);
    assert_eq!(steps(cx), [("Read good.example".into(), false), ("Couldn't open bad.example".into(), true)]);
    ev(&tx, RunEvent::Claude(ClaudeEvent::MessageStart), cx);
    ev(&tx, RunEvent::Claude(ClaudeEvent::Delta("Here".into())), cx);
    ev(&tx, RunEvent::Claude(ClaudeEvent::Result { text: "Here".into(), is_error: false, session: None, resume_failed: false }), cx);
    let fold = ws.read_with(cx, |ws, cx| {
        let c = ws.chat.read(cx);
        view(&c.agent_log, c.agent_streaming, &c.steps, &c.opened_steps, super::look()).into_iter().filter_map(|b| b.folded).collect::<Vec<_>>()
    });
    // One step in it: the line is that step's own words (step 3).
    assert_eq!(fold, ["Read good.example"], "the page not opened isn't in it");
    assert_eq!(lines(cx), [2], "it's a row beside it");
}

/// A result that comes while the next call is being written changes
/// neither that call nor its words.
#[gpui::test]
fn a_result_during_the_next_call_leaves_it_alone(cx: &mut TestAppContext) {
    let _g = guard("web-between");
    crate::persistence::write_meta(crate::web_pages::KEY, "1");
    let (ws, cx) = open(cx);
    let tx = send(&ws, cx);
    ev(&tx, RunEvent::Claude(ClaudeEvent::MessageStart), cx);
    web_call(&tx, "a", "WebSearch", &json!({ "query": "one" }), cx);
    ev(&tx, RunEvent::Claude(ClaudeEvent::WebUse { id: "b".into(), tool: "WebSearch".into() }), cx);
    input(&tx, "{\"query\": \"tw", cx);
    web_result(&tx, "a", links("one", "https://a.example/"), cx);
    input(&tx, "o\"}", cx);
    let steps = ws.read_with(cx, |ws, cx| {
        let s = &ws.chat.read(cx).steps;
        [1, 2].map(|i| (s[&i].live.clone(), s[&i].waiting))
    });
    assert_eq!(steps, [("Searching the web for \u{201C}one\u{201D}\u{2026}".into(), false), ("Searching the web for \u{201C}two\u{201D}\u{2026}".into(), true)]);
}

/// A page is named by its address, before what's asked about it is
/// written.
#[gpui::test]
fn a_page_is_named_as_soon_as_its_address_is_written(cx: &mut TestAppContext) {
    let _g = guard("web-early");
    let (ws, cx) = open(cx);
    let tx = send(&ws, cx);
    ev(&tx, RunEvent::Claude(ClaudeEvent::MessageStart), cx);
    ev(&tx, RunEvent::Claude(ClaudeEvent::WebUse { id: "a".into(), tool: "WebFetch".into() }), cx);
    input(&tx, "{\"url\": \"https://a.example/x\", \"prompt\": \"What", cx);
    assert_eq!(words(&ws, cx), "Reading a.example\u{2026}");
}

/// Live shows the same, and tells them apart the same way.
#[gpui::test]
fn live_shows_web_steps_too(cx: &mut TestAppContext) {
    let _g = guard("web-live");
    crate::persistence::write_meta(crate::web_pages::KEY, "1");
    let (ws, cx) = open(cx);
    let (tx, rx) = async_channel::unbounded();
    ws.update(cx, |ws, cx| {
        ws.chat.update(cx, |c, _| {
            c.agent_streaming = true;
            c.web_found.insert("https://good.example/".into());
        });
        ws.spawn_live_claude_pump(rx, cx);
    });
    let call = |id: &str, tool: &str, input: serde_json::Value| json!({ "type": "tool_use", "id": id, "name": tool, "input": input });
    let asked = json!({ "type": "assistant", "message": { "content": [call("a", "WebFetch", json!({ "url": "https://good.example/" })), call("b", "WebFetch", json!({ "url": "http://localhost/" })), call("c", "WebSearch", json!({ "query": "x" }))] } });
    for line in [asked, web_line("b", json!("Error: no")), web_line("a", page("https://good.example/"))] {
        for e in crate::live::parse_events(&line) {
            tx.send_blocking(e).unwrap();
        }
    }
    cx.run_until_parked();
    let steps = ws.read_with(cx, |ws, cx| {
        let s = &ws.chat.read(cx).steps;
        [0, 1, 2].map(|i| (if s[&i].waiting { s[&i].live.clone() } else { s[&i].done.clone() }, s[&i].missed))
    });
    assert_eq!(steps, [("Read good.example".into(), false), ("Couldn't open a web page".into(), true), ("Searching the web for \u{201C}x\u{201D}\u{2026}".into(), false)]);
}

/// On hover, what's cut says so: with "Ask" off he sees there what was
/// sent.
#[test]
fn a_text_cut_on_hover_ends_in_dots() {
    let whole = |n: usize| step("WebSearch", json!({ "query": "é".repeat(n) }), Activity::Working).whole.unwrap();
    assert_eq!(whole(2000), "é".repeat(2000));
    assert_eq!(whole(2001), "é".repeat(1999) + "\u{2026}");
}

#[test]
fn web_steps_in_words() {
    use super::{Shown, mark, spoken_step, stored_words, summary};
    let shown = |kind, waiting, missed| Shown { at: 1, tool: String::new(), words: "W".into(), kind, failed: false, waiting, missed, journal: None, whole: None, why: None };
    assert_eq!(spoken_step(&shown(Kind::Web, true, false)), "W, running");
    assert_eq!(spoken_step(&shown(Kind::Page, false, true)), "W, failed");
    assert_eq!([(true, false), (false, true), (false, false)].map(|(w, m)| mark(&shown(Kind::Page, w, m))), ["\u{00B7}", "\u{2715}", "\u{2713}"]);
    assert_eq!(summary(&[Kind::Web, Kind::Search, Kind::Web, Kind::Page, Kind::Page, Kind::PageMissed, Kind::PageMissed]), "Searched the web 2 times, searched once and 4 more steps");
    // Opened again: by the stored names.
    assert_eq!((stored_words("WebSearch"), stored_words("WebFetch")), ("Searched the web".into(), "Read a web page".into()));
    let mut s = step("WebSearch", json!({ "query": "x" }), Activity::Working);
    s.ended(false);
    assert_eq!(s.done, "Couldn't search the web for \u{201C}x\u{201D}");
}

// ---- One live line, or the last three (ai-steps-live.md) ----

/// The note open in the window, read `n` times; no answer yet.
fn reads(n: usize, ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> async_channel::Sender<RunEvent> {
    let id = ws.read_with(cx, |ws, _| ws.current.unwrap());
    let tx = send(ws, cx);
    for _ in 0..n {
        tool(&tx, "read_note", json!({ "id_or_slug": id.0.to_string() }), cx);
    }
    tx
}

fn set(look: super::Look, ws: &Entity<Workspace>, cx: &mut VisualTestContext) {
    use crate::settings_overlay::SettingsHost;
    ws.update_in(cx, |ws, window, cx| { ws.store_setting(&crate::settings::Change::StepsLook(look), window, cx); });
    cx.run_until_parked();
}

/// 15 reads, no answer yet: in one line, no step row and the count of
/// all 15; in the last three, the fold and two rows.
#[gpui::test]
fn fifteen_reads_are_one_live_line_or_three(cx: &mut TestAppContext) {
    let _g = guard("look-15");
    let (ws, cx) = open(cx);
    let _tx = reads(15, &ws, cx);
    assert_eq!((folds(cx), lines(cx)), (vec![], vec![]), "one line");
    assert!(cx.debug_bounds("agent-working-words").is_some() && cx.debug_bounds("agent-steps-count").is_some());
    assert_eq!(live_count(&ws, cx), Some(15));
    assert_eq!(super::count_line(15, true, false), "\u{00B7} 15 steps \u{25B8}");
    set(super::Look::LastThree, &ws, cx);
    assert_eq!((folds(cx), lines(cx)), (vec![1], vec![13, 14]), "the fold and the last two");
    assert!(cx.debug_bounds("agent-steps-count").is_none() && cx.debug_bounds("agent-working-words").is_some());
}

/// A click on the line opens all the finished ones; again, closes them.
#[gpui::test]
fn a_click_on_the_live_line_opens_and_closes_the_steps(cx: &mut TestAppContext) {
    let _g = guard("look-open");
    let (ws, cx) = open(cx);
    let _tx = reads(15, &ws, cx);
    click("agent-steps-count", cx);
    assert_eq!(lines(cx), (1..=14).collect::<Vec<_>>(), "the 14 finished; the 15th is the live line's");
    assert_eq!(super::count_line(15, true, true), "\u{00B7} 15 steps \u{25BE}");
    click("agent-steps-count", cx);
    assert_eq!(lines(cx), Vec::<usize>::new());
}

/// The answer starts: today's folded line, the same in both looks.
#[gpui::test]
fn the_answer_folds_them_the_same_in_both_looks(cx: &mut TestAppContext) {
    let _g = guard("look-answer");
    let (ws, cx) = open(cx);
    let tx = reads(4, &ws, cx);
    ev(&tx, RunEvent::Claude(ClaudeEvent::Delta("Here.".into())), cx);
    let one = (folds(cx), lines(cx), live_count(&ws, cx));
    set(super::Look::LastThree, &ws, cx);
    assert_eq!(one, (vec![1], vec![], None));
    assert_eq!((folds(cx), lines(cx), live_count(&ws, cx)), one);
}

/// A question for the owner during the turn: its own card, with its
/// buttons, in both looks.
#[gpui::test]
fn a_question_is_never_folded(cx: &mut TestAppContext) {
    let _g = guard("look-ask");
    let (ws, cx) = open(cx);
    let _tx = reads(5, &ws, cx);
    let (reply, _got) = std::sync::mpsc::channel();
    let id = crate::ai_ask::park("delete_note", json!({ "id_or_slug": "x" }), "Delete \u{201C}SYNC TEST x\u{201D}?".into(), reply).unwrap();
    cx.run_until_parked();
    for look in [super::Look::OneLine, super::Look::LastThree] {
        set(look, &ws, cx);
        for sel in ["ai-ask-card", "ai-ask-keep", "ai-ask-yes"] {
            assert!(cx.debug_bounds(sel).is_some(), "{look:?}: {sel}");
        }
    }
    crate::ai_ask::settle(id, crate::ai_ask::Answer::Keep, |_, _| Ok(vec![]));
}

/// A failed step and a page not opened are rows beside the fold, while
/// the turn runs (in both looks) and after it.
#[test]
fn failed_steps_and_pages_not_opened_are_rows() {
    let mut log = log_of(&["search", "WebFetch", "search", "search", "search", "search"], None);
    let mut steps = searches(6);
    steps.get_mut(&1).unwrap().failed = true;
    steps.insert(2, step("WebFetch", json!({ "url": "https://x.example/" }), Activity::Thinking));
    steps.get_mut(&2).unwrap().missed = true;
    let rows = |b: &super::Block| b.items.iter().map(|i| match i { Item::Step(s) => s.at, g => panic!("{g:?}") }).collect::<Vec<_>>();
    for (look, want) in [(super::Look::OneLine, vec![1, 2]), (super::Look::LastThree, vec![1, 2, 4, 5])] {
        let b = view(&log, true, &steps, &HashSet::new(), look);
        assert_eq!(rows(&b[0]), want, "{look:?}");
        assert_eq!(b[0].folded.as_deref(), Some(if look == super::Look::OneLine { "Searched 3 times" } else { "Searched once" }), "{look:?}");
    }
    log.push(Line::Assistant("Here.".into()));
    let b = view(&log, false, &steps, &HashSet::new(), super::Look::OneLine);
    assert_eq!(rows(&b[0]), [1, 2], "after the turn");
    assert_eq!(b[0].folded.as_deref(), Some("Searched 4 times, then stopped"));
}

/// An edit keeps its row and its journal entry, in its place, in both.
#[test]
fn an_edit_keeps_its_row_in_both_looks() {
    let log = log_of(&["search", "append_to_note", "search", "search", "search"], None);
    let mut steps = searches(5);
    let mut add = step("append_to_note", json!({}), Activity::Writing(Some("SYNC TEST a".into())));
    add.journal = Some(7);
    steps.insert(2, add);
    for look in [super::Look::OneLine, super::Look::LastThree] {
        let b = view(&log, true, &steps, &HashSet::new(), look);
        assert!(b[0].items.iter().any(|i| matches!(i, Item::Step(s) if s.at == 2 && s.journal == Some(7))), "{look:?}: {:?}", b[0].items);
        let ats: Vec<usize> = b[0].items.iter().map(|i| match i { Item::Step(s) => s.at, g => panic!("{g:?}") }).collect();
        assert!(ats.windows(2).all(|w| w[0] < w[1]), "in their place: {ats:?}");
    }
}

/// A locked note read during the turn: its title in nothing drawn or
/// spoken, the live line and its count included, in both looks.
#[gpui::test]
fn a_locked_title_is_not_in_the_live_line(cx: &mut TestAppContext) {
    let _g = guard("look-locked");
    let (ws, cx) = open(cx);
    let (id, title) = ws.read_with(cx, |ws, cx| {
        let id = ws.current.unwrap();
        (id, ws.lib(cx).get(id).unwrap().title.text.clone())
    });
    assert!(!title.trim().is_empty());
    crate::persistence::with_conn(|c| crate::ai_lock::set_locked_in(c, &[id], true).unwrap());
    let tx = send(&ws, cx);
    for _ in 0..3 {
        tool(&tx, "read_note", json!({ "id_or_slug": id.0.to_string() }), cx);
    }
    for look in [super::Look::OneLine, super::Look::LastThree] {
        set(look, &ws, cx);
        let shown = ws.read_with(cx, |ws, cx| {
            let c = ws.chat.read(cx);
            let all_open: HashSet<usize> = (0..c.agent_log.len()).collect();
            let mut all = vec![c.state_words(), crate::ai_mark::spoken(&c.activity)];
            for b in view(&c.agent_log, true, &c.steps, &all_open, look) {
                if let Some(n) = b.live {
                    all.push(super::count_line(n, true, false));
                    all.push(super::spoken_fold(&super::count_words(n), false));
                }
                all.extend(b.folded.iter().map(|w| super::spoken_fold(w, false)));
                all.extend(b.folded);
                for i in b.inside.into_iter().chain(b.items) {
                    match i {
                        Item::Step(s) => all.push(super::spoken_step(&s)),
                        Item::Group { words, steps } | Item::Fold { words, steps, .. } => all.extend(std::iter::once(words).chain(steps.iter().map(super::spoken_step))),
                    }
                }
            }
            all
        });
        for s in &shown {
            assert!(!s.contains(&title), "{look:?}: {s}");
        }
    }
}

/// The switch changes the view during a turn, and is read again at the
/// next start.
#[gpui::test]
fn the_switch_works_during_a_turn_and_after_a_restart(cx: &mut TestAppContext) {
    let _g = guard("look-switch");
    let (ws, cx) = open(cx);
    let _tx = reads(6, &ws, cx);
    assert_eq!(lines(cx), Vec::<usize>::new());
    set(super::Look::LastThree, &ws, cx);
    assert_eq!(lines(cx), [4, 5], "at once, mid-turn");
    assert_eq!(crate::persistence::read_meta(super::LOOK_KEY).as_deref(), Some("three"), "saved");
    super::set_look(super::Look::OneLine);
    cx.update(|_, cx| crate::app::init(cx));
    assert_eq!(super::look(), super::Look::LastThree, "read at the start");
    set(super::Look::OneLine, &ws, cx);
    assert_eq!(lines(cx), Vec::<usize>::new());
}

// Repeated edits to one note fold (docs/tasks/fold-edit-rows.md).

/// Notes made for a test, by title.
fn notes_titled(ws: &Entity<Workspace>, titles: &[&str], cx: &mut VisualTestContext) -> Vec<DocId> {
    ws.update(cx, |ws, cx| {
        ws.shared.update(cx, |sh, _| {
            let ids = titles.iter().map(|t| sh.library.create_note(*t, None).unwrap()).collect();
            crate::persistence::save_changes(&mut sh.library);
            ids
        })
    })
}

fn add(tx: &async_channel::Sender<RunEvent>, id: DocId, n: usize, cx: &mut VisualTestContext) {
    tool(tx, "append_to_note", json!({ "id_or_slug": id.0.to_string(), "markdown": format!("SYNC TEST {n}") }), cx);
}

/// `add`, its call carrying the chat's turn, as a real one does (for
/// "Undo this turn").
fn add_in_turn(ws: &Entity<Workspace>, tx: &async_channel::Sender<RunEvent>, id: DocId, n: usize, cx: &mut VisualTestContext) {
    ev(tx, RunEvent::Claude(ClaudeEvent::ToolUse("mcp__learning-skills-app__append_to_note".into())), cx);
    let turn = ws.read_with(cx, |ws, cx| ws.chat.read(cx).journal_turn);
    let (reply, _got) = std::sync::mpsc::channel();
    let mut call = crate::mcp_bridge::Call::new("append_to_note", json!({ "id_or_slug": id.0.to_string(), "markdown": format!("SYNC TEST {n}") }), reply);
    call.turn = Some(turn);
    gpui::TestAppContext::update(cx, |cx| crate::mcp_bridge::route_call(call, cx));
    cx.run_until_parked();
}

/// The folds of edits as drawn: their first step's line, and their words
/// with the state after them.
fn edit_folds(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<(usize, String)> {
    ws.read_with(cx, |ws, cx| {
        let log = ws.chat.read(cx).agent_log.clone();
        crate::agent_panel::step_blocks(ws, &log, cx)
            .into_iter()
            .flat_map(|b| b.items)
            .filter_map(|it| match it {
                Item::Fold { first, words, steps, .. } => Some((first, words + &crate::agent_panel::fold_now(&steps, ws.lib(cx)).state)),
                _ => None,
            })
            .collect()
    })
}

fn drawn_id(what: String, cx: &mut VisualTestContext) -> bool {
    cx.debug_bounds(Box::leak(what.into_boxed_str())).is_some()
}

fn press(what: String, cx: &mut VisualTestContext) {
    let b = cx.debug_bounds(Box::leak(what.clone().into_boxed_str())).unwrap_or_else(|| panic!("{what} isn't drawn"));
    cx.simulate_click(b.center(), gpui::Modifiers::none());
    cx.run_until_parked();
}

fn added(title: &str, n: usize) -> String {
    format!("Added to \u{201C}{title}\u{201D} {n} times")
}

fn md(ws: &Entity<Workspace>, id: DocId, cx: &mut VisualTestContext) -> Option<String> {
    ws.read_with(cx, |ws, cx| ws.lib(cx).get(id).map(learning_skills_core::format::markdown::to_markdown))
}

/// 1. Five "Added to" one note: one closed row; opened, the five rows,
/// each with its Undo, as before.
#[gpui::test]
fn five_additions_to_one_note_fold_into_one_row(cx: &mut TestAppContext) {
    let _g = guard("fold-five");
    let (ws, cx) = open(cx);
    let a = notes_titled(&ws, &["SYNC TEST A"], cx)[0];
    let tx = send(&ws, cx);
    for n in 1..=5 {
        add(&tx, a, n, cx);
    }
    text(&tx, "Added them.", cx);
    ev(&tx, RunEvent::Done, cx);
    assert_eq!(edit_folds(&ws, cx), vec![(1, added("SYNC TEST A", 5))]);
    assert!(drawn_id("agent-edits-fold-1".into(), cx) && drawn_id("agent-edits-undo-all-1".into(), cx));
    assert_eq!(lines(cx), Vec::<usize>::new(), "closed");
    press("agent-edits-fold-1".into(), cx);
    assert_eq!(lines(cx), vec![1, 2, 3, 4, 5], "open: the five rows, in order");
    for i in 1..=5 {
        assert!(drawn_id(format!("agent-step-undo-{i}"), cx), "row {i} keeps its Undo");
    }
    press("agent-edits-fold-1".into(), cx);
    assert_eq!(lines(cx), Vec::<usize>::new(), "closed again");
}

/// 2. "Made a note" stays its own row, then the additions fold.
#[gpui::test]
fn a_made_note_stays_its_own_row_above_the_fold(cx: &mut TestAppContext) {
    let _g = guard("fold-made");
    let (ws, cx) = open(cx);
    let tx = send(&ws, cx);
    tool(&tx, "create_note", json!({ "title": "SYNC TEST B" }), cx);
    let b = crate::ai_journal::journal().entries.last().and_then(|e| e.notes.first()).map(|t| t.id).expect("made");
    for n in 1..=3 {
        add(&tx, b, n, cx);
    }
    text(&tx, "Done.", cx);
    ev(&tx, RunEvent::Done, cx);
    assert_eq!(edit_folds(&ws, cx), vec![(2, added("SYNC TEST B", 3))]);
    assert_eq!(lines(cx), vec![1], "the made note's row, with its Undo");
    assert!(drawn_id("agent-step-undo-1".into(), cx));
}

/// 3. What breaks a run: answer text, another note, another kind of
/// change. Two notes of one title never fold together.
#[gpui::test]
fn text_another_note_or_another_change_breaks_a_run(cx: &mut TestAppContext) {
    let _g = guard("fold-breaks");
    let (ws, cx) = open(cx);
    let n = notes_titled(&ws, &["SYNC TEST A", "SYNC TEST C", "SYNC TEST same", "SYNC TEST same"], cx);
    let tx = send(&ws, cx);
    add(&tx, n[0], 1, cx); // 1
    add(&tx, n[0], 2, cx); // 2
    text(&tx, "And more.", cx); // 3
    add(&tx, n[0], 3, cx); // 4
    add(&tx, n[0], 4, cx); // 5
    text(&tx, "Elsewhere.", cx); // 6
    add(&tx, n[0], 5, cx); // 7
    add(&tx, n[1], 6, cx); // 8
    add(&tx, n[0], 7, cx); // 9
    text(&tx, "Rewritten.", cx); // 10
    add(&tx, n[0], 8, cx); // 11
    tool(&tx, "write_note", json!({ "id_or_slug": n[0].0.to_string(), "markdown": "SYNC TEST written" }), cx); // 12
    add(&tx, n[0], 9, cx); // 13
    text(&tx, "Same titles.", cx); // 14
    add(&tx, n[2], 10, cx); // 15
    add(&tx, n[3], 11, cx); // 16
    text(&tx, "Done.", cx);
    ev(&tx, RunEvent::Done, cx);
    assert_eq!(edit_folds(&ws, cx), vec![(1, added("SYNC TEST A", 2)), (4, added("SYNC TEST A", 2))], "text splits the run in two");
    assert_eq!(lines(cx), vec![7, 8, 9, 11, 12, 13, 15, 16], "the rest stay rows");
}

/// Undo each of `ids` newest first, by its own row's Undo.
fn undo_rows(rows: &[usize], cx: &mut VisualTestContext) {
    for &i in rows.iter().rev() {
        press(format!("agent-step-undo-{i}"), cx);
    }
}

/// Each fold's entries: undone, and what its undo said.
fn entries_of(ws: &Entity<Workspace>, rows: std::ops::RangeInclusive<usize>, cx: &mut VisualTestContext) -> Vec<(bool, Option<String>)> {
    let ids: Vec<u64> = ws.read_with(cx, |ws, cx| rows.clone().filter_map(|i| ws.chat.read(cx).steps.get(&i).and_then(|s| s.journal)).collect());
    assert_eq!(ids.len(), rows.count());
    let j = crate::ai_journal::journal();
    ids.iter().map(|id| j.entries.iter().find(|e| e.id == *id).map(|e| (e.undone, e.outcome.clone())).unwrap()).collect()
}

/// Two notes of five additions each, in two turns: one undone with Undo
/// All, the other with each row's Undo, newest first.
fn two_folds<'a>(name: &str, cx: &'a mut TestAppContext) -> (Entity<Workspace>, &'a mut VisualTestContext, [DocId; 2], impl Sized + use<>) {
    let g = guard(name);
    let (ws, cx) = open(cx);
    let n = notes_titled(&ws, &["SYNC TEST A", "SYNC TEST B"], cx);
    for (k, &id) in n.iter().enumerate() {
        let tx = send(&ws, cx);
        for i in 1..=5 {
            add(&tx, id, 10 * k + i, cx);
        }
        text(&tx, "Added.", cx);
        ev(&tx, RunEvent::Done, cx);
    }
    // Turn 1's lines are 1..=5 (0 is the question); turn 2's 8..=12.
    assert_eq!(edit_folds(&ws, cx), vec![(1, added("SYNC TEST A", 5)), (8, added("SYNC TEST B", 5))]);
    to_the_start(&ws, cx);
    (ws, cx, [n[0], n[1]], g)
}

/// 4. Undo All does what pressing each Undo, newest first, does.
#[gpui::test]
fn undo_all_is_each_undo_newest_first(cx: &mut TestAppContext) {
    let (ws, cx, [a, b], _g) = two_folds("fold-undo-all", cx);
    let before = (md(&ws, a, cx), md(&ws, b, cx));
    press("agent-edits-undo-all-1".into(), cx);
    press("agent-edits-fold-8".into(), cx);
    undo_rows(&[8, 9, 10, 11, 12], cx);
    let (ma, mb) = (md(&ws, a, cx), md(&ws, b, cx));
    assert!(before.0.as_deref().is_some_and(|m| m.contains("SYNC TEST 5")) && !ma.as_deref().unwrap().contains("SYNC TEST 1"), "{ma:?}");
    assert_eq!(ma.map(|m| m.replace("SYNC TEST A", "T")), mb.map(|m| m.replace("SYNC TEST B", "T")), "the same text");
    assert_eq!(entries_of(&ws, 1..=5, cx), entries_of(&ws, 8..=12, cx), "the same journal state");
    assert_eq!(edit_folds(&ws, cx), vec![(1, added("SYNC TEST A", 5) + " \u{00B7} undone"), (8, added("SYNC TEST B", 5) + " \u{00B7} undone")]);
    assert!(!drawn_id("agent-edits-undo-all-1".into(), cx) && drawn_id("agent-edits-undone-1".into(), cx), "nothing left: Undone");
}

/// 4. A note locked from AI, or deleted, since: Undo All still does what
/// the single Undos do.
#[gpui::test]
fn undo_all_on_a_locked_or_gone_note_is_the_singles(cx: &mut TestAppContext) {
    let (ws, cx, [a, b], _g) = two_folds("fold-undo-locked", cx);
    crate::persistence::with_conn(|c| crate::ai_lock::set_locked_in(c, &[a, b], true).unwrap());
    press("agent-edits-undo-all-1".into(), cx);
    press("agent-edits-fold-8".into(), cx);
    undo_rows(&[8, 9, 10, 11, 12], cx);
    assert_eq!(entries_of(&ws, 1..=5, cx), entries_of(&ws, 8..=12, cx), "locked: the same");
    assert_eq!(md(&ws, a, cx).map(|m| m.replace("SYNC TEST A", "T")), md(&ws, b, cx).map(|m| m.replace("SYNC TEST B", "T")));

}

#[gpui::test]
fn undo_all_on_a_deleted_note_is_the_singles(cx: &mut TestAppContext) {
    let (ws, cx, [c, d], _g) = two_folds("fold-undo-gone", cx);
    ws.update_in(cx, |ws, window, cx| {
        ws.delete_doc_now(c, Some(1), window, cx);
        ws.delete_doc_now(d, Some(1), window, cx);
    });
    cx.run_until_parked();
    // Whatever a single Undo does with the note gone, Undo All does.
    let all = drawn_id("agent-edits-undo-all-1".into(), cx);
    assert_eq!(all, drawn_id("agent-edits-undo-all-8".into(), cx));
    if all {
        press("agent-edits-undo-all-1".into(), cx);
        press("agent-edits-fold-8".into(), cx);
        for i in (8..=12).rev() {
            if drawn_id(format!("agent-step-undo-{i}"), cx) {
                press(format!("agent-step-undo-{i}"), cx);
            }
        }
    }
    assert_eq!(entries_of(&ws, 1..=5, cx), entries_of(&ws, 8..=12, cx), "gone: the same");
    let f = edit_folds(&ws, cx);
    assert_eq!(f[0].1.replace("SYNC TEST A", "T"), f[1].1.replace("SYNC TEST B", "T"));
}

/// 4. One entry that can only partly be undone (you changed the same
/// paragraph since): Undo All stops there and says so; the older ones stay
/// as they were.
#[gpui::test]
fn undo_all_stops_at_an_undo_that_cant_put_it_all_back(cx: &mut TestAppContext) {
    let _g = guard("fold-undo-part");
    let (ws, cx) = open(cx);
    let a = ws.read_with(cx, |ws, _| ws.current.unwrap());
    let title = ws.read_with(cx, |ws, cx| learning_skills_core::links::shown_title(&ws.lib(cx).get(a).unwrap().title.text));
    let tx = send(&ws, cx);
    for k in 1..=3 {
        tool(&tx, "write_note", json!({ "id_or_slug": a.0.to_string(), "markdown": format!("first\n\nsecond, by the assistant {k}") }), cx);
    }
    text(&tx, "Rewritten.", cx);
    ev(&tx, RunEvent::Done, cx);
    let wrote = format!("Wrote \u{201C}{title}\u{201D} 3 times");
    assert_eq!(edit_folds(&ws, cx), vec![(1, wrote.clone())]);
    // You: in the paragraph the newest write changed.
    ws.update(cx, |ws, cx| {
        ws.editor.update(cx, |ed, _| {
            let b = ed.core.doc.blocks[1].id;
            ed.core.sel = Some(learning_skills_core::editor::Sel::caret(learning_skills_core::editor::Pos { block: b, offset: 0 }));
            ed.core.insert("mine: ");
        });
        ws.save_current(cx);
    });
    cx.run_until_parked();
    press("agent-edits-undo-all-1".into(), cx);
    let e = entries_of(&ws, 1..=3, cx);
    assert_eq!(e.iter().map(|(u, o)| (*u, o.is_some())).collect::<Vec<_>>(), [(false, false), (false, false), (true, true)], "stopped at the newest: {e:?}");
    assert_eq!(edit_folds(&ws, cx), vec![(1, wrote + " \u{00B7} 1 not undone")]);
    assert!(!drawn_id("agent-edits-undo-all-1".into(), cx) && !drawn_id("agent-edits-undone-1".into(), cx), "Undo All stays stopped; not all undone");
    press("agent-edits-fold-1".into(), cx);
    assert!(drawn_id("agent-step-undo-1".into(), cx) && drawn_id("agent-step-undo-2".into(), cx), "the older ones still undo one at a time");
    assert!(md(&ws, a, cx).unwrap().contains("mine: "), "yours kept");
}

/// 5. Undo the 2nd and 4th inside the open fold: those say Undone, the
/// row says so, the rest undo one at a time, and "Undo this turn" too.
#[gpui::test]
fn single_undos_inside_the_fold_and_undo_this_turn_stay(cx: &mut TestAppContext) {
    let _g = guard("fold-singles");
    let (ws, cx) = open(cx);
    let a = notes_titled(&ws, &["SYNC TEST A"], cx)[0];
    let tx = send(&ws, cx);
    for n in 1..=5 {
        add_in_turn(&ws, &tx, a, n, cx);
    }
    text(&tx, "Added them.", cx);
    ev(&tx, RunEvent::Done, cx);
    press("agent-edits-fold-1".into(), cx);
    press("agent-step-undo-2".into(), cx);
    press("agent-step-undo-4".into(), cx);
    assert!(drawn_id("agent-step-undone-2".into(), cx) && drawn_id("agent-step-undone-4".into(), cx));
    assert_eq!(edit_folds(&ws, cx), vec![(1, added("SYNC TEST A", 5) + " \u{00B7} 2 undone")]);
    for i in [1, 3, 5] {
        assert!(drawn_id(format!("agent-step-undo-{i}"), cx), "{i} still undoes alone");
    }
    press("agent-step-undo-5".into(), cx);
    assert_eq!(edit_folds(&ws, cx), vec![(1, added("SYNC TEST A", 5) + " \u{00B7} 3 undone")]);
    // "Undo this turn" (drawn after a turn that read a file): what its
    // button runs.
    let first = ws.read_with(cx, |ws, cx| ws.chat.read(cx).steps.get(&1).and_then(|s| s.journal)).unwrap();
    let turn = crate::ai_journal::journal().entries.iter().find(|e| e.id == first).and_then(|e| e.turn).expect("the turn");
    assert_eq!(ws.update(cx, |ws, cx| ws.undo_ai_turn(turn, cx)), 2, "the two left");
    cx.run_until_parked();
    assert_eq!(edit_folds(&ws, cx), vec![(1, added("SYNC TEST A", 5) + " \u{00B7} undone")]);
    assert!(!md(&ws, a, cx).unwrap().contains("SYNC TEST 1"));
}

/// 6. While the turn runs: the fold grows (the step running now isn't
/// counted), and once opened it stays open.
#[gpui::test]
fn the_fold_grows_while_the_turn_runs_and_stays_open(cx: &mut TestAppContext) {
    let _g = guard("fold-running");
    let (ws, cx) = open(cx);
    let a = notes_titled(&ws, &["SYNC TEST A"], cx)[0];
    let tx = send(&ws, cx);
    add(&tx, a, 1, cx);
    add(&tx, a, 2, cx);
    assert_eq!(edit_folds(&ws, cx), vec![], "the second still runs");
    add(&tx, a, 3, cx);
    assert_eq!(edit_folds(&ws, cx), vec![(1, added("SYNC TEST A", 2))]);
    press("agent-edits-fold-1".into(), cx);
    add(&tx, a, 4, cx);
    assert_eq!(edit_folds(&ws, cx), vec![(1, added("SYNC TEST A", 3))]);
    assert_eq!(lines(cx), vec![1, 2, 3], "still open");
    text(&tx, "Done.", cx);
    ev(&tx, RunEvent::Done, cx);
    assert_eq!(edit_folds(&ws, cx), vec![(1, added("SYNC TEST A", 4))]);
}

/// Both looks fold the same (6); a note under a new id (a restore) is
/// another note.
#[test]
fn both_looks_fold_alike_and_a_new_id_is_another_note() {
    let log = log_of(&["append_to_note"; 4], None);
    let steps: HashMap<usize, Step> = (1..=4).map(|i| (i, Step { tool: "append_to_note".into(), done: "Added to \u{201C}T\u{201D}".into(), journal: Some(i as u64), ..Default::default() })).collect();
    let fold = |look, note: &dyn Fn(u64) -> DocId| {
        let mut b = view(&log, true, &steps, &HashSet::new(), look);
        super::fold_edits(&mut b, |id| Some(note(id)), &HashSet::new());
        b.into_iter().flat_map(|b| b.items).map(|i| match i {
            Item::Fold { words, steps, .. } => format!("{words}/{}", steps.len()),
            Item::Step(s) => s.words,
            Item::Group { words, .. } => words,
        }).collect::<Vec<_>>()
    };
    let one = |_| DocId(7);
    assert_eq!(fold(super::Look::OneLine, &one), ["Added to \u{201C}T\u{201D} 3 times/3"]);
    assert_eq!(fold(super::Look::LastThree, &one), fold(super::Look::OneLine, &one));
    // Restored under a new id after the second: two notes of one title.
    let restored = |id| if id <= 2 { DocId(7) } else { DocId(8) };
    assert_eq!(fold(super::Look::OneLine, &restored), ["Added to \u{201C}T\u{201D} 2 times/2", "Added to \u{201C}T\u{201D}"]);
}

/// 7. A chat opened again has no labels: its rows stay unfolded.
#[gpui::test]
fn a_reopened_chats_edits_stay_unfolded(cx: &mut TestAppContext) {
    let _g = guard("fold-reopen");
    let (ws, cx) = open(cx);
    ws.update(cx, |ws, cx| {
        ws.chat.update(cx, |c, cx| {
            c.show_chat(Some(1), log_of(&["append_to_note"; 3], Some("Done.")), None);
            cx.notify();
        })
    });
    cx.run_until_parked();
    assert_eq!(edit_folds(&ws, cx), vec![]);
    assert_eq!(lines(cx), vec![1, 2, 3]);
}

/// 8. The fold is a button: its words for VoiceOver; Enter and Space open
/// and close it. Its words are drawing only, never sent.
#[gpui::test]
fn the_fold_is_a_button_for_the_keys_and_never_in_a_prompt(cx: &mut TestAppContext) {
    let _g = guard("fold-keys");
    let (ws, cx) = open(cx);
    let a = notes_titled(&ws, &["SYNC TEST A"], cx)[0];
    let tx = send(&ws, cx);
    for n in 1..=5 {
        add(&tx, a, n, cx);
    }
    text(&tx, "Added them.", cx);
    ev(&tx, RunEvent::Done, cx);
    assert_eq!(super::spoken_edit_fold(&added("SYNC TEST A", 5), " \u{00B7} 2 undone", false), "Added to SYNC TEST A 5 times, 2 undone, closed. Shows the changes");
    assert_eq!(super::spoken_edit_fold(&added("SYNC TEST A", 5), "", true), "Added to SYNC TEST A 5 times, open. Hides the changes");
    let focus = ws.read_with(cx, |ws, _| ws.edit_fold_focus.borrow().get(&1).cloned()).expect("its focus");
    cx.update(|window, cx| window.focus(&focus, cx));
    cx.simulate_keystrokes("enter");
    assert_eq!(lines(cx), vec![1, 2, 3, 4, 5], "Enter opens it");
    cx.simulate_keystrokes("space");
    assert_eq!(lines(cx), Vec::<usize>::new(), "Space closes it");
    let _tx = send(&ws, cx);
    let prompt = ws.read_with(cx, |ws, cx| ws.chat.read(cx).prompts.last().cloned()).unwrap_or_default();
    assert!(!prompt.is_empty() && !prompt.contains(" times") && !prompt.contains("Undo"), "{prompt}");
}

/// Undo All in one window: run after the click, once; the other window
/// shows the same fold undone.
#[gpui::test]
fn undo_all_in_one_window_shows_in_both(cx: &mut TestAppContext) {
    let _g = guard("fold-two");
    let mut second = cx.clone();
    let (a, acx) = open(cx);
    let (_b, bcx) = open(&mut second);
    let note = notes_titled(&a, &["SYNC TEST A"], acx)[0];
    let tx = send(&a, acx);
    for n in 1..=3 {
        add(&tx, note, n, acx);
    }
    text(&tx, "Added them.", acx);
    ev(&tx, RunEvent::Done, acx);
    bcx.run_until_parked();
    assert!(drawn_id("agent-edits-undo-all-1".into(), bcx), "folded in the other window too");
    press("agent-edits-undo-all-1".into(), acx);
    bcx.run_until_parked();
    for cx in [&mut *acx, &mut *bcx] {
        assert!(!drawn_id("agent-edits-undo-all-1".into(), cx) && drawn_id("agent-edits-undone-1".into(), cx));
    }
    assert!(!md(&a, note, acx).unwrap().contains("SYNC TEST 1"));
}

/// The newest undone by its own Undo first: Undo All undoes the other
/// four.
#[gpui::test]
fn undo_all_after_a_single_undo_undoes_the_rest(cx: &mut TestAppContext) {
    let _g = guard("fold-after-one");
    let (ws, cx) = open(cx);
    let a = notes_titled(&ws, &["SYNC TEST A"], cx)[0];
    let tx = send(&ws, cx);
    for n in 1..=5 {
        add(&tx, a, n, cx);
    }
    text(&tx, "Added them.", cx);
    ev(&tx, RunEvent::Done, cx);
    press("agent-edits-fold-1".into(), cx);
    press("agent-step-undo-5".into(), cx);
    press("agent-edits-undo-all-1".into(), cx);
    assert_eq!(edit_folds(&ws, cx), vec![(1, added("SYNC TEST A", 5) + " \u{00B7} undone")]);
    assert!(!md(&ws, a, cx).unwrap().contains("SYNC TEST 1"));
}

/// Three "Wrote", one undone on its own (`alone`): Undo All undoes the
/// other two.
fn wrote_three_then_undo_all(alone: usize, cx: &mut TestAppContext) {
    let _g = guard(&format!("fold-after-wrote-{alone}"));
    let (ws, cx) = open(cx);
    let a = notes_titled(&ws, &["SYNC TEST W"], cx)[0];
    let tx = send(&ws, cx);
    for n in 1..=3 {
        tool(&tx, "write_note", json!({ "id_or_slug": a.0.to_string(), "markdown": format!("first\n\nSYNC TEST wrote {n}") }), cx);
    }
    text(&tx, "Rewritten.", cx);
    ev(&tx, RunEvent::Done, cx);
    press("agent-edits-fold-1".into(), cx);
    press(format!("agent-step-undo-{alone}"), cx);
    press("agent-edits-undo-all-1".into(), cx);
    assert_eq!(entries_of(&ws, 1..=3, cx).iter().map(|e| e.0).collect::<Vec<_>>(), [true, true, true]);
    assert_eq!(edit_folds(&ws, cx), vec![(1, "Wrote \u{201C}SYNC TEST W\u{201D} 3 times \u{00B7} undone".to_string())]);
    assert!(drawn_id("agent-edits-undone-1".into(), cx));
}

#[gpui::test]
fn undo_all_after_the_newest_wrote_undone_alone(cx: &mut TestAppContext) {
    wrote_three_then_undo_all(3, cx);
}

/// The middle of five additions undone on its own: Undo All gets the
/// other four.
#[gpui::test]
fn undo_all_after_the_middle_addition_undone_alone(cx: &mut TestAppContext) {
    let _g = guard("fold-after-middle");
    let (ws, cx) = open(cx);
    let a = notes_titled(&ws, &["SYNC TEST A"], cx)[0];
    let tx = send(&ws, cx);
    for n in 1..=5 {
        add(&tx, a, n, cx);
    }
    text(&tx, "Added them.", cx);
    ev(&tx, RunEvent::Done, cx);
    press("agent-edits-fold-1".into(), cx);
    press("agent-step-undo-3".into(), cx);
    press("agent-edits-undo-all-1".into(), cx);
    assert_eq!(entries_of(&ws, 1..=5, cx), vec![(true, None); 5]);
    assert_eq!(edit_folds(&ws, cx), vec![(1, added("SYNC TEST A", 5) + " \u{00B7} undone")]);
}

/// The middle "Wrote" undone on its own collides with the newer write of
/// the same paragraph (both kept): it then guards the oldest, as a stop
/// of Undo All's own would. Undo All undoes only the newest, and goes.
#[gpui::test]
fn a_partial_single_undo_guards_the_older_ones(cx: &mut TestAppContext) {
    let _g = guard("fold-after-wrote-guard");
    let (ws, cx) = open(cx);
    let a = notes_titled(&ws, &["SYNC TEST W"], cx)[0];
    let tx = send(&ws, cx);
    for n in 1..=3 {
        tool(&tx, "write_note", json!({ "id_or_slug": a.0.to_string(), "markdown": format!("first\n\nSYNC TEST wrote {n}") }), cx);
    }
    text(&tx, "Rewritten.", cx);
    ev(&tx, RunEvent::Done, cx);
    press("agent-edits-fold-1".into(), cx);
    press("agent-step-undo-2".into(), cx);
    let e = entries_of(&ws, 1..=3, cx);
    assert!(e[1].0 && e[1].1.is_some(), "the middle's undo kept both: {e:?}");
    press("agent-edits-undo-all-1".into(), cx);
    let e = entries_of(&ws, 1..=3, cx);
    assert_eq!(e.iter().map(|e| e.0).collect::<Vec<_>>(), [false, true, true], "{e:?}");
    assert!(!drawn_id("agent-edits-undo-all-1".into(), cx), "nothing left for Undo All");
    assert!(drawn_id("agent-step-undo-1".into(), cx), "the oldest still undoes alone");
}

// ---- A step that didn't work says so (ai-live-steps.md, step 1) ----

/// The finished turn's blocks, as drawn.
fn blocks_of(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<super::Block> {
    ws.read_with(cx, |ws, cx| {
        let c = ws.chat.read(cx);
        view(&c.agent_log, c.agent_streaming, &c.steps, &c.opened_steps, super::look())
    })
}

/// A Claude turn reads a note that isn't there, through the bridge: the
/// step isn't done. Its own row with a cross, never in the fold.
#[gpui::test]
fn a_note_that_isnt_there_is_a_row_with_a_cross(cx: &mut TestAppContext) {
    let _g = guard("missing");
    let (ws, cx) = open(cx);
    let tx = send(&ws, cx);
    tool(&tx, "read_note", json!({ "id_or_slug": "nope" }), cx);
    tool(&tx, "search", json!({ "query": "a" }), cx);
    tool(&tx, "search", json!({ "query": "b" }), cx);
    ev(&tx, RunEvent::Claude(ClaudeEvent::Delta("It isn't there.".into())), cx);
    ev(&tx, RunEvent::Done, cx);
    let b = blocks_of(&ws, cx);
    assert_eq!(b[0].folded.as_deref(), Some("Searched 2 times"), "the read isn't in the fold, and the turn went on");
    match &b[0].items[..] {
        [Item::Step(s)] => {
            assert!(s.missed && !s.failed, "{s:?}");
            assert_eq!(s.words, "Couldn't read a note");
            assert_eq!(super::mark(s), "\u{2715}");
        }
        other => panic!("{other:?}"),
    }
    assert!(cx.debug_bounds("agent-step-1").is_some(), "its row is drawn");
}

/// The rows that always show, in the finished turn.
fn rows_of(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<super::Shown> {
    blocks_of(ws, cx)
        .into_iter()
        .flat_map(|b| b.items)
        .map(|i| match i {
            Item::Step(s) => s,
            other => panic!("{other:?}"),
        })
        .collect()
}

/// The bridge may see the call before the stream names it: the same row.
#[gpui::test]
fn a_call_the_bridge_saw_first_says_so_too(cx: &mut TestAppContext) {
    let _g = guard("missing-early");
    let (ws, cx) = open(cx);
    let tx = send(&ws, cx);
    bridge("read_note", json!({ "id_or_slug": "nope" }), cx);
    call_starts(&tx, "read_note", cx);
    ev(&tx, RunEvent::Claude(ClaudeEvent::Delta("It isn't there.".into())), cx);
    ev(&tx, RunEvent::Done, cx);
    let rows = rows_of(&ws, cx);
    assert!(matches!(&rows[..], [s] if s.missed && s.words == "Couldn't read a note" && s.why == Some(super::Why::NoNote)), "{rows:?}");
}

/// The same through Ollama's path (its calls reach the bridge too).
#[gpui::test]
fn an_ollama_step_that_didnt_work_says_so(cx: &mut TestAppContext) {
    let _g = guard("missing-ollama");
    let (ws, cx) = open(cx);
    let (tx, rx) = async_channel::unbounded();
    ws.update(cx, |ws, cx| {
        ws.chat.update(cx, |c, _| {
            c.provider = crate::app::Provider::Ollama;
            c.fake_ollama.push_back(rx);
        })
    });
    ws.update_in(cx, |ws, window, cx| {
        ws.set_agent_text("Read my note.", cx);
        ws.send_agent_message(window, cx);
    });
    cx.run_until_parked();
    let args = json!({ "id_or_slug": "nope" });
    tx.send_blocking(crate::ollama::OllamaEvent::ToolCall("read_note".into(), args.clone())).unwrap();
    cx.run_until_parked();
    bridge("read_note", args, cx);
    tx.send_blocking(crate::ollama::OllamaEvent::AssistantText("It isn't there.".into())).unwrap();
    tx.send_blocking(crate::ollama::OllamaEvent::Done(Vec::new())).unwrap();
    cx.run_until_parked();
    let rows = rows_of(&ws, cx);
    assert!(matches!(&rows[..], [s] if s.missed && !s.failed && s.words == "Couldn't read a note" && s.why == Some(super::Why::NoNote)), "{rows:?}");
    assert!(blocks_of(&ws, cx).iter().all(|b| b.folded.is_none()), "not in a fold");
}

/// And through OpenRouter's, which says only that the tool failed: the
/// bridge gave the reason before that.
#[cfg(feature = "openrouter")]
#[gpui::test]
fn an_openrouter_step_that_didnt_work_says_why(cx: &mut TestAppContext) {
    use crate::openrouter::{Event, Spent};
    let _g = guard("missing-openrouter");
    let (ws, cx) = open(cx);
    let (tx, rx) = async_channel::unbounded();
    ws.update(cx, |ws, cx| {
        ws.chat.update(cx, |c, _| {
            c.provider = crate::app::Provider::OpenRouter;
            c.fake_openrouter.push_back(rx);
        })
    });
    ws.update_in(cx, |ws, window, cx| {
        ws.set_agent_text("Read my note.", cx);
        ws.send_agent_message(window, cx);
    });
    cx.run_until_parked();
    let args = json!({ "id_or_slug": "nope" });
    tx.send_blocking(Event::ToolCall("read_note".into(), args.clone())).unwrap();
    cx.run_until_parked();
    bridge("read_note", args, cx);
    for e in [Event::ToolFailed, Event::Text("It isn't there.".into()), Event::Done(Spent { model: "SYNC TEST model".into(), ..Default::default() })] {
        tx.send_blocking(e).unwrap();
    }
    cx.run_until_parked();
    let rows = rows_of(&ws, cx);
    assert!(matches!(&rows[..], [s] if s.missed && s.words == "Couldn't read a note" && s.why == Some(super::Why::NoNote)), "{rows:?}");
}

/// A note locked from the AI and one that isn't there: the same row, the
/// same hover, the same spoken words, and never the locked note's title.
/// A lock is never revealed by a different sentence.
#[gpui::test]
fn a_locked_note_and_a_missing_one_read_the_same(cx: &mut TestAppContext) {
    let _g = guard("missing-locked");
    let (ws, cx) = open(cx);
    let (id, title) = ws.read_with(cx, |ws, cx| {
        let id = ws.current.unwrap();
        (id, ws.lib(cx).get(id).unwrap().title.text.clone())
    });
    assert!(!title.trim().is_empty());
    crate::persistence::with_conn(|c| crate::ai_lock::set_locked_in(c, &[id], true).unwrap());
    let tx = send(&ws, cx);
    tool(&tx, "read_note", json!({ "id_or_slug": id.0.to_string() }), cx);
    tool(&tx, "read_note", json!({ "id_or_slug": "nope" }), cx);
    ev(&tx, RunEvent::Claude(ClaudeEvent::Delta("Neither.".into())), cx);
    ev(&tx, RunEvent::Done, cx);
    let rows = rows_of(&ws, cx);
    let [locked, missing] = &rows[..] else { panic!("{rows:?}") };
    assert!(locked.missed && missing.missed, "{rows:?}");
    assert_eq!(locked.words, "Couldn't read a note");
    assert_eq!(locked.words, missing.words);
    assert_eq!(super::hover(locked).as_deref(), Some("That note isn\u{2019}t there, or it\u{2019}s locked from the AI."));
    assert_eq!(super::hover(locked), super::hover(missing));
    assert_eq!(super::spoken_step(locked), super::spoken_step(missing));
    assert_eq!(super::spoken_step(locked), "Couldn't read a note. That note isn\u{2019}t there, or it\u{2019}s locked from the AI.");
    let all: Vec<String> = ws.read_with(cx, |ws, cx| ws.chat.read(cx).steps.values().flat_map(|s| [s.live.clone(), s.done.clone()]).collect());
    for w in all.iter().chain([&locked.words, &super::hover(locked).unwrap(), &super::spoken_step(locked)]) {
        assert!(!w.contains(&title), "{w}");
    }
}

/// An edit that was refused (a hands-off note) changed nothing: a row
/// with a cross and no Undo, though its refusal is in the activity list.
/// The hover is a fixed sentence, never the tool's text (which names the
/// note).
#[gpui::test]
fn a_failed_edit_has_no_undo(cx: &mut TestAppContext) {
    let _g = guard("missing-edit");
    let (ws, cx) = open(cx);
    let id = ws.read_with(cx, |ws, _| ws.current.unwrap());
    crate::persistence::with_conn(|c| {
        crate::ai_lock::set_in(c, crate::ai_lock::List::HandsOff, &[id], true).unwrap();
    });
    let tx = send(&ws, cx);
    tool(&tx, "append_to_note", json!({ "id_or_slug": id.0.to_string(), "markdown": "SYNC TEST added line" }), cx);
    tool(&tx, "append_to_note", json!({ "id_or_slug": "nope", "markdown": "SYNC TEST added line" }), cx);
    ev(&tx, RunEvent::Claude(ClaudeEvent::Delta("I couldn't.".into())), cx);
    ev(&tx, RunEvent::Done, cx);
    let rows = rows_of(&ws, cx);
    let [refused, missing] = &rows[..] else { panic!("{rows:?}") };
    assert!(refused.missed && refused.words.starts_with("Couldn't add to "), "{refused:?}");
    assert_eq!((refused.journal, missing.journal), (None, None));
    assert_eq!(super::hover(refused).as_deref(), Some("The AI may read this, but not change it."));
    assert_eq!(missing.words, "Couldn't add to a note");
    assert_eq!(missing.why, Some(super::Why::NoNote));
    assert!(cx.debug_bounds("agent-step-1").is_some() && cx.debug_bounds("agent-step-2").is_some(), "both rows drawn");
    for at in [1, 2] {
        assert!(!drawn_id(format!("agent-step-undo-{at}"), cx) && !drawn_id(format!("agent-step-undone-{at}"), cx), "no Undo on row {at}");
    }
}

/// Each error a note tool can give maps to one fixed sentence; anything
/// not known is "Something went wrong.". The error's text is never shown.
#[test]
fn each_error_has_its_fixed_sentence() {
    use super::Why;
    for e in ["no such note: 12", "no such note", "no such parent: x", "no such parent", "doc gone"] {
        assert_eq!(Why::of_error(e), Why::NoNote, "{e}");
    }
    for e in ["id_or_slug required", "the query has no words", "the change couldn't be saved: disk full", crate::mcp::WAITING, crate::mcp_bridge::STOPPED, "no block 7 in 12: nothing was changed"] {
        assert_eq!(Why::of_error(e), Why::Other, "{e}");
    }
    let mut s = step("append_to_note", json!({}), Activity::Writing(Some("SYNC TEST a".into())));
    s.journal = Some(3);
    s.didnt_work(Some(Why::ReadOnly));
    s.didnt_work(Some(Why::Other));
    assert_eq!((s.done.as_str(), s.why, s.journal, s.missed), ("Couldn't add to \u{201C}SYNC TEST a\u{201D}", Some(Why::ReadOnly), None, true), "said once, the first reason kept");
    for (tool, args, a, want) in [
        ("search", json!({ "query": "x" }), Activity::Searching, "Couldn't search for \u{201C}x\u{201D}"),
        ("search", json!({}), Activity::Searching, "Couldn't search"),
        ("list_notes", json!({}), Activity::Searching, "Couldn't list notes"),
        ("read_note", json!({}), Activity::Reading(None), "Couldn't read a note"),
        ("write_note", json!({}), Activity::Writing(None), "Couldn't write a note"),
        ("replace_block", json!({}), Activity::Writing(None), "Couldn't write a note"),
        ("insert_after_block", json!({}), Activity::Writing(None), "Couldn't add to a note"),
        ("create_note", json!({ "title": "SYNC TEST n" }), Activity::Making, "Couldn't make a note \u{201C}SYNC TEST n\u{201D}"),
        ("WebFetch", json!({}), Activity::Working, "Couldn't open a web page"),
    ] {
        let mut s = step(tool, args, a);
        s.didnt_work(None);
        assert_eq!(s.done, want, "{tool}");
    }
}

/// The cross stands at least 3:1 against the panel in the four themes,
/// light and dark.
#[gpui::test]
fn the_cross_is_easy_to_see_in_every_theme(_cx: &mut TestAppContext) {
    use crate::theme::{self, Theme};
    let _look = crate::design::theme_tests::hold_look();
    let (was_t, was_d) = (theme::theme(), theme::dark());
    for t in Theme::ALL {
        for dark in [false, true] {
            theme::set_theme(t);
            theme::set_dark(dark);
            let c = crate::ai_mark::contrast(super::cross_color(), crate::design::color::agent_surface());
            println!("CROSS {t:?} {}: {c:.2}:1", if dark { "dark" } else { "light" });
            assert!(c >= 3.0, "{t:?} dark {dark}: {c:.2}");
        }
    }
    theme::set_theme(was_t);
    theme::set_dark(was_d);
}

// ---- Plain words everywhere (ai-live-steps.md, step 3) ----

/// Every tool the bridge serves has its two forms, and its words for a
/// chat opened again: no identifier in any of them. Read from the bridge's
/// own list, so a new tool without words fails here.
#[test]
fn every_tool_the_bridge_serves_has_plain_words() {
    let _g = guard("words");
    let names: Vec<String> = crate::mcp::listed().iter().filter_map(|t| t["name"].as_str().map(String::from)).filter(|n| n != crate::web_pages::TOOL).collect();
    assert!(names.len() >= 14 && names.iter().any(|n| n == "delete_note") && names.iter().any(|n| n == "get_context"), "{names:?}");
    for name in &names {
        let s = step(name, json!({}), Activity::Working);
        let stored = super::stored_words(name);
        assert!(s.live.ends_with('\u{2026}'), "{name}: {}", s.live);
        for w in [&s.live, &s.done, &stored] {
            assert!(!w.is_empty() && !w.contains('_') && !w.contains("Used"), "{name}: {w:?}");
            assert!(!name.contains('_') || !w.contains(name.as_str()), "{name}: {w:?}");
        }
        let mut missed = s.clone();
        missed.didnt_work(None);
        assert!(missed.done.starts_with("Couldn't ") && !missed.done.contains('_'), "{name}: {:?}", missed.done);
    }
}

/// A tool the app has no words for is never named.
#[test]
fn an_unknown_tool_is_a_tool() {
    let s = step("frobnicate_x", json!({ "id_or_slug": "1" }), Activity::Working);
    assert_eq!((s.live.as_str(), s.done.as_str()), ("Working\u{2026}", "Used a tool"));
    assert_eq!(super::stored_words("frobnicate_x"), "Used a tool");
    let mut missed = s.clone();
    missed.didnt_work(None);
    assert_eq!(missed.done, "Couldn't use a tool");
}

/// The words chosen for the tools that had none.
#[test]
fn the_tools_that_had_no_words_have_them() {
    for (tool, live, done) in [
        ("delete_note", "Deleting a note\u{2026}", "Deleted a note"),
        ("view_image", "Looking at a picture\u{2026}", "Looked at a picture"),
        ("add_svg", "Adding a drawing\u{2026}", "Added a drawing"),
        ("add_page", "Making a page\u{2026}", "Made a page"),
        ("get_context", "Checking what\u{2019}s open\u{2026}", "Checked what\u{2019}s open"),
        ("list_commands", "Looking up commands\u{2026}", "Looked up commands"),
        ("run_command", "Running a command\u{2026}", "Ran a command"),
    ] {
        let s = step(tool, json!({}), Activity::Working);
        assert_eq!((s.live.as_str(), s.done.as_str()), (live, done), "{tool}");
        assert_eq!(super::stored_words(tool), done, "{tool}");
    }
}

/// A lone step's closed line is the step's own words, with nothing to
/// open; a chat opened again has them without names.
#[test]
fn a_lone_steps_closed_line_is_its_own_words() {
    let log = log_of(&["search"], Some("Here."));
    let b = view(&log, false, &searches(1), &HashSet::from([1]), super::Look::OneLine);
    assert_eq!(b[0].folded.as_deref(), Some("Searched for \u{201C}q1\u{201D}"));
    assert!(!b[0].open && b[0].inside.is_empty(), "nothing to open: {:?}", b[0]);
    // While the answer is written, too: the line the live line became.
    let b = view(&log, true, &searches(1), &HashSet::new(), super::Look::OneLine);
    assert_eq!(b[0].folded.as_deref(), Some("Searched for \u{201C}q1\u{201D}"));
    // Opened again: no labels.
    let b = view(&log, false, &HashMap::new(), &HashSet::new(), super::Look::OneLine);
    assert_eq!(b[0].folded.as_deref(), Some("Searched"));
    let b = view(&log_of(&["read_note"], Some("Done.")), false, &HashMap::new(), &HashSet::new(), super::Look::OneLine);
    assert_eq!(b[0].folded.as_deref(), Some("Read a note"));
    // Stopped after it: it still says so.
    let mut log = log_of(&["read_note"], Some("Half an"));
    log.push(Line::System(crate::chat::STOPPED.into()));
    let b = view(&log, false, &HashMap::new(), &HashSet::new(), super::Look::OneLine);
    assert_eq!(b[0].folded.as_deref(), Some("Read a note, then stopped"));
    // Two steps: counted, and they open.
    let b = view(&log_of(&["search", "search"], Some("Here.")), false, &searches(2), &HashSet::from([1]), super::Look::OneLine);
    assert_eq!((b[0].folded.as_deref(), b[0].open), (Some("Searched 2 times"), true));
}

/// Drawn: the lone line is there, and a click on it opens nothing.
#[gpui::test]
fn a_lone_steps_line_isnt_a_button(cx: &mut TestAppContext) {
    let _g = guard("lone");
    let (ws, cx) = open(cx);
    let tx = send(&ws, cx);
    tool(&tx, "search", json!({ "query": "wgpu shaders" }), cx);
    ev(&tx, RunEvent::Claude(ClaudeEvent::Delta("Found it.".into())), cx);
    ev(&tx, RunEvent::Done, cx);
    assert_eq!(blocks_of(&ws, cx)[0].folded.as_deref(), Some("Searched for \u{201C}wgpu shaders\u{201D}"));
    click("agent-steps-fold-1", cx);
    assert!(ws.read_with(cx, |ws, cx| ws.chat.read(cx).opened_steps.is_empty()), "nothing opened");
    assert!(cx.debug_bounds("agent-step-1").is_none());
    assert_eq!(super::spoken_closed(&blocks_of(&ws, cx)[0]).as_deref(), Some("Searched for \u{201C}wgpu shaders\u{201D}"), "VoiceOver: the words, not a button's");
}

/// Up to three kinds are all named; with more, the first two and a count
/// of the rest, so the line stays short in a narrow panel.
#[test]
fn many_kinds_are_two_named_and_a_count() {
    use Kind::*;
    assert_eq!(super::summary(&[Search, Read, Web]), "Searched once, read a note, searched the web once");
    assert_eq!(super::summary(&[Search, Read, Web, Page, Other]), "Searched once, read a note and 3 more steps");
    assert_eq!(super::summary(&[Search, Search, Read, Web, Web, Page, Edit]), "Searched 2 times, read a note and 3 more steps", "by steps, edits not counted");
    assert_eq!(super::spoken_fold(&super::summary(&[Search, Read, Web, Page]), false), "Searched once, read a note and 2 more steps, closed. Shows the steps");
}
