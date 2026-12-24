//! Undo and Redo in the editor's right-click menu (`undo-in-menus.md`):
//! the same history step as ⌘Z and ⇧⌘Z, greyed with nothing to do, and
//! not in a read-only view.

use crate::editor::Editor;
use gpui::{Entity, Modifiers, MouseButton, TestAppContext, VisualTestContext};
use learning_skills_core::{Block, BlockId, BlockKind, Document, Pos, RichText, Sel};

const P: BlockId = BlockId(1);
const WORDS: &str = "Some quiet words";

fn note() -> Document {
    let mut b = Block::new(P, BlockKind::Text);
    b.text = RichText::plain(WORDS);
    Document { blocks: vec![b], ..Document::default() }
}

fn open(cx: &mut TestAppContext) -> (Entity<Editor>, &mut VisualTestContext) {
    cx.update(|cx| {
        crate::editor::init(cx);
        crate::design::text_field::init(cx);
    });
    let (ed, cx) = cx.add_window_view(|_, cx| Editor::with_doc(cx, note()));
    cx.update(|window, _| window.activate_window());
    ed.update_in(cx, |ed, window, cx| {
        ed.core.set_sel(Sel::caret(Pos { block: P, offset: WORDS.len() }));
        window.focus(&ed.focus, cx);
    });
    cx.run_until_parked();
    (ed, cx)
}

fn text(ed: &Entity<Editor>, cx: &mut VisualTestContext) -> String {
    ed.read_with(cx, |ed, _| ed.core.doc.blocks[0].text.text.clone())
}

fn caret(ed: &Entity<Editor>, cx: &mut VisualTestContext) -> Option<Sel> {
    ed.read_with(cx, |ed, _| ed.core.sel)
}

/// A right-click on the paragraph's first word, the menu open.
fn menu(ed: &Entity<Editor>, cx: &mut VisualTestContext) {
    let p = ed.read_with(cx, |ed, _| ed.text_cache.borrow().get(&P).expect("laid out").rects_for(0..2)[0].center());
    cx.simulate_mouse_move(p, None, Modifiers::none());
    cx.simulate_mouse_down(p, MouseButton::Right, Modifiers::none());
    cx.simulate_mouse_up(p, MouseButton::Right, Modifiers::none());
    cx.run_until_parked();
}

fn click(cx: &mut VisualTestContext, what: &'static str) {
    let b = cx.debug_bounds(what).unwrap_or_else(|| panic!("{what} is drawn"));
    cx.simulate_mouse_move(b.center(), None, Modifiers::none());
    cx.simulate_click(b.center(), Modifiers::none());
    cx.run_until_parked();
}

/// 1 (right-click): "abc" typed, Undo takes it back, Redo brings it again.
#[gpui::test]
fn undo_and_redo_in_the_right_click_menu(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open(cx);
    cx.simulate_input("abc");
    assert_eq!(text(&ed, cx), format!("{WORDS}abc"));
    menu(&ed, cx);
    let (undo, cut) = (cx.debug_bounds("ctx-undo").expect("Undo"), cx.debug_bounds("ctx-cut").expect("Cut"));
    assert!(undo.origin.y < cut.origin.y, "above Cut");
    click(cx, "ctx-undo");
    assert_eq!(text(&ed, cx), WORDS, "as before");
    assert!(cx.debug_bounds("ctx-undo").is_none(), "the menu closed");
    menu(&ed, cx);
    click(cx, "ctx-redo");
    assert_eq!(text(&ed, cx), format!("{WORDS}abc"), "back");
}

/// 2 (right-click): nothing typed, both greyed: a click does nothing and
/// the menu stays.
#[gpui::test]
fn with_nothing_to_undo_both_are_greyed(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open(cx);
    menu(&ed, cx);
    for item in ["ctx-undo", "ctx-redo"] {
        click(cx, item);
        assert_eq!(text(&ed, cx), WORDS);
        assert!(cx.debug_bounds(item).is_some(), "{item} greyed: the menu stays");
    }
}

/// 3. Right-click › Undo does what ⌘Z does: the same text, the same caret.
#[gpui::test]
fn the_menu_s_undo_is_cmd_z(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let after = |by_menu: bool, cx: &mut TestAppContext| {
        let (ed, cx) = open(cx);
        cx.simulate_input("one");
        cx.simulate_keystrokes("enter");
        cx.simulate_input("two");
        if by_menu {
            menu(&ed, cx);
            click(cx, "ctx-undo");
        } else {
            cx.simulate_keystrokes("cmd-z");
        }
        let blocks: Vec<String> = ed.read_with(cx, |ed, _| ed.core.doc.blocks.iter().map(|b| b.text.text.clone()).collect());
        (blocks, caret(&ed, cx).map(|s| s.caret.offset))
    };
    let keys = after(false, cx);
    let menu_ = after(true, cx);
    assert_eq!(menu_, keys);
}

/// 5. A read-only view (the AI panel's messages, the link preview) has
/// neither.
#[gpui::test]
fn a_read_only_view_has_no_undo(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    cx.update(|cx| {
        crate::editor::init(cx);
        crate::design::text_field::init(cx);
    });
    let (ed, cx) = cx.add_window_view(|_, cx| {
        let mut e = Editor::preview(cx);
        e.set_blocks(note().blocks, cx);
        e
    });
    cx.run_until_parked();
    menu(&ed, cx);
    assert!(cx.debug_bounds("ctx-undo").is_none() && cx.debug_bounds("ctx-redo").is_none());
}
