//! A lock from AI cuts the chats wherever it was set
//! (docs/tasks/chat-cut-fixes.md, A′ and A, the move case): a pulled
//! change that takes a note here from readable to Locked cuts every
//! saved chat, in the batch's transaction, once, and says so
//! (`Event::ChatsCut`) so the app cuts the open one.

use super::*;
use learning_skills_store::ai_marks::{self, AiLevel};
use learning_skills_store::chat::{self, ChatLine};

fn device() -> Connection {
    let conn = learning_skills_store::open_in_memory().unwrap();
    log::enable_sync(&conn, Some("lib")).unwrap();
    conn
}

/// What `from` made since the last call, as the hub would hand it out.
fn changes(from: &Connection, seq: &mut u64) -> Vec<Pulled> {
    let rows: Vec<String> = from.prepare("SELECT payload FROM pending_changes ORDER BY rowid").unwrap().query_map([], |r| r.get(0)).unwrap().collect::<Result<_, _>>().unwrap();
    from.execute("DELETE FROM pending_changes", []).unwrap();
    rows.iter()
        .map(|p| {
            *seq += 1;
            Pulled { seq: *seq, change: Change::from_json(p).unwrap() }
        })
        .collect()
}

fn create(conn: &Connection, uid: &str, parent: Option<&str>) {
    log::emit(
        conn,
        Op::NoteCreated { uid: uid.into(), parent_uid: parent.map(str::to_string), order_key: "a".into(), title: uid.into(), slug: uid.into(), body: "[]".into() },
    )
    .unwrap();
}

fn move_to(conn: &Connection, uid: &str, parent: Option<&str>) {
    log::emit(conn, Op::NoteMoved { uid: uid.into(), parent_uid: parent.map(str::to_string), order_key: "b".into() }).unwrap();
}

/// A saved chat on the Mac that quoted note N, with its Claude session.
fn quoting_chat(mac: &mut Connection) -> i64 {
    let id = chat::save_chat_in(mac, None, "about N", &[ChatLine::new("user", "what does N say?"), ChatLine::new("assistant", "N's text")], 1).unwrap();
    chat::set_chat_session_in(mac, id, Some("session-1")).unwrap();
    id
}

fn cut(mac: &Connection, id: i64) -> usize {
    chat::chat_cut_in(mac, id)
}

fn said_cut(events: &[Event]) -> usize {
    events.iter().filter(|e| matches!(e, Event::ChatsCut { .. })).count()
}

/// The kind the batch's cut was said with (R7): `Some(true)` a move.
fn cut_by_move(events: &[Event]) -> Option<bool> {
    events.iter().find_map(|e| if let Event::ChatsCut { by_move } = e { Some(*by_move) } else { None })
}

/// Phone and Mac, with notes `uids` (top level) made on the phone and
/// pulled by the Mac.
fn pair(uids: &[&str]) -> (Connection, Connection, u64) {
    // No chat tables on the phone: a lock it pulls must still apply.
    let phone = device();
    let mac = device();
    chat::chat_schema(&mac).unwrap();
    for u in uids {
        create(&phone, u, None);
    }
    let mut seq = 0;
    apply_batch(&mac, &changes(&phone, &mut seq)).unwrap();
    (phone, mac, seq)
}

#[test]
fn a_lock_pulled_from_another_device_cuts_the_chats() {
    let (phone, mut mac, mut seq) = pair(&["n"]);
    let id = quoting_chat(&mut mac);
    assert_eq!(cut(&mac, id), 0);
    ai_marks::set_ai_level_in(&phone, "n", AiLevel::Locked).unwrap();
    let events = apply_batch(&mac, &changes(&phone, &mut seq)).unwrap();
    assert_eq!(cut(&mac, id), 2, "both lines are before the cut");
    assert_eq!(chat::chat_session_in(&mac, id), None, "the old session never resumes");
    assert_eq!(said_cut(&events), 1, "the app is told, to cut the open chat");
}

#[test]
fn a_move_under_a_locked_note_cuts_the_chats() {
    let (phone, mut mac, mut seq) = pair(&["p", "n"]);
    ai_marks::set_ai_level_in(&phone, "p", AiLevel::Locked).unwrap();
    apply_batch(&mac, &changes(&phone, &mut seq)).unwrap();
    let id = quoting_chat(&mut mac);
    move_to(&phone, "n", Some("p"));
    let events = apply_batch(&mac, &changes(&phone, &mut seq)).unwrap();
    assert_eq!(ai_marks::ai_level_in(&mac, "n").unwrap(), AiLevel::Locked);
    assert_eq!(cut(&mac, id), 2);
    assert_eq!(chat::chat_session_in(&mac, id), None);
    assert_eq!(said_cut(&events), 1);
}

