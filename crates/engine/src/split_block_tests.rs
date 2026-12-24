//! Return on the phone, as on the Mac (ios-rich-kinds.md): `split_block`
//! runs core's `split` on the stored note, one change, ids kept. Mirrors
//! core's `list_return_tests.rs`.

use super::*;
use crate::blocks_tests::engine;
use learning_skills_core::{BlockId, BlockKind};

const TODO: BlockKind = BlockKind::Todo { done: false };
const DONE: BlockKind = BlockKind::Todo { done: true };

fn block(id: u64, kind: BlockKind, text: &str, depth: u8) -> Block {
    let mut b = Block::new(BlockId(id), kind);
    b.text = RichText::plain(text);
    b.depth = depth;
    b
}

/// A note holding `bs` as stored; its uid.
fn note_of(e: &Engine, bs: Vec<Block>) -> String {
    let uid = e.create_note(None, "SYNC TEST split".into()).unwrap();
    e.with(|s| {
        let id = s.id(&uid)?;
        s.lib.get_mut(id).unwrap().blocks = bs;
        s.lib.mark_dirty(id);
        s.save()
    })
    .unwrap();
    uid
}

fn stored(e: &Engine, uid: &str) -> Vec<Block> {
    e.with(|s| Ok(s.lib.get(s.id(uid)?).unwrap().blocks.clone())).unwrap()
}

fn shape(bs: &[Block]) -> Vec<(BlockKind, u8, String)> {
    bs.iter().map(|b| (b.kind.clone(), b.depth, b.text.text.clone())).collect()
}

/// A short list: a paragraph, then `kind` at `depth` holding `text` (id 101).
fn list(e: &Engine, kind: &BlockKind, depth: u8, text: &str) -> String {
    let mut bs = vec![block(100, BlockKind::Text, "SYNC TEST above", 0)];
    for d in 0..depth {
        bs.push(block(90 + d as u64, kind.clone(), "SYNC TEST parent", d));
    }
    bs.push(block(101, kind.clone(), text, depth));
    note_of(e, bs)
}

fn body_changes(e: &Engine) -> i64 {
    e.with(|s| Ok(s.conn.query_row("SELECT count(*) FROM pending_changes WHERE kind = 'body' AND sent = 0", [], |r| r.get(0))?)).unwrap()
}

/// Return at the end of a list item, at every depth: a new empty item of
/// the same kind and depth after it, with a fresh id, the caret in it;
/// every other block keeps its id; one change.
#[test]
fn return_at_the_end_of_an_item_goes_on_at_its_depth() {
    let e = engine("split-end");
    // Paired, so edits are recorded for sync.
    e.with(|s| Ok(learning_skills_store::log::enable_sync(&s.conn, Some("lib-own"))?)).unwrap();
    for kind in [BlockKind::Bullet, BlockKind::Ordered, TODO] {
        for depth in 0..3u8 {
            let uid = list(&e, &kind, depth, "SYNC TEST item");
            e.with(|s| Ok(s.conn.execute("UPDATE pending_changes SET sent = 1, pushed = 1", []).map(drop)?)).unwrap();
            let before = stored(&e, &uid);
            let done = e.split_block(uid.clone(), 101, 14, 14).unwrap();
            let after = stored(&e, &uid);
            assert_eq!(after.len(), before.len() + 1);
            let new = after.last().unwrap();
            assert_eq!((new.kind.clone(), new.depth, new.text.text.as_str()), (kind.clone(), depth, ""), "{kind:?} at {depth}");
            assert!(before.iter().all(|b| b.id != new.id), "a fresh id");
            assert!(new.id.0 > 0 && new.id.0 < 1 << 63);
            assert_eq!(&after[..before.len()], &before[..], "the others as stored, ids kept");
            assert_eq!((done.caret_block, done.caret), (new.id.0, 0));
            assert_eq!(done.changed.first(), Some(&new.id.0), "the caret's block first");
            assert_eq!(body_changes(&e), 1, "one change");
        }
    }
}

/// In the middle: two items of the same kind and depth; the first half
/// keeps the id; the caret at the start of the second.
#[test]
fn return_in_the_middle_splits_at_the_same_depth() {
    let e = engine("split-middle");
    for kind in [BlockKind::Bullet, BlockKind::Ordered, TODO, BlockKind::Text] {
        let uid = list(&e, &kind, 1, "abcd");
        let done = e.split_block(uid.clone(), 101, 2, 2).unwrap();
        let after = stored(&e, &uid);
        assert_eq!(shape(&after)[2..], [(kind.clone(), 1, "ab".into()), (kind.clone(), 1, "cd".into())], "{kind:?}");
        assert_eq!(after[2].id, BlockId(101));
        assert_eq!((done.caret_block, done.caret), (after[3].id.0, 0));
        assert_eq!(done.changed, vec![after[3].id.0, 101], "the new one, then the first half");
    }
}

