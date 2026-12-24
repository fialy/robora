//! 0a §3: a note under a locked one is locked from the AI too, made here
//! by the engine (§8.4), or arriving from an older build.

use super::*;
use crate::blocks_tests::{engine, pair};
use learning_skills_store::ai_marks::{AiLevel, ai_level_in, set_ai_level_in};

fn level(e: &Engine, uid: &str) -> AiLevel {
    e.with(|s| Ok(ai_level_in(&s.conn, uid)?)).unwrap()
}

fn set(e: &Engine, uid: &str, l: AiLevel) {
    e.with(|s| Ok(set_ai_level_in(&s.conn, uid, l).map(drop)?)).unwrap();
}

fn ai_changes(e: &Engine) -> i64 {
    e.with(|s| Ok(s.conn.query_row("SELECT count(*) FROM pending_changes WHERE kind = 'ai_access'", [], |r| r.get(0))?)).unwrap()
}

#[test]
fn a_note_made_under_a_locked_one_is_locked_and_the_lock_syncs() {
    let e = engine("inherit");
    let parent = e.create_note(None, "SYNC TEST locked".into()).unwrap();
    set(&e, &parent, AiLevel::Locked);
    let n = ai_changes(&e);
    let child = e.create_note(Some(parent.clone()), "SYNC TEST child".into()).unwrap();
    let grandchild = e.create_note(Some(child.clone()), "SYNC TEST grandchild".into()).unwrap();
    assert_eq!((level(&e, &child), level(&e, &grandchild)), (AiLevel::Locked, AiLevel::Locked));
    assert_eq!(ai_changes(&e), n + 2, "each lock goes to the other devices");
    assert!(e.agent().list_notes().unwrap().iter().all(|r| r.uid != child && r.uid != grandchild));
}

/// A new note under an open one is open; under a Hands Off one it reads
/// Hands Off (lock-holds-below.md: Hands Off holds everything under it;
/// before, only a lock did). Neither is a mark: nothing is sent.
#[test]
fn a_new_note_reads_as_the_note_above_and_nothing_is_sent() {
    let e = engine("inherit-not");
    let open = e.create_note(None, "SYNC TEST open".into()).unwrap();
    let hands_off = e.create_note(None, "SYNC TEST hands-off".into()).unwrap();
    set(&e, &hands_off, AiLevel::HandsOff);
    let n = ai_changes(&e);
    let a = e.create_note(Some(open), "SYNC TEST a".into()).unwrap();
    let b = e.create_note(Some(hands_off), "SYNC TEST b".into()).unwrap();
    let top = e.create_note(None, "SYNC TEST top".into()).unwrap();
    assert_eq!([level(&e, &a), level(&e, &b), level(&e, &top)], [AiLevel::None, AiLevel::HandsOff, AiLevel::None]);
    assert_eq!(ai_changes(&e), n, "nothing sent");
}

