//! The hub: one ordered log of changes per library, that every device
//! pushes to and pulls from. Today it runs inside the Mac app (its log in
//! the Mac's database, `SqliteStorage`); later the same code runs on a
//! server with another `Storage`.
//!
//! It keeps each note's body version. A body change made over a version
//! that isn't the current one is refused as stale (not stored): the device
//! pulls what it missed, merges, and pushes the merged body. A delete made
//! over an old version is refused the same way: the edit it missed wins,
//! and the device brings the note back. Everything else is stored as it
//! comes, once (by change id).
//!
//! The Mac is a client of its own hub (`LocalTransport`), so its changes
//! go through exactly the code a phone's do. A library's first push from
//! the Mac carries one `NoteCreated` per note (`log::enable_sync` makes
//! them, parents first): that's the bootstrap a new device pulls.

pub mod testing;

/// The most one pull answer carries, in payload bytes: past it the answer
/// stops (always with at least one change) and says there's more. A phone
/// never holds hundreds of MB at once (EDGE-CASES.md, 2026-12-20).
pub const MAX_PULL_BYTES: usize = 4 << 20;

use learning_skills_store::change::{Change, Op};
use learning_skills_sync::{PullResult, PushResult, Transport, TransportError};
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

/// The log fingerprint of a row (restore-cursor-check.md): SHA-256, as 64
/// lowercase hex digits, of the previous row's fingerprint, a newline, and
/// this row's change id. The first row's previous is the empty string. The
/// chain is per user and library, in seq order, as their log is. It covers
/// the ids and their order, not the payloads: the hub keeps each id once.
/// (FORMAT.md; a hub in another language computes the same.)
pub fn fingerprint(previous: &str, change_id: &str) -> String {
    use sha2::{Digest, Sha256};
    let d = Sha256::digest(format!("{previous}\n{change_id}").as_bytes());
    d.iter().map(|b| format!("{b:02x}")).collect()
}

/// Where a hub keeps its log and each note's body version. The columns
/// for more than one user and library exist now, though the Mac's hub has
/// one of each.
pub trait Storage: Send {
    fn has(&self, user: &str, library: &str, change_id: &str) -> Result<bool, String>;
    fn rev(&self, user: &str, library: &str, uid: &str) -> Result<Option<i64>, String>;
    /// Store a change (and the note's new version, if it sets one), at the
    /// end of the log.
    fn append(&mut self, user: &str, library: &str, change: &Change, rev: Option<i64>) -> Result<(), String>;
    /// The log's rows after `after`: at most `limit`, and no more than
    /// `max_bytes` of payload, but always the first one. `true`: there are
    /// more. Rows past where it stops aren't read.
    fn read(&self, user: &str, library: &str, after: u64, limit: usize, max_bytes: usize) -> Result<(Vec<(u64, String)>, bool), String>;
    /// How many whole lines of chat `chat_uid` are stored (a line in
    /// parts counts once all its parts are): what a `ChatDeleted`'s
    /// `lines` is checked against. By default, read from the log.
    fn chat_lines(&self, user: &str, library: &str, chat_uid: &str) -> Result<u64, String> {
        // Each line's distinct parts: one sent twice (by two devices after
        // a start over) counts once.
        let mut parts: HashMap<String, (std::collections::BTreeSet<u32>, u32)> = HashMap::new();
        let mut after = 0;
        loop {
            let (rows, more) = self.read(user, library, after, 1000, usize::MAX)?;
            for (seq, payload) in &rows {
                after = *seq;
                if let Some(c) = Change::from_json(payload)
                    && let Op::ChatLineAdded { uid, chat_uid: of, part, parts: n, .. } = c.op
                    && of == chat_uid
                {
                    parts.entry(uid).or_insert((Default::default(), n)).0.insert(part);
                }
            }
            if !more || rows.is_empty() {
                break;
            }
        }
        Ok(parts.values().filter(|(got, n)| got.len() >= *n as usize).count() as u64)
    }
    /// Run `f` as one unit (a push is all or nothing): if it fails or
    /// panics, nothing of it is kept (then the panic goes on).
    fn atomically(&mut self, f: &mut dyn FnMut(&mut dyn Storage) -> Result<PushResult, String>) -> Result<PushResult, String>;
    /// The seq of change `change_id` in the log, if it's there. By default
    /// not known.
    fn seq_of(&self, user: &str, library: &str, change_id: &str) -> Result<Option<u64>, String> {
        let _ = (user, library, change_id);
        Ok(None)
    }
    /// The log fingerprint at `seq` (`fingerprint`), if there's a row
    /// there and the storage keeps them. By default none: the id alone is
    /// checked.
    fn fp_at(&self, user: &str, library: &str, seq: u64) -> Result<Option<String>, String> {
        let _ = (user, library, seq);
        Ok(None)
    }
    /// The fingerprints of the rows after `after` up to `upto`, in order.
    /// By default none.
    fn fps(&self, user: &str, library: &str, after: u64, upto: u64) -> Result<Vec<(u64, String)>, String> {
        let _ = (user, library, after, upto);
        Ok(Vec::new())
    }
    /// The log's first row at `seq` or after: its seq and change id.
    /// `None`: the log ends before `seq`. By default read from the row.
    fn first_from(&self, user: &str, library: &str, seq: u64) -> Result<Option<(u64, String)>, String> {
        let (rows, _) = self.read(user, library, seq.saturating_sub(1), 1, 1)?;
        Ok(rows.into_iter().next().map(|(seq, payload)| (seq, Change::from_json(&payload).map(|c| c.id).unwrap_or_default())))
    }
}

