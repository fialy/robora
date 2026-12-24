use super::*;

/// Every note, for tests elsewhere.
pub(crate) fn all(lib: &Library) -> Vec<DocId> {
    all_ids(lib)
}
use learning_skills_core::format::markdown::{from_markdown, to_markdown};

fn lib_with(md: &str) -> (Library, DocId) {
    let mut lib = Library::new();
    let id = lib.create_note("A", None).unwrap();
    lib.get_mut(id).unwrap().blocks = from_markdown(md);
    (lib, id)
}

/// What the AI did: `f` on the library, recorded as one action.
fn ai(lib: &mut Library, notes: &[DocId], f: impl FnOnce(&mut Library)) -> Entry {
    let snap = Snapshot::take(lib, notes);
    f(lib);
    snap.entry(lib).expect("something changed")
}

#[test]
fn undo_gives_back_the_exact_blocks_and_ids_when_nothing_changed_since() {
    let (mut lib, a) = lib_with("one\n\ntwo");
    let before = lib.get(a).unwrap().clone();
    let e = ai(&mut lib, &[a], |lib| lib.get_mut(a).unwrap().blocks = from_markdown("one\n\ntwo, by the AI\n\nthree"));
    let r = undo_in(&mut lib, &e);
    // The undo is an edit: it stamps the note's modified time (Unix
    // seconds), which may be a second past the one it was made in. All
    // else is as before.
    let now = lib.get(a).unwrap();
    assert!(now.modified_at >= before.modified_at);
    let same = Document { modified_at: before.modified_at, ..now.clone() };
    assert_eq!(&same, &before, "the same blocks with the same ids");
    assert_eq!(r.restored, vec![a]);
    assert!(r.twins.is_empty() && r.kept.is_empty());
}

#[test]
fn what_you_typed_after_the_ai_stays_and_a_block_both_changed_keeps_both() {
    let (mut lib, a) = lib_with("one\n\ntwo\n\nthree");
    let ids: Vec<_> = lib.get(a).unwrap().blocks.iter().map(|b| b.id).collect();
    let e = ai(&mut lib, &[a], |lib| {
        let d = lib.get_mut(a).unwrap();
        d.blocks[1].text.text = "two, by the AI".into();
        d.blocks[2].text.text = "three, by the AI".into();
    });
    // You, afterwards: a block the AI didn't touch, and one it did.
    {
        let d = lib.get_mut(a).unwrap();
        d.blocks[0].text.text = "one, by you".into();
        d.blocks[2].text.text = "three, by you".into();
    }
    let r = undo_in(&mut lib, &e);
    let d = lib.get(a).unwrap();
    let md = to_markdown(d);
    assert!(md.contains("one, by you"), "yours stays: {md}");
    assert!(md.contains("two") && !md.contains("two, by the AI"), "the AI's own change goes: {md}");
    assert!(md.contains("three, by you") && md.contains("three"), "both kept where both changed: {md}");
    assert_eq!(d.blocks[0].id, ids[0]);
    assert_eq!(r.twins.len(), 1, "one block kept twice");
}

#[test]
fn undoing_a_new_note_removes_it_unless_you_wrote_in_it() {
    let mut lib = Library::new();
    let p = lib.create_note("P", None).unwrap();
    let snap = Snapshot::take(&lib, &[p]);
    let n = lib.create_note("New", Some(p)).unwrap();
    let e = snap.entry(&lib).unwrap();
    assert_eq!(e.notes.iter().map(|n| (n.id, n.before.is_none())).collect::<Vec<_>>(), vec![(n, true)], "the parent didn't change; the new note did");
    let r = undo_in(&mut lib, &e);
    assert!(lib.get(n).is_none());
    assert_eq!(r.removed, vec![n]);
    // Again, but you wrote in it: it stays.
    let snap = Snapshot::take(&lib, &[p]);
    let n = lib.create_note("New", Some(p)).unwrap();
    let e = snap.entry(&lib).unwrap();
    lib.get_mut(n).unwrap().blocks = from_markdown("mine");
    let r = undo_in(&mut lib, &e);
    assert!(lib.get(n).is_some());
    assert_eq!(r.kept, vec![n]);
}

#[test]
fn a_title_changed_again_since_is_left_and_said() {
    let (mut lib, a) = lib_with("x");
    let e = ai(&mut lib, &[a], |lib| lib.get_mut(a).unwrap().title.text = "AI title".into());
    lib.get_mut(a).unwrap().title.text = "My title".into();
    let r = undo_in(&mut lib, &e);
    assert_eq!(lib.get(a).unwrap().title.text, "My title");
    assert_eq!(r.kept, vec![a]);
    // Unchanged since: it goes back.
    let e = ai(&mut lib, &[a], |lib| lib.get_mut(a).unwrap().title.text = "AI again".into());
    undo_in(&mut lib, &e);
    assert_eq!(lib.get(a).unwrap().title.text, "My title");
}

