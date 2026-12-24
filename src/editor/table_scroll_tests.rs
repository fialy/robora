//! A table or code block wider than the note shows a sideways scrollbar,
//! with a soft fade at the cut side (table-scrollbar.md).

use crate::design::scroll::{painted_fades, painted_thumb};
use crate::editor::Editor;
use gpui::{
    Bounds, ElementId, Entity, Modifiers, MouseButton, Pixels, Point, ScrollDelta, ScrollEvent, TestAppContext, VisualTestContext, point, px, size,
};
use learning_skills_core::{Block, BlockId, BlockKind, Document, Pos, RichText, Sel, Table, TableCell};

const TABLE: BlockId = BlockId(2);

fn bar() -> ElementId {
    ("table-bar", TABLE.0 as usize).into()
}

/// A paragraph, a 3 × 3 table with columns `w` wide, and a long paragraph
/// after it (so the note scrolls), in a window 600 wide.
fn open(cx: &mut TestAppContext, w: f32) -> (Entity<Editor>, &mut VisualTestContext) {
    cx.update(|cx| {
        crate::editor::init(cx);
        crate::design::text_field::init(cx);
    });
    let mut text = Block::new(BlockId(1), BlockKind::Text);
    text.text = RichText::plain("SYNC TEST");
    let mut t = Table::empty(3, 3);
    t.widths = Some(vec![w; 3]);
    for (i, c) in t.rows.iter_mut().flatten().enumerate() {
        *c = TableCell { text: RichText::plain(format!("cell {i}")), id: BlockId(10 + i as u64) };
    }
    let mut blocks = vec![text, Block::new(TABLE, BlockKind::Table(t))];
    for i in 0..40 {
        let mut b = Block::new(BlockId(100 + i), BlockKind::Text);
        b.text = RichText::plain("A line after the table.");
        blocks.push(b);
    }
    let doc = Document { blocks, ..Document::default() };
    let (ed, cx) = cx.add_window_view(|_, cx| Editor::with_doc(cx, doc));
    cx.simulate_resize(size(px(600.), px(500.)));
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    (ed, cx)
}

fn area(cx: &mut VisualTestContext) -> Bounds<Pixels> {
    cx.debug_bounds("table-scroll-2").expect("the table's scroll area is drawn")
}

fn offset(ed: &Entity<Editor>, cx: &mut VisualTestContext) -> f32 {
    ed.read_with(cx, |ed, _| -f32::from(ed.tables.scroll_handle(TABLE).offset().x))
}

fn note_top(ed: &Entity<Editor>, cx: &mut VisualTestContext) -> (usize, Pixels) {
    ed.read_with(cx, |ed, _| {
        let t = ed.list.logical_scroll_top();
        (t.item_ix, t.offset_in_item)
    })
}

fn swipe(cx: &mut VisualTestContext, at: Point<Pixels>, dx: f32) {
    cx.simulate_event(ScrollEvent { position: at, delta: ScrollDelta::Pixels(point(px(dx), px(0.))), ..Default::default() });
    cx.run_until_parked();
}

fn click(cx: &mut VisualTestContext, at: Point<Pixels>) {
    cx.simulate_mouse_move(at, None, Modifiers::none());
    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
}

fn redraw(cx: &mut VisualTestContext) {
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
}

#[gpui::test]
fn a_wide_table_shows_a_bar_after_a_sideways_scroll(cx: &mut TestAppContext) {
    let (ed, cx) = open(cx, 300.);
    let a = area(cx);
    swipe(cx, a.center(), -100.);
    assert!(offset(&ed, cx) > 99., "the table scrolled");
    let t = painted_thumb(bar()).expect("a bar while it scrolls");
    assert!(t.size.width < a.size.width, "{t:?} in {a:?}");
    assert!(t.bottom() <= a.bottom(), "along the table's bottom");
}

#[gpui::test]
fn a_table_that_fits_has_no_bar_and_no_fade(cx: &mut TestAppContext) {
    let (_ed, cx) = open(cx, 100.);
    let a = area(cx);
    swipe(cx, a.center(), -100.);
    assert_eq!(painted_thumb(bar()), None);
    assert_eq!(painted_fades(bar()), Some((false, false)));
}

