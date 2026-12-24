//! "Back up now": `backup_db` makes a whole, dated copy through SQLite's
//! backup API, also while another connection is using the library.
//! Temporary databases only.

use learning_skills_core::Library;
use learning_skills_store::{BACKUP_LIMIT, backup_db, open_at, read_library, save_changes_in};
use std::path::PathBuf;

struct TempDir(PathBuf);
impl TempDir {
    fn new(name: &str) -> Self {
        let d = std::env::temp_dir().join(format!("lsk-backup-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Self(d)
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn titles(lib: &Library) -> Vec<String> {
    let mut t: Vec<String> = lib.roots().iter().map(|&r| lib.get(r).unwrap().title.text.clone()).collect();
    t.sort();
    t
}

/// A library at `dir/library.db` with three notes, its connection open.
fn library(dir: &TempDir) -> (PathBuf, rusqlite::Connection) {
    let db = dir.0.join("library.db");
    let conn = open_at(&db).unwrap();
    let mut lib = Library::new();
    for t in ["One", "Two", "Three"] {
        lib.create_note(t, None);
    }
    save_changes_in(&conn, &mut lib, 1).unwrap();
    (db, conn)
}

#[test]
fn the_backup_opens_and_has_the_same_notes() {
    let dir = TempDir::new("same");
    let (db, conn) = library(&dir);
    let to = backup_db(&conn, &db, "backup", BACKUP_LIMIT).unwrap().path;
    assert_eq!(to.parent(), db.parent(), "next to the library");
    let name = to.file_name().unwrap().to_string_lossy().into_owned();
    assert!(name.starts_with("library.db.backup-20"), "dated: {name}");
    let copy = rusqlite::Connection::open(&to).unwrap();
    let ok: String = copy.query_row("PRAGMA integrity_check", [], |r| r.get(0)).unwrap();
    assert_eq!(ok, "ok");
    assert_eq!(titles(&read_library(&copy).unwrap()), titles(&read_library(&conn).unwrap()));
}

#[test]
fn a_backup_is_made_while_another_connection_is_reading() {
    let dir = TempDir::new("busy");
    let (db, conn) = library(&dir);
    // A reader in the middle of a transaction (the sync, a search): a
    // checkpoint can't finish, the backup API doesn't need one.
    let reader = rusqlite::Connection::open(&db).unwrap();
    reader.execute_batch("BEGIN").unwrap();
    let _: i64 = reader.query_row("SELECT count(*) FROM cards", [], |r| r.get(0)).unwrap();
    let to = backup_db(&conn, &db, "backup", BACKUP_LIMIT).expect("backed up while a reader is open").path;
    let copy = rusqlite::Connection::open(&to).unwrap();
    assert_eq!(titles(&read_library(&copy).unwrap()), ["One", "Three", "Two"]);
    reader.execute_batch("COMMIT").unwrap();
}

#[test]
fn a_backup_is_one_whole_file() {
    let dir = TempDir::new("one-file");
    let (db, conn) = library(&dir);
    let to = backup_db(&conn, &db, "backup", BACKUP_LIMIT).unwrap().path;
    let names: Vec<String> = std::fs::read_dir(&dir.0)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("library.db.backup-"))
        .collect();
    assert_eq!(names, [to.file_name().unwrap().to_string_lossy().into_owned()], "no -wal, -shm or partial file beside it");
}

/// About 32 MB of filler, so a copy takes many steps.
fn pad(conn: &rusqlite::Connection) {
    conn.execute_batch("CREATE TABLE filler(b BLOB)").unwrap();
    for _ in 0..32 {
        conn.execute("INSERT INTO filler(b) VALUES (randomblob(1048576))", []).unwrap();
    }
}

/// Another connection writing the library without a pause, as sync, the
/// AI and typing can: SQLite starts a copy again after each write.
struct Writer(std::sync::Arc<std::sync::atomic::AtomicBool>, std::thread::JoinHandle<usize>);
impl Writer {
    fn start(db: &std::path::Path) -> Writer {
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (s, db) = (stop.clone(), db.to_path_buf());
        let h = std::thread::spawn(move || {
            let c = rusqlite::Connection::open(&db).unwrap();
            c.busy_timeout(std::time::Duration::from_secs(5)).unwrap();
            let mut n = 0;
            while !s.load(std::sync::atomic::Ordering::Relaxed) {
                c.execute("INSERT INTO filler(b) VALUES (randomblob(64))", []).unwrap();
                n += 1;
            }
            n
        });
        Writer(stop, h)
    }
    fn stop(self) -> usize {
        self.0.store(true, std::sync::atomic::Ordering::Relaxed);
        self.1.join().unwrap()
    }
}

fn backups(dir: &TempDir) -> Vec<String> {
    std::fs::read_dir(&dir.0)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("library.db.backup-"))
        .collect()
}

/// Test 1: a copy while another connection keeps writing stops at its
/// time limit with the "kept changing" error, leaving no partial copy and
/// no backup.
#[test]
fn a_copy_of_a_library_that_keeps_changing_stops_at_its_limit() {
    let dir = TempDir::new("kept-changing");
    let (db, conn) = library(&dir);
    pad(&conn);
    let w = Writer::start(&db);
    std::thread::sleep(std::time::Duration::from_millis(50));
    let (tx, rx) = std::sync::mpsc::channel();
    let at = db.clone();
    std::thread::spawn(move || {
        let t = std::time::Instant::now();
        let r = backup_db(&conn, &at, "backup", std::time::Duration::from_millis(300));
        let _ = tx.send((r, t.elapsed()));
    });
    let got = rx.recv_timeout(std::time::Duration::from_secs(10));
    let writes = w.stop();
    let (r, took) = got.expect("the copy ended");
    assert_eq!(r, Err(learning_skills_store::BACKUP_KEPT_CHANGING.to_string()));
    assert!(took < std::time::Duration::from_secs(3), "{took:?}");
    assert!(writes > 0);
    assert_eq!(backups(&dir), Vec::<String>::new(), "no partial and no backup");
}

/// Test 2: a `.partial` left by an earlier run stays where it is, and the
/// next backup reports it with its size.
#[test]
fn a_partial_left_from_before_is_kept_and_counted() {
    let dir = TempDir::new("leftover");
    let (db, conn) = library(&dir);
    let old = dir.0.join("library.db.backup-20261201-120000Z.partial");
    std::fs::write(&old, vec![0u8; 1234]).unwrap();
    let b = backup_db(&conn, &db, "backup", BACKUP_LIMIT).unwrap();
    assert!(b.path.exists());
    assert_eq!((b.leftovers, b.leftover_bytes), (1, 1234));
    assert_eq!(std::fs::read(&old).unwrap().len(), 1234, "left as it was");
}