/// §8.4 by an older build: the Mac's store makes a child under a note the
/// phone has locked, without a lock of its own; once it arrives, the
/// phone locks it, its children too. A note moved under the locked one
/// on the Mac is locked too, with what's under it: a move is no way out
/// from under a lock.
#[test]
fn a_note_arriving_under_a_locked_one_is_locked() {
    let (phone, mac, pt, uid) = pair();
    set(&phone, &uid, AiLevel::Locked);
    let mac_child = {
        let mut lib = read_library(&mac.conn).unwrap();
        let parent: i64 = mac.conn.query_row("SELECT id FROM cards WHERE uid = ?", [&uid], |r| r.get(0)).unwrap();
        let c = lib.create_note("SYNC TEST from the Mac", Some(DocId(parent as u64))).unwrap();
        let g = lib.create_note("SYNC TEST under that", Some(c)).unwrap();
        save_changes_in(&mac.conn, &mut lib, learning_skills_store::now()).unwrap();
        let u = |id: DocId| -> String { mac.conn.query_row("SELECT uid FROM cards WHERE id = ?", [id.0 as i64], |r| r.get(0)).unwrap() };
        (u(c), u(g))
    };
    let moved = mac.create("SYNC TEST moved later", "");
    mac.sync();
    phone.sync_via(&pt, true, 800).unwrap();
    assert_eq!(level(&phone, &mac_child.0), AiLevel::Locked);
    assert_eq!(level(&phone, &mac_child.1), AiLevel::Locked, "its child too");
    assert_eq!(level(&phone, &moved), AiLevel::None);
    let under_moved = {
        let mut lib = read_library(&mac.conn).unwrap();
        let p: i64 = mac.conn.query_row("SELECT id FROM cards WHERE uid = ?", [&moved], |r| r.get(0)).unwrap();
        let c = lib.create_note("SYNC TEST under moved", Some(DocId(p as u64))).unwrap();
        save_changes_in(&mac.conn, &mut lib, learning_skills_store::now()).unwrap();
        let u: String = mac.conn.query_row("SELECT uid FROM cards WHERE id = ?", [c.0 as i64], |r| r.get(0)).unwrap();
        u
    };
    mac.sync();
    phone.sync_via(&pt, true, 800).unwrap();
    assert_eq!(level(&phone, &under_moved), AiLevel::None, "not under a lock yet");
    // Moved under the locked note afterwards, on the Mac: it arrives
    // moved, not new, and is locked, with what's under it.
    {
        let mut lib = read_library(&mac.conn).unwrap();
        let id = |u: &str| -> DocId { DocId(mac.conn.query_row("SELECT id FROM cards WHERE uid = ?", [u], |r| r.get::<_, i64>(0)).unwrap() as u64) };
        assert!(lib.move_doc(id(&moved), Some(id(&uid)), 0));
        save_changes_in(&mac.conn, &mut lib, learning_skills_store::now()).unwrap();
    }
    mac.sync();
    phone.sync_via(&pt, true, 800).unwrap();
    assert_eq!(phone.note(moved.clone()).unwrap().uid, moved);
    assert!(phone.tree().unwrap().iter().any(|r| r.uid == moved && r.parent_uid.as_deref() == Some(uid.as_str())), "it did arrive moved");
    assert_eq!((level(&phone, &moved), level(&phone, &under_moved)), (AiLevel::Locked, AiLevel::Locked));
}

/// The lock is in the note's own save: a failure leaves neither.
#[test]
fn a_lock_that_fails_saves_no_note() {
    let e = engine("inherit-fail");
    let parent = e.create_note(None, "SYNC TEST locked".into()).unwrap();
    set(&e, &parent, AiLevel::Locked);
    let notes = e.tree().unwrap().len();
    e.with(|s| Ok(s.conn.execute_batch("CREATE TRIGGER no_mark BEFORE INSERT ON ai_marks BEGIN SELECT RAISE(ABORT, 'full'); END;")?)).unwrap();
    assert!(e.create_note(Some(parent.clone()), "SYNC TEST child".into()).is_err());
    let stored: i64 = e.with(|s| Ok(s.conn.query_row("SELECT count(*) FROM cards", [], |r| r.get(0))?)).unwrap();
    assert_eq!(stored as usize, notes, "no note saved without its lock");
}

/// Moved here under a locked note (the user's own move): it and what's
/// under it read Locked by the rule alone, and the move writes no mark
/// and sends no lock (moves-write-no-locks.md, his "A", 2026-12-23).
/// Moved out again: it reads by where it is now, open. Before, the move
/// wrote a lock for each and it stayed locked out of the branch.
#[test]
fn a_note_moved_here_under_a_locked_one_reads_locked_and_gets_no_mark() {
    let e = engine("inherit-move");
    let locked = e.create_note(None, "SYNC TEST locked".into()).unwrap();
    set(&e, &locked, AiLevel::Locked);
    let note = e.create_note(None, "SYNC TEST note".into()).unwrap();
    let child = e.create_note(Some(note.clone()), "SYNC TEST its child".into()).unwrap();
    let sent = ai_changes(&e);
    e.move_note(note.clone(), Some(locked.clone()), None).unwrap();
    assert_eq!((level(&e, &note), level(&e, &child)), (AiLevel::Locked, AiLevel::Locked));
    assert_eq!((marks_of(&e, &note), marks_of(&e, &child), ai_changes(&e)), (0, 0, sent), "no mark, nothing sent");
    e.move_note(note.clone(), None, None).unwrap();
    assert_eq!((level(&e, &note), level(&e, &child)), (AiLevel::None, AiLevel::None), "read by its place");
    assert_eq!(ai_changes(&e), sent);
}

