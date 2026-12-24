//! `ai-undo.db`: the AI journal's entries (`ai_journal`), kept beside
//! the library so the panel's Undo and Undo All work after a quit or a
//! crash (ai-undo-survives-restart.md). A file of its own, not a table in
//! `library.db`: the library's format and the sync never see it, and the
//! library's backups don't carry it. On this Mac only: never synced, and
//! marked to be left out of Time Machine and iCloud backups. No AI tool,
//! prompt or context reads it.
//!
//! Kept: the last 200 entries, at most 30 days, at most 50 MB, the
//! oldest first. An entry is written right after the library's save
//! commits, so a crash between them loses that one entry's Undo (as
//! today), and never makes an Undo for an edit that didn't land.

use crate::ai_journal::{Entry, Place, Touched};
use learning_skills_core::{DocId, Document, RichText};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

pub const FILE: &str = "ai-undo.db";
/// The format this build writes; a newer one isn't read.
const VERSION: i64 = 1;
pub const KEEP: usize = 200;
pub const KEEP_SECS: i64 = 30 * 24 * 3600;
pub const KEEP_BYTES: i64 = 50 * 1024 * 1024;
/// Said once when the file can't be read.
/// A newer version's file, left as it is: said once at launch.
pub const NEWER: &str = "The AI\u{2019}s Undo list was saved by a newer version of Robora, so it\u{2019}s left as it is; earlier AI changes can\u{2019}t be undone from the panel in this version.";

pub const UNREADABLE: &str = "The AI\u{2019}s Undo list couldn\u{2019}t be read; earlier AI changes can\u{2019}t be undone from the panel.";
/// After an entry made by `--mcp-server`, in the list.
/// Settings › Privacy: what the file keeps, and where it never goes.
pub const PRIVACY_LINE: &str = "The AI\u{2019}s Undo list keeps the text of notes the AI changed, on this Mac only, for up to 30 days or its last 200 changes. It\u{2019}s never synced or backed up, and the AI can\u{2019}t read it. A list that couldn\u{2019}t be read is kept aside next to the library until you remove it.";

pub const WHILE_CLOSED: &str = " while Robora was closed";
/// An entry's note that was deleted for good: its text is gone from the
/// file, and it can't be undone for that note.
pub const GONE_FOR_GOOD: &str = "a note that was deleted for good";

/// The file beside the library.
pub fn path() -> PathBuf {
    crate::persistence::db_path().with_file_name(FILE)
}

/// Open (or make) the file at `p`: WAL and a busy wait, as for the
/// library, since the app and `--mcp-server` both write it. A newer
/// version's file is an error, never rewritten.
pub fn open_at(p: &Path) -> Result<Connection, String> {
    let fresh = !p.exists();
    let conn = Connection::open(p).map_err(|e| e.to_string())?;
    conn.busy_timeout(std::time::Duration::from_secs(5)).map_err(|e| e.to_string())?;
    let v: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).map_err(|e| e.to_string())?;
    if v > VERSION {
        return Err(format!("made by a newer version (format {v})"));
    }
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA secure_delete = ON;
         CREATE TABLE IF NOT EXISTS entries (
           id      INTEGER PRIMARY KEY,
           turn    INTEGER,
           at      INTEGER NOT NULL,
           what    TEXT NOT NULL,
           undone  INTEGER NOT NULL,
           outcome TEXT,
           closed  INTEGER NOT NULL DEFAULT 0,
           notes   TEXT NOT NULL,
           bytes   INTEGER NOT NULL
         );
         PRAGMA user_version = 1;",
    )
    .map_err(|e| e.to_string())?;
    if fresh {
        exclude_from_backups(p);
    }
    Ok(conn)
}

/// The mark Time Machine and iCloud read to leave a file out
/// (`NSURLIsExcludedFromBackupKey` sets the same attribute).
pub const BACKUP_MARK: &str = "com.apple.metadata:com_apple_backup_excludeItem";

