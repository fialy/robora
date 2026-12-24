//! Study sessions and the notes visited in them (`study_sessions`,
//! `study_items`).

use crate::change::{Op, hash};
use crate::log;
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::HashMap;

/// A session is this device's when `device` is this device's id, or empty
/// (made before sync). Only this device's sessions are ever the open one,
/// and only they change here; a session synced from another device is
/// read-only. Takes the device id as its parameter.
const MINE: &str = "(device IS NULL OR device = ?)";

fn me(conn: &Connection) -> String {
    log::device_id(conn)
}

/// A fixed id worked out from `key`, shaped as a UUID (two FNV-1a
/// hashes): the same on every device, for sessions imported from zettel
/// and the visits of sessions made before sync.
pub fn fixed_uid(key: &str) -> String {
    let half = |k: &str| u64::from_str_radix(&hash(k), 16).unwrap_or(0);
    let mut bytes = [0u8; 16];
    bytes[..8].copy_from_slice(&half(key).to_be_bytes());
    bytes[8..].copy_from_slice(&half(&format!("{key}\u{0}")).to_be_bytes());
    uuid::Builder::from_custom_bytes(bytes).into_uuid().to_string()
}

/// The uid of an imported session: from its zettel id.
fn zettel_uid(source_id: i64) -> String {
    fixed_uid(&format!("zettel-session:{source_id}"))
}

#[derive(Clone, Debug)]
pub struct StudySession {
    pub id: i64,
    pub name: String,
    pub started: i64,
    pub ended: Option<i64>,
    /// Time spent paused, in milliseconds (whole seconds).
    pub paused_ms: i64,
    /// When the current pause began (Unix seconds); `None` while running.
    pub paused_at: Option<i64>,
}

#[derive(Clone, Debug)]
pub struct StudyItem {
    /// When it was visited (Unix seconds; 0 for the plugin's older items).
    pub ts: i64,
    pub kind: String,
    pub key: String,
    pub label: Option<String>,
}

#[derive(Default, Clone, Debug)]
pub struct StudyLog {
    pub sessions: Vec<StudySession>,
    pub items: std::collections::HashMap<i64, Vec<StudyItem>>,
    /// Sessions synced from another device (by id): that device's name.
    /// They're read-only here.
    pub owners: std::collections::HashMap<i64, String>,
}

pub fn load_study_in(conn: &Connection) -> StudyLog {
    let sessions = load_sessions(conn).unwrap_or_default();
    let items = load_items_by_session(conn).unwrap_or_default();
    let owners = load_owners(conn).unwrap_or_default();
    StudyLog { sessions, items, owners }
}

fn load_owners(conn: &Connection) -> rusqlite::Result<HashMap<i64, String>> {
    conn.prepare("SELECT id, coalesce(device_name, 'another device') FROM study_sessions WHERE device IS NOT NULL AND device != ?")?
        .query_map(params![me(conn)], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect()
}

/// The study tables, created if missing, then columns added since (only
/// `ADD COLUMN`; nothing is dropped or rewritten):
/// - `paused_ms`: time spent paused, in milliseconds (whole seconds, as
///   `started` / `ended` / `paused_at` are Unix seconds)
/// - `paused_at`: when the current pause began; NULL while running
/// - `source_id`: the Zettel plugin's id for an imported session; NULL for
///   one started in the app. Until it existed every session was imported
///   with the plugin's id as its own, so it's filled from `id` once, when
///   the column is added.
/// - for sync: a session's `uid`, the `device` that owns it (and its
///   `device_name`), and `rev`, the count of its changes there; an item's
///   `uid`. Missing uids are filled on each open (`fill_uids`).
pub fn study_schema(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS study_sessions (
          id      INTEGER PRIMARY KEY,
          name    TEXT NOT NULL DEFAULT '',
          started INTEGER NOT NULL,
          ended   INTEGER
        );
        CREATE TABLE IF NOT EXISTS study_items (
          session INTEGER NOT NULL,
          ts      INTEGER NOT NULL,
          kind    TEXT NOT NULL,
          key     TEXT NOT NULL,
          label   TEXT
        );
        CREATE INDEX IF NOT EXISTS idx_study_items_session ON study_items(session);
        ",
    )?;
    let has = |col: &str| -> bool {
        conn.query_row(
            "SELECT 1 FROM pragma_table_info('study_sessions') WHERE name = ?",
            params![col],
            |_| Ok(true),
        )
        .unwrap_or(false)
    };
    if !has("paused_ms") {
        conn.execute(
            "ALTER TABLE study_sessions ADD COLUMN paused_ms INTEGER NOT NULL DEFAULT 0",
            [],
        )?;
    }
    if !has("paused_at") {
        conn.execute("ALTER TABLE study_sessions ADD COLUMN paused_at INTEGER", [])?;
    }
    if !has("source_id") {
        let tx = conn.unchecked_transaction()?;
        tx.execute("ALTER TABLE study_sessions ADD COLUMN source_id INTEGER", [])?;
        tx.execute("UPDATE study_sessions SET source_id = id", [])?;
        tx.commit()?;
    }
    conn.execute(
        "CREATE UNIQUE INDEX IF NOT EXISTS idx_study_source ON study_sessions(source_id) WHERE source_id IS NOT NULL",
        [],
    )?;
    for (col, ty) in [("uid", "TEXT"), ("device", "TEXT"), ("device_name", "TEXT"), ("rev", "INTEGER NOT NULL DEFAULT 0")] {
        if !has(col) {
            conn.execute(&format!("ALTER TABLE study_sessions ADD COLUMN {col} {ty}"), [])?;
        }
    }
    let item_has_uid = conn
        .query_row("SELECT 1 FROM pragma_table_info('study_items') WHERE name = 'uid'", [], |_| Ok(true))
        .unwrap_or(false);
    if !item_has_uid {
        conn.execute("ALTER TABLE study_items ADD COLUMN uid TEXT", [])?;
    }
    fill_uids(conn)?;
    conn.execute_batch(
        "CREATE UNIQUE INDEX IF NOT EXISTS idx_study_uid ON study_sessions(uid);
         CREATE UNIQUE INDEX IF NOT EXISTS idx_study_item_uid ON study_items(uid);",
    )?;
    Ok(())
}