/// A pull's cursor from its query (`after`, `after_id`, `after_fp`,
/// `acked`, `acked_id`), as both HTTP hubs read it; `None` if an id isn't
/// one (`valid_change_id`), a fingerprint isn't one (`valid_fp`), or
/// `acked` comes without its id.
pub fn cursor_of(query: &str) -> Option<learning_skills_sync::Cursor> {
    let (mut c, mut acked, mut acked_id) = (learning_skills_sync::Cursor::default(), None, None);
    for kv in query.split('&') {
        match kv.split_once('=') {
            Some(("after", v)) => c.after = v.parse::<u64>().ok(),
            Some(("after_id", v)) => c.after_id = Some(v.to_string()),
            Some(("acked", v)) => acked = Some(v.parse::<u64>().ok()?),
            Some(("acked_id", v)) => acked_id = Some(v.to_string()),
            Some(("after_fp", v)) => c.after_fp = Some(v.to_string()),
            _ => {}
        }
    }
    let ok = |id: &Option<String>| id.as_deref().is_none_or(learning_skills_sync::valid_change_id);
    if !ok(&c.after_id) || !ok(&acked_id) || !c.after_fp.as_deref().is_none_or(learning_skills_sync::valid_fp) {
        return None;
    }
    c.acked = match (acked, acked_id) {
        (Some(seq), Some(id)) => Some((seq, id)),
        (None, None) => None,
        _ => return None,
    };
    Some(c)
}

/// A log row as a pull answer carries it: seq, payload, and its log
/// fingerprint if the storage keeps one (`Hub::pull_rows_with_fps`).
pub type RowWithFp = (u64, String, Option<String>);

/// What a pull's cursor says about the log it was counted in
/// (hub-went-back.md).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorCheck {
    /// The log still has what the device read: the pull goes on.
    Fine,
    /// The change the device read at its seq isn't there: the log went
    /// back (restored from a backup, maybe grown again over the same
    /// seqs). The device starts over.
    WentBack,
    /// An older device (no change id) is past the log's end: it can't be
    /// told to start over, so it's told to update its app.
    PastEnd,
}

pub struct Hub {
    storage: Box<dyn Storage>,
    user: String,
    library: String,
}

impl Hub {
    pub fn new(storage: Box<dyn Storage>, user: &str, library: &str) -> Hub {
        Hub { storage, user: user.into(), library: library.into() }
    }

    /// An in-memory hub (tests: the `FakeHub`).
    pub fn in_memory(library: &str) -> Hub {
        Hub::new(Box::new(MemStorage::default()), "local", library)
    }

