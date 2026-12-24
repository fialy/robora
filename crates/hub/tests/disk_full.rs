//! A sync round on a full disk (disk-full-sync.md, phase 1): each write a
//! round makes fails as a full disk does, and what's left is measured.
//! The rules: the cursor moves only after its batch is applied, a change
//! is marked pushed only after the hub took it, applying twice changes
//! nothing more, and nothing is dropped.
//!
//! Two ways to fill the disk:
//! - writes that grow a database: its size capped (`max_page_count`),
//!   so SQLite itself answers SQLITE_FULL, "database or disk is full";
//! - writes made in place (a mark, the cursor), which a cap never stops:
//!   on a real full disk it's their commit that fails. A TEMP trigger,
//!   on that connection only and nothing stored, refuses them with the
//!   same words.
//!
//! The pictures: the download's write fails with ENOSPC after half the
//! bytes, through `FileOptions::write_file`.

mod common;

use common::{Device, LIBRARY};
use learning_skills_hub::testing::{FakeFiles, FakeTransport, TINY_PNG, fake_hub};
use learning_skills_hub::{Hub, LocalTransport, SharedHub, SqliteStorage, lock};
use learning_skills_store::{assets, log, read_meta_in};
use learning_skills_sync::{FileOptions, SyncError, sync_files, sync_once};
use rusqlite::Connection;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const FULL: &str = "database or disk is full";

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lsa-full-{name}-{}-{}", std::process::id(), learning_skills_core::block::random_block_id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// `conn`'s database may grow no more: every free page used up first, so
/// the next write that needs a page gets SQLITE_FULL.
fn cap(conn: &Connection) {
    conn.execute_batch("VACUUM").unwrap();
    let pages: i64 = conn.query_row("PRAGMA page_count", [], |r| r.get(0)).unwrap();
    let set: i64 = conn.query_row(&format!("PRAGMA max_page_count = {pages}"), [], |r| r.get(0)).unwrap();
    assert_eq!(set, pages);
}

fn uncap(conn: &Connection) {
    let _: i64 = conn.query_row("PRAGMA max_page_count = 1073741823", [], |r| r.get(0)).unwrap();
}

/// A full disk for one in-place write: `table`'s `what` (an UPDATE OF or
/// INSERT, with a WHEN) refused with the full disk's words.
fn refuse(conn: &Connection, name: &str, what: &str) {
    conn.execute_batch(&format!("CREATE TEMP TRIGGER {name} BEFORE {what} BEGIN SELECT RAISE(ABORT, '{FULL}'); END;")).unwrap();
}

fn allow(conn: &Connection, name: &str) {
    conn.execute_batch(&format!("DROP TRIGGER temp.{name}")).unwrap();
}

fn cursor(conn: &Connection) -> Option<u64> {
    read_meta_in(conn, log::META_CURSOR).and_then(|s| s.parse().ok())
}

fn pending(conn: &Connection) -> (i64, i64) {
    conn.query_row("SELECT count(*) FILTER (WHERE pushed = 0), count(*) FILTER (WHERE pushed = 0 AND sent = 1) FROM pending_changes", [], |r| {
        Ok((r.get(0)?, r.get(1)?))
    })
    .unwrap()
}

fn hub_rows(hub: &SharedHub) -> Vec<(u64, String)> {
    lock(hub).pull_rows(None, 100_000).unwrap().0
}

/// The change ids in the hub's log, and whether any came twice.
fn hub_ids(hub: &SharedHub) -> (usize, bool) {
    let rows = hub_rows(hub);
    let ids: std::collections::HashSet<String> =
        rows.iter().map(|(_, p)| learning_skills_store::change::Change::from_json(p).unwrap().id).collect();
    (rows.len(), ids.len() != rows.len())
}

fn big(n: usize) -> String {
    (0..40).map(|i| format!("Paragraph {i} of note {n}: {}", "words ".repeat(30))).collect::<Vec<_>>().join("\n\n")
}

