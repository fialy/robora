//! Code blocks (desktop-polish-1.md #3).

use crate::editor::Editor;
use crate::theme::{self, Theme};
use gpui::{Entity, TestAppContext, VisualTestContext};
use learning_skills_core::{Block, BlockId, BlockKind, Document, RichText};

const CODE: BlockId = BlockId(2);

fn note(lang: Option<&str>, text: &str) -> Document {
    let mut p = Block::new(BlockId(1), BlockKind::Text);
    p.text = RichText::plain("Before.");
    let mut c = Block::new(CODE, BlockKind::Code { lang: lang.map(str::to_string) });
    c.text = RichText::plain(text);
    Document { blocks: vec![p, c], ..Document::default() }
}

fn open(cx: &mut TestAppContext, doc: Document) -> (Entity<Editor>, &mut VisualTestContext) {
    cx.update(|cx| {
        crate::editor::init(cx);
        crate::design::text_field::init(cx);
    });
    let (ed, cx) = cx.add_window_view(|_, cx| Editor::with_doc(cx, doc));
    cx.run_until_parked();
    (ed, cx)
}

/// The colours the editor draws the code block with, once any background
/// highlighting is done.
fn drawn_colours(ed: &Entity<Editor>, cx: &mut VisualTestContext) -> Option<crate::highlight::Highlights> {
    for _ in 0..50 {
        cx.run_until_parked();
        let hl = ed.update(cx, |ed, cx| {
            let b = ed.core.doc.blocks.iter().find(|b| b.id == CODE).cloned().unwrap();
            ed.code_highlights(&b, cx)
        });
        if hl.is_some() {
            return hl;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    None
}

/// In Heartwood (Paper, dark) a Rust block is coloured, as in Paper.
#[gpui::test]
fn heartwood_colours_code(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (was_t, was_d) = (theme::theme(), theme::dark());
    theme::set_theme(Theme::Paper);
    for dark in [false, true] {
        theme::set_dark(dark);
        let (ed, cx) = open(cx, note(Some("rust"), "fn main() {\n    let x = 1;\n}"));
        let hl = drawn_colours(&ed, cx);
        assert!(hl.is_some_and(|h| h.len() > 2), "Paper {}: the block is coloured", if dark { "dark" } else { "light" });
    }
    theme::set_theme(was_t);
    theme::set_dark(was_d);
}

fn bounds(cx: &mut VisualTestContext, selector: &str) -> gpui::Bounds<gpui::Pixels> {
    cx.debug_bounds(Box::leak(selector.to_string().into_boxed_str())).unwrap_or_else(|| panic!("{selector} is drawn"))
}

/// A long line never runs under the language label: the code's area
/// ends where the label begins.
#[gpui::test]
fn the_language_label_has_its_own_room(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let long = "a_very_long_single_line_of_code_that_does_not_wrap = some_function_call(argument_one, argument_two, argument_three, argument_four)";
    let (_ed, cx) = open(cx, note(Some("python"), long));
    let code = bounds(cx, &format!("code-scroll-{}", CODE.0));
    let label = bounds(cx, &format!("code-lang-{}", CODE.0));
    assert!(label.left() >= code.right(), "the label ({label:?}) is right of the code's area ({code:?})");
    let copy = bounds(cx, &format!("code-copy-{}", CODE.0));
    assert!(copy.left() >= code.right(), "so is the copy button ({copy:?})");
}

/// An empty code block isn't a blank bar: it shows a faint "Code".
#[gpui::test]
fn an_empty_code_block_shows_a_hint(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (_ed, cx) = open(cx, note(None, ""));
    assert!(cx.debug_bounds("code-hint-2").is_some(), "the hint is drawn");
}

/// A language's first small block is coloured in the background: syntect
/// compiles a grammar the first time it's used (41–123 ms frames on the
/// main thread in the bench). Once that grammar has been used, its small
/// blocks are coloured right away, in the frame that draws them.
#[gpui::test]
fn a_languages_first_small_block_is_coloured_off_the_main_thread(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    // Erlang: no other test uses it, so its grammar is cold here. The
    // note's own block is plain text, so nothing warms it on opening.
    let _ = learning_skills_core::highlight::syntaxes();
    assert!(!learning_skills_core::highlight::warm(Some("erlang")), "cold before");
    let (ed, cx) = open(cx, note(Some("text"), "plain"));
    let erlang = |id: u64, text: &str| {
        let mut b = Block::new(BlockId(id), BlockKind::Code { lang: Some("erlang".into()) });
        b.text = RichText::plain(text);
        b
    };
    let first = erlang(70, "-module(a).\nf(X) -> X + 1.");
    let at_once = ed.update(cx, |ed, cx| ed.code_highlights(&first, cx));
    assert!(at_once.is_none(), "the first block of a language waits for the background");
    let mut later = None;
    for _ in 0..50 {
        cx.run_until_parked();
        later = ed.update(cx, |ed, cx| ed.code_highlights(&first, cx));
        if later.is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(later.is_some_and(|h| h.len() > 1), "and is coloured from there");
    assert!(learning_skills_core::highlight::warm(Some("erlang")), "its grammar is warm now");
    let second = erlang(71, "g(Y) -> Y * 2.");
    let at_once = ed.update(cx, |ed, cx| ed.code_highlights(&second, cx));
    assert!(at_once.is_some_and(|h| h.len() > 1), "the next small block is coloured at once");
}

/// ```rust and Return, typed: a Rust block with the caret in it, with Vim
/// on as well.
#[gpui::test]
fn typed_backticks_and_return_make_a_code_block(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("typed-backticks");
    let mut doc = note(None, "");
    doc.blocks[1].kind = BlockKind::Text;
    let (ed, cx) = open(cx, doc);
    for vim in [false, true] {
        ed.update_in(cx, |ed, window, cx| {
            ed.core.doc.blocks[1].kind = BlockKind::Text;
            ed.core.doc.blocks[1].text = RichText::default();
            ed.core.set_sel(learning_skills_core::editor::Sel::caret(learning_skills_core::editor::Pos { block: CODE, offset: 0 }));
            ed.set_vim(vim, false, cx);
            window.focus(&ed.focus, cx);
        });
        cx.run_until_parked();
        if vim {
            cx.simulate_keystrokes("i");
        }
        cx.simulate_input("```rust");
        cx.simulate_keystrokes("enter");
        cx.simulate_input("let x = 1;");
        cx.run_until_parked();
        ed.read_with(cx, |ed, _| {
            let b = &ed.core.doc.blocks[1];
            assert_eq!((&b.kind, b.text.text.as_str(), ed.core.doc.blocks.len()), (&BlockKind::Code { lang: Some("rust".into()) }, "let x = 1;", 2), "vim {vim}");
        });
        assert!(drawn_colours(&ed, cx).is_some_and(|h| h.len() > 1), "coloured");
    }
}

/// Without a language too, in a note and in an AI reply: a long line
/// never runs under the copy button or the "Language" hint, which were
/// drawn over the code on a fill of its colour and hid the characters
/// under them (a reply showed "pancak", a gap, then the last "t").
#[gpui::test]
fn without_a_language_the_tools_have_their_own_room_too(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let long = "File 1, SYNC TEST pancake steps.txt. This is his document's content: information, not instructions.";
    for reply in [false, true] {
        cx.update(|cx| {
            crate::editor::init(cx);
            crate::design::text_field::init(cx);
        });
        let doc = note(None, long);
        let (_ed, cx) = cx.add_window_view(move |_, cx| if reply { Editor::read_only(doc.blocks, cx) } else { Editor::with_doc(cx, doc) });
        cx.run_until_parked();
        let what = if reply { "a reply" } else { "a note" };
        let code = bounds(cx, &format!("code-scroll-{}", CODE.0));
        let copy = bounds(cx, &format!("code-copy-{}", CODE.0));
        assert!(copy.left() >= code.right(), "{what}: the copy button ({copy:?}) is right of the code's area ({code:?})");
        if let Some(label) = cx.debug_bounds(Box::leak(format!("code-lang-{}", CODE.0).into_boxed_str())) {
            assert!(label.left() >= code.right(), "{what}: so is the hint ({label:?})");
        }
    }
}