    /// Store `changes`, in order, all or nothing. A change already here (by
    /// id) counts as taken. A body change over a version other than the
    /// note's current one is refused, and so is any later body change of
    /// that note in the same push.
    pub fn push(&mut self, changes: &[Change]) -> Result<PushResult, String> {
        let (user, library) = (self.user.clone(), self.library.clone());
        self.storage.atomically(&mut |s| {
            let mut out = PushResult::default();
            let mut refused: Vec<String> = Vec::new();
            for c in changes {
                if s.has(&user, &library, &c.id)? {
                    continue;
                }
                let current = s.rev(&user, &library, &c.uid)?;
                let rev = match &c.op {
                    Op::NoteBodySet { .. } => {
                        let base = c.base_rev.unwrap_or(-1);
                        if refused.contains(&c.uid) || base != current.unwrap_or(0) {
                            refused.push(c.uid.clone());
                            out.stale.push(c.id.clone());
                            continue;
                        }
                        Some(base + 1)
                    }
                    // A delete must have seen the current body: one that
                    // didn't loses to the edit it missed.
                    Op::NoteDeleted { .. } if c.base_rev.is_some_and(|b| b != current.unwrap_or(0)) => {
                        refused.push(c.uid.clone());
                        out.stale.push(c.id.clone());
                        continue;
                    }
                    // A chat delete must have seen every line stored: one
                    // that didn't loses to the line it missed.
                    Op::ChatDeleted { lines, .. } if s.chat_lines(&user, &library, &c.uid)? > u64::from(*lines) => {
                        out.stale.push(c.id.clone());
                        continue;
                    }
                    Op::NoteCreated { .. } if current.is_none() => Some(1),
                    _ => None,
                };
                s.append(&user, &library, c, rev)?;
            }
            // The last of them the log has now (taken now, or before):
            // the device keeps it, to show it was stored (`Cursor::acked`).
            for c in changes.iter().filter(|c| !out.stale.contains(&c.id)) {
                if let Some(seq) = s.seq_of(&user, &library, &c.id)?
                    && out.acked.as_ref().is_none_or(|(at, _)| seq > *at)
                {
                    out.acked = Some((seq, c.id.clone()));
                }
            }
            Ok(out)
        })
    }

    /// Whether a device's cursor (`after`, and the id of the change it
    /// read at that seq, if it sends one) is still in this log. From the
    /// start (`None` or 0) always is.
    pub fn check_cursor(&self, after: Option<u64>, after_id: Option<&str>) -> Result<CursorCheck, String> {
        self.check_cursor_with(after, after_id, None)
    }

    /// As `check_cursor`, with the log fingerprint the device kept at
    /// `after` (restore-cursor-check.md): the whole log it read must be
    /// this one, not only the change at its seq. A log grown again in
    /// another order with the same change there (wide seed 11) fails it.
    /// A storage that keeps none at that row checks the id alone.
    pub fn check_cursor_with(&self, after: Option<u64>, after_id: Option<&str>, after_fp: Option<&str>) -> Result<CursorCheck, String> {
        let Some(after) = after.filter(|&a| a > 0) else { return Ok(CursorCheck::Fine) };
        let first = self.storage.first_from(&self.user, &self.library, after)?;
        let fp_holds = || -> Result<bool, String> {
            let Some(theirs) = after_fp else { return Ok(true) };
            Ok(self.storage.fp_at(&self.user, &self.library, after)?.is_none_or(|ours| ours == theirs))
        };
        Ok(match (after_id, first) {
            (Some(id), Some((seq, at))) if seq == after && at == id && fp_holds()? => CursorCheck::Fine,
            (Some(_), _) => CursorCheck::WentBack,
            (None, None) => CursorCheck::PastEnd,
            (None, Some(_)) => CursorCheck::Fine,
        })
    }

    /// Changes after `after` (`None`: from the start), at most `limit`.
    pub fn pull(&self, after: Option<u64>, limit: usize) -> Result<PullResult, String> {
        let (rows, has_more) = self.pull_rows(after, limit)?;
        let upto = rows.last().map_or(0, |r| r.0);
        let mut r = PullResult::from_rows(rows, after.unwrap_or(0), has_more);
        r.fps = self.fps_between(after.unwrap_or(0), upto)?.into_iter().collect();
        Ok(r)
    }

    /// The log fingerprint at `seq` (`fingerprint`), if the storage has one.
    pub fn fp_at(&self, seq: u64) -> Result<Option<String>, String> {
        self.storage.fp_at(&self.user, &self.library, seq)
    }

    /// The fingerprints of the rows after `after` up to `upto`: what a
    /// pull answer carries beside its rows.
    pub fn fps_between(&self, after: u64, upto: u64) -> Result<Vec<(u64, String)>, String> {
        if upto <= after {
            return Ok(Vec::new());
        }
        self.storage.fps(&self.user, &self.library, after, upto)
    }

