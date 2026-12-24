//! Return in a nested list item (the owner, on 1029: "when i enter a
//! sublist and i press enter it add a list that is not sublist"). The new
//! item is the same kind at the same depth, right after it; an empty
//! nested item moves up a level; an empty top-level item leaves the list.

use super::*;
use super::tests::check_doc;

/// A list: `(kind, depth, text)` per item, the caret in item `at` at
/// `offset`.
fn list(items: &[(BlockKind, u8, &str)], at: usize, offset: usize) -> Core {
    let mut c = Core::empty();
    c.doc.blocks = items
        .iter()
        .enumerate()
        .map(|(i, (k, d, t))| {
            let mut b = Block::new(BlockId(100 + i as u64), k.clone());
            b.depth = *d;
            b.text = RichText::plain(*t);
            b
        })
        .collect();
    c.set_sel(Sel::caret(Pos { block: BlockId(100 + at as u64), offset }));
    c
}

/// `(kind, depth, text)` of every block.
fn shape(c: &Core) -> Vec<(BlockKind, u8, String)> {
    c.doc.blocks.iter().map(|b| (b.kind.clone(), b.depth, b.text.text.clone())).collect()
}

const TODO: BlockKind = BlockKind::Todo { done: false };

/// Each nested kind, at depth 1 and 2: Return at the end makes the same
/// kind at the same depth right after it, with a fresh id and the caret
/// in it; the old items keep their ids; one undo puts it back.
#[test]
fn return_at_the_end_of_a_nested_item_stays_at_its_depth() {
    for (parent, kind) in [(BlockKind::Bullet, BlockKind::Bullet), (BlockKind::Bullet, BlockKind::Ordered), (TODO, TODO)] {
        for depth in [1u8, 2] {
            let mut items = vec![(parent.clone(), 0, "top")];
            if depth == 2 {
                items.push((parent.clone(), 1, "middle"));
            }
            items.push((kind.clone(), depth, "nested"));
            items.push((parent.clone(), 0, "next"));
            let at = items.len() - 2;
            let mut c = list(&items, at, "nested".len());
            let before = shape(&c);
            let ids: Vec<BlockId> = c.doc.blocks.iter().map(|b| b.id).collect();
            c.split();
            let new = c.doc.blocks[at + 1].clone();
            assert_eq!((new.kind.clone(), new.depth, new.text.text.as_str()), (kind.clone(), depth, ""), "{kind:?} at depth {depth}");
            assert!(!ids.contains(&new.id), "a fresh id");
            assert_eq!(c.sel.unwrap().caret, Pos { block: new.id, offset: 0 });
            let kept: Vec<BlockId> = c.doc.blocks.iter().map(|b| b.id).filter(|i| *i != new.id).collect();
            assert_eq!(kept, ids, "the others keep their ids, in order");
            check_doc(&c);
            c.undo();
            assert_eq!(shape(&c), before, "one undo step");
        }
    }
}

/// In the middle: the item splits at the same depth.
#[test]
fn return_in_the_middle_splits_at_the_same_depth() {
    for kind in [BlockKind::Bullet, BlockKind::Ordered, TODO] {
        let mut c = list(&[(kind.clone(), 0, "top"), (kind.clone(), 2, "abcd")], 1, 2);
        c.split();
        assert_eq!(shape(&c)[1..], [(kind.clone(), 2, "ab".into()), (kind.clone(), 2, "cd".into())], "{kind:?}");
        assert_eq!(c.doc.blocks[1].id, BlockId(101), "the first half keeps the id");
        check_doc(&c);
    }
}

/// A ticked to-do's new item is unticked.
#[test]
fn a_nested_ticked_todo_makes_an_unticked_one() {
    let mut c = list(&[(TODO, 0, "top"), (BlockKind::Todo { done: true }, 1, "done")], 1, 4);
    c.split();
    assert_eq!(shape(&c)[2], (TODO, 1, String::new()));
}

/// An empty nested item moves up one level, same kind; Return again,
/// at the top, leaves the list as a paragraph.
#[test]
fn return_on_an_empty_nested_item_moves_it_up_a_level() {
    for kind in [BlockKind::Bullet, BlockKind::Ordered, TODO] {
        let mut c = list(&[(kind.clone(), 0, "top"), (kind.clone(), 1, "mid"), (kind.clone(), 2, "")], 2, 0);
        c.split();
        assert_eq!(shape(&c)[2], (kind.clone(), 1, String::new()), "{kind:?}: up one");
        assert_eq!(c.doc.blocks.len(), 3, "no new block");
        assert_eq!(c.doc.blocks[2].id, BlockId(102));
        c.split();
        assert_eq!(shape(&c)[2], (kind.clone(), 0, String::new()), "{kind:?}: up to the top");
        c.split();
        assert_eq!(shape(&c)[2], (BlockKind::Text, 0, String::new()), "{kind:?}: out of the list");
        c.undo();
        assert_eq!(shape(&c)[2], (kind.clone(), 0, String::new()), "each a step of its own");
        check_doc(&c);
    }
}

/// Numbering goes on at the nested depth: the new item is between its
/// siblings, so the next sibling is numbered after it.
#[test]
fn numbering_continues_at_the_nested_depth() {
    let mut c = list(
        &[(BlockKind::Bullet, 0, "top"), (BlockKind::Ordered, 1, "one"), (BlockKind::Ordered, 1, "two")],
        1,
        3,
    );
    c.split();
    let depths: Vec<u8> = c.doc.blocks.iter().map(|b| b.depth).collect();
    assert_eq!(depths, [0, 1, 1, 1], "one run of numbered items at depth 1");
}

