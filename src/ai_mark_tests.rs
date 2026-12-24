//! The AI's working mark: the spinning rings, at the transcript's end from
//! Send until the turn is over, a caret while text streams, and Live's sign
//! by its badge.

use super::{LAYERS, LiveSign, Move};
use crate::agent_panel::{ClaudeEvent, Line};
use crate::app::Workspace;
use crate::chat::RunEvent;
use gpui::{Entity, TestAppContext, VisualTestContext};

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
        ws.set_agent_text("Find my note about trees and add a line.", cx);
        ws.send_agent_message(window, cx);
    });
    cx.run_until_parked();
    tx
}

fn step(tx: &async_channel::Sender<RunEvent>, ev: RunEvent, cx: &mut VisualTestContext) {
    tx.send_blocking(ev).unwrap();
    cx.run_until_parked();
}

fn result(text: &str) -> RunEvent {
    RunEvent::Claude(ClaudeEvent::Result { text: text.into(), is_error: false, session: None, resume_failed: false })
}

/// The marks on screen, each with its words, and whether it moves. (The
/// words' own, as VoiceOver reads them.)
fn marks(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<(&'static str, String, bool)> {
    let words = ws.read_with(cx, |ws, cx| ws.chat.read(cx).state_words());
    let moving = cx.debug_bounds("mark-moving").is_some();
    let at = [("agent-working", "end"), ("agent-activity", "above the field")];
    at.into_iter().filter(|(id, _)| cx.debug_bounds(id).is_some()).map(|(_, w)| (w, words.clone(), moving)).collect()
}

/// One moving mark at the transcript's end, saying `words`.
#[track_caller]
fn at_the_end(ws: &Entity<Workspace>, words: &str, cx: &mut VisualTestContext) {
    assert_eq!(marks(ws, cx), [("end", words.to_string(), true)]);
    let (mark, field) = (cx.debug_bounds("agent-working-mark").unwrap(), cx.debug_bounds("agent-composer").unwrap());
    assert!(mark.bottom() <= field.top() && cx.debug_bounds("agent-working-words").is_some(), "in sight, with its words");
    assert_eq!(mark.size.width, gpui::px(super::SIDE));
}

/// A whole turn: the rings from Send to the end, in every state, and with
/// the state's words; "Writing…" while its text comes.
#[gpui::test]
fn the_rings_turn_for_the_whole_turn(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("mark-working");
    let (ws, cx) = open(cx);
    assert!(marks(&ws, cx).is_empty(), "nothing before Send");
    let tx = send(&ws, cx);
    at_the_end(&ws, "Starting\u{2026}", cx);
    step(&tx, RunEvent::Claude(ClaudeEvent::MessageStart), cx);
    at_the_end(&ws, "Thinking\u{2026}", cx);
    step(&tx, RunEvent::Claude(ClaudeEvent::Delta("Let me look.".into())), cx);
    at_the_end(&ws, "Writing\u{2026}", cx);
    let (text, mark) = (cx.debug_bounds("agent-scroll").unwrap(), cx.debug_bounds("agent-working-mark").unwrap());
    assert!(mark.top() > text.top() + gpui::px(40.), "under the question and the text");
    step(&tx, RunEvent::Claude(ClaudeEvent::ToolUse("mcp__learning-skills-app__search".into())), cx);
    at_the_end(&ws, "Thinking\u{2026}", cx);
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, cx| c.tool_called("search", &serde_json::json!({ "query": "trees" }), cx)));
    cx.run_until_parked();
    at_the_end(&ws, "Searching for \u{201C}trees\u{201D}\u{2026}", cx);
    step(&tx, RunEvent::Claude(ClaudeEvent::MessageStart), cx);
    step(&tx, RunEvent::Claude(ClaudeEvent::Delta("Added it.".into())), cx);
    at_the_end(&ws, "Writing\u{2026}", cx);
    step(&tx, result("Added it."), cx);
    assert!(marks(&ws, cx).is_empty() && cx.debug_bounds("mark-moving").is_none(), "gone at the result");
    // The transcript's lines are as before: no placeholder in the log.
    let log = ws.read_with(cx, |ws, cx| ws.chat.read(cx).agent_log.clone());
    assert!(log.iter().all(|l| !matches!(l, Line::Assistant(t) if t.is_empty())), "{log:?}");
}

/// They go with Stop and with an error, also in the middle of the text.
#[gpui::test]
fn stop_and_an_error_take_the_rings_away(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("mark-stopped");
    let (ws, cx) = open(cx);
    for stopped in [true, false] {
        let tx = send(&ws, cx);
        step(&tx, RunEvent::Claude(ClaudeEvent::Delta("Two notes".into())), cx);
        at_the_end(&ws, "Writing\u{2026}", cx);
        if stopped {
            ws.update(cx, |ws, cx| _ = ws.stop_ai(cx));
            cx.run_until_parked();
        } else {
            step(&tx, RunEvent::Err("it broke".into()), cx);
            step(&tx, RunEvent::Done, cx);
        }
        assert!(marks(&ws, cx).is_empty() && cx.debug_bounds("mark-moving").is_none(), "stopped {stopped}");
    }
}

