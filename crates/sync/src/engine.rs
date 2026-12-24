//! One sync round: push what's pending, then pull and apply what's new;
//! then the pictures (`crate::files`).
//!
//! Push: oldest first, in batches of at most 100 changes and 1 MiB. Of a
//! note's body changes (its creation counts) only the first waits to go:
//! it's sent made over the note's current version (`base_rev`), and the
//! next one goes once the hub has taken it. A change is marked pushed
//! only after the hub answered; then a taken body becomes the agreed
//! version here. One the hub refused as stale stays pending: the pull
//! brings what it missed, `apply` merges, and the round pushes again.
//!
//! Pull: from the saved cursor; the cursor moves only after its batch is
//! applied. Applying is idempotent, so a crash between the two just
//! applies the batch again, harmlessly.
//!
//! The network calls don't hold the database: a caller that shares it
//! (the engine, behind its mutex) gives a `Locked`, and each step on the
//! database runs inside `Locked::run`, briefly. An edit made while a push
//! or pull is on the wire is a new pending change (the batch on the wire
//! was marked sent first, so nothing merges into it) and goes next round;
//! a pulled batch is applied over whatever the note is by then.

use crate::{Event, Transport, TransportError};
use learning_skills_store::change::{Change, Op};
use learning_skills_store::log::{self, NoteSync};
use learning_skills_store::{read_meta_in, write_meta_in};
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::HashSet;

#[cfg(test)]
#[path = "chat_push_tests.rs"]
mod chat_push_tests;

const MAX_BATCH: usize = 100;
const MAX_BYTES: usize = 1 << 20;
const PULL_LIMIT: usize = 200;
/// Push-merge-push rounds within one `sync_once`, at most.
const MAX_ROUNDS: usize = 5;

#[derive(Debug)]
pub enum SyncError {
    Transport(TransportError),
    Store(rusqlite::Error),
    /// A simulated crash (`sync_once_with`).
    Crashed,
    /// The caller's side of `Locked` failed (its lock was poisoned, say).
    Caller(String),
    /// The hub's log goes on with a change from a newer build (its type):
    /// what came before it is applied, and the cursor waits before it.
    UpdateNeeded(String),
    /// The hub's log goes on with a change that can't be applied safely
    /// (`PullResult::unreadable`): what came before it is applied, and
    /// the cursor waits before it; nothing of it is written.
    UnreadableChange {
        /// The note's title here, if this device has it.
        title: Option<String>,
        device: String,
        /// Its note body won't read; otherwise its clock isn't in the form.
        body: bool,
    },
}

impl From<rusqlite::Error> for SyncError {
    fn from(e: rusqlite::Error) -> Self {
        SyncError::Store(e)
    }
}

impl From<TransportError> for SyncError {
    fn from(e: TransportError) -> Self {
        SyncError::Transport(e)
    }
}

impl std::fmt::Display for SyncError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SyncError::Transport(e) => write!(f, "{e}"),
            SyncError::Store(e) => write!(f, "database: {e}"),
            SyncError::Crashed => write!(f, "crashed (test)"),
            SyncError::Caller(m) => write!(f, "{m}"),
            SyncError::UpdateNeeded(t) => write!(f, "a change from a newer version of the app ({t}): update this app to keep syncing"),
            SyncError::UnreadableChange { title, device, body: true } => write!(
                f,
                "A change to “{}” from {device} couldn't be read, so it wasn't applied. Your note is as it was.",
                title.as_deref().unwrap_or("a note")
            ),
            SyncError::UnreadableChange { device, body: false, .. } => write!(f, "A change from {device} couldn't be read, so it wasn't applied."),
        }
    }
}

/// What a hub says when its disk is full: the Mac's own hub, in-process,
/// where SQLite's code is at hand (`Storage`'s errors are text). A hub
/// over HTTP answers 500 "storage" with these words, which the client
/// reads as `TransportError::HubDiskFull`.
pub const HUB_DISK_FULL: &str = "the hub's disk is full";