/// Give every session and item without a uid one: an imported session's
/// from its zettel id, another session a new one; an item's from its
/// session, time, kind and key (and which of identical ones it is), so a
/// session imported on two devices has the same visits on both.
fn fill_uids(conn: &Connection) -> rusqlite::Result<()> {
    let sessions: Vec<(i64, Option<i64>)> = conn
        .prepare("SELECT id, source_id FROM study_sessions WHERE uid IS NULL")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    for (id, source) in sessions {
        let uid = source.map_or_else(log::new_uid, zettel_uid);
        conn.execute("UPDATE study_sessions SET uid = ? WHERE id = ?", params![uid, id])?;
    }
    let items: Vec<(i64, String, i64, String, String)> = conn
        .prepare(
            "SELECT i.rowid, s.uid, i.ts, i.kind, i.key FROM study_items i JOIN study_sessions s ON s.id = i.session
             WHERE i.uid IS NULL ORDER BY i.session, i.rowid",
        )?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?
        .collect::<Result<_, _>>()?;
    let mut seen: HashMap<String, usize> = HashMap::new();
    for (rowid, session, ts, kind, key) in items {
        let base = format!("{session}:{ts}:{kind}:{key}");
        let n = seen.entry(base.clone()).or_default();
        let mut uid = fixed_uid(&format!("{base}:{n}"));
        *n += 1;
        // One already taken (an item with the same id from elsewhere): a
        // new one instead.
        let taken = conn.query_row("SELECT 1 FROM study_items WHERE uid = ?", params![uid], |_| Ok(())).optional()?.is_some();
        if taken {
            uid = log::new_uid();
        }
        conn.execute("UPDATE study_items SET uid = ? WHERE rowid = ?", params![uid, rowid])?;
    }
    Ok(())
}

// ---- sync: what this device records, and what it applies ----

/// Record `op` for sync, if sync is on.
fn record(conn: &Connection, op: Op) -> rusqlite::Result<()> {
    if log::enabled(conn) {
        log::emit(conn, op)?;
    }
    Ok(())
}

/// Session `id` changed here: its `rev` goes up by one, and its whole
/// state is recorded.
fn record_state(conn: &Connection, id: i64) -> rusqlite::Result<()> {
    conn.execute("UPDATE study_sessions SET rev = rev + 1 WHERE id = ?", params![id])?;
    let op = conn.query_row(
        "SELECT uid, rev, name, ended, paused_ms, paused_at FROM study_sessions WHERE id = ?",
        params![id],
        |r| {
            Ok(Op::SessionUpdated {
                uid: r.get(0)?,
                rev: r.get(1)?,
                name: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                ended: r.get(3)?,
                paused_ms: r.get(4)?,
                paused_at: r.get(5)?,
            })
        },
    )?;
    record(conn, op)
}

