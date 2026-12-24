//! One block edited in memory with the Mac's typing rules (`block_edit.rs`).

use super::*;
use crate::blocks_tests::{engine, ids, texts};

fn note(e: &Engine, md: &str) -> (String, u64) {
    let uid = e.create_note(None, "SYNC TEST edit".into()).unwrap();
    e.set_markdown(uid.clone(), md.into()).unwrap();
    let id = ids(e, &uid)[0];
    (uid, id)
}

fn plain(text: &str) -> Run {
    Run { text: text.into(), bold: false, italic: false, code: false, strike: false, link: None, web: false }
}

/// The runs as (text, bold, link) for short asserts.
fn shape(runs: &[Run]) -> Vec<(String, bool, Option<String>)> {
    runs.iter().map(|r| (r.text.clone(), r.bold, r.link.clone())).collect()
}

#[test]
fn typing_takes_the_marks_before_the_caret() {
    let e = engine("edit-typing");
    let (uid, id) = note(&e, "a **b**\n");
    let mut ed = e.open_block_edit(uid, id).unwrap();
    ed.replace(3, 3, "c");
    assert_eq!(shape(&ed.runs()), [("a ".into(), false, None), ("bc".into(), true, None)]);
    assert_eq!(ed.caret(), (4, 4));
}

#[test]
fn typing_right_after_a_link_doesnt_extend_it() {
    let e = engine("edit-link");
    let (uid, id) = note(&e, "see [site](https://example.com)\n");
    let mut ed = e.open_block_edit(uid, id).unwrap();
    let end = ed.text().encode_utf16().count() as u32;
    ed.replace(end, end, "!");
    let link = Some("https://example.com".to_string());
    assert_eq!(shape(&ed.runs()), [("see ".into(), false, None), ("site".into(), false, link.clone()), ("!".into(), false, None)]);
    // Inside the link, typing is part of it.
    ed.replace(6, 6, "X");
    assert_eq!(shape(&ed.runs())[1], ("siXte".into(), false, link));
}

#[test]
fn toggle_marks_a_range_or_the_next_typing() {
    let e = engine("edit-toggle");
    let (uid, id) = note(&e, "one two\n");
    let mut ed = e.open_block_edit(uid, id).unwrap();
    ed.select(0, 3);
    ed.toggle(Mark::Bold);
    assert_eq!(shape(&ed.runs()), [("one".into(), true, None), (" two".into(), false, None)]);
    assert!(ed.has(Mark::Bold));
    ed.toggle(Mark::Bold);
    assert_eq!(shape(&ed.runs()), [("one two".into(), false, None)]);
    // At a caret: the text typed next.
    ed.select(7, 7);
    ed.toggle(Mark::Italic);
    ed.replace(7, 7, "!");
    assert!(ed.runs().last().unwrap().italic);
    assert_eq!(ed.runs().last().unwrap().text, "!");
    // Moving the caret forgets it.
    ed.toggle(Mark::Code);
    ed.select(0, 0);
    ed.replace(0, 0, ">");
    assert!(!ed.runs()[0].code);
}

#[test]
fn after_typing_applies_inline_markdown() {
    let e = engine("edit-inline");
    let (uid, id) = note(&e, "x\n");
    let mut ed = e.open_block_edit(uid, id).unwrap();
    ed.replace(1, 1, " **hi**");
    ed.after_typing();
    assert_eq!(shape(&ed.runs()), [("x ".into(), false, None), ("hi".into(), true, None)]);
    // Block markers ("# ", "- ", …): typed_marker_tests.rs.
}

#[test]
fn offsets_are_utf16_through_emoji_accents_and_arabic() {
    let e = engine("edit-utf16");
    // 👍🏽 is two UTF-16 pairs (4 units, 8 bytes).
    let (uid, id) = note(&e, "👍🏽 ok\n");
    let mut ed = e.open_block_edit(uid, id).unwrap();
    ed.replace(4, 4, "!");
    assert_eq!(ed.text(), "👍🏽! ok");
    assert_eq!(ed.caret(), (5, 5));
    // An offset inside a pair goes back to its start; nothing is split.
    ed.replace(1, 1, "[");
    assert_eq!(ed.text(), "[👍🏽! ok");
    // Precomposed é is one unit (two bytes); e + combining acute is two.
    let (uid, id) = note(&e, "café cafe\u{301}\n");
    let mut ed = e.open_block_edit(uid, id).unwrap();
    ed.select(0, 4);
    ed.toggle(Mark::Bold);
    assert_eq!(ed.runs()[0].text, "café");
    ed.replace(10, 10, "s");
    assert_eq!(ed.text(), "café cafe\u{301}s");
    assert_eq!(ed.caret(), (11, 11));
    // Arabic: one unit and two bytes a letter.
    let (uid, id) = note(&e, "مرحبا\n");
    let mut ed = e.open_block_edit(uid, id).unwrap();
    ed.replace(2, 3, "X");
    assert_eq!(ed.text(), "مرXبا");
    ed.select(0, 2);
    ed.toggle(Mark::Bold);
    assert_eq!(shape(&ed.runs())[0], ("مر".into(), true, None));
    // Past the end: the end.
    ed.replace(99, 99, ".");
    assert_eq!(ed.text(), "مرXبا.");
}

