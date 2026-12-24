//! The same note open in two places (docs/design/windows.md §2): after
//! an edit in one, the other adopts its core — the body, the undo steps
//! and the revision — and keeps its own selection.

use super::*;
use crate::format::markdown::{from_markdown, to_markdown};

fn core_with(md: &str) -> Core {
    Core::new(Document { blocks: from_markdown(md), ..Document::default() })
}

fn md(c: &Core) -> String {
    to_markdown(&c.doc).trim_end().to_string()
}

fn at(c: &Core, i: usize, offset: usize) -> Pos {
    Pos { block: c.doc.blocks[i].id, offset }
}

/// Two views of one note: `b` starts as a copy of `a`.
fn two() -> (Core, Core) {
    let a = core_with("Hello world\n\nsecond line");
    let mut b = a.clone();
    b.sel = Some(Sel::caret(at(&b, 1, 3)));
    (a, b)
}

#[test]
fn adopting_takes_the_body_and_revision_and_keeps_the_selection() {
    let (mut a, mut b) = two();
    a.sel = Some(Sel::caret(at(&a, 0, 5)));
    a.insert(",");
    let mine = b.sel;
    b.adopt(&a);
    assert_eq!(md(&b), "Hello, world\n\nsecond line");
    assert_eq!(b.revision(), a.revision(), "the same revision: nothing new to save");
    assert_eq!(b.sel, mine, "its own caret, where it was");
}

#[test]
fn undo_follows_the_body() {
    let (mut a, mut b) = two();
    a.sel = Some(Sel::caret(at(&a, 0, 11)));
    a.insert("!");
    b.adopt(&a);
    assert!(b.undo(), "the other view's edit can be undone here");
    assert_eq!(md(&b), "Hello world\n\nsecond line");
}

#[test]
fn typing_after_adopting_is_a_step_of_its_own() {
    let (mut a, mut b) = two();
    a.sel = Some(Sel::caret(at(&a, 1, 11)));
    a.insert("x");
    b.adopt(&a);
    b.sel = Some(Sel::caret(at(&b, 1, 12)));
    b.insert("y");
    b.undo();
    assert_eq!(md(&b), "Hello world\n\nsecond linex", "only this view's typing undone");
}

#[test]
fn a_caret_past_the_new_text_is_clamped() {
    let (mut a, mut b) = two();
    b.sel = Some(Sel::caret(at(&b, 1, 11)));
    a.sel = Some(Sel { anchor: at(&a, 1, 6), caret: at(&a, 1, 11) });
    a.insert("");
    a.backspace();
    b.adopt(&a);
    let len = b.doc.blocks[1].text.text.len();
    assert_eq!(b.sel, Some(Sel::caret(at(&b, 1, len))), "at the end of what's left");
}

#[test]
fn a_caret_in_a_removed_block_moves_to_one_that_is_still_there() {
    let (mut a, mut b) = two();
    let gone = a.doc.blocks[1].id;
    a.doc.blocks.retain(|x| x.id != gone);
    a.touch();
    b.adopt(&a);
    let sel = b.sel.expect("a caret");
    assert!(b.doc.blocks.iter().any(|x| x.id == sel.caret.block), "in a block that exists");
    assert!(b.doc.blocks.iter().any(|x| x.id == sel.anchor.block));
}
