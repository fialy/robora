//! A quiet word in an empty block that has a type (the owner, 2026-12-23:
//! "quiet texts for blocks that have a type but empty, for example
//! headings"). Drawn only: never in the note's text, its Markdown or a copy.

use crate::editor::{Editor, render::HINT_IN};
use gpui::{Entity, TestAppContext, VisualTestContext};
use learning_skills_core::editor::{Pos, Sel};
use learning_skills_core::{Block, BlockId, BlockKind, Document, RichText};

const KINDS: [(u64, &str); 9] = [
    (1, "Heading 1"),
    (2, "Heading 2"),
    (3, "Heading 3"),
    (4, ""),
    (5, "List"),
    (6, "List"),
    (7, "Quote"),
    (8, "Code"),
    (9, ""),
];

fn kind(n: u64) -> BlockKind {
    match n {
        1..=3 => BlockKind::Heading { level: n as u8 },
        4 => BlockKind::Todo { done: false },
        5 => BlockKind::Bullet,
        6 => BlockKind::Ordered,
        7 => BlockKind::Quote,
        8 => BlockKind::Code { lang: None },
        _ => BlockKind::Text,
    }
}

/// Every kind empty, then a heading with words in it (id 10).
fn note() -> Document {
    let mut blocks: Vec<Block> = KINDS.iter().map(|(n, _)| Block::new(BlockId(*n), kind(*n))).collect();
    let mut full = Block::new(BlockId(10), BlockKind::Heading { level: 2 });
    full.text = RichText::plain("Waves");
    blocks.push(full);
    Document { blocks, ..Document::default() }
}

fn open(cx: &mut TestAppContext, doc: Document) -> (Entity<Editor>, &mut VisualTestContext) {
    cx.update(|cx| {
        crate::editor::init(cx);
        crate::design::text_field::init(cx);
    });
    HINT_IN.with_borrow_mut(|m| m.clear());
    let (ed, cx) = cx.add_window_view(|_, cx| Editor::with_doc(cx, doc));
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    (ed, cx)
}

fn hint(id: u64) -> Option<(String, f32)> {
    HINT_IN.with_borrow(|m| m.get(&BlockId(id)).cloned().flatten()).map(|(w, s, _)| (w, s))
}

fn hint_colour(id: u64) -> Option<gpui::Hsla> {
    HINT_IN.with_borrow(|m| m.get(&BlockId(id)).cloned().flatten()).map(|(_, _, c)| c)
}

fn caret_in(ed: &Entity<Editor>, id: u64, cx: &mut VisualTestContext) {
    ed.update_in(cx, |ed, window, cx| {
        window.focus(&ed.focus, cx);
        ed.core.sel = Some(Sel::caret(Pos { block: BlockId(id), offset: 0 }));
        cx.notify();
    });
    cx.run_until_parked();
}

/// Each kind its word, a heading's in its own size; a plain paragraph,
/// a to-do and a block with words in it, none. Headings and a code block show it
/// always; the others only with the caret in them (coordination for the
/// owner, 2026-12-23).
#[gpui::test]
fn each_typed_empty_block_shows_its_quiet_word(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open(cx, note());
    let always = |n: u64| n <= 3 || n == 8;
    for (n, word) in KINDS {
        let got = hint(n).map(|(w, _)| w);
        let want = (!word.is_empty() && always(n)).then(|| word.to_string());
        assert_eq!(got, want, "block {n}, no caret in it");
    }
    for (n, word) in KINDS {
        caret_in(&ed, n, cx);
        let got = hint(n).map(|(w, _)| w);
        let want = (!word.is_empty()).then(|| word.to_string());
        assert_eq!(got, want, "block {n}, the caret in it");
    }
    for level in 1..=3u8 {
        let size = crate::editor::text::TextSpec::heading(level, gpui::black()).size;
        assert_eq!(hint(level as u64).map(|(_, s)| s), Some(size), "Heading {level} in its own size");
    }
    assert_eq!(hint(10), None, "a block with words has none");
}

/// An empty to-do shows only its checkbox: no quiet word, with the caret
/// in it or without (the owner, 2026-12-24). The others keep theirs.
#[gpui::test]
fn an_empty_todo_shows_no_quiet_word(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open(cx, note());
    assert_eq!(hint(4), None, "without the caret");
    caret_in(&ed, 4, cx);
    assert_eq!(hint(4), None, "with the caret in it");
    assert_eq!(hint(1).map(|(w, _)| w).as_deref(), Some("Heading 1"));
    assert_eq!(hint(8).map(|(w, _)| w).as_deref(), Some("Code"));
    for (n, word) in [(5, "List"), (7, "Quote")] {
        caret_in(&ed, n, cx);
        assert_eq!(hint(n).map(|(w, _)| w).as_deref(), Some(word));
    }
}

/// Shown with the caret in it too; gone at the first character, back
/// when it's emptied.
#[gpui::test]
fn it_goes_at_the_first_character_and_comes_back_when_emptied(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open(cx, note());
    caret_in(&ed, 2, cx);
    assert_eq!(hint(2).map(|(w, _)| w).as_deref(), Some("Heading 2"), "shown with the caret in it");
    cx.simulate_input("W");
    cx.run_until_parked();
    assert_eq!(hint(2), None, "gone at the first character");
    cx.simulate_keystrokes("backspace");
    cx.run_until_parked();
    assert_eq!(hint(2).map(|(w, _)| w).as_deref(), Some("Heading 2"), "back when emptied");
}

