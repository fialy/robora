//! An edit from outside the keyboard (the AI's) as one undo step.

use super::*;
use crate::format::markdown::from_markdown;

fn core_with(md: &str) -> Core {
    Core::new(Document { blocks: from_markdown(md), ..Document::default() })
}

#[test]
fn undo_after_an_outside_edit_gives_back_the_exact_blocks_and_ids() {
    let mut c = core_with("one\n\ntwo\n\nthree");
    let before = c.doc.clone();
    let mut after = before.clone();
    after.blocks[1].text.text = "two, changed".into();
    after.blocks.remove(2);
    let extra = from_markdown("four").remove(0);
    after.blocks.push(extra);
    assert!(c.set_doc_as_edit(after.clone()));
    assert_eq!(c.doc, after);
    assert!(c.undo(), "one step");
    assert_eq!(c.doc, before, "the same blocks, ids and text");
    assert!(!c.can_undo(), "it was one step, not several");
    assert!(c.redo());
    assert_eq!(c.doc, after);
}

#[test]
fn the_users_earlier_steps_stay_undoable_after_it() {
    let mut c = core_with("one");
    let id = c.doc.blocks[0].id;
    c.sel = Some(Sel::caret(Pos { block: id, offset: 3 }));
    c.insert("!");
    let typed = c.doc.clone();
    let mut after = typed.clone();
    after.blocks[0].text.text = "ONE!".into();
    c.set_doc_as_edit(after);
    c.undo();
    assert_eq!(c.doc, typed, "the outside edit undone first");
    c.undo();
    assert_eq!(c.doc.blocks[0].text.text, "one", "then your typing");
}

#[test]
fn the_caret_stays_in_its_block_clamped_or_moves_to_one_still_there() {
    let mut c = core_with("one\n\ntwo\n\nthree");
    let (a, b) = (c.doc.blocks[0].id, c.doc.blocks[1].id);
    c.sel = Some(Sel::caret(Pos { block: b, offset: 3 }));
    let mut after = c.doc.clone();
    after.blocks[1].text.text = "t".into();
    c.set_doc_as_edit(after.clone());
    assert_eq!(c.sel, Some(Sel::caret(Pos { block: b, offset: 1 })), "kept, clamped to the shorter text");
    // Its block goes: the caret goes to the block now in its place.
    after.blocks.remove(1);
    c.set_doc_as_edit(after.clone());
    let third = after.blocks[1].id;
    assert_eq!(c.sel.map(|s| s.caret.block), Some(third));
    assert_ne!(c.sel.map(|s| s.caret.block), Some(a));
    // Undo puts the caret back where it was before that edit.
    c.undo();
    assert_eq!(c.sel, Some(Sel::caret(Pos { block: b, offset: 1 })));
}

#[test]
fn the_same_doc_is_no_step_and_an_open_group_closes_first() {
    let mut c = core_with("one");
    assert!(!c.set_doc_as_edit(c.doc.clone()));
    assert!(!c.can_undo());
    // Vim's Insert session is open: the outside edit is a step of its own.
    let id = c.doc.blocks[0].id;
    c.sel = Some(Sel::caret(Pos { block: id, offset: 3 }));
    c.begin_group();
    c.insert("x");
    let mut after = c.doc.clone();
    after.blocks[0].text.text = "AI".into();
    c.set_doc_as_edit(after);
    c.undo();
    assert_eq!(c.doc.blocks[0].text.text, "onex", "only the outside edit undone");
}
