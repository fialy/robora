//! What the AI may see and change on this Mac (`docs/design/ai-control.md`
//! §3): the notes locked from it and the hands-off ones, as synced marks
//! (`learning_skills_store::ai_marks`, 0a) once the old lists in `meta`
//! (`ai.locked`, `ai.hands_off`: JSON lists of note uids) are moved at
//! launch; until then, those lists. The trust level stays in `meta`
//! (`ai.trust`), this Mac's own. Every AI path builds its
//! [`AiAccess`] here: the tools, through the bridge or directly with the
//! app closed, and the prompts the AI panel, Ollama and Live send.

use learning_skills_core::ai_access::{AiAccess, LockedLinks, Trust};
use learning_skills_core::{DocId, Library};
use learning_skills_store::ai_marks::{self as marks, AiLevel};
use rusqlite::{Connection, OptionalExtension, params};
use std::sync::Mutex;

pub const LOCKED_KEY: &str = "ai.locked";
pub const HANDS_OFF_KEY: &str = "ai.hands_off";
pub const TRUST_KEY: &str = "ai.trust";

/// The two per-note lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum List {
    /// The AI can't read or change them.
    Locked,
    /// The AI reads them but doesn't change them.
    HandsOff,
}

impl List {
    pub fn key(self) -> &'static str {
        match self {
            List::Locked => LOCKED_KEY,
            List::HandsOff => HANDS_OFF_KEY,
        }
    }

    fn level(self) -> AiLevel {
        match self {
            List::Locked => AiLevel::Locked,
            List::HandsOff => AiLevel::HandsOff,
        }
    }
}

/// At launch: the lists in `meta` become synced marks, once, after a
/// checked backup (`ai_marks::move_from_lists_in`). Returns the backup.
pub fn move_lists_in(conn: &Connection) -> Result<Option<std::path::PathBuf>, String> {
    if marks::moved_in(conn).map_err(|_| UNREADABLE.to_string())? {
        return Ok(None);
    }
    let (locked, hands_off) = (uids_in(conn, List::Locked)?, uids_in(conn, List::HandsOff)?);
    let skipped = marks::skipped_in_move(&locked, &hands_off);
    if skipped > 0 {
        eprintln!("learning-skills-app: AI locks: {skipped} entr{} of the old lists can't be a note and stay only in the old lists", if skipped == 1 { "y" } else { "ies" });
    }
    let moved = marks::move_from_lists_in(conn, &locked, &hands_off)?;
    // Counted once moved: with the locks as marks, the rule says which
    // notes read as locked.
    let unmarkable = marks::unmarkable_in(conn).unwrap_or(0);
    if unmarkable > 0 {
        eprintln!(
            "learning-skills-app: AI locks: {unmarkable} note{} under a locked note ha{} an id no unlock can be written for, and stay{} locked from AI",
            if unmarkable == 1 { "" } else { "s" },
            if unmarkable == 1 { "s" } else { "ve" },
            if unmarkable == 1 { "s" } else { "" }
        );
    }
    Ok(moved)
}

/// `meta`, local: the rule the AI's levels are read by. "2": a lock and
/// Hands Off hold everything under them (lock-holds-below.md).
pub const READ_RULE_KEY: &str = "ai.read_rule";
/// `meta`, local: the first launch's line about it, until a window
/// shows it (`take_read_rule_notice`).
pub const READ_RULE_NOTICE_KEY: &str = "ai.read_rule_notice";
/// Said when the marks couldn't be read for the check.
pub const READ_RULE_UNREADABLE: &str =
    "The AI locks couldn't be read, so every AI chat was cut, as a lock cuts it: the assistant no longer has what it read.";

