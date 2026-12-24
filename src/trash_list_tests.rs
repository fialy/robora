//! Deleted Notes (trash.md §5, §7 A), behind the switch: its list, as
//! the panel over the editor shows it (`trash_panel`). Made-up libraries
//! in the test folder only.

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

/// Only these notes: First; A › B › C; Z. By their titles.
fn notes(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> HashMap<&'static str, DocId> {
    let made = ws.update(cx, |ws, cx| {
        ws.shared.update(cx, |sh, cx| {
            let old = sh.library.roots().to_vec();
            let mut n = HashMap::new();
            for (title, under) in [("First", None), ("A", None), ("B", Some("A")), ("C", Some("B")), ("Z", None)] {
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
    // The starter notes removed above aren't part of these tests.
    crate::trash_ui::empty_all_for_tests();
    made
}

fn delete(ws: &Entity<Workspace>, cx: &mut VisualTestContext, id: DocId) {
    ws.update_in(cx, |ws, window, cx| ws.delete_doc(id, window, cx));
    cx.simulate_prompt_answer("Delete");
    cx.run_until_parked();
}

fn click(cx: &mut VisualTestContext, what: &str) {
    let b = cx.debug_bounds(Box::leak(what.to_string().into_boxed_str())).unwrap_or_else(|| panic!("{what} is drawn"));
    cx.simulate_mouse_move(b.center(), None, Modifiers::none());
    cx.simulate_click(b.center(), Modifiers::none());
    cx.run_until_parked();
}

/// Deleted Notes opened (File's action, as the ⋯ menu's item does).
fn open_list(cx: &mut VisualTestContext) {
    cx.dispatch_action(crate::trash_panel::OpenDeletedNotes);
    cx.run_until_parked();
}

/// The list as shown: each row's title and its line under it.
fn listed(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<(String, usize)> {
    ws.read_with(cx, |ws, _| ws.trash_rows.as_ref().map(|r| r.iter().map(|t| (t.title.clone(), t.under)).collect()).unwrap_or_default())
}

fn has_title(ws: &Entity<Workspace>, cx: &mut VisualTestContext, title: &str) -> bool {
    ws.read_with(cx, |ws, cx| {
        let lib = ws.lib(cx);
        let mut all = Vec::new();
        for &r in lib.roots() {
            all.push(r);
            all.extend(crate::subtree::flat_descendants(lib, &Default::default(), r).into_iter().map(|x| x.0));
        }
        all.iter().any(|&id| lib.get(id).is_some_and(|d| d.title.text == title))
    })
}

#[gpui::test]
fn with_the_switch_off_there_is_no_deleted_notes(cx: &mut TestAppContext) {
    let _dir = crate::persistence::held_test_dir("trash-list-off");
    // Only an explicit "0" turns it off.
    crate::persistence::write_meta(crate::trash_ui::SWITCH, "0");
    let (ws, cx) = open(cx);
    let n = notes(&ws, cx);
    delete(&ws, cx, n["A"]);
    open_list(cx);
    assert!(cx.debug_bounds("trash-panel").is_none(), "no list");
    assert_eq!(crate::app::delete_detail_now(false), "This can\u{2019}t be undone.", "the question as before");
}

/// On by default: a library that never had the switch set has Deleted
/// Notes (the owner's 1094 had it off). A note deleted while it was off is
/// listed once it's on, and comes back: the list is the change log's
/// tombstones, kept either way.
#[gpui::test]
fn deleted_notes_is_on_unless_turned_off_and_lists_what_went_while_off(cx: &mut TestAppContext) {
    let _dir = crate::persistence::held_test_dir("trash-list-default");
    assert_eq!(crate::persistence::read_meta(crate::trash_ui::SWITCH), None);
    assert!(crate::trash_ui::on(), "on with nothing set");
    crate::persistence::write_meta(crate::trash_ui::SWITCH, "0");
    let (ws, cx) = open(cx);
    let n = notes(&ws, cx);
    delete(&ws, cx, n["Z"]);
    open_list(cx);
    assert!(cx.debug_bounds("trash-panel").is_none());
    // As in 1094's libraries: the key not there at all.
    crate::persistence::with_conn(|c| {
        c.execute("DELETE FROM meta WHERE key = ?", [crate::trash_ui::SWITCH]).unwrap();
    });
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    open_list(cx);
    assert_eq!(listed(&ws, cx), vec![("Z".to_string(), 0)], "deleted while off, listed now");
    click(cx, "trash-restore-0");
    assert!(has_title(&ws, cx, "Z"), "and restored");
}

#[gpui::test]
fn deleted_notes_lists_what_went_and_restores_it(cx: &mut TestAppContext) {
    let _dir = crate::persistence::held_test_dir("trash-list-on");
    crate::persistence::write_meta(crate::trash_ui::SWITCH, "1");
    let (ws, cx) = open(cx);
    let n = notes(&ws, cx);
    assert_eq!(crate::app::delete_detail_now(false), "You can restore it from Deleted Notes for 30 days.");
    assert_eq!(
        crate::app::delete_detail_now(true),
        "You can restore it from Deleted Notes for 30 days. It\u{2019}s deleted on your iPhone too."
    );
    delete(&ws, cx, n["A"]);
    std::thread::sleep(std::time::Duration::from_millis(5));
    delete(&ws, cx, n["Z"]);
    open_list(cx);
    // A note deleted with the one above it is listed with it, not alone.
    assert_eq!(listed(&ws, cx), vec![("Z".to_string(), 0), ("A".to_string(), 2)], "the latest first");
    assert!(cx.debug_bounds("trash-row-1").is_some());

    click(cx, "trash-restore-1");
    assert!(has_title(&ws, cx, "A") && has_title(&ws, cx, "C"), "A and those under it are back");
    assert!(!has_title(&ws, cx, "Z"));
    assert!(listed(&ws, cx).is_empty(), "the list closed as A opened");
    open_list(cx);
    assert_eq!(listed(&ws, cx), vec![("Z".to_string(), 0)], "and A gone from it");
}

#[gpui::test]
fn empty_asks_once_and_only_clears_the_list(cx: &mut TestAppContext) {
    let _dir = crate::persistence::held_test_dir("trash-list-empty");
    crate::persistence::write_meta(crate::trash_ui::SWITCH, "1");
    let (ws, cx) = open(cx);
    let n = notes(&ws, cx);
    delete(&ws, cx, n["Z"]);
    open_list(cx);
    assert_eq!(listed(&ws, cx).len(), 1);
    let waiting = |conn: &rusqlite::Connection| -> i64 { conn.query_row("SELECT count(*) FROM pending_changes", [], |r| r.get(0)).unwrap() };
    let before = waiting(&crate::persistence::open().unwrap());

    click(cx, "trash-empty");
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert_eq!(listed(&ws, cx).len(), 1, "Cancel keeps them");

    click(cx, "trash-empty");
    cx.simulate_prompt_answer("Empty");
    cx.run_until_parked();
    assert_eq!(listed(&ws, cx).len(), 0, "the list is empty");
    assert_eq!(waiting(&crate::persistence::open().unwrap()), before, "nothing is sent");
    let kept: i64 = crate::persistence::open()
        .unwrap()
        .query_row("SELECT count(*) FROM note_sync WHERE deleted = 1 AND title = 'Z'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(kept, 1, "its text stays, for a late edit from elsewhere");
    assert!(cx.debug_bounds("trash-panel").is_some(), "the list stays open");
}

/// Rows: a note under another in the list is counted there; a parent not
/// in the list (still here, or gone) leaves it a row of its own; two
/// notes each under the other don't loop.
#[test]
fn rows_group_a_delete_under_its_top_note() {
    use learning_skills_store::trash::Trashed;
    let t = |uid: &str, parent: Option<&str>| Trashed { uid: uid.into(), title: uid.into(), parent_uid: parent.map(Into::into), deleted_ms: 1, deleted_hlc: format!("h-{uid}") };
    let all = [t("a", None), t("b", Some("a")), t("c", Some("b")), t("d", Some("kept")), t("x", Some("y")), t("y", Some("x"))];
    let rows: Vec<(String, usize)> = crate::trash_ui::rows_of(&all).into_iter().map(|r| (r.uid, r.under)).collect();
    assert_eq!(&rows[..2], [("a".to_string(), 2), ("d".to_string(), 0)]);
    assert_eq!(rows.len(), 4, "x and y, each under the other, both shown: {rows:?}");
    // Empty is shown every delete once, those counted under a row too.
    let mut shown = crate::trash_ui::shown(&crate::trash_ui::rows_of(&all));
    shown.sort();
    let want: Vec<(String, String)> = all.iter().map(|t| (t.uid.clone(), t.deleted_hlc.clone())).collect();
    assert_eq!(shown, want);
    let r = |under| crate::trash_ui::Row { uid: String::new(), title: String::new(), under, deleted_ms: 0, shown: Vec::new() };
    assert_eq!(crate::trash_ui::row_line(&r(0), 30_000), "just now");
    assert_eq!(crate::trash_ui::row_line(&r(3), 2 * 3_600_000 + 5), "3 notes under it \u{00B7} 2 hours ago");
}

/// B deleted first, then A above it: one row, A with B (and C) under it,
/// and Restore brings back all three, as the row says. The store's
/// restore takes every note under A still in the trash, whichever delete
/// took it.
#[gpui::test]
fn a_note_deleted_before_the_one_above_it_comes_back_with_it(cx: &mut TestAppContext) {
    let _dir = crate::persistence::held_test_dir("trash-list-two-deletes");
    crate::persistence::write_meta(crate::trash_ui::SWITCH, "1");
    let (ws, cx) = open(cx);
    let n = notes(&ws, cx);
    delete(&ws, cx, n["B"]);
    std::thread::sleep(std::time::Duration::from_millis(5));
    delete(&ws, cx, n["A"]);
    open_list(cx);
    assert_eq!(listed(&ws, cx), vec![("A".to_string(), 2)], "one row: B and C under A");
    click(cx, "trash-restore-0");
    for t in ["A", "B", "C"] {
        assert!(has_title(&ws, cx, t), "{t} is back");
    }
    let under_a = ws.read_with(cx, |ws, cx| {
        let lib = ws.lib(cx);
        let a = lib.roots().iter().copied().find(|&r| lib.get(r).is_some_and(|d| d.title.text == "A"));
        a.map(|a| crate::subtree::flat_descendants(lib, &Default::default(), a).into_iter().filter_map(|x| lib.get(x.0).map(|d| d.title.text.clone())).collect::<Vec<_>>())
    });
    assert_eq!(under_a, Some(vec!["B".to_string(), "C".to_string()]), "B under A again, C under B");
    open_list(cx);
    assert!(listed(&ws, cx).is_empty(), "nothing left in the list");
}
