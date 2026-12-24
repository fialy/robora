//! Sync: a device's store and the hub's ordered log of changes.
//!
//! - `apply`: the rules for applying changes pulled from the hub.
//! - `merge`: the three-way block merge used when a note's body changed
//!   both here and elsewhere.
//! - `engine`: `sync_once`, one round over a `Transport`: push what's
//!   pending, pull what's new; then the pictures (`files`).
//! - `files`: pictures made here go up, pictures notes name come down,
//!   each checked against its SHA-256.
//!
//! Pure Rust over `learning_skills_store`; no I/O besides SQLite. The
//! transport is blocking: callers run a round on a background thread.

pub mod apply;
pub mod engine;
pub mod files;
pub mod merge;
mod restate;
pub use restate::paired_with;

pub use apply::{apply_batch, apply_batch_with, apply_remote};
pub use engine::{APPLY_CHUNK, Crash, HUB_DISK_FULL, Locked, SyncError, SyncReport, is_disk_full, sync_notes, sync_notes_locked, sync_once, sync_once_with};
pub use files::{FileOptions, FileReport, sync_files};
pub use learning_skills_store::change::{Change, Op};
pub use learning_skills_store::hlc;

use std::time::Duration;

/// What applying changes did, for the UI.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// Notes whose title, place or body changed here (by uid).
    NotesChanged(Vec<String>),
    /// The same block was edited here and on `device`: theirs was added
    /// as `block`, right below ours.
    Conflict { uid: String, block: i64, device: String },
    /// A deleted note came back because it was edited.
    Restored { uid: String },
    /// A picture a note names arrived and can be shown (its `src`).
    AssetReady { name: String },
    /// Note `uid`'s body came from `device` (its name): who to name if a
    /// block open here was edited there too.
    BodyFrom { uid: String, device: String },
    /// Study sessions or their visits came from another device.
    StudyChanged,
    /// Two titles for note `uid` clashed and `kept` won (the later
    /// clock, as always); `dropped` was the other, and `device` (its
    /// name) made the one that came in. Said only by the device that can
    /// tell: theirs came in earlier than ours, made here; or theirs came
    /// in later, just after the hub took ours in the same round.
    TitleDropped { uid: String, kept: String, dropped: String, device: String },
    /// A note here went from readable to locked from AI by a change from
    /// another device (a lock, or a move under a locked note): every saved
    /// chat was cut (`chat::cut_chats_in`), and the open one must be too.
    /// `by_move`: only moves closed them (a note, or its parent, put under
    /// a locked one; no note's own marks changed), for the app's words.
    ChatsCut { by_move: bool },
    /// Note `uid`'s merge with a body from `device` (its name) kept one
    /// side's formatting or place of `blocks` by clock (the later), with
    /// no "also edited" twin: what lost isn't in the note any more, so it
    /// is said (losses-said.md part 1). `ours_lost`: this device's was
    /// the earlier. Only the device that merges can tell; once per note,
    /// device and side in a batch. Drawing only: the body is as merged.
    MergeLost { uid: String, blocks: Vec<(i64, merge::Lost)>, ours_lost: bool, device: String },
    /// Note `uid` was moved here and on `device` (its name) to other
    /// places, and the later move won by clock: it's now under
    /// `kept_parent` (`None`: at the top), and the place under
    /// `dropped_parent` lost. `ours_lost`: this device's move was the
    /// earlier. Said only when it's sure to be a clash, by
    /// `TitleDropped`'s rule (losses-said.md part 2); once per note in a
    /// batch. Drawing only: the note is placed as the replay places it.
    PlaceDropped { uid: String, kept_parent: Option<String>, dropped_parent: Option<String>, ours_lost: bool, device: String },
    /// A chat's name that lost to another by clock (`kept` is the one
    /// it has now), by `TitleDropped`'s rule (losses-said.md part 4).
    /// Drawing only: never fed to the AI or a chat's path line.
    ChatTitleDropped { chat: String, kept: String, dropped: String, device: String },
    /// Notes here that read Locked or Hands Off before a batch from
    /// another device and a lower level after it (lock-left-by-move.md):
    /// each uid with its level then and now. `moved`: those of them a
    /// move opened, for the app's notice: not one whose own lock, or a
    /// lock above it, changed (an unlock made elsewhere); another note's
    /// mark doesn't count. Once per batch, judged over all of it.
    NotesOpened { notes: Vec<learning_skills_store::ai_marks::Opened>, moved: Vec<String> },
}