fn on_disk(hub: &SharedHub, name: &str) -> Device {
    Device::on_disk(hub, &FakeFiles::default(), name)
}

fn full(e: &SyncError) -> bool {
    e.to_string().contains(FULL)
}

/// Writes 1: pulled changes applied on a device whose disk is full.
#[test]
fn applying_a_pull_on_a_full_disk() {
    let hub = fake_hub(LIBRARY);
    let mut b = Device::new(&hub, "B");
    for n in 0..30 {
        b.create(&format!("Note {n}"), None, &big(n));
    }
    b.sync();
    let a = on_disk(&hub, "A");
    cap(&a.conn);

    let e = sync_once(&a.conn, &a.t).unwrap_err();
    let notes: i64 = a.conn.query_row("SELECT count(*) FROM cards", [], |r| r.get(0)).unwrap();
    println!("[apply] stops: {e}; cursor {:?}; notes here {notes}", cursor(&a.conn));
    assert!(full(&e), "{e}");
    assert!(learning_skills_sync::is_disk_full(&e), "known as a full disk by its code: {e:?}");
    assert_eq!(cursor(&a.conn), None, "the cursor didn't move past a batch not applied");
    assert_eq!(notes, 0, "the batch rolled back whole");

    uncap(&a.conn);
    let r = sync_once(&a.conn, &a.t).unwrap();
    println!("[apply] next round: pulled {}, cursor {:?}", r.pulled, cursor(&a.conn));
    assert_eq!(a.snapshot(), b.snapshot(), "caught up exactly");
}

/// Writes 2: the cursor saved after a batch applied.
#[test]
fn saving_the_cursor_on_a_full_disk() {
    let hub = fake_hub(LIBRARY);
    let mut b = Device::new(&hub, "B");
    for n in 0..5 {
        b.create(&format!("Note {n}"), None, &format!("Body {n}"));
    }
    b.sync();
    let a = on_disk(&hub, "A");
    refuse(&a.conn, "no_cursor", &format!("INSERT ON meta WHEN NEW.key = '{}'", log::META_CURSOR));

    let e = sync_once(&a.conn, &a.t).unwrap_err();
    let notes: i64 = a.conn.query_row("SELECT count(*) FROM cards", [], |r| r.get(0)).unwrap();
    println!("[cursor] stops: {e}; cursor {:?}; notes here {notes}", cursor(&a.conn));
    assert!(full(&e), "{e}");
    assert_eq!(cursor(&a.conn), None);

    allow(&a.conn, "no_cursor");
    let r = sync_once(&a.conn, &a.t).unwrap();
    println!("[cursor] next round: pulled {} again, cursor {:?}", r.pulled, cursor(&a.conn));
    assert_eq!(a.snapshot(), b.snapshot(), "applied again, nothing doubled");
}

/// Writes 3: our changes marked pushed, after the hub took them.
#[test]
fn marking_changes_pushed_on_a_full_disk() {
    let hub = fake_hub(LIBRARY);
    let mut a = on_disk(&hub, "A");
    for n in 0..5 {
        a.create(&format!("Note {n}"), None, &format!("Body {n}"));
    }
    let before = pending(&a.conn);
    refuse(&a.conn, "no_mark", "UPDATE OF pushed ON pending_changes WHEN NEW.pushed = 1");

    let e = sync_once(&a.conn, &a.t).unwrap_err();
    let (in_hub, twice) = hub_ids(&hub);
    println!("[mark] stops: {e}; pending before {before:?}, after {:?} (unpushed, of them sent); hub log {in_hub}", pending(&a.conn));
    assert!(full(&e), "{e}");
    assert_eq!(pending(&a.conn).0, before.0, "nothing marked pushed");
    assert!(in_hub > 0 && !twice, "the hub took them");

    allow(&a.conn, "no_mark");
    let r = sync_once(&a.conn, &a.t).unwrap();
    let (in_hub_after, twice) = hub_ids(&hub);
    println!("[mark] next round: pushed {} again; hub log {in_hub} -> {in_hub_after}, doubled: {twice}; pending {:?}", r.pushed, pending(&a.conn));
    assert_eq!((in_hub_after, twice), (in_hub, false), "sent again, stored once");
    assert_eq!(pending(&a.conn).0, 0);
    let b = Device::new(&hub, "B");
    b.sync();
    assert_eq!(b.snapshot(), a.snapshot());
}

