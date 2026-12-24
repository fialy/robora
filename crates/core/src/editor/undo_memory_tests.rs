//! Undo's memory (big-pastes.md, part 2): at most about `UNDO_BYTES` a
//! note, and always the last `UNDO_KEEP` steps, the oldest going first;
//! groups, redo, `adopt` and `end_recording` as before.

use super::*;
use crate::{Block, Document, RichText};

const KB: usize = 1024;

/// A note of `blocks` paragraphs of `each` letters, the caret at its start.
fn note(blocks: usize, each: usize) -> Core {
    let blocks = (0..blocks)
        .map(|i| {
            let mut b = Block::new(BlockId(i as u64 + 1), BlockKind::Text);
            b.text = RichText::plain("x".repeat(each));
            b
        })
        .collect();
    let mut c = Core::new(Document { blocks, ..Document::default() });
    c.set_sel(Sel::caret(Pos { block: BlockId(1), offset: 0 }));
    c
}

/// `n` edits, each an undo step of its own: a letter typed at the caret.
/// The first block's text after each.
fn edits(c: &mut Core, n: usize) -> Vec<String> {
    (0..n)
        .map(|i| {
            c.reset_coalesce();
            c.insert(&((b'a' + (i % 26) as u8) as char).to_string());
            c.doc.blocks[0].text.text.clone()
        })
        .collect()
}

#[test]
fn a_big_note_and_many_edits_stay_under_the_limit() {
    let mut c = note(5, KB);
    c.set_undo_limit(MB);
    edits(&mut c, 300);
    assert!(c.undo_bytes() <= MB, "{} bytes kept", c.undo_bytes());
    assert!(c.undo_steps() >= UNDO_KEEP && c.undo_steps() < 300, "{} steps", c.undo_steps());
}

const MB: usize = 1024 * KB;

/// Whatever their size, the last 100 steps undo, each to the exact text.
#[test]
fn the_last_hundred_steps_always_undo_exactly() {
    let mut c = note(50, KB);
    c.set_undo_limit(MB);
    let before = c.doc.blocks[0].text.text.clone();
    let mut after = edits(&mut c, 150);
    assert_eq!(c.undo_steps(), UNDO_KEEP, "50 KB a step: only the last 100 fit, and they're kept");
    after.pop();
    for want in after.iter().rev().take(UNDO_KEEP - 1) {
        assert!(c.undo());
        assert_eq!(&c.doc.blocks[0].text.text, want);
    }
    assert!(c.undo(), "the 100th");
    assert_eq!(c.doc.blocks[0].text.text, after[150 - UNDO_KEEP - 1], "the oldest kept");
    assert!(!c.undo(), "the older ones went first");
    assert_ne!(c.doc.blocks[0].text.text, before);
}

#[test]
fn a_small_note_keeps_thousands() {
    let mut c = note(1, 100);
    edits(&mut c, 5000);
    assert_eq!(c.undo_steps(), 5000);
    assert!(c.undo_bytes() < UNDO_BYTES);
}

/// An open group's step is never cut: it undoes as one, to before it.
#[test]
fn an_open_group_is_never_cut() {
    let mut c = note(5, KB);
    c.set_undo_limit(MB);
    edits(&mut c, 300);
    let before = c.doc.blocks[0].text.text.clone();
    c.begin_group();
    for _ in 0..50 {
        c.insert("g");
    }
    edits(&mut c, 50);
    c.end_group();
    assert!(c.undo_bytes() <= MB);
    assert!(c.undo());
    assert_eq!(c.doc.blocks[0].text.text, before, "the group, in one step");
}

/// Redo's steps count too, and still redo exactly.
#[test]
fn redo_counts_and_still_redoes() {
    let mut c = note(5, KB);
    c.set_undo_limit(MB);
    let after = edits(&mut c, 250);
    for _ in 0..50 {
        assert!(c.undo());
    }
    // A group keeps the redo steps until something changes in it.
    c.begin_group();
    assert!(c.undo_bytes() <= MB, "{} bytes with redo's", c.undo_bytes());
    c.end_group();
    for want in &after[200..] {
        assert!(c.redo());
        assert_eq!(&c.doc.blocks[0].text.text, want);
    }
}

/// The same note in two views: adopting shares the steps, not a copy.
#[test]
fn adopting_shares_the_steps() {
    let mut a = note(5, KB);
    edits(&mut a, 50);
    let mut b = a.clone();
    edits(&mut a, 1);
    b.adopt(&a);
    assert_eq!(b.undo_steps(), 51);
    assert!(b.shares_undo_with(&a), "a copy of every step");
    // And they go their own way after.
    edits(&mut b, 1);
    assert!(b.undo() && b.undo());
    assert!(a.undo());
    assert_eq!(a.doc, b.doc);
}

/// A recording's end reaches every step, shared ones too.
#[test]
fn a_recordings_end_reaches_every_step() {
    let mut a = note(1, 10);
    let id = a.fresh_id();
    let rec = Block::new(id, BlockKind::Audio { src: String::new(), duration_s: 0.0 });
    a.doc.blocks.push(rec);
    edits(&mut a, 20);
    let mut b = a.clone();
    b.adopt(&a);
    let done = BlockKind::Audio { src: "clip.m4a".into(), duration_s: 3.0 };
    assert!(b.end_recording(id, &done, "Clip"));
    while b.undo() {
        assert!(b.doc.blocks.iter().any(|x| x.id == id && x.kind == done), "a step still recording");
    }
    // `a`'s own steps are its own: still recording there until it's told.
    assert!(a.undo());
    assert!(a.doc.blocks.iter().any(|x| x.id == id && x.kind.is_recording()));
}