/// A change as the hub hands it out: with its place in the log.
#[derive(Clone, Debug, PartialEq)]
pub struct Pulled {
    pub seq: u64,
    pub change: Change,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PullResult {
    pub changes: Vec<Pulled>,
    pub next_cursor: u64,
    pub has_more: bool,
    /// The log goes on with a change this build can't read (its type, or
    /// `v<n>`): `changes` stops before it, and `next_cursor` doesn't pass
    /// it. Sync stops there until the app is updated.
    pub stopped: Option<String>,
    /// The log goes on with a change this build reads but can't apply
    /// safely (`apply::unreadable`): its clock isn't in the fixed form,
    /// or its note body won't read. `changes` stops before it, and
    /// `next_cursor` doesn't pass it (unreadable-body-never-empties.md).
    pub unreadable: Option<Unreadable>,
    /// The hub's log isn't the one the device's cursor was counted in
    /// (hub-went-back.md): it read nothing, and the device starts over.
    pub start_over: Option<StartOver>,
    /// The hub's log fingerprint at each seq of this answer (`changes`,
    /// and `next_cursor` past rows it skipped), as far as the hub has one
    /// (restore-cursor-check.md): the device keeps the one at its cursor.
    /// Empty from a hub from before the fingerprint.
    pub fps: std::collections::BTreeMap<u64, String>,
}

/// A pulled change the pull stopped before (`PullResult::unreadable`).
#[derive(Clone, Debug, PartialEq)]
pub struct Unreadable {
    /// The note (or chat) it's for.
    pub uid: String,
    /// The device that made it, by its name (its id if it has none).
    pub device: String,
    /// Its note body won't read; otherwise its clock isn't in the form.
    pub body: bool,
}

/// Why a hub asks a device to read its log again from the start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartOver {
    /// The log went back (restored from a backup), or was set up again.
    WentBack,
    /// What the device read has been pruned (tombstone-pruning.md).
    BehindFloor,
}

impl StartOver {
    pub fn as_str(self) -> &'static str {
        match self {
            StartOver::WentBack => "went_back",
            StartOver::BehindFloor => "behind_floor",
        }
    }

    /// From the wire: a reason this build doesn't know is still one to
    /// start over for (that is always safe).
    pub fn from_wire(s: &str) -> StartOver {
        if s == "behind_floor" { StartOver::BehindFloor } else { StartOver::WentBack }
    }
}

/// Where a device's pull starts, and what it shows the hub it read
/// (hub-went-back.md).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Cursor {
    /// The seq it read up to (`None`: from the start).
    pub after: Option<u64>,
    /// The id of the change it read at `after`.
    pub after_id: Option<String>,
    /// The last of its own changes the hub said it stored, when that's
    /// past `after` (pushed, not pulled back yet): its seq and id.
    pub acked: Option<(u64, String)>,
    /// The hub's log fingerprint at `after` (`valid_fp`), if the hub gave
    /// one: the hub checks it beside `after_id`.
    pub after_fp: Option<String>,
}

impl Cursor {
    /// From `after`, having read change `id` there.
    pub fn at(after: u64, id: &str) -> Cursor {
        Cursor { after: Some(after), after_id: Some(id.to_string()), ..Cursor::default() }
    }
}

