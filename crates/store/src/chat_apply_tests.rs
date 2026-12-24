//! 8a: chat ops pulled from another device, applied here. Each applies
//! once; a line waits for its chat; an edit beats a delete.

use super::*;

fn migrated() -> Connection {
    let conn = crate::open_in_memory().unwrap();
    chat_schema(&conn).unwrap();
    migrate_chat_sync(&conn).unwrap();
    conn
}

fn hlc(ms: u64, device: &str) -> String {
    crate::hlc::Hlc { wall_ms: ms, counter: 0, device: device.into() }.to_string()
}

fn line<'a>(uid: &'a str, chat: &'a str, kind: &'a str, text: &'a str, at: &'a str) -> PulledLine<'a> {
    PulledLine { uid, chat_uid: chat, kind, text, hlc: at, part: 1, parts: 1 }
}

fn chat_id(conn: &Connection, uid: &str) -> Option<i64> {
    conn.query_row("SELECT id FROM chats WHERE uid = ?", [uid], |r| r.get(0)).ok()
}

fn texts(conn: &Connection, uid: &str) -> Vec<String> {
    chat_id(conn, uid).map(|id| load_chat_in(conn, id).unwrap().into_iter().map(|l| l.text).collect()).unwrap_or_default()
}

#[test]
fn a_chat_and_its_line_apply_once() {
    let conn = migrated();
    assert!(apply_chat_created(&conn, "c1", 1_766_260_000_000).unwrap());
    assert_eq!(apply_chat_line(&conn, &line("l1", "c1", "user", "SYNC TEST hi", &hlc(10, "b"))).unwrap(), ChatApplied::Applied);
    let before = conn.total_changes();
    assert!(!apply_chat_created(&conn, "c1", 1_766_260_000_000).unwrap(), "again: nothing");
    assert_eq!(apply_chat_line(&conn, &line("l1", "c1", "user", "SYNC TEST hi", &hlc(10, "b"))).unwrap(), ChatApplied::Applied);
    assert_eq!(conn.total_changes(), before, "applying twice has no further effect");
    assert_eq!(texts(&conn, "c1"), ["SYNC TEST hi"]);
    let c = list_chats_in(&conn).unwrap();
    assert_eq!(c.len(), 1);
    assert_eq!(c[0].created, 1_766_260_000, "seconds, as chats keep them");
    assert_eq!(c[0].title, "SYNC TEST hi", "titled by its first question");
}

#[test]
fn a_line_waits_for_its_chat() {
    let conn = migrated();
    assert_eq!(apply_chat_line(&conn, &line("l1", "c1", "user", "SYNC TEST hi", &hlc(10, "b"))).unwrap(), ChatApplied::Waits);
    assert!(list_chats_in(&conn).unwrap().is_empty());
    apply_chat_created(&conn, "c1", 1).unwrap();
    assert_eq!(apply_chat_line(&conn, &line("l1", "c1", "user", "SYNC TEST hi", &hlc(10, "b"))).unwrap(), ChatApplied::Applied);
    assert_eq!(texts(&conn, "c1"), ["SYNC TEST hi"]);
}

/// A long line in parts: one line once all are here, in order, whatever
/// order they came in; a part again changes nothing.
#[test]
fn a_line_in_parts_is_joined_once_all_are_here() {
    let conn = migrated();
    apply_chat_created(&conn, "c1", 1).unwrap();
    let at = hlc(10, "b");
    let part = |n: u32, text: &'static str| PulledLine { part: n, parts: 3, ..line("l1", "c1", "assistant", text, &at) };
    assert_eq!(apply_chat_line(&conn, &part(2, "B")).unwrap(), ChatApplied::Applied);
    assert_eq!(apply_chat_line(&conn, &part(1, "A")).unwrap(), ChatApplied::Applied);
    assert!(texts(&conn, "c1").is_empty(), "not yet");
    apply_chat_line(&conn, &part(2, "B")).unwrap();
    apply_chat_line(&conn, &part(3, "C")).unwrap();
    assert_eq!(texts(&conn, "c1"), ["ABC"]);
    apply_chat_line(&conn, &part(3, "C")).unwrap();
    assert_eq!(texts(&conn, "c1"), ["ABC"], "once");
    assert_eq!(conn.query_row("SELECT count(*) FROM chat_line_parts", [], |r| r.get::<_, i64>(0)).unwrap(), 0, "parts cleared");
}

