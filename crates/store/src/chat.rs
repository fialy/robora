//! Saved AI chats: two tables of their own (`chats`, `chat_lines`),
//! created only if missing (`chat_schema`). The library's tables are never
//! touched here.
//!
//! Moved from the desktop app's `persistence.rs` (step 8a0 of
//! `docs/design/ios-chat.md`) with the same schema and behaviour, so the
//! phone and Neovim can keep chats too. Nothing here syncs yet: that's 8a.

use crate::change::{Change, Op};
use std::collections::HashSet;
use rusqlite::{Connection, OptionalExtension, params};

/// A saved chat, as a list shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct ChatSummary {
    pub id: i64,
    pub title: String,
    pub created: i64,
    pub updated: i64,
}

/// One line of a chat: its kind (`user`, `assistant`, `system`, `error`)
/// and its text, as stored.
#[derive(Clone, Debug, PartialEq)]
pub struct ChatLine {
    pub kind: String,
    pub text: String,
}

impl ChatLine {
    pub fn new(kind: &str, text: &str) -> ChatLine {
        ChatLine { kind: kind.into(), text: text.into() }
    }
}

/// Create the chat tables if they don't exist yet.
pub fn chat_schema(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS chats (
          id      INTEGER PRIMARY KEY,
          title   TEXT NOT NULL,
          created INTEGER NOT NULL,
          updated INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS chat_lines (
          chat_id INTEGER NOT NULL,
          seq     INTEGER NOT NULL,
          kind    TEXT NOT NULL,
          text    TEXT NOT NULL,
          PRIMARY KEY (chat_id, seq)
        );
        ",
    )?;
    migrate_chat_session(conn);
    // Converted: the guard, also on a library an earlier build converted;
    // what an older build left in it is forgotten.
    if chats_synced(conn) {
        keep_uids(conn)?;
        forget_gone(conn)?;
        convert_cuts_in(conn, false)?;
    }
    Ok(())
}

/// The one-way guard (8a): an older build (481) saves a chat by deleting
/// its lines and inserting them again without their uid and clock time,
/// which would make every line a new one, here and on every device. Older
/// builds can't be changed, so the rule is in the file: a line deleted
/// with a uid is kept in `chat_lines_gone`; a line inserted without one
/// takes back the uid and clock time of the gone line in the same place
/// (chat, seq) of the same kind, whose text it is or starts with (a reply
/// saved again while it streamed). One with no match is new, and gets its
/// uid at the next open (`fill_chat_uids`). This build empties the table
/// at every open and after each of its own deletes, so what it deletes
/// stays deleted. A line taken back keeps its `sent` too, so an older
/// build's save never makes a sent line look unsent.
///
/// Made again at every open (dropped first): a library converted by an
/// earlier build of 8a gets today's triggers. The table is emptied at
/// every open anyway, so dropping it loses nothing.
const KEEP_UIDS: &str = "
    DROP TRIGGER IF EXISTS chat_lines_keep_gone;
    DROP TRIGGER IF EXISTS chat_lines_take_back;
    DROP TABLE IF EXISTS chat_lines_gone;
    CREATE TABLE chat_lines_gone (
      chat_id INTEGER NOT NULL, seq INTEGER NOT NULL, kind TEXT NOT NULL,
      text TEXT NOT NULL, uid TEXT NOT NULL, hlc TEXT, sent INTEGER NOT NULL
    );
    CREATE TRIGGER chat_lines_keep_gone BEFORE DELETE ON chat_lines WHEN OLD.uid IS NOT NULL
    BEGIN
      INSERT INTO chat_lines_gone(chat_id, seq, kind, text, uid, hlc, sent)
      VALUES (OLD.chat_id, OLD.seq, OLD.kind, OLD.text, OLD.uid, OLD.hlc, OLD.sent);
    END;
    CREATE TRIGGER chat_lines_take_back AFTER INSERT ON chat_lines WHEN NEW.uid IS NULL
    BEGIN
      UPDATE chat_lines SET
        uid = (SELECT g.uid FROM chat_lines_gone g WHERE g.chat_id = NEW.chat_id AND g.seq = NEW.seq AND g.kind = NEW.kind
               AND substr(NEW.text, 1, length(g.text)) = g.text ORDER BY g.rowid DESC LIMIT 1),
        hlc = (SELECT g.hlc FROM chat_lines_gone g WHERE g.chat_id = NEW.chat_id AND g.seq = NEW.seq AND g.kind = NEW.kind
               AND substr(NEW.text, 1, length(g.text)) = g.text ORDER BY g.rowid DESC LIMIT 1),
        sent = (SELECT g.sent FROM chat_lines_gone g WHERE g.chat_id = NEW.chat_id AND g.seq = NEW.seq AND g.kind = NEW.kind
               AND substr(NEW.text, 1, length(g.text)) = g.text ORDER BY g.rowid DESC LIMIT 1)
      WHERE rowid = NEW.rowid AND EXISTS (SELECT 1 FROM chat_lines_gone g WHERE g.chat_id = NEW.chat_id AND g.seq = NEW.seq
               AND g.kind = NEW.kind AND substr(NEW.text, 1, length(g.text)) = g.text);
      DELETE FROM chat_lines_gone WHERE chat_id = NEW.chat_id AND seq = NEW.seq;
    END;
";

fn keep_uids(conn: &Connection) -> rusqlite::Result<()> {
    has_sent(conn)?;
    conn.execute_batch(KEEP_UIDS)
}

/// `chat_lines.sent` (the owner, 2026-12-22): 0 not sent yet, 1 sent (or
/// pulled: the hub has it), 2 held (in the chat before the conversion;
/// phase 3 asks him whether those go), 3 kept here only (held, and his
/// answer was "only new ones", or its chat was deleted here first). A library converted by an earlier
/// build of 8a gets it here, its lines held, as the conversion holds them.
/// Some of those may be on the hub already (pulled, or sent by that
/// build): phase 3 sending a 2 again is harmless, as the hub and every
/// device take a line once by its uid.
fn has_sent(conn: &Connection) -> rusqlite::Result<()> {
    let has = conn.query_row("SELECT 1 FROM pragma_table_info('chat_lines') WHERE name = 'sent'", [], |_| Ok(())).is_ok();
    if has {
        return Ok(());
    }
    // One transaction: the column never exists with the old lines unheld
    // (at 0 they would all be sent as new).
    crate::in_tx(conn, || {
        conn.execute("ALTER TABLE chat_lines ADD COLUMN sent INTEGER NOT NULL DEFAULT 0", [])?;
        #[cfg(test)]
        if sent_tests::FAIL_MID_SENT.with(|f| f.get()) {
            return Err(rusqlite::Error::InvalidQuery);
        }
        conn.execute("UPDATE chat_lines SET sent = 2", []).map(drop)
    })
}

/// This build's own deletes aren't kept (`KEEP_UIDS`).
fn forget_gone(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM chat_lines_gone", []).map(|_| ())
}

/// Add `chats.claude_session` (the Claude Code session a chat resumes)
/// if it's missing. The first time, the database is copied next to itself
/// first (`<db>.pre-chat-session-<time>`, `auto_backup`); if that copy fails the
/// column isn't added, and chats just don't resume.
fn migrate_chat_session(conn: &Connection) {
    let has: bool = conn
        .query_row("SELECT 1 FROM pragma_table_info('chats') WHERE name = 'claude_session'", [], |_| Ok(true))
        .unwrap_or(false);
    if has {
        return;
    }
    if let Some(path) = conn.path().filter(|p| !p.is_empty()) {
        // A consistent copy, WAL included, in one file; checked and
        // recorded as an automatic backup (`backups.rs`).
        if let Err(e) = crate::backups::auto_backup(conn, std::path::Path::new(path), "pre-chat-session") {
            eprintln!("chats migration: the backup before it failed ({}); not migrating", crate::for_log(&e));
            return;
        }
    }
    if let Err(e) = conn.execute("ALTER TABLE chats ADD COLUMN claude_session TEXT", []) {
        eprintln!("chats migration: {e}");
    }
}