/// Ollama's turn too.
#[gpui::test]
fn ollamas_turn_has_them_too(cx: &mut TestAppContext) {
    use crate::ollama::OllamaEvent::{AssistantText, Done, ToolCall};
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("mark-ollama");
    let (ws, cx) = open(cx);
    let (tx, rx) = async_channel::unbounded();
    ws.update_in(cx, |ws, window, cx| {
        ws.chat.update(cx, |c, _| {
            c.provider = crate::app::Provider::Ollama;
            c.fake_ollama.push_back(rx);
        });
        ws.set_agent_text("trees", cx);
        ws.send_agent_message(window, cx);
    });
    cx.run_until_parked();
    at_the_end(&ws, "Starting\u{2026}", cx);
    for (ev, words) in [
        (AssistantText("Let me look.".into()), "Writing\u{2026}"),
        (ToolCall("search".into(), serde_json::json!({ "query": "trees" })), "Searching for \u{201C}trees\u{201D}\u{2026}"),
        (AssistantText("Two notes.".into()), "Writing\u{2026}"),
    ] {
        tx.send_blocking(ev).unwrap();
        cx.run_until_parked();
        at_the_end(&ws, words, cx);
    }
    tx.send_blocking(Done(Vec::new())).unwrap();
    cx.run_until_parked();
    assert!(marks(&ws, cx).is_empty());
}

/// A reply growing past the panel, piece by piece, while the view follows
/// it: the mark goes down with it, and the one above the field is in no
/// frame. Scrolled up, that one says it instead; back at the end, not.
#[gpui::test]
fn one_mark_wherever_the_transcript_is(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("mark-scroll");
    let (ws, cx) = open(cx);
    let tx = send(&ws, cx);
    super::ABOVE.with(|a| a.set(0));
    for i in 0..60 {
        step(&tx, RunEvent::Claude(ClaudeEvent::Delta(format!("SYNC TEST a line that is long enough to wrap in the panel, {i}.\n\n"))), cx);
        cx.executor().advance_clock(std::time::Duration::from_millis(60));
        cx.run_until_parked();
        assert_eq!(super::ABOVE.with(|a| a.get()), 0, "piece {i}: never above the field");
    }
    at_the_end(&ws, "Writing\u{2026}", cx);
    assert!(ws.read_with(cx, |ws, _| ws.agent_scroll.max_offset().y) > gpui::px(200.), "it did scroll");
    let wheel = |y: f32, cx: &mut VisualTestContext| {
        let at = cx.debug_bounds("agent-scroll").unwrap().center();
        cx.simulate_event(gpui::ScrollEvent { position: at, delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(y))), ..Default::default() });
        cx.run_until_parked();
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
    };
    wheel(400., cx);
    let above = cx.debug_bounds("agent-activity").expect("scrolled up: above the field");
    let end = cx.debug_bounds("agent-working-mark").unwrap();
    assert!(end.top() >= above.bottom(), "the other one can't be seen: {end:?}");
    assert!(ws.read_with(cx, |ws, cx| ws.chat.read(cx).activity_line()).as_deref() == Some("Writing\u{2026}"));
    // Text that comes now moves nothing, and it stays there.
    step(&tx, RunEvent::Claude(ClaudeEvent::Delta("More.\n\n".into())), cx);
    assert!(cx.debug_bounds("agent-activity").is_some());
    wheel(-4000., cx);
    at_the_end(&ws, "Writing\u{2026}", cx);
}

/// The caret only while text streams: at the end of the reply's last line.
#[gpui::test]
fn the_caret_shows_only_while_text_streams(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("mark-caret");
    let (ws, cx) = open(cx);
    let shown_end = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| {
        ws.read_with(cx, |ws, cx| {
            let c = ws.chat.read(cx);
            let i = c.agent_log.iter().rposition(|l| matches!(l, Line::Assistant(_)))?;
            let v = ws.reply_views.get(&i)?;
            let ed = v.editor.read(cx);
            Some(ed.core.doc.blocks.last()?.text.text.clone())
        })
    };
    let tx = send(&ws, cx);
    assert!(!ws.read_with(cx, |ws, cx| super::caret_shown(ws.chat.read(cx))), "no text yet");
    step(&tx, RunEvent::Claude(ClaudeEvent::Delta("The first words".into())), cx);
    assert!(ws.read_with(cx, |ws, cx| super::caret_shown(ws.chat.read(cx))));
    assert_eq!(shown_end(&ws, cx).as_deref(), Some(format!("The first words{}", super::CARET).as_str()));
    // Copying takes the reply, not the caret.
    assert!(ws.read_with(cx, |ws, cx| matches!(ws.chat.read(cx).agent_log.last(), Some(Line::Assistant(t)) if t == "The first words")));
    step(&tx, RunEvent::Claude(ClaudeEvent::Result { text: "The first words".into(), is_error: false, session: None, resume_failed: false }), cx);
    assert!(!ws.read_with(cx, |ws, cx| super::caret_shown(ws.chat.read(cx))));
    assert_eq!(shown_end(&ws, cx).as_deref(), Some("The first words"), "gone at the result");
}