/// The whole of session `id` (its start, its state and its visits), for
/// a session that was never sent.
fn record_whole(conn: &Connection, id: i64) -> rusqlite::Result<()> {
    let (uid, name, started): (String, Option<String>, i64) =
        conn.query_row("SELECT uid, name, started FROM study_sessions WHERE id = ?", params![id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?;
    record(conn, Op::SessionStarted { uid: uid.clone(), name: name.unwrap_or_default(), started })?;
    record_state(conn, id)?;
    let items: Vec<(String, i64, String, String, Option<String>)> = conn
        .prepare("SELECT uid, ts, kind, key, label FROM study_items WHERE session = ? ORDER BY ts, rowid")?
        .query_map(params![id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?
        .collect::<Result<_, _>>()?;
    for (item, ts, kind, key, label) in items {
        let label = label.unwrap_or_else(|| key.clone());
        record(conn, Op::ItemVisited { uid: item, session_uid: uid.clone(), ts, kind, key, label })?;
    }
    Ok(())
}

/// After a start over (hub-went-back.md): every session this device owns
/// that the hub's log, read again, didn't show as it is here (missing,
/// at an older `rev`, or without one of its visits) goes out whole again,
/// its state at a newer `rev`. Applied twice, none of it has a further
/// effect. What the log showed is in `restate_sessions` and
/// `restate_visits`. Returns how many sessions.
pub fn restate_in(conn: &Connection) -> rusqlite::Result<usize> {
    let lost: Vec<i64> = conn
        .prepare(&format!(
            "SELECT s.id FROM study_sessions s LEFT JOIN restate_sessions r ON r.uid = s.uid
             WHERE {MINE} AND (r.uid IS NULL OR r.rev < s.rev
               OR EXISTS (SELECT 1 FROM study_items i WHERE i.session = s.id AND i.uid NOT IN (SELECT uid FROM restate_visits)))
             ORDER BY s.started, s.id"
        ))?
        .query_map(params![me(conn)], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    for &id in &lost {
        record_whole(conn, id)?;
    }
    Ok(lost.len())
}

const META_HISTORY: &str = "sync.study_history";

/// Once per device, with sync on: every session this device owns goes out
/// whole (the sessions made before sync, the zettel imports among them).
pub fn record_history_in(conn: &Connection) -> rusqlite::Result<()> {
    if !log::enabled(conn) || crate::read_meta_in(conn, META_HISTORY).as_deref() == Some("1") {
        return Ok(());
    }
    crate::in_tx(conn, || {
        let ids: Vec<i64> = conn
            .prepare(&format!("SELECT id FROM study_sessions WHERE {MINE} ORDER BY started, id"))?
            .query_map(params![me(conn)], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        for id in ids {
            record_whole(conn, id)?;
        }
        crate::write_meta_in(conn, META_HISTORY, "1")
    })
}

/// Who owns session `id`: `None` if this device does, else that device's
/// name.
pub fn owner_name_in(conn: &Connection, id: i64) -> rusqlite::Result<Option<String>> {
    let row: Option<(Option<String>, Option<String>)> = conn
        .query_row("SELECT device, device_name FROM study_sessions WHERE id = ?", params![id], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    Ok(match row {
        Some((Some(d), name)) if d != me(conn) => Some(name.unwrap_or_else(|| "another device".into())),
        _ => None,
    })
}

/// A `SessionStarted` from `device`: a new session, owned there. One
/// already here (the same uid) is left as it is. `true` if added.
pub fn apply_session_started(conn: &Connection, uid: &str, name: &str, started: i64, device: &str, device_name: &str) -> rusqlite::Result<bool> {
    let n = conn.execute(
        "INSERT OR IGNORE INTO study_sessions(name, started, uid, device, device_name) VALUES (?, ?, ?, ?, ?)",
        params![name, started, uid, device, device_name],
    )?;
    Ok(n > 0)
}

/// A `SessionUpdated` from `device`. `None`: the session isn't here yet
/// (park it). `Some(true)`: taken, as newer than what's here and from the
/// device that owns it.
#[allow(clippy::too_many_arguments)]
pub fn apply_session_updated(
    conn: &Connection,
    device: &str,
    uid: &str,
    rev: i64,
    name: &str,
    ended: Option<i64>,
    paused_ms: i64,
    paused_at: Option<i64>,
) -> rusqlite::Result<Option<bool>> {
    let here: Option<i64> = conn.query_row("SELECT id FROM study_sessions WHERE uid = ?", params![uid], |r| r.get(0)).optional()?;
    let Some(id) = here else { return Ok(None) };
    let n = conn.execute(
        "UPDATE study_sessions SET rev = ?, name = ?, ended = ?, paused_ms = ?, paused_at = ?
         WHERE id = ? AND rev < ?1 AND device = ?",
        params![rev, name, ended, paused_ms, paused_at, id, device],
    )?;
    Ok(Some(n > 0))
}

/// An `ItemVisited`. `None`: its session isn't here yet (park it).
/// `Some(true)`: added; `Some(false)`: it was here already.
pub fn apply_item_visited(conn: &Connection, uid: &str, session_uid: &str, ts: i64, kind: &str, key: &str, label: &str) -> rusqlite::Result<Option<bool>> {
    let here: Option<i64> = conn.query_row("SELECT id FROM study_sessions WHERE uid = ?", params![session_uid], |r| r.get(0)).optional()?;
    let Some(session) = here else { return Ok(None) };
    let n = conn.execute(
        "INSERT OR IGNORE INTO study_items(session, ts, kind, key, label, uid) VALUES (?, ?, ?, ?, ?, ?)",
        params![session, ts, kind, key, label, uid],
    )?;
    Ok(Some(n > 0))
}

const SESSION_COLS: &str = "id, name, started, ended, paused_ms, paused_at";

fn session_from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<StudySession> {
    Ok(StudySession {
        id: r.get(0)?,
        name: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
        started: r.get(2)?,
        ended: r.get(3)?,
        paused_ms: r.get(4)?,
        paused_at: r.get(5)?,
    })
}

pub fn load_sessions(conn: &Connection) -> rusqlite::Result<Vec<StudySession>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {SESSION_COLS} FROM study_sessions ORDER BY started DESC"
    ))?;
    let rows = stmt.query_map([], session_from_row)?;
    rows.collect()
}

fn load_items_by_session(
    conn: &Connection,
) -> rusqlite::Result<std::collections::HashMap<i64, Vec<StudyItem>>> {
    let mut stmt = conn.prepare(
        "SELECT session, ts, kind, key, label FROM study_items ORDER BY session, ts",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            StudyItem {
                ts: r.get(1)?,
                kind: r.get(2)?,
                key: r.get(3)?,
                label: r.get(4)?,
            },
        ))
    })?;
    let mut out: std::collections::HashMap<i64, Vec<StudyItem>> = std::collections::HashMap::new();
    for row in rows {
        let (session, item) = row?;
        out.entry(session).or_default().push(item);
    }
    Ok(out)
}

pub fn start_session_in(conn: &Connection, name: &str, now: i64) -> rusqlite::Result<i64> {
    let uid = log::new_uid();
    let device = Some(me(conn)).filter(|d| !d.is_empty());
    let device_name = device.as_ref().map(|_| log::device_name(conn));
    conn.execute(
        "INSERT INTO study_sessions(name, started, uid, device, device_name) VALUES (?, ?, ?, ?, ?)",
        params![name, now, uid, device, device_name],
    )?;
    let id = conn.last_insert_rowid();
    record(conn, Op::SessionStarted { uid, name: name.into(), started: now })?;
    Ok(id)
}

pub fn pause_session_in(conn: &Connection, id: i64, now: i64) -> rusqlite::Result<()> {
    conn.execute(
        &format!("UPDATE study_sessions SET paused_at = ? WHERE id = ? AND paused_at IS NULL AND ended IS NULL AND {MINE}"),
        params![now, id, me(conn)],
    )?;
    changed(conn, id)
}

pub fn resume_session_in(conn: &Connection, id: i64, now: i64) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE study_sessions
         SET paused_ms = paused_ms + max(0, ?1 - paused_at) * 1000, paused_at = NULL
         WHERE id = ?2 AND paused_at IS NOT NULL AND (device IS NULL OR device = ?3)",
        params![now, id, me(conn)],
    )?;
    changed(conn, id)
}

