//! A hub that went back (hub-went-back.md; the owner's yes, 2026-12-22):
//! a device's cursor names the change at its seq, and the hub checks that
//! its log still has that change there. A log restored from a backup
//! (then maybe grown again over the same seqs) answers "start over"; an
//! older device, which sends no change id, is told only when its cursor
//! is past the log's end.

mod common;

use common::*;
use learning_skills_hub::{CursorCheck, Hub, MemStorage, SharedHub, SqliteStorage, Storage};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

fn shared(s: Box<dyn Storage>) -> SharedHub {
    Arc::new(Mutex::new(Hub::new(s, "local", LIBRARY)))
}

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lsk-went-back-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// The hub's log as it is now, copied (a backup).
fn backup(db: &Path, to: &Path) {
    let c = rusqlite::Connection::open(db).unwrap();
    c.execute("VACUUM INTO ?", [to.to_str().unwrap()]).unwrap();
}

/// The backup put back over the hub's file, the hub opened again on it.
fn restore(hub: &SharedHub, db: &Path, from: &Path) {
    let mut h = hub.lock().unwrap();
    *h = Hub::new(Box::new(MemStorage::default()), "local", LIBRARY);
    for ext in ["-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{ext}", db.display()));
    }
    std::fs::copy(from, db).unwrap();
    *h = Hub::new(Box::new(SqliteStorage::open(db).unwrap()), "local", LIBRARY);
}

/// The hub's last row: its seq and change id.
fn last(hub: &SharedHub) -> (u64, String) {
    let (rows, _) = hub.lock().unwrap().pull_rows(None, 10_000).unwrap();
    let (seq, payload) = rows.last().unwrap().clone();
    (seq, learning_skills_store::change::Change::from_json(&payload).unwrap().id)
}

fn check(hub: &SharedHub, after: Option<u64>, id: Option<&str>) -> CursorCheck {
    hub.lock().unwrap().check_cursor(after, id).unwrap()
}

#[test]
fn a_cursor_on_the_hubs_own_change_is_fine() {
    for hub in [shared(Box::<MemStorage>::default()), shared(Box::new(SqliteStorage::in_memory().unwrap()))] {
        assert_eq!(check(&hub, None, None), CursorCheck::Fine, "from the start");
        assert_eq!(check(&hub, Some(0), Some("anything")), CursorCheck::Fine, "from the start");
        let mut mac = Device::new(&hub, "Mac");
        mac.create("One", None, "first");
        mac.create("Two", None, "second");
        mac.sync();
        let (seq, id) = last(&hub);
        assert_eq!(check(&hub, Some(seq), Some(&id)), CursorCheck::Fine);
        assert_eq!(check(&hub, Some(seq), None), CursorCheck::Fine, "an older device");
        assert_eq!(check(&hub, Some(seq - 1), None), CursorCheck::Fine);
        assert_eq!(check(&hub, Some(seq), Some("another-change")), CursorCheck::WentBack, "not the change it read there");
    }
}

/// Restored from a backup: a device that had read past it is told to
/// start over; an older one is told only that it's past the end.
#[test]
fn a_restored_log_tells_a_device_that_read_past_it() {
    let dir = scratch("restored");
    let db = dir.join("hub.db");
    let hub = shared(Box::new(SqliteStorage::open(&db).unwrap()));
    let mut mac = Device::new(&hub, "Mac");
    mac.create("Before", None, "in the backup");
    mac.sync();
    backup(&db, &dir.join("backup.db"));
    mac.create("After", None, "not in the backup");
    mac.sync();
    let (seq, id) = last(&hub);
    restore(&hub, &db, &dir.join("backup.db"));
    assert!(last(&hub).0 < seq, "the log went back");
    assert_eq!(check(&hub, Some(seq), Some(&id)), CursorCheck::WentBack);
    assert_eq!(check(&hub, Some(seq), None), CursorCheck::PastEnd, "an older device");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Restored, then grown again over the same seqs: the change at the
/// device's seq is another one, so it's told, and none of the new ones
/// is skipped. An older device can't be told (hub-went-back.md §4).
#[test]
fn a_restored_log_grown_over_the_same_seqs_is_caught_by_the_change_id() {
    let dir = scratch("regrown");
    let db = dir.join("hub.db");
    let hub = shared(Box::new(SqliteStorage::open(&db).unwrap()));
    let mut mac = Device::new(&hub, "Mac");
    mac.create("Before", None, "in the backup");
    mac.sync();
    backup(&db, &dir.join("backup.db"));
    mac.create("After", None, "not in the backup");
    mac.sync();
    let (seq, id) = last(&hub);
    restore(&hub, &db, &dir.join("backup.db"));
    let mut other = Device::new(&hub, "Other");
    for n in 0..5 {
        other.create(&format!("New {n}"), None, "after the restore");
    }
    other.sync();
    assert!(last(&hub).0 > seq, "the new changes took the seqs again");
    assert_eq!(check(&hub, Some(seq), Some(&id)), CursorCheck::WentBack);
    assert_eq!(check(&hub, Some(seq), None), CursorCheck::Fine, "the case an older build can't catch");
    let _ = std::fs::remove_dir_all(&dir);
}