/// The backup mark on `p`; a failure is only said.
pub fn exclude_from_backups(p: &Path) {
    use std::os::unix::ffi::OsStrExt;
    // A binary property list holding the string "com.apple.backupd".
    const VALUE: &[u8] = b"bplist00_\x10\x11com.apple.backupd\x08\x00\x00\x00\x00\x00\x00\x01\x01\x00\x00\x00\x00\x00\x00\x00\x01\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x1c";
    let (Ok(path), Ok(name)) = (std::ffi::CString::new(p.as_os_str().as_bytes()), std::ffi::CString::new(BACKUP_MARK)) else { return };
    // SAFETY: both strings are NUL-terminated and live for the call.
    let r = unsafe { libc::setxattr(path.as_ptr(), name.as_ptr(), VALUE.as_ptr().cast(), VALUE.len(), 0, 0) };
    if r != 0 {
        eprintln!("learning-skills-app: the AI's Undo list couldn't be marked to stay out of backups: {}", std::io::Error::last_os_error());
    }
}

/// Tests only: whether `p` has the backup mark.
#[cfg(test)]
pub fn excluded_from_backups(p: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let (Ok(path), Ok(name)) = (std::ffi::CString::new(p.as_os_str().as_bytes()), std::ffi::CString::new(BACKUP_MARK)) else { return false };
    // SAFETY: a size query; no buffer is written.
    unsafe { libc::getxattr(path.as_ptr(), name.as_ptr(), std::ptr::null_mut(), 0, 0, 0) > 0 }
}

fn title_json(t: &RichText) -> Value {
    json!({ "text": t.text, "runs": learning_skills_store::block_row::runs_to_json(&t.runs) })
}

fn title_of(v: &Value) -> Option<RichText> {
    let text = v["text"].as_str()?.to_string();
    let runs = learning_skills_store::block_row::runs_from_json(v["runs"].as_str()?, text.len());
    Some(RichText { text, runs })
}

fn doc_json(d: &Document) -> Value {
    json!({
        "title": title_json(&d.title),
        "icon": d.icon,
        "cover": d.cover,
        "rows": learning_skills_store::rows_of(&d.blocks),
        "created": d.created_at,
        "modified": d.modified_at,
    })
}

fn doc_of(v: &Value) -> Option<Document> {
    let rows: Vec<learning_skills_store::BlockRow> = serde_json::from_value(v["rows"].clone()).ok()?;
    Some(Document {
        title: title_of(&v["title"])?,
        icon: v["icon"].as_str().map(str::to_string),
        cover: v["cover"].as_str().map(str::to_string),
        blocks: learning_skills_store::blocks_from_rows(rows),
        created_at: v["created"].as_i64()?,
        modified_at: v["modified"].as_i64()?,
    })
}

fn place_json(p: Option<Place>) -> Value {
    p.map_or(Value::Null, |(parent, i)| json!([parent.map(|d| d.0), i]))
}

fn place_of(v: &Value) -> Option<Option<Place>> {
    if v.is_null() {
        return Some(None);
    }
    let a = v.as_array()?;
    let parent = if a.first()?.is_null() { None } else { Some(DocId(a[0].as_u64()?)) };
    Some(Some((parent, a.get(1)?.as_u64()? as usize)))
}

/// One touched note, with its uid (`uids`): an Empty finds it by that,
/// since a deleted note's id is gone from the library.
fn touched_json(t: &Touched, uid: Option<&str>) -> Value {
    json!({
        "id": t.id.0,
        "uid": uid,
        "before": t.before.as_ref().map(doc_json),
        "after": t.after.as_ref().map(doc_json),
        "place_before": place_json(t.place_before),
        "place_after": place_json(t.place_after),
    })
}

fn touched_of(v: &Value) -> Option<Touched> {
    let doc = |k: &str| if v[k].is_null() { Some(None) } else { doc_of(&v[k]).map(Some) };
    Some(Touched {
        id: DocId(v["id"].as_u64()?),
        before: doc("before")?,
        after: doc("after")?,
        place_before: place_of(&v["place_before"])?,
        place_after: place_of(&v["place_after"])?,
    })
}

/// Note `id`'s uid in the library, if it has one.
fn uid_in(lib: &Connection, id: DocId) -> Option<String> {
    lib.query_row("SELECT uid FROM cards WHERE id = ?", [id.0 as i64], |r| r.get::<_, String>(0)).ok().filter(|u| !u.is_empty())
}