/// Live's sign by its badge: listening, thinking once you've spoken,
/// speaking while its answer comes, listening again.
#[gpui::test]
fn lives_sign_follows_its_turn(cx: &mut TestAppContext) {
    use crate::live::LiveEvent;
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("mark-live");
    let (ws, cx) = open(cx);
    let sign = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| {
        let s = ws.read_with(cx, |ws, cx| super::live_sign(ws.live_on, ws.chat.read(cx)));
        for word in ["Listening", "Thinking", "Answering"] {
            let drawn = cx.debug_bounds(Box::leak(format!("live-sign-{word}").into_boxed_str())).is_some_and(|b| b.size.width > gpui::px(0.));
            assert_eq!(drawn, s.is_some_and(|s| s.words() == word), "{s:?}: {word}");
        }
        // Its rings turn, except while it listens.
        let live = cx.debug_bounds("agent-live-sign");
        let turning = cx.debug_bounds("live-sign-moving").is_some();
        assert_eq!(turning, s.is_some_and(|s| s != LiveSign::Listening), "{s:?}");
        (s, live.is_some())
    };
    assert_eq!(sign(&ws, cx), (None, false), "not live");
    cx.update(|window, cx| ws.update(cx, |ws, _| ws.set_agent_width(560., window, false)));
    let (tx, rx) = async_channel::unbounded();
    ws.update(cx, |ws, cx| {
        ws.live_on = true;
        ws.spawn_live_claude_pump(rx, cx);
        cx.notify();
    });
    cx.run_until_parked();
    assert_eq!(sign(&ws, cx), (Some(LiveSign::Listening), true));
    // You've spoken: what `commit_live_pending` does.
    ws.update(cx, |ws, cx| {
        ws.chat.update(cx, |c, cx| {
            c.push(Line::User("what's in my tree note".into()), cx);
            c.push(Line::Assistant(String::new()), cx);
            c.agent_streaming = true;
            cx.notify();
        })
    });
    cx.run_until_parked();
    assert_eq!(sign(&ws, cx), (Some(LiveSign::Thinking), true));
    tx.send_blocking(LiveEvent::AssistantText("It says".into())).unwrap();
    cx.executor().advance_clock(crate::app::Workspace::LIVE_POLL);
    cx.run_until_parked();
    assert_eq!(sign(&ws, cx), (Some(LiveSign::Speaking), true));
    at_the_end(&ws, "Writing\u{2026}", cx);
    tx.send_blocking(LiveEvent::Result).unwrap();
    cx.executor().advance_clock(crate::app::Workspace::LIVE_POLL);
    cx.run_until_parked();
    assert_eq!(sign(&ws, cx), (Some(LiveSign::Listening), true));
    // Too narrow for the word: the mark alone.
    cx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            ws.set_agent_width(crate::agent_panel::AGENT_MIN_W, window, false);
            cx.notify();
        })
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("agent-live-sign").is_some() && cx.debug_bounds("live-sign-Listening").is_none());
}

/// Its heart stands still, and round it three rings turn, each against the
/// next and at its own speed: about a second a turn, seen at a glance.
#[test]
fn the_rings_turn_against_each_other() {
    let still: Vec<_> = LAYERS.iter().filter(|l| l.moves == Move::Still).map(|l| l.file).collect();
    assert_eq!(still, ["log-face", "log-open-heart"]);
    let turns: Vec<i32> = LAYERS.iter().filter_map(|l| if let Move::Turn(ms) = l.moves { Some(ms) } else { None }).collect();
    assert_eq!(turns.len(), 3);
    assert!(turns.iter().all(|ms| (800..=1400).contains(&ms.abs())), "{turns:?}");
    assert!(turns.windows(2).all(|w| w[0].signum() != w[1].signum() && w[0].abs() != w[1].abs()), "{turns:?}");
    assert_eq!(Move::Still.timed(), None);
}

/// The files are small, and every one is in the app.
#[test]
fn the_layers_are_there_and_small() {
    use gpui::AssetSource;
    for l in LAYERS {
        let file = crate::design::icons::Assets.load(&format!("icons/{}.svg", l.file)).unwrap().expect(l.file);
        assert!(file.len() <= 3000, "{}: {}", l.file, file.len());
    }
}

/// Lets what the window had queued pass (its first frames, Stop's 150 ms
/// fade in), then counts what it renders over 5 more frames.
fn renders_over_five_frames(cx: &mut VisualTestContext) -> u64 {
    let frame = |cx: &mut VisualTestContext| {
        let asked = cx.update(|window, cx| window.simulate_next_frame(cx));
        cx.executor().advance_clock(std::time::Duration::from_millis(100));
        cx.run_until_parked();
        asked
    };
    for _ in 0..4 {
        frame(cx);
    }
    let before = crate::app::RENDERS.with(|r| r.get());
    for _ in 0..5 {
        assert_eq!(frame(cx), 0, "no frame asked of the window");
    }
    crate::app::RENDERS.with(|r| r.get()) - before
}