/// Synced chats (8a, `docs/design/ios-chat.md` §11.1): `chats.uid` and
/// `chats.deleted`, `chat_lines.uid` (UUIDv7) and `chat_lines.hlc`, added
/// and filled once.
///
/// A file database is backed up next to itself first
/// (`<db>.pre-chat-sync-<time>`, `backup_db`); if that fails nothing is
/// changed and the error is returned. The change itself is one
/// transaction: a failure part-way leaves the old schema and every row as
/// it was. Run again, it only fills rows that have no uid (from a build
/// that wrote them without), and makes no second backup. It writes no
/// change to the sync log: the first sync after it sends the chats.
///
/// Returns the backup's path, if one was made.
pub fn migrate_chat_sync(conn: &Connection) -> Result<Option<std::path::PathBuf>, String> {
    chat_schema(conn).map_err(|e| e.to_string())?;
    let has: bool = conn
        .query_row("SELECT 1 FROM pragma_table_info('chats') WHERE name = 'uid'", [], |_| Ok(true))
        .unwrap_or(false);
    let path = conn.path().filter(|p| !p.is_empty()).map(str::to_owned);
    // A damaged library isn't backed up (its backup would fail its check
    // too, and every launch would leave one more), nor converted.
    if path.is_some() && !has {
        let ok = conn.query_row("PRAGMA quick_check", [], |r| r.get::<_, String>(0)).is_ok_and(|r| r == "ok");
        if !ok {
            return Err("the library didn't pass its check, so no backup was made and chats weren't converted; nothing changed".into());
        }
    }
    let backup = match path {
        Some(path) if !has => Some(crate::backups::auto_backup(conn, std::path::Path::new(&path), "pre-chat-sync")?),
        _ => None,
    };
    #[cfg(test)]
    if let Some(b) = backup.as_ref().filter(|_| sync_migration_tests::DAMAGED_BACKUP.with(|f| f.get())) {
        sync_migration_tests::damage(b);
    }
    // The conversion is one-way: only over a backup that checks out.
    if let Some(b) = &backup {
        let ok = rusqlite::Connection::open_with_flags(b, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .and_then(|c| c.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0)))
            .is_ok_and(|r| r == "ok");
        if !ok {
            // Useless, and each launch would make another: this call's own
            // backup goes, by the path it was made at; nothing else.
            let gone = match std::fs::remove_file(b) {
                Ok(()) => "was removed".to_string(),
                Err(e) => format!("couldn't be removed ({e})"),
            };
            return Err(format!("the backup {} didn't pass its check and {gone}, so chats weren't converted; nothing changed", b.display()));
        }
    }
    conn.execute_batch("BEGIN IMMEDIATE").map_err(|e| e.to_string())?;
    let done = (|| -> rusqlite::Result<()> {
        if !has {
            conn.execute_batch(SYNC_COLUMNS)?;
        }
        #[cfg(test)]
        if sync_migration_tests::FAIL_MID_MIGRATION.with(|f| f.get()) {
            return Err(rusqlite::Error::InvalidQuery);
        }
        fill_chat_uids(conn)?;
        conn.execute_batch(SYNC_INDEXES)?;
        // In the same transaction as the columns: never one without the other.
        keep_uids(conn)?;
        forget_gone(conn)?;
        // The cuts too: counts become the clocks just given (B).
        convert_cuts_in(conn, true)
    })();
    match done {
        Ok(()) => conn.execute_batch("COMMIT").map_err(|e| e.to_string())?,
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK");
            return Err(format!("chats not migrated, nothing changed: {e}"));
        }
    }
    Ok(backup)
}

/// A uid for every chat and line that has none, in order; a clock time
/// for every line that has none.
fn fill_chat_uids(conn: &Connection) -> rusqlite::Result<()> {
    let chats: Vec<i64> = conn.prepare("SELECT id FROM chats WHERE uid IS NULL ORDER BY id")?.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
    for id in chats {
        conn.execute("UPDATE chats SET uid = ? WHERE id = ?", params![uuid::Uuid::new_v4().to_string(), id])?;
    }
    let lines: Vec<(i64, i64, bool, bool)> = conn
        .prepare("SELECT chat_id, seq, uid IS NULL, hlc IS NULL FROM chat_lines WHERE uid IS NULL OR hlc IS NULL ORDER BY chat_id, seq")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
        .collect::<Result<_, _>>()?;
    if lines.is_empty() {
        return Ok(());
    }
    let device = crate::log::device_id(conn);
    let mut clock = crate::read_meta_in(conn, crate::log::META_HLC).and_then(|s| crate::hlc::Hlc::parse(&s));
    for (chat, seq, no_uid, no_hlc) in lines {
        if no_uid {
            conn.execute("UPDATE chat_lines SET uid = ? WHERE chat_id = ? AND seq = ?", params![crate::log::new_uid(), chat, seq])?;
        }
        if no_hlc {
            let t = crate::hlc::Hlc::tick(clock.as_ref(), crate::now_ms(), &device);
            conn.execute("UPDATE chat_lines SET hlc = ? WHERE chat_id = ? AND seq = ?", params![t.to_string(), chat, seq])?;
            clock = Some(t);
        }
    }
    // The clock in `meta` is left alone (the migration changes nothing
    // but the chat tables); later times come from the wall clock.
    let _ = clock;
    Ok(())
}

/// The Claude Code session chat `id` resumes, if it has one.
pub fn chat_session_in(conn: &Connection, id: i64) -> Option<String> {
    conn.query_row("SELECT claude_session FROM chats WHERE id = ?", params![id], |r| r.get(0))
        .ok()
        .flatten()
}

/// No chat resumes its session any more; its lines stay as they are.
pub fn forget_sessions_in(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute("UPDATE chats SET claude_session = NULL", []).map(|_| ())
}

/// Set (or clear) the Claude Code session chat `id` resumes.
pub fn set_chat_session_in(conn: &Connection, id: i64, session: Option<&str>) -> rusqlite::Result<()> {
    conn.execute("UPDATE chats SET claude_session = ? WHERE id = ?", params![session, id])?;
    Ok(())
}

/// `meta`: how many lines of each chat (by its id, on this Mac) came
/// before the last lock from AI. They stay to be read, but are never sent
/// to an AI again (`docs/design/ai-web-tools.md`, guard A).
const CUT_KEY: &str = "ai.chat_cut";

/// One chat's cut. Migrated, the clock (`hlc`, `uid`) of its last cut
/// line: lines load in clock order, so a line is cut if it sorts at or
/// before it, and a late line with an older clock is cut too (B). Not
/// migrated (lines in `seq` order, no clocks), a count, as before; an
/// old count is made a clock once the library is migrated
/// (`convert_cuts_in`).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
enum Cut {
    Lines(usize),
    At { hlc: String, uid: String },
}

type Cuts = std::collections::BTreeMap<i64, Cut>;

/// Chat `id`'s cut, for a reader: nothing cut, everything up to a line's
/// clock, the first `n` lines (a library not migrated), or everything
/// (the cuts can't be read).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChatCut {
    Open,
    Through { hlc: String, uid: String },
    Lines(usize),
    All,
}

fn cuts_in(conn: &Connection) -> rusqlite::Result<Cuts> {
    let s: Option<String> = conn.query_row("SELECT value FROM meta WHERE key = ?", params![CUT_KEY], |r| r.get(0)).optional()?;
    match s {
        None => Ok(Cuts::new()),
        Some(s) => serde_json::from_str(&s).map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e))),
    }
}

fn write_cuts_in(conn: &Connection, cuts: &Cuts) -> rusqlite::Result<()> {
    let value = serde_json::to_string(cuts).map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
    conn.execute(
        "INSERT INTO meta(key, value) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![CUT_KEY, value],
    )?;
    Ok(())
}

