//! The tab bar takes the keys (QUEUE, keyboard focus): ⌘⌥T, Ctrl+W k or
//! ␣ft; a ring on a tab; ← → h l move it without switching, Return
//! switches, ⇧F10 the tab's menu, x closes it, Escape back to the note.

use crate::app::{PanelKeys, Workspace};
use crate::leader_keys_tests::open;
use gpui::{Entity, TestAppContext, VisualTestContext};
use learning_skills_core::DocId;

/// Tabs A, B, C (C open), the note in Vim's Normal mode.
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

/// The place with the keys and its ringed tab.
fn ring(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<(PanelKeys, Option<DocId>)> {
    cx.update(|window, cx| ws.read(cx).panel_with_keys(window).map(|p| (p, ws.read(cx).panel_row(p))))
}

fn tabs(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<DocId> {
    ws.read_with(cx, |ws, _| ws.tabs.tabs().iter().map(|t| t.id).collect())
}

fn current(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<DocId> {
    ws.read_with(cx, |ws, _| ws.current)
}

fn editor_has_keys(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> bool {
    cx.update(|window, cx| ws.read(cx).editor.read(cx).focus.is_focused(window))
}

#[gpui::test]
fn cmd_alt_t_rings_the_open_tab_and_the_arrows_move_it_without_switching(cx: &mut TestAppContext) {
    let (_dir, ws, a, cx) = open(cx, "tab-focus-ring");
    let (b, c) = three_tabs(&ws, cx);
    cx.simulate_keystrokes("cmd-alt-t");
    cx.run_until_parked();
    assert_eq!(ring(&ws, cx), Some((PanelKeys::Tabs, Some(c))), "on the open tab");
    assert!(cx.debug_bounds("tab-key-ring").is_some(), "the ring is drawn");
    cx.simulate_keystrokes("left");
    assert_eq!(ring(&ws, cx), Some((PanelKeys::Tabs, Some(b))));
    cx.simulate_keystrokes("h h");
    assert_eq!(ring(&ws, cx), Some((PanelKeys::Tabs, Some(a))), "it stops at the first");
    cx.simulate_keystrokes("l right right");
    assert_eq!(ring(&ws, cx), Some((PanelKeys::Tabs, Some(c))), "and at the last");
    assert_eq!(current(&ws, cx), Some(c), "moving doesn't switch");
    cx.simulate_keystrokes("h enter");
    cx.run_until_parked();
    assert_eq!(current(&ws, cx), Some(b), "Return switches");
    assert_eq!(ring(&ws, cx), None);
    assert!(editor_has_keys(&ws, cx), "and the note has the keys");
}

#[gpui::test]
fn in_the_bar_j_and_k_never_reach_vim_and_escape_gives_the_keys_back(cx: &mut TestAppContext) {
    let (_dir, ws, _a, cx) = open(cx, "tab-focus-escape");
    three_tabs(&ws, cx);
    ws.update_in(cx, |ws, window, cx| ws.switch_tab(0, window, cx));
    cx.run_until_parked();
    let caret = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| ws.editor.read(cx).core.sel.map(|s| s.caret));
    let before = caret(&ws, cx);
    cx.simulate_keystrokes("cmd-alt-t j k j");
    assert_eq!(caret(&ws, cx), before, "the note's caret didn't move");
    let first = ws.read_with(cx, |ws, _| ws.tabs.tabs()[0].id);
    assert_eq!(ring(&ws, cx), Some((PanelKeys::Tabs, Some(first))), "the bar still has the keys, the ring where it was");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!(ring(&ws, cx), None);
    assert!(cx.debug_bounds("tab-key-ring").is_none(), "no ring");
    assert!(editor_has_keys(&ws, cx));
}

#[gpui::test]
fn shift_f10_opens_the_ringed_tabs_menu(cx: &mut TestAppContext) {
    let (_dir, ws, _a, cx) = open(cx, "tab-focus-menu");
    three_tabs(&ws, cx);
    cx.simulate_keystrokes("cmd-alt-t h shift-f10");
    cx.run_until_parked();
    assert!(cx.debug_bounds("tab-menu-quiz").is_some(), "the tab's own menu");
}

#[gpui::test]
fn x_closes_the_ringed_tab_and_cmd_shift_t_brings_it_back_in_its_place(cx: &mut TestAppContext) {
    let (_dir, ws, a, cx) = open(cx, "tab-focus-close");
    let (b, c) = three_tabs(&ws, cx);
    cx.simulate_keystrokes("cmd-alt-t h x");
    cx.run_until_parked();
    assert_eq!(tabs(&ws, cx), vec![a, c], "B closed");
    assert_eq!(ring(&ws, cx), Some((PanelKeys::Tabs, Some(c))), "the ring on its neighbour");
    cx.simulate_keystrokes("cmd-shift-t");
    cx.run_until_parked();
    assert_eq!(tabs(&ws, cx), vec![a, b, c], "back in its place");
}

#[gpui::test]
fn ctrl_w_k_and_space_f_t_go_to_the_bar_and_ctrl_w_w_passes_it(cx: &mut TestAppContext) {
    let (_dir, ws, _a, cx) = open(cx, "tab-focus-ctrl-w");
    let (_b, c) = three_tabs(&ws, cx);
    ws.update(cx, |ws, cx| {
        ws.sidebar_open = true;
        ws.subtree_open = true;
        cx.notify();
    });
    cx.simulate_keystrokes("ctrl-w k");
    assert_eq!(ring(&ws, cx), Some((PanelKeys::Tabs, Some(c))), "Ctrl+W k: up to the bar");
    cx.simulate_keystrokes("ctrl-w j");
    assert!(editor_has_keys(&ws, cx), "Ctrl+W j: down to the note");
    cx.simulate_keystrokes("space f t");
    cx.run_until_parked();
    assert_eq!(ring(&ws, cx).map(|r| r.0), Some(PanelKeys::Tabs), "␣ft");
    cx.simulate_keystrokes("escape");
    // w goes round: sidebar, tabs, note, right panel.
    cx.simulate_keystrokes("ctrl-w h");
    assert_eq!(ring(&ws, cx).map(|r| r.0), Some(PanelKeys::Sidebar));
    cx.simulate_keystrokes("ctrl-w w");
    assert_eq!(ring(&ws, cx).map(|r| r.0), Some(PanelKeys::Tabs), "after the sidebar, the tabs");
    cx.simulate_keystrokes("ctrl-w w");
    assert!(editor_has_keys(&ws, cx), "then the note");
}

/// x is bound for every panel with the keys, but only the tab bar closes
/// anything: in the sidebar and the right panel it does nothing at all.
#[gpui::test]
fn x_in_the_sidebar_or_the_right_panel_does_nothing(cx: &mut TestAppContext) {
    let (_dir, ws, a, cx) = open(cx, "tab-focus-x-elsewhere");
    let b = ws.update(cx, |ws, cx| {
        ws.sidebar_open = true;
        ws.subtree_open = true;
        ws.shared.update(cx, |sh, _| {
            let b = sh.library.create_note("SYNC TEST Bravo", Some(a)).unwrap();
            crate::persistence::save_changes(&mut sh.library);
            b
        })
    });
    three_tabs(&ws, cx);
    ws.update_in(cx, |ws, window, cx| ws.switch_tab(0, window, cx));
    cx.run_until_parked();
    let state = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| {
        ws.read_with(cx, |ws, cx| {
            let lib = ws.lib(cx);
            (lib.len(), lib.parent(b), lib.contains(b), ws.current, ws.tabs.tabs().iter().map(|t| t.id).collect::<Vec<_>>())
        })
    };
    let before = state(&ws, cx);
    for (keys, place) in [("cmd-alt-l", PanelKeys::Sidebar), ("cmd-alt-r", PanelKeys::Subtree)] {
        cx.simulate_keystrokes(keys);
        cx.simulate_keystrokes("j x");
        cx.run_until_parked();
        assert_eq!(state(&ws, cx), before, "{place:?}: nothing deleted, moved or closed");
        assert_eq!(ring(&ws, cx).map(|r| r.0), Some(place), "{place:?} keeps the keys");
        cx.simulate_keystrokes("escape");
    }
}

/// Space on the tab bar does nothing (panel-space-fold.md); and in the
/// note's Vim Normal mode Space still starts the leader (␣ft).
#[gpui::test]
fn space_on_the_bar_does_nothing_and_the_leader_still_works(cx: &mut TestAppContext) {
    let (_dir, ws, a, cx) = open(cx, "tab-focus-space");
    let (b, c) = three_tabs(&ws, cx);
    cx.simulate_keystrokes("cmd-alt-t");
    cx.run_until_parked();
    cx.simulate_keystrokes("left space");
    assert_eq!(ring(&ws, cx), Some((PanelKeys::Tabs, Some(b))), "the ring stays");
    assert_eq!(tabs(&ws, cx), vec![a, b, c]);
    assert_eq!(current(&ws, cx), Some(c), "nothing switches");
    cx.simulate_keystrokes("escape");
    assert!(editor_has_keys(&ws, cx));
    cx.simulate_keystrokes("space f t");
    cx.run_until_parked();
    assert_eq!(ring(&ws, cx).map(|r| r.0), Some(PanelKeys::Tabs), "\u{2423}ft still runs");
}