    /// A whole pull's cursor: where it read up to, and the last of its own
    /// changes this hub said it stored, if past that (pushed, not pulled
    /// back yet). Either one gone: the log went back.
    pub fn check_pull(&self, from: &learning_skills_sync::Cursor) -> Result<CursorCheck, String> {
        let at = self.check_cursor_with(from.after, from.after_id.as_deref(), from.after_fp.as_deref())?;
        if at != CursorCheck::Fine {
            return Ok(at);
        }
        if let Some((seq, id)) = &from.acked
            && self.check_cursor(Some(*seq), Some(id))? == CursorCheck::WentBack
        {
            return Ok(CursorCheck::WentBack);
        }
        Ok(CursorCheck::Fine)
    }

    /// As `pull`, from a device that says what it read (`check_pull`):
    /// "start over" if this log hasn't it (an in-process device is never
    /// an older one, so it's never told to update).
    pub fn pull_from(&self, from: &learning_skills_sync::Cursor, limit: usize) -> Result<PullResult, String> {
        if self.check_pull(from)? == CursorCheck::WentBack {
            return Ok(PullResult { next_cursor: from.after.unwrap_or(0), start_over: Some(learning_skills_sync::StartOver::WentBack), ..PullResult::default() });
        }
        self.pull(from.after, limit)
    }

    /// The log's rows after `after` as stored (`seq`, payload), read or
    /// not: what the HTTP hub hands out, so a device decides what it can
    /// read and the hub never drops a change. `true`: there are more.
    /// At most `limit` rows and `MAX_PULL_BYTES`, always at least one.
    pub fn pull_rows(&self, after: Option<u64>, limit: usize) -> Result<(Vec<(u64, String)>, bool), String> {
        self.storage.read(&self.user, &self.library, after.unwrap_or(0), limit, MAX_PULL_BYTES)
    }

    /// As `pull_rows`, each row with its log fingerprint (`fingerprint`),
    /// if the storage keeps them: what the HTTP hubs answer a pull with.
    pub fn pull_rows_with_fps(&self, after: Option<u64>, limit: usize) -> Result<(Vec<RowWithFp>, bool), String> {
        let (rows, more) = self.pull_rows(after, limit)?;
        let upto = rows.last().map_or(0, |r| r.0);
        let fps: HashMap<u64, String> = self.fps_between(after.unwrap_or(0), upto)?.into_iter().collect();
        Ok((rows.into_iter().map(|(seq, p)| (seq, p, fps.get(&seq).cloned())).collect(), more))
    }
}

/// The first rows of `rows` within `limit` and `max_bytes` of payload
/// (the first always), and whether any are left.
fn capped(rows: impl Iterator<Item = Result<(u64, String), String>>, limit: usize, max_bytes: usize) -> Result<(Vec<(u64, String)>, bool), String> {
    let (mut out, mut bytes) = (Vec::new(), 0usize);
    for row in rows {
        let row = row?;
        if out.len() >= limit || (!out.is_empty() && bytes + row.1.len() > max_bytes) {
            return Ok((out, true));
        }
        bytes += row.1.len();
        out.push(row);
    }
    Ok((out, false))
}

/// The log in memory.
#[derive(Default)]
pub struct MemStorage {
    /// (seq, user, library, change id, payload, fingerprint).
    log: Vec<(u64, String, String, String, String, String)>,
    revs: HashMap<(String, String, String), i64>,
}

