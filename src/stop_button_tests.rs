//! The composer's Stop button and the state line (docs/tasks/ai-stop-button.md),
//! in a whole window with fake `claude` runs.

use crate::agent_panel::ClaudeEvent;
use crate::chat::{Activity, RunEvent};
use gpui::{App, Entity, Focusable, TestAppContext, VisualTestContext};

fn guard(name: &str) -> impl Sized {
    crate::persistence::held_test_dir(&format!("stop-{name}"))
}

fn open(cx: &mut TestAppContext) -> (Entity<crate::app::Workspace>, &mut VisualTestContext) {
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(|window, cx| crate::app::Workspace::new_in(window, cx));
    ws.update(cx, |ws, cx| {
        ws.agent_open = true;
        cx.notify();
    });
    cx.run_until_parked();
    (ws, cx)
}

fn run(ws: &Entity<crate::app::Workspace>, cx: &mut VisualTestContext) -> async_channel::Sender<RunEvent> {
    let (tx, rx) = async_channel::unbounded();
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, _| c.fake_runs.push_back(rx)));
    tx
}

/// Type `text` and send it (Send's own path).
fn send(ws: &Entity<crate::app::Workspace>, text: &str, cx: &mut VisualTestContext) {
    ws.update_in(cx, |ws, window, cx| {
        ws.set_agent_text(text, cx);
        ws.send_agent_message(window, cx);
    });
    cx.run_until_parked();
}

fn activity(ws: &Entity<crate::app::Workspace>, cx: &mut VisualTestContext) -> Option<String> {
    ws.read_with(cx, |ws, cx| ws.chat.read(cx).activity_line())
}

#[gpui::test]
fn while_a_reply_runs_send_is_stop_and_a_click_stops_it_as_cmd_period_does(cx: &mut TestAppContext) {
    let _g = guard("click");
    let (ws, cx) = open(cx);
    assert!(cx.debug_bounds("agent-stop").is_none(), "idle: Send");
    let _tx = run(&ws, cx);
    send(&ws, "a question", cx);
    assert!(cx.debug_bounds("agent-send").is_none(), "running: no Send");
    let b = cx.debug_bounds("agent-stop").expect("Stop in its place");
    let stops = crate::mcp_bridge::stops();
    // Inside the window: in this test layout the composer runs past its
    // right edge (a finding, reported apart).
    cx.simulate_click(b.origin + gpui::point(gpui::px(8.), gpui::px(14.)), gpui::Modifiers::none());
    cx.run_until_parked();
    assert!(!ws.read_with(cx, |ws, cx| ws.chat.read(cx).busy()), "stopped");
    assert!(crate::mcp_bridge::stops() > stops, "the same path as \u{2318}. (its tool calls stopped too)");
    assert!(cx.debug_bounds("agent-send").is_some() && cx.debug_bounds("agent-stop").is_none(), "Send again");
}

#[gpui::test]
fn the_end_or_a_failure_puts_send_back(cx: &mut TestAppContext) {
    let _g = guard("end");
    let (ws, cx) = open(cx);
    let tx = run(&ws, cx);
    send(&ws, "one", cx);
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::Delta("Done.".into()))).unwrap();
    tx.send_blocking(RunEvent::Done).unwrap();
    cx.run_until_parked();
    assert!(cx.debug_bounds("agent-stop").is_none() && cx.debug_bounds("agent-send").is_some(), "ended: Send");
    let tx = run(&ws, cx);
    send(&ws, "two", cx);
    assert!(cx.debug_bounds("agent-stop").is_some());
    assert_eq!(activity(&ws, cx).as_deref(), Some("Starting\u{2026}"), "each turn starts again");
    tx.send_blocking(RunEvent::Err("claude failed".into())).unwrap();
    tx.send_blocking(RunEvent::Done).unwrap();
    cx.run_until_parked();
    assert!(cx.debug_bounds("agent-stop").is_none() && cx.debug_bounds("agent-send").is_some(), "failed: Send");
    assert_eq!(activity(&ws, cx), None, "and no state line");
}

#[gpui::test]
fn return_during_a_run_sends_nothing_and_keeps_the_text(cx: &mut TestAppContext) {
    let _g = guard("return");
    let (ws, cx) = open(cx);
    let _tx = run(&ws, cx);
    send(&ws, "first", cx);
    ws.update(cx, |ws, cx| ws.set_agent_text("second", cx));
    ws.update_in(cx, |ws, window, cx| {
        let f = ws.agent_field.focus_handle(cx);
        window.focus(&f, cx);
    });
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(ws.read_with(cx, |ws, cx| ws.chat.read(cx).prompts.len()), 1, "nothing more sent");
    assert_eq!(ws.read_with(cx, |ws, cx| ws.agent_text(cx)), "second", "the text stays");
}