/// Once, at the first launch with the rule (lock-holds-below.md, Do 3):
/// if a note now reads Locked that didn't by the rule before, the chats
/// are cut, as a lock cuts them, and a line names it. A note newly Hands
/// Off cuts nothing (the AI may still read it). Marks that can't be read:
/// cut, and said (fail closed). With the key, in one transaction, so a
/// crash between them cuts again rather than never. Before the move to
/// marks there's nothing to check yet: the next launch does it. True if
/// it cut.
pub fn read_rule_cut_in(conn: &Connection) -> Result<bool, String> {
    if learning_skills_store::read_meta_in(conn, READ_RULE_KEY).as_deref() == Some("2") {
        return Ok(false);
    }
    if !marks::moved_in(conn).unwrap_or(true) {
        return Ok(false);
    }
    let mut cut = false;
    learning_skills_store::in_tx(conn, || {
        let words = newly_locked_words(conn).unwrap_or_else(|_| Some(READ_RULE_UNREADABLE.to_string()));
        if let Some(words) = &words {
            learning_skills_store::chat::cut_chats_in(conn)?;
            write_cut_by_or_say(conn, CutBy::Lock);
            learning_skills_store::write_meta_in(conn, READ_RULE_NOTICE_KEY, words)?;
            cut = true;
        }
        learning_skills_store::write_meta_in(conn, READ_RULE_KEY, "2")
    })
    .map_err(|e| format!("the AI locks' check wasn't saved: {e}"))?;
    Ok(cut)
}

/// "“Title” and n more are now locked from AI, because the note above
/// them is.", for the notes `newly_locked` finds; none: `None`.
fn newly_locked_words(conn: &Connection) -> rusqlite::Result<Option<String>> {
    let uids = marks::newly_locked(&marks::levels_in(conn)?);
    let mut titles = Vec::with_capacity(uids.len());
    for uid in &uids {
        let title: String = conn.query_row("SELECT title FROM cards WHERE uid = ?", [uid], |r| r.get(0))?;
        titles.push(learning_skills_core::links::shown_title(&title));
    }
    titles.sort_by_key(|t| t.to_lowercase());
    Ok(titles.first().map(|first| match titles.len() {
        1 => format!("\u{201C}{first}\u{201D} is now locked from AI, because the note above it is."),
        n => format!("\u{201C}{first}\u{201D} and {} more are now locked from AI, because the note above them is.", n - 1),
    }))
}

/// Said when the check's transaction failed: nothing was cut or saved,
/// and the chats from before this launch are paused (`chat_paused`).
pub const READ_RULE_UNSAVED: &str =
    "The AI locks' check couldn't be saved, so your AI chats are paused until it is. It's tried again at the next start.";

thread_local! {
    /// The check failed this launch: the saved chats up to this id (all
    /// there were at launch) are paused, and the line is still to be
    /// said. In memory only: nothing more is written to a library whose
    /// write just failed. The next launch runs the check again.
    static CHECK_FAILED: std::cell::Cell<Option<(i64, bool)>> = const { std::cell::Cell::new(None) };
}

/// `read_rule_cut_in` failed: pause every chat saved so far (unreadable:
/// every saved chat), and leave the line for the first window.
pub fn read_rule_failed_in(conn: &Connection) {
    let last: i64 = conn.query_row("SELECT coalesce(max(id), 0) FROM chats", [], |r| r.get(0)).unwrap_or(i64::MAX);
    CHECK_FAILED.with(|c| c.set(Some((last, true))));
}

/// A chat (by its saved id) made before a launch whose check failed:
/// nothing of it is sent this launch. A new chat isn't paused.
pub fn chat_paused(chat: Option<i64>) -> bool {
    CHECK_FAILED.with(|c| c.get()).is_some_and(|(last, _)| chat.is_some_and(|id| id <= last))
}

/// For the tests: a launch whose check didn't fail.
#[cfg(test)]
pub fn forget_failed_check() {
    CHECK_FAILED.with(|c| c.set(None));
}

/// The first launch's line, if one is left, taken.
pub fn take_read_rule_notice(conn: &Connection) -> Option<String> {
    let failed = CHECK_FAILED.with(|c| match c.get() {
        Some((last, true)) => {
            c.set(Some((last, false)));
            true
        }
        _ => false,
    });
    if failed {
        return Some(READ_RULE_UNSAVED.to_string());
    }
    let msg = learning_skills_store::read_meta_in(conn, READ_RULE_NOTICE_KEY).filter(|s| !s.is_empty())?;
    let _ = learning_skills_store::write_meta_in(conn, READ_RULE_NOTICE_KEY, "");
    Some(msg)
}