/// The round stopped because a disk is full: this device's (SQLite's
/// code), or the Mac's own hub's. A picture that couldn't be written for
/// lack of space says so in `FileReport::disk_full` instead.
pub fn is_disk_full(e: &SyncError) -> bool {
    match e {
        SyncError::Store(e) => e.sqlite_error_code() == Some(rusqlite::ErrorCode::DiskFull),
        SyncError::Transport(TransportError::Permanent(m)) => m == HUB_DISK_FULL,
        SyncError::Transport(TransportError::HubDiskFull(_)) => true,
        _ => false,
    }
}

#[derive(Debug, Default)]
pub struct SyncReport {
    pub pushed: usize,
    pub pulled: usize,
    pub events: Vec<Event>,
    /// The pictures' part of the round.
    pub files: crate::FileReport,
    /// Notes (uids) whose change the hub refused as too large: kept
    /// pending, to go once the note is shorter. Everything else went.
    pub too_big: Vec<String>,
    /// Chat changes (8a) the hub refused this round: kept pending; the
    /// notes went on.
    pub chats_refused: usize,
    /// AI-access changes (0a) the hub refused this round: kept pending;
    /// the notes went on.
    pub ai_access_refused: usize,
    /// The hub asked this device to start over (hub-went-back.md): it read
    /// the hub's log again from the start, and sent back what the hub lost.
    pub started_over: Option<crate::StartOver>,
    /// Notes whose state this device sent again in that start over.
    pub restated: usize,
}

/// What a push batch holds: each kind goes in batches of its own.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Lane {
    Notes,
    /// Chat changes (8a), to a hub that says `"chats": 1`.
    Chats,
    /// AI-access changes (0a), to a hub that says `"ai_access": 1`.
    AiAccess,
}

impl Lane {
    fn of(op: &Op) -> Lane {
        if op.is_chat() {
            Lane::Chats
        } else if op.is_ai_access() {
            Lane::AiAccess
        } else {
            Lane::Notes
        }
    }
}

/// Where a test makes `sync_once_with` stop as if the process died.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Crash {
    /// After the hub took a push, before it's marked pushed.
    AfterPush,
    /// After a pulled batch is applied, before the cursor moves.
    AfterApply,
    /// After a start over is written down, before the log is read again.
    AfterStartOver,
    /// After the log was read again in a start over, before what the hub
    /// lost is queued to go.
    AfterRestatePull,
}

/// Notes first, then pictures (with the default `FileOptions`). A
/// picture that can't move now doesn't fail the round: the notes are
/// synced, and `files.stopped` says why the pictures stopped.
pub fn sync_once(conn: &Connection, t: &dyn Transport) -> Result<SyncReport, SyncError> {
    let mut report = sync_once_with(conn, t, None)?;
    let files = crate::sync_files(conn, t, &crate::FileOptions::default())?;
    report.events.extend(files.ready.iter().map(|n| Event::AssetReady { name: n.clone() }));
    report.files = files;
    Ok(report)
}

/// The notes' part of a round only (the pictures: `sync_files`).
pub fn sync_notes(conn: &Connection, t: &dyn Transport) -> Result<SyncReport, SyncError> {
    sync_once_with(conn, t, None)
}

pub fn sync_once_with(conn: &Connection, t: &dyn Transport, crash: Option<Crash>) -> Result<SyncReport, SyncError> {
    rounds(conn, t, crash)
}

/// The database during a round, for a caller that shares it: each step
/// on it runs inside `run`, and the network calls between steps don't.
pub trait Locked {
    /// Run `f` on the database, holding the caller's lock.
    fn run<R>(&self, f: impl FnOnce(&Connection) -> Result<R, SyncError>) -> Result<R, SyncError>;

