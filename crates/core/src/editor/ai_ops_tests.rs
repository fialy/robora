//! The AI's edits where you are: at the cursor, over the selection,
//! after a block.

use super::*;
use crate::BlockKind;
use crate::format::markdown::{from_markdown, to_markdown};

fn core_with(md: &str) -> Core {
    Core::new(Document { blocks: from_markdown(md), ..Document::default() })
}

fn md(c: &Core) -> String {
    to_markdown(&c.doc).trim_end().to_string() + "\n"
}

fn ids(c: &Core) -> Vec<BlockId> {
    c.doc.blocks.iter().map(|b| b.id).collect()
}

fn at(c: &Core, i: usize, offset: usize) -> Pos {
    Pos { block: c.doc.blocks[i].id, offset }
}

#[test]
fn text_goes_in_at_the_cursor_as_one_step_and_the_cursor_ends_after_it() {
    let mut c = core_with("Hello world\n\nsecond");
    let before = c.doc.clone();
    c.sel = Some(Sel::caret(at(&c, 0, 6)));
    // The app keeps a one-line insert's outer spaces (`ai_edit`).
    let mut big = from_markdown("**big**");
    big[0].text.push(" ", Default::default());
    c.insert_at_cursor(big).unwrap();
    assert_eq!(md(&c).lines().next(), Some("Hello **big** world"));
    assert_eq!(ids(&c), before.blocks.iter().map(|b| b.id).collect::<Vec<_>>(), "the same blocks");
    assert_eq!(c.sel, Some(Sel::caret(at(&c, 0, 10))), "after what went in");
    c.undo();
    assert_eq!(c.doc, before);
    assert!(!c.can_undo(), "one step");
}

#[test]
fn blocks_at_the_cursor_split_its_paragraph_around_them_with_new_ids() {
    let mut c = core_with("Hello world");
    let first = c.doc.blocks[0].id;
    c.sel = Some(Sel::caret(at(&c, 0, 6)));
    let parsed = from_markdown("- one\n- two");
    let parsed_ids: Vec<BlockId> = parsed.iter().map(|b| b.id).collect();
    c.insert_at_cursor(parsed).unwrap();
    let kinds: Vec<_> = c.doc.blocks.iter().map(|b| (b.kind.clone(), b.text.text.clone())).collect();
    assert_eq!(kinds, vec![
        (BlockKind::Text, "Hello ".into()),
        (BlockKind::Bullet, "one".into()),
        (BlockKind::Bullet, "two".into()),
        (BlockKind::Text, "world".into()),
    ]);
    assert_eq!(c.doc.blocks[0].id, first, "your paragraph keeps its id");
    let all = ids(&c);
    assert_eq!(all.iter().collect::<std::collections::HashSet<_>>().len(), 4, "no id twice");
    assert!(all[1..].iter().all(|id| !parsed_ids.contains(id) && *id != first), "new blocks, new ids");
}

#[test]
fn with_a_selection_insert_goes_at_the_cursor_and_keeps_what_is_selected() {
    let mut c = core_with("abc def");
    c.sel = Some(Sel { anchor: at(&c, 0, 0), caret: at(&c, 0, 3) });
    c.insert_at_cursor(from_markdown("X")).unwrap();
    assert_eq!(c.doc.blocks[0].text.text, "abcX def");
}

#[test]
fn replace_selection_swaps_what_is_selected_across_blocks_as_one_step() {
    let mut c = core_with("Hello world\n\nsecond line\n\nthird");
    let before = c.doc.clone();
    c.sel = Some(Sel { anchor: at(&c, 0, 6), caret: at(&c, 1, 6) });
    c.replace_selection(from_markdown("*there*")).unwrap();
    assert_eq!(md(&c), "Hello *there* line\n\nthird\n");
    assert_eq!(c.doc.blocks[0].id, before.blocks[0].id);
    c.undo();
    assert_eq!(c.doc, before);
    // Nothing selected: refused, nothing changed, no step.
    c.sel = Some(Sel::caret(at(&c, 0, 2)));
    assert!(c.replace_selection(from_markdown("x")).unwrap_err().contains("nothing is selected"));
    assert_eq!(c.doc, before);
    assert!(!c.can_undo());
}

