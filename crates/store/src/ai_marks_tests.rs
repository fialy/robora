//! 0a step 1: AI locks as an add-wins set of marks
//! (`docs/design/ai-locks-sync.md` §2). The owner's yes, 2026-12-22:
//! "yes, AI locks may sync with the new ai_access flag".

use super::*;
use crate::change::{Change, KNOWN_TYPES, Op, Parsed};
use std::cell::Cell;

thread_local! {
    /// Fail part-way through the move (tests only).
    pub static FAIL_MID_MOVE: Cell<bool> = const { Cell::new(false) };
    /// The move's backup comes out damaged (tests only).
    pub static DAMAGED_BACKUP: Cell<bool> = const { Cell::new(false) };
}

fn op_of(c: &Change) -> (String, String, AiLevel, Vec<String>) {
    match &c.op {
        Op::NoteAiAccessSet { uid, mark, level, covers } => (uid.clone(), mark.clone(), AiLevel::from_key(level).unwrap(), covers.clone()),
        o => panic!("{o:?}"),
    }
}

/// Apply `c` as a pulled change would be.
fn apply(conn: &Connection, c: &Change) {
    let (uid, mark, level, covers) = op_of(c);
    apply_ai_access_in(conn, &uid, &mark, level, &covers, &c.hlc).unwrap();
}

#[test]
fn a_level_set_here_is_read_back_and_logged_once() {
    let conn = crate::open_in_memory().unwrap();
    assert_eq!(ai_level_in(&conn, "n").unwrap(), AiLevel::None, "no marks: none");
    let c = set_ai_level_in(&conn, "n", AiLevel::Locked).unwrap();
    assert_eq!(ai_level_in(&conn, "n").unwrap(), AiLevel::Locked);
    let (uid, _, level, covers) = op_of(&c);
    assert_eq!((uid.as_str(), level, covers.len()), ("n", AiLevel::Locked, 0));
    let kinds: Vec<String> = conn.prepare("SELECT kind FROM pending_changes").unwrap().query_map([], |r| r.get(0)).unwrap().collect::<Result<_, _>>().unwrap();
    assert_eq!(kinds, ["ai_access"]);
    let c2 = set_ai_level_in(&conn, "n", AiLevel::HandsOff).unwrap();
    assert_eq!(ai_level_in(&conn, "n").unwrap(), AiLevel::HandsOff, "the lock it saw is covered");
    assert_eq!(op_of(&c2).3, [op_of(&c).1]);
    set_ai_level_in(&conn, "n", AiLevel::None).unwrap();
    assert_eq!(ai_level_in(&conn, "n").unwrap(), AiLevel::None);
    assert_eq!(ai_level_in(&conn, "other").unwrap(), AiLevel::None, "other notes untouched");
}

/// A lock on A and an unlock on B made at the same time (B never saw A's
/// lock): both end locked, in either order, each applied twice.
#[test]
fn a_lock_wins_over_an_unlock_that_never_saw_it() {
    let (a, b) = (crate::open_in_memory().unwrap(), crate::open_in_memory().unwrap());
    let first = set_ai_level_in(&a, "n", AiLevel::HandsOff).unwrap();
    apply(&b, &first);
    let lock = set_ai_level_in(&a, "n", AiLevel::Locked).unwrap();
    let unlock = set_ai_level_in(&b, "n", AiLevel::None).unwrap();
    for (d, order) in [(&a, [&unlock, &unlock]), (&b, [&lock, &lock])] {
        for c in order {
            apply(d, c);
        }
    }
    assert_eq!(ai_level_in(&a, "n").unwrap(), AiLevel::Locked);
    assert_eq!(ai_level_in(&b, "n").unwrap(), AiLevel::Locked);
    // A third device, every order.
    for order in [[&first, &lock, &unlock], [&unlock, &lock, &first], [&lock, &unlock, &first], [&unlock, &first, &lock]] {
        let c = crate::open_in_memory().unwrap();
        for ch in order.iter().chain(order.iter()) {
            apply(&c, ch);
        }
        assert_eq!(ai_level_in(&c, "n").unwrap(), AiLevel::Locked, "{order:?}");
    }
}

/// An unlock that saw the lock removes it everywhere, even arriving first.
#[test]
fn an_unlock_that_saw_the_lock_opens_it_in_any_order() {
    let a = crate::open_in_memory().unwrap();
    let lock = set_ai_level_in(&a, "n", AiLevel::Locked).unwrap();
    let unlock = set_ai_level_in(&a, "n", AiLevel::None).unwrap();
    for order in [[&lock, &unlock], [&unlock, &lock]] {
        let c = crate::open_in_memory().unwrap();
        for ch in order.iter().chain(order.iter()) {
            apply(&c, ch);
        }
        assert_eq!(ai_level_in(&c, "n").unwrap(), AiLevel::None, "the cover arriving first is kept");
    }
}

/// Two locks at once and one unlock that saw only one: still locked.
#[test]
fn an_unlock_removes_only_the_locks_it_saw() {
    let (a, b) = (crate::open_in_memory().unwrap(), crate::open_in_memory().unwrap());
    let la = set_ai_level_in(&a, "n", AiLevel::Locked).unwrap();
    let lb = set_ai_level_in(&b, "n", AiLevel::Locked).unwrap();
    let un = set_ai_level_in(&a, "n", AiLevel::None).unwrap();
    apply(&b, &un);
    apply(&b, &la);
    assert_eq!(ai_level_in(&b, "n").unwrap(), AiLevel::Locked, "b's own lock wasn't seen");
    apply(&a, &lb);
    assert_eq!(ai_level_in(&a, "n").unwrap(), AiLevel::Locked);
}

