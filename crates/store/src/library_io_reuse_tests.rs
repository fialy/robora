//! `read_library_reusing` gives exactly what `read_library` gives, after
//! any mix of changes made by another writer (as a sync batch is), when
//! told which notes changed.

use super::*;
use crate::open_in_memory;
use learning_skills_core::format::markdown::from_markdown;
use std::collections::HashSet;

/// Everything a library holds that a reader can see, for comparing two.
fn view(lib: &Library) -> String {
    let mut out = String::new();
    for (id, card) in lib.card_states() {
        out += &format!("{id:?} {card:?} slug={:?} saved={:?} dirty={}\n", lib.slug(id), lib.saved_card(id), lib.is_dirty(id));
        out += &format!("  {:?}\n", lib.get(id));
    }
    out += &format!("removed={:?} clean={}\n", lib.removed(), lib.is_clean());
    out
}

/// The id the next new note gets: the same in both, or a reused id shows.
fn next_id(mut lib: Library) -> Option<DocId> {
    lib.create_note("probe", None)
}

/// A small deterministic random source (no dependencies).
struct Rng(u64);
impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.0 >> 33) as usize) % n.max(1)
    }
}

fn ids(lib: &Library) -> Vec<DocId> {
    lib.card_states().into_iter().map(|(id, _)| id).collect()
}

/// One random change through `w` (another writer): the notes it changed
/// (blocks, title or itself), as sync's apply reports them.
fn change(w: &mut Library, rng: &mut Rng, n: usize) -> Vec<DocId> {
    let all = ids(w);
    let pick = |rng: &mut Rng| if all.is_empty() { None } else { Some(all[rng.below(all.len())]) };
    match rng.below(6) {
        0 | 1 => {
            let parent = if rng.below(2) == 0 { pick(rng) } else { None };
            let id = w.create_note(format!("New {n}"), parent).unwrap();
            w.get_mut(id).unwrap().blocks = from_markdown(&format!("Made {n}.\n\n- a list\n- of two"));
            vec![id]
        }
        2 => match pick(rng) {
            Some(id) => {
                w.get_mut(id).unwrap().blocks = from_markdown(&format!("Edited {n}, **bold** and `code`."));
                vec![id]
            }
            None => vec![],
        },
        3 => match pick(rng) {
            Some(id) => {
                w.set_title(id, format!("Renamed {n}"));
                vec![id]
            }
            None => vec![],
        },
        4 => match (pick(rng), pick(rng)) {
            // A move: the note's row changes, and its old and new siblings'
            // positions, none of them "changed" notes.
            (Some(id), parent) => {
                let parent = parent.filter(|p| *p != id && !is_under(w, *p, id));
                let index = rng.below(3);
                w.move_doc(id, parent, index);
                vec![id]
            }
            _ => vec![],
        },
        _ => match pick(rng) {
            // A delete: the note and everything under it go.
            Some(id) => {
                w.remove(id);
                vec![id]
            }
            None => vec![],
        },
    }
}

fn is_under(lib: &Library, mut id: DocId, ancestor: DocId) -> bool {
    while let Some(p) = lib.parent(id) {
        if p == ancestor {
            return true;
        }
        id = p;
    }
    false
}

#[test]
fn reusing_blocks_reads_the_same_library_as_reading_it_all() {
    let conn = open_in_memory().unwrap();
    let mut rng = Rng(7);
    let mut seed = read_library(&conn).unwrap();
    for i in 0..30 {
        let parent = if i > 3 && i % 3 == 0 { Some(DocId(1 + (i as u64 % 3))) } else { None };
        let id = seed.create_note(format!("Note {i}"), parent).unwrap();
        seed.get_mut(id).unwrap().blocks = from_markdown(&format!("Text {i}.  \n\nTrailing space and *marks*  "));
    }
    save_changes_in(&conn, &mut seed, 100).unwrap();

    for round in 0..200 {
        // The engine's copy, clean, then another writer's batch.
        let old = read_library(&conn).unwrap();
        let mut w = read_library(&conn).unwrap();
        let mut changed = HashSet::new();
        for k in 0..1 + rng.below(6) {
            changed.extend(change(&mut w, &mut rng, round * 10 + k));
        }
        save_changes_in(&conn, &mut w, 200 + round as i64).unwrap();

        let full = read_library(&conn).unwrap();
        let reused = read_library_reusing(&conn, old, &changed).unwrap();
        assert_eq!(view(&reused), view(&full), "round {round}, changed {changed:?}");
        assert_eq!(next_id(reused), next_id(full), "round {round}");
    }
}

