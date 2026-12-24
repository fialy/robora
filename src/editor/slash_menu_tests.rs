//! The "/" menu floats over the note (desktop-polish-1.md #0).

use crate::editor::{Editor, SlashState};
use gpui::{Entity, TestAppContext, VisualTestContext};
use learning_skills_core::{Block, BlockId, BlockKind, Document, RichText};

fn note() -> Document {
    let mut a = Block::new(BlockId(1), BlockKind::Text);
    a.text = RichText::plain("/");
    let mut b = Block::new(BlockId(2), BlockKind::Text);
    b.text = RichText::plain("The block after.");
    Document { blocks: vec![a, b], ..Document::default() }
}

fn open(cx: &mut TestAppContext, h: f32) -> (Entity<Editor>, &mut VisualTestContext) {
    cx.update(|cx| {
        crate::editor::init(cx);
        crate::design::text_field::init(cx);
    });
    let (ed, cx) = cx.add_window_view(|_, cx| Editor::with_doc(cx, note()));
    cx.simulate_resize(gpui::size(gpui::px(700.), gpui::px(h)));
    cx.run_until_parked();
    (ed, cx)
}

fn show_menu(ed: &Entity<Editor>, cx: &mut VisualTestContext) {
    ed.update(cx, |ed, cx| {
        ed.slash = Some(SlashState { block_id: BlockId(1), query: String::new(), cursor: 0, max_h: crate::editor::slash::MAX_H, at: None, scroll: Default::default() });
        cx.notify();
    });
    cx.run_until_parked();
}

fn bounds(cx: &mut VisualTestContext, s: &'static str) -> gpui::Bounds<gpui::Pixels> {
    cx.debug_bounds(s).unwrap_or_else(|| panic!("{s} is drawn"))
}

/// Opening the menu moves nothing: the next block stays where it was.
#[gpui::test]
fn the_menu_doesnt_push_the_note_down(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open(cx, 700.);
    let before = bounds(cx, "editor-row-2").top();
    show_menu(&ed, cx);
    let menu = bounds(cx, "slash-menu");
    assert_eq!(bounds(cx, "editor-row-2").top(), before, "the block after stays put");
    assert!(menu.bottom() > bounds(cx, "editor-row-1").bottom(), "the menu is below the line, over the note");
}

/// In a short window the menu stays inside it, and scrolls.
#[gpui::test]
fn the_menu_stays_in_a_short_window(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open(cx, 260.);
    show_menu(&ed, cx);
    let menu = bounds(cx, "slash-menu");
    let window = cx.update(|window, _| window.viewport_size());
    assert!(menu.top() >= gpui::px(0.) && menu.bottom() <= window.height, "inside the window: {menu:?} in {window:?}");
}

/// Near the window's bottom the menu opens above the line, not over it.
#[gpui::test]
fn near_the_bottom_the_menu_opens_above(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let mut doc = note();
    // Lines before it, so the "/" block sits low in a 500pt window.
    let fill: Vec<Block> = (10..22)
        .map(|i| {
            let mut b = Block::new(BlockId(i), BlockKind::Text);
            b.text = RichText::plain("A line before.");
            b
        })
        .collect();
    doc.blocks.splice(0..0, fill);
    cx.update(|cx| {
        crate::editor::init(cx);
        crate::design::text_field::init(cx);
    });
    let (ed, cx) = cx.add_window_view(|_, cx| Editor::with_doc(cx, doc));
    cx.simulate_resize(gpui::size(gpui::px(700.), gpui::px(500.)));
    cx.run_until_parked();
    let line = bounds(cx, "editor-row-13");
    assert!(line.bottom() > gpui::px(330.), "the \"/\" line is low: {line:?}");
    show_menu(&ed, cx);
    let menu = bounds(cx, "slash-menu");
    let window = cx.update(|window, _| window.viewport_size());
    // Above the text (the row's bounds start at the block's top margin).
    let text_top = ed.read_with(cx, |ed, _| ed.text_cache.borrow().get(&BlockId(1)).expect("the line is laid out").bounds.top());
    assert!(menu.bottom() <= text_top, "above the line: menu {menu:?}, text from {text_top:?}");
    assert!(menu.top() >= gpui::px(0.) && menu.bottom() <= window.height, "inside the window: {menu:?}");
}

/// Moving down a menu that scrolls keeps the lit row in view.
#[gpui::test]
fn the_lit_row_stays_in_view(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open(cx, 180.);
    show_menu(&ed, cx);
    let last = crate::editor::slash::filter("").len() - 1;
    ed.update(cx, |ed, cx| {
        ed.slash.as_mut().unwrap().cursor = last;
        cx.notify();
    });
    cx.run_until_parked();
    let menu = bounds(cx, "slash-menu");
    let row = cx.debug_bounds(Box::leak(format!("slash-item-{last}").into_boxed_str())).expect("the lit row is drawn");
    assert!(row.top() >= menu.top() && row.bottom() <= menu.bottom(), "the lit row {row:?} is inside the menu {menu:?}");
}

/// A click on a row picks it, as Return does: the block becomes a quote
/// and the menu closes. The pointer over a row lights it.
#[gpui::test]
fn clicking_a_row_picks_it(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open(cx, 700.);
    show_menu(&ed, cx);
    let quote = crate::editor::slash::filter("").iter().position(|i| i.label == "Quote").unwrap();
    let at = cx.debug_bounds(Box::leak(format!("slash-item-{quote}").into_boxed_str())).expect("the row is drawn").center();
    cx.simulate_mouse_move(at, None, gpui::Modifiers::none());
    cx.run_until_parked();
    assert_eq!(ed.read_with(cx, |ed, _| ed.slash.as_ref().map(|s| s.cursor)), Some(quote), "the pointer lights the row");
    cx.simulate_click(at, gpui::Modifiers::none());
    cx.run_until_parked();
    ed.read_with(cx, |ed, _| {
        assert!(ed.slash.is_none(), "the menu closes");
        assert_eq!(ed.core.doc.blocks[0].kind, BlockKind::Quote, "the block is a quote");
    });
}