#[test]
fn add_after_puts_blocks_after_one_and_leaves_your_cursor_alone() {
    let mut c = core_with("one\n\ntwo");
    let before = c.doc.clone();
    let (a, b) = (c.doc.blocks[0].id, c.doc.blocks[1].id);
    let caret = Sel::caret(at(&c, 1, 2));
    c.sel = Some(caret);
    c.add_after(a, from_markdown("## Added\n\nand a line")).unwrap();
    assert_eq!(md(&c), "one\n\n## Added\n\nand a line\n\ntwo\n");
    assert_eq!((c.doc.blocks[0].id, c.doc.blocks[3].id), (a, b));
    assert_eq!(c.sel, Some(caret), "your cursor is where it was");
    c.add_after(b, from_markdown("last")).unwrap();
    assert_eq!(md(&c).lines().last(), Some("last"));
    c.undo();
    c.undo();
    assert_eq!(c.doc, before);
    assert!(c.add_after(BlockId(12345), from_markdown("x")).unwrap_err().contains("no such block"));
    assert_eq!(c.doc, before);
}

#[test]
fn no_cursor_a_table_cell_or_nothing_to_add_is_refused_and_changes_nothing() {
    let mut c = core_with("one");
    let before = c.doc.clone();
    c.sel = None;
    assert!(c.insert_at_cursor(from_markdown("x")).unwrap_err().contains("no cursor"));
    assert!(c.replace_selection(from_markdown("x")).unwrap_err().contains("nothing is selected"));
    c.sel = Some(Sel::caret(at(&c, 0, 1)));
    assert!(c.insert_at_cursor(Vec::new()).unwrap_err().contains("nothing to add"));
    assert!(c.add_after(c.doc.blocks[0].id, Vec::new()).unwrap_err().contains("nothing to add"));
    assert_eq!(c.doc, before);
    assert!(!c.can_undo());
    // In a table cell.
    let mut t = core_with("| a | b |\n|---|---|\n| 1 | 2 |");
    let cell = t.cell_id(0, 1, 0).unwrap();
    t.sel = Some(Sel::caret(Pos { block: cell, offset: 0 }));
    let before = t.doc.clone();
    assert!(t.insert_at_cursor(from_markdown("x")).unwrap_err().contains("table cell"));
    assert_eq!(t.doc, before);
}

#[test]
fn in_a_code_block_the_text_goes_in_as_it_is() {
    let mut c = core_with("```\nlet a = 1;\n```");
    c.sel = Some(Sel::caret(at(&c, 0, 0)));
    c.insert_at_cursor(from_markdown("// note")).unwrap();
    assert!(c.doc.blocks[0].text.text.starts_with("// notelet a"), "{:?}", c.doc.blocks[0].text.text);
    assert_eq!(c.doc.blocks.len(), 1);
}

#[test]
fn blocks_added_twice_get_new_ids_each_time() {
    let mut c = core_with("one");
    let a = c.doc.blocks[0].id;
    let parsed = from_markdown("x\n\ny");
    c.add_after(a, parsed.clone()).unwrap();
    c.add_after(a, parsed.clone()).unwrap();
    let all = ids(&c);
    assert_eq!(all.len(), 5);
    assert_eq!(all.iter().collect::<std::collections::HashSet<_>>().len(), 5, "no id twice: {all:?}");
    assert!(all.iter().all(|id| id.0 != 0 && !parsed.iter().any(|p| p.id == *id && *id != a)));
}

// A part of a reply he selected, as blocks, and put into a note
// (insert-selection-into-note.md).