#[test]
fn nothing_changed_is_no_action_and_the_journal_keeps_the_last_200() {
    let (lib, a) = lib_with("x");
    assert!(Snapshot::take(&lib, &[a]).entry(&lib).is_none());
    let mut j = Journal::default();
    let (mut lib, a) = lib_with("x");
    for i in 0..205 {
        let e = ai(&mut lib, &[a], |lib| lib.get_mut(a).unwrap().blocks = from_markdown(&format!("v{i}")));
        j.push(e);
    }
    assert_eq!(j.entries.len(), 200);
    let newest = j.newest_to_undo(&lib).unwrap();
    let last = j.take_to_undo(newest, &lib).unwrap();
    assert!(to_markdown(&last.notes[0].after.clone().unwrap()).contains("v204"));
    assert_eq!(j.entries.len(), 200, "undone: kept, marked");
    assert!(j.entries.last().unwrap().undone);
}

/// A note `A` whose blocks have ids of their own, as the editor gives
/// them (`from_markdown` alone leaves them all 0).
fn lib_with_ids(md: &str) -> (Library, DocId) {
    let (mut lib, a) = lib_with(md);
    for (i, b) in lib.get_mut(a).unwrap().blocks.iter_mut().enumerate() {
        b.id = learning_skills_core::BlockId(i as u64 + 1);
    }
    (lib, a)
}

/// Block `i` of note `a` with new text, its id kept (as an edit does).
fn reword(lib: &mut Library, a: DocId, i: usize, md: &str) {
    let mut b = from_markdown(md).remove(0);
    let d = lib.get_mut(a).unwrap();
    b.id = d.blocks[i].id;
    d.blocks[i] = b;
}

#[test]
fn each_action_says_what_it_did_in_plain_words() {
    let (mut lib, a) = lib_with_ids("one\n\ntwo\n\nthree");
    let e = ai(&mut lib, &[a], |lib| reword(lib, a, 1, "two, by the AI"));
    assert_eq!(e.what, "Edited 1 paragraph in \u{201C}A\u{201D}");
    let e = ai(&mut lib, &[a], |lib| {
        reword(lib, a, 0, "ONE");
        lib.get_mut(a).unwrap().blocks.pop();
    });
    assert_eq!(e.what, "Edited 2 paragraphs in \u{201C}A\u{201D}", "a changed one and a removed one");
    let e = ai(&mut lib, &[], |lib| {
        lib.create_note("Left hand", Some(a)).unwrap();
    });
    assert_eq!(e.what, "Made \u{201C}Left hand\u{201D} under \u{201C}A\u{201D}");
    let b = lib.create_note("B", None).unwrap();
    let e = ai(&mut lib, &[b], |lib| {
        lib.move_doc(b, Some(a), 0);
    });
    assert_eq!(e.what, "Moved \u{201C}B\u{201D} under \u{201C}A\u{201D}");
    let e = ai(&mut lib, &[b], |lib| {
        lib.get_mut(b).unwrap().title = learning_skills_core::RichText::plain("Bee");
        lib.move_doc(b, None, 0);
    });
    assert_eq!(e.what, "Renamed \u{201C}B\u{201D} to \u{201C}Bee\u{201D}, moved \u{201C}Bee\u{201D} to the top");
    let e = ai(&mut lib, &[], |lib| {
        for t in ["n1", "n2", "n3", "n4", "n5"] {
            lib.create_note(t, None).unwrap();
        }
    });
    assert!(e.what.starts_with("Made \u{201C}n1\u{201D}, made \u{201C}n2\u{201D}, made") && e.what.ends_with(" and 2 more"), "{}", e.what);
}

/// The tint is on the blocks the AI added or changed, not the ones it
/// left alone.
#[test]
fn changed_blocks_are_the_new_and_reworded_ones() {
    let (mut lib, a) = lib_with_ids("one\n\ntwo");
    let ids: Vec<_> = lib.get(a).unwrap().blocks.iter().map(|b| b.id).collect();
    let e = ai(&mut lib, &[a], |lib| {
        reword(lib, a, 1, "two!");
        let mut b = from_markdown("three").remove(0);
        b.id = learning_skills_core::BlockId(9);
        lib.get_mut(a).unwrap().blocks.push(b);
    });
    let changed = e.changed_blocks(a);
    assert_eq!(changed.len(), 2);
    assert_eq!(changed[0], ids[1]);
    assert!(!changed.contains(&ids[0]));
}