/// A change id as a cursor names it on the wire: 1 to 64 letters, digits,
/// `-` or `_` (the ids are UUIDs).
pub fn valid_change_id(id: &str) -> bool {
    (1..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// A log fingerprint as the wire carries it: 64 lowercase hex digits
/// (SHA-256; `learning_skills_hub::fingerprint`).
pub fn valid_fp(fp: &str) -> bool {
    fp.len() == 64 && fp.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

impl PullResult {
    /// From the hub's log rows (`seq`, payload) after `after`: the changes
    /// up to the first one this build can't read, an unknown type or one
    /// it can't parse (a newer hub may store a field this build doesn't
    /// know). Nothing is skipped: the pull stops before it. `more`: the hub
    /// has rows after these.
    pub fn from_rows(rows: impl IntoIterator<Item = (u64, String)>, after: u64, more: bool) -> PullResult {
        PullResult::from_rows_reading(rows, after, more, learning_skills_store::change::KNOWN_TYPES)
    }

    /// As `from_rows`, for a build that reads only the types in `known`
    /// (tests: an older build).
    pub fn from_rows_reading(rows: impl IntoIterator<Item = (u64, String)>, after: u64, more: bool, known: &[&str]) -> PullResult {
        use learning_skills_store::change::Parsed;
        let mut r = PullResult { next_cursor: after, has_more: more, ..PullResult::default() };
        for (seq, payload) in rows {
            match Change::parse_reading(&payload, known) {
                Parsed::Known(change) if apply::unreadable(&change) => {
                    let device = if change.device_name.is_empty() { change.device.clone() } else { change.device_name.clone() };
                    let body = learning_skills_store::hlc::is_fixed(&change.hlc);
                    r.unreadable = Some(Unreadable { uid: change.uid.clone(), device, body });
                    r.has_more = false;
                    break;
                }
                Parsed::Known(change) => r.changes.push(Pulled { seq, change: *change }),
                Parsed::Unknown(what) => {
                    r.stopped = Some(what);
                    r.has_more = false;
                    break;
                }
                Parsed::Bad => {
                    r.stopped = Some("unreadable change".into());
                    r.has_more = false;
                    break;
                }
            }
            r.next_cursor = seq;
        }
        r
    }
}

/// What the hub did with a push: it stored every change but the ones it
/// refused as stale (body changes made over a version it has moved past).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PushResult {
    /// Ids of the changes refused.
    pub stale: Vec<String>,
    /// The last row the hub stored of this push (its seq and change id),
    /// so the device can show it later (`Cursor::acked`). `None` from a
    /// hub that doesn't say.
    pub acked: Option<(u64, String)>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TransportError {
    Offline,
    RetryLater(Option<Duration>),
    Unauthorized,
    Permanent(String),
    UpgradeRequired,
    /// The hub refused the request as too large (HTTP 413); its message.
    /// Nothing of it was stored.
    TooBig(String),
    /// Protocol 2's refusals (design §3.2.6). Like the others, nothing is
    /// marked pushed and the cursor stays: the changes go once it ends.
    /// The account is full (HTTP 402 `over_plan`); the server's message.
    OverPlan(String),
    /// The library moved to another hub or server (HTTP 409 `moved`);
    /// where to.
    Moved(String),
    /// This device was signed out of its account (HTTP 401 `signed_out`):
    /// sign in again. Pending changes are kept for then.
    SignedOut,
    /// The hub's disk is full (the Mac's 500 "storage" with
    /// `HUB_DISK_FULL`, hub-disk-full.md). Like `RetryLater`, the round
    /// stops with nothing marked pushed; unlike it, it says why.
    HubDiskFull(Option<Duration>),
}

impl std::fmt::Display for TransportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TransportError::Offline => write!(f, "the hub can't be reached"),
            TransportError::RetryLater(d) => write!(f, "the hub is busy; retry later ({d:?})"),
            TransportError::Unauthorized => write!(f, "not paired (or the pairing was removed)"),
            TransportError::Permanent(m) => write!(f, "{m}"),
            TransportError::UpgradeRequired => write!(f, "the hub speaks a newer protocol; update the app"),
            TransportError::TooBig(m) => write!(f, "too large for the hub ({m})"),
            TransportError::OverPlan(m) => write!(f, "the account is full ({m})"),
            TransportError::Moved(to) => write!(f, "the library moved to {to}"),
            TransportError::HubDiskFull(_) => write!(f, "{}", engine::HUB_DISK_FULL),
            TransportError::SignedOut => write!(f, "signed out: this device was removed from the account; sign in again"),
        }
    }
}

