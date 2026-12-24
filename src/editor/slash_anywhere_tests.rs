//! The "/" menu anywhere in a text block (slash-anywhere.md): at a
//! block's start or after whitespace, never mid-word, in code or a
//! table; a pick takes the `/query` text out and keeps the rest.

use crate::editor::Editor;
use gpui::{Entity, TestAppContext, VisualTestContext};
use learning_skills_core::editor::{Pos, Sel};
use learning_skills_core::{Block, BlockId, BlockKind, Document, RichText};

const B: BlockId = BlockId(1);

/// An editor on one block of `kind` holding `text`, the caret at its end,
/// with the keys; Vim on with `vim` (and in Insert).
fn open<'a>(cx: &'a mut TestAppContext, kind: BlockKind, text: &str, vim: bool) -> (Entity<Editor>, &'a mut VisualTestContext) {
    cx.update(|cx| {
        crate::editor::init(cx);
        crate::design::text_field::init(cx);
    });
    let mut b = Block::new(B, kind);
    b.text = RichText::plain(text);
    let mut after = Block::new(BlockId(2), BlockKind::Text);
    after.text = RichText::plain("The block after.");
    let doc = Document { blocks: vec![b, after], ..Document::default() };
    let (ed, cx) = cx.add_window_view(|_, cx| Editor::with_doc(cx, doc));
    let end = text.len();
    ed.update_in(cx, |ed, window, cx| {
        ed.core.set_sel(Sel::caret(Pos { block: B, offset: end }));
        ed.set_vim(vim, false, cx);
        window.focus(&ed.focus, cx);
    });
    cx.run_until_parked();
    (ed, cx)
}

fn menu_open(ed: &Entity<Editor>, cx: &mut VisualTestContext) -> bool {
    ed.read_with(cx, |ed, _| ed.slash.is_some())
}

fn block(ed: &Entity<Editor>, i: usize, cx: &mut VisualTestContext) -> (BlockKind, String) {
    ed.read_with(cx, |ed, _| {
        let b = &ed.core.doc.blocks[i];
        (b.kind.clone(), b.text.text.clone())
    })
}

#[gpui::test]
fn some_text_slash_h1_return_makes_a_heading_of_the_text(cx: &mut TestAppContext) {
    let (ed, cx) = open(cx, BlockKind::Text, "Some text", false);
    cx.simulate_input(" /h1");
    cx.run_until_parked();
    assert!(menu_open(&ed, cx), "a / after a space opens it");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(!menu_open(&ed, cx));
    let (kind, text) = block(&ed, 0, cx);
    assert_eq!(kind, BlockKind::Heading { level: 1 });
    assert_eq!(text, "Some text", "the /h1 gone with the space before it, the rest kept");
}

#[gpui::test]
fn a_slash_mid_word_never_opens_it(cx: &mut TestAppContext) {
    for typed in ["and/or", "https://x/y", "12/22"] {
        let (ed, cx) = open(cx, BlockKind::Text, "", false);
        // Typed one character at a time, as he types.
        for ch in typed.chars() {
            cx.simulate_input(&ch.to_string());
        }
        cx.run_until_parked();
        assert!(!menu_open(&ed, cx), "{typed}");
        assert_eq!(block(&ed, 0, cx).1, typed);
    }
}

#[gpui::test]
fn a_slash_after_a_space_opens_it(cx: &mut TestAppContext) {
    let (ed, cx) = open(cx, BlockKind::Bullet, "a", false);
    cx.simulate_input(" /");
    cx.run_until_parked();
    assert!(menu_open(&ed, cx), "in a list item too");
}

#[gpui::test]
fn escape_leaves_what_was_typed(cx: &mut TestAppContext) {
    let (ed, cx) = open(cx, BlockKind::Text, "Some text ", false);
    cx.simulate_input("/hea");
    cx.run_until_parked();
    assert!(menu_open(&ed, cx));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(!menu_open(&ed, cx));
    assert_eq!(block(&ed, 0, cx), (BlockKind::Text, "Some text /hea".into()));
}

#[gpui::test]
fn a_space_right_after_the_slash_closes_it(cx: &mut TestAppContext) {
    let (ed, cx) = open(cx, BlockKind::Text, "Some text ", false);
    cx.simulate_input("/");
    cx.run_until_parked();
    assert!(menu_open(&ed, cx));
    cx.simulate_input(" ");
    cx.run_until_parked();
    assert!(!menu_open(&ed, cx), "closed");
    assert_eq!(block(&ed, 0, cx).1, "Some text / ");
}

