//! A recording is one solid block, as a picture is: no text goes into it
//! unseen, and while it runs no key ends it.

use super::*;
use crate::RichText;

const CLIP: BlockId = BlockId(2);

/// "above", a recording (`src` empty: still running) holding `hidden`,
/// "below"; the caret at `at`.
fn note(src: &str, hidden: &str, at: (u64, usize)) -> Core {
    let mut blocks = vec![
        Block::new(BlockId(1), BlockKind::Text),
        Block::new(CLIP, BlockKind::Audio { src: src.into(), duration_s: 3. }),
        Block::new(BlockId(3), BlockKind::Text),
    ];
    for (b, t) in blocks.iter_mut().zip(["above", hidden, "below"]) {
        b.text = RichText::plain(t);
    }
    let mut c = Core::new(Document { blocks, ..Document::default() });
    c.set_sel(Sel::caret(Pos { block: BlockId(at.0), offset: at.1 }));
    c
}

fn texts(c: &Core) -> Vec<&str> {
    c.doc.blocks.iter().map(|b| b.text.text.as_str()).collect()
}

fn clip(c: &Core) -> Option<&Block> {
    c.doc.blocks.iter().find(|b| matches!(b.kind, BlockKind::Audio { .. }))
}

#[test]
fn what_is_typed_on_it_goes_into_a_paragraph_below() {
    for src in ["", "/x/a.m4a"] {
        let mut c = note(src, "", (2, 0));
        c.insert("notes");
        assert_eq!(texts(&c), ["above", "", "notes", "below"]);
        // The input method's way (an accent, a composition).
        let mut c = note(src, "", (2, 0));
        c.replace_in_block(CLIP, 0..0, "é");
        assert_eq!(texts(&c), ["above", "", "é", "below"]);
    }
}

/// As a picture: it goes, and the paragraph stays as it is.
#[test]
fn backspace_below_and_delete_above_remove_a_finished_one() {
    for (at, f) in [((3, 0), Core::backspace as fn(&mut Core)), ((1, 5), Core::delete_forward), ((2, 0), Core::backspace)] {
        let mut c = note("/x/a.m4a", "", at);
        let before = c.doc.clone();
        f(&mut c);
        assert_eq!(texts(&c), ["above", "below"], "{at:?}");
        assert!(c.undo());
        assert_eq!(c.doc, before);
    }
}

#[test]
fn no_key_ends_one_that_runs() {
    let keys = [Core::backspace as fn(&mut Core), Core::delete_forward, Core::delete_word_back, Core::delete_word_forward];
    for (at, keys) in [((3, 0), &keys[..1]), ((3, 0), &keys[2..3]), ((1, 5), &keys[1..2]), ((1, 5), &keys[3..]), ((2, 0), &keys[..])] {
        for key in keys {
            let mut c = note("", "", at);
            let before = c.doc.clone();
            key(&mut c);
            assert_eq!(c.doc, before, "{at:?}");
            assert!(!c.can_undo(), "nothing to undo");
        }
    }
    // A list item under it still becomes a paragraph; then nothing.
    let mut c = note("", "", (3, 0));
    c.doc.blocks[2].kind = BlockKind::Bullet;
    c.backspace();
    assert_eq!(c.doc.blocks[2].kind, BlockKind::Text);
    c.backspace();
    assert!(clip(&c).is_some() && c.doc.blocks.len() == 3);
    // Selected with what's around it, it goes.
    let mut c = note("", "", (1, 0));
    c.set_sel(Sel { anchor: Pos { block: BlockId(1), offset: 0 }, caret: Pos { block: BlockId(3), offset: 5 } });
    c.backspace();
    assert!(clip(&c).is_none());
}

/// More than a name can be.
const WORDS: &str = "my notes\nmore";