/// The rings move in the scene: the window isn't rendered again for them,
/// at the transcript's end, under a reply, above the field or in Live's
/// sign. Under Reduce Motion nothing moves, and the mark and words stay.
#[gpui::test]
fn the_motion_never_renders_the_window_again(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("mark-frames");
    let (ws, cx) = open(cx);
    let tx = send(&ws, cx);
    assert!(cx.debug_bounds("mark-moving").is_some());
    assert_eq!(renders_over_five_frames(cx), 0, "before the first word");
    step(&tx, RunEvent::Claude(ClaudeEvent::Delta("One. ".repeat(900))), cx);
    assert!(cx.debug_bounds("mark-moving").is_some());
    assert_eq!(renders_over_five_frames(cx), 0, "under a reply");
    ws.update(cx, |ws, cx| {
        ws.live_on = true;
        ws.agent_follow = false;
        ws.agent_scroll.set_offset(gpui::point(gpui::px(0.), gpui::px(0.)));
        cx.notify();
    });
    cx.run_until_parked();
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    assert!(cx.debug_bounds("agent-activity").is_some() && cx.debug_bounds("agent-live-sign").is_some());
    assert_eq!(renders_over_five_frames(cx), 0, "above the field, and Live's");
    cx.update(|_, cx| cx.set_reduce_motion(true));
    ws.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    assert!(cx.debug_bounds("mark-moving").is_none(), "Reduce Motion: still");
    assert!(cx.debug_bounds("agent-working-mark").is_some() && cx.debug_bounds("agent-activity").is_some() && cx.debug_bounds("agent-working-words").is_some());
}

/// The words stand beside the middle of the mark.
#[gpui::test]
fn the_words_are_centred_beside_the_mark(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("mark-centred");
    let (ws, cx) = open(cx);
    let _tx = send(&ws, cx);
    let (m, w) = (cx.debug_bounds("agent-working-mark").unwrap(), cx.debug_bounds("agent-working-words").unwrap());
    assert!((m.center().y - w.center().y).abs() <= gpui::px(1.), "{m:?} {w:?}");
    assert!(w.left() >= m.right());
}