#[test]
fn the_op_is_checked_at_the_boundary() {
    let ok = |level: &str, covers: usize, mark: &str| {
        Op::NoteAiAccessSet { uid: "n".into(), mark: mark.into(), level: level.into(), covers: vec!["m".into(); covers] }.check()
    };
    assert!(ok("locked", 0, "m1").is_ok());
    assert!(ok("hands_off", AI_COVERS_MAX, "m1").is_ok());
    assert!(ok("open", 0, "m1").is_err(), "an unknown level");
    assert!(ok("locked", AI_COVERS_MAX + 1, "m1").is_err(), "too many covers");
    assert!(ok("locked", 0, "").is_err(), "no mark");
    assert!(ok("locked", 0, &"x".repeat(65)).is_err(), "a mark too long");
}

/// An older build (before 0a) reads the op as unknown: its pull stops
/// there ("update needed") and goes on once updated.
#[test]
fn an_older_build_doesnt_read_the_op() {
    let conn = crate::open_in_memory().unwrap();
    let json = set_ai_level_in(&conn, "n", AiLevel::Locked).unwrap().to_json();
    let older: Vec<&str> = KNOWN_TYPES.iter().copied().filter(|t| *t != "NoteAiAccessSet").collect();
    assert_eq!(Change::parse_reading(&json, &older), Parsed::Unknown("NoteAiAccessSet".into()));
    assert!(matches!(Change::parse(&json), Parsed::Known(_)));
}

/// A failure part-way through setting a level changes nothing.
#[test]
fn a_set_that_fails_changes_nothing() {
    let conn = crate::open_in_memory().unwrap();
    set_ai_level_in(&conn, "n", AiLevel::Locked).unwrap();
    let logged = || conn.query_row("SELECT count(*) FROM pending_changes", [], |r| r.get::<_, i64>(0)).unwrap();
    let before = logged();
    // It fails at the new mark, after its change was logged.
    conn.execute_batch("CREATE TRIGGER no_more BEFORE INSERT ON ai_marks BEGIN SELECT RAISE(ABORT, 'full'); END;").unwrap();
    assert!(set_ai_level_in(&conn, "n", AiLevel::None).is_err());
    assert_eq!(ai_level_in(&conn, "n").unwrap(), AiLevel::Locked);
    assert_eq!(logged(), before, "no change logged for a level not set");
}

/// A change about note X never covers a mark of note Y, whichever comes
/// first: a lock rests on no device being well-behaved.
#[test]
fn a_cover_for_another_note_never_opens_a_lock() {
    let a = crate::open_in_memory().unwrap();
    let lock = set_ai_level_in(&a, "y", AiLevel::Locked).unwrap();
    let mark = op_of(&lock).1;
    let rogue = |c: &Connection| apply_ai_access_in(c, "x", "rogue", AiLevel::None, std::slice::from_ref(&mark), "9.0.z").unwrap();
    // The lock here first, then the cover.
    rogue(&a);
    assert_eq!(ai_level_in(&a, "y").unwrap(), AiLevel::Locked);
    // The cover first, then the lock.
    let b = crate::open_in_memory().unwrap();
    rogue(&b);
    apply(&b, &lock);
    apply(&b, &lock);
    assert_eq!(ai_level_in(&b, "y").unwrap(), AiLevel::Locked);
    assert_eq!(ai_level_in(&b, "x").unwrap(), AiLevel::None);
}

fn logged(conn: &Connection) -> i64 {
    conn.query_row("SELECT count(*) FROM pending_changes WHERE kind = 'ai_access'", [], |r| r.get(0)).unwrap()
}

