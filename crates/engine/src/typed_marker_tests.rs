//! A block marker typed in the phone's formatted field (`# `, `- `, `> `,
//! `[ ] `, …) turns the block into that kind in `after_typing`, by the
//! Mac's own rule (core's `after_typing`), and the save stores the kind
//! with the text in one change.

use super::*;
use crate::BlockKindView;
use crate::blocks_tests::{engine, ids, texts};

fn note(e: &Engine, md: &str) -> (String, u64) {
    let uid = e.create_note(None, "SYNC TEST marker".into()).unwrap();
    e.set_markdown(uid.clone(), md.into()).unwrap();
    let id = ids(e, &uid)[0];
    (uid, id)
}

/// An empty paragraph open for editing: a block typed in, then emptied.
fn empty(e: &Engine) -> (String, u64, BlockEdit) {
    let (uid, id) = note(e, "a\n");
    let mut ed = e.open_block_edit(uid.clone(), id).unwrap();
    ed.replace(0, 1, "");
    (uid, id, ed)
}

fn kinds(e: &Engine, uid: &str) -> Vec<BlockKind> {
    e.with(|s| Ok(s.lib.get(s.id(uid)?).unwrap().blocks.iter().map(|b| b.kind.clone()).collect())).unwrap()
}

fn body_changes(e: &Engine) -> i64 {
    e.with(|s| Ok(s.conn.query_row("SELECT count(*) FROM pending_changes WHERE kind = 'body' AND sent = 0", [], |r| r.get(0))?)).unwrap()
}

/// Type `keys` one at a time at the caret, `after_typing` after each, as
/// the phone's field does.
fn type_keys(ed: &mut BlockEdit, keys: &str) {
    for ch in keys.chars() {
        let (_, at) = ed.caret();
        ed.replace(at, at, &ch.to_string());
        ed.after_typing();
    }
}

#[test]
fn each_marker_typed_first_turns_the_block_into_its_kind() {
    let e = engine("marker-each");
    let cases: &[(&str, BlockKindView)] = &[
        ("# ", BlockKindView::Heading { level: 1 }),
        ("## ", BlockKindView::Heading { level: 2 }),
        ("### ", BlockKindView::Heading { level: 3 }),
        ("#### ", BlockKindView::Heading { level: 4 }),
        ("##### ", BlockKindView::Heading { level: 5 }),
        ("###### ", BlockKindView::Heading { level: 6 }),
        ("- ", BlockKindView::Bullet),
        ("* ", BlockKindView::Bullet),
        ("> ", BlockKindView::Quote),
        ("[] ", BlockKindView::Todo { done: false }),
        ("[ ] ", BlockKindView::Todo { done: false }),
        ("[x] ", BlockKindView::Todo { done: true }),
    ];
    for (marker, want) in cases {
        let (_, _, mut ed) = empty(&e);
        assert_eq!(ed.kind(), BlockKindView::Paragraph);
        type_keys(&mut ed, marker);
        assert_eq!(ed.kind(), *want, "{marker:?}");
        assert_eq!(ed.text(), "", "{marker:?}: the marker goes");
        assert_eq!(ed.caret(), (0, 0), "{marker:?}");
        type_keys(&mut ed, "hi");
        assert_eq!(ed.text(), "hi", "{marker:?}");
        assert_eq!(ed.kind(), *want, "{marker:?}");
    }
}

#[test]
fn a_marker_typed_before_existing_words_keeps_the_words_and_their_marks() {
    let e = engine("marker-before");
    let (uid, id) = note(&e, "**bold** rest\n");
    let mut ed = e.open_block_edit(uid, id).unwrap();
    type_keys(&mut ed, "- ");
    assert_eq!(ed.kind(), BlockKindView::Bullet);
    assert_eq!(ed.text(), "bold rest");
    assert!(ed.runs()[0].bold);
    assert_eq!(ed.caret(), (0, 0));
}

#[test]
fn a_marker_does_nothing_elsewhere() {
    let e = engine("marker-not");
    // Later in the line.
    let (uid, id) = note(&e, "x\n");
    let mut ed = e.open_block_edit(uid, id).unwrap();
    ed.select(1, 1);
    type_keys(&mut ed, " - ");
    assert_eq!((ed.kind(), ed.text()), (BlockKindView::Paragraph, "x - ".into()));
    // In code: its text, as typed.
    let (uid, id) = note(&e, "```\nc\n```\n");
    let mut ed = e.open_block_edit(uid, id).unwrap();
    type_keys(&mut ed, "- ");
    assert_eq!((ed.kind(), ed.text()), (BlockKindView::Code { lang: None }, "- c".into()));
    // A heading stays a heading; a list item stays one ("[ ] " in a bullet
    // is its words, as on the Mac).
    for (md, kind) in [("# t\n", BlockKindView::Heading { level: 1 }), ("- b\n", BlockKindView::Bullet)] {
        let (uid, id) = note(&e, md);
        let mut ed = e.open_block_edit(uid, id).unwrap();
        let k = ed.kind();
        ed.select(0, 0);
        type_keys(&mut ed, "[ ] ");
        assert_eq!(ed.kind(), k, "{md:?}");
        assert_eq!(k, kind);
        assert!(ed.text().starts_with("[ ] "), "{md:?}: {}", ed.text());
    }
    // The space typed somewhere else than right after the marker.
    let (uid, id) = note(&e, "-x\n");
    let mut ed = e.open_block_edit(uid, id).unwrap();
    ed.select(2, 2);
    type_keys(&mut ed, " ");
    assert_eq!((ed.kind(), ed.text()), (BlockKindView::Paragraph, "-x ".into()));
}

