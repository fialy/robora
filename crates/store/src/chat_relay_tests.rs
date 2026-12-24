//! 2b: the Mac takes a phone's line from the relay (`take_relay_line_in`)
//! under the phone's own uids and clock time, so the line's later sync is
//! a no-op: one chat, one line, and the reply after it on every device.

use super::*;

const CHAT: &str = "0190a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b";
const LINE: &str = "0190a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a60";
const TEXT: &str = "SYNC TEST how do waves carry energy?";
/// This Mac's clock, for the tests (ms).
const NOW: u64 = 1_800_000_000_000;
const HOUR: u64 = 3_600_000;

fn migrated() -> Connection {
    let conn = crate::open_in_memory().unwrap();
    chat_schema(&conn).unwrap();
    migrate_chat_sync(&conn).unwrap();
    conn
}

/// A clock time `ms` on device "phone".
fn at(ms: u64) -> String {
    crate::hlc::Hlc { wall_ms: ms, counter: 0, device: "phone".into() }.to_string()
}

fn take(conn: &mut Connection, chat: &str, line: &str, text: &str, hlc: &str) -> Result<i64, RelayRefusal> {
    take_relay_line_in(conn, chat, line, text, hlc, NOW).unwrap()
}

fn rows(conn: &Connection) -> (i64, i64) {
    conn.query_row("SELECT (SELECT count(*) FROM chats), (SELECT count(*) FROM chat_lines)", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap()
}

/// A pulled line, as the phone's own copy arrives by sync.
fn pulled<'a>(uid: &'a str, kind: &'a str, text: &'a str, hlc: &'a str) -> PulledLine<'a> {
    PulledLine { uid, chat_uid: CHAT, kind, text, hlc, part: 1, parts: 1 }
}

/// A chat the Mac doesn't have: made under the phone's uid and named from
/// the line, the line kept with the phone's uid and clock time; the Mac's
/// clock moves past it. Then the phone's own ops for both, arriving by
/// sync, change nothing.
#[test]
fn a_phone_line_for_a_new_chat_is_taken_under_the_phones_uids() {
    let mut conn = migrated();
    let far = NOW + HOUR; // the phone's clock an hour ahead of this Mac's
    let id = take(&mut conn, CHAT, LINE, TEXT, &at(far)).unwrap();
    assert_eq!(rows(&conn), (1, 1));
    let (uid, title): (String, String) = conn.query_row("SELECT uid, title FROM chats WHERE id = ?", [id], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    assert_eq!((uid.as_str(), title.as_str()), (CHAT, TEXT));
    let lines = load_chat_lines_in(&conn, id).unwrap();
    assert_eq!(lines, vec![(Some(LINE.to_string()), ChatLine::new("user", TEXT))]);
    let (hlc, sent): (String, i64) = conn.query_row("SELECT hlc, sent FROM chat_lines WHERE uid = ?", [LINE], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    assert_eq!((hlc, sent), (at(far), 0), "the phone's clock time; sent from here too, and counted only then");
    // The reply made here sorts after it.
    let next = crate::hlc::Hlc::parse(&crate::log::tick(&conn).unwrap()).unwrap();
    assert!(next > crate::hlc::Hlc::parse(&at(far)).unwrap(), "{next:?}");
    // The phone's ops, later, by sync.
    let before = rows(&conn);
    apply_chat_created(&conn, CHAT, 1).unwrap();
    assert_eq!(apply_chat_line(&conn, &pulled(LINE, "user", TEXT, &at(far))).unwrap(), ChatApplied::Applied);
    assert_eq!(rows(&conn), before, "one chat, one line");
}

/// The same line again (a retry, or it synced first): nothing new, the
/// same chat, and this clock moved past it. A new line in a chat the Mac
/// has goes at its end.
#[test]
fn the_same_line_again_is_taken_once() {
    let mut conn = migrated();
    apply_chat_created(&conn, CHAT, 1).unwrap();
    apply_chat_line(&conn, &pulled("0190a1b2-0000-7000-8000-000000000001", "user", "SYNC TEST first", &at(10))).unwrap();
    apply_chat_line(&conn, &pulled("0190a1b2-0000-7000-8000-000000000002", "assistant", "An answer.", &at(20))).unwrap();
    // The phone's line synced first, its clock ahead of this one.
    let ahead = at(NOW + HOUR);
    apply_chat_line(&conn, &pulled(LINE, "user", TEXT, &ahead)).unwrap();
    let id = take(&mut conn, CHAT, LINE, TEXT, &ahead).unwrap();
    assert_eq!(rows(&conn), (1, 3));
    let next = crate::hlc::Hlc::parse(&crate::log::tick(&conn).unwrap()).unwrap();
    assert!(next > crate::hlc::Hlc::parse(&ahead).unwrap(), "the reply after it, though it came by sync");
    assert_eq!(load_chat_lines_in(&conn, id).unwrap().last().unwrap().0.as_deref(), Some(LINE));
    let before = conn.total_changes();
    assert_eq!(take(&mut conn, CHAT, LINE, TEXT, &ahead), Ok(id));
    assert_eq!(conn.total_changes(), before, "again: nothing written");
    // A new line in a chat the Mac has: added at its end.
    let next_line = "0190a1b2-0000-7000-8000-000000000003";
    assert_eq!(take(&mut conn, CHAT, next_line, "SYNC TEST and sound?", &at(NOW + 2 * HOUR)), Ok(id));
    assert_eq!(rows(&conn), (1, 4));
    assert_eq!(load_chat_lines_in(&conn, id).unwrap().last().unwrap().0.as_deref(), Some(next_line));
}

/// What's refused, each with nothing written: a chat deleted here (never
/// brought back by the relay); a line uid that's another chat's, another
/// text's or another kind's; a line already answered; a line that would
/// sort before what this chat already has; a clock time that isn't one.
#[test]
fn what_the_mac_refuses_writes_nothing() {
    let mut conn = migrated();
    let other = "0190a1b2-c3d4-7e5f-8a9b-0c1d2e3f4aff";
    apply_chat_created(&conn, CHAT, 1).unwrap();
    apply_chat_line(&conn, &pulled(LINE, "user", TEXT, &at(10))).unwrap();
    let reply = "0190a1b2-0000-7000-8000-0000000000aa";
    let mut cases: Vec<(&str, String, String, &str, String, RelayRefusal)> = vec![
        ("another chat's line", other.into(), LINE.into(), TEXT, at(10), RelayRefusal::Taken),
        ("another text", CHAT.into(), LINE.into(), "SYNC TEST something else", at(10), RelayRefusal::Taken),
        ("not a clock time", CHAT.into(), "0190a1b2-0000-7000-8000-0000000000bb".into(), TEXT, "soon".into(), RelayRefusal::BadClock),
    ];
    // Answered: a reply after it.
    apply_chat_line(&conn, &pulled(reply, "assistant", "An answer.", &at(20))).unwrap();
    cases.push(("answered", CHAT.into(), LINE.into(), TEXT, at(10), RelayRefusal::Answered));
    cases.push(("another kind", CHAT.into(), reply.into(), "An answer.", at(20), RelayRefusal::Taken));
    // Sorting before the reply: the phone hadn't seen it.
    cases.push(("behind", CHAT.into(), "0190a1b2-0000-7000-8000-0000000000cc".into(), TEXT, at(15), RelayRefusal::Behind));
    for (what, chat, line, text, hlc, want) in cases {
        let before = (rows(&conn), crate::read_meta_in(&conn, crate::log::META_HLC));
        assert_eq!(take(&mut conn, &chat, &line, text, &hlc), Err(want), "{what}");
        assert_eq!((rows(&conn), crate::read_meta_in(&conn, crate::log::META_HLC)), before, "{what}: nothing written");
    }
    // Deleted here: refused, and it stays deleted.
    delete_chat_in(&mut conn, 1).unwrap();
    let new_line = "0190a1b2-0000-7000-8000-0000000000dd";
    assert_eq!(take(&mut conn, CHAT, new_line, TEXT, &at(40)), Err(RelayRefusal::Gone));
    assert_eq!(take(&mut conn, CHAT, LINE, TEXT, &at(10)), Err(RelayRefusal::Gone));
    assert!(list_chats_in(&conn).unwrap().is_empty(), "still deleted");
    assert!(conn.query_row("SELECT 1 FROM chat_lines WHERE uid = ?", [new_line], |_| Ok(())).optional().unwrap().is_none());
}

/// A clock time more than a day ahead of this Mac's is refused: it would
/// drag the Mac's clock forward for good. A day exactly is taken.
#[test]
fn a_clock_more_than_a_day_ahead_is_refused() {
    let mut conn = migrated();
    let before = (rows(&conn), crate::read_meta_in(&conn, crate::log::META_HLC));
    assert_eq!(take(&mut conn, CHAT, LINE, TEXT, &at(NOW + 24 * HOUR + 1)), Err(RelayRefusal::FarAhead));
    assert_eq!((rows(&conn), crate::read_meta_in(&conn, crate::log::META_HLC)), before, "nothing written");
    assert!(take(&mut conn, CHAT, LINE, TEXT, &at(NOW + 24 * HOUR)).is_ok());
}

/// Before the Mac's chats are converted for sync, nothing is taken.
#[test]
fn an_unconverted_library_takes_nothing() {
    let mut conn = crate::open_in_memory().unwrap();
    chat_schema(&conn).unwrap();
    assert_eq!(take(&mut conn, CHAT, LINE, TEXT, &at(10)), Err(RelayRefusal::NotReady));
}
