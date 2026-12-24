//! Live's pause in the window: the watchdog's ticks (`live_tick`) with
//! the mic's level, the words as they're heard (`live_heard`), and Return.
//! Tests have no recognizer, so an ended utterance is sent at once (with
//! one, its final sends it: `end_live_utterance`).

use crate::agent_panel::Line;
use crate::app::Workspace;
use crate::live_pause::Pause;
use gpui::{Entity, TestAppContext, VisualTestContext};
use learning_skills_speech::Transcript;
use std::time::{Duration, Instant};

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

/// Live on with `pause`, a recognizer's generation current.
fn live(ws: &Entity<Workspace>, pause: Pause, cx: &mut VisualTestContext) -> u64 {
    ws.update(cx, |ws, cx| {
        ws.chat.update(cx, |c, _| c.provider = crate::app::Provider::Claude);
        ws.live_on = true;
        ws.live_pause = pause;
        ws.live_gen += 1;
        ws.live_gen
    })
}

/// Ticks every 100 ms from `from` to `to` seconds after `t0` at `level`;
/// `words` heard at the times given (seconds).
fn ticks(ws: &Entity<Workspace>, generation: u64, t0: Instant, from: f32, to: f32, level: Option<f32>, words: &[(f32, &str)], cx: &mut VisualTestContext) {
    let n = ((to - from) * 10.0).round() as usize;
    for i in 0..n {
        let at = from + i as f32 / 10.0;
        ws.update(cx, |ws, cx| {
            if let Some((_, w)) = words.iter().find(|(a, _)| (a - at).abs() < 0.05) {
                ws.live_heard(generation, Transcript { text: (*w).into(), is_final: false }, cx);
            }
            ws.live_tick(t0 + Duration::from_secs_f32(at), level, cx);
        });
    }
    cx.run_until_parked();
}

#[gpui::test]
fn talking_with_the_words_far_apart_isnt_sent(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("pause-talking");
    let (ws, cx) = open(cx);
    let g = live(&ws, Pause::Secs2, cx);
    let t0 = Instant::now();
    let words = [(1.5, "SYNC TEST so"), (3.0, "SYNC TEST so I"), (4.5, "SYNC TEST so I was"), (6.0, "SYNC TEST so I was thinking"), (7.5, "SYNC TEST so I was thinking about")];
    ticks(&ws, g, t0, 0.0, 9.0, Some(-20.0), &words, cx);
    assert!(users(&ws, cx).is_empty(), "{:?}", users(&ws, cx));
}

#[gpui::test]
fn quiet_for_the_pause_sends_it_once(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("pause-quiet");
    let (ws, cx) = open(cx);
    let g = live(&ws, Pause::Secs2, cx);
    let t0 = Instant::now();
    ticks(&ws, g, t0, 0.0, 3.0, Some(-20.0), &[(2.5, "SYNC TEST add a line")], cx);
    ticks(&ws, g, t0, 3.0, 4.8, Some(-60.0), &[], cx);
    assert!(users(&ws, cx).is_empty(), "not yet: 1.8 s of quiet");
    ticks(&ws, g, t0, 4.8, 5.2, Some(-60.0), &[], cx);
    assert_eq!(users(&ws, cx), ["SYNC TEST add a line"], "sent");
    // Still quiet, before the next recognizer starts: it isn't ended
    // again (which would retire whatever listens next).
    let after = ws.update(cx, |ws, _| {
        ws.live_on = true;
        ws.live_gen
    });
    ticks(&ws, after, t0, 5.2, 10.0, Some(-60.0), &[], cx);
    assert_eq!(ws.read_with(cx, |ws, _| ws.live_gen), after, "not ended again");
    assert_eq!(users(&ws, cx), ["SYNC TEST add a line"], "sent once");
}

#[gpui::test]
fn only_on_send_waits_through_any_pause_and_return_sends(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("pause-only-send");
    let (ws, cx) = open(cx);
    let g = live(&ws, Pause::OnlyOnSend, cx);
    let t0 = Instant::now();
    ticks(&ws, g, t0, 0.0, 3.0, Some(-20.0), &[(2.5, "SYNC TEST add a line")], cx);
    ticks(&ws, g, t0, 3.0, 30.0, Some(-60.0), &[], cx);
    assert!(users(&ws, cx).is_empty());
    // Return in the composer: it goes, the Live way (no turn of its own).
    ws.update_in(cx, |ws, window, cx| ws.send_agent_message(window, cx));
    cx.run_until_parked();
    assert_eq!(users(&ws, cx), ["SYNC TEST add a line"]);
    assert!(ws.read_with(cx, |ws, cx| ws.chat.read(cx).prompts.is_empty()), "not a normal turn");
}

#[gpui::test]
fn a_spoken_send_then_quiet_sends_without_the_word(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("pause-spoken-send");
    let (ws, cx) = open(cx);
    let g = live(&ws, Pause::OnlyOnSend, cx);
    let t0 = Instant::now();
    ticks(&ws, g, t0, 0.0, 3.0, Some(-20.0), &[(2.9, "SYNC TEST add a line send")], cx);
    ticks(&ws, g, t0, 3.0, 4.0, Some(-60.0), &[], cx);
    assert_eq!(users(&ws, cx), ["SYNC TEST add a line"]);
}