/// A ticked to-do: Return at its end makes an unticked item.
#[test]
fn return_at_the_end_of_a_ticked_todo_makes_an_unticked_one() {
    let e = engine("split-todo");
    let uid = list(&e, &DONE, 0, "SYNC TEST done");
    e.split_block(uid.clone(), 101, 14, 14).unwrap();
    assert_eq!(shape(&stored(&e, &uid))[1..], [(DONE, 0, "SYNC TEST done".into()), (TODO, 0, String::new())]);
}

/// An empty nested item moves up a level, keeping its kind and id; at the
/// top it leaves the list as a paragraph. No new block.
#[test]
fn return_on_an_empty_item_moves_it_up_then_out() {
    let e = engine("split-empty");
    for kind in [BlockKind::Bullet, BlockKind::Ordered, TODO] {
        let uid = list(&e, &kind, 2, "");
        let n = stored(&e, &uid).len();
        let done = e.split_block(uid.clone(), 101, 0, 0).unwrap();
        assert_eq!(shape(&stored(&e, &uid))[n - 1], (kind.clone(), 1, String::new()), "{kind:?}: up one");
        assert_eq!(stored(&e, &uid).len(), n, "no new block");
        assert_eq!((done.caret_block, done.caret, done.changed.clone()), (101, 0, vec![101]));
        e.split_block(uid.clone(), 101, 0, 0).unwrap();
        assert_eq!(shape(&stored(&e, &uid))[n - 1], (kind.clone(), 0, String::new()), "{kind:?}: to the top");
        e.split_block(uid.clone(), 101, 0, 0).unwrap();
        assert_eq!(shape(&stored(&e, &uid))[n - 1], (BlockKind::Text, 0, String::new()), "{kind:?}: out of the list");
        assert_eq!(stored(&e, &uid)[n - 1].id, BlockId(101));
    }
}

/// A heading or a quote goes on as a plain paragraph.
#[test]
fn a_heading_or_quote_goes_on_as_a_paragraph() {
    let e = engine("split-heading");
    for kind in [BlockKind::Heading { level: 2 }, BlockKind::Quote] {
        let uid = list(&e, &kind, 0, "SYNC TEST title");
        e.split_block(uid.clone(), 101, 15, 15).unwrap();
        let after = stored(&e, &uid);
        assert_eq!(shape(&after)[1..], [(kind.clone(), 0, "SYNC TEST title".into()), (BlockKind::Text, 0, String::new())], "{kind:?}");
    }
}

/// A selection is replaced first, in the same change; UTF-16 units, as
/// the phone's field counts them; a range past the text is clamped.
#[test]
fn a_selection_is_replaced_and_offsets_are_utf16() {
    let e = engine("split-sel");
    let uid = list(&e, &BlockKind::Bullet, 0, "abcdef");
    e.split_block(uid.clone(), 101, 3, 1).unwrap();
    assert_eq!(shape(&stored(&e, &uid))[1..].iter().map(|s| s.2.clone()).collect::<Vec<_>>(), ["a", "def"]);
    // "é😀x": é is 1 unit, 😀 is 2.
    let uid = list(&e, &BlockKind::Bullet, 0, "é😀x");
    let done = e.split_block(uid.clone(), 101, 3, 3).unwrap();
    assert_eq!(shape(&stored(&e, &uid))[1..].iter().map(|s| s.2.clone()).collect::<Vec<_>>(), ["é😀", "x"]);
    assert_eq!(done.caret, 0);
    let uid = list(&e, &BlockKind::Bullet, 0, "abc");
    e.split_block(uid.clone(), 101, 99, 120).unwrap();
    assert_eq!(shape(&stored(&e, &uid))[1..].iter().map(|s| s.2.clone()).collect::<Vec<_>>(), ["abc", ""]);
}