/// A clock cut covering chat `id`'s first `n` lines, in the order they
/// load (`by_seq`: in `seq` order): the newest clock among them, so each
/// of them sorts at or before it. `None` if it has fewer than `n` lines
/// (a cut set before its lines were saved stays a count until they are:
/// lines saved later get later clocks) or none has a clock.
fn clock_of_line(conn: &Connection, id: i64, n: usize, by_seq: bool) -> rusqlite::Result<Option<Cut>> {
    let have: i64 = conn.query_row("SELECT count(*) FROM chat_lines WHERE chat_id = ?", [id], |r| r.get(0))?;
    if n == 0 || (have as usize) < n {
        return Ok(None);
    }
    let sql = format!(
        "SELECT hlc, uid FROM (SELECT hlc, uid FROM chat_lines WHERE chat_id = ?1 ORDER BY {} LIMIT ?2)
         WHERE hlc IS NOT NULL ORDER BY hlc DESC, uid DESC LIMIT 1",
        if by_seq { "seq" } else { "hlc, uid, seq" }
    );
    let row: Option<(String, Option<String>)> = conn.query_row(&sql, params![id, n as i64], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
    Ok(row.map(|(hlc, uid)| Cut::At { hlc, uid: uid.unwrap_or_default() }))
}

/// The later of two clock cuts (either may be missing).
fn later(a: Option<Cut>, b: Option<Cut>) -> Option<Cut> {
    match (a, b) {
        (Some(Cut::At { hlc: h1, uid: u1 }), Some(Cut::At { hlc: h2, uid: u2 })) => {
            Some(if (&h1, &u1) >= (&h2, &u2) { Cut::At { hlc: h1, uid: u1 } } else { Cut::At { hlc: h2, uid: u2 } })
        }
        (a, b) => a.or(b),
    }
}

/// How many of chat `id`'s lines, in the order they load, `cut` covers.
fn lines_cut(conn: &Connection, id: i64, cut: &Cut) -> rusqlite::Result<usize> {
    Ok(match cut {
        Cut::Lines(n) => *n,
        // A line with no clock (or no uid) sorts first as it loads, so
        // it's at or before every clock.
        Cut::At { hlc, uid } => conn.query_row(
            "SELECT count(*) FROM chat_lines WHERE chat_id = ?1
               AND (hlc IS NULL OR hlc < ?2 OR (hlc = ?2 AND (uid IS NULL OR uid <= ?3)))",
            params![id, hlc, uid],
            |r| r.get::<_, i64>(0),
        )? as usize,
    })
}

/// Whether `new` cuts at or past `old` (a cut never moves back).
fn not_before(conn: &Connection, id: i64, new: &Cut, old: Option<&Cut>) -> rusqlite::Result<bool> {
    Ok(match (new, old) {
        (_, None) => true,
        (Cut::At { hlc: h1, uid: u1 }, Some(Cut::At { hlc: h0, uid: u0 })) => (h1, u1) > (h0, u0),
        (_, Some(old)) => lines_cut(conn, id, new)? > lines_cut(conn, id, old)?,
    })
}

/// The one-time conversion (B): on a migrated library, each old count
/// becomes a clock. A count meant the first lines in the order they
/// loaded when it was cut: `seq` order if the library wasn't migrated
/// then, clock order if it was, which can't be told now; so the later of
/// the two clocks (never uncut; cutting more is safe). In the migration
/// itself (`seq_only`) only `seq` order is possible. A count with more
/// lines than the chat has stays a count until they exist. Unreadable
/// cuts stay as they are (all cut). Run at every open; a second run
/// changes nothing.
fn convert_cuts_in(conn: &Connection, seq_only: bool) -> rusqlite::Result<()> {
    let Ok(cuts) = cuts_in(conn) else { return Ok(()) };
    if !cuts.values().any(|c| matches!(c, Cut::Lines(_))) {
        return Ok(());
    }
    let mut out = Cuts::new();
    for (id, cut) in cuts {
        let c = match cut {
            Cut::Lines(n) => {
                let by_seq = clock_of_line(conn, id, n, true)?;
                let by_clock = if seq_only { None } else { clock_of_line(conn, id, n, false)? };
                later(by_seq, by_clock).unwrap_or(Cut::Lines(n))
            }
            c => c,
        };
        out.insert(id, c);
    }
    write_cuts_in(conn, &out)
}

/// Cut every chat here: none resumes its session, and what each has now
/// isn't sent again. In the caller's transaction, with the lock itself.
pub fn cut_chats_in(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute("UPDATE chats SET claude_session = NULL", [])?;
    let synced = chats_synced(conn);
    let counts = conn
        .prepare("SELECT chat_id, count(*) FROM chat_lines GROUP BY chat_id")?
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)? as usize)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    // Never lowers a cut (one set past the saved lines, or a chat with
    // none yet, keeps its own); unreadable cuts are written afresh.
    let mut cuts = cuts_in(conn).unwrap_or_default();
    for (id, n) in counts {
        let cut = if synced { clock_of_line(conn, id, n, false)?.unwrap_or(Cut::Lines(n)) } else { Cut::Lines(n) };
        if not_before(conn, id, &cut, cuts.get(&id))? {
            cuts.insert(id, cut);
        }
    }
    write_cuts_in(conn, &cuts)
}

/// Chat `id`'s cut, for a reader. `All` if the cuts can't be read.
pub fn cut_of_in(conn: &Connection, id: i64) -> ChatCut {
    match cuts_in(conn) {
        Err(_) => ChatCut::All,
        Ok(c) => match c.get(&id) {
            None | Some(Cut::Lines(0)) => ChatCut::Open,
            Some(Cut::Lines(n)) => ChatCut::Lines(*n),
            Some(Cut::At { hlc, uid }) => ChatCut::Through { hlc: hlc.clone(), uid: uid.clone() },
        },
    }
}

/// How many of chat `id`'s first lines, in the order they load, are
/// never sent again. All of them if that can't be read.
pub fn chat_cut_in(conn: &Connection, id: i64) -> usize {
    let Ok(cuts) = cuts_in(conn) else { return usize::MAX };
    match cuts.get(&id) {
        None => 0,
        Some(cut) => lines_cut(conn, id, cut).unwrap_or(usize::MAX),
    }
}

/// Chat `id`'s lines after its cut, in the order they load, with their
/// uids: what may go to an AI. None if the cut can't be read.
pub fn lines_after_cut_in(conn: &Connection, id: i64) -> rusqlite::Result<Vec<(Option<String>, ChatLine)>> {
    let cut = chat_cut_in(conn, id);
    Ok(load_chat_lines_in(conn, id)?.into_iter().skip(cut).collect())
}

/// Chat `id` is cut after `lines` lines, in the order they load (one that
/// wasn't saved yet, or had more lines, at the lock): migrated, kept as
/// that line's clock. Never moves back: an open chat saving its older
/// count after a cut that came by sync keeps the later one.
pub fn set_chat_cut_in(conn: &Connection, id: i64, lines: usize) -> rusqlite::Result<()> {
    let mut cuts = cuts_in(conn)?;
    let new = if chats_synced(conn) { clock_of_line(conn, id, lines, false)?.unwrap_or(Cut::Lines(lines)) } else { Cut::Lines(lines) };
    if lines == 0 || !not_before(conn, id, &new, cuts.get(&id))? {
        return Ok(());
    }
    cuts.insert(id, new);
    write_cuts_in(conn, &cuts)
}

/// Chat `id` cut at its last line now: for the app after it stops a turn
/// a cut came during, whose lines were saved after that cut.
pub fn cut_chat_now_in(conn: &Connection, id: i64) -> rusqlite::Result<()> {
    let n: i64 = conn.query_row("SELECT count(*) FROM chat_lines WHERE chat_id = ?", [id], |r| r.get(0))?;
    set_chat_cut_in(conn, id, n as usize)
}

const ABOUT: &str = "About: ";

/// A message about other notes than the open one, as the chat keeps it:
/// their titles on one line of its own, then what he wrote.
pub fn about_line(titles: &str, message: &str) -> String {
    format!("{ABOUT}{}\n{message}", titles.split_whitespace().collect::<Vec<_>>().join(" "))
}

/// His own words in a user line: without its `about_line`.
pub fn own_words(text: &str) -> &str {
    match text.split_once('\n') {
        Some((first, rest)) if first.starts_with(ABOUT) && !rest.trim().is_empty() => rest,
        _ => text,
    }
}

/// A chat's title: its first user line, in his own words, on one line, at
/// most 60 characters. Empty if there's no user line.
pub fn chat_title(lines: &[ChatLine]) -> String {
    let first = lines.iter().find(|l| l.kind == "user").map(|l| own_words(&l.text));
    let one_line = first.unwrap_or("").split_whitespace().collect::<Vec<_>>().join(" ");
    one_line.chars().take(60).collect()
}

/// Every saved chat, most recently updated first.
pub fn list_chats_in(conn: &Connection) -> rusqlite::Result<Vec<ChatSummary>> {
    // A chat deleted on another device (8a) isn't listed.
    let sql = if chats_synced(conn) {
        "SELECT id, title, created, updated FROM chats WHERE deleted = 0 ORDER BY updated DESC, id DESC"
    } else {
        "SELECT id, title, created, updated FROM chats ORDER BY updated DESC, id DESC"
    };
    let mut stmt = conn.prepare(sql)?;
    stmt.query_map([], |r| {
        Ok(ChatSummary { id: r.get(0)?, title: r.get(1)?, created: r.get(2)?, updated: r.get(3)? })
    })?
    .collect()
}

/// A chat's lines, in order. Empty if it doesn't exist.
pub fn load_chat_in(conn: &Connection, id: i64) -> rusqlite::Result<Vec<ChatLine>> {
    Ok(load_chat_lines_in(conn, id)?.into_iter().map(|(_, l)| l).collect())
}

/// 8a's columns, added by the migration. `title_hlc`: the clock time of the title
/// (a rename applies only if later).
const SYNC_COLUMNS: &str = "
    ALTER TABLE chats ADD COLUMN uid TEXT;
    ALTER TABLE chats ADD COLUMN deleted INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE chats ADD COLUMN title_hlc TEXT;
    ALTER TABLE chat_lines ADD COLUMN uid TEXT;
    ALTER TABLE chat_lines ADD COLUMN hlc TEXT;
    ALTER TABLE chat_lines ADD COLUMN sent INTEGER NOT NULL DEFAULT 0;
    UPDATE chat_lines SET sent = 2;
";

const SYNC_INDEXES: &str = "
    CREATE UNIQUE INDEX IF NOT EXISTS chats_uid ON chats(uid);
    CREATE UNIQUE INDEX IF NOT EXISTS chat_lines_uid ON chat_lines(uid);
    CREATE TABLE IF NOT EXISTS chat_line_parts (
      uid TEXT NOT NULL, part INTEGER NOT NULL, parts INTEGER NOT NULL,
      chat_uid TEXT NOT NULL, kind TEXT NOT NULL, text TEXT NOT NULL, hlc TEXT NOT NULL,
      PRIMARY KEY (uid, part)
    );
";

/// Ready for pulled chat ops, outside any transaction (the sync calls it
/// before applying a batch): migrated already, or migrated now, through
/// `migrate_chat_sync` and so after its backup, on a library with no
/// chats yet (a phone's or Neovim's first chat op). No backup, no
/// migration: `false`, and the ops wait, parked. A library with chats of
/// its own waits for the migration at start-up.
pub fn prepare_chat_sync(conn: &Connection) -> bool {
    if chat_schema(conn).is_err() {
        return false;
    }
    if chats_synced(conn) {
        return true;
    }
    let empty = conn.query_row("SELECT count(*) FROM chats", [], |r| r.get::<_, i64>(0)).is_ok_and(|n| n == 0);
    empty && migrate_chat_sync(conn).is_ok()
}

