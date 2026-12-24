//! 8a, the one-way guard: an older build saving a converted library
//! keeps every line's uid and clock time (`chat_lines_gone` and its two
//! triggers). Build 481's own SQL is copied here from 18ccafa
//! (crates/store/src/chat.rs, `save_chat_in`), never called through
//! today's code: the file's triggers are all that runs for it.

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

/// Build 481's `save_chat_in`, as it was (18ccafa:147–154).
fn save_481(conn: &mut Connection, id: i64, title: &str, lines: &[ChatLine], now: i64) {
    let tx = conn.transaction().unwrap();
    tx.execute("UPDATE chats SET title = ?, updated = ? WHERE id = ?", params![title, now, id]).unwrap();
    tx.execute("DELETE FROM chat_lines WHERE chat_id = ?", params![id]).unwrap();
    {
        let mut ins = tx.prepare("INSERT INTO chat_lines(chat_id, seq, kind, text) VALUES (?, ?, ?, ?)").unwrap();
        for (seq, l) in lines.iter().enumerate() {
            ins.execute(params![id, seq as i64, l.kind, l.text]).unwrap();
        }
    }
    tx.commit().unwrap();
}

/// Lines in order: (uid, hlc, kind, text).
fn rows(conn: &Connection, id: i64) -> Vec<(Option<String>, Option<String>, String, String)> {
    conn.prepare("SELECT uid, hlc, kind, text FROM chat_lines WHERE chat_id = ? ORDER BY seq")
        .unwrap()
        .query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn gone(conn: &Connection) -> i64 {
    conn.query_row("SELECT count(*) FROM chat_lines_gone", [], |r| r.get(0)).unwrap()
}

fn changes(conn: &Connection) -> i64 {
    conn.query_row("SELECT count(*) FROM pending_changes", [], |r| r.get(0)).unwrap()
}

/// A converted chat of 8 lines, saved by this build.
fn eight(conn: &mut Connection) -> (i64, Vec<ChatLine>) {
    let lines: Vec<ChatLine> = (0..8).map(|i| l(if i % 2 == 0 { "user" } else { "assistant" }, &format!("line {i}"))).collect();
    let with: Vec<_> = lines.iter().map(|l| (None, l.clone())).collect();
    let (id, _) = save_chat_lines_in(conn, None, "SYNC TEST chat", &with, &[], 1).unwrap();
    (id, lines)
}

/// The "8 lines became 17" case: 481 saves the same 8 lines; each keeps
/// its uid and clock time, nothing else is written, nothing is left over.
#[test]
fn an_older_save_of_the_same_lines_keeps_their_uids() {
    let mut conn = migrated();
    let (id, lines) = eight(&mut conn);
    let before = rows(&conn, id);
    let logged = changes(&conn);
    save_481(&mut conn, id, "SYNC TEST chat", &lines, 2);
    assert_eq!(rows(&conn, id), before);
    assert_eq!(changes(&conn), logged, "no change row");
    assert_eq!(gone(&conn), 0);
    // The next open (the conversion's fill) finds nothing to do.
    migrate_chat_sync(&conn).unwrap();
    assert_eq!(rows(&conn, id), before);
}

/// A reply that grew (saved again while it streamed): the same uid, the
/// new text.
#[test]
fn an_older_save_of_a_grown_reply_keeps_its_uid() {
    let mut conn = migrated();
    let (id, mut lines) = eight(&mut conn);
    let before = rows(&conn, id);
    lines[7] = l("assistant", "line 7 and the rest of it");
    save_481(&mut conn, id, "SYNC TEST chat", &lines, 2);
    let after = rows(&conn, id);
    assert_eq!((&after[7].0, &after[7].1), (&before[7].0, &before[7].1));
    assert_eq!(after[7].3, "SYNC TEST line 7 and the rest of it");
    assert_eq!(after[..7], before[..7]);
}

/// Two lines added by 481: 10 in all; only the 2 are new, given uids at
/// the next open, after the 8 in clock order.
#[test]
fn lines_an_older_build_adds_are_the_only_new_ones() {
    let mut conn = migrated();
    let (id, mut lines) = eight(&mut conn);
    let before = rows(&conn, id);
    lines.push(l("user", "line 8"));
    lines.push(l("assistant", "line 9"));
    save_481(&mut conn, id, "SYNC TEST chat", &lines, 2);
    let after = rows(&conn, id);
    assert_eq!(after.len(), 10);
    assert_eq!(after[..8], before[..]);
    assert!(after[8].0.is_none() && after[9].0.is_none(), "new: no uid until the next open");
    migrate_chat_sync(&conn).unwrap();
    let filled = rows(&conn, id);
    assert_eq!(filled[..8], before[..]);
    assert!(filled[8].0.is_some() && filled[9].0.is_some());
    let shown: Vec<String> = load_chat_lines_in(&conn, id).unwrap().into_iter().map(|(_, l)| l.text).collect();
    assert_eq!(shown, lines.iter().map(|l| l.text.clone()).collect::<Vec<_>>(), "in order");
}

/// One line in the middle changed to another kind: that one is new, the
/// rest keep theirs.
#[test]
fn a_line_an_older_build_changed_is_new() {
    let mut conn = migrated();
    let (id, mut lines) = eight(&mut conn);
    let before = rows(&conn, id);
    lines[3] = l("user", "line 3 instead");
    save_481(&mut conn, id, "SYNC TEST chat", &lines, 2);
    let after = rows(&conn, id);
    assert!(after[3].0.is_none());
    for i in (0..8).filter(|i| *i != 3) {
        assert_eq!(after[i], before[i], "line {i}");
    }
    assert_eq!(gone(&conn), 0, "the old line 3 isn't kept for later");
}

/// This build's own deletes stay deleted: nothing is kept in
/// `chat_lines_gone` after any of its saves or deletes, nor after an open.
#[test]
fn this_builds_own_deletes_stay_deleted() {
    let mut conn = migrated();
    let (id, _) = eight(&mut conn);
    let had = load_chat_lines_in(&conn, id).unwrap();
    let dropped = vec![had[7].0.clone().unwrap()];
    let keep: Vec<_> = had[..7].to_vec();
    save_chat_lines_in(&mut conn, Some(id), "SYNC TEST chat", &keep, &dropped, 2).unwrap();
    assert_eq!(gone(&conn), 0, "after a save by uid");
    let shorter: Vec<ChatLine> = keep[..5].iter().map(|(_, l)| l.clone()).collect();
    save_chat_in(&mut conn, Some(id), "SYNC TEST chat", &shorter, 3).unwrap();
    assert_eq!(gone(&conn), 0, "after a save by place");
    assert_eq!(rows(&conn, id).len(), 5);
    // An older build's save after this one: the 2 trimmed lines don't come back.
    save_481(&mut conn, id, "SYNC TEST chat", &shorter, 4);
    assert_eq!(rows(&conn, id).len(), 5);
    delete_chat_in(&mut conn, id).unwrap();
    assert_eq!(gone(&conn), 0, "after a delete");
    // Left over (an older build's delete): cleared at the next open.
    let (id2, lines) = eight(&mut conn);
    let tx = conn.transaction().unwrap();
    tx.execute("DELETE FROM chat_lines WHERE chat_id = ?", [id2]).unwrap();
    tx.commit().unwrap();
    assert_eq!(gone(&conn), lines.len() as i64);
    chat_schema(&conn).unwrap();
    assert_eq!(gone(&conn), 0, "after an open");
}

/// Twice changes nothing more; a library converted before the triggers
/// gets them at its next open; an older build's failed save leaves the
/// file as it was.
#[test]
fn the_guard_is_added_once_and_to_earlier_conversions() {
    let mut conn = migrated();
    let triggers = |c: &Connection| -> i64 { c.query_row("SELECT count(*) FROM sqlite_master WHERE type = 'trigger' AND tbl_name = 'chat_lines'", [], |r| r.get(0)).unwrap() };
    assert_eq!(triggers(&conn), 2);
    migrate_chat_sync(&conn).unwrap();
    chat_schema(&conn).unwrap();
    assert_eq!(triggers(&conn), 2);
    // Converted by an earlier b4 build: no triggers yet.
    conn.execute_batch("DROP TRIGGER chat_lines_keep_gone; DROP TRIGGER chat_lines_take_back; DROP TABLE chat_lines_gone;").unwrap();
    chat_schema(&conn).unwrap();
    assert_eq!(triggers(&conn), 2);
    let (id, lines) = eight(&mut conn);
    let before = rows(&conn, id);
    save_481(&mut conn, id, "SYNC TEST chat", &lines, 2);
    assert_eq!(rows(&conn, id), before);
    // 481's transaction failing half-way: as it was.
    let tx = conn.transaction().unwrap();
    tx.execute("DELETE FROM chat_lines WHERE chat_id = ?", [id]).unwrap();
    tx.execute("INSERT INTO chat_lines(chat_id, seq, kind, text) VALUES (?, 0, 'user', 'SYNC TEST x')", [id]).unwrap();
    drop(tx);
    assert_eq!(rows(&conn, id), before);
    assert_eq!(gone(&conn), 0);
}

/// A library not converted (no uid columns) has no guard: nothing to keep.
#[test]
fn an_unconverted_library_has_no_guard() {
    let conn = crate::open_in_memory().unwrap();
    chat_schema(&conn).unwrap();
    let n: i64 = conn.query_row("SELECT count(*) FROM sqlite_master WHERE name IN ('chat_lines_gone', 'chat_lines_keep_gone', 'chat_lines_take_back')", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 0);
}

/// A line an older build edited (same kind, other text, not grown): a
/// new line with a new uid at the next open; the old uid is gone, and
/// nothing is there twice.
#[test]
fn a_line_an_older_build_edited_is_new_and_not_doubled() {
    let mut conn = migrated();
    let (id, mut lines) = eight(&mut conn);
    let before = rows(&conn, id);
    let old = before[5].0.clone().unwrap();
    lines[5] = l("assistant", "an edited reply");
    save_481(&mut conn, id, "SYNC TEST chat", &lines, 2);
    migrate_chat_sync(&conn).unwrap();
    let after = rows(&conn, id);
    assert_eq!(after.len(), 8, "nothing doubled");
    let new = after[5].0.clone().unwrap();
    assert_ne!(new, old);
    assert!(after.iter().all(|r| r.0.as_deref() != Some(old.as_str())), "the old uid is gone");
    for i in (0..8).filter(|i| *i != 5) {
        assert_eq!(after[i], before[i], "line {i}");
    }
    assert_eq!(gone(&conn), 0);
}