/// Code: Return is a new line in the block (the Mac's rule); a divider
/// gets a paragraph after it; a block that can't be edited as text
/// (columns, a picture, a table) is refused; a gone block is NotFound.
#[test]
fn code_gets_a_new_line_and_fixed_or_gone_blocks_are_refused() {
    let e = engine("split-code");
    let uid = list(&e, &BlockKind::Code { lang: None }, 0, "let a = 1;");
    let done = e.split_block(uid.clone(), 101, 10, 10).unwrap();
    let after = stored(&e, &uid);
    assert_eq!((after.len(), after[1].text.text.as_str()), (2, "let a = 1;\n"));
    assert_eq!((done.caret_block, done.caret), (101, 11));
    // The caret in UTF-16 units: after "😀\n" is 3 (5 bytes).
    let uid = list(&e, &BlockKind::Code { lang: None }, 0, "😀");
    assert_eq!(e.split_block(uid, 101, 2, 2).unwrap().caret, 3);
    let uid = note_of(&e, vec![block(100, BlockKind::Text, "SYNC TEST above", 0), block(101, BlockKind::Divider, "", 0)]);
    let done = e.split_block(uid.clone(), 101, 0, 0).unwrap();
    assert_eq!(shape(&stored(&e, &uid))[1..], [(BlockKind::Divider, 0, String::new()), (BlockKind::Text, 0, String::new())]);
    assert_eq!(done.changed, vec![done.caret_block]);
    let uid = note_of(&e, vec![block(100, BlockKind::Text, "SYNC TEST above", 0), block(101, BlockKind::Columns, "", 0)]);
    let before = stored(&e, &uid);
    assert!(matches!(e.split_block(uid.clone(), 101, 0, 0), Err(EngineError::NotEditable { .. })), "refused");
    assert_eq!(stored(&e, &uid), before, "nothing changed");
    assert!(matches!(e.split_block(uid.clone(), 999, 0, 0), Err(EngineError::NotFound)));
    let gone = "no-such-note".to_string();
    assert!(e.split_block(gone, 101, 0, 0).is_err());
}


/// Return at the start of a block with words (2026-12-23): an empty item
/// opens above, and a ticked to-do's words keep their block, its id, kind
/// and tick; the caret stays at their start.
#[test]
fn return_at_the_start_of_a_ticked_todo_keeps_the_tick_with_its_words() {
    let e = engine("split-todo-start");
    let uid = list(&e, &DONE, 1, "SYNC TEST done");
    let done = e.split_block(uid.clone(), 101, 0, 0).unwrap();
    let after = stored(&e, &uid);
    let i = after.iter().position(|b| b.id == BlockId(101)).unwrap();
    assert_eq!(shape(&after)[i], (DONE, 1, "SYNC TEST done".into()), "the words keep the tick and id");
    assert_eq!(shape(&after)[i - 1], (TODO, 1, String::new()), "the empty one above, unticked");
    assert_eq!((done.caret_block, done.caret), (101, 0));
    assert_eq!(done.changed, vec![101, after[i - 1].id.0], "the kept block, where the caret is, then the new one");
}

/// A block link (`[[note#^anchor]]`) to a block Return was pressed at the
/// start of still finds its words: the anchor stays with them.
#[test]
fn a_block_link_still_finds_the_words() {
    let e = engine("split-link");
    let mut linked = block(101, BlockKind::Bullet, "SYNC TEST linked words", 0);
    linked.anchor = Some("synctest".into());
    let uid = note_of(&e, vec![block(100, BlockKind::Text, "SYNC TEST above", 0), linked]);
    e.split_block(uid.clone(), 101, 0, 0).unwrap();
    let after = stored(&e, &uid);
    let found = after.iter().find(|b| b.anchor.as_deref() == Some("synctest")).unwrap();
    assert_eq!((found.id, found.text.text.as_str()), (BlockId(101), "SYNC TEST linked words"));
    assert_eq!(after.iter().filter(|b| b.anchor.is_some()).count(), 1, "the new block has none");
}

/// Return at the start on the phone while the Mac edits the same words:
/// the Mac's edit lands in the words' block, with no clash (before, the
/// words moved to a new block and the edit met the emptied one).
#[test]
fn a_synced_edit_to_the_words_merges_into_them_without_a_clash() {
    let (phone, mac, pt, uid) = crate::blocks_tests::pair();
    let b2 = crate::blocks_tests::ids(&phone, &uid)[1];
    phone.split_block(uid.clone(), b2, 0, 0).unwrap();
    mac.edit(&uid, 1, "p2 from the Mac");
    mac.sync();
    let r = phone.sync_via(&pt, true, 800).unwrap();
    assert_eq!(r.conflicts, 0);
    mac.sync();
    let after = stored(&phone, &uid);
    let words = after.iter().find(|b| b.id.0 == b2).unwrap();
    assert_eq!(words.text.text, "p2 from the Mac", "in the words' block");
    assert_eq!(crate::blocks_tests::texts(&phone, &uid), ["p1", "", "p2 from the Mac", "p3", "p4", "p5", "p6"]);
    assert_eq!(mac.texts(&uid), crate::blocks_tests::texts(&phone, &uid), "the same on both");
    assert!(crate::blocks_tests::texts(&phone, &uid).iter().all(|t| !t.contains("also edited")));
}

