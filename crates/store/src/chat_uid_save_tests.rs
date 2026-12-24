//! 8a 4b: saving by uid. A line this device never loaded (pulled from
//! another device while the chat was open here) is never overwritten,
//! moved or trimmed by a local save.

use super::*;

fn migrated() -> Connection {
    let conn = crate::open_in_memory().unwrap();
    chat_schema(&conn).unwrap();
    migrate_chat_sync(&conn).unwrap();
    conn
}

fn l(kind: &str, text: &str) -> ChatLine {
    ChatLine::new(kind, &format!("SYNC TEST {text}"))
}

/// The lines in order: (uid, kind, text).
fn rows(conn: &Connection, id: i64) -> Vec<(String, String, String)> {
    conn.prepare("SELECT uid, kind, text FROM chat_lines WHERE chat_id = ? ORDER BY seq").unwrap().query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().collect::<Result<_, _>>().unwrap()
}

/// A line from another device made at `ms`, as the apply adds it: after
/// the last in the store.
fn pulled_at(conn: &Connection, id: i64, uid: &str, text: &str, ms: u64) {
    let hlc = crate::hlc::Hlc { wall_ms: ms, counter: 0, device: "other".into() }.to_string();
    conn.execute(
        "INSERT INTO chat_lines(chat_id, seq, kind, text, uid, hlc) VALUES (?, (SELECT COALESCE(MAX(seq), -1) + 1 FROM chat_lines WHERE chat_id = ?), 'assistant', ?, ?, ?)",
        params![id, id, format!("SYNC TEST {text}"), uid, hlc],
    )
    .unwrap();
}

/// Made a second ago on the other device (clearly before this device's
/// next line: in the same millisecond, the device ids would decide).
fn pulled(conn: &Connection, id: i64, uid: &str, text: &str) {
    pulled_at(conn, id, uid, text, crate::now_ms() - 1000);
}

#[test]
fn new_lines_get_uids_in_order() {
    let mut conn = migrated();
    let (id, uids) = save_chat_lines_in(&mut conn, None, "SYNC TEST", &[(None, l("user", "a")), (None, l("assistant", "b"))], &[], 1).unwrap();
    assert_eq!(uids.len(), 2);
    assert_eq!(rows(&conn, id).iter().map(|r| r.0.clone()).collect::<Vec<_>>(), uids);
}

#[test]
fn a_known_line_is_written_only_when_its_text_changed() {
    let mut conn = migrated();
    let (id, u) = save_chat_lines_in(&mut conn, None, "SYNC TEST", &[(None, l("user", "a")), (None, l("assistant", "Here"))], &[], 1).unwrap();
    let before = conn.total_changes();
    let same = [(Some(u[0].clone()), l("user", "a")), (Some(u[1].clone()), l("assistant", "Here"))];
    assert_eq!(save_chat_lines_in(&mut conn, Some(id), "SYNC TEST", &same, &[], 2).unwrap().1, u);
    assert_eq!(conn.total_changes() - before, 1, "the chat's row only");
    let grown = [(Some(u[0].clone()), l("user", "a")), (Some(u[1].clone()), l("assistant", "Here is all of it"))];
    save_chat_lines_in(&mut conn, Some(id), "SYNC TEST", &grown, &[], 3).unwrap();
    assert_eq!(rows(&conn, id)[1], (u[1].clone(), "assistant".into(), "SYNC TEST Here is all of it".into()));
}

/// The researcher's pinned case: a line pulled while the chat is open
/// and streaming here survives the next local save, untouched, and this
/// device's new line goes after it.
#[test]
fn a_pulled_line_survives_the_next_local_save() {
    let mut conn = migrated();
    let (id, u) = save_chat_lines_in(&mut conn, None, "SYNC TEST", &[(None, l("user", "q")), (None, l("assistant", "streaming"))], &[], 1).unwrap();
    pulled(&conn, id, "from-other", "the other device's line");
    // The open chat here never loaded it: its next save names only its own.
    let mine = [(Some(u[0].clone()), l("user", "q")), (Some(u[1].clone()), l("assistant", "streaming, done")), (None, l("user", "next"))];
    let (_, u2) = save_chat_lines_in(&mut conn, Some(id), "SYNC TEST", &mine, &[], 2).unwrap();
    let r = rows(&conn, id);
    assert_eq!(r.len(), 4);
    assert_eq!(r[2], ("from-other".into(), "assistant".into(), "SYNC TEST the other device's line".into()), "untouched, in place");
    assert_eq!(r[3].0, u2[2], "the new local line after it");
    assert_eq!(r[1].2, "SYNC TEST streaming, done");
    // Shown by clock time: the pulled line before the newer local one.
    let shown: Vec<Option<String>> = load_chat_lines_in(&conn, id).unwrap().into_iter().map(|(u, _)| u).collect();
    assert_eq!(shown.last().cloned().flatten(), Some(u2[2].clone()));
    assert!(shown.contains(&Some("from-other".into())));
}