/// What an older build saved says nothing any more, isn't written to, and
/// Settings has no row for it.
#[gpui::test]
fn an_older_choice_changes_nothing(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("mark-older");
    crate::persistence::write_meta("ai.working_mark", "heartbeat");
    let (ws, cx) = open(cx);
    let _tx = send(&ws, cx);
    at_the_end(&ws, "Starting\u{2026}", cx);
    ws.update_in(cx, |ws, window, cx| crate::settings_overlay::open_settings(ws, Some(crate::settings_overlay::Section::Ai), window, cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("settings-card").is_some());
    assert!(["working-mark-rolling", "working-mark-heartbeat", "working-mark-spinning"].into_iter().all(|id| cx.debug_bounds(id).is_none()));
    assert_eq!(crate::persistence::read_meta("ai.working_mark").as_deref(), Some("heartbeat"), "left as it was");
}

/// Live's next question starts with "Thinking…", not with what the last
/// answer left. (The session is a program that does nothing.)
#[gpui::test]
fn lives_next_question_is_thinking_again(cx: &mut TestAppContext) {
    use crate::live::{LiveEvent, LiveSession};
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("mark-live-next");
    let (ws, cx) = open(cx);
    let (tx, rx) = async_channel::unbounded();
    let nothing = std::path::Path::new("/usr/bin/true");
    let session = LiveSession::spawn(nothing, std::path::Path::new("none.json"), crate::web_pages::Web::Off, tx.clone()).unwrap();
    ws.update(cx, |ws, cx| {
        ws.live_on = true;
        ws.live_session = Some(session.into());
        ws.spawn_live_claude_pump(rx, cx);
    });
    for _ in 0..2 {
        ws.update(cx, |ws, cx| {
            ws.chat_line(Line::User("and the next".into()), cx);
            ws.dispatch_live_utterance("and the next".into(), cx);
        });
        cx.run_until_parked();
        at_the_end(&ws, "Thinking\u{2026}", cx);
        tx.send_blocking(LiveEvent::AssistantText("It says".into())).unwrap();
        cx.executor().advance_clock(crate::app::Workspace::LIVE_POLL);
        cx.run_until_parked();
        at_the_end(&ws, "Writing\u{2026}", cx);
        // The turn ends without a word from the state.
        tx.send_blocking(LiveEvent::Result).unwrap();
        cx.executor().advance_clock(crate::app::Workspace::LIVE_POLL);
        cx.run_until_parked();
        assert!(marks(&ws, cx).is_empty());
    }
    // Sent because the recogniser gave up in a silence. (Live is off by
    // then, so no new one listens.)
    ws.update(cx, |ws, cx| {
        ws.live_on = false;
        ws.set_agent_text("and the last", cx);
        let t = learning_skills_speech::Transcript { text: "(recognition error: No speech detected)".into(), is_final: true };
        ws.live_heard(ws.live_gen, t, cx);
    });
    cx.run_until_parked();
    at_the_end(&ws, "Thinking\u{2026}", cx);
}

// ---- the sent message at the top, the answer growing down under it ----

/// How far the transcript is scrolled down.
fn scrolled(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> f32 {
    ws.read_with(cx, |ws, _| -f32::from(ws.agent_scroll.offset().y))
}

/// One more frame with nothing new: what stays on screen.
fn next_frame(cx: &mut VisualTestContext) {
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
}

/// A turn that's over, much longer than the panel.
fn a_long_turn(ws: &Entity<Workspace>, cx: &mut VisualTestContext) {
    let tx = send(ws, cx);
    let text = "SYNC TEST a line that is long enough to wrap in the panel.\n\n".repeat(40);
    step(&tx, RunEvent::Claude(ClaudeEvent::Delta(text.clone())), cx);
    step(&tx, result(&text), cx);
    assert!(ws.read_with(cx, |ws, _| ws.agent_scroll.max_offset().y) > gpui::px(400.), "it scrolls");
}

/// The last message of yours: its place in the log, and where it's drawn.
fn sent(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> gpui::Bounds<gpui::Pixels> {
    let i = ws.read_with(cx, |ws, cx| ws.chat.read(cx).agent_log.iter().rposition(|l| matches!(l, Line::User(_))).unwrap());
    cx.debug_bounds(Box::leak(format!("agent-message-{i}").into_boxed_str())).expect("the message is drawn")
}

/// The sent message is at the top of the transcript's room (its bubble's
/// 8pt above its text), nothing older above it in sight, and the end is in
/// view.
#[track_caller]
fn sent_is_at_the_top(ws: &Entity<Workspace>, cx: &mut VisualTestContext) {
    let (room, msg) = (cx.debug_bounds("agent-scroll").unwrap(), sent(ws, cx));
    assert_eq!(f32::from(msg.top() - room.top()), 8., "the message is at the room's top: {msg:?} in {room:?}");
    assert!(ws.read_with(cx, |ws, _| crate::agent_panel::at_bottom(&ws.agent_scroll)), "the end is in view");
}

/// The mark is directly under `above` (its 8pt gap, and the copy row under
/// a message), in the room.
#[track_caller]
fn mark_is_under(above: gpui::Pixels, cx: &mut VisualTestContext) {
    let (room, mark) = (cx.debug_bounds("agent-scroll").unwrap(), cx.debug_bounds("agent-working-mark").unwrap());
    let gap = f32::from(mark.top() - above);
    assert!((0. ..=48.).contains(&gap), "the mark is right under it: {gap}");
    assert!(mark.bottom() <= room.bottom(), "in the room");
}

const PIECE: &str = "SYNC TEST one more line of the answer.\n\n";

/// Send, in a chat longer than the panel: the message goes to the top of
/// the room, the mark right under it. The answer's pieces grow down into
/// the room: nothing scrolls while they fit, and the mark goes down under
/// them. Once it's over, nothing moves.
#[gpui::test]
fn a_sent_message_goes_to_the_top_and_the_answer_grows_under_it(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("mark-top");
    let (ws, cx) = open(cx);
    a_long_turn(&ws, cx);
    let before = scrolled(&ws, cx);
    let tx = send(&ws, cx);
    at_the_end(&ws, "Starting\u{2026}", cx);
    sent_is_at_the_top(&ws, cx);
    let at = scrolled(&ws, cx);
    assert!(at > before + 100., "it went there: {before} to {at}");
    mark_is_under(sent(&ws, cx).bottom() + gpui::px(8.), cx);
    next_frame(cx);
    sent_is_at_the_top(&ws, cx);
    assert_eq!(scrolled(&ws, cx), at);
    let mut mark = cx.debug_bounds("agent-working-mark").unwrap().top();
    for i in 1..=3 {
        step(&tx, RunEvent::Claude(ClaudeEvent::Delta(PIECE.into())), cx);
        cx.executor().advance_clock(std::time::Duration::from_millis(120));
        cx.run_until_parked();
        at_the_end(&ws, "Writing\u{2026}", cx);
        assert_eq!(scrolled(&ws, cx), at, "piece {i}: nothing scrolls while it fits");
        sent_is_at_the_top(&ws, cx);
        let now = cx.debug_bounds("agent-working-mark").unwrap().top();
        assert!(now > mark, "piece {i}: the mark went down under the text");
        mark = now;
    }
    step(&tx, result(&PIECE.repeat(3)), cx);
    assert!(marks(&ws, cx).is_empty());
    assert_eq!(scrolled(&ws, cx), at, "the turn is over: nothing moves");
    next_frame(cx);
    assert_eq!(scrolled(&ws, cx), at);
    sent_is_at_the_top(&ws, cx);
}

/// The answer outgrows the room: from there its end is followed, as
/// before. Scrolled up, it's left there; "↓" is offered.
#[gpui::test]
fn an_answer_that_outgrows_the_room_is_followed(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("mark-outgrows");
    let (ws, cx) = open(cx);
    a_long_turn(&ws, cx);
    let tx = send(&ws, cx);
    sent_is_at_the_top(&ws, cx);
    let at = scrolled(&ws, cx);
    super::ABOVE.with(|a| a.set(0));
    for i in 0..40 {
        step(&tx, RunEvent::Claude(ClaudeEvent::Delta(PIECE.into())), cx);
        cx.executor().advance_clock(std::time::Duration::from_millis(120));
        cx.run_until_parked();
        assert_eq!(super::ABOVE.with(|a| a.get()), 0, "piece {i}: never above the field");
    }
    at_the_end(&ws, "Writing\u{2026}", cx);
    assert!(scrolled(&ws, cx) > at + 200., "the end is followed: {at} to {}", scrolled(&ws, cx));
    assert!(ws.read_with(cx, |ws, _| crate::agent_panel::at_bottom(&ws.agent_scroll)));
    let room = cx.debug_bounds("agent-scroll").unwrap();
    assert!(sent(&ws, cx).bottom() < room.top(), "the message went up out of the room");
    // Scrolled up to read: left there.
    cx.simulate_event(gpui::ScrollEvent { position: room.center(), delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(250.))), ..Default::default() });
    cx.run_until_parked();
    next_frame(cx);
    assert!(!ws.read_with(cx, |ws, _| ws.agent_follow), "scrolled up: not following");
    let there = scrolled(&ws, cx);
    step(&tx, RunEvent::Claude(ClaudeEvent::Delta(PIECE.repeat(5))), cx);
    cx.executor().advance_clock(std::time::Duration::from_millis(120));
    cx.run_until_parked();
    assert_eq!(scrolled(&ws, cx), there, "left where it's read");
    assert!(cx.debug_bounds("agent-activity").is_some(), "above the field");
    assert!(!ws.read_with(cx, |ws, _| crate::agent_panel::at_bottom(&ws.agent_scroll)), "and \u{2193} is offered");
}

/// Scrolled up while the answer still fits in the room: that's kept too.
#[gpui::test]
fn a_scroll_up_while_the_answer_still_fits_is_kept(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("mark-fits-up");
    let (ws, cx) = open(cx);
    a_long_turn(&ws, cx);
    let tx = send(&ws, cx);
    let at = scrolled(&ws, cx);
    let room = cx.debug_bounds("agent-scroll").unwrap();
    cx.simulate_event(gpui::ScrollEvent { position: room.center(), delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(150.))), ..Default::default() });
    cx.run_until_parked();
    next_frame(cx);
    assert_eq!(scrolled(&ws, cx), at - 150.);
    step(&tx, RunEvent::Claude(ClaudeEvent::Delta(PIECE.repeat(3))), cx);
    cx.executor().advance_clock(std::time::Duration::from_millis(120));
    cx.run_until_parked();
    assert_eq!(scrolled(&ws, cx), at - 150., "left where it was put");
}