/// A note the user opened under a locked one keeps its unlock through
/// later syncs and moves of other notes. Since a lock holds everything
/// under it (lock-holds-below.md, 2026-12-23), it reads Locked while the
/// note above is locked (it read open before), and its unlock comes back
/// when that note opens.
#[test]
fn a_note_opened_under_a_locked_one_is_open_again_when_its_parent_opens() {
    let (phone, mac, pt, uid) = pair();
    set(&phone, &uid, AiLevel::Locked);
    let child = phone.create_note(Some(uid.clone()), "SYNC TEST child".into()).unwrap();
    set(&phone, &child, AiLevel::None);
    let other = phone.create_note(None, "SYNC TEST other".into()).unwrap();
    phone.move_note(other, Some(uid.clone()), None).unwrap();
    mac.rename(&uid, "SYNC TEST renamed on the Mac");
    mac.sync();
    phone.sync_via(&pt, true, 800).unwrap();
    phone.sync_via(&pt, true, 800).unwrap();
    assert_eq!(level(&phone, &child), AiLevel::Locked, "held by its parent");
    set(&phone, &uid, AiLevel::None);
    assert_eq!(level(&phone, &child), AiLevel::None, "its own unlock again");
}

/// lock-holds-below.md test 11: a note with no marks under a Hands Off
/// child of a locked note reads Locked there; moved out, it reads by its
/// new place, open, and the move writes nothing. Before, the move pinned
/// a lock on it (`pinned`) and it came out locked.
#[test]
fn a_note_under_hands_off_under_a_lock_reads_by_its_place_when_moved_out() {
    let e = engine("inherit-hands-off-between");
    let locked = e.create_note(None, "SYNC TEST locked".into()).unwrap();
    let hands = e.create_note(Some(locked.clone()), "SYNC TEST hands off".into()).unwrap();
    let note = e.create_note(Some(hands.clone()), "SYNC TEST note".into()).unwrap();
    set(&e, &hands, AiLevel::HandsOff);
    set(&e, &locked, AiLevel::Locked);
    e.with(|s| Ok(s.conn.execute("DELETE FROM ai_marks WHERE note_uid = ?", [&note]).map(drop)?)).unwrap();
    assert_eq!((level(&e, &note), marks_of(&e, &note)), (AiLevel::Locked, 0));
    let sent = ai_changes(&e);
    e.move_note(note.clone(), None, None).unwrap();
    assert_eq!((level(&e, &note), marks_of(&e, &note), ai_changes(&e)), (AiLevel::None, 0, sent));
}

/// Move `uid` under `parent` (`None`: the top) on the Mac's store.
fn mac_move(mac: &crate::blocks_tests::Mac, uid: &str, parent: Option<&str>) {
    let mut lib = read_library(&mac.conn).unwrap();
    let id = |u: &str| -> DocId { DocId(mac.conn.query_row("SELECT id FROM cards WHERE uid = ?", [u], |r| r.get::<_, i64>(0)).unwrap() as u64) };
    assert!(lib.move_doc(id(uid), parent.map(id), 0));
    save_changes_in(&mac.conn, &mut lib, learning_skills_store::now()).unwrap();
}

