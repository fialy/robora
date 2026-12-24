//! The hub's log fingerprint (restore-cursor-check.md; the owner's yes,
//! 2026-12-23: "Yes, add the fingerprint to the hub's log and the
//! cursor."). Each row's `fp` covers every row before it in that user's
//! and library's log, so a device's cursor names the whole log it read,
//! not one row: a log restored and grown again in another order never
//! passes, even with the same change at the device's seq (wide seed 11).

mod common;

use common::*;
use learning_skills_hub::{CursorCheck, Hub, MemStorage, SharedHub, SqliteStorage, Storage};
use learning_skills_store::change::{Change, Op};
use learning_skills_sync::{Cursor, Transport};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

fn shared(s: Box<dyn Storage>) -> SharedHub {
    Arc::new(Mutex::new(Hub::new(s, "local", LIBRARY)))
}

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lsk-fingerprint-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A rename of note `uid`, as one device would make it.
fn rename(uid: &str, title: &str) -> Change {
    let id = learning_skills_store::log::new_uid();
    let hlc = format!("{:016}.{:06}.dev-a", learning_skills_store::now_ms(), 0);
    Change::new(id, "dev-a".into(), "Mac".into(), hlc, LIBRARY.into(), Op::NoteRenamed { uid: uid.into(), title: title.into() })
}

fn push(hub: &SharedHub, cs: &[Change]) {
    let r = hub.lock().unwrap().push(cs).unwrap();
    assert!(r.stale.is_empty());
}

fn seq_of(hub: &SharedHub, id: &str) -> u64 {
    let (rows, _) = hub.lock().unwrap().pull_rows(None, 10_000).unwrap();
    rows.iter().find(|(_, p)| Change::from_json(p).unwrap().id == id).unwrap().0
}

fn fp(hub: &SharedHub, seq: u64) -> String {
    hub.lock().unwrap().fp_at(seq).unwrap().expect("a fingerprint at that seq")
}

fn check(hub: &SharedHub, after: u64, id: &str, fp: Option<&str>) -> CursorCheck {
    hub.lock().unwrap().check_cursor_with(Some(after), Some(id), fp).unwrap()
}

fn both() -> Vec<SharedHub> {
    vec![shared(Box::<MemStorage>::default()), shared(Box::new(SqliteStorage::in_memory().unwrap()))]
}

/// Seed 11 at the hub: a log grown again in another order, with the same
/// change at the device's seq. The id alone passes (the gap pinned); the
/// fingerprint sends the device back.
#[test]
fn a_log_grown_again_in_another_order_sends_the_device_back() {
    for make in [|| shared(Box::<MemStorage>::default()), || shared(Box::new(SqliteStorage::in_memory().unwrap()))] {
        let (a, b, c) = (rename("n1", "SYNC TEST a"), rename("n2", "SYNC TEST b"), rename("n3", "SYNC TEST c"));
        let first = make();
        push(&first, &[a.clone(), b.clone(), c.clone()]);
        let at = seq_of(&first, &c.id);
        let read = fp(&first, at);
        // Put back from before any of it, then the same changes again,
        // the first two the other way round: `c` lands on the same seq.
        let again = make();
        push(&again, &[b.clone(), a.clone(), c.clone()]);
        assert_eq!(seq_of(&again, &c.id), at, "the same change at the device's seq");
        assert_eq!(check(&again, at, &c.id, None), CursorCheck::Fine, "the id alone can't tell (an older device)");
        assert_eq!(check(&again, at, &c.id, Some(&read)), CursorCheck::WentBack);
        assert_eq!(check(&first, at, &c.id, Some(&read)), CursorCheck::Fine, "the log it read");
    }
}

/// Grown again in the same order: the same fingerprints, so no device is
/// sent back for nothing. (The fingerprint covers the ids and their
/// order, not the payloads: the hub keeps each id once.)
#[test]
fn a_log_grown_again_in_the_same_order_is_fine() {
    let (a, b) = (rename("n1", "SYNC TEST a"), rename("n2", "SYNC TEST b"));
    let (first, again) = (both().remove(1), both().remove(1));
    push(&first, &[a.clone(), b.clone()]);
    push(&again, &[a.clone(), b.clone()]);
    let at = seq_of(&first, &b.id);
    assert_eq!(fp(&first, at), fp(&again, at));
    assert_eq!(check(&again, at, &b.id, Some(&fp(&first, at))), CursorCheck::Fine);
}