/// Words an older version put in it: the recording removed, they're a
/// paragraph; no other key touches them unseen.
#[test]
fn words_already_in_one_are_never_lost() {
    for (at, f) in [((3, 0), Core::backspace as fn(&mut Core)), ((1, 5), Core::delete_forward), ((2, 0), Core::backspace), ((2, 0), Core::delete_forward)] {
        let mut c = note("/x/a.m4a", WORDS, at);
        f(&mut c);
        assert_eq!(texts(&c), ["above", WORDS, "below"], "{at:?}");
        assert_eq!(c.doc.blocks[1].kind, BlockKind::Text, "{at:?}");
    }
    // Running: the words stay where they are.
    for f in [Core::backspace as fn(&mut Core), Core::delete_forward, Core::delete_word_forward] {
        let mut c = note("", WORDS, (2, 0));
        f(&mut c);
        assert_eq!(texts(&c), ["above", WORDS, "below"]);
    }
    let mut c = note("", WORDS, (2, WORDS.len()));
    c.delete_back_to(0);
    assert_eq!(texts(&c), ["above", WORDS, "below"]);
    let mut c = note("/x/a.m4a", WORDS, (2, 0));
    c.set_sel(Sel { anchor: Pos { block: CLIP, offset: 0 }, caret: Pos { block: CLIP, offset: WORDS.len() } });
    c.backspace();
    assert_eq!(texts(&c), ["above", WORDS, "below"]);
    // Return shows them, all of them.
    let mut c = note("", WORDS, (2, 3));
    c.split();
    assert_eq!(texts(&c), ["above", "", WORDS, "below"]);
    assert!(clip(&c).is_some());
}

/// Its name stays its own: no key adds to it, takes from it or joins it
/// with what's around, and it goes with the recording.
#[test]
fn no_key_changes_its_name() {
    for (at, f) in [((3, 0), Core::backspace as fn(&mut Core)), ((1, 5), Core::delete_forward), ((2, 0), Core::backspace), ((2, 4), Core::delete_forward), ((2, 4), Core::delete_word_back)] {
        let mut c = note("/x/a.m4a", "Lecture 3", at);
        let before = c.doc.clone();
        f(&mut c);
        assert_eq!(texts(&c), ["above", "below"], "{at:?}");
        assert!(c.undo());
        assert_eq!(c.doc, before, "with its name");
    }
    // On it: the caret goes to the end of what's above; alone in its
    // note, it leaves a paragraph.
    let mut c = note("/x/a.m4a", "Lecture 3", (2, 0));
    c.backspace();
    assert_eq!(c.sel, Some(Sel::caret(Pos { block: BlockId(1), offset: 5 })));
    let mut c = note("/x/a.m4a", "Lecture 3", (2, 0));
    c.doc.blocks = vec![c.doc.blocks[1].clone()];
    c.backspace();
    assert_eq!((texts(&c), &c.doc.blocks[0].kind), (vec![""], &BlockKind::Text));
    for offset in [0, 4, 9] {
        for f in [(|c: &mut Core| c.insert("x")) as fn(&mut Core), |c| c.replace_in_block(CLIP, 0..3, "x"), Core::split, Core::line_break] {
            let mut c = note("/x/a.m4a", "Lecture 3", (2, offset));
            f(&mut c);
            assert_eq!(c.doc.blocks[1].clip_name(), Some("Lecture 3"));
            assert_eq!((c.doc.blocks.len(), c.sel.unwrap().caret.block == CLIP), (4, false), "a paragraph below");
        }
    }
    // Bold, on it and across it.
    let mut c = note("/x/a.m4a", "Lecture 3", (1, 0));
    c.set_sel(Sel { anchor: Pos { block: BlockId(1), offset: 0 }, caret: Pos { block: BlockId(3), offset: 5 } });
    c.toggle_mark(|m| m.bold, |m, on| m.bold = on);
    assert_eq!(c.doc.blocks[1].clip_name(), Some("Lecture 3"));
}

#[test]
fn a_copied_selection_has_its_name() {
    let c = note("/x/a.m4a", "Lecture 3", (1, 0));
    let sel = |a: (u64, usize), b: (u64, usize)| Sel { anchor: Pos { block: BlockId(a.0), offset: a.1 }, caret: Pos { block: BlockId(b.0), offset: b.1 } };
    assert_eq!(c.selected_text(sel((1, 0), (3, 5))), "above\nLecture 3\nbelow");
    assert_eq!(c.selected_text(sel((1, 0), (2, 0))), "above\nLecture 3");
}

