//! Deleting a note: from the open note's ⋯ menu and the sidebar, and which
//! note shows afterwards.

use super::Workspace;
use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, px, size};
use learning_skills_core::{Block, BlockId, BlockKind, DocId};
use std::collections::HashMap;

fn open(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        super::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(|window, cx| Workspace::new_in(window, cx));
    cx.simulate_resize(size(px(1100.), px(800.)));
    cx.run_until_parked();
    (ws, cx)
}

type Notes = HashMap<&'static str, DocId>;

/// Only these notes: First; A › B › C › E; D. By their titles.
fn notes(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Notes {
    let made = ws.update(cx, |ws, cx| {
        ws.shared.update(cx, |sh, cx| {
            let old = sh.library.roots().to_vec();
            let mut n = Notes::new();
            for (title, under) in [("First", None), ("A", None), ("B", Some("A")), ("C", Some("B")), ("E", Some("C")), ("D", None)] {
                let parent = under.map(|p| n[p]);
                let id = sh.library.create_note(title, parent).unwrap();
                sh.library.get_mut(id).unwrap().blocks = vec![Block::new(BlockId(500), BlockKind::Text)];
                n.insert(title, id);
            }
            old.into_iter().for_each(|id| sh.library.remove(id));
            crate::persistence::save_changes(&mut sh.library);
            cx.notify();
            n
        })
    });
    cx.run_until_parked();
    made
}

fn go(ws: &Entity<Workspace>, cx: &mut VisualTestContext, id: DocId) {
    ws.update_in(cx, |ws, window, cx| ws.open(id, window, cx));
    cx.run_until_parked();
}

/// Deleted, the question answered with Delete: from the sidebar row's menu
/// (it's this same call).
fn delete(ws: &Entity<Workspace>, cx: &mut VisualTestContext, id: DocId) {
    ws.update_in(cx, |ws, window, cx| ws.delete_doc(id, window, cx));
    cx.simulate_prompt_answer("Delete");
    cx.run_until_parked();
}

fn shown(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<DocId> {
    let (current, title) = ws.read_with(cx, |ws, cx| (ws.current, ws.editor.read(cx).core.doc.title.text.clone()));
    let named = ws.read_with(cx, |ws, cx| current.and_then(|id| ws.lib(cx).get(id)).map(|d| d.title.text.clone()));
    assert_eq!(named.unwrap_or_default(), title, "the editor shows the current note");
    current
}

fn has(ws: &Entity<Workspace>, cx: &mut VisualTestContext, id: DocId) -> bool {
    ws.read_with(cx, |ws, cx| ws.lib(cx).contains(id))
}

fn click(cx: &mut VisualTestContext, what: &'static str) {
    let b = cx.debug_bounds(what).unwrap_or_else(|| panic!("{what} is drawn"));
    cx.simulate_mouse_move(b.center(), None, Modifiers::none());
    cx.simulate_click(b.center(), Modifiers::none());
    cx.run_until_parked();
}

fn uid(id: DocId) -> String {
    let conn = crate::persistence::open().unwrap();
    conn.query_row("SELECT uid FROM cards WHERE id = ?1", [id.0 as i64], |r| r.get(0)).unwrap()
}

/// Deletes of the note `uid` waiting to sync.
fn deletes(uid: &str) -> i64 {
    let conn = crate::persistence::open().unwrap();
    conn.query_row("SELECT count(*) FROM pending_changes WHERE uid = ?1 AND kind = 'deleted'", [uid], |r| r.get(0)).unwrap()
}

/// ⋯ › Delete asks as the sidebar does. Cancel keeps everything; Delete
/// removes the note and those under it, here and for sync.
#[gpui::test]
fn the_open_notes_menu_deletes_it_after_asking(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("delete-menu");
    let (ws, cx) = open(cx);
    let n = notes(&ws, cx);
    go(&ws, cx, n["B"]);
    let uids = [uid(n["B"]), uid(n["C"])];
    click(cx, "ed-opts");
    let (delete, above) = (cx.debug_bounds("opt-delete").expect("Delete is there"), cx.debug_bounds("opt-quiz").unwrap());
    assert!(delete.top() > above.bottom(), "at the bottom");
    click(cx, "opt-delete");
    assert!(cx.debug_bounds("opt-delete").is_none(), "the menu closed");
    let (question, detail) = cx.pending_prompt().expect("it asks");
    assert_eq!(question, "Delete \u{201C}B\u{201D} and the 2 notes under it?");
    // Deleted Notes is on unless turned off: it says where to get it back.
    assert!(detail.starts_with("You can restore it from Deleted Notes for 30 days."), "{detail}");
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert!(has(&ws, cx, n["B"]) && has(&ws, cx, n["C"]), "Cancel keeps them");
    assert_eq!(shown(&ws, cx), Some(n["B"]));
    assert_eq!(uids.each_ref().map(|u| deletes(u)), [0, 0]);

    click(cx, "ed-opts");
    click(cx, "opt-delete");
    cx.simulate_prompt_answer("Delete");
    cx.run_until_parked();
    assert!(!has(&ws, cx, n["B"]) && !has(&ws, cx, n["C"]) && has(&ws, cx, n["A"]));
    assert_eq!(uids.each_ref().map(|u| deletes(u)), [1, 1], "both to sync");
    assert_eq!(shown(&ws, cx), Some(n["A"]), "its parent opens");
}

/// The last note of all: nothing is left, nothing breaks, and the menu has
/// no Delete.
#[gpui::test]
fn the_last_note_of_all(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("delete-last");
    let (ws, cx) = open(cx);
    let n = notes(&ws, cx);
    for t in ["A", "D", "First"] {
        go(&ws, cx, n[t]);
        delete(&ws, cx, n[t]);
    }
    assert_eq!(shown(&ws, cx), None);
    if cx.debug_bounds("ed-opts").is_some() {
        click(cx, "ed-opts");
        assert!(cx.debug_bounds("opt-delete").is_none());
    }
    ws.update(cx, |ws, cx| ws.flush_current(cx));
    assert!(ws.read_with(cx, |ws, cx| ws.lib(cx).roots().is_empty()));
}

/// In the only tab: the parent; without one, the last note of the tab's
/// history that's still there; else the first note. Back works from there,
/// and leads to no deleted note.
#[gpui::test]
fn what_opens_in_the_only_tab(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("delete-next");
    let (ws, cx) = open(cx);
    let n = notes(&ws, cx);
    let history = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| {
        ws.read_with(cx, |ws, _| (ws.nav_history.clone(), ws.nav_cursor))
    };
    // The parent, though another note was open before it.
    go(&ws, cx, n["D"]);
    go(&ws, cx, n["C"]);
    delete(&ws, cx, n["C"]);
    assert_eq!(shown(&ws, cx), Some(n["B"]));
    let (h, at) = history(&ws, cx);
    assert_eq!(h[at], n["B"]);
    assert!(!h.contains(&n["C"]));
    ws.update_in(cx, |ws, window, cx| ws.nav_back(window, cx));
    cx.run_until_parked();
    assert_eq!(shown(&ws, cx), Some(n["D"]), "back, to where he was before it");

    // No parent: the last one in the history. A is above B, which is open:
    // both go, and D was before them.
    go(&ws, cx, n["B"]);
    delete(&ws, cx, n["A"]);
    assert_eq!(shown(&ws, cx), Some(n["D"]), "deleted from the sidebar, a note under it open");
    assert_eq!(ws.read_with(cx, |ws, _| ws.sidebar_highlight), Some(n["D"]), "and it's the one lit there");
    let (h, at) = history(&ws, cx);
    assert_eq!((h[at], at), (n["D"], h.len() - 1));
    assert!(ws.read_with(cx, |ws, cx| h.iter().all(|&id| ws.lib(cx).contains(id))), "{h:?}");

    // Neither: the first.
    ws.update(cx, |ws, _| (ws.nav_history, ws.nav_cursor) = (vec![n["D"]], 0));
    delete(&ws, cx, n["D"]);
    assert_eq!(shown(&ws, cx), Some(n["First"]));
}

/// With other tabs, the one beside it, as before; its own history comes
/// along. A tab whose note went too isn't gone to.
#[gpui::test]
fn with_other_tabs_the_one_beside_it(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("delete-tabs");
    let (ws, cx) = open(cx);
    let n = notes(&ws, cx);
    go(&ws, cx, n["B"]);
    ws.update_in(cx, |ws, window, cx| {
        ws.open_in_new_tab(n["C"], true, window, cx);
        ws.open_in_new_tab(n["D"], true, window, cx);
    });
    cx.run_until_parked();
    delete(&ws, cx, n["B"]);
    assert_eq!(shown(&ws, cx), Some(n["D"]), "not B's parent, nor C, gone with B");
    assert_eq!(ws.read_with(cx, |ws, _| (ws.tabs.len(), ws.nav_history.clone())), (1, vec![n["D"]]));
}

/// The same choice in a pane that isn't focused and in another window;
/// neither keeps the note, and what's typed there after goes elsewhere.
#[gpui::test]
fn panes_and_windows_showing_a_note_under_it_move_too(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("delete-panes");
    let mut second = cx.clone();
    let (a, acx) = open(cx);
    let (b, bcx) = second.add_window_view(|window, cx| Workspace::new_in(window, cx));
    let n = notes(&a, acx);
    bcx.run_until_parked();
    // A: C parked on the left, D focused on the right. B: E.
    go(&a, acx, n["C"]);
    a.update_in(acx, |ws, window, cx| ws.open_to_the_right(n["D"], window, cx));
    go(&b, bcx, n["E"]);
    acx.run_until_parked();
    delete(&a, acx, n["B"]);
    bcx.run_until_parked();
    assert_eq!(shown(&a, acx), Some(n["D"]), "the pane he's in stays");
    let (parked, title, history) = a.read_with(acx, |ws, cx| {
        let p = &ws.panes.parked[&0];
        (p.current, p.editor.read(cx).core.doc.title.text.clone(), p.nav_history.clone())
    });
    assert_eq!((parked, title.as_str()), (Some(n["A"]), "A"), "the other pane: the nearest note above");
    assert!(!history.contains(&n["C"]) && history.last() == Some(&n["A"]), "{history:?}");
    assert_eq!(shown(&b, bcx), Some(n["A"]), "and the other window");
    b.update(bcx, |ws, cx| {
        ws.editor.update(cx, |ed, cx| {
            let block = ed.core.doc.blocks[0].id;
            ed.core.set_sel(learning_skills_core::Sel::caret(learning_skills_core::Pos { block, offset: 0 }));
            ed.core.insert("typed after");
            cx.notify();
        });
        ws.flush_current(cx);
    });
    bcx.run_until_parked();
    let back = crate::persistence::open_library().unwrap();
    assert!(!back.contains(n["E"]) && !back.contains(n["B"]), "it doesn't come back");
    assert_eq!(back.get(n["A"]).unwrap().blocks[0].text.text, "typed after");
}

/// The note deleted is open twice in one window: both panes leave it.
#[gpui::test]
fn a_note_open_in_two_panes_leaves_both(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("delete-two-panes");
    let (ws, cx) = open(cx);
    let n = notes(&ws, cx);
    go(&ws, cx, n["B"]);
    ws.update_in(cx, |ws, window, cx| ws.open_to_the_right(n["B"], window, cx));
    cx.run_until_parked();
    assert_eq!(ws.read_with(cx, |ws, _| (ws.current, ws.panes.parked[&0].current)), (Some(n["B"]), Some(n["B"])));
    delete(&ws, cx, n["B"]);
    assert_eq!(shown(&ws, cx), Some(n["A"]));
    assert_eq!(ws.read_with(cx, |ws, _| ws.panes.parked[&0].current), Some(n["A"]));
}

/// Deleted on another device, so its parent isn't known here: the tab's
/// history decides, else the first note.
#[gpui::test]
fn deleted_by_a_sync(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("delete-sync");
    let (ws, cx) = open(cx);
    let n = notes(&ws, cx);
    go(&ws, cx, n["D"]);
    go(&ws, cx, n["C"]);
    let gone = |ws: &Entity<Workspace>, cx: &mut VisualTestContext, id: DocId| {
        ws.update(cx, |ws, cx| ws.shared.update(cx, |sh, cx| { sh.library.remove(id); cx.notify() }));
        cx.run_until_parked();
    };
    gone(&ws, cx, n["C"]);
    assert_eq!(shown(&ws, cx), Some(n["D"]));
    // With another tab: that one, with its own history.
    ws.update_in(cx, |ws, window, cx| ws.open_in_new_tab(n["B"], false, window, cx));
    go(&ws, cx, n["A"]);
    ws.update_in(cx, |ws, window, cx| ws.switch_tab(0, window, cx));
    gone(&ws, cx, n["D"]);
    assert_eq!(shown(&ws, cx), Some(n["A"]));
    assert_eq!(ws.read_with(cx, |ws, _| (ws.nav_history.clone(), ws.nav_cursor)), (vec![n["B"], n["A"]], 1));
}

/// Two notes each once under the other (both came back by sync and changed
/// places in between): the walk up ends, and the history decides.
#[gpui::test]
fn two_notes_once_under_each_other_end_the_walk(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("delete-round");
    let (ws, cx) = open(cx);
    let n = notes(&ws, cx);
    go(&ws, cx, n["D"]);
    go(&ws, cx, n["C"]);
    ws.update(cx, |ws, cx| {
        ws.shared.update(cx, |sh, cx| {
            sh.was_under.extend([(n["C"], n["B"]), (n["B"], n["C"])]);
            sh.library.remove(n["B"]);
            cx.notify();
        })
    });
    cx.run_until_parked();
    assert_eq!(shown(&ws, cx), Some(n["D"]));
}

/// Deleted at the top level: not to the note it was under in an earlier
/// life.
#[gpui::test]
fn at_the_top_level_an_older_parent_is_forgotten(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("delete-earlier");
    let (ws, cx) = open(cx);
    let n = notes(&ws, cx);
    ws.update(cx, |ws, cx| ws.shared.update(cx, |sh, _| _ = sh.was_under.insert(n["D"], n["A"])));
    go(&ws, cx, n["First"]);
    go(&ws, cx, n["D"]);
    delete(&ws, cx, n["D"]);
    assert_eq!(shown(&ws, cx), Some(n["First"]));
}

/// A recording running in it stops, and its file stays.
#[gpui::test]
fn a_recording_in_it_stops_and_is_kept(cx: &mut TestAppContext) {
    use crate::recording::tests as rec;
    let _g = rec::guard("delete-menu");
    let (ws, cx) = rec::open(cx);
    cx.simulate_resize(size(px(1100.), px(800.)));
    let id = rec::note(&ws, "SYNC TEST a", cx);
    rec::start(&ws, rec::B, cx);
    assert!(ws.read_with(cx, |ws, cx| ws.sh(cx).recording.is_some()), "it runs");
    click(cx, "ed-opts");
    click(cx, "opt-delete");
    cx.simulate_prompt_answer("Delete");
    cx.run_until_parked();
    assert!(!has(&ws, cx, id) && ws.read_with(cx, |ws, cx| ws.sh(cx).recording.is_none()), "stopped");
    let files = std::fs::read_dir(crate::persistence::app_dir().join("audio")).map(|d| d.count());
    assert_eq!(files.unwrap_or(0), 1, "the file is kept");
}

/// Where gpui_platform_macos's `prompt` puts the first focus (Space, with
/// Full Keyboard Access): the last button that isn't cancel-type, if it
/// isn't the first. Return presses the first; Escape the one called
/// "Cancel".
fn mac_focus(buttons: &[gpui::PromptButton]) -> Option<usize> {
    buttons.iter().enumerate().rev().find(|(_, b)| !b.is_cancel()).map(|(i, _)| i).filter(|&i| i > 0)
}

/// The buttons of the question waiting now, as shown. gpui's test platform
/// keeps them to itself, but answering with a label that isn't there
/// panics with the list; the question is closed by it (closed keeps).
fn shown_buttons(cx: &mut VisualTestContext) -> Vec<String> {
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| cx.simulate_prompt_answer("\u{0}not a button")));
    let msg = r.err().and_then(|e| e.downcast::<String>().ok()).map(|s| *s).unwrap_or_default();
    let list = msg.lines().nth(2).unwrap_or_default();
    assert!(!list.is_empty(), "gpui's prompt panic text changed: {msg}");
    list.trim_matches(|c| c == '[' || c == ']')
        .split(", ")
        .map(|s| s.trim_matches('"').to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// Every delete question shows Cancel, then Delete: Return and Escape
/// both press Cancel, and only Delete deletes.
#[test]
fn return_and_escape_never_answer_delete() {
    let buttons = super::delete_buttons();
    let labels: Vec<String> = buttons.iter().map(|b| b.label().to_string()).collect();
    assert_eq!(labels, ["Cancel", "Delete"]);
    assert!(!buttons[0].is_cancel(), "a gpui Cancel button gets Escape instead of Return");
    for (i, b) in buttons.iter().enumerate() {
        assert_eq!(super::chose_delete(Some(i)), b.label().as_ref() == "Delete", "{i}");
    }
    assert!(!super::chose_delete(None) && !super::chose_delete(Some(buttons.len())), "closed, or out of range");
}

/// Kept as it is by the owner's choice (2026-12-23): with Full Keyboard
/// Access on, the alert's first focus is on Delete, so Space deletes.
/// This test says so; it isn't a fix. If gpui's alert ever focuses the
/// default button, this fails and the choice can be looked at again.
#[test]
fn with_full_keyboard_access_the_first_focus_is_on_delete() {
    let buttons = super::delete_buttons();
    let focus = mac_focus(&buttons).map(|i| buttons[i].label().to_string());
    assert_eq!(focus.as_deref(), Some("Delete"));
}

/// Each delete question, answered as Return or Escape answers it
/// ("Cancel"), keeps what it asked about; answered "Delete", deletes it.
/// A note (its row menu and its ⋯ menu both ask through `delete_doc`), a
/// chat, and a study session.
#[gpui::test]
fn each_delete_question_keeps_it_unless_delete_is_chosen(cx: &mut TestAppContext) {
    let _dir = crate::persistence::held_test_dir("delete-questions-keys");
    let now = crate::persistence::now();
    let session = crate::persistence::start_session("SYNC TEST session", now - 600).unwrap();
    crate::persistence::end_session(session, now).unwrap();
    let chat = crate::persistence::save_chat(None, "SYNC TEST chat", &[]).unwrap();
    let (ws, cx) = open(cx);
    let n = notes(&ws, cx);
    ws.update(cx, |ws, cx| {
        ws.shared.update(cx, |sh, _| {
            sh.study = crate::persistence::load_study();
            sh.chats = crate::persistence::list_chats();
        })
    });

    type Ask = Box<dyn Fn(&mut Workspace, &mut gpui::Window, &mut gpui::Context<Workspace>)>;
    type There = Box<dyn Fn(&Entity<Workspace>, &mut VisualTestContext) -> bool>;
    let a = n["A"];
    let questions: Vec<(&str, Ask, There)> = vec![
        ("a note", Box::new(move |ws, w, cx| ws.delete_doc(a, w, cx)), Box::new(move |ws, cx| has(ws, cx, a))),
        (
            "a chat",
            Box::new(move |ws, w, cx| ws.delete_chat(chat, w, cx)),
            Box::new(move |_, _| crate::persistence::list_chats().iter().any(|c| c.id == chat)),
        ),
        (
            "a study session",
            Box::new(move |ws, w, cx| ws.delete_session(session, w, cx)),
            Box::new(move |_, _| crate::persistence::load_study().sessions.iter().any(|s| s.id == session)),
        ),
    ];
    for (what, ask, there) in &questions {
        assert!(there(&ws, cx), "{what} is there");
        ws.update_in(cx, |ws, window, cx| ask(ws, window, cx));
        cx.run_until_parked();
        let buttons = shown_buttons(cx);
        cx.run_until_parked();
        assert_eq!(buttons, ["Cancel", "Delete"], "{what}'s buttons");
        assert!(there(&ws, cx), "{what}: closing the question kept it");
        // Return presses the first button; Escape the one called Cancel.
        for (key, answer) in [("Return", buttons[0].clone()), ("Escape", "Cancel".to_string())] {
            ws.update_in(cx, |ws, window, cx| ask(ws, window, cx));
            cx.run_until_parked();
            cx.simulate_prompt_answer(&answer);
            cx.run_until_parked();
            assert!(there(&ws, cx), "{what}: {key} deleted it");
        }
        ws.update_in(cx, |ws, window, cx| ask(ws, window, cx));
        cx.run_until_parked();
        cx.simulate_prompt_answer("Delete");
        cx.run_until_parked();
        assert!(!there(&ws, cx), "{what}: Delete deletes it");
    }
}