/// Reverse case 1: a note moved out from under a locked note, by a sync,
/// keeps its lock; nothing unlocks it but the user.
#[test]
fn a_note_moved_out_by_a_sync_stays_locked() {
    let (phone, mac, pt, uid) = pair();
    set(&phone, &uid, AiLevel::Locked);
    let child = phone.create_note(Some(uid.clone()), "SYNC TEST child".into()).unwrap();
    phone.sync_via(&pt, true, 800).unwrap();
    mac.sync();
    mac_move(&mac, &child, None);
    mac.sync();
    phone.sync_via(&pt, true, 800).unwrap();
    assert!(phone.tree().unwrap().iter().any(|r| r.uid == child && r.parent_uid.is_none()), "it did move out");
    assert_eq!(level(&phone, &child), AiLevel::Locked);
}

/// Test 4, two devices: offline, the phone moves a note under a locked
/// one while the Mac moves it elsewhere. After both sync, both read the
/// same level, by where the moves ended, and neither made a mark. Before,
/// the phone's move wrote a lock, and it ended locked on both.
#[test]
fn moved_in_here_and_out_there_reads_the_same_on_both_with_no_mark() {
    let (phone, mac, pt, uid) = pair();
    let note = phone.create_note(None, "SYNC TEST note".into()).unwrap();
    let other = phone.create_note(None, "SYNC TEST other".into()).unwrap();
    phone.sync_via(&pt, true, 800).unwrap();
    mac.sync();
    set(&phone, &uid, AiLevel::Locked);
    // Offline: the phone moves it in, the Mac moves it elsewhere.
    phone.move_note(note.clone(), Some(uid.clone()), None).unwrap();
    mac_move(&mac, &note, Some(&other));
    for _ in 0..3 {
        phone.sync_via(&ReadsAi(&pt), true, 800).unwrap();
        learning_skills_sync::sync_once(&mac.conn, &ReadsAi(&mac.t)).unwrap();
    }
    let on_mac = learning_skills_store::ai_marks::ai_level_in(&mac.conn, &note).unwrap();
    assert_eq!(level(&phone, &note), on_mac, "the same on both");
    let parent = phone.tree().unwrap().into_iter().find(|r| r.uid == note).unwrap().parent_uid;
    let want = if parent.as_deref() == Some(uid.as_str()) { AiLevel::Locked } else { AiLevel::None };
    assert_eq!(on_mac, want, "by where it ended");
    let mac_marks: i64 = mac.conn.query_row("SELECT count(*) FROM ai_marks WHERE note_uid = ?", [&note], |r| r.get(0)).unwrap();
    assert_eq!((marks_of(&phone, &note), mac_marks), (0, 0));
}

/// A fake hub that says `"ai_access": 1`, so the locks go through it.
struct ReadsAi<'a>(&'a learning_skills_hub::testing::FakeTransport);

impl Transport for ReadsAi<'_> {
    fn reads_ai_access(&self) -> Result<bool, TransportError> {
        Ok(true)
    }
    fn push(&self, changes: &[learning_skills_store::change::Change]) -> Result<learning_skills_sync::PushResult, TransportError> {
        self.0.push(changes)
    }
    fn pull(&self, after: Option<u64>, limit: usize) -> Result<learning_skills_sync::PullResult, TransportError> {
        self.0.pull(after, limit)
    }
}

/// Two engines on one fake hub that reads AI changes.
fn two(name: &str) -> (Engine, ReadsAiOwned, Engine, ReadsAiOwned) {
    use learning_skills_hub::testing::{FakeTransport, fake_hub};
    let hub = fake_hub(name);
    let a = engine(&format!("{name}-a"));
    a.with(|s| Ok(learning_skills_store::log::enable_sync(&s.conn, Some(name))?)).unwrap();
    let b = engine(&format!("{name}-b"));
    b.with(|s| Ok(learning_skills_store::log::enable_sync(&s.conn, Some(name))?)).unwrap();
    (a, ReadsAiOwned(FakeTransport::new(hub.clone())), b, ReadsAiOwned(FakeTransport::new(hub)))
}

struct ReadsAiOwned(learning_skills_hub::testing::FakeTransport);