#[test]
fn the_save_stores_the_kind_with_the_words_in_one_change() {
    let e = engine("marker-save");
    let (uid, id) = note(&e, "first\n\nnext\n");
    let other = ids(&e, &uid)[1];
    e.with(|s| Ok(crate::log::enable_sync(&s.conn, Some("lib-own"))?)).unwrap();
    e.with(|s| Ok(s.conn.execute("UPDATE pending_changes SET sent = 1, pushed = 1", []).map(|_| ())?)).unwrap();
    let before = body_changes(&e);
    let mut ed = e.open_block_edit(uid.clone(), id).unwrap();
    ed.select(0, 0);
    type_keys(&mut ed, "## ");
    assert_eq!(e.save_block_edit(&mut ed).unwrap(), vec![id]);
    assert_eq!(kinds(&e, &uid), [BlockKind::Heading { level: 2 }, BlockKind::Text]);
    assert_eq!(texts(&e, &uid), ["first", "next"]);
    assert_eq!(ids(&e, &uid), [id, other], "ids kept");
    assert_eq!(body_changes(&e), before + 1, "kind and words in one change");
    // The view the phone reads agrees.
    let v = e.note(uid.clone()).unwrap();
    assert_eq!(v.blocks[0].kind, BlockKindView::Heading { level: 2 });
    // Saving again with nothing new writes nothing.
    assert_eq!(e.save_block_edit(&mut ed).unwrap(), vec![id]);
    assert_eq!(body_changes(&e), before + 1);
}

#[test]
fn an_emptied_marker_block_saves_as_its_kind() {
    // "- " in an empty paragraph, saved before anything else is typed:
    // an empty bullet, not a paragraph "-".
    let e = engine("marker-empty");
    let (uid, _, mut ed) = empty(&e);
    type_keys(&mut ed, "- ");
    e.save_block_edit(&mut ed).unwrap();
    assert_eq!(kinds(&e, &uid)[0], BlockKind::Bullet);
    assert_eq!(texts(&e, &uid)[0], "");
}

#[test]
fn a_numbered_item_opened_keeps_its_number() {
    let e = engine("marker-number");
    let uid = e.create_note(None, "SYNC TEST marker".into()).unwrap();
    e.set_markdown(uid.clone(), "1. one\n2. two\n3. three\n".into()).unwrap();
    let third = ids(&e, &uid)[2];
    let ed = e.open_block_edit(uid, third).unwrap();
    assert_eq!(ed.kind(), BlockKindView::Ordered { number: 3 });
}

#[test]
fn only_a_marker_typed_over_a_sync_edit_keeps_their_words_and_our_kind() {
    // Our words are the words opened: theirs stand, the kind is ours.
    let e = engine("marker-sync-kind");
    let (uid, id) = note(&e, "words\n");
    let mut ed = e.open_block_edit(uid.clone(), id).unwrap();
    e.set_block_runs(uid.clone(), id, vec![Run { text: "theirs".into(), bold: false, italic: false, code: false, strike: false, link: None, web: false }], None)
        .unwrap();
    ed.select(0, 0);
    type_keys(&mut ed, "- ");
    assert_eq!(e.save_block_edit(&mut ed).unwrap(), vec![id]);
    assert_eq!(kinds(&e, &uid), [BlockKind::Bullet]);
    assert_eq!(texts(&e, &uid), ["theirs"]);
}

#[test]
fn a_sync_edit_meanwhile_is_kept_below_and_the_kind_still_saves() {
    let e = engine("marker-sync");
    let (uid, id) = note(&e, "words\n");
    let mut ed = e.open_block_edit(uid.clone(), id).unwrap();
    // Another device's words land in the stored block meanwhile.
    e.set_block_runs(uid.clone(), id, vec![Run { text: "theirs".into(), bold: false, italic: false, code: false, strike: false, link: None, web: false }], None)
        .unwrap();
    ed.select(0, 0);
    type_keys(&mut ed, "> more ");
    let saved = e.save_block_edit(&mut ed).unwrap();
    assert_eq!(saved.len(), 2, "ours and the kept twin");
    assert_eq!(kinds(&e, &uid)[0], BlockKind::Quote);
    assert_eq!(texts(&e, &uid)[0], "more words");
    assert!(texts(&e, &uid)[1].contains("theirs"), "{:?}", texts(&e, &uid));
}