#[test]
fn the_same_lock_or_move_twice_cuts_once() {
    let (phone, mut mac, mut seq) = pair(&["p", "n"]);
    ai_marks::set_ai_level_in(&phone, "p", AiLevel::Locked).unwrap();
    apply_batch(&mac, &changes(&phone, &mut seq)).unwrap();
    let id = quoting_chat(&mut mac);
    move_to(&phone, "n", Some("p"));
    let batch = changes(&phone, &mut seq);
    apply_batch(&mac, &batch).unwrap();
    // A line after the cut, then the same batch again (a pull repeated).
    chat::save_chat_in(&mut mac, Some(id), "about N", &[ChatLine::new("user", "what does N say?"), ChatLine::new("assistant", "N's text"), ChatLine::new("user", "and now?")], 2).unwrap();
    chat::set_chat_session_in(&mac, id, Some("session-2")).unwrap();
    let events = apply_batch(&mac, &batch).unwrap();
    assert_eq!(cut(&mac, id), 2, "not cut again");
    assert_eq!(chat::chat_session_in(&mac, id).as_deref(), Some("session-2"));
    assert_eq!(said_cut(&events), 0);
}

#[test]
fn hands_off_or_a_move_that_keeps_the_level_cuts_nothing() {
    let (phone, mut mac, mut seq) = pair(&["q", "n", "m"]);
    let id = quoting_chat(&mut mac);
    ai_marks::set_ai_level_in(&phone, "n", AiLevel::HandsOff).unwrap();
    move_to(&phone, "m", Some("q"));
    let events = apply_batch(&mac, &changes(&phone, &mut seq)).unwrap();
    assert_eq!(cut(&mac, id), 0);
    assert_eq!(chat::chat_session_in(&mac, id).as_deref(), Some("session-1"));
    assert_eq!(said_cut(&events), 0);
}

#[test]
fn a_note_that_arrives_under_a_locked_one_cuts_nothing() {
    // It was never readable here, so no chat here can hold it.
    let (phone, mut mac, mut seq) = pair(&["p"]);
    ai_marks::set_ai_level_in(&phone, "p", AiLevel::Locked).unwrap();
    apply_batch(&mac, &changes(&phone, &mut seq)).unwrap();
    let id = quoting_chat(&mut mac);
    create(&phone, "n", Some("p"));
    let events = apply_batch(&mac, &changes(&phone, &mut seq)).unwrap();
    assert_eq!(cut(&mac, id), 0);
    assert_eq!(said_cut(&events), 0);
}

#[test]
fn unlocked_then_locked_again_elsewhere_cuts_again_at_the_new_place() {
    let (phone, mut mac, mut seq) = pair(&["n"]);
    let id = quoting_chat(&mut mac);
    ai_marks::set_ai_level_in(&phone, "n", AiLevel::Locked).unwrap();
    apply_batch(&mac, &changes(&phone, &mut seq)).unwrap();
    ai_marks::set_ai_level_in(&phone, "n", AiLevel::None).unwrap();
    apply_batch(&mac, &changes(&phone, &mut seq)).unwrap();
    chat::save_chat_in(&mut mac, Some(id), "about N", &[ChatLine::new("user", "what does N say?"), ChatLine::new("assistant", "N's text"), ChatLine::new("user", "and now?")], 2).unwrap();
    ai_marks::set_ai_level_in(&phone, "n", AiLevel::Locked).unwrap();
    let events = apply_batch(&mac, &changes(&phone, &mut seq)).unwrap();
    assert_eq!(cut(&mac, id), 3);
    assert_eq!(said_cut(&events), 1);
}

#[test]
fn a_restored_mac_that_gets_its_own_lock_back_cuts_its_chats() {
    // The Mac locked N (and cut, as a lock set here does); its library is
    // then put back from a backup taken before. The phone's start over
    // sends the lock again (`restate_in`), and the Mac pulls it.
    let (phone, mut mac, mut seq) = pair(&["n"]);
    let id = quoting_chat(&mut mac);
    let backup = std::env::temp_dir().join(format!("lsk-chat-cut-{}.db", log::new_uid()));
    mac.execute("VACUUM INTO ?", [backup.to_str().unwrap()]).unwrap();
    ai_marks::set_ai_level_in(&mac, "n", AiLevel::Locked).unwrap();
    chat::cut_chats_in(&mac).unwrap();
    apply_batch(&phone, &changes(&mac, &mut seq)).unwrap();
    drop(mac);
    let restored = learning_skills_store::open_at(&backup).unwrap();
    assert_eq!(cut(&restored, id), 0, "the backup is from before the cut");
    phone.execute("DELETE FROM pending_changes", []).unwrap();
    assert_eq!(ai_marks::restate_in(&phone).unwrap(), (1, 0));
    let events = apply_batch(&restored, &changes(&phone, &mut seq)).unwrap();
    assert_eq!(ai_marks::ai_level_in(&restored, "n").unwrap(), AiLevel::Locked);
    assert_eq!(cut(&restored, id), 2);
    assert_eq!(chat::chat_session_in(&restored, id), None);
    assert_eq!(said_cut(&events), 1);
    drop(restored);
    let _ = std::fs::remove_file(&backup);
}

