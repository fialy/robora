//! 8a's migration (docs/tasks/ios-chat.md, "the migration's test plan"):
//! only on libraries these tests make, in the system temp folder.

use super::*;
use sha2::{Digest, Sha256};
use std::cell::Cell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

thread_local! {
    /// Fail the migration after its columns are added (tests only).
    pub static FAIL_MID_MIGRATION: Cell<bool> = const { Cell::new(false) };
    /// Damage the backup right after it's made (tests only), so its
    /// integrity check fails.
    pub static DAMAGED_BACKUP: Cell<bool> = const { Cell::new(false) };
}

/// Junk over a database file's last page: the schema still reads, so
/// only an integrity check finds it.
pub fn damage(db: &Path) {
    let len = std::fs::metadata(db).unwrap().len();
    let page = 4096;
    assert!(len >= 3 * page, "big enough to damage");
    let from = len - page;
    let mut f = std::fs::OpenOptions::new().write(true).open(db).unwrap();
    use std::io::{Seek, Write};
    f.seek(std::io::SeekFrom::Start(from)).unwrap();
    f.write_all(&vec![0xA5; (len - from) as usize]).unwrap();
}

/// A folder of its own in the temp dir, removed when dropped.
struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let d = std::env::temp_dir().join(format!("lsk-chat-sync-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Dir(d)
    }
    fn db(&self) -> PathBuf {
        self.0.join("library.db")
    }
    fn backups(&self) -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = std::fs::read_dir(&self.0)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.file_name().unwrap().to_string_lossy().contains(".pre-chat-sync-") && !p.to_string_lossy().ends_with(".partial"))
            .collect();
        v.sort();
        v
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A library like the owner's in size, made by today's code: `notes`
/// notes, `chats` chats of `lines` lines each, with the awkward ones (a
/// 600 KB reply, multi-byte text and emoji, an empty chat, a resumed
/// session, every kind of line).
fn make(path: &Path, notes: usize, chats: usize, lines: usize) -> Connection {
    let mut conn = crate::open_at(path).unwrap();
    chat_schema(&conn).unwrap();
    {
        let tx = conn.transaction().unwrap();
        for i in 0..notes {
            tx.execute("INSERT INTO cards(title, slug, created_at, modified_at, position) VALUES (?, ?, ?, ?, ?)", params![format!("SYNC TEST note {i}"), format!("n{i}"), 1_700_000_000 + i as i64, 1_700_000_000 + i as i64, i as i64]).unwrap();
        }
        tx.commit().unwrap();
    }
    let kinds = ["user", "assistant", "system", "error"];
    for c in 0..chats {
        let n = if c == 1 { 0 } else { lines };
        let mut ls: Vec<ChatLine> = (0..n).map(|i| ChatLine::new(kinds[i % 4], &format!("SYNC TEST line {c}.{i} – naïve café ✓ 🌳"))).collect();
        if c == 0 && n > 1 {
            ls[1] = ChatLine::new("assistant", &"é🌳x".repeat(600 * 1024 / 7));
        }
        let id = save_chat_in(&mut conn, None, &format!("SYNC TEST chat {c}"), &ls, 1_700_000_000 + c as i64).unwrap();
        if c == 2 {
            set_chat_session_in(&conn, id, Some("session-x")).unwrap();
        }
    }
    conn
}

/// Counts and hashes, never text: per chat its row and a SHA-256 of its
/// lines in order; the note tables' and `meta`'s hashes.
#[derive(Debug, PartialEq)]
struct Shape {
    integrity: String,
    chats: Vec<(i64, String, i64, i64, i64, String)>,
    tables: Vec<(String, i64, String)>,
}

fn table_hash(conn: &Connection, table: &str) -> (String, i64, String) {
    let mut h = Sha256::new();
    let mut n = 0;
    let mut stmt = conn.prepare(&format!("SELECT * FROM {table} ORDER BY 1, 2")).unwrap();
    let cols = stmt.column_count();
    let mut rows = stmt.query([]).unwrap();
    while let Some(r) = rows.next().unwrap() {
        n += 1;
        for i in 0..cols {
            let v: rusqlite::types::Value = r.get(i).unwrap();
            h.update(format!("{v:?}\u{1f}").as_bytes());
        }
        h.update(b"\x1e");
    }
    (table.to_string(), n, format!("{:x}", h.finalize()))
}

