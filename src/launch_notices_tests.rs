//! The first window's launch lines each wait their turn: none replaces
//! another unseen (reviewer-2, join step 3). A made-up library in a test
//! folder.

use crate::app::Workspace;
use gpui::{Entity, TestAppContext, VisualTestContext};
use std::time::Duration;

const LOCK_WORDS: &str = "SYNC TEST: the lock rule cut 2 AI chats";

fn notice(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<String> {
    ws.read_with(cx, |ws, cx| ws.editor.read(cx).notice_text())
}

/// The lock rule's line, the chat that couldn't be closed, and the AI's
/// Undo list that couldn't be read, all at one launch: each is shown, in
/// that order, and the lock rule's isn't lost to the others.
#[gpui::test]
fn three_launch_lines_at_one_launch_are_each_shown_in_turn(cx: &mut TestAppContext) {
    let _dir = crate::persistence::held_test_dir("launch-notices");
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(Workspace::new_in);
    cx.run_until_parked();
    crate::persistence::write_meta(crate::ai_lock::READ_RULE_NOTICE_KEY, LOCK_WORDS);
    crate::persistence::cut_not_closed_for_tests();
    crate::ai_journal::load_notice_for_tests(crate::ai_undo_file::UNREADABLE);
    ws.update(cx, |ws, cx| ws.launch_notices(cx));
    cx.run_until_parked();
    let mut seen: Vec<String> = Vec::new();
    for _ in 0..20 {
        if let Some(n) = notice(&ws, cx)
            && seen.last() != Some(&n)
        {
            seen.push(n);
        }
        cx.executor().advance_clock(Duration::from_secs(2));
        cx.run_until_parked();
    }
    assert_eq!(seen, [LOCK_WORDS, crate::persistence::CUT_NOT_CLOSED, crate::ai_undo_file::UNREADABLE]);
    assert_eq!(notice(&ws, cx), None, "and then nothing");
}