/// `move_lists_in` on the library at `db`; says what it did.
pub fn move_lists_at_start(db: &std::path::Path) {
    let Ok(conn) = crate::persistence::open_at(db) else { return };
    match move_lists_in(&conn) {
        Ok(Some(b)) => eprintln!("learning-skills-app: the AI locks now sync; the library was backed up to {}", b.display()),
        Ok(None) => {}
        Err(e) => eprintln!("learning-skills-app: AI locks: {e}"),
    }
}

/// Links to locked notes as this process has shown them to an AI
/// (`[[link not shown N]]`), so a note written back gets its real links.
/// In the app it lasts while the app runs; in `--mcp-server` (the app
/// closed), while that chat's server does.
pub static LINKS: Mutex<LockedLinks> = Mutex::new(LockedLinks::new());

/// The refusal when the settings can't be read: the AI is told nothing.
pub const UNREADABLE: &str = "the AI's note locks couldn't be read; nothing was done";

/// What the AI may see and change in the library in `conn`. Lists or a
/// level that can't be read are an error, never "nothing locked".
pub fn access_in(conn: &Connection) -> Result<AiAccess, String> {
    Ok(AiAccess::new(trust_in(conn)?, ids_in(conn, List::Locked)?, ids_in(conn, List::HandsOff)?))
}

/// The trust level; the default when none is set.
pub fn trust_in(conn: &Connection) -> Result<Trust, String> {
    match meta(conn, TRUST_KEY)? {
        None => Ok(Trust::default()),
        Some(s) => Trust::from_key(&s).ok_or_else(|| UNREADABLE.to_string()),
    }
}

/// The notes in `list`. A uid with no note (it was deleted, or not synced
/// in yet) is skipped.
pub fn ids_in(conn: &Connection, list: List) -> Result<Vec<DocId>, String> {
    #[cfg(test)]
    if FAIL_READS.with(std::cell::Cell::get) {
        return Err(UNREADABLE.to_string());
    }
    let uids = uids_in(conn, list)?;
    let mut ids = Vec::with_capacity(uids.len());
    for uid in &uids {
        let id: Option<i64> = conn
            .query_row("SELECT id FROM cards WHERE uid = ?", params![uid], |r| r.get(0))
            .optional()
            .map_err(|_| UNREADABLE.to_string())?;
        if let Some(id) = id {
            ids.push(DocId(id as u64));
        }
    }
    Ok(ids)
}

fn meta(conn: &Connection, key: &str) -> Result<Option<String>, String> {
    conn.query_row("SELECT value FROM meta WHERE key = ?", params![key], |r| r.get(0)).optional().map_err(|_| UNREADABLE.to_string())
}

/// The notes in `list`: the marks once moved, else the list in `meta`.
fn uids_in(conn: &Connection, list: List) -> Result<Vec<String>, String> {
    if marks::moved_in(conn).map_err(|_| UNREADABLE.to_string())? {
        return marks::notes_at_in(conn, list.level()).map_err(|_| UNREADABLE.to_string());
    }
    meta_uids_in(conn, list)
}

fn meta_uids_in(conn: &Connection, list: List) -> Result<Vec<String>, String> {
    match meta(conn, list.key())? {
        None => Ok(Vec::new()),
        Some(s) => serde_json::from_str(&s).map_err(|_| UNREADABLE.to_string()),
    }
}

#[cfg(test)]
fn locked_uids(conn: &Connection) -> Result<Vec<String>, String> {
    uids_in(conn, List::Locked)
}

/// Lock (or unlock) `ids` from the AI on this Mac.
#[cfg(test)]
pub fn set_locked_in(conn: &Connection, ids: &[DocId], on: bool) -> Result<(), String> {
    set_in(conn, List::Locked, ids, on).map(drop)
}

/// Put `ids` in `list`, or take them out. A note with no uid yet (not
/// saved) is an error rather than left out.
///
/// Locking a note the AI could read cuts every chat's memory with it
/// (guard A in `docs/design/ai-web-tools.md`): any of them may have it.
/// True if it did; the app then stops what's running (`Workspace::chats_cut`).
pub fn set_in(conn: &Connection, list: List, ids: &[DocId], on: bool) -> Result<bool, String> {
    change_in(conn, list, ids, on, true)
}

