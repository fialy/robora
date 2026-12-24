//! More block markers typed first (docs/tasks/typed-markers-more.md, the
//! Mac and the phone alike): `1. ` or `1) ` a numbered item (any other
//! number stays typed text), `+ ` a bullet, and `[ ] `, `[] ` or `[x] ` typed into an empty
//! bullet a to-do, so `- [ ] ` typed one key at a time ends as one.

use super::*;

const TODO: BlockKind = BlockKind::Todo { done: false };
const DONE: BlockKind = BlockKind::Todo { done: true };

/// One block of kind `k` with `text`, the caret at `at`.
fn one(k: BlockKind, text: &str, at: usize) -> Core {
    let mut c = Core::empty();
    let mut b = Block::new(BlockId(100), k);
    b.text = RichText::plain(text);
    c.doc.blocks = vec![b];
    c.set_sel(Sel::caret(Pos { block: BlockId(100), offset: at }));
    c
}

/// Keys typed one at a time, as the keyboard does.
fn keys(c: &mut Core, s: &str) {
    for ch in s.chars() {
        c.insert(&ch.to_string());
    }
}

fn shape(c: &Core) -> (BlockKind, String, usize) {
    let b = &c.doc.blocks[0];
    (b.kind.clone(), b.text.text.clone(), c.sel.unwrap().caret.offset)
}

#[test]
fn a_one_and_a_dot_or_bracket_make_a_numbered_item() {
    for m in ["1. ", "1) "] {
        let mut c = one(BlockKind::Text, "", 0);
        keys(&mut c, m);
        assert_eq!(shape(&c), (BlockKind::Ordered, String::new(), 0), "{m:?}");
    }
    // Words after the caret stay, as with the other markers.
    let mut c = one(BlockKind::Text, "first", 0);
    keys(&mut c, "1. ");
    assert_eq!(shape(&c), (BlockKind::Ordered, "first".into(), 0));
}

#[test]
fn a_plus_makes_a_bullet() {
    let mut c = one(BlockKind::Text, "", 0);
    keys(&mut c, "+ ");
    assert_eq!(shape(&c), (BlockKind::Bullet, String::new(), 0));
}

#[test]
fn a_list_marker_then_a_box_makes_a_to_do() {
    for (m, want) in [("- [ ] ", TODO), ("* [ ] ", TODO), ("+ [ ] ", TODO), ("- [x] ", DONE), ("- [] ", TODO)] {
        let mut c = one(BlockKind::Text, "", 0);
        keys(&mut c, m);
        assert_eq!(shape(&c), (want.clone(), String::new(), 0), "{m:?}");
        // And words typed after it are the to-do's.
        keys(&mut c, "task");
        assert_eq!(shape(&c), (want, "task".into(), 4), "{m:?}");
    }
    // A box typed into an empty bullet.
    for (m, want) in [("[ ] ", TODO), ("[] ", TODO), ("[x] ", DONE)] {
        let mut c = one(BlockKind::Bullet, "", 0);
        keys(&mut c, m);
        assert_eq!(shape(&c), (want, String::new(), 0), "{m:?}");
    }
}

#[test]
fn nothing_converts_elsewhere() {
    // A box in a bullet with words, in a numbered item, after words.
    let mut c = one(BlockKind::Bullet, "b", 0);
    keys(&mut c, "[ ] ");
    assert_eq!(shape(&c), (BlockKind::Bullet, "[ ] b".into(), 4));
    let mut c = one(BlockKind::Ordered, "", 0);
    keys(&mut c, "[ ] ");
    assert_eq!(shape(&c), (BlockKind::Ordered, "[ ] ".into(), 4));
    let mut c = one(BlockKind::Text, "x ", 2);
    keys(&mut c, "[ ] ");
    assert_eq!(shape(&c), (BlockKind::Text, "x [ ] ".into(), 6));
    // Not a number marker.
    for (start, m) in [("", "1.5 "), ("", "a. "), ("", "2. "), ("", "10. "), ("", "12. "), ("", "3) "), ("", "1 "), ("x ", "1. "), ("", ". ")] {
        let mut c = one(BlockKind::Text, start, start.len());
        keys(&mut c, m);
        assert_eq!(shape(&c).0, BlockKind::Text, "{start:?}{m:?}");
        assert_eq!(shape(&c).1, format!("{start}{m}"), "{start:?}{m:?}");
    }
    // A date or a year at a line's start stays as typed, words and all.
    for m in ["24. december", "2026. was"] {
        let mut c = one(BlockKind::Text, "", 0);
        keys(&mut c, m);
        assert_eq!(shape(&c), (BlockKind::Text, m.into(), m.len()), "{m:?}");
    }
    // `+` later in a line.
    let mut c = one(BlockKind::Text, "a", 1);
    keys(&mut c, " + ");
    assert_eq!(shape(&c), (BlockKind::Text, "a + ".into(), 4));
}

/// Undo after a marker, typed key by key (core's rule today, as for `- `):
/// the keys and their conversion are one step, so one undo gives back the
/// block as it was before the first key. `- [ ] ` is two conversions, so
/// two steps: the to-do back to an empty bullet, then to the paragraph.
#[test]
fn undo_after_a_new_marker_matches_the_old_ones() {
    for (m, converted) in [("- ", BlockKind::Bullet), ("1. ", BlockKind::Ordered), ("+ ", BlockKind::Bullet)] {
        let mut c = one(BlockKind::Text, "", 0);
        keys(&mut c, m);
        assert_eq!(shape(&c).0, converted, "{m:?} converted first");
        c.undo();
        assert_eq!(shape(&c), (BlockKind::Text, String::new(), 0), "{m:?}");
    }
    let mut c = one(BlockKind::Text, "", 0);
    keys(&mut c, "- [ ] ");
    assert_eq!(shape(&c).0, TODO);
    c.undo();
    assert_eq!(shape(&c), (BlockKind::Bullet, String::new(), 0), "the box first");
    c.undo();
    assert_eq!(shape(&c), (BlockKind::Text, String::new(), 0), "then the bullet");
}