fn uids(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

/// §4: the lists move once, a note in both ends locked, a uid with no
/// note moves too; a rerun changes nothing.
#[test]
fn the_lists_move_once() {
    let conn = crate::open_in_memory().unwrap();
    assert!(!moved_in(&conn).unwrap());
    let (locked, hands_off) = (uids(&["a", "both", "gone"]), uids(&["h", "both"]));
    assert_eq!(move_from_lists_in(&conn, &locked, &hands_off), Ok(None), "in memory: no backup");
    assert!(moved_in(&conn).unwrap());
    assert_eq!(notes_at_in(&conn, AiLevel::Locked).unwrap(), uids(&["a", "both", "gone"]));
    assert_eq!(notes_at_in(&conn, AiLevel::HandsOff).unwrap(), uids(&["h"]));
    let n = logged(&conn);
    assert_eq!(n, 5, "one change per mark: h, both (hands-off), then a, both, gone");
    assert_eq!(move_from_lists_in(&conn, &uids(&["x"]), &[]), Ok(None));
    assert_eq!(logged(&conn), n, "again: nothing");
    assert_eq!(ai_level_in(&conn, "x").unwrap(), AiLevel::None);
}

#[test]
fn a_move_that_fails_part_way_changes_nothing() {
    let conn = crate::open_in_memory().unwrap();
    FAIL_MID_MOVE.with(|f| f.set(true));
    let r = move_from_lists_in(&conn, &uids(&["a", "b"]), &[]);
    FAIL_MID_MOVE.with(|f| f.set(false));
    assert!(r.is_err());
    assert!(!moved_in(&conn).unwrap());
    assert_eq!(logged(&conn), 0);
    assert!(notes_at_in(&conn, AiLevel::Locked).unwrap().is_empty());
    move_from_lists_in(&conn, &uids(&["a", "b"]), &[]).unwrap();
    assert_eq!(notes_at_in(&conn, AiLevel::Locked).unwrap(), uids(&["a", "b"]));
}

/// On disk: a backup first, checked; a damaged one is removed and nothing
/// moves.
#[test]
fn a_library_on_disk_is_backed_up_first() {
    let dir = std::env::temp_dir().join(format!("lskills-ai-move-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let db = dir.join("library.db");
    let conn = crate::open_at(&db).unwrap();
    let backups = || std::fs::read_dir(&dir).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().contains(".pre-ai-marks-")).count();
    DAMAGED_BACKUP.with(|f| f.set(true));
    let r = move_from_lists_in(&conn, &uids(&["a"]), &[]);
    DAMAGED_BACKUP.with(|f| f.set(false));
    assert!(r.unwrap_err().contains("didn't pass its check and was removed"));
    assert_eq!((backups(), moved_in(&conn).unwrap(), logged(&conn)), (0, false, 0));
    let b = move_from_lists_in(&conn, &uids(&["a"]), &[]).unwrap().expect("a backup");
    assert!(b.exists());
    assert_eq!((backups(), moved_in(&conn).unwrap()), (1, true));
    assert_eq!(move_from_lists_in(&conn, &uids(&["a"]), &[]), Ok(None), "no second backup");
    drop(conn);
    let _ = std::fs::remove_dir_all(&dir);
}

/// An entry that can't be a note uid (empty, over 64 bytes, as an old
/// hand-edited list might hold) is skipped, not a failure: the good ones
/// move, and the next launch makes no second backup.
#[test]
fn an_entry_that_cant_be_a_uid_is_skipped_and_the_move_completes() {
    let dir = std::env::temp_dir().join(format!("lskills-ai-move-bad-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let conn = crate::open_at(&dir.join("library.db")).unwrap();
    let backups = || std::fs::read_dir(&dir).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().contains(".pre-ai-marks-")).count();
    let long = "x".repeat(65);
    let locked = uids(&["good", &long, "", "good"]);
    let moved = move_from_lists_in(&conn, &locked, &uids(&[""]));
    assert!(moved.is_ok(), "{moved:?}");
    assert_eq!(notes_at_in(&conn, AiLevel::Locked).unwrap(), uids(&["good"]));
    assert_eq!(logged(&conn), 1, "once, the duplicate too");
    assert_eq!(skipped_in_move(&locked, &uids(&[""])), 4, "the long one, two empty, one repeat");
    assert_eq!(move_from_lists_in(&conn, &locked, &[]), Ok(None));
    assert_eq!(backups(), 1, "no second backup");
    drop(conn);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A note row with `uid`, under the note with id `parent`; returns its id.
fn card(conn: &Connection, uid: &str, parent: Option<i64>) -> i64 {
    conn.execute("INSERT INTO cards (parent, created_at, modified_at, uid) VALUES (?, 0, 0, ?)", params![parent, uid]).unwrap();
    conn.last_insert_rowid()
}

/// The read rule (§3, the researcher, 2026-12-22): a note with no marks
/// of its own reads as locked when its parent does, all the way up; and
/// every reader goes through it. Since lock-holds-below.md (2026-12-23)
/// Hands Off holds what's under it too: "beside" reads Hands Off (it read
/// open before, when only a lock was inherited).
#[test]
fn a_note_with_no_marks_reads_as_its_parent_all_the_way_up() {
    let conn = crate::open_in_memory().unwrap();
    let top = card(&conn, "top", None);
    let mid = card(&conn, "mid", Some(top));
    card(&conn, "low", Some(mid));
    let other = card(&conn, "other", None);
    card(&conn, "beside", Some(other));
    assert_eq!(ai_level_in(&conn, "low").unwrap(), AiLevel::None, "nothing locked: open");
    set_ai_level_in(&conn, "top", AiLevel::Locked).unwrap();
    set_ai_level_in(&conn, "other", AiLevel::HandsOff).unwrap();
    assert_eq!((ai_level_in(&conn, "mid").unwrap(), ai_level_in(&conn, "low").unwrap()), (AiLevel::Locked, AiLevel::Locked));
    assert_eq!(ai_level_in(&conn, "beside").unwrap(), AiLevel::HandsOff, "Hands Off holds what's under it");
    assert_eq!(notes_at_in(&conn, AiLevel::Locked).unwrap(), ["low", "mid", "top"]);
    assert_eq!(notes_at_in(&conn, AiLevel::HandsOff).unwrap(), ["beside", "other"]);
    assert_eq!(conn.query_row("SELECT count(*) FROM ai_marks", [], |r| r.get::<_, i64>(0)).unwrap(), 2, "reading writes nothing");
    // A mark set on a note no row holds yet still counts.
    set_ai_level_in(&conn, "not-here-yet", AiLevel::Locked).unwrap();
    assert!(notes_at_in(&conn, AiLevel::Locked).unwrap().contains(&"not-here-yet".to_string()));
}

/// An unlock is marks of its own: the lock it covers is covered and the
/// unlock's mark is level 0, so no live lock is left. Since a lock holds
/// everything under it (lock-holds-below.md, his "yes", 2026-12-23), the
/// note and what's under it read Locked while the note above is locked,
/// and open again once it isn't (this test read them open before).
#[test]
fn an_unlock_under_a_lock_is_the_notes_own() {
    let conn = crate::open_in_memory().unwrap();
    let top = card(&conn, "top", None);
    let mid = card(&conn, "mid", Some(top));
    card(&conn, "low", Some(mid));
    set_ai_level_in(&conn, "top", AiLevel::Locked).unwrap();
    set_ai_level_in(&conn, "mid", AiLevel::Locked).unwrap();
    set_ai_level_in(&conn, "mid", AiLevel::None).unwrap();
    let live: i64 = conn.query_row("SELECT count(*) FROM ai_marks WHERE note_uid = 'mid' AND level > 0 AND covered_by IS NULL", [], |r| r.get(0)).unwrap();
    assert_eq!(live, 0, "only the covered lock and the unlock");
    assert_eq!((ai_level_in(&conn, "mid").unwrap(), ai_level_in(&conn, "low").unwrap()), (AiLevel::Locked, AiLevel::Locked), "held by top");
    set_ai_level_in(&conn, "top", AiLevel::None).unwrap();
    assert_eq!((ai_level_in(&conn, "mid").unwrap(), ai_level_in(&conn, "low").unwrap()), (AiLevel::None, AiLevel::None));
}

/// A cover's placeholder alone (no level) isn't a mark of the note's
/// own: under a lock, the note still reads as locked (the reviewer,
/// 2026-12-22). Its coverer, when it lands, is: an unlock of its own.
/// Since a lock holds everything under it (lock-holds-below.md) that
/// unlock doesn't open it while top is locked (it read open before); once
/// top's lock goes, it's open.
#[test]
fn a_placeholder_alone_isnt_a_mark_of_its_own() {
    let conn = crate::open_in_memory().unwrap();
    let top = card(&conn, "top", None);
    card(&conn, "child", Some(top));
    set_ai_level_in(&conn, "top", AiLevel::Locked).unwrap();
    conn.execute("INSERT INTO ai_marks(mark_uid, note_uid, covered_by) VALUES ('m-early', 'child', 'm-later')", []).unwrap();
    assert_eq!(ai_level_in(&conn, "child").unwrap(), AiLevel::Locked);
    apply_ai_access_in(&conn, "child", "m-later", AiLevel::None, &["m-early".to_string()], "9").unwrap();
    assert_eq!(levels_in(&conn).unwrap().own("child"), Some(AiLevel::None), "its unlock landed, its own");
    assert_eq!(ai_level_in(&conn, "child").unwrap(), AiLevel::Locked, "held by top");
    set_ai_level_in(&conn, "top", AiLevel::None).unwrap();
    assert_eq!(ai_level_in(&conn, "child").unwrap(), AiLevel::None);
}

/// What can't be followed reads as locked: a parent that's missing, or a
/// loop. A top-level note with no marks is open.
#[test]
fn a_missing_parent_or_a_loop_reads_as_locked() {
    let conn = crate::open_in_memory().unwrap();
    card(&conn, "orphan", Some(9999));
    let a = card(&conn, "a", None);
    let b = card(&conn, "b", Some(a));
    conn.execute("UPDATE cards SET parent = ? WHERE id = ?", [b, a]).unwrap();
    card(&conn, "top", None);
    assert_eq!(ai_level_in(&conn, "orphan").unwrap(), AiLevel::Locked);
    assert_eq!((ai_level_in(&conn, "a").unwrap(), ai_level_in(&conn, "b").unwrap()), (AiLevel::Locked, AiLevel::Locked));
    assert_eq!(ai_level_in(&conn, "top").unwrap(), AiLevel::None);
}

/// Marks it can't read are an error, not "open".
#[test]
fn unreadable_marks_are_an_error() {
    let conn = crate::open_in_memory().unwrap();
    card(&conn, "n", None);
    conn.execute_batch("DROP TABLE ai_marks; CREATE TABLE ai_marks (x);").unwrap();
    assert!(ai_level_in(&conn, "n").is_err());
    assert!(notes_at_in(&conn, AiLevel::Locked).is_err());
}

/// The move writes what it wrote: the notes under a lock that aren't
/// locked themselves get an unlock of their own. Since a lock holds
/// everything under it (lock-holds-below.md, 2026-12-23), those unlocks
/// no longer open anything: mid, low and the hands-off note read Locked
/// while top is locked (they read open, and Hands Off, before). A note
/// made under the lock afterwards reads as locked.
#[test]
fn the_move_keeps_the_notes_under_a_lock_as_they_were() {
    let conn = crate::open_in_memory().unwrap();
    let top = card(&conn, "top", None);
    let mid = card(&conn, "mid", Some(top));
    card(&conn, "low", Some(mid));
    card(&conn, "also-locked", Some(top));
    card(&conn, "hands", Some(top));
    card(&conn, "elsewhere", None);
    move_from_lists_in(&conn, &uids(&["top", "also-locked"]), &uids(&["hands"])).unwrap();
    let level = |u: &str| ai_level_in(&conn, u).unwrap();
    assert_eq!((level("top"), level("also-locked"), level("hands")), (AiLevel::Locked, AiLevel::Locked, AiLevel::Locked));
    assert_eq!((level("mid"), level("low"), level("elsewhere")), (AiLevel::Locked, AiLevel::Locked, AiLevel::None));
    assert_eq!(logged(&conn), 3 + 2, "the three moved, an unlock each for mid and low, none for elsewhere");
    card(&conn, "later", Some(top));
    assert_eq!(level("later"), AiLevel::Locked);
}

/// Nothing under a lock: the move writes only the lists' marks.
#[test]
fn the_move_with_nothing_under_a_lock_writes_only_the_lists() {
    let conn = crate::open_in_memory().unwrap();
    card(&conn, "top", None);
    card(&conn, "other", None);
    move_from_lists_in(&conn, &uids(&["top"]), &[]).unwrap();
    assert_eq!(logged(&conn), 1);
}

/// A list entry that matches no note here (his one `ai.locked` entry,
/// coordination's count on a copy, 2026-12-22): the move doesn't fail and
/// doesn't attach it to another note; it carries it as a mark for that
/// uid, inert until such a note arrives (it may be on a device that
/// hasn't synced yet), and locked once it does.
#[test]
fn a_list_entry_with_no_note_is_carried_inert() {
    let conn = crate::open_in_memory().unwrap();
    card(&conn, "here", None);
    move_from_lists_in(&conn, &uids(&["not-here"]), &[]).unwrap();
    assert_eq!(ai_level_in(&conn, "here").unwrap(), AiLevel::None);
    assert_eq!(notes_at_in(&conn, AiLevel::Locked).unwrap(), uids(&["not-here"]));
    assert_eq!(logged(&conn), 1, "the mark, and no unlock for anything");
    card(&conn, "not-here", None);
    assert_eq!(ai_level_in(&conn, "not-here").unwrap(), AiLevel::Locked);
}

/// A note under a lock whose uid no mark can carry (over 64 bytes): the
/// move still goes through, once, and that note reads as locked. "fine"
/// gets its unlock as before, but since a lock holds everything under it
/// (lock-holds-below.md) it reads Locked while top is (it read open).
#[test]
fn the_move_skips_a_uid_no_mark_can_carry() {
    let conn = crate::open_in_memory().unwrap();
    let top = card(&conn, "top", None);
    let long = "x".repeat(AI_MARK_MAX + 1);
    card(&conn, &long, Some(top));
    card(&conn, "fine", Some(top));
    set_ai_level_in(&conn, "top", AiLevel::Locked).unwrap();
    assert_eq!(unmarkable_in(&conn).unwrap(), 1, "counted for the launch line");
    move_from_lists_in(&conn, &uids(&["top"]), &[]).unwrap();
    assert!(moved_in(&conn).unwrap());
    assert_eq!((ai_level_in(&conn, &long).unwrap(), ai_level_in(&conn, "fine").unwrap()), (AiLevel::Locked, AiLevel::Locked));
    assert_eq!(levels_in(&conn).unwrap().own("fine"), Some(AiLevel::None), "its unlock was written");
}

// ---- What an unlock puts back (unlock-restores-hands-off.md) ----

/// A mark made up by hand, for shapes the app never writes.
fn mark(conn: &Connection, uid: &str, note: &str, level: Option<AiLevel>, covered_by: Option<&str>) {
    conn.execute(
        "INSERT INTO ai_marks(mark_uid, note_uid, level, hlc, covered_by) VALUES (?1, ?2, ?3, '', ?4)",
        params![uid, note, level.map(|l| l.rank()), covered_by],
    )
    .unwrap();
}

/// Hands Off, then locked: Hands Off again. Locked straight from open:
/// open. Locked twice over a Hands Off: still Hands Off.
#[test]
fn an_unlock_puts_back_what_was_there_before_the_lock() {
    let conn = crate::open_in_memory().unwrap();
    for n in ["ho", "open", "twice", "let-edit"] {
        card(&conn, n, None);
    }
    set_ai_level_in(&conn, "ho", AiLevel::HandsOff).unwrap();
    set_ai_level_in(&conn, "ho", AiLevel::Locked).unwrap();
    assert_eq!(restored_level_in(&conn, "ho").unwrap(), AiLevel::HandsOff);
    set_ai_level_in(&conn, "open", AiLevel::Locked).unwrap();
    assert_eq!(restored_level_in(&conn, "open").unwrap(), AiLevel::None);
    set_ai_level_in(&conn, "twice", AiLevel::HandsOff).unwrap();
    set_ai_level_in(&conn, "twice", AiLevel::Locked).unwrap();
    conn.execute("UPDATE ai_marks SET covered_by = NULL WHERE note_uid = 'twice' AND level = 2", []).unwrap();
    set_ai_level_in(&conn, "twice", AiLevel::Locked).unwrap();
    assert_eq!(restored_level_in(&conn, "twice").unwrap(), AiLevel::HandsOff, "through the earlier lock");
    // Hands Off, then "Let AI Edit", then locked: open, as just before.
    set_ai_level_in(&conn, "let-edit", AiLevel::HandsOff).unwrap();
    set_ai_level_in(&conn, "let-edit", AiLevel::None).unwrap();
    set_ai_level_in(&conn, "let-edit", AiLevel::Locked).unwrap();
    assert_eq!(restored_level_in(&conn, "let-edit").unwrap(), AiLevel::None);
}

/// Locked only because its parent is: open, as today.
#[test]
fn a_note_locked_only_from_above_comes_back_open() {
    let conn = crate::open_in_memory().unwrap();
    let top = card(&conn, "top", None);
    card(&conn, "child", Some(top));
    set_ai_level_in(&conn, "top", AiLevel::Locked).unwrap();
    assert_eq!(restored_level_in(&conn, "child").unwrap(), AiLevel::None);
}

/// Hands Off set elsewhere as the lock was made here (neither saw the
/// other): Hands Off.
#[test]
fn a_hands_off_beside_the_lock_comes_back() {
    let conn = crate::open_in_memory().unwrap();
    card(&conn, "n", None);
    mark(&conn, "m-lock", "n", Some(AiLevel::Locked), None);
    mark(&conn, "m-ho", "n", Some(AiLevel::HandsOff), None);
    assert_eq!(ai_level_in(&conn, "n").unwrap(), AiLevel::Locked);
    assert_eq!(restored_level_in(&conn, "n").unwrap(), AiLevel::HandsOff);
}

/// Covers that loop (made up: the app never writes them) end the walk.
#[test]
fn covers_that_loop_end_the_walk() {
    let conn = crate::open_in_memory().unwrap();
    card(&conn, "n", None);
    mark(&conn, "m0", "n", Some(AiLevel::Locked), None);
    mark(&conn, "m1", "n", Some(AiLevel::Locked), Some("m0"));
    mark(&conn, "m2", "n", Some(AiLevel::Locked), Some("m1"));
    conn.execute("UPDATE ai_marks SET covered_by = 'm2' WHERE mark_uid = 'm1'", []).unwrap();
    mark(&conn, "m3", "n", Some(AiLevel::Locked), Some("m3"));
    assert_eq!(restored_level_in(&conn, "n").unwrap(), AiLevel::None);
    // And with a Hands Off in reach, it's found.
    mark(&conn, "m4", "n", Some(AiLevel::HandsOff), Some("m0"));
    assert_eq!(restored_level_in(&conn, "n").unwrap(), AiLevel::HandsOff);
}

// A lock or Hands Off holds everything under it (lock-holds-below.md):
// walk up from the note, the note included; any own Locked → Locked,
// else any own Hands Off → Hands Off, else the note's own level.

/// P ▸ C ▸ G, top-level P.
fn three(conn: &Connection) {
    let p = card(conn, "P", None);
    let c = card(conn, "C", Some(p));
    card(conn, "G", Some(c));
}

fn read(conn: &Connection, u: &str) -> AiLevel {
    ai_level_in(conn, u).unwrap()
}

/// 1. An own unlock under a lock: Locked; the lock above gone: open.
#[test]
fn an_own_unlock_under_a_lock_reads_locked() {
    let conn = crate::open_in_memory().unwrap();
    three(&conn);
    set_ai_level_in(&conn, "C", AiLevel::Locked).unwrap();
    set_ai_level_in(&conn, "C", AiLevel::None).unwrap();
    set_ai_level_in(&conn, "P", AiLevel::Locked).unwrap();
    assert_eq!(read(&conn, "C"), AiLevel::Locked);
    assert!(notes_at_in(&conn, AiLevel::Locked).unwrap().contains(&"C".to_string()), "Neovim's Claude reads it so (test 8)");
    set_ai_level_in(&conn, "P", AiLevel::None).unwrap();
    assert_eq!(read(&conn, "C"), AiLevel::None);
}

/// 2. An own Hands Off under a lock: Locked; the lock gone: Hands Off.
#[test]
fn an_own_hands_off_under_a_lock_reads_locked() {
    let conn = crate::open_in_memory().unwrap();
    three(&conn);
    set_ai_level_in(&conn, "C", AiLevel::HandsOff).unwrap();
    set_ai_level_in(&conn, "P", AiLevel::Locked).unwrap();
    assert_eq!(read(&conn, "C"), AiLevel::Locked);
    set_ai_level_in(&conn, "P", AiLevel::None).unwrap();
    assert_eq!(read(&conn, "C"), AiLevel::HandsOff);
}

/// 5. A grandchild with no marks below a child with an unlock: Locked.
#[test]
fn a_grandchild_below_a_marked_child_reads_locked() {
    let conn = crate::open_in_memory().unwrap();
    three(&conn);
    set_ai_level_in(&conn, "C", AiLevel::Locked).unwrap();
    set_ai_level_in(&conn, "C", AiLevel::None).unwrap();
    set_ai_level_in(&conn, "P", AiLevel::Locked).unwrap();
    assert_eq!(read(&conn, "G"), AiLevel::Locked);
}

/// 13. Hands Off above, nothing below: the child and grandchild read
/// Hands Off; the mark gone: open.
#[test]
fn hands_off_above_holds_what_is_under_it() {
    let conn = crate::open_in_memory().unwrap();
    three(&conn);
    set_ai_level_in(&conn, "P", AiLevel::HandsOff).unwrap();
    assert_eq!((read(&conn, "C"), read(&conn, "G")), (AiLevel::HandsOff, AiLevel::HandsOff));
    assert_eq!(notes_at_in(&conn, AiLevel::HandsOff).unwrap(), ["C", "G", "P"]);
    set_ai_level_in(&conn, "P", AiLevel::None).unwrap();
    assert_eq!((read(&conn, "C"), read(&conn, "G")), (AiLevel::None, AiLevel::None));
}

/// 14. Hands Off above, an own unlock on the child: Hands Off; the mark
/// above gone: open (its own mark again).
#[test]
fn hands_off_above_beats_an_own_unlock() {
    let conn = crate::open_in_memory().unwrap();
    three(&conn);
    set_ai_level_in(&conn, "C", AiLevel::Locked).unwrap();
    set_ai_level_in(&conn, "C", AiLevel::None).unwrap();
    set_ai_level_in(&conn, "P", AiLevel::HandsOff).unwrap();
    assert_eq!(read(&conn, "C"), AiLevel::HandsOff);
    set_ai_level_in(&conn, "P", AiLevel::None).unwrap();
    assert_eq!(read(&conn, "C"), AiLevel::None);
}

/// 15. Hands Off above, Locked on the child: the child and all under it
/// Locked, a grandchild with its own Hands Off too.
#[test]
fn a_lock_below_hands_off_holds_its_own_branch() {
    let conn = crate::open_in_memory().unwrap();
    three(&conn);
    set_ai_level_in(&conn, "P", AiLevel::HandsOff).unwrap();
    set_ai_level_in(&conn, "C", AiLevel::Locked).unwrap();
    set_ai_level_in(&conn, "G", AiLevel::HandsOff).unwrap();
    assert_eq!((read(&conn, "P"), read(&conn, "C"), read(&conn, "G")), (AiLevel::HandsOff, AiLevel::Locked, AiLevel::Locked));
}

/// 16. Locked above, Hands Off between, nothing on the note: Locked.
#[test]
fn a_lock_above_hands_off_reads_locked() {
    let conn = crate::open_in_memory().unwrap();
    three(&conn);
    set_ai_level_in(&conn, "P", AiLevel::Locked).unwrap();
    set_ai_level_in(&conn, "C", AiLevel::HandsOff).unwrap();
    assert_eq!((read(&conn, "C"), read(&conn, "G")), (AiLevel::Locked, AiLevel::Locked));
}

/// The old rule, kept for the first launch's check: a note's own mark
/// stops the walk; only a lock carries down.
#[test]
fn the_old_rule_reads_as_it_did() {
    let conn = crate::open_in_memory().unwrap();
    three(&conn);
    set_ai_level_in(&conn, "C", AiLevel::HandsOff).unwrap();
    set_ai_level_in(&conn, "P", AiLevel::Locked).unwrap();
    let l = levels_in(&conn).unwrap();
    assert_eq!((l.of_before("C"), l.of_before("G")), (AiLevel::HandsOff, AiLevel::None));
    assert_eq!((l.of("C"), l.of("G")), (AiLevel::Locked, AiLevel::Locked));
}

/// Do 3's check: a note opened under a lock reads Locked now, and is
/// named; a note newly Hands Off, or locked by both rules, isn't.
#[test]
fn newly_locked_names_only_what_reads_locked_for_the_first_time() {
    let conn = crate::open_in_memory().unwrap();
    let top = card(&conn, "top", None);
    card(&conn, "opened", Some(top));
    card(&conn, "bare", Some(top));
    let shy = card(&conn, "shy", None);
    card(&conn, "beside", Some(shy));
    set_ai_level_in(&conn, "top", AiLevel::Locked).unwrap();
    set_ai_level_in(&conn, "opened", AiLevel::None).unwrap();
    set_ai_level_in(&conn, "shy", AiLevel::HandsOff).unwrap();
    assert_eq!(newly_locked(&levels_in(&conn).unwrap()), ["opened"]);
    set_ai_level_in(&conn, "top", AiLevel::None).unwrap();
    assert!(newly_locked(&levels_in(&conn).unwrap()).is_empty(), "nothing changes");
}

/// A mark with a rank this build doesn't know (a newer version's).
fn newer_mark(conn: &Connection, uid: &str, mark: &str) {
    conn.execute("INSERT INTO ai_marks(mark_uid, note_uid, level, hlc) VALUES (?, ?, 3, '')", [mark, uid]).unwrap();
}

/// Rank 3 alone reads Locked, never open, and so does what's under it.
#[test]
fn a_rank_this_build_doesnt_know_reads_locked() {
    let conn = crate::open_in_memory().unwrap();
    let top = card(&conn, "top", None);
    card(&conn, "under", Some(top));
    newer_mark(&conn, "top", "m-newer");
    assert_eq!(own_level_in(&conn, "top").unwrap(), AiLevel::Locked);
    assert_eq!((ai_level_in(&conn, "top").unwrap(), ai_level_in(&conn, "under").unwrap()), (AiLevel::Locked, AiLevel::Locked));
    assert!(newer_mark_in(&conn, "top").unwrap() && !newer_mark_in(&conn, "under").unwrap());
}

/// Rank 3 beside a lock, and beside an unlock: Locked either way.
#[test]
fn a_rank_this_build_doesnt_know_never_hides_a_lock() {
    let conn = crate::open_in_memory().unwrap();
    card(&conn, "n", None);
    set_ai_level_in(&conn, "n", AiLevel::Locked).unwrap();
    newer_mark(&conn, "n", "m-newer");
    assert_eq!(ai_level_in(&conn, "n").unwrap(), AiLevel::Locked);
    card(&conn, "m", None);
    set_ai_level_in(&conn, "m", AiLevel::None).unwrap();
    conn.execute("INSERT INTO ai_marks(mark_uid, note_uid, level, hlc) VALUES ('m-neg', 'm', -1, '')", []).unwrap();
    assert_eq!(ai_level_in(&conn, "m").unwrap(), AiLevel::Locked, "below 0 too");
}

/// After a start over every held mark the hub's log didn't show goes
/// again, with its covers and its own clock, marked restated; one the log
/// showed doesn't (a repeat makes nothing new); one the hub would refuse (a mark uid
/// longer than `AI_MARK_MAX`) is left out and counted, not raised, so
/// the start over still finishes.
#[test]
fn a_start_over_sends_every_mark_again_and_counts_one_it_cannot() {
    let conn = crate::open_in_memory().unwrap();
    let hands_off = set_ai_level_in(&conn, "n", AiLevel::HandsOff).unwrap();
    let lock = set_ai_level_in(&conn, "n", AiLevel::Locked).unwrap();
    let too_long = "m".repeat(AI_MARK_MAX + 1);
    conn.execute("INSERT INTO ai_marks(mark_uid, note_uid, level, hlc) VALUES (?, 'other', 2, 'h')", [&too_long]).unwrap();
    conn.execute("DELETE FROM pending_changes", []).unwrap();
    let (_, seen_mark, _, _) = op_of(&hands_off);
    conn.execute("INSERT INTO restate_marks(mark_uid) VALUES (?)", [&seen_mark]).unwrap();

    assert_eq!(restate_in(&conn).unwrap(), (1, 1), "the lock went, the one the hub refuses was left out");
    let sent: Vec<(String, String)> = conn
        .prepare("SELECT hlc, payload FROM pending_changes WHERE kind = 'ai_access' AND change_id IN (SELECT change_id FROM restated) ORDER BY rowid")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(sent.len(), 1, "the lock only, restated: the log showed the Hands Off");
    let ops: Vec<_> = sent.iter().map(|(_, p)| op_of(&Change::from_json(p).unwrap())).collect();
    let (_, mark, level, covers) = &ops[0];
    let (_, lock_mark, _, lock_covers) = op_of(&lock);
    assert_eq!((mark, *level, covers), (&lock_mark, AiLevel::Locked, &lock_covers), "the lock with what it covers");
    assert_eq!(sent[0].0, lock.hlc, "at its own clock");
    assert!(!sent.iter().any(|(_, p)| p.contains(&too_long)), "the one the hub would refuse isn't queued");
}

/// A lock covering 1,500 marks went in two ops; the restored log kept only
/// the first (its 1,000 covers). After a start over the lock goes again
/// with the 500 covers the log lacked, in one op, and not the 1,000 it
/// showed: so an unlock on any device can still put each Hands Off back.
#[test]
fn a_start_over_sends_again_only_the_covers_the_log_lacked() {
    let conn = crate::open_in_memory().unwrap();
    conn.execute("INSERT INTO ai_marks(mark_uid, note_uid, level, hlc) VALUES ('lock', 'n', 2, 'h2')", []).unwrap();
    let covered: Vec<String> = (0..1500).map(|i| format!("c{i:04}")).collect();
    for m in &covered {
        conn.execute("INSERT INTO ai_marks(mark_uid, note_uid, level, hlc, covered_by) VALUES (?, 'n', 1, 'h1', 'lock')", [m]).unwrap();
        conn.execute("INSERT INTO restate_marks(mark_uid) VALUES (?)", [m]).unwrap();
    }
    conn.execute("INSERT INTO restate_marks(mark_uid) VALUES ('lock')", []).unwrap();
    for m in &covered[..1000] {
        conn.execute("INSERT INTO restate_covers(mark_uid, covered_by) VALUES (?, 'lock')", [m]).unwrap();
    }
    // The log showing a cover by another mark doesn't count for this one.
    conn.execute("INSERT INTO restate_covers(mark_uid, covered_by) VALUES (?, 'other')", [&covered[1000]]).unwrap();
    conn.execute("DELETE FROM pending_changes", []).unwrap();

    assert_eq!(restate_in(&conn).unwrap(), (1, 0), "the lock goes again; the Hands Offs, all seen, don't");
    let payloads: Vec<String> =
        conn.prepare("SELECT payload FROM pending_changes WHERE kind = 'ai_access' ORDER BY rowid").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
    assert_eq!(payloads.len(), 1, "one op: 500 covers fit in one");
    let (_, mark, level, covers) = op_of(&Change::from_json(&payloads[0]).unwrap());
    assert_eq!((mark.as_str(), level), ("lock", AiLevel::Locked));
    assert_eq!(covers, covered[1000..].to_vec(), "only the 500 the log lacked");

    // Run again with those in the log too: nothing more.
    for m in &covered[1000..] {
        conn.execute("INSERT INTO restate_covers(mark_uid, covered_by) VALUES (?, 'lock')", [m]).unwrap();
    }
    conn.execute("DELETE FROM pending_changes", []).unwrap();
    assert_eq!(restate_in(&conn).unwrap(), (0, 0), "all shown: nothing goes");
}

/// A library from an earlier build has `restate_covers` with one column:
/// opening it again makes it with both, so a start over's re-send runs.
#[test]
fn a_one_column_restate_covers_from_an_earlier_build_is_made_again() {
    let conn = crate::open_in_memory().unwrap();
    conn.execute_batch("DROP TABLE restate_covers; CREATE TABLE restate_covers (mark_uid TEXT PRIMARY KEY); INSERT INTO restate_covers VALUES ('x');").unwrap();
    log::sync_schema(&conn).unwrap();
    let cols: i64 = conn.query_row("SELECT count(*) FROM pragma_table_info('restate_covers')", [], |r| r.get(0)).unwrap();
    assert_eq!(cols, 2, "made again with both columns");
    log::sync_schema(&conn).unwrap();
    conn.execute("INSERT INTO ai_marks(mark_uid, note_uid, level, hlc) VALUES ('lock', 'n', 2, 'h2')", []).unwrap();
    conn.execute("INSERT INTO ai_marks(mark_uid, note_uid, level, hlc, covered_by) VALUES ('c', 'n', 1, 'h1', 'lock')", []).unwrap();
    conn.execute("INSERT INTO restate_marks(mark_uid) VALUES ('lock')", []).unwrap();
    conn.execute("INSERT INTO restate_covers(mark_uid, covered_by) VALUES ('c', 'other')", []).unwrap();
    conn.execute("DELETE FROM pending_changes", []).unwrap();
    assert_eq!(restate_in(&conn).unwrap(), (2, 0), "the start over's re-send runs: c whole, and the lock with its cover");
}