/// The chain is per user and library: another library's rows between
/// ours change nothing of ours.
#[test]
fn two_libraries_chains_are_their_own() {
    let s = SqliteStorage::in_memory().unwrap();
    let mut s: Box<dyn Storage> = Box::new(s);
    let (a, b) = (rename("n1", "SYNC TEST a"), rename("n2", "SYNC TEST b"));
    s.append("local", LIBRARY, &a, None).unwrap();
    s.append("local", "another-library", &rename("x", "SYNC TEST other"), None).unwrap();
    s.append("local", LIBRARY, &b, None).unwrap();
    let mut alone: Box<dyn Storage> = Box::new(SqliteStorage::in_memory().unwrap());
    alone.append("local", LIBRARY, &a, None).unwrap();
    alone.append("local", LIBRARY, &b, None).unwrap();
    let last = |st: &dyn Storage| {
        let (rows, _) = st.read("local", LIBRARY, 0, 10, usize::MAX).unwrap();
        st.fp_at("local", LIBRARY, rows.last().unwrap().0).unwrap().unwrap()
    };
    assert_eq!(last(&*s), last(&*alone));
}

/// The exact form, for a hub in another language (FORMAT.md): SHA-256,
/// lowercase hex, of the previous row's fingerprint, a newline, and the
/// change id; the first row's previous is empty.
#[test]
fn the_fingerprint_is_sha256_of_the_previous_and_the_id() {
    use sha2::{Digest, Sha256};
    let hex = |s: String| format!("{:x}", Sha256::digest(s.as_bytes()));
    for hub in both() {
        let (a, b) = (rename("n1", "SYNC TEST a"), rename("n2", "SYNC TEST b"));
        push(&hub, &[a.clone(), b.clone()]);
        let one = hex(format!("\n{}", a.id));
        assert_eq!(fp(&hub, seq_of(&hub, &a.id)), one);
        assert_eq!(fp(&hub, seq_of(&hub, &b.id)), hex(format!("{one}\n{}", b.id)));
    }
}

/// A pull hands out each row's fingerprint; the device keeps the one at
/// its cursor and shows it at the next pull, which the hub then checks.
#[test]
fn a_device_keeps_the_fingerprint_at_its_cursor() {
    for hub in both() {
        let mut mac = Device::new(&hub, "Mac");
        let phone = Device::new(&hub, "iPhone");
        mac.create("SYNC TEST one", None, "first");
        mac.sync();
        phone.sync();
        let cursor = |d: &Device, k: &str| -> Option<String> { learning_skills_store::read_meta_in(&d.conn, k) };
        let at: u64 = cursor(&phone, learning_skills_store::log::META_CURSOR).unwrap().parse().unwrap();
        assert_eq!(cursor(&phone, learning_skills_store::log::META_CURSOR_FP), Some(fp(&hub, at)));
        mac.create("SYNC TEST two", None, "second");
        mac.sync();
        phone.sync();
        let at: u64 = cursor(&phone, learning_skills_store::log::META_CURSOR).unwrap().parse().unwrap();
        assert_eq!(cursor(&phone, learning_skills_store::log::META_CURSOR_FP), Some(fp(&hub, at)), "moved on with the cursor");
    }
}

/// The hub's log as changes, in order.
fn log_of(hub: &SharedHub) -> Vec<Change> {
    let (rows, _) = hub.lock().unwrap().pull_rows(None, 10_000).unwrap();
    rows.iter().map(|(_, p)| Change::from_json(p).unwrap()).collect()
}

fn meta(d: &Device, k: &str) -> Option<String> {
    learning_skills_store::read_meta_in(&d.conn, k)
}

/// A device that read a log is then shown it put back and grown again in
/// another order, with the change it read at its seq: told to start
/// over, it reads it all again and ends with every change (seed 11
/// through a device's own round).
#[test]
fn a_device_shown_a_regrown_log_starts_over_and_gets_every_change() {
    let dir = scratch("regrown");
    let (db, before) = (dir.join("hub.db"), dir.join("before.db"));
    let hub = shared(Box::new(SqliteStorage::open(&db).unwrap()));
    rusqlite::Connection::open(&db).unwrap().execute("VACUUM INTO ?", [before.to_str().unwrap()]).unwrap();
    let mut mac = Device::new(&hub, "Mac");
    let phone = Device::new(&hub, "iPhone");
    let a = mac.create("SYNC TEST a", None, "a");
    mac.create("SYNC TEST b", None, "b");
    mac.create("SYNC TEST c", None, "c");
    mac.sync();
    phone.sync();
    let log = log_of(&hub);
    let read = log.last().unwrap().clone();
    let at = seq_of(&hub, &read.id);
    // Put back from before all of it, then grown again: the notes before
    // the last change the other way round (each note's own changes in
    // their order), the last change last, so it lands on the phone's seq.
    restore(&hub, &db, &before);
    let mut notes: Vec<String> = Vec::new();
    for c in &log[..log.len() - 1] {
        if !notes.contains(&c.uid) {
            notes.push(c.uid.clone());
        }
    }
    notes.reverse();
    let mut regrown: Vec<Change> = notes.iter().flat_map(|n| log[..log.len() - 1].iter().filter(move |c| &c.uid == n).cloned()).collect();
    assert_ne!(regrown.iter().map(|c| &c.id).collect::<Vec<_>>(), log[..log.len() - 1].iter().map(|c| &c.id).collect::<Vec<_>>(), "another order");
    regrown.push(read.clone());
    push(&hub, &regrown);
    assert_eq!(seq_of(&hub, &read.id), at, "the same change at the phone's seq");
    assert_eq!(check(&hub, at, &read.id, None), CursorCheck::Fine, "the id alone passes");
    // A change the phone never had, made after: it must reach the phone.
    mac.rename(&a, "SYNC TEST a renamed");
    mac.sync();
    let report = phone.sync();
    assert!(report.started_over.is_some(), "the phone is told to start over");
    settle(&[&mac, &phone]);
    assert_eq!(phone.title(&a).as_deref(), Some("SYNC TEST a renamed"));
    assert_same(&[&mac, &phone]);
}