/// Scrolled up in the older messages, Send goes to the new message.
#[gpui::test]
fn send_while_scrolled_up_goes_to_the_new_message(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("mark-top-from-above");
    let (ws, cx) = open(cx);
    a_long_turn(&ws, cx);
    let room = cx.debug_bounds("agent-scroll").unwrap();
    cx.simulate_event(gpui::ScrollEvent { position: room.center(), delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(600.))), ..Default::default() });
    cx.run_until_parked();
    next_frame(cx);
    assert!(!ws.read_with(cx, |ws, _| ws.agent_follow || crate::agent_panel::at_bottom(&ws.agent_scroll)), "reading above");
    let _tx = send(&ws, cx);
    sent_is_at_the_top(&ws, cx);
    mark_is_under(sent(&ws, cx).bottom() + gpui::px(8.), cx);
}

/// The first message of an empty chat is at the top as it always was; and
/// the next Send, while the turn before still has room under it, takes
/// that room for itself: the old turn is only as high as its lines.
#[gpui::test]
fn the_first_message_and_the_next_one_each_go_to_the_top(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("mark-top-first");
    let (ws, cx) = open(cx);
    assert!(cx.debug_bounds("agent-empty").is_some());
    // Four lines in the field: Send empties it, and the room is higher in
    // the same frame.
    let (tx, rx) = async_channel::unbounded();
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, _| c.fake_runs.push_back(rx)));
    ws.update_in(cx, |ws, window, cx| {
        ws.set_agent_text("one\ntwo\nthree\nfour", cx);
        ws.send_agent_message(window, cx);
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("agent-empty").is_none());
    sent_is_at_the_top(&ws, cx);
    assert_eq!(scrolled(&ws, cx), 0.);
    assert_eq!(ws.read_with(cx, |ws, _| f32::from(ws.agent_scroll.max_offset().y)), 0., "one room high, no more");
    step(&tx, RunEvent::Claude(ClaudeEvent::Delta("A short answer.".into())), cx);
    step(&tx, result("A short answer."), cx);
    assert_eq!(scrolled(&ws, cx), 0.);
    let first = f32::from(cx.debug_bounds("agent-reply-1").unwrap().bottom() - cx.debug_bounds("agent-scroll").unwrap().top());
    let tx = send(&ws, cx);
    sent_is_at_the_top(&ws, cx);
    let at = scrolled(&ws, cx);
    assert!(at > 0. && at < first + 80., "above it, the first turn as high as its lines ({first}): {at}");
    mark_is_under(sent(&ws, cx).bottom() + gpui::px(8.), cx);
    next_frame(cx);
    assert_eq!(scrolled(&ws, cx), at);
    step(&tx, RunEvent::Claude(ClaudeEvent::Delta("Another.".into())), cx);
    assert_eq!(scrolled(&ws, cx), at);
}