/// Entry `e` written (or written again), then the file pruned. `lib`:
/// the library, for the notes' uids. `closed`: made by `--mcp-server`.
pub fn save_in(conn: &Connection, lib: &Connection, e: &Entry, closed: bool, now: i64) -> Result<(), String> {
    let notes = Value::Array(e.notes.iter().map(|t| touched_json(t, uid_in(lib, t.id).as_deref())).collect()).to_string();
    conn.execute(
        "INSERT INTO entries(id, turn, at, what, undone, outcome, closed, notes, bytes) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(id) DO UPDATE SET what = excluded.what, undone = excluded.undone, outcome = excluded.outcome, notes = excluded.notes, bytes = excluded.bytes",
        params![e.id as i64, e.turn.map(|t| t as i64), e.at, e.what, e.undone, e.outcome, closed, notes, notes.len() as i64],
    )
    .map_err(|e| e.to_string())?;
    prune_in(conn, now)
}

/// An entry made by `--mcp-server` while the app was closed: given the
/// id after the file's largest (the app's next launch starts after it),
/// and no chat turn.
pub fn save_closed_in(conn: &Connection, lib: &Connection, mut e: Entry, now: i64) -> Result<u64, String> {
    let last: i64 = conn.query_row("SELECT coalesce(max(id), 0) FROM entries", [], |r| r.get(0)).map_err(|e| e.to_string())?;
    e.id = last as u64 + 1;
    e.turn = None;
    save_in(conn, lib, &e, true, now)?;
    Ok(e.id)
}

/// Entry `id`'s undone and outcome, as they changed.
pub fn set_state_in(conn: &Connection, id: u64, undone: bool, outcome: Option<&str>) -> Result<(), String> {
    conn.execute("UPDATE entries SET undone = ?, outcome = ? WHERE id = ?", params![undone, outcome, id as i64]).map(drop).map_err(|e| e.to_string())
}

/// The last `KEEP`, none older than `KEEP_SECS`, and the oldest out until
/// the rest is under `KEEP_BYTES`.
pub fn prune_in(conn: &Connection, now: i64) -> Result<(), String> {
    let run = || -> rusqlite::Result<usize> {
        let mut gone = conn.execute("DELETE FROM entries WHERE id NOT IN (SELECT id FROM entries ORDER BY id DESC LIMIT ?)", [KEEP as i64])?;
        gone += conn.execute("DELETE FROM entries WHERE at < ?", [now - KEEP_SECS])?;
        loop {
            let total: i64 = conn.query_row("SELECT coalesce(sum(bytes), 0) FROM entries", [], |r| r.get(0))?;
            if total <= KEEP_BYTES {
                return Ok(gone);
            }
            gone += conn.execute("DELETE FROM entries WHERE id = (SELECT min(id) FROM entries)", [])?;
        }
    };
    // Something pruned: its text out of the write-ahead log too, as for
    // a strip (`secure_delete` clears only the file's own pages).
    if run().map_err(|e| e.to_string())? > 0 {
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);").map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Every entry in the file, oldest first; one made while the app was
/// closed says so. `None` from a row that can't be read: the whole file
/// is unreadable then (`load_at`).
pub fn read_in(conn: &Connection) -> Result<Vec<Entry>, String> {
    let mut stmt = conn.prepare("SELECT id, turn, at, what, undone, outcome, closed, notes FROM entries ORDER BY id").map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, Option<i64>>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, bool>(4)?,
                r.get::<_, Option<String>>(5)?,
                r.get::<_, bool>(6)?,
                r.get::<_, String>(7)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for row in rows {
        let (id, turn, at, what, undone, outcome, closed, notes) = row.map_err(|e| e.to_string())?;
        let notes: Value = serde_json::from_str(&notes).map_err(|e| e.to_string())?;
        let notes = notes.as_array().ok_or("an entry's notes aren't a list")?.iter().map(touched_of).collect::<Option<Vec<_>>>().ok_or("an entry's note can't be read")?;
        let what = if closed { format!("{what}{WHILE_CLOSED}") } else { what };
        out.push(Entry { id: id as u64, what, at, notes, undone, outcome, turn: turn.map(|t| t as u64) });
    }
    Ok(out)
}

/// What a launch read: the entries, or the line to say once because the
/// file couldn't be read (it's set aside, and an empty one starts).
pub enum Loaded {
    Entries(Vec<Entry>),
    SetAside(PathBuf),
    /// Made by a newer version: left as it is, and not written this
    /// session.
    Newer,
}

/// The file at `p`, read at launch. Unreadable (damaged, newer): set
/// aside under a dated name, never removed, and the list starts empty.
/// `library.db` is never touched.
pub fn load_at(p: &Path) -> Loaded {
    if !p.exists() {
        return Loaded::Entries(Vec::new());
    }
    // A newer version's: left in place, so that version keeps its list.
    // Read without writing (no WAL set up, no table made).
    let version = Connection::open_with_flags(p, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .and_then(|c| c.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)));
    if version.is_ok_and(|v| v > VERSION) {
        return Loaded::Newer;
    }
    match open_at(p).and_then(|c| read_in(&c)) {
        Ok(entries) => Loaded::Entries(entries),
        Err(e) => {
            eprintln!("learning-skills-app: the AI's Undo list couldn't be read: {e}");
            let aside = p.with_file_name(format!("{FILE}.unreadable-{}", crate::persistence::now()));
            for (from, to) in [(p.to_path_buf(), aside.clone()), (side(p, "-wal"), side(&aside, "-wal")), (side(p, "-shm"), side(&aside, "-shm"))] {
                if from.exists() && std::fs::rename(&from, &to).is_err() {
                    eprintln!("learning-skills-app: {} couldn't be set aside", from.display());
                }
            }
            Loaded::SetAside(aside)
        }
    }
}

