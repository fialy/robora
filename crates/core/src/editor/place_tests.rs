//! Blocks that arrive after the paste (pictures stored in the background,
//! `docs/tasks/big-pastes.md` part 3) go where they were pasted, kept by
//! block id, as one undo step.

use super::*;
use crate::RichText;

fn note(texts: &[&str]) -> Core {
    let blocks = texts
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let mut b = Block::new(BlockId(i as u64 + 1), BlockKind::Text);
            b.text = RichText::plain(*t);
            b
        })
        .collect();
    Core::new(Document { blocks, ..Document::default() })
}

fn caret(c: &mut Core, id: u64, offset: usize) {
    c.set_sel(Sel::caret(Pos { block: BlockId(id), offset }));
}

fn pic(n: u32) -> BlockKind {
    BlockKind::Image { src: format!("sync-test-{n}.png"), alt: None, width: None }
}

/// Each block: its text, or "pic N".
fn shown(c: &Core) -> Vec<String> {
    c.doc
        .blocks
        .iter()
        .map(|b| match &b.kind {
            BlockKind::Image { src, .. } => src.trim_start_matches("sync-test-").trim_end_matches(".png").to_string(),
            _ => b.text.text.clone(),
        })
        .map(|s| if s.chars().all(|c| c.is_ascii_digit()) && !s.is_empty() { format!("pic {s}") } else { s })
        .collect()
}

#[test]
fn a_drop_place_stays_with_its_block_while_he_types() {
    let mut c = note(&["one", "two", "three"]);
    // Dropped in the gap before "three".
    let place = c.place_for(Some(2));
    assert_eq!(place, PastePlace::Before(BlockId(3)));
    // Meanwhile he adds a block above it: the gap moved, the place didn't.
    caret(&mut c, 1, 3);
    c.split();
    c.insert("new");
    let before = c.undo_steps();
    c.insert_blocks_at_place(place, vec![pic(1), pic(2)], false);
    assert_eq!(shown(&c), ["one", "new", "two", "pic 1", "pic 2", "three"]);
    assert_eq!(c.undo_steps(), before + 1, "one undo step");
    assert_eq!(c.sel.map(|s| s.caret), Some(Pos { block: c.doc.blocks[1].id, offset: 3 }), "his caret stays");
    assert!(c.undo());
    assert_eq!(shown(&c), ["one", "new", "two", "three"]);
}

#[test]
fn a_paste_on_an_empty_line_takes_its_place_unless_he_typed_there() {
    let mut c = note(&["one", "", "two"]);
    caret(&mut c, 2, 0);
    let place = c.place_for(None);
    assert_eq!(place, PastePlace::After(BlockId(2)));
    let mut d = c.clone();
    c.insert_blocks_at_place(place, vec![pic(1)], true);
    assert_eq!(shown(&c), ["one", "pic 1", "two"], "the empty line becomes the picture, as a paste now does");
    // He typed on that line before they arrived: after it.
    d.insert("x");
    d.insert_blocks_at_place(place, vec![pic(1)], false);
    assert_eq!(shown(&d), ["one", "x", "pic 1", "two"]);
}

#[test]
fn a_place_whose_block_went_is_the_end() {
    let mut c = note(&["one", "two", "three"]);
    let place = c.place_for(Some(1));
    c.doc.blocks.remove(1);
    c.insert_blocks_at_place(place, vec![pic(1)], true);
    // (At the end, a paragraph after them to type in, as a paste gets.)
    assert_eq!(shown(&c), ["one", "three", "pic 1", ""]);
    // No gap given and no caret, or a drop below the last block: the end.
    let mut c = note(&["one"]);
    assert_eq!(c.place_for(Some(1)), PastePlace::End);
    c.sel = None;
    assert_eq!(c.place_for(None), PastePlace::End);
    c.insert_blocks_at_place(PastePlace::End, vec![pic(1), pic(2)], true);
    assert_eq!(shown(&c), ["one", "pic 1", "pic 2", ""]);
}

#[test]
fn two_pastes_at_one_place_never_interleave() {
    let mut c = note(&["one", "two"]);
    let place = c.place_for(Some(1));
    c.insert_blocks_at_place(place, vec![pic(1), pic(2)], false);
    c.insert_blocks_at_place(place, vec![pic(3), pic(4)], false);
    assert_eq!(shown(&c), ["one", "pic 1", "pic 2", "pic 3", "pic 4", "two"], "the second after the first");
    // After the caret's block (here an empty line, which the first takes):
    // the second goes after the first one's last, as the app asks.
    let mut c = note(&["one", "", "two"]);
    caret(&mut c, 2, 0);
    let place = c.place_for(None);
    let last = c.insert_blocks_at_place(place, vec![pic(1), pic(2)], false).expect("put in");
    assert_eq!(c.doc.blocks.iter().position(|b| b.id == last), Some(2), "the last one's id");
    c.insert_blocks_at_place(PastePlace::After(last), vec![pic(3)], false);
    assert_eq!(shown(&c), ["one", "pic 1", "pic 2", "pic 3", "two"]);
}