    /// `f` applies a pulled batch and saves the cursor; it returns what
    /// changed. A caller with the notes in memory reloads them here,
    /// still holding the lock, so no save of its own lands in between.
    fn run_apply(&self, f: impl FnOnce(&Connection) -> Result<Vec<Event>, SyncError>) -> Result<Vec<Event>, SyncError> {
        self.run(f)
    }

    /// How many pulled changes one `run_apply` takes: an answer is
    /// applied in chunks of this many, the lock let go between them, so
    /// an edit never waits for a whole answer. (A test can make it 1.)
    fn apply_chunk(&self) -> usize {
        APPLY_CHUNK
    }
}

/// Pulled changes applied under the caller's lock at once, at most.
pub const APPLY_CHUNK: usize = 50;

/// A connection no one else uses: nothing to lock.
impl Locked for Connection {
    fn run<R>(&self, f: impl FnOnce(&Connection) -> Result<R, SyncError>) -> Result<R, SyncError> {
        f(self)
    }
}

/// The notes' part of a round, the database held only between network
/// calls. One round at a time: the caller makes sure of it.
pub fn sync_notes_locked(db: &impl Locked, t: &dyn Transport) -> Result<SyncReport, SyncError> {
    rounds(db, t, None)
}

fn rounds(db: &impl Locked, t: &dyn Transport, crash: Option<Crash>) -> Result<SyncReport, SyncError> {
    let mut report = SyncReport::default();
    // A change of ours the hub said it stored that no pull has read back
    // yet (a round cut short): the pull goes first, so the hub's log is
    // checked against it before a push to it moves `acked` on to the
    // log's numbers as they are now (a restored log takes new changes at
    // numbers it lost; hub-went-back.md).
    // One that fails on our side (a batch refused as out of order, a full
    // disk) or that the hub refused still lets the push go (our changes
    // still reach the hub), but `acked` then stays as it is for the next
    // round to check; one that doesn't reach the hub ends the round.
    let mut checked = true;
    if db.run(|conn| Ok(cursor_in(conn).acked.is_some()))? {
        match pull(db, t, crash, &mut report, &crate::apply::Pushed::default()) {
            Ok(_) => {}
            Err(SyncError::Transport(TransportError::Permanent(_)) | SyncError::Store(_)) => checked = false,
            Err(e) => return Err(e),
        }
    }
    for _ in 0..MAX_ROUNDS {
        // Our renames the hub took this round: a later title pulled for
        // one of them dropped ours (`Event::TitleDropped`).
        let mut titles = crate::apply::Pushed::default();
        let stale = push(db, t, crash, &mut report, &mut titles, checked)?;
        // A start over just finished queues what the hub lost: pushed now.
        let queued = pull(db, t, crash, &mut report, &titles)?;
        if stale == 0 && !queued {
            break;
        }
    }
    Ok(report)
}

/// Push everything pending that may go now. Returns how many changes the
/// hub refused as stale.
///
/// Notes first; then chat changes (8a), then AI-access changes (0a), each
/// in batches of their own and only to a hub that reads them (asked only
/// when one is pending, the database not held). A chat or AI-access batch
/// the hub refuses stays pending; the notes went. `checked`: the hub's
/// log was checked against `acked` this round, so the hub's answer may
/// move it on.
fn push(
    db: &impl Locked,
    t: &dyn Transport,
    crash: Option<Crash>,
    report: &mut SyncReport,
    titles: &mut crate::apply::Pushed,
    checked: bool,
) -> Result<usize, SyncError> {
    // Starting over: nothing goes until the hub's log has been read again
    // and what it lost is known (`crate::restate`).
    if db.run(|conn| Ok(crate::restate::is_on(conn)))? {
        return Ok(0);
    }
    let mut stale = push_kind(db, t, crash, report, Lane::Notes, titles, checked)?;
    let pending = |like: &'static str| {
        db.run(move |conn| Ok(conn.query_row("SELECT 1 FROM pending_changes WHERE pushed = 0 AND kind LIKE ? LIMIT 1", [like], |_| Ok(())).optional()?.is_some()))
    };
    // A hub that can't say: these wait, the notes went.
    if pending("chat_%")? && t.reads_chats().unwrap_or(false) {
        stale += push_kind(db, t, crash, report, Lane::Chats, titles, checked)?;
    }
    if pending("ai_access")? && t.reads_ai_access().unwrap_or(false) {
        stale += push_kind(db, t, crash, report, Lane::AiAccess, titles, checked)?;
    }
    Ok(stale)
}

