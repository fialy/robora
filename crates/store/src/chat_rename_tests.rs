//! 8a phase 2: a pulled `ChatRenamed` applies only if it's later than the
//! title here (`chats.title_hlc`), so every device ends with the same
//! title, whatever order the renames come in.

use super::*;

fn migrated() -> Connection {
    let conn = crate::open_in_memory().unwrap();
    chat_schema(&conn).unwrap();
    migrate_chat_sync(&conn).unwrap();
    conn
}

fn at(ms: u64, device: &str) -> String {
    crate::hlc::Hlc { wall_ms: ms, counter: 0, device: device.into() }.to_string()
}

fn title(conn: &Connection, uid: &str) -> String {
    conn.query_row("SELECT title FROM chats WHERE uid = ?", [uid], |r| r.get(0)).unwrap()
}

/// Two renames, in either order: the later one's title, on both copies.
#[test]
fn the_later_rename_wins_in_either_order() {
    let renames = [("SYNC TEST first", at(100, "a")), ("SYNC TEST second", at(200, "b"))];
    for order in [[0, 1], [1, 0]] {
        let conn = migrated();
        apply_chat_created(&conn, "c", 1).unwrap();
        for i in order {
            assert_eq!(apply_chat_renamed(&conn, "c", renames[i].0, &renames[i].1).unwrap(), ChatApplied::Applied);
        }
        assert_eq!(title(&conn, "c"), "SYNC TEST second", "order {order:?}");
    }
}

/// The same rename twice: no further effect. A rename for a chat not here
/// yet waits.
#[test]
fn a_rename_applies_once_and_waits_for_its_chat() {
    let conn = migrated();
    assert_eq!(apply_chat_renamed(&conn, "c", "SYNC TEST x", &at(100, "a")).unwrap(), ChatApplied::Waits);
    apply_chat_created(&conn, "c", 1).unwrap();
    apply_chat_renamed(&conn, "c", "SYNC TEST x", &at(100, "a")).unwrap();
    let before = conn.total_changes();
    apply_chat_renamed(&conn, "c", "SYNC TEST x", &at(100, "a")).unwrap();
    assert_eq!(conn.total_changes(), before, "again: nothing written");
    assert_eq!(title(&conn, "c"), "SYNC TEST x");
}

/// A rename here takes a clock time: a pulled one made earlier doesn't
/// undo it; one made later wins.
#[test]
fn a_local_rename_keeps_its_clock_time() {
    let mut conn = migrated();
    let (id, _) = save_chat_lines_in(&mut conn, None, "SYNC TEST chat", &[(None, ChatLine::new("user", "SYNC TEST hi"))], &[], 1).unwrap();
    let uid: String = conn.query_row("SELECT uid FROM chats WHERE id = ?", [id], |r| r.get(0)).unwrap();
    rename_chat_in(&conn, id, "SYNC TEST mine").unwrap();
    let mine: Option<String> = conn.query_row("SELECT title_hlc FROM chats WHERE id = ?", [id], |r| r.get(0)).unwrap();
    assert!(mine.is_some());
    apply_chat_renamed(&conn, &uid, "SYNC TEST older", &at(1, "b")).unwrap();
    assert_eq!(title(&conn, &uid), "SYNC TEST mine");
    apply_chat_renamed(&conn, &uid, "SYNC TEST newer", &at(u64::MAX / 2, "b")).unwrap();
    assert_eq!(title(&conn, &uid), "SYNC TEST newer");
}

/// Not converted: a rename here is as before, with no clock time.
#[test]
fn an_unconverted_rename_is_as_before() {
    let conn = crate::open_in_memory().unwrap();
    chat_schema(&conn).unwrap();
    conn.execute("INSERT INTO chats(title, created, updated) VALUES ('SYNC TEST a', 1, 1)", []).unwrap();
    rename_chat_in(&conn, 1, "SYNC TEST b").unwrap();
    assert_eq!(conn.query_row("SELECT title FROM chats WHERE id = 1", [], |r| r.get::<_, String>(0)).unwrap(), "SYNC TEST b");
}