#[gpui::test]
fn the_state_line_goes_starting_thinking_reading(cx: &mut TestAppContext) {
    let _g = guard("line");
    let (ws, cx) = open(cx);
    let (id, title) = ws.read_with(cx, |ws, cx| {
        let id = ws.current.unwrap();
        (id, ws.lib(cx).get(id).unwrap().title.text.clone())
    });
    let tx = run(&ws, cx);
    send(&ws, "what's in it", cx);
    assert_eq!(activity(&ws, cx).as_deref(), Some("Starting\u{2026}"));
    // Shown once: in the assistant's place, so not over the composer too.
    assert!(cx.debug_bounds("agent-working").is_some() && cx.debug_bounds("agent-activity").is_none(), "shown in the transcript");
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::Session("s".into()))).unwrap();
    cx.run_until_parked();
    assert_eq!(activity(&ws, cx).as_deref(), Some("Thinking\u{2026}"), "at the first event");
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::ToolUse("mcp__learning-skills-app__read_note".into()))).unwrap();
    cx.run_until_parked();
    // The call itself, as the bridge gets it.
    let (reply, got) = std::sync::mpsc::channel();
    gpui::TestAppContext::update(cx, |cx| crate::mcp_bridge::route_call(crate::mcp_bridge::Call::new("read_note", serde_json::json!({ "id_or_slug": id.0.to_string() }), reply), cx));
    cx.run_until_parked();
    let r = got.recv().unwrap();
    assert!(r.is_ok(), "{r:?}");
    assert_eq!(activity(&ws, cx), Some(format!("Reading \u{201C}{title}\u{201D}\u{2026}")));
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::MessageStart)).unwrap();
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::Delta("It says".into()))).unwrap();
    cx.run_until_parked();
    assert_eq!(activity(&ws, cx).as_deref(), Some("Writing\u{2026}"), "back to the reply");
    let (reply, _got) = std::sync::mpsc::channel();
    gpui::TestAppContext::update(cx, |cx| crate::mcp_bridge::route_call(crate::mcp_bridge::Call::new("search", serde_json::json!({ "query": "x" }), reply), cx));
    assert_eq!(activity(&ws, cx).as_deref(), Some("Searching\u{2026}"));
    tx.send_blocking(RunEvent::Done).unwrap();
    cx.run_until_parked();
    assert_eq!(activity(&ws, cx), None);
    assert!(cx.debug_bounds("agent-activity").is_none());
}

#[gpui::test]
fn a_locked_note_is_read_as_a_note(cx: &mut TestAppContext) {
    let _g = guard("locked");
    let (ws, cx) = open(cx);
    let id = ws.read_with(cx, |ws, _| ws.current.unwrap());
    crate::persistence::with_conn(|c| crate::ai_lock::set_locked_in(c, &[id], true).unwrap());
    let _tx = run(&ws, cx);
    send(&ws, "what's in it", cx);
    let (reply, _got) = std::sync::mpsc::channel();
    gpui::TestAppContext::update(cx, |cx| crate::mcp_bridge::route_call(crate::mcp_bridge::Call::new("read_note", serde_json::json!({ "id_or_slug": id.0.to_string() }), reply), cx));
    assert_eq!(activity(&ws, cx).as_deref(), Some("Reading a note\u{2026}"));
}

#[test]
fn the_state_lines_words() {
    assert_eq!(Activity::Starting.line(), "Starting\u{2026}");
    assert_eq!(Activity::Reading(None).line(), "Reading a note\u{2026}");
    assert_eq!(Activity::Working.line(), "Working\u{2026}");
    assert_eq!(Activity::Writing(Some("B-trees".into())).line(), "Writing \u{201C}B-trees\u{201D}\u{2026}");
    assert_eq!(Activity::Writing(None).line(), "Writing a note\u{2026}");
    assert_eq!(Activity::Making.line(), "Making a note\u{2026}");
}