/// Return next to a space (iphone-app's finding, 2026-12-24): both halves
/// open for editing, and Backspace at the second half's start joins them
/// back into the words as typed. Today the join is refused: just before
/// the space, NotEditable ("Edit this on the Mac"); just after it,
/// `Nothing`. By reading: `editable()` needs own_markdown to read back
/// the same, and Markdown trims a block's leading or trailing space.
#[test]
fn return_next_to_a_space_leaves_both_halves_editable() {
    let e = engine("split-space");
    let words = "SYNC TEST one two";
    for (at, why) in [(13usize, "before the space"), (14, "after the space")] {
        let uid = list(&e, &BlockKind::Text, 0, words);
        let done = e.split_block(uid.clone(), 101, at as u32, at as u32).unwrap();
        let open: Vec<bool> = [101, done.caret_block].iter().map(|&id| e.open_block_edit(uid.clone(), id).is_ok()).collect();
        let joined = e.backspace_at_start(uid.clone(), done.caret_block, false);
        assert_eq!(open, [true, true], "{why}: a half isn't editable");
        assert!(matches!(joined, Ok(BackspaceDone::Joined { into: 101 })), "{why}: not joined: {joined:?}");
        assert_eq!(shape(&stored(&e, &uid))[1..], [(BlockKind::Text, 0, words.to_string())], "{why}");
    }
}

/// A block that ends in a space splits at its end and joins back, space
/// kept: a step that keeps the runs never goes through Markdown, so the
/// space Markdown would trim doesn't stop it.
#[test]
fn a_block_ending_in_a_space_splits_and_joins_back_space_kept() {
    let e = engine("split-trailing");
    let uid = list(&e, &BlockKind::Text, 0, "a b ");
    let done = e.split_block(uid.clone(), 101, 4, 4).unwrap();
    assert_ne!(done.caret_block, 101, "a new block after it");
    let joined = e.backspace_at_start(uid.clone(), done.caret_block, false);
    assert!(matches!(joined, Ok(BackspaceDone::Joined { into: 101 })), "not joined: {joined:?}");
    assert_eq!(shape(&stored(&e, &uid))[1..], [(BlockKind::Text, 0, "a b ".to_string())]);
}

/// Still refused: Backspace into a block above that's underlined (the
/// Mac's mark, which runs can't hold). Nothing is joined or stored.
#[test]
fn backspace_into_an_underlined_block_above_is_still_refused() {
    let e = engine("split-underline");
    let mut above = block(100, BlockKind::Text, "SYNC TEST above", 0);
    above.text.runs[0].marks.underline = true;
    let uid = note_of(&e, vec![above, block(101, BlockKind::Text, "SYNC TEST below", 0)]);
    let before = stored(&e, &uid);
    let done = e.backspace_at_start(uid.clone(), 101, false);
    assert!(matches!(done, Ok(BackspaceDone::Nothing) | Err(EngineError::NotEditable { .. })), "{done:?}");
    assert!(e.join_with_previous(uid.clone(), 101).is_err(), "join_with_previous too");
    assert_eq!(stored(&e, &uid), before, "nothing stored");
}

/// Still refused: a rewrite from Markdown of a block that starts with a
/// space, since the Markdown would drop the space.
#[test]
fn a_markdown_rewrite_of_a_block_starting_with_a_space_is_still_refused() {
    let e = engine("split-md");
    let uid = list(&e, &BlockKind::Text, 0, " two");
    let before = stored(&e, &uid);
    let done = e.set_block_markdown(uid.clone(), 101, "two, typed".into(), None);
    assert!(matches!(done, Err(EngineError::NotEditable { .. })), "{done:?}");
    assert_eq!(stored(&e, &uid), before, "nothing stored");
}

/// A kind change on the half that starts with a space works, runs kept.
#[test]
fn a_kind_change_on_a_half_starting_with_a_space_keeps_its_runs() {
    let e = engine("split-kind");
    let uid = list(&e, &BlockKind::Text, 0, "SYNC TEST one two");
    let done = e.split_block(uid.clone(), 101, 13, 13).unwrap();
    let half = done.caret_block;
    let runs = stored(&e, &uid).iter().find(|b| b.id.0 == half).unwrap().text.clone();
    assert_eq!(runs.text, " two");
    e.set_block_kind(uid.clone(), half, BlockKindChoice::Bullet).unwrap();
    let now = stored(&e, &uid).into_iter().find(|b| b.id.0 == half).unwrap();
    assert_eq!(now.kind, BlockKind::Bullet);
    assert_eq!(now.text, runs, "runs kept, the space too");
}