impl Storage for MemStorage {
    fn has(&self, user: &str, library: &str, change_id: &str) -> Result<bool, String> {
        Ok(self.log.iter().any(|r| r.1 == user && r.2 == library && r.3 == change_id))
    }
    fn rev(&self, user: &str, library: &str, uid: &str) -> Result<Option<i64>, String> {
        Ok(self.revs.get(&(user.into(), library.into(), uid.into())).copied())
    }
    fn append(&mut self, user: &str, library: &str, change: &Change, rev: Option<i64>) -> Result<(), String> {
        let seq = self.log.len() as u64 + 1;
        let previous = self.log.iter().rev().find(|r| r.1 == user && r.2 == library).map_or("", |r| r.5.as_str());
        let fp = fingerprint(previous, &change.id);
        self.log.push((seq, user.into(), library.into(), change.id.clone(), change.to_json(), fp));
        if let Some(r) = rev {
            self.revs.insert((user.into(), library.into(), change.uid.clone()), r);
        }
        Ok(())
    }
    fn read(&self, user: &str, library: &str, after: u64, limit: usize, max_bytes: usize) -> Result<(Vec<(u64, String)>, bool), String> {
        let rows = self.log.iter().filter(|r| r.0 > after && r.1 == user && r.2 == library).map(|r| Ok((r.0, r.4.clone())));
        capped(rows, limit, max_bytes)
    }
    fn first_from(&self, user: &str, library: &str, seq: u64) -> Result<Option<(u64, String)>, String> {
        Ok(self.log.iter().find(|r| r.0 >= seq && r.1 == user && r.2 == library).map(|r| (r.0, r.3.clone())))
    }
    fn seq_of(&self, user: &str, library: &str, change_id: &str) -> Result<Option<u64>, String> {
        Ok(self.log.iter().find(|r| r.3 == change_id && r.1 == user && r.2 == library).map(|r| r.0))
    }
    fn fp_at(&self, user: &str, library: &str, seq: u64) -> Result<Option<String>, String> {
        Ok(self.log.iter().find(|r| r.0 == seq && r.1 == user && r.2 == library).map(|r| r.5.clone()))
    }
    fn fps(&self, user: &str, library: &str, after: u64, upto: u64) -> Result<Vec<(u64, String)>, String> {
        Ok(self.log.iter().filter(|r| r.0 > after && r.0 <= upto && r.1 == user && r.2 == library).map(|r| (r.0, r.5.clone())).collect())
    }
    fn atomically(&mut self, f: &mut dyn FnMut(&mut dyn Storage) -> Result<PushResult, String>) -> Result<PushResult, String> {
        let (log, revs) = (self.log.clone(), self.revs.clone());
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(self)));
        if !matches!(r, Ok(Ok(_))) {
            self.log = log;
            self.revs = revs;
        }
        r.unwrap_or_else(|p| std::panic::resume_unwind(p))
    }
}

/// The log in SQLite: `hub_log` and `hub_revs`, in the Mac's database.
pub struct SqliteStorage {
    conn: Connection,
}

impl SqliteStorage {
    pub fn open(path: &Path) -> rusqlite::Result<SqliteStorage> {
        let conn = Connection::open(path)?;
        let _ = conn.pragma_update(None, "journal_mode", "WAL");
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        Self::with(conn)
    }

    /// Over a connection the caller opened (tests cap its size).
    #[doc(hidden)]
    pub fn with_connection(conn: Connection) -> rusqlite::Result<SqliteStorage> {
        Self::with(conn)
    }

    pub fn in_memory() -> rusqlite::Result<SqliteStorage> {
        Self::with(Connection::open_in_memory()?)
    }

    fn with(conn: Connection) -> rusqlite::Result<SqliteStorage> {
        conn.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS hub_log (
              seq        INTEGER PRIMARY KEY AUTOINCREMENT,
              change_id  TEXT NOT NULL UNIQUE,
              user_id    TEXT NOT NULL,
              library_id TEXT NOT NULL,
              uid        TEXT NOT NULL DEFAULT '',
              payload    TEXT NOT NULL,
              created_at INTEGER NOT NULL,
              fp         TEXT
            );
            CREATE INDEX IF NOT EXISTS idx_hub_log_lib ON hub_log(user_id, library_id, seq);
            CREATE TABLE IF NOT EXISTS hub_revs (
              user_id    TEXT NOT NULL,
              library_id TEXT NOT NULL,
              uid        TEXT NOT NULL,
              rev        INTEGER NOT NULL,
              PRIMARY KEY (user_id, library_id, uid)
            );
            ",
        )?;
        fill_fingerprints(&conn)?;
        Ok(SqliteStorage { conn })
    }
}

