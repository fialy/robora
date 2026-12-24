//! Dragging blocks by their grip, in a window (`docs/design/block-drag.md`).

use crate::editor::Editor;
use gpui::{
    Entity, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, TestAppContext,
    VisualTestContext, point, px,
};
use learning_skills_core::{Block, BlockId, BlockKind, Document, Pos, RichText, Sel};

/// A note of `n` paragraphs, "SYNC TEST 1" …, ids 1 ….
fn blocks(n: u64) -> Vec<Block> {
    (1..=n)
        .map(|i| {
            let mut b = Block::new(BlockId(i), BlockKind::Text);
            b.text = RichText::plain(format!("SYNC TEST {i}"));
            b
        })
        .collect()
}

fn open(cx: &mut TestAppContext, n: u64) -> (Entity<Editor>, &mut VisualTestContext) {
    cx.update(|cx| {
        crate::editor::init(cx);
        crate::design::text_field::init(cx);
    });
    let doc = Document { blocks: blocks(n), ..Document::default() };
    let (ed, cx) = cx.add_window_view(|_, cx| Editor::with_doc(cx, doc));
    cx.update(|window, _| window.activate_window());
    ed.update_in(cx, |ed, window, cx| window.focus(&ed.focus, cx));
    cx.run_until_parked();
    (ed, cx)
}

fn ids(ed: &Entity<Editor>, cx: &mut VisualTestContext) -> Vec<u64> {
    ed.read_with(cx, |ed, _| ed.core.doc.blocks.iter().map(|b| b.id.0).collect())
}

fn row(cx: &mut VisualTestContext, ix: usize) -> gpui::Bounds<Pixels> {
    cx.debug_bounds(Box::leak(format!("editor-row-{ix}").into_boxed_str())).unwrap_or_else(|| panic!("no row {ix}"))
}

fn grip(cx: &mut VisualTestContext, block: usize) -> Option<gpui::Bounds<Pixels>> {
    cx.debug_bounds(Box::leak(format!("block-grip-{block}").into_boxed_str()))
}

fn to(cx: &mut VisualTestContext, p: Point<Pixels>, held: bool) {
    let pressed_button = held.then_some(MouseButton::Left);
    cx.simulate_event(MouseMoveEvent { position: p, modifiers: Modifiers::none(), pressed_button });
    cx.run_until_parked();
}

/// Hover block `block`'s row (list row `block + 1`), press its grip and
/// move to `p`, still held.
fn lift(cx: &mut VisualTestContext, block: usize, p: Point<Pixels>) {
    let r = row(cx, block + 1);
    to(cx, point(r.center().x, r.center().y), false);
    let g = grip(cx, block).expect("the grip shows on hover").center();
    cx.simulate_event(MouseDownEvent { button: MouseButton::Left, position: g, modifiers: Modifiers::none(), click_count: 1, first_mouse: false });
    to(cx, g + point(px(6.), px(6.)), true);
    to(cx, p, true);
}

fn release(cx: &mut VisualTestContext, p: Point<Pixels>) {
    cx.simulate_event(MouseUpEvent { button: MouseButton::Left, position: p, modifiers: Modifiers::none(), click_count: 1 });
    cx.run_until_parked();
}

/// In the upper part of list row `ix`: the gap before its block.
fn gap_before(cx: &mut VisualTestContext, ix: usize) -> Point<Pixels> {
    let r = row(cx, ix);
    point(r.center().x, r.top() + px(3.))
}

#[gpui::test]
fn a_block_dragged_down_lands_there_in_one_undo_step(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open(cx, 5);
    assert!(grip(cx, 0).is_none(), "no grip until the pointer comes");
    // Block 1 to after block 3 (the gap before block 4, list row 4).
    let p = gap_before(cx, 4);
    lift(cx, 0, p);
    assert!(cx.debug_bounds("drop-line").is_some(), "the line shows where it lands");
    assert!(ed.read_with(cx, |ed, _| ed.is_moving(BlockId(1)) && !ed.is_moving(BlockId(2))), "the moving block is faded");
    assert_eq!(ids(&ed, cx), [1, 2, 3, 4, 5], "nothing moves before letting go");
    release(cx, p);
    assert_eq!(ids(&ed, cx), [2, 3, 1, 4, 5]);
    assert!(cx.debug_bounds("drop-line").is_none() && ed.read_with(cx, |ed, _| ed.block_drag.is_none()));
    assert_eq!(ed.read_with(cx, |ed, _| ed.core.sel.map(|s| s.caret.block)), Some(BlockId(1)), "the caret on it");
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(ids(&ed, cx), [1, 2, 3, 4, 5], "one ⌘Z puts it back");
    cx.simulate_keystrokes("cmd-shift-z");
    assert_eq!(ids(&ed, cx), [2, 3, 1, 4, 5]);
}

