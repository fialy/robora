//! A pulled answer is applied in chunks (`Locked::apply_chunk`), the
//! caller's lock let go between them: a chunk boundary is like a hub
//! answer boundary, which may fall anywhere. Whatever the chunk size, a
//! device ends with the same library; a crash between chunks loses and
//! doubles nothing.

mod common;

use common::*;
use learning_skills_hub::testing::{FakeTransport, fake_hub};
use learning_skills_store::{log, read_library, read_meta_in, write_meta_in};
use learning_skills_sync::{Event, Locked, SyncError, sync_notes_locked};
use rusqlite::Connection;
use std::cell::Cell;

/// A device's database applying in chunks of `chunk`; with `die_at`, the
/// process "dies" when that apply starts (after the ones before it were
/// stored).
struct Chunked<'a> {
    conn: &'a Connection,
    chunk: usize,
    die_at: Option<usize>,
    applies: Cell<usize>,
}

impl Locked for Chunked<'_> {
    fn run<R>(&self, f: impl FnOnce(&Connection) -> Result<R, SyncError>) -> Result<R, SyncError> {
        f(self.conn)
    }
    fn run_apply(&self, f: impl FnOnce(&Connection) -> Result<Vec<Event>, SyncError>) -> Result<Vec<Event>, SyncError> {
        self.applies.set(self.applies.get() + 1);
        if self.die_at == Some(self.applies.get()) {
            return Err(SyncError::Crashed);
        }
        f(self.conn)
    }
    fn apply_chunk(&self) -> usize {
        self.chunk
    }
}

fn chunked(conn: &Connection, chunk: usize) -> Chunked<'_> {
    Chunked { conn, chunk, die_at: None, applies: Cell::new(0) }
}

/// A fresh device of the library, its own database.
fn fresh(name: &str) -> Connection {
    let conn = learning_skills_store::open_in_memory().unwrap();
    write_meta_in(&conn, log::META_DEVICE_NAME, name).unwrap();
    log::enable_sync(&conn, Some(LIBRARY)).unwrap();
    conn
}

/// The library as a reader sees it, without dates (set when applied):
/// the tree in order, each note's slug, title and blocks.
fn view(conn: &Connection) -> String {
    let lib = read_library(conn).unwrap();
    let uid = |id: learning_skills_core::DocId| -> String { conn.query_row("SELECT uid FROM cards WHERE id = ?", [id.0 as i64], |r| r.get(0)).unwrap() };
    lib.card_states()
        .into_iter()
        .map(|(id, c)| {
            let d = lib.get(id).unwrap();
            format!("{} under {:?} at {} {:?} {:?} {:?}\n", uid(id), c.parent.map(uid), c.position, c.slug, c.title, d.blocks.iter().map(|b| &b.text.text).collect::<Vec<_>>())
        })
        .collect()
}

/// A history with every kind of change, from two devices: creations and
/// moves under notes made just before, edits, renames, deletes, and a
/// delete undone by an edit made elsewhere ("an edit never loses to a
/// delete").
fn history() -> learning_skills_hub::SharedHub {
    let hub = fake_hub(LIBRARY);
    let mut mac = Device::new(&hub, "Mac");
    let mut phone = Device::new(&hub, "Phone");
    let mut made: Vec<String> = vec![];
    for i in 0..12 {
        let parent = if i % 4 == 3 { Some(made[i - 1].clone()) } else { None };
        made.push(mac.create(&format!("Note {i}"), parent.as_deref(), &format!("Text {i}.")));
    }
    // Made, then moved under a note made after it.
    let late = mac.create("Late parent", None, "");
    assert!(mac.move_to(&made[0], Some(&late), 0));
    assert!(mac.move_to(&made[5], Some(&made[0]), 0));
    mac.rename(&made[2], "Renamed");
    mac.sync();
    phone.sync();
    // Deleted on the Mac, edited on the phone: restored.
    mac.delete(&made[6]);
    mac.delete(&made[3]); // with a child
    mac.sync();
    phone.set_text(&made[6], "Kept by the phone.");
    phone.sync();
    // More after the restore, so it isn't at the end.
    for i in 12..20 {
        let id = mac.create(&format!("Note {i}"), Some(&made[1]), &format!("Text {i}."));
        mac.set_text(&id, &format!("Text {i}, edited."));
    }
    mac.sync();
    hub
}