fn shape(conn: &Connection) -> Shape {
    let integrity = conn.query_row("PRAGMA integrity_check", [], |r| r.get(0)).unwrap();
    let chats = list_chats_in(conn)
        .unwrap()
        .into_iter()
        .map(|c| {
            let lines = load_chat_in(conn, c.id).unwrap();
            let mut h = Sha256::new();
            for (seq, l) in lines.iter().enumerate() {
                h.update(format!("{seq}\u{1f}{}\u{1f}{}\u{1e}", l.kind, l.text).as_bytes());
            }
            (c.id, c.title, c.created, c.updated, lines.len() as i64, format!("{:x}", h.finalize()))
        })
        .collect();
    let tables = ["cards", "blocks", "pending_changes", "meta"].iter().filter(|t| conn.query_row("SELECT 1 FROM sqlite_master WHERE name = ?", [t], |_| Ok(())).is_ok()).map(|t| table_hash(conn, t)).collect();
    Shape { integrity, chats, tables }
}

/// (chat uids, line uids, line clock times, chats' `deleted`).
type Ids = (Vec<Option<String>>, Vec<Option<String>>, Vec<Option<String>>, Vec<i64>);

fn uids(conn: &Connection) -> Ids {
    let col = |sql: &str| conn.prepare(sql).unwrap().query_map([], |r| r.get::<_, Option<String>>(0)).unwrap().collect::<Result<Vec<_>, _>>().unwrap();
    let deleted = conn.prepare("SELECT deleted FROM chats ORDER BY id").unwrap().query_map([], |r| r.get::<_, i64>(0)).unwrap().collect::<Result<Vec<_>, _>>().unwrap();
    (col("SELECT uid FROM chats ORDER BY id"), col("SELECT uid FROM chat_lines ORDER BY chat_id, seq"), col("SELECT hlc FROM chat_lines ORDER BY chat_id, seq"), deleted)
}

#[test]
fn every_chat_and_line_survives_with_a_uid_once_and_a_backup() {
    let d = Dir::new("size");
    let conn = make(&d.db(), 1600, 300, 66);
    let before = shape(&conn);
    assert_eq!(before.integrity, "ok");
    assert_eq!(before.chats.len(), 300);
    let backup = migrate_chat_sync(&conn).unwrap().expect("a backup");
    assert_eq!(d.backups().iter().map(|p| p.file_name().unwrap().to_owned()).collect::<Vec<_>>(), [backup.file_name().unwrap().to_owned()]);
    // Every chat, every line, byte for byte, in order; nothing else touched.
    assert_eq!(shape(&conn), before);
    let (chats, lines, hlcs, deleted) = uids(&conn);
    assert_eq!(lines.len(), 299 * 66);
    assert!(chats.iter().chain(&lines).all(Option::is_some), "every row has a uid");
    let all: HashSet<&String> = chats.iter().chain(&lines).flatten().collect();
    assert_eq!(all.len(), chats.len() + lines.len(), "all different");
    assert!(lines.iter().flatten().all(|u| uuid::Uuid::parse_str(u).unwrap().get_version_num() == 7), "lines: UUIDv7");
    assert!(hlcs.iter().all(|h| h.as_deref().and_then(crate::hlc::Hlc::parse).is_some()), "a clock time on every line");
    assert!(deleted.iter().all(|&d| d == 0));
    assert!(conn.query_row("SELECT 1 FROM pragma_table_info('chats') WHERE name = 'title_hlc'", [], |_| Ok(())).is_ok(), "title_hlc added");
    // The backup opens with the old schema and the old numbers.
    let old = Connection::open(&backup).unwrap();
    assert!(old.query_row("SELECT 1 FROM pragma_table_info('chats') WHERE name = 'uid'", [], |_| Ok(())).is_err(), "old schema");
    assert_eq!(shape(&old), before);
    // Again: nothing changes, no second backup.
    let ids = uids(&conn);
    assert_eq!(migrate_chat_sync(&conn).unwrap(), None);
    assert_eq!(uids(&conn), ids);
    assert_eq!(shape(&conn), before);
    assert_eq!(d.backups().len(), 1);
}