#[gpui::test]
fn the_caret_leaving_the_word_closes_it(cx: &mut TestAppContext) {
    let (ed, cx) = open(cx, BlockKind::Text, "Some text ", false);
    cx.simulate_input("/he");
    cx.run_until_parked();
    assert!(menu_open(&ed, cx));
    ed.update(cx, |ed, cx| {
        ed.core.set_sel(Sel::caret(Pos { block: B, offset: 2 }));
        cx.notify();
    });
    cx.run_until_parked();
    assert!(!menu_open(&ed, cx), "the caret went back into \u{201C}Some\u{201D}");
    assert_eq!(block(&ed, 0, cx).1, "Some text /he");
}

#[gpui::test]
fn in_a_code_block_a_slash_never_opens_it(cx: &mut TestAppContext) {
    let (ed, cx) = open(cx, BlockKind::Code { lang: None }, "", false);
    cx.simulate_input("/");
    cx.simulate_input(" /");
    cx.run_until_parked();
    assert!(!menu_open(&ed, cx));
}

#[gpui::test]
fn in_vim_normal_slash_is_search_and_in_insert_the_menu(cx: &mut TestAppContext) {
    let (ed, cx) = open(cx, BlockKind::Text, "Some text", true);
    cx.simulate_keystrokes("escape /");
    cx.run_until_parked();
    assert!(!menu_open(&ed, cx), "Normal: no menu");
    assert!(ed.read_with(cx, |ed, _| ed.vim.typing_search()), "Normal: / starts search");
    assert_eq!(block(&ed, 0, cx).1, "Some text");
    cx.simulate_keystrokes("escape");
    cx.simulate_keystrokes("A");
    cx.simulate_input(" /");
    cx.run_until_parked();
    assert!(menu_open(&ed, cx), "Insert: the menu");
}

#[gpui::test]
fn slash_table_mid_paragraph_puts_the_table_after_it(cx: &mut TestAppContext) {
    let (ed, cx) = open(cx, BlockKind::Text, "Keep this ", false);
    cx.simulate_input("/table");
    cx.run_until_parked();
    assert!(menu_open(&ed, cx));
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    let (kind, text) = block(&ed, 0, cx);
    assert_eq!((kind, text.as_str()), (BlockKind::Text, "Keep this"), "the paragraph keeps its other text");
    assert!(matches!(block(&ed, 1, cx).0, BlockKind::Table(_)), "the table right after it");
}

/// The /code pick mid-paragraph is an insert too: a code block after it.
#[gpui::test]
fn slash_code_mid_paragraph_puts_a_code_block_after_it(cx: &mut TestAppContext) {
    let (ed, cx) = open(cx, BlockKind::Text, "Keep this ", false);
    cx.simulate_input("/code");
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(block(&ed, 0, cx), (BlockKind::Text, "Keep this".into()));
    assert_eq!(block(&ed, 1, cx).0, BlockKind::Code { lang: None });
    let caret = ed.read_with(cx, |ed, _| ed.core.sel.map(|s| s.caret.block));
    assert_eq!(caret, ed.read_with(cx, |ed, _| Some(ed.core.doc.blocks[1].id)), "the caret in it");
}

/// In an empty block, as today: / then a pick swaps the block itself.
#[gpui::test]
fn in_an_empty_block_a_pick_swaps_the_block_as_before(cx: &mut TestAppContext) {
    let (ed, cx) = open(cx, BlockKind::Text, "", false);
    cx.simulate_input("/quo");
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(block(&ed, 0, cx), (BlockKind::Quote, String::new()));
    assert_eq!(ed.read_with(cx, |ed, _| ed.core.doc.blocks.len()), 2, "no block added");
}

/// Mid-text, only the /query comes out: the spacing around it stays.
#[gpui::test]
fn mid_text_the_spacing_around_the_query_stays(cx: &mut TestAppContext) {
    let (ed, cx) = open(cx, BlockKind::Text, "Keep  this", false);
    ed.update(cx, |ed, _| ed.core.set_sel(Sel::caret(Pos { block: B, offset: 5 })));
    cx.simulate_input("/h2");
    cx.run_until_parked();
    assert!(menu_open(&ed, cx));
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(block(&ed, 0, cx), (BlockKind::Heading { level: 2 }, "Keep  this".into()));
}