/// While the turn fits in the room, the room changing (the field growing,
/// a lower window) leaves the message at the top.
#[gpui::test]
fn the_message_stays_at_the_top_when_the_room_changes(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("mark-top-room");
    let (ws, cx) = open(cx);
    a_long_turn(&ws, cx);
    let _tx = send(&ws, cx);
    sent_is_at_the_top(&ws, cx);
    let at = scrolled(&ws, cx);
    let high = cx.debug_bounds("agent-scroll").unwrap().size.height;
    ws.update(cx, |ws, cx| ws.set_agent_text("one\ntwo\nthree\nfour", cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("agent-scroll").unwrap().size.height < high - gpui::px(24.), "the field took room");
    sent_is_at_the_top(&ws, cx);
    assert_eq!(scrolled(&ws, cx), at);
    let window = cx.update(|window, _| window.viewport_size());
    cx.simulate_resize(gpui::size(window.width, window.height - gpui::px(150.)));
    cx.run_until_parked();
    sent_is_at_the_top(&ws, cx);
    assert_eq!(scrolled(&ws, cx), at);
    at_the_end(&ws, "Starting\u{2026}", cx);
}

/// A chat cut by a lock: the line is at the chat's end when the cut is
/// made; the next message goes to the top, the line just out of the room
/// above it.
#[gpui::test]
fn the_cut_line_stays_above_the_next_message(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("mark-top-cut");
    let (ws, cx) = open(cx);
    a_long_turn(&ws, cx);
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, cx| {
        c.cut_here();
        cx.notify();
    }));
    cx.run_until_parked();
    next_frame(cx);
    let room = cx.debug_bounds("agent-scroll").unwrap();
    assert!(cx.debug_bounds("chat-cut-line").is_some());
    let _tx = send(&ws, cx);
    sent_is_at_the_top(&ws, cx);
    let line = cx.debug_bounds("chat-cut-line").unwrap();
    assert_eq!(f32::from(room.top() - line.bottom()), 16., "the line is just above the room");
}

/// A turn that starts elsewhere (the iPhone's, Live's): its message goes
/// to the top in a window that follows the end, and moves nothing in one
/// that's reading above.
#[gpui::test]
fn a_turn_from_elsewhere_goes_to_the_top_only_when_followed(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("mark-top-elsewhere");
    let (ws, cx) = open(cx);
    a_long_turn(&ws, cx);
    let said = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| {
        ws.update(cx, |ws, cx| {
            ws.chat.update(cx, |c, cx| {
                c.push(Line::User("what's in my tree note".into()), cx);
                c.push(Line::Assistant(String::new()), cx);
                c.agent_streaming = true;
                cx.notify();
            })
        });
        cx.run_until_parked();
        next_frame(cx);
    };
    said(&ws, cx);
    sent_is_at_the_top(&ws, cx);
    mark_is_under(sent(&ws, cx).bottom() + gpui::px(8.), cx);
    // Reading above when the next one comes.
    let room = cx.debug_bounds("agent-scroll").unwrap();
    cx.simulate_event(gpui::ScrollEvent { position: room.center(), delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(500.))), ..Default::default() });
    cx.run_until_parked();
    next_frame(cx);
    let there = scrolled(&ws, cx);
    said(&ws, cx);
    assert_eq!(scrolled(&ws, cx), there, "left where it's read");
    assert!(!ws.read_with(cx, |ws, _| crate::agent_panel::at_bottom(&ws.agent_scroll)), "\u{2193} is offered");
}

// ---- the end stays in view when the room shrinks ----

