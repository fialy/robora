//! unreadable-body-never-empties.md: a pulled change this build can't
//! apply safely (a note body that won't read, a clock not in the fixed
//! form) changes nothing. The pull stops before it, the cursor waits,
//! and the round says which note and device. A malformed clock already
//! stored reads as the oldest, so the next good change replaces it.

mod common;

use common::*;
use learning_skills_hub::{Hub, SqliteStorage};
use learning_skills_store::change::{Change, Op};
use learning_skills_store::hlc::Hlc;
use learning_skills_store::log::{self, NoteSync};
use learning_skills_store::read_meta_in;
use learning_skills_sync::{SyncError, sync_once};
use rusqlite::{Connection, params};
use std::sync::{Arc, Mutex};

/// A hub in a file, so a test can put a row in its log as it likes.
struct FileHub {
    hub: learning_skills_hub::SharedHub,
    path: std::path::PathBuf,
}

impl FileHub {
    fn new(name: &str) -> FileHub {
        let path = std::env::temp_dir().join(format!("lsa-unreadable-{name}-{}-{}.db", std::process::id(), learning_skills_core::block::random_block_id()));
        let storage = SqliteStorage::open(&path).unwrap();
        FileHub { hub: Arc::new(Mutex::new(Hub::new(Box::new(storage), "local", LIBRARY))), path }
    }

    /// `c` straight into the hub's log, as a misbehaving device's push
    /// would land (the hub doesn't read payloads): its seq.
    fn insert(&self, c: &Change) -> u64 {
        let db = Connection::open(&self.path).unwrap();
        db.execute(
            "INSERT INTO hub_log(change_id, user_id, library_id, uid, payload, created_at) VALUES (?, 'local', ?, ?, ?, 0)",
            params![c.id, LIBRARY, c.uid, c.to_json()],
        )
        .unwrap();
        db.last_insert_rowid() as u64
    }

    fn set(&self, seq: u64, c: &Change) {
        Connection::open(&self.path).unwrap().execute("UPDATE hub_log SET payload = ? WHERE seq = ?", params![c.to_json(), seq as i64]).unwrap();
    }
}

impl Drop for FileHub {
    fn drop(&mut self) {
        for ext in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{ext}", self.path.display()));
        }
    }
}

/// A clock well after every one in the test, from the phone.
fn later() -> String {
    Hlc { wall_ms: learning_skills_store::now_ms() + 60_000, counter: 0, device: "phone-1".into() }.to_string()
}

/// A change from "iPhone" at clock `hlc`.
fn from_phone(id: &str, hlc: &str, op: Op) -> Change {
    Change::new(id.into(), "phone-1".into(), "iPhone".into(), hlc.into(), LIBRARY.into(), op)
}

fn cursor(d: &Device) -> u64 {
    read_meta_in(&d.conn, log::META_CURSOR).and_then(|s| s.parse().ok()).unwrap_or(0)
}

fn rev(d: &Device, uid: &str) -> i64 {
    NoteSync::load(&d.conn, uid).unwrap().unwrap().rev
}

/// The Mac's note with three blocks, on both devices.
fn three_blocks(h: &FileHub) -> (Device, Device, String) {
    let (mut mac, other) = (Device::new(&h.hub, "Mac"), Device::new(&h.hub, "Neovim"));
    let uid = mac.create("SYNC TEST three", None, "one\n\ntwo\n\nthree");
    mac.sync();
    other.sync();
    assert_eq!(mac.texts(&uid).len(), 3);
    (mac, other, uid)
}

fn said(r: Result<learning_skills_sync::SyncReport, SyncError>) -> String {
    match r {
        Err(e @ SyncError::UnreadableChange { .. }) => e.to_string(),
        other => panic!("not said as unreadable: {other:?}"),
    }
}

