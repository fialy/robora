//! Return at the very start of a block with words (the researcher and the
//! manager, 2026-12-23, for the phone's `split_block` and the Mac alike):
//! an empty block opens above, and the block keeps its id, kind, tick and
//! words, so a block link and a synced edit still find them. Only with a
//! caret (no selection), at offset 0, in a block with words; an empty
//! item keeps its rule (up a level, then out), a picture or recording its
//! own.

use super::*;

fn doc(items: &[(BlockKind, u8, &str)], at: usize, sel: Option<(usize, usize)>) -> Core {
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
    let id = BlockId(100 + at as u64);
    let (a, b) = sel.unwrap_or((0, 0));
    c.set_sel(Sel { anchor: Pos { block: id, offset: a }, caret: Pos { block: id, offset: b } });
    c
}

fn shape(c: &Core) -> Vec<(u64, BlockKind, u8, String)> {
    c.doc.blocks.iter().map(|b| (b.id.0, b.kind.clone(), b.depth, b.text.text.clone())).collect()
}

const DONE: BlockKind = BlockKind::Todo { done: true };
const TODO: BlockKind = BlockKind::Todo { done: false };

/// Each kind with words: the empty block above is new (a list item's own
/// kind, unticked; anything else a paragraph), at the same depth; the
/// words stay in their block, with its id, kind and tick; the caret stays
/// at their start; one undo gives back the one block.
#[test]
fn return_at_the_start_keeps_the_words_in_their_block() {
    for (kind, above) in [
        (BlockKind::Bullet, BlockKind::Bullet),
        (BlockKind::Ordered, BlockKind::Ordered),
        (DONE, TODO),
        (TODO, TODO),
        (BlockKind::Heading { level: 2 }, BlockKind::Text),
        (BlockKind::Quote, BlockKind::Text),
        (BlockKind::Text, BlockKind::Text),
    ] {
        let mut c = doc(&[(BlockKind::Text, 0, "above"), (kind.clone(), 1, "words")], 1, None);
        let before = c.doc.blocks.clone();
        c.split();
        let s = shape(&c);
        assert_eq!(s.len(), 3, "{kind:?}");
        assert_eq!((s[2].0, s[2].1.clone(), s[2].2, s[2].3.as_str()), (101, kind.clone(), 1, "words"), "{kind:?}: the words keep their block");
        assert_eq!((s[1].1.clone(), s[1].2, s[1].3.as_str()), (above.clone(), 1, ""), "{kind:?}: the empty one above");
        assert!(s[1].0 != 100 && s[1].0 != 101, "a fresh id");
        assert_eq!(c.sel.unwrap(), Sel::caret(Pos { block: BlockId(101), offset: 0 }));
        assert!(c.undo());
        assert_eq!(c.doc.blocks, before, "{kind:?}: one undo step");
    }
}

/// A selection from the start is replaced, which leaves the caret at the
/// start of what was after it: then Return at the start, as the Mac does
/// (6b1f94c): the words keep their block, its id and its tick, and an
/// empty unticked item opens above.
#[test]
fn a_selection_from_the_start_splits_as_before() {
    let mut c = doc(&[(BlockKind::Text, 0, "above"), (DONE, 0, "abcd")], 1, Some((0, 2)));
    c.split();
    let s = shape(&c);
    assert_eq!((s[2].0, s[2].1.clone(), s[2].3.as_str()), (101, DONE, "cd"), "the words keep their block");
    assert_eq!((s[1].1.clone(), s[1].3.as_str()), (TODO, ""), "the empty one above");
    assert!(s[1].0 != 100 && s[1].0 != 101, "a fresh id");
}

/// An empty item keeps its rule: up a level, then out of the list.
#[test]
fn an_empty_item_still_moves_up_then_out() {
    let mut c = doc(&[(BlockKind::Bullet, 0, "a"), (BlockKind::Bullet, 1, "")], 1, None);
    c.split();
    assert_eq!(shape(&c)[1], (101, BlockKind::Bullet, 0, String::new()));
    c.split();
    assert_eq!(shape(&c)[1], (101, BlockKind::Text, 0, String::new()));
    assert_eq!(c.doc.blocks.len(), 2);
}

/// In the middle and at the end, as before: the first half keeps the id.
#[test]
fn the_middle_and_the_end_split_as_before() {
    let mut c = doc(&[(DONE, 0, "abcd")], 0, Some((2, 2)));
    c.split();
    assert_eq!(shape(&c).iter().map(|s| (s.1.clone(), s.3.clone())).collect::<Vec<_>>(), [(DONE, "ab".into()), (TODO, "cd".into())]);
    assert_eq!(c.doc.blocks[0].id, BlockId(100));
}

/// An empty paragraph or heading splits as before: the new block comes
/// after it, and the caret goes into the new one.
#[test]
fn an_empty_paragraph_or_heading_splits_as_before() {
    for kind in [BlockKind::Text, BlockKind::Heading { level: 1 }] {
        let mut c = doc(&[(BlockKind::Text, 0, "above"), (kind.clone(), 0, "")], 1, None);
        c.split();
        let s = shape(&c);
        assert_eq!((s[1].0, s[1].1.clone()), (101, kind.clone()), "{kind:?} stays first");
        assert_eq!(c.sel.unwrap().caret.block, BlockId(s[2].0), "{kind:?}: the caret in the new one after it");
    }
}