#[gpui::test]
fn dragging_the_thumb_scrolls_the_table_not_the_note(cx: &mut TestAppContext) {
    let (ed, cx) = open(cx, 300.);
    let a = area(cx);
    swipe(cx, a.center(), -1.);
    let before = note_top(&ed, cx);
    let t = painted_thumb(bar()).expect("shown");
    let from = t.center();
    cx.simulate_mouse_move(from, None, Modifiers::none());
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(from + point(px(60.), px(0.)), Some(MouseButton::Left), Modifiers::none());
    cx.simulate_mouse_up(from + point(px(60.), px(0.)), MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    assert!(offset(&ed, cx) > 60., "a point of thumb is more than a point of table: {}", offset(&ed, cx));
    assert_eq!(note_top(&ed, cx), before, "the note stays");
}

#[gpui::test]
fn a_click_in_the_strip_beside_the_thumb_scrolls_a_page(cx: &mut TestAppContext) {
    // Wide enough that a page from either end stays inside (the ends are
    // `page_offset`'s test).
    let (ed, cx) = open(cx, 360.);
    let a = area(cx);
    swipe(cx, a.center(), -1.);
    let t = painted_thumb(bar()).expect("shown");
    let (view, max) = ed.read_with(cx, |ed, _| {
        let h = ed.tables.scroll_handle(TABLE);
        (f32::from(h.bounds().size.width), f32::from(h.max_offset().x))
    });
    click(cx, point(t.right() + px(20.), t.center().y));
    assert!(max > 1. + view, "more than a page: {max} {view}");
    let want = 1. + view;
    assert!((offset(&ed, cx) - want).abs() < 1., "a page on, not past the end: {} (view {view}, max {max})", offset(&ed, cx));
    let (on, t) = (offset(&ed, cx), painted_thumb(bar()).expect("shown"));
    click(cx, point(t.left() - px(5.), t.center().y));
    assert!((offset(&ed, cx) - (on - view)).abs() < 1., "and a page back: {}", offset(&ed, cx));
}

#[gpui::test]
fn the_fade_is_on_the_side_with_more(cx: &mut TestAppContext) {
    let (ed, cx) = open(cx, 300.);
    redraw(cx);
    assert_eq!(painted_fades(bar()), Some((false, true)), "at the start: the right");
    let a = area(cx);
    swipe(cx, a.center(), -100.);
    assert_eq!(painted_fades(bar()), Some((true, true)), "scrolled: both");
    swipe(cx, a.center(), -5000.);
    assert!(offset(&ed, cx) > 300.);
    assert_eq!(painted_fades(bar()), Some((true, false)), "at the end: the left");
}

#[gpui::test]
fn tab_and_the_arrows_bring_an_off_screen_cell_into_view(cx: &mut TestAppContext) {
    let (ed, cx) = open(cx, 300.);
    ed.update_in(cx, |ed, window, cx| {
        ed.core.sel = Some(Sel::caret(Pos { block: BlockId(10), offset: 0 }));
        window.focus(&ed.focus, cx);
        cx.notify();
    });
    cx.run_until_parked();
    let view = ed.read_with(cx, |ed, _| f32::from(ed.tables.scroll_handle(TABLE).bounds().size.width));
    let seen = |ed: &Entity<Editor>, cx: &mut VisualTestContext, col: f32| {
        let off = offset(ed, cx);
        let (x0, x1) = (col * 300., col * 300. + 302.);
        assert!(x0 >= off - 0.5 && x1 <= off + view + 0.5, "column {col} ({x0}–{x1}) in view at {off} (view {view})");
    };
    cx.simulate_keystrokes("tab tab");
    cx.run_until_parked();
    seen(&ed, cx, 2.);
    cx.simulate_keystrokes("shift-tab shift-tab");
    cx.run_until_parked();
    seen(&ed, cx, 0.);
    // The arrows: from the end of a cell into the next.
    cx.simulate_keystrokes("right right right right right right right");
    cx.run_until_parked();
    let at = ed.read_with(cx, |ed, _| ed.core.sel.unwrap().caret.block);
    assert_eq!(at, BlockId(11), "→ at a cell's end goes to the next cell");
    cx.simulate_keystrokes("end right end right");
    cx.run_until_parked();
    let at = ed.read_with(cx, |ed, _| ed.core.sel.unwrap().caret.block);
    assert_eq!(at, BlockId(13), "→ at the row's end goes to the next row");
    seen(&ed, cx, 0.);
}

#[gpui::test]
fn shift_and_the_wheel_scroll_the_table(cx: &mut TestAppContext) {
    // macOS turns Shift + a mouse wheel into a sideways scroll (gpui
    // passes on its `scrollingDeltaX`): lines, not pixels.
    let (ed, cx) = open(cx, 300.);
    let a = area(cx);
    let before = note_top(&ed, cx);
    let shift = Modifiers { shift: true, ..Modifiers::none() };
    cx.simulate_event(ScrollEvent { position: a.center(), delta: ScrollDelta::Lines(point(-3., 0.)), modifiers: shift, ..Default::default() });
    cx.run_until_parked();
    assert!(offset(&ed, cx) > 1., "the table moves: {}", offset(&ed, cx));
    assert_eq!(note_top(&ed, cx), before, "the note doesn't");
}

#[gpui::test]
fn the_bar_adds_no_height(cx: &mut TestAppContext) {
    let (ed, cx) = open(cx, 300.);
    redraw(cx);
    assert_eq!(painted_thumb(bar()), None, "hidden before any scroll");
    let hidden = (area(cx).size.height, cx.debug_bounds("editor-row-2").unwrap().size.height);
    let note = ed.read_with(cx, |ed, _| ed.list.max_offset_for_scrollbar().y);
    let a = area(cx);
    swipe(cx, a.center(), -50.);
    assert!(painted_thumb(bar()).is_some(), "shown");
    assert_eq!((area(cx).size.height, cx.debug_bounds("editor-row-2").unwrap().size.height), hidden, "the table's height, the same");
    assert_eq!(ed.read_with(cx, |ed, _| ed.list.max_offset_for_scrollbar().y), note, "the note's length, the same");
}

#[gpui::test]
fn the_plus_bar_and_a_grip_still_take_the_pointer_with_the_bar_shown(cx: &mut TestAppContext) {
    let (ed, cx) = open(cx, 300.);
    let a = area(cx);
    swipe(cx, a.center(), -1.);
    assert!(painted_thumb(bar()).is_some(), "shown");
    // The column grip over the first column: shown under the pointer.
    let cell = ed.read_with(cx, |ed, _| ed.text_cache.borrow().get(&BlockId(10)).expect("laid out").rects_for(0..4)[0].center());
    cx.simulate_mouse_move(cell, None, Modifiers::none());
    cx.run_until_parked();
    let grip = cx.debug_bounds("col-grip-0").expect("its grip");
    cx.simulate_mouse_move(grip.center(), None, Modifiers::none());
    cx.run_until_parked();
    assert!(cx.debug_bounds("col-grip-0").is_some(), "the grip under the pointer");
    // The + bar under the last row adds a row.
    let plus = cx.debug_bounds("table-add-row-place").expect("the + bar");
    let at = point(a.left() + px(60.), plus.center().y);
    swipe(cx, a.center(), -1.);
    assert!(painted_thumb(bar()).is_some(), "still shown");
    click(cx, at);
    let rows = ed.read_with(cx, |ed, _| match &ed.core.doc.blocks[1].kind {
        BlockKind::Table(t) => t.rows.len(),
        _ => 0,
    });
    assert_eq!(rows, 4, "the + bar took the click");
}

#[gpui::test]
fn a_wide_code_block_gets_the_bar_too(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    cx.update(|cx| {
        crate::editor::init(cx);
        crate::design::text_field::init(cx);
    });
    let mut c = Block::new(BlockId(7), BlockKind::Code { lang: None });
    c.text = RichText::plain("let a_long_name = 1; ".repeat(30));
    let doc = Document { blocks: vec![c], ..Document::default() };
    let (_ed, cx) = cx.add_window_view(|_, cx| Editor::with_doc(cx, doc));
    cx.simulate_resize(size(px(600.), px(500.)));
    cx.run_until_parked();
    let a = cx.debug_bounds("code-scroll-7").expect("the code's scroll area");
    swipe(cx, a.center(), -100.);
    let t = painted_thumb(("code-bar", 7usize)).expect("a bar on the code block");
    assert!(t.bottom() <= a.bottom() && t.left() >= a.left(), "{t:?} in {a:?}");
}

#[gpui::test]
fn wrapped_code_still_wraps_and_has_no_bar(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    cx.update(|cx| {
        crate::editor::init(cx);
        crate::design::text_field::init(cx);
    });
    let mut c = Block::new(BlockId(7), BlockKind::Code { lang: None });
    c.text = RichText::plain("let a_long_name = 1; ".repeat(30));
    let doc = Document { blocks: vec![c], ..Document::default() };
    let (ed, cx) = cx.add_window_view(|_, cx| Editor::with_doc(cx, doc));
    ed.update(cx, |ed, cx| ed.set_look(crate::editor::text::Look { code_wrap: true, ..crate::editor::text::Look::default() }, cx));
    cx.simulate_resize(size(px(600.), px(500.)));
    cx.run_until_parked();
    let a = cx.debug_bounds("code-scroll-7").expect("the code's area");
    assert!(a.size.height > px(60.), "several lines: {a:?}");
    swipe(cx, a.center(), -100.);
    assert_eq!(painted_thumb(("code-bar", 7usize)), None, "nothing to scroll");
}

/// The note scrolled `dy` with the pointer resting at `at` (wheel events
/// carry no pointer move), drawn after each step.
fn scroll_note(cx: &mut VisualTestContext, at: Point<Pixels>, dy: f32, steps: usize) {
    for _ in 0..steps {
        cx.simulate_event(ScrollEvent { position: at, delta: ScrollDelta::Pixels(point(px(0.), px(dy))), ..Default::default() });
        cx.run_until_parked();
        redraw(cx);
    }
}

/// The scroll-end stutter (build 932): a table gliding under a pointer
/// that doesn't move, as the note scrolls, never wakes its sideways bar.
/// It used to pop in, then fade right as the scroll settled, a frame
/// every frame.
#[gpui::test]
fn a_table_gliding_under_a_still_pointer_keeps_its_bar_hidden(cx: &mut TestAppContext) {
    let (_ed, cx) = open(cx, 400.);
    let a = area(cx);
    // Just below the table: as the note scrolls up, the table passes
    // under the pointer.
    let at = point(a.center().x, a.bottom() + px(10.));
    cx.simulate_mouse_move(at, None, Modifiers::none());
    cx.run_until_parked();
    std::thread::sleep(std::time::Duration::from_millis(200));
    for _ in 0..12 {
        scroll_note(cx, at, -5., 1);
        assert_eq!(painted_thumb(bar()), None, "no bar for a table that only slid under the pointer");
    }
}

/// A move over the strip, with the note at rest, still shows the bar.
#[gpui::test]
fn a_real_move_over_the_strip_shows_the_bar(cx: &mut TestAppContext) {
    let (_ed, cx) = open(cx, 400.);
    let a = area(cx);
    std::thread::sleep(std::time::Duration::from_millis(200));
    cx.simulate_mouse_move(point(a.center().x, a.top() + px(10.)), None, Modifiers::none());
    cx.run_until_parked();
    cx.simulate_mouse_move(point(a.center().x, a.bottom() - px(24.)), None, Modifiers::none());
    cx.run_until_parked();
    redraw(cx);
    assert!(painted_thumb(bar()).is_some(), "a move onto the strip shows the bar");
}

/// A small move while the note is still scrolling (a trackpad flick) doesn't
/// wake it either.
#[gpui::test]
fn a_move_during_the_notes_scroll_does_not_wake_the_bar(cx: &mut TestAppContext) {
    let (_ed, cx) = open(cx, 400.);
    let a = area(cx);
    let at = point(a.center().x, a.bottom() + px(40.));
    scroll_note(cx, at, -10., 3);
    let b = area(cx);
    cx.simulate_mouse_move(point(b.center().x, b.bottom() - px(24.)), None, Modifiers::none());
    cx.run_until_parked();
    redraw(cx);
    assert_eq!(painted_thumb(bar()), None, "no wake within the note's scroll");
}

/// His report on 988: a wide table's bar shows as soon as the pointer
/// moves onto the table (anywhere on it, not only the strip), stays while
/// the pointer rests there, and fades once it leaves.
#[gpui::test]
fn the_bar_shows_while_the_pointer_is_over_the_table(cx: &mut TestAppContext) {
    let (_ed, cx) = open(cx, 300.);
    let a = area(cx);
    std::thread::sleep(std::time::Duration::from_millis(200));
    cx.simulate_mouse_move(point(a.center().x, a.top() - px(10.)), None, Modifiers::none());
    cx.run_until_parked();
    redraw(cx);
    assert_eq!(painted_thumb(bar()), None, "not over the table yet");
    cx.simulate_mouse_move(a.center(), None, Modifiers::none());
    cx.run_until_parked();
    redraw(cx);
    assert!(painted_thumb(bar()).is_some(), "a move onto the table shows its bar");
    // Resting there, longer than the bar shows after a scroll.
    std::thread::sleep(std::time::Duration::from_millis(1600));
    redraw(cx);
    assert!(painted_thumb(bar()).is_some(), "still shown while the pointer rests on the table");
    cx.simulate_mouse_move(point(a.center().x, a.top() - px(10.)), None, Modifiers::none());
    cx.run_until_parked();
    std::thread::sleep(std::time::Duration::from_millis(1600));
    redraw(cx);
    assert_eq!(painted_thumb(bar()), None, "gone a while after the pointer left");
}

/// The keys scrolling the table sideways (the caret in a cell, the pointer
/// elsewhere) show its bar.
#[gpui::test]
fn the_keys_scrolling_the_table_show_its_bar(cx: &mut TestAppContext) {
    let (ed, cx) = open(cx, 300.);
    let a = area(cx);
    cx.simulate_mouse_move(point(a.center().x, a.top() - px(10.)), None, Modifiers::none());
    ed.update_in(cx, |ed, window, cx| {
        ed.core.sel = Some(Sel::caret(Pos { block: BlockId(10), offset: 0 }));
        window.focus(&ed.focus, cx);
        cx.notify();
    });
    cx.run_until_parked();
    redraw(cx);
    assert_eq!(painted_thumb(bar()), None);
    cx.simulate_keystrokes("tab tab");
    cx.run_until_parked();
    redraw(cx);
    assert!(offset(&ed, cx) > 0., "the table scrolled");
    assert!(painted_thumb(bar()).is_some(), "the keys' scroll shows the bar");
}