#[test]
fn the_migration_writes_no_change_to_the_sync_log() {
    let d = Dir::new("log");
    let conn = make(&d.db(), 20, 5, 4);
    crate::log::enable_sync(&conn, None).unwrap();
    let pending = |c: &Connection| c.query_row("SELECT count(*) FROM pending_changes", [], |r| r.get::<_, i64>(0)).unwrap();
    let n = pending(&conn);
    migrate_chat_sync(&conn).unwrap();
    assert_eq!(pending(&conn), n);
}

/// A failure part-way: the old schema and every row as before, and the
/// next open migrates cleanly.
#[test]
fn a_failure_part_way_changes_nothing_and_the_next_open_migrates() {
    let d = Dir::new("fail");
    let conn = make(&d.db(), 50, 10, 6);
    let before = shape(&conn);
    FAIL_MID_MIGRATION.with(|f| f.set(true));
    let r = migrate_chat_sync(&conn);
    FAIL_MID_MIGRATION.with(|f| f.set(false));
    assert!(r.unwrap_err().contains("nothing changed"));
    assert!(conn.query_row("SELECT 1 FROM pragma_table_info('chats') WHERE name = 'uid'", [], |_| Ok(())).is_err(), "old schema");
    assert!(conn.query_row("SELECT 1 FROM pragma_table_info('chat_lines') WHERE name = 'hlc'", [], |_| Ok(())).is_err());
    assert_eq!(shape(&conn), before);
    drop(conn);
    // The next open, later (a backup is never overwritten: one in the
    // same second is refused, and nothing is changed then either).
    std::thread::sleep(std::time::Duration::from_millis(1100));
    let conn = Connection::open(d.db()).unwrap();
    migrate_chat_sync(&conn).unwrap();
    assert_eq!(shape(&conn), before);
    assert!(uids(&conn).1.iter().all(Option::is_some));
}

/// A crash before the commit: SQLite's journal puts the file back.
#[test]
fn a_crash_before_the_commit_leaves_the_old_file() {
    let d = Dir::new("crash");
    let conn = make(&d.db(), 50, 10, 6);
    let before = shape(&conn);
    drop(conn);
    // As the migration does, up to the commit, then the process "dies":
    // the connection goes without committing.
    {
        let c = Connection::open(d.db()).unwrap();
        c.execute_batch("BEGIN IMMEDIATE; ALTER TABLE chats ADD COLUMN uid TEXT; ALTER TABLE chat_lines ADD COLUMN uid TEXT;").unwrap();
        c.execute("UPDATE chat_lines SET uid = 'x' WHERE seq = 0", []).unwrap();
        std::mem::drop(c);
    }
    let conn = Connection::open(d.db()).unwrap();
    assert_eq!(shape(&conn), before);
    assert!(conn.query_row("SELECT 1 FROM pragma_table_info('chats') WHERE name = 'uid'", [], |_| Ok(())).is_err());
}

/// The backup can't be made (the folder is read-only): nothing migrated.
#[test]
fn no_backup_no_migration() {
    let d = Dir::new("nobackup");
    let conn = make(&d.db(), 10, 3, 3);
    let before = shape(&conn);
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&d.0, std::fs::Permissions::from_mode(0o555)).unwrap();
    let r = migrate_chat_sync(&conn);
    std::fs::set_permissions(&d.0, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(r.is_err(), "{r:?}");
    assert!(conn.query_row("SELECT 1 FROM pragma_table_info('chats') WHERE name = 'uid'", [], |_| Ok(())).is_err(), "not migrated");
    assert_eq!(shape(&conn), before);
}