#[test]
fn any_chunk_size_gives_the_same_library() {
    let hub = history();
    let mut seen = vec![];
    for chunk in [1, 2, 3, 7, 50, 10_000] {
        let conn = fresh(&format!("Fresh {chunk}"));
        let t = FakeTransport::new(hub.clone());
        let db = chunked(&conn, chunk);
        let r = sync_notes_locked(&db, &t).unwrap();
        assert!(r.pulled > 20, "chunk {chunk}: {} pulled", r.pulled);
        if chunk == 1 {
            assert_eq!(db.applies.get(), r.pulled, "one apply per change");
        }
        seen.push((chunk, view(&conn)));
    }
    let (_, whole) = seen.last().unwrap().clone();
    assert!(whole.contains("Kept by the phone."), "the restore is in it");
    for (chunk, v) in &seen {
        assert_eq!(v, &whole, "chunks of {chunk}");
    }
}

#[test]
fn a_crash_between_chunks_keeps_the_first_and_doubles_nothing() {
    let hub = history();
    let reference = fresh("Reference");
    sync_notes_locked(&chunked(&reference, 10_000), &FakeTransport::new(hub.clone())).unwrap();

    let conn = fresh("Crashing");
    let t = FakeTransport::new(hub.clone());
    let dying = Chunked { conn: &conn, chunk: 5, die_at: Some(2), applies: Cell::new(0) };
    assert!(matches!(sync_notes_locked(&dying, &t), Err(SyncError::Crashed)));
    // The first chunk is stored, its cursor with it, and no further.
    let cursor: u64 = read_meta_in(&conn, log::META_CURSOR).unwrap().parse().unwrap();
    let first_five: u64 = hub.lock().unwrap().pull_rows(None, 5).unwrap().0.last().unwrap().0;
    assert_eq!(cursor, first_five);

    // Started again: the rest, and the same library as one that never crashed.
    sync_notes_locked(&chunked(&conn, 5), &t).unwrap();
    assert_eq!(view(&conn), view(&reference));
    let notes = |c: &Connection| -> i64 { c.query_row("SELECT count(*) FROM cards", [], |r| r.get(0)).unwrap() };
    assert_eq!(notes(&conn), notes(&reference), "nothing twice");
}

/// The guarantee behind "an edit never waits long": however big a hub
/// answer, one `run_apply` (one hold of the caller's lock) applies at
/// most `APPLY_CHUNK` changes. The engine doesn't override
/// `apply_chunk`, so this is its chunk too.
#[test]
fn no_hold_applies_more_than_a_chunk() {
    use learning_skills_sync::APPLY_CHUNK;
    struct Counting<'a> {
        conn: &'a Connection,
        hub: learning_skills_hub::SharedHub,
        most: Cell<usize>,
        holds: Cell<usize>,
    }
    impl Locked for Counting<'_> {
        fn run<R>(&self, f: impl FnOnce(&Connection) -> Result<R, SyncError>) -> Result<R, SyncError> {
            f(self.conn)
        }
        fn run_apply(&self, f: impl FnOnce(&Connection) -> Result<Vec<Event>, SyncError>) -> Result<Vec<Event>, SyncError> {
            let cursor = |c: &Connection| read_meta_in(c, log::META_CURSOR).and_then(|s| s.parse::<u64>().ok());
            let before = cursor(self.conn);
            let r = f(self.conn)?;
            let after = cursor(self.conn).unwrap_or(0);
            // The hub rows this hold took in: those after the old cursor, up to the new.
            let rows = self.hub.lock().unwrap().pull_rows(before, 100_000).unwrap().0;
            let n = rows.iter().filter(|(seq, _)| *seq <= after).count();
            self.most.set(self.most.get().max(n));
            self.holds.set(self.holds.get() + 1);
            Ok(r)
        }
    }
    let hub = fake_hub(LIBRARY);
    let mut mac = Device::new(&hub, "Mac");
    for i in 0..(APPLY_CHUNK * 3 + 7) {
        mac.create(&format!("Note {i}"), None, &format!("Text {i}."));
    }
    mac.sync();
    let total = hub.lock().unwrap().pull_rows(None, 100_000).unwrap().0.len();
    assert!(total > APPLY_CHUNK * 3, "{total} changes on the hub");

    let conn = fresh("Counting");
    let db = Counting { conn: &conn, hub: hub.clone(), most: Cell::new(0), holds: Cell::new(0) };
    let r = sync_notes_locked(&db, &FakeTransport::new(hub.clone())).unwrap();
    assert_eq!(r.pulled, total);
    assert_eq!(db.most.get(), APPLY_CHUNK, "the biggest hold");
    assert!(db.holds.get() > total / APPLY_CHUNK, "{} holds", db.holds.get());
}