fn part(c: &Core, from: Pos, to: Pos) -> String {
    let doc = Document { blocks: c.selected_blocks(Sel { anchor: from, caret: to }), ..Document::default() };
    to_markdown(&doc).trim_end().to_string() + "\n"
}

#[test]
fn a_selection_as_blocks_keeps_its_marks_and_kinds() {
    let c = core_with("One **two** three.\n\n- a list\n- of two\n\nlast words");
    // Within a paragraph: that part, bold kept.
    assert_eq!(part(&c, at(&c, 0, 4), at(&c, 0, 13)), "**two** three\n");
    // Backwards, the same.
    assert_eq!(part(&c, at(&c, 0, 13), at(&c, 0, 4)), "**two** three\n");
    // Across: the first cut, the list items whole and as items.
    assert_eq!(part(&c, at(&c, 0, 8), at(&c, 2, 7)), "three.\n\n- a list\n- of two\n");
    // Begun at a paragraph's very end: it's left out.
    assert_eq!(part(&c, at(&c, 0, 18), at(&c, 1, 6)), "- a list\n");
    // Ending at the start of a paragraph leaves it out; into it takes a part.
    assert_eq!(part(&c, at(&c, 1, 0), at(&c, 3, 0)), "- a list\n- of two\n");
    assert_eq!(part(&c, at(&c, 2, 0), at(&c, 3, 4)), "- of two\n\nlast\n");
    // Nothing selected: nothing.
    assert!(c.selected_blocks(Sel::caret(at(&c, 0, 3))).is_empty());
}

#[test]
fn a_selected_picture_is_kept_whole() {
    let c = core_with("before\n\n![a cat](cat.png)");
    let blocks = c.selected_blocks(Sel { anchor: at(&c, 0, 3), caret: at(&c, 1, 0) });
    assert!(matches!(&blocks[1].kind, BlockKind::Image { src, .. } if src == "cat.png"), "{blocks:?}");
}

#[test]
fn a_caret_gone_since_inserts_after_the_last_block() {
    let mut c = core_with("one\n\ntwo");
    c.sel = Some(Sel::caret(at(&c, 0, 3)));
    let gone = c.doc.blocks.remove(0);
    assert!(c.doc.blocks.iter().all(|b| b.id != gone.id));
    let before = c.doc.clone();
    assert_eq!(c.insert_at_cursor_or_end(from_markdown("new words")), Ok(true));
    assert_eq!(md(&c), "two\n\nnew words\n");
    c.undo();
    assert_eq!(c.doc, before, "one step");
    // Past the end of its text: the end, too.
    c.sel = Some(Sel::caret(at(&c, 0, 99)));
    assert_eq!(c.insert_at_cursor_or_end(from_markdown("more")), Ok(true));
    assert_eq!(md(&c), "two\n\nmore\n");
    // Where it is: at the cursor, as before.
    c.sel = Some(Sel::caret(at(&c, 0, 3)));
    assert_eq!(c.insert_at_cursor_or_end(from_markdown("!")), Ok(false));
    assert_eq!(md(&c), "two!\n\nmore\n");
    // No cursor: refused, as the cursor insert is.
    c.sel = None;
    assert!(c.insert_at_cursor_or_end(from_markdown("x")).is_err());
}

#[test]
fn a_selection_from_a_cell_takes_its_table_whole() {
    let c = core_with("| a | b |\n|---|---|\n| one | two |\n\nAfter words.");
    let cell = c.cell_id(0, 1, 0).expect("a cell");
    let from = Pos { block: cell, offset: 1 };
    assert_eq!(part(&c, from, at(&c, 1, 5)), "| a | b |\n| :--- | :--- |\n| one | two |\n\nAfter\n");
    // Across two cells of it: the table.
    let other = c.cell_id(0, 1, 1).unwrap();
    assert_eq!(part(&c, from, Pos { block: other, offset: 2 }), "| a | b |\n| :--- | :--- |\n| one | two |\n");
}