/// A pulled `ChatLineAdded` (one part of it).
#[derive(Clone, Debug, PartialEq)]
pub struct PulledLine<'a> {
    pub uid: &'a str,
    pub chat_uid: &'a str,
    pub kind: &'a str,
    pub text: &'a str,
    /// The change's clock time: where the line goes, on every device.
    pub hlc: &'a str,
    pub part: u32,
    pub parts: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ChatApplied {
    /// Applied, or here already (again: no further effect).
    Applied,
    /// Its chat isn't here yet, or chats here aren't migrated: kept, to
    /// apply later.
    Waits,
}

/// A pulled `ChatCreated` (`created` in ms). `true`: a new chat here.
/// Refused on a library whose chats aren't migrated yet (the caller parks
/// it).
pub fn apply_chat_created(conn: &Connection, uid: &str, created_ms: i64) -> rusqlite::Result<bool> {
    if !chats_synced(conn) {
        return Err(rusqlite::Error::ToSqlConversionFailure("chats not migrated for sync".into()));
    }
    let secs = created_ms / 1000;
    Ok(conn.execute("INSERT OR IGNORE INTO chats(title, created, updated, uid) VALUES ('', ?, ?, ?)", params![secs, secs, uid])? == 1)
}

/// A pulled line (or part): once, after the last line here, at its clock
/// time. A line for a chat deleted here brings it back (an edit beats a
/// delete); a chat without a title takes its first question's.
pub fn apply_chat_line(conn: &Connection, l: &PulledLine) -> rusqlite::Result<ChatApplied> {
    if !chats_synced(conn) {
        return Ok(ChatApplied::Waits);
    }
    // Its clock places it (and the cut, B, compares clocks as text): one
    // not in the form this build writes waits, kept, never placed.
    if crate::hlc::Hlc::parse(l.hlc).map(|h| h.to_string()).as_deref() != Some(l.hlc) {
        return Ok(ChatApplied::Waits);
    }
    let Some((chat, title)) = conn
        .query_row("SELECT id, title FROM chats WHERE uid = ?", [l.chat_uid], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
        .optional()?
    else {
        return Ok(ChatApplied::Waits);
    };
    if conn.query_row("SELECT 1 FROM chat_lines WHERE uid = ?", [l.uid], |_| Ok(())).optional()?.is_some() {
        return Ok(ChatApplied::Applied);
    }
    crate::in_tx(conn, || {
        let text = if l.parts > 1 {
            conn.execute(
                "INSERT OR IGNORE INTO chat_line_parts(uid, part, parts, chat_uid, kind, text, hlc) VALUES (?, ?, ?, ?, ?, ?, ?)",
                params![l.uid, l.part, l.parts, l.chat_uid, l.kind, l.text, l.hlc],
            )?;
            let got: Vec<String> = conn.prepare("SELECT text FROM chat_line_parts WHERE uid = ? ORDER BY part")?.query_map([l.uid], |r| r.get(0))?.collect::<Result<_, _>>()?;
            if got.len() < l.parts as usize {
                return Ok(());
            }
            conn.execute("DELETE FROM chat_line_parts WHERE uid = ?", [l.uid])?;
            got.concat()
        } else {
            l.text.to_string()
        };
        conn.execute(
            "INSERT INTO chat_lines(chat_id, seq, kind, text, uid, hlc, sent)
             VALUES (?1, (SELECT COALESCE(MAX(seq), -1) + 1 FROM chat_lines WHERE chat_id = ?1), ?2, ?3, ?4, ?5, 1)",
            params![chat, l.kind, text, l.uid, l.hlc],
        )?;
        let at = crate::hlc::Hlc::parse(l.hlc).map_or(0, |h| (h.wall_ms / 1000) as i64);
        conn.execute("UPDATE chats SET deleted = 0, updated = MAX(updated, ?) WHERE id = ?", params![at, chat])?;
        if title.is_empty() && l.kind == "user" {
            conn.execute("UPDATE chats SET title = ? WHERE id = ?", params![chat_title(&[ChatLine::new(l.kind, &text)]), chat])?;
        }
        Ok(())
    })?;
    Ok(ChatApplied::Applied)
}

/// A pulled `ChatRenamed` at clock time `hlc`: applied only if it's later
/// than the title here (`title_hlc`, set by a rename here too), so every
/// device ends with the same title in whatever order they come. Its chat
/// not here yet: it waits.
pub fn apply_chat_renamed(conn: &Connection, uid: &str, title: &str, hlc: &str) -> rusqlite::Result<ChatApplied> {
    if !chats_synced(conn) {
        return Ok(ChatApplied::Waits);
    }
    let Some(had) = conn.query_row("SELECT title_hlc FROM chats WHERE uid = ?", [uid], |r| r.get::<_, Option<String>>(0)).optional()? else {
        return Ok(ChatApplied::Waits);
    };
    let later = match (crate::hlc::Hlc::parse(hlc), had.as_deref().and_then(crate::hlc::Hlc::parse)) {
        (Some(new), Some(old)) => new > old,
        (Some(_), None) => true,
        (None, _) => false,
    };
    if later {
        conn.execute("UPDATE chats SET title = ?, title_hlc = ? WHERE uid = ?", params![title, hlc, uid])?;
    }
    Ok(ChatApplied::Applied)
}

/// A pulled `ChatDeleted` that saw `lines` of the chat's whole lines
/// (chat-cut-fixes.md step 4). It waits (parked, retried with every batch)
/// while the chat isn't here or the lines the hub has here, pulled or ours
/// it took, are fewer than `lines`: applied early, the chat would show
/// again when its lines came (each line it inserts unhides it). Then the
/// chat is hidden (`deleted`, its lines kept) only if those are exactly
/// the lines it saw and this device has no line of its own the hub hasn't
/// got (not sent, held, or sent and not taken yet): one the delete never
/// saw keeps it shown, here and at the hub (an edit beats a delete). A
/// delete whose lines never all come here (its count held lines this
/// device never gets) stays parked and the chat stays shown: kept, never
/// lost. A line still in parts isn't one yet.
pub fn apply_chat_deleted(conn: &Connection, uid: &str, lines: u32) -> rusqlite::Result<ChatApplied> {
    if !chats_synced(conn) {
        return Ok(ChatApplied::Waits);
    }
    let Some((id, deleted)) = conn.query_row("SELECT id, deleted FROM chats WHERE uid = ?", [uid], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))).optional()? else {
        return Ok(ChatApplied::Waits);
    };
    // Our lines of this chat logged and not yet taken by the hub.
    let mut not_taken = HashSet::new();
    let mut stmt = conn.prepare("SELECT payload FROM pending_changes WHERE uid = ? AND kind = 'chat_line' AND pushed = 0")?;
    for p in stmt.query_map([uid], |r| r.get::<_, String>(0))? {
        if let Some(Change { op: Op::ChatLineAdded { uid, .. }, .. }) = Change::from_json(&p?) {
            not_taken.insert(uid);
        }
    }
    let (mut on_hub, mut ours) = (0i64, false);
    let mut stmt = conn.prepare("SELECT uid, sent FROM chat_lines WHERE chat_id = ?")?;
    for row in stmt.query_map([id], |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, i64>(1)?)))? {
        match row? {
            (Some(l), 1) if !not_taken.contains(&l) => on_hub += 1,
            _ => ours = true,
        }
    }
    if on_hub < i64::from(lines) {
        return Ok(ChatApplied::Waits);
    }
    if deleted == 0 && !ours && on_hub == i64::from(lines) {
        conn.execute("UPDATE chats SET deleted = 1 WHERE id = ?", [id])?;
    }
    Ok(ChatApplied::Applied)
}

/// Whether the chat tables are migrated for sync (8a: uid columns).
pub fn chats_synced(conn: &Connection) -> bool {
    conn.query_row("SELECT 1 FROM pragma_table_info('chat_lines') WHERE name = 'uid'", [], |_| Ok(())).is_ok()
}

/// A chat's lines with their uids (`None` before the migration). Migrated,
/// in clock order (`hlc`, then `uid`): the same on every device, however
/// each stored them; `seq` is only the local order they came in.
pub fn load_chat_lines_in(conn: &Connection, id: i64) -> rusqlite::Result<Vec<(Option<String>, ChatLine)>> {
    let sql = if chats_synced(conn) {
        "SELECT uid, kind, text FROM chat_lines WHERE chat_id = ? ORDER BY hlc, uid, seq"
    } else {
        "SELECT NULL, kind, text FROM chat_lines WHERE chat_id = ? ORDER BY seq"
    };
    let mut stmt = conn.prepare(sql)?;
    stmt.query_map(params![id], |r| Ok((r.get(0)?, ChatLine { kind: r.get(1)?, text: r.get(2)? })))?.collect()
}

