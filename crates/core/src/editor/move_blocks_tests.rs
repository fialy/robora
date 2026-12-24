//! Moving blocks to another place in the note (`Core::move_blocks`, the
//! drag of `docs/design/block-drag.md`): one undo step, ids kept, a list
//! item with what's under it, nothing for a drop on its own place.

use super::*;
use crate::RichText;

/// Blocks named by `spec`: (id, text, depth); depth > 0 are list items
/// under the one before.
fn note(spec: &[(u64, &str, u8)]) -> Core {
    let blocks = spec
        .iter()
        .map(|&(id, t, depth)| {
            let mut b = Block::new(BlockId(id), if depth > 0 || t.starts_with('-') { BlockKind::Bullet } else { BlockKind::Text });
            b.text = RichText::plain(t);
            b.depth = depth;
            b
        })
        .collect();
    let mut c = Core::new(Document { blocks, ..Document::default() });
    c.set_sel(Sel::caret(Pos { block: BlockId(spec[0].0), offset: 0 }));
    c
}

/// The order, after checking the note still holds: every depth has a
/// block above it to be under (0 at the top), each id once, each text's
/// runs whole.
fn ids(c: &Core) -> Vec<u64> {
    let mut above: Option<u8> = None;
    for b in &c.doc.blocks {
        assert!(b.depth <= above.map_or(0, |d| d + 1), "depth {} under {above:?} in {:?}", b.depth, c.doc.blocks.iter().map(|b| (b.id.0, b.depth)).collect::<Vec<_>>());
        above = Some(b.depth);
        crate::text::tests::check_invariants(&b.text);
    }
    let mut seen: Vec<u64> = c.doc.blocks.iter().map(|b| b.id.0).collect();
    seen.sort();
    seen.dedup();
    assert_eq!(seen.len(), c.doc.blocks.len(), "each id once");
    c.doc.blocks.iter().map(|b| b.id.0).collect()
}

fn depths(c: &Core) -> Vec<u8> {
    c.doc.blocks.iter().map(|b| b.depth).collect()
}

fn plain() -> Core {
    note(&[(1, "a", 0), (2, "b", 0), (3, "c", 0), (4, "d", 0)])
}

#[test]
fn down_and_up_in_one_undo_step_with_the_ids_kept() {
    let mut c = plain();
    let before = c.doc.blocks.clone();
    // Block 1 to after block 3 (before 4).
    assert!(c.move_blocks(&[BlockId(1)], Some(BlockId(4))));
    assert_eq!(ids(&c), [2, 3, 1, 4]);
    assert_eq!(c.sel.map(|s| s.caret.block), Some(BlockId(1)), "the caret goes with it");
    let moved = c.doc.blocks.iter().find(|b| b.id == BlockId(1)).unwrap();
    assert_eq!(moved.text.text, "a", "the same block, its id and text");
    assert!(c.undo());
    assert_eq!(c.doc.blocks, before, "one step back");
    assert!(c.redo());
    assert_eq!(ids(&c), [2, 3, 1, 4]);
    // Up, to the top; and to the end.
    assert!(c.move_blocks(&[BlockId(4)], Some(BlockId(2))));
    assert_eq!(ids(&c), [4, 2, 3, 1]);
    assert_eq!(c.sel.map(|s| s.caret.block), Some(BlockId(4)), "the caret goes to what moved");
    assert!(c.move_blocks(&[BlockId(2)], None));
    assert_eq!(ids(&c), [4, 3, 1, 2]);
}

#[test]
fn a_list_item_brings_what_s_under_it() {
    let mut c = note(&[(1, "intro", 0), (2, "- top", 0), (3, "child", 1), (4, "grandchild", 2), (5, "- next", 0), (6, "end", 0)]);
    assert!(c.move_blocks(&[BlockId(2)], None));
    assert_eq!(ids(&c), [1, 5, 6, 2, 3, 4], "its sub-items come with it, their depths as they were");
    assert_eq!(depths(&c), [0, 0, 0, 0, 1, 2]);
    // A sub-item alone takes only what's under it.
    let mut c = note(&[(1, "- top", 0), (2, "child", 1), (3, "grandchild", 2), (4, "other child", 1)]);
    assert!(c.move_blocks(&[BlockId(2)], None));
    assert_eq!(ids(&c), [1, 4, 2, 3]);
}

