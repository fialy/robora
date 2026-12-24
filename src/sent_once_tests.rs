//! A message goes in the chat once and is sent once (the owner, on main
//! at 1a57943: "my message gets sent/shown twice in the AI panel").
//!
//! Live: when the silence timer commits an utterance it drops the
//! recognizer, and a dropped recognizer still delivers its final text
//! (`Recognizer::stop`: "the last words, then the final text, still
//! come"). That final belongs to an utterance already sent.

use crate::agent_panel::{ClaudeEvent, Line};
use crate::app::Workspace;
use crate::chat::RunEvent;
use gpui::{Entity, Focusable, TestAppContext, VisualTestContext};
use learning_skills_speech::Transcript;

fn open(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(|window, cx| Workspace::new_in(window, cx));
    cx.run_until_parked();
    (ws, cx)
}

fn users(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<String> {
    ws.read_with(cx, |ws, cx| {
        ws.chat.read(cx).agent_log.iter().filter_map(|l| if let Line::User(t) = l { Some(t.clone()) } else { None }).collect()
    })
}

fn runs(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> usize {
    ws.read_with(cx, |ws, cx| ws.chat.read(cx).prompts.len())
}

/// Two fake runs queued: a second spawn would take the second one.
fn queue_two(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> async_channel::Sender<RunEvent> {
    let (tx, rx) = async_channel::unbounded();
    let (_tx2, rx2) = async_channel::unbounded::<RunEvent>();
    ws.update(cx, |ws, cx| {
        ws.chat.update(cx, |c, _| {
            c.provider = crate::app::Provider::Claude;
            c.fake_runs.push_back(rx);
            c.fake_runs.push_back(rx2);
        })
    });
    tx
}

fn typed_send_goes_once(by_button: bool, cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new(if by_button { "sent-once-button" } else { "sent-once-return" });
    let _turn = crate::ai_ask::tests::turn();
    let mut second = cx.clone();
    let (ws, cx) = open(cx);
    // A second window, its own panel open too.
    let (other, ocx) = second.add_window_view(|window, cx| Workspace::new_in(window, cx));
    ocx.run_until_parked();
    for (w, c) in [(&ws, &mut *cx), (&other, &mut *ocx)] {
        w.update_in(c, |ws, window, cx| {
            if !ws.agent_open {
                ws.toggle_agent(window, cx);
            }
        });
        c.run_until_parked();
    }
    let tx = queue_two(&ws, cx);
    ws.update_in(cx, |ws, window, cx| {
        ws.set_agent_text("SYNC TEST hello once", cx);
        let f = ws.agent_field.read(cx).focus_handle(cx);
        window.focus(&f, cx);
    });
    cx.run_until_parked();
    if by_button {
        let at = cx.debug_bounds("agent-send").expect("the send button").center();
        cx.simulate_click(at, gpui::Modifiers::default());
    } else {
        cx.simulate_keystrokes("enter");
    }
    cx.run_until_parked();
    ocx.run_until_parked();
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::Delta("Hi.".into()))).unwrap();
    tx.send_blocking(RunEvent::Done).unwrap();
    cx.run_until_parked();
    ocx.run_until_parked();
    assert_eq!(users(&ws, cx), ["SYNC TEST hello once"], "one line in the chat");
    assert_eq!(runs(&ws, cx), 1, "one run");
    let id = ws.read_with(cx, |ws, cx| ws.chat.read(cx).current_chat).expect("saved");
    let saved: Vec<_> = crate::persistence::load_chat(id).into_iter().filter(|l| matches!(l, Line::User(_))).collect();
    assert_eq!(saved.len(), 1, "one line saved: {saved:?}");
}

#[gpui::test]
fn a_message_sent_with_return_goes_once(cx: &mut TestAppContext) {
    typed_send_goes_once(false, cx);
}

#[gpui::test]
fn a_message_sent_with_the_button_goes_once(cx: &mut TestAppContext) {
    typed_send_goes_once(true, cx);
}

fn heard(text: &str, is_final: bool) -> Transcript {
    Transcript { text: text.into(), is_final }
}

/// Live on, a recognizer listening (generation `gen`), no Claude session:
/// a sent utterance shows as its line and a "no claude session" note.
fn live(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> u64 {
    ws.update(cx, |ws, cx| {
        ws.chat.update(cx, |c, _| c.provider = crate::app::Provider::Claude);
        ws.live_on = true;
        ws.live_gen += 1;
        ws.live_gen
    })
}

#[gpui::test]
fn a_live_utterance_the_timer_sent_isnt_sent_again_by_the_recognizers_final(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("sent-once-live");
    let (ws, cx) = open(cx);
    let generation = live(&ws, cx);
    ws.update(cx, |ws, cx| {
        assert!(ws.live_heard(generation, heard("SYNC TEST what is a b-tree", false), cx), "a partial: keep listening");
        // The silence timer: what's in the composer goes.
        ws.commit_live_pending(cx);
    });
    cx.run_until_parked();
    assert_eq!(users(&ws, cx), ["SYNC TEST what is a b-tree"]);
    // The dropped recognizer's last words and final, after.
    ws.update(cx, |ws, cx| {
        assert!(!ws.live_heard(generation, heard("SYNC TEST what is a b-tree", true), cx), "its channel is done with");
    });
    cx.run_until_parked();
    assert_eq!(users(&ws, cx), ["SYNC TEST what is a b-tree"], "sent once");
}

#[gpui::test]
fn a_live_utterance_the_timer_sent_isnt_sent_again_by_a_final_error(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("sent-once-live-error");
    let (ws, cx) = open(cx);
    let generation = live(&ws, cx);
    ws.update(cx, |ws, cx| {
        ws.live_heard(generation, heard("SYNC TEST first words", false), cx);
        ws.commit_live_pending(cx);
        // The next utterance is under way in the composer when the old
        // recognizer's ending arrives: it isn't taken and sent.
        ws.set_agent_text("SYNC TEST next", cx);
        ws.live_heard(generation, heard("(recognition error: No speech detected)", true), cx);
    });
    cx.run_until_parked();
    assert_eq!(users(&ws, cx), ["SYNC TEST first words"]);
    assert_eq!(ws.read_with(cx, |ws, cx| ws.agent_text(cx)), "SYNC TEST next");
}

/// Without the timer: the recognizer's own final sends it, once.
#[gpui::test]
fn a_live_utterance_ended_by_the_recognizer_is_sent_once(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("sent-once-live-final");
    let (ws, cx) = open(cx);
    let generation = live(&ws, cx);
    ws.update(cx, |ws, cx| {
        ws.live_heard(generation, heard("SYNC TEST hello", false), cx);
        assert!(!ws.live_heard(generation, heard("SYNC TEST hello there", true), cx));
    });
    cx.run_until_parked();
    assert_eq!(users(&ws, cx), ["SYNC TEST hello there"]);
}

/// Push-to-talk: ended (here with no recognizer, at once), then a
/// second key-up: it goes once.
#[gpui::test]
fn push_to_talk_sends_once(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("sent-once-ptt");
    let _turn = crate::ai_ask::tests::turn();
    let (ws, cx) = open(cx);
    let _tx = queue_two(&ws, cx);
    crate::persistence::write_meta(crate::voice_commands::TARGET_KEY, "ai");
    ws.update_in(cx, |ws, window, cx| {
        ws.push_to_talk(window, cx);
        ws.ptt.text = "SYNC TEST spoken once".into();
        ws.push_to_talk_released("space", window, cx);
        ws.push_to_talk_released("space", window, cx);
    });
    cx.run_until_parked();
    assert_eq!(users(&ws, cx), ["SYNC TEST spoken once"]);
    assert_eq!(runs(&ws, cx), 1);
}