#[test]
fn a_stopped_recording_has_its_name_in_every_undo_step() {
    let done = BlockKind::Audio { src: "/x/a.m4a".into(), duration_s: 3. };
    let mut c = note("", "", (3, 0));
    c.insert("typed ");
    assert!(c.end_recording(CLIP, &done, "Recording,\n21 Dec"));
    assert_eq!(c.doc.blocks[1].clip_name(), Some("Recording, 21 Dec"));
    assert!(c.undo());
    assert_eq!(c.doc.blocks[1].clip_name(), Some("Recording, 21 Dec"));
    // Words already in it stay; one that couldn't start is a paragraph.
    let mut c = note("", "my notes", (3, 0));
    c.end_recording(CLIP, &done, "Recording");
    assert_eq!(c.doc.blocks[1].text.text, "my notes");
    let mut c = note("", "", (3, 0));
    c.end_recording(CLIP, &BlockKind::Text, "Recording");
    assert_eq!(texts(&c), ["above", "", "below"]);
}

#[test]
fn a_name_is_one_short_line() {
    for (s, want) in [("  Lecture 3 ", "Lecture 3"), ("a/b ../c", "a/b ../c"), ("a\nb\r\n\tc\u{0}d\u{2028}e", "a b c d e"), (" \n ", "")] {
        assert_eq!(crate::clean_clip_name(s), want);
    }
    assert_eq!(crate::clean_clip_name(&"é".repeat(300)).chars().count(), 100);
}

#[test]
fn the_arrow_steps_over_it() {
    let mut c = note("/x/a.m4a", "my notes", (2, 0));
    c.move_right();
    assert_eq!(c.sel, Some(Sel::caret(Pos { block: BlockId(3), offset: 0 })));
    c.move_left();
    assert_eq!(c.sel.unwrap().caret.block, CLIP);
    c.move_left();
    assert_eq!(c.sel, Some(Sel::caret(Pos { block: BlockId(1), offset: 5 })));
}

#[test]
fn the_caret_goes_below_a_new_recording() {
    let mut c = note("", "", (2, 0));
    c.caret_below(CLIP);
    assert_eq!(c.sel, Some(Sel::caret(Pos { block: BlockId(3), offset: 0 })));
    assert_eq!(c.doc.blocks.len(), 3);
    // Nothing below, or not a paragraph: one is made.
    c.doc.blocks[2].kind = BlockKind::Bullet;
    c.caret_below(CLIP);
    assert_eq!(texts(&c), ["above", "", "", "below"]);
    c.insert("notes");
    assert_eq!(texts(&c), ["above", "", "notes", "below"]);
}

#[test]
fn a_rename_is_one_undo_step() {
    let mut c = note("/x/a.m4a", "", (1, 0));
    assert!(c.rename_clip(BlockId(2), "  Lecture\n3 "));
    assert_eq!(texts(&c)[1], "Lecture 3");
    let rev = c.revision();
    assert!(!c.rename_clip(BlockId(2), "Lecture 3 "), "the same: no undo step");
    assert_eq!(c.revision(), rev);
    assert!(c.rename_clip(BlockId(2), " "));
    assert_eq!(c.doc.blocks[1].text, RichText::default(), "none of its own");
    assert!(c.undo());
    assert_eq!(texts(&c)[1], "Lecture 3");
    assert!(c.undo());
    assert_eq!(texts(&c)[1], "");
    assert!(!c.rename_clip(BlockId(1), "x"), "a paragraph");
    let mut c = note("", "", (1, 0));
    assert!(!c.rename_clip(BlockId(2), "x"), "one that runs");
}