/// A sync made the block another kind after it was opened, and a marker
/// for a third kind was typed here: a clash, as words are. Ours (kind and
/// words) stays, theirs goes below with its kind, said.
#[test]
fn a_marker_over_a_kind_a_sync_changed_keeps_theirs_below() {
    let e = engine("marker-kind-clash");
    let (uid, id) = note(&e, "words\n");
    let mut ed = e.open_block_edit(uid.clone(), id).unwrap();
    e.set_block_kind(uid.clone(), id, crate::BlockKindChoice::Bullet).unwrap();
    ed.select(0, 0);
    type_keys(&mut ed, "# ");
    let saved = e.save_block_edit(&mut ed).unwrap();
    assert_eq!(saved.len(), 2, "ours and the kept twin");
    assert_eq!(kinds(&e, &uid), [BlockKind::Heading { level: 1 }, BlockKind::Bullet]);
    let t = texts(&e, &uid);
    assert_eq!(t[0], "words");
    assert!(t[1].starts_with("↳ also edited on ") && t[1].ends_with("words"), "{t:?}");
    assert_eq!(ids(&e, &uid)[0], id, "ours keeps the id");
}

/// The same kind on both sides is no clash: nothing kept twice.
#[test]
fn the_same_marker_on_both_sides_is_no_clash() {
    let e = engine("marker-same");
    let (uid, id) = note(&e, "words\n");
    let mut ed = e.open_block_edit(uid.clone(), id).unwrap();
    e.set_block_kind(uid.clone(), id, crate::BlockKindChoice::Bullet).unwrap();
    ed.select(0, 0);
    type_keys(&mut ed, "- ");
    assert_eq!(e.save_block_edit(&mut ed).unwrap(), vec![id]);
    assert_eq!(kinds(&e, &uid), [BlockKind::Bullet]);
}

/// The phone's path for the markers core learnt with typed-markers-more:
/// `1. ` or `1) `, `+ `, and a box into an empty bullet.
#[test]
fn a_number_a_plus_and_a_list_box_convert_on_the_phone_too() {
    let e = engine("marker-more");
    let cases: &[(&str, BlockKindView, BlockKind)] = &[
        ("1. ", BlockKindView::Ordered { number: 1 }, BlockKind::Ordered),
        ("1) ", BlockKindView::Ordered { number: 1 }, BlockKind::Ordered),
        ("+ ", BlockKindView::Bullet, BlockKind::Bullet),
        ("- [ ] ", BlockKindView::Todo { done: false }, BlockKind::Todo { done: false }),
        ("+ [x] ", BlockKindView::Todo { done: true }, BlockKind::Todo { done: true }),
    ];
    for (marker, view, stored) in cases {
        let (uid, _, mut ed) = empty(&e);
        type_keys(&mut ed, marker);
        assert_eq!((ed.kind(), ed.text(), ed.caret()), (view.clone(), String::new(), (0, 0)), "{marker:?}");
        type_keys(&mut ed, "task");
        e.save_block_edit(&mut ed).unwrap();
        assert_eq!(kinds(&e, &uid), std::slice::from_ref(stored), "{marker:?}");
        assert_eq!(texts(&e, &uid), ["task"], "{marker:?}");
    }
    // Not a number marker: any number but 1 stays typed text.
    for m in ["1.5 ", "2. ", "24. december"] {
        let (_, _, mut ed) = empty(&e);
        type_keys(&mut ed, m);
        assert_eq!((ed.kind(), ed.text()), (BlockKindView::Paragraph, m.into()), "{m:?}");
    }
}

/// A numbered item typed under others says its place, as the note will
/// number it (reviewer-2's finding): `1. ` under "1. one", "2. two" is 3.
#[test]
fn a_numbered_item_typed_under_others_says_its_place() {
    let e = engine("marker-number-place");
    let uid = e.create_note(None, "SYNC TEST marker".into()).unwrap();
    e.set_markdown(uid.clone(), "1. one\n2. two\n\nthird\n".into()).unwrap();
    let third = ids(&e, &uid)[2];
    let mut ed = e.open_block_edit(uid.clone(), third).unwrap();
    assert_eq!(ed.kind(), BlockKindView::Paragraph);
    ed.select(0, 0);
    type_keys(&mut ed, "1. ");
    assert_eq!(ed.kind(), BlockKindView::Ordered { number: 3 });
    e.save_block_edit(&mut ed).unwrap();
    let v = e.note(uid).unwrap();
    assert_eq!(v.blocks[2].kind, BlockKindView::Ordered { number: 3 }, "the note agrees");
}