/// A picture as the hub handed it out, with the SHA-256 it says the
/// bytes have (checked before anything is written).
#[derive(Clone, Debug, PartialEq)]
pub struct Fetched {
    pub bytes: Vec<u8>,
    pub sha256: String,
}

/// The way to a hub. Blocking.
pub trait Transport {
    fn push(&self, changes: &[Change]) -> Result<PushResult, TransportError>;
    fn pull(&self, after: Option<u64>, limit: usize) -> Result<PullResult, TransportError>;

    /// As `pull`, from `from`: the device says what it read (and which of
    /// its own changes the hub said it stored), so the hub can tell it its
    /// log went back (`PullResult::start_over`). A hub that doesn't check
    /// (or a transport that can't say it) pulls as before.
    fn pull_from(&self, from: &Cursor, limit: usize) -> Result<PullResult, TransportError> {
        self.pull(from.after, limit)
    }

    /// Whether the hub reads chat changes (8a: its `hello` says
    /// `"chats": 1`). Chat changes go only to one that does.
    fn reads_chats(&self) -> Result<bool, TransportError> {
        Ok(false)
    }

    /// Whether the hub reads AI-access changes (0a: its `hello` says
    /// `"ai_access": 1`). They go only to one that does.
    fn reads_ai_access(&self) -> Result<bool, TransportError> {
        Ok(false)
    }

    /// Upload the file at `path` as `name`, read as it goes (a recording
    /// may be 200 MiB). By default read whole and sent by `put_asset`.
    fn put_file(&self, name: &str, path: &std::path::Path, sha256: &str) -> Result<(), TransportError> {
        let bytes = std::fs::read(path).map_err(|e| TransportError::Permanent(e.to_string()))?;
        self.put_asset(name, &bytes, sha256)
    }

    /// Download `name` into `out` as it comes, at most `max` bytes (more
    /// is refused): the hash the hub says it has. `None`: the hub hasn't it
    /// yet. A write to `out` that fails ends it with an error (the caller's
    /// writer knows which). By default fetched whole by `get_asset`.
    fn get_into(&self, name: &str, out: &mut dyn std::io::Write, max: u64) -> Result<Option<String>, TransportError> {
        let Some(f) = self.get_asset(name, None)? else { return Ok(None) };
        if f.bytes.len() as u64 > max {
            return Err(TransportError::TooBig(format!("at most {max} bytes")));
        }
        out.write_all(&f.bytes).map_err(|e| TransportError::Permanent(e.to_string()))?;
        Ok(Some(f.sha256))
    }

    /// Whether the hub takes recordings (its `hello` says
    /// `"recordings": 1`; owner, 2026-12-22). Recordings go to and come
    /// from only one that does (`FileOptions::recordings`).
    fn takes_recordings(&self) -> Result<bool, TransportError> {
        Ok(false)
    }

    /// Whether the hub takes File blocks' files (its `hello` says
    /// `"files": 1`; file-sync.md). They go to and come from only one that
    /// does (`FileOptions::files`).
    fn takes_files(&self) -> Result<bool, TransportError> {
        Ok(false)
    }

    /// Upload picture `name`; the hub checks `sha256`. The same picture
    /// again is fine; another under the same name is refused.
    fn put_asset(&self, _name: &str, _bytes: &[u8], _sha256: &str) -> Result<(), TransportError> {
        Err(TransportError::Permanent("this hub takes no pictures".into()))
    }