#[test]
fn a_rename_never_loses_hidden_words() {
    let mut c = note("/x/a.m4a", WORDS, (1, 0));
    let before = c.doc.blocks.clone();
    assert!(!c.rename_clip(BlockId(7), "x"));
    assert!(c.rename_clip(BlockId(2), "Lecture 3"));
    assert_eq!(c.doc.blocks[1].clip_name(), Some("Lecture 3"));
    assert_eq!((c.doc.blocks[2].text.text.as_str(), &c.doc.blocks[2].kind), (WORDS, &BlockKind::Text), "under it");
    assert_eq!(c.doc.blocks.len(), before.len() + 1);
    assert!(c.undo());
    assert_eq!(c.doc.blocks, before, "one undo step");
}

/// Its menu's Delete: also one that runs, which no key ends.
#[test]
fn delete_takes_it_out() {
    for src in ["/x/a.m4a", ""] {
        let mut c = note(src, "", (1, 0));
        let before = c.doc.blocks.clone();
        assert!(c.remove_clip(BlockId(2)));
        assert!(c.doc.blocks.iter().all(|b| b.id != BlockId(2)));
        assert!(c.sel.is_some_and(|s| c.doc.blocks.iter().any(|b| b.id == s.caret.block)));
        assert!(c.undo());
        assert_eq!(c.doc.blocks, before);
    }
    let mut c = note("/x/a.m4a", WORDS, (1, 0));
    assert!(c.remove_clip(BlockId(2)));
    assert_eq!((texts(&c)[1], &c.doc.blocks[1].kind), (WORDS, &BlockKind::Text));
    assert!(!c.remove_clip(BlockId(1)), "only a recording");
}

/// Record Again: the new take in the same block, its name kept, one undo
/// step; nothing for a block that's no finished recording, or the same take.
#[test]
fn a_retake_is_one_undo_step_and_keeps_the_name() {
    let mut c = note("/audio/old.m4a", "SYNC TEST talk", (1, 0));
    let new = BlockKind::Audio { src: "/audio/new.m4a".into(), duration_s: 9. };
    assert!(c.retake(CLIP, &new));
    assert_eq!(clip(&c).unwrap().kind, new);
    assert_eq!(texts(&c), ["above", "SYNC TEST talk", "below"]);
    assert_eq!(clip(&c).unwrap().id, CLIP);
    assert!(c.undo());
    assert_eq!(clip(&c).unwrap().kind, BlockKind::Audio { src: "/audio/old.m4a".into(), duration_s: 3. });
    assert!(!c.undo(), "one step");
    assert!(c.redo());
    assert_eq!(clip(&c).unwrap().kind, new);
    assert!(!c.retake(CLIP, &new), "the same take: no step");
    assert!(!c.retake(BlockId(1), &new), "a paragraph");
    assert!(!c.retake(CLIP, &BlockKind::Text), "only a take");
    let mut running = note("", "", (1, 0));
    assert!(!running.retake(CLIP, &new), "one still being recorded");
}

/// Record Again cut off: the take goes below, in a block of its own,
/// one undo step; the recording above keeps its take and name.
#[test]
fn a_cut_off_retake_goes_below() {
    let mut c = note("/audio/old.m4a", "SYNC TEST talk", (1, 0));
    let new = BlockKind::Audio { src: "/audio/new.m4a".into(), duration_s: 9. };
    let mut take = Block::new(BlockId(77), new.clone());
    take.text = RichText::plain("SYNC TEST talk (new take)");
    assert!(c.add_take_below(CLIP, &take));
    assert_eq!(texts(&c), ["above", "SYNC TEST talk", "SYNC TEST talk (new take)", "below"]);
    assert_eq!(c.doc.blocks[1].kind, BlockKind::Audio { src: "/audio/old.m4a".into(), duration_s: 3. });
    assert_eq!(c.doc.blocks[2].kind, new);
    assert_eq!(c.doc.blocks[2].id, BlockId(77));
    assert!(!c.add_take_below(CLIP, &take), "its id is taken now");
    assert!(c.undo());
    assert_eq!(texts(&c), ["above", "SYNC TEST talk", "below"]);
    assert!(!c.add_take_below(BlockId(1), &take), "only below a recording");
}
