//! AI locks on every device (0a, `docs/design/ai-locks-sync.md` §2): an
//! add-wins set of marks per note. Setting a level covers every mark seen
//! on the note and adds one at the new level; a note's level is the
//! highest mark not yet covered. So an unlock removes only the locks it
//! saw, and a lock made at the same time elsewhere survives on every
//! device, in any order. A cover that arrives before its mark is kept:
//! the mark lands covered. Applying twice changes nothing.

use crate::change::{Change, Op};
use crate::log;
use std::collections::HashMap;
use rusqlite::{Connection, params};

/// How much an AI may see of a note.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum AiLevel {
    None,
    HandsOff,
    Locked,
}

impl AiLevel {
    pub fn key(self) -> &'static str {
        match self {
            AiLevel::None => "none",
            AiLevel::HandsOff => "hands_off",
            AiLevel::Locked => "locked",
        }
    }

    pub fn from_key(s: &str) -> Option<AiLevel> {
        [AiLevel::None, AiLevel::HandsOff, AiLevel::Locked].into_iter().find(|l| l.key() == s)
    }

    fn rank(self) -> i64 {
        self as i64
    }
}

/// Covers in one op, at most (the hub refuses more).
pub const AI_COVERS_MAX: usize = 1000;
/// A mark's uid, at most (bytes).
pub const AI_MARK_MAX: usize = 64;

/// The marks (the stored-format change 0a's yes covers). A row with no
/// `level` is a cover that came before its mark.
pub fn schema(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS ai_marks (
           mark_uid   TEXT PRIMARY KEY,
           note_uid   TEXT NOT NULL,
           level      INTEGER,
           hlc        TEXT NOT NULL DEFAULT '',
           covered_by TEXT
         );
         CREATE INDEX IF NOT EXISTS idx_ai_marks_note ON ai_marks(note_uid);",
    )
}

/// Note `note_uid`'s level here. An unreadable table is an error, never
/// "nothing locked".
pub fn ai_level_in(conn: &Connection, note_uid: &str) -> rusqlite::Result<AiLevel> {
    Ok(levels_in(conn)?.of(note_uid))
}

/// The level note `note_uid`'s own marks give, whatever is above it:
/// for a writer deciding whether to add a mark, never for a reader. A
/// rank this build doesn't know (a newer version's) reads Locked, never
/// open, and never hides a lock beside it (`newer_mark_in`).
pub fn own_level_in(conn: &Connection, note_uid: &str) -> rusqlite::Result<AiLevel> {
    if newer_mark_in(conn, note_uid)? {
        return Ok(AiLevel::Locked);
    }
    let rank: Option<i64> = conn.query_row(
        "SELECT max(level) FROM ai_marks WHERE note_uid = ? AND level IS NOT NULL AND covered_by IS NULL",
        [note_uid],
        |r| r.get(0),
    )?;
    Ok(match rank {
        Some(2) => AiLevel::Locked,
        Some(1) => AiLevel::HandsOff,
        _ => AiLevel::None,
    })
}

/// Note `note_uid` has a mark seen here with a rank other than 0, 1 or 2:
/// one a newer version wrote. It reads Locked (`own_level_in`), and the
/// menus say so rather than offer to unlock what this build can't read.
pub fn newer_mark_in(conn: &Connection, note_uid: &str) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM ai_marks WHERE note_uid = ? AND level IS NOT NULL AND covered_by IS NULL AND level NOT IN (0, 1, 2))",
        [note_uid],
        |r| r.get(0),
    )
}