/// A reply long enough to scroll, still being written, followed to its end.
fn a_long_reply_being_written(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> async_channel::Sender<RunEvent> {
    let tx = send(ws, cx);
    step(&tx, RunEvent::Claude(ClaudeEvent::Delta("SYNC TEST a line that is long enough to wrap in the panel.\n\n".repeat(40))), cx);
    at_the_end(ws, "Writing\u{2026}", cx);
    assert!(ws.read_with(cx, |ws, _| ws.agent_scroll.max_offset().y) > gpui::px(400.), "it scrolls");
    tx
}

/// The mark under the text, inside the transcript's own room, the end in
/// view, and the one above the field drawn in no frame since `ABOVE` was 0.
#[track_caller]
fn under_the_text_in_view(ws: &Entity<Workspace>, cx: &mut VisualTestContext) {
    at_the_end(ws, "Writing\u{2026}", cx);
    let (room, mark) = (cx.debug_bounds("agent-scroll").unwrap(), cx.debug_bounds("agent-working-mark").unwrap());
    assert!(mark.top() >= room.top() && mark.bottom() <= room.bottom(), "the mark is in the transcript's room: {mark:?} in {room:?}");
    assert!(ws.read_with(cx, |ws, _| crate::agent_panel::at_bottom(&ws.agent_scroll)), "the end is in view");
    assert_eq!(super::ABOVE.with(|a| a.get()), 0, "never above the field");
}

/// The transcript's room, in points high.
fn room(cx: &mut VisualTestContext) -> f32 {
    f32::from(cx.debug_bounds("agent-scroll").unwrap().size.height)
}

/// Followed to its end, the transcript keeps its end in view when the
/// message field takes room from it and no text comes to scroll it (the
/// next message typed while this one is answered). The mark stays under
/// the text; the one above the field is in no frame.
#[gpui::test]
fn the_end_stays_in_view_when_the_field_grows(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("mark-room");
    let (ws, cx) = open(cx);
    let _tx = a_long_reply_being_written(&ws, cx);
    super::ABOVE.with(|a| a.set(0));
    let before = room(cx);
    ws.update(cx, |ws, cx| ws.set_agent_text("one\ntwo\nthree\nfour", cx));
    cx.run_until_parked();
    assert!(before - room(cx) > crate::agent_panel::BOTTOM_SLOP, "the field took room from the transcript");
    under_the_text_in_view(&ws, cx);
    next_frame(cx);
    under_the_text_in_view(&ws, cx);
}

/// And when the window is made lower.
#[gpui::test]
fn the_end_stays_in_view_when_the_window_gets_lower(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("mark-room-window");
    let (ws, cx) = open(cx);
    let _tx = a_long_reply_being_written(&ws, cx);
    super::ABOVE.with(|a| a.set(0));
    let before = room(cx);
    let window = cx.update(|window, _| window.viewport_size());
    cx.simulate_resize(gpui::size(window.width, window.height - gpui::px(200.)));
    cx.run_until_parked();
    assert!(before - room(cx) > 100., "the window took room from the transcript");
    under_the_text_in_view(&ws, cx);
    next_frame(cx);
    under_the_text_in_view(&ws, cx);
}

/// Away from the end, the room shrinking pulls nothing down: moved there by
/// the bar's thumb (which sets the place and tells nobody, so the reply is
/// still followed), or scrolled up to read. The mark above the field says
/// the work goes on.
#[gpui::test]
fn away_from_the_end_a_shrinking_room_moves_nothing(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("mark-room-away");
    let (ws, cx) = open(cx);
    let _tx = a_long_reply_being_written(&ws, cx);
    let grow = |lines: &str, ws: &Entity<Workspace>, cx: &mut VisualTestContext| {
        let before = room(cx);
        ws.update(cx, |ws, cx| ws.set_agent_text(lines, cx));
        cx.run_until_parked();
        next_frame(cx);
        let after = room(cx);
        assert!(before - after > crate::agent_panel::BOTTOM_SLOP, "the field grew: {before} to {after}");
    };
    // The thumb, dragged up.
    let end = scrolled(&ws, cx);
    ws.update(cx, |ws, cx| {
        ws.agent_scroll.set_offset(gpui::point(gpui::px(0.), gpui::px(-(end - 300.))));
        cx.notify();
    });
    cx.run_until_parked();
    next_frame(cx);
    assert!(ws.read_with(cx, |ws, _| ws.agent_follow), "the thumb told nobody");
    assert_eq!(scrolled(&ws, cx), end - 300., "it stays where the thumb put it");
    grow("one\ntwo\nthree", &ws, cx);
    assert_eq!(scrolled(&ws, cx), end - 300., "and when the field grows");
    assert!(cx.debug_bounds("agent-activity").is_some(), "above the field instead");
    // Back at the end, then scrolled up to read.
    ws.update(cx, |ws, cx| ws.set_agent_text("", cx));
    let at = cx.debug_bounds("agent-scroll").unwrap().center();
    let wheel = |y: f32, cx: &mut VisualTestContext| {
        cx.simulate_event(gpui::ScrollEvent { position: at, delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(y))), ..Default::default() });
        cx.run_until_parked();
        next_frame(cx);
    };
    wheel(-4000., cx);
    at_the_end(&ws, "Writing\u{2026}", cx);
    wheel(250., cx);
    assert!(!ws.read_with(cx, |ws, _| ws.agent_follow), "scrolled up: not following");
    let there = scrolled(&ws, cx);
    grow("one\ntwo\nthree", &ws, cx);
    assert_eq!(scrolled(&ws, cx), there, "left where it was read");
    assert!(cx.debug_bounds("agent-activity").is_some(), "above the field instead");
    // Scrolled up by a little only, the end still near.
    ws.update(cx, |ws, cx| ws.set_agent_text("", cx));
    wheel(-4000., cx);
    at_the_end(&ws, "Writing\u{2026}", cx);
    // Following again, so it's this small scroll that stops it.
    ws.update(cx, |ws, _| ws.agent_follow = true);
    wheel(10., cx);
    assert!(!ws.read_with(cx, |ws, _| ws.agent_follow), "scrolled up: not following");
    let there = scrolled(&ws, cx);
    grow("one\ntwo\nthree", &ws, cx);
    assert_eq!(scrolled(&ws, cx), there, "left there too");
}