/// Its premise: an old library with something unsaved isn't reused (its
/// blocks may differ from storage); everything is read instead.
#[test]
fn an_old_library_with_unsaved_changes_is_not_reused() {
    let conn = open_in_memory().unwrap();
    let mut lib = read_library(&conn).unwrap();
    let id = lib.create_note("Stored", None).unwrap();
    lib.get_mut(id).unwrap().blocks = from_markdown("as stored");
    save_changes_in(&conn, &mut lib, 1).unwrap();

    let mut old = read_library(&conn).unwrap();
    assert!(old.is_clean());
    old.get_mut(id).unwrap().blocks = from_markdown("typed, not saved");
    assert!(!old.is_clean());
    let read = read_library_reusing(&conn, old, &HashSet::new()).unwrap();
    assert_eq!(read.get(id).unwrap().blocks, read_library(&conn).unwrap().get(id).unwrap().blocks, "storage's text, not the unsaved");

    // A removal waiting to be deleted is unsaved too.
    let mut old = read_library(&conn).unwrap();
    old.remove(id);
    assert!(!old.is_clean());
    assert!(read_library_reusing(&conn, old, &HashSet::new()).unwrap().get(id).is_some());
}

/// Stored blocks that aren't tidy (written by an older app, or by hand)
/// load tidied, the same at the start and in the reload after a sync
/// batch; tidy ones load as stored. The tidy pass's first look must hand
/// every one of these to the whole pass.
#[test]
fn untidy_stored_blocks_load_the_same_at_start_and_after_a_batch() {
    use learning_skills_core::{Block, BlockId, BlockKind, Marks, RichText, Run};
    let rt = |parts: &[(&str, Marks)]| {
        let mut t = RichText::default();
        for (s, m) in parts {
            t.text.push_str(s);
            t.runs.push(Run { len: s.len(), marks: m.clone() });
        }
        t
    };
    let (plain, bold) = (Marks::default(), Marks { bold: true, ..Marks::default() });
    let block = |kind: BlockKind, text: RichText| {
        let mut b = Block::new(BlockId(1), kind);
        b.text = text;
        b
    };
    // (stored, as it loads)
    let notes = [
        (block(BlockKind::Heading { level: 1 }, rt(&[("Heading  ", plain.clone())])), block(BlockKind::Heading { level: 1 }, rt(&[("Heading", plain.clone())]))),
        (block(BlockKind::Text, rt(&[("a ", bold.clone()), ("b", plain.clone())])), block(BlockKind::Text, rt(&[("a", bold.clone()), (" b", plain.clone())]))),
        (block(BlockKind::Text, rt(&[("a", bold.clone()), ("b", bold.clone())])), block(BlockKind::Text, rt(&[("ab", bold.clone())]))),
        (block(BlockKind::Bullet, rt(&[("line \nnext", plain.clone())])), block(BlockKind::Bullet, rt(&[("line\nnext", plain.clone())]))),
        (block(BlockKind::Text, rt(&[("tidy ", plain.clone()), ("bold", bold.clone()), (" end", plain.clone())])), block(BlockKind::Text, rt(&[("tidy ", plain.clone()), ("bold", bold.clone()), (" end", plain.clone())]))),
    ];
    let conn = open_in_memory().unwrap();
    let mut lib = read_library(&conn).unwrap();
    let mut made = vec![];
    for (i, (stored, _)) in notes.iter().enumerate() {
        let id = lib.create_note(format!("Note {i}"), None).unwrap();
        lib.get_mut(id).unwrap().blocks = vec![stored.clone()];
        made.push(id);
    }
    save_changes_in(&conn, &mut lib, 1).unwrap();
    for (id, (stored, _)) in made.iter().zip(&notes) {
        assert_eq!(read_doc_blocks(&conn, id.0 as i64).unwrap()[0].text, stored.text, "stored as written");
    }
    let start = read_library(&conn).unwrap();
    for (id, (_, loads)) in made.iter().zip(&notes) {
        assert_eq!(start.get(*id).unwrap().blocks[0].text, loads.text, "at the start");
    }
    // A batch from another writer changes one note; the reload reads it
    // and reuses (and tidies) the rest.
    let mut w = read_library(&conn).unwrap();
    w.set_title(made[4], "Renamed");
    save_changes_in(&conn, &mut w, 2).unwrap();
    let reused = read_library_reusing(&conn, start, &HashSet::from([made[4]])).unwrap();
    let full = read_library(&conn).unwrap();
    assert_eq!(view(&reused), view(&full));
    for (id, (_, loads)) in made.iter().zip(&notes) {
        assert_eq!(reused.get(*id).unwrap().blocks[0].text, loads.text, "after the batch");
    }
}