pub fn end_session_in(conn: &Connection, id: i64, now: i64) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE study_sessions
         SET paused_ms = paused_ms + coalesce(max(0, ?1 - paused_at), 0) * 1000,
             paused_at = NULL,
             ended = ?1
         WHERE id = ?2 AND ended IS NULL AND (device IS NULL OR device = ?3)",
        params![now, id, me(conn)],
    )?;
    changed(conn, id)
}

pub fn rename_session_in(conn: &Connection, id: i64, name: &str) -> rusqlite::Result<()> {
    conn.execute(&format!("UPDATE study_sessions SET name = ? WHERE id = ? AND {MINE}"), params![name, id, me(conn)])?;
    changed(conn, id)
}

/// After an update of session `id`: if it changed a row, the session's new
/// state is recorded.
fn changed(conn: &Connection, id: i64) -> rusqlite::Result<()> {
    if conn.changes() > 0 {
        record_state(conn, id)?;
    }
    Ok(())
}

/// Delete one of this device's sessions and its items, on this device
/// only: a delete doesn't sync, and the other devices keep it. A session
/// from another device isn't deleted.
pub fn delete_session_in(conn: &mut Connection, id: i64) -> rusqlite::Result<()> {
    if owner_name_in(conn, id)?.is_some() {
        return Ok(());
    }
    let tx = conn.transaction()?;
    tx.execute("DELETE FROM study_items WHERE session = ?", params![id])?;
    tx.execute("DELETE FROM study_sessions WHERE id = ?", params![id])?;
    tx.commit()
}

pub fn add_study_item_in(
    conn: &Connection,
    session: i64,
    ts: i64,
    kind: &str,
    key: &str,
    label: &str,
) -> rusqlite::Result<()> {
    let session_uid: Option<String> = conn
        .query_row(&format!("SELECT uid FROM study_sessions WHERE id = ? AND {MINE}"), params![session, me(conn)], |r| r.get(0))
        .optional()?;
    // Only into this device's own sessions.
    let Some(session_uid) = session_uid else { return Ok(()) };
    let uid = log::new_uid();
    conn.execute(
        "INSERT INTO study_items(session, ts, kind, key, label, uid) VALUES (?, ?, ?, ?, ?, ?)",
        params![session, ts, kind, key, label, uid],
    )?;
    record(conn, Op::ItemVisited { uid, session_uid, ts, kind: kind.into(), key: key.into(), label: label.into() })
}