/// A crash after a pull's apply and before its commit keeps the cursor
/// and its fingerprint together: both as they were.
#[test]
fn a_crash_after_the_apply_keeps_cursor_and_fingerprint_together() {
    for hub in both() {
        let mut mac = Device::new(&hub, "Mac");
        let phone = Device::new(&hub, "iPhone");
        mac.create("SYNC TEST one", None, "first");
        mac.sync();
        phone.sync();
        let was = (meta(&phone, learning_skills_store::log::META_CURSOR), meta(&phone, learning_skills_store::log::META_CURSOR_FP));
        mac.create("SYNC TEST two", None, "second");
        mac.sync();
        phone.sync_crash(learning_skills_sync::Crash::AfterApply);
        assert_eq!((meta(&phone, learning_skills_store::log::META_CURSOR), meta(&phone, learning_skills_store::log::META_CURSOR_FP)), was);
        phone.sync();
        let at: u64 = meta(&phone, learning_skills_store::log::META_CURSOR).unwrap().parse().unwrap();
        assert_eq!(meta(&phone, learning_skills_store::log::META_CURSOR_FP), Some(fp(&hub, at)));
    }
}

/// A transport to a hub from before the fingerprint: its answers have
/// none, and it never looks at one.
struct OlderHub<'a>(&'a learning_skills_hub::testing::FakeTransport);

impl Transport for OlderHub<'_> {
    fn push(&self, changes: &[Change]) -> Result<learning_skills_sync::PushResult, learning_skills_sync::TransportError> {
        self.0.push(changes)
    }
    fn pull(&self, after: Option<u64>, limit: usize) -> Result<learning_skills_sync::PullResult, learning_skills_sync::TransportError> {
        self.0.pull(after, limit)
    }
    fn pull_from(&self, from: &Cursor, limit: usize) -> Result<learning_skills_sync::PullResult, learning_skills_sync::TransportError> {
        let from = Cursor { after_fp: None, ..from.clone() };
        let mut r = self.0.pull_from(&from, limit)?;
        r.fps.clear();
        Ok(r)
    }
}

/// A newer device with an older hub: it gets no fingerprint, keeps none,
/// sends none, and syncs as before (today's check).
#[test]
fn a_newer_device_with_an_older_hub_keeps_no_fingerprint_and_syncs() {
    for hub in both() {
        let mut mac = Device::new(&hub, "Mac");
        let phone = Device::new(&hub, "iPhone");
        mac.create("SYNC TEST one", None, "first");
        mac.sync();
        phone.sync();
        assert!(meta(&phone, learning_skills_store::log::META_CURSOR_FP).is_some(), "the newer hub gave one");
        mac.create("SYNC TEST two", None, "second");
        mac.sync();
        learning_skills_sync::sync_once(&phone.conn, &OlderHub(&phone.t)).unwrap();
        assert_eq!(meta(&phone, learning_skills_store::log::META_CURSOR_FP), None, "none kept from an older hub");
        assert_same(&[&mac, &phone]);
    }
}

/// An older device with a newer hub sends no fingerprint: today's check,
/// the known gap for that device (not a regression).
#[test]
fn an_older_device_gets_the_check_by_id_alone() {
    let (a, b, c) = (rename("n1", "SYNC TEST a"), rename("n2", "SYNC TEST b"), rename("n3", "SYNC TEST c"));
    let first = both().remove(0);
    push(&first, &[a.clone(), b.clone(), c.clone()]);
    let at = seq_of(&first, &c.id);
    let again = both().remove(0);
    push(&again, &[b, a, c.clone()]);
    let from = Cursor { after: Some(at), after_id: Some(c.id.clone()), acked: None, after_fp: None };
    assert_eq!(again.lock().unwrap().check_pull(&from).unwrap(), CursorCheck::Fine);
}