/// Save a chat by its lines' uids (8a, a migrated library only): a line
/// with a uid is written only if it changed (and again under that uid if
/// its row is gone); one without gets a new uid and clock time, after the
/// last. Only `dropped` (lines this device had and removed) are deleted:
/// a line it never loaded, pulled from another device while the chat was
/// open here, is never touched. Returns the chat's id and `lines`' uids.
pub fn save_chat_lines_in(
    conn: &mut Connection,
    id: Option<i64>,
    title: &str,
    lines: &[(Option<String>, ChatLine)],
    dropped: &[String],
    now: i64,
) -> rusqlite::Result<(i64, Vec<String>)> {
    save_lines(conn, id, title, lines, dropped, now, None)
}

/// What a save on this device sends (8a): the lines no longer being
/// written, each once.
pub struct Sending<'a> {
    /// The first line still being written (the turn under way: its reply
    /// and tool lines); it and those after it wait for a later save.
    pub open_from: Option<usize>,
    /// Who answered, by line (`CHAT_PROVIDERS`); none given: "claude".
    pub providers: &'a [&'a str],
}

/// `save_chat_lines_in`, and in the same transaction each line that's
/// done and not sent yet (`sent = 0`) logged as `ChatLineAdded` and marked
/// sent, once. The chat's first line to go takes its `ChatCreated` (and
/// its title, as a rename) with it. A chat with held lines (from before
/// the conversion, `sent = 2`) sends nothing until phase 3 asks the owner.
pub fn save_and_send_chat_in(
    conn: &mut Connection,
    id: Option<i64>,
    title: &str,
    lines: &[(Option<String>, ChatLine)],
    dropped: &[String],
    now: i64,
    sending: &Sending,
) -> rusqlite::Result<(i64, Vec<String>)> {
    save_lines(conn, id, title, lines, dropped, now, Some((sending, &[])))
}

/// As `save_and_send_chat_in`, the lines `keep_clock` (by uid) keeping
/// the clock they have: a line relayed to the Mac (2b), whose clock the
/// Mac took as it was, so the two keep agreeing. Every other line sent
/// takes its change's clock (`Clocks`).
#[allow(clippy::too_many_arguments)]
pub fn save_and_send_keeping_clock_in(
    conn: &mut Connection,
    id: Option<i64>,
    title: &str,
    lines: &[(Option<String>, ChatLine)],
    dropped: &[String],
    now: i64,
    sending: &Sending,
    keep_clock: &[String],
) -> rusqlite::Result<(i64, Vec<String>)> {
    save_lines(conn, id, title, lines, dropped, now, Some((sending, keep_clock)))
}

fn save_lines(
    conn: &mut Connection,
    id: Option<i64>,
    title: &str,
    lines: &[(Option<String>, ChatLine)],
    dropped: &[String],
    now: i64,
    sending: Option<(&Sending, &[String])>,
) -> rusqlite::Result<(i64, Vec<String>)> {
    if !chats_synced(conn) {
        return Err(rusqlite::Error::ToSqlConversionFailure("chats not migrated for sync".into()));
    }
    let tx = conn.transaction()?;
    let updated = match id {
        // Saved here: a chat another device deleted comes back (an edit
        // beats a delete).
        Some(id) => tx.execute("UPDATE chats SET title = ?, updated = ?, deleted = 0 WHERE id = ?", params![title, now, id])? == 1,
        None => false,
    };
    let id = match id {
        Some(id) if updated => id,
        _ => {
            tx.execute(
                "INSERT INTO chats(title, created, updated, uid) VALUES (?, ?, ?, ?)",
                params![title, now, now, uuid::Uuid::new_v4().to_string()],
            )?;
            tx.last_insert_rowid()
        }
    };
    let insert = |tx: &rusqlite::Transaction, uid: &str, l: &ChatLine| -> rusqlite::Result<()> {
        tx.execute(
            "INSERT INTO chat_lines(chat_id, seq, kind, text, uid, hlc)
             VALUES (?1, (SELECT COALESCE(MAX(seq), -1) + 1 FROM chat_lines WHERE chat_id = ?1), ?2, ?3, ?4, ?5)",
            params![id, l.kind, l.text, uid, crate::log::tick(tx)?],
        )?;
        Ok(())
    };
    let mut uids = Vec::with_capacity(lines.len());
    for (uid, l) in lines {
        match uid {
            Some(uid) => {
                let saved: Option<(String, String)> = tx
                    .query_row("SELECT kind, text FROM chat_lines WHERE chat_id = ? AND uid = ?", params![id, uid], |r| Ok((r.get(0)?, r.get(1)?)))
                    .optional()?;
                match saved {
                    Some((k, t)) if k == l.kind && t == l.text => {}
                    Some(_) => {
                        tx.execute("UPDATE chat_lines SET kind = ?, text = ? WHERE chat_id = ? AND uid = ?", params![l.kind, l.text, id, uid])?;
                    }
                    None => insert(&tx, uid, l)?,
                }
                uids.push(uid.clone());
            }
            None => {
                let uid = crate::log::new_uid();
                insert(&tx, &uid, l)?;
                uids.push(uid);
            }
        }
    }
    // Only a line never sent goes: one the hub has (or may get, held)
    // stays, so a delete's line count never falls below the hub's.
    for uid in dropped {
        tx.execute("DELETE FROM chat_lines WHERE chat_id = ? AND uid = ? AND sent = 0", params![id, uid])?;
    }
    forget_gone(&tx)?;
    if let Some((sending, keep)) = sending {
        send_lines(&tx, id, &uids, sending, keep)?;
    }
    tx.commit()?;
    Ok((id, uids))
}

/// The owner's answer about the chats from before the conversion, once
/// given (`release_held_in`): "send" or "only_new".
pub const META_OLD_CHATS: &str = "chats.old_released";

/// What becomes of the chats from before the conversion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OldChats {
    /// "send the N chats you already have to your iPhone too"
    Send,
    /// "only new ones"
    OnlyNew,
}

impl OldChats {
    pub fn key(self) -> &'static str {
        match self {
            OldChats::Send => "send",
            OldChats::OnlyNew => "only_new",
        }
    }

    pub fn from_key(s: &str) -> Option<OldChats> {
        [OldChats::Send, OldChats::OnlyNew].into_iter().find(|c| c.key() == s)
    }
}

/// The N in the question: chats shown here with lines from before the
/// conversion (a chat deleted here isn't one).
pub fn held_chats_in(conn: &Connection) -> rusqlite::Result<usize> {
    conn.query_row(
        "SELECT count(DISTINCT l.chat_id) FROM chat_lines l JOIN chats c ON c.id = l.chat_id WHERE l.sent = 2 AND c.deleted = 0",
        [],
        |r| r.get::<_, i64>(0),
    )
    .map(|n| n as usize)
}

/// The owner's answer, once, in one transaction: "send" logs each old
/// chat still shown here (its ChatCreated, title and lines, as
/// `send_lines` does) and marks its lines sent; "only new ones" keeps
/// them here only (3), and a chat continued later goes with only its new
/// lines. A chat deleted here never goes. Answered already: nothing.
/// Returns how many chats were sent.
pub fn release_held_in(conn: &Connection, choice: OldChats) -> rusqlite::Result<usize> {
    if crate::read_meta_in(conn, META_OLD_CHATS).is_some() {
        return Ok(0);
    }
    let mut sent = 0;
    crate::in_tx(conn, || {
        conn.execute("UPDATE chat_lines SET sent = 3 WHERE sent = 2 AND chat_id IN (SELECT id FROM chats WHERE deleted = 1)", [])?;
        match choice {
            OldChats::OnlyNew => {
                conn.execute("UPDATE chat_lines SET sent = 3 WHERE sent = 2", [])?;
            }
            OldChats::Send => {
                let chats: Vec<i64> = conn
                    .prepare("SELECT DISTINCT c.id FROM chats c JOIN chat_lines l ON l.chat_id = c.id WHERE l.sent = 2 ORDER BY c.created, c.id")?
                    .query_map([], |r| r.get(0))?
                    .collect::<Result<_, _>>()?;
                for id in chats {
                    let uids: Vec<String> = load_chat_lines_in(conn, id)?.into_iter().filter_map(|(u, _)| u).collect();
                    conn.execute("UPDATE chat_lines SET sent = 0 WHERE chat_id = ? AND sent = 2", [id])?;
                    send_lines(conn, id, &uids, &Sending { open_from: None, providers: &[] }, &[])?;
                    #[cfg(test)]
                    if release_tests::FAIL_MID_RELEASE.with(|f| f.get()) {
                        return Err(rusqlite::Error::InvalidQuery);
                    }
                    sent += 1;
                }
            }
        }
        crate::write_meta_in(conn, META_OLD_CHATS, choice.key())
    })?;
    Ok(sent)
}

/// Whether chat `id` is on the hub: one of its lines went (or came from
/// it). Its `ChatCreated` went with the first.
fn chat_sent(conn: &Connection, id: i64) -> rusqlite::Result<bool> {
    Ok(conn.query_row("SELECT 1 FROM chat_lines WHERE chat_id = ? AND sent = 1 LIMIT 1", [id], |_| Ok(())).optional()?.is_some())
}

/// A title as a rename carries it: at most `CHAT_TITLE_MAX` characters.
fn op_title(title: &str) -> String {
    title.chars().take(crate::change::CHAT_TITLE_MAX).collect()
}