#[gpui::test]
fn a_selection_of_two_moves_together(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open(cx, 5);
    ed.update(cx, |ed, cx| {
        ed.core.sel = Some(Sel { anchor: Pos { block: BlockId(1), offset: 0 }, caret: Pos { block: BlockId(2), offset: 11 } });
        cx.notify();
    });
    cx.run_until_parked();
    // By the second one's grip, to the end of the note.
    let r = row(cx, 5);
    let p = point(r.center().x, r.bottom() - px(2.));
    lift(cx, 1, p);
    release(cx, p);
    assert_eq!(ids(&ed, cx), [3, 4, 5, 1, 2]);
}

#[gpui::test]
fn esc_or_letting_go_outside_moves_nothing(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open(cx, 4);
    let p = gap_before(cx, 4);
    lift(cx, 0, p);
    cx.simulate_keystrokes("escape");
    assert!(ed.read_with(cx, |ed, _| ed.block_drag.is_none()) && cx.debug_bounds("drop-line").is_none(), "the drag is over");
    release(cx, p);
    assert_eq!(ids(&ed, cx), [1, 2, 3, 4]);
    assert!(!ed.update(cx, |ed, _| ed.core.undo()), "no undo step");
    // Let go outside the editor.
    lift(cx, 0, p);
    let out = point(px(-20.), px(-20.));
    to(cx, out, true);
    release(cx, out);
    assert_eq!(ids(&ed, cx), [1, 2, 3, 4]);
    assert!(ed.read_with(cx, |ed, _| ed.block_drag.is_none()), "nothing left faded");
}

#[gpui::test]
fn a_read_only_note_has_no_grip(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    cx.update(|cx| {
        crate::editor::init(cx);
        crate::design::text_field::init(cx);
    });
    // The search's preview: a note's rows, read-only.
    let (ed, cx) = cx.add_window_view(|_, cx| Editor::preview(cx));
    ed.update(cx, |ed, cx| ed.set_blocks(blocks(3), cx));
    cx.run_until_parked();
    let r = cx.debug_bounds("preview-row-1").expect("the preview's first row");
    to(cx, r.center(), false);
    assert!(grip(cx, 0).is_none());
}

#[gpui::test]
fn held_near_the_bottom_it_scrolls(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open(cx, 80);
    cx.simulate_resize(gpui::size(px(600.), px(300.)));
    cx.run_until_parked();
    let top = |ed: &Entity<Editor>, cx: &mut VisualTestContext| ed.read_with(cx, |ed, _| ed.list.logical_scroll_top());
    let before = top(&ed, cx);
    let v = ed.read_with(cx, |ed, _| ed.list.viewport_bounds());
    let p = point(v.center().x, v.bottom() - px(4.));
    lift(cx, 0, p);
    for _ in 0..6 {
        std::thread::sleep(std::time::Duration::from_millis(20));
        to(cx, p, true);
    }
    let after = top(&ed, cx);
    assert!((after.item_ix, after.offset_in_item) > (before.item_ix, before.offset_in_item), "{before:?} → {after:?}");
    release(cx, p);
}

/// A picture, a table, a code block and a recording get the same grip
/// as a paragraph; a table dragged one place down keeps its cells.
#[gpui::test]
fn every_kind_of_block_has_the_grip(cx: &mut TestAppContext) {
    use learning_skills_core::{Table, TableCell};
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("block-drag-kinds");
    cx.update(|cx| {
        crate::editor::init(cx);
        crate::design::text_field::init(cx);
    });
    let mut t = Table::empty(2, 2);
    for (i, c) in t.rows.iter_mut().flatten().enumerate() {
        *c = TableCell { text: RichText::plain(format!("cell {i}")), id: BlockId(10 + i as u64) };
    }
    let mut code = Block::new(BlockId(4), BlockKind::Code { lang: Some("rust".into()) });
    code.text = RichText::plain("fn main() {}");
    let mut all = blocks(6);
    all[1] = Block::new(BlockId(2), BlockKind::Image { src: "sync-test.png".into(), alt: None, width: None });
    all[2] = Block::new(BlockId(3), BlockKind::Table(t.clone()));
    all[3] = code;
    all[4] = Block::new(BlockId(5), BlockKind::Audio { src: "sync-test.m4a".into(), duration_s: 12. });
    let doc = Document { blocks: all, ..Document::default() };
    let (ed, cx) = cx.add_window_view(|_, cx| Editor::with_doc(cx, doc));
    cx.update(|window, _| window.activate_window());
    ed.update_in(cx, |ed, window, cx| window.focus(&ed.focus, cx));
    cx.run_until_parked();
    for (block, what) in [(1, "picture"), (2, "table"), (3, "code block"), (4, "recording")] {
        let r = row(cx, block + 1);
        to(cx, r.center(), false);
        assert!(grip(cx, block).is_some(), "the {what}'s grip shows on hover");
    }
    // The table one place down: after the code block.
    let p = gap_before(cx, 5);
    lift(cx, 2, p);
    release(cx, p);
    assert_eq!(ids(&ed, cx), [1, 2, 4, 3, 5, 6]);
    let moved = ed.read_with(cx, |ed, _| ed.core.doc.blocks[3].kind.clone());
    assert!(matches!(&moved, BlockKind::Table(m) if *m == t), "its cells intact: {moved:?}");
}