/// A hub file from before the fingerprint (restore-cursor-check.md): the
/// column is added, and every row without one gets it, in seq order per
/// user and library, chained from the row before (`fingerprint`). One
/// transaction: cut short, the file is as it was. Nothing to do once
/// filled (one indexed look).
fn fill_fingerprints(conn: &Connection) -> rusqlite::Result<()> {
    let has: bool = conn.prepare("SELECT 1 FROM pragma_table_info('hub_log') WHERE name = 'fp'")?.exists([])?;
    if !has {
        conn.execute_batch("ALTER TABLE hub_log ADD COLUMN fp TEXT")?;
    }
    if !conn.prepare("SELECT 1 FROM hub_log WHERE fp IS NULL LIMIT 1")?.exists([])? {
        return Ok(());
    }
    conn.execute_batch("BEGIN IMMEDIATE")?;
    let filled = (|| -> rusqlite::Result<()> {
        let rows: Vec<(i64, String, String, String, Option<String>)> = conn
            .prepare("SELECT seq, user_id, library_id, change_id, fp FROM hub_log ORDER BY seq")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let mut last: HashMap<(String, String), String> = HashMap::new();
        let mut set = conn.prepare("UPDATE hub_log SET fp = ? WHERE seq = ?")?;
        for (seq, user, library, id, fp) in rows {
            let previous = last.get(&(user.clone(), library.clone())).map_or("", String::as_str);
            let fp = match fp {
                Some(fp) => fp,
                None => {
                    let fp = fingerprint(previous, &id);
                    set.execute(params![fp, seq])?;
                    fp
                }
            };
            last.insert((user, library), fp);
        }
        Ok(())
    })();
    match filled {
        Ok(()) => conn.execute_batch("COMMIT"),
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK");
            Err(e)
        }
    }
}

/// A storage error as text (`Storage` speaks text). A full disk is said
/// as `HUB_DISK_FULL`, so the Mac's own round knows it by SQLite's code.
fn sql(e: rusqlite::Error) -> String {
    if e.sqlite_error_code() == Some(rusqlite::ErrorCode::DiskFull) { learning_skills_sync::HUB_DISK_FULL.into() } else { e.to_string() }
}