/// Vim's block cursor sits on it, and moving along it moves nothing:
/// the word has no offsets of its own.
#[gpui::test]
fn the_vim_cursor_sits_before_it(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open(cx, note());
    caret_in(&ed, 5, cx);
    ed.update(cx, |ed, cx| ed.set_vim(true, false, cx));
    cx.run_until_parked();
    cx.simulate_keystrokes("l l");
    cx.run_until_parked();
    let at = ed.read_with(cx, |ed, _| ed.core.sel.map(|s| s.caret));
    assert_eq!(at, Some(Pos { block: BlockId(5), offset: 0 }));
    assert_eq!(hint(5).map(|(w, _)| w).as_deref(), Some("List"));
}

/// Never the note's text, its Markdown, or what ⌘A ⌘C copies.
#[gpui::test]
fn it_is_never_stored_written_or_copied(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open(cx, note());
    caret_in(&ed, 1, cx);
    let doc = ed.read_with(cx, |ed, _| ed.core.doc.clone());
    assert!(doc.blocks.iter().filter(|b| b.id != BlockId(10)).all(|b| b.text.text.is_empty()), "stored text");
    let md = learning_skills_core::format::markdown::to_markdown(&doc);
    cx.simulate_keystrokes("cmd-a cmd-c");
    let copied = cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default();
    for word in ["Heading 1", "Heading 2", "Heading 3", "To-do", "List", "Quote", "Code"] {
        assert!(!md.contains(word), "{word:?} in the Markdown: {md:?}");
        assert!(!copied.contains(word), "{word:?} copied: {copied:?}");
    }
}

/// A read-only view (an AI reply, a preview) has none; it's for writing.
/// An empty code block keeps its "Code", as before.
#[gpui::test]
fn a_read_only_view_shows_none_but_code(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    cx.update(|cx| crate::editor::init(cx));
    HINT_IN.with_borrow_mut(|m| m.clear());
    let blocks = note().blocks;
    let (_ed, cx) = cx.add_window_view(|_, cx| Editor::read_only(blocks, cx));
    cx.run_until_parked();
    for n in [1, 2, 3, 4, 5, 6, 7, 9] {
        assert_eq!(hint(n), None, "block {n}");
    }
    assert_eq!(hint(8).map(|(w, _)| w).as_deref(), Some("Code"));
}

/// A list item's word goes when the caret leaves it; a heading's stays.
#[gpui::test]
fn a_list_items_word_follows_the_caret(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open(cx, note());
    caret_in(&ed, 5, cx);
    assert_eq!(hint(5).map(|(w, _)| w).as_deref(), Some("List"));
    caret_in(&ed, 4, cx);
    assert_eq!(hint(5), None, "the caret left it");
    assert_eq!(hint(4), None, "a to-do has none");
    assert_eq!(hint(1).map(|(w, _)| w).as_deref(), Some("Heading 1"), "a heading's stays");
}

/// The words are in the quieter hint colour, not the muted one: quieter
/// than muted on the page, and still at least 2:1 on it, in every theme,
/// light and dark (a quote has no fill of its own: its ground is the page).
#[gpui::test]
fn the_word_is_quieter_than_muted_and_still_readable(cx: &mut TestAppContext) {
    use crate::design::color;
    use crate::theme::{self, Theme};
    let _look = crate::design::theme_tests::hold_look();
    let (was_t, was_d) = (theme::theme(), theme::dark());
    let (ed, cx) = open(cx, note());
    caret_in(&ed, 7, cx);
    assert_eq!(hint_colour(1), Some(color::hint()), "a heading's word");
    assert_eq!(hint_colour(7), Some(color::hint()), "a quote's word");
    let rgb = |c: gpui::Hsla| {
        let r = gpui::Rgba::from(c);
        let b = |x: f32| (x * 255.).round() as u32;
        (b(r.r) << 16) | (b(r.g) << 8) | b(r.b)
    };
    for t in Theme::ALL {
        for dark in [false, true] {
            theme::set_theme(t);
            theme::set_dark(dark);
            let (page, hint, muted) = (rgb(color::background()), rgb(color::hint()), rgb(color::muted_foreground()));
            assert_eq!(gpui::Rgba::from(color::hint()).a, 1., "{t:?} dark {dark}: opaque");
            let (h, m) = (crate::design::theme_tests::contrast(hint, page), crate::design::theme_tests::contrast(muted, page));
            println!("HINT {t:?} {}: hint #{hint:06x} {h:.2}:1, muted {m:.2}:1 on page #{page:06x}", if dark { "dark" } else { "light" });
            assert!(h >= 2.0, "{t:?} dark {dark}: {h:.2}");
            assert!(h < m, "{t:?} dark {dark}: quieter than muted");
        }
    }
    theme::set_theme(was_t);
    theme::set_dark(was_d);
}
