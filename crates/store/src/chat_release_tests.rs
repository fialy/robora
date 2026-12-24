//! 8a phase 3: the chats from before the conversion (held, `sent = 2`)
//! go or stay on the owner's answer, once ("Convert your chats for sync,
//! and send the N chats you already have to your iPhone too? (Say 'only
//! new ones' to send none of the old.)").

use super::*;
use std::cell::Cell;

thread_local! {
    /// Fail part-way through the release (tests only).
    pub static FAIL_MID_RELEASE: Cell<bool> = const { Cell::new(false) };
}

fn l(kind: &str, text: &str) -> ChatLine {
    ChatLine::new(kind, &format!("SYNC TEST {text}"))
}

fn sent(conn: &Connection, id: i64) -> Vec<i64> {
    conn.prepare("SELECT sent FROM chat_lines WHERE chat_id = ? ORDER BY seq").unwrap().query_map([id], |r| r.get(0)).unwrap().collect::<Result<_, _>>().unwrap()
}

fn types(conn: &Connection) -> Vec<String> {
    conn.prepare("SELECT json_extract(payload, '$.op.type') FROM pending_changes ORDER BY rowid").unwrap().query_map([], |r| r.get(0)).unwrap().collect::<Result<_, _>>().unwrap()
}

/// Three chats made before the conversion: two of 2 lines, one deleted
/// after it (hidden, its lines still held). Converted.
fn old_library() -> (Connection, [i64; 3]) {
    let mut conn = crate::open_in_memory().unwrap();
    chat_schema(&conn).unwrap();
    let a = save_chat_in(&mut conn, None, "SYNC TEST a", &[l("user", "a q"), l("assistant", "a a")], 1).unwrap();
    let b = save_chat_in(&mut conn, None, "SYNC TEST b", &[l("user", "b q"), l("assistant", "b a")], 2).unwrap();
    let gone = save_chat_in(&mut conn, None, "SYNC TEST gone", &[l("user", "g q")], 3).unwrap();
    migrate_chat_sync(&conn).unwrap();
    delete_chat_in(&mut conn, gone).unwrap();
    assert!(types(&conn).is_empty(), "held: nothing sent yet");
    (conn, [a, b, gone])
}

/// "Send them": each old chat that's still here goes, once, with its
/// title and lines; one deleted here doesn't, and stays here only.
#[test]
fn send_them_sends_each_old_chat_once_but_not_a_deleted_one() {
    let (conn, [a, b, gone]) = old_library();
    assert_eq!(held_chats_in(&conn).unwrap(), 2, "the N to ask about: deleted ones aren't counted");
    assert_eq!(release_held_in(&conn, OldChats::Send).unwrap(), 2);
    let t = types(&conn);
    assert_eq!(t.iter().filter(|t| *t == "ChatCreated").count(), 2);
    assert_eq!(t.iter().filter(|t| *t == "ChatRenamed").count(), 2);
    assert_eq!(t.iter().filter(|t| *t == "ChatLineAdded").count(), 4);
    assert_eq!((sent(&conn, a), sent(&conn, b)), (vec![1, 1], vec![1, 1]));
    assert_eq!(sent(&conn, gone), [3], "deleted here: kept here only");
    // Again: nothing more.
    assert_eq!(release_held_in(&conn, OldChats::Send).unwrap(), 0);
    assert_eq!(types(&conn).len(), t.len());
}

/// "Only new ones": nothing old goes; an old chat continued later goes
/// with its ChatCreated and title and only the new line.
#[test]
fn only_new_ones_sends_nothing_old_and_a_continued_chat_only_its_new_line() {
    let (mut conn, [a, _, _]) = old_library();
    assert_eq!(release_held_in(&conn, OldChats::OnlyNew).unwrap(), 0);
    assert!(types(&conn).is_empty());
    assert_eq!(sent(&conn, a), [3, 3]);
    let mut with: Vec<(Option<String>, ChatLine)> = load_chat_lines_in(&conn, a).unwrap();
    with.push((None, l("user", "new")));
    save_and_send_chat_in(&mut conn, Some(a), "SYNC TEST a", &with, &[], 9, &Sending { open_from: None, providers: &[] }).unwrap();
    assert_eq!(types(&conn), ["ChatCreated", "ChatRenamed", "ChatLineAdded"]);
    assert_eq!(sent(&conn, a), [3, 3, 1]);
    // Deleted later: only the line the hub has counts.
    delete_chat_in(&mut conn, a).unwrap();
    let lines: i64 = conn.query_row("SELECT json_extract(payload, '$.op.lines') FROM pending_changes ORDER BY rowid DESC LIMIT 1", [], |r| r.get(0)).unwrap();
    assert_eq!(lines, 1);
}

/// A failure part-way changes nothing: lines still held, nothing logged,
/// not marked done; the next try goes through.
#[test]
fn a_failure_part_way_changes_nothing() {
    let (conn, [a, b, _]) = old_library();
    FAIL_MID_RELEASE.with(|f| f.set(true));
    let r = release_held_in(&conn, OldChats::Send);
    FAIL_MID_RELEASE.with(|f| f.set(false));
    assert!(r.is_err());
    assert!(types(&conn).is_empty());
    assert_eq!((sent(&conn, a), sent(&conn, b)), (vec![2, 2], vec![2, 2]));
    assert_eq!(crate::read_meta_in(&conn, META_OLD_CHATS), None);
    assert_eq!(release_held_in(&conn, OldChats::Send).unwrap(), 2);
    assert_eq!(crate::read_meta_in(&conn, META_OLD_CHATS).as_deref(), Some("send"));
}

/// Answered once: a second answer of the other kind changes nothing.
#[test]
fn the_first_answer_stands() {
    let (conn, [a, _, _]) = old_library();
    release_held_in(&conn, OldChats::OnlyNew).unwrap();
    assert_eq!(release_held_in(&conn, OldChats::Send).unwrap(), 0);
    assert!(types(&conn).is_empty());
    assert_eq!(sent(&conn, a), [3, 3]);
}

/// Kept here only (3) is never dropped by a later save either.
#[test]
fn a_line_kept_here_stays_through_saves() {
    let (mut conn, [a, _, _]) = old_library();
    release_held_in(&conn, OldChats::OnlyNew).unwrap();
    save_chat_in(&mut conn, Some(a), "SYNC TEST a", &[], 9).unwrap();
    assert_eq!(sent(&conn, a), [3, 3]);
}
