//! A note that leaves a locked or Hands Off note says so
//! (docs/tasks/lock-left-by-move.md, part 1): a batch that takes a note
//! here from Locked or Hands Off to a lower level gives
//! `Event::NotesOpened`, once, judged over the whole batch; each note
//! by move unless a lock on it or above it changed.

use super::*;
use learning_skills_store::ai_marks::{self, AiLevel};

fn device() -> Connection {
    let conn = learning_skills_store::open_in_memory().unwrap();
    log::enable_sync(&conn, Some("lib")).unwrap();
    conn
}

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

fn create(conn: &Connection, uid: &str) {
    log::emit(conn, Op::NoteCreated { uid: uid.into(), parent_uid: None, order_key: "a".into(), title: uid.into(), slug: uid.into(), body: "[]".into() }).unwrap();
}

fn move_to(conn: &Connection, uid: &str, parent: Option<&str>) {
    std::thread::sleep(std::time::Duration::from_millis(3));
    log::emit(conn, Op::NoteMoved { uid: uid.into(), parent_uid: parent.map(str::to_string), order_key: "b".into() }).unwrap();
}

/// Each event's notes, and whether every one of them was opened by a
/// move.
fn opened(events: &[Event]) -> Vec<(Vec<ai_marks::Opened>, bool)> {
    events.iter().filter_map(|e| if let Event::NotesOpened { notes, moved } = e { Some((notes.clone(), notes.iter().all(|n| moved.contains(&n.0)))) } else { None }).collect()
}

/// The notes an event says a move opened.
fn moved(events: &[Event]) -> Vec<String> {
    events.iter().filter_map(|e| if let Event::NotesOpened { moved, .. } = e { Some(moved.clone()) } else { None }).flatten().collect()
}

/// The phone makes `uids` (top level) and `level` on "p"; the Mac pulls.
fn pair(uids: &[&str], level: AiLevel) -> (Connection, Connection, u64) {
    let phone = device();
    let mac = device();
    for u in uids {
        create(&phone, u);
    }
    ai_marks::set_ai_level_in(&phone, "p", level).unwrap();
    let mut seq = 0;
    apply_batch(&mac, &changes(&phone, &mut seq)).unwrap();
    (phone, mac, seq)
}

/// The Mac's move under the locked note, then the phone's later move of
/// the same note: the later wins, and the note is open again on the Mac.
/// (The earlier move comes from a third device here; applied, it's the
/// same as one made on the Mac.)
#[test]
fn a_move_into_a_locked_note_that_loses_to_a_later_move_says_the_note_opened() {
    let (phone, mac, mut seq) = pair(&["p", "n"], AiLevel::Locked);
    let other = device();
    move_to(&other, "n", Some("p"));
    apply_batch(&mac, &changes(&other, &mut seq)).unwrap();
    assert_eq!(ai_marks::ai_level_in(&mac, "n").unwrap(), AiLevel::Locked);
    move_to(&phone, "n", None);
    let events = apply_batch(&mac, &changes(&phone, &mut seq)).unwrap();
    assert_eq!(ai_marks::ai_level_in(&mac, "n").unwrap(), AiLevel::None);
    assert_eq!(opened(&events), [(vec![("n".to_string(), AiLevel::Locked, AiLevel::None)], true)]);
}

#[test]
fn a_move_out_and_back_in_one_batch_says_nothing() {
    let (phone, mac, mut seq) = pair(&["p", "n"], AiLevel::Locked);
    move_to(&phone, "n", Some("p"));
    apply_batch(&mac, &changes(&phone, &mut seq)).unwrap();
    move_to(&phone, "n", None);
    move_to(&phone, "n", Some("p"));
    let events = apply_batch(&mac, &changes(&phone, &mut seq)).unwrap();
    assert_eq!(ai_marks::ai_level_in(&mac, "n").unwrap(), AiLevel::Locked);
    assert!(opened(&events).is_empty(), "{events:?}");
}