/// The write tools are named too, a locked note's title never.
#[gpui::test]
fn writing_and_making_a_note_are_named(cx: &mut TestAppContext) {
    let _g = guard("write");
    let (ws, cx) = open(cx);
    let (id, title) = ws.read_with(cx, |ws, cx| {
        let id = ws.current.unwrap();
        (id, ws.lib(cx).get(id).unwrap().title.text.clone())
    });
    let _tx = run(&ws, cx);
    send(&ws, "edit it", cx);
    let call = |tool: &str, args: serde_json::Value, cx: &mut VisualTestContext| {
        let (reply, _got) = std::sync::mpsc::channel();
        let tool = tool.to_string();
        gpui::TestAppContext::update(cx, |cx| crate::mcp_bridge::route_call(crate::mcp_bridge::Call::new(tool, args, reply), cx));
    };
    call("write_note", serde_json::json!({ "id_or_slug": "no-such-note", "markdown": "x" }), cx);
    assert_eq!(activity(&ws, cx).as_deref(), Some("Writing a note\u{2026}"), "unknown");
    call("create_note", serde_json::json!({ "title": "SYNC TEST new" }), cx);
    assert_eq!(activity(&ws, cx).as_deref(), Some("Making a note\u{2026}"));
    // A read first, so the line changes back to Writing below.
    call("search", serde_json::json!({ "query": "x" }), cx);
    let lib_id = id.0.to_string();
    let w = |cx: &App| Activity::for_call("write_note", &serde_json::json!({ "id_or_slug": lib_id }), &crate::shared::get(cx).unwrap().read(cx).library, crate::ai_lock::access().ok().as_ref());
    assert_eq!(cx.update(|_, cx| w(cx)), Activity::Writing(Some(title)));
    crate::persistence::with_conn(|c| crate::ai_lock::set_locked_in(c, &[id], true).unwrap());
    assert_eq!(cx.update(|_, cx| w(cx)), Activity::Writing(None), "locked: no title");
}

/// Frames the window asks for over the next few, the clock moving 50 ms
/// each.
fn frames_asked(cx: &mut VisualTestContext, n: usize) -> usize {
    let mut asked = 0;
    for _ in 0..n {
        asked += cx.update(|window, cx| window.simulate_next_frame(cx));
        cx.executor().advance_clock(std::time::Duration::from_millis(50));
        cx.run_until_parked();
    }
    asked
}

/// Send turns into Stop with one 150 ms fade, Stop is then still (no
/// ring, nothing moving) until the turn ends, and Send comes back the
/// same way (the owner: "no need for the animation of the stop button").
#[gpui::test]
fn send_turns_into_stop_with_one_fade_and_stop_is_still_while_it_waits(cx: &mut TestAppContext) {
    let _g = guard("still");
    let (ws, cx) = open(cx);
    frames_asked(cx, 4);
    let tx = run(&ws, cx);
    send(&ws, "a question", cx);
    assert!(cx.debug_bounds("agent-stop").is_some());
    assert!(cx.debug_bounds("agent-stop-ring").is_none(), "no ring");
    assert!(frames_asked(cx, 2) > 0, "the fade into Stop");
    frames_asked(cx, 4);
    let renders = crate::app::RENDERS.with(|r| r.get());
    assert_eq!(frames_asked(cx, 10), 0, "Stop is still while it waits");
    assert_eq!(crate::app::RENDERS.with(|r| r.get()), renders, "nothing drawn again");
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::Delta("Done.".into()))).unwrap();
    tx.send_blocking(RunEvent::Done).unwrap();
    cx.run_until_parked();
    assert!(cx.debug_bounds("agent-send").is_some(), "Send is back");
    assert!(frames_asked(cx, 2) > 0, "the fade back to Send");
    frames_asked(cx, 4);
    assert_eq!(frames_asked(cx, 6), 0, "then still");
}

/// GPUI 0.3's `with_animation` itself draws one still frame under Reduce
/// Motion, so this holds even without `swapped_in`'s own check (a mutant
/// dropping that check isn't caught: the two guard the same thing).
#[gpui::test]
fn with_reduce_motion_send_and_stop_swap_at_once(cx: &mut TestAppContext) {
    let _g = guard("still-reduced");
    let (ws, cx) = open(cx);
    cx.update(|_, cx| cx.set_reduce_motion(true));
    frames_asked(cx, 4);
    let tx = run(&ws, cx);
    send(&ws, "a question", cx);
    assert!(cx.debug_bounds("agent-stop").is_some());
    assert_eq!(frames_asked(cx, 6), 0, "no fade");
    tx.send_blocking(RunEvent::Done).unwrap();
    cx.run_until_parked();
    assert!(cx.debug_bounds("agent-send").is_some());
    assert_eq!(frames_asked(cx, 6), 0, "no fade back");
}