/// Test 3 (backup-copy-bounded.md): a conversion whose backup can't
/// finish (another connection keeps writing) stops at its limit, so the
/// caller's lock is let go: nothing converted, nothing changed, no backup
/// left; the next open, with the writer gone, converts.
#[test]
fn a_conversion_whose_backup_keeps_restarting_waits_for_the_next_open() {
    let d = Dir::new("kept-changing");
    let conn = make(&d.db(), 10, 3, 3);
    conn.execute_batch("CREATE TABLE filler(b BLOB)").unwrap();
    for _ in 0..32 {
        conn.execute("INSERT INTO filler(b) VALUES (randomblob(1048576))", []).unwrap();
    }
    let before = shape(&conn);
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (s, db) = (stop.clone(), d.db());
    let writer = std::thread::spawn(move || {
        let c = Connection::open(&db).unwrap();
        c.busy_timeout(std::time::Duration::from_secs(5)).unwrap();
        while !s.load(std::sync::atomic::Ordering::Relaxed) {
            c.execute("INSERT INTO filler(b) VALUES (randomblob(64))", []).unwrap();
        }
    });
    std::thread::sleep(std::time::Duration::from_millis(50));
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        crate::CONVERSION_LIMIT_FOR_TESTS.with(|l| l.set(Some(std::time::Duration::from_millis(300))));
        let t = std::time::Instant::now();
        let r = migrate_chat_sync(&conn);
        let _ = tx.send((r, t.elapsed(), conn));
    });
    let got = rx.recv_timeout(std::time::Duration::from_secs(10));
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    writer.join().unwrap();
    let (r, took, conn) = got.expect("the conversion's backup ended");
    assert!(r.as_ref().is_err_and(|e| e.contains(crate::BACKUP_KEPT_CHANGING)), "{r:?}");
    assert!(took < std::time::Duration::from_secs(3), "{took:?}");
    assert!(conn.query_row("SELECT 1 FROM pragma_table_info('chats') WHERE name = 'uid'", [], |_| Ok(())).is_err(), "not converted");
    assert_eq!(shape(&conn), before);
    assert!(d.backups().is_empty());
    assert!(std::fs::read_dir(&d.0).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().ends_with(".partial")));
    // The next open: the writer gone, it converts over its backup.
    assert!(migrate_chat_sync(&conn).unwrap().is_some());
    assert!(conn.query_row("SELECT 1 FROM pragma_table_info('chats') WHERE name = 'uid'", [], |_| Ok(())).is_ok());
}

/// Rows written without uids after the migration (a build that didn't
/// know them) are filled on the next open, not migrated twice.
#[test]
fn rows_without_uids_are_filled_on_the_next_open() {
    let d = Dir::new("fill");
    let conn = make(&d.db(), 10, 3, 3);
    migrate_chat_sync(&conn).unwrap();
    // As an older build saves (it knows no uid columns).
    conn.execute_batch(
        "INSERT INTO chats(id, title, created, updated) VALUES (900, 'SYNC TEST later', 1, 1);
         INSERT INTO chat_lines(chat_id, seq, kind, text) VALUES (900, 0, 'user', 'SYNC TEST hi');",
    )
    .unwrap();
    assert!(uids(&conn).0.iter().any(Option::is_none));
    assert_eq!(migrate_chat_sync(&conn).unwrap(), None, "no second backup");
    let (chats, lines, hlcs, _) = uids(&conn);
    assert!(chats.iter().chain(&lines).chain(&hlcs).all(Option::is_some));
    assert_eq!(d.backups().len(), 1);
}

/// A library from before `claude_session`: both migrations, in order.
#[test]
fn a_library_from_before_claude_session_migrates_in_order() {
    let d = Dir::new("older");
    {
        let c = Connection::open(d.db()).unwrap();
        c.execute_batch(
            "CREATE TABLE chats (id INTEGER PRIMARY KEY, title TEXT NOT NULL, created INTEGER NOT NULL, updated INTEGER NOT NULL);
             CREATE TABLE chat_lines (chat_id INTEGER NOT NULL, seq INTEGER NOT NULL, kind TEXT NOT NULL, text TEXT NOT NULL, PRIMARY KEY (chat_id, seq));
             INSERT INTO chats VALUES (1, 'SYNC TEST old', 1, 2);
             INSERT INTO chat_lines VALUES (1, 0, 'user', 'SYNC TEST hi'), (1, 1, 'assistant', 'SYNC TEST hello');",
        )
        .unwrap();
    }
    let conn = Connection::open(d.db()).unwrap();
    migrate_chat_sync(&conn).unwrap();
    assert!(conn.query_row("SELECT 1 FROM pragma_table_info('chats') WHERE name = 'claude_session'", [], |_| Ok(())).is_ok());
    assert_eq!(load_chat_in(&conn, 1).unwrap(), vec![ChatLine::new("user", "SYNC TEST hi"), ChatLine::new("assistant", "SYNC TEST hello")]);
    assert!(uids(&conn).1.iter().all(Option::is_some));
}