impl Transport for ReadsAiOwned {
    fn reads_ai_access(&self) -> Result<bool, TransportError> {
        Ok(true)
    }
    fn push(&self, changes: &[learning_skills_store::change::Change]) -> Result<learning_skills_sync::PushResult, TransportError> {
        self.0.push(changes)
    }
    fn pull(&self, after: Option<u64>, limit: usize) -> Result<learning_skills_sync::PullResult, TransportError> {
        self.0.pull(after, limit)
    }
}

fn marks_of(e: &Engine, uid: &str) -> i64 {
    e.with(|s| Ok(s.conn.query_row("SELECT count(*) FROM ai_marks WHERE note_uid = ?", [uid], |r| r.get(0))?)).unwrap()
}

/// The reviewer's probe: a child opened under a locked note arrives on B
/// with its two marks in one batch, and keeps its unlock on both. Since a
/// lock holds everything under it (lock-holds-below.md) it reads Locked
/// while its parent is (it read open before), and open on both once the
/// parent is unlocked.
#[test]
fn an_opened_child_keeps_its_unlock_on_both_when_it_arrives_opened() {
    let (a, ta, b, tb) = two("open-one-batch");
    let parent = a.create_note(None, "SYNC TEST locked".into()).unwrap();
    set(&a, &parent, AiLevel::Locked);
    a.sync_via(&ta, true, 800).unwrap();
    b.sync_via(&tb, true, 800).unwrap();
    let child = a.create_note(Some(parent.clone()), "SYNC TEST opened".into()).unwrap();
    set(&a, &child, AiLevel::None);
    a.sync_via(&ta, true, 800).unwrap();
    b.sync_via(&tb, true, 800).unwrap();
    b.sync_via(&tb, true, 800).unwrap();
    a.sync_via(&ta, true, 800).unwrap();
    kept_then_open(&a, &ta, &b, &tb, &parent, &child);
}

/// The child's own unlock on both, held Locked by its parent; the parent
/// unlocked on A and synced: open on both.
fn kept_then_open(a: &Engine, ta: &ReadsAiOwned, b: &Engine, tb: &ReadsAiOwned, parent: &str, child: &str) {
    let own = |e: &Engine| e.with(|s| Ok(ai_marks_levels(&s.conn).own(child))).unwrap();
    assert_eq!((own(a), own(b)), (Some(AiLevel::None), Some(AiLevel::None)), "its unlock, on both");
    assert_eq!((level(a, child), level(b, child)), (AiLevel::Locked, AiLevel::Locked), "held by its parent");
    set(a, parent, AiLevel::None);
    a.sync_via(ta, true, 800).unwrap();
    b.sync_via(tb, true, 800).unwrap();
    assert_eq!((level(a, child), level(b, child)), (AiLevel::None, AiLevel::None));
}

fn ai_marks_levels(conn: &rusqlite::Connection) -> learning_skills_store::ai_marks::Levels {
    learning_skills_store::ai_marks::levels_in(conn).unwrap()
}

/// The other order: B has the inherited lock first, then the unlock
/// arrives: kept on both, open once the parent is unlocked.
#[test]
fn an_opened_child_keeps_its_unlock_on_both_when_the_unlock_comes_later() {
    let (a, ta, b, tb) = two("open-later");
    let parent = a.create_note(None, "SYNC TEST locked".into()).unwrap();
    set(&a, &parent, AiLevel::Locked);
    let child = a.create_note(Some(parent.clone()), "SYNC TEST opened".into()).unwrap();
    a.sync_via(&ta, true, 800).unwrap();
    b.sync_via(&tb, true, 800).unwrap();
    assert_eq!(level(&b, &child), AiLevel::Locked);
    set(&a, &child, AiLevel::None);
    a.sync_via(&ta, true, 800).unwrap();
    b.sync_via(&tb, true, 800).unwrap();
    a.sync_via(&ta, true, 800).unwrap();
    kept_then_open(&a, &ta, &b, &tb, &parent, &child);
}

