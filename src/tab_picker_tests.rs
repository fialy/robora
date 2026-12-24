//! ␣␣: a card over the open tabs (vim-leader-keys.md, later rows). It
//! lists them in the tab bar's order, the tab before this one picked, so
//! ␣␣ Return flips between two tabs.

use crate::app::Workspace;
use crate::leader_keys_tests::open;
use gpui::{Entity, TestAppContext, VisualTestContext};
use learning_skills_core::DocId;

/// Notes B and C, each opened in a tab of its own after A's, C last.
fn three_tabs(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> (DocId, DocId) {
    let (b, c) = ws.update_in(cx, |ws, window, cx| {
        let (b, c) = ws.shared.update(cx, |sh, _| {
            let b = sh.library.create_note("SYNC TEST Bravo", None).unwrap();
            let c = sh.library.create_note("SYNC TEST Charlie", None).unwrap();
            crate::persistence::save_changes(&mut sh.library);
            (b, c)
        });
        ws.open_in_new_tab(b, false, window, cx);
        ws.open_in_new_tab(c, false, window, cx);
        ws.refocus_editor(window, cx);
        (b, c)
    });
    cx.run_until_parked();
    (b, c)
}

fn listed(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<(Vec<DocId>, Option<DocId>)> {
    ws.read_with(cx, crate::tab_picker::listed)
}

fn shown(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<DocId> {
    ws.read_with(cx, |ws, _| ws.current)
}

#[gpui::test]
fn space_space_lists_the_tabs_the_one_before_picked(cx: &mut TestAppContext) {
    let (_dir, ws, a, cx) = open(cx, "tab-picker-list");
    let (b, c) = three_tabs(&ws, cx);
    cx.simulate_keystrokes("space space");
    cx.run_until_parked();
    assert_eq!(listed(&ws, cx), Some((vec![a, b, c], Some(b))), "in the bar's order, the tab before picked");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(shown(&ws, cx), Some(b));
    assert_eq!(listed(&ws, cx), None, "closed");
    // And back.
    ws.update_in(cx, |ws, window, cx| ws.refocus_editor(window, cx));
    cx.simulate_keystrokes("space space enter");
    cx.run_until_parked();
    assert_eq!(shown(&ws, cx), Some(c), "␣␣ Return flips between two tabs");
}

#[gpui::test]
fn typing_filters_the_tabs_and_escape_keeps_the_tab(cx: &mut TestAppContext) {
    let (_dir, ws, _a, cx) = open(cx, "tab-picker-filter");
    let (b, c) = three_tabs(&ws, cx);
    cx.simulate_keystrokes("space space");
    cx.run_until_parked();
    cx.simulate_input("brav");
    cx.run_until_parked();
    assert_eq!(listed(&ws, cx), Some((vec![b], Some(b))), "the matching tab, picked");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!(listed(&ws, cx), None);
    assert_eq!(shown(&ws, cx), Some(c), "Escape keeps the tab");
}

/// The tab before was closed since: the next tab is picked instead.
#[gpui::test]
fn a_closed_previous_tab_falls_back_to_the_next(cx: &mut TestAppContext) {
    let (_dir, ws, a, cx) = open(cx, "tab-picker-closed");
    let (b, c) = three_tabs(&ws, cx);
    ws.update_in(cx, |ws, window, cx| {
        let i = ws.tabs.index_of(b).unwrap();
        ws.close_tab(i, window, cx);
        ws.refocus_editor(window, cx);
    });
    cx.run_until_parked();
    assert_eq!(shown(&ws, cx), Some(c));
    cx.simulate_keystrokes("space space");
    cx.run_until_parked();
    assert_eq!(listed(&ws, cx), Some((vec![a, c], Some(a))), "after the last, round to the first");
}

#[gpui::test]
fn with_one_tab_it_says_so(cx: &mut TestAppContext) {
    let (_dir, ws, _a, cx) = open(cx, "tab-picker-one");
    cx.simulate_keystrokes("space space");
    cx.run_until_parked();
    assert_eq!(listed(&ws, cx), None, "no card");
    assert_eq!(ws.read_with(cx, |ws, cx| ws.editor.read(cx).notice.clone()).as_deref(), Some("Only one tab is open"));
}

/// q (keys-page-and-q.md): typed while typing; after jk, it closes the
/// card from the list and keeps the tab, as Escape does.
#[gpui::test]
fn q_is_typed_while_typing_and_closes_from_the_list(cx: &mut TestAppContext) {
    let (_dir, ws, _a, cx) = open(cx, "tab-picker-q");
    let (_b, c) = three_tabs(&ws, cx);
    cx.simulate_keystrokes("space space");
    cx.run_until_parked();
    cx.simulate_input("q");
    cx.run_until_parked();
    assert!(listed(&ws, cx).is_some(), "q is typed: the card stays");
    cx.simulate_keystrokes("backspace j k");
    cx.run_until_parked();
    assert!(listed(&ws, cx).is_some(), "jk: the list has the keys");
    cx.simulate_keystrokes("q");
    cx.run_until_parked();
    assert_eq!(listed(&ws, cx), None, "q closes from the list");
    assert_eq!(shown(&ws, cx), Some(c), "and keeps the tab");
}