#[test]
fn a_lock_on_a_parent_cuts_for_its_child_and_an_unlock_never_cuts() {
    let (phone, mut mac, mut seq) = pair(&["p"]);
    create(&phone, "n", Some("p"));
    apply_batch(&mac, &changes(&phone, &mut seq)).unwrap();
    let id = quoting_chat(&mut mac);
    ai_marks::set_ai_level_in(&phone, "p", AiLevel::Locked).unwrap();
    apply_batch(&mac, &changes(&phone, &mut seq)).unwrap();
    assert_eq!(ai_marks::ai_level_in(&mac, "n").unwrap(), AiLevel::Locked);
    assert_eq!(cut(&mac, id), 2);
    chat::save_chat_in(&mut mac, Some(id), "about N", &[ChatLine::new("user", "what does N say?"), ChatLine::new("assistant", "N's text"), ChatLine::new("user", "and now?")], 2).unwrap();
    ai_marks::set_ai_level_in(&phone, "p", AiLevel::None).unwrap();
    let events = apply_batch(&mac, &changes(&phone, &mut seq)).unwrap();
    assert_eq!(cut(&mac, id), 2, "an unlock (a covering mark) doesn't cut");
    assert_eq!(said_cut(&events), 0);
}

/// Judged by the levels before the batch and after it: nothing goes to
/// an AI in the middle of one, so a note locked and unlocked again within
/// it ends readable, and nothing is cut.
#[test]
fn a_lock_and_its_unlock_in_one_batch_cut_nothing() {
    let (phone, mut mac, mut seq) = pair(&["n"]);
    let id = quoting_chat(&mut mac);
    ai_marks::set_ai_level_in(&phone, "n", AiLevel::Locked).unwrap();
    ai_marks::set_ai_level_in(&phone, "n", AiLevel::None).unwrap();
    let events = apply_batch(&mac, &changes(&phone, &mut seq)).unwrap();
    assert_eq!(cut(&mac, id), 0);
    assert_eq!(said_cut(&events), 0);
}

#[test]
fn a_move_and_a_lock_in_one_batch_cut_once() {
    let (phone, mut mac, mut seq) = pair(&["p", "n"]);
    let id = quoting_chat(&mut mac);
    move_to(&phone, "n", Some("p"));
    ai_marks::set_ai_level_in(&phone, "p", AiLevel::Locked).unwrap();
    let events = apply_batch(&mac, &changes(&phone, &mut seq)).unwrap();
    assert_eq!(cut(&mac, id), 2);
    assert_eq!(said_cut(&events), 1);
}

/// The cut is in the batch's transaction: if it can't be written, nothing
/// of the batch is, so the cursor (moved only after) stays and the lock
/// comes again.
#[test]
fn a_cut_that_cant_be_written_takes_the_batch_back() {
    let (phone, mut mac, mut seq) = pair(&["n"]);
    let id = quoting_chat(&mut mac);
    mac.execute_batch(
        "CREATE TRIGGER no_cut_i BEFORE INSERT ON meta WHEN NEW.key = 'ai.chat_cut' BEGIN SELECT RAISE(ABORT, 'no cut'); END;
         CREATE TRIGGER no_cut_u BEFORE UPDATE ON meta WHEN NEW.key = 'ai.chat_cut' BEGIN SELECT RAISE(ABORT, 'no cut'); END;",
    )
    .unwrap();
    ai_marks::set_ai_level_in(&phone, "n", AiLevel::Locked).unwrap();
    let batch = changes(&phone, &mut seq);
    assert!(apply_batch(&mac, &batch).is_err());
    assert_eq!(ai_marks::ai_level_in(&mac, "n").unwrap(), AiLevel::None, "the lock isn't applied either");
    assert_eq!(chat::chat_session_in(&mac, id).as_deref(), Some("session-1"));
    mac.execute_batch("DROP TRIGGER no_cut_i; DROP TRIGGER no_cut_u;").unwrap();
    let events = apply_batch(&mac, &batch).unwrap();
    assert_eq!(cut(&mac, id), 2, "the batch again cuts");
    assert_eq!(said_cut(&events), 1);
}