/// Two devices with crossed lines (each has its own, then the other's):
/// both show the chat in the same order, by clock time, though each
/// stored them in its own order.
#[test]
fn two_devices_show_crossed_lines_in_the_same_order() {
    let (mut a, mut b) = (migrated(), migrated());
    let (ia, _) = save_chat_lines_in(&mut a, None, "SYNC TEST", &[], &[], 1).unwrap();
    let (ib, _) = save_chat_lines_in(&mut b, None, "SYNC TEST", &[], &[], 1).unwrap();
    // A made a1 at 10 and a2 at 30; B made b1 at 20.
    pulled_at(&a, ia, "a1", "a1", 10);
    pulled_at(&a, ia, "a2", "a2", 30);
    pulled_at(&b, ib, "b1", "b1", 20);
    // Then each gets the other's.
    pulled_at(&a, ia, "b1", "b1", 20);
    pulled_at(&b, ib, "a1", "a1", 10);
    pulled_at(&b, ib, "a2", "a2", 30);
    let order = |c: &Connection, id| load_chat_lines_in(c, id).unwrap().into_iter().map(|(u, _)| u.unwrap()).collect::<Vec<_>>();
    assert_eq!(order(&a, ia), ["a1", "b1", "a2"]);
    assert_eq!(order(&b, ib), order(&a, ia), "the same on both");
    assert_ne!(rows(&a, ia).iter().map(|r| r.0.clone()).collect::<Vec<_>>(), rows(&b, ib).iter().map(|r| r.0.clone()).collect::<Vec<_>>(), "stored differently");
    assert_eq!(load_chat_in(&b, ib).unwrap().iter().map(|l| l.text.clone()).collect::<Vec<_>>(), ["SYNC TEST a1", "SYNC TEST b1", "SYNC TEST a2"], "the app's load too");
}

/// Only what this device dropped goes (an empty reply popped); a line it
/// never loaded never does.
#[test]
fn only_dropped_lines_go() {
    let mut conn = migrated();
    let (id, u) = save_chat_lines_in(&mut conn, None, "SYNC TEST", &[(None, l("user", "q")), (None, l("assistant", ""))], &[], 1).unwrap();
    pulled(&conn, id, "from-other", "kept");
    save_chat_lines_in(&mut conn, Some(id), "SYNC TEST", &[(Some(u[0].clone()), l("user", "q"))], &[u[1].clone()], 2).unwrap();
    let r = rows(&conn, id);
    assert_eq!(r.iter().map(|r| r.0.as_str()).collect::<Vec<_>>(), [u[0].as_str(), "from-other"]);
}

/// A uid the store no longer has (its row gone meanwhile): written again
/// under that uid, never lost.
#[test]
fn a_line_whose_row_is_gone_is_written_again() {
    let mut conn = migrated();
    let (id, u) = save_chat_lines_in(&mut conn, None, "SYNC TEST", &[(None, l("user", "q"))], &[], 1).unwrap();
    conn.execute("DELETE FROM chat_lines WHERE uid = ?", [&u[0]]).unwrap();
    save_chat_lines_in(&mut conn, Some(id), "SYNC TEST", &[(Some(u[0].clone()), l("user", "q"))], &[], 2).unwrap();
    assert_eq!(rows(&conn, id), [(u[0].clone(), "user".into(), "SYNC TEST q".into())]);
}

/// Not migrated: refused (the caller saves as before).
#[test]
fn an_unmigrated_library_is_refused() {
    let mut conn = crate::open_in_memory().unwrap();
    chat_schema(&conn).unwrap();
    let e = save_chat_lines_in(&mut conn, None, "SYNC TEST", &[(None, l("user", "q"))], &[], 1).unwrap_err();
    assert!(e.to_string().contains("not migrated"), "{e}");
    assert!(list_chats_in(&conn).unwrap().is_empty(), "nothing written");
}