/// Return at the very start of an item with words (the reviewer, on
/// 0e9d959): an empty item opens above, and the item keeps its id, its
/// tick and its words, the caret still in it. A heading the same: an
/// empty paragraph above, the heading as it was.
#[test]
fn return_at_the_start_opens_an_empty_item_above() {
    let mut c = list(&[(TODO, 0, "top"), (BlockKind::Todo { done: true }, 1, "Buy milk")], 1, 0);
    let before = shape(&c);
    c.split();
    assert_eq!(shape(&c)[1..], [(TODO, 1, String::new()), (BlockKind::Todo { done: true }, 1, "Buy milk".into())]);
    assert_eq!(c.doc.blocks[2].id, BlockId(101), "the words keep their id");
    assert_ne!(c.doc.blocks[1].id, BlockId(101));
    assert_eq!(c.sel.unwrap().caret, Pos { block: BlockId(101), offset: 0 }, "the caret stays with the words");
    check_doc(&c);
    c.undo();
    assert_eq!(shape(&c), before, "one undo");

    let mut c = list(&[(BlockKind::Heading { level: 2 }, 0, "Title")], 0, 0);
    c.split();
    assert_eq!(shape(&c), [(BlockKind::Text, 0, String::new()), (BlockKind::Heading { level: 2 }, 0, "Title".into())]);
    assert_eq!(c.doc.blocks[1].id, BlockId(100));
}

/// Return over a selection that is all of a nested item's words: a new
/// line, as Return with words left would make, not a move up a level.
#[test]
fn return_over_all_of_a_nested_items_words_is_a_new_line() {
    let mut c = list(&[(BlockKind::Bullet, 0, "top"), (BlockKind::Bullet, 1, "nested")], 1, 0);
    c.set_sel(Sel { anchor: Pos { block: BlockId(101), offset: 0 }, caret: Pos { block: BlockId(101), offset: 6 } });
    c.split();
    assert_eq!(shape(&c)[1..], [(BlockKind::Bullet, 1, String::new()), (BlockKind::Bullet, 1, String::new())]);
    assert_eq!(c.doc.blocks[1].id, BlockId(101));
}

/// Moved up by Return: one undo puts it back at its depth, redo moves it
/// again. An empty ticked to-do stays ticked (only its depth changes).
#[test]
fn moving_up_is_one_undo_and_redo_and_keeps_a_tick() {
    let ticked = BlockKind::Todo { done: true };
    let mut c = list(&[(TODO, 0, "top"), (ticked.clone(), 1, "")], 1, 0);
    c.split();
    assert_eq!(shape(&c)[1], (ticked.clone(), 0, String::new()));
    c.undo();
    assert_eq!(shape(&c)[1], (ticked.clone(), 1, String::new()));
    c.redo();
    assert_eq!(shape(&c)[1], (ticked, 0, String::new()));
}

/// Return at the end of a parent with nested children: the new item goes
/// between the parent and its children, at the parent's depth (o does
/// the same: vim_tests).
#[test]
fn return_at_a_parents_end_goes_before_its_children() {
    let mut c = list(&[(BlockKind::Bullet, 0, "parent"), (BlockKind::Bullet, 1, "child")], 0, 6);
    c.split();
    assert_eq!(shape(&c), [(BlockKind::Bullet, 0, "parent".into()), (BlockKind::Bullet, 0, String::new()), (BlockKind::Bullet, 1, "child".into())]);
}

/// Numbering at a nested depth starts again after a paragraph breaks
/// the list.
#[test]
fn nested_numbering_restarts_after_a_paragraph() {
    let c = list(
        &[
            (BlockKind::Ordered, 0, "one"),
            (BlockKind::Ordered, 1, "a"),
            (BlockKind::Ordered, 1, "b"),
            (BlockKind::Text, 0, "a break"),
            (BlockKind::Ordered, 0, "one again"),
            (BlockKind::Ordered, 1, "a again"),
        ],
        0,
        0,
    );
    assert_eq!(crate::list::ordered_numbers(&c.doc.blocks), [Some(1), Some(1), Some(2), None, Some(1), Some(1)]);
}

/// The same at the start of a nested bullet and numbered item: the
/// words keep their block and id; the empty item above is the same kind.
#[test]
fn return_at_the_start_of_a_bullet_or_numbered_item_keeps_its_id() {
    for kind in [BlockKind::Bullet, BlockKind::Ordered] {
        let mut c = list(&[(kind.clone(), 0, "top"), (kind.clone(), 1, "words")], 1, 0);
        c.split();
        assert_eq!(shape(&c)[1..], [(kind.clone(), 1, String::new()), (kind.clone(), 1, "words".into())], "{kind:?}");
        assert_eq!(c.doc.blocks[2].id, BlockId(101), "{kind:?}: the words keep their id");
    }
}

/// ⌘⇧V of "\nfoo\nbar" at the very start of a ticked to-do: as typing
/// Return, "foo", Return, "bar" makes it: an empty unticked to-do above,
/// the ticked one (its id) now "foo", then an unticked "barBuy milk".
#[test]
fn a_plain_paste_at_a_ticked_todos_start_is_as_typing() {
    let ticked = BlockKind::Todo { done: true };
    let mut c = list(&[(TODO, 0, "top"), (ticked.clone(), 1, "Buy milk")], 1, 0);
    c.paste_plain("\nfoo\nbar");
    assert_eq!(
        shape(&c)[1..],
        [(TODO, 1, String::new()), (ticked, 1, "foo".into()), (TODO, 1, "barBuy milk".into())]
    );
    assert_eq!(c.doc.blocks[2].id, BlockId(101), "the ticked one keeps its id");
}
