//! The library's storage: SQLite, no GPUI, no platform paths (the caller
//! passes the database's path). The desktop app, the MCP server, and
//! later iOS and Android all read and write through it.
//!
//! - `library_io`: notes and their blocks (`cards`, `blocks`, `links`).
//! - `study`: study sessions.
//! - `log`: the change log a save fills once sync is on, and the per-note
//!   sync state the sync engine reads and writes.
//! - `frac`, `hlc`, `change`: order keys, clocks and change payloads.

pub mod ai_marks;
pub mod assets;
pub mod audio;
pub mod backups;
pub mod block_row;
pub mod change;
pub mod chat;
pub mod files;
pub mod frac;
pub mod hlc;
pub mod library_io;
pub mod log;
pub mod quiz;
pub mod study;
pub mod trash;
pub mod vault_import;

pub use library_io::*;

use rusqlite::{Connection, params};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Open the database at `path` (creating it and its folder if needed) and
/// bring its schema up to date. Before a migration that rewrites existing
/// notes (`log::migrate_ids`), the file is copied next to itself.
pub fn open_at(path: &Path) -> rusqlite::Result<Connection> {
    if let Some(dir) = path.parent() {
        let _ = fs::create_dir_all(dir);
    }
    let conn = Connection::open(path)?;
    // WAL mode keeps writes concurrent with reads and halves commit latency.
    let _ = conn.pragma_update(None, "journal_mode", "WAL");
    init(&conn)?;
    Ok(conn)
}

/// A database in memory, with the schema (tests, the sync harness).
pub fn open_in_memory() -> rusqlite::Result<Connection> {
    let conn = Connection::open_in_memory()?;
    init(&conn)?;
    Ok(conn)
}

fn init(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS cards (
          id         INTEGER PRIMARY KEY,
          parent     INTEGER,
          position   INTEGER NOT NULL DEFAULT 0,
          slug       TEXT NOT NULL DEFAULT '',
          title      TEXT NOT NULL DEFAULT '',
          body_xml   TEXT NOT NULL DEFAULT '',
          created_at INTEGER NOT NULL,
          modified_at INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_cards_parent ON cards(parent);
        -- Per-block rows (Notion-style). One row per block for every doc.
        -- `parent_block` is NULL for top-level blocks; set for children of
        -- nesting kinds (Quote/Callout/Columns). `position` orders siblings.
        -- `id` here is our in-memory `BlockId` (unique only within a doc),
        -- so SQLite's implicit `rowid` is the real primary key and we
        -- enforce per-doc uniqueness via the unique index below.
        CREATE TABLE IF NOT EXISTS blocks (
          id           INTEGER NOT NULL,
          doc_id       INTEGER NOT NULL,
          parent_block INTEGER,
          position     INTEGER NOT NULL,
          kind         TEXT NOT NULL,
          text         TEXT NOT NULL DEFAULT '',
          runs_json    TEXT NOT NULL DEFAULT '',
          attrs_json   TEXT NOT NULL DEFAULT '',
          depth        INTEGER NOT NULL DEFAULT 0
        );
        CREATE UNIQUE INDEX IF NOT EXISTS idx_blocks_doc_id
          ON blocks(doc_id, id);
        CREATE INDEX IF NOT EXISTS idx_blocks_doc_pos
          ON blocks(doc_id, parent_block, position);
        CREATE TABLE IF NOT EXISTS links (
          from_id   INTEGER NOT NULL,
          to_slug   TEXT NOT NULL,
          to_anchor TEXT NOT NULL DEFAULT '',
          PRIMARY KEY (from_id, to_slug, to_anchor)
        );
        CREATE INDEX IF NOT EXISTS idx_links_to ON links(to_slug);
        CREATE TABLE IF NOT EXISTS meta (
          key   TEXT PRIMARY KEY,
          value TEXT NOT NULL
        );
        ",
    )?;
    // Live migration: add `slug` to pre-existing DBs that don't have it.
    let has_slug: bool = conn
        .query_row("SELECT 1 FROM pragma_table_info('cards') WHERE name = 'slug'", [], |_| Ok(true))
        .unwrap_or(false);
    if !has_slug {
        let _ = conn.execute("ALTER TABLE cards ADD COLUMN slug TEXT NOT NULL DEFAULT ''", []);
    }
    links_to_anchor(conn)?;
    study::study_schema(conn)?;
    // Unique index on slug, but allow many rows with slug = '' (empty strings
    // are an unassigned sentinel — pre-slug data). SQLite permits NULLs in
    // unique indexes but not empty strings, so use a partial index.
    let _ = conn.execute(
        "CREATE UNIQUE INDEX IF NOT EXISTS idx_cards_slug_unique ON cards(slug) WHERE slug != ''",
        [],
    );
    log::migrate_ids(conn)?;
    log::sync_schema(conn)?;
    assets::schema(conn)?;
    ai_marks::schema(conn)?;
    // Study sessions made before sync go out once (sync on already).
    study::record_history_in(conn)?;
    Ok(())
}