#[test]
fn a_drop_on_its_own_place_does_nothing() {
    let mut c = note(&[(1, "a", 0), (2, "- top", 0), (3, "child", 1), (4, "b", 0)]);
    let undo = c.undo.len();
    for before in [Some(BlockId(2)), Some(BlockId(3)), Some(BlockId(4))] {
        // Before itself, onto its own sub-item, or right after itself.
        assert!(!c.move_blocks(&[BlockId(2)], before), "{before:?}");
    }
    assert!(!c.move_blocks(&[BlockId(4)], None), "the last block to the end");
    assert!(!c.move_blocks(&[], Some(BlockId(1))), "nothing to move");
    assert!(!c.move_blocks(&[BlockId(99)], Some(BlockId(1))), "a block that isn't there");
    assert!(!c.move_blocks(&[BlockId(1), BlockId(4)], Some(BlockId(4))), "a selection onto one of its own");
    assert_eq!(ids(&c), [1, 2, 3, 4]);
    assert_eq!(c.undo.len(), undo, "no undo step");
}

#[test]
fn a_selection_moves_together_in_its_order() {
    let mut c = plain();
    // Not next to each other, and given out of order.
    assert!(c.move_blocks(&[BlockId(3), BlockId(1)], None));
    assert_eq!(ids(&c), [2, 4, 1, 3]);
    assert!(c.undo());
    assert_eq!(ids(&c), [1, 2, 3, 4]);
    // Into the middle, past one of its own.
    assert!(c.move_blocks(&[BlockId(1), BlockId(4)], Some(BlockId(3))));
    assert_eq!(ids(&c), [2, 1, 4, 3]);
}

/// A sub-item keeps its depth where it can, but never sits under nothing:
/// at the top it becomes depth 0, under a paragraph depth 1, what's under
/// it shifted with it.
#[test]
fn a_sub_item_never_lands_deeper_than_it_can_be() {
    let spec = [(1, "para", 0), (2, "- top", 0), (3, "sub", 1), (4, "subsub", 2), (5, "leaf", 3), (6, "end", 0)];
    let mut c = note(&spec);
    assert!(c.move_blocks(&[BlockId(4)], Some(BlockId(1))));
    assert_eq!(ids(&c), [4, 5, 1, 2, 3, 6]);
    assert_eq!(depths(&c), [0, 1, 0, 0, 1, 0], "at the top: 0, its child 1");
    let mut c = note(&spec);
    assert!(c.move_blocks(&[BlockId(4)], Some(BlockId(2))));
    assert_eq!(ids(&c), [1, 4, 5, 2, 3, 6]);
    assert_eq!(depths(&c), [0, 1, 2, 0, 1, 0], "under a paragraph: 1, its child 2");
    // Where it fits, it keeps its depth: under the depth-1 sub-item.
    let mut c = note(&[(1, "- top", 0), (2, "sub", 1), (3, "- other", 0), (4, "sub2", 1), (5, "deep", 2)]);
    assert!(c.move_blocks(&[BlockId(5)], Some(BlockId(3))));
    assert_eq!(depths(&c), [0, 1, 2, 0, 1]);
    assert!(c.undo());
    assert_eq!(depths(&c), [0, 1, 0, 1, 2], "undone with its depth");
}

/// What a drag fades: the blocks with what's under each, in the note's
/// order, as `move_blocks` would move them.
#[test]
fn what_is_under_comes_along_in_order() {
    let c = note(&[(1, "- a", 0), (2, "a1", 1), (3, "a2", 2), (4, "- b", 0), (5, "b1", 1), (6, "end", 0)]);
    assert_eq!(c.with_what_is_under(&[BlockId(4), BlockId(1)]).iter().map(|b| b.0).collect::<Vec<_>>(), [1, 2, 3, 4, 5]);
    assert_eq!(c.with_what_is_under(&[BlockId(2)]).iter().map(|b| b.0).collect::<Vec<_>>(), [2, 3]);
    assert_eq!(c.with_what_is_under(&[BlockId(9)]), []);
}