/// By hand only: a `.backup` copy of a real library's backup, never the
/// file itself (`LSK_CHAT_SYNC_COPY_OF=<a backup>`): opened read-only,
/// copied into a temp folder, migrated there, checked as above.
#[test]
#[ignore]
fn a_copy_of_a_real_backup() {
    let src = PathBuf::from(std::env::var("LSK_CHAT_SYNC_COPY_OF").expect("LSK_CHAT_SYNC_COPY_OF"));
    let d = Dir::new("real");
    {
        let from = Connection::open_with_flags(&src, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        let mut to = Connection::open(d.db()).unwrap();
        rusqlite::backup::Backup::new(&from, &mut to).unwrap().run_to_completion(256, std::time::Duration::from_millis(1), None).unwrap();
    }
    let conn = Connection::open(d.db()).unwrap();
    chat_schema(&conn).unwrap();
    let before = shape(&conn);
    assert_eq!(before.integrity, "ok");
    let t = std::time::Instant::now();
    migrate_chat_sync(&conn).unwrap();
    eprintln!("chats {}, migrated in {:?}", before.chats.len(), t.elapsed());
    assert_eq!(shape(&conn), before);
    let ids = uids(&conn);
    assert!(ids.0.iter().chain(&ids.1).all(Option::is_some));
    assert_eq!(migrate_chat_sync(&conn).unwrap(), None);
    assert_eq!(uids(&conn), ids);
}

/// A backup that doesn't check out (`PRAGMA integrity_check`): nothing is
/// converted, and the next open tries again with a new backup.
#[test]
fn a_backup_that_fails_its_check_stops_the_conversion() {
    let d = Dir::new("damaged");
    let conn = make(&d.db(), 20, 4, 5);
    let before = shape(&conn);
    DAMAGED_BACKUP.with(|f| f.set(true));
    let r = migrate_chat_sync(&conn);
    DAMAGED_BACKUP.with(|f| f.set(false));
    let e = r.unwrap_err();
    assert!(e.contains("didn't pass its check and was removed"), "said why: {e}");
    assert!(!chats_synced(&conn), "not converted");
    assert_eq!(shape(&conn), before);
    assert!(d.backups().is_empty(), "the damaged backup was removed");
    // Two more failed launches: still none left, and nothing else in the
    // folder was touched.
    DAMAGED_BACKUP.with(|f| f.set(true));
    for _ in 0..2 {
        assert!(migrate_chat_sync(&conn).is_err());
    }
    DAMAGED_BACKUP.with(|f| f.set(false));
    assert!(d.backups().is_empty(), "three failed launches leave no backups");
    assert!(d.db().is_file());
    std::thread::sleep(std::time::Duration::from_millis(1100));
    assert!(migrate_chat_sync(&conn).unwrap().is_some(), "next open: a new backup, converted");
    assert!(chats_synced(&conn));
}

/// A damaged library: no backup (one per launch would fill the disk), not
/// converted, and it says why.
#[test]
fn a_damaged_library_makes_no_backup_and_isnt_converted() {
    let d = Dir::new("damaged-library");
    let conn = make(&d.db(), 200, 20, 10);
    conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(())).unwrap();
    drop(conn);
    damage(&d.db());
    let conn = Connection::open(d.db()).unwrap();
    for _ in 0..3 {
        let e = migrate_chat_sync(&conn).unwrap_err();
        assert!(e.contains("library didn't pass its check"), "{e}");
    }
    assert!(d.backups().is_empty(), "no backups");
    assert!(conn.query_row("SELECT 1 FROM pragma_table_info('chats') WHERE name = 'uid'", [], |_| Ok(())).is_err(), "not converted");
}