impl Storage for SqliteStorage {
    fn has(&self, user: &str, library: &str, change_id: &str) -> Result<bool, String> {
        self.conn
            .query_row(
                "SELECT 1 FROM hub_log WHERE change_id = ? AND user_id = ? AND library_id = ?",
                params![change_id, user, library],
                |_| Ok(()),
            )
            .optional()
            .map(|o| o.is_some())
            .map_err(sql)
    }
    fn rev(&self, user: &str, library: &str, uid: &str) -> Result<Option<i64>, String> {
        self.conn
            .query_row(
                "SELECT rev FROM hub_revs WHERE user_id = ? AND library_id = ? AND uid = ?",
                params![user, library, uid],
                |r| r.get(0),
            )
            .optional()
            .map_err(sql)
    }
    fn append(&mut self, user: &str, library: &str, change: &Change, rev: Option<i64>) -> Result<(), String> {
        let previous: Option<String> = self
            .conn
            .query_row(
                "SELECT fp FROM hub_log WHERE user_id = ? AND library_id = ? ORDER BY seq DESC LIMIT 1",
                params![user, library],
                |r| r.get::<_, Option<String>>(0),
            )
            .optional()
            .map_err(sql)?
            .flatten();
        let fp = fingerprint(previous.as_deref().unwrap_or(""), &change.id);
        self.conn
            .execute(
                "INSERT OR IGNORE INTO hub_log(change_id, user_id, library_id, uid, payload, created_at, fp) VALUES (?, ?, ?, ?, ?, ?, ?)",
                params![change.id, user, library, change.uid, change.to_json(), learning_skills_store::now(), fp],
            )
            .map_err(sql)?;
        if let Some(r) = rev {
            self.conn
                .execute(
                    "INSERT INTO hub_revs(user_id, library_id, uid, rev) VALUES (?, ?, ?, ?)
                     ON CONFLICT(user_id, library_id, uid) DO UPDATE SET rev = excluded.rev",
                    params![user, library, change.uid, r],
                )
                .map_err(sql)?;
        }
        Ok(())
    }
    fn read(&self, user: &str, library: &str, after: u64, limit: usize, max_bytes: usize) -> Result<(Vec<(u64, String)>, bool), String> {
        let mut stmt = self
            .conn
            .prepare_cached(
                "SELECT seq, payload FROM hub_log WHERE user_id = ? AND library_id = ? AND seq > ? ORDER BY seq LIMIT ?",
            )
            .map_err(sql)?;
        // Rows are read one at a time: none past where the answer stops.
        let rows = stmt
            .query_map(params![user, library, after as i64, limit.saturating_add(1) as i64], |r| Ok((r.get::<_, i64>(0)? as u64, r.get(1)?)))
            .map_err(sql)?
            .map(|r| r.map_err(sql));
        capped(rows, limit, max_bytes)
    }
    fn chat_lines(&self, user: &str, library: &str, chat_uid: &str) -> Result<u64, String> {
        // A chat's changes are stored under its uid (`Op::uid`).
        self.conn
            .query_row(
                "SELECT count(*) FROM (
                   SELECT json_extract(payload, '$.op.uid') AS line, json_extract(payload, '$.op.parts') AS n,
                     count(DISTINCT json_extract(payload, '$.op.part')) AS got
                   FROM hub_log WHERE user_id = ? AND library_id = ? AND uid = ?
                     AND json_extract(payload, '$.op.type') = 'ChatLineAdded'
                   GROUP BY line, n HAVING got >= n)",
                params![user, library, chat_uid],
                |r| r.get::<_, i64>(0),
            )
            .map(|n| n as u64)
            .map_err(sql)
    }
    fn seq_of(&self, user: &str, library: &str, change_id: &str) -> Result<Option<u64>, String> {
        self.conn
            .query_row(
                "SELECT seq FROM hub_log WHERE change_id = ? AND user_id = ? AND library_id = ?",
                params![change_id, user, library],
                |r| r.get::<_, i64>(0),
            )
            .optional()
            .map(|o| o.map(|s| s as u64))
            .map_err(sql)
    }
    fn fp_at(&self, user: &str, library: &str, seq: u64) -> Result<Option<String>, String> {
        self.conn
            .query_row(
                "SELECT fp FROM hub_log WHERE user_id = ? AND library_id = ? AND seq = ?",
                params![user, library, seq as i64],
                |r| r.get::<_, Option<String>>(0),
            )
            .optional()
            .map(Option::flatten)
            .map_err(sql)
    }
    fn fps(&self, user: &str, library: &str, after: u64, upto: u64) -> Result<Vec<(u64, String)>, String> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT seq, fp FROM hub_log WHERE user_id = ? AND library_id = ? AND seq > ? AND seq <= ? AND fp IS NOT NULL ORDER BY seq")
            .map_err(sql)?;
        stmt.query_map(params![user, library, after as i64, upto as i64], |r| Ok((r.get::<_, i64>(0)? as u64, r.get(1)?)))
            .map_err(sql)?
            .collect::<rusqlite::Result<_>>()
            .map_err(sql)
    }
    fn first_from(&self, user: &str, library: &str, seq: u64) -> Result<Option<(u64, String)>, String> {
        self.conn
            .query_row(
                "SELECT seq, change_id FROM hub_log WHERE user_id = ? AND library_id = ? AND seq >= ? ORDER BY seq LIMIT 1",
                params![user, library, seq as i64],
                |r| Ok((r.get::<_, i64>(0)? as u64, r.get(1)?)),
            )
            .optional()
            .map_err(sql)
    }
    fn atomically(&mut self, f: &mut dyn FnMut(&mut dyn Storage) -> Result<PushResult, String>) -> Result<PushResult, String> {
        self.conn.execute_batch("BEGIN IMMEDIATE").map_err(sql)?;
        // A panic in `f` rolls back too: left open, the transaction would
        // show its half to the next pull on this connection and refuse
        // every next push ("within a transaction").
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(self))) {
            Ok(Ok(r)) => {
                self.conn.execute_batch("COMMIT").map_err(sql)?;
                Ok(r)
            }
            Ok(Err(e)) => {
                let _ = self.conn.execute_batch("ROLLBACK");
                Err(e)
            }
            Err(p) => {
                let _ = self.conn.execute_batch("ROLLBACK");
                std::panic::resume_unwind(p)
            }
        }
    }
}

/// A hub shared between threads (the Mac's server thread, its own sync).
pub type SharedHub = Arc<Mutex<Hub>>;

/// The hub, locked: every caller takes it through here. A caller that
/// panicked while holding it (a request's handler) poisoned it; it's
/// taken again rather than refused for good, since nothing of a
/// panicked push is kept (`Storage::atomically`) and the hub holds no
/// other state that a panic could leave half-changed.
pub fn lock(hub: &SharedHub) -> std::sync::MutexGuard<'_, Hub> {
    hub.lock().unwrap_or_else(|p| {
        hub.clear_poison();
        p.into_inner()
    })
}