/// Test 1: a body that won't read leaves the note's three blocks, the
/// cursor before it, and the round names the note and the device.
#[test]
fn an_unreadable_body_leaves_the_note_and_the_cursor() {
    let h = FileHub::new("body");
    let (mac, _, uid) = three_blocks(&h);
    let before = mac.texts(&uid);
    let seq = h.insert(&from_phone("bad-body", &later(), Op::NoteBodySet { uid: uid.clone(), base_rev: rev(&mac, &uid), body: "not json".into() }));
    let msg = said(sync_once(&mac.conn, &mac.t));
    assert_eq!(msg, "A change to “SYNC TEST three” from iPhone couldn't be read, so it wasn't applied. Your note is as it was.");
    assert_eq!(mac.texts(&uid), before);
    assert_eq!(cursor(&mac), seq - 1, "the cursor waits before it");
    // Again: the same.
    said(sync_once(&mac.conn, &mac.t));
    assert_eq!((mac.texts(&uid), cursor(&mac)), (before, seq - 1));
}

/// Test 2: with an unsent edit here (the merge path), the note is as
/// edited, no block dropped or doubled, and nothing new waits to go.
#[test]
fn an_unreadable_body_over_an_unsent_edit_changes_nothing() {
    let h = FileHub::new("merge");
    let (mut mac, _, uid) = three_blocks(&h);
    h.insert(&from_phone("bad-body", &later(), Op::NoteBodySet { uid: uid.clone(), base_rev: rev(&mac, &uid), body: "{\"half\":".into() }));
    mac.edit_block(&uid, 1, "two, edited here");
    let (texts, pending) = (mac.texts(&uid), log::pending(&mac.conn).unwrap().len());
    said(sync_once(&mac.conn, &mac.t));
    assert_eq!(mac.texts(&uid), texts);
    assert_eq!(mac.texts(&uid), ["one", "two, edited here", "three"]);
    // Its own edit went (the push is first); nothing new was logged.
    assert!(log::pending(&mac.conn).unwrap().len() <= pending);
    assert!(log::pending(&mac.conn).unwrap().iter().all(|(_, _, pushed)| *pushed));
}

/// Test 3: a good change before the bad one is applied; one after waits.
#[test]
fn a_good_change_before_it_goes_and_one_after_waits() {
    let h = FileHub::new("order");
    let (mut mac, other, uid) = three_blocks(&h);
    mac.rename(&uid, "SYNC TEST renamed first");
    mac.sync();
    let seq = h.insert(&from_phone("bad-body", &later(), Op::NoteBodySet { uid: uid.clone(), base_rev: rev(&mac, &uid), body: "not json".into() }));
    let after = mac.create("SYNC TEST after", None, "after");
    said(sync_once(&mac.conn, &mac.t));
    said(sync_once(&other.conn, &other.t));
    assert_eq!(other.title(&uid).as_deref(), Some("SYNC TEST renamed first"));
    assert_eq!(other.texts(&uid), ["one", "two", "three"]);
    assert!(other.title(&after).is_none(), "nothing after it");
    assert_eq!(cursor(&other), seq - 1);
}

/// Test 4: the Mac as hub. A phone's push of a bad body reaches the hub
/// through its push, and the Mac's own round (its in-process hub, as
/// `src/phone.rs`) pulls it: its note is unchanged, and it's said.
#[test]
fn the_mac_as_hub_keeps_its_note_when_a_phone_pushes_a_bad_body() {
    let h = FileHub::new("mac-hub");
    let (mac, _, uid) = three_blocks(&h);
    let bad = from_phone("bad-push", &later(), Op::NoteBodySet { uid: uid.clone(), base_rev: rev(&mac, &uid), body: "not json".into() });
    let r = h.hub.lock().unwrap().push(&[bad]).unwrap();
    assert!(r.stale.is_empty(), "the hub took it");
    let msg = said(sync_once(&mac.conn, &mac.t));
    assert!(msg.contains("“SYNC TEST three”") && msg.contains("iPhone"), "{msg}");
    assert_eq!(mac.texts(&uid), ["one", "two", "three"]);
}