/// Writes 4: the hub's log on a full disk (the Mac's, or the server's).
#[test]
fn the_hub_s_log_on_a_full_disk() {
    let dir = scratch("hub");
    let db = dir.join("hub.db");
    drop(SqliteStorage::open(&db).unwrap());
    let capped = Connection::open(&db).unwrap();
    cap(&capped);
    let hub: SharedHub = Arc::new(Mutex::new(Hub::new(Box::new(SqliteStorage::with_connection(capped).unwrap()), "local", LIBRARY)));
    let mut a = on_disk(&hub, "A");
    for n in 0..20 {
        a.create(&format!("Note {n}"), None, &big(n));
    }
    let before = pending(&a.conn);
    let t = LocalTransport { hub: hub.clone() };

    let e = sync_once(&a.conn, &t).unwrap_err();
    let (in_hub, _) = hub_ids(&hub);
    println!("[hub log] stops: {e}; hub log {in_hub}; pending before {before:?}, after {:?}", pending(&a.conn));
    assert!(learning_skills_sync::is_disk_full(&e), "the hub's full disk is known as one: {e:?}");
    assert_eq!(in_hub, 0, "the push rolled back whole");
    assert_eq!(pending(&a.conn).0, before.0, "nothing marked pushed");

    // Space again: the same file, opened without the cap.
    *lock(&hub) = Hub::new(Box::new(SqliteStorage::open(&db).unwrap()), "local", LIBRARY);
    let r = sync_once(&a.conn, &t).unwrap();
    let (in_hub, twice) = hub_ids(&hub);
    println!("[hub log] next round: pushed {}; hub log {in_hub}, doubled: {twice}; pending {:?}", r.pushed, pending(&a.conn));
    assert_eq!((in_hub as i64, twice), (before.0, false));
    assert_eq!(pending(&a.conn).0, 0);
    let _ = std::fs::remove_dir_all(dir);
}

fn png(c: u8) -> Vec<u8> {
    let mut b = TINY_PNG.to_vec();
    b.push(c);
    b
}

/// Two devices sharing a hub's pictures: B has `n` pictures, already up.
fn with_pictures(n: u8) -> (SharedHub, FakeFiles, Device, Vec<String>) {
    let hub = fake_hub(LIBRARY);
    let files = FakeFiles::default();
    let mut b = Device::on_disk(&hub, &files, "B");
    let uid = b.create("Pictures", None, "Some pictures.");
    let mut names = vec![];
    for c in 0..n {
        let name = assets::add(&b.conn, &png(c), "png", None).unwrap();
        b.add_image(&uid, &name);
        names.push(name);
    }
    let r = sync_once(&b.conn, &b.t).unwrap();
    assert_eq!(r.files.pushed, n as usize);
    (hub, files, b, names)
}

fn left_over(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir).map_or(vec![], |d| d.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.starts_with('.')).collect())
}

/// Half the bytes, then the disk is full.
fn enospc(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    std::fs::write(path, &bytes[..bytes.len() / 2])?;
    Err(std::io::Error::from_raw_os_error(28))
}