/// Set note `note_uid`'s level here (the user's own call): covers what's
/// seen, adds a mark, and logs the change, in one transaction. Returns it.
pub fn set_ai_level_in(conn: &Connection, note_uid: &str, level: AiLevel) -> rusqlite::Result<Change> {
    let mut out = None;
    crate::in_tx(conn, || {
        let covers: Vec<String> = conn
            .prepare("SELECT mark_uid FROM ai_marks WHERE note_uid = ? AND level IS NOT NULL AND covered_by IS NULL ORDER BY mark_uid")?
            .query_map([note_uid], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        let mark = log::new_uid();
        let c = log::emit(conn, Op::NoteAiAccessSet { uid: note_uid.into(), mark: mark.clone(), level: level.key().into(), covers: covers.clone() })?;
        apply_ai_access_in(conn, note_uid, &mark, level, &covers, &c.hlc)?;
        out = Some(c);
        Ok(())
    })?;
    Ok(out.expect("set in the transaction"))
}

/// A mark and its covers, from here or pulled. Applying twice, or in any
/// order, changes nothing more. A cover counts only for a mark of the
/// same note: one that came first under another note is dropped when the
/// mark lands.
pub fn apply_ai_access_in(conn: &Connection, note_uid: &str, mark: &str, level: AiLevel, covers: &[String], hlc: &str) -> rusqlite::Result<()> {
    crate::in_tx(conn, || {
        conn.execute(
            "INSERT INTO ai_marks(mark_uid, note_uid, level, hlc) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(mark_uid) DO UPDATE SET level = excluded.level, hlc = excluded.hlc, note_uid = excluded.note_uid,
               covered_by = CASE WHEN ai_marks.note_uid = excluded.note_uid THEN ai_marks.covered_by END
             WHERE ai_marks.level IS NULL",
            params![mark, note_uid, level.rank(), hlc],
        )?;
        for m in covers {
            conn.execute(
                "INSERT INTO ai_marks(mark_uid, note_uid, covered_by) VALUES (?1, ?2, ?3)
                 ON CONFLICT(mark_uid) DO UPDATE SET covered_by = excluded.covered_by
             WHERE ai_marks.covered_by IS NULL AND ai_marks.note_uid = excluded.note_uid",
                params![m, note_uid, mark],
            )?;
        }
        Ok(())
    })
}

/// The level an unlock of note `note_uid` puts back: what it was before
/// its lock (unlock-restores-hands-off.md). Hands Off if one of its own
/// uncovered marks is, or if one of its uncovered locks covers a Hands
/// Off, through earlier locks; open otherwise, and for a note locked only
/// from above. Reads the marks only.
pub fn restored_level_in(conn: &Connection, note_uid: &str) -> rusqlite::Result<AiLevel> {
    // The note's marks covered by `by`, or its live ones for None.
    let marks = |by: Option<&str>| -> rusqlite::Result<Vec<(String, i64)>> {
        conn.prepare("SELECT mark_uid, level FROM ai_marks WHERE note_uid = ?1 AND covered_by IS ?2 AND level IS NOT NULL")?
            .query_map(params![note_uid, by], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect()
    };
    // Its own live marks: a Hands Off among them stands beside the lock.
    let mut at = marks(None)?;
    let mut seen = std::collections::HashSet::new();
    while !at.is_empty() {
        let mut next = Vec::new();
        for (m, rank) in at {
            if rank == AiLevel::HandsOff.rank() {
                return Ok(AiLevel::HandsOff);
            }
            // Only through a lock: what a "Let AI Edit" covered was over
            // before the lock.
            if rank == AiLevel::Locked.rank() && seen.insert(m.clone()) {
                next.extend(marks(Some(&m))?);
            }
        }
        at = next;
    }
    Ok(AiLevel::None)
}

/// After a start over (hub-went-back.md): what this device holds of the
/// marks, its own or pulled, that the hub's log read again didn't show
/// goes to the hub again, so a lock the restored hub lost still reaches a
/// device that never had it (otherwise the AI there reads a locked note),
/// and a cover it lost still lets an unlock there put a Hands Off back.
/// A mark the log didn't show (`restate_marks`) goes whole: its note, its
/// level, its own clock and every mark it covers. One it showed goes
/// again only with the covers the log didn't show it making
/// (`restate_covers`, by the covered mark and this one), if any.
/// Covers go in ops of at most `AI_COVERS_MAX`. Marked restated, as the
/// notes sent again are. Applying them again, from any number of devices,
/// changes nothing (`apply_ai_access_in` sets only a level or a cover not
/// set yet), and a repeat of the start over makes nothing new. A hub that
/// doesn't read AI-access changes gets none of them; they wait, as any do.
/// Returns how many marks went, and how many were left out (ones the hub
/// would refuse, which never could have gone).
pub fn restate_in(conn: &Connection) -> rusqlite::Result<(usize, usize)> {
    let marks: Vec<(String, String, i64, String, bool)> = conn
        .prepare(
            "SELECT mark_uid, note_uid, level, hlc, mark_uid IN (SELECT mark_uid FROM restate_marks) FROM ai_marks
             WHERE level IS NOT NULL ORDER BY hlc, mark_uid",
        )?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?
        .collect::<Result<_, _>>()?;
    let (mut sent, mut skipped) = (0, 0);
    for (mark, note, rank, hlc, seen) in &marks {
        let level = match rank {
            2 => AiLevel::Locked,
            1 => AiLevel::HandsOff,
            _ => AiLevel::None,
        };
        // Seen: only the covers the log didn't show.
        let covers: Vec<String> = conn
            .prepare(
                "SELECT mark_uid FROM ai_marks WHERE covered_by = ?1 AND note_uid = ?2
                   AND (NOT ?3 OR NOT EXISTS (SELECT 1 FROM restate_covers rc WHERE rc.mark_uid = ai_marks.mark_uid AND rc.covered_by = ?1))
                 ORDER BY mark_uid",
            )?
            .query_map(params![mark, note, seen], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        if *seen && covers.is_empty() {
            continue;
        }
        let parts: Vec<&[String]> = if covers.is_empty() { vec![&[]] } else { covers.chunks(AI_COVERS_MAX).collect() };
        let mut left_out = false;
        for part in parts {
            let op = Op::NoteAiAccessSet { uid: note.clone(), mark: mark.clone(), level: level.key().into(), covers: part.to_vec() };
            // One the hub would refuse (it never could have gone) is left
            // here as it is: an error would undo the whole start over,
            // round after round, and nothing would go again.
            if op.check().is_err() {
                left_out = true;
                continue;
            }
            let c = Change::new(log::new_uid(), log::device_id(conn), log::device_name(conn), hlc.clone(), log::library_id(conn), op);
            conn.execute(
                "INSERT INTO pending_changes(change_id, hlc, payload, created_at, uid, kind) VALUES (?, ?, ?, ?, ?, ?)",
                params![c.id, c.hlc, c.to_json(), crate::now(), c.op.uid(), c.op.kind()],
            )?;
            conn.execute("INSERT OR IGNORE INTO restated(change_id) VALUES (?)", [&c.id])?;
        }
        if left_out {
            skipped += 1;
        } else {
            sent += 1;
        }
    }
    Ok((sent, skipped))
}

/// The notes whose level here is `level`.
pub fn notes_at_in(conn: &Connection, level: AiLevel) -> rusqlite::Result<Vec<String>> {
    let l = levels_in(conn)?;
    let mut out: Vec<String> = l.own.iter().filter(|(u, own)| !l.parent.contains_key(*u) && **own == level).map(|(u, _)| u.clone()).collect();
    out.extend(l.parent.keys().filter(|u| l.of(u) == level).cloned());
    out.sort();
    Ok(out)
}

/// Every note's level as it's read (lock-holds-below.md, his "yes" and
/// "then yes", 2026-12-23): a lock or Hands Off holds everything under
/// it. Walking up from the note, the note included: any own Locked reads
/// Locked, whatever is below or on the note; else any own Hands Off reads
/// Hands Off, an own unlock (level 0) on the note or between included;
/// else the note's own level, or open. A cover's placeholder (no level,
/// made when a cover arrives before its mark) isn't a mark. A missing
/// parent or a loop reads as locked. Nothing is written to apply it: a
/// note's own Hands Off or unlock stays, and applies again when the mark
/// above goes.
pub struct Levels {
    /// Every note with marks of its own: their level.
    own: HashMap<String, AiLevel>,
    /// Every note here: its parent's uid (`Some("")`: a parent that's
    /// missing).
    parent: HashMap<String, Option<String>>,
}

impl Levels {
    /// The level the note's own marks give, if it has any.
    pub fn own(&self, uid: &str) -> Option<AiLevel> {
        self.own.get(uid).copied()
    }

    pub fn of(&self, uid: &str) -> AiLevel {
        let mut seen = std::collections::HashSet::new();
        let mut at = uid;
        let mut hands_off = false;
        loop {
            match self.own.get(at) {
                Some(AiLevel::Locked) => return AiLevel::Locked,
                Some(AiLevel::HandsOff) => hands_off = true,
                _ => {}
            }
            match self.parent.get(at) {
                None | Some(None) => break,
                Some(Some(p)) if p.is_empty() || !seen.insert(at.to_string()) => return AiLevel::Locked,
                Some(Some(p)) => at = p,
            }
        }
        if hands_off { AiLevel::HandsOff } else { AiLevel::None }
    }

    /// The rule before lock-holds-below.md: a note's own marks stop the
    /// walk, and only a lock carries down. For the first launch's check
    /// of what newly reads Locked; goes with the next schema clean-up.
    pub(crate) fn of_before(&self, uid: &str) -> AiLevel {
        let mut seen = std::collections::HashSet::new();
        let mut at = uid;
        loop {
            if let Some(&own) = self.own.get(at) {
                return if at == uid || own == AiLevel::Locked { own } else { AiLevel::None };
            }
            match self.parent.get(at) {
                None | Some(None) => return AiLevel::None,
                Some(Some(p)) if p.is_empty() || !seen.insert(at.to_string()) => return AiLevel::Locked,
                Some(Some(p)) => at = p,
            }
        }
    }

    /// Every note in the tree.
    pub fn notes(&self) -> impl Iterator<Item = &str> {
        self.parent.keys().map(String::as_str)
    }

    /// The nearest note above `uid` (not it) whose own mark gives what
    /// `uid` reads (`of`): the one holding it, for the menus' "Locked by
    /// “…”". `None` when it reads open, when its own mark alone gives it,
    /// or when the walk can't be followed (a loop, a missing parent).
    pub fn holder_above(&self, uid: &str) -> Option<String> {
        let want = self.of(uid);
        if want == AiLevel::None {
            return None;
        }
        let mut seen = std::collections::HashSet::from([uid.to_string()]);
        let mut at = uid;
        loop {
            match self.parent.get(at) {
                Some(Some(p)) if !p.is_empty() && seen.insert(p.clone()) => at = p,
                _ => return None,
            }
            if self.own.get(at) == Some(&want) {
                return Some(at.to_string());
            }
        }
    }
}

/// The notes that read Locked by the rule (`of`) and didn't by the one
/// before it (`of_before`), sorted: the first launch with the rule cuts
/// the chats for them (lock-holds-below.md, Do 3). A note newly Hands Off
/// isn't one: Hands Off still lets the AI read it.
pub fn newly_locked(levels: &Levels) -> Vec<String> {
    let mut out: Vec<String> =
        levels.notes().filter(|u| levels.of(u) == AiLevel::Locked && levels.of_before(u) != AiLevel::Locked).map(str::to_string).collect();
    out.sort();
    out
}

/// Whether `ns`, not locked by a mark of its own, read as locked from a
/// note above it, by the parents its tombstones still name (a deleted one
/// too): any own Locked on the way up, past any Hands Off or unlock
/// between, as `Levels::of` reads it (lock-holds-below.md). A loop, or a
/// parent named that isn't known at all, reads as locked. For a note that
/// goes to the top level because the note above it stays deleted: a
/// restore (`trash::restore`) and an edit that brings it back (`sync`'s
/// revive) give it its own lock then.
pub fn locked_from_above(levels: &Levels, by_uid: &HashMap<&str, &crate::log::NoteSync>, ns: &crate::log::NoteSync) -> bool {
    if levels.own(&ns.uid) == Some(AiLevel::Locked) {
        return false;
    }
    let mut seen = std::collections::HashSet::new();
    let mut at = ns.parent_uid.as_deref();
    while let Some(p) = at {
        if !seen.insert(p) || levels.own(p) == Some(AiLevel::Locked) {
            return true;
        }
        match by_uid.get(p) {
            Some(n) => at = n.parent_uid.as_deref(),
            None => return true,
        }
    }
    false
}

/// Read every note's place and marks once, for `Levels::of`.
pub fn levels_in(conn: &Connection) -> rusqlite::Result<Levels> {
    let mut own = HashMap::new();
    let mut stmt = conn.prepare("SELECT DISTINCT note_uid FROM ai_marks WHERE level IS NOT NULL")?;
    for uid in stmt.query_map([], |r| r.get::<_, String>(0))? {
        let uid = uid?;
        let level = own_level_in(conn, &uid)?;
        own.insert(uid, level);
    }
    let mut parent = HashMap::new();
    let mut stmt = conn.prepare(
        "SELECT c.uid, c.parent, p.uid FROM cards c LEFT JOIN cards p ON p.id = c.parent WHERE c.uid != ''",
    )?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<i64>>(1)?, r.get::<_, Option<String>>(2)?)))?;
    for row in rows {
        let (uid, pid, puid) = row?;
        parent.insert(uid, pid.map(|_| puid.filter(|u| !u.is_empty()).unwrap_or_default()));
    }
    Ok(Levels { own, parent })
}