/// A note that arrives with no marks under a locked one (an older
/// build's) reads as locked, is hidden from the AI, and nothing is
/// written for it: no mark and no change to send.
#[test]
fn an_arrival_writes_no_mark_and_still_reads_locked() {
    let (phone, mac, pt, uid) = pair();
    set(&phone, &uid, AiLevel::Locked);
    phone.sync_via(&pt, true, 800).unwrap();
    mac.sync();
    let before = ai_changes(&phone);
    let child = {
        let mut lib = read_library(&mac.conn).unwrap();
        let p: i64 = mac.conn.query_row("SELECT id FROM cards WHERE uid = ?", [&uid], |r| r.get(0)).unwrap();
        let c = lib.create_note("SYNC TEST older build's", Some(DocId(p as u64))).unwrap();
        save_changes_in(&mac.conn, &mut lib, learning_skills_store::now()).unwrap();
        let u: String = mac.conn.query_row("SELECT uid FROM cards WHERE id = ?", [c.0 as i64], |r| r.get(0)).unwrap();
        u
    };
    mac.sync();
    phone.sync_via(&pt, true, 800).unwrap();
    assert_eq!(level(&phone, &child), AiLevel::Locked);
    assert_eq!((marks_of(&phone, &child), ai_changes(&phone)), (0, before));
    assert!(phone.agent().list_notes().unwrap().iter().all(|r| r.uid != child), "hidden from the AI");
}

/// A deleted note's marks stay: a note that comes back keeps its uid
/// (an edit elsewhere revives it, and the trash's restore will be a
/// `NoteCreated` with the same uid, `docs/design/trash.md` §2), so it
/// comes back as locked as it went.
#[test]
fn a_deleted_notes_lock_stays_for_when_it_comes_back() {
    let e = engine("inherit-deleted");
    let note = e.create_note(None, "SYNC TEST locked then deleted".into()).unwrap();
    set(&e, &note, AiLevel::Locked);
    e.delete(note.clone()).unwrap();
    assert_eq!((marks_of(&e, &note) > 0, level(&e, &note)), (true, AiLevel::Locked));
}

/// Test 2: a note with no marks, locked only by the note above it (an
/// older build's, or one the Mac placed there), moved to the top here:
/// the move writes nothing, and it and what's under it read by their new
/// place, open, on both devices after a sync. Before, it got a lock of
/// its own in the move (`pinned`, e0afbec) and stayed locked on both.
#[test]
fn a_note_locked_only_by_the_one_above_reads_by_its_place_when_moved_out() {
    let (phone, mac, pt, uid) = pair();
    set(&phone, &uid, AiLevel::Locked);
    phone.sync_via(&ReadsAi(&pt), true, 800).unwrap();
    learning_skills_sync::sync_once(&mac.conn, &ReadsAi(&mac.t)).unwrap();
    let (child, grandchild) = {
        let mut lib = read_library(&mac.conn).unwrap();
        let p: i64 = mac.conn.query_row("SELECT id FROM cards WHERE uid = ?", [&uid], |r| r.get(0)).unwrap();
        let c = lib.create_note("SYNC TEST older build's", Some(DocId(p as u64))).unwrap();
        let g = lib.create_note("SYNC TEST under it", Some(c)).unwrap();
        save_changes_in(&mac.conn, &mut lib, learning_skills_store::now()).unwrap();
        let u = |id: DocId| -> String { mac.conn.query_row("SELECT uid FROM cards WHERE id = ?", [id.0 as i64], |r| r.get(0)).unwrap() };
        (u(c), u(g))
    };
    learning_skills_sync::sync_once(&mac.conn, &ReadsAi(&mac.t)).unwrap();
    phone.sync_via(&ReadsAi(&pt), true, 800).unwrap();
    assert_eq!((level(&phone, &child), marks_of(&phone, &child)), (AiLevel::Locked, 0), "locked by the one above only");
    let sent = ai_changes(&phone);
    phone.move_note(child.clone(), None, None).unwrap();
    assert_eq!((level(&phone, &child), level(&phone, &grandchild)), (AiLevel::None, AiLevel::None));
    assert_eq!((marks_of(&phone, &child), marks_of(&phone, &grandchild), ai_changes(&phone)), (0, 0, sent));
    phone.sync_via(&ReadsAi(&pt), true, 800).unwrap();
    learning_skills_sync::sync_once(&mac.conn, &ReadsAi(&mac.t)).unwrap();
    let on_mac = |u: &str| learning_skills_store::ai_marks::ai_level_in(&mac.conn, u).unwrap();
    assert!(read_library(&mac.conn).unwrap().roots().len() >= 2, "moved to the top on the Mac too");
    assert_eq!((on_mac(&child), on_mac(&grandchild)), (AiLevel::None, AiLevel::None));
}