/// Log `title` as chat `uid`'s rename; its clock time becomes the title's.
fn send_title(conn: &Connection, uid: &str, title: &str) -> rusqlite::Result<()> {
    let c = crate::log::emit(conn, Op::ChatRenamed { uid: uid.into(), title: op_title(title) })?;
    conn.execute("UPDATE chats SET title_hlc = ? WHERE uid = ?", params![c.hlc, uid]).map(drop)
}

/// `text` in parts of at most `CHAT_PART_MAX` bytes, cut between letters.
fn parts_of(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = text;
    while rest.len() > crate::change::CHAT_PART_MAX {
        let mut at = crate::change::CHAT_PART_MAX;
        while !rest.is_char_boundary(at) {
            at -= 1;
        }
        out.push(&rest[..at]);
        rest = &rest[at..];
    }
    out.push(rest);
    out
}

fn send_lines(conn: &Connection, id: i64, uids: &[String], sending: &Sending, keep: &[String]) -> rusqlite::Result<()> {
    let held = conn.query_row("SELECT 1 FROM chat_lines WHERE chat_id = ? AND sent = 2 LIMIT 1", [id], |_| Ok(())).optional()?.is_some();
    if held {
        return Ok(());
    }
    let open = sending.open_from.unwrap_or(uids.len());
    let mut to_send = Vec::new();
    for (i, uid) in uids.iter().enumerate().take(open) {
        let row: Option<(String, String)> = conn
            .query_row("SELECT kind, text FROM chat_lines WHERE chat_id = ? AND uid = ? AND sent = 0", params![id, uid], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
        // A kind no other device reads stays here, unsent.
        if let Some((kind, text)) = row.filter(|(k, _)| crate::change::CHAT_LINE_KINDS.contains(&k.as_str())) {
            let provider = sending.providers.get(i).copied().filter(|p| crate::change::CHAT_PROVIDERS.contains(p)).unwrap_or("claude");
            to_send.push((uid, kind, text, provider));
        }
    }
    if to_send.is_empty() {
        return Ok(());
    }
    let (chat_uid, created, title): (String, i64, String) =
        conn.query_row("SELECT uid, created, title FROM chats WHERE id = ?", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
    if !chat_sent(conn, id)? {
        crate::log::emit(conn, Op::ChatCreated { uid: chat_uid.clone(), created: created * 1000 })?;
        if !title.is_empty() {
            send_title(conn, &chat_uid, &title)?;
        }
    }
    // Each line sent takes its change's clock (`take_clock`); which were
    // cut is known first, before any moves.
    let mut clock = Clocks::before(conn, id, to_send.iter().map(|t| t.0.as_str()))?;
    let ts = crate::now_ms() as i64;
    for (uid, kind, text, provider) in to_send {
        let parts = parts_of(&text);
        let n = parts.len() as u32;
        let mut last = None;
        for (k, part) in parts.into_iter().enumerate() {
            let op = Op::ChatLineAdded { uid: uid.clone(), chat_uid: chat_uid.clone(), kind: kind.clone(), text: part.to_string(), ts, provider: provider.to_string(), part: k as u32 + 1, parts: n };
            last = Some(crate::log::emit(conn, op)?.hlc);
        }
        if let Some(hlc) = last
            && !keep.contains(uid)
            && !others_clock(conn, id, uid)?
        {
            clock.take(conn, id, uid, &hlc)?;
        }
        conn.execute("UPDATE chat_lines SET sent = 1 WHERE chat_id = ? AND uid = ?", params![id, uid])?;
    }
    clock.raise(conn, id)
}

/// Whether chat `id`'s line `uid` has another device's clock, by the
/// clock's device part (never by timing): a line the phone relayed,
/// taken here under the phone's clock (2b). It keeps it, so this Mac and
/// the phone agree. One with no clock, or one not in this build's form,
/// is this device's.
fn others_clock(conn: &Connection, id: i64, uid: &str) -> rusqlite::Result<bool> {
    let hlc: Option<String> = conn.query_row("SELECT hlc FROM chat_lines WHERE chat_id = ? AND uid = ?", params![id, uid], |r| r.get(0))?;
    Ok(hlc.as_deref().and_then(crate::hlc::Hlc::parse).is_some_and(|h| h.device != crate::log::device_id(conn)))
}

/// A line sent from here takes its change's clock, the one every other
/// device stores (the last part's: the part that makes it whole, in the
/// hub's order), so it sorts the same everywhere and a start over sends
/// it again at that clock (restate-chat-lines.md). Its save clock was
/// earlier, so a cut line would move past the cut, back to an AI: the cut
/// rises to the cut lines' new clocks, in the same transaction. Which
/// lines were cut is taken before any of them moves, so a line saved
/// after the cut and sent with them (its new clock later still) stays
/// after it. A cut only rises: a line from elsewhere whose clock falls
/// in between is cut too (more, never less). A count over more lines
/// than are here stays as it is (every line here is under it); unreadable
/// cuts cut everything anyway.
struct Clocks {
    /// The lines being sent that were cut.
    cut: HashSet<String>,
    /// The cut as a clock, raised as they move; `None`: left as it is.
    to: Option<Cut>,
}

impl Clocks {
    fn before<'a>(conn: &Connection, id: i64, sending: impl Iterator<Item = &'a str>) -> rusqlite::Result<Clocks> {
        let none = Clocks { cut: HashSet::new(), to: None };
        let Some(cut) = cuts_in(conn).ok().and_then(|c| c.get(&id).cloned()) else { return Ok(none) };
        let under: HashSet<String> = match &cut {
            Cut::Lines(n) => load_chat_lines_in(conn, id)?.into_iter().take(*n).filter_map(|(u, _)| u).collect(),
            Cut::At { hlc, uid } => conn
                .prepare("SELECT uid FROM chat_lines WHERE chat_id = ?1 AND uid IS NOT NULL AND (hlc IS NULL OR hlc < ?2 OR (hlc = ?2 AND uid <= ?3))")?
                .query_map(params![id, hlc, uid], |r| r.get(0))?
                .collect::<Result<_, _>>()?,
        };
        let cut_now: HashSet<String> = sending.filter(|u| under.contains(*u)).map(str::to_string).collect();
        if cut_now.is_empty() {
            return Ok(none);
        }
        let to = match cut {
            Cut::Lines(n) => clock_of_line(conn, id, n, false)?,
            at => Some(at),
        };
        Ok(Clocks { cut: cut_now, to })
    }

    fn take(&mut self, conn: &Connection, id: i64, uid: &str, hlc: &str) -> rusqlite::Result<()> {
        conn.execute("UPDATE chat_lines SET hlc = ? WHERE chat_id = ? AND uid = ?", params![hlc, id, uid])?;
        if self.to.is_some() && self.cut.contains(uid) {
            self.to = later(self.to.take(), Some(Cut::At { hlc: hlc.to_string(), uid: uid.to_string() }));
        }
        Ok(())
    }

    fn raise(self, conn: &Connection, id: i64) -> rusqlite::Result<()> {
        let (Some(to), Ok(mut cuts)) = (self.to, cuts_in(conn)) else { return Ok(()) };
        if cuts.get(&id) != Some(&to) {
            cuts.insert(id, to);
            write_cuts_in(conn, &cuts)?;
        }
        Ok(())
    }
}

/// Save a chat: a new one (`id` None) or over an existing one, its lines
/// replaced, in one transaction; `updated` becomes `now`. Returns its id.
pub fn save_chat_in(
    conn: &mut Connection,
    id: Option<i64>,
    title: &str,
    lines: &[ChatLine],
    now: i64,
) -> rusqlite::Result<i64> {
    let tx = conn.transaction()?;
    // An id whose row is gone (deleted meanwhile) is saved as a new chat.
    let updated = match id {
        Some(id) => tx.execute(
            "UPDATE chats SET title = ?, updated = ? WHERE id = ?",
            params![title, now, id],
        )? == 1,
        None => false,
    };
    // Migrated for sync (8a): every chat and line has a uid, kept.
    let synced = tx.query_row("SELECT 1 FROM pragma_table_info('chat_lines') WHERE name = 'uid'", [], |_| Ok(())).is_ok();
    let id = match id {
        Some(id) if updated => id,
        _ if synced => {
            tx.execute(
                "INSERT INTO chats(title, created, updated, uid) VALUES (?, ?, ?, ?)",
                params![title, now, now, uuid::Uuid::new_v4().to_string()],
            )?;
            tx.last_insert_rowid()
        }
        _ => {
            tx.execute(
                "INSERT INTO chats(title, created, updated) VALUES (?, ?, ?)",
                params![title, now, now],
            )?;
            tx.last_insert_rowid()
        }
    };
    // Only what changed: a line as saved stays (its uid with it); one
    // whose text grew (a reply saved while streaming) keeps its uid; one
    // of another kind, or past the end, is a new line.
    let saved: Vec<(String, String)> = tx
        .prepare("SELECT kind, text FROM chat_lines WHERE chat_id = ? ORDER BY seq")?
        .query_map(params![id], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    for (seq, l) in lines.iter().enumerate() {
        let seq_i = seq as i64;
        match saved.get(seq) {
            Some((k, t)) if *k == l.kind && *t == l.text => {}
            Some((k, _)) if *k == l.kind => {
                tx.execute("UPDATE chat_lines SET text = ? WHERE chat_id = ? AND seq = ?", params![l.text, id, seq_i])?;
            }
            // Another line in that place: a new uid; its clock time stays,
            // so it keeps its place in the order shown.
            // A line sent (or held) is never replaced: the save fails and
            // nothing changes.
            Some(_) if synced => {
                let n = tx.execute(
                    "UPDATE chat_lines SET kind = ?, text = ?, uid = ? WHERE chat_id = ? AND seq = ? AND sent = 0",
                    params![l.kind, l.text, crate::log::new_uid(), id, seq_i],
                )?;
                if n == 0 {
                    return Err(rusqlite::Error::ToSqlConversionFailure("a line already sent can't be replaced; nothing was saved".into()));
                }
            }
            Some(_) => {
                tx.execute("UPDATE chat_lines SET kind = ?, text = ? WHERE chat_id = ? AND seq = ?", params![l.kind, l.text, id, seq_i])?;
            }
            None if synced => {
                tx.execute(
                    "INSERT INTO chat_lines(chat_id, seq, kind, text, uid, hlc) VALUES (?, ?, ?, ?, ?, ?)",
                    params![id, seq_i, l.kind, l.text, crate::log::new_uid(), crate::log::tick(&tx)?],
                )?;
            }
            None => {
                tx.execute("INSERT INTO chat_lines(chat_id, seq, kind, text) VALUES (?, ?, ?, ?)", params![id, seq_i, l.kind, l.text])?;
            }
        }
    }
    // Converted, only lines never sent go from the end: a sent (or held)
    // line stays, so a delete's line count never falls below the hub's.
    let trim = if synced { "DELETE FROM chat_lines WHERE chat_id = ? AND seq >= ? AND sent = 0" } else { "DELETE FROM chat_lines WHERE chat_id = ? AND seq >= ?" };
    tx.execute(trim, params![id, lines.len() as i64])?;
    if synced {
        forget_gone(&tx)?;
    }
    tx.commit()?;
    Ok(id)
}

/// Rename a chat (its `updated` is left alone, so it keeps its place).
pub fn rename_chat_in(conn: &Connection, id: i64, title: &str) -> rusqlite::Result<()> {
    if chats_synced(conn) {
        // Its clock time: a rename from elsewhere made before it doesn't
        // undo it (`apply_chat_renamed`).
        crate::in_tx(conn, || {
            // On the hub: the rename goes too. Not yet: its first line
            // takes the title then (`send_lines`).
            if chat_sent(conn, id)? {
                conn.execute("UPDATE chats SET title = ? WHERE id = ?", params![title, id])?;
                let uid: String = conn.query_row("SELECT uid FROM chats WHERE id = ?", [id], |r| r.get(0))?;
                return send_title(conn, &uid, title);
            }
            let t = crate::log::tick(conn)?;
            conn.execute("UPDATE chats SET title = ?, title_hlc = ? WHERE id = ?", params![title, t, id])?;
            Ok(())
        })?;
        return Ok(());
    }
    conn.execute("UPDATE chats SET title = ? WHERE id = ?", params![title, id])?;
    Ok(())
}

/// Delete a chat and its lines. Converted (8a), it's hidden instead
/// (`deleted = 1`, its lines kept, as a delete from elsewhere does), and
/// one on the hub sends `ChatDeleted` with the lines the hub has from it
/// (sent or pulled): if the hub has more, the delete is refused and the
/// chat comes back with them.
pub fn delete_chat_in(conn: &mut Connection, id: i64) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    if chats_synced(&tx) {
        if chat_sent(&tx, id)? {
            let uid: String = tx.query_row("SELECT uid FROM chats WHERE id = ?", [id], |r| r.get(0))?;
            // Only lines the hub can have (sent from here, or pulled): one
            // unsent or held here never stands in for a line from another
            // device this delete hasn't seen.
            let n: i64 = tx.query_row("SELECT count(*) FROM chat_lines WHERE chat_id = ? AND sent = 1", [id], |r| r.get(0))?;
            crate::log::emit(&tx, Op::ChatDeleted { uid, lines: n as u32 })?;
        }
        tx.execute("UPDATE chats SET deleted = 1 WHERE id = ?", params![id])?;
    } else {
        tx.execute("DELETE FROM chat_lines WHERE chat_id = ?", params![id])?;
        tx.execute("DELETE FROM chats WHERE id = ?", params![id])?;
    }
    // Its number may go to the next chat, which isn't cut.
    if let Ok(mut cuts) = cuts_in(&tx)
        && cuts.remove(&id).is_some()
    {
        write_cuts_in(&tx, &cuts)?;
    }
    tx.commit()
}

/// Starting over (restate-chat-lines.md): the hub's log read again from
/// its start (`restate_chats`, `restate_chat_parts`, `restate_chat_titles`
/// and `restate_chat_deletes` say what it showed), every chat held here,
/// its own or pulled, goes again where the log lacked it, so a chat the
/// restored hub lost survives as long as any device holds it. Per chat,
/// queued in this order so they push in it:
/// - its creation, unless the log showed it;
/// - its title at its own clock (`title_hlc`), unless the log showed one
///   at that clock or later: the same title wins everywhere;
/// - each line the hub can have (`sent = 1`: sent from here or pulled)
///   that the log didn't show whole, in the order it loads (its clock),
///   at its own clock, in parts as first sent (two devices' parts of it
///   combine). Never a held line (`sent` 2 or 3) or an unsent one (0:
///   the normal send takes it);
/// - for a chat deleted here whose delete the log didn't show, the
///   delete, last, counting those lines as `delete_chat_in` does (a
///   receiver waits for them).
///
/// A change of ours still waiting to go (not pushed) isn't queued again.
/// Existing ops only, at their own clocks (creation and delete, whose
/// clocks decide nothing, at a new one), marked restated. Applying them
/// again, from any number of devices, adds nothing (a chat or line is
/// taken once by its uid, a title only if later). A line's `ts` and
/// `provider` aren't kept here: its clock's wall time and "claude". The
/// AI cut is local and isn't looked at: a line under it goes again as
/// the hub had it. A chat with no line the hub can have has nothing the
/// hub had. Returns how many chats went, and how many lines were left
/// out (no clock in this build's form, or one the hub would refuse).
pub fn restate_in(conn: &Connection) -> rusqlite::Result<(usize, usize)> {
    if !chats_synced(conn) {
        return Ok((0, 0));
    }
    // Ours still waiting: they go by the normal push.
    let mut waiting: HashSet<(String, String)> = HashSet::new();
    let rows: Vec<(String, String, String)> = conn
        .prepare("SELECT kind, uid, payload FROM pending_changes WHERE pushed = 0 AND kind LIKE 'chat_%'")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<Result<_, _>>()?;
    for (kind, uid, payload) in rows {
        if let Some(Change { op: Op::ChatLineAdded { uid: line, .. }, .. }) = Change::from_json(&payload) {
            waiting.insert(("line".into(), line));
        }
        waiting.insert((kind, uid));
    }
    let waits = |kind: &str, uid: &str| waiting.contains(&(kind.to_string(), uid.to_string()));
    let seen = |sql: &str, uid: &str| -> rusqlite::Result<bool> { Ok(conn.query_row(sql, [uid], |_| Ok(())).optional()?.is_some()) };
    let chats: Vec<(i64, String, i64, String, Option<String>, bool)> = conn
        .prepare(
            "SELECT id, uid, created, title, title_hlc, deleted FROM chats
             WHERE uid IS NOT NULL AND EXISTS (SELECT 1 FROM chat_lines WHERE chat_id = chats.id AND sent = 1)
             ORDER BY created, id",
        )?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get::<_, i64>(5)? == 1)))?
        .collect::<Result<_, _>>()?;
    let (mut went, mut left) = (0, 0);
    for (id, uid, created, title, title_hlc, deleted) in chats {
        let mut any = false;
        if !seen("SELECT 1 FROM restate_chats WHERE uid = ?", &uid)? && !waits("chat_created", &uid) {
            let hlc = crate::log::tick(conn)?;
            queue_restated(conn, &hlc, Op::ChatCreated { uid: uid.clone(), created: created * 1000 })?;
            any = true;
        }
        if let Some(h) = title_hlc.filter(|h| !title.is_empty() && is_clock(h))
            && !waits("chat_renamed", &uid)
        {
            let shown: Option<String> = conn.query_row("SELECT hlc FROM restate_chat_titles WHERE uid = ?", [&uid], |r| r.get(0)).optional()?;
            if shown.is_none_or(|s| s < h) {
                queue_restated(conn, &h, Op::ChatRenamed { uid: uid.clone(), title: op_title(&title) })?;
                any = true;
            }
        }
        let lines: Vec<(Option<String>, String, String, Option<String>)> = conn
            .prepare("SELECT uid, kind, text, hlc FROM chat_lines WHERE chat_id = ? AND sent = 1 ORDER BY hlc, uid, seq")?
            .query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .collect::<Result<_, _>>()?;
        let mut counted = 0u32;
        for (line, kind, text, hlc) in lines {
            counted += 1;
            let Some(line) = line else { continue };
            let whole: bool = conn.query_row(
                "SELECT count(DISTINCT part) >= max(parts) AND count(*) > 0 FROM restate_chat_parts WHERE uid = ?",
                [&line],
                |r| Ok(r.get::<_, Option<bool>>(0)?.unwrap_or(false)),
            )?;
            if whole || waits("line", &line) {
                continue;
            }
            let Some(hlc) = hlc.filter(|h| is_clock(h)) else {
                left += 1;
                continue;
            };
            let ts = crate::hlc::Hlc::parse(&hlc).map_or(0, |h| h.wall_ms as i64);
            let parts = parts_of(&text);
            let n = parts.len() as u32;
            let ops: Vec<Op> = parts
                .into_iter()
                .enumerate()
                .map(|(k, part)| Op::ChatLineAdded { uid: line.clone(), chat_uid: uid.clone(), kind: kind.clone(), text: part.to_string(), ts, provider: "claude".into(), part: k as u32 + 1, parts: n })
                .collect();
            // One the hub would refuse (it never could have gone) stays
            // here as it is: an error would undo the whole start over.
            if ops.iter().any(|o| o.check().is_err()) {
                left += 1;
                continue;
            }
            for op in ops {
                queue_restated(conn, &hlc, op)?;
            }
            any = true;
        }
        if deleted && !seen("SELECT 1 FROM restate_chat_deletes WHERE uid = ?", &uid)? && !waits("chat_deleted", &uid) {
            let hlc = crate::log::tick(conn)?;
            queue_restated(conn, &hlc, Op::ChatDeleted { uid: uid.clone(), lines: counted })?;
            any = true;
        }
        if any {
            went += 1;
        }
    }
    Ok((went, left))
}