/// Every note here, and those of them that read as locked: taken before
/// and after a pulled batch, to tell a note it closed (`newly_locked`).
/// A note a batch opened: its uid, its level before, and after.
pub type Opened = (String, AiLevel, AiLevel);

pub struct LockedNotes {
    all: std::collections::HashSet<String>,
    locked: std::collections::HashSet<String>,
    /// Each note's own level, for whether a lock or a move closed it.
    own: HashMap<String, AiLevel>,
    /// Each note's level as read (its own, or inherited).
    level: HashMap<String, AiLevel>,
    /// Each note's parent (`Levels::parent`), for what was above it.
    parent: HashMap<String, Option<String>>,
}

/// The marks above a note that, changed, open it by his own act and not
/// by a move: every level `Levels::of` holds below, Locked and Hands Off
/// (lock-holds-below.md).
const HELD_BELOW: &[AiLevel] = &[AiLevel::Locked, AiLevel::HandsOff];

impl LockedNotes {
    /// Whether a note reads as locked in `after` that was readable here in
    /// `self`, or that wasn't in the tree then and isn't one of `created`
    /// (made in between): a note deleted here that came back may be quoted
    /// by a chat from before its delete. An extra cut is harmless; a
    /// missed one would leak.
    /// `Some(by_move)` if any did: `by_move` when none of them had its own
    /// level changed (it, or its parent, was moved under a locked note),
    /// so a lock wins in a batch with both. `None`: none closed.
    pub fn newly_locked(&self, after: &LockedNotes, created: &std::collections::HashSet<&str>) -> Option<bool> {
        let mut closed = after.locked.iter().filter(|u| if self.all.contains(*u) { !self.locked.contains(*u) } else { !created.contains(u.as_str()) }).peekable();
        closed.peek()?;
        Some(closed.all(|u| self.own.get(u) == after.own.get(u)))
    }