/// Push what's pending of one kind: the notes', the chats' or the AI
/// access changes'.
fn push_kind(
    db: &impl Locked,
    t: &dyn Transport,
    crash: Option<Crash>,
    report: &mut SyncReport,
    lane: Lane,
    titles: &mut crate::apply::Pushed,
    checked: bool,
) -> Result<usize, SyncError> {
    let mut refused: HashSet<String> = HashSet::new();
    let mut stale_total = 0;
    loop {
        // What goes, marked sent (an edit from now on is a change of its
        // own), with the payload as sent (its `base_rev` set now).
        let batch = db.run(|conn| {
            let batch = next_batch(conn, &refused, lane)?;
            learning_skills_store::in_tx(conn, || {
                for c in &batch {
                    conn.execute(
                        "UPDATE pending_changes SET sent = 1, payload = ? WHERE change_id = ?",
                        params![c.to_json(), c.id],
                    )?;
                }
                Ok(())
            })?;
            Ok(batch)
        })?;
        if batch.is_empty() {
            return Ok(stale_total);
        }
        let result = match t.push(&batch) {
            // A chat or AI-access batch refused: kept, unsent, for a later
            // round.
            Err(TransportError::Permanent(_) | TransportError::TooBig(_)) if lane != Lane::Notes => {
                db.run(|conn| {
                    Ok(learning_skills_store::in_tx(conn, || {
                        for c in &batch {
                            conn.execute("UPDATE pending_changes SET sent = 0 WHERE change_id = ?", params![c.id])?;
                        }
                        Ok(())
                    })?)
                })?;
                if lane == Lane::Chats {
                    report.chats_refused += batch.len();
                } else {
                    report.ai_access_refused += batch.len();
                }
                return Ok(stale_total);
            }
            // Too large: kept, unsent, to go once the note is shorter.
            // That note waits this round; the others go on.
            Err(TransportError::TooBig(_)) => {
                if let Some(uid) = db.run(|conn| Ok(refused_too_big(conn, &batch)?))? {
                    refused.insert(uid.clone());
                    if !report.too_big.contains(&uid) {
                        report.too_big.push(uid);
                    }
                }
                continue;
            }
            r => r?,
        };
        if crash == Some(Crash::AfterPush) {
            return Err(SyncError::Crashed);
        }
        db.run(|conn| {
            Ok(learning_skills_store::in_tx(conn, || {
                for c in &batch {
                    if result.stale.contains(&c.id) {
                        // A chat delete that missed a line: dropped, not
                        // pushed again, and the chat shown here again at
                        // once (another device added to it). The pull
                        // brings the line; deleting it again then sees
                        // every line.
                        if let Op::ChatDeleted { uid, .. } = &c.op {
                            conn.execute("DELETE FROM pending_changes WHERE change_id = ?", params![c.id])?;
                            conn.execute("UPDATE chats SET deleted = 0 WHERE uid = ?", params![uid])?;
                        }
                        continue;
                    }
                    accepted(conn, c)?;
                    conn.execute("UPDATE pending_changes SET pushed = 1 WHERE change_id = ?", params![c.id])?;
                }
                // The last of ours the hub stored: shown at the next pull
                // until the cursor passes it (hub-went-back.md).
                if let Some((seq, id)) = &result.acked
                    && checked
                    && acked_in(conn).is_none_or(|(at, _)| *seq > at)
                {
                    write_meta_in(conn, log::META_ACKED, &format!("{seq} {id}"))?;
                }
                Ok(())
            })?)
        })?;
        report.pushed += batch.len() - result.stale.len();
        stale_total += result.stale.len();
        for c in &batch {
            if result.stale.contains(&c.id) {
                refused.insert(c.uid.clone());
            } else if let Op::ChatRenamed { uid, .. } = &c.op {
                // The latest of ours by clock, as for note titles.
                let t = titles.chat_titles.entry(uid.clone()).or_insert_with(|| c.hlc.clone());
                if c.hlc > *t {
                    *t = c.hlc.clone();
                }
            } else if let Op::NoteRenamed { .. } | Op::NoteMoved { .. } = c.op {
                // The latest of ours by clock, whatever the batch order:
                // that's the title (or place) this note has here.
                let ours = if matches!(c.op, Op::NoteRenamed { .. }) { &mut titles.titles } else { &mut titles.places };
                let t = ours.entry(c.uid.clone()).or_insert_with(|| c.hlc.clone());
                if c.hlc > *t {
                    *t = c.hlc.clone();
                }
            }
        }
    }
}