#[test]
fn saving_merges_with_a_sync_edit_made_while_it_was_open() {
    let e = engine("edit-save");
    let (uid, id) = note(&e, "two\n\nthree\n");
    let mut ed = e.open_block_edit(uid.clone(), id).unwrap();
    ed.replace(3, 3, ", typed");
    assert_eq!(e.save_block_edit(&mut ed).unwrap(), vec![id]);
    assert_eq!(e.block_runs(uid.clone(), id).unwrap(), vec![plain("two, typed")]);
    // A sync's edit to the open block, then more typing.
    e.with(|s| {
        let d = s.id(&uid)?;
        s.lib.get_mut(d).unwrap().blocks[0].text = learning_skills_core::RichText::plain("two, from the Mac");
        s.lib.mark_dirty(d);
        s.save()
    })
    .unwrap();
    ed.replace(10, 10, " more");
    let got = e.save_block_edit(&mut ed).unwrap();
    assert_eq!(got.len(), 2, "both kept");
    assert_eq!(texts(&e, &uid), ["two, typed more", "↳ also edited on another device: two, from the Mac", "three"]);
    // Saved again with nothing new underneath: no second copy.
    ed.replace(15, 15, ".");
    assert_eq!(e.save_block_edit(&mut ed).unwrap(), vec![id]);
    assert_eq!(ids(&e, &uid).len(), 3);
}

#[test]
fn a_block_the_phone_cant_edit_doesnt_open() {
    let e = engine("edit-refuse");
    let (uid, _) = note(&e, "one\n\n![a cat](cat.png)\n");
    let pic = ids(&e, &uid)[1];
    assert!(matches!(e.open_block_edit(uid.clone(), pic), Err(EngineError::NotEditable { .. })));
    assert!(matches!(e.open_block_edit(uid, 4242), Err(EngineError::NotFound)));
}

// Text-loss guards for the phone's rich field (ios-rich-editing.md phase
// 2): every character typed, deleted or pasted at a mark's edge is where
// it should be, the block keeps its id through every edit, and the runs
// round-trip exactly.

fn all_text(runs: &[Run]) -> String {
    runs.iter().map(|r| r.text.as_str()).collect()
}

#[test]
fn at_a_marks_edges_typing_deleting_and_pasting_keep_every_character() {
    let e = engine("edit-edges");
    let (uid, id) = note(&e, "ab **cd** ef\n");
    let mut ed = e.open_block_edit(uid, id).unwrap();
    assert_eq!(ed.text(), "ab cd ef");
    // Typing just before and just after the bold run.
    ed.select(3, 3);
    ed.replace(3, 3, "X");
    ed.select(6, 6);
    ed.replace(6, 6, "Y");
    assert_eq!(all_text(&ed.runs()), "ab XcdY ef");
    assert_eq!(ed.text(), "ab XcdY ef");
    // Deleting across the run's start: "X" goes, and "c" with it.
    ed.replace(2, 5, "");
    assert_eq!(all_text(&ed.runs()), "abdY ef");
    // A paste of several characters at the run's end.
    let end = 3;
    ed.select(end, end);
    ed.replace(end, end, "pasted text, ünïcode 🙂 and عربي");
    assert_eq!(all_text(&ed.runs()), "abdpasted text, ünïcode 🙂 and عربيY ef");
    // Deleting it all and typing again: nothing left over, nothing lost.
    let n = ed.text().encode_utf16().count() as u32;
    ed.replace(0, n, "");
    assert_eq!(ed.text(), "");
    ed.replace(0, 0, "again");
    assert_eq!(all_text(&ed.runs()), "again");
}

#[test]
fn the_blocks_id_survives_every_kind_of_edit() {
    let e = engine("edit-ids");
    let (uid, id) = note(&e, "one **two** three\n\nsecond block\n");
    let other = ids(&e, &uid)[1];
    let mut ed = e.open_block_edit(uid.clone(), id).unwrap();
    // A key, a deletion, a mark toggled on a range, an inline shortcut.
    ed.replace(0, 0, "Z");
    ed.save_block_edit_check(&e, &uid, id, other);
    ed.replace(0, 1, "");
    ed.save_block_edit_check(&e, &uid, id, other);
    ed.select(0, 3);
    ed.toggle(Mark::Italic);
    ed.save_block_edit_check(&e, &uid, id, other);
    let end = ed.text().encode_utf16().count() as u32;
    ed.select(end, end);
    ed.replace(end, end, " **four**");
    ed.after_typing();
    ed.save_block_edit_check(&e, &uid, id, other);
    assert!(ed.runs().iter().any(|r| r.text == "four" && r.bold), "the shortcut didn't apply: {:?}", ed.runs());
}

trait SaveCheck {
    fn save_block_edit_check(&mut self, e: &Engine, uid: &str, id: u64, other: u64);
}