/// `f` inside one transaction, rolled back on error. Inside a transaction
/// already (a caller's), `f` just runs in it.
pub fn in_tx(conn: &Connection, f: impl FnOnce() -> rusqlite::Result<()>) -> rusqlite::Result<()> {
    if !conn.is_autocommit() {
        return f();
    }
    conn.execute_batch("BEGIN")?;
    match f() {
        Ok(()) => conn.execute_batch("COMMIT"),
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK");
            Err(e)
        }
    }
}

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

pub fn now_ms() -> u64 {
    #[cfg(any(test, feature = "test-clock"))]
    if let Some(t) = TEST_CLOCK.with(std::cell::Cell::get) {
        return t;
    }
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

#[cfg(any(test, feature = "test-clock"))]
thread_local! {
    static TEST_CLOCK: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

/// Tests only (the `test-clock` feature, on only from dev-dependencies):
/// `now_ms` on this thread reads `ms` until it's set to `None`, so the
/// change stamps, and which side of a clash wins, are the same each run.
#[cfg(any(test, feature = "test-clock"))]
pub fn set_test_clock(ms: Option<u64>) {
    TEST_CLOCK.with(|c| c.set(ms));
}

/// `YYYYMMDD-HHMMSS` in UTC, for backup names.
pub fn timestamp() -> String {
    let secs = now();
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + (m <= 2) as i64;
    format!("{y:04}{m:02}{d:02}-{:02}{:02}{:02}Z", rem / 3600, rem % 3600 / 60, rem % 60)
}

/// A dated copy of the library: `<db>.<label>-<timestamp>` next to it,
/// made through SQLite's online backup API from `conn`, so it's whole and
/// consistent even while other connections read or write. Written as
/// `….partial` and renamed when complete, so a backup that broke off
/// never looks whole; never overwrites a file.
///
/// It stops at `limit` with `BACKUP_KEPT_CHANGING`, removing only its own
/// partial copy. Older `.partial` files are counted in the result and
/// left as they are (backup-copy-bounded.md).
pub fn backup_db(conn: &Connection, db: &Path, label: &str, limit: std::time::Duration) -> Result<Backed, String> {
    let deadline = std::time::Instant::now() + limit;
    let mut name = db.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{label}-{}", timestamp()));
    let to = db.with_file_name(&name);
    name.push(".partial");
    let partial = db.with_file_name(name);
    if to.exists() {
        return Err(format!("{} exists already; nothing was changed", to.display()));
    }
    let remove_partial = || {
        for ext in ["", "-wal", "-shm", "-journal"] {
            let mut p = partial.as_os_str().to_os_string();
            p.push(ext);
            let _ = fs::remove_file(PathBuf::from(p));
        }
    };
    remove_partial();
    let (leftovers, leftover_bytes) = leftover_partials(db);
    let mut timed_out = false;
    let copied = (|| -> rusqlite::Result<()> {
        let mut dst = Connection::open(&partial)?;
        {
            // Stepped here, not `run_to_completion`: that retries busy and
            // starts again after another connection's write, with no end.
            use rusqlite::backup::StepResult;
            let b = rusqlite::backup::Backup::new(conn, &mut dst)?;
            loop {
                match b.step(256)? {
                    StepResult::Done => break,
                    StepResult::More => {}
                    _ => std::thread::sleep(std::time::Duration::from_millis(5)),
                }
                if std::time::Instant::now() >= deadline {
                    timed_out = true;
                    return Ok(());
                }
            }
        }
        // One file: the copy keeps no write-ahead log of its own.
        dst.query_row("PRAGMA journal_mode = DELETE", [], |_| Ok(()))?;
        dst.close().map_err(|(_, e)| e)
    })();
    if let Err(e) = copied {
        remove_partial();
        return Err(format!("backup failed: {e}"));
    }
    if timed_out {
        remove_partial();
        return Err(BACKUP_KEPT_CHANGING.into());
    }
    fs::rename(&partial, &to).map_err(|e| {
        remove_partial();
        format!("backup failed: {e}")
    })?;
    Ok(Backed { path: to, leftovers, leftover_bytes })
}

/// What `backup_db` says when its time limit passed: SQLite starts a copy
/// again whenever another connection writes the library, so one written
/// to steadily may never finish.
pub const BACKUP_KEPT_CHANGING: &str = "the library kept changing during the copy";

/// The time limit for "Back up now".
pub const BACKUP_LIMIT: std::time::Duration = std::time::Duration::from_secs(120);

/// The time limit for a conversion's backup, taken with the engine's lock
/// held: past it, the conversion doesn't run this time.
pub const CONVERSION_BACKUP_LIMIT: std::time::Duration = std::time::Duration::from_secs(10);

/// `CONVERSION_BACKUP_LIMIT`, or a test's shorter one.
pub(crate) fn conversion_backup_limit() -> std::time::Duration {
    #[cfg(test)]
    if let Some(l) = CONVERSION_LIMIT_FOR_TESTS.with(|l| l.get()) {
        return l;
    }
    CONVERSION_BACKUP_LIMIT
}

#[cfg(test)]
thread_local! {
    pub(crate) static CONVERSION_LIMIT_FOR_TESTS: std::cell::Cell<Option<std::time::Duration>> = const { std::cell::Cell::new(None) };
}

/// A backup made (`backup_db`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Backed {
    pub path: PathBuf,
    /// Unfinished copies left by earlier runs (`<db>.….partial` next to
    /// the library): how many, and their size in bytes. Counted, never
    /// removed.
    pub leftovers: usize,
    pub leftover_bytes: u64,
}

/// The unfinished copies next to `db` (`<db name>.….partial`): how many,
/// and their total size. Only counted.
fn leftover_partials(db: &Path) -> (usize, u64) {
    let Some(name) = db.file_name() else { return (0, 0) };
    let dir = db.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let prefix = format!("{}.", name.to_string_lossy());
    let Ok(entries) = fs::read_dir(dir) else { return (0, 0) };
    entries
        .flatten()
        .filter(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            n.starts_with(&prefix) && n.ends_with(".partial")
        })
        .fold((0, 0), |(n, size), e| (n + 1, size + e.metadata().map(|m| m.len()).unwrap_or(0)))
}