/// A hub file from before the fingerprint, opened by this build: the
/// column is added and filled in log order, per user and library, as
/// they'd be made fresh; opened again, nothing changes.
#[test]
fn an_older_hub_file_is_filled_once_on_open() {
    let dir = scratch("fill");
    let (old, fresh) = (dir.join("old.db"), dir.join("fresh.db"));
    let cs: Vec<Change> = (0..50).map(|i| rename(&format!("n{}", i % 7), &format!("SYNC TEST {i}"))).collect();
    {
        let c = rusqlite::Connection::open(&old).unwrap();
        c.execute_batch(OLD_SCHEMA).unwrap();
        for (i, ch) in cs.iter().enumerate() {
            let lib = if i % 5 == 0 { "another-library" } else { LIBRARY };
            c.execute(
                "INSERT INTO hub_log(change_id, user_id, library_id, uid, payload, created_at) VALUES (?, 'local', ?, ?, ?, 0)",
                rusqlite::params![ch.id, lib, ch.uid, ch.to_json()],
            )
            .unwrap();
        }
    }
    let mut made: Box<dyn Storage> = Box::new(SqliteStorage::open(&fresh).unwrap());
    for (i, ch) in cs.iter().enumerate() {
        made.append("local", if i % 5 == 0 { "another-library" } else { LIBRARY }, ch, None).unwrap();
    }
    let fps = |p: &Path| -> Vec<(i64, String)> {
        let c = rusqlite::Connection::open(p).unwrap();
        c.prepare("SELECT seq, fp FROM hub_log ORDER BY seq").unwrap().query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect()
    };
    drop(SqliteStorage::open(&old).unwrap());
    let filled = fps(&old);
    assert_eq!(filled, fps(&fresh), "filled as made fresh");
    drop(SqliteStorage::open(&old).unwrap());
    assert_eq!(fps(&old), filled, "a second open changes nothing");
}

/// The fill on a large log, timed (restore-cursor-check.md: the server's
/// accounts, under 5 s for 1,000,000 rows). Run with `--ignored`.
#[test]
#[ignore]
fn the_fill_on_a_million_rows_is_quick() {
    let dir = scratch("fill-big");
    let old = dir.join("old.db");
    {
        let mut c = rusqlite::Connection::open(&old).unwrap();
        c.execute_batch(OLD_SCHEMA).unwrap();
        let tx = c.transaction().unwrap();
        {
            let mut ins = tx.prepare("INSERT INTO hub_log(change_id, user_id, library_id, uid, payload, created_at) VALUES (?, 'local', ?, 'n', '{}', 0)").unwrap();
            for i in 0..1_000_000u32 {
                ins.execute(rusqlite::params![format!("change-{i:08}"), LIBRARY]).unwrap();
            }
        }
        tx.commit().unwrap();
    }
    let t = std::time::Instant::now();
    drop(SqliteStorage::open(&old).unwrap());
    let took = t.elapsed();
    println!("filled 1,000,000 rows in {took:?}");
    assert!(took < std::time::Duration::from_secs(5), "{took:?}");
}

/// `hub_log` as the builds before the fingerprint made it.
const OLD_SCHEMA: &str = "
    CREATE TABLE hub_log (
      seq        INTEGER PRIMARY KEY AUTOINCREMENT,
      change_id  TEXT NOT NULL UNIQUE,
      user_id    TEXT NOT NULL,
      library_id TEXT NOT NULL,
      uid        TEXT NOT NULL DEFAULT '',
      payload    TEXT NOT NULL,
      created_at INTEGER NOT NULL
    );
    CREATE INDEX idx_hub_log_lib ON hub_log(user_id, library_id, seq);
    CREATE TABLE hub_revs (
      user_id    TEXT NOT NULL,
      library_id TEXT NOT NULL,
      uid        TEXT NOT NULL,
      rev        INTEGER NOT NULL,
      PRIMARY KEY (user_id, library_id, uid)
    );
";

fn restore(hub: &SharedHub, db: &Path, from: &Path) {
    let mut h = hub.lock().unwrap();
    *h = Hub::new(Box::new(MemStorage::default()), "local", LIBRARY);
    for ext in ["-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{ext}", db.display()));
    }
    std::fs::copy(from, db).unwrap();
    *h = Hub::new(Box::new(SqliteStorage::open(db).unwrap()), "local", LIBRARY);
}