/// Test 5: once the change reads (its payload fixed on the hub), it's
/// applied, and pulling it again from before changes nothing more.
#[test]
fn once_it_reads_it_applies_once() {
    let h = FileHub::new("again");
    let (mut a, mac, uid) = three_blocks(&h);
    let base = rev(&mac, &uid);
    let bad = from_phone("fixed", &later(), Op::NoteBodySet { uid: uid.clone(), base_rev: base, body: "not json".into() });
    let seq = h.insert(&bad);
    said(sync_once(&mac.conn, &mac.t));
    // The same change, now with a body: Neovim's note with one word changed.
    a.edit_block(&uid, 0, "one, from the phone");
    let body = log::body_rows(&a.conn, a.id(&uid).unwrap().0 as i64).unwrap();
    h.set(seq, &from_phone("fixed", &bad.hlc, Op::NoteBodySet { uid: uid.clone(), base_rev: base, body }));
    mac.sync();
    let once = mac.snapshot();
    assert_eq!(mac.texts(&uid)[0], "one, from the phone");
    learning_skills_store::write_meta_in(&mac.conn, log::META_CURSOR, &(seq - 1).to_string()).unwrap();
    mac.sync();
    assert_eq!(mac.snapshot(), once);
    assert!(log::pending(&mac.conn).unwrap().iter().all(|(_, _, pushed)| *pushed));
}

/// Clock test 1: a rename whose clock is "zzz" (as text it would beat
/// every real clock for good) isn't applied; the cursor waits; it's said.
#[test]
fn a_rename_with_a_malformed_clock_is_not_applied() {
    let h = FileHub::new("zzz");
    let (mac, _, uid) = three_blocks(&h);
    let seq = h.insert(&from_phone("zzz-rename", "zzz", Op::NoteRenamed { uid: uid.clone(), title: "SYNC TEST taken over".into() }));
    let msg = said(sync_once(&mac.conn, &mac.t));
    assert_eq!(msg, "A change from iPhone couldn't be read, so it wasn't applied.");
    assert_eq!(mac.title(&uid).as_deref(), Some("SYNC TEST three"));
    assert_eq!(cursor(&mac), seq - 1);
}

/// Clock test 2: a move with an empty clock: the same.
#[test]
fn a_move_with_an_empty_clock_is_not_applied() {
    let h = FileHub::new("empty");
    let (mut mac, other, uid) = three_blocks(&h);
    let parent = mac.create("SYNC TEST parent", None, "p");
    mac.sync();
    other.sync();
    let seq = h.insert(&from_phone("empty-move", "", Op::NoteMoved { uid: uid.clone(), parent_uid: Some(parent), order_key: "a0".into() }));
    said(sync_once(&other.conn, &other.t));
    assert_eq!(other.parent(&uid), None);
    assert_eq!(cursor(&other), seq - 1);
}

/// Clock test 4: a stored title clock of "zzz" (an older build's, or
/// copied before the check) reads as the oldest: the next good rename
/// wins, and the title is replaced.
#[test]
fn a_stored_malformed_title_clock_loses_to_the_next_rename() {
    let h = FileHub::new("stored-title");
    let (mut a, mac, uid) = three_blocks(&h);
    mac.conn.execute("UPDATE note_sync SET title_hlc = 'zzz' WHERE uid = ?", [&uid]).unwrap();
    a.rename(&uid, "SYNC TEST renamed after");
    a.sync();
    mac.sync();
    assert_eq!(mac.title(&uid).as_deref(), Some("SYNC TEST renamed after"));
    assert_eq!(NoteSync::load(&mac.conn, &uid).unwrap().unwrap().title_hlc, NoteSync::load(&a.conn, &uid).unwrap().unwrap().title_hlc);
}

/// The same for a place: a stored move clock of "zzz" goes first in the
/// replay, so the next good move gives the note its place.
#[test]
fn a_stored_malformed_move_clock_loses_to_the_next_move() {
    let h = FileHub::new("stored-move");
    let (mut a, mac, uid) = three_blocks(&h);
    let parent = a.create("SYNC TEST parent", None, "p");
    a.sync();
    mac.sync();
    let n = mac.conn.execute("UPDATE moves SET hlc = 'zzz' WHERE uid = ?", [&uid]).unwrap();
    assert!(n > 0, "the note's place is in moves");
    assert!(a.move_to(&uid, Some(&parent), 0));
    a.sync();
    mac.sync();
    assert_eq!(mac.parent(&uid).as_deref(), Some(parent.as_str()));
}
