//! ⌘⇧V of large text: the blocks built and put in at once, with exactly
//! the result of pasting line by line (big-pastes.md, part 1).

use super::*;
use super::tests::check_doc;
use crate::{Block, Document, Marks, RichText};

/// ⌘⇧V as it was: each line inserted at the caret, then a split (Enter)
/// before the next. The reference the new one must equal.
fn line_by_line(c: &mut Core, text: &str) {
    c.pending_marks = None;
    if text.is_empty() {
        return;
    }
    if c.caret_cell().is_some() {
        c.paste_in_cell(text);
        return;
    }
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    c.reset_coalesce();
    c.checkpoint();
    c.paste_target();
    let in_code = c.sel.and_then(|s| c.block_index(s.caret.block)).is_some_and(|i| matches!(c.doc.blocks[i].kind, BlockKind::Code { .. }));
    if in_code {
        c.insert_at_caret(&text);
    } else {
        let mut lines = text.lines();
        if let Some(first) = lines.next() {
            c.insert_at_caret(first);
        }
        for line in lines {
            c.split_at_caret();
            c.insert_at_caret(line);
        }
    }
    c.reset_coalesce();
}

/// A block as plain text, with marks: "w" plain, "W" bold.
fn styled(s: &str) -> RichText {
    let mut t = RichText::default();
    for ch in s.chars() {
        let bold = ch.is_uppercase();
        t.push(&ch.to_lowercase().to_string(), Marks { bold, ..Marks::default() });
    }
    t
}

fn block(id: u64, kind: BlockKind, text: &str, depth: u8) -> Block {
    let mut b = Block::new(BlockId(id), kind);
    b.text = styled(text);
    b.depth = depth;
    b
}

/// The places he pastes into: a note and the selection in it.
fn places() -> Vec<(&'static str, Document, Sel)> {
    let at = |b: u64, o: usize| Sel::caret(Pos { block: BlockId(b), offset: o });
    let doc = |blocks: Vec<Block>| Document { blocks, ..Document::default() };
    vec![
        ("mid-sentence, bold after", doc(vec![block(1, BlockKind::Text, "helloWORLD", 0)]), at(1, 5)),
        ("at the start", doc(vec![block(1, BlockKind::Text, "abc", 0)]), at(1, 0)),
        ("at the end, bold before", doc(vec![block(1, BlockKind::Text, "abCD", 0)]), at(1, 4)),
        ("an empty paragraph", doc(vec![block(1, BlockKind::Text, "", 0)]), at(1, 0)),
        ("a list", doc(vec![block(1, BlockKind::Bullet, "one", 1), block(2, BlockKind::Bullet, "two", 1)]), at(1, 2)),
        ("a numbered list", doc(vec![block(1, BlockKind::Ordered, "first", 0)]), at(1, 5)),
        ("a done to-do", doc(vec![block(1, BlockKind::Todo { done: true }, "buy milk", 0)]), at(1, 3)),
        ("a heading", doc(vec![block(1, BlockKind::Heading { level: 2 }, "Title here", 0)]), at(1, 5)),
        ("a quote", doc(vec![block(1, BlockKind::Quote, "said", 0)]), at(1, 2)),
        ("a code block", doc(vec![block(1, BlockKind::Code { lang: None }, "let x", 0)]), at(1, 3)),
        ("a divider", doc(vec![block(1, BlockKind::Text, "a", 0), block(2, BlockKind::Divider, "", 0), block(3, BlockKind::Text, "b", 0)]), at(2, 0)),
        (
            "a selection over two blocks",
            doc(vec![block(1, BlockKind::Bullet, "alpha", 0), block(2, BlockKind::Text, "BETA gamma", 0)]),
            Sel { anchor: Pos { block: BlockId(1), offset: 2 }, caret: Pos { block: BlockId(2), offset: 3 } },
        ),
        ("no note yet", doc(vec![]), at(9, 0)),
    ]
}

