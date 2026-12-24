//! 8a phase 2: a pulled `ChatDeleted` hides the chat only if it saw every
//! line here (`lines`); one that missed a line here is stale here too, as
//! at the hub, so the chat stays (an edit beats a delete).

use super::*;

fn migrated() -> Connection {
    let conn = crate::open_in_memory().unwrap();
    chat_schema(&conn).unwrap();
    migrate_chat_sync(&conn).unwrap();
    conn
}

fn line(conn: &Connection, uid: &str, ms: u64) {
    let hlc = crate::hlc::Hlc { wall_ms: ms, counter: 0, device: "b".into() }.to_string();
    let l = PulledLine { uid, chat_uid: "c", kind: "user", text: "SYNC TEST hi", hlc: &hlc, part: 1, parts: 1 };
    assert_eq!(apply_chat_line(conn, &l).unwrap(), ChatApplied::Applied);
}

fn listed(conn: &Connection) -> usize {
    list_chats_in(conn).unwrap().len()
}

/// A delete that saw every line hides the chat, its lines kept; twice is
/// no further effect; a line after it brings the chat back.
#[test]
fn a_delete_that_saw_every_line_hides_the_chat() {
    let conn = migrated();
    apply_chat_created(&conn, "c", 1).unwrap();
    line(&conn, "l1", 10);
    line(&conn, "l2", 20);
    assert_eq!(listed(&conn), 1);
    assert_eq!(apply_chat_deleted(&conn, "c", 2).unwrap(), ChatApplied::Applied);
    assert_eq!(listed(&conn), 0);
    let before = conn.total_changes();
    apply_chat_deleted(&conn, "c", 2).unwrap();
    assert_eq!(conn.total_changes(), before, "again: nothing written");
    let kept: i64 = conn.query_row("SELECT count(*) FROM chat_lines", [], |r| r.get(0)).unwrap();
    assert_eq!(kept, 2, "marked, not removed");
    line(&conn, "l3", 30);
    assert_eq!(listed(&conn), 1, "a line after it brings it back");
}

/// A delete that saw fewer lines than are here: the chat stays.
#[test]
fn a_delete_that_missed_a_line_here_leaves_the_chat() {
    let conn = migrated();
    apply_chat_created(&conn, "c", 1).unwrap();
    line(&conn, "l1", 10);
    line(&conn, "l2", 20);
    apply_chat_deleted(&conn, "c", 1).unwrap();
    assert_eq!(listed(&conn), 1);
}

/// A line still in parts doesn't count yet.
#[test]
fn a_line_in_parts_counts_once_whole() {
    let conn = migrated();
    apply_chat_created(&conn, "c", 1).unwrap();
    line(&conn, "l1", 10);
    let hlc = crate::hlc::Hlc { wall_ms: 20, counter: 0, device: "b".into() }.to_string();
    apply_chat_line(&conn, &PulledLine { uid: "l2", chat_uid: "c", kind: "assistant", text: "SYNC TEST a", hlc: &hlc, part: 1, parts: 2 }).unwrap();
    apply_chat_deleted(&conn, "c", 1).unwrap();
    assert_eq!(listed(&conn), 0, "the half line isn't one yet");
}

/// A delete for a chat not here yet waits for it (chat-cut-fixes.md step
/// 4: dropped, the chat would show when it came). Not converted: it waits.
#[test]
fn a_delete_for_no_chat_waits_and_waits_unconverted() {
    let conn = migrated();
    assert_eq!(apply_chat_deleted(&conn, "c", 0).unwrap(), ChatApplied::Waits);
    let plain = crate::open_in_memory().unwrap();
    chat_schema(&plain).unwrap();
    assert_eq!(apply_chat_deleted(&plain, "c", 0).unwrap(), ChatApplied::Waits);
}

// Step 4 (chat-cut-fixes.md, with the reviewer's read-ahead): a delete
// waits until the lines the hub has here (pulled, or ours pushed) are as
// many as it saw; it hides the chat only if this device has no line of
// its own the hub hasn't got.

