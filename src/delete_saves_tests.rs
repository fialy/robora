//! The Mac's delete writes the open note to the database first, so the
//! words typed just before it are in the change log ahead of the delete:
//! a restore (the trash, or an edit that beats a delete) brings back the
//! last words, not an older body (decided-while-away row 18).

use crate::app::Workspace;
use gpui::{Entity, TestAppContext, VisualTestContext};
use learning_skills_core::{Block, BlockId, BlockKind, DocId, Pos, RichText, Sel};

fn open(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(Workspace::new_in);
    cx.run_until_parked();
    // The change log on, as in his library.
    crate::persistence::with_conn(|c| learning_skills_store::log::enable_sync(c, None).unwrap());
    (ws, cx)
}

/// A note "SYNC TEST parent" with a child "SYNC TEST child", saved, and the
/// child open.
fn open_child(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> (DocId, DocId) {
    let ids = ws.update_in(cx, |ws, window, cx| {
        let ids = ws.shared.update(cx, |sh, _| {
            let p = sh.library.create_note("SYNC TEST parent", None).unwrap();
            let c = sh.library.create_note("SYNC TEST child", Some(p)).unwrap();
            let mut b = Block::new(BlockId(learning_skills_core::block::random_block_id()), BlockKind::Text);
            b.text = RichText::plain("An older line.");
            sh.library.get_mut(c).unwrap().blocks = vec![b];
            sh.library.mark_dirty(c);
            crate::persistence::save_changes(&mut sh.library);
            (p, c)
        });
        ws.open(ids.1, window, cx);
        ids
    });
    cx.run_until_parked();
    ids
}

/// `words` typed in the open note, then at once (before the editor's own
/// save has run) the delete of `id`, answered `answer`.
fn type_then_delete(ws: &Entity<Workspace>, cx: &mut VisualTestContext, words: &str, id: DocId, answer: usize) {
    ws.update_in(cx, |ws, window, cx| {
        ws.editor.update(cx, |ed, cx| {
            let block = ed.core.doc.blocks[0].id;
            ed.core.sel = Some(Sel::caret(Pos { block, offset: 0 }));
            ed.core.insert(words);
            cx.notify();
        });
        ws.delete_doc_now(id, Some(answer), window, cx);
    });
    cx.run_until_parked();
}

/// Its sync id in the database, read while it's there.
pub(crate) fn uid(id: DocId) -> String {
    let conn = learning_skills_store::open_at(&crate::persistence::db_path()).unwrap();
    conn.query_row("SELECT uid FROM cards WHERE id = ?", [id.0 as i64], |r| r.get(0)).unwrap()
}

/// The note's changes in the log, oldest first: their kinds, and whether
/// `words` is in each.
pub(crate) fn logged(uid: &str, words: &str) -> Vec<(String, bool)> {
    let conn = learning_skills_store::open_at(&crate::persistence::db_path()).unwrap();
    let mut q = conn.prepare("SELECT kind, payload FROM pending_changes WHERE uid = ? ORDER BY rowid").unwrap();
    q.query_map([uid], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?.contains(words)))).unwrap().map(Result::unwrap).collect()
}

/// The last words are in a change (a body change, or the unsent
/// `created` it's merged into), and it comes before the delete.
pub(crate) fn saved_before_the_delete(log: &[(String, bool)]) -> bool {
    let words = log.iter().position(|(k, has)| k != "deleted" && *has);
    let deleted = log.iter().position(|(k, _)| k == "deleted");
    matches!((words, deleted), (Some(w), Some(d)) if w < d)
}

#[gpui::test]
fn deleting_the_open_note_writes_its_last_words_first(cx: &mut TestAppContext) {
    let _dir = crate::persistence::held_test_dir("delete-saves-open");
    let (ws, cx) = open(cx);
    let words = "Typed just before the delete. ";
    let (_, child) = open_child(&ws, cx);
    let u = uid(child);
    type_then_delete(&ws, cx, words, child, 1);
    assert!(ws.read_with(cx, |ws, cx| !ws.lib(cx).contains(child)), "deleted");
    let log = logged(&u, words);
    assert!(saved_before_the_delete(&log), "{log:?}");
}

/// The open note goes with the note it's under: its words are written too.
#[gpui::test]
fn deleting_the_parent_writes_the_open_childs_last_words_first(cx: &mut TestAppContext) {
    let _dir = crate::persistence::held_test_dir("delete-saves-parent");
    let (ws, cx) = open(cx);
    let words = "The child's last line. ";
    let (parent, child) = open_child(&ws, cx);
    let u = uid(child);
    type_then_delete(&ws, cx, words, parent, 1);
    assert!(ws.read_with(cx, |ws, cx| !ws.lib(cx).contains(child)), "deleted with its parent");
    let log = logged(&u, words);
    assert!(saved_before_the_delete(&log), "{log:?}");
}

/// Cancel deletes nothing and logs no delete.
#[gpui::test]
fn cancel_logs_no_delete(cx: &mut TestAppContext) {
    let _dir = crate::persistence::held_test_dir("delete-saves-cancel");
    let (ws, cx) = open(cx);
    let (_, child) = open_child(&ws, cx);
    let u = uid(child);
    type_then_delete(&ws, cx, "Kept. ", child, 0);
    assert!(ws.read_with(cx, |ws, cx| ws.lib(cx).contains(child)));
    let log = logged(&u, "Kept. ");
    assert!(!log.iter().any(|(k, _)| k == "deleted"), "{log:?}");
    assert!(log.iter().any(|(_, has)| *has), "and the words are saved as usual: {log:?}");
}