/// Made-up texts: empty lines, blanks, Markdown that must stay as typed,
/// line ends of every kind, letters of more than one byte.
fn texts() -> Vec<String> {
    let mut out: Vec<String> = [
        "x",
        "one\ntwo",
        "one\n\nthree\n",
        "\nstarts empty",
        "\n",
        "\n\n",
        "**bold** stays\n- not a list\n# not a heading\n```\n1. no",
        "crlf\r\nand\rcr\r\n",
        "  spaces  \n\t\ttabs\n",
        "é你😀\n😀\nend",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    // And random ones, the same on every run.
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    let pieces = ["a", "bc", " ", "", "\n", "\n", "\r\n", "**", "- ", "é", "😀", "\t", "[[x]]"];
    for _ in 0..60 {
        let mut s = String::new();
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        for k in 0..(seed % 40) {
            s.push_str(pieces[((seed >> (k % 50)) as usize + k as usize) % pieces.len()]);
        }
        out.push(s);
    }
    out
}

/// The note with its new blocks' random ids put in order (the ids made
/// differ, nothing else may), and where the caret is: its block's place
/// and offset.
/// The selection as (anchor's block place, offset, caret's, offset).
type Place = Option<(Option<usize>, usize, Option<usize>, usize)>;

fn shape(c: &Core) -> (Document, Place) {
    let mut doc = c.doc.clone();
    let mut n = 0;
    fn renumber(bs: &mut [Block], n: &mut u64) {
        for b in bs {
            *n += 1;
            b.id = BlockId(*n);
            renumber(&mut b.children, n);
        }
    }
    renumber(&mut doc.blocks, &mut n);
    let place = c.sel.map(|s| (c.block_index(s.anchor.block), s.anchor.offset, c.block_index(s.caret.block), s.caret.offset));
    (doc, place)
}

#[test]
fn a_plain_paste_is_the_same_as_line_by_line() {
    let mut checked = 0;
    for (name, doc, sel) in places() {
        for text in texts() {
            let mut old = Core::new(doc.clone());
            let mut new = Core::new(doc.clone());
            if !doc.blocks.is_empty() {
                old.set_sel(sel);
                new.set_sel(sel);
            }
            line_by_line(&mut old, &text);
            new.paste_plain(&text);
            assert_eq!(shape(&new), shape(&old), "{name}: {text:?}");
            assert_eq!(new.pending_marks, old.pending_marks, "{name}: {text:?}");
            check_doc(&new);
            let mut seen = std::collections::HashSet::new();
            fn ids(bs: &[Block], seen: &mut std::collections::HashSet<BlockId>) {
                for b in bs {
                    assert!(seen.insert(b.id), "a block id twice");
                    ids(&b.children, seen);
                }
            }
            ids(&new.doc.blocks, &mut seen);
            // One undo step gives the note back.
            if !text.is_empty() {
                assert!(new.undo(), "{name}: {text:?}");
                assert_eq!(new.doc, doc, "{name}: {text:?}: one undo step");
            }
            checked += 1;
        }
    }
    assert!(checked > 800, "{checked}");
}

/// The work doesn't grow with the square of the lines: the note is looked
/// through a few times, not once a line.
#[test]
fn a_large_plain_paste_looks_through_the_note_a_few_times() {
    let text: String = (0..5000).map(|i| format!("line {i}\n")).collect();
    let mut c = Core::new(Document { blocks: vec![block(1, BlockKind::Text, "beforeAFTER", 0)], ..Document::default() });
    c.set_sel(Sel::caret(Pos { block: BlockId(1), offset: 6 }));
    super::super::SCANS.with(|s| s.set(0));
    c.paste_plain(&text);
    let scans = super::super::SCANS.with(|s| s.get());
    assert_eq!(c.doc.blocks.len(), 5000);
    assert_eq!(c.doc.blocks[0].text.text, "beforeline 0");
    assert_eq!(c.doc.blocks[4999].text.text, "line 4999after");
    assert!(scans < 50, "{scans} scans of the note for 5,000 lines");
}