/// Undone by hand (⌘Z in the note puts the old blocks back): the entry
/// counts as undone, and the panel's Undo goes past it.
#[test]
fn an_action_put_back_by_hand_counts_as_undone() {
    let (mut lib, a) = lib_with_ids("one\n\ntwo");
    let before = lib.get(a).unwrap().blocks.clone();
    let mut j = Journal::default();
    j.push(ai(&mut lib, &[a], |lib| reword(lib, a, 0, "first")));
    let older = j.entries[0].id;
    j.push(ai(&mut lib, &[a], |lib| reword(lib, a, 1, "second")));
    j.push(Entry::note("Wasn\u{2019}t allowed"));
    let undo_back = |lib: &mut Library, to: Vec<learning_skills_core::Block>| lib.get_mut(a).unwrap().blocks = to;
    assert!(!j.entries[1].is_undone(&lib));
    let after_first = j.entries[1].notes[0].before.clone().unwrap().blocks;
    undo_back(&mut lib, after_first);
    assert!(j.entries[1].is_undone(&lib), "put back by hand");
    assert_eq!(j.newest_to_undo(&lib), Some(older), "past it, and past the refusal");
    assert!(j.take_to_undo(j.entries[1].id, &lib).is_none(), "undone already");
    assert!(j.take_to_undo(j.entries[2].id, &lib).is_none(), "nothing to undo in a refusal");
    let e = j.take_to_undo(older, &lib).unwrap();
    undo_in(&mut lib, &e);
    assert_eq!(lib.get(a).unwrap().blocks, before);
    assert!(j.take_to_undo(older, &lib).is_none(), "not twice");
}

#[test]
fn the_time_is_hours_and_minutes() {
    let t = 1_766_000_000;
    let c = clock(t);
    assert_eq!(c.len(), 5);
    assert_eq!(&c[2..3], ":");
    let local = (t + crate::sidebar::utc_offset(t)).rem_euclid(86_400);
    assert_eq!(c, format!("{:02}:{:02}", local / 3600, local % 3600 / 60));
}

fn place(lib: &Library, id: DocId) -> (Option<DocId>, usize) {
    let p = lib.parent(id);
    let sibs = match p {
        Some(p) => lib.children(p),
        None => lib.roots(),
    };
    (p, sibs.iter().position(|&c| c == id).unwrap())
}

#[test]
fn undoing_a_move_puts_the_note_back_where_it_was() {
    let mut lib = Library::new();
    let a = lib.create_note("A", None).unwrap();
    let b = lib.create_note("B", None).unwrap();
    let x = lib.create_note("X", Some(a)).unwrap();
    lib.create_note("Y", Some(a)).unwrap();
    let before = place(&lib, x);
    let e = ai(&mut lib, &[x, b], |lib| assert!(lib.move_doc(x, Some(b), 0)));
    assert_eq!(place(&lib, x), (Some(b), 0));
    let r = undo_in(&mut lib, &e);
    assert_eq!(place(&lib, x), before, "under A, first, as it was");
    assert_eq!(r.restored, vec![x]);
    // Moved by you since: it stays where you put it, and that's said.
    let e = ai(&mut lib, &[x, b], |lib| assert!(lib.move_doc(x, Some(b), 0)));
    lib.move_doc(x, None, 0);
    let r = undo_in(&mut lib, &e);
    assert_eq!(place(&lib, x), (None, 0));
    assert_eq!(r.kept, vec![x]);
}

#[test]
fn a_reorder_under_the_same_parent_is_undone_too() {
    let mut lib = Library::new();
    let a = lib.create_note("A", None).unwrap();
    let kids: Vec<DocId> = ["1", "2", "3"].iter().map(|t| lib.create_note(*t, Some(a)).unwrap()).collect();
    let e = ai(&mut lib, &[kids[0]], |lib| assert!(lib.move_doc(kids[0], Some(a), 2)));
    assert_eq!(lib.children(a), &[kids[1], kids[2], kids[0]]);
    undo_in(&mut lib, &e);
    assert_eq!(lib.children(a), kids.as_slice());
}

/// An undo that couldn't put everything back says so on its line.
#[test]
fn an_undo_says_what_it_kept() {
    let (mut lib, a) = lib_with("x");
    let b = lib.create_note("B", None).unwrap();
    assert_eq!(undo_line(&lib, &Undone { restored: vec![a], ..Default::default() }), None, "all put back: just \u{201C}Undone\u{201D}");
    assert_eq!(undo_line(&lib, &Undone { twins: vec![(a, 1), (a, 2)], ..Default::default() }).unwrap(), "Undone; both versions kept in \u{201C}A\u{201D}");
    assert_eq!(undo_line(&lib, &Undone { kept: vec![b], ..Default::default() }).unwrap(), "Undone, except \u{201C}B\u{201D}, which you changed since");
    assert_eq!(
        undo_line(&lib, &Undone { twins: vec![(a, 1)], kept: vec![b], ..Default::default() }).unwrap(),
        "Undone; both versions kept in \u{201C}A\u{201D}; except \u{201C}B\u{201D}, which you changed since"
    );
}
