//! A table's grips and + bars show only for the row and the column under
//! the pointer (owner-fixes-526.md, B).

use crate::editor::Editor;
use gpui::{Entity, Modifiers, MouseButton, Pixels, Point, TestAppContext, VisualTestContext, point, px};
use learning_skills_core::{Block, BlockId, BlockKind, Document, RichText, Table, TableCell};
use std::cell::Cell;
use std::rc::Rc;

/// A paragraph, then a table of 3 × 3 whose columns are `w` wide.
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
    let doc = Document { blocks: vec![text, Block::new(BlockId(2), BlockKind::Table(t))], ..Document::default() };
    let (ed, cx) = cx.add_window_view(|_, cx| Editor::with_doc(cx, doc));
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    (ed, cx)
}

fn to(cx: &mut VisualTestContext, p: Point<Pixels>) {
    cx.simulate_mouse_move(p, None, Modifiers::none());
    cx.run_until_parked();
}

/// The middle of the text of cell (`r`, `c`).
fn cell(ed: &Entity<Editor>, cx: &mut VisualTestContext, r: u64, c: u64) -> Point<Pixels> {
    ed.read_with(cx, |ed, _| ed.text_cache.borrow().get(&BlockId(10 + r * 3 + c)).expect("laid out").rects_for(0..4)[0].center())
}

fn place(cx: &mut VisualTestContext, s: &'static str) -> gpui::Bounds<Pixels> {
    cx.debug_bounds(s).unwrap_or_else(|| panic!("no {s}"))
}

/// The grips and + bars drawn.
fn drawn(cx: &mut VisualTestContext) -> Vec<&'static str> {
    ["row-grip-0", "row-grip-1", "row-grip-2", "col-grip-0", "col-grip-1", "col-grip-2", "table-add-row", "table-add-col"]
        .into_iter()
        .filter(|s| cx.debug_bounds(s).is_some())
        .collect()
}

#[gpui::test]
fn a_cell_shows_its_own_rows_and_columns_grip(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open(cx, 100.);
    assert_eq!(drawn(cx), [""; 0], "nothing until the pointer comes");
    let p = cell(&ed, cx, 0, 1);
    to(cx, p);
    assert_eq!(drawn(cx), ["row-grip-0", "col-grip-1"]);
    let p = cell(&ed, cx, 1, 0);
    to(cx, p);
    assert_eq!(drawn(cx), ["row-grip-1", "col-grip-0"]);
    // Off the table: beside it, and on the paragraph above.
    let right = place(cx, "table-add-col-place");
    to(cx, point(right.right() + px(40.), right.center().y));
    assert_eq!(drawn(cx), [""; 0], "beside the table");
    to(cx, p);
    let above = ed.read_with(cx, |ed, _| ed.text_cache.borrow().get(&BlockId(1)).unwrap().rects_for(0..4)[0].center());
    to(cx, above);
    assert_eq!(drawn(cx), [""; 0], "above it");
}

/// From a cell to its grips, point by point: never without the grip it
/// goes to; there, only that one.
#[gpui::test]
fn a_grip_stays_on_the_way_to_it(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open(cx, 100.);
    let from = cell(&ed, cx, 1, 0);
    to(cx, from);
    let grip = place(cx, "row-grip-place-1");
    let mut x = from.x;
    while x > grip.center().x {
        to(cx, point(x, from.y));
        assert!(drawn(cx).contains(&"row-grip-1"), "at {x:?}");
        x -= px(1.);
    }
    assert_eq!(drawn(cx), ["row-grip-1"]);
    let from = cell(&ed, cx, 0, 1);
    to(cx, from);
    let grip = place(cx, "col-grip-place-1");
    let mut y = from.y;
    while y > grip.center().y {
        to(cx, point(from.x, y));
        assert!(drawn(cx).contains(&"col-grip-1"), "at {y:?}");
        y -= px(1.);
    }
    assert_eq!(drawn(cx), ["col-grip-1"]);
    // Along the gutter: the grip beside the pointer.
    let other = place(cx, "row-grip-place-2").center();
    to(cx, other);
    assert!(drawn(cx).contains(&"row-grip-2") && !drawn(cx).contains(&"row-grip-1"));
}