#[test]
fn a_pulled_unlock_says_so_but_not_as_a_move() {
    let (phone, mac, mut seq) = pair(&["p", "n"], AiLevel::Locked);
    move_to(&phone, "n", Some("p"));
    apply_batch(&mac, &changes(&phone, &mut seq)).unwrap();
    ai_marks::set_ai_level_in(&phone, "p", AiLevel::None).unwrap();
    let events = apply_batch(&mac, &changes(&phone, &mut seq)).unwrap();
    let said = opened(&events);
    assert_eq!(said.len(), 1);
    assert!(!said[0].1, "by_move is false");
    let mut notes = said[0].0.clone();
    notes.sort();
    assert_eq!(notes, [("n".to_string(), AiLevel::Locked, AiLevel::None), ("p".to_string(), AiLevel::Locked, AiLevel::None)]);
}

/// Hands Off holds what's under it (`Levels::of`, the owner's "then yes"):
/// a note under a Hands Off one reads Hands Off, so a move out opens it
/// for edits, and that's said, by move.
#[test]
fn a_move_out_of_a_hands_off_note_says_it_can_be_changed_again() {
    let (phone, mac, mut seq) = pair(&["p", "n"], AiLevel::HandsOff);
    move_to(&phone, "n", Some("p"));
    apply_batch(&mac, &changes(&phone, &mut seq)).unwrap();
    assert_eq!(ai_marks::levels_in(&mac).unwrap().of("n"), AiLevel::HandsOff, "held from above");
    move_to(&phone, "n", None);
    let events = apply_batch(&mac, &changes(&phone, &mut seq)).unwrap();
    assert_eq!(opened(&events), [(vec![("n".to_string(), AiLevel::HandsOff, AiLevel::None)], true)]);
}

/// Out from under a locked note into a Hands Off one: readable again
/// (Locked to Hands Off), its children with it.
#[test]
fn a_move_from_a_locked_note_to_a_hands_off_one_opens_it_and_its_children() {
    let (phone, mac, mut seq) = pair(&["p", "q", "n", "c"], AiLevel::Locked);
    ai_marks::set_ai_level_in(&phone, "q", AiLevel::HandsOff).unwrap();
    move_to(&phone, "n", Some("p"));
    move_to(&phone, "c", Some("n"));
    apply_batch(&mac, &changes(&phone, &mut seq)).unwrap();
    move_to(&phone, "n", Some("q"));
    let events = apply_batch(&mac, &changes(&phone, &mut seq)).unwrap();
    assert_eq!(opened(&events), [(vec![("c".to_string(), AiLevel::Locked, AiLevel::HandsOff), ("n".to_string(), AiLevel::Locked, AiLevel::HandsOff)], true)]);
}

#[test]
fn the_same_batch_twice_says_it_once() {
    let (phone, mac, mut seq) = pair(&["p", "n"], AiLevel::Locked);
    move_to(&phone, "n", Some("p"));
    apply_batch(&mac, &changes(&phone, &mut seq)).unwrap();
    move_to(&phone, "n", None);
    let batch = changes(&phone, &mut seq);
    assert_eq!(opened(&apply_batch(&mac, &batch).unwrap()).len(), 1);
    assert!(opened(&apply_batch(&mac, &batch).unwrap()).is_empty());
}

#[test]
fn a_note_made_or_deleted_in_the_batch_says_nothing() {
    let (phone, mac, mut seq) = pair(&["p", "n"], AiLevel::Locked);
    move_to(&phone, "n", Some("p"));
    apply_batch(&mac, &changes(&phone, &mut seq)).unwrap();
    log::emit(&phone, Op::NoteDeleted { uid: "n".into() }).unwrap();
    let events = apply_batch(&mac, &changes(&phone, &mut seq)).unwrap();
    assert!(opened(&events).is_empty(), "a deleted note isn't opened: {events:?}");
}

// By move, judged per note: another note's mark changing in the same
// batch never silences it.