/// This device's open session (never another device's, nor an import).
pub fn open_session_in(conn: &Connection) -> rusqlite::Result<Option<StudySession>> {
    conn.query_row(
        &format!(
            "SELECT {SESSION_COLS} FROM study_sessions
             WHERE ended IS NULL AND source_id IS NULL AND {MINE} ORDER BY started DESC LIMIT 1"
        ),
        params![me(conn)],
        session_from_row,
    )
    .optional()
}

pub fn last_item_ts_in(conn: &Connection, session: i64) -> rusqlite::Result<Option<i64>> {
    conn.query_row(
        "SELECT max(ts) FROM study_items WHERE session = ?",
        params![session],
        |r| r.get(0),
    )
}


// ---- a new session's name, the same on every device ----

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// A new session's name at `now` (Unix seconds), in this device's local
/// time: "Study · Dec 9, 07:05". The Mac, Neovim and the phone all use it
/// (through the engine), so a session is named the same everywhere.
pub fn session_name(now: i64) -> String {
    session_name_at(now, local_offset(now))
}

/// The same, at a given offset from UTC in seconds.
pub fn session_name_at(now: i64, offset: i64) -> String {
    let local = now + offset;
    let (m, d) = month_day(local.div_euclid(86_400));
    let secs = local.rem_euclid(86_400);
    format!("Study \u{00b7} {} {d}, {:02}:{:02}", MONTHS[(m - 1) as usize], secs / 3600, secs % 3600 / 60)
}

/// Days since 1970-01-01 to (month, day): Howard Hinnant's civil-date
/// algorithm, as the Mac's `src/study.rs` has it.
fn month_day(days: i64) -> (u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (m, d)
}

/// The local time zone's offset from UTC at `t`, in seconds (daylight
/// saving included), from the C library's `localtime_r`, as the Mac's
/// `src/sidebar.rs` `utc_offset` does.
#[cfg(unix)]
pub fn local_offset(t: i64) -> i64 {
    use std::os::raw::{c_char, c_int, c_long};
    // `struct tm` as macOS, iOS and glibc lay it out (the BSD `tm_gmtoff`
    // and `tm_zone` fields included).
    #[repr(C)]
    struct Tm {
        tm_sec: c_int,
        tm_min: c_int,
        tm_hour: c_int,
        tm_mday: c_int,
        tm_mon: c_int,
        tm_year: c_int,
        tm_wday: c_int,
        tm_yday: c_int,
        tm_isdst: c_int,
        tm_gmtoff: c_long,
        tm_zone: *const c_char,
    }
    unsafe extern "C" {
        fn localtime_r(t: *const i64, out: *mut Tm) -> *mut Tm;
    }
    let mut tm = std::mem::MaybeUninit::<Tm>::zeroed();
    // SAFETY: `localtime_r` writes only into `tm`, which outlives the call;
    // `time_t` is 64-bit on the 64-bit targets this builds for.
    let ok = unsafe { !localtime_r(&t, tm.as_mut_ptr()).is_null() };
    if ok {
        // SAFETY: filled in by the successful call above.
        unsafe { tm.assume_init() }.tm_gmtoff
    } else {
        0
    }
}

#[cfg(not(unix))]
pub fn local_offset(_t: i64) -> i64 {
    0
}

