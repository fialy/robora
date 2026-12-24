//! The same note in two windows, live in step (windows.md §2, step 4):
//! an edit in one shows in the other at once, undo follows the body, and
//! only the window edited in saves.

use super::Workspace;
use gpui::{Entity, TestAppContext, VisualTestContext};
use learning_skills_core::editor::{Pos, Sel};

fn open(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        super::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(|window, cx| Workspace::new_in(window, cx));
    cx.run_until_parked();
    (ws, cx)
}

fn open_second(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    let (ws, cx) = cx.add_window_view(|window, cx| Workspace::new_in(window, cx));
    cx.run_until_parked();
    (ws, cx)
}

/// `text` typed in `ws`'s editor at block `i`, offset `at`, as a key would.
fn type_in(ws: &Entity<Workspace>, cx: &mut VisualTestContext, i: usize, at: usize, text: &str) {
    ws.update(cx, |ws, cx| {
        ws.editor.update(cx, |ed, cx| {
            let block = ed.core.doc.blocks[i].id;
            ed.core.sel = Some(Sel::caret(Pos { block, offset: at }));
            ed.core.insert(text);
            cx.notify();
        })
    });
    cx.run_until_parked();
}

fn line(ws: &Entity<Workspace>, cx: &mut VisualTestContext, i: usize) -> String {
    ws.read_with(cx, |ws, cx| ws.editor.read(cx).core.doc.blocks[i].text.text.clone())
}

fn on_disk(id: learning_skills_core::DocId, i: usize) -> String {
    crate::persistence::load().expect("the temporary library").get(id).unwrap().blocks[i].text.text.clone()
}

#[gpui::test]
fn typing_in_one_window_shows_in_the_other_and_its_caret_stays(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("same-note-live");
    let mut second = cx.clone();
    let (a, acx) = open(cx);
    let (b, bcx) = open_second(&mut second);
    let id = a.read_with(acx, |ws, _| ws.current.expect("a note"));
    assert_eq!(b.read_with(bcx, |ws, _| ws.current), Some(id), "both show the same note");
    // B's caret somewhere in the second block.
    let b_sel = b.update(bcx, |ws, cx| {
        ws.editor.update(cx, |ed, _| {
            let block = ed.core.doc.blocks[1].id;
            ed.core.sel = Some(Sel::caret(Pos { block, offset: 2 }));
            ed.core.sel
        })
    });
    type_in(&a, acx, 0, 0, "From A. ");
    bcx.run_until_parked();
    assert!(line(&b, bcx, 0).starts_with("From A. "), "B shows A's typing");
    b.read_with(bcx, |ws, cx| {
        let core = &ws.editor.read(cx).core;
        assert_eq!(core.sel, b_sel, "B's caret stays where it was");
        assert_eq!(ws.synced_rev, core.revision(), "B has nothing of its own to save");
    });
}

#[gpui::test]
fn edits_in_both_windows_are_both_kept(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("same-note-both");
    let mut second = cx.clone();
    let (a, acx) = open(cx);
    let (b, bcx) = open_second(&mut second);
    let id = a.read_with(acx, |ws, _| ws.current.expect("a note"));
    type_in(&a, acx, 0, 0, "A1 ");
    bcx.run_until_parked();
    type_in(&b, bcx, 0, 0, "B1 ");
    acx.run_until_parked();
    assert!(line(&a, acx, 0).starts_with("B1 A1 "), "A shows both: {:?}", line(&a, acx, 0));
    assert!(on_disk(id, 0).starts_with("B1 A1 "), "and both are saved: {:?}", on_disk(id, 0));
}

#[gpui::test]
fn undo_in_the_other_window_undoes_the_last_edit(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("same-note-undo");
    let mut second = cx.clone();
    let (a, acx) = open(cx);
    let (b, bcx) = open_second(&mut second);
    let id = a.read_with(acx, |ws, _| ws.current.expect("a note"));
    let before = line(&a, acx, 0);
    type_in(&a, acx, 0, 0, "Oops. ");
    bcx.run_until_parked();
    b.update(bcx, |ws, cx| {
        ws.editor.update(cx, |ed, cx| {
            assert!(ed.core.undo(), "B can undo A's edit");
            cx.notify();
        })
    });
    bcx.run_until_parked();
    acx.run_until_parked();
    assert_eq!(line(&b, bcx, 0), before, "undone in B");
    assert_eq!(line(&a, acx, 0), before, "and so in A");
    assert_eq!(on_disk(id, 0), before, "and on disk");
}