#[gpui::test]
fn the_plus_bars_show_at_the_last_row_and_column(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open(cx, 100.);
    let p = cell(&ed, cx, 1, 2);
    to(cx, p);
    assert_eq!(drawn(cx), ["row-grip-1", "col-grip-2", "table-add-col"]);
    let p = cell(&ed, cx, 2, 0);
    to(cx, p);
    assert_eq!(drawn(cx), ["row-grip-2", "col-grip-0", "table-add-row"]);
    let bar = place(cx, "table-add-row-place").center();
    to(cx, bar);
    assert_eq!(drawn(cx), ["table-add-row"], "over the bar itself");
    cx.simulate_click(bar, Modifiers::none());
    cx.run_until_parked();
    let rows = ed.read_with(cx, |ed, _| ed.core.table_at(1).unwrap().rows.len());
    assert_eq!(rows, 4, "and it adds a row");
}

/// While its menu is open a grip stays, wherever the pointer is.
#[gpui::test]
fn a_grip_stays_while_its_menu_is_open(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open(cx, 100.);
    let p = cell(&ed, cx, 1, 1);
    to(cx, p);
    let grip = place(cx, "row-grip-1").center();
    to(cx, grip);
    cx.simulate_mouse_down(grip, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(grip, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    assert!(ed.read_with(cx, |ed, _| ed.tables.menu.is_some()), "the menu is open");
    to(cx, point(px(900.), px(700.)));
    assert_eq!(drawn(cx), ["row-grip-1"]);
    ed.update(cx, |ed, cx| {
        ed.tables.menu = None;
        cx.notify();
    });
    cx.run_until_parked();
    assert_eq!(drawn(cx), [""; 0], "gone with its menu");
}

/// Scrolled sideways, the grips are still the ones of the cell under the
/// pointer.
#[gpui::test]
fn a_table_scrolled_sideways(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open(cx, 700.);
    let first = cell(&ed, cx, 1, 0);
    cx.simulate_event(gpui::ScrollEvent {
        position: first,
        delta: gpui::ScrollDelta::Pixels(point(px(-650.), px(0.))),
        ..Default::default()
    });
    cx.run_until_parked();
    let p = cell(&ed, cx, 1, 1);
    let col = place(cx, "col-grip-place-1");
    assert!(p.x < px(700.), "scrolled: {p:?}");
    to(cx, p);
    assert_eq!(drawn(cx), ["row-grip-1", "col-grip-1"]);
    let grip = place(cx, "col-grip-1");
    assert!(col.contains(&grip.center()));
}

/// Drawn again when the row or column changes, not on every move.
#[gpui::test]
fn moving_inside_a_cell_redraws_nothing(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open(cx, 100.);
    let p = cell(&ed, cx, 1, 1);
    let told = Rc::new(Cell::new(0));
    let n = told.clone();
    let _sub = cx.update(|_, cx| cx.observe(&ed, move |_, _| n.set(n.get() + 1)));
    to(cx, p);
    assert!(told.get() > 0, "came over a cell");
    told.set(0);
    for d in 1..10 {
        to(cx, point(p.x + px(d as f32), p.y));
    }
    assert_eq!(told.get(), 0);
}

/// A grip's menu: no format bar, and a grip pressed with the menu open
/// opens one that has the keys, so one Escape closes it.
#[gpui::test]
fn a_grips_menu_shows_no_format_bar_and_closes_on_escape(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open(cx, 100.);
    // Some text selected, with its bar, before the grip is pressed.
    cx.update(|window, cx| {
        let f = ed.read(cx).focus.clone();
        window.focus(&f, cx);
    });
    ed.update(cx, |ed, cx| {
        let at = |offset| learning_skills_core::Pos { block: BlockId(10), offset };
        ed.core.set_sel(learning_skills_core::Sel { anchor: at(0), caret: at(4) });
        cx.notify();
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("format-bar").is_some());
    let p = cell(&ed, cx, 0, 0);
    to(cx, p);
    ed.read_with(cx, |ed, _| ed.format_bar.frames.take());
    for _ in 0..2 {
        let g = place(cx, "row-grip-0").center();
        cx.simulate_click(g, Modifiers::none());
        cx.run_until_parked();
        assert!(ed.read_with(cx, |ed, _| ed.tables.menu.is_some()), "the menu is open");
    }
    assert!(!ed.read_with(cx, |ed, _| ed.format_bar.frames.take()).iter().any(|(bar, _)| *bar), "no bar");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(ed.read_with(cx, |ed, _| ed.tables.menu.is_none() && ed.core.cells.is_some()), "one Escape: only the menu closed");
}