/// Writes 5: a downloaded picture written to a full disk.
#[test]
fn downloading_pictures_to_a_full_disk() {
    let (hub, files, _b, names) = with_pictures(3);
    let a = Device::on_disk(&hub, &files, "A");
    learning_skills_sync::sync_notes(&a.conn, &a.t).unwrap();
    let calls = *a.t.asset_calls.borrow();
    // The notes came; the pictures are missing.
    let full_disk = FileOptions { write_file: enospc, ..FileOptions::default() };
    let r = sync_files(&a.conn, &a.t, &full_disk).unwrap();
    let have: Vec<bool> = names.iter().map(|n| assets::get(&a.conn, n).unwrap().unwrap().have).collect();
    println!(
        "[download] carries on: {} failed, words {:?}; downloads tried {}; marked have {have:?}; hidden files left {:?}; final files {:?}",
        r.failed.len(),
        r.failed.first().map(|f| f.1.to_string()),
        *a.t.asset_calls.borrow() - calls,
        left_over(&a.assets_dir()),
        names.iter().filter(|n| a.assets_dir().join(n).exists()).count()
    );
    assert!(r.disk_full, "the full disk is said");
    assert_eq!(*a.t.asset_calls.borrow() - calls, 1, "the round stopped at the first, not every picture tried");
    assert_eq!(r.failed, vec![], "not a failure of each picture");
    assert!(have.iter().all(|h| !h));
    assert!(left_over(&a.assets_dir()).is_empty(), "no half-written file left");

    let r = sync_files(&a.conn, &a.t, &FileOptions::default()).unwrap();
    println!("[download] next round: ready {}, failed {}", r.ready.len(), r.failed.len());
    assert_eq!((r.ready.len(), r.failed.len()), (3, 0));
    for (c, n) in names.iter().enumerate() {
        assert_eq!(std::fs::read(a.assets_dir().join(n)).unwrap(), png(c as u8));
    }
}

/// Writes 6: a downloaded picture's mark (have = 1) on a full disk.
/// `mark_have` writes the row again in one transaction: the failed
/// insert keeps it as it was (it was lost before the fix).
#[test]
fn marking_a_download_on_a_full_disk() {
    let (hub, files, _b, names) = with_pictures(2);
    let a = Device::on_disk(&hub, &files, "A");
    sync_once(&a.conn, &a.t).unwrap();
    for n in &names {
        let _ = std::fs::remove_file(a.assets_dir().join(n));
    }
    a.conn.execute("UPDATE assets SET have = 0", []).unwrap();
    // mark_have deletes the row, then inserts it marked: the insert fails.
    refuse(&a.conn, "no_have", "INSERT ON assets WHEN NEW.have = 1");

    let r = sync_files(&a.conn, &a.t, &FileOptions::default());
    let files_here = names.iter().filter(|n| a.assets_dir().join(n).exists()).count();
    let rows = names.iter().filter(|n| assets::get(&a.conn, n).unwrap().is_some()).count();
    println!(
        "[have] stops: {:?}; files written {files_here}; picture rows left {rows} of {}; hidden left {:?}",
        r.as_ref().err().map(|e| e.to_string()),
        names.len(),
        left_over(&a.assets_dir())
    );
    let e = r.unwrap_err();
    assert!(full(&e), "{e}");
    assert_eq!(rows, names.len(), "no picture's row lost");

    allow(&a.conn, "no_have");
    let calls = *a.t.asset_calls.borrow();
    let r = sync_files(&a.conn, &a.t, &FileOptions::default()).unwrap();
    println!("[have] next round: ready {}, downloaded again {}", r.ready.len(), *a.t.asset_calls.borrow() - calls);
    assert_eq!(r.ready.len(), 2);
    assert!(names.iter().all(|n| assets::get(&a.conn, n).unwrap().unwrap().have));
}