/// Deleted here, a line added on another device: the line is kept and
/// the chat comes back.
#[test]
fn a_line_brings_a_deleted_chat_back() {
    let conn = migrated();
    apply_chat_created(&conn, "c1", 1).unwrap();
    conn.execute("UPDATE chats SET deleted = 1 WHERE uid = 'c1'", []).unwrap();
    assert!(list_chats_in(&conn).unwrap().is_empty(), "a deleted chat isn't listed");
    apply_chat_line(&conn, &line("l1", "c1", "user", "SYNC TEST still here", &hlc(10, "b"))).unwrap();
    assert_eq!(list_chats_in(&conn).unwrap().len(), 1, "back");
    assert_eq!(texts(&conn, "c1"), ["SYNC TEST still here"]);
}

/// Deleted by another device while it's open here: the next local save
/// brings it back, with every line.
#[test]
fn a_local_save_brings_a_deleted_chat_back() {
    let mut conn = migrated();
    let (id, u) = save_chat_lines_in(&mut conn, None, "SYNC TEST", &[(None, ChatLine::new("user", "SYNC TEST q"))], &[], 1).unwrap();
    conn.execute("UPDATE chats SET deleted = 1 WHERE id = ?", [id]).unwrap();
    save_chat_lines_in(&mut conn, Some(id), "SYNC TEST", &[(Some(u[0].clone()), ChatLine::new("user", "SYNC TEST q")), (None, ChatLine::new("assistant", "SYNC TEST a"))], &[], 2).unwrap();
    assert_eq!(list_chats_in(&conn).unwrap().len(), 1, "back");
    assert_eq!(load_chat_in(&conn, id).unwrap().len(), 2);
}

/// Two devices, crossed lines, each applying the other's: the same
/// order on both.
#[test]
fn crossed_lines_through_the_apply_show_in_the_same_order() {
    let (a, b) = (migrated(), migrated());
    for c in [&a, &b] {
        apply_chat_created(c, "c1", 1).unwrap();
    }
    let (a1, b1, a2) = (hlc(10, "a"), hlc(20, "b"), hlc(30, "a"));
    let la1 = line("a1", "c1", "user", "SYNC TEST a1", &a1);
    let lb1 = line("b1", "c1", "assistant", "SYNC TEST b1", &b1);
    let la2 = line("a2", "c1", "user", "SYNC TEST a2", &a2);
    for l in [&la1, &la2, &lb1] {
        apply_chat_line(&a, l).unwrap();
    }
    for l in [&lb1, &la1, &la2] {
        apply_chat_line(&b, l).unwrap();
    }
    assert_eq!(texts(&a, "c1"), ["SYNC TEST a1", "SYNC TEST b1", "SYNC TEST a2"]);
    assert_eq!(texts(&b, "c1"), texts(&a, "c1"));
}

/// A library whose chats aren't migrated yet: the op waits (kept, not
/// dropped), and isn't migrated by a pulled op. One with no chats at all
/// is migrated when the sync prepares it (in memory: nothing to back up;
/// on disk: `the_first_pulled_chat_op_migrates_after_a_backup` in sync).
#[test]
fn an_unmigrated_library_with_chats_waits() {
    let mut conn = crate::open_in_memory().unwrap();
    chat_schema(&conn).unwrap();
    save_chat_in(&mut conn, None, "SYNC TEST old", &[ChatLine::new("user", "x")], 1).unwrap();
    assert_eq!(apply_chat_line(&conn, &line("l1", "c1", "user", "y", &hlc(10, "b"))).unwrap(), ChatApplied::Waits);
    assert!(apply_chat_created(&conn, "c1", 1).is_err(), "not migrated: refused, the caller parks it");
    assert!(!prepare_chat_sync(&conn), "chats of its own: not migrated by a pull");
    assert!(!chats_synced(&conn));
    let empty = crate::open_in_memory().unwrap();
    assert!(apply_chat_created(&empty, "c1", 1).is_err(), "not prepared: refused");
    assert!(prepare_chat_sync(&empty), "no chats yet: migrated");
    assert!(apply_chat_created(&empty, "c1", 1).unwrap());
}