/// The hub refused `batch` as too large: it stored none of it, so all of
/// it is unsent again. The biggest change is the one too large. Its
/// note's newest unsent body goes into it, and that note's later unsent
/// body changes go (each carries the whole body, so nothing is lost):
/// the change keeps its place, and the next edit goes into it too
/// (`coalesce_body`, which takes the newest unsent one). A creation is
/// treated the same way. Returns that note's uid.
fn refused_too_big(conn: &Connection, batch: &[Change]) -> rusqlite::Result<Option<String>> {
    let Some(big) = batch.iter().max_by_key(|c| c.to_json().len()) else { return Ok(None) };
    learning_skills_store::in_tx(conn, || {
        for c in batch {
            conn.execute("UPDATE pending_changes SET sent = 0 WHERE change_id = ?", params![c.id])?;
        }
        let rows: Vec<(String, String)> = conn
            .prepare(
                "SELECT change_id, payload FROM pending_changes
                 WHERE uid = ?1 AND pushed = 0 AND kind IN ('body', 'created')
                   AND rowid >= (SELECT rowid FROM pending_changes WHERE change_id = ?2)
                 ORDER BY rowid",
            )?
            .query_map(params![big.uid, big.id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?;
        let body_of = |payload: &str| match Change::from_json(payload)?.op {
            Op::NoteBodySet { body, .. } | Op::NoteCreated { body, .. } => Some(body),
            _ => None,
        };
        let (Some((first, payload)), Some(newest)) = (rows.first(), rows.last().and_then(|(_, p)| body_of(p))) else {
            return Ok(());
        };
        if let Some(mut c) = Change::from_json(payload) {
            if let Op::NoteBodySet { body, .. } | Op::NoteCreated { body, .. } = &mut c.op {
                *body = newest;
            }
            conn.execute("UPDATE pending_changes SET payload = ? WHERE change_id = ?", params![c.to_json(), first])?;
        }
        for (id, _) in &rows[1..] {
            conn.execute("DELETE FROM pending_changes WHERE change_id = ?", params![id])?;
        }
        Ok(())
    })?;
    Ok(Some(big.uid.clone()))
}

/// The next changes to push: oldest first, not yet pushed; of each note's
/// body changes only the first, made over the note's version now, and
/// nothing of that note after it; none of a note the hub just refused one
/// of.
/// `lane`: only the changes of that kind.
fn next_batch(conn: &Connection, refused: &HashSet<String>, lane: Lane) -> rusqlite::Result<Vec<Change>> {
    let rows: Vec<String> = conn
        .prepare("SELECT payload FROM pending_changes WHERE pushed = 0 ORDER BY rowid")?
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    let mut out = Vec::new();
    let mut bytes = 0;
    let mut body_seen: HashSet<String> = HashSet::new();
    // Notes with a change held back: their later changes wait too, so the
    // hub gets each note's changes in the order they were made.
    let mut held: HashSet<String> = HashSet::new();
    for p in rows {
        let Some(mut c) = Change::from_json(&p) else { continue };
        if Lane::of(&c.op) != lane || refused.contains(&c.uid) || held.contains(&c.uid) {
            continue;
        }
        // Changes the hub checks against the note's version (and the
        // creation that starts it): one at a time per note.
        let is_body = matches!(c.op, Op::NoteBodySet { .. } | Op::NoteCreated { .. } | Op::NoteDeleted { .. });
        if is_body && !body_seen.insert(c.uid.clone()) {
            held.insert(c.uid.clone());
            continue;
        }
        if let Op::NoteBodySet { .. } | Op::NoteDeleted { .. } = c.op {
            let rev = NoteSync::load(conn, &c.uid)?.map_or(0, |n| n.rev);
            c.set_base_rev(rev);
        }
        let len = c.to_json().len();
        if !out.is_empty() && (out.len() >= MAX_BATCH || bytes + len > MAX_BYTES) {
            break;
        }
        bytes += len;
        out.push(c);
    }
    Ok(out)
}

/// The hub took change `c` of ours: a taken body is now the agreed
/// version of its note here.
pub(crate) fn accepted(conn: &Connection, c: &Change) -> rusqlite::Result<()> {
    let Some(mut ns) = NoteSync::load(conn, &c.uid)? else { return Ok(()) };
    match &c.op {
        Op::NoteCreated { body, .. } if ns.rev == 0 => {
            ns.rev = 1;
            ns.base_body = body.clone();
        }
        Op::NoteBodySet { base_rev, body, .. } => {
            ns.rev = base_rev + 1;
            ns.base_body = body.clone();
        }
        _ => return Ok(()),
    }
    log::set_base_change(conn, c)?;
    ns.save(conn)
}

/// The hub's order is the contract: every change after the cursor, its
/// `seq` strictly rising, and the answer's cursor not before the last.
/// A batch that isn't is refused whole, before anything is applied: the
/// cursor stays and the next round pulls it again. (Applied out of
/// order, a delete before its note's creation leaves a device apart for
/// good.)
fn in_order(r: &crate::PullResult, cursor: Option<u64>) -> Result<(), SyncError> {
    let mut last = cursor.unwrap_or(0);
    for p in &r.changes {
        // Seqs start at 1, so a first change at 0 (none sent) is refused too.
        if p.seq <= last {
            return Err(SyncError::Transport(TransportError::Permanent(format!(
                "the hub sent its changes out of order (change {} after {last}); nothing was applied",
                p.seq
            ))));
        }
        last = p.seq;
    }
    if r.next_cursor < last {
        return Err(SyncError::Transport(TransportError::Permanent(format!(
            "the hub sent its changes out of order (its cursor {} before change {last}); nothing was applied",
            r.next_cursor
        ))));
    }
    Ok(())
}

/// The last of our changes the hub said it stored (`META_ACKED`).
fn acked_in(conn: &Connection) -> Option<(u64, String)> {
    let v = read_meta_in(conn, log::META_ACKED)?;
    let (seq, id) = v.split_once(' ')?;
    Some((seq.parse().ok()?, id.to_string()))
}

/// Where the pull starts, and what it shows the hub it read.
fn cursor_in(conn: &Connection) -> crate::Cursor {
    let after = read_meta_in(conn, log::META_CURSOR).and_then(|s| s.parse::<u64>().ok());
    let after_id = after.and(read_meta_in(conn, log::META_CURSOR_ID)).filter(|id| crate::valid_change_id(id));
    let acked = acked_in(conn).filter(|(seq, id)| after.is_none_or(|a| *seq > a) && crate::valid_change_id(id));
    let after_fp = after.and(read_meta_in(conn, log::META_CURSOR_FP)).filter(|fp| crate::valid_fp(fp));
    crate::Cursor { after, after_id, acked, after_fp }
}

/// Pull and apply until the hub has nothing more. `true`: a start over
/// finished, and what the hub lost is queued to go.
fn pull(db: &impl Locked, t: &dyn Transport, crash: Option<Crash>, report: &mut SyncReport, titles: &crate::apply::Pushed) -> Result<bool, SyncError> {
    loop {
        let (from, restating) = db.run(|conn| Ok((cursor_in(conn), crate::restate::is_on(conn))))?;
        let cursor = from.after;
        let r = t.pull_from(&from, PULL_LIMIT)?;
        if let Some(why) = r.start_over {
            // From the start, there's nothing to start over from: a hub
            // that says so anyway isn't one to follow round and round.
            if from.after.is_none() && from.acked.is_none() {
                return Err(SyncError::Transport(TransportError::Permanent("the hub asked to start over from its start".into())));
            }
            db.run(|conn| Ok(crate::restate::begin(conn)?))?;
            report.started_over = Some(why);
            if crash == Some(Crash::AfterStartOver) {
                return Err(SyncError::Crashed);
            }
            continue;
        }
        in_order(&r, cursor)?;
        // In chunks, each applied and its cursor saved before the next,
        // as if the hub had answered with that many: the lock is let go
        // between them. No network in between: the answer is all here.
        let chunks: Vec<&[crate::Pulled]> = if r.changes.is_empty() { vec![&[]] } else { r.changes.chunks(db.apply_chunk().max(1)).collect() };
        let last = chunks.len() - 1;
        for (i, chunk) in chunks.into_iter().enumerate() {
            // The last chunk takes the answer's cursor (past rows it
            // skipped, if any); the others stop at their own last change.
            let to = if i == last { r.next_cursor } else { chunk[chunk.len() - 1].seq };
            let events = db.run_apply(|conn| {
                let events =
                    if restating { crate::apply::apply_batch_restating(conn, chunk, titles)? } else { crate::apply_batch_with(conn, chunk, titles)? };
                if crash == Some(Crash::AfterApply) {
                    return Err(SyncError::Crashed);
                }
                let saved = read_meta_in(conn, log::META_CURSOR).and_then(|s| s.parse::<u64>().ok());
                if saved.is_none_or(|c| to > c) {
                    write_meta_in(conn, log::META_CURSOR, &to.to_string())?;
                    // The change read there, shown at the next pull.
                    if let Some(p) = chunk.iter().find(|p| p.seq == to) {
                        write_meta_in(conn, log::META_CURSOR_ID, &p.change.id)?;
                    }
                    // The log's fingerprint there, in the same transaction
                    // (restore-cursor-check.md); none from this hub: the
                    // old one would name another seq, so it goes.
                    match r.fps.get(&to).filter(|fp| crate::valid_fp(fp)) {
                        Some(fp) => write_meta_in(conn, log::META_CURSOR_FP, fp)?,
                        None => {
                            conn.execute("DELETE FROM meta WHERE key = ?", [log::META_CURSOR_FP])?;
                        }
                    }
                }
                Ok(events)
            })?;
            report.pulled += chunk.len();
            report.events.extend(events);
        }
        if let Some(what) = r.stopped {
            return Err(SyncError::UpdateNeeded(what));
        }
        if let Some(u) = r.unreadable {
            let title = db.run(|conn| Ok(log::NoteSync::load(conn, &u.uid)?.map(|n| n.title).filter(|t| !t.is_empty())))?;
            return Err(SyncError::UnreadableChange { title, device: u.device, body: u.body });
        }
        if !r.has_more || r.changes.is_empty() {
            if !restating {
                return Ok(false);
            }
            if crash == Some(Crash::AfterRestatePull) {
                return Err(SyncError::Crashed);
            }
            report.restated += db.run(|conn| Ok(crate::restate::finish(conn)?))?;
            return Ok(true);
        }
    }
}