/// Writes 7: an uploaded picture's pushed mark on a full disk.
#[test]
fn marking_an_upload_on_a_full_disk() {
    let hub = fake_hub(LIBRARY);
    let files = FakeFiles::default();
    let mut a = Device::on_disk(&hub, &files, "A");
    let uid = a.create("Pictures", None, "One.");
    let name = assets::add(&a.conn, &png(9), "png", None).unwrap();
    a.add_image(&uid, &name);
    refuse(&a.conn, "no_pushed", "UPDATE OF pushed ON assets WHEN NEW.pushed = 1");

    let e = sync_once(&a.conn, &a.t).unwrap_err();
    println!(
        "[upload mark] stops: {e}; on the hub {}; marked {}; notes pending {:?}",
        files.lock().unwrap().contains_key(&name),
        assets::get(&a.conn, &name).unwrap().unwrap().pushed,
        pending(&a.conn)
    );
    assert!(full(&e), "{e}");
    assert!(!assets::get(&a.conn, &name).unwrap().unwrap().pushed);

    allow(&a.conn, "no_pushed");
    let r = sync_once(&a.conn, &a.t).unwrap();
    println!("[upload mark] next round: pushed {}, failed {}", r.files.pushed, r.files.failed.len());
    assert_eq!((r.files.pushed, r.files.failed.len()), (1, 0));
    assert_eq!(files.lock().unwrap().get(&name), Some(&png(9)));
}

/// Writes 8: a refused picture's count on a full disk.
#[test]
fn counting_a_refusal_on_a_full_disk() {
    let hub = fake_hub(LIBRARY);
    let files = FakeFiles::default();
    let mut a = Device::on_disk(&hub, &files, "A");
    let uid = a.create("Pictures", None, "One.");
    let name = assets::add(&a.conn, &png(3), "png", None).unwrap();
    a.add_image(&uid, &name);
    // The hub says it isn't a picture: the refusal is counted.
    struct Refusing(FakeTransport);
    impl learning_skills_sync::Transport for Refusing {
        fn push(&self, c: &[learning_skills_store::change::Change]) -> Result<learning_skills_sync::PushResult, learning_skills_sync::TransportError> {
            self.0.push(c)
        }
        fn pull(&self, after: Option<u64>, limit: usize) -> Result<learning_skills_sync::PullResult, learning_skills_sync::TransportError> {
            self.0.pull(after, limit)
        }
        fn put_asset(&self, _: &str, _: &[u8], _: &str) -> Result<(), learning_skills_sync::TransportError> {
            Err(learning_skills_sync::TransportError::Permanent(learning_skills_sync::files::REFUSED_NOT_A_PICTURE.into()))
        }
    }
    let t = Refusing(FakeTransport::with_files(hub.clone(), files.clone()));
    refuse(&a.conn, "no_count", "INSERT ON asset_refusals");

    let e = sync_once(&a.conn, &t).unwrap_err();
    let sha = assets::get(&a.conn, &name).unwrap().unwrap().sha256.unwrap();
    println!("[refusal] stops: {e}; count {}; notes pending {:?}", assets::refusals(&a.conn, &name, &sha).unwrap(), pending(&a.conn));
    assert!(full(&e), "{e}");

    allow(&a.conn, "no_count");
    let r = sync_once(&a.conn, &t).unwrap();
    println!("[refusal] next round: failed {:?}, count {}", r.files.failed.iter().map(|f| f.1.to_string()).collect::<Vec<_>>(), assets::refusals(&a.conn, &name, &sha).unwrap());
    assert_eq!(assets::refusals(&a.conn, &name, &sha).unwrap(), 1);
}

/// A download that fails for its own reason (a bad hash) is said as a
/// download, not as "couldn't be sent".
#[test]
fn a_failed_download_is_a_download() {
    let (hub, files, _b, names) = with_pictures(1);
    files.lock().unwrap().insert(names[0].clone(), b"not the picture".to_vec());
    let a = Device::on_disk(&hub, &files, "A");
    let r = sync_once(&a.conn, &a.t).unwrap();
    assert!(matches!(r.files.failed.as_slice(), [(n, learning_skills_sync::files::PictureProblem::NotDownloaded(_))] if *n == names[0]), "{:?}", r.files.failed);
}