/// Whether element `id` is drawn where it can be seen: in the window, above
/// the composer.
fn seen(cx: &mut VisualTestContext, id: &'static str) -> bool {
    let (Some(b), Some(composer)) = (cx.debug_bounds(id), cx.debug_bounds("agent-composer")) else { return false };
    b.origin.y >= gpui::px(0.) && b.origin.y + b.size.height <= composer.origin.y + gpui::px(1.)
}

/// What says the AI's state, of the two places: the transcript's mark and
/// words, the line over the composer.
fn states(cx: &mut VisualTestContext) -> Vec<&'static str> {
    let mut out = Vec::new();
    if seen(cx, "agent-working-words") {
        out.push("transcript");
    }
    if cx.debug_bounds("agent-activity").is_some() {
        out.push("line");
    }
    out
}

/// The state shows once (the owner: "it's showing the thinking twice"):
/// in the assistant's place while that can be seen, else on the line over
/// the composer; never both, never neither while the turn runs.
#[gpui::test]
fn the_ais_state_shows_once(cx: &mut TestAppContext) {
    let _g = guard("once");
    let (ws, cx) = open(cx);
    let tx = run(&ws, cx);
    send(&ws, "a question", cx);
    let step = |tx: &async_channel::Sender<RunEvent>, ev: RunEvent, cx: &mut VisualTestContext| {
        tx.send_blocking(ev).unwrap();
        cx.run_until_parked();
    };
    let tool = |ws: &Entity<crate::app::Workspace>, a: Activity, cx: &mut VisualTestContext| {
        ws.update(cx, |ws, cx| ws.chat.update(cx, |c, cx| {
            c.activity = a;
            cx.notify();
        }));
        cx.run_until_parked();
    };
    assert_eq!(states(cx), ["transcript"], "from Send");
    step(&tx, RunEvent::Claude(ClaudeEvent::MessageStart), cx);
    assert_eq!(states(cx), ["transcript"], "thinking");
    step(&tx, RunEvent::Claude(ClaudeEvent::ToolUse("mcp__learning-skills-app__search".into())), cx);
    tool(&ws, Activity::Searching, cx);
    assert_eq!(states(cx), ["transcript"], "a tool step before any text");
    step(&tx, RunEvent::Claude(ClaudeEvent::MessageStart), cx);
    step(&tx, RunEvent::Claude(ClaudeEvent::Delta("Let me look.".into())), cx);
    assert_eq!(states(cx), ["transcript"], "under the text being written");
    step(&tx, RunEvent::Claude(ClaudeEvent::ToolUse("mcp__learning-skills-app__read_note".into())), cx);
    tool(&ws, Activity::Reading(None), cx);
    assert_eq!(states(cx).len(), 1, "a step after text: {:?}", states(cx));
    // Scrolled away from the placeholder: the line says it.
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, cx| {
        for i in 0..40 {
            c.agent_log.insert(0, crate::agent_panel::Line::System(format!("SYNC TEST earlier line {i}")));
        }
        cx.notify();
    }));
    cx.run_until_parked();
    ws.update(cx, |ws, cx| {
        ws.agent_follow = false;
        ws.agent_scroll.set_offset(gpui::point(gpui::px(0.), gpui::px(0.)));
        cx.notify();
    });
    cx.run_until_parked();
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    assert_eq!(states(cx), ["line"], "scrolled up: the placeholder can't be seen");
    step(&tx, RunEvent::Done, cx);
    assert!(states(cx).is_empty(), "the turn over: neither");
}

/// The message field has room at every width, whatever the font: the
/// buttons are under it, inside the card.
#[gpui::test]
fn the_field_has_the_composers_width(cx: &mut TestAppContext) {
    let _g = guard("width");
    let (ws, cx) = open(cx);
    for w in [crate::agent_panel::AGENT_MIN_W, crate::agent_panel::AGENT_W, crate::agent_panel::AGENT_MAX_W] {
        ws.update_in(cx, |ws, window, cx| {
            ws.set_agent_width(w, window, false);
            cx.notify();
        });
        cx.run_until_parked();
        let at = |s: &'static str, cx: &mut VisualTestContext| cx.debug_bounds(s).unwrap_or_else(|| panic!("{s} is drawn"));
        let card = at("agent-composer", cx);
        let field = at("agent-field-box", cx);
        assert!(f32::from(field.size.width) >= f32::from(card.size.width) - 20., "{w}: {field:?} in {card:?}");
        assert!(f32::from(field.size.width) >= 200., "{w}: {field:?}");
        for b in ["ai-model-chip", "agent-send"] {
            let b = at(b, cx);
            assert!(b.top() >= field.bottom() && b.right() <= card.right() && b.left() >= card.left(), "{w}: {b:?} under {field:?}");
        }
    }
}