/// (a) Before its chat, then the chat and its lines: hidden at the end.
#[test]
fn a_delete_before_its_chat_waits_then_hides_it() {
    let conn = migrated();
    assert_eq!(apply_chat_deleted(&conn, "c", 2).unwrap(), ChatApplied::Waits);
    apply_chat_created(&conn, "c", 1).unwrap();
    assert_eq!(apply_chat_deleted(&conn, "c", 2).unwrap(), ChatApplied::Waits, "no line yet");
    line(&conn, "l1", 10);
    line(&conn, "l2", 20);
    assert_eq!(apply_chat_deleted(&conn, "c", 2).unwrap(), ChatApplied::Applied);
    assert_eq!(listed(&conn), 0);
    let kept: i64 = conn.query_row("SELECT count(*) FROM chat_lines", [], |r| r.get(0)).unwrap();
    assert_eq!(kept, 2);
}

/// (b) Its lines in two goes: it waits after the first.
#[test]
fn a_delete_waits_for_every_line_it_saw() {
    let conn = migrated();
    apply_chat_created(&conn, "c", 1).unwrap();
    line(&conn, "l1", 10);
    assert_eq!(apply_chat_deleted(&conn, "c", 3).unwrap(), ChatApplied::Waits);
    assert_eq!(listed(&conn), 1);
    line(&conn, "l2", 20);
    line(&conn, "l3", 30);
    assert_eq!(apply_chat_deleted(&conn, "c", 3).unwrap(), ChatApplied::Applied);
    assert_eq!(listed(&conn), 0);
}

/// (c) More lines than it saw: the chat stays (an edit beats a delete).
#[test]
fn a_delete_that_saw_fewer_than_arrived_leaves_the_chat() {
    let conn = migrated();
    apply_chat_created(&conn, "c", 1).unwrap();
    for (i, u) in ["l1", "l2", "l3", "l4"].iter().enumerate() {
        line(&conn, u, 10 * (i as u64 + 1));
    }
    assert_eq!(apply_chat_deleted(&conn, "c", 3).unwrap(), ChatApplied::Applied);
    assert_eq!(listed(&conn), 1);
}

/// (f) A line of ours the hub hasn't got (not sent, or sent and not yet
/// taken): the deleting device never saw it, so the chat stays here.
#[test]
fn a_chat_with_a_line_of_ours_not_yet_on_the_hub_stays() {
    for queued in [false, true] {
        let conn = migrated();
        crate::log::enable_sync(&conn, None).unwrap();
        apply_chat_created(&conn, "c", 1).unwrap();
        line(&conn, "l1", 10);
        line(&conn, "l2", 20);
        let id: i64 = conn.query_row("SELECT id FROM chats WHERE uid = 'c'", [], |r| r.get(0)).unwrap();
        conn.execute("INSERT INTO chat_lines(chat_id, seq, kind, text, uid, hlc, sent) VALUES (?, 2, 'user', 'SYNC TEST mine', 'mine', NULL, ?)", params![id, i64::from(queued)]).unwrap();
        if queued {
            crate::log::emit(&conn, Op::ChatLineAdded { uid: "mine".into(), chat_uid: "c".into(), kind: "user".into(), text: "SYNC TEST mine".into(), ts: 1, provider: "claude".into(), part: 1, parts: 1 }).unwrap();
        }
        // The delete saw 3 lines of the others': two are here, with ours,
        // which it never saw. Counting ours, today's rule hid the chat.
        assert_eq!(apply_chat_deleted(&conn, "c", 3).unwrap(), ChatApplied::Waits, "queued: {queued}");
        assert_eq!(listed(&conn), 1, "queued: {queued}");
        line(&conn, "l3", 30);
        assert_eq!(apply_chat_deleted(&conn, "c", 3).unwrap(), ChatApplied::Applied, "queued: {queued}");
        assert_eq!(listed(&conn), 1, "queued: {queued}: ours keeps it shown");
    }
}

/// (g) The last line it saw still in parts: it waits until it's whole.
#[test]
fn a_delete_waits_for_a_line_still_in_parts() {
    let conn = migrated();
    apply_chat_created(&conn, "c", 1).unwrap();
    line(&conn, "l1", 10);
    let hlc = crate::hlc::Hlc { wall_ms: 20, counter: 0, device: "b".into() }.to_string();
    let part = |k| PulledLine { uid: "l2", chat_uid: "c", kind: "assistant", text: "SYNC TEST a", hlc: &hlc, part: k, parts: 2 };
    apply_chat_line(&conn, &part(1)).unwrap();
    assert_eq!(apply_chat_deleted(&conn, "c", 2).unwrap(), ChatApplied::Waits);
    apply_chat_line(&conn, &part(2)).unwrap();
    assert_eq!(apply_chat_deleted(&conn, "c", 2).unwrap(), ChatApplied::Applied);
    assert_eq!(listed(&conn), 0);
}