/// A clock in the form this build writes (a receiver places only those).
fn is_clock(h: &str) -> bool {
    crate::hlc::Hlc::parse(h).map(|c| c.to_string()).as_deref() == Some(h)
}

/// Into `pending_changes` at `hlc`, a new id, marked restated (the stamp
/// checks leave those out: they keep the clock they were first made at).
fn queue_restated(conn: &Connection, hlc: &str, op: Op) -> rusqlite::Result<()> {
    let c = Change::new(crate::log::new_uid(), crate::log::device_id(conn), crate::log::device_name(conn), hlc.to_string(), crate::log::library_id(conn), op);
    conn.execute(
        "INSERT INTO pending_changes(change_id, hlc, payload, created_at, uid, kind) VALUES (?, ?, ?, ?, ?, ?)",
        params![c.id, c.hlc, c.to_json(), crate::now(), c.op.uid(), c.op.kind()],
    )?;
    conn.execute("INSERT OR IGNORE INTO restated(change_id) VALUES (?)", [&c.id])?;
    Ok(())
}

/// Why the Mac won't take a phone's line from the relay (2b). Nothing is
/// written for any of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RelayRefusal {
    /// The chat was deleted here: the relay never brings it back.
    Gone,
    /// The line's uid is another chat's, or another line's (other text or
    /// kind): never overwritten, moved or adopted.
    Taken,
    /// The line has an answer after it already.
    Answered,
    /// It would sort before lines this chat has that the phone hadn't
    /// seen: it syncs first, then asks again.
    Behind,
    /// Its clock time isn't one.
    BadClock,
    /// Its clock time is more than `RELAY_AHEAD_MAX_MS` ahead of this
    /// Mac's: taking it would drag this clock forward for good.
    FarAhead,
    /// This library's chats aren't converted for sync yet.
    NotReady,
}