/// Blocks whose `doc_id` has no row in `cards`: (count, the note ids).
/// Only reported, never deleted automatically.
pub fn orphan_blocks(conn: &Connection) -> rusqlite::Result<(usize, Vec<i64>)> {
    let n: i64 = conn.query_row(
        "SELECT count(*) FROM blocks WHERE doc_id NOT IN (SELECT id FROM cards)",
        [],
        |r| r.get(0),
    )?;
    let ids = conn
        .prepare("SELECT DISTINCT doc_id FROM blocks WHERE doc_id NOT IN (SELECT id FROM cards) ORDER BY doc_id")?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<i64>>>()?;
    Ok((n as usize, ids))
}

/// Read one row from the `meta` key/value table.
pub fn read_meta_in(conn: &Connection, key: &str) -> Option<String> {
    conn.query_row("SELECT value FROM meta WHERE key = ?", params![key], |r| r.get::<_, String>(0)).ok()
}

/// Upsert one row in `meta`.
pub fn write_meta_in(conn: &Connection, key: &str, value: &str) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO meta(key, value) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )?;
    Ok(())
}

/// An error's own words, made fit for a log: at most 300 characters, and
/// no email address or path in them (the logs hold no address, email or
/// path). An email address becomes `<email>`; an absolute path keeps only
/// its last part.
pub fn for_log(detail: &str) -> String {
    let apart = |c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ',' | ';' | '(' | ')' | '[' | ']' | '<' | '>');
    let word = |w: &str| -> String {
        if let Some((user, host)) = w.split_once('@')
            && !user.is_empty()
            && host.contains('.')
        {
            return "<email>".into();
        }
        let b = w.as_bytes();
        let rooted = w.starts_with('/') || w.starts_with("~/") || (b.len() > 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'\\' | b'/'));
        if rooted {
            return w.rsplit(['/', '\\']).find(|p| !p.is_empty()).unwrap_or("").to_string();
        }
        w.to_string()
    };
    let (mut out, mut w) = (String::new(), String::new());
    for c in detail.chars() {
        if apart(c) {
            out.push_str(&word(&w));
            w.clear();
            out.push(c);
        } else {
            w.push(c);
        }
    }
    out.push_str(&word(&w));
    if out.chars().count() > 300 {
        out = out.chars().take(300).chain(['…']).collect();
    }
    out
}

#[cfg(test)]
mod for_log_tests {
    use super::for_log;

    #[test]
    fn a_detail_for_the_log_holds_no_email_or_path_and_is_short() {
        let got = for_log("unable to open /var/lib/lskills/data/u_1/library.db for sam.smith+x@example.org; also C:\\Users\\sam\\x.db, ~/notes/a.png and (\"/tmp/q.zip\")");
        assert_eq!(got, "unable to open library.db for <email>; also x.db, a.png and (\"q.zip\")");
        assert_eq!(for_log("no such table: reports"), "no such table: reports");
        assert_eq!(for_log("version 1/2 at 10:30"), "version 1/2 at 10:30", "only paths that start at a root");
        let long = for_log(&"é".repeat(400));
        assert_eq!(long.chars().count(), 301, "300 and an ellipsis");
        assert!(long.ends_with('…'));
    }
}

#[cfg(test)]
mod test_clock_tests {
    use super::{now_ms, set_test_clock};

    /// A test's clock, on this thread only, and the wall clock once it's
    /// cleared.
    #[test]
    fn a_test_clock_is_read_until_it_is_cleared() {
        set_test_clock(Some(1_700_000_000_123));
        assert_eq!(now_ms(), 1_700_000_000_123);
        let other = std::thread::spawn(now_ms).join().unwrap();
        assert!(other > 1_700_000_000_123 + 1_000_000, "another thread saw this one's clock");
        set_test_clock(None);
        assert!(now_ms() > 1_700_000_000_123 + 1_000_000, "the wall clock didn't come back");
    }
}
