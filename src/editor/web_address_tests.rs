//! A web address written out in a note is drawn and opened as a link; the
//! note itself doesn't change.

use super::Editor;
use super::text::{TextSpec, build_runs};
use gpui::{Entity, Modifiers, MouseButton, Pixels, Point, TestAppContext, VisualTestContext, point, px};
use learning_skills_core::{Block, BlockId, BlockKind, Document, RichText, Table};

const URL: &str = "https://a.example/x";
const TEXT: BlockId = BlockId(1);
const ALONE: BlockId = BlockId(2);
const CODE: BlockId = BlockId(3);
const INLINE: BlockId = BlockId(4);
const CELL: BlockId = BlockId(50);

fn block(id: BlockId, kind: BlockKind, text: &str) -> Block {
    let mut b = Block::new(id, kind);
    b.text = RichText::plain(text);
    b
}

fn note() -> Document {
    let mut inline = block(INLINE, BlockKind::Text, URL);
    inline.text.update_marks(0..URL.len(), |m| m.code = true);
    let mut t = Table::empty(2, 2);
    t.rows[0][0].id = CELL;
    t.rows[0][0].text = RichText::plain(URL);
    Document {
        blocks: vec![
            block(TEXT, BlockKind::Text, &format!("Go to {URL}. Then on.")),
            block(ALONE, BlockKind::Text, URL),
            block(CODE, BlockKind::Code { lang: None }, URL),
            inline,
            Block::new(BlockId(5), BlockKind::Table(t)),
            block(BlockId(6), BlockKind::Text, "The end."),
        ],
        ..Document::default()
    }
}

fn open(cx: &mut TestAppContext) -> (Entity<Editor>, &mut VisualTestContext) {
    cx.update(|cx| {
        crate::editor::init(cx);
        crate::design::text_field::init(cx);
    });
    let (ed, cx) = cx.add_window_view(|_, cx| Editor::with_doc(cx, note()));
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    (ed, cx)
}

/// The middle of the character at `at` of `block`.
fn on(ed: &Entity<Editor>, block: BlockId, at: usize, cx: &mut VisualTestContext) -> Point<Pixels> {
    ed.read_with(cx, |ed, _| ed.text_cache.borrow().get(&block).expect("laid out").rects_for(at..at + 1)[0].center())
}

fn hovered(ed: &Entity<Editor>, p: Point<Pixels>, cx: &mut VisualTestContext) -> Option<String> {
    cx.simulate_mouse_move(p, None, Modifiers::none());
    cx.run_until_parked();
    ed.read_with(cx, |ed, _| ed.link_hover.clone().map(|(u, _)| u))
}

/// What a click at `p` opens.
fn click(p: Point<Pixels>, cx: &mut VisualTestContext) -> Option<String> {
    cx.update(|_, cx| cx.open_url("nothing"));
    cx.simulate_click(p, Modifiers::none());
    cx.run_until_parked();
    cx.opened_url().filter(|u| u != "nothing")
}

#[gpui::test]
fn an_address_is_hovered_and_opened(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open(cx);
    let before = ed.read_with(cx, |ed, _| (ed.core.doc.blocks.clone(), ed.core.revision()));
    let last = URL.len() - 1;
    for (b, at) in [(TEXT, 6), (TEXT, 6 + last), (ALONE, 0), (ALONE, last), (CELL, 4)] {
        let p = on(&ed, b, at, cx);
        assert_eq!(hovered(&ed, p, cx).as_deref(), Some(URL), "{b:?} {at}");
        assert_eq!(click(p, cx).as_deref(), Some(URL), "{b:?} {at}");
    }
    // Beside it: the word before, the full stop, code.
    for (b, at) in [(TEXT, 1), (TEXT, 6 + URL.len()), (TEXT, 10 + URL.len()), (CODE, 4), (INLINE, 4)] {
        let p = on(&ed, b, at, cx);
        assert_eq!(hovered(&ed, p, cx), None, "{b:?} {at}");
        assert_eq!(click(p, cx), None, "{b:?} {at}");
    }
    let after = ed.read_with(cx, |ed, _| (ed.core.doc.blocks.clone(), ed.core.revision()));
    assert_eq!(before, after, "the note is as it was");
}

/// The empty space after a line that ends in an address puts the caret at
/// its end, to type on.
#[gpui::test]
fn a_click_after_the_address_only_puts_the_caret_there(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open(cx);
    let p = on(&ed, ALONE, URL.len() - 1, cx) + point(px(60.), px(0.));
    assert_eq!(hovered(&ed, p, cx), None);
    assert_eq!(click(p, cx), None);
    let caret = ed.read_with(cx, |ed, _| ed.core.sel.unwrap().caret);
    assert_eq!((caret.block, caret.offset), (ALONE, URL.len()));
}

/// Its menu: Open and Copy Link Address, with the address selected. There's
/// no link to edit or remove.
#[gpui::test]
fn an_address_has_the_links_menu(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open(cx);
    let p = on(&ed, TEXT, 10, cx);
    let right_click = |cx: &mut VisualTestContext| {
        cx.simulate_mouse_down(p, MouseButton::Right, Modifiers::none());
        cx.simulate_mouse_up(p, MouseButton::Right, Modifiers::none());
        cx.run_until_parked();
    };
    right_click(cx);
    let s = ed.read_with(cx, |ed, _| ed.core.sel.unwrap());
    assert_eq!((s.anchor.offset, s.caret.offset), (6, 6 + URL.len()));
    for id in ["ctx-link-open-tab", "ctx-link-edit", "ctx-link-remove"] {
        assert!(cx.debug_bounds(id).is_none(), "{id}");
    }
    let copy = cx.debug_bounds("ctx-link-copy").expect("Copy Link Address").center();
    cx.simulate_click(copy, Modifiers::none());
    assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()).as_deref(), Some(URL));
    right_click(cx);
    let open = cx.debug_bounds("ctx-link-open").expect("Open").center();
    assert_eq!(click(open, cx).as_deref(), Some(URL));
}

/// Drawn with a link's line, only the address; the text and its other
/// looks are the same. Not in a code block, nor in a text field.
#[test]
fn an_address_is_underlined_as_a_link() {
    let mut t = RichText::plain(format!("Go to {URL}. On"));
    t.update_marks(14..16, |m| m.bold = true);
    let line = Some(crate::design::color::link_underline());
    let lined = |spec: &TextSpec| -> Vec<(usize, bool, bool)> {
        build_runs(&t, spec).iter().map(|r| (r.len, r.font.weight == gpui::FontWeight::BOLD, r.underline.as_ref().is_some_and(|u| u.color == line))).collect()
    };
    let body = TextSpec::body(gpui::black());
    assert_eq!(lined(&body), [(6, false, false), (8, false, true), (2, true, true), (URL.len() - 10, false, true), (4, false, false)]);
    assert!(lined(&TextSpec::heading(1, gpui::black())).iter().any(|r| r.2), "in a heading too");
    assert!(lined(&TextSpec::mono(gpui::black())).iter().all(|r| !r.2), "not in a code block");
    assert!(lined(&TextSpec { web: false, ..body }).iter().all(|r| !r.2), "nor in a text field");
    assert!(include_str!("../design/text_field.rs").contains("web: false,"));
}

/// The spelling isn't checked in an address (nor in a link).
#[test]
fn an_address_is_not_spelling_checked() {
    let t = RichText::plain(format!("Go to {URL}. On"));
    assert_eq!(super::spell::skipped(&t), vec![6..6 + URL.len()]);
}