#[cfg(test)]
mod study_tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    /// A fresh database in the system temp directory (never the real
    /// library), removed when dropped.
    struct TempDb {
        path: PathBuf,
        conn: Connection,
    }

    impl TempDb {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "learning-skills-study-test-{}-{name}.db",
                std::process::id()
            ));
            let _ = fs::remove_file(&path);
            let conn = Connection::open(&path).unwrap();
            study_schema(&conn).unwrap();
            TempDb { path, conn }
        }
        fn session(&self, id: i64) -> StudySession {
            load_sessions(&self.conn).unwrap().into_iter().find(|s| s.id == id).unwrap()
        }
    }

    impl Drop for TempDb {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.path);
            // And any copy the chats migration made of it.
            let name = self.path.file_name().unwrap().to_string_lossy().to_string();
            if let Ok(dir) = fs::read_dir(self.path.parent().unwrap()) {
                for e in dir.flatten() {
                    if e.file_name().to_string_lossy().starts_with(&format!("{name}.pre-chat-session-")) {
                        let _ = fs::remove_file(e.path());
                    }
                }
            }
        }
    }

    /// A session as the old Zettel import left it: the plugin's id in
    /// `source_id`, no uid yet, and its visits (keys); then the uids,
    /// as the startup migration gives them.
    fn old_import(conn: &Connection, source_id: i64, name: &str, ended: Option<i64>, keys: &[&str]) {
        conn.execute(
            "INSERT INTO study_sessions(name, started, ended, source_id) VALUES (?, ?, ?, ?)",
            params![name, source_id, ended, source_id],
        )
        .unwrap();
        let id = conn.last_insert_rowid();
        for k in keys {
            conn.execute("INSERT INTO study_items(session, ts, kind, key, label) VALUES (?, 5, 'note', ?, ?)", params![id, k, k]).unwrap();
        }
        fill_uids(conn).unwrap();
    }

    #[test]
    fn start_session_is_open_and_running() {
        let db = TempDb::new("start");
        let id = start_session_in(&db.conn, "Rust", 1000).unwrap();
        let s = open_session_in(&db.conn).unwrap().unwrap();
        assert_eq!((s.id, s.name.as_str(), s.started, s.ended), (id, "Rust", 1000, None));
        assert_eq!((s.paused_ms, s.paused_at), (0, None));
    }

    #[test]
    fn pause_then_resume_adds_the_pause() {
        let db = TempDb::new("pause");
        let id = start_session_in(&db.conn, "s", 1000).unwrap();
        pause_session_in(&db.conn, id, 1100).unwrap();
        assert_eq!(db.session(id).paused_at, Some(1100));
        // Pausing again doesn't move the start of the pause.
        pause_session_in(&db.conn, id, 1150).unwrap();
        assert_eq!(db.session(id).paused_at, Some(1100));
        resume_session_in(&db.conn, id, 1130).unwrap();
        let s = db.session(id);
        assert_eq!((s.paused_ms, s.paused_at), (30_000, None));
        // Resuming a running session changes nothing.
        resume_session_in(&db.conn, id, 1200).unwrap();
        assert_eq!(db.session(id).paused_ms, 30_000);
    }

    #[test]
    fn end_closes_the_session_and_a_pause_in_progress() {
        let db = TempDb::new("end");
        let id = start_session_in(&db.conn, "s", 1000).unwrap();
        pause_session_in(&db.conn, id, 1500).unwrap();
        end_session_in(&db.conn, id, 1600).unwrap();
        let s = db.session(id);
        assert_eq!((s.ended, s.paused_ms, s.paused_at), (Some(1600), 100_000, None));
        assert!(open_session_in(&db.conn).unwrap().is_none());
        // Ending twice keeps the first end.
        end_session_in(&db.conn, id, 9999).unwrap();
        assert_eq!(db.session(id).ended, Some(1600));
    }

    #[test]
    fn end_before_the_pause_began_adds_nothing() {
        let db = TempDb::new("end-early");
        let id = start_session_in(&db.conn, "s", 1000).unwrap();
        pause_session_in(&db.conn, id, 1500).unwrap();
        end_session_in(&db.conn, id, 1200).unwrap();
        assert_eq!(db.session(id).paused_ms, 0);
    }

    #[test]
    fn rename_and_delete() {
        let mut db = TempDb::new("rename-delete");
        let a = start_session_in(&db.conn, "old", 1000).unwrap();
        let b = start_session_in(&db.conn, "other", 2000).unwrap();
        add_study_item_in(&db.conn, a, 1001, "note", "1a", "One").unwrap();
        add_study_item_in(&db.conn, b, 2001, "note", "2", "Two").unwrap();
        rename_session_in(&db.conn, a, "new").unwrap();
        assert_eq!(db.session(a).name, "new");
        delete_session_in(&mut db.conn, a).unwrap();
        let log = load_study_in(&db.conn);
        assert_eq!(log.sessions.iter().map(|s| s.id).collect::<Vec<_>>(), vec![b]);
        assert!(!log.items.contains_key(&a));
        assert_eq!(log.items[&b].len(), 1);
    }

    #[test]
    fn items_and_last_item_ts() {
        let db = TempDb::new("items");
        let id = start_session_in(&db.conn, "s", 1000).unwrap();
        assert_eq!(last_item_ts_in(&db.conn, id).unwrap(), None);
        add_study_item_in(&db.conn, id, 1010, "note", "1a", "One").unwrap();
        add_study_item_in(&db.conn, id, 1050, "note", "1b", "Two").unwrap();
        assert_eq!(last_item_ts_in(&db.conn, id).unwrap(), Some(1050));
        let items = &load_study_in(&db.conn).items[&id];
        assert_eq!(items.len(), 2);
        assert_eq!((items[0].ts, items[0].key.as_str(), items[0].label.as_deref()), (1010, "1a", Some("One")));
    }

    #[test]
    fn open_session_is_the_unended_one() {
        let db = TempDb::new("open");
        let a = start_session_in(&db.conn, "a", 1000).unwrap();
        end_session_in(&db.conn, a, 1100).unwrap();
        assert!(open_session_in(&db.conn).unwrap().is_none());
        let b = start_session_in(&db.conn, "b", 2000).unwrap();
        assert_eq!(open_session_in(&db.conn).unwrap().unwrap().id, b);
    }

    #[test]
    fn open_session_ignores_imported_sessions_without_an_end() {
        let db = TempDb::new("open-imported");
        old_import(&db.conn, 5000, "imported, no end", None, &[]);
        assert!(open_session_in(&db.conn).unwrap().is_none());
        let mine = start_session_in(&db.conn, "mine", 1000).unwrap();
        assert_eq!(open_session_in(&db.conn).unwrap().unwrap().id, mine);
    }

    #[test]
    fn old_imports_count_as_imported_once_source_id_is_added() {
        let path = std::env::temp_dir().join(format!(
            "learning-skills-study-test-{}-migrate.db",
            std::process::id()
        ));
        let _ = fs::remove_file(&path);
        let conn = Connection::open(&path).unwrap();
        // The table as it was: imported rows keep the plugin's ids.
        conn.execute_batch(
            "CREATE TABLE study_sessions (id INTEGER PRIMARY KEY, name TEXT NOT NULL DEFAULT '',
               started INTEGER NOT NULL, ended INTEGER);
             INSERT INTO study_sessions(id, name, started, ended) VALUES (100, 'p1', 100, 700);",
        )
        .unwrap();
        study_schema(&conn).unwrap();
        study_schema(&conn).unwrap(); // idempotent
        let source: Option<i64> = conn.query_row("SELECT source_id FROM study_sessions WHERE id = 100", [], |r| r.get(0)).unwrap();
        assert_eq!(source, Some(100), "an old imported row keeps the plugin's id as its source");
        assert_eq!(load_sessions(&conn).unwrap().len(), 1);
        drop(conn);
        let _ = fs::remove_file(&path);
    }
    // ---- sync ----

    /// A library with sync on (in memory; never the real one).
    fn synced(name: &str) -> Connection {
        let conn = crate::open_in_memory().unwrap();
        crate::write_meta_in(&conn, log::META_DEVICE_NAME, name).unwrap();
        log::enable_sync(&conn, Some("lib-study")).unwrap();
        conn
    }

    /// The kinds of the changes waiting to go, oldest first.
    fn kinds(conn: &Connection) -> Vec<String> {
        log::pending(conn).unwrap().into_iter().map(|(c, _, _)| c.op.kind().to_string()).collect()
    }

    #[test]
    fn every_session_and_item_gets_a_uid_and_an_import_the_same_one_everywhere() {
        let (a, b) = (TempDb::new("uid-a"), TempDb::new("uid-b"));
        for db in [&a, &b] {
            old_import(&db.conn, 7, "p7", Some(607), &["x", "x"]);
            start_session_in(&db.conn, "mine", 1000).unwrap();
        }
        let uids = |db: &TempDb| -> Vec<(Option<i64>, String)> {
            db.conn
                .prepare("SELECT source_id, uid FROM study_sessions ORDER BY started")
                .unwrap()
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap()
        };
        let (ua, ub) = (uids(&a), uids(&b));
        assert_eq!(ua[0].0, Some(7));
        assert_eq!(ua[0].1, ub[0].1, "an imported session: the same uid in both");
        assert_ne!(ua[1].1, ub[1].1, "a session started here: its own");
        let items = |db: &TempDb| -> Vec<String> {
            db.conn.prepare("SELECT uid FROM study_items ORDER BY rowid").unwrap().query_map([], |r| r.get(0)).unwrap().collect::<Result<_, _>>().unwrap()
        };
        assert_eq!(items(&a), items(&b), "its visits too");
        assert_ne!(items(&a)[0], items(&a)[1], "two identical visits: two ids");
    }

    #[test]
    fn each_change_to_a_session_is_recorded_once() {
        let conn = synced("Neovim");
        assert!(kinds(&conn).is_empty());
        let id = start_session_in(&conn, "Rust", 1000).unwrap();
        add_study_item_in(&conn, id, 1001, "note", "abc", "A note").unwrap();
        pause_session_in(&conn, id, 1100).unwrap();
        pause_session_in(&conn, id, 1150).unwrap(); // paused already: nothing
        resume_session_in(&conn, id, 1200).unwrap();
        rename_session_in(&conn, id, "Rust, again").unwrap();
        end_session_in(&conn, id, 1300).unwrap();
        end_session_in(&conn, id, 1400).unwrap(); // ended already: nothing
        assert_eq!(kinds(&conn), ["session", "visited", "session_updated", "session_updated", "session_updated", "session_updated"]);
        let revs: Vec<i64> = log::pending(&conn)
            .unwrap()
            .into_iter()
            .filter_map(|(c, _, _)| match c.op {
                Op::SessionUpdated { rev, .. } => Some(rev),
                _ => None,
            })
            .collect();
        assert_eq!(revs, [1, 2, 3, 4], "each update one newer");
    }

    #[test]
    fn sessions_made_before_sync_go_out_once() {
        let path = std::env::temp_dir().join(format!("learning-skills-study-history-{}.db", std::process::id()));
        let _ = fs::remove_file(&path);
        let conn = crate::open_at(&path).unwrap();
        let id = start_session_in(&conn, "before sync", 1000).unwrap();
        add_study_item_in(&conn, id, 1001, "file", "notes.pdf", "notes.pdf").unwrap();
        end_session_in(&conn, id, 1100).unwrap();
        assert!(kinds(&conn).is_empty(), "sync off: nothing recorded");
        log::enable_sync(&conn, Some("lib-study")).unwrap();
        assert_eq!(kinds(&conn), ["session", "session_updated", "visited"]);
        drop(conn);
        let conn = crate::open_at(&path).unwrap();
        assert_eq!(kinds(&conn).len(), 3, "opened again: not again");
        drop(conn);
        for ext in ["", "-wal", "-shm"] {
            let _ = fs::remove_file(format!("{}{ext}", path.display()));
        }
    }

    #[test]
    fn another_devices_session_is_never_open_here_nor_changed() {
        let conn = synced("Mac");
        assert!(apply_session_started(&conn, "s-1", "On the phone", 1000, "phone-device", "iPhone").unwrap());
        assert!(!apply_session_started(&conn, "s-1", "On the phone", 1000, "phone-device", "iPhone").unwrap(), "once");
        let id: i64 = conn.query_row("SELECT id FROM study_sessions WHERE uid = 's-1'", [], |r| r.get(0)).unwrap();
        assert!(open_session_in(&conn).unwrap().is_none(), "running, but not this device's");
        assert_eq!(owner_name_in(&conn, id).unwrap().as_deref(), Some("iPhone"));
        pause_session_in(&conn, id, 1100).unwrap();
        end_session_in(&conn, id, 1200).unwrap();
        rename_session_in(&conn, id, "mine now").unwrap();
        add_study_item_in(&conn, id, 1300, "note", "abc", "A note").unwrap();
        delete_session_in(&mut crate::open_in_memory().unwrap(), id).unwrap();
        let mut c2 = conn;
        delete_session_in(&mut c2, id).unwrap();
        let s = load_sessions(&c2).unwrap().into_iter().find(|s| s.id == id).expect("not deleted");
        assert_eq!((s.name.as_str(), s.ended, s.paused_at), ("On the phone", None, None), "unchanged");
        assert_eq!(last_item_ts_in(&c2, id).unwrap(), None, "no visit added");
        assert!(kinds(&c2).is_empty(), "nothing recorded");
        // This device's own sessions still work, next to it.
        let mine = start_session_in(&c2, "mine", 2000).unwrap();
        assert_eq!(open_session_in(&c2).unwrap().map(|s| s.id), Some(mine));
        assert_eq!(owner_name_in(&c2, mine).unwrap(), None);
        delete_session_in(&mut c2, mine).unwrap();
        assert!(load_sessions(&c2).unwrap().iter().all(|s| s.id != mine), "its own: deleted");
    }

    #[test]
    fn an_older_or_repeated_update_changes_nothing_and_a_visit_counts_once() {
        let conn = synced("Mac");
        apply_session_started(&conn, "s-2", "x", 1000, "phone-device", "iPhone").unwrap();
        assert_eq!(apply_session_updated(&conn, "phone-device", "s-2", 2, "renamed", Some(1500), 0, None).unwrap(), Some(true));
        assert_eq!(apply_session_updated(&conn, "phone-device", "s-2", 1, "older", None, 0, Some(1100)).unwrap(), Some(false));
        assert_eq!(apply_session_updated(&conn, "phone-device", "s-2", 2, "same rev", None, 0, None).unwrap(), Some(false));
        assert_eq!(apply_session_updated(&conn, "someone-else", "s-2", 9, "not the owner", None, 0, None).unwrap(), Some(false));
        assert_eq!(apply_session_updated(&conn, "phone-device", "nope", 3, "?", None, 0, None).unwrap(), None, "not here yet");
        let s = load_sessions(&conn).unwrap().remove(0);
        assert_eq!((s.name.as_str(), s.ended), ("renamed", Some(1500)));
        assert_eq!(apply_item_visited(&conn, "i-1", "s-2", 1001, "note", "abc", "A").unwrap(), Some(true));
        assert_eq!(apply_item_visited(&conn, "i-1", "s-2", 1001, "note", "abc", "A").unwrap(), Some(false));
        assert_eq!(apply_item_visited(&conn, "i-2", "nope", 1001, "note", "abc", "A").unwrap(), None, "its session isn't here yet");
        let n: i64 = conn.query_row("SELECT count(*) FROM study_items", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 1);
    }

    /// A new session's name, the same on every device: "Study · Dec 9,
    /// 07:05", in the device's local time (its UTC offset at that moment).
    #[test]
    fn a_new_sessions_name_is_the_day_and_time_in_local_time() {
        let t = 1_796_799_900; // 2026-12-09 07:05:00 UTC
        assert_eq!(session_name_at(t, 0), "Study \u{00b7} Dec 9, 07:05");
        assert_eq!(session_name_at(t, 3600), "Study \u{00b7} Dec 9, 08:05");
        assert_eq!(session_name_at(t, -8 * 3600), "Study \u{00b7} Dec 8, 23:05", "the day before, west of UTC");
        assert_eq!(session_name_at(1_798_761_540, 60), "Study \u{00b7} Jan 1, 00:00", "into the new year");
        assert_eq!(session_name(t), session_name_at(t, local_offset(t)));
    }
}