impl SaveCheck for BlockEdit {
    /// Saved; the block is still `id`, the next block untouched, and the
    /// stored runs are exactly the open ones.
    fn save_block_edit_check(&mut self, e: &Engine, uid: &str, id: u64, other: u64) {
        let ids_back = e.save_block_edit(self).unwrap();
        assert_eq!(ids_back, vec![id], "the edit made other blocks");
        assert_eq!(ids(e, uid), vec![id, other], "a block's id changed");
        assert_eq!(e.block_runs(uid.into(), id).unwrap(), self.runs(), "the stored runs differ from the open ones");
    }
}

#[test]
fn runs_round_trip_exactly_and_leave_the_markdown_as_it_was() {
    let e = engine("edit-roundtrip");
    let md = "plain **bold** *italic* `code` ~~gone~~ [site](https://example.com) and [[Other|a note]] 🙂 عربي\n";
    let (uid, id) = note(&e, md);
    let before = e.markdown(uid.clone()).unwrap();
    let runs = e.block_runs(uid.clone(), id).unwrap();
    e.set_block_runs(uid.clone(), id, runs.clone(), Some(runs.clone())).unwrap();
    assert_eq!(e.block_runs(uid.clone(), id).unwrap(), runs, "runs changed on a save of themselves");
    assert_eq!(e.markdown(uid).unwrap(), before, "the Markdown changed on a save of the same runs");
}

/// A paragraph saved while it ends in a space (typed "and ", then a pause)
/// stays one Markdown can hold: Edit as Markdown and every Markdown write
/// still work on it, and the next save of the same edit is no clash.
#[test]
fn a_save_mid_word_keeps_the_block_editable_as_markdown() {
    let e = engine("edit-trailing");
    let (uid, id) = note(&e, "x\n");
    let mut ed = e.open_block_edit(uid.clone(), id).unwrap();
    ed.replace(0, 1, "see ");
    ed.toggle(Mark::Bold);
    ed.replace(4, 4, "this");
    ed.toggle(Mark::Bold);
    ed.replace(8, 8, " and ");
    assert_eq!(e.save_block_edit(&mut ed).unwrap(), vec![id]);
    assert!(e.can_edit_as_markdown(uid.clone()).unwrap(), "a trailing space made the note not Markdown's");
    // The field keeps the space it was typed with.
    assert_eq!(ed.text(), "see this and ");
    // Typing on and saving again: one block, no "also edited" twin.
    ed.replace(13, 13, "more");
    assert_eq!(e.save_block_edit(&mut ed).unwrap(), vec![id]);
    assert_eq!(e.block_markdown(uid.clone(), id).unwrap(), "see **this** and more");
    // A Markdown write over it is taken.
    let md = e.block_markdown(uid.clone(), id).unwrap();
    e.set_block_markdown(uid.clone(), id, "see **this** and [[Other]] too".into(), Some(md)).unwrap();
    assert_eq!(e.markdown(uid).unwrap(), "see **this** and [[Other]] too\n\n");
}

#[test]
fn a_save_with_only_a_trailing_space_changed_is_no_clash() {
    let e = engine("edit-trailing-2");
    let (uid, id) = note(&e, "word\n");
    let mut ed = e.open_block_edit(uid.clone(), id).unwrap();
    ed.replace(4, 4, " ");
    assert_eq!(e.save_block_edit(&mut ed).unwrap(), vec![id]);
    ed.replace(5, 5, "two");
    assert_eq!(e.save_block_edit(&mut ed).unwrap(), vec![id]);
    assert_eq!(texts(&e, &uid), vec!["word two".to_string()]);
}

/// A code or link run at the block's end keeps its text, spaces and all
/// (Markdown holds `a `). Bold keeps its word, and the space typed after
/// it goes: written "**this** ", that space would be trailing again.
#[test]
fn the_trim_leaves_a_code_run_at_the_end_as_it_is() {
    let e = engine("edit-trailing-code");
    let (uid, id) = note(&e, "x\n");
    let code = |t: &str| Run { code: true, ..plain(t) };
    let bold = |t: &str| Run { bold: true, ..plain(t) };
    e.set_block_runs(uid.clone(), id, vec![plain("see "), code("a ")], None).unwrap();
    assert_eq!(e.block_runs(uid.clone(), id).unwrap(), vec![plain("see "), code("a ")]);
    assert!(e.can_edit_as_markdown(uid.clone()).unwrap());
    e.set_block_runs(uid.clone(), id, vec![plain("see "), bold("this ")], None).unwrap();
    assert_eq!(e.block_runs(uid.clone(), id).unwrap(), vec![plain("see "), bold("this")]);
    assert!(e.can_edit_as_markdown(uid.clone()).unwrap());
    // Plain spaces after them still go.
    e.set_block_runs(uid.clone(), id, vec![code("a "), plain("  ")], None).unwrap();
    assert_eq!(e.block_runs(uid.clone(), id).unwrap(), vec![code("a ")]);
}