/// Lock notes the AI has never been able to read: a new one, a copy, one a
/// sync just brought in. The chats stay as they are.
pub fn lock_new_in(conn: &Connection, ids: &[DocId]) -> Result<(), String> {
    change_in(conn, List::Locked, ids, true, false).map(drop)
}

/// Put new notes in `list` inside a transaction the caller holds (a
/// duplicate's save): the mark is written with it, or neither is. The
/// chats stay as they are: the AI has never read these notes.
pub fn mark_new_in_tx(conn: &Connection, list: List, ids: &[DocId]) -> Result<(), String> {
    write_in(conn, list, ids, true).map(drop)
}

/// What the AI could read before a change to where notes are (a move, its
/// undo, a restore): `cut_if_newly_locked_in` after it compares.
pub enum Before {
    /// Before the move to marks: no lock is inherited, so a move closes
    /// nothing.
    NoMarks,
    /// The marks or the notes couldn't be read: the chats are cut, as an
    /// extra cut is harmless and a missed one isn't.
    Unreadable,
    Read { levels: marks::Levels, here: std::collections::HashSet<String> },
}

#[cfg(test)]
thread_local! {
    /// For the tests: reading what the AI could read before a save fails.
    pub(crate) static FAIL_BEFORE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub fn before_in(conn: &Connection) -> Before {
    #[cfg(test)]
    if FAIL_BEFORE.with(|f| f.get()) {
        return Before::Unreadable;
    }
    let read = || -> rusqlite::Result<Before> {
        if !marks::moved_in(conn)? {
            return Ok(Before::NoMarks);
        }
        let levels = marks::levels_in(conn)?;
        let mut stmt = conn.prepare("SELECT uid FROM cards WHERE uid != ''")?;
        let here = stmt.query_map([], |r| r.get::<_, String>(0))?.collect::<Result<_, _>>()?;
        Ok(Before::Read { levels, here })
    };
    read().unwrap_or(Before::Unreadable)
}

thread_local! {
    /// A save cut the chats because a note now reads locked (it was moved
    /// under a locked note): the open chat is cut too, Live stopped, as for
    /// a lock (`take_cut_by_move`, the Workspace's watch on `Shared`).
    static CUT_BY_MOVE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// A save opened notes to the AI: they were here and read Locked,
    /// and no longer do (moved out from under the locked note), or read
    /// Hands Off and now read open (moved out from under a Hands Off
    /// note: a lock and Hands Off both hold what's under them,
    /// `Levels::of`). Taken by `take_opened_by_move`.
    static OPENED_BY_MOVE: std::cell::RefCell<Vec<(DocId, Opened)>> = const { std::cell::RefCell::new(Vec::new()) };
    /// What the check found in a save's transaction, before it commits:
    /// only a commit makes them `CUT_BY_MOVE` and `OPENED_BY_MOVE`
    /// (`settle_after_save`), so a save rolled back says nothing.
    static PENDING: std::cell::RefCell<(bool, Vec<(DocId, Opened)>)> = const { std::cell::RefCell::new((false, Vec::new())) };
    /// The same check found a note whose level changed (a move under or
    /// out from under a locked or Hands Off note): the badges are read
    /// again once the save commits.
    static LEVELS_CHANGED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// What a move opened a note to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Opened {
    /// It read Locked and no longer does: the AI can read it.
    Read,
    /// It read Hands Off and now reads open: the AI can change it.
    Edit,
}

/// After a save that ran `cut_if_newly_locked_in` in its transaction:
/// committed (`ok`), what it found is said; rolled back, forgotten.
pub fn settle_after_save(ok: bool) {
    let (cut, opened) = PENDING.with(|p| std::mem::take(&mut *p.borrow_mut()));
    if LEVELS_CHANGED.with(|c| c.replace(false)) && ok {
        crate::ai_lock_ui::forget_badges();
    }
    if ok {
        if cut {
            CUT_BY_MOVE.with(|c| c.set(true));
        }
        OPENED_BY_MOVE.with(|o| o.borrow_mut().extend(opened));
    }
}

/// Of `ids` (notes a move opened, maybe some saves ago), those that are
/// still here and still as open as the move left them (not locked, for
/// `Read`; open, for `Edit`), each once.
pub fn still_opened_in(conn: &Connection, ids: &[(DocId, Opened)]) -> rusqlite::Result<Vec<(DocId, Opened)>> {
    let levels = marks::levels_in(conn)?;
    let mut out: Vec<(DocId, Opened)> = Vec::new();
    for &(id, kind) in ids {
        if out.iter().any(|&(o, _)| o == id) {
            continue;
        }
        let uid: Option<String> = conn.query_row("SELECT uid FROM cards WHERE id = ?", [id.0 as i64], |r| r.get(0)).optional()?;
        let still = |u: String| match kind {
            Opened::Read => levels.of(&u) != AiLevel::Locked,
            Opened::Edit => levels.of(&u) == AiLevel::None,
        };
        if uid.is_some_and(still) {
            out.push((id, kind));
        }
    }
    Ok(out)
}

/// After a change to where notes are, in its transaction: if a note the
/// AI could read (`before`) now reads locked, the chats are cut as a lock
/// cuts them. `back`: notes that weren't here before but were readable
/// (restored from Deleted Notes). A new note isn't one: the AI never read
/// it. True if it cut.
pub fn cut_if_newly_locked_in(conn: &Connection, before: &Before, back: &[String]) -> rusqlite::Result<bool> {
    let closed = match before {
        Before::NoMarks => false,
        Before::Unreadable => true,
        Before::Read { levels, here } => {
            let now = || -> rusqlite::Result<(marks::Levels, Vec<(i64, String)>)> {
                let mut stmt = conn.prepare("SELECT id, uid FROM cards WHERE uid != '' ORDER BY id")?;
                let uids = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?.collect::<Result<_, _>>()?;
                Ok((marks::levels_in(conn)?, uids))
            };
            match now() {
                // Unreadable after: cut, as before.
                Err(_) => true,
                Ok((now, uids)) => {
                    if !back.is_empty() || uids.iter().any(|(_, u)| here.contains(u) && levels.of(u) != now.of(u)) {
                        LEVELS_CHANGED.with(|c| c.set(true));
                    }
                    // The other way: still here, and no longer held.
                    // Only words for him; never what decides a cut.
                    let opened: Vec<(DocId, Opened)> = uids
                        .iter()
                        .filter(|(_, u)| here.contains(u))
                        .filter_map(|(id, u)| match (levels.of(u), now.of(u)) {
                            (AiLevel::Locked, l) if l != AiLevel::Locked => Some((DocId(*id as u64), Opened::Read)),
                            (AiLevel::HandsOff, AiLevel::None) => Some((DocId(*id as u64), Opened::Edit)),
                            _ => None,
                        })
                        .collect();
                    if !opened.is_empty() {
                        PENDING.with(|p| p.borrow_mut().1.extend(opened));
                    }
                    uids.iter().any(|(_, u)| (here.contains(u) || back.contains(u)) && levels.of(u) != AiLevel::Locked && now.of(u) == AiLevel::Locked)
                }
            }
        }
    };
    if closed {
        learning_skills_store::chat::cut_chats_in(conn)?;
        // Only the line's words: never what keeps the cut from being saved.
        write_cut_by_or_say(conn, CutBy::Move);
        PENDING.with(|p| p.borrow_mut().0 = true);
    }
    Ok(closed)
}

/// The notes a save opened to the AI since this was last asked
/// (`OPENED_BY_MOVE`).
pub fn take_opened_by_move() -> Vec<(DocId, Opened)> {
    OPENED_BY_MOVE.with(|o| std::mem::take(&mut *o.borrow_mut()))
}

/// `meta`, local: what made the last cut of the chats, for the line each
/// chat draws at its cut ("lock" or "move"). Every cut cuts every chat,
/// so the last one's kind is each chat's latest cut's. Not synced.
pub const CUT_BY_KEY: &str = "ai.cut_by";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum CutBy {
    #[default]
    Lock,
    /// A note moved (or put back) under a locked one.
    Move,
}

fn write_cut_by_in(conn: &Connection, by: CutBy) -> rusqlite::Result<()> {
    let v = match by {
        CutBy::Lock => "lock",
        CutBy::Move => "move",
    };
    conn.execute("INSERT INTO meta(key, value) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value", params![CUT_BY_KEY, v])?;
    Ok(())
}

/// `write_cut_by_in`, its failure said (no content) and otherwise let
/// go: the words read as a lock's then, the default.
fn write_cut_by_or_say(conn: &Connection, by: CutBy) {
    if let Err(e) = write_cut_by_in(conn, by) {
        eprintln!("learning-skills-app: what made the chats' cut wasn't saved: {e}");
    }
}

/// What made the last cut; a lock when it isn't known.
pub fn cut_by_in(conn: &Connection) -> CutBy {
    match meta(conn, CUT_BY_KEY).ok().flatten().as_deref() {
        Some("move") => CutBy::Move,
        _ => CutBy::Lock,
    }
}

/// Whether a save cut the chats since this was last asked.
pub fn take_cut_by_move() -> bool {
    CUT_BY_MOVE.with(|c| c.replace(false))
}

fn change_in(conn: &Connection, list: List, ids: &[DocId], on: bool, cut: bool) -> Result<bool, String> {
    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    let closed = write_in(&tx, list, ids, on)?;
    let cut = cut && closed && list == List::Locked;
    if cut {
        learning_skills_store::chat::cut_chats_in(&tx).map_err(|e| format!("the chats couldn\u{2019}t be cut: {e}"))?;
        // Only the line's words: never what keeps a lock from being saved.
        write_cut_by_or_say(&tx, CutBy::Lock);
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(cut)
}

#[cfg(test)]
thread_local! {
    /// For the tests: every lock or Hands Off write fails.
    pub(crate) static FAIL_WRITES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// For the tests: every list read fails.
    pub(crate) static FAIL_READS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The list itself; true if a note was put in that wasn't there.
///
/// Moved to marks: each note's level, synced. Putting a note in a list
/// never lowers it (hands-off on a locked note leaves it locked), and
/// taking it out of a list it isn't at changes nothing; out of the one
/// it's at, it's open.
///
/// A note can read as locked, or hands off, only because of a note above
/// it (`marks::Levels`: a lock or Hands Off holds everything under it):
/// locking it gives it a lock of its own, so it stays locked if the one
/// above is opened. Unlocking it takes away its own lock, putting back
/// what it was before (`marks::restored_level_in`: Hands Off, or open);
/// a note with no lock of its own gets nothing written, since a mark there
/// would sync and change nothing (lock-holds-below.md). The same for
/// Hands Off. Only a note the AI could read before closes (and cuts the
/// chats).
fn write_in(conn: &Connection, list: List, ids: &[DocId], on: bool) -> Result<bool, String> {
    #[cfg(test)]
    if FAIL_WRITES.with(std::cell::Cell::get) {
        return Err("the write failed (test)".into());
    }
    if marks::moved_in(conn).map_err(|e| e.to_string())? {
        let mut closed = false;
        for id in ids {
            let uid = uid_of(conn, *id)?;
            let own = marks::own_level_in(conn, &uid).map_err(|e| e.to_string())?;
            let read = marks::ai_level_in(conn, &uid).map_err(|e| e.to_string())?;
            let to = match on {
                true if own < list.level() => Some(list.level()),
                false if own == list.level() && list == List::Locked => Some(marks::restored_level_in(conn, &uid).map_err(|e| e.to_string())?),
                false if own == list.level() => Some(AiLevel::None),
                _ => None,
            };
            if let Some(to) = to {
                marks::set_ai_level_in(conn, &uid, to).map_err(|e| e.to_string())?;
                closed |= on && read < list.level();
            }
        }
        return Ok(closed);
    }
    let mut uids = meta_uids_in(conn, list)?;
    let before = uids.clone();
    for id in ids {
        let uid = uid_of(conn, *id)?;
        uids.retain(|u| *u != uid);
        if on {
            uids.push(uid);
        }
    }
    uids.sort();
    let value = serde_json::to_string(&uids).map_err(|e| e.to_string())?;
    conn.execute(
        "INSERT INTO meta(key, value) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![list.key(), value],
    )
    .map_err(|e| e.to_string())?;
    Ok(uids.iter().any(|u| !before.contains(u)))
}

/// Note `id`'s uid; one not saved yet is an error rather than left out.
/// How note `id` reads, for its menu items: its level, its own marks'
/// level, and the nearest note above holding what it reads (none when its
/// own mark alone does). Lists not yet moved to marks: as read, no holder.
pub fn reading_in(conn: &Connection, id: DocId) -> Result<Reading, String> {
    let uid = uid_of(conn, id)?;
    if !marks::moved_in(conn).map_err(|e| e.to_string())? {
        let level = if ids_in(conn, List::Locked)?.contains(&id) { AiLevel::Locked } else if ids_in(conn, List::HandsOff)?.contains(&id) { AiLevel::HandsOff } else { AiLevel::None };
        return Ok(Reading { level, own: Some(level), by: None, newer: false });
    }
    let levels = marks::levels_in(conn).map_err(|e| e.to_string())?;
    let by = match levels.holder_above(&uid) {
        Some(u) => conn.query_row("SELECT id FROM cards WHERE uid = ?", [&u], |r| r.get::<_, i64>(0)).optional().map_err(|e| e.to_string())?.map(|i| DocId(i as u64)),
        None => None,
    };
    let newer = marks::newer_mark_in(conn, &uid).map_err(|e| e.to_string())?;
    Ok(Reading { level: levels.of(&uid), own: levels.own(&uid), by, newer })
}

/// A note's level as read, its own marks' level, and the note above
/// holding it (`reading_in`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reading {
    pub level: AiLevel,
    pub own: Option<AiLevel>,
    pub by: Option<DocId>,
    /// Its own marks include one a newer version wrote
    /// (`marks::newer_mark_in`): locked, and not this build's to unlock.
    pub newer: bool,
}

impl Reading {
    /// It reads `level` only because of a note above: no mark of its own
    /// gives it, so taking its own away can't open it.
    pub fn only_from_above(&self, level: AiLevel) -> bool {
        self.level == level && self.own != Some(level)
    }
}

fn uid_of(conn: &Connection, id: DocId) -> Result<String, String> {
    let uid: Option<String> = conn
        .query_row("SELECT uid FROM cards WHERE id = ?", params![id.0 as i64], |r| r.get(0))
        .optional()
        .map_err(|e| e.to_string())?;
    uid.filter(|u| !u.is_empty()).ok_or_else(|| format!("note {} isn't saved yet", id.0))
}

/// The app's library: what the AI may see now.
pub fn access() -> Result<AiAccess, String> {
    let mut out = Err(UNREADABLE.to_string());
    crate::persistence::with_conn(|conn| out = access_in(conn));
    out
}

/// The open note, as a prompt may tell the AI about it.
#[derive(Debug, PartialEq)]
pub enum OpenNote {
    None,
    /// Locked: the AI is told only that one is open.
    Locked,
    Shown { id: DocId, slug: String, title: String, markdown: String },
}

/// What a prompt may say about the open note `current`: nothing of a
/// locked one, and links to locked notes as `[[link not shown N]]`.
pub fn open_note(lib: &Library, current: Option<DocId>, access: &AiAccess) -> OpenNote {
    let Some(id) = current else { return OpenNote::None };
    let Some(doc) = lib.get(id) else { return OpenNote::None };
    if !access.visible(id) {
        return OpenNote::Locked;
    }
    let title = if doc.title.text.is_empty() { "Untitled".to_string() } else { doc.title.text.clone() };
    // The body alone: the title is given on its own.
    let md = access.body_for_ai(lib, doc, &mut LINKS.lock().unwrap_or_else(|e| e.into_inner()));
    OpenNote::Shown { id, slug: lib.slug(id).unwrap_or("").to_string(), title, markdown: md }
}

/// `open_note` for the app's library now. Locks that can't be read: the
/// note is treated as locked.
pub fn open_note_now(lib: &Library, current: Option<DocId>) -> OpenNote {
    match access() {
        Ok(a) => open_note(lib, current, &a),
        Err(_) if current.is_some() => OpenNote::Locked,
        Err(_) => OpenNote::None,
    }
}

/// Said in place of the open note when it's locked (the engine's AI calls
/// say the same).
pub const LOCKED_OPEN: &str = learning_skills_core::ai_access::LOCKED_OPEN;

#[cfg(test)]
mod tests;
