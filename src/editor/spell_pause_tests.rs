//! The spelling waits for typing to pause by the app's own clock (the
//! test's, in a test), so a check lands at the same moment each run.

use super::Editor;
use gpui::{Entity, Focusable, TestAppContext, VisualTestContext};
use learning_skills_core::{Block, BlockId, BlockKind, Document, RichText};
use std::time::Duration;

const B: BlockId = BlockId(1);

fn open(cx: &mut TestAppContext) -> (Entity<Editor>, &mut VisualTestContext) {
    cx.update(|cx| crate::editor::init(cx));
    let mut b = Block::new(B, BlockKind::Text);
    b.text = RichText::plain("Hello");
    let doc = Document { blocks: vec![b], ..Document::default() };
    let (ed, cx) = cx.add_window_view(|_, cx| Editor::with_doc(cx, doc));
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    (ed, cx)
}

fn marks(ed: &Entity<Editor>, cx: &mut VisualTestContext) -> Vec<std::ops::Range<usize>> {
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    ed.read_with(cx, |ed, _| {
        let b = ed.core.doc.blocks.iter().find(|b| b.id == B).unwrap();
        ed.misspelled(B, Some(&b.kind), &b.text)
    })
}

/// A misspelled word typed is marked once the pause has passed by the
/// test's clock, however little real time the test took.
#[gpui::test]
fn the_pause_is_by_the_apps_clock(cx: &mut TestAppContext) {
    let was = crate::spelling::on();
    crate::spelling::set_on(true);
    let (ed, cx) = open(cx);
    ed.update_in(cx, |ed, window, cx| {
        window.focus(&ed.focus_handle(cx), cx);
        ed.caret_to(learning_skills_core::Pos { block: B, offset: 5 }, cx);
    });
    cx.run_until_parked();
    cx.simulate_input(" teh more");
    cx.run_until_parked();
    assert!(marks(&ed, cx).is_empty(), "not while typing");
    cx.executor().advance_clock(Duration::from_millis(400));
    cx.run_until_parked();
    assert_eq!(marks(&ed, cx), vec![6..9], "the pause is over: marked");
    crate::spelling::set_on(was);
}


/// A block asked for again with the same text keeps its one place in the
/// queue: drawing a note again doesn't requeue every block behind the
/// rest. (It did, scanning the whole queue for each block, every frame: a
/// 2,000-row table took over a minute to paste.)
#[gpui::test]
fn asking_again_keeps_a_blocks_place(cx: &mut TestAppContext) {
    let was = crate::spelling::on();
    crate::spelling::set_on(true);
    let (ed, cx) = open(cx);
    let (a, b) = (BlockId(50), BlockId(51));
    let ta = RichText::plain("never seen alpha wurds");
    let tb = RichText::plain("never seen beta wurds");
    let order = ed.update(cx, |ed, _| {
        for (id, t) in [(a, &ta), (b, &tb), (a, &ta), (b, &tb), (a, &ta)] {
            ed.misspelled(id, Some(&BlockKind::Text), t);
        }
        ed.queued()
    });
    assert_eq!(order, vec![a, b], "each once, where it first asked");
    // A new text for a: its job is the new one, still in its place.
    let ta2 = RichText::plain("never seen alpha wurds again");
    let order = ed.update(cx, |ed, _| {
        ed.misspelled(a, Some(&BlockKind::Text), &ta2);
        ed.queued_texts()
    });
    assert_eq!(order, vec!["never seen alpha wurds again".to_string(), "never seen beta wurds".to_string()]);
    crate::spelling::set_on(was);
}

/// A large table's spelling results, arriving in many batches, are drawn
/// once after a short gathering, not with a redraw of the whole table per
/// batch; and every cell is still checked (big-table-paste.md).
#[gpui::test]
fn a_tables_spelling_is_drawn_once_not_per_batch(cx: &mut TestAppContext) {
    use learning_skills_core::{Table, TableCell};
    let was = crate::spelling::on();
    crate::spelling::set_on(true);
    cx.update(|cx| crate::editor::init(cx));
    // 320 cells of text never seen, so ten batches of 32.
    let mut t = Table::empty(160, 2);
    for (i, c) in t.rows.iter_mut().flatten().enumerate() {
        *c = TableCell { text: RichText::plain(format!("made-up cell {i} wurds")), id: BlockId(1000 + i as u64) };
    }
    let doc = Document { blocks: vec![Block::new(BlockId(900), BlockKind::Table(t))], ..Document::default() };
    let frames = || crate::editor::FRAMES.with(|r| r.get());
    let before = frames();
    let (ed, cx) = cx.add_window_view(|_, cx| Editor::with_doc(cx, doc));
    // The table's first frame asks for every cell's check.
    for _ in 0..40 {
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(20));
    }
    cx.executor().advance_clock(Duration::from_millis(300));
    cx.run_until_parked();
    assert_eq!(ed.read_with(cx, |ed, _| ed.checked_blocks()), 320, "every cell checked");
    let drawn = frames() - before;
    assert!(drawn <= 3, "drawn {drawn} times for ten batches");
    crate::spelling::set_on(was);
}