/// A note deleted here that comes back (an edit beats a delete) under a
/// locked note: chats here may quote it from before its delete, so it
/// cuts, though it wasn't in the tree before the batch.
#[test]
fn a_note_that_comes_back_under_a_locked_one_cuts_the_chats() {
    let (phone, mut mac, mut seq) = pair(&["p", "n"]);
    // Neovim has both notes too, and doesn't see the delete.
    let nvim = device();
    let mut nseq = 0;
    for u in ["p", "n"] {
        create(&nvim, u, None);
    }
    // Its own creations aren't handed to the Mac: the phone's are there.
    changes(&nvim, &mut nseq);
    ai_marks::set_ai_level_in(&phone, "p", AiLevel::Locked).unwrap();
    apply_batch(&mac, &changes(&phone, &mut seq)).unwrap();
    let id = quoting_chat(&mut mac);
    log::emit(&phone, Op::NoteDeleted { uid: "n".into() }).unwrap();
    apply_batch(&mac, &changes(&phone, &mut seq)).unwrap();
    assert_eq!(mac.query_row("SELECT count(*) FROM cards WHERE uid = 'n'", [], |r| r.get::<_, i64>(0)).unwrap(), 0, "gone here");
    move_to(&nvim, "n", Some("p"));
    log::emit(&nvim, Op::NoteRenamed { uid: "n".into(), title: "n, edited".into() }).unwrap();
    let mut back = changes(&nvim, &mut nseq);
    for p in &mut back {
        seq += 1;
        p.seq = seq;
    }
    let events = apply_batch(&mac, &back).unwrap();
    assert_eq!(mac.query_row("SELECT count(*) FROM cards WHERE uid = 'n'", [], |r| r.get::<_, i64>(0)).unwrap(), 1, "back here");
    assert_eq!(ai_marks::ai_level_in(&mac, "n").unwrap(), AiLevel::Locked);
    assert_eq!(cut(&mac, id), 2);
    assert_eq!(chat::chat_session_in(&mac, id), None);
    assert_eq!(said_cut(&events), 1);
    assert_eq!(cut_by_move(&events), Some(true), "its own level didn't change: worded as a move");
}

/// A restore from Deleted Notes on another device sends a `NoteCreated`
/// with the note's first uid: a note this Mac knew (its tombstone is
/// here) coming back under a locked one cuts, as any come-back does.
#[test]
fn a_note_restored_elsewhere_under_a_locked_one_cuts_the_chats() {
    let maker = device();
    let phone = device();
    let mut mac = device();
    chat::chat_schema(&mac).unwrap();
    let mut seq = 0;
    fn to_both(from: &Connection, phone: &Connection, mac: &Connection, seq: &mut u64) {
        let batch = changes(from, seq);
        apply_batch(phone, &batch).unwrap();
        phone.execute("DELETE FROM pending_changes", []).unwrap();
        apply_batch(mac, &batch).unwrap();
    }
    create(&maker, "p", None);
    create(&maker, "n", None);
    ai_marks::set_ai_level_in(&maker, "p", AiLevel::Locked).unwrap();
    to_both(&maker, &phone, &mac, &mut seq);
    let id = quoting_chat(&mut mac);
    move_to(&maker, "n", Some("p"));
    log::emit(&maker, Op::NoteDeleted { uid: "n".into() }).unwrap();
    to_both(&maker, &phone, &mac, &mut seq);
    assert_eq!(cut(&mac, id), 0, "N went with its move: nothing here could read it under P");
    learning_skills_store::trash::restore(&phone, "n", 0).unwrap();
    let events = apply_batch(&mac, &changes(&phone, &mut seq)).unwrap();
    assert_eq!(mac.query_row("SELECT count(*) FROM cards WHERE uid = 'n'", [], |r| r.get::<_, i64>(0)).unwrap(), 1, "back here");
    assert_eq!(ai_marks::ai_level_in(&mac, "n").unwrap(), AiLevel::Locked);
    assert_eq!(cut(&mac, id), 2);
    assert_eq!(said_cut(&events), 1);
}

/// R7: the app words the cut by its kind. A pulled lock, a move under a
/// locked note, and both in one batch (the lock wins).
#[test]
fn a_cut_says_whether_a_move_or_a_lock_made_it() {
    let (phone, mut mac, mut seq) = pair(&["p", "n", "q", "m"]);
    quoting_chat(&mut mac);
    ai_marks::set_ai_level_in(&phone, "p", AiLevel::Locked).unwrap();
    assert_eq!(cut_by_move(&apply_batch(&mac, &changes(&phone, &mut seq)).unwrap()), Some(false), "a lock");
    move_to(&phone, "n", Some("p"));
    assert_eq!(cut_by_move(&apply_batch(&mac, &changes(&phone, &mut seq)).unwrap()), Some(true), "a move");
    move_to(&phone, "m", Some("p"));
    ai_marks::set_ai_level_in(&phone, "q", AiLevel::Locked).unwrap();
    assert_eq!(cut_by_move(&apply_batch(&mac, &changes(&phone, &mut seq)).unwrap()), Some(false), "both: the lock");
}