/// Diary out of a locked note, and Hands Off set on an unrelated note in
/// the same batch: Diary was opened by a move.
#[test]
fn an_unrelated_mark_in_the_batch_leaves_a_move_a_move() {
    let (phone, mac, mut seq) = pair(&["p", "q", "n"], AiLevel::Locked);
    move_to(&phone, "n", Some("p"));
    apply_batch(&mac, &changes(&phone, &mut seq)).unwrap();
    move_to(&phone, "n", None);
    ai_marks::set_ai_level_in(&phone, "q", AiLevel::HandsOff).unwrap();
    let events = apply_batch(&mac, &changes(&phone, &mut seq)).unwrap();
    assert_eq!(moved(&events), ["n"]);
}

/// Its old parent unlocked and Diary moved out, in one batch: not by a
/// move (he unlocked it himself).
#[test]
fn an_unlock_above_it_in_the_same_batch_is_not_a_move() {
    let (phone, mac, mut seq) = pair(&["p", "n"], AiLevel::Locked);
    move_to(&phone, "n", Some("p"));
    apply_batch(&mac, &changes(&phone, &mut seq)).unwrap();
    ai_marks::set_ai_level_in(&phone, "p", AiLevel::None).unwrap();
    move_to(&phone, "n", None);
    let events = apply_batch(&mac, &changes(&phone, &mut seq)).unwrap();
    assert_eq!(opened(&events).len(), 1);
    assert!(moved(&events).is_empty(), "{events:?}");
}

/// Two notes moved out, one of whose old parents was unlocked: by move
/// for the other only. A lock changed above, more than one level up, is
/// seen too.
#[test]
fn two_notes_out_each_judged_on_its_own() {
    let (phone, mac, mut seq) = pair(&["p", "r", "mid", "a", "b"], AiLevel::Locked);
    ai_marks::set_ai_level_in(&phone, "r", AiLevel::Locked).unwrap();
    move_to(&phone, "a", Some("p"));
    move_to(&phone, "mid", Some("r"));
    move_to(&phone, "b", Some("mid"));
    apply_batch(&mac, &changes(&phone, &mut seq)).unwrap();
    move_to(&phone, "a", None);
    ai_marks::set_ai_level_in(&phone, "r", AiLevel::None).unwrap();
    move_to(&phone, "b", None);
    let events = apply_batch(&mac, &changes(&phone, &mut seq)).unwrap();
    let mut notes: Vec<String> = opened(&events).into_iter().flat_map(|(n, _)| n).map(|n| n.0).collect();
    notes.sort();
    assert_eq!(notes, ["a", "b", "mid", "r"]);
    assert_eq!(moved(&events), ["a"]);
}

/// Hands Off is held below too (`Levels::of`): his removing a parent's
/// Hands Off on another device opens its child by his own act, not by a
/// move, so it's never in `moved` (no "no longer under" notice).
#[test]
fn a_hands_off_removed_above_is_not_a_move() {
    let (phone, mac, mut seq) = pair(&["p", "n"], AiLevel::HandsOff);
    move_to(&phone, "n", Some("p"));
    apply_batch(&mac, &changes(&phone, &mut seq)).unwrap();
    ai_marks::set_ai_level_in(&phone, "p", AiLevel::None).unwrap();
    let events = apply_batch(&mac, &changes(&phone, &mut seq)).unwrap();
    assert!(moved(&events).is_empty(), "{events:?}");
    // And the same batch with a move of it too: still not by move.
    let (phone, mac, mut seq) = pair(&["p", "n"], AiLevel::HandsOff);
    move_to(&phone, "n", Some("p"));
    apply_batch(&mac, &changes(&phone, &mut seq)).unwrap();
    ai_marks::set_ai_level_in(&phone, "p", AiLevel::None).unwrap();
    move_to(&phone, "n", None);
    assert!(moved(&apply_batch(&mac, &changes(&phone, &mut seq)).unwrap()).is_empty());
}
