//! A note brought back under a still-deleted locked parent keeps its lock
//! (lock-left-by-move.md 1b): an edit to a deleted note revives it, and
//! with its parent still deleted it shows at the top level, where nothing
//! above it is locked. It gets its own Locked mark, as a restore from
//! Deleted Notes gives one (`trash::restore`).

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

fn create(conn: &Connection, uid: &str, parent: Option<&str>) {
    log::emit(conn, Op::NoteCreated { uid: uid.into(), parent_uid: parent.map(str::to_string), order_key: "a".into(), title: uid.into(), slug: uid.into(), body: "[]".into() }).unwrap();
}

fn marks(conn: &Connection, uid: &str) -> i64 {
    conn.query_row("SELECT count(*) FROM ai_marks WHERE note_uid = ? AND level IS NOT NULL", [uid], |r| r.get(0)).unwrap()
}

fn parent_of(conn: &Connection, uid: &str) -> Option<String> {
    conn.query_row("SELECT parent_uid FROM note_sync WHERE uid = ?", [uid], |r| r.get(0)).unwrap()
}

/// The phone makes "p" (with `lock`) and its child "c"; the Mac pulls it.
/// Then both are deleted elsewhere, and the phone, not having seen the delete,
/// edits "c". Returns the Mac, the phone's edit, and the batch with it.
fn deleted_then_edited(lock: bool) -> (Connection, Vec<Pulled>) {
    let phone = device();
    let mac = device();
    create(&phone, "p", None);
    create(&phone, "c", Some("p"));
    if lock {
        ai_marks::set_ai_level_in(&phone, "p", AiLevel::Locked).unwrap();
    }
    let mut seq = 0;
    apply_batch(&mac, &changes(&phone, &mut seq)).unwrap();
    // Deleted on a third device (one of the Mac's own would be its echo).
    let other = device();
    std::thread::sleep(std::time::Duration::from_millis(3));
    for u in ["c", "p"] {
        log::emit(&other, Op::NoteDeleted { uid: u.into() }).unwrap();
    }
    apply_batch(&mac, &changes(&other, &mut seq)).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(3));
    log::emit(&phone, Op::NoteBodySet { uid: "c".into(), base_rev: 0, body: "[]".into() }).unwrap();
    let edit = changes(&phone, &mut seq);
    (mac, edit)
}

#[test]
fn a_child_of_a_deleted_locked_parent_comes_back_locked() {
    let (mac, edit) = deleted_then_edited(true);
    assert!(log::NoteSync::load(&mac, "c").unwrap().unwrap().deleted, "deleted here first");
    apply_batch(&mac, &edit).unwrap();
    let c = log::NoteSync::load(&mac, "c").unwrap().unwrap();
    assert!(!c.deleted, "the edit brought it back");
    assert!(log::NoteSync::load(&mac, "p").unwrap().unwrap().deleted, "its parent stays deleted");
    assert_eq!(parent_of(&mac, "c").as_deref(), Some("p"), "still names it");
    assert_eq!(ai_marks::ai_level_in(&mac, "c").unwrap(), AiLevel::Locked);
    assert_eq!(ai_marks::own_level_in(&mac, "c").unwrap(), AiLevel::Locked, "a mark of its own");
    // Said to the other devices, with the existing op.
    let sent: Vec<String> = mac.prepare("SELECT kind FROM pending_changes").unwrap().query_map([], |r| r.get(0)).unwrap().collect::<Result<_, _>>().unwrap();
    assert!(sent.iter().any(|k| k.starts_with("ai")), "{sent:?}");
}

#[test]
fn a_child_of_a_deleted_unlocked_parent_comes_back_open() {
    let (mac, edit) = deleted_then_edited(false);
    apply_batch(&mac, &edit).unwrap();
    assert!(!log::NoteSync::load(&mac, "c").unwrap().unwrap().deleted);
    assert_eq!(ai_marks::ai_level_in(&mac, "c").unwrap(), AiLevel::None);
    assert_eq!(marks(&mac, "c"), 0);
}

#[test]
fn the_same_edit_twice_mints_one_mark() {
    let (mac, edit) = deleted_then_edited(true);
    apply_batch(&mac, &edit).unwrap();
    apply_batch(&mac, &edit).unwrap();
    assert_eq!(marks(&mac, "c"), 1);
}