    /// Picture `name` (`png_width`: as a PNG at most that wide, an SVG
    /// drawn). `None`: the hub hasn't got it (yet).
    fn get_asset(&self, _name: &str, _png_width: Option<u32>) -> Result<Option<Fetched>, TransportError> {
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn renamed(id: &str) -> String {
        Change::new(id.into(), "d".into(), "Mac".into(), "0000000000000001.000000.d".into(), "lib".into(), Op::NoteRenamed { uid: "u".into(), title: "t".into() }).to_json()
    }

    /// A known type this build can't read (a field a newer build added,
    /// say) is no more droppable than an unknown one: the pull stops before
    /// it.
    #[test]
    fn an_unreadable_change_stops_the_pull_before_it() {
        let bad = r#"{"v":1,"id":"b","device":"d","uid":"u","hlc":"1.0.d","library_id":"lib","enc":"none","op":{"type":"NoteRenamed","uid":"u"}}"#;
        let r = PullResult::from_rows([(4, renamed("a")), (5, bad.to_string()), (6, renamed("c"))], 3, true);
        assert_eq!(r.changes.iter().map(|p| p.seq).collect::<Vec<_>>(), [4]);
        assert_eq!((r.next_cursor, r.has_more, r.stopped.as_deref()), (4, false, Some("unreadable change")));
        // Nothing before it: the cursor stays where it was.
        let r = PullResult::from_rows([(5, bad.to_string())], 3, false);
        assert_eq!((r.changes.len(), r.next_cursor), (0, 3));
        assert!(r.stopped.is_some());
    }

    /// An older build (before 8a) pulling a chat op between note changes:
    /// it takes the notes before it, stops there without moving its cursor
    /// past it, and once updated pulls it and what follows: nothing lost.
    #[test]
    fn an_older_build_stops_at_a_chat_op_and_loses_nothing_once_updated() {
        const BEFORE_CHATS: &[&str] = &["NoteCreated", "NoteMoved", "NoteRenamed", "NoteBodySet", "NoteDeleted", "SessionStarted", "SessionUpdated", "ItemVisited"];
        let chat = Change::new("c".into(), "d".into(), "Mac".into(), "0000000000000001.000000.d".into(), "lib".into(), Op::ChatCreated { uid: "chat".into(), created: 1 }).to_json();
        let rows = || vec![(4, renamed("a")), (5, chat.clone()), (6, renamed("b"))];
        let old = PullResult::from_rows_reading(rows(), 3, true, BEFORE_CHATS);
        assert_eq!(old.changes.iter().map(|p| p.seq).collect::<Vec<_>>(), [4], "the note before it");
        assert_eq!((old.next_cursor, old.has_more, old.stopped.as_deref()), (4, false, Some("ChatCreated")));
        // Updated: from where it stopped.
        let new = PullResult::from_rows(rows().into_iter().filter(|r| r.0 > old.next_cursor), old.next_cursor, false);
        assert_eq!(new.changes.iter().map(|p| p.seq).collect::<Vec<_>>(), [5, 6]);
        assert_eq!((new.next_cursor, new.stopped), (6, None));
    }

    fn chat_change(id: &str, hlc: &str, op: Op) -> Change {
        Change::new(id.into(), "other".into(), "Mac".into(), hlc.into(), "lib".into(), op)
    }

    fn chat_texts(conn: &rusqlite::Connection) -> Vec<String> {
        let id: i64 = conn.query_row("SELECT id FROM chats WHERE uid = 'chat'", [], |r| r.get(0)).unwrap();
        learning_skills_store::chat::load_chat_in(conn, id).unwrap().into_iter().map(|l| l.text).collect()
    }

    /// Pulled chat ops (8a): a line before its chat waits, parked, and
    /// applies when the chat comes; the same batch again has no further
    /// effect; a rename applies (the later one wins).
    #[test]
    fn pulled_chats_apply_once_and_a_line_waits_for_its_chat() {
        let conn = learning_skills_store::open_in_memory().unwrap();
        learning_skills_store::log::enable_sync(&conn, None).unwrap();
        let t = |ms: u64| learning_skills_store::hlc::Hlc { wall_ms: ms, counter: 0, device: "other".into() }.to_string();
        let line = chat_change("l", &t(20), Op::ChatLineAdded { uid: "l1".into(), chat_uid: "chat".into(), kind: "user".into(), text: "SYNC TEST hi".into(), ts: 20, provider: "claude".into(), part: 1, parts: 1 });
        let created = chat_change("c", &t(10), Op::ChatCreated { uid: "chat".into(), created: 10 });
        let renamed = chat_change("r", &t(30), Op::ChatRenamed { uid: "chat".into(), title: "SYNC TEST x".into() });
        crate::apply_batch(&conn, &[Pulled { seq: 1, change: line.clone() }]).unwrap();
        let parked = |c: &rusqlite::Connection| c.query_row("SELECT count(*) FROM parked WHERE reason = 'chat'", [], |r| r.get::<_, i64>(0)).unwrap();
        assert_eq!(parked(&conn), 1, "the line waits for its chat");
        let batch = [Pulled { seq: 2, change: created }, Pulled { seq: 3, change: renamed.clone() }];
        crate::apply_batch(&conn, &batch).unwrap();
        assert_eq!(chat_texts(&conn), ["SYNC TEST hi"], "applied once its chat came");
        let title = |c: &rusqlite::Connection| c.query_row("SELECT title FROM chats WHERE uid = 'chat'", [], |r| r.get::<_, String>(0)).unwrap();
        assert_eq!(title(&conn), "SYNC TEST x", "the rename applied");
        assert_eq!(parked(&conn), 0);
        crate::apply_batch(&conn, &[Pulled { seq: 1, change: line }]).unwrap();
        crate::apply_batch(&conn, &batch).unwrap();
        assert_eq!(chat_texts(&conn), ["SYNC TEST hi"], "again: no further effect");
        assert_eq!(title(&conn), "SYNC TEST x");
        assert_eq!(parked(&conn), 0);
    }

    /// A library with no chats yet (a phone's, Neovim's), on disk: the
    /// first pulled chat op migrates it, after a backup; with no backup
    /// (a read-only folder) nothing is migrated and the op waits, parked.
    #[test]
    fn the_first_pulled_chat_op_migrates_after_a_backup() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("lsk-chat-prepare-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let backups = |d: &std::path::Path| std::fs::read_dir(d).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().contains(".pre-chat-sync-")).count();
        let created = chat_change("c", "0000000000000010.000000.other", Op::ChatCreated { uid: "chat".into(), created: 10 });
        // No backup possible: nothing migrated, the op kept.
        let ro = dir.join("ro");
        std::fs::create_dir_all(&ro).unwrap();
        let conn = learning_skills_store::open_at(&ro.join("library.db")).unwrap();
        learning_skills_store::log::enable_sync(&conn, None).unwrap();
        std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o555)).unwrap();
        crate::apply_batch(&conn, &[Pulled { seq: 1, change: created.clone() }]).unwrap();
        std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(!learning_skills_store::chat::chats_synced(&conn), "no backup, no migration");
        assert_eq!(conn.query_row("SELECT count(*) FROM parked WHERE reason = 'chat'", [], |r| r.get::<_, i64>(0)).unwrap(), 1, "kept");
        assert_eq!(backups(&ro), 0);
        // Writable: backed up, migrated, applied.
        let rw = dir.join("rw");
        std::fs::create_dir_all(&rw).unwrap();
        let conn = learning_skills_store::open_at(&rw.join("library.db")).unwrap();
        learning_skills_store::log::enable_sync(&conn, None).unwrap();
        crate::apply_batch(&conn, &[Pulled { seq: 1, change: created }]).unwrap();
        assert_eq!(backups(&rw), 1, "a pre-chat-sync backup first");
        assert!(learning_skills_store::chat::chats_synced(&conn));
        assert_eq!(conn.query_row("SELECT count(*) FROM chats WHERE uid = 'chat'", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