    /// The notes here in both that read Locked or Hands Off in `self` and
    /// a lower level in `after` (lock-left-by-move.md), by uid, each with
    /// its level then and now; and those of them a move opened (`by_move`).
    /// `None`: no note was opened. A note made or deleted in between is in
    /// only one, so never named.
    pub fn opened(&self, after: &LockedNotes) -> Option<(Vec<Opened>, Vec<String>)> {
        let mut notes: Vec<Opened> = self
            .level
            .iter()
            .filter(|(_, from)| **from > AiLevel::None)
            .filter_map(|(u, from)| after.level.get(u).filter(|to| *to < from).map(|to| (u.clone(), *from, *to)))
            .collect();
        if notes.is_empty() {
            return None;
        }
        notes.sort();
        let moved = notes.iter().filter(|n| self.by_move(after, &n.0)).map(|n| n.0.clone()).collect();
        Some((notes, moved))
    }

    /// Whether a move, and not his own mark change, opened `uid`: its own
    /// mark is as it was, and so is every `HELD_BELOW` mark on a note that
    /// was above it before (one walk up, stopping at a loop). Another
    /// note's mark changing in the same batch doesn't count.
    fn by_move(&self, after: &LockedNotes, uid: &str) -> bool {
        if self.own.get(uid) != after.own.get(uid) {
            return false;
        }
        let held = |l: Option<&AiLevel>| l.is_some_and(|l| HELD_BELOW.contains(l));
        let mut seen = std::collections::HashSet::new();
        let mut at = uid;
        while let Some(Some(p)) = self.parent.get(at) {
            if p.is_empty() || !seen.insert(p.as_str()) {
                break;
            }
            let (then, now) = (self.own.get(p.as_str()), after.own.get(p.as_str()));
            if then != now && (held(then) || held(now)) {
                return false;
            }
            at = p;
        }
        true
    }
}