/// Whether this device's clock is before `t`.
fn behind(conn: &Connection, t: &crate::hlc::Hlc) -> bool {
    crate::read_meta_in(conn, crate::log::META_HLC).and_then(|s| crate::hlc::Hlc::parse(&s)).is_none_or(|mine| mine < *t)
}

/// How far ahead of this Mac's clock a phone's line may be.
pub const RELAY_AHEAD_MAX_MS: u64 = 24 * 3600 * 1000;

/// A phone's line, sent with its turn over the relay (2b), taken into
/// chat `chat_uid` under the phone's own line uid and clock time `hlc`,
/// so the same line arriving later by sync changes nothing (one chat, one
/// line, and the same order on every device). An unknown chat is made
/// under the phone's uid. Both are sent from here too, as one with the
/// phone's own. The line ends the chat: returned is the chat's id, the line its last.
/// `now_ms`: this Mac's clock.
pub fn take_relay_line_in(
    conn: &mut Connection,
    chat_uid: &str,
    line_uid: &str,
    text: &str,
    hlc: &str,
    now_ms: u64,
) -> rusqlite::Result<Result<i64, RelayRefusal>> {
    if !chats_synced(conn) {
        return Ok(Err(RelayRefusal::NotReady));
    }
    let Some(clock) = crate::hlc::Hlc::parse(hlc) else { return Ok(Err(RelayRefusal::BadClock)) };
    if clock.wall_ms > now_ms.saturating_add(RELAY_AHEAD_MAX_MS) {
        return Ok(Err(RelayRefusal::FarAhead));
    }
    let tx = conn.transaction()?;
    let last_is = |tx: &Connection, id: i64| -> rusqlite::Result<bool> {
        Ok(load_chat_lines_in(tx, id)?.last().and_then(|(u, _)| u.as_deref()) == Some(line_uid))
    };
    // The line here already: the same one (it synced first, or a retry).
    let here: Option<(i64, String, String, String, bool)> = tx
        .query_row(
            "SELECT l.chat_id, l.kind, l.text, c.uid, c.deleted FROM chat_lines l JOIN chats c ON c.id = l.chat_id WHERE l.uid = ?",
            [line_uid],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get::<_, i64>(4)? != 0)),
        )
        .optional()?;
    if let Some((id, kind, saved, chat, deleted)) = here {
        return Ok(if chat != chat_uid || kind != "user" || saved != text {
            Err(RelayRefusal::Taken)
        } else if deleted {
            Err(RelayRefusal::Gone)
        } else if !last_is(&tx, id)? {
            Err(RelayRefusal::Answered)
        } else {
            // The reply made here sorts after it, however the line came.
            if behind(&tx, &clock) {
                crate::log::observe(&tx, hlc)?;
                tx.commit()?;
            }
            Ok(id)
        });
    }
    // Part of a long line still arriving by sync.
    if tx.query_row("SELECT 1 FROM chat_line_parts WHERE uid = ?", [line_uid], |_| Ok(())).optional()?.is_some() {
        return Ok(Err(RelayRefusal::Taken));
    }
    let now = (now_ms / 1000) as i64;
    let title = chat_title(&[ChatLine::new("user", text)]);
    let id = match tx.query_row("SELECT id, deleted FROM chats WHERE uid = ?", [chat_uid], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)? != 0))).optional()? {
        Some((_, true)) => return Ok(Err(RelayRefusal::Gone)),
        Some((id, false)) => {
            // Named from its first line, as a pulled line names it.
            tx.execute("UPDATE chats SET updated = ?, title = CASE WHEN title = '' THEN ? ELSE title END WHERE id = ?", params![now, title, id])?;
            id
        }
        None => {
            tx.execute("INSERT INTO chats(title, created, updated, uid) VALUES (?, ?, ?, ?)", params![title, now, now, chat_uid])?;
            tx.last_insert_rowid()
        }
    };
    // `sent = 0`: this Mac sends it too, under the same uid, so the
    // question reaches other devices even if the phone's copy never does;
    // the copies are one line everywhere (`uid UNIQUE`, the hub's count by
    // uid). Never counted by a delete here before it's sent.
    tx.execute(
        "INSERT INTO chat_lines(chat_id, seq, kind, text, uid, hlc)
         VALUES (?1, (SELECT COALESCE(MAX(seq), -1) + 1 FROM chat_lines WHERE chat_id = ?1), 'user', ?2, ?3, ?4)",
        params![id, text, line_uid, hlc],
    )?;
    if !last_is(&tx, id)? {
        return Ok(Err(RelayRefusal::Behind)); // dropped with the transaction
    }
    crate::log::observe(&tx, hlc)?;
    tx.commit()?;
    Ok(Ok(id))
}

#[cfg(test)]
#[path = "chat_relay_tests.rs"]
mod relay_tests;

#[cfg(test)]
#[path = "chat_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "chat_sync_migration_tests.rs"]
mod sync_migration_tests;

#[cfg(test)]
#[path = "chat_save_tests.rs"]
mod save_tests;

#[cfg(test)]
#[path = "chat_uid_save_tests.rs"]
mod uid_save_tests;

#[cfg(test)]
#[path = "chat_apply_tests.rs"]
mod apply_tests;

#[cfg(test)]
#[path = "chat_cut_clock_tests.rs"]
mod cut_clock_tests;

#[cfg(test)]
#[path = "chat_old_build_tests.rs"]
mod old_build_tests;

#[cfg(test)]
#[path = "chat_rename_tests.rs"]
mod rename_tests;

#[cfg(test)]
#[path = "chat_delete_tests.rs"]
mod delete_tests;

#[cfg(test)]
#[path = "chat_sent_tests.rs"]
mod sent_tests;

#[cfg(test)]
#[path = "chat_release_tests.rs"]
mod release_tests;
