//! The phone's drawers and breadcrumb (`drawers.rs`): a level of the tree
//! with child counts, a note's parents, recent notes and pins, the last
//! two kept on this device only.

use super::*;
use crate::drawers::{NoteChild, NoteRef};

fn temp_db(name: &str) -> String {
    let d = std::env::temp_dir().join(format!("lsa-engine-drawers-{name}-{}-{}", std::process::id(), learning_skills_core::block::random_block_id()));
    std::fs::create_dir_all(&d).unwrap();
    d.join("library.db").to_string_lossy().into_owned()
}

fn engine_at(db: &str) -> Engine {
    Engine::open(db.to_string(), "Phone".into()).unwrap()
}

/// SYNC TEST notes: a › a1 › a1x, a › a2, and b; their uids.
fn notes(e: &Engine) -> [String; 5] {
    let a = e.create_note(None, "SYNC TEST a".into()).unwrap();
    let a1 = e.create_note(Some(a.clone()), "SYNC TEST a1".into()).unwrap();
    let a1x = e.create_note(Some(a1.clone()), "SYNC TEST a1x".into()).unwrap();
    let a2 = e.create_note(Some(a.clone()), "SYNC TEST a2".into()).unwrap();
    let b = e.create_note(None, "SYNC TEST b".into()).unwrap();
    [a, a1, a1x, a2, b]
}

fn r(uid: &str, title: &str) -> NoteRef {
    NoteRef { uid: uid.into(), title: title.into() }
}

fn titles(v: &[NoteRef]) -> Vec<&str> {
    v.iter().map(|n| n.title.as_str()).collect()
}

/// One level at a time, in the tree's order, each with how many notes are
/// right under it.
#[test]
fn children_are_one_level_with_their_counts() {
    let e = engine_at(&temp_db("children"));
    let [a, a1, a1x, a2, b] = notes(&e);
    let top: Vec<NoteChild> = e.children(None).unwrap().into_iter().filter(|c| c.title.starts_with("SYNC TEST")).collect();
    assert_eq!(top, [NoteChild { uid: a.clone(), title: "SYNC TEST a".into(), child_count: 2 }, NoteChild { uid: b.clone(), title: "SYNC TEST b".into(), child_count: 0 }]);
    assert_eq!(e.children(Some(a.clone())).unwrap(), [NoteChild { uid: a1.clone(), title: "SYNC TEST a1".into(), child_count: 1 }, NoteChild { uid: a2, title: "SYNC TEST a2".into(), child_count: 0 }]);
    assert_eq!(e.children(Some(a1x)).unwrap(), []);
    assert!(matches!(e.children(Some("no-such-note".into())), Err(EngineError::NotFound)));
    // The same as the whole tree says.
    let tree = e.tree().unwrap();
    assert!(tree.iter().any(|n| n.uid == a1 && n.has_children));
}

/// The breadcrumb: the note's parents, the top one first; none at the top.
#[test]
fn parents_are_the_chain_top_first() {
    let e = engine_at(&temp_db("parents"));
    let [a, a1, a1x, _, b] = notes(&e);
    assert_eq!(e.parents(a1x).unwrap(), [r(&a, "SYNC TEST a"), r(&a1, "SYNC TEST a1")]);
    assert_eq!(e.parents(b).unwrap(), []);
    assert!(matches!(e.parents("no-such-note".into()), Err(EngineError::NotFound)));
}

/// Opened notes, the latest first, each once, at most 10; a deleted one
/// isn't listed; kept on this device across a restart, never synced.
#[test]
fn recent_notes_are_this_devices_latest_opened() {
    let db = temp_db("recent");
    let e = engine_at(&db);
    let [a, a1, _, a2, b] = notes(&e);
    for uid in [&a, &a1, &a, &b] {
        e.note_opened(uid.clone()).unwrap();
    }
    assert_eq!(e.recent_notes(10).unwrap(), [r(&b, "SYNC TEST b"), r(&a, "SYNC TEST a"), r(&a1, "SYNC TEST a1")]);
    assert_eq!(titles(&e.recent_notes(2).unwrap()), ["SYNC TEST b", "SYNC TEST a"]);
    e.delete(a1.clone()).unwrap();
    assert_eq!(titles(&e.recent_notes(10).unwrap()), ["SYNC TEST b", "SYNC TEST a"]);
    assert!(matches!(e.note_opened("no-such-note".into()), Err(EngineError::NotFound)));
    // At most 10, the oldest dropped.
    let more: Vec<String> = (0..12).map(|i| e.create_note(Some(a2.clone()), format!("SYNC TEST n{i}")).unwrap()).collect();
    for uid in &more {
        e.note_opened(uid.clone()).unwrap();
    }
    let got = e.recent_notes(50).unwrap();
    assert_eq!(got.len(), 10);
    assert_eq!(got[0].uid, more[11]);
    assert_eq!(got[9].uid, more[2]);
    // A restart keeps them.
    drop(e);
    let e = engine_at(&db);
    assert_eq!(e.recent_notes(1).unwrap()[0].uid, more[11]);
}

/// Pins: in the order he put them, a new one at the end or where he
/// drops it, the same note never twice; unpinned; a deleted note isn't
/// listed; kept on this device across a restart.
#[test]
fn pins_are_this_devices_own_in_his_order() {
    let db = temp_db("pins");
    let e = engine_at(&db);
    let [a, _, a1x, _, b] = notes(&e);
    e.pin(a.clone(), None).unwrap();
    e.pin(b.clone(), None).unwrap();
    e.pin(a1x.clone(), Some(0)).unwrap();
    assert_eq!(e.pinned().unwrap(), [r(&a1x, "SYNC TEST a1x"), r(&a, "SYNC TEST a"), r(&b, "SYNC TEST b")]);
    // Pinned again: moved, not doubled; a place past the end is the end.
    e.pin(a1x.clone(), Some(99)).unwrap();
    assert_eq!(titles(&e.pinned().unwrap()), ["SYNC TEST a", "SYNC TEST b", "SYNC TEST a1x"]);
    e.unpin(b.clone()).unwrap();
    e.unpin(b.clone()).unwrap();
    assert_eq!(titles(&e.pinned().unwrap()), ["SYNC TEST a", "SYNC TEST a1x"]);
    e.delete(a1x).unwrap();
    assert_eq!(titles(&e.pinned().unwrap()), ["SYNC TEST a"]);
    assert!(matches!(e.pin("no-such-note".into(), None), Err(EngineError::NotFound)));
    drop(e);
    let e = engine_at(&db);
    assert_eq!(e.pinned().unwrap(), [r(&a, "SYNC TEST a")]);
}

/// Neither pins nor recent notes are changes to sync.
#[test]
fn pins_and_recent_notes_are_never_synced() {
    let e = engine_at(&temp_db("not-synced"));
    let [a, ..] = notes(&e);
    e.with(|s| Ok(learning_skills_store::log::enable_sync(&s.conn, Some("lib-d"))?)).unwrap();
    let before = e.pending().unwrap();
    e.pin(a.clone(), None).unwrap();
    e.note_opened(a.clone()).unwrap();
    e.unpin(a).unwrap();
    assert_eq!(e.pending().unwrap(), before);
}
