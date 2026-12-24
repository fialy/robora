//! A turn is done at Claude Code's `result` line: Send comes back then,
//! not 0.5-0.75 s later when the process has exited (agent-speed.md,
//! phase 2, part 5). What the run still says after it is shown.

use super::{ChildHandle, RunEvent, TurnEvent};
use crate::agent_panel::{ClaudeEvent, Line};
use crate::app::Workspace;
use gpui::{Entity, TestAppContext, VisualTestContext};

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

fn result(text: &str, is_error: bool) -> RunEvent {
    RunEvent::Claude(ClaudeEvent::Result { text: text.into(), is_error, session: Some("s1".into()), resume_failed: false })
}

fn dones(rx: &async_channel::Receiver<TurnEvent>) -> usize {
    std::iter::from_fn(|| rx.try_recv().ok()).filter(|e| matches!(e, TurnEvent::Done)).count()
}

#[gpui::test]
fn send_comes_back_at_the_result_line_and_a_late_error_still_shows(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("done-at-result");
    let (ws, cx) = open(cx);
    let (tx, rx) = async_channel::unbounded();
    let events = ws.update(cx, |ws, cx| {
        ws.chat.update(cx, |c, _| {
            c.fake_runs.push_back(rx);
            c.subscribe()
        })
    });
    ws.update_in(cx, |ws, window, cx| {
        ws.set_agent_text("Hello", cx);
        ws.send_agent_message(window, cx);
    });
    cx.run_until_parked();
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::Delta("Hi there.".into()))).unwrap();
    tx.send_blocking(result("Hi there.", false)).unwrap();
    cx.run_until_parked();
    // The process hasn't exited (no Done from the run yet): the turn is over.
    let busy = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| ws.chat.read(cx).busy());
    assert!(!busy(&ws, cx), "Send is back at the result line");
    assert_eq!(dones(&events), 1, "the turn is done for listeners too (the phone)");
    // Something it says on the way out is still shown; the turn isn't done twice.
    tx.send_blocking(RunEvent::Err("claude: a late error".into())).unwrap();
    tx.send_blocking(RunEvent::Done).unwrap();
    cx.run_until_parked();
    let log = ws.read_with(cx, |ws, cx| ws.chat.read(cx).agent_log.clone());
    assert!(matches!(log.last(), Some(Line::Error(e)) if e == "claude: a late error"), "{log:?}");
    assert!(!busy(&ws, cx));
    assert_eq!(dones(&events), 0, "done once");
}

/// An error result ends the turn too, and is shown.
#[gpui::test]
fn an_error_result_ends_the_turn_at_once(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("done-at-error-result");
    let (ws, cx) = open(cx);
    let (tx, rx) = async_channel::unbounded();
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, _| c.fake_runs.push_back(rx)));
    ws.update_in(cx, |ws, window, cx| {
        ws.set_agent_text("Hello", cx);
        ws.send_agent_message(window, cx);
    });
    cx.run_until_parked();
    tx.send_blocking(result("over the limit", true)).unwrap();
    cx.run_until_parked();
    assert!(!ws.read_with(cx, |ws, cx| ws.chat.read(cx).busy()));
    let log = ws.read_with(cx, |ws, cx| ws.chat.read(cx).agent_log.clone());
    assert!(matches!(log.last(), Some(Line::Error(e)) if e == "over the limit"), "{log:?}");
}

/// The run that ended at its result exits a little later: by then the
/// next turn's `claude` may be running, and ⌘. must still reach it.
#[test]
fn an_earlier_run_exiting_late_doesnt_hide_the_next_one_from_stop() {
    let handle = ChildHandle::default();
    let mut next = handle.start(std::process::Command::new("/bin/sleep").arg("5")).unwrap().unwrap();
    // The earlier run's process (another pid) has exited now.
    handle.clear(next.id() + 1);
    handle.kill();
    let status = next.wait().unwrap();
    assert!(!status.success(), "the running one was stopped: {status:?}");
}