fn side(p: &Path, suffix: &str) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(suffix);
    PathBuf::from(s)
}

/// The notes with uids `uids` were deleted for good: every entry that
/// touched one loses that note's text, in the file, and reads that a
/// note was deleted for good. The ids it had, for the list in memory.
pub fn strip_in(conn: &Connection, uids: &[String]) -> Result<Vec<(u64, DocId)>, String> {
    let mut stripped = Vec::new();
    let rows: Vec<(i64, String, String)> = conn
        .prepare("SELECT id, what, notes FROM entries")
        .and_then(|mut s| s.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect())
        .map_err(|e| e.to_string())?;
    for (id, what, notes) in rows {
        let Ok(Value::Array(list)) = serde_json::from_str::<Value>(&notes) else { continue };
        let (gone, kept): (Vec<Value>, Vec<Value>) = list.into_iter().partition(|t| t["uid"].as_str().is_some_and(|u| uids.iter().any(|x| x == u)));
        if gone.is_empty() {
            continue;
        }
        stripped.extend(gone.iter().filter_map(|t| t["id"].as_u64()).map(|n| (id as u64, DocId(n))));
        let what = gone_words(&what, kept.is_empty());
        let notes = Value::Array(kept).to_string();
        conn.execute("UPDATE entries SET what = ?, notes = ?, bytes = ? WHERE id = ?", params![what, notes, notes.len() as i64, id]).map_err(|e| e.to_string())?;
    }
    // The old text out of the write-ahead log too (`secure_delete`
    // zeroes it in the file's own pages).
    if !stripped.is_empty() {
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);").map_err(|e| e.to_string())?;
    }
    Ok(stripped)
}

/// The uids the file has for notes `ids` (this Mac's ids), from the
/// entries that touched them: for notes already gone from `cards`.
pub fn uids_of_in(conn: &Connection, ids: &[DocId]) -> Result<Vec<String>, String> {
    let lists: Vec<String> = conn
        .prepare("SELECT notes FROM entries")
        .and_then(|mut s| s.query_map([], |r| r.get(0))?.collect())
        .map_err(|e| e.to_string())?;
    let mut out: Vec<String> = Vec::new();
    for notes in lists {
        let Ok(Value::Array(list)) = serde_json::from_str::<Value>(&notes) else { continue };
        for t in list {
            if let (Some(id), Some(uid)) = (t["id"].as_u64(), t["uid"].as_str())
                && ids.contains(&DocId(id))
                && !out.iter().any(|u| u == uid)
            {
                out.push(uid.to_string());
            }
        }
    }
    Ok(out)
}

/// An entry's words once one of its notes was deleted for good.
pub fn gone_words(what: &str, nothing_left: bool) -> String {
    if what.ends_with(&format!("({GONE_FOR_GOOD})")) || what == format!("Changed {GONE_FOR_GOOD}") {
        return what.to_string();
    }
    if nothing_left { format!("Changed {GONE_FOR_GOOD}") } else { format!("{what} ({GONE_FOR_GOOD})") }
}

#[cfg(test)]
#[path = "ai_undo_file_tests.rs"]
mod tests;