/// The Mac syncing with the hub it runs: in-process, same code as a
/// phone's transport.
pub struct LocalTransport {
    pub hub: SharedHub,
}

impl Transport for LocalTransport {
    /// The hub this build runs reads them.
    fn reads_chats(&self) -> Result<bool, TransportError> {
        Ok(true)
    }
    fn reads_ai_access(&self) -> Result<bool, TransportError> {
        Ok(true)
    }
    fn push(&self, changes: &[Change]) -> Result<PushResult, TransportError> {
        lock(&self.hub).push(changes).map_err(TransportError::Permanent)
    }
    fn pull(&self, after: Option<u64>, limit: usize) -> Result<PullResult, TransportError> {
        lock(&self.hub).pull(after, limit).map_err(TransportError::Permanent)
    }
    fn pull_from(&self, from: &learning_skills_sync::Cursor, limit: usize) -> Result<PullResult, TransportError> {
        lock(&self.hub).pull_from(from, limit).map_err(TransportError::Permanent)
    }
}

/// The Mac's own hub, which serves the same assets folder as its library.
/// A picture the Mac wrote there itself (a pack's) is already in the hub:
/// `put_asset` accepts it once the file there has the offered bytes' hash,
/// so it's marked pushed. It never writes or replaces a file, and a name
/// outside the folder is refused before anything is read.
pub struct LocalWithAssets {
    pub hub: SharedHub,
    /// The hub's assets folder: the library's own.
    pub assets: std::path::PathBuf,
}

impl Transport for LocalWithAssets {
    /// It takes File blocks' files (`put_asset`, `files/<name>`): the
    /// Mac's own, already in the folder it serves.
    fn takes_files(&self) -> Result<bool, TransportError> {
        Ok(true)
    }
    fn push(&self, changes: &[Change]) -> Result<PushResult, TransportError> {
        LocalTransport { hub: self.hub.clone() }.push(changes)
    }
    fn pull(&self, after: Option<u64>, limit: usize) -> Result<PullResult, TransportError> {
        LocalTransport { hub: self.hub.clone() }.pull(after, limit)
    }
    fn pull_from(&self, from: &learning_skills_sync::Cursor, limit: usize) -> Result<PullResult, TransportError> {
        LocalTransport { hub: self.hub.clone() }.pull_from(from, limit)
    }
    fn put_asset(&self, name: &str, bytes: &[u8], sha256: &str) -> Result<(), TransportError> {
        // A File block's file (`files/<name>`): the wire's check first,
        // then the same as a picture, in `assets/files/`.
        if let Some(bare) = learning_skills_store::files::from_wire(name) {
            learning_skills_store::files::check_upload(bare, bytes).map_err(|e| TransportError::Permanent(e.into()))?;
            let Some(path) = learning_skills_store::files::path_in(&self.assets, bare) else {
                return Err(TransportError::Permanent("this hub hasn't that file".into()));
            };
            return already_has(&path, bytes, sha256, "another file has this name");
        }
        let Some(path) = learning_skills_store::assets::path_in(&self.assets, name) else {
            return Err(TransportError::Permanent(format!("not a picture name: {name:?}")));
        };
        if learning_skills_store::assets::sha256_hex(bytes) != sha256 {
            return Err(TransportError::Permanent("the bytes don't match their hash".into()));
        }
        // Only a plain file (`path_in` already refused links out of the folder).
        if !std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) {
            return Err(TransportError::Permanent("this hub takes no pictures".into()));
        }
        already_has(&path, bytes, sha256, "another picture has this name")
    }
}

/// The own hub takes a file only if the one at `path` is the offered
/// bytes; `taken`: what to say when another file has the name.
fn already_has(path: &std::path::Path, bytes: &[u8], sha256: &str, taken: &str) -> Result<(), TransportError> {
    if learning_skills_store::assets::sha256_hex(bytes) != sha256 {
        return Err(TransportError::Permanent("the bytes don't match their hash".into()));
    }
    let here = std::fs::read(path).map_err(|e| TransportError::Permanent(e.to_string()))?;
    if learning_skills_store::assets::sha256_hex(&here) != sha256 {
        return Err(TransportError::Permanent(taken.into()));
    }
    Ok(())
}
