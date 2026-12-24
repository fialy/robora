//! Streamed reply text that arrives faster than the window draws is taken
//! in one go: one change to the chat, one redraw, however many pieces
//! were waiting (agent-speed.md, phase 2, part 3).

use crate::agent_panel::{ClaudeEvent, Line};
use crate::app::Workspace;
use crate::chat::RunEvent;
use gpui::{Entity, TestAppContext, VisualTestContext};
use std::cell::Cell;
use std::rc::Rc;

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

/// How many times the chat says it changed, from now on.
fn count_changes(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> (Rc<Cell<u32>>, gpui::Subscription) {
    let n = Rc::new(Cell::new(0));
    let chat = ws.read_with(cx, |ws, _| ws.chat.clone());
    let m = n.clone();
    let sub = gpui::TestAppContext::update(cx, |cx| cx.observe(&chat, move |_, _| m.set(m.get() + 1)));
    (n, sub)
}

#[gpui::test]
fn two_hundred_pieces_waiting_are_one_change_and_one_redraw(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("stream-batch");
    let (ws, cx) = open(cx);
    ws.update(cx, |ws, cx| {
        ws.agent_open = true;
        cx.notify();
    });
    cx.run_until_parked();
    let (tx, rx) = async_channel::unbounded();
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, _| c.fake_runs.push_back(rx)));
    ws.update_in(cx, |ws, window, cx| {
        ws.set_agent_text("Write a long reply.", cx);
        ws.send_agent_message(window, cx);
    });
    cx.run_until_parked();
    let (changes, _sub) = count_changes(&ws, cx);
    let renders = crate::app::RENDERS.with(|r| r.get());
    for i in 0..200 {
        tx.send_blocking(RunEvent::Claude(ClaudeEvent::Delta(format!("w{i} ")))).unwrap();
    }
    cx.run_until_parked();
    assert_eq!(changes.get(), 1, "one change to the chat for 200 waiting pieces");
    assert_eq!(crate::app::RENDERS.with(|r| r.get()) - renders, 1, "and one redraw");
    // All of them, in order.
    let want: String = (0..200).map(|i| format!("w{i} ")).collect();
    let log = ws.read_with(cx, |ws, cx| ws.chat.read(cx).agent_log.clone());
    assert_eq!(format!("{:?}", log.last()), format!("{:?}", Some(&Line::Assistant(want.clone()))));
    // A tool line, more text and the end, waiting together: in order, and
    // the reply is finished.
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::ToolUse("mcp__learning-skills-app__search".into()))).unwrap();
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::MessageStart)).unwrap();
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::Delta("after".into()))).unwrap();
    tx.send_blocking(RunEvent::Done).unwrap();
    cx.run_until_parked();
    let log = ws.read_with(cx, |ws, cx| ws.chat.read(cx).agent_log.clone());
    let n = log.len();
    let want = [Line::Assistant(want), Line::System("→ search".into()), Line::Assistant("after".into())];
    assert_eq!(format!("{:?}", &log[n - 3..]), format!("{:?}", &want[..]));
    assert!(!ws.read_with(cx, |ws, cx| ws.chat.read(cx).agent_streaming), "finished");
}

/// Live's replies the same: 200 pieces waiting, one change and one redraw.
#[gpui::test]
fn live_takes_the_waiting_pieces_in_one_go(cx: &mut TestAppContext) {
    use crate::live::LiveEvent;
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("stream-batch-live");
    let (ws, cx) = open(cx);
    ws.update(cx, |ws, cx| {
        ws.agent_open = true;
        cx.notify();
    });
    cx.run_until_parked();
    let (tx, rx) = async_channel::unbounded();
    ws.update(cx, |ws, cx| ws.spawn_live_claude_pump(rx, cx));
    cx.run_until_parked();
    let (changes, _sub) = count_changes(&ws, cx);
    let renders = crate::app::RENDERS.with(|r| r.get());
    for i in 0..200 {
        tx.send_blocking(LiveEvent::AssistantText(format!("w{i} "))).unwrap();
    }
    cx.executor().advance_clock(crate::app::Workspace::LIVE_POLL);
    cx.run_until_parked();
    assert_eq!(changes.get(), 1, "one change to the chat for 200 waiting pieces");
    assert_eq!(crate::app::RENDERS.with(|r| r.get()) - renders, 1, "and one redraw");
    let want: String = (0..200).map(|i| format!("w{i} ")).collect();
    let log = ws.read_with(cx, |ws, cx| ws.chat.read(cx).agent_log.clone());
    assert_eq!(format!("{:?}", log.last()), format!("{:?}", Some(&Line::Assistant(want))));
}