pub fn locked_notes_in(conn: &Connection) -> rusqlite::Result<LockedNotes> {
    let l = levels_in(conn)?;
    let level: HashMap<String, AiLevel> = l.parent.keys().map(|u| (u.clone(), l.of(u))).collect();
    let locked = level.iter().filter(|(_, v)| **v == AiLevel::Locked).map(|(u, _)| u.clone()).collect();
    Ok(LockedNotes { all: l.parent.keys().cloned().collect(), locked, own: l.own.clone(), level, parent: l.parent })
}

/// Set once the Mac's own lists (`ai.locked`, `ai.hands_off` in `meta`)
/// are marks (§4): from then on only the marks are read.
pub const META_MOVED: &str = "ai.marks_from_meta";

/// Whether this library's lists were moved to marks.
pub fn moved_in(conn: &Connection) -> rusqlite::Result<bool> {
    Ok(crate::read_meta_in(conn, META_MOVED).as_deref() == Some("1"))
}

/// The Mac's lists as marks, once (§4): each hands-off uid, then each
/// locked one, gets its mark and its change, in one transaction with the
/// marker. Uids with no note are moved too, so a note that comes back is
/// still locked; an entry that can't be a uid (empty, over 64 bytes) is
/// skipped (`skipped_in_move`), before the backup, so no entry can fail
/// the move at every launch. The lists stay in `meta`, unread, as a way
/// back.
///
/// A library on disk is checked and backed up first (`<db>.pre-ai-marks-
/// <time>`, itself checked); if either fails, nothing changes. Moved
/// already: nothing. Returns the backup, if one was made.
pub fn move_from_lists_in(conn: &Connection, locked: &[String], hands_off: &[String]) -> Result<Option<std::path::PathBuf>, String> {
    if moved_in(conn).map_err(|e| e.to_string())? {
        return Ok(None);
    }
    let (locked, hands_off) = (movable(locked), movable(hands_off));
    let backup = match conn.path().filter(|p| !p.is_empty()) {
        Some(path) => {
            let ok = conn.query_row("PRAGMA quick_check", [], |r| r.get::<_, String>(0)).is_ok_and(|r| r == "ok");
            if !ok {
                return Err("the library didn't pass its check, so no backup was made and the AI locks weren't moved; nothing changed".into());
            }
            let b = crate::backups::auto_backup(conn, std::path::Path::new(path), "pre-ai-marks")?;
            #[cfg(test)]
            if tests::DAMAGED_BACKUP.with(|f| f.get()) {
                std::fs::write(&b, b"not a database").unwrap();
            }
            let ok = Connection::open_with_flags(&b, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
                .and_then(|c| c.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0)))
                .is_ok_and(|r| r == "ok");
            if !ok {
                let gone = match std::fs::remove_file(&b) {
                    Ok(()) => "was removed".to_string(),
                    Err(e) => format!("couldn't be removed ({e})"),
                };
                return Err(format!("the backup {} didn't pass its check and {gone}, so the AI locks weren't moved; nothing changed", b.display()));
            }
            Some(b)
        }
        None => None,
    };
    crate::in_tx(conn, || {
        for (uids, level) in [(&hands_off, AiLevel::HandsOff), (&locked, AiLevel::Locked)] {
            for uid in uids {
                if own_level_in(conn, uid)? < level {
                    set_ai_level_in(conn, uid, level)?;
                }
                #[cfg(test)]
                if tests::FAIL_MID_MOVE.with(|f| f.get()) {
                    return Err(rusqlite::Error::InvalidQuery);
                }
            }
        }
        // On the Mac a lock covered that note only; under the read rule of
        // then a note with no marks read as its locked parent, so each such
        // note got an unlock of its own (the researcher, 2026-12-22). Since
        // a lock holds everything under it (lock-holds-below.md) those
        // unlocks open nothing while the lock above stays; they apply again
        // if it goes. The move still writes exactly what it wrote: it ran
        // once, and his library is moved.
        let levels = levels_in(conn)?;
        let (opened, _) = to_open(&levels);
        for uid in opened {
            set_ai_level_in(conn, uid, AiLevel::None)?;
        }
        crate::write_meta_in(conn, META_MOVED, "1")
    })
    .map_err(|e| format!("the AI locks weren't moved: {e}; nothing changed"))?;
    Ok(backup)
}