/// Test 1: a move under a locked note never touches `ai_marks`, so one
/// where no mark could be written still moves. Before, the move wrote
/// locks in its own transaction and failed.
#[test]
fn a_move_under_a_lock_writes_nothing_to_the_marks() {
    let e = engine("inherit-move-no-write");
    let locked = e.create_note(None, "SYNC TEST locked".into()).unwrap();
    set(&e, &locked, AiLevel::Locked);
    let note = e.create_note(None, "SYNC TEST note".into()).unwrap();
    e.with(|s| Ok(s.conn.execute_batch("CREATE TRIGGER no_marks BEFORE INSERT ON ai_marks BEGIN SELECT RAISE(ABORT, 'full'); END;")?)).unwrap();
    e.move_note(note.clone(), Some(locked.clone()), None).unwrap();
    e.with(|s| Ok(s.conn.execute_batch("DROP TRIGGER no_marks")?)).unwrap();
    let row = e.tree().unwrap().into_iter().find(|r| r.uid == note).unwrap();
    assert_eq!(row.parent_uid.as_deref(), Some(locked.as_str()));
    assert_eq!(level(&e, &note), AiLevel::Locked);
}

/// Test 3: a note with its own mark keeps it through any move. Locked
/// stays Locked out at the top; Hands Off stays Hands Off there, and
/// reads Locked under a locked note.
#[test]
fn an_own_mark_is_kept_through_every_move() {
    let e = engine("inherit-own-mark");
    let locked = e.create_note(None, "SYNC TEST locked".into()).unwrap();
    set(&e, &locked, AiLevel::Locked);
    let own_lock = e.create_note(None, "SYNC TEST own lock".into()).unwrap();
    let own_hands = e.create_note(None, "SYNC TEST own hands off".into()).unwrap();
    set(&e, &own_lock, AiLevel::Locked);
    set(&e, &own_hands, AiLevel::HandsOff);
    let sent = ai_changes(&e);
    for n in [&own_lock, &own_hands] {
        e.move_note(n.clone(), Some(locked.clone()), None).unwrap();
    }
    assert_eq!((level(&e, &own_lock), level(&e, &own_hands)), (AiLevel::Locked, AiLevel::Locked));
    for n in [&own_lock, &own_hands] {
        e.move_note(n.clone(), None, None).unwrap();
    }
    assert_eq!((level(&e, &own_lock), level(&e, &own_hands)), (AiLevel::Locked, AiLevel::HandsOff));
    assert_eq!((marks_of(&e, &own_lock), marks_of(&e, &own_hands), ai_changes(&e)), (1, 1, sent));
}

/// Test 6: a lock an earlier move wrote (seeded: a mark of its own) stays
/// after this change, through a move out, and Unlock for AI removes it as
/// usual.
#[test]
fn a_lock_an_earlier_move_wrote_stays_until_he_unlocks_it() {
    let e = engine("inherit-earlier-mark");
    let locked = e.create_note(None, "SYNC TEST locked".into()).unwrap();
    let note = e.create_note(Some(locked.clone()), "SYNC TEST moved in earlier".into()).unwrap();
    set(&e, &locked, AiLevel::Locked);
    set(&e, &note, AiLevel::Locked);
    e.move_note(note.clone(), None, None).unwrap();
    assert_eq!((level(&e, &note), marks_of(&e, &note)), (AiLevel::Locked, 1), "kept");
    set(&e, &note, AiLevel::None);
    assert_eq!(level(&e, &note), AiLevel::None, "his unlock opens it");
}
