//! 8a's save: a migrated library keeps each saved line's uid across
//! saves, and writes only what changed (no delete-and-rewrite).

use super::*;

fn migrated() -> Connection {
    let conn = crate::open_in_memory().unwrap();
    chat_schema(&conn).unwrap();
    assert_eq!(migrate_chat_sync(&conn).unwrap(), None, "in memory: no backup");
    conn
}

fn lines(n: usize) -> Vec<ChatLine> {
    (0..n).map(|i| ChatLine::new(if i % 2 == 0 { "user" } else { "assistant" }, &format!("SYNC TEST line {i}"))).collect()
}

/// (uid, hlc) of chat `id`'s lines, in order.
fn ids(conn: &Connection, id: i64) -> Vec<(String, String)> {
    conn.prepare("SELECT uid, hlc FROM chat_lines WHERE chat_id = ? ORDER BY seq").unwrap().query_map([id], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().collect::<Result<_, _>>().unwrap()
}

fn chat_uid(conn: &Connection, id: i64) -> Option<String> {
    conn.query_row("SELECT uid FROM chats WHERE id = ?", [id], |r| r.get(0)).unwrap()
}

#[test]
fn a_new_chat_and_its_lines_get_uids_and_clock_times() {
    let mut conn = migrated();
    let id = save_chat_in(&mut conn, None, "SYNC TEST", &lines(3), 1).unwrap();
    let c = chat_uid(&conn, id).expect("a chat uid");
    assert_eq!(uuid::Uuid::parse_str(&c).unwrap().get_version_num(), 4);
    let got = ids(&conn, id);
    assert_eq!(got.len(), 3);
    assert!(got.iter().all(|(u, h)| uuid::Uuid::parse_str(u).unwrap().get_version_num() == 7 && crate::hlc::Hlc::parse(h).is_some()));
    assert!(got.windows(2).all(|w| w[0].1 < w[1].1), "clock times in order");
}

#[test]
fn saving_more_lines_keeps_the_earlier_uids() {
    let mut conn = migrated();
    let id = save_chat_in(&mut conn, None, "SYNC TEST", &lines(3), 1).unwrap();
    let before = ids(&conn, id);
    let chat = chat_uid(&conn, id);
    save_chat_in(&mut conn, Some(id), "SYNC TEST", &lines(5), 2).unwrap();
    let after = ids(&conn, id);
    assert_eq!(&after[..3], &before[..], "uids and clock times kept");
    assert_eq!(after.len(), 5);
    assert!(after[3].0 != after[4].0 && !before.iter().any(|b| b.0 == after[3].0 || b.0 == after[4].0));
    assert_eq!(chat_uid(&conn, id), chat);
    assert_eq!(load_chat_in(&conn, id).unwrap(), lines(5));
}

/// The same lines again: only the chat's row is written.
#[test]
fn saving_the_same_lines_writes_no_line() {
    let mut conn = migrated();
    let id = save_chat_in(&mut conn, None, "SYNC TEST", &lines(40), 1).unwrap();
    let before = conn.total_changes();
    save_chat_in(&mut conn, Some(id), "SYNC TEST", &lines(40), 2).unwrap();
    assert_eq!(conn.total_changes() - before, 1, "the chat's `updated`, nothing else");
}

/// The reply still streaming when saved: the line's text changes, its
/// uid stays.
#[test]
fn a_line_that_grew_keeps_its_uid() {
    let mut conn = migrated();
    let mut ls = lines(2);
    ls[1].text = "SYNC TEST Here".into();
    let id = save_chat_in(&mut conn, None, "SYNC TEST", &ls, 1).unwrap();
    let before = ids(&conn, id);
    ls[1].text = "SYNC TEST Here is all of it.".into();
    save_chat_in(&mut conn, Some(id), "SYNC TEST", &ls, 2).unwrap();
    assert_eq!(ids(&conn, id), before);
    assert_eq!(load_chat_in(&conn, id).unwrap(), ls);
}

/// A line gone from the end (an empty reply dropped) goes; one whose kind
/// changed is a new line.
#[test]
fn a_line_dropped_or_changed_in_kind() {
    let mut conn = migrated();
    let id = save_chat_in(&mut conn, None, "SYNC TEST", &lines(4), 1).unwrap();
    let before = ids(&conn, id);
    save_chat_in(&mut conn, Some(id), "SYNC TEST", &lines(3), 2).unwrap();
    assert_eq!(ids(&conn, id), before[..3]);
    let mut ls = lines(3);
    ls[2] = ChatLine::new("error", "SYNC TEST it failed");
    save_chat_in(&mut conn, Some(id), "SYNC TEST", &ls, 3).unwrap();
    let after = ids(&conn, id);
    assert_eq!(after[..2], before[..2]);
    assert_ne!(after[2].0, before[2].0, "another line");
    assert_eq!(load_chat_in(&conn, id).unwrap(), ls);
}

/// A library not migrated yet saves as before (no uid columns to fill).
#[test]
fn an_unmigrated_library_saves_as_before() {
    let mut conn = crate::open_in_memory().unwrap();
    chat_schema(&conn).unwrap();
    let id = save_chat_in(&mut conn, None, "SYNC TEST", &lines(3), 1).unwrap();
    save_chat_in(&mut conn, Some(id), "SYNC TEST", &lines(4), 2).unwrap();
    assert_eq!(load_chat_in(&conn, id).unwrap(), lines(4));
    assert!(conn.query_row("SELECT 1 FROM pragma_table_info('chat_lines') WHERE name = 'uid'", [], |_| Ok(())).is_err());
}