/// The notes the move gives an unlock of their own: no level mark, and
/// read as locked only through a note above, by the rule the move was
/// written for (`of_before`), so it writes what it always wrote. A uid
/// no mark can carry
/// (Op::check: 1-64 bytes) is left out and counted, so the move never
/// fails at every launch over one; that note reads as locked, which fails
/// closed (the reviewer, 2026-12-22).
fn to_open(levels: &Levels) -> (Vec<&String>, usize) {
    let mut open: Vec<&String> = levels.parent.keys().filter(|u| levels.own(u).is_none() && levels.of_before(u) == AiLevel::Locked).collect();
    open.sort();
    let all = open.len();
    open.retain(|u| u.len() <= AI_MARK_MAX);
    let skipped = all - open.len();
    (open, skipped)
}

/// How many notes the move would leave locked under a locked one because
/// no mark can carry their uid: for the launch line.
pub fn unmarkable_in(conn: &Connection) -> rusqlite::Result<usize> {
    Ok(to_open(&levels_in(conn)?).1)
}

/// A list's entries that can be note uids (1-64 bytes), each once.
fn movable(uids: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for u in uids {
        if !u.is_empty() && u.len() <= AI_MARK_MAX && !out.contains(u) {
            out.push(u.clone());
        }
    }
    out
}

/// How many entries of the lists the move skips: those that can't be a
/// note uid, and repeats.
pub fn skipped_in_move(locked: &[String], hands_off: &[String]) -> usize {
    locked.len() + hands_off.len() - movable(locked).len() - movable(hands_off).len()
}

#[cfg(test)]
#[path = "ai_marks_tests.rs"]
mod tests;
